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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        Self::const_new()
    }
}

impl DialogBox {
    /// Constructor `const` sin asignaciones para estructuras en `.rodata` / PSRAM.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            dialog_id: 0,
            current_page: 0,
            total_pages: 1,
            selected_choice: 0,
            active: false,
        }
    }

    /// Devuelve `true` mientras el cuadro de diálogo está abierto.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.active
    }
    /// Inicia la presentación de un cuadro de diálogo.
    pub fn open(&mut self, dialog_id: u16, total_pages: u8) {
        self.dialog_id = dialog_id;
        self.current_page = 0;
        self.total_pages = total_pages;
        self.selected_choice = 0;
        self.active = true;
    }

    /// Inicia la presentación de un cuadro de diálogo calculando automáticamente sus páginas
    /// desde la tabla US `dialogs` del blob (`text/us/dialogs.h`).
    pub fn open_from_archive(
        &mut self,
        dialog_id: u16,
        archive: Option<&rm64_assets::AssetArchive<'_>>,
    ) {
        let pages =
            if let Some((bytes, lines_per_box)) = archive.and_then(|a| a.dialog_text(dialog_id)) {
                let total_lines = bytes.split(|&b| b == b'\n').count().max(1);
                let lpb = usize::from(lines_per_box.clamp(2, 5));
                total_lines.div_ceil(lpb).clamp(1, 32) as u8
            } else {
                1
            };
        self.open(dialog_id, pages);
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

    /// Renderiza la página activa del diálogo sobre `Hud2DList` (`240×160`).
    pub fn emit_2d_elements(
        &self,
        archive: Option<&rm64_assets::AssetArchive<'_>>,
        list: &mut rm64_assets::Hud2DList,
    ) {
        self.emit_2d_elements_with_var(archive, 0, list);
    }

    /// Igual que [`Self::emit_2d_elements`], interpolando `dialog_var` en el marcador `%`
    /// (`HUD-08`, `ingame_menu.c`: puertas de estrella `"You need % more Stars"`).
    pub fn emit_2d_elements_with_var(
        &self,
        archive: Option<&rm64_assets::AssetArchive<'_>>,
        dialog_var: i16,
        list: &mut rm64_assets::Hud2DList,
    ) {
        use rm64_assets::DrawElement2D;

        if !self.active {
            return;
        }
        list.push(DrawElement2D::Panel {
            x: 8,
            y: 96,
            w: 224,
            h: 58,
        });

        let Some((bytes, raw_lpb)) = archive.and_then(|a| a.dialog_text(self.dialog_id)) else {
            // Respaldo compacto sin blob.
            for (i, &ch) in b"DIALOG".iter().enumerate() {
                list.push(DrawElement2D::Text {
                    x: 16 + (i as i16) * 8,
                    y: 108,
                    char_code: ch,
                    scale: 0,
                });
            }
            return;
        };

        let lpb = usize::from(raw_lpb.clamp(2, 5));
        let start_line = usize::from(self.current_page) * lpb;
        for (row, line) in bytes
            .split(|&b| b == b'\n')
            .skip(start_line)
            .take(lpb)
            .enumerate()
        {
            let y = 102 + (row as i16) * 10;
            let mut x = 14_i16;
            let mut col = 0_usize;
            while col < line.len() && col < 29 {
                let is_bracket_pct = line[col] == b'[' && line.get(col + 1..col + 3) == Some(b"%]");
                if is_bracket_pct || line[col] == b'%' {
                    let mut buf = [0_u8; 6];
                    let digits = format_i16_decimal(dialog_var, &mut buf);
                    for &d in digits {
                        if x <= 222 {
                            list.push(DrawElement2D::Text {
                                x,
                                y,
                                char_code: d,
                                scale: 0,
                            });
                        }
                        x += 8;
                    }
                    col += if is_bracket_pct { 3 } else { 1 };
                    continue;
                }
                let ch = line[col];
                if ch != b' ' && x <= 222 {
                    list.push(DrawElement2D::Text {
                        x,
                        y,
                        char_code: ch,
                        scale: 0,
                    });
                }
                x += 8;
                col += 1;
            }
        }

        // Indicador de avance en la esquina inferior derecha (`>` si quedan páginas, `*` al final).
        let ind = if self.current_page + 1 < self.total_pages {
            b'>'
        } else {
            b'*'
        };
        list.push(DrawElement2D::Text {
            x: 220,
            y: 143,
            char_code: ind,
            scale: 0,
        });
    }
}

fn format_i16_decimal(val: i16, out: &mut [u8; 6]) -> &[u8] {
    if val == 0 {
        out[0] = b'0';
        return &out[..1];
    }
    let neg = val < 0;
    let mut mag = i32::from(val).unsigned_abs();
    let mut pos = out.len();
    while mag > 0 && pos > 0 {
        pos -= 1;
        out[pos] = b'0' + (mag % 10) as u8;
        mag /= 10;
    }
    if neg && pos > 0 {
        pos -= 1;
        out[pos] = b'-';
    }
    &out[pos..]
}
