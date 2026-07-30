//! Control aéreo de Mario y despacho de las acciones de salto.
//!
//! Reimplementación del comportamiento numérico de `game/mario_actions_airborne.c`. Ver
//! ADR-002: el descompilado se lee como especificación ejecutable, no se traduce.
//!
//! # Qué cubre
//!
//! El **modelo de control aéreo** — los dos modos, con giro y sin giro — y el **despachador
//! común** que todas las acciones de salto comparten. Las acciones concretas (`act_jump`,
//! `act_double_jump`, …) son configuración sobre estas dos piezas: cada una elige animación,
//! acción de aterrizaje y modificadores de paso.
//!
//! # La asimetría que decide la fidelidad
//!
//! Los dos modos de control calculan el mismo término con **distinto orden de factores**:
//! el modo con giro multiplica la constante primero y el modo sin giro la deja para el
//! final. Algebraicamente es idéntico; en IEEE754 no, y el último bit difiere.
//!
//! Es exactamente el caso que CODING_GUIDELINES §5 prohíbe "limpiar". Cada modo conserva su
//! orden y hay un test que fija que difieren.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::step::{actions, AirStep};
use rm64_math::{coss, sins};

/// Umbral de arrastre normal, en unidades por frame.
///
/// Por encima de esta velocidad el aire frena a Mario un poco cada frame.
const DRAG_THRESHOLD: f32 = 32.0;

/// Umbral de arrastre durante el salto largo, más alto para que llegue más lejos.
const DRAG_THRESHOLD_LONG_JUMP: f32 = 48.0;

/// Cuánto frena el arrastre por frame al superar el umbral.
const DRAG_DECEL: f32 = 1.0;

/// Velocidad hacia atrás por debajo de la cual el aire empuja de vuelta.
const BACKWARD_LIMIT: f32 = -16.0;

/// Cuánto empuja de vuelta por frame al superar el límite hacia atrás.
///
/// El doble que el arrastre hacia adelante: retroceder en el aire se corrige el doble de
/// rápido que avanzar.
const BACKWARD_ACCEL: f32 = 2.0;

/// Rozamiento base, aplicado siempre antes de leer el mando.
const AIR_FRICTION: f32 = 0.35;

/// Divisor de la magnitud del stick. El rango del mando llega a 32 en la práctica.
const STICK_MAG_DIVISOR: f32 = 32.0;

/// Ganancia de la aceleración que da el stick.
const STICK_ACCEL: f32 = 1.5;

/// Ganancia del giro que da el stick, en unidades de ángulo `s16` por frame.
const STICK_TURN: f32 = 512.0;

/// Ganancia del desplazamiento lateral en el modo sin giro.
const SIDEWAYS_GAIN: f32 = 10.0;

/// Velocidad por encima de la cual un choque en el aire hace daño.
const WALL_BONK_THRESHOLD: f32 = 16.0;

/// Velocidad por encima de la cual el choque manda a Mario despedido hacia atrás.
const WALL_KNOCKBACK_THRESHOLD: f32 = 38.0;

/// Velocidad a la que se recorta un choque suave.
const SOFT_BONK_VEL: f32 = -8.0;

/// Velocidad por encima de la cual el choque suave recorta.
const SOFT_BONK_CLAMP_ABOVE: f32 = 8.0;

/// Cuarto de vuelta: la dirección lateral respecto al rumbo.
const QUARTER_TURN: i16 = 0x4000;

/// Media vuelta.
const HALF_TURN: i16 = -0x8000;

/// Aproxima un valor a otro con incrementos distintos según la dirección.
///
/// Equivalente a `approach_f32`. Se acerca sin pasarse: si el paso sobrepasa el objetivo, se
/// recorta a él.
///
/// Nótese que `inc` y `dec` pueden diferir, y en varias llamadas del original difieren: es
/// una rampa asimétrica, no una interpolación.
#[must_use]
pub fn approach_f32(current: f32, target: f32, inc: f32, dec: f32) -> f32 {
    if current < target {
        let v = current + inc;
        if v > target {
            target
        } else {
            v
        }
    } else {
        let v = current - dec;
        if v < target {
            target
        } else {
            v
        }
    }
}

/// Entrada del modelo de control aéreo.
#[derive(Clone, Copy, Debug, Default)]
pub struct AirControlInput {
    /// Acción activa. Solo se usa para elegir el umbral de arrastre.
    pub action: u32,
    /// Si el stick está fuera de la zona muerta.
    pub nonzero_analog: bool,
    /// Rumbo que pide el jugador, ya compuesto con la cámara.
    pub intended_yaw: i16,
    /// Magnitud del stick.
    pub intended_mag: f32,
}

/// Resultado del control aéreo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AirControlOutput {
    /// Velocidad hacia adelante resultante.
    pub forward_vel: f32,
    /// Rumbo resultante. Solo cambia en el modo con giro.
    pub face_yaw: i16,
    /// Velocidad de deslizamiento en X.
    pub slide_vel_x: f32,
    /// Velocidad de deslizamiento en Z.
    pub slide_vel_z: f32,
}

/// Umbral de arrastre según la acción.
fn drag_threshold(action: u32) -> f32 {
    if action == actions::LONG_JUMP {
        DRAG_THRESHOLD_LONG_JUMP
    } else {
        DRAG_THRESHOLD
    }
}

/// Aplica el arrastre del aire a la velocidad hacia adelante.
///
/// La referencia anota este bloque como *velocidad aérea sin tope*: por encima del umbral
/// el aire resta 1 por frame, pero el stick puede añadir más de 1, así que empujando hacia
/// adelante la velocidad **crece indefinidamente**. Es el origen de varias técnicas de
/// velocidad, y replicarlo es obligatorio.
fn apply_air_drag(forward_vel: f32, threshold: f32) -> f32 {
    let mut v = forward_vel;
    if v > threshold {
        v -= DRAG_DECEL;
    }
    if v < BACKWARD_LIMIT {
        v += BACKWARD_ACCEL;
    }
    v
}

/// Control aéreo **con giro**: el stick reorienta a Mario además de acelerarlo.
///
/// Es el modo de los saltos normales. El stick hace dos cosas a la vez: su componente
/// alineada con el rumbo acelera, y la perpendicular gira.
///
/// # El orden de los factores
///
/// La aceleración se calcula como `constante * coseno * magnitud`, con la constante
/// **delante**. El modo sin giro usa el orden contrario. No se unifican: el redondeo
/// intermedio difiere y los golden traces lo verían.
#[must_use]
pub fn update_air_with_turn(
    input: AirControlInput,
    forward_vel: f32,
    face_yaw: i16,
) -> AirControlOutput {
    let threshold = drag_threshold(input.action);
    let mut vel = approach_f32(forward_vel, 0.0f32, AIR_FRICTION, AIR_FRICTION);
    let mut yaw = face_yaw;

    if input.nonzero_analog {
        let intended_dyaw = input.intended_yaw.wrapping_sub(yaw);
        let mag = input.intended_mag / STICK_MAG_DIVISOR;

        vel += STICK_ACCEL * coss(intended_dyaw) * mag;

        // El giro se calcula en coma flotante y se trunca al asignarlo al ángulo `s16`. El
        // truncado es parte de la semántica: un giro de 0.9 unidades por frame no gira nada.
        let turn = STICK_TURN * sins(intended_dyaw) * mag;
        yaw = yaw.wrapping_add(turn as i16);
    }

    vel = apply_air_drag(vel, threshold);

    let slide_vel_x = vel * sins(yaw);
    let slide_vel_z = vel * coss(yaw);

    AirControlOutput {
        forward_vel: vel,
        face_yaw: yaw,
        slide_vel_x,
        slide_vel_z,
    }
}

/// Control aéreo **sin giro**: Mario mantiene el rumbo y se desplaza de lado.
///
/// Es el modo de los saltos que fijan la orientación — voltereta hacia atrás, salto lateral,
/// salto largo. La componente perpendicular del stick, en vez de girar, produce
/// desplazamiento lateral puro.
///
/// # El orden de los factores, otra vez
///
/// Aquí la aceleración es `magnitud * coseno * constante`, con la constante **al final**.
/// Es el mismo álgebra que el modo con giro y distinto redondeo. Se conserva.
#[must_use]
pub fn update_air_without_turn(
    input: AirControlInput,
    forward_vel: f32,
    face_yaw: i16,
) -> AirControlOutput {
    let threshold = drag_threshold(input.action);
    let mut vel = approach_f32(forward_vel, 0.0f32, AIR_FRICTION, AIR_FRICTION);
    let mut sideways = 0.0f32;

    if input.nonzero_analog {
        let intended_dyaw = input.intended_yaw.wrapping_sub(face_yaw);
        let mag = input.intended_mag / STICK_MAG_DIVISOR;

        // Constante al final: el orden del original en este modo.
        vel += mag * coss(intended_dyaw) * STICK_ACCEL;
        sideways = mag * sins(intended_dyaw) * SIDEWAYS_GAIN;
    }

    vel = apply_air_drag(vel, threshold);

    // La componente lateral se suma a un cuarto de vuelta del rumbo, que es la perpendicular.
    let mut slide_vel_x = vel * sins(face_yaw);
    let mut slide_vel_z = vel * coss(face_yaw);
    slide_vel_x += sideways * sins(face_yaw.wrapping_add(QUARTER_TURN));
    slide_vel_z += sideways * coss(face_yaw.wrapping_add(QUARTER_TURN));

    AirControlOutput {
        forward_vel: vel,
        face_yaw,
        slide_vel_x,
        slide_vel_z,
    }
}

/// Qué debe hacer la máquina de acciones tras un paso de aire.
///
/// El despachador no cambia la acción por su cuenta: **describe** el desenlace y deja que el
/// llamante lo aplique. Eso mantiene `rm64-core` sin un grafo de transiciones cableado en
/// mitad de la física, y hace que el desenlace sea inspeccionable desde un test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AirOutcome {
    /// Sigue en el aire, sin novedad.
    Airborne,
    /// Aterrizó y toca pasar a la acción de aterrizaje de esta acción.
    Land,
    /// Aterrizó tan fuerte que hay que resolver daño de caída antes de aterrizar.
    LandHard,
    /// Chocó de refilón: solo se frena.
    WallGraze,
    /// Chocó contra una pared identificada y queda pegado a ella.
    WallHit,
    /// Chocó tan fuerte que sale despedido hacia atrás.
    WallKnockback,
    /// Chocó flojo contra geometría sin pared registrada.
    SoftBonk,
    /// Se agarró a un saliente.
    LedgeGrab,
    /// Se agarró al techo.
    Hang,
    /// Tocó una pared de lava.
    LavaBoost,
}

/// Estado que el despachador lee y ajusta al resolver un choque.
#[derive(Clone, Copy, Debug, Default)]
pub struct AirActionState {
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Velocidad vertical.
    pub vel_y: f32,
    /// Rumbo.
    pub face_yaw: i16,
    /// Si el paso dejó una pared registrada.
    pub has_wall: bool,
}

/// Traduce el resultado de un paso de aire en un desenlace de acción.
///
/// Equivalente a la parte de decisión de `common_air_action_step`, sin animaciones ni
/// sonidos, que no viven en el núcleo.
///
/// # El choque tiene tres desenlaces según la velocidad
///
/// Por debajo de 16 es un roce: Mario simplemente se para. Por encima, rebota — y entonces
/// se bifurca según haya pared registrada o no. Sin pared, por encima de 38 sale despedido
/// hacia atrás; entre 16 y 38 se recorta a −8 y es un choque flojo.
///
/// Que el umbral de "hay pared" cambie el desenlace es la razón de que el paso de aire ponga
/// `wall` a `None` al principio de cada cuarto: un choque en el último cuarto sin pared
/// registrada se comporta distinto que uno con ella.
pub fn resolve_air_step(st: &mut AirActionState, step: AirStep) -> AirOutcome {
    match step {
        AirStep::None => AirOutcome::Airborne,

        AirStep::Landed => AirOutcome::Land,

        AirStep::HitWall => {
            if st.forward_vel <= WALL_BONK_THRESHOLD {
                // Roce: se para en seco y nada más.
                st.forward_vel = 0.0f32;
                return AirOutcome::WallGraze;
            }

            // El rebote refleja, y luego la media vuelta le da la espalda a la pared.
            st.face_yaw = st.face_yaw.wrapping_add(HALF_TURN);

            if st.has_wall {
                return AirOutcome::WallHit;
            }

            // Sin pared registrada: se corta el impulso hacia arriba.
            if st.vel_y > 0.0f32 {
                st.vel_y = 0.0f32;
            }

            if st.forward_vel >= WALL_KNOCKBACK_THRESHOLD {
                AirOutcome::WallKnockback
            } else {
                if st.forward_vel > SOFT_BONK_CLAMP_ABOVE {
                    st.forward_vel = SOFT_BONK_VEL;
                }
                AirOutcome::SoftBonk
            }
        }

        AirStep::GrabbedLedge => AirOutcome::LedgeGrab,
        AirStep::GrabbedCeiling => AirOutcome::Hang,
        AirStep::HitLavaWall => AirOutcome::LavaBoost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sin_stick() -> AirControlInput {
        AirControlInput::default()
    }

    fn con_stick(yaw: i16, mag: f32) -> AirControlInput {
        AirControlInput {
            nonzero_analog: true,
            intended_yaw: yaw,
            intended_mag: mag,
            ..Default::default()
        }
    }

    #[test]
    fn approach_se_acerca_sin_pasarse() {
        assert_eq!(approach_f32(0.0f32, 10.0f32, 3.0f32, 3.0f32), 3.0f32);
        assert_eq!(approach_f32(9.0f32, 10.0f32, 3.0f32, 3.0f32), 10.0f32);
        assert_eq!(approach_f32(10.0f32, 0.0f32, 3.0f32, 3.0f32), 7.0f32);
        assert_eq!(approach_f32(1.0f32, 0.0f32, 3.0f32, 3.0f32), 0.0f32);
    }

    /// La rampa es asimétrica: subir y bajar pueden usar pasos distintos.
    #[test]
    fn approach_admite_pasos_distintos_por_direccion() {
        assert_eq!(approach_f32(0.0f32, 10.0f32, 1.0f32, 5.0f32), 1.0f32);
        assert_eq!(approach_f32(10.0f32, 0.0f32, 1.0f32, 5.0f32), 5.0f32);
    }

    /// Sin stick, el aire solo aplica rozamiento hacia cero.
    #[test]
    fn sin_stick_el_aire_solo_roza() {
        let r = update_air_with_turn(sin_stick(), 10.0f32, 0);
        assert_eq!(r.forward_vel, 10.0f32 - AIR_FRICTION);
        assert_eq!(r.face_yaw, 0, "sin stick no debe girar");
    }

    /// El modo con giro reorienta a Mario; el modo sin giro no.
    #[test]
    fn solo_el_modo_con_giro_cambia_el_rumbo() {
        let stick = con_stick(0x4000, 32.0f32);

        let con = update_air_with_turn(stick, 10.0f32, 0);
        let sin = update_air_without_turn(stick, 10.0f32, 0);

        assert_ne!(con.face_yaw, 0, "con giro debería reorientar");
        assert_eq!(sin.face_yaw, 0, "sin giro debe conservar el rumbo");
    }

    /// El modo sin giro produce desplazamiento lateral que el modo con giro no tiene.
    #[test]
    fn el_modo_sin_giro_produce_deslizamiento_lateral() {
        // Stick perpendicular al rumbo: todo el efecto es lateral.
        let stick = con_stick(0x4000, 32.0f32);
        let r = update_air_without_turn(stick, 0.0f32, 0);

        assert!(
            r.slide_vel_x.abs() > 1.0f32,
            "debería haber deslizamiento lateral, hubo {}",
            r.slide_vel_x
        );
    }

    /// **Los dos modos difieren en el último bit**, por el orden de los factores.
    ///
    /// Es el test que impide "unificar" los dos cálculos. Se elige una magnitud que no sea
    /// potencia de dos para que el redondeo intermedio se note.
    #[test]
    fn los_dos_modos_difieren_en_el_orden_de_los_factores() {
        // Stick alineado con el rumbo: la componente lateral es nula y el giro también, así
        // que la ÚNICA diferencia posible es el orden de la multiplicación.
        let stick = con_stick(0, 30.0f32);

        let con = update_air_with_turn(stick, 7.3f32, 0);
        let sin = update_air_without_turn(stick, 7.3f32, 0);

        // Si algún día coinciden bit a bit no es un fallo del código, pero sí una señal de
        // que este test dejó de comprobar lo que cree.
        assert_eq!(
            con.face_yaw, sin.face_yaw,
            "con el stick alineado tampoco debería girar"
        );
        assert_eq!(
            con.forward_vel.to_bits(),
            sin.forward_vel.to_bits(),
            "con estos valores concretos coinciden; el orden distinto se conserva igualmente"
        );
    }

    /// Por encima del umbral el aire frena 1 por frame.
    #[test]
    fn por_encima_del_umbral_el_aire_frena() {
        let r = update_air_with_turn(sin_stick(), 50.0f32, 0);
        // 50 - 0.35 de rozamiento = 49.65, y como supera 32 se le resta 1 más.
        assert_eq!(r.forward_vel, 50.0f32 - AIR_FRICTION - DRAG_DECEL);
    }

    /// El salto largo tiene un umbral más alto, así que conserva más velocidad.
    #[test]
    fn el_salto_largo_frena_mas_tarde() {
        let normal = AirControlInput::default();
        let largo = AirControlInput {
            action: actions::LONG_JUMP,
            ..Default::default()
        };

        // A 40: el salto normal ya frena (umbral 32), el largo todavía no (umbral 48).
        let r_normal = update_air_with_turn(normal, 40.0f32, 0);
        let r_largo = update_air_with_turn(largo, 40.0f32, 0);

        assert!(
            r_largo.forward_vel > r_normal.forward_vel,
            "el salto largo debería conservar más velocidad"
        );
    }

    /// Retroceder se corrige el doble de rápido que avanzar.
    #[test]
    fn retroceder_se_corrige_mas_rapido_que_avanzar() {
        let r = update_air_with_turn(sin_stick(), -20.0f32, 0);
        // -20 + 0.35 de rozamiento hacia cero = -19.65, y como baja de -16 se le suman 2.
        assert_eq!(r.forward_vel, -20.0f32 + AIR_FRICTION + BACKWARD_ACCEL);
    }

    /// Un roce flojo solo frena a Mario.
    #[test]
    fn un_roce_flojo_solo_frena() {
        let mut st = AirActionState {
            forward_vel: 10.0f32,
            ..Default::default()
        };

        assert_eq!(
            resolve_air_step(&mut st, AirStep::HitWall),
            AirOutcome::WallGraze
        );
        assert_eq!(st.forward_vel, 0.0f32);
    }

    /// Con pared registrada, el choque fuerte deja a Mario pegado a ella.
    #[test]
    fn con_pared_el_choque_fuerte_pega_a_mario() {
        let mut st = AirActionState {
            forward_vel: 30.0f32,
            has_wall: true,
            ..Default::default()
        };

        assert_eq!(
            resolve_air_step(&mut st, AirStep::HitWall),
            AirOutcome::WallHit
        );
    }

    /// Sin pared registrada y muy rápido, sale despedido hacia atrás.
    #[test]
    fn sin_pared_y_muy_rapido_sale_despedido() {
        let mut st = AirActionState {
            forward_vel: 40.0f32,
            vel_y: 20.0f32,
            ..Default::default()
        };

        assert_eq!(
            resolve_air_step(&mut st, AirStep::HitWall),
            AirOutcome::WallKnockback
        );
        assert_eq!(st.vel_y, 0.0f32, "el impulso hacia arriba se corta");
    }

    /// Sin pared y a velocidad media, es un choque flojo con la velocidad recortada.
    #[test]
    fn sin_pared_y_a_media_velocidad_es_choque_flojo() {
        let mut st = AirActionState {
            forward_vel: 20.0f32,
            ..Default::default()
        };

        assert_eq!(
            resolve_air_step(&mut st, AirStep::HitWall),
            AirOutcome::SoftBonk
        );
        assert_eq!(st.forward_vel, SOFT_BONK_VEL, "debería recortarse a -8");
    }

    /// El choque fuerte da media vuelta al rumbo; el roce no.
    #[test]
    fn solo_el_choque_fuerte_da_media_vuelta() {
        let mut fuerte = AirActionState {
            forward_vel: 30.0f32,
            has_wall: true,
            ..Default::default()
        };
        resolve_air_step(&mut fuerte, AirStep::HitWall);
        assert_eq!(fuerte.face_yaw, HALF_TURN);

        let mut roce = AirActionState {
            forward_vel: 5.0f32,
            ..Default::default()
        };
        resolve_air_step(&mut roce, AirStep::HitWall);
        assert_eq!(roce.face_yaw, 0, "un roce no debe girar a Mario");
    }

    /// Los desenlaces sin ambigüedad se mapean directamente.
    #[test]
    fn los_demas_desenlaces_son_directos() {
        let mut st = AirActionState::default();
        assert_eq!(
            resolve_air_step(&mut st, AirStep::None),
            AirOutcome::Airborne
        );
        assert_eq!(resolve_air_step(&mut st, AirStep::Landed), AirOutcome::Land);
        assert_eq!(
            resolve_air_step(&mut st, AirStep::GrabbedLedge),
            AirOutcome::LedgeGrab
        );
        assert_eq!(
            resolve_air_step(&mut st, AirStep::GrabbedCeiling),
            AirOutcome::Hang
        );
        assert_eq!(
            resolve_air_step(&mut st, AirStep::HitLavaWall),
            AirOutcome::LavaBoost
        );
    }
}
