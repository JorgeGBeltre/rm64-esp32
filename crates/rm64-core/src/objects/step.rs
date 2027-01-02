//! El paso genérico de objeto: lo que comparten los ciento y pico comportamientos.
//!
//! Reimplementación de `object_step` y `calc_new_obj_vel_and_pos_y`
//! (`game/obj_behaviors.c`) y de `cur_obj_move_using_vel_and_gravity`
//! (`game/object_helpers.c`). Ver ADR-002.
//!
//! # Los dos motores no se parecen en casi nada
//!
//! Ya se veía en los enemigos que la gravedad lleva signo opuesto en cada uno. Mirándolos
//! enteros, la diferencia es mucho mayor:
//!
//! |  | Completo | Simple |
//! |---|---|---|
//! | gravedad | se **resta** | se **suma** |
//! | velocidad terminal | ±75 | **ninguna** |
//! | colisión | suelo, paredes, agua | ninguna |
//! | límite del mundo | no | **±12000 en X y Z** |
//! | rebote | sí | no |
//!
//! No son dos variantes del mismo paso: son dos formas distintas de mover un objeto, y cada
//! comportamiento elige la suya. El Bob-omb usa el completo; el Goomba, el simple.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use crate::collision::SpatialCollisionGrid;
use rm64_math::{atan2s, coss, sins, Vec3f};

/// Banderas que devuelve el paso completo. `include/object_constants.h:44-47`.
pub mod col_flags {
    /// Está tocando el suelo.
    pub const GROUNDED: u16 = 1 << 0;
    /// Chocó con una pared.
    pub const HIT_WALL: u16 = 1 << 1;
    /// Está bajo el agua.
    pub const UNDERWATER: u16 = 1 << 2;
    /// No tiene velocidad vertical.
    pub const NO_Y_VEL: u16 = 1 << 3;
}

/// Velocidad vertical máxima del paso completo, en los dos sentidos.
///
/// El paso simple **no tiene ninguna**, y la referencia lo anota.
pub const TERMINAL_VELOCITY: f32 = 75.0;

/// Velocidad de caída por encima de la cual un objeto rebota al tocar el suelo.
///
/// Por debajo se para en seco. Es lo que hace que una caída corta no bote y una larga sí.
pub const BOUNCE_THRESHOLD: f32 = -17.5;

/// Altura sobre el suelo por debajo de la cual el objeto «pisa».
///
/// **Treinta y siete unidades.** Dentro de esa franja el objeto se orienta al suelo, recibe
/// la componente horizontal de la gravedad y se le aplica rozamiento. Por encima está en
/// vuelo libre y el suelo no le hace nada.
///
/// Es lo que permite que un objeto ruede por una cuesta en vez de quedarse quieto encima.
pub const GROUND_BAND: f32 = 37.0;

/// Velocidad por debajo de la cual una componente horizontal se considera cero.
///
/// Sin este corte, el ruido de la coma flotante mantendría a los objetos deslizándose
/// eternamente por un suelo llano.
pub const VEL_EPSILON: f32 = 0.000_001;

/// Normal Y por debajo de la cual un suelo no agarra nada.
///
/// En una cuesta más empinada que esto el rozamiento se anula del todo — salvo que el objeto
/// tenga rozamiento casi perfecto, que es la excepción de la condición.
pub const NO_FRICTION_NORMAL_Y: f32 = 0.2;
/// Rozamiento a partir del cual un objeto agarra hasta en las cuestas más empinadas.
pub const PERFECT_FRICTION: f32 = 0.9999;

/// Mitad del lado del mundo que acepta el paso simple.
///
/// Fuera de este cuadrado el objeto **no se mueve en absoluto**: ni cae. La referencia lo
/// comprueba antes de tocar nada.
pub const SIMPLE_STEP_BOUNDS: f32 = 12000.0;

/// Estado de un objeto que el paso lee y escribe.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ObjectStepState {
    /// Posición.
    pub pos: Vec3f,
    /// Velocidad en los tres ejes.
    pub vel: Vec3f,
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Rumbo de movimiento.
    pub move_yaw: i16,
    /// Gravedad. **El signo depende del motor.**
    pub gravity: f32,
    /// Rozamiento con el suelo.
    pub friction: f32,
}

/// Rozamiento efectivo de un objeto en un suelo dado.
///
/// Equivalente a `calc_obj_friction`. En una cuesta muy empinada el rozamiento se anula, y
/// por eso los objetos se despeñan por las paredes inclinadas en vez de frenar.
///
/// La excepción son los objetos con rozamiento casi perfecto, que agarran igual.
#[must_use]
pub fn object_friction(friction: f32, floor_normal_y: f32) -> f32 {
    if floor_normal_y < NO_FRICTION_NORMAL_Y && friction < PERFECT_FRICTION {
        0.0
    } else {
        friction
    }
}

/// Paso **simple**: mover por velocidad y gravedad, sin colisión.
///
/// Equivalente a `cur_obj_move_using_vel_and_gravity`.
///
/// # Tres cosas que lo distinguen del completo
///
/// La gravedad se **suma** (por eso sus constantes son negativas), no hay velocidad
/// terminal, y **fuera de un cuadrado de ±12000 el objeto no se mueve**. Esa última no es un
/// recorte de la posición: es un retorno anticipado, así que un objeto que salga de esa caja
/// se queda congelado en el aire.
pub fn simple_step(st: &mut ObjectStepState) {
    if !within_simple_bounds(st.pos) {
        return;
    }

    st.pos.x += st.vel.x;
    st.pos.z += st.vel.z;
    // Se suma, y sin velocidad terminal. La referencia lo anota.
    st.vel.y += st.gravity;
    st.pos.y += st.vel.y;
}

/// Si una posición cae dentro del cuadrado que el paso simple acepta.
#[must_use]
pub fn within_simple_bounds(pos: Vec3f) -> bool {
    (-SIMPLE_STEP_BOUNDS..=SIMPLE_STEP_BOUNDS).contains(&pos.x)
        && (-SIMPLE_STEP_BOUNDS..=SIMPLE_STEP_BOUNDS).contains(&pos.z)
}

/// Reparte la velocidad hacia adelante en sus componentes horizontales.
///
/// Equivalente a `cur_obj_compute_vel_xz`.
pub fn compute_vel_xz(st: &mut ObjectStepState) {
    st.vel.x = st.forward_vel * sins(st.move_yaw);
    st.vel.z = st.forward_vel * coss(st.move_yaw);
}

/// Resuelve el movimiento vertical contra el suelo.
///
/// Equivalente a `calc_new_obj_vel_and_pos_y`.
///
/// # La franja de treinta y siete unidades
///
/// Es lo que decide si el objeto está «pisando». Dentro de ella recibe la componente
/// horizontal de la gravedad —que es lo que lo hace rodar cuesta abajo— y el rozamiento del
/// suelo. Por encima está en vuelo libre y el suelo no le hace nada.
///
/// # Rebotar tiene umbral
///
/// Cayendo más rápido que el umbral, el objeto sale despedido a la mitad de su velocidad.
/// Más despacio, se para en seco. Una caída corta no bota y una larga sí.
pub fn resolve_vertical(st: &mut ObjectStepState, floor_y: f32, floor_normal: Vec3f) {
    // Se resta, y con velocidad terminal en los dos sentidos.
    st.vel.y -= st.gravity;
    st.vel.y = st.vel.y.clamp(-TERMINAL_VELOCITY, TERMINAL_VELOCITY);

    st.pos.y += st.vel.y;

    if st.pos.y < floor_y {
        st.pos.y = floor_y;

        if st.vel.y < BOUNCE_THRESHOLD {
            // Rebota a la mitad de la velocidad con la que llegó.
            st.vel.y = -(st.vel.y / 2.0);
        } else {
            st.vel.y = 0.0;
        }
    }

    // La comparación es entre **enteros**, como en la referencia: trunca los dos lados antes
    // de comparar, así que la franja real depende de dónde caiga el truncado.
    let py = st.pos.y as i32;
    let fy = floor_y as i32;
    if py >= fy && py < fy + GROUND_BAND as i32 {
        let (nx, ny, nz) = (floor_normal.x, floor_normal.y, floor_normal.z);

        let mut vx = st.forward_vel * sins(st.move_yaw);
        let mut vz = st.forward_vel * coss(st.move_yaw);

        // Componente horizontal de la gravedad: lo que hace rodar cuesta abajo. El
        // denominador es el módulo al cuadrado de la normal, que en una unitaria vale uno —
        // se conserva porque la referencia no da por hecho que lo sea.
        let horiz = nx * nx + nz * nz;
        let total = nx * nx + ny * ny + nz * nz;
        vx += nx * horiz / total * st.gravity * 2.0;
        vz += nz * horiz / total * st.gravity * 2.0;

        // Sin este corte, el ruido de la coma flotante dejaría los objetos deslizándose
        // eternamente por un suelo llano.
        if vx < VEL_EPSILON && vx > -VEL_EPSILON {
            vx = 0.0;
        }
        if vz < VEL_EPSILON && vz > -VEL_EPSILON {
            vz = 0.0;
        }

        // El rumbo se recalcula desde la velocidad, así que la cuesta puede reorientar al
        // objeto aunque él no quiera girar.
        if vx != 0.0 || vz != 0.0 {
            st.move_yaw = atan2s(vz, vx);
        }

        let f = object_friction(st.friction, ny);
        st.forward_vel = libm::sqrtf(vx * vx + vz * vz) * f;
    }
}

/// Paso **completo**: colisión, gravedad, rebote y rozamiento.
///
/// Equivalente a `object_step`. Devuelve las banderas de lo que ocurrió.
///
/// # Un suelo demasiado empinado cuenta como pared
///
/// Si el suelo de destino es impracticable, la referencia **cancela la bandera de pared en
/// vez de ponerla**, con un `XOR` que la deja a cero si estaba puesta. El objeto no se mueve
/// verticalmente ese frame. Es un camino raro y se conserva tal cual.
pub fn full_step(st: &mut ObjectStepState, grid: &SpatialCollisionGrid, water_level: f32) -> u16 {
    let mut flags = 0u16;

    let vel_x = st.forward_vel * sins(st.move_yaw);
    let vel_z = st.forward_vel * coss(st.move_yaw);
    let destino = Vec3f::new(st.pos.x + vel_x, st.pos.y, st.pos.z + vel_z);

    // Paredes: el empujón se aplica a la posición del objeto.
    let paredes = grid.find_wall_collisions(destino, 0.0, 60.0);
    if paredes.num_walls > 0 {
        flags |= col_flags::HIT_WALL;
    }

    match grid.find_floor(destino) {
        Some(suelo) => {
            if water_level > st.pos.y {
                flags |= col_flags::UNDERWATER;
            }
            resolve_vertical(st, suelo.height, suelo.normal);

            // Tocar el suelo se decide comparando enteros, igual que la franja.
            if st.pos.y as i32 == suelo.height as i32 {
                flags |= col_flags::GROUNDED;
            }
        }
        None => {
            // Sin suelo practicable el objeto no cae. La referencia además **quita** la
            // bandera de pared si estaba puesta, en vez de añadir nada.
            flags &= !col_flags::HIT_WALL;
        }
    }

    // La posición horizontal se actualiza con la velocidad **recalculada**, que la cuesta
    // puede haber cambiado. Por eso va después de resolver lo vertical y no antes.
    st.pos.x += st.forward_vel * sins(st.move_yaw);
    st.pos.z += st.forward_vel * coss(st.move_yaw);

    if st.vel.y as i32 == 0 {
        flags |= col_flags::NO_Y_VEL;
    }

    flags
}

/// Despacha un paso de movimiento genérico para un objeto transpilado del blob.
///
/// Aplica física de caída, velocidad horizontal y respuesta ante la proximidad con Mario.
pub fn step_transpiled_behavior(
    obj: &mut super::GameObject,
    grid: &SpatialCollisionGrid,
    mario_pos: Vec3f,
) {
    step_transpiled_behavior_ext(obj, grid, mario_pos, false, -11_000.0);
}

/// Variante extendida de [`step_transpiled_behavior`] que comunica si Mario está apoyado sobre la
/// plataforma actual (`gMarioObject->platform == o`) y la cota viva de agua bajo el objeto.
pub fn step_transpiled_behavior_ext(
    obj: &mut super::GameObject,
    grid: &SpatialCollisionGrid,
    mario_pos: Vec3f,
    mario_en_plataforma: bool,
    agua_bajo_obj: f32,
) {
    if !obj.active {
        return;
    }

    // `SET_OBJ_PHYSICS` guarda `oGravity` negativa hacia abajo (`-4.0`), mientras que
    // `resolve_vertical` (`step.rs:164`) RESTA `st.gravity` (`st.vel.y -= st.gravity`, positivo
    // hacia abajo). Además se excluyen los comportamientos cinemáticos/anclados que en C solo
    // activan gravedad en sub-estados de caída tardía.
    let nombre_bhv = rm64_assets::behaviors::BEHAVIORS
        .get(obj.bhv as usize)
        .map_or("", |(n, _)| *n);
    let bowser_en_agarre_o_vuelo = nombre_bhv == "bhvBowser"
        && matches!(obj.state, super::ObjectState::Script(sc) if sc.action >= 2);
    let usa_gravedad_libre = !bowser_en_agarre_o_vuelo
        && !matches!(
            nombre_bhv,
            "bhvPlatformOnTrack"
                | "bhvUkikiCage"
                | "bhvWoodenPost"
                | "bhvChainChompChainPart"
                | "bhvBooCage"
                | "bhvHorizontalGrindel"
                | "bhvAnimatedTexture"
                | "bhvWaterBomb"
                | "bhvFlyguyFlame"
                | "bhvUnusedParticleSpawn"
                | "bhvTweester"
                | "bhvEyerokBoss"
                | "bhvEyerokHand"
                | "bhvDDDMovingPole"
                | "bhvUnagi"
                | "bhvHiddenStaircaseStep"
                | "bhvSingleCoinGetsSpawned"
                | "bhvBreakableBoxSmall"
                | "bhvMantaRayWaterRing"
                | "bhvJetStreamWaterRing"
                | "bhvBowlingBall"
                | "bhvHidden1Up"
                | "bhvHidden1UpInPole"
                | "bhvFirePiranhaPlant"
                | "bhvMontyMole"
                | "bhvSLWalkingPenguin"
        );
    let gravedad_efectiva = if usa_gravedad_libre {
        // Los matones no llevan `SET_OBJ_PHYSICS`: su gravedad la ponen `bhv_small_bully_init` (4)
        // y `bhv_big_bully_init` (5). El jefe con secuaces está escondido hasta que caen.
        match nombre_bhv {
            _ if obj.model == super::modelos::NONE => -obj.gravity,
            "bhvSmallBully" | "bhvSmallChillBully" => 4.0,
            "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully" => 5.0,
            _ => -obj.gravity,
        }
    } else {
        0.0
    };

    // En `SET_OBJ_PHYSICS`, `friction > 1.0` (`1000 -> 10.0` en Bowser y otros actores de
    // `cur_obj_move_standard`) indica arrastre lineal, nunca ganancia exponencial `×10/frame` (`JEF-06`).
    let mut st = ObjectStepState {
        pos: obj.pos,
        vel: obj.vel,
        forward_vel: obj.forward_vel,
        move_yaw: obj.move_yaw,
        gravity: gravedad_efectiva,
        friction: obj.friction.clamp(0.0, 1.0),
    };

    // Solo caen los objetos que el original mueve con su física. Los que llevan su propia ruta
    // (raíles, pirámides de BitDW, anguila) ya se mueven solos en su ejecutor: aquí `obj.vel` es el
    // desplazamiento del fotograma anterior y volver a sumarlo los manda al cielo.
    if usa_gravedad_libre && gravedad_efectiva != 0.0 {
        // Consultar desde `pos.y + 120` para cubrir aleros inclinados (ej. tejado de Tuxie en CCM)
        // y no desplomar actores estacionarios miles de unidades a una ladera inferior si su soporte
        // dinámico está fuera de `oCollisionDistance` de Mario (excepto `bhvKoopaShell`, que nace
        // en el aire al romper su caja `!` en `SSL`/`LLL` y debe caer al suelo, `CAJ-10`).
        let probe = Vec3f::new(st.pos.x, st.pos.y + 120.0, st.pos.z);
        if let Some(floor) = grid.find_floor(probe).or_else(|| grid.find_floor(st.pos)) {
            // Solo si Mario está lejos: de cerca el soporte móvil ya está cargado y, si no hay suelo,
            // es que de verdad tiene que caer (el matón de `SL` al agua, las monedas de botín).
            let lejos = {
                let dx = mario_pos.x - st.pos.x;
                let dz = mario_pos.z - st.pos.z;
                dx * dx + dz * dz > 2_000.0 * 2_000.0
            };
            // Lo que está dentro del agua flota o nada: tampoco se cae al fondo.
            let vacio_bajo_soporte = (lejos || agua_bajo_obj > st.pos.y)
                && nombre_bhv != "bhvKoopaShell"
                && obj.forward_vel == 0.0
                && floor.height < obj.home.y - 320.0
                && st.pos.y >= obj.home.y - 16.0;
            if !vacio_bajo_soporte {
                resolve_vertical(&mut st, floor.height, floor.normal);
                obj.pos = st.pos;
                obj.vel = st.vel;
                obj.forward_vel = st.forward_vel;
                obj.move_yaw = st.move_yaw;
            }
        }
    }

    super::ejecutores::ejecutar_bucle_ext(obj, grid, mario_pos, mario_en_plataforma, agua_bajo_obj);

    // Orientar hacia la cámara si el script del objeto lo declara billboard. Se pregunta al
    // objeto y no a su `BehaviorType`: la bandera está compilada para los 233 comportamientos
    // del mundo, no solo para los siete que el motor simula.
    if obj.es_billboard() {
        let dx = mario_pos.x - obj.pos.x;
        let dz = mario_pos.z - obj.pos.z;
        let yaw_cam = atan2s(dz, dx);
        if obj.forward_vel == 0.0 {
            obj.move_yaw = yaw_cam;
        }
        obj.face_angle.y = yaw_cam;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{Surface, SurfaceType};

    fn llano() -> [Surface; 1] {
        [Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")]
    }

    /// Las banderas de colisión son las de la referencia.
    #[test]
    fn las_banderas_de_colision_son_las_de_la_referencia() {
        assert_eq!(col_flags::GROUNDED, 1);
        assert_eq!(col_flags::HIT_WALL, 2);
        assert_eq!(col_flags::UNDERWATER, 4);
        assert_eq!(col_flags::NO_Y_VEL, 8);
    }

    /// **El paso simple no tiene velocidad terminal.**
    ///
    /// Es lo que lo separa del completo, y la referencia lo anota. Una caída larga acelera
    /// sin techo.
    #[test]
    fn el_paso_simple_no_tiene_velocidad_terminal() {
        let mut st = ObjectStepState {
            gravity: -4.0,
            ..ObjectStepState::default()
        };

        for _ in 0..200 {
            simple_step(&mut st);
        }

        assert!(
            st.vel.y.abs() > TERMINAL_VELOCITY,
            "debería pasar del tope del otro motor, va a {}",
            st.vel.y
        );
    }

    /// **Fuera del cuadrado de ±12000 el objeto se congela.**
    ///
    /// No se recorta la posición: se sale de la función. Un objeto que salga de esa caja se
    /// queda quieto en el aire.
    #[test]
    fn fuera_del_cuadrado_el_objeto_se_congela() {
        let mut fuera = ObjectStepState {
            pos: Vec3f::new(SIMPLE_STEP_BOUNDS + 1.0, 500.0, 0.0),
            gravity: -4.0,
            ..ObjectStepState::default()
        };
        let antes = fuera.pos;

        for _ in 0..10 {
            simple_step(&mut fuera);
        }

        assert_eq!(fuera.pos, antes, "ni siquiera cae");
        assert_eq!(fuera.vel.y, 0.0);

        // Justo dentro, sí se mueve.
        let mut dentro = ObjectStepState {
            pos: Vec3f::new(SIMPLE_STEP_BOUNDS, 500.0, 0.0),
            gravity: -4.0,
            ..ObjectStepState::default()
        };
        simple_step(&mut dentro);
        assert!(dentro.pos.y < 500.0);
    }

    /// El límite del paso simple mira X y Z por separado.
    #[test]
    fn el_limite_del_paso_simple_mira_los_dos_ejes() {
        assert!(
            within_simple_bounds(Vec3f::new(0.0, 99_999.0, 0.0)),
            "la altura no cuenta"
        );
        assert!(!within_simple_bounds(Vec3f::new(0.0, 0.0, -20_000.0)));
        assert!(!within_simple_bounds(Vec3f::new(20_000.0, 0.0, 0.0)));
    }

    /// **El paso completo sí recorta la velocidad, en los dos sentidos.**
    #[test]
    fn el_paso_completo_recorta_la_velocidad() {
        let mut cayendo = ObjectStepState {
            pos: Vec3f::new(0.0, 100_000.0, 0.0),
            gravity: 2.5,
            ..ObjectStepState::default()
        };

        for _ in 0..500 {
            resolve_vertical(&mut cayendo, -100_000.0, Vec3f::new(0.0, 1.0, 0.0));
        }

        assert_eq!(cayendo.vel.y, -TERMINAL_VELOCITY);
    }

    /// **Rebotar tiene umbral: una caída corta no bota y una larga sí.**
    #[test]
    fn rebotar_tiene_umbral() {
        // Llegando despacio: se para en seco.
        let mut despacio = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            vel: Vec3f::new(0.0, -5.0, 0.0),
            gravity: 0.0,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut despacio, 0.0, Vec3f::new(0.0, 1.0, 0.0));
        assert_eq!(despacio.vel.y, 0.0);

        // Llegando rápido: rebota a la mitad.
        let mut rapido = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            vel: Vec3f::new(0.0, -40.0, 0.0),
            gravity: 0.0,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut rapido, 0.0, Vec3f::new(0.0, 1.0, 0.0));
        assert_eq!(rapido.vel.y, 20.0, "la mitad, y hacia arriba");
    }

    /// El rebote pierde exactamente la mitad de la velocidad.
    #[test]
    fn el_rebote_pierde_la_mitad() {
        let mut st = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            vel: Vec3f::new(0.0, -60.0, 0.0),
            gravity: 0.0,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut st, 0.0, Vec3f::new(0.0, 1.0, 0.0));
        assert_eq!(st.vel.y, 30.0);
    }

    /// **Una cuesta muy empinada anula el rozamiento.**
    ///
    /// Es lo que hace que los objetos se despeñen por las paredes inclinadas en vez de
    /// frenar. Los de rozamiento casi perfecto son la excepción.
    #[test]
    fn una_cuesta_muy_empinada_anula_el_rozamiento() {
        // Cuesta impracticable, rozamiento normal: se anula.
        assert_eq!(object_friction(0.8, 0.1), 0.0);

        // La misma cuesta con rozamiento casi perfecto: agarra.
        assert_eq!(object_friction(1.0, 0.1), 1.0);

        // En llano, siempre agarra.
        assert_eq!(object_friction(0.8, 1.0), 0.8);
    }

    /// **La franja de treinta y siete unidades decide si el objeto pisa.**
    ///
    /// Dentro recibe rozamiento y empuje de la cuesta; por encima está en vuelo libre.
    #[test]
    fn la_franja_decide_si_el_objeto_pisa() {
        let cuesta = Vec3f::new(0.6, 0.8, 0.0);

        // Justo encima del suelo: la cuesta lo empuja.
        let mut pisando = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            gravity: 2.5,
            friction: 0.8,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut pisando, 0.0, cuesta);
        assert!(
            pisando.forward_vel > 0.0,
            "debería empezar a rodar, va a {}",
            pisando.forward_vel
        );

        // Muy por encima: la cuesta no le hace nada.
        let mut volando = ObjectStepState {
            pos: Vec3f::new(0.0, 500.0, 0.0),
            gravity: 2.5,
            friction: 0.8,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut volando, 0.0, cuesta);
        assert_eq!(
            volando.forward_vel, 0.0,
            "en vuelo libre el suelo no le hace nada"
        );
    }

    /// **La cuesta puede reorientar al objeto aunque él no gire.**
    ///
    /// El rumbo se recalcula desde la velocidad resultante, no se conserva.
    #[test]
    fn la_cuesta_reorienta_al_objeto() {
        // Cuesta que baja hacia +X, objeto mirando a +Z.
        let mut st = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            move_yaw: 0,
            gravity: 2.5,
            friction: 0.8,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut st, 0.0, Vec3f::new(0.6, 0.8, 0.0));

        assert_ne!(st.move_yaw, 0, "debería haberse girado hacia la cuesta");
    }

    /// **El corte de velocidad evita el deslizamiento eterno.**
    ///
    /// En llano no hay componente horizontal de gravedad, así que sin el corte el ruido de
    /// la coma flotante mantendría al objeto moviéndose para siempre.
    #[test]
    fn en_llano_el_objeto_acaba_parado() {
        let mut st = ObjectStepState {
            pos: Vec3f::new(0.0, 1.0, 0.0),
            gravity: 2.5,
            friction: 0.8,
            ..ObjectStepState::default()
        };

        for _ in 0..100 {
            resolve_vertical(&mut st, 0.0, Vec3f::new(0.0, 1.0, 0.0));
        }

        assert_eq!(st.forward_vel, 0.0);
    }

    /// El paso completo informa de que está en el suelo.
    #[test]
    fn el_paso_completo_informa_del_suelo() {
        let surfaces = llano();
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut st = ObjectStepState {
            pos: Vec3f::new(0.0, 5.0, 0.0),
            gravity: 2.5,
            friction: 0.8,
            ..ObjectStepState::default()
        };

        let mut tocado = false;
        for _ in 0..20 {
            if full_step(&mut st, &grid, -10_000.0) & col_flags::GROUNDED != 0 {
                tocado = true;
                break;
            }
        }

        assert!(tocado, "debería acabar tocando el suelo");
        assert_eq!(st.pos.y, 0.0);
    }

    /// **Sin suelo, el paso completo no deja caer al objeto.**
    ///
    /// Y además quita la bandera de pared si estaba puesta, en vez de añadir nada.
    #[test]
    fn sin_suelo_el_paso_completo_no_deja_caer() {
        let surfaces: [Surface; 0] = [];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut st = ObjectStepState {
            pos: Vec3f::new(0.0, 500.0, 0.0),
            gravity: 2.5,
            ..ObjectStepState::default()
        };

        let flags = full_step(&mut st, &grid, -10_000.0);

        assert_eq!(st.pos.y, 500.0, "no cae");
        assert_eq!(flags & col_flags::HIT_WALL, 0, "y sin bandera de pared");
    }

    /// El agua se detecta comparando su nivel con la altura del objeto.
    #[test]
    fn el_agua_se_detecta_por_altura() {
        let surfaces = llano();
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut hundido = ObjectStepState {
            pos: Vec3f::new(0.0, 100.0, 0.0),
            gravity: 2.5,
            ..ObjectStepState::default()
        };
        let flags = full_step(&mut hundido, &grid, 1000.0);
        assert_ne!(flags & col_flags::UNDERWATER, 0);

        let mut seco = ObjectStepState {
            pos: Vec3f::new(0.0, 100.0, 0.0),
            gravity: 2.5,
            ..ObjectStepState::default()
        };
        let flags = full_step(&mut seco, &grid, -10_000.0);
        assert_eq!(flags & col_flags::UNDERWATER, 0);
    }

    /// **Los dos motores dan resultados opuestos con la misma constante.**
    ///
    /// Es la comprobación que ata todo el módulo: la gravedad no significa lo mismo en uno
    /// que en otro.
    #[test]
    fn los_dos_motores_interpretan_la_gravedad_al_reves() {
        let g = 2.5;

        let mut simple = ObjectStepState {
            gravity: g,
            ..ObjectStepState::default()
        };
        simple_step(&mut simple);

        let mut completo = ObjectStepState {
            pos: Vec3f::new(0.0, 10_000.0, 0.0),
            gravity: g,
            ..ObjectStepState::default()
        };
        resolve_vertical(&mut completo, -10_000.0, Vec3f::new(0.0, 1.0, 0.0));

        assert!(simple.vel.y > 0.0, "el simple sube con gravedad positiva");
        assert!(completo.vel.y < 0.0, "el completo baja con la misma");
    }
}
