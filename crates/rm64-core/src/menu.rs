//! Menú de pausa in-game, selector rápido de los 15 cursos + etapas secretas y ranuras de partida.
//!
//! Reimplementación en `no_std` de `ingame_menu.c:render_pause_courses_and_stars`, enriquecida con
//! acceso directo a los jardines del Castillo, al vestíbulo interior del Castillo y a los 19
//! niveles principales/secretos de *Super Mario 64* para juego autónomo en ESP32-S3 y PC.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    draw_flags, menu_models, AssetArchive, BackdropMode, DrawCmd, DrawElement2D, DrawList,
    Hud2DList, Layer, MaterialRef, MeshRef, MENU_MODEL_LEVEL, MODEL_LEVEL_GLOBAL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{Mat4, Vec3f, Vec3s};

use crate::audio::{SoundEffect, SoundMode};
use crate::goddard::emit_menu_hand_cursor;
use crate::level::LevelId;
use crate::save::{SaveFile, MAIN_COURSE_COUNT};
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

/// Catálogo completo de los 25 cursos y niveles de *Super Mario 64*.
pub const DESTINOS_RAPIDOS: [DestinoRapido; 25] = [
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
        etiqueta: b"WING CAP",
        nivel: LevelId::Totwc,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"METAL CAP",
        nivel: LevelId::Cotmc,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"VANISH CAP",
        nivel: LevelId::Vcutm,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"AQUARIUM",
        nivel: LevelId::Sa,
        area: 1,
        nodo: 0x0A,
    },
    DestinoRapido {
        etiqueta: b"RAINBOW W",
        nivel: LevelId::Wmotr,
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
    /// Constructor `const` sin huella en pila para inicialización directa en `.rodata` / PSRAM.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            option: PauseOption::Continue,
            paused: false,
            course_index: 0,
            stick_cooldown: 0,
        }
    }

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

impl SaveSlot {
    /// Convierte un índice `0..4` en [`SaveSlot`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v & 3 {
            0 => Self::SlotA,
            1 => Self::SlotB,
            2 => Self::SlotC,
            _ => Self::SlotD,
        }
    }

    /// Índice `0..4` de la ranura.
    #[must_use]
    pub const fn index(self) -> u8 {
        self as u8
    }

    /// Letra `'A'..'D'` de la ranura.
    #[must_use]
    pub const fn letter(self) -> u8 {
        b'A' + (self as u8)
    }
}

/// Subpágina activa de la sala 3D `File Select` (`src/menu/file_select.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FileSelectPage {
    /// Tablero principal con `MARIO A..D` y los 4 botones inferiores (`SCORE/COPY/ERASE/SOUND`).
    #[default]
    Main,
    /// Elegir qué archivo inspeccionar en `CHECK SCORE`.
    ScorePick,
    /// Tabla de estrellas y récords de monedas por curso de una ranura (`page` `0..2`).
    ScoreView {
        /// Ranura inspeccionada.
        slot: SaveSlot,
        /// Página `0` (cursos 1..8) o `1` (cursos 9..15).
        page: u8,
    },
    /// Elegir archivo origen para `COPY FILE`.
    CopySource,
    /// Elegir ranura vacía destino (`"COPY IT TO WHERE?"`).
    CopyDest {
        /// Ranura origen seleccionada.
        src: SaveSlot,
    },
    /// Elegir archivo a borrar (`ERASE FILE`).
    ErasePick,
    /// Confirmación `"SURE? YES / NO"` antes de borrar `slot`.
    EraseConfirm {
        /// Ranura candidata a borrado.
        slot: SaveSlot,
        /// Si el cursor apunta a `YES`.
        yes_selected: bool,
    },
    /// Selector 3D de modo de sonido (`STEREO / MONO / HEADSET`).
    SoundSelect,
}

/// Evento emitido por la sala 3D `File Select` hacia la plataforma / gestor de Flash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileSelectAction {
    /// Iniciar o continuar la partida en `SaveSlot`.
    StartGame(SaveSlot),
    /// Copiar los datos de `src` sobre la ranura vacía `dst`.
    CopySlot {
        /// Ranura origen.
        src: SaveSlot,
        /// Ranura destino vacía.
        dst: SaveSlot,
    },
    /// Borrar permanentemente la ranura `SaveSlot`.
    EraseSlot(SaveSlot),
    /// Cambiar el modo global de salida de audio (`Stereo`, `Mono`, `Headset`).
    SetSoundMode(SoundMode),
    /// Efecto de sonido de interfaz sin cambio de ranura.
    PlaySfx(SoundEffect),
}

/// Índice de los botones 3D del tablero principal de `File Select`.
const BTN_FILE_A: u8 = 0;
const BTN_SCORE: u8 = 4;
const BTN_COPY: u8 = 5;
const BTN_ERASE: u8 = 6;

/// Coordenadas `(x, y)` en el plano `z = -19000` de los 8 botones 3D (`file_select.c:1335-1398`).
const MAIN_MENU_BTN_POS: [(f32, f32); 8] = [
    (-6_400.0, 2_800.0),
    (1_500.0, 2_800.0),
    (-6_400.0, 0.0),
    (1_500.0, 0.0),
    (-6_400.0, -3_500.0),
    (-2_134.0, -3_500.0),
    (2_134.0, -3_500.0),
    (6_400.0, -3_500.0),
];

/// Cajas táctiles/cursor 2D en `240×160` `(x0, y0, x1, y1)` proyectadas desde `MAIN_MENU_BTN_POS`.
const MAIN_MENU_HITBOX_2D: [(i16, i16, i16, i16); 8] = [
    (24, 34, 114, 68),
    (124, 34, 216, 68),
    (24, 72, 114, 106),
    (124, 72, 216, 106),
    (20, 116, 66, 148),
    (72, 116, 118, 148),
    (124, 116, 170, 148),
    (176, 116, 222, 148),
];

/// Sala 3D oficial `SELECT FILE` (`MARIO A / B / C / D` + `SCORE / COPY / ERASE / SOUND`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SaveSelectMenu {
    /// Ranura de guardado resaltada.
    pub selected_slot: SaveSlot,
    /// Si el menú inicial está activo.
    pub active: bool,
    /// Estrellas registradas en cada una de las 4 ranuras `[A, B, C, D]`.
    pub slot_stars: [u8; 4],
    /// Máscara de 4 bits indicando qué ranuras existen (`SAVE_FLAG_FILE_EXISTS`).
    pub slot_exists_mask: u8,
    /// Subpágina activa (`Main`, `Score`, `Copy`, `Erase`, `Sound`).
    pub page: FileSelectPage,
    /// Botón `0..8` actualmente enfocado en el tablero principal.
    pub focused_button: u8,
    /// Modo de audio activo en el selector `SOUND`.
    pub sound_mode: SoundMode,
    /// Posición X del guante 3D en `240×160`.
    pub cursor_x: f32,
    /// Posición Y del guante 3D en `240×160`.
    pub cursor_y: f32,
    /// Temporizador de animación de clic del guante (`0..8`).
    pub click_timer: u8,
    /// Animación de zoom/giro de 16 fotogramas (`bhv_menu_button_growing_from_main_menu`).
    pub grow_timer: u8,
    /// Mensaje de estado temporal en la cabecera (`0` = por defecto, `1` = copiado, `2` = borrado, `3` = ocupado/vacío).
    pub banner_status: u8,
    /// Fotogramas restantes del mensaje temporal en la cabecera.
    pub banner_timer: u8,
    stick_cooldown: u8,
}

impl Default for SaveSelectMenu {
    fn default() -> Self {
        Self::new_active([0; 4])
    }
}

impl SaveSelectMenu {
    /// Crea el selector de archivos activo con el resumen de estrellas por ranura.
    #[must_use]
    pub const fn new_active(slot_stars: [u8; 4]) -> Self {
        let mut mask = 0_u8;
        let mut i = 0;
        while i < 4 {
            if slot_stars[i] > 0 {
                mask |= 1 << i;
            }
            i += 1;
        }
        Self {
            selected_slot: SaveSlot::SlotA,
            active: true,
            slot_stars,
            slot_exists_mask: mask,
            page: FileSelectPage::Main,
            focused_button: BTN_FILE_A,
            sound_mode: SoundMode::Stereo,
            cursor_x: 64.0,
            cursor_y: 52.0,
            click_timer: 0,
            grow_timer: 0,
            banner_status: 0,
            banner_timer: 0,
            stick_cooldown: 8,
        }
    }

    /// Sincroniza el resumen de estrellas y existencia desde las 4 `SaveFile` sin pisar el
    /// modo de sonido global de la consola (`MEN-08`).
    pub fn sync_files(&mut self, files: &[SaveFile; 4]) {
        let mut mask = 0_u8;
        for (i, f) in files.iter().enumerate() {
            self.slot_stars[i] = f.total_stars();
            if f.exists() || self.slot_stars[i] > 0 {
                mask |= 1 << i;
            }
        }
        self.slot_exists_mask = mask;
    }

    const fn slot_exists(&self, slot: SaveSlot) -> bool {
        (self.slot_exists_mask & (1 << slot.index())) != 0
    }

    fn snap_cursor_to_button(&mut self, btn: u8) {
        let (x0, y0, x1, y1) = MAIN_MENU_HITBOX_2D[(btn as usize) % 8];
        self.cursor_x = f32::from((x0 + x1) / 2);
        self.cursor_y = f32::from((y0 + y1) / 2);
    }

    /// Paso completo de la sala 3D `File Select` con soporte de submenús `SCORE/COPY/ERASE/SOUND`,
    /// cursor analógico de guante blanco y pulsación táctil directa en `240×160`.
    pub fn step_3d(
        &mut self,
        files: &[SaveFile; 4],
        input: &ControllerState,
        touch_tap_240x160: Option<(u8, u8)>,
    ) -> Option<FileSelectAction> {
        if !self.active {
            return None;
        }
        self.sync_files(files);

        if self.click_timer > 0 {
            self.click_timer -= 1;
        }
        if self.banner_timer > 0 {
            self.banner_timer -= 1;
            if self.banner_timer == 0 {
                self.banner_status = 0;
            }
        }
        if self.stick_cooldown > 0 {
            self.stick_cooldown -= 1;
        }

        // Animación de zoom de 16 fotogramas al abrir una partida `MARIO A..D`.
        if self.grow_timer > 0 {
            self.grow_timer += 1;
            if self.grow_timer >= 16 {
                self.grow_timer = 0;
                self.active = false;
                return Some(FileSelectAction::StartGame(self.selected_slot));
            }
            return None;
        }

        if input.just_pressed(buttons::B) && self.page != FileSelectPage::Main {
            self.page = match self.page {
                FileSelectPage::ScoreView { .. } => FileSelectPage::ScorePick,
                FileSelectPage::CopyDest { .. } => FileSelectPage::CopySource,
                FileSelectPage::EraseConfirm { .. } => FileSelectPage::ErasePick,
                _ => FileSelectPage::Main,
            };
            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
        }

        // Subpáginas modales (`EraseConfirm`, `SoundSelect`, `ScoreView`) consumen el mando y el
        // toque ANTES de la navegación de las 8 cajas del tablero principal (`MEN-07`, `FIR-21`).
        match self.page {
            FileSelectPage::EraseConfirm {
                slot,
                mut yes_selected,
            } => {
                if let Some((tx, ty)) = touch_tap_240x160 {
                    self.cursor_x = f32::from(tx).clamp(8.0, 232.0);
                    self.cursor_y = f32::from(ty).clamp(8.0, 152.0);
                    self.click_timer = 6;
                    // Cajas táctiles explícitas sobre `YES` (`x: 44..=108, y: 112..=148`) y
                    // `NO` (`x: 128..=192, y: 112..=148`); tocar fuera nunca borra (`FIR-21`).
                    if (112..=148).contains(&ty) {
                        if (44..=108).contains(&tx) {
                            self.page = FileSelectPage::ErasePick;
                            self.banner_status = 2;
                            self.banner_timer = 60;
                            return Some(FileSelectAction::EraseSlot(slot));
                        }
                        if (128..=192).contains(&tx) {
                            self.page = FileSelectPage::ErasePick;
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                    }
                    return None;
                }
                if input.just_pressed(buttons::C_LEFT | buttons::C_RIGHT)
                    || (self.stick_cooldown == 0 && input.stick_x.abs() > 36)
                {
                    yes_selected = !yes_selected;
                    self.stick_cooldown = 8;
                    self.page = FileSelectPage::EraseConfirm { slot, yes_selected };
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuMove));
                }
                if input.just_pressed(buttons::A | buttons::START) {
                    self.click_timer = 6;
                    self.page = FileSelectPage::ErasePick;
                    if yes_selected {
                        self.banner_status = 2;
                        self.banner_timer = 60;
                        return Some(FileSelectAction::EraseSlot(slot));
                    }
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
                return None;
            }
            FileSelectPage::SoundSelect => {
                if let Some((tx, ty)) = touch_tap_240x160 {
                    self.cursor_x = f32::from(tx).clamp(8.0, 232.0);
                    self.cursor_y = f32::from(ty).clamp(8.0, 152.0);
                    self.click_timer = 6;
                    if (44..=104).contains(&ty) {
                        let idx = if tx < 84 {
                            0
                        } else if tx < 156 {
                            1
                        } else {
                            2
                        };
                        self.sound_mode = SoundMode::from_u8(idx);
                        self.page = FileSelectPage::Main;
                        return Some(FileSelectAction::SetSoundMode(self.sound_mode));
                    }
                    if ty >= 112 && (64..=176).contains(&tx) {
                        self.page = FileSelectPage::Main;
                        return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                    }
                    return None;
                }
                if input.just_pressed(buttons::C_LEFT)
                    || (self.stick_cooldown == 0 && input.stick_x < -36)
                {
                    self.sound_mode = SoundMode::from_u8((self.sound_mode as u8 + 2) % 3);
                    self.stick_cooldown = 7;
                    return Some(FileSelectAction::SetSoundMode(self.sound_mode));
                }
                if input.just_pressed(buttons::C_RIGHT)
                    || (self.stick_cooldown == 0 && input.stick_x > 36)
                {
                    self.sound_mode = SoundMode::from_u8((self.sound_mode as u8 + 1) % 3);
                    self.stick_cooldown = 7;
                    return Some(FileSelectAction::SetSoundMode(self.sound_mode));
                }
                if input.just_pressed(buttons::A | buttons::START) {
                    self.click_timer = 6;
                    self.page = FileSelectPage::Main;
                    return Some(FileSelectAction::SetSoundMode(self.sound_mode));
                }
                return None;
            }
            FileSelectPage::ScoreView { slot, page } => {
                if input.just_pressed(buttons::L | buttons::R | buttons::C_LEFT | buttons::C_RIGHT)
                {
                    self.page = FileSelectPage::ScoreView {
                        slot,
                        page: (page + 1) % 2,
                    };
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuMove));
                }
                if input.just_pressed(buttons::A | buttons::START) || touch_tap_240x160.is_some() {
                    self.page = if page == 1 {
                        FileSelectPage::ScorePick
                    } else {
                        FileSelectPage::ScoreView {
                            slot,
                            page: (page + 1) % 2,
                        }
                    };
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
                return None;
            }
            _ => {}
        }

        // Movimiento suave del guante con el stick o salto directo al tocar un botón 3D (`FIR-21`).
        let mut clicked = input.just_pressed(buttons::A | buttons::START);
        if let Some((tx, ty)) = touch_tap_240x160 {
            self.cursor_x = f32::from(tx).clamp(8.0, 232.0);
            self.cursor_y = f32::from(ty).clamp(8.0, 152.0);
            self.click_timer = 6;
            let mut hit_button = false;
            for (bi, &(x0, y0, x1, y1)) in MAIN_MENU_HITBOX_2D.iter().enumerate() {
                if i16::from(tx) >= x0
                    && i16::from(tx) <= x1
                    && i16::from(ty) >= y0
                    && i16::from(ty) <= y1
                {
                    self.focused_button = bi as u8;
                    if bi < 4 {
                        self.selected_slot = SaveSlot::from_u8(bi as u8);
                    }
                    hit_button = true;
                    break;
                }
            }
            clicked = hit_button;
        } else if self.stick_cooldown == 0 {
            let mut moved = false;
            if input.stick_x > 36 || input.just_pressed(buttons::C_RIGHT) {
                self.focused_button = match self.focused_button {
                    0 => 1,
                    1 => 0,
                    2 => 3,
                    3 => 2,
                    b => 4 + ((b - 4 + 1) & 3),
                };
                moved = true;
            } else if input.stick_x < -36 || input.just_pressed(buttons::C_LEFT) {
                self.focused_button = match self.focused_button {
                    0 => 1,
                    1 => 0,
                    2 => 3,
                    3 => 2,
                    b => 4 + ((b - 4 + 3) & 3),
                };
                moved = true;
            } else if input.stick_y < -36 || input.just_pressed(buttons::C_DOWN) {
                self.focused_button = match self.focused_button {
                    0 => 2,
                    1 => 3,
                    2 => 4,
                    3 => 6,
                    4 | 5 => 0,
                    _ => 1,
                };
                moved = true;
            } else if input.stick_y > 36 || input.just_pressed(buttons::C_UP) {
                self.focused_button = match self.focused_button {
                    0 => 4,
                    1 => 6,
                    2 => 0,
                    3 => 1,
                    4 | 5 => 2,
                    _ => 3,
                };
                moved = true;
            }
            if moved {
                if self.focused_button < 4 {
                    self.selected_slot = SaveSlot::from_u8(self.focused_button);
                }
                self.snap_cursor_to_button(self.focused_button);
                self.stick_cooldown = 7;
                return Some(FileSelectAction::PlaySfx(SoundEffect::MenuMove));
            }
        }

        match self.page {
            FileSelectPage::Main => {
                if clicked {
                    self.click_timer = 6;
                    match self.focused_button {
                        b @ 0..=3 => {
                            self.selected_slot = SaveSlot::from_u8(b);
                            self.grow_timer = 1;
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MarioOkeyDokey));
                        }
                        BTN_SCORE => {
                            self.page = FileSelectPage::ScorePick;
                            self.focused_button = self.selected_slot.index();
                            self.snap_cursor_to_button(self.focused_button);
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        BTN_COPY => {
                            self.page = FileSelectPage::CopySource;
                            self.focused_button = self.selected_slot.index();
                            self.snap_cursor_to_button(self.focused_button);
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        BTN_ERASE => {
                            self.page = FileSelectPage::ErasePick;
                            self.focused_button = self.selected_slot.index();
                            self.snap_cursor_to_button(self.focused_button);
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        _ => {
                            self.page = FileSelectPage::SoundSelect;
                            self.stick_cooldown = 0;
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                    }
                }
            }
            FileSelectPage::ScorePick => {
                if clicked {
                    if self.focused_button < 4 {
                        let slot = SaveSlot::from_u8(self.focused_button);
                        if self.slot_exists(slot) {
                            self.page = FileSelectPage::ScoreView { slot, page: 0 };
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        self.banner_status = 3;
                        self.banner_timer = 45;
                        return Some(FileSelectAction::PlaySfx(SoundEffect::MenuBuzz));
                    }
                    self.page = FileSelectPage::Main;
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
            }
            FileSelectPage::CopySource => {
                if clicked {
                    if self.focused_button < 4 {
                        let src = SaveSlot::from_u8(self.focused_button);
                        if self.slot_exists(src) {
                            self.page = FileSelectPage::CopyDest { src };
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        self.banner_status = 3;
                        self.banner_timer = 45;
                        return Some(FileSelectAction::PlaySfx(SoundEffect::MenuBuzz));
                    }
                    self.page = FileSelectPage::Main;
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
            }
            FileSelectPage::CopyDest { src } => {
                if clicked {
                    if self.focused_button < 4 {
                        let dst = SaveSlot::from_u8(self.focused_button);
                        if !self.slot_exists(dst) {
                            self.page = FileSelectPage::CopySource;
                            self.banner_status = 1;
                            self.banner_timer = 60;
                            return Some(FileSelectAction::CopySlot { src, dst });
                        }
                        self.banner_status = 3;
                        self.banner_timer = 45;
                        return Some(FileSelectAction::PlaySfx(SoundEffect::MenuBuzz));
                    }
                    self.page = FileSelectPage::Main;
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
            }
            FileSelectPage::ErasePick => {
                if clicked {
                    if self.focused_button < 4 {
                        let slot = SaveSlot::from_u8(self.focused_button);
                        if self.slot_exists(slot) {
                            self.page = FileSelectPage::EraseConfirm {
                                slot,
                                yes_selected: false,
                            };
                            self.stick_cooldown = 0;
                            return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                        }
                        self.banner_status = 3;
                        self.banner_timer = 45;
                        return Some(FileSelectAction::PlaySfx(SoundEffect::MenuBuzz));
                    }
                    self.page = FileSelectPage::Main;
                    return Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm));
                }
            }
            FileSelectPage::EraseConfirm { .. }
            | FileSelectPage::SoundSelect
            | FileSelectPage::ScoreView { .. } => {}
        }

        None
    }

    /// Avanza un frame de entrada simple; devuelve `Some(SaveSlot)` cuando el jugador confirma `MARIO A..D`.
    pub fn step_input(&mut self, input: &ControllerState) -> Option<SaveSlot> {
        let dummy = [SaveFile::default(); 4];
        let mut files = dummy;
        for (i, &stars) in self.slot_stars.iter().enumerate() {
            if stars > 0 {
                files[i].collect_star(0, 0);
            }
        }
        match self.step_3d(&files, input, None) {
            Some(FileSelectAction::StartGame(slot)) => Some(slot),
            _ => None,
        }
    }

    /// Procesa un toque apaisado `480×320` en la sala `File Select`.
    pub fn tap_landscape(&mut self, xl: u16, yl: u16) -> Option<SaveSlot> {
        if !self.active {
            return None;
        }
        let x = (xl / 2).min(239) as u8;
        let y = (yl / 2).min(159) as u8;
        // Compatibilidad con las coordenadas de fila clásicas y con las 8 cajas 3D.
        for (bi, &(x0, y0, x1, y1)) in MAIN_MENU_HITBOX_2D.iter().take(4).enumerate() {
            if i16::from(x) >= x0 && i16::from(x) <= x1 && i16::from(y) >= y0 && i16::from(y) <= y1
            {
                let slot = SaveSlot::from_u8(bi as u8);
                self.selected_slot = slot;
                self.active = false;
                return Some(slot);
            }
        }
        if (24..=216).contains(&(xl / 2)) && (86..=150).contains(&(yl / 2)) {
            let row = (((yl / 2) - 86) / 16).min(3) as u8;
            let slot = SaveSlot::from_u8(row);
            self.selected_slot = slot;
            self.active = false;
            return Some(slot);
        }
        None
    }

    /// Construye la escena 3D oficial de `levels/menu/script.c` (`geo_menu_file_select_strings_and_menu_cursor`):
    /// pared amarilla biselada `YELLOW_FILE_BUTTON`, los 8 botones 3D, etiquetas y guante 3D.
    /// Devuelve `(camera_view, camera_proj)`.
    pub fn emit_3d_scene(
        &self,
        archive: Option<&AssetArchive<'_>>,
        files: &[SaveFile; 4],
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        list.clear();
        list.backdrop = BackdropMode::SolidColor(0x0001);
        let view = Mat4::look_at(Vec3f::new(0.0, 0.0, 1_000.0), Vec3f::ZERO, 0);
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 25_000.0, 1.0);

        if let Some(archive) = archive {
            // 1. Fondo biselado 3D según la página activa (`YELLOW/GREEN/BLUE/RED/PURPLE`).
            let bg_model = match self.page {
                FileSelectPage::Main => menu_models::YELLOW_FILE_BUTTON,
                FileSelectPage::ScorePick | FileSelectPage::ScoreView { .. } => {
                    menu_models::GREEN_SCORE_BUTTON
                }
                FileSelectPage::CopySource | FileSelectPage::CopyDest { .. } => {
                    menu_models::BLUE_COPY_BUTTON
                }
                FileSelectPage::ErasePick | FileSelectPage::EraseConfirm { .. } => {
                    menu_models::RED_ERASE_BUTTON
                }
                FileSelectPage::SoundSelect => menu_models::PURPLE_SOUND_BUTTON,
            };
            push_menu_model(
                archive,
                list,
                bg_model,
                Vec3f::new(0.0, 0.0, -19_000.0),
                Vec3s::new(0, -0x8000, 0),
                9.0,
            );

            match self.page {
                FileSelectPage::ScoreView { .. } => {}
                FileSelectPage::SoundSelect => {
                    for (idx, x) in [(-5_200.0_f32), 0.0, 5_200.0].into_iter().enumerate() {
                        let sel = (self.sound_mode as usize) == idx;
                        push_menu_model(
                            archive,
                            list,
                            menu_models::GENERIC_BUTTON,
                            Vec3f::new(x, 600.0, if sel { -17_800.0 } else { -18_600.0 }),
                            Vec3s::ZERO,
                            1.05,
                        );
                    }
                    push_menu_model(
                        archive,
                        list,
                        menu_models::YELLOW_FILE_BUTTON,
                        Vec3f::new(0.0, -3_600.0, -18_600.0),
                        Vec3s::ZERO,
                        1.0,
                    );
                }
                _ => {
                    // Los 4 botones 3D `MARIO A..D` + los 4 botones inferiores.
                    let button_models: [u8; 8] = [
                        if files[0].exists() || self.slot_stars[0] > 0 {
                            menu_models::MARIO_SAVE_BUTTON_FADE
                        } else {
                            menu_models::MARIO_NEW_BUTTON_FADE
                        },
                        if files[1].exists() || self.slot_stars[1] > 0 {
                            menu_models::MARIO_SAVE_BUTTON_FADE
                        } else {
                            menu_models::MARIO_NEW_BUTTON_FADE
                        },
                        if files[2].exists() || self.slot_stars[2] > 0 {
                            menu_models::MARIO_SAVE_BUTTON_FADE
                        } else {
                            menu_models::MARIO_NEW_BUTTON_FADE
                        },
                        if files[3].exists() || self.slot_stars[3] > 0 {
                            menu_models::MARIO_SAVE_BUTTON_FADE
                        } else {
                            menu_models::MARIO_NEW_BUTTON_FADE
                        },
                        menu_models::GREEN_SCORE_BUTTON,
                        menu_models::BLUE_COPY_BUTTON,
                        menu_models::RED_ERASE_BUTTON,
                        menu_models::PURPLE_SOUND_BUTTON,
                    ];

                    for (bi, &model_id) in button_models.iter().enumerate() {
                        let (mut bx, mut by) = MAIN_MENU_BTN_POS[bi];
                        let mut bz = -18_600.0_f32;
                        let mut rot = Vec3s::ZERO;

                        if self.focused_button == bi as u8 {
                            bz += 450.0;
                        }
                        if self.grow_timer > 0 && bi == self.selected_slot.index() as usize {
                            let t = f32::from(self.grow_timer);
                            bx *= 1.0 - t / 16.0;
                            by *= 1.0 - t / 16.0;
                            bz += t * 1_050.0;
                            let yaw = (i32::from(self.grow_timer) * 0x800) as i16;
                            let pitch = if self.grow_timer < 8 {
                                (i32::from(self.grow_timer) * 0x800) as i16
                            } else {
                                (i32::from(16 - self.grow_timer) * 0x800) as i16
                            };
                            rot = Vec3s::new(pitch, yaw, 0);
                        }
                        push_menu_model(archive, list, model_id, Vec3f::new(bx, by, bz), rot, 1.0);
                    }
                }
            }

            // 3. Guante blanco 3D (`dl_menu_idle_hand` / `dl_menu_grabbing_hand`).
            emit_menu_hand_cursor(
                archive,
                list,
                self.cursor_x,
                self.cursor_y,
                self.click_timer > 0,
            );
        }

        // 4. Textos 2D sobre los botones 3D y tablas de puntuación.
        self.emit_3d_overlay_strings(files, &mut list.hud_2d);
        (view, proj)
    }

    fn emit_3d_overlay_strings(&self, files: &[SaveFile; 4], hud: &mut Hud2DList) {
        let title: &[u8] = match (self.banner_status, self.page) {
            (1, _) => b"COPYING COMPLETED",
            (2, _) => b"FILE JUST ERASED",
            (3, _) => b"NO VALID SLOT HERE",
            (_, FileSelectPage::Main) => b"SELECT FILE",
            (_, FileSelectPage::ScorePick) => b"CHECK FILE",
            (_, FileSelectPage::ScoreView { .. }) => b"COURSE SCORES",
            (_, FileSelectPage::CopySource) => b"COPY FILE",
            (_, FileSelectPage::CopyDest { .. }) => b"COPY IT TO WHERE?",
            (_, FileSelectPage::ErasePick) => b"ERASE FILE",
            (_, FileSelectPage::EraseConfirm { .. }) => b"SURE?  YES / NO",
            (_, FileSelectPage::SoundSelect) => b"SOUND SELECT",
        };
        let tx = (120 - (title.len() as i16 * 4)).max(12);
        escribir_texto_compacto(hud, tx, 14, title);

        match self.page {
            FileSelectPage::ScoreView { slot, page } => {
                let f = &files[slot.index() as usize];
                let head = [
                    b'M',
                    b'A',
                    b'R',
                    b'I',
                    b'O',
                    b' ',
                    slot.letter(),
                    b' ',
                    b'*',
                ];
                let x_after = escribir_texto_compacto(hud, 24, 28, &head);
                escribir_numero(hud, x_after + 2, 28, f.total_stars());
                escribir_texto_compacto(hud, 134, 28, b"SECRET *");
                escribir_numero(hud, 202, 28, f.castle_secret_stars());

                let start_c = usize::from(page) * 8;
                let end_c = (start_c + 8).min(MAIN_COURSE_COUNT);
                for (row, c_idx) in (start_c..end_c).enumerate() {
                    let y = 44 + (row as i16) * 12;
                    let etiqueta = DESTINOS_RAPIDOS[c_idx].etiqueta;
                    escribir_texto_compacto(hud, 18, y, &etiqueta[..etiqueta.len().min(8)]);
                    // 6 estrellas + estrella de 100 monedas.
                    let mut mask_txt = [b'-'; 7];
                    for (s, cell) in mask_txt.iter_mut().enumerate() {
                        if f.has_star(c_idx, s) {
                            *cell = b'*';
                        }
                    }
                    escribir_texto_compacto(hud, 94, y, &mask_txt);
                    escribir_texto_compacto(hud, 162, y, b"C:");
                    escribir_numero(hud, 180, y, f.coin_score(c_idx));
                }
                escribir_texto_compacto(hud, 36, 144, b"A:NEXT PAGE   B:RETURN");
            }
            FileSelectPage::SoundSelect => {
                let modes: [(SoundMode, i16, &[u8]); 3] = [
                    (SoundMode::Stereo, 24, b"STEREO"),
                    (SoundMode::Mono, 98, b"MONO"),
                    (SoundMode::Headset, 160, b"HEADSET"),
                ];
                for (m, x, label) in modes {
                    if self.sound_mode == m {
                        escribir_texto_compacto(hud, x - 8, 72, b">");
                    }
                    escribir_texto_compacto(hud, x, 72, label);
                }
                escribir_texto_compacto(hud, 88, 132, b"RETURN");
            }
            _ => {
                // Etiquetas sobre los 4 bloques `MARIO A..D` y los 4 botones inferiores.
                let coords: [(i16, i16); 4] = [(64, 42), (162, 42), (64, 80), (162, 80)];
                for i in 0..4_u8 {
                    let slot = SaveSlot::from_u8(i);
                    let (lx, ly) = coords[i as usize];
                    let header = [b'M', b'A', b'R', b'I', b'O', b' ', slot.letter()];
                    escribir_texto_compacto(hud, lx, ly, &header);
                    let exists = files[i as usize].exists() || self.slot_stars[i as usize] > 0;
                    if exists {
                        escribir_texto_compacto(hud, lx, ly + 12, b"*");
                        escribir_numero(
                            hud,
                            lx + 12,
                            ly + 12,
                            files[i as usize]
                                .total_stars()
                                .max(self.slot_stars[i as usize]),
                        );
                    } else {
                        escribir_texto_compacto(hud, lx + 4, ly + 12, b"NEW");
                    }
                }
                if let FileSelectPage::EraseConfirm { yes_selected, .. } = self.page {
                    escribir_texto_compacto(
                        hud,
                        56,
                        126,
                        if yes_selected { b">YES" } else { b" YES" },
                    );
                    escribir_texto_compacto(
                        hud,
                        140,
                        126,
                        if !yes_selected { b">NO" } else { b" NO" },
                    );
                } else {
                    escribir_texto_compacto(hud, 24, 136, b"SCORE");
                    escribir_texto_compacto(hud, 78, 136, b"COPY");
                    escribir_texto_compacto(hud, 126, 136, b"ERASE");
                    escribir_texto_compacto(
                        hud,
                        178,
                        136,
                        match self.sound_mode {
                            SoundMode::Stereo => b"STEREO",
                            SoundMode::Mono => b"MONO",
                            SoundMode::Headset => b"HEADSET",
                        },
                    );
                }
            }
        }
    }

    /// Superposición 2D compacta de respaldo cuando no se renderiza la sala 3D independiente.
    pub fn emit_2d_elements(&self, list: &mut Hud2DList) {
        if !self.active {
            return;
        }
        list.push(DrawElement2D::Panel {
            x: 24,
            y: 68,
            w: 192,
            h: 86,
        });
        escribir_texto_compacto(list, 44, 74, b"SELECT FILE  A/B/C/D");

        for i in 0..4_u8 {
            let slot = SaveSlot::from_u8(i);
            let y = 88 + i16::from(i) * 16;
            if slot == self.selected_slot {
                escribir_texto(list, 34, y, b">");
            }
            let etiqueta = [b'M', b'A', b'R', b'I', b'O', b' ', slot.letter()];
            escribir_texto(list, 48, y, &etiqueta);
            escribir_texto(list, 138, y, b"*");
            escribir_numero(list, 152, y, self.slot_stars[i as usize]);
        }
    }
}

fn escribir_numero(list: &mut Hud2DList, mut x: i16, y: i16, valor: u8) -> i16 {
    let centenas = valor / 100;
    let decenas = (valor / 10) % 10;
    let unidades = valor % 10;
    if centenas > 0 {
        list.push(DrawElement2D::Text {
            x,
            y,
            char_code: centenas,
            scale: 1,
        });
        x += 9;
    }
    if centenas > 0 || decenas > 0 {
        list.push(DrawElement2D::Text {
            x,
            y,
            char_code: decenas,
            scale: 1,
        });
        x += 9;
    }
    list.push(DrawElement2D::Text {
        x,
        y,
        char_code: unidades,
        scale: 1,
    });
    x + 9
}

fn push_menu_model(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    model_id: u8,
    pos: Vec3f,
    rot: Vec3s,
    scale: f32,
) {
    let Some(parts) = archive.model_exact(MENU_MODEL_LEVEL, model_id) else {
        return;
    };
    let rot_m = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, rot);
    let pos_m = Mat4::from_translation(pos.x, pos.y, pos.z);
    for part in parts {
        let s = ((f32::from(part.scale_q8) / 256.0) * scale)
            / f32::from(rm64_assets::ModelPart::ROT_Q14_ONE);
        let mut local = Mat4::IDENTITY;
        for (fila_l, fila_r) in local.0.iter_mut().take(3).zip(part.rot_q14.iter()) {
            for (celda_l, &q) in fila_l.iter_mut().take(3).zip(fila_r.iter()) {
                *celda_l = f32::from(q) * s;
            }
        }
        local.0[3][0] = f32::from(part.offset[0]) * scale;
        local.0[3][1] = f32::from(part.offset[1]) * scale;
        local.0[3][2] = f32::from(part.offset[2]) * scale;
        let world = local.mul_affine(&rot_m).mul_affine(&pos_m);
        list.push(DrawCmd {
            transform: world.0,
            mesh: MeshRef(part.mesh),
            material: MaterialRef(0),
            room: 0,
            layer: menu_layer(part.layer),
            flags: 0,
        });
    }
}

const fn menu_layer(n: u8) -> Layer {
    match n {
        0 => Layer::Force,
        2 => Layer::OpaqueDecal,
        3 => Layer::OpaqueInter,
        4 => Layer::Alpha,
        5 => Layer::Transparent,
        6 => Layer::TransparentDecal,
        7 => Layer::TransparentInter,
        _ => Layer::Opaque,
    }
}

/// IDs globales de `MODEL_TRANSPARENT_STAR` y `MODEL_STAR` (`include/model_ids.h`).
const MODEL_TRANSPARENT_STAR_ID: u8 = 0x79;
const MODEL_STAR_ID: u8 = 0x7A;

/// Sala 3D de selección de estrella (`STAR 1..6`, `src/menu/star_select.c`) al entrar en los 15 cursos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActSelectMenu {
    /// Si el selector de acto está abierto.
    pub active: bool,
    /// Curso principal `0..15` (`COURSE_BOB - 1` .. `COURSE_RR - 1`).
    pub course_idx: u8,
    /// Índice de estrella seleccionada `0..6` (`Act 1..6`).
    pub selected_act: u8,
    /// Número `1..=6` de la primera misión pendiente (`sInitSelectedActNum` en `star_select.c`).
    pub init_selected_act: u8,
    /// Posición actual dentro de la sublista de estrellas elegibles (`sSelectableStarIndex`).
    pub selectable_idx: u8,
    /// Número de estrellas visibles en fila (`1..=6`, según `bhv_act_selector_init`).
    pub visible_stars: u8,
    /// Máscara de 7 bits de estrellas ya conseguidas en este curso (bit 6 = 100 monedas).
    pub star_flags: u8,
    /// Récord de monedas del curso (`MY SCORE`).
    pub coin_high_score: u8,
    /// Contador de fotogramas de animación en la sala blanca 3D.
    pub frame: u16,
    /// Escala animada `1.0..=1.3` de cada una de las 6 estrellas (`oStarSelectorSize`).
    pub star_scales: [f32; 6],
    /// Giro `oFaceAngleYaw` de cada estrella (`+0x800`/frame en la seleccionada).
    pub star_yaws: [i16; 6],
    stick_cooldown: u8,
}

impl Default for ActSelectMenu {
    fn default() -> Self {
        Self::const_new()
    }
}

impl ActSelectMenu {
    /// Constructor `const` sin huella en pila para inicialización directa en Octal PSRAM.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            active: false,
            course_idx: 0,
            selected_act: 0,
            init_selected_act: 1,
            selectable_idx: 0,
            visible_stars: 1,
            star_flags: 0,
            coin_high_score: 0,
            frame: 0,
            star_scales: [1.0; 6],
            star_yaws: [0; 6],
            stick_cooldown: 0,
        }
    }

    /// Abre el selector para `course_id` (`1..=15`) calculando `visible_stars` y la estrella inicial
    /// con la misma regla exacta de `star_select.c:bhv_act_selector_init`.
    pub fn open(&mut self, course_id_1based: u8, star_flags: u8) {
        self.open_with_coins(course_id_1based, star_flags, 0);
    }

    /// Abre el selector con el récord de monedas `coin_high_score` del curso.
    pub fn open_with_coins(&mut self, course_id_1based: u8, star_flags: u8, coin_high_score: u8) {
        if !(1..=15).contains(&course_id_1based) {
            self.active = false;
            return;
        }
        self.course_idx = course_id_1based - 1;
        self.star_flags = star_flags;
        self.coin_high_score = coin_high_score;

        let obtained_6 = (star_flags & 0x3F).count_ones() as u8;
        let mut counted = 0_u8;
        let mut vis = 0_u8;
        let mut init_act_1based: u8 = 0;
        let mut init_sel_idx: u8 = 0;

        while counted < obtained_6 && vis < 6 {
            if (star_flags & (1 << vis)) != 0 {
                counted += 1;
            } else if init_act_1based == 0 {
                init_act_1based = vis + 1;
                init_sel_idx = counted;
            }
            vis += 1;
        }
        if vis == obtained_6 && vis < 6 {
            init_act_1based = vis + 1;
            init_sel_idx = vis;
            vis += 1;
        }
        if obtained_6 == 6 {
            vis = 6;
            init_act_1based = 6;
            init_sel_idx = 5;
        }
        if init_act_1based == 0 {
            init_act_1based = 1;
            init_sel_idx = 0;
        }
        self.visible_stars = vis.clamp(1, 6);
        self.init_selected_act = init_act_1based.clamp(1, 6);
        self.selectable_idx = init_sel_idx;
        self.selected_act = (self.init_selected_act - 1).min(self.visible_stars - 1);
        self.frame = 0;
        self.star_scales = [1.0; 6];
        self.star_yaws = [0; 6];
        self.stick_cooldown = 8;
        self.active = true;
    }

    const fn is_star_selectable(&self, idx: u8) -> bool {
        let obtained_6 = (self.star_flags & 0x3F).count_ones() as u8;
        obtained_6 == 6 || (self.star_flags & (1 << idx)) != 0 || idx + 1 == self.init_selected_act
    }

    /// Calcula `sLoadedActNum` (`star_select.c:447-451`): elegir una estrella posterior a la
    /// primera pendiente carga el acto de `sInitSelectedActNum`.
    #[inline]
    #[must_use]
    pub const fn loaded_act_num(&self) -> u8 {
        if self.init_selected_act > self.selected_act {
            self.selected_act + 1
        } else {
            self.init_selected_act
        }
    }

    fn resolve_selected_from_selectable(&mut self) {
        let obtained_6 = (self.star_flags & 0x3F).count_ones() as u8;
        let vis = self.visible_stars.clamp(1, 6);
        if obtained_6 == 6 {
            self.selected_act = self.selectable_idx.min(vis - 1);
            return;
        }
        let mut rem = self.selectable_idx;
        for i in 0..vis {
            if self.is_star_selectable(i) {
                if rem == 0 {
                    self.selected_act = i;
                    return;
                }
                rem -= 1;
            }
        }
    }

    /// Selección táctil directa en coordenadas `240×160` sobre las estrellas 3D o el cartel inferior (`FIR-02`).
    pub fn tap_240x160(&mut self, tx: u8, ty: u8) -> Option<u8> {
        if !self.active {
            return None;
        }
        let vis = self.visible_stars.clamp(1, 6);
        if (26..=92).contains(&ty) {
            let vis_i = i32::from(vis);
            let mut best: Option<(u8, i32)> = None;
            for i in 0..vis {
                let x_world = (vis_i - 1) * -75 + i32::from(i) * 152;
                let sx = 120 + (x_world * 120) / 718;
                let dx = (i32::from(tx) - sx).abs();
                if dx <= 13 && best.is_none_or(|(_, bd)| dx < bd) {
                    best = Some((i, dx));
                }
            }
            if let Some((idx, _)) = best {
                if !self.is_star_selectable(idx) {
                    return None;
                }
                if self.selected_act == idx {
                    self.active = false;
                    return Some(self.loaded_act_num());
                }
                // Sincronizar `selectable_idx` con `idx`.
                let mut rank = 0_u8;
                for i in 0..idx {
                    if self.is_star_selectable(i) {
                        rank += 1;
                    }
                }
                self.selectable_idx = rank;
                self.selected_act = idx;
                return None;
            }
        }
        if ty > 96 {
            self.active = false;
            return Some(self.loaded_act_num());
        }
        None
    }

    /// Procesa el mando, anima la rotación/escala 3D de las estrellas y devuelve `Some(act_1based)` (`1..=6`).
    pub fn step_input(&mut self, input: &ControllerState) -> Option<u8> {
        if !self.active {
            return None;
        }
        self.frame = self.frame.wrapping_add(1);
        let vis = self.visible_stars.clamp(1, 6);
        let obtained_6 = (self.star_flags & 0x3F).count_ones() as u8;
        let max_sel = if obtained_6 == 6 { vis - 1 } else { obtained_6 };

        if self.stick_cooldown > 0 {
            self.stick_cooldown -= 1;
        }
        if self.stick_cooldown == 0 && max_sel > 0 {
            if input.stick_x < -36 || input.stick_y > 36 {
                if self.selectable_idx > 0 {
                    self.selectable_idx -= 1;
                    self.resolve_selected_from_selectable();
                }
                self.stick_cooldown = 6;
            } else if input.stick_x > 36 || input.stick_y < -36 {
                if self.selectable_idx < max_sel {
                    self.selectable_idx += 1;
                    self.resolve_selected_from_selectable();
                }
                self.stick_cooldown = 6;
            }
        }
        if max_sel > 0 {
            if input.just_pressed(buttons::C_LEFT | buttons::C_UP) && self.selectable_idx > 0 {
                self.selectable_idx -= 1;
                self.resolve_selected_from_selectable();
            } else if input.just_pressed(buttons::C_RIGHT | buttons::C_DOWN)
                && self.selectable_idx < max_sel
            {
                self.selectable_idx += 1;
                self.resolve_selected_from_selectable();
            }
        }

        // `bhv_act_selector_star_type_loop`: la seleccionada gira a `0x800`/frame y crece a `1.3`.
        for i in 0..6_usize {
            if i == self.selected_act as usize {
                self.star_scales[i] = (self.star_scales[i] + 0.1).min(1.3);
                self.star_yaws[i] = self.star_yaws[i].wrapping_add(0x800);
            } else {
                self.star_scales[i] = (self.star_scales[i] - 0.1).max(1.0);
                self.star_yaws[i] = 0;
            }
        }

        if self.frame > 10 && input.just_pressed(buttons::A | buttons::B | buttons::START) {
            self.active = false;
            return Some(self.loaded_act_num());
        }
        None
    }

    /// Emite la sala blanca 3D oficial de `Star Select` (`levels/menu/geo.c:geo_menu_act_selector_strings`)
    /// con los modelos 3D giratorios `MODEL_STAR` (`0x7A`) / `MODEL_TRANSPARENT_STAR` (`0x79`) y la
    /// estrella extra de 100 monedas. Devuelve `(camera_view, camera_proj)`.
    pub fn emit_3d_scene(
        &self,
        archive: Option<&AssetArchive<'_>>,
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        let view = Mat4::look_at(Vec3f::new(0.0, 0.0, 1_000.0), Vec3f::ZERO, 0);
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 25_000.0, 1.0);
        if !self.active {
            return (view, proj);
        }
        list.clear();
        list.backdrop = BackdropMode::SolidColor(0xFFFF);

        if let Some(archive) = archive {
            let vis = i32::from(self.visible_stars.clamp(1, 6));
            for i in 0..vis {
                let obtained = (self.star_flags & (1 << i)) != 0;
                let model_id = if obtained {
                    MODEL_STAR_ID
                } else {
                    MODEL_TRANSPARENT_STAR_ID
                };
                let x = ((vis - 1) * -75 + i * 152) as f32;
                let scale = self.star_scales[i as usize];
                let yaw = self.star_yaws[i as usize];
                push_star_select_model(
                    archive,
                    list,
                    model_id,
                    Vec3f::new(x, 248.0, -300.0),
                    yaw,
                    scale,
                    !obtained,
                );
            }
            // Estrella 3D giratoria de 100 monedas (`render_100_coin_star`).
            if (self.star_flags & (1 << 6)) != 0 {
                let coin_yaw = (self.frame as i16).wrapping_mul(0x800);
                push_star_select_model(
                    archive,
                    list,
                    MODEL_STAR_ID,
                    Vec3f::new(370.0, 24.0, -300.0),
                    coin_yaw,
                    0.8,
                    false,
                );
            }
        }

        // Textos de curso, números 1..6 bajo cada estrella, récord de monedas y nombre de la misión.
        let c_idx = usize::from(self.course_idx.min(14));
        if let Some(title) = archive.and_then(|a| a.course_title(c_idx)) {
            let n = title.len().min(26);
            let x = (120 - (n as i16 * 4)).max(12);
            escribir_texto_compacto(&mut list.hud_2d, x, 16, &title[..n]);
        } else {
            escribir_texto_compacto(&mut list.hud_2d, 72, 16, b"SELECT STAR");
        }

        let vis = i32::from(self.visible_stars.clamp(1, 6));
        for i in 0..vis {
            let x_world = (vis - 1) * -75 + i * 152;
            // Proyección exacta en `i32` (sin desbordamiento `i16` con 5 o 6 estrellas, `MEN-17`)
            // a `z = -300` con cámara en `z = +1000` (`dz = 1300`, `FOV = 45°`).
            let sx = (120 + (x_world * 120) / 718) as i16;
            if i as u8 == self.selected_act {
                escribir_texto_compacto(&mut list.hud_2d, sx - 10, 68, b">");
            }
            list.hud_2d.push(DrawElement2D::Text {
                x: sx - 2,
                y: 68,
                char_code: (i + 1) as u8,
                scale: 1,
            });
        }

        if self.coin_high_score > 0 {
            escribir_texto_compacto(&mut list.hud_2d, 132, 86, b"MY SCORE *");
            escribir_numero(&mut list.hud_2d, 212, 86, self.coin_high_score);
        }

        let act_idx = usize::from(self.selected_act.min(5));
        if let Some(act_title) = archive.and_then(|a| a.act_title(c_idx, act_idx)) {
            let n = act_title.len().min(26);
            let x = (120 - (n as i16 * 4)).max(12);
            escribir_texto_compacto(&mut list.hud_2d, x, 112, &act_title[..n]);
        }
        escribir_texto_compacto(&mut list.hud_2d, 80, 136, b"LET'S-A GO!");
        (view, proj)
    }

    /// Dibuja la tarjeta pergamino 2D del `Act Selector` (respaldo sin cambio de escena 3D).
    pub fn emit_2d_elements(&self, archive: Option<&AssetArchive<'_>>, list: &mut Hud2DList) {
        if !self.active {
            return;
        }
        list.push(DrawElement2D::Panel {
            x: 12,
            y: 24,
            w: 216,
            h: 112 | 0x80,
        });

        let c_idx = usize::from(self.course_idx.min(14));
        if let Some(title) = archive.and_then(|a| a.course_title(c_idx)) {
            escribir_texto_compacto(list, 20, 34, &title[..title.len().min(25)]);
        } else {
            escribir_texto(list, 48, 34, b"SELECT STAR");
        }

        let vis = self.visible_stars.clamp(1, 6);
        for i in 0..vis {
            let x = 42 + i16::from(i) * 26;
            let obtenida = (self.star_flags & (1 << i)) != 0;
            if i == self.selected_act {
                escribir_texto(list, x - 8, 60, b">");
            }
            escribir_texto(list, x, 60, if obtenida { b"*" } else { b"O" });
            list.push(DrawElement2D::Text {
                x,
                y: 74,
                char_code: i + 1,
                scale: 1,
            });
        }

        let act_idx = usize::from(self.selected_act.min(5));
        if let Some(act_title) = archive.and_then(|a| a.act_title(c_idx, act_idx)) {
            let n = act_title.len().min(25);
            let x = (120 - (n as i16 * 4)).max(18);
            escribir_texto_compacto(list, x, 102, &act_title[..n]);
        }
        escribir_texto_compacto(list, 72, 120, b"PRESS A TO START");
    }
}

fn push_star_select_model(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    model_id: u8,
    pos: Vec3f,
    yaw: i16,
    scale: f32,
    translucent: bool,
) {
    let Some(parts) = archive.model(MODEL_LEVEL_GLOBAL, model_id) else {
        return;
    };
    let rot_m = Mat4::from_rotation_y(yaw);
    let pos_m = Mat4::from_translation(pos.x, pos.y, pos.z);
    let extra_flags = if translucent {
        draw_flags::TRANSLUCENT_ALPHA
    } else {
        0
    };
    for part in parts {
        let s = ((f32::from(part.scale_q8) / 256.0) * scale)
            / f32::from(rm64_assets::ModelPart::ROT_Q14_ONE);
        let mut local = Mat4::IDENTITY;
        for (fila_l, fila_r) in local.0.iter_mut().take(3).zip(part.rot_q14.iter()) {
            for (celda_l, &q) in fila_l.iter_mut().take(3).zip(fila_r.iter()) {
                *celda_l = f32::from(q) * s;
            }
        }
        local.0[3][0] = f32::from(part.offset[0]) * scale;
        local.0[3][1] = f32::from(part.offset[1]) * scale;
        local.0[3][2] = f32::from(part.offset[2]) * scale;
        let world = local.mul_affine(&rot_m).mul_affine(&pos_m);
        list.push(DrawCmd {
            transform: world.0,
            mesh: MeshRef(part.mesh),
            material: MaterialRef(0),
            room: 0,
            layer: menu_layer(part.layer),
            flags: extra_flags,
        });
    }
}

/// Emite texto compacto `1×` (`scale = 0`, avance de 8 px, respeta minúsculas/mayúsculas).
pub fn escribir_texto_compacto(list: &mut Hud2DList, mut x: i16, y: i16, texto: &[u8]) -> i16 {
    for &ch in texto {
        if ch != b' ' {
            list.push(DrawElement2D::Text {
                x,
                y,
                char_code: ch,
                scale: 0,
            });
        }
        x += 8;
    }
    x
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

    #[test]
    fn file_select_3d_copia_borra_sonido_y_arranca_con_zoom() {
        let mut files = [SaveFile::default(); 4];
        files[0].collect_star(0, 0);
        files[0].update_coin_score(0, 104);

        let mut menu = SaveSelectMenu::new_active([1, 0, 0, 0]);
        let mut mem = ControllerState::memoria();

        // Entrar a COPY (botón 5): toque directo sobre COPY (x=95, y=132).
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((95, 132))),
            Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm))
        );
        assert_eq!(menu.page, FileSelectPage::CopySource);

        // Seleccionar MARIO A (x=64, y=50) y copiar a MARIO B (x=162, y=50).
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((64, 50))),
            Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm))
        );
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((162, 50))),
            Some(FileSelectAction::CopySlot {
                src: SaveSlot::SlotA,
                dst: SaveSlot::SlotB,
            })
        );
        files[1] = files[0];

        // Volver a Main con B, comprobar SOUND con stick y ERASE seguro (`MEN-07`, `FIR-21`).
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, buttons::B), None);
        assert_eq!(menu.page, FileSelectPage::Main);
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((195, 132))),
            Some(FileSelectAction::PlaySfx(SoundEffect::MenuConfirm))
        );
        assert_eq!(menu.page, FileSelectPage::SoundSelect);
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(70, 0, 0), None),
            Some(FileSelectAction::SetSoundMode(SoundMode::Mono))
        );
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, buttons::A), None);
        assert_eq!(menu.page, FileSelectPage::Main);

        // Entrar a ERASE sobre MARIO A: tocar fuera de YES no borra, y mantener el stick no parpadea.
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((145, 132)));
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((64, 50)));
        assert!(matches!(
            menu.page,
            FileSelectPage::EraseConfirm {
                yes_selected: false,
                ..
            }
        ));
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((30, 30))),
            None
        );
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(-70, 0, 0), None),
            Some(FileSelectAction::PlaySfx(SoundEffect::MenuMove))
        );
        // Frame siguiente con el stick mantenido: el cooldown impide que parpadee de vuelta a `NO`.
        assert_eq!(menu.step_3d(&files, &mem.siguiente(-70, 0, 0), None), None);
        assert!(matches!(
            menu.page,
            FileSelectPage::EraseConfirm {
                yes_selected: true,
                ..
            }
        ));
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, buttons::B), None);
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, 0), None);
        let _ = menu.step_3d(&files, &mem.siguiente(0, 0, buttons::B), None);
        assert_eq!(menu.page, FileSelectPage::Main);

        // Abrir MARIO B con animación de 16 fotogramas.
        assert_eq!(
            menu.step_3d(&files, &mem.siguiente(0, 0, 0), Some((162, 50))),
            Some(FileSelectAction::PlaySfx(SoundEffect::MarioOkeyDokey))
        );
        let mut started = None;
        for _ in 0..16 {
            if let Some(act) = menu.step_3d(&files, &mem.siguiente(0, 0, 0), None) {
                started = Some(act);
            }
        }
        assert_eq!(started, Some(FileSelectAction::StartGame(SaveSlot::SlotB)));
    }

    #[test]
    fn act_select_3d_calcula_estrellas_visibles_y_gira_seleccionada() {
        let mut act = ActSelectMenu::const_new();
        // Estrellas 1 y 3 conseguidas (`0b0000_0101`): debe mostrar 3 estrellas y apuntar a la 2 (`idx = 1`).
        act.open_with_coins(1, 0b0100_0101, 102);
        assert!(act.active);
        assert_eq!(act.visible_stars, 3);
        assert_eq!(act.selected_act, 1);

        let mut mem = ControllerState::memoria();
        assert_eq!(act.step_input(&mem.siguiente(0, 0, 0)), None);
        assert!(act.star_scales[1] > 1.0);
        assert_ne!(act.star_yaws[1], 0);

        let mut dl = DrawList::new();
        let _ = act.emit_3d_scene(None, &mut dl);
        assert_eq!(dl.backdrop, BackdropMode::SolidColor(0xFFFF));
        assert!(!dl.hud_2d.is_empty());

        // `MEN-06`: con estrellas 1 y 4 cogidas (`0b0000_1001`) se ven 4, se salta la 3 y elegir la 4 carga el acto 2.
        act.open_with_coins(1, 0b0000_1001, 0);
        assert_eq!(act.visible_stars, 4);
        assert_eq!(act.selected_act, 1); // Estrella 2 (primera pendiente)
        for _ in 0..11 {
            let _ = act.step_input(&mem.siguiente(0, 0, 0));
        }
        assert_eq!(act.step_input(&mem.siguiente(0, 0, buttons::C_RIGHT)), None);
        assert_eq!(act.selected_act, 3); // Salta la 3 y pasa a la 4
        assert_eq!(act.step_input(&mem.siguiente(0, 0, 0)), None);
        assert_eq!(act.step_input(&mem.siguiente(0, 0, buttons::A)), Some(2));
    }

    #[test]
    fn act_select_toque_directo_acierta_las_27_posiciones_de_1_a_6_estrellas_visibles() {
        // `FIR-02`: recorrer 1..=6 estrellas visibles (`1+2+3+4+5+6 = 21` centros con todas
        // desbloqueadas + los 6 casos de primera estrella pendiente = 27 combinaciones) tocando
        // dos veces el centro exacto dibujado `120 + x_world * 120 / 718`.
        let mut aciertos = 0_u32;
        for vis in 1..=6_u8 {
            // Para tener `vis` estrellas visibles y todas elegibles: `vis - 1` primeras obtenidas
            // (o las 6 obtenidas cuando `vis == 6` con `0x3F`, y además con `0x1F` = 5 obtenidas).
            let flags = if vis == 6 {
                0x1F
            } else {
                (1_u8 << (vis - 1)) - 1
            };
            for idx in 0..vis {
                let mut act = ActSelectMenu::const_new();
                act.open_with_coins(1, flags, 0);
                assert_eq!(act.visible_stars, vis);
                let x_world = (i32::from(vis) - 1) * -75 + i32::from(idx) * 152;
                let sx = (120 + (x_world * 120) / 718) as u8;
                let r1 = act.tap_240x160(sx, 58);
                let chosen = match r1 {
                    Some(a) => a,
                    None => act
                        .tap_240x160(sx, 58)
                        .expect("segundo toque confirma estrella seleccionada"),
                };
                assert_eq!(chosen, idx + 1, "falló vis={vis} idx={idx} sx={sx}");
                aciertos += 1;
            }
        }
        // Y con las 6 estrellas ya conseguidas (`0x3F`), las 6 más (`21 + 6 = 27` de 27).
        for idx in 0..6_u8 {
            let mut act = ActSelectMenu::const_new();
            act.open_with_coins(1, 0x3F, 100);
            let x_world = 5 * -75 + i32::from(idx) * 152;
            let sx = (120 + (x_world * 120) / 718) as u8;
            let chosen = act
                .tap_240x160(sx, 58)
                .or_else(|| act.tap_240x160(sx, 58))
                .expect("confirmación con 6 estrellas obtenidas");
            assert_eq!(chosen, idx + 1);
            aciertos += 1;
        }
        assert_eq!(aciertos, 27);
    }
}
