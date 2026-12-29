//! Módulo de pantalla y drivers de vídeo (`ST77922` QSPI y `ST7796S` `LCD_CAM`) para ESP32-S3.

pub mod lcd_cam;
pub mod st77922_qspi;
pub mod st7796s;
pub mod st7796s_dma;

pub use lcd_cam::LcdController;
pub use st77922_qspi::St77922QspiDma;
pub use st7796s::{
    color565, St7796sDriver, PANEL_HEIGHT, PANEL_WIDTH, RENDER_HEIGHT, RENDER_WIDTH,
};
pub use st7796s_dma::St7796sDma;

/// Modo de escena de diagnóstico para pruebas incrementales en hardware (Fase 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugScene {
    /// Hito 0: Verificación de comandos e inicialización ST7796S
    Checkerboard,
    /// Hito 1: Verificación de cuadrícula de tiles 3×4 (0..11) con gradientes aislados
    GradientTiles,
    /// Hito 2: Renderizado del 1er Triángulo mediante SoftwareRenderer
    Triangle,
    /// Hito 3: Malla 3D estática (Cubo / Wireframe)
    Cube,
    /// Hito 4: Objeto simple extraído de SM64
    Mesh,
    /// Nivel Bob-omb Battlefield completo
    BobOmb,
}
