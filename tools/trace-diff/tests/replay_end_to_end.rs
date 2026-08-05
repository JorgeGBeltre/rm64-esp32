//! La cadena completa, de punta a punta: `.inp` → `InputSource` → simulación → trace →
//! comparación.
//!
//! # Qué prueba que no probaba nada anterior
//!
//! `tests/pipeline.rs` valida el formato de trace con frames **sintéticos**: comprueba que
//! el escritor y el comparador se entienden. Eso es necesario pero no toca el motor.
//!
//! Esto recorre las costuras de verdad: lee una de las 7 secuencias base del disco, la
//! reproduce a través del trait `InputSource`, corre la física real de `rm64-core`, captura
//! el estado en `TraceFrame` y lo compara con `trace-diff`.
//!
//! Es la diferencia entre "las fronteras están declaradas y el CI verifica el grafo" y
//! "los datos atraviesan las fronteras". Hasta ahora el proyecto tenía lo primero: cuatro
//! traits de frontera congelados con **cero implementaciones** entre tres de ellos, y una
//! maquinaria de golden traces que nunca había visto un frame de física real.
//!
//! # Lo que sigue faltando para cerrar M0
//!
//! Los volcados de la **referencia**. Estos tests comparan RM64 contra sí mismo, así que
//! detectan no-determinismo pero **no** infidelidad: si la física es determinista y está
//! mal, pasan igual. Producir el otro lado requiere instrumentar la descompilación, que es
//! trabajo sobre el árbol de `sm64`.
//!
//! Conviene tenerlo presente para no confundir una barra verde con fidelidad demostrada.

use rm64_platform_std::{trace_to_bytes, HostRunner, ReplayInput};
use std::path::PathBuf;
use trace_diff::Trace;

/// Las 7 secuencias que exige el Definition of Done de M0.
const SECUENCIAS: [&str; 7] = [
    "idle", "walk", "jumps", "wallkick", "slide", "water", "edge",
];

fn ruta(nombre: &str) -> PathBuf {
    // `CARGO_MANIFEST_DIR` es `tools/trace-diff`, así que hay que subir dos niveles.
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/inputs")
        .join(format!("{nombre}.inp"))
}

fn reproducir(nombre: &str, frames: usize) -> Trace {
    let mut input = ReplayInput::from_file(ruta(nombre))
        .unwrap_or_else(|e| panic!("no se pudo cargar {nombre}.inp: {e}"));

    let mut runner = HostRunner::new();
    let frames = runner.run_replay(&mut input, frames);

    let bytes = trace_to_bytes(&frames).expect("la serialización no debe fallar");
    let text = String::from_utf8(bytes).expect("el trace debe ser UTF-8");
    Trace::parse(&text).expect("el trace debe parsear")
}

/// Las 7 secuencias se cargan y tienen al menos los 600 frames que M6 exige.
///
/// Es lo primero que se rompería si alguien edita un `.inp` y se pasa de listo con el
/// repetidor, y es barato de comprobar.
#[test]
fn las_siete_secuencias_existen_y_llegan_a_600_frames() {
    for nombre in SECUENCIAS {
        let input = ReplayInput::from_file(ruta(nombre))
            .unwrap_or_else(|e| panic!("no se pudo cargar {nombre}.inp: {e}"));

        assert!(
            input.len() >= 600,
            "{nombre}.inp tiene {} frames; M6 exige 600+ para validar la física",
            input.len()
        );
    }
}

/// **La propiedad central: la simulación es determinista.**
///
/// Reproducir la misma secuencia dos veces debe dar traces byte-idénticos. Sin esto los
/// golden traces no significan nada — una divergencia contra la referencia podría ser
/// infidelidad o podría ser ruido, y no habría forma de distinguirlas.
///
/// Se corren las 7 secuencias completas, no una muestra: el no-determinismo suele venir de
/// estado que se arrastra, y eso aparece tarde.
#[test]
fn reproducir_la_misma_secuencia_dos_veces_da_diff_cero() {
    for nombre in SECUENCIAS {
        let a = reproducir(nombre, 600);
        let b = reproducir(nombre, 600);

        assert_eq!(
            a.first_divergence(&b),
            None,
            "la secuencia `{nombre}` no es determinista: dos ejecuciones idénticas divergen"
        );
        assert_eq!(a.rows.len(), 600);
    }
}

/// Dos secuencias distintas deben producir traces distintos.
///
/// Parece trivial y no lo es: si la entrada no llegara a la física — por ejemplo si
/// `run_replay` ignorase el `poll()` y simulase con neutro — todos los traces saldrían
/// idénticos y el test anterior pasaría igualmente. Este es el que detecta que la costura
/// `InputSource` → simulación está **conectada**.
#[test]
fn secuencias_distintas_producen_traces_distintos() {
    let idle = reproducir("idle", 600);
    let walk = reproducir("walk", 600);

    assert!(
        idle.first_divergence(&walk).is_some(),
        "`idle` y `walk` producen el mismo trace: la entrada no está llegando a la física"
    );
}

/// El trace tiene el esquema completo y el eje de frames correcto.
///
/// El `frame` de la primera fila debe ser 0. Un off-by-one aquí —fácil de introducir,
/// porque `step_simulation` incrementa el contador antes de que se capture— desplazaría el
/// trace entero y `trace-diff` reportaría divergencia en el frame 0 contra una referencia
/// correcta.
#[test]
fn el_trace_empieza_en_el_frame_cero_y_avanza_de_uno_en_uno() {
    let t = reproducir("walk", 10);

    assert_eq!(t.fields.len(), rm64_core::TRACE_FIELD_COUNT);
    assert_eq!(t.rows.len(), 10);

    for (i, fila) in t.rows.iter().enumerate() {
        let frame = u32::from_str_radix(&fila[0], 16).expect("el campo frame es hex");
        assert_eq!(frame, i as u32, "el eje de frames salta en la fila {i}");
    }
}

/// La entrada registrada en el trace es la que venía en el `.inp`.
///
/// Cierra el círculo: no basta con que entrada distinta dé trace distinto, hay que
/// comprobar que el trace registra **esa** entrada. Si el runner leyera el frame N y
/// registrara el N-1, el determinismo se mantendría y la divergencia contra la referencia
/// sería desconcertante.
#[test]
fn el_trace_registra_la_entrada_que_venia_en_el_inp() {
    // `walk.inp` empieza con 30 frames quieto y luego 150 con el stick a 80.
    let t = reproducir("walk", 40);

    // Columna 2 = stick_y (frame, stick_x, stick_y, ...).
    let stick_y = |fila: &Vec<String>| u32::from_str_radix(&fila[2], 16).expect("hex");

    assert_eq!(stick_y(&t.rows[0]), 0, "el frame 0 debería estar quieto");
    assert_eq!(
        stick_y(&t.rows[29]),
        0,
        "el frame 29 aún debería estar quieto"
    );
    assert_eq!(
        stick_y(&t.rows[30]),
        80,
        "el frame 30 debería tener el stick al frente"
    );
}

/// Mario se mueve con `walk` y no se mueve con `idle`.
///
/// La comprobación de humo de que la física está enganchada de verdad, y no solo de que
/// los bytes fluyen.
#[test]
fn la_fisica_responde_a_la_entrada() {
    let mut idle_input = ReplayInput::from_file(ruta("idle")).expect("idle");
    let mut walk_input = ReplayInput::from_file(ruta("walk")).expect("walk");

    let mut quieto = HostRunner::new();
    quieto.run_replay(&mut idle_input, 300);

    let mut andando = HostRunner::new();
    andando.run_replay(&mut walk_input, 300);

    let d_quieto = quieto.sim.mario.pos.length_squared();
    let d_andando = andando.sim.mario.pos.length_squared();

    assert!(
        d_quieto < 1.0,
        "Mario se movió sin entrada: |pos|² = {d_quieto}"
    );
    assert!(
        d_andando > d_quieto,
        "Mario no se movió con `walk`: |pos|² = {d_andando}"
    );
}

/// Una divergencia de un bit inyectada a mano se localiza en su frame exacto.
///
/// Comprueba que la maquinaria sigue funcionando sobre traces **reales**, no solo sobre los
/// sintéticos de `pipeline.rs`: con datos reales las filas tienen estructura, y un
/// comparador que se apoyase en ella podría fallar de formas que los datos sintéticos no
/// destapan.
#[test]
fn una_divergencia_inyectada_se_localiza_en_traces_reales() {
    let referencia = reproducir("walk", 200);

    let mut actual = referencia.clone();
    // Se altera el último dígito hex de `pos_y` en el frame 137.
    let fila = &mut actual.rows[137];
    let bits = u32::from_str_radix(&fila[5], 16).expect("hex");
    fila[5] = format!("{:08x}", bits ^ 1);

    match referencia.first_divergence(&actual) {
        Some(trace_diff::Divergence::Value { frame, field, .. }) => {
            assert_eq!(frame, 137);
            assert_eq!(field, "pos_y");
        }
        other => panic!("se esperaba divergencia en el frame 137, hubo {other:?}"),
    }
}
