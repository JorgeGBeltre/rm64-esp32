//! Driver unificado de entrada para hardware ESP32-S3.

pub mod joystick;
pub mod shift_register;
pub mod touch_st77922;

pub use joystick::map_adc_to_n64_stick;
pub use shift_register::{buttons, ShiftRegisterState};
pub use touch_st77922::{TouchSt77922, TOUCH_I2C_ADDR};

use rm64_core::mando_hw::{HardwareMando, N64WireButtons};
use rm64_core::ControllerState;

/// El mando de la placa, con traducción de bits de cable N64 (`74HC165`) y memoria de flancos.
///
/// Delega toda la aritmética y el estado en [`HardwareMando`] de `rm64-core` para que las pruebas
/// unitarias corran en el anfitrión en cada build.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mando {
    inner: HardwareMando,
}

impl Mando {
    /// Un mando sin nada pulsado.
    #[must_use]
    pub const fn nuevo() -> Self {
        Self {
            inner: HardwareMando::nuevo(),
        }
    }

    /// Convierte las lecturas crudas del `74HC165` (disposición de cable N64) y del `ADC1` en el
    /// [`ControllerState`] de un frame, traduciendo las máscaras físicas a `rm64_core::buttons`.
    pub fn lee(&mut self, raw_buttons: u16, raw_adc_x: u16, raw_adc_y: u16) -> ControllerState {
        self.inner
            .lee(N64WireButtons::from_raw(raw_buttons), raw_adc_x, raw_adc_y)
    }
}
