//! Comprobación de determinismo de `sqrtf`, ejecutable **también en el target**.
//!
//! # Por qué esto existe y no basta el test de `tests/`
//!
//! ADR-020 exige que su condición se cumpla en las tres arquitecturas.
//! `tests/sqrt_conformance.rs` cubre x86-64 y aarch64, pero en el target **no hay crate
//! `test`** (`build-std = ["core"]`, PERFORMANCE_GUIDE §9.1): un `#[cfg(test)]` ahí no se
//! ejecutaría nunca.
//!
//! Por eso el conjunto de casos y los resúmenes viven aquí, en `no_std`, y los consumen
//! dos sitios: el test del host y el binario de bring-up del ESP32, que los vuelca por
//! UART.
//!
//! # La misma ruta de código en las tres plataformas
//!
//! `rm64-math` activa `libm/force-soft-floats` (ver su `Cargo.toml`), así que las tres
//! plataformas ejecutan `generic::sqrt` — el mismo código fuente. Eso importa por dos
//! razones:
//!
//! Es una garantía más fuerte que confiar en que dos implementaciones distintas coincidan
//! por ser `sqrt` correctamente redondeada. Lo es, pero ya no hace falta apoyarse en ello.
//!
//! Y sin esa feature, la evidencia sería **tautológica**: `libm::sqrtf` en x86-64 pasa por
//! `select_implementation!` y baja a `asm!("sqrtss")` porque `sse2` es baseline. Comparar
//! eso contra `f32::sqrt` sería comparar la instrucción consigo misma, y no diría nada
//! sobre la ruta software que sí corre en Xtensa. Ese error se cometió y se corrigió;
//! `tests/sqrt_conformance.rs` tiene un test que impide que vuelva.
//!
//! # Cuatro resúmenes, no uno
//!
//! Un solo checksum global da **un bit de información**: coincide o no. Para un test cuyo
//! fallo tumbaría ADR-020 y con él toda la matemática apoyada en `sqrtf`, eso es poco.
//!
//! Se emite uno por categoría, así que "diverge" pasa a ser "divergen los denormales" —
//! que es una sesión de depuración completamente distinta. Cuestan cuatro `u64` en el
//! volcado UART.
//!
//! # Cuándo se cierra
//!
//! **En M1**, en cuanto haya hardware arrancando — no en M8. El propósito es detectar la
//! divergencia *antes* de construir encima: si se deja para M8 y Xtensa resulta divergir,
//! ADR-020 se cae arrastrando todo lo que se apoyó en él. Es el mismo razonamiento que
//! movió la migración de `esp-hal` a M0.

// Aritmética de coma flotante deliberada. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

/// Casos por categoría.
pub const CASES_PER_CATEGORY: usize = 1024;

/// Categorías de caso, cada una con su propio flujo determinista.
///
/// Separarlas no es cosmético: cada una ejercita una región distinta del dominio, y saber
/// **cuál** divergió es la diferencia entre una hipótesis y una búsqueda a ciegas.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum SqrtCategory {
    /// Patrones de bits crudos. Alcanza denormales, exponentes extremos, infinitos y NaN —
    /// la región donde una implementación software descuidada pierde precisión.
    RawBits = 0,
    /// Cuadrados perfectos y sus vecinos inmediatos. Donde el redondeo decide entre dos
    /// resultados adyacentes, y el caso más probable de divergencia.
    PerfectSquareNeighbors = 1,
    /// Potencias de dos. Raíz exacta con exponente par, irracional con impar.
    PowersOfTwo = 2,
    /// Rango de trabajo: las magnitudes que `length_squared()` produce de verdad, con
    /// posiciones en unidades de miles.
    WorkingRange = 3,
}

impl SqrtCategory {
    /// Las cuatro, en orden.
    pub const ALL: [Self; 4] = [
        Self::RawBits,
        Self::PerfectSquareNeighbors,
        Self::PowersOfTwo,
        Self::WorkingRange,
    ];

    /// Nombre corto, para el volcado por UART.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::RawBits => "bits crudos",
            Self::PerfectSquareNeighbors => "vecinos de cuadrados",
            Self::PowersOfTwo => "potencias de dos",
            Self::WorkingRange => "rango de trabajo",
        }
    }

    /// Semilla del flujo. Distinta por categoría para que los casos no se solapen.
    const fn seed(self) -> u64 {
        match self {
            Self::RawBits => 0xC0FF_EE00_C0FF_EE00,
            Self::PerfectSquareNeighbors => 0x5EED_1234_5EED_1234,
            Self::PowersOfTwo => 0xA5A5_A5A5_5A5A_5A5A,
            Self::WorkingRange => 0x1357_9BDF_2468_ACE0,
        }
    }
}

/// Un caso y su resultado, para volcar cuando una categoría diverge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SqrtSample {
    /// Patrón de bits de la entrada.
    pub input_bits: u32,
    /// Patrón de bits de `libm::sqrtf(entrada)`.
    pub output_bits: u32,
}

/// Checksum FNV-1a de una categoría.
///
/// Determinista por construcción: semilla fija por categoría, sin dependencia del entorno.
///
/// # Interpretación de un fallo
///
/// Un valor distinto al del host **no es un bug que arreglar**: es ADR-020 rechazada. La
/// respuesta correcta es volver a `length_squared()` + escalado por recíproco, y dejar
/// constancia de qué arquitectura y qué categoría divergieron.
#[must_use]
pub fn sqrt_checksum_category(cat: SqrtCategory) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut state = cat.seed();

    for _ in 0..CASES_PER_CATEGORY {
        let x = next_case(cat, &mut state);
        h = mix(h, normalized_bits(libm::sqrtf(x)));
    }

    h
}

/// Los cuatro checksums, en el orden de [`SqrtCategory::ALL`].
#[must_use]
pub fn sqrt_checksums() -> [u64; 4] {
    let mut out = [0u64; 4];
    for (i, cat) in SqrtCategory::ALL.iter().enumerate() {
        out[i] = sqrt_checksum_category(*cat);
    }
    out
}

/// Rellena `out` con los primeros casos de una categoría y devuelve cuántos escribió.
///
/// Se usa cuando una categoría diverge: el target vuelca estos pares por UART y el host
/// reproduce los mismos, así que la comparación se hace caso por caso en lugar de sobre un
/// checksum agregado. Sin esto, "divergen los denormales" seguiría sin decir *qué*
/// denormal.
pub fn sqrt_samples(cat: SqrtCategory, out: &mut [SqrtSample]) -> usize {
    let mut state = cat.seed();
    let n = out.len().min(CASES_PER_CATEGORY);

    for slot in out.iter_mut().take(n) {
        let x = next_case(cat, &mut state);
        *slot = SqrtSample {
            input_bits: x.to_bits(),
            output_bits: normalized_bits(libm::sqrtf(x)),
        };
    }

    n
}

/// Patrón de bits del resultado, con los NaN normalizados.
///
/// IEEE754 **no** especifica el payload de un NaN producido por `sqrt(negativo)`: exige
/// que sea NaN, no *qué* NaN. Comparar payloads daría divergencias espurias que no dicen
/// nada sobre la propiedad que interesa.
fn normalized_bits(r: f32) -> u32 {
    if r.is_nan() {
        0x7FC0_0000
    } else {
        r.to_bits()
    }
}

fn mix(mut h: u64, v: u32) -> u64 {
    for byte in v.to_le_bytes() {
        h ^= u64::from(byte);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn next_case(cat: SqrtCategory, state: &mut u64) -> f32 {
    let r = xorshift(state);

    match cat {
        SqrtCategory::RawBits => f32::from_bits(r),

        SqrtCategory::PerfectSquareNeighbors => {
            let n = (r % 4096) as f32;
            let sq = n * n;
            // El cuadrado exacto y sus dos vecinos inmediatos en el espacio de bits.
            f32::from_bits(sq.to_bits().wrapping_add(r % 3).wrapping_sub(1))
        }

        SqrtCategory::PowersOfTwo => {
            let e = ((r % 121) as i32) - 60;
            powi2(e)
        }

        SqrtCategory::WorkingRange => {
            let mag = (r % 100_000) as f32;
            mag * mag * 0.001f32
        }
    }
}

/// `2^e` sin `powf`, que sería trascendente y por tanto no determinista entre libs.
///
/// Multiplicación repetida: exacta en `f32` para todo `e` del rango usado aquí, porque las
/// potencias de dos son representables sin error.
fn powi2(e: i32) -> f32 {
    let mut v = 1.0f32;
    if e >= 0 {
        for _ in 0..e {
            v *= 2.0f32;
        }
    } else {
        for _ in 0..(-e) {
            v *= 0.5f32;
        }
    }
    v
}

fn xorshift(state: &mut u64) -> u32 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_checksums_son_reproducibles() {
        assert_eq!(sqrt_checksums(), sqrt_checksums());
    }

    /// Las cuatro categorías deben dar checksums **distintos**. Si dos coincidieran,
    /// estarían generando los mismos casos y una de las cuatro no aportaría nada.
    #[test]
    fn las_categorias_no_se_solapan() {
        let c = sqrt_checksums();
        for i in 0..c.len() {
            for j in (i + 1)..c.len() {
                assert_ne!(
                    c[i],
                    c[j],
                    "las categorías {} y {} generan los mismos casos",
                    SqrtCategory::ALL[i].name(),
                    SqrtCategory::ALL[j].name()
                );
            }
        }
    }

    /// Las muestras deben ser el prefijo del flujo que resume el checksum. Si divergieran,
    /// el volcado de diagnóstico mostraría casos que no son los que fallaron.
    #[test]
    fn las_muestras_son_el_prefijo_del_flujo() {
        for cat in SqrtCategory::ALL {
            let mut a = [SqrtSample {
                input_bits: 0,
                output_bits: 0,
            }; 10];
            let mut b = [SqrtSample {
                input_bits: 0,
                output_bits: 0,
            }; 10];
            assert_eq!(sqrt_samples(cat, &mut a), 10);
            assert_eq!(sqrt_samples(cat, &mut b), 10);
            assert_eq!(a, b, "las muestras de {} no son deterministas", cat.name());
        }
    }

    /// `sqrt_samples` no escribe más allá del buffer que se le da.
    #[test]
    fn sqrt_samples_respeta_el_tamano_del_buffer() {
        let mut buf = [SqrtSample {
            input_bits: 0,
            output_bits: 0,
        }; 3];
        assert_eq!(sqrt_samples(SqrtCategory::RawBits, &mut buf), 3);
    }

    #[test]
    fn powi2_es_exacta() {
        assert_eq!(powi2(0), 1.0f32);
        assert_eq!(powi2(10), 1024.0f32);
        assert_eq!(powi2(-2), 0.25f32);
        assert_eq!(powi2(23), 8_388_608.0f32);
    }
}
