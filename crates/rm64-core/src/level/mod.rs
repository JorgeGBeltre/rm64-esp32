//! Definición y gestión de los 15 cursos principales, niveles bonus y castillo (ADR-024 / M14).
//!
//! Representación en `no_std` de la tabla de cursos de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod warp;

/// Identificadores de cursos de SM64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CourseId {
    /// Hub / Castillo / Terrenos del castillo.
    #[default]
    Castle = 0,
    /// Curso 1: Bob-omb Battlefield.
    Bob = 1,
    /// Curso 2: Whomp's Fortress.
    Wf = 2,
    /// Curso 3: Jolly Roger Bay.
    Jrb = 3,
    /// Curso 4: Cool, Cool Mountain.
    Ccm = 4,
    /// Curso 5: Big Boo's Haunt.
    Bbh = 5,
    /// Curso 6: Hazy Maze Cave.
    Hmc = 6,
    /// Curso 7: Lethal Lava Land.
    Lll = 7,
    /// Curso 8: Shifting Sand Land.
    Ssl = 8,
    /// Curso 9: Dire, Dire Docks.
    Ddd = 9,
    /// Curso 10: Snowman's Land.
    Sl = 10,
    /// Curso 11: Wet-Dry World.
    Wdw = 11,
    /// Curso 12: Tall, Tall Mountain.
    Ttm = 12,
    /// Curso 13: Tiny, Huge Island.
    Thi = 13,
    /// Curso 14: Tick Tock Clock.
    Ttc = 14,
    /// Curso 15: Rainbow Ride.
    Rr = 15,
    /// Bowser 1: Bowser in the Dark World.
    Bitdw = 16,
    /// Bowser 2: Bowser in the Fire Sea.
    Bitfs = 17,
    /// Bowser 3: Bowser in the Sky.
    Bits = 18,
    /// PSS: The Princess's Secret Slide.
    Pss = 19,
    /// Gorra de metal: Cavern of the Metal Cap.
    Cotmc = 20,
    /// Gorra voladora: Tower of the Wing Cap.
    Totwc = 21,
    /// Gorra invisible: Vanish Cap under the Moat.
    Vcutm = 22,
    /// Secreto: Wing Mario over the Rainbow.
    Wmotr = 23,
    /// Acuario Secreto: Secret Aquarium.
    Sa = 24,
    /// Final: Escena del pastel.
    CakeEnd = 25,
}

impl CourseId {
    /// Devuelve `true` si el curso es uno de los 15 cursos principales con 7 estrellas cada uno.
    #[must_use]
    pub fn is_main_course(self) -> bool {
        let val = self as u8;
        (1..=15).contains(&val)
    }

    /// Nombre amigable del curso.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            CourseId::Castle => "Castle Grounds",
            CourseId::Bob => "Bob-omb Battlefield",
            CourseId::Wf => "Whomp's Fortress",
            CourseId::Jrb => "Jolly Roger Bay",
            CourseId::Ccm => "Cool, Cool Mountain",
            CourseId::Bbh => "Big Boo's Haunt",
            CourseId::Hmc => "Hazy Maze Cave",
            CourseId::Lll => "Lethal Lava Land",
            CourseId::Ssl => "Shifting Sand Land",
            CourseId::Ddd => "Dire, Dire Docks",
            CourseId::Sl => "Snowman's Land",
            CourseId::Wdw => "Wet-Dry World",
            CourseId::Ttm => "Tall, Tall Mountain",
            CourseId::Thi => "Tiny, Huge Island",
            CourseId::Ttc => "Tick Tock Clock",
            CourseId::Rr => "Rainbow Ride",
            CourseId::Bitdw => "Bowser in the Dark World",
            CourseId::Bitfs => "Bowser in the Fire Sea",
            CourseId::Bits => "Bowser in the Sky",
            CourseId::Pss => "The Princess's Secret Slide",
            CourseId::Cotmc => "Cavern of the Metal Cap",
            CourseId::Totwc => "Tower of the Wing Cap",
            CourseId::Vcutm => "Vanish Cap under the Moat",
            CourseId::Wmotr => "Wing Mario over the Rainbow",
            CourseId::Sa => "Secret Aquarium",
            CourseId::CakeEnd => "The End",
        }
    }
}

/// Estado y configuración del nivel activo en el motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ActiveLevel {
    /// Curso activo.
    pub course_id: CourseId,
    /// Área / Sub-mapa activo (1..=8).
    pub area_index: u8,
    /// Número de estrellas disponibles en este curso.
    pub stars_count: u8,
}

impl ActiveLevel {
    /// Crea una nueva instancia de nivel activo.
    #[must_use]
    pub fn new(course_id: CourseId) -> Self {
        let stars_count = if course_id.is_main_course() { 7 } else { 1 };
        Self {
            course_id,
            area_index: 1,
            stars_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cursos_principales_tienen_7_estrellas() {
        let bob = ActiveLevel::new(CourseId::Bob);
        assert!(bob.course_id.is_main_course());
        assert_eq!(bob.stars_count, 7);
        assert_eq!(bob.course_id.name(), "Bob-omb Battlefield");

        let castle = ActiveLevel::new(CourseId::Castle);
        assert!(!castle.course_id.is_main_course());
        assert_eq!(castle.stars_count, 1);
    }
}
