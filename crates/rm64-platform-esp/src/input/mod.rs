//! Driver unificado de entrada para hardware ESP32-S3.

pub mod joystick;
pub mod shift_register;

pub use joystick::map_adc_to_n64_stick;
pub use shift_register::{buttons, ShiftRegisterState};

use rm64_core::ControllerState;

/// El mando de la placa, con la memoria de un frame que hace falta para los flancos.
///
/// # Por qué es una estructura y no una función suelta
///
/// Porque `buttons_pressed` es un flanco: «botones que pasaron de sueltos a pulsados». Eso no se
/// puede saber mirando solo el frame actual, hace falta recordar el anterior — y la función
/// suelta que había aquí no lo hacía: copiaba el estado, así que mantener A pulsado se habría
/// leído como una pulsación nueva cada frame.
///
/// No llegó a notarse porque el binario de placa pasaba ceros; se habría notado el día que
/// hubiera un mando de verdad, y como un fallo de física, no de entrada.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mando {
    memoria: rm64_core::Memoria,
}

impl Mando {
    /// Un mando sin nada pulsado.
    #[must_use]
    pub const fn nuevo() -> Self {
        Self {
            memoria: ControllerState::memoria(),
        }
    }

    /// Convierte las lecturas crudas del 74HC165 y del ADC1 en el estado de un frame.
    ///
    /// Hay que llamarla **una vez por frame y solo una**: cada llamada avanza la memoria del
    /// flanco, así que llamarla dos veces dejaría el segundo estado sin ninguna pulsación nueva.
    pub fn lee(&mut self, raw_buttons: u16, raw_adc_x: u16, raw_adc_y: u16) -> ControllerState {
        self.memoria.siguiente(
            map_adc_to_n64_stick(raw_adc_x),
            map_adc_to_n64_stick(raw_adc_y),
            raw_buttons,
        )
    }
}
