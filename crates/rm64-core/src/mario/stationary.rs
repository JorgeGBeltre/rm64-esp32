//! Acciones estacionarias: parado, agachado, y las paradas tras aterrizar.
//!
//! Reimplementación del comportamiento de `game/mario_actions_stationary.c`. Ver ADR-002.
//!
//! # Qué cubre
//!
//! Las **cadenas de cancelación** —el corazón del fichero— y los dos helpers de paso. Como
//! en el módulo aéreo, las acciones concretas son configuración sobre estas piezas.
//!
//! # Las cadenas son prioridades ordenadas
//!
//! Cada cadena es una lista de comprobaciones donde **gana la primera que coincide**. No es
//! un detalle de estilo: pulsando A y Z en el mismo frame estando parado, gana el salto,
//! porque A se comprueba antes. Reordenarlas cambia el resultado de entradas perfectamente
//! alcanzables.
//!
//! Y las dos cadenas **no tienen el mismo orden ni el mismo contenido**. Estando parado, el
//! stick manda a caminar y la comprobación va casi al final. Al aterrizar, el stick entra en
//! una comprobación agrupada junto a otros tres flags y con prioridad distinta.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Flags de entrada, derivados del mando y del estado del mundo.
///
/// Valores de `include/sm64.h:52-66`. No todos vienen del mando: `OFF_FLOOR`, `ABOVE_SLIDE`
/// y `STOMPED` los pone el motor según dónde está Mario y qué le ha pasado.
pub mod input_flags {
    /// El stick está fuera de la zona muerta.
    pub const NONZERO_ANALOG: u16 = 0x0001;
    /// A se acaba de pulsar.
    pub const A_PRESSED: u16 = 0x0002;
    /// Mario ha dejado de tener suelo bajo los pies.
    pub const OFF_FLOOR: u16 = 0x0004;
    /// Está sobre una superficie deslizante.
    pub const ABOVE_SLIDE: u16 = 0x0008;
    /// Se ha pedido la vista en primera persona.
    pub const FIRST_PERSON: u16 = 0x0010;
    /// Ni stick fuera de zona muerta ni flanco de A (`!(NONZERO_ANALOG | A_PRESSED)`).
    ///
    /// Equivalente a `INPUT_UNKNOWN_5` (`include/sm64.h:57`, `game/mario.c:1391`). Es lo que
    /// dispara el frenado/deceleración cuando el jugador suelta el stick al correr.
    pub const UNKNOWN_5: u16 = 0x0020;
    /// A está **mantenido**, no recién pulsado.
    ///
    /// Distinto de [`A_PRESSED`], que es el flanco. Nadar usa los dos para cosas distintas:
    /// el flanco apunta el encadenado de la brazada y el mantenido decide si se sigue
    /// pataleando.
    pub const A_DOWN: u16 = 0x0080;
    /// Mario está por debajo de la superficie del agua.
    ///
    /// # Con el umbral de diez, no el de cien
    ///
    /// Se enciende a diez unidades bajo la superficie; la zambullida se dispara a **cien**. Son
    /// dos umbrales distintos a propósito: hay una franja de noventa unidades justo bajo la
    /// superficie donde Mario está mojado pero todavía no nada.
    ///
    /// # Lo que la referencia hace con esto es solo pintar
    ///
    /// Sus cuatro únicos lectores son las líneas de `particleFlags` que cierran los
    /// despachadores de grupo, y RM64 no tiene partículas. Se define igual por dos razones: el
    /// mapa de bits de este módulo es **el de la referencia**, valor a valor, y dejar el `0x0200`
    /// libre invita a que alguien le asigne otra cosa; y quien implemente las partículas lo
    /// encuentra puesto en el sitio correcto en vez de tener que averiguar cuál era.
    ///
    /// **La transición a nado no sale de aquí**, aunque el nombre lo sugiera: la hace la primera
    /// comprobación de las cancelaciones de cada grupo. Ver `MarioState::check_water_plunge`.
    pub const IN_WATER: u16 = 0x0200;
    /// Algo ha pisoteado a Mario.
    pub const STOMPED: u16 = 0x0400;
    /// B se acaba de pulsar.
    pub const B_PRESSED: u16 = 0x2000;
    /// Z está mantenido.
    pub const Z_DOWN: u16 = 0x4000;
    /// Z se acaba de pulsar este frame.
    pub const Z_PRESSED: u16 = 0x8000;
}

/// Identificadores de acción estacionaria, verificados contra `include/sm64.h`.
pub mod ids {
    /// Parado. `include/sm64.h:175`.
    pub const IDLE: u32 = 0x0C40_0201;
    /// Jadeando. `include/sm64.h:179`.
    pub const PANTING: u32 = 0x0C40_0205;
    /// Apoyado contra una pared. `include/sm64.h:183`.
    pub const STANDING_AGAINST_WALL: u32 = 0x0C40_0209;
    /// Agachado. `include/sm64.h:188`.
    pub const CROUCHING: u32 = 0x0C00_8220;
    /// Empezando a agacharse. `include/sm64.h:189`.
    pub const START_CROUCHING: u32 = 0x0C00_8221;
    /// Levantándose. `include/sm64.h:190`.
    pub const STOP_CROUCHING: u32 = 0x0C00_8222;
    /// Rebote por onda expansiva. `include/sm64.h:194`.
    pub const SHOCKWAVE_BOUNCE: u32 = 0x0002_0226;
    /// Primera persona. `include/sm64.h:195`.
    pub const FIRST_PERSON: u32 = 0x0C00_0227;
    /// Parada tras voltereta hacia atrás. `include/sm64.h:196`.
    pub const BACKFLIP_LAND_STOP: u32 = 0x0800_022F;
    /// Parada tras salto simple. `include/sm64.h:197`.
    pub const JUMP_LAND_STOP: u32 = 0x0C00_0230;
    /// Parada tras salto doble. `include/sm64.h:198`.
    pub const DOUBLE_JUMP_LAND_STOP: u32 = 0x0C00_0231;
    /// Parada tras caída libre. `include/sm64.h:199`.
    pub const FREEFALL_LAND_STOP: u32 = 0x0C00_0232;
    /// Parada tras salto lateral. `include/sm64.h:200`.
    pub const SIDE_FLIP_LAND_STOP: u32 = 0x0C00_0233;
    /// Parada tras salto triple. `include/sm64.h:206`.
    pub const TRIPLE_JUMP_LAND_STOP: u32 = 0x0800_023A;
    /// Parada de frenado. `include/sm64.h:209`.
    pub const BRAKING_STOP: u32 = 0x0C00_023D;
    /// Parada tras deslizarse sentado. `include/sm64.h:210`.
    pub const BUTT_SLIDE_STOP: u32 = 0x0C00_023E;
    /// Empezando a deslizarse. `include/sm64.h:225`.
    pub const BEGIN_SLIDING: u32 = 0x0000_0050;
    /// Caminando. Reexportado desde [`super::super::moving::ids`], su sitio natural.
    pub use super::super::moving::ids::WALKING;
    /// Puñetazo. `include/sm64.h:409`.
    pub const PUNCHING: u32 = 0x0080_0380;
}

/// Normal Y por debajo de la cual el suelo es demasiado empinado para estar de pie.
///
/// El valor es el del original y no se redondea. Corresponde a una inclinación de unos 73°:
/// por debajo de eso Mario resbala en vez de quedarse quieto.
///
/// Que sea tan preciso importa — un suelo justo en el límite decide entre poder pararse o
/// deslizarse, y ahí es donde `slide.inp` vive.
///
/// Clippy propone recortarlo a `0.292_371_7`, que da **el mismo `f32`** (lo comprueba
/// `el_umbral_empinado_conserva_los_digitos_del_original`). Se conservan los dígitos del
/// original de todas formas: el literal es lo que se audita contra la referencia, y un
/// número que se parece al de la referencia sin serlo es justo lo que hace que una
/// divergencia tarde meses en encontrarse.
#[allow(
    clippy::excessive_precision,
    reason = "literal de la referencia, verbatim"
)]
pub const STEEP_FLOOR_NORMAL_Y: f32 = 0.292_371_69;

/// Estado que las cadenas de cancelación consultan.
#[derive(Clone, Copy, Debug, Default)]
pub struct StationaryContext {
    /// Flags de entrada del frame.
    pub input: u16,
    /// Normal Y del suelo bajo Mario.
    pub floor_normal_y: f32,
    /// Rumbo que pide el jugador.
    pub intended_yaw: i16,
}

/// Qué hacer tras evaluar una cadena de cancelación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancel {
    /// Ninguna cancelación aplica: sigue la acción actual.
    None,
    /// Pasar a otra acción.
    To(u32),
    /// Pasar a caminar, orientando antes a Mario hacia el rumbo pedido.
    ///
    /// Se distingue de `To(WALKING)` porque lleva un efecto secundario: la referencia fija
    /// el rumbo **antes** de cambiar de acción, así que Mario empieza a andar ya girado y no
    /// gira durante el primer frame de caminata.
    ///
    /// Solo la cadena de reposo produce esta variante. La salida común pasa a caminar **sin**
    /// tocar el rumbo, y emite `To(WALKING)`.
    ToWalkingFacingIntent,
    /// Empezar un salto desde parado.
    ///
    /// No es `To(JUMP)` a secas: en la referencia pasa por un helper que además ajusta la
    /// velocidad de salida según la velocidad que Mario llevara.
    ToJump,
}

/// Cadena de cancelación de las acciones de reposo.
///
/// Equivalente a `check_common_idle_cancels`. El orden es el de la referencia y **es la
/// semántica**: la primera coincidencia gana.
///
/// La primera comprobación no es de entrada sino de terreno: si el suelo es demasiado
/// empinado, Mario no puede quedarse quieto y sale despedido, pase lo que pase con el mando.
///
/// # Pieza pendiente
///
/// Antes de todo lo demás, la referencia suelta el objeto que Mario lleve — **sin condición
/// y sin mirar el valor de retorno**, así que ocurre también cuando no se cancela nada. Es
/// por eso que estar parado con algo en brazos es imposible. Queda pendiente hasta que haya
/// objetos que sostener; se anota aquí para no perderlo, porque no se deduce de la firma.
#[must_use]
pub fn check_common_idle_cancels(ctx: &StationaryContext) -> Cancel {
    // El terreno manda por encima del mando.
    if ctx.floor_normal_y < STEEP_FLOOR_NORMAL_Y {
        return Cancel::To(super::jumps::ids::FREEFALL);
    }

    let has = |f: u16| ctx.input & f != 0;

    if has(input_flags::STOMPED) {
        return Cancel::To(ids::SHOCKWAVE_BOUNCE);
    }
    if has(input_flags::A_PRESSED) {
        return Cancel::ToJump;
    }
    if has(input_flags::OFF_FLOOR) {
        return Cancel::To(super::jumps::ids::FREEFALL);
    }
    if has(input_flags::ABOVE_SLIDE) {
        return Cancel::To(ids::BEGIN_SLIDING);
    }
    if has(input_flags::FIRST_PERSON) {
        return Cancel::To(ids::FIRST_PERSON);
    }
    if has(input_flags::NONZERO_ANALOG) {
        return Cancel::ToWalkingFacingIntent;
    }
    if has(input_flags::B_PRESSED) {
        return Cancel::To(ids::PUNCHING);
    }
    if has(input_flags::Z_DOWN) {
        return Cancel::To(ids::START_CROUCHING);
    }

    Cancel::None
}

/// Salida común compartida por muchas acciones de tierra.
///
/// Equivalente a `check_common_action_exits` (`game/mario.c:1117`). Cuatro comprobaciones,
/// primera que gana.
///
/// **Su orden no es el de la cadena de reposo.** Aquí el stick se comprueba *antes* que la
/// superficie deslizante; en reposo es al revés. Con las dos condiciones a la vez —parado
/// sobre una pendiente resbaladiza y empujando el stick— cada cadena da un resultado
/// distinto, y las dos situaciones son alcanzables.
///
/// Tampoco fija el rumbo antes de caminar, cosa que la cadena de reposo sí hace.
#[must_use]
pub fn check_common_action_exits(ctx: &StationaryContext) -> Cancel {
    let has = |f: u16| ctx.input & f != 0;

    if has(input_flags::A_PRESSED) {
        return Cancel::To(super::jumps::ids::JUMP);
    }
    if has(input_flags::OFF_FLOOR) {
        return Cancel::To(super::jumps::ids::FREEFALL);
    }
    if has(input_flags::NONZERO_ANALOG) {
        return Cancel::To(ids::WALKING);
    }
    if has(input_flags::ABOVE_SLIDE) {
        return Cancel::To(ids::BEGIN_SLIDING);
    }

    Cancel::None
}

/// Cadena de cancelación de las acciones de aterrizaje.
///
/// Equivalente a `check_common_landing_cancels`. **No es la misma cadena que la de reposo**,
/// ni en orden ni en contenido:
///
/// - No comprueba el suelo empinado.
/// - La vista en primera persona lleva a parado, no a la acción de primera persona.
/// - El stick no manda directamente a caminar: entra en una comprobación **agrupada** que
///   delega en [`check_common_action_exits`], cuyo orden interno es otro.
///
/// El parámetro `jump_action` es la acción de salto específica de este aterrizaje. Con
/// `None`, la referencia usa un helper que decide el salto según el contexto — encadenar un
/// salto doble o triple depende de eso.
#[must_use]
pub fn check_common_landing_cancels(ctx: &StationaryContext, jump_action: Option<u32>) -> Cancel {
    let has = |f: u16| ctx.input & f != 0;

    if has(input_flags::STOMPED) {
        return Cancel::To(ids::SHOCKWAVE_BOUNCE);
    }
    // Aquí primera persona lleva a PARADO, no a la acción de primera persona. Es una
    // diferencia real respecto a la cadena de reposo.
    if has(input_flags::FIRST_PERSON) {
        return Cancel::To(ids::IDLE);
    }
    if has(input_flags::A_PRESSED) {
        return match jump_action {
            Some(a) => Cancel::To(a),
            None => Cancel::ToJump,
        };
    }

    // Comprobación agrupada: cualquiera de los cuatro delega en la salida común. A ya se
    // comprobó arriba, así que en la máscara es inalcanzable — pero está en la referencia y
    // se conserva, porque quitarlo sería razonar sobre el original en vez de reproducirlo.
    let agrupados = input_flags::NONZERO_ANALOG
        | input_flags::A_PRESSED
        | input_flags::OFF_FLOOR
        | input_flags::ABOVE_SLIDE;
    if ctx.input & agrupados != 0 {
        return check_common_action_exits(ctx);
    }

    if has(input_flags::B_PRESSED) {
        return Cancel::To(ids::PUNCHING);
    }

    Cancel::None
}

/// Configuración de una acción de parada tras aterrizar.
#[derive(Clone, Copy, Debug)]
pub struct LandStop {
    /// Identificador de la acción.
    pub id: u32,
    /// Acción de salto que produce pulsar A durante esta parada.
    ///
    /// `None` significa que la referencia decide según el contexto, lo que permite encadenar
    /// saltos.
    pub jump: Option<u32>,
    /// Acción a la que se pasa cuando termina la animación.
    pub next: u32,
    /// Animación que se reproduce. Es la que decide cuándo acaba la parada.
    pub anim: u16,
}

/// Las paradas tras aterrizar.
///
/// Todas terminan en reposo cuando su animación acaba; lo que las distingue es qué salto
/// produce pulsar A, que es lo que permite encadenar salto simple → doble → triple.
pub const LAND_STOPS: [LandStop; 6] = [
    LandStop {
        id: ids::JUMP_LAND_STOP,
        jump: None,
        next: ids::IDLE,
        anim: super::animation::ids::LAND_FROM_SINGLE_JUMP,
    },
    LandStop {
        id: ids::DOUBLE_JUMP_LAND_STOP,
        jump: None,
        next: ids::IDLE,
        anim: super::animation::ids::LAND_FROM_DOUBLE_JUMP,
    },
    LandStop {
        id: ids::FREEFALL_LAND_STOP,
        jump: None,
        next: ids::IDLE,
        anim: super::animation::ids::GENERAL_LAND,
    },
    LandStop {
        id: ids::SIDE_FLIP_LAND_STOP,
        jump: None,
        next: ids::IDLE,
        anim: super::animation::ids::SLIDEFLIP_LAND,
    },
    LandStop {
        id: ids::TRIPLE_JUMP_LAND_STOP,
        // Tras un triple salto, pulsar A da un salto simple: la cadena se reinicia.
        jump: Some(super::jumps::ids::JUMP),
        next: ids::IDLE,
        anim: super::animation::ids::TRIPLE_JUMP_LAND,
    },
    LandStop {
        id: ids::BACKFLIP_LAND_STOP,
        jump: Some(super::jumps::ids::BACKFLIP),
        next: ids::IDLE,
        anim: super::animation::ids::TRIPLE_JUMP_LAND,
    },
];

/// Busca la configuración de una parada por su identificador.
#[must_use]
pub fn land_stop(id: u32) -> Option<&'static LandStop> {
    LAND_STOPS.iter().find(|s| s.id == id)
}

/// Resultado de un paso estacionario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationaryOutcome {
    /// Sigue en la acción actual.
    Continue,
    /// La animación terminó: toca pasar a la acción siguiente.
    AnimationEnded(u32),
}

/// Avanza una acción de parada o aterrizaje.
///
/// Equivalente a `landing_step` y `stopping_step`, que en la referencia son **la misma
/// forma**: paso de tierra estacionario, animación, y transición al terminar la animación.
///
/// El paso de tierra se ejecuta aunque Mario no se mueva. No es redundante: es lo que lo
/// mantiene pegado al suelo y lo que detecta que el suelo desapareció bajo sus pies.
#[must_use]
pub fn stopping_step(next_action: u32, animation_ended: bool) -> StationaryOutcome {
    if animation_ended {
        StationaryOutcome::AnimationEnded(next_action)
    } else {
        StationaryOutcome::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(input: u16) -> StationaryContext {
        StationaryContext {
            input,
            floor_normal_y: 1.0,
            intended_yaw: 0,
        }
    }

    /// Los identificadores son los de la referencia.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::IDLE, 0x0C40_0201);
        assert_eq!(ids::CROUCHING, 0x0C00_8220);
        assert_eq!(ids::START_CROUCHING, 0x0C00_8221);
        assert_eq!(ids::PUNCHING, 0x0080_0380);
        assert_eq!(ids::SHOCKWAVE_BOUNCE, 0x0002_0226);
        assert_eq!(ids::BEGIN_SLIDING, 0x0000_0050);
        assert_eq!(ids::WALKING, 0x0400_0440);
    }

    /// Los flags de entrada son los de la referencia.
    #[test]
    fn los_flags_de_entrada_son_los_de_la_referencia() {
        assert_eq!(input_flags::NONZERO_ANALOG, 0x0001);
        assert_eq!(input_flags::A_PRESSED, 0x0002);
        assert_eq!(input_flags::OFF_FLOOR, 0x0004);
        assert_eq!(input_flags::ABOVE_SLIDE, 0x0008);
        assert_eq!(input_flags::FIRST_PERSON, 0x0010);
        assert_eq!(input_flags::STOMPED, 0x0400);
        assert_eq!(input_flags::B_PRESSED, 0x2000);
        assert_eq!(input_flags::Z_DOWN, 0x4000);
    }

    /// Sin entrada y con suelo plano, no se cancela nada.
    #[test]
    fn sin_entrada_no_hay_cancelacion() {
        assert_eq!(check_common_idle_cancels(&ctx(0)), Cancel::None);
    }

    /// **El terreno manda por encima del mando.**
    ///
    /// Un suelo demasiado empinado despide a Mario aunque esté pulsando A: la comprobación
    /// del suelo va antes que todas las de entrada.
    #[test]
    fn el_suelo_empinado_gana_a_cualquier_boton() {
        let mut c = ctx(input_flags::A_PRESSED | input_flags::B_PRESSED);
        c.floor_normal_y = 0.1;

        assert_eq!(
            check_common_idle_cancels(&c),
            Cancel::To(super::super::jumps::ids::FREEFALL),
            "en pendiente empinada Mario cae, no salta"
        );
    }

    /// El literal del umbral es el de la referencia, y recortarlo no lo cambiaría.
    ///
    /// Fija el patrón de bits para que el día que alguien acepte la sugerencia de clippy se
    /// vea que no rompe nada — y para que si alguien lo cambia de verdad, sí se vea.
    #[test]
    fn el_umbral_empinado_conserva_los_digitos_del_original() {
        assert_eq!(
            STEEP_FLOOR_NORMAL_Y.to_bits(),
            0.292_371_7_f32.to_bits(),
            "los dígitos de más no cambian el f32"
        );
        assert_eq!(STEEP_FLOOR_NORMAL_Y.to_bits(), 0x3E95_B1BE);
    }

    /// El umbral de suelo empinado es estricto y usa el valor exacto del original.
    #[test]
    fn el_umbral_de_suelo_empinado_es_el_del_original() {
        let mut c = ctx(0);

        c.floor_normal_y = STEEP_FLOOR_NORMAL_Y;
        assert_eq!(
            check_common_idle_cancels(&c),
            Cancel::None,
            "justo en el umbral todavía se puede estar de pie"
        );

        c.floor_normal_y = STEEP_FLOOR_NORMAL_Y - 0.001;
        assert_ne!(check_common_idle_cancels(&c), Cancel::None);
    }

    /// A gana a Z: pulsando ambos estando parado, Mario salta en vez de agacharse.
    #[test]
    fn a_gana_a_z_estando_parado() {
        let c = ctx(input_flags::A_PRESSED | input_flags::Z_DOWN);
        assert_eq!(check_common_idle_cancels(&c), Cancel::ToJump);
    }

    /// El stick gana a B: con ambos, Mario camina en vez de dar un puñetazo.
    #[test]
    fn el_stick_gana_a_b_estando_parado() {
        let c = ctx(input_flags::NONZERO_ANALOG | input_flags::B_PRESSED);
        assert_eq!(check_common_idle_cancels(&c), Cancel::ToWalkingFacingIntent);
    }

    /// **Las dos cadenas ordenan al revés el stick y la superficie deslizante.**
    ///
    /// Parado sobre una pendiente resbaladiza y empujando el stick, la cadena de reposo
    /// manda a deslizarse y la salida común manda a caminar. Es la asimetría más fácil de
    /// perder si se unifican las cadenas, y las dos situaciones son alcanzables.
    #[test]
    fn el_stick_y_el_deslizamiento_van_en_orden_opuesto() {
        let c = ctx(input_flags::NONZERO_ANALOG | input_flags::ABOVE_SLIDE);

        assert_eq!(
            check_common_idle_cancels(&c),
            Cancel::To(ids::BEGIN_SLIDING),
            "en reposo gana la pendiente"
        );
        assert_eq!(
            check_common_action_exits(&c),
            Cancel::To(ids::WALKING),
            "en la salida común gana el stick"
        );
    }

    /// **Solo la cadena de reposo orienta a Mario antes de caminar.**
    ///
    /// La salida común pasa a caminar sin tocar el rumbo, así que Mario gira durante el
    /// primer frame en vez de arrancar ya girado.
    #[test]
    fn solo_el_reposo_orienta_antes_de_caminar() {
        let c = ctx(input_flags::NONZERO_ANALOG);

        assert_eq!(
            check_common_idle_cancels(&c),
            Cancel::ToWalkingFacingIntent,
            "reposo: fija el rumbo antes de andar"
        );
        assert_eq!(
            check_common_action_exits(&c),
            Cancel::To(ids::WALKING),
            "salida común: no toca el rumbo"
        );
    }

    /// La salida común no tiene fallback: sin ninguno de sus cuatro flags, no cancela.
    #[test]
    fn la_salida_comun_no_cancela_sin_sus_flags() {
        let c = ctx(input_flags::B_PRESSED | input_flags::Z_DOWN);
        assert_eq!(check_common_action_exits(&c), Cancel::None);
    }

    /// Z sin nada más lleva a agacharse.
    #[test]
    fn z_lleva_a_agacharse() {
        assert_eq!(
            check_common_idle_cancels(&ctx(input_flags::Z_DOWN)),
            Cancel::To(ids::START_CROUCHING)
        );
    }

    /// **Las dos cadenas tratan la primera persona de forma distinta.**
    ///
    /// Estando parado lleva a la acción de primera persona; al aterrizar lleva a parado. Es
    /// la diferencia más fácil de pasar por alto al unificarlas — y unificarlas sería el
    /// error natural, porque las dos cadenas se parecen mucho.
    #[test]
    fn la_primera_persona_no_hace_lo_mismo_en_las_dos_cadenas() {
        let c = ctx(input_flags::FIRST_PERSON);

        assert_eq!(
            check_common_idle_cancels(&c),
            Cancel::To(ids::FIRST_PERSON),
            "parado: entra en primera persona"
        );
        assert_eq!(
            check_common_landing_cancels(&c, None),
            Cancel::To(ids::IDLE),
            "aterrizando: vuelve a parado"
        );
    }

    /// Al aterrizar, A con acción de salto específica va a esa acción.
    #[test]
    fn al_aterrizar_a_usa_la_accion_de_salto_configurada() {
        let c = ctx(input_flags::A_PRESSED);

        assert_eq!(
            check_common_landing_cancels(&c, Some(super::super::jumps::ids::BACKFLIP)),
            Cancel::To(super::super::jumps::ids::BACKFLIP)
        );
        assert_eq!(
            check_common_landing_cancels(&c, None),
            Cancel::ToJump,
            "sin acción configurada, la decide el contexto"
        );
    }

    /// Al aterrizar, el suelo empinado NO se comprueba.
    ///
    /// Es otra diferencia real entre las dos cadenas: la de aterrizaje no mira el terreno.
    #[test]
    fn la_cadena_de_aterrizaje_no_mira_el_suelo() {
        let mut c = ctx(0);
        c.floor_normal_y = 0.0;

        assert_eq!(
            check_common_landing_cancels(&c, None),
            Cancel::None,
            "aterrizando, un suelo empinado no cancela por sí solo"
        );
    }

    /// Cada parada tras aterrizar termina en reposo.
    #[test]
    fn todas_las_paradas_terminan_en_reposo() {
        for s in LAND_STOPS {
            assert_eq!(s.next, ids::IDLE);
        }
    }

    /// Tras un triple salto, pulsar A reinicia la cadena con un salto simple.
    #[test]
    fn el_triple_salto_reinicia_la_cadena() {
        let s = land_stop(ids::TRIPLE_JUMP_LAND_STOP).expect("está en la tabla");
        assert_eq!(s.jump, Some(super::super::jumps::ids::JUMP));
    }

    /// El paso de parada transiciona solo cuando la animación acaba.
    #[test]
    fn la_parada_transiciona_al_acabar_la_animacion() {
        assert_eq!(stopping_step(ids::IDLE, false), StationaryOutcome::Continue);
        assert_eq!(
            stopping_step(ids::IDLE, true),
            StationaryOutcome::AnimationEnded(ids::IDLE)
        );
    }

    /// Una parada desconocida no entra en pánico.
    #[test]
    fn una_parada_desconocida_no_entra_en_panico() {
        assert!(land_stop(0xDEAD_BEEF).is_none());
    }
}
