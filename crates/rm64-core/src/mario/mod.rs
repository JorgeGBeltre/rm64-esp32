//! Estado de Mario, máquina de acciones y física del jugador.
//!
//! Reimplementación determinista en `no_std` de `mario.c` y `mario_step.c` de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod air;
pub mod airborne;
pub mod jumps;
pub mod physics;
pub mod step;

use crate::collision::SpatialCollisionGrid;
use crate::ControllerState;
use rm64_math::{atan2s, Angle, Vec3f};

/// Definiciones de constantes de acciones de Mario.
pub mod actions {
    /// Acción no inicializada.
    pub const ACT_UNINITIALIZED: u32 = 0x0000_0000;

    /// Mascara de grupo de acción.
    pub const ACT_GROUP_MASK: u32 = 0x0000_01C0;
    /// Grupo: Estacionario (Suelo).
    pub const ACT_GROUP_STATIONARY: u32 = 0 << 6;
    /// Grupo: En movimiento (Suelo).
    pub const ACT_GROUP_MOVING: u32 = 1 << 6;
    /// Grupo: En el aire.
    pub const ACT_GROUP_AIRBORNE: u32 = 2 << 6;
    /// Grupo: Sumergido (Agua).
    pub const ACT_GROUP_SUBMERGED: u32 = 3 << 6;
    /// Grupo: Escena / Cinemática.
    pub const ACT_GROUP_CUTSCENE: u32 = 4 << 6;

    /// Flag: Acción estacionaria.
    pub const ACT_FLAG_STATIONARY: u32 = 1 << 9;
    /// Flag: Acción en movimiento.
    pub const ACT_FLAG_MOVING: u32 = 1 << 10;
    /// Flag: Acción aérea.
    pub const ACT_FLAG_AIR: u32 = 1 << 11;
    /// Flag: Acción de ataque.
    pub const ACT_FLAG_ATTACKING: u32 = 1 << 23;

    // Acciones Estacionarias
    /// Reposo.
    pub const ACT_IDLE: u32 = 0x0C40_0201;
    /// Agacharse inicio.
    pub const ACT_START_CROUCHING: u32 = 0x0C00_8220;
    /// Agachado.
    pub const ACT_CROUCHING: u32 = 0x0C00_8221;
    /// Agacharse fin.
    pub const ACT_STOP_CROUCHING: u32 = 0x0C00_8222;
    /// Parada de frenado.
    pub const ACT_BRAKING_STOP: u32 = 0x0C00_023D;
    /// Aterrizaje de salto parado.
    pub const ACT_JUMP_LAND_STOP: u32 = 0x0C00_0230;

    // Acciones de Movimiento
    /// Caminar.
    pub const ACT_WALKING: u32 = 0x0400_0440;
    /// Dar media vuelta.
    pub const ACT_TURNING_AROUND: u32 = 0x0000_0443;
    /// Frenar.
    pub const ACT_BRAKING: u32 = 0x0400_0445;
    /// Desacelerar.
    pub const ACT_DECELERATING: u32 = 0x0400_044A;
    /// Aterrizaje en movimiento.
    pub const ACT_JUMP_LAND: u32 = 0x0400_0470;

    // Acciones Aéreas
    /// Salto simple.
    pub const ACT_JUMP: u32 = 0x0300_0880;
    /// Doble salto.
    pub const ACT_DOUBLE_JUMP: u32 = 0x0300_0881;
    /// Triple salto.
    pub const ACT_TRIPLE_JUMP: u32 = 0x0300_0882;
    /// Salto de pared (Wall kick).
    pub const ACT_WALL_KICK_AIR: u32 = 0x0300_0886;
    /// Salto largo (Long jump).
    pub const ACT_LONG_JUMP: u32 = 0x0300_0888;
    /// Salto mortal hacia atrás (Backflip).
    pub const ACT_BACKFLIP: u32 = 0x0300_088D;
    /// Salto lateral (Sideflip).
    pub const ACT_SIDE_FLIP: u32 = 0x0300_0887;
    /// Caída libre.
    pub const ACT_FREEFALL: u32 = 0x0100_088C;
    /// Pisotón en el aire (Ground Pound).
    pub const ACT_GROUND_POUND: u32 = 0x0080_08A9;
    /// Planchazo / Tirarse de cabeza (Dive).
    pub const ACT_DIVE: u32 = 0x0188_088E;

    // Acciones Acuáticas
    /// Flotar en el agua.
    pub const ACT_WATER_IDLE: u32 = 0x3800_00C1;
    /// Nadar estático / brazada.
    pub const ACT_SWIMMING_ENDLESS: u32 = 0x3000_00C2;
    /// Pataleo constante (Flutter kick).
    pub const ACT_FLUTTER_KICK: u32 = 0x3000_00C3;
}

/// Estado numérico de Mario durante un frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MarioState {
    /// Acción actual.
    pub action: u32,
    /// Acción previa.
    pub prev_action: u32,
    /// Temporizador de la acción actual en frames.
    pub action_timer: u16,

    /// Posición en coordenadas de mundo.
    pub pos: Vec3f,
    /// Vector de velocidad (unidades por segundo / frame).
    pub vel: Vec3f,
    /// Velocidad hacia adelante en el plano horizontal (xz).
    pub forward_vel: f32,

    /// Orientación de la cara (yaw, pitch, roll).
    pub face_angle: (Angle, Angle, Angle),

    /// Magnitud pretendida del stick (-80..=80).
    pub intended_mag: f32,
    /// Ángulo pretendido del movimiento (según la cámara).
    pub intended_yaw: Angle,

    /// Altura del suelo actual.
    pub floor_height: f32,
    /// Salud de Mario (8 sectores de 0x100 = 0x800 max).
    pub health: i16,
}

impl Default for MarioState {
    fn default() -> Self {
        Self {
            action: actions::ACT_IDLE,
            prev_action: actions::ACT_UNINITIALIZED,
            action_timer: 0,
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            forward_vel: 0.0,
            face_angle: (Angle::ZERO, Angle::ZERO, Angle::ZERO),
            intended_mag: 0.0,
            intended_yaw: Angle::ZERO,
            floor_height: 0.0,
            health: 0x0800,
        }
    }
}

impl MarioState {
    /// Crea un nuevo estado de Mario en la posición inicial dada.
    #[must_use]
    pub fn new(pos: Vec3f) -> Self {
        Self {
            pos,
            ..Self::default()
        }
    }

    /// Cambia la acción de Mario.
    pub fn set_action(&mut self, action: u32) {
        if self.action != action {
            self.prev_action = self.action;
            self.action = action;
            self.action_timer = 0;
        }
    }

    /// Procesa la entrada del mando y calcula la intención de movimiento de Mario.
    pub fn update_inputs(&mut self, input: &ControllerState, cam_yaw: Angle) {
        let mag_sq = (input.stick_x as i32 * input.stick_x as i32
            + input.stick_y as i32 * input.stick_y as i32) as f32;

        if mag_sq > 0.0 {
            // Ángulo relativo del stick usando atan2s
            let stick_angle = Angle(atan2s(input.stick_y as f32, input.stick_x as f32));
            self.intended_yaw = cam_yaw.wrapping_add(stick_angle);

            // Magnitud normalizada en 0..=32.0 (mapeada a rango SM64)
            let mag = libm::sqrtf(mag_sq);
            self.intended_mag = (mag / 80.0 * 32.0).min(32.0);
        } else {
            self.intended_mag = 0.0;
        }
    }

    /// Ejecuta la física de Mario para un frame.
    pub fn step(&mut self, grid: &SpatialCollisionGrid) {
        self.action_timer = self.action_timer.saturating_add(1);

        // Detectar suelo
        let floor_hit = grid.find_floor(self.pos);
        if let Some(ref hit) = floor_hit {
            self.floor_height = hit.height;
        } else {
            self.floor_height = -10_000.0;
        }

        // Despacho de grupos de acciones
        let group = self.action & actions::ACT_GROUP_MASK;
        match group {
            actions::ACT_GROUP_STATIONARY => self.step_stationary(),
            actions::ACT_GROUP_MOVING => self.step_moving(),
            actions::ACT_GROUP_AIRBORNE => self.step_airborne(),
            actions::ACT_GROUP_SUBMERGED => self.step_submerged(),
            _ => self.step_stationary(),
        }

        // Integración de posición básica
        self.pos.x += self.vel.x;
        self.pos.y += self.vel.y;
        self.pos.z += self.vel.z;

        // Fijar al suelo si está en o por debajo del suelo
        if self.pos.y <= self.floor_height {
            self.pos.y = self.floor_height;
            self.vel.y = 0.0;
        }
    }

    fn step_stationary(&mut self) {
        self.vel.x = 0.0;
        self.vel.z = 0.0;
        self.forward_vel = 0.0;

        if self.intended_mag > 0.0 {
            self.set_action(actions::ACT_WALKING);
        }
    }

    fn step_moving(&mut self) {
        if self.intended_mag == 0.0 {
            self.forward_vel *= 0.8; // Fricción básica
            if self.forward_vel.abs() < 0.5 {
                self.set_action(actions::ACT_IDLE);
            }
        } else {
            // Orientar gradualmente a Mario hacia intended_yaw
            self.face_angle.0 = self.intended_yaw;
            self.forward_vel = self.intended_mag;
        }

        // Trigonometría por LUT usando las funciones de Angle
        self.vel.x = self.forward_vel * self.face_angle.0.sin();
        self.vel.z = self.forward_vel * self.face_angle.0.cos();
    }

    fn step_airborne(&mut self) {
        // Gravedad de SM64 (-4.0 unidades / frame^2 en caída libre)
        self.vel.y -= 4.0;

        if self.pos.y <= self.floor_height {
            self.pos.y = self.floor_height;
            self.vel.y = 0.0;
            if self.intended_mag > 0.0 {
                self.set_action(actions::ACT_WALKING);
            } else {
                self.set_action(actions::ACT_IDLE);
            }
        }
    }

    fn step_submerged(&mut self) {
        // Flotabilidad y fricción del agua de SM64
        self.forward_vel *= 0.92;
        self.vel.y = (self.vel.y * 0.90) + 1.0; // Flotabilidad hacia arriba

        if self.intended_mag > 0.0 {
            self.face_angle.0 = self.intended_yaw;
            self.forward_vel = (self.forward_vel + 2.0).min(16.0);
        }

        self.vel.x = self.forward_vel * self.face_angle.0.sin();
        self.vel.z = self.forward_vel * self.face_angle.0.cos();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{Surface, SurfaceType};

    #[test]
    fn test_mario_cae_por_gravedad_y_aterriza() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
        mario.set_action(actions::ACT_FREEFALL);

        let floor_surf = Surface::from_f32(
            Vec3f::new(-1000.0, 0.0, -1000.0),
            Vec3f::new(0.0, 0.0, 1000.0),
            Vec3f::new(1000.0, 0.0, -1000.0),
            SurfaceType::Default,
        );
        let surfaces = [floor_surf];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Simular 30 frames de caída
        for _ in 0..30 {
            mario.step(&grid);
        }

        assert_eq!(mario.pos.y, 0.0);
        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    #[test]
    fn test_mario_flota_en_el_agua() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 50.0, 0.0));
        mario.set_action(actions::ACT_WATER_IDLE);

        let surfaces = [];
        let grid = SpatialCollisionGrid::new(&surfaces);

        mario.step(&grid);
        assert!(mario.vel.y > 0.0); // Flotabilidad positiva en el agua
    }
}
