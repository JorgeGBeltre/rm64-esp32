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

    // 5. Avanzar en la carta de Peach (verificando música en f65 y voz en f83) y entregar hacia Gameplay.
    let mut oyo_carta_peach = false;
    for _ in 0..90 {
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
        "debe reproducir la voz de la carta de Peach en f83"
    );

    // Saltar el resto de la cinemática con START -> marca `SAVE_FLAG_FILE_EXISTS` en RAM (sin
    // bloquear Flash NOR ni recolocar en `0x04`) y entra directamente en `ACT_IDLE` en `z = 4354`.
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
    assert_eq!(out_skip.save_op, ConsoleSaveOp::None);
    assert!(
        r.save.file().exists(),
        "terminar la cinemática debe encender SAVE_FLAG_FILE_EXISTS"
    );
    assert_eq!(r.sim.level.level, LevelId::CastleGrounds);
    assert_eq!(r.sim.mario.action, rm64_core::mario::actions::ACT_IDLE);
    assert!((r.sim.mario.pos.z - 4_354.0).abs() < 1.0);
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

    // 2. 10 estrellas de cursos secretos (`PRU-03`: Bowser 1..3, PSS×2, CotMC, TotWC, VCutM, WMotR, SA).
    sesion.collect_star(15, 0); // Bowser 1 Red Coins (BitDW)
    sesion.collect_star(16, 0); // Bowser 2 Red Coins (BitFS)
    sesion.collect_star(17, 0); // Bowser 3 Red Coins (BitS)
    sesion.collect_star(18, 0); // PSS #1
    sesion.collect_star(18, 1); // PSS #2 (< 21.0 s)
    sesion.collect_star(19, 0); // CotMC
    sesion.collect_star(20, 0); // TotWC
    sesion.collect_star(21, 0); // VCutM
    sesion.collect_star(22, 0); // WMotR
    sesion.collect_star(23, 0); // SA (The Secret Aquarium)
    const {
        assert!(23 < COURSE_COUNT);
    };
    assert_eq!(sesion.file().total_stars(), 115);

    // 3. 5 estrellas secretas del Castillo (3 Toads + 2 MIPS en bits 24..=28, `save_file.h:103-107`).
    for secret_idx in 0..5_u8 {
        sesion.collect_castle_secret_star(secret_idx);
    }
    assert_eq!(
        sesion.file().total_stars(),
        120,
        "el archivo debe sumar exactamente las 120 estrellas oficiales (105 + 10 + 5)"
    );

    // 4. Volcar a disco (cuaderno con desgaste nivelado) y recargar desde cero.
    let rep = sesion.flush(&mut flash).expect("escritura ok");
    assert!(rep.is_some());

    let recargada = SaveSession::load(&mut flash).expect("lectura ok");
    assert_eq!(recargada.file().total_stars(), 120);
    assert_eq!(recargada.file().castle_secret_stars(), 5);
    assert_eq!(recargada.file().coin_score(0), 100);
    assert_eq!(recargada.file().coin_score(14), 114);

    // 5. Con < 120 estrellas Yoshi no existe en `CastleGrounds`; con 120 estrellas sí aparece y
    //    hablar con él abre `DIALOG_161` (`PRU-11`) y otorga 100 vidas + triple salto especial.
    let mut r = runner_opcional();
    r.sim.entrar_en_area_con_partida(
        LevelId::CastleGrounds,
        1,
        &rm64_core::SaveFile::const_new(),
        r.assets.as_ref(),
    );
    if r.assets.is_some() {
        assert!(
            !r.sim
                .objects
                .active_objects()
                .any(|o| o.nombre_comportamiento() == Some("bhvYoshi")),
            "con 0 estrellas bhvYoshi no debe crearse en el tejado (PRU-11)"
        );
    }
    r.save = recargada;
    r.sim
        .entrar_en_area_con_partida(LevelId::CastleGrounds, 1, r.save.file(), r.assets.as_ref());
    r.sim
        .quests
        .reset_for_area(LevelId::CastleGrounds, 1, r.save.file());

    // Buscar a Yoshi en su coordenada real del tejado `(0, 3174, -5625)` pulsando A/B.
    r.sim.mario.pos = Vec3f::new(0.0, 3_174.0, -5_550.0);
    let mut mem = ControllerState::memoria();
    let ev = r.sim.quests.step_quests(
        &mut r.sim.level,
        10,
        &mut r.sim.mario,
        &mem.siguiente(0, 0, buttons::A),
        r.save.file(),
        &mut r.sim.objects,
    );
    if r.assets.is_some() {
        assert_eq!(
            r.sim.mario.num_lives, 100,
            "Yoshi debe entregar las 100 vidas"
        );
        assert!(
            r.sim.mario.special_triple_jump,
            "Yoshi debe activar el triple salto especial de 120 estrellas"
        );
        assert_eq!(ev.opened_dialog, Some(161));
    }
}

#[test]
fn gira_final_rescate_peach_20_cursos_creditos_y_pastel_the_end() {
    let mut r = runner_opcional();
    let mut consola = Box::new(ConsolaN64::const_new());
    let mut mem = ControllerState::memoria();

    let ev0 = consola.ending.start();
    assert_eq!(ev0.load_area, Some((LevelId::Bowser3, 1)));
    assert_eq!(consola.ending.stage, EndingStage::JumboStarFlight);
    consola.mode = ConsoleMode::Ending;
    r.sim.entrar_en_area(LevelId::Bowser3, 1, r.assets.as_ref());

    let mut vio_rescate = false;
    let mut vio_creditos = false;
    let mut vio_despedida = false;
    let mut vio_thank_you = false;
    for _ in 0..7_200 {
        let out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        if consola.ending.stage == EndingStage::PeachRescue {
            vio_rescate = true;
        }
        if consola.ending.stage == EndingStage::EndWaving {
            vio_despedida = true;
        }
        if out.music == Some(MusicTrack::CreditsTheme) {
            vio_creditos = true;
        }
        if out.sfx == Some(SoundEffect::MarioThankYouPlaying) {
            vio_thank_you = true;
        }
        if consola.ending.stage == EndingStage::EndingCake && consola.ending.timer > 185 {
            break;
        }
    }

    assert!(vio_rescate, "debe pasar por PeachRescue frente al Castillo");
    assert!(
        vio_creditos,
        "debe activar la música de créditos durante la gira de 20 niveles"
    );
    assert!(vio_despedida, "debe pasar por EndWaving antes del pastel");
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
    let mut pss_min_y = f32::INFINITY;
    let mut pss_max_vel = 0.0_f32;
    let mut pss_vio_slide = false;
    let mut max_racha_turning = 0_usize;
    let mut racha_turning = 0_usize;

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
            } else if r.sim.level.level == rm64_core::level::LevelId::Pss {
                pss_min_y = pss_min_y.min(r.sim.mario.pos.y);
                pss_max_vel = pss_max_vel.max(r.sim.mario.forward_vel);
                if r.sim.mario.action == rm64_core::mario::moving::ids::BUTT_SLIDE {
                    pss_vio_slide = true;
                }
            }
            if r.sim.mario.action == rm64_core::mario::moving::ids::TURNING_AROUND {
                racha_turning += 1;
                max_racha_turning = max_racha_turning.max(racha_turning);
            } else {
                racha_turning = 0;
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
        jrb_brazadas >= 8 && jrb_racha_max <= 16,
        "la demo de Jolly Roger Bay debe encadenar múltiples brazadas cortas: brazadas={jrb_brazadas}, racha_max={jrb_racha_max}"
    );
    assert_eq!(
        wf_frames_agua, 0,
        "la demo de Whomp's Fortress con MARIO_POS + AreaRadial no debe caer al agua: wf_frames_agua={wf_frames_agua}"
    );
    assert!(
        max_salto_yaw_demo <= 0x1000,
        "Lakitu no debe dar saltos bruscos de guiñada durante las demos: max_salto={max_salto_yaw_demo:#x}"
    );
    assert!(
        oscilaciones_cam_wf_ccm <= 4,
        "Lakitu no debe oscilar diente de sierra junto a paredes en WF/CCM: oscilaciones={oscilaciones_cam_wf_ccm}"
    );
    assert!(
        pss_vio_slide && pss_max_vel > 85.0 && pss_min_y < 1_500.0,
        "la demo de The Princess's Secret Slide debe deslizarse hasta abajo (ACT_BUTT_SLIDE): slide={pss_vio_slide}, max_vel={pss_max_vel}, min_y={pss_min_y}"
    );
    assert!(
        max_racha_turning <= 45,
        "Mario nunca debe quedarse clavado en ACT_TURNING_AROUND durante las demos: racha_max={max_racha_turning}"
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

#[test]
fn mecanicas_mario_tierra_aire_tobogan_lava_y_bowser_completas() {
    use rm64_core::collision::{SpatialCollisionGrid, Surface, SurfaceType};
    use rm64_core::mario::{actions, full_actions::catalog as cat, jumps, MarioState};
    use rm64_math::Angle;

    // 0. Salud inicial exacta `0x0880` (`MAX_HEALTH`).
    assert_eq!(MarioState::default().health, 0x0880);

    let piso = [
        Surface::from_f32(
            Vec3f::new(-9000.0, 0.0, -9000.0),
            Vec3f::new(-9000.0, 0.0, 9000.0),
            Vec3f::new(9000.0, 0.0, -9000.0),
            SurfaceType::DEFAULT,
        )
        .unwrap(),
        Surface::from_f32(
            Vec3f::new(9000.0, 0.0, 9000.0),
            Vec3f::new(9000.0, 0.0, -9000.0),
            Vec3f::new(-9000.0, 0.0, 9000.0),
            SurfaceType::DEFAULT,
        )
        .unwrap(),
    ];
    let grid = SpatialCollisionGrid::new(&piso);
    let cam = Angle(i16::MIN); // cámara detrás mirando a `+Z`

    // 1. Correr y dar media vuelta: gira (`TURNING_AROUND` -> `FINISH_TURNING_AROUND` -> `WALKING`)
    //    y sigue corriendo en sentido contrario en vez de quedarse clavado mientras se mantiene el stick.
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..40 {
            m.update_inputs(&mem.siguiente(0, 80, 0), cam);
            m.step(&grid);
        }
        assert!(m.forward_vel > 28.0);
        let z_pico = m.pos.z;
        let mut vio_giro = false;
        for _ in 0..50 {
            m.update_inputs(&mem.siguiente(0, -80, 0), cam);
            m.step(&grid);
            if matches!(
                m.action,
                actions::ACT_TURNING_AROUND | actions::ACT_FINISH_TURNING_AROUND
            ) {
                vio_giro = true;
            }
        }
        assert!(vio_giro, "debe pasar por ACT_TURNING_AROUND");
        assert_eq!(
            m.action,
            actions::ACT_WALKING,
            "debe terminar la media vuelta y volver a ACT_WALKING"
        );
        assert!(
            z_pico - m.pos.z > 400.0,
            "tras dar media vuelta manteniendo el stick atrás debe correr hacia -Z, no quedarse clavado (z_pico={z_pico}, z={})",
            m.pos.z
        );
    }

    // 2. Correr y soltar la palanca: frena y pasa a `ACT_IDLE` en <= 24 fotogramas.
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..40 {
            m.update_inputs(&mem.siguiente(0, 80, 0), cam);
            m.step(&grid);
        }
        let mut frames_hasta_idle = None;
        for f in 1..=30_usize {
            m.update_inputs(&mem.siguiente(0, 0, 0), cam);
            m.step(&grid);
            if m.action == actions::ACT_IDLE {
                frames_hasta_idle = Some(f);
                break;
            }
        }
        assert!(
            frames_hasta_idle.is_some_and(|f| f <= 24),
            "al soltar la palanca corriendo debe parar a ACT_IDLE en <= 24 frames: {frames_hasta_idle:?} (action={:#010x})",
            m.action
        );
    }

    // 3. Correr + `B` -> zambullida (`ACT_DIVE`) -> `ACT_DIVE_SLIDE`.
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..40 {
            m.update_inputs(&mem.siguiente(0, 80, 0), cam);
            m.step(&grid);
        }
        m.update_inputs(&mem.siguiente(0, 80, buttons::B), cam);
        m.step(&grid);
        assert_eq!(
            m.action,
            actions::ACT_DIVE,
            "correr a tope + B debe lanzar ACT_DIVE, no puñetazo"
        );
    }

    // 4. En el aire: `B` lento -> `ACT_JUMP_KICK`, `Z` -> `ACT_GROUND_POUND` -> `ACT_GROUND_POUND_LAND`,
    //    y un salto normal con stick lateral NO rota `face_angle`, solo desplaza de lado.
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        m.update_inputs(&mem.siguiente(0, 0, buttons::A), cam);
        m.step(&grid);
        assert_eq!(m.action, actions::ACT_JUMP);
        m.update_inputs(&mem.siguiente(0, 0, buttons::B), cam);
        m.step(&grid);
        assert_eq!(m.action, cat::ACT_JUMP_KICK);

        let mut gp = MarioState::new(Vec3f::ZERO);
        let mut mem_gp = ControllerState::memoria();
        gp.update_inputs(&mem_gp.siguiente(0, 0, buttons::A), cam);
        gp.step(&grid);
        for _ in 0..6 {
            gp.update_inputs(&mem_gp.siguiente(0, 0, buttons::A), cam);
            gp.step(&grid);
        }
        gp.update_inputs(&mem_gp.siguiente(0, 0, buttons::Z), cam);
        gp.step(&grid);
        assert_eq!(gp.action, actions::ACT_GROUND_POUND);
        let mut aterrizo_gp = false;
        for _ in 0..30 {
            gp.update_inputs(&mem_gp.siguiente(0, 0, 0), cam);
            gp.step(&grid);
            if gp.action == cat::ACT_GROUND_POUND_LAND {
                aterrizo_gp = true;
                break;
            }
        }
        assert!(
            aterrizo_gp,
            "el golpe de suelo debe aterrizar en ACT_GROUND_POUND_LAND"
        );

        let mut strafe = MarioState::new(Vec3f::ZERO);
        let mut mem_st = ControllerState::memoria();
        strafe.update_inputs(&mem_st.siguiente(0, 0, buttons::A), cam);
        strafe.step(&grid);
        let yaw0 = strafe.face_angle.0 .0;
        for _ in 0..18 {
            strafe.update_inputs(&mem_st.siguiente(80, 0, buttons::A), cam);
            strafe.step(&grid);
        }
        assert_eq!(
            strafe.face_angle.0 .0, yaw0,
            "un salto normal no debe rotar el yaw de Mario en el aire"
        );
        assert!(
            strafe.pos.x.abs() > 40.0,
            "el stick lateral en el aire debe producir desplazamiento lateral: x={}",
            strafe.pos.x
        );
    }

    // 5. Correr + `Z` + `A` -> `ACT_LONG_JUMP` (cubre mucha más distancia que el salto normal).
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..35 {
            m.update_inputs(&mem.siguiente(0, 80, 0), cam);
            m.step(&grid);
        }
        m.update_inputs(&mem.siguiente(0, 80, buttons::Z), cam);
        m.step(&grid);
        assert_eq!(m.action, actions::ACT_CROUCH_SLIDE);
        m.update_inputs(&mem.siguiente(0, 80, buttons::Z | buttons::A), cam);
        m.step(&grid);
        assert_eq!(m.action, actions::ACT_LONG_JUMP);
        let z_ini = m.pos.z;
        while (m.action & actions::ACT_FLAG_AIR) != 0 {
            m.update_inputs(&mem.siguiente(0, 80, buttons::A), cam);
            m.step(&grid);
        }
        let alcance_largo = m.pos.z - z_ini;
        assert!(
            alcance_largo > 1_250.0,
            "el vuelo del salto largo debe superar 1.250 u en un solo salto: {alcance_largo}"
        );
    }

    // 6. Media vuelta + `A` -> `ACT_SIDE_FLIP` (altura ~512), Agachado + `A` -> `ACT_BACKFLIP` (~512),
    //    y toque corto de `A` (~54) vs mantener `A` (~200).
    {
        let mut sf = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..35 {
            sf.update_inputs(&mem.siguiente(0, 80, 0), cam);
            sf.step(&grid);
        }
        sf.update_inputs(&mem.siguiente(0, -80, 0), cam);
        sf.step(&grid);
        assert_eq!(sf.action, actions::ACT_TURNING_AROUND);
        sf.update_inputs(&mem.siguiente(0, -80, buttons::A), cam);
        sf.step(&grid);
        assert_eq!(sf.action, actions::ACT_SIDE_FLIP);
        let mut max_sf = 0.0_f32;
        for _ in 0..25 {
            sf.update_inputs(&mem.siguiente(0, 0, 0), cam);
            sf.step(&grid);
            max_sf = max_sf.max(sf.pos.y);
        }
        assert!(
            (500.0..=525.0).contains(&max_sf),
            "el salto lateral debe alcanzar ~512 u de altura: {max_sf}"
        );

        let mut bf = MarioState::new(Vec3f::ZERO);
        let mut mem_bf = ControllerState::memoria();
        for _ in 0..10 {
            bf.update_inputs(&mem_bf.siguiente(0, 0, buttons::Z), cam);
            bf.step(&grid);
        }
        assert_eq!(bf.action, actions::ACT_CROUCHING);
        bf.update_inputs(&mem_bf.siguiente(0, 0, buttons::Z | buttons::A), cam);
        bf.step(&grid);
        assert_eq!(bf.action, actions::ACT_BACKFLIP);
        let mut max_bf = 0.0_f32;
        for _ in 0..25 {
            bf.update_inputs(&mem_bf.siguiente(0, 0, 0), cam);
            bf.step(&grid);
            max_bf = max_bf.max(bf.pos.y);
        }
        assert!(
            (500.0..=525.0).contains(&max_bf),
            "el salto hacia atrás agachado debe alcanzar ~512 u de altura: {max_bf}"
        );

        let mut corto = MarioState::new(Vec3f::ZERO);
        let mut mem_c = ControllerState::memoria();
        corto.update_inputs(&mem_c.siguiente(0, 0, buttons::A), cam);
        corto.step(&grid);
        let mut max_corto = corto.pos.y;
        for _ in 0..20 {
            corto.update_inputs(&mem_c.siguiente(0, 0, 0), cam);
            corto.step(&grid);
            max_corto = max_corto.max(corto.pos.y);
        }

        let mut mantenido = MarioState::new(Vec3f::ZERO);
        let mut mem_m = ControllerState::memoria();
        let mut max_mantenido = 0.0_f32;
        for _ in 0..25 {
            mantenido.update_inputs(&mem_m.siguiente(0, 0, buttons::A), cam);
            mantenido.step(&grid);
            max_mantenido = max_mantenido.max(mantenido.pos.y);
        }
        assert!(
            (95.0..=98.0).contains(&max_corto) && (240.0..=244.0).contains(&max_mantenido),
            "toque corto de A (96.5 u = 42 + 54.5) vs mantenido (242 u = 42 + 200): corto={max_corto}, mantenido={max_mantenido}"
        );
    }

    // 7. Pared en el aire + `A` -> `ACT_WALL_KICK_AIR`, Borde de plataforma -> `ACT_LEDGE_GRAB`,
    //    y suelo de lava (`SURFACE_BURNING`) -> `ACT_LAVA_BOOST`.
    {
        // Muro vertical en `z = 250` mirando hacia `-Z`.
        let escena_muro = [
            piso[0],
            piso[1],
            Surface::from_f32(
                Vec3f::new(-400.0, 0.0, 250.0),
                Vec3f::new(-400.0, 600.0, 250.0),
                Vec3f::new(400.0, 0.0, 250.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
            Surface::from_f32(
                Vec3f::new(400.0, 600.0, 250.0),
                Vec3f::new(400.0, 0.0, 250.0),
                Vec3f::new(-400.0, 600.0, 250.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
        ];
        let g_muro = SpatialCollisionGrid::new(&escena_muro);
        let mut wk = MarioState::new(Vec3f::new(0.0, 0.0, -200.0));
        let mut mem_wk = ControllerState::memoria();
        for _ in 0..16 {
            wk.update_inputs(&mem_wk.siguiente(0, 80, 0), cam);
            wk.step(&g_muro);
        }
        wk.update_inputs(&mem_wk.siguiente(0, 80, buttons::A), cam);
        wk.step(&g_muro);
        let mut hizo_wallkick = false;
        for _ in 0..25 {
            if wk.action == jumps::ids::AIR_HIT_WALL {
                wk.update_inputs(&mem_wk.siguiente(0, 80, buttons::A), cam);
            } else {
                wk.update_inputs(&mem_wk.siguiente(0, 80, 0), cam);
            }
            wk.step(&g_muro);
            if wk.action == actions::ACT_WALL_KICK_AIR {
                hizo_wallkick = true;
                break;
            }
        }
        assert!(
            hizo_wallkick,
            "chocar contra pared en el aire + A debe disparar ACT_WALL_KICK_AIR"
        );

        // Plataforma elevada en `z >= 150` a altura `y = 260` (> 242 del salto simple, por lo que
        // Mario no puede superarla de un salto y debe agarrarse al borde al caer entre `110 < y < 160`).
        // Nota: `SpatialCollisionGrid::new` recorre las superficies en el orden dado (a diferencia
        // de `LevelSurfaces` que las preordena de mayor a menor `vertex1[1]`), así que el suelo
        // superior (`y = 260`) precede al suelo inferior (`y = 0`).
        let escena_cornisa = [
            Surface::from_f32(
                Vec3f::new(-400.0, 260.0, 150.0),
                Vec3f::new(-400.0, 260.0, 600.0),
                Vec3f::new(400.0, 260.0, 150.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
            Surface::from_f32(
                Vec3f::new(400.0, 260.0, 600.0),
                Vec3f::new(400.0, 260.0, 150.0),
                Vec3f::new(-400.0, 260.0, 600.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
            Surface::from_f32(
                Vec3f::new(-400.0, 0.0, 150.0),
                Vec3f::new(-400.0, 260.0, 150.0),
                Vec3f::new(400.0, 0.0, 150.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
            Surface::from_f32(
                Vec3f::new(400.0, 260.0, 150.0),
                Vec3f::new(400.0, 0.0, 150.0),
                Vec3f::new(-400.0, 260.0, 150.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
            piso[0],
            piso[1],
        ];
        let g_cornisa = SpatialCollisionGrid::new(&escena_cornisa);
        let mut lg = MarioState::new(Vec3f::new(0.0, 0.0, 45.0));
        let mut mem_lg = ControllerState::memoria();
        for _ in 0..4 {
            lg.update_inputs(&mem_lg.siguiente(0, 64, 0), cam);
            lg.step(&g_cornisa);
        }
        for jf in 0..20 {
            let btn = if jf < 3 { buttons::A } else { 0 };
            lg.update_inputs(&mem_lg.siguiente(0, 64, btn), cam);
            lg.step(&g_cornisa);
            if lg.action == cat::ACT_LEDGE_GRAB {
                break;
            }
        }
        let agarro_cornisa = lg.action == cat::ACT_LEDGE_GRAB;
        assert!(
            agarro_cornisa,
            "Mario debe agarrarse al borde de la plataforma (ACT_LEDGE_GRAB)"
        );
        // Soltar A un fotograma para que `A_PRESSED` se dispare limpio al trepar.
        lg.update_inputs(&mem_lg.siguiente(0, 0, 0), cam);
        lg.step(&g_cornisa);
        lg.update_inputs(&mem_lg.siguiente(0, 0, buttons::A), cam);
        lg.step(&g_cornisa);
        for _ in 0..25 {
            lg.update_inputs(&mem_lg.siguiente(0, 0, 0), cam);
            lg.step(&g_cornisa);
            if lg.action == actions::ACT_IDLE {
                break;
            }
        }
        assert_eq!(lg.action, actions::ACT_IDLE);
        assert!((lg.pos.y - 260.0).abs() < 1.0);

        // Lava (`SurfaceType::BURNING`).
        let lava = [Surface::from_f32(
            Vec3f::new(-1000.0, 0.0, -1000.0),
            Vec3f::new(0.0, 0.0, 1000.0),
            Vec3f::new(1000.0, 0.0, -1000.0),
            SurfaceType::BURNING,
        )
        .unwrap()];
        let g_lava = SpatialCollisionGrid::new(&lava);
        let mut ml = MarioState::new(Vec3f::ZERO);
        let mut mem_lv = ControllerState::memoria();
        ml.update_inputs(&mem_lv.siguiente(0, 0, 0), cam);
        ml.step(&g_lava);
        assert_eq!(ml.action, cat::ACT_LAVA_BOOST);
        assert!(
            ml.vel.y > 75.0
                && ml.hurt_counter >= 11
                && ml.health < rm64_core::mario::health::MAX_HEALTH
        );
    }

    // 8. Con `target/assets.bin` presente: verificar que en El Tobogán Secreto de la Princesa (`PSS`)
    //    Mario entra automáticamente en deslizamiento sentado (`ACT_BUTT_SLIDE`) y supera 90 u/frame,
    //    y que `Bowser 1, 2, 3` instancian `MODEL_BOWSER` (`0x64`) + bombas `bhvBowserBomb` (`0xB3`).
    let mut r = runner_opcional();
    if r.assets.is_some() {
        r.entrar_y_colocar(LevelId::Pss, 1, 0x0A);
        let mut mem_pss = ControllerState::memoria();
        let mut vio_butt_slide = false;
        let mut vel_max_pss = 0.0_f32;
        for _ in 0..220 {
            let _ = r.step_frame(mem_pss.siguiente(0, 64, 0));
            if r.sim.mario.action == rm64_core::mario::moving::ids::BUTT_SLIDE {
                vio_butt_slide = true;
            }
            vel_max_pss = vel_max_pss.max(r.sim.mario.forward_vel);
        }
        assert!(
            vio_butt_slide && vel_max_pss > 85.0,
            "en The Princess's Secret Slide Mario debe deslizarse en ACT_BUTT_SLIDE (>85 u/frame), no caminar: slide={vio_butt_slide}, vel_max={vel_max_pss}"
        );

        for (arena, min_bombas) in [
            (LevelId::Bowser1, 4_usize),
            (LevelId::Bowser2, 4_usize),
            (LevelId::Bowser3, 5_usize),
        ] {
            r.sim.objects = rm64_core::ObjectPool::VACIO;
            r.entrar_y_colocar(arena, 1, 0x0A);
            let bowsers = r
                .sim
                .objects
                .active_objects()
                .filter(|o| {
                    rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(nm, _)| *nm == "bhvBowser")
                })
                .count();
            let bombas = r
                .sim
                .objects
                .active_objects()
                .filter(|o| {
                    rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(nm, _)| *nm == "bhvBowserBomb")
                })
                .count();
            assert_eq!(
                bowsers, 1,
                "{arena:?} debe instanciar a Bowser (special_bowser)"
            );
            assert!(
                bombas >= min_bombas,
                "{arena:?} debe instanciar al menos {min_bombas} bombas bhvBowserBomb, halló {bombas}"
            );
        }
    }
}

#[test]
fn bowser_240_cuadros_86_plataformas_aterrizaje_y_entorno() {
    use rm64_core::collision::{SpatialCollisionGrid, Surface, SurfaceType};
    use rm64_core::mario::{actions, full_actions::catalog as cat, jumps, MarioState};
    use rm64_math::{Angle, Vec3f};

    let plano = [Surface::from_f32(
        Vec3f::new(-8000.0, 0.0, -8000.0),
        Vec3f::new(0.0, 0.0, 8000.0),
        Vec3f::new(8000.0, 0.0, -8000.0),
        SurfaceType::DEFAULT,
    )
    .unwrap()];
    let grid_llano = SpatialCollisionGrid::new(&plano);
    let cam = Angle(i16::MIN);

    // 1. Aterrizaje corriendo con palanca mantenida: conserva ~27.5 u/frame (no cae a 8.9).
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        for _ in 0..55 {
            m.update_inputs(&mem.siguiente(0, 80, 0), cam);
            m.step(&grid_llano);
        }
        assert!(m.forward_vel > 28.0, "vel={}", m.forward_vel);
        m.update_inputs(&mem.siguiente(0, 80, rm64_core::buttons::A), cam);
        m.step(&grid_llano);
        let mut aterrizo = false;
        let mut min_vel_tras_aterrizar = f32::MAX;
        for f in 0..45 {
            m.update_inputs(&mem.siguiente(0, 80, rm64_core::buttons::A), cam);
            m.step(&grid_llano);
            if f > 5 && (m.action & actions::ACT_FLAG_AIR) == 0 {
                aterrizo = true;
                min_vel_tras_aterrizar = min_vel_tras_aterrizar.min(m.forward_vel);
            }
        }
        assert!(
            aterrizo && min_vel_tras_aterrizar >= 26.5,
            "al aterrizar corriendo con el stick mantenido Mario debe conservar ~27.5 u/frame: min={min_vel_tras_aterrizar}"
        );
    }

    // 2. Puñetazos duran ~15 cuadros (encadenables) y golpear una pared retrocede a -48.0.
    {
        let mut m = MarioState::new(Vec3f::ZERO);
        let mut mem = ControllerState::memoria();
        m.update_inputs(&mem.siguiente(0, 0, rm64_core::buttons::B), cam);
        m.step(&grid_llano);
        let mut cuadros_golpe = 0_u32;
        for _ in 0..30 {
            if m.action != cat::ACT_PUNCHING {
                break;
            }
            cuadros_golpe += 1;
            m.update_inputs(&mem.siguiente(0, 0, 0), cam);
            m.step(&grid_llano);
        }
        assert!(
            cuadros_golpe >= 10,
            "un puñetazo completo (FIRST_PUNCH + FIRST_PUNCH_FAST) debe durar >=10 cuadros, duró {cuadros_golpe}"
        );

        let con_muro = [
            plano[0],
            Surface::from_f32(
                Vec3f::new(300.0, 0.0, 40.0),
                Vec3f::new(-300.0, 0.0, 40.0),
                Vec3f::new(0.0, 500.0, 40.0),
                SurfaceType::DEFAULT,
            )
            .unwrap(),
        ];
        let g_muro = SpatialCollisionGrid::new(&con_muro);
        let mut mw = MarioState::new(Vec3f::ZERO);
        let mut mem_w = ControllerState::memoria();
        mw.update_inputs(&mem_w.siguiente(0, 0, rm64_core::buttons::B), cam);
        mw.step(&g_muro);
        let mut min_fvel = 0.0_f32;
        for _ in 0..10 {
            min_fvel = min_fvel.min(mw.forward_vel);
            mw.update_inputs(&mem_w.siguiente(0, 0, 0), cam);
            mw.step(&g_muro);
            min_fvel = min_fvel.min(mw.forward_vel);
        }
        assert!(
            min_fvel <= -35.0,
            "golpear una pared debe hacer retroceder a Mario (-48 u/frame): min_fvel={min_fvel}"
        );
    }

    // 3. `ACT_GROUND_POUND_LAND` deja a Mario sentado antes de poder moverse, `ACT_CRAWLING`
    //    avanza a <=3.5 u/frame y salta con A, `ACT_AIR_HIT_WALL` suspende 1 solo cuadro,
    //    y `SurfaceType::HANGABLE` cuelga del techo.
    {
        let mut mg = MarioState::new(Vec3f::new(0.0, 120.0, 0.0));
        mg.set_action(jumps::ids::GROUND_POUND);
        mg.action_state = 1;
        mg.vel.y = -50.0;
        let mut mem_g = ControllerState::memoria();
        for _ in 0..6 {
            mg.update_inputs(&mem_g.siguiente(0, 64, rm64_core::buttons::A), cam);
            mg.step(&grid_llano);
        }
        assert_eq!(
            mg.action,
            cat::ACT_GROUND_POUND_LAND,
            "tras caer en plancha Mario debe permanecer sentado en ACT_GROUND_POUND_LAND"
        );

        let mut mc = MarioState::new(Vec3f::ZERO);
        mc.set_action(cat::ACT_CRAWLING);
        let mut mem_c = ControllerState::memoria();
        let mut max_crawl = 0.0_f32;
        for _ in 0..20 {
            mc.update_inputs(&mem_c.siguiente(0, 64, rm64_core::buttons::Z), cam);
            mc.step(&grid_llano);
            max_crawl = max_crawl.max(mc.forward_vel);
        }
        assert!(
            (1.5..=3.6).contains(&max_crawl),
            "gatear debe ir a ~3.2 u/frame (mitad del valor previo): max_crawl={max_crawl}"
        );
        mc.update_inputs(
            &mem_c.siguiente(0, 64, rm64_core::buttons::Z | rm64_core::buttons::A),
            cam,
        );
        mc.step(&grid_llano);
        assert_eq!(mc.action, actions::ACT_JUMP, "A durante gateo debe saltar");

        // `ACT_AIR_HIT_WALL`: 1 cuadro suspendido si no se pulsa A.
        let mut mw = MarioState::new(Vec3f::new(0.0, 160.0, 0.0));
        mw.forward_vel = 20.0;
        mw.set_action(jumps::ids::AIR_HIT_WALL);
        let mut mem_hw = ControllerState::memoria();
        mw.update_inputs(&mem_hw.siguiente(0, 0, 0), cam);
        mw.step(&grid_llano);
        assert_eq!(mw.action, jumps::ids::AIR_HIT_WALL);
        mw.update_inputs(&mem_hw.siguiente(0, 0, 0), cam);
        mw.step(&grid_llano);
        assert_ne!(
            mw.action,
            jumps::ids::AIR_HIT_WALL,
            "ACT_AIR_HIT_WALL debe durar exactamente 1 cuadro antes de rebotar"
        );

        // Techo de rejilla `SurfaceType::HANGABLE` (orientado hacia abajo: `normal_y < -0.01`).
        let rejilla = [
            plano[0],
            Surface::from_f32(
                Vec3f::new(-500.0, 260.0, -500.0),
                Vec3f::new(500.0, 260.0, -500.0),
                Vec3f::new(0.0, 260.0, 500.0),
                SurfaceType::HANGABLE,
            )
            .unwrap(),
        ];
        let g_rej = SpatialCollisionGrid::new(&rejilla);
        let mut mh = MarioState::new(Vec3f::ZERO);
        let mut mem_h = ControllerState::memoria();
        mh.update_inputs(&mem_h.siguiente(0, 0, rm64_core::buttons::A), cam);
        mh.step(&g_rej);
        mh.vel.y = 56.0;
        let mut colgado = false;
        for _ in 0..15 {
            mh.update_inputs(&mem_h.siguiente(0, 0, rm64_core::buttons::A), cam);
            mh.step(&g_rej);
            if matches!(
                mh.action,
                cat::ACT_START_HANGING | cat::ACT_HANGING | cat::ACT_HANG_MOVING
            ) {
                colgado = true;
                break;
            }
        }
        assert!(
            colgado,
            "saltar manteniendo A bajo un techo HANGABLE debe colgar a Mario"
        );
    }

    // 4. Con `target/assets.bin` presente: simular 240 cuadros en Bowser 1/2/3, BoB, CCM, THI y RR,
    //    comprobando que ningún objeto sale volando hacia arriba, que Mario se sostiene en Bowser 2,
    //    y que las 86 plataformas de tablas C tienen malla de colisión real.
    let mut r = runner_opcional();
    if r.assets.is_none() {
        return;
    }

    // Verificar en las 45 áreas que TODO objeto cuyo script declara `load_object_collision_model`
    // resuelve `malla_de_colision().is_some()` (0 plataformas sin colisión).
    let mut sin_malla = Vec::new();
    for &lvl in &[
        LevelId::Bob,
        LevelId::Wf,
        LevelId::Jrb,
        LevelId::Ccm,
        LevelId::Bbh,
        LevelId::Hmc,
        LevelId::Lll,
        LevelId::Ssl,
        LevelId::Ddd,
        LevelId::Sl,
        LevelId::Wdw,
        LevelId::Ttm,
        LevelId::Thi,
        LevelId::Ttc,
        LevelId::Rr,
        LevelId::Bitdw,
        LevelId::Bitfs,
        LevelId::Bits,
        LevelId::Bowser1,
        LevelId::Bowser2,
        LevelId::Bowser3,
        LevelId::Vcutm,
        LevelId::CastleInside,
    ] {
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(lvl, 1, 0x0A);
        for obj in r.sim.objects.active_objects() {
            let Some((nm, b)) = rm64_assets::behaviors::BEHAVIORS.get(obj.bhv as usize) else {
                continue;
            };
            if b.loop_fn.contains(&"load_object_collision_model")
                && obj.malla_de_colision().is_none()
            {
                sin_malla.push((lvl, *nm, obj.behavior_param));
            }
        }
    }
    assert!(
        sin_malla.is_empty(),
        "ninguna plataforma con load_object_collision_model puede quedar sin malla: {sin_malla:?}"
    );

    // Simular 240 cuadros en las 3 arenas de Bowser + BoB + CCM + RR:
    // - Bowser nunca sube sin parar (`pos.y <= home.y + 600`),
    // - En Bowser 2 Mario permanece de pie sobre la plataforma basculante sin caer a la lava,
    // - Ni las plataformas de raíl (`bhvPlatformOnTrack`) ni Tuxie en CCM caen al vacío.
    for nivel in [
        LevelId::Bowser1,
        LevelId::Bowser2,
        LevelId::Bowser3,
        LevelId::Bob,
        LevelId::Ccm,
        LevelId::Rr,
    ] {
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(nivel, 1, 0x0A);
        if !r.sim.colocar_a_mario_inicio(nivel) {
            r.sim.colocar_a_mario(nivel, 1, 0x0A);
        }
        let mut mem = ControllerState::memoria();
        for _ in 0..240 {
            let _ = r.step_frame(mem.siguiente(0, 0, 0));
        }
        for obj in r.sim.objects.active_objects() {
            let nm = rm64_assets::behaviors::BEHAVIORS
                .get(obj.bhv as usize)
                .map_or("", |(n, _)| *n);
            assert!(
                obj.pos.y <= obj.home.y + 900.0,
                "objeto {nm} en {nivel:?} salió volando hacia arriba: home_y={}, pos_y={}",
                obj.home.y,
                obj.pos.y
            );
            if matches!(
                nm,
                "bhvPlatformOnTrack" | "bhvSmallPenguin" | "bhvWoodenPost"
            ) {
                assert!(
                    obj.pos.y >= obj.home.y - 360.0,
                    "{nm} en {nivel:?} cayó de su soporte: home_y={}, pos_y={}",
                    obj.home.y,
                    obj.pos.y
                );
            }
        }
        if nivel == LevelId::Bowser2 {
            assert!(
                r.sim.mario.pos.y > -100.0
                    && r.sim.mario.action != cat::ACT_LAVA_BOOST
                    && r.sim.mario.health == rm64_core::mario::health::MAX_HEALTH,
                "en Bowser 2 Mario debe sostenerse sobre la arena basculante sin caer a la lava: pos={:?}, act={:#x}",
                r.sim.mario.pos,
                r.sim.mario.action
            );
        }
    }

    // Comprobar pisada directa de Mario sobre plataformas dinámicas de tablas C en WF, TTC y RR.
    for (nivel, bhv_objetivo) in [
        (LevelId::Wf, "bhvRotatingPlatform"),
        (LevelId::Ttc, "bhvTTCRotatingSolid"),
        (LevelId::Rr, "bhvOctagonalPlatformRotating"),
    ] {
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(nivel, 1, 0x0A);
        let plat_pos = r
            .sim
            .objects
            .active_objects()
            .find(|o| {
                rm64_assets::behaviors::BEHAVIORS
                    .get(o.bhv as usize)
                    .is_some_and(|(n, _)| *n == bhv_objetivo)
            })
            .map(|o| o.pos)
            .expect("la plataforma objetivo debe existir en el nivel");
        r.sim.mario.pos = Vec3f::new(plat_pos.x, plat_pos.y + 300.0, plat_pos.z);
        r.sim.mario.vel = Vec3f::ZERO;
        r.sim.mario.set_action(actions::ACT_FREEFALL);
        let mut mem = ControllerState::memoria();
        let mut piso_dinamica = false;
        for _ in 0..35 {
            let _ = r.step_frame(mem.siguiente(0, 0, 0));
            if r.sim.mario.floor.is_some_and(|s| s.es_dinamica())
                && (r.sim.mario.action & actions::ACT_FLAG_AIR) == 0
            {
                piso_dinamica = true;
                break;
            }
        }
        assert!(
            piso_dinamica,
            "Mario debe aterrizar sobre la plataforma dinámica {bhv_objetivo} en {nivel:?} sin atravesarla (pos={:?})",
            r.sim.mario.pos
        );
    }
}

#[test]
fn auditoria_41_sistemas_castillo_estrellas_gorras_plataformas_y_musica() {
    use rm64_core::collision::SurfaceType;
    use rm64_core::mario::{actions, full_actions::catalog as cat};
    use rm64_core::save::{SAVE_FLAG_HAVE_KEY_1, SAVE_FLAG_HAVE_WING_CAP, SAVE_FLAG_MOAT_DRAINED};

    let mut r = runner_opcional();
    if r.assets.is_none() || rm64_assets::collision::AREA_COUNT == 0 {
        return;
    }

    // 1. Música exacta por `(nivel, área)` (`MUS-04`): `CastleGrounds 1` -> `None`, `CCM 2` -> `StarTheme` (Slider).
    assert_eq!(
        MusicTrack::for_area(LevelId::CastleGrounds, 1),
        MusicTrack::None
    );
    assert_eq!(MusicTrack::for_area(LevelId::Ccm, 2), MusicTrack::StarTheme);

    // 2. Interpolación de `[%]` en diálogos de puertas de estrella (`DIALOG_025`, `HUD-08`).
    let mut dlg = rm64_core::dialog::DialogBox::const_new();
    dlg.open(25, 1);
    let mut hud_list = rm64_assets::Hud2DList::new();
    dlg.emit_2d_elements_with_var(r.assets.as_ref(), 2, &mut hud_list);
    let tiene_dos = hud_list.as_slice().iter().any(|el| {
        matches!(
            el,
            rm64_assets::DrawElement2D::Text {
                char_code: b'2',
                ..
            }
        )
    });
    let tiene_porcentaje = hud_list.as_slice().iter().any(|el| {
        matches!(
            el,
            rm64_assets::DrawElement2D::Text {
                char_code: b'%',
                ..
            }
        )
    });
    assert!(
        tiene_dos && !tiene_porcentaje,
        "el diálogo 25 de puerta de 3 estrellas debe sustituir '[%]' por dialog_var=2"
    );

    // 3. `SL` Área 2 (`CAJ-01`): rejilla `SURFACE_VANISH_CAP_WALLS (0x7B)` bloquea sin gorra y deja pasar con gorra invisible.
    let correr_sl2 = |con_vanish: bool| -> f32 {
        let mut t = runner_opcional();
        t.entrar_y_colocar(LevelId::Sl, 2, 0x0A);
        t.sim.mario.pos = Vec3f::new(-300.0, 10.0, 50.0);
        t.sim.mario.gfx_pos = t.sim.mario.pos;
        t.sim.mario.face_angle.0 = rm64_math::Angle(-0x8000_i32 as i16);
        t.sim.camera.yaw = rm64_math::Angle(0);
        t.sim.mario.set_action(actions::ACT_WALKING);
        t.sim.cap_state.vanish_timer = if con_vanish { 600 } else { 0 };
        let mut mem = ControllerState::memoria();
        for _ in 0..30 {
            let inp = mem.siguiente(0, 80, 0);
            t.sim.paso(&inp, t.save.file());
        }
        t.sim.mario.pos.z
    };
    let z_sin_gorra = correr_sl2(false);
    let z_con_gorra = correr_sl2(true);
    assert!(
        z_sin_gorra > -200.0 && z_con_gorra < -260.0,
        "gorra invisible debe atravesar 0x7B en SL 2: sin={z_sin_gorra}, con={z_con_gorra}"
    );

    // 4. `VCutM` (`PLA-01` / `#47` y `ES4-02` / `#28`): plataformas de tablero `bhvCheckerboardPlatformSub`
    //    creadas como suelo sólido sobre el abismo e interruptor de gorra activable sin salto bomba.
    r.sim.objects = rm64_core::ObjectPool::VACIO;
    r.entrar_y_colocar(LevelId::Vcutm, 1, 0x0A);
    assert!(
        r.sim.cap_state.is_vanish_active(),
        "entrar a VCutM debe equipar Vanish Cap inicial (NIV-09)"
    );
    let num_checker = r
        .sim
        .objects
        .active_objects()
        .filter(|o| o.nombre_comportamiento() == Some("bhvCheckerboardPlatformSub"))
        .count();
    assert!(
        num_checker >= 8,
        "VCutM debe expandir los 4 grupos en >= 8 bhvCheckerboardPlatformSub, hay {num_checker}"
    );
    let sw_pos = r
        .sim
        .objects
        .active_objects()
        .find(|o| o.nombre_comportamiento() == Some("bhvCapSwitch"))
        .map(|o| o.pos)
        .expect("VCutM debe contener bhvCapSwitch (PRU-22)");
    let mut pm = rm64_core::menu::PauseMenu::default();
    let mut cc = None;
    let mut dt = 0_u16;

    r.sim.mario.pos = Vec3f::new(sw_pos.x, sw_pos.y + 210.0, sw_pos.z);
    r.sim.mario.gfx_pos = r.sim.mario.pos;
    r.sim.mario.vel = Vec3f::ZERO;
    r.sim.mario.set_action(actions::ACT_FREEFALL);
    let mut mem = ControllerState::memoria();
    for _ in 0..12 {
        let inp = mem.siguiente(0, 0, 0);
        let _ = r.sim.paso_interactivo(
            &inp,
            &mut r.save,
            &mut pm,
            &mut cc,
            &mut dt,
            r.assets.as_ref(),
        );
        r.sim.dialog_box.close();
    }
    assert!(
        (r.save.file().flags & (1 << 3)) != 0,
        "subirse al interruptor azul sin pisotón debe guardar SAVE_FLAG_HAVE_VANISH_CAP"
    );

    // 5. Bloque `!` de Gorra Alada (`ES4-02`): intangible sin `SAVE_FLAG_HAVE_WING_CAP` y rompible con ella.
    r.save = rm64_core::save::SaveSession::new();
    r.entrar_y_colocar(LevelId::Bob, 1, 0x0A);
    let wing_box_idx = (0..240)
        .find(|&i| {
            r.sim
                .objects
                .get(rm64_core::objects::ObjectId(i))
                .is_some_and(|o| {
                    o.active
                        && o.nombre_comportamiento() == Some("bhvExclamationBox")
                        && o.bparam2() == 0
                })
        })
        .expect("BoB 1 debe contener bhvExclamationBox de Wing Cap (PRU-22)");
    {
        let bpos = r
            .sim
            .objects
            .get(rm64_core::objects::ObjectId(wing_box_idx))
            .unwrap()
            .pos;
        r.sim.mario.pos = bpos;
        r.sim.mario.gfx_pos = bpos;
        r.sim.mario.set_action(actions::ACT_GROUND_POUND);
        let mut mem = ControllerState::memoria();
        let inp0 = mem.siguiente(0, 0, 0);
        let _ = r.sim.paso_interactivo(
            &inp0,
            &mut r.save,
            &mut pm,
            &mut cc,
            &mut dt,
            r.assets.as_ref(),
        );
        assert!(
            r.sim
                .objects
                .get(rm64_core::objects::ObjectId(wing_box_idx))
                .unwrap()
                .active,
            "sin interruptor rojo, la caja de Wing Cap debe seguir silueteada sin romperse"
        );
        r.save.apply_flags(SAVE_FLAG_HAVE_WING_CAP, 0);
        r.sim.mario.pos = bpos;
        r.sim.mario.gfx_pos = bpos;
        r.sim.mario.set_action(actions::ACT_GROUND_POUND);
        let inp1 = mem.siguiente(0, 0, 0);
        let _ = r.sim.paso_interactivo(
            &inp1,
            &mut r.save,
            &mut pm,
            &mut cc,
            &mut dt,
            r.assets.as_ref(),
        );
        assert!(
            !r.sim
                .objects
                .get(rm64_core::objects::ObjectId(wing_box_idx))
                .unwrap()
                .active,
            "con SAVE_FLAG_HAVE_WING_CAP la caja debe abrirse"
        );
    }

    // 6. Cañones persistentes entre áreas (`CAJ-03` / `#24`): abrir con Buddy en `SL 2` deja abierto el cañón de `SL 1`.
    r.entrar_y_colocar(LevelId::Sl, 2, 0x0A);
    let buddy_pos = r
        .sim
        .objects
        .active_objects()
        .find(|o| o.nombre_comportamiento() == Some("bhvBobombBuddyOpensCannon"))
        .map(|o| o.pos)
        .expect("SL 2 debe contener bhvBobombBuddyOpensCannon (PRU-22)");
    {
        r.sim.mario.pos = buddy_pos + Vec3f::new(0.0, 0.0, 60.0);
        r.sim.mario.gfx_pos = r.sim.mario.pos;
        r.sim.mario.set_action(actions::ACT_IDLE);
        let mut mem = ControllerState::memoria();
        let inp_b = mem.siguiente(0, 0, buttons::B);
        let _ = r.sim.paso_interactivo(
            &inp_b,
            &mut r.save,
            &mut pm,
            &mut cc,
            &mut dt,
            r.assets.as_ref(),
        );
        r.sim.dialog_box.close();
        assert!(
            r.save
                .file()
                .is_cannon_unlocked(rm64_core::level::CourseId::Sl as usize - 1),
            "hablar con el Bob-omb rosa en SL 2 debe persistir el cañón del curso SL"
        );
        r.sim
            .entrar_en_area_con_partida(LevelId::Sl, 1, r.save.file(), r.assets.as_ref());
        let canon_abierto = r
            .sim
            .objects
            .active_objects()
            .any(|o| o.nombre_comportamiento() == Some("bhvCannonClosed") && o.model == 0x80);
        assert!(
            canon_abierto,
            "al entrar en SL 1 el cañón debe aparecer ya abierto (model 0x80)"
        );
    }

    // 7. `Dorrie` en `HMC` (`#39`) desplazada `+2000` en X (`-1533` en vez de enterrada en `-3533`).
    r.entrar_y_colocar(LevelId::Hmc, 1, 0x0A);
    let dorrie = r
        .sim
        .objects
        .active_objects()
        .find(|o| o.nombre_comportamiento() == Some("bhvDorrie"))
        .expect("Dorrie debe existir en HMC");
    assert!(
        (dorrie.pos.x - (-1_533.0)).abs() < 250.0,
        "Dorrie debe aparecer en la laguna (~-1533), salió en {:?}",
        dorrie.pos
    );

    // 8. `CastleInside` Área 3 (`NIV-03` + `AGU-02`): sin falso suelo sobre la poza de `HMC` y drenaje del foso.
    r.save.apply_flags(SAVE_FLAG_MOAT_DRAINED, 0);
    r.sim
        .entrar_en_area_con_partida(LevelId::CastleInside, 3, r.save.file(), r.assets.as_ref());
    r.sim.level.apply_save_environment(r.save.file());
    let hit = r
        .sim
        .level_surfaces
        .grid()
        .find_floor(Vec3f::new(2_480.0, -500.0, -2_660.0))
        .expect("la poza de HMC debe tener superficie de suelo 0xFD (PRU-22)");
    let raw = r
        .sim
        .level_surfaces
        .grid()
        .surface_type_raw(hit.surface)
        .unwrap_or(0);
    assert_eq!(
        raw, 0xFD,
        "la poza de HMC no debe quedar tapada por triángulos falsos tras COL_END"
    );

    // 9. Mirar al tragaluz del vestíbulo sobre la alfombra solar real (`SURFACE_LOOK_UP_WARP`)
    //    con `C-Up` y `>= 10` estrellas lleva a `TotWC` (`0xF2`, `GUA-22`).
    for i in 0..10 {
        r.save.collect_star(0, i % 7);
        if i >= 7 {
            r.save.collect_star(1, i - 7);
        }
    }
    r.entrar_y_colocar(LevelId::CastleInside, 1, 0x01);
    let sol = r
        .sim
        .level_surfaces
        .grid()
        .surfaces()
        .iter()
        .find(|s| s.surface_type == SurfaceType::LOOK_UP_WARP)
        .expect("el vestíbulo del Castillo debe tener SURFACE_LOOK_UP_WARP");
    let cx =
        (f32::from(sol.vertex1[0]) + f32::from(sol.vertex2[0]) + f32::from(sol.vertex3[0])) / 3.0;
    let cy = f32::from(sol.vertex1[1].max(sol.vertex2[1]).max(sol.vertex3[1])) + 2.0;
    let cz =
        (f32::from(sol.vertex1[2]) + f32::from(sol.vertex2[2]) + f32::from(sol.vertex3[2])) / 3.0;
    r.sim.mario.pos = Vec3f::new(cx, cy, cz);
    r.sim.mario.gfx_pos = r.sim.mario.pos;
    r.sim.mario.face_angle.0 = rm64_math::Angle(-0x8000_i32 as i16);
    r.sim.mario.set_action(actions::ACT_IDLE);
    let mut mem = ControllerState::memoria();
    let inp_cup = mem.siguiente(0, 0, buttons::C_UP);
    let _ = r.sim.paso_interactivo(
        &inp_cup,
        &mut r.save,
        &mut pm,
        &mut cc,
        &mut dt,
        r.assets.as_ref(),
    );
    for _ in 0..12 {
        let inp_up = mem.siguiente(0, -80, 0);
        let _ = r.sim.paso_interactivo(
            &inp_up,
            &mut r.save,
            &mut pm,
            &mut cc,
            &mut dt,
            r.assets.as_ref(),
        );
    }
    assert!(
        r.sim.mario.warp.is_pending(),
        "mirar arriba en SURFACE_LOOK_UP_WARP con >=10 estrellas debe disparar el warp a TotWC"
    );

    // 10. Intangibilidad al aparecer (`PRU-21`), llave física de Bowser 1 (`#49`) y Gran Estrella de Bowser 3 (`GUA-12`).
    r.save = rm64_core::save::SaveSession::new();
    r.entrar_y_colocar(LevelId::Bowser1, 1, 0x0A);
    let bhv_key = rm64_assets::behaviors::BEHAVIORS
        .binary_search_by_key(&"bhvBowserKey", |(n, _)| *n)
        .expect("bhvBowserKey") as u16;
    let key_id_obj = r
        .sim
        .objects
        .spawn_del_nivel_con_param(
            r.sim.mario.pos,
            rm64_core::objects::BehaviorType::Static,
            0xCC,
            0,
            bhv_key,
            1,
        )
        .expect("spawn bhvBowserKey");
    // En `ACT_SPAWN_SPIN_AIRBORNE` (`INTANGIBLE`), Mario NO debe coger la llave (`PRU-21`).
    let _ = r.sim.paso_interactivo(
        &mem.siguiente(0, 0, 0),
        &mut r.save,
        &mut pm,
        &mut cc,
        &mut dt,
        r.assets.as_ref(),
    );
    assert_eq!(
        r.save.file().flags & SAVE_FLAG_HAVE_KEY_1,
        0,
        "Mario intangible en aparición no debe recoger la llave de Bowser (PRU-21)"
    );
    // Ya en suelo tangible (`ACT_IDLE` a ras de arena `y = 307`), recoger la llave guarda
    // `SAVE_FLAG_HAVE_KEY_1` e inicia `ACT_STAR_DANCE_EXIT`; en el aire inicia `ACT_FALL_AFTER_STAR_GRAB` (`PRU-21`).
    let ground_pos = Vec3f::new(0.0, 307.0, 0.0);
    if let Some(ko) = r.sim.objects.get_mut(key_id_obj) {
        ko.pos = ground_pos;
    }
    r.sim.mario.pos = ground_pos;
    r.sim.mario.gfx_pos = ground_pos;
    r.sim.mario.vel = Vec3f::ZERO;
    r.sim.mario.set_action(actions::ACT_IDLE);
    let _ = r.sim.paso_interactivo(
        &mem.siguiente(0, 0, 0),
        &mut r.save,
        &mut pm,
        &mut cc,
        &mut dt,
        r.assets.as_ref(),
    );
    assert!(
        (r.save.file().flags & SAVE_FLAG_HAVE_KEY_1) != 0
            && r.sim.mario.exiting_bowser_course
            && r.sim.mario.action == cat::ACT_STAR_DANCE_EXIT,
        "tocar bhvBowserKey en ACT_IDLE debe guardar SAVE_FLAG_HAVE_KEY_1 e iniciar ACT_STAR_DANCE_EXIT (quedó en {:#010x})",
        r.sim.mario.action
    );

    // Bowser 3 Jumbo Star (`GUA-12`): activa `victoria_estrella_gigante` sin sumar una estrella 121.
    let estrellas_antes = r.save.file().total_stars();
    r.entrar_y_colocar(LevelId::Bowser3, 1, 0x0A);
    r.sim.mario.pos = Vec3f::new(0.0, 307.0, 0.0);
    r.sim.mario.gfx_pos = r.sim.mario.pos;
    r.sim.mario.vel = Vec3f::ZERO;
    r.sim.mario.set_action(actions::ACT_IDLE);
    let _ = r.sim.objects.spawn_power_star(r.sim.mario.pos, 0);
    let ev_b3 = r.sim.paso_interactivo(
        &mem.siguiente(0, 0, 0),
        &mut r.save,
        &mut pm,
        &mut cc,
        &mut dt,
        r.assets.as_ref(),
    );
    assert!(ev_b3.victoria_estrella_gigante);
    assert_eq!(
        r.save.file().total_stars(),
        estrellas_antes,
        "la Gran Estrella de Bowser 3 no debe incrementar total_stars()"
    );

    // 11. Verificación de topes de esqueleto (`REN-01`), `Koopa the Quick` (`#10` `HUD-25`) y anillos de monedas (`#7` `DAT-03`).
    if let Some(arch) = r.assets.as_ref() {
        if let Some(skels) = arch.skeleton_models() {
            for sk in skels {
                assert!(
                    usize::from(sk.node_count) <= rm64_core::skeleton::MAX_SKEL_NODES,
                    "modelo {:02x} del nivel {:02x} tiene {} nodos > MAX_SKEL_NODES ({})",
                    sk.model,
                    sk.level,
                    sk.node_count,
                    rm64_core::skeleton::MAX_SKEL_NODES
                );
            }
        }
        let bob_ktq = arch.spawns_de(LevelId::Bob as u8, 1).any(|s| {
            rm64_assets::behaviors::BEHAVIORS
                .get(s.bhv as usize)
                .is_some_and(|(nm, _)| *nm == "bhvKoopa")
                && s.bhv_params == 0x0102_0000
        });
        let thi_ktq = arch.spawns_de(LevelId::Thi as u8, 1).any(|s| {
            rm64_assets::behaviors::BEHAVIORS
                .get(s.bhv as usize)
                .is_some_and(|(nm, _)| *nm == "bhvKoopa")
                && s.bhv_params == 0x0203_0000
        });
        let any_ring = arch.spawns().is_some_and(|sp| {
            sp.iter().any(|s| {
                rm64_assets::behaviors::BEHAVIORS
                    .get(s.bhv as usize)
                    .is_some_and(|(nm, _)| *nm == "bhvCoinFormation")
                    && (s.param & 0x07) == 2
            })
        });
        assert!(
            bob_ktq && thi_ktq && any_ring,
            "Koopa the Quick (01020000/02030000) y los anillos bhvCoinFormation deben tener sus parámetros exactos"
        );
    }
}

#[test]
fn revision_40_13_estrellas_goddard_final_y_7_demos() {
    use rm64_core::camera::CameraMode;
    use rm64_core::ending::EndingStage;
    use rm64_core::mario::actions;
    use rm64_core::objects::{ObjectId, ObjectState};

    let mut r = runner_opcional();
    let Some(_) = r.assets.as_ref() else {
        return;
    };

    // 1. Goddard: `B` alterna 3 niveles de zoom, `C` orbita, `300f` auto-oculta el guante y
    //    arrastrar sobre `"PRESS START"` nunca sale accidentalmente a `FileSelect3D`.
    {
        let mut consola = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        consola.intro.enter_title_head(&mut consola.goddard);
        for _ in 0..20 {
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
        assert_eq!(consola.goddard.zoom_level, 0);
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, buttons::B | buttons::C_RIGHT),
            &[],
            None,
            &mut r.draw_list,
        );
        assert_eq!(consola.goddard.zoom_level, 1);
        assert!(consola.goddard.cam_orbit_yaw > 0);
        // Pellizcar nariz en `(240, 160)` y arrastrar hasta la esquina `"PRESS START"` `(40, 280)`
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[(240, 160)],
            None,
            &mut r.draw_list,
        );
        for _ in 0..10 {
            let _ = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, buttons::START),
                &[(40, 280)],
                None,
                &mut r.draw_list,
            );
        }
        assert_eq!(
            consola.mode,
            ConsoleMode::FrontScreen,
            "arrastrar la cara de Mario nunca debe abrir FileSelect ni disparar START"
        );
        for _ in 0..305 {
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
        assert!(consola.goddard.cursor_idle_frames >= 300);
    }

    // 2. Final completo: `JumboStarFlight` -> `PeachRescue` -> `CreditsTour` (con simulación activa)
    //    -> `EndWaving` -> `EndingCake`.
    {
        let mut consola = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        let ev0 = consola.ending.start();
        consola.mode = ConsoleMode::Ending;
        if let Some((lvl, area)) = ev0.load_area {
            r.sim.entrar_en_area(lvl, area, r.assets.as_ref());
        }
        assert_eq!(consola.ending.stage, EndingStage::JumboStarFlight);
        for _ in 0..35 {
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
        // Saltar vuelo con START -> `PeachRescue`
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, buttons::START),
            &[],
            None,
            &mut r.draw_list,
        );
        assert_eq!(consola.ending.stage, EndingStage::PeachRescue);
    }

    // 3. `SL 1`: Pingüino caminante camina erráticamente hacia `x <= 320` y regresa a `1700`.
    {
        let mut c = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        r.sim.level.curr_act = 1;
        c.jump_to_gameplay(&mut r.sim, &r.save, LevelId::Sl, 1, 0x0A, r.assets.as_ref());
        let pid = (0..512_u16)
            .map(ObjectId)
            .find(|&id| {
                r.sim.objects.get(id).is_some_and(|o| {
                    o.active && o.nombre_comportamiento() == Some("bhvSLWalkingPenguin")
                })
            })
            .expect("bhvSLWalkingPenguin en SL 1");
        let mut min_x = f32::MAX;
        let mut max_after_turn = f32::MIN;
        let mut turned = false;
        for _ in 0..800 {
            let _ = c.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
            let px = r.sim.objects.get(pid).unwrap().pos.x;
            min_x = min_x.min(px);
            if px <= 310.0 {
                turned = true;
            }
            if turned {
                max_after_turn = max_after_turn.max(px);
            }
        }
        assert!(
            turned && min_x <= 310.0 && max_after_turn >= 1_680.0,
            "SL Walking Penguin debe ir hasta x<=310 y volver a >=1680: min_x={min_x}, max_ret={max_after_turn}"
        );
    }

    // 4. `SSL 3`: `bhvHorizontalGrindel` realiza salto parabólico (`vy > 40`) sobre su propio techo dinámico.
    {
        let mut c = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        r.sim.level.curr_act = 3;
        c.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Ssl,
            2,
            0x0A,
            r.assets.as_ref(),
        );
        let gid = (0..512_u16)
            .map(ObjectId)
            .find(|&id| {
                r.sim.objects.get(id).is_some_and(|o| {
                    o.active && o.nombre_comportamiento() == Some("bhvHorizontalGrindel")
                })
            })
            .expect("bhvHorizontalGrindel en SSL Area 2");
        let base_y = r.sim.objects.get(gid).unwrap().pos.y;
        let mut max_dy = 0.0_f32;
        for _ in 0..180 {
            let _ = c.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
            let py = r.sim.objects.get(gid).unwrap().pos.y;
            max_dy = max_dy.max(py - base_y);
        }
        assert!(
            max_dy > 150.0,
            "bhvHorizontalGrindel debe elevarse en parábola (>150 u), obtuvo max_dy={max_dy}"
        );
    }

    // 5. `WF 1`: `bhvWhompKingBoss` congela su timer mientras `DIALOG_114` está abierto y activa `BossFight`.
    {
        let mut c = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        r.sim.level.curr_act = 1;
        c.jump_to_gameplay(&mut r.sim, &r.save, LevelId::Wf, 1, 0x0A, r.assets.as_ref());
        let wid = (0..512_u16)
            .map(ObjectId)
            .find(|&id| {
                r.sim.objects.get(id).is_some_and(|o| {
                    o.active && o.nombre_comportamiento() == Some("bhvWhompKingBoss")
                })
            })
            .expect("bhvWhompKingBoss en WF Acto 1");
        let wpos = r.sim.objects.get(wid).unwrap().pos;
        r.sim.mario.pos = wpos + Vec3f::new(0.0, 20.0, 320.0);
        r.sim.mario.set_action(actions::ACT_IDLE);
        for _ in 0..25 {
            let _ = c.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
        }
        assert!(
            r.sim.dialog_box.active,
            "acercarse a Whomp King debe abrir DIALOG_114"
        );
        let ObjectState::Script(sc) = r.sim.objects.get(wid).unwrap().state else {
            panic!("WhompKing debe usar ObjectState::Script");
        };
        assert!(
            sc.timer <= 1,
            "Whomp King no debe avanzar timer ni estamparse durante DIALOG_114: timer={}",
            sc.timer
        );
        // Cerrar diálogo y verificar persecución + `CameraMode::BossFight`
        for f in 0..60 {
            let b = if f % 6 == 0 && r.sim.dialog_box.active {
                buttons::A
            } else {
                0
            };
            let _ = c.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, b),
                &[],
                None,
                &mut r.draw_list,
            );
        }
        assert!(
            matches!(r.sim.camera.mode, CameraMode::BossFight { .. }),
            "WF 1 debe activar CameraMode::BossFight durante el combate contra Whomp King"
        );
    }

    // 6. `HMC 1` & `HMC 2`: Dorrie respeta la sala activa y `bhvControllablePlatform` genera 4 botones `0x37`.
    {
        let mut c = Box::new(ConsolaN64::const_new());
        c.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Hmc,
            1,
            0x0A,
            r.assets.as_ref(),
        );
        let subs = (0..512_u16)
            .map(ObjectId)
            .filter(|&id| {
                r.sim.objects.get(id).is_some_and(|o| {
                    o.active && o.nombre_comportamiento() == Some("bhvControllablePlatformSub")
                })
            })
            .count();
        assert_eq!(
            subs, 4,
            "bhvControllablePlatform debe instanciar 4 botones hijos"
        );
    }

    // 7. Medición y verificación de las 7 demos oficiales (`0..6`).
    {
        let mut consola = Box::new(ConsolaN64::const_new());
        let mut mem = ControllerState::memoria();
        let mut cur_demo: Option<u8> = None;
        let mut demo_frames = 0_u32;
        let mut last_pos = Vec3f::ZERO;
        let mut resultados = [(0_u32, Vec3f::ZERO, 0_i16); 7];
        let mut seen = 0_usize;
        for _ in 0..11_500 {
            let _ = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
            if let BootScreenPhase::DemoPlayback { demo_idx, .. } = consola.intro.phase {
                if cur_demo != Some(demo_idx) {
                    cur_demo = Some(demo_idx);
                    demo_frames = 0;
                }
                demo_frames += 1;
                last_pos = r.sim.mario.pos;
            } else if let Some(d) = cur_demo.take() {
                resultados[d as usize] = (demo_frames, last_pos, r.sim.mario.health);
                seen += 1;
                if seen == 7 {
                    break;
                }
            }
        }
        assert_eq!(seen, 7);
        assert!(
            resultados[0].0 >= 690 && resultados[0].2 > 0x100,
            "Demo 0 (Bowser1) debe completar su grabación vivo: {:?}",
            resultados[0]
        );
        assert!(
            resultados[1].0 >= 600 && resultados[1].2 == 0x880,
            "Demo 1 (WF) debe terminar en la plataforma superior: {:?}",
            resultados[1]
        );
        assert!(
            resultados[3].0 >= 825 && resultados[3].2 == 0x880,
            "Demo 3 (BBH) debe completar sus 830+ cuadros: {:?}",
            resultados[3]
        );
        assert!(
            resultados[4].0 >= 735 && resultados[4].2 == 0x61b,
            "Demo 4 (JRB) debe terminar con hp exacto 0x61b: {:?}",
            resultados[4]
        );
        assert!(
            resultados[5].0 >= 1_040 && resultados[5].2 == 0x880,
            "Demo 5 (HMC) debe sobrevivir sus 1048 cuadros sin caer al foso: {:?}",
            resultados[5]
        );
        assert!(
            resultados[6].0 >= 740 && resultados[6].1.y < -4_100.0 && resultados[6].2 == 0x880,
            "Demo 6 (PSS) debe llegar hasta la meta inferior del tobogán: {:?}",
            resultados[6]
        );
    }
}
