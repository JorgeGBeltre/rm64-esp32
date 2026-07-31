//! Avisos de nivel: morir, salir con estrella, caerse del mapa.
//!
//! Reimplementación de `level_trigger_warp` e `initiate_delayed_warp`
//! (`game/level_update.c`). Ver ADR-002.
//!
//! # Un aviso no ocurre, se agenda
//!
//! Pedir un aviso **no cambia nada de inmediato**: pone un temporizador. La transición tarda
//! entre veinte y sesenta frames en dispararse, y durante ese rato el juego sigue corriendo
//! con Mario ya muerto o ya con la estrella en la mano. Es lo que da tiempo a que la
//! animación termine y a que el fundido se vea.
//!
//! # Solo el primero cuenta
//!
//! Mientras hay un aviso pendiente, **los siguientes se descartan en silencio**. Morir y
//! coger la estrella el mismo frame no encola las dos cosas: gana la que llegue antes. Sin
//! esa guarda, el segundo aviso pisaría al primero y el nivel acabaría en un sitio que no
//! toca.

/// Qué pide un aviso. Valores de `game/level_update.h:14-28`.
///
/// No son correlativos: los de puertas y teletransportes ocupan el rango bajo y los de
/// terminar el nivel el alto, a partir de `0x11`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum WarpOp {
    /// Ninguno.
    #[default]
    None = 0x00,
    /// Entrar en el nivel de la gorra alada.
    Unknown01 = 0x01,
    /// Entrar en la mansión.
    Unknown02 = 0x02,
    /// Puerta.
    WarpDoor = 0x03,
    /// Objeto de teletransporte.
    WarpObject = 0x04,
    /// Teletransporte.
    Teleport = 0x05,
    /// Salir del nivel con una estrella.
    StarExit = 0x11,
    /// Morir.
    Death = 0x12,
    /// Caerse por un suelo de aviso.
    WarpFloor = 0x13,
    /// Fin de la partida.
    GameOver = 0x14,
    /// Fin de los créditos.
    CreditsEnd = 0x15,
    /// Siguiente demostración.
    DemoNext = 0x16,
    /// Empiezan los créditos.
    CreditsStart = 0x17,
    /// Siguiente crédito.
    CreditsNext = 0x18,
    /// Fin de la demostración.
    DemoEnd = 0x19,
}

/// Máscara de los avisos que abren el selector de niveles en depuración.
///
/// `game/level_update.h:30`. Que sea una máscara y no un valor es lo que hace que todos los
/// de terminar nivel la cumplan a la vez: comparten el bit `0x10`.
pub const TRIGGERS_LEVEL_SELECT: u8 = 0x10;

impl WarpOp {
    /// Cuántos frames tarda este aviso en dispararse.
    ///
    /// **Ninguno es inmediato.** El de morir es el más largo con diferencia —cuarenta y ocho
    /// frames, más de un segundo y medio— porque tiene que dar tiempo a la animación de
    /// desplomarse y al fundido.
    ///
    /// El valor no es solo ritmo: la referencia lo reutiliza como longitud del fundido de
    /// música, `(3 * temporizador / 2) * 8 - 2`. Acortarlo acorta las dos cosas.
    ///
    /// `CreditsNext` es el único que no es constante —sesenta en la primera entrada de
    /// créditos y veinte en el resto—; aquí da veinte, que es la rama común, porque la
    /// secuencia de créditos todavía no existe.
    #[must_use]
    pub const fn delay(self) -> i16 {
        match self {
            Self::None => 0,
            Self::Death => 48,
            Self::StarExit => 32,
            Self::CreditsEnd => 60,
            // Los tres del fundido medio: entrar a la Torre de la Gorra Alada, entrar a la
            // mansión y empezar los créditos.
            Self::Unknown01 | Self::Unknown02 | Self::CreditsStart => 30,
            // El resto comparte los veinte frames del fundido corto.
            _ => 20,
        }
    }

    /// Si este aviso termina el nivel.
    #[must_use]
    pub const fn ends_level(self) -> bool {
        (self as u8) & TRIGGERS_LEVEL_SELECT != 0
    }
}

/// Nodo de destino de un aviso.
///
/// Es dónde reaparece Mario. Morir y salir con estrella usan nodos fijos; las puertas y los
/// teletransportes lo sacan de los parámetros de su objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WarpNode {
    /// Sin destino.
    #[default]
    None,
    /// El nodo de reaparición tras morir.
    Death,
    /// El nodo de salida con estrella.
    Success,
    /// El nodo de un suelo de aviso.
    WarpFloor,
    /// Un nodo concreto, sacado de los parámetros del objeto.
    Id(u8),
}

/// Estado del aviso pendiente.
///
/// Va en un tipo propio y no en variables sueltas para que se pueda volcar entero a un
/// golden trace: un aviso a medio camino es estado del juego como cualquier otro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DelayedWarp {
    /// Qué se pidió.
    pub op: WarpOp,
    /// Frames que faltan.
    pub timer: i16,
    /// A dónde va.
    pub node: WarpNode,
    /// Argumento que el aviso arrastra.
    pub arg: u32,
}

/// Valor de invulnerabilidad que se pone al agendar un aviso.
///
/// **Menos uno, no cero.** Es un centinela: con él Mario queda invulnerable hasta que el
/// aviso se resuelva, en vez de contar frames hacia atrás. Poner cero lo dejaría vulnerable
/// durante los cuarenta y ocho frames de su propia muerte.
pub const WARP_INVINC_SENTINEL: i16 = -1;

impl DelayedWarp {
    /// Si hay un aviso en curso.
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        !matches!(self.op, WarpOp::None)
    }

    /// Agenda un aviso. Devuelve si se aceptó.
    ///
    /// Equivalente a `level_trigger_warp`.
    ///
    /// **Con uno pendiente, el nuevo se descarta.** Morir y coger la estrella el mismo frame
    /// no encola las dos cosas.
    ///
    /// Morir sin vidas se convierte en fin de partida, **conservando el temporizador de la
    /// muerte**: el cambio es de destino, no de ritmo.
    pub fn trigger(&mut self, op: WarpOp, lives: i8) -> bool {
        if self.is_pending() {
            return false;
        }

        self.arg = 0;
        self.timer = op.delay();

        match op {
            WarpOp::Death => {
                self.op = if lives == 0 {
                    WarpOp::GameOver
                } else {
                    WarpOp::Death
                };
                self.node = WarpNode::Death;
            }
            WarpOp::StarExit | WarpOp::DemoNext | WarpOp::DemoEnd | WarpOp::CreditsEnd => {
                self.op = op;
                self.node = WarpNode::Success;
            }
            WarpOp::WarpFloor => {
                self.op = op;
                self.node = WarpNode::WarpFloor;
            }
            _ => {
                self.op = op;
                self.node = WarpNode::None;
            }
        }

        true
    }

    /// Un aviso de suelo sin nodo de destino cae a la muerte.
    ///
    /// Equivalente a la comprobación de `WARP_OP_WARP_FLOOR`. Un nivel que marque un suelo
    /// de aviso y olvide poner su nodo mata a Mario en vez de dejarlo caer para siempre — y
    /// sin vidas, termina la partida.
    pub fn resolve_missing_floor_node(&mut self, lives: i8) {
        if !matches!(self.op, WarpOp::WarpFloor) {
            return;
        }

        if lives == 0 {
            self.op = WarpOp::GameOver;
        } else {
            self.node = WarpNode::Death;
        }
    }

    /// Avanza el temporizador un frame. Devuelve el aviso si toca dispararlo.
    ///
    /// Equivalente a `initiate_delayed_warp`.
    ///
    /// El decremento va **antes** de la comparación y el disparo es una igualdad con cero.
    /// Un temporizador que empezara en cero daría la vuelta a negativo y no dispararía nunca,
    /// que es por lo que ningún aviso tiene retardo nulo.
    ///
    /// # Devuelve el aviso entero y no solo la operación
    ///
    /// Al dispararse, el aviso se borra. Quien lo sirve necesita **el nodo y el argumento**,
    /// no solo qué se pidió: el nodo dice a dónde se va y el argumento lleva, entre otras
    /// cosas, el bit que hace salir a Mario por el otro lado de una puerta. Devolviendo solo
    /// la operación, los dos se perderían en el borrado.
    pub fn tick(&mut self) -> Option<Self> {
        if !self.is_pending() {
            return None;
        }

        self.timer -= 1;
        if self.timer != 0 {
            return None;
        }

        let disparado = *self;
        *self = Self::default();
        Some(disparado)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los valores de aviso son los de la referencia.
    #[test]
    fn los_valores_de_aviso_son_los_de_la_referencia() {
        assert_eq!(WarpOp::None as u8, 0x00);
        assert_eq!(WarpOp::WarpDoor as u8, 0x03);
        assert_eq!(WarpOp::Teleport as u8, 0x05);
        assert_eq!(WarpOp::StarExit as u8, 0x11);
        assert_eq!(WarpOp::Death as u8, 0x12);
        assert_eq!(WarpOp::WarpFloor as u8, 0x13);
        assert_eq!(WarpOp::GameOver as u8, 0x14);
        assert_eq!(WarpOp::DemoEnd as u8, 0x19);
    }

    /// **Los avisos que terminan el nivel comparten un bit.**
    ///
    /// No es casualidad del reparto de números: la referencia los comprueba todos a la vez
    /// con una máscara.
    #[test]
    fn los_avisos_que_terminan_nivel_comparten_bit() {
        for op in [
            WarpOp::StarExit,
            WarpOp::Death,
            WarpOp::WarpFloor,
            WarpOp::GameOver,
        ] {
            assert!(op.ends_level(), "{op:?} debería terminar el nivel");
        }

        for op in [WarpOp::WarpDoor, WarpOp::Teleport, WarpOp::WarpObject] {
            assert!(!op.ends_level(), "{op:?} no termina el nivel");
        }
    }

    /// **Ningún aviso es inmediato, y morir es el más largo.**
    ///
    /// Los cuarenta y ocho frames de la muerte dan tiempo a que la animación de desplomarse
    /// termine y el fundido se vea.
    #[test]
    fn ningun_aviso_es_inmediato_y_morir_es_el_mas_largo() {
        assert_eq!(WarpOp::Death.delay(), 48);
        assert_eq!(WarpOp::StarExit.delay(), 32);
        assert_eq!(WarpOp::WarpDoor.delay(), 20);

        for op in [
            WarpOp::Death,
            WarpOp::StarExit,
            WarpOp::WarpFloor,
            WarpOp::WarpDoor,
        ] {
            assert!(op.delay() > 0, "{op:?} debería tardar algo");
            assert!(
                op.delay() <= WarpOp::Death.delay(),
                "{op:?} pasa de la muerte"
            );
        }
    }

    /// **Con un aviso pendiente, el siguiente se descarta.**
    ///
    /// Morir y coger la estrella el mismo frame no encola las dos cosas: gana la primera.
    #[test]
    fn con_un_aviso_pendiente_el_siguiente_se_descarta() {
        let mut w = DelayedWarp::default();

        assert!(w.trigger(WarpOp::Death, 3), "el primero se acepta");
        assert!(!w.trigger(WarpOp::StarExit, 3), "el segundo no");

        assert_eq!(w.op, WarpOp::Death, "y gana el primero");
        assert_eq!(w.timer, 48);
    }

    /// **Morir sin vidas termina la partida, con el mismo ritmo.**
    ///
    /// Cambia el destino, no el temporizador: el jugador ve la misma muerte.
    #[test]
    fn morir_sin_vidas_termina_la_partida() {
        let mut con_vidas = DelayedWarp::default();
        con_vidas.trigger(WarpOp::Death, 2);
        assert_eq!(con_vidas.op, WarpOp::Death);

        let mut sin_vidas = DelayedWarp::default();
        sin_vidas.trigger(WarpOp::Death, 0);
        assert_eq!(sin_vidas.op, WarpOp::GameOver);

        assert_eq!(
            con_vidas.timer, sin_vidas.timer,
            "el ritmo es el mismo, solo cambia el destino"
        );
    }

    /// Morir y salir con estrella van a nodos distintos.
    #[test]
    fn morir_y_salir_van_a_nodos_distintos() {
        let mut muerte = DelayedWarp::default();
        muerte.trigger(WarpOp::Death, 3);
        assert_eq!(muerte.node, WarpNode::Death);

        let mut estrella = DelayedWarp::default();
        estrella.trigger(WarpOp::StarExit, 3);
        assert_eq!(estrella.node, WarpNode::Success);
    }

    /// **Un suelo de aviso sin nodo mata en vez de dejar caer.**
    #[test]
    fn un_suelo_de_aviso_sin_nodo_mata() {
        let mut w = DelayedWarp::default();
        w.trigger(WarpOp::WarpFloor, 3);
        assert_eq!(w.node, WarpNode::WarpFloor);

        w.resolve_missing_floor_node(3);
        assert_eq!(w.node, WarpNode::Death, "sin nodo, cae a la muerte");
        assert_eq!(
            w.op,
            WarpOp::WarpFloor,
            "pero sigue siendo un aviso de suelo"
        );

        // Y sin vidas, termina la partida.
        let mut sin_vidas = DelayedWarp::default();
        sin_vidas.trigger(WarpOp::WarpFloor, 3);
        sin_vidas.resolve_missing_floor_node(0);
        assert_eq!(sin_vidas.op, WarpOp::GameOver);
    }

    /// **El aviso tarda exactamente sus frames y luego se limpia.**
    #[test]
    fn el_aviso_tarda_sus_frames_y_se_limpia() {
        let mut w = DelayedWarp::default();
        w.trigger(WarpOp::Death, 3);

        for n in 1..48 {
            assert_eq!(w.tick(), None, "no debería disparar en el frame {n}");
        }

        let disparado = w.tick().expect("dispara en el 48");
        assert_eq!(disparado.op, WarpOp::Death);
        // Y llega con su nodo, que es lo que hace falta para servirlo.
        assert_eq!(disparado.node, WarpNode::Death);
        assert!(!w.is_pending(), "y queda limpio");
    }

    /// Sin aviso pendiente, avanzar no hace nada.
    #[test]
    fn sin_aviso_avanzar_no_hace_nada() {
        let mut w = DelayedWarp::default();
        for _ in 0..100 {
            assert_eq!(w.tick(), None);
        }
        assert_eq!(w.timer, 0, "y el temporizador no se va a negativo");
    }

    /// **El centinela de invulnerabilidad es menos uno, no cero.**
    ///
    /// Con cero, Mario quedaría vulnerable durante los cuarenta y ocho frames de su propia
    /// muerte.
    #[test]
    fn el_centinela_de_invulnerabilidad_es_menos_uno() {
        assert_eq!(WARP_INVINC_SENTINEL, -1);
        assert!(WARP_INVINC_SENTINEL.is_negative());
    }

    /// Tras dispararse, se puede agendar otro.
    #[test]
    fn tras_dispararse_se_puede_agendar_otro() {
        let mut w = DelayedWarp::default();
        w.trigger(WarpOp::StarExit, 3);

        for _ in 0..32 {
            w.tick();
        }

        assert!(w.trigger(WarpOp::Death, 3), "el siguiente ya cabe");
        assert_eq!(w.op, WarpOp::Death);
    }

    /// **Los retardos del fundido medio son treinta, no veinte.**
    ///
    /// Entrar a la Torre de la Gorra Alada, entrar a la mansión y empezar los créditos usan
    /// treinta frames. El valor no es solo ritmo: la referencia lo reutiliza como longitud del
    /// fundido de música.
    #[test]
    fn los_retardos_del_fundido_medio_son_treinta() {
        assert_eq!(WarpOp::Unknown01.delay(), 30, "Torre de la Gorra Alada");
        assert_eq!(WarpOp::Unknown02.delay(), 30, "mansión");
        assert_eq!(WarpOp::CreditsStart.delay(), 30);

        // Y los cortos siguen en veinte.
        assert_eq!(WarpOp::WarpDoor.delay(), 20);
        assert_eq!(WarpOp::Teleport.delay(), 20);
        assert_eq!(WarpOp::WarpObject.delay(), 20);
    }
}
