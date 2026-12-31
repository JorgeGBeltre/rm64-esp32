//! Abre una ventana y enseña el juego.
//!
//! ```text
//! cargo run -p rm64-platform-std --features ventana --bin ver -- [--assets <ruta>] [--nivel <n>] [--area <n>]
//! ```
//!
//! # Para qué sirve y para qué no
//!
//! Sirve para **mirar**: ver si la geometría está donde debe, si el terreno tiene agujeros, si
//! un modelo sale del revés. Son cosas que ninguna prueba automática caza y que se ven en un
//! segundo con los ojos.
//!
//! No sirve para medir. Los ciclos del anfitrión no predicen a un Xtensa LX7
//! (PERFORMANCE_GUIDE §6) y esta ventana ni siquiera es el panel: es una imagen de 480×320
//! escalada 2× desde los 240×160 que se rasterizan, presentada por una biblioteca de
//! escritorio. El número que decide el proyecto sale de `bench_placa`, con el cable puesto.
//!
//! # Los controles son de mirar, no de jugar
//!
//! Las flechas mueven a Mario y `Esc` cierra. No hay mando emulado ni intención de haberlo: el
//! juego se valida con golden traces y secuencias de entrada grabadas, no dando vueltas con el
//! teclado.

use std::process::ExitCode;

use minifb::{Key, MouseButton, MouseMode, Window, WindowOptions};
use rm64_core::console_flow::ConsolaN64;
use rm64_core::{buttons, ControllerState};
use rm64_platform_std::{HostRunner, Pantalla};
use rm64_render::Renderer as _;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let ruta_assets = valor(&args, "--assets").unwrap_or_else(|| "target/assets.bin".to_string());
    let nivel = valor(&args, "--nivel").and_then(|v| v.parse::<u8>().ok());
    let area = valor(&args, "--area")
        .and_then(|v| v.parse::<u8>().ok())
        .unwrap_or(1);

    let mut runner = HostRunner::new();

    match runner.cargar_assets(&ruta_assets) {
        Ok(()) => {
            let mallas = runner.assets_mallas().unwrap_or(0);
            println!("assets: {ruta_assets} ({mallas} mallas)");
        }
        Err(e) => {
            // No se aborta: sin geometría el motor simula igual y la ventana enseña el fondo.
            // Es información, no un fallo, y verlo en negro con el motivo escrito es mejor que
            // no arrancar.
            eprintln!("sin assets ({e}): se verá el fondo vacío.");
            eprintln!("genera el blob con: cargo run -p asset-extract");
        }
    }

    let mut consola = Box::new(ConsolaN64::const_new());

    if let Some(n) = nivel {
        let Some(id) = rm64_core::level::LevelId::from_u8(n) else {
            eprintln!("nivel desconocido: {n}");
            return ExitCode::FAILURE;
        };

        // Colisión, terreno y objetos, en ese orden y de una vez. Se hace UNA vez, al entrar:
        // llamarlo cada frame duplicaría el mundo.
        let (superficies, objetos, _) = runner.entrar_y_colocar(id, area, 0x0A);
        consola.jump_to_gameplay(
            &mut runner.sim,
            &runner.save,
            id,
            area,
            0x0A,
            runner.assets.as_ref(),
        );
        println!("nivel: {id:?} area {area}");
        println!("  colisión: {superficies} superficies");
        println!("  objetos : {objetos}");

        // Sin suelo Mario cae para siempre y la ventana enseña el terreno alejándose. Decirlo
        // aquí ahorra buscarlo en el motor.
        if superficies == 0 {
            eprintln!("  aviso: el área no trajo geometría de colisión; Mario caerá.");
        }
    }

    let mut pantalla = Pantalla::new();
    let mut ventana = match Window::new(
        "RM64",
        Pantalla::ancho(),
        Pantalla::alto(),
        WindowOptions::default(),
    ) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("no se pudo abrir la ventana: {e}");
            return ExitCode::FAILURE;
        }
    };

    // El ritmo lo marca la ventana: 30 Hz es el paso de simulación de ADR-010 y no se toca.
    ventana.set_target_fps(30);
    runner.renderer.set_backface_culling(true);
    runner.renderer.set_early_z(true);
    let mut mem_botones = ControllerState::memoria();
    let mut mouse_prev = false;

    while ventana.is_open() && !ventana.is_key_down(Key::Escape) {
        let entrada = lee_teclado(&ventana, &mut mem_botones);
        let mouse_down = ventana.get_mouse_down(MouseButton::Left);
        let mouse_pt = ventana
            .get_mouse_pos(MouseMode::Clamp)
            .map(|(mx, my)| ((mx.max(0.0) as u16).min(479), (my.max(0.0) as u16).min(319)));
        let mut touch_buf = [(0_u16, 0_u16); 1];
        let raw_touch: &[(u16, u16)] = if mouse_down {
            if let Some(pt) = mouse_pt {
                touch_buf[0] = pt;
                &touch_buf
            } else {
                &[]
            }
        } else {
            &[]
        };
        let tap = if mouse_down && !mouse_prev {
            mouse_pt
        } else {
            None
        };
        mouse_prev = mouse_down;

        let step_out = consola.step_and_build(
            &mut runner.sim,
            &mut runner.save,
            runner.assets.as_ref(),
            &entrada,
            raw_touch,
            tap,
            &mut runner.draw_list,
        );

        if let Some(solid) = runner
            .sim
            .level
            .level
            .solid_backdrop_for_area(runner.sim.level.area_index)
        {
            runner.renderer.set_clear_color(solid);
        } else {
            let (cielo_arriba, cielo_abajo) = runner.sim.level.level.sky_gradient();
            runner.renderer.set_sky_gradient(cielo_arriba, cielo_abajo);
            runner.renderer.set_skybox(
                runner
                    .sim
                    .level
                    .level
                    .skybox_for_area(runner.sim.level.area_index),
                runner.sim.camera.yaw.0,
                runner.sim.camera.sky_pitch(),
            );
        }
        let uv_scroll = ((runner.sim.frame.wrapping_mul(2)) & 0x7FF) as i16;
        runner.renderer.set_uv_scroll(uv_scroll, uv_scroll);
        runner
            .renderer
            .set_view_and_projection(step_out.view, step_out.proj);

        // `begin_frame` + `draw_with_dynamic` y NO `end_frame`: componer la pantalla ya rasteriza
        // los doce tiles, y llamar a los dos los rasterizaría dos veces por frame.
        runner.renderer.begin_frame();
        let dyn_mesh = consola.dynamic_mesh(runner.assets.as_ref());
        runner
            .renderer
            .draw_with_dynamic(&runner.draw_list, dyn_mesh);
        pantalla.componer(&mut runner.renderer);

        if ventana
            .update_with_buffer(pantalla.pixeles(), Pantalla::ancho(), Pantalla::alto())
            .is_err()
        {
            break;
        }
    }

    // Lo último que se vio, por si la ventana se cerró sola.
    let s = runner.renderer.stats();
    println!(
        "último frame: {} triángulos, {} px, {} órdenes sin resolver",
        s.triangles, s.pixels, s.unresolved_cmds
    );

    ExitCode::SUCCESS
}

/// El estado del mando a partir del teclado.
///
/// El stick de la N64 llega a 80 en cada eje; las flechas dan el extremo, que es lo único que
/// se puede expresar con teclas.
fn lee_teclado(v: &Window, mem: &mut rm64_core::Memoria) -> ControllerState {
    let mut sx = 0_i8;
    let mut sy = 0_i8;
    let mut btn = 0_u16;

    if v.is_key_down(Key::Left) || v.is_key_down(Key::A) {
        sx = -80;
    }
    if v.is_key_down(Key::Right) || v.is_key_down(Key::D) {
        sx = 80;
    }
    if v.is_key_down(Key::Down) || v.is_key_down(Key::S) {
        sy = -80;
    }
    if v.is_key_down(Key::Up) || v.is_key_down(Key::W) {
        sy = 80;
    }

    if v.is_key_down(Key::Z) || v.is_key_down(Key::Space) {
        btn |= buttons::A;
    }
    if v.is_key_down(Key::X) {
        btn |= buttons::B;
    }
    if v.is_key_down(Key::C) {
        btn |= buttons::Z;
    }
    if v.is_key_down(Key::Enter) {
        btn |= buttons::START;
    }
    if v.is_key_down(Key::R) {
        btn |= buttons::R;
    }
    if v.is_key_down(Key::J) {
        btn |= buttons::C_LEFT;
    }
    if v.is_key_down(Key::L) {
        btn |= buttons::C_RIGHT;
    }
    if v.is_key_down(Key::I) {
        btn |= buttons::C_UP;
    }
    if v.is_key_down(Key::K) {
        btn |= buttons::C_DOWN;
    }

    mem.siguiente(sx, sy, btn)
}

/// El valor que sigue a una opción, si está.
fn valor(args: &[String], opcion: &str) -> Option<String> {
    args.iter()
        .position(|a| a == opcion)
        .and_then(|i| args.get(i + 1))
        .cloned()
}
