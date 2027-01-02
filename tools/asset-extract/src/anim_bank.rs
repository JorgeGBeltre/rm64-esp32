//! Compilador del banco completo de animaciones esqueléticas en tiempo real (`BlobHeader v4`).
//!
//! Extrae sin ROM desde `$RM64_DECOMP`:
//! 1. Los `209` slots de animación de Mario (`include/mario_animation_ids.h`, `193` ficheros C en
//!    `assets/anims/anim_*.inc.c`) en `anim_clips[0..209]`.
//! 2. Todas las tablas de animación de actores y jefes (`actors/*/anims/table.inc.c` + `*.inc.c`)
//!    en `anim_clips[209..]`, deduplicando `indices` y `values`.
//! 3. Los árboles jerárquicos [`SkeletonModel`] + [`SkeletonNode`] para `mario_geo` (con ganchos
//!    `mario_misc.c`: inclinación de torso, giro de cabeza, parpadeo de ojos, gorra puesta/quitada,
//!    manos cerradas/abiertas/victoria/gorra y alas batientes de `MARIO_WING_CAP`) y para todos los
//!    actores/jefes con huesos `GEO_ANIMATED_PART`.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use rm64_assets::{skel_flags, AnimClipDef, SkeletonModel, SkeletonNode, MODEL_LEVEL_GLOBAL};

use crate::anim_compiler::{parse_animations_in_src, RawAnimation};
use crate::mesh_compiler::MeshCompiler;
use crate::Geometria;

/// Número fijo de slots reservados al inicio de `anim_clips` para `MarioAnimID` (`0..209`).
pub const MARIO_ANIM_SLOTS: usize = 209;

/// Banco esquelético compilado listo para serializar en `BlobHeader v4`.
#[derive(Default)]
pub struct CompiledAnimBank {
    pub skel_models: Vec<SkeletonModel>,
    pub skel_nodes: Vec<SkeletonNode>,
    pub anim_clips: Vec<AnimClipDef>,
    pub anim_indices: Vec<u16>,
    pub anim_values: Vec<i16>,
}

/// Construye el banco esquelético completo de Mario y de todos los actores animados.
pub fn compile_full_anim_bank(
    decomp: &Path,
    layouts: &HashMap<String, String>,
    actor_de_layout: &HashMap<String, String>,
    cargas_geo: &[(u16, String, u8)],
    geo: &mut Geometria,
) -> CompiledAnimBank {
    let mut bank = CompiledAnimBank::default();
    let mut cache_indices: HashMap<Vec<u16>, u32> = HashMap::new();
    let mut cache_values: HashMap<Vec<i16>, u32> = HashMap::new();

    // 1. Slots `0..209` de Mario en el orden alfabético/enum exacto de `assets/anims/anim_*.inc.c`.
    let mario_raws = load_all_mario_animations(decomp);
    bank.anim_clips
        .resize(MARIO_ANIM_SLOTS, AnimClipDef::default());
    for (slot, raw_opt) in mario_raws.into_iter().enumerate().take(MARIO_ANIM_SLOTS) {
        if let Some(raw) = raw_opt {
            bank.anim_clips[slot] =
                intern_clip(&raw, &mut bank, &mut cache_indices, &mut cache_values);
        }
    }

    // 2. Tablas completas de clips por carpeta de actor (`actors/<nombre>/anims/`).
    let actor_tables = load_all_actor_animation_tables(&decomp.join("actors"));
    let mut actor_clip_ranges: HashMap<String, (u16, u16)> = HashMap::new();
    for (actor_name, clips) in actor_tables {
        let start = u16::try_from(bank.anim_clips.len()).unwrap_or(0);
        for raw in &clips {
            let def = intern_clip(raw, &mut bank, &mut cache_indices, &mut cache_values);
            bank.anim_clips.push(def);
        }
        let count = u16::try_from(clips.len()).unwrap_or(0);
        if count > 0 {
            actor_clip_ranges.insert(actor_name, (start, count));
        }
    }

    // 3. Árboles `SkeletonNode` para `mario_geo` y para todos los modelos con `GEO_ANIMATED_PART`.
    for &(model_id, ref layout_name, level) in cargas_geo {
        if model_id == 0 || model_id > u16::from(u8::MAX) {
            continue;
        }
        let es_mario = layout_name == "mario_geo";
        let (anim_start, anim_count) = if es_mario {
            (0_u16, MARIO_ANIM_SLOTS as u16)
        } else if let Some(actor) = actor_de_layout.get(layout_name) {
            let Some(&rango) = actor_clip_ranges.get(actor) else {
                continue;
            };
            rango
        } else {
            continue;
        };

        let mut builder = SkelTreeBuilder {
            layouts,
            geo,
            es_mario,
            nodes: Vec::new(),
            luz_rsp: None,
            wing_side: 0,
        };
        let root_layout = if es_mario && layouts.contains_key("mario_geo_body") {
            // `mario_geo` aplica `GEO_SCALE(0x00, 16384)` (`0.25`) antes de `mario_geo_body`.
            builder.nodes.push(SkeletonNode {
                parent: -1,
                mesh: SkeletonNode::SIN_MALLA,
                scale_q8: 64, // 0.25 * 256
                layer: 1,
                kind: skel_flags::KIND_STATIC,
                switch_kind: skel_flags::SWITCH_NONE,
                switch_case: 0,
                flags: 0,
                offset: [0, 0, 0],
                fixed_rot: [0, 0, 0],
            });
            builder.walk_layout("mario_geo_body", 0, (skel_flags::SWITCH_NONE, 0), 0);
            true
        } else {
            builder.walk_layout(layout_name, -1, (skel_flags::SWITCH_NONE, 0), 0);
            !builder.nodes.is_empty()
        };

        let tiene_huesos = builder
            .nodes
            .iter()
            .any(|n| n.kind == skel_flags::KIND_ANIMATED_PART);
        let tiene_mallas = builder
            .nodes
            .iter()
            .any(|n| n.mesh != SkeletonNode::SIN_MALLA);
        if !root_layout || !tiene_huesos || !tiene_mallas {
            continue;
        }

        let Ok(node_start) = u16::try_from(bank.skel_nodes.len()) else {
            break;
        };
        let Ok(node_count) = u16::try_from(builder.nodes.len()) else {
            continue;
        };
        bank.skel_nodes.extend_from_slice(&builder.nodes);
        bank.skel_models.push(SkeletonModel {
            level: if es_mario { MODEL_LEVEL_GLOBAL } else { level },
            model: model_id as u8,
            flags: if es_mario {
                skel_flags::MODEL_IS_MARIO
            } else {
                0
            },
            node_start,
            node_count,
            anim_start,
            anim_count,
        });
    }

    bank.skel_models.sort_by_key(|s| (s.level, s.model));
    bank.skel_models.dedup_by_key(|s| (s.level, s.model));
    bank
}

struct SkelTreeBuilder<'a> {
    layouts: &'a HashMap<String, String>,
    geo: &'a mut Geometria,
    es_mario: bool,
    nodes: Vec<SkeletonNode>,
    luz_rsp: Option<String>,
    wing_side: u8,
}

impl SkelTreeBuilder<'_> {
    fn walk_layout(
        &mut self,
        layout_name: &str,
        initial_parent: i16,
        initial_switch: (u8, u8),
        depth: usize,
    ) {
        if depth > 8 {
            return;
        }
        let Some(cuerpo) = self.layouts.get(layout_name).cloned() else {
            return;
        };

        let mut parent_stack: Vec<i16> = vec![initial_parent];
        let mut switch_stack: Vec<(u8, u8)> = vec![initial_switch];
        // Para cada nivel `GEO_OPEN_NODE`: `Some((switch_kind, next_case_idx))` si abre un `GEO_SWITCH_CASE`.
        let mut open_switches: Vec<Option<(u8, u8)>> = Vec::new();
        let mut pending_parent: Option<i16> = None;
        let mut pending_switch_fn: Option<u8> = None;
        let mut pending_asm_hook: Option<u8> = None;
        let mut pending_lod_skip = false;
        let mut lod_seen_at_level = 0_u8;
        let mut skip_depth = 0_usize;

        for raw_line in cuerpo.lines() {
            let limpia = crate::sin_comentarios(raw_line);
            let l = limpia.trim();
            if l.is_empty() {
                continue;
            }

            if l.starts_with("GEO_OPEN_NODE") {
                if skip_depth > 0 || pending_lod_skip {
                    pending_lod_skip = false;
                    skip_depth += 1;
                    continue;
                }
                let cur_p = *parent_stack.last().unwrap_or(&initial_parent);
                parent_stack.push(pending_parent.take().unwrap_or(cur_p));
                let cur_sw = *switch_stack.last().unwrap_or(&initial_switch);
                if let Some(sw_kind) = pending_switch_fn.take() {
                    // Insertamos un nodo marcador ligero si el switch envuelve huesos animados
                    // (manos de Mario), para que el evaluador sepa dónde rebobinar el cursor.
                    let mark_idx = self.push_node(SkeletonNode {
                        parent: *parent_stack.last().unwrap_or(&cur_p),
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8: 256,
                        layer: 1,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: cur_sw.0,
                        switch_case: cur_sw.1,
                        flags: skel_flags::NODE_MARK_ANIM_SWITCH,
                        offset: [0, 0, 0],
                        fixed_rot: [0, 0, 0],
                    });
                    if let Some(last_p) = parent_stack.last_mut() {
                        *last_p = mark_idx;
                    }
                    switch_stack.push((sw_kind, 0));
                    open_switches.push(Some((sw_kind, 0)));
                } else {
                    switch_stack.push(cur_sw);
                    open_switches.push(None);
                }
                continue;
            }

            if l.starts_with("GEO_CLOSE_NODE") {
                if skip_depth > 0 {
                    skip_depth -= 1;
                    continue;
                }
                let closed = if parent_stack.len() > 1 {
                    parent_stack.pop()
                } else {
                    None
                };
                if switch_stack.len() > 1 {
                    switch_stack.pop();
                }
                open_switches.pop();
                // `src/engine/geo_layout.c:142-153`: al cerrar un bloque `GEO_CLOSE_NODE`, la pila
                // conserva el nodo que abrió ese bloque para que un segundo `GEO_OPEN_NODE` seguido
                // cuelgue del mismo padre (`GEO-21`).
                pending_parent = closed;
                continue;
            }

            if skip_depth > 0 {
                continue;
            }

            if extract_args(l, "GEO_SHADOW").is_some()
                || extract_args(l, "GEO_CULLING_RADIUS").is_some()
            {
                pending_parent = None;
                continue;
            }

            if extract_args(l, "GEO_RENDER_RANGE").is_some() {
                pending_parent = None;
                if lod_seen_at_level > 0 {
                    pending_lod_skip = true;
                }
                lod_seen_at_level = lod_seen_at_level.saturating_add(1);
                continue;
            }

            if let Some(args) = extract_args(l, "GEO_SWITCH_CASE") {
                pending_parent = None;
                if let Some((_, fn_name)) = args.split_once(',') {
                    let fn_trim = fn_name.trim();
                    pending_switch_fn = Some(match fn_trim {
                        "geo_switch_mario_cap_on_off" => skel_flags::SWITCH_MARIO_CAP,
                        "geo_switch_mario_eyes" | "geo_switch_peach_eyes" => {
                            skel_flags::SWITCH_MARIO_EYES
                        }
                        "geo_switch_mario_hand" => {
                            if layout_name.contains("left_hand") {
                                skel_flags::SWITCH_MARIO_LEFT_HAND
                            } else {
                                skel_flags::SWITCH_MARIO_RIGHT_HAND
                            }
                        }
                        _ => skel_flags::SWITCH_ACTOR_STATE,
                    });
                }
                continue;
            }

            if let Some(args) = extract_args(l, "GEO_ASM") {
                pending_parent = None;
                if let Some((param_s, fn_name)) = args.split_once(',') {
                    let fn_trim = fn_name.trim();
                    match fn_trim {
                        "geo_mario_tilt_torso" => {
                            pending_asm_hook = Some(skel_flags::KIND_MARIO_TORSO_TILT);
                        }
                        "geo_mario_head_rotation" => {
                            pending_asm_hook = Some(skel_flags::KIND_MARIO_HEAD_ROT);
                        }
                        "geo_mario_rotate_wing_cap_wings" => {
                            let side = parse_i16(param_s);
                            self.wing_side = side as u8;
                            pending_asm_hook = Some(if side == 0 {
                                skel_flags::KIND_MARIO_WING_LEFT
                            } else {
                                skel_flags::KIND_MARIO_WING_RIGHT
                            });
                        }
                        _ => {}
                    }
                }
                continue;
            }

            let cur_parent = *parent_stack.last().unwrap_or(&initial_parent);
            let (sw_kind, sw_case, rewind_flag) =
                Self::advance_switch_branch(&mut switch_stack, &mut open_switches);

            if let Some(args) = extract_args(l, "GEO_ANIMATED_PART") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let mesh = self.resolve_dl_mesh(p[4], sw_case == 0);
                    let layer = crate::capa_a_numero(p[0]);
                    let mut flags = rewind_flag;
                    if layer == 6 {
                        flags |= skel_flags::NODE_SHADOW_DECAL;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8: 256,
                        layer,
                        kind: skel_flags::KIND_ANIMATED_PART,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_TRANSLATE_ROTATE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 8 {
                    let mesh = self.resolve_dl_mesh(p[7], sw_case == 0);
                    let layer = crate::capa_a_numero(p[0]);
                    let mut flags = rewind_flag;
                    if layer == 6 {
                        flags |= skel_flags::NODE_SHADOW_DECAL;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8: 256,
                        layer,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [
                            deg_to_s16(parse_i16(p[4])),
                            deg_to_s16(parse_i16(p[5])),
                            deg_to_s16(parse_i16(p[6])),
                        ],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_TRANSLATE_ROTATE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 7 {
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8: 256,
                        layer: 1,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags: rewind_flag,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [
                            deg_to_s16(parse_i16(p[4])),
                            deg_to_s16(parse_i16(p[5])),
                            deg_to_s16(parse_i16(p[6])),
                        ],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_ROTATION_NODE_WITH_DL")
                .or_else(|| extract_args(l, "GEO_ROTATE_WITH_DL"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let mesh = self.resolve_dl_mesh(p[4], sw_case == 0);
                    let layer = crate::capa_a_numero(p[0]);
                    let mut flags = rewind_flag;
                    if layer == 6 {
                        flags |= skel_flags::NODE_SHADOW_DECAL;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8: 256,
                        layer,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [0, 0, 0],
                        fixed_rot: [
                            deg_to_s16(parse_i16(p[1])),
                            deg_to_s16(parse_i16(p[2])),
                            deg_to_s16(parse_i16(p[3])),
                        ],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) =
                extract_args(l, "GEO_ROTATION_NODE").or_else(|| extract_args(l, "GEO_ROTATE"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    let kind = pending_asm_hook.take().unwrap_or(skel_flags::KIND_STATIC);
                    let mut flags = rewind_flag;
                    if matches!(
                        kind,
                        skel_flags::KIND_MARIO_WING_LEFT | skel_flags::KIND_MARIO_WING_RIGHT
                    ) {
                        flags |= skel_flags::NODE_WING_CAP_ONLY;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8: 256,
                        layer: 1,
                        kind,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [0, 0, 0],
                        fixed_rot: [
                            deg_to_s16(parse_i16(p[1])),
                            deg_to_s16(parse_i16(p[2])),
                            deg_to_s16(parse_i16(p[3])),
                        ],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_TRANSLATE_NODE_WITH_DL")
                .or_else(|| extract_args(l, "GEO_TRANSLATE_WITH_DL"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let mesh = self.resolve_dl_mesh(p[4], sw_case == 0);
                    let layer = crate::capa_a_numero(p[0]);
                    let mut flags = rewind_flag;
                    if layer == 6 {
                        flags |= skel_flags::NODE_SHADOW_DECAL;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8: 256,
                        layer,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) =
                extract_args(l, "GEO_TRANSLATE_NODE").or_else(|| extract_args(l, "GEO_TRANSLATE"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8: 256,
                        layer: 1,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags: rewind_flag,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_SCALE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 3 {
                    let raw_q16 = parse_i32(p[1]);
                    let scale_q8 = ((raw_q16 as f32 / 65536.0) * 256.0)
                        .round()
                        .clamp(1.0, 65535.0) as u16;
                    let mesh = self.resolve_dl_mesh(p[2], sw_case == 0);
                    let layer = crate::capa_a_numero(p[0]);
                    let mut flags = rewind_flag;
                    if layer == 6 {
                        flags |= skel_flags::NODE_SHADOW_DECAL;
                    }
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8,
                        layer,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags,
                        offset: [0, 0, 0],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_SCALE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    let raw_q16 = parse_i32(p[1]);
                    let scale_q8 = ((raw_q16 as f32 / 65536.0) * 256.0)
                        .round()
                        .clamp(1.0, 65535.0) as u16;
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8,
                        layer: 1,
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags: rewind_flag,
                        offset: [0, 0, 0],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_BILLBOARD_WITH_PARAMS_AND_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let mesh = self.resolve_dl_mesh(p[4], sw_case == 0);
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh,
                        scale_q8: 256,
                        layer: crate::capa_a_numero(p[0]),
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags: rewind_flag | skel_flags::NODE_BILLBOARD,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if let Some(args) = extract_args(l, "GEO_BILLBOARD_WITH_PARAMS") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    let idx = self.push_node(SkeletonNode {
                        parent: cur_parent,
                        mesh: SkeletonNode::SIN_MALLA,
                        scale_q8: 256,
                        layer: crate::capa_a_numero(p[0]),
                        kind: skel_flags::KIND_STATIC,
                        switch_kind: sw_kind,
                        switch_case: sw_case,
                        flags: rewind_flag | skel_flags::NODE_BILLBOARD,
                        offset: [parse_i16(p[1]), parse_i16(p[2]), parse_i16(p[3])],
                        fixed_rot: [0, 0, 0],
                    });
                    pending_parent = Some(idx);
                }
            } else if extract_args(l, "GEO_BILLBOARD").is_some() {
                let idx = self.push_node(SkeletonNode {
                    parent: cur_parent,
                    mesh: SkeletonNode::SIN_MALLA,
                    scale_q8: 256,
                    layer: 1,
                    kind: skel_flags::KIND_STATIC,
                    switch_kind: sw_kind,
                    switch_case: sw_case,
                    flags: rewind_flag | skel_flags::NODE_BILLBOARD,
                    offset: [0, 0, 0],
                    fixed_rot: [0, 0, 0],
                });
                pending_parent = Some(idx);
            } else if let Some(args) = extract_args(l, "GEO_DISPLAY_LIST") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    let dl = p[1];
                    let mesh = self.resolve_dl_mesh(dl, sw_case == 0);
                    if mesh != SkeletonNode::SIN_MALLA {
                        let layer = crate::capa_a_numero(p[0]);
                        let mut flags = rewind_flag;
                        if layer == 6 {
                            flags |= skel_flags::NODE_SHADOW_DECAL;
                        }
                        if matches!(dl, "mario_cap_wings" | "mario_right_hand_cap_wings") {
                            flags |= skel_flags::NODE_WING_CAP_ONLY;
                        }
                        self.push_node(SkeletonNode {
                            parent: cur_parent,
                            mesh,
                            scale_q8: 256,
                            layer,
                            kind: skel_flags::KIND_STATIC,
                            switch_kind: sw_kind,
                            switch_case: sw_case,
                            flags,
                            offset: [0, 0, 0],
                            fixed_rot: [0, 0, 0],
                        });
                    }
                }
            } else if let Some(args) = extract_args(l, "GEO_BRANCH_AND_LINK") {
                self.walk_layout(args.trim(), cur_parent, (sw_kind, sw_case), depth + 1);
            } else if let Some(args) = extract_args(l, "GEO_BRANCH") {
                if let Some((_, dest)) = args.split_once(',') {
                    self.walk_layout(dest.trim(), cur_parent, (sw_kind, sw_case), depth + 1);
                }
            }
        }
    }

    fn advance_switch_branch(
        switch_stack: &mut [(u8, u8)],
        open_switches: &mut [Option<(u8, u8)>],
    ) -> (u8, u8, u16) {
        if let Some(Some((kind, next_idx))) = open_switches.last_mut() {
            let cur_case = *next_idx;
            *next_idx = next_idx.saturating_add(1);
            if let Some(top) = switch_stack.last_mut() {
                *top = (*kind, cur_case);
            }
            let rewind = if cur_case > 0 {
                skel_flags::NODE_REWIND_ANIM_BRANCH
            } else {
                0
            };
            return (*kind, cur_case, rewind);
        }
        let &(k, c) = switch_stack.last().unwrap_or(&(skel_flags::SWITCH_NONE, 0));
        (k, c, 0)
    }

    fn resolve_dl_mesh(&mut self, dl_raw: &str, update_rsp_light: bool) -> u16 {
        let dl = dl_raw.trim();
        if dl.is_empty()
            || dl == "NULL"
            || dl == "0"
            || (self.es_mario
                && matches!(
                    dl,
                    "mario_cap_wings_transparent"
                        | "mario_metal_cap_wings"
                        | "mario_metal_cap_wings_transparent"
                ))
        {
            return SkeletonNode::SIN_MALLA;
        }
        let Some(&base) = self.geo.por_nombre.get(dl) else {
            return SkeletonNode::SIN_MALLA;
        };
        let mesh = self.geo.especializa_con_luz(base, self.luz_rsp.as_deref());
        if update_rsp_light {
            if let Some(Some(nueva)) = self.geo.luces_finales.get(dl).cloned() {
                self.luz_rsp = Some(nueva);
            }
        }
        mesh
    }

    fn push_node(&mut self, node: SkeletonNode) -> i16 {
        let idx = self.nodes.len() as i16;
        self.nodes.push(node);
        idx
    }
}

fn intern_clip(
    raw: &RawAnimation,
    bank: &mut CompiledAnimBank,
    cache_indices: &mut HashMap<Vec<u16>, u32>,
    cache_values: &mut HashMap<Vec<i16>, u32>,
) -> AnimClipDef {
    let index_offset = *cache_indices.entry(raw.indices.clone()).or_insert_with(|| {
        let off = bank.anim_indices.len() as u32;
        bank.anim_indices.extend_from_slice(&raw.indices);
        off
    });
    let values_offset = *cache_values.entry(raw.values.clone()).or_insert_with(|| {
        let off = bank.anim_values.len() as u32;
        bank.anim_values.extend_from_slice(&raw.values);
        off
    });
    AnimClipDef {
        flags: raw.flags,
        y_trans_divisor: raw.y_trans_divisor,
        start_frame: raw.start_frame,
        loop_start: raw.loop_start,
        loop_end: raw.loop_end.max(1),
        bone_count: (raw.indices.len() / 6) as u16,
        index_offset,
        values_offset,
    }
}

fn load_all_mario_animations(decomp: &Path) -> Vec<Option<RawAnimation>> {
    let dir = decomp.join("assets/anims");
    let mut slots: Vec<Option<RawAnimation>> = vec![None; MARIO_ANIM_SLOTS];
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return slots;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }
        if let Ok(src) = std::fs::read_to_string(&p) {
            for (k, v) in parse_animations_in_src(&src) {
                if let Some(hex) = k.strip_prefix("anim_") {
                    if let Ok(id) = usize::from_str_radix(hex, 16) {
                        if id < MARIO_ANIM_SLOTS {
                            slots[id] = Some(v);
                        }
                    }
                }
            }
        }
    }
    slots
}

fn load_all_actor_animation_tables(actors_dir: &Path) -> BTreeMap<String, Vec<RawAnimation>> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(actors_dir) else {
        return out;
    };
    let mut actor_dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    actor_dirs.sort();
    for actor_dir in actor_dirs {
        if !actor_dir.is_dir() {
            continue;
        }
        let Some(actor_name) = actor_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let anims_dir = actor_dir.join("anims");
        if !anims_dir.is_dir() {
            continue;
        }

        let mut combined = String::new();
        if let Ok(files) = std::fs::read_dir(&anims_dir) {
            let mut file_paths: Vec<_> = files.flatten().map(|f| f.path()).collect();
            file_paths.sort();
            for p in file_paths {
                if p.extension().and_then(|e| e.to_str()) == Some("c") {
                    if let Ok(txt) = std::fs::read_to_string(&p) {
                        combined.push_str(&txt);
                        combined.push('\n');
                    }
                }
            }
        }
        if combined.is_empty() {
            continue;
        }
        let mut parsed = parse_animations_in_src(&combined);
        if parsed.is_empty() {
            continue;
        }

        let mut ordered = Vec::new();
        if let Ok(table_src) = std::fs::read_to_string(anims_dir.join("table.inc.c")) {
            if let Some(body) = MeshCompiler::cuerpo_del_array(&table_src) {
                for item in body.split(',') {
                    let sym = crate::sin_comentarios(item)
                        .trim()
                        .trim_start_matches('&')
                        .trim()
                        .to_string();
                    if sym.is_empty() || sym == "NULL" || sym == "0" {
                        continue;
                    }
                    if let Some(anim) = parsed.get(&sym).cloned() {
                        ordered.push(anim);
                    }
                }
            }
        }
        if ordered.is_empty() {
            let mut ks: Vec<String> = parsed.keys().cloned().collect();
            ks.sort();
            for k in ks {
                if let Some(a) = parsed.remove(&k) {
                    ordered.push(a);
                }
            }
        }
        if !ordered.is_empty() {
            out.insert(actor_name.to_string(), ordered);
        }
    }
    out
}

fn extract_args<'a>(linea: &'a str, nodo: &str) -> Option<&'a str> {
    let resto = linea.strip_prefix(nodo)?;
    let dentro = resto.trim_start().strip_prefix('(')?;
    let mut nivel = 1_i32;
    for (i, c) in dentro.char_indices() {
        match c {
            '(' => nivel += 1,
            ')' => {
                nivel -= 1;
                if nivel == 0 {
                    return Some(&dentro[..i]);
                }
            }
            _ => {}
        }
    }
    None
}

fn parse_i16(s: &str) -> i16 {
    parse_i32(s) as i16
}

fn parse_i32(s: &str) -> i32 {
    let s = s.trim();
    s.strip_prefix("0x")
        .and_then(|h| i32::from_str_radix(h, 16).ok())
        .or_else(|| s.parse::<i32>().ok())
        .unwrap_or(0)
}

fn deg_to_s16(deg: i16) -> i16 {
    (((i32::from(deg)) << 15) / 180) as i16
}
