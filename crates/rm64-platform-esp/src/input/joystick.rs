//! Driver de muestreo de joystick analógico mediante ADC1 (GPIO 1 y GPIO 2).
//!
//! Conforme a ADR-014 (Fidelidad de Joystick):
//! Mapea valores crudos de 12 bits de ADC (0..=4095) al rango entero exacto N64: -80..=80.

/// Valor entero máximo del rango N64.
pub const N64_STICK_MAX: i8 = 80;

/// Umbral de zona muerta del ADC.
pub const DEADZONE_ADC: u16 = 150;

/// Punto central por defecto del ADC de 12 bits (2048).
pub const ADC_CENTER: u16 = 2048;

/// Mapea una lectura cruda del ADC (0..=4095) al entero N64 (-80..=80).
#[inline(always)]
#[must_use]
pub fn map_adc_to_n64_stick(raw_adc: u16) -> i8 {
    let diff = (raw_adc as i32) - (ADC_CENTER as i32);

    if diff.abs() <= (DEADZONE_ADC as i32) {
        return 0;
    }

    // Escalar la diferencia fuera de la zona muerta al rango ±80
    let sign = diff.signum();
    let magnitude = diff.abs() - (DEADZONE_ADC as i32);
    let max_magnitude = (ADC_CENTER as i32) - (DEADZONE_ADC as i32);

    let scaled = (magnitude * (N64_STICK_MAX as i32)) / max_magnitude;
    let clamped = scaled.clamp(0, N64_STICK_MAX as i32);

    (clamped * sign) as i8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_centro_da_cero() {
        assert_eq!(map_adc_to_n64_stick(2048), 0);
        assert_eq!(map_adc_to_n64_stick(2048 + 100), 0);
        assert_eq!(map_adc_to_n64_stick(2048 - 100), 0);
    }

    #[test]
    fn test_extremos_dan_ochenta() {
        assert_eq!(map_adc_to_n64_stick(4095), 80);
        assert_eq!(map_adc_to_n64_stick(0), -80);
    }
}
