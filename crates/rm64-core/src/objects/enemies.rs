//! Goomba y Bob-omb: los dos primeros enemigos con física propia.
//!
//! Reimplementación de `game/behaviors/goomba.inc.c` y `bobomb.inc.c`. Ver ADR-002.
//!
//! # Dos motores de movimiento con el signo de la gravedad al revés
//!
//! Es el detalle que más desconcierta al leer los dos juntos, y el que haría volar a un
//! Goomba si se «normalizara».
//!
//! La referencia tiene dos motores de objetos. Uno resta la gravedad
//! (`obj_behaviors.c:263`, `oVelY -= oGravity`) y el otro la suma
//! (`object_helpers.c:1847`, `oVelY += oGravity`). El Bob-omb usa el primero y guarda una
//! gravedad **positiva**; el Goomba usa el segundo y la guarda **negativa**.
//!
//! Los dos caen. Igualar los signos sin cambiar de motor haría que uno de los dos subiera.
//!
//! El segundo motor lleva además una anotación de la propia referencia: **no tiene velocidad
//! terminal**. Una caída larga acelera sin techo.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::behavior::Hitbox;

/// Cuál de los dos motores de movimiento usa un objeto.
///
/// Determina **el signo con el que se aplica su gravedad**, y por eso no es un detalle
/// interno: las constantes de cada enemigo solo tienen sentido junto a su motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveEngine {
    /// Resta la gravedad. `obj_behaviors.c:263`. Lo usa el Bob-omb.
    Subtractive,
    /// Suma la gravedad, y **sin velocidad terminal**. `object_helpers.c:1847`. Lo usa el
    /// Goomba.
    Additive,
}

impl MoveEngine {
    /// Aplica un frame de gravedad a la velocidad vertical.
    #[must_use]
    pub fn apply_gravity(self, vel_y: f32, gravity: f32) -> f32 {
        match self {
            Self::Subtractive => vel_y - gravity,
            Self::Additive => vel_y + gravity,
        }
    }
}

// ---------------------------------------------------------------------------
// Goomba
// ---------------------------------------------------------------------------

/// Velocidad vertical con la que sale el botín de un enemigo.
///
/// El `baseVelY` de 20 que `obj_die_if_health_non_positive` pasa a `obj_spawn_loot_yellow_coins`
/// (`game/obj_behaviors_2.c:630`). Es lo que hace que las monedas salten al morir el enemigo en
/// vez de aparecer pegadas al suelo.
pub const BOTIN_VEL_Y: f32 = 20.0;

/// Cuántas monedas suelta un Goomba de este tamaño al morir.
///
/// # El diminuto no suelta ninguna, y es explícito
///
/// El script de `bhvGoomba` declara `SET_INT(oNumLootCoins, 5)`, así que un Goomba trae cinco.
/// Pero `goomba_act_attacked_mario` le pone **el contador a cero justo antes de matarlo** cuando
/// es del tamaño diminuto (`behaviors/goomba.inc.c:219-221`), y es el único que muere por ahí:
/// los otros dos contestan saltando.
///
/// O sea que la línea que reparte botín existe para los tres tamaños y hoy solo el diminuto la
/// alcanza, con cero. Se escribe así —por tamaño y no «siempre cero»— porque lo que decide es el
/// tamaño, y el día que un Goomba grande muera de otra forma el número ya está puesto.
#[must_use]
pub const fn goomba_loot_coins(size: GoombaSize) -> u8 {
    match size {
        GoombaSize::Tiny => 0,
        GoombaSize::Regular => 1,
        GoombaSize::Huge => 5,
    }
}

/// Resuelve `sGoombaAttackHandlers[size & 1]` (`src/game/behaviors/goomba.inc.c:45-64`, `MOT-03`):
/// devuelve `Some(monedas_de_botin)` si el ataque de Mario mata al Goomba, o `None` si un Goomba
/// gigante absorbe un golpe flojo y contesta con [`GoombaAct::AttackedMario`].
#[must_use]
pub const fn goomba_attack_loot(
    size: GoombaSize,
    attack: crate::mario::interaction::AttackType,
    metal_cap: bool,
) -> Option<u8> {
    use crate::mario::interaction::AttackType as A;
    match size {
        GoombaSize::Tiny => Some(0),
        GoombaSize::Regular => Some(1),
        GoombaSize::Huge => {
            if matches!(attack, A::GroundPoundOrTwirl) {
                Some(5)
            } else if metal_cap || matches!(attack, A::FromAbove) {
                Some(1)
            } else {
                None
            }
        }
    }
}

/// Tamaños de Goomba. `include/object_constants.h:672-674`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GoombaSize {
    /// El normal.
    #[default]
    Regular = 0,
    /// El gigante: no muere de un pisotón cualquiera.
    Huge = 1,
    /// El diminuto: muere hasta de un roce.
    Tiny = 2,
}

/// Propiedades de un Goomba según su tamaño.
///
/// De `sGoombaProperties`. La escala no es solo visual: **multiplica la gravedad, la
/// velocidad y el impulso del salto**, así que un Goomba gigante se mueve como si el mundo
/// fuera más pequeño.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GoombaProperties {
    /// Escala del modelo y multiplicador de toda su física.
    pub scale: f32,
    /// Distancia a la que deja de dibujarse.
    pub draw_distance: i32,
    /// Daño que hace a Mario.
    pub damage: i16,
}

/// Propiedades por tamaño, en el orden del `enum`.
pub const GOOMBA_PROPERTIES: [GoombaProperties; 3] = [
    GoombaProperties {
        scale: 1.5,
        draw_distance: 4000,
        damage: 1,
    },
    GoombaProperties {
        scale: 3.5,
        draw_distance: 4000,
        damage: 2,
    },
    GoombaProperties {
        // El diminuto es **más pequeño que uno normal a escala uno**: 0.5.
        scale: 0.5,
        // Y se deja de ver a menos de la mitad de distancia.
        draw_distance: 1500,
        damage: 0,
    },
];

impl GoombaSize {
    /// Propiedades de este tamaño.
    #[must_use]
    pub fn properties(self) -> GoombaProperties {
        GOOMBA_PROPERTIES[self as usize]
    }

    /// Gravedad de este Goomba.
    ///
    /// **Negativa**, porque su motor la suma. Ver [`MoveEngine`].
    #[must_use]
    pub fn gravity(self) -> f32 {
        -8.0 / 3.0 * self.properties().scale
    }

    /// Impulso vertical de su salto.
    #[must_use]
    pub fn jump_velocity(self) -> f32 {
        50.0 / 3.0 * self.properties().scale
    }
}

/// Caja de colisión del Goomba. De `sGoombaHitbox`.
///
/// **El radio con el que hiere es más pequeño que con el que se le hiere**: 42 contra 72. Es
/// lo que hace que pisarlo sea más fácil que ser pisado por él.
pub const GOOMBA_HITBOX: Hitbox = Hitbox {
    radius: 72.0,
    height: 50.0,
    wall_radius: 0.0,
    downwards_offset: 0.0,
};
/// Radio con el que el Goomba hiere a Mario.
pub const GOOMBA_HURTBOX_RADIUS: f32 = 42.0;
/// Altura con la que el Goomba hiere a Mario.
pub const GOOMBA_HURTBOX_HEIGHT: f32 = 40.0;

/// Acciones del Goomba. `include/object_constants.h:667-669`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GoombaAct {
    /// Deambular, y perseguir a Mario si se acerca.
    #[default]
    Walk = 0,
    /// Acaba de atacar a Mario, o de recibir un golpe que no lo mata.
    AttackedMario = 1,
    /// En el aire.
    Jump = 2,
}

/// Distancia por debajo de la cual el Goomba persigue a Mario.
pub const GOOMBA_CHASE_RANGE: f32 = 500.0;
/// Velocidad relativa al perseguir.
pub const GOOMBA_CHASE_SPEED: f32 = 20.0;
/// Velocidad relativa al deambular.
pub const GOOMBA_WALK_SPEED: f32 = 4.0 / 3.0;
/// Velocidad por encima de la cual ya se considera que persigue.
///
/// Se compara contra esto para decidir si hay que dar el salto de aviso: si ya iba rápido,
/// no lo repite.
pub const GOOMBA_ALREADY_CHASING_SPEED: f32 = 2.0;
/// Con qué rapidez se acerca a su velocidad objetivo.
pub const GOOMBA_ACCEL: f32 = 0.4;
/// Giro por frame andando.
pub const GOOMBA_TURN_WALKING: i32 = 0x200;
/// Giro por frame en el aire. **Cuatro veces más ágil.**
pub const GOOMBA_TURN_JUMPING: i32 = 0x800;
/// Giro aleatorio pequeño al deambular.
pub const GOOMBA_RANDOM_TURN: i32 = 0x2000;
/// Giro aleatorio grande al saltar por aburrimiento.
pub const GOOMBA_RANDOM_TURN_JUMP: i32 = 0x6000;

/// Qué decide el Goomba este frame mientras deambula.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoombaDecision {
    /// Seguir deambulando.
    Wander,
    /// Empezar a perseguir a Mario, con salto de aviso si no lo hacía ya.
    Chase {
        /// Si toca el salto de aviso. Solo al arrancar la persecución, no en cada frame.
        with_jump: bool,
    },
    /// Girar al azar y seguir.
    RandomTurn,
    /// Saltar y girar mucho.
    JumpAndTurn,
}

/// Qué hace el Goomba mientras deambula.
///
/// Equivalente al cuerpo de `goomba_act_walk`.
///
/// # Perseguir es quince veces más rápido que pasear
///
/// La velocidad relativa pasa de `4/3` a `20`. No es un empujón: es otro modo de moverse, y
/// es lo que hace que un Goomba que te ve se sienta amenazante de verdad.
///
/// El salto de aviso **solo se da al empezar la persecución**, no en cada frame de ella: la
/// comprobación mira si ya iba rápido.
#[must_use]
pub fn goomba_decide(
    distance_to_mario: f32,
    relative_speed: f32,
    walk_timer: u16,
    roll: u16,
) -> GoombaDecision {
    if distance_to_mario < GOOMBA_CHASE_RANGE {
        return GoombaDecision::Chase {
            with_jump: relative_speed <= GOOMBA_ALREADY_CHASING_SPEED,
        };
    }

    if walk_timer != 0 {
        return GoombaDecision::Wander;
    }

    // Tres de cada cuatro veces gira; la cuarta salta. La referencia lo decide con los dos
    // bits bajos de un número al azar.
    if roll & 3 != 0 {
        GoombaDecision::RandomTurn
    } else {
        GoombaDecision::JumpAndTurn
    }
}

/// Si un Goomba de este tamaño muere al recibir un ataque flojo.
///
/// Equivalente a `goomba_act_attacked_mario`. **Solo el diminuto**: los otros dos responden
/// saltando hacia Mario, lo que en la práctica los hace más peligrosos tras un golpe fallido.
#[must_use]
pub fn goomba_dies_from_weak_attack(size: GoombaSize) -> bool {
    matches!(size, GoombaSize::Tiny)
}

// ---------------------------------------------------------------------------
// Bob-omb
// ---------------------------------------------------------------------------

/// Acciones del Bob-omb. `include/object_constants.h:145-150`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BobombAct {
    /// Patrullar tranquilo.
    #[default]
    Patrol = 0,
    /// Lanzado por los aires.
    Launched = 1,
    /// Persiguiendo a Mario con la mecha encendida.
    ChaseMario = 2,
    /// Explotando.
    Explode = 3,
    /// Muerto en lava.
    LavaDeath = 100,
    /// Muerto al caer del mapa.
    DeathPlaneDeath = 101,
}

/// Gravedad del Bob-omb.
///
/// **Positiva**, porque su motor la resta. Ver [`MoveEngine`].
pub const BOBOMB_GRAVITY: f32 = 2.5;
/// Rozamiento del Bob-omb.
pub const BOBOMB_FRICTION: f32 = 0.8;
/// Flotabilidad del Bob-omb.
pub const BOBOMB_BUOYANCY: f32 = 1.3;
/// Velocidad patrullando.
pub const BOBOMB_PATROL_SPEED: f32 = 5.0;
/// Velocidad persiguiendo. **Cuatro veces la de patrulla.**
pub const BOBOMB_CHASE_SPEED: f32 = 20.0;
/// Arco dentro del cual el Bob-omb «ve» a Mario y se enciende.
pub const BOBOMB_SIGHT_ARC: i16 = 0x2000;
/// Giro por frame persiguiendo.
pub const BOBOMB_TURN_CHASING: i32 = 0x800;
/// Frames que arde la mecha antes de estallar.
pub const BOBOMB_FUSE_FRAMES: u16 = 150;
/// A partir de este punto de la mecha, el humo sale más seguido.
///
/// Es la señal visual de que queda poco: el periodo pasa de ocho frames a dos.
pub const BOBOMB_FUSE_FAST_SMOKE: u16 = 120;
/// Radio alrededor de Mario dentro del cual el Bob-omb se actualiza.
pub const BOBOMB_ACTIVE_RADIUS: f32 = 4000.0;

/// Si el Bob-omb pasa de patrullar a perseguir.
///
/// Equivalente a la condición de `bobomb_act_patrol`. Pide **las dos cosas a la vez**: estar
/// de vuelta cerca de casa y tener a Mario dentro de su arco de visión. Un Bob-omb lejos de
/// su sitio no se enciende por mucho que lo tengas delante.
#[must_use]
pub fn bobomb_spots_mario(home_safe: bool, facing_dyaw: i16) -> bool {
    home_safe && (-BOBOMB_SIGHT_ARC..=BOBOMB_SIGHT_ARC).contains(&facing_dyaw)
}

/// Si la mecha ha llegado al final.
#[must_use]
pub const fn bobomb_fuse_expired(fuse_timer: u16) -> bool {
    fuse_timer > BOBOMB_FUSE_FRAMES
}

/// Cada cuántos frames sale humo de la mecha.
///
/// Equivalente al cálculo de periodo de `bhv_bobomb_loop`. La referencia lo escribe como una
/// máscara de bits —siete o uno— y por eso los periodos son ocho y dos, no siete y uno.
#[must_use]
pub const fn bobomb_smoke_period(fuse_timer: u16) -> u16 {
    if fuse_timer > BOBOMB_FUSE_FAST_SMOKE {
        2
    } else {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Los dos enemigos caen, con gravedades de signo opuesto.**
    ///
    /// Es el detalle que haría volar a uno de los dos si se «normalizara»: usan motores
    /// distintos y cada motor aplica la gravedad con un signo.
    #[test]
    fn los_dos_caen_con_gravedades_de_signo_opuesto() {
        let g_goomba = GoombaSize::Regular.gravity();
        assert!(g_goomba < 0.0, "la del Goomba es negativa");
        const { assert!(BOBOMB_GRAVITY > 0.0, "la del Bob-omb es positiva") };

        // Y aun así los dos bajan.
        let cae_goomba = MoveEngine::Additive.apply_gravity(0.0, g_goomba);
        let cae_bobomb = MoveEngine::Subtractive.apply_gravity(0.0, BOBOMB_GRAVITY);

        assert!(cae_goomba < 0.0, "el Goomba baja, quedó {cae_goomba}");
        assert!(cae_bobomb < 0.0, "y el Bob-omb también, quedó {cae_bobomb}");
    }

    /// Aplicar la gravedad del Goomba con el motor del Bob-omb lo haría subir.
    ///
    /// Es la comprobación que fija por qué el signo no se puede uniformar sin más.
    #[test]
    fn cruzar_los_motores_haria_volar_al_goomba() {
        let mal = MoveEngine::Subtractive.apply_gravity(0.0, GoombaSize::Regular.gravity());
        assert!(mal > 0.0, "con el motor equivocado subiría");
    }

    /// **La escala del Goomba multiplica toda su física, no solo su tamaño.**
    #[test]
    fn la_escala_del_goomba_multiplica_su_fisica() {
        let normal = GoombaSize::Regular;
        let gigante = GoombaSize::Huge;

        assert!(gigante.properties().scale > normal.properties().scale);
        assert!(gigante.gravity().abs() > normal.gravity().abs());
        assert!(gigante.jump_velocity() > normal.jump_velocity());
    }

    /// El diminuto es más pequeño que uno a escala natural y se ve de menos lejos.
    #[test]
    fn el_goomba_diminuto_es_menor_que_la_escala_natural() {
        let p = GoombaSize::Tiny.properties();
        assert_eq!(p.scale, 0.5);
        assert_eq!(p.damage, 0, "y no hace daño");
        assert!(p.draw_distance < GoombaSize::Regular.properties().draw_distance);
    }

    /// **El Goomba hiere con menos alcance del que se le puede herir.**
    ///
    /// Es lo que hace que pisarlo sea más fácil que ser pisado.
    #[test]
    fn el_goomba_hiere_con_menos_alcance_del_que_recibe() {
        const { assert!(GOOMBA_HURTBOX_RADIUS < GOOMBA_HITBOX.radius) };
        const { assert!(GOOMBA_HURTBOX_HEIGHT < GOOMBA_HITBOX.height) };
    }

    /// **Perseguir es quince veces más rápido que pasear.**
    #[test]
    fn perseguir_es_quince_veces_mas_rapido_que_pasear() {
        let ratio = GOOMBA_CHASE_SPEED / GOOMBA_WALK_SPEED;
        assert!((ratio - 15.0).abs() < 0.01, "quedó {ratio}");
    }

    /// **El salto de aviso solo se da al empezar la persecución.**
    ///
    /// Si ya iba rápido, no lo repite: la comprobación mira su velocidad actual.
    #[test]
    fn el_salto_de_aviso_solo_se_da_al_empezar() {
        // Parado y con Mario cerca: salta.
        assert_eq!(
            goomba_decide(100.0, 0.0, 0, 0),
            GoombaDecision::Chase { with_jump: true }
        );

        // Ya persiguiendo: no vuelve a saltar.
        assert_eq!(
            goomba_decide(100.0, GOOMBA_CHASE_SPEED, 0, 0),
            GoombaDecision::Chase { with_jump: false }
        );
    }

    /// Lejos de Mario, el temporizador manda.
    #[test]
    fn lejos_de_mario_manda_el_temporizador() {
        // Con tiempo por delante, sigue deambulando.
        assert_eq!(goomba_decide(5000.0, 0.0, 50, 0), GoombaDecision::Wander);

        // Agotado, decide: tres de cada cuatro veces gira.
        assert_eq!(goomba_decide(5000.0, 0.0, 0, 1), GoombaDecision::RandomTurn);
        assert_eq!(goomba_decide(5000.0, 0.0, 0, 2), GoombaDecision::RandomTurn);
        assert_eq!(goomba_decide(5000.0, 0.0, 0, 3), GoombaDecision::RandomTurn);
        // Y la cuarta salta.
        assert_eq!(
            goomba_decide(5000.0, 0.0, 0, 4),
            GoombaDecision::JumpAndTurn
        );
    }

    /// **En el aire el Goomba gira cuatro veces más rápido que andando.**
    ///
    /// Es lo que le permite corregir el rumbo a mitad de salto y caerte encima.
    #[test]
    fn en_el_aire_el_goomba_gira_mas_rapido() {
        assert_eq!(GOOMBA_TURN_JUMPING, GOOMBA_TURN_WALKING * 4);
    }

    /// **Solo el Goomba diminuto muere de un ataque flojo.**
    ///
    /// Los otros dos responden saltando hacia Mario, lo que los hace más peligrosos tras un
    /// golpe fallido que antes de él.
    #[test]
    fn solo_el_goomba_diminuto_muere_de_un_ataque_flojo() {
        assert!(goomba_dies_from_weak_attack(GoombaSize::Tiny));
        assert!(!goomba_dies_from_weak_attack(GoombaSize::Regular));
        assert!(!goomba_dies_from_weak_attack(GoombaSize::Huge));
    }

    /// Los índices de acción son los de la referencia.
    #[test]
    fn los_indices_de_accion_son_los_de_la_referencia() {
        assert_eq!(GoombaAct::Walk as u8, 0);
        assert_eq!(GoombaAct::AttackedMario as u8, 1);
        assert_eq!(GoombaAct::Jump as u8, 2);

        assert_eq!(BobombAct::Patrol as u8, 0);
        assert_eq!(BobombAct::Launched as u8, 1);
        assert_eq!(BobombAct::ChaseMario as u8, 2);
        assert_eq!(BobombAct::Explode as u8, 3);
        // Las de muerte van en el rango alto, que es lo que las marca como especiales.
        assert_eq!(BobombAct::LavaDeath as u8, 100);
        assert_eq!(BobombAct::DeathPlaneDeath as u8, 101);
    }

    /// **El Bob-omb necesita las dos condiciones para encenderse.**
    ///
    /// Uno lejos de su sitio no se enciende por mucho que lo tengas delante.
    #[test]
    fn el_bobomb_necesita_las_dos_condiciones() {
        // Las dos: se enciende.
        assert!(bobomb_spots_mario(true, 0));

        // Solo en casa, mirando a otro lado: no.
        assert!(!bobomb_spots_mario(true, 0x4000));

        // Mirándote pero lejos de casa: tampoco.
        assert!(!bobomb_spots_mario(false, 0));
    }

    /// El arco de visión del Bob-omb es estrecho: un cuarto de vuelta a cada lado.
    #[test]
    fn el_arco_de_vision_del_bobomb_es_estrecho() {
        assert!(bobomb_spots_mario(true, BOBOMB_SIGHT_ARC));
        assert!(!bobomb_spots_mario(true, BOBOMB_SIGHT_ARC + 1));
        assert!(bobomb_spots_mario(true, -BOBOMB_SIGHT_ARC));
    }

    /// Perseguir cuadruplica la velocidad del Bob-omb.
    #[test]
    fn perseguir_cuadruplica_la_velocidad_del_bobomb() {
        assert_eq!(BOBOMB_CHASE_SPEED, BOBOMB_PATROL_SPEED * 4.0);
    }

    /// La mecha estalla pasados sus frames, no al llegar.
    #[test]
    fn la_mecha_estalla_pasado_su_plazo() {
        assert!(!bobomb_fuse_expired(BOBOMB_FUSE_FRAMES));
        assert!(bobomb_fuse_expired(BOBOMB_FUSE_FRAMES + 1));
    }

    /// **El humo se acelera cuando queda poco.**
    ///
    /// El periodo pasa de ocho frames a dos: es el aviso visual de que va a estallar.
    #[test]
    fn el_humo_se_acelera_cuando_queda_poco() {
        assert_eq!(bobomb_smoke_period(0), 8);
        assert_eq!(bobomb_smoke_period(BOBOMB_FUSE_FAST_SMOKE), 8);
        assert_eq!(bobomb_smoke_period(BOBOMB_FUSE_FAST_SMOKE + 1), 2);

        // Y queda margen entre que se acelera y que estalla.
        const { assert!(BOBOMB_FUSE_FAST_SMOKE < BOBOMB_FUSE_FRAMES) };
    }

    /// Los descriptores compilados de los dos existen y apuntan a sus funciones.
    #[test]
    fn los_descriptores_compilados_apuntan_a_sus_funciones() {
        let goomba = rm64_assets::behaviors::behavior("bhvGoomba").expect("debería estar");
        assert!(
            goomba.loop_fn.contains(&"bhv_goomba_update"),
            "su bucle es {:?}",
            goomba.loop_fn
        );

        let bobomb = rm64_assets::behaviors::behavior("bhvBobomb").expect("debería estar");
        assert!(
            bobomb.loop_fn.contains(&"bhv_bobomb_loop"),
            "su bucle es {:?}",
            bobomb.loop_fn
        );
    }
}
