//! Driver de comandos y configuración para el panel TFT ST7796S (480×320).
//!
//! Conforme a ADR-007, ADR-008 y ADR-016.
//! Controla la inicialización de comandos, formato RGB565 de 16 bits y rango de dirección de memoria.

#![allow(missing_docs)]

/// Comandos oficiales del ST7796S.
pub mod cmd {
    pub const NOP: u8 = 0x00;
    pub const SWRESET: u8 = 0x01;
    pub const SLPOUT: u8 = 0x11;
    pub const NORON: u8 = 0x13;
    pub const INVOFF: u8 = 0x20;
    pub const INVON: u8 = 0x21;
    pub const DISPOFF: u8 = 0x28;
    pub const DISPON: u8 = 0x29;
    pub const CASET: u8 = 0x2A;
    pub const RASET: u8 = 0x2B;
    pub const RAMWR: u8 = 0x2C;
    pub const MADCTL: u8 = 0x36;
    pub const COLMOD: u8 = 0x3A;
    pub const TEON: u8 = 0x35;
}

/// Banderas de orientación para MADCTL.
pub mod madctl {
    pub const MY: u8 = 0x80;
    pub const MX: u8 = 0x40;
    pub const MV: u8 = 0x20;
    pub const ML: u8 = 0x10;
    pub const BGR: u8 = 0x08;

    /// Orientación apaisada (Landscape 480×320) estándar.
    pub const LANDSCAPE: u8 = MV | MX | BGR;
}

/// Ancho nativo del panel en píxeles.
pub const PANEL_WIDTH: u16 = 480;

/// Alto nativo del panel en píxeles.
pub const PANEL_HEIGHT: u16 = 320;

/// Ancho interno de renderizado (ADR-007).
pub const RENDER_WIDTH: u16 = 240;

/// Alto interno de renderizado (ADR-007).
pub const RENDER_HEIGHT: u16 = 160;

/// Secuencia de inicialización del panel ST7796S.
///
/// Retorna la secuencia de (comando, datos_bytes) que se envían al panel durante la fase de init.
pub const INIT_SEQUENCE: &[(u8, &[u8])] = &[
    (cmd::SWRESET, &[]),
    (cmd::SLPOUT, &[]),
    (cmd::COLMOD, &[0x55]), // 16-bit RGB565
    (cmd::MADCTL, &[madctl::LANDSCAPE]),
    (cmd::TEON, &[0x00]),   // Tearing Effect activado en modo V-Blanking
    (cmd::INVON, &[]),
    (cmd::NORON, &[]),
    (cmd::DISPON, &[]),
];
