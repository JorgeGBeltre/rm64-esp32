//! Trait `Renderer` y rasterizador sort-middle por tiles.
//!
//! # La restricción que origina toda la arquitectura
//!
//! El ESP32-S3 no tiene GPU. Un framebuffer de 480×320 RGB565 son 307 KB y un
//! Z-buffer otros 307 KB: no caben en los ~400 KB de SRAM interna.
//!
//! La alternativa obvia — framebuffer en PSRAM — no falla por tamaño sino por
//! **patrón de acceso**. Rasterizar escribe píxeles dispersos de 2 bytes, y el bus
//! octal es rápido en ráfaga y catastrófico disperso: una escritura con fallo de
//! caché cuesta 100-200 ciclos, más que rasterizar 50 píxeles en SRAM interna
//! (PERFORMANCE_GUIDE.md §4.4).
//!
//! Ese único hecho es el origen de la arquitectura por tiles (ADR-006). No es una
//! optimización que se pueda posponer: es la única forma que cierra.
//!
//! # Estado
//!
//! M0 congela el trait y las constantes de geometría. El pipeline
//! (transform → clip → cull → binning → raster → expand → DMA) llega en M5, que es
//! el **go/no-go del proyecto**: allí se mide el número de ciclos por píxel que
//! decide si el diseño es viable.

#![no_std]
#![warn(missing_docs)]

use rm64_assets::DrawList;

pub mod binning;
pub mod escena;
pub mod raster;
pub mod software;
pub mod tile;

pub use software::{SoftwareRenderer, RENDERIZADOR_INICIAL};
pub use tile::TileBuffer;

/// Consume un [`DrawList`] y lo pinta. Congelado en M0; modificarlo requiere un ADR.
///
/// Despacho **estático** en el llamante (genéricos monomorfizados, no `dyn`): en el
/// path de frame una llamada indirecta cuesta ciclos, y en Xtensa además interfiere
/// con el inlining agresivo que exige PERFORMANCE_GUIDE §4.1.
pub trait Renderer {
    /// Prepara el frame.
    fn begin_frame(&mut self);
    /// Dibuja las órdenes acumuladas.
    fn draw(&mut self, list: &DrawList);
    /// Cierra el frame y lo presenta.
    fn end_frame(&mut self);
}

/// Geometría de rasterizado. Ver ADR-007 y ADR-006.
pub mod geometry {
    /// Ancho de rasterizado interno.
    ///
    /// Se rasteriza a 240×160 y se escala 2× entero a los 480×320 del panel. A
    /// resolución nativa quedarían ~25 ciclos por píxel, sin margen para flush ni
    /// contención; a 240×160 son ~100, unas 4× de holgura sobre un rasterizador
    /// competente (PERFORMANCE_GUIDE.md §2.1).
    ///
    /// El factor entero es deliberado: es lo que permite la duplicación vertical
    /// gratuita de ADR-016 y evita artefactos de escalado fraccionario.
    pub const WIDTH: usize = 240;

    /// Alto de rasterizado interno.
    pub const HEIGHT: usize = 160;

    /// Ancho de un tile.
    ///
    /// Parametrizable a propósito: 80×40 es un punto de partida razonable, no un
    /// dogma. Tiles más pequeños dan menos SRAM por tile y mejor localidad, pero más
    /// overhead de binning y más triángulos reprocesados entre tiles. La alternativa
    /// se mide en M5 (ADR-006).
    pub const TILE_WIDTH: usize = 80;

    /// Alto de un tile.
    pub const TILE_HEIGHT: usize = 40;

    /// Tiles que cubren un frame.
    pub const TILE_COUNT: usize = (WIDTH / TILE_WIDTH) * (HEIGHT / TILE_HEIGHT);

    /// Factor de escalado entero hasta el panel.
    pub const UPSCALE: usize = 2;

    /// Ancho del panel.
    pub const PANEL_WIDTH: usize = WIDTH * UPSCALE;

    /// Alto del panel.
    pub const PANEL_HEIGHT: usize = HEIGHT * UPSCALE;

    const _: () = assert!(
        WIDTH.is_multiple_of(TILE_WIDTH) && HEIGHT.is_multiple_of(TILE_HEIGHT),
        "los tiles deben cubrir el frame exactamente: un tile parcial obligaría a \
         casos especiales en el binning y en la cadena de DMA"
    );

    const _: () = assert!(
        TILE_COUNT == 12,
        "ARCHITECTURE.md §4.1 presupuesta 12 tiles y dimensiona las bin lists \
         (12 × 256 × 2 B = 6 KB) contra ese número"
    );
}

/// Presupuestos de memoria que el rasterizador no puede exceder.
///
/// Son constantes con el cálculo que las origina al lado, como exige
/// CODING_GUIDELINES §11. El culling los convierte en un **requisito de memoria**,
/// no en una optimización: con 3000 triángulos visibles en lugar de 1200, el setup
/// ocuparía 144 KB y no cabe (ARCHITECTURE.md §4.3).
pub mod budget {
    /// Triángulos visibles tras culling.
    ///
    /// Cuesta **52 bytes cada uno**: 40 de `ScreenTriangle` más 12 del `TriUv` paralelo. Cuarenta
    /// y no cuarenta y ocho porque `ScreenTriangle` son tres `[f32; 3]` (36 B) más un `u16` y dos
    /// de relleno; medido en el target con un `const assert`, no estimado.
    ///
    /// # Por qué 1400 y no lo que la escena pide
    ///
    /// Lo que la escena pide no cabe, y no por poco. Medido con `medir-dibujo` sobre las 45 áreas
    /// con la configuración de la placa: la peor —Hmc área 1— pide **9 651 triángulos**, que
    /// serían 490 KiB. El ESP32-S3 tiene 512 KiB de SRAM interna en total y la `dram_seg` que
    /// alimenta a `.data`/`.bss`/`.stack` son 341 760 bytes.
    ///
    /// El techo real lo pone el enlazador: `.stack` es lo que sobra de `dram_seg`
    /// (`ld/sections/stack.x` hace `. = ORIGIN(RWDATA) + LENGTH(RWDATA)`), así que cada triángulo
    /// que se añade se lo quita a la pila del núcleo 0. Con 1600 el enlace todavía pasa y deja la
    /// pila en 9 324 bytes; con 1800 ya no enlaza. 1400 la deja en 19 724, que es margen de
    /// verdad: el marco de pila más grande de todo el binario son 240 bytes.
    ///
    /// # Lo que de verdad sobra no es memoria, es geometría
    ///
    /// De los 5 831 triángulos que pide Bob área 1, **4 375 son Mario él solo** — el de la
    /// referencia son unos 750. Hasta que eso se aclare, subir este número compra agujeros más
    /// pequeños, no una imagen. El binario `medir-dibujo` mantiene el reparto a la vista.
    pub const MAX_VISIBLE_TRIS: usize = 1400;

    /// Vértices transformados por frame: 4k × 16 B = 64 KB.
    pub const MAX_TRANSFORMED_VERTS: usize = 4096;

    /// Entradas por bin list. 12 tiles × 256 × 2 B = 6 KB.
    pub const BIN_CAPACITY: usize = 256;
}

#[cfg(test)]
mod tests {
    use super::geometry::*;

    #[test]
    fn los_tiles_cubren_el_frame() {
        assert_eq!(TILE_COUNT * TILE_WIDTH * TILE_HEIGHT, WIDTH * HEIGHT);
    }

    #[test]
    fn el_panel_es_el_frame_escalado() {
        assert_eq!(PANEL_WIDTH, 480);
        assert_eq!(PANEL_HEIGHT, 320);
    }
}
