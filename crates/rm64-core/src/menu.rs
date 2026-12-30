//! Menú de pausa in-game, selector rápido de los 15 cursos + etapas secretas y ranuras de partida.
//!
//! Reimplementación en `no_std` de `ingame_menu.c:render_pause_courses_and_stars`, enriquecida con
//! acceso directo a los jardines del Castillo, al vestíbulo interior del Castillo y a los 19
//! niveles principales/secretos de *Super Mario 64* para juego autónomo en ESP32-S3 y PC.

use rm64_assets::{DrawElement2D, Hud2DList};

use crate::level::LevelId;
use crate::{buttons, ControllerState};

/// Destino seleccionable desde el selector rápido de niveles del menú de pausa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DestinoRapido {
    /// Etiqueta compacta en mayúsculas para el HUD `240×160`.
    pub etiqueta: &'static [u8],
    /// Nivel de destino.
    pub nivel: LevelId,
    /// Área de entrada.
    pub area: u8,
    /// Nodo `WARP_NODE_*` de aparición inicial.
    pub nodo: u8,
}

/// Catálogo completo de cursos y niveles emblemáticos de *Super Mario 64*.
pub const DESTINOS_RAPIDOS: [DestinoRapido; 20] = [
    DestinoRapido {
        etiqueta: b"C01 BOB",
        nivel: LevelId::Bob,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C02 WF",
        nivel: LevelId::Wf,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C03 JRB",
        nivel: LevelId::Jrb,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C04 CCM",
        nivel: LevelId::Ccm,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C05 BBH",
        nivel: LevelId::Bbh,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C06 HMC",
        nivel: LevelId::Hmc,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C07 LLL",
        nivel: LevelId::Lll,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C08 SSL",
        nivel: LevelId::Ssl,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C09 DDD",
        nivel: LevelId::Ddd,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C10 SL",
        nivel: LevelId::Sl,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C11 WDW",
        nivel: LevelId::Wdw,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C12 TTM",
        nivel: LevelId::Ttm,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C13 THI",
        nivel: LevelId::Thi,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C14 TTC",
        nivel: LevelId::Ttc,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"C15 RR",
        nivel: LevelId::Rr,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"PSS SLIDE",
        nivel: LevelId::Pss,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"COURTYARD",
        nivel: LevelId::CastleCourtyard,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"BOWSER 1",
        nivel: LevelId::Bitdw,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"BOWSER 2",
        nivel: LevelId::Bitfs,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"BOWSER 3",
        nivel: LevelId::Bits,
        area: 1,
        nodo: 0x0A,
    },
];

/// Opciones del menú de pausa in-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PauseOption {
    /// Continuar la partida actual.
    #[default]
    Continue = 0,
    /// Volver al exterior del Castillo de Peach (`CastleGrounds` área 1, nodo `0x04`).
    ExitLevel = 1,
    /// Ir al vestíbulo interior del Castillo de Peach (`CastleInside` área 1, nodo `0x00`).
    CastleLobby = 2,
    /// Viajar directamente al curso seleccionado en `course_index`.
    WarpCourse = 3,
}

impl PauseOption {
    const fn from_index(idx: u8) -> Self {
        match idx % 4 {
            0 => Self::Continue,
            1 => Self::ExitLevel,
            2 => Self::CastleLobby,
            _ => Self::WarpCourse,
        }
    }

    const fn index(self) -> u8 {
        self as u8
    }
}

/// Estado del menú de pausa in-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PauseMenu {
    /// Opción seleccionada.
    pub option: PauseOption,
    /// Si el juego está pausado.
    pub paused: bool,
    /// Índice dentro de [`DESTINOS_RAPIDOS`].
    pub course_index: u8,
    /// Enfriamiento en frames para navegación por stick analógico.
    stick_cooldown: u8,
}

impl PauseMenu {
    /// Alterna la pausa del juego al pulsar START.
    pub fn toggle(&mut self) {
        self.paused = !self.paused;
        if self.paused {
            self.option = PauseOption::Continue;
            self.stick_cooldown = 8;
        }
    }

    /// Avanza al curso siguiente o anterior dentro de [`DESTINOS_RAPIDOS`].
    pub fn cycle_course(&mut self, delta: i8) {
        let n = DESTINOS_RAPIDOS.len() as i32;
        let next = (i32::from(self.course_index) + i32::from(delta)).rem_euclid(n);
        self.course_index = next as u8;
    }

    /// Procesa el mando mientras `self.paused == true`. Devuelve `Some((nivel, area, nodo))` si el
    /// jugador confirma un viaje de nivel.
    pub fn step_input(&mut self, input: &ControllerState) -> Option<(LevelId, u8, u8)> {
        if !self.paused {
            if input.just_pressed(buttons::START) {
                self.toggle();
            }
            return None;
        }

        if self.stick_cooldown > 0 {
            self.stick_cooldown -= 1;
        }

        if self.stick_cooldown == 0 {
            if input.stick_y > 36 {
                self.option = PauseOption::from_index(self.option.index().wrapping_add(3));
                self.stick_cooldown = 7;
            } else if input.stick_y < -36 {
                self.option = PauseOption::from_index(self.option.index().wrapping_add(1));
                self.stick_cooldown = 7;
            } else if input.stick_x > 36 {
                self.option = PauseOption::WarpCourse;
                self.cycle_course(1);
                self.stick_cooldown = 6;
            } else if input.stick_x < -36 {
                self.option = PauseOption::WarpCourse;
                self.cycle_course(-1);
                self.stick_cooldown = 6;
            }
        }

        if input.just_pressed(buttons::C_LEFT) {
            self.option = PauseOption::WarpCourse;
            self.cycle_course(-1);
        } else if input.just_pressed(buttons::C_RIGHT) {
            self.option = PauseOption::WarpCourse;
            self.cycle_course(1);
        } else if input.just_pressed(buttons::C_UP) {
            self.option = PauseOption::from_index(self.option.index().wrapping_add(3));
        } else if input.just_pressed(buttons::C_DOWN) {
            self.option = PauseOption::from_index(self.option.index().wrapping_add(1));
        }

        if input.just_pressed(buttons::B) {
            self.paused = false;
            return None;
        }

        if input.just_pressed(buttons::A) || input.just_pressed(buttons::START) {
            let confirmar_start_cierra =
                input.just_pressed(buttons::START) && self.option == PauseOption::Continue;
            self.paused = false;
            if confirmar_start_cierra {
                return None;
            }
            return match self.option {
                PauseOption::Continue => None,
                PauseOption::ExitLevel => Some((LevelId::CastleGrounds, 1, 0x04)),
                PauseOption::CastleLobby => Some((LevelId::CastleInside, 1, 0x00)),
                PauseOption::WarpCourse => {
                    let d = DESTINOS_RAPIDOS[(self.course_index as usize) % DESTINOS_RAPIDOS.len()];
                    Some((d.nivel, d.area, d.nodo))
                }
            };
        }

        None
    }

    /// Emite las líneas del menú de pausa centrado en el frame `240×160`.
    pub fn emit_2d_elements(&self, list: &mut Hud2DList) {
        if !self.paused {
            return;
        }

        escribir_texto(list, 96, 46, b"PAUSE");

        let filas: [(PauseOption, i16, &[u8]); 3] = [
            (PauseOption::Continue, 66, b"CONTINUE"),
            (PauseOption::ExitLevel, 82, b"CASTLE EXT"),
            (PauseOption::CastleLobby, 98, b"CASTLE INT"),
        ];
        for (opt, y, texto) in filas {
            if self.option == opt {
                escribir_texto(list, 44, y, b">");
            }
            escribir_texto(list, 58, y, texto);
        }

        let y_curso = 114;
        if self.option == PauseOption::WarpCourse {
            escribir_texto(list, 44, y_curso, b">");
        }
        escribir_texto(list, 58, y_curso, b"<");
        let dest = DESTINOS_RAPIDOS[(self.course_index as usize) % DESTINOS_RAPIDOS.len()];
        let fin_x = escribir_texto(list, 70, y_curso, dest.etiqueta);
        escribir_texto(list, fin_x + 4, y_curso, b">");
    }
}

/// Emite una cadena ASCII en mayúsculas sobre `Hud2DList` devolviendo la X final.
pub fn escribir_texto(list: &mut Hud2DList, mut x: i16, y: i16, texto: &[u8]) -> i16 {
    for &ch in texto {
        if ch != b' ' {
            list.push(DrawElement2D::Text {
                x,
                y,
                char_code: ch,
                scale: 1,
            });
        }
        x += 9;
    }
    x
}

/// Ranura de guardado seleccionada (Save Slot A, B, C, D).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SaveSlot {
    /// Ranura A.
    #[default]
    SlotA = 0,
    /// Ranura B.
    SlotB = 1,
    /// Ranura C.
    SlotC = 2,
    /// Ranura D.
    SlotD = 3,
}

/// Menú de selección de partida inicial.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SaveSelectMenu {
    /// Ranura de guardado resaltada.
    pub selected_slot: SaveSlot,
    /// Si el menú inicial está activo.
    pub active: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_pausa_navega_y_selecciona_curso_rapido() {
        let mut menu = PauseMenu::default();
        assert!(!menu.paused);

        let mut mem = ControllerState::memoria();
        assert_eq!(menu.step_input(&mem.siguiente(0, 0, buttons::START)), None);
        assert!(menu.paused);

        // Desplazar a la derecha selecciona `WarpCourse` y avanza a `C02 WF`.
        assert_eq!(
            menu.step_input(&mem.siguiente(0, 0, buttons::C_RIGHT)),
            None
        );
        assert_eq!(menu.option, PauseOption::WarpCourse);
        assert_eq!(menu.course_index, 1);

        // Confirmar con A devuelve `(LevelId::Wf, 1, 0x0A)` y cierra la pausa.
        let dest = menu.step_input(&mem.siguiente(0, 0, buttons::A));
        assert_eq!(dest, Some((LevelId::Wf, 1, 0x0A)));
        assert!(!menu.paused);
    }
}
