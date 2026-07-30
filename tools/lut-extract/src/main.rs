//! Verifica que las LUTs se extrajeron correctamente de la referencia.
//!
//! El trabajo de extracción lo hace `crates/rm64-math/build.rs`; esta herramienta
//! solo ejercita el resultado y da un veredicto legible. Existe para que un fallo de
//! extracción se detecte al preparar el entorno y no como una divergencia
//! desconcertante en un golden trace tres semanas más tarde.
//!
//! Nótese que no imprime valores de las tablas: comprueba propiedades. El
//! repositorio contiene el extractor, nunca su salida (ARCHITECTURE.md §6.3), y eso
//! aplica también a lo que esta herramienta escribe por consola.

use rm64_math::{atan2s, coss, sins, sqrt_checksums, SqrtCategory, CASES_PER_CATEGORY};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut fallos = 0usize;

    // Los cuatro cardinales: si la tabla se cargó desplazada, esto lo caza.
    fallos += check("sins(0) == 0", sins(0) == 0.0f32);
    fallos += check("coss(0) == 1", coss(0) == 1.0f32);
    fallos += check("sins(0x4000) == 1", sins(0x4000) == 1.0f32);
    fallos += check("coss(-0x8000) == -1", coss(-0x8000) == -1.0f32);

    // El solapamiento seno/coseno de ADR-014, en las 4096 entradas.
    let desplazamiento_ok = (0..0x1000i32).all(|paso| {
        let a = (paso * 16) as i16;
        coss(a) == sins(a.wrapping_add(0x4000))
    });
    fallos += check(
        "coss(a) == sins(a + 0x4000) en las 4096 entradas",
        desplazamiento_ok,
    );

    // Identidad pitagórica. No es exacta en f32, así que la tolerancia aquí es
    // legítima: no se está comparando contra la referencia, se está comprobando que
    // la tabla contiene senos y cosenos de verdad y no basura desplazada.
    let pitagoras_ok = (0..0x1000i32).all(|paso| {
        let a = (paso * 16) as i16;
        (sins(a) * sins(a) + coss(a) * coss(a) - 1.0f32).abs() < 1e-4f32
    });
    fallos += check("sin² + cos² ≈ 1 en las 4096 entradas", pitagoras_ok);

    // atan2s sobre los cuatro cuadrantes. Orden de argumentos (y, x), y el ángulo
    // cero apunta a +Z, no a +X: el uso normal en el juego es atan2s(z, x). No es la
    // convención de f32::atan2.
    fallos += check("atan2s(1, 0) == 0        (+Z)", atan2s(1.0f32, 0.0f32) == 0);
    fallos += check(
        "atan2s(0, 1) == 0x4000   (+X)",
        atan2s(0.0f32, 1.0f32) == 0x4000,
    );
    fallos += check(
        "atan2s(-1, 0) == -0x8000 (-Z)",
        atan2s(-1.0f32, 0.0f32) == -0x8000,
    );
    fallos += check(
        "atan2s(0, -1) == -0x4000 (-X)",
        atan2s(0.0f32, -1.0f32) == -0x4000,
    );
    fallos += check(
        "atan2s(1, 1) == 0x2000   (diagonal)",
        atan2s(1.0f32, 1.0f32) == 0x2000,
    );

    // El barrido completo confirma que ninguna de las ocho ramas de atan2s rompe la
    // invariante 0 <= y <= x de atan2_lookup. En debug, el debug_assert! del crate
    // entra en pánico si alguna lo hace.
    for i in -128..=128i32 {
        for j in -128..=128i32 {
            let _ = atan2s(i as f32, j as f32);
        }
    }
    fallos += check(
        "atan2s no viola la invariante en un barrido de 257×257",
        true,
    );

    // Checksums de sqrtf, uno por categoria (ADR-020). Se imprimen SIEMPRE: su utilidad
    // es poder compararlos contra los que vuelque el ESP32 en M1. Cuatro valores en vez de
    // uno convierten "diverge" en "divergen los denormales".
    println!();
    println!("  sqrt: {} casos por categoria", CASES_PER_CATEGORY);
    for (i, cat) in SqrtCategory::ALL.iter().enumerate() {
        println!("    {:22} {:#018x}", cat.name(), sqrt_checksums()[i]);
    }
    println!("  ^ compara con el volcado del ESP32 (ADR-020, cierre en M1)");

    if fallos == 0 {
        println!("\nLUTs extraídas correctamente de la referencia.");
        ExitCode::SUCCESS
    } else {
        eprintln!(
            "\n{fallos} comprobación(es) fallida(s). Las LUTs NO son fiables: los golden\n\
             traces divergirán y la causa no será evidente. Revisa que RM64_DECOMP\n\
             apunta a una descompilación intacta antes de seguir."
        );
        ExitCode::from(1)
    }
}

fn check(que: &str, ok: bool) -> usize {
    if ok {
        println!("  ok    {que}");
        0
    } else {
        println!("  FALLO {que}");
        1
    }
}
