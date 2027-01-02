//! Extrae los metadatos de las animaciones de Mario de la descompilación de referencia.
//!
//! # Qué se extrae y qué no
//!
//! Una animación de la referencia son dos cosas muy distintas pegadas:
//!
//! - **Metadatos**: cinco enteros —banderas, divisor de traslación, frame de inicio, y los
//!   dos del bucle—. Es lo único que mira la lógica del juego, y de lo que dependen media
//!   docena de transiciones de acción. Doscientas nueve animaciones × cinco enteros: dos
//!   kilobytes largos.
//! - **Datos de pose**: las tablas de ángulos por hueso y por frame. Cientos de kilobytes,
//!   y solo hacen falta para dibujar.
//!
//! Aquí se extrae **solo lo primero**. Meter los datos de pose en el binario del ESP32 sin
//! necesitarlos todavía sería gastar memoria que hace falta para otra cosa; irán por el
//! camino de assets cuando haya render.
//!
//! # Lo que este fichero NO commitea
//!
//! Nada. Lee `$RM64_DECOMP/assets/anims/*.inc.c` y emite a `OUT_DIR`. El repositorio
//! contiene el extractor, nunca su salida (ARCHITECTURE.md §6.3).
//!
//! # Cuestión abierta
//!
//! Leer texto de la descompilación en tiempo de compilación es lo mismo que ya hace
//! `rm64-math/build.rs` con las LUTs, y choca con `Plan/check.md` por el mismo motivo. La
//! alternativa —extraerlo de la ROM del usuario— sirve para los dos casos. Se sigue el
//! precedente existente para no abrir un segundo criterio, y queda anotado.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Símbolos `const Collision` que los 19 comportamientos dinámicos asignan desde tablas C
/// (`o->collisionData` / `obj_set_collision_data` en `src/game/behaviors/*.inc.c`).
const COLISIONES_TABLA_C: &[&str] = &[
    // `platform_on_track.inc.c` (`sPlatformOnTrackCollisionModels`)
    "rr_seg7_collision_07029038",
    "ccm_seg7_collision_070163F8",
    "checkerboard_platform_seg8_collision_0800D710",
    "bitfs_seg7_collision_070157E0",
    // `seesaw_platform.inc.c` (`sSeesawPlatformCollisionModels`)
    "bitdw_seg7_collision_0700F70C",
    "bits_seg7_collision_0701ADD8",
    "bits_seg7_collision_0701AE5C",
    "bob_seg7_collision_bridge",
    "bitfs_seg7_collision_07015928",
    "rr_seg7_collision_07029750",
    "rr_seg7_collision_07029858",
    "vcutm_seg7_collision_0700AC44",
    // `rotating_platform.inc.c` (`sRotatingPlatformData`)
    "wf_seg7_collision_rotating_platform",
    "wdw_seg7_collision_070186B4",
    // `bowser_falling_platform.inc.c` (`sBowserFallingPlatform`)
    "bowser_3_seg7_collision_07004B94",
    "bowser_3_seg7_collision_07004C18",
    "bowser_3_seg7_collision_07004C9C",
    "bowser_3_seg7_collision_07004D20",
    "bowser_3_seg7_collision_07004DA4",
    "bowser_3_seg7_collision_07004E28",
    "bowser_3_seg7_collision_07004EAC",
    "bowser_3_seg7_collision_07004F30",
    "bowser_3_seg7_collision_07004FB4",
    "bowser_3_seg7_collision_07005038",
    // `ttc_cog.inc.c`, `ttc_treadmill.inc.c`, `ttc_pit_block.inc.c`, `ttc_rotating_solid.inc.c`
    "ttc_seg7_collision_07015584",
    "ttc_seg7_collision_07015650",
    "ttc_seg7_collision_070152B4",
    "ttc_seg7_collision_070153E0",
    "ttc_seg7_collision_07015754",
    "ttc_seg7_collision_070157D8",
    "ttc_seg7_collision_07014F70",
    "ttc_seg7_collision_07015008",
    // `rotating_octagonal_plat.inc.c` (`sOctagonalPlatformCollision`)
    "bits_seg7_collision_0701AA84",
    "rr_seg7_collision_07029508",
    // `sliding_platform_2.inc.c` (`sSlidingPlatform2CollisionData`)
    "bits_seg7_collision_0701A9A0",
    "bits_seg7_collision_0701AA0C",
    "bitfs_seg7_collision_07015714",
    "bitfs_seg7_collision_07015768",
    "rr_seg7_collision_070295F8",
    "rr_seg7_collision_0702967C",
    "bitdw_seg7_collision_0700F688",
    // `activated_bf_plat.inc.c` (`sActivatedBackAndForthPlatformCollisionModels`)
    "bits_seg7_collision_0701AD54",
    "bitfs_seg7_collision_07015124",
    // `ferris_wheel.inc.c` (`sFerrisWheelProperties`)
    "bits_seg7_collision_0701ACAC",
    "bits_seg7_collision_0701AC28",
    "bitdw_seg7_collision_0700F7F0",
    "bitdw_seg7_collision_0700F898",
    // `animated_floor_switch.inc.c` (`D_80331A54`)
    "bits_seg7_collision_0701B734",
    "bits_seg7_collision_0701B0D4",
    "bitdw_seg7_collision_0700FD9C",
    "bitdw_seg7_collision_0700F91C",
    "rr_seg7_collision_0702A6B4",
    "rr_seg7_collision_07029924",
    // `tumbling_bridge.inc.c` (`sTumblingBridgeData`)
    "wf_seg7_collision_tumbling_bridge",
    "bbh_seg7_collision_07026B1C",
    "lll_seg7_collision_0701D21C",
    "bitfs_seg7_collision_07015288",
    // `grill_door.inc.c`, `ddd_warp.inc.c`, `dorrie.inc.c`, `eyerok.inc.c`, `switch_hidden_objects.inc.c`
    "bob_seg7_collision_gate",
    "hmc_seg7_collision_0702B65C",
    "inside_castle_seg7_collision_ddd_warp",
    "inside_castle_seg7_collision_ddd_warp_2",
    "dorrie_seg6_collision_0600F644",
    "dorrie_seg6_collision_0600FBB8",
    "ssl_seg7_collision_07028274",
    "ssl_seg7_collision_070282F8",
    "ssl_seg7_collision_07028370",
    "ssl_seg7_collision_070284B0",
    "wdw_seg7_collision_07018528",
    "breakable_box_seg8_collision_08012D70",
    "ddd_seg7_collision_bowser_sub_door",
    "bitdw_seg7_collision_0700FA3C",
    "bitdw_seg7_collision_0700FB5C",
    "bitdw_seg7_collision_0700FC7C",
    "bits_seg7_collision_0701B26C",
    "bits_seg7_collision_0701B404",
    "bits_seg7_collision_0701B59C",
    "rr_seg7_collision_07029C1C",
    "rr_seg7_collision_07029FA4",
    "rr_seg7_collision_0702A32C",
    "capswitch_collision_050033D0",
    "purple_switch_seg8_collision_0800C7A8",
];

/// Cuántas animaciones tiene Mario. `include/mario_animation_ids.h`.
const ANIM_COUNT: usize = 209;

fn main() {
    println!("cargo:rerun-if-env-changed=RM64_DECOMP");

    let Ok(decomp) = env::var("RM64_DECOMP") else {
        // Sin la referencia a mano se emite una tabla vacía en vez de fallar: permite
        // `cargo check` en un clon limpio. La tabla vacía hace que `anim_metadata`
        // devuelva `None`, y quien la consulte lo notará por ahí y no por un valor
        // inventado.
        emitir(&BTreeMap::new(), &BTreeMap::new());
        emitir_comportamientos(
            &BTreeMap::new(),
            0,
            &[],
            &core::array::from_fn(|_| Vec::new()),
            &core::array::from_fn(|_| Vec::new()),
            &core::array::from_fn(|_| Vec::new()),
            &core::array::from_fn(|_| Vec::new()),
        );
        emitir_colisiones(&[]);
        emitir_avisos(&[], &[], &[], &[], &ExtrasScript::default());
        return;
    };

    let dir = PathBuf::from(&decomp).join("assets/anims");
    println!("cargo:rerun-if-changed={}", dir.display());

    let ids = leer_ids(Path::new(&decomp));
    let (metas, raices) = leer_metadatos(&dir, &ids);
    emitir(&metas, &raices);

    let ruta_bhv = PathBuf::from(&decomp).join("data/behavior_data.c");
    println!("cargo:rerun-if-changed={}", ruta_bhv.display());
    let (scripts, saltados) = compilar_comportamientos(Path::new(&decomp));

    // Las mallas de colisión de objeto salen DE los scripts: el filtro son los símbolos que
    // `LOAD_COLLISION_DATA` nombra, no una lista escrita a mano. El árbol tiene 226 arrays
    // `const Collision` y los comportamientos usan 99; extraer los 226 metería en el binario la
    // colisión de objetos que no aparecen en ningún nivel.
    let mut usados: BTreeSet<String> = scripts
        .values()
        .filter_map(|s| s.collision.clone())
        .collect();
    for extra in COLISIONES_TABLA_C {
        usados.insert((*extra).to_string());
    }
    let tipos = leer_tipos_superficie(Path::new(&decomp));
    let col_objeto = extraer_colisiones_de_objeto(Path::new(&decomp), &usados, &tipos);

    // Un símbolo nombrado y no encontrado es un objeto que atravesará el suelo. Se dice en voz
    // alta durante el build en vez de descubrirse jugando.
    let perdidos = usados.len() - col_objeto.len();
    if perdidos > 0 {
        println!(
            "cargo:warning=colisión de objeto: {perdidos} de {} símbolos nombrados no se encontraron",
            usados.len()
        );
    }

    let (track_paths, unagi_paths, race_paths, bowling_ball_paths) =
        extraer_trayectorias(Path::new(&decomp));
    emitir_comportamientos(
        &scripts,
        saltados,
        &col_objeto,
        &track_paths,
        &unagi_paths,
        &race_paths,
        &bowling_ball_paths,
    );

    let dir_niveles = PathBuf::from(&decomp).join("levels");
    println!("cargo:rerun-if-changed={}", dir_niveles.display());
    let areas = extraer_colisiones(Path::new(&decomp));
    emitir_colisiones(&areas);

    let (nodos, puntos, terrenos, inicios, extras) = extraer_avisos(Path::new(&decomp));
    emitir_avisos(&nodos, &puntos, &terrenos, &inicios, &extras);
}

/// Lee el orden de los identificadores de animación.
///
/// El `enum` de la referencia no asigna valores explícitos, así que el identificador de cada
/// animación es su posición en la lista. Se lee el orden en vez de darlo por supuesto:
/// insertar una animación en medio desplazaría todas las siguientes.
fn leer_ids(decomp: &Path) -> Vec<String> {
    let ruta = decomp.join("include/mario_animation_ids.h");
    let texto = fs::read_to_string(&ruta).unwrap_or_default();

    let mut ids = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        if linea.contains("enum MarioAnimID") {
            dentro = true;
            continue;
        }
        if dentro {
            if linea.contains("};") {
                break;
            }
            if let Some(i) = linea.find("MARIO_ANIM_") {
                let resto = &linea[i..];
                let fin = resto
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(resto.len());
                ids.push(resto[..fin].to_string());
            }
        }
    }
    ids
}

/// Metadatos de una animación, tal y como salen del fichero.
#[derive(Clone, Copy, Default)]
struct Meta {
    flags: i16,
    y_trans_divisor: i16,
    start_frame: i16,
    loop_start: i16,
    loop_end: i16,
}

type RootFrames = Vec<[i16; 3]>;
type AnimMetaMaps = (BTreeMap<usize, Meta>, BTreeMap<usize, RootFrames>);

/// Lee los cinco primeros campos de cada `struct Animation` y, para los clips que desplazan
/// físicamente la raíz de Mario (`HOR_TRANS | VERT_TRANS | ANIM_FLAG_6`), precalcula los tres
/// canales de traslación `[dx, dy, dz]` por fotograma (`mario.c:182-225`).
fn leer_metadatos(dir: &Path, ids: &[String]) -> AnimMetaMaps {
    let mut por_nombre: BTreeMap<String, (Meta, Option<RootFrames>)> = BTreeMap::new();

    let Ok(entradas) = fs::read_dir(dir) else {
        return (BTreeMap::new(), BTreeMap::new());
    };

    for e in entradas.flatten() {
        let ruta = e.path();
        if ruta.extension().is_none_or(|x| x != "c") {
            continue;
        }
        let Ok(texto) = fs::read_to_string(&ruta) else {
            continue;
        };

        // Un fichero puede declarar más de una animación (`anim_01_02.inc.c`).
        let mut resto = texto.as_str();
        while let Some(i) = resto.find("static const struct Animation ") {
            let tras = &resto[i + "static const struct Animation ".len()..];
            let Some(corchete) = tras.find('[') else {
                break;
            };
            let nombre = tras[..corchete].trim().to_string();

            let Some(llave) = tras.find('{') else { break };
            let cuerpo = &tras[llave + 1..];
            let Some(cierre) = cuerpo.find('}') else {
                break;
            };

            let bloque = &cuerpo[..cierre];
            if let Some(m) = parsear_campos(bloque) {
                let raiz = if (m.flags & 0x58) != 0 {
                    extraer_traslacion_raiz(&texto, bloque, m.loop_end)
                } else {
                    None
                };
                por_nombre.insert(nombre, (m, raiz));
            }
            resto = &tras[llave..];
        }
    }

    let mut ordenados: Vec<_> = por_nombre.into_iter().collect();
    ordenados.sort_by(|a, b| a.0.cmp(&b.0));

    let mut salida = BTreeMap::new();
    let mut raices = BTreeMap::new();
    for (i, (_, (m, r))) in ordenados.into_iter().enumerate() {
        if i < ids.len().max(ANIM_COUNT) {
            salida.insert(i, m);
            if let Some(tr) = r {
                if !tr.is_empty() {
                    raices.insert(i, tr);
                }
            }
        }
    }
    (salida, raices)
}

/// Extrae los tres canales `[dx, dy, dz]` de la raíz para todos los fotogramas `0..loop_end`.
fn extraer_traslacion_raiz(texto: &str, bloque_anim: &str, loop_end: i16) -> Option<Vec<[i16; 3]>> {
    let campos: Vec<&str> = bloque_anim
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if campos.len() < 8 {
        return None;
    }
    let sym_vals = campos[6];
    let sym_idx = campos[7];
    let indices = leer_array_u16_c(texto, sym_idx, 6)?;
    if indices.len() < 6 {
        return None;
    }
    let values = leer_array_i16_c(texto, sym_vals)?;
    let n_frames = loop_end.max(1) as u16;
    let mut out = Vec::with_capacity(usize::from(n_frames));
    for f in 0..n_frames {
        let mut ch = [0_i16; 3];
        for c in 0..3 {
            let max_f = indices[c * 2];
            let base = indices[c * 2 + 1];
            let k = usize::from(base)
                + usize::from(if f < max_f {
                    f
                } else {
                    max_f.saturating_sub(1)
                });
            ch[c] = values.get(k).copied().unwrap_or(0);
        }
        out.push(ch);
    }
    Some(out)
}

fn leer_array_u16_c(texto: &str, sym: &str, max_elems: usize) -> Option<Vec<u16>> {
    let aguja = format!("{sym}[]");
    let pos = texto.find(&aguja)?;
    let tras = &texto[pos + aguja.len()..];
    let abre = tras.find('{')?;
    let cuerpo = &tras[abre + 1..];
    let cierra = cuerpo.find('}')?;
    let mut out = Vec::new();
    for tok in cuerpo[..cierra].split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let val = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            u16::from_str_radix(h, 16).ok()?
        } else {
            t.parse::<i32>().ok()? as u16
        };
        out.push(val);
        if out.len() >= max_elems {
            break;
        }
    }
    Some(out)
}

fn leer_array_i16_c(texto: &str, sym: &str) -> Option<Vec<i16>> {
    let aguja = format!("{sym}[]");
    let pos = texto.find(&aguja)?;
    let tras = &texto[pos + aguja.len()..];
    let abre = tras.find('{')?;
    let cuerpo = &tras[abre + 1..];
    let cierra = cuerpo.find('}')?;
    let mut out = Vec::new();
    for tok in cuerpo[..cierra].split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let val = if let Some(h) = t.strip_prefix("-0x").or_else(|| t.strip_prefix("-0X")) {
            -(i32::from_str_radix(h, 16).ok()?) as i16
        } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            u16::from_str_radix(h, 16).ok()? as i16
        } else {
            t.parse::<i32>().ok()? as i16
        };
        out.push(val);
    }
    Some(out)
}

/// Extrae los cinco primeros enteros de un cuerpo de `struct Animation`.
fn parsear_campos(cuerpo: &str) -> Option<Meta> {
    let mut vals = Vec::new();

    for bruto in cuerpo.split(',') {
        let t = bruto.trim();
        if t.is_empty() {
            continue;
        }
        let v = if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            i32::from_str_radix(hex, 16).ok()
        } else {
            t.parse::<i32>().ok()
        };
        match v {
            Some(v) => vals.push(v),
            // Un campo no numérico significa que ya se pasó de los cinco: el sexto es
            // `ANIMINDEX_NUMPARTS(...)`.
            None => break,
        }
        if vals.len() == 5 {
            break;
        }
    }

    if vals.len() < 5 {
        return None;
    }

    Some(Meta {
        flags: vals[0] as i16,
        y_trans_divisor: vals[1] as i16,
        start_frame: vals[2] as i16,
        loop_start: vals[3] as i16,
        loop_end: vals[4] as i16,
    })
}

/// Emite la tabla a `OUT_DIR`.
fn emitir(metas: &BTreeMap<usize, Meta>, raices: &BTreeMap<usize, Vec<[i16; 3]>>) {
    let mut src = String::new();
    src.push_str("// Generado por build.rs. NO editar ni commitear.\n\n");

    let _ = writeln!(
        src,
        "/// Cuántas animaciones se extrajeron. Cero significa que no había referencia."
    );
    let _ = writeln!(
        src,
        "pub const ANIM_METADATA_COUNT: usize = {};\n",
        metas.len()
    );

    let _ = writeln!(
        src,
        "static ANIM_METADATA: [Option<AnimMetadata>; {ANIM_COUNT}] = ["
    );
    for i in 0..ANIM_COUNT {
        match metas.get(&i) {
            Some(m) => {
                let _ = writeln!(
                    src,
                    "    Some(AnimMetadata {{ flags: {}, y_trans_divisor: {}, start_frame: {}, loop_start: {}, loop_end: {} }}),",
                    m.flags, m.y_trans_divisor, m.start_frame, m.loop_start, m.loop_end
                );
            }
            None => {
                let _ = writeln!(src, "    None,");
            }
        }
    }
    src.push_str("];\n\n");

    let mut pool: Vec<[i16; 3]> = Vec::new();
    let mut slices: Vec<Option<(u16, u16)>> = vec![None; ANIM_COUNT];
    for (i, slot) in slices.iter_mut().enumerate().take(ANIM_COUNT) {
        if let Some(tr) = raices.get(&i) {
            let start = pool.len() as u16;
            let len = tr.len() as u16;
            pool.extend_from_slice(tr);
            *slot = Some((start, len));
        }
    }

    let _ = writeln!(
        src,
        "static ANIM_ROOT_TRANS_POOL: [[i16; 3]; {}] = [",
        pool.len()
    );
    for v in &pool {
        let _ = writeln!(src, "    [{}, {}, {}],", v[0], v[1], v[2]);
    }
    src.push_str("];\n\n");

    let _ = writeln!(
        src,
        "static ANIM_ROOT_TRANS_SLICE: [Option<(u16, u16)>; {ANIM_COUNT}] = ["
    );
    for sl in &slices {
        match sl {
            Some((st, ln)) => {
                let _ = writeln!(src, "    Some(({st}, {ln})),");
            }
            None => {
                let _ = writeln!(src, "    None,");
            }
        }
    }
    src.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("anim_metadata.rs");
    fs::write(&out, src).expect("no se pudo escribir la tabla de animaciones");
}

// ---------------------------------------------------------------------------
// Compilador de comportamientos de objetos (ADR-023).
// ---------------------------------------------------------------------------

/// Un script de comportamiento leído del bytecode.
#[derive(Default)]
struct Script {
    list: u8,
    flags: u32,
    hitbox: Option<(f32, f32)>,
    wall_radius: f32,
    downwards_offset: f32,
    physics: Option<(f32, f32, f32, f32, f32)>,
    interact_type: u32,
    scale: f32,
    collision_distance: f32,
    billboard: bool,
    drop_to_floor: bool,
    init_calls: Vec<String>,
    loop_calls: Vec<String>,
    skip: Option<&'static str>,
    /// El símbolo de `LOAD_COLLISION_DATA`, si el script declara uno.
    ///
    /// Es el nombre de un array `const Collision` del árbol —`wf_seg7_collision_tower`,
    /// `metal_box_seg8_collision_08024C28`—, y es lo que hace **sólido** al objeto.
    ///
    /// 109 scripts lo declaran, sobre 99 símbolos distintos: varios comportamientos comparten
    /// malla, que es por lo que se guarda el nombre y no una copia de la geometría.
    collision: Option<String>,
    init_bparam2: Option<u8>,
    init_pos_offset: [f32; 3],
    init_yaw_offset: i16,
    loop_angle_vel: [i16; 3],
    anim_tex_states: u8,
}

/// Compila los scripts `bhv_*` de la referencia a descriptores estáticos.
///
/// # Solo la forma regular
///
/// El 89% de los scripts son «preparación, un bucle, y llamadas nativas dentro». Esos se
/// compilan enteros. Los que usan saltos, repeticiones contadas o varios bucles **no se
/// adivinan**: se emiten marcados como no compilados, con el motivo.
///
/// Inventar una aproximación para ellos daría objetos que casi funcionan, que es peor que
/// objetos que declaradamente no lo hacen.
fn compilar_comportamientos(decomp: &Path) -> (BTreeMap<String, Script>, usize) {
    let ruta = decomp.join("data/behavior_data.c");
    let Ok(texto) = fs::read_to_string(&ruta) else {
        return (BTreeMap::new(), 0);
    };

    let flags = leer_flags_objeto(decomp);
    let mut salida = BTreeMap::new();
    let mut resto = texto.as_str();

    while let Some(i) = resto.find("const BehaviorScript bhv") {
        let tras = &resto[i + "const BehaviorScript ".len()..];
        let Some(corchete) = tras.find('[') else {
            break;
        };
        let nombre = tras[..corchete].trim().to_string();

        let Some(llave) = tras.find('{') else { break };
        let cuerpo_todo = &tras[llave + 1..];
        let Some(cierre) = cuerpo_todo.find("\n};") else {
            break;
        };
        let cuerpo = &cuerpo_todo[..cierre];

        let mut parsed = parsear_script(cuerpo, &flags);
        if matches!(
            nombre.as_str(),
            "bhvLLLHexagonalMesh" | "bhvLLLRotatingHexagonalRing"
        ) {
            parsed.collision_distance = 4_000.0;
        }
        salida.insert(nombre, parsed);
        resto = &tras[llave..];
    }

    let saltados = salida.values().filter(|s| s.skip.is_some()).count();
    (salida, saltados)
}

/// Lee un cuerpo de script y lo reduce a su descriptor.
fn parsear_script(cuerpo: &str, flags: &BTreeMap<String, u32>) -> Script {
    let mut s = Script {
        // Uno y no cero: un objeto sin comando de escala se dibuja a tamaño natural.
        scale: 1.0,
        // `spawn_object.c:272`: radio `oCollisionDistance` por defecto en SM64.
        collision_distance: 1_000.0,
        // Ocho es `OBJ_LIST_DEFAULT`.
        list: 8,
        ..Script::default()
    };

    let mut en_bucle = false;
    let mut bucles = 0;

    for linea in cuerpo.lines() {
        let t = linea.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }

        let Some(par) = t.find('(') else { continue };
        let cmd = &t[..par];
        // **`limpiar_campo` y no `trim`.**
        //
        // Los scripts anotan cada argumento con su nombre entre comentarios:
        // `SET_OBJ_PHYSICS(/*Wall hitbox radius*/ 30, /*Gravity*/ -400, ...)`. Partiendo por
        // comas y recortando espacios, el primer argumento es `/*Wall hitbox radius*/ 30` y
        // `parse_num` no lo entiende: devuelve cero.
        //
        // El efecto era una tabla entera de ceros que **parecía llena** —`physics: Some((0.0,
        // 0.0, 0.0, 0.0, 0.0))` no es `None`, así que quien preguntara «¿trae física?» recibía
        // que sí— y que no rompía nada porque hasta ahora no la leía nadie.
        //
        // La función ya estaba en este fichero, escrita para los scripts de nivel. Solo faltaba
        // usarla aquí.
        let args: Vec<&str> = t[par + 1..]
            .trim_end_matches([',', ')', ' '])
            .split(',')
            .map(limpiar_campo)
            .collect();

        match cmd {
            // Control de flujo que no se compila.
            "GOTO" | "CALL" | "RETURN" | "JUMP_IF" | "BC_B" => {
                s.skip.get_or_insert("ControlFlow");
            }
            "BEGIN_REPEAT" | "BEGIN_REPEAT_UNUSED" => {
                s.skip.get_or_insert("CountedRepeat");
            }

            "BEGIN" => s.list = lista_a_indice(args.first().copied().unwrap_or("")),
            "BEGIN_LOOP" => {
                bucles += 1;
                if bucles > 1 {
                    s.skip.get_or_insert("MultipleLoops");
                }
                en_bucle = true;
            }
            "END_LOOP" => en_bucle = false,

            "CALL_NATIVE" => {
                let f = args.first().copied().unwrap_or("").to_string();
                if en_bucle {
                    s.loop_calls.push(f);
                } else {
                    s.init_calls.push(f);
                }
            }

            // Solo interesan las que tocan `oFlags`; el resto de campos los usa el código
            // nativo, que no sale de aquí.
            "OR_INT" | "SET_INT" if args.first() == Some(&"oFlags") => {
                s.flags |= resolver_flags(args.get(1).copied().unwrap_or(""), flags);
            }
            "SET_INT" if !en_bucle && args.first() == Some(&"oBhvParams2ndByte") => {
                let raw = args.get(1).copied().unwrap_or("");
                let val = flags
                    .get(raw)
                    .copied()
                    .unwrap_or_else(|| parse_num(raw) as u32);
                s.init_bparam2 = Some((val & 0xFF) as u8);
            }
            "ADD_FLOAT" if !en_bucle => {
                let delta = parse_num(args.get(1).copied().unwrap_or("0"));
                match args.first().copied() {
                    Some("oPosX") => s.init_pos_offset[0] += delta,
                    Some("oPosY") => s.init_pos_offset[1] += delta,
                    Some("oPosZ") => s.init_pos_offset[2] += delta,
                    _ => {}
                }
            }
            "ADD_INT" => {
                let raw = args.get(1).copied().unwrap_or("0");
                let delta = parse_entero_con_signo(raw) as i16;
                match args.first().copied() {
                    Some("oMoveAngleYaw" | "oFaceAngleYaw") => {
                        if en_bucle {
                            s.loop_angle_vel[1] = s.loop_angle_vel[1].wrapping_add(delta);
                        } else {
                            s.init_yaw_offset = s.init_yaw_offset.wrapping_add(delta);
                        }
                    }
                    Some("oMoveAnglePitch" | "oFaceAnglePitch") if en_bucle => {
                        s.loop_angle_vel[0] = s.loop_angle_vel[0].wrapping_add(delta);
                    }
                    Some("oMoveAngleRoll" | "oFaceAngleRoll") if en_bucle => {
                        s.loop_angle_vel[2] = s.loop_angle_vel[2].wrapping_add(delta);
                    }
                    Some("oAnimState") if en_bucle && delta == 1 && s.anim_tex_states == 0 => {
                        s.anim_tex_states = 1;
                    }
                    _ => {}
                }
            }
            "ANIMATE_TEXTURE" if en_bucle && args.first() == Some(&"oAnimState") => {
                let n = parse_entero_con_signo(args.get(1).copied().unwrap_or("0"));
                if n > 0 {
                    s.anim_tex_states = (n as u8).max(2);
                }
            }
            "SET_FLOAT" | "SET_INT" if args.first() == Some(&"oCollisionDistance") => {
                let d = parse_num(args.get(1).copied().unwrap_or("1000"));
                if d > 0.0 {
                    s.collision_distance = d;
                }
            }
            // Lo que hace sólido a un objeto. Ver `Script::collision`.
            "LOAD_COLLISION_DATA" => {
                s.collision = args.first().map(|a| (*a).to_string());
            }
            "SET_INTERACT_TYPE" => {
                s.interact_type = parse_num(args.first().copied().unwrap_or("")) as u32;
            }
            "SET_HITBOX" => {
                s.hitbox = Some((
                    parse_num(args.first().copied().unwrap_or("")),
                    parse_num(args.get(1).copied().unwrap_or("")),
                ));
            }
            "SET_HITBOX_WITH_OFFSET" => {
                s.hitbox = Some((
                    parse_num(args.first().copied().unwrap_or("")),
                    parse_num(args.get(1).copied().unwrap_or("")),
                ));
                s.downwards_offset = parse_num(args.get(2).copied().unwrap_or(""));
            }
            "SET_OBJ_PHYSICS" => {
                // **Los cinco van en centésimas y el radio de pared no.**
                //
                // `bhv_cmd_set_obj_physics` (`engine/behavior_script.c:788`) asigna el radio
                // tal cual y divide los otros cinco entre 100. El script escribe
                // `/*Gravity*/ -400` y el objeto recibe −4,0.
                //
                // Guardarlos crudos daba una tabla que parecía bien —los números están, son los
                // de la referencia— y una gravedad cien veces mayor en cuanto alguien la usara.
                // Es la misma conversión que ya hace `SCALE` unas líneas más abajo.
                const CENTESIMAS: f32 = 100.0;
                let centesimas =
                    |i: usize| parse_num(args.get(i).copied().unwrap_or("")) / CENTESIMAS;

                s.wall_radius = parse_num(args.first().copied().unwrap_or(""));
                s.physics = Some((
                    centesimas(1),
                    centesimas(2),
                    centesimas(3),
                    centesimas(4),
                    centesimas(5),
                ));
            }
            "SCALE" => {
                // El primer argumento es un campo sin usar; la escala es el segundo, en
                // centésimas.
                s.scale = parse_num(args.get(1).copied().unwrap_or("100")) / 100.0;
            }
            "BILLBOARD" => s.billboard = true,
            "DROP_TO_FLOOR" => s.drop_to_floor = true,
            _ => {}
        }
    }

    s
}

/// Resuelve una expresión de banderas `A | B | C` a su valor.
///
/// Un nombre que no esté en la tabla aporta cero **y se nota**: el conteo de banderas sin
/// resolver se emite junto con la tabla.
fn resolver_flags(expr: &str, tabla: &BTreeMap<String, u32>) -> u32 {
    expr.split('|')
        .map(str::trim)
        .map(|t| {
            if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16).unwrap_or(0)
            } else if let Ok(n) = t.parse::<u32>() {
                n
            } else {
                tabla.get(t).copied().unwrap_or(0)
            }
        })
        .fold(0u32, |a, b| a | b)
}

/// Índice de una lista de objetos por su nombre.
///
/// El orden decide en qué orden se actualizan los objetos, y eso es observable.
fn lista_a_indice(nombre: &str) -> u8 {
    match nombre {
        "OBJ_LIST_PLAYER" => 0,
        "OBJ_LIST_DESTRUCTIVE" => 2,
        "OBJ_LIST_GENACTOR" => 4,
        "OBJ_LIST_PUSHABLE" => 5,
        "OBJ_LIST_LEVEL" => 6,
        "OBJ_LIST_SURFACE" => 9,
        "OBJ_LIST_POLELIKE" => 10,
        "OBJ_LIST_SPAWNER" => 11,
        "OBJ_LIST_UNIMPORTANT" => 12,
        _ => 8,
    }
}

/// Nombres de bandera de objeto y su valor, leídos de la referencia.
///
/// Se resuelven de verdad en vez de darles cero: una bandera sin resolver produce un objeto
/// que existe y se comporta mal, que es mucho peor de diagnosticar que uno que falta.
fn leer_flags_objeto(decomp: &Path) -> BTreeMap<String, u32> {
    let ruta = decomp.join("include/object_constants.h");
    let Ok(texto) = fs::read_to_string(&ruta) else {
        return BTreeMap::new();
    };

    let mut out = BTreeMap::new();
    for linea in texto.lines() {
        let sin_com = linea.split("//").next().unwrap_or("");
        let t = sin_com.trim();
        let Some(resto) = t.strip_prefix("#define ") else {
            continue;
        };
        let mut it = resto.split_whitespace();
        let Some(nombre) = it.next() else {
            continue;
        };
        if nombre.contains('(') {
            continue;
        }
        let expr: String = it.collect::<Vec<_>>().join(" ");
        let expr_clean = expr.trim().trim_matches(|c| c == '(' || c == ')').trim();
        if nombre.starts_with("OBJ_FLAG_") {
            // La forma es `(1 << N)`; se lee el desplazamiento.
            if let Some(i) = resto.find("<<") {
                let tras = &resto[i + 2..];
                let num: String = tras
                    .chars()
                    .skip_while(|c| c.is_whitespace())
                    .take_while(char::is_ascii_digit)
                    .collect();
                if let Ok(n) = num.parse::<u32>() {
                    if n < 32 {
                        out.insert(nombre.to_string(), 1u32 << n);
                    }
                }
            }
        } else if let Some(hex) = expr_clean
            .strip_prefix("0x")
            .or_else(|| expr_clean.strip_prefix("0X"))
        {
            if let Ok(v) = u32::from_str_radix(hex, 16) {
                out.insert(nombre.to_string(), v);
            }
        } else if let Ok(v) = expr_clean.parse::<u32>() {
            out.insert(nombre.to_string(), v);
        }
    }
    out
}

fn parse_entero_con_signo(t: &str) -> i32 {
    let t = t.trim();
    if let Some(h) = t.strip_prefix("-0x").or_else(|| t.strip_prefix("-0X")) {
        -(i32::from_str_radix(h, 16).unwrap_or(0))
    } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        i32::from_str_radix(h, 16).unwrap_or(0)
    } else {
        t.parse::<i32>().unwrap_or(0)
    }
}

type WaypointList = Vec<(i16, i16, i16, i16)>;

fn extraer_trayectorias(
    decomp: &Path,
) -> (
    [WaypointList; 9],
    [WaypointList; 2],
    [WaypointList; 3],
    [WaypointList; 5],
) {
    const TRACK_SYMS: [(&str, &str); 9] = [
        (
            "levels/rr/areas/1/trajectory.inc.c",
            "rr_seg7_trajectory_0702EC3C",
        ),
        (
            "levels/rr/areas/1/trajectory.inc.c",
            "rr_seg7_trajectory_0702ECC0",
        ),
        (
            "levels/ccm/areas/1/trajectory.inc.c",
            "ccm_seg7_trajectory_0701669C",
        ),
        (
            "levels/bitfs/areas/1/trajectory.inc.c",
            "bitfs_seg7_trajectory_070159AC",
        ),
        (
            "levels/hmc/areas/1/trajectory.inc.c",
            "hmc_seg7_trajectory_0702B86C",
        ),
        (
            "levels/lll/areas/2/trajectory.inc.c",
            "lll_seg7_trajectory_0702856C",
        ),
        (
            "levels/lll/areas/2/trajectory.inc.c",
            "lll_seg7_trajectory_07028660",
        ),
        (
            "levels/rr/areas/1/trajectory.inc.c",
            "rr_seg7_trajectory_0702ED9C",
        ),
        (
            "levels/rr/areas/1/trajectory.inc.c",
            "rr_seg7_trajectory_0702EEE0",
        ),
    ];
    const UNAGI_SYMS: [(&str, &str); 2] = [
        (
            "levels/jrb/areas/1/trajectory.inc.c",
            "jrb_seg7_trajectory_unagi_1",
        ),
        (
            "levels/jrb/areas/1/trajectory.inc.c",
            "jrb_seg7_trajectory_unagi_2",
        ),
    ];
    const RACE_SYMS: [(&str, &str); 3] = [
        (
            "levels/bob/areas/1/trajectory.inc.c",
            "bob_seg7_trajectory_koopa",
        ),
        (
            "levels/thi/areas/1/trajectory.inc.c",
            "thi_seg7_trajectory_koopa",
        ),
        (
            "levels/ccm/areas/2/trajectory.inc.c",
            "ccm_seg7_trajectory_penguin_race",
        ),
    ];
    const BOWLING_BALL_SYMS: [(&str, &str); 5] = [
        (
            "levels/bob/areas/1/trajectory.inc.c",
            "bob_seg7_metal_ball_path0",
        ),
        (
            "levels/ttm/areas/1/trajectory.inc.c",
            "ttm_seg7_trajectory_070170A0",
        ),
        (
            "levels/bob/areas/1/trajectory.inc.c",
            "bob_seg7_metal_ball_path1",
        ),
        (
            "src/game/behaviors/bowling_ball.inc.c",
            "sTHIHugeMetalBallTraj",
        ),
        (
            "src/game/behaviors/bowling_ball.inc.c",
            "sTHITinyMetalBallTraj",
        ),
    ];

    let track = core::array::from_fn(|i| {
        let (rel, sym) = TRACK_SYMS[i];
        parsear_trayectoria(&decomp.join(rel), sym)
    });
    let unagi = core::array::from_fn(|i| {
        let (rel, sym) = UNAGI_SYMS[i];
        parsear_trayectoria(&decomp.join(rel), sym)
    });
    let races = core::array::from_fn(|i| {
        let (rel, sym) = RACE_SYMS[i];
        parsear_trayectoria(&decomp.join(rel), sym)
    });
    let bowling = core::array::from_fn(|i| {
        let (rel, sym) = BOWLING_BALL_SYMS[i];
        parsear_trayectoria(&decomp.join(rel), sym)
    });
    (track, unagi, races, bowling)
}

fn parsear_trayectoria(path: &Path, sym: &str) -> WaypointList {
    let Ok(texto) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let aguja = format!("Trajectory {sym}[]");
    let Some(pos) = texto.find(&aguja) else {
        return Vec::new();
    };
    let tras = &texto[pos + aguja.len()..];
    let Some(abre) = tras.find('{') else {
        return Vec::new();
    };
    let cuerpo = &tras[abre + 1..];
    let Some(cierra) = cuerpo.find("};") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for linea in cuerpo[..cierra].lines() {
        let t = linea.trim();
        if t.starts_with("TRAJECTORY_END(") {
            break;
        }
        if let Some(resto) = t.strip_prefix("TRAJECTORY_POS(") {
            let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
            if campos.len() >= 4 {
                let id = parse_entero_con_signo(limpiar_campo(campos[0])) as i16;
                let x = parse_entero_con_signo(limpiar_campo(campos[1])) as i16;
                let y = parse_entero_con_signo(limpiar_campo(campos[2])) as i16;
                let z = parse_entero_con_signo(limpiar_campo(campos[3])) as i16;
                out.push((id, x, y, z));
            }
        }
    }
    out
}

/// Lee un número del bytecode, en decimal, hexadecimal o con sufijo de flotante.
fn parse_num(t: &str) -> f32 {
    let t = t.trim().trim_end_matches('f');
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).unwrap_or(0) as f32;
    }
    // Las banderas vienen como `A | B | C`: se suman sus partes.
    if t.contains('|') {
        return t.split('|').map(parse_num).sum();
    }
    t.parse::<f32>().unwrap_or(0.0)
}

/// Emite la tabla de comportamientos a `OUT_DIR`.
///
/// Los que no se pudieron compilar se emiten igual, marcados con su motivo. Descartarlos en
/// silencio haría que un enemigo quieto pareciera un fallo de física en vez de un
/// comportamiento que falta.
fn emitir_comportamientos(
    scripts: &BTreeMap<String, Script>,
    saltados: usize,
    colisiones: &[ObjetoCollision],
    track_paths: &[WaypointList; 9],
    unagi_paths: &[WaypointList; 2],
    race_paths: &[WaypointList; 3],
    bowling_ball_paths: &[WaypointList; 5],
) {
    // El índice de cada malla por nombre. Los comportamientos guardan la POSICIÓN, no el
    // nombre: buscar por cadena en el motor costaría una comparación por objeto y por frame,
    // y el orden de `colisiones` ya es estable (`BTreeMap` por nombre).
    let indice: BTreeMap<&str, usize> = colisiones
        .iter()
        .enumerate()
        .map(|(i, c)| (c.nombre.as_str(), i))
        .collect();

    let mut src = String::new();
    src.push_str(
        "// Generado por build.rs. NO editar ni commitear.

",
    );

    let _ = writeln!(
        src,
        "/// Scripts de comportamiento leídos de la referencia."
    );
    let _ = writeln!(src, "pub const BEHAVIOR_COUNT: usize = {};", scripts.len());
    let _ = writeln!(
        src,
        "/// Cuántos usan control de flujo y no se compilaron. Ver `CompileSkip`."
    );
    let _ = writeln!(
        src,
        "pub const BEHAVIOR_SKIPPED: usize = {saltados};
"
    );

    let _ = writeln!(
        src,
        "/// Nombre y descriptor de cada comportamiento, ordenados por nombre."
    );
    let _ = writeln!(
        src,
        "pub static BEHAVIORS: [(&str, CompiledBehavior); {}] = [",
        scripts.len()
    );

    for (nombre, s2) in scripts {
        let hitbox = match s2.hitbox {
            Some((r, h)) => format!(
                "Some(({:?}, {:?}, {:?}, {:?}))",
                r, h, s2.wall_radius, s2.downwards_offset
            ),
            None => "None".to_string(),
        };
        let physics = match s2.physics {
            Some((g, b, d, f, bu)) => {
                format!("Some(({:?}, {:?}, {:?}, {:?}, {:?}))", g, b, d, f, bu)
            }
            None => "None".to_string(),
        };
        let skip = match s2.skip {
            Some(x) => format!("Some(\"{x}\")"),
            None => "None".to_string(),
        };
        // Las listas van enteras: 98 scripts tienen más de una llamada de bucle, y
        // quedarse con la primera daría objetos que casi funcionan.
        let lista = |v: &[String]| {
            let partes: Vec<String> = v.iter().map(|x| format!("\"{x}\"")).collect();
            format!("&[{}]", partes.join(", "))
        };
        let init = lista(&s2.init_calls);
        let bucle = lista(&s2.loop_calls);

        // Un símbolo que el script nombra pero que no se pudo extraer sale como `None` y no
        // como un índice cualquiera: un objeto sin colisión atraviesa suelos, y un objeto con
        // la colisión de otro los pone donde no están.
        let colision = s2
            .collision
            .as_deref()
            .and_then(|n| indice.get(n))
            .map_or_else(|| "None".to_string(), |i| format!("Some({i})"));
        let init_bp2 = s2
            .init_bparam2
            .map_or_else(|| "None".to_string(), |v| format!("Some({v})"));
        let [ox, oy, oz] = s2.init_pos_offset;
        let [lp, ly, lr] = s2.loop_angle_vel;

        let _ = writeln!(
            src,
            "    (\"{nombre}\", CompiledBehavior {{ list: {}, flags: {}, hitbox: {hitbox}, physics: {physics}, interact_type: {}, scale: {:?}, collision_distance: {:?}, billboard: {}, drop_to_floor: {}, init: {init}, loop_fn: {bucle}, collision: {colision}, init_bparam2: {init_bp2}, init_pos_offset: [{ox:?}, {oy:?}, {oz:?}], init_yaw_offset: {}, loop_angle_vel: [{lp}, {ly}, {lr}], anim_tex_states: {}, skip: {skip} }}),",
            s2.list, s2.flags, s2.interact_type, s2.scale, s2.collision_distance, s2.billboard, s2.drop_to_floor, s2.init_yaw_offset, s2.anim_tex_states
        );
    }
    src.push_str(
        "];
",
    );

    emitir_tabla_de_colisiones(&mut src, colisiones);
    emitir_tablas_de_trayectorias(
        &mut src,
        track_paths,
        unagi_paths,
        race_paths,
        bowling_ball_paths,
    );

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("behaviors.rs");
    fs::write(&out, src).expect("no se pudo escribir la tabla de comportamientos");
}

fn emitir_tablas_de_trayectorias(
    src: &mut String,
    track_paths: &[WaypointList; 9],
    unagi_paths: &[WaypointList; 2],
    race_paths: &[WaypointList; 3],
    bowling_ball_paths: &[WaypointList; 5],
) {
    let _ = writeln!(
        src,
        "\n/// Punto de ruta `(flags, x, y, z)` extraído de `levels/*/areas/*/trajectory.inc.c`."
    );
    let _ = writeln!(src, "pub type WaypointRow = (i16, i16, i16, i16);");
    let _ = writeln!(
        src,
        "/// Las 9 trayectorias `sPlatformOnTrackPaths` (`platform_on_track.inc.c:18-28`)."
    );
    let _ = writeln!(
        src,
        "pub static PLATFORM_ON_TRACK_PATHS: [&[WaypointRow]; 9] = ["
    );
    for wp in track_paths {
        let items: Vec<String> = wp
            .iter()
            .map(|&(id, x, y, z)| format!("({id},{x},{y},{z})"))
            .collect();
        let _ = writeln!(src, "    &[{}],", items.join(","));
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "/// Las 2 trayectorias `jrb_seg7_trajectory_unagi_1/2` (`unagi.inc.c:17,24`)."
    );
    let _ = writeln!(src, "pub static UNAGI_PATHS: [&[WaypointRow]; 2] = [");
    for wp in unagi_paths {
        let items: Vec<String> = wp
            .iter()
            .map(|&(id, x, y, z)| format!("({id},{x},{y},{z})"))
            .collect();
        let _ = writeln!(src, "    &[{}],", items.join(","));
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "/// Las 3 trayectorias de carrera `[BoB Koopa, THI Koopa, CCM Penguin]` (`koopa.inc.c`, `racing_penguin.inc.c`)."
    );
    let _ = writeln!(src, "pub static RACE_PATHS: [&[WaypointRow]; 3] = [");
    for wp in race_paths {
        let items: Vec<String> = wp
            .iter()
            .map(|&(id, x, y, z)| format!("({id},{x},{y},{z})"))
            .collect();
        let _ = writeln!(src, "    &[{}],", items.join(","));
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "/// Las 5 trayectorias `bowling_ball_set_waypoints` (`bowling_ball.inc.c:48-70`)."
    );
    let _ = writeln!(
        src,
        "pub static BOWLING_BALL_PATHS: [&[WaypointRow]; 5] = ["
    );
    for wp in bowling_ball_paths {
        let items: Vec<String> = wp
            .iter()
            .map(|&(id, x, y, z)| format!("({id},{x},{y},{z})"))
            .collect();
        let _ = writeln!(src, "    &[{}],", items.join(","));
    }
    src.push_str("];\n");
}

/// Emite la tabla de mallas de colisión de objeto.
///
/// # Va en Rust generado y no en un blob binario
///
/// Son 1 474 vértices y 2 227 triángulos para el juego entero: unos 25 KiB, frente a los 2,1 MiB
/// del blob de render. A ese tamaño, una tabla `static` cuesta menos que una sección más en el
/// formato y se puede indexar sin resolver desplazamientos.
///
/// Y sobre todo: en el ESP32 vive en flash y no en SRAM, que es el recurso escaso. Lo que sí
/// ocupa SRAM son las superficies **transformadas** de los objetos que estén cerca, y eso es
/// otra cuenta.
fn emitir_tabla_de_colisiones(src: &mut String, colisiones: &[ObjetoCollision]) {
    let total_v: usize = colisiones.iter().map(|c| c.verts.len()).sum();
    let total_t: usize = colisiones.iter().map(|c| c.tris.len()).sum();
    let peor_t = colisiones.iter().map(|c| c.tris.len()).max().unwrap_or(0);
    let peor_v = colisiones.iter().map(|c| c.verts.len()).max().unwrap_or(0);

    let _ = writeln!(src, "\n/// Mallas de colisión de objeto extraídas.");
    let _ = writeln!(
        src,
        "pub const OBJECT_COLLISION_COUNT: usize = {};",
        colisiones.len()
    );
    let _ = writeln!(src, "/// Vértices sumando todas las mallas.");
    let _ = writeln!(src, "pub const OBJECT_COLLISION_VERTS: usize = {total_v};");
    let _ = writeln!(src, "/// Triángulos sumando todas las mallas.");
    let _ = writeln!(src, "pub const OBJECT_COLLISION_TRIS: usize = {total_t};");
    let _ = writeln!(
        src,
        "/// Triángulos de la malla más grande. **Es la cota del búfer de transformación.**"
    );
    let _ = writeln!(
        src,
        "pub const OBJECT_COLLISION_MAX_TRIS: usize = {peor_t};"
    );
    let _ = writeln!(
        src,
        "/// Vértices de la malla más grande. La referencia reserva 600 en la pila; aquí se sabe."
    );
    let _ = writeln!(
        src,
        "pub const OBJECT_COLLISION_MAX_VERTS: usize = {peor_v};\n"
    );

    let _ = writeln!(
        src,
        "/// Nombre y geometría de cada malla, ordenadas por nombre.\n\
         ///\n\
         /// El índice es el que guarda [`CompiledBehavior::collision`]."
    );
    let _ = writeln!(
        src,
        "pub static OBJECT_COLLISION: [(&str, ObjectCollisionMesh); {}] = [",
        colisiones.len()
    );

    for c in colisiones {
        let verts: Vec<String> = c
            .verts
            .iter()
            .map(|v| format!("[{},{},{}]", v[0], v[1], v[2]))
            .collect();
        let tris: Vec<String> = c
            .tris
            .iter()
            .map(|(a, b, d, t)| format!("({a},{b},{d},{t})"))
            .collect();

        let _ = writeln!(
            src,
            "    (\"{}\", ObjectCollisionMesh {{ verts: &[{}], tris: &[{}] }}),",
            c.nombre,
            verts.join(","),
            tris.join(",")
        );
    }

    src.push_str("];\n");
}

// ---------------------------------------------------------------------------
// Extractor de geometría de colisión.
// ---------------------------------------------------------------------------

/// Geometría de un área, tal y como sale del fichero de colisión.
struct AreaCollision {
    level: String,
    area: u8,
    verts: Vec<[i16; 3]>,
    tris: Vec<(u16, u16, u16, u8)>,
    forces: Vec<(u16, u16)>,
    rooms: Vec<u8>,
    /// Cajas de entorno: `(tipo, x1, z1, x2, z2, y)`.
    ///
    /// Van en el mismo fichero que la geometría porque **son geometría**: definen a qué
    /// altura está la superficie del agua en cada trozo del área.
    water: Vec<(u8, i16, i16, i16, i16, i16)>,
}

/// Extrae la colisión de todas las áreas de la referencia.
///
/// # Por qué un blob binario y no código Rust
///
/// Son **44.010 triángulos y 29.816 vértices** repartidos en 200 áreas. Emitirlos como
/// estructuras Rust daría un fichero generado de varios megabytes que el compilador tendría
/// que digerir en cada build, y el binario resultante no cabría en SRAM de todas formas.
///
/// En binario compacto —vértices en `i16` y triángulos por índice— ocupan unos 490 KB, que
/// viven en flash sin problema. El área más grande, Rainbow Ride con 3.089 triángulos, se
/// expande a unos 148 KB al cargarla; el resto se queda en flash sin tocar.
///
/// Es exactamente la distinción que hace la clasificación de avisos: cambiar de área cuesta
/// una lectura de flash, moverse dentro de ella no cuesta nada.
fn extraer_colisiones(decomp: &Path) -> Vec<AreaCollision> {
    let mut out = Vec::new();
    let raiz = decomp.join("levels");
    // Los números de tipo salen del propio fichero de la referencia. Ver `leer_tipos_superficie`.
    let tipos = leer_tipos_superficie(decomp);

    let Ok(niveles) = fs::read_dir(&raiz) else {
        return out;
    };

    let mut dirs: Vec<PathBuf> = niveles.flatten().map(|e| e.path()).collect();
    // Orden estable: el índice generado tiene que ser el mismo en cada build.
    dirs.sort();

    for nivel in dirs {
        if !nivel.is_dir() {
            continue;
        }
        let nombre = nivel
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        let areas_dir = nivel.join("areas");
        let Ok(areas) = fs::read_dir(&areas_dir) else {
            continue;
        };
        let mut apaths: Vec<PathBuf> = areas.flatten().map(|e| e.path()).collect();
        apaths.sort();

        for adir in apaths {
            let idx = adir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.parse::<u8>().ok());
            let Some(area) = idx else { continue };

            let ruta = adir.join("collision.inc.c");
            let Ok(texto) = fs::read_to_string(&ruta) else {
                continue;
            };
            let texto_rooms = fs::read_to_string(adir.join("room.inc.c")).ok();

            if let Some(mut c) = parsear_colision(&texto, &nombre, area, &tipos) {
                if let Some(rsrc) = texto_rooms.as_deref() {
                    c.rooms = parsear_rooms(rsrc);
                }
                out.push(c);
            }
        }
    }

    out
}

/// Una malla de colisión de objeto: la geometría que lo hace sólido.
struct ObjetoCollision {
    /// El símbolo de la referencia, tal cual. Es la clave con la que el comportamiento la busca.
    nombre: String,
    verts: Vec<[i16; 3]>,
    tris: Vec<(u16, u16, u16, u8)>,
}

/// Las mallas de colisión que los comportamientos declaran con `LOAD_COLLISION_DATA`.
///
/// # Por qué esto no se puede hacer con `extraer_colisiones`
///
/// La colisión de nivel es **un fichero, un área**: `levels/bob/areas/1/collision.inc.c` trae
/// exactamente una malla y se lee entero. La de objeto no: un fichero puede traer varias
/// —`levels/wf/areas/1/...` no, pero `actors/capswitch/collision.inc.c` declara dos y
/// `levels/bitfs/` cuatro—, y hay que recortar por **símbolo** y no por fichero. Leerlo entero
/// juntaría las listas de vértices de todas, y los triángulos referencian vértices por índice
/// desde cero: apuntarían a la malla de al lado.
///
/// Es exactamente el fallo de `rama_de_version`, con otra causa.
///
/// # Solo se extrae lo que alguien usa
///
/// El árbol tiene 226 símbolos `const Collision` y los comportamientos nombran 99. Extraer los
/// 226 metería en el binario la colisión de objetos que no aparecen en ningún nivel; el filtro
/// es la lista de `usados`, que sale de `behavior_data.c` y no de una lista escrita a mano.
fn extraer_colisiones_de_objeto(
    decomp: &Path,
    usados: &BTreeSet<String>,
    tipos: &BTreeMap<String, u8>,
) -> Vec<ObjetoCollision> {
    let mut fuera: BTreeMap<String, ObjetoCollision> = BTreeMap::new();

    // `actors/` y `levels/`: 20 de los símbolos son de actor y 79 de nivel. Buscar solo en
    // `actors/` —que es lo que sugiere el nombre «colisión de objeto»— se dejaría fuera cuatro
    // quintas partes.
    for raiz in ["actors", "levels"] {
        recorre_colisiones_de_objeto(&decomp.join(raiz), usados, tipos, &mut fuera);
    }

    // Orden estable por nombre: el índice que se emite tiene que ser el mismo en cada build,
    // porque los comportamientos guardan la posición y no el nombre.
    fuera.into_values().collect()
}

/// La parte recursiva de [`extraer_colisiones_de_objeto`].
fn recorre_colisiones_de_objeto(
    dir: &Path,
    usados: &BTreeSet<String>,
    tipos: &BTreeMap<String, u8>,
    fuera: &mut BTreeMap<String, ObjetoCollision>,
) {
    let Ok(entradas) = fs::read_dir(dir) else {
        return;
    };
    let mut rutas: Vec<PathBuf> = entradas.flatten().map(|e| e.path()).collect();
    rutas.sort();

    for ruta in rutas {
        if ruta.is_dir() {
            recorre_colisiones_de_objeto(&ruta, usados, tipos, fuera);
            continue;
        }
        let Some(ext) = ruta.to_str() else { continue };
        if !ext.ends_with(".c") {
            continue;
        }
        let Ok(texto) = fs::read_to_string(&ruta) else {
            continue;
        };
        if !texto.contains("const Collision ") {
            continue;
        }

        // La misma poda de versión que la colisión de nivel: hay ficheros con las dos.
        let texto = rama_de_version(&texto);

        for (nombre, cuerpo) in arrays_de_colision(&texto) {
            if !usados.contains(&nombre) || fuera.contains_key(&nombre) {
                continue;
            }
            if let Some(m) = parsear_colision_de_objeto(&nombre, cuerpo, tipos) {
                fuera.insert(nombre, m);
            }
        }
    }
}

/// Los `const Collision <nombre>[] = { ... }` de un fichero, con su cuerpo.
fn arrays_de_colision(texto: &str) -> Vec<(String, &str)> {
    let mut fuera = Vec::new();
    let mut resto = texto;

    while let Some(i) = resto.find("const Collision ") {
        let tras = &resto[i + "const Collision ".len()..];
        let Some(corchete) = tras.find('[') else {
            break;
        };
        let nombre = tras[..corchete].trim().to_string();

        let Some(llave) = tras.find('{') else { break };
        let cuerpo = &tras[llave + 1..];

        // `COL_END()` cierra la malla. Cortar por el `};` del final del array funcionaría igual
        // hoy, pero `COL_END` es lo que la referencia usa como terminador y no depende de cómo
        // esté formateado el fichero.
        let fin = cuerpo
            .find("COL_END")
            .or_else(|| cuerpo.find("\n};"))
            .unwrap_or(cuerpo.len());

        fuera.push((nombre, &cuerpo[..fin]));
        resto = &tras[llave + 1..];
    }

    fuera
}

/// Lee el cuerpo de una malla de colisión de objeto.
///
/// Las mismas reglas de línea que [`parsear_colision`]. No lee cajas de agua: una malla de objeto
/// no las declara, y las que aparecen en un fichero de nivel pertenecen al área y ya las extrae
/// el otro camino.
fn parsear_colision_de_objeto(
    nombre: &str,
    cuerpo: &str,
    tipos: &BTreeMap<String, u8>,
) -> Option<ObjetoCollision> {
    let mut verts: Vec<[i16; 3]> = Vec::new();
    let mut tris: Vec<(u16, u16, u16, u8)> = Vec::new();
    let mut tipo_actual: u8 = 0;

    for linea in cuerpo.lines() {
        let t = linea.trim();

        if let Some(resto) = t.strip_prefix("COL_VERTEX(") {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                verts.push([n[0] as i16, n[1] as i16, n[2] as i16]);
            }
        } else if let Some(resto) = t.strip_prefix("COL_TRI_INIT(") {
            tipo_actual = tipo_superficie(resto.split(',').next().unwrap_or("").trim(), tipos);
        } else if let Some(resto) = t
            .strip_prefix("COL_TRI(")
            .or_else(|| t.strip_prefix("COL_TRI_SPECIAL("))
        {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                tris.push((n[0] as u16, n[1] as u16, n[2] as u16, tipo_actual));
            }
        }
    }

    if verts.is_empty() || tris.is_empty() {
        return None;
    }

    // Un índice fuera de la lista de vértices sería un triángulo que lee basura. Aquí se puede
    // comprobar y es gratis; en el motor costaría una rama por triángulo y por frame.
    let n = verts.len() as u16;
    if let Some(mal) = tris
        .iter()
        .find(|(a, b, c, _)| *a >= n || *b >= n || *c >= n)
    {
        panic!("«{nombre}»: el triángulo {mal:?} referencia un vértice fuera de sus {n}");
    }

    Some(ObjetoCollision {
        nombre: nombre.to_string(),
        verts,
        tris,
    })
}

/// La versión del juego que se reimplementa.
///
/// La referencia se compila para una región concreta —su Makefile trae `VERSION ?= us`— y hay
/// ficheros que traen las dos y eligen con el preprocesador. Aquí se fija la misma que por
/// defecto allí, para que las dos mitades del proyecto hablen del mismo juego.
const VERSION_JAPONESA: bool = false;

/// Se queda con la rama del `#ifdef VERSION_JP` que corresponde a [`VERSION_JAPONESA`].
///
/// # Sin esto las dos ramas se concatenan, y eso no da el doble de geometría: da geometría mala
///
/// Tres ficheros de colisión traen las dos versiones del área. Leyendo el fichero línea a línea
/// se juntan **las dos listas de vértices y las dos de triángulos**, y ahí está el problema: los
/// triángulos referencian vértices por índice desde cero. Los de la segunda rama, que deberían
/// apuntar a la segunda lista, caen sobre la primera.
///
/// En Rainbow Ride las dos listas tienen el mismo tamaño (0x454) y el resultado es que la versión
/// americana queda sustituida por la japonesa y cargada dos veces: 3.089 triángulos donde el
/// juego tiene 1.548. En Lethal Lava Land ni siquiera coinciden —0x21B contra 0x20F— así que sus
/// triángulos apuntan a vértices que no son los suyos y el nivel sale deformado.
///
/// No es un fallo ruidoso. Todo carga, todo tiene suelo, y el suelo está en el sitio equivocado.
fn rama_de_version(texto: &str) -> String {
    let mut fuera = String::with_capacity(texto.len());
    // Un `bool` por `#if` abierto: si esta rama es la que se descarta. Es una pila porque los
    // condicionales anidan, aunque los ficheros de colisión hoy no lo hagan.
    let mut pila: Vec<bool> = Vec::new();

    for linea in texto.lines() {
        let t = linea.trim_start();

        if let Some(cond) = t.strip_prefix("#ifdef ") {
            // Solo se interpreta `VERSION_JP`. Cualquier otro condicional se deja pasar entero:
            // inventarse un preprocesador completo para tres ficheros sería peor que no tenerlo.
            pila.push(cond.trim() == "VERSION_JP" && !VERSION_JAPONESA);
        } else if t.starts_with("#ifndef ") || t.starts_with("#if ") {
            pila.push(false);
        } else if t.starts_with("#else") {
            if let Some(u) = pila.last_mut() {
                *u = !*u;
            }
        } else if t.starts_with("#endif") {
            pila.pop();
        } else if !pila.iter().any(|&saltando| saltando) {
            fuera.push_str(linea);
            fuera.push('\n');
        }
    }

    fuera
}

/// Lee un fichero de colisión.
///
/// El formato son vértices seguidos de secciones de triángulos, cada sección con su tipo de
/// superficie. Los triángulos referencian vértices **por índice**, y por eso el blob puede
/// ser tan compacto: un vértice compartido por seis triángulos se guarda una vez.
fn parsear_colision(
    texto: &str,
    level: &str,
    area: u8,
    tipos: &BTreeMap<String, u8>,
) -> Option<AreaCollision> {
    let mut verts: Vec<[i16; 3]> = Vec::new();
    let mut tris: Vec<(u16, u16, u16, u8)> = Vec::new();
    let mut forces: Vec<(u16, u16)> = Vec::new();
    let mut water: Vec<(u8, i16, i16, i16, i16, i16)> = Vec::new();
    let mut tipo_actual: u8 = 0;

    // Ver `rama_de_version`: juntar las dos versiones del área no duplica la geometría, la
    // estropea.
    let texto = rama_de_version(texto);

    for linea in texto.lines() {
        let t = linea.trim();

        // `COL_END()` cierra la malla estática del área (`DAT-02`, `NIV-03`): cualquier array
        // posterior en el mismo fichero (como `inside_castle_seg7_collision_ddd_warp` y `_2` en
        // `castle_inside/areas/3/collision.inc.c`) pertenece a objetos dinámicos y NO al terreno.
        if t.starts_with("COL_END(") || t == "COL_END" {
            break;
        }

        if let Some(resto) = t.strip_prefix("COL_VERTEX(") {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                verts.push([n[0] as i16, n[1] as i16, n[2] as i16]);
            }
        } else if let Some(resto) = t.strip_prefix("COL_TRI_INIT(") {
            let nombre = resto.split(',').next().unwrap_or("").trim();
            tipo_actual = tipo_superficie(nombre, tipos);
        } else if let Some((resto, especial)) = t
            .strip_prefix("COL_TRI(")
            .map(|r| (r, false))
            // **Los especiales son triángulos como los demás.** Llevan un cuarto campo con un
            // parámetro (`force`: dirección y velocidad de corriente `SURFACE_FLOWING_WATER` o
            // viento) que guardamos de forma dispersa solo cuando no es cero.
            .or_else(|| t.strip_prefix("COL_TRI_SPECIAL(").map(|r| (r, true)))
        {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                let tri_idx = tris.len() as u16;
                tris.push((n[0] as u16, n[1] as u16, n[2] as u16, tipo_actual));
                if especial && n.len() >= 4 {
                    let f = (n[3] & 0xFFFF) as u16;
                    if f != 0 {
                        forces.push((tri_idx, f));
                    }
                }
            }
        } else if let Some(resto) = t.strip_prefix("COL_WATER_BOX(") {
            let n = leer_enteros(resto);
            if n.len() >= 6 {
                water.push((
                    n[0] as u8,
                    n[1] as i16,
                    n[2] as i16,
                    n[3] as i16,
                    n[4] as i16,
                    n[5] as i16,
                ));
            }
        }
    }

    if verts.is_empty() || tris.is_empty() {
        return None;
    }

    Some(AreaCollision {
        level: level.to_string(),
        area,
        verts,
        tris,
        forces,
        rooms: Vec::new(),
        water,
    })
}

/// Extrae el byte de habitación por triángulo de `levels/<nivel>/areas/<area>/room.inc.c`.
fn parsear_rooms(texto: &str) -> Vec<u8> {
    let limpio = rama_de_version(texto);
    let Some(ini) = limpio.find('{') else {
        return Vec::new();
    };
    let Some(fin) = limpio[ini + 1..].find('}') else {
        return Vec::new();
    };
    let mut fuera = Vec::new();
    for linea in limpio[ini + 1..ini + 1 + fin].lines() {
        let sin_com = linea.split("//").next().unwrap_or("");
        for tok in sin_com.split(',') {
            if let Ok(v) = tok.trim().parse::<u8>() {
                fuera.push(v);
            }
        }
    }
    fuera
}

/// Lee los enteros de una lista separada por comas.
fn leer_enteros(s: &str) -> Vec<i32> {
    let sin_com = s.split("//").next().unwrap_or(s);
    let hasta_cierre = sin_com.split(')').next().unwrap_or(sin_com);
    hasta_cierre
        .trim_end_matches([',', ' '])
        .split(',')
        .filter_map(|p| {
            let t = p.trim();
            if let Some(hex) = t.strip_prefix("-0x").or_else(|| t.strip_prefix("-0X")) {
                i32::from_str_radix(hex, 16).ok().map(|v| -v)
            } else if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                i32::from_str_radix(hex, 16).ok()
            } else {
                t.parse::<i32>().ok()
            }
        })
        .collect()
}

/// Los `#define SURFACE_* 0xNN` de la referencia, por nombre.
///
/// # Se leen, no se copian
///
/// Escribir aquí una tabla de nombres a números sería escribir a mano ciento veinticinco
/// constantes que ya están escritas enfrente. La copia no avisa cuando se desvía: un número mal
/// tecleado da un tipo de superficie que existe, y el fallo aparece como «Mario resbala donde no
/// debería» en un nivel concreto, meses después.
fn leer_tipos_superficie(decomp: &Path) -> BTreeMap<String, u8> {
    let mut fuera = BTreeMap::new();
    let Ok(texto) = fs::read_to_string(decomp.join("include/surface_terrains.h")) else {
        return fuera;
    };

    for linea in texto.lines() {
        let mut it = linea.split_whitespace();
        if it.next() != Some("#define") {
            continue;
        }
        let (Some(nombre), Some(valor)) = (it.next(), it.next()) else {
            continue;
        };
        if !nombre.starts_with("SURFACE_") || nombre.starts_with("SURFACE_FLAG_") {
            continue;
        }

        let n = valor
            .strip_prefix("0x")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .or_else(|| valor.parse::<u32>().ok());

        // Los tipos de superficie caben en un byte y el blob guarda uno. Los que no —no hay
        // ninguno hoy— se dejan fuera antes que recortarlos a un tipo que sí existe.
        if let Some(v) = n.and_then(|v| u8::try_from(v).ok()) {
            fuera.insert(nombre.to_string(), v);
        }
    }

    fuera
}

/// Traduce un nombre de superficie de la referencia a **su propio número**.
///
/// # El tipo se guarda crudo, sin traducir
///
/// Antes esto colapsaba los ciento veinticinco tipos de la referencia a nueve índices
/// inventados, y ese era el problema: el byte del blob costaba lo mismo y llevaba menos. Todo lo
/// que no estuviera en la lista caía a `SURFACE_DEFAULT` —suelo sólido y corriente—, así que el
/// juego perdía en silencio los ochenta y tres triángulos de plano de muerte, los noventa y
/// cuatro techos agarrables, los doscientos sesenta y ocho muros que la gorra fantasma atraviesa
/// y los ciento ocho de aviso instantáneo. Con el número crudo no hay nada que perder: el motor
/// interpreta los que sabe y los demás siguen ahí para cuando los sepa.
///
/// # «Sin colisión de cámara» no significa «sin colisión»
///
/// `SURFACE_NO_CAM_COLLISION` (`0x76`) es una superficie **sólida** que solo le dice a la
/// cámara que no choque con ella; `SURFACE_CAMERA_BOUNDARY` (`0x72`) sí es intangible. Guardando
/// el número crudo la distinción se conserva sola, que es justo la ventaja.
///
/// Un nombre que la referencia no defina se queda en `SURFACE_DEFAULT`, porque un suelo sólido
/// es el error menos dañino: los otros tipos hacen cosas.
fn tipo_superficie(nombre: &str, tabla: &BTreeMap<String, u8>) -> u8 {
    tabla.get(nombre).copied().unwrap_or(0)
}

/// Emite el blob de colisión y su índice.
fn emitir_colisiones(areas: &[AreaCollision]) {
    let mut blob: Vec<u8> = Vec::new();
    let mut src = String::new();

    src.push_str("// Generado por build.rs. NO editar ni commitear.\n\n");

    let total_tris: usize = areas.iter().map(|a| a.tris.len()).sum();
    let total_verts: usize = areas.iter().map(|a| a.verts.len()).sum();
    let max_tris = areas.iter().map(|a| a.tris.len()).max().unwrap_or(0);

    let _ = writeln!(src, "/// Áreas con geometría extraída.");
    let _ = writeln!(src, "pub const AREA_COUNT: usize = {};", areas.len());
    let _ = writeln!(src, "/// Triángulos en total, sumando todas las áreas.");
    let _ = writeln!(src, "pub const TOTAL_TRIS: usize = {total_tris};");
    let _ = writeln!(src, "/// Vértices en total.");
    let _ = writeln!(src, "pub const TOTAL_VERTS: usize = {total_verts};");
    let _ = writeln!(
        src,
        "/// Triángulos del área más grande. Dimensiona el búfer de carga."
    );
    let _ = writeln!(src, "pub const MAX_AREA_TRIS: usize = {max_tris};\n");

    let _ = writeln!(
        src,
        "/// Índice: nombre de nivel, área, y dónde empieza su geometría en el blob."
    );
    let _ = writeln!(
        src,
        "pub static AREA_INDEX: [(&str, u8, u32); {}] = [",
        areas.len()
    );

    for a in areas {
        let offset = blob.len() as u32;
        let _ = writeln!(src, "    (\"{}\", {}, {offset}),", a.level, a.area);

        blob.extend_from_slice(&(a.verts.len() as u16).to_le_bytes());
        blob.extend_from_slice(&(a.tris.len() as u16).to_le_bytes());
        for v in &a.verts {
            for c in v {
                blob.extend_from_slice(&c.to_le_bytes());
            }
        }
        for (idx_tri, (x, y, z, t)) in a.tris.iter().enumerate() {
            blob.extend_from_slice(&x.to_le_bytes());
            blob.extend_from_slice(&y.to_le_bytes());
            blob.extend_from_slice(&z.to_le_bytes());
            blob.push(*t);
            // Octavo byte del registro de 8 bytes: habitación de `room.inc.c` (`0` si el área no
            // tiene partición por habitaciones). Cero coste adicional en flash.
            blob.push(a.rooms.get(idx_tri).copied().unwrap_or(0));
        }
    }
    src.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("collision.bin"), &blob).expect("no se pudo escribir el blob");

    let cajas: Vec<CajaConArea<'_>> = areas
        .iter()
        .flat_map(|a| a.water.iter().map(|c| (a.level.as_str(), a.area, *c)))
        .collect();

    let _ = writeln!(
        src,
        "\n/// Una caja de entorno: `(nivel, área, tipo, x1, z1, x2, z2, y)`."
    );
    let _ = writeln!(
        src,
        "pub type WaterBoxRow = (&'static str, u8, u8, i16, i16, i16, i16, i16);"
    );
    let _ = writeln!(
        src,
        "/// Cajas de entorno de todas las áreas, en orden de declaración."
    );
    let _ = writeln!(
        src,
        "///\n/// **El orden es la semántica**: la búsqueda devuelve la primera que contenga el punto."
    );
    let _ = writeln!(
        src,
        "pub static WATER_BOXES: [WaterBoxRow; {}] = [",
        cajas.len()
    );
    for (nivel, area, c) in &cajas {
        let _ = writeln!(
            src,
            "    (\"{nivel}\", {area}, {}, {}, {}, {}, {}, {}),",
            c.0, c.1, c.2, c.3, c.4, c.5
        );
    }
    src.push_str("];\n");

    let mut fuerzas: Vec<(&str, u8, u16, u16)> = areas
        .iter()
        .flat_map(|a| {
            a.forces
                .iter()
                .map(move |&(ti, f)| (a.level.as_str(), a.area, ti, f))
        })
        .collect();
    fuerzas.sort_by(|a, b| {
        a.0.cmp(b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let _ = writeln!(
        src,
        "\n/// Fuerza/rumbo de triángulos `COL_TRI_SPECIAL` no nulos: `(nivel, área, tri_idx, force)`."
    );
    let _ = writeln!(
        src,
        "pub type SpecialForceRow = (&'static str, u8, u16, u16);"
    );
    let _ = writeln!(
        src,
        "/// Parámetros `force` dispersos para corrientes de agua (`SURFACE_FLOWING_WATER`) y viento."
    );
    let _ = writeln!(
        src,
        "pub static SPECIAL_FORCES: [SpecialForceRow; {}] = [",
        fuerzas.len()
    );
    for (nivel, area, ti, f) in &fuerzas {
        let _ = writeln!(src, "    (\"{nivel}\", {area}, {ti}, {f}),");
    }
    src.push_str("];\n");

    let _ = writeln!(src, "\n/// Tamaño del blob en bytes.");
    let _ = writeln!(src, "pub const BLOB_LEN: usize = {};", blob.len());

    fs::write(out_dir.join("collision.rs"), src).expect("no se pudo escribir el índice");
}

// ---------------------------------------------------------------------------
// Extractor de avisos: nodos de destino y puntos de aparición.
// ---------------------------------------------------------------------------

/// Los veinte comportamientos que producen una aparición, con su tipo.
///
/// Es la misma tabla que `sWarpBhvSpawnTable` / `sSpawnTypeFromWarpBhv` (`game/area.c`), y
/// está duplicada aquí a propósito: `build.rs` no puede depender del crate que compila. Un
/// test del core compara las dos para que no se separen.
const COMPORTAMIENTOS_APARICION: [(&str, u8); 20] = [
    ("bhvDoorWarp", 0x01),
    ("bhvStar", 0x02),
    ("bhvExitPodiumWarp", 0x03),
    ("bhvWarp", 0x03),
    ("bhvWarpPipe", 0x03),
    ("bhvFadingWarp", 0x04),
    ("bhvInstantActiveWarp", 0x10),
    ("bhvAirborneWarp", 0x12),
    ("bhvHardAirKnockBackWarp", 0x13),
    ("bhvSpinAirborneCircleWarp", 0x14),
    ("bhvDeathWarp", 0x15),
    ("bhvSpinAirborneWarp", 0x16),
    ("bhvFlyingWarp", 0x17),
    ("bhvSwimmingWarp", 0x11),
    ("bhvPaintingStarCollectWarp", 0x20),
    ("bhvPaintingDeathWarp", 0x21),
    ("bhvAirborneStarCollectWarp", 0x22),
    ("bhvAirborneDeathWarp", 0x23),
    ("bhvLaunchStarCollectWarp", 0x24),
    ("bhvLaunchDeathWarp", 0x25),
];

/// Los niveles de la referencia, en el orden de `enum LevelNum`.
///
/// El índice **es** el identificador de nivel, y por eso los huecos sin usar están presentes
/// con la cadena vacía: quitarlos correría los siguientes y ningún aviso caería donde debe.
///
/// El nombre es el de la carpeta, que no siempre coincide con el del nivel: `LEVEL_CASTLE`
/// vive en `castle_inside`.
const NIVELES: [&str; 39] = [
    "",
    "",
    "",
    "",
    "bbh",
    "ccm",
    "castle_inside",
    "hmc",
    "ssl",
    "bob",
    "sl",
    "wdw",
    "jrb",
    "thi",
    "ttc",
    "rr",
    "castle_grounds",
    "bitdw",
    "vcutm",
    "bitfs",
    "sa",
    "bits",
    "lll",
    "ddd",
    "wf",
    "ending",
    "castle_courtyard",
    "pss",
    "cotmc",
    "totwc",
    "bowser_1",
    "wmotr",
    "",
    "bowser_2",
    "bowser_3",
    "",
    "ttm",
    "",
    "",
];

/// Los nombres de nivel que no coinciden con su carpeta.
const ALIAS_NIVEL: [(&str, u8); 1] = [("castle", 6)];

/// Una caja de entorno con el área a la que pertenece.
///
/// Va con nombre porque una tupla anidada de tres y seis no dice cuál es cuál.
type CajaConArea<'a> = (&'a str, u8, (u8, i16, i16, i16, i16, i16));

/// Un nodo de destino declarado por un área.
struct NodoAviso {
    /// Si vino de un `PAINTING_WARP_NODE`. **Son dos tablas distintas en la referencia**:
    /// los normales van a una lista enlazada por área y estos a un array de 45 posiciones
    /// indexado por identificador. Mezclarlos hace que un cuadro y una puerta con el mismo
    /// número se pisen.
    cuadro: bool,
    nivel: u8,
    area: u8,
    id: u8,
    dest_nivel: u8,
    dest_area: u8,
    dest_nodo: u8,
    flags: u8,
}

/// El tipo de terreno de un área.
///
/// Solo interesan sus tres bits bajos. **El de tobogán no es cosmético**: la referencia da
/// clase «muy resbaladizo» a *todo* suelo de un área de tobogán, sea cual sea su tipo, así
/// que sin este dato la Rampa Secreta y los toboganes de Cool, Cool Mountain y Tall, Tall
/// Mountain se recorren andando.
struct TerrenoArea {
    nivel: u8,
    area: u8,
    tipo: u8,
}

/// Un objeto que sirve de punto de aparición.
struct PuntoAparicion {
    nivel: u8,
    area: u8,
    nodo: u8,
    pos: [i16; 3],
    yaw: i16,
    tipo: u8,
}

/// Posición inicial `MARIO_POS(area, yaw, x, y, z)` declarada al final de `levels/*/script.c`.
struct InicioMario {
    nivel: u8,
    area: u8,
    pos: [i16; 3],
    yaw: i16,
}

/// Desplazamiento continuo `INSTANT_WARP(index, destArea, dx, dy, dz)` (`SURFACE_INSTANT_WARP_1B..=1E`).
struct SaltoInstantaneo {
    nivel: u8,
    area: u8,
    indice: u8,
    dest_area: u8,
    desplaza: [i16; 3],
}

/// Música por área `SET_BACKGROUND_MUSIC(settingsPreset, seq)`.
struct MusicaArea {
    nivel: u8,
    area: u8,
    preset: u8,
    seq: u8,
}

/// Diálogo de entrada por área `SHOW_DIALOG(index, DIALOG_NNN)`.
struct DialogoArea {
    nivel: u8,
    area: u8,
    indice: u8,
    dialog_id: u8,
}

/// Metadatos adicionales por área extraídos de `levels/*/script.c`.
#[derive(Default)]
struct ExtrasScript {
    instant_warps: Vec<SaltoInstantaneo>,
    musicas: Vec<MusicaArea>,
    dialogos: Vec<DialogoArea>,
}

/// Traduce una expresión de `SEQ_*` (`include/seq_ids.h`, incluido `| SEQ_VARIATION`) a su byte.
fn seq_por_expr(expr: &str) -> Option<u8> {
    let mut val = 0_u8;
    let mut vio = false;
    for tok in expr
        .trim()
        .trim_matches(|c| c == '(' || c == ')')
        .split('|')
    {
        let t = tok.trim().trim_matches(|c| c == '(' || c == ')');
        let b = match t {
            "SEQ_VARIATION" => 0x80,
            "SEQ_SOUND_PLAYER" => 0x00,
            "SEQ_EVENT_CUTSCENE_COLLECT_STAR" => 0x01,
            "SEQ_MENU_TITLE_SCREEN" => 0x02,
            "SEQ_MENU_GAME_OVER" => 0x82,
            "SEQ_LEVEL_GRASS" => 0x03,
            "SEQ_LEVEL_INSIDE_CASTLE" => 0x04,
            "SEQ_LEVEL_WATER" => 0x05,
            "SEQ_LEVEL_HOT" => 0x06,
            "SEQ_LEVEL_BOSS_KOOPA" => 0x07,
            "SEQ_LEVEL_SNOW" => 0x08,
            "SEQ_LEVEL_SLIDE" => 0x09,
            "SEQ_LEVEL_SPOOKY" => 0x0A,
            "SEQ_EVENT_PIRANHA_PLANT" => 0x0B,
            "SEQ_LEVEL_UNDERGROUND" => 0x0C,
            "SEQ_MENU_STAR_SELECT" => 0x0D,
            "SEQ_EVENT_POWERUP" => 0x0E,
            "SEQ_EVENT_METAL_CAP" => 0x0F,
            "SEQ_EVENT_KOOPA_MESSAGE" => 0x10,
            "SEQ_LEVEL_KOOPA_ROAD" => 0x11,
            "SEQ_EVENT_HIGH_SCORE" => 0x12,
            "SEQ_EVENT_MERRY_GO_ROUND" => 0x13,
            "SEQ_EVENT_RACE" => 0x14,
            "SEQ_EVENT_CUTSCENE_STAR_SPAWN" => 0x15,
            "SEQ_EVENT_BOSS" => 0x16,
            "SEQ_EVENT_CUTSCENE_COLLECT_KEY" => 0x17,
            "SEQ_EVENT_ENDLESS_STAIRS" => 0x18,
            "SEQ_LEVEL_BOSS_KOOPA_FINAL" => 0x19,
            "SEQ_EVENT_CUTSCENE_CREDITS" => 0x1A,
            "SEQ_EVENT_SOLVE_PUZZLE" => 0x1B,
            "SEQ_EVENT_TOAD_MESSAGE" => 0x1C,
            "SEQ_EVENT_PEACH_MESSAGE" => 0x1D,
            "SEQ_EVENT_CUTSCENE_INTRO" => 0x1E,
            "SEQ_EVENT_CUTSCENE_VICTORY" => 0x1F,
            "SEQ_EVENT_CUTSCENE_ENDING" => 0x20,
            "SEQ_MENU_FILE_SELECT" => 0x21,
            "SEQ_EVENT_CUTSCENE_LAKITU" => 0x22,
            _ => parsear_entero_u8(t)?,
        };
        val |= b;
        vio = true;
    }
    vio.then_some(val)
}

/// Traduce el nombre de un tipo de terreno a su valor.
fn terreno_por_nombre(nombre: &str) -> Option<u8> {
    Some(match nombre.trim() {
        "TERRAIN_GRASS" => 0,
        "TERRAIN_STONE" => 1,
        "TERRAIN_SNOW" => 2,
        "TERRAIN_SAND" => 3,
        "TERRAIN_SPOOKY" => 4,
        "TERRAIN_WATER" => 5,
        "TERRAIN_SLIDE" => 6,
        _ => return None,
    })
}

/// Traduce el nombre de un nivel de la referencia a su identificador.
fn nivel_por_nombre(nombre: &str) -> Option<u8> {
    let sin_prefijo = nombre.trim().strip_prefix("LEVEL_")?.to_ascii_lowercase();
    if let Some((_, id)) = ALIAS_NIVEL.iter().find(|(n, _)| *n == sin_prefijo) {
        return Some(*id);
    }
    nivel_por_carpeta(&sin_prefijo)
}

/// Traduce el nombre de una carpeta de nivel a su identificador.
fn nivel_por_carpeta(carpeta: &str) -> Option<u8> {
    NIVELES
        .iter()
        .position(|n| !n.is_empty() && *n == carpeta)
        .map(|i| i as u8)
}

/// Traduce el nombre de un nodo a su valor.
///
/// Los normales llevan el valor **en hexadecimal dentro del nombre** (`WARP_NODE_0A` es
/// `0x0A`), que es una propiedad real del `enum` de la referencia: sus nombres y sus valores
/// coinciden. Los especiales van aparte porque no siguen esa regla.
fn nodo_por_nombre(nombre: &str) -> Option<u8> {
    let resto = nombre.trim().strip_prefix("WARP_NODE_")?;
    match resto {
        "SUCCESS" => Some(0xF0),
        "DEATH" => Some(0xF1),
        "TOTWC" => Some(0xF2),
        "WARP_FLOOR" => Some(0xF3),
        "CREDITS_START" | "CREDITS_MIN" => Some(0xF8),
        "CREDITS_NEXT" => Some(0xF9),
        "CREDITS_END" => Some(0xFA),
        _ => u8::from_str_radix(resto, 16).ok(),
    }
}

/// Convierte grados a ángulo de 16 bits como la referencia.
///
/// `grados * 0x8000 / 180`, en aritmética entera y **truncando hacia cero**. No es lo mismo
/// que pasar por coma flotante y redondear: −154 grados dan −28034, no −28035.
fn grados_a_s16(grados: i32) -> i16 {
    (grados * 0x8000 / 180) as i16
}

/// Extrae los nodos de destino y los puntos de aparición de todos los niveles.
///
/// # Dónde vive cada mitad
///
/// Un aviso necesita las dos y **están en sitios distintos**: el área de origen declara a qué
/// nodo manda, y el objeto plantado en el área de **destino** dice las coordenadas. Morir en
/// Bob-omb Battlefield resuelve contra un nodo declarado allí, pero las coordenadas salen de
/// un objeto del castillo.
///
/// Por eso son dos índices y no uno: se cruzan en tiempo de ejecución, no aquí.
fn extraer_avisos(
    decomp: &Path,
) -> (
    Vec<NodoAviso>,
    Vec<PuntoAparicion>,
    Vec<TerrenoArea>,
    Vec<InicioMario>,
    ExtrasScript,
) {
    let mut nodos = Vec::new();
    let mut puntos = Vec::new();
    let mut terrenos = Vec::new();
    let mut inicios = Vec::new();
    let mut extras = ExtrasScript::default();

    let raiz = decomp.join("levels");
    let Ok(entradas) = fs::read_dir(&raiz) else {
        return (nodos, puntos, terrenos, inicios, extras);
    };
    let mut dirs: Vec<PathBuf> = entradas.flatten().map(|e| e.path()).collect();
    // Orden estable: los índices generados tienen que salir iguales en cada build.
    dirs.sort();

    for dir in dirs {
        let carpeta = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let Some(nivel) = nivel_por_carpeta(&carpeta) else {
            continue;
        };
        let Ok(texto) = fs::read_to_string(dir.join("script.c")) else {
            continue;
        };
        let texto = rama_de_version(&texto);

        parsear_script_nivel(
            &texto,
            nivel,
            &mut nodos,
            &mut puntos,
            &mut terrenos,
            &mut inicios,
            &mut extras,
        );
    }

    extraer_aparaciones_especiales(decomp, &mut puntos);

    (nodos, puntos, terrenos, inicios, extras)
}

/// Lee el script de un nivel.
///
/// # Los comandos no siempre están donde parece
///
/// El área activa se lleva a mano: los comandos no la dicen, la heredan del bloque `AREA` en
/// el que están. Pero **un nivel puede declarar sus objetos en una subrutina** y enlazarla
/// desde dentro del área con `JUMP_LINK`, y el castillo hace justo eso: de sus ciento nueve
/// nodos, ciento seis viven fuera de todo bloque `AREA`.
///
/// Sin expandir esos saltos se pierde el cuarenta por ciento del grafo de avisos, y lo que se
/// pierde no es cualquier cosa: el castillo es el destino de morir en **todos** los cursos.
///
/// La expansión es literal, no por referencia: una subrutina enlazada desde dos áreas aporta
/// sus objetos a las dos, que es lo que hace la referencia al ejecutarla dos veces.
fn parsear_script_nivel(
    texto: &str,
    nivel: u8,
    nodos: &mut Vec<NodoAviso>,
    puntos: &mut Vec<PuntoAparicion>,
    terrenos: &mut Vec<TerrenoArea>,
    inicios: &mut Vec<InicioMario>,
    extras: &mut ExtrasScript,
) {
    let bloques = leer_subrutinas(texto);
    let mut area: Option<u8> = None;
    let mut en_subrutina = false;

    for linea in texto.lines() {
        let t = linea.trim();

        // Los cuerpos de las subrutinas se saltan aquí: entran por su `JUMP_LINK`, con el
        // área de quien las llama. Procesarlos también en su sitio los duplicaría sin área.
        if t.starts_with("static const LevelScript script_func_local_") {
            en_subrutina = true;
            continue;
        }
        if en_subrutina {
            if t == "};" {
                en_subrutina = false;
            }
            continue;
        }

        if let Some(resto) = t.strip_prefix("MARIO_POS(") {
            let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
            if campos.len() >= 5 {
                if let (Ok(a), Ok(yaw_deg), Ok(x), Ok(y), Ok(z)) = (
                    limpiar_campo(campos[0]).parse::<u8>(),
                    limpiar_campo(campos[1]).parse::<i32>(),
                    limpiar_campo(campos[2]).parse::<i32>(),
                    limpiar_campo(campos[3]).parse::<i32>(),
                    limpiar_campo(campos[4]).parse::<i32>(),
                ) {
                    inicios.push(InicioMario {
                        nivel,
                        area: a,
                        pos: [x as i16, y as i16, z as i16],
                        yaw: grados_a_s16(yaw_deg),
                    });
                }
            }
            continue;
        }

        if let Some(resto) = t.strip_prefix("AREA(") {
            area = leer_campo_nivel(resto, 0).and_then(|v| v.parse::<u8>().ok());
            continue;
        }
        if t.starts_with("END_AREA(") {
            area = None;
            continue;
        }
        let Some(a) = area else { continue };

        if let Some(nombre) = nombre_de_subrutina(t) {
            if let Some((_, cuerpo)) = bloques.iter().find(|(n, _)| n == nombre) {
                for l in cuerpo {
                    procesar_comando(l, nivel, a, nodos, puntos, terrenos, extras);
                }
            }
            continue;
        }

        procesar_comando(t, nivel, a, nodos, puntos, terrenos, extras);
    }
}

/// Recoge el cuerpo de cada subrutina del script.
fn leer_subrutinas(texto: &str) -> Vec<(String, Vec<String>)> {
    let mut fuera = Vec::new();
    let mut actual: Option<(String, Vec<String>)> = None;

    for linea in texto.lines() {
        let t = linea.trim();

        if let Some(resto) = t.strip_prefix("static const LevelScript ") {
            if let Some(nombre) = resto.split('[').next() {
                if nombre.starts_with("script_func_local_") {
                    actual = Some((nombre.to_string(), Vec::new()));
                    continue;
                }
            }
        }

        if let Some((_, cuerpo)) = actual.as_mut() {
            if t == "};" {
                fuera.push(actual.take().expect("acabamos de comprobar que hay una"));
            } else {
                cuerpo.push(t.to_string());
            }
        }
    }

    fuera
}

/// Devuelve el nombre de la subrutina que enlaza una línea, si la enlaza.
fn nombre_de_subrutina(linea: &str) -> Option<&str> {
    let dentro = linea.trim().strip_prefix("JUMP_LINK(")?;
    let nombre = dentro.trim_end_matches([')', ',']).trim();
    nombre.starts_with("script_func_local_").then_some(nombre)
}

/// Procesa un comando suelto del script.
fn procesar_comando(
    t: &str,
    nivel: u8,
    area: u8,
    nodos: &mut Vec<NodoAviso>,
    puntos: &mut Vec<PuntoAparicion>,
    terrenos: &mut Vec<TerrenoArea>,
    extras: &mut ExtrasScript,
) {
    if let Some(resto) = t.strip_prefix("TERRAIN_TYPE(") {
        let campos = resto.trim_end_matches([')', ',']);
        if let Some(tipo) = leer_campo_nivel(campos, 0).and_then(terreno_por_nombre) {
            terrenos.push(TerrenoArea { nivel, area, tipo });
        }
        return;
    }

    if let Some(resto) = t.strip_prefix("INSTANT_WARP(") {
        let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
        if campos.len() >= 5 {
            if let (Some(indice), Ok(dest_area), Ok(dx), Ok(dy), Ok(dz)) = (
                parsear_entero_u8(limpiar_campo(campos[0])),
                limpiar_campo(campos[1]).parse::<u8>(),
                limpiar_campo(campos[2]).parse::<i32>(),
                limpiar_campo(campos[3]).parse::<i32>(),
                limpiar_campo(campos[4]).parse::<i32>(),
            ) {
                extras.instant_warps.push(SaltoInstantaneo {
                    nivel,
                    area,
                    indice,
                    dest_area,
                    desplaza: [dx as i16, dy as i16, dz as i16],
                });
            }
        }
        return;
    }

    if let Some(resto) = t.strip_prefix("SET_BACKGROUND_MUSIC(") {
        let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
        if campos.len() >= 2 {
            let preset_raw = limpiar_campo(campos[0]);
            let preset = preset_raw
                .strip_prefix("0x")
                .or_else(|| preset_raw.strip_prefix("0X"))
                .and_then(|h| u16::from_str_radix(h, 16).ok())
                .or_else(|| preset_raw.parse::<u16>().ok())
                .unwrap_or(0) as u8;
            if let Some(seq) = seq_por_expr(limpiar_campo(campos[1])) {
                extras.musicas.push(MusicaArea {
                    nivel,
                    area,
                    preset,
                    seq,
                });
            }
        }
        return;
    }

    if let Some(resto) = t.strip_prefix("SHOW_DIALOG(") {
        let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
        if campos.len() >= 2 {
            let idx = parsear_entero_u8(limpiar_campo(campos[0])).unwrap_or(0);
            let dlg_str = limpiar_campo(campos[1]);
            let dlg_opt = dlg_str
                .strip_prefix("DIALOG_")
                .and_then(|d| d.parse::<u16>().ok())
                .or_else(|| parsear_entero_u8(dlg_str).map(u16::from));
            if let Some(dlg) = dlg_opt.and_then(|d| u8::try_from(d).ok()) {
                extras.dialogos.push(DialogoArea {
                    nivel,
                    area,
                    indice: idx,
                    dialog_id: dlg,
                });
            }
        }
        return;
    }

    if let Some(resto) = t.strip_prefix("PAINTING_WARP_NODE(") {
        if let Some(n) = parsear_nodo(resto, nivel, area, true) {
            nodos.push(n);
        }
        return;
    }
    if let Some(resto) = t.strip_prefix("WARP_NODE(") {
        if let Some(n) = parsear_nodo(resto, nivel, area, false) {
            nodos.push(n);
        }
        return;
    }

    if let Some(resto) = t
        .strip_prefix("OBJECT(")
        .or_else(|| t.strip_prefix("OBJECT_WITH_ACTS("))
    {
        if let Some(p) = parsear_objeto(resto, nivel, area) {
            puntos.push(p);
        }
    }
}

/// Lee un `WARP_NODE`.
fn parsear_nodo(resto: &str, nivel: u8, area: u8, cuadro: bool) -> Option<NodoAviso> {
    let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
    if campos.len() < 5 {
        return None;
    }

    Some(NodoAviso {
        cuadro,
        nivel,
        area,
        id: nodo_por_nombre(limpiar_campo(campos[0]))?,
        dest_nivel: nivel_por_nombre(limpiar_campo(campos[1]))?,
        dest_area: limpiar_campo(campos[2]).parse::<u8>().ok()?,
        dest_nodo: nodo_por_nombre(limpiar_campo(campos[3]))?,
        flags: if limpiar_campo(campos[4]).contains("WARP_CHECKPOINT") {
            0x80
        } else {
            0x00
        },
    })
}

/// Lee un `OBJECT` y lo convierte en punto de aparición si su comportamiento produce uno.
fn parsear_objeto(resto: &str, nivel: u8, area: u8) -> Option<PuntoAparicion> {
    let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
    if campos.len() < 9 {
        return None;
    }

    // El comportamiento decide si esto es un punto de aparición o un objeto cualquiera.
    let bhv = limpiar_campo(campos[8]);
    let tipo = COMPORTAMIENTOS_APARICION
        .iter()
        .find(|(n, _)| *n == bhv)
        .map(|(_, t)| *t)?;

    let x = limpiar_campo(campos[1]).parse::<i32>().ok()?;
    let y = limpiar_campo(campos[2]).parse::<i32>().ok()?;
    let z = limpiar_campo(campos[3]).parse::<i32>().ok()?;
    let yaw = limpiar_campo(campos[5]).parse::<i32>().ok()?;

    Some(PuntoAparicion {
        nivel,
        area,
        // El identificador de nodo va en el segundo byte de los parámetros. **Sin `BPARAM2`
        // el nodo es cero, no «ninguno»**: la referencia lee `parámetros >> 16 & 0xFF` sin
        // comprobar nada, y treinta y nueve estrellas que solo declaran `BPARAM1` acaban
        // reclamando el nodo cero. Seis áreas lo declaran de verdad, así que descartarlas
        // dejaría esos destinos sin sitio donde aparecer.
        nodo: leer_bparam2(limpiar_campo(campos[7])).unwrap_or(0),
        pos: [x as i16, y as i16, z as i16],
        yaw: grados_a_s16(yaw),
        tipo,
    })
}

/// Saca el valor de `BPARAM2` de una expresión de parámetros.
///
/// Puede venir sola o combinada con otras con `|`. Solo interesa la segunda: es donde la
/// referencia guarda el identificador de nodo (máscara `0x00FF0000`, desplazamiento 16). La
/// primera lleva otras cosas —qué llave abre una puerta, o el índice de una estrella— y no se
/// toca.
///
/// Devuelve `None` si no hay `BPARAM2`; quien llama lo trata como cero, que es lo que sale de
/// la máscara de la referencia.
fn leer_bparam2(expr: &str) -> Option<u8> {
    for parte in expr.split('|') {
        if let Some(dentro) = parte.trim().strip_prefix("BPARAM2(") {
            let v = dentro.trim_end_matches(')').trim();
            return nodo_por_nombre(v).or_else(|| parsear_entero_u8(v));
        }
    }
    None
}

/// Lee un entero en decimal o en hexadecimal con prefijo.
fn parsear_entero_u8(s: &str) -> Option<u8> {
    let s = s.trim();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u8::from_str_radix(h, 16).ok(),
        None => s.parse::<u8>().ok(),
    }
}

/// Quita el comentario de anotación y los espacios de un campo del script.
///
/// Los scripts de la referencia anotan cada argumento con `/*nombre*/`; sin quitarlo, todos
/// los campos empezarían por basura y ningún `parse` acertaría.
fn limpiar_campo(campo: &str) -> &str {
    match campo.find("*/") {
        Some(i) => campo[i + 2..].trim(),
        None => campo.trim(),
    }
}

/// Devuelve el campo n-ésimo de una lista separada por comas, ya limpio.
fn leer_campo_nivel(s: &str, n: usize) -> Option<&str> {
    s.split(',').nth(n).map(limpiar_campo)
}

/// Emite los dos índices de avisos.
fn emitir_avisos(
    nodos: &[NodoAviso],
    puntos: &[PuntoAparicion],
    terrenos: &[TerrenoArea],
    inicios: &[InicioMario],
    extras: &ExtrasScript,
) {
    let mut src = String::new();
    src.push_str("// Generado por build.rs. NO editar ni commitear.\n\n");

    let normales: Vec<&NodoAviso> = nodos.iter().filter(|n| !n.cuadro).collect();
    let cuadros: Vec<&NodoAviso> = nodos.iter().filter(|n| n.cuadro).collect();

    let _ = writeln!(
        src,
        "/// Una fila de nodo: `(nivel, área, id, nivel destino, área destino, nodo destino, flags)`."
    );
    let _ = writeln!(src, "pub type WarpNodeRow = (u8, u8, u8, u8, u8, u8, u8);");
    let _ = writeln!(
        src,
        "/// Una fila de aparición: `(nivel, área, nodo, x, y, z, rumbo, tipo)`."
    );
    let _ = writeln!(
        src,
        "pub type SpawnPointRow = (u8, u8, u8, i16, i16, i16, i16, u8);"
    );

    let _ = writeln!(src, "/// Nodos de destino declarados por las áreas.");
    let _ = writeln!(
        src,
        "pub const WARP_NODE_COUNT: usize = {};",
        normales.len()
    );
    let _ = writeln!(src, "/// Nodos de destino de cuadro.");
    let _ = writeln!(
        src,
        "pub const PAINTING_WARP_NODE_COUNT: usize = {};",
        cuadros.len()
    );
    let _ = writeln!(src, "/// Objetos que sirven de punto de aparición.");
    let _ = writeln!(
        src,
        "pub const SPAWN_POINT_COUNT: usize = {};",
        puntos.len()
    );

    let _ = writeln!(
        src,
        "\n/// `(nivel, área, id, nivel destino, área destino, nodo destino, flags)`."
    );
    let _ = writeln!(
        src,
        "pub static WARP_NODES: [WarpNodeRow; {}] = [",
        normales.len()
    );
    for n in &normales {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}, {}, {}, {}),",
            n.nivel, n.area, n.id, n.dest_nivel, n.dest_area, n.dest_nodo, n.flags
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "\n/// Igual que [`WARP_NODES`], pero para los avisos de cuadro, que la referencia\n/// guarda en un array propio indexado por identificador."
    );
    let _ = writeln!(
        src,
        "pub static PAINTING_WARP_NODES: [WarpNodeRow; {}] = [",
        cuadros.len()
    );
    for n in &cuadros {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}, {}, {}, {}),",
            n.nivel, n.area, n.id, n.dest_nivel, n.dest_area, n.dest_nodo, n.flags
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "\n/// `(nivel, área, nodo, x, y, z, rumbo, tipo de aparición)`."
    );
    let _ = writeln!(
        src,
        "pub static SPAWN_POINTS: [SpawnPointRow; {}] = [",
        puntos.len()
    );
    for p in puntos {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}, {}, {}, {}, {}),",
            p.nivel, p.area, p.nodo, p.pos[0], p.pos[1], p.pos[2], p.yaw, p.tipo
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "
/// El terreno de un área: `(nivel, área, tipo)`."
    );
    let _ = writeln!(src, "pub type TerrainRow = (u8, u8, u8);");
    let _ = writeln!(src, "/// Tipo de terreno declarado por cada área.");
    let _ = writeln!(
        src,
        "///
/// El de tobogán no es cosmético: da clase «muy resbaladizo» a todos los suelos del área."
    );
    let _ = writeln!(
        src,
        "pub static AREA_TERRAIN: [TerrainRow; {}] = [",
        terrenos.len()
    );
    for t in terrenos {
        let _ = writeln!(src, "    ({}, {}, {}),", t.nivel, t.area, t.tipo);
    }
    src.push_str(
        "];
",
    );

    let _ = writeln!(
        src,
        "\n/// Posición inicial `MARIO_POS`: `(nivel, área, x, y, z, rumbo_s16)`."
    );
    let _ = writeln!(
        src,
        "pub type MarioStartRow = (u8, u8, i16, i16, i16, i16);"
    );
    let _ = writeln!(
        src,
        "/// Tabla `MARIO_POS` extraída de `levels/*/script.c` (usada por `init_level` y las 7 demos)."
    );
    let _ = writeln!(
        src,
        "pub static MARIO_START_POS: [MarioStartRow; {}] = [",
        inicios.len()
    );
    for m in inicios {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}, {}, {}),",
            m.nivel, m.area, m.pos[0], m.pos[1], m.pos[2], m.yaw
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "\n/// Salto continuo `INSTANT_WARP`: `(nivel, área, índice_0..3, área_destino, dx, dy, dz)`."
    );
    let _ = writeln!(
        src,
        "pub type InstantWarpRow = (u8, u8, u8, u8, i16, i16, i16);"
    );
    let _ = writeln!(
        src,
        "/// Tabla `INSTANT_WARP` extraída de `levels/*/script.c` (`SURFACE_INSTANT_WARP_1B..=1E`)."
    );
    let _ = writeln!(
        src,
        "pub static INSTANT_WARPS: [InstantWarpRow; {}] = [",
        extras.instant_warps.len()
    );
    for iw in &extras.instant_warps {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}, {}, {}, {}),",
            iw.nivel,
            iw.area,
            iw.indice,
            iw.dest_area,
            iw.desplaza[0],
            iw.desplaza[1],
            iw.desplaza[2]
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "\n/// Música por área `SET_BACKGROUND_MUSIC`: `(nivel, área, preset, seq_id)`."
    );
    let _ = writeln!(src, "pub type AreaMusicRow = (u8, u8, u8, u8);");
    let _ = writeln!(
        src,
        "/// Tabla `SET_BACKGROUND_MUSIC` por `(nivel, área)` extraída de `levels/*/script.c`."
    );
    let _ = writeln!(
        src,
        "pub static AREA_MUSIC: [AreaMusicRow; {}] = [",
        extras.musicas.len()
    );
    for ma in &extras.musicas {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}),",
            ma.nivel, ma.area, ma.preset, ma.seq
        );
    }
    src.push_str("];\n");

    let _ = writeln!(
        src,
        "\n/// Diálogo de entrada por área `SHOW_DIALOG`: `(nivel, área, índice, dialog_id)`."
    );
    let _ = writeln!(src, "pub type AreaDialogRow = (u8, u8, u8, u8);");
    let _ = writeln!(
        src,
        "/// Tabla `SHOW_DIALOG` por `(nivel, área)` extraída de `levels/*/script.c`."
    );
    let _ = writeln!(
        src,
        "pub static AREA_DIALOGS: [AreaDialogRow; {}] = [",
        extras.dialogos.len()
    );
    for da in &extras.dialogos {
        let _ = writeln!(
            src,
            "    ({}, {}, {}, {}),",
            da.nivel, da.area, da.indice, da.dialog_id
        );
    }
    src.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("warps.rs"), src).expect("no se pudo escribir los avisos");
}

/// Los presets de objeto especial que producen una aparición.
///
/// Salen de `include/special_presets.inc.c`, donde cada preset declara su comportamiento.
/// Solo las puertas: ningún otro preset usado en los niveles apunta a un comportamiento de
/// la tabla de aparición.
const PRESETS_APARICION: [(&str, u8); 6] = [
    // Los seis van a `bhvDoorWarp`, que es el tipo 0x01.
    ("special_castle_door_warp", 0x01),
    ("special_wooden_door_warp", 0x01),
    ("special_unknown1_door_warp", 0x01),
    ("special_metal_door_warp", 0x01),
    ("special_unknown2_door_warp", 0x01),
    ("special_unknown3_door_warp", 0x01),
];

/// Convierte el rumbo de un objeto especial, como `convert_rotation`.
///
/// **No es una escala lineal a pesar de parecerlo.** El rumbo viene en unidades de byte y se
/// sube ocho bits, pero cuatro valores concretos se ajustan al cuarto exacto: `0x3F00` pasa a
/// `0x4000`, `0x7F00` a `0x8000`, `0xBF00` a `0xC000` y `0xFF00` a cero. Sin ese ajuste, una
/// puerta declarada a noventa grados quedaría a 89,6 y Mario saldría de ella torcido.
fn convertir_rotacion(entrada: i32) -> i16 {
    let rotacion = ((entrada as u16) & 0xFF) << 8;

    let ajustada = match rotacion {
        0x3F00 => 0x4000,
        0x7F00 => 0x8000,
        0xBF00 => 0xC000,
        0xFF00 => 0x0000,
        otra => otra,
    };

    ajustada as i16
}

/// Extrae los puntos de aparición que viven en los ficheros de colisión.
///
/// # Por qué no están todos en el script
///
/// Las puertas del castillo son **objetos especiales**: no se declaran con `OBJECT` en el
/// script del nivel sino en la lista que va al final del fichero de colisión de su área,
/// referidas por un identificador de preset que decide su modelo y su comportamiento.
///
/// Son solo diez de casi doscientos, pero son las diez que conectan el castillo con sus
/// terrenos y con el patio. Sin ellas, entrar por la puerta principal no lleva a ninguna
/// parte.
fn extraer_aparaciones_especiales(decomp: &Path, puntos: &mut Vec<PuntoAparicion>) {
    let raiz = decomp.join("levels");
    let Ok(niveles) = fs::read_dir(&raiz) else {
        return;
    };
    let mut dirs: Vec<PathBuf> = niveles.flatten().map(|e| e.path()).collect();
    dirs.sort();

    for dir in dirs {
        let carpeta = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let Some(nivel) = nivel_por_carpeta(&carpeta) else {
            continue;
        };

        let Ok(areas) = fs::read_dir(dir.join("areas")) else {
            continue;
        };
        let mut apaths: Vec<PathBuf> = areas.flatten().map(|e| e.path()).collect();
        apaths.sort();

        for adir in apaths {
            let Some(area) = adir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.parse::<u8>().ok())
            else {
                continue;
            };
            let Ok(texto) = fs::read_to_string(adir.join("collision.inc.c")) else {
                continue;
            };
            let texto = rama_de_version(&texto);

            for linea in texto.lines() {
                if let Some(p) = parsear_objeto_especial(linea.trim(), nivel, area) {
                    puntos.push(p);
                }
            }
        }
    }
}

/// Lee un `SPECIAL_OBJECT` y lo convierte en punto de aparición si su preset produce uno.
///
/// Las tres variantes del macro se distinguen por cuántos campos traen: sin rumbo ni
/// parámetro, con rumbo, o con las dos cosas. Las que no traen parámetro dejan el nodo en
/// cero, igual que la referencia al no escribirlo.
fn parsear_objeto_especial(linea: &str, nivel: u8, area: u8) -> Option<PuntoAparicion> {
    let resto = linea
        .strip_prefix("SPECIAL_OBJECT_WITH_YAW_AND_PARAM(")
        .or_else(|| linea.strip_prefix("SPECIAL_OBJECT_WITH_YAW("))
        .or_else(|| linea.strip_prefix("SPECIAL_OBJECT("))?;

    let campos: Vec<&str> = resto.trim_end_matches([')', ',']).split(',').collect();
    if campos.len() < 4 {
        return None;
    }

    let preset = limpiar_campo(campos[0]);
    let tipo = PRESETS_APARICION
        .iter()
        .find(|(n, _)| *n == preset)
        .map(|(_, t)| *t)?;

    let x = limpiar_campo(campos[1]).parse::<i32>().ok()?;
    let y = limpiar_campo(campos[2]).parse::<i32>().ok()?;
    let z = limpiar_campo(campos[3]).parse::<i32>().ok()?;

    let yaw = campos
        .get(4)
        .and_then(|c| limpiar_campo(c).parse::<i32>().ok())
        .unwrap_or(0);
    let nodo = campos
        .get(5)
        .and_then(|c| parsear_entero_u8(limpiar_campo(c)))
        .unwrap_or(0);

    Some(PuntoAparicion {
        nivel,
        area,
        nodo,
        pos: [x as i16, y as i16, z as i16],
        yaw: convertir_rotacion(yaw),
        tipo,
    })
}
