//! Piezas sueltas de física de Mario: rebote, giro, parada y empujes del terreno.
//!
//! Reimplementación del comportamiento numérico de las funciones cortas de
//! `game/mario_step.c` que no forman parte de los pasos de tierra ni de aire. Ver ADR-002.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::step::StepState;
use rm64_math::{atan2s, coss, sins, Vec3f};

/// Media vuelta en el sistema de ángulos `s16`.
const HALF_TURN: i16 = -0x8000;

/// Cuarto de vuelta. Umbral de "el viento sopla a favor o en contra".
const QUARTER_TURN: i16 = 0x4000;

/// Velocidad angular por encima de la cual el giro empieza a frenar la caída.
const TWIRL_HEAVINESS_THRESHOLD: f32 = 1024.0;

/// Velocidad de empuje del viento cuando Mario está parado o va hacia atrás.
const WIND_BASE_PUSH: f32 = -8.0;

/// Fracción de la velocidad de Mario que el viento le resta cuando avanza.
const WIND_FORWARD_FACTOR: f32 = -0.5;

/// Fija la velocidad hacia adelante y deriva de ella las componentes horizontales.
///
/// Equivalente a `mario_set_forward_vel`. Las velocidades de deslizamiento y las componentes
/// X/Z de la velocidad **se recalculan siempre** desde el ángulo facial, no se conservan.
///
/// Por eso poner `forward_vel = 0` no solo frena: también borra cualquier deslizamiento
/// lateral que Mario llevara acumulado.
pub fn set_forward_vel(st: &mut StepState, forward_vel: f32) -> (f32, f32, f32) {
    let slide_vel_x = forward_vel * sins(st.face_yaw);
    let slide_vel_z = forward_vel * coss(st.face_yaw);

    st.vel.x = slide_vel_x;
    st.vel.z = slide_vel_z;

    (forward_vel, slide_vel_x, slide_vel_z)
}

/// Refleja el rumbo de Mario contra la pared con la que chocó.
///
/// Equivalente a `mario_bonk_reflection`. Sin la parte de sonido, que no vive en el núcleo.
///
/// # La reflexión
///
/// El nuevo rumbo es el espejo del actual respecto a la normal de la pared:
/// `nuevo = normal - (actual - normal)`. La resta intermedia se trunca a `s16` **antes** de
/// restarse, y ese truncado importa: sin él, un rumbo que dé más de media vuelta de
/// diferencia se reflejaría hacia el lado contrario.
///
/// # Los dos modos
///
/// Con `negate_speed`, Mario conserva el rumbo reflejado y **invierte** su velocidad: sale
/// rebotado hacia atrás. Sin él, se le da media vuelta al rumbo y conserva la velocidad —
/// que es lo que hace que un bonk normal lo deje mirando en dirección contraria.
///
/// Devuelve el nuevo `(yaw, forward_vel)`.
#[must_use]
pub fn bonk_reflection(
    st: &StepState,
    wall_normal: Option<Vec3f>,
    forward_vel: f32,
    negate_speed: bool,
) -> (i16, f32) {
    let mut yaw = st.face_yaw;

    if let Some(n) = wall_normal {
        let wall_angle = atan2s(n.z, n.x);
        // El truncado a `s16` de la diferencia es parte de la semántica, no una conversión
        // incidental: es lo que mantiene la reflexión del lado correcto al envolver.
        yaw = wall_angle.wrapping_sub(yaw.wrapping_sub(wall_angle));
    }

    if negate_speed {
        (yaw, -forward_vel)
    } else {
        (yaw.wrapping_add(HALF_TURN), forward_vel)
    }
}

/// Gravedad durante el giro, atenuada por la velocidad angular.
///
/// Equivalente a `apply_twirl_gravity`. Girar rápido frena la caída: por encima de 1024 de
/// velocidad angular, tanto la aceleración como la terminal se escalan por el mismo factor
/// `1024 / velocidad_angular`.
///
/// Que se escalen **ambas** por el mismo factor es lo que hace que el giro se sienta como
/// planear y no como caer despacio y luego acelerar de golpe.
#[must_use]
pub fn apply_twirl_gravity(vel_y: f32, angle_vel_y: f32) -> f32 {
    let heaviness = if angle_vel_y > TWIRL_HEAVINESS_THRESHOLD {
        TWIRL_HEAVINESS_THRESHOLD / angle_vel_y
    } else {
        1.0f32
    };

    let terminal = -75.0f32 * heaviness;
    let v = vel_y - 4.0f32 * heaviness;

    if v < terminal {
        terminal
    } else {
        v
    }
}

/// Detiene a Mario y lo pega a la altura del suelo.
///
/// Equivalente a `stop_and_set_height_to_floor`. La referencia anota que este pegado
/// incondicional de la Y es responsable de varios *downwarps* — teletransportes hacia abajo
/// cuando `floor_height` no es el suelo que uno esperaría.
///
/// Es un bug del original con consecuencia observable, así que se conserva.
pub fn stop_and_set_height_to_floor(st: &mut StepState) -> f32 {
    let (forward_vel, _, _) = set_forward_vel(st, 0.0f32);
    st.vel.y = 0.0f32;
    st.pos.y = st.floor_height;
    forward_vel
}

/// Empuje del suelo bajo Mario: arena móvil o viento horizontal.
///
/// Los dos tipos de terreno empujan igual — una velocidad en una dirección — así que se
/// modelan con un único tipo. Lo que cambia entre ellos es cómo se calcula esa velocidad.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct GroundPush {
    /// Dirección del empuje, en ángulo `s16`.
    pub angle: i16,
    /// Magnitud del empuje.
    pub speed: f32,
}

/// Aplica un empuje del terreno a la velocidad horizontal.
///
/// La componente X sale del seno y la Z del coseno, igual que en todo el resto del sistema
/// de ángulos (yaw 0 apunta a +Z, ADR-014).
pub fn apply_ground_push(st: &mut StepState, push: GroundPush) {
    st.vel.x += push.speed * sins(push.angle);
    st.vel.z += push.speed * coss(push.angle);
}

/// Empuje del viento horizontal, que depende de hacia dónde va Mario.
///
/// Equivalente a la parte de cálculo de `mario_update_windy_ground`.
///
/// # Por qué el viento no es un empuje constante
///
/// Si Mario **avanza**, el viento le resta la mitad de su propia velocidad; si está parado o
/// retrocede, le aplica un empuje fijo. Después, si sopla más o menos a favor —menos de un
/// cuarto de vuelta de diferencia— el signo se invierte, y finalmente todo se escala por el
/// coseno de la diferencia angular.
///
/// El resultado es que el viento frena mucho cuando lo embistes de frente y casi nada
/// cuando lo llevas de lado, que es lo que hace que se sienta como viento y no como una
/// cinta transportadora.
#[must_use]
pub fn windy_ground_push(
    wind_angle: i16,
    face_yaw: i16,
    forward_vel: f32,
    action_is_moving: bool,
) -> GroundPush {
    if !action_is_moving {
        return GroundPush {
            angle: wind_angle,
            speed: 0.0f32,
        };
    }

    let push_dyaw = wind_angle.wrapping_sub(face_yaw);

    let mut speed = if forward_vel > 0.0f32 {
        forward_vel * WIND_FORWARD_FACTOR
    } else {
        WIND_BASE_PUSH
    };

    // El viento sopla aproximadamente en el mismo sentido en el que mira Mario.
    if push_dyaw > -QUARTER_TURN && push_dyaw < QUARTER_TURN {
        speed *= -1.0f32;
    }

    speed *= coss(push_dyaw);

    GroundPush {
        angle: wind_angle,
        speed,
    }
}

/// Velocidad vertical adicional para los saltos.
///
/// Equivalente a `get_additive_y_vel_for_jumps`, que en la referencia **devuelve siempre
/// cero**. Se conserva como función y no se elimina porque su presencia —junto a dos
/// funciones vacías contiguas— sugiere que existió un sistema de trampolines que no llegó a
/// la versión final.
///
/// Devolver la constante desde aquí deja el punto de enganche identificado por si algún día
/// se implementa, sin fingir que hace algo.
#[must_use]
pub const fn additive_y_vel_for_jumps() -> f32 {
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estado(yaw: i16) -> StepState {
        StepState {
            face_yaw: yaw,
            ..Default::default()
        }
    }

    /// Un choque **de refilón** sí refleja: el rumbo se espeja respecto al eje de la pared.
    ///
    /// Mario mira a +X y la pared mira a +Z. El espejo lo manda a -X, que es lo que hace que
    /// roce y salga desviado hacia el otro lado.
    #[test]
    fn el_rebote_de_refilon_espeja_el_rumbo() {
        let st = estado(QUARTER_TURN); // +X
        let normal = Vec3f::new(0.0f32, 0.0f32, 1.0f32); // la pared mira a +Z

        let (yaw, _) = bonk_reflection(&st, Some(normal), 10.0f32, true);
        assert_eq!(yaw, -QUARTER_TURN, "debería salir espejado hacia -X");
    }

    /// Un choque **frontal** deja el rumbo igual, y eso es correcto.
    ///
    /// Es la parte contraintuitiva de la reflexión y la razón de que la función haga algo
    /// más que reflejar. Un rumbo exactamente antiparalelo a la normal es su propio espejo:
    /// el reflejo solo no da la vuelta a Mario.
    ///
    /// Por eso la referencia aplica **además** la inversión de velocidad o la media vuelta.
    /// Si alguien "arreglara" la reflexión para que girase en el caso frontal, el bonk
    /// acabaría dando dos vueltas y Mario saldría rebotado hacia dentro de la pared.
    #[test]
    fn el_rebote_frontal_no_gira_por_si_solo() {
        let st = estado(HALF_TURN); // Mario mira a -Z
        let normal = Vec3f::new(0.0f32, 0.0f32, 1.0f32); // la pared mira a +Z

        let (yaw, vel) = bonk_reflection(&st, Some(normal), 10.0f32, true);
        assert_eq!(yaw, HALF_TURN, "el reflejo de un rumbo frontal es él mismo");
        assert_eq!(vel, -10.0f32, "la vuelta la da la inversión de velocidad");
    }

    /// Sin pared no hay reflexión, pero sí media vuelta si no se invierte la velocidad.
    #[test]
    fn sin_pared_solo_da_media_vuelta() {
        let st = estado(0);
        let (yaw, vel) = bonk_reflection(&st, None, 10.0f32, false);
        assert_eq!(yaw, HALF_TURN);
        assert_eq!(vel, 10.0f32, "sin invertir, la velocidad se conserva");
    }

    /// Con inversión, la velocidad cambia de signo y el rumbo NO da media vuelta.
    #[test]
    fn al_invertir_la_velocidad_no_hay_media_vuelta() {
        let st = estado(0);
        let (yaw, vel) = bonk_reflection(&st, None, 10.0f32, true);
        assert_eq!(yaw, 0, "invirtiendo la velocidad el rumbo se mantiene");
        assert_eq!(vel, -10.0f32);
    }

    /// La reflexión es una involución: aplicarla dos veces contra la misma pared devuelve
    /// el rumbo original.
    #[test]
    fn reflejar_dos_veces_vuelve_al_origen() {
        let normal = Vec3f::new(1.0f32, 0.0f32, 0.0f32);
        let inicial = 0x1234;

        let (una, _) = bonk_reflection(&estado(inicial), Some(normal), 0.0f32, true);
        let (dos, _) = bonk_reflection(&estado(una), Some(normal), 0.0f32, true);

        assert_eq!(dos, inicial);
    }

    /// Girando despacio, la gravedad del giro es la normal.
    #[test]
    fn girando_despacio_la_gravedad_es_la_normal() {
        assert_eq!(apply_twirl_gravity(0.0f32, 500.0f32), -4.0f32);
        assert_eq!(apply_twirl_gravity(-74.0f32, 500.0f32), -75.0f32);
    }

    /// Girando rápido, la caída se frena: menos aceleración y terminal más baja.
    #[test]
    fn girando_rapido_la_caida_se_frena() {
        // Al doble del umbral, el factor es 0.5.
        let v = apply_twirl_gravity(0.0f32, 2048.0f32);
        assert_eq!(v, -2.0f32, "la aceleración debería ir a la mitad");

        // Y la terminal también se escala por el mismo factor.
        let terminal = apply_twirl_gravity(-1000.0f32, 2048.0f32);
        assert_eq!(terminal, -37.5f32);
    }

    /// Parar borra el deslizamiento lateral, no solo la velocidad hacia adelante.
    #[test]
    fn parar_borra_el_deslizamiento_lateral() {
        let mut st = estado(0x2000);
        st.vel = Vec3f::new(30.0f32, 5.0f32, 30.0f32);
        st.floor_height = 100.0f32;

        let fv = stop_and_set_height_to_floor(&mut st);

        assert_eq!(fv, 0.0f32);
        assert_eq!(st.vel.x, 0.0f32);
        assert_eq!(st.vel.z, 0.0f32);
        assert_eq!(st.vel.y, 0.0f32);
        assert_eq!(st.pos.y, 100.0f32, "la Y se pega al suelo");
    }

    /// Sin acción de movimiento no hay empuje de viento.
    #[test]
    fn el_viento_no_empuja_si_mario_no_se_mueve() {
        let p = windy_ground_push(0, 0, 10.0f32, false);
        assert_eq!(p.speed, 0.0f32);
    }

    /// Embistiendo el viento de frente, el empuje es máximo en contra.
    ///
    /// Mario mira a +Z y el viento sopla desde -Z (media vuelta de diferencia): el coseno
    /// vale -1 y el signo no se invierte porque la diferencia supera el cuarto de vuelta.
    #[test]
    fn de_frente_el_viento_frena() {
        let p = windy_ground_push(HALF_TURN, 0, 20.0f32, true);
        // forward_vel > 0 -> -20*0.5 = -10; fuera del cuarto de vuelta -> sin inversión;
        // por coss(media vuelta) = -1 -> +10.
        assert_eq!(p.speed, 10.0f32);
    }

    /// A favor, el signo se invierte y el viento empuja en vez de frenar.
    #[test]
    fn a_favor_el_viento_empuja() {
        let p = windy_ground_push(0, 0, 20.0f32, true);
        // -20*0.5 = -10; dentro del cuarto de vuelta -> se invierte a +10;
        // por coss(0) = 1 -> +10.
        assert_eq!(p.speed, 10.0f32);
    }

    /// Parado, el empuje parte de la constante fija y no de la velocidad.
    #[test]
    fn parado_el_viento_usa_el_empuje_fijo() {
        let p = windy_ground_push(0, 0, 0.0f32, true);
        // -8 invertido por estar a favor, por coss(0) = 1.
        assert_eq!(p.speed, 8.0f32);
    }

    /// El empuje se reparte con seno en X y coseno en Z, como todo el sistema de ángulos.
    #[test]
    fn el_empuje_se_reparte_con_seno_y_coseno() {
        let mut st = estado(0);
        apply_ground_push(
            &mut st,
            GroundPush {
                angle: 0,
                speed: 10.0f32,
            },
        );
        assert_eq!(st.vel.x, 0.0f32);
        assert_eq!(st.vel.z, 10.0f32);

        let mut st = estado(0);
        apply_ground_push(
            &mut st,
            GroundPush {
                angle: QUARTER_TURN,
                speed: 10.0f32,
            },
        );
        assert_eq!(st.vel.x, 10.0f32);
        assert_eq!(st.vel.z, 0.0f32);
    }

    /// La referencia devuelve cero siempre. Si algún día deja de hacerlo, será una
    /// divergencia deliberada y este test lo obligará a ser explícita.
    #[test]
    fn la_velocidad_adicional_de_salto_es_cero() {
        assert_eq!(additive_y_vel_for_jumps(), 0.0f32);
    }
}
