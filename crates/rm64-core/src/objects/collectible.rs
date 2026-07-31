//! Monedas y estrellas: los dos primeros comportamientos con lógica propia.
//!
//! Reimplementación de `bhv_yellow_coin_*` (`game/behaviors/coin.inc.c`) e `interact_coin` /
//! `interact_star_or_key` (`game/interaction.c`). Ver ADR-002.
//!
//! # El comportamiento no recoge nada
//!
//! Es lo que más sorprende al leer la referencia. El bucle de una moneda **solo avanza su
//! animación**; recogerla ocurre en el código de interacción de Mario, que es otro fichero.
//! Lo mismo con la estrella.
//!
//! El objeto se limita a existir con su caja de colisión puesta. Quien decide que hubo
//! contacto, y qué pasa entonces, es Mario.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::behavior::{Hitbox, NativeHook, ObjectList};

/// Valor de una moneda según su color.
///
/// Todas comparten caja: lo único que cambia es cuánto valen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoinKind {
    /// Amarilla: una moneda.
    Yellow,
    /// Roja: dos.
    Red,
    /// Azul: cinco.
    Blue,
}

impl CoinKind {
    /// Cuántas monedas vale.
    ///
    /// Valores de sus respectivos scripts: la amarilla y la roja de sus cajas, la azul de
    /// `bhvHiddenBlueCoin`.
    #[must_use]
    pub const fn value(self) -> i16 {
        match self {
            Self::Yellow => 1,
            Self::Red => 2,
            Self::Blue => 5,
        }
    }
}

/// Radio de la caja de cualquier moneda.
pub const COIN_RADIUS: f32 = 100.0;
/// Altura de la caja de cualquier moneda.
pub const COIN_HEIGHT: f32 = 64.0;
/// Caja de colisión de una moneda.
pub const COIN_HITBOX: Hitbox = Hitbox {
    radius: COIN_RADIUS,
    height: COIN_HEIGHT,
    wall_radius: 0.0,
    downwards_offset: 0.0,
};

/// Cuánta salud devuelve cada moneda recogida.
///
/// El contador de curación sube **cuatro veces** el valor de la moneda, igual que el de daño
/// sube cuatro veces el daño. Una moneda azul cura tanto como cinco amarillas.
pub const HEAL_PER_COIN: i16 = 4;

/// Cuántas monedas hacen falta para que aparezca la estrella.
pub const COINS_FOR_STAR: i16 = 100;
/// Índice de la estrella de las 100 monedas. `include/object_constants.h:131`.
pub const STAR_INDEX_100_COINS: usize = 6;

/// Altura sobre el suelo a partir de la cual una moneda pierde su sombra.
///
/// Una moneda flotando muy arriba dibujaría una sombra en un suelo que no toca, y quedaría
/// peor que sin ella.
pub const COIN_NO_SHADOW_HEIGHT: f32 = 500.0;

/// Qué pasa al recoger una moneda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoinPickup {
    /// Monedas que se suman al contador.
    pub coins: i16,
    /// Cuánto sube el contador de curación.
    pub heal: i16,
    /// Si este es el momento exacto en que aparece la estrella de las cien.
    pub spawns_star: bool,
}

/// Recoge una moneda.
///
/// Equivalente a `interact_coin`.
///
/// # La estrella de las cien salta en el cruce exacto
///
/// La condición compara el contador **antes y después** de sumar: salta solo en el frame en
/// que se pasa de noventa y tantas a cien o más. Comprobar únicamente `>= 100` haría que la
/// estrella reapareciera con cada moneda a partir de ahí.
///
/// Y solo en los cursos principales: en el castillo y los niveles secretos no hay estrella
/// de monedas por muchas que se junten.
#[must_use]
pub fn interact_coin(coins_before: i16, kind: CoinKind, main_course: bool) -> CoinPickup {
    let valor = kind.value();
    let despues = coins_before + valor;

    CoinPickup {
        coins: valor,
        heal: HEAL_PER_COIN * valor,
        spawns_star: main_course && coins_before < COINS_FOR_STAR && despues >= COINS_FOR_STAR,
    }
}

/// Identificadores de las acciones de recoger estrella, verificados contra `include/sm64.h`.
pub mod star_actions {
    /// Baile de estrella con salida del nivel. `include/sm64.h:339`.
    pub const DANCE_EXIT: u32 = 0x0000_1302;
    /// Baile de estrella en el agua. `include/sm64.h:340`.
    pub const DANCE_WATER: u32 = 0x0000_1303;
    /// Caer tras coger una estrella en el aire. `include/sm64.h:341`.
    pub const FALL_AFTER_GRAB: u32 = 0x0000_1904;
    /// Baile de estrella sin salir del nivel. `include/sm64.h:344`.
    pub const DANCE_NO_EXIT: u32 = 0x0000_1307;
    /// Escena de la estrella gigante. `include/sm64.h:346`.
    pub const JUMBO_CUTSCENE: u32 = 0x0000_1909;
}

/// Lo que hace falta saber para recoger una estrella.
#[derive(Clone, Copy, Debug, Default)]
pub struct StarGrabContext {
    /// Acción actual de Mario.
    pub action: u32,
    /// Salud de Mario.
    pub health: i16,
    /// Si la estrella no saca del nivel.
    pub no_exit: bool,
    /// Si es la estrella gigante.
    pub grand: bool,
}

/// Qué pasa al coger una estrella.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StarGrab {
    /// A qué acción pasa Mario.
    pub action: u32,
    /// Si hay que borrar los contadores de daño y curación.
    pub clears_counters: bool,
}

/// Coge una estrella.
///
/// Equivalente a `interact_star_or_key`.
///
/// # El baile depende de dónde esté Mario
///
/// En el agua tiene su propio baile; en el aire ni siquiera baila —cae primero—. Y la
/// estrella gigante se lleva a Mario a una escena aparte, sin pasar por ninguno.
///
/// El orden de las comprobaciones es el de la referencia y **importa**: el agua se mira antes
/// que el aire, así que saltando dentro del agua gana el aire.
///
/// # Moribundo no se puede coger
///
/// Con menos de un sector de salud la estrella no se recoge. Es lo que impide que morir y
/// coger la estrella el mismo frame deje el nivel en un estado imposible.
#[must_use]
pub fn interact_star(ctx: &StarGrabContext) -> Option<StarGrab> {
    use super::super::mario::water::action_flags;

    if ctx.health < 0x100 {
        return None;
    }

    if ctx.grand {
        return Some(StarGrab {
            action: star_actions::JUMBO_CUTSCENE,
            clears_counters: !ctx.no_exit,
        });
    }

    let mut accion = if ctx.no_exit {
        star_actions::DANCE_NO_EXIT
    } else {
        star_actions::DANCE_EXIT
    };

    if ctx.action & action_flags::SWIMMING != 0 || ctx.action & action_flags::METAL_WATER != 0 {
        accion = star_actions::DANCE_WATER;
    }
    // El aire va DESPUÉS del agua y la pisa: saltando dentro del agua gana el aire.
    if ctx.action & super::super::mario::actions::ACT_FLAG_AIR != 0 {
        accion = star_actions::FALL_AFTER_GRAB;
    }

    Some(StarGrab {
        action: accion,
        clears_counters: !ctx.no_exit,
    })
}

/// Descriptor de una moneda amarilla, como sale de su script.
///
/// Se expone para comparar contra la tabla extraída: si el compilador de comportamientos
/// dejara de leer bien el bytecode, este descriptor y el suyo dejarían de coincidir.
#[must_use]
pub fn yellow_coin_behavior() -> super::behavior::Behavior {
    super::behavior::Behavior {
        list: ObjectList::Level,
        billboard: true,
        hitbox: Some(COIN_HITBOX),
        init: NativeHook::Unimplemented,
        loop_hook: NativeHook::CoinLoop,
        ..super::behavior::Behavior::default()
    }
}

/// Un frame de moneda.
///
/// Equivalente a `bhv_yellow_coin_loop`. **Solo avanza la animación.** Recogerla no es cosa
/// suya: ocurre en el código de interacción de Mario.
pub fn coin_loop(anim_state: &mut u32) {
    *anim_state = anim_state.wrapping_add(1);
}

/// Si una moneda debe dibujarse sin sombra.
///
/// Equivalente a la comprobación de `bhv_yellow_coin_init`. Se mide en **valor absoluto**, así
/// que una moneda muy por debajo de su suelo también la pierde.
#[must_use]
pub fn coin_without_shadow(pos_y: f32, floor_height: f32) -> bool {
    COIN_NO_SHADOW_HEIGHT < (pos_y - floor_height).abs()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los valores de moneda son los de sus scripts.
    #[test]
    fn los_valores_de_moneda_son_los_de_sus_scripts() {
        assert_eq!(CoinKind::Yellow.value(), 1);
        assert_eq!(CoinKind::Red.value(), 2);
        assert_eq!(CoinKind::Blue.value(), 5);
    }

    /// **Una moneda azul cura tanto como cinco amarillas.**
    ///
    /// La curación es proporcional al valor, no fija por moneda.
    #[test]
    fn la_curacion_es_proporcional_al_valor() {
        let azul = interact_coin(0, CoinKind::Blue, true);
        let amarilla = interact_coin(0, CoinKind::Yellow, true);

        assert_eq!(azul.heal, 5 * amarilla.heal);
        assert_eq!(amarilla.heal, HEAL_PER_COIN);
    }

    /// **La estrella de las cien salta una sola vez, en el cruce exacto.**
    ///
    /// Comprobar solo `>= 100` la haría reaparecer con cada moneda a partir de ahí.
    #[test]
    fn la_estrella_de_las_cien_salta_una_sola_vez() {
        // Justo debajo: cruzar la dispara.
        assert!(interact_coin(99, CoinKind::Yellow, true).spawns_star);

        // Ya pasado: no vuelve a saltar.
        assert!(!interact_coin(100, CoinKind::Yellow, true).spawns_star);
        assert!(!interact_coin(150, CoinKind::Blue, true).spawns_star);

        // Y lejos, tampoco.
        assert!(!interact_coin(50, CoinKind::Yellow, true).spawns_star);
    }

    /// Una moneda de mucho valor puede cruzar el umbral de golpe.
    #[test]
    fn una_moneda_azul_puede_cruzar_el_umbral_de_golpe() {
        // De 97 a 102 en un solo salto.
        assert!(interact_coin(97, CoinKind::Blue, true).spawns_star);
    }

    /// **Fuera de un curso principal no hay estrella de monedas.**
    #[test]
    fn fuera_de_curso_principal_no_hay_estrella_de_monedas() {
        assert!(!interact_coin(99, CoinKind::Yellow, false).spawns_star);
        assert!(interact_coin(99, CoinKind::Yellow, true).spawns_star);
    }

    /// Los identificadores de baile son los de la referencia.
    #[test]
    fn los_identificadores_de_baile_son_los_de_la_referencia() {
        assert_eq!(star_actions::DANCE_EXIT, 0x0000_1302);
        assert_eq!(star_actions::DANCE_WATER, 0x0000_1303);
        assert_eq!(star_actions::FALL_AFTER_GRAB, 0x0000_1904);
        assert_eq!(star_actions::DANCE_NO_EXIT, 0x0000_1307);
        assert_eq!(star_actions::JUMBO_CUTSCENE, 0x0000_1909);
    }

    /// **Moribundo no se puede coger la estrella.**
    ///
    /// Impide que morir y cogerla el mismo frame deje el nivel en un estado imposible.
    #[test]
    fn moribundo_no_se_coge_la_estrella() {
        let ctx = StarGrabContext {
            health: 0xFF,
            ..StarGrabContext::default()
        };
        assert_eq!(interact_star(&ctx), None);

        let sano = StarGrabContext {
            health: 0x100,
            ..StarGrabContext::default()
        };
        assert!(interact_star(&sano).is_some(), "con un sector justo, sí");
    }

    /// **El baile depende de dónde esté Mario.**
    #[test]
    fn el_baile_depende_de_donde_este_mario() {
        use super::super::super::mario::actions::ACT_FLAG_AIR;
        use super::super::super::mario::water::action_flags::SWIMMING;

        let base = StarGrabContext {
            health: 0x800,
            ..StarGrabContext::default()
        };

        // En tierra: baile con salida.
        assert_eq!(
            interact_star(&base).expect("sano").action,
            star_actions::DANCE_EXIT
        );

        // Nadando: baile de agua.
        let agua = StarGrabContext {
            action: SWIMMING,
            ..base
        };
        assert_eq!(
            interact_star(&agua).expect("sano").action,
            star_actions::DANCE_WATER
        );

        // En el aire: ni baila, cae.
        let aire = StarGrabContext {
            action: ACT_FLAG_AIR,
            ..base
        };
        assert_eq!(
            interact_star(&aire).expect("sano").action,
            star_actions::FALL_AFTER_GRAB
        );
    }

    /// **El aire pisa al agua, porque va después.**
    ///
    /// Saltando dentro del agua gana el aire. El orden de las comprobaciones es semántica.
    #[test]
    fn el_aire_pisa_al_agua() {
        use super::super::super::mario::actions::ACT_FLAG_AIR;
        use super::super::super::mario::water::action_flags::SWIMMING;

        let ambos = StarGrabContext {
            health: 0x800,
            action: SWIMMING | ACT_FLAG_AIR,
            ..StarGrabContext::default()
        };

        assert_eq!(
            interact_star(&ambos).expect("sano").action,
            star_actions::FALL_AFTER_GRAB,
            "con las dos banderas debería ganar el aire"
        );
    }

    /// Una estrella que no saca del nivel tiene su propio baile y no borra contadores.
    #[test]
    fn la_estrella_sin_salida_no_borra_contadores() {
        let sin_salida = StarGrabContext {
            health: 0x800,
            no_exit: true,
            ..StarGrabContext::default()
        };
        let r = interact_star(&sin_salida).expect("sano");

        assert_eq!(r.action, star_actions::DANCE_NO_EXIT);
        assert!(!r.clears_counters);

        // La que sí saca, los borra.
        let con_salida = StarGrabContext {
            health: 0x800,
            ..StarGrabContext::default()
        };
        assert!(interact_star(&con_salida).expect("sano").clears_counters);
    }

    /// **La estrella gigante se salta todos los bailes.**
    #[test]
    fn la_estrella_gigante_se_salta_los_bailes() {
        use super::super::super::mario::water::action_flags::SWIMMING;

        // Ni siquiera nadando: va directa a su escena.
        let gigante = StarGrabContext {
            health: 0x800,
            grand: true,
            action: SWIMMING,
            ..StarGrabContext::default()
        };

        assert_eq!(
            interact_star(&gigante).expect("sano").action,
            star_actions::JUMBO_CUTSCENE
        );
    }

    /// **El bucle de la moneda solo avanza la animación.**
    ///
    /// Recogerla no es cosa suya. Es lo que más sorprende al leer la referencia.
    #[test]
    fn el_bucle_de_la_moneda_solo_anima() {
        let mut estado = 5;
        coin_loop(&mut estado);
        assert_eq!(estado, 6);
    }

    /// El contador de animación da la vuelta en vez de desbordar.
    #[test]
    fn el_contador_de_animacion_da_la_vuelta() {
        let mut estado = u32::MAX;
        coin_loop(&mut estado);
        assert_eq!(estado, 0);
    }

    /// **La sombra se pierde por distancia absoluta, arriba o abajo.**
    #[test]
    fn la_sombra_se_pierde_en_los_dos_sentidos() {
        assert!(coin_without_shadow(600.0, 0.0), "muy arriba");
        assert!(coin_without_shadow(-600.0, 0.0), "y muy abajo también");

        assert!(!coin_without_shadow(100.0, 0.0), "cerca la conserva");
        assert!(!coin_without_shadow(0.0, 0.0));
    }

    /// El descriptor de la moneda coincide con el que sale del compilador.
    ///
    /// Si el compilador de comportamientos dejara de leer bien el bytecode, estos dos
    /// dejarían de cuadrar y este test lo diría.
    #[test]
    fn el_descriptor_de_la_moneda_cuadra_con_el_compilado() {
        let mio = yellow_coin_behavior();
        let compilado =
            rm64_assets::behaviors::behavior("bhvYellowCoin").expect("debería estar en la tabla");

        assert_eq!(mio.list as u8, compilado.list);
        assert_eq!(mio.billboard, compilado.billboard);
        assert_eq!(
            compilado.loop_fn,
            &["bhv_yellow_coin_loop"],
            "y su bucle es el que implementa `coin_loop`"
        );
    }
}
