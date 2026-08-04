//! Módulo de pantalla y driver LCD_CAM / ST7796S para ESP32-S3.

pub mod lcd_cam;
pub mod st7796s;

pub use lcd_cam::LcdController;
pub use st7796s::{color565, St7796sDriver, PANEL_HEIGHT, PANEL_WIDTH, RENDER_HEIGHT, RENDER_WIDTH};

