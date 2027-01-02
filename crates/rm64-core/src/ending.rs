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
    AssetArchive, BackdropMode, DrawCmd, DrawList, Layer, MaterialRef, MeshRef, ScreenTransition,
    MODEL_LEVEL_GLOBAL,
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

/// Entrada de la gira oficial de créditos `sCreditsSequence` (`src/game/level_update.c:44-154`).
#[derive(Clone, Copy, Debug)]
pub struct CreditsStop {
    /// Nivel visitado por la cámara.
    pub level: LevelId,
    /// Área del nivel.
    pub area: u8,
    /// Ángulo de cámara codificado (`posAngle * 0x100`).
    pub yaw_byte: i8,
    /// Posición de Mario / foco principal `[x, y, z]`.
    pub pos: [i16; 3],
    /// Bloque oficial US `credits01..credits20` (`lines[0][0]` codifica el formato `'1'..='5'`).
    pub lines: &'static [&'static [u8]],
}

/// Las 20 paradas oficiales US de `sCreditsSequence` (`src/game/level_update.c:44-154`, `INT-05`).
pub const CREDITS_TOUR: [CreditsStop; 20] = [
    CreditsStop {
        level: LevelId::Bob,
        area: 1,
        yaw_byte: 117,
        pos: [713, 3918, -3889],
        lines: &[b"1GAME DIRECTOR", b"SHIGERU MIYAMOTO"],
    },
    CreditsStop {
        level: LevelId::Wf,
        area: 1,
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
        yaw_byte: 123,
        pos: [-6469, 1616, -6054],
        lines: &[b"2COURSE DIRECTORS", b"YOICHI YAMADA", b"YASUHISA YAMAMURA"],
    },
    CreditsStop {
        level: LevelId::Thi,
        area: 3,
        yaw_byte: -32,
        pos: [508, 1024, 1942],
        lines: &[b"2COURSE DESIGNERS", b"KENTA USUI", b"NAOKI MORI"],
    },
    CreditsStop {
        level: LevelId::Lll,
        area: 2,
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
        yaw_byte: 98,
        pos: [-5906, 1024, -2576],
        lines: &[b"1SOUND COMPOSER", b"KOJI KONDO"],
    },
    CreditsStop {
        level: LevelId::Ddd,
        area: 1,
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
        yaw_byte: -34,
        pos: [1925, 3328, 563],
        lines: &[b"23-D ANIMATORS", b"YOSHIAKI KOIZUMI", b"SATORU TAKIZAWA"],
    },
    CreditsStop {
        level: LevelId::Wdw,
        area: 1,
        yaw_byte: 105,
        pos: [-537, 1850, 1818],
        lines: &[b"1ADDITIONAL GRAPHICS", b"MASANAO ARIMOTO"],
    },
    CreditsStop {
        level: LevelId::Ttm,
        area: 1,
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
        yaw_byte: 54,
        pos: [-2609, 512, 856],
        lines: &[b"1TECHNICAL SUPPORT", b"SGI N64 PROJECT STAFF"],
    },
    CreditsStop {
        level: LevelId::Ttc,
        area: 1,
        yaw_byte: -72,
        pos: [-1304, -71, -967],
        lines: &[b"2PROGRESS MANAGEMENT", b"KIMIYOSHI FUKUI", b"KEIZO KATO"],
    },
    CreditsStop {
        level: LevelId::Rr,
        area: 1,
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
        yaw_byte: -64,
        pos: [3948, 1185, -104],
        lines: &[b"1PRODUCER", b"SHIGERU MIYAMOTO"],
    },
    CreditsStop {
        level: LevelId::Ccm,
        area: 1,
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
    /// Rescate de la Princesa Peach frente a la vidriera del Castillo (`CastleGrounds`).
    PeachRescue,
    /// Gira de créditos por las 20 paradas de [`CREDITS_TOUR`].
    CreditsTour {
        /// Índice `0..20` dentro de [`CREDITS_TOUR`].
        stop_idx: u8,
    },
    /// Pantalla final `levels/ending/cake.png` con `"THE END"`.
    EndingCake,
}

/// Evento emitido por [`EndingSequenceState::step`] para cambiar el área cargada o reproducir audio.
#[derive(Clone, Copy, Debug, Default)]
pub struct EndingStepEvent {
    /// Nueva área que la plataforma debe poblar `(LevelId, area)`.
    pub load_area: Option<(LevelId, u8)>,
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

    /// Inicia la secuencia final tras recoger la Estrella Gigante de Bowser 3.
    pub fn start(&mut self) -> EndingStepEvent {
        self.stage = EndingStage::PeachRescue;
        self.timer = 0;
        EndingStepEvent {
            load_area: Some((LevelId::CastleGrounds, 1)),
            music: Some(MusicTrack::EndingCutscene),
            sfx: Some(SoundEffect::MarioYahoo),
            return_to_title: false,
        }
    }

    /// Avanza un fotograma del rescate, gira de créditos o pantalla `cake.png`.
    pub fn step(&mut self, input: &ControllerState, has_touch_tap: bool) -> EndingStepEvent {
        let mut ev = EndingStepEvent::default();
        if !self.is_active() {
            return ev;
        }

        match self.stage {
            EndingStage::Inactive => {}
            EndingStage::PeachRescue => {
                // Disparar secuencialmente las 8 líneas habladas de Peach (`0A_mario_peach` `16..=23`).
                if self.timer >= 40 && (self.timer - 40).is_multiple_of(42) {
                    let line = ((self.timer - 40) / 42) as u8;
                    if line < 8 {
                        ev.sfx = Some(SoundEffect::PeachEndingLine(line));
                    }
                }
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 390 || (self.timer > 30 && input.just_pressed(buttons::START)) {
                    self.stage = EndingStage::CreditsTour { stop_idx: 0 };
                    self.timer = 0;
                    let first = CREDITS_TOUR[0];
                    ev.load_area = Some((first.level, first.area));
                    ev.music = Some(MusicTrack::CreditsTheme);
                }
            }
            EndingStage::CreditsTour { stop_idx } => {
                if self.timer > 15 && input.just_pressed(buttons::START) {
                    self.stage = EndingStage::EndingCake;
                    self.timer = 0;
                    return ev;
                }
                self.timer = self.timer.saturating_add(1);
                if self.timer >= 105 {
                    self.timer = 0;
                    let next = stop_idx + 1;
                    if usize::from(next) < CREDITS_TOUR.len() {
                        self.stage = EndingStage::CreditsTour { stop_idx: next };
                        let stop = CREDITS_TOUR[usize::from(next)];
                        ev.load_area = Some((stop.level, stop.area));
                    } else {
                        self.stage = EndingStage::EndingCake;
                    }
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
            EndingStage::PeachRescue => {
                // Frente a la entrada principal y la vidriera del Castillo (`CastleGrounds`: `x=0, y=1000, z=2200`).
                let peach_y = if self.timer < 90 {
                    1_580.0 - f32::from(self.timer) * 6.2
                } else {
                    1_022.0
                };
                let peach_pos = Vec3f::new(0.0, peach_y, 1_860.0);
                let mario_pos = Vec3f::new(0.0, 1_022.0, 2_080.0);
                let orbit = ((self.timer as i32) * 52) as i16;
                let cam_pos =
                    Vec3f::new(sins(orbit) * 620.0, 1_210.0, 2_480.0 + coss(orbit) * 180.0);
                let cam_focus = Vec3f::new(0.0, 1_120.0, 1_950.0);

                if let Some(archive) = archive {
                    if skeleton::try_push_cutscene_actor_ov(
                        archive,
                        anim_ov,
                        LevelId::CastleGrounds as u8,
                        0xDE,
                        4,
                        (self.timer % 60) as i16,
                        peach_pos,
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
                            0xDE, // MODEL_PEACH
                            peach_pos,
                            0,
                        );
                    }
                    push_ending_mario(
                        archive,
                        anim_ov,
                        mario_pos,
                        -0x8000,
                        u32::from(self.timer),
                        list,
                    );
                }
                if self.timer < 18 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0xFFFF,
                        alpha: 255_u8.saturating_sub((self.timer as u8) * 14),
                    };
                }
                escribir_texto_compacto(
                    &mut list.hud_2d,
                    20,
                    138,
                    if self.timer < 220 {
                        b"THE POWER OF THE STARS IS RESTORED"
                    } else {
                        b"LET'S BAKE A DELICIOUS CAKE FOR MARIO!"
                    },
                );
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
                let sweep = base_yaw.wrapping_add((self.timer as i16).wrapping_mul(65));
                let cam_pos = Vec3f::new(
                    focus.x + sins(sweep) * 860.0,
                    focus.y + 260.0,
                    focus.z + coss(sweep) * 860.0,
                );
                if let Some(archive) = archive {
                    let mario_yaw = atan2s(cam_pos.z - focus.z, cam_pos.x - focus.x);
                    push_ending_mario(
                        archive,
                        anim_ov,
                        Vec3f::new(focus.x, focus.y - 110.0, focus.z),
                        mario_yaw,
                        u32::from(self.timer),
                        list,
                    );
                }
                if self.timer < 12 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: 240_u8.saturating_sub((self.timer as u8) * 20),
                    };
                } else if self.timer > 93 {
                    list.transition = ScreenTransition::FadeColor {
                        rgb565: 0x0000,
                        alpha: ((self.timer - 93) as u8).saturating_mul(20),
                    };
                }
                emit_credits_lines_2d(&mut list.hud_2d, stop.lines);
                (Mat4::look_at(cam_pos, focus, 0), proj)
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

fn emit_credits_lines_2d(hud: &mut rm64_assets::Hud2DList, lines: &[&[u8]]) {
    let Some((&first, _)) = lines.split_first() else {
        return;
    };
    let fmt = first.first().copied().unwrap_or(b'1');
    let role_count = match fmt {
        b'4' | b'5' | b'6' => 2_usize,
        b'7' => 3_usize,
        _ => 1_usize,
    };
    let base_y = (152_i16 - (lines.len() as i16) * 10).max(96);
    for (idx, &raw) in lines.iter().enumerate() {
        let text = if idx == 0 && matches!(fmt, b'1'..=b'7') {
            &raw[1..]
        } else {
            raw
        };
        let x = if idx < role_count { 14 } else { 22 };
        let y = base_y + (idx as i16) * 10;
        escribir_texto_compacto(hud, x, y, text);
    }
}

fn push_ending_mario(
    archive: &AssetArchive<'_>,
    anim_ov: AnimOverrides<'_>,
    pos: Vec3f,
    yaw: i16,
    frame: u32,
    list: &mut DrawList,
) {
    let mut m = MarioState::new(pos);
    m.face_angle.0 = rm64_math::Angle(yaw);
    m.floor_height = pos.y;
    let anim_f = (frame % 40) as i16;
    m.anim.id = Some(mario_anims::FIRST_PERSON);
    m.anim.frame = anim_f;
    m.visual_anim.id = Some(mario_anims::FIRST_PERSON);
    m.visual_anim.frame = anim_f;
    if skeleton::try_push_mario_realtime_ov(
        archive,
        anim_ov,
        &m,
        MarioVisualParams::default(),
        frame,
        0,
        list,
    )
    .is_none()
    {
        push_ending_actor(archive, list, MODEL_LEVEL_GLOBAL, 0x01, pos, yaw);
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
    let parts = archive
        .model(level, model_id)
        .or_else(|| archive.model(MODEL_LEVEL_GLOBAL, model_id));
    let Some(parts) = parts else {
        return;
    };
    let rot_m = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(0, yaw, 0));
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
        assert_eq!(ev0.load_area, Some((LevelId::CastleGrounds, 1)));
        assert_eq!(end.stage, EndingStage::PeachRescue);

        let mut stops_loaded = 0_usize;
        let mut reached_cake = false;
        for _ in 0..3_000 {
            let ev = end.step(&ControllerState::NEUTRAL, false);
            if ev.load_area.is_some() {
                stops_loaded += 1;
            }
            if end.stage == EndingStage::EndingCake {
                reached_cake = true;
                break;
            }
        }
        assert_eq!(
            stops_loaded, 20,
            "debe visitar las 20 paradas oficiales de créditos"
        );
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
