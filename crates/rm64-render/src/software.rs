//! Implementación del motor de renderizado por software sort-middle.
//!
//! Reimplementación conformada a ADR-006, ADR-007 y ADR-016.

use crate::binning::{ScreenTriangle, TileBinning};
use crate::budget::MAX_VISIBLE_TRIS;
use crate::geometry::{HEIGHT, TILE_COUNT, TILE_HEIGHT, TILE_WIDTH, WIDTH};
use crate::tile::TileBuffer;
use crate::Renderer;
use rm64_assets::DrawList;

/// Renderizador por software para ESP32-S3 y PC.
pub struct SoftwareRenderer {
    /// Buffer de trabajo del tile activo en SRAM interna.
    tile_buffer: TileBuffer,
    /// Asignación de triángulos por tiles.
    binning: TileBinning,
    /// Pool estático de triángulos del frame actual.
    triangles: [ScreenTriangle; MAX_VISIBLE_TRIS],
    /// Cantidad de triángulos del frame actual.
    triangle_count: usize,
    /// Color de fondo del frame.
    clear_color: u16,
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        const DUMMY_TRI: ScreenTriangle = ScreenTriangle {
            v0: [0.0, 0.0, 0.0],
            v1: [0.0, 0.0, 0.0],
            v2: [0.0, 0.0, 0.0],
            color: 0,
        };
        Self {
            tile_buffer: TileBuffer::new(),
            binning: TileBinning::default(),
            triangles: [DUMMY_TRI; MAX_VISIBLE_TRIS],
            triangle_count: 0,
            clear_color: 0x0000,
        }
    }
}

impl SoftwareRenderer {
    /// Crea un nuevo renderizador software.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Establece el color de fondo para limpiar los tiles.
    pub fn set_clear_color(&mut self, color: u16) {
        self.clear_color = color;
    }

    /// Rasteriza un tile individual de 80×40 píxeles.
    pub fn render_tile(&mut self, tile_idx: usize) -> &TileBuffer {
        self.tile_buffer.clear(self.clear_color);

        let tx = (tile_idx % 3) * TILE_WIDTH;
        let ty = (tile_idx / 3) * TILE_HEIGHT;

        let tri_indices = self.binning.get_tile_triangles(tile_idx);

        for &idx in tri_indices {
            let tri = &self.triangles[idx as usize];

            // Rasterizado básico de triángulos por bounding box del tile
            let min_x = (tri.v0[0].min(tri.v1[0]).min(tri.v2[0]) as usize).saturating_sub(tx);
            let max_x = ((tri.v0[0].max(tri.v1[0]).max(tri.v2[0]) as usize) - tx).min(TILE_WIDTH);
            let min_y = (tri.v0[1].min(tri.v1[1]).min(tri.v2[1]) as usize).saturating_sub(ty);
            let max_y = ((tri.v0[1].max(tri.v1[1]).max(tri.v2[1]) as usize) - ty).min(TILE_HEIGHT);

            let z_avg = ((tri.v0[2] + tri.v1[2] + tri.v2[2]) / 3.0).clamp(0.0, 65535.0) as u16;

            for y in min_y..max_y {
                for x in min_x..max_x {
                    self.tile_buffer.draw_pixel(x, y, z_avg, tri.color);
                }
            }
        }

        &self.tile_buffer
    }
}

impl Renderer for SoftwareRenderer {
    fn begin_frame(&mut self) {
        self.triangle_count = 0;
        self.binning.clear();
    }

    fn draw(&mut self, list: &DrawList) {
        for cmd in list.cmds() {
            // Transformación simulada y proyección a 240x160
            if self.triangle_count < MAX_VISIBLE_TRIS {
                let x = cmd.transform[3][0] + (WIDTH as f32 / 2.0);
                let y = cmd.transform[3][1] + (HEIGHT as f32 / 2.0);

                let tri = ScreenTriangle {
                    v0: [x - 10.0, y - 10.0, 500.0],
                    v1: [x + 10.0, y - 10.0, 500.0],
                    v2: [x, y + 10.0, 500.0],
                    color: 0xF800, // Rojo por defecto
                };

                let idx = self.triangle_count as u16;
                self.triangles[self.triangle_count] = tri;
                self.triangle_count += 1;

                self.binning.add_triangle(idx, &tri);
            }
        }
    }

    fn end_frame(&mut self) {
        // En el target, este método dispara la tubería DMA para los 12 tiles (ADR-016 y ADR-017).
        for tile_idx in 0..TILE_COUNT {
            let _buffer = self.render_tile(tile_idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_software_renderer_ejecuta_frame_completo() {
        let mut renderer = SoftwareRenderer::new();
        let list = DrawList::new();

        renderer.begin_frame();
        renderer.draw(&list);
        renderer.end_frame();
    }
}
