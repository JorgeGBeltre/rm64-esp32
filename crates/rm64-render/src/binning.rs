//! Clasificación por tiles (Binning) para el rasterizador sort-middle.
//!
//! Asigna triángulos a las 12 bin lists (12 tiles de 80x40) según su bounding box.

use crate::budget::BIN_CAPACITY;
use crate::geometry::{HEIGHT, TILE_COUNT, TILE_HEIGHT, TILE_WIDTH, WIDTH};

/// Triángulo proyectado en espacio de pantalla 2D.
///
/// # Las UV no están aquí, y el motivo es de rendimiento medido
///
/// Estuvieron: eran tres `[i16; 2]` dentro de esta estructura, y la dejaban en **52 bytes**. Como
/// hay [`MAX_VISIBLE_TRIS`](crate::budget::MAX_VISIBLE_TRIS) de estos, esos doce bytes eran 14 KiB
/// de conjunto de trabajo que el bucle de rasterizado recorre por triángulo y por tile.
///
/// La placa lo notó: **111,51 → 122,22 ciclos por píxel, un 9,6 % peor**, en la misma escena que
/// no tiene ni una textura. Las UV valían cero, el bloque de interpolación ni se ejecutaba, y aun
/// así costaban — por estar ahí, no por leerse.
///
/// Ahora viven en un array paralelo del renderizador, que solo se toca cuando el frame trae
/// alguna malla texturada. Ver `SoftwareRenderer::uvs`.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTriangle {
    /// Vértice 0 (x, y, z en coordenadas de pantalla).
    pub v0: [f32; 3],
    /// Vértice 1.
    pub v1: [f32; 3],
    /// Vértice 2.
    pub v2: [f32; 3],
    /// Color RGB565 del triángulo.
    pub color: u16,
    /// Opacidad, de 0 (invisible) a 255 (opaco).
    pub alpha: u8,
    /// La capa de render, como número de [`rm64_assets::Layer`].
    pub layer: u8,
}

/// Las tres coordenadas UV de un triángulo, en el orden de sus vértices.
///
/// Vive fuera de [`ScreenTriangle`] a propósito. Ver la nota de esa estructura.
pub type TriUv = [[i16; 2]; 3];

/// Un triángulo sin textura: las tres coordenadas a cero.
pub const SIN_UV: TriUv = [[0, 0], [0, 0], [0, 0]];

/// Empaqueta tres coordenadas UV de N64 en formato S10.5 (`32` unidades = `1` téxel) junto con el
/// índice `tex_id` (`0..4094`) dentro de los `12` bytes existentes de [`TriUv`] (`0 B` extra en SRAM).
///
/// Conserva el rango completo `i16` (`[-32768, 32767]` -> `±1024` téxeles con precisión de `1/8`
/// de téxel en los 14 bits altos `tc & !3`) y reparte `(tex_id + 1)` (12 bits, `1..=4095`,
/// reservando `0` para [`SIN_UV`]) en los 2 bits bajos de las seis coordenadas.
#[inline]
#[must_use]
pub fn pack_tri_uv(uv_s10_5: [[i16; 2]; 3], tex_id: u16) -> TriUv {
    if tex_id >= rm64_assets::TextureDef::PACKED_SIN_TEXTURA {
        return SIN_UV;
    }
    let id = (tex_id + 1) & 0x0FFF;
    let pack = |tc: i16, shift: u32| -> i16 { (tc & !3) | (((id >> shift) & 0x03) as i16) };
    [
        [pack(uv_s10_5[0][0], 0), pack(uv_s10_5[0][1], 2)],
        [pack(uv_s10_5[1][0], 4), pack(uv_s10_5[1][1], 6)],
        [pack(uv_s10_5[2][0], 8), pack(uv_s10_5[2][1], 10)],
    ]
}

/// Desempaqueta un [`TriUv`] codificado con [`pack_tri_uv`], devolviendo las coordenadas en
/// unidades de téxel (`f32`) y el `tex_id` original (`None` si es [`SIN_UV`]).
#[inline]
#[must_use]
pub fn unpack_tri_uv(uv: &TriUv) -> ([[f32; 2]; 3], Option<u16>) {
    let bits = |v: i16, shift: u32| -> u16 { ((v as u16) & 0x03) << shift };
    let raw_id = bits(uv[0][0], 0)
        | bits(uv[0][1], 2)
        | bits(uv[1][0], 4)
        | bits(uv[1][1], 6)
        | bits(uv[2][0], 8)
        | bits(uv[2][1], 10);
    if raw_id == 0 {
        return ([[0.0; 2]; 3], None);
    }
    const INV_32: f32 = 1.0 / 32.0;
    let a_texel = |v: i16| -> f32 { f32::from(v & !3) * INV_32 };
    (
        [
            [a_texel(uv[0][0]), a_texel(uv[0][1])],
            [a_texel(uv[1][0]), a_texel(uv[1][1])],
            [a_texel(uv[2][0]), a_texel(uv[2][1])],
        ],
        Some(raw_id - 1),
    )
}

impl ScreenTriangle {
    /// Crea un triángulo de pantalla.
    #[must_use]
    pub const fn nuevo(
        v0: [f32; 3],
        v1: [f32; 3],
        v2: [f32; 3],
        color: u16,
        alpha: u8,
        layer: u8,
    ) -> Self {
        Self {
            v0,
            v1,
            v2,
            color,
            alpha,
            layer,
        }
    }
}

const _: () = assert!(
    core::mem::size_of::<ScreenTriangle>() == 40,
    "cada byte de aquí se multiplica por MAX_VISIBLE_TRIS y se paga en la placa: \
     con 52 el bench subió un 9,6 %"
);

/// Contenedor de listas de binning para los 12 tiles (6 KB en SRAM interna).
pub struct TileBinning {
    /// Índices de triángulos asignados a cada uno de los 12 tiles.
    bins: [[u16; BIN_CAPACITY]; TILE_COUNT],
    /// Cantidad de triángulos asignados a cada tile.
    counts: [usize; TILE_COUNT],
    /// Triangulo-tiles que no cupieron en su bin. Ver `add_triangle`.
    desbordados: u32,
}

impl Default for TileBinning {
    fn default() -> Self {
        Self {
            bins: [[0u16; BIN_CAPACITY]; TILE_COUNT],
            counts: [0usize; TILE_COUNT],
            desbordados: 0,
        }
    }
}

impl TileBinning {
    /// Sin ningún triángulo, utilizable en contexto constante.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            bins: [[0u16; BIN_CAPACITY]; TILE_COUNT],
            counts: [0usize; TILE_COUNT],
            desbordados: 0,
        }
    }

    /// Limpia todas las listas de binning antes de procesar el frame.
    pub fn clear(&mut self) {
        self.counts.fill(0);
        self.desbordados = 0;
    }

    /// Cuántas parejas triángulo-tile no cupieron en su bin este frame.
    ///
    /// Son parejas y no triángulos: uno que cruza cuatro tiles y no cabe en ninguno suma cuatro.
    /// Lo que interesa saber es si el tope aprieta, y para eso el número crudo vale.
    #[must_use]
    pub const fn desbordados(&self) -> u32 {
        self.desbordados
    }

    /// Asigna un triángulo a los tiles que solapa su bounding box 2D. Devuelve false si quedó fuera de pantalla.
    #[inline(always)]
    pub fn add_triangle(&mut self, tri_idx: u16, tri: &ScreenTriangle) -> bool {
        use crate::{fmax, fmin};
        let min_x = fmin(fmin(tri.v0[0], tri.v1[0]), tri.v2[0]);
        let max_x = fmax(fmax(tri.v0[0], tri.v1[0]), tri.v2[0]);
        let min_y = fmin(fmin(tri.v0[1], tri.v1[1]), tri.v2[1]);
        let max_y = fmax(fmax(tri.v0[1], tri.v1[1]), tri.v2[1]);
        self.add_triangle_with_bbox(tri_idx, tri, min_x, max_x, min_y, max_y)
    }

    /// Igual que [`TileBinning::add_triangle`] reutilizando la caja envolvente 2D ya calculada por
    /// la fase de geometría para no repetir 8 `fmin`/`fmax` por triángulo visible.
    #[inline(always)]
    pub fn add_triangle_with_bbox(
        &mut self,
        tri_idx: u16,
        tri: &ScreenTriangle,
        min_x: f32,
        max_x: f32,
        min_y: f32,
        max_y: f32,
    ) -> bool {
        // Culling exacto frente a los centros de píxel `(0.5 .. W - 0.5) × (0.5 .. H - 0.5)` con
        // margen `1e-4` frente a redondeo ULP: descarta márgenes y astillas subpíxel que no tocan
        // ningún centro `(ix + 0.5, iy + 0.5)` de la pantalla.
        const LO_BIAS: f32 = 0.4999; // 0.5 - 1e-4
        const HI_BIAS: f32 = 0.5001; // 0.5 + 1e-4
        if max_x < LO_BIAS
            || min_x > (WIDTH as f32 - LO_BIAS)
            || max_y < LO_BIAS
            || min_y > (HEIGHT as f32 - LO_BIAS)
        {
            return false;
        }
        let px_min_x = crate::fmax(min_x + LO_BIAS, 0.0) as usize;
        let px_max_x = ((max_x + HI_BIAS) as usize).min(WIDTH);
        let px_min_y = crate::fmax(min_y + LO_BIAS, 0.0) as usize;
        let px_max_y = ((max_y + HI_BIAS) as usize).min(HEIGHT);
        if px_min_x >= px_max_x || px_min_y >= px_max_y {
            return false;
        }

        const _: () = assert!(
            WIDTH == TILE_WIDTH * 3 && HEIGHT == TILE_HEIGHT * 4,
            "los umbrales directos de columna (0..2) y fila (0..3) asumen rejilla 3x4"
        );
        let col_tile_idx = |px: usize| -> usize {
            if px < TILE_WIDTH {
                0
            } else if px < TILE_WIDTH * 2 {
                1
            } else {
                2
            }
        };
        let fila_tile_idx = |py: usize| -> usize { py / TILE_HEIGHT };

        let tile_min_x = col_tile_idx(px_min_x);
        let tile_max_x = col_tile_idx(px_max_x - 1);
        let tile_min_y = fila_tile_idx(px_min_y);
        let tile_max_y = fila_tile_idx(px_max_y - 1);

        // Vía rápida O(1) para triángulos contenidos en un único tile (`> 75 %` de la escena:
        // extremidades de Mario, actores, árboles, monedas y terreno lejano), evitando el cálculo
        // de aristas, conversiones entero->float y el doble bucle anidado.
        if tile_min_x == tile_max_x && tile_min_y == tile_max_y {
            let tile_idx = tile_min_y * 3 + tile_min_x;
            let count = self.counts[tile_idx];
            if count < BIN_CAPACITY {
                self.bins[tile_idx][count] = tri_idx;
                self.counts[tile_idx] = count + 1;
            } else {
                self.desbordados = self.desbordados.saturating_add(1);
            }
            return true;
        }

        // Descarte exacto por semiplano de arista frente a la esquina óptima del tile cuando la
        // caja 2D abarca al menos `2×2` tiles: elimina tiles esquina fuera de triángulos diagonales
        // (puentes, colinas, taludes) antes de ordenar bins y de iterar 40 líneas en blanco.
        let (usar_aristas, x0, y0, x1, y1, x2, y2) =
            if tile_max_x > tile_min_x && tile_max_y > tile_min_y {
                let (ax0, ay0) = (tri.v0[0], tri.v0[1]);
                let (ax1, ay1) = (tri.v1[0], tri.v1[1]);
                let (ax2, ay2) = (tri.v2[0], tri.v2[1]);
                let area = (ax1 - ax0) * (ay2 - ay0) - (ay1 - ay0) * (ax2 - ax0);
                if area > 0.0 {
                    (true, ax0, ay0, ax1, ay1, ax2, ay2)
                } else if area < 0.0 {
                    (true, ax0, ay0, ax2, ay2, ax1, ay1)
                } else {
                    (false, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
                }
            } else {
                (false, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
            };
        let (dx12, dy12) = (x2 - x1, y2 - y1);
        let (dx20, dy20) = (x0 - x2, y0 - y2);
        let (dx01, dy01) = (x1 - x0, y1 - y0);

        for ty in tile_min_y..=tile_max_y {
            let ry0 = (ty * TILE_HEIGHT) as f32;
            let ry1 = ((ty + 1) * TILE_HEIGHT) as f32;
            for tx in tile_min_x..=tile_max_x {
                if usar_aristas {
                    let rx0 = (tx * TILE_WIDTH) as f32;
                    let rx1 = ((tx + 1) * TILE_WIDTH) as f32;
                    let py12 = if dx12 >= 0.0 { ry1 } else { ry0 };
                    let px12 = if dy12 <= 0.0 { rx1 } else { rx0 };
                    if dx12 * (py12 - y1) - dy12 * (px12 - x1) < -1e-3 {
                        continue;
                    }
                    let py20 = if dx20 >= 0.0 { ry1 } else { ry0 };
                    let px20 = if dy20 <= 0.0 { rx1 } else { rx0 };
                    if dx20 * (py20 - y2) - dy20 * (px20 - x2) < -1e-3 {
                        continue;
                    }
                    let py01 = if dx01 >= 0.0 { ry1 } else { ry0 };
                    let px01 = if dy01 <= 0.0 { rx1 } else { rx0 };
                    if dx01 * (py01 - y0) - dy01 * (px01 - x0) < -1e-3 {
                        continue;
                    }
                }
                let tile_idx = ty * 3 + tx;
                let count = self.counts[tile_idx];
                if count < BIN_CAPACITY {
                    self.bins[tile_idx][count] = tri_idx;
                    self.counts[tile_idx] += 1;
                } else {
                    // **Se descartaba en silencio, y ese es el peor modo de fallo que hay.**
                    //
                    // `MAX_VISIBLE_TRIS` tiene su contador (`FrameStats::dropped`) y este tope no
                    // tenía ninguno: un tile con más de `BIN_CAPACITY` triángulos perdía los
                    // siguientes sin dejar rastro, y el síntoma —un agujero en un trozo de
                    // pantalla y no en otro— no apunta a esta línea.
                    //
                    // Importa ahora porque el número de triángulos por frame ha subido: con la
                    // geometría de Mario arreglada caben más, y lo que antes no llegaba a los 256
                    // por tile puede llegar.
                    self.desbordados = self.desbordados.saturating_add(1);
                }
            }
        }
        true
    }

    /// Obtiene la lista de índices de triángulos asignados a un tile concreto.
    #[must_use]
    pub fn get_tile_triangles(&self, tile_idx: usize) -> &[u16] {
        if tile_idx < TILE_COUNT {
            &self.bins[tile_idx][..self.counts[tile_idx]]
        } else {
            &[]
        }
    }

    /// Acceso mutable a la lista de índices clasificados en `tile_idx` (para ordenación frontal Early-Z).
    pub(crate) fn get_tile_triangles_mut(&mut self, tile_idx: usize) -> &mut [u16] {
        if tile_idx < TILE_COUNT {
            let n = self.counts[tile_idx];
            &mut self.bins[tile_idx][..n]
        } else {
            &mut []
        }
    }

    /// Cuántos triángulos tiene asignados un tile.
    ///
    /// Existe junto a [`TileBinning::get_tile_triangles`] porque el rasterizador necesita
    /// recorrer la lista **mientras escribe en el búfer del tile**, y un préstamo compartido
    /// del binning bloquearía el préstamo mutable del renderizador. Recorrer por índice cuesta
    /// una comprobación de rango por triángulo y evita partir la estructura en dos.
    #[must_use]
    pub const fn tile_len(&self, tile_idx: usize) -> usize {
        if tile_idx < TILE_COUNT {
            self.counts[tile_idx]
        } else {
            0
        }
    }

    /// El triángulo `i` de la lista de un tile.
    #[must_use]
    pub const fn tile_triangle(&self, tile_idx: usize, i: usize) -> Option<u16> {
        if tile_idx < TILE_COUNT && i < self.counts[tile_idx] {
            Some(self.bins[tile_idx][i])
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_binning_asigna_triangulo_al_tile_correcto() {
        let mut binning = TileBinning::default();
        let tri = ScreenTriangle::nuevo(
            [10.0, 10.0, 100.0],
            [50.0, 10.0, 100.0],
            [30.0, 30.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );

        binning.add_triangle(0, &tri);

        // El triángulo cae entero dentro del Tile 0 (0..80, 0..40)
        assert_eq!(binning.get_tile_triangles(0), &[0]);
        assert_eq!(binning.get_tile_triangles(1), &[]);
    }

    #[test]
    fn pack_y_unpack_tri_uv_conservan_tex_id_y_rango_completo_s10_5() {
        let orig = [[-16384, 992], [0, -2048], [32760, 512]];
        let packed = pack_tri_uv(orig, 546);
        assert_ne!(packed, SIN_UV);
        let (uv, id) = unpack_tri_uv(&packed);
        assert_eq!(id, Some(546));
        assert!((uv[0][0] - (-512.0)).abs() < 0.01);
        assert!((uv[0][1] - 31.0).abs() < 0.01);
        assert!((uv[1][1] - (-64.0)).abs() < 0.01);
        assert!((uv[2][0] - 1023.75).abs() < 0.01);

        // Incluso UV todas cero con `tex_id == 0` se distingue de `SIN_UV`.
        let cero = pack_tri_uv([[0, 0]; 3], 0);
        assert_ne!(cero, SIN_UV);
        assert_eq!(unpack_tri_uv(&cero).1, Some(0));
    }

    #[test]
    fn test_binning_descarta_costuras_y_astillas_sin_centros_de_pixel() {
        let mut binning = TileBinning::default();

        // 1. Triángulo que rebasa la frontera `x = 80.0` hasta `80.2`, sin alcanzar el primer
        //    centro de píxel del Tile 1 (`x = 80.5`): solo debe entrar en el Tile 0.
        let costura = ScreenTriangle::nuevo(
            [70.0, 10.0, 100.0],
            [80.2, 10.0, 100.0],
            [75.0, 30.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );
        assert!(binning.add_triangle(0, &costura));
        assert_eq!(binning.get_tile_triangles(0), &[0]);
        assert_eq!(binning.get_tile_triangles(1), &[]);

        // 2. Triángulo que sí alcanza `x = 80.55` (>= `80.5`): entra en Tile 0 y Tile 1.
        let cruza = ScreenTriangle::nuevo(
            [70.0, 10.0, 100.0],
            [80.55, 10.0, 100.0],
            [75.0, 30.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );
        assert!(binning.add_triangle(1, &cruza));
        assert_eq!(binning.get_tile_triangles(0), &[0, 1]);
        assert_eq!(binning.get_tile_triangles(1), &[1]);

        // 3. Astilla en el margen `[0.1..0.4]` antes del primer centro `(0.5, 0.5)`: 0 bins.
        let margen = ScreenTriangle::nuevo(
            [0.1, 0.1, 100.0],
            [0.4, 0.1, 100.0],
            [0.2, 0.4, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );
        assert!(!binning.add_triangle(2, &margen));

        // 4. Astilla inter-tile en `(79.6..80.4)` entre los centros `79.5` y `80.5`: 0 bins.
        let grieta = ScreenTriangle::nuevo(
            [79.6, 10.0, 100.0],
            [80.4, 10.0, 100.0],
            [80.0, 20.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );
        assert!(!binning.add_triangle(3, &grieta));
    }
}
