//! Extracción sin ROM de la cabeza 3D elástica interactiva de Mario (`src/goddard/dynlists/`).
//!
//! Parsea directamente las 6 submallas originales de Giles Goddard (`dynlist_mario_face.c`,
//! `dynlists_mario_eyes.c`, `dynlists_mario_eyebrows_mustache.c`) y los grupos de pesos
//! `SetSkinWeight` de `dynlist_mario_master.c`:
//! - Transforma ojos, cejas y bigote al espacio unificado de la cabeza usando la matemática exacta
//!   de `gd_rot_mat_about_vec` (`src/goddard/gd_math.c:122`).
//! - Desdobla únicamente los vértices compartidos por triángulos de materiales distintos (p. ej.
//!   gorra roja frente al emblema blanco `'M'` o piel frente al pelo) replicando sus pesos
//!   `SetSkinWeight`, para que los bordes de color sean nítidos sin rasgar la piel al estirarla.
//! - Calcula normales suaves por vértice para iluminación Gouraud en tiempo real.

use std::collections::HashMap;
use std::path::Path;

use rm64_assets::{GoddardBaseVertex, GoddardJointDef, GoddardSkinWeight};

use crate::mesh_compiler::MeshCompiler;

/// Geometría y articulaciones compiladas de la cabeza 3D de Mario (Goddard).
#[derive(Default)]
pub struct GoddardCompiled {
    pub vertices: Vec<GoddardBaseVertex>,
    pub indices: Vec<u16>,
    pub joints: Vec<GoddardJointDef>,
    pub weights: Vec<GoddardSkinWeight>,
}

/// Materiales exactos de `dynlist_mario_face.c` (`SetId(0..=7)`, `CAR-16`).
const FACE_MATERIALS: [[u8; 3]; 8] = [
    [255, 255, 255], // 0: Dientes (1.0, 1.0, 1.0)
    [225, 154, 104], // 1: Piel (0.883, 0.602, 0.408)
    [92, 0, 0],      // 2: Sombra trasera gorra (0.362, 0.0, 0.0)
    [255, 255, 255], // 3: Emblema blanco gorra (1.0, 1.0, 1.0)
    [255, 255, 255], // 4: Esclerótica blanca (1.0, 1.0, 1.0)
    [92, 0, 0],      // 5: Pelo de Mario (0.362, 0.0, 0.0)
    [134, 0, 0],     // 6: Interior boca (0.526, 0.0, 0.0)
    [255, 0, 0],     // 7: Gorra roja pura (1.0, 0.0, 0.0)
];

/// Materiales exactos de `dynlists_mario_eyes.c` (`SetId(0..=3)`, `CAR-16`).
const EYE_MATERIALS: [[u8; 3]; 4] = [
    [0, 74, 255],    // 0: Borde azul intenso
    [0, 147, 255],   // 1: Iris azul celeste (0.0, 0.576, 1.0)
    [0, 0, 0],       // 2: Pupila negra pura (0.0, 0.0, 0.0)
    [255, 255, 255], // 3: Brillo blanco pupila
];

/// Color negro puro de cejas y bigote (`dynlists_mario_eyebrows_mustache.c`: `(0, 0, 0)`, `CAR-16`).
const HAIR_DARK_RGB: [u8; 3] = [0, 0, 0];

struct SubShapeSpec<'a> {
    part: u8,
    vtx_sym: &'a str,
    face_sym: &'a str,
    mats: &'a [[u8; 3]],
    transform: [[f32; 4]; 4],
}

/// Extrae el modelo completo de Goddard desde `$RM64_DECOMP/src/goddard/dynlists`.
#[must_use]
pub fn extract_goddard_head(decomp: &Path) -> GoddardCompiled {
    let dir = decomp.join("src/goddard/dynlists");
    let Ok(face_src) = std::fs::read_to_string(dir.join("dynlist_mario_face.c")) else {
        return GoddardCompiled::default();
    };
    let Ok(eyes_src) = std::fs::read_to_string(dir.join("dynlists_mario_eyes.c")) else {
        return GoddardCompiled::default();
    };
    let Ok(brows_src) = std::fs::read_to_string(dir.join("dynlists_mario_eyebrows_mustache.c"))
    else {
        return GoddardCompiled::default();
    };
    let Ok(master_src) = std::fs::read_to_string(dir.join("dynlist_mario_master.c")) else {
        return GoddardCompiled::default();
    };

    let combined = format!("{face_src}\n{eyes_src}\n{brows_src}");

    // Transformaciones exactas de reposo de `dynlist_mario_master.c`:
    // Ojo derecho: joint(184.483, -178.885, 82.485) * net(rot=(90, 180, 0), off=(29.7, 192.4, -3.0))
    let m_eye_r = gd_mul(
        &gd_mtx([184.483, -178.885, 82.485], [0.0, 0.0, 0.0]),
        &gd_mtx([90.0, 180.0, 0.0], [29.7, 192.4, -3.0]),
    );
    // Ojo izquierdo: joint(-6.873, 0.206, -97.461) * net(rot=(-90, 0, 0), off=(-29.0, 192.3, -2.0))
    let m_eye_l = gd_mul(
        &gd_mtx([-6.873, 0.206, -97.461], [0.0, 0.0, 0.0]),
        &gd_mtx([-90.0, 0.0, 0.0], [-29.0, 192.3, -2.0]),
    );
    let m_brow_r = gd_mtx([0.0, 0.0, 0.0], [20.8, 0.0, -8.5]);
    let m_brow_l = gd_mtx([0.0, 0.0, 0.0], [-18.5, 0.0, -1.0]);
    let m_mustache = gd_mtx([0.02, -0.002, 0.04], [0.0, 0.0, 0.0]);

    let specs = [
        SubShapeSpec {
            part: 0,
            vtx_sym: "mario_Face_VtxData",
            face_sym: "mario_Face_FaceData",
            mats: &FACE_MATERIALS,
            transform: gd_mtx([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        },
        SubShapeSpec {
            part: 1,
            vtx_sym: "verts_mario_eye_right",
            face_sym: "facedata_mario_eye_right",
            mats: &EYE_MATERIALS,
            transform: m_eye_r,
        },
        SubShapeSpec {
            part: 2,
            vtx_sym: "verts_mario_eye_left",
            face_sym: "facedata_mario_eye_left",
            mats: &EYE_MATERIALS,
            transform: m_eye_l,
        },
        SubShapeSpec {
            part: 3,
            vtx_sym: "verts_mario_eyebrow_right",
            face_sym: "facedata_mario_eyebrow_right",
            mats: &[HAIR_DARK_RGB],
            transform: m_brow_r,
        },
        SubShapeSpec {
            part: 4,
            vtx_sym: "verts_mario_eyebrow_left",
            face_sym: "facedata_mario_eyebrow_left",
            mats: &[HAIR_DARK_RGB],
            transform: m_brow_l,
        },
        SubShapeSpec {
            part: 5,
            vtx_sym: "verts_mario_mustache",
            face_sym: "facedata_mario_mustache",
            mats: &[HAIR_DARK_RGB],
            transform: m_mustache,
        },
    ];

    let mut out = GoddardCompiled::default();
    // Mapa `(part, orig_vtx) -> Vec<global_vtx_idx>` para replicar pesos en vértices de costura.
    let mut replicas: HashMap<(u8, u16), Vec<u16>> = HashMap::new();

    for spec in &specs {
        let raw_verts = parse_triples_i16(&combined, spec.vtx_sym);
        let raw_faces = parse_quads_u16(&combined, spec.face_sym);
        if raw_verts.is_empty() || raw_faces.is_empty() {
            continue;
        }

        let xformed: Vec<[f32; 3]> = raw_verts
            .iter()
            .map(|&v| {
                gd_apply(
                    &spec.transform,
                    [f32::from(v[0]), f32::from(v[1]), f32::from(v[2])],
                )
            })
            .collect();

        // Normales suaves por vértice original de la submalla (independientes de las costuras de color).
        let mut norm_acc = vec![[0.0_f32; 3]; xformed.len()];
        for &[_mat, i0, i1, i2] in &raw_faces {
            let (Some(&p0), Some(&p1), Some(&p2)) = (
                xformed.get(i0 as usize),
                xformed.get(i1 as usize),
                xformed.get(i2 as usize),
            ) else {
                continue;
            };
            let ux = p1[0] - p0[0];
            let uy = p1[1] - p0[1];
            let uz = p1[2] - p0[2];
            let vx = p2[0] - p0[0];
            let vy = p2[1] - p0[1];
            let vz = p2[2] - p0[2];
            let nx = uy * vz - uz * vy;
            let ny = uz * vx - ux * vz;
            let nz = ux * vy - uy * vx;
            for idx in [i0 as usize, i1 as usize, i2 as usize] {
                norm_acc[idx][0] += nx;
                norm_acc[idx][1] += ny;
                norm_acc[idx][2] += nz;
            }
        }

        let mut split_map: HashMap<(u16, u8), u16> = HashMap::new();
        for &[mat_raw, i0, i1, i2] in &raw_faces {
            if usize::from(i0) >= xformed.len()
                || usize::from(i1) >= xformed.len()
                || usize::from(i2) >= xformed.len()
            {
                continue;
            }
            let mat_idx = (mat_raw as usize).min(spec.mats.len() - 1) as u8;
            let rgb = spec.mats[mat_idx as usize];

            let mut tri_out = [0_u16; 3];
            for (k, orig_i) in [i0, i1, i2].into_iter().enumerate() {
                let g_idx = *split_map.entry((orig_i, mat_idx)).or_insert_with(|| {
                    let idx = out.vertices.len() as u16;
                    let p = xformed[orig_i as usize];
                    let n = norm_acc[orig_i as usize];
                    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                    let normal = if len > 1e-5 {
                        [
                            ((n[0] / len) * 127.0).round().clamp(-127.0, 127.0) as i8,
                            ((n[1] / len) * 127.0).round().clamp(-127.0, 127.0) as i8,
                            ((n[2] / len) * 127.0).round().clamp(-127.0, 127.0) as i8,
                            127,
                        ]
                    } else {
                        [0, 0, 127, 127]
                    };
                    out.vertices.push(GoddardBaseVertex {
                        pos: [
                            p[0].round().clamp(-32_000.0, 32_000.0) as i16,
                            p[1].round().clamp(-32_000.0, 32_000.0) as i16,
                            p[2].round().clamp(-32_000.0, 32_000.0) as i16,
                        ],
                        part: spec.part,
                        mat_id: mat_idx,
                        normal,
                        color: [rgb[0], rgb[1], rgb[2], 255],
                    });
                    replicas.entry((spec.part, orig_i)).or_default().push(idx);
                    idx
                });
                tri_out[k] = g_idx;
            }
            out.indices.extend_from_slice(&tri_out);
        }
    }

    // Extraemos todas las articulaciones elásticas con pesos `SetSkinWeight` de `dynlist_mario_master.c`.
    parse_master_joints(&master_src, &replicas, &mut out);
    out
}

fn parse_master_joints(
    master_src: &str,
    replicas: &HashMap<(u8, u16), Vec<u16>>,
    out: &mut GoddardCompiled,
) {
    let mut part_actual = 0_u8;
    let mut joint_nombre = String::new();
    let mut pesos_actuales: Vec<(u16, f32)> = Vec::new();

    let vuelca_joint = |nombre: &str,
                        part: u8,
                        pesos: &[(u16, f32)],
                        replicas: &HashMap<(u8, u16), Vec<u16>>,
                        out: &mut GoddardCompiled| {
        if nombre.is_empty() || pesos.is_empty() {
            return;
        }
        let Some((kind, grab_radius)) = clasifica_joint(nombre) else {
            return;
        };

        let weight_start = out.weights.len() as u16;
        let mut cx = 0.0_f32;
        let mut cy = 0.0_f32;
        let mut cz = 0.0_f32;
        let mut w_sum = 0.0_f32;

        for &(orig_vtx, pct) in pesos {
            let w_norm = (pct / 100.0).clamp(0.0, 1.0);
            let w_q8 = (w_norm * 256.0).round().clamp(1.0, 256.0) as u16;
            let Some(copias) = replicas.get(&(part, orig_vtx)) else {
                continue;
            };
            if let Some(&primero) = copias.first() {
                let p = out.vertices[primero as usize].pos;
                let w2 = w_norm * w_norm;
                cx += f32::from(p[0]) * w2;
                cy += f32::from(p[1]) * w2;
                cz += f32::from(p[2]) * w2;
                w_sum += w2;
            }
            for &g_idx in copias {
                out.weights.push(GoddardSkinWeight {
                    vtx_idx: g_idx,
                    weight_q8: w_q8,
                });
            }
        }

        let weight_count = (out.weights.len() as u16).saturating_sub(weight_start);
        if weight_count == 0 || w_sum <= 1e-4 {
            out.weights.truncate(weight_start as usize);
            return;
        }

        out.joints.push(GoddardJointDef {
            init_pos: [
                (cx / w_sum).round() as i16,
                (cy / w_sum).round() as i16,
                (cz / w_sum).round() as i16,
            ],
            part,
            kind,
            weight_start,
            weight_count,
            grab_radius,
            _pad: 0,
        });
    };

    for raw_line in master_src.lines() {
        let limpia = crate::sin_comentarios(raw_line);
        let l = limpia.trim();
        if let Some(arg) = arg_macro(l, "SetSkinShape") {
            vuelca_joint(&joint_nombre, part_actual, &pesos_actuales, replicas, out);
            pesos_actuales.clear();
            joint_nombre.clear();
            part_actual = match arg {
                "DYNOBJ_MARIO_RIGHT_EYEBROW_SHAPE" => 3,
                "DYNOBJ_MARIO_LEFT_EYEBROW_SHAPE" => 4,
                "DYNOBJ_MARIO_MUSTACHE_SHAPE" => 5,
                _ => 0,
            };
        } else if let Some(arg) = arg_macro(l, "MakeAttachedJoint") {
            vuelca_joint(&joint_nombre, part_actual, &pesos_actuales, replicas, out);
            pesos_actuales.clear();
            joint_nombre = arg.to_string();
        } else if l.starts_with("EndNetWithSubGroup") {
            vuelca_joint(&joint_nombre, part_actual, &pesos_actuales, replicas, out);
            pesos_actuales.clear();
            joint_nombre.clear();
        } else if let Some(arg) = arg_macro(l, "SetSkinWeight") {
            let mut it = arg.split(',');
            if let (Some(sv), Some(sw)) = (it.next(), it.next()) {
                if let (Ok(v), Ok(w)) = (sv.trim().parse::<u16>(), sw.trim().parse::<f32>()) {
                    pesos_actuales.push((v, w));
                }
            }
        }
    }
    vuelca_joint(&joint_nombre, part_actual, &pesos_actuales, replicas, out);
}

fn clasifica_joint(nombre: &str) -> Option<(u8, i16)> {
    if nombre.contains("NOSE") {
        Some((0, 175))
    } else if nombre.contains("RIGHT_EAR") {
        Some((1, 170))
    } else if nombre.contains("LEFT_EAR") {
        Some((2, 170))
    } else if nombre.contains("CAP") {
        Some((3, 210))
    } else if nombre.contains("JAW") {
        Some((4, 165))
    } else if nombre.contains("LIP") || nombre == "DYNOBJ_MARIO_UNKNOWN_140" {
        Some((5, 145))
    } else if nombre.contains("EYELID") {
        Some((6, 130))
    } else if nombre.contains("EYEBROW") {
        Some((7, 135))
    } else if nombre.contains("MUSTACHE") {
        Some((8, 155))
    } else {
        None
    }
}

fn arg_macro<'a>(linea: &'a str, nombre: &str) -> Option<&'a str> {
    let r = linea.strip_prefix(nombre)?.trim_start().strip_prefix('(')?;
    let fin = r.find(')')?;
    Some(r[..fin].trim())
}

fn parse_triples_i16(src: &str, sym: &str) -> Vec<[i16; 3]> {
    let Some(pos) = src.find(sym) else {
        return Vec::new();
    };
    let Some(cuerpo) = MeshCompiler::cuerpo_del_array(&src[pos..]) else {
        return Vec::new();
    };
    let nums = extrae_enteros(cuerpo);
    nums.as_chunks::<3>()
        .0
        .iter()
        .map(|c| [c[0] as i16, c[1] as i16, c[2] as i16])
        .collect()
}

fn parse_quads_u16(src: &str, sym: &str) -> Vec<[u16; 4]> {
    let Some(pos) = src.find(sym) else {
        return Vec::new();
    };
    let Some(cuerpo) = MeshCompiler::cuerpo_del_array(&src[pos..]) else {
        return Vec::new();
    };
    let nums = extrae_enteros(cuerpo);
    nums.as_chunks::<4>()
        .0
        .iter()
        .map(|c| [c[0] as u16, c[1] as u16, c[2] as u16, c[3] as u16])
        .collect()
}

fn extrae_enteros(s: &str) -> Vec<i32> {
    let mut out = Vec::new();
    for tok in s.split(|c: char| !c.is_ascii_digit() && c != '-') {
        if !tok.is_empty() && tok != "-" {
            if let Ok(v) = tok.parse::<i32>() {
                out.push(v);
            }
        }
    }
    out
}

/// Construye la matriz 4×4 de Goddard (`gd_rot_mat_about_vec` X -> Y -> Z + traslación).
fn gd_mtx(deg: [f32; 3], off: [f32; 3]) -> [[f32; 4]; 4] {
    let mut m = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    if deg[0] != 0.0 {
        let r = deg[0].to_radians();
        let (s, c) = r.sin_cos();
        m = gd_mul(
            &m,
            &[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, c, s, 0.0],
                [0.0, -s, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        );
    }
    if deg[1] != 0.0 {
        let r = deg[1].to_radians();
        let (s, c) = r.sin_cos();
        m = gd_mul(
            &m,
            &[
                [c, 0.0, -s, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [s, 0.0, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        );
    }
    if deg[2] != 0.0 {
        m = gd_mul(&m, &gd_rot_z(deg[2]));
    }
    m[3][0] += off[0];
    m[3][1] += off[1];
    m[3][2] += off[2];
    m
}

fn gd_rot_z(deg: f32) -> [[f32; 4]; 4] {
    let r = deg.to_radians();
    let (s, c) = r.sin_cos();
    [
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn gd_mul(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0_f32; 4]; 4];
    for (i, row_out) in out.iter_mut().enumerate() {
        for (j, cell) in row_out.iter_mut().enumerate() {
            *cell = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j] + a[i][3] * b[3][j];
        }
    }
    out
}

fn gd_apply(m: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    [
        p[0] * m[0][0] + p[1] * m[1][0] + p[2] * m[2][0] + m[3][0],
        p[0] * m[0][1] + p[1] * m[1][1] + p[2] * m[2][1] + m[3][1],
        p[0] * m[0][2] + p[1] * m[1][2] + p[2] * m[2][2] + m[3][2],
    ]
}
