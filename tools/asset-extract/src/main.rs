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

mod bhv_compiler;
mod blob_writer;
mod col_compiler;
mod geo_compiler;
mod level_compiler;
mod mesh_compiler;

use bhv_compiler::BehaviorCompiler;
use blob_writer::BlobWriter;
use col_compiler::CollisionCompiler;
use geo_compiler::{GeoCompiler, Modelo};
use level_compiler::LevelCompiler;
use mesh_compiler::MeshCompiler;
use rm64_assets::MeshHeader;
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

    let mut total_surfaces = 0;
    let mut total_spawns = 0;
    let mut total_scripts = 0;

    let levels_dir = decomp_path.join("levels");
    let data_dir = decomp_path.join("data");

    if data_dir.exists() {
        scan_directory_recursive(
            &data_dir,
            &mut total_surfaces,
            &mut total_spawns,
            &mut total_scripts,
        );
    }
    if levels_dir.exists() {
        scan_directory_recursive(
            &levels_dir,
            &mut total_surfaces,
            &mut total_spawns,
            &mut total_scripts,
        );
    }

    println!("  [ADR-023] Transpilados {total_scripts} scripts de comportamiento.");
    println!(
        "  [M4 / M14] Extraídas colisiones ({total_surfaces} triángulos) y spawns ({total_spawns} objetos) a través de los cursos y castillo."
    );

    // Las display lists que un geo layout dibuja directamente. Son puntos de entrada tan
    // válidos como las que no llama nadie, y sin ellas 17 piezas se quedaban sin malla.
    let mut raices_geo = std::collections::HashSet::new();
    for dir in [&levels_dir, &decomp_path.join("actors")] {
        recoge_raices_geo(dir, &mut raices_geo);
    }

    // La geometría: el trabajo de verdad.
    let mut geo = Geometria::default();
    for dir in [&levels_dir, &decomp_path.join("actors")] {
        if dir.exists() {
            recoge_mallas(dir, &raices_geo, &mut geo);
        }
    }

    println!(
        "  [M11] Compiladas {} mallas: {} vertices, {} triangulos, de {} ficheros de modelo.",
        geo.meshes.len(),
        geo.vertices.len(),
        geo.indices.len() / 3,
        geo.ficheros
    );

    // Los modelos: qué display lists dibuja cada uno y dónde.
    let modelos = recoge_modelos(decomp_path, &geo);
    let (resueltas, huerfanas) = cuenta_resolucion(&modelos, &geo.por_nombre);

    println!(
        "  [M11] Resueltos {} modelos con {} piezas; {resueltas} apuntan a una malla y {huerfanas} no.",
        modelos.len(),
        modelos.iter().map(|m| m.piezas.len()).sum::<usize>(),
    );

    // **El blob NO se escribe dentro de la referencia.** `$RM64_DECOMP` es de solo lectura por
    // ADR-002: dejar ahí un fichero generado ensucia el árbol que sirve de especificación y
    // hace que un `git status` en la decompilación mienta.
    let out_bin = salida();
    if let Some(padre) = out_bin.parent() {
        let _ = std::fs::create_dir_all(padre);
    }

    let surfaces = Vec::new();
    match BlobWriter::write_archive(
        &out_bin,
        &geo.vertices,
        &geo.indices,
        &geo.meshes,
        &surfaces,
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

/// La geometría de todo el juego, acumulada.
#[derive(Default)]
struct Geometria {
    vertices: Vec<rm64_assets::Vertex>,
    indices: Vec<u16>,
    meshes: Vec<MeshHeader>,
    ficheros: usize,
    /// De nombre de display list a índice de malla.
    ///
    /// Es la costura entre los dos compiladores: el de mallas produce geometría con el nombre
    /// de la display list raíz, y el de geo layouts pide geometría por ese mismo nombre.
    por_nombre: std::collections::HashMap<String, u16>,
}

impl Geometria {
    /// Añade una malla ya compilada, rebasando sus índices al slice global.
    ///
    /// Los índices se guardan **relativos a la malla**, no absolutos: así el rasterizador
    /// indexa el slice que le dan sin sumar nada dentro del bucle.
    fn anade(&mut self, m: &mesh_compiler::CompiledMesh) {
        let Ok(id) = u16::try_from(self.meshes.len()) else {
            return;
        };

        self.meshes.push(MeshHeader {
            mesh_id: id,
            flags: if m.normals {
                rm64_assets::mesh_flags::NORMALS
            } else {
                0
            },
            vertex_start: self.vertices.len() as u32,
            vertex_count: m.vertices.len() as u32,
            index_start: self.indices.len() as u32,
            index_count: m.indices.len() as u32,
        });

        self.vertices.extend_from_slice(&m.vertices);
        self.indices.extend_from_slice(&m.indices);
        // Si dos ficheros definieran una display list con el mismo nombre, gana la primera. No
        // pasa: los nombres llevan el segmento y la dirección de origen.
        self.por_nombre.entry(m.name.clone()).or_insert(id);
    }
}

/// Recorre un árbol compilando la geometría de todo fichero que declare display lists.
///
/// # Por qué no basta con `model.inc.c`
///
/// Era el filtro obvio y dejaba fuera 76 display lists que los geo layouts sí dibujan: los
/// submodelos de actor viven en `1.inc.c`, `2.inc.c`…, los cuadros en `painting.inc.c` y algún
/// nivel las mete en `leveldata.c`. El nombre del fichero no es la regla; tener un `Gfx[]` sí.
fn recoge_mallas(dir: &Path, raices_geo: &std::collections::HashSet<String>, geo: &mut Geometria) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            recoge_mallas(&path, raices_geo, geo);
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

        geo.ficheros += 1;
        for m in MeshCompiler::parse_content_con_raices(&contenido, raices_geo) {
            geo.anade(&m);
        }
    }
}

/// Junta las display lists que los geo layouts dibujan directamente.
fn recoge_raices_geo(dir: &Path, fuera: &mut std::collections::HashSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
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
        if !contenido.contains("GeoLayout ") {
            continue;
        }

        // Se recogen de las propias líneas: no hace falta aplanar el árbol para saber qué
        // display lists menciona.
        for l in contenido.lines() {
            let l = l.trim();
            for nodo in [
                "GEO_DISPLAY_LIST",
                "GEO_ANIMATED_PART",
                "GEO_TRANSLATE_NODE_WITH_DL",
            ] {
                let Some(args) = l
                    .strip_prefix(nodo)
                    .and_then(|r| r.trim_start().strip_prefix('('))
                    .and_then(|d| d.rfind(')').map(|i| &d[..i]))
                else {
                    continue;
                };
                if let Some(dl) = args.split(',').next_back() {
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
fn scan_directory_recursive(
    dir: &Path,
    total_surfaces: &mut usize,
    total_spawns: &mut usize,
    total_scripts: &mut usize,
) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                scan_directory_recursive(&path, total_surfaces, total_spawns, total_scripts);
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
                            if content.contains("COL_VERTEX(") {
                                if let Ok(surfaces) = CollisionCompiler::parse_content(&content) {
                                    *total_surfaces += surfaces.len();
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

/// Recorre la referencia montando los modelos: `MODEL_*` → piezas colocadas.
fn recoge_modelos(decomp: &Path, geo: &Geometria) -> Vec<Modelo> {
    let _ = geo;

    // Los identificadores numéricos.
    let ids = std::fs::read_to_string(decomp.join("include/model_ids.h"))
        .map(|s| GeoCompiler::parse_model_ids(&s))
        .unwrap_or_default();

    // Todos los geo layouts del juego, de cualquier fichero que los declare.
    let mut layouts = std::collections::HashMap::new();
    recoge_layouts(&decomp.join("levels"), &mut layouts);
    recoge_layouts(&decomp.join("actors"), &mut layouts);

    // Y las asociaciones modelo → layout de los scripts de nivel.
    let mut cargas = Vec::new();
    recoge_cargas(&decomp.join("levels"), &mut cargas);

    let mut fuera = Vec::new();
    for (modelo, layout) in cargas {
        let piezas = GeoCompiler::aplana(&layout, &layouts);
        if piezas.is_empty() {
            continue;
        }
        fuera.push(Modelo {
            id: ids.get(&modelo).copied().unwrap_or(0),
            nombre: modelo,
            geo: layout,
            piezas,
        });
    }

    fuera
}

/// Junta los `GeoLayout[]` de todos los ficheros de un árbol.
fn recoge_layouts(dir: &Path, fuera: &mut std::collections::HashMap<String, String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            recoge_layouts(&path, fuera);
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
        fuera.extend(GeoCompiler::parse_layouts(&contenido));
    }
}

/// Junta los `LOAD_MODEL_FROM_GEO` de todos los scripts de nivel.
fn recoge_cargas(dir: &Path, fuera: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            recoge_cargas(&path, fuera);
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if contenido.contains("LOAD_MODEL_FROM_GEO(") {
            fuera.extend(GeoCompiler::parse_model_loads(&contenido));
        }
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
