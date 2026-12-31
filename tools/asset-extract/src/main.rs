//! Convierte y extrae los assets de la referencia en el blob binario propio de RM64.
//!
//! # Qué hace y qué deliberadamente no hace
//!
//! El código de referencia **interpreta** display lists del microcódigo F3D en
//! tiempo de ejecución: una máquina virtual con estado de matrices, combinadores de
//! textura y modos de render. Los ports de PC replican ese intérprete.
//!
//! RM64 no lo hace (ADR-009). Esta herramienta resuelve las mallas, colisiones y
//! comportamientos de forma estática en el PC y emite el blob binario zero-copy `assets.bin`.
//!
//! En el target (ESP32-S3) no hay código C, ni intérpretes, ni parsers de texto.

mod anim_bank;
mod anim_compiler;
mod bhv_compiler;
mod blob_writer;
mod geo_compiler;
mod goddard_extract;
mod intro_menu_extract;
mod level_compiler;
mod material_palette;
mod mesh_compiler;
mod painting_movtex;
mod rom_audio;
mod rom_textures;
mod spawn_compiler;
mod text_compiler;

use anim_compiler::AnimCursor;
use bhv_compiler::BehaviorCompiler;
use blob_writer::{BlobWriter, ExtraSections};
use geo_compiler::{GeoCompiler, Modelo};
use level_compiler::LevelCompiler;
use material_palette::{modula_rgb, MaterialPalette};
use mesh_compiler::MeshCompiler;
use rm64_assets::{
    mario_poses, AreaHeader, LightDef, MeshHeader, ModelHeader, ModelPart, Spawn, TextureDef,
    Vertex, ACTOR_GLOBAL_PHASE_1, ACTOR_GLOBAL_PHASE_2, ACTOR_GLOBAL_PHASE_3,
    LEVEL_POSE_PHASE1_BIT, LEVEL_POSE_PHASE2_BIT, MARIO_POSE_LEVEL, MODEL_LEVEL_GLOBAL,
    SKYBOX_PIXELS,
};
use std::path::{Path, PathBuf};

fn main() {
    let decomp = std::env::var("RM64_DECOMP").unwrap_or_else(|_| "../sm64".to_string());
    let decomp_path = Path::new(&decomp);

    println!(
        "asset-extract — Extractor de Assets, Colisiones, Spawns y Transpilador (M4 / M11 / M14)."
    );
    println!();
    println!("  referencia:        {decomp}");
    println!();

    let mut total_spawns = 0;
    let mut total_scripts = 0;

    let levels_dir = decomp_path.join("levels");
    let data_dir = decomp_path.join("data");

    if data_dir.exists() {
        scan_directory_recursive(&data_dir, &mut total_spawns, &mut total_scripts);
    }
    if levels_dir.exists() {
        scan_directory_recursive(&levels_dir, &mut total_spawns, &mut total_scripts);
    }

    println!("  [ADR-023] Transpilados {total_scripts} scripts de comportamiento.");
    println!("  [M14] Recorridos {total_spawns} objetos declarados en los scripts de nivel.");
    // La colisión no sale por aquí. Ver `write_archive`: la extrae `rm64-assets/build.rs`, que
    // la hornea en su propio blob junto a las cajas de agua y el índice de áreas.

    // Las display lists que un geo layout dibuja directamente. Son puntos de entrada tan
    // válidos como las que no llama nadie, y sin ellas 17 piezas se quedaban sin malla.
    let mut raices_geo = std::collections::HashSet::new();
    intro_menu_extract::register_special_dl_roots(&mut raices_geo);
    for dir in [
        &levels_dir,
        &decomp_path.join("actors"),
        &decomp_path.join("bin"),
    ] {
        recoge_raices_geo(dir, &mut raices_geo);
    }

    // La geometría: el trabajo de verdad.
    let mut geo = Geometria::default();
    if levels_dir.exists() {
        recoge_mallas(&levels_dir, None, 1, true, &raices_geo, &mut geo);
    }
    let actors_dir = decomp_path.join("actors");
    if actors_dir.exists() {
        recoge_mallas(&actors_dir, None, 1, false, &raices_geo, &mut geo);
    }
    let bin_dir = decomp_path.join("bin");
    if bin_dir.exists() {
        recoge_mallas(&bin_dir, None, 1, false, &raices_geo, &mut geo);
    }

    {
        let bytes: u64 = geo
            .texturas
            .values()
            .map(|(b, w, h)| u64::from(*w) * u64::from(*h) * u64::from(*b) / 8)
            .sum();
        let sin_tamano = geo.texturas.values().filter(|(_, w, _)| *w == 0).count();

        println!(
            "  [M11] Texturas: {} de {} mallas vinculadas, {} texturas distintas ({} sin tamano).",
            geo.con_textura,
            geo.meshes.len(),
            geo.texturas.len(),
            sin_tamano
        );
        println!(
            "  [M11] Sus pixeles ocuparian {} KiB; se resuelve paleta cromática SM64 determinista sin ROM.",
            bytes / 1024
        );
    }

    // Los modelos: qué display lists dibuja cada uno, con sus rotaciones esqueléticas y luces RSP.
    let (modelos, anim_bank) = recoge_modelos(decomp_path, &mut geo);
    let (resueltas, huerfanas) = cuenta_resolucion(&modelos, &geo.por_nombre);

    println!(
        "  [M11] Resueltos {} modelos/poses con {} piezas; {resueltas} apuntan a una malla y {huerfanas} no.",
        modelos.len(),
        modelos.iter().map(|m| m.piezas.len()).sum::<usize>(),
    );
    println!(
        "  [M17] Banco esquelético: {} esqueletos ({} nodos) y {} clips de animación ({} KiB idx + {} KiB vals).",
        anim_bank.skel_models.len(),
        anim_bank.skel_nodes.len(),
        anim_bank.anim_clips.len(),
        (anim_bank.anim_indices.len() * 2) / 1024,
        (anim_bank.anim_values.len() * 2) / 1024,
    );

    // **El blob NO se escribe dentro de la referencia.** `$RM64_DECOMP` es de solo lectura por
    // ADR-002: dejar ahí un fichero generado ensucia el árbol que sirve de especificación y
    // hace que un `git status` en la decompilación mienta.
    let out_bin = salida();
    if let Some(padre) = out_bin.parent() {
        let _ = std::fs::create_dir_all(padre);
    }

    // El terreno de cada área, más cuadros 3D (`painting.inc.c`) y láminas animadas de agua/lava.
    let mut areas_crudas = recoge_areas(decomp_path, &geo.luces_finales);
    painting_movtex::inject_paintings_and_water(decomp_path, &mut geo, &mut areas_crudas);
    let (tabla, piezas, tabla_areas) = tabla_de_modelos(&modelos, &areas_crudas, &mut geo);

    // Resolvemos albedos, texturas ROM (si hay `.z64` disponible) y luces por vértice DESPUÉS de
    // especializar las mallas con luz heredada.
    let rom_cli = ruta_rom_cli();
    let mut rom_builder =
        rom_textures::RomTextureBuilder::discover_rom_path(decomp_path, rom_cli.as_deref())
            .and_then(|ruta| {
                println!("  [M11] ROM N64 detectada: {}", ruta.display());
                rom_textures::RomTextureBuilder::load(decomp_path, &ruta)
            });
    if rom_builder.is_none() {
        println!("  [M11] Sin ROM N64 externa: usando paleta cromática determinista de respaldo.");
    }

    let paleta = MaterialPalette::from_decomp(decomp_path);
    let (luces, vertex_tex, luces_sin_resolver) =
        geo.resuelve_materiales(&paleta, rom_builder.as_mut());
    {
        let con_luz = geo
            .vertices
            .iter()
            .filter(|v| v.light != Vertex::SIN_LUZ)
            .count();
        let con_tex_real = vertex_tex
            .iter()
            .filter(|&&t| t != TextureDef::SIN_TEXTURA)
            .count();
        println!(
            "  [M11] Materiales: {} luces moduladas en tabla; {} de {} vértices con iluminación direccional ({} mallas sin símbolo).",
            luces.len(),
            con_luz,
            geo.vertices.len(),
            luces_sin_resolver
        );
        if let Some(ref rb) = rom_builder {
            println!(
                "  [M11] Atlas ROM: {} descriptores TextureDef ({} KiB RGB565), {} vértices texturizados y {} skyboxes 128×128.",
                rb.tex_defs.len(),
                rb.atlas_bytes.len() / 1024,
                con_tex_real,
                rb.skyboxes.len() / SKYBOX_PIXELS
            );
        }
    }

    println!(
        "  [M11] Compiladas {} mallas: {} vertices, {} triangulos, de {} ficheros de modelo.",
        geo.meshes.len(),
        geo.vertices.len(),
        geo.indices.len() / 3,
        geo.ficheros
    );
    println!(
        "  [M11] Terreno: {} areas con geometria.",
        tabla_areas.len()
    );
    println!(
        "  [M11] Tabla de modelos: {} entradas (nivel, modelo) con {} piezas.",
        tabla.len(),
        piezas.len()
    );

    // Y quién aparece en cada área (scripts + SPECIAL_OBJECT + MACRO_OBJECT verificados).
    let spawns = recoge_spawns(decomp_path, &ids_de_modelo(decomp_path));
    println!("  [M14] Apariciones de objeto: {}.", spawns.len());
    informe_comportamientos(&spawns);

    // Diálogos US (170 entradas) y títulos de cursos/estrellas (15 cursos + 90 actos + secretos).
    let (dialogs, course_names, text_pool) =
        text_compiler::compile_dialogs_and_courses(decomp_path);
    println!(
        "  [M15] Texto US: {} diálogos, {} entradas de cursos/estrellas ({} KiB pool).",
        dialogs.len(),
        course_names.len(),
        text_pool.len() / 1024
    );

    // Audio N64 original (`@sound ctl us`, `@sound tbl us` deduplicado y 34 secuencias `.m64`).
    let audio_rom = rom_builder
        .as_ref()
        .and_then(|rb| rom_audio::extract_rom_audio(decomp_path, rb.rom_bytes()));
    if let Some(ref ar) = audio_rom {
        let seqs_activas = ar.sequences.iter().filter(|s| s.len > 0).count();
        println!(
            "  [M16] Audio ROM US: {} zonas VADPCM ({} KiB tbl deduplicada) y {} secuencias .m64 ({} KiB).",
            ar.instruments.len(),
            ar.audio_tbl.len() / 1024,
            seqs_activas,
            ar.seq_data.len() / 1024
        );
    }

    // Fondos de portada `"SUPER MARIO 64"`/`"GAME OVER"`, tarta final `cake.png` y 7 demos N64.
    let intro_rom = intro_menu_extract::extract_intro_ending_and_demos(rom_builder.as_mut());
    if !intro_rom.title_bg_tiles.is_empty()
        || !intro_rom.cake_rgb565.is_empty()
        || !intro_rom.demos.is_empty()
    {
        println!(
            "  [M18] Portada/Final/Demos ROM: title_bg={} KiB, cake={} KiB, {} demos ({} registros).",
            (intro_rom.title_bg_tiles.len() * 2) / 1024,
            (intro_rom.cake_rgb565.len() * 2) / 1024,
            intro_rom.demos.len(),
            intro_rom.demo_records.len(),
        );
    }

    // Cabeza 3D elástica interactiva de Mario (Goddard, 100 % desde código C sin requerir ROM).
    let goddard = goddard_extract::extract_goddard_head(decomp_path);
    if !goddard.vertices.is_empty() {
        println!(
            "  [M19] Cabeza 3D Goddard: {} vértices, {} triángulos, {} articulaciones ({} pesos).",
            goddard.vertices.len(),
            goddard.indices.len() / 3,
            goddard.joints.len(),
            goddard.weights.len(),
        );
    }

    let (atlas_bytes, tex_defs, skyboxes): (&[u8], &[TextureDef], &[u16]) = match rom_builder {
        Some(ref rb) => (&rb.atlas_bytes, &rb.tex_defs, &rb.skyboxes),
        None => (&[], &[], &[]),
    };
    let slice_vertex_tex: &[u16] = if tex_defs.is_empty() {
        &[]
    } else {
        &vertex_tex
    };
    let (audio_insts, audio_seqs, audio_seq_data, audio_tbl): (
        &[rm64_assets::VadpcmInstrument],
        &[rm64_assets::SeqEntry],
        &[u8],
        &[u8],
    ) = match audio_rom {
        Some(ref ar) => (&ar.instruments, &ar.sequences, &ar.seq_data, &ar.audio_tbl),
        None => (&[], &[], &[], &[]),
    };
    let extra = ExtraSections {
        dialogs: &dialogs,
        course_names: &course_names,
        text_pool: &text_pool,
        audio_insts,
        audio_seqs,
        audio_seq_data,
        audio_tbl,
        title_bg_tiles: &intro_rom.title_bg_tiles,
        cake_rgb565: &intro_rom.cake_rgb565,
        demos: &intro_rom.demos,
        demo_records: &intro_rom.demo_records,
        goddard_verts: &goddard.vertices,
        goddard_indices: &goddard.indices,
        goddard_joints: &goddard.joints,
        goddard_weights: &goddard.weights,
        skel_models: &anim_bank.skel_models,
        skel_nodes: &anim_bank.skel_nodes,
        anim_clips: &anim_bank.anim_clips,
        anim_indices: &anim_bank.anim_indices,
        anim_values: &anim_bank.anim_values,
    };

    // **La colisión no va en este blob.** La extrae `rm64-assets/build.rs` a `collision.bin`.
    match BlobWriter::write_archive_v3(
        &out_bin,
        &geo.vertices,
        &geo.indices,
        &geo.meshes,
        &tabla,
        &piezas,
        &tabla_areas,
        &spawns,
        &luces,
        atlas_bytes,
        tex_defs,
        slice_vertex_tex,
        skyboxes,
        extra,
    ) {
        Ok(()) => {
            let bytes = std::fs::metadata(&out_bin).map(|m| m.len()).unwrap_or(0);
            println!(
                "  [ADR-009 / M11] Generado {} ({} KiB)",
                out_bin.display(),
                bytes / 1024
            );
        }
        Err(e) => eprintln!("  no se pudo escribir el blob: {e}"),
    }
}

/// Dónde se escribe el blob.
///
/// Se puede pasar por `--out`. Por defecto va a `target/assets.bin`, que es un directorio de
/// artefactos y no el árbol de la referencia.
fn salida() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map_or_else(|| PathBuf::from("target/assets.bin"), PathBuf::from)
}

/// Ruta opcional a una ROM `.z64`/`.v64`/`.n64` pasada por `--rom <ruta>`.
fn ruta_rom_cli() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == "--rom")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
}

/// La geometría de todo el juego, acumulada.
#[derive(Default)]
pub(crate) struct Geometria {
    pub(crate) vertices: Vec<rm64_assets::Vertex>,
    pub(crate) meta_vertices: Vec<mesh_compiler::MetaVertice>,
    pub(crate) indices: Vec<u16>,
    pub(crate) meshes: Vec<MeshHeader>,
    pub(crate) origen_de_malla: Vec<(Option<String>, u8)>,
    ficheros: usize,
    /// Las texturas que las mallas piden, por simbolo: `(bits, ancho, alto)`.
    texturas: std::collections::BTreeMap<String, (u32, u16, u16)>,
    /// Cuantas mallas quedaron vinculadas a una textura.
    con_textura: usize,
    /// Las definiciones de luz vistas, por simbolo.
    luces: std::collections::BTreeMap<String, rm64_assets::LightDef>,
    /// Que luz pidio cada malla, por su indice en `meshes`.
    pub(crate) luz_de_malla: Vec<Option<String>>,
    /// Último `Lights1` que cada display list deja cargado en el RSP al terminar.
    pub(crate) luces_finales: std::collections::HashMap<String, Option<String>>,
    /// De nombre de display list a índice de malla.
    pub(crate) por_nombre: std::collections::HashMap<String, u16>,
    /// Caché de mallas clonadas con una luz RSP heredada `(mesh_base, simbolo_luz) -> mesh_id`.
    especializadas: std::collections::HashMap<(u16, String), u16>,
}

impl Geometria {
    /// Añade una malla ya compilada, rebasando sus índices al slice global.
    fn anade(
        &mut self,
        m: &mesh_compiler::CompiledMesh,
        carpeta_nivel: Option<&str>,
        area_hint: u8,
    ) {
        let Ok(id) = u16::try_from(self.meshes.len()) else {
            return;
        };

        self.luz_de_malla
            .push(m.luz.as_ref().map(|l| l.simbolo.clone()));
        self.origen_de_malla
            .push((carpeta_nivel.map(str::to_string), area_hint));
        self.luces_finales
            .entry(m.name.clone())
            .or_insert_with(|| m.luz_final.clone());

        self.meshes.push(MeshHeader {
            mesh_id: id,
            light: MeshHeader::SIN_LUZ,
            _pad: 0,
            flags: if m.normals {
                rm64_assets::mesh_flags::NORMALS
            } else {
                0
            } | if m.textura.is_some() {
                rm64_assets::mesh_flags::TEXTURED
            } else {
                0
            } | if m.two_sided {
                rm64_assets::mesh_flags::TWO_SIDED
            } else {
                0
            },
            vertex_start: self.vertices.len() as u32,
            vertex_count: m.vertices.len() as u32,
            index_start: self.indices.len() as u32,
            index_count: m.indices.len() as u32,
        });

        if let Some(t) = m.textura.as_ref() {
            self.con_textura += 1;
            let bits: u32 = match t.bits.as_str() {
                "4b" => 4,
                "8b" => 8,
                "32b" => 32,
                _ => 16,
            };
            self.texturas
                .insert(t.simbolo.clone(), (bits, t.ancho, t.alto));
        }

        self.vertices.extend_from_slice(&m.vertices);
        self.meta_vertices.extend_from_slice(&m.meta_vertices);
        self.indices.extend_from_slice(&m.indices);
        self.por_nombre.entry(m.name.clone()).or_insert(id);
    }

    /// Si la malla `base` contiene vértices con normales sin luz propia y la pieza trae
    /// `luz_heredada` del hermano anterior del `GeoLayout`, especializa una copia con esa luz.
    pub(crate) fn especializa_con_luz(&mut self, base: u16, luz_heredada: Option<&str>) -> u16 {
        let Some(sim_luz) = luz_heredada else {
            return base;
        };
        let Some(&cab) = self.meshes.get(base as usize) else {
            return base;
        };
        let vs = cab.vertex_start as usize;
        let ve = vs + cab.vertex_count as usize;
        let es_normal_unitaria = |v: &Vertex| -> bool {
            let (nx, ny, nz) = (
                i32::from(v.color[0] as i8),
                i32::from(v.color[1] as i8),
                i32::from(v.color[2] as i8),
            );
            let n2 = nx * nx + ny * ny + nz * nz;
            (11_000..=20_500).contains(&n2)
        };
        let necesita = self.meta_vertices[vs..ve]
            .iter()
            .zip(&self.vertices[vs..ve])
            .any(|(mv, v)| {
                mv.luz.is_none()
                    && !mv.luz_apagada_explicita
                    && (mv.iluminado || es_normal_unitaria(v))
            });
        if !necesita {
            return base;
        }

        let clave = (base, sim_luz.to_string());
        if let Some(&existente) = self.especializadas.get(&clave) {
            return existente;
        }
        let Ok(nuevo_id) = u16::try_from(self.meshes.len()) else {
            return base;
        };

        let nuevos_verts = self.vertices[vs..ve].to_vec();
        let mut nuevas_metas = self.meta_vertices[vs..ve].to_vec();
        for (mv, v) in nuevas_metas.iter_mut().zip(&nuevos_verts) {
            if mv.luz.is_none()
                && !mv.luz_apagada_explicita
                && (mv.iluminado || es_normal_unitaria(v))
            {
                mv.iluminado = true;
                mv.luz = Some(sim_luz.to_string());
            }
        }
        let is = cab.index_start as usize;
        let ie = is + cab.index_count as usize;
        let nuevos_indices = self.indices[is..ie].to_vec();
        let origen = self.origen_de_malla[base as usize].clone();

        self.luz_de_malla.push(Some(sim_luz.to_string()));
        self.origen_de_malla.push(origen);
        self.meshes.push(MeshHeader {
            mesh_id: nuevo_id,
            light: MeshHeader::SIN_LUZ,
            _pad: 0,
            flags: cab.flags | rm64_assets::mesh_flags::NORMALS,
            vertex_start: self.vertices.len() as u32,
            vertex_count: nuevos_verts.len() as u32,
            index_start: self.indices.len() as u32,
            index_count: nuevos_indices.len() as u32,
        });
        self.vertices.extend_from_slice(&nuevos_verts);
        self.meta_vertices.extend_from_slice(&nuevas_metas);
        self.indices.extend_from_slice(&nuevos_indices);
        self.especializadas.insert(clave, nuevo_id);
        nuevo_id
    }
}

/// Recorre un árbol compilando la geometría de todo fichero que declare display lists.
///
/// # Por qué no basta con `model.inc.c`
///
/// Era el filtro obvio y dejaba fuera 76 display lists que los geo layouts sí dibujan: los
/// submodelos de actor viven en `1.inc.c`, `2.inc.c`…, los cuadros en `painting.inc.c` y algún
/// nivel las mete en `leveldata.c`. El nombre del fichero no es la regla; tener un `Gfx[]` sí.
fn recoge_mallas(
    dir: &Path,
    carpeta_nivel: Option<&str>,
    area_actual: u8,
    en_niveles: bool,
    raices_geo: &std::collections::HashSet<String>,
    geo: &mut Geometria,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            let nombre_sub = path.file_name().and_then(|n| n.to_str());
            let sub_nivel = if en_niveles && carpeta_nivel.is_none() {
                nombre_sub
            } else {
                carpeta_nivel
            };
            let sub_area = if path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                == Some("areas")
            {
                nombre_sub
                    .and_then(|s| s.parse::<u8>().ok())
                    .unwrap_or(area_actual)
            } else {
                area_actual
            };
            recoge_mallas(&path, sub_nivel, sub_area, en_niveles, raices_geo, geo);
            continue;
        }

        if path.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }

        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !contenido.contains("Gfx ") {
            continue;
        }
        let contenido = filtra_version_us(&contenido);

        geo.ficheros += 1;

        for (nombre, d) in MeshCompiler::luces_de(&contenido) {
            geo.luces.insert(
                nombre,
                rm64_assets::LightDef {
                    ambient: d.ambiente,
                    _pad0: 0,
                    diffuse: d.difusa,
                    _pad1: 0,
                    dir: d.direccion,
                    _pad2: 0,
                },
            );
        }

        for m in MeshCompiler::parse_content_con_raices(&contenido, raices_geo) {
            geo.anade(&m, carpeta_nivel, area_actual);
        }
    }
}

/// Junta las display lists que los geo layouts o scripts de nivel dibujan directamente.
fn recoge_raices_geo(dir: &Path, fuera: &mut std::collections::HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            recoge_raices_geo(&path, fuera);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };

        if contenido.contains("LOAD_MODEL_FROM_DL") {
            for (_, dl, _) in GeoCompiler::parse_direct_dl_loads(&contenido) {
                if !dl.is_empty() && dl != "NULL" && dl != "0" {
                    fuera.insert(dl);
                }
            }
        }

        if !contenido.contains("GeoLayout ") {
            continue;
        }

        for l in contenido.lines() {
            let limpia = sin_comentarios(l);
            let l = limpia.trim();
            for nodo in [
                "GEO_DISPLAY_LIST",
                "GEO_ANIMATED_PART",
                "GEO_TRANSLATE_NODE_WITH_DL",
                "GEO_TRANSLATE_WITH_DL",
                "GEO_TRANSLATE_ROTATE_WITH_DL",
                "GEO_ROTATION_NODE_WITH_DL",
                "GEO_ROTATE_WITH_DL",
                "GEO_ROTATE_Y_WITH_DL",
                "GEO_BILLBOARD_WITH_PARAMS_AND_DL",
                "GEO_SCALE_WITH_DL",
            ] {
                let Some(args) = l
                    .strip_prefix(nodo)
                    .and_then(|r| r.trim_start().strip_prefix('('))
                    .and_then(|d| d.rfind(')').map(|i| &d[..i]))
                else {
                    continue;
                };
                if let Some(dl) = args.split(',').next_back() {
                    let dl = sin_comentarios(dl);
                    let dl = dl.trim();
                    if !dl.is_empty() && dl != "NULL" && dl != "0" {
                        fuera.insert(dl.to_string());
                    }
                }
            }
        }
    }
}

/// Escanea recursivamente los directorios de datos y niveles aplicando firmas de contenido.
fn scan_directory_recursive(dir: &Path, total_spawns: &mut usize, total_scripts: &mut usize) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                scan_directory_recursive(&path, total_spawns, total_scripts);
            } else if path.is_file() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if name.contains("col")
                        || name.contains("script")
                        || name.contains("bhv")
                        || name.contains("behavior")
                    {
                        if let Ok(content) = std::fs::read_to_string(&path) {
                            if content.contains("const BehaviorScript") {
                                if let Ok(scripts) = BehaviorCompiler::parse_content(&content) {
                                    *total_scripts += scripts.len();
                                }
                            }
                            if content.contains("OBJECT(") || content.contains("OBJECT_WITH_ACTS(")
                            {
                                if let Ok(spawns) = LevelCompiler::parse_content(&content) {
                                    *total_spawns += spawns.len();
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Recorre la referencia montando los modelos (`MODEL_*` → piezas colocadas y animadas), los
/// modelos de `levels/intro` + `levels/menu` y el banco completo de animación esquelética en tiempo real.
fn recoge_modelos(
    decomp: &Path,
    geo: &mut Geometria,
) -> (Vec<Modelo>, anim_bank::CompiledAnimBank) {
    let ids = std::fs::read_to_string(decomp.join("include/model_ids.h"))
        .map(|s| GeoCompiler::parse_model_ids(&s))
        .unwrap_or_default();

    let mut layouts = std::collections::HashMap::new();
    let mut actor_de_layout = std::collections::HashMap::new();
    recoge_layouts(
        &decomp.join("levels"),
        None,
        &mut layouts,
        &mut actor_de_layout,
    );
    recoge_layouts_actores(&decomp.join("actors"), &mut layouts, &mut actor_de_layout);
    recoge_layouts(
        &decomp.join("bin"),
        None,
        &mut layouts,
        &mut actor_de_layout,
    );

    let anims_actores = anim_compiler::load_actor_default_animations(&decomp.join("actors"));
    let anim_mario_idle = anim_compiler::load_mario_animation(decomp, 0xC3);

    let mut cargas = Vec::new();
    let mut cargas_dl = Vec::new();
    let bancos_globales = parse_bancos_scripts_c(
        &decomp.join("levels/scripts.c"),
        &mut cargas,
        &mut cargas_dl,
    );
    recoge_cargas(
        &decomp.join("levels"),
        MODEL_LEVEL_GLOBAL,
        &bancos_globales,
        &mut cargas,
        &mut cargas_dl,
    );

    let mut cargas_resueltas: Vec<(u16, String, u8)> = Vec::new();
    let mut fuera = Vec::new();
    for (modelo, layout, nivel) in cargas {
        let Some(&id) = ids.get(&modelo) else {
            continue;
        };
        if id == 0 {
            continue;
        }
        cargas_resueltas.push((id, layout.clone(), nivel));
        let anim_actor = if layout == "mario_geo" {
            None
        } else {
            actor_de_layout
                .get(&layout)
                .and_then(|actor| anims_actores.get(actor))
        };
        let cursor = if layout == "mario_geo" {
            anim_mario_idle
                .as_ref()
                .map(|a| AnimCursor::new(a, 0, true))
        } else {
            anim_actor.map(|a| AnimCursor::new(a, 0, false))
        };

        let piezas =
            GeoCompiler::aplana_con_contexto(&layout, &layouts, cursor, Some(&geo.luces_finales));
        if piezas.is_empty() {
            continue;
        }
        fuera.push(Modelo {
            id,
            nombre: modelo.clone(),
            geo: layout.clone(),
            piezas,
            nivel,
        });

        // Horneamos fases adicionales de animación esquelética para todos los actores y jefes C:
        // - Globales (`0xFF`): 3 fases extra (`0xFD`, `0xFC`, `0xFB` -> ciclo suave de 4 poses).
        // - De nivel (`1..=36`): 2 fases extra (`nivel | 0x40`, `nivel | 0x80` -> ciclo de 3 poses).
        if let Some(anim) = anim_actor {
            let total = anim.frame_count();
            if total >= 4 {
                if nivel == MODEL_LEVEL_GLOBAL {
                    for (fase_idx, slot_lvl) in [
                        (1_u32, ACTOR_GLOBAL_PHASE_1),
                        (2_u32, ACTOR_GLOBAL_PHASE_2),
                        (3_u32, ACTOR_GLOBAL_PHASE_3),
                    ] {
                        let f =
                            ((u32::from(total) * fase_idx) / 4).min(u32::from(total - 1)) as u16;
                        let p_fase = GeoCompiler::aplana_con_contexto(
                            &layout,
                            &layouts,
                            Some(AnimCursor::new(anim, f, false)),
                            Some(&geo.luces_finales),
                        );
                        if !p_fase.is_empty() {
                            fuera.push(Modelo {
                                id,
                                nombre: format!("{modelo}_P{fase_idx}"),
                                geo: layout.clone(),
                                piezas: p_fase,
                                nivel: slot_lvl,
                            });
                        }
                    }
                } else if nivel < 0x40 {
                    for (fase_idx, bit_lvl) in [
                        (1_u32, LEVEL_POSE_PHASE1_BIT),
                        (2_u32, LEVEL_POSE_PHASE2_BIT),
                    ] {
                        let f =
                            ((u32::from(total) * fase_idx) / 3).min(u32::from(total - 1)) as u16;
                        let p_fase = GeoCompiler::aplana_con_contexto(
                            &layout,
                            &layouts,
                            Some(AnimCursor::new(anim, f, false)),
                            Some(&geo.luces_finales),
                        );
                        if !p_fase.is_empty() {
                            fuera.push(Modelo {
                                id,
                                nombre: format!("{modelo}_P{fase_idx}"),
                                geo: layout.clone(),
                                piezas: p_fase,
                                nivel: nivel | bit_lvl,
                            });
                        }
                    }
                }
            }
        }
    }

    for (modelo, dl, capa, nivel) in cargas_dl {
        let Some(&id) = ids.get(&modelo) else {
            continue;
        };
        if id == 0 {
            continue;
        }
        fuera.push(Modelo {
            id,
            nombre: modelo,
            geo: dl.clone(),
            piezas: vec![geo_compiler::Pieza {
                display_list: dl,
                capa,
                offset: [0, 0, 0],
                escala: 1.0,
                rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                billboard: false,
                luz_heredada: None,
                rama: None,
            }],
            nivel,
        });
    }

    // Modelos 3D de `levels/intro` (`INTRO_MODEL_LEVEL`) y `levels/menu` (`MENU_MODEL_LEVEL`).
    intro_menu_extract::collect_intro_and_menu_models(
        decomp,
        &layouts,
        &geo.luces_finales,
        &ids,
        &geo.por_nombre,
        &mut fuera,
    );

    // Banco de poses precalculadas de Mario (`MARIO_POSE_LEVEL = 0xFE`, conservado como respaldo rápido).
    genera_poses_mario(decomp, &layouts, &geo.luces_finales, &mut fuera);

    // Disco circular translúcido de sombra proyectada de Mario (`MODEL_MARIO_SHADOW = 0xFB`).
    let shadow_dl = painting_movtex::inject_mario_shadow_mesh(geo);
    fuera.push(Modelo {
        id: u16::from(rm64_assets::MODEL_MARIO_SHADOW),
        nombre: "MODEL_MARIO_SHADOW".to_string(),
        geo: shadow_dl.clone(),
        piezas: vec![geo_compiler::Pieza {
            display_list: shadow_dl,
            capa: "LAYER_TRANSPARENT_DECAL".to_string(),
            offset: [0, 0, 0],
            escala: 1.0,
            rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
            billboard: false,
            luz_heredada: None,
            rama: None,
        }],
        nivel: MODEL_LEVEL_GLOBAL,
    });

    // Alfombra voladora de Rainbow Ride (`MODEL_RR_FLYING_CARPET = 0x37` en `LevelId::Rr`, `GEO-09`).
    if let Some(carpet_dl) = painting_movtex::inject_rr_flying_carpet_model(decomp, geo) {
        if let Some(&carpet_id) = ids.get("MODEL_RR_FLYING_CARPET") {
            fuera.push(Modelo {
                id: carpet_id,
                nombre: "MODEL_RR_FLYING_CARPET".to_string(),
                geo: carpet_dl.clone(),
                piezas: vec![geo_compiler::Pieza {
                    display_list: carpet_dl,
                    capa: "LAYER_OPAQUE".to_string(),
                    offset: [0, 0, 0],
                    escala: 1.0,
                    rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                    billboard: false,
                    luz_heredada: None,
                    rama: None,
                }],
                nivel: rm64_core::level::LevelId::Rr as u8,
            });
        }
    }

    // Banco completo de animación esquelética jerárquica en tiempo real (`526` clips C).
    let anim_bank = anim_bank::compile_full_anim_bank(
        decomp,
        &layouts,
        &actor_de_layout,
        &cargas_resueltas,
        geo,
    );

    (fuera, anim_bank)
}

/// Evalúa `mario_geo` sobre las animaciones C clave de Mario y las guarda bajo `MARIO_POSE_LEVEL`.
fn genera_poses_mario(
    decomp: &Path,
    layouts: &std::collections::HashMap<String, String>,
    luces_finales: &std::collections::HashMap<String, Option<String>>,
    fuera: &mut Vec<Modelo>,
) {
    if !layouts.contains_key("mario_geo") {
        return;
    }

    let mut anade_pose = |pose_slot: u8, anim_id: u16, num: u16, den: u16| {
        let Some(anim) = anim_compiler::load_mario_animation(decomp, anim_id) else {
            return;
        };
        let total = anim.frame_count();
        let frame = if den == 0 {
            0
        } else {
            ((u32::from(total) * u32::from(num)) / u32::from(den)).min(u32::from(total - 1)) as u16
        };
        let cursor = AnimCursor::new(&anim, frame, true);
        let piezas = GeoCompiler::aplana_con_contexto(
            "mario_geo",
            layouts,
            Some(cursor),
            Some(luces_finales),
        );
        if !piezas.is_empty() {
            fuera.push(Modelo {
                id: u16::from(pose_slot),
                nombre: format!("MARIO_POSE_{pose_slot}"),
                geo: "mario_geo".to_string(),
                piezas,
                nivel: MARIO_POSE_LEVEL,
            });
        }
    };

    anade_pose(mario_poses::IDLE, 0xC3, 0, 1);
    for k in 0..mario_poses::WALK_PHASES {
        anade_pose(
            mario_poses::WALK_BASE + k,
            0x48,
            u16::from(k),
            u16::from(mario_poses::WALK_PHASES),
        );
    }
    for k in 0..mario_poses::RUN_PHASES {
        anade_pose(
            mario_poses::RUN_BASE + k,
            0x72,
            u16::from(k),
            u16::from(mario_poses::RUN_PHASES),
        );
    }
    anade_pose(mario_poses::SINGLE_JUMP, 0x4D, 1, 2);
    anade_pose(mario_poses::DOUBLE_JUMP, 0x4C, 1, 2);
    anade_pose(mario_poses::FORWARD_SPIN, 0x6F, 1, 4);
    anade_pose(mario_poses::GENERAL_FALL, 0x56, 0, 1);
    anade_pose(mario_poses::CROUCH, 0x98, 0, 1);
    anade_pose(mario_poses::DIVE, 0x88, 1, 2);
    anade_pose(mario_poses::SLIDE, 0x91, 0, 1);
    anade_pose(mario_poses::SKID, 0x0F, 0, 1);
    anade_pose(mario_poses::BACKWARD_KB, 0x7B, 1, 3);
    anade_pose(mario_poses::WATER_IDLE, 0xB2, 0, 1);
    anade_pose(mario_poses::CELEBRATE, 0x37, 1, 2);
    anade_pose(mario_poses::TRIPLE_JUMP, 0xC9, 1, 2);
    anade_pose(mario_poses::SIDE_FLIP, 0xBF, 1, 2);
    anade_pose(mario_poses::BACKFLIP, 0x04, 1, 2);
    anade_pose(mario_poses::LONG_JUMP, 0x13, 1, 2);
    anade_pose(mario_poses::PUNCH_1, 0x67, 1, 2);
    anade_pose(mario_poses::PUNCH_2, 0x68, 1, 2);
    anade_pose(mario_poses::KICK, 0x66, 1, 2);
    anade_pose(mario_poses::GROUND_POUND, 0x3C, 1, 2);
    anade_pose(mario_poses::LEDGE_GRAB, 0x33, 0, 1);
    for k in 0..mario_poses::CLIMB_PHASES {
        anade_pose(
            mario_poses::CLIMB_BASE + k,
            0x05,
            u16::from(k),
            u16::from(mario_poses::CLIMB_PHASES),
        );
    }
    for k in 0..mario_poses::SWIM_PHASES {
        anade_pose(
            mario_poses::SWIM_BASE + k,
            0xA6,
            u16::from(k),
            u16::from(mario_poses::SWIM_PHASES),
        );
    }
    anade_pose(mario_poses::WING_FLY, 0x2A, 1, 2);
    anade_pose(mario_poses::HOLD_HEAVY, 0x30, 0, 1);
    for k in 0..mario_poses::BOWSER_SPIN_PHASES {
        anade_pose(
            mario_poses::BOWSER_SPIN_BASE + k,
            0x3E,
            u16::from(k),
            u16::from(mario_poses::BOWSER_SPIN_PHASES),
        );
    }
    for k in 0..mario_poses::CRAWL_PHASES {
        anade_pose(
            mario_poses::CRAWL_BASE + k,
            0x99,
            u16::from(k),
            u16::from(mario_poses::CRAWL_PHASES),
        );
    }
    anade_pose(mario_poses::DYING, 0x2E, 2, 3);
}

/// Junta los `GeoLayout[]` de `actors/<carpeta>/...`, asociando cada layout a su carpeta de actor.
fn recoge_layouts_actores(
    actors_dir: &Path,
    layouts: &mut std::collections::HashMap<String, String>,
    actor_de_layout: &mut std::collections::HashMap<String, String>,
) {
    let Ok(entries) = std::fs::read_dir(actors_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let nombre = p.file_name().and_then(|n| n.to_str());
            recoge_layouts(&p, nombre, layouts, actor_de_layout);
        }
    }
}

/// Junta los `GeoLayout[]` de todos los ficheros de un árbol.
fn recoge_layouts(
    dir: &Path,
    actor: Option<&str>,
    fuera: &mut std::collections::HashMap<String, String>,
    actor_de_layout: &mut std::collections::HashMap<String, String>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            recoge_layouts(&path, actor, fuera, actor_de_layout);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !contenido.contains("GeoLayout ") {
            continue;
        }
        for (nombre_geo, cuerpo) in GeoCompiler::parse_layouts(&contenido) {
            if let Some(a) = actor {
                actor_de_layout.insert(nombre_geo.clone(), a.to_string());
            }
            fuera.insert(nombre_geo, cuerpo);
        }
    }
}

type BancoModelosScript = (Vec<(String, String)>, Vec<(String, String, String)>);

/// Separa `levels/scripts.c` en cargas verdaderamente globales (`level_main_scripts_entry` y
/// `script_func_global_1` = `group0` + `common0/1`) frente a los bancos segmentados por grupo
/// (`script_func_global_2..18`), que comparten los IDs `0x54..0x6B` y deben asociarse únicamente
/// a los niveles cuyo `script.c` invoca `JUMP_LINK(script_func_global_N)`.
fn parse_bancos_scripts_c(
    scripts_c: &Path,
    fuera: &mut Vec<(String, String, u8)>,
    fuera_dl: &mut Vec<(String, String, String, u8)>,
) -> std::collections::HashMap<String, BancoModelosScript> {
    let mut bancos = std::collections::HashMap::new();
    let Ok(raw) = std::fs::read_to_string(scripts_c) else {
        return bancos;
    };
    let limpio = sin_comentarios(&raw);
    for trozo in limpio.split("const LevelScript ") {
        let Some(corchete) = trozo.find('[') else {
            continue;
        };
        let nombre = trozo[..corchete].trim();
        let Some(abre) = trozo.find('{') else {
            continue;
        };
        let resto = &trozo[abre + 1..];
        let Some(cierra) = resto.find("};") else {
            continue;
        };
        let cuerpo = &resto[..cierra];
        let geos = GeoCompiler::parse_model_loads(cuerpo);
        let dls = GeoCompiler::parse_direct_dl_loads(cuerpo);
        if geos.is_empty() && dls.is_empty() {
            continue;
        }
        if nombre == "level_main_scripts_entry" || nombre == "script_func_global_1" {
            fuera.extend(geos.into_iter().map(|(m, g)| (m, g, MODEL_LEVEL_GLOBAL)));
            fuera_dl.extend(
                dls.into_iter()
                    .map(|(m, dl, c)| (m, dl, c, MODEL_LEVEL_GLOBAL)),
            );
        } else if nombre.starts_with("script_func_global_") {
            bancos.insert(nombre.to_string(), (geos, dls));
        }
    }
    bancos
}

/// Junta los `LOAD_MODEL_FROM_GEO` y `LOAD_MODEL_FROM_DL`, anotando de qué nivel es cada uno
/// y expandiendo los `JUMP_LINK(script_func_global_N)` de cada `levels/<curso>/script.c`.
fn recoge_cargas(
    dir: &Path,
    nivel: u8,
    bancos: &std::collections::HashMap<String, BancoModelosScript>,
    fuera: &mut Vec<(String, String, u8)>,
    fuera_dl: &mut Vec<(String, String, String, u8)>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            let hijo = if nivel == MODEL_LEVEL_GLOBAL {
                let Some(id_nivel) = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(nivel_por_carpeta)
                    .filter(|&id| id != MODEL_LEVEL_GLOBAL)
                else {
                    // Subdirectorios fuera de `LevelId` (`menu`, `intro`, `ending`) reescriben
                    // `MODEL_LEVEL_GEOMETRY_03..0C` con botones 3D del selector de partida y no
                    // son cargas globales de `levels/scripts.c`.
                    continue;
                };
                id_nivel
            } else {
                nivel
            };
            recoge_cargas(&path, hijo, bancos, fuera, fuera_dl);
            continue;
        }
        if nivel == MODEL_LEVEL_GLOBAL
            && path.file_name().and_then(|n| n.to_str()) == Some("scripts.c")
        {
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if nivel != MODEL_LEVEL_GLOBAL && contenido.contains("script_func_global_") {
            let limpio = sin_comentarios(&contenido);
            let mut rest = limpio.as_str();
            while let Some(pos) = rest.find("JUMP_LINK(") {
                let tras = &rest[pos + "JUMP_LINK(".len()..];
                if let Some(fin) = tras.find(')') {
                    let sym = tras[..fin].trim();
                    if let Some((geos, dls)) = bancos.get(sym) {
                        fuera.extend(geos.iter().cloned().map(|(m, g)| (m, g, nivel)));
                        fuera_dl.extend(dls.iter().cloned().map(|(m, dl, c)| (m, dl, c, nivel)));
                    }
                    rest = &tras[fin + 1..];
                } else {
                    break;
                }
            }
        }
        if contenido.contains("LOAD_MODEL_FROM_GEO") {
            fuera.extend(
                GeoCompiler::parse_model_loads(&contenido)
                    .into_iter()
                    .map(|(m, g)| (m, g, nivel)),
            );
        }
        if contenido.contains("LOAD_MODEL_FROM_DL") {
            fuera_dl.extend(
                GeoCompiler::parse_direct_dl_loads(&contenido)
                    .into_iter()
                    .map(|(m, dl, capa)| (m, dl, capa, nivel)),
            );
        }
    }
}

/// El identificador de nivel a partir del nombre de su carpeta.
///
/// Usa la tabla de `rm64_core::level::LevelId`, que ya mapea carpeta a identificador y salió de
/// la misma referencia. Una carpeta desconocida cae a global en vez de inventarse un número.
fn nivel_por_carpeta(carpeta: &str) -> u8 {
    use rm64_core::level::LevelId;

    (0..=39_u8)
        .filter_map(LevelId::from_u8)
        .find(|l| l.folder() == Some(carpeta))
        .map_or(MODEL_LEVEL_GLOBAL, |l| l as u8)
}

/// Construye la tabla que va al blob, ordenada por (nivel, modelo).
///
/// # Las piezas sin malla se caen aquí
///
/// Una pieza cuya display list no produjo geometría no se escribe: un `MeshRef` que apunta a
/// nada dibujaría basura o nada, y las dos cosas son peores que una pieza de menos. El número
/// de descartes se cuenta arriba, en la línea de resolución.
fn tabla_de_modelos(
    modelos: &[Modelo],
    areas: &[(u8, u8, Vec<geo_compiler::Pieza>)],
    geo: &mut Geometria,
) -> (Vec<ModelHeader>, Vec<ModelPart>, Vec<AreaHeader>) {
    let mut tabla = Vec::new();
    let mut piezas = Vec::new();
    let mut tabla_areas = Vec::new();

    for m in modelos {
        let inicio = piezas.len();

        for p in &m.piezas {
            let Some(&mesh_base) = geo.por_nombre.get(&p.display_list) else {
                continue;
            };
            let mesh = geo.especializa_con_luz(mesh_base, p.luz_heredada.as_deref());
            piezas.push(pieza_a_blob(p, mesh));
        }

        let Ok(part_count) = u16::try_from(piezas.len() - inicio) else {
            continue;
        };
        if part_count == 0 {
            continue;
        }
        let Ok(part_start) = u16::try_from(inicio) else {
            continue;
        };

        tabla.push(ModelHeader {
            level: m.nivel,
            model: m.id as u8,
            part_start,
            part_count,
            _pad: 0,
        });
    }

    for (nivel, area, lista) in areas {
        let inicio = piezas.len();

        for p in lista {
            let Some(&mesh_base) = geo.por_nombre.get(&p.display_list) else {
                continue;
            };
            let mesh = geo.especializa_con_luz(mesh_base, p.luz_heredada.as_deref());
            piezas.push(pieza_a_blob(p, mesh));
        }

        let Ok(part_count) = u16::try_from(piezas.len() - inicio) else {
            continue;
        };
        if part_count == 0 {
            continue;
        }
        let Ok(part_start) = u16::try_from(inicio) else {
            continue;
        };

        tabla_areas.push(AreaHeader {
            level: *nivel,
            area: *area,
            part_start,
            part_count,
            _pad: 0,
        });
    }

    tabla.sort_by_key(|m| (m.level, m.model));
    tabla.dedup_by_key(|m| (m.level, m.model));
    tabla_areas.sort_by_key(|a| (a.level, a.area));
    tabla_areas.dedup_by_key(|a| (a.level, a.area));
    (tabla, piezas, tabla_areas)
}

impl Geometria {
    /// Resuelve para cada vértice del juego su iluminación direccional, su descriptor `TextureDef`
    /// real de la ROM (si está disponible) o su color/albedo cromático de respaldo.
    fn resuelve_materiales(
        &mut self,
        paleta: &MaterialPalette,
        mut rom: Option<&mut rom_textures::RomTextureBuilder>,
    ) -> (Vec<LightDef>, Vec<u16>, usize) {
        const LUZ_SOL_POR_DEFECTO: LightDef = LightDef {
            ambient: [0x66, 0x66, 0x66],
            _pad0: 0,
            diffuse: [0xFF, 0xFF, 0xFF],
            _pad1: 0,
            dir: [0x28, 0x28, 0x28],
            _pad2: 0,
        };

        let clave_luz = |l: &LightDef| -> [u8; 9] {
            [
                l.ambient[0],
                l.ambient[1],
                l.ambient[2],
                l.diffuse[0],
                l.diffuse[1],
                l.diffuse[2],
                l.dir[0] as u8,
                l.dir[1] as u8,
                l.dir[2] as u8,
            ]
        };

        let mut tabla: Vec<LightDef> = Vec::new();
        let mut internadas: std::collections::BTreeMap<[u8; 9], u16> =
            std::collections::BTreeMap::new();
        let mut indice_simbolo: std::collections::HashMap<String, u16> =
            std::collections::HashMap::new();

        let interna = |def: LightDef,
                       tabla: &mut Vec<LightDef>,
                       internadas: &mut std::collections::BTreeMap<[u8; 9], u16>|
         -> u16 {
            let k = clave_luz(&def);
            if let Some(&id) = internadas.get(&k) {
                return id;
            }
            let Ok(id) = u16::try_from(tabla.len()) else {
                return Vertex::SIN_LUZ;
            };
            if id == Vertex::SIN_LUZ {
                return Vertex::SIN_LUZ;
            }
            tabla.push(def);
            internadas.insert(k, id);
            id
        };

        for (sim, &def) in &self.luces {
            let id = interna(def, &mut tabla, &mut internadas);
            indice_simbolo.insert(sim.clone(), id);
        }

        let mut sin_resolver = 0;
        for (m, simbolo) in self.meshes.iter_mut().zip(&self.luz_de_malla) {
            if let Some(sim) = simbolo {
                match indice_simbolo.get(sim) {
                    Some(&i) => m.light = i,
                    None => sin_resolver += 1,
                }
            }
        }

        // 0. En SM64 `init_rcp` arranca con `G_LIGHTING` ENCENDIDO: muchas sub-display-lists de
        //    nivel (`bob/areas/1/2..6`, etc.) heredan `G_LIGHTING` y la luz solar del área sin
        //    repetir `gsSPLight`. Si la malla NO apagó `G_LIGHTING` explícitamente y al menos el
        //    75 % de sus vértices son normales unitarias (`|n| ≈ 127`), la marcamos iluminada.
        for cab in &mut self.meshes {
            let vs = cab.vertex_start as usize;
            let ve = vs + cab.vertex_count as usize;
            if vs >= ve {
                continue;
            }
            let alguna_apagada = self.meta_vertices[vs..ve]
                .iter()
                .any(|mv| mv.luz_apagada_explicita || mv.iluminado);
            if alguna_apagada {
                continue;
            }
            let unitarias = self.vertices[vs..ve]
                .iter()
                .filter(|v| {
                    let (nx, ny, nz) = (
                        i32::from(v.color[0] as i8),
                        i32::from(v.color[1] as i8),
                        i32::from(v.color[2] as i8),
                    );
                    let n2 = nx * nx + ny * ny + nz * nz;
                    (11_500..=20_500).contains(&n2)
                })
                .count();
            if unitarias * 4 >= (ve - vs) * 3 {
                cab.flags |= rm64_assets::mesh_flags::NORMALS;
                for mv in &mut self.meta_vertices[vs..ve] {
                    mv.iluminado = true;
                }
            }
        }

        // 1. Vinculamos cada vértice a su textura real en el atlas ROM (si existe) o calculamos
        //    su albedo determinista de respaldo a partir del triángulo 3D.
        let mut albedos: Vec<Option<[u8; 3]>> = vec![None; self.vertices.len()];
        let mut vertex_tex: Vec<u16> = vec![TextureDef::SIN_TEXTURA; self.vertices.len()];

        for (vi, meta) in self.meta_vertices.iter().enumerate() {
            let Some(tex) = meta.textura.as_ref() else {
                continue;
            };
            if let Some(rb) = rom.as_deref_mut() {
                if let Some(ruta_inc) = paleta.ruta_include(&tex.simbolo) {
                    if let Some(tex_id) = rb.resolve_texture_subblock(
                        ruta_inc,
                        tex.byte_offset,
                        tex.ancho,
                        tex.alto,
                        tex.flags,
                    ) {
                        vertex_tex[vi] = tex_id;
                        // El téxel RGB565 ya contiene el albedo real; la luz/vértice aporta solo
                        // el sombreado (`SHADE`), como en el combinador del RDP de N64.
                        albedos[vi] = Some([255, 255, 255]);
                    }
                }
            }
        }

        for (idx_malla, cab) in self.meshes.iter().enumerate() {
            let (ref carpeta_opt, area_hint) = self.origen_de_malla[idx_malla];
            let carpeta = carpeta_opt.as_deref();
            let vs = cab.vertex_start as usize;
            let is = cab.index_start as usize;
            let ie = is + cab.index_count as usize;

            for tri in self.indices[is..ie].as_chunks::<3>().0 {
                let (i0, i1, i2) = (
                    vs + tri[0] as usize,
                    vs + tri[1] as usize,
                    vs + tri[2] as usize,
                );
                let coords = [
                    self.vertices[i0].pos,
                    self.vertices[i1].pos,
                    self.vertices[i2].pos,
                ];
                for vi in [i0, i1, i2] {
                    if albedos[vi].is_none() {
                        if let Some(tex) = self.meta_vertices[vi].textura.as_ref() {
                            albedos[vi] =
                                Some(paleta.albedo_triangulo(tex, carpeta, area_hint, coords));
                        }
                    }
                }
            }
        }

        // 2. Modulamos cada vértice: si está iluminado, generamos/reutilizamos su `LightDef`
        //    multiplicado por el albedo; si no, modulamos su RGBA horneado directamente.
        for (vi, v) in self.vertices.iter_mut().enumerate() {
            let albedo = albedos[vi].unwrap_or([255, 255, 255]);
            let meta = &self.meta_vertices[vi];

            if meta.iluminado {
                let base = meta
                    .luz
                    .as_ref()
                    .and_then(|s| self.luces.get(s))
                    .copied()
                    .unwrap_or(LUZ_SOL_POR_DEFECTO);
                let modulada = LightDef {
                    ambient: modula_rgb(base.ambient, albedo),
                    _pad0: 0,
                    diffuse: modula_rgb(base.diffuse, albedo),
                    _pad1: 0,
                    dir: base.dir,
                    _pad2: 0,
                };
                v.light = interna(modulada, &mut tabla, &mut internadas);
            } else {
                let es_sombra_ia = meta
                    .textura
                    .as_ref()
                    .is_some_and(|t| t.simbolo.contains("shadow"));
                if es_sombra_ia {
                    // Solo las sombras proyectadas reales (`dl_shadow_circle` / `dl_shadow_square`)
                    // se oscurecen (`TEX-02`); el resto de texturas `IA` (ventanas BBH, rayos de
                    // luz, humo blanco, salpicaduras, halos HMC) conservan su RGB de vértice/`ENV`.
                    v.color = [0x14, 0x1A, 0x14, (v.color[3] / 2).max(88)];
                } else {
                    let rgb = modula_rgb([v.color[0], v.color[1], v.color[2]], albedo);
                    v.color = [rgb[0], rgb[1], rgb[2], v.color[3]];
                }
                v.light = Vertex::SIN_LUZ;
            }
        }

        (tabla, vertex_tex, sin_resolver)
    }
}

/// Convierte una pieza del compilador de geo layouts a su forma en el blob.
fn pieza_a_blob(p: &geo_compiler::Pieza, mesh: u16) -> ModelPart {
    let mut part_flags = if p.billboard {
        ModelPart::PART_BILLBOARD
    } else {
        0
    };
    if let Some((ref sel, n)) = p.rama {
        if sel == "geo_switch_area" {
            part_flags |= ModelPart::PART_ROOM_SWITCH;
        } else if sel == "__render_range" && n > 0 {
            part_flags |= ModelPart::PART_LOD_FAR;
        } else if sel == "__water_box" {
            part_flags |= ModelPart::PART_WATER_BOX;
        }
    }
    if p.display_list
        .starts_with(painting_movtex::PREFIJO_MOVTEX_DL)
    {
        part_flags |= ModelPart::PART_UV_SCROLL;
    }
    let layer = capa_a_numero(&p.capa);
    if layer == 6 {
        part_flags |= ModelPart::PART_SHADOW_DECAL;
    }
    ModelPart {
        mesh,
        scale_q8: (p.escala * 256.0).clamp(0.0, 65535.0) as u16,
        layer,
        branch: p
            .rama
            .as_ref()
            .map_or(ModelPart::SIN_RAMA, |(_, n)| *n as u8),
        part_flags,
        offset: p.offset,
        rot_q14: p.rot_q14,
    }
}

/// El terreno de cada área: `(nivel, área, piezas)`.
fn recoge_areas(
    decomp: &Path,
    luces_finales: &std::collections::HashMap<String, Option<String>>,
) -> Vec<(u8, u8, Vec<geo_compiler::Pieza>)> {
    let mut layouts = std::collections::HashMap::new();
    let mut ignorado = std::collections::HashMap::new();
    recoge_layouts(&decomp.join("levels"), None, &mut layouts, &mut ignorado);
    recoge_layouts(&decomp.join("actors"), None, &mut layouts, &mut ignorado);

    let mut declaradas = Vec::new();
    recoge_declaraciones_de_area(&decomp.join("levels"), MODEL_LEVEL_GLOBAL, &mut declaradas);

    let mut fuera = Vec::new();
    for (nivel, area, raiz) in declaradas {
        if nivel == MODEL_LEVEL_GLOBAL {
            continue;
        }
        let piezas = GeoCompiler::aplana_con_contexto(&raiz, &layouts, None, Some(luces_finales));
        if !piezas.is_empty() {
            fuera.push((nivel, area, piezas));
        }
    }

    fuera
}

/// Los `AREA(índice, geo)` de los scripts de nivel, con el nivel de cada uno.
fn recoge_declaraciones_de_area(dir: &Path, nivel: u8, fuera: &mut Vec<(u8, u8, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            let hijo = if nivel == MODEL_LEVEL_GLOBAL {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map_or(MODEL_LEVEL_GLOBAL, nivel_por_carpeta)
            } else {
                nivel
            };
            recoge_declaraciones_de_area(&path, hijo, fuera);
            continue;
        }

        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };

        for linea in contenido.lines() {
            let l = linea.trim();
            let Some(args) = l
                .strip_prefix("AREA(")
                .and_then(|r| r.find(')').map(|i| &r[..i]))
            else {
                continue;
            };

            // `AREA(/*index*/ 1, castle_grounds_geo_00073C)`: los comentarios de la referencia
            // van entre los argumentos, así que se limpian antes de partir por la coma.
            let limpio = sin_comentarios(args);
            let mut it = limpio.split(',');
            let (Some(idx), Some(raiz)) = (it.next(), it.next()) else {
                continue;
            };
            let Ok(idx) = idx.trim().parse::<u8>() else {
                continue;
            };
            fuera.push((nivel, idx, raiz.trim().to_string()));
        }
    }
}

/// Quita comentarios de bloque (`/* ... */`) y de fin de línea (`// ...`).
///
/// Es indispensable antes de extraer argumentos de macros `GEO_*`: `actors/mario/geo.inc.c` añade
/// comentarios `// ... (blue)` / `(red)` / `(white)` / `(brown)` al final de nueve huesos de
/// Mario, y buscar `)` sin limpiar `//` capturaba el paréntesis del comentario y descartaba nueve
/// piezas del cuerpo además de desincronizar el cursor de animación.
pub(crate) fn sin_comentarios(s: &str) -> String {
    let mut sin_bloque = String::with_capacity(s.len());
    let mut resto = s;

    while let Some(i) = resto.find("/*") {
        sin_bloque.push_str(&resto[..i]);
        match resto[i..].find("*/") {
            Some(j) => resto = &resto[i + j + 2..],
            None => {
                resto = "";
                break;
            }
        }
    }
    sin_bloque.push_str(resto);

    let mut fuera = String::with_capacity(sin_bloque.len());
    for (idx, linea) in sin_bloque.lines().enumerate() {
        if idx > 0 {
            fuera.push('\n');
        }
        match linea.find("//") {
            Some(c) => fuera.push_str(&linea[..c]),
            None => fuera.push_str(linea),
        }
    }
    fuera
}

/// Filtra bloques condicionales de región de C (`#ifdef`/`#ifndef`/`#if`/`#elif`/`#else`/`#endif`)
/// asumiendo `VERSION_US = true` y `VERSION_JP = VERSION_EU = VERSION_SH = VERSION_CN = false`.
pub(crate) fn filtra_version_us(src: &str) -> String {
    #[derive(Clone, Copy)]
    struct NivelIf {
        activo: bool,
        ya_tomado: bool,
        desconocido: bool,
    }

    fn evalua_cond(expr: &str) -> Option<bool> {
        let limpia = sin_comentarios(expr);
        let t = limpia.trim();
        let menciones = [
            "VERSION_US",
            "VERSION_JP",
            "VERSION_EU",
            "VERSION_SH",
            "VERSION_CN",
        ];
        if !menciones.iter().any(|m| t.contains(m)) {
            return None;
        }
        // Evaluador booleano ligero por cláusulas `||` y `&&` sobre `VERSION_*` y `!`.
        let eval_or = t.split("||").any(|or_part| {
            or_part.split("&&").all(|and_part| {
                let a = and_part.trim();
                let neg = a.starts_with('!');
                if a.contains("VERSION_US") {
                    !neg
                } else if a.contains("VERSION_JP")
                    || a.contains("VERSION_EU")
                    || a.contains("VERSION_SH")
                    || a.contains("VERSION_CN")
                {
                    neg
                } else {
                    !neg
                }
            })
        });
        Some(eval_or)
    }

    let mut pila: Vec<NivelIf> = Vec::new();
    let mut out = String::with_capacity(src.len());

    for (idx, linea) in src.lines().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trim = linea.trim_start();
        let padre_activo = pila.iter().all(|n| n.activo);

        if let Some(rest) = trim.strip_prefix("#ifdef ") {
            match evalua_cond(rest) {
                Some(v) => pila.push(NivelIf {
                    activo: padre_activo && v,
                    ya_tomado: v,
                    desconocido: false,
                }),
                None => pila.push(NivelIf {
                    activo: padre_activo,
                    ya_tomado: false,
                    desconocido: true,
                }),
            }
        } else if let Some(rest) = trim.strip_prefix("#ifndef ") {
            match evalua_cond(rest) {
                Some(v) => pila.push(NivelIf {
                    activo: padre_activo && !v,
                    ya_tomado: !v,
                    desconocido: false,
                }),
                None => pila.push(NivelIf {
                    activo: padre_activo,
                    ya_tomado: false,
                    desconocido: true,
                }),
            }
        } else if let Some(rest) = trim.strip_prefix("#if ") {
            match evalua_cond(rest) {
                Some(v) => pila.push(NivelIf {
                    activo: padre_activo && v,
                    ya_tomado: v,
                    desconocido: false,
                }),
                None => pila.push(NivelIf {
                    activo: padre_activo,
                    ya_tomado: false,
                    desconocido: true,
                }),
            }
        } else if let Some(rest) = trim.strip_prefix("#elif ") {
            let padre_ext = pila.iter().rev().skip(1).all(|n| n.activo);
            if let Some(top) = pila.last_mut() {
                if top.desconocido {
                    top.activo = padre_ext;
                } else if top.ya_tomado {
                    top.activo = false;
                } else {
                    let v = evalua_cond(rest).unwrap_or(true);
                    top.activo = padre_ext && v;
                    if v {
                        top.ya_tomado = true;
                    }
                }
            }
        } else if trim.starts_with("#else") {
            let padre_ext = pila.iter().rev().skip(1).all(|n| n.activo);
            if let Some(top) = pila.last_mut() {
                if top.desconocido {
                    top.activo = padre_ext;
                } else {
                    top.activo = padre_ext && !top.ya_tomado;
                    top.ya_tomado = true;
                }
            }
        } else if trim.starts_with("#endif") {
            pila.pop();
        } else if padre_activo {
            out.push_str(linea);
        }
    }

    out
}

/// El número de una capa de render a partir de su nombre.
///
/// El orden **es** la semántica de dibujo del original (`include/sm64.h`), así que los números
/// no se pueden reasignar: decidirían qué geometría tapa a cuál.
pub(crate) fn capa_a_numero(nombre: &str) -> u8 {
    match nombre.trim() {
        "LAYER_FORCE" => 0,
        "LAYER_OPAQUE_DECAL" => 2,
        "LAYER_OPAQUE_INTER" => 3,
        "LAYER_ALPHA" => 4,
        "LAYER_TRANSPARENT" => 5,
        "LAYER_TRANSPARENT_DECAL" => 6,
        "LAYER_TRANSPARENT_INTER" => 7,
        // `LAYER_OPAQUE` y cualquier cosa que no se reconozca: opaca es el caso mayoritario y
        // el que menos daño hace si se acierta por defecto.
        _ => 1,
    }
}

/// Cuántas piezas apuntan a una malla que existe, y cuántas no.
///
/// El segundo número es el que importa: una pieza huérfana es geometría que el juego dibuja y
/// nosotros no tenemos, y hay que saber cuánta hay antes de creerse que el blob está completo.
fn cuenta_resolucion(
    modelos: &[Modelo],
    por_nombre: &std::collections::HashMap<String, u16>,
) -> (usize, usize) {
    let mut ok = 0;
    let mut mal = 0;

    for m in modelos {
        for p in &m.piezas {
            if por_nombre.contains_key(&p.display_list) {
                ok += 1;
            } else {
                mal += 1;
            }
        }
    }

    (ok, mal)
}

/// Los `MODEL_*` con su valor.
fn ids_de_modelo(decomp: &Path) -> std::collections::HashMap<String, u16> {
    std::fs::read_to_string(decomp.join("include/model_ids.h"))
        .map(|s| GeoCompiler::parse_model_ids(&s))
        .unwrap_or_default()
}

/// Qué se sabe de los objetos del mundo, en números.
///
/// # Por qué se imprime y no se supone
///
/// «Los objetos están extraídos» y «los objetos hacen algo» son dos cosas distintas, y la
/// diferencia entre las dos es justo lo que estas líneas miden: cuántos objetos llegan a un
/// comportamiento compilado, cuántos traen física de la referencia y cuántos siguen siendo un
/// modelo quieto en su sitio.
fn informe_comportamientos(spawns: &[Spawn]) {
    let total = spawns.len();
    if total == 0 {
        return;
    }

    let con_bhv = spawns
        .iter()
        .filter(|s| s.comportamiento().is_some())
        .count();
    let con_fisica = spawns
        .iter()
        .filter_map(Spawn::comportamiento)
        .filter(|b| b.physics.is_some())
        .count();
    let con_caja = spawns
        .iter()
        .filter_map(Spawn::comportamiento)
        .filter(|b| b.hitbox.is_some())
        .count();
    let con_bucle = spawns
        .iter()
        .filter_map(Spawn::comportamiento)
        .filter(|b| !b.loop_fn.is_empty())
        .count();
    let simulados = spawns.iter().filter(|s| s.behavior != 0).count();

    // Cuántos comportamientos DISTINTOS se usan: es el tamaño real del trabajo que queda, no el
    // número de objetos. Doscientos Goombas son un comportamiento.
    let mut distintos: Vec<u16> = spawns
        .iter()
        .map(|s| s.bhv)
        .filter(|&b| b != Spawn::SIN_COMPORTAMIENTO)
        .collect();
    distintos.sort_unstable();
    distintos.dedup();

    let pct = |n: usize| n * 100 / total;

    println!(
        "  [M14]   con comportamiento compilado: {con_bhv} ({}%), de {} distintos.",
        pct(con_bhv),
        distintos.len()
    );
    println!(
        "  [M14]   de esos: {con_fisica} traen fisica, {con_caja} caja, {con_bucle} funcion de bucle.",
    );
    println!(
        "  [M14]   el motor simula {simulados} ({}%); el resto se dibuja quieto en su sitio.",
        pct(simulados)
    );

    let sin = total - con_bhv;
    if sin > 0 {
        println!("  [M14]   {sin} sin comportamiento en la tabla: entran como estaticos.");
    }
}

/// El índice del comportamiento en `rm64_assets::behaviors::BEHAVIORS`.
///
/// # Se busca en la tabla del motor, no en una propia
///
/// Este binario depende de `rm64-assets`, y `BEHAVIORS` la genera el `build.rs` de ese crate a
/// partir de la misma referencia. Buscar aquí significa que el índice que se escribe en el blob
/// apunta, por construcción, a la entrada que el motor va a leer.
///
/// La alternativa —compilar los scripts otra vez aquí y numerarlos— habría dado dos tablas que
/// solo coinciden mientras las dos se ordenen igual. Un cambio en cualquiera de los dos
/// generadores desplazaría los índices y cada objeto ejecutaría el comportamiento del de al
/// lado, sin ningún error por el camino.
fn indice_de_comportamiento(nombre: &str) -> u16 {
    rm64_assets::behaviors::BEHAVIORS
        .binary_search_by_key(&nombre, |(n, _)| n)
        .map_or(Spawn::SIN_COMPORTAMIENTO, |i| i as u16)
}

/// De comportamiento de la referencia al número de `BehaviorType` del motor.
///
/// Solo se reconocen los siete que el motor sabe simular. **El resto entra como estático**, que
/// significa que se dibuja donde debe y no se mueve. Devolver «no lo conozco» y descartarlo
/// dejaría los mundos vacíos, que es peor de todas las maneras.
fn comportamiento_a_numero(nombre: &str) -> u8 {
    // El orden es el de `BehaviorType`: Static, Coin, Star, Goomba, Bobomb, MovingPlatform,
    // Door. Los números no se pueden reasignar sin tocar el motor.
    match nombre {
        "bhvYellowCoin"
        | "bhvOneCoin"
        | "bhvRedCoin"
        | "bhvCoinFormation"
        | "bhvSingleCoinGetsSpawned" => 1,
        "bhvStar" | "bhvStarSpawnCoordinates" | "bhvHiddenRedCoinStar" => 2,
        "bhvGoomba" | "bhvGoombaTripletSpawner" => 3,
        "bhvBobomb" => 4,
        "bhvDoor" | "bhvStarDoor" | "bhvDoorWarp" => 6,
        _ => 0,
    }
}

/// Recorre los scripts, colisiones (`SPECIAL_OBJECT*`) y macros (`MACRO_OBJECT*`) de cada nivel.
fn recoge_spawns(decomp: &Path, ids: &std::collections::HashMap<String, u16>) -> Vec<Spawn> {
    let mut fuera = Vec::new();
    let catalog = spawn_compiler::SpawnCatalog::from_decomp(decomp);
    let levels_root = decomp.join("levels");
    let Ok(entries) = std::fs::read_dir(&levels_root) else {
        return fuera;
    };
    let mut dirs_nivel: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    dirs_nivel.sort();

    for dir_nivel in dirs_nivel {
        if !dir_nivel.is_dir() {
            continue;
        }
        let Some(nivel) = dir_nivel
            .file_name()
            .and_then(|n| n.to_str())
            .map(nivel_por_carpeta)
            .filter(|&id| id != MODEL_LEVEL_GLOBAL)
        else {
            continue;
        };

        let mut scripts_area: std::collections::BTreeMap<u8, Vec<spawn_compiler::Spawn>> =
            std::collections::BTreeMap::new();
        let mut links_area: Vec<spawn_compiler::AreaLinks> = Vec::new();
        let mut specials_por_simbolo: std::collections::HashMap<
            String,
            Vec<spawn_compiler::Spawn>,
        > = std::collections::HashMap::new();
        let mut macros_por_simbolo: std::collections::HashMap<String, Vec<spawn_compiler::Spawn>> =
            std::collections::HashMap::new();

        escanea_ficheros_nivel(
            &dir_nivel,
            &catalog,
            &mut scripts_area,
            &mut links_area,
            &mut specials_por_simbolo,
            &mut macros_por_simbolo,
        );

        for link in links_area {
            let lista = scripts_area.entry(link.area).or_default();
            if let Some(ref sym) = link.terrain {
                if let Some(sp) = specials_por_simbolo.get(sym) {
                    lista.extend(sp.iter().cloned());
                }
            }
            if let Some(ref sym) = link.macro_objs {
                if let Some(mc) = macros_por_simbolo.get(sym) {
                    lista.extend(mc.iter().cloned());
                }
            }
        }

        // La tabla `Spawn` del blob vive en Flash XIP (no en `ObjectPool`, que filtra por `acts`
        // al cargar el área), así que permitimos hasta 512 entradas por área para no truncar actos.
        const TOPE_POR_AREA: usize = 512;
        for (area, objetos) in scripts_area {
            let mut emitidos = 0_usize;
            for o in objetos {
                if emitidos >= TOPE_POR_AREA {
                    break;
                }
                let bhv = indice_de_comportamiento(&o.comportamiento);
                if bhv == Spawn::SIN_COMPORTAMIENTO {
                    continue;
                }
                fuera.push(Spawn {
                    level: nivel,
                    area,
                    model: ids.get(&o.modelo).copied().unwrap_or(0) as u8,
                    behavior: comportamiento_a_numero(&o.comportamiento),
                    pos: o.pos,
                    yaw: o.yaw_s16,
                    pitch: o.pitch_s16,
                    roll: o.roll_s16,
                    param: o.param,
                    acts: o.actos,
                    bhv,
                    bhv_params: o.bhv_params,
                });
                emitidos += 1;
            }
        }
    }

    // Ordenada por (nivel, área) para que dos ejecuciones den el mismo blob y para que quien
    // filtre por área recorra posiciones contiguas.
    fuera.sort_by_key(|s| (s.level, s.area));
    fuera
}

/// Recorre recursivamente una carpeta de nivel recolectando scripts, `SPECIAL_OBJECT` y `MACRO_OBJECT`.
fn escanea_ficheros_nivel(
    dir: &Path,
    catalog: &spawn_compiler::SpawnCatalog,
    scripts_area: &mut std::collections::BTreeMap<u8, Vec<spawn_compiler::Spawn>>,
    links_area: &mut Vec<spawn_compiler::AreaLinks>,
    specials_por_simbolo: &mut std::collections::HashMap<String, Vec<spawn_compiler::Spawn>>,
    macros_por_simbolo: &mut std::collections::HashMap<String, Vec<spawn_compiler::Spawn>>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            escanea_ficheros_nivel(
                &path,
                catalog,
                scripts_area,
                links_area,
                specials_por_simbolo,
                macros_por_simbolo,
            );
            continue;
        }

        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        let contenido = filtra_version_us(&contenido);

        if contenido.contains("AREA(") {
            for (area, objetos) in
                spawn_compiler::SpawnCompiler::parse_content_with_catalog(&contenido, Some(catalog))
            {
                scripts_area.entry(area).or_default().extend(objetos);
            }
            links_area.extend(spawn_compiler::SpawnCompiler::parse_area_links(&contenido));
        }
        if contenido.contains("SPECIAL_OBJECT") {
            specials_por_simbolo.extend(
                spawn_compiler::SpawnCompiler::parse_special_arrays_with_catalog(
                    &contenido,
                    Some(catalog),
                ),
            );
        }
        if contenido.contains("MACRO_OBJECT") {
            macros_por_simbolo.extend(
                spawn_compiler::SpawnCompiler::parse_macro_arrays_with_catalog(
                    &contenido,
                    Some(catalog),
                ),
            );
        }
    }
}
