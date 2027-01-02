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

    /// Guarda una copia atómica del nuevo registro en un sector de respaldo antes de borrar el
    /// sector principal (`FIR-09`). Si se corta la corriente en mitad de `erase_sector()` o de
    /// `write(0, ...)`, [`Self::recover_from_backup`] permite restaurarlo al arrancar.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn backup_before_erase(&mut self, _record: &[u8; RECORD_SIZE]) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Recupera el registro respaldado por [`Self::backup_before_erase`] si quedó una transacción
    /// `EraseFirst` a medias.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn recover_from_backup(&mut self) -> Result<Option<[u8; RECORD_SIZE]>, Self::Error> {
        Ok(None)
    }

    /// Invalida el respaldo tras completar `write(0, ...)` en el sector principal.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    fn clear_backup(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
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
    if let Some(backup_rec) = store.recover_from_backup()? {
        if journal::verify(&backup_rec) {
            let seq_bak = journal::seq_of(&backup_rec);
            if journal::latest_seq(&sector).is_none_or(|s| journal::mas_reciente(seq_bak, s)) {
                store.erase_sector()?;
                store.write(0, &backup_rec)?;
                let _ = store.clear_backup();
                sector.fill(journal::ERASED);
                sector[..RECORD_SIZE].copy_from_slice(&backup_rec);
            }
        }
    }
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
            store.backup_before_erase(&bytes)?;
            store.erase_sector()?;
            store.write(0, &bytes)?;
            let _ = store.clear_backup();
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
    use super::{journal, SaveStorage, RECORD_SIZE, SECTOR_SIZE};

    /// En qué paso exacto del guardado simular un corte de corriente (`FIR-09`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum CorteFlash {
        /// Falla en `backup_before_erase` antes de tocar el sector principal.
        Respaldo,
        /// Falla a mitad de `erase_sector` (borra solo medio sector principal).
        Borrado,
        /// Falla a mitad de `write` tras escribir `n` bytes.
        Escritura(usize),
    }

    /// Una flash de mentira que cumple las dos promesas de la de verdad.
    ///
    /// **Escribir solo baja bits**, como el hardware. Una que sobrescribiera sin más dejaría
    /// pasar código que en la placa no funcionaría.
    pub(crate) struct FlashFalsa {
        sector: [u8; SECTOR_SIZE],
        respaldo: Option<[u8; RECORD_SIZE]>,
        /// Cuántas veces se ha borrado. Es lo que se quiere mantener bajo.
        borrados: u32,
        /// Cuántas veces se ha escrito un registro.
        escrituras: u32,
        /// Si la próxima operación debe cortarse a la mitad.
        corte: Option<CorteFlash>,
    }

    impl FlashFalsa {
        pub(crate) fn new() -> Self {
            Self {
                sector: [journal::ERASED; SECTOR_SIZE],
                respaldo: None,
                borrados: 0,
                escrituras: 0,
                corte: None,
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
            self.corte = Some(CorteFlash::Escritura(n));
        }

        /// Programa un corte de corriente en un paso concreto del guardado.
        pub(crate) const fn programar_corte(&mut self, corte: CorteFlash) {
            self.corte = Some(corte);
        }
    }

    impl SaveStorage for FlashFalsa {
        type Error = ();

        fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), ()> {
            out.copy_from_slice(&self.sector);
            Ok(())
        }

        fn erase_sector(&mut self) -> Result<(), ()> {
            if matches!(self.corte, Some(CorteFlash::Borrado)) {
                self.corte = None;
                // Un borrado interrumpido deja medio sector a unos y el resto con registros viejos.
                self.sector[..SECTOR_SIZE / 2].fill(journal::ERASED);
                self.borrados += 1;
                return Err(());
            }
            self.sector = [journal::ERASED; SECTOR_SIZE];
            self.borrados += 1;
            Ok(())
        }

        fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), ()> {
            self.escrituras += 1;
            let hasta = match self.corte {
                Some(CorteFlash::Escritura(n)) => {
                    self.corte = None;
                    n
                }
                _ => bytes.len(),
            };
            for (i, &b) in bytes.iter().take(hasta).enumerate() {
                // La flash solo baja bits.
                self.sector[offset + i] &= b;
            }
            if hasta < bytes.len() {
                return Err(());
            }
            Ok(())
        }

        fn backup_before_erase(&mut self, record: &[u8; RECORD_SIZE]) -> Result<(), ()> {
            if matches!(self.corte, Some(CorteFlash::Respaldo)) {
                self.corte = None;
                return Err(());
            }
            self.respaldo = Some(*record);
            Ok(())
        }

        fn recover_from_backup(&mut self) -> Result<Option<[u8; RECORD_SIZE]>, ()> {
            Ok(self.respaldo)
        }

        fn clear_backup(&mut self) -> Result<(), ()> {
            self.respaldo = None;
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

    /// **Un corte de corriente en cualquier punto del guardado 65 conserva la partida 64 o la 65 (`FIR-09`).**
    #[test]
    fn corte_en_cada_paso_del_guardado_65_conserva_partida_64_o_65() {
        use super::prueba::CorteFlash;

        for (corte, esperado_monedas) in [
            (CorteFlash::Respaldo, 63_u8),
            (CorteFlash::Borrado, 99_u8),
            (CorteFlash::Escritura(18), 99_u8),
        ] {
            let mut flash = FlashFalsa::new();
            let mut p64 = SaveFile::new();
            for i in 0..journal::RECORDS_PER_SECTOR {
                p64.course_coin_scores[0] = i as u8;
                save(&mut flash, &p64).expect("llena el sector");
            }

            let mut p65 = p64;
            p65.course_coin_scores[0] = 99;
            flash.programar_corte(corte);
            assert!(save(&mut flash, &p65).is_err(), "se cortó en {corte:?}");

            let recuperada = load(&mut flash)
                .expect("carga tras corte")
                .expect("jamás pierde ambas partidas");
            assert_eq!(
                recuperada.course_coin_scores[0], esperado_monedas,
                "tras {corte:?}"
            );

            // Y el cuaderno sigue operativo para el guardado siguiente sin reiniciarse a generación 0.
            let mut p66 = recuperada;
            p66.course_coin_scores[0] = 105;
            save(&mut flash, &p66).expect("guarda p66");
            let final_cargada = load(&mut flash).expect("lee p66").expect("existe p66");
            assert_eq!(final_cargada.course_coin_scores[0], 105);
        }
    }
}
