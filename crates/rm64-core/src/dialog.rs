//! Sistema de cuadros de diálogo de texto paginados.
//!
//! Reimplementación en `no_std` de `ingame_menu.c:create_dialog_box`.

/// ID de diálogo cuando no hay ninguno activo.
pub const DIALOG_NONE: i16 = -1;

/// Incremento angular por frame en giros de cabeza durante lecturas de diálogos.
pub const HEAD_TURN_STEP: u16 = 0x0400;

/// Estados de lectura de diálogos.
pub mod reading_states {
    /// Parada de tiempo (frame 2).
    pub const TIME_STOP: u16 = 2;
    /// Mirar hacia arriba (9 frames).
    pub const LOOK_UP_END: u16 = 9;
    /// Abrir caja de texto (frame 9).
    pub const OPEN_BOX: u16 = 9;
    /// Esperar interacción (frame 10).
    pub const WAIT: u16 = 10;
    /// Mirar hacia abajo (19 frames).
    pub const LOOK_DOWN_END: u16 = 19;
    /// Finalización (frame 25).
    pub const FINISH: u16 = 25;
}

/// Retorna el ID de diálogo correspondiente a la estrella obtenida.
#[must_use]
pub fn star_collection_dialog(prev_stars: &mut i16, num_stars: i16) -> i16 {
    if num_stars >= 8 && *prev_stars < 8 {
        *prev_stars = num_stars;
        143
    } else {
        DIALOG_NONE
    }
}

/// Cuadro de diálogo de texto in-game.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogBox {
    /// ID del mensaje de texto en el blob.
    pub dialog_id: u16,
    /// Página actual del diálogo (0-indexed).
    pub current_page: u8,
    /// Total de páginas del mensaje.
    pub total_pages: u8,
    /// Opción seleccionada si es una pregunta (0 = Sí, 1 = No).
    pub selected_choice: u8,
    /// Si el cuadro de diálogo está activo en pantalla.
    pub active: bool,
}

impl Default for DialogBox {
    fn default() -> Self {
        Self {
            dialog_id: 0,
            current_page: 0,
            total_pages: 1,
            selected_choice: 0,
            active: false,
        }
    }
}

impl DialogBox {
    /// Inicia la presentación de un cuadro de diálogo.
    pub fn open(&mut self, dialog_id: u16, total_pages: u8) {
        self.dialog_id = dialog_id;
        self.current_page = 0;
        self.total_pages = total_pages;
        self.selected_choice = 0;
        self.active = true;
    }

    /// Avanza a la siguiente página o cierra si es la última.
    pub fn advance_page(&mut self) -> bool {
        if self.current_page + 1 < self.total_pages {
            self.current_page += 1;
            false
        } else {
            self.active = false;
            true // Diálogo finalizado
        }
    }

    /// Cierra el cuadro de diálogo.
    pub fn close(&mut self) {
        self.active = false;
    }
}
