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
    pub fn add_triangle(&mut self, tri_idx: u16, tri: &ScreenTriangle) -> bool {
        let min_x = tri.v0[0].min(tri.v1[0]).min(tri.v2[0]);
        let max_x = tri.v0[0].max(tri.v1[0]).max(tri.v2[0]);
        let min_y = tri.v0[1].min(tri.v1[1]).min(tri.v2[1]);
        let max_y = tri.v0[1].max(tri.v1[1]).max(tri.v2[1]);

        // Culling básico fuera de pantalla
        if max_x < 0.0 || min_x >= WIDTH as f32 || max_y < 0.0 || min_y >= HEIGHT as f32 {
            return false;
        }

        let tile_min_x = ((min_x.max(0.0) as usize) / TILE_WIDTH).min(2);
        let tile_max_x = ((max_x.max(0.0) as usize) / TILE_WIDTH).min(2);
        let tile_min_y = ((min_y.max(0.0) as usize) / TILE_HEIGHT).min(3);
        let tile_max_y = ((max_y.max(0.0) as usize) / TILE_HEIGHT).min(3);

        for ty in tile_min_y..=tile_max_y {
            for tx in tile_min_x..=tile_max_x {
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
}
