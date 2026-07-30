//! Condición de aceptación de ADR-020: `libm::sqrtf` debe coincidir bit a bit con la
//! instrucción de FPU del hardware.
//!
//! **Este fichero es la puerta de ADR-020.** El ADR está en estado *Propuesta*, y su
//! texto dice: "Si algún caso diverge, esta ADR se marca rechazada y se vuelve a la
//! partición provisional". Un fallo aquí no es un bug que arreglar, es una decisión de
//! arquitectura que se revierte.
//!
//! # La hipótesis que se pone a prueba
//!
//! IEEE 754-2008 clasifica `sqrt` como operación **correctamente redondeada**: para cada
//! entrada existe un único resultado válido, y toda implementación conforme debe
//! producirlo. Eso la distingue de `sin`/`cos`/`exp`/`log`, que no tienen esa garantía y
//! por eso van por LUT extraída de la referencia (ADR-014).
//!
//! Si la hipótesis es correcta, `libm::sqrtf(x)` y `x.sqrt()` — que en el host compila a
//! la instrucción de FPU — dan bits idénticos para toda entrada finita no negativa. Esa
//! es la propiedad que permite meter `libm` en `rm64-math` sin perder determinismo entre
//! plataformas.
//!
//! # Qué se compara exactamente
//!
//! `x.sqrt()` es de `std::f32`, y en x86-64 baja a `sqrtss`, en aarch64 a `fsqrt`. Es
//! decir: el lado derecho de la comparación **es** la instrucción de hardware, no otra
//! implementación software. Correr este test en las tres arquitecturas es lo que cierra
//! la condición de ADR-020.
//!
//! # Dónde el estándar NO garantiza bits idénticos
//!
//! El payload de un `NaN` producido por `sqrt(negativo)` **no** está especificado por
//! IEEE754: la norma exige que el resultado sea NaN, no *qué* NaN. Comparar patrones de
//! bits ahí produciría un fallo espurio que no dice nada sobre la propiedad que interesa.
//! Por eso los casos de NaN se comprueban con `is_nan()` y los demás bit a bit, y la
//! distinción está documentada en cada aserción.

/// Compara los dos caminos para una entrada, con el criterio que corresponde a su clase.
///
/// Devuelve `Err` con un mensaje legible en lugar de entrar en pánico, para que el
/// llamante pueda acumular todos los fallos y reportarlos juntos. Un test que aborta en
/// el primer fallo de 10.000 casos esconde si el problema es un valor aislado o
/// sistemático, y esa diferencia es justo la que decide si ADR-020 se rechaza.
fn compare(x: f32) -> Result<(), String> {
    let hardware = x.sqrt();
    let software = libm::sqrtf(x);

    // IEEE754 no especifica el payload del NaN resultante. Se exige la clase, no los bits.
    if hardware.is_nan() || software.is_nan() {
        if hardware.is_nan() && software.is_nan() {
            return Ok(());
        }
        return Err(format!(
            "entrada {x:e} ({:#010x}): uno es NaN y el otro no — hw={hardware:e} ({:#010x}), \
             libm={software:e} ({:#010x})",
            x.to_bits(),
            hardware.to_bits(),
            software.to_bits()
        ));
    }

    if hardware.to_bits() != software.to_bits() {
        return Err(format!(
            "entrada {x:e} ({:#010x}): hw={hardware:e} ({:#010x}) != libm={software:e} ({:#010x})",
            x.to_bits(),
            hardware.to_bits(),
            software.to_bits()
        ));
    }

    Ok(())
}

/// Acumula fallos y falla una sola vez con el recuento completo.
fn assert_all(nombre: &str, valores: impl Iterator<Item = f32>) {
    let mut fallos = Vec::new();
    let mut total = 0usize;

    for x in valores {
        total += 1;
        if let Err(e) = compare(x) {
            // Se guardan solo los 20 primeros: si divergen 10.000, verlos todos no aporta
            // nada que no diga el recuento.
            if fallos.len() < 20 {
                fallos.push(e);
            }
        }
    }

    assert!(
        fallos.is_empty(),
        "\n\nADR-020 RECHAZADA por el caso `{nombre}`.\n\
         {} de {total} valores divergen entre `libm::sqrtf` y la instrucción de hardware.\n\n\
         Primeros fallos:\n{}\n\n\
         Consecuencia: `libm` NO puede entrar en rm64-math. Hay que volver a la partición\n\
         provisional `length_squared()` + `scaled_by_inv_len()`, marcar ADR-020 como\n\
         rechazada, y dejar constancia de qué arquitectura divergió.\n",
        fallos.len(),
        fallos.join("\n")
    );

    println!("  ok  {nombre} — {total} valores, diff cero");
}

/// PRNG determinista. xorshift64*, suficiente para muestrear y reproducible sin
/// dependencias.
///
/// Determinista a propósito: un test de conformidad que use una semilla distinta en cada
/// ejecución podría pasar en CI y fallar en local, y entonces no se sabría si la
/// divergencia es de la arquitectura o del azar.
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
}

/// Los ~10k valores aleatorios que pide ADR-020, en el rango de trabajo.
///
/// El rango no es arbitrario. En la referencia las posiciones están en unidades de miles
/// (un nivel mide decenas de miles de unidades a lo ancho), así que `length_squared()` de
/// un vector de posición llega a los millones y `sqrtf` recibe eso. Muestrear solo en
/// `[0, 1]` dejaría sin probar la zona donde la función se va a usar de verdad.
#[test]
fn diezmil_valores_en_el_rango_de_trabajo() {
    let mut rng = Rng(0x5EED_1234_5EED_1234);
    assert_all(
        "10k en rango de trabajo",
        (0..10_000).map(|_| {
            // Magnitudes de 1e-3 a 1e8, cubriendo desde velocidades pequeñas hasta
            // cuadrados de distancias grandes.
            let mantissa = f64::from(rng.next_u32()) / f64::from(u32::MAX);
            let exponent = (f64::from(rng.next_u32()) / f64::from(u32::MAX)) * 11.0 - 3.0;
            (mantissa * 10f64.powf(exponent)) as f32
        }),
    );
}

/// Barrido por el espacio completo de patrones de bits.
///
/// Complementa el test anterior: los valores "razonables" no ejercitan denormales, ni
/// exponentes extremos, ni los propios NaN e infinitos. Aquí se generan patrones de bits
/// crudos, que es la única forma de llegar a esas regiones.
#[test]
fn barrido_del_espacio_de_bits() {
    let mut rng = Rng(0xC0FF_EE00_C0FF_EE00);
    assert_all(
        "10k patrones de bits crudos",
        (0..10_000).map(|_| f32::from_bits(rng.next_u32())),
    );
}

/// Los casos límite que ADR-020 enumera explícitamente.
#[test]
fn casos_limite_enumerados_por_el_adr() {
    let mut casos: Vec<f32> = vec![
        0.0f32,
        -0.0f32,
        1.0f32,
        -1.0f32,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::EPSILON,
    ];

    // Denormales: el menor positivo, el mayor denormal, y algunos intermedios. Son la
    // región donde una implementación software descuidada pierde precisión.
    casos.push(f32::from_bits(1));
    casos.push(f32::from_bits(0x007F_FFFF));
    for i in 0..64u32 {
        casos.push(f32::from_bits(1 + i * 1024));
    }

    // Potencias de dos exactas: su raíz es exacta cuando el exponente es par, e irracional
    // cuando es impar. Los dos casos importan.
    for e in -60..=60i32 {
        casos.push(2f32.powi(e));
    }

    // Cuadrados perfectos representables, y los flotantes inmediatamente por debajo y por
    // encima. Es donde el redondeo decide entre dos resultados adyacentes, y el caso más
    // probable de divergencia si la hipótesis de ADR-020 fuera falsa.
    for n in 1..=200u32 {
        let sq = (n * n) as f32;
        casos.push(sq);
        casos.push(f32::from_bits(sq.to_bits() - 1));
        casos.push(f32::from_bits(sq.to_bits() + 1));
    }

    assert_all("casos límite del ADR", casos.into_iter());
}

/// Magnitudes tomadas del uso real de `vec3f_normalize` en la referencia.
///
/// ADR-020 pide "valores extraídos de un volcado real de `vec3f_normalize`". Ese volcado
/// **no existe todavía** — depende de instrumentar la referencia, que es el entregable
/// pendiente de M0.
///
/// Lo que se hace en su lugar es cubrir las magnitudes que esa función recibe por
/// construcción, deducidas de para qué se usa en la referencia:
///
/// - **normales de superficie**: componentes en `[-1, 1]`, así que `length_squared` ≈ 1
/// - **vectores de dirección de cámara**: distancias de cientos a miles de unidades
/// - **vectores de velocidad**: decenas de unidades por frame
/// - **el caso degenerado**: vector nulo, donde la referencia divide por cero a propósito
///
/// Cuando el volcado exista, este test se sustituye por los valores reales. Hasta
/// entonces cubre el dominio, no la distribución — y eso queda dicho en vez de
/// insinuar que ya está verificado contra la referencia.
#[test]
fn magnitudes_del_uso_real_de_normalize() {
    let mut casos = Vec::new();

    // length_squared de normales de superficie: alrededor de 1.
    for i in 0..500u32 {
        casos.push(0.9f32 + (i as f32) * 0.0004f32);
    }

    // length_squared de vectores de posición y cámara: (100..20000)^2.
    for i in 0..500u32 {
        let d = 100.0f32 + (i as f32) * 40.0f32;
        casos.push(d * d);
    }

    // length_squared de velocidades: (0..100)^2.
    for i in 0..200u32 {
        let v = (i as f32) * 0.5f32;
        casos.push(v * v);
    }

    // El caso degenerado que la referencia no protege: vector nulo.
    casos.push(0.0f32);

    assert_all("magnitudes del uso real", casos.into_iter());
}

/// Los cuatro checksums que el ESP32 tiene que reproducir en M1.
///
/// Es la mitad de la condición de ADR-020 que no se puede comprobar con `#[test]`: en el
/// target no existe el crate `test`. `rm64_math::conformance` vive en `no_std` para que lo
/// consuman los dos lados — este test y el binario de bring-up, que los vuelca por UART.
///
/// **Uno por categoría y no uno global**, porque un checksum agregado da un solo bit de
/// información. Para un test cuyo fallo tumbaría ADR-020 y con él toda la matemática
/// apoyada en `sqrtf`, "divergen los denormales" y "diverge algo" son sesiones de
/// depuración completamente distintas.
#[test]
fn los_checksums_de_sqrt_son_los_esperados() {
    let obtenidos = rm64_math::sqrt_checksums();

    for (i, cat) in rm64_math::SqrtCategory::ALL.iter().enumerate() {
        assert_eq!(
            obtenidos[i],
            CHECKSUMS_SQRT_X86_64[i],
            "\ncategoría `{}`: {:#018x}, se esperaba {:#018x}.\n\
             En x86-64 esto significa que cambió el conjunto de casos o la versión de\n\
             libm — no es divergencia de arquitectura. En Xtensa sí lo es, y ADR-020 cae.\n",
            cat.name(),
            obtenidos[i],
            CHECKSUMS_SQRT_X86_64[i]
        );
    }
}

/// Medidos en x86-64 con `libm` 0.2.16 y `force-soft-floats`, 1024 casos por categoría.
///
/// El orden es el de [`rm64_math::SqrtCategory::ALL`]: bits crudos, vecinos de cuadrados,
/// potencias de dos, rango de trabajo.
const CHECKSUMS_SQRT_X86_64: [u64; 4] = [
    0x194c_4cd3_5921_df4d,
    0x8f21_a10e_699e_b521,
    0xa7a9_4dcf_7e0a_62ff,
    0x5e6f_ccef_8257_298d,
];

/// La evidencia no debe volver a ser tautológica.
///
/// # El error que este test documenta
///
/// La primera versión de este fichero comparaba `libm::sqrtf` contra `f32::sqrt` **sin**
/// `force-soft-floats`. En x86-64, `libm::sqrtf` pasa por `select_implementation!` con
/// `use_arch: ... target_feature = "sse2"`, y `sse2` es baseline — así que bajaba a
/// `arch::x86::sqrtf`, que es `asm!("sqrtss")`.
///
/// Es decir: 21.998 valores con diff cero comparando **la instrucción consigo misma**. La
/// decisión de ADR-020 seguía siendo cierta (`sqrt` está correctamente redondeada), pero
/// la evidencia no la sostenía, y el ADR se aceptó condicionado a la evidencia.
///
/// Lo mismo pasaba en aarch64 vía `fsqrt`. En Xtensa **no** hay módulo de arquitectura en
/// `libm`, así que el target siempre tomó `generic::sqrt` — precisamente la ruta que el
/// test no ejercitaba.
///
/// # Qué comprueba, y qué no puede comprobar
///
/// Comprueba que las dos rutas coinciden en los casos donde una implementación software
/// descuidada divergiría: denormales y vecinos de cuadrados perfectos. Con
/// `force-soft-floats` activo eso es software contra hardware; sin él, sería trivial.
///
/// Lo que **no** puede comprobar desde aquí es que la feature siga activa: un test no
/// puede consultar las features resueltas de una dependencia. Eso lo verifica el CI con
/// `cargo tree -f "{f}"`, y es la guarda que impide que la unificación de features de
/// cargo reactive `arch` desde otro crate del grafo.
#[test]
fn la_ruta_software_coincide_con_la_fpu_en_los_casos_delicados() {
    // Denormales: la región donde una raíz software mal implementada pierde precisión.
    for i in 0..2048u32 {
        let x = f32::from_bits(1 + i * 512);
        compare(x).unwrap_or_else(|e| panic!("denormal divergente: {e}"));
    }

    // Vecinos inmediatos de cuadrados perfectos: donde el redondeo decide entre dos
    // resultados adyacentes.
    for n in 1..=512u32 {
        let sq = (n * n) as f32;
        for delta in [-1i32, 0, 1] {
            let bits = (sq.to_bits() as i64 + delta as i64) as u32;
            compare(f32::from_bits(bits))
                .unwrap_or_else(|e| panic!("vecino de cuadrado divergente: {e}"));
        }
    }
}

/// `sqrt(-0.0)` debe dar `-0.0`, con el signo preservado.
///
/// IEEE754 lo especifica explícitamente, y es el único caso de entrada negativa cuyo
/// resultado no es NaN. Se comprueba aparte porque `-0.0 == 0.0` es cierto en coma
/// flotante: sin mirar los bits, un resultado de `+0.0` pasaría inadvertido.
#[test]
fn la_raiz_de_menos_cero_conserva_el_signo() {
    let hw = (-0.0f32).sqrt();
    let sw = libm::sqrtf(-0.0f32);

    assert_eq!(
        hw.to_bits(),
        0x8000_0000,
        "hardware perdió el signo de -0.0"
    );
    assert_eq!(sw.to_bits(), 0x8000_0000, "libm perdió el signo de -0.0");
}

/// Una raíz negativa da NaN por los dos caminos.
///
/// Es el comportamiento del que depende la fidelidad en el caso degenerado:
/// `vec3f_normalize` de la referencia divide por `sqrtf(0)` sin protegerse, y la física
/// trata el infinito resultante. Si alguno de los dos caminos entrara en pánico en lugar
/// de producir NaN o infinito, `rm64-core` dejaría de cumplir "no puede fallar"
/// (CODING_GUIDELINES §6).
#[test]
fn las_entradas_negativas_dan_nan_por_ambos_caminos() {
    for x in [-1.0f32, -1e-30f32, -1e30f32, f32::NEG_INFINITY, -f32::MAX] {
        assert!((x).sqrt().is_nan(), "hardware no dio NaN para {x:e}");
        assert!(libm::sqrtf(x).is_nan(), "libm no dio NaN para {x:e}");
    }
}
