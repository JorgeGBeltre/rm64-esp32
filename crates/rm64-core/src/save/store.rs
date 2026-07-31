//! Guardar y cargar la partida sobre un sector de flash.
//!
//! # La decisión está aquí y el hardware fuera
//!
//! Toda la lógica —qué registro es el bueno, dónde va el siguiente, cuándo hay que borrar—
//! vive en [`super::journal`] y se comprueba sobre un array en memoria. Lo único que queda
//! fuera es leer, borrar y escribir bytes, que es lo que hace falta un ESP32 para probar.
//!
//! Está partido así **a propósito**: sin placa delante, lo único honesto es que la parte que
//! no se puede probar sea lo más pequeña posible y no tome ninguna decisión.
//!
//! # Lo que el conductor promete
//!
//! Que borrar deja el sector a unos y que escribir solo pasa bits de uno a cero. Son las dos
//! propiedades de la flash NOR de las que depende el cuaderno; una implementación que no las
//! cumpla —una en RAM, por ejemplo— hay que escribirla para que las cumpla.

use super::journal::{self, WritePlan, RECORD_SIZE, SECTOR_SIZE};
use super::SaveFile;

/// Lo que la capa de plataforma tiene que saber hacer.
pub trait SaveStorage {
    /// El error que dé el hardware.
    type Error;

    /// Lee el sector entero.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error>;

    /// Borra el sector: lo deja todo a unos.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn erase_sector(&mut self) -> Result<(), Self::Error>;

    /// Escribe bytes en un desplazamiento del sector.
    ///
    /// Solo se llama sobre zonas recién borradas.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// Qué pasó al guardar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveReport {
    /// Se escribió al lado del anterior, sin borrar nada.
    Appended {
        /// En qué registro del sector quedó.
        slot: usize,
    },
    /// Hubo que borrar el sector antes.
    ///
    /// Es el único caso en el que la partida vieja se pierde antes de que la nueva esté. Uno
    /// de cada sesenta y cuatro guardados.
    Rewrote,
}

/// Carga la partida guardada.
///
/// Devuelve `None` si no hay ninguna válida, que es lo que pasa la primera vez y también si el
/// sector está corrupto entero. **No inventa una partida vacía**: quien llama decide si eso es
/// una partida nueva o un error que enseñar.
///
/// # Errors
///
/// Lo que devuelva el hardware al leer.
pub fn load<S: SaveStorage>(store: &mut S) -> Result<Option<SaveFile>, S::Error> {
    let mut sector = [journal::ERASED; SECTOR_SIZE];
    store.read_sector(&mut sector)?;
    Ok(journal::find_latest(&sector))
}

/// Guarda la partida.
///
/// # El borrado va justo antes de escribir, no antes de decidir
///
/// Se lee, se decide, y solo si hace falta se borra. Adelantar el borrado —«por si acaso»—
/// destruiría la partida buena en los sesenta y tres casos de cada sesenta y cuatro en los que
/// no hacía falta.
///
/// # Errors
///
/// Lo que devuelva el hardware.
pub fn save<S: SaveStorage>(store: &mut S, file: &SaveFile) -> Result<SaveReport, S::Error> {
    let mut sector = [journal::ERASED; SECTOR_SIZE];
    store.read_sector(&mut sector)?;

    // La generación se saca del sector ANTES de tocar nada: si se leyera después del borrado,
    // la cuenta se habría ido con él y el registro nuevo empataría con los supervivientes.
    let bytes = journal::encode(file, journal::next_seq(&sector));

    match journal::plan_write(&sector) {
        WritePlan::Append { offset } => {
            store.write(offset, &bytes)?;
            Ok(SaveReport::Appended {
                slot: offset / RECORD_SIZE,
            })
        }
        WritePlan::EraseFirst => {
            store.erase_sector()?;
            store.write(0, &bytes)?;
            Ok(SaveReport::Rewrote)
        }
    }
}

/// Una flash de mentira para las pruebas de todo el módulo `save`.
///
/// **Vive aquí y no dentro de un `mod tests`** porque las pruebas de [`super::session`]
/// necesitan exactamente la misma: dos copias se separarían con el tiempo, y la que se quedara
/// atrás dejaría pasar código que en la placa no funciona.
#[cfg(test)]
pub(crate) mod prueba {
    use super::{journal, SaveStorage, SECTOR_SIZE};

    /// Una flash de mentira que cumple las dos promesas de la de verdad.
    ///
    /// **Escribir solo baja bits**, como el hardware. Una que sobrescribiera sin más dejaría
    /// pasar código que en la placa no funcionaría.
    pub(crate) struct FlashFalsa {
        sector: [u8; SECTOR_SIZE],
        /// Cuántas veces se ha borrado. Es lo que se quiere mantener bajo.
        borrados: u32,
        /// Cuántas veces se ha escrito un registro.
        escrituras: u32,
        /// Si la próxima escritura debe cortarse a la mitad.
        cortar_en: Option<usize>,
    }

    impl FlashFalsa {
        pub(crate) fn new() -> Self {
            Self {
                sector: [journal::ERASED; SECTOR_SIZE],
                borrados: 0,
                escrituras: 0,
                cortar_en: None,
            }
        }

        /// Cuántos borrados de sector lleva. Es el número que el cuaderno existe para bajar.
        pub(crate) const fn borrados(&self) -> u32 {
            self.borrados
        }

        /// Cuántos registros se han escrito.
        pub(crate) const fn escrituras(&self) -> u32 {
            self.escrituras
        }

        /// Corta la próxima escritura tras `n` bytes, como un corte de corriente.
        pub(crate) const fn cortar_en(&mut self, n: usize) {
            self.cortar_en = Some(n);
        }
    }

    impl SaveStorage for FlashFalsa {
        type Error = ();

        fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), ()> {
            out.copy_from_slice(&self.sector);
            Ok(())
        }

        fn erase_sector(&mut self) -> Result<(), ()> {
            self.sector = [journal::ERASED; SECTOR_SIZE];
            self.borrados += 1;
            Ok(())
        }

        fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), ()> {
            self.escrituras += 1;
            let hasta = self.cortar_en.take().unwrap_or(bytes.len());
            for (i, &b) in bytes.iter().take(hasta).enumerate() {
                // La flash solo baja bits.
                self.sector[offset + i] &= b;
            }
            if hasta < bytes.len() {
                return Err(());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::prueba::FlashFalsa;
    use super::*;

    /// **Una partida guardada se vuelve a cargar igual.**
    #[test]
    fn una_partida_guardada_se_carga_igual() {
        let mut flash = FlashFalsa::new();

        let mut partida = SaveFile::new();
        partida.collect_star(2, 3);
        partida.course_coin_scores[2] = 55;

        assert_eq!(
            save(&mut flash, &partida).expect("guarda"),
            SaveReport::Appended { slot: 0 }
        );

        let cargada = load(&mut flash).expect("lee").expect("hay partida");
        assert_eq!(cargada, partida);
    }

    /// **Sin nada guardado no se inventa una partida.**
    #[test]
    fn sin_nada_guardado_no_hay_partida() {
        let mut flash = FlashFalsa::new();
        assert_eq!(load(&mut flash).expect("lee"), None);
    }

    /// **Sesenta y cuatro guardados y un solo borrado.**
    ///
    /// Es el número que justifica todo el cuaderno: sobrescribir en el sitio daría sesenta y
    /// cinco borrados en vez de uno.
    #[test]
    fn sesenta_y_cuatro_guardados_y_un_borrado() {
        let mut flash = FlashFalsa::new();
        let mut partida = SaveFile::new();

        for i in 0..journal::RECORDS_PER_SECTOR {
            partida.course_coin_scores[0] = i as u8;
            let r = save(&mut flash, &partida).expect("guarda");
            assert_eq!(r, SaveReport::Appended { slot: i });
        }

        assert_eq!(flash.borrados(), 0, "todavía ninguno");

        // El sesenta y cinco sí borra.
        partida.course_coin_scores[0] = 99;
        assert_eq!(
            save(&mut flash, &partida).expect("guarda"),
            SaveReport::Rewrote
        );
        assert_eq!(flash.borrados(), 1);

        // Y la partida sigue ahí.
        let cargada = load(&mut flash).expect("lee").expect("hay partida");
        assert_eq!(cargada.course_coin_scores[0], 99);
    }

    /// **Un guardado cortado a la mitad deja la partida anterior intacta.**
    ///
    /// Es la prueba que justifica el diseño entero.
    #[test]
    fn un_guardado_cortado_deja_la_anterior() {
        let mut flash = FlashFalsa::new();

        let mut buena = SaveFile::new();
        buena.collect_star(0, 0);
        save(&mut flash, &buena).expect("guarda");

        // Y ahora se va la corriente a mitad de escribir la siguiente.
        let mut siguiente = buena;
        siguiente.collect_star(1, 0);
        flash.cortar_en(20);
        assert!(save(&mut flash, &siguiente).is_err(), "se cortó");

        let cargada = load(&mut flash).expect("lee").expect("queda la buena");
        assert_eq!(cargada, buena, "la de antes, entera");
    }

    /// **Guardar no borra si no hace falta.**
    ///
    /// Adelantar el borrado destruiría la partida buena en los sesenta y tres casos de cada
    /// sesenta y cuatro en los que no hacía falta.
    #[test]
    fn guardar_no_borra_si_no_hace_falta() {
        let mut flash = FlashFalsa::new();
        let partida = SaveFile::new();

        for _ in 0..10 {
            save(&mut flash, &partida).expect("guarda");
        }

        assert_eq!(flash.borrados(), 0);
    }

    /// **Tras borrar, el cuaderno vuelve a llenarse desde el principio.**
    #[test]
    fn tras_borrar_se_vuelve_a_empezar() {
        let mut flash = FlashFalsa::new();
        let mut partida = SaveFile::new();

        for i in 0..=journal::RECORDS_PER_SECTOR {
            partida.course_coin_scores[0] = i as u8;
            save(&mut flash, &partida).expect("guarda");
        }

        // El siguiente vuelve a ser un añadido, en la ranura uno.
        partida.course_coin_scores[0] = 7;
        assert_eq!(
            save(&mut flash, &partida).expect("guarda"),
            SaveReport::Appended { slot: 1 }
        );
        assert_eq!(flash.borrados(), 1, "y no vuelve a borrar");
    }
}
