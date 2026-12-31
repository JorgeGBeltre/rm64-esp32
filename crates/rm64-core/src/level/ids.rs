//! Identidad de nivel: la que usan los avisos.
//!
//! Valores de `enum LevelNum` (`include/level_table.h`, expandido desde
//! `levels/level_defines.h`). Ver ADR-002.
//!
//! # Por qué esto no es [`CourseId`]
//!
//! Un curso y un nivel **no son lo mismo, y la correspondencia no es uno a uno**:
//!
//! - Cuatro niveles no tienen curso: el interior del castillo, sus terrenos, el patio, y los
//!   huecos que la referencia dejó sin usar. Todos comparten `COURSE_NONE`.
//! - Tres pares de niveles comparten curso. El recorrido de Bowser y su pelea son dos
//!   niveles distintos con el mismo curso, y lo mismo las otras dos peleas.
//!
//! Un aviso dice **a qué nivel** va, y `initiate_warp` compara ese identificador con el
//! actual para decidir si hay que recargarlo todo. Comparando cursos, salir del recorrido de
//! Bowser hacia su pelea parecería quedarse donde está y no se recargaría nada.
//!
//! [`CourseId`]: super::CourseId

use super::CourseId;

/// Un nivel del juego.
///
/// Los huecos sin usar de la referencia se conservan **con su número**: quitarlos correría
/// los siguientes y ningún identificador de aviso volvería a caer donde debe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum LevelId {
    /// Sin nivel. Centinela.
    #[default]
    None = 0,
    /// Hueco de la referencia.
    Unknown1 = 1,
    /// Hueco de la referencia.
    Unknown2 = 2,
    /// Hueco de la referencia.
    Unknown3 = 3,
    /// Big Boo's Haunt.
    Bbh = 4,
    /// Cool, Cool Mountain.
    Ccm = 5,
    /// El interior del castillo.
    CastleInside = 6,
    /// Hazy Maze Cave.
    Hmc = 7,
    /// Shifting Sand Land.
    Ssl = 8,
    /// Bob-omb Battlefield.
    Bob = 9,
    /// Snowman's Land.
    Sl = 10,
    /// Wet-Dry World.
    Wdw = 11,
    /// Jolly Roger Bay.
    Jrb = 12,
    /// Tiny, Huge Island.
    Thi = 13,
    /// Tick Tock Clock.
    Ttc = 14,
    /// Rainbow Ride.
    Rr = 15,
    /// Los terrenos del castillo.
    CastleGrounds = 16,
    /// Bowser in the Dark World: el recorrido.
    Bitdw = 17,
    /// Vanish Cap under the Moat.
    Vcutm = 18,
    /// Bowser in the Fire Sea: el recorrido.
    Bitfs = 19,
    /// Secret Aquarium.
    Sa = 20,
    /// Bowser in the Sky: el recorrido.
    Bits = 21,
    /// Lethal Lava Land.
    Lll = 22,
    /// Dire, Dire Docks.
    Ddd = 23,
    /// Whomp's Fortress.
    Wf = 24,
    /// La escena del pastel.
    Ending = 25,
    /// El patio del castillo.
    CastleCourtyard = 26,
    /// The Princess's Secret Slide.
    Pss = 27,
    /// Cavern of the Metal Cap.
    Cotmc = 28,
    /// Tower of the Wing Cap.
    Totwc = 29,
    /// Bowser in the Dark World: la pelea.
    Bowser1 = 30,
    /// Wing Mario over the Rainbow.
    Wmotr = 31,
    /// Hueco de la referencia.
    Unknown32 = 32,
    /// Bowser in the Fire Sea: la pelea.
    Bowser2 = 33,
    /// Bowser in the Sky: la pelea.
    Bowser3 = 34,
    /// Hueco de la referencia.
    Unknown35 = 35,
    /// Tall, Tall Mountain.
    Ttm = 36,
    /// Hueco de la referencia.
    Unknown37 = 37,
    /// Hueco de la referencia.
    Unknown38 = 38,
}

/// Cuántos niveles declara la referencia, contando el centinela y los huecos.
pub const LEVEL_COUNT: usize = 39;

impl LevelId {
    /// Traduce un número de nivel de la referencia.
    ///
    /// Devuelve `None` fuera de rango en vez de recortar: un aviso a un nivel que no existe
    /// es un dato corrupto, y mandar a Mario al nivel 38 por haberlo recortado sería mucho
    /// más difícil de encontrar que un aviso que no resuelve.
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::None,
            1 => Self::Unknown1,
            2 => Self::Unknown2,
            3 => Self::Unknown3,
            4 => Self::Bbh,
            5 => Self::Ccm,
            6 => Self::CastleInside,
            7 => Self::Hmc,
            8 => Self::Ssl,
            9 => Self::Bob,
            10 => Self::Sl,
            11 => Self::Wdw,
            12 => Self::Jrb,
            13 => Self::Thi,
            14 => Self::Ttc,
            15 => Self::Rr,
            16 => Self::CastleGrounds,
            17 => Self::Bitdw,
            18 => Self::Vcutm,
            19 => Self::Bitfs,
            20 => Self::Sa,
            21 => Self::Bits,
            22 => Self::Lll,
            23 => Self::Ddd,
            24 => Self::Wf,
            25 => Self::Ending,
            26 => Self::CastleCourtyard,
            27 => Self::Pss,
            28 => Self::Cotmc,
            29 => Self::Totwc,
            30 => Self::Bowser1,
            31 => Self::Wmotr,
            32 => Self::Unknown32,
            33 => Self::Bowser2,
            34 => Self::Bowser3,
            35 => Self::Unknown35,
            36 => Self::Ttm,
            37 => Self::Unknown37,
            38 => Self::Unknown38,
            _ => return None,
        })
    }

    /// La carpeta de la referencia donde vive su geometría.
    ///
    /// Es la clave con la que se busca el área en el blob de colisión. Los huecos sin usar no
    /// tienen carpeta y devuelven `None`.
    #[must_use]
    pub const fn folder(self) -> Option<&'static str> {
        Some(match self {
            Self::Bbh => "bbh",
            Self::Ccm => "ccm",
            Self::CastleInside => "castle_inside",
            Self::Hmc => "hmc",
            Self::Ssl => "ssl",
            Self::Bob => "bob",
            Self::Sl => "sl",
            Self::Wdw => "wdw",
            Self::Jrb => "jrb",
            Self::Thi => "thi",
            Self::Ttc => "ttc",
            Self::Rr => "rr",
            Self::CastleGrounds => "castle_grounds",
            Self::Bitdw => "bitdw",
            Self::Vcutm => "vcutm",
            Self::Bitfs => "bitfs",
            Self::Sa => "sa",
            Self::Bits => "bits",
            Self::Lll => "lll",
            Self::Ddd => "ddd",
            Self::Wf => "wf",
            Self::Ending => "ending",
            Self::CastleCourtyard => "castle_courtyard",
            Self::Pss => "pss",
            Self::Cotmc => "cotmc",
            Self::Totwc => "totwc",
            Self::Bowser1 => "bowser_1",
            Self::Wmotr => "wmotr",
            Self::Bowser2 => "bowser_2",
            Self::Bowser3 => "bowser_3",
            Self::Ttm => "ttm",
            _ => return None,
        })
    }

    /// El curso al que pertenece, si tiene.
    ///
    /// **Varios niveles comparten curso y cuatro no tienen ninguno**, así que esto va en un
    /// sentido y no en el otro: de un curso no se puede sacar el nivel.
    #[must_use]
    pub const fn course(self) -> Option<CourseId> {
        Some(match self {
            Self::Bbh => CourseId::Bbh,
            Self::Ccm => CourseId::Ccm,
            Self::Hmc => CourseId::Hmc,
            Self::Ssl => CourseId::Ssl,
            Self::Bob => CourseId::Bob,
            Self::Sl => CourseId::Sl,
            Self::Wdw => CourseId::Wdw,
            Self::Jrb => CourseId::Jrb,
            Self::Thi => CourseId::Thi,
            Self::Ttc => CourseId::Ttc,
            Self::Rr => CourseId::Rr,
            Self::Bitdw => CourseId::Bitdw,
            Self::Vcutm => CourseId::Vcutm,
            Self::Bitfs => CourseId::Bitfs,
            Self::Sa => CourseId::Sa,
            Self::Bits => CourseId::Bits,
            Self::Lll => CourseId::Lll,
            Self::Ddd => CourseId::Ddd,
            Self::Wf => CourseId::Wf,
            Self::Ending => CourseId::CakeEnd,
            Self::Pss => CourseId::Pss,
            Self::Cotmc => CourseId::Cotmc,
            Self::Totwc => CourseId::Totwc,
            Self::Bowser1 => CourseId::Bitdw,
            Self::Wmotr => CourseId::Wmotr,
            Self::Bowser2 => CourseId::Bitfs,
            Self::Bowser3 => CourseId::Bits,
            Self::Ttm => CourseId::Ttm,
            _ => return None,
        })
    }

    /// El nivel por el que se entra a un curso.
    ///
    /// # Es un inverso parcial, y por eso no está en [`CourseId`]
    ///
    /// La correspondencia nivel → curso es de muchos a uno, así que al revés hay que elegir.
    /// Se elige el **primero en el orden de la referencia**, que es el nivel al que lleva el
    /// cuadro o la puerta: entrar a Bowser in the Dark World lleva a su recorrido, no a la
    /// sala de la pelea, aunque las dos compartan curso.
    ///
    /// `COURSE_NONE` devuelve `None`: cuatro niveles lo comparten y ninguno es «el» suyo.
    #[must_use]
    pub fn entry_for_course(course: CourseId) -> Option<Self> {
        if matches!(course, CourseId::Castle) {
            return None;
        }

        let mut v = 0_u8;
        while (v as usize) < LEVEL_COUNT {
            if let Some(nivel) = Self::from_u8(v) {
                if nivel.course() == Some(course) {
                    return Some(nivel);
                }
            }
            v += 1;
        }
        None
    }

    /// Si es un nivel jugable de verdad.
    ///
    /// Los huecos de la referencia y el centinela no lo son.
    #[must_use]
    pub const fn is_playable(self) -> bool {
        self.folder().is_some()
    }

    /// Índice `0..10` en la sección `skyboxes` del blob según `GEO_BACKGROUND` de las 45 áreas
    /// (`levels/*/areas/*/geo.inc.c`, `DAT-15`, `TEX-11`), devolviendo `None` en áreas con
    /// `GEO_BACKGROUND_COLOR` (interiores, cavernas, iglú, barco hundido, submarino, TTC, PSS).
    #[must_use]
    pub const fn skybox_for_area(self, area: u8) -> Option<u8> {
        if (matches!(
            self,
            Self::Ccm
                | Self::Ddd
                | Self::Jrb
                | Self::Lll
                | Self::Sl
                | Self::Ssl
                | Self::Ttm
                | Self::Wdw
        ) && area >= 2)
            || (matches!(self, Self::Thi) && area == 3)
        {
            return None;
        }
        Some(match self {
            // 0: water (BACKGROUND_OCEAN_SKY)
            Self::Bob
            | Self::CastleGrounds
            | Self::CastleCourtyard
            | Self::Ddd
            | Self::Thi
            | Self::Ttm => 0,
            // 1: bitfs (BACKGROUND_FLAMING_SKY)
            Self::Lll | Self::Bitfs | Self::Bowser2 => 1,
            // 2: wdw (BACKGROUND_UNDERWATER_CITY)
            Self::Wdw => 2,
            // 3: cloud_floor (BACKGROUND_BELOW_CLOUDS)
            Self::Wf | Self::Rr | Self::Sa | Self::Totwc | Self::Wmotr => 3,
            // 4: ccm (BACKGROUND_SNOW_MOUNTAINS)
            Self::Ccm | Self::Sl => 4,
            // 5: ssl (BACKGROUND_DESERT)
            Self::Ssl => 5,
            // 6: bbh (BACKGROUND_HAUNTED)
            Self::Bbh => 6,
            // 7: bidw (BACKGROUND_GREEN_SKY)
            Self::Bitdw | Self::Bowser1 => 7,
            // 8: clouds (BACKGROUND_ABOVE_CLOUDS)
            Self::Jrb => 8,
            // 9: bits (BACKGROUND_PURPLE_SKY)
            Self::Bits | Self::Bowser3 => 9,
            _ => return None,
        })
    }

    /// Color sólido RGB565 para áreas que usan `GEO_BACKGROUND_COLOR(...)` en lugar de skybox
    /// (`0xC7FF` RGBA5551 -> `0xC7DF` en `TTC`, `0x0001` -> `0x0000` en interiores/cavernas).
    #[must_use]
    pub const fn solid_backdrop_for_area(self, area: u8) -> Option<u16> {
        if self.skybox_for_area(area).is_some() {
            return None;
        }
        Some(match self {
            Self::Ttc => 0xC7DF,
            _ => 0x0000,
        })
    }

    /// Par `(cenit_rgb565, horizonte_rgb565)` del cielo del nivel según `GEO_BACKGROUND` de SM64.
    #[must_use]
    pub const fn sky_gradient(self) -> (u16, u16) {
        const fn rgb(r: u8, g: u8, b: u8) -> u16 {
            (((r as u16) >> 3) << 11) | (((g as u16) >> 2) << 5) | ((b as u16) >> 3)
        }

        match self {
            // BACKGROUND_OCEAN_SKY / BELOW_CLOUDS / ABOVE_CLOUDS: azul cielo Mario 64 -> horizonte claro
            Self::Bob
            | Self::CastleGrounds
            | Self::CastleCourtyard
            | Self::Wf
            | Self::Jrb
            | Self::Thi
            | Self::Ttm
            | Self::Rr
            | Self::Totwc
            | Self::Wmotr
            | Self::Ending => (rgb(0x2E, 0x7E, 0xEB), rgb(0x9C, 0xD8, 0xFF)),
            // BACKGROUND_SNOW_MOUNTAINS: cielo alpino frío -> bruma nívea
            Self::Ccm | Self::Sl => (rgb(0x52, 0x94, 0xE8), rgb(0xE2, 0xF0, 0xFF)),
            // BACKGROUND_DESERT: azul cálido -> arena dorada en el horizonte
            Self::Ssl => (rgb(0x4C, 0x9A, 0xE6), rgb(0xF0, 0xD4, 0x8E)),
            // BACKGROUND_FLAMING_SKY: cielo volcánico rojizo -> resplandor ámbar de lava
            Self::Lll | Self::Bitfs | Self::Bowser2 => {
                (rgb(0x64, 0x16, 0x10), rgb(0xD8, 0x52, 0x18))
            }
            // BACKGROUND_HAUNTED: noche púrpura oscura
            Self::Bbh => (rgb(0x14, 0x0E, 0x28), rgb(0x36, 0x24, 0x52)),
            // BACKGROUND_GREEN_SKY /PURPLE_SKY (recorridos de Bowser)
            Self::Bitdw | Self::Bowser1 => (rgb(0x12, 0x2A, 0x22), rgb(0x38, 0x6A, 0x4E)),
            Self::Bits | Self::Bowser3 => (rgb(0x2A, 0x14, 0x44), rgb(0x6E, 0x3A, 0x8C)),
            // BACKGROUND_UNDERWATER_CITY / niveles acuáticos cerrados
            Self::Wdw | Self::Ddd | Self::Sa => (rgb(0x18, 0x4E, 0x8C), rgb(0x4E, 0x9E, 0xD4)),
            // Interiores y cavernas
            Self::CastleInside => (rgb(0x28, 0x24, 0x34), rgb(0x4A, 0x42, 0x58)),
            Self::Hmc | Self::Cotmc | Self::Vcutm => (rgb(0x14, 0x18, 0x22), rgb(0x2E, 0x36, 0x44)),
            Self::Ttc | Self::Pss => (rgb(0x1E, 0x1A, 0x2C), rgb(0x46, 0x3C, 0x5E)),
            _ => (rgb(0x2E, 0x7E, 0xEB), rgb(0x9C, 0xD8, 0xFF)),
        }
    }
}
