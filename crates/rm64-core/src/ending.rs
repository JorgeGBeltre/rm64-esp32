//! Secuencia completa de final y créditos de *Super Mario 64* (`src/game/level_update.c:sCreditsSequence`,
//! `src/game/camera.c:cutscene_ending_*`, `levels/ending/script.c`):
//! 1. **Rescate de la Princesa Peach** frente a la vidriera del Castillo (`CastleGrounds`), con las
//!    8 líneas habladas reales de Peach (`0A_mario_peach` inst `16..=23`) y `MusicTrack::EndingCutscene`.
//! 2. **Recorrido cinematográfico de créditos por los 20 cursos** usando las coordenadas y ángulos
//!    exactos de `sCreditsSequence` (`level_update.c:131-154`), `MusicTrack::CreditsTheme` y el
//!    reparto oficial de Nintendo EAD.
//! 3. **Pantalla final `cake.png` (`BackdropMode::EndingCake`)** con `"THE END"` y la despedida de
//!    Mario `SoundEffect::MarioThankYouPlaying` (*"Thank you so much a-for-to playing my game!"*).

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    AssetArchive, BackdropMode, DrawCmd, DrawElement2D, DrawList, Layer, MaterialRef, MeshRef,
    ScreenTransition, MODEL_LEVEL_GLOBAL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{atan2s, coss, sins, Mat4, Vec3f, Vec3s};

use crate::audio::{MusicTrack, SoundEffect};
use crate::level::LevelId;
use crate::mario::animation::ids as mario_anims;
use crate::mario::MarioState;
use crate::menu::{escribir_texto, escribir_texto_compacto};
use crate::skeleton::{self, AnimOverrides, MarioVisualParams};
use crate::{buttons, ControllerState};

/// Las 27 claves `[peso, x, y, z]` del vuelo con la Estrella Gigante (`sJumboStarKeyframes`, `mario_actions_cutscene.c:61-71`).
pub const JUMBO_STAR_KEYFRAMES: [[i16; 4]; 27] = [
    [20, 0, 678, -2916],
    [30, 0, 680, -3500],
    [40, 1000, 700, -4000],
    [50, 2500, 750, -3500],
    [50, 3500, 800, -2000],
    [50, 4000, 850, 0],
    [50, 3500, 900, 2000],
    [50, 2000, 950, 3500],
    [50, 0, 1000, 4000],
    [50, -2000, 1050, 3500],
    [50, -3500, 1100, 2000],
    [50, -4000, 1150, 0],
    [50, -3500, 1200, -2000],
    [50, -2000, 1250, -3500],
    [50, 0, 1300, -4000],
    [50, 2000, 1350, -3500],
    [50, 3500, 1400, -2000],
    [50, 4000, 1450, 0],
    [50, 3500, 1500, 2000],
    [50, 2000, 1600, 3500],
    [50, 0, 1700, 4000],
    [50, -2000, 1800, 3500],
    [50, -3500, 1900, 2000],
    [30, -4000, 2000, 0],
    [0, -3500, 2100, -2000],
    [0, -2000, 2200, -3500],
    [0, 0, 2300, -4000],
];

/// Puntos de cámara `gEndWavingPos` (`camera.c:9714-9718`, `INT-04`).
const END_WAVING_POS: [[f32; 3]; 6] = [
    [-5.0, 975.0, -917.0],
    [-5.0, 975.0, -917.0],
    [-5.0, 975.0, -917.0],
    [-76.0, 1067.0, 742.0],
    [-105.0, 1576.0, 3240.0],
    [-177.0, 1709.0, 5586.0],
];

/// Puntos de enfoque `gEndWavingFocus` (`camera.c:9720-9724`, `INT-04`).
const END_WAVING_FOCUS: [[f32; 3]; 6] = [
    [18.0, 1013.0, -1415.0],
    [17.0, 1037.0, -1412.0],
    [16.0, 1061.0, -1408.0],
    [-54.0, 1053.0, 243.0],
    [-84.0, 1575.0, 2740.0],
    [-156.0, 1718.0, 5086.0],
];

/// Las 8 frases oficiales US `gEndCutsceneStringsEn` (`ingame_menu.c:1864-1871`, `INT-01`).
const PEACH_RESCUE_CAPTIONS: [&[u8]; 8] = [
    b"MARIO!",
    b"THE POWER OF THE STARS IS RESTORED TO THE CASTLE...",
    b"...AND IT'S ALL THANKS TO YOU!",
    b"THANK YOU MARIO!",
    b"WE HAVE TO DO SOMETHING SPECIAL FOR YOU...",
    b"LISTEN EVERYBODY,",
    b"LET'S BAKE A DELICIOUS CAKE...",
    b"...FOR MARIO...",
];

/// Entrada de la gira oficial de créditos `sCreditsSequence` (`src/game/level_update.c:44-154`).
#[derive(Clone, Copy, Debug)]
pub struct CreditsStop {
    /// Nivel visitado por la cámara.
    pub level: LevelId,
    /// Área del nivel.
    pub area: u8,
    /// Campo `unk02` de `CreditsEntry` (`unk02 & 7` = acto, `0x10/0x20` = esquina ventana, `0xC0` = giro Mario).
    pub unk02: i8,
    /// Ángulo de cámara codificado (`posAngle * 0x100`).
    pub yaw_byte: i8,
    /// Posición de Mario / foco principal `[x, y, z]`.
    pub pos: [i16; 3],
    /// Bloque oficial US `credits01..credits20` (`lines[0][0]` codifica el formato `'1'..='5'`).
    pub lines: &'static [&'static [u8]],
}

/// Las 20 paradas oficiales US de `sCreditsSequence` (`src/game/level_update.c:44-154`, `INT-05`, `INT-06`).
pub const CREDITS_TOUR: [CreditsStop; 20] = [
    CreditsStop {
        level: LevelId::Bob,
        area: 1,
        unk02: 1,
        yaw_byte: 117,
        pos: [713, 3918, -3889],
        lines: &[b"1GAME DIRECTOR", b"SHIGERU MIYAMOTO"],
    },
    CreditsStop {
        level: LevelId::Wf,
        area: 1,
        unk02: 50,
        yaw_byte: 46,
        pos: [347, 5376, 326],
        lines: &[
            b"2ASSISTANT DIRECTORS",
            b"YOSHIAKI KOIZUMI",
            b"TAKASHI TEZUKA",
        ],
    },
    CreditsStop {
        level: LevelId::Jrb,
        area: 1,
        unk02: 18,
        yaw_byte: 22,
        pos: [3800, -4840, 2727],
        lines: &[
            b"2SYSTEM PROGRAMMERS",
            b"YASUNARI NISHIDA",
            b"YOSHINORI TANIMOTO",
        ],
    },
    CreditsStop {
        level: LevelId::Ccm,
        area: 2,
        unk02: 34,
        yaw_byte: 25,
        pos: [-5464, 6656, -6575],
        lines: &[
            b"3PROGRAMMERS",
            b"HAJIME YAJIMA",
            b"DAIKI IWAMOTO",
            b"TOSHIO IWAWAKI",
        ],
    },
    CreditsStop {
        level: LevelId::Bbh,
        area: 1,
        unk02: 1,
        yaw_byte: 60,
        pos: [257, 1922, 2580],
        lines: &[
            b"4CAMERA PROGRAMMER",
            b"MARIO FACE PROGRAMMER",
            b"TAKUMI KAWAGOE",
            b"GILES GODDARD",
        ],
    },
    CreditsStop {
        level: LevelId::Hmc,
        area: 1,
        unk02: -15,
        yaw_byte: 123,
        pos: [-6469, 1616, -6054],
        lines: &[b"2COURSE DIRECTORS", b"YOICHI YAMADA", b"YASUHISA YAMAMURA"],
    },
    CreditsStop {
        level: LevelId::Thi,
        area: 3,
        unk02: 17,
        yaw_byte: -32,
        pos: [508, 1024, 1942],
        lines: &[b"2COURSE DESIGNERS", b"KENTA USUI", b"NAOKI MORI"],
    },
    CreditsStop {
        level: LevelId::Lll,
        area: 2,
        unk02: 33,
        yaw_byte: 124,
        pos: [-73, 82, -1467],
        lines: &[
            b"3COURSE DESIGNERS",
            b"YOSHIKI HARUHANA",
            b"MAKOTO MIYANAGA",
            b"KATSUHIKO KANNO",
        ],
    },
    CreditsStop {
        level: LevelId::Ssl,
        area: 1,
        unk02: 65,
        yaw_byte: 98,
        pos: [-5906, 1024, -2576],
        lines: &[b"1SOUND COMPOSER", b"KOJI KONDO"],
    },
    CreditsStop {
        level: LevelId::Ddd,
        area: 1,
        unk02: 50,
        yaw_byte: 47,
        pos: [-4884, -4607, -272],
        lines: &[
            b"4SOUND EFFECTS",
            b"SOUND PROGRAMMER",
            b"YOJI INAGAKI",
            b"HIDEAKI SHIMIZU",
        ],
    },
    CreditsStop {
        level: LevelId::Sl,
        area: 1,
        unk02: 17,
        yaw_byte: -34,
        pos: [1925, 3328, 563],
        lines: &[b"23-D ANIMATORS", b"YOSHIAKI KOIZUMI", b"SATORU TAKIZAWA"],
    },
    CreditsStop {
        level: LevelId::Wdw,
        area: 1,
        unk02: 33,
        yaw_byte: 105,
        pos: [-537, 1850, 1818],
        lines: &[b"1ADDITIONAL GRAPHICS", b"MASANAO ARIMOTO"],
    },
    CreditsStop {
        level: LevelId::Ttm,
        area: 1,
        unk02: 2,
        yaw_byte: -33,
        pos: [2613, 313, 1074],
        lines: &[
            b"3TECHNICAL SUPPORT",
            b"TAKAO SAWANO",
            b"HIROHITO YOSHIMOTO",
            b"HIROTO YADA",
        ],
    },
    CreditsStop {
        level: LevelId::Thi,
        area: 1,
        unk02: 51,
        yaw_byte: 54,
        pos: [-2609, 512, 856],
        lines: &[b"1TECHNICAL SUPPORT", b"SGI N64 PROJECT STAFF"],
    },
    CreditsStop {
        level: LevelId::Ttc,
        area: 1,
        unk02: 17,
        yaw_byte: -72,
        pos: [-1304, -71, -967],
        lines: &[b"2PROGRESS MANAGEMENT", b"KIMIYOSHI FUKUI", b"KEIZO KATO"],
    },
    CreditsStop {
        level: LevelId::Rr,
        area: 1,
        unk02: 33,
        yaw_byte: 64,
        pos: [1565, 1024, -148],
        lines: &[
            b"5SCREEN TEXT WRITER",
            b"TRANSLATION",
            b"LESLIE SWAN",
            b"MINA AKINO",
            b"HIRO YAMADA",
        ],
    },
    CreditsStop {
        level: LevelId::Sa,
        area: 1,
        unk02: 1,
        yaw_byte: 24,
        pos: [-1050, -1330, -1559],
        lines: &[
            b"4MARIO VOICE",
            b"PEACH VOICE",
            b"CHARLES MARTINET",
            b"LESLIE SWAN",
        ],
    },
    CreditsStop {
        level: LevelId::Cotmc,
        area: 1,
        unk02: 49,
        yaw_byte: -16,
        pos: [-254, 415, -6045],
        lines: &[
            b"3SPECIAL THANKS TO",
            b"EAD STAFF",
            b"ALL NINTENDO PERSONNEL",
            b"MARIO CLUB STAFF",
        ],
    },
    CreditsStop {
        level: LevelId::Ddd,
        area: 2,
        unk02: -111,
        yaw_byte: -64,
        pos: [3948, 1185, -104],
        lines: &[b"1PRODUCER", b"SHIGERU MIYAMOTO"],
    },
    CreditsStop {
        level: LevelId::Ccm,
        area: 1,
        unk02: 33,
        yaw_byte: 31,
        pos: [3169, -4607, 5240],
        lines: &[b"1EXECUTIVE PRODUCER", b"HIROSHI YAMAUCHI"],
    },
];

/// Fase activa del final del juego.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EndingStage {
    /// Sin secuencia final activa.
    #[default]
    Inactive,
    /// Vuelo de `500` cuadros con la Gorra Alada tras tomar la Estrella Gigante en `Bowser3` (`INT-02`).
    JumboStarFlight,
    /// Rescate de la Princesa Peach y los 2 Toads frente al Castillo (`CastleGrounds`, `INT-01`).
    PeachRescue,
    /// Gira de créditos de `200` cuadros por cada una de las 20 paradas de [`CREDITS_TOUR`] (`INT-06`).
    CreditsTour {
        /// Índice `0..20` dentro de [`CREDITS_TOUR`].
        stop_idx: u8,
    },
    /// Despedida de `300` cuadros `act_end_waving_cutscene` (`gEndWavingPos`/`Focus`, `INT-04`).
    EndWaving,
    /// Pantalla final `levels/ending/cake.png` con `"THE END"`.
    EndingCake,
}

/// Evento emitido por [`EndingSequenceState::step`] para cambiar el área cargada o reproducir audio.
#[derive(Clone, Copy, Debug, Default)]
pub struct EndingStepEvent {
    /// Nueva área que la plataforma debe poblar `(LevelId, area)`.
    pub load_area: Option<(LevelId, u8)>,
    /// Acto `1..=6` solicitado al poblar `load_area` (`0` = acto `1`).
    pub load_act: u8,
    /// Nueva pista musical a reproducir.
    pub music: Option<MusicTrack>,
    /// Voz o efecto de sonido a disparar.
    pub sfx: Option<SoundEffect>,
    /// Si el jugador cerró `"THE END"` para volver a la portada Goddard.
    pub return_to_title: bool,
}

/// Controlador completo de la escena final, créditos y pantalla `cake.png` (`16 B`, `Copy`).
#[derive(Clone, Copy, Debug, Default)]
pub struct EndingSequenceState {
    /// Fase actual.
    pub stage: EndingStage,
    /// Fotograma local dentro de la fase o parada actual.
    pub timer: u16,
}

impl EndingSequenceState {
    /// Constructor `const` sin huella en pila.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            stage: EndingStage::Inactive,
            timer: 0,
        }
    }

    /// Devuelve `true` si el final/créditos está activo.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.stage, EndingStage::Inactive)
    }

    /// Inicia la secuencia final tras recoger la Estrella Gigante de Bowser 3 (`INT-02`).
    pub fn start(&mut self) -> EndingStepEvent {
        self.stage = EndingStage::JumboStarFlight;
        self.timer = 0;
        EndingStepEvent {
            load_area: Some((LevelId::Bowser3, 1)),
            load_act: 1,
            music: Some(MusicTrack::VictoryFanfare),
            sfx: Some(SoundEffect::MarioYahoo),
            return_to_title: false,
        }
    }

    /// Foco mundial aproximado para simular objetos cercanos vivos durante créditos/escenas (`INT-06`).
    #[must_use]
    pub fn simulation_anchor(&self) -> Vec3f {
        match self.stage {
            EndingStage::JumboStarFlight => eval_jumbo_star_pos(self.timer),
            EndingStage::PeachRescue | EndingStage::EndWaving => Vec3f::new(0.0, 906.0, -1_200.0),
            EndingStage::CreditsTour { stop_idx } => {
                let stop = CREDITS_TOUR[usize::from(stop_idx).min(CREDITS_TOUR.len() - 1)];
                Vec3f::new(
                    f32::from(stop.pos[0]),
                    f32::from(stop.pos[1]),
                    f32::from(stop.pos[2]),
                )
            }
            EndingStage::Inactive | EndingStage::EndingCake => Vec3f::ZERO,
        }
    }

    /// Avanza un fotograma del vuelo de la Estrella Gigante, rescate de Peach, gira de créditos, despedida o pastel.
    pub fn step(&mut self, input: &ControllerState, has_touch_tap: bool) -> EndingStepEvent {
        let mut ev = EndingStepEvent::default();
        if !self.is_active() {
            return ev;
        }

        match self.stage {
            EndingStage::Inactive => {}
            EndingStage::JumboStarFlight => {
                if self.timer == 28 || self.timer == 60 {
                    ev.sfx = Some(SoundEffect::MarioYahoo);
                }
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 500 || (self.timer > 30 && input.just_pressed(buttons::START)) {
                    self.stage = EndingStage::PeachRescue;
                    self.timer = 0;
                    ev.load_area = Some((LevelId::CastleGrounds, 1));
                    ev.load_act = 1;
                    ev.music = Some(MusicTrack::EndingCutscene);
                }
            }
            EndingStage::PeachRescue => {
                // Voces exactas de Peach (`0A_mario_peach` `16..=23`), `Star` al aparecer Peach y
                // `MarioHereWeGo` + arranque anticipado de `CreditsTheme` tras el beso (`INT-01`).
                match self.timer {
                    132 => ev.sfx = Some(SoundEffect::Star),
                    310 => ev.sfx = Some(SoundEffect::PeachEndingLine(0)),
                    360 => ev.sfx = Some(SoundEffect::PeachEndingLine(1)),
                    435 => ev.sfx = Some(SoundEffect::PeachEndingLine(2)),
                    490 => ev.sfx = Some(SoundEffect::PeachEndingLine(3)),
                    540 => ev.sfx = Some(SoundEffect::PeachEndingLine(4)),
                    630 => ev.sfx = Some(SoundEffect::MarioHereWeGo),
                    642 => ev.music = Some(MusicTrack::CreditsTheme),
                    648 => ev.sfx = Some(SoundEffect::PeachEndingLine(5)),
                    730 => ev.sfx = Some(SoundEffect::PeachEndingLine(6)),
                    768 => ev.sfx = Some(SoundEffect::PeachEndingLine(7)),
                    _ => {}
                }
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 820 || (self.timer > 30 && input.just_pressed(buttons::START)) {
                    self.stage = EndingStage::CreditsTour { stop_idx: 0 };
                    self.timer = 0;
                    let first = CREDITS_TOUR[0];
                    ev.load_area = Some((first.level, first.area));
                    ev.load_act = ((first.unk02 as u8) & 0x07).clamp(1, 6);
                    ev.music = Some(MusicTrack::CreditsTheme);
                }
            }
            EndingStage::CreditsTour { stop_idx } => {
                if self.timer > 15 && input.just_pressed(buttons::START) {
                    self.stage = EndingStage::EndWaving;
                    self.timer = 0;
                    ev.load_area = Some((LevelId::CastleGrounds, 1));
                    ev.load_act = 1;
                    return ev;
                }
                self.timer = self.timer.saturating_add(1);
                // `TIMER_CREDITS_WARP = 200` (`mario_actions_cutscene.c:2586`, `INT-06`).
                if self.timer >= 200 {
                    self.timer = 0;
                    let next = stop_idx + 1;
                    if usize::from(next) < CREDITS_TOUR.len() {
                        self.stage = EndingStage::CreditsTour { stop_idx: next };
                        let stop = CREDITS_TOUR[usize::from(next)];
                        ev.load_area = Some((stop.level, stop.area));
                        ev.load_act = ((stop.unk02 as u8) & 0x07).clamp(1, 6);
                    } else {
                        self.stage = EndingStage::EndWaving;
                        ev.load_area = Some((LevelId::CastleGrounds, 1));
                        ev.load_act = 1;
                    }
                }
            }
            EndingStage::EndWaving => {
                // `act_end_waving_cutscene` (`mario_actions_cutscene.c:2652-2688`, `INT-04`): `300` cuadros.
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 300 || (self.timer > 20 && input.just_pressed(buttons::START)) {
                    self.stage = EndingStage::EndingCake;
                    self.timer = 0;
                }
            }
            EndingStage::EndingCake => {
                // `level_ending_entry` (`levels/ending/script.c:28-35`, `INT-18`):
                // `SLEEP(60)` en negro + `TRANSITION(FADE_FROM_COLOR, 75)` + `SLEEP(120)` -> voz en `f180`.
                if self.timer == 180 {
                    ev.sfx = Some(SoundEffect::MarioThankYouPlaying);
                }
                self.timer = self.timer.saturating_add(1);
                // Decisión ergonómica en placa: tras escuchar la despedida (`f > 185`), `START`, `A`
                // o un toque devuelven al título sin obligar a cortar alimentación.
                if self.timer > 185
                    && (input.just_pressed(buttons::START | buttons::A) || has_touch_tap)
                {
                    self.stage = EndingStage::Inactive;
                    self.timer = 0;
                    ev.return_to_title = true;
                }
            }
        }

        ev
    }

    /// Devuelve `(view, proj)` para la cámara cinematográfica del rescate o la parada actual de créditos,
    /// y añade los actores/rótulos/transiciones sobre `list`.
    pub fn decorate_draw_list(
        &self,
        archive: Option<&AssetArchive<'_>>,
        anim_ov: AnimOverrides<'_>,
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 24_000.0, 1.0);

        match self.stage {
            EndingStage::Inactive => (Mat4::IDENTITY, proj),
            EndingStage::JumboStarFlight => {
                // `jumbo_star_cutscene_flying` (`mario_actions_cutscene.c:1886-1938`, `INT-02`).
                let mpos = eval_jumbo_star_pos(self.timer);
                let next_pos = eval_jumbo_star_pos(self.timer.saturating_add(2));
                let d = next_pos - mpos;
                let horiz = libm::sqrtf(d.x * d.x + d.z * d.z);
                let fly_yaw = if horiz > 0.5 {
                    atan2s(d.z, d.x)
                } else {
                    -0x8000_i32 as i16
                };
                let fly_pitch = if self.timer < 60 {
                    0
                } else {
                    -atan2s(horiz.max(1.0), d.y)
                };
                let anim_id = if self.timer < 60 {
                    mario_anims::SINGLE_JUMP
                } else {
                    mario_anims::WING_CAP_FLY
                };
                if let Some(archive) = archive {
                    push_ending_mario_custom(
                        archive,
                        anim_ov,
                        mpos,
                        Vec3s::new(fly_pitch, fly_yaw, 0),
                        anim_id,
                        u32::from(self.timer),
                        true,
                        true,
                        0,
                        list,
                    );
                }
                let cam_pos = if self.timer < 60 {
                    Vec3f::new(0.0, 520.0, -920.0)
                } else {
                    Vec3f::new(
                        mpos.x * 0.42 - sins(fly_yaw) * 780.0,
                        mpos.y + 240.0,
                        mpos.z * 0.42 - coss(fly_yaw) * 780.0,
                    )
                };
                let cam_focus = mpos + Vec3f::new(0.0, 70.0, 0.0);
                if self.timer > 480 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha: (((self.timer - 480) * 12).min(255)) as u8,
                    };
                }
                (Mat4::look_at(cam_pos, cam_focus, 0), proj)
            }
            EndingStage::PeachRescue => {
                // Explanada real frente a la puerta y la vidriera de Peach (`CastleGrounds`: `y = 906, z = -1180..-1300`, `INT-01`).
                emit_letterbox_bars(&mut list.hud_2d, 16);
                let t = self.timer;
                let peach_spawned = t >= 130;
                let peach_y = if t < 155 {
                    2_428.0
                } else if t < 250 {
                    (2_428.0 - f32::from(t - 155) * 16.05).max(906.0)
                } else {
                    906.0
                };
                let peach_z = if t >= 760 {
                    -1_300.0 - f32::from(t - 760) * 4.5
                } else {
                    -1_300.0
                };
                let peach_pos = Vec3f::new(0.0, peach_y, peach_z);
                let mario_z = if t < 250 {
                    -900.0
                } else if t < 300 {
                    (-900.0 - f32::from(t - 250) * 5.6).max(-1_180.0)
                } else if t >= 760 {
                    -1_180.0 - f32::from(t - 760) * 4.5
                } else {
                    -1_180.0
                };
                let mario_pos = Vec3f::new(0.0, 906.0, mario_z);
                let mario_anim = if t < 250 {
                    mario_anims::FIRST_PERSON
                } else if !(300..760).contains(&t) {
                    mario_anims::RUNNING
                } else {
                    mario_anims::FIRST_PERSON
                };
                let cap_on = !(305..620).contains(&t);
                let eye_case = if (595..635).contains(&t) { 1 } else { 0 };
                let peach_clip: u16 = if t < 250 {
                    4
                } else if t < 310 {
                    5
                } else if t < 435 {
                    6
                } else if t < 590 {
                    9
                } else if t < 640 {
                    10
                } else {
                    0
                };
                let peach_opacity: u8 = if t < 170 { 160 } else { 255 };

                let (cam_pos, cam_focus) = if t < 130 {
                    (
                        Vec3f::new(260.0, 1_120.0, -520.0),
                        Vec3f::new(0.0, 1_950.0, -1_800.0),
                    )
                } else if t < 250 {
                    (
                        Vec3f::new(310.0, 1_140.0, -760.0),
                        Vec3f::new(0.0, peach_y + 90.0, -1_300.0),
                    )
                } else if (585..645).contains(&t) {
                    (
                        Vec3f::new(145.0, 1_015.0, -1_040.0),
                        Vec3f::new(0.0, 1_005.0, -1_235.0),
                    )
                } else {
                    let orbit = ((t as i32) * 32) as i16;
                    (
                        Vec3f::new(sins(orbit) * 340.0, 1_065.0, -820.0 + coss(orbit) * 90.0),
                        Vec3f::new(0.0, 1_000.0, -1_240.0),
                    )
                };

                if let Some(archive) = archive {
                    if !peach_spawned {
                        // Estrella Gigante `3.0×` sobre la vidriera (`(0, 2528, -1800)`, `mario_actions_cutscene.c:1994`).
                        push_ending_scaled_actor(
                            archive,
                            list,
                            MODEL_LEVEL_GLOBAL,
                            0x7A,
                            Vec3f::new(0.0, 2_528.0, -1_800.0),
                            (t as i16).wrapping_mul(0x400),
                            3.0,
                        );
                    } else {
                        let peach_yaw = if t >= 760 { -0x8000_i32 as i16 } else { 0 };
                        if skeleton::try_push_cutscene_actor_ov(
                            archive,
                            anim_ov,
                            LevelId::CastleGrounds as u8,
                            0xDE,
                            peach_clip,
                            (t % 60) as i16,
                            peach_pos,
                            Vec3s::new(0, peach_yaw, 0),
                            1.0,
                            0,
                            0,
                            peach_opacity,
                            list,
                        )
                        .is_none()
                        {
                            push_ending_actor(
                                archive,
                                list,
                                LevelId::CastleGrounds as u8,
                                0xDE,
                                peach_pos,
                                peach_yaw,
                            );
                        }
                        // Los 2 Toads escoltando a Peach (`(±200, 906, -1290)`, `MODEL_TOAD = 0xDF`).
                        for &(tx, tclip) in &[(200.0_f32, 4_u16), (-200.0_f32, 5_u16)] {
                            if skeleton::try_push_cutscene_actor_ov(
                                archive,
                                anim_ov,
                                LevelId::CastleGrounds as u8,
                                0xDF,
                                tclip,
                                (t % 45) as i16,
                                Vec3f::new(tx, 906.0, -1_290.0),
                                Vec3s::ZERO,
                                1.0,
                                0,
                                0,
                                255,
                                list,
                            )
                            .is_none()
                            {
                                push_ending_actor(
                                    archive,
                                    list,
                                    LevelId::CastleGrounds as u8,
                                    0xDF,
                                    Vec3f::new(tx, 906.0, -1_290.0),
                                    0,
                                );
                            }
                        }
                    }
                    // Bandada de pájaros del patio final (`bhvEndBirds1`, `MODEL_BIRDS = 0x54`).
                    emit_courtyard_birds(archive, anim_ov, t, list);
                    push_ending_mario_custom(
                        archive,
                        anim_ov,
                        mario_pos,
                        Vec3s::new(0, -0x8000_i32 as i16, 0),
                        mario_anim,
                        u32::from(t),
                        cap_on,
                        false,
                        eye_case,
                        list,
                    );
                }

                if t < 18 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha: 255_u8.saturating_sub((t as u8) * 14),
                    };
                } else if (126..158).contains(&t) {
                    let peak = 16_u16.saturating_sub(t.abs_diff(136));
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha: (peak * 15).min(245) as u8,
                    };
                } else if t > 802 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: (((t - 802) * 14).min(255)) as u8,
                    };
                }

                let caption_idx: Option<usize> = match t {
                    310..=355 | 768..=808 => Some(0),
                    360..=430 => Some(1),
                    435..=485 => Some(2),
                    490..=535 => Some(3),
                    540..=586 => Some(4),
                    648..=684 => Some(5),
                    688..=726 => Some(6),
                    730..=764 => Some(7),
                    _ => None,
                };
                if let Some(ci) = caption_idx {
                    emit_centered_caption(&mut list.hud_2d, 134, PEACH_RESCUE_CAPTIONS[ci]);
                }
                (Mat4::look_at(cam_pos, cam_focus, 0), proj)
            }
            EndingStage::CreditsTour { stop_idx } => {
                let stop = CREDITS_TOUR[usize::from(stop_idx).min(CREDITS_TOUR.len() - 1)];
                let focus = Vec3f::new(
                    f32::from(stop.pos[0]),
                    f32::from(stop.pos[1]) + 110.0,
                    f32::from(stop.pos[2]),
                );
                let base_yaw = i16::from(stop.yaw_byte) * 0x100;
                let sweep = base_yaw.wrapping_add((self.timer as i16).wrapping_mul(42));
                let cam_pos = Vec3f::new(
                    focus.x + sins(sweep) * 860.0,
                    focus.y + 240.0,
                    focus.z + coss(sweep) * 860.0,
                );
                let underwater = matches!(
                    (stop.level, stop.area),
                    (LevelId::Jrb, 1) | (LevelId::Ddd, 1) | (LevelId::Sa, 1)
                );
                let extra_yaw = (((stop.unk02 as u8) & 0xC0) as u16) << 8;
                if let Some(archive) = archive {
                    let mario_yaw = atan2s(cam_pos.z - focus.z, cam_pos.x - focus.x)
                        .wrapping_add(extra_yaw as i16);
                    let m_anim = if underwater {
                        mario_anims::WATER_IDLE
                    } else {
                        mario_anims::FIRST_PERSON
                    };
                    push_ending_mario_custom(
                        archive,
                        anim_ov,
                        Vec3f::new(focus.x, focus.y - 110.0, focus.z),
                        Vec3s::new(0, mario_yaw, 0),
                        m_anim,
                        u32::from(self.timer),
                        true,
                        false,
                        0,
                        list,
                    );
                }
                // `TIMER_CREDITS_SHOW = 61`, `TIMER_CREDITS_PROGRESS = 90` (`mario_actions_cutscene.c:2584-2644`, `INT-06`).
                if self.timer >= 61 {
                    let bar_h = (((self.timer - 61) + 2) / 2).min(18) as u8;
                    emit_letterbox_bars(&mut list.hud_2d, bar_h);
                }
                if self.timer < 14 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: 252_u8.saturating_sub((self.timer as u8) * 18),
                    };
                } else if self.timer > 186 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: ((self.timer - 186) as u8).saturating_mul(18),
                    };
                }
                if self.timer >= 90 {
                    emit_credits_lines_2d(&mut list.hud_2d, stop.lines, stop.unk02);
                }
                (Mat4::look_at(cam_pos, focus, 0), proj)
            }
            EndingStage::EndWaving => {
                // `act_end_waving_cutscene` + `gEndWavingPos`/`Focus` (`camera.c:9714-9730`, `INT-04`).
                let (cam_pos, cam_focus) = eval_end_waving_camera(self.timer);
                if let Some(archive) = archive {
                    if skeleton::try_push_cutscene_actor_ov(
                        archive,
                        anim_ov,
                        LevelId::CastleGrounds as u8,
                        0xDE,
                        11,
                        (self.timer % 50) as i16,
                        Vec3f::new(60.0, 906.0, -1_180.0),
                        Vec3s::ZERO,
                        1.0,
                        0,
                        0,
                        255,
                        list,
                    )
                    .is_none()
                    {
                        push_ending_actor(
                            archive,
                            list,
                            LevelId::CastleGrounds as u8,
                            0xDE,
                            Vec3f::new(60.0, 906.0, -1_180.0),
                            0,
                        );
                    }
                    for &(tx, tclip) in &[(180.0_f32, 6_u16), (-180.0_f32, 7_u16)] {
                        if skeleton::try_push_cutscene_actor_ov(
                            archive,
                            anim_ov,
                            LevelId::CastleGrounds as u8,
                            0xDF,
                            tclip,
                            (self.timer % 45) as i16,
                            Vec3f::new(tx, 906.0, -1_170.0),
                            Vec3s::ZERO,
                            1.0,
                            0,
                            0,
                            255,
                            list,
                        )
                        .is_none()
                        {
                            push_ending_actor(
                                archive,
                                list,
                                LevelId::CastleGrounds as u8,
                                0xDF,
                                Vec3f::new(tx, 906.0, -1_170.0),
                                0,
                            );
                        }
                    }
                    emit_courtyard_birds(archive, anim_ov, self.timer, list);
                    push_ending_mario_custom(
                        archive,
                        anim_ov,
                        Vec3f::new(-60.0, 906.0, -1_200.0),
                        Vec3s::ZERO,
                        mario_anims::FIRST_PERSON,
                        u32::from(self.timer),
                        true,
                        false,
                        0,
                        list,
                    );
                }
                if self.timer < 14 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: 252_u8.saturating_sub((self.timer as u8) * 18),
                    };
                } else if self.timer > 276 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: (((self.timer - 276) * 11).min(255)) as u8,
                    };
                }
                (Mat4::look_at(cam_pos, cam_focus, 0), proj)
            }
            EndingStage::EndingCake => {
                list.clear();
                list.backdrop = BackdropMode::EndingCake;
                if self.timer < 60 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: 255,
                    };
                } else if self.timer < 135 {
                    let rem = u32::from(135 - self.timer);
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: ((rem * 255) / 75).min(255) as u8,
                    };
                }
                // `cake.png` ya incluye el rótulo caligráfico `"The End"` (`INT-18`); solo
                // dibujamos texto de respaldo cuando se ejecuta en modo sintético sin ROM.
                if archive.and_then(AssetArchive::ending_cake_rgb565).is_none() {
                    escribir_texto(&mut list.hud_2d, 88, 72, b"THE END");
                }
                (Mat4::IDENTITY, proj)
            }
        }
    }
}

fn emit_letterbox_bars(hud: &mut rm64_assets::Hud2DList, height: u8) {
    if height == 0 {
        return;
    }
    let h = height.min(24);
    hud.push(DrawElement2D::Panel {
        x: 0,
        y: 0,
        w: 240,
        h,
    });
    hud.push(DrawElement2D::Panel {
        x: 0,
        y: 160 - i16::from(h),
        w: 240,
        h,
    });
}

fn emit_centered_caption(hud: &mut rm64_assets::Hud2DList, y: i16, text: &[u8]) {
    let w = (text.len() as i16) * 6;
    let x = ((240 - w) / 2).max(4);
    escribir_texto_compacto(hud, x, y, text);
}

fn emit_credits_lines_2d(hud: &mut rm64_assets::Hud2DList, lines: &[&[u8]], unk02: i8) {
    let Some((&first, _)) = lines.split_first() else {
        return;
    };
    let fmt = first.first().copied().unwrap_or(b'1');
    let role_count = match fmt {
        b'4'..=b'6' => 2_usize,
        b'7' => 3_usize,
        _ => 1_usize,
    };
    let right_align = (unk02 as u8) & 0x10 == 0;
    let top_align = (unk02 as u8) & 0x20 != 0;
    let base_y = if top_align {
        22_i16
    } else {
        (140_i16 - (lines.len() as i16) * 10).max(88)
    };
    for (idx, &raw) in lines.iter().enumerate() {
        let text = if idx == 0 && matches!(fmt, b'1'..=b'7') {
            &raw[1..]
        } else {
            raw
        };
        let text_w = (text.len() as i16) * 6;
        let x = if right_align {
            (226 - text_w).max(12)
        } else if idx < role_count {
            14
        } else {
            22
        };
        let y = base_y + (idx as i16) * 10;
        escribir_texto_compacto(hud, x, y, text);
    }
}

fn eval_jumbo_star_pos(timer: u16) -> Vec3f {
    if timer < 24 {
        return Vec3f::new(0.0, 307.0, 0.0);
    }
    if timer < 60 {
        let z = -32.0 * f32::from(timer - 24);
        return Vec3f::new(0.0, 307.0 + f32::from(timer - 24) * 10.0, z);
    }
    let flight_t = f32::from((timer - 60).min(440)) / 440.0;
    let scaled = flight_t * 23.0;
    let seg = (scaled as usize).min(22);
    let frac = scaled - (seg as f32);
    let p0 = JUMBO_STAR_KEYFRAMES[seg];
    let p1 = JUMBO_STAR_KEYFRAMES[seg + 1];
    Vec3f::new(
        f32::from(p0[1]) + (f32::from(p1[1]) - f32::from(p0[1])) * frac,
        f32::from(p0[2]) + (f32::from(p1[2]) - f32::from(p0[2])) * frac,
        f32::from(p0[3]) + (f32::from(p1[3]) - f32::from(p0[3])) * frac,
    )
}

fn eval_end_waving_camera(timer: u16) -> (Vec3f, Vec3f) {
    let t = (f32::from(timer.min(300)) / 300.0) * 5.0;
    let seg = (t as usize).min(4);
    let frac = t - (seg as f32);
    let p0 = END_WAVING_POS[seg];
    let p1 = END_WAVING_POS[seg + 1];
    let f0 = END_WAVING_FOCUS[seg];
    let f1 = END_WAVING_FOCUS[seg + 1];
    let pos = Vec3f::new(
        p0[0] + (p1[0] - p0[0]) * frac,
        p0[1] + (p1[1] - p0[1]) * frac,
        p0[2] + (p1[2] - p0[2]) * frac,
    );
    let foc = Vec3f::new(
        f0[0] + (f1[0] - f0[0]) * frac,
        f0[1] + (f1[1] - f0[1]) * frac,
        f0[2] + (f1[2] - f0[2]) * frac,
    );
    (pos, foc)
}

fn emit_courtyard_birds(
    archive: &AssetArchive<'_>,
    anim_ov: AnimOverrides<'_>,
    timer: u16,
    list: &mut DrawList,
) {
    for bi in 0..4_i16 {
        let ang = ((i32::from(timer) * 190) as i16).wrapping_add(bi.wrapping_mul(0x3800));
        let bpos = Vec3f::new(
            sins(ang) * (280.0 + f32::from(bi) * 70.0),
            1_160.0 + f32::from(bi) * 45.0 + coss(ang.wrapping_mul(2)) * 28.0,
            -1_320.0 + coss(ang) * 260.0,
        );
        let byaw = ang.wrapping_add(0x4000);
        if skeleton::try_push_cutscene_actor_ov(
            archive,
            anim_ov,
            LevelId::CastleGrounds as u8,
            0x54,
            0,
            ((timer + bi as u16 * 3) % 16) as i16,
            bpos,
            Vec3s::new(0, byaw, 0),
            0.7,
            0,
            0,
            255,
            list,
        )
        .is_none()
        {
            push_ending_scaled_actor(
                archive,
                list,
                LevelId::CastleGrounds as u8,
                0x54,
                bpos,
                byaw,
                0.7,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_ending_mario_custom(
    archive: &AssetArchive<'_>,
    anim_ov: AnimOverrides<'_>,
    pos: Vec3f,
    rot: Vec3s,
    anim_id: u16,
    frame: u32,
    cap_on: bool,
    wing_cap: bool,
    eye_case: u8,
    list: &mut DrawList,
) {
    let mut m = MarioState::new(pos);
    m.face_angle.0 = rm64_math::Angle(rot.y);
    m.face_angle.1 = rm64_math::Angle(rot.x);
    m.face_angle.2 = rm64_math::Angle(rot.z);
    m.cap_on_head = cap_on;
    m.cap_in_hand = !cap_on;
    m.wing_cap = wing_cap;
    m.floor_height = pos.y;
    let anim_f = (frame % 40) as i16;
    m.anim.id = Some(anim_id);
    m.anim.frame = anim_f;
    m.visual_anim.id = Some(anim_id);
    m.visual_anim.frame = anim_f;
    let vis = MarioVisualParams {
        wing_cap,
        ..MarioVisualParams::default()
    };
    let eval_frame = if eye_case != 0 { 2 } else { frame };
    if skeleton::try_push_mario_realtime_ov(archive, anim_ov, &m, vis, eval_frame, 0, list)
        .is_none()
    {
        push_ending_actor(archive, list, MODEL_LEVEL_GLOBAL, 0x01, pos, rot.y);
    }
}

fn push_ending_actor(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    level: u8,
    model_id: u8,
    pos: Vec3f,
    yaw: i16,
) {
    push_ending_scaled_actor(archive, list, level, model_id, pos, yaw, 1.0);
}

fn push_ending_scaled_actor(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    level: u8,
    model_id: u8,
    pos: Vec3f,
    yaw: i16,
    actor_scale: f32,
) {
    let parts = archive
        .model(level, model_id)
        .or_else(|| archive.model(MODEL_LEVEL_GLOBAL, model_id));
    let Some(parts) = parts else {
        return;
    };
    let rot_m = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(0, yaw, 0))
        .scale_vec3f(Vec3f::new(actor_scale, actor_scale, actor_scale));
    let pos_m = Mat4::from_translation(pos.x, pos.y, pos.z);
    for part in parts {
        if part.part_flags & rm64_assets::ModelPart::PART_LOD_FAR != 0 {
            continue;
        }
        if part.branch != rm64_assets::ModelPart::SIN_RAMA && part.branch != 0 {
            continue;
        }
        let s = (f32::from(part.scale_q8) / 256.0) / f32::from(rm64_assets::ModelPart::ROT_Q14_ONE);
        let mut local = Mat4::IDENTITY;
        for (fila_l, fila_r) in local.0.iter_mut().take(3).zip(part.rot_q14.iter()) {
            for (celda_l, &q) in fila_l.iter_mut().take(3).zip(fila_r.iter()) {
                *celda_l = f32::from(q) * s;
            }
        }
        local.0[3][0] = f32::from(part.offset[0]);
        local.0[3][1] = f32::from(part.offset[1]);
        local.0[3][2] = f32::from(part.offset[2]);
        let world = local.mul_affine(&rot_m).mul_affine(&pos_m);
        list.push(DrawCmd {
            transform: world.0,
            mesh: MeshRef(part.mesh),
            material: MaterialRef(0),
            room: 0,
            layer: match part.layer {
                0 => Layer::Force,
                2 => Layer::OpaqueDecal,
                3 => Layer::OpaqueInter,
                4 => Layer::Alpha,
                5 => Layer::Transparent,
                6 => Layer::TransparentDecal,
                7 => Layer::TransparentInter,
                _ => Layer::Opaque,
            },
            flags: 0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secuencia_final_recorre_rescate_20_cursos_y_pastel_the_end() {
        let mut end = EndingSequenceState::const_new();
        let ev0 = end.start();
        assert_eq!(ev0.load_area, Some((LevelId::Bowser3, 1)));
        assert_eq!(end.stage, EndingStage::JumboStarFlight);

        let mut saw_peach_rescue = false;
        let mut saw_end_waving = false;
        let mut credits_stops_loaded = 0_usize;
        let mut reached_cake = false;
        for _ in 0..7_000 {
            let ev = end.step(&ControllerState::NEUTRAL, false);
            if end.stage == EndingStage::PeachRescue {
                saw_peach_rescue = true;
            }
            if matches!(end.stage, EndingStage::CreditsTour { .. }) && ev.load_area.is_some() {
                credits_stops_loaded += 1;
            }
            if end.stage == EndingStage::EndWaving {
                saw_end_waving = true;
            }
            if end.stage == EndingStage::EndingCake {
                reached_cake = true;
                break;
            }
        }
        assert!(saw_peach_rescue, "debe recorrer PeachRescue tras el vuelo");
        assert_eq!(
            credits_stops_loaded, 20,
            "debe visitar las 20 paradas oficiales de créditos"
        );
        assert!(saw_end_waving, "debe recorrer EndWaving antes del pastel");
        assert!(reached_cake, "debe llegar a la pantalla final cake.png");

        let mut dl = DrawList::new();
        let _ = end.decorate_draw_list(None, AnimOverrides::const_none(), &mut dl);
        assert_eq!(dl.backdrop, BackdropMode::EndingCake);
    }

    #[test]
    fn creditos_us_coinciden_con_los_20_bloques_de_level_update_c_y_voz_pastel_en_f180() {
        const EXPECTED_US: [&[&[u8]]; 20] = [
            &[b"1GAME DIRECTOR", b"SHIGERU MIYAMOTO"],
            &[
                b"2ASSISTANT DIRECTORS",
                b"YOSHIAKI KOIZUMI",
                b"TAKASHI TEZUKA",
            ],
            &[
                b"2SYSTEM PROGRAMMERS",
                b"YASUNARI NISHIDA",
                b"YOSHINORI TANIMOTO",
            ],
            &[
                b"3PROGRAMMERS",
                b"HAJIME YAJIMA",
                b"DAIKI IWAMOTO",
                b"TOSHIO IWAWAKI",
            ],
            &[
                b"4CAMERA PROGRAMMER",
                b"MARIO FACE PROGRAMMER",
                b"TAKUMI KAWAGOE",
                b"GILES GODDARD",
            ],
            &[b"2COURSE DIRECTORS", b"YOICHI YAMADA", b"YASUHISA YAMAMURA"],
            &[b"2COURSE DESIGNERS", b"KENTA USUI", b"NAOKI MORI"],
            &[
                b"3COURSE DESIGNERS",
                b"YOSHIKI HARUHANA",
                b"MAKOTO MIYANAGA",
                b"KATSUHIKO KANNO",
            ],
            &[b"1SOUND COMPOSER", b"KOJI KONDO"],
            &[
                b"4SOUND EFFECTS",
                b"SOUND PROGRAMMER",
                b"YOJI INAGAKI",
                b"HIDEAKI SHIMIZU",
            ],
            &[b"23-D ANIMATORS", b"YOSHIAKI KOIZUMI", b"SATORU TAKIZAWA"],
            &[b"1ADDITIONAL GRAPHICS", b"MASANAO ARIMOTO"],
            &[
                b"3TECHNICAL SUPPORT",
                b"TAKAO SAWANO",
                b"HIROHITO YOSHIMOTO",
                b"HIROTO YADA",
            ],
            &[b"1TECHNICAL SUPPORT", b"SGI N64 PROJECT STAFF"],
            &[b"2PROGRESS MANAGEMENT", b"KIMIYOSHI FUKUI", b"KEIZO KATO"],
            &[
                b"5SCREEN TEXT WRITER",
                b"TRANSLATION",
                b"LESLIE SWAN",
                b"MINA AKINO",
                b"HIRO YAMADA",
            ],
            &[
                b"4MARIO VOICE",
                b"PEACH VOICE",
                b"CHARLES MARTINET",
                b"LESLIE SWAN",
            ],
            &[
                b"3SPECIAL THANKS TO",
                b"EAD STAFF",
                b"ALL NINTENDO PERSONNEL",
                b"MARIO CLUB STAFF",
            ],
            &[b"1PRODUCER", b"SHIGERU MIYAMOTO"],
            &[b"1EXECUTIVE PRODUCER", b"HIROSHI YAMAUCHI"],
        ];
        for (i, stop) in CREDITS_TOUR.iter().enumerate() {
            assert_eq!(
                stop.lines, EXPECTED_US[i],
                "parada de créditos #{i} no coincide"
            );
        }

        let mut end = EndingSequenceState {
            stage: EndingStage::EndingCake,
            timer: 0,
        };
        let mut thank_you_frame = None;
        for f in 0..220 {
            let ev = end.step(&ControllerState::NEUTRAL, false);
            if ev.sfx == Some(SoundEffect::MarioThankYouPlaying) {
                thank_you_frame = Some(f);
            }
        }
        assert_eq!(thank_you_frame, Some(180));
    }
}
