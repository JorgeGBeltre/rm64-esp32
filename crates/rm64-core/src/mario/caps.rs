//! Físicas de gorras especiales (Gorra de Alas, Gorra Metal, Gorra Inmaterial).
//!
//! Reimplementación en `no_std` de `mario_actions_airborne.c:act_flying` y `mario_actions_submerged.c`.

use crate::mario::{jumps, moving, stationary, water, MarioState};
use rm64_math::{coss, sins};

/// Identificadores de las acciones de gorras especiales, verificados contra `include/sm64.h`.
pub mod ids {
    /// Vuelo con Gorra de Alas. `include/sm64.h:285`.
    pub const FLYING: u32 = 0x1088_0899;
    /// Caminata bajo el agua con Gorra de Metal. `include/sm64.h:326`.
    pub const METAL_WATER_WALKING: u32 = 0x0000_44F3;
}

/// Estado activo de las gorras especiales.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CapState {
    /// Tiempo restante de Gorra de Alas en frames (0 = inactiva).
    pub wing_timer: u16,
    /// Tiempo restante de Gorra de Metal en frames.
    pub metal_timer: u16,
    /// Tiempo restante de Gorra Inmaterial en frames.
    pub vanish_timer: u16,
}

impl CapState {
    /// Decrementa los temporizadores de gorras en cada frame.
    pub fn update(&mut self) {
        self.wing_timer = self.wing_timer.saturating_sub(1);
        self.metal_timer = self.metal_timer.saturating_sub(1);
        self.vanish_timer = self.vanish_timer.saturating_sub(1);
    }

    /// Si Mario tiene activa la Gorra de Alas.
    #[must_use]
    pub fn is_wing_active(&self) -> bool {
        self.wing_timer > 0
    }

    /// Si Mario tiene activa la Gorra de Metal.
    #[must_use]
    pub fn is_metal_active(&self) -> bool {
        self.metal_timer > 0
    }

    /// Si Mario tiene activa la Gorra Inmaterial.
    #[must_use]
    pub fn is_vanish_active(&self) -> bool {
        self.vanish_timer > 0
    }
}

/// Paso de acción para el planeo con la Gorra de Alas (*Wing Cap Flight*).
pub fn act_flying(mario: &mut MarioState, cap: &CapState) -> u32 {
    if !cap.is_wing_active() {
        return jumps::ids::FREEFALL;
    }

    // El stick vertical ajusta la inclinación (pitch)
    let stick_y = mario.stick_y;
    mario.vel.y += stick_y * 0.15;
    mario.vel.y = mario.vel.y.clamp(-30.0, 40.0);

    let sin_y = sins(mario.face_angle.0 .0);
    let cos_y = coss(mario.face_angle.0 .0);

    mario.pos.x += mario.forward_vel * sin_y;
    mario.pos.z += mario.forward_vel * cos_y;
    mario.pos.y += mario.vel.y;

    if mario.pos.y <= mario.floor_height {
        mario.pos.y = mario.floor_height;
        return stationary::ids::IDLE;
    }

    ids::FLYING
}

/// Paso de acción para caminar en el fondo del agua con la Gorra de Metal (*Metal Cap Water Walking*).
pub fn act_metal_water_walking(mario: &mut MarioState, cap: &CapState) -> u32 {
    if !cap.is_metal_active() {
        return water::ids::WATER_IDLE;
    }

    // Mario cae pesado al fondo sin flotar ni ahogarse
    mario.vel.y -= 3.0;
    mario.pos.y += mario.vel.y;

    if mario.pos.y <= mario.floor_height {
        mario.pos.y = mario.floor_height;
        mario.vel.y = 0.0;
        return moving::ids::WALKING;
    }

    ids::METAL_WATER_WALKING
}
