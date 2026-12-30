//! Buffer de tile en SRAM interna para rasterizado y Z-buffer.
//!
//! Reimplementación conforme a ADR-006 (Sort-middle por tiles de 80x40).

use crate::geometry::{TILE_HEIGHT, TILE_WIDTH};

/// Buffer de color y profundidad de un tile individual (80×40 píxeles).
///
/// Memoria fija en SRAM interna: 80 × 40 × 2 B = 6 400 B de color más otros 6 400 de
/// profundidad, **12 800 B en total** por búfer de tile.
///
/// `#[repr(C)]` garantiza que `depth` resida exactamente `6 400` bytes (`+0x1900`) después de
/// `color`, permitiendo direccionar ambos planos desde un solo registro puntero en Xtensa LX7.
#[repr(C)]
pub struct TileBuffer {
    /// Buffer de color en formato RGB565 (16 bits).
    pub color: [u16; TILE_WIDTH * TILE_HEIGHT],
    /// Buffer de profundidad Z a 16 bits (0 = cercano, 65535 = lejano).
    pub depth: [u16; TILE_WIDTH * TILE_HEIGHT],
    /// Máxima profundidad Z escrita hasta el momento en el tile.
    pub max_depth: u16,
    /// Cantidad de píxeles cubiertos con geometría opaca.
    pub opaque_pixels: u16,
    /// Si se activa el rechazo temprano por Z (Early-Z por Tile).
    pub enable_early_z: bool,
    /// Triángulos que el rechazo temprano se ha saltado en este tile.
    ///
    /// Va en el tile y no en las cuentas que devuelve `rasterize`: ver la nota de `raster.rs`.
    pub culled_early_z: u16,
}

impl Default for TileBuffer {
    fn default() -> Self {
        Self {
            color: [0u16; TILE_WIDTH * TILE_HEIGHT],
            depth: [u16::MAX; TILE_WIDTH * TILE_HEIGHT],
            max_depth: 0,
            opaque_pixels: 0,
            enable_early_z: false,
            culled_early_z: 0,
        }
    }
}

impl TileBuffer {
    /// Crea un nuevo buffer de tile.
    #[must_use]
    pub fn new() -> Self {
        Self::const_new()
    }

    /// El mismo, utilizable en contexto constante para poder declararlo `static`.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            color: [0u16; TILE_WIDTH * TILE_HEIGHT],
            depth: [u16::MAX; TILE_WIDTH * TILE_HEIGHT],
            max_depth: 0,
            opaque_pixels: 0,
            enable_early_z: false,
            culled_early_z: 0,
        }
    }

    /// Limpia solo el buffer de color a un color de fondo.
    pub fn clear_color(&mut self, clear_color: u16) {
        self.color.fill(clear_color);
    }

    /// Limpia el buffer de color con un degradado vertical de cielo entre `top_rgb565` (fila 0 de
    /// la pantalla lógica) y `bottom_rgb565` (fila `HEIGHT - 1`).
    ///
    /// Cuando ambos colores coinciden cae directamente a [`TileBuffer::clear_color`], conservando
    /// cero sobrecoste y los checksums exactos de todos los bancos sintéticos.
    #[inline]
    pub fn clear_sky_gradient(&mut self, ty: usize, top_rgb565: u16, bottom_rgb565: u16) {
        if top_rgb565 == bottom_rgb565 {
            self.clear_color(top_rgb565);
            return;
        }

        let r0 = u32::from((top_rgb565 >> 11) & 0x1F);
        let g0 = u32::from((top_rgb565 >> 5) & 0x3F);
        let b0 = u32::from(top_rgb565 & 0x1F);

        let r1 = u32::from((bottom_rgb565 >> 11) & 0x1F);
        let g1 = u32::from((bottom_rgb565 >> 5) & 0x3F);
        let b1 = u32::from(bottom_rgb565 & 0x1F);

        let max_y = (crate::geometry::HEIGHT.saturating_sub(1)).max(1) as u32;
        let half = max_y / 2;

        for fila in 0..TILE_HEIGHT {
            let t = ((ty + fila) as u32).min(max_y);
            let inv_t = max_y - t;
            let r = ((r0 * inv_t + r1 * t + half) / max_y) as u16;
            let g = ((g0 * inv_t + g1 * t + half) / max_y) as u16;
            let b = ((b0 * inv_t + b1 * t + half) / max_y) as u16;
            let color_fila = (r << 11) | (g << 5) | b;
            let inicio = fila * TILE_WIDTH;
            self.color[inicio..inicio + TILE_WIDTH].fill(color_fila);
        }
    }

    /// Limpia el buffer de color proyectando la ventana panorámica de `90°` de un skybox `128×128`
    /// RGB565 de SM64 (`src/game/skybox.c:127-177`: `SKYBOX_WIDTH = 4 * SCREEN_WIDTH`, por lo que
    /// la pantalla abarca `32×32` téxeles del panorama completo de `128×128`).
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    pub fn clear_skybox(
        &mut self,
        tx: usize,
        ty: usize,
        skybox: &[u16],
        cam_yaw: i16,
        cam_pitch: i16,
    ) {
        use rm64_assets::{SKYBOX_DIM, SKYBOX_PIXELS};
        if skybox.len() < SKYBOX_PIXELS {
            return;
        }

        const VENTANA_Q16: i32 = 32 << 16;
        const PASO_X_Q16: i32 = VENTANA_Q16 / (crate::geometry::WIDTH as i32);
        const PASO_Y_Q16: i32 = VENTANA_Q16 / (crate::geometry::HEIGHT as i32);

        // `calculate_skybox_scaled_x`: `yaw` `0..65536` recorre los 128 téxeles en sentido inverso.
        let yaw_u = u32::from(cam_yaw as u16);
        let x_izq_q16 = ((128 << 16) - ((yaw_u * 128) as i32)) & ((128 << 16) - 1);

        // `calculate_skybox_scaled_y`: con `pitch == 0` el borde superior arranca en 3 octavos
        // (`48` de `128`), centrando el horizonte en `v = 64`; mirar arriba (`pitch > 0`) sube hacia 0.
        let pitch_q16 = i32::from(cam_pitch) * 128;
        let v_top_q16 = ((48 << 16) - pitch_q16).clamp(0, 96 << 16);

        let mut u_cols = [0_usize; TILE_WIDTH];
        let mut u_q16 = x_izq_q16 + (tx as i32) * PASO_X_Q16;
        for col in &mut u_cols {
            *col = ((u_q16 >> 16) as usize) & (SKYBOX_DIM - 1);
            u_q16 += PASO_X_Q16;
        }

        let mut v_q16 = v_top_q16 + (ty as i32) * PASO_Y_Q16;
        for fila in 0..TILE_HEIGHT {
            let v = ((v_q16 >> 16).clamp(0, (SKYBOX_DIM - 1) as i32)) as usize;
            let fila_sky = &skybox[v * SKYBOX_DIM..(v + 1) * SKYBOX_DIM];
            let dst = &mut self.color[fila * TILE_WIDTH..(fila + 1) * TILE_WIDTH];
            for (d, &u) in dst.iter_mut().zip(&u_cols) {
                *d = fila_sky[u];
            }
            v_q16 += PASO_Y_Q16;
        }
    }

    /// Rellena con el panorama skybox únicamente los píxeles descubiertos (`depth == u16::MAX`),
    /// saltando por completo las filas `100 %` cubiertas por geometría opaca (`row_opaque == 80`).
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    pub fn fill_skybox_uncovered(
        &mut self,
        tx: usize,
        ty: usize,
        skybox: &[u16],
        cam_yaw: i16,
        cam_pitch: i16,
        row_opaque: &[u8; TILE_HEIGHT],
    ) {
        use rm64_assets::{SKYBOX_DIM, SKYBOX_PIXELS};
        if skybox.len() < SKYBOX_PIXELS || self.opaque_pixels >= (TILE_WIDTH * TILE_HEIGHT) as u16 {
            return;
        }

        const VENTANA_Q16: i32 = 32 << 16;
        const PASO_X_Q16: i32 = VENTANA_Q16 / (crate::geometry::WIDTH as i32);
        const PASO_Y_Q16: i32 = VENTANA_Q16 / (crate::geometry::HEIGHT as i32);

        let yaw_u = u32::from(cam_yaw as u16);
        let x_izq_q16 = ((128 << 16) - ((yaw_u * 128) as i32)) & ((128 << 16) - 1);
        let pitch_q16 = i32::from(cam_pitch) * 128;
        let v_top_q16 = ((48 << 16) - pitch_q16).clamp(0, 96 << 16);

        let mut u_cols = [0_usize; TILE_WIDTH];
        let mut u_q16 = x_izq_q16 + (tx as i32) * PASO_X_Q16;
        for col in &mut u_cols {
            *col = ((u_q16 >> 16) as usize) & (SKYBOX_DIM - 1);
            u_q16 += PASO_X_Q16;
        }

        let mut v_q16 = v_top_q16 + (ty as i32) * PASO_Y_Q16;
        for (fila, &op_cnt) in row_opaque.iter().enumerate() {
            if op_cnt < TILE_WIDTH as u8 {
                let v = ((v_q16 >> 16).clamp(0, (SKYBOX_DIM - 1) as i32)) as usize;
                let fila_sky = &skybox[v * SKYBOX_DIM..(v + 1) * SKYBOX_DIM];
                let base = fila * TILE_WIDTH;
                let dst_c = &mut self.color[base..base + TILE_WIDTH];
                let dst_d = &self.depth[base..base + TILE_WIDTH];
                for ((c_slot, &d_val), &u) in dst_c.iter_mut().zip(dst_d).zip(&u_cols) {
                    if d_val == u16::MAX {
                        *c_slot = fila_sky[u];
                    }
                }
            }
            v_q16 += PASO_Y_Q16;
        }
    }

    /// Rellena con color plano únicamente los píxeles descubiertos (`depth == u16::MAX`).
    #[inline]
    pub fn fill_color_uncovered(&mut self, clear_color: u16, row_opaque: &[u8; TILE_HEIGHT]) {
        if self.opaque_pixels >= (TILE_WIDTH * TILE_HEIGHT) as u16 {
            return;
        }
        for (fila, &op_cnt) in row_opaque.iter().enumerate() {
            if op_cnt >= TILE_WIDTH as u8 {
                continue;
            }
            let base = fila * TILE_WIDTH;
            for (c_slot, &d_val) in self.color[base..base + TILE_WIDTH]
                .iter_mut()
                .zip(&self.depth[base..base + TILE_WIDTH])
            {
                if d_val == u16::MAX {
                    *c_slot = clear_color;
                }
            }
        }
    }

    /// Rellena con degradado vertical de cielo únicamente los píxeles descubiertos (`depth == u16::MAX`).
    #[inline]
    pub fn fill_sky_gradient_uncovered(
        &mut self,
        ty: usize,
        top_rgb565: u16,
        bottom_rgb565: u16,
        row_opaque: &[u8; TILE_HEIGHT],
    ) {
        if self.opaque_pixels >= (TILE_WIDTH * TILE_HEIGHT) as u16 {
            return;
        }
        if top_rgb565 == bottom_rgb565 {
            self.fill_color_uncovered(top_rgb565, row_opaque);
            return;
        }
        let r0 = u32::from((top_rgb565 >> 11) & 0x1F);
        let g0 = u32::from((top_rgb565 >> 5) & 0x3F);
        let b0 = u32::from(top_rgb565 & 0x1F);
        let r1 = u32::from((bottom_rgb565 >> 11) & 0x1F);
        let g1 = u32::from((bottom_rgb565 >> 5) & 0x3F);
        let b1 = u32::from(bottom_rgb565 & 0x1F);
        let max_y = (crate::geometry::HEIGHT.saturating_sub(1)).max(1) as u32;
        let half = max_y / 2;

        for (fila, &op_cnt) in row_opaque.iter().enumerate() {
            if op_cnt >= TILE_WIDTH as u8 {
                continue;
            }
            let t = ((ty + fila) as u32).min(max_y);
            let inv_t = max_y - t;
            let r = ((r0 * inv_t + r1 * t + half) / max_y) as u16;
            let g = ((g0 * inv_t + g1 * t + half) / max_y) as u16;
            let b = ((b0 * inv_t + b1 * t + half) / max_y) as u16;
            let color_fila = (r << 11) | (g << 5) | b;
            let base = fila * TILE_WIDTH;
            for (c_slot, &d_val) in self.color[base..base + TILE_WIDTH]
                .iter_mut()
                .zip(&self.depth[base..base + TILE_WIDTH])
            {
                if d_val == u16::MAX {
                    *c_slot = color_fila;
                }
            }
        }
    }

    /// Limpia el tile con la cuadrícula `4×3` de 12 mosaicos `80×80` de portada (`"SUPER MARIO 64"`
    /// y `"GAME OVER"`, `src/menu/intro_geo.c:218-268`), remuestreando `320×240` a `240×160` en IRAM
    /// sin divisiones enteras por píxel.
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    pub fn clear_title_backdrop(
        &mut self,
        tx: usize,
        ty: usize,
        cells_12: &[u8; 12],
        sm64_tile: Option<&[u16]>,
        gameover_tile: Option<&[u16]>,
    ) {
        use rm64_assets::{TITLE_BG_TILE_DIM, TITLE_BG_TILE_PIXELS};
        let (Some(t0), Some(t1)) = (
            sm64_tile.filter(|s| s.len() >= TITLE_BG_TILE_PIXELS),
            gameover_tile.filter(|s| s.len() >= TITLE_BG_TILE_PIXELS),
        ) else {
            let es_go = cells_12.iter().filter(|&&c| c != 0).count() > 6;
            self.clear_sky_gradient(ty, if es_go { 0x3000 } else { 0x0010 }, 0x0004);
            return;
        };

        let t0 = &t0[..TITLE_BG_TILE_PIXELS];
        let t1 = &t1[..TITLE_BG_TILE_PIXELS];

        // Precalcular las 80 columnas una sola vez por tile (`320 / 240 == 4 / 3`).
        let mut col_cell = [0_u8; TILE_WIDTH];
        let mut col_lx = [0_u8; TILE_WIDTH];
        for fx in 0..TILE_WIDTH {
            let sx = tx + fx;
            let nx = ((sx * 4) / 3).min(319);
            col_cell[fx] = (nx / TITLE_BG_TILE_DIM).min(3) as u8;
            col_lx[fx] = (nx % TITLE_BG_TILE_DIM) as u8;
        }

        for fila in 0..TILE_HEIGHT {
            let sy = ty + fila;
            // `240 / 160 == 3 / 2`: exacto con desplazamiento, cero divisiones.
            let ny = ((sy * 3) >> 1).min(239);
            let cell_row = (ny / TITLE_BG_TILE_DIM).min(2);
            let row_base = (ny % TITLE_BG_TILE_DIM) * TITLE_BG_TILE_DIM;
            let dst = &mut self.color[fila * TILE_WIDTH..(fila + 1) * TILE_WIDTH];

            for fx in 0..TILE_WIDTH {
                let kind = cells_12[cell_row * 4 + usize::from(col_cell[fx])];
                let idx = (row_base + usize::from(col_lx[fx])) & (TITLE_BG_TILE_PIXELS - 1);
                dst[fx] = if kind == 0 { t0[idx] } else { t1[idx] };
            }
        }
    }

    /// Copia directamente la región `80×40` de la imagen final `cake.png` (`240×160` RGB565).
    pub fn clear_ending_cake(&mut self, tx: usize, ty: usize, cake: Option<&[u16]>) {
        let Some(cake) = cake.filter(|c| c.len() >= rm64_assets::ENDING_CAKE_PIXELS) else {
            self.clear_sky_gradient(ty, 0x318C, 0x73AE);
            return;
        };
        for fila in 0..TILE_HEIGHT {
            let sy = (ty + fila).min(crate::geometry::HEIGHT - 1);
            let ini_src = sy * crate::geometry::WIDTH + tx;
            let fin_src = ini_src + TILE_WIDTH;
            let dst = &mut self.color[fila * TILE_WIDTH..(fila + 1) * TILE_WIDTH];
            dst.copy_from_slice(&cake[ini_src..fin_src]);
        }
    }

    /// Limpia solo el Z-buffer a `u16::MAX`.
    pub fn clear_depth(&mut self) {
        self.depth.fill(u16::MAX);
        self.max_depth = 0;
        self.opaque_pixels = 0;
        self.culled_early_z = 0;
    }

    /// Comprueba si un triángulo con profundidad mínima `z_min` queda totalmente ocluido (Early-Z).
    #[inline]
    pub fn should_cull_early_z(&self, z_min: u16) -> bool {
        self.enable_early_z
            && (self.opaque_pixels as usize) >= (TILE_WIDTH * TILE_HEIGHT)
            && z_min > self.max_depth
    }

    /// Limpia el buffer de color a un color de fondo y resetea el Z-buffer a `u16::MAX`.
    pub fn clear(&mut self, clear_color: u16) {
        self.clear_color(clear_color);
        self.clear_depth();
    }

    /// Escribe un píxel si pasa el test de Z-buffer (menor profundidad = más cercano).
    #[inline]
    pub fn draw_pixel(&mut self, x: usize, y: usize, z: u16, pixel_color: u16) {
        self.draw_pixel_contado(x, y, z, pixel_color);
    }

    /// Igual que [`TileBuffer::draw_pixel`], pero dice si llegó a escribir.
    ///
    /// **El número que devuelve es el que hay que medir.** Un rasterizador que evalúa muchos
    /// píxeles y escribe pocos está dibujando de atrás hacia delante, y eso no se arregla
    /// optimizando el bucle: se arregla ordenando. Sin este dato, las dos situaciones se ven
    /// Escribe un píxel por índice directo si pasa el test de Z-buffer.
    #[inline]
    pub fn draw_pixel_idx_contado(&mut self, idx: usize, z: u16, pixel_color: u16) -> bool {
        if z <= self.depth[idx] {
            if self.depth[idx] == u16::MAX {
                self.opaque_pixels += 1;
            }
            self.depth[idx] = z;
            self.color[idx] = pixel_color;
            if z > self.max_depth {
                self.max_depth = z;
            }
            true
        } else {
            false
        }
    }

    /// Escribe un píxel por coordenadas 2D si pasa el test de Z-buffer.
    #[inline]
    pub fn draw_pixel_contado(&mut self, x: usize, y: usize, z: u16, pixel_color: u16) -> bool {
        if x < TILE_WIDTH && y < TILE_HEIGHT {
            self.draw_pixel_idx_contado(y * TILE_WIDTH + x, z, pixel_color)
        } else {
            false
        }
    }

    /// Mezcla un píxel translúcido por índice directo.
    #[inline]
    pub fn blend_pixel_idx_contado(
        &mut self,
        idx: usize,
        z: u16,
        pixel_color: u16,
        alpha: u8,
    ) -> bool {
        if z > self.depth[idx] {
            return false;
        }
        self.color[idx] = mezcla_rgb565(pixel_color, self.color[idx], alpha);
        true
    }

    /// Mezcla un píxel translúcido por coordenadas 2D.
    #[inline]
    pub fn blend_pixel_contado(
        &mut self,
        x: usize,
        y: usize,
        z: u16,
        pixel_color: u16,
        alpha: u8,
    ) -> bool {
        if x < TILE_WIDTH && y < TILE_HEIGHT {
            self.blend_pixel_idx_contado(y * TILE_WIDTH + x, z, pixel_color, alpha)
        } else {
            false
        }
    }
}

/// Bytes que ocupa media unidad de tile ya expandida 2× en RGB565 big-endian (`12 800 B`).
pub const MITAD_TILE_BYTES: usize =
    (TILE_WIDTH * crate::geometry::UPSCALE) * ((TILE_HEIGHT / 2) * crate::geometry::UPSCALE) * 2;

/// Ventana rectangular inclusiva (`[x0..=x1] × [y0..=y1]`) para comandos MIPI `CASET`/`RASET`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VentanaPanel {
    /// Columna inicial inclusiva (`CASET` inicio).
    pub x0: u16,
    /// Fila inicial inclusiva (`RASET` inicio).
    pub y0: u16,
    /// Columna final inclusiva (`CASET` fin).
    pub x1: u16,
    /// Fila final inclusiva (`RASET` fin).
    pub y1: u16,
}

/// Calcula la ventana nativa en retrato `320×480` (`xp = 319 - yl`, `yp = xl`) correspondiente
/// a `mitad` (`0` o `1`) del `tile_idx` (`0..12`) tras escalar `240×160 -> 480×320` apaisado.
#[must_use]
pub const fn ventana_mitad_retrato_320x480(tile_idx: usize, mitad: usize) -> Option<VentanaPanel> {
    if tile_idx >= crate::geometry::TILE_COUNT || mitad >= 2 {
        return None;
    }

    let tiles_por_fila = crate::geometry::WIDTH / TILE_WIDTH;
    let filas_de_tiles = crate::geometry::HEIGHT / TILE_HEIGHT;
    let ancho_2x = TILE_WIDTH * crate::geometry::UPSCALE; // 160 en xl -> alto del tile en yp
    let alto_2x = TILE_HEIGHT * crate::geometry::UPSCALE; // 80 en yl -> ancho del tile en xp
    let mitad_2x = ancho_2x / 2; // 80 filas de retrato por medio tile

    let col = tile_idx % tiles_por_fila;
    let fila = tile_idx / tiles_por_fila;

    let x0 = ((filas_de_tiles - 1 - fila) * alto_2x) as u16;
    let x1 = x0 + (alto_2x as u16 - 1);
    let y0 = (col * ancho_2x + mitad * mitad_2x) as u16;
    let y1 = y0 + (mitad_2x as u16 - 1);

    Some(VentanaPanel { x0, y0, x1, y1 })
}

/// Expande 2× y rota 90° (`xp = 319 - yl`, `yp = xl`) la mitad horizontal `mitad` (`0` o `1`) de
/// un tile `80×40` hacia un búfer DMA de `80×80` píxeles RGB565 big-endian (`12 800 B`) para un
/// panel nativo en retrato `320×480` (`MADCTL = 0x00`).
///
/// Cuando `destino` está alineado a 4 bytes (`DMA_BUFFER_ALINEADO`), escribe palabras `u32`
/// completas (2 píxeles big-endian por instrucción `s32i`) desde IRAM (`.rwtext`).
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
pub fn expande_mitad_retrato_320x480(
    destino: &mut [u8],
    src: &[u16; TILE_WIDTH * TILE_HEIGHT],
    mitad: usize,
) -> bool {
    if mitad >= 2 || destino.len() < MITAD_TILE_BYTES {
        return false;
    }

    let mitad_cols = TILE_WIDTH / 2; // 40 columnas de origen -> 80 filas de retrato
    let sx_base = mitad * mitad_cols;

    if (destino.as_ptr() as usize).is_multiple_of(core::mem::align_of::<u32>()) {
        // SAFETY: `destino.len() >= MITAD_TILE_BYTES` (3 200 palabras `u32`) y su puntero está
        // alineado a `align_of::<u32>()`. Procesar parejas de columnas `(sx, sx + 1)` escribiendo
        // directamente las 4 filas de retrato (`+0`, `+160`, `+320`, `+480` B) con `s32i` elimina
        // las 960 copias `memcpy` intermedias por fotograma conservando salida idéntica bit a bit.
        unsafe {
            let dst_ptr = destino.as_mut_ptr().cast::<u32>();
            let src_ptr = src.as_ptr();
            let fila_words = TILE_HEIGHT; // 40 u32 por fila de retrato (160 B)
            for pair in 0..(mitad_cols / 2) {
                let sx = sx_base + pair * 2;
                let row0_ptr = dst_ptr.add(pair * 4 * fila_words);
                for ky in 0..TILE_HEIGHT {
                    let sy = (TILE_HEIGHT - 1) - ky;
                    let s = src_ptr.add(sy * TILE_WIDTH + sx);
                    let [h0, l0] = s.read().to_be_bytes();
                    let [h1, l1] = s.add(1).read().to_be_bytes();
                    let w0 = u32::from_ne_bytes([h0, l0, h0, l0]);
                    let w1 = u32::from_ne_bytes([h1, l1, h1, l1]);
                    let p = row0_ptr.add(ky);
                    p.write(w0);
                    p.add(fila_words).write(w0);
                    p.add(fila_words * 2).write(w1);
                    p.add(fila_words * 3).write(w1);
                }
            }
        }
        return true;
    }

    let fila_retrato_bytes = (TILE_HEIGHT * crate::geometry::UPSCALE) * 2; // 80 px * 2 B = 160 B
    for kx in 0..mitad_cols {
        let sx = sx_base + kx;
        let base = kx * 2 * fila_retrato_bytes;

        for ky in 0..TILE_HEIGHT {
            let sy = (TILE_HEIGHT - 1) - ky;
            let [alto, bajo] = src[sy * TILE_WIDTH + sx].to_be_bytes();
            let o = base + ky * 4;
            destino[o] = alto;
            destino[o + 1] = bajo;
            destino[o + 2] = alto;
            destino[o + 3] = bajo;
        }

        let (arriba, abajo) = destino.split_at_mut(base + fila_retrato_bytes);
        abajo[..fila_retrato_bytes].copy_from_slice(&arriba[base..base + fila_retrato_bytes]);
    }

    true
}

/// Mezcla dos colores RGB565: `src·a + dst·(1-a)`, canal a canal.
///
/// `alpha` va de 0 (todo el fondo) a 255 (todo el frente). El producto se hace en `u32` y se
/// divide por 255 con el truco de `(v * 257 + 257) >> 16`, que da el mismo resultado que dividir
/// y no necesita división: en el Xtensa no hay divisor entero y una división de verdad costaría
/// más que el resto del píxel junto.
#[inline(always)]
#[must_use]
pub const fn mezcla_rgb565(src: u16, dst: u16, alpha: u8) -> u16 {
    let a = alpha as u32;
    let ia = 255 - a;

    let r = canal(
        ((src >> 11) & 0x1F) as u32,
        ((dst >> 11) & 0x1F) as u32,
        a,
        ia,
    );
    let g = canal(
        ((src >> 5) & 0x3F) as u32,
        ((dst >> 5) & 0x3F) as u32,
        a,
        ia,
    );
    let b = canal((src & 0x1F) as u32, (dst & 0x1F) as u32, a, ia);

    (((r & 0x1F) << 11) | ((g & 0x3F) << 5) | (b & 0x1F)) as u16
}

/// Un canal mezclado: `(s·a + d·(255-a)) / 255`, sin dividir.
///
/// El `(v * 257 + 257) >> 16` da exactamente `v / 255` para todo `v` que salga de aquí. Importa
/// que sea exacto y no aproximado: con `>> 8` en vez de dividir, un alfa de 255 no devuelve el
/// color de origen sino uno un paso más oscuro, y una superficie opaca dibujada en la capa
/// translúcida saldría gris.
#[inline(always)]
const fn canal(s: u32, d: u32, a: u32, ia: u32) -> u32 {
    let v = s * a + d * ia;
    (v * 257 + 257) >> 16
}

#[cfg(test)]
mod tests_mezcla {
    use super::*;

    /// **Alfa 255 devuelve el color de origen, bit a bit.**
    ///
    /// Es la propiedad que se pierde si la división por 255 se aproxima con `>> 8`: un opaco
    /// dibujado en la capa translúcida saldría un paso más oscuro, y una superficie entera
    /// cambiaría de color según la capa en la que le tocara ir.
    #[test]
    fn el_opaco_no_pierde_ni_un_bit() {
        for src in [0x0000u16, 0xFFFF, 0xF800, 0x07E0, 0x001F, 0x8410, 0x1234] {
            assert_eq!(mezcla_rgb565(src, 0x0000, 255), src, "src {src:#06X}");
            assert_eq!(mezcla_rgb565(src, 0xFFFF, 255), src, "sobre blanco");
        }
    }

    /// **Alfa 0 devuelve el fondo, bit a bit.**
    #[test]
    fn el_invisible_no_toca_el_fondo() {
        for dst in [0x0000u16, 0xFFFF, 0xF800, 0x07E0, 0x4321] {
            assert_eq!(mezcla_rgb565(0xFFFF, dst, 0), dst, "dst {dst:#06X}");
        }
    }

    /// **A media mezcla, cada canal queda a medias.**
    #[test]
    fn a_la_mitad_queda_a_la_mitad() {
        // Blanco sobre negro al 50%: cada canal a la mitad de su rango.
        let m = mezcla_rgb565(0xFFFF, 0x0000, 128);
        let (r, g, b) = ((m >> 11) & 0x1F, (m >> 5) & 0x3F, m & 0x1F);
        assert!((15..=16).contains(&r), "rojo {r}");
        assert!((31..=32).contains(&g), "verde {g}");
        assert!((15..=16).contains(&b), "azul {b}");
    }

    /// **Lo translúcido compara profundidad pero no la escribe.**
    ///
    /// Es la diferencia entre `RM_AA_ZB_XLU_SURF` y `RM_AA_ZB_OPA_SURF` en la referencia. Sin
    /// ella, un cristal taparía por Z justo lo que se ve a través de él.
    #[test]
    fn lo_translucido_no_escribe_profundidad() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Un opaco lejano fija la profundidad.
        assert!(tile.draw_pixel_contado(4, 4, 5000, 0xF800));

        // Un translúcido más cerca pinta y NO baja la profundidad.
        assert!(tile.blend_pixel_contado(4, 4, 1000, 0xFFFF, 128));

        // Así que otro translúcido a media distancia sigue pasando el test.
        assert!(
            tile.blend_pixel_contado(4, 4, 3000, 0x001F, 128),
            "el cristal no debe tapar por Z"
        );

        // Y uno por detrás del opaco sigue rechazándose.
        assert!(!tile.blend_pixel_contado(4, 4, 9000, 0x07E0, 255));
    }

    /// **Un translúcido sobre el fondo se mezcla con el fondo, no lo sustituye.**
    #[test]
    fn el_cristal_deja_ver_lo_de_detras() {
        let mut tile = TileBuffer::new();
        tile.clear(0xF800); // rojo

        tile.blend_pixel_contado(2, 2, 100, 0x001F, 128); // azul a medias
        let c = tile.color[2 * TILE_WIDTH + 2];

        assert_ne!(c, 0xF800, "algo tiene que haber cambiado");
        assert_ne!(c, 0x001F, "pero no lo sustituye del todo");
        assert!((c >> 11) & 0x1F > 0, "queda rojo del fondo");
        assert!(c & 0x1F > 0, "y azul del frente");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tile_zbuffer_pasa_el_mas_cercano() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Escribir píxel lejano (z = 5000)
        tile.draw_pixel(10, 10, 5000, 0xF800); // Rojo
        assert_eq!(tile.color[10 * TILE_WIDTH + 10], 0xF800);

        // Escribir píxel más cercano (z = 2000) -> Debe sobreescribir
        tile.draw_pixel(10, 10, 2000, 0x07E0); // Verde
        assert_eq!(tile.color[10 * TILE_WIDTH + 10], 0x07E0);

        // Escribir píxel más lejano (z = 3000) -> Debe descartarse
        tile.draw_pixel(10, 10, 3000, 0x001F); // Azul
        assert_eq!(tile.color[10 * TILE_WIDTH + 10], 0x07E0);
    }

    #[test]
    fn retrato_320x480_particiona_sin_huecos_ni_solapes_y_alinea_a_4() {
        let mut cobertura = [[0u8; 320]; 480];
        for tile_idx in 0..12 {
            for mitad in 0..2 {
                let v = ventana_mitad_retrato_320x480(tile_idx, mitad)
                    .expect("los 12 tiles y sus 2 mitades deben producir ventana valida");
                assert_eq!(v.x0 % 4, 0, "ST77922 dual-gate exige x0 multiplo de 4");
                assert_eq!(
                    (v.x1 - v.x0 + 1) % 4,
                    0,
                    "ST77922 dual-gate exige ancho multiplo de 4"
                );
                assert_eq!(v.x1 - v.x0 + 1, 80);
                assert_eq!(v.y1 - v.y0 + 1, 80);
                for fila in &mut cobertura[v.y0 as usize..=v.y1 as usize] {
                    for celda in &mut fila[v.x0 as usize..=v.x1 as usize] {
                        *celda += 1;
                    }
                }
            }
        }
        for (yp, fila) in cobertura.iter().enumerate() {
            for (xp, &veces) in fila.iter().enumerate() {
                assert_eq!(
                    veces, 1,
                    "pixel retrato ({xp}, {yp}) cubierto {veces} veces"
                );
            }
        }
        assert!(ventana_mitad_retrato_320x480(12, 0).is_none());
        assert!(ventana_mitad_retrato_320x480(0, 2).is_none());
    }

    #[test]
    fn expande_mitad_retrato_320x480_preserva_orientacion_2x_y_big_endian() {
        let mut gram = [[0u16; 320]; 480];
        let mut buf = [0u8; MITAD_TILE_BYTES];

        for tile_idx in 0..12 {
            let mut src = [0u16; TILE_WIDTH * TILE_HEIGHT];
            for sy in 0..TILE_HEIGHT {
                for sx in 0..TILE_WIDTH {
                    let gx = (tile_idx % 3) * TILE_WIDTH + sx;
                    let gy = (tile_idx / 3) * TILE_HEIGHT + sy;
                    src[sy * TILE_WIDTH + sx] = ((gx as u16) << 8) ^ (gy as u16) ^ 0xA500;
                }
            }

            for mitad in 0..2 {
                let v = ventana_mitad_retrato_320x480(tile_idx, mitad).unwrap();
                assert!(expande_mitad_retrato_320x480(&mut buf, &src, mitad));

                let mut offset = 0;
                for fila in &mut gram[v.y0 as usize..=v.y1 as usize] {
                    for celda in &mut fila[v.x0 as usize..=v.x1 as usize] {
                        *celda = u16::from_be_bytes([buf[offset], buf[offset + 1]]);
                        offset += 2;
                    }
                }
                assert_eq!(offset, MITAD_TILE_BYTES);
            }
        }

        // Verifica los 153 600 píxeles lógicos apaisados (480×320) contra (xp = 319 - yl, yp = xl)
        for yl in 0..320usize {
            for xl in 0..480usize {
                let gx = xl / 2;
                let gy = yl / 2;
                let esperado = ((gx as u16) << 8) ^ (gy as u16) ^ 0xA500;
                let xp = 319 - yl;
                let yp = xl;
                assert_eq!(
                    gram[yp][xp], esperado,
                    "divergencia en apaisado ({xl}, {yl}) -> retrato ({xp}, {yp})"
                );
            }
        }

        let dummy = [0u16; TILE_WIDTH * TILE_HEIGHT];
        assert!(!expande_mitad_retrato_320x480(&mut buf, &dummy, 2));
        assert!(!expande_mitad_retrato_320x480(
            &mut buf[..MITAD_TILE_BYTES - 1],
            &dummy,
            0
        ));
    }
}
