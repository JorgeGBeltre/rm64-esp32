//! El menú de guardar partida al salir de un curso con una estrella.
//!
//! Reimplementación de `handle_save_menu` (`game/mario_actions_cutscene.c`) y de los
//! enumerados de `game/area.h` e `game/ingame_menu.h`. Ver ADR-002.
//!
//! # La decisión es pura; los efectos, de quien tenga el estado
//!
//! [`resolve_save_menu`] no guarda nada ni cambia de nivel: **dice qué hay que hacer**. Es
//! deliberado — escribir en la tarjeta, parar el tiempo y fundir a negro son cosas de tres
//! capas distintas, y ninguna vive con Mario. Devolviendo un plan en vez de ejecutarlo, la
//! parte que tiene todos los detalles raros de la referencia queda comprobable de un vistazo.
//!
//! # Los dos condicionales NO son un `if`/`else`
//!
//! Parecen ramas de lo mismo y no lo son: «guardar» y «no salir» se evalúan por separado.
//! Elegir *guardar y salir* cumple el primero y no el segundo, así que **el tiempo se queda
//! parado** mientras la pantalla funde a negro. Escribirlo como `if`/`else` reanudaría el
//! juego durante el fundido.

/// Qué eligió el jugador en el menú de curso completado.
///
/// Valores de `enum MenuOption` (`game/area.h`). El cero significa «todavía nada»: es el
/// centinela que mantiene la acción esperando.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum MenuOption {
    /// Nada elegido aún.
    #[default]
    None = 0,
    /// Guardar y seguir jugando.
    SaveAndContinue = 1,
    /// Guardar y volver a la pantalla de inicio.
    SaveAndQuit = 2,
    /// Seguir sin guardar.
    ContinueDontSave = 3,
}

/// Qué menú está en pantalla. Valores de `enum MenuMode` (`game/ingame_menu.h`).
///
/// **El primero es negativo**, no cero: ninguno es `-1`. Es el detalle que impide usar un
/// `u8` y tratar el cero como «ninguno».
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(i8)]
pub enum MenuMode {
    /// Ningún menú.
    #[default]
    None = -1,
    /// Sin usar.
    Unused0 = 0,
    /// La pantalla de pausa.
    PauseScreen = 1,
    /// La pantalla de curso completado, que es la que trae este menú.
    CourseCompleteScreen = 2,
    /// Sin usar.
    Unused3 = 3,
}

/// El bit de «tiempo parado» de `gTimeStopState`.
///
/// Solo este. `enable_time_stop` y `disable_time_stop` no tocan ningún otro, a diferencia de
/// las variantes que también congelan a Mario y las puertas.
pub const TIME_STOP_ENABLED: u8 = 0x02;

/// El argumento de aviso especial que devuelve a la pantalla de inicio.
///
/// **No es un nivel.** El script raíz sale del bucle con «menor que cero» y despacha por
/// valor: `-1` son los créditos, `-2` la cabeza de Mario de la pantalla de inicio, `-3` la
/// cabeza mareada. El propio original lo comenta como «reiniciar el juego».
pub const SPECIAL_WARP_RESET: i16 = -2;

/// Qué hay que hacer tras la elección del jugador.
///
/// Los cuatro campos son independientes a propósito: hay una combinación —guardar y salir—
/// en la que se guarda pero **no** se reanuda el tiempo ni se cambia de acción.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SaveMenuOutcome {
    /// Volcar la partida a la tarjeta.
    pub save: bool,
    /// Fundir a negro y volver a la pantalla de inicio.
    pub quit: bool,
    /// Reanudar el tiempo.
    pub resume_time: bool,
    /// Dar media vuelta a Mario. Es el ángulo **de cara**, no el del modelo.
    pub flip_facing: bool,
    /// Sonar el tema de Peach antes del diálogo.
    pub peach_jingle: bool,
    /// A qué acción pasa Mario, con su argumento. `None` si se queda como está.
    pub next_action: Option<(u32, u32)>,
}

/// Lo que hay que pedirle a la capa que tiene el fichero de partida.
///
/// Va como petición y no como llamada porque Mario no tiene el fichero: es el mismo relevo
/// que usa el aviso de nivel al dispararse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaveRequest {
    /// Volcar la partida.
    pub write: bool,
    /// Y luego volver a la pantalla de inicio.
    pub quit: bool,
}

/// Si el menú puede actuar ya.
///
/// **La guarda va aparte del plan a propósito.** Consultar el diálogo por hitos adelanta una
/// marca, y en la referencia esa consulta está *dentro* del `if`: preguntarla antes de tiempo
/// se comería la carta de Peach sin mostrarla. Teniendo la guarda separada, el llamante no
/// puede equivocarse de orden.
#[must_use]
pub fn save_menu_ready(anim_past_end: bool, option: MenuOption) -> bool {
    anim_past_end && option != MenuOption::None
}

/// Qué hacer con la opción elegida.
///
/// Equivalente al cuerpo de `handle_save_menu`. Solo debe llamarse cuando
/// [`save_menu_ready`] es cierto.
///
/// `dialog` es lo que devuelva el diálogo por hitos de estrellas: cero significa que no toca
/// ninguno.
#[must_use]
pub fn resolve_save_menu(
    option: MenuOption,
    dialog: u16,
    idle_action: u32,
    dialog_action: u32,
) -> SaveMenuOutcome {
    let guardar = matches!(
        option,
        MenuOption::SaveAndContinue | MenuOption::SaveAndQuit
    );
    let salir = option == MenuOption::SaveAndQuit;

    // El segundo bloque NO es el `else` del primero: se evalúa por su cuenta, y por eso
    // guardar-y-salir deja el tiempo parado.
    if salir {
        return SaveMenuOutcome {
            save: guardar,
            quit: true,
            ..SaveMenuOutcome::default()
        };
    }

    SaveMenuOutcome {
        save: guardar,
        quit: false,
        resume_time: true,
        flip_facing: true,
        peach_jingle: dialog != 0,
        next_action: Some(if dialog != 0 {
            (dialog_action, u32::from(dialog))
        } else {
            (idle_action, 0)
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: u32 = 0x0C40_0201;
    const DIALOGO: u32 = 0x2000_1305;

    /// Los valores del menú son los de la referencia.
    #[test]
    fn los_valores_del_menu_son_los_de_la_referencia() {
        assert_eq!(MenuOption::None as u8, 0);
        assert_eq!(MenuOption::SaveAndContinue as u8, 1);
        assert_eq!(MenuOption::SaveAndQuit as u8, 2);
        assert_eq!(MenuOption::ContinueDontSave as u8, 3);

        // **El primer modo es negativo**, que es lo que impide tratar el cero como «ninguno».
        assert_eq!(MenuMode::None as i8, -1);
        assert_eq!(MenuMode::CourseCompleteScreen as i8, 2);
    }

    /// **Hacen falta las dos cosas: animación acabada y opción elegida.**
    #[test]
    fn hace_falta_animacion_acabada_y_opcion_elegida() {
        // Sin elegir, aunque la animación haya acabado.
        assert!(!save_menu_ready(true, MenuOption::None));

        // Elegido pero la animación sigue.
        assert!(!save_menu_ready(false, MenuOption::SaveAndContinue));

        // Las dos.
        assert!(save_menu_ready(true, MenuOption::SaveAndContinue));
    }

    /// **Guardar y salir guarda pero NO reanuda el tiempo.**
    ///
    /// Es la consecuencia de que los dos condicionales de la referencia sean independientes.
    /// Escritos como `if`/`else`, el juego se reanudaría durante el fundido a negro.
    #[test]
    fn guardar_y_salir_deja_el_tiempo_parado() {
        let r = resolve_save_menu(MenuOption::SaveAndQuit, 0, IDLE, DIALOGO);

        assert!(r.save, "guarda");
        assert!(r.quit, "y sale");
        assert!(!r.resume_time, "pero el tiempo sigue parado");
        assert!(!r.flip_facing, "y Mario no se gira");
        assert_eq!(r.next_action, None, "ni cambia de acción");
    }

    /// Seguir sin guardar no guarda, pero hace todo lo demás.
    #[test]
    fn seguir_sin_guardar_no_guarda() {
        let r = resolve_save_menu(MenuOption::ContinueDontSave, 0, IDLE, DIALOGO);

        assert!(!r.save);
        assert!(!r.quit);
        assert!(r.resume_time);
        assert!(r.flip_facing);
        assert_eq!(r.next_action, Some((IDLE, 0)));
    }

    /// **Con diálogo pendiente, Mario lo lee y suena el tema de Peach.**
    #[test]
    fn con_dialogo_pendiente_suena_peach() {
        let r = resolve_save_menu(MenuOption::SaveAndContinue, 143, IDLE, DIALOGO);

        assert!(r.peach_jingle);
        assert_eq!(
            r.next_action,
            Some((DIALOGO, 143)),
            "el identificador viaja como argumento"
        );
    }

    /// Sin diálogo, ni jingle ni lectura: Mario se queda de pie.
    #[test]
    fn sin_dialogo_mario_se_queda_de_pie() {
        let r = resolve_save_menu(MenuOption::SaveAndContinue, 0, IDLE, DIALOGO);

        assert!(!r.peach_jingle);
        assert_eq!(r.next_action, Some((IDLE, 0)));
    }

    /// Solo las dos opciones de guardar escriben.
    #[test]
    fn solo_las_opciones_de_guardar_escriben() {
        for (op, guarda) in [
            (MenuOption::SaveAndContinue, true),
            (MenuOption::SaveAndQuit, true),
            (MenuOption::ContinueDontSave, false),
        ] {
            let r = resolve_save_menu(op, 0, IDLE, DIALOGO);
            assert_eq!(r.save, guarda, "{op:?}");
        }
    }
}
