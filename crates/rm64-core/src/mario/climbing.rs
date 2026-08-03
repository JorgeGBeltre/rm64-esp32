//! Acciones de escalada, agarre de repisas y cuelgue de techos de Mario.
//!
//! Reimplementación en `no_std` de `mario_actions_automatic.c`. Ver ADR-002.

use crate::mario::{buttons, jumps, stationary, MarioState};
use rm64_math::{coss, sins, Angle, Vec3f};

/// Identificadores de las acciones de escalada, verificados contra `include/sm64.h`.
pub mod ids {
    /// Agarre y trepado por poste/árbol. `include/sm64.h:258`.
    pub const CLIMBING_POLE: u32 = 0x0010_0340;
    /// Agarre de repisa / borde de muro. `include/sm64.h:269`.
    pub const LEDGE_GRAB: u32 = 0x0000_034B;
    /// Colgado de techos y mallas metálicas. `include/sm64.h:266`.
    pub const HANGING: u32 = 0x0080_0349;
}

/// Distancia máxima a un poste para agarrarse.
pub const POLE_GRAB_DISTANCE: f32 = 60.0;

/// Velocidad vertical de subida en postes.
pub const POLE_CLIMB_SPEED: f32 = 12.0;

/// Paso de acción para la escalada de postes (árboles, postes de hierro).
pub fn act_climbing_pole(mario: &mut MarioState) -> u32 {
    if (mario.input & buttons::A) != 0 {
        // Salto desde el poste
        mario.vel.y = 42.0;
        mario.forward_vel = 20.0;
        mario.face_angle.0 = mario.face_angle.0.wrapping_add(Angle(i16::MIN)); // Media vuelta
        return jumps::ids::JUMP;
    }

    if mario.stick_y > 20.0 {
        // Subir por el poste
        mario.pos.y += POLE_CLIMB_SPEED;
        mario.action_timer = mario.action_timer.wrapping_add(1);
    } else if mario.stick_y < -20.0 {
        // Deslizarse hacia abajo por el poste
        mario.pos.y -= POLE_CLIMB_SPEED * 1.5;
        if mario.pos.y <= mario.floor_height {
            mario.pos.y = mario.floor_height;
            return stationary::ids::IDLE;
        }
    }

    ids::CLIMBING_POLE
}

/// Paso de acción para el agarre de repisas y bordes de muros (*Ledge Grab*).
pub fn act_ledge_grab(mario: &mut MarioState) -> u32 {
    mario.vel = Vec3f::ZERO;
    mario.forward_vel = 0.0;

    if mario.stick_y > 30.0 || (mario.input & buttons::A) != 0 {
        // Subir a la plataforma
        let sin_y = sins(mario.face_angle.0 .0);
        let cos_y = coss(mario.face_angle.0 .0);
        mario.pos.x += sin_y * 40.0;
        mario.pos.z += cos_y * 40.0;
        mario.pos.y += 60.0;
        return stationary::ids::IDLE;
    } else if mario.stick_y < -30.0 || (mario.input & buttons::Z) != 0 {
        // Soltarse y caer
        return jumps::ids::FREEFALL;
    }

    ids::LEDGE_GRAB
}

/// Paso de acción para colgarse de techos y mallas metálicas.
pub fn act_hanging(mario: &mut MarioState) -> u32 {
    mario.vel.y = 0.0;

    if mario.stick_x.abs() > 10.0 || mario.stick_y.abs() > 10.0 {
        let sin_y = sins(mario.face_angle.0 .0);
        let cos_y = coss(mario.face_angle.0 .0);
        mario.pos.x += sin_y * 8.0;
        mario.pos.z += cos_y * 8.0;
    }

    if (mario.input & buttons::Z) != 0 {
        // Soltarse del techo
        return jumps::ids::FREEFALL;
    }

    ids::HANGING
}
