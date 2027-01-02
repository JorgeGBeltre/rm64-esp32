//! La partida en curso: qué hay en memoria y si difiere de lo guardado.
//!
//! # Por qué no basta con tener el `SaveFile` suelto
//!
//! Guardar cuando el juego lo pide parece lo obvio, y la referencia no lo hace: escribe **solo
//! si hay cambios pendientes**, con una bandera global (`gSaveFileModified`) que encienden las
//! funciones de progreso y apaga el volcado.
//!
//! No es un detalle de estilo. «Guardar y salir» reemite la petición en cada frame mientras la
//! escena termina, y en esta implementación cada guardado gasta una de las sesenta y cuatro
//! ranuras del cuaderno. Sin la guarda, dos segundos de escena consumirían el sector entero y
//! forzarían un borrado —el único momento en que una partida corre peligro— para escribir
//! sesenta veces exactamente los mismos bytes.
//!
//! Así que el disparador de la escritura no es la petición: es que haya algo que escribir.
//!
//! # Y por qué la política vive aquí y no en la plataforma
//!
//! Esto es lo único que hay entre el juego y el conductor de bytes, y es genérico sobre
//! [`SaveStorage`]. La misma decisión de cuándo se escribe corre igual en el PC y en la placa;
//! lo único que cambia entre las dos es quién mueve los bytes. Si la política viviera en cada
//! plataforma habría dos, y la del ESP32 sería la que nadie puede probar.
//!
//! # Una divergencia deliberada con la referencia
//!
//! La referencia marca «modificado» **incondicionalmente** al tocar banderas, aunque el valor
//! no cambie. Aquí se marca solo si algún bit cambia de verdad. Es invisible para el juego —el
//! resultado de leer la partida es el mismo— y ahorra ranuras del cuaderno, que es un recurso
//! que la N64 no tenía.

use super::store::{self, SaveReport, SaveStorage};
use super::{SaveFile, SAVE_FLAG_FILE_EXISTS};

/// La partida cargada, con la cuenta de si hace falta volcarla.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveSession {
    file: SaveFile,
    /// Última imagen confirmada en almacenamiento (`gSaveBuffer` guardado), usada por
    /// [`Self::reload_saved`] al producirse un *Game Over* (`save_file_reload`, `INT-23`).
    saved_backup: SaveFile,
    /// Si lo que hay en memoria difiere de lo guardado.
    ///
    /// Equivalente a `gSaveFileModified`. Empieza en falso también para una partida nueva: una
    /// partida vacía que nadie ha tocado no merece ocupar una ranura.
    dirty: bool,
}

impl Default for SaveSession {
    fn default() -> Self {
        Self::new()
    }
}

impl SaveSession {
    /// Una partida nueva, sin nada que volcar.
    #[must_use]
    pub fn new() -> Self {
        let empty = SaveFile::new();
        Self {
            file: empty,
            saved_backup: empty,
            dirty: false,
        }
    }

    /// Una partida que acaba de leerse del almacenamiento.
    ///
    /// **Nace limpia**: lo que hay en memoria es exactamente lo que hay guardado, así que un
    /// volcado inmediato no debe escribir nada.
    #[must_use]
    pub const fn from_loaded(file: SaveFile) -> Self {
        Self {
            file,
            saved_backup: file,
            dirty: false,
        }
    }

    /// Carga la partida del almacenamiento, o empieza una nueva si no había.
    ///
    /// **No distingue «no hay partida» de «la partida estaba corrupta»**, igual que la
    /// referencia, que ante dos copias rotas rellena a ceros y sigue. Quien quiera avisar al
    /// jugador tiene que preguntar antes con [`store::load`].
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware al leer.
    pub fn load<S: SaveStorage>(store: &mut S) -> Result<Self, S::Error> {
        Ok(store::load(store)?.map_or_else(Self::new, Self::from_loaded))
    }

    /// La partida, para leerla.
    ///
    /// **Solo lectura, y a propósito.** Si se pudiera coger prestada para escribir, un cambio
    /// hecho por ahí no marcaría nada y se perdería en el siguiente volcado sin decir nada.
    #[must_use]
    pub const fn file(&self) -> &SaveFile {
        &self.file
    }

    /// Si hay cambios sin volcar.
    #[must_use]
    pub const fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Activa y borra banderas de partida en una sola operación.
    ///
    /// # Las dos cosas a la vez, y las dos encienden «la partida existe»
    ///
    /// Abrir una puerta con llave marca la puerta **y** gasta la llave, así que separar activar
    /// de borrar obligaba a llamar dos veces. Y las dos funciones de la referencia
    /// —`save_file_set_flags` y `save_file_clear_flags`— encienden `SAVE_FLAG_FILE_EXISTS`: la
    /// bandera la pone el progreso, nunca el guardado.
    pub fn apply_flags(&mut self, set: u32, clear: u32) {
        if set == 0 && clear == 0 {
            return;
        }

        let antes = self.file.flags;
        self.file.flags |= set;
        self.file.flags &= !clear;
        self.file.flags |= SAVE_FLAG_FILE_EXISTS;

        self.dirty |= self.file.flags != antes;
    }

    /// Marca una estrella como cogida.
    pub fn collect_star(&mut self, course_idx: usize, star_idx: usize) {
        let antes = self.file;
        self.file.collect_star(course_idx, star_idx);
        self.dirty |= self.file != antes;
    }

    /// Marca una estrella secreta del Castillo (`0..7`).
    pub fn collect_castle_secret_star(&mut self, secret_idx: u8) {
        let antes = self.file;
        self.file.collect_castle_secret_star(secret_idx);
        self.dirty |= self.file != antes;
    }

    /// Actualiza el récord de monedas del curso si `coins` supera la marca previa.
    pub fn record_coin_score(&mut self, course_idx: usize, coins: u8) -> bool {
        let antes = self.file;
        let nuevo_record = self.file.update_coin_score(course_idx, coins);
        self.dirty |= self.file != antes;
        nuevo_record
    }

    /// Marca el cañón del curso como abierto por un Bob-omb Buddy.
    pub fn unlock_cannon(&mut self, course_idx: usize) {
        let antes = self.file;
        self.file.set_cannon_unlocked(course_idx);
        self.dirty |= self.file != antes;
    }

    /// Cambia el modo de audio (`Stereo / Mono / Headset`) en la ranura.
    pub fn set_sound_mode(&mut self, mode: crate::audio::SoundMode) {
        let antes = self.file;
        self.file.set_sound_mode(mode);
        self.dirty |= self.file != antes;
    }

    /// Borra todos los datos de la ranura (`ERASE FILE`, dejando `SAVE_FLAG_FILE_EXISTS = 0`).
    pub fn erase(&mut self) {
        let vacio = SaveFile::new();
        if self.file != vacio {
            self.file = vacio;
            self.dirty = true;
        }
    }

    /// Copia el contenido íntegro de `src` sobre esta sesión (`COPY FILE`).
    pub fn copy_from(&mut self, src: &SaveFile) {
        if self.file != *src {
            self.file = *src;
            self.dirty = true;
        }
    }

    /// Vuelca la partida si hace falta.
    ///
    /// Equivalente a `save_file_do_save`. Devuelve `None` si no había nada que escribir, que es
    /// el caso normal: la petición de guardado se repite cada frame mientras dura la escena.
    ///
    /// # Un fallo al escribir NO limpia la marca
    ///
    /// Si el conductor da error, los cambios siguen pendientes y el próximo intento vuelve a
    /// escribirlos. Limpiar la marca antes de saber que se escribió convertiría un error
    /// recuperable —un guardado que falló— en la pérdida silenciosa del progreso.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el hardware.
    pub fn flush<S: SaveStorage>(&mut self, store: &mut S) -> Result<Option<SaveReport>, S::Error> {
        if !self.dirty {
            return Ok(None);
        }

        let informe = store::save(store, &self.file)?;
        self.saved_backup = self.file;
        self.dirty = false;
        Ok(Some(informe))
    }

    /// Descarta los cambios en memoria aún no volcados (`WARP_OP_GAME_OVER` -> `save_file_reload`,
    /// `src/game/save_file.c:341-351`, `INT-23`), restaurando la última partida guardada.
    pub fn reload_saved(&mut self) {
        self.file = self.saved_backup;
        self.dirty = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::door_interact::save_flags;
    use crate::save::journal;
    use crate::save::store::prueba::FlashFalsa;

    /// **Una partida recién cargada no está sucia.**
    ///
    /// Si lo estuviera, arrancar el juego y salir sin jugar gastaría una ranura del cuaderno.
    #[test]
    fn una_partida_cargada_no_esta_sucia() {
        let mut flash = FlashFalsa::new();

        let mut original = SaveFile::new();
        original.collect_star(2, 1);
        store::save(&mut flash, &original).expect("guarda");

        let mut sesion = SaveSession::load(&mut flash).expect("carga");
        assert!(!sesion.is_dirty());
        assert_eq!(*sesion.file(), original);

        assert_eq!(
            sesion.flush(&mut flash).expect("vuelca"),
            None,
            "no escribe"
        );
        assert_eq!(flash.escrituras(), 1, "solo la del principio");
    }

    /// **Cambiar una bandera ensucia la partida; volver a ponerla, no.**
    #[test]
    fn solo_ensucia_lo_que_cambia_de_verdad() {
        let mut sesion = SaveSession::new();

        sesion.apply_flags(save_flags::UNLOCKED_UPSTAIRS_DOOR, 0);
        assert!(sesion.is_dirty());

        let mut sesion = SaveSession::from_loaded(*sesion.file());
        sesion.apply_flags(save_flags::UNLOCKED_UPSTAIRS_DOOR, 0);
        assert!(!sesion.is_dirty(), "ya estaba puesta");
    }

    /// **Tocar banderas enciende «la partida existe», y guardar no.**
    ///
    /// Es el reparto de la referencia: la bandera la pone el progreso.
    #[test]
    fn el_progreso_enciende_que_la_partida_existe_y_el_guardado_no() {
        let mut flash = FlashFalsa::new();

        let mut sesion = SaveSession::new();
        assert_eq!(sesion.file().flags & SAVE_FLAG_FILE_EXISTS, 0);

        // Guardar una partida que nadie ha tocado no la crea.
        sesion.flush(&mut flash).expect("vuelca");
        assert_eq!(sesion.file().flags & SAVE_FLAG_FILE_EXISTS, 0);

        // Gastar una llave —que es BORRAR una bandera— sí.
        sesion.apply_flags(0, save_flags::HAVE_KEY_2);
        assert_ne!(sesion.file().flags & SAVE_FLAG_FILE_EXISTS, 0);
    }

    /// **Volcar sin cambios no escribe ni un byte.**
    ///
    /// La prueba que justifica el tipo entero: la petición de guardado se repite en cada frame
    /// de la escena de salida, y sin esta guarda cada frame gastaría una ranura.
    #[test]
    fn volcar_sin_cambios_no_escribe_ni_un_byte() {
        let mut flash = FlashFalsa::new();
        let mut sesion = SaveSession::new();

        sesion.apply_flags(save_flags::UNLOCKED_BASEMENT_DOOR, 0);
        assert_eq!(
            sesion.flush(&mut flash).expect("vuelca"),
            Some(SaveReport::Appended { slot: 0 })
        );

        // Y ahora sesenta frames más de la misma escena.
        for _ in 0..60 {
            assert_eq!(sesion.flush(&mut flash).expect("vuelca"), None);
        }

        assert_eq!(flash.escrituras(), 1, "una sola ranura gastada");
        assert_eq!(flash.borrados(), 0);
    }

    /// **Si la escritura falla, los cambios siguen pendientes.**
    ///
    /// Limpiar la marca antes de saber que se escribió convertiría un guardado fallido en la
    /// pérdida silenciosa del progreso.
    #[test]
    fn un_volcado_fallido_no_da_los_cambios_por_guardados() {
        let mut flash = FlashFalsa::new();
        let mut sesion = SaveSession::new();

        sesion.collect_star(3, 0);
        flash.cortar_en(20);
        assert!(sesion.flush(&mut flash).is_err(), "se cortó");
        assert!(sesion.is_dirty(), "siguen pendientes");

        // Y el siguiente intento sí los guarda.
        sesion.flush(&mut flash).expect("ahora sí");
        assert!(!sesion.is_dirty());

        let cargada = store::load(&mut flash).expect("lee").expect("hay partida");
        assert!(cargada.has_star(3, 0));
    }

    /// **La partida no se puede modificar por la puerta de atrás.**
    ///
    /// Comprobación de que el único camino para cambiarla pasa por métodos que ensucian: si
    /// `file()` devolviera algo mutable, esto no compilaría igual.
    #[test]
    fn coger_una_estrella_ensucia() {
        let mut sesion = SaveSession::new();
        assert!(!sesion.is_dirty());

        sesion.collect_star(0, 0);
        assert!(sesion.is_dirty());

        let mut sesion = SaveSession::from_loaded(*sesion.file());
        sesion.collect_star(0, 0);
        assert!(!sesion.is_dirty(), "ya la tenía");
    }

    /// **Sesenta y cuatro cambios de verdad sí llenan el cuaderno.**
    ///
    /// La guarda ahorra escrituras repetidas, no cambios reales.
    #[test]
    fn los_cambios_de_verdad_si_gastan_ranuras() {
        let mut flash = FlashFalsa::new();
        let mut sesion = SaveSession::new();

        for i in 0..journal::RECORDS_PER_SECTOR {
            sesion.collect_star(i % crate::save::COURSE_COUNT, i % 7);
            sesion.flush(&mut flash).expect("vuelca");
        }

        assert!(flash.escrituras() > 1, "cada cambio real ocupa su sitio");
    }

    /// **Tras `Game Over`, `reload_saved` descarta el progreso no guardado (`INT-23`).**
    #[test]
    fn reload_saved_descarta_cambios_sin_volcar_tras_game_over() {
        let mut flash = FlashFalsa::new();
        let mut sesion = SaveSession::new();
        sesion.collect_star(0, 0);
        sesion.flush(&mut flash).expect("guarda estrella 1");
        let guardada = *sesion.file();

        assert!(sesion.record_coin_score(0, 54));
        assert!(sesion.is_dirty());
        assert_ne!(*sesion.file(), guardada);

        sesion.reload_saved();
        assert!(!sesion.is_dirty());
        assert_eq!(*sesion.file(), guardada);
    }
}
