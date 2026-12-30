//! Ejecutores nativos para las funciones de bucle compiladas en `rm64_assets::behaviors::BEHAVIORS`.
//!
//! Reimplementación fiel a la referencia (`engine/behavior_script.c:927-966` y
//! `src/game/behaviors/*.inc.c`) para comportamientos autocontenidos que no dependen de parámetros
//! aún no extraídos en `Spawn`.
//!
//! # Contabilidad honesta de cobertura
//!
//! Un objeto del mundo tiene cubierta su lista `loop_fn` **solo si todas** las funciones que
//! declara su script tienen ejecutor real:
//! - `98` scripts de SM64 encadenan más de una función nativa por frame (por ejemplo,
//!   `bhv_elevator_loop` seguida de `load_object_collision_model`). Dar por cubierto el objeto
//!   porque la segunda ya corre escondería que el ascensor no se mueve.
//! - `load_object_collision_model` corre cada frame en [`super::ObjectPool::cargar_colisiones`],
//!   pero **únicamente** para los objetos cuya malla procede de `LOAD_COLLISION_DATA`
//!   (`malla_de_colision().is_some()`). Los 19 comportamientos que asignan `o->collisionData` en C
//!   desde una tabla siguen contando como pendientes hasta que su inicializador exista.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::{atan2s, coss, sins, Vec3f};

use crate::collision::SpatialCollisionGrid;

use super::{approach_yaw, collectible, GameObject, ObjectState};

/// Banderas `oFlags` de `include/object_constants.h:30-35` aplicadas al final de `cur_obj_update`.
const OBJ_FLAG_MOVE_XZ_USING_FVEL: u32 = 1 << 1;
const OBJ_FLAG_SET_FACE_YAW_TO_MOVE_YAW: u32 = 1 << 3;
const OBJ_FLAG_SET_FACE_ANGLE_TO_MOVE_ANGLE: u32 = 1 << 4;

/// Estado compacto por instancia para comportamientos dirigidos por `BEHAVIORS`.
///
/// Mide 10 bytes (`align = 2`), por lo que cabe dentro de los 12 bytes que ya ocupa
/// [`ObjectState`] sin añadir **ni un solo byte** a `GameObject` ni a la `.bss` del ESP32-S3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct EstadoScript {
    /// Acción actual (`oAction`).
    pub action: u8,
    /// Acción del frame anterior (`oPrevAction`), para reiniciar `timer` al cambiar.
    pub prev_action: u8,
    /// Frames transcurridos en la acción actual (`oTimer`).
    pub timer: u16,
    /// Temporizador o fase auxiliar (`oBitFSPlatformTimer` / `oButterflyYPhase`).
    pub sub_timer: i16,
    /// Ángulo vertical de movimiento (`oMoveAnglePitch`).
    pub move_pitch: i16,
    /// Contador de animación (`oAnimState`).
    pub anim_state: u16,
}

/// Indica si la función nativa `fn_name` está realmente cubierta para `obj`.
#[must_use]
pub fn tiene_ejecutor_para(obj: &GameObject, fn_name: &str) -> bool {
    match fn_name {
        // Cubierta en `Simulacion::paso` -> `ObjectPool::cargar_colisiones` solo si el script trajo
        // su malla estática (`LOAD_COLLISION_DATA`).
        "load_object_collision_model" => obj.malla_de_colision().is_some(),
        // Máquina de estados dedicada cuando el objeto se creó con su variante tipada.
        "bhv_goomba_update" => matches!(obj.state, ObjectState::Goomba { .. }),
        "bhv_bobomb_loop" => matches!(obj.state, ObjectState::Bobomb { .. }),
        "bhv_door_loop" | "bhv_star_door_loop" | "bhv_star_door_loop_2" => {
            matches!(obj.state, ObjectState::Door { .. })
        }
        // Ejecutores nativos de este módulo.
        "bhv_collect_star_loop"
        | "bhv_yellow_coin_loop"
        | "bhv_red_coin_loop"
        | "bhv_pole_base_loop"
        | "bhv_wf_rotating_wooden_platform_loop"
        | "bhv_merry_go_round_loop"
        | "bhv_bitfs_sinking_platform_loop"
        | "bhv_butterfly_loop" => true,
        _ => false,
    }
}

/// Ejecuta un frame de `cur_obj_update` (`engine/behavior_script.c:927-966`) sobre un objeto cuyo
/// comportamiento proviene de la tabla compilada `BEHAVIORS`.
pub fn ejecutar_bucle(obj: &mut GameObject, grid: &SpatialCollisionGrid, mario_pos: Vec3f) {
    let Some(b) = obj.comportamiento() else {
        return;
    };

    let mut sc = match obj.state {
        ObjectState::Script(s) => s,
        ObjectState::None => EstadoScript::default(),
        // Los objetos con máquina dedicada (Goomba, Bob-omb, Puerta) se despachan en su propia rama.
        _ => return,
    };

    // `behavior_script.c:928`: si la acción cambió antes del bucle, se reinicia el reloj.
    if sc.action != sc.prev_action {
        sc.timer = 0;
        sc.prev_action = sc.action;
    }

    let mut toco_script = false;
    for &fn_name in b.loop_fn {
        match fn_name {
            "load_object_collision_model" => {
                // Ya ejecutada al inicio del frame en `ObjectPool::cargar_colisiones`.
            }
            "bhv_collect_star_loop" => {
                // `spawn_star.inc.c:28-35`: giro constante de 0x800 unidades angulares por frame.
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x800);
                toco_script = true;
            }
            "bhv_yellow_coin_loop" | "bhv_red_coin_loop" => {
                // `coin.inc.c:43-46` / `red_coin.inc.c`: avanza `oAnimState`; recogerla es cosa de Mario.
                let mut anim = u32::from(sc.anim_state);
                collectible::coin_loop(&mut anim);
                sc.anim_state = anim as u16;
                toco_script = true;
            }
            "bhv_pole_base_loop" => {
                // `pole_base.inc.c:3-10`: árbol/poste estático con cilindro de apoyo.
                toco_script = true;
            }
            "bhv_wf_rotating_wooden_platform_loop" => {
                // `rotating_platform.inc.c:18-32`: 61 frames quieta y 127 girando a 0x100/frame.
                bhv_wf_rotating_wooden_platform_loop(obj, &mut sc);
                toco_script = true;
            }
            "bhv_merry_go_round_loop" => {
                // `bbh_merry_go_round.inc.c:92-96`: carrusel sólido de BBH a 0x80/frame.
                obj.angle_vel.y = 0x80;
                obj.move_yaw = obj.move_yaw.wrapping_add(0x80);
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x80);
                toco_script = true;
            }
            "bhv_bitfs_sinking_platform_loop" => {
                // `falling_rising_platform.inc.c:8-12`: oscilación vertical sinusoidal en BitFS.
                obj.pos.y -= sins(sc.sub_timer) * 0.58;
                sc.sub_timer = sc.sub_timer.wrapping_add(0x100);
                toco_script = true;
            }
            "bhv_butterfly_loop" => {
                // `butterfly.inc.c:12-114`: reposo -> seguir a Mario -> volver a `home`.
                bhv_butterfly_loop(obj, &mut sc, grid, mario_pos);
                toco_script = true;
            }
            _ => {}
        }
    }

    if toco_script || matches!(obj.state, ObjectState::Script(_)) {
        // `behavior_script.c:944-952`: avanzar `oTimer` y reiniciarlo si la acción acaba de cambiar.
        sc.timer = sc.timer.saturating_add(1);
        if sc.action != sc.prev_action {
            sc.timer = 0;
            sc.prev_action = sc.action;
        }
        obj.state = ObjectState::Script(sc);
    }

    // `behavior_script.c:957-966`: sincronización declarativa por `oFlags`.
    if b.flags & OBJ_FLAG_SET_FACE_ANGLE_TO_MOVE_ANGLE != 0 {
        obj.face_angle.x = sc.move_pitch;
        obj.face_angle.y = obj.move_yaw;
    } else if b.flags & OBJ_FLAG_SET_FACE_YAW_TO_MOVE_YAW != 0 {
        obj.face_angle.y = obj.move_yaw;
    }

    if b.flags & OBJ_FLAG_MOVE_XZ_USING_FVEL != 0 && obj.forward_vel != 0.0 {
        obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
        obj.pos.z += obj.forward_vel * coss(obj.move_yaw);
    }
}

/// Equivalente a `cur_obj_rotate_face_angle_using_vel` (`object_helpers.c:1970`).
#[inline]
fn rotar_cara_con_vel(obj: &mut GameObject) {
    obj.face_angle.x = obj.face_angle.x.wrapping_add(obj.angle_vel.x);
    obj.face_angle.y = obj.face_angle.y.wrapping_add(obj.angle_vel.y);
    obj.face_angle.z = obj.face_angle.z.wrapping_add(obj.angle_vel.z);
}

/// Plataforma giratoria de madera de Whomp's Fortress (`rotating_platform.inc.c:18-32`).
fn bhv_wf_rotating_wooden_platform_loop(obj: &mut GameObject, sc: &mut EstadoScript) {
    if sc.action == 0 {
        obj.angle_vel.y = 0;
        if sc.timer > 60 {
            sc.action = 1;
        }
    } else {
        obj.angle_vel.y = 0x100;
        if sc.timer > 126 {
            sc.action = 0;
        }
    }
    rotar_cara_con_vel(obj);
}

/// Mariposa ambiental (`butterfly.inc.c:12-114`).
fn bhv_butterfly_loop(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    grid: &SpatialCollisionGrid,
    mario_pos: Vec3f,
) {
    match sc.action {
        // BUTTERFLY_ACT_RESTING
        0 => {
            if (mario_pos - obj.pos).length_squared() < 1000.0 * 1000.0 {
                sc.action = 1;
            }
        }
        // BUTTERFLY_ACT_FOLLOW_MARIO
        1 => {
            let desfase_xz = (5 * i32::from(sc.sub_timer) / 4) as f32;
            let desfase_y = ((5 * i32::from(sc.sub_timer) + 0x100) / 4) as f32;
            let dx = (mario_pos.x + desfase_xz) - obj.pos.x;
            let dy = (mario_pos.y + desfase_y) - obj.pos.y;
            let dz = (mario_pos.z + desfase_xz) - obj.pos.z;

            let h_angle = atan2s(dz, dx);
            let v_angle = atan2s(libm::sqrtf(dx * dx + dz * dz), -dy);

            obj.move_yaw = approach_yaw(obj.move_yaw, h_angle, 0x300);
            sc.move_pitch = approach_yaw(sc.move_pitch, v_angle, 0x500);

            paso_mariposa(obj, sc, grid, 7.0, true);

            if (mario_pos - obj.home).length_squared() >= 1200.0 * 1200.0 {
                sc.action = 2;
            }
        }
        // BUTTERFLY_ACT_RETURN_HOME
        _ => {
            let d = obj.home - obj.pos;
            let h_angle = atan2s(d.z, d.x);
            let v_angle = atan2s(libm::sqrtf(d.x * d.x + d.z * d.z), -d.y);

            obj.move_yaw = approach_yaw(obj.move_yaw, h_angle, 0x800);
            sc.move_pitch = approach_yaw(sc.move_pitch, v_angle, 0x50);

            paso_mariposa(obj, sc, grid, 7.0, false);

            if d.length_squared() < 144.0 {
                sc.action = 0;
                obj.pos = obj.home;
            }
        }
    }
}

/// Equivalente a `butterfly_step` (`butterfly.inc.c:13-43`).
fn paso_mariposa(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    grid: &SpatialCollisionGrid,
    speed: f32,
    aleteo: bool,
) {
    obj.vel.x = sins(obj.move_yaw) * speed;
    obj.vel.y = sins(sc.move_pitch) * speed;
    obj.vel.z = coss(obj.move_yaw) * speed;

    obj.pos.x += obj.vel.x;
    obj.pos.z += obj.vel.z;

    if aleteo {
        let angulo_fase = ((f32::from(sc.sub_timer) * 655.36) as i32) as i16;
        obj.pos.y -= obj.vel.y + coss(angulo_fase) * 5.0;
    } else {
        obj.pos.y -= obj.vel.y;
    }

    if let Some(suelo) = grid.find_floor(obj.pos) {
        if obj.pos.y < suelo.height + 2.0 {
            obj.pos.y = suelo.height + 2.0;
        }
    }

    sc.sub_timer += 1;
    if sc.sub_timer > 100 {
        sc.sub_timer = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{Surface, SurfaceType};
    use crate::objects::{BehaviorType, ObjectPool};

    fn indice_bhv(nombre: &str) -> Option<u16> {
        rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&nombre, |(n, _)| n)
            .ok()
            .map(|i| i as u16)
    }

    #[test]
    fn estado_script_no_engorda_object_state() {
        assert_eq!(
            core::mem::size_of::<ObjectState>(),
            12,
            "ObjectState no debe crecer ni un byte en la SRAM del ESP32-S3"
        );
    }

    #[test]
    fn la_estrella_gira_0x800_por_frame_en_face_angle() {
        let Some(bhv) = indice_bhv("bhvStar") else {
            return;
        };
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn_del_nivel(Vec3f::ZERO, BehaviorType::Star, 0x7A, 0x1000, bhv)
            .expect("cabe");

        let pisos: [Surface; 0] = [];
        let grid = SpatialCollisionGrid::new(&pisos);
        let mut rng = crate::objects::random::Rng::new(0);

        pool.step(&grid, Vec3f::new(500.0, 0.0, 0.0), &mut rng);

        let star = pool.get(id).expect("existe");
        assert_eq!(star.face_angle.y, 0x1800);
        assert!(!star.tiene_bucle_sin_ejecutor());
    }

    #[test]
    fn la_plataforma_de_madera_de_wf_espera_y_luego_gira() {
        let Some(bhv) = indice_bhv("bhvWFRotatingWoodenPlatform") else {
            return;
        };
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn_del_nivel(Vec3f::ZERO, BehaviorType::MovingPlatform, 0, 0, bhv)
            .expect("cabe");

        let pisos: [Surface; 0] = [];
        let grid = SpatialCollisionGrid::new(&pisos);
        let mut rng = crate::objects::random::Rng::new(0);

        // Frames 0..=60 (`oTimer` 0..=60): sigue quieta; en el frame 61 (`oTimer == 61 > 60`)
        // cambia a acción 1 y reinicia `oTimer = 0`; en el frame 62 empieza a girar a 0x100/frame.
        for _ in 0..61 {
            pool.step(&grid, Vec3f::ZERO, &mut rng);
        }
        assert_eq!(pool.get(id).expect("existe").face_angle.y, 0);

        pool.step(&grid, Vec3f::ZERO, &mut rng);
        assert_eq!(pool.get(id).expect("existe").face_angle.y, 0);

        pool.step(&grid, Vec3f::ZERO, &mut rng);
        let plat = pool.get(id).expect("existe");
        assert_eq!(plat.angle_vel.y, 0x100);
        assert_eq!(plat.face_angle.y, 0x100);
        assert!(!plat.tiene_bucle_sin_ejecutor());
    }

    #[test]
    fn la_mariposa_despierta_al_acercarse_mario_y_vuelve_a_casa_al_alejarse() {
        let Some(bhv) = indice_bhv("bhvButterfly") else {
            return;
        };
        let piso = [Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("suelo")];
        let grid = SpatialCollisionGrid::new(&piso);
        let mut rng = crate::objects::random::Rng::new(0);

        let mut pool = ObjectPool::new();
        let casa = Vec3f::new(0.0, 50.0, 0.0);
        let id = pool
            .spawn_del_nivel(casa, BehaviorType::Static, 0, 0, bhv)
            .expect("cabe");

        // Mario lejos (> 1000 u): no se mueve.
        pool.step(&grid, Vec3f::new(2000.0, 0.0, 0.0), &mut rng);
        assert_eq!(pool.get(id).expect("existe").pos, casa);

        // Mario cerca (< 1000 u): despierta en un frame y vuela en el siguiente.
        pool.step(&grid, Vec3f::new(200.0, 0.0, 0.0), &mut rng);
        pool.step(&grid, Vec3f::new(200.0, 0.0, 0.0), &mut rng);
        assert_ne!(pool.get(id).expect("existe").pos, casa);

        // Mario se aleja (>= 1200 u de `home`): regresa y se posa exactamente en `home`.
        for _ in 0..120 {
            pool.step(&grid, Vec3f::new(3000.0, 0.0, 0.0), &mut rng);
        }
        assert_eq!(pool.get(id).expect("existe").pos, casa);
    }
}
