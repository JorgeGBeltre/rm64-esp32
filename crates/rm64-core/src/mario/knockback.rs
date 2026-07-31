//! Retrocesos, golpes y daño por caída.
//!
//! Reimplementación del comportamiento de `common_ground_knockback_action`
//! (`game/mario_actions_moving.c`) y `common_air_knockback_step` más
//! `check_fall_damage_or_get_stuck` (`game/mario_actions_airborne.c`). Ver ADR-002.
//!
//! # Tierra y aire se turnan
//!
//! Los dos retrocesos se pasan a Mario el uno al otro: el de tierra manda al de aire en
//! cuanto deja el suelo, y el de aire manda al de tierra en cuanto aterriza. Ninguno de los
//! dos termina por su cuenta — se acaba cuando una animación llega al final estando en el
//! suelo.
//!
//! # El sentido lo decide el signo de la velocidad
//!
//! No hay variantes «hacia adelante» y «hacia atrás» que se elijan al recibir el golpe: se
//! elige el signo de `forward_vel` en cada transición. Un retroceso puede cambiar de sentido
//! a mitad si choca con una pared, porque el rebote invierte la velocidad.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Identificadores de retroceso y muerte, verificados contra `include/sm64.h`.
pub mod ids {
    /// Retroceso fuerte hacia atrás, en tierra. `include/sm64.h:235`.
    pub const HARD_BACKWARD_GROUND_KB: u32 = 0x0002_0460;
    /// Retroceso fuerte hacia adelante, en tierra. `include/sm64.h:236`.
    pub const HARD_FORWARD_GROUND_KB: u32 = 0x0002_0461;
    /// Retroceso hacia atrás, en tierra. `include/sm64.h:237`.
    pub const BACKWARD_GROUND_KB: u32 = 0x0002_0462;
    /// Retroceso hacia adelante, en tierra. `include/sm64.h:238`.
    pub const FORWARD_GROUND_KB: u32 = 0x0002_0463;
    /// Retroceso flojo hacia atrás, en tierra. `include/sm64.h:239`.
    pub const SOFT_BACKWARD_GROUND_KB: u32 = 0x0002_0464;
    /// Retroceso flojo hacia adelante, en tierra. `include/sm64.h:240`.
    pub const SOFT_FORWARD_GROUND_KB: u32 = 0x0002_0465;
    /// Golpe contra el suelo. `include/sm64.h:241`.
    pub const GROUND_BONK: u32 = 0x0002_0466;

    /// Retroceso hacia atrás, en el aire. `include/sm64.h:290`.
    pub const BACKWARD_AIR_KB: u32 = 0x0102_08B0;
    /// Retroceso hacia adelante, en el aire. `include/sm64.h:291`.
    pub const FORWARD_AIR_KB: u32 = 0x0102_08B1;
    /// Retroceso fuerte hacia adelante, en el aire. `include/sm64.h:292`.
    pub const HARD_FORWARD_AIR_KB: u32 = 0x0102_08B2;
    /// Retroceso fuerte hacia atrás, en el aire. `include/sm64.h:293`.
    pub const HARD_BACKWARD_AIR_KB: u32 = 0x0102_08B3;
    /// Golpe flojo en el aire. `include/sm64.h:296`.
    pub const SOFT_BONK: u32 = 0x0102_08B6;
    /// Lanzado hacia adelante. `include/sm64.h:299`.
    pub const THROWN_FORWARD: u32 = 0x0102_08BD;
    /// Lanzado hacia atrás. `include/sm64.h:300`.
    pub const THROWN_BACKWARD: u32 = 0x0102_08BE;

    /// Muerte de pie. `include/sm64.h:349`.
    pub const STANDING_DEATH: u32 = 0x0002_1311;
    /// Muerte boca abajo. `include/sm64.h:353`.
    pub const DEATH_ON_STOMACH: u32 = 0x0002_1315;
    /// Muerte boca arriba. `include/sm64.h:354`.
    pub const DEATH_ON_BACK: u32 = 0x0002_1316;
    /// Pies clavados en el suelo. `include/sm64.h:386`.
    pub const FEET_STUCK_IN_GROUND: u32 = 0x0002_033C;
}

/// Tope de velocidad durante un retroceso en tierra.
pub const GROUND_KB_MAX_SPEED: f32 = 32.0;
/// Rozamiento mientras el retroceso todavía desliza.
pub const GROUND_KB_FRICTION: f32 = 0.9;
/// Velocidad residual a la que se fija Mario al acabar de deslizarse.
///
/// No es cero: se conserva el signo con un valor mínimo, y por eso al terminar el retroceso
/// Mario sigue mirando hacia donde salió despedido.
pub const GROUND_KB_RESIDUAL: f32 = 0.1;
/// Velocidad de los retrocesos aéreos con sentido fijo.
pub const AIR_KB_SPEED: f32 = 16.0;
/// Frames de invulnerabilidad tras un retroceso por ataque.
pub const INVINCIBILITY_FRAMES: u16 = 30;
/// Salud por debajo de la cual Mario muere. Es un sector entero.
pub const DEATH_HEALTH: i16 = 0x100;

/// Configuración de un retroceso en tierra.
#[derive(Clone, Copy, Debug)]
pub struct GroundKnockback {
    /// Identificador de la acción.
    pub id: u32,
    /// Frame de animación a partir del cual Mario deja de deslizarse.
    ///
    /// Los retrocesos flojos usan **100**, que ninguna de sus animaciones alcanza: se
    /// deslizan de principio a fin. No es un número mágico, es «nunca».
    pub slide_until: i32,
    /// Si el aterrizaje suena pesado.
    pub heavy_landing: bool,
    /// A dónde va la muerte si Mario se queda sin salud durante la animación.
    ///
    /// `None` significa que esta variante no tiene muerte propia y usa la genérica.
    pub death: Option<u32>,
    /// Animación que se reproduce. Es la que decide cuándo termina el retroceso.
    pub anim: u16,
}

/// Los retrocesos en tierra.
///
/// Lo que de verdad los separa es `slide_until`: cuántos frames sigue Mario resbalando antes
/// de quedarse clavado. Un retroceso fuerte hacia atrás desliza el doble que uno hacia
/// adelante.
pub const GROUND_KNOCKBACKS: [GroundKnockback; 7] = [
    GroundKnockback {
        id: ids::HARD_BACKWARD_GROUND_KB,
        slide_until: 43,
        heavy_landing: true,
        death: Some(ids::DEATH_ON_BACK),
        anim: super::animation::ids::FALL_OVER_BACKWARDS,
    },
    GroundKnockback {
        id: ids::HARD_FORWARD_GROUND_KB,
        slide_until: 21,
        heavy_landing: true,
        // Ojo: la comprobación de muerte usa el frame 23, no el 21 en el que deja de
        // deslizarse. Los dos números son distintos en el original.
        death: Some(ids::DEATH_ON_STOMACH),
        anim: super::animation::ids::LAND_ON_STOMACH,
    },
    GroundKnockback {
        id: ids::BACKWARD_GROUND_KB,
        slide_until: 22,
        heavy_landing: true,
        death: None,
        anim: super::animation::ids::BACKWARD_KB,
    },
    GroundKnockback {
        id: ids::FORWARD_GROUND_KB,
        slide_until: 20,
        heavy_landing: true,
        death: None,
        anim: super::animation::ids::FORWARD_KB,
    },
    GroundKnockback {
        id: ids::SOFT_BACKWARD_GROUND_KB,
        // 100: ninguna animación llega ahí. Desliza siempre.
        slide_until: 100,
        heavy_landing: false,
        death: None,
        anim: super::animation::ids::SOFT_BACK_KB,
    },
    GroundKnockback {
        id: ids::SOFT_FORWARD_GROUND_KB,
        slide_until: 100,
        heavy_landing: false,
        death: None,
        anim: super::animation::ids::SOFT_FRONT_KB,
    },
    GroundKnockback {
        id: ids::GROUND_BONK,
        slide_until: 32,
        heavy_landing: true,
        death: None,
        anim: super::animation::ids::GROUND_BONK,
    },
];

/// Busca la configuración de un retroceso en tierra.
#[must_use]
pub fn ground_knockback(id: u32) -> Option<&'static GroundKnockback> {
    GROUND_KNOCKBACKS.iter().find(|k| k.id == id)
}

/// Configuración de un retroceso en el aire.
#[derive(Clone, Copy, Debug)]
pub struct AirKnockback {
    /// Identificador de la acción.
    pub id: u32,
    /// A dónde va al aterrizar sin daño.
    pub land: u32,
    /// A dónde va al aterrizar con daño de caída.
    pub hard_fall: u32,
    /// Velocidad fija, o `None` si conserva la que lleve.
    ///
    /// Los retrocesos por golpe la fijan; los de haber sido lanzado conservan la del lanzamiento.
    pub speed: Option<f32>,
}

/// Los retrocesos en el aire.
pub const AIR_KNOCKBACKS: [AirKnockback; 7] = [
    AirKnockback {
        id: ids::BACKWARD_AIR_KB,
        land: ids::BACKWARD_GROUND_KB,
        hard_fall: ids::HARD_BACKWARD_GROUND_KB,
        speed: Some(-AIR_KB_SPEED),
    },
    AirKnockback {
        id: ids::FORWARD_AIR_KB,
        land: ids::FORWARD_GROUND_KB,
        hard_fall: ids::HARD_FORWARD_GROUND_KB,
        speed: Some(AIR_KB_SPEED),
    },
    AirKnockback {
        id: ids::HARD_BACKWARD_AIR_KB,
        // Los fuertes aterrizan en su propia versión de tierra, con daño o sin él.
        land: ids::HARD_BACKWARD_GROUND_KB,
        hard_fall: ids::HARD_BACKWARD_GROUND_KB,
        speed: Some(-AIR_KB_SPEED),
    },
    AirKnockback {
        id: ids::HARD_FORWARD_AIR_KB,
        land: ids::HARD_FORWARD_GROUND_KB,
        hard_fall: ids::HARD_FORWARD_GROUND_KB,
        speed: Some(AIR_KB_SPEED),
    },
    AirKnockback {
        id: ids::THROWN_BACKWARD,
        land: ids::BACKWARD_GROUND_KB,
        hard_fall: ids::HARD_BACKWARD_GROUND_KB,
        speed: None,
    },
    AirKnockback {
        id: ids::THROWN_FORWARD,
        land: ids::FORWARD_GROUND_KB,
        hard_fall: ids::HARD_FORWARD_GROUND_KB,
        speed: None,
    },
    AirKnockback {
        id: ids::SOFT_BONK,
        // El golpe flojo aterriza como una caída normal, no como un retroceso.
        land: super::moving::ids::FREEFALL_LAND,
        hard_fall: ids::HARD_BACKWARD_GROUND_KB,
        speed: None,
    },
];

/// Busca la configuración de un retroceso aéreo.
#[must_use]
pub fn air_knockback(id: u32) -> Option<&'static AirKnockback> {
    AIR_KNOCKBACKS.iter().find(|k| k.id == id)
}

/// Elige el retroceso aéreo según el sentido de la velocidad.
///
/// El corte es `>= 0`: con velocidad exactamente cero sale el de hacia adelante.
#[must_use]
pub fn air_knockback_for(forward_vel: f32) -> u32 {
    if forward_vel >= 0.0 {
        ids::FORWARD_AIR_KB
    } else {
        ids::BACKWARD_AIR_KB
    }
}

/// Velocidad de un retroceso en tierra durante este frame.
///
/// Equivalente a la parte de velocidad de `common_ground_knockback_action`.
///
/// Antes de `slide_until` Mario resbala con rozamiento; a partir de ahí se le fija una
/// velocidad residual **con el signo que llevara**. Ese signo es lo que decide, si acaba
/// dejando el suelo, si sale despedido hacia adelante o hacia atrás.
pub fn ground_knockback_speed(
    st: &mut super::moving::MoveState,
    floor: &super::moving::FloorInfo,
    anim_frame: i32,
    slide_until: i32,
) {
    // El tope se aplica a cada sentido por separado, no sobre el módulo: un retroceso hacia
    // atrás puede ir a -32 sin que el de adelante lo limite.
    //
    // La referencia lo escribe como dos comparaciones sueltas. Aquí es un recorte, que da
    // exactamente lo mismo —incluido el caso NaN, que las dos formas dejan pasar— y evita
    // que alguien invierta un signo sin que se note.
    st.forward_vel = st
        .forward_vel
        .clamp(-GROUND_KB_MAX_SPEED, GROUND_KB_MAX_SPEED);

    if anim_frame < slide_until {
        super::moving::apply_landing_accel(st, floor, GROUND_KB_FRICTION);
    } else if st.forward_vel >= 0.0 {
        super::moving::set_forward_vel(st, GROUND_KB_RESIDUAL);
    } else {
        super::moving::set_forward_vel(st, -GROUND_KB_RESIDUAL);
    }
}

/// Altura de caída a partir de la cual Mario recibe daño grave y se estampa.
pub const HARD_FALL_HEIGHT: f32 = 3000.0;
/// Altura de caída a partir de la cual recibe daño leve.
///
/// La referencia tiene una rama que la bajaría a 600 comparando el estado de la acción con
/// un identificador de acción — dos cosas de rangos incompatibles. La propia referencia la
/// marca como *never true*, así que **el valor es siempre este**.
pub const DAMAGE_FALL_HEIGHT: f32 = 1150.0;
/// Velocidad vertical por debajo de la cual una caída puede hacer daño.
///
/// Sin bajar de aquí no hay daño por mucha altura que se lleve caída.
pub const FALL_DAMAGE_MIN_VEL_Y: f32 = -55.0;
/// Daño de una caída grave, con gorra y sin ella.
pub const HARD_FALL_DAMAGE: (i16, i16) = (16, 24);
/// Daño de una caída leve, con gorra y sin ella.
pub const SOFT_FALL_DAMAGE: (i16, i16) = (8, 12);
/// Frames de aplastamiento tras una caída leve.
pub const SQUISH_FRAMES: u16 = 30;

/// Altura de caída a partir de la cual Mario puede quedarse clavado.
pub const STUCK_FALL_HEIGHT: f32 = 1000.0;
/// Normal Y mínima para quedarse clavado. `~cos(30°)`.
pub const STUCK_MIN_NORMAL_Y: f32 = 0.866_025_4;

/// Qué le pasa a Mario al aterrizar desde una caída.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallOutcome {
    /// Nada: aterriza normal.
    None,
    /// Daño leve. La acción **no** cambia; solo se resta salud.
    Damaged,
    /// Daño grave: se estampa contra el suelo.
    HardFall,
    /// Se queda clavado en la nieve o la arena.
    Stuck,
}

/// Lo que la comprobación de caída necesita saber.
#[derive(Clone, Copy, Debug, Default)]
pub struct FallContext {
    /// Altura máxima alcanzada en el salto o la caída.
    pub peak_height: f32,
    /// Altura actual.
    pub pos_y: f32,
    /// Velocidad vertical.
    pub vel_y: f32,
    /// Normal Y del suelo donde aterriza.
    pub floor_normal_y: f32,
    /// Si el suelo resbala. Un suelo resbaladizo perdona el daño leve.
    pub floor_is_slippery: bool,
    /// Si el suelo quema. Nunca hace daño por caída — ya duele por otro lado.
    pub floor_is_burning: bool,
    /// Si el terreno es de nieve o arena, donde se puede quedar clavado.
    pub terrain_is_soft: bool,
    /// Si el suelo es de los duros, donde no se puede quedar clavado.
    pub floor_is_hard: bool,
    /// Si Mario está girando. Girando no hay daño por caída.
    pub twirling: bool,
    /// Si lleva la gorra puesta. Amortigua el daño.
    pub cap_on_head: bool,
}

/// Cuánto daño hace la caída y qué pasa con Mario.
///
/// Equivalente a `check_fall_damage_or_get_stuck` más `check_fall_damage`. Devuelve el
/// desenlace y el daño a sumar.
///
/// # El orden importa
///
/// Quedarse clavado se comprueba **antes** que el daño, y lo cortocircuita: cayendo mil
/// unidades sobre nieve blanda Mario se clava y no recibe daño, aunque la misma caída sobre
/// piedra sí lo dañaría.
///
/// # Una caída grave cambia la acción; una leve no
///
/// Pasar de tres mil unidades manda a la acción de estampado. Entre mil ciento cincuenta y
/// tres mil solo se resta salud y Mario sigue con lo que estuviera haciendo.
#[must_use]
pub fn check_fall_damage(ctx: &FallContext) -> (FallOutcome, i16) {
    let caida = ctx.peak_height - ctx.pos_y;

    // Clavarse gana al daño.
    if ctx.terrain_is_soft
        && !ctx.floor_is_burning
        && !ctx.floor_is_hard
        && caida > STUCK_FALL_HEIGHT
        && ctx.floor_normal_y >= STUCK_MIN_NORMAL_Y
    {
        return (FallOutcome::Stuck, 0);
    }

    if ctx.twirling || ctx.floor_is_burning {
        return (FallOutcome::None, 0);
    }

    // Sin bajar de esta velocidad no hay daño, por alto que se haya caído.
    if ctx.vel_y >= FALL_DAMAGE_MIN_VEL_Y {
        return (FallOutcome::None, 0);
    }

    let dano = |par: (i16, i16)| if ctx.cap_on_head { par.0 } else { par.1 };

    if caida > HARD_FALL_HEIGHT {
        (FallOutcome::HardFall, dano(HARD_FALL_DAMAGE))
    } else if caida > DAMAGE_FALL_HEIGHT && !ctx.floor_is_slippery {
        (FallOutcome::Damaged, dano(SOFT_FALL_DAMAGE))
    } else {
        (FallOutcome::None, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los identificadores son los de la referencia.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::HARD_BACKWARD_GROUND_KB, 0x0002_0460);
        assert_eq!(ids::GROUND_BONK, 0x0002_0466);
        assert_eq!(ids::BACKWARD_AIR_KB, 0x0102_08B0);
        assert_eq!(ids::SOFT_BONK, 0x0102_08B6);
        assert_eq!(ids::STANDING_DEATH, 0x0002_1311);
        assert_eq!(ids::FEET_STUCK_IN_GROUND, 0x0002_033C);
    }

    /// **Los retrocesos flojos deslizan siempre.**
    ///
    /// Su frame de corte es 100 y ninguna animación llega ahí. No es un número mágico: es
    /// la forma que tiene el original de decir «nunca dejes de deslizarte».
    #[test]
    fn los_retrocesos_flojos_deslizan_siempre() {
        for id in [ids::SOFT_BACKWARD_GROUND_KB, ids::SOFT_FORWARD_GROUND_KB] {
            let k = ground_knockback(id).expect("está en la tabla");
            assert_eq!(k.slide_until, 100);
            assert!(!k.heavy_landing, "y aterrizan sin ruido");
        }
    }

    /// Un retroceso hacia atrás desliza más que uno hacia adelante.
    #[test]
    fn hacia_atras_desliza_mas_que_hacia_adelante() {
        let atras = ground_knockback(ids::HARD_BACKWARD_GROUND_KB).expect("está");
        let adelante = ground_knockback(ids::HARD_FORWARD_GROUND_KB).expect("está");

        assert!(atras.slide_until > adelante.slide_until);
    }

    /// **La velocidad residual conserva el signo.**
    ///
    /// No se pone a cero: se fija a un valor mínimo con el sentido que llevara. Es lo que
    /// hace que al acabar el retroceso Mario siga orientado hacia donde salió despedido, y
    /// lo que decide el sentido si vuelve a quedarse en el aire.
    #[test]
    fn la_velocidad_residual_conserva_el_signo() {
        let llano = super::super::moving::FloorInfo::default();

        for (inicial, esperado) in [(20.0_f32, GROUND_KB_RESIDUAL), (-20.0, -GROUND_KB_RESIDUAL)] {
            let mut st = super::super::moving::MoveState {
                forward_vel: inicial,
                ..Default::default()
            };
            // Frame por encima del corte: toca fijar el residuo.
            ground_knockback_speed(&mut st, &llano, 50, 20);
            assert_eq!(st.forward_vel, esperado);
        }
    }

    /// El tope de velocidad se aplica a cada sentido por separado.
    #[test]
    fn el_tope_recorta_los_dos_sentidos() {
        let llano = super::super::moving::FloorInfo::default();

        let mut rapido = super::super::moving::MoveState {
            forward_vel: 90.0,
            ..Default::default()
        };
        ground_knockback_speed(&mut rapido, &llano, 0, 20);
        assert!(rapido.forward_vel <= GROUND_KB_MAX_SPEED);

        let mut atras = super::super::moving::MoveState {
            forward_vel: -90.0,
            ..Default::default()
        };
        ground_knockback_speed(&mut atras, &llano, 0, 20);
        assert!(atras.forward_vel >= -GROUND_KB_MAX_SPEED);
    }

    /// El sentido del retroceso aéreo sale del signo, y el cero cuenta como adelante.
    #[test]
    fn el_cero_cuenta_como_hacia_adelante() {
        assert_eq!(air_knockback_for(0.0), ids::FORWARD_AIR_KB);
        assert_eq!(air_knockback_for(5.0), ids::FORWARD_AIR_KB);
        assert_eq!(air_knockback_for(-0.1), ids::BACKWARD_AIR_KB);
    }

    /// Los retrocesos de sentido fijo van a 16; los de haber sido lanzado conservan el suyo.
    #[test]
    fn solo_los_retrocesos_por_golpe_fijan_la_velocidad() {
        assert_eq!(
            air_knockback(ids::BACKWARD_AIR_KB).expect("está").speed,
            Some(-AIR_KB_SPEED)
        );
        assert_eq!(
            air_knockback(ids::FORWARD_AIR_KB).expect("está").speed,
            Some(AIR_KB_SPEED)
        );
        assert_eq!(
            air_knockback(ids::THROWN_FORWARD).expect("está").speed,
            None,
            "lanzado conserva la velocidad del lanzamiento"
        );
        assert_eq!(air_knockback(ids::SOFT_BONK).expect("está").speed, None);
    }

    /// **Los retrocesos fuertes aterrizan igual con daño o sin él.**
    ///
    /// Ya están en su peor versión, así que la caída no puede empeorarlos.
    #[test]
    fn los_retrocesos_fuertes_aterrizan_igual_con_dano_o_sin_el() {
        for id in [ids::HARD_BACKWARD_AIR_KB, ids::HARD_FORWARD_AIR_KB] {
            let k = air_knockback(id).expect("está en la tabla");
            assert_eq!(k.land, k.hard_fall, "en {id:#010x}");
        }
    }

    /// El golpe flojo aterriza como una caída normal, no como un retroceso.
    #[test]
    fn el_golpe_flojo_aterriza_como_una_caida_normal() {
        let k = air_knockback(ids::SOFT_BONK).expect("está");
        assert_eq!(k.land, super::super::moving::ids::FREEFALL_LAND);
    }

    fn caida(altura: f32, vel_y: f32) -> FallContext {
        FallContext {
            peak_height: altura,
            pos_y: 0.0,
            vel_y,
            floor_normal_y: 1.0,
            ..FallContext::default()
        }
    }

    /// **Sin velocidad vertical suficiente no hay daño, por alto que se caiga.**
    ///
    /// Es lo que permite bajar una pendiente larguísima sin hacerse nada: la altura acumula
    /// pero la velocidad nunca llega al umbral.
    #[test]
    fn sin_velocidad_no_hay_dano_por_alta_que_sea_la_caida() {
        let (desenlace, dano) = check_fall_damage(&caida(100_000.0, -10.0));
        assert_eq!(desenlace, FallOutcome::None);
        assert_eq!(dano, 0);
    }

    /// Una caída grave estampa; una leve solo resta salud.
    #[test]
    fn la_caida_grave_estampa_y_la_leve_solo_duele() {
        let (grave, _) = check_fall_damage(&caida(4000.0, -60.0));
        assert_eq!(grave, FallOutcome::HardFall);

        let (leve, _) = check_fall_damage(&caida(2000.0, -60.0));
        assert_eq!(leve, FallOutcome::Damaged);

        let (nada, _) = check_fall_damage(&caida(500.0, -60.0));
        assert_eq!(nada, FallOutcome::None);
    }

    /// La gorra amortigua el daño, en los dos tramos.
    #[test]
    fn la_gorra_amortigua_el_dano() {
        for altura in [4000.0_f32, 2000.0] {
            let mut c = caida(altura, -60.0);
            c.cap_on_head = true;
            let (_, con) = check_fall_damage(&c);

            c.cap_on_head = false;
            let (_, sin) = check_fall_damage(&c);

            assert!(con < sin, "a {altura} de caída: {con} vs {sin}");
        }
    }

    /// **Un suelo resbaladizo perdona el daño leve, pero no el grave.**
    #[test]
    fn el_suelo_resbaladizo_solo_perdona_el_dano_leve() {
        let mut leve = caida(2000.0, -60.0);
        leve.floor_is_slippery = true;
        assert_eq!(check_fall_damage(&leve).0, FallOutcome::None);

        let mut grave = caida(4000.0, -60.0);
        grave.floor_is_slippery = true;
        assert_eq!(
            check_fall_damage(&grave).0,
            FallOutcome::HardFall,
            "el grave no se perdona"
        );
    }

    /// Girando no hay daño por caída.
    #[test]
    fn girando_no_hay_dano_por_caida() {
        let mut c = caida(4000.0, -60.0);
        c.twirling = true;
        assert_eq!(check_fall_damage(&c).0, FallOutcome::None);
    }

    /// **Clavarse gana al daño.**
    ///
    /// La misma caída sobre nieve blanda clava a Mario y sobre piedra lo daña. La
    /// comprobación de clavarse va antes y cortocircuita.
    #[test]
    fn clavarse_gana_al_dano() {
        let mut blando = caida(4000.0, -60.0);
        blando.terrain_is_soft = true;
        assert_eq!(check_fall_damage(&blando).0, FallOutcome::Stuck);
        assert_eq!(check_fall_damage(&blando).1, 0, "y no hace daño");

        // El mismo golpe sin nieve sí daña.
        assert_eq!(
            check_fall_damage(&caida(4000.0, -60.0)).0,
            FallOutcome::HardFall
        );
    }

    /// Clavarse pide además un suelo poco inclinado y que no sea duro.
    #[test]
    fn clavarse_pide_suelo_blando_y_llano() {
        let base = || {
            let mut c = caida(4000.0, -60.0);
            c.terrain_is_soft = true;
            c
        };

        let mut duro = base();
        duro.floor_is_hard = true;
        assert_ne!(check_fall_damage(&duro).0, FallOutcome::Stuck);

        let mut empinado = base();
        empinado.floor_normal_y = 0.5;
        assert_ne!(check_fall_damage(&empinado).0, FallOutcome::Stuck);

        // Y clavarse no necesita la velocidad mínima que sí pide el daño.
        let mut lento = base();
        lento.vel_y = 0.0;
        assert_eq!(check_fall_damage(&lento).0, FallOutcome::Stuck);
    }

    /// El umbral de daño leve es siempre 1150.
    ///
    /// La referencia tiene una rama que lo bajaría a 600, pero compara el estado de la
    /// acción con un identificador de acción — rangos incompatibles — y la marca ella misma
    /// como inalcanzable. Se documenta aquí para que nadie la «recupere».
    #[test]
    fn el_umbral_de_dano_leve_es_siempre_el_mismo() {
        assert_eq!(DAMAGE_FALL_HEIGHT, 1150.0);
    }
}
