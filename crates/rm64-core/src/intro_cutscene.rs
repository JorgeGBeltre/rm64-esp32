//! Cinemática de apertura de partida nueva (`CUTSCENE_INTRO_PEACH`, `src/game/camera.c`,
//! `src/game/behaviors/{intro_scene,intro_peach,intro_lakitu,cloud}.inc.c`,
//! `src/game/mario_actions_cutscene.c:act_intro_cutscene`, `src/game/ingame_menu.c:2319-2388`):
//! 1. **Carta de la Princesa Peach** (`MODEL_PEACH` esquelético `animFrame = 100` con `pitch = 0x400`,
//!    `yaw = 0x7500`, `roll = -0x3700` a `186 u`, `clamp_pitch(±0x3B00)`, fundido blanco de `90` cuadros,
//!    pergamino + tinta oscura + firma rosa en `f65`, voz `PeachDearMario` en `f83`, `FOV 8° -> 30°` y
//!    transición `PeachResetFov` de `35` cuadros `30° -> 45°` con desvanecimiento `-8/f`).
//! 2. **Sobrevuelo de Lakitu y su nube (`bhvCloud`, `MODEL_MIST`) por el Castillo de Peach** durante
//!    `820` cuadros siguiendo `sIntroStartToPipePosition`/`Focus` y las curvas propias de Lakitu
//!    `gIntroLakituStartToPipeFocus`/`OffsetFromCamera` + espiral en `(-1128, 560, 4664)` (sin pájaros
//!    inventados en la apertura), parpadeo en `73/74/82/84` y efectos en `534` y `818`.
//! 3. **Aparición vertical de la tubería verde y salto de Mario** (`y: 60 -> 260 -> 50` a escala `1.0`,
//!    `MARIO_ANIM_SINGLE_JUMP` sin giro con `vel.y = 60`, `forward_vel = 10` + `"Yahoo!"`, aterrizaje
//!    `MARIO_ANIM_LAND_FROM_SINGLE_JUMP` + `"Haha!"` en `(-1328, 260, 4354)`, `DIALOG_033` en `f250`
//!    esperando confirmación del jugador y entrega continua a `ACT_IDLE` sin recolocar ni cortar cámara).

#![allow(clippy::float_arithmetic)]

use libm::sqrtf;
use rm64_assets::{
    draw_flags, AssetArchive, DrawCmd, DrawElement2D, DrawList, Hud2DList, Layer, MaterialRef,
    MeshRef, ScreenTransition, MODEL_LEVEL_GLOBAL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{atan2s, coss, sins, Mat4, Vec3f, Vec3s};

use crate::audio::{MusicTrack, SoundEffect};
use crate::dialog::DialogBox;
use crate::level::LevelId;
use crate::mario::animation::ids as mario_anims;
use crate::mario::MarioState;
use crate::skeleton::{self, AnimOverrides, MarioVisualParams};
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

/// Spline `gIntroLakituStartToPipeFocus` (`src/game/camera.c:9684`, desplazamiento cámara→Lakitu).
pub const INTRO_LAKITU_START_TO_PIPE_FOCUS: [CutsceneSplinePoint; 35] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 32,
        point: [58, -250, 346],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 50,
        point: [-159, -382, 224],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 37,
        point: [0, -277, 237],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 15,
        point: [1, -44, 245],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 35,
        point: [0, -89, 228],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 15,
        point: [28, 3, 259],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 25,
        point: [-38, -201, 371],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 20,
        point: [-642, 118, 652],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 25,
        point: [103, -90, 861],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 25,
        point: [294, 145, 579],
    },
    CutsceneSplinePoint {
        index: 10,
        speed: 30,
        point: [220, -42, 500],
    },
    CutsceneSplinePoint {
        index: 11,
        speed: 20,
        point: [10, -134, 200],
    },
    CutsceneSplinePoint {
        index: 12,
        speed: 20,
        point: [-143, -145, 351],
    },
    CutsceneSplinePoint {
        index: 13,
        speed: 14,
        point: [-256, -65, 528],
    },
    CutsceneSplinePoint {
        index: 14,
        speed: 20,
        point: [-251, -52, 459],
    },
    CutsceneSplinePoint {
        index: 15,
        speed: 25,
        point: [-382, 520, 395],
    },
    CutsceneSplinePoint {
        index: 16,
        speed: 25,
        point: [-341, 240, 653],
    },
    CutsceneSplinePoint {
        index: 17,
        speed: 5,
        point: [-262, 700, 143],
    },
    CutsceneSplinePoint {
        index: 18,
        speed: 15,
        point: [-760, 32, 27],
    },
    CutsceneSplinePoint {
        index: 19,
        speed: 20,
        point: [-756, -6, -26],
    },
    CutsceneSplinePoint {
        index: 20,
        speed: 20,
        point: [-613, 5, 424],
    },
    CutsceneSplinePoint {
        index: 21,
        speed: 20,
        point: [-22, -100, 312],
    },
    CutsceneSplinePoint {
        index: 22,
        speed: 25,
        point: [212, 80, 61],
    },
    CutsceneSplinePoint {
        index: 23,
        speed: 20,
        point: [230, -28, 230],
    },
    CutsceneSplinePoint {
        index: 24,
        speed: 35,
        point: [-83, -51, 303],
    },
    CutsceneSplinePoint {
        index: 25,
        speed: 17,
        point: [126, 90, 640],
    },
    CutsceneSplinePoint {
        index: 26,
        speed: 9,
        point: [158, 95, 763],
    },
    CutsceneSplinePoint {
        index: 27,
        speed: 8,
        point: [113, -25, 1033],
    },
    CutsceneSplinePoint {
        index: 28,
        speed: 20,
        point: [57, -53, 1291],
    },
    CutsceneSplinePoint {
        index: 29,
        speed: 15,
        point: [73, -34, 1350],
    },
    CutsceneSplinePoint {
        index: 30,
        speed: 7,
        point: [0, 96, 1400],
    },
    CutsceneSplinePoint {
        index: 31,
        speed: 8,
        point: [-59, 269, 1450],
    },
    CutsceneSplinePoint {
        index: 32,
        speed: 15,
        point: [57, 1705, 1500],
    },
    CutsceneSplinePoint {
        index: 0,
        speed: 15,
        point: [-227, 511, 1550],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 15,
        point: [-227, 511, 1600],
    },
];

/// Spline `gIntroLakituStartToPipeOffsetFromCamera` (`src/game/camera.c:9699`, vector de mirada local de Lakitu).
pub const INTRO_LAKITU_START_TO_PIPE_OFFSET: [CutsceneSplinePoint; 35] = [
    CutsceneSplinePoint {
        index: 0,
        speed: 0,
        point: [-46, 87, -15],
    },
    CutsceneSplinePoint {
        index: 1,
        speed: 0,
        point: [-38, 91, -11],
    },
    CutsceneSplinePoint {
        index: 2,
        speed: 0,
        point: [-31, 93, -13],
    },
    CutsceneSplinePoint {
        index: 3,
        speed: 0,
        point: [-50, 84, -16],
    },
    CutsceneSplinePoint {
        index: 4,
        speed: 0,
        point: [-52, 83, -17],
    },
    CutsceneSplinePoint {
        index: 5,
        speed: 0,
        point: [-10, 99, 3],
    },
    CutsceneSplinePoint {
        index: 6,
        speed: 0,
        point: [-54, 83, -10],
    },
    CutsceneSplinePoint {
        index: 7,
        speed: 0,
        point: [-31, 85, -40],
    },
    CutsceneSplinePoint {
        index: 8,
        speed: 0,
        point: [-34, 91, 19],
    },
    CutsceneSplinePoint {
        index: 9,
        speed: 0,
        point: [-9, 95, 28],
    },
    CutsceneSplinePoint {
        index: 10,
        speed: 0,
        point: [17, 72, 66],
    },
    CutsceneSplinePoint {
        index: 11,
        speed: 0,
        point: [88, -7, 45],
    },
    CutsceneSplinePoint {
        index: 12,
        speed: 0,
        point: [96, -6, -26],
    },
    CutsceneSplinePoint {
        index: 13,
        speed: 0,
        point: [56, -1, -82],
    },
    CutsceneSplinePoint {
        index: 14,
        speed: 0,
        point: [40, 65, -63],
    },
    CutsceneSplinePoint {
        index: 15,
        speed: 0,
        point: [-26, -3, -96],
    },
    CutsceneSplinePoint {
        index: 16,
        speed: 0,
        point: [92, 82, 19],
    },
    CutsceneSplinePoint {
        index: 17,
        speed: 0,
        point: [92, 32, 19],
    },
    CutsceneSplinePoint {
        index: 18,
        speed: 0,
        point: [92, 32, 19],
    },
    CutsceneSplinePoint {
        index: 19,
        speed: 0,
        point: [92, 102, 19],
    },
    CutsceneSplinePoint {
        index: 20,
        speed: 0,
        point: [-69, 59, -70],
    },
    CutsceneSplinePoint {
        index: 21,
        speed: 0,
        point: [-77, 109, -61],
    },
    CutsceneSplinePoint {
        index: 22,
        speed: 0,
        point: [-87, 59, -46],
    },
    CutsceneSplinePoint {
        index: 23,
        speed: 0,
        point: [-99, -3, 11],
    },
    CutsceneSplinePoint {
        index: 24,
        speed: 0,
        point: [-99, -11, 5],
    },
    CutsceneSplinePoint {
        index: 25,
        speed: 0,
        point: [-97, -6, 19],
    },
    CutsceneSplinePoint {
        index: 26,
        speed: 0,
        point: [-97, 22, -7],
    },
    CutsceneSplinePoint {
        index: 27,
        speed: 0,
        point: [-98, -11, -13],
    },
    CutsceneSplinePoint {
        index: 28,
        speed: 0,
        point: [-97, -11, 19],
    },
    CutsceneSplinePoint {
        index: 29,
        speed: 0,
        point: [-91, -11, 38],
    },
    CutsceneSplinePoint {
        index: 30,
        speed: 0,
        point: [-76, -11, 63],
    },
    CutsceneSplinePoint {
        index: 31,
        speed: 0,
        point: [-13, 33, 93],
    },
    CutsceneSplinePoint {
        index: 32,
        speed: 0,
        point: [51, -11, 84],
    },
    CutsceneSplinePoint {
        index: 33,
        speed: 0,
        point: [51, -11, 84],
    },
    CutsceneSplinePoint {
        index: -1,
        speed: 0,
        point: [51, -11, 84],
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

/// Equivalente exacto a `vec3f_get_dist_and_angle` (`src/engine/math_util.c:633`).
#[must_use]
pub fn vec3f_get_dist_and_angle(from: Vec3f, to: Vec3f) -> (f32, i16, i16) {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let dz = to.z - from.z;
    let horiz = sqrtf(dx * dx + dz * dz);
    let dist = sqrtf(dx * dx + dy * dy + dz * dz);
    let pitch = atan2s(horiz, dy);
    let yaw = atan2s(dz, dx);
    (dist, pitch, yaw)
}

/// Equivalente exacto a `vec3f_set_dist_and_angle` (`src/engine/math_util.c:647`).
#[must_use]
pub fn vec3f_set_dist_and_angle(from: Vec3f, dist: f32, pitch: i16, yaw: i16) -> Vec3f {
    let cp = coss(pitch);
    Vec3f::new(
        from.x + dist * cp * sins(yaw),
        from.y + dist * sins(pitch),
        from.z + dist * cp * coss(yaw),
    )
}

/// Equivalente exacto a `clamp_pitch(from, to, maxPitch, minPitch)` (`src/game/camera.c:3974`).
pub fn clamp_pitch(from: Vec3f, to: &mut Vec3f, max_pitch: i16, min_pitch: i16) {
    let (dist, mut pitch, yaw) = vec3f_get_dist_and_angle(from, *to);
    if pitch > max_pitch {
        pitch = max_pitch;
    }
    if pitch < min_pitch {
        pitch = min_pitch;
    }
    *to = vec3f_set_dist_and_angle(from, dist, pitch, yaw);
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

/// Etapa activa de la cinemática de apertura (`sCutsceneIntroPeach`, `camera.c:10541-10551`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IntroCutsceneStage {
    /// Sin cinemática activa (juego normal).
    #[default]
    Inactive,
    /// Fase 1 (`cutscene_intro_peach_letter`): Peach lee la carta (`f65` pergamino/música, `f83` voz).
    PeachLetter,
    /// Fase 1b (`cutscene_intro_peach_reset_fov`, `35` cuadros): retorno suave `FOV 30° -> 45°` y fade de Peach.
    PeachResetFov,
    /// Fase 2 (`cutscene_intro_peach_fly_to_pipe`, `820` cuadros): vuelo de Lakitu en su nube hacia la tubería.
    LakituFlyby,
    /// Fase 3 (`cutscene_intro_peach_mario_appears` + `dialog`): emergencia vertical de tubería, salto sin giro y `DIALOG_033`.
    MarioPipeAppear,
}

/// Sub-estado de `act_intro_cutscene` (`src/game/mario_actions_cutscene.c:1772-1781`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum IntroPipePhase {
    /// Esperando a que `cameraEvent` se limpie en `LakituFlyby` (`t = 717`) + `37` cuadros.
    #[default]
    WaitSpawn,
    /// `intro_cutscene_raise_pipe`: sube `+10 u/f` de `y = 60` a `260` (`38` cuadros, `SOUND_MENU_EXIT_PIPE`).
    RaisePipe,
    /// `intro_cutscene_jump_out_of_pipe`: espera hasta `118` cuadros (`HUD` en `25`) y salta con `vy = 60, fv = 10`.
    JumpOutOfPipe,
    /// `intro_cutscene_land_outside_pipe`: reproduce `MARIO_ANIM_LAND_FROM_SINGLE_JUMP` (`22` cuadros).
    LandOutsidePipe,
    /// `intro_cutscene_lower_pipe`: baja `-5 u/f` hasta `y <= 50` (`SOUND_MENU_ENTER_PIPE`) y borra la tubería.
    LowerPipe,
    /// `intro_cutscene_set_mario_to_idle`: Mario espera quieto en `FIRST_PERSON` hasta que cierre `DIALOG_033`.
    WaitDialogEnd,
}

const MODEL_LAKITU_ID: u8 = 0x66;
const MODEL_MIST_ID: u8 = 0x8E;
const MODEL_PEACH_ID: u8 = 0xDE;
const MODEL_WARP_PIPE_ID: u8 = 0x16;
const MODEL_MARIO_ID: u8 = 0x01;

/// Alturas relativas de las 5 bolas de nube de Lakitu (`sCloudPartHeights`, `cloud.inc.c:15`).
const CLOUD_PART_HEIGHTS: [f32; 5] = [11.0, 8.0, 12.0, 8.0, 9.0];

/// Ciclo oficial de parpadeo (`gMarioBlinkAnimation`, `mario_misc.c:67`).
const PEACH_BLINK_TABLE: [u8; 7] = [1, 2, 1, 0, 1, 2, 1];

/// Duración de lectura plena de la carta en US (`PEACH_MESSAGE_TIMER`, `ingame_menu.c:2307`).
const PEACH_MESSAGE_TIMER_US: u16 = 250;

/// Estado completo de la cinemática de apertura (`0` asignaciones dinámicas).
#[derive(Clone, Copy, Debug)]
pub struct IntroCutsceneState {
    /// Etapa activa de la cinemática.
    pub stage: IntroCutsceneStage,
    /// Fotograma local dentro de la etapa actual.
    pub timer: u16,
    /// Contador global de cuadros desde el arranque de la apertura.
    pub global_timer: u32,
    /// Tramo activo en las tablas de B-spline de la cámara.
    pub spline_seg: usize,
    /// Progreso `[0.0, 1.0)` dentro del tramo activo de la cámara.
    pub spline_prog: f32,
    /// Posición actual de la cámara en coordenadas de mundo.
    pub cam_pos: Vec3f,
    /// Punto de enfoque actual de la cámara (`clamp_pitch` aplicado).
    pub cam_focus: Vec3f,
    /// Campo de visión vertical en grados (`8° -> 30° -> 45°`).
    pub fov_deg: f32,
    /// Temporizador del fundido blanco inicial de `90` cuadros (`0x5A`, `level_update.c:1195`).
    pub white_fade_timer: u8,
    /// Opacidad actual `0..=255` de la Princesa Peach (`intro_peach.inc.c`).
    pub peach_opacity: u8,
    /// Si el pergamino de la carta `DIALOG_020` está visible en pantalla.
    pub letter_active: bool,
    /// Contador `gCutsceneMsgTimer` (`0..=271`) de la carta de Peach.
    pub letter_timer: u16,
    /// Nivel de fundido `gCutsceneMsgFade` (`0..=200`) del pergamino y firma rosa.
    pub letter_fade: u8,
    /// Estado de Lakitu (`0 = oculto`, `1 = spline`, `2 = espera`, `3 = espiral`).
    pub lakitu_action: u8,
    /// Temporizador local `oTimer` de Lakitu dentro de `lakitu_action`.
    pub lakitu_timer: u16,
    /// Tramo activo en la spline propia de Lakitu (`gIntroLakituStartToPipe*`).
    pub lakitu_seg: usize,
    /// Progreso `[0.0, 1.0)` en la spline propia de Lakitu.
    pub lakitu_prog: f32,
    /// Posición 3D actual de Lakitu en el mundo.
    pub lakitu_pos: Vec3f,
    /// Ángulos `(pitch, yaw, roll)` de Lakitu.
    pub lakitu_rot: Vec3s,
    /// Estado de parpadeo `oAnimState` (`0` o `1`) de Lakitu.
    pub lakitu_blink: u8,
    /// Variables `oIntroLakituUnk100..10C` y ángulos de la espiral final (`intro_lakitu.inc.c:145-171`).
    lakitu_orbit_radius: f32,
    lakitu_orbit_phase: f32,
    lakitu_orbit_phase_vel: f32,
    lakitu_orbit_x_off: f32,
    lakitu_move_yaw: i16,
    /// Sub-estado de `act_intro_cutscene` para la tubería y el salto de Mario.
    pub pipe_phase: IntroPipePhase,
    /// Temporizador `m->actionTimer` dentro de `pipe_phase`.
    pub pipe_timer: u16,
    /// Si la tubería verde está presente en escena.
    pub pipe_visible: bool,
    /// Altura actual `oPosY` (`50.0..=260.0`) de la tubería deslizándose verticalmente.
    pub pipe_y: f32,
    /// Si el HUD principal ya se encendió (`gHudDisplay.flags = HUD_DISPLAY_DEFAULT`).
    pub hud_visible: bool,
    /// Variable suavizada `sCutsceneVars[1].point[1]` para seguimiento vertical del salto (`camera.c:9633`).
    cam_mario_focus_y: f32,
    /// Posición real de Mario durante la salida de la tubería.
    pub mario_pos: Vec3f,
    /// Velocidad vertical de Mario durante el salto de salida.
    pub mario_vel_y: f32,
    /// Rumbo `s16` fijo (`-0x8000`, mirando al puente/cámara sin girar como peonza).
    pub mario_yaw: i16,
    /// Si Mario ya es visible (`GRAPH_RENDER_ACTIVE`).
    pub mario_visible: bool,
    /// ID de animación `MarioAnimID` activo (`SINGLE_JUMP`, `LAND_FROM_SINGLE_JUMP`, `FIRST_PERSON`).
    pub mario_anim_id: u16,
    /// Fotograma actual de la animación de Mario.
    pub mario_anim_frame: i16,
    /// Cuadro de diálogo paginado exclusivo para `DIALOG_033` (bienvenida de Lakitu Bros.).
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
            global_timer: 0,
            spline_seg: 0,
            spline_prog: 0.0,
            cam_pos: p0,
            cam_focus: f0,
            fov_deg: 45.0,
            white_fade_timer: 0,
            peach_opacity: 255,
            letter_active: false,
            letter_timer: 0,
            letter_fade: 0,
            lakitu_action: 0,
            lakitu_timer: 0,
            lakitu_seg: 0,
            lakitu_prog: 0.0,
            lakitu_pos: INTRO_PIPE_WORLD_POS,
            lakitu_rot: Vec3s::ZERO,
            lakitu_blink: 0,
            lakitu_orbit_radius: 1_400.0,
            lakitu_orbit_phase: -4_096.0,
            lakitu_orbit_phase_vel: 2_048.0,
            lakitu_orbit_x_off: -200.0,
            lakitu_move_yaw: -0x8000,
            pipe_phase: IntroPipePhase::WaitSpawn,
            pipe_timer: 0,
            pipe_visible: false,
            pipe_y: 60.0,
            hud_visible: false,
            cam_mario_focus_y: 400.0,
            mario_pos: Vec3f::new(-1_328.0, 260.0, 4_354.0),
            mario_vel_y: 0.0,
            mario_yaw: -0x8000,
            mario_visible: false,
            mario_anim_id: mario_anims::FIRST_PERSON,
            mario_anim_frame: 0,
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
        self.fov_deg = 8.0;
        self.white_fade_timer = 90;
        self.peach_opacity = 255;
        let mut seg = 0_usize;
        let mut prog = 0.0_f32;
        let (raw_p, raw_f, _) = advance_spline_pair(
            &INTRO_START_TO_PIPE_POS,
            &INTRO_START_TO_PIPE_FOCUS,
            &mut seg,
            &mut prog,
        );
        self.cam_pos = transform_start_to_pipe(raw_p);
        self.cam_focus = transform_start_to_pipe(raw_f);
        clamp_pitch(self.cam_pos, &mut self.cam_focus, 0x3B00, -0x3B00);
    }

    /// Avanza un fotograma de la cinemática (`sCutsceneIntroPeach` + `act_intro_cutscene`).
    ///
    /// Devuelve `(finished, Option<MusicTrack>, Option<SoundEffect>)`.
    pub fn step(
        &mut self,
        archive: Option<&AssetArchive<'_>>,
        input: &ControllerState,
    ) -> (bool, Option<MusicTrack>, Option<SoundEffect>) {
        if !self.is_active() {
            return (false, None, None);
        }

        // Atajo explícito con `START` tras los primeros 15 cuadros para pruebas en placa/host:
        // deja a Mario ya posado en `(-1328, 260, 4354)` mirando al frente sin `SPAWN_SPIN`.
        if self.global_timer > 15 && input.just_pressed(buttons::START) {
            self.stage = IntroCutsceneStage::Inactive;
            self.dialog.close();
            self.letter_active = false;
            self.pipe_visible = false;
            self.mario_visible = true;
            self.mario_pos = Vec3f::new(INTRO_PIPE_WORLD_POS.x, INTRO_PIPE_WORLD_POS.y, 4_354.0);
            self.mario_yaw = -0x8000;
            self.cam_pos = Vec3f::new(-1_328.0, 485.0, 5_017.0);
            self.cam_focus = Vec3f::new(-1_328.0, 385.0, 4_354.0);
            return (true, Some(MusicTrack::None), None);
        }

        self.global_timer = self.global_timer.saturating_add(1);
        if self.white_fade_timer > 0 {
            self.white_fade_timer -= 1;
        }

        let mut music = None;
        let mut sfx = None;

        match self.stage {
            IntroCutsceneStage::Inactive => {}
            IntroCutsceneStage::PeachLetter => {
                // `CAM_FOV_ZOOM_30` (`camera.c:9567`): zoom suave de `8°` a `30°`.
                self.fov_deg += (30.0 - self.fov_deg) * 0.045;
                if (30.0 - self.fov_deg).abs() < 0.05 {
                    self.fov_deg = 30.0;
                }

                // `cutscene_intro_peach_letter` (`camera.c:9655-9674`): música y carta en `65`, voz en `83`.
                if self.timer == 65 {
                    music = Some(MusicTrack::PeachMessage);
                    self.letter_active = true;
                    self.letter_timer = 0;
                    self.letter_fade = 0;
                }
                if self.timer == 83 {
                    sfx = Some(SoundEffect::PeachDearMario);
                }

                // `print_peach_letter_message` (`ingame_menu.c:2365-2387`): no lee botones A/B;
                // aparece en 20 cuadros, se mantiene hasta `250` y desaparece en 20 cuadros (`f336`).
                if self.letter_active {
                    if self.letter_timer == 0 {
                        self.letter_fade = 0;
                    }
                    if self.letter_timer < 20 {
                        self.letter_fade = self.letter_fade.saturating_add(10);
                    }
                    if self.letter_timer > PEACH_MESSAGE_TIMER_US {
                        self.letter_fade = self.letter_fade.saturating_sub(10);
                    }
                    if self.letter_timer > PEACH_MESSAGE_TIMER_US + 20 {
                        self.letter_active = false;
                        self.letter_fade = 0;
                        self.letter_timer = 0;
                    } else {
                        self.letter_timer = self.letter_timer.saturating_add(1);
                    }
                }

                self.timer = self.timer.saturating_add(1);
                if self.timer > 120 && !self.letter_active {
                    self.stage = IntroCutsceneStage::PeachResetFov;
                    self.timer = 0;
                }
            }
            IntroCutsceneStage::PeachResetFov => {
                // `sCutsceneIntroPeach[1] = { cutscene_intro_peach_reset_fov, 35 }`:
                // 35 cuadros de paso suave `30° -> 45°` mientras Peach se desvanece a `-8/cuadro`.
                self.fov_deg += (45.0 - self.fov_deg) * 0.14;
                self.peach_opacity = self.peach_opacity.saturating_sub(8);
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 35 {
                    self.fov_deg = 45.0;
                    self.peach_opacity = 0;
                    self.stage = IntroCutsceneStage::LakituFlyby;
                    self.timer = 0;
                    self.spline_seg = 0;
                    self.spline_prog = 0.0;
                    self.lakitu_action = 1;
                    self.lakitu_timer = 0;
                    self.lakitu_seg = 0;
                    self.lakitu_prog = 0.0;
                    self.lakitu_blink = 0;
                    music = Some(MusicTrack::IntroCutscene);
                }
            }
            IntroCutsceneStage::LakituFlyby => {
                let (raw_p, raw_f, _done) = advance_spline_pair(
                    &INTRO_START_TO_PIPE_POS,
                    &INTRO_START_TO_PIPE_FOCUS,
                    &mut self.spline_seg,
                    &mut self.spline_prog,
                );
                self.cam_pos = transform_start_to_pipe(raw_p);
                self.cam_focus = transform_start_to_pipe(raw_f);
                clamp_pitch(self.cam_pos, &mut self.cam_focus, 0x3B00, -0x3B00);

                if let Some(lsfx) = self.step_intro_lakitu() {
                    sfx = Some(lsfx);
                }

                // `cutscene_event(cutscene_intro_peach_clear_cutscene_status, c, 717, 717)`
                // desbloquea `act_intro_cutscene` (`TIMER_SPAWN_PIPE = 37` -> nace en `754`).
                if self.timer >= 717 {
                    if let Some(psfx) = self.step_pipe_and_mario() {
                        sfx = Some(psfx);
                    }
                }
                if self.timer == 818 {
                    sfx = Some(SoundEffect::PauseOpen);
                }

                self.timer = self.timer.saturating_add(1);
                if self.timer >= 820 {
                    self.stage = IntroCutsceneStage::MarioPipeAppear;
                    self.timer = 0;
                    self.spline_seg = 0;
                    self.spline_prog = 0.1;
                    self.cam_mario_focus_y = 400.0;
                    self.lakitu_action = 0; // Lakitu ya se borró en `TIMER2 = 98` (`f819`).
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

                if let Some(psfx) = self.step_pipe_and_mario() {
                    sfx = Some(psfx);
                }

                // `camera.c:9633-9639`: elevar suavemente `c->focus[1]` siguiendo el salto de Mario.
                let target_fy = 80.0
                    + INTRO_PIPE_WORLD_POS.y
                    + (self.mario_pos.y - INTRO_PIPE_WORLD_POS.y) * 1.1;
                self.cam_mario_focus_y += (target_fy - self.cam_mario_focus_y) * 0.4;
                if f.y < self.cam_mario_focus_y {
                    f.y = self.cam_mario_focus_y;
                }
                self.cam_focus = f;

                // `cutscene_event(intro_pipe_exit_text, c, 250, 250)` (`camera.c:9631`).
                if self.timer == 250 {
                    self.dialog.open_from_archive(33, archive);
                }

                if self.dialog.is_open()
                    && input.just_pressed(buttons::A | buttons::B)
                    && self.dialog.advance_page()
                {
                    sfx = Some(SoundEffect::Coin);
                }

                self.timer = self.timer.saturating_add(1);
                // `cutscene_intro_peach_dialog` (`camera.c:9545-9553`): espera indefinidamente al
                // jugador (`get_dialog_id() == DIALOG_NONE` tras haberse abierto en `f250`).
                if self.timer > 250 && !self.dialog.is_open() {
                    self.stage = IntroCutsceneStage::Inactive;
                    return (true, Some(MusicTrack::None), sfx);
                }
            }
        }

        (false, music, sfx)
    }

    /// Ejecuta `bhv_intro_lakitu_loop` (`src/game/behaviors/intro_lakitu.inc.c:74-190`).
    fn step_intro_lakitu(&mut self) -> Option<SoundEffect> {
        let mut sfx = None;
        match self.lakitu_action {
            1 => {
                // `intro_lakitu_set_pos_and_focus`: en el C original `newOffset` avanza sobre
                // `gIntroLakituStartToPipeFocus` (con `speed != 0`) y `newFocus` evalúa
                // `gIntroLakituStartToPipeOffsetFromCamera` en el mismo tramo y progreso.
                let seg = self.lakitu_seg;
                let u = self.lakitu_prog;
                let local_look = if seg + 3 < INTRO_LAKITU_START_TO_PIPE_OFFSET.len() {
                    evaluate_cubic_spline(
                        u,
                        pt_to_vec(INTRO_LAKITU_START_TO_PIPE_OFFSET[seg]),
                        pt_to_vec(INTRO_LAKITU_START_TO_PIPE_OFFSET[seg + 1]),
                        pt_to_vec(INTRO_LAKITU_START_TO_PIPE_OFFSET[seg + 2]),
                        pt_to_vec(INTRO_LAKITU_START_TO_PIPE_OFFSET[seg + 3]),
                    )
                } else {
                    Vec3f::new(51.0, -11.0, 84.0)
                };
                let mut dummy_seg = self.lakitu_seg;
                let (cam_rel_offset, _, spline_done) = advance_spline_pair(
                    &INTRO_LAKITU_START_TO_PIPE_FOCUS,
                    &INTRO_LAKITU_START_TO_PIPE_FOCUS,
                    &mut dummy_seg,
                    &mut self.lakitu_prog,
                );
                self.lakitu_seg = dummy_seg;

                let (_, cam_pitch, cam_yaw) =
                    vec3f_get_dist_and_angle(self.cam_pos, self.cam_focus);
                let (off_dist, off_pitch, off_yaw) =
                    vec3f_get_dist_and_angle(Vec3f::ZERO, cam_rel_offset);
                self.lakitu_pos = vec3f_set_dist_and_angle(
                    self.cam_pos,
                    off_dist,
                    cam_pitch.wrapping_add(off_pitch),
                    cam_yaw.wrapping_add(off_yaw),
                );
                if self.timer > 350 && self.timer < 458 {
                    self.lakitu_pos =
                        Vec3f::new(self.cam_pos.x, self.cam_pos.y + 500.0, self.cam_pos.z);
                }
                let (_, look_pitch, look_yaw) = vec3f_get_dist_and_angle(Vec3f::ZERO, local_look);
                self.lakitu_rot = Vec3s::new(look_pitch, look_yaw, 0);

                match self.lakitu_timer {
                    73 | 82 => self.lakitu_blink = 1,
                    74 | 84 => self.lakitu_blink = 0,
                    534 => sfx = Some(SoundEffect::FlyingFast),
                    581 => sfx = Some(SoundEffect::MenuMove),
                    _ => {}
                }

                self.lakitu_timer = self.lakitu_timer.saturating_add(1);
                if spline_done {
                    self.lakitu_action = 2;
                    self.lakitu_timer = 0;
                }
            }
            2 => {
                self.lakitu_timer = self.lakitu_timer.saturating_add(1);
                if self.timer > 720 {
                    self.lakitu_action = 3;
                    self.lakitu_timer = 0;
                    self.lakitu_orbit_radius = 1_400.0;
                    self.lakitu_orbit_phase = -4_096.0;
                    self.lakitu_orbit_phase_vel = 2_048.0;
                    self.lakitu_orbit_x_off = -200.0;
                    self.lakitu_move_yaw = -0x8000;
                    self.lakitu_rot.y = self.lakitu_move_yaw.wrapping_add(0x4000);
                }
            }
            3 => {
                let center = Vec3f::new(-1_128.0, 560.0, 4_664.0);
                self.lakitu_move_yaw = self.lakitu_move_yaw.wrapping_add(0x200);
                self.lakitu_orbit_radius += (100.0 - self.lakitu_orbit_radius) * 0.03;
                let pitch = atan2s(200.0, self.lakitu_pos.y - 400.0);
                let target_yaw = self.lakitu_move_yaw.wrapping_add(-0x8000);
                let dyaw = target_yaw.wrapping_sub(self.lakitu_rot.y);
                self.lakitu_rot.y = self.lakitu_rot.y.wrapping_add(dyaw / 4);
                self.lakitu_rot.x = pitch;

                let mut p = vec3f_set_dist_and_angle(
                    center,
                    self.lakitu_orbit_radius,
                    0,
                    self.lakitu_move_yaw,
                );
                p.y += 150.0 * coss(self.lakitu_orbit_phase as i32 as i16);
                self.lakitu_orbit_phase += self.lakitu_orbit_phase_vel;
                self.lakitu_orbit_phase_vel += (512.0 - self.lakitu_orbit_phase_vel) * 0.05;
                p.x += self.lakitu_orbit_x_off;
                self.lakitu_orbit_x_off += (0.0 - self.lakitu_orbit_x_off) * 0.05;
                self.lakitu_pos = p;

                if self.lakitu_timer == 14 {
                    sfx = Some(SoundEffect::FlyingFast);
                }
                self.lakitu_timer = self.lakitu_timer.saturating_add(1);
                if self.lakitu_timer >= 98 {
                    self.lakitu_action = 0; // `obj_mark_for_deletion(o)` y su nube antes de `MarioPipeAppear`.
                }
            }
            _ => {}
        }
        sfx
    }

    /// Ejecuta los estados `1..=6` de `act_intro_cutscene` (`mario_actions_cutscene.c:1675-1770`).
    fn step_pipe_and_mario(&mut self) -> Option<SoundEffect> {
        let mut sfx = None;
        match self.pipe_phase {
            IntroPipePhase::WaitSpawn => {
                if self.pipe_timer == 37 {
                    self.pipe_visible = true;
                    self.pipe_y = 60.0;
                    self.pipe_phase = IntroPipePhase::RaisePipe;
                    self.pipe_timer = 0;
                } else {
                    self.pipe_timer = self.pipe_timer.saturating_add(1);
                }
            }
            IntroPipePhase::RaisePipe => {
                self.pipe_y = (self.pipe_y + 10.0).min(260.0);
                if self.pipe_timer == 0 {
                    sfx = Some(SoundEffect::PipeExit);
                }
                if self.pipe_timer == 38 {
                    self.mario_vel_y = 60.0;
                    self.mario_pos = INTRO_PIPE_WORLD_POS;
                    self.mario_yaw = -0x8000;
                    self.pipe_phase = IntroPipePhase::JumpOutOfPipe;
                    self.pipe_timer = 0;
                } else {
                    self.pipe_timer = self.pipe_timer.saturating_add(1);
                }
            }
            IntroPipePhase::JumpOutOfPipe => {
                if self.pipe_timer == 25 {
                    self.hud_visible = true;
                }
                let t = self.pipe_timer;
                self.pipe_timer = self.pipe_timer.saturating_add(1);
                if t >= 118 {
                    if !self.mario_visible {
                        self.mario_visible = true;
                        self.mario_anim_id = mario_anims::SINGLE_JUMP;
                        self.mario_anim_frame = 0;
                        sfx = Some(SoundEffect::MarioYahoo);
                    } else {
                        self.mario_anim_frame = self.mario_anim_frame.saturating_add(1);
                    }
                    // Salto recto hacia `-Z` (`yaw = 180° = -0x8000`, `forward_vel = 10`, `gravity = -4`):
                    // cero giro sobre sí mismo (`INT-10`), aterrizando exactamente en `z = 4354`.
                    self.mario_pos.z -= 10.0;
                    self.mario_pos.y += self.mario_vel_y;
                    self.mario_vel_y = (self.mario_vel_y - 4.0).max(-75.0);
                    if self.mario_pos.y <= INTRO_PIPE_WORLD_POS.y {
                        self.mario_pos.y = INTRO_PIPE_WORLD_POS.y;
                        self.mario_vel_y = 0.0;
                        self.mario_anim_id = mario_anims::LAND_FROM_SINGLE_JUMP;
                        self.mario_anim_frame = 0;
                        self.pipe_phase = IntroPipePhase::LandOutsidePipe;
                        self.pipe_timer = 0;
                        sfx = Some(SoundEffect::MarioHaha);
                    }
                }
            }
            IntroPipePhase::LandOutsidePipe => {
                self.mario_anim_frame = self.mario_anim_frame.saturating_add(1);
                self.pipe_timer = self.pipe_timer.saturating_add(1);
                if self.pipe_timer >= 20 {
                    self.mario_anim_id = mario_anims::FIRST_PERSON;
                    self.mario_anim_frame = 0;
                    self.pipe_phase = IntroPipePhase::LowerPipe;
                    self.pipe_timer = 0;
                }
            }
            IntroPipePhase::LowerPipe => {
                if self.pipe_timer == 0 {
                    sfx = Some(SoundEffect::PipeEnter);
                }
                self.pipe_timer = self.pipe_timer.saturating_add(1);
                self.pipe_y -= 5.0;
                if self.pipe_y <= 50.0 {
                    self.pipe_visible = false;
                    self.pipe_phase = IntroPipePhase::WaitDialogEnd;
                    self.pipe_timer = 0;
                }
            }
            IntroPipePhase::WaitDialogEnd => {
                self.mario_anim_id = mario_anims::FIRST_PERSON;
                self.mario_anim_frame = self.mario_anim_frame.wrapping_add(1);
            }
        }
        sfx
    }

    /// Sincroniza `sim.mario` con la pose real alcanzada durante la cinemática para que al
    /// terminar continúe en el sitio exacto (`(-1328, 260, 4354)`, `ACT_IDLE`) sin teletransporte.
    pub fn sync_sim_mario(&self, mario: &mut MarioState) {
        mario.pos = self.mario_pos;
        mario.vel = Vec3f::new(0.0, self.mario_vel_y, 0.0);
        mario.forward_vel = 0.0;
        mario.face_angle.0 = rm64_math::Angle(self.mario_yaw);
        mario.face_angle.1 = rm64_math::Angle::ZERO;
        mario.face_angle.2 = rm64_math::Angle::ZERO;
        mario.floor_height = INTRO_PIPE_WORLD_POS.y;
        mario.peak_height = self.mario_pos.y;
        mario.visible = self.mario_visible;
        mario.anim.id = Some(self.mario_anim_id);
        mario.anim.frame = self.mario_anim_frame;
        mario.visual_anim.id = Some(self.mario_anim_id);
        mario.visual_anim.frame = self.mario_anim_frame;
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

    /// Añade los actores de la cinemática (`Peach` esquelética, `Lakitu` esquelético + nube
    /// `bhvCloud`, `Warp Pipe` deslizante, `Mario` esquelético con una sola cabeza y el pergamino
    /// de la carta / `DIALOG_033`) sobre `list`.
    pub fn append_cutscene_actors(
        &self,
        archive: Option<&AssetArchive<'_>>,
        anim_ov: AnimOverrides<'_>,
        sim_mario: &MarioState,
        list: &mut DrawList,
    ) {
        if !self.is_active() {
            return;
        }
        if self.white_fade_timer > 0 {
            let alpha = ((u16::from(self.white_fade_timer) * 255) / 90).min(255) as u8;
            list.transition = ScreenTransition::FadeColor {
                rgb565: 0xFFFF,
                alpha,
            };
        }

        if let Some(archive) = archive {
            match self.stage {
                IntroCutsceneStage::Inactive => {}
                IntroCutsceneStage::PeachLetter | IntroCutsceneStage::PeachResetFov => {
                    if self.peach_opacity > 0 {
                        // `intro_peach_set_pos_and_opacity` (`intro_peach.inc.c:12-35`):
                        // `dist = 186`, `pitchFromFocus = -9984`, `yawFromFocus = -768`,
                        // `rot = (0x400, 0x7500, -0x3700)`, `animFrame = 100`.
                        let (_, focus_pitch, focus_yaw) =
                            vec3f_get_dist_and_angle(self.cam_pos, self.cam_focus);
                        let peach_pos = vec3f_set_dist_and_angle(
                            self.cam_pos,
                            186.0,
                            focus_pitch.wrapping_sub(9_984),
                            focus_yaw.wrapping_sub(768),
                        );
                        let peach_rot = Vec3s::new(0x0400, 0x7500, -0x3700);
                        let blink_slot = (self.global_timer % 90) as usize;
                        let eye_case = PEACH_BLINK_TABLE.get(blink_slot).copied().unwrap_or(0);
                        if skeleton::try_push_cutscene_actor_ov(
                            archive,
                            anim_ov,
                            LevelId::CastleGrounds as u8,
                            MODEL_PEACH_ID,
                            0,
                            100,
                            peach_pos,
                            peach_rot,
                            1.0,
                            0,
                            eye_case,
                            self.peach_opacity,
                            list,
                        )
                        .is_none()
                        {
                            push_cutscene_model(
                                archive,
                                list,
                                LevelId::CastleGrounds as u8,
                                MODEL_PEACH_ID,
                                peach_pos,
                                peach_rot,
                                1.0,
                                self.peach_opacity,
                                false,
                            );
                        }
                    }
                }
                IntroCutsceneStage::LakituFlyby | IntroCutsceneStage::MarioPipeAppear => {
                    if self.lakitu_action != 0 {
                        let anim_f = (self.global_timer % 60) as i16;
                        if skeleton::try_push_cutscene_actor_ov(
                            archive,
                            anim_ov,
                            LevelId::CastleGrounds as u8,
                            MODEL_LAKITU_ID,
                            0,
                            anim_f,
                            self.lakitu_pos,
                            self.lakitu_rot,
                            1.0,
                            self.lakitu_blink,
                            0,
                            255,
                            list,
                        )
                        .is_none()
                        {
                            push_cutscene_model(
                                archive,
                                list,
                                LevelId::CastleGrounds as u8,
                                MODEL_LAKITU_ID,
                                self.lakitu_pos,
                                self.lakitu_rot,
                                1.0,
                                255,
                                false,
                            );
                        }

                        // Nube de Lakitu (`bhvCloud` escala `2.0` + 5 `bhvCloudPart` billboard, `cloud.inc.c`).
                        self.emit_lakitu_cloud(archive, list);
                    }

                    if self.pipe_visible {
                        push_cutscene_model(
                            archive,
                            list,
                            LevelId::CastleGrounds as u8,
                            MODEL_WARP_PIPE_ID,
                            Vec3f::new(INTRO_PIPE_WORLD_POS.x, self.pipe_y, INTRO_PIPE_WORLD_POS.z),
                            Vec3s::new(0, -0x8000, 0),
                            1.0,
                            255,
                            false,
                        );
                    }

                    if self.mario_visible {
                        let mut m = sim_mario.clone();
                        self.sync_sim_mario(&mut m);
                        if skeleton::try_push_mario_realtime_ov(
                            archive,
                            anim_ov,
                            &m,
                            MarioVisualParams::default(),
                            self.global_timer,
                            0,
                            list,
                        )
                        .is_none()
                        {
                            push_cutscene_model(
                                archive,
                                list,
                                MODEL_LEVEL_GLOBAL,
                                MODEL_MARIO_ID,
                                self.mario_pos,
                                Vec3s::new(0, self.mario_yaw, 0),
                                1.0,
                                255,
                                false,
                            );
                        }
                    }
                }
            }
        }

        if self.letter_active && self.letter_fade > 0 {
            let fade_u8 = ((u16::from(self.letter_fade) * 255) / 200).min(255) as u8;
            Self::emit_peach_letter_2d(archive, fade_u8, &mut list.hud_2d);
        }

        if self.dialog.is_open() {
            self.dialog.emit_2d_elements(archive, &mut list.hud_2d);
        }
    }

    /// Emite `bhvCloud` (`scale = 2.0`) y las 5 bolas `bhvCloudPart` (`MODEL_MIST`, `cloud.inc.c:115-205`).
    fn emit_lakitu_cloud(&self, archive: &AssetArchive<'_>, list: &mut DrawList) {
        let base_phase = ((self.global_timer as i32) * 0x800) as i16;
        let base_off = 4.0 * coss(base_phase);
        let center = Vec3f::new(
            self.lakitu_pos.x,
            self.lakitu_pos.y - 10.0,
            self.lakitu_pos.z,
        );
        push_cutscene_model(
            archive,
            list,
            MODEL_LEVEL_GLOBAL,
            MODEL_MIST_ID,
            Vec3f::new(center.x + base_off, center.y + base_off + 24.0, center.z),
            Vec3s::ZERO,
            2.0,
            220,
            true,
        );
        let part_scale = 4.0 / 3.0;
        let cloud_radius = 25.0 * part_scale;
        for (i, &h) in CLOUD_PART_HEIGHTS.iter().enumerate() {
            let ang = self
                .lakitu_rot
                .y
                .wrapping_add(((0x10000 / 5) * (i as i32)) as i16);
            let phase = base_phase.wrapping_add(((i as i32) * 0x4000) as i16);
            let off = 2.0 * coss(phase) * part_scale;
            let p = Vec3f::new(
                center.x + cloud_radius * sins(ang) + off,
                center.y + off + part_scale * h,
                center.z + cloud_radius * coss(ang) + off,
            );
            push_cutscene_model(
                archive,
                list,
                MODEL_LEVEL_GLOBAL,
                MODEL_MIST_ID,
                p,
                Vec3s::ZERO,
                part_scale,
                215,
                true,
            );
        }
    }

    /// Emite el pergamino, el texto completo de `DIALOG_020` en tinta oscura y la firma rosa (`INT-27`).
    fn emit_peach_letter_2d(archive: Option<&AssetArchive<'_>>, fade: u8, hud: &mut Hud2DList) {
        hud.push(DrawElement2D::PeachLetter { fade });
        let ink_scale = 0x80 | ((fade >> 2).max(1) & 0x3F);
        let fallback = b"Dear Mario:\nPlease come to the\ncastle. I've baked\na cake for you.\nYours truly--\nPrincess Toadstool";
        let bytes = archive
            .and_then(|a| a.dialog_text(20))
            .map_or(&fallback[..], |(b, _)| b);
        for (row, line) in bytes.split(|&b| b == b'\n').take(7).enumerate() {
            let y = 32 + (row as i16) * 11;
            let mut x = 16_i16;
            for &ch in line.iter().take(22) {
                if ch != b' ' && x <= 110 {
                    hud.push(DrawElement2D::Text {
                        x,
                        y,
                        char_code: ch,
                        scale: ink_scale,
                    });
                }
                x += 5;
            }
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
    opacity: u8,
    force_billboard: bool,
) {
    if opacity == 0 {
        return;
    }
    let parts = archive
        .model(level, model_id)
        .or_else(|| archive.model(MODEL_LEVEL_GLOBAL, model_id));
    let Some(parts) = parts else {
        return;
    };
    let rot_m = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, rot);
    let pos_m = Mat4::from_translation(pos.x, pos.y, pos.z);
    let material = if opacity < 255 {
        MaterialRef::with_opacity(opacity)
    } else {
        MaterialRef(0)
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
        let mut flags = 0_u8;
        if force_billboard || (part.part_flags & rm64_assets::ModelPart::PART_BILLBOARD) != 0 {
            flags |= draw_flags::BILLBOARD;
        }
        list.push(DrawCmd {
            transform: world.0,
            mesh: MeshRef(part.mesh),
            material,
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
    fn cinematica_apertura_respeta_tiempos_c_no_cierra_carta_con_a_ni_cierra_dialogo_033_solo() {
        let mut cs = IntroCutsceneState::const_new();
        cs.start();
        assert_eq!(cs.stage, IntroCutsceneStage::PeachLetter);
        assert!((cs.fov_deg - 8.0).abs() < 0.01);

        let mut mem = ControllerState::memoria();
        let mut frame_music = None;
        let mut frame_voice = None;
        let mut frame_letter_closed = None;

        // En `PeachLetter`, pulsar `A` repetidamente NO debe cerrar el pergamino antes de `f336` (`INT-09`, `INT-27`).
        for f in 0..400_u16 {
            let btn = if f % 4 == 0 { buttons::A } else { 0 };
            let (_, mus, sfx) = cs.step(None, &mem.siguiente(0, 0, btn));
            if mus == Some(MusicTrack::PeachMessage) {
                frame_music = Some(f);
            }
            if sfx == Some(SoundEffect::PeachDearMario) {
                frame_voice = Some(f);
            }
            if cs.stage == IntroCutsceneStage::PeachResetFov && frame_letter_closed.is_none() {
                frame_letter_closed = Some(f);
                break;
            }
        }
        assert_eq!(frame_music, Some(65), "música y carta en cuadro 65");
        assert_eq!(frame_voice, Some(83), "voz de Peach en cuadro 83");
        assert_eq!(
            frame_letter_closed,
            Some(336),
            "el pergamino se cierra solo en f336 y no se salta con A"
        );

        // `PeachResetFov` dura 35 cuadros y pasa suavemente a `FOV = 45°` y `LakituFlyby` (`820` cuadros).
        for _ in 0..35 {
            let _ = cs.step(None, &mem.siguiente(0, 0, 0));
        }
        assert_eq!(cs.stage, IntroCutsceneStage::LakituFlyby);
        assert!((cs.fov_deg - 45.0).abs() < 0.1);

        let mut saw_flying_fast = false;
        for _ in 0..820 {
            let (_, _, sfx) = cs.step(None, &mem.siguiente(0, 0, 0));
            if sfx == Some(SoundEffect::FlyingFast) {
                saw_flying_fast = true;
            }
        }
        assert!(
            saw_flying_fast,
            "Lakitu emite SOUND_ACTION_FLYING_FAST en 534"
        );
        assert_eq!(cs.stage, IntroCutsceneStage::MarioPipeAppear);
        assert_eq!(
            cs.lakitu_action, 0,
            "Lakitu ya desapareció al final de su espiral antes de MarioPipeAppear"
        );

        // En `MarioPipeAppear`, Mario salta sin girar (`mario_yaw == -0x8000`), dice Yahoo y Haha,
        // la tubería baja hasta desaparecer, `DIALOG_033` abre en `f250` y NO se cierra solo a los 300 cuadros.
        let mut saw_yahoo = false;
        let mut saw_haha = false;
        for _ in 0..360 {
            let (done, _, sfx) = cs.step(None, &mem.siguiente(0, 0, 0));
            assert!(!done, "DIALOG_033 no debe cerrarse por timeout sin jugador");
            assert_eq!(cs.mario_yaw, -0x8000, "Mario no debe girar como peonza");
            if sfx == Some(SoundEffect::MarioYahoo) {
                saw_yahoo = true;
            }
            if sfx == Some(SoundEffect::MarioHaha) {
                saw_haha = true;
            }
        }
        assert!(
            saw_yahoo && saw_haha,
            "deben sonar Yahoo al saltar y Haha al aterrizar"
        );
        assert!(
            !cs.pipe_visible,
            "la tubería debe haberse hundido bajo el suelo"
        );
        assert!(cs.dialog.is_open(), "DIALOG_033 sigue esperando al jugador");
        assert!((cs.mario_pos.z - 4_354.0).abs() < 1.0);

        // Ahora el jugador pulsa `A` para cerrar `DIALOG_033` y recibir el control sin salto de posición.
        let mut finished = false;
        for k in 0..16 {
            let btn = if k % 2 == 0 { buttons::A } else { 0 };
            let (done, _, _) = cs.step(None, &mem.siguiente(0, 0, btn));
            if done {
                finished = true;
                break;
            }
        }
        assert!(finished, "cerrar DIALOG_033 entrega el control");
    }
}
