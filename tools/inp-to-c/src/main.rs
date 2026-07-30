//! Convierte una secuencia `.inp` en la tabla C que se empotra en la ROM de la referencia.
//!
//! # Por qué hace falta empotrarla
//!
//! La descompilación de referencia es N64 puro: **no hay sistema de ficheros en runtime**.
//! El emulador o la consola no pueden abrir un `.inp`, así que la secuencia tiene que
//! viajar dentro de la propia ROM como un array de datos.
//!
//! # La trampa del linker
//!
//! `sm64.ld:1342` contiene:
//!
//! ```text
//! /DISCARD/ :
//! {
//!     *(*);
//! }
//! ```
//!
//! Todo objeto que no esté listado explícitamente en el script de linker **se descarta en
//! silencio**. Y el `Makefile` compila `src/game/*.c` por comodín, así que un fichero nuevo
//! compilaría sin error, se enlazaría a nada, y la tabla se leería como ceros — con la
//! apariencia de una secuencia de "Mario quieto" perfectamente válida.
//!
//! Por eso esta herramienta emite un `.inc.c` pensado para `#include`-irse **dentro de
//! `game_init.c`**, cuyas secciones sí están listadas (`sm64.ld:140`, `630`, `767`, `898`).
//!
//! # Un solo parser para los dos lados
//!
//! La secuencia se lee con [`ReplayInput`], el mismo tipo que alimenta a RM64. Si cada lado
//! interpretara el `.inp` por su cuenta, una discrepancia en la expansión de `xN` o en la
//! derivación de los flancos de `buttons_pressed` haría divergir todos los traces por una
//! causa que no tiene nada que ver con la física — y sería de las divergencias más
//! desconcertantes de diagnosticar, porque el sospechoso obvio sería el motor.

use rm64_platform_std::ReplayInput;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("uso: inp-to-c <entrada.inp> <salida.inc.c>");
        eprintln!();
        eprintln!("Genera la tabla de entrada para empotrar en la ROM de la referencia.");
        eprintln!("El fichero resultante se #include dentro de src/game/game_init.c;");
        eprintln!("ver docs/DECOMP-INSTRUMENTATION.md para el porqué.");
        return ExitCode::from(2);
    }

    let seq = match ReplayInput::from_file(&args[1]) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error leyendo {}: {e}", args[1]);
            return ExitCode::from(2);
        }
    };

    let nombre = std::path::Path::new(&args[1])
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("trace");

    let mut out = String::new();

    out.push_str("// GENERADO por tools/inp-to-c. No editar a mano.\n");
    out.push_str("//\n");
    out.push_str(&format!("// Origen:  {}\n", args[1]));
    out.push_str(&format!("// Frames:  {}\n", seq.len()));
    out.push_str("//\n");
    out.push_str("// Se #include DENTRO de src/game/game_init.c a propósito: sm64.ld:1342\n");
    out.push_str("// descarta en silencio todo objeto no listado, y un fichero .c nuevo\n");
    out.push_str("// compilaría pero su tabla se leería como ceros.\n");
    out.push_str("//\n");
    out.push_str("// Los ejes van en el rango CRUDO del hardware (±80, s8), que es lo que\n");
    out.push_str("// espera OSContPad::stick_x. Inyectar aquí hace que adjust_analog_stick\n");
    out.push_str("// aplique la deadzone exactamente UNA vez.\n\n");

    out.push_str("struct TraceInputFrame {\n");
    out.push_str("    s8  stick_x;\n");
    out.push_str("    s8  stick_y;\n");
    out.push_str("    u16 button;\n");
    out.push_str("};\n\n");

    out.push_str(&format!(
        "static const struct TraceInputFrame sTraceInput_{nombre}[] = {{\n"
    ));

    for f in seq.frames() {
        out.push_str(&format!(
            "    {{ {:4}, {:4}, 0x{:04X} }},\n",
            f.stick_x, f.stick_y, f.buttons
        ));
    }

    out.push_str("};\n\n");
    out.push_str(&format!(
        "#define TRACE_INPUT_COUNT {}\n",
        seq.frames().len()
    ));
    out.push_str(&format!("#define TRACE_INPUT_TABLE sTraceInput_{nombre}\n"));

    if let Err(e) = std::fs::write(&args[2], out) {
        eprintln!("error escribiendo {}: {e}", args[2]);
        return ExitCode::from(2);
    }

    println!("{} -> {} ({} frames)", args[1], args[2], seq.frames().len());
    ExitCode::SUCCESS
}
