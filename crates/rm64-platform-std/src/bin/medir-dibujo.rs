//! Cuántos triángulos pide cada área, contra lo que el rasterizador puede guardar.
//!
//! # Por qué hace falta un número y no una estimación
//!
//! `MAX_VISIBLE_TRIS` es un presupuesto de memoria: cada triángulo cuesta 40 bytes de
//! `ScreenTriangle` más 12 de `TriUv`, y en el ESP32-S3 esos bytes salen de una DRAM que ya está
//! llena. Subirlo «a ojo» significa o no arrancar, o dejar el mundo con agujeros sin saberlo —
//! `push_triangle` descarta en silencio cuando el array se llena, y lo único que queda es el
//! contador `dropped`.
//!
//! Contar piezas sobre el blob **no sirve** para esto: un modelo trae todas las ramas de sus
//! selectores (las tres poses de una mano, los gestos de una cara) y solo se dibuja una, así que
//! un conteo crudo multiplica por varias veces lo que de verdad llega al rasterizador. Aquí se
//! mide después de construir la `DrawList`, proyectar y descartar caras traseras, que es
//! exactamente el punto donde se llena el array.
//!
//! ```text
//! cargo run --release -q -p rm64-platform-std --bin medir-dibujo
//! ```

use rm64_core::level::LevelId;
use rm64_platform_std::HostRunner;
use rm64_render::Renderer as _;

/// Frames que se simulan antes de medir.
///
/// No se mide el primero: en el frame cero Mario está en el punto de aparición, que suele estar
/// en el aire, y la cámara todavía no ha convergido. Unos pocos frames bastan para que caiga al
/// suelo y la cámara se coloque donde va a estar de verdad.
const FRAMES: usize = 30;

fn main() {
    let ruta = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/assets.bin".to_string());

    let Some(archive) = std::fs::read(&ruta)
        .ok()
        .and_then(|b| rm64_assets::AssetArchive::parse(b.leak()))
    else {
        eprintln!("no se pudo leer {ruta} — corre antes `cargo run -p asset-extract`");
        std::process::exit(1);
    };

    println!("RM64 — presupuesto de triángulos por área");
    println!(
        "{FRAMES} frames antes de medir | MAX_VISIBLE_TRIS = {}\n",
        rm64_render::budget::MAX_VISIBLE_TRIS
    );
    println!(
        "{:<16} {:>3} {:>7} {:>8} {:>8} {:>8} {:>8}",
        "nivel", "ár", "órdenes", "terreno", "MARIO", "objetos", "PERDIDOS"
    );
    println!("{}", "-".repeat(74));

    let mut peor = 0_usize;
    let mut peor_nombre = String::new();
    let mut areas_que_desbordan = 0_usize;
    let mut areas_que_desbordan_ordenes = 0_usize;
    let mut areas_que_desbordan_bins = 0_usize;

    for v in 0..=u8::MAX {
        let Some(nivel) = LevelId::from_u8(v) else {
            continue;
        };
        if nivel.folder().is_none() {
            continue;
        }

        for area in 0..=8_u8 {
            // Runner nuevo por área: `poblar_area` instancia, no reemplaza.
            let mut runner = nuevo_runner(archive);

            let (superficies, objetos, _) = runner.entrar_y_colocar(nivel, area, 0x0A);
            if superficies == 0 && objetos == 0 {
                continue;
            }

            let mut lista = runner.step_frame(Default::default()).clone();
            for _ in 1..FRAMES {
                lista = runner.step_frame(Default::default()).clone();
            }

            // **Con la configuración de la placa, no con la de por defecto.** El descarte de
            // caras traseras viene apagado de fábrica y solo lo enciende el binario del ESP32
            // (`rm64_esp32.rs`). Medir sin él da el doble de triángulos que los que la placa
            // llegaría a guardar, y ese número no sirve para dimensionar nada.
            runner.renderer.set_backface_culling(true);

            // **De dónde salen los triángulos**, que es lo que decide qué recorte sirve. Con el
            // grueso en el terreno haría falta LOD por rango; con el grueso en Mario, lo que hay
            // que mirar es su modelo. Se separa dibujando listas parciales.
            let mut parcial = rm64_assets::DrawList::new();
            let mide = |lista: &rm64_assets::DrawList, r: &mut rm64_render::SoftwareRenderer| {
                r.begin_frame();
                r.draw(lista);
                let t = r.stats();
                t.triangles + t.dropped
            };

            let (terreno, mario) = match runner.assets.as_ref() {
                Some(a) => {
                    rm64_core::draw::FrameDrawListBuilder::push_area(
                        a,
                        nivel as u8,
                        area,
                        &mut parcial,
                    );
                    let terreno = mide(&parcial, &mut runner.renderer);

                    parcial.clear();
                    rm64_core::draw::FrameDrawListBuilder::push_model(
                        a,
                        nivel as u8,
                        rm64_core::draw::MODEL_MARIO,
                        runner.sim.mario.pos,
                        runner.sim.mario.face_angle.0 .0,
                        &mut parcial,
                    );
                    (terreno, mide(&parcial, &mut runner.renderer))
                }
                None => (0, 0),
            };

            // `begin_frame` + `draw` y NO `end_frame`: rasterizar los tiles no hace falta para
            // contar, y duplicaría el trabajo de las 45 áreas.
            runner.renderer.begin_frame();
            runner.renderer.draw(&lista);
            let s = runner.renderer.stats();

            // Lo que de verdad pidió la escena: lo que entró más lo que no cupo.
            let pedidos = s.triangles + s.dropped;
            if pedidos > peor {
                peor = pedidos;
                peor_nombre = format!("{nivel:?} área {area}");
            }
            if s.dropped > 0 {
                areas_que_desbordan += 1;
            }
            if s.bins_desbordados > 0 {
                areas_que_desbordan_bins += 1;
            }
            if lista.dropped() > 0 {
                areas_que_desbordan_ordenes += 1;
            }

            println!(
                "{:<16} {:>3} {:>7} {:>8} {:>8} {:>8} {:>8}",
                format!("{nivel:?}"),
                area,
                lista.cmds().len(),
                terreno,
                mario,
                pedidos.saturating_sub(terreno + mario),
                s.dropped
            );
        }
    }

    println!("{}", "-".repeat(74));
    println!("peor área: {peor_nombre} con {peor} triángulos pedidos");
    println!(
        "áreas que desbordan MAX_VISIBLE_TRIS ({}): {areas_que_desbordan}",
        rm64_render::budget::MAX_VISIBLE_TRIS
    );
    println!(
        "áreas que desbordan DrawList::CAPACITY ({}): {areas_que_desbordan_ordenes}",
        rm64_assets::DrawList::CAPACITY
    );
    // Tope distinto y fallo distinto: este deja un agujero en un rectángulo de 80×40 concreto,
    // no repartido por toda la imagen. Se descartaba en silencio hasta que se le puso contador.
    println!(
        "áreas que desbordan BIN_CAPACITY ({}): {areas_que_desbordan_bins}",
        rm64_render::budget::BIN_CAPACITY
    );
    println!(
        "\nmemoria si MAX_VISIBLE_TRIS cubriera el peor caso: {} B ({} KiB)",
        peor * 52,
        peor * 52 / 1024
    );
    println!("  (40 B de ScreenTriangle + 12 B de TriUv por triángulo)");
}

#[inline(never)]
fn nuevo_runner(archive: rm64_assets::AssetArchive<'static>) -> Box<HostRunner> {
    let mut r = Box::new(HostRunner::new());
    r.set_assets(archive);
    r
}
