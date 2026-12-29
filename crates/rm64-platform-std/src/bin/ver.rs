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

use minifb::{Key, Window, WindowOptions};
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

    if let Some(n) = nivel {
        let Some(id) = rm64_core::level::LevelId::from_u8(n) else {
            eprintln!("nivel desconocido: {n}");
            return ExitCode::FAILURE;
        };

        // Colisión, terreno y objetos, en ese orden y de una vez. Se hace UNA vez, al entrar:
        // llamarlo cada frame duplicaría el mundo.
        let (superficies, objetos, _) = runner.entrar_y_colocar(id, area, 0x0A);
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

    while ventana.is_open() && !ventana.is_key_down(Key::Escape) {
        let entrada = lee_teclado(&ventana);

        let mut lista = runner.step_frame(entrada).clone();
        rm64_core::HudState::from_mario_y_partida(&runner.sim.mario, runner.save.file())
            .emit_2d_elements(&mut lista.hud_2d);
        let (cielo_arriba, cielo_abajo) = runner.sim.level.level.sky_gradient();
        runner.renderer.set_sky_gradient(cielo_arriba, cielo_abajo);

        // `begin_frame` + `draw` y NO `end_frame`: componer la pantalla ya rasteriza los doce
        // tiles, y llamar a los dos los rasterizaría dos veces por frame.
        runner.renderer.begin_frame();
        runner.renderer.draw(&lista);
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
fn lee_teclado(v: &Window) -> ControllerState {
    let mut e = ControllerState::NEUTRAL;

    if v.is_key_down(Key::Left) {
        e.stick_x = -80;
    }
    if v.is_key_down(Key::Right) {
        e.stick_x = 80;
    }
    if v.is_key_down(Key::Down) {
        e.stick_y = -80;
    }
    if v.is_key_down(Key::Up) {
        e.stick_y = 80;
    }

    if v.is_key_down(Key::Z) {
        e.buttons |= buttons::A;
    }
    if v.is_key_down(Key::X) {
        e.buttons |= buttons::B;
    }

    e
}

/// El valor que sigue a una opción, si está.
fn valor(args: &[String], opcion: &str) -> Option<String> {
    args.iter()
        .position(|a| a == opcion)
        .and_then(|i| args.get(i + 1))
        .cloned()
}
