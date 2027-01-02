//! Director unificado de flujo de consola N64 (`ConsolaN64`).
//!
//! Orquesta en una sola máquina de estados `no_std` (compartida idénticamente por `rm64_esp32`
//! en silicio ESP32-S3, `ver` en escritorio y la batería de integración `estrellas_120`):
//! 1. **Portada y Modo Atracción (`FrontScreen`)**: Logo 3D `"SUPER MARIO 64"` (`93` fotogramas) ->
//!    Cabeza 3D elástica de Mario Goddard (`REGULAR_FACE` táctil/analógica + `"SUPER MARIO 64"`) <->
//!    Reproducción de las 7 demos grabadas oficiales de N64.
//! 2. **Sala 3D `File Select` (`FileSelect3D`)**: Botones biselados 3D `MARIO A..D`, `SCORE`,
//!    `COPY`, `ERASE`, `SOUND (Stereo/Mono/Headset)` y cursor de guante blanco 3D.
//! 3. **Cinemática de Apertura (`IntroCutscene`)** para archivos nuevos (`!exists()`): Carta
//!    hablada de la Princesa Peach (`DIALOG_020` sobre pergamino con firma rosa) -> Sobrevuelo
//!    B-spline de Lakitu + su nube `bhvCloud` por `CastleGrounds` -> Aparición vertical de la
//!    tubería verde + salto de Mario + `DIALOG_033` y entrega continua a `ACT_IDLE`.
//! 4. **Juego Completo (`Gameplay`)**: Sala blanca 3D `Star Select` (`STAR 1..6` + estrella de 100
//!    monedas), evaluación esquelética en tiempo real de las 526 animaciones + `mario_misc.c`,
//!    ondulación 3D de cuadros, clima ambiental, HUD animado (`POWER`, cronómetro, insignia de
//!    cámara), pausa con acceso a los 25 niveles y *Game Over* (`DIZZY_FACE` + mosaicos en espiral).
//! 5. **Secuencia Final y Créditos (`Ending`)**: Rescate de Peach con sus 8 líneas de voz ->
//!    Gira de créditos por las 20 paradas exactas de `sCreditsSequence` -> Pantalla `cake.png`
//!    `"THE END"` con *"Thank you so much a-for-to playing my game!"*.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{AssetArchive, DrawList, ScreenTransition, Vertex};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{Mat4, Vec3f};

use crate::atmosphere::emit_weather_and_particles;
use crate::audio::{MusicTrack, SoundEffect, SoundMode};
use crate::camera::CameraMode;
use crate::draw::FrameDrawListBuilder;
use crate::ending::{EndingSequenceState, EndingStage};
use crate::goddard::GoddardHeadState;
use crate::hud::HudState;
use crate::intro::{BootScreenPhase, IntroController, IntroOutcome};
use crate::intro_cutscene::IntroCutsceneState;
use crate::level::course_complete::CourseCompleteScreen;
use crate::level::LevelId;
use crate::mario::caps::CapState;
use crate::mario::MarioState;
use crate::menu::{FileSelectAction, FileSelectPage, PauseMenu, SaveSelectMenu};
use crate::save::{SaveFile, SaveSession, SAVE_FLAG_FILE_EXISTS};
use crate::simulacion::Simulacion;
use crate::{buttons, ControllerState};

/// Etapa principal en que se encuentra la consola N64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConsoleMode {
    /// Logo 3D de encendido, cabeza 3D elástica Goddard (título o *Game Over*) o demo grabada.
    #[default]
    FrontScreen,
    /// Sala 3D de selección y gestión de archivos (`MARIO A..D`, `SCORE/COPY/ERASE/SOUND`).
    FileSelect3D,
    /// Cinemática completa de apertura de nueva partida (Peach -> Lakitu -> Tubería).
    IntroCutscene,
    /// Partida jugable en el mundo (incluyendo la sala blanca 3D `Star Select` al entrar a cursos).
    Gameplay,
    /// Cinemática de rescate de Peach, gira de créditos por 20 niveles y pastel `"THE END"`.
    Ending,
}

/// Operación sobre memoria no volátil (`FlashSave` o `DiskFlash`) solicitada por [`ConsolaN64`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ConsoleSaveOp {
    /// Sin operación de almacenamiento en este fotograma.
    #[default]
    None,
    /// Apuntar el almacenamiento físico a la ranura `0..4` recién abierta.
    SelectAndLoadSlot(u8),
    /// Volcar `SaveSession` sucia en la ranura activa.
    FlushActiveSlot,
    /// Copiar en almacenamiento físico los datos de `src` (`0..4`) hacia `dst` (`0..4`).
    CopySlot {
        /// Ranura origen (`0..4`).
        src: u8,
        /// Ranura destino (`0..4`).
        dst: u8,
    },
    /// Borrar en almacenamiento físico el sector de la ranura `0..4`.
    EraseSlot(u8),
}

/// Salida por fotograma de [`ConsolaN64::step_and_build`] hacia el bucle de plataforma.
#[derive(Clone, Copy, Debug)]
pub struct ConsoleStepOutput {
    /// Matriz de vista de cámara para el renderizador 3D.
    pub view: Mat4,
    /// Matriz de proyección para el renderizador 3D.
    pub proj: Mat4,
    /// Cambio opcional de pista musical `.m64`.
    pub music: Option<MusicTrack>,
    /// Efecto de sonido o clip de voz `VADPCM` primario (el de mayor prioridad) de este fotograma.
    pub sfx: Option<SoundEffect>,
    /// Hasta 4 efectos de sonido adicionales disparados simultáneamente en el mismo fotograma (`SFX-01`).
    pub extra_sfx: [Option<SoundEffect>; 4],
    /// Nuevo modo de mezcla de salida de audio (`Stereo`, `Mono`, `Headset`).
    pub sound_mode: Option<SoundMode>,
    /// Si acaba de cambiar de área (reinicia la escala ascendente de monedas rojas en `AudioEngine`).
    pub reset_red_coins_audio: bool,
    /// Si Mario está sumergido bajo el agua (atenúa canales agudos `.m64` en `AudioEngine`).
    pub underwater_muffle: bool,
    /// Petición de persistencia para `FlashSave` / disco.
    pub save_op: ConsoleSaveOp,
}

impl ConsoleStepOutput {
    /// Añade un efecto de sonido al fotograma preservando en `self.sfx` el de mayor prioridad.
    pub fn push_sfx(&mut self, nuevo: SoundEffect) {
        let Some(actual) = self.sfx else {
            self.sfx = Some(nuevo);
            return;
        };
        if actual == nuevo || self.extra_sfx.contains(&Some(nuevo)) {
            return;
        }
        let desplazar = if nuevo.priority() > actual.priority() {
            self.sfx = Some(nuevo);
            actual
        } else {
            nuevo
        };
        if let Some(slot) = self.extra_sfx.iter_mut().find(|s| s.is_none()) {
            *slot = Some(desplazar);
        } else {
            let mut min_i = 0;
            let mut min_p = self.extra_sfx[0].map_or(0, SoundEffect::priority);
            for (i, s) in self.extra_sfx.iter().enumerate().skip(1) {
                let p = s.map_or(0, SoundEffect::priority);
                if p < min_p {
                    min_p = p;
                    min_i = i;
                }
            }
            if desplazar.priority() >= min_p {
                self.extra_sfx[min_i] = Some(desplazar);
            }
        }
    }
}

/// Estado completo sin asignaciones dinámicas del flujo de consola de *Super Mario 64*.
///
/// Diseñado con [`ConsolaN64::const_new`] para inicializarse directamente en PSRAM Octal desde
/// `.rodata` con `0 B` de impacto en la pila de Core 0.
pub struct ConsolaN64 {
    /// Modo global activo.
    pub mode: ConsoleMode,
    /// Controlador del splash 3D, cabeza Goddard, *Game Over* y las 7 demos N64.
    pub intro: IntroController,
    /// Malla y resortes faciales de la cabeza 3D elástica de Mario (`808` vértices, `19` juntas).
    pub goddard: GoddardHeadState,
    /// Sala 3D `SELECT FILE` (`MARIO A..D`, `SCORE`, `COPY`, `ERASE`, `SOUND`).
    pub file_select: SaveSelectMenu,
    /// Cinemática de apertura (carta de Peach, spline de Lakitu y salida de tubería).
    pub intro_cutscene: IntroCutsceneState,
    /// Cinemática final, gira de créditos de 20 paradas y pantalla `cake.png`.
    pub ending: EndingSequenceState,
    /// Menú de pausa in-game y selector rápido de los 25 cursos.
    pub pause_menu: PauseMenu,
    /// Pantalla de recuento de monedas y guardado al completar una estrella.
    pub course_complete: Option<CourseCompleteScreen>,
    /// Temporizador de respaldo para diálogos sin blob.
    pub dialog_timer: u16,
    /// Espejo en RAM de los 4 archivos `MARIO A..D` (`4 × 64 = 256 B`).
    pub slot_files: [SaveFile; 4],
    /// Índice `0..4` de la ranura activa.
    pub active_slot: u8,
    /// Fotogramas restantes de apertura de iris al entrar en una nueva área (`CIE-01`).
    pub transition_timer: u8,
    /// Variante de iris activa (`1` = estrella, `2` = silueta de Bowser).
    pub transition_kind: u8,
    /// Fotogramas restantes de visibilidad de las etiquetas 2D del mando táctil (`FIR-06`).
    pub touch_overlay_timer: u8,
    /// Espejo opcional en PSRAM Octal del banco de esqueletos y animaciones (`BlobHeader v4`).
    pub anim_overrides: crate::skeleton::AnimOverrides<'static>,
}

impl Default for ConsolaN64 {
    fn default() -> Self {
        Self::const_new()
    }
}

impl ConsolaN64 {
    /// Constructor `const` libre de pila temporal.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            mode: ConsoleMode::FrontScreen,
            intro: IntroController::const_new(),
            goddard: GoddardHeadState::const_new(),
            file_select: SaveSelectMenu::new_active([0; 4]),
            intro_cutscene: IntroCutsceneState::const_new(),
            ending: EndingSequenceState::const_new(),
            pause_menu: PauseMenu::const_new(),
            course_complete: None,
            dialog_timer: 0,
            slot_files: [SaveFile::const_new(); 4],
            active_slot: 0,
            transition_timer: 0,
            transition_kind: 0,
            touch_overlay_timer: 0,
            anim_overrides: crate::skeleton::AnimOverrides::const_none(),
        }
    }

    /// Conecta las tablas de esqueletos y animaciones espejadas en PSRAM Octal.
    pub fn set_anim_overrides(&mut self, ov: crate::skeleton::AnimOverrides<'static>) {
        self.anim_overrides = ov;
    }

    /// Sincroniza al arrancar los 4 archivos `MARIO A..D` leídos desde `FlashSave` / disco.
    pub fn sync_boot_slots(&mut self, files: [SaveFile; 4], active_slot: u8) {
        self.slot_files = files;
        self.active_slot = active_slot & 3;
        self.file_select.sound_mode = self.slot_files[self.active_slot as usize].sound_mode();
        self.file_select.sync_files(&self.slot_files);
    }

    /// Salta directamente a `Gameplay` en `(level, area, node)` (usado por `ver --nivel <n>`).
    pub fn jump_to_gameplay(
        &mut self,
        sim: &mut Simulacion,
        save_session: &SaveSession,
        level: LevelId,
        area: u8,
        node: u8,
        archive: Option<&AssetArchive<'static>>,
    ) {
        self.mode = ConsoleMode::Gameplay;
        self.file_select.active = false;
        self.pause_menu.paused = false;
        self.course_complete = None;
        self.dialog_timer = 0;
        let requested_act = sim.level.curr_act.clamp(1, 6);
        sim.mario = MarioState::new(Vec3f::ZERO);
        sim.mario.num_stars = i16::from(save_session.file().total_stars());
        sim.cap_state = CapState::default();
        sim.level.level = level;
        sim.level.curr_act = requested_act;
        sim.entrar_en_area_con_partida(level, area, save_session.file(), archive);
        sim.colocar_a_mario(level, area, node);
        sim.camera.snap_for_area(level, area, &sim.mario);
    }

    /// Devuelve la malla dinámica `(vertices, indices)` de la cabeza 3D de Mario cuando está en
    /// pantalla, o `None` en el resto de modos para no pagar ningún coste adicional en el renderizador.
    #[must_use]
    pub fn dynamic_mesh<'a>(
        &'a self,
        archive: Option<&'a AssetArchive<'a>>,
    ) -> Option<(&'a [Vertex], &'a [u16])> {
        if self.mode == ConsoleMode::FrontScreen
            && matches!(self.intro.phase, BootScreenPhase::MarioHead { .. })
        {
            self.goddard.dynamic_mesh(archive?)
        } else {
            None
        }
    }

    fn open_file_select(&mut self) {
        self.mode = ConsoleMode::FileSelect3D;
        self.file_select.active = true;
        self.file_select.grow_timer = 0;
        self.file_select.page = FileSelectPage::Main;
        self.file_select.sync_files(&self.slot_files);
    }

    /// Avanza un fotograma completo de la consola y rellena `list` lista para `draw_with_dynamic`.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    pub fn step_and_build(
        &mut self,
        sim: &mut Simulacion,
        save_session: &mut SaveSession,
        archive: Option<&AssetArchive<'static>>,
        input: &ControllerState,
        raw_touch_480x320: &[(u16, u16)],
        tap_480x320: Option<(u16, u16)>,
        list: &mut DrawList,
    ) -> ConsoleStepOutput {
        let default_proj =
            Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 20_000.0, 1.0);
        if !raw_touch_480x320.is_empty() {
            self.touch_overlay_timer = 150;
        } else {
            self.touch_overlay_timer = self.touch_overlay_timer.saturating_sub(1);
        }
        let mut out = ConsoleStepOutput {
            view: Mat4::IDENTITY,
            proj: default_proj,
            music: None,
            sfx: None,
            extra_sfx: [None; 4],
            sound_mode: None,
            reset_red_coins_audio: false,
            underwater_muffle: false,
            save_op: ConsoleSaveOp::None,
        };

        match self.mode {
            ConsoleMode::FrontScreen => {
                if let BootScreenPhase::DemoPlayback { demo_idx, .. } = self.intro.phase {
                    let interrupted =
                        input.just_pressed(buttons::START) || !raw_touch_480x320.is_empty();
                    if let Some(demo_in) =
                        self.intro
                            .poll_demo_frame(archive, input, !raw_touch_480x320.is_empty())
                    {
                        // `INT-22`: ejecutar la simulación interactiva completa con una sesión de
                        // prueba efímera para reproducir saltos, pasos, voces y monedas sin alterar
                        // la música del título ni las partidas guardadas.
                        let prev_demo_level = sim.level.level;
                        let mut demo_save = SaveSession::new();
                        let mut demo_pause = PauseMenu::const_new();
                        let mut demo_cc = None;
                        let mut demo_dlg_timer = 0_u16;
                        let ev = sim.paso_interactivo(
                            &demo_in,
                            &mut demo_save,
                            &mut demo_pause,
                            &mut demo_cc,
                            &mut demo_dlg_timer,
                            archive,
                        );
                        // `initiate_delayed_warp` (`level_update.c:828-833`): cualquier warp de
                        // salida/muerte durante una demo (`gCurrDemoInput != NULL`) termina la demo
                        // y regresa a la cabeza de Mario (`warp_special(-2)`).
                        if sim.level.level != prev_demo_level || ev.game_over {
                            sim.act_select.active = false;
                            self.intro.enter_title_head(&mut self.goddard);
                            out.music = Some(MusicTrack::TitleTheme);
                            let (v, p) =
                                self.intro
                                    .build_front_draw_list(archive, &self.goddard, list);
                            out.view = v;
                            out.proj = p;
                            return out;
                        }
                        if let Some(s) = ev.sfx {
                            out.push_sfx(s);
                        }
                        for s in ev.extra_sfx.into_iter().flatten() {
                            out.push_sfx(s);
                        }
                        let view = sim.camera.view_matrix();
                        let water_deltas = sim.level.water_box_deltas();
                        FrameDrawListBuilder::build_full_with_view_and_water_boxes(
                            archive,
                            self.anim_overrides,
                            sim.level.level as u8,
                            sim.level.area_index,
                            sim.level.current_room,
                            sim.frame,
                            &sim.mario,
                            Some(&sim.cap_state),
                            &sim.objects,
                            Some(&view),
                            &water_deltas,
                            false,
                            list,
                        );
                        let _ = self
                            .intro
                            .build_front_draw_list(archive, &self.goddard, list);
                        out.view = view;
                        out.proj = default_proj;
                        return out;
                    }
                    // `INT-08` (`level_update.c:828-833, 962-971`, `levels/scripts.c:122-138`):
                    // interrumpir con `START` / toque regresa siempre a la cabeza 3D de Mario
                    // (con su apertura `StarIris` de 20 cuadros); cuando la 7.ª demo (`PSS`) acaba
                    // por sí sola, reinicia el logo 3D `"SUPER MARIO 64"`.
                    let n_demos = archive
                        .and_then(AssetArchive::demos)
                        .map_or(7, <[rm64_assets::DemoDescriptor]>::len);
                    if !interrupted && usize::from(demo_idx) + 1 >= n_demos {
                        self.intro.enter_splash_logo();
                        out.music = Some(MusicTrack::None);
                    } else {
                        self.intro.enter_title_head(&mut self.goddard);
                        out.music = Some(MusicTrack::TitleTheme);
                    }
                }

                let (outcome, music, sfx) = self.intro.step_front_screen(
                    archive,
                    &mut self.goddard,
                    input,
                    raw_touch_480x320,
                );
                out.music = music;
                out.sfx = sfx;

                match outcome {
                    IntroOutcome::Stay | IntroOutcome::EndDemoToTitle => {
                        let (v, p) = self
                            .intro
                            .build_front_draw_list(archive, &self.goddard, list);
                        out.view = v;
                        out.proj = p;
                    }
                    IntroOutcome::OpenFileSelect => {
                        self.open_file_select();
                        out.music = Some(MusicTrack::FileSelect);
                        let (v, p) =
                            self.file_select
                                .emit_3d_scene(archive, &self.slot_files, list);
                        out.view = v;
                        out.proj = p;
                    }
                    IntroOutcome::StartDemo { level, .. } => {
                        let start_area =
                            rm64_assets::warps::mario_start_pos(level as u8).map_or(1, |m| m.area);
                        sim.mario = MarioState::new(Vec3f::ZERO);
                        sim.cap_state = CapState::default();
                        sim.entrar_en_area(level, start_area, archive);
                        sim.quests
                            .reset_for_area(level, start_area, &SaveFile::const_new());
                        // `init_level` (`level_update.c:1174-1182`): las 7 demos oficiales arrancan
                        // en la tabla `MARIO_POS(area, yaw, x, y, z)` de `levels/*/script.c`, nunca
                        // sobre objetos con `BPARAM2 == 0` (estrellas) ni cayendo desde `WARP_NODE_0A`.
                        if !sim.colocar_a_mario_inicio(level) {
                            sim.colocar_a_mario(level, start_area, 0x0A);
                        }
                        if (sim.mario.action & crate::mario::actions::ACT_GROUP_MASK)
                            != crate::mario::actions::ACT_GROUP_SUBMERGED
                        {
                            if sim.mario.pos.y > sim.mario.floor_height + 4.0 {
                                sim.mario.set_action(crate::mario::actions::ACT_FREEFALL);
                            } else {
                                sim.mario.set_action(crate::mario::actions::ACT_IDLE);
                            }
                        }
                        sim.camera.snap_for_area(level, start_area, &sim.mario);
                        sim.camera.configure_for_demo(level, &sim.mario);
                        FrameDrawListBuilder::build_full(
                            archive,
                            sim.level.level as u8,
                            sim.level.area_index,
                            sim.level.current_room,
                            sim.frame,
                            &sim.mario,
                            Some(&sim.cap_state),
                            &sim.objects,
                            list,
                        );
                        let _ = self
                            .intro
                            .build_front_draw_list(archive, &self.goddard, list);
                        out.view = sim.camera.view_matrix();
                        out.proj = default_proj;
                    }
                }
            }

            ConsoleMode::FileSelect3D => {
                let tap_240 =
                    tap_480x320.map(|(xl, yl)| ((xl / 2).min(239) as u8, (yl / 2).min(159) as u8));
                // `FIR-24`: cuando llega un toque directo sobre un botón 3D (p. ej. esquina inferior
                // derecha de `MARIO D`, que cae dentro de la zona virtual de `B`), ignorar los botones
                // virtuales de ese cuadro para no retroceder de subpágina antes de procesar el toque.
                let eff_input = if tap_240.is_some() {
                    ControllerState::NEUTRAL
                } else {
                    *input
                };
                if let Some(act) = self
                    .file_select
                    .step_3d(&self.slot_files, &eff_input, tap_240)
                {
                    match act {
                        FileSelectAction::PlaySfx(s) => out.sfx = Some(s),
                        FileSelectAction::SetSoundMode(m) => {
                            out.sound_mode = Some(m);
                            out.sfx = Some(SoundEffect::MenuConfirm);
                            save_session.set_sound_mode(m);
                            for f in &mut self.slot_files {
                                f.set_sound_mode(m);
                            }
                            out.save_op = ConsoleSaveOp::FlushActiveSlot;
                        }
                        FileSelectAction::CopySlot { src, dst } => {
                            let s_idx = src.index();
                            let d_idx = dst.index();
                            self.slot_files[d_idx as usize] = self.slot_files[s_idx as usize];
                            if d_idx == self.active_slot {
                                *save_session =
                                    SaveSession::from_loaded(self.slot_files[d_idx as usize]);
                            }
                            self.file_select.sync_files(&self.slot_files);
                            out.sfx = Some(SoundEffect::Star);
                            out.save_op = ConsoleSaveOp::CopySlot {
                                src: s_idx,
                                dst: d_idx,
                            };
                        }
                        FileSelectAction::EraseSlot(slot) => {
                            let idx = slot.index();
                            self.slot_files[idx as usize] = SaveFile::const_new();
                            if idx == self.active_slot {
                                *save_session = SaveSession::new();
                            }
                            self.file_select.sync_files(&self.slot_files);
                            out.sfx = Some(SoundEffect::MarioMammaMia);
                            out.save_op = ConsoleSaveOp::EraseSlot(idx);
                        }
                        FileSelectAction::StartGame(slot) => {
                            let idx = slot.index();
                            self.active_slot = idx;
                            let mut loaded = self.slot_files[idx as usize];
                            loaded.set_sound_mode(self.file_select.sound_mode);
                            self.slot_files[idx as usize] = loaded;
                            *save_session = SaveSession::from_loaded(loaded);
                            out.sound_mode = Some(self.file_select.sound_mode);
                            out.save_op = ConsoleSaveOp::SelectAndLoadSlot(idx);

                            self.pause_menu.paused = false;
                            self.course_complete = None;
                            self.dialog_timer = 0;
                            sim.mario = MarioState::new(Vec3f::ZERO);
                            sim.mario.num_stars = i16::from(save_session.file().total_stars());
                            sim.cap_state = CapState::default();
                            sim.dialog_box.close();
                            sim.act_select.active = false;
                            sim.entrar_en_area(LevelId::CastleGrounds, 1, archive);
                            sim.level.apply_save_environment(save_session.file());
                            sim.quests.reset_for_area(
                                LevelId::CastleGrounds,
                                1,
                                save_session.file(),
                            );
                            sim.colocar_a_mario(LevelId::CastleGrounds, 1, 0x04);
                            sim.camera
                                .snap_for_area(LevelId::CastleGrounds, 1, &sim.mario);

                            if !save_session.file().exists() {
                                self.intro_cutscene.start();
                                self.mode = ConsoleMode::IntroCutscene;
                                out.music = Some(MusicTrack::None);
                                self.build_intro_cutscene_scene(
                                    sim,
                                    save_session,
                                    archive,
                                    list,
                                    &mut out,
                                );
                                return out;
                            }

                            // `init_level` (`level_update.c:1184-1198`, `INT-25`): una partida ya
                            // existente arranca en `ACT_IDLE` sobre `(-1328, 260, 4664)` con
                            // `FADE_FROM_STAR` blanca de 16 cuadros, sin `SPAWN_SPIN` ni `LetsAGo`.
                            sim.mario.set_action(crate::mario::actions::ACT_IDLE);
                            sim.mario.vel = Vec3f::ZERO;
                            sim.mario.forward_vel = 0.0;
                            sim.mario.floor_height = sim.mario.pos.y;
                            sim.camera
                                .snap_for_area(LevelId::CastleGrounds, 1, &sim.mario);

                            self.mode = ConsoleMode::Gameplay;
                            self.transition_timer = 16;
                            self.transition_kind = 3;
                            out.reset_red_coins_audio = true;
                            out.music = Some(MusicTrack::for_area(LevelId::CastleGrounds, 1));
                            self.build_gameplay_scene(sim, save_session, archive, list, &mut out);
                            list.transition = ScreenTransition::StarIris {
                                rgb565: 0xFFFF,
                                radius_px: 14,
                                angle_s16: 0,
                                cx: 120,
                                cy: 80,
                            };
                            return out;
                        }
                    }
                }

                let (v, p) = self
                    .file_select
                    .emit_3d_scene(archive, &self.slot_files, list);
                out.view = v;
                out.proj = p;
            }

            ConsoleMode::IntroCutscene => {
                let (finished, music, sfx) = self.intro_cutscene.step(archive, input);
                out.music = music;
                out.sfx = sfx;

                if finished {
                    // `save_file.c` + `intro_cutscene_set_mario_to_idle` (`INT-10`):
                    // encender `SAVE_FLAG_FILE_EXISTS` en RAM sin escribir en Flash NOR (evita
                    // pausar el audio I2S de Core 1 al cerrar la intro), conservar la posición
                    // exacta `(-1328, 260, 4354)` en `ACT_IDLE` sin `colocar_a_mario(..., 0x04)`
                    // y entregar suavemente la cámara a Lakitu (`CAM_FLAG_SMOOTH_MOVEMENT`).
                    save_session.apply_flags(SAVE_FLAG_FILE_EXISTS, 0);
                    self.slot_files[self.active_slot as usize] = *save_session.file();
                    self.intro_cutscene.sync_sim_mario(&mut sim.mario);
                    sim.mario.visible = true;
                    sim.mario.set_action(crate::mario::actions::ACT_IDLE);
                    sim.camera.handoff_from_cutscene(
                        LevelId::CastleGrounds,
                        1,
                        &sim.mario,
                        self.intro_cutscene.cam_pos,
                        self.intro_cutscene.cam_focus,
                    );
                    self.mode = ConsoleMode::Gameplay;
                    out.music = Some(MusicTrack::for_area(LevelId::CastleGrounds, 1));
                    self.build_gameplay_scene(sim, save_session, archive, list, &mut out);
                } else {
                    self.build_intro_cutscene_scene(sim, save_session, archive, list, &mut out);
                }
            }

            ConsoleMode::Gameplay => {
                let mut gameplay_input = *input;
                let was_act_select = sim.act_select.active;
                if was_act_select {
                    if let Some((xl, yl)) = tap_480x320 {
                        let tx = (xl / 2).min(239) as u8;
                        let ty = (yl / 2).min(159) as u8;
                        // Un toque sobre la sala `Star Select` no debe propagar flancos de botones
                        // virtuales (`A/B/START`) al selector ni al primer frame de Mario (`FIR-02`).
                        gameplay_input.buttons = 0;
                        gameplay_input.buttons_pressed = 0;
                        if let Some(act) = sim.act_select.tap_240x160(tx, ty) {
                            sim.confirmar_acto_seleccionado(act, save_session.file(), archive);
                            sim.active_special_music = sim.active_cap_or_shell_music();
                            out.sfx = Some(SoundEffect::MarioLetsAGo);
                            out.music = Some(sim.effective_area_music());
                            self.build_gameplay_scene(sim, save_session, archive, list, &mut out);
                            return out;
                        }
                    }
                }

                let ev = sim.paso_interactivo(
                    &gameplay_input,
                    save_session,
                    &mut self.pause_menu,
                    &mut self.course_complete,
                    &mut self.dialog_timer,
                    archive,
                );
                self.slot_files[self.active_slot as usize] = *save_session.file();

                if ev.guardar_partida {
                    out.save_op = ConsoleSaveOp::FlushActiveSlot;
                }
                if ev.cambio_de_area {
                    out.reset_red_coins_audio = true;
                    out.music = Some(if sim.act_select.active {
                        MusicTrack::StarSelect
                    } else {
                        sim.effective_area_music()
                    });
                    if !sim.act_select.active {
                        self.transition_timer = 18;
                        self.transition_kind = if matches!(
                            sim.level.level,
                            LevelId::Bitdw
                                | LevelId::Bitfs
                                | LevelId::Bits
                                | LevelId::Bowser1
                                | LevelId::Bowser2
                                | LevelId::Bowser3
                        ) {
                            2
                        } else {
                            1
                        };
                    }
                }
                out.underwater_muffle = (sim.mario.action & crate::mario::actions::ACT_GROUP_MASK)
                    == crate::mario::actions::ACT_GROUP_SUBMERGED;
                if let Some(m) = ev.music_override {
                    out.music = Some(m);
                }
                if let Some(s) = ev.sfx {
                    out.push_sfx(s);
                }
                for s in ev.extra_sfx.into_iter().flatten() {
                    out.push_sfx(s);
                }

                if ev.volver_a_titulo {
                    self.course_complete = None;
                    self.pause_menu.paused = false;
                    self.intro.enter_title_head(&mut self.goddard);
                    self.mode = ConsoleMode::FrontScreen;
                    out.music = Some(MusicTrack::TitleTheme);
                    let (v, p) = self
                        .intro
                        .build_front_draw_list(archive, &self.goddard, list);
                    out.view = v;
                    out.proj = p;
                    return out;
                }

                if ev.game_over {
                    // `WARP_OP_GAME_OVER` (`level_update.c:836-839`, `INT-23`, `INT-24`):
                    // restaurar la última partida guardada en memoria (`save_file_reload`) y dejar
                    // que `intro.rs` emita `MarioGameOver` una única vez al entrar en `DIZZY_FACE`.
                    save_session.reload_saved();
                    self.slot_files[self.active_slot as usize] = *save_session.file();
                    self.intro.enter_game_over(&mut self.goddard);
                    self.mode = ConsoleMode::FrontScreen;
                    out.music = Some(MusicTrack::GameOver);
                    let (v, p) = self
                        .intro
                        .build_front_draw_list(archive, &self.goddard, list);
                    out.view = v;
                    out.proj = p;
                    return out;
                }

                if ev.victoria_estrella_gigante {
                    let end_ev = self.ending.start();
                    if let Some((lvl, area)) = end_ev.load_area {
                        sim.level.curr_act = end_ev.load_act.max(1);
                        sim.level.painting_entry_y = 1_500.0;
                        sim.entrar_en_area(lvl, area, archive);
                        sim.quests.reset_for_area(lvl, area, save_session.file());
                        sim.colocar_a_mario(lvl, area, 0x04);
                    }
                    self.mode = ConsoleMode::Ending;
                    out.music = end_ev.music;
                    out.sfx = end_ev.sfx;
                    self.build_ending_scene(sim, archive, list, &mut out);
                    return out;
                }

                if sim.act_select.active {
                    self.transition_timer = 0;
                    let (v, p) = sim.act_select.emit_3d_scene(archive, list);
                    out.view = v;
                    out.proj = p;
                } else {
                    self.build_gameplay_scene(sim, save_session, archive, list, &mut out);
                    if let Some((_, _, _, rem)) = sim.pending_painting_warp {
                        // `play_transition_after_delay(WARP_TRANSITION_FADE_INTO_COLOR, 30, 255, 255, 255, 45)`
                        // (`level_update.c:673`): tras 45 cuadros de ondulación en `ACT_DISAPPEARED`,
                        // funde a blanco (`0xFFFF`) durante los últimos 30 cuadros antes del cambio de nivel.
                        if rem <= 30 {
                            let alpha = (((u16::from(30_u8.saturating_sub(rem)) + 1) * 255) / 30)
                                .min(255) as u8;
                            list.transition = ScreenTransition::FadeColor {
                                rgb565: 0xFFFF,
                                alpha,
                            };
                        }
                    } else if self.transition_timer > 0 {
                        let total = if self.transition_kind == 3 {
                            16_u8
                        } else {
                            18_u8
                        };
                        let elapsed = total.saturating_sub(self.transition_timer);
                        let radius_px = (u16::from(elapsed) * 12 + 14).min(210) as u8;
                        list.transition = if self.transition_kind == 2 {
                            ScreenTransition::BowserIris {
                                rgb565: 0x0000,
                                radius_px,
                                angle_s16: (i16::from(elapsed) * 0x0300),
                                cx: 120,
                                cy: 80,
                            }
                        } else {
                            ScreenTransition::StarIris {
                                rgb565: if self.transition_kind == 3 {
                                    0xFFFF
                                } else {
                                    0x0000
                                },
                                radius_px,
                                angle_s16: (i16::from(elapsed) * 0x0500),
                                cx: 120,
                                cy: 80,
                            }
                        };
                        self.transition_timer -= 1;
                    }
                }
            }

            ConsoleMode::Ending => {
                let end_ev = self.ending.step(input, tap_480x320.is_some());
                if let Some((lvl, area)) = end_ev.load_area {
                    sim.level.curr_act = end_ev.load_act.max(1);
                    sim.level.painting_entry_y = 1_500.0;
                    sim.entrar_en_area(lvl, area, archive);
                    sim.quests.reset_for_area(lvl, area, save_session.file());
                } else if !matches!(
                    self.ending.stage,
                    EndingStage::Inactive | EndingStage::EndingCake
                ) {
                    // `INT-06`: mantener viva la simulación de objetos del mundo durante el vuelo,
                    // rescate, las 20 paradas de créditos y `EndWaving`.
                    let anchor = self.ending.simulation_anchor();
                    sim.objects
                        .cargar_colisiones(&mut sim.colision_dinamica, anchor);
                    let grid = sim
                        .level_surfaces
                        .grid()
                        .con_dinamica(&sim.colision_dinamica);
                    sim.objects
                        .step_with_env(&grid, anchor, None, Some(&sim.level), &mut sim.rng);
                    sim.frame = sim.frame.wrapping_add(1);
                }
                if end_ev.music.is_some() {
                    out.music = end_ev.music;
                }
                if end_ev.sfx.is_some() {
                    out.sfx = end_ev.sfx;
                }
                if end_ev.return_to_title {
                    self.intro.enter_title_head(&mut self.goddard);
                    self.mode = ConsoleMode::FrontScreen;
                    out.music = Some(MusicTrack::TitleTheme);
                    let (v, p) = self
                        .intro
                        .build_front_draw_list(archive, &self.goddard, list);
                    out.view = v;
                    out.proj = p;
                } else {
                    self.build_ending_scene(sim, archive, list, &mut out);
                }
            }
        }

        out
    }

    fn build_intro_cutscene_scene(
        &self,
        sim: &mut Simulacion,
        save_session: &SaveSession,
        archive: Option<&AssetArchive<'_>>,
        list: &mut DrawList,
        out: &mut ConsoleStepOutput,
    ) {
        let (v, p) = self.intro_cutscene.camera_matrices();
        let mut cam_anchor = sim.mario.clone();
        cam_anchor.pos = self.intro_cutscene.cam_pos;
        cam_anchor.visible = false;

        // Ocultar temporalmente cualquier `bhvCameraLakitu` (`0x66`) estático del puente durante
        // el sobrevuelo de apertura para que no duplique al `bhvBeginningLakitu` de la escena.
        let mut hidden_lakitus = [u16::MAX; 4];
        let mut hidden_len = 0_usize;
        for idx in 0..(crate::objects::MAX_OBJECTS as u16) {
            if let Some(obj) = sim.objects.get(crate::objects::ObjectId(idx)) {
                if obj.model == 0x66 && hidden_len < hidden_lakitus.len() {
                    hidden_lakitus[hidden_len] = idx;
                    hidden_len += 1;
                }
            }
        }
        for &idx in &hidden_lakitus[..hidden_len] {
            if let Some(obj) = sim.objects.get_mut(crate::objects::ObjectId(idx)) {
                obj.model = 0;
            }
        }

        let water_deltas = sim.level.water_box_deltas();
        FrameDrawListBuilder::build_full_with_view_and_water_boxes(
            archive,
            self.anim_overrides,
            LevelId::CastleGrounds as u8,
            1,
            0,
            self.intro_cutscene.global_timer,
            &cam_anchor,
            None,
            &sim.objects,
            Some(&v),
            &water_deltas,
            false,
            list,
        );

        for &idx in &hidden_lakitus[..hidden_len] {
            if let Some(obj) = sim.objects.get_mut(crate::objects::ObjectId(idx)) {
                obj.model = 0x66;
            }
        }

        self.intro_cutscene
            .append_cutscene_actors(archive, self.anim_overrides, &sim.mario, list);
        if self.intro_cutscene.hud_visible {
            let hud = HudState::from_mario_y_partida(&sim.mario, save_session.file());
            hud.emit_2d_elements(&mut list.hud_2d);
        }
        out.view = v;
        out.proj = p;
    }

    fn build_ending_scene(
        &self,
        sim: &mut Simulacion,
        archive: Option<&AssetArchive<'_>>,
        list: &mut DrawList,
        out: &mut ConsoleStepOutput,
    ) {
        if !matches!(self.ending.stage, EndingStage::EndingCake) {
            let prev_vis = sim.mario.visible;
            sim.mario.visible = false;
            FrameDrawListBuilder::build_full_with_view_and_overrides(
                archive,
                self.anim_overrides,
                sim.level.level as u8,
                sim.level.area_index,
                0,
                u32::from(self.ending.timer),
                &sim.mario,
                None,
                &sim.objects,
                None,
                list,
            );
            sim.mario.visible = prev_vis;
        }
        let (v, p) = self
            .ending
            .decorate_draw_list(archive, self.anim_overrides, list);
        out.view = v;
        out.proj = p;
    }

    fn build_gameplay_scene(
        &self,
        sim: &Simulacion,
        save_session: &SaveSession,
        archive: Option<&AssetArchive<'_>>,
        list: &mut DrawList,
        out: &mut ConsoleStepOutput,
    ) {
        let view = sim.camera.view_matrix();
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 20_000.0, 1.0);
        let ddd_moved_back = (save_session.file().flags & (1 << 8)) != 0
            || save_session
                .file()
                .has_star(crate::level::CourseId::Ddd as usize - 1, 0);
        let water_deltas = sim.level.water_box_deltas();
        FrameDrawListBuilder::build_full_with_view_and_water_boxes(
            archive,
            self.anim_overrides,
            sim.level.level as u8,
            sim.level.area_index,
            sim.level.current_room,
            sim.frame,
            &sim.mario,
            Some(&sim.cap_state),
            &sim.objects,
            Some(&view),
            &water_deltas,
            ddd_moved_back,
            list,
        );

        out.view = view;
        out.proj = proj;

        let mut hud = HudState::from_mario_y_partida(&sim.mario, save_session.file());
        hud.power_meter_y = sim.power_meter_y;
        hud.stopwatch_frames = sim.quests.stopwatch_frames;
        hud.cannon_reticle = sim
            .cannon_aim
            .is_some_and(|c| c.4 >= crate::simulacion::CANNON_RISE_FRAMES);
        let cam_base = match sim.camera.mode {
            CameraMode::Fixed | CameraMode::FirstPerson | CameraMode::InsideCannon { .. } => 3,
            CameraMode::Radial8Dir => 2,
            _ => 1,
        };
        let zoom_arrow = match sim.camera.zoom_mode {
            1 => 0x10,
            2 => 0x20,
            _ => 0x00,
        };
        hud.camera_badge = cam_base | zoom_arrow;
        hud.emit_2d_elements(&mut list.hud_2d);

        emit_weather_and_particles(
            sim.level.level,
            sim.frame,
            &sim.mario,
            sim.quests.floating_number,
            &view,
            &proj,
            &mut list.hud_2d,
        );

        sim.dialog_box
            .emit_2d_elements_with_var(archive, sim.mario.dialog_var, &mut list.hud_2d);
        if let Some(ref cc) = self.course_complete {
            cc.emit_2d_elements(&mut list.hud_2d);
        }
        if self.touch_overlay_timer > 0
            && !self.pause_menu.paused
            && self.course_complete.is_none()
            && !sim.dialog_box.active
        {
            crate::touch::emit_touch_overlay_2d(&mut list.hud_2d, None);
        }
        self.pause_menu.emit_2d_elements(&mut list.hud_2d);
    }
}
