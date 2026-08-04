//! Comportamientos nativos de Jefes (King Bob-omb, Whomp King, Bowser).
//!
//! Reimplementación en `no_std` de `king_bobomb.inc.c`, `whomp.inc.c` y `bowser.inc.c`.

use rm64_math::{atan2s, coss, sins, Vec3f};

/// Estado del jefe King Bob-omb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KingBobombState {
    /// Diálogo e introducción.
    Intro,
    /// Caminata y patrulla.
    Patrol,
    /// Persecución para intentar agarrar a Mario.
    Chase,
    /// Agarrado por Mario.
    Held,
    /// Recibió impacto (de 1 a 3).
    Hit {
        /// Número de golpes encajados.
        count: u8,
    },
    /// Derrotado.
    Defeated,
}

/// Estado del jefe Whomp King.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhompKingState {
    /// De pie orientándose hacia Mario.
    Targeting,
    /// Caída frontal para aplastar.
    Slamming,
    /// En el suelo mostrando el parche trasero.
    Vulnerable {
        /// Temporizador de vulnerabilidad en el suelo.
        timer: u8,
    },
    /// Levantándose.
    Recovering,
    /// Derrotado.
    Defeated,
}

/// Estado del jefe Bowser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BowserState {
    /// Caminata de acecho.
    Idle,
    /// Aliento de fuego en cono.
    FireBreath,
    /// Salto con onda de choque al aterrizar.
    ShockwaveJump,
    /// Sujetado por la cola por Mario (giro 360°).
    HeldByTail,
    /// Lanzado volando.
    Thrown,
    /// Derrotado tras 3 bombas del borde.
    Defeated,
}

/// Lógica de actualización frame-a-frame de King Bob-omb.
pub fn step_king_bobomb(
    pos: &mut Vec3f,
    yaw: &mut i16,
    state: &mut KingBobombState,
    mario_pos: Vec3f,
) {
    match state {
        KingBobombState::Intro => {
            // Girar hacia Mario durante la presentación
            let dx = mario_pos.x - pos.x;
            let dz = mario_pos.z - pos.z;
            *yaw = atan2s(dz, dx);
        }
        KingBobombState::Patrol | KingBobombState::Chase => {
            let dx = mario_pos.x - pos.x;
            let dz = mario_pos.z - pos.z;
            let dist_sq = dx * dx + dz * dz;

            *yaw = atan2s(dz, dx);

            if dist_sq < 250000.0 {
                // Perseguir a Mario
                let sin_y = sins(*yaw);
                let cos_y = coss(*yaw);
                pos.x += sin_y * 4.0;
                pos.z += cos_y * 4.0;
            }
        }
        KingBobombState::Held => {
            // Posición controlada por Mario en sus brazos
        }
        KingBobombState::Hit { count } => {
            if *count >= 3 {
                *state = KingBobombState::Defeated;
            } else {
                *state = KingBobombState::Chase;
            }
        }
        KingBobombState::Defeated => {
            // Genera la estrella de victoria
        }
    }
}

/// Lógica de actualización frame-a-frame de Whomp King.
pub fn step_whomp_king(
    pos: &mut Vec3f,
    yaw: &mut i16,
    state: &mut WhompKingState,
    mario_pos: Vec3f,
) {
    match state {
        WhompKingState::Targeting => {
            let dx = mario_pos.x - pos.x;
            let dz = mario_pos.z - pos.z;
            *yaw = atan2s(dz, dx);

            let dist_sq = dx * dx + dz * dz;
            if dist_sq < 90000.0 {
                *state = WhompKingState::Slamming;
            }
        }
        WhompKingState::Slamming => {
            // Caída frontal
            *state = WhompKingState::Vulnerable { timer: 90 };
        }
        WhompKingState::Vulnerable { ref mut timer } => {
            *timer = timer.saturating_sub(1);
            if *timer == 0 {
                *state = WhompKingState::Recovering;
            }
        }
        WhompKingState::Recovering => {
            *state = WhompKingState::Targeting;
        }
        WhompKingState::Defeated => {}
    }
}
