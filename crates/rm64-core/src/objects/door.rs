//! El objeto puerta.
//!
//! Reimplementación de `bhv_door_loop` y `bhv_star_door_loop`
//! (`game/behaviors/door.inc.c`, `star_door.inc.c`). Ver ADR-002.
//!
//! # Tres comportamientos que son casi el mismo
//!
//! La puerta de aviso son **tres comandos**: abre lista, fija su tipo de interacción y salta
//! al tercer comando de la puerta normal. Hereda todo lo demás. Lo único que cambia es a qué
//! reacciona.
//!
//! La de estrella sí es distinta: **no tiene animación**. Se desliza de lado a mano.
//!
//! # La puerta es lo que desbloquea la aparición por puerta
//!
//! Cruzando una puerta, Mario queda esperando a que la puerta vuelva a su acción cero. Sin
//! objeto puerta esa espera no termina nunca. Con él dura **cuarenta frames exactos**, que es
//! lo que tarda la animación de media apertura en llegar a su marca de reinicio.

/// Las banderas con las que Mario le pide a una puerta que se abra.
///
/// Se escriben en el estado de interacción del objeto y la puerta las **consume**: al leerlas
/// las borra, en el mismo frame.
pub mod flags {
    /// Abrir del todo, tirando.
    pub const OPEN_PULL: u32 = 0x0001_0000;
    /// Abrir del todo, empujando.
    pub const OPEN_PUSH: u32 = 0x0002_0000;
    /// Abrir a medias para un aviso, tirando.
    pub const WARP_PULL: u32 = 0x0004_0000;
    /// Abrir a medias para un aviso, empujando.
    pub const WARP_PUSH: u32 = 0x0008_0000;
}

/// Qué clase de puerta es.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DoorKind {
    /// La normal: se abre entera y bloquea el paso mientras lo hace.
    #[default]
    Normal,
    /// La de aviso: se abre a medias y lleva a otro sitio.
    Warp,
    /// La de estrella: se desliza de lado en vez de girar.
    Star,
}

/// La tabla que traduce banderas a acciones.
///
/// # El orden es la semántica, y no corta
///
/// La referencia recorre la tabla **entera**, sin parar en la primera coincidencia. Con dos
/// banderas puestas a la vez gana **la última** que coincida en este orden — que no es el
/// orden numérico de las banderas ni el de las acciones. Ordenarla «bien» cambiaría cuál gana.
pub static DOOR_ACTIONS: [(u32, u8); 4] = [
    (flags::WARP_PULL, 3),
    (flags::WARP_PUSH, 4),
    (flags::OPEN_PULL, 1),
    (flags::OPEN_PUSH, 2),
];

/// Radio de la caja de contacto de una puerta.
///
/// Ochenta de radio y cien de alto, iguales en las tres clases de puerta. Es una caja pequeña:
/// hay que estar prácticamente encima para que se abra.
pub const HITBOX_RADIUS: f32 = 80.0;

/// Altura de la caja de contacto de una puerta.
pub const HITBOX_HEIGHT: f32 = 100.0;

/// La acción de reposo: cerrada.
///
/// **Es la única con colisión cargada.** Una puerta abriéndose no tiene colisión, y por eso se
/// puede atravesar a mitad de animación.
pub const ACTION_CLOSED: u8 = 0;

/// Frame de la animación en el que la puerta vuelve a cerrarse.
///
/// `loopEnd - 2`, con `loopEnd` ochenta en las cinco animaciones. La comprobación de la
/// referencia tiene dos ramas —una para las animaciones sin bucle, en el setenta y nueve— pero
/// **la de aquí llega antes**, así que manda el setenta y ocho.
pub const RESET_ANIM_FRAME: i16 = 78;

/// Dónde arranca la animación de cada acción.
///
/// Las de aviso empiezan **a mitad**: son las mismas animaciones que las normales pero
/// entrando por el frame cuarenta. Por eso una puerta de aviso «ya está medio abierta» y tarda
/// la mitad.
#[must_use]
pub const fn anim_start(action: u8) -> i16 {
    match action {
        3 | 4 => 40,
        _ => 0,
    }
}

/// En qué valor del temporizador se cierra una acción.
///
/// El frame de animación va `inicio - 1 + temporizador`, así que la marca cae en
/// `78 - inicio + 1`. **No es lo mismo que cuántos frames dura**: el temporizador empieza en
/// cero, así que la cuenta es uno más. Confundirlos cierra la puerta un frame antes.
#[must_use]
pub const fn reset_timer(action: u8) -> u16 {
    (RESET_ANIM_FRAME - anim_start(action) + 1) as u16
}

/// Cuántos frames dura una acción de puerta, contando el del cambio.
///
/// Ochenta abriéndose del todo, **cuarenta** abriéndose para un aviso.
#[must_use]
pub const fn action_frames(action: u8) -> u16 {
    reset_timer(action) + 1
}

/// Estado de una puerta normal o de aviso.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DoorState {
    /// Qué está haciendo. Cero es cerrada.
    pub action: u8,
    /// Frames que lleva en esa acción.
    pub timer: u16,
    /// Banderas que Mario le ha pedido y todavía no ha consumido.
    pub interact_status: u32,
}

impl DoorState {
    /// Si tiene colisión ahora mismo.
    ///
    /// Solo cerrada. Abriéndose se atraviesa.
    #[must_use]
    pub const fn has_collision(&self) -> bool {
        self.action == ACTION_CLOSED
    }
}

/// Un frame de una puerta normal o de aviso.
///
/// Equivalente a `bhv_door_loop`.
///
/// # Consumir y cambiar en el mismo frame
///
/// La bandera se borra al leerla, y el cambio de acción pone el temporizador a cero **en el
/// acto**: el frame del cambio ya corre con el temporizador a cero y termina con uno.
pub fn door_step(state: &mut DoorState) {
    let mut cambio = false;

    // Recorrido completo, sin cortar. Ver [`DOOR_ACTIONS`].
    for (bandera, accion) in DOOR_ACTIONS {
        if state.interact_status & bandera != 0 {
            state.interact_status &= !bandera;
            state.action = accion;
            state.timer = 0;
            cambio = true;
        }
    }

    if state.action == ACTION_CLOSED {
        return;
    }

    if !cambio {
        state.timer += 1;
    }

    // La animación llega a su marca y la puerta se cierra.
    if state.timer >= reset_timer(state.action) {
        state.action = ACTION_CLOSED;
        state.timer = 0;
    }
}

/// Las fases de una puerta de estrella, con su duración.
///
/// # Diecisiete, no dieciséis
///
/// La comparación es «mayor que quince», así que **el frame que la cumple también se ejecuta
/// dentro de la fase**: la fase entera son diecisiete frames, no dieciséis. El ciclo completo
/// son **sesenta y siete**, y el desplazamiento lateral **ciento treinta y seis** unidades,
/// no ciento veintiocho.
pub static STAR_DOOR_PHASES: [u16; 4] = [17, 32, 17, 1];

/// Cuánto se desplaza de lado una puerta de estrella por frame.
///
/// Perpendicular a su rumbo, y negativo al abrir. Las dos hojas de una pareja se separan
/// porque miran en sentidos opuestos.
pub const STAR_DOOR_SIDE_VEL: f32 = 8.0;

/// Estado de una puerta de estrella.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct StarDoorState {
    /// En qué fase está: cerrada, abriendo, esperando, cerrando, reponiendo.
    pub action: u8,
    /// Frames en esa fase.
    pub timer: u16,
    /// Banderas pendientes.
    pub interact_status: u32,
}

/// Un frame de una puerta de estrella.
///
/// Equivalente a `bhv_star_door_loop`. Devuelve cuánto se desplaza de lado este frame.
///
/// # Ignora las banderas de aviso
///
/// Solo reacciona a las de abrir del todo. Una puerta de estrella nunca lleva a otro sitio.
///
/// `neighbour_open` es si la otra hoja de la pareja ya se está abriendo: es lo que hace que
/// las dos se separen a la vez aunque Mario solo toque una.
pub fn star_door_step(state: &mut StarDoorState, neighbour_open: bool) -> f32 {
    match state.action {
        0 => {
            let pedida = state.interact_status & (flags::OPEN_PULL | flags::OPEN_PUSH) != 0;
            if pedida || neighbour_open {
                state.action = 1;
                state.timer = 0;
            }
            0.0
        }
        1 => {
            let fin = avanzar(state, STAR_DOOR_PHASES[0]);
            if fin {
                state.action = 2;
            }
            -STAR_DOOR_SIDE_VEL
        }
        2 => {
            if avanzar(state, STAR_DOOR_PHASES[1]) {
                state.action = 3;
            }
            0.0
        }
        3 => {
            let fin = avanzar(state, STAR_DOOR_PHASES[2]);
            if fin {
                state.action = 4;
            }
            STAR_DOOR_SIDE_VEL
        }
        _ => {
            state.interact_status = 0;
            state.action = 0;
            state.timer = 0;
            0.0
        }
    }
}

/// Avanza el temporizador de una fase. Devuelve si esta es la última.
fn avanzar(state: &mut StarDoorState, duracion: u16) -> bool {
    let ultima = state.timer + 1 >= duracion;
    if ultima {
        state.timer = 0;
    } else {
        state.timer += 1;
    }
    ultima
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Las banderas son las de la referencia.
    #[test]
    fn las_banderas_son_las_de_la_referencia() {
        assert_eq!(flags::OPEN_PULL, 0x0001_0000);
        assert_eq!(flags::OPEN_PUSH, 0x0002_0000);
        assert_eq!(flags::WARP_PULL, 0x0004_0000);
        assert_eq!(flags::WARP_PUSH, 0x0008_0000);
    }

    /// **La tabla va en el orden de la referencia, que no es el numérico.**
    #[test]
    fn la_tabla_va_en_el_orden_de_la_referencia() {
        assert_eq!(
            DOOR_ACTIONS,
            [
                (flags::WARP_PULL, 3),
                (flags::WARP_PUSH, 4),
                (flags::OPEN_PULL, 1),
                (flags::OPEN_PUSH, 2),
            ]
        );
    }

    /// **Con dos banderas a la vez gana la última de la tabla.**
    ///
    /// El recorrido no corta en la primera coincidencia. Cortarlo daría la contraria.
    #[test]
    fn con_dos_banderas_gana_la_ultima() {
        let mut p = DoorState {
            interact_status: flags::WARP_PULL | flags::OPEN_PUSH,
            ..DoorState::default()
        };
        door_step(&mut p);

        assert_eq!(p.action, 2, "gana la de empujar, que va la última");
        assert_eq!(p.interact_status, 0, "y las dos se consumen");
    }

    /// **La puerta de aviso tarda cuarenta frames; la normal, ochenta.**
    ///
    /// Es el número que decide cuánto espera Mario tras cruzar. Las animaciones de aviso son
    /// las mismas pero entrando por el frame cuarenta.
    #[test]
    fn la_puerta_de_aviso_tarda_la_mitad() {
        assert_eq!(action_frames(1), 80);
        assert_eq!(action_frames(2), 80);
        assert_eq!(action_frames(3), 40);
        assert_eq!(action_frames(4), 40);

        assert_eq!(anim_start(1), 0);
        assert_eq!(anim_start(3), 40, "la de aviso empieza a mitad");

        // Y el valor del temporizador no es el número de frames: hay uno de diferencia,
        // porque el temporizador empieza en cero.
        assert_eq!(reset_timer(3), 39);
        assert_eq!(reset_timer(1), 79);
    }

    /// **Una puerta de aviso vuelve a cerrarse en el frame cuarenta.**
    #[test]
    fn una_puerta_de_aviso_se_cierra_en_el_cuarenta() {
        let mut p = DoorState {
            interact_status: flags::WARP_PULL,
            ..DoorState::default()
        };

        // El frame del cambio ya corre con el temporizador a cero.
        door_step(&mut p);
        assert_eq!(p.action, 3);
        assert_eq!(p.timer, 0);

        let mut frames = 1;
        while p.action != ACTION_CLOSED {
            door_step(&mut p);
            frames += 1;
            assert!(frames <= 100, "debería cerrarse");
        }

        assert_eq!(frames, 40, "cuarenta frames desde que se le pide");
    }

    /// La normal tarda el doble.
    #[test]
    fn una_puerta_normal_tarda_ochenta() {
        let mut p = DoorState {
            interact_status: flags::OPEN_PULL,
            ..DoorState::default()
        };

        let mut frames = 0;
        loop {
            door_step(&mut p);
            frames += 1;
            if p.action == ACTION_CLOSED {
                break;
            }
            assert!(frames <= 200, "debería cerrarse");
        }

        assert_eq!(frames, 80);
    }

    /// **Solo cerrada tiene colisión.**
    ///
    /// Por eso una puerta a mitad de abrirse se puede atravesar.
    #[test]
    fn solo_cerrada_tiene_colision() {
        let mut p = DoorState::default();
        assert!(p.has_collision());

        p.interact_status = flags::OPEN_PULL;
        door_step(&mut p);
        assert!(!p.has_collision(), "abriéndose no tiene");
    }

    /// **El ciclo de una puerta de estrella son sesenta y siete frames.**
    ///
    /// No sesenta y cuatro: la comparación es «mayor que», así que el frame que la cumple
    /// también cuenta dentro de la fase.
    #[test]
    fn el_ciclo_de_la_puerta_de_estrella_son_sesenta_y_siete() {
        assert_eq!(STAR_DOOR_PHASES.iter().sum::<u16>(), 67);

        let mut p = StarDoorState {
            interact_status: flags::OPEN_PULL,
            ..StarDoorState::default()
        };

        // El primer frame solo decide.
        star_door_step(&mut p, false);
        assert_eq!(p.action, 1);

        let mut frames = 0;
        let mut desplazamiento = 0.0f32;
        while p.action != 0 {
            desplazamiento += star_door_step(&mut p, false);
            frames += 1;
            assert!(frames <= 200, "debería cerrar el ciclo");
        }

        assert_eq!(frames, 67, "sesenta y siete frames");
        assert!(
            desplazamiento.abs() < 0.001,
            "y vuelve a su sitio, sobró {desplazamiento}"
        );
    }

    /// **La otra hoja se abre sola.**
    ///
    /// Es lo que hace que las dos de una pareja se separen aunque Mario toque una.
    #[test]
    fn la_otra_hoja_se_abre_sola() {
        let mut p = StarDoorState::default();

        star_door_step(&mut p, false);
        assert_eq!(p.action, 0, "sin nadie, se queda cerrada");

        star_door_step(&mut p, true);
        assert_eq!(p.action, 1, "y con la compañera abriéndose, se abre");
    }

    /// La puerta de estrella ignora las banderas de aviso.
    #[test]
    fn la_puerta_de_estrella_ignora_los_avisos() {
        let mut p = StarDoorState {
            interact_status: flags::WARP_PULL | flags::WARP_PUSH,
            ..StarDoorState::default()
        };

        star_door_step(&mut p, false);
        assert_eq!(p.action, 0, "una puerta de estrella no lleva a otro sitio");
    }
}
