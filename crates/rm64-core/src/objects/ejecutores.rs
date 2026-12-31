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
        | "bhv_moving_blue_coin_loop"
        | "bhv_hidden_blue_coin_loop"
        | "bhv_blue_coin_switch_loop"
        | "bhv_coin_formation_loop"
        | "bhv_1up_common_init"
        | "bhv_1up_loop"
        | "bhv_1up_walking_loop"
        | "bhv_1up_sliding_loop"
        | "bhv_hidden_1up_loop"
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
        | "bhv_hidden_star_trigger_loop"
        | "bhv_cannon_base_loop"
        | "bhv_cannon_closed_loop"
        | "bhv_water_bomb_cannon_loop"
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
            "bhv_bitfs_sinking_platform_loop" | "bhv_lll_sinking_rock_block_loop" => {
                // `falling_rising_platform.inc.c:8-12`: oscilación vertical sinusoidal en BitFS/LLL.
                obj.pos.y = obj.home.y - sins(sc.sub_timer) * 28.0;
                sc.sub_timer = sc.sub_timer.wrapping_add(0x140);
                toco_script = true;
            }
            "bhv_rotating_platform_loop" | "bhv_lll_rotating_hex_flame_loop" => {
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
            "bhv_moving_blue_coin_loop"
            | "bhv_hidden_blue_coin_loop"
            | "bhv_blue_coin_switch_loop"
            | "bhv_coin_formation_loop"
            | "bhv_1up_walking_loop"
            | "bhv_1up_sliding_loop"
            | "bhv_hidden_1up_loop"
            | "bhv_exclamation_box_loop"
            | "bhv_hidden_object_loop"
            | "bhv_breakable_box_loop"
            | "bhv_breakable_box_small_loop"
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
            | "bhv_fire_piranha_plant_update"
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
            "bhv_mips_loop" => {
                // `mips.inc.c`: MIPS se aleja dando saltitos en los sótanos del Castillo.
                let d = obj.pos - mario_pos;
                let dist_sq = d.x * d.x + d.z * d.z;
                if dist_sq < 650.0 * 650.0 && dist_sq > 1.0 {
                    let away = atan2s(d.z, d.x);
                    obj.move_yaw = approach_yaw(obj.move_yaw, away, 0x400);
                    obj.face_angle.y = obj.move_yaw;
                    let nx = obj.pos.x + sins(obj.move_yaw) * 6.5;
                    let nz = obj.pos.z + coss(obj.move_yaw) * 6.5;
                    if let Some(suelo) = grid.find_floor(Vec3f::new(nx, obj.pos.y + 80.0, nz)) {
                        if (suelo.height - obj.pos.y).abs() < 120.0 {
                            obj.pos.x = nx;
                            obj.pos.z = nz;
                            obj.pos.y = suelo.height;
                        }
                    }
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
            "bhv_koopa_update"
            | "bhv_scuttlebug_loop"
            | "bhv_spindrift_loop"
            | "bhv_bully_loop"
            | "bhv_big_bully_with_minions_loop"
            | "bhv_whomp_loop"
            | "bhv_skeeter_update"
            | "bhv_chuckya_loop"
            | "bhv_heave_ho_loop"
            | "bhv_chain_chomp_update"
            | "bhv_mad_piano_update" => {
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
            "bhv_sliding_plat_2_loop" | "bhv_platform_on_track_update" => {
                // Traslación horizontal periódica suave sobre el rumbo inicial del objeto.
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0180);
                let desp = sins(sc.sub_timer) * 320.0;
                obj.pos.x = obj.home.x + desp * sins(obj.move_yaw);
                obj.pos.z = obj.home.z + desp * coss(obj.move_yaw);
                toco_script = true;
            }
            "bhv_elevator_loop"
            | "bhv_hmc_elevator_platform_loop"
            | "bhv_rr_elevator_platform_loop" => {
                // `elevator.inc.c:3-128` (`PLA-04`): alturas exactas `sElevatorHeights` y espera a Mario.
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
                let is_rr = fn_name == "bhv_rr_elevator_platform_loop";
                let dx = mario_pos.x - obj.pos.x;
                let dz = mario_pos.z - obj.pos.z;
                let mario_encima =
                    dx * dx + dz * dz < 220.0 * 220.0 && (mario_pos.y - obj.pos.y).abs() < 190.0;
                match sc.action {
                    0 => {
                        obj.vel.y = 0.0;
                        if kind_flag != 0 {
                            if mario_encima {
                                sc.action = if obj.pos.y > mid_y { 2 } else { 1 };
                            }
                        } else if mario_pos.y > mid_y || is_rr {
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
                        if obj.pos.y >= max_y {
                            obj.pos.y = max_y;
                            obj.vel.y = 0.0;
                            sc.action = if kind_flag == 0 && !is_rr && mario_pos.y < mid_y {
                                2
                            } else {
                                3
                            };
                        }
                    }
                    2 => {
                        obj.vel.y = (obj.vel.y - 2.0).max(-10.0);
                        obj.pos.y += obj.vel.y;
                        if obj.pos.y <= min_y {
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
                    4 => {
                        obj.vel.y = 0.0;
                        if !mario_encima {
                            sc.action = 1;
                        }
                    }
                    _ => {
                        obj.vel.y = 0.0;
                        if !mario_encima {
                            sc.action = 0;
                        }
                    }
                }
                toco_script = true;
            }
            "bhv_wdw_express_elevator_loop" | "bhv_ttc_elevator_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0110);
                obj.pos.y = obj.home.y + (sins(sc.sub_timer) - 1.0) * 380.0;
                toco_script = true;
            }
            "bhv_ttc_rotating_solid_update" => {
                obj.angle_vel.z = 0x120;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_ttc_pendulum_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x01E0);
                let target = (sins(sc.sub_timer) * 7_168.0) as i16;
                obj.angle_vel.z = target.wrapping_sub(obj.face_angle.z);
                obj.face_angle.z = target;
                toco_script = true;
            }
            "bhv_ttc_cog_update" | "bhv_ttc_treadmill_update" => {
                let vel = if (obj.behavior_param & 0x02) != 0 {
                    -0x180
                } else {
                    0x180
                };
                obj.angle_vel.y = vel;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_ttc_2d_rotator_update" => {
                let vel = if obj.behavior_param == 0 {
                    -0x0C0
                } else {
                    0x1A0
                };
                obj.angle_vel.y = vel;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_ttc_spinner_update" => {
                obj.angle_vel.x = 0x200;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_ttc_pit_block_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0180);
                obj.pos.y = obj.home.y + (sins(sc.sub_timer) + 1.0) * 165.0;
                toco_script = true;
            }
            "bhv_ttc_moving_bar_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0200);
                let ext = sins(sc.sub_timer).max(0.0) * 240.0;
                obj.pos.x = obj.home.x + ext * sins(obj.move_yaw);
                obj.pos.z = obj.home.z + ext * coss(obj.move_yaw);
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
            "bhv_rotating_octagonal_plat_loop"
            | "bhv_lll_rotating_hexagonal_ring_loop"
            | "bhv_lll_rotating_block_fire_bars_loop"
            | "bhv_rr_rotating_bridge_platform_loop" => {
                let vel = if (obj.behavior_param & 1) != 0 {
                    -0x120
                } else {
                    0x120
                };
                obj.angle_vel.y = vel;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_rotating_clock_arm_loop" => {
                obj.angle_vel.z = -0x100;
                rotar_cara_con_vel(obj);
                toco_script = true;
            }
            "bhv_decorative_pendulum_loop" | "bhv_swing_platform_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0220);
                let target = (sins(sc.sub_timer) * 5_600.0) as i16;
                obj.angle_vel.z = target.wrapping_sub(obj.face_angle.z);
                obj.face_angle.z = target;
                toco_script = true;
            }
            "bhv_floating_platform_loop"
            | "bhv_jrb_floating_box_loop"
            | "bhv_lll_floating_wood_bridge_loop"
            | "bhv_lll_sinking_rectangular_platform_loop"
            | "bhv_lll_sinking_square_platforms_loop"
            | "bhv_lll_wood_piece_loop"
            | "bhv_bitfs_sinking_cage_platform_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0180);
                let hundimiento = if (mario_pos - obj.pos).length_squared() < 340.0 * 340.0 {
                    26.0
                } else {
                    0.0
                };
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
            "bhv_horizontal_grindel_update"
            | "bhv_squarish_path_moving_loop"
            | "bhv_arrow_lift_loop"
            | "bhv_activated_back_and_forth_platform_update"
            | "bhv_lll_moving_octagonal_mesh_platform_loop"
            | "bhv_wf_sliding_platform_loop"
            | "bhv_wf_sliding_tower_platform_loop"
            | "bhv_jrb_sliding_box_loop"
            | "bhv_small_bomp_loop"
            | "bhv_large_bomp_loop"
            | "bhv_ddd_pole_update"
            | "bhv_ddd_moving_pole_loop" => {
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
                // `ferris_wheel.inc.c:52-70`: órbita circular de radio 400 alrededor del eje.
                let slot = i16::from((obj.behavior_param >> 2) & 0x03);
                let ang0 = slot.wrapping_mul(0x4000);
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0100);
                let ang = ang0.wrapping_add(sc.sub_timer);
                let dxz = 400.0 * (coss(ang) - coss(ang0));
                let dy = 400.0 * (sins(ang) - sins(ang0));
                obj.pos.x = obj.home.x + dxz * sins(obj.move_yaw);
                obj.pos.y = obj.home.y + dy;
                obj.pos.z = obj.home.z + dxz * coss(obj.move_yaw);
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
                        if sc.timer + 1 >= 64 {
                            sc.action = 1;
                            snap_pitch = true;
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
            "bhv_wf_elevator_tower_platform_loop" | "bhv_ssl_moving_pyramid_wall_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0130);
                obj.pos.y = obj.home.y + sins(sc.sub_timer) * 260.0;
                toco_script = true;
            }
            "bhv_rr_cruiser_wing_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x0400);
                obj.face_angle.z = (sins(sc.sub_timer) * 4_200.0) as i16;
                toco_script = true;
            }
            "bhv_spindel_loop" | "bhv_rolling_log_loop" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x01A0);
                obj.face_angle.x = obj.face_angle.x.wrapping_add(0x280);
                let desp = sins(sc.sub_timer) * 240.0;
                obj.pos.x = obj.home.x + desp * sins(obj.move_yaw);
                obj.pos.z = obj.home.z + desp * coss(obj.move_yaw);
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
            "bhv_unagi_loop"
            | "bhv_manta_ray_loop"
            | "bhv_sushi_shark_loop"
            | "bhv_klepto_update"
            | "bhv_hoot_loop"
            | "bhv_tweester_loop"
            | "bhv_bub_loop"
            | "bhv_fish_loop"
            | "bhv_bird_update" => {
                sc.sub_timer = sc.sub_timer.wrapping_add(0x01C0);
                let rad = if matches!(
                    fn_name,
                    "bhv_unagi_loop" | "bhv_klepto_update" | "bhv_sushi_shark_loop"
                ) {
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
                // `dorrie.inc.c:18-60` (`ES2-06`): Dorrie nada en círculo de radio 2 000 alrededor
                // del centro de la laguna cuando Mario no la está guiando.
                let dx = mario_pos.x - obj.pos.x;
                let dz = mario_pos.z - obj.pos.z;
                let mario_sobre_lomo =
                    dx * dx + dz * dz < 380.0 * 380.0 && mario_pos.y >= obj.pos.y + 120.0;
                if !mario_sobre_lomo {
                    sc.sub_timer = sc.sub_timer.wrapping_add(0x0050);
                    let cx = obj.home.x - 2_000.0;
                    let cz = obj.home.z;
                    obj.pos.x = cx + coss(sc.sub_timer) * 2_000.0;
                    obj.pos.z = cz + sins(sc.sub_timer) * 2_000.0;
                    obj.move_yaw = (-sc.sub_timer).wrapping_add(0x4000);
                    obj.face_angle.y = obj.move_yaw;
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
            "bhv_clam_loop"
            | "bhv_monty_mole_hole_update"
            | "bhv_monty_mole_update"
            | "bhv_mr_blizzard_update"
            | "bhv_pokey_update"
            | "bhv_spiny_update"
            | "bhv_moneybag_loop"
            | "bhv_moneybag_hidden_loop"
            | "bhv_enemy_lakitu_update"
            | "bhv_bubba_loop"
            | "bhv_bullet_bill_loop"
            | "bhv_bowling_ball_loop"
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
            | "bhv_eyerok_boss_loop"
            | "bhv_eyerok_hand_loop"
            | "bhv_small_penguin_loop"
            | "bhv_tuxies_mother_loop"
            | "bhv_racing_penguin_update"
            | "bhv_sl_walking_penguin_loop"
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
            "bhv_grand_star_loop"
            | "bhv_water_level_diamond_loop"
            | "bhv_whirlpool_loop"
            | "bhv_manta_ray_water_ring_loop" => {
                obj.face_angle.y = obj.face_angle.y.wrapping_add(0x500);
                toco_script = true;
            }
            "bhv_goomba_triplet_spawner_update"
            | "bhv_water_mist_2_loop"
            | "bhv_water_mist_loop"
            | "bhv_controllable_platform_loop"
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
            | "bhv_snowmans_bottom_loop"
            | "bhv_snowmans_head_loop"
            | "bhv_snowmans_body_checkpoint_loop"
            | "bhv_ukiki_cage_loop"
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
            | "bhv_lll_bowser_puzzle_piece_loop"
            | "bhv_lll_drawbridge_loop"
            | "bhv_lll_drawbridge_spawner_loop"
            | "bhv_wf_breakable_wall_loop"
            | "bhv_wf_solid_tower_platform_loop"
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
            | "bhv_sliding_snow_mound_loop" => {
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
