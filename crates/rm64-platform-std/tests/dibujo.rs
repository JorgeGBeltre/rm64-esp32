//! El camino entero: un objeto del juego acaba en píxeles.
//!
//! # Por qué esto va aparte
//!
//! Cada eslabón tiene su prueba —el compilador de mallas, el de geo layouts, la tabla de
//! modelos, el constructor de órdenes, el rasterizador— y **ninguna demuestra que encajen**. Un
//! identificador de modelo que no coincide, una capa mal numerada o una transformada compuesta
//! al revés dejan todas las pruebas verdes y la pantalla vacía.
//!
//! Estas pruebas montan el blob de verdad, meten un objeto en el mundo y cuentan píxeles.
//!
//! # Se saltan solas si no hay blob
//!
//! `target/assets.bin` lo genera `asset-extract` a partir de la decompilación, que no está en
//! el repositorio. Sin él, estas pruebas **no fallan: se saltan**, y lo dicen. Un fallo aquí
//! por falta de un fichero generado enseñaría a la gente a ignorar los fallos de este fichero.

use std::path::PathBuf;

use rm64_core::objects::BehaviorType;
use rm64_math::Vec3f;
use rm64_platform_std::HostRunner;
use rm64_render::Renderer;

/// Dónde vive el blob, buscándolo desde el directorio de la prueba hacia arriba.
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

/// Un runner con el blob puesto, o `None` si no hay blob.
fn runner_con_assets() -> Option<HostRunner> {
    let ruta = blob()?;
    let mut r = HostRunner::new();
    r.cargar_assets(&ruta).expect("el blob existe y vale");
    Some(r)
}

/// **El blob se carga y trae geometría.**
#[test]
fn el_blob_se_carga() {
    let Some(r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin — genera con `cargo run -p asset-extract`");
        return;
    };

    let mallas = r.assets_mallas().expect("hay blob");
    assert!(mallas > 1000, "esperaba más de mil mallas, hay {mallas}");
}

/// **Un Goomba en el mundo produce órdenes de dibujo.**
///
/// Es la costura que faltaba: el objeto sabe su modelo, el blob sabe sus piezas, y el
/// constructor las convierte en órdenes.
#[test]
fn un_goomba_produce_ordenes_de_dibujo() {
    let Some(mut r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };

    r.sim
        .objects
        .spawn(Vec3f::new(0.0, 0.0, -800.0), BehaviorType::Goomba)
        .expect("cabe en el pool");

    let lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();

    assert!(
        !lista.cmds().is_empty(),
        "un Goomba con geometría tiene que dar órdenes"
    );

    // Y todas apuntan a una malla que existe de verdad.
    let mallas = r.assets_mallas().expect("hay blob");
    for cmd in lista.cmds() {
        assert!(
            (cmd.mesh.0 as usize) < mallas,
            "malla {} fuera del blob ({mallas})",
            cmd.mesh.0
        );
    }
}

/// **Y esas órdenes acaban en píxeles.**
///
/// El final del camino. Si esto pasa, la cadena entera —blob, modelo, piezas, transformada,
/// proyección, rasterizado— está conectada.
#[test]
fn un_goomba_acaba_pintando_pixeles() {
    let Some(mut r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };

    // Delante de la cámara, que arranca mirando desde atrás hacia el origen.
    r.sim
        .objects
        .spawn(Vec3f::new(0.0, 0.0, 0.0), BehaviorType::Goomba)
        .expect("cabe");

    let lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();

    r.renderer.begin_frame();
    r.renderer.draw(&lista);
    r.renderer.end_frame();

    let s = r.renderer.stats();
    assert_eq!(s.unresolved_cmds, 0, "todas las órdenes se resolvieron");
    assert!(
        s.triangles > 0,
        "el Goomba tenía que proyectar algún triángulo"
    );
}

/// **El terreno de un área se dibuja sin que haya ningún objeto.**
///
/// Es la mayor parte de lo que se ve en pantalla, y hasta ahora no lo dibujaba nadie: solo
/// había objetos. Un mundo sin suelo se nota.
#[test]
fn el_terreno_del_area_se_dibuja() {
    let Some(mut r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };

    // Los jardines del castillo, área 1. Sin un solo objeto en el mundo.
    r.sim.level = rm64_core::level::ActiveLevel::new(rm64_core::level::LevelId::CastleGrounds);

    let lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();

    assert!(
        !lista.cmds().is_empty(),
        "el terreno tiene que dar órdenes aunque no haya objetos"
    );

    let mallas = r.assets_mallas().expect("hay blob");
    for cmd in lista.cmds() {
        assert!((cmd.mesh.0 as usize) < mallas, "malla fuera del blob");
    }
}

/// **La imagen compuesta tiene geometría de verdad, no el fondo.**
///
/// Es lo más cerca de «lo he visto» que se puede llegar sin una pantalla: se compone el frame
/// entero y se cuentan los píxeles que no son el color de fondo. Cero significaría que la
/// cadena llega hasta los triángulos y se rompe al rasterizar.
#[test]
fn la_imagen_compuesta_tiene_geometria() {
    use rm64_platform_std::pantalla::{a_argb, Pantalla};

    let Some(mut r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };

    // Un fondo que no aparece en la geometría, para poder contar contra él.
    const FONDO: u16 = 0x001F;
    r.renderer.set_clear_color(FONDO);
    r.sim.level = rm64_core::level::ActiveLevel::new(rm64_core::level::LevelId::CastleGrounds);

    let lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();

    r.renderer.begin_frame();
    r.renderer.draw(&lista);

    let mut p = Pantalla::new();
    p.componer(&mut r.renderer);

    let fondo = a_argb(FONDO);
    let pintados = p.pixeles().iter().filter(|&&c| c != fondo).count();

    assert!(
        pintados > 0,
        "la imagen salió toda de fondo: la geometría no llegó al rasterizador"
    );
    println!("píxeles con geometría: {pintados} de {}", p.pixeles().len());
}

/// **Un área se puebla sola con los objetos que declara el nivel.**
///
/// Es la última costura: hasta ahora había que llamar a `spawn` a mano. El nivel sabe qué hay
/// en él, y son 873 objetos repartidos por el juego.
#[test]
fn el_area_se_puebla_con_sus_objetos() {
    let Some(mut r) = runner_con_assets() else {
        eprintln!("saltada: no hay target/assets.bin");
        return;
    };

    r.sim.level = rm64_core::level::ActiveLevel::new(rm64_core::level::LevelId::Bob);

    let antes = r.sim.objects.active_objects().count();
    let puestos = r.poblar_area();

    assert!(puestos > 0, "Bob-omb Battlefield declara objetos");
    assert_eq!(
        r.sim.objects.active_objects().count(),
        antes + puestos,
        "los que dice haber puesto son los que hay"
    );

    // Y al menos uno tiene modelo, que es lo que lo hace visible.
    assert!(
        r.sim.objects.active_objects().any(|o| o.model != 0),
        "ningún objeto trajo modelo: no se vería ninguno"
    );

    println!("objetos puestos en Bob: {puestos}");
}

/// **Sin blob no se dibuja nada, y el juego sigue simulando.**
///
/// La geometría es opcional: el motor tiene que poder correr un golden trace sin ella.
#[test]
fn sin_blob_el_juego_simula_igual() {
    let mut r = HostRunner::new();
    r.sim
        .objects
        .spawn(Vec3f::new(0.0, 0.0, -500.0), BehaviorType::Goomba)
        .expect("cabe");

    for _ in 0..10 {
        let lista = r.step_frame(rm64_core::ControllerState::NEUTRAL);
        assert!(lista.cmds().is_empty(), "sin blob no hay nada que dibujar");
    }

    assert!(r.sim.frame >= 10, "pero los frames sí corrieron");
}

/// **Entrar en un área carga su colisión, no solo lo que se ve.**
///
/// Es el fallo que este test existe para que no vuelva: `ver --nivel 9` cargaba las mallas de
/// Bob-omb Battlefield, poblaba sus treinta objetos y dejaba a Mario sobre el triángulo de
/// prueba de 2.000 unidades que trae `HostRunner::new`. Se veía la montaña entera y se andaba
/// sobre un suelo plano invisible.
///
/// Se comprueban las tres mitades de una entrada de área —geometría, terreno y objetos— porque
/// se cargaban por separado y por separado se pueden volver a olvidar.
#[test]
fn entrar_en_un_area_carga_su_colision() {
    let Some(mut r) = runner_con_assets() else {
        return;
    };

    let bob = rm64_core::level::LevelId::from_u8(9).expect("Bob-omb Battlefield es el nivel 9");
    let antes = r.sim.level_surfaces.len();

    let (superficies, objetos) = r.entrar_en_area(bob, 1);

    assert!(
        superficies > 1000,
        "Bob debería traer más de mil superficies, trajo {superficies}"
    );
    assert!(objetos > 0, "y sus objetos");
    assert_eq!(
        r.sim.level_surfaces.len(),
        superficies,
        "las que dice cargadas son las que hay"
    );
    assert!(
        superficies > antes,
        "el triángulo de prueba tiene que quedar sustituido, no ampliado"
    );

    // Y el suelo está donde el nivel lo pone, no en y=0. El punto de aparición de Bob está en la
    // ladera; se pregunta por una columna concreta y se exige una respuesta distinta del plano
    // de prueba.
    let grid = r.sim.level_surfaces.grid();
    let suelo = grid
        .find_floor(Vec3f::new(0.0, 5000.0, 0.0))
        .expect("el centro de Bob tiene suelo");
    assert!(
        suelo.height.abs() > 1.0,
        "el suelo de Bob no está en y=0: eso sería el triángulo de prueba"
    );

    println!(
        "Bob: {superficies} superficies, {objetos} objetos, suelo en y={}",
        suelo.height
    );
}

/// **La rejilla de celdas se construye y no se desborda.**
///
/// El número de entradas es hardware-independiente y es el que dice cuánto trabajo se ahorra:
/// una consulta mira la lista de su celda en vez del área entera.
#[test]
fn la_rejilla_reparte_el_area_en_celdas() {
    let mut r = HostRunner::new();

    let bob = rm64_core::level::LevelId::from_u8(9).expect("existe");
    let superficies = r
        .sim
        .level_surfaces
        .load_area(bob.folder().expect("bob"), 1);
    assert!(superficies > 0);

    let entradas = r.sim.level_surfaces.entradas_de_celda();
    assert!(
        entradas >= superficies,
        "cada superficie entra al menos en una celda: {entradas} < {superficies}"
    );

    // Fuera del mundo no hay suelo, y se responde sin mirar ninguna superficie: la referencia
    // comprueba el ±8.192 antes de buscar la celda. El borde exacto ya cuenta como fuera.
    let grid = r.sim.level_surfaces.grid();
    assert!(
        grid.find_floor(Vec3f::new(8192.0, 1000.0, 0.0)).is_none(),
        "el borde del mundo ya está fuera"
    );
    assert!(
        grid.find_floor(Vec3f::new(0.0, 1000.0, -9000.0)).is_none(),
        "pasado el límite tampoco"
    );

    println!("Bob: {superficies} superficies en {entradas} entradas de celda");
}

/// **El HUD 2D se rasteriza por tiles encima del frame sin necesitar el blob 3D.**
#[test]
fn el_hud_2d_pinta_sobre_la_banda_superior_de_tiles() {
    use rm64_platform_std::pantalla::{a_argb, Pantalla};

    let mut r = HostRunner::new();
    const FONDO: u16 = 0x001F;
    r.renderer.set_clear_color(FONDO);
    r.sim.mario.num_coins = 42;
    r.sim.mario.num_stars = 7;

    let mut lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();
    rm64_core::HudState::from_mario(&r.sim.mario).emit_2d_elements(&mut lista.hud_2d);

    r.renderer.begin_frame();
    r.renderer.draw(&lista);

    // Los tres tiles superiores (0 = vidas, 1 = pastel de salud, 2 = estrellas/monedas) deben
    // recibir píxeles distintos del fondo, y los nueve inferiores quedar limpios.
    for tile_idx in 0..3 {
        let tile = r.renderer.render_tile(tile_idx);
        assert!(
            tile.color.iter().any(|&c| c != FONDO),
            "el tile superior {tile_idx} no recibió su sección del HUD"
        );
    }
    for tile_idx in 3..rm64_render::geometry::TILE_COUNT {
        let tile = r.renderer.render_tile(tile_idx);
        assert!(
            tile.color.iter().all(|&c| c == FONDO),
            "el tile inferior {tile_idx} no debe tocarse cuando solo hay HUD superior"
        );
    }

    // Y compuesto a 480×320 también aparece.
    r.renderer.begin_frame();
    r.renderer.draw(&lista);
    let mut p = Pantalla::new();
    p.componer(&mut r.renderer);
    let fondo_argb = a_argb(FONDO);
    assert!(p.pixeles().iter().any(|&c| c != fondo_argb));
}

/// **Bob-omb Battlefield renderiza a Mario erguido, suelo recortado, materiales SM64 y cielo azul
/// con `set_backface_culling(true)` y cero triángulos perdidos.**
#[test]
fn bob_omb_battlefield_renderiza_mario_erguido_terreno_y_cielo_sin_perdidas() {
    use rm64_assets::{mario_poses, MARIO_POSE_LEVEL};
    use rm64_core::level::LevelId;
    use rm64_platform_std::pantalla::Pantalla;

    let Some(mut r) = runner_con_assets() else {
        return;
    };

    // 1. Verificar que la pose esquelética de Mario en el blob está erguida en +Y (cabeza muy por
    //    encima de los pies) y no tumbada a lo largo de +X.
    let archive = r.assets.expect("hay blob");
    let piezas_mario = archive
        .model(MARIO_POSE_LEVEL, mario_poses::IDLE)
        .expect("pose IDLE de Mario extraída en el blob");
    let min_y = piezas_mario
        .iter()
        .filter(|p| p.branch == rm64_assets::ModelPart::SIN_RAMA || p.branch == 0)
        .map(|p| p.offset[1])
        .min()
        .unwrap_or(0);
    let max_y = piezas_mario
        .iter()
        .filter(|p| p.branch == rm64_assets::ModelPart::SIN_RAMA || p.branch == 0)
        .map(|p| p.offset[1])
        .max()
        .unwrap_or(0);
    assert!(
        max_y - min_y >= 50,
        "Mario debe estar erguido en +Y (min_y={min_y}, max_y={max_y})"
    );

    // 2. Simular la escena exacta de arranque de la placa ESP32-S3 (Bob área 1, nodo 0x0A,
    //    backface culling y early-Z activos, cielo del nivel).
    let (superficies, objetos, colocado) = r.entrar_y_colocar(LevelId::Bob, 1, 0x0A);
    assert!(superficies > 1000 && objetos > 0 && colocado);

    r.renderer.set_backface_culling(true);
    r.renderer.set_early_z(true);
    let (cielo_top, cielo_bot) = LevelId::Bob.sky_gradient();
    r.renderer.set_sky_gradient(cielo_top, cielo_bot);

    let mut lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();
    for _ in 1..75 {
        lista = r.step_frame(rm64_core::ControllerState::NEUTRAL).clone();
    }
    rm64_core::HudState::from_mario_y_partida(&r.sim.mario, r.save.file())
        .emit_2d_elements(&mut lista.hud_2d);

    r.renderer.begin_frame();
    r.renderer.draw(&lista);
    let mut pantalla = Pantalla::new();
    pantalla.componer(&mut r.renderer);
    let s = r.renderer.stats();

    assert!(
        archive.model(LevelId::Bob as u8, 0).is_none(),
        "MODEL_NONE (0x00) nunca debe tener geometría asignada en la tabla de modelos"
    );
    assert_eq!(s.unresolved_cmds, 0);
    assert_eq!(
        s.dropped, 0,
        "Bob área 1 debe caber en MAX_VISIBLE_TRIS sin huecos"
    );
    assert_eq!(
        r.renderer.hay_uv(),
        archive.header().textures_size > 0,
        "hay_uv debe activarse si y solo si el blob incluye atlas real de texturas"
    );
    assert!(
        s.triangles > 400 && s.culled_backface > 100,
        "el backface culling debe conservar el frente y descartar el reverso: {s:?}"
    );

    // La banda superior debe dejar ver cielo azul sobre el horizonte (no un bloque fantasma de
    // `MODEL_NONE`), y la mitad inferior debe tener suelo de hierba/sendero recortado al near-plane.
    let px = pantalla.pixeles();
    let cielo_visible = px[..Pantalla::ancho() * 80]
        .iter()
        .filter(|&&argb| {
            let r8 = (argb >> 16) & 0xFF;
            let b8 = argb & 0xFF;
            b8 > 180 && b8 > r8 + 60
        })
        .count();
    assert!(
        cielo_visible > 3_000,
        "el cielo azul de Bob debe verse despejado en el arranque: {cielo_visible} px"
    );
    let mitad = px.len() / 2;
    let verdes_o_tierra = px[mitad..]
        .iter()
        .filter(|&&argb| {
            let r8 = (argb >> 16) & 0xFF;
            let g8 = (argb >> 8) & 0xFF;
            let b8 = argb & 0xFF;
            (g8 > b8 + 20 && g8 > 60) || (r8 > b8 + 25 && g8 > 70)
        })
        .count();
    assert!(
        verdes_o_tierra > 5_000,
        "el suelo de hierba/sendero frente a Mario debe cubrir la mitad inferior: {verdes_o_tierra} px"
    );

    if let Ok(dir) = std::env::var("RM64_SNAPSHOT_DIR") {
        use rm64_core::console_flow::ConsolaN64;

        let base = std::path::Path::new(&dir);
        let _ = std::fs::create_dir_all(base);

        let render_consola = |runner: &mut HostRunner,
                              consola: &ConsolaN64,
                              step_out: rm64_core::console_flow::ConsoleStepOutput,
                              pant: &mut Pantalla| {
            if let Some(solid) = runner
                .sim
                .level
                .level
                .solid_backdrop_for_area(runner.sim.level.area_index)
            {
                runner.renderer.set_clear_color(solid);
            } else {
                let (top, bot) = runner.sim.level.level.sky_gradient();
                runner.renderer.set_sky_gradient(top, bot);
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
            let uvs = ((runner.sim.frame.wrapping_mul(2)) & 0x7FF) as i16;
            runner.renderer.set_uv_scroll(uvs, uvs);
            runner
                .renderer
                .set_view_and_projection(step_out.view, step_out.proj);
            runner.renderer.begin_frame();
            let dm = consola.dynamic_mesh(runner.assets.as_ref());
            runner.renderer.draw_with_dynamic(&runner.draw_list, dm);
            pant.componer(&mut runner.renderer);
        };

        let mut consola = Box::new(ConsolaN64::const_new());
        let mut mem = rm64_core::ControllerState::memoria();

        // 0. Logo 3D inicial de Super Mario 64 (`SplashLogo`, fotograma 36).
        let mut last_out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        for _ in 1..36 {
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("splash_logo_3d.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 1. Portada 3D: cabeza elástica de Goddard sobre mosaico "SUPER MARIO 64".
        for _ in 36..140 {
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &mem.siguiente(0, 0, 0),
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("title_goddard_3d.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 2. Sala 3D de File Select (`MARIO A..D`, `SCORE`, `COPY`, `ERASE`, `SOUND`, guante 3D).
        let press_start = mem.siguiente(0, 0, rm64_core::buttons::START);
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &press_start,
            &[],
            None,
            &mut r.draw_list,
        );
        for _ in 0..24 {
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
        consola.file_select.cursor_x = 118.0;
        consola.file_select.cursor_y = 88.0;
        last_out = consola.step_and_build(
            &mut r.sim,
            &mut r.save,
            r.assets.as_ref(),
            &mem.siguiente(0, 0, 0),
            &[],
            None,
            &mut r.draw_list,
        );
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("file_select_3d.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 3. Exterior del Castillo de Peach (`CastleGrounds`) con Mario corriendo en zancada (`0x72`),
        //    skybox panorámico, cascada animada y vidriera de Peach.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(LevelId::CastleGrounds, 1, 0x04);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::CastleGrounds,
            1,
            0x04,
            r.assets.as_ref(),
        );
        for _ in 0..35 {
            let inp = mem.siguiente(0, 0, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        for _ in 0..68 {
            let inp = mem.siguiente(0, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("castle_grounds.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 4. Bob-omb Battlefield (`Course 1`) con cañón abierto, Bob-omb Buddies, isla flotante, puente y montaña.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.save.unlock_cannon(0);
        r.sim.level.curr_act = 2;
        r.entrar_y_colocar(LevelId::Bob, 1, 0x0A);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Bob,
            1,
            0x0A,
            r.assets.as_ref(),
        );
        r.sim.level.curr_act = 2;
        if let Some(a) = r.assets.as_ref() {
            r.sim.poblar_area(a, LevelId::Bob as u8, 1);
        }
        for _ in 0..42 {
            let inp = mem.siguiente(0, 0, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        for _ in 0..24 {
            let inp = mem.siguiente(-8, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("bob_omb_battlefield.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 5. Vestíbulo principal del Castillo de Peach (`CastleInside`) desde el interior sobre la alfombra del Sol.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(LevelId::CastleInside, 1, 0x00);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::CastleInside,
            1,
            0x00,
            r.assets.as_ref(),
        );
        r.sim.mario.pos = rm64_math::Vec3f::new(-1_023.0, 0.0, 1_850.0);
        r.sim.mario.face_angle.0 = rm64_math::Angle(-0x8000_i32 as i16);
        r.sim.mario.set_action(rm64_core::mario::actions::ACT_IDLE);
        r.sim
            .camera
            .snap_for_area(LevelId::CastleInside, 1, &r.sim.mario);
        for _ in 0..22 {
            let inp = mem.siguiente(0, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("castle_inside_lobby.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 6. Jolly Roger Bay (`Course 3`) — Nado superficial sobre la bahía translúcida con barco y medallón POWER.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(LevelId::Jrb, 1, 0x0A);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Jrb,
            1,
            0x0A,
            r.assets.as_ref(),
        );
        for _ in 0..36 {
            let inp = mem.siguiente(0, 0, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        for _ in 0..56 {
            let inp = mem.siguiente(0, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        for f in 0..54 {
            let btn = if f % 14 == 0 {
                rm64_core::buttons::A
            } else {
                0
            };
            let inp = mem.siguiente(0, 80, btn);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("jolly_roger_bay_shore.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 7. Jolly Roger Bay (`Course 3`) — Nado submarino frente a los 4 cofres 3D con medallón POWER,
        //    8 cuñas, burbujas especulares `bubble.rgba16`, sombra en el lecho marino e insignia Lakitu.
        r.sim.mario.pos = rm64_math::Vec3f::new(-1_730.0, -2_640.0, -640.0);
        r.sim.mario.vel = rm64_math::Vec3f::ZERO;
        r.sim.mario.forward_vel = 10.0;
        r.sim.mario.face_angle = (
            rm64_math::Angle(-0x8000_i32 as i16),
            rm64_math::Angle(-0x0900),
            rm64_math::Angle(0),
        );
        r.sim.mario.water_level = 1_024.0;
        r.sim.mario.health = 0x0780; // 7 cuñas azules + 1 vacía como en la inmersión de SM64
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_BREASTSTROKE);
        r.sim.camera.snap_for_area(LevelId::Jrb, 1, &r.sim.mario);
        for f in 0..24 {
            let btn = if f == 2 || f == 15 {
                rm64_core::buttons::A
            } else {
                0
            };
            let inp = mem.siguiente(0, 68, btn);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("jolly_roger_bay_underwater.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 8. The Princess's Secret Slide (`PSS`) — Deslizamiento sentado (`ACT_BUTT_SLIDE`) con cronómetro `TIME`.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(LevelId::Pss, 1, 0x0A);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Pss,
            1,
            0x0A,
            r.assets.as_ref(),
        );
        for _ in 0..155 {
            let inp = mem.siguiente(0, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("princess_secret_slide.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );

        // 9. Bowser in the Dark World — Arena de Bowser 1 (`Bowser1`) con Bowser 3D de 109 huesos,
        //    bombas perimetrales y cámara `BossFight`.
        r.sim.objects = rm64_core::ObjectPool::VACIO;
        r.entrar_y_colocar(LevelId::Bowser1, 1, 0x0A);
        consola.jump_to_gameplay(
            &mut r.sim,
            &r.save,
            LevelId::Bowser1,
            1,
            0x0A,
            r.assets.as_ref(),
        );
        for _ in 0..42 {
            let inp = mem.siguiente(0, 0, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        for _ in 0..38 {
            let inp = mem.siguiente(-24, 80, 0);
            last_out = consola.step_and_build(
                &mut r.sim,
                &mut r.save,
                r.assets.as_ref(),
                &inp,
                &[],
                None,
                &mut r.draw_list,
            );
        }
        render_consola(&mut r, &consola, last_out, &mut pantalla);
        escribe_png_argb(
            &base.join("bowser_1_arena.png"),
            Pantalla::ancho(),
            Pantalla::alto(),
            pantalla.pixeles(),
        );
    }
}

/// **Mario articula sus extremidades y torso 3D (`struct Animation`) al caminar, correr y parar,
/// en vez de desplazarse rígidamente flotando hacia adelante.**
#[test]
fn mario_anima_esqueleto_3d_al_caminar_correr_y_parar_sin_flotar() {
    use rm64_core::level::LevelId;
    use rm64_core::mario::animation::ids as anim_ids;
    use rm64_core::ControllerState;

    let Some(mut r) = runner_con_assets() else {
        return;
    };

    let grounds = LevelId::from_u8(16).expect("Castle Grounds es el nivel 16");
    let (_, _, colocado) = r.entrar_y_colocar(grounds, 1, 0x04);
    assert!(
        colocado,
        "Mario debe colocarse en el nodo 0x04 de Castle Grounds"
    );

    // Aterrizar y estabilizar a Mario en reposo (`ACT_IDLE`).
    for _ in 0..80 {
        let _ = r.step_frame(ControllerState::NEUTRAL);
    }
    assert!(
        matches!(
            r.sim.mario.active_visual_anim().id,
            Some(anim_ids::IDLE_HEAD_LEFT | anim_ids::IDLE_HEAD_RIGHT | anim_ids::IDLE_HEAD_CENTER)
        ),
        "tras aterrizar debe animar reposo IDLE_HEAD_*, no {:?}",
        r.sim.mario.active_visual_anim().id
    );

    // Empujar el stick hacia adelante: Mario debe pasar por caminata (`0x48`) a carrera (`0x72`)
    // y las matrices 3D relativas de sus huesos extremidades (`DrawList` del esqueleto) deben
    // oscilar fotograma a fotograma respecto a `mario.pos` (no traslación rígida congelada).
    let correr = ControllerState {
        stick_x: 0,
        stick_y: 80,
        ..ControllerState::NEUTRAL
    };
    let archive = r.assets.expect("hay blob");
    let mut vio_walking = false;
    let mut vio_running = false;
    let mut offsets_pie_z = Vec::new();

    for f in 0..35_u32 {
        let _ = r.step_frame(correr);
        let id = r.sim.mario.active_visual_anim().id;
        if id == Some(anim_ids::WALKING) {
            vio_walking = true;
        }
        if id == Some(anim_ids::RUNNING) {
            vio_running = true;
        }

        let mut solo_mario = rm64_assets::DrawList::new();
        let emitidos = rm64_core::skeleton::try_push_mario_realtime(
            &archive,
            &r.sim.mario,
            rm64_core::skeleton::MarioVisualParams::default(),
            f,
            r.sim.level.current_room,
            &mut solo_mario,
        )
        .expect("esqueleto de Mario presente en assets.bin");
        assert!(
            emitidos >= 12,
            "Mario debe emitir sus huesos 3D ({emitidos})"
        );

        // Último hueso extremidad: desplazamiento relativo a `mario.pos` en el plano horizontal.
        let ultimo = solo_mario.cmds().last().expect("hay huesos");
        let rel_dx = ultimo.transform[3][0] - r.sim.mario.pos.x;
        let rel_dz = ultimo.transform[3][2] - r.sim.mario.pos.z;
        offsets_pie_z.push((rel_dx, rel_dz));
    }

    assert!(
        vio_walking || vio_running,
        "Mario debe entrar en WALKING/RUNNING"
    );
    assert!(
        vio_running,
        "a máxima velocidad Mario debe alcanzar RUNNING (0x72)"
    );
    assert!(
        r.sim.mario.torso_angle[0] > 1_000,
        "al correr el torso debe inclinarse hacia adelante (`torso_angle[0] = {}`)",
        r.sim.mario.torso_angle[0]
    );
    let variacion = offsets_pie_z
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .fold(0.0_f32, f32::max);
    assert!(
        variacion > 3.0,
        "las extremidades 3D de Mario deben oscilar respecto a su raíz al correr (variación máx = {variacion})"
    );
}

/// **Los cuerpos esféricos `GEO_BILLBOARD` de Bob-ombs (`0xBC`) y Bob-omb Buddies (`0xC3`) se
/// renderizan sólidos desde los 360°, y los cañones (`0x80` + `0x7F` / `0xC9`) respetan `ACT_1..6`.**
#[test]
fn bobombs_opacos_360_grados_y_canones_completos_por_acto() {
    use rm64_assets::draw_flags;
    use rm64_core::draw::FrameDrawListBuilder;
    use rm64_core::level::LevelId;
    use rm64_core::objects::{BehaviorType, ObjectPool};
    use rm64_math::Mat4;

    let Some(mut r) = runner_con_assets() else {
        return;
    };

    // 1. Bob-omb negro (`0xBC`) y Bob-omb Buddy rosa (`0xC3`) vistos desde 4 ángulos cardinales.
    for &(modelo, bhv) in &[
        (0xBC_u8, BehaviorType::Bobomb),
        (0xC3_u8, BehaviorType::Static),
    ] {
        let mut pool = ObjectPool::VACIO;
        pool.spawn_del_nivel(
            Vec3f::ZERO,
            bhv,
            modelo,
            0,
            rm64_assets::Spawn::SIN_COMPORTAMIENTO,
        )
        .expect("cabe");
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, 350.0);
        r.sim.mario.visible = false;

        let mut lista = rm64_assets::DrawList::new();
        FrameDrawListBuilder::build_ext(
            r.assets.as_ref(),
            LevelId::Bob as u8,
            0, // área 0 sin terreno para medir únicamente los píxeles del actor
            1,
            12,
            &r.sim.mario,
            &pool,
            &mut lista,
        );

        let bb_cmds: Vec<_> = lista
            .cmds()
            .iter()
            .filter(|c| (c.flags & draw_flags::BILLBOARD) != 0)
            .collect();
        assert!(
            !bb_cmds.is_empty(),
            "el modelo 0x{modelo:02X} debe emitir su cuerpo esférico con draw_flags::BILLBOARD"
        );
        let escala_bb = Vec3f::new(
            bb_cmds[0].transform[0][0],
            bb_cmds[0].transform[0][1],
            bb_cmds[0].transform[0][2],
        )
        .length();
        assert!(
            (escala_bb - 1.0).abs() < 1e-2,
            "el cuerpo billboard de 0x{modelo:02X} debe tener escala 1.0 (±49 u), no 0.375 ({escala_bb})"
        );

        let proj = Mat4::perspective(45.0, 240.0 / 160.0, 50.0, 8_000.0, 1.0);
        for &(cx, cz) in &[(0.0, 280.0), (280.0, 0.0), (0.0, -280.0), (-280.0, 0.0)] {
            let view = Mat4::look_at(Vec3f::new(cx, 60.0, cz), Vec3f::new(0.0, 45.0, 0.0), 0);
            r.renderer.set_view_and_projection(view, proj);
            r.renderer.begin_frame();
            r.renderer.draw(&lista);
            r.renderer.end_frame();
            assert!(
                r.renderer.stats().pixels > 300,
                "0x{modelo:02X} debe pintar cuerpo sólido opaco desde ({cx}, {cz}), pintó {} px",
                r.renderer.stats().pixels
            );
        }
    }

    // 2. En Bob-omb Battlefield Acto 1 (`curr_act == 1`), en `(-5694, 128, 5600)` está el cañón de
    //    bombas de agua (`0x80` + tubo `0x7F`) sin solapar la tapa `0xC9` de los actos 2..6, y las
    //    5 fosas de cañón de Mario aparecen cerradas con `MODEL_DL_CANNON_LID` (`0xC9`).
    r.sim.mario.visible = true;
    r.sim.level.curr_act = 1;
    r.entrar_y_colocar(LevelId::Bob, 1, 0x0A);

    let en_monticulo_act1: Vec<_> = r
        .sim
        .objects
        .active_objects()
        .filter(|o| (o.pos.x - (-5_694.0)).abs() < 5.0 && (o.pos.z - 5_600.0).abs() < 5.0)
        .map(|o| o.model)
        .collect();
    assert_eq!(
        en_monticulo_act1,
        vec![0x80],
        "en ACT_1 solo debe aparecer bhvWaterBombCannon (0x80) en (-5694, 128, 5600)"
    );
    let tapas_cerradas = r
        .sim
        .objects
        .active_objects()
        .filter(|o| o.model == 0xC9)
        .count();
    assert_eq!(
        tapas_cerradas, 5,
        "las 5 fosas macro_cannon_closed de Bob deben tener su tapa 0xC9 en ACT_1"
    );

    r.sim.mario.pos = Vec3f::new(-5_950.0, 128.0, 5_850.0);
    let mut lista_bob = rm64_assets::DrawList::new();
    FrameDrawListBuilder::build_ext(
        r.assets.as_ref(),
        LevelId::Bob as u8,
        0,
        1,
        15,
        &r.sim.mario,
        &r.sim.objects,
        &mut lista_bob,
    );
    let archive = r.assets.expect("hay blob");
    let malla_tubo = archive
        .model(LevelId::Bob as u8, 0x7F)
        .expect("MODEL_CANNON_BARREL (0x7F) existe en Bob")[0]
        .mesh;
    assert!(
        lista_bob.cmds().iter().any(|c| c.mesh.0 == malla_tubo),
        "el cañón 0x80 debe acoplar y dibujar su tubo negro MODEL_CANNON_BARREL (0x7F)"
    );

    // 3. En Acto 2 (`curr_act == 2`), el montículo pasa a `bhvCannonClosed` (`0xC9`, total 6 tapas)
    //    junto a `bhvBobombBuddyOpensCannon`, y hablar (`B`) con el Buddy abre todos los cañones (`0x80`).
    r.sim.level.curr_act = 2;
    r.poblar_area();
    assert_eq!(
        r.sim
            .objects
            .active_objects()
            .filter(|o| o.model == 0xC9)
            .count(),
        6,
        "en ACT_2 las 6 fosas de cañón de Mario empiezan cerradas con tapa 0xC9"
    );
    r.sim.mario.pos = Vec3f::new(-5_723.0, 140.0, 6_060.0);
    r.sim.mario.set_action(rm64_core::mario::actions::ACT_IDLE);
    let mut mem = rm64_core::ControllerState::memoria();
    let _ = mem.siguiente(0, 0, 0);
    let hablar = mem.siguiente(0, 0, rm64_core::buttons::B);
    let out = r.sim.objects.process_world_gameplay(
        &mut r.sim.mario,
        &hablar,
        r.save.file(),
        LevelId::Bob,
        0,
        false,
    );
    assert_eq!(out.opened_dialog, Some(105));
    assert_eq!(
        r.sim
            .objects
            .active_objects()
            .filter(|o| o.model == 0xC9)
            .count(),
        0,
        "tras hablar con bhvBobombBuddyOpensCannon todas las tapas 0xC9 deben abrirse a 0x80"
    );
}

/// Codificador PNG RGB8 sin pérdida con filtrado adaptativo por línea (`None/Sub/Up/Paeth`) y
/// compresión LZ77 + Huffman fijo RFC 1951 (`BTYPE=01`), cero dependencias externas.
fn escribe_png_argb(ruta: &std::path::Path, ancho: usize, alto: usize, argb: &[u32]) {
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let ini = out.len();
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let c = crc32(&out[ini..]);
        out.extend_from_slice(&c.to_be_bytes());
    }

    fn paeth(a: u8, b: u8, c: u8) -> u8 {
        let (ia, ib, ic) = (i32::from(a), i32::from(b), i32::from(c));
        let p = ia + ib - ic;
        let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
        if pa <= pb && pa <= pc {
            a
        } else if pb <= pc {
            b
        } else {
            c
        }
    }

    // 1. Filtrado adaptativo PNG por fila (`bpp = 3`), ideal para la expansión `2x` de `240x160 -> 480x320`.
    let stride = ancho * 3;
    let mut prev_row = vec![0_u8; stride];
    let mut curr_row = vec![0_u8; stride];
    let mut cand = vec![0_u8; stride];
    let mut best_row = vec![0_u8; stride];
    let mut crudo = Vec::with_capacity(alto * (1 + stride));

    for y in 0..alto {
        for x in 0..ancho {
            let p = argb[y * ancho + x];
            curr_row[x * 3] = ((p >> 16) & 0xFF) as u8;
            curr_row[x * 3 + 1] = ((p >> 8) & 0xFF) as u8;
            curr_row[x * 3 + 2] = (p & 0xFF) as u8;
        }
        let mut best_filter = 0_u8;
        let mut best_score = u32::MAX;
        for &flt in &[0_u8, 1, 2, 4] {
            let mut score = 0_u32;
            for i in 0..stride {
                let a = if i >= 3 { curr_row[i - 3] } else { 0 };
                let b = prev_row[i];
                let c = if i >= 3 { prev_row[i - 3] } else { 0 };
                let pred = match flt {
                    0 => 0,
                    1 => a,
                    2 => b,
                    _ => paeth(a, b, c),
                };
                let d = curr_row[i].wrapping_sub(pred);
                cand[i] = d;
                score += u32::from((d as i8).unsigned_abs());
            }
            if score < best_score {
                best_score = score;
                best_filter = flt;
                best_row.copy_from_slice(&cand);
            }
        }
        crudo.push(best_filter);
        crudo.extend_from_slice(&best_row);
        prev_row.copy_from_slice(&curr_row);
    }

    // 2. Compresor DEFLATE RFC 1951 (`BFINAL=1, BTYPE=01` Huffman fijo + ventana LZ77 de 32 KiB).
    struct BitWriter {
        buf: Vec<u8>,
        acc: u32,
        bits: u8,
    }
    impl BitWriter {
        fn push_lsb(&mut self, val: u32, n: u8) {
            self.acc |= val << self.bits;
            self.bits += n;
            while self.bits >= 8 {
                self.buf.push((self.acc & 0xFF) as u8);
                self.acc >>= 8;
                self.bits -= 8;
            }
        }
        fn push_huff(&mut self, code: u32, n: u8) {
            let mut rev = 0_u32;
            for i in 0..n {
                if (code >> (n - 1 - i)) & 1 != 0 {
                    rev |= 1 << i;
                }
            }
            self.push_lsb(rev, n);
        }
        fn push_lit_or_len(&mut self, sym: u16) {
            match sym {
                0..=143 => self.push_huff(0x30 + u32::from(sym), 8),
                144..=255 => self.push_huff(0x190 + u32::from(sym - 144), 9),
                256..=279 => self.push_huff(u32::from(sym - 256), 7),
                _ => self.push_huff(0xC0 + u32::from(sym - 280), 8),
            }
        }
        fn finish(mut self) -> Vec<u8> {
            if self.bits > 0 {
                self.buf.push((self.acc & 0xFF) as u8);
            }
            self.buf
        }
    }

    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    let mut bw = BitWriter {
        buf: vec![0x78, 0x9C],
        acc: 0,
        bits: 0,
    };
    bw.push_lsb(1, 1); // BFINAL = 1
    bw.push_lsb(1, 2); // BTYPE  = 01 (Fixed Huffman)

    let n = crudo.len();
    let mut head = vec![usize::MAX; 8_192];
    let mut prev = vec![usize::MAX; n];
    let hash3 = |pos: usize| -> usize {
        ((usize::from(crudo[pos]) << 10)
            ^ (usize::from(crudo[pos + 1]) << 5)
            ^ usize::from(crudo[pos + 2]))
            & 8_191
    };

    let mut pos = 0_usize;
    while pos < n {
        let mut best_len = 0_usize;
        let mut best_dist = 0_usize;
        if pos + 3 <= n {
            let h = hash3(pos);
            let mut cur = head[h];
            let mut steps = 0_usize;
            while cur != usize::MAX && pos - cur <= 32_768 && steps < 48 {
                let max_l = (n - pos).min(258);
                if crudo[cur + best_len.min(max_l - 1)] == crudo[pos + best_len.min(max_l - 1)] {
                    let mut l = 0_usize;
                    while l < max_l && crudo[cur + l] == crudo[pos + l] {
                        l += 1;
                    }
                    if l >= 3 && l > best_len {
                        best_len = l;
                        best_dist = pos - cur;
                        if l == 258 {
                            break;
                        }
                    }
                }
                cur = prev[cur];
                steps += 1;
            }
            prev[pos] = head[h];
            head[h] = pos;
        }

        if best_len >= 3 {
            let mut li = 28_usize;
            for k in 0..28 {
                if (best_len as u16) < LEN_BASE[k + 1] {
                    li = k;
                    break;
                }
            }
            bw.push_lit_or_len(257 + li as u16);
            if LEN_EXTRA[li] > 0 {
                bw.push_lsb(u32::from(best_len as u16 - LEN_BASE[li]), LEN_EXTRA[li]);
            }
            let mut di = 29_usize;
            for k in 0..29 {
                if (best_dist as u16) < DIST_BASE[k + 1] {
                    di = k;
                    break;
                }
            }
            bw.push_huff(di as u32, 5);
            if DIST_EXTRA[di] > 0 {
                bw.push_lsb(u32::from(best_dist as u16 - DIST_BASE[di]), DIST_EXTRA[di]);
            }
            for adv in 1..best_len {
                if pos + adv + 3 <= n {
                    let h2 = hash3(pos + adv);
                    prev[pos + adv] = head[h2];
                    head[h2] = pos + adv;
                }
            }
            pos += best_len;
        } else {
            bw.push_lit_or_len(u16::from(crudo[pos]));
            pos += 1;
        }
    }
    bw.push_lit_or_len(256); // EOB

    let mut zlib = bw.finish();
    let (mut s1, mut s2) = (1_u32, 0_u32);
    for &b in &crudo {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    let mut png = vec![137, 80, 78, 71, 13, 10, 26, 10];
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(ancho as u32).to_be_bytes());
    ihdr.extend_from_slice(&(alto as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    assert!(
        png.len() < crudo.len() / 2,
        "el PNG comprimido ({} B) debe ser < 50% de los bytes crudos ({} B)",
        png.len(),
        crudo.len()
    );
    let _ = std::fs::write(ruta, png);
}
