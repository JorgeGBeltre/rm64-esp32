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
mod geo_compiler;
mod level_compiler;
mod mesh_compiler;
mod spawn_compiler;

use bhv_compiler::BehaviorCompiler;
use blob_writer::BlobWriter;
use geo_compiler::{GeoCompiler, Modelo};
use level_compiler::LevelCompiler;
use mesh_compiler::MeshCompiler;
use rm64_assets::{AreaHeader, MeshHeader, ModelHeader, ModelPart, Spawn, MODEL_LEVEL_GLOBAL};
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
            "  [M11] Sus pixeles ocuparian {} KiB y NO estan: la referencia no trae datos de imagen.",
            bytes / 1024
        );

        // El desglose importa: una malla con textura Y normales sale gris, y una con textura y
        // sin normales sale del color plano de su primer vertice, que en las texturadas suele ser
        // el blanco neutro. Ninguna de las dos ensena la imagen, pero se ven distinto.
        let con_normales = geo
            .meshes
            .iter()
            .filter(|m| {
                m.flags & rm64_assets::mesh_flags::TEXTURED != 0
                    && m.flags & rm64_assets::mesh_flags::NORMALS != 0
            })
            .count();
        println!(
            "  [M11]   de ellas {} tambien traen normales (salen grises) y {} van a color plano.",
            con_normales,
            geo.con_textura - con_normales
        );
    }

    let (luces, luces_sin_resolver) = geo.resuelve_luces();
    {
        let con_luz = geo
            .meshes
            .iter()
            .filter(|m| m.light != MeshHeader::SIN_LUZ)
            .count();
        let con_normales = geo
            .meshes
            .iter()
            .filter(|m| m.flags & rm64_assets::mesh_flags::NORMALS != 0)
            .count();
        let iluminables = geo
            .meshes
            .iter()
            .filter(|m| {
                m.flags & rm64_assets::mesh_flags::NORMALS != 0 && m.light != MeshHeader::SIN_LUZ
            })
            .count();

        println!(
            "  [M11] Luces: {} definiciones distintas; {} mallas cargan una ({} sin resolver).",
            luces.len(),
            con_luz,
            luces_sin_resolver
        );
        println!(
            "  [M11]   de las {} mallas con normales, {} ya se pueden iluminar de verdad.",
            con_normales, iluminables
        );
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

    // El terreno de cada área, que es la mayor parte de lo que se ve.
    let areas_crudas = recoge_areas(decomp_path);
    let (tabla, piezas, tabla_areas) = tabla_de_modelos(&modelos, &areas_crudas, &geo.por_nombre);
    println!(
        "  [M11] Terreno: {} areas con geometria.",
        tabla_areas.len()
    );
    println!(
        "  [M11] Tabla de modelos: {} entradas (nivel, modelo) con {} piezas.",
        tabla.len(),
        piezas.len()
    );

    // Y quién aparece en cada área.
    let spawns = recoge_spawns(decomp_path, &ids_de_modelo(decomp_path));
    println!("  [M14] Apariciones de objeto: {}.", spawns.len());
    informe_comportamientos(&spawns);

    // **La colisión no va en este blob.** La extrae `rm64-assets/build.rs` a `collision.bin`, y
    // tener dos extractores de lo mismo era peor que tener uno: `col_compiler.rs` contaba 44.010
    // triángulos, los guardaba en `f32` —que rompe la aritmética entera que exige el test
    // punto-en-triángulo—, distinguía cuatro tipos de superficie donde el otro distinguía nueve,
    // y al final escribía una lista vacía. Se ha borrado. La sección se conserva porque el
    // formato del blob es posicional.
    match BlobWriter::write_archive(
        &out_bin,
        &geo.vertices,
        &geo.indices,
        &geo.meshes,
        &tabla,
        &piezas,
        &tabla_areas,
        &spawns,
        &luces,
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
    /// Las texturas que las mallas piden, por simbolo: `(bits, ancho, alto)`.
    ///
    /// **Solo los metadatos.** Los pixeles no estan en el arbol de la referencia: los
    /// `#include "*.rgba16.inc.c"` apuntan a ficheros que genera `extract_assets.py` a partir de
    /// una ROM base, y aqui no hay ni ROM ni ficheros. Se recogen igual porque el vinculo
    /// —que malla usa que textura, de que tamano y formato— si esta en el codigo, y es
    /// exactamente la mitad del trabajo que no depende del dato que falta.
    texturas: std::collections::BTreeMap<String, (u32, u16, u16)>,
    /// Cuantas mallas quedaron vinculadas a una textura.
    con_textura: usize,
    /// Las definiciones de luz vistas, por simbolo.
    ///
    /// A diferencia de las texturas, **el dato esta entero**: un `Lights1` son nueve numeros en
    /// el propio codigo C. Se recogen al leer cada fichero y se resuelven a indice al final,
    /// porque una malla puede cargar una luz definida mas arriba en su mismo fichero.
    luces: std::collections::BTreeMap<String, rm64_assets::LightDef>,
    /// Que luz pidio cada malla, por su indice en `meshes`.
    luz_de_malla: Vec<Option<String>>,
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

        self.luz_de_malla
            .push(m.luz.as_ref().map(|l| l.simbolo.clone()));

        self.meshes.push(MeshHeader {
            mesh_id: id,
            // Se resuelve al final, cuando estan todas las definiciones. Ver `resuelve_luces`.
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

        // Las luces del fichero, antes que sus mallas: son datos y no comandos, viven arriba.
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
    recoge_cargas(&decomp.join("levels"), MODEL_LEVEL_GLOBAL, &mut cargas);

    let mut fuera = Vec::new();
    for (modelo, layout, nivel) in cargas {
        let piezas = GeoCompiler::aplana(&layout, &layouts);
        if piezas.is_empty() {
            continue;
        }
        fuera.push(Modelo {
            id: ids.get(&modelo).copied().unwrap_or(0),
            nombre: modelo,
            geo: layout,
            piezas,
            nivel,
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

/// Junta los `LOAD_MODEL_FROM_GEO`, anotando de qué nivel es cada uno.
///
/// # Por qué hace falta el nivel
///
/// Los `MODEL_*` **se reutilizan**: `0x17` es el árbol de cuatro niveles distintos. Sin el
/// nivel, la tabla se quedaría con el último que se leyera y tres mundos dibujarían el árbol
/// equivocado — sin error, solo con el árbol de otro sitio.
///
/// El nivel sale del nombre de la carpeta bajo `levels/`. Lo que está suelto ahí —
/// `levels/scripts.c` tiene 145 cargas— es común a todo el juego y va como
/// [`MODEL_LEVEL_GLOBAL`].
fn recoge_cargas(dir: &Path, nivel: u8, fuera: &mut Vec<(String, String, u8)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Solo el primer nivel de carpetas nombra un nivel; más abajo (areas/1/…) se
            // hereda el de arriba.
            let hijo = if nivel == MODEL_LEVEL_GLOBAL {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map_or(MODEL_LEVEL_GLOBAL, nivel_por_carpeta)
            } else {
                nivel
            };
            recoge_cargas(&path, hijo, fuera);
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if contenido.contains("LOAD_MODEL_FROM_GEO(") {
            fuera.extend(
                GeoCompiler::parse_model_loads(&contenido)
                    .into_iter()
                    .map(|(m, g)| (m, g, nivel)),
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
    por_nombre: &std::collections::HashMap<String, u16>,
) -> (Vec<ModelHeader>, Vec<ModelPart>, Vec<AreaHeader>) {
    let mut tabla = Vec::new();
    let mut piezas = Vec::new();
    let mut tabla_areas = Vec::new();

    for m in modelos {
        let inicio = piezas.len();

        for p in &m.piezas {
            let Some(&mesh) = por_nombre.get(&p.display_list) else {
                continue;
            };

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

    // Y el terreno, que comparte el array de piezas: una pieza de área y una de modelo son la
    // misma cosa —una malla con su sitio— y separarlas duplicaría el código que las lee.
    for (nivel, area, lista) in areas {
        let inicio = piezas.len();

        for p in lista {
            let Some(&mesh) = por_nombre.get(&p.display_list) else {
                continue;
            };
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

    // La búsqueda en la placa es binaria, así que el orden no es cosmético: sin él, `model()`
    // devolvería `None` para modelos que sí están.
    tabla.sort_by_key(|m| (m.level, m.model));
    tabla_areas.sort_by_key(|a| (a.level, a.area));
    (tabla, piezas, tabla_areas)
}

impl Geometria {
    /// Convierte los simbolos de luz en indices, y devuelve la tabla.
    ///
    /// # Se resuelve al final y no al vuelo
    ///
    /// Una display list puede cargar una luz definida en otro fichero —los niveles comparten sus
    /// `Lights1` entre varias mallas—, asi que al compilar una malla la definicion puede no
    /// haberse leido todavia. Resolver al final es lo que evita perder esas.
    ///
    /// Una malla que pida una luz que no aparece en ninguna parte se queda en
    /// [`MeshHeader::SIN_LUZ`] y **se cuenta**: es geometria que se vera plana sin que nadie lo
    /// haya decidido.
    fn resuelve_luces(&mut self) -> (Vec<rm64_assets::LightDef>, usize) {
        let tabla: Vec<rm64_assets::LightDef> = self.luces.values().copied().collect();
        let indice: std::collections::BTreeMap<&String, u16> = self
            .luces
            .keys()
            .enumerate()
            .filter_map(|(i, k)| u16::try_from(i).ok().map(|i| (k, i)))
            .collect();

        let mut sin_resolver = 0;
        for (m, simbolo) in self.meshes.iter_mut().zip(&self.luz_de_malla) {
            let Some(sim) = simbolo else { continue };
            match indice.get(sim) {
                Some(&i) => m.light = i,
                None => sin_resolver += 1,
            }
        }

        (tabla, sin_resolver)
    }
}

/// Convierte una pieza del compilador de geo layouts a su forma en el blob.
fn pieza_a_blob(p: &geo_compiler::Pieza, mesh: u16) -> ModelPart {
    ModelPart {
        mesh,
        // Q8.8: 256 es 1.0. Se acota a lo que cabe; la escala mayor de la referencia es ocho,
        // así que el tope no se toca.
        scale_q8: (p.escala * 256.0).clamp(0.0, 65535.0) as u16,
        layer: capa_a_numero(&p.capa),
        branch: p
            .rama
            .as_ref()
            .map_or(ModelPart::SIN_RAMA, |(_, n)| *n as u8),
        offset: p.offset,
    }
}

/// El terreno de cada área: `(nivel, área, piezas)`.
///
/// # De dónde sale
///
/// El script de un nivel declara sus áreas con `AREA(índice, geo)`, y ese geo layout es la raíz
/// de todo lo que se dibuja en ella: el terreno, el cielo y los nodos de cámara. El compilador
/// de geo layouts ya sabe aplanarlo — no hace falta nada nuevo, solo saber por dónde empezar.
fn recoge_areas(decomp: &Path) -> Vec<(u8, u8, Vec<geo_compiler::Pieza>)> {
    let mut layouts = std::collections::HashMap::new();
    recoge_layouts(&decomp.join("levels"), &mut layouts);
    recoge_layouts(&decomp.join("actors"), &mut layouts);

    let mut declaradas = Vec::new();
    recoge_declaraciones_de_area(&decomp.join("levels"), MODEL_LEVEL_GLOBAL, &mut declaradas);

    let mut fuera = Vec::new();
    for (nivel, area, raiz) in declaradas {
        // Un área sin nivel conocido no se puede indexar: el terreno no tiene versión global.
        if nivel == MODEL_LEVEL_GLOBAL {
            continue;
        }
        let piezas = GeoCompiler::aplana(&raiz, &layouts);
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

    for entry in entries.flatten() {
        let path = entry.path();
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

/// Quita los comentarios de bloque de un trozo de argumentos.
pub(crate) fn sin_comentarios(s: &str) -> String {
    let mut fuera = String::with_capacity(s.len());
    let mut resto = s;

    while let Some(i) = resto.find("/*") {
        fuera.push_str(&resto[..i]);
        match resto[i..].find("*/") {
            Some(j) => resto = &resto[i + j + 2..],
            None => return fuera,
        }
    }
    fuera.push_str(resto);
    fuera
}

/// El número de una capa de render a partir de su nombre.
///
/// El orden **es** la semántica de dibujo del original (`include/sm64.h`), así que los números
/// no se pueden reasignar: decidirían qué geometría tapa a cuál.
fn capa_a_numero(nombre: &str) -> u8 {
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
        "bhvYellowCoin" | "bhvCoinFormation" | "bhvSingleCoinGetsSpawned" => 1,
        "bhvStar" | "bhvStarSpawnCoordinates" | "bhvHiddenRedCoinStar" => 2,
        "bhvGoomba" | "bhvGoombaTripletSpawner" => 3,
        "bhvBobomb" | "bhvBobombBuddy" => 4,
        "bhvDoor" | "bhvStarDoor" => 6,
        _ => 0,
    }
}

/// Recorre los scripts de nivel juntando las apariciones de objeto.
fn recoge_spawns(decomp: &Path, ids: &std::collections::HashMap<String, u16>) -> Vec<Spawn> {
    let mut fuera = Vec::new();
    junta_spawns(&decomp.join("levels"), MODEL_LEVEL_GLOBAL, ids, &mut fuera);

    // Ordenada por (nivel, área) para que dos ejecuciones den el mismo blob y para que quien
    // filtre por área recorra posiciones contiguas.
    fuera.sort_by_key(|s| (s.level, s.area));
    fuera
}

/// La parte recursiva.
fn junta_spawns(
    dir: &Path,
    nivel: u8,
    ids: &std::collections::HashMap<String, u16>,
    fuera: &mut Vec<Spawn>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let hijo = if nivel == MODEL_LEVEL_GLOBAL {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map_or(MODEL_LEVEL_GLOBAL, nivel_por_carpeta)
            } else {
                nivel
            };
            junta_spawns(&path, hijo, ids, fuera);
            continue;
        }

        // Un objeto sin nivel conocido no se puede colocar en ninguna parte.
        if nivel == MODEL_LEVEL_GLOBAL {
            continue;
        }
        let Ok(contenido) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !contenido.contains("OBJECT(") && !contenido.contains("OBJECT_WITH_ACTS(") {
            continue;
        }

        for (area, objetos) in spawn_compiler::SpawnCompiler::parse_content(&contenido) {
            for o in objetos {
                fuera.push(Spawn {
                    level: nivel,
                    area,
                    model: ids.get(&o.modelo).copied().unwrap_or(0) as u8,
                    behavior: comportamiento_a_numero(&o.comportamiento),
                    pos: o.pos,
                    yaw: o.yaw,
                    param: 0,
                    acts: o.actos,
                    bhv: indice_de_comportamiento(&o.comportamiento),
                });
            }
        }
    }
}
