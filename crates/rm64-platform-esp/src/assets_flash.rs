//! El blob de recursos, incrustado en el firmware y leído desde la flash mapeada.
//!
//! `build.rs` copia `target/assets.bin` a `OUT_DIR`; aquí se incrusta con `include_bytes!`,
//! que lo coloca en `.rodata`. El script de enlazado de esp-hal manda `.rodata` a `drom_seg`
//! (`REGION_ALIAS("RODATA", drom_seg)`), o sea al espacio de datos externo que el gestor de
//! arranque mapea sobre la flash en `0x3C00_0000`. Leerlo es leer la flash por la caché de
//! datos: cero copias, cero RAM, que es justo lo que `AssetArchive` supone.
//!
//! # Por qué no va en una partición propia
//!
//! Ver el bloque correspondiente de `partitions.csv`. Resumido: acabaría en la misma flash
//! leída por la misma caché, pero por un camino que exige programar la MMU a mano.

/// Envoltorio cuyo único cometido es forzar la alineación a cuatro del blob.
///
/// # Por qué existe
///
/// `include_bytes!` produce un `&[u8; N]` **alineado a uno**. `AssetArchive::parse` lee la
/// cabecera con `bytemuck::try_from_bytes` sobre un `#[repr(C, align(4))]`, y bytemuck
/// rechaza un puntero desalineado. No entra en pánico: devuelve `Err`, que `parse` convierte
/// en `None`, y a partir de ahí no se dibuja nada y no hay ningún mensaje que lo explique.
///
/// El parámetro es `?Sized` para que `&Alineado<[u8; N]>` se convierta solo a
/// `&Alineado<[u8]>` y el tamaño del blob no tenga que aparecer escrito en ningún sitio.
#[repr(C, align(4))]
struct Alineado<T: ?Sized>(T);

static BLOB: &Alineado<[u8]> = &Alineado(*include_bytes!(concat!(env!("OUT_DIR"), "/assets.bin")));

/// Los bytes del blob, ya alineados, listos para `AssetArchive::parse`.
#[must_use]
pub fn bytes() -> &'static [u8] {
    &BLOB.0
}

/// El blob ya analizado, o `None` si la cabecera no cuadra.
///
/// Devolver `Option` en vez de entrar en pánico es deliberado: sin recursos el juego sigue
/// arrancando y dibujando la geometría de colisión, que es un estado degradado útil para
/// diagnosticar. Quien llame **tiene que** decir en voz alta que fue `None`.
#[must_use]
pub fn archivo() -> Option<rm64_assets::AssetArchive<'static>> {
    rm64_assets::AssetArchive::parse(bytes())
}
