//! Reloj de animación: qué frame toca y cuándo termina.
//!
//! Reimplementación de `set_mario_animation`, `is_anim_at_end` y compañía (`game/mario.c`)
//! más `geo_update_animation_frame` (`engine/graph_node.c`). Ver ADR-002.
//!
//! # Esto NO dibuja nada
//!
//! Una animación de la referencia tiene dos mitades muy distintas:
//!
//! - **Metadatos**: banderas y frames de inicio, bucle y fin. Cinco enteros. Es lo único que
//!   mira la lógica del juego, y de lo que dependen media docena de transiciones de acción.
//! - **Datos de pose**: las tablas de ángulos por hueso y por frame. Miles de valores. Solo
//!   hacen falta para dibujar.
//!
//! Aquí vive solo lo primero. Es lo que permite que las acciones sepan cuándo terminan sin
//! arrastrar el peso de los datos de pose ni un sistema de render.
//!
//! # El frame empieza en menos uno
//!
//! Al fijar una animación, el frame se pone en `start_frame - 1`, no en `start_frame`. No es
//! un error de índice: el reloj avanza **antes** de que nadie lea el frame, así que el primer
//! valor que se ve es `start_frame`. Corregirlo a `start_frame` se saltaría el primer frame
//! de todas las animaciones del juego.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Banderas de una animación. Valores de `include/types.h:80-87`.
pub mod flags {
    /// No da la vuelta al llegar al final: se queda en el último frame.
    pub const NOLOOP: i16 = 1 << 0;
    /// Se reproduce hacia atrás.
    pub const BACKWARD: i16 = 1 << 1;
    /// **Congelada**: no avanza sola.
    ///
    /// La referencia la llama `ANIM_FLAG_2` sin más. Lo que hace es cortocircuitar el
    /// avance, así que la animación se queda en su frame de inicio hasta que alguien la
    /// mueva a mano.
    pub const FROZEN: i16 = 1 << 2;
    /// Aplica la traslación horizontal de la animación al movimiento.
    pub const HOR_TRANS: i16 = 1 << 3;
    /// Aplica la traslación vertical.
    pub const VERT_TRANS: i16 = 1 << 4;
}

/// Lo que la lógica del juego necesita saber de una animación.
///
/// Definido en `rm64-assets` porque es vocabulario de datos: la tabla se extrae de la
/// referencia y vive del lado de los assets, mientras que el reloj que la consume vive
/// aquí. Una sola definición, como con el `DrawList`.
pub use rm64_assets::anim::{anim_metadata, AnimMetadata, ANIM_METADATA_COUNT};

/// Identificadores de animación, verificados contra `include/mario_animation_ids.h`.
///
/// Son la posición en el `enum` de la referencia, que no asigna valores explícitos. Solo
/// están los que usan las acciones ya implementadas; el resto se añade al implementarlas.
pub mod ids {
    /// Caerse de espaldas. `0x01`.
    pub const FALL_OVER_BACKWARDS: u16 = 0x01;
    /// Despedido hacia atrás por el aire.
    pub const BACKWARD_AIR_KB: u16 = 0x02;
    /// Derrapar por el suelo. `0x0F`.
    pub const SKID_ON_GROUND: u16 = 0x0F;
    /// Terminar de derrapar. `0x10`.
    pub const STOP_SKID: u16 = 0x10;
    /// Aterrizar de bruces. `0x2C`.
    pub const LAND_ON_STOMACH: u16 = 0x2C;
    /// Lanzar y recoger la llave de Bowser. La celebración de salir de su curso.
    pub const THROW_CATCH_KEY: u16 = 0x31;
    /// Quitarse la gorra y volver a ponérsela. La celebración normal de salida.
    pub const TAKE_CAP_OFF_THEN_ON: u16 = 0x37;
    /// Aterrizar de un salto doble. `0x4B`.
    pub const LAND_FROM_DOUBLE_JUMP: u16 = 0x4B;
    /// Salto simple. La usan la tubería y la salida lanzada.
    pub const SINGLE_JUMP: u16 = 0x4D;
    /// Aterrizar de un salto simple. `0x4E`.
    pub const LAND_FROM_SINGLE_JUMP: u16 = 0x4E;
    /// Girando hacia adelante. La aparición con giro.
    pub const FORWARD_SPINNING: u16 = 0x6F;
    /// Caminar.
    pub const WALKING: u16 = 0x48;
    /// Abrir una puerta con llave.
    pub const UNLOCK_DOOR: u16 = 0x61;
    /// Invocar la estrella que abre una puerta.
    pub const SUMMON_STAR: u16 = 0x9C;
    /// Devolver la estrella a la puerta.
    pub const RETURN_STAR_APPROACH_DOOR: u16 = 0x9D;
    /// Cruzar una puerta tirando de ella.
    pub const PULL_DOOR_WALK_IN: u16 = 0x5F;
    /// Cruzar una puerta empujándola.
    pub const PUSH_DOOR_WALK_IN: u16 = 0x60;
    /// Flotar quieto en el agua. Se lee con ella tras un baile de estrella acuático.
    pub const WATER_IDLE: u16 = 0xB2;
    /// Cámara en primera persona: la postura quieta de las escenas de puerta y teletransporte.
    pub const FIRST_PERSON: u16 = 0xC2;
    /// Caída genérica. `0x56`.
    pub const GENERAL_FALL: u16 = 0x56;
    /// Aterrizaje genérico. `0x57`.
    pub const GENERAL_LAND: u16 = 0x57;
    /// Buscarse la gorra que no está. La celebración de salir sin ella.
    pub const MISSING_CAP: u16 = 0x5E;
    /// Retroceso flojo hacia atrás. `0x74`.
    pub const SOFT_BACK_KB: u16 = 0x74;
    /// Retroceso flojo hacia adelante. `0x75`.
    pub const SOFT_FRONT_KB: u16 = 0x75;
    /// Retroceso hacia atrás. `0x7B`.
    pub const BACKWARD_KB: u16 = 0x7B;
    /// Retroceso hacia adelante. `0x7C`.
    pub const FORWARD_KB: u16 = 0x7C;
    /// Zambullida. `0x88`.
    pub const DIVE: u16 = 0x88;
    /// Deslizarse tras zambullirse. `0x89`.
    pub const SLIDE_DIVE: u16 = 0x89;
    /// Golpe contra el suelo. `0x8A`.
    pub const GROUND_BONK: u16 = 0x8A;
    /// Patada deslizante. `0x8C`.
    pub const SLIDE_KICK: u16 = 0x8C;
    /// Deslizarse. `0x91`.
    pub const SLIDE: u16 = 0x91;
    /// Empezar a agacharse. `0x97`.
    pub const START_CROUCHING: u16 = 0x97;
    /// Darse la vuelta, primera parte. `0xBC`.
    pub const TURNING_PART1: u16 = 0xBC;
    /// Darse la vuelta, segunda parte. `0xBD`.
    pub const TURNING_PART2: u16 = 0xBD;
    /// Aterrizar de un salto lateral. `0xBE`.
    pub const SLIDEFLIP_LAND: u16 = 0xBE;
    /// Aterrizar de un salto triple. `0xC0`.
    pub const TRIPLE_JUMP_LAND: u16 = 0xC0;
    /// Reposo, cabeza a la izquierda. `0xC3`.
    pub const IDLE_HEAD_LEFT: u16 = 0xC3;
}

/// Si la animación está congelada.
#[must_use]
const fn is_frozen(m: &AnimMetadata) -> bool {
    m.flags & flags::FROZEN != 0
}

/// Si se reproduce hacia atrás.
#[must_use]
const fn is_backward(m: &AnimMetadata) -> bool {
    m.flags & flags::BACKWARD != 0
}

/// Si se queda clavada al terminar en vez de repetir.
#[must_use]
const fn no_loop(m: &AnimMetadata) -> bool {
    m.flags & flags::NOLOOP != 0
}

/// Parte entera de un valor en coma fija 16.16.
#[must_use]
const fn high_s16(v: i32) -> i16 {
    (v >> 16) as i16
}

/// Sustituye la parte entera de un valor en coma fija 16.16, conservando la fraccionaria.
#[must_use]
const fn with_high_s16(v: i32, hi: i16) -> i32 {
    ((hi as i32) << 16) | (v & 0xFFFF)
}

/// Estado del reloj de animación.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AnimState {
    /// Identificador de la animación actual, si hay alguna.
    pub id: Option<u16>,
    /// Metadatos de la animación actual.
    pub meta: AnimMetadata,
    /// Frame actual.
    pub frame: i16,
    /// Frame en coma fija 16.16, para las animaciones que van a velocidad variable.
    pub accel_assist: i32,
    /// Velocidad en coma fija 16.16. Cero significa un frame por frame de juego.
    pub accel: i32,
    /// Si el reloj ya avanzó en este frame de juego.
    ///
    /// La referencia lo resuelve comparando un sello de tiempo contra el contador del área,
    /// porque **dos sitios distintos piden el avance en el mismo frame** —la lógica de Mario
    /// y el render— y sin la guarda la animación iría al doble de velocidad.
    pub advanced_this_frame: bool,
}

impl AnimState {
    /// Fija la animación. Devuelve el frame actual.
    ///
    /// Equivalente a `set_mario_animation`.
    ///
    /// **Si ya era la animación en curso no reinicia nada.** Por eso las acciones pueden
    /// llamarla cada frame sin cortar el movimiento — y por eso cambiar de animación y
    /// volver sí lo reinicia.
    pub fn set(&mut self, id: u16, meta: AnimMetadata) -> i16 {
        if self.id != Some(id) {
            self.id = Some(id);
            self.meta = meta;
            self.accel = 0;

            self.frame = if is_frozen(&meta) {
                meta.start_frame
            } else if is_backward(&meta) {
                // Hacia atrás empieza uno por encima, porque el avance resta.
                meta.start_frame + 1
            } else {
                // Uno por debajo: el avance suma antes de que nadie lea el frame.
                meta.start_frame - 1
            };
            self.accel_assist = (self.frame as i32) << 16;
        }

        self.frame
    }

    /// Fija la animación a una velocidad distinta de uno. Devuelve el frame actual.
    ///
    /// Equivalente a `set_mario_anim_with_accel`. La velocidad va en coma fija 16.16, así
    /// que `0x10000` es la velocidad normal.
    ///
    /// **La velocidad se guarda aunque la animación no cambie.** Es lo que permite acelerar
    /// la animación de caminar según la velocidad de Mario sin reiniciarla cada frame.
    pub fn set_with_accel(&mut self, id: u16, meta: AnimMetadata, accel: i32) -> i16 {
        if self.id != Some(id) {
            self.id = Some(id);
            self.meta = meta;

            let base = (meta.start_frame as i32) << 16;
            self.accel_assist = if is_frozen(&meta) {
                base
            } else if is_backward(&meta) {
                base + accel
            } else {
                base - accel
            };
            self.frame = high_s16(self.accel_assist);
        }

        self.accel = accel;
        self.frame
    }

    /// Coloca el reloj para que el siguiente avance deje la animación en `frame`.
    ///
    /// Equivalente a `set_anim_to_frame`. Nótese que **no** pone el frame pedido: pone el
    /// anterior, porque el avance viene después.
    pub fn set_to_frame(&mut self, frame: i16) {
        if self.accel != 0 {
            let base = (frame as i32) << 16;
            self.accel_assist = if is_backward(&self.meta) {
                base + self.accel
            } else {
                base - self.accel
            };
        } else if is_backward(&self.meta) {
            self.frame = frame + 1;
        } else {
            self.frame = frame - 1;
        }
    }

    /// Avanza el reloj un frame de juego.
    ///
    /// Equivalente a `geo_update_animation_frame`.
    ///
    /// No hace nada si ya se avanzó en este frame o si la animación está congelada. Al
    /// llegar al final, una animación normal vuelve a su inicio de bucle y una marcada sin
    /// bucle se queda clavada en el último frame.
    pub fn advance(&mut self) {
        if self.advanced_this_frame || is_frozen(&self.meta) {
            return;
        }
        self.advanced_this_frame = true;

        let mut result = if is_backward(&self.meta) {
            if self.accel != 0 {
                self.accel_assist - self.accel
            } else {
                (self.frame as i32 - 1) << 16
            }
        } else if self.accel != 0 {
            self.accel_assist + self.accel
        } else {
            (self.frame as i32 + 1) << 16
        };

        if is_backward(&self.meta) {
            if high_s16(result) < self.meta.loop_start {
                let destino = if no_loop(&self.meta) {
                    self.meta.loop_start
                } else {
                    self.meta.loop_end - 1
                };
                result = with_high_s16(result, destino);
            }
        } else if high_s16(result) >= self.meta.loop_end {
            let destino = if no_loop(&self.meta) {
                self.meta.loop_end - 1
            } else {
                self.meta.loop_start
            };
            result = with_high_s16(result, destino);
        }

        self.accel_assist = result;
        self.frame = high_s16(result);
    }

    /// Abre el reloj para que pueda volver a avanzar. Se llama una vez por frame de juego.
    pub fn begin_frame(&mut self) {
        self.advanced_this_frame = false;
    }

    /// Si la animación está en su último frame.
    ///
    /// Equivalente a `is_anim_at_end`. La comparación es `frame + 1 == loop_end`, es decir,
    /// **el último frame válido**, no uno pasado el final.
    #[must_use]
    pub const fn is_at_end(&self) -> bool {
        self.frame + 1 == self.meta.loop_end
    }

    /// Si a la animación le quedan dos frames o menos.
    ///
    /// Equivalente a `is_anim_past_end`. Se adelanta a [`AnimState::is_at_end`] en dos
    /// frames, y las dos se usan en sitios distintos: no son intercambiables.
    #[must_use]
    pub const fn is_past_end(&self) -> bool {
        self.frame >= self.meta.loop_end - 2
    }

    /// Si la animación acaba de pasar por un frame concreto.
    ///
    /// Equivalente a `is_anim_past_frame`. Con velocidad variable un frame puede saltarse,
    /// así que la comprobación mira si el frame pedido cae **dentro del salto** que se acaba
    /// de dar, no si coincide exactamente.
    #[must_use]
    pub fn is_past_frame(&self, frame: i16) -> bool {
        let objetivo = (frame as i32) << 16;

        if self.accel != 0 {
            if is_backward(&self.meta) {
                self.accel_assist > objetivo && objetivo >= self.accel_assist - self.accel
            } else {
                self.accel_assist < objetivo && objetivo <= self.accel_assist + self.accel
            }
        } else if is_backward(&self.meta) {
            self.frame == frame + 1
        } else {
            self.frame + 1 == frame
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Animación normal de `n` frames.
    fn anim(n: i16) -> AnimMetadata {
        AnimMetadata {
            flags: 0,
            y_trans_divisor: 0,
            start_frame: 0,
            loop_start: 0,
            loop_end: n,
        }
    }

    /// **Fijar una animación la deja en menos uno, no en cero.**
    ///
    /// El reloj avanza antes de que nadie lea el frame, así que el primer valor visible es
    /// el de inicio. Ponerla directamente en el frame de inicio se saltaría el primero de
    /// todas las animaciones del juego.
    #[test]
    fn la_animacion_empieza_un_frame_antes() {
        let mut a = AnimState::default();
        assert_eq!(a.set(0, anim(10)), -1);

        a.advance();
        assert_eq!(a.frame, 0, "el primer frame visible es el de inicio");
    }

    /// Volver a fijar la misma animación no la reinicia.
    ///
    /// Es lo que permite a las acciones llamarla cada frame sin cortar el movimiento.
    #[test]
    fn refijar_la_misma_animacion_no_la_reinicia() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        for _ in 0..3 {
            a.begin_frame();
            a.advance();
        }
        assert_eq!(a.frame, 2);

        a.set(0, anim(10));
        assert_eq!(a.frame, 2, "no debería haberse reiniciado");

        // Pero cambiar a otra sí.
        a.set(1, anim(10));
        assert_eq!(a.frame, -1);
    }

    /// **El reloj avanza una sola vez por frame de juego.**
    ///
    /// Dos sitios distintos piden el avance —la lógica y el render— y sin la guarda la
    /// animación iría al doble de velocidad.
    #[test]
    fn el_reloj_avanza_una_sola_vez_por_frame() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        a.begin_frame();
        a.advance();
        a.advance();
        a.advance();

        assert_eq!(a.frame, 0, "tres llamadas, un solo avance");

        a.begin_frame();
        a.advance();
        assert_eq!(a.frame, 1);
    }

    /// Una animación normal vuelve al principio del bucle.
    #[test]
    fn una_animacion_normal_vuelve_al_principio() {
        let mut a = AnimState::default();
        a.set(0, anim(3));

        let mut vistos = [0i16; 7];
        for v in &mut vistos {
            a.begin_frame();
            a.advance();
            *v = a.frame;
        }

        assert_eq!(vistos, [0, 1, 2, 0, 1, 2, 0]);
    }

    /// **Una animación sin bucle se queda clavada en el último frame.**
    #[test]
    fn una_animacion_sin_bucle_se_queda_en_el_ultimo() {
        let mut meta = anim(3);
        meta.flags |= flags::NOLOOP;

        let mut a = AnimState::default();
        a.set(0, meta);

        for _ in 0..10 {
            a.begin_frame();
            a.advance();
        }

        assert_eq!(a.frame, 2, "debería quedarse en el último frame");
        assert!(a.is_at_end());
    }

    /// **Una animación congelada no avanza sola.**
    #[test]
    fn una_animacion_congelada_no_avanza() {
        let mut meta = anim(10);
        meta.flags |= flags::FROZEN;
        meta.start_frame = 4;

        let mut a = AnimState::default();
        assert_eq!(a.set(0, meta), 4, "y empieza en su frame, no uno antes");

        for _ in 0..5 {
            a.begin_frame();
            a.advance();
        }
        assert_eq!(a.frame, 4);
    }

    /// Hacia atrás cuenta al revés y vuelve al final.
    #[test]
    fn hacia_atras_cuenta_al_reves() {
        let mut meta = anim(4);
        meta.flags |= flags::BACKWARD;
        meta.start_frame = 3;

        let mut a = AnimState::default();
        assert_eq!(a.set(0, meta), 4, "empieza uno por encima");

        let mut vistos = [0i16; 6];
        for v in &mut vistos {
            a.begin_frame();
            a.advance();
            *v = a.frame;
        }

        assert_eq!(vistos, [3, 2, 1, 0, 3, 2]);
    }

    /// **Estar al final y estar por terminar no son lo mismo.**
    ///
    /// La segunda se adelanta dos frames a la primera, y las dos se usan en sitios
    /// distintos.
    #[test]
    fn estar_al_final_y_estar_por_terminar_no_coinciden() {
        let mut a = AnimState::default();
        a.set(0, anim(5));

        let mut al_final = [false; 5];
        let mut por_terminar = [false; 5];
        for i in 0..5 {
            a.begin_frame();
            a.advance();
            al_final[i] = a.is_at_end();
            por_terminar[i] = a.is_past_end();
        }

        // Frames 0..4; el final es el 4.
        assert_eq!(al_final, [false, false, false, false, true]);
        assert_eq!(
            por_terminar,
            [false, false, false, true, true],
            "por terminar se adelanta"
        );
    }

    /// A velocidad normal, pasar por un frame es coincidir con el siguiente.
    #[test]
    fn pasar_por_un_frame_a_velocidad_normal() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        a.begin_frame();
        a.advance(); // frame 0
        assert!(a.is_past_frame(1), "está a punto de pasar al 1");
        assert!(!a.is_past_frame(5));
    }

    /// **Con velocidad variable un frame puede saltarse, y aun así cuenta como pasado.**
    ///
    /// Es lo que evita que una animación acelerada se salte un disparo por caer entre dos
    /// frames.
    #[test]
    fn con_velocidad_variable_un_frame_saltado_cuenta_como_pasado() {
        let mut a = AnimState::default();
        // Velocidad triple: avanza tres frames de golpe.
        a.set_with_accel(0, anim(20), 3 << 16);

        a.begin_frame();
        a.advance();

        // Cayó más allá del frame 1 sin posarse en él, pero cuenta.
        assert!(
            a.is_past_frame(1) || a.is_past_frame(2) || a.is_past_frame(3),
            "algún frame del salto debería contar como pasado, frame={}",
            a.frame
        );
    }

    /// La velocidad se guarda aunque la animación no cambie.
    ///
    /// Es lo que permite acelerar la animación de caminar según la velocidad de Mario sin
    /// reiniciarla cada frame.
    #[test]
    fn la_velocidad_se_actualiza_sin_reiniciar() {
        let mut a = AnimState::default();
        a.set_with_accel(0, anim(20), 1 << 16);

        a.begin_frame();
        a.advance();
        let antes = a.frame;

        a.set_with_accel(0, anim(20), 4 << 16);
        assert_eq!(a.frame, antes, "no debería reiniciarse");
        assert_eq!(a.accel, 4 << 16, "pero sí cambiar de velocidad");
    }

    /// Colocar el reloj en un frame lo deja en el anterior, porque el avance viene después.
    #[test]
    fn colocar_el_reloj_deja_el_frame_anterior() {
        let mut a = AnimState::default();
        a.set(0, anim(20));

        a.set_to_frame(7);
        assert_eq!(a.frame, 6);

        a.begin_frame();
        a.advance();
        assert_eq!(a.frame, 7, "y el avance lo deja donde se pidió");
    }

    /// **La tabla extraída está completa y alineada.**
    ///
    /// El extractor cruza los ficheros de la referencia con el `enum` por orden. Si el orden
    /// se desalineara, cada animación tendría los metadatos de otra y las acciones
    /// terminarían en el frame equivocado — un fallo que se manifiesta como transiciones a
    /// destiempo, muy lejos de su causa.
    ///
    /// Los valores son los de `assets/anims/anim_00.inc.c` y `anim_8C.inc.c`, comprobados a
    /// mano contra el fichero.
    #[test]
    fn la_tabla_de_animaciones_esta_alineada() {
        assert_eq!(ANIM_METADATA_COUNT, 209, "deberían extraerse las 209");

        // La primera: `anim_00`, 34 frames.
        let primera = anim_metadata(0).expect("la 0 debería existir");
        assert_eq!(primera.loop_end, 0x22);
        assert_eq!(primera.y_trans_divisor, 189);

        // La patada deslizante: `anim_8C`, 8 frames. Si el orden se desplazara aunque fuera
        // una posición, este valor cambiaría.
        let patada = anim_metadata(ids::SLIDE_KICK).expect("debería existir");
        assert_eq!(patada.loop_end, 0x08);
    }

    /// Un identificador fuera de rango no entra en pánico.
    #[test]
    fn un_identificador_desconocido_no_entra_en_panico() {
        assert!(anim_metadata(60_000).is_none());
    }

    /// Todas las animaciones que usan las acciones implementadas están en la tabla.
    ///
    /// Una que faltara dejaría su acción sin poder terminar, en silencio.
    #[test]
    fn las_animaciones_que_usan_las_acciones_existen() {
        let usadas = [
            ids::FALL_OVER_BACKWARDS,
            ids::LAND_ON_STOMACH,
            ids::LAND_FROM_DOUBLE_JUMP,
            ids::LAND_FROM_SINGLE_JUMP,
            ids::GENERAL_LAND,
            ids::SOFT_BACK_KB,
            ids::SOFT_FRONT_KB,
            ids::BACKWARD_KB,
            ids::FORWARD_KB,
            ids::GROUND_BONK,
            ids::SLIDE,
            ids::SLIDE_DIVE,
            ids::SLIDEFLIP_LAND,
            ids::TRIPLE_JUMP_LAND,
        ];

        for id in usadas {
            let m = anim_metadata(id);
            assert!(m.is_some(), "falta la animación {id:#04x}");
            assert!(
                m.expect("recién comprobada").loop_end > 0,
                "la animación {id:#04x} no tiene frames"
            );
        }
    }

    /// Las banderas son las de la referencia.
    #[test]
    fn las_banderas_son_las_de_la_referencia() {
        assert_eq!(flags::NOLOOP, 0x01);
        assert_eq!(flags::BACKWARD, 0x02);
        assert_eq!(flags::FROZEN, 0x04);
        assert_eq!(flags::HOR_TRANS, 0x08);
        assert_eq!(flags::VERT_TRANS, 0x10);
    }

    /// La coma fija conserva la parte fraccionaria al recolocar la entera.
    ///
    /// Si `with_high_s16` la borrara, una animación acelerada perdería su desfase cada vez
    /// que diera la vuelta al bucle y se desincronizaría poco a poco.
    #[test]
    fn la_coma_fija_conserva_la_parte_fraccionaria() {
        let v = (5 << 16) | 0x1234;
        let r = with_high_s16(v, 2);

        assert_eq!(high_s16(r), 2);
        assert_eq!(r & 0xFFFF, 0x1234);
    }
}
