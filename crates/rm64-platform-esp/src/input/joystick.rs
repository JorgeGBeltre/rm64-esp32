//! Driver de muestreo de joystick analógico mediante ADC1 (GPIO 1 y GPIO 2).
//!
//! Conforme a ADR-014 (Fidelidad de Joystick):
//! Reexporta la cuantización exacta `-80..=80` verificada en host desde [`rm64_core::mando_hw`].

pub use rm64_core::mando_hw::{
    map_adc_to_n64_stick, ADC_CENTER, ADC_MAX_RAW, DEADZONE_ADC, N64_STICK_MAX,
};
