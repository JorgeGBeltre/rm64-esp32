//! Pruebas de integración extremo a extremo del flujo completo N64 (`ConsolaN64`), las 120
//! estrellas persistidas en cuaderno Flash/disco, la Escalera Infinita (70 estrellas), Yoshi en el
//! tejado (120 estrellas), la cinemática de apertura, las 7 demos, Goddard 3D y el final completo.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use rm64_assets::BackdropMode;
use rm64_core::audio::{MusicTrack, SoundEffect};
use rm64_core::console_flow::{ConsolaN64, ConsoleMode, ConsoleSaveOp};
use rm64_core::ending::EndingStage;
use rm64_core::intro::BootScreenPhase;
use rm64_core::level::LevelId;
use rm64_core::save::{SaveSession, COURSE_COUNT, MAIN_COURSE_COUNT};
use rm64_core::{buttons, ControllerState};
use rm64_math::Vec3f;
use rm64_platform_std::save_disk::DiskFlash;
use rm64_platform_std::HostRunner;
use rm64_render::Renderer as _;

struct Temporal(PathBuf);

impl Temporal {
    fn nueva(nombre: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let ruta =
            std::env::temp_dir().join(format!("rm64-120-{nombre}-{}-{n}.sav", std::process::id()));
        let _ = fs::remove_file(&ruta);
        Self(ruta)
    }
}

impl Drop for Temporal {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("tmp"));
    }
}

fn blob() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        let c = dir.join("target/assets.bin");
        if c.exists() {
            return Some(c);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn runner_opcional() -> HostRunner {
    let mut r = HostRunner::new();
    if let Some(ruta) = blob() {
        let _ = r.cargar_assets(&ruta);
    }
    r
}

#[test]
fn flujo_completo_encendido_splash_goddard_file_select_intro_cutscene_y_gameplay() {
    let mut r = runner_opcional();
    let mut consola = Box::new(ConsolaN64::const_new());
    let mut mem = ControllerState::memoria();

    // 1. 93 fotogramas de Splash 3D "SUPER MARIO 64" -> voz "It's-a me, Mario!" -> Cabeza Goddard.
    let mut oyo_its_a_me = false;
    for _ in 0..93 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        if out.sfx == Some(SoundEffect::MarioItsAMe) {
            oyo_its_a_me = true;
        }
    }
    assert!(oyo_its_a_me, "el logo 3D debe disparar 'It's-a me, Mario!'");
    assert_eq!(consola.mode, ConsoleMode::FrontScreen);
    assert!(matches!(
        consola.intro.phase,
        BootScreenPhase::MarioHead {
            is_game_over: false,
            ..
        }
    ));

    // 2. Pellizcar y estirar la cara 3D de Mario con el panel táctil y soltar para escuchar el boing.
    let mut oyo_hello = false;
    for _ in 0..20 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[(240, 160)],
            None,
            &mut r.draw_list,
        );
        if out.sfx == Some(SoundEffect::MarioHello) {
            oyo_hello = true;
        }
    }
    assert!(oyo_hello, "la cabeza 3D debe saludar con 'Hello!'");

    // 3. Pulsar START en la pantalla de título -> fundido blanco de 16 frames -> Sala 3D File Select.
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut r.save,
        r.assets.as_ref(),
        &mem.siguiente(0, 0, buttons::START),
        &[],
        None,
        &mut r.draw_list,
    );
    for _ in 0..17 {
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
    }
    assert_eq!(consola.mode, ConsoleMode::FileSelect3D);

    // 4. Seleccionar archivo nuevo MARIO A -> zoom 3D de 16 fotogramas -> Cinemática de Apertura.
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut r.save,
        r.assets.as_ref(),
        &mem.siguiente(0, 0, buttons::A),
        &[],
        None,
        &mut r.draw_list,
    );
    for _ in 0..17 {
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
    }
    assert_eq!(
        consola.mode,
        ConsoleMode::IntroCutscene,
        "una ranura nueva debe lanzar la cinemática de Peach, Lakitu y la tubería"
    );

    // 5. Avanzar en la carta de Peach (verificando música/voz) y saltar o completar hacia Gameplay.
    let mut oyo_carta_peach = false;
    for _ in 0..40 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        if out.sfx == Some(SoundEffect::PeachDearMario) {
            oyo_carta_peach = true;
        }
    }
    assert!(
        oyo_carta_peach,
        "debe reproducir la voz de la carta de Peach"
    );

    // Saltar el resto de la cinemática con START -> marca `SAVE_FLAG_FILE_EXISTS` y entra a CastleGrounds.
    let out_skip = consola.step_and_build(
        &mut r.sim,
        &mut r.save,
        r.assets.as_ref(),
        &mem.siguiente(0, 0, buttons::START),
        &[],
        None,
        &mut r.draw_list,
    );
    assert_eq!(consola.mode, ConsoleMode::Gameplay);
    assert_eq!(out_skip.save_op, ConsoleSaveOp::FlushActiveSlot);
    assert!(
        r.save.file().exists(),
        "terminar la cinemática debe encender SAVE_FLAG_FILE_EXISTS"
    );
    assert_eq!(r.sim.level.level, LevelId::CastleGrounds);
}

#[test]
fn progresion_completa_120_estrellas_persistencia_y_yoshi_en_tejado() {
    let fich = Temporal::nueva("120stars");
    let mut flash = DiskFlash::new(&fich.0);
    let mut sesion = SaveSession::new();

    // 1. 15 cursos principales × 7 estrellas (6 actos + 100 monedas) = 105 estrellas.
    for curso in 0..MAIN_COURSE_COUNT {
        for estrella in 0..7 {
            sesion.collect_star(curso, estrella);
        }
        assert!(sesion.record_coin_score(curso, 100 + (curso as u8)));
    }
    assert_eq!(sesion.file().total_stars(), 105);

    // 2. 8 estrellas de cursos secretos (PSS×2, TotWC, CotMC, VCutM, SA, WMotR, Bowser1 Red Coins).
    sesion.collect_star(15, 0); // Bowser 1 Red Coins
    sesion.collect_star(16, 0); // Bowser 2 Red Coins
    sesion.collect_star(17, 0); // Bowser 3 Red Coins
    sesion.collect_star(18, 0); // PSS #1
    sesion.collect_star(18, 1); // PSS #2 (< 21.0 s)
    sesion.collect_star(19, 0); // CotMC
    sesion.collect_star(20, 0); // TotWC
    sesion.collect_star(21, 0); // VCutM
    const {
        assert!(21 < COURSE_COUNT);
    };
    assert_eq!(sesion.file().total_stars(), 113);

    // 3. 7 estrellas secretas del Castillo (3 Toads + 2 MIPS + Acuario/Arcoíris en bits 24..=30).
    for secret_idx in 0..7_u8 {
        sesion.collect_castle_secret_star(secret_idx);
    }
    assert_eq!(
        sesion.file().total_stars(),
        120,
        "el archivo debe sumar exactamente las 120 estrellas oficiales"
    );

    // 4. Volcar a disco (cuaderno con desgaste nivelado) y recargar desde cero.
    let rep = sesion.flush(&mut flash).expect("escritura ok");
    assert!(rep.is_some());

    let recargada = SaveSession::load(&mut flash).expect("lectura ok");
    assert_eq!(recargada.file().total_stars(), 120);
    assert_eq!(recargada.file().castle_secret_stars(), 7);
    assert_eq!(recargada.file().coin_score(0), 100);
    assert_eq!(recargada.file().coin_score(14), 114);

    // 5. Con 120 estrellas, entrar a `CastleGrounds` genera a Yoshi en el tejado y hablar con él
    //    otorga 100 vidas + triple salto especial con destellos (`DIALOG_169`).
    let mut r = runner_opcional();
    r.save = recargada;
    r.sim
        .entrar_en_area(LevelId::CastleGrounds, 1, r.assets.as_ref());
    r.sim
        .quests
        .reset_for_area(LevelId::CastleGrounds, 1, r.save.file());

    // Buscar a Yoshi en su coordenada real del tejado `(0, 3174, -5625)` pulsando A/B.
    r.sim.mario.pos = Vec3f::new(0.0, 3_174.0, -5_550.0);
    let mut mem = ControllerState::memoria();
    let ev = r.sim.quests.step_quests(
        LevelId::CastleGrounds,
        1,
        10,
        &mut r.sim.mario,
        &mem.siguiente(0, 0, buttons::A),
        r.save.file(),
        &mut r.sim.objects,
    );
    assert_eq!(
        r.sim.mario.num_lives, 100,
        "Yoshi debe entregar las 100 vidas"
    );
    assert!(
        r.sim.mario.special_triple_jump,
        "Yoshi debe activar el triple salto especial de 120 estrellas"
    );
    assert_eq!(ev.opened_dialog, Some(169));
}

#[test]
fn gira_final_rescate_peach_20_cursos_creditos_y_pastel_the_end() {
    let mut r = runner_opcional();
    let mut consola = Box::new(ConsolaN64::const_new());
    let mut mem = ControllerState::memoria();

    let ev0 = consola.ending.start();
    assert_eq!(ev0.music, Some(MusicTrack::EndingCutscene));
    consola.mode = ConsoleMode::Ending;
    r.sim
        .entrar_en_area(LevelId::CastleGrounds, 1, r.assets.as_ref());

    let mut vio_creditos = false;
    let mut vio_thank_you = false;
    for _ in 0..3_200 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        if out.music == Some(MusicTrack::CreditsTheme) {
            vio_creditos = true;
        }
        if out.sfx == Some(SoundEffect::MarioThankYouPlaying) {
            vio_thank_you = true;
        }
        if consola.ending.stage == EndingStage::EndingCake && consola.ending.timer > 30 {
            break;
        }
    }

    assert!(
        vio_creditos,
        "debe activar la música de créditos durante la gira de 20 niveles"
    );
    assert!(
        vio_thank_you,
        "debe reproducir 'Thank you so much a-for-to playing my game!' en cake.png"
    );
    assert_eq!(r.draw_list.backdrop, BackdropMode::EndingCake);
}

#[test]
fn blob_v4_rasteriza_logo_3d_cabeza_goddard_salas_3d_y_7_demos() {
    let Some(ruta) = blob() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };
    let mut r = HostRunner::new();
    r.cargar_assets(&ruta).expect("blob v4 válido");
    let arch = r.assets.expect("archivo cargado");
    let h = arch.header();

    assert!(
        h.version >= 4,
        "esperaba BlobHeader v4+, versión={}",
        h.version
    );
    assert_eq!(h.goddard_verts_count, 808);
    assert_eq!(h.goddard_joints_count, 19);
    assert_eq!(h.demos_count, 7);
    assert!(h.skel_models_count >= 40);
    assert!(h.anim_clips_count >= 400);

    r.renderer.set_backface_culling(true);
    r.renderer.set_early_z(true);

    let mut consola = Box::new(ConsolaN64::const_new());
    let mut mem = ControllerState::memoria();

    // Rasterizar fotograma 25 del logo 3D + copyright.
    for _ in 0..25 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        r.renderer.set_view_and_projection(out.view, out.proj);
    }
    r.renderer.begin_frame();
    r.renderer
        .draw_with_dynamic(&r.draw_list, consola.dynamic_mesh(r.assets.as_ref()));
    r.renderer.end_frame();
    assert!(
        r.renderer.stats().pixels > 1_000,
        "el logo 3D de SM64 debe pintar píxeles reales"
    );

    // Avanzar hasta la cabeza 3D elástica Goddard (fotograma 115) y rasterizar su malla deformada.
    for _ in 0..95 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[(240, 160)],
            None,
            &mut r.draw_list,
        );
        r.renderer.set_view_and_projection(out.view, out.proj);
    }
    assert!(
        consola.dynamic_mesh(r.assets.as_ref()).is_some(),
        "Goddard debe exponer su malla dinámica deformada de 808 vértices"
    );
    r.renderer.begin_frame();
    r.renderer
        .draw_with_dynamic(&r.draw_list, consola.dynamic_mesh(r.assets.as_ref()));
    r.renderer.end_frame();
    assert!(
        r.renderer.stats().triangles > 500 && r.renderer.stats().pixels > 4_000,
        "la cabeza 3D de Mario Goddard debe rasterizar sus >500 triángulos frontales"
    );
    assert_eq!(r.renderer.stats().dropped, 0);

    // Ejecutar las 7 demos completas de modo atracción sin intervención (`bitdw`, `wf`, `ccm`,
    // `bbh`, `jrb`, `hmc`, `pss`) verificando que ninguna demo ni su audio/rasterizador se cuelgue.
    let mut audio = Box::new(rm64_core::audio::AudioEngine::with_sample_rate(24_000));
    audio.set_assets(arch);
    let mut pcm = [0_i16; 512];
    let mut demos_vistas = Vec::new();
    let mut retornos_a_goddard = 0_usize;
    let mut en_demo_prev = false;
    let mut jrb_brazadas = 0_usize;
    let mut jrb_racha_brazada = 0_usize;
    let mut jrb_racha_max = 0_usize;
    let mut jrb_accion_prev = 0_u32;
    let mut wf_frames_agua = 0_usize;
    let mut cam_yaw_prev: Option<(u8, i16)> = None;
    let mut max_salto_yaw_demo = 0_u16;
    let mut inicios_demo: [(bool, Vec3f, i16); 7] = [(false, Vec3f::ZERO, 0); 7];
    let mut cam_dist_hist: (u8, f32, f32) = (0xFF, 0.0, 0.0);
    let mut oscilaciones_cam_wf_ccm = 0_usize;

    for f in 0..16_000_u32 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        if let Some(tr) = out.music {
            audio.play_music(tr);
        }
        if let Some(s) = out.sfx {
            audio.play_sfx(s);
        }
        if f.is_multiple_of(4) {
            audio.fill_interleaved_i16(&mut pcm);
        }
        let en_demo = matches!(consola.intro.phase, BootScreenPhase::DemoPlayback { .. });
        if let BootScreenPhase::DemoPlayback { demo_idx, .. } = consola.intro.phase {
            if !demos_vistas.contains(&demo_idx) {
                demos_vistas.push(demo_idx);
                if (demo_idx as usize) < inicios_demo.len() {
                    inicios_demo[demo_idx as usize] =
                        (true, r.sim.mario.pos, r.sim.mario.face_angle.0 .0);
                }
            }
            if let Some((prev_idx, prev_yaw)) = cam_yaw_prev {
                if prev_idx == demo_idx {
                    let dy = r.sim.camera.yaw.0.wrapping_sub(prev_yaw).unsigned_abs();
                    max_salto_yaw_demo = max_salto_yaw_demo.max(dy);
                }
            }
            cam_yaw_prev = Some((demo_idx, r.sim.camera.yaw.0));

            if matches!(r.sim.level.level, LevelId::Wf | LevelId::Ccm) {
                let dx = r.sim.camera.pos.x - r.sim.camera.focus.x;
                let dz = r.sim.camera.pos.z - r.sim.camera.focus.z;
                let cur_d = (dx * dx + dz * dz).sqrt();
                if cam_dist_hist.0 == demo_idx {
                    let d1 = cam_dist_hist.2 - cam_dist_hist.1;
                    let d2 = cur_d - cam_dist_hist.2;
                    if d1 * d2 < 0.0 && d1.abs() > 20.0 && d2.abs() > 20.0 {
                        oscilaciones_cam_wf_ccm += 1;
                    }
                    cam_dist_hist = (demo_idx, cam_dist_hist.2, cur_d);
                } else {
                    cam_dist_hist = (demo_idx, cur_d, cur_d);
                }
            }

            if r.sim.level.level == rm64_core::level::LevelId::Jrb {
                let act = r.sim.mario.action;
                if act == rm64_core::mario::water::ids::BREASTSTROKE {
                    if jrb_accion_prev != act {
                        jrb_brazadas += 1;
                        jrb_racha_brazada = 1;
                    } else {
                        jrb_racha_brazada += 1;
                    }
                    jrb_racha_max = jrb_racha_max.max(jrb_racha_brazada);
                } else {
                    jrb_racha_brazada = 0;
                }
                jrb_accion_prev = act;
            } else if r.sim.level.level == rm64_core::level::LevelId::Wf
                && (r.sim.mario.action & rm64_core::mario::actions::ACT_GROUP_MASK)
                    == rm64_core::mario::actions::ACT_GROUP_SUBMERGED
            {
                wf_frames_agua += 1;
            }
            let (top, bot) = r.sim.level.level.sky_gradient();
            r.renderer.set_sky_gradient(top, bot);
            r.renderer.set_skybox(
                r.sim.level.level.skybox_for_area(r.sim.level.area_index),
                r.sim.camera.yaw.0,
                r.sim.camera.sky_pitch(),
            );
            r.renderer.set_view_and_projection(out.view, out.proj);
            r.renderer.begin_frame();
            r.renderer
                .draw_with_dynamic(&r.draw_list, consola.dynamic_mesh(r.assets.as_ref()));
            r.renderer.end_frame();
        } else {
            cam_yaw_prev = None;
        }
        if en_demo_prev && !en_demo {
            retornos_a_goddard += 1;
            if demos_vistas.len() == 7 && retornos_a_goddard >= 7 {
                break;
            }
        }
        en_demo_prev = en_demo;
    }
    assert_eq!(
        demos_vistas.len(),
        7,
        "debe recorrer las 7 demos oficiales: vistas={demos_vistas:?}, fase={:?}",
        consola.intro.phase
    );
    assert!(
        retornos_a_goddard >= 7,
        "todas las demos deben terminar y regresar a Goddard: retornos={retornos_a_goddard}"
    );
    assert!(
        jrb_brazadas >= 10 && jrb_racha_max <= 16,
        "la demo de Jolly Roger Bay debe encadenar múltiples brazadas cortas: brazadas={jrb_brazadas}, racha_max={jrb_racha_max}"
    );
    assert_eq!(
        wf_frames_agua, 0,
        "la demo de Whomp's Fortress con MARIO_POS + AreaRadial no debe caer al agua: wf_frames_agua={wf_frames_agua}"
    );
    assert!(
        max_salto_yaw_demo < 0x1000,
        "Lakitu no debe dar saltos bruscos de guiñada durante las demos: max_salto={max_salto_yaw_demo:#x}"
    );
    assert!(
        oscilaciones_cam_wf_ccm <= 4,
        "Lakitu no debe oscilar diente de sierra junto a paredes en WF/CCM: oscilaciones={oscilaciones_cam_wf_ccm}"
    );

    // Verificar posición inicial `MARIO_POS` y ángulo exacto de las 7 demos oficiales US
    // (`bitdw->Bowser1`, `wf`, `ccm`, `bbh`, `jrb`, `hmc`, `pss`).
    if r.assets
        .as_ref()
        .and_then(|a| a.demos())
        .is_some_and(|d| !d.is_empty())
    {
        let esperados: [(Vec3f, i16); 7] = [
            (Vec3f::new(0.0, 307.0, 0.0), -32768),      // Bowser 1 (180°)
            (Vec3f::new(2600.0, 256.0, 5120.0), 16384), // WF (90°)
            (Vec3f::new(-1512.0, 2560.0, -2305.0), 25486), // CCM (140°)
            (Vec3f::new(666.0, -204.0, 5350.0), -32768), // BBH (180°)
            (Vec3f::new(-6750.0, 1126.0, 1482.0), 16384), // JRB (90°)
            (Vec3f::new(-7152.0, 2161.0, 7181.0), 24576), // HMC (135°)
            (Vec3f::new(5632.0, 6451.0, -5631.0), -16384), // PSS (270°)
        ];
        for (idx, &(espera_pos, espera_yaw)) in esperados.iter().enumerate() {
            let (visto, pos, yaw) = inicios_demo[idx];
            assert!(visto, "la demo #{idx} no registró inicio");
            let dist = ((pos.x - espera_pos.x).powi(2)
                + (pos.y - espera_pos.y).powi(2)
                + (pos.z - espera_pos.z).powi(2))
            .sqrt();
            assert!(
                dist <= 2.0,
                "demo #{idx} arrancó en {pos:?} en vez de MARIO_POS {espera_pos:?} (dist={dist})"
            );
            assert_eq!(
                yaw, espera_yaw,
                "demo #{idx} arrancó con yaw {yaw} en vez de {espera_yaw}"
            );
        }
    }
}

#[test]
fn camaras_outward_radial_boss_corrientes_planas_cofres_jrb_y_hud_rom_verificados() {
    use rm64_core::camera::{Camera, CameraMode};
    use rm64_core::collision::{SpatialCollisionGrid, Surface, SurfaceType};
    use rm64_core::mario::water::{perform_water_step, WaterStepState};

    // 1. `DDD 1`, `LLL 2` y `TTC 1` usan `OutwardRadial` (+180° mirando desde el eje interior hacia afuera),
    //    y `Bowser 1/2/3` usan `BossFight`.
    for (lvl, area) in [(LevelId::Ddd, 1), (LevelId::Lll, 2), (LevelId::Ttc, 1)] {
        let mode = Camera::default_mode_for_area(lvl, area);
        assert!(
            matches!(mode, CameraMode::OutwardRadial { .. }),
            "{lvl:?} área {area} debe usar OutwardRadial, obtuvo {mode:?}"
        );
    }
    let mut cam_out = Camera::new();
    cam_out.mode = Camera::default_mode_for_area(LevelId::Ttc, 1);
    cam_out.update(Vec3f::new(0.0, 0.0, 1000.0), rm64_math::Angle::ZERO);
    assert!(
        cam_out.pos.z < 900.0,
        "OutwardRadial debe situar la cámara entre el centro (0,0) y Mario (z=1000): pos={:?}",
        cam_out.pos
    );
    for lvl in [LevelId::Bowser1, LevelId::Bowser2, LevelId::Bowser3] {
        assert!(matches!(
            Camera::default_mode_for_area(lvl, 1),
            CameraMode::BossFight { .. }
        ));
    }

    // 2. `SURFACE_FLOWING_WATER` empuja en un cauce 100 % plano con las 4 velocidades N64 (28, 12, 8, 4).
    for (idx_vel, vel_esp) in [28.0_f32, 12.0, 8.0, 4.0].into_iter().enumerate() {
        let mut s = Surface::new(
            [-500, 0, -500],
            [-500, 0, 500],
            [500, 0, 0],
            SurfaceType::FLOWING_WATER,
        )
        .expect("suelo plano");
        // Rumbo `0x40` (`+X`, `90°` -> `0x4000`) e índice de velocidad `idx_vel` en el byte alto.
        s.force = ((idx_vel as u16) << 8) | 0x0040;
        let arr = [s];
        let grid = SpatialCollisionGrid::new(&arr);
        let floor_ref = grid
            .find_floor(Vec3f::new(0.0, 100.0, 0.0))
            .unwrap()
            .surface;
        let mut ws = WaterStepState {
            pos: Vec3f::new(0.0, 80.0, 0.0),
            vel: Vec3f::ZERO,
            floor: Some(floor_ref),
            floor_height: 0.0,
        };
        let _ = perform_water_step(&mut ws, &grid, 500.0);
        assert!(
            (ws.pos.x - vel_esp).abs() < 0.05 && ws.pos.z.abs() < 0.05,
            "corriente plana con force={:#06x} debía empujar +{vel_esp} en X, movió a {:?}",
            s.force,
            ws.pos
        );
    }

    // 3. Si `target/assets.bin` con ROM está disponible, verificar los 36 sprites HUD RGBA16,
    //    la sombra 3D de Mario y los cofres submarinos `0x65` de JRB.
    let r = runner_opcional();
    if let Some(ref arch) = r.assets {
        if arch.header().textures_size > 0 {
            assert!(
                rm64_assets::hud_tex::has_rom_hud(arch.tex_defs().unwrap_or(&[])),
                "tex_defs debe iniciar con el banco canónico de 36 sprites HUD RGBA16"
            );
        }
        assert!(
            arch.model(
                rm64_assets::MODEL_LEVEL_GLOBAL,
                rm64_assets::MODEL_MARIO_SHADOW
            )
            .is_some(),
            "assets.bin debe incluir el disco 3D MODEL_MARIO_SHADOW"
        );
        let cofres_jrb = arch
            .spawns_de(LevelId::Jrb as u8, 1)
            .filter(|s| s.model == 0x65)
            .count();
        let cofres_ship = arch
            .spawns_de(LevelId::Jrb as u8, 2)
            .filter(|s| s.model == 0x65)
            .count();
        assert_eq!(
            cofres_jrb, 4,
            "JRB área 1 debe instanciar sus 4 cofres 0x65"
        );
        assert_eq!(
            cofres_ship, 4,
            "JRB área 2 (barco) debe instanciar sus 4 cofres 0x65"
        );
    }
}
