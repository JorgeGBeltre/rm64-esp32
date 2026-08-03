//! Comportamientos nativos de enemigos complejos (Chain Chomp, Koopa Troopa, Boo).
//!
//! Reimplementación en `no_std` de `chain_chomp.inc.c`, `koopa.inc.c` y `boo.inc.c`.

use rm64_math::{atan2s, coss, sins, Vec3f};

/// Estado de Chain Chomp (cadena cinemática de 5 eslabones).
#[derive(Clone, Debug, PartialEq)]
pub struct ChainChompState {
    /// Posición del poste central de pivote.
    pub pivot_pos: Vec3f,
    /// Posiciones de los 5 eslabones de la cadena.
    pub chain_links: [Vec3f; 5],
    /// Longitud máxima de la cadena antes de tirar.
    pub max_chain_len: f32,
    /// Si está embistiendo hacia Mario.
    pub lunge: bool,
}

impl Default for ChainChompState {
    fn default() -> Self {
        Self {
            pivot_pos: Vec3f::ZERO,
            chain_links: [Vec3f::ZERO; 5],
            max_chain_len: 400.0,
            lunge: false,
        }
    }
}

/// Lógica de actualización de Chain Chomp.
pub fn step_chain_chomp(
    chomp_pos: &mut Vec3f,
    yaw: &mut i16,
    state: &mut ChainChompState,
    mario_pos: Vec3f,
) {
    let dx = mario_pos.x - state.pivot_pos.x;
    let dz = mario_pos.z - state.pivot_pos.z;
    let dist_to_mario = libm::sqrtf(dx * dx + dz * dz);

    if dist_to_mario < state.max_chain_len {
        *yaw = atan2s(mario_pos.z - chomp_pos.z, mario_pos.x - chomp_pos.x);
        state.lunge = true;
    }

    // Tensión cinemática de la cadena
    let dir_x = chomp_pos.x - state.pivot_pos.x;
    let dir_z = chomp_pos.z - state.pivot_pos.z;
    let dist_from_pivot = libm::sqrtf(dir_x * dir_x + dir_z * dir_z);

    if dist_from_pivot > state.max_chain_len {
        // Limitar posición a la longitud de la cadena
        let scale = state.max_chain_len / dist_from_pivot;
        chomp_pos.x = state.pivot_pos.x + dir_x * scale;
        chomp_pos.z = state.pivot_pos.z + dir_z * scale;
    }

    // Interpolar las posiciones de los 5 eslabones entre el poste y la cabeza
    for i in 0..5 {
        let t = (i + 1) as f32 / 6.0;
        state.chain_links[i] = Vec3f::new(
            state.pivot_pos.x + dir_x * scale_t(t, dist_from_pivot, state.max_chain_len),
            state.pivot_pos.y,
            state.pivot_pos.z + dir_z * scale_t(t, dist_from_pivot, state.max_chain_len),
        );
    }
}

fn scale_t(t: f32, dist: f32, max_dist: f32) -> f32 {
    let effective = if dist > max_dist { max_dist } else { dist };
    t * (effective / max_dist)
}

/// Estado de Koopa Troopa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KoopaState {
    /// Caminata pacífica.
    Patrol,
    /// Sin concha corriendo asustado.
    Unshelled,
    /// Deslizamiento en concha por Mario (*Koopa Shell Riding*).
    ShellRiding,
}

/// Lógica de actualización de Koopa Troopa.
pub fn step_koopa(
    pos: &mut Vec3f,
    yaw: &mut i16,
    state: &mut KoopaState,
    mario_pos: Vec3f,
) {
    match state {
        KoopaState::Patrol => {
            let sin_y = sins(*yaw);
            let cos_y = coss(*yaw);
            pos.x += sin_y * 2.0;
            pos.z += cos_y * 2.0;
        }
        KoopaState::Unshelled => {
            // Huir de Mario
            let dx = pos.x - mario_pos.x;
            let dz = pos.z - mario_pos.z;
            *yaw = atan2s(dz, dx);
            let sin_y = sins(*yaw);
            let cos_y = coss(*yaw);
            pos.x += sin_y * 6.0;
            pos.z += cos_y * 6.0;
        }
        KoopaState::ShellRiding => {
            // Se mueve impulsado por el joystick de Mario
        }
    }
}

/// Lógica de actualización de Boo.
pub fn step_boo(
    pos: &mut Vec3f,
    yaw: &mut i16,
    alpha: &mut u8,
    mario_pos: Vec3f,
    mario_yaw: i16,
) {
    let dx = mario_pos.x - pos.x;
    let dz = mario_pos.z - pos.z;
    let angle_to_boo = atan2s(-dz, -dx);

    // Si Mario mira directamente a Boo, se vuelve transparente e inmóvil
    let diff = (mario_yaw.wrapping_sub(angle_to_boo)).abs();
    if diff < 0x2000 {
        *alpha = 60; // Transparente
    } else {
        *alpha = 255; // Opaco
        *yaw = atan2s(dz, dx);
        let sin_y = sins(*yaw);
        let cos_y = coss(*yaw);
        pos.x += sin_y * 3.0;
        pos.z += cos_y * 3.0;
    }
}
