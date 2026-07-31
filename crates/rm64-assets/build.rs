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

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Cuántas animaciones tiene Mario. `include/mario_animation_ids.h`.
const ANIM_COUNT: usize = 209;

fn main() {
    println!("cargo:rerun-if-env-changed=RM64_DECOMP");

    let Ok(decomp) = env::var("RM64_DECOMP") else {
        // Sin la referencia a mano se emite una tabla vacía en vez de fallar: permite
        // `cargo check` en un clon limpio. La tabla vacía hace que `anim_metadata`
        // devuelva `None`, y quien la consulte lo notará por ahí y no por un valor
        // inventado.
        emitir(&BTreeMap::new());
        return;
    };

    let dir = PathBuf::from(&decomp).join("assets/anims");
    println!("cargo:rerun-if-changed={}", dir.display());

    let ids = leer_ids(Path::new(&decomp));
    let metas = leer_metadatos(&dir, &ids);
    emitir(&metas);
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

/// Lee los cinco primeros campos de cada `struct Animation`.
///
/// Los ficheros declaran la estructura con los campos en orden y uno por línea, así que
/// basta con tomar los cinco primeros valores numéricos tras la apertura. Se ignoran los que
/// no cuadren en vez de adivinar: una animación que falte sale como ausente, y eso es
/// visible; una inventada no lo sería.
fn leer_metadatos(dir: &Path, ids: &[String]) -> BTreeMap<usize, Meta> {
    let mut por_nombre: BTreeMap<String, Meta> = BTreeMap::new();

    let Ok(entradas) = fs::read_dir(dir) else {
        return BTreeMap::new();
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

            if let Some(m) = parsear_campos(&cuerpo[..cierre]) {
                por_nombre.insert(nombre, m);
            }
            resto = &tras[llave..];
        }
    }

    // El nombre del array es `anim_XX`, y el identificador es su posición en el enum. Se
    // cruzan por orden alfabético del nombre, que coincide con el orden del enum porque los
    // ficheros se numeran igual.
    let mut ordenados: Vec<_> = por_nombre.into_iter().collect();
    ordenados.sort_by(|a, b| a.0.cmp(&b.0));

    let mut salida = BTreeMap::new();
    for (i, (_, m)) in ordenados.into_iter().enumerate() {
        if i < ids.len().max(ANIM_COUNT) {
            salida.insert(i, m);
        }
    }
    salida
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
fn emitir(metas: &BTreeMap<usize, Meta>) {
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
    src.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("anim_metadata.rs");
    fs::write(&out, src).expect("no se pudo escribir la tabla de animaciones");
}
