//! CLI de `trace-diff`.
//!
//! La lógica vive en el lib (`trace_diff`); aquí solo está el manejo de argumentos y
//! los códigos de salida, para que el CI pueda usar la herramienta directamente.
//!
//! ```text
//! trace-diff <referencia.csv> <actual.csv>
//! ```
//!
//! Salida 0 si son idénticos, 1 si divergen, 2 si algo va mal con los ficheros. La
//! distinción entre 1 y 2 importa en CI: un trace divergente es un fallo del código,
//! un fichero ilegible es un fallo del entorno, y confundirlos manda a depurar física
//! cuando el problema era una ruta mal puesta.

use std::process::ExitCode;
use trace_diff::Trace;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("uso: trace-diff <referencia.csv> <actual.csv>");
        return ExitCode::from(2);
    }

    let reference = match Trace::load(&args[1]) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error leyendo {}: {e}", args[1]);
            return ExitCode::from(2);
        }
    };
    let actual = match Trace::load(&args[2]) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("error leyendo {}: {e}", args[2]);
            return ExitCode::from(2);
        }
    };

    // Los campos excluidos se imprimen SIEMPRE, coincidan o no los traces.
    //
    // La exclusión es la unión de lo que declaran los dos ficheros, así que un `#exclude`
    // de más escondería una divergencia real. Que la lista salga en cada ejecución hace
    // imposible que eso pase inadvertido: un "diff cero" con seis campos excluidos se lee
    // muy distinto de un "diff cero" con cero.
    let excluidos = reference.excluded_against(&actual);
    if !excluidos.is_empty() {
        eprintln!(
            "fuera del dominio de comparación ({}): {}",
            excluidos.len(),
            excluidos.join(", ")
        );
    }

    match reference.first_divergence(&actual) {
        None => {
            println!(
                "OK — diff cero sobre {} frames y {} campos comparados ({} excluidos).",
                reference.rows.len(),
                reference.fields.len() - excluidos.len(),
                excluidos.len()
            );
            ExitCode::SUCCESS
        }
        Some(d) => {
            eprintln!("{d}");
            ExitCode::from(1)
        }
    }
}
