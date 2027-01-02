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
        | "bhv_spawned_star_loop"
        | "bhv_yellow_coin_loop"
        | "bhv_spawned_coin_loop"
        | "bhv_red_coin_loop"
        | "bhv_moving_blue_coin_loop"
        | "bhv_hidden_blue_coin_loop"
        | "bhv_blue_coin_switch_loop"
        | "bhv_coin_formation_loop"
        | "bhv_1up_common_init"
        | "bhv_1up_loop"
        | "bhv_1up_walking_loop"
        | "bhv_1up_sliding_loop"
        | "bhv_hidden_1up_loop"
        | "bhv_1up_hidden_loop"
        | "bhv_1up_hidden_trigger_loop"
        | "bhv_1up_hidden_in_pole_spawner_loop"
        | "bhv_1up_hidden_in_pole_loop"
        | "bhv_1up_hidden_in_pole_trigger_loop"
        | "bhv_recovery_heart_loop"
        | "bhv_exclamation_box_loop"
        | "bhv_hidden_object_loop"
        | "bhv_breakable_box_loop"
        | "bhv_breakable_box_small_loop"
        | "bhv_jumping_box_loop"
        | "bhv_cap_switch_loop"
        | "bhv_pushable_loop"
        | "bhv_warp_loop"
        | "bhv_fading_warp_loop"
        | "bhv_hidden_red_coin_star_loop"
        | "bhv_bowser_course_red_coin_star_loop"
        | "bhv_hidden_star_loop"
        | "bhv_hidden_star_trigger_loop"
        | "bhv_cannon_base_loop"
        | "bhv_cannon_closed_loop"
        | "bhv_water_bomb_cannon_loop"
        | "bhv_water_bomb_spawner_update"
        | "bhv_water_bomb_update"
        | "bhv_water_bomb_shadow_update"
        | "bhv_camera_lakitu_update"
        | "bhv_scuttlebug_spawn_loop"
        | "bhv_beta_fish_splash_spawner_loop"
        | "bhv_ccm_touched_star_spawn_loop"
        | "bhv_cloud_update"
        | "bhv_fish_group_loop"
        | "bhv_intro_scene_loop"
        | "bhv_play_music_track_when_touched_loop"
        | "bhv_snow_mound_spawn_loop"
        | "bhv_flame_moving_forward_growing_loop"
        | "bhv_bobomb_buddy_loop"
        | "bhv_toad_message_loop"
        | "bhv_mips_loop"
        | "bhv_fire_spitter_update"
        | "bhv_flamethrower_loop"
        | "bhv_circling_amp_loop"
        | "bhv_homing_amp_loop"
        | "bhv_koopa_update"
        | "bhv_scuttlebug_loop"
        | "bhv_swoop_update"
        | "bhv_fly_guy_update"
        | "bhv_spindrift_loop"
        | "bhv_bully_loop"
        | "bhv_big_bully_with_minions_loop"
        | "bhv_whomp_loop"
        | "bhv_piranha_plant_loop"
        | "bhv_fire_piranha_plant_update"
        | "bhv_snufit_loop"
        | "bhv_skeeter_update"
        | "bhv_chuckya_loop"
        | "bhv_heave_ho_loop"
        | "bhv_mr_blizzard_loop"
        | "bhv_chain_chomp_update"
        | "bhv_wooden_post_update"
        | "bhv_haunted_chair_loop"
        | "bhv_mad_piano_update"
        | "bhv_king_bobomb_loop"
        | "bhv_bowser_loop"
        | "bhv_bowser_bomb_loop"
        | "bhv_pole_base_loop"
        | "bhv_wf_rotating_wooden_platform_loop"
        | "bhv_rotating_platform_loop"
        | "bhv_merry_go_round_loop"
        | "bhv_bitfs_sinking_platform_loop"
        | "bhv_seesaw_platform_update"
        | "bhv_tilting_inverted_pyramid_loop"
        | "bhv_falling_bowser_platform_loop"
        | "bhv_sliding_plat_2_loop"
        | "bhv_platform_on_track_update"
        | "bhv_elevator_loop"
        | "bhv_hmc_elevator_platform_loop"
        | "bhv_wdw_express_elevator_loop"
        | "bhv_ttc_rotating_solid_update"
        | "bhv_ttc_pendulum_update"
        | "bhv_ttc_cog_update"
        | "bhv_ttc_2d_rotator_update"
        | "bhv_ttc_spinner_update"
        | "bhv_ttc_pit_block_update"
        | "bhv_ttc_elevator_update"
        | "bhv_ttc_moving_bar_update"
        | "bhv_ttc_treadmill_update"
        | "bhv_lll_sinking_rock_block_loop"
        | "bhv_lll_rotating_hex_flame_loop"
        | "bhv_butterfly_loop"
        | "bhv_triplet_butterfly_update"
        | "bhv_goomba_triplet_spawner_update"
        | "bhv_clam_loop"
        | "bhv_ddd_pole_update"
        | "bhv_ddd_moving_pole_loop"
        | "bhv_monty_mole_hole_update"
        | "bhv_monty_mole_update"
        | "bhv_water_mist_2_loop"
        | "bhv_water_mist_loop"
        | "bhv_bouncing_fireball_loop"
        | "bhv_floating_platform_loop"
        | "bhv_mr_blizzard_update"
        | "bhv_rotating_octagonal_plat_loop"
        | "bhv_water_level_diamond_loop"
        | "cur_obj_compute_vel_xz"
        | "cur_obj_rotate_face_angle_using_vel"
        | "cur_obj_update_floor_and_walls"
        | "bhv_horizontal_grindel_update"
        | "bhv_grindel_thwomp_loop"
        | "bhv_falling_pillar_loop"
        | "bhv_rr_cruiser_wing_loop"
        | "bhv_rr_rotating_bridge_platform_loop"
        | "bhv_squarish_path_moving_loop"
        | "bhv_ferris_wheel_platform_update"
        | "bhv_swing_platform_update"
        | "bhv_arrow_lift_loop"
        | "bhv_activated_back_and_forth_platform_update"
        | "bhv_checkerboard_platform_loop"
        | "bhv_dorrie_update"
        | "bhv_controllable_platform_loop"
        | "bhv_controllable_platform_sub_loop"
        | "bhv_bowsers_sub_loop"
        | "bhv_rolling_log_loop"
        | "bhv_spindel_loop"
        | "bhv_tox_box_loop"
        | "bhv_pokey_update"
        | "bhv_klepto_update"
        | "bhv_hoot_loop"
        | "bhv_unagi_loop"
        | "bhv_manta_ray_loop"
        | "bhv_manta_ray_water_ring_loop"
        | "bhv_jet_stream_water_ring_loop"
        | "bhv_jet_stream_loop"
        | "bhv_jet_stream_ring_spawner_loop"
        | "bhv_whirlpool_loop"
        | "bhv_tweester_loop"
        | "bhv_sushi_shark_loop"
        | "bhv_bub_loop"
        | "bhv_bub_spawner_loop"
        | "bhv_fish_spawner_loop"
        | "bhv_fish_loop"
        | "bhv_tank_fish_group_loop"
        | "bhv_bubba_loop"
        | "bhv_bullet_bill_loop"
        | "bhv_bowling_ball_loop"
        | "bhv_free_bowling_ball_loop"
        | "bhv_bob_pit_bowling_ball_loop"
        | "bhv_big_boulder_loop"
        | "bhv_big_boulder_generator_loop"
        | "bhv_generic_bowling_ball_spawner_loop"
        | "bhv_thi_bowling_ball_spawner_loop"
        | "bhv_koopa_shell_loop"
        | "bhv_koopa_shell_underwater_loop"
        | "bhv_small_penguin_loop"
        | "bhv_tuxies_mother_loop"
        | "bhv_racing_penguin_update"
        | "bhv_sl_walking_penguin_loop"
        | "bhv_sl_snowman_wind_loop"
        | "bhv_snowmans_bottom_loop"
        | "bhv_snowmans_head_loop"
        | "bhv_snowmans_body_checkpoint_loop"
        | "bhv_ukiki_loop"
        | "bhv_ukiki_cage_loop"
        | "bhv_ukiki_cage_star_loop"
        | "bhv_wiggler_update"
        | "bhv_wiggler_body_part_update"
        | "bhv_eyerok_boss_loop"
        | "bhv_eyerok_hand_loop"
        | "bhv_boo_loop"
        | "bhv_big_boo_loop"
        | "bhv_boo_in_castle_loop"
        | "bhv_boo_with_cage_loop"
        | "bhv_haunted_bookshelf_loop"
        | "bhv_haunted_bookshelf_manager_loop"
        | "bhv_merry_go_round_boo_manager_loop"
        | "bhv_book_switch_loop"
        | "bhv_flying_bookend_loop"
        | "bhv_bookend_spawn_loop"
        | "bhv_mr_i_loop"
        | "bhv_mr_i_body_loop"
        | "bhv_treasure_chest_bottom_loop"
        | "bhv_treasure_chest_top_loop"
        | "bhv_treasure_chest_jrb_loop"
        | "bhv_treasure_chest_ddd_loop"
        | "bhv_treasure_chest_ship_loop"
        | "bhv_pyramid_top_loop"
        | "bhv_pyramid_elevator_loop"
        | "bhv_pyramid_pillar_touch_detector_loop"
        | "bhv_ssl_moving_pyramid_wall_loop"
        | "bhv_water_level_pillar_loop"
        | "bhv_init_changing_water_level_loop"
        | "bhv_moat_grills_loop"
        | "bhv_lll_bowser_puzzle_loop"
        | "bhv_lll_bowser_puzzle_piece_loop"
        | "bhv_lll_drawbridge_loop"
        | "bhv_lll_drawbridge_spawner_loop"
        | "bhv_lll_floating_wood_bridge_loop"
        | "bhv_lll_moving_octagonal_mesh_platform_loop"
        | "bhv_lll_rotating_block_fire_bars_loop"
        | "bhv_lll_rotating_hexagonal_ring_loop"
        | "bhv_lll_sinking_rectangular_platform_loop"
        | "bhv_lll_sinking_square_platforms_loop"
        | "bhv_lll_wood_piece_loop"
        | "bhv_bitfs_sinking_cage_platform_loop"
        | "bhv_small_bomp_loop"
        | "bhv_large_bomp_loop"
        | "bhv_wf_breakable_wall_loop"
        | "bhv_wf_elevator_tower_platform_loop"
        | "bhv_wf_sliding_platform_loop"
        | "bhv_wf_sliding_tower_platform_loop"
        | "bhv_wf_solid_tower_platform_loop"
        | "bhv_tower_platform_group_loop"
        | "bhv_tower_door_loop"
        | "bhv_kickable_board_loop"
        | "bhv_tumbling_bridge_loop"
        | "bhv_tumbling_bridge_platform_loop"
        | "bhv_yoshi_loop"
        | "bhv_grand_star_loop"
        | "bhv_orange_number_loop"
        | "bhv_normal_cap_loop"
        | "bhv_wing_vanish_cap_loop"
        | "bhv_metal_cap_loop"
        | "bhv_bird_update"
        | "bhv_birds_sound_loop"
        | "bhv_waterfall_sound_loop"
        | "bhv_sand_sound_loop"
        | "bhv_volcano_sound_loop"
        | "bhv_volcano_flames_loop"
        | "bhv_volcano_trap_loop"
        | "bhv_chain_chomp_gate_update"
        | "bhv_koopa_race_endpoint_update"
        | "bhv_penguin_race_finish_line_update"
        | "bhv_penguin_race_shortcut_check_update"
        | "bhv_thi_huge_island_top_loop"
        | "bhv_thi_tiny_island_top_loop"
        | "bhv_spiny_update"
        | "bhv_moneybag_loop"
        | "bhv_moneybag_hidden_loop"
        | "bhv_enemy_lakitu_update"
        | "bhv_decorative_pendulum_loop"
        | "bhv_rotating_clock_arm_loop"
        | "bhv_castle_floor_trap_loop"
        | "bhv_floor_trap_in_castle_loop"
        | "bhv_jrb_floating_box_loop"
        | "bhv_jrb_sliding_box_loop"
        | "bhv_donut_platform_spawner_update"
        | "bhv_donut_platform_update"
        | "bhv_sunken_ship_part_loop"
        | "bhv_ship_part_3_loop"
        | "bhv_openable_cage_door_loop"
        | "bhv_openable_grill_loop"
        | "bhv_purple_switch_loop"
        | "bhv_animates_on_floor_switch_press_loop"
        | "bhv_bbh_tilting_trap_platform_loop"
        | "bhv_boo_staircase"
        | "bhv_coffin_spawner_loop"
        | "bhv_coffin_loop"
        | "bhv_giant_pole_loop"
        | "bhv_ddd_warp_loop"
        | "bhv_static_checkered_platform_loop"
        | "bhv_squishable_platform_loop"
        | "bhv_sliding_snow_mound_loop" => true,
        _ => false,
    }
}

/// Ejecuta un frame de `cur_obj_update` (`engine/behavior_script.c:927-966`) sobre un objeto cuyo
/// comportamiento proviene de la tabla compilada `BEHAVIORS`.
pub fn ejecutar_bucle(obj: &mut GameObject, grid: &SpatialCollisionGrid, mario_pos: Vec3f) {
    ejecutar_bucle_ext(obj, grid, mario_pos, false, -11_000.0);
}

/// `lll_octagonal_rotating_mesh.inc.c`: va y viene acelerando y frenando, se mece entre 0 y -20 y
/// baja 80 más con Mario encima. La segunda variante no arranca hasta que Mario se sube.
fn bhv_lll_moving_octagonal_mesh_platform_loop(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    encima: bool,
) {
    const IDA_Y_VUELTA: [[i16; 26]; 2] = [
        [
            2, 30, 0x4000, 0, 1, 220, 900, 30, 1, 30, 0, -30, 2, 30, -0x4000, 0, 1, 220, 900, 30,
            1, 30, 0, -30, 3, 0,
        ],
        [
            4,
            0,
            0,
            0,
            1,
            475,
            900,
            30,
            1,
            30,
            0,
            -30,
            2,
            30,
            i16::MIN,
            0,
            1,
            475,
            900,
            30,
            1,
            30,
            0,
            -30,
            3,
            0,
        ],
    ];
    let guion = &IDA_Y_VUELTA[usize::from(obj.bparam2() & 1)];
    let i = usize::from(sc.anim_state).min(24);
    if sc.action == 0 {
        sc.anim_state = 0;
        sc.action = 1;
    } else {
        let espera = i32::from(sc.timer) > i32::from(guion[i + 1]);
        let mut sigue = false;
        match guion[i] {
            4 | 2 => {
                obj.move_yaw = guion[i + 2];
                obj.forward_vel = f32::from(guion[i + 3]) / 100.0;
                sigue = if guion[i] == 4 { encima } else { espera };
            }
            1 => {
                let (meta, paso) = (
                    f32::from(guion[i + 2]) / 100.0,
                    f32::from(guion[i + 3]) / 100.0,
                );
                obj.forward_vel += paso;
                obj.forward_vel = if paso >= 0.0 {
                    obj.forward_vel.min(meta)
                } else {
                    obj.forward_vel.max(meta)
                };
                sigue = espera;
            }
            _ => {
                obj.forward_vel = 0.0;
                sc.anim_state = 0;
            }
        }
        if sigue {
            sc.anim_state = (i + 4) as u16;
            sc.timer = 0;
        }
    }
    obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
    obj.pos.z += obj.forward_vel * coss(obj.move_yaw);

    // `sub_timer`: cuánto se ha hundido con Mario encima (0..0x4000). `move_pitch`: pasos del vaivén.
    sc.sub_timer = if encima {
        sc.sub_timer.saturating_add(0x400).min(0x4000)
    } else {
        (sc.sub_timer - 0x400).max(0)
    };
    if sc.sub_timer == 0 || sc.sub_timer == 0x4000 {
        sc.move_pitch = (sc.move_pitch + 1) % 32;
    }
    let vaiven: f32 = (1..=sc.move_pitch)
        .map(|n| sins(n.wrapping_mul(0x800)) * 2.0)
        .sum();
    // El guion baja la malla 50 antes de fijar su casa, así que esas 50 no cuentan.
    obj.pos.y = obj.home.y + 50.0 - vaiven - 80.0 * sins(sc.sub_timer);
}

/// `mad_piano.inc.c`: duerme hasta que Mario corre a menos de 500, lo persigue a 5 por cuadro sin
/// alejarse más de 400 de su sitio y vuelve a dormirse 80 cuadros después de que se vaya.
///
/// La cara va siempre 90 grados por detrás del avance: `ADD_INT(oMoveAngleYaw, 0x4000)`.
fn bhv_mad_piano_update(
    obj: &mut GameObject,
    grid: &SpatialCollisionGrid,
    sc: &mut EstadoScript,
    mario_pos: Vec3f,
) {
    let d = mario_pos - obj.pos;
    let lejos = d.x * d.x + d.y * d.y + d.z * d.z >= 500.0 * 500.0;
    if sc.action == 0 {
        // `gMarioStates[0].forwardVel > 10`, medido con lo que ha avanzado Mario desde el cuadro
        // anterior (guardado en `sub_timer` y `move_pitch`).
        let ax = mario_pos.x - f32::from(sc.sub_timer);
        let az = mario_pos.z - f32::from(sc.move_pitch);
        let corre = ax * ax + az * az > 10.0 * 10.0;
        sc.sub_timer = mario_pos.x as i16;
        sc.move_pitch = mario_pos.z as i16;
        if lejos {
            sc.timer = 0;
        } else if sc.timer > 20 && corre {
            sc.action = 1;
        }
    } else {
        if !lejos {
            sc.timer = 0;
        }
        if sc.timer > 80 {
            sc.action = 0;
        } else {
            obj.move_yaw = approach_yaw(obj.move_yaw, atan2s(d.z, d.x), 400);
            let mut x = obj.pos.x + sins(obj.move_yaw) * 5.0;
            let mut z = obj.pos.z + coss(obj.move_yaw) * 5.0;
            let (hx, hz) = (x - obj.home.x, z - obj.home.z);
            let a_casa = libm::sqrtf(hx * hx + hz * hz);
            if a_casa > 400.0 {
                x = obj.home.x + hx * 400.0 / a_casa;
                z = obj.home.z + hz * 400.0 / a_casa;
            }
            if let Some(suelo) = grid.find_floor(Vec3f::new(x, obj.pos.y + 80.0, z)) {
                if (suelo.height - obj.pos.y).abs() < 78.0 {
                    obj.pos = Vec3f::new(x, suelo.height, z);
                }
            }
        }
    }
    obj.face_angle.y = obj.move_yaw.wrapping_sub(0x4000);
}

/// Igual que [`ejecutar_bucle`], recibiendo si Mario está apoyado exactamente sobre `obj`
/// (`gMarioObject->platform == o`) y la altura viva del agua bajo `obj` (`#2`, `#21`, `#22`).
pub fn ejecutar_bucle_ext(
    obj: &mut GameObject,
    grid: &SpatialCollisionGrid,
    mario_pos: Vec3f,
    mario_en_plataforma: bool,
    agua_bajo_obj: f32,
) {
    let Some(b) = obj.comportamiento() else {
        return;
    };

    let nueva = matches!(obj.state, ObjectState::None);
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

    // `ADD_INT` y `ANIMATE_TEXTURE` declarados directamente en `BEGIN_LOOP` (`GEO-05`, `AGU-17`).
    if b.loop_angle_vel != [0, 0, 0] {
        obj.face_angle.x = obj.face_angle.x.wrapping_add(b.loop_angle_vel[0]);
        obj.face_angle.y = obj.face_angle.y.wrapping_add(b.loop_angle_vel[1]);
        obj.face_angle.z = obj.face_angle.z.wrapping_add(b.loop_angle_vel[2]);
        obj.move_yaw = obj.move_yaw.wrapping_add(b.loop_angle_vel[1]);
        // `SET_INT(oAngleVelYaw, 0x100)`: sin esto la plataforma gira y Mario se queda en el sitio.
        if rm64_assets::behaviors::BEHAVIORS
            .get(obj.bhv as usize)
            .is_some_and(|(n, _)| *n == "bhvLLLRotatingHexagonalPlatform")
        {
            obj.angle_vel.y = b.loop_angle_vel[1];
        }
    }
    if b.anim_tex_states > 0 && obj.anim_state != 0xFF {
        // `ADD_INT(oAnimState, 1)` avanza un dibujo por cuadro; `ANIMATE_TEXTURE(oAnimState, n)`,
        // uno cada `n`. El guion no dice cuántos dibujos hay: todos los que usan esto tienen 8 o
        // menos y el dibujo ya da la vuelta solo.
        sc.anim_state = sc.anim_state.wrapping_add(1);
        obj.anim_state = ((sc.anim_state / u16::from(b.anim_tex_states)) & 0x07) as u8;
    }

    let mut toco_script = b.anim_tex_states > 0 || b.loop_angle_vel != [0, 0, 0];
    for &fn_name in b.loop_fn {
        match fn_name {
            "load_object_collision_model" => {
                // Ya ejecutada al inicio del frame en `ObjectPool::cargar_colisiones`.
            }
            "bhv_collect_star_loop" | "bhv_spawned_star_loop" => {
                // `spawn_star.inc.c:28-35`: giro constante de 0x800 unidades angulares por frame.
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x800);
                toco_script = true;
            }
            "bhv_spawned_coin_loop" => {
                // `coin.inc.c:66-123` (`bhvSingleCoinGetsSpawned`): dispersión horizontal con rebote
                // en suelo y paredes, eliminación sobre lava/vacío y parpadeo a los 360..400 cuadros.
                let ch = super::pasos::object_step(obj, grid, (30.0, 64.0), 4.0, 0.90);
                if ch.suelo {
                    if let Some(f) =
                        grid.find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 40.0, obj.pos.z))
                    {
                        if matches!(
                            f.surface_type,
                            crate::collision::SurfaceType::BURNING
                                | crate::collision::SurfaceType::DEATH_PLANE
                        ) {
                            obj.active = false;
                            return;
                        }
                    }
                }
                if sc.timer > 400 {
                    obj.active = false;
                    return;
                } else if sc.timer > 360 {
                    obj.model = if (sc.timer & 1) == 0 {
                        super::modelos::YELLOW_COIN
                    } else {
                        super::modelos::NONE
                    };
                } else {
                    obj.model = super::modelos::YELLOW_COIN;
                }
                toco_script = true;
            }
            "bhv_yellow_coin_loop" | "bhv_red_coin_loop" => {
                // `coin.inc.c:43-46` / `red_coin.inc.c`: avanza `oAnimState` y lo expone al dibujo (`GEO-05`).
                // Si el guion ya lleva `ADD_INT(oAnimState, 1)` (la roja) no hay que sumar otra vez.
                if b.anim_tex_states == 0 {
                    let mut anim = u32::from(sc.anim_state);
                    collectible::coin_loop(&mut anim);
                    sc.anim_state = anim as u16;
                }
                if obj.anim_state != 0xFF {
                    obj.anim_state = (sc.anim_state & 0x07) as u8;
                }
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
            "bhv_bitfs_sinking_platform_loop" | "bhv_lll_sinking_rock_block_loop" => {
                // `falling_rising_platform.inc.c:8-12`: oscilación vertical sinusoidal en BitFS/LLL.
                obj.pos.y = obj.home.y - sins(sc.sub_timer) * 28.0;
                sc.sub_timer = sc.sub_timer.wrapping_add(0x140);
                toco_script = true;
            }
            "bhv_rotating_platform_loop" => {
                // `rotating_platform.inc.c:34-42` (`PLA-16`): `(s8)(oBhvParams >> 24) << 4`.
                let b1 = obj.bparam1() as i8;
                obj.angle_vel.y = i16::from(b1) << 4;
                obj.face_angle.y = obj.face_angle.y.wrapping_add(obj.angle_vel.y);
                toco_script = true;
            }
            "bhv_lll_rotating_hex_flame_loop" => {
                obj.angle_vel.y = 0x100;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_recovery_heart_loop" => {
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x400);
                toco_script = true;
            }
            "bhv_cannon_base_loop" | "bhv_cannon_closed_loop" => {
                if obj.model == 0x80 && obj.face_angle.x == 0 {
                    obj.face_angle.x = 0x2000;
                }
                toco_script = true;
            }
            "bhv_water_bomb_cannon_loop" => {
                // `water_bomb_cannon.inc.c:49-72`: el cañón de bombas de agua (`MODEL_CANNON_BASE`
                // + `MODEL_CANNON_BARREL`) barre en guiñada alrededor de `move_yaw` y eleva el
                // tubo entre `0x1400` y `0x2000` (`~28°..45°`).
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0180);
                if obj.behavior_param == 0 {
                    obj.face_angle.y = obj
                        .move_yaw
                        .wrapping_add((sins(sc.sub_timer) * 6_144.0) as i16);
                    obj.face_angle.x = 0x1A00_i16
                        .wrapping_add((coss(sc.sub_timer.wrapping_mul(2)) * 1_536.0) as i16);
                } else {
                    obj.face_angle.y = obj
                        .move_yaw
                        .wrapping_add((sins(sc.sub_timer) * 1_024.0) as i16);
                    obj.face_angle.x = 0x1C00;
                }
                toco_script = true;
            }
            "bhv_blue_coin_switch_loop" => {
                // `blue_coin.inc.c:96-131` (`MON-07`): tras el salto bomba (`action == 1`) cuenta
                // `240` cuadros antes de desaparecer junto con las monedas azules restantes.
                if sc.action == 1 && sc.timer > 240 {
                    obj.active = false;
                    return;
                }
                toco_script = true;
            }
            "bhv_hidden_blue_coin_loop" => {
                // `blue_coin.inc.c:30-60` (`MON-07`): revelada durante `240` cuadros, parpadeando
                // en los últimos `40` cuadros (`cur_obj_wait_then_blink(200, 20)`).
                if sc.action == 1 {
                    obj.face_angle.y = obj.face_angle.y.wrapping_add(0x600);
                    if sc.timer > 240 {
                        obj.active = false;
                        return;
                    } else if sc.timer > 200 {
                        obj.model = if (sc.timer & 1) == 0 {
                            0x76
                        } else {
                            super::modelos::NONE
                        };
                    } else {
                        obj.model = 0x76;
                    }
                }
                toco_script = true;
            }
            "bhv_breakable_box_small_loop" => {
                // `breakable_box_small.inc.c:32-90` (`CAJ-18`): al lanzarla (`action == 2`) se
                // desliza con `object_step`, rompe en `3` monedas al chocar contra pared (`action = 3`)
                // o parpadea a los `810..900` cuadros.
                if sc.action == 2 {
                    let ch = super::pasos::object_step(obj, grid, (50.0, 100.0), 4.0, 0.92);
                    if ch.pared {
                        sc.action = 3;
                    } else if sc.timer > 900 {
                        obj.active = false;
                        return;
                    } else if sc.timer > 810 {
                        obj.model = if (sc.timer & 1) == 0 {
                            0x81
                        } else {
                            super::modelos::NONE
                        };
                    } else if ch.suelo && obj.forward_vel < 0.5 && sc.timer > 8 {
                        sc.action = 0;
                        obj.forward_vel = 0.0;
                        obj.model = 0x81;
                    }
                } else if sc.action == 0 {
                    let _ = super::pasos::object_step(obj, grid, (50.0, 100.0), 4.0, 0.85);
                }
                toco_script = true;
            }
            "bhv_moving_blue_coin_loop"
            | "bhv_coin_formation_loop"
            | "bhv_1up_walking_loop"
            | "bhv_1up_sliding_loop"
            | "bhv_hidden_1up_loop"
            | "bhv_exclamation_box_loop"
            | "bhv_hidden_object_loop"
            | "bhv_breakable_box_loop"
            | "bhv_cap_switch_loop"
            | "bhv_pushable_loop"
            | "bhv_warp_loop"
            | "bhv_fading_warp_loop"
            | "bhv_hidden_red_coin_star_loop"
            | "bhv_bowser_course_red_coin_star_loop"
            | "bhv_hidden_star_trigger_loop"
            | "bhv_wooden_post_update"
            | "bhv_bowser_bomb_loop" => {
                if obj.model == 0x76 {
                    obj.face_angle.y = obj.face_angle.y.wrapping_add(0x600);
                }
                toco_script = true;
            }
            "bhv_1up_loop" => {
                // `mushroom_1up.inc.c`: desliza suavemente el champiñón 1-UP cuando Mario se acerca.
                let d = mario_pos - obj.pos;
                if d.x * d.x + d.z * d.z < 650.0 * 650.0 {
                    let h = atan2s(d.z, d.x);
                    obj.move_yaw = approach_yaw(obj.move_yaw, h, 0x300);
                    obj.pos.x += sins(obj.move_yaw) * 4.0;
                    obj.pos.z += coss(obj.move_yaw) * 4.0;
                    if let Some(suelo) =
                        grid.find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 50.0, obj.pos.z))
                    {
                        obj.pos.y = suelo.height;
                    }
                }
                toco_script = true;
            }
            "bhv_jumping_box_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0380);
                obj.pos.y = obj.home.y + sins(sc.sub_timer).max(0.0) * 65.0;
                toco_script = true;
            }
            "bhv_bobomb_buddy_loop"
            | "bhv_toad_message_loop"
            | "bhv_piranha_plant_loop"
            | "bhv_mr_blizzard_loop"
            | "bhv_king_bobomb_loop"
            | "bhv_bowser_loop" => {
                let d = mario_pos - obj.pos;
                if d.x * d.x + d.z * d.z < 1_000.0 * 1_000.0 {
                    let yaw_to_mario = atan2s(d.z, d.x);
                    obj.face_angle.y = approach_yaw(obj.face_angle.y, yaw_to_mario, 0x240);
                }
                toco_script = true;
            }
            "bhv_fire_piranha_plant_update" => {
                // `fire_piranha_plant.inc.c:52-145` (`THI 1`): emerge de tierra (`100 < d < 800`),
                // crece hasta `0.5` (`bparam2 == 0`) o `2.0` (`bparam2 != 0`), apunta a Mario,
                // escupe fuego en `timer == 56` (`sc.sub_timer = 1`) y vuelve a esconderse en `timer > 80`.
                let neutral = if obj.bparam2() != 0 { 2.0_f32 } else { 0.5_f32 };
                let step_s = 0.04 * neutral;
                let d = mario_pos - obj.pos;
                let dist = libm::sqrtf(d.x * d.x + d.y * d.y + d.z * d.z);
                if sc.action == 0 {
                    let s = (obj.scale[0] - step_s).max(0.01);
                    obj.scale = [s, s, s];
                    if s <= 0.02 {
                        obj.model = super::modelos::NONE;
                        obj.anim_state = 0xFF;
                        if sc.timer > 30 && dist > 100.0 && dist < 800.0 {
                            obj.model = 0x64; // `MODEL_PIRANHA_PLANT`
                            obj.anim_state = 0;
                            let ym = atan2s(d.z, d.x);
                            obj.move_yaw = ym;
                            obj.face_angle.y = ym;
                            sc.action = 1;
                        }
                    }
                } else {
                    obj.model = 0x64;
                    obj.anim_state = 0;
                    let s = (obj.scale[0] + step_s).min(neutral);
                    obj.scale = [s, s, s];
                    if (s - neutral).abs() < 1e-3 {
                        if sc.timer > 80 {
                            sc.action = 0;
                        } else if sc.timer < 50 {
                            let ym = atan2s(d.z, d.x);
                            obj.move_yaw = approach_yaw(obj.move_yaw, ym, 0x400);
                            obj.face_angle.y = obj.move_yaw;
                        } else if sc.timer == 56 {
                            sc.sub_timer = 1;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_mips_loop" => {
                // `mips.inc.c:77-275` (`PER-06`): mientras no haya entregado su estrella (`action < 3`),
                // huye de Mario cuando se acerca a `< 500 u` usando `object_step` para respetar paredes
                // del sótano; tras soltar la estrella (`action == 3`) permanece sentado en reposo.
                if sc.action >= 3 {
                    obj.forward_vel = 0.0;
                    let d = mario_pos - obj.pos;
                    if d.x * d.x + d.z * d.z < 800.0 * 800.0 {
                        obj.face_angle.y = approach_yaw(obj.face_angle.y, atan2s(d.z, d.x), 0x200);
                    }
                } else {
                    let d = obj.pos - mario_pos;
                    let dist_sq = d.x * d.x + d.z * d.z;
                    if dist_sq < 500.0 * 500.0 && dist_sq > 1.0 {
                        let away = atan2s(d.z, d.x);
                        obj.move_yaw = approach_yaw(obj.move_yaw, away, 0x600);
                        obj.forward_vel = if obj.bparam2() == 0 { 16.0 } else { 19.0 };
                    } else if dist_sq > 620.0 * 620.0 {
                        obj.forward_vel = 0.0;
                    }
                    let _ = super::pasos::object_step(obj, grid, (40.0, 80.0), 4.0, 0.89);
                    obj.face_angle.y = obj.move_yaw;
                }
                toco_script = true;
            }
            "bhv_fire_spitter_update" | "bhv_flamethrower_loop" => {
                let d = mario_pos - obj.pos;
                if d.x * d.x + d.z * d.z < 1_200.0 * 1_200.0 {
                    obj.face_angle.y = atan2s(d.z, d.x);
                }
                toco_script = true;
            }
            "bhv_circling_amp_loop" => {
                // `amp.inc.c:130-154`: órbita circular constante alrededor de `home`.
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0400);
                let r = if obj.behavior_param == 0 {
                    200.0
                } else {
                    f32::from(obj.behavior_param) * 100.0
                };
                obj.pos.x = obj.home.x + sins(sc.sub_timer) * r;
                obj.pos.z = obj.home.z + coss(sc.sub_timer) * r;
                obj.move_yaw = sc.sub_timer.wrapping_add(0x4000);
                obj.face_angle.y = obj.move_yaw;
                toco_script = true;
            }
            "bhv_homing_amp_loop"
            | "bhv_swoop_update"
            | "bhv_fly_guy_update"
            | "bhv_snufit_loop"
            | "bhv_haunted_chair_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0320);
                obj.pos.y = obj.home.y + sins(sc.sub_timer) * 36.0;
                let d = mario_pos - obj.pos;
                if d.x * d.x + d.z * d.z < 950.0 * 950.0 {
                    let h = atan2s(d.z, d.x);
                    obj.move_yaw = approach_yaw(obj.move_yaw, h, 0x240);
                    obj.face_angle.y = obj.move_yaw;
                }
                toco_script = true;
            }
            "bhv_koopa_update" => {
                // `koopa.inc.c`: Koopa the Quick (`bparam2 >= 2`) espera en la salida (`sc.action < 2`),
                // recorre `bob_seg7_trajectory_koopa` / `thi_seg7_trajectory_koopa` durante la carrera
                // (`sc.action == 2`) y aguarda en la meta (`sc.action == 3`). El Koopa normal (`bparam2 <= 1`)
                // se desliza tras perder el caparazón (`model == 0xBF`, `sc.action == 10`) y huye.
                let a_mario = mario_pos - obj.pos;
                if obj.bparam2() >= 2 {
                    if sc.action == 2 {
                        let path_idx = usize::from(obj.bparam2() != 2);
                        let path = rm64_assets::behaviors::RACE_PATHS[path_idx];
                        let wp_i = sc.anim_state as usize;
                        if let Some(&(_, wx, wy, wz)) = path.get(wp_i) {
                            let target = Vec3f::new(f32::from(wx), f32::from(wy), f32::from(wz));
                            let d = target - obj.pos;
                            let dist_xz = libm::sqrtf(d.x * d.x + d.z * d.z);
                            let speed = if path_idx == 0 { 18.5_f32 } else { 16.0_f32 };
                            if dist_xz <= speed * 1.5 {
                                if wp_i + 1 >= path.len() {
                                    obj.pos.x = target.x;
                                    obj.pos.z = target.z;
                                    if let Some(f) = grid.find_floor(Vec3f::new(
                                        obj.pos.x,
                                        target.y + 120.0,
                                        obj.pos.z,
                                    )) {
                                        obj.pos.y = f.height;
                                    } else {
                                        obj.pos.y = target.y;
                                    }
                                    sc.action = 3;
                                } else {
                                    sc.anim_state = (wp_i + 1) as u16;
                                }
                            } else {
                                let yaw = atan2s(d.z, d.x);
                                obj.move_yaw = approach_yaw(obj.move_yaw, yaw, 0x800);
                                obj.face_angle.y = obj.move_yaw;
                                let nx = obj.pos.x + sins(obj.move_yaw) * speed;
                                let nz = obj.pos.z + coss(obj.move_yaw) * speed;
                                obj.pos.x = nx;
                                obj.pos.z = nz;
                                let probe_y = obj.pos.y.max(target.y) + 140.0;
                                if let Some(f) = grid.find_floor(Vec3f::new(nx, probe_y, nz)) {
                                    obj.pos.y = f.height;
                                } else {
                                    obj.pos.y += (target.y - obj.pos.y).clamp(-24.0, 24.0);
                                }
                            }
                        } else {
                            sc.action = 3;
                        }
                    } else if a_mario.x * a_mario.x + a_mario.z * a_mario.z < 900.0 * 900.0 {
                        let h = atan2s(a_mario.z, a_mario.x);
                        obj.face_angle.y = approach_yaw(obj.face_angle.y, h, 0x200);
                        obj.move_yaw = obj.face_angle.y;
                    }
                } else {
                    let a_casa = obj.home - obj.pos;
                    let (objetivo, speed) = if obj.model == 0xBF {
                        if sc.action == 10 && sc.timer <= 18 {
                            (obj.move_yaw, (20.0 - f32::from(sc.timer) * 0.9).max(0.0))
                        } else if a_casa.x * a_casa.x + a_casa.z * a_casa.z > 750.0 * 750.0 {
                            (atan2s(a_casa.z, a_casa.x), 8.0)
                        } else {
                            (atan2s(-a_mario.z, -a_mario.x), 9.0)
                        }
                    } else if a_casa.x * a_casa.x + a_casa.z * a_casa.z > 620.0 * 620.0 {
                        (atan2s(a_casa.z, a_casa.x), 3.0)
                    } else if a_mario.x * a_mario.x + a_mario.z * a_mario.z < 500.0 * 500.0 {
                        (atan2s(-a_mario.z, -a_mario.x), 8.0)
                    } else {
                        (obj.move_yaw.wrapping_add(0x0100), 2.5)
                    };
                    obj.move_yaw = approach_yaw(obj.move_yaw, objetivo, 0x400);
                    obj.face_angle.y = obj.move_yaw;
                    if speed > 0.0 {
                        let nx = obj.pos.x + sins(obj.move_yaw) * speed;
                        let nz = obj.pos.z + coss(obj.move_yaw) * speed;
                        if let Some(suelo) = grid.find_floor(Vec3f::new(nx, obj.pos.y + 80.0, nz)) {
                            if (suelo.height - obj.pos.y).abs() < 110.0 {
                                obj.pos.x = nx;
                                obj.pos.z = nz;
                                obj.pos.y = suelo.height;
                            }
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_bully_loop" | "bhv_big_bully_with_minions_loop" => {
                // `bully.inc.c:75-115`: tras recibir un golpe (`sc.action == 2`, `bully_act_knockback`)
                // o mientras cae por el borde (`obj.vel.y != 0`), no camina hacia delante durante 32
                // cuadros; en reposo patrulla y embiste a Mario dentro de `950 u` de `home`.
                if obj.model != super::modelos::NONE {
                    if sc.action == 2 {
                        if sc.timer >= 32 && obj.vel.y == 0.0 {
                            sc.action = 1;
                        }
                    } else if obj.vel.y == 0.0 {
                        let a_mario = mario_pos - obj.pos;
                        let m_home = mario_pos - obj.home;
                        let es_grande = matches!(
                            obj.nombre_comportamiento(),
                            Some("bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully")
                        );
                        let es_chill = matches!(
                            obj.nombre_comportamiento(),
                            Some("bhvSmallChillBully" | "bhvBigChillBully")
                        );
                        let en_arena = m_home.x * m_home.x + m_home.z * m_home.z < 950.0 * 950.0
                            && a_mario.y.abs() < 260.0;
                        let (objetivo, turn_rate, speed) = if en_arena {
                            let t_ciclo = sc.timer % 36;
                            if t_ciclo < 10 {
                                (atan2s(a_mario.z, a_mario.x), 0x800, 3.0_f32)
                            } else {
                                (
                                    atan2s(a_mario.z, a_mario.x),
                                    0x180,
                                    if es_grande { 15.0 } else { 12.0 },
                                )
                            }
                        } else {
                            let a_casa = obj.home - obj.pos;
                            if a_casa.x * a_casa.x + a_casa.z * a_casa.z > 520.0 * 520.0 {
                                (atan2s(a_casa.z, a_casa.x), 0x260, 3.5)
                            } else {
                                (obj.move_yaw.wrapping_add(0x0120), 0x260, 3.0)
                            }
                        };
                        obj.move_yaw = approach_yaw(obj.move_yaw, objetivo, turn_rate);
                        obj.face_angle.y = obj.move_yaw;
                        let nx = obj.pos.x + sins(obj.move_yaw) * speed;
                        let nz = obj.pos.z + coss(obj.move_yaw) * speed;
                        if let Some(suelo) = grid.find_floor(Vec3f::new(nx, obj.pos.y + 80.0, nz)) {
                            let seguro = suelo.surface_type
                                != crate::collision::SurfaceType::BURNING
                                && (!es_chill || suelo.height >= 1_035.0)
                                && (suelo.height - obj.pos.y).abs() < 90.0;
                            if seguro {
                                obj.pos.x = nx;
                                obj.pos.z = nz;
                                obj.pos.y = suelo.height;
                            } else {
                                obj.move_yaw = obj.move_yaw.wrapping_add(-0x8000_i32 as i16);
                                obj.face_angle.y = obj.move_yaw;
                            }
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_scuttlebug_loop"
            | "bhv_spindrift_loop"
            | "bhv_whomp_loop"
            | "bhv_skeeter_update"
            | "bhv_chuckya_loop"
            | "bhv_heave_ho_loop"
            | "bhv_chain_chomp_update" => {
                // Patrulla terrestre acotada a `home` con persecución local de Mario.
                let a_mario = mario_pos - obj.pos;
                let a_casa = obj.home - obj.pos;
                let objetivo = if a_casa.x * a_casa.x + a_casa.z * a_casa.z > 620.0 * 620.0 {
                    atan2s(a_casa.z, a_casa.x)
                } else if a_mario.x * a_mario.x + a_mario.z * a_mario.z < 750.0 * 750.0 {
                    atan2s(a_mario.z, a_mario.x)
                } else {
                    obj.move_yaw.wrapping_add(0x0120)
                };
                obj.move_yaw = approach_yaw(obj.move_yaw, objetivo, 0x260);
                obj.face_angle.y = obj.move_yaw;
                let speed = if fn_name == "bhv_chain_chomp_update" {
                    0.0
                } else {
                    3.2
                };
                if speed > 0.0 {
                    let nx = obj.pos.x + sins(obj.move_yaw) * speed;
                    let nz = obj.pos.z + coss(obj.move_yaw) * speed;
                    if let Some(suelo) = grid.find_floor(Vec3f::new(nx, obj.pos.y + 80.0, nz)) {
                        if (suelo.height - obj.pos.y).abs() < 110.0 {
                            obj.pos.x = nx;
                            obj.pos.z = nz;
                            obj.pos.y = suelo.height;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_mad_piano_update" => {
                bhv_mad_piano_update(obj, grid, &mut sc, mario_pos);
                toco_script = true;
            }
            "bhv_seesaw_platform_update" => {
                // `seesaw_platform.inc.c`: inclina `face_angle.x` según la posición longitudinal de Mario.
                let d = mario_pos - obj.pos;
                let cerca = d.x * d.x + d.z * d.z < 550.0 * 550.0 && (d.y).abs() < 260.0;
                let target_pitch = if cerca {
                    let along = d.x * sins(obj.face_angle.y) + d.z * coss(obj.face_angle.y);
                    (along * 5.0).clamp(-1_800.0, 1_800.0) as i16
                } else {
                    0
                };
                let nuevo = approach_yaw(obj.face_angle.x, target_pitch, 0x70);
                obj.angle_vel.x = nuevo.wrapping_sub(obj.face_angle.x);
                obj.face_angle.x = nuevo;
                toco_script = true;
            }
            "bhv_tilting_inverted_pyramid_loop" => {
                let d = mario_pos - obj.pos;
                let cerca = d.x * d.x + d.z * d.z < 480.0 * 480.0 && d.y.abs() < 260.0;
                let (tx, tz) = if cerca {
                    (
                        (d.z * 4.0).clamp(-1_500.0, 1_500.0) as i16,
                        (-d.x * 4.0).clamp(-1_500.0, 1_500.0) as i16,
                    )
                } else {
                    (0, 0)
                };
                obj.face_angle.x = approach_yaw(obj.face_angle.x, tx, 0x60);
                obj.face_angle.z = approach_yaw(obj.face_angle.z, tz, 0x60);
                toco_script = true;
            }
            "bhv_falling_bowser_platform_loop" => {
                // `falling_bowser_platform.inc.c`: cae tras pisarla Mario en Bowser 3.
                if sc.action == 0 {
                    let d = mario_pos - obj.pos;
                    if d.x * d.x + d.z * d.z < 360.0 * 360.0 && (d.y).abs() < 200.0 {
                        sc.action = 1;
                    }
                } else if sc.timer > 35 {
                    obj.vel.y -= 1.5;
                    obj.pos.y += obj.vel.y;
                    if obj.pos.y < obj.home.y - 3_000.0 {
                        obj.active = false;
                    }
                }
                toco_script = true;
            }
            "bhv_sliding_plat_2_loop" => {
                bhv_sliding_plat_2_loop(obj, &mut sc);
                toco_script = true;
            }
            "bhv_platform_on_track_update" => {
                bhv_platform_on_track_update(obj, &mut sc, mario_pos, mario_en_plataforma);
                toco_script = true;
            }
            "bhv_elevator_loop" => {
                // `elevator.inc.c`: alturas `sElevatorHeights` y tres clases (`oElevatorUnk100`): la
                // normal, la de Rainbow Ride (espera siempre arriba) y la que solo se mueve con Mario.
                const HEIGHTS: [(f32, f32, u8); 7] = [
                    (-51.0, 0.0, 0),
                    (-461.0, 0.0, 0),
                    (-512.0, 0.0, 0),
                    (-2_611.0, 0.0, 0),
                    (-2_360.0, 0.0, 0),
                    (214.0, 0.0, 0),
                    (-50.0, 1_945.0, 1),
                ];
                let idx = usize::from(obj.bparam2()).min(6);
                let (min_y, alt_top, kind_flag) = HEIGHTS[idx];
                let max_y = if kind_flag == 0 { obj.home.y } else { alt_top };
                let mid_y = 0.5 * (min_y + max_y);
                let is_rr = obj.nombre_comportamiento() == Some("bhvRRElevatorPlatform");
                let mario_encima = mario_en_plataforma;
                // `!mario_is_in_air_action() && !cur_obj_is_mario_on_platform()`: saltar encima no
                // cuenta como bajarse.
                let mario_se_ha_bajado = !mario_encima
                    && grid
                        .find_floor(mario_pos)
                        .is_some_and(|f| mario_pos.y - f.height < 4.0);
                match sc.action {
                    0 => {
                        obj.vel.y = 0.0;
                        if kind_flag != 0 {
                            if mario_encima {
                                sc.action = if obj.pos.y > mid_y { 2 } else { 1 };
                            }
                        } else if is_rr || mario_pos.y > mid_y {
                            obj.pos.y = max_y;
                            if mario_encima {
                                sc.action = 2;
                            }
                        } else {
                            obj.pos.y = min_y;
                            if mario_encima {
                                sc.action = 1;
                            }
                        }
                    }
                    1 => {
                        obj.vel.y = (obj.vel.y + 2.0).min(10.0);
                        obj.pos.y += obj.vel.y;
                        if obj.pos.y > max_y {
                            obj.pos.y = max_y;
                            obj.vel.y = 0.0;
                            sc.action = if !is_rr && kind_flag == 0 && mario_pos.y < mid_y {
                                2
                            } else {
                                3
                            };
                        }
                    }
                    2 => {
                        obj.vel.y = (obj.vel.y - 2.0).max(-10.0);
                        obj.pos.y += obj.vel.y;
                        if obj.pos.y < min_y {
                            obj.pos.y = min_y;
                            obj.vel.y = 0.0;
                            sc.action = if is_rr {
                                4
                            } else if kind_flag == 0 && mario_pos.y > mid_y {
                                1
                            } else {
                                3
                            };
                        }
                    }
                    _ => {
                        obj.vel.y = 0.0;
                        if mario_se_ha_bajado {
                            sc.action = if sc.action == 4 { 1 } else { 0 };
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_wdw_express_elevator_loop" => {
                // `express_elevator.inc.c:3-30` (`PLB-09`).
                obj.vel.y = 0.0;
                match sc.action {
                    0 => {
                        if mario_en_plataforma {
                            sc.action = 1;
                        }
                    }
                    1 => {
                        obj.vel.y = -20.0;
                        obj.pos.y += obj.vel.y;
                        if sc.timer > 132 {
                            sc.action = 2;
                        }
                    }
                    2 => {
                        if sc.timer > 110 {
                            sc.action = 3;
                        }
                    }
                    3 => {
                        obj.vel.y = 10.0;
                        obj.pos.y += obj.vel.y;
                        if obj.pos.y >= obj.home.y {
                            obj.pos.y = obj.home.y;
                            sc.action = 4;
                        }
                    }
                    _ => {
                        if !mario_en_plataforma {
                            sc.action = 0;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_butterfly_loop" | "bhv_triplet_butterfly_update" => {
                // `butterfly.inc.c:12-114`: reposo -> seguir a Mario -> volver a `home`.
                bhv_butterfly_loop(obj, &mut sc, grid, mario_pos);
                toco_script = true;
            }
            "cur_obj_rotate_face_angle_using_vel" => {
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "cur_obj_compute_vel_xz" => {
                obj.vel.x = obj.forward_vel * sins(obj.move_yaw);
                obj.vel.z = obj.forward_vel * coss(obj.move_yaw);
                toco_script = true;
            }
            "cur_obj_update_floor_and_walls" => {
                if let Some(suelo) =
                    grid.find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 80.0, obj.pos.z))
                {
                    if obj.pos.y < suelo.height {
                        obj.pos.y = suelo.height;
                    }
                }
                toco_script = true;
            }
            "bhv_rotating_octagonal_plat_loop" => {
                // `sOctagonalPlatformAngularVelocities`, por el primer byte del parámetro.
                obj.angle_vel.y = [300, -300, 600, -600][usize::from(obj.bparam1() & 3)];
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_lll_rotating_hexagonal_ring_loop" | "bhv_lll_rotating_block_fire_bars_loop" => {
                let vel = if (obj.behavior_param & 1) != 0 {
                    -0x120
                } else {
                    0x120
                };
                obj.angle_vel.y = vel;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_rr_rotating_bridge_platform_loop" => {
                // `flamethrower.inc.c:95-100`: `oMoveAngleYaw -= 0x80; oAngleVelYaw = -0x80`.
                obj.move_yaw = obj.move_yaw.wrapping_sub(0x80);
                obj.angle_vel.y = -0x80;
                obj.face_angle.y = obj.move_yaw;
                toco_script = true;
            }
            "bhv_decorative_pendulum_loop" => {
                // `decorative_pendulum.inc.c`: 8 de aceleración hacia el centro.
                if nueva {
                    obj.angle_vel.z = 0x100;
                }
                obj.angle_vel.z += if obj.face_angle.z > 0 { -8 } else { 8 };
                obj.face_angle.z = obj.face_angle.z.wrapping_add(obj.angle_vel.z);
                toco_script = true;
            }
            "bhv_swing_platform_update" => {
                // `swing_platform.inc.c:3-19`: péndulo `±0x2000` con aceleración `±4` por fotograma.
                if sc.action == 0 {
                    sc.sub_timer = 0x2000;
                    sc.move_pitch = 0;
                    obj.face_angle.z = 0x2000;
                    sc.action = 1;
                }
                let start_roll = obj.face_angle.z;
                if obj.face_angle.z < 0 {
                    sc.move_pitch = sc.move_pitch.saturating_add(4);
                } else {
                    sc.move_pitch = sc.move_pitch.saturating_sub(4);
                }
                sc.sub_timer = sc.sub_timer.wrapping_add(sc.move_pitch);
                obj.face_angle.z = sc.sub_timer;
                obj.angle_vel.z = obj.face_angle.z.wrapping_sub(start_roll);
                toco_script = true;
            }
            "bhv_donut_platform_spawner_update" => {
                toco_script = true;
            }
            "bhv_donut_platform_update" => {
                // `donut_platform.inc.c`: bajo Mario tiembla 16 cuadros y cae, acelerando 0,1 por
                // cuadro. Al tocar suelo se rompe, y vuelve cuando Mario está a entre 1000 y 2000.
                let d = mario_pos - obj.home;
                let a_casa = d.x * d.x + d.y * d.y + d.z * d.z;
                match sc.action {
                    0 if mario_en_plataforma => {
                        let tiembla = if sc.timer & 1 == 0 { 4.0 } else { -4.0 };
                        obj.pos.y = obj.home.y + tiembla;
                        if sc.timer > 15 {
                            sc.action = 1;
                        }
                    }
                    0 => {
                        obj.pos = obj.home;
                        sc.timer = 0;
                    }
                    1 => {
                        // `vel` trae lo que tembló en el cuadro anterior; la caída sale de parado.
                        if sc.timer == 0 {
                            obj.vel.y = 0.0;
                        }
                        obj.vel.y = (obj.vel.y - 0.1).max(-78.0);
                        obj.pos.y += obj.vel.y;
                        let suelo = grid
                            .find_floor_estatico(obj.pos)
                            .map_or(-11_000.0, |f| f.height);
                        let m = mario_pos - obj.pos;
                        let lejos = m.x * m.x + m.y * m.y + m.z * m.z > 2_500.0 * 2_500.0;
                        if obj.pos.y <= suelo || lejos {
                            obj.pos = obj.home;
                            obj.vel = Vec3f::ZERO;
                            obj.model = super::modelos::NONE;
                            obj.anim_state = 0xFF;
                            sc.action = 2;
                        }
                    }
                    _ if a_casa > 1_000.0 * 1_000.0 && a_casa < 2_000.0 * 2_000.0 => {
                        obj.model = 0x3F;
                        obj.anim_state = 0;
                        sc.action = 0;
                    }
                    _ => {}
                }
                toco_script = true;
            }
            "bhv_jrb_floating_box_loop" => {
                obj.pos.y = obj.home.y + sins((sc.timer as i16).wrapping_mul(0x400)) * 10.0;
                toco_script = true;
            }
            "bhv_floating_platform_loop" => {
                // `floating_platform.inc.c:3-76`: flota 64 sobre el agua y se hunde con Mario; sin
                // agua descansa 64 por encima del suelo del nivel.
                let floor_y = grid
                    .find_floor_estatico(obj.pos)
                    .map_or(-11_000.0, |f| f.height);
                if agua_bajo_obj > floor_y + 64.0 {
                    if mario_en_plataforma {
                        let dx = mario_pos.x - obj.pos.x;
                        let dz = mario_pos.z - obj.pos.z;
                        let cy = coss(-obj.move_yaw);
                        let sy = sins(-obj.move_yaw);
                        let sp6 = (dx * cy + dz * sy) as i16;
                        let sp4 = (dz * cy - dx * sy) as i16;
                        obj.face_angle.x = sp4.saturating_mul(2);
                        obj.face_angle.z = (-sp6).saturating_mul(2);
                        // `anim_state`: lo que le queda de empuje al hundirse.
                        sc.anim_state = sc.anim_state.saturating_sub(2);
                        sc.move_pitch = (sc.move_pitch + (sc.anim_state / 2) as i16).min(90);
                    } else {
                        obj.face_angle.x /= 2;
                        obj.face_angle.z /= 2;
                        sc.move_pitch = (sc.move_pitch - 5).max(0);
                        sc.anim_state = 20;
                    }
                    obj.pos.y = agua_bajo_obj - f32::from(sc.move_pitch)
                        + sins(sc.sub_timer.wrapping_mul(0x800)) * 10.0;
                    sc.sub_timer = (sc.sub_timer + 1) & 31;
                } else {
                    obj.pos.y = floor_y + 64.0;
                }
                toco_script = true;
            }
            "bhv_bitfs_sinking_cage_platform_loop" => {
                // `falling_rising_platform.inc.c:19-29` (`#2` `PLA-02`): acumulación vertical real
                // (`±570 u` con `bparam2 != 0` para alcanzar la cima de BitFS con el mástil azul).
                if obj.bparam2() != 0 {
                    if sc.action == 0 {
                        obj.pos.y -= 300.0;
                        sc.action = 1;
                    }
                    obj.pos.y += sins(sc.sub_timer) * 7.0;
                } else {
                    obj.pos.y -= sins(sc.sub_timer) * 3.0;
                }
                sc.sub_timer = sc.sub_timer.wrapping_add(0x100);
                toco_script = true;
            }
            "bhv_lll_floating_wood_bridge_loop"
            | "bhv_lll_sinking_rectangular_platform_loop"
            | "bhv_lll_sinking_square_platforms_loop"
            | "bhv_lll_wood_piece_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0180);
                let hundimiento = if mario_en_plataforma { 26.0 } else { 0.0 };
                obj.pos.y = obj.home.y + sins(sc.sub_timer) * 16.0 - hundimiento;
                toco_script = true;
            }
            "bhv_grindel_thwomp_loop" | "bhv_falling_pillar_loop" => {
                match sc.action {
                    0 => {
                        obj.pos.y += 10.0;
                        if obj.pos.y >= obj.home.y + 340.0 {
                            sc.action = 1;
                        }
                    }
                    1 => {
                        if sc.timer > 24 {
                            sc.action = 2;
                            obj.vel.y = 0.0;
                        }
                    }
                    2 => {
                        obj.vel.y -= 4.0;
                        obj.pos.y += obj.vel.y;
                        if obj.pos.y <= obj.home.y {
                            obj.pos.y = obj.home.y;
                            obj.vel.y = 0.0;
                            sc.action = 3;
                        }
                    }
                    _ => {
                        if sc.timer > 28 {
                            sc.action = 0;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_squarish_path_moving_loop" => {
                // `square_platform_cycle.inc.c:12-44` (`PLA-11`): recorre los 4 lados de un cuadrado
                // a `10.0 u/frame` durante 61 fotogramas por lado.
                if sc.action == 0 {
                    sc.action = (obj.bparam2() & 0x03) + 1;
                }
                let yaw: i16 = match sc.action {
                    1 => 0,
                    2 => 0x4000,
                    3 => -0x8000_i32 as i16,
                    _ => -0x4000,
                };
                obj.move_yaw = yaw;
                obj.forward_vel = 10.0;
                obj.pos.x += 10.0 * sins(yaw);
                obj.pos.z += 10.0 * coss(yaw);
                if sc.timer > 60 {
                    sc.action = if sc.action >= 4 { 1 } else { sc.action + 1 };
                }
                toco_script = true;
            }
            "bhv_arrow_lift_loop" => {
                // `arrow_lift.inc.c:14-90` (`PLA-13`): espera 61f + Mario encima, avanza `384 u` a
                // `12 u/frame` en `face_yaw - 0x4000`, espera 61f y regresa a `home`.
                match sc.action {
                    0 => {
                        if sc.timer > 60 && mario_en_plataforma {
                            sc.action = 1;
                        }
                    }
                    1 => {
                        let dir = obj.face_angle.y.wrapping_sub(0x4000);
                        sc.sub_timer += 12;
                        if sc.sub_timer >= 384 {
                            sc.sub_timer = 384;
                            sc.action = 2;
                        }
                        let disp = f32::from(sc.sub_timer);
                        obj.pos.x = obj.home.x + disp * sins(dir);
                        obj.pos.z = obj.home.z + disp * coss(dir);
                    }
                    _ => {
                        if sc.timer > 60 {
                            let dir = obj.face_angle.y.wrapping_sub(0x4000);
                            sc.sub_timer -= 12;
                            if sc.sub_timer <= 0 {
                                sc.sub_timer = 0;
                                sc.action = 0;
                            }
                            let disp = f32::from(sc.sub_timer);
                            obj.pos.x = obj.home.x + disp * sins(dir);
                            obj.pos.z = obj.home.z + disp * coss(dir);
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_activated_back_and_forth_platform_update" => {
                bhv_activated_back_and_forth_platform_update(
                    obj,
                    &mut sc,
                    mario_pos,
                    mario_en_plataforma,
                );
                toco_script = true;
            }
            "bhv_ddd_pole_update" => {
                // `ddd_pole.inc.c:3-22` (`ES3-12` / `PLB-12`): oscila `0..=100 * bparam2` a `10 u/frame`
                // con pausa de 21 fotogramas en ambos extremos.
                let max_off = (i32::from(obj.bparam2()) * 100).max(0) as i16;
                if sc.move_pitch == 0 {
                    sc.move_pitch = 10;
                }
                if max_off > 0 && sc.timer > 20 {
                    let mut next = sc.sub_timer.saturating_add(sc.move_pitch);
                    if next <= 0 || next >= max_off {
                        next = next.clamp(0, max_off);
                        sc.move_pitch = -sc.move_pitch;
                        sc.timer = 0;
                    }
                    sc.sub_timer = next;
                }
                let dist = f32::from(sc.sub_timer);
                a_distancia_de_casa(obj, dist);
                toco_script = true;
            }
            "bhv_ddd_moving_pole_loop" => {
                // El mástil hijo copia la posición de su jaula padre en `ObjectPool::step`.
                toco_script = true;
            }
            "bhv_lll_moving_octagonal_mesh_platform_loop" => {
                bhv_lll_moving_octagonal_mesh_platform_loop(obj, &mut sc, mario_en_plataforma);
                toco_script = true;
            }
            "bhv_horizontal_grindel_update" => {
                // `horizontal_grindel.inc.c:7-48`: pausa de 60 cuadros en tierra, salto pesado a
                // `fvel = 11, vy = 70` (`g = -4` subiendo, `g = -16` bajando) y giro de 180° a `> 300 u`.
                if sc.action == 0 {
                    sc.action = 1;
                    sc.prev_action = 1;
                    sc.move_pitch = obj.move_yaw;
                }
                if sc.action == 1 {
                    obj.vel = Vec3f::ZERO;
                    obj.forward_vel = 0.0;
                    let next_yaw = approach_yaw(obj.move_yaw, sc.move_pitch, 0x400);
                    obj.move_yaw = next_yaw;
                    if next_yaw != sc.move_pitch {
                        sc.timer = 0;
                    } else if sc.timer > 60 {
                        let dx = obj.pos.x - obj.home.x;
                        let dz = obj.pos.z - obj.home.z;
                        if dx * dx + dz * dz > 300.0 * 300.0 && sc.sub_timer == 0 {
                            sc.move_pitch = sc.move_pitch.wrapping_add(-0x8000_i32 as i16);
                            sc.sub_timer = 1;
                            sc.timer = 0;
                        } else {
                            sc.sub_timer = 0;
                            sc.anim_state = 70_i16 as u16;
                            sc.action = 2;
                        }
                    }
                } else {
                    let mut vy = f32::from(sc.anim_state as i16);
                    let grav = if vy < 0.0 { -16.0 } else { -4.0 };
                    vy += grav;
                    sc.anim_state = (vy as i16) as u16;
                    let nx = obj.pos.x + 11.0 * sins(obj.move_yaw);
                    let nz = obj.pos.z + 11.0 * coss(obj.move_yaw);
                    let ny = obj.pos.y + vy;
                    let floor_y = grid
                        .find_floor_estatico(Vec3f::new(nx, obj.pos.y + 120.0, nz))
                        .map_or(obj.home.y, |f| f.height);
                    obj.pos.x = nx;
                    obj.pos.z = nz;
                    if ny <= floor_y {
                        obj.pos.y = floor_y;
                        sc.anim_state = 0;
                        sc.action = 1;
                    } else {
                        obj.pos.y = ny;
                    }
                }
                obj.face_angle.y = obj.move_yaw.wrapping_add(0x4000);
                toco_script = true;
            }
            "bhv_wf_sliding_platform_loop"
            | "bhv_jrb_sliding_box_loop"
            | "bhv_small_bomp_loop"
            | "bhv_large_bomp_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0160);
                let amp = if matches!(fn_name, "bhv_small_bomp_loop" | "bhv_large_bomp_loop") {
                    180.0
                } else {
                    290.0
                };
                let desp = sins(sc.sub_timer) * amp;
                obj.pos.x = obj.home.x + desp * sins(obj.move_yaw);
                obj.pos.z = obj.home.z + desp * coss(obj.move_yaw);
                toco_script = true;
            }
            "bhv_ferris_wheel_platform_update" => {
                // `ferris_wheel.inc.c:52-70` + `ADD_INT(oFaceAngleRoll, 400)`: órbita circular de
                // radio 400 en el plano `parent_move_yaw = face_angle.y + 0x4000`.
                let slot = i16::from((obj.behavior_param >> 2) & 0x03);
                let ang0 = slot.wrapping_mul(0x4000);
                let move_yaw = obj.face_angle.y.wrapping_add(0x4000);
                sc.sub_timer = sc.sub_timer.wrapping_add(400);
                let ang = ang0.wrapping_add(sc.sub_timer);
                let dxz = 400.0 * (coss(ang) - coss(ang0));
                let dy = 400.0 * (sins(ang) - sins(ang0));
                obj.pos.x = obj.home.x + dxz * sins(move_yaw);
                obj.pos.y = obj.home.y + dy;
                obj.pos.z = obj.home.z + dxz * coss(move_yaw);
                toco_script = true;
            }
            "bhv_pyramid_elevator_loop" => {
                // `pyramid_elevator.inc.c:13-88` (`PLA-03`): espera a Mario en `y = home.y`,
                // tiembla 8 cuadros y desciende a `-10 u/frame` hasta `y = 128`.
                let dx = mario_pos.x - obj.pos.x;
                let dz = mario_pos.z - obj.pos.z;
                let mario_encima =
                    dx * dx + dz * dz < 260.0 * 260.0 && (mario_pos.y - obj.pos.y).abs() < 220.0;
                match sc.action {
                    0 => {
                        if mario_encima {
                            sc.action = 1;
                        }
                    }
                    1 => {
                        obj.pos.y = obj.home.y + sins((sc.timer as i16).wrapping_mul(0x2000)) * 2.0;
                        if sc.timer >= 8 {
                            obj.pos.y = obj.home.y;
                            sc.action = 2;
                        }
                    }
                    2 => {
                        obj.pos.y = (obj.pos.y - 10.0).max(128.0);
                        if obj.pos.y <= 128.0 {
                            sc.action = 3;
                        }
                    }
                    _ => {
                        obj.pos.y = 128.0;
                    }
                }
                toco_script = true;
            }
            "bhv_checkerboard_platform_loop" => {
                // `checkerboard_platform.inc.c:75-114` (`PLA-01`): 2 plataformas emparejadas que
                // suben/bajan `±10 u/frame` durante `behavior_param` cuadros y giran 180° en 64 cuadros.
                let travel = u16::from(if obj.behavior_param == 0 {
                    65
                } else {
                    obj.behavior_param
                });
                let rad_vel = if obj.bparam1() == 0 { 7.0 } else { 11.6 };
                let mut snap_pitch = false;
                if sc.action == 0 {
                    sc.action = if obj.anim_state == 0 { 1 } else { 3 };
                }
                match sc.action {
                    1 => {
                        sc.move_pitch = 0;
                        obj.angle_vel.x = 0;
                        obj.forward_vel = 0.0;
                        obj.pos.y += 10.0;
                        if sc.timer > travel {
                            sc.action = 2;
                        }
                    }
                    2 => {
                        obj.angle_vel.x = 512;
                        if sc.timer + 1 >= 64 {
                            sc.action = 3;
                            snap_pitch = true;
                        }
                    }
                    3 => {
                        sc.move_pitch = 0;
                        obj.angle_vel.x = 0;
                        obj.forward_vel = 0.0;
                        obj.pos.y -= 10.0;
                        if sc.timer > travel {
                            sc.action = 4;
                        }
                    }
                    _ => {
                        obj.angle_vel.x = -512;
                        // Abajo va plana todo el giro (`oCheckerBoardPlatformUnkF8 == 1`): solo
                        // arriba da la media vuelta.
                        snap_pitch = true;
                        if sc.timer + 1 >= 64 {
                            sc.action = 1;
                        }
                    }
                }
                let abs_av = obj.angle_vel.x.unsigned_abs() as i16;
                sc.move_pitch = sc.move_pitch.wrapping_add(abs_av);
                obj.face_angle.x = obj.face_angle.x.wrapping_add(abs_av);
                obj.face_angle.y = obj.move_yaw;
                if sc.move_pitch != 0 {
                    let sgn = if obj.angle_vel.x >= 0 { 1.0 } else { -1.0 };
                    let fvel = sgn * sins(sc.move_pitch) * rad_vel;
                    let vy = sgn * coss(sc.move_pitch) * rad_vel;
                    obj.pos.x += fvel * sins(obj.move_yaw);
                    obj.pos.z += fvel * coss(obj.move_yaw);
                    obj.pos.y += vy;
                }
                if snap_pitch {
                    obj.angle_vel.x = 0;
                    obj.face_angle.x &= !0x7FFF;
                }
                toco_script = true;
            }
            "bhv_wf_solid_tower_platform_loop"
            | "bhv_wf_sliding_tower_platform_loop"
            | "bhv_wf_elevator_tower_platform_loop" => {
                // `tower_platform.inc.c`: el grupo las crea cuando Mario pasa de 1000 por debajo de
                // su altura y las borra si baja. Aquí esperan escondidas en su sitio.
                let grupo_y = obj.home.y - 100.0 * f32::from(obj.behavior_param);
                if mario_pos.y < grupo_y - 1_000.0 {
                    obj.pos = obj.home;
                    obj.model = super::modelos::NONE;
                    obj.anim_state = 0xFF;
                    sc = EstadoScript::default();
                } else {
                    obj.anim_state = 0;
                    obj.model = 0x2D;
                    if fn_name == "bhv_wf_sliding_tower_platform_loop" {
                        // Sale y entra 3 unidades por cuadro durante 380 / 3 cuadros.
                        obj.forward_vel = if sc.action == 0 { -3.0 } else { 3.0 };
                        if sc.timer > 126 {
                            sc.action ^= 1;
                        }
                        obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
                        obj.pos.z += obj.forward_vel * coss(obj.move_yaw);
                    } else if fn_name == "bhv_wf_elevator_tower_platform_loop" {
                        obj.model = 0x2F;
                        match sc.action {
                            0 if mario_en_plataforma => sc.action = 1,
                            1 if sc.timer > 140 => sc.action = 2,
                            1 => obj.pos.y += 5.0,
                            2 if sc.timer > 60 => sc.action = 3,
                            3 if sc.timer > 140 => sc.action = 0,
                            3 => obj.pos.y -= 5.0,
                            _ => {}
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_ssl_moving_pyramid_wall_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0130);
                obj.pos.y = obj.home.y + sins(sc.sub_timer) * 260.0;
                toco_script = true;
            }
            "bhv_rr_cruiser_wing_loop" => {
                // `cruiser.inc.c`: aletean alrededor del giro con que las puso el nivel.
                if nueva {
                    sc.move_pitch = obj.face_angle.x;
                }
                let fase = (sc.timer as i16).wrapping_mul(0x400);
                let abre = (sins(fase) * 8_192.0) as i16;
                let abre = if obj.bparam2() == 0 { abre } else { -abre };
                obj.face_angle.y = obj.move_yaw.wrapping_add(abre);
                obj.face_angle.x = sc.move_pitch.wrapping_add((coss(fase) * 2_048.0) as i16);
                toco_script = true;
            }
            "bhv_spindel_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x01A0);
                obj.face_angle.x = obj.face_angle.x.wrapping_add(0x280);
                let desp = sins(sc.sub_timer) * 240.0;
                obj.pos.x = obj.home.x + desp * sins(obj.move_yaw);
                obj.pos.z = obj.home.z + desp * coss(obj.move_yaw);
                toco_script = true;
            }
            "bhv_rolling_log_loop" => {
                // `rolling_log.inc.c:9-91`: `bhvTTMRollingLog` y `bhvLLLRollingLog` permanecen quietos
                // hasta que Mario los pisa fuera del eje y regresan suavemente a `home` al bajarse.
                let is_ttm = obj.nombre_comportamiento() == Some("bhvTTMRollingLog");
                let (cx, cz, r_sq, init_yaw) = if is_ttm {
                    (3_970.0_f32, 3_654.0_f32, 271_037.0_f32, 8_810_i16)
                } else {
                    (5_120.0_f32, 6_016.0_f32, 1_048_576.0_f32, 0x3FFF_i16)
                };
                if sc.action == 0 {
                    sc.action = 1;
                    sc.prev_action = 1;
                    obj.move_yaw = init_yaw;
                    obj.face_angle.y = init_yaw;
                    obj.face_angle.x = 0;
                    obj.angle_vel.x = 0;
                }
                let prev_x = obj.pos.x;
                let prev_z = obj.pos.z;
                if mario_en_plataforma {
                    let sp24 = (mario_pos.z - obj.pos.z) * coss(obj.move_yaw.wrapping_neg())
                        - (mario_pos.x - obj.pos.x) * sins(obj.move_yaw.wrapping_neg());
                    if sp24 > 0.0 {
                        obj.angle_vel.x = (i32::from(obj.angle_vel.x) + 0x10).min(0x200) as i16;
                    } else {
                        obj.angle_vel.x = (i32::from(obj.angle_vel.x) - 0x10).max(-0x200) as i16;
                    }
                } else {
                    let cerca_home = (obj.pos.x - obj.home.x).abs() < 100.0
                        && (obj.pos.y - obj.home.y).abs() < 100.0
                        && (obj.pos.z - obj.home.z).abs() < 100.0;
                    if cerca_home {
                        if obj.angle_vel.x > 0 {
                            obj.angle_vel.x -= 0x10;
                        } else if obj.angle_vel.x < 0 {
                            obj.angle_vel.x += 0x10;
                        }
                        if obj.angle_vel.x.abs() < 0x10 {
                            obj.angle_vel.x = 0;
                        }
                    } else {
                        if obj.angle_vel.x > 0x100 {
                            obj.angle_vel.x -= 0x10;
                        } else if obj.angle_vel.x < 0x100 {
                            obj.angle_vel.x += 0x10;
                        }
                        if (0xF1..0x110).contains(&obj.angle_vel.x) {
                            obj.angle_vel.x = 0x100;
                        }
                    }
                }
                let fvel = (i32::from(obj.angle_vel.x) / 0x40) as f32;
                obj.vel.x = fvel * sins(obj.move_yaw);
                obj.vel.z = fvel * coss(obj.move_yaw);
                obj.pos.x += obj.vel.x;
                obj.pos.z += obj.vel.z;
                let dx = obj.pos.x - cx;
                let dz = obj.pos.z - cz;
                if dx * dx + dz * dz > r_sq {
                    obj.pos.x = prev_x;
                    obj.pos.z = prev_z;
                    obj.vel.x = 0.0;
                    obj.vel.z = 0.0;
                }
                obj.forward_vel = 0.0;
                obj.face_angle.x = obj.face_angle.x.wrapping_add(obj.angle_vel.x);
                toco_script = true;
            }
            "bhv_tox_box_loop" => {
                if sc.timer.is_multiple_of(20) {
                    obj.face_angle.x = obj.face_angle.x.wrapping_add(0x4000);
                    let dir = (((sc.timer / 20) & 3) as i16).wrapping_mul(0x4000);
                    obj.pos.x = obj.home.x + sins(dir) * 250.0;
                    obj.pos.z = obj.home.z + coss(dir) * 250.0;
                }
                toco_script = true;
            }
            "bhv_unagi_loop" => {
                bhv_unagi_loop(obj, &mut sc, mario_pos);
                toco_script = true;
            }
            "bhv_manta_ray_loop" => {
                // `manta_ray.inc.c:8-76` (`DDD` #5): trayectoria 3D exacta de 8 puntos `sMantaRayTraj`
                // a `10.0 u/frame`, escala `2.5` e inclinación lateral al virar.
                const TRAJ: [(f32, f32, f32); 8] = [
                    (-4_500.0, -1_380.0, -40.0),
                    (-4_120.0, -2_240.0, 740.0),
                    (-3_280.0, -3_080.0, 1_040.0),
                    (-2_240.0, -3_320.0, 720.0),
                    (-1_840.0, -3_140.0, -280.0),
                    (-2_320.0, -2_480.0, -1_100.0),
                    (-3_220.0, -1_600.0, -1_360.0),
                    (-4_180.0, -1_020.0, -1_040.0),
                ];
                obj.scale = [2.5, 2.5, 2.5];
                let wp_idx = (sc.anim_state as usize) & 7;
                let (wx, wy, wz) = TRAJ[wp_idx];
                let (dx, dy, dz) = (wx - obj.pos.x, wy - obj.pos.y, wz - obj.pos.z);
                if dx * dx + dy * dy + dz * dz < 180.0 * 180.0 {
                    sc.anim_state = ((wp_idx + 1) & 7) as u16;
                }
                let horiz = libm::sqrtf(dx * dx + dz * dz).max(1.0);
                let target_yaw = atan2s(dz, dx);
                let target_pitch = atan2s(horiz, -dy);
                obj.move_yaw = approach_yaw(obj.move_yaw, target_yaw, 0x80);
                sc.move_pitch = approach_yaw(sc.move_pitch, target_pitch, 0x80);
                if target_yaw != obj.move_yaw {
                    obj.face_angle.z = (i32::from(obj.face_angle.z) - 91).max(-5_461) as i16;
                } else {
                    obj.face_angle.z = (i32::from(obj.face_angle.z) + 91).min(5_461) as i16;
                }
                let cp = coss(sc.move_pitch);
                let sp = sins(sc.move_pitch);
                obj.forward_vel = 10.0;
                obj.pos.x += 10.0 * cp * sins(obj.move_yaw);
                obj.pos.y -= 10.0 * sp;
                obj.pos.z += 10.0 * cp * coss(obj.move_yaw);
                obj.face_angle.x = sc.move_pitch;
                obj.face_angle.y = obj.move_yaw;
                toco_script = true;
            }
            "bhv_klepto_update" => {
                // `klepto.inc.c:125-248` (`SSL 1`): planea suavemente a `~5..9 u/frame` alrededor de
                // `home` (`rad = 380`) y desciende en picado controlado hacia Mario dentro de `< 1 150 u`.
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0088);
                let d_m = mario_pos - obj.pos;
                let dist_m_sq = d_m.x * d_m.x + d_m.z * d_m.z;
                if dist_m_sq < 1_150.0 * 1_150.0 {
                    let yaw_m = atan2s(d_m.z, d_m.x);
                    obj.move_yaw = approach_yaw(obj.move_yaw, yaw_m, 0x220);
                    let spd = if dist_m_sq < 420.0 * 420.0 { 9.0 } else { 7.0 };
                    obj.pos.x += sins(obj.move_yaw) * spd;
                    obj.pos.z += coss(obj.move_yaw) * spd;
                    let floor_y = grid
                        .find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 120.0, obj.pos.z))
                        .map_or(0.0, |f| f.height);
                    let dive_wave = (sins(sc.sub_timer.wrapping_mul(2)) + 1.0) * 0.5;
                    let low_y = (mario_pos.y + 85.0).max(floor_y + 50.0);
                    let target_y = low_y + (obj.home.y - low_y) * dive_wave;
                    obj.pos.y += (target_y - obj.pos.y).clamp(-8.0, 8.0);
                } else {
                    let tx = obj.home.x + sins(sc.sub_timer) * 380.0;
                    let tz = obj.home.z + coss(sc.sub_timer) * 380.0;
                    let dx = tx - obj.pos.x;
                    let dz = tz - obj.pos.z;
                    let d_len = libm::sqrtf(dx * dx + dz * dz);
                    if d_len > 6.5 {
                        let k = 6.5 / d_len;
                        obj.pos.x += dx * k;
                        obj.pos.z += dz * k;
                    } else {
                        obj.pos.x = tx;
                        obj.pos.z = tz;
                    }
                    obj.pos.y += (obj.home.y - obj.pos.y).clamp(-6.0, 6.0);
                    obj.move_yaw = sc.sub_timer.wrapping_add(0x4000);
                }
                obj.face_angle.y = obj.move_yaw;
                toco_script = true;
            }
            "bhv_sushi_shark_loop"
            | "bhv_tweester_loop"
            | "bhv_bub_loop"
            | "bhv_fish_loop"
            | "bhv_bird_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x01C0);
                let rad = if fn_name == "bhv_sushi_shark_loop" {
                    680.0
                } else {
                    360.0
                };
                obj.pos.x = obj.home.x + sins(sc.sub_timer) * rad;
                obj.pos.z = obj.home.z + coss(sc.sub_timer) * rad;
                obj.move_yaw = sc.sub_timer.wrapping_add(0x4000);
                obj.face_angle.y = obj.move_yaw;
                toco_script = true;
            }
            "bhv_mr_i_loop" | "bhv_mr_i_body_loop" => {
                // `ES2-05`: `quests_120.rs` mide el giro real de Mario alrededor de Mr. I y orienta `face_angle.y`.
                toco_script = true;
            }
            "bhv_dorrie_update" => {
                // `dorrie.inc.c:18-168` (`HMC 1`): órbita circular `[1650..2300 u]` alrededor de
                // `home` (`fv -> 5` libre / `10` guiada por `sc.move_pitch`) y estado `sc.action == 2`
                // (`DORRIE_ACT_LOWER_HEAD`, malla `dorrie_seg6_collision_0600FBB8`) tras culada.
                obj.face_angle.x = 0;
                if sc.action == 2 {
                    obj.forward_vel = 0.0;
                    sc.sub_timer = 0;
                    obj.pos.y = obj.home.y - 17.0;
                    if !mario_en_plataforma && sc.timer > 150 {
                        sc.action = 0;
                    }
                } else {
                    let target_speed = if mario_en_plataforma { 10.0 } else { 5.0 };
                    if obj.forward_vel < target_speed {
                        obj.forward_vel = (obj.forward_vel + 0.5).min(target_speed);
                    } else if obj.forward_vel > target_speed {
                        obj.forward_vel = (obj.forward_vel - 0.5).max(target_speed);
                    }
                    let hx = obj.home.x - obj.pos.x;
                    let hz = obj.home.z - obj.pos.z;
                    let dist_home = libm::sqrtf(hx * hx + hz * hz);
                    let ang_home = atan2s(hz, hx);
                    let target_yaw = if mario_en_plataforma {
                        sc.move_pitch
                    } else {
                        let mut turn =
                            0x4000_i16.wrapping_sub(atan2s(2_000.0, dist_home - 2_000.0));
                        if obj.move_yaw.wrapping_sub(ang_home) < 0 {
                            turn = turn.wrapping_neg();
                        }
                        ang_home.wrapping_add(turn)
                    };
                    let desired_vel = target_yaw.wrapping_sub(obj.move_yaw) / 50;
                    if sc.sub_timer < desired_vel {
                        sc.sub_timer = (sc.sub_timer + 5).min(desired_vel);
                    } else if sc.sub_timer > desired_vel {
                        sc.sub_timer = (sc.sub_timer - 5).max(desired_vel);
                    }
                    obj.angle_vel.y = sc.sub_timer;
                    obj.move_yaw = obj.move_yaw.wrapping_add(sc.sub_timer);
                    obj.face_angle.y = obj.move_yaw;
                    if (b.flags & OBJ_FLAG_MOVE_XZ_USING_FVEL) == 0 {
                        obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
                        obj.pos.z += obj.forward_vel * coss(obj.move_yaw);
                    }
                    let nhx = obj.home.x - obj.pos.x;
                    let nhz = obj.home.z - obj.pos.z;
                    let nd = libm::sqrtf(nhx * nhx + nhz * nhz);
                    let nang = atan2s(nhz, nhx);
                    let neck_shift = 440.0 * coss(-0x26F4) * coss(obj.move_yaw.wrapping_sub(nang));
                    let min_d = 1_650.0 + neck_shift;
                    let max_d = 2_300.0 + neck_shift;
                    if nd < min_d || nd > max_d {
                        let cd = nd.clamp(min_d, max_d);
                        obj.pos.x = obj.home.x - cd * sins(nang);
                        obj.pos.z = obj.home.z - cd * coss(nang);
                    }
                    obj.pos.y = obj.home.y - if mario_en_plataforma { 17.0 } else { 0.0 };
                }
                toco_script = true;
            }
            "bhv_bowser_key_loop" => {
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x0500);
                if obj.pos.y > obj.home.y || obj.vel.y > 0.0 {
                    obj.vel.y -= 2.4;
                    obj.pos.y += obj.vel.y;
                    if obj.pos.y <= obj.home.y {
                        obj.pos.y = obj.home.y;
                        obj.vel.y = 0.0;
                    }
                }
                toco_script = true;
            }
            "bhv_eyerok_hand_loop" => {
                // `eyerok.inc.c` (`SSL 4`): aguarda en `home` mientras `sc.action == 0` (antes de
                // cerrar `DIALOG_117`); en combate (`sc.action >= 1`) ejecuta ciclo de 160 cuadros
                // con barrido lateral `x = home.x ± 224` + golpe frontal/descendente (`0..48`),
                // ventana de ojo abierto (`48..120`) y repliegue (`120..160`).
                if sc.action == 0 {
                    obj.anim_state = 0;
                    obj.pos = obj.home;
                } else {
                    if sc.anim_state == 0 && obj.bparam2() == 1 {
                        sc.anim_state = 80;
                    }
                    sc.anim_state = (sc.anim_state + 1) % 160;
                    let phase = sc.anim_state;
                    let side_sgn = if obj.bparam2() == 1 {
                        1.0_f32
                    } else {
                        -1.0_f32
                    };
                    if phase < 28 {
                        obj.anim_state = 0;
                        let t = f32::from(phase) / 28.0;
                        let sweep = sins(((i32::from(phase) * 0x8000) / 48) as i16);
                        obj.pos.x = obj.home.x + side_sgn * 224.0 * sweep;
                        obj.pos.y = obj.home.y + 120.0 * t;
                        obj.pos.z = obj.home.z + 220.0 * t;
                    } else if phase < 48 {
                        obj.anim_state = 0;
                        let t = f32::from(phase - 28) / 20.0;
                        let sweep = sins(((i32::from(phase) * 0x8000) / 48) as i16);
                        obj.pos.x = obj.home.x + side_sgn * 224.0 * sweep;
                        obj.pos.y = obj.home.y + 120.0 * (1.0 - t);
                        obj.pos.z = obj.home.z + 220.0 * (1.0 - t * 0.45);
                    } else if phase < 120 {
                        obj.anim_state = 1;
                        obj.pos.x += (obj.home.x - obj.pos.x).clamp(-16.0, 16.0);
                        obj.pos.y = obj.home.y;
                        obj.pos.z += (obj.home.z - obj.pos.z).clamp(-16.0, 16.0);
                    } else {
                        obj.anim_state = 0;
                        obj.pos.x += (obj.home.x - obj.pos.x).clamp(-16.0, 16.0);
                        obj.pos.y = obj.home.y;
                        obj.pos.z += (obj.home.z - obj.pos.z).clamp(-16.0, 16.0);
                    }
                }
                toco_script = true;
            }
            "bhv_racing_penguin_update" => {
                // `racing_penguin.inc.c:59-99`: durante la carrera (`sc.action == 2`) se desliza por
                // `ccm_seg7_trajectory_penguin_race` (`RACE_PATHS[2]`) a `60..76 u/frame` y marca
                // `sc.action = 3` al alcanzar la meta inferior.
                if sc.action == 2 {
                    let path = rm64_assets::behaviors::RACE_PATHS[2];
                    let wp_i = sc.anim_state as usize;
                    if let Some(&(flags, wx, wy, wz)) = path.get(wp_i) {
                        let target = Vec3f::new(f32::from(wx), f32::from(wy), f32::from(wz));
                        let d = target - obj.pos;
                        let dist = libm::sqrtf(d.x * d.x + d.y * d.y + d.z * d.z);
                        let min_spd = if (flags & 0xFF) >= 35 {
                            58.0_f32
                        } else {
                            66.0_f32
                        };
                        let lead = (obj.pos.y - mario_pos.y) * 0.03;
                        let speed = (min_spd + lead).clamp(56.0, 76.0);
                        if dist <= speed * 1.35 {
                            obj.pos = target;
                            if wp_i + 1 >= path.len() {
                                sc.action = 3;
                                obj.forward_vel = 0.0;
                            } else {
                                sc.anim_state = (wp_i + 1) as u16;
                            }
                        } else {
                            let inv = speed / dist.max(1.0);
                            obj.pos.x += d.x * inv;
                            obj.pos.y += d.y * inv;
                            obj.pos.z += d.z * inv;
                            obj.move_yaw = atan2s(d.z, d.x);
                            obj.face_angle.y = obj.move_yaw;
                        }
                    } else {
                        sc.action = 3;
                    }
                } else {
                    let d = mario_pos - obj.pos;
                    if d.x * d.x + d.z * d.z < 1_100.0 * 1_100.0 {
                        obj.face_angle.y = approach_yaw(obj.face_angle.y, atan2s(d.z, d.x), 0x220);
                    }
                }
                toco_script = true;
            }
            "bhv_sl_walking_penguin_loop" => {
                // `sl_walking_penguin.inc.c:41-120` (`SL 1`): caminata errática de 6 tramos hasta
                // `x < 300`, giro de 32 cuadros a `0x400/frame`, regreso a `12 u/frame` hasta
                // `x > 1700` y segundo giro de 32 cuadros.
                const STEPS: [(i16, f32); 6] = [
                    (60, 6.0),
                    (30, 0.0),
                    (30, 12.0),
                    (30, 0.0),
                    (30, -6.0),
                    (30, 0.0),
                ];
                obj.angle_vel.y = 0;
                match sc.action {
                    0 => {
                        if sc.timer == 0 {
                            sc.anim_state = 0;
                            sc.sub_timer = 0;
                        }
                        let cur = (sc.anim_state as usize).min(5);
                        if sc.sub_timer < STEPS[cur].0 {
                            sc.sub_timer += 1;
                        } else {
                            sc.sub_timer = 0;
                            sc.anim_state = ((cur + 1) % 6) as u16;
                        }
                        if obj.pos.x < 300.0 {
                            sc.action = 1;
                            obj.forward_vel = 0.0;
                        } else {
                            obj.forward_vel = STEPS[(sc.anim_state as usize).min(5)].1;
                        }
                    }
                    1 => {
                        obj.forward_vel = 0.0;
                        obj.angle_vel.y = 0x400;
                        obj.move_yaw = obj.move_yaw.wrapping_add(0x400);
                        if sc.timer >= 31 {
                            sc.action = 2;
                        }
                    }
                    2 => {
                        obj.forward_vel = 12.0;
                        if obj.pos.x > 1_700.0 {
                            sc.action = 3;
                        }
                    }
                    _ => {
                        obj.forward_vel = 0.0;
                        obj.angle_vel.y = 0x400;
                        obj.move_yaw = obj.move_yaw.wrapping_add(0x400);
                        if sc.timer >= 31 {
                            sc.action = 0;
                        }
                    }
                }
                obj.face_angle.y = obj.move_yaw;
                if (b.flags & OBJ_FLAG_MOVE_XZ_USING_FVEL) == 0 && obj.forward_vel != 0.0 {
                    obj.pos.x += obj.forward_vel * sins(obj.move_yaw);
                    obj.pos.z += obj.forward_vel * coss(obj.move_yaw);
                }
                if let Some(suelo) =
                    grid.find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 80.0, obj.pos.z))
                {
                    if (suelo.height - obj.pos.y).abs() < 100.0 {
                        obj.pos.y = suelo.height;
                    }
                }
                toco_script = true;
            }
            "bhv_bowling_ball_loop" => {
                // `bowling_ball.inc.c:48-174` (`TTM 1`, `BoB`, `THI`): sigue `BOWLING_BALL_PATHS[bp2]`
                // con `object_step`, acelera en pendiente hasta `70 u/f` y desaparece al final.
                let bp = usize::from(obj.bparam2()).min(4);
                let path = rm64_assets::behaviors::BOWLING_BALL_PATHS[bp];
                if path.len() < 2 {
                    obj.active = false;
                    return;
                }
                if sc.action == 0 {
                    obj.forward_vel = match bp {
                        0 | 2 => 20.0,
                        3 => 25.0,
                        _ => 10.0,
                    };
                    if bp == 4 {
                        obj.scale = [0.3, 0.3, 0.3];
                    }
                    sc.sub_timer = 0;
                    let (_, wx, wy, wz) = path[0];
                    obj.pos = Vec3f::new(f32::from(wx), f32::from(wy), f32::from(wz));
                    let (_, nx, _, nz) = path[1];
                    obj.move_yaw = atan2s(f32::from(nz - wz), f32::from(nx - wx));
                    obj.face_angle.y = obj.move_yaw;
                    sc.action = 1;
                } else {
                    let prev_wp = (sc.sub_timer.max(0) as usize).min(path.len() - 2);
                    let next_wp = prev_wp + 1;
                    let p0 = Vec3f::new(
                        f32::from(path[prev_wp].1),
                        f32::from(path[prev_wp].2),
                        f32::from(path[prev_wp].3),
                    );
                    let p1 = Vec3f::new(
                        f32::from(path[next_wp].1),
                        f32::from(path[next_wp].2),
                        f32::from(path[next_wp].3),
                    );
                    let seg = p1 - p0;
                    let rem = p1 - obj.pos;
                    if seg.x * rem.x + seg.y * rem.y + seg.z * rem.z <= 0.0 {
                        if next_wp + 1 >= path.len() {
                            obj.active = false;
                            return;
                        }
                        sc.sub_timer = next_wp as i16;
                    }
                    let cur_next = ((sc.sub_timer.max(0) as usize) + 1).min(path.len() - 1);
                    let tp = Vec3f::new(
                        f32::from(path[cur_next].1),
                        f32::from(path[cur_next].2),
                        f32::from(path[cur_next].3),
                    );
                    let target_yaw = atan2s(tp.z - obj.pos.z, tp.x - obj.pos.x);
                    obj.move_yaw = approach_yaw(obj.move_yaw, target_yaw, 0x400);
                    let mut st = super::step::ObjectStepState {
                        pos: obj.pos,
                        vel: obj.vel,
                        forward_vel: obj.forward_vel.min(70.0),
                        move_yaw: obj.move_yaw,
                        gravity: 5.5,
                        friction: 1.0,
                    };
                    let _ = super::step::full_step(&mut st, grid, agua_bajo_obj);
                    obj.pos = st.pos;
                    obj.vel = st.vel;
                    obj.forward_vel = st.forward_vel.clamp(10.0, 70.0);
                    obj.move_yaw = approach_yaw(st.move_yaw, target_yaw, 0x400);
                    obj.face_angle.y = obj.move_yaw;
                    obj.face_angle.x = obj
                        .face_angle
                        .x
                        .wrapping_add((obj.forward_vel * 96.0) as i16);
                }
                toco_script = true;
            }
            "bhv_monty_mole_update" => {
                // `monty_mole.inc.c` (`TTM 1`): emerge de un `bhvMontyMoleHole` libre (`sc.action == 1`),
                // mira a Mario durante `65` cuadros y vuelve a esconderse bajo tierra (`sc.action = 0`).
                if sc.action == 1 {
                    obj.model = 0x55; // `MODEL_MONTY_MOLE`
                    obj.anim_state = 0;
                    let target_y = obj.home.y + 26.0;
                    obj.pos.y = (obj.pos.y + 5.0).min(target_y);
                    let d = mario_pos - obj.pos;
                    obj.face_angle.y = approach_yaw(obj.face_angle.y, atan2s(d.z, d.x), 0x400);
                    obj.move_yaw = obj.face_angle.y;
                    if sc.timer > 65 {
                        sc.action = 2;
                    }
                } else if sc.action == 2 {
                    obj.pos.y -= 6.0;
                    if obj.pos.y <= obj.home.y - 20.0 {
                        obj.model = super::modelos::NONE;
                        obj.anim_state = 0xFF;
                        obj.pos.y = -8_191.0;
                        sc.action = 0;
                    }
                }
                toco_script = true;
            }
            "bhv_clam_loop"
            | "bhv_monty_mole_hole_update"
            | "bhv_mr_blizzard_update"
            | "bhv_pokey_update"
            | "bhv_spiny_update"
            | "bhv_moneybag_loop"
            | "bhv_moneybag_hidden_loop"
            | "bhv_enemy_lakitu_update"
            | "bhv_bubba_loop"
            | "bhv_bullet_bill_loop"
            | "bhv_free_bowling_ball_loop"
            | "bhv_bob_pit_bowling_ball_loop"
            | "bhv_big_boulder_loop"
            | "bhv_bouncing_fireball_loop"
            | "bhv_boo_loop"
            | "bhv_big_boo_loop"
            | "bhv_boo_in_castle_loop"
            | "bhv_boo_with_cage_loop"
            | "bhv_flying_bookend_loop"
            | "bhv_wiggler_update"
            | "bhv_wiggler_body_part_update"
            | "bhv_eyerok_boss_loop"
            | "bhv_small_penguin_loop"
            | "bhv_tuxies_mother_loop"
            | "bhv_ukiki_loop"
            | "bhv_yoshi_loop" => {
                let d = mario_pos - obj.pos;
                if d.x * d.x + d.z * d.z < 1_100.0 * 1_100.0 {
                    let yaw_to_mario = atan2s(d.z, d.x);
                    if matches!(
                        fn_name,
                        "bhv_boo_loop" | "bhv_big_boo_loop" | "bhv_boo_in_castle_loop"
                    ) {
                        sc.action = 1;
                    }
                    obj.face_angle.y = approach_yaw(obj.face_angle.y, yaw_to_mario, 0x220);
                }
                toco_script = true;
            }
            "bhv_grand_star_loop" | "bhv_water_level_diamond_loop" | "bhv_whirlpool_loop" => {
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x500);
                toco_script = true;
            }
            "bhv_manta_ray_water_ring_loop" => {
                // `water_ring.inc.c:89-103, 195-226`: el anillo de la mantarraya crece hasta `1.3`
                // y se desvanece tras `180` cuadros (o se expande `20` cuadros al atravesarlo).
                if sc.action == 1 {
                    let s = 1.3 + f32::from(sc.timer) * 0.2;
                    obj.scale = [s, s, s];
                    if sc.timer > 20 {
                        obj.active = false;
                        return;
                    }
                } else {
                    let avg = ((f32::from(sc.timer) / 50.0) * 1.3 + 0.1).min(1.3);
                    sc.sub_timer = sc.sub_timer.wrapping_add(0x1700);
                    let w = sins(sc.sub_timer);
                    obj.scale = [avg + w * 0.1, avg + w * 0.35, avg + w * 0.1];
                    if sc.timer > 210 {
                        obj.active = false;
                        return;
                    }
                }
                toco_script = true;
            }
            "bhv_jet_stream_water_ring_loop" => {
                // `water_ring.inc.c:105-145`: asciende `+10 u/frame`, gira `0x100` y crece de `0.5` a `3.5`.
                if sc.action == 1 {
                    let s = 1.8 + f32::from(sc.timer) * 0.2;
                    obj.scale = [s, s, s];
                    if sc.timer > 20 {
                        obj.active = false;
                        return;
                    }
                } else {
                    let avg = (f32::from(sc.timer) / 225.0) * 3.0 + 0.5;
                    sc.sub_timer = sc.sub_timer.wrapping_add(0x1700);
                    let w = sins(sc.sub_timer);
                    obj.scale = [avg + w * 0.1, avg + w * 0.35, avg + w * 0.1];
                    obj.pos.y += 10.0;
                    obj.face_angle.y = obj.face_angle.y.wrapping_add(0x100);
                    if sc.timer > 255 {
                        obj.active = false;
                        return;
                    }
                }
                toco_script = true;
            }
            "bhv_ukiki_cage_loop" => {
                // `ukiki_cage.inc.c:47-92`: espera a Ukiki (`action == 0`), gira 24 cuadros a
                // `0x800/frame` (`action == 1`), cae al fondo de la cascada (`action == 2`) y se
                // oculta al chocar con el suelo (`action == 3`) para que `quests_120` suelte la Estrella #2.
                match sc.action {
                    1 => {
                        obj.move_yaw = obj.move_yaw.wrapping_add(0x800);
                        obj.face_angle.y = obj.move_yaw;
                        if sc.timer >= 24 {
                            sc.action = 2;
                            obj.vel.y = 0.0;
                        }
                    }
                    2 => {
                        obj.move_yaw = obj.move_yaw.wrapping_add(0x800);
                        obj.face_angle.y = obj.move_yaw;
                        obj.vel.y = (obj.vel.y - 4.0).max(-75.0);
                        let ny = obj.pos.y + obj.vel.y;
                        let floor_y = grid
                            .find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 80.0, obj.pos.z))
                            .map_or(-1_295.0, |f| f.height);
                        if ny <= floor_y || ny <= -1_295.0 {
                            obj.pos.y = floor_y;
                            obj.vel.y = 0.0;
                            obj.model = super::modelos::NONE;
                            sc.action = 3;
                        } else {
                            obj.pos.y = ny;
                        }
                    }
                    _ => {}
                }
                toco_script = true;
            }
            "bhv_lll_bowser_puzzle_piece_loop" => {
                // `bowser_puzzle_piece.inc.c:15-275`: 14 piezas con tablas exactas `sPieceActions01..14`
                // de 26 pasos (`2` = reposo 24 cuadros; `3..6` = temblor vertical 20 cuadros + 4 cuadros
                // desplazando `±120 u` en X o Z).
                const PIECE_ACTIONS: [[u8; 26]; 14] = [
                    [
                        2, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 4,
                        2,
                    ],
                    [
                        2, 2, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 4, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 6, 2, 2, 5, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 4, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 5, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 6, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 4, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 4, 2, 2, 2, 2, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 2, 2, 2, 6, 2, 2, 2, 2, 2, 2, 5, 2, 2, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 5, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 6, 2, 2, 2, 2,
                        2,
                    ],
                    [2; 26],
                    [
                        2, 2, 2, 2, 2, 2, 2, 2, 4, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [
                        2, 2, 2, 2, 2, 2, 2, 5, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 6, 2, 2, 2, 2, 2, 2,
                        2,
                    ],
                    [2; 26],
                ];
                if mario_en_plataforma {
                    sc.sub_timer |= 1;
                }
                let p_idx = (obj.bparam2() as usize).min(13);
                if sc.action < 2 {
                    sc.anim_state = 0;
                    let a0 = PIECE_ACTIONS[p_idx][0];
                    sc.action = a0;
                    sc.prev_action = a0;
                    sc.timer = 0;
                }
                match sc.action {
                    3..=6 => {
                        if sc.timer < 20 {
                            obj.pos.y = if sc.timer % 2 == 1 {
                                obj.home.y
                            } else {
                                obj.home.y - 6.0
                            };
                        } else if sc.timer < 24 {
                            obj.pos.y = obj.home.y;
                            let (dx, dz) = match sc.action {
                                3 => (-120.0, 0.0),
                                4 => (120.0, 0.0),
                                5 => (0.0, -120.0),
                                _ => (0.0, 120.0),
                            };
                            obj.pos.x += dx;
                            obj.pos.z += dz;
                        }
                    }
                    _ => {
                        obj.pos.y = obj.home.y;
                    }
                }
                if sc.timer + 1 >= 24 {
                    let next_step = usize::from(sc.anim_state) + 1;
                    let wrapped = if next_step >= 26 {
                        sc.sub_timer |= 2;
                        0
                    } else {
                        next_step
                    };
                    sc.anim_state = wrapped as u16;
                    let next_act = PIECE_ACTIONS[p_idx][wrapped];
                    sc.action = next_act;
                    sc.prev_action = next_act;
                    // Se deja en `u16::MAX`? No: al final de `ejecutar_bucle_ext` `sc.timer` suma 1 si
                    // `sc.action == sc.prev_action`, así que cambiando `prev_action = 0` forzamos `timer = 0` exacto.
                    sc.prev_action = 0;
                }
                toco_script = true;
            }
            "bhv_controllable_platform_loop" => {
                // `controllable_platform.inc.c:159-228` (`HMC 2`): avanza `10 u/frame` según el
                // botón `bhvControllablePlatformSub` pisado (`1 = +Z, 2 = -Z, 3 = +X, 4 = -X`),
                // sacude `32` cuadros al chocar contra pared (`action == 5`) e invierte sentido.
                match sc.action {
                    1..=4 => {
                        let (vx, vz, probe_x, probe_z, opp) = match sc.action {
                            1 => (0.0, 10.0, obj.pos.x, obj.pos.z + 300.0, 2_i16),
                            2 => (0.0, -10.0, obj.pos.x, obj.pos.z - 300.0, 1),
                            3 => (10.0, 0.0, obj.pos.x + 300.0, obj.pos.z, 4),
                            _ => (-10.0, 0.0, obj.pos.x - 300.0, obj.pos.z, 3),
                        };
                        let walls = grid.find_wall_collisions(
                            Vec3f::new(probe_x, obj.pos.y, probe_z),
                            0.0,
                            50.0,
                        );
                        if walls.num_walls > 0 {
                            sc.sub_timer = opp;
                            sc.action = 5;
                        } else {
                            obj.pos.x += vx;
                            obj.pos.z += vz;
                            if (mario_pos - obj.pos).length_squared() > 420.0 * 420.0 {
                                sc.action = 0;
                            }
                        }
                    }
                    5 => {
                        let osc = (sins((sc.timer as i16).wrapping_mul(0x1000)) * 1_820.0) as i16;
                        if sc.sub_timer == 1 || sc.sub_timer == 2 {
                            obj.face_angle.x = osc;
                        } else {
                            obj.face_angle.z = osc;
                        }
                        obj.pos.y =
                            obj.home.y + sins((sc.timer as i16).wrapping_mul(0x2000)) * 20.0;
                        if sc.timer >= 32 {
                            obj.face_angle.x = 0;
                            obj.face_angle.z = 0;
                            obj.pos.y = obj.home.y;
                            sc.action = sc.sub_timer.clamp(0, 4) as u8;
                        }
                    }
                    _ => {
                        obj.face_angle.x /= 2;
                        obj.face_angle.z /= 2;
                        obj.pos.y = obj.home.y;
                    }
                }
                if sc.action <= 4 && mario_en_plataforma {
                    let dx = (mario_pos.x - obj.pos.x).clamp(-260.0, 260.0) as i16;
                    let dz = (mario_pos.z - obj.pos.z).clamp(-260.0, 260.0) as i16;
                    obj.face_angle.x = dz.saturating_mul(4);
                    obj.face_angle.z = (-dx).saturating_mul(4);
                }
                toco_script = true;
            }
            "bhv_1up_hidden_loop" | "bhv_1up_hidden_in_pole_loop" => {
                // `mushroom_1up.inc.c:228-322`: invisible en `action 0` hasta alcanzar el cupo de
                // disparadores (`sc.sub_timer >= bparam2`), emerge `37` cuadros (`action 3`) y se
                // mueve huyendo (`bhvHidden1Up`) o persiguiendo a Mario (`bhvHidden1UpInPole`).
                let needed = i16::from(obj.bparam2().max(1));
                let in_pole = fn_name == "bhv_1up_hidden_in_pole_loop";
                match sc.action {
                    0 => {
                        obj.model = super::modelos::NONE;
                        obj.anim_state = 0xFF;
                        if sc.sub_timer >= needed {
                            obj.model = 0xD4; // `MODEL_1UP`
                            obj.anim_state = 0;
                            obj.vel.y = 40.0;
                            sc.move_pitch = -0x4000;
                            sc.action = 3;
                        }
                    }
                    3 => {
                        if sc.timer < 5 {
                            obj.pos.y += 12.0;
                        } else {
                            sc.move_pitch = sc.move_pitch.wrapping_sub(0x1000);
                            obj.pos.y += coss(sc.move_pitch) * 6.0;
                        }
                        if sc.timer >= 37 {
                            obj.forward_vel = if in_pole { 10.0 } else { 8.0 };
                            sc.action = 1;
                        }
                    }
                    1 => {
                        let d = mario_pos - obj.pos;
                        if in_pole {
                            let target_y = mario_pos.y + 120.0;
                            let ym = atan2s(d.z, d.x);
                            obj.move_yaw = approach_yaw(obj.move_yaw, ym, 0x1000);
                            obj.pos.x += sins(obj.move_yaw) * 10.0;
                            obj.pos.z += coss(obj.move_yaw) * 10.0;
                            obj.pos.y += (target_y - obj.pos.y).clamp(-10.0, 10.0);
                        } else {
                            obj.move_yaw = atan2s(-d.z, -d.x);
                            obj.forward_vel = 8.0;
                            let ch = super::pasos::object_step(obj, grid, (30.0, 60.0), 3.0, 1.0);
                            if ch.pared || d.length_squared() > 3_000.0 * 3_000.0 {
                                sc.action = 2;
                            }
                        }
                    }
                    _ => {
                        obj.model = if (sc.timer & 1) == 0 {
                            0xD4
                        } else {
                            super::modelos::NONE
                        };
                        if sc.timer > 30 {
                            obj.active = false;
                            return;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_1up_hidden_in_pole_spawner_loop" => {
                if sc.action == 0 && (mario_pos - obj.pos).length_squared() < 700.0 * 700.0 {
                    sc.action = 1;
                }
                toco_script = true;
            }
            "bhv_hidden_star_loop" => {
                // `hidden_star.inc.c:16-31`: pasa a `action 1` al reunir los 5 secretos.
                if sc.action == 0 && sc.sub_timer >= 5 {
                    sc.action = 1;
                }
                toco_script = true;
            }
            "bhv_water_bomb_spawner_update" => {
                // `water_bomb.inc.c:29-62`: radio `50 * bparam2 + 200`, cuenta atrás `sub_timer`.
                let radius = 50.0 * f32::from(obj.bparam2()) + 200.0;
                let dx = mario_pos.x - obj.pos.x;
                let dz = mario_pos.z - obj.pos.z;
                if dx * dx + dz * dz < radius * radius && mario_pos.y - obj.pos.y < 1_000.0 {
                    if sc.sub_timer > 0 {
                        sc.sub_timer -= 1;
                    } else {
                        sc.action = 1;
                        sc.sub_timer = 45;
                    }
                }
                toco_script = true;
            }
            "bhv_water_bomb_update" => {
                // `water_bomb.inc.c:90-170`: cae desde `+2 000 u`, bota hasta 3 veces hacia Mario y estalla.
                if sc.action == 0 {
                    obj.vel.y = -40.0;
                    sc.sub_timer = 0;
                    sc.action = 1;
                } else {
                    let ch = super::pasos::object_step(obj, grid, (80.0, 50.0), 3.0, 0.96);
                    if obj.pos.y <= agua_bajo_obj || sc.sub_timer >= 3 {
                        obj.active = false;
                        return;
                    }
                    if ch.suelo {
                        sc.sub_timer += 1;
                        if sc.sub_timer >= 3 {
                            obj.active = false;
                            return;
                        }
                        let d = mario_pos - obj.pos;
                        obj.move_yaw = atan2s(d.z, d.x);
                        obj.forward_vel = 10.0;
                        obj.vel.y = (34.0 - f32::from(sc.sub_timer) * 8.0).max(14.0);
                        obj.scale = [1.25, 0.72, 1.25];
                    } else {
                        obj.scale = [1.0, 1.0, 1.0];
                    }
                }
                toco_script = true;
            }
            "bhv_camera_lakitu_update" => {
                // `camera_lakitu.inc.c:139-177`: oculto salvo el reflejo del espejo del Castillo (`bparam2 == 1`).
                if obj.bparam2() == 1 {
                    let val = 4_331.53 - mario_pos.x;
                    if (1_700.0..=4_331.53).contains(&mario_pos.x) && val >= 0.0 {
                        obj.model = 0x66;
                        obj.anim_state = 0;
                        obj.pos.x = 4_331.53 + val;
                        obj.pos.y = mario_pos.y + 180.0;
                        obj.pos.z = mario_pos.z - 260.0;
                        obj.face_angle.y = -0x4000;
                    } else {
                        obj.model = super::modelos::NONE;
                        obj.anim_state = 0xFF;
                    }
                } else {
                    obj.model = super::modelos::NONE;
                    obj.anim_state = 0xFF;
                }
                toco_script = true;
            }
            "bhv_play_music_track_when_touched_loop" => {
                // `music_touch.inc.c:3-10`: marca `sc.action = 1` al acercarse Mario `< 200 u`.
                if sc.action == 0 && (mario_pos - obj.pos).length_squared() < 200.0 * 200.0 {
                    sc.action = 1;
                }
                toco_script = true;
            }
            "bhv_snow_mound_spawn_loop" => {
                // `snow_mound.inc.c:26-46`: emite olas de nieve en `t ∈ {64, 128, 192, 224, 256}`.
                sc.sub_timer = 0;
                if (mario_pos - obj.pos).length_squared() <= 6_000.0 * 6_000.0
                    && obj.pos.y + 1_000.0 >= mario_pos.y
                {
                    if matches!(sc.timer, 64 | 128 | 192 | 224) {
                        sc.sub_timer = 1;
                    } else if sc.timer >= 256 {
                        sc.sub_timer = 2;
                        sc.prev_action = sc.action.wrapping_add(1);
                    }
                } else if sc.timer >= 256 {
                    sc.prev_action = sc.action.wrapping_add(1);
                }
                toco_script = true;
            }
            "bhv_sliding_snow_mound_loop" => {
                // `snow_mound.inc.c:3-24`: avanza `-40 u/frame` en X durante `118` cuadros y se hunde.
                if sc.action == 0 {
                    obj.pos.x -= 40.0;
                    if sc.timer > 117 {
                        sc.action = 1;
                    }
                } else {
                    obj.pos.x -= 5.0;
                    obj.pos.y -= 10.0;
                    obj.pos.z = obj.home.z - 2.0;
                    if sc.timer > 50 {
                        obj.active = false;
                        return;
                    }
                }
                toco_script = true;
            }
            "bhv_flame_moving_forward_growing_loop" => {
                // Llama escupida por `bhvFirePiranhaPlant` (`20 u/frame`, caduca a los `55` cuadros).
                obj.pos.x += 20.0 * sins(obj.move_yaw);
                obj.pos.z += 20.0 * coss(obj.move_yaw);
                if let Some(f) = grid.find_floor(Vec3f::new(obj.pos.x, obj.pos.y + 60.0, obj.pos.z))
                {
                    obj.pos.y = (obj.pos.y - 4.0).max(f.height + 12.0);
                }
                if sc.timer > 55 {
                    obj.active = false;
                    return;
                }
                toco_script = true;
            }
            "bhv_goomba_triplet_spawner_update"
            | "bhv_water_mist_2_loop"
            | "bhv_water_mist_loop"
            | "bhv_controllable_platform_sub_loop"
            | "bhv_bowsers_sub_loop"
            | "bhv_jet_stream_loop"
            | "bhv_jet_stream_ring_spawner_loop"
            | "bhv_bub_spawner_loop"
            | "bhv_fish_spawner_loop"
            | "bhv_tank_fish_group_loop"
            | "bhv_big_boulder_generator_loop"
            | "bhv_generic_bowling_ball_spawner_loop"
            | "bhv_thi_bowling_ball_spawner_loop"
            | "bhv_koopa_shell_loop"
            | "bhv_koopa_shell_underwater_loop"
            | "bhv_sl_snowman_wind_loop"
            | "bhv_hoot_loop"
            | "bhv_snowmans_bottom_loop"
            | "bhv_snowmans_head_loop"
            | "bhv_snowmans_body_checkpoint_loop"
            | "bhv_ukiki_cage_star_loop"
            | "bhv_haunted_bookshelf_loop"
            | "bhv_haunted_bookshelf_manager_loop"
            | "bhv_merry_go_round_boo_manager_loop"
            | "bhv_book_switch_loop"
            | "bhv_bookend_spawn_loop"
            | "bhv_treasure_chest_bottom_loop"
            | "bhv_treasure_chest_top_loop"
            | "bhv_treasure_chest_jrb_loop"
            | "bhv_treasure_chest_ddd_loop"
            | "bhv_treasure_chest_ship_loop"
            | "bhv_pyramid_top_loop"
            | "bhv_pyramid_pillar_touch_detector_loop"
            | "bhv_water_level_pillar_loop"
            | "bhv_init_changing_water_level_loop"
            | "bhv_moat_grills_loop"
            | "bhv_lll_bowser_puzzle_loop"
            | "bhv_lll_drawbridge_loop"
            | "bhv_lll_drawbridge_spawner_loop"
            | "bhv_wf_breakable_wall_loop"
            | "bhv_tower_platform_group_loop"
            | "bhv_tower_door_loop"
            | "bhv_kickable_board_loop"
            | "bhv_tumbling_bridge_loop"
            | "bhv_tumbling_bridge_platform_loop"
            | "bhv_orange_number_loop"
            | "bhv_normal_cap_loop"
            | "bhv_wing_vanish_cap_loop"
            | "bhv_metal_cap_loop"
            | "bhv_birds_sound_loop"
            | "bhv_waterfall_sound_loop"
            | "bhv_sand_sound_loop"
            | "bhv_volcano_sound_loop"
            | "bhv_volcano_flames_loop"
            | "bhv_volcano_trap_loop"
            | "bhv_chain_chomp_gate_update"
            | "bhv_koopa_race_endpoint_update"
            | "bhv_penguin_race_finish_line_update"
            | "bhv_penguin_race_shortcut_check_update"
            | "bhv_thi_huge_island_top_loop"
            | "bhv_thi_tiny_island_top_loop"
            | "bhv_castle_floor_trap_loop"
            | "bhv_floor_trap_in_castle_loop"
            | "bhv_sunken_ship_part_loop"
            | "bhv_ship_part_3_loop"
            | "bhv_openable_cage_door_loop"
            | "bhv_openable_grill_loop"
            | "bhv_purple_switch_loop"
            | "bhv_animates_on_floor_switch_press_loop"
            | "bhv_bbh_tilting_trap_platform_loop"
            | "bhv_boo_staircase"
            | "bhv_coffin_spawner_loop"
            | "bhv_coffin_loop"
            | "bhv_giant_pole_loop"
            | "bhv_ddd_warp_loop"
            | "bhv_static_checkered_platform_loop"
            | "bhv_squishable_platform_loop"
            | "bhv_1up_hidden_trigger_loop"
            | "bhv_1up_hidden_in_pole_trigger_loop"
            | "bhv_water_bomb_shadow_update"
            | "bhv_scuttlebug_spawn_loop"
            | "bhv_beta_fish_splash_spawner_loop"
            | "bhv_ccm_touched_star_spawn_loop"
            | "bhv_cloud_update"
            | "bhv_fish_group_loop"
            | "bhv_intro_scene_loop" => {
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

/// Plataforma activada de ida y vuelta (`activated_bf_plat.inc.c:1-147`, `#2` `PLA-02`):
/// ascensor gris de `BitFS` (`-1279 -> +259`) y plataforma flecha de `BitS` (`4 850 u`).
fn bhv_activated_back_and_forth_platform_update(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    mario_pos: Vec3f,
    mario_en_plataforma: bool,
) {
    let p16 = ((obj.bhv_params >> 16) & 0xFFFF) as u16;
    let platform_type = ((p16 & 0x0300) >> 8) as u8;
    let mut max_offset = (i32::from(p16 & 0x007F) * 50) as i16;
    if platform_type == 2 {
        max_offset = (max_offset - 12).max(0);
    }
    let vertical = (p16 & 0x0080) != 0;
    let flip_rot: i16 = if platform_type == 0 {
        -0x8000_i32 as i16
    } else {
        0
    };

    // `sc.sub_timer` = velocidad firmada (`-10`, `0`, `+10`);
    // `sc.move_pitch` = desplazamiento `0..=max_offset`;
    // `sc.anim_state` = cuenta atrás `0..=20`.
    let vel_y_dip = if mario_en_plataforma { -6.0 } else { 6.0 };
    if sc.sub_timer != 0 {
        if sc.anim_state != 0 {
            sc.anim_state -= 1;
        } else {
            let mut next_off = sc.move_pitch.saturating_add(sc.sub_timer);
            let clamped = if next_off < 0 {
                next_off = 0;
                true
            } else if next_off > max_offset {
                next_off = max_offset;
                true
            } else {
                false
            };
            sc.move_pitch = next_off;
            let dist_sq = (mario_pos - obj.pos).length_squared();
            if clamped || (sc.sub_timer > 0 && dist_sq > 3_000.0 * 3_000.0) {
                sc.anim_state = 20;
                if mario_en_plataforma || sc.sub_timer > 0 {
                    sc.sub_timer = -sc.sub_timer;
                } else {
                    sc.sub_timer = 0;
                }
                obj.face_angle.y = obj.face_angle.y.wrapping_add(flip_rot);
            }
        }
    } else {
        if mario_en_plataforma {
            sc.sub_timer = 10;
        }
        sc.anim_state = 20;
    }

    let off = f32::from(sc.move_pitch);
    if vertical {
        obj.pos.y = obj.home.y + off;
    } else {
        obj.pos.y = (obj.pos.y + vel_y_dip).clamp(obj.home.y - 20.0, obj.home.y);
        a_distancia_de_casa(obj, -off);
    }
}

/// Plataforma deslizante de `BitDW`, `BitFS`, `BitS` y `RR` (`sliding_platform_2.inc.c:1-53`, `PLB-04`).
fn bhv_sliding_plat_2_loop(obj: &mut GameObject, sc: &mut EstadoScript) {
    let p16 = ((obj.bhv_params >> 16) & 0xFFFF) as u16;
    let col_idx = ((p16 & 0x0380) >> 7) as u8;
    let path_len = (i32::from(p16 & 0x003F) * 50) as i16;
    let vertical = matches!(col_idx, 5 | 6);
    if sc.action == 0 {
        sc.action = 1;
        if !vertical && (p16 & 0x0040) != 0 {
            obj.move_yaw = obj.move_yaw.wrapping_add(-0x8000_i32 as i16);
        }
        sc.move_pitch = if vertical { 10 } else { 15 };
    }
    if path_len > 0 && sc.timer > 10 {
        let mut next_d = sc.sub_timer.saturating_add(sc.move_pitch);
        if next_d < -path_len || next_d > 0 {
            next_d = next_d.clamp(-path_len, 0);
            sc.move_pitch = -sc.move_pitch;
            sc.timer = 0;
        }
        sc.sub_timer = next_d;
    }
    let dist = f32::from(sc.sub_timer);
    if vertical {
        let dir = if (p16 & 0x0040) != 0 { -1.0 } else { 1.0 };
        obj.pos.y = obj.home.y + dist * dir;
    } else {
        a_distancia_de_casa(obj, dist);
    }
}

/// `obj_set_dist_from_home` (`obj_behaviors_2.c:112-115`): aquí el coseno va en X y el seno en Z,
/// al revés que en el resto del juego.
fn a_distancia_de_casa(obj: &mut GameObject, dist: f32) {
    obj.pos.x = obj.home.x + dist * coss(obj.move_yaw);
    obj.pos.z = obj.home.z + dist * sins(obj.move_yaw);
}

/// Plataformas sobre raíles, teleférico de `CCM`, rejilla de `BitFS` y alfombras de `RR`
/// (`platform_on_track.inc.c:36-310` y `platform_on_track_update_pos_or_spawn_ball`).
///
/// `sc.sub_timer` = punto anterior de la ruta; `sc.anim_state` = marca del punto que se acaba de
/// pasar (`FIN`, `PAUSA` o el número del punto).
fn bhv_platform_on_track_update(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    mario_pos: Vec3f,
    mario_en_plataforma: bool,
) {
    const FIN: u16 = 0xFFFF;
    const PAUSA: u16 = 3;
    let p16 = ((obj.bhv_params >> 16) & 0xFFFF) as u16;
    let tipo = ((p16 & 0x0070) >> 4) as u8;
    let teleferico = tipo == 1;
    let vuelve_al_inicio = (p16 & 0x0100) != 0;
    let no_desaparece = (p16 & 0x0200) != 0;
    let no_gira = (p16 & 0x0400) != 0;
    let se_inclina = (p16 & 0x0800) != 0;

    let Some(&ruta) =
        rm64_assets::behaviors::PLATFORM_ON_TRACK_PATHS.get(usize::from(p16 & 0x000F))
    else {
        return;
    };
    if ruta.len() < 2 {
        return;
    }
    let punto = |i: usize| {
        let (_, x, y, z) = ruta[i];
        Vec3f::new(f32::from(x), f32::from(y), f32::from(z))
    };
    // Sin Mario encima, las que desaparecen esperan 150, parpadean y vuelven al principio.
    let sin_mario = |sc: &mut EstadoScript| {
        if mario_en_plataforma {
            sc.timer = 0;
        } else if !no_desaparece && sc.timer >= 233 {
            sc.action = 0;
        }
    };

    match sc.action {
        0 => {
            // `bhv_platform_on_track_init` guarda el rumbo de nacimiento en el parámetro del objeto
            // para devolvérselo al reiniciar. Aquí va en los 16 bits bajos, que esta plataforma no usa;
            // el `| 1` (una 65.536ª parte de vuelta) distingue «guardado» de «rumbo cero».
            if obj.bhv_params & 0xFFFF == 0 {
                obj.bhv_params |= u32::from(obj.face_angle.y as u16 | 1);
            }
            obj.pos = punto(0);
            obj.face_angle.y = obj.bhv_params as u16 as i16;
            if !teleferico {
                obj.face_angle.z = 0;
            }
            obj.forward_vel = 0.0;
            obj.angle_vel = rm64_math::Vec3s::ZERO;
            sc.sub_timer = 0;
            sc.anim_state = 0;
            if !teleferico {
                sc.move_pitch = 0;
            }
            sc.action = 1;
        }
        1 => {
            if mario_en_plataforma {
                if sc.timer > 20 {
                    sc.action = 2;
                }
            } else {
                sc.timer = 0;
            }
        }
        2 => {
            if sc.anim_state == FIN && !vuelve_al_inicio {
                sc.action = 4;
            } else {
                if sc.anim_state != 0 && teleferico {
                    if sc.anim_state == FIN || sc.anim_state == PAUSA {
                        obj.forward_vel = 0.0;
                        sc.action = if sc.anim_state == FIN { 0 } else { 3 };
                    }
                } else if teleferico {
                    obj.forward_vel = (obj.forward_vel + 0.1).min(10.0);
                } else {
                    obj.forward_vel = 10.0;
                }

                // Avanza `forward_vel` a lo largo de la ruta.
                let antes = obj.pos;
                let inicial = (sc.sub_timer.max(0) as usize).min(ruta.len() - 1);
                let mut previo;
                let mut siguiente = inicial;
                let mut queda = obj.forward_vel;
                let mut pos = obj.pos;
                let mut marca = 0_u16;
                let mut parada = false;
                let (mut d, mut dist);
                loop {
                    previo = siguiente;
                    siguiente += 1;
                    if siguiente >= ruta.len() {
                        marca = FIN;
                        if vuelve_al_inicio {
                            siguiente = 0;
                        } else {
                            // Aquí se queda quieta un fotograma y luego cae con la velocidad que
                            // llevaba. `home` ya no hace falta y la guarda.
                            parada = true;
                            obj.home = obj.vel;
                            break;
                        }
                    }
                    d = punto(siguiente) - pos;
                    dist = libm::sqrtf(d.x * d.x + d.y * d.y + d.z * d.z).max(0.001);
                    queda -= dist;
                    pos = pos + d;
                    if queda <= 0.0 {
                        let k = queda / dist;
                        pos = Vec3f::new(pos.x + d.x * k, pos.y + d.y * k, pos.z + d.z * k);
                        break;
                    }
                }
                if !parada {
                    if previo != inicial {
                        if marca == 0 {
                            marca = ruta[inicial].0 as u16;
                        }
                        sc.sub_timer = previo as i16;
                    }
                    obj.pos = pos;
                }
                sc.anim_state = marca;

                let v = if parada { obj.vel } else { obj.pos - antes };
                let pitch = atan2s(libm::sqrtf(v.x * v.x + v.z * v.z), -v.y);
                obj.move_yaw = atan2s(v.z, v.x);
                if !no_gira {
                    let meta = obj.move_yaw.wrapping_add(0x4000);
                    let paso =
                        (i32::from(meta.wrapping_sub(obj.face_angle.y)).abs() / 20).clamp(100, 500);
                    let antes = obj.face_angle.y;
                    obj.face_angle.y = approach_yaw(antes, meta, paso);
                    obj.angle_vel.y = obj.face_angle.y.wrapping_sub(antes);
                }
                if se_inclina {
                    let paso = (i32::from(pitch.wrapping_sub(obj.face_angle.z)).abs() / 20)
                        .clamp(100, 500);
                    let antes = obj.face_angle.z;
                    obj.face_angle.z = approach_yaw(antes, pitch, paso);
                    obj.angle_vel.z = obj.face_angle.z.wrapping_sub(antes);
                }
            }
            sin_mario(sc);
        }
        3 => {
            if sc.timer > 20 {
                sc.action = 2;
            }
        }
        _ => {
            // `cur_obj_move_using_vel_and_gravity`: gravedad 1 y sin tope de velocidad.
            if obj.pos.y > -12_000.0 {
                obj.home.y -= 1.0;
                obj.pos = obj.pos + obj.home;
            }
            sin_mario(sc);
        }
    }

    if teleferico {
        // Se inclina hacia Mario y contra la marcha (`platform_on_track_rock_ski_lift`).
        // `move_pitch`: velocidad del balanceo, en medias unidades.
        let mut vel = f32::from(sc.move_pitch) / 2.0;
        obj.face_angle.z = obj.face_angle.z.wrapping_add(vel as i16);
        let meta = if mario_en_plataforma {
            let dx = mario_pos.x - obj.pos.x;
            let dz = mario_pos.z - obj.pos.z;
            let lejos = libm::sqrtf(dx * dx + dz * dz);
            let hacia = atan2s(dz, dx).wrapping_sub(obj.face_angle.y);
            (obj.forward_vel * sins(obj.move_yaw) * -50.0) as i32
                + (lejos * sins(hacia) * -4.0) as i32
        } else {
            0
        };
        let inicio = i32::from(obj.face_angle.z);
        let valor = inicio + vel as i32;
        let lento = vel > -5.0 && vel < 5.0;
        if valor == meta || ((valor - meta) * (inicio - meta) < 0 && lento) {
            obj.face_angle.z = meta as i16;
            vel = 0.0;
        } else {
            obj.face_angle.z = valor as i16;
            let mut acel = if valor >= meta { -6.0 } else { 6.0 };
            if vel * acel < 0.0 {
                acel *= 1.5;
            }
            vel = (vel + acel).clamp(-100.0, 100.0);
        }
        sc.move_pitch = (vel * 2.0) as i16;
    } else if tipo == 0 && (sc.move_pitch != 0 || mario_en_plataforma) {
        // La alfombra se hunde un poco la primera vez que Mario la pisa: baja 7,5 y va frenando
        // hasta quedarse quieta (`move_pitch` de 1 a 16).
        sc.move_pitch = (sc.move_pitch + 1).min(16);
        obj.pos.y += f32::from(sc.move_pitch - 16) / 2.0;
    }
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

/// Equivalente a `bhv_unagi_loop` (`src/game/behaviors/unagi.inc.c:15-171`, `#17` `ES1-04`):
/// - `bparam2 != 1` (anguila del barco, Acto 1 en tronera `action 0` o Actos 3–6 nadando `action 1`):
///   recorre `UNAGI_PATHS[0]` (`jrb_seg7_trajectory_unagi_1`) a `10 u/frame`.
/// - `bparam2 == 1` (anguila de la cueva, Acto 2, con estrella en la cola): nace en `(8270, -3130, 1846)`
///   con rumbo `285°` (`-13653`), lanza la cabeza `24` frames a `30 u/frame` (`anim 5`) + frenado `-4 u/frame`
///   hasta `(7480, -3130, 2058)` cuando Mario se acerca a `< 1 000 u` del `subobjeto +3` (`+900 u`),
///   espera `140` frames (`anim 0`) y, si Mario sigue a `< 1 000 u`, pasa a `action 4` nadando fuera
///   por `UNAGI_PATHS[1]` (`jrb_seg7_trajectory_unagi_2`) y exponiendo la cola (`subobjeto -4`, `-1 200 u`).
fn bhv_unagi_loop(obj: &mut GameObject, sc: &mut EstadoScript, mario_pos: Vec3f) {
    const JRB_CAVE_UNAGI_HOME_YAW: i16 = ((285_i32 * 0x10000) / 360) as i16; // `-13653` (`jrb/script.c:32`)

    let cave_eel = obj.bparam2() == 1;
    let path_idx = usize::from(cave_eel);
    let Some(&pts) = rm64_assets::behaviors::UNAGI_PATHS.get(path_idx) else {
        return;
    };
    if pts.len() < 2 {
        return;
    }

    let head_dist_sq = {
        let pitch = obj.face_angle.x;
        let yaw = obj.face_angle.y;
        let val04_y = 900.0_f32;
        let head_y = obj.pos.y - val04_y * sins(pitch) * 1.13;
        let val04_xz = coss(pitch / 2) * val04_y;
        let head = Vec3f::new(
            obj.pos.x + val04_xz * sins(yaw),
            head_y,
            obj.pos.z + val04_xz * coss(yaw),
        );
        if (mario_pos - obj.pos).length_squared() < 3_000.0 * 3_000.0 {
            (mario_pos - head).length_squared()
        } else {
            99_999.0 * 99_999.0
        }
    };

    if !cave_eel {
        if sc.action == 0 {
            // `unagi_act_0` (`unagi.inc.c:33-42`): en el barco hundido del Acto 1 espera que Mario se
            // acerque a `< 700 u` de la cabeza (`sub_timer = 1`) y luego se aleje `> 4 500 u`.
            if head_dist_sq < 700.0 * 700.0 {
                sc.sub_timer = 1;
            } else if sc.sub_timer != 0
                && (mario_pos - obj.pos).length_squared() > 4_500.0 * 4_500.0
            {
                obj.pos = Vec3f::new(
                    f32::from(pts[0].1),
                    f32::from(pts[0].2),
                    f32::from(pts[0].3),
                );
                sc.sub_timer = 0;
                sc.move_pitch = obj.face_angle.x;
                sc.action = 1;
            }
            return;
        }
        avanzar_anguila_por_ruta(obj, sc, pts, false);
        return;
    }

    match sc.action {
        0 => {
            sc.sub_timer = 0;
            sc.move_pitch = 0;
            sc.anim_state = 0;
            sc.action = 3;
        }
        2 => {
            // `unagi_act_2` (`unagi.inc.c:76-90`): reinicia en `home` con `f4 = -800` y cae a `act_3`.
            obj.pos = obj.home;
            obj.move_yaw = JRB_CAVE_UNAGI_HOME_YAW;
            obj.face_angle = rm64_math::Vec3s::new(0, JRB_CAVE_UNAGI_HOME_YAW, 0);
            obj.forward_vel = 0.0;
            obj.vel = Vec3f::ZERO;
            sc.move_pitch = -800;
            sc.sub_timer = 0;
            sc.anim_state = 0;
            sc.action = 3;
            unagi_cave_act_3(obj, sc, head_dist_sq);
        }
        3 => {
            unagi_cave_act_3(obj, sc, head_dist_sq);
        }
        _ => {
            if avanzar_anguila_por_ruta(obj, sc, pts, true) {
                sc.action = 2;
            }
        }
    }
}

/// `unagi_act_3` (`unagi.inc.c:92-140`):
/// `sc.move_pitch` = `oUnagiUnkF4` (`-800..=818`), `sc.sub_timer` = `oUnagiUnkF8` (`-50..=30`),
/// `sc.anim_state`: `0` = reposo, `1..=24` = `anim 5` (`unk110 = 30`), `25..=164` = `anim 0`
/// (`unk110 = 0`, en `x ≈ 7 480`), `165` = `anim 4` retracción (`unk110 = -50`).
fn unagi_cave_act_3(obj: &mut GameObject, sc: &mut EstadoScript, head_dist_sq: f32) {
    if sc.move_pitch < 0 {
        sc.move_pitch = (sc.move_pitch + 10).min(0);
    } else {
        let mut target_f8: i16 = 0;
        if sc.move_pitch == 0 && sc.anim_state == 0 {
            if sc.timer > 60 && head_dist_sq < 1_000.0 * 1_000.0 {
                sc.sub_timer = 30;
                target_f8 = 30;
                sc.anim_state = 1;
            }
        } else if (1..=24).contains(&sc.anim_state) {
            if sc.anim_state == 24 {
                target_f8 = 0;
                sc.anim_state = 25;
            } else {
                target_f8 = 30;
                sc.anim_state += 1;
            }
        } else if (25..=164).contains(&sc.anim_state) {
            target_f8 = 0;
            if sc.anim_state == 164 {
                if head_dist_sq < 1_000.0 * 1_000.0 {
                    obj.forward_vel = f32::from(sc.sub_timer).max(0.0);
                    sc.sub_timer = 0;
                    sc.move_pitch = 0;
                    sc.anim_state = 0;
                    sc.action = 4;
                    return;
                }
                target_f8 = -50;
                sc.anim_state = 165;
            } else {
                sc.anim_state += 1;
            }
        } else {
            target_f8 = -50;
        }

        if sc.sub_timer < target_f8 {
            sc.sub_timer = (sc.sub_timer + 4).min(target_f8);
        } else if sc.sub_timer > target_f8 {
            sc.sub_timer = (sc.sub_timer - 4).max(target_f8);
        }

        sc.move_pitch = sc.move_pitch.saturating_add(sc.sub_timer);
        if sc.move_pitch <= 0 && sc.anim_state != 0 {
            sc.move_pitch = 0;
            sc.sub_timer = 0;
            sc.anim_state = 0;
            sc.timer = 0;
        }
    }

    let f4 = f32::from(sc.move_pitch);
    obj.face_angle.x = 0;
    obj.face_angle.y = obj.move_yaw;
    obj.pos.x = obj.home.x + f4 * sins(obj.move_yaw);
    obj.pos.y = obj.home.y;
    obj.pos.z = obj.home.z + f4 * coss(obj.move_yaw);
}

/// `unagi_act_1_4` + `cur_obj_follow_path` (`unagi.inc.c:44-74`, `object_helpers.c:1981-2029`).
fn avanzar_anguila_por_ruta(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    pts: &[rm64_assets::behaviors::WaypointRow],
    one_shot: bool,
) -> bool {
    let mut prev_wp = (sc.sub_timer.max(0) as usize).min(pts.len() - 2);
    if pts[prev_wp].0 < 0 {
        prev_wp = 0;
    }
    let target_wp = if pts[prev_wp + 1].0 >= 0 {
        prev_wp + 1
    } else {
        0
    };

    let prev_pos = Vec3f::new(
        f32::from(pts[prev_wp].1),
        f32::from(pts[prev_wp].2),
        f32::from(pts[prev_wp].3),
    );
    let target_pos = Vec3f::new(
        f32::from(pts[target_wp].1),
        f32::from(pts[target_wp].2),
        f32::from(pts[target_wp].3),
    );
    let prev_to_next = target_pos - prev_pos;
    let obj_to_next = target_pos - obj.pos;
    let obj_to_next_xz = libm::sqrtf(obj_to_next.x * obj_to_next.x + obj_to_next.z * obj_to_next.z);
    let target_yaw = atan2s(obj_to_next.z, obj_to_next.x);
    let target_pitch = atan2s(obj_to_next_xz, -obj_to_next.y);

    let mut reached_end = false;
    if prev_to_next.x * obj_to_next.x
        + prev_to_next.y * obj_to_next.y
        + prev_to_next.z * obj_to_next.z
        <= 0.0
    {
        prev_wp = target_wp;
        if one_shot && (target_wp + 1 >= pts.len() || pts[target_wp + 1].0 < 0) {
            reached_end = true;
        }
    }
    sc.sub_timer = prev_wp as i16;

    // `unagi.inc.c:45-53`: en el tramo final de regreso a la cueva (`prev_wp >= 7`), impulsa a `40.0`.
    if one_shot && prev_wp >= 7 && sc.anim_state < 31 {
        sc.anim_state += 1;
        if sc.anim_state == 30 {
            obj.forward_vel = 40.0;
        }
    }

    sc.move_pitch = approach_yaw(sc.move_pitch, target_pitch, 50);
    obj.face_angle.x = sc.move_pitch;
    obj.move_yaw = approach_yaw(obj.move_yaw, target_yaw, 120);
    obj.face_angle.y = obj.move_yaw;

    if obj.forward_vel < 10.0 {
        obj.forward_vel = (obj.forward_vel + 0.2).min(10.0);
    } else if obj.forward_vel > 10.0 {
        obj.forward_vel = (obj.forward_vel - 0.2).max(10.0);
    }

    let speed = obj.forward_vel;
    let cp = coss(obj.face_angle.x);
    obj.pos.x += speed * cp * sins(obj.move_yaw);
    obj.pos.y -= speed * sins(obj.face_angle.x);
    obj.pos.z += speed * cp * coss(obj.move_yaw);

    reached_end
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
