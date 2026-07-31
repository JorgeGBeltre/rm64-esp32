//! Estructura del archivo de guardado (Save File) para las 120 estrellas y persistencia NVS.
//!
//! Reimplementación en `no_std` conformada a ADR-024 (120 estrellas en NVS Flash del ESP32-S3).

pub mod journal;
pub mod session;
pub mod store;

pub use session::SaveSession;
pub use store::SaveReport;

use bytemuck::{Pod, Zeroable};

/// Firma del archivo de guardado: "RM64".
pub const SAVE_MAGIC: [u8; 4] = *b"RM64";

/// Número de cursos principales en SM64.
pub const COURSE_COUNT: usize = 25;

/// Cuántos bits de estrella tiene un curso.
///
/// **Siete, no ocho.** El octavo es «cañón abierto» y el conteo de la referencia nunca lo
/// mira: su bucle da exactamente siete vueltas. Contarlo haría que abrir un cañón sumara una
/// estrella fantasma.
pub const STARS_PER_COURSE: usize = 7;

/// La partida existe. Se activa al coger la primera estrella, **no al guardar**.
pub const SAVE_FLAG_FILE_EXISTS: u32 = 1 << 0;

/// La gorra se quedó en el suelo.
pub const SAVE_FLAG_CAP_ON_GROUND: u32 = 1 << 16;
/// La tiene Klepto.
pub const SAVE_FLAG_CAP_ON_KLEPTO: u32 = 1 << 17;
/// La tiene Ukiki.
pub const SAVE_FLAG_CAP_ON_UKIKI: u32 = 1 << 18;
/// La tiene el Sr. Blizzard.
pub const SAVE_FLAG_CAP_ON_MR_BLIZZARD: u32 = 1 << 19;

/// Las cuatro maneras de perder la gorra, juntas.
///
/// La inicialización de Mario consulta la máscara entera: con cualquiera de las cuatro, Mario
/// aparece sin gorra.
pub const SAVE_FLAG_CAP_LOST: u32 = SAVE_FLAG_CAP_ON_GROUND
    | SAVE_FLAG_CAP_ON_KLEPTO
    | SAVE_FLAG_CAP_ON_UKIKI
    | SAVE_FLAG_CAP_ON_MR_BLIZZARD;

/// Dónde empiezan las estrellas secretas del castillo dentro de las banderas.
///
/// Siete bits en lo alto de `flags`, que **se cuentan aparte** de los cursos y **se suman los
/// primeros** en la expresión de la referencia. Las tres de Toad y las dos de MIPS tienen
/// nombre; las otras dos no.
pub const CASTLE_SECRET_STARS_SHIFT: u32 = 24;

/// Estructura binaria zero-copy del archivo de guardado (64 bytes alineados a 4 bytes).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct SaveFile {
    /// Mágica de validación "RM64".
    pub magic: [u8; 4],
    /// Banderas globales del castillo (puertas abiertas, llaves de Bowser, gorras).
    pub flags: u32,
    /// Banderas de estrellas recolectadas por cada curso (7 estrellas por byte).
    pub course_stars: [u8; COURSE_COUNT],
    /// Puntuaciones máximas de monedas por curso.
    pub course_coin_scores: [u8; COURSE_COUNT],
    /// Relleno explícito hasta 64 bytes.
    pub _pad: [u8; 6],
}

impl Default for SaveFile {
    fn default() -> Self {
        Self {
            magic: SAVE_MAGIC,
            flags: 0,
            course_stars: [0u8; COURSE_COUNT],
            course_coin_scores: [0u8; COURSE_COUNT],
            _pad: [0u8; 6],
        }
    }
}

impl SaveFile {
    /// Crea un archivo de guardado totalmente nuevo.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cuántas estrellas tiene un curso.
    ///
    /// Equivalente a `save_file_get_course_star_count`. Mira **siete bits exactos**: el octavo
    /// es «cañón abierto» y no es una estrella.
    #[must_use]
    pub fn course_star_count(&self, course_idx: usize) -> u8 {
        if course_idx >= COURSE_COUNT {
            return 0;
        }
        (self.course_stars[course_idx] & 0x7F).count_ones() as u8
    }

    /// Las estrellas secretas del castillo, que no pertenecen a ningún curso.
    #[must_use]
    pub fn castle_secret_stars(&self) -> u8 {
        ((self.flags >> CASTLE_SECRET_STARS_SHIFT) & 0x7F).count_ones() as u8
    }

    /// Calcula la cantidad total de estrellas recolectadas (0..=120).
    ///
    /// Equivalente a `save_file_get_total_star_count`. Recorre los veinticinco cursos —**con
    /// los dos extremos incluidos**— y le suma aparte las secretas del castillo.
    ///
    /// Sin ese sumando, las siete secretas no contarían y la escalera infinita nunca se
    /// abriría: la puerta de las setenta estrellas es inalcanzable con solo las de curso.
    #[must_use]
    pub fn total_stars(&self) -> u8 {
        let mut total = self.castle_secret_stars();
        for i in 0..COURSE_COUNT {
            total += self.course_star_count(i);
        }
        total.min(120)
    }

    /// Marca estrellas en un curso.
    ///
    /// Equivalente a `save_file_set_star_flags`. **Solo hace OR: nunca borra.** Y activa la
    /// bandera de que la partida existe, que es lo que crea el fichero — el guardado no crea
    /// nada, solo vuelca lo que ya está en memoria.
    pub fn set_star_flags(&mut self, course_idx: usize, star_flags: u8) {
        if course_idx < COURSE_COUNT {
            self.course_stars[course_idx] |= star_flags;
        }
        self.flags |= SAVE_FLAG_FILE_EXISTS;
    }

    /// Si Mario ha perdido la gorra por cualquiera de las cuatro vías.
    #[must_use]
    pub fn cap_lost(&self) -> bool {
        self.flags & SAVE_FLAG_CAP_LOST != 0
    }

    /// Marca una estrella como recolectada en un curso (course_idx: 0..25, star_idx: 0..6).
    pub fn collect_star(&mut self, course_idx: usize, star_idx: usize) {
        if course_idx < COURSE_COUNT && star_idx < STARS_PER_COURSE {
            self.set_star_flags(course_idx, 1 << star_idx);
        }
    }

    /// Verifica si una estrella específica ha sido recolectada.
    #[must_use]
    pub fn has_star(&self, course_idx: usize, star_idx: usize) -> bool {
        if course_idx < COURSE_COUNT && star_idx < STARS_PER_COURSE {
            (self.course_stars[course_idx] & (1 << star_idx)) != 0
        } else {
            false
        }
    }
}

const _: () = assert!(
    core::mem::size_of::<SaveFile>() == 64,
    "SaveFile debe ser exactamente de 64 bytes para alineación NVS Flash"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_save_file_recoleccion_y_total_de_estrellas() {
        let mut save = SaveFile::new();
        assert_eq!(save.total_stars(), 0);

        // Recolectar estrella 0 y 2 en Bob-omb Battlefield (curso 0)
        save.collect_star(0, 0);
        save.collect_star(0, 2);

        assert!(save.has_star(0, 0));
        assert!(!save.has_star(0, 1));
        assert!(save.has_star(0, 2));
        assert_eq!(save.total_stars(), 2);
    }
}
