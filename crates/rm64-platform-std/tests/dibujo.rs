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
