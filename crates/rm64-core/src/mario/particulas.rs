//! Qué partículas pide Mario, y cómo se convierten en objetos.
//!
//! # Un conjunto de banderas, no una llamada a «crear partícula»
//!
//! La referencia no crea la partícula donde la pide. Marca un bit en `m->particleFlags` y sigue;
//! al terminar la acción, `bhv_mario_update` recoge el conjunto entero y recorre una tabla
//! (`sParticleTypes`, `game/object_list_processor.c:198`) creando un objeto por cada bit puesto.
//!
//! La indirección no es gratuita ni decorativa: **una partícula pedida por tres sitios en el
//! mismo frame se crea una sola vez**. Con llamadas directas habría tres. Y como el conjunto se
//! vacía al principio de cada frame —en el mismo sitio donde se vacían las banderas de entrada—,
//! nada se arrastra de un frame al siguiente.
//!
//! # Por qué las de agua llegan primero
//!
//! Son las que el motor puede pedir hoy: el nado existe y la zambullida también. Las de tierra
//! —polvo, chispas, nieve, hojas— dependen del sonido del terreno y de acciones que todavía no
//! están, así que sus bits se definen pero nadie los marca. Los valores son los de la referencia
//! para que el hueco no se lo quede otra cosa.

/// Los bits de `particleFlags`, con los valores de `include/sm64.h:91`.
///
/// Se definen los veinte aunque el motor solo marque los de agua: son un mapa de bits de la
/// referencia y dejar huecos libres invita a que alguien les asigne otra cosa.
pub mod flags {
    /// Polvo al aterrizar o frenar.
    pub const DUST: u32 = 1 << 0;
    /// Estrellas verticales de un golpe.
    pub const VERTICAL_STAR: u32 = 1 << 1;
    /// Sin nombre en la referencia.
    pub const UNK_2: u32 = 1 << 2;
    /// Destellos.
    pub const SPARKLES: u32 = 1 << 3;
    /// Estrellas horizontales de un golpe.
    pub const HORIZONTAL_STAR: u32 = 1 << 4;
    /// Burbujas de respiración bajo el agua.
    pub const BUBBLE: u32 = 1 << 5;
    /// La salpicadura de entrar al agua.
    pub const WATER_SPLASH: u32 = 1 << 6;
    /// El anillo de ondas alrededor de Mario quieto en el agua.
    pub const IDLE_WATER_WAVE: u32 = 1 << 7;
    /// Ondas al andar por agua poco profunda.
    pub const SHALLOW_WATER_WAVE: u32 = 1 << 8;
    /// Las burbujas que suelta la zambullida mientras dura.
    pub const PLUNGE_BUBBLE: u32 = 1 << 9;
    /// La estela que deja Mario nadando.
    pub const WAVE_TRAIL: u32 = 1 << 10;
    /// Fuego.
    pub const FIRE: u32 = 1 << 11;
    /// Salpicadura en agua poco profunda.
    pub const SHALLOW_WATER_SPLASH: u32 = 1 << 12;
    /// Hojas.
    pub const LEAF: u32 = 1 << 13;
    /// Nieve.
    pub const SNOW: u32 = 1 << 14;
    /// Tierra.
    pub const DIRT: u32 = 1 << 15;
    /// Círculo de neblina.
    pub const MIST_CIRCLE: u32 = 1 << 16;
    /// Vaho al respirar en el frío.
    pub const BREATH: u32 = 1 << 17;
    /// Triángulos.
    pub const TRIANGLE: u32 = 1 << 18;
    /// Sin nombre en la referencia.
    pub const UNK_19: u32 = 1 << 19;

    /// Las siete que tienen que ver con el agua.
    ///
    /// Existe para poder preguntar «¿pidió algo de agua este frame?» sin escribir la unión a
    /// mano cada vez, que es como se olvida una.
    pub const AGUA: u32 = BUBBLE
        | WATER_SPLASH
        | IDLE_WATER_WAVE
        | SHALLOW_WATER_WAVE
        | PLUNGE_BUBBLE
        | WAVE_TRAIL
        | SHALLOW_WATER_SPLASH;
}

/// Profundidad a partir de la cual Mario suelta burbujas al respirar.
///
/// Ciento sesenta unidades bajo la superficie. Es un tercer umbral, distinto de los dos del agua
/// —diez para «mojado», cien para «nadando»—, y los tres son de la referencia.
pub const BUBBLE_DEPTH: f32 = 160.0;

/// Cabeceo por debajo del cual Mario suelta burbujas aunque no esté hondo.
///
/// Mirando lo bastante hacia abajo, la cabeza queda más honda que el punto que se mide, así que
/// la referencia añade esta segunda vía.
pub const BUBBLE_PITCH: i16 = -0x800;

/// Altura sobre la superficie por debajo de la cual el metálico levanta ondas.
///
/// Ciento cincuenta unidades, y **contadas al revés que las demás**: la condición es
/// `pos.y >= water_level - 150`, o sea que las ondas salen cuando está *cerca* de la superficie,
/// no cuando está hondo.
pub const METAL_WAVE_DEPTH: f32 = 150.0;

/// Si Mario, sumergido, debería estar soltando burbujas.
///
/// Equivalente a la condición de `game/mario.c:1443`. Las dos vías son alternativas: o está a
/// más de [`BUBBLE_DEPTH`] de profundidad, o mira hacia abajo más de [`BUBBLE_PITCH`].
#[must_use]
pub fn suelta_burbujas(pos_y: f32, water_level: f32, pitch: i16) -> bool {
    pos_y < water_level - BUBBLE_DEPTH || pitch < BUBBLE_PITCH
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Los valores son los de `include/sm64.h`.**
    ///
    /// Comprobados uno a uno contra la cabecera. Un bit desplazado no rompe nada visible: pide
    /// la partícula equivocada, que es de las cosas que nadie mira dos veces.
    #[test]
    fn los_bits_son_los_de_la_referencia() {
        assert_eq!(flags::DUST, 0x0000_0001);
        assert_eq!(flags::BUBBLE, 0x0000_0020);
        assert_eq!(flags::WATER_SPLASH, 0x0000_0040);
        assert_eq!(flags::IDLE_WATER_WAVE, 0x0000_0080);
        assert_eq!(flags::SHALLOW_WATER_WAVE, 0x0000_0100);
        assert_eq!(flags::PLUNGE_BUBBLE, 0x0000_0200);
        assert_eq!(flags::WAVE_TRAIL, 0x0000_0400);
        assert_eq!(flags::SHALLOW_WATER_SPLASH, 0x0000_1000);
        assert_eq!(flags::TRIANGLE, 0x0004_0000);
    }

    /// **Las siete de agua están todas en el conjunto, y ninguna de tierra.**
    #[test]
    fn el_conjunto_de_agua_es_exacto() {
        assert_eq!(flags::AGUA.count_ones(), 7);
        assert_eq!(flags::AGUA & flags::DUST, 0);
        assert_eq!(flags::AGUA & flags::SNOW, 0);
        assert_eq!(flags::AGUA & flags::FIRE, 0);
        assert_ne!(flags::AGUA & flags::PLUNGE_BUBBLE, 0);
    }

    /// **Las burbujas salen por profundidad o por cabeceo, no solo por profundidad.**
    ///
    /// Mirando hacia abajo la cabeza queda más honda que el punto que se mide, y la referencia
    /// lo compensa con la segunda vía. Sin ella, nadar hacia el fondo cerca de la superficie no
    /// soltaría ninguna.
    #[test]
    fn las_burbujas_tienen_dos_vias() {
        // Hondo y mirando al frente: sí.
        assert!(suelta_burbujas(-200.0, 0.0, 0));
        // Poco hondo y mirando al frente: no.
        assert!(!suelta_burbujas(-50.0, 0.0, 0));
        // Poco hondo pero mirando hacia abajo: sí.
        assert!(suelta_burbujas(-50.0, 0.0, -0x900));
        // Justo en el umbral de cabeceo: no, la comparación es estricta.
        assert!(!suelta_burbujas(-50.0, 0.0, BUBBLE_PITCH));
    }
}
