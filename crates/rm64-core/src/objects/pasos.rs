//! El paso genérico de un objeto que rueda o cae: `object_step` (`obj_behaviors.c:417-466`).
//!
//! Empuja con las paredes y rebota en la primera, se aparta de las cuestas que le cortan el paso,
//! cae, bota si llega deprisa y se acelera cuesta abajo. Solo la rama en seco.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::{atan2s, coss, sins, Vec3f};

use super::GameObject;
use crate::collision::SpatialCollisionGrid;

/// Lo que ha pasado en el paso (`OBJ_COL_FLAG_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choques {
    /// Ha tocado una pared, o una cuesta que hace de pared.
    pub pared: bool,
    /// Está a la altura del suelo.
    pub suelo: bool,
    /// No sube ni baja.
    pub sin_vy: bool,
}

/// `turn_obj_away_from_surface`: el rumbo que queda al rebotar en una superficie.
fn rebota(vx: f32, vz: f32, n: Vec3f) -> i16 {
    let l = n.x * n.x + n.z * n.z;
    let x = (n.z * n.z - n.x * n.x) * vx / l - 2.0 * vz * (n.x * n.z) / l;
    let z = (n.x * n.x - n.z * n.z) * vz / l - 2.0 * vx * (n.x * n.z) / l;
    atan2s(z, x)
}

/// Un cuadro de movimiento. `gravedad` es positiva, como en los objetos que usan este paso.
pub fn object_step(
    obj: &mut GameObject,
    grid: &SpatialCollisionGrid,
    (radio, alto): (f32, f32),
    gravedad: f32,
    rozamiento: f32,
) -> Choques {
    let mut r = Choques::default();
    let (mut vx, mut vz) = (
        obj.forward_vel * sins(obj.move_yaw),
        obj.forward_vel * coss(obj.move_yaw),
    );
    let destino = Vec3f::new(obj.pos.x + vx, obj.pos.y, obj.pos.z + vz);

    let paredes = grid.find_wall_collisions(destino, alto / 2.0, radio);
    if paredes.num_collisions > 0 {
        obj.pos = paredes.pos;
        if let Some(s) = paredes.walls[0].and_then(|w| grid.surface(w)) {
            obj.move_yaw = rebota(vx, vz, s.normal);
        }
        r.pared = true;
    }

    let suelo = grid.find_floor(destino);
    match suelo {
        None => {
            obj.move_yaw = obj.move_yaw.wrapping_add(0x7FFF);
            r.pared = true;
        }
        Some(f) if f.normal.y < 0.5 && f.height > obj.pos.y => {
            obj.move_yaw = rebota(vx, vz, f.normal);
            r.pared = true;
        }
        Some(f) => {
            obj.vel.y = (obj.vel.y - gravedad).clamp(-75.0, 75.0);
            obj.pos.y += obj.vel.y;
            if obj.pos.y < f.height {
                obj.pos.y = f.height;
                obj.vel.y = if obj.vel.y < -17.5 {
                    -obj.vel.y / 2.0
                } else {
                    0.0
                };
            }
            if obj.pos.y as i32 >= f.height as i32 && (obj.pos.y as i32) < f.height as i32 + 37 {
                let n = f.normal;
                let l = n.x * n.x + n.z * n.z;
                let cuesta = l / (l + n.y * n.y) * gravedad * 2.0;
                vx += n.x * cuesta;
                vz += n.z * cuesta;
                if vx.abs() < 1e-6 {
                    vx = 0.0;
                }
                if vz.abs() < 1e-6 {
                    vz = 0.0;
                }
                if vx != 0.0 || vz != 0.0 {
                    obj.move_yaw = atan2s(vz, vx);
                }
                let roza = if n.y < 0.2 && rozamiento < 0.9999 {
                    0.0
                } else {
                    rozamiento
                };
                obj.forward_vel = libm::sqrtf(vx * vx + vz * vz) * roza;
            }
        }
    }

    obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
    obj.pos.z += obj.forward_vel * coss(obj.move_yaw);
    r.suelo = suelo.is_some_and(|f| obj.pos.y as i32 == f.height as i32);
    r.sin_vy = obj.vel.y as i32 == 0;
    r
}
