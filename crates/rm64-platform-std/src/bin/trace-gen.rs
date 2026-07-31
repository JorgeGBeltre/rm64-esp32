//! Ejecuta una secuencia `.inp` y vuelca su golden trace.
//!
//! ```text
//! trace-gen <entrada.inp> <salida.csv> [--escena <nombre>]
//! ```
//!
//! # Qué es y qué no es este trace
//!
//! Es el trace **de esta implementación**. Sirve para dos cosas desde ya:
//!
//! - **Detectar regresiones.** Un cambio que altere la física sin querer se ve como una
//!   divergencia contra el trace guardado, en el frame exacto donde empieza.
//! - **Comparar contra la referencia**, cuando exista el otro lado.
//!
//! Lo segundo **todavía no se puede hacer aquí**: exige compilar la descompilación con un
//! toolchain de MIPS y una ROM base, que no están en este entorno. `docs/`
//! documenta los puntos de instrumentación verificados y `tools/inp-to-c` convierte estas
//! secuencias al formato que la referencia consume.
//!
//! Mientras tanto, un trace propio sin el de referencia **no demuestra fidelidad**. Solo
//! demuestra que el comportamiento es estable, que es una cosa distinta y mucho más
//! barata. Conviene no confundirlas.

use rm64_core::objects::{enemies::GoombaSize, GameObject};
use rm64_math::Vec3f;
use rm64_platform_std::{HostRunner, ReplayInput, TraceWriter};
use std::process::ExitCode;

/// Los escenarios que se saben montar.
///
/// Existe para que un nombre mal escrito **falle** en vez de caer a la escena vacía: un trace
/// generado sin los objetos que la secuencia espera sale entero, con sus 722 frames y sus
/// números bien formados, y no se parece en nada al que debía salir.
const ESCENAS: [&str; 2] = ["vacia", "enemigos"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("uso: trace-gen <entrada.inp> <salida.csv> [--escena <nombre>]");
        return ExitCode::FAILURE;
    }

    let entrada = &args[1];
    let salida = &args[2];
    let escena = args
        .iter()
        .position(|a| a == "--escena")
        .and_then(|i| args.get(i + 1))
        .map_or("vacia", String::as_str);

    if !ESCENAS.contains(&escena) {
        eprintln!("escena desconocida: «{escena}»");
        eprintln!("las que hay: {}", ESCENAS.join(", "));
        return ExitCode::FAILURE;
    }

    let mut input = match ReplayInput::from_file(entrada) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("no se pudo leer {entrada}: {e:?}");
            return ExitCode::FAILURE;
        }
    };

    let frames = input.frames().len();
    // **`new` y nunca `con_partida`, por mucho que apetezca.** Un generador de traces que
    // cargue una partida del disco deja de ser reproducible: el mismo `.inp` daría dos traces
    // distintos según lo que hubiera guardado, y comparar contra la referencia dejaría de
    // significar nada.
    let mut runner = HostRunner::new();
    montar_escena(&mut runner, escena);

    let trace = runner.run_replay(&mut input, frames);

    let fichero = match std::fs::File::create(salida) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("no se pudo crear {salida}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut w = match TraceWriter::with_scene(std::io::BufWriter::new(fichero), escena) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("no se pudo escribir la cabecera: {e}");
            return ExitCode::FAILURE;
        }
    };
    for f in &trace {
        if let Err(e) = w.push(f) {
            eprintln!("no se pudo escribir un frame: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Err(e) = w.finish() {
        eprintln!("no se pudo cerrar el fichero: {e}");
        return ExitCode::FAILURE;
    }

    println!("{salida}: {} frames, escena «{escena}»", trace.len());
    ExitCode::SUCCESS
}

/// Coloca los objetos que la secuencia espera encontrar.
///
/// La escena va **junto al trace y no dentro del `.inp`**: una secuencia de entrada
/// describe qué hace el jugador, no qué hay en el mundo. Mezclarlas haría imposible correr
/// la misma entrada en dos escenarios, que es justo lo que hace falta para aislar si una
/// divergencia viene de la física o de los objetos.
fn montar_escena(runner: &mut HostRunner, escena: &str) {
    // Un solo escenario por ahora; el `match` entra cuando haya más.
    if escena == "enemigos" {
        {
            let objetos = [
                GameObject::goomba(Vec3f::new(0.0, 0.0, 700.0), GoombaSize::Regular),
                GameObject::goomba(Vec3f::new(0.0, 0.0, 1400.0), GoombaSize::Tiny),
                GameObject::bobomb(Vec3f::new(0.0, 0.0, 1900.0)),
            ];
            for (i, o) in objetos.into_iter().enumerate() {
                runner.objects.replace(i, o);
            }
        }
    }
    // Cualquier otro nombre monta una escena vacía: ejercita solo la física de Mario.
}
