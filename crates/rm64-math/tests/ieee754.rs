//! Conformidad IEEE754 — debe dar resultados idénticos en las tres arquitecturas.
//!
//! Entregable de M0. El Definition of Done pide que este test dé **idéntico en
//! x86-64 y aarch64**, y M8 lo repite sobre el ESP32.
//!
//! # Qué valida y por qué importa
//!
//! El proyecto entero se sostiene sobre una premisa: la misma entrada produce la
//! misma salida, bit a bit, en cualquier plataforma soportada. Si eso no se cumple,
//! los golden traces no significan nada — un fallo podría ser un bug de física o
//! podría ser la FPU, y no habría forma de distinguirlos. Eso convertiría en
//! incontrable exactamente el tipo de bug que M6 tiene que cazar.
//!
//! Las tres formas realistas de que se rompa:
//!
//! 1. **Contracción de multiplicación-suma.** Si el compilador fusiona `a * b + c`
//!    en un FMA, el resultado tiene **más** precisión que la referencia, y por tanto
//!    diverge. Es la trampa más peligrosa porque el código fuente no cambia.
//! 2. **Precisión extendida.** x87 evaluaba en 80 bits internamente. SSE2 y NEON no,
//!    pero conviene tener el canario.
//! 3. **`f64` colándose.** Un literal sin sufijo en contexto ambiguo puede inferirse
//!    a `f64`, dar otro resultado, y en el LX7 caer además a soft-float.
//!
//! Los valores esperados se expresan como **patrón de bits**, nunca en decimal, por
//! la misma razón que los traces (CODING_GUIDELINES §7): un literal decimal puede no
//! round-trippear y esconder la divergencia de un bit que este test existe para ver.

use rm64_math::{atan2s, coss, sins};

/// El patrón de bits de una suma simple debe ser el mismo en las tres
/// arquitecturas.
///
/// # Nota sobre `0.1 + 0.2`
///
/// En `f64` es el contraejemplo de manual: `0.1 + 0.2 != 0.3`. En `f32` **sí son
/// iguales**, porque el redondeo de los tres literales a precisión simple hace que
/// la suma caiga exactamente en el mismo valor representable que `0.3f32`.
///
/// Se deja anotado porque es precisamente la clase de intuición traída de `f64` que
/// causa errores en este proyecto, y porque un test que afirmara la desigualdad
/// fallaría — como falló al escribirlo. Lo que se comprueba es el patrón de bits, que
/// es la propiedad que de verdad tiene que ser estable entre plataformas.
#[test]
fn suma_basica_tiene_el_patron_de_bits_esperado() {
    let r = 0.1f32 + 0.2f32;
    assert_eq!(
        r.to_bits(),
        0x3E99999Au32,
        "0.1f32 + 0.2f32 = {r} ({:#x})",
        r.to_bits()
    );
    assert_eq!(r.to_bits(), 0.3f32.to_bits(), "en f32 esto sí es exacto");
}

/// El caso peligroso: `a * b + c` **no** debe contraerse en un FMA.
///
/// Se eligen valores en los que el FMA y la secuencia mul-then-add dan resultados
/// distintos. `a * b` no es representable exactamente en `f32`, así que redondear
/// una vez (FMA) o dos (mul, luego add) da bits diferentes.
///
/// Rust no habilita la contracción por defecto, pero este test es el canario: si
/// alguien añade `-ffast-math` a los rustflags, o una versión futura del compilador
/// cambia el criterio, los golden traces empezarían a divergir **solo en el target**
/// y la causa sería muy difícil de localizar. Aquí falla en el sitio, con nombre.
#[test]
fn la_multiplicacion_suma_no_se_contrae_en_fma() {
    let a = 1.000_000_1f32;
    let b = 1.000_000_1f32;
    let c = -1.0f32;

    // Dos pasos explícitos, con redondeo intermedio. Es lo que hace la referencia.
    let producto = a * b;
    let en_dos_pasos = producto + c;

    // La forma de una sola expresión debe dar exactamente lo mismo.
    let en_una_expresion = a * b + c;

    assert_eq!(
        en_una_expresion.to_bits(),
        en_dos_pasos.to_bits(),
        "`a * b + c` se contrajo en un FMA: {:#x} vs {:#x}. Los golden traces \
         divergirán. Revisar los rustflags del perfil.",
        en_una_expresion.to_bits(),
        en_dos_pasos.to_bits()
    );
}

/// El orden de las operaciones importa, y el test lo demuestra en lugar de
/// afirmarlo. Es la justificación empírica de la regla de CODING_GUIDELINES §5 que
/// prohíbe reordenar expresiones aritméticas al reimplementar.
#[test]
fn reordenar_cambia_el_resultado() {
    let a = 1e10f32;
    let b = -1e10f32;
    let c = 1.0f32;

    assert_ne!(
        ((a + b) + c).to_bits(),
        (a + (b + c)).to_bits(),
        "si estos coincidieran, el test habría dejado de comprobar lo que cree"
    );
}

/// La división por cero produce infinito, no un pánico.
///
/// `rm64-math` y `rm64-core` no pueden fallar (CODING_GUIDELINES §6), y la
/// referencia depende de este comportamiento: `vec3f_normalize` divide por cero
/// cuando el vector es nulo, y la física trata el infinito resultante.
#[test]
// `zero_divided_by_zero` sugiere usar `f32::NAN` en lugar de dividir 0 entre 0. Aquí
// eso vaciaría el test: lo que se comprueba es precisamente que **la división**
// produzca NaN en vez de atrapar o entrar en pánico, no que exista una constante NaN.
// Silenciado por ítem y con motivo, como pide CODING_GUIDELINES §12.
#[allow(clippy::zero_divided_by_zero)]
fn la_division_por_cero_da_infinito() {
    let r = 1.0f32 / 0.0f32;
    assert!(r.is_infinite() && r.is_sign_positive());

    let indeterminado = 0.0f32 / 0.0f32;
    assert!(indeterminado.is_nan());
}

/// Suma de comprobación sobre las LUTs completas.
///
/// Este es el test que de verdad ata las tres plataformas: recorre las 4096
/// entradas de seno y coseno y las 257×257 combinaciones de `atan2s`, y acumula los
/// patrones de bits en un checksum de 64 bits. Cualquier divergencia de un solo bit,
/// en cualquier entrada, cambia el resultado.
///
/// El valor esperado se obtiene ejecutando este test en x86-64 y se verifica en
/// aarch64 (M0) y en Xtensa (M8). Si difieren, hay un problema de FPU o de tabla, y
/// se quiere saber **antes** de construir M6 encima.
#[test]
fn checksum_de_las_luts_es_estable_entre_arquitecturas() {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;

    let mezclar = |h: u64, v: u32| -> u64 {
        // FNV-1a de 64 bits sobre los 4 bytes del patrón. Elegido por ser trivial de
        // reimplementar en cualquier lenguaje: si algún día hay que comparar contra
        // un volcado de la referencia en C, el algoritmo cabe en tres líneas.
        let mut h = h;
        for byte in v.to_le_bytes() {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    };

    for paso in 0..0x1000i32 {
        let a = (paso * 16) as i16;
        h = mezclar(h, sins(a).to_bits());
        h = mezclar(h, coss(a).to_bits());
    }

    for i in -128..=128i32 {
        for j in -128..=128i32 {
            h = mezclar(h, atan2s(i as f32, j as f32) as u16 as u32);
        }
    }

    assert_eq!(
        h, CHECKSUM_ESPERADO,
        "\nEl checksum de las LUTs es {h:#018x}, se esperaba {CHECKSUM_ESPERADO:#018x}.\n\
         \n\
         Dos causas posibles, y conviene distinguirlas antes de tocar nada:\n\
         \n\
         1. Estás en una arquitectura nueva y la FPU no coincide. Eso invalida el\n\
            determinismo del proyecto y hay que resolverlo antes de seguir.\n\
         2. La descompilación de referencia cambió sus tablas. Entonces el valor\n\
            esperado se actualiza a conciencia, en un commit que diga cuál era el\n\
            anterior y qué versión de la referencia lo cambió.\n"
    );
}

/// Checksum de las LUTs, medido en x86-64 con las tablas de la referencia
/// (n64decomp/sm64, Refresh 16).
///
/// No es una constante mágica: es el resumen de 8192 valores de tabla y 66.049
/// evaluaciones de `atan2s`. Cambiarlo sin entender por qué cambió es desactivar el
/// test.
const CHECKSUM_ESPERADO: u64 = 0x0bdc_704c_91a2_50fd;
