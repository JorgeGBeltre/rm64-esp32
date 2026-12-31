//! Compilación estática de cuadros 3D (`struct Painting` en `painting.inc.c`) y superficies de
//! agua, lava, cascadas y neblina (`WATER_BOXES` + `movtext.inc.c`) a mallas `MeshHeader`
//! nativas para `assets.bin` (ADR-009).

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use rm64_assets::{mesh_flags, tex_flags, MeshHeader, ModelPart, Vertex};
use rm64_core::level::LevelId;

use crate::geo_compiler::Pieza;
use crate::mesh_compiler::{MetaVertice, TexturaActiva};
use crate::Geometria;

/// Prefijo de nombre de display list sintética para activar `ModelPart::PART_UV_SCROLL`.
pub const PREFIJO_MOVTEX_DL: &str = "__movtex_";

/// Añade a `geo` y `areas` todos los cuadros 3D del Castillo, HMC y TTM, además de las láminas de
/// agua/lava/cascada (`WATER_BOXES` + `castle_grounds_movtex_tris_waterfall`).
pub fn inject_paintings_and_water(
    decomp: &Path,
    geo: &mut Geometria,
    areas: &mut Vec<(u8, u8, Vec<Pieza>)>,
) {
    let mut por_area: BTreeMap<(u8, u8), Vec<Pieza>> = BTreeMap::new();

    // 1. Cuadros 3D de cursos (`CastleInside` áreas 1/2/3, `Hmc` área 1, `Ttm` área 1).
    compile_painting_file(
        &decomp.join("levels/castle_inside/painting.inc.c"),
        LevelId::CastleInside as u8,
        &mut por_area,
        geo,
    );
    compile_painting_file(
        &decomp.join("levels/hmc/areas/1/painting.inc.c"),
        LevelId::Hmc as u8,
        &mut por_area,
        geo,
    );
    compile_painting_file(
        &decomp.join("levels/ttm/areas/1/painting.inc.c"),
        LevelId::Ttm as u8,
        &mut por_area,
        geo,
    );

    // 2. Cascada icónica junto al puente del Castillo de Peach (`castle_grounds_movtex_tris_waterfall`).
    compile_castle_grounds_waterfall(decomp, &mut por_area, geo);

    // 3. Superficies translúcidas animadas de agua/foso/lago/lava a partir de `WATER_BOXES`.
    compile_all_water_boxes(&mut por_area, geo);

    for ((nivel, area), nuevas) in por_area {
        if let Some((_, _, piezas)) = areas.iter_mut().find(|(l, a, _)| *l == nivel && *a == area) {
            piezas.extend(nuevas);
        } else {
            areas.push((nivel, area, nuevas));
        }
    }
}

/// Parsea `struct Painting` y sus arrays `const Texture *const ...[]` de un fichero `painting.inc.c`.
fn compile_painting_file(
    path: &Path,
    level_id: u8,
    por_area: &mut BTreeMap<(u8, u8), Vec<Pieza>>,
    geo: &mut Geometria,
) {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return;
    };
    let clean = crate::sin_comentarios(&raw);

    // 1. Mapa `array_texturas -> Vec<simbolo_textura>`.
    let mut tex_arrays: HashMap<String, Vec<String>> = HashMap::new();
    for (idx, _) in clean.match_indices("Texture *const ") {
        let rest = &clean[idx + "Texture *const ".len()..];
        let Some(br) = rest.find('[') else {
            continue;
        };
        let arr_name = rest[..br].trim().to_string();
        let Some(open_brace) = rest.find('{') else {
            continue;
        };
        let after_brace = &rest[open_brace + 1..];
        let Some(close_brace) = after_brace.find('}') else {
            continue;
        };
        let syms: Vec<String> = after_brace[..close_brace]
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
        if !syms.is_empty() {
            tex_arrays.insert(arr_name, syms);
        }
    }

    // 2. Cada `struct Painting <nombre> = { ... };`.
    for (idx, _) in clean.match_indices("struct Painting ") {
        let rest = &clean[idx + "struct Painting ".len()..];
        let Some(eq) = rest.find('=') else {
            continue;
        };
        let name = rest[..eq].trim();
        let after_eq = &rest[eq + 1..];
        let Some(open_b) = after_eq.find('{') else {
            continue;
        };
        let body_start = &after_eq[open_b + 1..];
        let Some(close_b) = body_start.find('}') else {
            continue;
        };
        let fields: Vec<&str> = body_start[..close_b].split(',').map(str::trim).collect();
        // `struct Painting` (`src/game/paintings.h:39-135`) tiene exactamene 39 campos escalares:
        // `[29] = textureArray`, `[30] = textureWidth`, `[31] = textureHeight`, `[34] = alpha`, `[38] = size`.
        if fields.len() < 35 {
            continue;
        }

        let Some(painting_id) = parse_c_int(fields[0]) else {
            continue;
        };
        let image_count = parse_c_int(fields[1]).unwrap_or(2).clamp(1, 2) as usize;
        let pitch_deg = parse_c_float(fields[7]).unwrap_or(0.0);
        let yaw_deg = parse_c_float(fields[8]).unwrap_or(0.0);
        let pos_x = parse_c_float(fields[9]).unwrap_or(0.0);
        let pos_y = parse_c_float(fields[10]).unwrap_or(0.0);
        let pos_z = parse_c_float(fields[11]).unwrap_or(0.0);
        let tex_arr_sym = fields[29];
        let tex_w = parse_c_int(fields[30]).unwrap_or(64).clamp(16, 128) as u16;
        let tex_h = parse_c_int(fields[31]).unwrap_or(32).clamp(16, 128) as u16;
        let alpha = parse_c_int(fields[34]).unwrap_or(255).clamp(40, 255) as u8;
        let size = fields
            .get(38)
            .and_then(|s| parse_c_float(s))
            .or_else(|| fields.last().and_then(|s| parse_c_float(s)))
            .unwrap_or(614.0);

        let Some(tex_syms) = tex_arrays.get(tex_arr_sym) else {
            continue;
        };

        // En `castle_inside/painting.inc.c`, `hmc_painting` lleva `id = 0x000E` pero vive en el
        // sótano (`area = 3`, junto a `lll=4`, `ssl=5`, `ddd=7`).
        let area = if level_id == LevelId::CastleInside as u8 {
            if name == "hmc_painting" {
                3
            } else {
                match painting_id {
                    0..=3 => 1,
                    4..=7 => 3,
                    8..=13 => 2,
                    _ => 1,
                }
            }
        } else {
            1
        };

        let es_translucido = alpha < 240;
        let capa = if es_translucido {
            "LAYER_TRANSPARENT"
        } else {
            "LAYER_OPAQUE"
        };

        let dl_name = format!("__painting_{level_id}_{name}");
        let ox = pos_x.round().clamp(-32760.0, 32760.0) as i16;
        let oy = pos_y.round().clamp(-32760.0, 32760.0) as i16;
        let oz = pos_z.round().clamp(-32760.0, 32760.0) as i16;

        // Transformación local (x ∈ [0, size], y ∈ [0, size], z = 0) -> espacio relativo a
        // `(ox, oy, oz)` con pitch X y yaw Y (conservando `offset` en `Pieza` para `AGU-08`).
        let rad_p = pitch_deg.to_radians();
        let rad_y = yaw_deg.to_radians();
        let (sp, cp) = (rad_p.sin(), rad_p.cos());
        let (sy, cy) = (rad_y.sin(), rad_y.cos());
        let transform = |lx: f32, ly: f32, lz: f32| -> [i16; 3] {
            // Rotación Pitch (eje X) seguida de Yaw (eje Y), idéntica a `paintings.c:render_painting`.
            let y1 = ly * cp - lz * sp;
            let z1 = ly * sp + lz * cp;
            let x2 = lx * cy + z1 * sy;
            let z2 = -lx * sy + z1 * cy;
            // Pequeño avance de +4 u sobre la normal para evitar Z-fighting con el marco del muro.
            let nx = sy * cp * 4.0;
            let ny = -sp * 4.0;
            let nz = cy * cp * 4.0;
            [
                ((pos_x - f32::from(ox)) + x2 + nx)
                    .round()
                    .clamp(-32760.0, 32760.0) as i16,
                ((pos_y - f32::from(oy)) + y1 + ny)
                    .round()
                    .clamp(-32760.0, 32760.0) as i16,
                ((pos_z - f32::from(oz)) + z2 + nz)
                    .round()
                    .clamp(-32760.0, 32760.0) as i16,
            ]
        };

        let mut verts = Vec::with_capacity(image_count * 4);
        let mut metas = Vec::with_capacity(image_count * 4);
        let mut idxs = Vec::with_capacity(image_count * 6);

        let strips = image_count.min(tex_syms.len());
        for (s, tex_sym) in tex_syms.iter().enumerate().take(strips) {
            let y0 = (size * s as f32) / strips as f32;
            let y1 = (size * (s + 1) as f32) / strips as f32;
            let base = verts.len() as u16;
            let p0 = transform(0.0, y0, 0.0);
            let p1 = transform(size, y0, 0.0);
            let p2 = transform(size, y1, 0.0);
            let p3 = transform(0.0, y1, 0.0);
            let u_max = ((tex_w.saturating_sub(1)) as i16) * 32;
            let v_max = ((tex_h.saturating_sub(1)) as i16) * 32;
            let uvs = [[0, v_max], [u_max, v_max], [u_max, 0], [0, 0]];
            for (pt, uv) in [p0, p1, p2, p3].into_iter().zip(uvs) {
                verts.push(Vertex {
                    pos: pt,
                    uv,
                    color: [0xEE, 0xEE, 0xEE, alpha],
                    light: Vertex::SIN_LUZ,
                });
                metas.push(MetaVertice {
                    iluminado: false,
                    luz_apagada_explicita: true,
                    luz: None,
                    textura: Some(TexturaActiva {
                        simbolo: tex_sym.clone(),
                        formato: "RGBA".to_string(),
                        bits: "16b".to_string(),
                        ancho: tex_w,
                        alto: tex_h,
                        byte_offset: 0,
                        flags: tex_flags::CLAMP_S | tex_flags::CLAMP_T,
                    }),
                });
            }
            idxs.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }

        if !verts.is_empty() {
            push_synthetic_mesh(
                geo,
                &dl_name,
                verts,
                metas,
                idxs,
                mesh_flags::TEXTURED | mesh_flags::TWO_SIDED,
            );
            por_area.entry((level_id, area)).or_default().push(Pieza {
                display_list: dl_name,
                capa: capa.to_string(),
                offset: [ox, oy, oz],
                escala: 1.0,
                rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                billboard: false,
                luz_heredada: None,
                rama: None,
            });
        }
    }
}

/// Genera la cascada animada `castle_grounds_movtex_tris_waterfall` (15 vértices, 17 triángulos).
fn compile_castle_grounds_waterfall(
    decomp: &Path,
    por_area: &mut BTreeMap<(u8, u8), Vec<Pieza>>,
    geo: &mut Geometria,
) {
    let path = decomp.join("levels/castle_grounds/areas/1/movtext.inc.c");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return;
    };
    let clean = crate::sin_comentarios(&raw);
    let Some(pos) = clean.find("castle_grounds_movtex_tris_waterfall") else {
        return;
    };
    let rest = &clean[pos..];
    let Some(open_b) = rest.find('{') else {
        return;
    };
    let after = &rest[open_b + 1..];
    let Some(close_b) = after.find('}') else {
        return;
    };

    let mut verts = Vec::new();
    let mut metas = Vec::new();
    for line in after[..close_b].lines() {
        let l = line.trim();
        let Some(inner) = l
            .strip_prefix("MOV_TEX_TRIS(")
            .and_then(|s| s.find(')').map(|i| &s[..i]))
        else {
            continue;
        };
        let nums: Vec<i16> = inner
            .split(',')
            .filter_map(|t| parse_c_int(t).map(|v| v as i16))
            .collect();
        if nums.len() >= 5 {
            verts.push(Vertex {
                pos: [nums[0], nums[1], nums[2]],
                uv: [nums[3].saturating_mul(512), nums[4].saturating_mul(340)],
                color: [0xD8, 0xF0, 0xFF, 0xB4],
                light: Vertex::SIN_LUZ,
            });
            metas.push(MetaVertice {
                iluminado: false,
                luz_apagada_explicita: true,
                luz: None,
                textura: Some(TexturaActiva {
                    simbolo: "texture_waterbox_water".to_string(),
                    formato: "RGBA".to_string(),
                    bits: "16b".to_string(),
                    ancho: 32,
                    alto: 32,
                    byte_offset: 0,
                    flags: tex_flags::DECAL,
                }),
            });
        }
    }
    if verts.len() < 15 {
        return;
    }

    let idxs: Vec<u16> = vec![
        0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 6, 3, 7, 6, 4, 5, 9, 4, 9, 8, 5, 6, 9, 6, 10, 9,
        6, 7, 10, 8, 9, 12, 8, 12, 11, 9, 10, 13, 9, 13, 12, 10, 7, 14, 10, 14, 13,
    ];
    let dl_name = format!("{PREFIJO_MOVTEX_DL}castle_grounds_waterfall");
    push_synthetic_mesh(
        geo,
        &dl_name,
        verts,
        metas,
        idxs,
        mesh_flags::TEXTURED | mesh_flags::TWO_SIDED,
    );
    por_area
        .entry((LevelId::CastleGrounds as u8, 1))
        .or_default()
        .push(Pieza {
            display_list: dl_name,
            capa: "LAYER_TRANSPARENT".to_string(),
            offset: [0, 0, 0],
            escala: 1.0,
            rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
            billboard: false,
            luz_heredada: None,
            rama: None,
        });
}

/// Genera láminas translúcidas animadas (`PART_UV_SCROLL`) para todas las `WATER_BOXES` de SM64.
fn compile_all_water_boxes(por_area: &mut BTreeMap<(u8, u8), Vec<Pieza>>, geo: &mut Geometria) {
    for raw_lvl in 1..=36_u8 {
        let Some(lvl) = LevelId::from_u8(raw_lvl) else {
            continue;
        };
        let Some(folder) = lvl.folder() else {
            continue;
        };
        // `Sa` (The Secret Aquarium) es una pecera cerrada entera bajo el agua: su techo no es una
        // lámina superficial visible.
        if matches!(lvl, LevelId::Sa) {
            continue;
        }

        for area in 1..=4_u8 {
            let boxes: Vec<_> = rm64_assets::collision::WATER_BOXES
                .iter()
                .filter(|(f, a, ..)| *f == folder && *a == area)
                .collect();
            if boxes.is_empty() {
                continue;
            }

            let (tex_sym, color) = match lvl {
                LevelId::Lll | LevelId::Bitfs => {
                    ("texture_waterbox_lava", [0xFF, 0x70, 0x20, 0xDC])
                }
                LevelId::Jrb | LevelId::Ddd => {
                    ("texture_waterbox_jrb_water", [0x64, 0xC4, 0xDC, 0x9E])
                }
                _ => ("texture_waterbox_water", [0x74, 0xBC, 0xFF, 0x96]),
            };

            for (box_idx, &&(_, _, box_type, raw_x1, raw_z1, raw_x2, raw_z2, wb_y)) in
                boxes.iter().enumerate()
            {
                let x1 = raw_x1.min(raw_x2);
                let x2 = raw_x1.max(raw_x2);
                let z1 = raw_z1.min(raw_z2);
                let z2 = raw_z1.max(raw_z2);
                if x2 <= x1 || z2 <= z1 {
                    continue;
                }
                let es_gas = box_type >= rm64_assets::collision::WATER_TYPE_LIMIT;
                if es_gas && !(matches!(lvl, LevelId::Hmc) && box_type == 50) {
                    // En SM64 solo `HMC` (`id = 50`) es una nube visible de gas tóxico; `HMC` `51`
                    // es un duplicado a 3 u, `JRB` `51` es neblina opcional del Acto 1 (cubierta por
                    // `atmosphere.rs`) y `SSL` `51..52` son disparadores ambientales de arena.
                    continue;
                }
                let (box_tex, box_col, fmt_tex) = if es_gas {
                    ("texture_waterbox_mist", [0xD4, 0xDC, 0x58, 0x78], "IA")
                } else {
                    (tex_sym, color, "RGBA")
                };

                let mut verts = Vec::with_capacity(4);
                let mut metas = Vec::with_capacity(4);
                let tile_u = (((i32::from(x2) - i32::from(x1)) / 512).clamp(1, 16) * 1024) as i16;
                let tile_v = (((i32::from(z2) - i32::from(z1)) / 512).clamp(1, 16) * 1024) as i16;
                let pts = [
                    ([x1, wb_y, z1], [0, 0]),
                    ([x1, wb_y, z2], [0, tile_v]),
                    ([x2, wb_y, z2], [tile_u, tile_v]),
                    ([x2, wb_y, z1], [tile_u, 0]),
                ];
                for (pos, uv) in pts {
                    verts.push(Vertex {
                        pos,
                        uv,
                        color: box_col,
                        light: Vertex::SIN_LUZ,
                    });
                    metas.push(MetaVertice {
                        iluminado: false,
                        luz_apagada_explicita: true,
                        luz: None,
                        textura: Some(TexturaActiva {
                            simbolo: box_tex.to_string(),
                            formato: fmt_tex.to_string(),
                            bits: "16b".to_string(),
                            ancho: 32,
                            alto: 32,
                            byte_offset: 0,
                            flags: if es_gas { 0 } else { tex_flags::DECAL },
                        }),
                    });
                }
                let idxs = vec![0, 1, 2, 0, 2, 3];
                let dl_name = format!("{PREFIJO_MOVTEX_DL}water_{raw_lvl}_{area}_{box_idx}");
                push_synthetic_mesh(
                    geo,
                    &dl_name,
                    verts,
                    metas,
                    idxs,
                    mesh_flags::TEXTURED | mesh_flags::TWO_SIDED,
                );
                por_area.entry((raw_lvl, area)).or_default().push(Pieza {
                    display_list: dl_name,
                    capa: "LAYER_TRANSPARENT".to_string(),
                    offset: [0, 0, 0],
                    escala: 1.0,
                    rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                    billboard: false,
                    luz_heredada: None,
                    rama: Some(("__water_box".to_string(), box_idx as u16)),
                });
            }
        }
    }
}

/// Genera la malla circular translúcida `__rm64_mario_shadow_dl` (`GEO_SHADOW_CIRCLE_PLAYER`,
/// radio `52 u`, 10 sectores sobre `XZ`) para proyectar la sombra de Mario sobre tierra y fondo marino.
pub fn inject_mario_shadow_mesh(geo: &mut Geometria) -> String {
    const SECTORES: usize = 10;
    const RADIO: f32 = 52.0;
    let dl_name = "__rm64_mario_shadow_dl".to_string();
    let mut verts = Vec::with_capacity(SECTORES + 1);
    let mut metas = Vec::with_capacity(SECTORES + 1);
    let mut idxs = Vec::with_capacity(SECTORES * 3);

    // Centro más oscuro y borde ligeramente más suave para imitar el disco `IA8` de `shadow.c`.
    verts.push(Vertex {
        pos: [0, 0, 0],
        uv: [0, 0],
        color: [0x0C, 0x10, 0x18, 0x7A],
        light: Vertex::SIN_LUZ,
    });
    metas.push(MetaVertice {
        iluminado: false,
        luz_apagada_explicita: true,
        luz: None,
        textura: None,
    });
    for i in 0..SECTORES {
        let ang = (i as f32) * (core::f32::consts::TAU / SECTORES as f32);
        let x = (ang.cos() * RADIO) as i16;
        let z = (ang.sin() * RADIO) as i16;
        verts.push(Vertex {
            pos: [x, 0, z],
            uv: [0, 0],
            color: [0x10, 0x14, 0x1E, 0x64],
            light: Vertex::SIN_LUZ,
        });
        metas.push(MetaVertice {
            iluminado: false,
            luz_apagada_explicita: true,
            luz: None,
            textura: None,
        });
        let curr = (i + 1) as u16;
        let next = ((i + 1) % SECTORES + 1) as u16;
        idxs.extend_from_slice(&[0, next, curr]);
    }
    push_synthetic_mesh(geo, &dl_name, verts, metas, idxs, mesh_flags::TWO_SIDED);
    dl_name
}

/// Sintetiza la malla `MODEL_RR_FLYING_CARPET` (`0x37` en `LevelId::Rr`, `GEO-09` / `AGU-09`) a
/// partir de `flying_carpet_static_vertex_data` (`levels/rr/flying_carpet/model.inc.c`, 21 vértices,
/// 24 triángulos con `texture_quarter_flying_carpet` `32×32` `RGBA16`).
pub fn inject_rr_flying_carpet_model(decomp: &Path, geo: &mut Geometria) -> Option<String> {
    let path = decomp.join("levels/rr/flying_carpet/model.inc.c");
    let raw = std::fs::read_to_string(path).ok()?;
    let clean = crate::sin_comentarios(&raw);
    let pos = clean.find("flying_carpet_static_vertex_data")?;
    let rest = &clean[pos..];
    let open_b = rest.find('{')?;
    let after = &rest[open_b + 1..];
    let close_b = after.find('}')?;
    let nums: Vec<i16> = after[..close_b]
        .split(',')
        .filter_map(|t| parse_c_int(t).map(|v| v as i16))
        .collect();
    if nums.len() < 21 * 4 {
        return None;
    }

    let mut verts = Vec::with_capacity(21);
    let mut metas = Vec::with_capacity(21);
    for row in nums.as_chunks::<4>().0.iter().take(21) {
        verts.push(Vertex {
            pos: [row[0], 0, row[1]],
            uv: [row[2], row[3]],
            color: [0xEE, 0xEE, 0xEE, 0xFF],
            light: Vertex::SIN_LUZ,
        });
        metas.push(MetaVertice {
            iluminado: false,
            luz_apagada_explicita: true,
            luz: None,
            textura: Some(TexturaActiva {
                simbolo: "texture_quarter_flying_carpet".to_string(),
                formato: "RGBA".to_string(),
                bits: "16b".to_string(),
                ancho: 32,
                alto: 32,
                byte_offset: 0,
                flags: tex_flags::CLAMP_S | tex_flags::CLAMP_T,
            }),
        });
    }

    const HALF_TRIS: [u16; 36] = [
        0, 1, 3, 3, 1, 4, 1, 2, 4, 4, 2, 5, 3, 4, 6, 6, 4, 7, 4, 5, 7, 7, 5, 8, 6, 7, 9, 9, 7, 10,
        7, 8, 10, 10, 8, 11,
    ];
    let mut idxs = Vec::with_capacity(72);
    idxs.extend_from_slice(&HALF_TRIS);
    for &i in &HALF_TRIS {
        idxs.push(i + 9);
    }

    let dl_name = "__rr_flying_carpet_dl".to_string();
    push_synthetic_mesh(
        geo,
        &dl_name,
        verts,
        metas,
        idxs,
        mesh_flags::TEXTURED | mesh_flags::TWO_SIDED,
    );
    Some(dl_name)
}

fn push_synthetic_mesh(
    geo: &mut Geometria,
    dl_name: &str,
    verts: Vec<Vertex>,
    metas: Vec<MetaVertice>,
    idxs: Vec<u16>,
    flags: u16,
) {
    let Ok(mesh_id) = u16::try_from(geo.meshes.len()) else {
        return;
    };
    let vertex_start = geo.vertices.len() as u32;
    let vertex_count = verts.len() as u32;
    let index_start = geo.indices.len() as u32;
    let index_count = idxs.len() as u32;

    geo.vertices.extend(verts);
    geo.meta_vertices.extend(metas);
    geo.indices.extend(idxs);
    geo.meshes.push(MeshHeader {
        mesh_id,
        flags,
        light: MeshHeader::SIN_LUZ,
        _pad: 0,
        vertex_start,
        vertex_count,
        index_start,
        index_count,
    });
    geo.luz_de_malla.push(None);
    geo.origen_de_malla.push((None, 1));
    geo.por_nombre.insert(dl_name.to_string(), mesh_id);
}

fn parse_c_int(s: &str) -> Option<i32> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i32::from_str_radix(hex, 16).ok()
    } else {
        t.parse::<i32>().ok()
    }
}

fn parse_c_float(s: &str) -> Option<f32> {
    let t = s.trim().trim_end_matches('f').trim_end_matches('F');
    t.parse::<f32>().ok()
}
