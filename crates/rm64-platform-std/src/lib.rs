//! Plataforma PC y Raspberry Pi.
//!
//! **No es un port secundario: es el entorno donde se valida la corrección.**
//! El ESP32 recibe código ya correcto y aporta lo que estas plataformas no pueden —
//! el número de rendimiento real (ADR-001).
//!
//! El reparto de responsabilidades es asimétrico y conviene tenerlo presente:
//!
//! | | PC / Pi | ESP32-S3 |
//! |---|---|---|
//! | Corrección del rasterizador | **se establece aquí** | se hereda |
//! | Número de rendimiento | no significa nada | **se mide allí** |
//!
//! Optimizar aquí es tiempo perdido dos veces: no ayuda en el target y distorsiona
//! las mediciones que sí importan (PERFORMANCE_GUIDE.md §6).
//!
//! # Nota histórica: la raíz cuadrada ya no vive aquí
//!
//! Una versión previa de este módulo exponía `inv_length` y `normalize`, porque
//! `rm64-math` no podía calcular raíces: `f32::sqrt` es de `std`, no de `core`, y ese
//! crate no dependía de nada.
//!
//! **ADR-020 lo revirtió.** `Vec3f::normalize()` vive ahora donde le corresponde —
//! en `rm64-math`, que es matemática pura — apoyándose en `libm::sqrtf`. Resolverlo en
//! la frontera de plataforma es una de las alternativas que el ADR rechaza
//! explícitamente, entre otras razones porque obligaba a duplicar la raíz en las tres
//! capas de plataforma.
//!
//! La nota se queda porque el código que se ha ido es más difícil de recordar que el
//! que sigue estando, y alguien podría volver a añadirlo creyendo que falta.
//!
//! # Quién conduce el bucle
//!
//! Esta capa. ADR-021 lo fija: ni `rm64-core` ni `rm64-render` se conocen, así que es la
//! plataforma la que llama a `core.update()`, obtiene el `&DrawList` y se lo pasa al
//! `Renderer`. Es coherente con ARCHITECTURE §3 regla 3 — las plataformas dependen de
//! todo, nunca al revés.

#![warn(missing_docs)]

pub mod bench;
pub mod escenas;
pub mod pantalla;
pub mod replay;
pub mod runner;
pub mod save_disk;
pub mod trace;

pub use escenas::{Escena, ESCENAS, SECUENCIAS};
pub use pantalla::Pantalla;
pub use replay::{ReplayError, ReplayInput};
pub use runner::{HostRunner, FRAME_RATE_HZ};
pub use save_disk::DiskFlash;
pub use trace::{trace_to_bytes, TraceWriter};
