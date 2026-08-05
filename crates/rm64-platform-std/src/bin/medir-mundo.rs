//! Cuánto mundo hay simulado de verdad, área por área.
//!
//! # Para qué sirve un número que no es de rendimiento
//!
//! El proyecto tiene una puerta de rendimiento (`bench_placa` y `benches/history.csv`) y una de
//! regresión (los ocho golden traces). No tenía ninguna que respondiera a **«¿cuánto del juego
//! está puesto?»**, y esa pregunta se estaba contestando leyendo código y contando líneas — que
//! es como se llega a escribir que un hito está terminado cuando no lo está.
//!
//! Esto lo mide: carga cada área de verdad, mete los objetos que el nivel declara, simula unos
//! frames y cuenta qué pasó. Un objeto que no se mueve nunca sale aquí como lo que es.
//!
//! # Qué NO mide
//!
//! Fidelidad. Que un objeto se mueva no dice que se mueva como en la referencia; para eso hace
//! falta el volcado del otro lado, que exige toolchain de MIPS y ROM base. Aquí se mide
//! **cobertura**: cuántas piezas del mundo están conectadas a algo.
//!
//! ```text
//! cargo run --release -q -p rm64-platform-std --bin medir-mundo
//! ```

use rm64_core::level::LevelId;
use rm64_platform_std::HostRunner;

/// Frames que se simulan por área.
///
/// Suficiente para que un objeto con gravedad caiga y toque suelo —a 4 unidades por frame al
/// cuadrado, sesenta frames son unas siete mil unidades— y corto para que las 45 áreas quepan en
/// una ejecución que se pueda repetir cada vez que se toca algo.
const FRAMES: usize = 60;

/// Distancia por debajo de la cual se considera que un objeto no se ha movido.
///
/// No es cero a propósito: la coma flotante mueve un objeto quieto en la última cifra, y contar
/// eso como movimiento daría el 100 % siempre y el número no diría nada.
const EPSILON: f32 = 0.5;

fn main() {
    let mut runner = HostRunner::new();
    if runner.cargar_assets("target/assets.bin").is_err() {
        eprintln!("no se pudo leer target/assets.bin — corre antes `cargo run -p asset-extract`");
        std::process::exit(1);
    }

    println!("RM64 — cuánto mundo está simulado");
    println!("{FRAMES} frames por área, {} áreas con geometría\n", rm64_assets::collision::AREA_COUNT);

    let mut t = Totales::default();

    println!(
        "{:<16} {:>3} {:>7} {:>5} {:>6} {:>6} {:>6} {:>6}",
        "nivel", "ár", "sup", "obj", "movió", "física", "caja", "bucle"
    );
    println!("{}", "-".repeat(62));

    for v in 0..=u8::MAX {
        let Some(nivel) = LevelId::from_u8(v) else {
            continue;
        };
        let Some(carpeta) = nivel.folder() else {
            continue;
        };

        // Hasta ocho y no hasta tres: las áreas de la referencia van de 1 a 3 en casi todos los
        // niveles, y un barrido ajustado a «casi todos» se deja fuera justo el que no cumple —
        // sin decirlo, porque un área que no existe y un área vacía se ven igual desde aquí.
        for area in 0..=8_u8 {
            // Runner nuevo por área: `poblar_area` instancia, no reemplaza, y reutilizarlo
            // acumularía los objetos de las áreas anteriores en el mismo pool.
            let mut runner = HostRunner::new();
            if runner.cargar_assets("target/assets.bin").is_err() {
                continue;
            }

            let (superficies, objetos, _) = runner.entrar_y_colocar(nivel, area, 0x0A);
            if superficies == 0 && objetos == 0 {
                continue;
            }

            let antes: Vec<Info> = runner.objects.active_objects().map(Info::de).collect();

            for _ in 0..FRAMES {
                runner.step_simulation(rm64_core::ControllerState::default());
            }

            let despues: Vec<Info> = runner.objects.active_objects().map(Info::de).collect();

            let movidos = antes
                .iter()
                .zip(&despues)
                .filter(|(a, b)| a.dist2(b) > EPSILON * EPSILON)
                .count();

            let con_fisica = despues.iter().filter(|o| o.fisica).count();
            let con_caja = despues.iter().filter(|o| o.caja).count();
            let con_bucle = despues.iter().filter(|o| o.bucle).count();

            println!(
                "{carpeta:<16} {area:>3} {superficies:>7} {objetos:>5} {movidos:>6} {con_fisica:>6} {con_caja:>6} {con_bucle:>6}"
            );

            t.areas += 1;
            t.superficies += superficies;
            t.objetos += objetos;
            t.movidos += movidos;
            t.con_fisica += con_fisica;
            t.con_gravedad += runner
                .objects
                .active_objects()
                .filter(|o| o.gravity != 0.0)
                .count();
            t.con_caja += con_caja;
            t.con_bucle += con_bucle;
            t.declarados += runner.spawns_declarados();

            for obj in runner.objects.active_objects() {
                let Some(b) = obj.comportamiento() else {
                    continue;
                };
                // Todas sus funciones de bucle, no la primera: 98 scripts tienen más de una y
                // quedarse con una daría objetos que casi funcionan.
                for f in b.loop_fn {
                    *t.bucles.entry(*f).or_default() += 1;
                }
            }
        }
    }

    println!("{}", "-".repeat(62));
    println!(
        "{:<16} {:>3} {:>7} {:>5} {:>6} {:>6} {:>6} {:>6}",
        "TOTAL", t.areas, t.superficies, t.objetos, t.movidos, t.con_fisica, t.con_caja, t.con_bucle
    );

    let pct = |n: usize| (n * 100).checked_div(t.objetos).unwrap_or(0);

    println!();
    println!("De los {} objetos que entraron en el mundo:", t.objetos);
    println!("  {:>4} ({:>2}%) se movieron en {FRAMES} frames", t.movidos, pct(t.movidos));
    println!("  {:>4} ({:>2}%) traen física de la referencia", t.con_fisica, pct(t.con_fisica));
    println!(
        "  {:>4} ({:>2}%) de esos con gravedad distinta de cero",
        t.con_gravedad,
        pct(t.con_gravedad)
    );
    println!("  {:>4} ({:>2}%) traen caja de colisión", t.con_caja, pct(t.con_caja));
    println!("  {:>4} ({:>2}%) tienen función de bucle SIN ejecutor", t.con_bucle, pct(t.con_bucle));

    if t.declarados > t.objetos {
        println!(
            "\nAVISO: el nivel declaraba {} y solo entraron {}: el pool de {} se llenó.",
            t.declarados,
            t.objetos,
            rm64_core::objects::MAX_OBJECTS
        );
    }

    println!(
        "\nLa última fila es la deuda: el script está compilado y no lo llama nadie.\n\
         Ver docs/ESTADO-Y-CAMINO-A-JUGABLE.md."
    );

    reparto_de_bucles(&t.bucles);
}

/// Las funciones de bucle que más objetos del mundo desbloquearían, por orden.
///
/// # Es la pregunta que decide qué se hace después
///
/// «652 objetos sin ejecutor» no dice cuánto trabajo es. Podrían ser 652 funciones distintas
/// —una por objeto, y entonces no hay atajo— o veinte que se repiten, y entonces implementar las
/// primeras cambia el mundo de sitio.
///
/// Se cuenta **por objeto y no por comportamiento**: veinte scripts que usen la misma función
/// valen lo que valgan sus objetos en el mundo, no veinte. Un comportamiento con una sola
/// aparición en todo el juego cuesta lo mismo de implementar y rinde una millonésima parte.
fn reparto_de_bucles(bucles: &std::collections::HashMap<&'static str, usize>) {
    if bucles.is_empty() {
        return;
    }

    let mut v: Vec<(&str, usize)> = bucles.iter().map(|(k, n)| (*k, *n)).collect();
    // Por objetos y, a igualdad, por nombre: dos ejecuciones tienen que dar la misma lista.
    v.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

    let total: usize = v.iter().map(|(_, n)| n).sum();
    println!("\n{} funciones de bucle distintas cubren {total} objetos.", v.len());
    println!("Las que más mundo desbloquean:\n");

    let mut acumulado = 0;
    for (nombre, n) in v.iter().take(15) {
        acumulado += n;
        println!(
            "  {n:>4} obj  ({:>2}% acumulado)  {nombre}",
            acumulado * 100 / total
        );
    }

    // Cuántas hacen falta para la mitad del mundo: es el número que dice si hay atajo.
    let mut mitad = 0;
    let mut acc = 0;
    for (_, n) in &v {
        acc += n;
        mitad += 1;
        if acc * 2 >= total {
            break;
        }
    }
    println!("\n  {mitad} de las {} cubren la mitad de los objetos.", v.len());
}

/// Lo que se mira de un objeto, para no quedarse con una referencia prestada al pool.
struct Info {
    pos: rm64_math::Vec3f,
    fisica: bool,
    caja: bool,
    bucle: bool,
}

impl Info {
    fn de(o: &rm64_core::objects::GameObject) -> Self {
        let b = o.comportamiento();
        Self {
            pos: o.pos,
            fisica: b.is_some_and(|b| b.physics.is_some()),
            caja: b.is_some_and(|b| b.hitbox.is_some()),
            bucle: b.is_some_and(|b| !b.loop_fn.is_empty()),
        }
    }

    /// Distancia al cuadrado, que evita una raíz por objeto y compara igual.
    fn dist2(&self, otro: &Self) -> f32 {
        let d = self.pos - otro.pos;
        d.x * d.x + d.y * d.y + d.z * d.z
    }
}

/// Las sumas de todas las áreas.
#[derive(Default)]
struct Totales {
    areas: usize,
    superficies: usize,
    objetos: usize,
    movidos: usize,
    con_fisica: usize,
    /// De los que traen física, cuántos con gravedad distinta de cero.
    ///
    /// Los dos números separados porque significan cosas distintas: un objeto puede declarar
    /// `SET_OBJ_PHYSICS` con gravedad cero —y muchos lo hacen— para fijar rozamiento o radio de
    /// pared sin caer. Contar solo «trae física» haría pensar que hay 53 objetos que deberían
    /// estar cayendo.
    con_gravedad: usize,
    con_caja: usize,
    con_bucle: usize,
    declarados: usize,
    /// Cuántos objetos del mundo esperan cada función de bucle.
    bucles: std::collections::HashMap<&'static str, usize>,
}
