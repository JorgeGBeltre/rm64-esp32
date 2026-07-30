//! Extrae las LUTs trigonométricas de la descompilación de referencia.
//!
//! ADR-014 es explícito: las tablas se **extraen**, no se generan con `sin()`.
//! Un solo valor distinto respecto a las originales garantiza divergencia en los
//! golden traces, y esa divergencia aparecería como "Mario se siente raro" tres
//! hitos después.
//!
//! Este build.rs no commitea nada: lee `$RM64_DECOMP/include/trig_tables.inc.c`
//! y emite las tablas a `OUT_DIR`. El repositorio contiene el extractor, nunca su
//! salida (ARCHITECTURE.md §6.3).
//!
//! # El detalle que importa
//!
//! En la referencia, seno y coseno son **una sola tabla solapada**. El header lo
//! documenta así: `gCosineTable` se define como `gSineTable + 0x400`, con
//! `gSineTable` declarada corta a propósito para que las lecturas desborden
//! dentro de `gCosineTable`. Y el acceso es:
//!
//! ```c
//! #define sins(x) gSineTable[(u16) (x) >> 4]
//! #define coss(x) gCosineTable[(u16) (x) >> 4]
//! ```
//!
//! El índice `(u16) x >> 4` recorre `0..=0xFFF`, o sea 4096 entradas, mientras
//! `gSineTable` declara solo 0x400. Reproducir eso con dos arrays Rust separados
//! exigiría `unsafe` para leer fuera de límites, que está **prohibido** en este
//! crate. La solución es emitir un único array contiguo de `0x400 + 0x1000`
//! entradas: `sins` indexa desde 0, `coss` desde 0x400, y ambos índices quedan
//! acotados por construcción sin un solo `unsafe`.
//!
//! Y no es una interpretación forzada: el propio fichero de la referencia parte la
//! secuencia con `#ifndef AVOID_UB`, de modo que **con** `AVOID_UB` definido las
//! dos declaraciones se fusionan en un solo `gSineTable[]` de 0x1400 entradas. Esa
//! es exactamente la forma que se emite aquí. El array combinado no es un truco
//! propio: es la formulación sin comportamiento indefinido que la referencia ya
//! contempla.
//!
//! Por eso el parser lee los valores como **un flujo contiguo** desde la apertura
//! de `gSineTable` hasta `gArctanTable`, ignorando las directivas y la declaración
//! intermedia. Anclar en las dos declaraciones por separado ataría el extractor a
//! la variante sin `AVOID_UB`.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Entradas de `gSineTable` antes de que empiece `gCosineTable`.
const SINE_STRIDE: usize = 0x400;
/// Entradas que `gCosineTable` declara.
const COSINE_LEN: usize = 0x1000;
/// Longitud del array combinado que se emite.
const TRIG_LEN: usize = SINE_STRIDE + COSINE_LEN;
/// Entradas de `gArctanTable`.
const ARCTAN_LEN: usize = 0x401;

fn main() {
    let decomp = match std::env::var("RM64_DECOMP") {
        Ok(p) => PathBuf::from(p),
        Err(_) => fail_missing_reference("la variable RM64_DECOMP no está definida"),
    };

    let tables = decomp.join("include").join("trig_tables.inc.c");
    if !tables.is_file() {
        fail_missing_reference(&format!("no existe {}", tables.display()));
    }

    println!("cargo:rerun-if-changed={}", tables.display());
    println!("cargo:rerun-if-env-changed=RM64_DECOMP");

    let source = std::fs::read_to_string(&tables)
        .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", tables.display()));

    // Flujo contiguo seno+coseno: desde la apertura de gSineTable hasta el inicio
    // de gArctanTable. El orden en que aparecen ES la semántica, porque `coss` lee
    // donde `sins` desborda.
    let trig = parse_region::<f32>(&source, "gSineTable", Some("gArctanTable"));
    let arctan = parse_region::<i16>(&source, "gArctanTable", None);

    assert_eq!(
        trig.len(),
        TRIG_LEN,
        "la secuencia seno+coseno tiene {} entradas, se esperaban {TRIG_LEN} \
         (0x400 de seno + 0x1000 de coseno). El solapamiento de sins/coss depende de \
         estos números exactos; si la referencia cambió, revisar ADR-014 antes de \
         tocar las constantes.",
        trig.len()
    );
    assert_eq!(
        arctan.len(),
        ARCTAN_LEN,
        "gArctanTable declara {} entradas, se esperaban {ARCTAN_LEN}. atan2_lookup \
         indexa hasta 0x400 inclusive sin comprobar límites; esa cota es lo que hace \
         seguro el acceso en Rust.",
        arctan.len()
    );

    let mut out = String::with_capacity(TRIG_LEN * 16);

    out.push_str(
        "// GENERADO por build.rs a partir de la referencia. No editar, no commitear.\n\n",
    );

    // Los f32 se emiten como patrón de bits vía `f32::from_bits`, no como decimal.
    // Misma razón que en los golden traces (CODING_GUIDELINES §7): el literal
    // decimal puede no round-trippear y esconder una divergencia de un bit, que es
    // exactamente la clase de bug que este crate existe para no tener.
    writeln!(out, "pub(crate) static TRIG: [f32; {TRIG_LEN}] = [").unwrap();
    for v in &trig {
        writeln!(out, "    f32::from_bits({:#010x}),", v.to_bits()).unwrap();
    }
    out.push_str("];\n\n");

    writeln!(out, "pub(crate) static ARCTAN: [i16; {ARCTAN_LEN}] = [").unwrap();
    for v in &arctan {
        writeln!(out, "    {v},").unwrap();
    }
    out.push_str("];\n");

    let dest = Path::new(&std::env::var("OUT_DIR").unwrap()).join("trig_tables.rs");
    std::fs::write(&dest, out)
        .unwrap_or_else(|e| panic!("no se pudo escribir {}: {e}", dest.display()));
}

/// Extrae todos los literales numéricos entre la apertura de `from` y `until`.
///
/// Un parser de C de propósito general sería absurdo aquí, pero anclar en un `{`
/// y su `}` tampoco basta: entre las dos tablas de `f32` hay un `};`, una
/// declaración nueva y tres directivas de preprocesador (el bloque `AVOID_UB`).
///
/// Se filtra **por línea**, aprovechando que el formato del fichero es regular:
/// cuatro literales por línea, y todo lo demás es directiva, comentario o
/// declaración. Descartar las líneas de declaración es imprescindible porque
/// contienen literales que no son datos — `f32 gCosineTable[0x1000] = {` lleva un
/// `0x1000` que se colaría como valor de la tabla.
///
/// La longitud resultante la valida el `assert_eq!` del llamante, que es la red de
/// seguridad real: si el filtrado dejara pasar o comiera una línea, el conteo no
/// cuadra y el build falla en vez de emitir una tabla sutilmente torcida.
fn parse_region<T: ParseLiteral>(source: &str, from: &str, until: Option<&str>) -> Vec<T> {
    let decl = source
        .find(from)
        .unwrap_or_else(|| panic!("no se encontró `{from}` en trig_tables.inc.c"));
    let open = source[decl..]
        .find('{')
        .unwrap_or_else(|| panic!("`{from}` no tiene inicializador"))
        + decl
        + 1;

    let end = match until {
        // Hasta el inicio de la siguiente tabla: abarca las dos declaraciones de
        // f32 como un único flujo, que es la semántica del solapamiento.
        //
        // Se retrocede al principio de la línea del marcador. Cortar en el nombre
        // dejaría colgando el tipo que lo precede — `s16 gArctanTable[...]` cortado
        // en `gArctanTable` deja un `s16` suelto que el filtro por línea no puede
        // reconocer como declaración, porque los corchetes se quedaron al otro lado.
        Some(marker) => {
            let at = source[open..]
                .find(marker)
                .unwrap_or_else(|| panic!("no se encontró `{marker}` después de `{from}`"))
                + open;
            source[open..at].rfind('\n').map_or(at, |nl| open + nl)
        }
        // Última tabla: hasta su cierre.
        None => {
            source[open..]
                .find('}')
                .unwrap_or_else(|| panic!("el inicializador de `{from}` no está cerrado"))
                + open
        }
    };

    let mut out = Vec::new();
    for raw in source[open..end].lines() {
        // Un comentario de línea puede seguir a datos válidos, así que se recorta
        // antes de decidir si la línea aporta valores.
        let line = raw.split("//").next().unwrap_or("").trim();

        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Declaraciones, cierres y aperturas: nunca aportan datos, y sí literales
        // espurios.
        if line.contains(['[', ']', '{', '}', '=', ';']) {
            continue;
        }

        for tok in line.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            out.push(
                T::parse(tok)
                    .unwrap_or_else(|| panic!("literal no reconocido en `{from}`: {tok:?}")),
            );
        }
    }
    out
}

/// Convierte un literal C en el tipo Rust correspondiente.
trait ParseLiteral: Sized {
    fn parse(s: &str) -> Option<Self>;
}

impl ParseLiteral for f32 {
    fn parse(s: &str) -> Option<Self> {
        // Los literales llevan sufijo `f` en C. `trim_end_matches` y no
        // `strip_suffix` porque algunos valores se escriben sin él.
        s.trim_end_matches('f').parse().ok()
    }
}

impl ParseLiteral for i16 {
    fn parse(s: &str) -> Option<Self> {
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            // La tabla de arcotangentes se escribe en hex y hay entradas que
            // superan 0x7FFF: son s16 con el bit de signo puesto. Parsear a u16
            // y reinterpretar es lo que hace el compilador de C.
            return u16::from_str_radix(hex, 16).ok().map(|v| v as i16);
        }
        s.parse().ok()
    }
}

/// Aborta el build con el mensaje que de verdad desatasca al usuario.
///
/// Sin la referencia este crate no puede existir, y es correcto que falle: las
/// tablas no se pueden inventar (ADR-014). Lo que no es correcto es fallar con un
/// "file not found" a secas.
fn fail_missing_reference(why: &str) -> ! {
    panic!(
        "\n\n\
         rm64-math no puede compilar sin la descompilación de referencia.\n\
         Motivo: {why}.\n\n\
         Las LUTs trigonométricas se EXTRAEN de la referencia, nunca se generan\n\
         con sin()/cos() ni se commitean al repositorio (ADR-014, ARCHITECTURE §6.3).\n\n\
         Apunta RM64_DECOMP a un clon de la descompilación:\n\
         \n\
             git clone https://github.com/n64decomp/sm64 ../sm64\n\
         \n\
         o define la ruta explícitamente:\n\
         \n\
             RM64_DECOMP=/ruta/a/sm64 cargo build\n\n\
         El valor por defecto (../sm64, relativo a la raíz del workspace) está en\n\
         .cargo/config.toml.\n\n"
    )
}
