//! Deslizamientos por el suelo.
//!
//! Reimplementación del comportamiento de la parte de deslizamiento de
//! `game/mario_actions_moving.c`. Va en su propio módulo porque el modelo es distinto del de
//! caminar: aquí no hay velocidad hacia adelante que se integre, hay un **vector de
//! deslizamiento** que la pendiente empuja y el rozamiento encoge.
//!
//! # Cuatro rarezas del original que se conservan
//!
//! La referencia anota tres de ellas y la cuarta se deduce del código. Ninguna se corrige:
//!
//! 1. **El caso `-0x4000` no se trata.** Mario puede deslizarse cuesta abajo mirando
//!    perpendicular a la pendiente, y quedarse así.
//! 2. **La velocidad se recorta un frame tarde**, que es de donde sale el *butt slide HSG*.
//! 3. **La rotación del vector es asimétrica**: usa la X ya actualizada contra la Z vieja.
//! 4. **El *10k glitch***: el freno del stick se atenúa, y **más cuanto más lento va Mario**.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::moving::{floor_is_slope, FloorClass, FloorInfo, MoveState};
use rm64_math::{atan2s, coss, sins};

/// Identificadores de las acciones de deslizamiento, verificados contra `include/sm64.h`.
pub mod ids {
    /// Parada tras deslizarse sentado. `include/sm64.h:210`.
    pub const BUTT_SLIDE_STOP: u32 = 0x0C00_023E;
    /// Deslizarse sentado por el aire. `include/sm64.h:268`.
    pub const BUTT_SLIDE_AIR: u32 = 0x0300_088E;
    /// Deslizarse boca abajo. `include/sm64.h:228`.
    pub const STOMACH_SLIDE: u32 = 0x008C_0453;
    /// Parada tras deslizarse boca abajo. `include/sm64.h:412`.
    pub const STOMACH_SLIDE_STOP: u32 = 0x0000_0386;
    /// Deslizarse tras una zambullida. `include/sm64.h:231`.
    pub const DIVE_SLIDE: u32 = 0x0088_0456;
    /// Patada deslizante, fase aérea. `include/sm64.h:284`.
    pub const SLIDE_KICK: u32 = 0x0180_08AA;
    /// Patada deslizante, fase de suelo. `include/sm64.h:234`.
    pub const SLIDE_KICK_SLIDE: u32 = 0x0080_045A;
    /// Parada tras patada deslizante. `include/sm64.h:193`.
    pub const SLIDE_KICK_SLIDE_STOP: u32 = 0x0800_0225;
    /// Voltereta hacia adelante. `include/sm64.h:280`.
    pub const FORWARD_ROLLOUT: u32 = 0x0100_08A6;
    /// Voltereta hacia atrás. `include/sm64.h:287`.
    pub const BACKWARD_ROLLOUT: u32 = 0x0100_08AD;
    /// Golpe contra el suelo. `include/sm64.h:241`.
    pub const GROUND_BONK: u32 = 0x0002_0466;
    /// Retroceso hacia atrás por golpe. `include/sm64.h:237`.
    pub const BACKWARD_GROUND_KB: u32 = 0x0002_0462;
}

/// Cuánto se corrige el rumbo de la cara hacia el del deslizamiento, por frame.
pub const SLIDE_TURN_RATE: i32 = 0x200;
/// Media vuelta en el sistema de ángulos s16.
const HALF_TURN: i32 = 0x8000;
/// Cuarto de vuelta.
const QUARTER_TURN: i32 = 0x4000;
/// Tope de velocidad de deslizamiento.
pub const SLIDE_SPEED_CAP: f32 = 100.0;
/// Qué fracción de la velocidad conserva un rebote contra la pared.
pub const WALL_SLIDE_LOSS: f32 = 0.9;
/// Velocidad mínima tras rebotar en una pared.
pub const WALL_SLIDE_MIN_SPEED: f32 = 4.0;
/// Factor con el que el stick rota el vector de deslizamiento.
pub const SLIDE_ROTATION: f32 = 0.05;
/// Magnitud del stick que cuenta como plena.
pub const FULL_STICK_MAG: f32 = 32.0;
/// Peso del stick en el rozamiento.
pub const LOSS_STICK_WEIGHT: f32 = 0.02;
/// Frames que hay que esperar antes de poder salir de un deslizamiento.
pub const SLIDE_EXIT_GATE: u16 = 5;
/// Velocidad por encima de la cual chocar deslizándose duele.
pub const SLIDE_BONK_SPEED: f32 = 16.0;

/// Aceleración que la pendiente aplica al deslizarse, por clase de suelo.
#[must_use]
pub fn slide_accel(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 10.0,
        FloorClass::Slippery => 8.0,
        FloorClass::Default => 7.0,
        FloorClass::NotSlippery => 5.0,
    }
}

/// Rozamiento base al deslizarse, por clase de suelo.
///
/// **Lo normal y lo nada resbaladizo comparten valor.** Se distinguen solo por la
/// aceleración, no por el rozamiento — lo que hace que un suelo áspero frene igual pero
/// empuje menos.
#[must_use]
pub fn slide_loss_base(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 0.98,
        FloorClass::Slippery => 0.96,
        FloorClass::Default | FloorClass::NotSlippery => 0.92,
    }
}

/// A qué deslizamiento lleva la acción de empezar a deslizarse.
///
/// Equivalente al caso `ACT_BEGIN_SLIDING` de `mario.c:918`.
///
/// `BEGIN_SLIDING` **no es una acción de verdad**: se resuelve en el momento de asignarla y
/// nunca llega a ejecutarse. Mirando cuesta abajo Mario se sienta; mirando a cualquier otro
/// lado cae de bruces.
#[must_use]
pub fn resolve_begin_sliding(floor_angle: i16, face_yaw: i16) -> u32 {
    if super::moving::facing_downhill(floor_angle, face_yaw) {
        super::moving::ids::BUTT_SLIDE
    } else {
        ids::STOMACH_SLIDE
    }
}

/// Acerca el desvío entre la cara y el deslizamiento a su múltiplo de media vuelta.
///
/// Es el corazón de cómo Mario se endereza mientras se desliza: si va casi de frente, la
/// cara se alinea con el movimiento; si va casi de espaldas, se alinea con el opuesto.
///
/// # La rareza que se conserva
///
/// **El valor exacto `-0x4000` no cae en ninguna rama.** Ni la de acercarse a cero ni la de
/// acercarse a media vuelta lo incluyen, así que se queda como está, frame tras frame. Es
/// lo que permite deslizarse cuesta abajo mirando perpendicular a la pendiente.
///
/// Nótese que `+0x4000` **sí** se trata: la primera rama lo incluye. La asimetría es del
/// original.
#[must_use]
pub fn approach_slide_facing(facing_dyaw: i16) -> i32 {
    let mut d = i32::from(facing_dyaw);

    if d > 0 && d <= QUARTER_TURN {
        d -= SLIDE_TURN_RATE;
        if d < 0 {
            d = 0;
        }
    } else if d > -QUARTER_TURN && d < 0 {
        d += SLIDE_TURN_RATE;
        if d > 0 {
            d = 0;
        }
    } else if d > QUARTER_TURN && d < HALF_TURN {
        d += SLIDE_TURN_RATE;
        if d > HALF_TURN {
            d = HALF_TURN;
        }
    } else if d > -HALF_TURN && d < -QUARTER_TURN {
        d -= SLIDE_TURN_RATE;
        if d < -HALF_TURN {
            d = -HALF_TURN;
        }
    }
    // Fuera de esas cuatro ramas —cero, `-0x4000` y `-0x8000`— no se toca.

    d
}

/// Empuja el vector de deslizamiento con la pendiente y reorienta a Mario.
///
/// Equivalente a `update_sliding_angle`.
///
/// # El recorte llega un frame tarde
///
/// La velocidad hacia adelante se calcula **antes** de recortar el vector, así que el valor
/// que queda este frame puede pasar de 100 aunque el vector ya se haya encogido. De ahí sale
/// el *butt slide HSG*: durante un frame Mario lleva una velocidad que el tope debería haber
/// impedido.
///
/// Invertir el orden lo arreglaría y rompería el truco, así que se deja.
pub fn update_sliding_angle(st: &mut MoveState, floor: &FloorInfo, accel: f32, loss: f32) {
    let slope_angle = floor.angle;

    st.slide_vel_x += accel * floor.steepness * sins(slope_angle);
    st.slide_vel_z += accel * floor.steepness * coss(slope_angle);

    st.slide_vel_x *= loss;
    st.slide_vel_z *= loss;

    st.slide_yaw = atan2s(st.slide_vel_z, st.slide_vel_x);

    let facing_dyaw = st.face_yaw.wrapping_sub(st.slide_yaw);
    let nuevo = approach_slide_facing(facing_dyaw);

    st.face_yaw = st.slide_yaw.wrapping_add(nuevo as i16);

    st.vel = (st.slide_vel_x, 0.0, st.slide_vel_z);

    // El recorte va después de fijar la velocidad hacia adelante: ver la nota de arriba.
    st.forward_vel = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);
    if st.forward_vel > SLIDE_SPEED_CAP {
        st.slide_vel_x = st.slide_vel_x * SLIDE_SPEED_CAP / st.forward_vel;
        st.slide_vel_z = st.slide_vel_z * SLIDE_SPEED_CAP / st.forward_vel;
    }

    // Deslizándose de espaldas, la velocidad se cuenta negativa.
    if !(-QUARTER_TURN..=QUARTER_TURN).contains(&nuevo) {
        st.forward_vel *= -1.0;
    }
}

/// Un frame de deslizamiento. Devuelve si Mario se ha parado.
///
/// Equivalente a `update_sliding`.
///
/// # Las dos rarezas de aquí
///
/// **El *10k glitch***: cuando el stick se opone al deslizamiento, su componente se escala
/// por `0.5 + 0.5·v/100`. Es decir, se queda **a la mitad con Mario parado** y llega a valer
/// entero a velocidad 100. El freno del stick es, por tanto, más flojo cuanto más lento va.
///
/// Y solo se aplica con la velocidad hacia adelante **no negativa**: deslizándose de
/// espaldas la atenuación no entra, y el stick frena a plena potencia.
///
/// **La rotación es asimétrica**: la segunda línea usa la X **ya actualizada** contra la Z
/// todavía vieja. La referencia lo anota. Escrito simétricamente el resultado cambia, así
/// que el orden de las dos asignaciones es semántica, no estilo.
pub fn update_sliding(
    st: &mut MoveState,
    floor: &FloorInfo,
    intended_yaw: i16,
    intended_mag: f32,
    stop_speed: f32,
) -> bool {
    let intended_dyaw = intended_yaw.wrapping_sub(st.slide_yaw);
    let mut forward = coss(intended_dyaw);
    let sideward = sins(intended_dyaw);

    // 10k glitch.
    if forward < 0.0 && st.forward_vel >= 0.0 {
        forward *= 0.5 + 0.5 * st.forward_vel / 100.0;
    }

    let accel = slide_accel(floor.class);
    let loss =
        intended_mag / FULL_STICK_MAG * forward * LOSS_STICK_WEIGHT + slide_loss_base(floor.class);

    let old_speed = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);

    // Rotación asimétrica: la segunda línea ya ve la X nueva.
    let k = intended_mag / FULL_STICK_MAG * sideward * SLIDE_ROTATION;
    st.slide_vel_x += st.slide_vel_z * k;
    st.slide_vel_z -= st.slide_vel_x * k;

    let new_speed = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);

    // La rotación cambia el módulo, así que se devuelve al que había.
    if old_speed > 0.0 && new_speed > 0.0 {
        st.slide_vel_x = st.slide_vel_x * old_speed / new_speed;
        st.slide_vel_z = st.slide_vel_z * old_speed / new_speed;
    }

    update_sliding_angle(st, floor, accel, loss);

    // Solo se para en llano. En pendiente sigue deslizándose por despacio que vaya.
    if !floor_is_slope(floor.class, floor.normal_y, floor.terrain_is_slide)
        && st.forward_vel * st.forward_vel < stop_speed * stop_speed
    {
        super::moving::set_forward_vel(st, 0.0);
        return true;
    }

    false
}

/// Rebota el vector de deslizamiento contra una pared.
///
/// Equivalente a la rama resbaladiza de `common_slide_action` al chocar.
///
/// Espeja el rumbo respecto a la normal de la pared y le da media vuelta, conservando el 90%
/// de la velocidad con un suelo de 4. Ese suelo importa: sin él, rozar una pared a poca
/// velocidad dejaría a Mario clavado.
pub fn slide_wall_reflect(st: &mut MoveState, wall_angle: i16) {
    let mut speed = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);

    speed *= WALL_SLIDE_LOSS;
    if speed < WALL_SLIDE_MIN_SPEED {
        speed = WALL_SLIDE_MIN_SPEED;
    }

    // Reflexión: el desvío respecto a la pared se invierte, y luego media vuelta.
    let desvio = st.slide_yaw.wrapping_sub(wall_angle);
    st.slide_yaw = wall_angle.wrapping_sub(desvio).wrapping_add(i16::MIN);

    st.slide_vel_x = speed * sins(st.slide_yaw);
    st.slide_vel_z = speed * coss(st.slide_yaw);
    st.vel = (st.slide_vel_x, st.vel.1, st.slide_vel_z);
}

/// Qué pasa al chocar deslizándose contra un suelo que no resbala.
///
/// Equivalente a `slide_bonk`. Rápido duele; lento solo para.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideBonk {
    /// Golpe: rebota y pasa a la acción de dolor.
    Hard(u32),
    /// Se para en seco y pasa a la acción de parada.
    Soft(u32),
}

/// Decide entre golpe y parada al chocar deslizándose.
#[must_use]
pub fn slide_bonk(forward_vel: f32, fast_action: u32, slow_action: u32) -> SlideBonk {
    if forward_vel > SLIDE_BONK_SPEED {
        SlideBonk::Hard(fast_action)
    } else {
        SlideBonk::Soft(slow_action)
    }
}

/// Cómo se sale de un deslizamiento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideExit {
    /// Con A, tras la espera. Da el salto configurado.
    Jump(u32),
    /// Con A o B y fuera de superficie deslizante. Da una voltereta según el sentido.
    Rollout,
    /// No se puede salir con botones.
    None,
}

/// Configuración de una acción de deslizamiento.
#[derive(Clone, Copy, Debug)]
pub struct SlideConfig {
    /// Identificador de la acción.
    pub id: u32,
    /// A dónde va al pararse o al chocar flojo.
    pub stop: u32,
    /// A dónde va si deja de haber suelo.
    pub air: u32,
    /// Velocidad por debajo de la cual se considera parado. **No es la misma para todos.**
    pub stop_speed: f32,
    /// Cómo se sale con los botones.
    pub exit: SlideExit,
    /// Si hay que esperar [`SLIDE_EXIT_GATE`] frames antes de poder salir.
    pub gated: bool,
}

/// Las acciones de deslizamiento.
///
/// Lo que de verdad las distingue es la **velocidad de parada**, y no es un detalle: la
/// patada deslizante se considera parada a 1 y la zambullida a 8, así que la zambullida
/// termina mucho antes aunque siga moviéndose ocho veces más rápido.
pub const SLIDE_ACTIONS: [SlideConfig; 4] = [
    SlideConfig {
        id: super::moving::ids::BUTT_SLIDE,
        stop: ids::BUTT_SLIDE_STOP,
        air: ids::BUTT_SLIDE_AIR,
        stop_speed: 4.0,
        exit: SlideExit::Jump(super::jumps::ids::JUMP),
        gated: true,
    },
    SlideConfig {
        id: super::moving::ids::CROUCH_SLIDE,
        stop: super::stationary::ids::CROUCHING,
        air: super::jumps::ids::FREEFALL,
        stop_speed: 4.0,
        exit: SlideExit::Jump(super::jumps::ids::JUMP),
        gated: true,
    },
    SlideConfig {
        id: ids::STOMACH_SLIDE,
        stop: ids::STOMACH_SLIDE_STOP,
        air: super::jumps::ids::FREEFALL,
        stop_speed: 4.0,
        exit: SlideExit::Rollout,
        gated: true,
    },
    SlideConfig {
        id: ids::DIVE_SLIDE,
        stop: ids::STOMACH_SLIDE_STOP,
        air: super::jumps::ids::FREEFALL,
        // La zambullida se da por parada ocho veces antes que las demás.
        stop_speed: 8.0,
        exit: SlideExit::Rollout,
        // Y es la única que deja salir en cualquier momento, sin espera.
        gated: false,
    },
];

/// Busca la configuración de un deslizamiento por su identificador.
#[must_use]
pub fn slide_config(id: u32) -> Option<&'static SlideConfig> {
    SLIDE_ACTIONS.iter().find(|s| s.id == id)
}

/// Qué voltereta sale de salir de un deslizamiento.
///
/// # La asimetría entre boca abajo y zambullida
///
/// Deslizándose boca abajo el corte es `>= 0`; tras una zambullida es `> 0`. Con velocidad
/// exactamente cero salen volteretas **opuestas**. Es un caso de un solo valor, y sigue
/// siendo alcanzable.
#[must_use]
pub fn rollout_action(forward_vel: f32, cero_cuenta_como_adelante: bool) -> u32 {
    let adelante = if cero_cuenta_como_adelante {
        forward_vel >= 0.0
    } else {
        forward_vel > 0.0
    };

    if adelante {
        ids::FORWARD_ROLLOUT
    } else {
        ids::BACKWARD_ROLLOUT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuesta(class: FloorClass, normal_y: f32, angle: i16) -> FloorInfo {
        FloorInfo {
            class,
            normal_y,
            steepness: libm::sqrtf(1.0 - normal_y * normal_y),
            angle,
            is_slow: false,
            terrain_is_slide: false,
        }
    }

    /// Los identificadores son los de la referencia.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::BUTT_SLIDE_STOP, 0x0C00_023E);
        assert_eq!(ids::STOMACH_SLIDE, 0x008C_0453);
        assert_eq!(ids::STOMACH_SLIDE_STOP, 0x0000_0386);
        assert_eq!(ids::DIVE_SLIDE, 0x0088_0456);
        assert_eq!(ids::SLIDE_KICK_SLIDE, 0x0080_045A);
        assert_eq!(ids::FORWARD_ROLLOUT, 0x0100_08A6);
        assert_eq!(ids::BACKWARD_ROLLOUT, 0x0100_08AD);
        assert_eq!(ids::GROUND_BONK, 0x0002_0466);
    }

    /// **El caso `-0x4000` no se trata, y `+0x4000` sí.**
    ///
    /// Esta asimetría es del original y es la que deja a Mario deslizándose cuesta abajo
    /// mirando perpendicular a la pendiente, sin corregirse nunca.
    ///
    /// Es exactamente el tipo de cosa que se "arregla" al reescribir sin darse cuenta.
    #[test]
    fn el_desvio_de_menos_un_cuarto_de_vuelta_no_se_corrige() {
        assert_eq!(
            approach_slide_facing(-0x4000),
            -0x4000,
            "el negativo se queda clavado"
        );
        assert_ne!(
            approach_slide_facing(0x4000),
            0x4000,
            "pero el positivo sí se corrige"
        );
    }

    /// El desvío se acerca a cero por el lado corto.
    #[test]
    fn el_desvio_pequeno_se_acerca_a_cero() {
        assert_eq!(approach_slide_facing(0x1000), 0x1000 - SLIDE_TURN_RATE);
        assert_eq!(approach_slide_facing(-0x1000), -0x1000 + SLIDE_TURN_RATE);

        // Y no se pasa de cero.
        assert_eq!(approach_slide_facing(0x0100), 0);
        assert_eq!(approach_slide_facing(-0x0100), 0);
    }

    /// El desvío grande se acerca a media vuelta, no a cero.
    ///
    /// Deslizándose de espaldas Mario no se da la vuelta: se alinea con el sentido opuesto.
    #[test]
    fn el_desvio_grande_se_acerca_a_media_vuelta() {
        let d = 0x5000;
        assert_eq!(approach_slide_facing(d), d as i32 + SLIDE_TURN_RATE);

        let d = -0x5000;
        assert_eq!(approach_slide_facing(d), d as i32 - SLIDE_TURN_RATE);
    }

    /// **El recorte de velocidad llega un frame tarde.**
    ///
    /// El vector ya está recortado pero la velocidad hacia adelante conserva el valor de
    /// antes. Ese desfase es el *butt slide HSG*, y arreglarlo rompería el truco.
    #[test]
    fn el_recorte_de_velocidad_llega_un_frame_tarde() {
        let mut st = MoveState {
            // Vector muy por encima del tope.
            slide_vel_x: 0.0,
            slide_vel_z: 300.0,
            ..MoveState::default()
        };
        // Suelo llano y sin rozamiento, para aislar el recorte.
        update_sliding_angle(&mut st, &cuesta(FloorClass::Default, 1.0, 0), 0.0, 1.0);

        assert!(
            st.forward_vel > SLIDE_SPEED_CAP,
            "la velocidad de este frame debería pasarse del tope, quedó {}",
            st.forward_vel
        );

        let modulo = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);
        assert!(
            (modulo - SLIDE_SPEED_CAP).abs() < 0.01,
            "pero el vector ya debería estar recortado, mide {modulo}"
        );
    }

    /// Deslizándose de espaldas la velocidad se cuenta negativa.
    #[test]
    fn deslizarse_de_espaldas_da_velocidad_negativa() {
        let mut st = MoveState {
            slide_vel_x: 0.0,
            slide_vel_z: 20.0,
            // Mirando al revés que el movimiento.
            face_yaw: i16::MIN,
            ..MoveState::default()
        };
        update_sliding_angle(&mut st, &cuesta(FloorClass::Default, 1.0, 0), 0.0, 1.0);

        assert!(
            st.forward_vel < 0.0,
            "de espaldas debería salir negativa, quedó {}",
            st.forward_vel
        );
    }

    /// La pendiente empuja el vector en su propio sentido.
    #[test]
    fn la_pendiente_empuja_el_vector_de_deslizamiento() {
        let mut st = MoveState::default();
        // Pendiente que baja hacia +Z.
        update_sliding_angle(&mut st, &cuesta(FloorClass::Default, 0.7, 0), 10.0, 1.0);

        assert!(
            st.slide_vel_z > 0.0,
            "debería empujar hacia +Z, quedó {}",
            st.slide_vel_z
        );
    }

    /// **Lo resbaladizo acelera más y conserva más.**
    #[test]
    fn lo_resbaladizo_acelera_mas_y_conserva_mas() {
        assert!(slide_accel(FloorClass::VerySlippery) > slide_accel(FloorClass::Default));
        assert!(slide_accel(FloorClass::Default) > slide_accel(FloorClass::NotSlippery));

        assert!(slide_loss_base(FloorClass::VerySlippery) > slide_loss_base(FloorClass::Default));
    }

    /// Lo normal y lo nada resbaladizo frenan igual, y solo difieren en el empuje.
    #[test]
    fn lo_normal_y_lo_aspero_frenan_igual() {
        assert_eq!(
            slide_loss_base(FloorClass::Default),
            slide_loss_base(FloorClass::NotSlippery)
        );
        assert_ne!(
            slide_accel(FloorClass::Default),
            slide_accel(FloorClass::NotSlippery)
        );
    }

    /// **Empezar a deslizarse no es una acción: se resuelve al asignarla.**
    #[test]
    fn empezar_a_deslizarse_se_resuelve_segun_hacia_donde_mire() {
        // Mirando cuesta abajo, se sienta.
        assert_eq!(
            resolve_begin_sliding(0, 0),
            super::super::moving::ids::BUTT_SLIDE
        );
        // Mirando cuesta arriba, cae de bruces.
        assert_eq!(resolve_begin_sliding(0, i16::MIN), ids::STOMACH_SLIDE);
    }

    /// El rebote contra la pared tiene suelo de velocidad.
    ///
    /// Sin él, rozar una pared yendo despacio dejaría a Mario clavado contra ella.
    #[test]
    fn el_rebote_contra_la_pared_tiene_suelo_de_velocidad() {
        let mut st = MoveState {
            slide_vel_x: 0.0,
            slide_vel_z: 1.0, // Muy lento.
            ..MoveState::default()
        };
        slide_wall_reflect(&mut st, 0);

        let modulo = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);
        assert!(
            (modulo - WALL_SLIDE_MIN_SPEED).abs() < 0.01,
            "debería subir al mínimo, mide {modulo}"
        );
    }

    /// Yendo rápido, el rebote conserva el 90%.
    #[test]
    fn el_rebote_rapido_conserva_nueve_decimos() {
        let mut st = MoveState {
            slide_vel_x: 0.0,
            slide_vel_z: 50.0,
            ..MoveState::default()
        };
        slide_wall_reflect(&mut st, 0);

        let modulo = libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z);
        assert!(
            (modulo - 45.0).abs() < 0.01,
            "debería quedar en 45, mide {modulo}"
        );
    }

    /// Chocar deslizándose duele solo por encima del umbral.
    #[test]
    fn chocar_deslizandose_duele_solo_rapido() {
        assert_eq!(
            slide_bonk(20.0, ids::GROUND_BONK, ids::BUTT_SLIDE_STOP),
            SlideBonk::Hard(ids::GROUND_BONK)
        );
        assert_eq!(
            slide_bonk(10.0, ids::GROUND_BONK, ids::BUTT_SLIDE_STOP),
            SlideBonk::Soft(ids::BUTT_SLIDE_STOP)
        );
        assert_eq!(
            slide_bonk(SLIDE_BONK_SPEED, ids::GROUND_BONK, ids::BUTT_SLIDE_STOP),
            SlideBonk::Soft(ids::BUTT_SLIDE_STOP),
            "el umbral es estricto"
        );
    }

    /// **La zambullida y el deslizarse boca abajo discrepan con velocidad cero.**
    ///
    /// Uno cuenta el cero como ir hacia adelante y el otro no, así que con velocidad
    /// exactamente cero salen volteretas opuestas.
    #[test]
    fn el_cero_da_volteretas_opuestas() {
        assert_eq!(rollout_action(0.0, true), ids::FORWARD_ROLLOUT);
        assert_eq!(rollout_action(0.0, false), ids::BACKWARD_ROLLOUT);

        // Fuera del cero coinciden.
        for v in [5.0_f32, -5.0] {
            assert_eq!(rollout_action(v, true), rollout_action(v, false));
        }
    }

    /// La zambullida se da por parada mucho antes que los demás deslizamientos.
    #[test]
    fn la_zambullida_se_para_antes() {
        let dive = slide_config(ids::DIVE_SLIDE).expect("está en la tabla");
        let butt = slide_config(super::super::moving::ids::BUTT_SLIDE).expect("está en la tabla");

        assert!(dive.stop_speed > butt.stop_speed);
        assert_eq!(dive.stop_speed, 8.0);
        assert_eq!(butt.stop_speed, 4.0);
    }

    /// La zambullida es la única que deja salir sin esperar.
    #[test]
    fn solo_la_zambullida_deja_salir_sin_esperar() {
        for s in SLIDE_ACTIONS {
            let esperado = s.id != ids::DIVE_SLIDE;
            assert_eq!(s.gated, esperado, "en {:#010x}", s.id);
        }
    }

    /// **En pendiente el deslizamiento no se para nunca.**
    ///
    /// La comprobación de parada solo entra en llano. En cuesta Mario sigue bajando por
    /// despacio que vaya, que es lo que hace que los toboganes no tengan puntos muertos.
    #[test]
    fn en_pendiente_no_se_para_nunca() {
        let mut en_cuesta = MoveState {
            slide_vel_x: 0.0,
            slide_vel_z: 0.1,
            ..MoveState::default()
        };
        let parado = update_sliding(
            &mut en_cuesta,
            &cuesta(FloorClass::Default, 0.5, 0),
            0,
            0.0,
            4.0,
        );
        assert!(!parado, "en pendiente no debería pararse");

        let mut en_llano = MoveState {
            slide_vel_x: 0.0,
            slide_vel_z: 0.1,
            ..MoveState::default()
        };
        let parado = update_sliding(
            &mut en_llano,
            &cuesta(FloorClass::Default, 1.0, 0),
            0,
            0.0,
            4.0,
        );
        assert!(parado, "en llano sí debería pararse");
    }

    /// **El 10k glitch: el stick frena menos cuanto más lento va Mario.**
    ///
    /// Su componente se escala por `0.5 + 0.5·v/100`, así que con Mario parado vale la
    /// mitad. Escribí este test al revés —dando por hecho que a más velocidad frenaría
    /// menos— y los números dijeron lo contrario: a 90 queda 9.01 y a 0 queda 9.1.
    #[test]
    fn el_freno_del_stick_es_mas_flojo_cuanto_mas_lento_va() {
        // Se compara el mismo montaje a dos velocidades. Menos velocidad restante significa
        // más freno aplicado.
        let velocidad_restante_a = |vel: f32| {
            let mut st = MoveState {
                slide_vel_z: 10.0,
                forward_vel: vel,
                slide_yaw: 0,
                ..MoveState::default()
            };
            // Stick en contra del deslizamiento: `forward` sale negativo.
            update_sliding(
                &mut st,
                &cuesta(FloorClass::Default, 1.0, 0),
                i16::MIN,
                32.0,
                0.0,
            );
            libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z)
        };

        assert!(
            velocidad_restante_a(90.0) < velocidad_restante_a(0.0),
            "yendo rápido debería frenar MÁS: {} vs {}",
            velocidad_restante_a(90.0),
            velocidad_restante_a(0.0)
        );

        // Y de espaldas la atenuación no entra en absoluto.
        let de_espaldas = {
            let mut st = MoveState {
                slide_vel_z: 10.0,
                forward_vel: -20.0,
                slide_yaw: 0,
                ..MoveState::default()
            };
            update_sliding(
                &mut st,
                &cuesta(FloorClass::Default, 1.0, 0),
                i16::MIN,
                32.0,
                0.0,
            );
            libm::sqrtf(st.slide_vel_x * st.slide_vel_x + st.slide_vel_z * st.slide_vel_z)
        };
        assert!(
            de_espaldas < velocidad_restante_a(90.0),
            "sin atenuación el freno es máximo: {de_espaldas}"
        );
    }
}
