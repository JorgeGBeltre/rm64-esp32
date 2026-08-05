//! Buffer de tile en SRAM interna para rasterizado y Z-buffer.
//!
//! Reimplementación conforme a ADR-006 (Sort-middle por tiles de 80x40).

use crate::geometry::{TILE_HEIGHT, TILE_WIDTH};

/// Buffer de color y profundidad de un tile individual (80×40 píxeles).
///
/// Memoria fija en SRAM interna: 80 × 40 × 2 B = 6 400 B de color más otros 6 400 de
/// profundidad, **12 800 B en total** por búfer de tile.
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

/// Mezcla dos colores RGB565: `src·a + dst·(1-a)`, canal a canal.
///
/// `alpha` va de 0 (todo el fondo) a 255 (todo el frente). El producto se hace en `u32` y se
/// divide por 255 con el truco de `(v * 257 + 257) >> 16`, que da el mismo resultado que dividir
/// y no necesita división: en el Xtensa no hay divisor entero y una división de verdad costaría
/// más que el resto del píxel junto.
#[inline]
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
#[inline]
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
}
