//! Paso de aire de Mario.
//!
//! Reimplementación del comportamiento numérico de `perform_air_step` y
//! `perform_air_quarter_step`. Ver ADR-002.
//!
//! # Cuatro asimetrías respecto al paso de tierra
//!
//! No son intercambiables, y confundirlas produce física que "casi" funciona:
//!
//! 1. **El orden de sondeo de paredes está invertido.** En el aire se sondea primero el
//!    alto y luego el bajo; en tierra al revés.
//! 2. **El avance no se escala por la normal del suelo**, y la Y también avanza. En tierra
//!    el avance horizontal se reduce en pendientes y la Y no se toca.
//! 3. **Un resultado distinto de `None` se recuerda** aunque los cuartos siguientes den
//!    `None`. En tierra solo sobrevive el último, y un golpe temprano se pierde.
//! 4. **La ventana angular es la contraria.** En tierra un ángulo intermedio significa
//!    "roce, sin golpe"; en el aire solo hay golpe si la pared se embiste casi de frente.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::step::{
    air_step_flags, AirStep, StepState, CEIL_PROBE_ABOVE_FLOOR, CELL_HEIGHT_LIMIT,
    FLOOR_LOWER_LIMIT, MARIO_CLEARANCE, QUARTER_STEPS,
};
use crate::collision::{SpatialCollisionGrid, SurfaceRef, SurfaceType};
use rm64_math::{atan2s, Vec3f};

/// Sondeo de pared alto en el aire. Mucho más arriba que en tierra: 150 contra 60.
const AIR_UPPER_WALL_OFFSET: f32 = 150.0;

/// Sondeo de pared bajo en el aire.
const AIR_LOWER_WALL_OFFSET: f32 = 30.0;

/// Radio de ambos sondeos de pared en el aire.
///
/// A diferencia de en tierra, los dos comparten radio.
const AIR_WALL_RADIUS: f32 = 50.0;

/// Umbral de "pared casi frontal" para reportar golpe.
///
/// `0x6000` ≈ 135°. Solo hay golpe si la normal de la pared se aparta más de eso del rumbo
/// de Mario, es decir si la embiste de frente. Es la lógica **contraria** a la de tierra,
/// donde un ángulo intermedio significaba roce sin golpe.
const AIR_WALL_HEAD_ON: i32 = 0x6000;

/// Distancia por detrás de la pared donde se busca el suelo del saliente.
const LEDGE_PROBE_BEHIND_WALL: f32 = 60.0;

/// Altura mínima del saliente sobre Mario para poder agarrarse.
const LEDGE_MIN_HEIGHT: f32 = 100.0;

/// La última pared registrada de una consulta, o `None` si no hubo colisión.
///
/// La referencia devuelve la **última** de las registradas, no la primera.
fn last_wall(c: &crate::collision::WallCollisions) -> Option<SurfaceRef> {
    if c.num_collisions == 0 {
        None
    } else {
        c.walls[c.num_walls.saturating_sub(1)]
    }
}

/// Si Mario puede agarrarse a un saliente, y en tal caso lo coloca encima.
///
/// Equivalente a `check_ledge_grab`. Tres condiciones, todas necesarias:
///
/// 1. **No va subiendo.** Con velocidad vertical positiva no hay agarre.
/// 2. **La pared lo empujó en contra de su movimiento.** Se comprueba con el producto
///    escalar entre el desplazamiento causado por la pared y la velocidad: si es positivo,
///    la pared lo empujó *a favor* y no está embistiendo un saliente.
/// 3. **Hay suelo bastante más arriba** al otro lado de la pared: más de 100 unidades por
///    encima.
///
/// La sonda de suelo parte de `next_pos.y + 160`, y eso permite agarrarse a salientes más
/// altos de lo que cabría esperar. La referencia lo anota como agarre glitcheado; se
/// conserva, porque es comportamiento observable del original.
fn check_ledge_grab(
    st: &mut StepState,
    grid: &SpatialCollisionGrid,
    wall: SurfaceRef,
    intended_pos: Vec3f,
    next_pos: Vec3f,
) -> bool {
    if st.vel.y > 0.0f32 {
        return false;
    }

    let displacement_x = next_pos.x - intended_pos.x;
    let displacement_z = next_pos.z - intended_pos.z;

    if displacement_x * st.vel.x + displacement_z * st.vel.z > 0.0f32 {
        return false;
    }

    let Some(wall_surf) = grid.surface(wall) else {
        return false;
    };
    let normal = wall_surf.normal;
    let probe = Vec3f::new(
        next_pos.x - normal.x * LEDGE_PROBE_BEHIND_WALL,
        next_pos.y + MARIO_CLEARANCE,
        next_pos.z - normal.z * LEDGE_PROBE_BEHIND_WALL,
    );

    let Some(ledge) = grid.find_floor(probe) else {
        return false;
    };

    if ledge.height - next_pos.y <= LEDGE_MIN_HEIGHT {
        return false;
    }

    st.pos = Vec3f::new(probe.x, ledge.height, probe.z);
    st.floor = Some(ledge.surface);
    st.floor_height = ledge.height;
    st.floor_normal_y = ledge.normal.y;
    st.face_yaw = atan2s(normal.z, normal.x).wrapping_add(-0x8000_i32 as i16);
    true
}

/// Ejecuta un cuarto de paso de aire.
fn perform_air_quarter_step(
    st: &mut StepState,
    grid: &SpatialCollisionGrid,
    intended_pos: Vec3f,
    step_arg: u32,
) -> AirStep {
    let mut next_pos = intended_pos;

    // Alto primero, luego bajo: al revés que en tierra. Los empujes son acumulativos.
    let upper = grid.find_wall_collisions(next_pos, AIR_UPPER_WALL_OFFSET, AIR_WALL_RADIUS);
    next_pos.x = upper.pos.x;
    next_pos.z = upper.pos.z;

    let lower = grid.find_wall_collisions(next_pos, AIR_LOWER_WALL_OFFSET, AIR_WALL_RADIUS);
    next_pos.x = lower.pos.x;
    next_pos.z = lower.pos.z;

    let upper_wall = last_wall(&upper);
    let lower_wall = last_wall(&lower);

    let (floor_height, floor_ref, floor_normal_y) = match grid.find_floor(next_pos) {
        Some(h) => (h.height, Some(h.surface), h.normal.y),
        None => (FLOOR_LOWER_LIMIT, None, 0.0f32),
    };

    // Techo anclado al SUELO, igual que en tierra.
    let ceil_probe = Vec3f::new(
        next_pos.x,
        floor_height + CEIL_PROBE_ABOVE_FLOOR,
        next_pos.z,
    );
    let (ceil_height, ceil_ref) = match grid.find_ceil(ceil_probe) {
        Some(h) => (h.height, Some(h.surface)),
        None => (CELL_HEIGHT_LIMIT, None),
    };

    st.wall = None;

    // Fuera del mundo: o aterriza en el suelo que ya tenía, o queda frenado contra "pared".
    if floor_ref.is_none() {
        if next_pos.y <= st.floor_height {
            st.pos.y = st.floor_height;
            return AirStep::Landed;
        }
        st.pos.y = next_pos.y;
        return AirStep::HitWall;
    }

    // Aterrizaje.
    if next_pos.y <= floor_height {
        // El XZ solo se acepta si Mario cabe de pie ahí. Si no, aterriza donde estaba: es lo
        // que impide colarse bajo un techo bajo al caer.
        if ceil_height - floor_height > MARIO_CLEARANCE {
            st.pos.x = next_pos.x;
            st.pos.z = next_pos.z;
            st.floor = floor_ref;
            st.floor_height = floor_height;
            st.floor_normal_y = floor_normal_y;
        }
        st.pos.y = floor_height;
        return AirStep::Landed;
    }

    // Golpe de techo.
    if next_pos.y + MARIO_CLEARANCE > ceil_height {
        if st.vel.y >= 0.0f32 {
            // Subiendo contra el techo: la velocidad vertical se anula en seco.
            st.vel.y = 0.0f32;
            st.ceil = ceil_ref;
            st.ceil_height = ceil_height;

            let es_colgable = st.ceil_hangable
                || ceil_ref
                    .and_then(|r| grid.surface(r))
                    .is_some_and(|s| s.surface_type == crate::collision::SurfaceType::HANGABLE);
            if step_arg & air_step_flags::CHECK_HANG != 0 && es_colgable {
                return AirStep::GrabbedCeiling;
            }
            return AirStep::None;
        }

        // Cayendo sin hueco: si además baja del suelo previo, aterriza.
        if next_pos.y <= st.floor_height {
            st.pos.y = st.floor_height;
            return AirStep::Landed;
        }
        st.pos.y = next_pos.y;
        return AirStep::HitWall;
    }

    // Agarre de saliente: solo si el cuerpo BAJO toca pared y el ALTO no. Geométricamente
    // eso significa que el borde le queda a la altura del pecho.
    if step_arg & air_step_flags::CHECK_LEDGE_GRAB != 0 && upper_wall.is_none() {
        if let Some(lw) = lower_wall {
            if check_ledge_grab(st, grid, lw, intended_pos, next_pos) {
                return AirStep::GrabbedLedge;
            }
            st.pos = next_pos;
            st.floor = floor_ref;
            st.floor_height = floor_height;
            st.floor_normal_y = floor_normal_y;
            return AirStep::None;
        }
    }

    st.pos = next_pos;
    st.floor = floor_ref;
    st.floor_height = floor_height;
    st.floor_normal_y = floor_normal_y;
    st.ceil = ceil_ref;
    st.ceil_height = ceil_height;

    // El alto gana si hay ambos.
    if let Some(w) = upper_wall.or(lower_wall) {
        st.wall = Some(w);
        if let Some(surf) = grid.surface(w) {
            if surf.surface_type == SurfaceType::BURNING {
                return AirStep::HitLavaWall;
            }

            let wall_dyaw =
                i32::from(atan2s(surf.normal.z, surf.normal.x).wrapping_sub(st.face_yaw));

            // Solo cuenta como golpe si la embiste casi de frente.
            //
            // La referencia lo escribe como dos comparaciones sueltas contra ±0x6000. La forma
            // con rango es la misma condición — "fuera de la ventana" — y no cambia ningún
            // valor; se usa porque es la que clippy acepta.
            if !(-AIR_WALL_HEAD_ON..=AIR_WALL_HEAD_ON).contains(&wall_dyaw) {
                return AirStep::HitWall;
            }
        }
    }

    AirStep::None
}

/// Avanza a Mario por el aire durante un frame completo.
///
/// **No aplica gravedad.** En la referencia eso ocurre después del bucle y depende de la
/// acción, así que lo hace el llamante con
/// [`apply_gravity`](super::step::apply_gravity).
///
/// # El resultado se recuerda, al contrario que en tierra
///
/// Un resultado distinto de `None` queda guardado aunque los cuartos siguientes devuelvan
/// `None`. La referencia documenta la consecuencia con nombre propio: golpear algo en un
/// cuarto, recibir ceros en los siguientes y rozar una pared en el último devuelve el golpe
/// guardado con una pared de referencia mal angulada. Es la base de varios glitches
/// conocidos y se replica.
///
/// El bucle se corta al aterrizar, agarrarse a un saliente o al techo, o tocar lava — pero
/// **no** al golpear una pared, que sigue.
pub fn perform_air_step(st: &mut StepState, grid: &SpatialCollisionGrid, step_arg: u32) -> AirStep {
    let mut result = AirStep::None;

    st.wall = None;

    for _ in 0..QUARTER_STEPS {
        // Sin escalar por la normal del suelo, y la Y también avanza.
        let intended = Vec3f::new(
            st.pos.x + st.vel.x / 4.0f32,
            st.pos.y + st.vel.y / 4.0f32,
            st.pos.z + st.vel.z / 4.0f32,
        );

        let quarter = perform_air_quarter_step(st, grid, intended, step_arg);

        if quarter != AirStep::None {
            result = quarter;
        }

        if matches!(
            quarter,
            AirStep::Landed
                | AirStep::GrabbedLedge
                | AirStep::GrabbedCeiling
                | AirStep::HitLavaWall
        ) {
            break;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::Surface;

    fn suelo() -> Surface {
        Surface::new(
            [-2000, 0, -2000],
            [0, 0, 2000],
            [2000, 0, -2000],
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")
    }

    fn en_aire(pos: Vec3f, vel: Vec3f) -> StepState {
        StepState {
            pos,
            vel,
            floor_normal_y: 1.0f32,
            floor_height: 0.0f32,
            ceil_height: CELL_HEIGHT_LIMIT,
            ..Default::default()
        }
    }

    #[test]
    fn cayendo_sin_obstaculos_avanza_sin_reportar_nada() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 500.0f32, 0.0f32),
            Vec3f::new(0.0f32, -40.0f32, 0.0f32),
        );

        assert_eq!(perform_air_step(&mut st, &g, 0), AirStep::None);
        assert!(st.pos.y < 500.0f32, "Mario no cayó");
    }

    /// Al cruzar el suelo, aterriza y la Y se pega a la altura del suelo.
    #[test]
    fn al_cruzar_el_suelo_aterriza() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 20.0f32, 0.0f32),
            Vec3f::new(0.0f32, -200.0f32, 0.0f32),
        );

        assert_eq!(perform_air_step(&mut st, &g, 0), AirStep::Landed);
        assert_eq!(st.pos.y, 0.0f32);
    }

    /// A diferencia del paso de tierra, la Y avanza con la velocidad vertical.
    #[test]
    fn la_altura_avanza_con_la_velocidad_vertical() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 500.0f32, 0.0f32),
            Vec3f::new(0.0f32, 40.0f32, 0.0f32),
        );

        perform_air_step(&mut st, &g, 0);
        assert!(st.pos.y > 500.0f32, "subiendo, la Y debería crecer");
    }

    /// El paso de aire **no** aplica gravedad: eso es cosa del llamante.
    #[test]
    fn el_paso_de_aire_no_aplica_gravedad() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 500.0f32, 0.0f32),
            Vec3f::new(0.0f32, 40.0f32, 0.0f32),
        );

        perform_air_step(&mut st, &g, 0);
        assert_eq!(
            st.vel.y, 40.0f32,
            "la velocidad vertical no debe cambiar dentro del paso"
        );
    }

    /// Sin suelo bajo Mario y cayendo por debajo del suelo previo, aterriza en él.
    #[test]
    fn fuera_del_mundo_aterriza_en_el_suelo_previo() {
        let s: [Surface; 0] = [];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 10.0f32, 0.0f32),
            Vec3f::new(0.0f32, -200.0f32, 0.0f32),
        );
        st.floor_height = 0.0f32;

        assert_eq!(perform_air_step(&mut st, &g, 0), AirStep::Landed);
        assert_eq!(st.pos.y, 0.0f32);
    }

    /// Sin suelo y por encima del suelo previo, queda frenado contra "pared".
    #[test]
    fn fuera_del_mundo_y_arriba_reporta_pared() {
        let s: [Surface; 0] = [];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 5000.0f32, 0.0f32),
            Vec3f::new(0.0f32, -40.0f32, 0.0f32),
        );

        assert_eq!(perform_air_step(&mut st, &g, 0), AirStep::HitWall);
    }

    /// Sin el flag de agarre, nunca se agarra a un saliente aunque la geometría lo permita.
    #[test]
    fn sin_el_flag_no_hay_agarre_de_saliente() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 200.0f32, 0.0f32),
            Vec3f::new(0.0f32, -40.0f32, 0.0f32),
        );

        let r = perform_air_step(&mut st, &g, 0);
        assert_ne!(r, AirStep::GrabbedLedge);
    }

    /// Subiendo no hay agarre de saliente, aunque el flag esté puesto.
    #[test]
    fn subiendo_no_hay_agarre_de_saliente() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(
            Vec3f::new(0.0f32, 200.0f32, 0.0f32),
            Vec3f::new(0.0f32, 40.0f32, 0.0f32),
        );

        let r = perform_air_step(&mut st, &g, air_step_flags::CHECK_LEDGE_GRAB);
        assert_ne!(r, AirStep::GrabbedLedge);
    }

    /// Velocidad cero: no se mueve y no reporta nada.
    #[test]
    fn velocidad_cero_no_mueve() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_aire(Vec3f::new(0.0f32, 500.0f32, 0.0f32), Vec3f::ZERO);

        assert_eq!(perform_air_step(&mut st, &g, 0), AirStep::None);
        assert_eq!(st.pos.y, 500.0f32);
    }
}
