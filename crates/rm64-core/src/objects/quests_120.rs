//! Lógica de misiones específicas de las 120 Estrellas de *Super Mario 64* (`QuestTracker`).
//!
//! Complementa [`super::ObjectPool::process_world_gameplay`] con el estado por visita de área
//! necesario para completar las misiones de cada curso sin asignaciones dinámicas:
//! - Carreras cronometradas (*Koopa the Quick* en `BoB` #2 y `THI` #3, *Big Penguin* en `CCM` #3)
//!   y cronómetro oficial `0'00"00` de *The Princess's Secret Slide* (`< 21,0 s` = Estrella #2).
//! - Entrega del bebé pingüino *Tuxie* a su madre (`CCM` #2) y bola de nieve rodante (`CCM` #5).
//! - Poste de madera de 3 saltos bomba + liberación de *Chain Chomp* (`BoB` #6).
//! - Muro rompible de *Whomp's Fortress* (`WF` #4) y vuelo agarrado al búho *Hoot* (`WF` #5).
//! - 4 cofres del tesoro en orden `1 -> 2 -> 3 -> 4` (`JRB`, `DDD`, `THI`) y 5 anillos de agua de
//!   la mantarraya (`DDD` #4).
//! - Caza de 5 fantasmas *Boo* + librería de 3 libros + *Mr. I* mareado dando 3 vueltas (`BBH`).
//! - Conducción sobre el lomo de *Dorrie* (`HMC`), cristales de nivel de agua en vivo (`WDW`),
//!   4 velocidades de entrada a *Tick Tock Clock* (`TTC`), robo/recuperación de gorra por *Klepto*
//!   / *Ukiki* / viento de *SL*, 4 pilares de la pirámide de `SSL`, 5 secretos diminutos + drenaje
//!   de lago en `THI`, drenaje del foso del Castillo (`SAVE_FLAG_MOAT_DRAINED`), caparazón *Koopa*,
//!   escalada de árboles/mástiles y **Yoshi + cañón del tejado con las 120 estrellas**.

#![allow(clippy::float_arithmetic)]

use rm64_math::{atan2s, coss, sins, Angle, Vec3f};

use crate::audio::{MusicTrack, SoundEffect};
use crate::level::LevelId;
use crate::mario::{actions, full_actions::catalog as act_cat, MarioState};
use crate::save::{
    SaveFile, SAVE_FLAG_CAP_ON_GROUND, SAVE_FLAG_CAP_ON_KLEPTO, SAVE_FLAG_CAP_ON_MR_BLIZZARD,
    SAVE_FLAG_CAP_ON_UKIKI, SAVE_FLAG_MOAT_DRAINED,
};
use crate::{buttons, ControllerState};

use super::{ejecutores, modelos, ObjectPool, ObjectState, MAX_OBJECTS};

/// Velocidad del mecanismo de *Tick Tock Clock* según la posición del minutero al entrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TtcClockSpeed {
    /// `12:00` — Engranajes y péndulos detenidos.
    Stopped = 0,
    /// `03:00` — Velocidad normal/lenta (por defecto).
    #[default]
    Slow = 1,
    /// `09:00` — Velocidad rápida (`2×`).
    Fast = 2,
    /// `06:00` — Ráfagas aleatorias con inversión de giro.
    Random = 3,
}

impl TtcClockSpeed {
    /// Multiplicador entero con signo para los engranajes de `TTC` en el fotograma `frame`.
    #[must_use]
    pub const fn factor(self, frame: u32) -> i16 {
        match self {
            Self::Stopped => 0,
            Self::Slow => 1,
            Self::Fast => 2,
            Self::Random => match (frame / 45) & 3 {
                0 => 2,
                1 => 0,
                2 => -1,
                _ => 1,
            },
        }
    }
}

/// Estado por visita de área para todas las misiones de las 120 estrellas (`44 B`, `Copy`).
#[derive(Clone, Copy, Debug)]
pub struct QuestTracker {
    /// Nivel de agua objetivo fijado por un cristal `bhvWaterLevelDiamond` en `WDW` (`±10 u/frame`).
    pub water_level_override: Option<f32>,
    /// Fase `oWaterLevelTriggerUnkF4` de la ondulación suave del agua en `WDW` (`sins * 20`).
    pub wdw_wave_phase: i16,
    /// Cota base de agua en `WDW` alrededor de la cual oscila `wdw_wave_phase`.
    pub wdw_base_water: Option<i16>,
    /// Si el barco hundido de `JRB` Área 2 está vaciándose tras abrir sus 4 cofres (`AGU-11`).
    pub jrb_ship_draining: bool,
    /// Cuenta atrás de 60 fotogramas para emitir la estrella de los cofres de la cueva de `JRB` / `DDD`.
    pub chest_star_delay: Option<(u8, u8, Vec3f)>,
    /// Velocidad activa de los mecanismos de `Tick Tock Clock`.
    pub ttc_speed: TtcClockSpeed,
    /// Cronómetro visible en el HUD (`Some(frames)` en `PSS` y carreras contra *Koopa*/*Penguin*).
    pub stopwatch_frames: Option<u16>,
    /// Si una carrera oficial está en curso (`true` tras cruzar la salida o hablar con *Koopa*).
    pub race_active: bool,
    /// Si Mario usó un atajo ilegal en el tobogán de `CCM` (descalifica con el pingüino).
    pub race_cheated: bool,
    /// Índice `1..=4` del siguiente cofre del tesoro esperado (`JRB`/`DDD`/`THI`).
    pub next_chest_order: u8,
    /// Anillos de agua consecutivos atravesados (`DDD` #4 y #5, `0..=5`).
    pub water_rings: u8,
    /// Fuente de la racha actual de anillos de agua (`1` = Jet Stream, `2` = Mantarraya).
    pub water_ring_source: u8,
    /// Índice secuencial del último anillo de agua atravesado (`oWaterRingMgrLastRingCollected`).
    pub last_water_ring_seq: u16,
    /// Fantasmas *Boo* derrotados en la planta baja de `BBH` (`0..=5` -> invoca `GhostHuntBigBoo`).
    pub bbh_boos_hunted: u8,
    /// Fantasmas derrotados en el sótano del carrusel de `BBH` (`0..=5` -> `MerryGoRoundBigBoo`).
    pub bbh_mgr_boos: u8,
    /// Libros salientes activados en la biblioteca de `BBH` (`0..=3` -> abre estantería).
    pub bbh_books_hit: u8,
    /// Máscara de los 4 pilares exteriores de la pirámide de `SSL` (`0x0F` -> vuela la cúspide).
    pub ssl_pillars_mask: u8,
    /// Puntos secretos `bhvHiddenStarTrigger` pisados (`THI` #4, `0..=5`).
    pub thi_secrets_mask: u8,
    /// Pilares del sótano del Castillo hundidos (`0..=2` -> `SAVE_FLAG_MOAT_DRAINED`).
    pub moat_pillars_pounded: u8,
    /// Si Mario llegó a la cabaña inferior del tobogán de `CCM` Área 2 (`#8` `ES1-05`).
    pub ccm_slide_finished: bool,
    /// Si ya apareció la estrella de meta del tobogán en `CCM` Área 1 `(2500, -4350, 5750)` (`#8`).
    pub ccm_slide_star_spawned: bool,
    /// Contador interno de cuadros de carrera del tobogán de `CCM` Área 2 (sin mostrar reloj HUD, `#11`).
    pub ccm_race_frames: u16,
    /// Temporizador de `400` cuadros para las cajas/plataformas ocultas (`bhvHiddenObject`, `CAJ-06`).
    pub hidden_boxes_timer: u16,
    /// Último número naranja flotante emitido (`1..=8`, `timer` restante en fotogramas).
    pub floating_number: Option<(u8, u8, Vec3f)>,
}

impl Default for QuestTracker {
    fn default() -> Self {
        Self::const_new()
    }
}

impl QuestTracker {
    /// Constructor `const` sin asignaciones para inicialización directa en `.rodata` / PSRAM.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            water_level_override: None,
            wdw_wave_phase: 0,
            wdw_base_water: None,
            jrb_ship_draining: false,
            chest_star_delay: None,
            ttc_speed: TtcClockSpeed::Slow,
            stopwatch_frames: None,
            race_active: false,
            race_cheated: false,
            next_chest_order: 1,
            water_rings: 0,
            water_ring_source: 0,
            last_water_ring_seq: 0,
            bbh_boos_hunted: 0,
            bbh_mgr_boos: 0,
            bbh_books_hit: 0,
            ssl_pillars_mask: 0,
            thi_secrets_mask: 0,
            moat_pillars_pounded: 0,
            ccm_slide_finished: false,
            ccm_slide_star_spawned: false,
            ccm_race_frames: 0,
            hidden_boxes_timer: 0,
            floating_number: None,
        }
    }

    /// Reinicia contadores locales al entrar en una nueva área.
    ///
    /// En `PSS` el cronómetro **no** arranca al cargar el nivel, sino al pisar la banda de salida
    /// `SURFACE_TIMER_START` (`0x33`, `HUD-01`); y en `CCM` se conserva `ccm_slide_finished` al
    /// volver de Área 2 a Área 1 para que aparezca la Estrella #1 fuera de la cabaña (`#8` `ES1-05`).
    pub fn reset_for_area(&mut self, level: LevelId, area: u8, _save: &SaveFile) {
        let keep_ttc = self.ttc_speed;
        let keep_ccm_slide = level == LevelId::Ccm && area == 1 && self.ccm_slide_finished;
        *self = Self::const_new();
        self.ttc_speed = keep_ttc;
        self.ccm_slide_finished = keep_ccm_slide;
    }
}

/// Resultado adicional por fotograma producido por [`QuestTracker::step_quests`].
#[derive(Clone, Copy, Debug, Default)]
pub struct QuestStepOutcome {
    /// Efecto de sonido disparado por una misión.
    pub sfx: Option<SoundEffect>,
    /// Cambio dinámico de pista musical (p. ej. carrusel de `BBH` o carrera `RaceTheme`).
    pub music_override: Option<MusicTrack>,
    /// Diálogo US abierto por un NPC o victoria de carrera.
    pub opened_dialog: Option<u16>,
    /// Nuevas banderas `SAVE_FLAG_*` activadas (`MOAT_DRAINED`, `CAP_ON_*`, etc.).
    pub set_save_flags: u32,
    /// Banderas `SAVE_FLAG_*` limpiadas (al recuperar la gorra robada).
    pub clear_save_flags: u32,
    /// Si Mario entró en una tubería `Huge <-> Tiny` de `THI` `(nivel, area, nodo)`.
    pub area_pipe_warp: Option<(LevelId, u8, u8)>,
}

impl QuestTracker {
    /// Evalúa en un fotograma todas las mecánicas específicas de las 120 estrellas sobre `pool` y `mario`.
    #[allow(
        clippy::too_many_lines,
        clippy::too_many_arguments,
        clippy::collapsible_match
    )]
    pub fn step_quests(
        &mut self,
        level_state: &mut crate::level::ActiveLevel,
        frame: u32,
        mario: &mut MarioState,
        input: &ControllerState,
        save: &SaveFile,
        pool: &mut ObjectPool,
    ) -> QuestStepOutcome {
        let level = level_state.level;
        let area = level_state.area_index;
        let mut out = QuestStepOutcome::default();

        // Actualizar nivel de agua en vivo en Wet-Dry World en AMBAS áreas (`#5` `AGU-01`: zona 1 y
        // ciudad sumergida de zona 2) y vaciado del barco hundido de JRB Área 2 (`AGU-11`).
        if level == LevelId::Wdw {
            if self.wdw_base_water.is_none() {
                self.wdw_base_water = level_state.water_box_height(0);
            }
            if let Some(target_f) = self.water_level_override {
                let target = target_f as i16;
                let cur = self.wdw_base_water.unwrap_or(31);
                let next = if (target - cur).abs() <= 10 {
                    self.water_level_override = None;
                    target
                } else if target > cur {
                    cur + 10
                } else {
                    cur - 10
                };
                self.wdw_base_water = Some(next);
                for i in 0..usize::from(level_state.water_box_count) {
                    if level_state.water_boxes[i].0 < rm64_assets::collision::WATER_TYPE_LIMIT {
                        level_state.water_boxes[i].5 = next;
                    }
                }
            } else if frame > 10 {
                if let Some(base) = self.wdw_base_water {
                    let wave = (sins(self.wdw_wave_phase) * 20.0) as i16;
                    self.wdw_wave_phase = self.wdw_wave_phase.wrapping_add(0x200);
                    for i in 0..usize::from(level_state.water_box_count) {
                        if level_state.water_boxes[i].0 < rm64_assets::collision::WATER_TYPE_LIMIT {
                            level_state.water_boxes[i].5 = base.saturating_add(wave);
                        }
                    }
                }
            }
            mario.water_level = level_state.find_water_level(mario.pos.x, mario.pos.z);
        } else if self.jrb_ship_draining && level == LevelId::Jrb && area == 2 {
            if let Some(cur) = level_state.water_box_height(0) {
                let next = (cur - 5).max(-335);
                level_state.set_water_box_height(0, next);
                if next <= -335 {
                    self.jrb_ship_draining = false;
                }
            }
            mario.water_level = level_state.find_water_level(mario.pos.x, mario.pos.z);
        }

        if let Some((rem, slot, spos)) = self.chest_star_delay {
            if rem <= 1 {
                self.chest_star_delay = None;
                let _ = pool.spawn_power_star(spos, slot);
                out.sfx = Some(SoundEffect::Star);
            } else {
                self.chest_star_delay = Some((rem - 1, slot, spos));
            }
        }

        // Con 120 estrellas en un nivel poblado de `CastleGrounds`, garantizar `bhvYoshi` en el tejado
        // (`(0, 3174, -5625)`, `levels/castle_grounds/script.c:87`, `PRU-21`).
        if level == LevelId::CastleGrounds
            && area == 1
            && save.total_stars() >= 120
            && pool.active_count > 0
        {
            let tiene_yoshi = pool.active_objects().any(|o| {
                matches!(
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize),
                    Some(("bhvYoshi", _))
                )
            });
            if !tiene_yoshi {
                if let Ok(bhv_idx) =
                    rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvYoshi", |(n, _)| n)
                {
                    let _ = pool.spawn_del_nivel(
                        Vec3f::new(0.0, 3_174.0, -5_625.0),
                        super::BehaviorType::Static,
                        0x55,
                        0,
                        bhv_idx as u16,
                    );
                }
            }
        }

        // Decaimiento del número naranja flotante (`MODEL_NUMBER` `1..=8`).
        if let Some((num, rem, pos)) = self.floating_number {
            if rem <= 1 {
                self.floating_number = None;
            } else {
                self.floating_number = Some((num, rem - 1, Vec3f::new(pos.x, pos.y + 1.8, pos.z)));
            }
        }

        // Estrella #1 de `Cool, Cool Mountain` (`#8` `ES1-05`, `spawn_star_exit.inc.c:3-24`):
        // llegar a la cabaña inferior de `CCM` Área 2 activa `ccm_slide_finished`, y al salir por
        // la puerta a `CCM` Área 1 aparece la estrella `0` fuera de la cabaña en `(2500, -4350, 5750)`.
        if level == LevelId::Ccm && area == 2 && mario.pos.x < -5_300.0 && mario.pos.y < -4_200.0 {
            self.ccm_slide_finished = true;
        } else if level == LevelId::Ccm
            && area == 1
            && self.ccm_slide_finished
            && !self.ccm_slide_star_spawned
        {
            self.ccm_slide_star_spawned = true;
            let _ = pool.spawn_power_star(Vec3f::new(2_500.0, -4_350.0, 5_750.0), 0);
            out.sfx = Some(SoundEffect::Star);
        }

        // Bandas de cronómetro de `The Princess's Secret Slide` (`0x33` START / `0x34` END, `HUD-01`).
        if level == LevelId::Pss && mario.pss_timer_event == 1 && self.stopwatch_frames.is_none() {
            self.stopwatch_frames = Some(0);
            self.race_active = true;
        }

        // Avance del cronómetro oficial `TIME 0'00"00` y del contador oculto de `CCM` Área 2 (`#11`, `HUD-26`).
        if self.race_active {
            if let Some(t) = self.stopwatch_frames {
                self.stopwatch_frames = Some(t.saturating_add(1));
            }
            if level == LevelId::Ccm && area == 2 {
                self.ccm_race_frames = self.ccm_race_frames.saturating_add(1);
            }
            if matches!(level, LevelId::Bob | LevelId::Thi)
                && mario.action == act_cat::ACT_SHOT_FROM_CANNON
            {
                self.race_cheated = true;
            }
        }

        // Meta del tobogán secreto de la Princesa (`PSS`, `interaction.c:1845-1855`): al pisar
        // `SURFACE_TIMER_END` (`0x34`, con respaldo geométrico `y <= -4300` para pruebas sin banda),
        // con `< 630` fotogramas (`21,0 s`), aparece la segunda estrella secreta en `(-6358, -4300, 4700)`.
        if level == LevelId::Pss
            && self.race_active
            && (mario.pss_timer_event == 2 || (mario.floor.is_none() && mario.pos.y <= -4_200.0))
        {
            self.race_active = false;
            if let Some(elapsed) = self.stopwatch_frames {
                if elapsed < 630 {
                    let _ = pool.spawn_power_star(Vec3f::new(-6_358.0, -4_300.0, 4_700.0), 1);
                    out.sfx = Some(SoundEffect::Star);
                }
            }
        }

        let atacando = (mario.action & actions::ACT_FLAG_ATTACKING) != 0
            || (mario.action & actions::ACT_FLAG_DIVING) != 0
            || mario.action == actions::ACT_GROUND_POUND
            || mario.action == act_cat::ACT_PUNCHING
            || mario.action == actions::ACT_MOVE_PUNCHING
            || mario.metal_cap;
        let ground_pound = mario.action == actions::ACT_GROUND_POUND
            || mario.action == act_cat::ACT_GROUND_POUND_LAND;

        let mut spawn_star: Option<(Vec3f, u8)> = None;
        let mut break_chomp_gate = false;
        let mut open_bookshelf = false;
        let mut explode_pyramid_top = false;
        let mut reset_chests = false;

        // Comprobar si hay escudo de pingüino cerca en `Snowman's Land` (`SL` Star #1/#4).
        let mut shielded_by_penguin = false;
        if level == LevelId::Sl {
            for o in &pool.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvSLWalkingPenguin", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    // `sl_walking_penguin.inc.c:111-116`: punto de apantallamiento del viento
                    // desplazado `60 u` en `0xDBB0` (`-0x2450`) y `100 u` perpendicular en `0x1BB0`.
                    let wx = o.pos.x + sins(-0x2450) * 60.0 + sins(0x1BB0) * 100.0;
                    let wz = o.pos.z + coss(-0x2450) * 60.0 + coss(0x1BB0) * 100.0;
                    let wpos = Vec3f::new(wx, o.pos.y, wz);
                    if (wpos - mario.pos).length_squared() < 260.0 * 260.0
                        || (o.pos - mario.pos).length_squared() < 220.0 * 220.0
                    {
                        shielded_by_penguin = true;
                        break;
                    }
                }
            }
        }

        for idx in 0..MAX_OBJECTS {
            if !pool.objects[idx].active {
                continue;
            }
            let bhv_name = rm64_assets::behaviors::BEHAVIORS
                .get(pool.objects[idx].bhv as usize)
                .map(|(n, _)| *n)
                .unwrap_or("");
            let obj_pos = pool.objects[idx].pos;
            let d = obj_pos - mario.pos;
            let dist_xz_sq = d.x * d.x + d.z * d.z;
            let dy_abs = d.y.abs();

            match bhv_name {
                // 1. Árboles y mástiles escalables (`bhvTree`, `bhvPoleGrabbing`, `bhvGiantPole`,
                //    `bhvDDDPole`, `bhvDDDMovingPole`, `#2` `PLA-02` / `#62` `MAW-04`).
                "bhvTree" | "bhvPoleGrabbing" | "bhvGiantPole" | "bhvDDDPole"
                | "bhvDDDMovingPole" | "bhvKoopaFlag" => {
                    // Caja de cada poste (`data/behavior_data.c`): radio 80 + 37 de Mario.
                    let (alto, bajo) = match bhv_name {
                        "bhvTree" => (500.0, 0.0),
                        "bhvPoleGrabbing" => (f32::from(pool.objects[idx].bparam2()) * 10.0, 0.0),
                        "bhvGiantPole" => (2_100.0, 0.0),
                        "bhvDDDPole" => (800.0, 100.0),
                        "bhvKoopaFlag" => (700.0, 0.0),
                        _ => (710.0, 0.0),
                    };
                    const EN_POSTE: u32 = 1 << 20; // `ACT_FLAG_ON_POLE`
                    let mismo = mario.pole.is_some_and(|p| usize::from(p.id) == idx);
                    if mismo && (mario.action & EN_POSTE) != 0 {
                        // Los postes de DDD y de BitFS se mueven y llevan a Mario.
                        if let Some(p) = mario.pole.as_mut() {
                            p.base = obj_pos;
                        }
                    }
                    // `interact_pole` (`interaction.c:1510-1558`): acciones aéreas 0x080-0x09F y nunca
                    // el mismo poste que se acaba de soltar.
                    if (0x080..0x0A0).contains(&(mario.action & 0x1FF))
                        && ((mario.prev_action & EN_POSTE) == 0 || !mismo)
                        && dist_xz_sq < 117.0 * 117.0
                        && mario.pos.y <= obj_pos.y - bajo + alto
                        && mario.pos.y + 160.0 >= obj_pos.y - bajo
                    {
                        let lento = mario.forward_vel <= 10.0;
                        mario.held = None;
                        mario.riding_shell = false;
                        mario.vel.y = 0.0;
                        mario.forward_vel = 0.0;
                        mario.pole = Some(crate::mario::Poste {
                            id: idx as u16,
                            base: obj_pos,
                            alto,
                            bajo,
                            gigante: bhv_name == "bhvGiantPole",
                            pos: mario.pos.y - obj_pos.y,
                            vel_yaw: if lento { 0 } else { 0x1000 },
                        });
                        if !lento {
                            mario.face_angle.1 = rm64_math::Angle::ZERO;
                        }
                        mario.set_action(if lento {
                            act_cat::ACT_GRAB_POLE_SLOW
                        } else {
                            act_cat::ACT_GRAB_POLE_FAST
                        });
                        out.sfx = Some(SoundEffect::MarioJump);
                    }
                }

                // 2. Caparazón Koopa (`bhvKoopaShell` en tierra/lava/agua y `bhvKoopaShellUnderwater`)
                //    y objetos agarrables con puñetazo submarino (`check_water_grab`, `ACT_WATER_PUNCH`).
                "bhvKoopaShell" | "bhvKoopaShellUnderwater" => {
                    let grab_range = if mario.action == act_cat::ACT_WATER_PUNCH {
                        155.0 * 155.0
                    } else {
                        120.0 * 120.0
                    };
                    // El submarino solo se coge con el puñetazo, no al rozarlo.
                    let lo_coge = bhv_name != "bhvKoopaShellUnderwater"
                        || (mario.action == act_cat::ACT_WATER_PUNCH && mario.action_state == 0);
                    if lo_coge && dist_xz_sq < grab_range && dy_abs < 145.0 && !mario.riding_shell {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        mario.riding_shell = true;
                        if mario.action == act_cat::ACT_WATER_PUNCH && mario.action_state == 0 {
                            // Deja que `ACT_WATER_PUNCH` complete `MARIO_ANIM_WATER_PICK_UP_OBJ` (`state 2`)
                            // antes de pasar a `ACT_WATER_SHELL_SWIMMING`.
                            out.sfx = Some(SoundEffect::PowerUp);
                        } else if bhv_name == "bhvKoopaShellUnderwater"
                            || (mario.action & actions::ACT_GROUP_MASK)
                                == actions::ACT_GROUP_SUBMERGED
                        {
                            mario.set_action(act_cat::ACT_WATER_SHELL_SWIMMING);
                            out.sfx = Some(SoundEffect::PowerUp);
                        } else {
                            mario.set_action(act_cat::ACT_RIDING_SHELL_GROUND);
                            out.sfx = Some(SoundEffect::PowerUp);
                        }
                    }
                }
                "bhvBreakableBoxSmall" | "bhvJumpingBox" => {
                    if mario.action == act_cat::ACT_WATER_PUNCH
                        && mario.action_state == 0
                        && mario.held.is_none()
                        && dist_xz_sq < 150.0 * 150.0
                        && dy_abs < 145.0
                    {
                        let ang_obj =
                            rm64_math::atan2s(obj_pos.z - mario.pos.z, obj_pos.x - mario.pos.x);
                        if ang_obj.wrapping_sub(mario.face_angle.0 .0).unsigned_abs() < 0x3000 {
                            mario.held = Some(crate::mario::holding::Carry::Light(
                                crate::objects::ObjectId(idx as u16),
                            ));
                            out.sfx = Some(SoundEffect::MarioJump);
                        }
                    }
                }

                // 3. Gorra perdida en el suelo (`bhvNormalCap`) para recuperarla tras robo o viento.
                "bhvNormalCap" => {
                    if dist_xz_sq < 120.0 * 120.0 && dy_abs < 140.0 {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        mario.cap_on_head = true;
                        mario.set_action(act_cat::ACT_PUTTING_ON_CAP);
                        out.clear_save_flags |= SAVE_FLAG_CAP_ON_GROUND
                            | SAVE_FLAG_CAP_ON_KLEPTO
                            | SAVE_FLAG_CAP_ON_UKIKI
                            | SAVE_FLAG_CAP_ON_MR_BLIZZARD;
                        out.sfx = Some(SoundEffect::Star);
                    }
                }

                // 4. Cristales de nivel de agua en vivo de Wet-Dry World (`bhvWaterLevelDiamond`, `AGU-01`).
                "bhvWaterLevelDiamond" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0 {
                        if dist_xz_sq < 135.0 * 135.0
                            && dy_abs < 150.0
                            && self.water_level_override.is_none()
                        {
                            self.water_level_override = Some(obj_pos.y);
                            sc.action = 1;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            out.sfx = Some(SoundEffect::PowerUp);
                        }
                    } else {
                        pool.objects[idx].face_angle.y =
                            pool.objects[idx].face_angle.y.wrapping_add(0x800);
                        if self.water_level_override.is_none()
                            && (dist_xz_sq >= 150.0 * 150.0 || dy_abs >= 165.0)
                        {
                            sc.action = 0;
                            pool.objects[idx].face_angle.y = 0;
                            pool.objects[idx].state = ObjectState::Script(sc);
                        }
                    }
                }

                // 5. Pilares del sótano del Castillo (`bhvWaterLevelPillar`, `water_pillar.inc.c:1-84`, `AGU-02`)
                //    y rejillas exteriores del foso (`bhvMoatGrills`, `moat_grill.inc.c:3-8`).
                "bhvMoatGrills" => {
                    if (save.flags & SAVE_FLAG_MOAT_DRAINED) != 0 {
                        pool.objects[idx].model = modelos::NONE;
                        pool.objects[idx].anim_state = 0xFF;
                    }
                }
                "bhvDDDWarp" => {
                    let sub_beaten = save.has_star(crate::level::CourseId::Ddd as usize - 1, 0)
                        || (save.flags & (1 << 8)) != 0;
                    pool.objects[idx].anim_state = u8::from(sub_beaten);
                    if sub_beaten && (save.flags & (1 << 8)) == 0 {
                        out.set_save_flags |= 1 << 8; // `SAVE_FLAG_DDD_MOVED_BACK`
                    }
                }
                "bhvWaterLevelPillar" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if (save.flags & SAVE_FLAG_MOAT_DRAINED) != 0 && sc.action == 0 {
                        pool.objects[idx].pos.y = pool.objects[idx].home.y - 80.0;
                        sc.action = 5;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        level_state.set_water_box_height(0, -2_450);
                        level_state.set_water_box_height(2, -2_450);
                    } else {
                        match sc.action {
                            0 => {
                                if dist_xz_sq < 160.0 * 160.0 && dy_abs < 220.0 && ground_pound {
                                    sc.action = 1;
                                    sc.timer = 0;
                                    out.sfx = Some(SoundEffect::DoorOpen);
                                }
                            }
                            1 => {
                                // `ejecutores.rs` ya incrementa `sc.timer` +1 cada cuadro (`AGU-02`):
                                // no volver a incrementarlo aquí para que el pilar baje las `80 u` completas (`4 * 20`).
                                if sc.timer <= 4 {
                                    pool.objects[idx].pos.y -= 20.0;
                                } else {
                                    self.moat_pillars_pounded =
                                        self.moat_pillars_pounded.saturating_add(1);
                                    if self.moat_pillars_pounded >= 2 {
                                        sc.action = 4;
                                        sc.timer = 0;
                                        out.set_save_flags |= SAVE_FLAG_MOAT_DRAINED;
                                        out.sfx = Some(SoundEffect::PowerUp);
                                    } else {
                                        sc.action = 2;
                                    }
                                }
                            }
                            2 | 3 => {
                                // El primer pilar permanece en `action = 2` para que solo el segundo
                                // drene las cajas `0` y `2` a `-5 u/frame` (`water_pillar.inc.c`, `AGU-02`).
                            }
                            4 => {
                                if sc.timer <= 300 {
                                    for b in [0_usize, 2_usize] {
                                        if let Some(cur) = level_state.water_box_height(b) {
                                            level_state
                                                .set_water_box_height(b, (cur - 5).max(-2_450));
                                        }
                                    }
                                } else {
                                    sc.action = 5;
                                }
                            }
                            _ => {}
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                        mario.water_level = level_state.find_water_level(mario.pos.x, mario.pos.z);
                    }
                }

                // 6. Postes de madera (`bhvWoodenPost`, `chain_chomp.inc.c:488-524`, `OEA-11` / `Paso 14`):
                //    - 3 saltos bomba lo hunden `-190 u`; únicamente el poste hijo de Chain Chomp
                //      (`bhv_params & 0x01 != 0`, o junto a la verja si no fue expandido) libera `BoB` #6.
                //    - Dar 3 vueltas alrededor de cualquier poste sin hundir (`|total| > 0x30000` en
                //      `< 200` cuadros y sin `WOODEN_POST_BP_NO_COINS_MASK = 0xFF00`) suelta `5` monedas.
                "bhvWoodenPost" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action < 3
                        && sc.timer > 12
                        && dist_xz_sq < 130.0 * 130.0
                        && dy_abs < 220.0
                        && ground_pound
                    {
                        sc.action += 1;
                        sc.timer = 0;
                        pool.objects[idx].pos.y -= 63.333_332;
                        out.sfx = Some(SoundEffect::MarioLand);
                        if sc.action >= 3 && level == LevelId::Bob {
                            let es_poste_chomp = (pool.objects[idx].bhv_params & 0x01) != 0;
                            let hay_poste_marcado = pool.objects.iter().any(|o| {
                                o.active
                                    && (o.bhv_params & 0x01) != 0
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(o.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvWoodenPost")
                            });
                            let cerca_verja = !hay_poste_marcado
                                && pool.objects.iter().any(|o| {
                                    o.active
                                        && rm64_assets::behaviors::BEHAVIORS
                                            .get(o.bhv as usize)
                                            .is_some_and(|(nm, _)| *nm == "bhvChainChompGate")
                                        && (o.pos - obj_pos).length_squared() < 950.0 * 950.0
                                });
                            if es_poste_chomp || cerca_verja {
                                break_chomp_gate = true;
                            }
                        }
                    } else if sc.action == 0 && (pool.objects[idx].bhv_params & 0xFF02) == 0 {
                        let dist_3d_sq = dist_xz_sq + d.y * d.y;
                        let ang_mario = atan2s(-d.z, -d.x);
                        if dist_3d_sq > 400.0 * 400.0 {
                            sc.anim_state = 0;
                            sc.sub_timer = 0;
                        } else {
                            if sc.anim_state == 0 && sc.sub_timer == 0 {
                                sc.move_pitch = ang_mario;
                            }
                            let delta = ang_mario.wrapping_sub(sc.move_pitch);
                            // Escala `1/64` (`>> 6`): `3 * 0x10000 / 64 = 3072`, sin desbordar `i16`.
                            sc.sub_timer = sc.sub_timer.saturating_add(delta >> 6);
                            sc.anim_state = sc.anim_state.saturating_add(1);
                            if sc.sub_timer.unsigned_abs() > 3_072 && sc.anim_state <= 200 {
                                pool.objects[idx].bhv_params |= 0x02;
                                pool.objects[idx].suelta_botin(&mut pool.cola, 5);
                                out.sfx = Some(SoundEffect::Coin);
                            }
                        }
                        sc.move_pitch = ang_mario;
                    }
                    sc.timer = sc.timer.saturating_add(1);
                    pool.objects[idx].state = ObjectState::Script(sc);
                }

                // 7. Muros rompibles de Whomp's Fortress (`#53` `MAA-23` / `ES1-11`: `WF` mayúsculas,
                //    solo con disparo de cañón, revelando la Estrella #6 ya situada detrás sin duplicarla).
                "bhvWFBreakableWallRight" | "bhvWfBreakableWallRight" => {
                    if dist_xz_sq < 300.0 * 300.0
                        && dy_abs < 300.0
                        && mario.action == act_cat::ACT_SHOT_FROM_CANNON
                    {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        out.sfx = Some(SoundEffect::Star);
                    }
                }
                "bhvWFBreakableWallLeft" => {
                    if dist_xz_sq < 300.0 * 300.0
                        && dy_abs < 300.0
                        && mario.action == act_cat::ACT_SHOT_FROM_CANNON
                    {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        out.sfx = Some(SoundEffect::CannonFire);
                    }
                }

                // 9. Carrera contra Koopa the Quick (`bhvKoopa` + `bhvKoopaRaceEndpoint`, `BoB` #2 & `THI` #3).
                //    `MUS-18`: filtrar estrictamente `bparam2 in {2, 3}` (`KOOPA_THE_QUICK_*`) para
                //    que los Koopas pequeños normales (`bparam2 == 1`) nunca arranquen una carrera.
                "bhvKoopa"
                    if matches!(level, LevelId::Bob | LevelId::Thi)
                        && matches!(pool.objects[idx].bparam2(), 2 | 3) =>
                {
                    let mut sc = script_of(&pool.objects[idx]);
                    if !self.race_active
                        && sc.action == 0
                        && dist_xz_sq < 220.0 * 220.0
                        && dy_abs < 180.0
                        && input.just_pressed(buttons::B | buttons::A)
                    {
                        self.race_active = true;
                        self.race_cheated = false;
                        self.stopwatch_frames = Some(0);
                        sc.action = 2;
                        sc.prev_action = 2;
                        sc.anim_state = 0;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        let dlg = if level == LevelId::Bob { 5 } else { 9 };
                        mario.face_angle.0 = rm64_math::Angle(atan2s(d.z, d.x));
                        mario.forward_vel = 0.0;
                        mario.vel = Vec3f::ZERO;
                        mario.dialog_id = dlg as i16;
                        mario.set_action(act_cat::ACT_READING_NPC_DIALOG);
                        out.music_override = Some(MusicTrack::RaceTheme);
                        out.opened_dialog = Some(dlg);
                    }
                }
                "bhvKoopaRaceEndpoint" => {
                    if self.race_active && dist_xz_sq < 260.0 * 260.0 && dy_abs < 240.0 {
                        self.race_active = false;
                        let koopa_arrived = pool.objects.iter().any(|o| {
                            o.active
                                && matches!(o.bparam2(), 2 | 3)
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvKoopa")
                                && matches!(o.state, ObjectState::Script(s) if s.action >= 3)
                        });
                        let limit = if level == LevelId::Bob { 2_700 } else { 1_350 };
                        out.music_override = Some(MusicTrack::for_area(level, area));
                        if self.race_cheated {
                            out.opened_dialog = Some(6);
                        } else if !koopa_arrived && self.stopwatch_frames.unwrap_or(0) <= limit {
                            let slot = if level == LevelId::Bob { 1 } else { 2 };
                            spawn_star = Some((obj_pos + Vec3f::new(0.0, 180.0, 0.0), slot));
                            out.opened_dialog = Some(if level == LevelId::Bob { 7 } else { 31 });
                            out.sfx = Some(SoundEffect::Star);
                        } else {
                            out.opened_dialog = Some(41);
                        }
                    }
                }

                // 10. Carrera y entrega de pingüinos en Cool, Cool Mountain (`CCM` #2 y #3, `HUD-26`).
                // Solo hay carrera si el pingüino existe (actos 2 a 6), sin mostrar cronómetro HUD (`stopwatch_frames = None`).
                "bhvRacingPenguin" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    let en_suelo_cerca = (mario.action & actions::ACT_FLAG_AIR) == 0
                        && dist_xz_sq < 360.0 * 360.0
                        && dy_abs < 360.0
                        && mario.pos.y >= obj_pos.y;
                    let pide_carrera = !self.race_active
                        && sc.action == 0
                        && ((en_suelo_cerca && frame > 15)
                            || (dist_xz_sq < 400.0 * 400.0
                                && dy_abs < 400.0
                                && mario.pos.y >= obj_pos.y
                                && input.just_pressed(buttons::B)));
                    if pide_carrera {
                        self.race_active = true;
                        self.race_cheated = false;
                        self.stopwatch_frames = None;
                        self.ccm_race_frames = 0;
                        sc.action = 2;
                        sc.prev_action = 2;
                        sc.anim_state = 0;
                        sc.sub_timer = 0;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        let dlg = if save.total_stars() >= 120 || pool.objects[idx].bparam2() == 1 {
                            164
                        } else {
                            55
                        };
                        mario.face_angle.0 = rm64_math::Angle(atan2s(d.z, d.x));
                        mario.forward_vel = 0.0;
                        mario.vel = Vec3f::ZERO;
                        mario.dialog_id = dlg as i16;
                        mario.set_action(act_cat::ACT_READING_NPC_DIALOG);
                        out.music_override = Some(MusicTrack::RaceTheme);
                        out.opened_dialog = Some(dlg);
                    } else if self.race_active {
                        if (mario.action & actions::ACT_FLAG_AIR) != 0 {
                            sc.sub_timer = sc.sub_timer.saturating_add(1);
                            if sc.sub_timer > 60 {
                                self.race_cheated = true;
                            }
                        } else {
                            sc.sub_timer = 0;
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                    }
                }
                "bhvPenguinRaceShortcutCheck" => {
                    if self.race_active && dist_xz_sq < 320.0 * 320.0 {
                        self.race_cheated = true;
                    }
                }
                "bhvPenguinRaceFinishLine" => {
                    if self.race_active && dist_xz_sq < 360.0 * 360.0 && dy_abs < 260.0 {
                        self.race_active = false;
                        let penguin_arrived = pool.objects.iter().any(|o| {
                            o.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvRacingPenguin")
                                && matches!(o.state, ObjectState::Script(s) if s.action >= 3)
                        });
                        out.music_override = Some(MusicTrack::for_area(level, area));
                        if self.race_cheated {
                            out.opened_dialog = Some(132);
                        } else if !penguin_arrived && self.ccm_race_frames <= 1_650 {
                            // `racing_penguin.inc.c:62`
                            spawn_star = Some((Vec3f::new(-7_339.0, -5_700.0, -6_774.0), 2));
                            out.opened_dialog = Some(56);
                            out.sfx = Some(SoundEffect::Star);
                        } else {
                            out.opened_dialog = Some(37);
                        }
                    }
                }
                // `tuxie.inc.c:20-150`: la madre pide su bebé (057), se queda con el suyo (058 y
                // estrella) y devuelve el que no es (059). Ya entregado, no vuelve a dar nada.
                "bhvTuxiesMother" => {
                    let es_bebe = |o: &super::GameObject| {
                        o.active
                            && rm64_assets::behaviors::BEHAVIORS
                                .get(o.bhv as usize)
                                .is_some_and(|(nm, _)| *nm == "bhvSmallPenguin")
                    };
                    let cerca =
                        |o: &super::GameObject, r: f32| (o.pos - obj_pos).length_squared() < r * r;
                    let en_brazos = mario
                        .held
                        .map(|c| c.id().0 as usize)
                        .filter(|&i| es_bebe(&pool.objects[i]) && cerca(&pool.objects[i], 300.0));
                    let bebe_cerca = pool.objects.iter().any(|o| es_bebe(o) && cerca(o, 500.0));
                    let mut sc = script_of(&pool.objects[idx]);
                    // `sub_timer`: 0 espera, 1 ya ha hablado (hasta que Mario se aleje), 2 entregado.
                    if let Some(i) = en_brazos.filter(|_| sc.sub_timer != 2) {
                        mario.held = None;
                        pool.objects[i].pos.y = mario.pos.y;
                        if pool.objects[i].bparam2() == pool.objects[idx].bparam2() {
                            sc.sub_timer = 2;
                            spawn_star = Some((Vec3f::new(3_167.0, -4_300.0, 5_108.0), 1));
                            out.opened_dialog = Some(58);
                            out.sfx = Some(SoundEffect::Star);
                        } else {
                            sc.sub_timer = 1;
                            out.opened_dialog = Some(59);
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                    } else if sc.sub_timer == 0
                        && !bebe_cerca
                        && mario.held.is_none()
                        && dist_xz_sq < 300.0 * 300.0
                        && dy_abs < 100.0
                    {
                        sc.sub_timer = 1;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        out.opened_dialog = Some(57);
                    } else if sc.sub_timer == 1 && dist_xz_sq + dy_abs * dy_abs > 450.0 * 450.0 {
                        sc.sub_timer = 0;
                        pool.objects[idx].state = ObjectState::Script(sc);
                    }
                }

                // 12. 4 Cofres del tesoro ordenados `1..=4` (`JRB` #1 barco / #3 cueva, `DDD` #2, `AGU-11`, `PAR-03`).
                "bhvTreasureChestBottom" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 1 && sc.timer < 32 {
                        sc.timer += 1;
                        pool.objects[idx].state = ObjectState::Script(sc);
                    } else if sc.action == 2 {
                        // Estado 2 (`treasure_chest.inc.c:96-103`, `PAR-03`): espera a que Mario se
                        // aleje `> 500 u` antes de rearmar los cofres, evitando electrocutarlo en bucle.
                        if dist_xz_sq > 500.0 * 500.0 {
                            sc.action = 0;
                            sc.timer = 0;
                            pool.objects[idx].state = ObjectState::Script(sc);
                        }
                    } else if sc.action == 0 && dist_xz_sq < 140.0 * 140.0 && dy_abs < 160.0 {
                        let order = pool.objects[idx].bparam2().clamp(1, 4);
                        if order == self.next_chest_order {
                            sc.action = 1;
                            sc.timer = 1;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            self.floating_number =
                                Some((order, 45, obj_pos + Vec3f::new(0.0, 140.0, 0.0)));
                            if self.next_chest_order >= 4 {
                                self.next_chest_order = 5;
                                if level == LevelId::Jrb && area == 2 {
                                    // `bhv_treasure_chest_ship_loop` (`AGU-11`): en el barco hundido
                                    // vacía el agua hasta `-335` sin generar una estrella duplicada.
                                    self.jrb_ship_draining = true;
                                    out.sfx = Some(SoundEffect::PowerUp);
                                } else {
                                    // Cueva de `JRB` Área 1 -> estrella índice `2` en `(-1800,-2500,-1700)`;
                                    // `DDD` Área 1 -> estrella índice `1` en `(-1900,-4000,-1400)` (`ES3-19`).
                                    let (slot, spos) = if level == LevelId::Jrb {
                                        (2, Vec3f::new(-1_800.0, -2_500.0, -1_700.0))
                                    } else {
                                        (1, Vec3f::new(-1_900.0, -4_000.0, -1_400.0))
                                    };
                                    self.chest_star_delay = Some((60, slot, spos));
                                    out.sfx = Some(SoundEffect::PowerUp);
                                }
                            } else {
                                self.next_chest_order += 1;
                                out.sfx = Some(SoundEffect::Coin);
                            }
                        } else {
                            // `interact_shock` (`interaction.c:1276-1303`, `PAR-03`): 1 cuña (`4` ticks)
                            // y `ACT_WATER_SHOCKED` si está sumergido (sin sacar a Mario del agua).
                            if mario.invinc_timer == 0 {
                                mario.hurt_counter = mario.hurt_counter.saturating_add(4);
                                mario.invinc_timer = 30;
                                let sumergido = (mario.action & actions::ACT_GROUP_MASK)
                                    == actions::ACT_GROUP_SUBMERGED;
                                mario.set_action(if sumergido {
                                    act_cat::ACT_WATER_SHOCKED
                                } else {
                                    act_cat::ACT_SHOCKED
                                });
                            }
                            self.next_chest_order = 1;
                            reset_chests = true;
                            out.sfx = Some(SoundEffect::MarioDamage);
                        }
                    }
                }

                // 13. Anillos acuáticos físicos de la mantarraya (`DDD` #5 -> slot `4`, `(-3180,-3600,120)`)
                //     y del chorro Jet Stream (`DDD` #4 -> slot `3`, `(3400,-3200,-500)`).
                "bhvMantaRay" | "bhvJetStreamRingSpawner" => {
                    let es_manta = bhv_name == "bhvMantaRay";
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0 {
                        let cycle = sc.timer % 300;
                        if matches!(cycle, 0 | 50 | 150 | 200 | 250) {
                            let ring_bhv_name = if es_manta {
                                "bhvMantaRayWaterRing"
                            } else {
                                "bhvJetStreamWaterRing"
                            };
                            if let Ok(rbhv) = rm64_assets::behaviors::BEHAVIORS
                                .binary_search_by_key(&ring_bhv_name, |(n, _)| n)
                            {
                                let rpos = if es_manta {
                                    let myaw = pool.objects[idx].move_yaw.wrapping_add(-0x8000);
                                    let mpitch = sc.move_pitch;
                                    Vec3f::new(
                                        obj_pos.x + 200.0 * sins(myaw),
                                        obj_pos.y + 10.0 + 200.0 * sins(mpitch),
                                        obj_pos.z + 200.0 * coss(myaw),
                                    )
                                } else {
                                    obj_pos
                                };
                                let ryaw = pool.objects[idx].move_yaw;
                                let rpitch = if es_manta {
                                    sc.move_pitch.wrapping_add(0x4000)
                                } else {
                                    -0x8000
                                };
                                let seq = sc.sub_timer.wrapping_add(1).max(1);
                                sc.sub_timer = if seq > 10_000 { 1 } else { seq };
                                let room = pool.objects[idx].room;
                                pool.objects[idx].state = ObjectState::Script(sc);
                                if let Some(rid) = pool.spawn_del_nivel_con_param(
                                    rpos,
                                    super::BehaviorType::Static,
                                    0x68, // `MODEL_WATER_RING`
                                    ryaw,
                                    rbhv as u16,
                                    if es_manta { 1 } else { 0 },
                                ) {
                                    if let Some(ro) = pool.get_mut(rid) {
                                        ro.room = room;
                                        ro.face_angle.x = rpitch;
                                        ro.bhv_params =
                                            (u32::from(es_manta) << 24) | (seq as u16 as u32);
                                    }
                                }
                            }
                        }
                    }
                }
                "bhvMantaRayWaterRing" | "bhvJetStreamWaterRing" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0 {
                        let es_manta = bhv_name == "bhvMantaRayWaterRing";
                        let avg_scale = pool.objects[idx].scale[0].max(0.6);
                        let capture_r = (avg_scale + 0.35) * 135.0;
                        let dy_center = (obj_pos.y - (mario.pos.y + 80.0)).abs();
                        if dist_xz_sq + dy_center * dy_center < capture_r * capture_r {
                            let ring_seq = (pool.objects[idx].bhv_params & 0xFFFF) as u16;
                            sc.action = 1;
                            sc.timer = 0;
                            pool.objects[idx].state = ObjectState::Script(sc);

                            // `water_ring.inc.c:60-73`: exige anillos consecutivos de la misma fuente
                            // (`last_seq + 1`, o primer anillo de la racha).
                            let expected_src = u8::from(es_manta) + 1;
                            let consecutive = self.water_rings == 0
                                || (self.water_ring_source == expected_src
                                    && ring_seq == self.last_water_ring_seq.wrapping_add(1));
                            self.water_ring_source = expected_src;
                            self.last_water_ring_seq = ring_seq;
                            if consecutive {
                                self.water_rings = (self.water_rings + 1).min(5);
                            } else {
                                self.water_rings = 1;
                            }
                            mario.heal_counter = mario.heal_counter.saturating_add(8);
                            self.floating_number = Some((
                                self.water_rings,
                                45,
                                mario.pos + Vec3f::new(0.0, 110.0, 0.0),
                            ));
                            out.sfx = Some(SoundEffect::RedCoin);

                            if self.water_rings == 5 {
                                self.water_rings = 0;
                                let spawner_name = if es_manta {
                                    "bhvMantaRay"
                                } else {
                                    "bhvJetStreamRingSpawner"
                                };
                                let mut slot = if es_manta { 4_u8 } else { 3_u8 };
                                for sp in &mut pool.objects {
                                    if sp.active
                                        && rm64_assets::behaviors::BEHAVIORS
                                            .get(sp.bhv as usize)
                                            .is_some_and(|(nm, _)| *nm == spawner_name)
                                    {
                                        if sp.bhv_params != 0 {
                                            slot = sp.bparam1();
                                        }
                                        let mut sp_sc = script_of(sp);
                                        sp_sc.action = 1;
                                        sp.state = ObjectState::Script(sp_sc);
                                    }
                                }
                                let spos = if es_manta {
                                    Vec3f::new(-3_180.0, -3_600.0, 120.0)
                                } else {
                                    Vec3f::new(3_400.0, -3_200.0, -500.0)
                                };
                                spawn_star = Some((spos, slot));
                                out.sfx = Some(SoundEffect::Star);
                            }
                        }
                    }
                }

                // 14. Big Boo's Haunt (`BBH`): gestor del carrusel (`#15` `JEF-26`), caza de Boos (`#29` `JEF-27`,
                //     `MODEL_BOO = 0x54`), 3 libros ordenados (`OEB-02`) y Mr. I (`ES2-05`).
                "bhvMerryGoRoundBooManager" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0 {
                        if dist_xz_sq + d.y * d.y < 1_000.0 * 1_000.0 {
                            let killed = self.bbh_mgr_boos;
                            let spawned = sc.sub_timer.max(0) as u8;
                            if killed < 5 {
                                if spawned < 5 && spawned.saturating_sub(killed) < 2 {
                                    if let Ok(boo_bhv) = rm64_assets::behaviors::BEHAVIORS
                                        .binary_search_by_key(&"bhvMerryGoRoundBoo", |(n, _)| n)
                                    {
                                        let ang = i16::from(spawned).wrapping_mul(0x3333);
                                        let bpos = Vec3f::new(
                                            obj_pos.x + sins(ang) * 320.0,
                                            obj_pos.y - 130.0,
                                            obj_pos.z + coss(ang) * 320.0,
                                        );
                                        let room = pool.objects[idx].room;
                                        if let Some(bid) = pool.spawn_del_nivel(
                                            bpos,
                                            super::BehaviorType::Static,
                                            0x54,
                                            ang,
                                            boo_bhv as u16,
                                        ) {
                                            if let Some(bo) = pool.get_mut(bid) {
                                                bo.room = room;
                                            }
                                            sc.sub_timer += 1;
                                        }
                                    }
                                }
                                sc.action = 1;
                                sc.timer = 0;
                            } else {
                                let mgr_params = pool.objects[idx].bhv_params;
                                let mgr_room = pool.objects[idx].room;
                                let mut revealed = false;
                                for b in &mut pool.objects {
                                    if b.active
                                        && rm64_assets::behaviors::BEHAVIORS
                                            .get(b.bhv as usize)
                                            .is_some_and(|(nm, _)| *nm == "bhvMerryGoRoundBigBoo")
                                    {
                                        b.model = 0x54;
                                        b.scale = [3.0, 3.0, 3.0];
                                        revealed = true;
                                    }
                                }
                                if !revealed {
                                    if let Ok(bb_bhv) = rm64_assets::behaviors::BEHAVIORS
                                        .binary_search_by_key(&"bhvMerryGoRoundBigBoo", |(n, _)| n)
                                    {
                                        if let Some(bb_id) = pool.spawn_del_nivel_con_param(
                                            obj_pos,
                                            super::BehaviorType::Static,
                                            0x54,
                                            0,
                                            bb_bhv as u16,
                                            1,
                                        ) {
                                            if let Some(bbo) = pool.get_mut(bb_id) {
                                                bbo.room = mgr_room;
                                                bbo.scale = [3.0, 3.0, 3.0];
                                                bbo.bhv_params = if mgr_params != 0 {
                                                    mgr_params
                                                } else {
                                                    1_u32 << 24
                                                };
                                            }
                                        }
                                    }
                                }
                                sc.action = 2;
                                out.sfx = Some(SoundEffect::PowerUp);
                            }
                            pool.objects[idx].state = ObjectState::Script(sc);
                        }
                    } else if sc.action == 1 && sc.timer > 60 {
                        sc.action = 0;
                        sc.timer = 0;
                        pool.objects[idx].state = ObjectState::Script(sc);
                    }
                }
                "bhvGhostHuntBoo" | "bhvMerryGoRoundBoo" | "bhvBoo" | "bhvBooWithCage" => {
                    if dist_xz_sq < 165.0 * 165.0 && dy_abs < 170.0 && atacando {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        out.sfx = Some(SoundEffect::MarioYahoo);
                        if bhv_name == "bhvBooWithCage" {
                            out.area_pipe_warp = Some((LevelId::Bbh, 1, 0x0A));
                        } else {
                            // `boo.inc.c:218` (`bhvCoinInsideBoo`): los Boos de `BBH` llevan una
                            // moneda azul (`MODEL_BLUE_COIN = 0x76`, valor `5`) en vez de 5 amarillas.
                            if let Ok(bc_bhv) = rm64_assets::behaviors::BEHAVIORS
                                .binary_search_by_key(&"bhvMovingBlueCoin", |(n, _)| n)
                            {
                                let room = pool.objects[idx].room;
                                if let Some(cid) = pool.spawn_del_nivel(
                                    obj_pos + Vec3f::new(0.0, 30.0, 0.0),
                                    super::BehaviorType::Static,
                                    0x76,
                                    0,
                                    bc_bhv as u16,
                                ) {
                                    if let Some(co) = pool.get_mut(cid) {
                                        co.room = room;
                                        co.vel.y = 28.0;
                                        co.gravity = -4.0;
                                    }
                                }
                            } else {
                                pool.objects[idx].suelta_botin(&mut pool.cola, 5);
                            }
                            if bhv_name == "bhvGhostHuntBoo" {
                                self.bbh_boos_hunted = self.bbh_boos_hunted.saturating_add(1);
                                self.floating_number = Some((
                                    self.bbh_boos_hunted,
                                    45,
                                    obj_pos + Vec3f::new(0.0, 120.0, 0.0),
                                ));
                                if self.bbh_boos_hunted == 5 {
                                    let mut revealed = false;
                                    for b in &mut pool.objects {
                                        if b.active
                                            && rm64_assets::behaviors::BEHAVIORS
                                                .get(b.bhv as usize)
                                                .is_some_and(|(nm, _)| *nm == "bhvGhostHuntBigBoo")
                                        {
                                            b.model = 0x54; // `MODEL_BOO` (`#29` `JEF-27`)
                                            b.scale = [3.0, 3.0, 3.0];
                                            revealed = true;
                                        }
                                    }
                                    if !revealed {
                                        spawn_star = Some((Vec3f::new(980.0, 1_100.0, 250.0), 0));
                                    }
                                }
                            } else if bhv_name == "bhvMerryGoRoundBoo" {
                                self.bbh_mgr_boos = self.bbh_mgr_boos.saturating_add(1);
                                self.floating_number = Some((
                                    self.bbh_mgr_boos,
                                    45,
                                    obj_pos + Vec3f::new(0.0, 120.0, 0.0),
                                ));
                                if self.bbh_mgr_boos == 5 {
                                    for b in &mut pool.objects {
                                        if b.active
                                            && rm64_assets::behaviors::BEHAVIORS
                                                .get(b.bhv as usize)
                                                .is_some_and(|(nm, _)| {
                                                    *nm == "bhvMerryGoRoundBigBoo"
                                                })
                                        {
                                            b.model = 0x54; // `MODEL_BOO` (`#29` `JEF-27`)
                                            b.scale = [3.0, 3.0, 3.0];
                                        }
                                    }
                                    out.music_override = Some(MusicTrack::for_level(LevelId::Bbh));
                                }
                            }
                        }
                    }
                }
                "bhvBookSwitch" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    let hit_book = atacando || (mario.vel.y > 4.0 && mario.pos.y < obj_pos.y);
                    if sc.action == 0 && dist_xz_sq < 145.0 * 145.0 && dy_abs < 160.0 && hit_book {
                        let expected = self.bbh_books_hit;
                        let order = pool.objects[idx].bparam2();
                        if order == expected {
                            sc.action = 1;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            self.bbh_books_hit = self.bbh_books_hit.saturating_add(1);
                            out.sfx = Some(SoundEffect::Coin);
                            if self.bbh_books_hit >= 3 {
                                open_bookshelf = true;
                            }
                        } else {
                            // Orden incorrecto (`flying_bookend_switch.inc.c:236`, `OEB-02`): reinicia los 3 libros.
                            self.bbh_books_hit = 0;
                            for b in &mut pool.objects {
                                if b.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(b.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvBookSwitch")
                                {
                                    b.state =
                                        ObjectState::Script(ejecutores::EstadoScript::default());
                                }
                            }
                            out.sfx = Some(SoundEffect::MenuBuzz);
                        }
                    }
                }
                "bhvMrI" => {
                    // `mr_i.inc.c:130-205` (`ES2-05`): guarda el rumbo previo de Mario en `move_pitch`
                    // (sin pisarlo antes de medir) y marea al ojo tras una vuelta completa en un sentido.
                    if dist_xz_sq < 460.0 * 460.0 && dy_abs < 220.0 {
                        let mut sc = script_of(&pool.objects[idx]);
                        let new_yaw = atan2s(-d.z, -d.x);
                        pool.objects[idx].face_angle.y = new_yaw;
                        if sc.action == 0 {
                            sc.action = 1;
                            sc.move_pitch = new_yaw;
                        }
                        let signed_delta = new_yaw.wrapping_sub(sc.move_pitch) >> 7;
                        sc.move_pitch = new_yaw;
                        sc.sub_timer = sc.sub_timer.saturating_add(signed_delta);
                        if sc.sub_timer.unsigned_abs() >= 512 {
                            let is_big = pool.objects[idx].bparam2() != 0;
                            let slot = if pool.objects[idx].bhv_params != 0 {
                                pool.objects[idx].bparam1()
                            } else {
                                5
                            };
                            pool.objects[idx].active = false;
                            pool.active_count = pool.active_count.saturating_sub(1);
                            if is_big {
                                let spos = if level == LevelId::Bbh {
                                    Vec3f::new(1_370.0, 2_000.0, -320.0)
                                } else {
                                    obj_pos + Vec3f::new(0.0, 160.0, 0.0)
                                };
                                spawn_star = Some((spos, slot));
                                out.sfx = Some(SoundEffect::Star);
                            } else {
                                for _ in 0..5 {
                                    let _ = pool.cola.pedir(
                                        obj_pos,
                                        super::BehaviorType::Coin,
                                        super::enemies::BOTIN_VEL_Y,
                                    );
                                }
                                out.sfx = Some(SoundEffect::Coin);
                            }
                        } else {
                            pool.objects[idx].state = ObjectState::Script(sc);
                        }
                    }
                }

                // 15. Dorrie (`bhvDorrie` en `HMC`) y ascensor direccional (`bhvControllablePlatform`).
                "bhvDorrie" => {
                    let rel_y = mario.pos.y - obj_pos.y;
                    if dist_xz_sq < 420.0 * 420.0 && (-40.0..=520.0).contains(&rel_y) {
                        let mut sc = script_of(&pool.objects[idx]);
                        sc.move_pitch = mario.face_angle.0 .0;
                        let fwd_dist = -d.x * sins(pool.objects[idx].move_yaw)
                            - d.z * coss(pool.objects[idx].move_yaw);
                        if ground_pound && fwd_dist < 320.0 && sc.action != 2 {
                            sc.action = 2;
                            sc.prev_action = 2;
                            sc.timer = 0;
                            out.sfx = Some(SoundEffect::DoorOpen);
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                    }
                }
                "bhvControllablePlatformSub" => {
                    let en_suelo = (mario.action & actions::ACT_FLAG_AIR) == 0;
                    let rel_y = mario.pos.y - obj_pos.y;
                    if en_suelo && dist_xz_sq < 95.0 * 95.0 && (-25.0..=80.0).contains(&rel_y) {
                        let p_idx = (pool.objects[idx].bhv_params & 0xFFFF) as usize;
                        let bp = pool.objects[idx].bparam2();
                        if p_idx < MAX_OBJECTS
                            && pool.objects[p_idx].active
                            && (1..=4).contains(&bp)
                        {
                            let mut p_sc = script_of(&pool.objects[p_idx]);
                            if p_sc.action != bp && p_sc.action != 5 {
                                p_sc.action = bp;
                                pool.objects[p_idx].state = ObjectState::Script(p_sc);
                                out.sfx = Some(SoundEffect::DoorOpen);
                            }
                        }
                    }
                }

                // 16. Klepto el cóndor (`SSL` #1 + robo/devolución de gorra) y 4 pilares de la pirámide.
                "bhvKlepto" => {
                    if dist_xz_sq < 190.0 * 190.0 && dy_abs < 200.0 {
                        let holds_star = pool.objects[idx].bparam2() != 0;
                        if atacando {
                            if holds_star {
                                let slot = pool.objects[idx].bparam1();
                                pool.objects[idx].behavior_param = 0;
                                pool.objects[idx].bhv_params = 0;
                                spawn_star = Some((obj_pos, slot));
                                out.sfx = Some(SoundEffect::Star);
                            } else if !mario.cap_on_head {
                                mario.cap_on_head = true;
                                out.clear_save_flags |= SAVE_FLAG_CAP_ON_KLEPTO;
                                out.sfx = Some(SoundEffect::PowerUp);
                            }
                        } else if mario.cap_on_head && !holds_star {
                            mario.cap_on_head = false;
                            out.set_save_flags |= SAVE_FLAG_CAP_ON_KLEPTO;
                            out.sfx = Some(SoundEffect::MarioMammaMia);
                        }
                    }
                }
                "bhvPyramidPillarTouchDetector" => {
                    if dist_xz_sq < 220.0 * 220.0 && dy_abs < 220.0 {
                        let bit = 1_u8 << (pool.objects[idx].bparam2() & 3);
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        if (self.ssl_pillars_mask & bit) == 0 {
                            self.ssl_pillars_mask |= bit;
                            out.sfx = Some(SoundEffect::Coin);
                            if self.ssl_pillars_mask == 0x0F {
                                explode_pyramid_top = true;
                            }
                        }
                    }
                }

                // 17. Viento helado del Gran Muñeco de Nieve (`SL`): vuela la gorra si no hay pingüino.
                "bhvSLSnowmanWind" => {
                    if dist_xz_sq < 520.0 * 520.0 && dy_abs < 260.0 && !shielded_by_penguin {
                        mario.forward_vel = -34.0;
                        mario.vel.y = 22.0;
                        if mario.cap_on_head {
                            mario.cap_on_head = false;
                            out.set_save_flags |= SAVE_FLAG_CAP_ON_MR_BLIZZARD;
                        }
                        mario.set_action(act_cat::ACT_GETTING_BLOWN);
                        out.sfx = Some(SoundEffect::MarioOof);
                    }
                }

                // 18. Ukiki el mono (`TTM` #2 jaula de estrella y ladrón de gorra), puzle de Bowser en `LLL` y Heave-Ho / Chuckya.
                "bhvLLLBowserPuzzle" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action < 2 && dist_xz_sq < 1_000.0 * 1_000.0 {
                        let completed = pool.objects.iter().any(|o| {
                            o.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvLLLBowserPuzzlePiece")
                                && matches!(o.state, ObjectState::Script(s) if (s.sub_timer & 3) == 3)
                        });
                        if completed {
                            sc.action = 2;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            pool.objects[idx].suelta_botin(&mut pool.cola, 5);
                            out.sfx = Some(SoundEffect::Coin);
                        }
                    }
                }
                "bhvUkiki" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if pool.objects[idx].behavior_param == 0 {
                        if sc.action == 2 {
                            // Ukiki liberado corre hacia `bhvUkikiCage` (`ukiki.inc.c` + `ukiki_cage.inc.c`).
                            let mut cage_target = None;
                            for (ci, co) in pool.objects.iter().enumerate() {
                                if co.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(co.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvUkikiCage")
                                {
                                    cage_target = Some((ci, co.pos));
                                    break;
                                }
                            }
                            if let Some((ci, cpos)) = cage_target {
                                let cd = cpos - obj_pos;
                                let cdist = libm::sqrtf(cd.x * cd.x + cd.z * cd.z);
                                if cdist <= 160.0 {
                                    pool.objects[idx].active = false;
                                    pool.active_count = pool.active_count.saturating_sub(1);
                                    let mut csc = script_of(&pool.objects[ci]);
                                    if csc.action == 0 {
                                        csc.action = 1;
                                        csc.prev_action = 1;
                                        csc.timer = 0;
                                        pool.objects[ci].state = ObjectState::Script(csc);
                                    }
                                } else {
                                    let cyaw = atan2s(cd.z, cd.x);
                                    pool.objects[idx].move_yaw = cyaw;
                                    pool.objects[idx].face_angle.y = cyaw;
                                    pool.objects[idx].pos.x += sins(cyaw) * 18.0;
                                    pool.objects[idx].pos.z += coss(cyaw) * 18.0;
                                    pool.objects[idx].pos.y +=
                                        (cpos.y - pool.objects[idx].pos.y).clamp(-16.0, 16.0);
                                }
                            } else {
                                pool.objects[idx].active = false;
                                pool.active_count = pool.active_count.saturating_sub(1);
                                spawn_star = Some((Vec3f::new(2_500.0, -1_200.0, 1_300.0), 1));
                                out.sfx = Some(SoundEffect::Star);
                            }
                        } else if dist_xz_sq < 150.0 * 150.0 && dy_abs < 150.0 {
                            sc.action = 2;
                            sc.prev_action = 2;
                            sc.timer = 0;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            out.opened_dialog = Some(80);
                            out.sfx = Some(SoundEffect::MarioYahoo);
                        }
                    } else if dist_xz_sq < 150.0 * 150.0 && dy_abs < 150.0 {
                        if !mario.cap_on_head && input.just_pressed(buttons::B) {
                            mario.cap_on_head = true;
                            out.clear_save_flags |= SAVE_FLAG_CAP_ON_UKIKI;
                            out.sfx = Some(SoundEffect::PowerUp);
                        } else if mario.cap_on_head {
                            mario.cap_on_head = false;
                            out.set_save_flags |= SAVE_FLAG_CAP_ON_UKIKI;
                            out.sfx = Some(SoundEffect::MarioOof);
                        }
                    }
                }
                "bhvUkikiCage" => {
                    let sc = script_of(&pool.objects[idx]);
                    if sc.action == 3 {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        // `ukiki_cage.inc.c:39`: `spawn_default_star(2500.0f, -1200.0f, 1300.0f)`.
                        spawn_star = Some((Vec3f::new(2_500.0, -1_200.0, 1_300.0), 1));
                        out.sfx = Some(SoundEffect::Star);
                    }
                }
                "bhvHeaveHo" => {
                    if dist_xz_sq < 145.0 * 145.0 && dy_abs < 120.0 {
                        mario.vel.y = 66.0;
                        mario.forward_vel = 22.0;
                        mario.set_action(act_cat::ACT_THROWN_FORWARD);
                        out.sfx = Some(SoundEffect::MarioYahoo);
                    }
                }
                "bhvChuckya" => {
                    if dist_xz_sq < 155.0 * 155.0 && dy_abs < 150.0 {
                        if atacando {
                            pool.objects[idx].active = false;
                            pool.active_count = pool.active_count.saturating_sub(1);
                            mario.num_coins = mario.num_coins.saturating_add(5);
                            out.sfx = Some(SoundEffect::Coin);
                        } else {
                            mario.vel.y = 42.0;
                            mario.forward_vel = -32.0;
                            mario.set_action(act_cat::ACT_THROWN_BACKWARD);
                            out.sfx = Some(SoundEffect::MarioOof);
                        }
                    }
                }

                // 19. Secretos `bhvHiddenStarTrigger` (`THI`, `WDW`, `SSL`), cajas empujables (`ES3-06`) e interruptores morados (`CAJ-06`).
                "bhvPushableMetalBox" => {
                    if dist_xz_sq < 220.0 * 220.0
                        && dy_abs < 190.0
                        && mario.forward_vel > 1.0
                        && (mario.action & actions::ACT_FLAG_AIR) == 0
                    {
                        let (sx, sz) = if d.x.abs() > d.z.abs() {
                            (if d.x >= 0.0 { 4.0 } else { -4.0 }, 0.0)
                        } else {
                            (0.0, if d.z >= 0.0 { 4.0 } else { -4.0 })
                        };
                        pool.objects[idx].pos.x += sx;
                        pool.objects[idx].pos.z += sz;
                    }
                }
                "bhvFloorSwitchHiddenObjects"
                | "bhvFloorSwitchGrills"
                | "bhvFloorSwitchAnimatesObject" => {
                    let en_suelo = (mario.action & actions::ACT_FLAG_AIR) == 0;
                    let rel_y = mario.pos.y - obj_pos.y;
                    let pisado =
                        en_suelo && dist_xz_sq < 130.0 * 130.0 && (-30.0..=150.0).contains(&rel_y);
                    let mut sc = script_of(&pool.objects[idx]);
                    if bhv_name == "bhvFloorSwitchAnimatesObject" {
                        // `animated_floor_switch.inc.c:1-60` (`CAJ-06`): al pisarlo arranca una
                        // cuenta atrás de `[250, 200, 200]` fotogramas que sigue contando al bajarse,
                        // avanzando `f8` `0..=9` (`stage = (f8 / 2)` en `0..=4`) sobre `D_80331A54`.
                        // El tiempo lo dice la escalera, no el interruptor.
                        let dur: u16 = if pool.objects.iter().any(|e| {
                            e.active
                                && e.bparam2() == 0
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(e.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvAnimatesOnFloorSwitchPress")
                        }) {
                            250
                        } else {
                            200
                        };
                        if pisado && sc.action == 0 {
                            sc.action = 1;
                            sc.timer = 1;
                            out.sfx = Some(SoundEffect::DoorOpen);
                        }
                        if sc.action == 1 {
                            pool.objects[idx].scale = [1.0, 0.2, 1.0];
                            sc.sub_timer = (sc.sub_timer + 1).min(9);
                            if pisado {
                                // La cuenta empieza cuando Mario se baja.
                                sc.timer = 0;
                            }
                            if sc.timer >= dur {
                                sc.action = 0;
                                sc.timer = 0;
                            }
                        } else {
                            pool.objects[idx].scale = [1.0, 1.0, 1.0];
                            sc.sub_timer = (sc.sub_timer - 1).max(0);
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                        let stage = ((sc.sub_timer / 2).clamp(0, 4)) as u8;
                        for ao in &mut pool.objects {
                            if ao.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(ao.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvAnimatesOnFloorSwitchPress")
                            {
                                ao.anim_state = stage;
                                ao.model = if ao.bparam2() == 1 {
                                    [0x3F, 0x3E, 0x3D, 0x3C, 0x3B][usize::from(stage)]
                                } else {
                                    [0x45, 0x44, 0x43, 0x42, 0x41][usize::from(stage)]
                                };
                            }
                        }
                    } else if bhv_name == "bhvFloorSwitchHiddenObjects" {
                        // `#37` `VNB-25` & `CAJ-06`: temporizador propio de `400` cuadros por
                        // interruptor (se agota aunque Mario siga encima) y activa solo los
                        // `bhvHiddenObject` cuyo interruptor más cercano sea `idx`, con modelo
                        // `0x81` (`MODEL_BREAKABLE_BOX`) o `0x39` (`MODEL_WDW_HIDDEN_PLATFORM`).
                        let is_nearest_switch = |hpos: Vec3f, pool_ref: &[super::GameObject]| {
                            let my_d = (hpos - obj_pos).length_squared();
                            for (si, so) in pool_ref.iter().enumerate() {
                                if si != idx
                                    && so.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(so.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvFloorSwitchHiddenObjects")
                                    && (hpos - so.pos).length_squared() < my_d
                                {
                                    return false;
                                }
                            }
                            true
                        };

                        if sc.action == 0 && pisado {
                            sc.action = 1;
                            sc.timer = 1;
                            pool.objects[idx].scale = [1.0, 0.2, 1.0];
                            pool.objects[idx].state = ObjectState::Script(sc);
                            out.sfx = Some(SoundEffect::DoorOpen);
                            for hi in 0..MAX_OBJECTS {
                                if !pool.objects[hi].active {
                                    continue;
                                }
                                let is_ho = rm64_assets::behaviors::BEHAVIORS
                                    .get(pool.objects[hi].bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvHiddenObject");
                                if is_ho && is_nearest_switch(pool.objects[hi].pos, &pool.objects) {
                                    let mut hsc = script_of(&pool.objects[hi]);
                                    hsc.action = 1;
                                    pool.objects[hi].state = ObjectState::Script(hsc);
                                    pool.objects[hi].model = if pool.objects[hi].bparam2() == 0 {
                                        0x81
                                    } else {
                                        0x39
                                    };
                                    pool.objects[hi].anim_state = 0;
                                }
                            }
                        } else if sc.action == 1 && sc.timer >= 400 {
                            sc.action = 2;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            for hi in 0..MAX_OBJECTS {
                                if !pool.objects[hi].active {
                                    continue;
                                }
                                let is_ho = rm64_assets::behaviors::BEHAVIORS
                                    .get(pool.objects[hi].bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvHiddenObject");
                                if is_ho && is_nearest_switch(pool.objects[hi].pos, &pool.objects) {
                                    pool.objects[hi].model = modelos::NONE;
                                    pool.objects[hi].anim_state = 0xFF;
                                    pool.objects[hi].state =
                                        ObjectState::Script(ejecutores::EstadoScript::default());
                                }
                            }
                        } else if sc.action == 2 && !pisado {
                            pool.objects[idx].scale = [1.0, 1.0, 1.0];
                            pool.objects[idx].state =
                                ObjectState::Script(ejecutores::EstadoScript::default());
                        }
                    } else if pisado && sc.action == 0 {
                        sc.action = 1;
                        pool.objects[idx].scale = [1.0, 0.2, 1.0];
                        pool.objects[idx].state = ObjectState::Script(sc);
                        out.sfx = Some(SoundEffect::DoorOpen);
                        for gr in &mut pool.objects {
                            if gr.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(gr.bhv as usize)
                                    .is_some_and(|(nm, _)| {
                                        matches!(*nm, "bhvOpenableCageDoor" | "bhvOpenableGrill")
                                    })
                            {
                                gr.face_angle.y = gr.home_yaw_open();
                                gr.anim_state = 0xFF;
                            }
                        }
                    }
                }
                "bhvHiddenStarTrigger" => {
                    if dist_xz_sq < 175.0 * 175.0 && dy_abs < 340.0 {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        self.thi_secrets_mask = self.thi_secrets_mask.saturating_add(1);
                        self.floating_number = Some((
                            self.thi_secrets_mask,
                            45,
                            mario.pos + Vec3f::new(0.0, 140.0, 0.0),
                        ));
                        out.sfx = Some(SoundEffect::RedCoin);
                        for hs in &mut pool.objects {
                            if hs.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(hs.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvHiddenStar")
                            {
                                let mut hsc = script_of(hs);
                                hsc.sub_timer = i16::from(self.thi_secrets_mask);
                                hs.state = ObjectState::Script(hsc);
                            }
                        }
                        if self.thi_secrets_mask == 5 {
                            let mut anchor = None;
                            for hs in &pool.objects {
                                if hs.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(hs.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvHiddenStar")
                                {
                                    let s = if hs.bhv_params != 0 {
                                        hs.bparam1()
                                    } else if level == LevelId::Wdw {
                                        2
                                    } else if level == LevelId::Ssl {
                                        5
                                    } else {
                                        3
                                    };
                                    anchor = Some((hs.pos, s));
                                    break;
                                }
                            }
                            let (spos, slot) = anchor.unwrap_or_else(|| {
                                if level == LevelId::Wdw {
                                    (Vec3f::new(3_360.0, 1_580.0, 2_660.0), 2)
                                } else {
                                    (mario.pos + Vec3f::new(0.0, 220.0, 0.0), 3)
                                }
                            });
                            spawn_star = Some((spos, slot));
                            out.sfx = Some(SoundEffect::Star);
                        }
                    }
                }
                "bhvTHITinyIslandTop" | "bhvThiTinyIslandTop" => {
                    // `bhv_thi_tiny_island_top_loop` (`thi_top.inc.c:29-56`, `AGU-04` / `PLB-02`).
                    let mut sc = script_of(&pool.objects[idx]);
                    if level_state.thi_water_drained {
                        level_state.set_water_box_height(2, 700);
                        pool.objects[idx].model = modelos::NONE;
                        pool.objects[idx].anim_state = 0xFF;
                    } else if sc.action == 0 {
                        if dist_xz_sq + d.y * d.y < 500.0 * 500.0
                            && mario.action == act_cat::ACT_GROUND_POUND_LAND
                        {
                            sc.action = 1;
                            sc.timer = 0;
                            pool.objects[idx].model = modelos::NONE;
                            pool.objects[idx].anim_state = 0xFF;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            out.sfx = Some(SoundEffect::DoorOpen);
                        }
                    } else if sc.action == 1 {
                        if sc.timer < 50 {
                            if let Some(cur) = level_state.water_box_height(2) {
                                level_state.set_water_box_height(2, cur - 1);
                            }
                            sc.timer += 1;
                        } else {
                            level_state.thi_water_drained = true;
                            sc.action = 2;
                            out.sfx = Some(SoundEffect::PowerUp);
                        }
                        pool.objects[idx].state = ObjectState::Script(sc);
                        mario.water_level = level_state.find_water_level(mario.pos.x, mario.pos.z);
                    }
                }
                "bhvTHIHugeIslandTop" => {
                    // `bhv_thi_huge_island_top_loop` (`thi_top.inc.c:18-27`): cuando la isla pequeña
                    // vació el agua, quita la tapa y su colisión para dejar caer a Mario a la cueva
                    // de Wiggler (`SURFACE_WARP 0x32` -> Área 3, nodo `0x0B`).
                    if level_state.thi_water_drained {
                        level_state.set_water_box_height(2, 3_000);
                        pool.objects[idx].model = modelos::NONE;
                        pool.objects[idx].anim_state = 0xFF;
                    }
                }

                // 20. Rejilla del cañón exterior (`bhvHiddenAt120Stars`) y Yoshi en el tejado (`(0, 3174, -5625)`).
                "bhvHiddenAt120Stars" => {
                    if save.total_stars() >= 120 {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                    }
                }
                "bhvYoshi" => {
                    if save.total_stars() < 120 {
                        pool.objects[idx].model = modelos::NONE;
                    } else {
                        pool.objects[idx].model = 0x55;
                        if dist_xz_sq < 185.0 * 185.0
                            && dy_abs < 170.0
                            && input.just_pressed(buttons::B | buttons::A)
                        {
                            let yaw_to_yoshi = atan2s(d.z, d.x);
                            mario.face_angle.0 = rm64_math::Angle(yaw_to_yoshi);
                            mario.forward_vel = 0.0;
                            mario.vel = Vec3f::ZERO;
                            mario.dialog_id = 161;
                            mario.set_action(act_cat::ACT_READING_NPC_DIALOG);
                            pool.objects[idx].face_angle.y =
                                yaw_to_yoshi.wrapping_add(-0x8000_i32 as i16);
                            mario.num_lives = 100;
                            mario.special_triple_jump = true;
                            out.opened_dialog = Some(161);
                            out.sfx = Some(SoundEffect::OneUp);
                        }
                    }
                }

                _ => {}
            }
        }

        if break_chomp_gate {
            for o in &mut pool.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvChainChompGate", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    let gpos = o.pos;
                    o.active = false;
                    pool.active_count = pool.active_count.saturating_sub(1);
                    spawn_star = Some((gpos + Vec3f::new(0.0, 180.0, 0.0), 5));
                    out.sfx = Some(SoundEffect::Star);
                    break;
                }
            }
        }

        if open_bookshelf {
            for o in &mut pool.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvHauntedBookshelf", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    o.pos.x += 260.0;
                    o.anim_state = 0xFF;
                    // `OEB-02`: la estrella #3 (`(-2030, 1350, 1940)`) ya está colocada tras la librería.
                    out.sfx = Some(SoundEffect::Star);
                    break;
                }
            }
        }

        if explode_pyramid_top {
            for o in &mut pool.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvPyramidTop", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    o.active = false;
                    pool.active_count = pool.active_count.saturating_sub(1);
                    out.sfx = Some(SoundEffect::CannonFire);
                    break;
                }
            }
        }

        if reset_chests {
            for o in &mut pool.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvTreasureChestBottom", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    o.state = ObjectState::Script(ejecutores::EstadoScript {
                        action: 2, // espera alejarse > 500 u antes de rearmar (`PAR-03`)
                        ..ejecutores::EstadoScript::default()
                    });
                }
            }
        }

        if let Some((pos, slot)) = spawn_star {
            let _ = pool.spawn_power_star(pos, slot);
        }
        pool.drena_cola();

        let _ = Angle::ZERO;
        out
    }
}

trait CageOpenYaw {
    fn home_yaw_open(&self) -> i16;
}

impl CageOpenYaw for super::GameObject {
    fn home_yaw_open(&self) -> i16 {
        let dir = if (self.bparam2() & 1) == 0 {
            -0x4000_i16
        } else {
            0x4000_i16
        };
        self.move_yaw.wrapping_add(dir)
    }
}

fn script_of(obj: &super::GameObject) -> ejecutores::EstadoScript {
    match obj.state {
        ObjectState::Script(s) => s,
        _ => ejecutores::EstadoScript::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::BehaviorType;
    use super::*;

    #[test]
    fn quest_tracker_drena_foso_y_cronometra_pss_bajo_21_segundos() {
        let mut save = SaveFile::new();
        save.flags |= SAVE_FLAG_MOAT_DRAINED;

        let mut lvl = crate::level::ActiveLevel::new(LevelId::CastleGrounds);
        lvl.enter_area(LevelId::CastleGrounds, 1);
        lvl.apply_save_environment(&save);
        if lvl.water_box_count >= 2 {
            assert_eq!(lvl.water_box_height(0), Some(-800));
            assert_eq!(lvl.water_box_height(1), Some(-800));
        }

        let mut qt = QuestTracker::const_new();
        lvl.enter_area(LevelId::Pss, 1);
        qt.reset_for_area(LevelId::Pss, 1, &save);
        assert!(
            !qt.race_active && qt.stopwatch_frames.is_none(),
            "el cronómetro de PSS no arranca antes de pisar 0x33"
        );

        let mut mario = MarioState::new(Vec3f::new(0.0, 6_000.0, 0.0));
        let mut pool = ObjectPool::new();
        mario.pss_timer_event = 1; // pisa 0x33
        let _ = qt.step_quests(
            &mut lvl,
            1,
            &mut mario,
            &ControllerState::NEUTRAL,
            &save,
            &mut pool,
        );
        assert!(qt.race_active);
        assert_eq!(qt.stopwatch_frames, Some(1));

        mario.pss_timer_event = 2; // pisa 0x34 en < 630 frames
        let _ = qt.step_quests(
            &mut lvl,
            100,
            &mut mario,
            &ControllerState::NEUTRAL,
            &save,
            &mut pool,
        );
        assert!(!qt.race_active);
        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Star)
                .count(),
            1,
            "terminar PSS en < 630 frames debe generar la segunda estrella secreta"
        );
    }

    #[test]
    fn yoshi_120_estrellas_otorga_100_vidas_y_triple_salto_especial() {
        let mut save = SaveFile::new();
        for c in 0..15 {
            save.set_star_flags(c, 0x7F); // 15 * 7 = 105 estrellas de cursos principales
        }
        for c in 15..24 {
            save.collect_star(c, 0); // 9 cursos secretos (Bowser 1..3, PSS #1, CotMC, TotWC, VCutM, WMotR, SA)
        }
        save.collect_star(18, 1); // + 1 (PSS #2 < 21.0 s) = 10 estrellas de cursos secretos -> 115
        for s in 0..5 {
            save.collect_castle_secret_star(s); // + 5 del Castillo (3 Toad + 2 MIPS) = 120 exactas (`PRU-03`)
        }
        assert_eq!(save.total_stars(), 120);

        let bhv_yoshi = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvYoshi", |(n, _)| n)
            .expect("bhvYoshi") as u16;
        let mut pool = ObjectPool::new();
        let _ = pool.spawn_del_nivel(Vec3f::ZERO, BehaviorType::Static, 0x55, 0, bhv_yoshi);

        let mut mario = MarioState::new(Vec3f::new(40.0, 0.0, 40.0));
        let mut mem = ControllerState::memoria();
        let press_b = mem.siguiente(0, 0, buttons::B);
        let mut qt = QuestTracker::const_new();
        let mut lvl = crate::level::ActiveLevel::new(LevelId::CastleGrounds);
        lvl.enter_area(LevelId::CastleGrounds, 1);
        let out = qt.step_quests(&mut lvl, 1, &mut mario, &press_b, &save, &mut pool);
        assert_eq!(mario.num_lives, 100);
        assert!(mario.special_triple_jump);
        assert_eq!(out.opened_dialog, Some(161));
    }

    #[test]
    fn poste_de_madera_distingue_chain_chomp_y_entrega_5_monedas_tras_3_vueltas() {
        let bhv_post = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvWoodenPost", |(n, _)| n)
            .expect("bhvWoodenPost") as u16;
        let bhv_gate = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvChainChompGate", |(n, _)| n)
            .expect("bhvChainChompGate") as u16;

        let mut pool = ObjectPool::new();
        // Poste lejano normal (`bhv_params = 0`) + poste hijo de Chain Chomp (`bhv_params = 1`) + verja.
        let far_post = pool
            .spawn_del_nivel(
                Vec3f::new(3_000.0, 0.0, 3_000.0),
                BehaviorType::MovingPlatform,
                0x6B,
                0,
                bhv_post,
            )
            .unwrap();
        let chomp_post = pool
            .spawn_del_nivel(
                Vec3f::new(0.0, 0.0, 0.0),
                BehaviorType::MovingPlatform,
                0x6B,
                0,
                bhv_post,
            )
            .unwrap();
        pool.get_mut(chomp_post).unwrap().bhv_params = 1;
        let gate_id = pool
            .spawn_del_nivel(
                Vec3f::new(200.0, 0.0, 0.0),
                BehaviorType::MovingPlatform,
                0x36,
                0,
                bhv_gate,
            )
            .unwrap();

        let save = SaveFile::new();
        let mut qt = QuestTracker::const_new();
        let mut lvl = crate::level::ActiveLevel::new(LevelId::Bob);
        lvl.enter_area(LevelId::Bob, 1);

        // 1) Dar 3,5 vueltas en < 200 cuadros alrededor del poste lejano suelta 5 monedas de botín.
        let mut mario = MarioState::new(Vec3f::new(3_150.0, 0.0, 3_000.0));
        for step_i in 0..72_i32 {
            let ang = ((step_i * 0x1000) as u16) as i16;
            mario.pos = Vec3f::new(
                3_000.0 + coss(ang) * 150.0,
                0.0,
                3_000.0 + sins(ang) * 150.0,
            );
            let _ = qt.step_quests(
                &mut lvl,
                step_i as u32,
                &mut mario,
                &ControllerState::NEUTRAL,
                &save,
                &mut pool,
            );
        }
        let loot_coins = pool
            .active_objects()
            .filter(|o| o.behavior == BehaviorType::Coin)
            .count();
        assert_eq!(
            loot_coins, 5,
            "3 vueltas alrededor del poste deben soltar 5 monedas"
        );

        // 2) Hundir 3 veces el poste lejano NO rompe la verja de Chain Chomp.
        mario.pos = Vec3f::new(3_000.0, 80.0, 3_000.0);
        for hit in 0..3 {
            for w in 0..15 {
                mario.set_action(actions::ACT_IDLE);
                let _ = qt.step_quests(
                    &mut lvl,
                    (100 + hit * 20 + w) as u32,
                    &mut mario,
                    &ControllerState::NEUTRAL,
                    &save,
                    &mut pool,
                );
            }
            mario.set_action(actions::ACT_GROUND_POUND);
            let _ = qt.step_quests(
                &mut lvl,
                (116 + hit * 20) as u32,
                &mut mario,
                &ControllerState::NEUTRAL,
                &save,
                &mut pool,
            );
        }
        assert!(
            pool.get(gate_id).unwrap().active && pool.get(far_post).unwrap().pos.y < -180.0,
            "un poste ajeno en BoB no debe abrir la verja de Chain Chomp"
        );

        // 3) Hundir 3 veces el poste de Chain Chomp SÍ rompe la verja y genera la Estrella #6.
        mario.pos = Vec3f::new(0.0, 80.0, 0.0);
        for hit in 0..3 {
            for w in 0..15 {
                mario.set_action(actions::ACT_IDLE);
                let _ = qt.step_quests(
                    &mut lvl,
                    (200 + hit * 20 + w) as u32,
                    &mut mario,
                    &ControllerState::NEUTRAL,
                    &save,
                    &mut pool,
                );
            }
            mario.set_action(actions::ACT_GROUND_POUND);
            let _ = qt.step_quests(
                &mut lvl,
                (216 + hit * 20) as u32,
                &mut mario,
                &ControllerState::NEUTRAL,
                &save,
                &mut pool,
            );
        }
        assert!(
            !pool.get(gate_id).unwrap().active,
            "la verja de Chain Chomp debe romperse"
        );
        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Star)
                .count(),
            1
        );
    }

    #[test]
    fn interruptor_azul_expira_a_los_240_cuadros_y_toad_mips_crean_estrella_fisica() {
        let bhv_sw = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvBlueCoinSwitch", |(n, _)| n)
            .expect("bhvBlueCoinSwitch") as u16;
        let bhv_bc = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvHiddenBlueCoin", |(n, _)| n)
            .expect("bhvHiddenBlueCoin") as u16;
        let bhv_toad = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvToadMessage", |(n, _)| n)
            .expect("bhvToadMessage") as u16;

        let mut pool = ObjectPool::new();
        let sw_id = pool
            .spawn_del_nivel(Vec3f::ZERO, BehaviorType::MovingPlatform, 0x8C, 0, bhv_sw)
            .unwrap();
        let bc_id = pool
            .spawn_del_nivel(
                Vec3f::new(500.0, 0.0, 0.0),
                BehaviorType::Static,
                modelos::NONE,
                0,
                bhv_bc,
            )
            .unwrap();
        let toad_lobby = pool
            .spawn_del_nivel_con_param(
                Vec3f::new(1_000.0, 0.0, 0.0),
                BehaviorType::Static,
                0xDD,
                0,
                bhv_toad,
                133,
            )
            .unwrap();
        let toad_12 = pool
            .spawn_del_nivel_con_param(
                Vec3f::new(1_500.0, 0.0, 0.0),
                BehaviorType::Static,
                0xDD,
                0,
                bhv_toad,
                82,
            )
            .unwrap();

        let mut save = SaveFile::new();
        for c in 0..12 {
            save.collect_star(c, 0);
        }
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_GROUND_POUND);
        let _ = pool.process_world_gameplay(
            &mut mario,
            &ControllerState::NEUTRAL,
            &save,
            LevelId::Hmc,
            0,
            false,
        );
        assert_eq!(pool.get(bc_id).unwrap().model, 0x76, "moneda azul revelada");

        let pisos: [crate::collision::Surface; 0] = [];
        let grid = crate::collision::SpatialCollisionGrid::new(&pisos);
        let mut rng = crate::objects::random::Rng::new(1);
        for _ in 0..242 {
            pool.step(&grid, Vec3f::new(9_000.0, 0.0, 0.0), &mut rng);
        }
        assert!(
            !pool.get(sw_id).unwrap().active && !pool.get(bc_id).unwrap().active,
            "el interruptor y las monedas azules ocultas deben desaparecer tras 240 cuadros"
        );

        // El Toad del vestíbulo (133) nunca da estrella; el de 12* (82) crea una estrella física y pasa a 154.
        let mut mem = ControllerState::memoria();
        let press_b = mem.siguiente(0, 0, buttons::B);
        mario.set_action(actions::ACT_IDLE);
        mario.pos = pool.get(toad_lobby).unwrap().pos + Vec3f::new(40.0, 0.0, 40.0);
        let ev_lobby = pool.process_world_gameplay(
            &mut mario,
            &press_b,
            &save,
            LevelId::CastleInside,
            0,
            false,
        );
        assert_eq!(ev_lobby.opened_dialog, Some(133));
        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Star)
                .count(),
            0
        );

        mario.pos = pool.get(toad_12).unwrap().pos + Vec3f::new(40.0, 0.0, 40.0);
        let ev_star = pool.process_world_gameplay(
            &mut mario,
            &press_b,
            &save,
            LevelId::CastleInside,
            0,
            false,
        );
        assert_eq!(ev_star.opened_dialog, Some(82));
        assert_eq!(pool.get(toad_12).unwrap().behavior_param, 154);
        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Star)
                .count(),
            1,
            "el Toad de 12 estrellas debe generar una bhvSpawnedStarNoLevelExit física"
        );
    }
}
