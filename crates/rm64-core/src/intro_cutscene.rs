//! Cinemática de apertura de partida nueva (`CUTSCENE_INTRO_PEACH`, `src/game/camera.c`,
//! `src/game/behaviors/{intro_scene,intro_peach,intro_lakitu}.inc.c`):
//! 1. **Carta de la Princesa Peach** (`MODEL_PEACH`, `DIALOG_020`, `MusicTrack::PeachMessage` +
//!    voz `SoundEffect::PeachDearMario`, FOV `8° -> 30° -> 45°` y fundido alfa).
//! 2. **Sobrevuelo de Lakitu por el Castillo de Peach** siguiendo las splines cúbicas exactas
//!    `sIntroStartToPipePosition` y `sIntroStartToPipeFocus` (`rotate_in_xz(-180°) + (-1328, 260, 4664)`),
//!    acompañado por bandadas de pájaros (`MODEL_BIRDS`) y `MusicTrack::IntroCutscene`.
//! 3. **Aparición de Mario desde la tubería verde** (`MODEL_CASTLE_GROUNDS_WARP_PIPE`,
//!    `sIntroPipeToDialogPosition` / `sIntroPipeToDialogFocus`, salto con giro *"Yahoo!"* ->
//!    aterrizaje *"Okey-dokey!"*) y tutorial inicial de Lakitu (`DIALOG_033` / `DIALOG_000`),
//!    marcando `SAVE_FLAG_FILE_EXISTS` al entregar el control al jugador.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    draw_flags, AssetArchive, DrawCmd, DrawList, Layer, MaterialRef, MeshRef, ScreenTransition,
    MODEL_LEVEL_GLOBAL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{atan2s, coss, sins, Mat4, Vec3f, Vec3s};

use crate::audio::{MusicTrack, SoundEffect};
use crate::dialog::DialogBox;
use crate::level::LevelId;
use crate::{buttons, ControllerState};

/// Punto de control de una B-spline cúbica uniforme de `camera.c` (`struct CutsceneSplinePoint`).
#[derive(Clone, Copy, Debug)]
pub struct CutsceneSplinePoint {
    /// Índice del punto (`-1` marca el centinela final de la tabla).
    pub index: i8,
    /// Inverso de velocidad de avance por fotograma (`0` en spline de posición).
    pub speed: u8,
    /// Coordenadas `[x, y, z]` del punto de control.
    pub point: [i16; 3],
}

/// Posición exacta de la tubería verde de inicio en `CastleGrounds` (`camera.c:9513`).
pub const INTRO_PIPE_WORLD_POS: Vec3f = Vec3f::new(-1_328.0, 260.0, 4_664.0);

/// Spline oficial `sIntroStartToPipePosition` (`src/game/camera.c:6386`).
pub const INTRO_START_TO_PIPE_POS: [CutsceneSplinePoint; 23] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [2122, 8762, 9114],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [2122, 8762, 9114],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 0,
        point: [2122, 7916, 9114],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 0,
        point: [2122, 7916, 9114],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 0,
        point: [957, 5166, 8613],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 0,
        point: [589, 4338, 7727],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 0,
        point: [690, 3366, 6267],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 0,
        point: [-1600, 2151, 4955],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 0,
        point: [-1557, 232, 1283],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 0,
        point: [-6962, -295, 2729],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 0,
        point: [-6979, 131, 3246],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 0,
        point: [-6360, -283, 4044],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-5695, -334, 5264],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 0,
        point: [-5568, -319, 7933],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 0,
        point: [-3848, -200, 6278],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 0,
        point: [-965, -263, 6092],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 0,
        point: [1607, 2465, 6329],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 0,
        point: [2824, 180, 3548],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 0,
        point: [1236, 136, 945],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [448, 136, 564],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [448, 136, 564],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [448, 136, 564],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 0,
        point: [448, 136, 564],
    },
];

/// Spline oficial `sIntroStartToPipeFocus` (`src/game/camera.c:6397`).
pub const INTRO_START_TO_PIPE_FOCUS: [CutsceneSplinePoint; 23] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 50,
        point: [1753, 29800, 8999],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 50,
        point: [1753, 29800, 8999],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 50,
        point: [1753, 8580, 8999],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 100,
        point: [1753, 8580, 8999],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 50,
        point: [520, 5400, 8674],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 50,
        point: [122, 4437, 7875],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 50,
        point: [316, 3333, 6538],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 36,
        point: [-1526, 2189, 5448],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 50,
        point: [-1517, 452, 1731],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 50,
        point: [-6659, -181, 3109],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 17,
        point: [-6649, 183, 3618],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 20,
        point: [-6009, -214, 4395],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 50,
        point: [-5258, -175, 5449],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 36,
        point: [-5158, -266, 7651],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 26,
        point: [-3351, -192, 6222],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 25,
        point: [-483, -137, 6060],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 100,
        point: [1833, 2211, 5962],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 26,
        point: [3022, 207, 3090],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 20,
        point: [1250, 197, 449],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 50,
        point: [248, 191, 227],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 0,
        point: [48, 191, 227],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 0,
        point: [48, 191, 227],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 0,
        point: [48, 191, 227],
    },
];

/// Spline oficial `sIntroPipeToDialogPosition` (`src/game/camera.c:6417`).
pub const INTRO_PIPE_TO_DIALOG_POS: [CutsceneSplinePoint; 14] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-785, 625, 4527],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 0,
        point: [-785, 625, 4527],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 0,
        point: [-1286, 644, 4376],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 0,
        point: [-1286, 623, 4387],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 0,
        point: [-1286, 388, 3963],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 0,
        point: [-1286, 358, 4093],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 0,
        point: [-1386, 354, 4159],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 0,
        point: [-1477, 306, 4223],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 0,
        point: [-1540, 299, 4378],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 0,
        point: [-1473, 316, 4574],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 485, 5017],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 485, 5017],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 485, 5017],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 0,
        point: [-1328, 485, 5017],
    },
];

/// Spline oficial US `sIntroPipeToDialogFocus` (`src/game/camera.c:6437`).
pub const INTRO_PIPE_TO_DIALOG_FOCUS: [CutsceneSplinePoint; 14] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 20,
        point: [-1248, 450, 4596],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 59,
        point: [-1258, 485, 4606],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 59,
        point: [-1379, 344, 4769],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 20,
        point: [-1335, 366, 4815],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 23,
        point: [-1315, 370, 4450],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 40,
        point: [-1322, 333, 4591],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 25,
        point: [-1185, 329, 4616],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 21,
        point: [-1059, 380, 4487],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 14,
        point: [-1086, 421, 4206],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 21,
        point: [-1321, 346, 4098],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 385, 4354],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 385, 4354],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-1328, 385, 4354],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 0,
        point: [-1328, 385, 4354],
    },
];

/// Evalúa la B-spline cúbica uniforme de `camera.c:evaluate_cubic_spline`.
#[must_use]
pub fn evaluate_cubic_spline(u: f32, a0: Vec3f, a1: Vec3f, a2: Vec3f, a3: Vec3f) -> Vec3f {
    let u = u.clamp(0.0, 1.0);
    let mu = 1.0 - u;
    let b0 = (mu * mu * mu) / 6.0;
    let b1 = (u * u * u) * 0.5 - u * u + 0.666_666_7;
    let b2 = -(u * u * u) * 0.5 + (u * u) * 0.5 + u * 0.5 + 0.166_666_67;
    let b3 = (u * u * u) / 6.0;
    Vec3f::new(
        b0 * a0.x + b1 * a1.x + b2 * a2.x + b3 * a3.x,
        b0 * a0.y + b1 * a1.y + b2 * a2.y + b3 * a3.y,
        b0 * a0.z + b1 * a1.z + b2 * a2.z + b3 * a3.z,
    )
}

/// Avanza un par `(pos, focus)` sobre las tablas `CutsceneSplinePoint` de `camera.c:move_point_along_spline`.
/// Devuelve `(pos, focus, finished)`.
pub fn advance_spline_pair(
    pos_spline: &[CutsceneSplinePoint],
    focus_spline: &[CutsceneSplinePoint],
    segment: &mut usize,
    progress: &mut f32,
) -> (Vec3f, Vec3f, bool) {
    let seg = *segment;
    if seg + 3 >= pos_spline.len()
        || seg + 3 >= focus_spline.len()
        || focus_spline[seg].index == -1
        || focus_spline[seg + 1].index == -1
        || focus_spline[seg + 2].index == -1
    {
        let last = pos_spline.len().saturating_sub(2);
        let p = pt_to_vec(pos_spline[last]);
        let f = pt_to_vec(focus_spline[last]);
        return (p, f, true);
    }

    let u = *progress;
    let pos = evaluate_cubic_spline(
        u,
        pt_to_vec(pos_spline[seg]),
        pt_to_vec(pos_spline[seg + 1]),
        pt_to_vec(pos_spline[seg + 2]),
        pt_to_vec(pos_spline[seg + 3]),
    );
    let focus = evaluate_cubic_spline(
        u,
        pt_to_vec(focus_spline[seg]),
        pt_to_vec(focus_spline[seg + 1]),
        pt_to_vec(focus_spline[seg + 2]),
        pt_to_vec(focus_spline[seg + 3]),
    );

    let s1 = if focus_spline[seg + 1].speed != 0 {
        1.0 / f32::from(focus_spline[seg + 1].speed)
    } else {
        0.0
    };
    let s2 = if focus_spline[seg + 2].speed != 0 {
        1.0 / f32::from(focus_spline[seg + 2].speed)
    } else {
        0.0
    };
    let delta = (s2 - s1) * u + s1;
    if delta <= 0.0 {
        return (pos, focus, true);
    }

    *progress += delta;
    let mut finished = false;
    if *progress >= 1.0 {
        *segment += 1;
        *progress -= 1.0;
        if *segment + 3 >= focus_spline.len() || focus_spline[*segment + 3].index == -1 {
            finished = true;
        }
    }
    (pos, focus, finished)
}

const fn pt_to_vec(p: CutsceneSplinePoint) -> Vec3f {
    Vec3f::new(p.point[0] as f32, p.point[1] as f32, p.point[2] as f32)
}

/// Transforma las splines reflejadas `sIntroStartToPipe*` al mundo de `CastleGrounds` (`camera.c:9510`).
#[must_use]
pub fn transform_start_to_pipe(raw: Vec3f) -> Vec3f {
    Vec3f::new(
        -raw.x + INTRO_PIPE_WORLD_POS.x,
        raw.y + INTRO_PIPE_WORLD_POS.y,
        -raw.z + INTRO_PIPE_WORLD_POS.z,
    )
}

/// Etapa activa de la cinemática de apertura.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IntroCutsceneStage {
    /// Sin cinemática activa (juego normal).
    #[default]
    Inactive,
    /// Fase 1: Carta de la Princesa Peach (`MODEL_PEACH` + `DIALOG_020` + voz).
    PeachLetter,
    /// Fase 2: Sobrevuelo de Lakitu y bandadas de pájaros por el exterior del Castillo.
    LakituFlyby,
    /// Fase 3: Salida de Mario de la tubería verde + saludo *"Okey-dokey!"* + diálogo de Lakitu.
    MarioPipeAppear,
}

const MODEL_BIRDS_ID: u8 = 0x54;
const MODEL_LAKITU_ID: u8 = 0x66;
const MODEL_PEACH_ID: u8 = 0xDE;
const MODEL_WARP_PIPE_ID: u8 = 0x16;
const MODEL_MARIO_ID: u8 = 0x01;

/// Estado completo de la cinemática de apertura (`0` asignaciones dinámicas).
#[derive(Clone, Copy, Debug)]
pub struct IntroCutsceneState {
    /// Etapa activa de la cinemática.
    pub stage: IntroCutsceneStage,
    /// Fotograma local dentro de la etapa actual.
    pub timer: u16,
    /// Tramo activo en las tablas de B-spline.
    pub spline_seg: usize,
    /// Progreso `[0.0, 1.0)` dentro del tramo activo.
    pub spline_prog: f32,
    /// Posición actual de la cámara en coordenadas de mundo.
    pub cam_pos: Vec3f,
    /// Punto de enfoque actual de la cámara.
    pub cam_focus: Vec3f,
    /// Campo de visión vertical en grados (`12°..45°`).
    pub fov_deg: f32,
    /// Posición animada de Mario al salir de la tubería.
    pub mario_pos: Vec3f,
    /// Rumbo `s16` de Mario durante su salto y saludo.
    pub mario_yaw: i16,
    /// Si la tubería verde sigue emergida sobre el césped.
    pub pipe_visible: bool,
    /// Cuadro de diálogo paginado para la carta de Peach y la bienvenida de Lakitu.
    pub dialog: DialogBox,
}

impl Default for IntroCutsceneState {
    fn default() -> Self {
        Self::const_new()
    }
}

impl IntroCutsceneState {
    /// Constructor `const` sin huella en pila.
    #[must_use]
    pub const fn const_new() -> Self {
        let p0 = Vec3f::new(-2_122.0 - 1_328.0, 8_762.0 + 260.0, -9_114.0 + 4_664.0);
        let f0 = Vec3f::new(-1_753.0 - 1_328.0, 29_800.0 + 260.0, -8_999.0 + 4_664.0);
        Self {
            stage: IntroCutsceneStage::Inactive,
            timer: 0,
            spline_seg: 0,
            spline_prog: 0.0,
            cam_pos: p0,
            cam_focus: f0,
            fov_deg: 45.0,
            mario_pos: INTRO_PIPE_WORLD_POS,
            mario_yaw: 0,
            pipe_visible: true,
            dialog: DialogBox::const_new(),
        }
    }

    /// Devuelve `true` si la cinemática de apertura está en ejecución.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        !matches!(self.stage, IntroCutsceneStage::Inactive)
    }

    /// Arranca la cinemática de apertura para una partida nueva (`SAVE_FLAG_FILE_EXISTS == 0`).
    pub fn start(&mut self) {
        *self = Self::const_new();
        self.stage = IntroCutsceneStage::PeachLetter;
        self.fov_deg = 12.0;
    }

    /// Avanza un fotograma de la cinemática.
    ///
    /// Devuelve `(finished, Option<MusicTrack>, Option<SoundEffect>)`. Cuando `finished == true`,
    /// la plataforma debe marcar `SAVE_FLAG_FILE_EXISTS` y situar a Mario en `INTRO_PIPE_WORLD_POS`.
    pub fn step(
        &mut self,
        archive: Option<&AssetArchive<'_>>,
        input: &ControllerState,
    ) -> (bool, Option<MusicTrack>, Option<SoundEffect>) {
        if !self.is_active() {
            return (false, None, None);
        }

        // Permitir saltar la cinemática con `START` tras los primeros 15 fotogramas.
        if self.timer > 15 && input.just_pressed(buttons::START) {
            self.stage = IntroCutsceneStage::Inactive;
            self.dialog.close();
            return (
                true,
                Some(MusicTrack::None),
                Some(SoundEffect::MarioLetsAGo),
            );
        }

        let mut music = None;
        let mut sfx = None;

        match self.stage {
            IntroCutsceneStage::Inactive => {}
            IntroCutsceneStage::PeachLetter => {
                // Zoom suave `12° -> 30°` (`cutscene_intro_peach_zoom_fov`).
                self.fov_deg = (self.fov_deg + 0.25).min(30.0);
                if self.timer == 20 {
                    music = Some(MusicTrack::PeachMessage);
                    self.dialog.open_from_archive(20, archive); // DIALOG_020: "Dear Mario: Please come to the castle..."
                }
                if self.timer == 36 {
                    sfx = Some(SoundEffect::PeachDearMario);
                }
                if self.dialog.is_open() && input.just_pressed(buttons::A | buttons::B) {
                    let _ = self.dialog.advance_page();
                }
                self.timer = self.timer.saturating_add(1);
                if (self.timer > 90 && !self.dialog.is_open()) || self.timer >= 270 {
                    self.dialog.close();
                    self.stage = IntroCutsceneStage::LakituFlyby;
                    self.timer = 0;
                    self.spline_seg = 0;
                    self.spline_prog = 0.0;
                    self.fov_deg = 45.0;
                    music = Some(MusicTrack::IntroCutscene);
                }
            }
            IntroCutsceneStage::LakituFlyby => {
                let (raw_p, raw_f, done) = advance_spline_pair(
                    &INTRO_START_TO_PIPE_POS,
                    &INTRO_START_TO_PIPE_FOCUS,
                    &mut self.spline_seg,
                    &mut self.spline_prog,
                );
                self.cam_pos = transform_start_to_pipe(raw_p);
                self.cam_focus = transform_start_to_pipe(raw_f);
                self.timer = self.timer.saturating_add(1);
                if done || self.timer >= 720 {
                    self.stage = IntroCutsceneStage::MarioPipeAppear;
                    self.timer = 0;
                    self.spline_seg = 0;
                    self.spline_prog = 0.1;
                    self.pipe_visible = true;
                }
            }
            IntroCutsceneStage::MarioPipeAppear => {
                let (p, mut f, _done) = advance_spline_pair(
                    &INTRO_PIPE_TO_DIALOG_POS,
                    &INTRO_PIPE_TO_DIALOG_FOCUS,
                    &mut self.spline_seg,
                    &mut self.spline_prog,
                );
                self.cam_pos = p;

                // Animación exacta de salida de tubería (`ACT_INTRO_CUTSCENE`):
                // 0..30: tubería emerge; 30..74: salto parabólico con giro "Yahoo!"; 74..115: saludo "Okey-dokey!".
                if self.timer == 30 {
                    sfx = Some(SoundEffect::MarioYahoo);
                } else if self.timer == 76 {
                    sfx = Some(SoundEffect::MarioOkeyDokey);
                } else if self.timer == 118 {
                    self.pipe_visible = false;
                    self.dialog.open_from_archive(33, archive); // DIALOG_033 / Lakitu Bros bienvenida
                }

                if self.timer < 30 {
                    self.mario_pos = Vec3f::new(
                        INTRO_PIPE_WORLD_POS.x,
                        INTRO_PIPE_WORLD_POS.y - 40.0 + f32::from(self.timer) * 1.5,
                        INTRO_PIPE_WORLD_POS.z,
                    );
                } else if self.timer < 76 {
                    let u = f32::from(self.timer - 30) / 46.0;
                    let arc = 4.0 * u * (1.0 - u) * 240.0;
                    self.mario_pos = Vec3f::new(
                        INTRO_PIPE_WORLD_POS.x,
                        INTRO_PIPE_WORLD_POS.y + arc,
                        INTRO_PIPE_WORLD_POS.z - u * 180.0,
                    );
                    self.mario_yaw = self.mario_yaw.wrapping_add(0x1400);
                } else {
                    self.mario_pos = Vec3f::new(
                        INTRO_PIPE_WORLD_POS.x,
                        INTRO_PIPE_WORLD_POS.y,
                        INTRO_PIPE_WORLD_POS.z - 180.0,
                    );
                    self.mario_yaw = atan2s(
                        self.cam_pos.z - self.mario_pos.z,
                        self.cam_pos.x - self.mario_pos.x,
                    );
                }

                if f.y < self.mario_pos.y + 80.0 {
                    f.y = self.mario_pos.y + 80.0;
                }
                self.cam_focus = f;

                if self.dialog.is_open() && input.just_pressed(buttons::A | buttons::B) {
                    let _ = self.dialog.advance_page();
                }

                self.timer = self.timer.saturating_add(1);
                if (self.timer > 135 && !self.dialog.is_open()) || self.timer >= 300 {
                    self.dialog.close();
                    self.stage = IntroCutsceneStage::Inactive;
                    return (true, Some(MusicTrack::None), None);
                }
            }
        }

        (false, music, sfx)
    }

    /// Matrices `(view, proj)` activas de la cámara cinemática.
    #[must_use]
    pub fn camera_matrices(&self) -> (Mat4, Mat4) {
        let view = Mat4::look_at(self.cam_pos, self.cam_focus, 0);
        let proj = Mat4::perspective(
            self.fov_deg,
            SCREEN_WIDTH / SCREEN_HEIGHT,
            100.0,
            24_000.0,
            1.0,
        );
        (view, proj)
    }

    /// Añade los actores exclusivos de la cinemática (`Peach`, `Lakitu`, bandadas `Birds`,
    /// `Warp Pipe`, `Mario` saliendo de la tubería y cuadro `DialogBox`) sobre una `DrawList`
    /// que ya contiene el terreno y objetos de `CastleGrounds`.
    pub fn append_cutscene_actors(&self, archive: Option<&AssetArchive<'_>>, list: &mut DrawList) {
        if !self.is_active() {
            return;
        }
        if self.stage == IntroCutsceneStage::PeachLetter && self.timer < 18 {
            list.transition = ScreenTransition::FadeColor {
                rgb565: 0xFFFF,
                alpha: 255_u8.saturating_sub((self.timer as u8) * 14),
            };
        }

        if let Some(archive) = archive {
            match self.stage {
                IntroCutsceneStage::Inactive => {}
                IntroCutsceneStage::PeachLetter => {
                    // Posicionar a la Princesa Peach frente al foco de la cámara (`intro_peach.inc.c:28-35`).
                    let dir = (self.cam_focus - self.cam_pos).normalize();
                    let peach_pos = Vec3f::new(
                        self.cam_pos.x + dir.x * 260.0,
                        self.cam_pos.y + dir.y * 260.0 - 48.0,
                        self.cam_pos.z + dir.z * 260.0,
                    );
                    let yaw = atan2s(self.cam_pos.z - peach_pos.z, self.cam_pos.x - peach_pos.x);
                    let translucent = self.timer < 30 || self.timer > 235;
                    push_cutscene_model(
                        archive,
                        list,
                        LevelId::CastleGrounds as u8,
                        MODEL_PEACH_ID,
                        peach_pos,
                        Vec3s::new(0, yaw, 0),
                        1.0,
                        translucent,
                    );
                }
                IntroCutsceneStage::LakituFlyby => {
                    // Lakitu volando delante de la cámara + bandada de 5 pájaros (`intro_scene.inc.c:48-76`).
                    let dir = (self.cam_focus - self.cam_pos).normalize();
                    let t_ang = (self.timer as i16).wrapping_mul(900);
                    let lakitu_pos = Vec3f::new(
                        self.cam_pos.x + dir.x * 340.0 + sins(t_ang) * 75.0,
                        self.cam_pos.y + dir.y * 340.0 + coss(t_ang) * 35.0 - 20.0,
                        self.cam_pos.z + dir.z * 340.0,
                    );
                    let lakitu_yaw = atan2s(dir.z, dir.x);
                    push_cutscene_model(
                        archive,
                        list,
                        LevelId::CastleGrounds as u8,
                        MODEL_LAKITU_ID,
                        lakitu_pos,
                        Vec3s::new(0, lakitu_yaw, 0),
                        1.0,
                        false,
                    );

                    let bird_offsets: [(f32, f32, f32); 5] = [
                        (-120.0, 110.0, 460.0),
                        (130.0, 145.0, 560.0),
                        (-60.0, 195.0, 650.0),
                        (190.0, 80.0, 500.0),
                        (20.0, 160.0, 720.0),
                    ];
                    for (bi, &(ox, oy, oz)) in bird_offsets.iter().enumerate() {
                        let flap = sins(t_ang.wrapping_add((bi as i16) * 0x2200)) * 24.0;
                        let bp = Vec3f::new(
                            self.cam_pos.x + dir.x * oz + ox,
                            self.cam_pos.y + dir.y * oz + oy + flap,
                            self.cam_pos.z + dir.z * oz,
                        );
                        push_cutscene_model(
                            archive,
                            list,
                            LevelId::CastleGrounds as u8,
                            MODEL_BIRDS_ID,
                            bp,
                            Vec3s::new(0, lakitu_yaw, 0),
                            1.0,
                            false,
                        );
                    }

                    push_cutscene_model(
                        archive,
                        list,
                        LevelId::CastleGrounds as u8,
                        MODEL_WARP_PIPE_ID,
                        INTRO_PIPE_WORLD_POS,
                        Vec3s::ZERO,
                        1.0,
                        false,
                    );
                }
                IntroCutsceneStage::MarioPipeAppear => {
                    if self.pipe_visible {
                        let pipe_y_scale = if self.timer < 20 {
                            (f32::from(self.timer) / 20.0).max(0.1)
                        } else if self.timer > 102 {
                            (1.0 - f32::from(self.timer - 102) / 16.0).max(0.1)
                        } else {
                            1.0
                        };
                        push_cutscene_model(
                            archive,
                            list,
                            LevelId::CastleGrounds as u8,
                            MODEL_WARP_PIPE_ID,
                            INTRO_PIPE_WORLD_POS,
                            Vec3s::ZERO,
                            pipe_y_scale,
                            false,
                        );
                    }
                    if self.timer >= 24 {
                        push_cutscene_model(
                            archive,
                            list,
                            MODEL_LEVEL_GLOBAL,
                            MODEL_MARIO_ID,
                            self.mario_pos,
                            Vec3s::new(0, self.mario_yaw, 0),
                            1.0,
                            false,
                        );
                    }
                    // Lakitu flotando frente a Mario durante el saludo y diálogo.
                    let t_ang = (self.timer as i16).wrapping_mul(750);
                    let lakitu_pos = Vec3f::new(
                        self.mario_pos.x - 140.0 + sins(t_ang) * 28.0,
                        self.mario_pos.y + 150.0 + coss(t_ang) * 18.0,
                        self.mario_pos.z - 220.0,
                    );
                    let lyaw = atan2s(
                        self.mario_pos.z - lakitu_pos.z,
                        self.mario_pos.x - lakitu_pos.x,
                    );
                    push_cutscene_model(
                        archive,
                        list,
                        LevelId::CastleGrounds as u8,
                        MODEL_LAKITU_ID,
                        lakitu_pos,
                        Vec3s::new(0, lyaw, 0),
                        1.0,
                        false,
                    );
                }
            }
        }

        if self.dialog.is_open() {
            self.dialog.emit_2d_elements(archive, &mut list.hud_2d);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_cutscene_model(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    level: u8,
    model_id: u8,
    pos: Vec3f,
    rot: Vec3s,
    scale: f32,
    translucent: bool,
) {
    let parts = archive
        .model(level, model_id)
        .or_else(|| archive.model(MODEL_LEVEL_GLOBAL, model_id));
    let Some(parts) = parts else {
        return;
    };
    let rot_m = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, rot);
    let pos_m = Mat4::from_translation(pos.x, pos.y, pos.z);
    let flags = if translucent {
        draw_flags::TRANSLUCENT_ALPHA
    } else {
        0
    };
    for part in parts {
        if part.part_flags & rm64_assets::ModelPart::PART_LOD_FAR != 0 {
            continue;
        }
        if part.branch != rm64_assets::ModelPart::SIN_RAMA && part.branch != 0 {
            continue;
        }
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
            flags,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cinematica_apertura_recorre_carta_spline_lakitu_y_tuberia_hasta_terminar() {
        let mut cs = IntroCutsceneState::const_new();
        cs.start();
        assert_eq!(cs.stage, IntroCutsceneStage::PeachLetter);

        let mut mem = ControllerState::memoria();
        let mut saw_lakitu = false;
        let mut saw_pipe = false;
        let mut finished = false;

        for _ in 0..1_400 {
            // Pulsamos A periódicamente para avanzar las páginas de diálogo sin saltar con START.
            let btn = if cs.dialog.is_open() { buttons::A } else { 0 };
            let (done, _, _) = cs.step(None, &mem.siguiente(0, 0, btn));
            if cs.stage == IntroCutsceneStage::LakituFlyby {
                saw_lakitu = true;
            }
            if cs.stage == IntroCutsceneStage::MarioPipeAppear {
                saw_pipe = true;
            }
            if done {
                finished = true;
                break;
            }
        }

        assert!(
            saw_lakitu,
            "debe recorrer la spline de sobrevuelo de Lakitu"
        );
        assert!(saw_pipe, "debe ejecutar la salida de Mario por la tubería");
        assert!(finished, "la cinemática debe concluir y entregar control");
        // Al concluir cerca de la tubería, Mario queda frente a (-1328, 260, 4484).
        assert!((cs.mario_pos.x - INTRO_PIPE_WORLD_POS.x).abs() < 1.0);
    }
}
