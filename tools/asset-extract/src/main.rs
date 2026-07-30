//! Convierte los assets de la referencia en el blob binario propio de RM64.
//!
//! # Qué hace y qué deliberadamente no hace
//!
//! El código de referencia **interpreta** display lists del microcódigo F3D en
//! tiempo de ejecución: una máquina virtual con estado de matrices, combinadores de
//! textura y modos de render. Los ports de PC replican ese intérprete.
//!
//! RM64 no lo hace (ADR-009). Esta herramienta resuelve las display lists **en el
//! PC** y emite mallas indexadas con materiales ya resueltos, atlas en RGB565 y
//! animaciones descomprimidas a tabla plana. En el target no hay intérprete, y los
//! bugs de conversión se depuran aquí, con un debugger, en lugar de por UART.
//!
//! El formato es zero-copy: alineado a 4 bytes, con header de índices, pensado para
//! `bytemuck::from_bytes` sobre un slice mapeado — flash XIP en el ESP32, `mmap` en
//! PC y Pi. Si hubiera que deserializar en RAM, el presupuesto de memoria de
//! ARCHITECTURE.md §4.1 deja de cerrar.
//!
//! # Propiedad intelectual
//!
//! El blob se genera desde la ROM del usuario. **No se distribuye, no se commitea,
//! y `.gitignore` lo excluye explícitamente.** El repositorio contiene esta
//! herramienta, no su salida. El Definition of Done de M10 lo exige de forma
//! literal: "el repositorio no contiene assets derivados de la ROM".
//!
//! # Estado
//!
//! Pendiente de M4. El orden de trabajo, cuando llegue:
//!
//! 1. Geometría — resolver display lists a mallas indexadas de [`Vertex`].
//! 2. Colisión — tabla de triángulos con tipos de superficie, más la grilla espacial.
//! 3. Texturas — RGBA a RGB565, empaquetado en atlas por nivel.
//! 4. Animaciones — descomprimir las tablas de rotación indexadas a tabla plana.
//!
//! El punto 4 es el que más se subestima: son ~200 animaciones solo para Mario, con
//! rotaciones comprimidas por índices, y es más trabajo del que parece (riesgo
//! anotado en M4).

use rm64_assets::Vertex;

fn main() {
    let decomp = std::env::var("RM64_DECOMP").unwrap_or_else(|_| "../sm64".to_string());

    println!("asset-extract — pendiente de M4.");
    println!();
    println!("  referencia:        {decomp}");
    println!("  bytes por vértice: {}", core::mem::size_of::<Vertex>());
    println!();
    println!("Depende de M0 (esta herramienta) y M1 (el acceso XIP en el target).");
    println!("Hasta entonces no hay blob que generar: ver docs/OPEN-QUESTIONS.md.");
}
