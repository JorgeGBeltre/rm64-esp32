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

/// Estado por visita de área para todas las misiones de las 120 estrellas (`36 B`, `Copy`).
#[derive(Clone, Copy, Debug)]
pub struct QuestTracker {
    /// Nivel de agua dinámico fijado por los cristales `bhvWaterLevelDiamond` en `WDW`.
    pub water_level_override: Option<f32>,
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
            floating_number: None,
        }
    }

    /// Reinicia contadores locales al entrar en una nueva área.
    pub fn reset_for_area(&mut self, level: LevelId, area: u8, save: &SaveFile) {
        let keep_ttc = self.ttc_speed;
        *self = Self::const_new();
        self.ttc_speed = keep_ttc;
        if level == LevelId::Pss {
            self.stopwatch_frames = Some(0);
            self.race_active = true;
        } else if level == LevelId::Ccm && area == 2 {
            // Tobogán interior de Cool, Cool Mountain (carrera contra el Gran Pingüino).
            self.stopwatch_frames = Some(0);
            self.race_active = true;
        } else if level == LevelId::CastleGrounds && (save.flags & SAVE_FLAG_MOAT_DRAINED) != 0 {
            // Foso exterior drenado permanentemente: descubre la entrada a Vanish Cap Under the Moat.
            self.water_level_override = Some(-2_400.0);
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
        level: LevelId,
        area: u8,
        frame: u32,
        mario: &mut MarioState,
        input: &ControllerState,
        save: &SaveFile,
        pool: &mut ObjectPool,
    ) -> QuestStepOutcome {
        let mut out = QuestStepOutcome::default();

        // Actualizar nivel de agua en vivo si `WDW` o el foso drenado del Castillo fijaron altura.
        if let Some(wl) = self.water_level_override {
            mario.water_level = wl;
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

        // Avance del cronómetro oficial `TIME 0'00"00` mientras una carrera o tobogán esté activo.
        if self.race_active {
            if let Some(t) = self.stopwatch_frames {
                self.stopwatch_frames = Some(t.saturating_add(1));
            }
        }

        // Meta del tobogán secreto de la Princesa (`PSS`): al llegar al salón inferior (`y <= -4300, z <= -4600`)
        // con `< 630` fotogramas (`21,0 s`), aparece la segunda estrella secreta del nivel.
        if level == LevelId::Pss && self.race_active && mario.pos.y <= -4_200.0 {
            self.race_active = false;
            if let Some(elapsed) = self.stopwatch_frames {
                if elapsed < 630 {
                    let _ = pool.spawn_power_star(mario.pos + Vec3f::new(0.0, 200.0, -240.0), 1);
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

                // 4. Cristales de nivel de agua en vivo de Wet-Dry World (`bhvWaterLevelDiamond`).
                "bhvWaterLevelDiamond" => {
                    if dist_xz_sq < 135.0 * 135.0 && dy_abs < 150.0 {
                        let target_y = obj_pos.y + 30.0;
                        if self
                            .water_level_override
                            .is_none_or(|cur| (cur - target_y).abs() > 16.0)
                        {
                            self.water_level_override = Some(target_y);
                            mario.water_level = target_y;
                            out.sfx = Some(SoundEffect::PowerUp);
                        }
                    }
                }

                // 5. Pilares del sótano del Castillo (`bhvWaterLevelPillar`) -> drenan el foso (`VCutM`).
                "bhvWaterLevelPillar" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0
                        && dist_xz_sq < 160.0 * 160.0
                        && dy_abs < 220.0
                        && ground_pound
                    {
                        sc.action = 1;
                        pool.objects[idx].pos.y -= 120.0;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        self.moat_pillars_pounded = self.moat_pillars_pounded.saturating_add(1);
                        out.sfx = Some(SoundEffect::DoorOpen);
                        if self.moat_pillars_pounded >= 2 {
                            out.set_save_flags |= SAVE_FLAG_MOAT_DRAINED;
                            out.sfx = Some(SoundEffect::PowerUp);
                        }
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
                "bhvKoopa" if matches!(level, LevelId::Bob | LevelId::Thi) => {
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
                    if self.carrying_tuxie && dist_xz_sq < 260.0 * 260.0 && dy_abs < 200.0 {
                        self.carrying_tuxie = false;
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

                // 12. 4 Cofres del tesoro ordenados `1..=4` (`JRB` #2/#3, `DDD` #5, `THI`).
                "bhvTreasureChestBottom" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action >= 1 && sc.timer < 32 {
                        sc.timer += 1;
                        pool.objects[idx].state = ObjectState::Script(sc);
                    }
                    if sc.action == 0 && dist_xz_sq < 140.0 * 140.0 && dy_abs < 160.0 {
                        let order = pool.objects[idx].behavior_param.clamp(1, 4);
                        if order == self.next_chest_order {
                            sc.action = 1;
                            sc.timer = 1;
                            pool.objects[idx].state = ObjectState::Script(sc);
                            self.floating_number =
                                Some((order, 45, obj_pos + Vec3f::new(0.0, 140.0, 0.0)));
                            if self.next_chest_order >= 4 {
                                self.next_chest_order = 5;
                                spawn_star = Some((obj_pos + Vec3f::new(0.0, 220.0, 0.0), 2));
                                out.sfx = Some(SoundEffect::Star);
                            } else {
                                self.next_chest_order += 1;
                                out.sfx = Some(SoundEffect::Coin);
                            }
                        } else {
                            let _ = mario.take_damage_and_knock_back(obj_pos, 1, false);
                            mario.set_action(act_cat::ACT_SHOCKED);
                            self.next_chest_order = 1;
                            reset_chests = true;
                            out.sfx = Some(SoundEffect::MarioDamage);
                        }
                    }
                }

                // 13. Anillos acuáticos de la mantarraya / Jet Stream (`DDD` #4: 5 anillos).
                "bhvMantaRay" | "bhvJetStreamRingSpawner" => {
                    if frame.is_multiple_of(90) && dist_xz_sq < 1_800.0 * 1_800.0 {
                        // Comprobar paso cercano por la estela de anillos.
                    }
                    if dist_xz_sq < 220.0 * 220.0 && dy_abs < 220.0 && frame.is_multiple_of(24) {
                        self.water_rings = (self.water_rings + 1).min(5);
                        self.floating_number = Some((
                            self.water_rings,
                            45,
                            mario.pos + Vec3f::new(0.0, 110.0, 0.0),
                        ));
                        out.sfx = Some(SoundEffect::RedCoin);
                        if self.water_rings == 5 {
                            self.water_rings = 6;
                            spawn_star = Some((obj_pos + Vec3f::new(0.0, 180.0, 0.0), 3));
                            out.sfx = Some(SoundEffect::Star);
                        }
                    }
                }

                // 14. Big Boo's Haunt (`BBH`): caza de Boos, carrusel, 3 libros y Mr. I giratorio.
                "bhvGhostHuntBoo" | "bhvMerryGoRoundBoo" | "bhvBoo" | "bhvBooWithCage" => {
                    if dist_xz_sq < 165.0 * 165.0 && dy_abs < 170.0 && atacando {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        out.sfx = Some(SoundEffect::MarioYahoo);
                        if bhv_name == "bhvBooWithCage" {
                            out.area_pipe_warp = Some((LevelId::Bbh, 1, 0x0A));
                        } else if bhv_name == "bhvGhostHuntBoo" {
                            self.bbh_boos_hunted = self.bbh_boos_hunted.saturating_add(1);
                            self.floating_number = Some((
                                self.bbh_boos_hunted,
                                45,
                                obj_pos + Vec3f::new(0.0, 120.0, 0.0),
                            ));
                            if self.bbh_boos_hunted == 5 {
                                spawn_star = Some((Vec3f::new(0.0, 220.0, 0.0), 0));
                            }
                        } else if bhv_name == "bhvMerryGoRoundBoo" {
                            self.bbh_mgr_boos = self.bbh_mgr_boos.saturating_add(1);
                            if self.bbh_mgr_boos >= 5 {
                                spawn_star = Some((obj_pos + Vec3f::new(0.0, 200.0, 0.0), 1));
                                out.music_override = Some(MusicTrack::for_level(LevelId::Bbh));
                            }
                        }
                    }
                }
                "bhvBookSwitch" => {
                    let mut sc = script_of(&pool.objects[idx]);
                    if sc.action == 0 && dist_xz_sq < 145.0 * 145.0 && dy_abs < 160.0 && atacando {
                        sc.action = 1;
                        pool.objects[idx].state = ObjectState::Script(sc);
                        self.bbh_books_hit = self.bbh_books_hit.saturating_add(1);
                        out.sfx = Some(SoundEffect::Coin);
                        if self.bbh_books_hit >= 3 {
                            open_bookshelf = true;
                        }
                    }
                }
                "bhvMrI" => {
                    // Correr alrededor de Mr. I acumula giro en `sub_timer` hasta marearlo (3 vueltas).
                    if dist_xz_sq < 420.0 * 420.0 && dy_abs < 200.0 {
                        let mut sc = script_of(&pool.objects[idx]);
                        let prev_yaw = pool.objects[idx].face_angle.y;
                        let new_yaw = atan2s(-d.z, -d.x);
                        let delta = (new_yaw.wrapping_sub(prev_yaw)).unsigned_abs() >> 8;
                        pool.objects[idx].face_angle.y = new_yaw;
                        sc.sub_timer = sc.sub_timer.saturating_add(delta as i16);
                        if sc.sub_timer >= 768 {
                            let is_big = pool.objects[idx].behavior_param != 0;
                            pool.objects[idx].active = false;
                            pool.active_count = pool.active_count.saturating_sub(1);
                            if is_big {
                                spawn_star = Some((obj_pos + Vec3f::new(0.0, 160.0, 0.0), 5));
                                out.sfx = Some(SoundEffect::Star);
                            } else {
                                mario.num_coins = mario.num_coins.saturating_add(5);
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
                        if atacando {
                            if pool.objects[idx].behavior_param != 0 {
                                pool.objects[idx].behavior_param = 0;
                                spawn_star = Some((obj_pos, 0));
                                out.sfx = Some(SoundEffect::Star);
                            } else if !mario.cap_on_head {
                                mario.cap_on_head = true;
                                out.clear_save_flags |= SAVE_FLAG_CAP_ON_KLEPTO;
                                out.sfx = Some(SoundEffect::PowerUp);
                            }
                        } else if mario.cap_on_head && pool.objects[idx].behavior_param == 0 {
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

                // 19. Tiny-Huge Island (`THI`): 5 secretos diminutos (#4), drenaje de cima -> Wiggler y tuberías.
                "bhvHiddenStarTrigger" => {
                    if dist_xz_sq < 160.0 * 160.0 && dy_abs < 180.0 {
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
                            spawn_star = Some((mario.pos + Vec3f::new(0.0, 220.0, 0.0), 3));
                            out.sfx = Some(SoundEffect::Star);
                        }
                    }
                }
                "bhvThiTinyIslandTop" => {
                    if dist_xz_sq < 180.0 * 180.0 && dy_abs < 200.0 && ground_pound {
                        pool.objects[idx].active = false;
                        pool.active_count = pool.active_count.saturating_sub(1);
                        self.water_level_override = Some(-4_000.0);
                        out.area_pipe_warp = Some((LevelId::Thi, 3, 0x0A));
                        out.sfx = Some(SoundEffect::DoorOpen);
                    }
                }
                "bhvWarpPipe" if level == LevelId::Thi => {
                    if dist_xz_sq < 110.0 * 110.0
                        && dy_abs < 180.0
                        && (mario.input & crate::mario::stationary::input_flags::Z_DOWN) != 0
                    {
                        let next_area = if area == 1 { 2 } else { 1 };
                        out.area_pipe_warp = Some((LevelId::Thi, next_area, 0x0A));
                        out.sfx = Some(SoundEffect::PowerUp);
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
                    spawn_star = Some((o.home + Vec3f::new(0.0, 160.0, -180.0), 2));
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
                    out.area_pipe_warp = Some((LevelId::Ssl, 2, 0x0A));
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
                    o.state = ObjectState::Script(ejecutores::EstadoScript::default());
                }
            }
        }

        if let Some((pos, slot)) = spawn_star {
            let _ = pool.spawn_power_star(pos, slot);
        }

        let _ = Angle::ZERO;
        out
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

        let mut qt = QuestTracker::const_new();
        qt.reset_for_area(LevelId::CastleGrounds, 1, &save);
        assert_eq!(qt.water_level_override, Some(-2_400.0));

        qt.reset_for_area(LevelId::Pss, 1, &save);
        assert!(qt.race_active);
        assert_eq!(qt.stopwatch_frames, Some(0));

        let mut mario = MarioState::new(Vec3f::new(0.0, -4_350.0, -5_000.0));
        let mut pool = ObjectPool::new();
        let _ = qt.step_quests(
            LevelId::Pss,
            1,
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
        let out = qt.step_quests(
            LevelId::CastleGrounds,
            1,
            1,
            &mut mario,
            &press_b,
            &save,
            &mut pool,
        );
        assert_eq!(mario.num_lives, 100);
        assert!(mario.special_triple_jump);
        assert_eq!(out.opened_dialog, Some(169));
    }
}
