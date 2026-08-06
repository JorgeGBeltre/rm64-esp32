//! Un mando hecho con las teclas del monitor serie.
//!
//! # Qué es esto y qué no
//!
//! **No es el mando del proyecto.** El mando son dos 74HC165 en cascada y un joystick por ADC1,
//! con el cableado que documenta el README. Esto es un sustituto para poder jugar mientras ese
//! hardware no esté, usando el puerto serie que ya está abierto en cada flasheo.
//!
//! # Por qué vive en `rm64-core` y no en la plataforma
//!
//! Porque `rm64-platform-esp` **no compila en el anfitrión** —arrastra `esp-hal`, que quiere el
//! Xtensa—, así que cualquier prueba escrita allí no la ejecuta nadie. Y esto tiene lógica que
//! merece pruebas: la retención por frames no es obvia y es justo donde se puede colar un fallo
//! que solo se note con el mando en la mano.
//!
//! Aquí dentro no hay nada de hardware: entran bytes, sale un [`ControllerState`]. Quien lea el
//! puerto es cosa de la plataforma.
//!
//! # La retención, que es lo único con truco
//!
//! Un terminal manda un byte al **pulsar** y no manda nada al soltar. No hay evento de tecla
//! levantada, así que «mantener» no se puede leer: hay que inventarlo.
//!
//! Cada tecla reconocida enciende su botón durante [`RETENCION`] frames. Mientras se mantiene
//! pulsada, la repetición automática del terminal —unos treinta bytes por segundo tras el retardo
//! inicial— vuelve a encenderlo antes de que se apague, así que el botón se queda. Al soltar, se
//! apaga solo.
//!
//! El precio es que un toque suelto dura lo que dure la retención, y que el retardo inicial de la
//! repetición (medio segundo en la mayoría de terminales) produce un tartamudeo al empezar a
//! mantener. Se acepta: es un sustituto, no el mando.

use crate::{buttons, ControllerState, Memoria};

/// Cuántos frames se mantiene encendido un botón desde la última vez que llegó su tecla.
///
/// A 30 Hz son 400 ms. Está elegido para tapar el **retardo inicial de la repetición automática**
/// del terminal, que ronda el medio segundo: con menos, mantener una tecla daría un botón que se
/// enciende, se apaga y se vuelve a encender.
///
/// Subirlo hace que los toques sueltos duren más; bajarlo, que mantener tartamudee. No hay un
/// valor bueno, porque el terminal no dice cuándo se suelta una tecla.
pub const RETENCION: u8 = 12;

/// Cuántas entradas tiene la tabla: los diez botones más las cuatro direcciones del stick.
const ENTRADAS: usize = 14;

/// Las cuatro direcciones del stick, después de los diez botones.
const ARRIBA: usize = 10;
const ABAJO: usize = 11;
const IZQUIERDA: usize = 12;
const DERECHA: usize = 13;

/// La máscara de cada una de las diez primeras entradas.
const MASCARAS: [u16; ARRIBA] = [
    buttons::A,
    buttons::B,
    buttons::Z,
    buttons::START,
    buttons::L,
    buttons::R,
    buttons::C_UP,
    buttons::C_DOWN,
    buttons::C_LEFT,
    buttons::C_RIGHT,
];

/// Qué entrada enciende cada tecla.
///
/// Se eligen letras y no flechas porque las flechas llegan como secuencias de escape de tres
/// bytes (`ESC [ A`), y decodificarlas obligaría a llevar un estado de análisis por un puñado de
/// teclas que además no existen en el mando del N64.
///
/// La disposición es la de un teclado: `WASD` mueve, y la mano derecha cae sobre los botones.
#[must_use]
const fn entrada_de(tecla: u8) -> Option<usize> {
    match tecla.to_ascii_lowercase() {
        b'w' => Some(ARRIBA),
        b's' => Some(ABAJO),
        b'a' => Some(IZQUIERDA),
        b'd' => Some(DERECHA),
        // El salto en la barra y en la J: la barra es lo que la mano busca sola.
        b' ' | b'j' => Some(0),
        b'k' => Some(1),
        b'l' => Some(2),
        b'p' => Some(3),
        b'u' => Some(4),
        b'i' => Some(5),
        // Las cuatro C, en cruz alrededor de la G.
        b't' => Some(6),
        b'g' => Some(7),
        b'f' => Some(8),
        b'h' => Some(9),
        _ => None,
    }
}

/// El mando de teclas, con su retención y su memoria de flancos.
#[derive(Clone, Copy, Debug)]
pub struct Teclado {
    restante: [u8; ENTRADAS],
    memoria: Memoria,
}

impl Default for Teclado {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Teclado {
    /// Un mando sin nada pulsado.
    #[must_use]
    pub const fn nuevo() -> Self {
        Self {
            restante: [0; ENTRADAS],
            memoria: ControllerState::memoria(),
        }
    }

    /// Anota una tecla recibida. Las que no están en el mapa se ignoran.
    pub const fn tecla(&mut self, byte: u8) {
        if let Some(i) = entrada_de(byte) {
            self.restante[i] = RETENCION;
        }
    }

    /// El estado de este frame, gastando un frame de retención.
    ///
    /// Hay que llamarla **una vez por frame**: es la que hace avanzar tanto la retención como la
    /// memoria de flancos.
    pub fn frame(&mut self) -> ControllerState {
        let encendida = |v: u8| v > 0;

        let mut botones = 0_u16;
        let mut i = 0;
        while i < ARRIBA {
            if encendida(self.restante[i]) {
                botones |= MASCARAS[i];
            }
            i += 1;
        }

        // **Los dos sentidos a la vez se anulan**, en vez de ganar uno. Que gane uno haría que
        // soltar una diagonal dejara a Mario andando solo hacia el lado que quedó.
        let eje = |mas: usize, menos: usize| -> i8 {
            match (
                encendida(self.restante[mas]),
                encendida(self.restante[menos]),
            ) {
                (true, false) => ControllerState::STICK_MAX,
                (false, true) => -ControllerState::STICK_MAX,
                _ => 0,
            }
        };

        let x = eje(DERECHA, IZQUIERDA);
        let y = eje(ARRIBA, ABAJO);

        for r in &mut self.restante {
            *r = r.saturating_sub(1);
        }

        self.memoria.siguiente(x, y, botones)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una tecla enciende su botón y lo mantiene mientras dure la retención.
    #[test]
    fn una_tecla_dura_lo_que_dura_la_retencion() {
        let mut t = Teclado::nuevo();
        t.tecla(b'j');

        for n in 0..RETENCION {
            assert!(
                t.frame().held(buttons::A),
                "el frame {n} debería seguir con A pulsada"
            );
        }
        assert!(!t.frame().held(buttons::A), "y en el siguiente ya no");
    }

    /// **La repetición del terminal mantiene el botón indefinidamente.**
    ///
    /// Es la condición que hace jugable esto: sin ella, mantener una tecla daría un botón
    /// parpadeante.
    #[test]
    fn la_repeticion_lo_mantiene_encendido() {
        let mut t = Teclado::nuevo();
        for _ in 0..100 {
            t.tecla(b'j');
            assert!(t.frame().held(buttons::A));
        }
    }

    /// Y el flanco solo salta una vez, aunque la tecla se repita.
    #[test]
    fn el_flanco_no_se_repite_con_la_tecla() {
        let mut t = Teclado::nuevo();

        t.tecla(b'j');
        assert!(t.frame().just_pressed(buttons::A), "la primera sí");

        for _ in 0..10 {
            t.tecla(b'j');
            assert!(
                !t.frame().just_pressed(buttons::A),
                "las repeticiones no son pulsaciones nuevas"
            );
        }
    }

    /// El stick sale en el rango del N64, no normalizado.
    #[test]
    fn el_stick_va_en_el_rango_del_n64() {
        let mut t = Teclado::nuevo();
        t.tecla(b'd');
        assert_eq!(t.frame().stick_x, 80);

        let mut t = Teclado::nuevo();
        t.tecla(b'w');
        assert_eq!(t.frame().stick_y, 80);
    }

    /// **Los dos sentidos a la vez se anulan.** Ver la nota de `frame`.
    #[test]
    fn los_sentidos_opuestos_se_anulan() {
        let mut t = Teclado::nuevo();
        t.tecla(b'a');
        t.tecla(b'd');
        assert_eq!(t.frame().stick_x, 0);
    }

    /// Las teclas fuera del mapa no hacen nada, incluidos los bytes de una secuencia de escape.
    #[test]
    fn las_teclas_desconocidas_se_ignoran() {
        let mut t = Teclado::nuevo();
        for b in [0x1b, b'[', b'C', b'\r', b'\n', b'0'] {
            t.tecla(b);
        }
        let e = t.frame();
        assert_eq!(e.buttons, 0);
        assert_eq!((e.stick_x, e.stick_y), (0, 0));
    }

    /// Mayúsculas y minúsculas valen igual: con Bloq Mayús puesto el mando sigue respondiendo.
    #[test]
    fn las_mayusculas_valen_igual() {
        let mut t = Teclado::nuevo();
        t.tecla(b'W');
        assert_eq!(t.frame().stick_y, 80);
    }
}
