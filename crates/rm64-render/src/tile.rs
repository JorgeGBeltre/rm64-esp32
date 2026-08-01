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
}

impl Default for TileBuffer {
    fn default() -> Self {
        Self {
            color: [0u16; TILE_WIDTH * TILE_HEIGHT],
            depth: [u16::MAX; TILE_WIDTH * TILE_HEIGHT],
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
        }
    }

    /// Limpia el buffer de color a un color de fondo y resetea el Z-buffer a `u16::MAX`.
    pub fn clear(&mut self, clear_color: u16) {
        self.color.fill(clear_color);
        self.depth.fill(u16::MAX);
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
    /// igual en el perfilador.
    #[inline]
    pub fn draw_pixel_contado(&mut self, x: usize, y: usize, z: u16, pixel_color: u16) -> bool {
        if x < TILE_WIDTH && y < TILE_HEIGHT {
            let idx = y * TILE_WIDTH + x;
            if z <= self.depth[idx] {
                self.depth[idx] = z;
                self.color[idx] = pixel_color;
                return true;
            }
        }
        false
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
