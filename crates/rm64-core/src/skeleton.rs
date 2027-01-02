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

/// Tope estático de nodos por esqueleto (`bowser_geo` usa `109`; `mario_geo_body` usa `~88`; media de actores `~34`).
pub const MAX_SKEL_NODES: usize = 112;

/// Espejo opcional en PSRAM Octal de las tablas del banco de animaciones (`BlobHeader v4`) para
/// eliminar lecturas dispersas de 16 bits sobre Flash QSPI DROM durante la evaluación ósea.
#[derive(Clone, Copy, Default)]
pub struct AnimOverrides<'a> {
    /// Tabla `skeletons` espejada.
    pub skeletons: Option<&'a [SkeletonModel]>,
    /// Tabla `skel_nodes` espejada.
    pub skel_nodes: Option<&'a [SkeletonNode]>,
    /// Tabla `anim_clips` espejada.
    pub anim_clips: Option<&'a [AnimClipDef]>,
    /// Tabla `anim_indices` espejada.
    pub anim_indices: Option<&'a [u16]>,
    /// Tabla `anim_values` espejada.
    pub anim_values: Option<&'a [i16]>,
}

impl<'a> AnimOverrides<'a> {
    /// Sin espejos activos (`const`).
    #[must_use]
    pub const fn const_none() -> Self {
        Self {
            skeletons: None,
            skel_nodes: None,
            anim_clips: None,
            anim_indices: None,
            anim_values: None,
        }
    }
}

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
        let submerged = (mario.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_SUBMERGED
            && (mario.action & crate::mario::water::action_flags::METAL_WATER) == 0;
        Self {
            wing_cap,
            metal_cap,
            vanish_translucent: vanish_cap,
            head_pitch: if submerged { mario.water_head_pitch } else { 0 },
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
    try_push_mario_realtime_ov(
        archive,
        AnimOverrides::const_none(),
        mario,
        visual,
        frame_counter,
        current_room,
        list,
    )
}

/// Igual que [`try_push_mario_realtime`], leyendo preferentemente las tablas espejadas en PSRAM.
pub fn try_push_mario_realtime_ov(
    archive: &AssetArchive<'_>,
    ov: AnimOverrides<'_>,
    mario: &MarioState,
    visual: MarioVisualParams,
    frame_counter: u32,
    current_room: u8,
    list: &mut DrawList,
) -> Option<usize> {
    let skel = if let Some(skels) = ov.skeletons {
        skels
            .iter()
            .find(|s| s.level == MODEL_LEVEL_GLOBAL && s.model == 0x01)
    } else {
        archive.skeleton_model(MODEL_LEVEL_GLOBAL, 0x01)
    }?;
    let nodes = if let Some(all_n) = ov.skel_nodes {
        let s = skel.node_start as usize;
        all_n.get(s..s.saturating_add(skel.node_count as usize))
    } else {
        archive.skeleton_nodes(skel)
    }?;
    if nodes.is_empty() || nodes.len() > MAX_SKEL_NODES {
        return None;
    }

    let anim_id = effective_mario_anim_id(mario);
    let anim_frame = effective_mario_anim_frame(mario, frame_counter);
    let clip = if let Some(clips) = ov.anim_clips {
        clips
            .get(anim_id as usize)
            .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            .or_else(|| {
                clips
                    .get(anim_ids::FIRST_PERSON as usize)
                    .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            })
    } else {
        archive
            .mario_anim_clip(anim_id)
            .filter(|c| c.bone_count > 0)
            .or_else(|| archive.mario_anim_clip(anim_ids::FIRST_PERSON))
    }?;

    let indices = ov.anim_indices.or_else(|| archive.anim_indices())?;
    let values = ov.anim_values.or_else(|| archive.anim_values())?;

    // Selectores `GEO_SWITCH_CASE` de `mario_misc.c`.
    let cap_case: u8 = u8::from(!mario.cap_on_head || mario.cap_in_hand);
    let eye_case: u8 = compute_mario_eye_case(mario, frame_counter);
    let (left_hand_case, right_hand_case) = compute_mario_hand_cases(mario, visual.wing_cap);

    // Inclinación procedural del torso al correr, derrapar o deslizarse (`geo_mario_tilt_torso`,
    // `src/game/mario_misc.c:389-391`: permuta `rot = [torsoAngle[1], torsoAngle[2], torsoAngle[0]]`).
    let torso_rot = if mario.torso_angle != [0, 0, 0] {
        Vec3s::new(
            mario.torso_angle[1],
            mario.torso_angle[2],
            mario.torso_angle[0],
        )
    } else {
        let (torso_pitch, torso_roll) = compute_mario_torso_tilt(mario);
        Vec3s::new(0, torso_roll, torso_pitch)
    };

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

    let (mut gfx_pos, visual_pitch) = mario_visual_root_pos_and_pitch(mario);
    gfx_pos.y -= mario.quicksand_depth;
    let visual_yaw = if mario.action == actions::ACT_FINISH_TURNING_AROUND {
        mario.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16)
    } else if mario.action == crate::mario::full_actions::catalog::ACT_TWIRLING {
        mario.face_angle.0 .0.wrapping_add(mario.twirl_yaw)
    } else {
        mario.face_angle.0 .0
    };
    let root_rot = Vec3s::new(visual_pitch, visual_yaw, mario.face_angle.2 .0);
    let world_root = Mat4::rotate_zxy_and_translate(gfx_pos, root_rot);

    let hooks = EvalHooks {
        is_mario: true,
        wing_cap_active: visual.wing_cap,
        cap_case,
        eye_case,
        left_hand_case,
        right_hand_case,
        actor_case: 0,
        torso_rot,
        head_rot: Vec3s::new(visual.head_yaw, 0, visual.head_pitch),
        wing_rot_x,
        obj_scale: 1.0,
        force_billboard: false,
        extra_flags,
        opacity: 255,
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
    try_push_actor_realtime_ov(
        archive,
        AnimOverrides::const_none(),
        nivel,
        obj,
        obj_ord,
        frame_counter,
        current_room,
        list,
    )
}

/// Igual que [`try_push_actor_realtime`], leyendo preferentemente las tablas espejadas en PSRAM.
#[allow(clippy::too_many_arguments)]
pub fn try_push_actor_realtime_ov(
    archive: &AssetArchive<'_>,
    ov: AnimOverrides<'_>,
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
    let tiene_estatico_nivel = archive.model_exact(nivel, obj.model).is_some();
    let skel = if let Some(skels) = ov.skeletons {
        let mut exact = None;
        let mut global_hit = None;
        for s in skels {
            if s.model == obj.model {
                if s.level == nivel {
                    exact = Some(s);
                    break;
                }
                if !tiene_estatico_nivel && s.level == MODEL_LEVEL_GLOBAL {
                    global_hit = Some(s);
                }
            }
        }
        exact.or(global_hit)
    } else {
        archive.skeleton_model(nivel, obj.model).or_else(|| {
            (!tiene_estatico_nivel)
                .then(|| archive.skeleton_model(MODEL_LEVEL_GLOBAL, obj.model))
                .flatten()
        })
    }?;
    if skel.anim_count == 0 {
        return None;
    }
    let nodes = if let Some(all_n) = ov.skel_nodes {
        let s = skel.node_start as usize;
        all_n.get(s..s.saturating_add(skel.node_count as usize))
    } else {
        archive.skeleton_nodes(skel)
    }?;
    if nodes.is_empty() || nodes.len() > MAX_SKEL_NODES {
        return None;
    }

    let (clip_idx, speed_div) = select_actor_clip_and_speed(obj, skel.anim_count);
    let clip = if let Some(clips) = ov.anim_clips {
        let base = skel.anim_start as usize;
        let idx = base + ((clip_idx as usize) % (skel.anim_count as usize));
        clips
            .get(idx)
            .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            .or_else(|| {
                clips
                    .get(base)
                    .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            })
    } else {
        archive
            .actor_anim_clip(skel, clip_idx)
            .filter(|c| c.bone_count > 0)
            .or_else(|| archive.actor_anim_clip(skel, 0))
    }?;

    let indices = ov.anim_indices.or_else(|| archive.anim_indices())?;
    let values = ov.anim_values.or_else(|| archive.anim_values())?;

    let anim_frame = if let ObjectState::Door {
        kind: crate::objects::door::DoorKind::Normal | crate::objects::door::DoorKind::Warp,
        state,
    } = obj.state
    {
        (crate::objects::door::anim_start(state.action).saturating_add(state.timer as i16))
            .clamp(0, clip.loop_end.saturating_sub(1).max(0))
    } else {
        let loop_span = (i32::from(clip.loop_end) - i32::from(clip.loop_start)).max(1) as u32;
        let phase = (frame_counter / speed_div).wrapping_add((obj_ord as u32).wrapping_mul(3));
        clip.loop_start
            .saturating_add((phase % loop_span) as i16)
            .max(0)
    };

    let [sx, sy, sz] = obj.escala_visual_3d();
    let obj_scale = sx;
    let mut world_root = Mat4::rotate_zxy_and_translate(obj.pos, obj.face_angle);
    if (sx - 1.0).abs() > 1e-4 || (sy - 1.0).abs() > 1e-4 || (sz - 1.0).abs() > 1e-4 {
        world_root = world_root.scale_vec3f(Vec3f::new(sx, sy, sz));
    }
    // Fantasmas Boo cuando se encogen/ocultan se renderizan translúcidos (`MODEL_BOO` comparte
    // ranura `0x56` con Klepto/Unagi/Lakitu/Bully en otros grupos, por lo que se filtra por comportamiento).
    let mut extra_flags = 0_u8;
    let es_boo = matches!(
        obj.nombre_comportamiento(),
        Some(
            "bhvBoo"
                | "bhvCourtyardBooTriplet"
                | "bhvGhostHuntBoo"
                | "bhvMerryGoRoundBoo"
                | "bhvBalconyBigBoo"
                | "bhvGhostHuntBigBoo"
                | "bhvMerryGoRoundBigBoo"
                | "bhvBooWithCage"
        )
    );
    if es_boo && matches!(obj.state, ObjectState::Script(ref s) if s.action == 2) {
        extra_flags |= draw_flags::TRANSLUCENT_ALPHA;
    }

    let hooks = EvalHooks {
        is_mario: false,
        wing_cap_active: false,
        cap_case: 0,
        eye_case: 0,
        left_hand_case: 0,
        right_hand_case: 0,
        actor_case: obj.anim_state,
        torso_rot: Vec3s::ZERO,
        head_rot: Vec3s::ZERO,
        wing_rot_x: 0,
        obj_scale,
        force_billboard: obj.es_billboard(),
        extra_flags,
        opacity: 255,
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

/// Evalúa un actor cinemático (`Peach`, `Lakitu`, `Birds`) en su pose/fotograma exactos con
/// selectores de ojos/estado y opacidad gradual `0..=255` (`INT-11`, `0 B` SRAM).
#[allow(clippy::too_many_arguments)]
pub fn try_push_cutscene_actor_ov(
    archive: &AssetArchive<'_>,
    ov: AnimOverrides<'_>,
    nivel: u8,
    model_id: u8,
    clip_idx: u16,
    anim_frame: i16,
    pos: Vec3f,
    rot: Vec3s,
    scale: f32,
    actor_case: u8,
    eye_case: u8,
    opacity: u8,
    list: &mut DrawList,
) -> Option<usize> {
    if opacity == 0 {
        return Some(0);
    }
    let tiene_estatico_nivel = archive.model_exact(nivel, model_id).is_some();
    let skel = if let Some(skels) = ov.skeletons {
        let mut exact = None;
        let mut global_hit = None;
        for s in skels {
            if s.model == model_id {
                if s.level == nivel {
                    exact = Some(s);
                    break;
                }
                if !tiene_estatico_nivel && s.level == MODEL_LEVEL_GLOBAL {
                    global_hit = Some(s);
                }
            }
        }
        exact.or(global_hit)
    } else {
        archive.skeleton_model(nivel, model_id).or_else(|| {
            (!tiene_estatico_nivel)
                .then(|| archive.skeleton_model(MODEL_LEVEL_GLOBAL, model_id))
                .flatten()
        })
    }?;
    if skel.anim_count == 0 {
        return None;
    }
    let nodes = if let Some(all_n) = ov.skel_nodes {
        let s = skel.node_start as usize;
        all_n.get(s..s.saturating_add(skel.node_count as usize))
    } else {
        archive.skeleton_nodes(skel)
    }?;
    if nodes.is_empty() || nodes.len() > MAX_SKEL_NODES {
        return None;
    }

    let eff_clip = clip_idx % skel.anim_count;
    let clip = if let Some(clips) = ov.anim_clips {
        let base = skel.anim_start as usize;
        clips
            .get(base + (eff_clip as usize))
            .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            .or_else(|| {
                clips
                    .get(base)
                    .filter(|c| c.loop_end > 0 && c.bone_count > 0)
            })
    } else {
        archive
            .actor_anim_clip(skel, eff_clip)
            .filter(|c| c.bone_count > 0)
            .or_else(|| archive.actor_anim_clip(skel, 0))
    }?;

    let indices = ov.anim_indices.or_else(|| archive.anim_indices())?;
    let values = ov.anim_values.or_else(|| archive.anim_values())?;

    let mut world_root = Mat4::rotate_zxy_and_translate(pos, rot);
    if (scale - 1.0).abs() > 1e-4 {
        world_root = world_root.scale_vec3f(Vec3f::new(scale, scale, scale));
    }

    let hooks = EvalHooks {
        is_mario: false,
        wing_cap_active: false,
        cap_case: 0,
        eye_case,
        left_hand_case: 0,
        right_hand_case: 0,
        actor_case,
        torso_rot: Vec3s::ZERO,
        head_rot: Vec3s::ZERO,
        wing_rot_x: 0,
        obj_scale: scale,
        force_billboard: false,
        extra_flags: 0,
        opacity,
        room: 0,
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
    obj_scale: f32,
    force_billboard: bool,
    extra_flags: u8,
    opacity: u8,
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
    if nodes.len() <= 48 {
        evaluate_skeleton_cap::<48>(
            skel,
            nodes,
            clip,
            all_indices,
            all_values,
            raw_frame,
            world_root,
            hooks,
            list,
        )
    } else {
        evaluate_skeleton_cap::<MAX_SKEL_NODES>(
            skel,
            nodes,
            clip,
            all_indices,
            all_values,
            raw_frame,
            world_root,
            hooks,
            list,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_skeleton_cap<const CAP: usize>(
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

    let mut mats = [Mat4([[0.0; 4]; 4]); CAP];
    let mut active = [false; CAP];
    let mut billboard_active = [false; CAP];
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
            billboard_active[i] = false;
            continue;
        }
        active[i] = true;
        let parent_bb = node.parent >= 0
            && billboard_active
                .get(node.parent as usize)
                .copied()
                .unwrap_or(false);
        let starts_bb = (node.flags & skel_flags::NODE_BILLBOARD) != 0;
        let is_bb = starts_bb || parent_bb;
        billboard_active[i] = is_bb;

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
                Mat4::rotate_zxy_and_translate(Vec3f::ZERO, hooks.torso_rot)
            }
            skel_flags::KIND_MARIO_HEAD_ROT => {
                Mat4::rotate_zxy_and_translate(Vec3f::ZERO, hooks.head_rot)
            }
            skel_flags::KIND_MARIO_WING_LEFT => {
                Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(-hooks.wing_rot_x, 0, 0))
            }
            skel_flags::KIND_MARIO_WING_RIGHT => {
                Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(hooks.wing_rot_x, 0, 0))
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
                    Mat4::rotate_zxy_and_translate(tr, rot)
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

        let mut world = local.mul_affine(parent_mat);
        if starts_bb {
            // `geo_process_billboard` (`rendering_graph_node.c:446-454`): `mtxf_billboard`
            // conserva la posición trasladada/escalada del hueso en `world.0[3]`, pero reinicia
            // la base lineal 3×3 a escala de objeto (`gCurGraphNodeObject->scale`), descartando
            // el `GEO_SCALE` ancestro (p. ej. `0.375` en Bob-omb / Bully, `0.25` en Goomba / King Bob-omb).
            let s = hooks.obj_scale;
            world.0[0] = [s, 0.0, 0.0, 0.0];
            world.0[1] = [0.0, s, 0.0, 0.0];
            world.0[2] = [0.0, 0.0, s, 0.0];
        }
        mats[i] = world;

        if node.mesh != SkeletonNode::SIN_MALLA {
            let mut flags = hooks.extra_flags;
            if hooks.force_billboard || is_bb {
                flags |= draw_flags::BILLBOARD;
            }
            if (node.flags & skel_flags::NODE_SHADOW_DECAL) != 0 {
                flags |= draw_flags::SHADOW_DECAL;
            }
            let material = if hooks.opacity < 255 {
                MaterialRef::with_opacity(hooks.opacity)
            } else {
                MaterialRef(0)
            };
            list.push(DrawCmd {
                transform: world.0,
                mesh: MeshRef(node.mesh),
                material,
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

/// Calcula `(gfx.pos, gfx.angle[0])` de Mario fiel a `mario_actions_submerged.c:218-235` y
/// `mario_actions_airborne.c:1820`: en nado y vuelo la física usa `+faceAngle[0]` para subir
/// (`vel.y > 0`), mientras que `mtxf_rotate_zxy_and_translate` inclina `+Z` hacia `-Y` con `+rx`,
/// por lo que el original niega `header.gfx.angle[0] = -m->faceAngle[0]` (y aplica `update_water_pitch`).
fn mario_visual_root_pos_and_pitch(mario: &MarioState) -> (Vec3f, i16) {
    let nadando = (mario.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_SUBMERGED
        && (mario.action & crate::mario::water::action_flags::METAL_WATER) == 0;
    if nadando {
        let mut gfx_pitch = -i32::from(mario.face_angle.1 .0);
        let mut pos = mario.pos;
        if gfx_pitch > 0 {
            let sp = sins(gfx_pitch.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16);
            pos.y += 60.0 * sp * sp;
            gfx_pitch = (gfx_pitch * 10) / 8;
        } else if gfx_pitch < 0 {
            gfx_pitch = (gfx_pitch * 6) / 10;
        }
        if mario.swim_bob_inc != 0 && mario.swim_bob_timer >= 0 {
            pos.y += mario.swim_bob_height * sins(mario.swim_bob_timer);
        }
        (
            pos,
            gfx_pitch.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
        )
    } else if mario.action == actions::ACT_FLYING
        || mario.action == actions::ACT_DIVE
        || mario.action == crate::mario::full_actions::catalog::ACT_SHOT_FROM_CANNON
    {
        (mario.pos, mario.face_angle.1 .0.wrapping_neg())
    } else {
        (
            mario.pos,
            mario.face_angle.1 .0.wrapping_add(mario.walking_pitch),
        )
    }
}

fn effective_mario_anim_id(mario: &MarioState) -> u16 {
    if let Some(id) = mario.active_visual_anim().id {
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
    let anim = mario.active_visual_anim();
    if anim.id.is_some() {
        anim.frame.max(0)
    } else {
        (frame_counter % 24) as i16
    }
}

fn compute_mario_eye_case(mario: &MarioState, frame_counter: u32) -> u8 {
    if mario.health <= 0xFF {
        return 7; // `MARIO_EYES_DEAD`
    }
    let active_id = mario.active_visual_anim().id;
    if matches!(
        active_id,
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
    let active_id = mario.active_visual_anim().id;
    // Signo de la paz ("Here we go!") durante la celebración de estrella.
    if matches!(
        active_id,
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
            active_id,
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
    if let ObjectState::Door {
        kind: crate::objects::door::DoorKind::Normal | crate::objects::door::DoorKind::Warp,
        state,
    } = obj.state
    {
        return (u16::from(state.action) % anim_count.max(1), 1);
    }
    // `bowser_seg6_anims_06057690` (`27` clips): `12 = IDLE`, `13 = SLOW_GAIT`, `19 = RUN`,
    // `6 = BREATH`, `3 = GRABBED`, `16 = FLIP_DOWN`.
    if obj.nombre_comportamiento() == Some("bhvBowser") && anim_count >= 20 {
        let act = match &obj.state {
            ObjectState::Script(s) => s.action,
            _ => 0,
        };
        let clip = match act {
            1 | 2 => 3, // `BOWSER_ANIM_GRABBED` (agarrado / girando por la cola)
            3 => 16,    // `BOWSER_ANIM_FLIP_DOWN` (lanzado volando / impacto)
            _ if obj.forward_vel.abs() > 16.0 => 19, // `BOWSER_ANIM_RUN`
            _ if moving => 13, // `BOWSER_ANIM_SLOW_GAIT`
            _ => 12,    // `BOWSER_ANIM_IDLE`
        };
        let speed_div = if obj.forward_vel.abs() > 12.0 { 1 } else { 2 };
        return (clip % anim_count, speed_div);
    }
    // `bobomb_seg8_anims_0802396C`: el clip `0` es el ciclo de marcha/balanceo en el suelo tanto
    // para Bob-ombs negros (`0xBC`) como para Bob-omb Buddies rosas (`0xC3`); el clip `1`
    // (`anim_08023954`, `Y=+177`) es exclusivamente la pose invertida cuando Mario los lleva en brazos.
    if matches!(obj.model, 0xBC | 0xC3) {
        let fast = moving || matches!(obj.state, ObjectState::Bobomb { fuse_lit: true, .. });
        return (0, if fast { 1 } else { 2 });
    }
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
        ObjectState::Bobomb { .. } => 0,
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

    #[test]
    fn geo_mario_tilt_torso_inclina_la_espina_hacia_adelante_en_z_y_no_la_retuerce() {
        // Tras `Bone 0` (`ry = +90°`) + `Bone 1` (`rz = +90°`), el eje `+X` del hueso apunta
        // verticalmente hacia arriba (`+Y` mundo) y el eje `+Y` del hueso apunta al frente (`+Z` mundo).
        let base_bone0 = mtxf_rotate_xyz_and_translate(Vec3f::ZERO, Vec3s::new(0, 0x4000, 0));
        let base_bone1 = mtxf_rotate_xyz_and_translate(Vec3f::ZERO, Vec3s::new(0, 0, 0x4000))
            .mul_affine(&base_bone0);
        let pitch: i16 = 0x1555; // ~30° hacia adelante (`torsoAngle[0]`)
        let tilt = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(0, 0, pitch))
            .mul_affine(&base_bone1);
        // Un punto sobre la espina (`+X = 100` en espacio de torso) debe inclinarse hacia `+Z` mundo (`> 45 u`)
        // sin desviarse lateralmente en `X` (`≈ 0`).
        let torso_top_x = 100.0 * tilt.0[0][0];
        let torso_top_y = 100.0 * tilt.0[0][1];
        let torso_top_z = 100.0 * tilt.0[0][2];
        assert!(
            torso_top_x.abs() < 1e-2,
            "sin torsión lateral: x={torso_top_x}"
        );
        assert!(torso_top_y > 80.0, "sigue erguido: y={torso_top_y}");
        assert!(
            torso_top_z > 45.0,
            "inclinado hacia adelante (+Z): z={torso_top_z}"
        );
    }

    #[test]
    fn geo_billboard_hereda_bandera_y_reinicia_escala_ancestro_como_mtxf_billboard() {
        // Reproduce `bobomb_geo`: `GEO_SCALE(0.375)` -> `GEO_ANIMATED_PART` ->
        // (`GEO_BILLBOARD` -> `GEO_DISPLAY_LIST` cuerpo `mesh 10`) + hermano `GEO_ANIMATED_PART` pie `mesh 11`.
        let skel = SkeletonModel {
            level: MODEL_LEVEL_GLOBAL,
            model: 0xBC,
            flags: 0,
            node_count: 5,
            node_start: 0,
            anim_start: 0,
            anim_count: 1,
        };
        let nodes = [
            SkeletonNode {
                parent: -1,
                mesh: SkeletonNode::SIN_MALLA,
                scale_q8: 96, // 96 / 256 = 0.375 (`24576 / 65536`)
                layer: 1,
                kind: skel_flags::KIND_STATIC,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: 0,
                offset: [0, 0, 0],
                fixed_rot: [0, 0, 0],
            },
            SkeletonNode {
                parent: 0,
                mesh: SkeletonNode::SIN_MALLA,
                scale_q8: 256,
                layer: 1,
                kind: skel_flags::KIND_ANIMATED_PART,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: 0,
                offset: [0, 80, 0],
                fixed_rot: [0, 0, 0],
            },
            SkeletonNode {
                parent: 1,
                mesh: SkeletonNode::SIN_MALLA,
                scale_q8: 256,
                layer: 1,
                kind: skel_flags::KIND_STATIC,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: skel_flags::NODE_BILLBOARD,
                offset: [0, 0, 0],
                fixed_rot: [0, 0, 0],
            },
            SkeletonNode {
                parent: 2,
                mesh: 10,
                scale_q8: 256,
                layer: 4,
                kind: skel_flags::KIND_STATIC,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: 0,
                offset: [0, 0, 0],
                fixed_rot: [0, 0, 0],
            },
            SkeletonNode {
                parent: 1,
                mesh: 11,
                scale_q8: 256,
                layer: 1,
                kind: skel_flags::KIND_ANIMATED_PART,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: 0,
                offset: [0, 0, 60],
                fixed_rot: [0, 0, 0],
            },
        ];
        let clip = AnimClipDef {
            flags: ANIM_FLAG_DISABLED,
            y_trans_divisor: 0,
            start_frame: 0,
            loop_start: 0,
            loop_end: 1,
            bone_count: 2,
            index_offset: 0,
            values_offset: 0,
        };
        let indices = [0_u16; 12];
        let values = [0_i16];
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
            obj_scale: 1.0,
            force_billboard: false,
            extra_flags: 0,
            opacity: 255,
            room: 1,
        };
        let mut list = DrawList::new();
        let n = evaluate_skeleton_into_drawlist(
            &skel,
            &nodes,
            &clip,
            &indices,
            &values,
            0,
            &Mat4::IDENTITY,
            &hooks,
            &mut list,
        );
        assert_eq!(n, 2);
        let cuerpo = &list.cmds()[0];
        let pie = &list.cmds()[1];

        assert_ne!(
            cuerpo.flags & draw_flags::BILLBOARD,
            0,
            "el hijo GEO_DISPLAY_LIST bajo GEO_BILLBOARD debe heredar draw_flags::BILLBOARD"
        );
        let escala_cuerpo = Vec3f::new(
            cuerpo.transform[0][0],
            cuerpo.transform[0][1],
            cuerpo.transform[0][2],
        )
        .length();
        assert!(
            (escala_cuerpo - 1.0).abs() < 1e-3,
            "mtxf_billboard debe reiniciar la escala 3×3 del cuerpo a obj_scale=1.0 (fue {escala_cuerpo})"
        );
        assert!(
            (cuerpo.transform[3][1] - 30.0).abs() < 1e-3,
            "pero conservar la traslación escalada `80 * 0.375 = 30.0` (fue {})",
            cuerpo.transform[3][1]
        );

        assert_eq!(
            pie.flags & draw_flags::BILLBOARD,
            0,
            "el pie 3D hermano NO debe marcarse como billboard"
        );
        let escala_pie = Vec3f::new(
            pie.transform[0][0],
            pie.transform[0][1],
            pie.transform[0][2],
        )
        .length();
        assert!(
            (escala_pie - 0.375).abs() < 1e-3,
            "el pie 3D hermano conserva GEO_SCALE=0.375 (fue {escala_pie})"
        );
    }

    #[test]
    fn cabeceo_visual_en_nado_y_vuelo_apunta_hacia_arriba_al_ascender() {
        let mut mario = MarioState::default();
        mario.face_angle.1 = rm64_math::Angle(0x2000); // subiendo (+45° en física: vel.y > 0)

        for accion in [crate::mario::water::ids::BREASTSTROKE, actions::ACT_FLYING] {
            mario.action = accion;
            let (pos, pitch) = mario_visual_root_pos_and_pitch(&mario);
            let m = Mat4::rotate_zxy_and_translate(pos, Vec3s::new(pitch, 0, 0));
            // Un punto delante de la cabeza de Mario (`+Z = 100` en espacio raíz) debe elevarse en `+Y` (`> 0`).
            let head_y = 100.0 * m.0[2][1];
            assert!(
                head_y > 30.0,
                "al subir (acción {accion:#x}) el modelo debe apuntar hacia arriba (+Y), dio {head_y}"
            );
        }
    }
}
