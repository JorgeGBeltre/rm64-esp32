//! Aritmética de RM64.
//!
//! Este crate está en la base del grafo de dependencias (ARCHITECTURE.md §3, regla 4).
//! Su única dependencia es `libm`, y **solo para `sqrtf`** (ADR-020).
//!
//! # La línea que separa `sqrt` de la trigonometría
//!
//! No es una excepción arbitraria. IEEE 754 clasifica `sqrt` como operación
//! **correctamente redondeada**: para cada entrada existe un único resultado válido, y
//! toda implementación conforme debe producirlo. Por eso `libm::sqrtf` y la instrucción
//! de FPU dan los mismos bits, y por eso usarla no cuesta determinismo.
//!
//! `sin`, `cos`, `exp` y `log` **no** tienen esa garantía: cada biblioteca elige su propia
//! aproximación y dos implementaciones devuelven bits distintos para el mismo argumento.
//! De ahí que la trigonometría vaya por LUT extraída de la referencia y no por `libm`.
//!
//! El listón para añadir otra función de `libm` es ese: corrección de redondeo garantizada
//! por el estándar. Cualquier otra requiere un ADR nuevo.
//!
//! La afirmación está verificada y no asumida: `tests/sqrt_conformance.rs` compara los dos
//! caminos sobre 21.998 valores, incluidos denormales, potencias de dos y los vecinos
//! inmediatos de 200 cuadrados perfectos.
//!
//! # Qué hay aquí y por qué es delicado
//!
//! Todo lo de este crate participa en la fidelidad numérica, que es el objetivo
//! número uno del proyecto (MASTER_ROADMAP §1.2). Concretamente:
//!
//! - Los **ángulos son enteros `s16`** donde `0x10000` = 360°, con wraparound
//!   aritmético gratuito. Nunca radianes, nunca grados, nunca `f32` (ADR-014).
//! - La **trigonometría es solo por LUT**, y las LUTs se **extraen** de la
//!   referencia en build time. No se generan con `sin()`: un único valor distinto
//!   garantiza divergencia en los golden traces.
//! - **Sin `f64` en ninguna parte.** El Xtensa LX7 tiene FPU de precisión simple;
//!   cualquier `f64` cae a soft-float y destruye el presupuesto de frame. Además
//!   produciría en PC resultados distintos a los del target, invalidando la
//!   cadena de validación de CODING_GUIDELINES §7.
//! - **El orden de las operaciones se preserva** respecto a la referencia aunque
//!   una forma alternativa parezca más limpia. En IEEE754, `(a * b) + c` y
//!   `a * (b + c)` no son la misma cosa.
//!
//! # Nota sobre `clippy::float_arithmetic`
//!
//! El lint está activo a propósito y este crate lo silencia por módulo, nunca
//! globalmente. Cada `#[allow]` lleva el motivo al lado.

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod angle;
pub mod conformance;
mod mat;
pub mod screen;
mod vec;

pub use angle::{atan2s, coss, sins, Angle};
pub use conformance::{sqrt_checksums, SqrtCategory, SqrtSample, CASES_PER_CATEGORY};
pub use mat::Mat4;
pub use screen::Viewport;
pub use vec::{Vec3f, Vec3s};

/// Tablas extraídas de la referencia por `build.rs`.
///
/// Privado a propósito: el acceso pasa por [`sins`], [`coss`] y [`atan2s`], que
/// son las que reproducen la semántica de indexado exacta. Exponer las tablas
/// invitaría a indexarlas a mano y a perder el solapamiento seno/coseno.
mod tables {
    include!(concat!(env!("OUT_DIR"), "/trig_tables.rs"));
}
