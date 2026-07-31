//! La partida guardada en un fichero, imitando una flash NOR.
//!
//! # Por qué imitar el hardware en vez de escribir el fichero y ya
//!
//! Guardar en PC podría ser «serializa la partida y sobrescribe el fichero». Sería más corto y
//! **no ejercitaría nada**: el cuaderno de registros, que es donde está toda la dificultad,
//! solo correría en la placa, que es justo donde no se puede depurar.
//!
//! Así que este conductor cumple las dos promesas de la flash de verdad, las mismas que
//! `rm64_core::save::store` documenta:
//!
//! - **Borrar deja el sector a unos.**
//! - **Escribir solo baja bits de uno a cero**, nunca los sube.
//!
//! Con eso, el mismo código de `save::store` que corre en el ESP32 corre aquí, y una partida
//! guardada en PC pasa por exactamente las mismas decisiones. Un fallo del cuaderno aparece en
//! una prueba de anfitrión en vez de en una placa con un cable serie.
//!
//! El AND que hace [`DiskFlash::write`] no es un adorno: sin él, escribir encima de un registro
//! ya usado «funcionaría» aquí y fallaría en la placa.
//!
//! # El fichero que no existe es un sector borrado
//!
//! Arrancar por primera vez no es un error: una flash sin estrenar está a unos, así que un
//! fichero que no existe se lee como un sector de unos. El fichero se crea al primer guardado.
//!
//! # Lo que este conductor NO imita
//!
//! El corte de corriente a mitad de escribir. Escribir cuatro kilobytes en un fichero local no
//! se interrumpe de forma parecida a como se interrumpe la flash, y fingirlo daría una
//! confianza falsa. Ese caso se prueba donde se puede provocar de verdad: en las pruebas de
//! `save::store`, con una flash de mentira a la que se le corta la escritura a propósito.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rm64_core::save::journal::{ERASED, SECTOR_SIZE};
use rm64_core::save::store::SaveStorage;

/// Un sector de flash NOR guardado en un fichero.
pub struct DiskFlash {
    ruta: PathBuf,
}

impl DiskFlash {
    /// Apunta a un fichero. **No lo crea ni lo lee todavía.**
    ///
    /// Que no toque el disco al construirse importa: permite montar el runner con una ruta que
    /// aún no existe, que es exactamente el caso de la primera partida.
    #[must_use]
    pub fn new(ruta: impl AsRef<Path>) -> Self {
        Self {
            ruta: ruta.as_ref().to_path_buf(),
        }
    }

    /// Dónde vive la partida.
    #[must_use]
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// Lee el sector entero, tratando «no existe» como «recién borrado».
    ///
    /// Un fichero más corto de lo debido se rellena con unos en vez de dar error: es lo que
    /// vería una flash a la que solo se le hubieran escrito los primeros registros, y así una
    /// partida escrita a mano o truncada se degrada a «no hay partida» en vez de reventar.
    fn leer(&self) -> io::Result<[u8; SECTOR_SIZE]> {
        let mut sector = [ERASED; SECTOR_SIZE];

        let datos = match fs::read(&self.ruta) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(sector),
            Err(e) => return Err(e),
        };

        let n = datos.len().min(SECTOR_SIZE);
        sector[..n].copy_from_slice(&datos[..n]);
        Ok(sector)
    }

    /// Vuelca el sector al fichero, **sin dejarlo nunca a medias**.
    ///
    /// Se escribe en un fichero al lado y se renombra encima. `fs::write` a secas trunca el
    /// destino a cero antes de escribir, así que un corte en ese momento no se vería como «se
    /// perdió el último guardado» —que es el fallo contra el que el cuaderno está preparado—
    /// sino como «el fichero mide 300 bytes», y al rellenar la cola con unos al leer, los
    /// registros que faltan parecerían huecos libres: se perderían TODAS las partidas del
    /// sector, no la última.
    ///
    /// El renombrado no rompe ninguna de las dos promesas de la flash: quien decide los bytes
    /// sigue siendo el AND de [`DiskFlash::write`].
    fn escribir(&self, sector: &[u8; SECTOR_SIZE]) -> io::Result<()> {
        if let Some(padre) = self.ruta.parent() {
            if !padre.as_os_str().is_empty() {
                fs::create_dir_all(padre)?;
            }
        }

        let temporal = self.ruta.with_extension("tmp");
        fs::write(&temporal, &sector[..])?;
        fs::rename(&temporal, &self.ruta)
    }
}

impl SaveStorage for DiskFlash {
    type Error = io::Error;

    fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        *out = self.leer()?;
        Ok(())
    }

    fn erase_sector(&mut self) -> Result<(), Self::Error> {
        self.escribir(&[ERASED; SECTOR_SIZE])
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Self::Error> {
        let mut sector = self.leer()?;

        let fin = offset.saturating_add(bytes.len());
        if fin > SECTOR_SIZE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "la escritura se sale del sector",
            ));
        }

        for (destino, &origen) in sector[offset..fin].iter_mut().zip(bytes) {
            // **El AND es la promesa del hardware.** Escribir un uno donde había un cero no
            // vuelve a subir el bit; hace falta borrar el sector entero.
            *destino &= origen;
        }

        self.escribir(&sector)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_core::save::journal::{self, RECORDS_PER_SECTOR};
    use rm64_core::save::store::{load, save, SaveReport};
    use rm64_core::save::SaveFile;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Una ruta temporal distinta por prueba, que se borra sola.
    ///
    /// Sin el contador, dos pruebas en paralelo compartirían fichero y se pisarían: `cargo
    /// test` corre hilos a la vez y el fallo saldría una vez de cada diez.
    struct Temporal(PathBuf);

    impl Temporal {
        fn nueva(nombre: &str) -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let ruta =
                std::env::temp_dir().join(format!("rm64-{nombre}-{}-{n}.sav", std::process::id()));
            let _ = fs::remove_file(&ruta);
            Self(ruta)
        }

        fn flash(&self) -> DiskFlash {
            DiskFlash::new(&self.0)
        }
    }

    impl Drop for Temporal {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    /// **Sin fichero no hay partida, y tampoco hay error.**
    ///
    /// Es el arranque de la primera vez.
    #[test]
    fn sin_fichero_no_hay_partida_ni_error() {
        let t = Temporal::nueva("virgen");
        assert!(!t.0.exists());
        assert_eq!(load(&mut t.flash()).expect("no es un error"), None);
    }

    /// **Una partida guardada sobrevive a cerrar el programa.**
    ///
    /// Se guarda con un conductor y se lee con otro distinto, sin nada en memoria en medio:
    /// es lo que pasa entre dos arranques.
    #[test]
    fn una_partida_sobrevive_al_reinicio() {
        let t = Temporal::nueva("reinicio");

        let mut partida = SaveFile::new();
        partida.collect_star(4, 2);
        partida.course_coin_scores[4] = 97;
        save(&mut t.flash(), &partida).expect("guarda");

        // Otro conductor, como si el programa hubiera arrancado de cero.
        let cargada = load(&mut t.flash()).expect("lee").expect("hay partida");
        assert_eq!(cargada, partida);
    }

    /// **Escribir de verdad solo baja bits.**
    ///
    /// Es la promesa del hardware, y la prueba que justifica que este conductor imite la flash
    /// en vez de sobrescribir el fichero: si el AND no estuviera, esto pasaría aquí y fallaría
    /// en la placa.
    #[test]
    fn escribir_solo_baja_bits() {
        let t = Temporal::nueva("bits");
        let mut flash = t.flash();

        flash.write(0, &[0b1010_1010]).expect("primera");
        flash.write(0, &[0b1100_1100]).expect("segunda");

        let mut sector = [0_u8; SECTOR_SIZE];
        flash.read_sector(&mut sector).expect("lee");

        assert_eq!(sector[0], 0b1000_1000, "AND de las dos, no la última");
        assert_eq!(sector[1], ERASED, "y lo de al lado sigue borrado");
    }

    /// **Sesenta y cuatro guardados en el fichero y un solo borrado.**
    ///
    /// El número que justifica el cuaderno entero, comprobado ahora contra un fichero real y
    /// no contra un array en memoria.
    #[test]
    fn sesenta_y_cuatro_guardados_y_un_borrado() {
        let t = Temporal::nueva("cuaderno");
        let mut flash = t.flash();
        let mut partida = SaveFile::new();

        for i in 0..RECORDS_PER_SECTOR {
            partida.course_coin_scores[0] = u8::try_from(i).expect("cabe");
            assert_eq!(
                save(&mut flash, &partida).expect("guarda"),
                SaveReport::Appended { slot: i }
            );
        }

        partida.course_coin_scores[0] = 200;
        assert_eq!(
            save(&mut flash, &partida).expect("guarda"),
            SaveReport::Rewrote,
            "el sesenta y cinco sí borra"
        );

        let cargada = load(&mut flash).expect("lee").expect("hay partida");
        assert_eq!(cargada.course_coin_scores[0], 200);
    }

    /// **El fichero ocupa un sector, ni más ni menos.**
    ///
    /// Si creciera con cada guardado, el conductor estaría escribiendo un registro nuevo al
    /// final en vez de dentro del sector, y en la placa no habría sitio.
    #[test]
    fn el_fichero_mide_un_sector() {
        let t = Temporal::nueva("tamano");
        let mut flash = t.flash();
        let partida = SaveFile::new();

        for _ in 0..5 {
            save(&mut flash, &partida).expect("guarda");
        }

        let n = fs::metadata(&t.0).expect("existe").len();
        assert_eq!(n, SECTOR_SIZE as u64);
    }

    /// **Un fichero con basura se lee como «no hay partida», no revienta.**
    ///
    /// Puede pasar con un fichero de otra versión o copiado a medias.
    #[test]
    fn un_fichero_con_basura_no_revienta() {
        let t = Temporal::nueva("basura");
        fs::write(&t.0, b"esto no es una partida").expect("escribe");

        assert_eq!(load(&mut t.flash()).expect("lee"), None);
    }

    /// **Un volcado no deja ficheros temporales por ahí.**
    ///
    /// El renombrado tiene que llevarse el temporal; si no, quedaría un `.tmp` con una copia de
    /// la partida al lado de la buena.
    #[test]
    fn un_volcado_no_deja_temporales() {
        let t = Temporal::nueva("temporal");
        save(&mut t.flash(), &SaveFile::new()).expect("guarda");

        assert!(t.0.exists(), "la partida sí");
        assert!(!t.0.with_extension("tmp").exists(), "el temporal no");
    }

    /// **Un fichero corto se completa con unos.**
    ///
    /// Un registro válido al principio se sigue leyendo aunque el resto del sector no esté en
    /// el fichero: es lo que vería una flash a la que solo se le escribió el primer registro.
    #[test]
    fn un_fichero_corto_se_completa_con_unos() {
        let t = Temporal::nueva("corto");

        let mut partida = SaveFile::new();
        partida.collect_star(0, 1);
        // Solo el primer registro, sin el resto del sector.
        fs::write(&t.0, journal::encode(&partida, 0)).expect("escribe");

        let cargada = load(&mut t.flash()).expect("lee").expect("hay partida");
        assert_eq!(cargada, partida);
    }
}
