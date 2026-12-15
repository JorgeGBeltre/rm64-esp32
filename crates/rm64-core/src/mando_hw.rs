//! Decodificación pura del mando físico (2× `74HC165` + `ADC1`) al estado del motor.
//!
//! # Por qué vive en `rm64-core` y no en `rm64-platform-esp`
//!
//! Igual que [`crate::teclas`] y [`crate::Memoria`]: `rm64-platform-esp` solo compila para
//! `xtensa-esp32s3-none-elf` con `build-std = ["core"]`, así que ningún `#[test]` escrito allí se
//! ejecuta jamás en el anfitrión ni en CI.
//!
//! Ese aislamiento ya escondió dos fallos:
//!
//! 1. Los dos `#[test]` de `joystick.rs` nunca se compilaban.
//! 2. `shift_register.rs` leía la máscara física de cable N64 (`A = 0x8000`, ..., `C_RIGHT = 0x0001`
//!    de `include/PR/os_cont.h:122-152`) y `Mando::lee` la entregaba sin traducir a
//!    [`crate::ControllerState`], que usa [`crate::buttons`] (`A = 1 << 0`, ...,
//!    `C_RIGHT = 1 << 9`). Pulsar `C_RIGHT` en el registro habría hecho saltar a Mario (`A`) y
//!    pulsar `A`, `B`, `Z` o `START` no habría hecho nada.
//!
//! Aquí no hay registros de hardware ni dependencias de HAL: entran enteros crudos de 16 y 12
//! bits, sale un [`crate::ControllerState`] verificado en cada `cargo test`.

use crate::{buttons, ControllerState, Memoria};

/// Máscaras de bits del protocolo físico de mando N64 (`include/PR/os_cont.h:122-152`), tal como
/// se cablean en los dos registros de desplazamiento `74HC165` en cascada.
pub mod wire_buttons {
    /// Botón A (`CONT_A`).
    pub const A: u16 = 0x8000;
    /// Botón B (`CONT_B`).
    pub const B: u16 = 0x4000;
    /// Gatillo Z (`CONT_G`).
    pub const Z: u16 = 0x2000;
    /// Botón Start (`CONT_START`).
    pub const START: u16 = 0x1000;
    /// Gatillo izquierdo L (`CONT_L`).
    pub const L: u16 = 0x0020;
    /// Gatillo derecho R (`CONT_R`).
    pub const R: u16 = 0x0010;
    /// C arriba (`CONT_E`).
    pub const C_UP: u16 = 0x0008;
    /// C abajo (`CONT_D`).
    pub const C_DOWN: u16 = 0x0004;
    /// C izquierda (`CONT_C`).
    pub const C_LEFT: u16 = 0x0002;
    /// C derecha (`CONT_F`).
    pub const C_RIGHT: u16 = 0x0001;
}

/// Palabra cruda de 16 bits leída de los dos `74HC165` con disposición de cable N64.
///
/// El newtype impide mezclar accidentalmente bits de cable (`0x8000` = A) con las máscaras
/// lógicas de [`crate::buttons`] (`0x0001` = A).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct N64WireButtons(pub u16);

impl N64WireButtons {
    /// Crea una lectura cruda desde la palabra de 16 bits del registro de desplazamiento.
    #[inline(always)]
    #[must_use]
    pub const fn from_raw(raw_bits: u16) -> Self {
        Self(raw_bits)
    }

    /// Comprueba si un botón (con máscara de [`wire_buttons`]) está activo en la lectura cruda.
    #[inline(always)]
    #[must_use]
    pub const fn is_pressed(self, wire_mask: u16) -> bool {
        (self.0 & wire_mask) != 0
    }

    /// Traduce los bits físicos de cable N64 a la máscara lógica [`crate::buttons`] del motor.
    #[inline]
    #[must_use]
    pub const fn to_core_buttons(self) -> u16 {
        let r = self.0;
        let mut out = 0u16;
        if (r & wire_buttons::A) != 0 {
            out |= buttons::A;
        }
        if (r & wire_buttons::B) != 0 {
            out |= buttons::B;
        }
        if (r & wire_buttons::Z) != 0 {
            out |= buttons::Z;
        }
        if (r & wire_buttons::START) != 0 {
            out |= buttons::START;
        }
        if (r & wire_buttons::L) != 0 {
            out |= buttons::L;
        }
        if (r & wire_buttons::R) != 0 {
            out |= buttons::R;
        }
        if (r & wire_buttons::C_UP) != 0 {
            out |= buttons::C_UP;
        }
        if (r & wire_buttons::C_DOWN) != 0 {
            out |= buttons::C_DOWN;
        }
        if (r & wire_buttons::C_LEFT) != 0 {
            out |= buttons::C_LEFT;
        }
        if (r & wire_buttons::C_RIGHT) != 0 {
            out |= buttons::C_RIGHT;
        }
        out
    }
}

/// Valor entero máximo del stick analógico N64 (ADR-014).
pub const N64_STICK_MAX: i8 = ControllerState::STICK_MAX;

/// Umbral de zona muerta en unidades crudas del ADC de 12 bits.
pub const DEADZONE_ADC: u16 = 150;

/// Punto central nominal de un ADC de 12 bits (`0..=4095`).
pub const ADC_CENTER: u16 = 2048;

/// Valor máximo de una lectura de ADC de 12 bits.
pub const ADC_MAX_RAW: u16 = 4095;

/// Mapea una lectura cruda de 12 bits del ADC (`0..=4095`) al rango entero exacto N64 (`-80..=80`).
///
/// Lecturas por encima de `4095` se saturan a `4095` antes de escalar para mantener el invariante
/// de rango aunque el periférico entregue bits altos sucios.
#[inline(always)]
#[must_use]
pub const fn map_adc_to_n64_stick(raw_adc: u16) -> i8 {
    let clamped_raw = if raw_adc > ADC_MAX_RAW {
        ADC_MAX_RAW
    } else {
        raw_adc
    };
    let diff = (clamped_raw as i32) - (ADC_CENTER as i32);
    let abs_diff = diff.abs();

    if abs_diff <= (DEADZONE_ADC as i32) {
        return 0;
    }

    let sign = diff.signum();
    let magnitude = abs_diff - (DEADZONE_ADC as i32);
    // `0..=4095` tiene 2048 pasos hacia abajo desde 2048 y 2047 hacia arriba: usar el extremo real
    // de cada semieje evita que `4095` se quede en `79` e impida correr a velocidad máxima (+80).
    let span = if diff > 0 {
        (ADC_MAX_RAW as i32) - (ADC_CENTER as i32)
    } else {
        ADC_CENTER as i32
    };
    let max_magnitude = span - (DEADZONE_ADC as i32);

    let scaled = (magnitude * (N64_STICK_MAX as i32)) / max_magnitude;
    let clamped = if scaled > (N64_STICK_MAX as i32) {
        N64_STICK_MAX as i32
    } else if scaled < 0 {
        0
    } else {
        scaled
    };

    (clamped * sign) as i8
}

/// Decodificador con memoria de flancos para el mando físico (`74HC165` + `ADC1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HardwareMando {
    memoria: Memoria,
}

impl HardwareMando {
    /// Crea un decodificador de mando físico en reposo.
    #[must_use]
    pub const fn nuevo() -> Self {
        Self {
            memoria: ControllerState::memoria(),
        }
    }

    /// Convierte la palabra cruda del `74HC165` y los dos canales de `ADC1` en el estado del frame.
    ///
    /// Debe invocarse **una sola vez por frame** porque avanza la memoria de flancos de
    /// `buttons_pressed`.
    #[must_use]
    pub const fn lee(
        &mut self,
        raw_wire_buttons: N64WireButtons,
        raw_adc_x: u16,
        raw_adc_y: u16,
    ) -> ControllerState {
        self.memoria.siguiente(
            map_adc_to_n64_stick(raw_adc_x),
            map_adc_to_n64_stick(raw_adc_y),
            raw_wire_buttons.to_core_buttons(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Cada uno de los diez botones del 74HC165 aterriza en su constante exacta del motor.**
    ///
    /// Es el fallo que había en `rm64-platform-esp::input::Mando::lee`: pasaba `0x8000` (A en el
    /// cable) crudo al motor, donde `A` vale `0x0001` y `0x0001` en el cable es `C_RIGHT`.
    #[test]
    fn cada_boton_de_cable_traduce_a_su_boton_del_motor() {
        let pares = [
            (wire_buttons::A, buttons::A),
            (wire_buttons::B, buttons::B),
            (wire_buttons::Z, buttons::Z),
            (wire_buttons::START, buttons::START),
            (wire_buttons::L, buttons::L),
            (wire_buttons::R, buttons::R),
            (wire_buttons::C_UP, buttons::C_UP),
            (wire_buttons::C_DOWN, buttons::C_DOWN),
            (wire_buttons::C_LEFT, buttons::C_LEFT),
            (wire_buttons::C_RIGHT, buttons::C_RIGHT),
        ];

        for (cable, motor) in pares {
            let w = N64WireButtons::from_raw(cable);
            assert!(w.is_pressed(cable));
            assert_eq!(
                w.to_core_buttons(),
                motor,
                "cable {cable:#06x} debía traducir a {motor:#06x}"
            );
        }

        // Bits de D-Pad o reservados del 74HC165 no encienden botones fantasma en el motor.
        assert_eq!(N64WireButtons::from_raw(0x0FC0).to_core_buttons(), 0);
    }

    #[test]
    fn adc_centro_y_zona_muerta_dan_cero() {
        assert_eq!(map_adc_to_n64_stick(ADC_CENTER), 0);
        assert_eq!(map_adc_to_n64_stick(ADC_CENTER + DEADZONE_ADC), 0);
        assert_eq!(map_adc_to_n64_stick(ADC_CENTER - DEADZONE_ADC), 0);
    }

    #[test]
    fn adc_extremos_y_lecturas_saturadas_respetan_rango_n64() {
        assert_eq!(map_adc_to_n64_stick(4095), 80);
        assert_eq!(map_adc_to_n64_stick(0), -80);
        assert_eq!(map_adc_to_n64_stick(u16::MAX), 80);
    }

    #[test]
    fn hardware_mando_traduce_y_detecta_flanco_una_sola_vez() {
        let mut mando = HardwareMando::nuevo();

        let f1 = mando.lee(
            N64WireButtons::from_raw(wire_buttons::A | wire_buttons::Z),
            4095,
            0,
        );
        assert_eq!((f1.stick_x, f1.stick_y), (80, -80));
        assert!(f1.held(buttons::A) && f1.held(buttons::Z));
        assert!(f1.just_pressed(buttons::A) && f1.just_pressed(buttons::Z));

        let f2 = mando.lee(
            N64WireButtons::from_raw(wire_buttons::A | wire_buttons::C_RIGHT),
            2048,
            2048,
        );
        assert_eq!((f2.stick_x, f2.stick_y), (0, 0));
        assert!(f2.held(buttons::A) && f2.held(buttons::C_RIGHT));
        assert!(!f2.just_pressed(buttons::A), "A seguía pulsado");
        assert!(f2.just_pressed(buttons::C_RIGHT), "C_RIGHT es nuevo");
        assert!(!f2.held(buttons::Z), "Z se soltó");
    }
}
