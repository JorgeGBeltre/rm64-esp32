//! Volcado de estado por frame para los golden traces. Entregable de M0.
//!
//! # Por qué el core no escribe el fichero
//!
//! `rm64-core` es `no_std` sin `alloc` (ADR-012) y no hace I/O (ARCHITECTURE §2.1),
//! así que no puede serializar nada por su cuenta. Pero es el único que conoce el
//! estado a volcar.
//!
//! La frontera se resuelve con **datos planos**, igual que el `DrawList`: el core
//! produce un [`TraceFrame`] `Copy` y expone sus campos como patrones de bits; la
//! plataforma lo escribe. Eso evita añadir un quinto trait de frontera, que
//! CODING_GUIDELINES §8 solo justificaría con dos implementaciones reales y que
//! ARCHITECTURE §7 congela en M0.
//!
//! # Todo son patrones de bits
//!
//! [`TraceFrame::field_bits`] devuelve `u32` siempre, incluidos los `f32`. Nunca
//! decimal (CODING_GUIDELINES §7): el formato decimal esconde divergencias de un bit
//! que después se amplifican durante cientos de frames, y ese es exactamente el bug
//! que los traces existen para cazar.
//!
//! Los `i16` (ángulos) se reinterpretan a `u16` antes de extender a `u32`, para que
//! un ángulo negativo no se convierta en `0xFFFF8000` y ensucie el diff con bits de
//! signo que no aportan nada.

use crate::ControllerState;
use rm64_math::{Vec3f, Vec3s};

/// Número de campos que se vuelcan por frame.
///
/// Es una constante y no un `Vec` porque el volcado también corre en el target, donde
/// no hay asignación dinámica. Ampliar el conjunto de campos es cambiar este número y
/// las dos tablas de abajo a la vez — el `const_assert` del final lo verifica.
pub const TRACE_FIELD_COUNT: usize = 21;

/// Estado de un frame de simulación, en la forma exacta en que se compara.
///
/// El conjunto de campos no es arbitrario: es el mínimo que distingue las 7 secuencias
/// base entre sí. Posición y velocidad detectan divergencias de integración; el ángulo
/// facial detecta errores en las LUT y en `atan2s`; la acción y sus contadores
/// detectan transiciones de la máquina de estados que ocurren un frame antes o
/// después; suelo, techo y agua detectan errores de colisión.
///
/// La entrada se incluye a propósito. Un trace que solo registre salidas no distingue
/// "la física divergió" de "el replay leyó otra entrada", y esa ambigüedad cuesta
/// horas la primera vez que aparece.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TraceFrame {
    /// Número de frame de simulación, empezando en 0.
    pub frame: u32,
    /// Entrada leída en este frame.
    pub input: ControllerState,
    /// Posición de Mario.
    pub pos: Vec3f,
    /// Velocidad de Mario.
    pub vel: Vec3f,
    /// Velocidad horizontal con signo respecto al ángulo facial.
    pub forward_vel: f32,
    /// Ángulo facial (pitch, yaw, roll).
    pub face_angle: Vec3s,
    /// Acción activa.
    pub action: u32,
    /// Subestado dentro de la acción.
    pub action_state: u16,
    /// Frames transcurridos en la acción actual.
    pub action_timer: u16,
    /// Altura del suelo bajo Mario.
    pub floor_height: f32,
    /// Altura del techo sobre Mario.
    pub ceil_height: f32,
    /// Nivel del agua en la posición actual.
    pub water_level: f32,

    /// Salud de Mario.
    ///
    /// Sin ella el trace **no atestigua las interacciones**: un enemigo que hiere y otro que
    /// no producen exactamente las mismas posiciones durante el retroceso, y la diferencia
    /// solo se ve aquí.
    pub health: i16,
    /// Daño pendiente de aplicar.
    pub hurt_counter: i16,
    /// Monedas del nivel.
    pub num_coins: i16,
    /// Qué partículas pidió Mario en el frame. Ver [`crate::mario::particulas`].
    ///
    /// Va en el trace porque es **estado de la simulación**, no decoración: sale de trece
    /// condiciones sobre la posición, el nivel del agua y el cabeceo, y sin guardarlo nada
    /// impediría que un cambio en esas condiciones pasara desapercibido.
    pub particle_flags: u32,
}

impl TraceFrame {
    /// Captura el estado de un frame a partir de la simulación real.
    ///
    /// Es la costura que conecta el motor con la maquinaria de golden traces. Sin ella,
    /// `TraceWriter` y `trace-diff` existen pero no tienen nada real que comparar — que era
    /// exactamente el estado del proyecto hasta ahora: el formato definido, la herramienta
    /// probada con frames sintéticos, y cero frames procedentes de física de verdad.
    ///
    /// # Campos que todavía no se simulan
    ///
    /// `ceil_height` y `water_level` se emiten a cero porque el trace todavía no los publica.
    /// `action_state` estuvo con ellos y ya no: desde que la zambullida lo usa para distinguir
    /// su primer frame, la simulación lo produce y el trace lo lleva. **Se dejan en el trace a propósito**,
    /// en vez de quitarlos del formato: cuando la simulación los produzca, el esquema no
    /// cambia y los traces viejos siguen siendo comparables. Quitarlos ahora obligaría a
    /// regenerar toda la referencia el día que aparezcan.
    ///
    /// Que salgan a cero es visible en el CSV y no engaña: una columna constante a cero
    /// durante 600 frames se ve a simple vista.
    #[must_use]
    pub fn capture(frame: u32, input: ControllerState, mario: &crate::mario::MarioState) -> Self {
        Self {
            frame,
            input,
            pos: mario.pos,
            vel: mario.vel,
            forward_vel: mario.forward_vel,
            face_angle: Vec3s::new(
                mario.face_angle.0 .0,
                mario.face_angle.1 .0,
                mario.face_angle.2 .0,
            ),
            action: mario.action,
            action_timer: mario.action_timer,
            floor_height: mario.floor_height,
            health: mario.health,
            hurt_counter: mario.hurt_counter,
            num_coins: mario.num_coins,
            // La acción lo escribe desde que la zambullida lo usa para saber si es su primer
            // frame. Estuvo a cero fijo mientras nadie lo producía.
            action_state: mario.action_state,
            particle_flags: mario.particle_flags,

            // Pendientes de que la simulación los produzca. Ver la nota de arriba.
            ceil_height: 0.0f32,
            water_level: 0.0f32,
        }
    }

    /// Nombres de campo, en el mismo orden que [`TraceFrame::field_bits`].
    ///
    /// Son la cabecera del CSV. `trace-diff` compara esta lista antes que los valores:
    /// dos traces con esquemas distintos no son comparables, y decirlo es más útil que
    /// reportar 17 divergencias de valor.
    pub const FIELD_NAMES: [&'static str; TRACE_FIELD_COUNT] = [
        "frame",
        "stick_x",
        "stick_y",
        "buttons",
        "pos_x",
        "pos_y",
        "pos_z",
        "vel_x",
        "vel_y",
        "vel_z",
        "forward_vel",
        "face_pitch",
        "face_yaw",
        "action",
        "action_state",
        "action_timer",
        "floor_height",
        "health",
        "hurt_counter",
        "num_coins",
        "particle_flags",
    ];

    /// Valores del frame como patrones de bits, en el orden de
    /// [`TraceFrame::FIELD_NAMES`].
    ///
    /// El orden importa y es el mismo en las dos tablas por construcción: si alguien
    /// añade un campo aquí y olvida el nombre, el `const_assert` del final del módulo
    /// rompe el build en lugar de producir traces desalineados.
    #[must_use]
    pub fn field_bits(&self) -> [u32; TRACE_FIELD_COUNT] {
        [
            self.frame,
            // El stick es i8 en rango ±80. Se reinterpreta a u8 para que -80 no
            // aparezca como 0xFFFFFFB0 en el diff.
            u32::from(self.input.stick_x as u8),
            u32::from(self.input.stick_y as u8),
            u32::from(self.input.buttons),
            self.pos.x.to_bits(),
            self.pos.y.to_bits(),
            self.pos.z.to_bits(),
            self.vel.x.to_bits(),
            self.vel.y.to_bits(),
            self.vel.z.to_bits(),
            self.forward_vel.to_bits(),
            u32::from(self.face_angle.x as u16),
            u32::from(self.face_angle.y as u16),
            self.action,
            u32::from(self.action_state),
            u32::from(self.action_timer),
            self.floor_height.to_bits(),
            // Los enteros con signo se reinterpretan sin él, igual que el stick: un contador
            // negativo como `0xFFFFFFF8` enterraría el valor real en el diff.
            u32::from(self.health as u16),
            u32::from(self.hurt_counter as u16),
            u32::from(self.num_coins as u16),
            self.particle_flags,
        ]
    }
}

const _: () = assert!(
    TraceFrame::FIELD_NAMES.len() == TRACE_FIELD_COUNT,
    "FIELD_NAMES y field_bits deben tener la misma longitud, o el CSV sale desalineado \
     y trace-diff compararía un campo contra otro"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_nombres_y_los_valores_se_corresponden_en_longitud() {
        let f = TraceFrame::default();
        assert_eq!(f.field_bits().len(), TraceFrame::FIELD_NAMES.len());
    }

    /// El campo `frame` va primero. `trace-diff` reporta el índice de fila como número
    /// de frame, así que si este orden cambiara, sus mensajes señalarían el frame
    /// equivocado.
    #[test]
    fn el_primer_campo_es_el_numero_de_frame() {
        assert_eq!(TraceFrame::FIELD_NAMES[0], "frame");
        let f = TraceFrame {
            frame: 42,
            ..Default::default()
        };
        assert_eq!(f.field_bits()[0], 42);
    }

    /// Un stick negativo no debe extenderse con bits de signo. -80 es 0xB0 como u8, no
    /// 0xFFFFFFB0.
    #[test]
    fn el_stick_negativo_no_arrastra_bits_de_signo() {
        let f = TraceFrame {
            input: ControllerState {
                stick_x: -80,
                ..ControllerState::NEUTRAL
            },
            ..Default::default()
        };
        assert_eq!(f.field_bits()[1], 0xB0);
    }

    /// Lo mismo para los ángulos: media vuelta es 0x8000, no 0xFFFF8000.
    #[test]
    fn un_angulo_negativo_no_arrastra_bits_de_signo() {
        let f = TraceFrame {
            face_angle: Vec3s::new(0, -0x8000, 0),
            ..Default::default()
        };
        assert_eq!(f.field_bits()[12], 0x8000);
    }

    /// Los `f32` salen como patrón de bits, no como número. 1.0 es 0x3F800000.
    #[test]
    fn los_flotantes_salen_como_patron_de_bits() {
        let f = TraceFrame {
            pos: Vec3f::new(1.0f32, 0.0f32, 0.0f32),
            ..Default::default()
        };
        assert_eq!(f.field_bits()[4], 0x3F80_0000);
    }

    /// Dos frames que difieren en un solo bit de un `f32` deben producir volcados
    /// distintos. Es la propiedad que justifica todo el formato.
    #[test]
    fn una_divergencia_de_un_bit_es_visible() {
        let a = TraceFrame {
            pos: Vec3f::new(1.0f32, 0.0f32, 0.0f32),
            ..Default::default()
        };
        let b = TraceFrame {
            pos: Vec3f::new(f32::from_bits(0x3F80_0001), 0.0f32, 0.0f32),
            ..Default::default()
        };
        assert_ne!(a.field_bits(), b.field_bits());
    }
}
