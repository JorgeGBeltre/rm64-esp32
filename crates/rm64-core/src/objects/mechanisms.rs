//! Comportamientos nativos de mecanismos interactivos (Interruptores `!`, Cañones).
//!
//! Reimplementación en `no_std` de `purple_switch.inc.c` y `cannon.inc.c`.

use rm64_math::Vec3f;

/// Estado de un Interruptor Púrpura / Exclamación `!`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchState {
    /// Sin presionar (sobresale del suelo).
    Unpressed,
    /// Presionado por Mario (temporizador activo).
    Pressed {
        /// Temporizador en frames de activación del interruptor.
        timer: u16,
    },
}

/// Actualiza un interruptor.
pub fn step_switch(state: &mut SwitchState, mario_pos: Vec3f, switch_pos: Vec3f) -> bool {
    match state {
        SwitchState::Unpressed => {
            let dx = (mario_pos.x - switch_pos.x).abs();
            let dz = (mario_pos.z - switch_pos.z).abs();
            let dy = mario_pos.y - switch_pos.y;

            if dx < 40.0 && dz < 40.0 && (0.0..=30.0).contains(&dy) {
                *state = SwitchState::Pressed { timer: 600 }; // 20 segundos activos
                return true;
            }
        }
        SwitchState::Pressed { ref mut timer } => {
            *timer = timer.saturating_sub(1);
            if *timer == 0 {
                *state = SwitchState::Unpressed;
            }
            return true;
        }
    }
    false
}

/// Estado del cañón interactivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannonState {
    /// Trampilla cerrada.
    Closed,
    /// Trampilla abierta lista para recibir a Mario.
    Ready,
    /// Mario dentro apuntando (inclinación pitch y yaw).
    Aiming {
        /// Ángulo de inclinación vertical (pitch).
        pitch: i16,
        /// Ángulo de rotación horizontal (yaw).
        yaw: i16,
    },
    /// Tras el disparo balístico.
    Fired,
}

/// Actualiza la lógica del cañón.
pub fn step_cannon(state: &mut CannonState, input_stick_x: i8, input_stick_y: i8) {
    if let CannonState::Aiming {
        ref mut pitch,
        ref mut yaw,
    } = state
    {
        *pitch = pitch.wrapping_add((input_stick_y as i16) * 30);
        *yaw = yaw.wrapping_add((input_stick_x as i16) * 30);
    }
}
