//! La cadena entera: del mundo a un píxel.
//!
//! # Por qué esto va aparte de las pruebas de cada función
//!
//! Cada pieza tiene su prueba: la matriz de cámara se ve a sí misma en el origen, la de
//! perspectiva pone los planos de recorte en −1 y +1, el viewport manda las esquinas a las
//! esquinas. **Ninguna de las tres demuestra que encajen.** Una convención de filas frente a
//! columnas, un signo de Y, o una división por W en el sitio equivocado dejan las tres pruebas
//! verdes y la imagen del revés.
//!
//! Estas pruebas usan el crate desde fuera, como lo usará el rasterizador, y comprueban lo
//! único que importa de verdad: que un punto del mundo acabe en el píxel correcto.

// Aritmética de coma flotante deliberada en todo el módulo. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

use rm64_math::screen::{DEPTH_SCALE, SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{Mat4, Vec3f, Viewport};

/// El campo de visión que usa el juego en la mayoría de los casos.
const FOV: f32 = 45.0;

const NEAR: f32 = 100.0;
const FAR: f32 = 12_800.0;

/// Monta la cadena completa y devuelve el píxel de un punto del mundo.
///
/// Devuelve `None` si el punto queda detrás de la cámara, que es donde la división por W deja
/// de tener sentido y el rasterizador tendría que recortar.
fn a_pixel(camara: &Mat4, proy: &Mat4, vp: &Viewport, mundo: Vec3f) -> Option<Vec3f> {
    // `mul` y NO `mul_affine`: la matriz de perspectiva no es afín —su última columna lleva
    // el −1 que produce la W— y el producto afín de la referencia descarta exactamente esos
    // términos. Con `mul_affine` la W sale siempre 1 y no hay perspectiva ninguna.
    let vista = camara.mul(proy);

    let x =
        mundo.x * vista.0[0][0] + mundo.y * vista.0[1][0] + mundo.z * vista.0[2][0] + vista.0[3][0];
    let y =
        mundo.x * vista.0[0][1] + mundo.y * vista.0[1][1] + mundo.z * vista.0[2][1] + vista.0[3][1];
    let z =
        mundo.x * vista.0[0][2] + mundo.y * vista.0[1][2] + mundo.z * vista.0[2][2] + vista.0[3][2];
    let w =
        mundo.x * vista.0[0][3] + mundo.y * vista.0[1][3] + mundo.z * vista.0[2][3] + vista.0[3][3];

    if w <= 0.0 {
        return None;
    }

    Some(vp.to_screen(Vec3f::new(x / w, y / w, z / w)))
}

/// Una cámara mirando al origen desde atrás, como la del juego.
fn escena() -> (Mat4, Mat4, Viewport) {
    let camara = Mat4::look_at(Vec3f::new(0.0, 0.0, 1000.0), Vec3f::ZERO, 0);
    let proy = Mat4::perspective(FOV, SCREEN_WIDTH / SCREEN_HEIGHT, NEAR, FAR, 1.0);
    (camara, proy, Viewport::PANTALLA_COMPLETA)
}

/// **Lo que está justo delante de la cámara cae en el centro de la pantalla.**
///
/// Es la prueba mínima de que la cadena está bien montada. Una convención de matrices
/// equivocada mueve el punto a cualquier sitio menos aquí.
#[test]
fn el_punto_de_mira_cae_en_el_centro() {
    let (camara, proy, vp) = escena();

    let p = a_pixel(&camara, &proy, &vp, Vec3f::ZERO).expect("está delante");

    assert!((p.x - SCREEN_WIDTH / 2.0).abs() < 0.5, "x = {}", p.x);
    assert!((p.y - SCREEN_HEIGHT / 2.0).abs() < 0.5, "y = {}", p.y);
}

/// **Lo que está arriba en el mundo sale arriba en la pantalla.**
///
/// El signo de Y cruza tres piezas —la matriz de cámara, la de perspectiva y el viewport— y
/// cualquiera de las tres puede invertirlo. Esta prueba es la que fija el resultado conjunto.
#[test]
fn lo_de_arriba_sale_arriba() {
    let (camara, proy, vp) = escena();

    let arriba = a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, 200.0, 0.0)).expect("delante");
    let abajo = a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, -200.0, 0.0)).expect("delante");

    assert!(arriba.y < SCREEN_HEIGHT / 2.0, "arriba = {}", arriba.y);
    assert!(abajo.y > SCREEN_HEIGHT / 2.0, "abajo = {}", abajo.y);
}

/// **Lo que está a la derecha en el mundo sale a la derecha.**
///
/// Con la cámara mirando hacia −Z, el eje +X del mundo queda a la derecha del observador.
#[test]
fn lo_de_la_derecha_sale_a_la_derecha() {
    let (camara, proy, vp) = escena();

    let derecha = a_pixel(&camara, &proy, &vp, Vec3f::new(200.0, 0.0, 0.0)).expect("delante");
    assert!(derecha.x > SCREEN_WIDTH / 2.0, "x = {}", derecha.x);
}

/// **Lo que está más lejos se ve más pequeño.**
///
/// Es la propiedad que define una proyección en perspectiva, y la que se pierde si alguien
/// olvida dividir por W.
#[test]
fn lo_lejano_se_ve_mas_pequeno() {
    let (camara, proy, vp) = escena();

    let cerca = a_pixel(&camara, &proy, &vp, Vec3f::new(100.0, 0.0, 500.0)).expect("delante");
    let lejos = a_pixel(&camara, &proy, &vp, Vec3f::new(100.0, 0.0, -500.0)).expect("delante");

    let d_cerca = (cerca.x - SCREEN_WIDTH / 2.0).abs();
    let d_lejos = (lejos.x - SCREEN_WIDTH / 2.0).abs();

    assert!(d_cerca > d_lejos, "cerca {d_cerca}, lejos {d_lejos}");
}

/// **Lo más lejano tiene más profundidad, y todo cae dentro del buffer.**
#[test]
fn la_profundidad_crece_con_la_distancia_y_cabe_en_el_buffer() {
    let (camara, proy, vp) = escena();

    let cerca = a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, 0.0, 500.0)).expect("delante");
    let lejos = a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, 0.0, -5000.0)).expect("delante");

    assert!(cerca.z < lejos.z, "cerca {} lejos {}", cerca.z, lejos.z);
    for p in [cerca, lejos] {
        assert!(p.z >= 0.0 && p.z <= 2.0 * DEPTH_SCALE, "z fuera: {}", p.z);
    }
}

/// **Lo que queda detrás de la cámara se detecta, no se dibuja del revés.**
///
/// Sin la comprobación de W, un punto a la espalda del jugador se proyecta como si estuviera
/// delante y espejado. Es el artefacto clásico de un rasterizador sin recorte.
#[test]
fn lo_de_detras_no_se_proyecta() {
    let (camara, proy, vp) = escena();

    // La cámara está en z = 1000 mirando al origen: esto le queda por detrás.
    assert!(a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, 0.0, 2000.0)).is_none());
}

/// **El borde del cono de visión cae en el borde de la pantalla.**
///
/// Une el campo de visión con el viewport: si la cotangente saliera de la LUT con el ángulo
/// equivocado, o si el aspecto se aplicara al eje que no toca, el borde caería en otro sitio.
#[test]
fn el_borde_del_cono_cae_en_el_borde_de_la_pantalla() {
    let (camara, proy, vp) = escena();

    // A mil unidades por delante, el borde superior está a 1000 * tan(22.5°).
    let alto = 1000.0 * 0.414_213_56;
    let p = a_pixel(&camara, &proy, &vp, Vec3f::new(0.0, alto, 0.0)).expect("delante");

    // La tolerancia es la del paso de la LUT trigonométrica: 0,4% sobre 120 píxeles.
    assert!(p.y.abs() < 0.6, "debería rozar la fila cero, y = {}", p.y);
}
