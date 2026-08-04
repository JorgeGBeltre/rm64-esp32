//! Menú de pausa in-game y selección de partida.
//!
//! Reimplementación en `no_std` de `ingame_menu.c:render_pause_courses_and_stars`.

/// Opciones del menú de pausa in-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PauseOption {
    /// Continuar la partida.
    #[default]
    Continue = 0,
    /// Salir del curso actual al castillo.
    ExitLevel = 1,
}

/// Estado del menú de pausa in-game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PauseMenu {
    /// Opción seleccionada.
    pub option: PauseOption,
    /// Si el juego está pausado.
    pub paused: bool,
}

impl PauseMenu {
    /// Alterna la pausa del juego al pulsar START.
    pub fn toggle(&mut self) {
        self.paused = !self.paused;
        if self.paused {
            self.option = PauseOption::Continue;
        }
    }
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
