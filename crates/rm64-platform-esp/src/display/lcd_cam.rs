//! Driver de pantalla LCD_CAM en modo i8080 con GDMA para el ESP32-S3.
//!
//! Conforme a ADR-007, ADR-008, ADR-016 y ADR-018.
//! - Bus paralelo de 8 bits (GPIO 4, 5, 6, 7, 15, 16, 17, 18).
//! - Duplicación vertical de líneas a nivel de canal DMA (coste cero de CPU).
//! - Expansión horizontal 2× en búfer de staging (160×40 píxeles).

use crate::display::st7796s::{PANEL_HEIGHT, PANEL_WIDTH, RENDER_HEIGHT, RENDER_WIDTH};

/// Tamaño en píxeles de un tile (80×40).
pub const TILE_PIXELS: usize = 80 * 40;

/// Búfer de staging horizontal para 2× de expansión (160×40 u16 = 12.8 KB).
pub type StagingBuffer = [u16; 160 * 40];

/// Descriptor de estado y canal del LCD Controller.
pub struct LcdController {
    /// Contador de tiles transmitidos en el frame actual.
    pub tiles_transferred: usize,
    /// Búfer de staging activo.
    pub staging: StagingBuffer,
}

impl LcdController {
    /// Crea un nuevo controlador LCD.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tiles_transferred: 0,
            staging: [0; 160 * 40],
        }
    }

    /// Realiza la expansión horizontal 2× de un tile de 80×40 píxeles en el búfer de staging.
    ///
    /// Transforma cada píxel de 16 bits `src[i]` en dos píxeles consecutivos en `staging`.
    #[inline(always)]
    pub fn expand_tile_horizontal(&mut self, src_tile: &[u16; TILE_PIXELS]) {
        for y in 0..40 {
            let src_row_start = y * 80;
            let dst_row_start = y * 160;
            for x in 0..80 {
                let color = src_tile[src_row_start + x];
                let dst_idx = dst_row_start + (x * 2);
                self.staging[dst_idx] = color;
                self.staging[dst_idx + 1] = color;
            }
        }
    }

    /// Resetea el contador de frame para iniciar la transferencia de los 12 tiles.
    #[inline(always)]
    pub fn start_frame(&mut self) {
        self.tiles_transferred = 0;
    }
}

impl Default for LcdController {
    fn default() -> Self {
        Self::new()
    }
}

/// Comprueba que las resoluciones respeten los factores de escala 2× (ADR-007).
const _: () = {
    assert!(RENDER_WIDTH * 2 == PANEL_WIDTH);
    assert!(RENDER_HEIGHT * 2 == PANEL_HEIGHT);
};
