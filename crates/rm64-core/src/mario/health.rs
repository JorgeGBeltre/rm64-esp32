//! Salud de Mario: cómo sube, cómo baja y cuándo deja de moverse.
//!
//! Reimplementación de `update_mario_health` (`game/mario.c`). Ver ADR-002.
//!
//! # El daño no se aplica de golpe
//!
//! Recibir un golpe **no baja la salud**: sube un contador. Cada frame ese contador se gasta
//! de uno en uno, y cada unidad quita un cuarto de sector. Es lo que hace que la barra baje
//! poco a poco y no de un salto, y por qué un golpe fuerte se sigue notando varios frames
//! después de recibirlo.
//!
//! Lo mismo al revés con las monedas: curan por goteo.
//!
//! # Y mientras hay contadores pendientes, el entorno no cuenta
//!
//! El aire bajo el agua y el gas venenoso **solo actúan si los dos contadores están a cero**.
//! Curarse dentro del agua suspende el ahogo hasta que la curación termina.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Salud máxima. **Es 0x880, no 0x800.**
///
/// Un sector son `0x100` y la barra muestra ocho, o sea `0x800`. El tope está medio sector
/// por encima: se puede acumular un poco más de lo que la barra representa.
pub const MAX_HEALTH: i16 = 0x880;

/// Salud por debajo de la cual Mario está muriéndose.
pub const MIN_ALIVE_HEALTH: i16 = 0x100;

/// A cuánto se fija la salud al caer por debajo del mínimo.
///
/// **`0xFF` y no `0x100`**: queda justo por debajo del umbral, así que la propia guarda de
/// esta función deja de pasar y la salud se congela ahí. Fijarla a `0x100` la dejaría
/// oscilando en el límite en vez de detenerse.
pub const DYING_HEALTH: i16 = 0xFF;

/// Cuánta salud mueve cada unidad de contador.
///
/// Un cuarto de sector. Con cuatro unidades se pierde o se gana un sector entero.
pub const HEALTH_PER_COUNTER: i16 = 0x40;

/// Daño por frame del gas venenoso.
pub const POISON_GAS_DAMAGE: i16 = 4;

/// Salud que se recupera por frame nadando cerca de la superficie.
///
/// Es mucho más de lo que se pierde ahogándose: sacar la cabeza recupera veintiséis veces
/// más rápido de lo que el agua quita.
pub const WATER_SURFACE_HEAL: i16 = 0x1A;

/// Cuánta salud quita por frame estar sumergido.
pub const WATER_DRAIN: i16 = 1;

/// Cuánta quita el agua helada. **El triple.**
pub const SNOW_WATER_DRAIN: i16 = 3;

/// Cuánto por debajo del nivel del agua se sigue considerando «en la superficie».
///
/// **Ciento cuarenta**, que no coincide con las ochenta del techo nadable ni con las cien
/// del salto metálico. Son tres umbrales distintos para tres cosas distintas.
pub const SURFACE_HEAL_DEPTH: f32 = 140.0;

/// Salud por debajo de la cual suena el aviso de ahogo.
pub const DROWNING_WARNING_HEALTH: i16 = 0x300;

/// Lo que la actualización de salud necesita saber del entorno.
#[derive(Clone, Copy, Debug, Default)]
pub struct HealthContext {
    /// Acción actual de Mario.
    pub action: u32,
    /// Flags de entrada del frame.
    pub input: u16,
    /// Altura de Mario.
    pub pos_y: f32,
    /// Nivel del agua.
    pub water_level: f32,
    /// Si el terreno es de nieve. El agua helada quita el triple.
    pub terrain_is_snow: bool,
    /// Si lleva la gorra metálica. Inmuniza contra el gas.
    pub metal_cap: bool,
    /// Si está en gas venenoso.
    pub in_poison_gas: bool,
}

/// Estado de salud que la actualización lee y escribe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthState {
    /// Salud actual.
    pub health: i16,
    /// Curación pendiente.
    pub heal_counter: i16,
    /// Daño pendiente.
    pub hurt_counter: i16,
}

/// Si la acción atraviesa el daño ambiental.
///
/// Las acciones intangibles ignoran el gas y el ahogo. `include/sm64.h:152`.
pub const INTANGIBLE: u32 = 1 << 12;

/// Actualiza la salud de Mario un frame.
///
/// Equivalente a `update_mario_health`.
///
/// # Muriéndose, la salud deja de moverse
///
/// Toda la función está bajo una guarda de salud mínima. Por debajo de ella nada la cambia —
/// ni curar. Es lo que hace que una vez iniciada la muerte no se pueda revertir cogiendo una
/// moneda.
///
/// # Los contadores tienen prioridad sobre el entorno
///
/// El gas y el agua solo actúan con **los dos contadores a cero**. Curarse bajo el agua
/// suspende el ahogo mientras dure la curación.
pub fn update_mario_health(st: &mut HealthState, ctx: &HealthContext) {
    use super::water::action_flags;

    if st.health < MIN_ALIVE_HEALTH {
        return;
    }

    // La referencia junta los dos contadores con un `or` sin signo: basta con que uno esté
    // pendiente para que el entorno no cuente.
    if st.heal_counter == 0 && st.hurt_counter == 0 {
        let intangible = ctx.action & INTANGIBLE != 0;

        if ctx.in_poison_gas && !intangible {
            if !ctx.metal_cap {
                st.health -= POISON_GAS_DAMAGE;
            }
        } else if ctx.action & action_flags::SWIMMING != 0 && !intangible {
            // Cerca de la superficie se recupera; hundido se pierde. La nieve solo quita,
            // nunca cura, por cerca de arriba que se esté.
            if ctx.pos_y >= ctx.water_level - SURFACE_HEAL_DEPTH && !ctx.terrain_is_snow {
                st.health += WATER_SURFACE_HEAL;
            } else {
                st.health -= if ctx.terrain_is_snow {
                    SNOW_WATER_DRAIN
                } else {
                    WATER_DRAIN
                };
            }
        }
    }

    // Los contadores se gastan de uno en uno. Los dos pueden estar activos a la vez, y
    // entonces se cancelan: un golpe recibido mientras se cura no se nota.
    if st.heal_counter > 0 {
        st.health += HEALTH_PER_COUNTER;
        st.heal_counter -= 1;
    }
    if st.hurt_counter > 0 {
        st.health -= HEALTH_PER_COUNTER;
        st.hurt_counter -= 1;
    }

    if st.health > MAX_HEALTH {
        st.health = MAX_HEALTH;
    }
    if st.health < MIN_ALIVE_HEALTH {
        // Justo por debajo del umbral, no en él: así la guarda de arriba deja de pasar y la
        // salud se congela.
        st.health = DYING_HEALTH;
    }
}

/// Si Mario está a punto de ahogarse.
///
/// Equivalente a la comprobación del aviso sonoro. Solo aplica estando sumergido.
#[must_use]
pub fn is_drowning_warning(action: u32, health: i16) -> bool {
    const GROUP_MASK: u32 = 0x0000_01C0;
    const SUBMERGED: u32 = 3 << 6;

    action & GROUP_MASK == SUBMERGED && health < DROWNING_WARNING_HEALTH
}

#[cfg(test)]
mod tests {
    use super::super::water::action_flags::SWIMMING;
    use super::*;

    fn sano() -> HealthState {
        HealthState {
            health: 0x800,
            heal_counter: 0,
            hurt_counter: 0,
        }
    }

    /// **El daño se aplica por goteo, no de golpe.**
    ///
    /// Es lo que hace que la barra baje poco a poco y que un golpe se siga notando varios
    /// frames después.
    #[test]
    fn el_dano_se_aplica_por_goteo() {
        let mut st = HealthState {
            hurt_counter: 4,
            ..sano()
        };
        let ctx = HealthContext::default();

        update_mario_health(&mut st, &ctx);
        assert_eq!(st.health, 0x800 - HEALTH_PER_COUNTER, "un cuarto de sector");
        assert_eq!(st.hurt_counter, 3, "y el contador baja de uno en uno");

        // Cuatro frames gastan un sector entero.
        for _ in 0..3 {
            update_mario_health(&mut st, &ctx);
        }
        assert_eq!(st.health, 0x800 - 0x100);
        assert_eq!(st.hurt_counter, 0);
    }

    /// Curar funciona igual pero al revés.
    #[test]
    fn curar_funciona_por_goteo_tambien() {
        let mut st = HealthState {
            health: 0x400,
            heal_counter: 4,
            hurt_counter: 0,
        };
        let ctx = HealthContext::default();

        for _ in 0..4 {
            update_mario_health(&mut st, &ctx);
        }
        assert_eq!(st.health, 0x400 + 0x100);
        assert_eq!(st.heal_counter, 0);
    }

    /// **Un golpe recibido mientras se cura se cancela.**
    ///
    /// Los dos contadores se gastan el mismo frame, así que la salud no se mueve.
    #[test]
    fn curar_y_doler_a_la_vez_se_cancelan() {
        let mut st = HealthState {
            health: 0x500,
            heal_counter: 2,
            hurt_counter: 2,
        };
        update_mario_health(&mut st, &HealthContext::default());

        assert_eq!(st.health, 0x500, "la salud no se mueve");
        assert_eq!(st.heal_counter, 1);
        assert_eq!(st.hurt_counter, 1);
    }

    /// **Con contadores pendientes, el entorno no cuenta.**
    ///
    /// Curarse dentro del agua suspende el ahogo hasta que la curación termina.
    #[test]
    fn con_contadores_pendientes_el_entorno_no_cuenta() {
        let ctx = HealthContext {
            action: SWIMMING,
            pos_y: -10_000.0,
            water_level: 0.0,
            ..HealthContext::default()
        };

        // Hundido y sin contadores: el agua quita.
        let mut ahogandose = sano();
        update_mario_health(&mut ahogandose, &ctx);
        assert_eq!(ahogandose.health, 0x800 - WATER_DRAIN);

        // Lo mismo pero curándose: el agua no toca nada, solo el contador.
        let mut curandose = HealthState {
            heal_counter: 1,
            ..sano()
        };
        update_mario_health(&mut curandose, &ctx);
        assert_eq!(
            curandose.health,
            0x800 + HEALTH_PER_COUNTER,
            "solo cuenta la curación"
        );
    }

    /// **Sacar la cabeza recupera mucho más rápido de lo que el agua quita.**
    #[test]
    fn sacar_la_cabeza_recupera_rapido() {
        let arriba = HealthContext {
            action: SWIMMING,
            pos_y: 0.0,
            water_level: 100.0,
            ..HealthContext::default()
        };

        let mut st = HealthState {
            health: 0x400,
            ..sano()
        };
        update_mario_health(&mut st, &arriba);

        assert_eq!(st.health, 0x400 + WATER_SURFACE_HEAL);
        const { assert!(WATER_SURFACE_HEAL > WATER_DRAIN * 20) };
    }

    /// El umbral de superficie son 140, distinto de los otros dos del agua.
    #[test]
    fn el_umbral_de_superficie_es_de_ciento_cuarenta() {
        let nivel = 1000.0;

        let justo_dentro = HealthContext {
            action: SWIMMING,
            pos_y: nivel - SURFACE_HEAL_DEPTH,
            water_level: nivel,
            ..HealthContext::default()
        };
        let mut a = HealthState {
            health: 0x400,
            ..sano()
        };
        update_mario_health(&mut a, &justo_dentro);
        assert!(a.health > 0x400, "en el umbral todavía cura");

        let justo_fuera = HealthContext {
            pos_y: nivel - SURFACE_HEAL_DEPTH - 1.0,
            ..justo_dentro
        };
        let mut b = HealthState {
            health: 0x400,
            ..sano()
        };
        update_mario_health(&mut b, &justo_fuera);
        assert!(b.health < 0x400, "un paso más abajo ya ahoga");

        // Y no coincide con los otros umbrales del agua.
        assert_ne!(SURFACE_HEAL_DEPTH, super::super::water::SURFACE_DEPTH);
        assert_ne!(
            SURFACE_HEAL_DEPTH,
            super::super::water::metal::JUMP_SURFACE_OFFSET
        );
    }

    /// **El agua helada nunca cura, por cerca de arriba que se esté.**
    #[test]
    fn el_agua_helada_nunca_cura() {
        let nieve = HealthContext {
            action: SWIMMING,
            pos_y: 0.0,
            water_level: 100.0,
            terrain_is_snow: true,
            ..HealthContext::default()
        };

        let mut st = HealthState {
            health: 0x400,
            ..sano()
        };
        update_mario_health(&mut st, &nieve);

        assert_eq!(st.health, 0x400 - SNOW_WATER_DRAIN, "quita el triple");
    }

    /// **La gorra metálica inmuniza contra el gas.**
    #[test]
    fn el_metal_inmuniza_contra_el_gas() {
        let gas = HealthContext {
            in_poison_gas: true,
            ..HealthContext::default()
        };

        let mut sin = sano();
        update_mario_health(&mut sin, &gas);
        assert_eq!(sin.health, 0x800 - POISON_GAS_DAMAGE);

        let mut con = sano();
        update_mario_health(
            &mut con,
            &HealthContext {
                metal_cap: true,
                ..gas
            },
        );
        assert_eq!(con.health, 0x800, "con metal no pasa nada");
    }

    /// **Muriéndose, nada mueve la salud. Ni curar.**
    ///
    /// Es lo que hace que una muerte iniciada no se pueda revertir cogiendo una moneda.
    #[test]
    fn muriendose_nada_mueve_la_salud() {
        let mut st = HealthState {
            health: DYING_HEALTH,
            heal_counter: 10,
            hurt_counter: 0,
        };

        for _ in 0..20 {
            update_mario_health(&mut st, &HealthContext::default());
        }

        assert_eq!(st.health, DYING_HEALTH, "congelada");
        assert_eq!(st.heal_counter, 10, "y el contador ni se gasta");
    }

    /// **Al caer por debajo del mínimo, la salud queda justo debajo y no en él.**
    ///
    /// Fijarla al mínimo la dejaría oscilando en el límite en vez de detenerse.
    #[test]
    fn al_morir_la_salud_queda_justo_debajo_del_minimo() {
        let mut st = HealthState {
            health: MIN_ALIVE_HEALTH,
            hurt_counter: 1,
            heal_counter: 0,
        };
        update_mario_health(&mut st, &HealthContext::default());

        assert_eq!(st.health, DYING_HEALTH);
        assert!(st.health < MIN_ALIVE_HEALTH);
    }

    /// El tope de salud está medio sector por encima de lo que muestra la barra.
    #[test]
    fn el_tope_esta_por_encima_de_la_barra() {
        let mut st = HealthState {
            health: MAX_HEALTH,
            heal_counter: 10,
            hurt_counter: 0,
        };

        for _ in 0..10 {
            update_mario_health(&mut st, &HealthContext::default());
        }

        assert_eq!(st.health, MAX_HEALTH);
        const { assert!(MAX_HEALTH > 0x800, "el tope pasa de los ocho sectores") };
    }

    /// La bandera de intangible es la de la referencia.
    ///
    /// La escribi de memoria como el bit 20 y es el 12. Con el valor equivocado, ninguna
    /// accion habria contado nunca como intangible y el gas habria danado siempre.
    #[test]
    fn la_bandera_de_intangible_es_la_de_la_referencia() {
        assert_eq!(INTANGIBLE, 0x0000_1000);
    }

    /// El aviso de ahogo solo suena estando sumergido.
    #[test]
    fn el_aviso_de_ahogo_pide_estar_sumergido() {
        let sumergido = super::super::water::ids::BREASTSTROKE;
        assert!(is_drowning_warning(sumergido, 0x200));
        assert!(!is_drowning_warning(sumergido, 0x400), "con salud, no");

        let en_tierra = super::super::moving::ids::WALKING;
        assert!(!is_drowning_warning(en_tierra, 0x200), "fuera del agua, no");
    }
}
