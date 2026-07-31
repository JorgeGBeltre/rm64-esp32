//! El conductor de flash para la partida guardada.
//!
//! # Aquí no se decide nada
//!
//! Toda la lógica —qué registro es el bueno, dónde va el siguiente, cuándo toca borrar— vive
//! en `rm64_core::save::journal` y está comprobada sobre un array en memoria. Este fichero
//! solo lee, borra y escribe bytes.
//!
//! Está partido así porque **esto es lo único que no se puede probar sin una placa delante**.
//! Cuanto menos decida, menos hay que probar a mano.
//!
//! # Dos cosas del hardware que condicionan el código
//!
//! **Borrar y escribir se ejecutan desde RAM.** No se puede leer instrucciones de la flash
//! mientras se le borra un sector; `esp-storage` lo resuelve marcando sus rutinas con
//! `#[link_section = ".rwtext"]`. Es suyo, no nuestro, pero explica por qué no hay que
//! llamarlas desde una interrupción ni desde el núcleo que esté renderizando.
//!
//! **Los búferes van alineados a palabra.** Un búfer desalineado hace que `esp-storage`
//! reserve cuatro kilobytes en la pila para copiar. Nuestro registro son sesenta y cuatro
//! bytes alineados a cuatro, así que se toma la ruta directa.

use embedded_storage::{ReadStorage, Storage};
use esp_hal::peripherals::FLASH;
use esp_storage::FlashStorage;
use rm64_core::save::journal::SECTOR_SIZE;
use rm64_core::save::store::SaveStorage;

/// Dónde vive la partida dentro de la flash.
///
/// # Por qué una dirección fija y no una tabla de particiones
///
/// La vía del ecosistema es declarar una partición de datos y leerla en arranque. Eso trae un
/// crate más y un fichero de configuración que hay que mantener sincronizado con el gestor de
/// arranque, y **no aporta nada mientras haya una sola región**.
///
/// La dirección va aquí, con nombre, y el día que haya tabla de particiones se sustituye por
/// su búsqueda sin tocar nada más.
///
/// **No se ha comprobado contra un mapa de flash real.** Es la primera cosa que hay que
/// verificar al enchufar la placa: si cae encima del binario, el juego se corrompe a sí mismo
/// al guardar.
pub const SAVE_SECTOR_ADDR: u32 = 0x0090_0000;

/// La flash de la placa, mirando solo al sector de la partida.
///
/// Toma el periférico, así que **solo puede existir una**: es lo que impide que dos partes del
/// juego escriban en la flash a la vez, que en NOR no es «se pisan» sino «se corrompe el
/// sector».
pub struct FlashSave<'d> {
    flash: FlashStorage<'d>,
}

impl<'d> FlashSave<'d> {
    /// Toma la flash.
    ///
    /// # Panics
    ///
    /// El propio `esp-storage` entra en pánico si se le pide dos veces.
    #[must_use]
    pub fn new(flash: FLASH<'d>) -> Self {
        Self {
            flash: FlashStorage::new(flash),
        }
    }
}

/// Un búfer del tamaño de un sector, alineado a palabra.
///
/// La alineación **no es cosmética**: sin ella `esp-storage` copia a un búfer temporal de
/// cuatro kilobytes en la pila, que es justo lo que no hay.
#[repr(align(4))]
struct SectorBuf([u8; SECTOR_SIZE]);

impl SaveStorage for FlashSave<'_> {
    type Error = esp_storage::FlashStorageError;

    fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        let mut buf = SectorBuf([0; SECTOR_SIZE]);
        self.flash.read(SAVE_SECTOR_ADDR, &mut buf.0)?;
        out.copy_from_slice(&buf.0);
        Ok(())
    }

    fn erase_sector(&mut self) -> Result<(), Self::Error> {
        // `Storage::write` de esp-storage ya borra el sector que toca antes de escribir, así
        // que borrar «a mano» es escribir un sector de unos. Es lo que deja el hardware al
        // borrar, así que el resultado es el mismo y no hace falta bajar a la API cruda.
        let buf = SectorBuf([0xFF; SECTOR_SIZE]);
        self.flash.write(SAVE_SECTOR_ADDR, &buf.0)
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Self::Error> {
        // Un registro entra alineado porque su tamaño es múltiplo de cuatro y el
        // desplazamiento también, por construcción del cuaderno.
        let mut buf = [0_u8; 64];
        let n = bytes.len().min(buf.len());
        buf[..n].copy_from_slice(&bytes[..n]);

        self.flash
            .write(SAVE_SECTOR_ADDR + offset as u32, &buf[..n])
    }
}
