//! Driver de lectura para 2 registros de desplazamiento 74HC165 en cascada (10 botones de N64).
//!
//! Conforme a ADR-003, ADR-014.
//! Mapea 16 bits de datos leídos por SPI/GPIO a la máscara de botones oficial de N64.

/// Máscara de botones N64 oficiales.
pub mod buttons {
    /// Botón A.
    pub const A: u16 = 0x8000;
    /// Botón B.
    pub const B: u16 = 0x4000;
    /// Botón Z (Gatillo inferior).
    pub const Z: u16 = 0x2000;
    /// Botón Start.
    pub const START: u16 = 0x1000;
    /// Botón L (Gatillo izquierdo).
    pub const L: u16 = 0x0020;
    /// Botón R (Gatillo derecho).
    pub const R: u16 = 0x0010;
    /// Botón C-Arriba.
    pub const C_UP: u16 = 0x0008;
    /// Botón C-Abajo.
    pub const C_DOWN: u16 = 0x0004;
    /// Botón C-Izquierda.
    pub const C_LEFT: u16 = 0x0002;
    /// Botón C-Derecha.
    pub const C_RIGHT: u16 = 0x0001;
}

/// Estado de los botones leídos del 74HC165.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ShiftRegisterState {
    /// Máscara de bits de 16 bits donde cada bit activado representa un botón pulsado.
    pub raw_bits: u16,
}

impl ShiftRegisterState {
    /// Crea un estado de registro a partir de la palabra de 16 bits leída.
    #[must_use]
    pub const fn from_raw(raw_bits: u16) -> Self {
        Self { raw_bits }
    }

    /// Retorna `true` si el botón especificado por la máscara está presionado.
    #[inline(always)]
    #[must_use]
    pub const fn is_pressed(&self, mask: u16) -> bool {
        (self.raw_bits & mask) != 0
    }
}
