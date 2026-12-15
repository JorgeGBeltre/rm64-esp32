//! Driver de lectura para 2 registros de desplazamiento 74HC165 en cascada (10 botones de N64).
//!
//! Conforme a ADR-003, ADR-014.
//! Reexporta el vocabulario puro y verificado en host de [`rm64_core::mando_hw`].

pub use rm64_core::mando_hw::{wire_buttons as buttons, N64WireButtons as ShiftRegisterState};
