//! Evaluador jerárquico en tiempo real del banco completo de 526 animaciones de *Super Mario 64*
//! (`src/game/rendering_graph_node.c:geo_process_animated_part` + `src/game/mario_misc.c`).
//!
//! Evalúa directamente desde Flash XIP (`0` bytes en montón, `0` bytes estáticos en SRAM):
//! - Los 209 slots de `MarioAnimID` (`assets/anims/anim_*.inc.c`) al fotograma exacto `mario.anim.frame`.
//! - Todas las tablas `actors/*/anims/table.inc.c` para enemigos, jefes, NPCs y objetos articulados.
//! - Los ganchos procedurales de `mario_misc.c`: inclinación de torso al correr/girar, rotación de
//!   cabeza, parpadeo autónomo de ojos (`gMarioBlinkAnimation`), gorra puesta/quitada/en mano,
//!   manos cerradas/abiertas/victoria, alas batientes de `MARIO_WING_CAP`, cromo `CHROME_METAL` de
//!   *Metal Mario* y translucidez `TRANSLUCENT_ALPHA` de *Vanish Mario*.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    draw_flags, skel_flags, AnimClipDef, AssetArchive, DrawCmd, DrawList, Layer, MaterialRef,
    MeshRef, SkeletonModel, SkeletonNode, MODEL_LEVEL_GLOBAL,
};
use rm64_math::{coss, sins, Mat4, Vec3f, Vec3s};

use crate::mario::{actions, animation::ids as anim_ids, caps::CapState, MarioState};
use crate::objects::{GameObject, ObjectState};

/// Tope estático de nodos por esqueleto (`mario_geo_body` usa ~78; media de actores ~34).
const MAX_SKEL_NODES: usize = 128;

/// Banderas `ANIM_FLAG_*` de `include/types.h` (`rendering_graph_node.c:613-623`).
const ANIM_FLAG_HOR_TRANS: i16 = 1 << 3;
const ANIM_FLAG_VERT_TRANS: i16 = 1 << 4;
const ANIM_FLAG_DISABLED: i16 = 1 << 5;
const ANIM_FLAG_NO_TRANS: i16 = 1 << 6;

/// Tabla oficial de parpadeo `gMarioBlinkAnimation[7]` (`src/game/mario_misc.c:67`).
const MARIO_BLINK_CYCLE: [u8; 7] = [1, 2, 1, 0, 1, 2, 1];

#[derive(Clone, Copy, PartialEq, Eq)]
enum AnimRootType {
    None,
    FullTranslation,
    VerticalTranslation,
    LateralTranslation,
    NoTranslation,
}

/// Parámetros visuales procedurales de Mario para el frame actual (`struct MarioBodyState`).
#[derive(Clone, Copy, Debug, Default)]
pub struct MarioVisualParams {
    /// Si la Gorra Alada está activa (muestra y bate las alas de la gorra).
    pub wing_cap: bool,
    /// Si la Gorra Metálica está activa (`CHROME_METAL`).
    pub metal_cap: bool,
    /// Si la Gorra Invisible o parpadeo de daño hacen translúcido el cuerpo (`TRANSLUCENT_ALPHA`).
    pub vanish_translucent: bool,
    /// Cabeceo adicional de la cabeza en modo vista `C-Up` o lectura (`s16`).
    pub head_pitch: i16,
    /// Giro horizontal adicional de la cabeza (`s16`).
    pub head_yaw: i16,
}

impl MarioVisualParams {
    /// Construye los modificadores visuales a partir de [`MarioState`] y [`CapState`].
    #[must_use]
    pub fn from_mario_and_caps(mario: &MarioState, caps: Option<&CapState>) -> Self {
        let wing_cap = caps.map_or(
            mario.action == actions::ACT_FLYING,
            CapState::is_wing_active,
        );
        let metal_cap = mario.metal_cap || caps.is_some_and(CapState::is_metal_active);
        let vanish_cap = caps.is_some_and(CapState::is_vanish_active);
        let damage_blink = mario.invinc_timer > 0 && (mario.invinc_timer & 2) != 0;
        Self {
            wing_cap,
            metal_cap,
            vanish_translucent: vanish_cap || damage_blink,
            head_pitch: 0,
            head_yaw: 0,
        }
    }
}

/// Evalúa y emite todos los huesos visibles de Mario en tiempo real desde `BlobHeader v4`.
///
/// Devuelve `Some(comandos_emitidos)` si `assets.bin` contiene el esqueleto `mario_geo` y su clip,
/// o `None` para que el llamador caiga al respaldo de poses pre-horneadas.
pub fn try_push_mario_realtime(
    archive: &AssetArchive<'_>,
    mario: &MarioState,
    visual: MarioVisualParams,
    frame_counter: u32,
    current_room: u8,
    list: &mut DrawList,
) -> Option<usize> {
    let skel = archive.skeleton_model(MODEL_LEVEL_GLOBAL, 0x01)?;
    let nodes = archive.skeleton_nodes(skel)?;
    if nodes.is_empty() || nodes.len() > MAX_SKEL_NODES {
        return None;
    }

    let anim_id = effective_mario_anim_id(mario);
    let anim_frame = effective_mario_anim_frame(mario, frame_counter);
    let clip = archive
        .mario_anim_clip(anim_id)
        .filter(|c| c.bone_count > 0)
        .or_else(|| archive.mario_anim_clip(anim_ids::FIRST_PERSON))?;

    let indices = archive.anim_indices()?;
    let values = archive.anim_values()?;

    // Selectores `GEO_SWITCH_CASE` de `mario_misc.c`.
    let cap_case: u8 = u8::from(!mario.cap_on_head || mario.cap_in_hand);
    let eye_case: u8 = compute_mario_eye_case(mario, frame_counter);
    let (left_hand_case, right_hand_case) = compute_mario_hand_cases(mario, visual.wing_cap);

    // Inclinación procedural del torso al correr, derrapar o deslizarse (`geo_mario_tilt_torso`).
    let (torso_pitch, torso_roll) = compute_mario_torso_tilt(mario);

    // Aleteo de las alas de la gorra (`geo_mario_rotate_wing_cap_wings`).
    let wing_flutter = mario.action == actions::ACT_FLYING || mario.vel.y > 2.0;
    let wing_rot_x = if !wing_flutter {
        ((coss(((frame_counter & 0xF) << 12) as i16) + 1.0) * 4_096.0) as i16
    } else {
        ((coss(((frame_counter & 7) << 13) as i16) + 1.0) * 6_144.0) as i16
    };

    let mut extra_flags = 0_u8;
    if visual.metal_cap {
        extra_flags |= draw_flags::CHROME_METAL;
    }
    if visual.vanish_translucent {
        extra_flags |= draw_flags::TRANSLUCENT_ALPHA;
    }

    let root_rot = Vec3s::new(
        mario.face_angle.1 .0,
        mario.face_angle.0 .0,
        mario.face_angle.2 .0,
    );
    let world_root = Mat4::rotate_zxy_and_translate(mario.pos, root_rot);

    let hooks = EvalHooks {
        is_mario: true,
        wing_cap_active: visual.wing_cap,
        cap_case,
        eye_case,
        left_hand_case,
        right_hand_case,
        actor_case: 0,
        torso_rot: Vec3s::new(torso_pitch, 0, torso_roll),
        head_rot: Vec3s::new(visual.head_pitch, visual.head_yaw, 0),
        wing_rot_x,
        force_billboard: false,
        extra_flags,
        room: u16::from(current_room),
    };

    Some(evaluate_skeleton_into_drawlist(
        skel,
        nodes,
        clip,
        indices,
        values,
        anim_frame,
        &world_root,
        &hooks,
        list,
    ))
}

/// Evalúa y emite un actor, enemigo, jefe o NPC animado en tiempo real desde `BlobHeader v4`.
#[allow(clippy::too_many_arguments)]
pub fn try_push_actor_realtime(
    archive: &AssetArchive<'_>,
    nivel: u8,
    obj: &GameObject,
    obj_ord: usize,
    frame_counter: u32,
    current_room: u8,
    list: &mut DrawList,
) -> Option<usize> {
    if obj.model <= 0x01 {
        return None;
    }
    let skel = archive
        .skeleton_model(nivel, obj.model)
        .or_else(|| archive.skeleton_model(MODEL_LEVEL_GLOBAL, obj.model))?;
    if skel.anim_count == 0 {
        return None;
    }
    let nodes = archive.skeleton_nodes(skel)?;
    if nodes.is_empty() || nodes.len() > MAX_SKEL_NODES {
        return None;
    }

    let (clip_idx, speed_div) = select_actor_clip_and_speed(obj, skel.anim_count);
    let clip = archive
        .actor_anim_clip(skel, clip_idx)
        .filter(|c| c.bone_count > 0)
        .or_else(|| archive.actor_anim_clip(skel, 0))?;

    let indices = archive.anim_indices()?;
    let values = archive.anim_values()?;

    let loop_span = (i32::from(clip.loop_end) - i32::from(clip.loop_start)).max(1) as u32;
    let phase = (frame_counter / speed_div).wrapping_add((obj_ord as u32).wrapping_mul(3));
    let anim_frame = clip
        .loop_start
        .saturating_add((phase % loop_span) as i16)
        .max(0);

    let world_root = Mat4::rotate_zxy_and_translate(obj.pos, obj.face_angle);
    // Fantasmas Boo cuando se encogen/ocultan se renderizan translúcidos.
    let mut extra_flags = 0_u8;
    if matches!(obj.model, 0x56) && matches!(obj.state, ObjectState::Script(ref s) if s.action == 2)
    {
        extra_flags |= draw_flags::TRANSLUCENT_ALPHA;
    }

    let hooks = EvalHooks {
        is_mario: false,
        wing_cap_active: false,
        cap_case: 0,
        eye_case: 0,
        left_hand_case: 0,
        right_hand_case: 0,
        actor_case: 0,
        torso_rot: Vec3s::ZERO,
        head_rot: Vec3s::ZERO,
        wing_rot_x: 0,
        force_billboard: obj.es_billboard(),
        extra_flags,
        room: u16::from(current_room),
    };

    Some(evaluate_skeleton_into_drawlist(
        skel,
        nodes,
        clip,
        indices,
        values,
        anim_frame,
        &world_root,
        &hooks,
        list,
    ))
}

struct EvalHooks {
    is_mario: bool,
    wing_cap_active: bool,
    cap_case: u8,
    eye_case: u8,
    left_hand_case: u8,
    right_hand_case: u8,
    actor_case: u8,
    torso_rot: Vec3s,
    head_rot: Vec3s,
    wing_rot_x: i16,
    force_billboard: bool,
    extra_flags: u8,
    room: u16,
}

impl EvalHooks {
    const fn active_case_for(&self, switch_kind: u8) -> u8 {
        match switch_kind {
            skel_flags::SWITCH_MARIO_CAP => self.cap_case,
            skel_flags::SWITCH_MARIO_EYES => self.eye_case,
            skel_flags::SWITCH_MARIO_LEFT_HAND => self.left_hand_case,
            skel_flags::SWITCH_MARIO_RIGHT_HAND => self.right_hand_case,
            skel_flags::SWITCH_ACTOR_STATE => self.actor_case,
            _ => 0,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_skeleton_into_drawlist(
    skel: &SkeletonModel,
    nodes: &[SkeletonNode],
    clip: &AnimClipDef,
    all_indices: &[u16],
    all_values: &[i16],
    raw_frame: i16,
    world_root: &Mat4,
    hooks: &EvalHooks,
    list: &mut DrawList,
) -> usize {
    let idx_start = clip.index_offset as usize;
    let idx_end = idx_start.saturating_add(usize::from(clip.bone_count) * 6);
    let val_start = clip.values_offset as usize;
    if idx_end > all_indices.len() || val_start >= all_values.len() {
        return 0;
    }
    let clip_indices = &all_indices[idx_start..idx_end];
    let clip_values = &all_values[val_start..];

    let frame = clamp_anim_frame(raw_frame, clip);
    let anim_enabled = (clip.flags & ANIM_FLAG_DISABLED) == 0;
    let mut anim_type = if !anim_enabled {
        AnimRootType::None
    } else if (clip.flags & ANIM_FLAG_HOR_TRANS) != 0 {
        AnimRootType::VerticalTranslation
    } else if (clip.flags & ANIM_FLAG_VERT_TRANS) != 0 {
        AnimRootType::LateralTranslation
    } else if (clip.flags & ANIM_FLAG_NO_TRANS) != 0 {
        AnimRootType::NoTranslation
    } else {
        AnimRootType::FullTranslation
    };

    let trans_mul = if clip.y_trans_divisor == 0 {
        1.0
    } else if (skel.flags & skel_flags::MODEL_IS_MARIO) != 0 || hooks.is_mario {
        // `bhv_mario_init` (`behavior_data.c` / `object_helpers.c`): `animYTrans = 189` para Mario.
        189.0 / f32::from(clip.y_trans_divisor)
    } else {
        1.0
    };

    let mut mats = [Mat4::IDENTITY; MAX_SKEL_NODES];
    let mut active = [false; MAX_SKEL_NODES];
    let mut attr_cursor: usize = 0;
    let mut emitted = 0_usize;

    for (i, node) in nodes.iter().enumerate() {
        let parent_ok = if node.parent < 0 {
            true
        } else {
            active.get(node.parent as usize).copied().unwrap_or(false)
        };
        let switch_ok = node.switch_kind == skel_flags::SWITCH_NONE
            || node.switch_case == hooks.active_case_for(node.switch_kind);
        let wing_ok = (node.flags & skel_flags::NODE_WING_CAP_ONLY) == 0 || hooks.wing_cap_active;

        if !parent_ok || !switch_ok || !wing_ok {
            active[i] = false;
            continue;
        }
        active[i] = true;

        let parent_mat = if node.parent < 0 {
            world_root
        } else {
            &mats[node.parent as usize]
        };

        let local = match node.kind {
            skel_flags::KIND_ANIMATED_PART => {
                let mut tx = f32::from(node.offset[0]);
                let mut ty = f32::from(node.offset[1]);
                let mut tz = f32::from(node.offset[2]);
                let mut rx = 0_i16;
                let mut ry = 0_i16;
                let mut rz = 0_i16;

                match anim_type {
                    AnimRootType::FullTranslation => {
                        tx += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        ty += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        tz += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        rx = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        ry = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        rz = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        anim_type = AnimRootType::None;
                    }
                    AnimRootType::LateralTranslation => {
                        tx += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        attr_cursor += 2;
                        tz += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        rx = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        ry = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        rz = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        anim_type = AnimRootType::None;
                    }
                    AnimRootType::VerticalTranslation => {
                        attr_cursor += 2;
                        ty += f32::from(sample_channel(
                            clip_indices,
                            clip_values,
                            frame,
                            &mut attr_cursor,
                        )) * trans_mul;
                        attr_cursor += 2;
                        rx = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        ry = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        rz = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        anim_type = AnimRootType::None;
                    }
                    AnimRootType::NoTranslation => {
                        attr_cursor += 6;
                        rx = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        ry = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        rz = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        anim_type = AnimRootType::None;
                    }
                    AnimRootType::None => {
                        if anim_enabled {
                            rx = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                            ry = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                            rz = sample_channel(clip_indices, clip_values, frame, &mut attr_cursor);
                        }
                    }
                }

                mtxf_rotate_xyz_and_translate(Vec3f::new(tx, ty, tz), Vec3s::new(rx, ry, rz))
            }
            skel_flags::KIND_MARIO_TORSO_TILT => {
                mtxf_rotate_xyz_and_translate(Vec3f::ZERO, hooks.torso_rot)
            }
            skel_flags::KIND_MARIO_HEAD_ROT => {
                mtxf_rotate_xyz_and_translate(Vec3f::ZERO, hooks.head_rot)
            }
            skel_flags::KIND_MARIO_WING_LEFT => {
                mtxf_rotate_xyz_and_translate(Vec3f::ZERO, Vec3s::new(-hooks.wing_rot_x, 0, 0))
            }
            skel_flags::KIND_MARIO_WING_RIGHT => {
                mtxf_rotate_xyz_and_translate(Vec3f::ZERO, Vec3s::new(hooks.wing_rot_x, 0, 0))
            }
            _ => {
                let s = f32::from(node.scale_q8) / 256.0;
                let tr = Vec3f::new(
                    f32::from(node.offset[0]),
                    f32::from(node.offset[1]),
                    f32::from(node.offset[2]),
                );
                let rot = Vec3s::new(node.fixed_rot[0], node.fixed_rot[1], node.fixed_rot[2]);
                let mut m = if rot.x == 0 && rot.y == 0 && rot.z == 0 {
                    Mat4::from_translation(tr.x, tr.y, tr.z)
                } else {
                    mtxf_rotate_xyz_and_translate(tr, rot)
                };
                if (s - 1.0).abs() > 1e-4 {
                    for row in m.0.iter_mut().take(3) {
                        for cell in row.iter_mut().take(3) {
                            *cell *= s;
                        }
                    }
                }
                m
            }
        };

        let world = local.mul_affine(parent_mat);
        mats[i] = world;

        if node.mesh != SkeletonNode::SIN_MALLA {
            let mut flags = hooks.extra_flags;
            if hooks.force_billboard || (node.flags & skel_flags::NODE_BILLBOARD) != 0 {
                flags |= draw_flags::BILLBOARD;
            }
            if (node.flags & skel_flags::NODE_SHADOW_DECAL) != 0 {
                flags |= draw_flags::SHADOW_DECAL;
            }
            list.push(DrawCmd {
                transform: world.0,
                mesh: MeshRef(node.mesh),
                material: MaterialRef(0),
                room: hooks.room,
                layer: skel_layer(node.layer),
                flags,
            });
            emitted += 1;
        }
    }

    emitted
}

/// Equivalente exacto a `retrieve_animation_index` (`rendering_graph_node.c:525-538`).
fn sample_channel(indices: &[u16], values: &[i16], frame: u16, cursor: &mut usize) -> i16 {
    let Some(&max_frames) = indices.get(*cursor) else {
        *cursor += 2;
        return 0;
    };
    let Some(&base_off) = indices.get(*cursor + 1) else {
        *cursor += 2;
        return 0;
    };
    *cursor += 2;
    let idx = usize::from(base_off)
        + usize::from(if frame < max_frames {
            frame
        } else {
            max_frames.saturating_sub(1)
        });
    values.get(idx).copied().unwrap_or(0)
}

fn clamp_anim_frame(raw_frame: i16, clip: &AnimClipDef) -> u16 {
    let max_f = clip.loop_end.saturating_sub(1).max(0);
    raw_frame.clamp(0, max_f) as u16
}

/// `mtxf_rotate_xyz_and_translate` (`src/engine/math_util.c:305-334`) usado por `GEO_ANIMATED_PART`.
#[must_use]
pub fn mtxf_rotate_xyz_and_translate(b: Vec3f, c: Vec3s) -> Mat4 {
    let sx = sins(c.x);
    let cx = coss(c.x);
    let sy = sins(c.y);
    let cy = coss(c.y);
    let sz = sins(c.z);
    let cz = coss(c.z);

    Mat4([
        [cy * cz, cy * sz, -sy, 0.0],
        [sx * sy * cz - cx * sz, sx * sy * sz + cx * cz, sx * cy, 0.0],
        [cx * sy * cz + sx * sz, cx * sy * sz - sx * cz, cx * cy, 0.0],
        [b.x, b.y, b.z, 1.0],
    ])
}

const fn skel_layer(n: u8) -> Layer {
    match n {
        0 => Layer::Force,
        2 => Layer::OpaqueDecal,
        3 => Layer::OpaqueInter,
        4 => Layer::Alpha,
        5 => Layer::Transparent,
        6 => Layer::TransparentDecal,
        7 => Layer::TransparentInter,
        _ => Layer::Opaque,
    }
}

fn effective_mario_anim_id(mario: &MarioState) -> u16 {
    if let Some(id) = mario.anim.id {
        return id;
    }
    // Respaldo cuando una acción aún no fijó `mario.anim.id` explícitamente.
    if mario.action == actions::ACT_FLYING {
        return anim_ids::WING_CAP_FLY;
    }
    if mario.health <= 0xFF {
        return anim_ids::DYING_ON_STOMACH;
    }
    match mario.action & actions::ACT_GROUP_MASK {
        actions::ACT_GROUP_SUBMERGED => {
            if mario.forward_vel.abs() > 2.0 {
                anim_ids::SWIM_PART1
            } else {
                anim_ids::WATER_IDLE
            }
        }
        actions::ACT_GROUP_AIRBORNE => {
            if mario.action == actions::ACT_TRIPLE_JUMP {
                anim_ids::TRIPLE_JUMP
            } else if mario.action == actions::ACT_SIDE_FLIP {
                anim_ids::SLIDEFLIP
            } else if mario.action == actions::ACT_BACKFLIP {
                anim_ids::BACKFLIP
            } else if mario.action == actions::ACT_LONG_JUMP {
                anim_ids::FAST_LONGJUMP
            } else if mario.action == actions::ACT_GROUND_POUND {
                anim_ids::GROUND_POUND
            } else if mario.action & actions::ACT_FLAG_DIVING != 0 {
                anim_ids::DIVE
            } else if mario.vel.y > 4.0 {
                anim_ids::SINGLE_JUMP
            } else {
                anim_ids::GENERAL_FALL
            }
        }
        actions::ACT_GROUP_MOVING => {
            if mario.forward_vel.abs() > 28.0 {
                anim_ids::RUNNING
            } else if mario.forward_vel.abs() > 1.0 {
                anim_ids::TIPTOE
            } else {
                anim_ids::IDLE_HEAD_LEFT
            }
        }
        _ => anim_ids::IDLE_HEAD_LEFT,
    }
}

fn effective_mario_anim_frame(mario: &MarioState, frame_counter: u32) -> i16 {
    if mario.anim.id.is_some() {
        mario.anim.frame.max(0)
    } else {
        (frame_counter % 24) as i16
    }
}

fn compute_mario_eye_case(mario: &MarioState, frame_counter: u32) -> u8 {
    if mario.health <= 0xFF {
        return 7; // `MARIO_EYES_DEAD`
    }
    if matches!(
        mario.anim.id,
        Some(
            anim_ids::SLEEP_IDLE
                | anim_ids::SLEEP_LYING
                | anim_ids::START_SLEEP_SITTING
                | anim_ids::SLEEP_START_LYING
                | anim_ids::START_SLEEP_YAWN
        )
    ) {
        return 2; // `MARIO_EYES_CLOSED`
    }
    let blink_idx = ((frame_counter >> 1) & 0x1F) as usize;
    if blink_idx < MARIO_BLINK_CYCLE.len() {
        MARIO_BLINK_CYCLE[blink_idx]
    } else {
        0
    }
}

fn compute_mario_hand_cases(mario: &MarioState, wing_cap: bool) -> (u8, u8) {
    if mario.cap_in_hand {
        return (0, if wing_cap { 4 } else { 3 });
    }
    // Signo de la paz ("Here we go!") durante la celebración de estrella.
    if matches!(
        mario.anim.id,
        Some(anim_ids::STAR_DANCE | anim_ids::WATER_STAR_DANCE)
    ) && mario.action_timer >= 24
    {
        return (0, 2);
    }
    // Manos abiertas al nadar, volar, planear o lanzarse en plancha.
    let open = mario.action == actions::ACT_FLYING
        || (mario.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_SUBMERGED
        || (mario.action & actions::ACT_FLAG_DIVING) != 0
        || matches!(
            mario.anim.id,
            Some(anim_ids::HANDSTAND_JUMP | anim_ids::CLIMB_UP_POLE)
        );
    if open {
        (1, 1)
    } else {
        (0, 0)
    }
}

fn compute_mario_torso_tilt(mario: &MarioState) -> (i16, i16) {
    if (mario.action & actions::ACT_GROUP_MASK) != actions::ACT_GROUP_MOVING {
        return (0, 0);
    }
    let pitch = (mario.forward_vel.clamp(0.0, 48.0) * 75.0) as i16;
    let yaw_diff = i32::from(mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0));
    let roll = if mario.forward_vel > 8.0 {
        (-yaw_diff.clamp(-0x2800, 0x2800) / 4) as i16
    } else {
        0
    };
    (pitch, roll)
}

fn select_actor_clip_and_speed(obj: &GameObject, anim_count: u16) -> (u16, u32) {
    let moving =
        obj.forward_vel.abs() > 1.5 || (obj.vel.x * obj.vel.x + obj.vel.z * obj.vel.z) > 4.0;
    let desired = match &obj.state {
        ObjectState::Script(s) => {
            // Jefes y actores en `EstadoScript` (`KingBobomb`, `Bowser`, `Whomp`, `Wiggler`, `Koopa`, etc.).
            if s.action >= 3 && anim_count > 3 {
                3
            } else if s.action == 2 && anim_count > 2 {
                2
            } else if (s.action == 1 || moving) && anim_count > 1 {
                1
            } else {
                0
            }
        }
        ObjectState::Bobomb { fuse_lit, .. } => {
            if *fuse_lit && anim_count > 1 {
                1
            } else {
                0
            }
        }
        _ => {
            if moving && anim_count > 1 {
                1
            } else {
                0
            }
        }
    };
    let speed_div = if obj.forward_vel.abs() > 14.0 { 1 } else { 2 };
    (desired % anim_count.max(1), speed_div)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtxf_xyz_identidad_y_parpadeo_mario_misc_son_exactos() {
        let m = mtxf_rotate_xyz_and_translate(Vec3f::new(10.0, 20.0, 30.0), Vec3s::ZERO);
        assert!((m.0[0][0] - 1.0).abs() < 1e-4);
        assert!((m.0[1][1] - 1.0).abs() < 1e-4);
        assert!((m.0[2][2] - 1.0).abs() < 1e-4);
        assert!((m.0[3][0] - 10.0).abs() < 1e-4);

        let mut mario = MarioState::default();
        assert_eq!(compute_mario_eye_case(&mario, 0), 1);
        assert_eq!(compute_mario_eye_case(&mario, 2), 2);
        assert_eq!(compute_mario_eye_case(&mario, 20), 0);
        mario.health = 0;
        assert_eq!(compute_mario_eye_case(&mario, 20), 7);
    }
}
