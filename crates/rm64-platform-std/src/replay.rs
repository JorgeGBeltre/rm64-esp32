//! Reproducción de secuencias de entrada `.inp`. Primera implementación real de
//! [`InputSource`].
//!
//! # Por qué esto es lo que desbloquea M0
//!
//! El Definition of Done de M0 pide las 7 secuencias base (`idle`, `walk`, `jumps`,
//! `wallkick`, `slide`, `water`, `edge`) y que `trace-diff` dé diff cero sobre ellas.
//! Hasta ahora había herramienta de comparación y había formato de trace, pero **no había
//! forma de alimentar el motor con una entrada reproducible**: el runner recibía un
//! `ControllerState` suelto y el trait `InputSource` no tenía ninguna implementación.
//!
//! Un trait con cero implementaciones es una hipótesis sin comprobar. CODING_GUIDELINES §8
//! dice que un trait se justifica solo con dos implementaciones reales; esta es la primera,
//! y la del hardware (74HC165 + ADC1) será la segunda en M3.
//!
//! # El formato
//!
//! Texto, una línea por frame, para que sea diffable y commiteable — las secuencias son
//! entradas propias del proyecto, no datos derivados de la ROM, así que sí van al
//! repositorio.
//!
//! ```text
//! # walk.inp — Mario camina hacia adelante
//! 0 0 0000 x30        # 30 frames quieto
//! 0 80 0000 x120      # 120 frames con el stick al frente
//! 0 0 0000 x60
//! ```
//!
//! Campos: `stick_x stick_y buttons [xN]`. El stick en **decimal con el rango N64 de
//! ±80** (ADR-014), no normalizado — leerlo en decimal es lo que hace obvio de un vistazo
//! si alguien metió un 127 donde debía ir un 80. Los botones en hex porque son bitflags.
//!
//! El sufijo `xN` repite la línea N veces. Sin él, `idle.inp` serían 600 líneas idénticas
//! y un cambio de un frame quedaría enterrado en el diff.

use rm64_core::{ControllerState, InputSource};
use std::path::Path;

/// Errores de carga de una secuencia.
#[derive(Debug)]
pub enum ReplayError {
    /// El fichero no se pudo leer.
    Io(std::io::Error),
    /// Una línea no tiene la forma esperada.
    Syntax {
        /// Número de línea, empezando en 1.
        line: usize,
        /// Qué se esperaba.
        reason: &'static str,
    },
    /// Un eje del stick se sale del rango del N64.
    StickOutOfRange {
        /// Número de línea.
        line: usize,
        /// Valor leído.
        value: i32,
    },
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "no se pudo leer la secuencia: {e}"),
            Self::Syntax { line, reason } => {
                write!(f, "línea {line}: {reason}")
            }
            Self::StickOutOfRange { line, value } => write!(
                f,
                "línea {line}: el stick vale {value}, fuera del rango N64 de ±{}.\n\
                 Si esto viene de normalizar a f32 y reescalar, la física divergirá de\n\
                 forma sutil y acumulativa (ADR-014).",
                ControllerState::STICK_MAX
            ),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Una secuencia de entrada reproducible.
///
/// Implementa [`InputSource`], así que el runner no distingue entre esto y un mando real —
/// que es exactamente la propiedad que hace válidos los golden traces: la misma lógica de
/// juego, alimentada de forma determinista.
#[derive(Debug, Clone)]
pub struct ReplayInput {
    frames: Vec<ControllerState>,
    next: usize,
}

impl ReplayInput {
    /// Carga una secuencia desde un fichero `.inp`.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ReplayError> {
        let text = std::fs::read_to_string(path).map_err(ReplayError::Io)?;
        Self::parse(&text)
    }

    /// Parsea una secuencia desde texto.
    pub fn parse(text: &str) -> Result<Self, ReplayError> {
        let mut frames = Vec::new();

        for (i, raw) in text.lines().enumerate() {
            let line_no = i + 1;

            // Los comentarios pueden ir al final de una línea con datos, para poder anotar
            // qué hace cada tramo de la secuencia.
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }

            let mut parts = line.split_whitespace();

            let stick_x = parse_stick(parts.next(), line_no)?;
            let stick_y = parse_stick(parts.next(), line_no)?;

            let buttons = parts.next().ok_or(ReplayError::Syntax {
                line: line_no,
                reason: "falta el campo de botones",
            })?;
            let buttons = u16::from_str_radix(buttons, 16).map_err(|_| ReplayError::Syntax {
                line: line_no,
                reason: "los botones deben ser hex de 16 bits",
            })?;

            let repeat = match parts.next() {
                None => 1usize,
                Some(tok) => {
                    let n = tok.strip_prefix('x').ok_or(ReplayError::Syntax {
                        line: line_no,
                        reason: "el cuarto campo debe ser un repetidor `xN`",
                    })?;
                    n.parse().map_err(|_| ReplayError::Syntax {
                        line: line_no,
                        reason: "el repetidor `xN` necesita un número",
                    })?
                }
            };

            for _ in 0..repeat {
                frames.push(ControllerState {
                    stick_x,
                    stick_y,
                    buttons,
                    // Se calcula abajo: depende del frame anterior, no de esta línea.
                    buttons_pressed: 0,
                });
            }
        }

        // `buttons_pressed` es un flanco, no un estado, así que solo se puede derivar
        // viendo la secuencia completa. Calcularlo aquí en lugar de en el fichero evita que
        // una secuencia escrita a mano pueda declarar un flanco imposible — por ejemplo un
        // botón "recién pulsado" que ya venía pulsado del frame anterior.
        let mut prev = 0u16;
        for f in &mut frames {
            f.buttons_pressed = f.buttons & !prev;
            prev = f.buttons;
        }

        Ok(Self { frames, next: 0 })
    }

    /// Los frames de la secuencia, ya expandidos y con los flancos derivados.
    ///
    /// Lo usa `inp-to-c` para generar la tabla que se empotra en la ROM de la referencia.
    /// Que los dos lados —RM64 y la descompilación instrumentada— salgan del **mismo
    /// parser** no es comodidad: si cada uno interpretara el `.inp` por su cuenta, una
    /// discrepancia en la derivación de `buttons_pressed` o en la expansión de `xN` haría
    /// divergir todos los traces por una causa que no es la física.
    #[must_use]
    pub fn frames(&self) -> &[ControllerState] {
        &self.frames
    }

    /// Frames que contiene la secuencia.
    #[must_use]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Si la secuencia está vacía.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Si ya se consumieron todos los frames.
    #[must_use]
    pub fn exhausted(&self) -> bool {
        self.next >= self.frames.len()
    }

    /// Vuelve al principio.
    pub fn rewind(&mut self) {
        self.next = 0;
    }
}

fn parse_stick(tok: Option<&str>, line: usize) -> Result<i8, ReplayError> {
    let tok = tok.ok_or(ReplayError::Syntax {
        line,
        reason: "faltan los ejes del stick",
    })?;

    let v: i32 = tok.parse().map_err(|_| ReplayError::Syntax {
        line,
        reason: "los ejes del stick son decimales con signo",
    })?;

    let max = i32::from(ControllerState::STICK_MAX);
    if !(-max..=max).contains(&v) {
        return Err(ReplayError::StickOutOfRange { line, value: v });
    }

    // El rango ya está comprobado, así que el cast no puede truncar.
    Ok(v as i8)
}

impl InputSource for ReplayInput {
    /// Devuelve el siguiente frame de la secuencia.
    ///
    /// Al agotarse devuelve el mando en reposo, y **no** entra en pánico ni reinicia. Un
    /// replay que se pase de largo debe producir un trace más corto que la referencia,
    /// que es lo que `trace-diff` reporta como divergencia de longitud — un fallo con
    /// nombre. Reiniciar en bucle produciría un trace de la longitud correcta con datos
    /// equivocados, que es mucho peor de diagnosticar.
    fn poll(&mut self) -> ControllerState {
        match self.frames.get(self.next) {
            Some(f) => {
                self.next += 1;
                *f
            }
            None => ControllerState::NEUTRAL,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_una_linea_simple() {
        let r = ReplayInput::parse("0 80 0000\n").expect("debe parsear");
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn el_repetidor_expande_frames() {
        let r = ReplayInput::parse("0 0 0000 x30\n0 80 0000 x120\n").expect("debe parsear");
        assert_eq!(r.len(), 150);
    }

    #[test]
    fn ignora_comentarios_y_lineas_en_blanco() {
        let r = ReplayInput::parse("# cabecera\n\n0 80 0000  # anotación\n\n").expect("parsea");
        assert_eq!(r.len(), 1);
    }

    /// Un stick fuera de ±80 es un error, no un valor a saturar.
    ///
    /// Saturarlo en silencio dejaría pasar exactamente el bug que ADR-014 existe para
    /// evitar: una secuencia generada normalizando a `f32` y reescalando a ±127 se
    /// reproduciría "casi bien" y divergiría de forma acumulativa.
    #[test]
    fn un_stick_fuera_de_rango_es_un_error() {
        let e = ReplayInput::parse("0 127 0000\n").expect_err("debe fallar");
        assert!(matches!(e, ReplayError::StickOutOfRange { value: 127, .. }));
    }

    #[test]
    fn acepta_el_rango_completo_del_n64() {
        assert!(ReplayInput::parse("-80 80 0000\n").is_ok());
    }

    /// `buttons_pressed` es un flanco: solo se marca en el frame en que el botón pasa de
    /// suelto a pulsado.
    #[test]
    fn buttons_pressed_es_un_flanco_y_no_un_estado() {
        use rm64_core::buttons;

        let mut r = ReplayInput::parse("0 0 0001 x3\n0 0 0000\n0 0 0001\n").expect("parsea");

        let f0 = r.poll();
        assert!(f0.held(buttons::A) && f0.just_pressed(buttons::A));

        // Sigue pulsado, pero ya no es flanco.
        let f1 = r.poll();
        assert!(f1.held(buttons::A) && !f1.just_pressed(buttons::A));

        let _f2 = r.poll();
        let f3 = r.poll();
        assert!(!f3.held(buttons::A));

        // Se vuelve a pulsar: flanco otra vez.
        let f4 = r.poll();
        assert!(f4.just_pressed(buttons::A));
    }

    /// Agotarse devuelve neutro, no entra en pánico ni reinicia.
    #[test]
    fn al_agotarse_devuelve_neutro() {
        let mut r = ReplayInput::parse("0 80 0000\n").expect("parsea");
        assert_eq!(r.poll().stick_y, 80);
        assert!(r.exhausted());
        assert_eq!(r.poll(), ControllerState::NEUTRAL);
        assert_eq!(r.poll(), ControllerState::NEUTRAL);
    }

    #[test]
    fn rewind_vuelve_al_principio() {
        let mut r = ReplayInput::parse("0 80 0000\n").expect("parsea");
        let a = r.poll();
        r.rewind();
        assert_eq!(r.poll(), a);
    }

    /// Una secuencia idéntica leída dos veces produce la misma entrada. Es la propiedad
    /// sin la cual los golden traces no significan nada.
    #[test]
    fn el_replay_es_determinista() {
        let src = "0 0 0000 x5\n40 -80 0021 x5\n-80 0 0000 x5\n";
        let mut a = ReplayInput::parse(src).expect("a");
        let mut b = ReplayInput::parse(src).expect("b");
        for _ in 0..15 {
            assert_eq!(a.poll(), b.poll());
        }
    }

    #[test]
    fn una_linea_mal_formada_dice_que_linea_es() {
        let e = ReplayInput::parse("0 0 0000\nesto no vale\n").expect_err("debe fallar");
        match e {
            ReplayError::Syntax { line, .. } => assert_eq!(line, 2),
            other => panic!("se esperaba error de sintaxis, hubo {other:?}"),
        }
    }
}
