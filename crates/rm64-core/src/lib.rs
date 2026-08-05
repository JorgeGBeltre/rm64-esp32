//! El juego: física, colisión, animación, cámara y objetos.
//!
//! Esta crate es **todo** el juego y **nada** de la plataforma. No conoce el
//! renderizador (emite un [`rm64_assets::DrawList`]), no hace I/O, y no toca
//! hardware. Ver ARCHITECTURE.md §2.1.
//!
//! # Las tres reglas que la gobiernan
//!
//! - **Cero `unsafe`.** Lo fuerza `unsafe_code = "forbid"` en el manifiesto. No es
//!   purismo: es lo que garantiza que una divergencia en un golden trace sea un
//!   error de lógica y no una corrupción de memoria. Es también lo que hace viable
//!   ADR-002, porque una traducción literal de la referencia exigiría `unsafe` por
//!   todas partes.
//! - **Cero asignación dinámica.** `no_std` sin `extern crate alloc`, así que la
//!   regla la impone el compilador y no la disciplina (ADR-012).
//! - **No puede fallar.** La física siempre produce un resultado. Los casos
//!   degenerados (superficie de área cero, normal inválida) se resuelven con el
//!   mismo comportamiento que la referencia (CODING_GUIDELINES §6).
//!
//! # Estado
//!
//! M0 define las fronteras; el contenido llega en M6. Los módulos de
//! ARCHITECTURE.md §2.2 (`mario`, `collision`, `animation`, `camera`, `objects`,
//! `level`, `draw`) se añaden ahí.
//!
//! Con el alcance ampliado a los 15 cursos, dos de esos módulos dejan de ser
//! pequeños y necesitan partición interna desde el diseño:
//!
//! - `camera` — la referencia son 11.553 líneas, no dos modos.
//! - `objects` — ~120 comportamientos hacen que los enums de ADR-015 dejen de ser
//!   la opción barata. El propio ADR anticipa la salida: generar el código desde el
//!   bytecode en build time. Ver `docs/OPEN-QUESTIONS.md`.

#![no_std]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod audio;
pub mod camera;
pub mod collision;
pub mod dialog;
pub mod draw;
pub mod hud;
pub mod level;
pub mod mario;
pub mod menu;
pub mod objects;
pub mod save;
pub mod simulacion;
pub mod star;
pub mod state_machine;
pub mod trace;

pub use audio::{AudioEngine, AudioSample, MusicTrack, SoundEffect};
pub use camera::{Camera, CameraMode};
pub use dialog::DialogBox;
pub use draw::FrameDrawListBuilder;
pub use hud::HudState;
pub use level::{ActiveLevel, CourseId};
pub use mario::{actions, MarioState};
pub use menu::{PauseMenu, PauseOption, SaveSelectMenu, SaveSlot};
pub use objects::{GameObject, ObjectPool};
pub use save::SaveFile;
pub use star::{ActiveStar, StarType};
pub use state_machine::{GameState, GameStateMachine};
pub use trace::{TraceFrame, TRACE_FIELD_COUNT};

/// Botones del mando, con la semántica del N64.
///
/// Bitflags escritas a mano en lugar de con el crate `bitflags`: son doce
/// constantes y este crate no gana una dependencia por eso.
pub mod buttons {
    /// A.
    pub const A: u16 = 1 << 0;
    /// B.
    pub const B: u16 = 1 << 1;
    /// Z.
    pub const Z: u16 = 1 << 2;
    /// Start.
    pub const START: u16 = 1 << 3;
    /// L.
    pub const L: u16 = 1 << 4;
    /// R.
    pub const R: u16 = 1 << 5;
    /// C hacia arriba — vista de Mario.
    pub const C_UP: u16 = 1 << 6;
    /// C hacia abajo — alterna Lakitu/fija.
    pub const C_DOWN: u16 = 1 << 7;
    /// C a la izquierda — rota.
    pub const C_LEFT: u16 = 1 << 8;
    /// C a la derecha — rota.
    pub const C_RIGHT: u16 = 1 << 9;
}

/// Estado del mando en un frame.
///
/// # El detalle que decide la fidelidad
///
/// El stick va en el **rango del N64, ±80, como enteros**. No es `f32`
/// normalizado, y esto no es negociable (ADR-014).
///
/// Normalizar a `f32` desvía la física de forma sutil y **acumulativa**: no rompe
/// nada de golpe, hace que Mario se sienta ligeramente mal, y el bug aparece meses
/// después sin causa aparente. Es una de las formas más fáciles y más silenciosas
/// de romper el proyecto entero, y por eso el tipo lo impide por construcción.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ControllerState {
    /// Eje X del stick **en crudo**, en `-80..=80`.
    ///
    /// Crudo de verdad: la zona muerta la aplica [`ControllerState::analog`], porque en la
    /// referencia es parte del ajuste del stick y no del transporte.
    pub stick_x: i8,
    /// Eje Y del stick **en crudo**, en `-80..=80`. Ver [`ControllerState::stick_x`].
    pub stick_y: i8,
    /// Botones pulsados este frame. Ver [`buttons`].
    pub buttons: u16,
    /// Botones que pasaron de sueltos a pulsados en este frame.
    pub buttons_pressed: u16,
}

impl ControllerState {
    /// Magnitud máxima de cada eje del stick.
    ///
    /// El valor del N64. La física de la referencia está calibrada contra este
    /// rango, así que cambiarlo cambia cómo se mueve Mario.
    pub const STICK_MAX: i8 = 80;

    /// Mando en reposo.
    pub const NEUTRAL: Self = Self {
        stick_x: 0,
        stick_y: 0,
        buttons: 0,
        buttons_pressed: 0,
    };

    /// Si un botón está pulsado.
    #[inline]
    #[must_use]
    pub fn held(&self, mask: u16) -> bool {
        self.buttons & mask != 0
    }

    /// Si un botón se acaba de pulsar en este frame.
    #[inline]
    #[must_use]
    pub fn just_pressed(&self, mask: u16) -> bool {
        self.buttons_pressed & mask != 0
    }

    /// Aplica la zona muerta y el recorte de magnitud del stick.
    ///
    /// Equivalente a `adjust_analog_stick` (`game/game_init.c:425`). Devuelve
    /// `(x, y, magnitud)` ya ajustados.
    ///
    /// # La zona muerta desplaza, no recorta
    ///
    /// Fuera de `-8..8` el valor **se acerca 6 hacia el cero** en vez de quedarse como
    /// está. Eso deja un salto: el primer valor que pasa la zona muerta vale 2, no 8. Un
    /// recorte a secas —dejar pasar el valor íntegro— haría que el stick arrancara con más
    /// fuerza de la que debe justo al salir del centro.
    ///
    /// La magnitud se limita a 64, y al limitarla **también se reescalan los ejes**, así
    /// que en diagonal ambos bajan.
    #[must_use]
    #[allow(clippy::float_arithmetic)]
    pub fn analog(&self) -> (f32, f32, f32) {
        /// Media anchura de la zona muerta.
        const DEADZONE: i32 = 8;
        /// Cuánto se acerca al cero un valor que sale de la zona muerta.
        const OFFSET: i32 = 6;
        /// Magnitud máxima tras el ajuste.
        const MAX_MAG: f32 = 64.0;

        let ajusta = |raw: i8| -> f32 {
            let raw = i32::from(raw);
            if raw <= -DEADZONE {
                (raw + OFFSET) as f32
            } else if raw >= DEADZONE {
                (raw - OFFSET) as f32
            } else {
                0.0
            }
        };

        let mut x = ajusta(self.stick_x);
        let mut y = ajusta(self.stick_y);
        let mut mag = libm::sqrtf(x * x + y * y);

        if mag > MAX_MAG {
            // El original escala con `64 / mag` y reusa ese cociente para ambos ejes.
            let escala = MAX_MAG / mag;
            x *= escala;
            y *= escala;
            mag = MAX_MAG;
        }

        (x, y, mag)
    }
}

/// Fuente de entrada. Congelado en M0; modificarlo requiere un ADR.
///
/// Lo implementan el teclado y el replay en PC, evdev + MCP3008 en la Pi, y
/// 74HC165 + ADC1 en el ESP32 (ARCHITECTURE.md §9).
pub trait InputSource {
    /// Lee el estado del mando para este frame.
    fn poll(&mut self) -> ControllerState;
}

/// Salida de audio. Congelado en M0; modificarlo requiere un ADR.
///
/// Existe la frontera desde M0 aunque el audio no se implemente hasta después de
/// M9: definir el trait ahora cuesta diez líneas, y añadirlo más tarde obligaría a
/// tocar el loop de frame ya optimizado.
pub trait AudioSink {
    /// Entrega muestras PCM entrelazadas.
    fn submit(&mut self, samples: &[i16]);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// El rango del stick es el del N64. Si alguien "arregla" esto a ±1.0 en `f32`,
    /// este test es lo que lo detecta.
    #[test]
    fn el_stick_usa_el_rango_del_n64() {
        assert_eq!(ControllerState::STICK_MAX, 80);
    }

    #[test]
    fn botones_mantenidos_y_recien_pulsados_son_distintos() {
        let c = ControllerState {
            buttons: buttons::A | buttons::Z,
            buttons_pressed: buttons::A,
            ..ControllerState::NEUTRAL
        };
        assert!(c.held(buttons::A));
        assert!(c.held(buttons::Z));
        assert!(c.just_pressed(buttons::A));
        assert!(!c.just_pressed(buttons::Z));
    }
}
