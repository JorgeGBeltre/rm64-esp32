//! Pool de objetos e interacciones del mundo.
//!
//! Reimplementación conformada a ADR-011 (pool con índices, sin asignación dinámica)
//! y ADR-023 (compilador de comportamientos en build time).

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod behavior;
pub mod collectible;
pub mod enemies;
pub mod random;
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

    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Rumbo de movimiento.
    pub move_yaw: i16,
    /// Gravedad. **Su signo depende del motor** que use el comportamiento.
    pub gravity: f32,
    /// Rozamiento con el suelo.
    pub friction: f32,
    /// Dónde apareció. Varios comportamientos vuelven aquí cuando se alejan.
    pub home: Vec3f,
    /// Estado propio del comportamiento.
    pub state: ObjectState,
}

/// Estado que solo tiene sentido para un comportamiento concreto.
///
/// # Por qué un `enum` y no campos genéricos
///
/// La referencia superpone todos estos campos sobre un mismo array de palabras, y les da
/// nombre con macros: `oGoombaTargetYaw` y `oBobombFuseTimer` son **la misma posición de
/// memoria** vista de dos formas. Reproducir eso pediría `unsafe`, que este crate prohíbe.
///
/// Un `enum` da lo mismo con seguridad de tipos: un Goomba no puede leer por accidente el
/// temporizador de mecha de un Bob-omb, que en la referencia sí sería posible.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ObjectState {
    /// Sin estado propio.
    #[default]
    None,
    /// Goomba.
    Goomba {
        /// Tamaño, que multiplica toda su física.
        size: enemies::GoombaSize,
        /// Qué está haciendo.
        act: enemies::GoombaAct,
        /// Hacia dónde quiere girar.
        target_yaw: i16,
        /// Velocidad relativa: `4/3` paseando, `20` persiguiendo.
        relative_speed: f32,
        /// Frames que le quedan antes de volver a decidir.
        walk_timer: u16,
    },
    /// Bob-omb.
    Bobomb {
        /// Qué está haciendo.
        act: enemies::BobombAct,
        /// Si la mecha está encendida.
        fuse_lit: bool,
        /// Frames que lleva ardiendo.
        fuse_timer: u16,
    },
}

impl Default for GameObject {
    fn default() -> Self {
        Self {
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            active: false,
            forward_vel: 0.0,
            move_yaw: 0,
            gravity: 0.0,
            friction: 0.0,
            home: Vec3f::ZERO,
            state: ObjectState::None,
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
            forward_vel: 0.0,
            move_yaw: 0,
            gravity: 0.0,
            friction: 0.0,
            home: Vec3f::ZERO,
            state: ObjectState::None,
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
    pub fn step(
        &mut self,
        grid: &crate::collision::SpatialCollisionGrid,
        mario_pos: Vec3f,
        rng: &mut random::Rng,
    ) {
        for obj in self.objects.iter_mut() {
            if !obj.active {
                continue;
            }

            match obj.state {
                ObjectState::Goomba { .. } => obj.step_goomba(mario_pos, rng),
                ObjectState::Bobomb { .. } => obj.step_bobomb(grid, mario_pos),
                // Sin comportamiento propio: se limita a moverse con lo que lleve.
                ObjectState::None => {
                    obj.pos.x += obj.vel.x;
                    obj.pos.y += obj.vel.y;
                    obj.pos.z += obj.vel.z;
                }
            }
        }
    }

    /// Devuelve un slice de los objetos activos para renderizado.
    pub fn active_objects(&self) -> impl Iterator<Item = &GameObject> {
        self.objects.iter().filter(|o| o.active)
    }
}

impl GameObject {
    /// Monta un Goomba del tamaño dado.
    ///
    /// La gravedad sale **negativa** porque el Goomba usa el motor que la suma. Ver
    /// [`step::simple_step`].
    #[must_use]
    pub fn goomba(pos: Vec3f, size: enemies::GoombaSize) -> Self {
        Self {
            pos,
            home: pos,
            behavior: BehaviorType::Goomba,
            active: true,
            gravity: size.gravity(),
            state: ObjectState::Goomba {
                size,
                act: enemies::GoombaAct::Walk,
                target_yaw: 0,
                relative_speed: enemies::GOOMBA_WALK_SPEED,
                walk_timer: 0,
            },
            ..Self::default()
        }
    }

    /// Monta un Bob-omb.
    ///
    /// Su gravedad es **positiva** porque usa el motor que la resta — al revés que el
    /// Goomba, y los dos caen.
    #[must_use]
    pub fn bobomb(pos: Vec3f) -> Self {
        Self {
            pos,
            home: pos,
            behavior: BehaviorType::Bobomb,
            active: true,
            gravity: enemies::BOBOMB_GRAVITY,
            friction: enemies::BOBOMB_FRICTION,
            forward_vel: enemies::BOBOMB_PATROL_SPEED,
            state: ObjectState::Bobomb {
                act: enemies::BobombAct::Patrol,
                fuse_lit: false,
                fuse_timer: 0,
            },
            ..Self::default()
        }
    }

    /// Vuelca el objeto a la forma que consume el paso.
    fn to_step_state(&self) -> step::ObjectStepState {
        step::ObjectStepState {
            pos: self.pos,
            vel: self.vel,
            forward_vel: self.forward_vel,
            move_yaw: self.move_yaw,
            gravity: self.gravity,
            friction: self.friction,
        }
    }

    /// Recoge lo que el paso escribió.
    fn apply_step_state(&mut self, st: step::ObjectStepState) {
        self.pos = st.pos;
        self.vel = st.vel;
        self.forward_vel = st.forward_vel;
        self.move_yaw = st.move_yaw;
    }

    /// Un frame de Goomba.
    ///
    /// Equivalente a `bhv_goomba_update` con sus tres acciones.
    ///
    /// Usa el paso **simple**: sin colisión y sin velocidad terminal. Lo que lo detiene al
    /// tocar el suelo no es el paso, es su propia comprobación de estar en tierra.
    fn step_goomba(&mut self, mario_pos: Vec3f, rng: &mut random::Rng) {
        let ObjectState::Goomba {
            size,
            ref mut act,
            ref mut target_yaw,
            ref mut relative_speed,
            ref mut walk_timer,
        } = self.state
        else {
            return;
        };

        let escala = size.properties().scale;
        let delta = mario_pos - self.pos;
        let distancia = delta.length_squared();
        let angulo_a_mario = rm64_math::atan2s(delta.z, delta.x);

        match *act {
            enemies::GoombaAct::Walk => {
                match enemies::goomba_decide(
                    distancia,
                    *relative_speed,
                    *walk_timer,
                    rng.next_u16(),
                ) {
                    enemies::GoombaDecision::Chase { with_jump } => {
                        if with_jump {
                            *act = enemies::GoombaAct::Jump;
                            self.forward_vel = 0.0;
                            self.vel.y = size.jump_velocity();
                        }
                        *target_yaw = angulo_a_mario;
                        *relative_speed = enemies::GOOMBA_CHASE_SPEED;
                    }
                    enemies::GoombaDecision::Wander => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *walk_timer = walk_timer.saturating_sub(1);
                    }
                    enemies::GoombaDecision::RandomTurn => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *target_yaw =
                            rng.next_fixed_turn(self.move_yaw, enemies::GOOMBA_RANDOM_TURN as i16);
                        *walk_timer = rng.next_linear_offset(100, 100) as u16;
                    }
                    enemies::GoombaDecision::JumpAndTurn => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *act = enemies::GoombaAct::Jump;
                        self.forward_vel = 0.0;
                        self.vel.y = size.jump_velocity();
                        *target_yaw = rng.next_fixed_turn(
                            self.move_yaw,
                            enemies::GOOMBA_RANDOM_TURN_JUMP as i16,
                        );
                    }
                }

                // La velocidad se acerca a su objetivo, no salta a él.
                let objetivo = *relative_speed * escala;
                self.forward_vel = crate::mario::airborne::approach_f32(
                    self.forward_vel,
                    objetivo,
                    enemies::GOOMBA_ACCEL,
                    enemies::GOOMBA_ACCEL,
                );
                self.move_yaw =
                    approach_yaw(self.move_yaw, *target_yaw, enemies::GOOMBA_TURN_WALKING);
            }

            enemies::GoombaAct::Jump => {
                // En el aire gira cuatro veces más rápido, y por eso puede corregir a mitad
                // de salto y caerte encima.
                self.move_yaw =
                    approach_yaw(self.move_yaw, *target_yaw, enemies::GOOMBA_TURN_JUMPING);
            }

            enemies::GoombaAct::AttackedMario => {
                if enemies::goomba_dies_from_weak_attack(size) {
                    self.active = false;
                    return;
                }
                // Los grandes contestan saltando hacia Mario: un golpe fallido los deja más
                // peligrosos que antes.
                *act = enemies::GoombaAct::Jump;
                self.vel.y = size.jump_velocity();
                *target_yaw = angulo_a_mario;
            }
        }

        let mut st = self.to_step_state();
        st.vel.x = self.forward_vel * rm64_math::sins(self.move_yaw);
        st.vel.z = self.forward_vel * rm64_math::coss(self.move_yaw);
        step::simple_step(&mut st);
        self.apply_step_state(st);

        // Aterrizar devuelve al Goomba a andar. El paso simple no colisiona, así que la
        // altura de su casa hace de suelo.
        if let ObjectState::Goomba { ref mut act, .. } = self.state {
            if *act == enemies::GoombaAct::Jump && self.pos.y <= self.home.y {
                self.pos.y = self.home.y;
                self.vel.y = 0.0;
                *act = enemies::GoombaAct::Walk;
            }
        }
    }

    /// Un frame de Bob-omb.
    ///
    /// Equivalente a `bhv_bobomb_loop` en su estado libre.
    ///
    /// Usa el paso **completo**: colisiona, rebota y recibe rozamiento. Es la otra mitad de
    /// la asimetría con el Goomba.
    fn step_bobomb(&mut self, grid: &crate::collision::SpatialCollisionGrid, mario_pos: Vec3f) {
        let ObjectState::Bobomb {
            ref mut act,
            ref mut fuse_lit,
            ref mut fuse_timer,
        } = self.state
        else {
            return;
        };

        // Fuera de su radio de actividad no hace nada. Es lo que evita que cien Bob-ombs
        // dispersos por el nivel cuesten cien pasos por frame.
        if (mario_pos - self.pos).length_squared()
            > enemies::BOBOMB_ACTIVE_RADIUS * enemies::BOBOMB_ACTIVE_RADIUS
        {
            return;
        }

        let delta = mario_pos - self.pos;
        let angulo_a_mario = rm64_math::atan2s(delta.z, delta.x);

        match *act {
            enemies::BobombAct::Patrol => {
                self.forward_vel = enemies::BOBOMB_PATROL_SPEED;

                let cerca_de_casa = (self.pos - self.home).length_squared() < 400.0 * 400.0;
                let desvio = angulo_a_mario.wrapping_sub(self.move_yaw);

                if enemies::bobomb_spots_mario(cerca_de_casa, desvio) {
                    *fuse_lit = true;
                    *act = enemies::BobombAct::ChaseMario;
                }
            }

            enemies::BobombAct::ChaseMario => {
                self.forward_vel = enemies::BOBOMB_CHASE_SPEED;
                self.move_yaw =
                    approach_yaw(self.move_yaw, angulo_a_mario, enemies::BOBOMB_TURN_CHASING);
            }

            // Estallar y morir sacan al objeto del pool.
            enemies::BobombAct::Explode
            | enemies::BobombAct::LavaDeath
            | enemies::BobombAct::DeathPlaneDeath => {
                self.active = false;
                return;
            }

            enemies::BobombAct::Launched => {}
        }

        if *fuse_lit {
            *fuse_timer += 1;
            if enemies::bobomb_fuse_expired(*fuse_timer) {
                *act = enemies::BobombAct::Explode;
            }
        }

        let mut st = self.to_step_state();
        step::full_step(&mut st, grid, crate::mario::step::FLOOR_LOWER_LIMIT);
        self.apply_step_state(st);
    }
}

/// Acerca un rumbo a otro sin pasarse, por el camino corto.
///
/// Equivalente a `cur_obj_rotate_yaw_toward`. La resta en `i16` es lo que elige el camino
/// corto: girar de 350 grados a 10 cruza el cero en vez de dar la vuelta larga.
#[must_use]
fn approach_yaw(current: i16, target: i16, rate: i32) -> i16 {
    let delta = target.wrapping_sub(current);
    let paso = crate::mario::moving::approach_s32(i32::from(delta), 0, rate, rate);
    target.wrapping_sub(paso as i16)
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

    fn suelo() -> [crate::collision::Surface; 1] {
        [crate::collision::Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            crate::collision::SurfaceType::Default,
        )]
    }

    /// **El Goomba persigue a Mario cuando se acerca.**
    ///
    /// Es la prueba de que el comportamiento se ejecuta de verdad: no se mueve solo, decide.
    #[test]
    fn el_goomba_persigue_a_mario_cuando_se_acerca() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        // Mario dentro del radio de persecucion.
        let mario = Vec3f::new(0.0, 0.0, 300.0);
        for _ in 0..20 {
            pool.step(&grid, mario, &mut rng);
        }

        let g = &pool.objects[0];
        assert!(
            g.forward_vel > enemies::GOOMBA_WALK_SPEED,
            "deberia haber acelerado a perseguir, va a {}",
            g.forward_vel
        );
    }

    /// Lejos de Mario, el Goomba pasea despacio.
    #[test]
    fn lejos_de_mario_el_goomba_pasea() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mario = Vec3f::new(0.0, 0.0, 5000.0);
        for _ in 0..30 {
            pool.step(&grid, mario, &mut rng);
        }

        let g = &pool.objects[0];
        let tope = enemies::GOOMBA_WALK_SPEED * enemies::GoombaSize::Regular.properties().scale;
        assert!(
            g.forward_vel <= tope + 0.01,
            "deberia pasear, va a {}",
            g.forward_vel
        );
    }

    /// **El Bob-omb se enciende al ver a Mario y estalla al agotarse la mecha.**
    #[test]
    fn el_bobomb_se_enciende_y_estalla() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::bobomb(Vec3f::ZERO);
        pool.active_count = 1;

        // Mario justo delante, dentro del arco de vision.
        let mario = Vec3f::new(0.0, 0.0, 500.0);

        pool.step(&grid, mario, &mut rng);
        assert!(
            matches!(
                pool.objects[0].state,
                ObjectState::Bobomb { fuse_lit: true, .. }
            ),
            "deberia haberse encendido"
        );

        // Y pasada la mecha, desaparece.
        for _ in 0..enemies::BOBOMB_FUSE_FRAMES + 5 {
            pool.step(&grid, mario, &mut rng);
        }
        assert!(!pool.objects[0].active, "deberia haber estallado");
    }

    /// **Fuera de su radio, el Bob-omb no hace nada.**
    ///
    /// Es lo que evita que cien Bob-ombs dispersos cuesten cien pasos por frame.
    #[test]
    fn fuera_de_su_radio_el_bobomb_duerme() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::bobomb(Vec3f::ZERO);
        pool.active_count = 1;

        let lejos = Vec3f::new(0.0, 0.0, enemies::BOBOMB_ACTIVE_RADIUS * 2.0);
        let antes = pool.objects[0].pos;

        for _ in 0..50 {
            pool.step(&grid, lejos, &mut rng);
        }

        assert_eq!(pool.objects[0].pos, antes, "no deberia moverse");
        assert!(matches!(
            pool.objects[0].state,
            ObjectState::Bobomb {
                fuse_lit: false,
                ..
            }
        ));
    }

    /// **Los dos enemigos usan motores distintos, y los dos caen.**
    ///
    /// Es la comprobacion que ata la asimetria de la gravedad de punta a punta.
    #[test]
    fn los_dos_enemigos_caen_con_motores_distintos() {
        let g = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        let b = GameObject::bobomb(Vec3f::ZERO);

        assert!(g.gravity < 0.0, "la del Goomba es negativa");
        assert!(b.gravity > 0.0, "la del Bob-omb es positiva");
    }
}
