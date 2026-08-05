//! Las ocho secuencias, comparadas frame a frame contra su golden trace.
//!
//! # Los traces no eran una puerta, eran unos ficheros
//!
//! `tests/traces/` existía y **nadie lo leía**. Un `grep` de «traces/» en todo el árbol solo
//! acertaba en documentación. O sea que un cambio que alterase la física no rompía nada: el
//! trace guardado seguía en disco, describiendo un comportamiento que ya no era el del motor, y
//! había que acordarse de regenerarlo y mirar el diff a mano.
//!
//! Esto es lo que faltaba. Vuelve a correr cada secuencia en su escenario y compara con lo
//! guardado, y **dice el primer frame que difiere**, que es el dato que sirve para depurar: el
//! frame donde algo empezó a cambiar, no el hecho de que algo cambió.
//!
//! # Qué demuestra y qué no
//!
//! Demuestra **estabilidad**: que el comportamiento no cambia sin querer. No demuestra
//! fidelidad, que es otra cosa y mucho más cara — para eso hace falta el trace del otro lado,
//! generado compilando la referencia con un toolchain de MIPS y una ROM base que no están aquí.
//! Conviene no confundirlas.
//!
//! # Se salta solo si falta el blob
//!
//! Las escenas cargan áreas de la referencia, que salen de `$RM64_DECOMP` en tiempo de
//! compilación. Sin ella el crate compila igual pero las áreas vienen vacías, y entonces esto no
//! puede comparar nada. Se detecta y se salta, en vez de fallar por una causa que no es la suya.

use rm64_platform_std::{escenas, HostRunner, ReplayInput, TraceWriter};

/// Dónde viven las secuencias y sus traces, desde este crate.
const RAIZ: &str = "../..";

/// Genera el trace de una secuencia en su escenario, como bytes de CSV.
fn generar(secuencia: &str, escena: &str) -> Result<Vec<u8>, String> {
    let escena = escenas::por_nombre(escena).ok_or_else(|| format!("escena «{escena}»"))?;

    let ruta = format!("{RAIZ}/tests/inputs/{secuencia}.inp");
    let mut input =
        ReplayInput::from_file(&ruta).map_err(|e| format!("no se pudo leer {ruta}: {e:?}"))?;
    let frames = input.frames().len();

    // `new` y nunca `con_partida`: un trace que dependa de lo que haya guardado en disco deja de
    // ser reproducible.
    let mut runner = HostRunner::new();
    escenas::montar(&mut runner, escena)?;

    let trace = runner.run_replay(&mut input, frames);

    let mut salida = Vec::new();
    {
        let mut w = TraceWriter::with_scene(&mut salida, escena.nombre)
            .map_err(|e| format!("cabecera: {e}"))?;
        for f in &trace {
            w.push(f).map_err(|e| format!("frame: {e}"))?;
        }
        w.finish().map_err(|e| format!("cierre: {e}"))?;
    }

    Ok(salida)
}

/// Si el blob de colisión trae geometría. Ver la nota del módulo.
fn hay_geometria() -> bool {
    rm64_assets::collision::AREA_COUNT > 0
}

/// **Cada secuencia reproduce su golden trace byte a byte.**
///
/// Es la prueba de regresión de la física. Un cambio que altere el comportamiento —a propósito o
/// sin querer— la rompe, y dice en qué frame.
#[test]
fn las_secuencias_reproducen_su_trace() {
    if !hay_geometria() {
        eprintln!("sin geometría de la referencia: se salta");
        return;
    }

    let mut fallos = Vec::new();

    for (secuencia, escena) in escenas::SECUENCIAS {
        let guardado = match std::fs::read(format!("{RAIZ}/tests/traces/{secuencia}.csv")) {
            Ok(b) => b,
            Err(e) => {
                fallos.push(format!("{secuencia}: no hay trace guardado ({e})"));
                continue;
            }
        };

        let nuevo = match generar(secuencia, escena) {
            Ok(b) => b,
            Err(e) => {
                fallos.push(format!("{secuencia}: no se pudo generar ({e})"));
                continue;
            }
        };

        if nuevo == guardado {
            continue;
        }

        // El primer frame que difiere, que es lo que sirve para depurar.
        let a: Vec<&[u8]> = guardado.split(|&b| b == b'\n').collect();
        let b: Vec<&[u8]> = nuevo.split(|&b| b == b'\n').collect();
        let primera = a.iter().zip(&b).position(|(x, y)| x != y).map_or_else(
            || format!("longitud: {} vs {}", a.len(), b.len()),
            |i| {
                format!(
                    "línea {i}\n     guardado: {}\n     ahora   : {}",
                    String::from_utf8_lossy(a[i]).trim_end(),
                    String::from_utf8_lossy(b[i]).trim_end()
                )
            },
        );

        fallos.push(format!(
            "{secuencia} (escena {escena}) diverge en {primera}"
        ));
    }

    assert!(
        fallos.is_empty(),
        "{} de {} secuencias divergen:\n  {}\n\n\
         Si el cambio es intencionado, regraba con:\n  \
         cargo run --release -q -p rm64-platform-std --bin trace-gen -- \
         tests/inputs/<n>.inp tests/traces/<n>.csv --escena <escena>",
        fallos.len(),
        escenas::SECUENCIAS.len(),
        fallos.join("\n  ")
    );
}

/// **Cada secuencia tiene su trace y cada trace su secuencia.**
///
/// Sin esto, añadir una secuencia y olvidar grabarla no se nota: la tabla la recorre, no
/// encuentra fichero y —según cómo esté escrito el bucle— la salta en silencio.
#[test]
fn no_sobra_ni_falta_ningun_trace() {
    let mut esperados: Vec<&str> = escenas::SECUENCIAS.iter().map(|(s, _)| *s).collect();
    esperados.sort_unstable();

    let mut hay: Vec<String> = std::fs::read_dir(format!("{RAIZ}/tests/traces"))
        .expect("el directorio de traces existe")
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".csv").map(str::to_string)
        })
        .collect();
    hay.sort();

    assert_eq!(
        esperados,
        hay.iter().map(String::as_str).collect::<Vec<_>>(),
        "la tabla de secuencias y los ficheros de tests/traces/ no coinciden"
    );
}

/// **Cada escena declarada se puede montar de verdad.**
///
/// Una escena que apunte a un área sin geometría, o a un nodo de aparición que no existe, produce
/// un trace entero y bien formado que no describe nada. Esto lo caza al declararla y no al
/// mirar el trace meses después.
#[test]
fn todas_las_escenas_se_montan() {
    if !hay_geometria() {
        eprintln!("sin geometría de la referencia: se salta");
        return;
    }

    for e in &escenas::ESCENAS {
        let mut runner = HostRunner::new();
        escenas::montar(&mut runner, e)
            .unwrap_or_else(|err| panic!("escena «{}»: {err}", e.nombre));

        if e.lugar.is_some() {
            // Y Mario acaba sobre suelo, no cayendo por el vacío.
            let grid = runner.sim.level_surfaces.grid();
            assert!(
                grid.find_floor(runner.sim.mario.pos).is_some(),
                "en «{}» Mario aparece sin suelo debajo",
                e.nombre
            );
        }
    }
}
