//! El pipeline de traces de punta a punta. Entregable de M0.
//!
//! Estos tests recorren la cadena completa: `rm64-core` produce `TraceFrame`,
//! `rm64-platform-std` los serializa, y `trace-diff` los compara. Ninguna cadena de
//! CSV está escrita a mano, así que un cambio de formato en cualquiera de los tres
//! extremos rompe aquí en lugar de producir falsos negativos.
//!
//! # Por qué viven en `tools/`
//!
//! ARCHITECTURE §3 regla 5 permite que las herramientas dependan de lo que sea, y este
//! test necesita a la vez el core, la plataforma y el comparador. Ponerlo en cualquiera
//! de las crates del núcleo introduciría una arista prohibida en el grafo — y como el
//! CI verifica ese grafo, ponerlo en el sitio equivocado se detectaría, pero después de
//! haberlo escrito.
//!
//! # Qué NO prueban
//!
//! Que la física sea correcta. Eso requiere los volcados de la referencia, que son el
//! entregable pendiente de M0. Lo que sí prueban es que **si** los volcados
//! existieran, la maquinaria que los compara funciona y detecta lo que debe. Sin esto,
//! el día que lleguen los volcados no se sabría si un diff no-cero viene de la física
//! o del formato.

use rm64_core::TraceFrame;
use rm64_math::{Vec3f, Vec3s};
use rm64_platform_std::trace_to_bytes;
use trace_diff::{Divergence, Trace};

/// Secuencia determinista de frames.
///
/// No pretende ser física real: solo hace variar todos los tipos de campo (`f32`,
/// ángulo `s16`, `u32`, entrada) de forma reproducible, para que un error de
/// serialización específico de un tipo no pase inadvertido.
fn secuencia(frames: u32) -> Vec<TraceFrame> {
    (0..frames)
        .map(|i| {
            let t = i as f32;
            TraceFrame {
                frame: i,
                pos: Vec3f::new(t * 0.5f32, -t, t * 2.25f32),
                vel: Vec3f::new(-t, 0.0f32, t),
                forward_vel: t * 1.5f32,
                // Un ángulo que da la vuelta completa dentro de la secuencia, para
                // ejercitar el wraparound del `i16` en la serialización.
                face_angle: Vec3s::new(0, (i as i32 * 2048) as i16, 0),
                action: 0x0000_0045 + i,
                action_timer: (i % 30) as u16,
                floor_height: -100.0f32,
                ..Default::default()
            }
        })
        .collect()
}

fn parse(frames: &[TraceFrame]) -> Trace {
    let bytes = trace_to_bytes(frames).expect("la serialización no debe fallar");
    let text = String::from_utf8(bytes).expect("el trace debe ser UTF-8");
    Trace::parse(&text).expect("el trace debe parsear")
}

/// El DoD de M0: dos volcados del mismo estado dan **diff cero**.
///
/// Con los volcados de la referencia todavía ausentes, esto es la mitad del criterio
/// que sí se puede verificar hoy: que la cadena escritor→parser→comparador no
/// introduce diferencias por sí misma.
#[test]
fn dos_volcados_identicos_dan_diff_cero() {
    let frames = secuencia(600);
    let a = parse(&frames);
    let b = parse(&frames);

    assert_eq!(
        a.first_divergence(&b),
        None,
        "la cadena de traces introduce diferencias por sí misma"
    );
    assert_eq!(a.rows.len(), 600);
}

/// 600+ frames es lo que M6 exige de las 7 secuencias base. Se comprueba que el
/// formato aguanta esa longitud sin degradarse.
#[test]
fn el_formato_aguanta_la_longitud_que_exige_m6() {
    let a = parse(&secuencia(600));
    assert!(a.rows.len() >= 600);
    assert_eq!(a.fields.len(), rm64_core::TRACE_FIELD_COUNT);
}

/// Una divergencia de **un solo bit** en un `f32`, en un frame concreto de una
/// secuencia larga, debe localizarse en ese frame exacto y en ese campo exacto.
///
/// Es la prueba que de verdad importa: es el escenario real de un bug de física, y es
/// el que el formato decimal no detectaría.
#[test]
fn una_divergencia_de_un_bit_se_localiza_en_su_frame_y_campo() {
    let referencia = secuencia(600);

    let mut actual = referencia.clone();
    // Frame 421 elegido sin más criterio que estar lejos de los bordes: un off-by-one
    // en el conteo de filas se manifestaría como frame 420 o 422.
    actual[421].pos.y = f32::from_bits(actual[421].pos.y.to_bits() ^ 1);

    let a = parse(&referencia);
    let b = parse(&actual);

    match a.first_divergence(&b) {
        Some(Divergence::Value { frame, field, .. }) => {
            assert_eq!(frame, 421, "señaló el frame equivocado");
            assert_eq!(field, "pos_y", "señaló el campo equivocado");
        }
        other => panic!("se esperaba una divergencia de valor, hubo {other:?}"),
    }
}

/// Una divergencia en el primer frame también se localiza. El caso límite del test
/// anterior por el otro extremo.
#[test]
fn una_divergencia_en_el_frame_cero_se_localiza() {
    let referencia = secuencia(10);
    let mut actual = referencia.clone();
    actual[0].forward_vel = 1.0f32;

    match parse(&referencia).first_divergence(&parse(&actual)) {
        Some(Divergence::Value { frame, field, .. }) => {
            assert_eq!(frame, 0);
            assert_eq!(field, "forward_vel");
        }
        other => panic!("se esperaba divergencia en el frame 0, hubo {other:?}"),
    }
}

/// Un replay que se corta antes es un fallo, no un éxito parcial.
#[test]
fn un_replay_truncado_se_detecta_como_divergencia_de_longitud() {
    let referencia = secuencia(600);
    let truncado = secuencia(599);

    assert!(matches!(
        parse(&referencia).first_divergence(&parse(&truncado)),
        Some(Divergence::Length {
            reference: 600,
            actual: 599
        })
    ));
}

/// Una divergencia de ángulo se detecta igual que una de `f32`.
///
/// Se comprueba por separado porque los ángulos pasan por una reinterpretación
/// `i16 → u16` antes de serializarse, y un error ahí podría colapsar valores distintos
/// al mismo texto — que es la forma en que un trace mentiría diciendo "diff cero".
#[test]
fn una_divergencia_de_angulo_se_detecta() {
    let referencia = secuencia(100);
    let mut actual = referencia.clone();
    actual[50].face_angle.y = actual[50].face_angle.y.wrapping_add(1);

    match parse(&referencia).first_divergence(&parse(&actual)) {
        Some(Divergence::Value { frame, field, .. }) => {
            assert_eq!(frame, 50);
            assert_eq!(field, "face_yaw");
        }
        other => panic!("se esperaba divergencia de ángulo, hubo {other:?}"),
    }
}

/// Dos ángulos que difieren solo en el bit de signo no deben colapsar al mismo texto.
///
/// `-0x8000` y `0x8000` son el mismo `i16`, pero `-1` y `0xFFFF` también lo son y no
/// deben confundirse con `0x0000FFFF` extendido con signo. Si la serialización usara
/// `as u32` directamente sobre el `i16`, este test fallaría.
#[test]
fn los_angulos_de_signo_opuesto_no_colapsan() {
    let base = TraceFrame::default();

    let a = TraceFrame {
        face_angle: Vec3s::new(0, -1, 0),
        ..base
    };
    let b = TraceFrame {
        face_angle: Vec3s::new(0, 1, 0),
        ..base
    };

    assert!(parse(&[a]).first_divergence(&parse(&[b])).is_some());
}
