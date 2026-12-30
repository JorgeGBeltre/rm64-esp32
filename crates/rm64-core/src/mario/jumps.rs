//! Las acciones de salto concretas.
//!
//! Reimplementación del comportamiento de las funciones `act_*` de salto de
//! `game/mario_actions_airborne.c`. Ver ADR-002.
//!
//! # Por qué esto es una tabla y no veinte funciones
//!
//! En la referencia cada acción de salto es la misma secuencia con distintos parámetros:
//! unas comprobaciones de botón, y una llamada al despachador común con su acción de
//! aterrizaje y sus modificadores de paso. Lo que las distingue son **datos**, no lógica.
//!
//! Escribirlas como veinte funciones casi idénticas reproduciría la forma del original sin
//! reproducir nada útil, y escondería las asimetrías que sí importan detrás del ruido. Como
//! tabla, las dos diferencias reales entre acciones saltan a la vista.
//!
//! # Las dos asimetrías
//!
//! **No todas reaccionan igual al botón B.** El salto simple y el doble comprueban la
//! velocidad: por encima de 28 hacen una zambullida, por debajo una patada. El triple salto,
//! la caída libre y el salto lateral van siempre a zambullida, sin comprobar nada.
//!
//! **No todas permiten agarrarse.** El salto simple y el doble permiten saliente y techo; la
//! caída libre y el salto lateral solo saliente; el triple salto y la voltereta hacia atrás
//! **ninguno de los dos**. Es una consecuencia jugable real: no puedes agarrarte a un borde
//! a mitad de un triple salto.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::step::air_step_flags;

/// Identificadores de acción, con sus flags en los bits altos.
///
/// Valores literales de `include/sm64.h`, **verificados uno a uno**. No se inventan: una
/// versión anterior de otro módulo fabricó ocho constantes con aspecto plausible y las ocho
/// estaban mal.
pub mod ids {
    /// Salto simple. `include/sm64.h:256`.
    pub const JUMP: u32 = 0x0300_0880;
    /// Salto doble. `include/sm64.h:257`.
    pub const DOUBLE_JUMP: u32 = 0x0300_0881;
    /// Salto triple. `include/sm64.h:258`.
    pub const TRIPLE_JUMP: u32 = 0x0100_0882;
    /// Voltereta hacia atrás. `include/sm64.h:259`.
    pub const BACKFLIP: u32 = 0x0100_0883;
    /// Salto desde pendiente empinada. `include/sm64.h:260`.
    pub const STEEP_JUMP: u32 = 0x0300_0885;
    /// Salto de pared. `include/sm64.h:261`.
    pub const WALL_KICK_AIR: u32 = 0x0300_0886;
    /// Salto lateral. `include/sm64.h:262`.
    pub const SIDE_FLIP: u32 = 0x0100_0887;
    /// Salto largo. `include/sm64.h:263`.
    pub const LONG_JUMP: u32 = 0x0300_0888;
    /// Zambullida. `include/sm64.h:265`.
    pub const DIVE: u32 = 0x0188_088A;
    /// Caída libre. `include/sm64.h:266`.
    pub const FREEFALL: u32 = 0x0100_088C;
    /// Deslizarse sentado por el aire. `include/sm64.h:268`.
    pub const BUTT_SLIDE_AIR: u32 = 0x0300_088E;
    /// Voltereta hacia adelante tras deslizamiento. `include/sm64.h:280`.
    pub const FORWARD_ROLLOUT: u32 = 0x0100_08A6;
    /// Pegado a la pared en el aire antes de patada de pared. `include/sm64.h:281`.
    pub const AIR_HIT_WALL: u32 = 0x0000_08A7;
    /// Golpe de suelo. `include/sm64.h:283`.
    pub const GROUND_POUND: u32 = 0x0080_08A9;
    /// Patada en el aire. `include/sm64.h:286`.
    pub const JUMP_KICK: u32 = 0x0180_08AC;
    /// Voltereta hacia atrás tras deslizamiento. `include/sm64.h:287`.
    pub const BACKWARD_ROLLOUT: u32 = 0x0100_08AD;

    /// Aterrizaje de salto simple. `include/sm64.h:243`.
    pub const JUMP_LAND: u32 = 0x0400_0470;
    /// Aterrizaje de caída libre. `include/sm64.h:244`.
    pub const FREEFALL_LAND: u32 = 0x0400_0471;
    /// Aterrizaje de salto doble. `include/sm64.h:245`.
    pub const DOUBLE_JUMP_LAND: u32 = 0x0400_0472;
    /// Aterrizaje de salto lateral. `include/sm64.h:246`.
    pub const SIDE_FLIP_LAND: u32 = 0x0400_0473;
    /// Aterrizaje de salto triple. `include/sm64.h:251`.
    pub const TRIPLE_JUMP_LAND: u32 = 0x0400_0478;
    /// Aterrizaje de salto largo. `include/sm64.h:252`.
    pub const LONG_JUMP_LAND: u32 = 0x0000_0479;
    /// Aterrizaje de voltereta hacia atrás. `include/sm64.h:253`.
    pub const BACKFLIP_LAND: u32 = 0x0400_047A;
}

/// Velocidad por encima de la cual el botón B hace zambullida en vez de patada.
const DIVE_SPEED_THRESHOLD: f32 = 28.0;

/// Qué hace el botón B durante una acción de salto.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BButton {
    /// Zambullida si va rápido, patada si va lento. El umbral es 28.
    KickOrDive,
    /// Siempre zambullida, sin mirar la velocidad.
    DiveOnly,
    /// El botón no hace nada en esta acción.
    Ignored,
}

/// Configuración de una acción de salto.
///
/// Es todo lo que distingue una acción de otra en la referencia.
#[derive(Clone, Copy, Debug)]
pub struct JumpAction {
    /// Identificador de la acción.
    pub id: u32,
    /// A qué acción se pasa al aterrizar.
    pub land: u32,
    /// Modificadores que se pasan al paso de aire.
    pub step_flags: u32,
    /// Comportamiento del botón B.
    pub b_button: BButton,
    /// Si el botón Z lleva al golpe de suelo.
    pub z_ground_pound: bool,

    /// Impulso vertical base al empezar el salto.
    ///
    /// **Sin esto el salto no despega**: Mario cambia de acción con velocidad vertical cero
    /// y aterriza al frame siguiente. Es lo primero que destapó el golden trace.
    pub launch_vel_y: f32,
    /// Cuánto de la velocidad horizontal se convierte en altura.
    ///
    /// Es lo que hace que correr y saltar llegue más alto que saltar parado. Solo lo tienen
    /// el salto simple y el doble; el triple y la voltereta suben lo mismo vayas como vayas.
    pub launch_speed_bonus: f32,
    /// Por cuánto se multiplica la velocidad horizontal al despegar.
    ///
    /// Menor que uno en los saltos que frenan al iniciarse.
    pub launch_forward_mul: f32,
}

/// Velocidad vertical de un salto según la horizontal que Mario llevara.
///
/// Equivalente a `set_mario_y_vel_based_on_fspeed`.
///
/// El sumando que la referencia añade aquí viene de una función que **siempre devuelve
/// cero** y que ella misma marca como resto de algo relacionado con los trampolines. No se
/// replica porque no tiene efecto observable.
#[must_use]
pub fn launch_vel_y(action: &JumpAction, forward_vel: f32) -> f32 {
    action.launch_vel_y + forward_vel * action.launch_speed_bonus
}

/// Las acciones de salto, con la configuración que las distingue.
///
/// Leídas en fila, las dos asimetrías del módulo son evidentes: la columna de botón B y la
/// de modificadores de paso.
pub const JUMP_ACTIONS: [JumpAction; 6] = [
    JumpAction {
        id: ids::JUMP,
        land: ids::JUMP_LAND,
        // Salto simple: puede agarrarse a saliente Y a techo.
        step_flags: air_step_flags::CHECK_LEDGE_GRAB | air_step_flags::CHECK_HANG,
        b_button: BButton::KickOrDive,
        z_ground_pound: true,
        launch_vel_y: 42.0,
        launch_speed_bonus: 0.25,
        launch_forward_mul: 0.8,
    },
    JumpAction {
        id: ids::DOUBLE_JUMP,
        land: ids::DOUBLE_JUMP_LAND,
        step_flags: air_step_flags::CHECK_LEDGE_GRAB | air_step_flags::CHECK_HANG,
        b_button: BButton::KickOrDive,
        z_ground_pound: true,
        launch_vel_y: 52.0,
        launch_speed_bonus: 0.25,
        launch_forward_mul: 0.8,
    },
    JumpAction {
        id: ids::TRIPLE_JUMP,
        land: ids::TRIPLE_JUMP_LAND,
        // Sin modificadores: durante un triple salto NO puedes agarrarte a nada.
        step_flags: 0,
        b_button: BButton::DiveOnly,
        z_ground_pound: true,
        launch_vel_y: 69.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 0.8,
    },
    JumpAction {
        id: ids::BACKFLIP,
        land: ids::BACKFLIP_LAND,
        // Tampoco en la voltereta hacia atrás.
        step_flags: 0,
        // La voltereta ignora B por completo.
        b_button: BButton::Ignored,
        z_ground_pound: true,
        launch_vel_y: 62.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 1.0,
    },
    JumpAction {
        id: ids::FREEFALL,
        land: ids::FREEFALL_LAND,
        // Saliente sí, techo no.
        step_flags: air_step_flags::CHECK_LEDGE_GRAB,
        b_button: BButton::DiveOnly,
        z_ground_pound: true,
        launch_vel_y: 0.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 1.0,
    },
    JumpAction {
        id: ids::SIDE_FLIP,
        land: ids::SIDE_FLIP_LAND,
        step_flags: air_step_flags::CHECK_LEDGE_GRAB,
        b_button: BButton::DiveOnly,
        z_ground_pound: true,
        launch_vel_y: 62.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 1.0,
    },
];

/// Acciones de salto adicionales que comparten el despachador común aéreo (`WALL_KICK_AIR`,
/// `LONG_JUMP` y `STEEP_JUMP`), separadas de [`JUMP_ACTIONS`] porque `WALL_KICK_AIR` y
/// `STEEP_JUMP` reutilizan `JUMP_LAND` y `LONG_JUMP`/`STEEP_JUMP` no admiten `Z -> GROUND_POUND`.
pub const EXTRA_JUMP_ACTIONS: [JumpAction; 3] = [
    JumpAction {
        id: ids::WALL_KICK_AIR,
        land: ids::JUMP_LAND,
        step_flags: air_step_flags::CHECK_LEDGE_GRAB | air_step_flags::CHECK_HANG,
        b_button: BButton::KickOrDive,
        z_ground_pound: true,
        launch_vel_y: 62.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 1.0,
    },
    JumpAction {
        id: ids::LONG_JUMP,
        land: ids::LONG_JUMP_LAND,
        step_flags: air_step_flags::CHECK_LEDGE_GRAB,
        b_button: BButton::Ignored,
        z_ground_pound: false,
        launch_vel_y: 30.0,
        launch_speed_bonus: 0.0,
        launch_forward_mul: 1.5,
    },
    JumpAction {
        id: ids::STEEP_JUMP,
        land: ids::JUMP_LAND,
        step_flags: 0,
        b_button: BButton::DiveOnly,
        z_ground_pound: false,
        launch_vel_y: 42.0,
        launch_speed_bonus: 0.25,
        launch_forward_mul: 1.0,
    },
];

/// Busca la configuración de una acción por su identificador.
#[must_use]
pub fn jump_action(id: u32) -> Option<&'static JumpAction> {
    JUMP_ACTIONS
        .iter()
        .chain(EXTRA_JUMP_ACTIONS.iter())
        .find(|a| a.id == id)
}

/// Botones relevantes para las transiciones de salto.
#[derive(Clone, Copy, Debug, Default)]
pub struct JumpInput {
    /// B se acaba de pulsar este frame.
    pub b_pressed: bool,
    /// Z se acaba de pulsar este frame.
    pub z_pressed: bool,
}

/// Resuelve las comprobaciones de botón previas al paso de aire.
///
/// Devuelve la acción a la que transicionar, o `None` si toca continuar con el paso normal.
///
/// # El orden importa
///
/// B se comprueba **antes** que Z. Pulsando los dos en el mismo frame gana la zambullida o
/// la patada, no el golpe de suelo. Invertir el orden cambiaría el resultado de una entrada
/// perfectamente alcanzable con dos dedos.
#[must_use]
pub fn check_jump_transitions(
    action: &JumpAction,
    input: JumpInput,
    forward_vel: f32,
) -> Option<u32> {
    match action.b_button {
        BButton::KickOrDive if input.b_pressed => {
            return Some(if forward_vel > DIVE_SPEED_THRESHOLD {
                ids::DIVE
            } else {
                ids::JUMP_KICK
            });
        }
        BButton::DiveOnly if input.b_pressed => return Some(ids::DIVE),
        _ => {}
    }

    if action.z_ground_pound && input.z_pressed {
        return Some(ids::GROUND_POUND);
    }

    None
}

/// Si la acción permite agarrarse a un saliente.
#[must_use]
pub fn can_grab_ledge(action: &JumpAction) -> bool {
    action.step_flags & air_step_flags::CHECK_LEDGE_GRAB != 0
}

/// Si la acción permite colgarse de un techo.
#[must_use]
pub fn can_hang(action: &JumpAction) -> bool {
    action.step_flags & air_step_flags::CHECK_HANG != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accion(id: u32) -> &'static JumpAction {
        jump_action(id).expect("la acción debe estar en la tabla")
    }

    /// Los identificadores son los de la referencia, no inventados.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::JUMP, 0x0300_0880);
        assert_eq!(ids::DOUBLE_JUMP, 0x0300_0881);
        assert_eq!(ids::TRIPLE_JUMP, 0x0100_0882);
        assert_eq!(ids::BACKFLIP, 0x0100_0883);
        assert_eq!(ids::SIDE_FLIP, 0x0100_0887);
        assert_eq!(ids::FREEFALL, 0x0100_088C);
        assert_eq!(ids::DIVE, 0x0188_088A);
        assert_eq!(ids::JUMP_KICK, 0x0180_08AC);
        assert_eq!(ids::GROUND_POUND, 0x0080_08A9);
    }

    /// El salto simple y el doble controlan la altura; el triple y la voltereta no.
    ///
    /// Se deduce de los flags que llevan los propios identificadores, y tiene consecuencia
    /// jugable: soltar A acorta un salto simple pero no un triple.
    #[test]
    fn solo_algunas_acciones_controlan_la_altura_del_salto() {
        use super::super::step::action_flags::CONTROL_JUMP_HEIGHT;

        assert_ne!(ids::JUMP & CONTROL_JUMP_HEIGHT, 0);
        assert_ne!(ids::DOUBLE_JUMP & CONTROL_JUMP_HEIGHT, 0);
        assert_eq!(ids::TRIPLE_JUMP & CONTROL_JUMP_HEIGHT, 0);
        assert_eq!(ids::BACKFLIP & CONTROL_JUMP_HEIGHT, 0);
    }

    /// Todas las acciones de salto llevan el flag de aire.
    #[test]
    fn todas_las_acciones_de_salto_son_aereas() {
        use super::super::step::action_flags::AIR;
        for a in JUMP_ACTIONS {
            assert_ne!(
                a.id & AIR,
                0,
                "la acción {:#010x} no lleva el flag de aire",
                a.id
            );
        }
    }

    /// **Primera asimetría:** el botón B no hace lo mismo en todas.
    #[test]
    fn el_boton_b_no_hace_lo_mismo_en_todas_las_acciones() {
        let input = JumpInput {
            b_pressed: true,
            ..Default::default()
        };

        // Salto simple, rápido: zambullida.
        assert_eq!(
            check_jump_transitions(accion(ids::JUMP), input, 40.0f32),
            Some(ids::DIVE)
        );
        // Salto simple, lento: patada.
        assert_eq!(
            check_jump_transitions(accion(ids::JUMP), input, 10.0f32),
            Some(ids::JUMP_KICK)
        );
        // Triple salto, lento: zambullida igualmente, sin mirar la velocidad.
        assert_eq!(
            check_jump_transitions(accion(ids::TRIPLE_JUMP), input, 10.0f32),
            Some(ids::DIVE)
        );
        // Voltereta hacia atrás: B no hace nada.
        assert_eq!(
            check_jump_transitions(accion(ids::BACKFLIP), input, 40.0f32),
            None
        );
    }

    /// El umbral de zambullida está justo en 28, y es estricto.
    #[test]
    fn el_umbral_de_zambullida_es_estricto() {
        let input = JumpInput {
            b_pressed: true,
            ..Default::default()
        };

        assert_eq!(
            check_jump_transitions(accion(ids::JUMP), input, 28.0f32),
            Some(ids::JUMP_KICK),
            "justo en 28 todavía es patada"
        );
        assert_eq!(
            check_jump_transitions(accion(ids::JUMP), input, 28.1f32),
            Some(ids::DIVE)
        );
    }

    /// **Segunda asimetría:** no todas permiten agarrarse.
    #[test]
    fn no_todas_las_acciones_permiten_agarrarse() {
        assert!(can_grab_ledge(accion(ids::JUMP)));
        assert!(can_hang(accion(ids::JUMP)));

        assert!(can_grab_ledge(accion(ids::FREEFALL)));
        assert!(
            !can_hang(accion(ids::FREEFALL)),
            "en caída libre no se cuelga del techo"
        );

        assert!(
            !can_grab_ledge(accion(ids::TRIPLE_JUMP)),
            "durante un triple salto no puedes agarrarte a un borde"
        );
        assert!(!can_hang(accion(ids::TRIPLE_JUMP)));

        assert!(!can_grab_ledge(accion(ids::BACKFLIP)));
        assert!(!can_hang(accion(ids::BACKFLIP)));
    }

    /// B gana a Z cuando se pulsan en el mismo frame.
    #[test]
    fn b_tiene_prioridad_sobre_z() {
        let input = JumpInput {
            b_pressed: true,
            z_pressed: true,
        };

        assert_eq!(
            check_jump_transitions(accion(ids::JUMP), input, 40.0f32),
            Some(ids::DIVE),
            "con ambos pulsados debe ganar B"
        );
    }

    /// Z lleva al golpe de suelo cuando B no interviene.
    #[test]
    fn z_lleva_al_golpe_de_suelo() {
        let input = JumpInput {
            z_pressed: true,
            ..Default::default()
        };

        for a in JUMP_ACTIONS {
            assert_eq!(
                check_jump_transitions(&a, input, 0.0f32),
                Some(ids::GROUND_POUND),
                "la acción {:#010x} debería permitir golpe de suelo",
                a.id
            );
        }
    }

    /// Sin botones no hay transición: sigue el paso de aire normal.
    #[test]
    fn sin_botones_no_hay_transicion() {
        for a in JUMP_ACTIONS {
            assert_eq!(
                check_jump_transitions(&a, JumpInput::default(), 40.0f32),
                None
            );
        }
    }

    /// Cada acción tiene su propia acción de aterrizaje: no se comparten.
    #[test]
    fn cada_accion_aterriza_en_la_suya() {
        let mut vistas = [0u32; JUMP_ACTIONS.len()];
        for (i, a) in JUMP_ACTIONS.iter().enumerate() {
            vistas[i] = a.land;
        }
        for i in 0..vistas.len() {
            for j in (i + 1)..vistas.len() {
                assert_ne!(
                    vistas[i], vistas[j],
                    "dos acciones comparten aterrizaje: {:#010x}",
                    vistas[i]
                );
            }
        }
    }

    /// Buscar una acción que no está en la tabla devuelve `None` en vez de entrar en pánico.
    #[test]
    fn una_accion_desconocida_no_entra_en_panico() {
        assert!(jump_action(0xDEAD_BEEF).is_none());
    }
}
