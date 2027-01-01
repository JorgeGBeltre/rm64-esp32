//! Objetos cuyo bucle necesita a la vez a Mario, el mando y la malla del nivel: Hoot, el búho de
//! Whomp's Fortress (`hoot.inc.c`), y el muñeco de nieve de Cool, Cool Mountain
//! (`snowman.inc.c`).

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::{atan2s, coss, sins, Angle, Vec3f};

use super::ejecutores::EstadoScript;
use super::pasos::object_step;
use super::{
    approach_yaw, modelos, BehaviorType, GameObject, ObjectPool, ObjectState, MAX_OBJECTS,
};
use crate::collision::SpatialCollisionGrid;
use crate::mario::actions::ACT_FREEFALL;
use crate::mario::full_actions::catalog::ACT_RIDING_HOOT;
use crate::mario::MarioState;
use crate::ControllerState;

/// Lo que un cuadro de estos objetos le pide al juego.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Peticion {
    /// Diálogo que hay que abrir. Congela el juego hasta que se cierra.
    pub dialogo: Option<u16>,
    /// Estrella que hay que poner: sitio y número (`0..=6`).
    pub estrella: Option<(Vec3f, u8)>,
}

/// `mario_ready_to_speak` (`mario_actions_cutscene.c:333-347`).
fn puede_hablar(mario: &MarioState) -> bool {
    const PRIMERA_PERSONA: u32 = 0x0C00_0227;
    const SOBRE_CAPARAZON_O_INVULNERABLE: u32 = 0x0003_0000;
    matches!(mario.action & 0x1C0, 0x000 | 0x040)
        && mario.action & SOBRE_CAPARAZON_O_INVULNERABLE == 0
        && mario.action != PRIMERA_PERSONA
}

fn distancia2(a: Vec3f, b: Vec3f) -> f32 {
    let d = a - b;
    d.x * d.x + d.y * d.y + d.z * d.z
}

fn estado(obj: &GameObject) -> (EstadoScript, bool) {
    match obj.state {
        ObjectState::Script(sc) => (sc, false),
        _ => (EstadoScript::default(), true),
    }
}

/// `cur_obj_push_mario_away_from_cylinder`.
fn aparta_a_mario(obj: &GameObject, mario: &mut MarioState, radio: f32, alto: f32) {
    if (mario.pos.y - obj.pos.y).abs() >= alto {
        return;
    }
    let (dx, dz) = (mario.pos.x - obj.pos.x, mario.pos.z - obj.pos.z);
    let dist = libm::sqrtf(dx * dx + dz * dz);
    if dist < radio {
        mario.pos.x += (radio - dist) / radio * dx;
        mario.pos.z += (radio - dist) / radio * dz;
    }
}

/// `trigger_obj_dialog_when_facing`: a esa distancia y mirándose los dos.
fn se_miran(obj: &GameObject, mario: &MarioState, dist: f32) -> bool {
    let a_mario = atan2s(mario.pos.z - obj.pos.z, mario.pos.x - obj.pos.x);
    let cerca = |a: i16, b: i16| i32::from(a.wrapping_sub(b)).abs() < 0x1000;
    distancia2(obj.pos, mario.pos) < dist * dist
        && cerca(
            obj.face_angle.y,
            mario.face_angle.0 .0.wrapping_add(-0x8000),
        )
        && cerca(obj.move_yaw, a_mario)
        && puede_hablar(mario)
}

impl ObjectPool {
    /// Un cuadro de Hoot y del muñeco de nieve. Va después del paso de Mario.
    ///
    /// `estrella_ya_cogida` recibe el número de estrella y dice si la partida la tiene y el acto
    /// no es el suyo (`bhv_snowmans_head_init`).
    pub fn paso_con_mario(
        &mut self,
        mario: &mut MarioState,
        input: &ControllerState,
        grid: &SpatialCollisionGrid,
        estrella_ya_cogida: impl Fn(u8) -> bool,
    ) -> Peticion {
        let mut pide = Peticion::default();
        let mut entero = None;
        for idx in 0..MAX_OBJECTS {
            if !self.objects[idx].active {
                continue;
            }
            match self.objects[idx].nombre_comportamiento() {
                Some("bhvHoot") => {
                    let d = paso_hoot(&mut self.objects[idx], mario, input, grid);
                    pide.dialogo = pide.dialogo.or(d);
                }
                Some("bhvSnowmansBottom") => {
                    let (d, llega) = paso_cuerpo(&mut self.objects[idx], mario, grid);
                    pide.dialogo = pide.dialogo.or(d);
                    if llega {
                        if let Some(cabeza) = self.objects.iter_mut().find(|o| {
                            o.active && o.nombre_comportamiento() == Some("bhvSnowmansHead")
                        }) {
                            let (mut sc, _) = estado(cabeza);
                            sc.action = 2;
                            cabeza.vel.y = 100.0;
                            cabeza.state = ObjectState::Script(sc);
                        }
                    }
                }
                Some("bhvSnowmansHead") => {
                    let hecho = matches!(self.objects[idx].state, ObjectState::None)
                        && estrella_ya_cogida(self.objects[idx].bparam1());
                    if hecho {
                        entero = Some(idx);
                    }
                    let p = paso_cabeza(&mut self.objects[idx], mario, grid, hecho);
                    pide.dialogo = pide.dialogo.or(p.dialogo);
                    pide.estrella = pide.estrella.or(p.estrella);
                }
                _ => {}
            }
        }
        if entero.is_some() {
            // Con la estrella cogida el muñeco ya está montado (`bhvBigSnowmanWhole`).
            if let Ok(bhv) = rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&"bhvBigSnowmanWhole", |(n, _)| n)
            {
                let _ = self.spawn_del_nivel_con_param(
                    CUELLO,
                    BehaviorType::Static,
                    MODELO_CUERPO,
                    0,
                    bhv as u16,
                    0,
                );
            }
        }
        pide
    }
}

// ---------------------------------------------------------------------------------------- Hoot

/// `MODEL_HOOT`.
const MODELO_HOOT: u8 = 0x56;
/// Cuadros que tarda en poder volver a cogerse de él (`oHootMarioReleaseTime > 30`).
const PAUSA_TRAS_SOLTAR: i16 = 31;

/// `action`: 0 dormido, 1 quiere hablar, 2 suelto, 3 sube, 4 vuela con Mario, 5 cansado.
/// `move_pitch`: cabeceo. `anim_state`: cuadro de su animación. `sub_timer`: pausa tras soltar.
fn paso_hoot(
    obj: &mut GameObject,
    mario: &mut MarioState,
    input: &ControllerState,
    grid: &SpatialCollisionGrid,
) -> Option<u16> {
    let (mut sc, nuevo) = estado(obj);
    let mut dialogo = None;
    if nuevo {
        obj.home = obj.pos + Vec3f::new(800.0, -150.0, 300.0);
        obj.model = modelos::NONE;
    }
    // Mario se ha soltado.
    if sc.action >= 3 && mario.action != ACT_RIDING_HOOT {
        sc.action = 2;
        sc.sub_timer = PAUSA_TRAS_SOLTAR;
    }
    match sc.action {
        0 => {
            if distancia2(obj.pos, mario.pos) < 50.0 * 50.0 {
                obj.model = MODELO_HOOT;
                sc.action = 1;
            }
        }
        1 | 2 => {
            hoot_suelto(obj, &mut sc, grid);
            if sc.action == 1 {
                if puede_hablar(mario) {
                    dialogo = Some(44);
                    sc.action = 2;
                }
            } else if sc.sub_timer > 0 {
                sc.sub_timer -= 1;
            } else {
                // `interact_hoot`: solo se agarra a él saltando o cayendo.
                let d = mario.pos - obj.pos;
                let toca = d.x * d.x + d.z * d.z < 112.0 * 112.0 && d.y < 75.0 && d.y > -160.0;
                if toca && matches!(mario.action & 0x1FF, 0x080..=0x097) {
                    mario.set_action(ACT_RIDING_HOOT);
                    sc.action = 3;
                    sc.timer = 0;
                    sc.anim_state = 0;
                }
            }
        }
        _ => {
            let suelta = hoot_con_mario(obj, &mut sc, input, grid, &mut dialogo);
            mario.pos = obj.pos - Vec3f::new(0.0, 92.5, 0.0);
            mario.vel = Vec3f::ZERO;
            mario.face_angle.0 = Angle(0x4000_i16.wrapping_sub(obj.move_yaw));
            if suelta {
                mario.set_action(ACT_FREEFALL);
                sc.action = 2;
                sc.sub_timer = PAUSA_TRAS_SOLTAR;
            }
        }
    }
    obj.face_angle.y = obj.move_yaw;
    obj.state = ObjectState::Script(sc);
    dialogo
}

/// `hoot_turn_to_home`, `hoot_floor_bounce` y `hoot_free_step(0, 10)`.
fn hoot_suelto(obj: &mut GameObject, sc: &mut EstadoScript, grid: &SpatialCollisionGrid) {
    let d = obj.home - obj.pos;
    obj.move_yaw = approach_yaw(obj.move_yaw, atan2s(d.z, d.x), 0x140);
    let arriba = atan2s(libm::sqrtf(d.x * d.x + d.z * d.z), -d.y);
    let mut cabeceo = i32::from(approach_yaw(sc.move_pitch, arriba, 0x140));

    let suelo_a = |lejos: f32| {
        let p = Vec3f::new(
            obj.pos.x + lejos * sins(obj.move_yaw),
            10_000.0,
            obj.pos.z + lejos * coss(obj.move_yaw),
        );
        grid.find_floor(p).map_or(-11_000.0, |f| f.height)
    };
    if suelo_a(375.0) + 75.0 > obj.pos.y {
        cabeceo -= 3_640;
    }
    if suelo_a(200.0) + 125.0 > obj.pos.y {
        cabeceo -= 7_281;
    }
    obj.pos.y = obj.pos.y.max(suelo_a(0.0) + 125.0);
    sc.move_pitch = cabeceo.max(-21_845) as i16;

    let antes = obj.pos;
    sc.anim_state = (sc.anim_state + 1) % 20;
    hoot_avanza(obj, sc.move_pitch, 10.0, sc.anim_state.wrapping_mul(3_277));
    if grid.find_floor(obj.pos).is_none() {
        obj.pos.x = antes.x;
        obj.pos.z = antes.z;
    }
}

/// `hoot_carry_step`: avanza con ese cabeceo, más el vaivén del aleteo.
fn hoot_avanza(obj: &mut GameObject, cabeceo: i16, velocidad: f32, aleteo: u16) {
    let plano = coss(cabeceo) * velocidad;
    obj.vel = Vec3f::new(
        sins(obj.move_yaw) * plano,
        sins(cabeceo) * velocidad,
        coss(obj.move_yaw) * plano,
    );
    obj.pos.x += obj.vel.x;
    obj.pos.y -= obj.vel.y + coss(aleteo as i16) * 12.5;
    obj.pos.z += obj.vel.z;
}

/// `hoot_action_loop`. Devuelve si suelta a Mario: choca o lleva dos segundos cansado.
fn hoot_con_mario(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    input: &ControllerState,
    grid: &SpatialCollisionGrid,
    dialogo: &mut Option<u16>,
) -> bool {
    let antes = obj.pos;
    let mut suelta = false;
    let accion = sc.action;
    sc.anim_state = (sc.anim_state + 1) % 10;
    if accion == 3 {
        // Sube girando hacia el centro del nivel.
        obj.move_yaw = approach_yaw(obj.move_yaw, atan2s(-obj.pos.z, -obj.pos.x), 0x500);
        sc.move_pitch = 0xCE38_u16 as i16;
        if sc.timer >= 29 {
            sc.anim_state = 1;
        }
        if obj.pos.y > 6_500.0 {
            sc.action = 4;
        }
    } else {
        let palanca = i16::from(input.stick_x);
        if !(-9..10).contains(&palanca) {
            obj.move_yaw = obj.move_yaw.wrapping_sub(5 * palanca);
        }
        if accion == 4 {
            sc.move_pitch = 0x71C;
            if obj.pos.y < 2_700.0 {
                *dialogo = Some(45);
                sc.action = 5;
            }
        } else {
            sc.move_pitch = 0;
            suelta = sc.timer > 60;
        }
    }
    let velocidad = if accion == 3 { 60.0 } else { 20.0 };
    hoot_avanza(
        obj,
        sc.move_pitch,
        velocidad,
        sc.anim_state.wrapping_mul(6_554),
    );
    sc.timer = if sc.action == accion { sc.timer + 1 } else { 0 };

    // `hoot_surface_collision`.
    let paredes = grid.find_wall_collisions(obj.pos, 10.0, 50.0);
    if paredes.num_collisions > 0 {
        obj.pos = paredes.pos;
        suelta = true;
    }
    match grid.find_floor(obj.pos) {
        None => {
            obj.pos.x = antes.x;
            obj.pos.z = antes.z;
        }
        Some(f) => {
            if obj.pos.x.abs() > 8_000.0 {
                obj.pos.x = antes.x;
            }
            if obj.pos.z.abs() > 8_000.0 {
                obj.pos.z = antes.z;
            }
            obj.pos.y = obj.pos.y.max(f.height + 125.0);
        }
    }
    suelta
}

// ------------------------------------------------------------------------------ Muñeco de nieve

/// `MODEL_CCM_SNOWMAN_BASE`.
const MODELO_CUERPO: u8 = 0xD2;
/// Donde espera la cabeza y acaba el cuerpo.
const CUELLO: Vec3f = Vec3f::new(-4_230.0, -1_344.0, 1_813.0);
/// `bhvSnowmansBodyCheckpoint`: Mario tiene que pasar por aquí para que el cuerpo le siga.
const CONTROL: Vec3f = Vec3f::new(-402.0, 461.0, -2_898.0);

/// `ccm_seg7_trajectory_snowman`.
const CAMINO: [(i16, i16, i16); 30] = [
    (2501, 2662, -975),
    (2533, 2560, -800),
    (2566, 2300, -500),
    (2600, 1884, 733),
    (2466, 1647, 1835),
    (2000, 1483, 2233),
    (766, 1321, 2400),
    (-872, 1190, 2033),
    (-3072, 1097, 1300),
    (-3805, 882, -366),
    (-3758, 819, -1513),
    (-3145, 786, -2426),
    (-1658, 546, -2853),
    (-138, 300, -3000),
    (1966, -192, -2800),
    (3066, -456, -2800),
    (3933, -461, -2999),
    (4266, -188, -3433),
    (3901, -402, -3800),
    (3133, -579, -3866),
    (2033, -855, -3800),
    (766, -1073, -3633),
    (-1100, -1142, -3744),
    (-2318, -1188, -3658),
    (-3318, -1228, -3375),
    (-4010, -1267, -2802),
    (-4470, -1368, -2151),
    (-4679, -1358, -1321),
    (-4770, -1333, -648),
    (-4847, -1351, 40),
];

fn punto(i: usize) -> Vec3f {
    let (x, y, z) = CAMINO[i];
    Vec3f::new(f32::from(x), f32::from(y), f32::from(z))
}

/// `cur_obj_follow_path`: rumbo al siguiente punto y si acaba de llegar al último.
fn sigue_camino(pos: Vec3f, anterior: &mut i16) -> (i16, bool) {
    let prev = usize::from(anterior.unsigned_abs()).min(CAMINO.len() - 1);
    let siguiente = if prev + 1 < CAMINO.len() { prev + 1 } else { 0 };
    let tramo = punto(siguiente) - punto(prev);
    let falta = punto(siguiente) - pos;
    let rumbo = atan2s(falta.z, falta.x);
    if tramo.x * falta.x + tramo.y * falta.y + tramo.z * falta.z <= 0.0 {
        *anterior = siguiente as i16;
        return (rumbo, siguiente + 1 == CAMINO.len());
    }
    (rumbo, false)
}

/// `action`: 0 espera, 1 sigue el camino, 2 va recto, 3 salta al cuello, 4 montado, 5 perdido.
/// `move_pitch`: último punto. `sub_timer`: rumbo que busca. `anim_state`: Mario pasó el control.
fn paso_cuerpo(
    obj: &mut GameObject,
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> (Option<u16>, bool) {
    const CAJA: (f32, f32) = (210.0, 350.0);
    let (mut sc, nuevo) = estado(obj);
    let (mut dialogo, mut llega) = (None, false);
    if nuevo {
        obj.home = obj.pos;
        obj.scale = [0.4; 3];
    }
    if distancia2(CONTROL, mario.pos) < 800.0 * 800.0 {
        sc.anim_state = 1;
    }
    let accion = sc.action;
    match accion {
        0 => {
            if distancia2(obj.pos, mario.pos) < 400.0 * 400.0 && puede_hablar(mario) {
                dialogo = Some(110);
                obj.forward_vel = 10.0;
                sc.action = 1;
            }
        }
        1 | 2 => {
            let _ = object_step(obj, grid, CAJA, 10.0, 0.999);
            if accion == 1 {
                let (rumbo, fin) = sigue_camino(obj.pos, &mut sc.move_pitch);
                sc.sub_timer = rumbo;
                obj.move_yaw = approach_yaw(obj.move_yaw, rumbo, 0x400);
                obj.forward_vel = obj.forward_vel.min(70.0);
                if fin {
                    let a_mario = atan2s(mario.pos.z - obj.pos.z, mario.pos.x - obj.pos.x);
                    let de_frente = i32::from(a_mario.wrapping_sub(obj.move_yaw)).abs() < 0x2000;
                    sc.sub_timer = if de_frente && sc.anim_state == 1 {
                        a_mario
                    } else {
                        obj.move_yaw
                    };
                    sc.action = 2;
                }
            } else {
                obj.forward_vel = obj.forward_vel.min(70.0);
                obj.move_yaw = approach_yaw(obj.move_yaw, sc.sub_timer, 0x400);
                if distancia2(obj.pos, CUELLO) < 300.0 * 300.0 {
                    obj.move_yaw = atan2s(CUELLO.z - obj.pos.z, CUELLO.x - obj.pos.x);
                    obj.vel.y = 80.0;
                    obj.forward_vel = 15.0;
                    sc.action = 3;
                    llega = true;
                } else if sc.timer == 200 {
                    obj.model = modelos::NONE;
                    sc.action = 5;
                }
            }
            // `adjust_rolling_face_pitch`.
            let gira = obj.forward_vel * (100.0 / obj.scale[0]);
            obj.face_angle.x = obj.face_angle.x.wrapping_add(gira as i16);
            obj.scale = [(obj.scale[0] + obj.forward_vel * 0.0001).min(1.0); 3];
        }
        3 => {
            let c = object_step(obj, grid, CAJA, 10.0, 0.999);
            if c.suelo {
                if c.sin_vy {
                    sc.action = 4;
                }
                obj.pos.x = CUELLO.x;
                obj.pos.z = CUELLO.z;
                obj.forward_vel = 0.0;
            }
        }
        4 => aparta_a_mario(obj, mario, 210.0, 550.0),
        // `create_respawner(…, 3000)`: vuelve arriba cuando Mario se aleja de su sitio.
        _ => {
            if distancia2(obj.home, mario.pos) > 3_000.0 * 3_000.0 {
                obj.pos = obj.home;
                obj.vel = Vec3f::ZERO;
                obj.forward_vel = 0.0;
                obj.model = MODELO_CUERPO;
                obj.state = ObjectState::None;
                return (None, false);
            }
        }
    }
    sc.timer = if sc.action == accion {
        sc.timer.saturating_add(1)
    } else {
        0
    };
    obj.face_angle.y = obj.move_yaw;
    obj.state = ObjectState::Script(sc);
    (dialogo, llega)
}

/// `action`: 0 pide un cuerpo, 1 nada, 2 sube, 3 cae al cuello, 4 da las gracias.
fn paso_cabeza(
    obj: &mut GameObject,
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
    hecho: bool,
) -> Peticion {
    const CAJA: (f32, f32) = (0.0, 0.0);
    /// Altura de la cabeza sobre el cuerpo.
    const ALTURA: f32 = -994.0;
    let (mut sc, nuevo) = estado(obj);
    let mut pide = Peticion::default();
    if nuevo {
        obj.move_yaw = obj.face_angle.y;
        obj.scale = [0.7; 3];
        if hecho {
            obj.pos = Vec3f::new(CUELLO.x, ALTURA, CUELLO.z);
            sc.action = 1;
        }
    }
    match sc.action {
        0 if se_miran(obj, mario, 400.0) => {
            pide.dialogo = Some(109);
            sc.action = 1;
        }
        2 if object_step(obj, grid, CAJA, 5.0, 0.999).sin_vy => sc.action = 3,
        3 => {
            let _ = object_step(obj, grid, CAJA, 5.0, 0.999);
            if obj.pos.y < ALTURA {
                obj.pos.y = ALTURA;
                sc.action = 4;
            }
        }
        4 if se_miran(obj, mario, 700.0) => {
            pide.dialogo = Some(111);
            pide.estrella = Some((Vec3f::new(-4_700.0, -1_024.0, 1_890.0), obj.bparam1()));
            sc.action = 1;
        }
        _ => {}
    }
    aparta_a_mario(obj, mario, 180.0, 150.0);
    obj.state = ObjectState::Script(sc);
    pide
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttons;
    use crate::mario::actions::{ACT_IDLE, ACT_JUMP};

    #[test]
    fn la_cabeza_del_muneco_mira_el_rumbo_yaw_de_mario_y_da_la_estrella_5() {
        let Ok(bhv_idx) =
            rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvSnowmansHead", |(n, _)| *n)
        else {
            return;
        };
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn_del_nivel(
                Vec3f::new(-4_230.0, -1_169.0, 1_813.0),
                BehaviorType::Static,
                0xD3,
                -0x4000,
                bhv_idx as u16,
            )
            .expect("spawn bhvSnowmansHead");
        pool.get_mut(id).unwrap().bhv_params = 0x0400_0000;

        let grid = SpatialCollisionGrid::new(&[]);
        let input = ControllerState::default();
        let mut mario = MarioState::new(Vec3f::new(-4_480.0, -1_169.0, 1_813.0));
        mario.set_action(ACT_IDLE);
        // En `CCM` la cabeza mira hacia `-X` (`yaw = -0x4000`), así que Mario a `-250` en `X`
        // mirándola de frente tiene `yaw = +0x4000` (`face_angle.0`) y `pitch = 0` (`face_angle.1`).
        mario.face_angle = (Angle(-0x4000), Angle(0), Angle(0));

        // De espaldas no debe abrir el diálogo.
        let p0 = pool.paso_con_mario(&mut mario, &input, &grid, |_| false);
        assert_eq!(p0, Peticion::default());

        // De frente (`face_angle.0 = +0x4000`) abre `DIALOG_109` y pasa a esperar al cuerpo.
        mario.face_angle.0 = Angle(0x4000);
        let p1 = pool.paso_con_mario(&mut mario, &input, &grid, |_| false);
        assert_eq!(p1.dialogo, Some(109));
        assert_eq!(p1.estrella, None);

        // Con el muñeco recién ensamblado (`action = 4`), mirar a la cabeza abre `DIALOG_111`
        // y entrega la Estrella #5 (`slot = 4`) en `(-4700, -1024, 1890)`.
        pool.get_mut(id).unwrap().state = ObjectState::Script(EstadoScript {
            action: 4,
            ..EstadoScript::default()
        });
        mario.pos = Vec3f::new(-4_550.0, -1_169.0, 1_813.0);
        let p2 = pool.paso_con_mario(&mut mario, &input, &grid, |_| false);
        assert_eq!(p2.dialogo, Some(111));
        assert_eq!(
            p2.estrella,
            Some((Vec3f::new(-4_700.0, -1_024.0, 1_890.0), 4))
        );
    }

    #[test]
    fn hoot_despierta_orienta_el_yaw_de_mario_y_respeta_la_pausa_tras_soltar() {
        let Ok(bhv_idx) =
            rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvHoot", |(n, _)| *n)
        else {
            return;
        };
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn_del_nivel(
                Vec3f::new(1_000.0, 2_500.0, 500.0),
                BehaviorType::Static,
                MODELO_HOOT,
                0x1000,
                bhv_idx as u16,
            )
            .expect("spawn bhvHoot");
        let grid = SpatialCollisionGrid::new(&[]);
        let mut mem = ControllerState::memoria();
        let mut mario = MarioState::new(Vec3f::new(1_200.0, 2_500.0, 500.0));
        mario.set_action(ACT_IDLE);

        // Primer cuadro lejos: Hoot queda dormido e invisible (`modelos::NONE`).
        let p0 = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, 0), &grid, |_| false);
        assert_eq!(p0.dialogo, None);
        assert_eq!(pool.get(id).unwrap().model, modelos::NONE);

        // Mario se acerca al árbol (`< 50 u`): despierta y en el siguiente cuadro habla (`DIALOG_044`).
        mario.pos = Vec3f::new(1_020.0, 2_500.0, 500.0);
        let _ = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, 0), &grid, |_| false);
        assert_eq!(pool.get(id).unwrap().model, MODELO_HOOT);
        let p1 = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, 0), &grid, |_| false);
        assert_eq!(p1.dialogo, Some(44));

        // Saltando junto a Hoot se agarra (`ACT_RIDING_HOOT`) y en el paso de vuelo actualiza
        // `mario.face_angle.0` (`yaw = 0x4000 - move_yaw`) sin corromper `face_angle.1` (`pitch`).
        let hpos = pool.get(id).unwrap().pos;
        mario.pos = hpos - Vec3f::new(0.0, 40.0, 0.0);
        mario.face_angle = (Angle(0), Angle(123), Angle(0));
        mario.set_action(ACT_JUMP);
        let _ = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, buttons::A), &grid, |_| {
            false
        });
        assert_eq!(mario.action, ACT_RIDING_HOOT);
        let _ = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, buttons::A), &grid, |_| {
            false
        });
        let hoot_yaw = pool.get(id).unwrap().move_yaw;
        assert_eq!(mario.face_angle.0, Angle(0x4000_i16.wrapping_sub(hoot_yaw)));
        assert_eq!(mario.face_angle.1, Angle(123));

        // Si Mario deja `ACT_RIDING_HOOT` al soltar `A`, Hoot entra en `action = 2` y descuenta
        // el primer cuadro de los 31 de pausa (`PAUSA_TRAS_SOLTAR - 1 == 30` restantes).
        mario.set_action(ACT_FREEFALL);
        let _ = pool.paso_con_mario(&mut mario, &mem.siguiente(0, 0, 0), &grid, |_| false);
        match pool.get(id).unwrap().state {
            ObjectState::Script(sc) => {
                assert_eq!(sc.action, 2);
                assert_eq!(sc.sub_timer, PAUSA_TRAS_SOLTAR - 1);
            }
            other => panic!("estado inesperado en Hoot: {other:?}"),
        }
    }
}
