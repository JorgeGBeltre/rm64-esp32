//! Pool de objetos e interacciones del mundo.
//!
//! Reimplementación conformada a ADR-011 (pool con índices, sin asignación dinámica)
//! y ADR-023 (compilador de comportamientos en build time).

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod behavior;
pub mod collectible;
pub mod enemies;
pub mod step;

use rm64_math::Vec3f;

/// Capacidad máxima del pool de objetos en el MVP.
pub const MAX_OBJECTS: usize = 240;

/// Identificador de un objeto en el pool por índice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId(pub u16);

/// Tipo de comportamiento de un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BehaviorType {
    /// Objeto estático de escenario.
    #[default]
    Static,
    /// Moneda amarilla.
    Coin,
    /// Estrella de nivel.
    Star,
    /// Goomba.
    Goomba,
    /// Bob-omb.
    Bobomb,
    /// Plataforma móvil.
    MovingPlatform,
}

/// Representación de un objeto en el mundo.
#[derive(Clone, Debug, PartialEq)]
pub struct GameObject {
    /// Posición en el mundo.
    pub pos: Vec3f,
    /// Velocidad.
    pub vel: Vec3f,
    /// Comportamiento del objeto.
    pub behavior: BehaviorType,
    /// Si el objeto está activo en el frame actual.
    pub active: bool,
}

impl Default for GameObject {
    fn default() -> Self {
        Self {
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            active: false,
        }
    }
}

/// Pool de objetos de capacidad fija sin heap (ADR-011).
pub struct ObjectPool {
    objects: [GameObject; MAX_OBJECTS],
    active_count: usize,
}

impl Default for ObjectPool {
    fn default() -> Self {
        const EMPTY_OBJ: GameObject = GameObject {
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            active: false,
        };
        Self {
            objects: [EMPTY_OBJ; MAX_OBJECTS],
            active_count: 0,
        }
    }
}

impl ObjectPool {
    /// Crea un pool de objetos vacío.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Spawnea un objeto en el pool y devuelve su ID.
    pub fn spawn(&mut self, pos: Vec3f, behavior: BehaviorType) -> Option<ObjectId> {
        for (idx, obj) in self.objects.iter_mut().enumerate() {
            if !obj.active {
                obj.pos = pos;
                obj.vel = Vec3f::ZERO;
                obj.behavior = behavior;
                obj.active = true;
                self.active_count += 1;
                return Some(ObjectId(idx as u16));
            }
        }
        None
    }

    /// Despacha la lógica de actualización para todos los objetos activos.
    pub fn step(&mut self) {
        for obj in self.objects.iter_mut() {
            if obj.active {
                obj.pos.x += obj.vel.x;
                obj.pos.y += obj.vel.y;
                obj.pos.z += obj.vel.z;
            }
        }
    }

    /// Devuelve un slice de los objetos activos para renderizado.
    pub fn active_objects(&self) -> impl Iterator<Item = &GameObject> {
        self.objects.iter().filter(|o| o.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spawn_y_despacho_de_objetos() {
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn(Vec3f::new(0.0, 10.0, 0.0), BehaviorType::Coin)
            .unwrap();
        assert_eq!(id, ObjectId(0));

        let first_obj = pool.active_objects().next().unwrap();
        assert_eq!(first_obj.behavior, BehaviorType::Coin);
    }
}
