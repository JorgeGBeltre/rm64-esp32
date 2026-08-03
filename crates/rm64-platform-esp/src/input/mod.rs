//! Driver unificado de entrada para hardware ESP32-S3.

pub mod joystick;
pub mod shift_register;

pub use joystick::map_adc_to_n64_stick;
pub use shift_register::{buttons, ShiftRegisterState};

use rm64_core::ControllerState;

/// Lee el estado combinado del mando (74HC165) y del joystick (ADC1).
#[must_use]
pub fn poll_esp_input(raw_buttons: u16, raw_adc_x: u16, raw_adc_y: u16) -> ControllerState {
    let stick_x = map_adc_to_n64_stick(raw_adc_x);
    let stick_y = map_adc_to_n64_stick(raw_adc_y);

    ControllerState {
        stick_x,
        stick_y,
        buttons: raw_buttons,
        buttons_pressed: raw_buttons,
    }
}
