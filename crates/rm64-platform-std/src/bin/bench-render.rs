//! Mide el trabajo del rasterizador y escribe una fila del histórico.
//!
//! ```text
//! bench-render [--escena <nombre>] [--frames <n>] [--anadir]
//! ```
//!
//! Sin `--anadir` solo imprime. Con `--anadir` añade la fila a `benches/trabajo.csv`, que es lo
//! que permite `git bisect` sobre una regresión meses después (PERFORMANCE_GUIDE §7.3).
//!
//! # Lo que esta herramienta NO escribe
//!
//! `benches/history.csv`, que es la tabla de §7.3 con ciclos por píxel y milisegundos de frame.
//! Esa **solo se llena con mediciones de placa**: los ciclos del anfitrión no predicen a un
//! Xtensa LX7 (§6), y rellenarla desde aquí sería inventar el número que decide el proyecto.

use std::process::{Command, ExitCode};

use rm64_platform_std::bench::{self, Escena, CABECERA_TRABAJO};

/// Dónde vive el histórico, relativo a la raíz del workspace.
const RUTA_TRABAJO: &str = "benches/trabajo.csv";

/// Las escenas que se saben montar.
///
/// Existe para que un nombre mal escrito **falle** en vez de medir otra cosa: una fila del
/// histórico con la escena equivocada es peor que no tenerla, porque parece comparable.
fn monta(nombre: &str) -> Option<Escena> {
    match nombre {
        "muro_denso" => Some(Escena::muro("muro_denso", 4, 3, 3)),
        "muro_ligero" => Some(Escena::muro("muro_ligero", 3, 2, 1)),
        _ => None,
    }
}

const ESCENAS: [&str; 2] = ["muro_denso", "muro_ligero"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    let escena_nombre = valor(&args, "--escena").unwrap_or_else(|| "muro_denso".to_string());
    let frames = valor(&args, "--frames")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(bench::FRAMES_MEDIDOS);
    let anadir = args.iter().any(|a| a == "--anadir");

    let Some(escena) = monta(&escena_nombre) else {
        eprintln!("escena desconocida: «{escena_nombre}»");
        eprintln!("conocidas: {}", ESCENAS.join(", "));
        return ExitCode::FAILURE;
    };

    if frames < bench::FRAMES_MEDIDOS {
        eprintln!(
            "aviso: {frames} frames, por debajo del mínimo de {} que fija §7.2.",
            bench::FRAMES_MEDIDOS
        );
        eprintln!("       vale para mirar, no para el histórico.");
    }

    let early_z = args.iter().any(|a| a == "--early-z");
    let m = bench::medir_con(&escena, frames, early_z);
    if early_z {
        println!("early-Z         ACTIVADO");
        println!(
            "tris saltados   mediana {} · en el frame que menos {}",
            m.saltados_early_z_mediana, m.saltados_early_z_min
        );
    }

    println!(
        "escena          {escena_nombre} ({} objetos)",
        escena.objetos()
    );
    println!(
        "frames          {} (+{} descartados)",
        m.frames,
        bench::FRAMES_DESCARTADOS
    );
    println!(
        "triángulos      mediana {} · p99 {}",
        m.tris_mediana, m.tris_p99
    );
    println!(
        "px cubiertos    mediana {} · p99 {}",
        m.px_cubiertos_mediana, m.px_cubiertos_p99
    );
    println!(
        "px escritos     mediana {} · p99 {}",
        m.px_escritos_mediana, m.px_escritos_p99
    );
    println!("sobredibujado   p99 {:.2}×", m.overdraw_p99);
    println!("peor tile       p99 {} px cubiertos", m.peor_tile_p99);
    println!(
        "ms por frame    mediana {:.3} · p99 {:.3}   (NO es criterio de aceptación)",
        m.ms_mediana, m.ms_p99
    );

    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "sin-commit".into());
    let fecha = git(&["log", "-1", "--format=%cs"]).unwrap_or_else(|| "sin-fecha".into());
    let fila = format!("{commit},{fecha},{}", m.fila_csv(&escena_nombre));

    println!();
    println!("{CABECERA_TRABAJO}");
    println!("{fila}");

    if anadir {
        match anadir_fila(&fila) {
            Ok(ruta) => println!("\nañadida a {ruta}"),
            Err(e) => {
                eprintln!("\nno se pudo escribir el histórico: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    ExitCode::SUCCESS
}

/// El valor que sigue a una opción, si está.
fn valor(args: &[String], opcion: &str) -> Option<String> {
    args.iter()
        .position(|a| a == opcion)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Salida de un comando de git, recortada. `None` si git falla o no hay repositorio.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Añade la fila al histórico, creándolo con su cabecera si no existía.
fn anadir_fila(fila: &str) -> std::io::Result<String> {
    use std::io::Write as _;

    // Se busca hacia arriba desde el directorio actual: la herramienta se lanza tanto desde la
    // raíz del workspace como desde el crate, y una ruta relativa a secas crearía dos ficheros
    // distintos según desde dónde se llame.
    let mut dir = std::env::current_dir()?;
    let ruta = loop {
        let candidato = dir.join(RUTA_TRABAJO);
        if candidato.exists() {
            break candidato;
        }
        if !dir.pop() {
            // No existe en ningún nivel: se crea en el directorio actual.
            let d = std::env::current_dir()?.join("benches");
            std::fs::create_dir_all(&d)?;
            break d.join("trabajo.csv");
        }
    };

    let nuevo = !ruta.exists();
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ruta)?;

    if nuevo {
        writeln!(f, "{CABECERA_TRABAJO}")?;
    }
    writeln!(f, "{fila}")?;

    Ok(ruta.display().to_string())
}
