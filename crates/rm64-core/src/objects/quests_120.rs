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
    /// Si Mario lleva en brazos al bebé pingüino *Tuxie* (`CCM` #2).
    pub carrying_tuxie: bool,
    /// Índice `1..=4` del siguiente cofre del tesoro esperado (`JRB`/`DDD`/`THI`).
    pub next_chest_order: u8,
    /// Anillos de agua consecutivos atravesados (`DDD` #4 / *Jet Stream*, `0..=5`).
    pub water_rings: u8,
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
    /// Si ya apareció la estrella de meta del tobogán de `Cool, Cool Mountain` Área 2 (`GUA-03`).
    pub ccm_slide_star_spawned: bool,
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
            carrying_tuxie: false,
            next_chest_order: 1,
            water_rings: 0,
            bbh_boos_hunted: 0,
            bbh_mgr_boos: 0,
            bbh_books_hit: 0,
            ssl_pillars_mask: 0,
            thi_secrets_mask: 0,
            moat_pillars_pounded: 0,
            ccm_slide_star_spawned: false,
            hidden_boxes_timer: 0,
            floating_number: None,
        }
    }

    /// Reinicia contadores locales al entrar en una nueva área.
    ///
    /// En `PSS` el cronómetro **no** arranca al cargar el nivel, sino al pisar la banda de salida
    /// `SURFACE_TIMER_START` (`0x33`, `HUD-01`); y en `CCM` Área 2 no se muestra cronómetro HUD.
    pub fn reset_for_area(&mut self, level: LevelId, area: u8, _save: &SaveFile) {
        let keep_ttc = self.ttc_speed;
        *self = Self::const_new();
        self.ttc_speed = keep_ttc;
        if level == LevelId::Ccm && area == 2 {
            self.race_active = true;
        }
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

        // Actualizar nivel de agua en vivo en Wet-Dry World (`wdw_water_level.inc.c:4-72`, `AGU-01`)
        // y vaciado del barco hundido de Jolly Roger Bay Área 2 (`treasure_chest.inc.c:121-145`, `AGU-11`).
        if level == LevelId::Wdw && area == 1 {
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

        // Con 120 estrellas en `CastleGrounds`, garantizar la presencia de `bhvYoshi` en su
        // coordenada exacta del tejado (`(0, 3174, -5625)`, `levels/castle_grounds/script.c:87`)
        // incluso cuando se ejecuta en CI sin `assets.bin`.
        if level == LevelId::CastleGrounds && area == 1 && save.total_stars() >= 120 {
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

        // Estrella #1 de `Cool, Cool Mountain` (`CCM` Área 2, `spawn_star_exit.inc.c:8`, `GUA-03`):
        // llegar a la cabaña inferior del tobogán (`x < -5300, y < -4200`) hace aparecer la estrella `0`.
        if level == LevelId::Ccm
            && area == 2
            && !self.ccm_slide_star_spawned
            && mario.pos.x < -5_300.0
            && mario.pos.y < -4_200.0
        {
            self.ccm_slide_star_spawned = true;
            let _ = pool.spawn_power_star(Vec3f::new(-5_383.0, -4_607.0, -6_274.0), 0);
            out.sfx = Some(SoundEffect::Star);
        }

        // Cuenta atrás de `400` fotogramas del interruptor morado de cajas ocultas (`CAJ-06`).
        if self.hidden_boxes_timer > 0 {
            self.hidden_boxes_timer -= 1;
            if self.hidden_boxes_timer == 0 {
                for o in &mut pool.objects {
                    if !o.active {
                        continue;
                    }
                    match rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .map(|(nm, _)| *nm)
                    {
                        Some("bhvHiddenObject") => {
                            o.model = modelos::NONE;
                            o.anim_state = 0xFF;
                        }
                        Some("bhvFloorSwitchHiddenObjects") => {
                            o.scale = [1.0, 1.0, 1.0];
                            o.state = ObjectState::Script(ejecutores::EstadoScript::default());
                        }
                        _ => {}
                    }
                }
            }
        }

        // Bandas de cronómetro de `The Princess's Secret Slide` (`0x33` START / `0x34` END, `HUD-01`).
        if level == LevelId::Pss && mario.pss_timer_event == 1 && self.stopwatch_frames.is_none() {
            self.stopwatch_frames = Some(0);
            self.race_active = true;
        }

        // Avance del cronómetro oficial `TIME 0'00"00` mientras una carrera o tobogán esté activo.
        if self.race_active {
            if let Some(t) = self.stopwatch_frames {
                self.stopwatch_frames = Some(t.saturating_add(1));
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
                    if (o.pos - mario.pos).length_squared() < 260.0 * 260.0 {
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
                // 1. Árboles y mástiles escalables (`bhvTree`, `bhvPoleGrabbing`, `bhvGiantPole`, `bhvDDDPole`).
                "bhvTree" | "bhvPoleGrabbing" | "bhvGiantPole" | "bhvDDDPole" => {
                    let en_aire = (mario.action & actions::ACT_FLAG_AIR) != 0;
                    if en_aire
                        && mario.action != act_cat::ACT_TOP_OF_POLE_JUMP
                        && mario.action != actions::ACT_WALL_KICK_AIR
                        && dist_xz_sq < 78.0 * 78.0
                        && mario.pos.y >= obj_pos.y - 20.0
                        && mario.pos.y <= obj_pos.y + 520.0
                    {
                        mario.pos.x = obj_pos.x;
                        mario.pos.z = obj_pos.z;
                        mario.set_action(act_cat::ACT_GRAB_POLE_FAST);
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
                    if dist_xz_sq < grab_range && dy_abs < 145.0 && !mario.riding_shell {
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
                                if sc.timer < 4 {
                                    pool.objects[idx].pos.y -= 20.0;
                                    sc.timer += 1;
                                } else {
                                    sc.action = 2;
                                    self.moat_pillars_pounded =
                                        self.moat_pillars_pounded.saturating_add(1);
                                    if self.moat_pillars_pounded >= 2 {
                                        sc.action = 4;
                                        sc.timer = 0;
                                        out.set_save_flags |= SAVE_FLAG_MOAT_DRAINED;
                                        out.sfx = Some(SoundEffect::PowerUp);
                                    }
                                }
                            }
                            2 | 3 => {
                                if self.moat_pillars_pounded >= 2 {
                                    sc.action = 4;
                                    sc.timer = 0;
                                }
                            }
                            4 => {
                                if sc.timer < 300 {
                                    for b in [0_usize, 2_usize] {
                                        if let Some(cur) = level_state.water_box_height(b) {
                                            level_state
                                                .set_water_box_height(b, (cur - 5).max(-2_450));
                                        }
                                    }
                                    sc.timer += 1;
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

                // 6. Poste de madera de Chain Chomp (`bhvWoodenPost` en `BoB` #6: 3 saltos bomba).
                "bhvWoodenPost" if level == LevelId::Bob => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action < 3
                        && sc.timer > 12
                        && dist_xz_sq < 130.0 * 130.0
                        && dy_abs < 220.0
                        && ground_pound
                    {
                        sc.action += 1;
                        sc.timer = 0;
                        pool.objects[idx].pos.y -= 55.0;
                        out.sfx = Some(SoundEffect::MarioLand);
                        if sc.action >= 3 {
                            break_chomp_gate = true;
                        }
                    }
                    sc.timer = sc.timer.saturating_add(1);
                    pool.objects[idx].state = ObjectState::Script(sc);
                }

                // 7. Muro rompible de Whomp's Fortress (`WF` #4 *Blast Away the Wall*).
                "bhvWfBreakableWallRight" => {
                    if dist_xz_sq < 240.0 * 240.0
                        && dy_abs < 260.0
                        && (mario.action == act_cat::ACT_SHOT_FROM_CANNON || atacando)
                    {
                        let spos = obj_pos + Vec3f::new(0.0, 120.0, 0.0);
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        spawn_star = Some((spos, 3));
                        out.sfx = Some(SoundEffect::Star);
                    }
                }

                // 8. Búho Hoot (`bhvHoot` en `WF` #5): eleva a Mario sobre la fortaleza.
                "bhvHoot" => {
                    if mario.action == act_cat::ACT_RIDING_HOOT {
                        let yaw = mario.intended_yaw.0;
                        pool.objects[idx].face_angle.y = yaw;
                        pool.objects[idx].pos.x += sins(yaw) * 14.0;
                        pool.objects[idx].pos.z += coss(yaw) * 14.0;
                        pool.objects[idx].pos.y = (pool.objects[idx].pos.y + 8.5).min(3_650.0);
                        mario.pos = pool.objects[idx].pos - Vec3f::new(0.0, 85.0, 0.0);
                    } else if dist_xz_sq < 140.0 * 140.0 && dy_abs < 180.0 && mario.vel.y != 0.0 {
                        mario.set_action(act_cat::ACT_RIDING_HOOT);
                        out.sfx = Some(SoundEffect::MarioYahoo);
                    }
                }

                // 9. Carrera contra Koopa the Quick (`bhvKoopa` + `bhvKoopaRaceEndpoint`, `BoB` #2 & `THI` #3).
                //    `MUS-18`: filtrar estrictamente `bparam2 in {2, 3}` (`KOOPA_THE_QUICK_*`) para
                //    que los Koopas pequeños normales (`bparam2 == 1`) nunca arranquen una carrera.
                "bhvKoopa"
                    if matches!(level, LevelId::Bob | LevelId::Thi)
                        && matches!(pool.objects[idx].bparam2(), 2 | 3) =>
                {
                    if !self.race_active
                        && dist_xz_sq < 220.0 * 220.0
                        && dy_abs < 180.0
                        && input.just_pressed(buttons::B | buttons::A)
                    {
                        self.race_active = true;
                        self.stopwatch_frames = Some(0);
                        out.music_override = Some(MusicTrack::RaceTheme);
                        out.opened_dialog = Some(if level == LevelId::Bob { 5 } else { 7 });
                    }
                }
                "bhvKoopaRaceEndpoint" => {
                    if self.race_active && dist_xz_sq < 260.0 * 260.0 && dy_abs < 240.0 {
                        self.race_active = false;
                        let limit = if level == LevelId::Bob { 2_700 } else { 1_350 };
                        if self.stopwatch_frames.unwrap_or(0) <= limit {
                            let slot = if level == LevelId::Bob { 1 } else { 2 };
                            spawn_star = Some((obj_pos + Vec3f::new(0.0, 180.0, 0.0), slot));
                            out.sfx = Some(SoundEffect::Star);
                        }
                    }
                }

                // 10. Carrera y entrega de pingüinos en Cool, Cool Mountain (`CCM` #2 y #3).
                "bhvPenguinRaceShortcutCheck" => {
                    if self.race_active && dist_xz_sq < 320.0 * 320.0 {
                        self.race_cheated = true;
                    }
                }
                "bhvPenguinRaceFinishLine" => {
                    if self.race_active && dist_xz_sq < 360.0 * 360.0 && dy_abs < 260.0 {
                        self.race_active = false;
                        if !self.race_cheated && self.stopwatch_frames.unwrap_or(9_999) <= 1_650 {
                            spawn_star = Some((obj_pos + Vec3f::new(0.0, 180.0, 0.0), 2));
                            out.sfx = Some(SoundEffect::Star);
                        } else {
                            out.opened_dialog = Some(56);
                        }
                    }
                }
                "bhvSmallPenguin" if level == LevelId::Ccm && area == 1 => {
                    if self.carrying_tuxie {
                        let yaw = mario.face_angle.0 .0;
                        pool.objects[idx].pos = Vec3f::new(
                            mario.pos.x + sins(yaw) * 65.0,
                            mario.pos.y + 42.0,
                            mario.pos.z + coss(yaw) * 65.0,
                        );
                        pool.objects[idx].face_angle.y = yaw;
                    } else if dist_xz_sq < 130.0 * 130.0
                        && dy_abs < 140.0
                        && input.just_pressed(buttons::B)
                    {
                        self.carrying_tuxie = true;
                        out.sfx = Some(SoundEffect::MarioJump);
                    }
                }
                "bhvTuxiesMother" => {
                    let holding_penguin = self.carrying_tuxie
                        || mario.held.is_some_and(|c| {
                            pool.objects
                                .get(c.id().0 as usize)
                                .filter(|o| o.active)
                                .and_then(|o| rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize))
                                .is_some_and(|(nm, _)| *nm == "bhvSmallPenguin")
                        })
                        || pool.objects.iter().any(|o| {
                            o.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvSmallPenguin")
                                && (o.pos - obj_pos).length_squared() < 220.0 * 220.0
                        });
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0
                        && holding_penguin
                        && dist_xz_sq < 260.0 * 260.0
                        && dy_abs < 200.0
                    {
                        self.carrying_tuxie = false;
                        mario.held = None;
                        sc.action = 1;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        spawn_star = Some((obj_pos + Vec3f::new(0.0, 200.0, 140.0), 1));
                        out.opened_dialog = Some(58);
                        out.sfx = Some(SoundEffect::Star);
                    }
                }

                // 11. Muñeco de nieve sin cabeza (`bhvSnowmansBottom` -> `bhvSnowmansHead`, `CCM` #5).
                "bhvSnowmansBottom" => {
                    if dist_xz_sq < 420.0 * 420.0 {
                        // Rueda cuesta abajo hacia la cabeza cuando Mario lo guía.
                        let mut head_pos = None;
                        for h in &pool.objects {
                            if h.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(h.bhv as usize)
                                    .is_some_and(|(n, _)| *n == "bhvSnowmansHead")
                            {
                                head_pos = Some(h.pos);
                                break;
                            }
                        }
                        if let Some(hp) = head_pos {
                            let dir = hp - obj_pos;
                            if dir.length_squared() < 260.0 * 260.0 {
                                pool.objects[idx].pos = hp - Vec3f::new(0.0, 120.0, 0.0);
                                let mut sc = script_of(&pool.objects[idx]);
                                if sc.action == 0 {
                                    sc.action = 1;
                                    pool.objects[idx].state = ObjectState::Script(sc);
                                    spawn_star = Some((hp + Vec3f::new(0.0, 240.0, 0.0), 4));
                                    out.sfx = Some(SoundEffect::Star);
                                }
                            } else {
                                let step = dir.normalize();
                                pool.objects[idx].pos =
                                    obj_pos + Vec3f::new(step.x * 9.0, step.y * 9.0, step.z * 9.0);
                            }
                        }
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
                                    // Cueva de `JRB` Área 1 -> estrella índice `2` en `(-1800,-2500,-1700)` tras 60 frames;
                                    // `DDD` Área 1 -> estrella índice `1`.
                                    let (slot, spos) = if level == LevelId::Jrb {
                                        (2, Vec3f::new(-1_800.0, -2_500.0, -1_700.0))
                                    } else {
                                        (1, obj_pos + Vec3f::new(0.0, 220.0, 0.0))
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

                // 13. Anillos acuáticos de la mantarraya (`DDD` #5 -> slot `4`) y Jet Stream (`DDD` #4 -> slot `3`).
                "bhvMantaRay" | "bhvJetStreamRingSpawner" => {
                    if dist_xz_sq < 240.0 * 240.0 && dy_abs < 240.0 && frame.is_multiple_of(24) {
                        self.water_rings = (self.water_rings + 1).min(5);
                        mario.heal_counter = mario.heal_counter.saturating_add(8);
                        self.floating_number = Some((
                            self.water_rings,
                            45,
                            mario.pos + Vec3f::new(0.0, 110.0, 0.0),
                        ));
                        out.sfx = Some(SoundEffect::RedCoin);
                        if self.water_rings == 5 {
                            self.water_rings = 6;
                            let b1 = pool.objects[idx].bparam1();
                            let slot = if pool.objects[idx].bhv_params != 0 {
                                b1
                            } else if bhv_name == "bhvMantaRay" {
                                4
                            } else {
                                3
                            };
                            let spos = if bhv_name == "bhvJetStreamRingSpawner" {
                                Vec3f::new(3_400.0, -3_200.0, -500.0)
                            } else {
                                obj_pos + Vec3f::new(0.0, 180.0, 0.0)
                            };
                            spawn_star = Some((spos, slot));
                            out.sfx = Some(SoundEffect::Star);
                        }
                    }
                }

                // 14. Big Boo's Haunt (`BBH`): caza de Boos (+5 monedas azules, `MON-15`), carrusel, 3 libros ordenados (`OEB-02`) y Mr. I (`ES2-05`).
                "bhvGhostHuntBoo" | "bhvMerryGoRoundBoo" | "bhvBoo" | "bhvBooWithCage" => {
                    if dist_xz_sq < 165.0 * 165.0 && dy_abs < 170.0 && atacando {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        out.sfx = Some(SoundEffect::MarioYahoo);
                        if bhv_name == "bhvBooWithCage" {
                            out.area_pipe_warp = Some((LevelId::Bbh, 1, 0x0A));
                        } else {
                            for _ in 0..5 {
                                let _ = pool.cola.pedir(
                                    obj_pos,
                                    super::BehaviorType::Coin,
                                    super::enemies::BOTIN_VEL_Y,
                                );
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
                                            b.model = 0x56;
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
                                if self.bbh_mgr_boos == 5 {
                                    let mut revealed = false;
                                    for b in &mut pool.objects {
                                        if b.active
                                            && rm64_assets::behaviors::BEHAVIORS
                                                .get(b.bhv as usize)
                                                .is_some_and(|(nm, _)| {
                                                    *nm == "bhvMerryGoRoundBigBoo"
                                                })
                                        {
                                            b.model = 0x56;
                                            b.scale = [3.0, 3.0, 3.0];
                                            revealed = true;
                                        }
                                    }
                                    if !revealed {
                                        spawn_star =
                                            Some((Vec3f::new(-1_600.0, -2_100.0, 205.0), 1));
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
                    if dist_xz_sq < 380.0 * 380.0 && mario.pos.y >= obj_pos.y + 120.0 {
                        // Mario guía a Dorrie con la dirección hacia la que mira.
                        pool.objects[idx].face_angle.y = mario.face_angle.0 .0;
                        pool.objects[idx].move_yaw = mario.face_angle.0 .0;
                        pool.objects[idx].pos.x += sins(mario.face_angle.0 .0) * 5.5;
                        pool.objects[idx].pos.z += coss(mario.face_angle.0 .0) * 5.5;
                        if ground_pound {
                            pool.objects[idx].face_angle.x = 0x1800;
                        }
                    }
                }
                "bhvControllablePlatform" => {
                    if dist_xz_sq < 320.0 * 320.0 && dy_abs < 140.0 {
                        let step_x = if d.x < -80.0 {
                            4.5
                        } else if d.x > 80.0 {
                            -4.5
                        } else {
                            0.0
                        };
                        let step_z = if d.z < -80.0 {
                            4.5
                        } else if d.z > 80.0 {
                            -4.5
                        } else {
                            0.0
                        };
                        pool.objects[idx].pos.x += step_x;
                        pool.objects[idx].pos.z += step_z;
                        mario.pos.x += step_x;
                        mario.pos.z += step_z;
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
                        let bit = 1_u8 << (idx & 3);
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

                // 18. Ukiki el mono (`TTM` #2 jaula de estrella y ladrón de gorra) + Heave-Ho / Chuckya.
                "bhvUkiki" => {
                    if dist_xz_sq < 150.0 * 150.0 && dy_abs < 150.0 {
                        if pool.objects[idx].behavior_param == 0 {
                            // Ukiki de la jaula corre a liberar la estrella #2 de TTM.
                            pool.objects[idx].active = false;
                            pool.active_count = pool.active_count.saturating_sub(1);
                            spawn_star = Some((obj_pos + Vec3f::new(0.0, 200.0, 0.0), 1));
                            out.sfx = Some(SoundEffect::Star);
                        } else if !mario.cap_on_head && input.just_pressed(buttons::B) {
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
                        let next_state = u8::from(pisado);
                        pool.objects[idx].scale = [1.0, if pisado { 0.2 } else { 1.0 }, 1.0];
                        for ao in &mut pool.objects {
                            if ao.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(ao.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvAnimatesOnFloorSwitchPress")
                            {
                                ao.anim_state = next_state;
                            }
                        }
                    } else if pisado && sc.action == 0 {
                        sc.action = 1;
                        pool.objects[idx].scale = [1.0, 0.2, 1.0];
                        pool.objects[idx].state = ObjectState::Script(sc);
                        out.sfx = Some(SoundEffect::DoorOpen);
                        if bhv_name == "bhvFloorSwitchHiddenObjects" {
                            self.hidden_boxes_timer = 400;
                            for ho in &mut pool.objects {
                                if ho.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(ho.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvHiddenObject")
                                {
                                    ho.model = if ho.bparam2() == 0 { 0x81 } else { 0x36 };
                                    ho.anim_state = 0;
                                }
                            }
                        } else {
                            for gr in &mut pool.objects {
                                if gr.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(gr.bhv as usize)
                                        .is_some_and(|(nm, _)| {
                                            matches!(
                                                *nm,
                                                "bhvOpenableCageDoor" | "bhvOpenableGrill"
                                            )
                                        })
                                {
                                    gr.face_angle.y = gr.home_yaw_open();
                                    gr.anim_state = 0xFF;
                                }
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
                            mario.num_lives = 100;
                            mario.special_triple_jump = true;
                            out.opened_dialog = Some(169);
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
        for c in 15..23 {
            save.collect_star(c, 0); // + 8 = 113
        }
        for s in 0..7 {
            save.collect_castle_secret_star(s); // + 7 = 120 estrellas!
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
        assert_eq!(out.opened_dialog, Some(169));
    }
}
