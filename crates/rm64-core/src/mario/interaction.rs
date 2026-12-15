//! Interacción con objetos: qué cuenta como ataque, qué se puede coger, y qué duele.
//!
//! Reimplementación del núcleo de `game/interaction.c`. Ver ADR-002.
//!
//! # Qué cubre y qué no
//!
//! Cubre las cinco piezas de las que **depende todo lo demás**: decidir qué tipo de
//! interacción es, si se puede agarrar, cuánto daño hace, y a qué retroceso lleva.
//!
//! No cubre las cuarenta funciones `interact_*` de objetos concretos —moneda, estrella,
//! puerta, cañón, tornado—: cada una necesita el comportamiento de su objeto, y esos aún no
//! existen. Todas se apoyan en lo que hay aquí.
//!
//! # Atacar no es un estado, es una geometría
//!
//! Mario no «está atacando»: **ataca en una dirección y con un arco**. Un puñetazo cubre 120°
//! y un tropiezo 180°, así que el mismo golpe acierta o falla según dónde esté el enemigo. Y
//! si nada de eso aplica, todavía queda pisarlo o darle desde abajo, que dependen solo de
//! quién está más alto.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::Vec3f;

/// Banderas de acción que la interacción consulta. Ver [`super::actions`].
mod mario_flags {
    /// La acción ataca. `include/sm64.h:163`.
    pub const ATTACKING: u32 = 1 << 23;
    /// La acción es aérea.
    pub const AIR: u32 = 1 << 11;
}

/// Tipos de interacción. Valores de `game/interaction.c:27-34`.
///
/// Son banderas de un bit, aunque la lógica solo produce una a la vez.
pub mod kinds {
    /// Culada o tirabuzón desde el aire.
    pub const GROUND_POUND_OR_TWIRL: u32 = 1 << 0;
    /// Puñetazo.
    pub const PUNCH: u32 = 1 << 1;
    /// Patada.
    pub const KICK: u32 = 1 << 2;
    /// Barrido bajo.
    pub const TRIP: u32 = 1 << 3;
    /// Patada deslizante.
    pub const SLIDE_KICK: u32 = 1 << 4;
    /// Embestida rápida o caparazón.
    pub const FAST_ATTACK_OR_SHELL: u32 = 1 << 5;
    /// Caer encima.
    pub const HIT_FROM_ABOVE: u32 = 1 << 6;
    /// Golpear desde abajo.
    pub const HIT_FROM_BELOW: u32 = 1 << 7;
}

/// Arco de un ataque frontal: 120° en total, 60 a cada lado.
pub const FRONTAL_ARC: i16 = 0x2AAA;
/// Arco de un barrido: 180° en total, 90 a cada lado.
pub const TRIP_ARC: i16 = 0x4000;
/// Velocidad a partir de la cual moverse ya es un ataque.
pub const FAST_ATTACK_SPEED: f32 = 26.0;
/// Arco dentro del cual se puede agarrar un objeto: el mismo que el de un puñetazo.
pub const GRAB_ARC: i16 = 0x2AAA;
/// Arco dentro del cual se puede agarrar a Bowser: mucho más ancho.
pub const BOWSER_GRAB_ARC: i16 = 0x5555;

/// Lo que Mario está haciendo, desde el punto de vista de un ataque.
///
/// La referencia lo saca de banderas que pone la animación en curso. Un puñetazo solo golpea
/// durante los frames en los que el puño está fuera, y de ahí que se pueda fallar un golpe
/// que parecía dado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AttackFlags {
    /// El puño está fuera.
    pub punching: bool,
    /// La pierna está fuera.
    pub kicking: bool,
    /// Está barriendo por abajo.
    pub tripping: bool,
}

/// Lo que hace falta saber para decidir el tipo de interacción.
#[derive(Clone, Copy, Debug, Default)]
pub struct InteractionContext {
    /// Acción actual de Mario.
    pub action: u32,
    /// Banderas de ataque de la animación en curso.
    pub attack: AttackFlags,
    /// Estado de la acción. Solo lo mira el aterrizaje de culada.
    pub action_state: u16,
    /// Rumbo de Mario.
    pub face_yaw: i16,
    /// Rumbo de Mario hacia el objeto.
    pub angle_to_object: i16,
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Velocidad vertical.
    pub vel_y: f32,
    /// Altura de Mario.
    pub pos_y: f32,
    /// Altura del objeto.
    pub object_y: f32,
}

/// Rumbo de un punto hacia otro, en el plano horizontal.
///
/// Equivalente a `mario_obj_angle_to_object`. El orden de argumentos de `atan2s` es `(z, x)`,
/// como en el resto del proyecto.
#[must_use]
pub fn angle_to_object(from: Vec3f, to: Vec3f) -> i16 {
    rm64_math::atan2s(to.z - from.z, to.x - from.x)
}

/// Qué tipo de interacción produce el estado actual de Mario.
///
/// Equivalente a `determine_interaction`.
///
/// # Los golpes tienen arco, y no todos el mismo
///
/// Puñetazo y patada cubren 120°; el barrido, 180. Con el enemigo justo al borde, uno acierta
/// y el otro no.
///
/// # Caer encima solo cuenta si no había ataque
///
/// La comprobación de altura va **después** y solo si no se decidió nada antes. La referencia
/// lo anota: es lo que evita que una culada se degrade a un simple pisotón.
#[must_use]
pub fn determine_interaction(ctx: &InteractionContext) -> u32 {
    use mario_flags::{AIR, ATTACKING};
    let mut interaction = 0;

    if ctx.action & ATTACKING != 0 {
        let dyaw = ctx.angle_to_object.wrapping_sub(ctx.face_yaw);
        let dentro = |arco: i16| (-arco..=arco).contains(&dyaw);

        if ctx.action == super::stationary::ids::PUNCHING
            || ctx.action == super::moving::ids::MOVE_PUNCHING
            || ctx.action == JUMP_KICK_ACTION
        {
            // Las tres se comprueban por separado y sin `else`: la última que acierte gana.
            if ctx.attack.punching && dentro(FRONTAL_ARC) {
                interaction = kinds::PUNCH;
            }
            if ctx.attack.kicking && dentro(FRONTAL_ARC) {
                interaction = kinds::KICK;
            }
            if ctx.attack.tripping && dentro(TRIP_ARC) {
                interaction = kinds::TRIP;
            }
        } else if ctx.action == GROUND_POUND_ACTION || ctx.action == TWIRLING_ACTION {
            if ctx.vel_y < 0.0 {
                interaction = kinds::GROUND_POUND_OR_TWIRL;
            }
        } else if ctx.action == GROUND_POUND_LAND_ACTION || ctx.action == TWIRL_LAND_ACTION {
            // La referencia anota que esta comprobación es casi siempre cierta, y que el
            // estado de acción la deja activa solo durante el primer frame.
            if ctx.vel_y < 0.0 && ctx.action_state == 0 {
                interaction = kinds::GROUND_POUND_OR_TWIRL;
            }
        } else if ctx.action == super::sliding::ids::SLIDE_KICK
            || ctx.action == super::sliding::ids::SLIDE_KICK_SLIDE
        {
            interaction = kinds::SLIDE_KICK;
        } else if ctx.forward_vel <= -FAST_ATTACK_SPEED || FAST_ATTACK_SPEED <= ctx.forward_vel {
            // Ir muy rápido es un ataque por sí solo.
            interaction = kinds::FAST_ATTACK_OR_SHELL;
        }
    }

    // Solo si no se decidió nada antes: es lo que evita que una culada se degrade a pisotón.
    if interaction == 0 && ctx.action & AIR != 0 {
        if ctx.vel_y < 0.0 {
            if ctx.pos_y > ctx.object_y {
                interaction = kinds::HIT_FROM_ABOVE;
            }
        } else if ctx.pos_y < ctx.object_y {
            interaction = kinds::HIT_FROM_BELOW;
        }
    }

    interaction
}

/// Tipos de ataque que recibe el objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttackType {
    /// Ninguno: hubo contacto pero no ataque.
    None,
    /// Culada o tirabuzón.
    GroundPoundOrTwirl,
    /// Puñetazo.
    Punch,
    /// Patada o barrido. **Los dos dan el mismo tipo.**
    KickOrTrip,
    /// Embestida rápida, caparazón o patada deslizante.
    FastAttack,
    /// Desde arriba.
    FromAbove,
    /// Desde abajo.
    FromBelow,
}

/// Qué ataque recibe el objeto según el tipo de interacción.
///
/// Equivalente a `attack_object`.
///
/// **Patada y barrido colapsan en el mismo tipo**, igual que la patada deslizante y la
/// embestida rápida. Al objeto le llegan menos distinciones de las que Mario hace.
#[must_use]
pub fn attack_object(interaction: u32) -> AttackType {
    match interaction {
        kinds::GROUND_POUND_OR_TWIRL => AttackType::GroundPoundOrTwirl,
        kinds::PUNCH => AttackType::Punch,
        kinds::KICK | kinds::TRIP => AttackType::KickOrTrip,
        kinds::SLIDE_KICK | kinds::FAST_ATTACK_OR_SHELL => AttackType::FastAttack,
        kinds::HIT_FROM_ABOVE => AttackType::FromAbove,
        kinds::HIT_FROM_BELOW => AttackType::FromBelow,
        _ => AttackType::None,
    }
}

/// Si Mario puede agarrar algo estando en esta acción.
///
/// Equivalente a `able_to_grab_object`.
///
/// **Solo dos situaciones lo permiten**: zambullirse —siempre que el objeto no sea de los que
/// agarran a Mario— o dar un puñetazo en su primera mitad. Fuera de ahí, Mario rebota contra
/// las cosas en vez de cogerlas.
#[must_use]
pub fn able_to_grab_object(action: u32, action_arg: u32, object_grabs_mario: bool) -> bool {
    if action == super::sliding::ids::DIVE_SLIDE || action == super::jumps::ids::DIVE {
        return !object_grabs_mario;
    }
    if action == super::stationary::ids::PUNCHING || action == super::moving::ids::MOVE_PUNCHING {
        // El puñetazo agarra solo en sus dos primeros tramos: pasado eso, el puño ya va de
        // vuelta.
        return action_arg < 2;
    }
    false
}

/// Resultado de intentar agarrar un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrabResult {
    /// No se agarró.
    Missed,
    /// Se agarró estando en el aire: no hay acción de recoger.
    GrabbedInAir,
    /// Se agarró en tierra, con la acción de recoger correspondiente.
    Grabbed(u32),
    /// Se agarró a Bowser, orientando a Mario hacia él.
    GrabbedBowser {
        /// Rumbo al que queda mirando Mario: **el de Bowser**, no el que va hacia él.
        face_yaw: i16,
    },
}

/// Intenta agarrar el objeto con el que Mario está en contacto.
///
/// Equivalente a `mario_check_object_grab`.
///
/// # Bowser va aparte y tiene el doble de margen
///
/// A Bowser se le agarra por la cola desde un arco de `0x5555` —unos 120° a cada lado— y
/// mirando a **su** rumbo, no al que va de Mario hacia él. Lo demás se agarra desde un arco de
/// puñetazo mirando hacia el objeto. Son dos comprobaciones distintas, no la misma con otro
/// número.
#[must_use]
pub fn check_object_grab(
    action: u32,
    face_yaw: i16,
    angle_to_obj: i16,
    object_yaw: i16,
    is_bowser: bool,
    diving: bool,
) -> GrabResult {
    use mario_flags::AIR;

    if is_bowser {
        let dyaw = face_yaw.wrapping_sub(object_yaw);
        if (-BOWSER_GRAB_ARC..=BOWSER_GRAB_ARC).contains(&dyaw) {
            return GrabResult::GrabbedBowser {
                face_yaw: object_yaw,
            };
        }
        return GrabResult::Missed;
    }

    let dyaw = angle_to_obj.wrapping_sub(face_yaw);
    if (-GRAB_ARC..=GRAB_ARC).contains(&dyaw) {
        if action & AIR != 0 {
            // En el aire se agarra pero no hay acción de recoger: Mario sigue cayendo con el
            // objeto ya en brazos.
            return GrabResult::GrabbedInAir;
        }
        return GrabResult::Grabbed(if diving {
            DIVE_PICKING_UP_ACTION
        } else {
            PICKING_UP_ACTION
        });
    }

    GrabResult::Missed
}

/// Daño que hace un objeto, según lo que Mario lleve puesto.
///
/// Equivalente a `take_damage_from_interact_object`.
///
/// # La gorra normal amortigua la mitad
///
/// Sin gorra en la cabeza el daño sube **la mitad, redondeando hacia arriba**. Con la metálica
/// baja a cero. El valor devuelto es el daño en sectores; el contador de dolor sube cuatro
/// veces eso.
#[must_use]
pub fn damage_from_object(base: i16, cap_on_head: bool, metal_cap: bool) -> i16 {
    if metal_cap {
        return 0;
    }

    let mut damage = base;
    if !cap_on_head {
        // División entera con redondeo hacia arriba, como en el original.
        damage += (damage + 1) / 2;
    }
    damage
}

/// Cuánto sube el contador de dolor por cada punto de daño.
pub const HURT_PER_DAMAGE: i16 = 4;

/// Velocidad hacia adelante que impone un empujón fuerte.
pub const BIG_KNOCKBACK_SPEED: f32 = 40.0;
/// Velocidad mínima de retroceso en tierra o aire.
pub const KNOCKBACK_MIN_SPEED: f32 = 16.0;
/// Velocidad mínima de retroceso en el agua.
pub const KNOCKBACK_MIN_SPEED_WATER: f32 = 28.0;
/// Impulso vertical mínimo al ser golpeado bajo el agua desde abajo.
pub const KNOCKBACK_WATER_RISE: f32 = 20.0;
/// Daño a partir del cual el retroceso es de fuerza media.
pub const KNOCKBACK_MEDIUM_DAMAGE: i16 = 2;
/// Daño a partir del cual el retroceso es fuerte.
pub const KNOCKBACK_STRONG_DAMAGE: i16 = 4;
/// Salud por debajo de la cual cualquier golpe es fuerte.
pub const KNOCKBACK_LOW_HEALTH: i16 = 0x100;

/// En qué medio recibe Mario el golpe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terrain {
    /// En el suelo.
    Ground = 0,
    /// En el aire, colgado o en un poste.
    Air = 1,
    /// En el agua.
    Water = 2,
}

/// Retrocesos hacia adelante, por medio y por fuerza.
///
/// Equivalente a `sForwardKnockbackActions`.
///
/// **En el agua las tres fuerzas dan lo mismo.** No hay retroceso fuerte bajo el agua: el
/// medio ya frena bastante.
pub const FORWARD_KNOCKBACK: [[u32; 3]; 3] = [
    [
        super::knockback::ids::SOFT_FORWARD_GROUND_KB,
        super::knockback::ids::FORWARD_GROUND_KB,
        super::knockback::ids::HARD_FORWARD_GROUND_KB,
    ],
    [
        super::knockback::ids::FORWARD_AIR_KB,
        super::knockback::ids::FORWARD_AIR_KB,
        super::knockback::ids::HARD_FORWARD_AIR_KB,
    ],
    [
        super::water::ids::FORWARD_WATER_KB,
        super::water::ids::FORWARD_WATER_KB,
        super::water::ids::FORWARD_WATER_KB,
    ],
];

/// Retrocesos hacia atrás, por medio y por fuerza.
///
/// Equivalente a `sBackwardKnockbackActions`.
pub const BACKWARD_KNOCKBACK: [[u32; 3]; 3] = [
    [
        super::knockback::ids::SOFT_BACKWARD_GROUND_KB,
        super::knockback::ids::BACKWARD_GROUND_KB,
        super::knockback::ids::HARD_BACKWARD_GROUND_KB,
    ],
    [
        super::knockback::ids::BACKWARD_AIR_KB,
        super::knockback::ids::BACKWARD_AIR_KB,
        super::knockback::ids::HARD_BACKWARD_AIR_KB,
    ],
    [
        super::water::ids::BACKWARD_WATER_KB,
        super::water::ids::BACKWARD_WATER_KB,
        super::water::ids::BACKWARD_WATER_KB,
    ],
];

/// Índice de fuerza del retroceso.
///
/// Equivalente al cálculo de `strengthIndex`.
///
/// **Quedarse sin salud lo sube al máximo**, por poco que pegue el enemigo. Es lo que hace
/// que el último golpe antes de morir mande a Mario volando.
#[must_use]
pub fn knockback_strength(damage: i16, health: i16, hurt_counter: i16) -> usize {
    let restante = health - 0x40 * hurt_counter;

    if restante < KNOCKBACK_LOW_HEALTH || damage >= KNOCKBACK_STRONG_DAMAGE {
        2
    } else if damage >= KNOCKBACK_MEDIUM_DAMAGE {
        1
    } else {
        0
    }
}

/// Estado que el retroceso por golpe lee y escribe.
#[derive(Clone, Copy, Debug, Default)]
pub struct KnockbackState {
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Velocidad vertical.
    pub vel_y: f32,
    /// Rumbo.
    pub face_yaw: i16,
}

/// Decide el retroceso de un golpe y aplica su velocidad.
///
/// Equivalente a `determine_knockback_action`.
///
/// # Mario siempre acaba mirando al enemigo, o justo al contrario
///
/// Lo primero que hace es girarlo hacia el objeto. Si ya lo tenía delante, **invierte la
/// velocidad** y sale hacia atrás; si lo tenía detrás, le da media vuelta más y sale hacia
/// adelante. En los dos casos huye del golpe, pero por caminos distintos.
///
/// Bajo el agua además hay impulso vertical, y **su signo depende de quién esté más alto**:
/// golpeado desde abajo Mario sube, golpeado desde arriba se le corta la subida.
pub fn determine_knockback_action(
    st: &mut KnockbackState,
    terrain: Terrain,
    strength: usize,
    angle_to_obj: i16,
    pos_y: f32,
    object_y: f32,
) -> u32 {
    let facing_dyaw = angle_to_obj.wrapping_sub(st.face_yaw);
    st.face_yaw = angle_to_obj;

    if terrain == Terrain::Water {
        if st.forward_vel < KNOCKBACK_MIN_SPEED_WATER {
            st.forward_vel = KNOCKBACK_MIN_SPEED_WATER;
        }
        if pos_y >= object_y {
            if st.vel_y < KNOCKBACK_WATER_RISE {
                st.vel_y = KNOCKBACK_WATER_RISE;
            }
        } else if st.vel_y > 0.0 {
            st.vel_y = 0.0;
        }
    } else if st.forward_vel < KNOCKBACK_MIN_SPEED {
        st.forward_vel = KNOCKBACK_MIN_SPEED;
    }

    let medio = terrain as usize;

    if (-0x4000..=0x4000).contains(&facing_dyaw) {
        // Lo tenía delante: sale rebotado hacia atrás.
        st.forward_vel *= -1.0;
        BACKWARD_KNOCKBACK[medio][strength]
    } else {
        // Lo tenía detrás: media vuelta y sale hacia adelante.
        st.face_yaw = st.face_yaw.wrapping_add(i16::MIN);
        FORWARD_KNOCKBACK[medio][strength]
    }
}

/// Interacciones que cuentan como ataque **salvo desde abajo**.
///
/// Equivalente a `INT_ATTACK_NOT_FROM_BELOW`. Es la máscara que usan los enemigos pisables:
/// darles desde abajo no los mata, te hace daño a ti.
pub const ATTACK_NOT_FROM_BELOW: u32 = kinds::GROUND_POUND_OR_TWIRL
    | kinds::PUNCH
    | kinds::KICK
    | kinds::TRIP
    | kinds::SLIDE_KICK
    | kinds::FAST_ATTACK_OR_SHELL
    | kinds::HIT_FROM_ABOVE;

/// Cualquier interacción que cuente como ataque.
///
/// Equivalente a `INT_ANY_ATTACK`. Se diferencia de la anterior en que **incluye golpear
/// desde abajo**, que a algunos objetos sí les afecta.
pub const ANY_ATTACK: u32 = ATTACK_NOT_FROM_BELOW | kinds::HIT_FROM_BELOW;

/// Impulso vertical al rebotar sobre un enemigo pisado.
pub const BOUNCE_OFF_VEL_Y: f32 = 30.0;
/// Impulso vertical al rebotar con tirabuzón. **Casi el triple.**
pub const BOUNCE_OFF_VEL_Y_TWIRL: f32 = 80.0;
/// Retroceso tras acertar un golpe cuerpo a cuerpo, en el aire.
pub const ATTACK_RECOIL_AIR: f32 = -16.0;
/// Retroceso tras acertar un golpe cuerpo a cuerpo, en tierra. **El triple que en el aire.**
pub const ATTACK_RECOIL_GROUND: f32 = -48.0;

/// Cuántos objetos puede tocar a la vez un objeto.
///
/// La referencia guarda cuatro y descarta el resto. Con más de cuatro solapes simultáneos,
/// los que sobran no registran contacto.
pub const MAX_COLLIDED_OBJS: usize = 4;

/// Si dos cajas de objeto se solapan.
///
/// Equivalente a `detect_object_hitbox_overlap`.
///
/// # Es un cilindro, no una esfera
///
/// La distancia horizontal se compara contra la suma de radios, y la vertical va aparte
/// comprobando que las dos franjas de altura se cruzan. Una esfera daría resultados distintos
/// justo en los bordes — que es donde se decide si pisas al Goomba o te da él.
///
/// La comparación horizontal es **estricta**: a distancia exactamente igual a la suma de
/// radios no hay contacto.
#[must_use]
pub fn hitbox_overlap(a: &Cylinder, b: &Cylinder) -> bool {
    let dx = a.pos.x - b.pos.x;
    let dz = a.pos.z - b.pos.z;
    let distancia = libm::sqrtf(dx * dx + dz * dz);

    if a.radius + b.radius <= distancia {
        return false;
    }

    let a_bajo = a.pos.y - a.down_offset;
    let b_bajo = b.pos.y - b.down_offset;
    let a_alto = a_bajo + a.height;
    let b_alto = b_bajo + b.height;

    // Las dos franjas verticales tienen que cruzarse.
    a_bajo <= b_alto && a_alto >= b_bajo
}

/// La caja de un objeto en el mundo, tal y como la ve el test de solape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    /// Centro de la base, antes de aplicar el desplazamiento.
    pub pos: Vec3f,
    /// Radio horizontal.
    pub radius: f32,
    /// Altura.
    pub height: f32,
    /// Cuánto baja la base respecto al origen del objeto.
    pub down_offset: f32,
}

/// Qué pasa al tocar un enemigo pisable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BounceTop {
    /// Mario lo ataca. Lleva el tipo de ataque y si rebota encima.
    Attacked {
        /// Tipo de interacción que se produjo.
        interaction: u32,
        /// Si Mario sale rebotado hacia arriba.
        bounces_off: bool,
    },
    /// El enemigo hiere a Mario.
    Damaged,
}

/// Resuelve el contacto con un enemigo pisable.
///
/// Equivalente a `interact_bounce_top`, que es el manejador del Goomba.
///
/// # La gorra metálica convierte cualquier roce en ataque
///
/// No pasa por la comprobación de geometría: con ella puesta, tocar un enemigo lo mata
/// aunque Mario esté quieto. Es lo que hace que el metal se sienta invulnerable de verdad y
/// no solo resistente.
///
/// # Desde abajo no vale
///
/// La máscara excluye golpear desde abajo. Saltar contra un Goomba desde debajo **no lo
/// mata**: te hace daño a ti.
#[must_use]
pub fn interact_bounce_top(ctx: &InteractionContext, metal_cap: bool) -> BounceTop {
    let interaction = if metal_cap {
        kinds::FAST_ATTACK_OR_SHELL
    } else {
        determine_interaction(ctx)
    };

    if interaction & ATTACK_NOT_FROM_BELOW != 0 {
        BounceTop::Attacked {
            interaction,
            bounces_off: interaction & kinds::HIT_FROM_ABOVE != 0,
        }
    } else {
        BounceTop::Damaged
    }
}

/// Retroceso de Mario tras acertar un golpe cuerpo a cuerpo.
///
/// Equivalente a `bounce_back_from_attack`. Devuelve la velocidad hacia adelante, o `None`
/// si este ataque no produce retroceso.
///
/// **En tierra el retroceso es el triple que en el aire.** Es lo que hace que dar un
/// puñetazo de pie te separe del enemigo y darlo saltando casi no.
#[must_use]
pub fn attack_recoil(interaction: u32, airborne: bool) -> Option<f32> {
    if interaction & (kinds::PUNCH | kinds::KICK | kinds::TRIP) == 0 {
        return None;
    }

    Some(if airborne {
        ATTACK_RECOIL_AIR
    } else {
        ATTACK_RECOIL_GROUND
    })
}

/// Altura y velocidad a la que Mario queda tras rebotar sobre un objeto.
///
/// Equivalente a `bounce_off_object`. **Lo coloca encima del objeto**, no donde estaba: la
/// altura se fija a la del objeto más su caja, así que pisar corrige la posición además de
/// dar impulso.
#[must_use]
pub fn bounce_off_object(object_y: f32, object_height: f32, twirl: bool) -> (f32, f32) {
    let vel_y = if twirl {
        BOUNCE_OFF_VEL_Y_TWIRL
    } else {
        BOUNCE_OFF_VEL_Y
    };
    (object_y + object_height, vel_y)
}

/// Identificador de la patada en salto. `include/sm64.h:286`.
const JUMP_KICK_ACTION: u32 = 0x0180_08AC;
/// Identificador de la culada. Ver [`super::jumps::ids`].
const GROUND_POUND_ACTION: u32 = super::jumps::ids::GROUND_POUND;
/// Identificador del tirabuzón. `include/sm64.h:279`.
const TWIRLING_ACTION: u32 = 0x1080_08A4;
/// Identificador del aterrizaje de culada. `include/sm64.h:208`.
const GROUND_POUND_LAND_ACTION: u32 = 0x0080_023C;
/// Identificador del aterrizaje de tirabuzón. `include/sm64.h:204`.
const TWIRL_LAND_ACTION: u32 = 0x1880_0238;
/// Identificador de recoger un objeto. `include/sm64.h:410`.
const PICKING_UP_ACTION: u32 = 0x0000_0383;
/// Identificador de recoger un objeto tras zambullirse. `include/sm64.h:411`.
const DIVE_PICKING_UP_ACTION: u32 = 0x0000_0385;

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(action: u32) -> InteractionContext {
        InteractionContext {
            action,
            ..InteractionContext::default()
        }
    }

    /// Los tipos de interacción son los de la referencia.
    #[test]
    fn los_tipos_de_interaccion_son_los_de_la_referencia() {
        assert_eq!(kinds::GROUND_POUND_OR_TWIRL, 1);
        assert_eq!(kinds::PUNCH, 2);
        assert_eq!(kinds::KICK, 4);
        assert_eq!(kinds::TRIP, 8);
        assert_eq!(kinds::SLIDE_KICK, 16);
        assert_eq!(kinds::FAST_ATTACK_OR_SHELL, 32);
        assert_eq!(kinds::HIT_FROM_ABOVE, 64);
        assert_eq!(kinds::HIT_FROM_BELOW, 128);
    }

    /// Los identificadores de acción son los de la referencia.
    ///
    /// Escribí `TWIRLING` y `TWIRL_LAND` de memoria y los dos estaban mal. Es la cuarta vez
    /// que pasa en el proyecto, y siempre con constantes que ninguna prueba tocaba.
    #[test]
    fn los_identificadores_de_accion_son_los_de_la_referencia() {
        assert_eq!(JUMP_KICK_ACTION, 0x0180_08AC);
        assert_eq!(TWIRLING_ACTION, 0x1080_08A4);
        assert_eq!(GROUND_POUND_LAND_ACTION, 0x0080_023C);
        assert_eq!(TWIRL_LAND_ACTION, 0x1880_0238);
        assert_eq!(PICKING_UP_ACTION, 0x0000_0383);
        assert_eq!(DIVE_PICKING_UP_ACTION, 0x0000_0385);
    }

    /// Las banderas de acción son las de la referencia.
    #[test]
    fn las_banderas_de_accion_son_las_de_la_referencia() {
        assert_eq!(mario_flags::ATTACKING, 0x0080_0000);
        assert_eq!(mario_flags::AIR, 0x0000_0800);

        // Y coinciden con las que ya usaba el resto del proyecto.
        assert_eq!(
            mario_flags::ATTACKING,
            super::super::actions::ACT_FLAG_ATTACKING
        );
        assert_eq!(mario_flags::AIR, super::super::actions::ACT_FLAG_AIR);
    }

    /// **Un barrido cubre más arco que un puñetazo.**
    ///
    /// 180° contra 120°. Con el enemigo justo al borde, el barrido acierta y el puñetazo no.
    #[test]
    fn el_barrido_cubre_mas_arco_que_el_punetazo() {
        // Enemigo a unos 75°: dentro del barrido, fuera del puñetazo.
        let al_borde = 0x3500_i16;

        let mut c = ctx(super::super::stationary::ids::PUNCHING);
        c.angle_to_object = al_borde;
        c.attack.punching = true;
        assert_eq!(determine_interaction(&c), 0, "el puñetazo falla");

        let mut c = ctx(super::super::stationary::ids::PUNCHING);
        c.angle_to_object = al_borde;
        c.attack.tripping = true;
        assert_eq!(determine_interaction(&c), kinds::TRIP, "el barrido acierta");
    }

    /// De frente, los tres golpes aciertan.
    #[test]
    fn de_frente_los_tres_golpes_aciertan() {
        for (flag, esperado) in [
            (
                AttackFlags {
                    punching: true,
                    ..AttackFlags::default()
                },
                kinds::PUNCH,
            ),
            (
                AttackFlags {
                    kicking: true,
                    ..AttackFlags::default()
                },
                kinds::KICK,
            ),
            (
                AttackFlags {
                    tripping: true,
                    ..AttackFlags::default()
                },
                kinds::TRIP,
            ),
        ] {
            let mut c = ctx(super::super::stationary::ids::PUNCHING);
            c.attack = flag;
            assert_eq!(determine_interaction(&c), esperado);
        }
    }

    /// **Sin bandera de ataque de la animación, el golpe no existe.**
    ///
    /// Estar en la acción de puñetazo no basta: el puño tiene que estar fuera. De ahí que se
    /// pueda fallar un golpe que parecía dado.
    #[test]
    fn sin_bandera_de_animacion_el_golpe_no_existe() {
        let c = ctx(super::super::stationary::ids::PUNCHING);
        assert_eq!(determine_interaction(&c), 0);
    }

    /// **Ir muy rápido es un ataque por sí solo.**
    #[test]
    fn ir_muy_rapido_es_un_ataque() {
        // Una acción con bandera de ataque que no sea de las nombradas.
        let atacante = mario_flags::ATTACKING | 0x999;

        let mut c = ctx(atacante);
        c.forward_vel = FAST_ATTACK_SPEED + 1.0;
        assert_eq!(determine_interaction(&c), kinds::FAST_ATTACK_OR_SHELL);

        // Y hacia atrás también.
        let mut c = ctx(atacante);
        c.forward_vel = -FAST_ATTACK_SPEED - 1.0;
        assert_eq!(determine_interaction(&c), kinds::FAST_ATTACK_OR_SHELL);

        // Despacio, no.
        let mut c = ctx(atacante);
        c.forward_vel = 10.0;
        assert_eq!(determine_interaction(&c), 0);
    }

    /// **Caer encima solo cuenta si no había ataque.**
    ///
    /// La referencia lo anota: es lo que evita que una culada se degrade a un simple pisotón.
    #[test]
    fn caer_encima_no_degrada_una_culada() {
        let mut c = ctx(GROUND_POUND_ACTION);
        c.vel_y = -10.0;
        c.pos_y = 500.0;
        c.object_y = 0.0;

        // La posición daría pisotón, pero la culada gana.
        assert_eq!(determine_interaction(&c), kinds::GROUND_POUND_OR_TWIRL);
    }

    /// Sin ataque, caer encima o dar desde abajo depende de quién esté más alto.
    #[test]
    fn sin_ataque_decide_quien_esta_mas_alto() {
        let volando = mario_flags::AIR | 0x999;

        let mut c = ctx(volando);
        c.vel_y = -10.0;
        c.pos_y = 500.0;
        c.object_y = 0.0;
        assert_eq!(determine_interaction(&c), kinds::HIT_FROM_ABOVE);

        let mut c = ctx(volando);
        c.vel_y = 10.0;
        c.pos_y = 0.0;
        c.object_y = 500.0;
        assert_eq!(determine_interaction(&c), kinds::HIT_FROM_BELOW);

        // Subiendo pero por encima del objeto: ni una cosa ni la otra.
        let mut c = ctx(volando);
        c.vel_y = 10.0;
        c.pos_y = 500.0;
        c.object_y = 0.0;
        assert_eq!(determine_interaction(&c), 0);
    }

    /// **Al objeto le llegan menos distinciones de las que Mario hace.**
    ///
    /// Patada y barrido colapsan en el mismo tipo de ataque, igual que la patada deslizante y
    /// la embestida rápida.
    #[test]
    fn el_objeto_recibe_menos_distinciones() {
        assert_eq!(attack_object(kinds::KICK), AttackType::KickOrTrip);
        assert_eq!(attack_object(kinds::TRIP), AttackType::KickOrTrip);

        assert_eq!(attack_object(kinds::SLIDE_KICK), AttackType::FastAttack);
        assert_eq!(
            attack_object(kinds::FAST_ATTACK_OR_SHELL),
            AttackType::FastAttack
        );

        // Pero el puñetazo sí se distingue.
        assert_eq!(attack_object(kinds::PUNCH), AttackType::Punch);
        assert_eq!(attack_object(0), AttackType::None);
    }

    /// **Solo dos situaciones permiten agarrar algo.**
    #[test]
    fn solo_dos_situaciones_permiten_agarrar() {
        // Zambullido: sí.
        assert!(able_to_grab_object(
            super::super::jumps::ids::DIVE,
            0,
            false
        ));
        // Salvo que el objeto sea de los que agarran a Mario.
        assert!(!able_to_grab_object(
            super::super::jumps::ids::DIVE,
            0,
            true
        ));

        // Puñetazo en su primera mitad: sí.
        assert!(able_to_grab_object(
            super::super::stationary::ids::PUNCHING,
            1,
            false
        ));
        // Pasada esa: no.
        assert!(!able_to_grab_object(
            super::super::stationary::ids::PUNCHING,
            2,
            false
        ));

        // Andando, nunca.
        assert!(!able_to_grab_object(
            super::super::moving::ids::WALKING,
            0,
            false
        ));
    }

    /// **A Bowser se le agarra con el doble de margen y mirando a SU rumbo.**
    ///
    /// Son dos comprobaciones distintas, no la misma con otro número.
    #[test]
    fn a_bowser_se_le_agarra_de_otra_forma() {
        const { assert!(BOWSER_GRAB_ARC > GRAB_ARC) };

        // Un desvío que sirve para Bowser y no para lo demás.
        let ancho = 0x4000_i16;

        assert_eq!(
            check_object_grab(0, ancho, 0, 0, true, false),
            GrabResult::GrabbedBowser { face_yaw: 0 },
            "Bowser sí, mirando a su rumbo"
        );
        assert_eq!(
            check_object_grab(0, 0, ancho, 0, false, false),
            GrabResult::Missed,
            "un objeto normal no"
        );
    }

    /// Agarrar en el aire no pasa por la acción de recoger.
    #[test]
    fn agarrar_en_el_aire_no_pasa_por_recoger() {
        let volando = mario_flags::AIR;

        assert_eq!(
            check_object_grab(volando, 0, 0, 0, false, false),
            GrabResult::GrabbedInAir
        );
        assert_eq!(
            check_object_grab(0, 0, 0, 0, false, false),
            GrabResult::Grabbed(PICKING_UP_ACTION)
        );
        assert_eq!(
            check_object_grab(0, 0, 0, 0, false, true),
            GrabResult::Grabbed(DIVE_PICKING_UP_ACTION),
            "zambullido tiene su propia acción de recoger"
        );
    }

    /// **Sin gorra en la cabeza el daño sube la mitad, redondeando hacia arriba.**
    #[test]
    fn sin_gorra_el_dano_sube_la_mitad() {
        // Daño par: 2 → 3.
        assert_eq!(damage_from_object(2, false, false), 3);
        // Impar: 1 → 2, porque redondea hacia arriba.
        assert_eq!(damage_from_object(1, false, false), 2);
        // Con gorra, intacto.
        assert_eq!(damage_from_object(2, true, false), 2);
    }

    /// La gorra metálica anula el daño por completo.
    #[test]
    fn la_gorra_metalica_anula_el_dano() {
        for base in [1_i16, 4, 100] {
            assert_eq!(damage_from_object(base, false, true), 0);
            assert_eq!(damage_from_object(base, true, true), 0);
        }
    }

    /// **Quedarse sin salud manda a Mario volando aunque el golpe sea flojo.**
    ///
    /// Es lo que hace que el último golpe antes de morir se sienta distinto.
    #[test]
    fn sin_salud_cualquier_golpe_es_fuerte() {
        // Golpe mínimo, salud llena: fuerza mínima.
        assert_eq!(knockback_strength(1, 0x800, 0), 0);

        // El mismo golpe con la salud casi agotada: fuerza máxima.
        assert_eq!(knockback_strength(1, 0x100, 1), 2);
    }

    /// La fuerza sube con el daño del enemigo.
    #[test]
    fn la_fuerza_sube_con_el_dano() {
        let sano = 0x800;
        assert_eq!(knockback_strength(1, sano, 0), 0);
        assert_eq!(knockback_strength(2, sano, 0), 1);
        assert_eq!(knockback_strength(4, sano, 0), 2);
    }

    /// **Bajo el agua las tres fuerzas dan el mismo retroceso.**
    ///
    /// No hay versión fuerte: el medio ya frena bastante.
    #[test]
    fn bajo_el_agua_no_hay_retroceso_fuerte() {
        let agua = Terrain::Water as usize;

        for (&fwd, &bwd) in FORWARD_KNOCKBACK[agua]
            .iter()
            .zip(&BACKWARD_KNOCKBACK[agua])
            .take(3)
        {
            assert_eq!(fwd, FORWARD_KNOCKBACK[agua][0]);
            assert_eq!(bwd, BACKWARD_KNOCKBACK[agua][0]);
        }

        // En tierra sí se distinguen las tres.
        let tierra = Terrain::Ground as usize;
        assert_ne!(FORWARD_KNOCKBACK[tierra][0], FORWARD_KNOCKBACK[tierra][2]);
    }

    /// En el aire, las fuerzas flojas comparten retroceso y solo la fuerte se separa.
    #[test]
    fn en_el_aire_solo_la_fuerza_maxima_se_separa() {
        let aire = Terrain::Air as usize;

        assert_eq!(FORWARD_KNOCKBACK[aire][0], FORWARD_KNOCKBACK[aire][1]);
        assert_ne!(FORWARD_KNOCKBACK[aire][1], FORWARD_KNOCKBACK[aire][2]);
    }

    /// **Teniendo al enemigo delante, Mario sale rebotado hacia atrás.**
    #[test]
    fn con_el_enemigo_delante_sale_hacia_atras() {
        let mut st = KnockbackState {
            forward_vel: 20.0,
            face_yaw: 0,
            vel_y: 0.0,
        };
        // Enemigo justo enfrente.
        let accion = determine_knockback_action(&mut st, Terrain::Ground, 0, 0, 0.0, 0.0);

        assert!(st.forward_vel < 0.0, "la velocidad se invierte");
        assert_eq!(st.face_yaw, 0, "y queda mirándolo");
        assert_eq!(accion, BACKWARD_KNOCKBACK[0][0]);
    }

    /// Teniéndolo detrás, se le da media vuelta y sale hacia adelante.
    #[test]
    fn con_el_enemigo_detras_sale_hacia_adelante() {
        let mut st = KnockbackState {
            forward_vel: 20.0,
            face_yaw: 0,
            vel_y: 0.0,
        };
        // Enemigo a la espalda.
        let accion = determine_knockback_action(&mut st, Terrain::Ground, 0, i16::MIN, 0.0, 0.0);

        assert!(st.forward_vel > 0.0, "la velocidad se conserva");
        assert_eq!(st.face_yaw, 0, "media vuelta sobre el rumbo al enemigo");
        assert_eq!(accion, FORWARD_KNOCKBACK[0][0]);
    }

    /// El retroceso impone una velocidad mínima, mayor en el agua.
    #[test]
    fn el_retroceso_impone_velocidad_minima() {
        let mut tierra = KnockbackState::default();
        determine_knockback_action(&mut tierra, Terrain::Ground, 0, 0, 0.0, 0.0);
        assert_eq!(tierra.forward_vel.abs(), KNOCKBACK_MIN_SPEED);

        let mut agua = KnockbackState::default();
        determine_knockback_action(&mut agua, Terrain::Water, 0, 0, 0.0, 0.0);
        assert_eq!(agua.forward_vel.abs(), KNOCKBACK_MIN_SPEED_WATER);
        const { assert!(KNOCKBACK_MIN_SPEED_WATER > KNOCKBACK_MIN_SPEED) };
    }

    /// **Bajo el agua, el impulso vertical depende de quién esté más alto.**
    ///
    /// Golpeado desde abajo Mario sube; golpeado desde arriba se le corta la subida.
    #[test]
    fn bajo_el_agua_el_impulso_depende_de_la_altura() {
        // Mario por encima del enemigo: sube.
        let mut arriba = KnockbackState::default();
        determine_knockback_action(&mut arriba, Terrain::Water, 0, 0, 100.0, 0.0);
        assert_eq!(arriba.vel_y, KNOCKBACK_WATER_RISE);

        // Mario por debajo y subiendo: se le corta.
        let mut abajo = KnockbackState {
            vel_y: 15.0,
            ..KnockbackState::default()
        };
        determine_knockback_action(&mut abajo, Terrain::Water, 0, 0, 0.0, 100.0);
        assert_eq!(abajo.vel_y, 0.0);
    }
}
