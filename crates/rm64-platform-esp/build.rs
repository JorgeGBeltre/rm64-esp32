//! Incrusta `assets.bin` en el firmware, para que acabe en `.rodata` y con ello en la
//! flash mapeada (XIP) que el gestor de arranque expone en `0x3C00_0000`.
//!
//! No transforma nada: lee el blob que produce `asset-extract`, lo valida y lo copia a
//! `OUT_DIR`. Todo el trabajo de extracción ocurre en el PC, en `tools/asset-extract`.
//!
//! # Por qué falla la compilación si el blob no está
//!
//! La alternativa —incrustar un blob vacío— sale mucho peor. `AssetArchive::parse` no
//! entra en pánico ante un blob inválido: devuelve `None`, y a partir de ahí todos los
//! accesos devuelven `None` también. El síntoma en la placa es una pantalla negra sin una
//! sola línea que explique por qué, a mil kilómetros de la causa. Es preferible un error
//! de compilación que diga el comando exacto que falta.

use std::{env, fs, path::PathBuf};

/// Firma que abre el blob. Tiene que coincidir con `rm64_assets::BLOB_MAGIC`.
///
/// Se repite aquí a propósito: un `build.rs` no puede depender de la crate que compila,
/// y duplicar ocho bytes es más barato que una crate compartida solo para esto.
const MAGIA: &[u8; 8] = b"RM64BLOB";

fn main() {
    println!("cargo:rerun-if-env-changed=RM64_ASSETS_BIN");

    let manifiesto = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ruta = env::var("RM64_ASSETS_BIN").map_or_else(
        |_| {
            manifiesto
                .join("..")
                .join("..")
                .join("target")
                .join("assets.bin")
        },
        PathBuf::from,
    );
    println!("cargo:rerun-if-changed={}", ruta.display());

    let bytes = match fs::read(&ruta) {
        Ok(b) => b,
        Err(e) => panic!(
            "no se pudo leer el blob de recursos en {} ({e}).\n\
             Genéralo con:  cargo run -p asset-extract\n\
             O apunta RM64_ASSETS_BIN a otra ruta.",
            ruta.display()
        ),
    };

    // Las dos comprobaciones que separan «el fichero está» de «el fichero sirve».
    assert!(
        bytes.get(..8) == Some(&MAGIA[..]),
        "{} no empieza por RM64BLOB: no es un blob de recursos, o está truncado",
        ruta.display()
    );
    // `AssetArchive` lee la cabecera con `bytemuck` sobre tipos `align(4)`. Un tamaño que no
    // es múltiplo de cuatro delata un blob cortado, y los offsets de dentro dejarían de caer
    // en frontera de palabra.
    assert!(
        bytes.len() % 4 == 0,
        "{} mide {} bytes, que no es múltiplo de 4: el blob está truncado",
        ruta.display(),
        bytes.len()
    );

    let destino = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("assets.bin");
    fs::write(&destino, &bytes).expect("no se pudo escribir el blob en OUT_DIR");
}
