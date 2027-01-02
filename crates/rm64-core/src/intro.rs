//! Secuencia oficial de encendido N64 (`levels/intro/script.c`, `src/menu/intro_geo.c`,
//! `src/menu/title_screen.c`):
//! 1. **Logo 3D `"SUPER MARIO 64"` (`0..93` fotogramas)** con las curvas exactas de escala
//!    `intro_seg7_table_0700C790` (zoom-in elástico) e `intro_seg7_table_0700C880` (zoom-out),
//!    aparición progresiva de `"TM"` / `"© 1996 Nintendo"` y voz *"It's-a me, Mario!"*.
//! 2. **Pantalla de título Goddard (`REGULAR_FACE`)** con apertura `StarIris` de 20 fotogramas,
//!    fondo 12 celdas `"SUPER MARIO 64"`, voz *"Hello!"* / *"Press Start to play!"*, cara 3D
//!    elástica táctil y temporizador `PRESS_START_DEMO_TIMER = 800` fotogramas.
//! 3. **Reproductor de las 7 demos oficiales de modo atracción** (`bitdw`, `wf`, `ccm`, `bbh`,
//!    `jrb`, `hmc`, `pss` desde `assets/demos/*.bin`).
//! 4. **Pantalla de *Game Over* (`DIZZY_FACE`)** con volteo en espiral `flipOrder` de los 12
//!    mosaicos `"GAME OVER"` -> `"SUPER MARIO 64"` tras 180 fotogramas.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    draw_flags, intro_models, AssetArchive, BackdropMode, DrawCmd, DrawList, Hud2DList, Layer,
    MaterialRef, MeshRef, ScreenTransition, INTRO_MODEL_LEVEL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{Mat4, Vec3f};

use crate::audio::{MusicTrack, SoundEffect};
use crate::goddard::{GoddardFaceMode, GoddardHeadState};
use crate::level::LevelId;
use crate::menu::escribir_texto;
use crate::{buttons, ControllerState, Memoria};

/// Emite `"PRESS"` y `"START"` en dos líneas centradas en `x = 45` (`240×160`, equivalente a
/// `print_text_centered(60, 38, "PRESS")` / `(60, 20, "START")` en `320×240`, `area.c:108-135`),
/// visibles `20` de cada `32` fotogramas (`INT-17`).
pub fn emit_press_start_2d(hud: &mut Hud2DList, timer: u32) {
    if (timer & 31) < 20 {
        escribir_texto(hud, 22, 124, b"PRESS");
        escribir_texto(hud, 22, 136, b"START");
    }
}
/// Fotogramas de inactividad antes de lanzar la siguiente demo (`title_screen.c:41`).
pub const PRESS_START_DEMO_TIMER: u16 = 800;

/// Orden horario en que los 12 mosaicos `"GAME OVER"` giran a `"SUPER MARIO 64"` (`intro_geo.c:250`).
pub const GAME_OVER_FLIP_ORDER: [u8; 12] = [0, 1, 2, 3, 7, 11, 10, 9, 8, 4, 5, 6];

/// Tabla exacta `intro_seg7_table_0700C790` (`20 × 3` `f32`, `levels/intro/leveldata.c:8725`).
#[allow(clippy::excessive_precision)]
pub const INTRO_LOGO_ZOOM_IN: [[f32; 3]; 20] = [
    [0.016000, 0.052000, 0.002500],
    [0.148300, 0.189200, 0.035200],
    [0.471600, 0.525300, 0.116600],
    [0.875800, 0.947000, 0.222100],
    [1.250500, 1.341300, 0.327000],
    [1.485400, 1.594900, 0.406500],
    [1.230500, 1.563700, 0.464300],
    [0.913900, 1.351300, 0.520200],
    [1.022900, 1.216100, 0.574400],
    [1.122300, 1.097200, 0.627000],
    [1.028300, 0.955600, 0.678100],
    [0.934800, 1.049400, 0.727700],
    [0.994200, 1.005200, 0.775900],
    [1.070200, 0.961500, 0.822900],
    [0.995600, 0.995000, 0.868700],
    [0.991600, 1.005700, 0.913500],
    [1.016500, 0.985200, 0.957200],
    [0.985200, 1.007100, 1.000000],
    [0.999900, 0.999800, 1.010600],
    [1.000000, 1.000000, 1.000000],
];

/// Tabla exacta `intro_seg7_table_0700C880` (`16 × 3` `f32`, `levels/intro/leveldata.c:8748`).
pub const INTRO_LOGO_ZOOM_OUT: [[f32; 3]; 16] = [
    [1.000000, 1.000000, 1.000000],
    [0.987300, 0.987300, 0.987300],
    [0.951400, 0.951400, 0.951400],
    [0.896000, 0.896000, 0.896000],
    [0.824600, 0.824600, 0.824600],
    [0.740700, 0.740700, 0.740700],
    [0.648000, 0.648000, 0.648000],
    [0.549900, 0.549900, 0.549900],
    [0.450100, 0.450100, 0.450100],
    [0.352000, 0.352000, 0.352000],
    [0.259300, 0.259300, 0.259300],
    [0.175400, 0.175400, 0.175400],
    [0.104000, 0.104000, 0.104000],
    [0.048600, 0.048600, 0.048600],
    [0.012800, 0.012800, 0.012800],
    [0.000000, 0.000000, 0.000000],
];

/// Acción solicitada al bucle de plataforma por la secuencia de portada/menús.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntroOutcome {
    /// Permanece en la pantalla actual.
    Stay,
    /// El jugador pulsó `START` en la cabeza 3D de Mario -> abrir sala 3D `File Select`.
    OpenFileSelect,
    /// Arrancar la demo de modo atracción `demo_idx` en `(level, area=1)`.
    StartDemo {
        /// Nivel donde se grabó la demo.
        level: LevelId,
        /// Índice `0..7` de la demo.
        demo_idx: u8,
    },
    /// La demo terminó o el jugador pulsó `START` -> regresar a la cabeza 3D de Mario.
    EndDemoToTitle,
}

/// Fase activa previa o posterior al gameplay del mundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootScreenPhase {
    /// Splash 3D `"SUPER MARIO 64"` (`0..93` fotogramas).
    SplashLogo {
        /// Fotograma actual (`0..=93`).
        frame: u16,
    },
    /// Cabeza 3D interactiva de Mario (`Regular` o `Dizzy` *Game Over*).
    MarioHead {
        /// Si entró por *Game Over*.
        is_game_over: bool,
        /// Fotograma local de la pantalla.
        frame: u32,
        /// Contador de inactividad hacia `PRESS_START_DEMO_TIMER`.
        idle_frames: u16,
        /// Cuenta regresiva del fundido blanco tras pulsar `START` (`0` = no pulsado).
        fade_out_timer: u8,
        /// Estado de los 12 mosaicos (`0` = `"SUPER MARIO 64"`, `1` = `"GAME OVER"`).
        backdrop_cells: [u8; 12],
        /// Índice `0..=12` de mosaicos ya volteados desde `"GAME OVER"`.
        flipped_count: u8,
    },
    /// Reproducción de una de las 7 demos grabadas de N64 (`assets/demos/*.bin`).
    DemoPlayback {
        /// Índice `0..7` en `archive.demos()`.
        demo_idx: u8,
        /// Índice del registro actual dentro de la secuencia.
        record_idx: u16,
        /// Fotogramas restantes del registro actual.
        remaining_ticks: u8,
        /// Fotogramas totales reproducidos en esta demo.
        elapsed_frames: u16,
        /// Memoria de botones para generar flancos exactos (`buttons_pressed`).
        btn_mem: Memoria,
    },
}

impl Default for BootScreenPhase {
    fn default() -> Self {
        Self::SplashLogo { frame: 0 }
    }
}

/// Controlador de encendido, logo 3D, cabeza Goddard, *Game Over* y las 7 demos N64.
pub struct IntroController {
    /// Fase activa de portada / demo.
    pub phase: BootScreenPhase,
    /// Próxima demo `0..7` a reproducir tras `800` fotogramas de inactividad.
    pub next_demo_idx: u8,
    /// Si ya sonó el saludo inicial `"Hello!"` (las visitas siguientes dicen `"Press Start to play!"`).
    pub first_greeting_done: bool,
    /// Si había dedo apoyado sobre la pantalla en el cuadro previo (evita que arrastrar la cara dispare `START`, `CAR-01`).
    pub touch_was_down: bool,
}

impl Default for IntroController {
    fn default() -> Self {
        Self::const_new()
    }
}

impl IntroController {
    /// Constructor `const` para vivir en memoria estática / PSRAM con cero pila temporal.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            phase: BootScreenPhase::SplashLogo { frame: 0 },
            next_demo_idx: 0,
            first_greeting_done: false,
            touch_was_down: false,
        }
    }

    /// Reinicia el splash 3D `"SUPER MARIO 64"` (usado al concluir la 7.ª demo `PSS`, `INT-08`).
    pub fn enter_splash_logo(&mut self) {
        self.phase = BootScreenPhase::SplashLogo { frame: 0 };
    }

    /// Entra en la pantalla de título con la cabeza 3D alegre de Mario (`REGULAR_FACE`).
    pub fn enter_title_head(&mut self, goddard: &mut GoddardHeadState) {
        goddard.reset(GoddardFaceMode::Regular);
        self.phase = BootScreenPhase::MarioHead {
            is_game_over: false,
            frame: 0,
            idle_frames: 0,
            fade_out_timer: 0,
            backdrop_cells: [0; 12],
            flipped_count: 12,
        };
    }

    /// Entra en la pantalla de *Game Over* con la cabeza 3D mareada de Mario (`DIZZY_FACE`).
    pub fn enter_game_over(&mut self, goddard: &mut GoddardHeadState) {
        goddard.reset(GoddardFaceMode::Dizzy);
        self.phase = BootScreenPhase::MarioHead {
            is_game_over: true,
            frame: 0,
            idle_frames: 0,
            fade_out_timer: 0,
            backdrop_cells: [1; 12],
            flipped_count: 0,
        };
    }

    /// Avanza un fotograma de splash / cabeza Goddard (`SplashLogo` o `MarioHead`).
    pub fn step_front_screen(
        &mut self,
        archive: Option<&AssetArchive<'_>>,
        goddard: &mut GoddardHeadState,
        input: &ControllerState,
        raw_touch_480x320: &[(u16, u16)],
    ) -> (IntroOutcome, Option<MusicTrack>, Option<SoundEffect>) {
        match self.phase {
            BootScreenPhase::SplashLogo { ref mut frame } => {
                let f = *frame;
                *frame = frame.saturating_add(1);
                let sfx = if f == 1 {
                    Some(SoundEffect::MarioItsAMe)
                } else {
                    None
                };
                if *frame >= 93 || (f > 12 && input.just_pressed(buttons::START)) {
                    self.enter_title_head(goddard);
                }
                (IntroOutcome::Stay, Some(MusicTrack::None), sfx)
            }
            BootScreenPhase::MarioHead {
                is_game_over,
                ref mut frame,
                ref mut idle_frames,
                ref mut fade_out_timer,
                ref mut backdrop_cells,
                ref mut flipped_count,
            } => {
                let f = *frame;
                *frame = frame.wrapping_add(1);

                // `levels/intro/script.c:87` (`MUS-16`): la pantalla de Game Over conserva su
                // pista (`SEQ_MENU_GAME_OVER`) hasta que el jugador sale pulsando `START`.
                let track = if is_game_over {
                    MusicTrack::GameOver
                } else {
                    MusicTrack::TitleTheme
                };
                let mut sfx = if f == 2 {
                    if is_game_over {
                        Some(SoundEffect::MarioGameOver)
                    } else if !self.first_greeting_done {
                        self.first_greeting_done = true;
                        Some(SoundEffect::MarioHello)
                    } else {
                        Some(SoundEffect::MarioPressStart)
                    }
                } else {
                    None
                };

                // `geo_intro_gameover_backdrop` (`intro_geo.c:236-256`): tras 180 fotogramas voltea
                // los 12 mosaicos de `"GAME OVER"` a `"SUPER MARIO 64"` cada 2 fotogramas.
                if is_game_over
                    && f >= 180
                    && (*flipped_count as usize) < GAME_OVER_FLIP_ORDER.len()
                    && f.is_multiple_of(2)
                {
                    let cell = GAME_OVER_FLIP_ORDER[*flipped_count as usize] as usize;
                    backdrop_cells[cell] = 0;
                    *flipped_count += 1;
                    if *flipped_count == 12 {
                        goddard.mode = GoddardFaceMode::Regular;
                    }
                }

                // `CAR-01` & `CAR-15`: solo un toque recién iniciado (`just_touched`) fuera de un
                // pellizco activo (`!goddard.grabbing`) sobre `"PRESS START"` o la barra superior
                // equivale a `START`; arrastrar una oreja/nariz por toda la pantalla nunca sale a
                // `FileSelect`, y mientras haya dedo en pantalla se enmascaran los botones virtuales.
                let is_down = !raw_touch_480x320.is_empty();
                let just_touched = is_down && !self.touch_was_down;
                self.touch_was_down = is_down;

                let mut touch_face_240x160: Option<(u8, u8)> = None;
                let mut touch_start = false;
                for &(xl, yl) in raw_touch_480x320 {
                    let x = (xl / 2).min(239) as u8;
                    let y = (yl / 2).min(159) as u8;
                    let in_start_zone =
                        (y < 20 && (80..=160).contains(&x)) || (y >= 118 && x <= 90);
                    if just_touched && !goddard.grabbing && in_start_zone {
                        touch_start = true;
                    } else if touch_face_240x160.is_none() {
                        touch_face_240x160 = Some((x, y));
                    }
                }

                let eff_input = if is_down {
                    ControllerState::NEUTRAL
                } else {
                    *input
                };

                if let Some(boing) = goddard.step(archive, &eff_input, touch_face_240x160) {
                    if sfx.is_none_or(|cur| boing.priority() >= cur.priority()) {
                        sfx = Some(boing);
                    }
                }

                if *fade_out_timer > 0 {
                    *fade_out_timer -= 1;
                    if *fade_out_timer == 0 {
                        return (IntroOutcome::OpenFileSelect, Some(track), sfx);
                    }
                    return (IntroOutcome::Stay, Some(track), sfx);
                }

                if f >= 16 && (eff_input.just_pressed(buttons::START) || touch_start) {
                    *fade_out_timer = 16;
                    return (IntroOutcome::Stay, Some(track), Some(SoundEffect::Star));
                }

                // Actividad del jugador reinicia el contador de demo (`title_screen.c:72`).
                let active_input = input.buttons != 0
                    || input.stick_x.unsigned_abs() > 8
                    || input.stick_y.unsigned_abs() > 8
                    || !raw_touch_480x320.is_empty();
                if active_input {
                    *idle_frames = 0;
                } else {
                    *idle_frames = idle_frames.saturating_add(1);
                    if *idle_frames >= PRESS_START_DEMO_TIMER {
                        *idle_frames = 0;
                        if let Some(arch) = archive {
                            let n_demos =
                                arch.demos().map_or(0, <[rm64_assets::DemoDescriptor]>::len);
                            if n_demos > 0 {
                                let idx = (self.next_demo_idx as usize) % n_demos;
                                self.next_demo_idx = ((idx + 1) % n_demos) as u8;
                                if let Some((lvl_raw, recs)) = arch.demo_sequence(idx) {
                                    if let Some(level) = LevelId::from_u8(lvl_raw) {
                                        let first_ticks = recs.first().map_or(0, |r| r.timer);
                                        self.phase = BootScreenPhase::DemoPlayback {
                                            demo_idx: idx as u8,
                                            record_idx: 0,
                                            remaining_ticks: first_ticks,
                                            elapsed_frames: 0,
                                            btn_mem: ControllerState::memoria(),
                                        };
                                        // `level_update.c:1201-1203` (`MUS-16`): con `gCurrDemoInput`
                                        // activo no se llama a `set_background_music`; continúa la del título.
                                        return (
                                            IntroOutcome::StartDemo {
                                                level,
                                                demo_idx: idx as u8,
                                            },
                                            None,
                                            None,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                (IntroOutcome::Stay, Some(track), sfx)
            }
            BootScreenPhase::DemoPlayback { .. } => (IntroOutcome::Stay, None, None),
        }
    }

    /// Alimenta un fotograma de entrada grabada durante [`BootScreenPhase::DemoPlayback`].
    ///
    /// Devuelve `None` si la demo concluyó o si el jugador pulsó `START` / tocó la pantalla.
    pub fn poll_demo_frame(
        &mut self,
        archive: Option<&AssetArchive<'_>>,
        player_input: &ControllerState,
        has_touch: bool,
    ) -> Option<ControllerState> {
        let BootScreenPhase::DemoPlayback {
            demo_idx,
            ref mut record_idx,
            ref mut remaining_ticks,
            ref mut elapsed_frames,
            ref mut btn_mem,
        } = self.phase
        else {
            return None;
        };

        // `play_mode_normal` (`level_update.c:962-971`, `INT-08`): durante una demo solo `START`
        // (o un toque en pantalla táctil) interrumpe la secuencia; `A` y `B` se ignoran.
        if *elapsed_frames > 10 && (player_input.just_pressed(buttons::START) || has_touch) {
            return None;
        }

        let (_, records) = archive?.demo_sequence(demo_idx as usize)?;
        while *remaining_ticks == 0 {
            *record_idx = record_idx.saturating_add(1);
            let next = records.get(*record_idx as usize)?;
            if next.timer == 0 {
                return None;
            }
            *remaining_ticks = next.timer;
        }

        let cur = *records.get(*record_idx as usize)?;
        *remaining_ticks = remaining_ticks.saturating_sub(1);
        *elapsed_frames = elapsed_frames.saturating_add(1);

        // `run_demo_inputs` (`game_init.c:506`, `INT-08`):
        // `((buttonMask & 0xF0) << 8) + (buttonMask & 0x0F)` -> `A/B/Z/START` en el nibble alto
        // y `U_CBUTTONS (0x08)`, `D_CBUTTONS (0x04)`, `L_CBUTTONS (0x02)`, `R_CBUTTONS (0x01)` en el bajo.
        if cur.buttons & 0x10 != 0 {
            return None;
        }
        let mut mask = 0_u16;
        if cur.buttons & 0x80 != 0 {
            mask |= buttons::A;
        }
        if cur.buttons & 0x40 != 0 {
            mask |= buttons::B;
        }
        if cur.buttons & 0x20 != 0 {
            mask |= buttons::Z;
        }
        if cur.buttons & 0x08 != 0 {
            mask |= buttons::C_UP;
        }
        if cur.buttons & 0x04 != 0 {
            mask |= buttons::C_DOWN;
        }
        if cur.buttons & 0x02 != 0 {
            mask |= buttons::C_LEFT;
        }
        if cur.buttons & 0x01 != 0 {
            mask |= buttons::C_RIGHT;
        }
        Some(btn_mem.siguiente(cur.stick_x, cur.stick_y, mask))
    }

    /// Construye la [`DrawList`] y las matrices `(view, proj)` para `SplashLogo` o `MarioHead`.
    pub fn build_front_draw_list(
        &self,
        archive: Option<&AssetArchive<'_>>,
        goddard: &GoddardHeadState,
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        match self.phase {
            BootScreenPhase::SplashLogo { frame } => Self::build_splash_logo(archive, frame, list),
            BootScreenPhase::MarioHead {
                frame,
                idle_frames,
                fade_out_timer,
                backdrop_cells,
                ..
            } => {
                let demo_fade_rem = PRESS_START_DEMO_TIMER.saturating_sub(idle_frames);
                let transition = if fade_out_timer > 0 {
                    let alpha = (((16 - fade_out_timer) as u16) * 255 / 16).min(255) as u8;
                    ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha,
                    }
                } else if demo_fade_rem < 16 {
                    // `script_intro_L4` (`levels/intro/script.c:146-152`, `INT-08`): fundido blanco de 16 cuadros hacia la demo.
                    let alpha = (((16 - demo_fade_rem) * 255) / 16).min(255) as u8;
                    ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha,
                    }
                } else if frame < 20 {
                    // `WARP_TRANSITION_FADE_FROM_STAR` (`levels/intro/script.c:66`, 20 frames).
                    let r = ((frame * 210) / 20).min(210) as u8;
                    let ang = ((20 - frame) * 1_600) as i16;
                    ScreenTransition::StarIris {
                        rgb565: 0x0000,
                        radius_px: r,
                        angle_s16: ang,
                        cx: 120,
                        cy: 80,
                    }
                } else {
                    ScreenTransition::None
                };
                goddard.build_draw_list(
                    archive,
                    backdrop_cells,
                    transition,
                    fade_out_timer == 0,
                    list,
                )
            }
            BootScreenPhase::DemoPlayback { elapsed_frames, .. } => {
                emit_press_start_2d(&mut list.hud_2d, u32::from(elapsed_frames));
                if elapsed_frames < 16 {
                    // `init_level` (`level_update.c:1197`, `INT-08`): apertura `FADE_FROM_STAR` blanca de 16 cuadros.
                    let r = ((u32::from(elapsed_frames) * 210) / 16).min(210) as u8;
                    let ang = ((16 - elapsed_frames) as i16) * 1_600;
                    list.transition = ScreenTransition::StarIris {
                        rgb565: 0xFFFF,
                        radius_px: r,
                        angle_s16: ang,
                        cx: 120,
                        cy: 80,
                    };
                }
                GoddardHeadState::camera_matrices()
            }
        }
    }

    /// Emite el logo 3D `"SUPER MARIO 64"` con las tablas de escala de `intro_geo.c:39-89`.
    pub fn build_splash_logo(
        archive: Option<&AssetArchive<'_>>,
        frame: u16,
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        list.clear();
        list.backdrop = BackdropMode::SolidColor(0x0000);

        let f = frame as usize;
        let [sx, sy, sz] = if f < 20 {
            INTRO_LOGO_ZOOM_IN[f]
        } else if f < 75 {
            [1.0, 1.0, 1.0]
        } else if f < 91 {
            INTRO_LOGO_ZOOM_OUT[f - 75]
        } else {
            [0.0, 0.0, 0.0]
        };

        if f >= 75 {
            let alpha = (((f - 75).min(16) * 255) / 16) as u8;
            list.transition = ScreenTransition::FadeColor {
                rgb565: 0x0000,
                alpha,
            };
        }

        if let Some(archive) = archive {
            if sx > 0.001 {
                if let Some(parts) = archive.model_exact(INTRO_MODEL_LEVEL, intro_models::LOGO) {
                    let scale_mat = Mat4::IDENTITY.scale_vec3f(Vec3f::new(sx, sy, sz));
                    for part in parts {
                        list.push(DrawCmd {
                            transform: scale_mat.0,
                            mesh: MeshRef(part.mesh),
                            material: MaterialRef(0),
                            room: 0,
                            layer: Layer::Opaque,
                            flags: 0,
                        });
                    }
                }
            }

            // `geo_intro_tm_copyright` (`intro_geo.c:97-131`, `INT-15`): aparece desde el cuadro 19
            // con rampa gradual `+26/cuadro` (`26, 52, 78, ..., 255`).
            if (19..91).contains(&f) {
                if let Some(parts) = archive.model_exact(INTRO_MODEL_LEVEL, intro_models::COPYRIGHT)
                {
                    let alpha = ((f - 18) * 26).min(255) as u8;
                    let material = if alpha < 255 {
                        MaterialRef::with_opacity(alpha)
                    } else {
                        MaterialRef(0)
                    };
                    for part in parts {
                        list.push(DrawCmd {
                            transform: Mat4::IDENTITY.0,
                            mesh: MeshRef(part.mesh),
                            material,
                            room: 0,
                            layer: if alpha < 255 {
                                Layer::Transparent
                            } else {
                                Layer::Alpha
                            },
                            flags: draw_flags::ORTHO_320X240,
                        });
                    }
                }
            } else if archive
                .model_exact(INTRO_MODEL_LEVEL, intro_models::LOGO)
                .is_none()
            {
                // Respaldo textual limpio si el binario corre sin `assets.bin` en un test sintético.
                escribir_texto(&mut list.hud_2d, 56, 72, b"SUPER MARIO 64");
            }
        } else {
            escribir_texto(&mut list.hud_2d, 56, 72, b"SUPER MARIO 64");
        }

        // `intro_geo_0002D0` (`levels/intro/geo.c:33`): `GEO_CAMERA(0, 0, 0, 3200, 0, 0, 0)` y `FOV 45`.
        let view = Mat4::look_at(Vec3f::new(0.0, 0.0, 3_200.0), Vec3f::ZERO, 0);
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 128.0, 16_384.0, 1.0);
        (view, proj)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splash_logo_recorre_93_frames_dispara_its_a_me_y_abre_cabeza_goddard() {
        let mut intro = IntroController::const_new();
        let mut gd = GoddardHeadState::const_new();
        let mut saw_voice = false;

        for _ in 0..93 {
            let (out, _, sfx) =
                intro.step_front_screen(None, &mut gd, &ControllerState::NEUTRAL, &[]);
            assert_eq!(out, IntroOutcome::Stay);
            if sfx == Some(SoundEffect::MarioItsAMe) {
                saw_voice = true;
            }
        }
        assert!(
            saw_voice,
            "debe reproducir 'It's-a me, Mario!' en el splash"
        );
        assert!(matches!(
            intro.phase,
            BootScreenPhase::MarioHead {
                is_game_over: false,
                ..
            }
        ));
    }

    #[test]
    fn game_over_voltea_los_12_mosaicos_en_orden_espiral_oficial() {
        let mut intro = IntroController::const_new();
        let mut gd = GoddardHeadState::const_new();
        intro.enter_game_over(&mut gd);

        for _ in 0..205 {
            let _ = intro.step_front_screen(None, &mut gd, &ControllerState::NEUTRAL, &[]);
        }
        if let BootScreenPhase::MarioHead {
            backdrop_cells,
            flipped_count,
            ..
        } = intro.phase
        {
            assert_eq!(flipped_count, 12);
            assert_eq!(backdrop_cells, [0; 12]);
            assert_eq!(gd.mode, GoddardFaceMode::Regular);
        } else {
            panic!("esperaba fase MarioHead");
        }
    }
}
