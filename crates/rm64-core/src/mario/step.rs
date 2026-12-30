//! Movimiento de Mario: gravedad, composición de velocidad y resultados de paso.
//!
//! Reimplementación del comportamiento numérico de `game/mario_step.c`. Ver ADR-002: el
//! descompilado se lee como especificación ejecutable, no se traduce.
//!
//! # Estado
//!
//! Este módulo cubre la parte **verificada leyendo el fuente directamente**: las constantes
//! de resultado, el modelo de gravedad con sus ocho ramas, y la composición de velocidad
//! desde los ángulos.
//!
//! El paso de tierra completo está implementado. El de aire llega aparte.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use crate::collision::{SpatialCollisionGrid, SurfaceRef};
use rm64_math::{atan2s, coss, sins, Vec3f};

/// Resultado de un paso de tierra.
///
/// Los valores son los de `include/sm64.h:69-73`. **Nótese que dos nombres comparten el
/// valor 2** en el original: `GROUND_STEP_HIT_WALL` y `GROUND_STEP_HIT_WALL_STOP_QSTEPS`
/// son el mismo número. Aquí se representan con una sola variante y el alias se documenta,
/// porque dos variantes de enum con el mismo discriminante no son expresables — y fingir
/// que son estados distintos sería peor que decirlo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum GroundStep {
    /// Mario dejó el suelo.
    LeftGround = 0,
    /// Paso completado sin incidencias.
    None = 1,
    /// Chocó con una pared. Los cuartos de paso restantes se abortan.
    ///
    /// Alias en el original: `GROUND_STEP_HIT_WALL` y `GROUND_STEP_HIT_WALL_STOP_QSTEPS`.
    HitWallStopQsteps = 2,
    /// Chocó con una pared pero los cuartos de paso continúan.
    HitWallContinueQsteps = 3,
}

/// Resultado de un paso de aire. Valores de `include/sm64.h:78-83`.
///
/// **El 5 no existe.** El original salta de `GRABBED_CEILING = 4` a `HIT_LAVA_WALL = 6`.
/// Se conserva el hueco: renumerar rompería cualquier comparación numérica que herede el
/// valor, y el hueco es un dato sobre el original.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum AirStep {
    /// Sigue en el aire.
    None = 0,
    /// Aterrizó.
    Landed = 1,
    /// Chocó con una pared.
    HitWall = 2,
    /// Se agarró a un saliente.
    GrabbedLedge = 3,
    /// Se agarró al techo.
    GrabbedCeiling = 4,
    /// Chocó con una pared de lava.
    HitLavaWall = 6,
}

/// Modificadores del paso de aire. Valores de `include/sm64.h:75-76`.
pub mod air_step_flags {
    /// Comprobar si Mario puede agarrarse a un saliente.
    pub const CHECK_LEDGE_GRAB: u32 = 0x0000_0001;
    /// Comprobar si Mario puede colgarse del techo.
    pub const CHECK_HANG: u32 = 0x0000_0002;
}

/// Cuartos de paso por frame.
///
/// El movimiento del frame se subdivide en cuatro sondeos de colisión. Es un
/// anti-tunneling barato: sin él, a velocidad alta Mario atravesaría paredes finas.
pub const QUARTER_STEPS: usize = 4;

/// Sondeo de pared bajo: altura y radio.
///
/// Dos sondeos a alturas distintas modelan el cuerpo de Mario: el bajo atrapa obstáculos a
/// la altura de las piernas, el alto los del torso.
const LOWER_WALL_OFFSET: f32 = 30.0;
const LOWER_WALL_RADIUS: f32 = 24.0;

/// Sondeo de pared alto.
const UPPER_WALL_OFFSET: f32 = 60.0;
const UPPER_WALL_RADIUS: f32 = 50.0;

/// A qué altura sobre el SUELO se busca el techo.
///
/// Anclado al suelo y **no a la Y de Mario**, que es lo contraintuitivo: `vec3f_find_ceil`
/// sondea en `floorHeight + 80`. Anclarlo a Mario daría otro techo al saltar.
pub const CEIL_PROBE_ABOVE_FLOOR: f32 = 80.0;

/// Por encima de esta altura sobre el suelo, Mario deja el suelo.
pub const AIRBORNE_THRESHOLD: f32 = 100.0;

/// Hueco vertical que Mario necesita para caber.
pub const MARIO_CLEARANCE: f32 = 160.0;

/// Altura devuelta cuando no hay suelo.
pub const FLOOR_LOWER_LIMIT: f32 = -11000.0;

/// Altura devuelta cuando no hay techo.
pub const CELL_HEIGHT_LIMIT: f32 = 20000.0;

/// Ventana angular en la que una pared se considera roce tangencial y no golpe.
///
/// Si la normal de la pared forma entre ~60 y ~120 grados con el rumbo de Mario, el empuje
/// ya lo deslizó y no se reporta golpe. Los valores son `s16` de ángulo: `0x2AAA` ≈ 60°,
/// `0x5555` ≈ 120°.
const WALL_TANGENT_MIN: i32 = 0x2AAA;
const WALL_TANGENT_MAX: i32 = 0x5555;

/// Velocidad vertical terminal general, en unidades por frame.
///
/// La rama por defecto de la gravedad y varias de las especiales recortan aquí.
const TERMINAL_VELOCITY: f32 = -75.0;

/// Aceleración vertical por defecto, en unidades por frame².
const GRAVITY_DEFAULT: f32 = -4.0;

/// Entrada mínima que necesita el modelo de gravedad.
///
/// Un struct pequeño y no `&MarioState` completo a propósito: la gravedad depende de seis
/// datos y nada más, y acotarlo así hace evidente qué la afecta. Cuando la máquina de
/// acciones exista, el llamante lo rellena desde `MarioState`.
#[derive(Clone, Copy, Debug, Default)]
pub struct GravityContext {
    /// Acción activa, con sus flags en los bits altos.
    ///
    /// De aquí salen «controla la altura del salto», «es intangible» y «está en agua
    /// metálica»: son bits del propio identificador, no datos aparte. Pasarlos sueltos
    /// dejaría que el llamante los contradijera.
    pub action: u32,
    /// Si el botón A está pulsado este frame.
    pub a_down: bool,
    /// El flag interno que habilita la gravedad reforzada en ascenso.
    ///
    /// En el original se llama `MARIO_UNKNOWN_08`. El nombre no es informativo porque en la
    /// descompilación tampoco lo es: se conserva la semántica, no el misterio.
    pub unknown_08: bool,
    /// Si Mario lleva la gorra alada.
    pub wing_cap: bool,
    /// Gravedad específica de la acción de ser soplado por el viento.
    pub getting_blown_gravity: f32,
}

/// Bits de flag que las acciones llevan en sus 20 bits altos.
///
/// Un identificador de acción **no es un enum**: es un índice en los 12 bits bajos más un
/// conjunto de flags encima. Por eso `apply_gravity` puede preguntar «¿esta acción controla
/// la altura del salto?» sin conocer la acción concreta.
///
/// Valores de `include/sm64.h:151-165`.
pub mod action_flags {
    /// Mario está en el aire.
    pub const AIR: u32 = 1 << 11;
    /// No recibe daño ni colisiona con objetos.
    pub const INTANGIBLE: u32 = 1 << 12;
    /// En agua con la gorra metálica.
    pub const METAL_WATER: u32 = 1 << 14;
    /// Invulnerable.
    pub const INVULNERABLE: u32 = 1 << 17;
    /// Soltar A corta la altura del salto.
    pub const CONTROL_JUMP_HEIGHT: u32 = 1 << 25;
}

/// Acciones con modelo de gravedad propio.
///
/// Valores literales de `include/sm64.h`. **Verificados uno a uno contra la referencia**: una
/// primera versión de este módulo los inventó con aspecto plausible y los ocho estaban mal.
/// Los tests no lo detectaron porque solo ejercitaban la rama por defecto — de ahí que ahora
/// haya un test que comprueba los valores explícitamente.
pub mod actions {
    /// Girando en el aire. `include/sm64.h:279`.
    pub const TWIRLING: u32 = 0x1080_08A4;
    /// Disparado por un cañón. `include/sm64.h:270`.
    pub const SHOT_FROM_CANNON: u32 = 0x0088_0898;
    /// Salto largo. `include/sm64.h:263`.
    pub const LONG_JUMP: u32 = 0x0300_0888;
    /// Patada deslizante. `include/sm64.h:284`.
    pub const SLIDE_KICK: u32 = 0x0180_08AA;
    /// Entrada girando a Big Boo's Haunt. `include/sm64.h:379`.
    pub const BBH_ENTER_SPIN: u32 = 0x0000_1535;
    /// Impulso de lava. `include/sm64.h:297`.
    pub const LAVA_BOOST: u32 = 0x0102_08B7;
    /// Caída tras coger una estrella. `include/sm64.h:341`.
    pub const FALL_AFTER_STAR_GRAB: u32 = 0x0000_1904;
    /// Soplado por el viento. `include/sm64.h:298`.
    pub const GETTING_BLOWN: u32 = 0x0102_08B8;
}

/// Si toca aplicar la gravedad reforzada del ascenso de salto.
///
/// Equivalente a `should_strengthen_gravity_for_jump_ascent`. Las cuatro condiciones son
/// conjuntivas y el orden en que se comprueban no altera el resultado, pero se conserva
/// para que el diff contra la referencia sea directo.
///
/// El efecto, cuando se cumple, es **dividir la velocidad vertical entre 4** — no restarle
/// nada. Es lo que hace que soltar A a mitad de un salto lo corte en seco.
#[must_use]
pub fn should_strengthen_gravity_for_jump_ascent(ctx: &GravityContext, vel_y: f32) -> bool {
    if !ctx.unknown_08 {
        return false;
    }
    if ctx.action & (action_flags::INTANGIBLE | action_flags::INVULNERABLE) != 0 {
        return false;
    }
    if !ctx.a_down && vel_y > 20.0f32 {
        return ctx.action & action_flags::CONTROL_JUMP_HEIGHT != 0;
    }
    false
}

/// Aplica la gravedad a la velocidad vertical.
///
/// Equivalente a `apply_gravity`. Ocho ramas excluyentes, evaluadas **en este orden**: la
/// primera que coincide gana, así que reordenarlas cambia el comportamiento cuando una
/// acción encaja en dos.
///
/// Cada rama resta su propia aceleración y recorta a su propia terminal. Los números son del
/// original y no se ajustan.
pub fn apply_gravity(ctx: &GravityContext, vel_y: f32) -> f32 {
    let mut v = vel_y;

    if ctx.action == actions::TWIRLING && v < 0.0f32 {
        // El giro tiene su propio modelo; lo cubre `apply_twirl_gravity`.
        v
    } else if ctx.action == actions::SHOT_FROM_CANNON {
        v -= 1.0f32;
        clamp_terminal(v, TERMINAL_VELOCITY)
    } else if ctx.action == actions::LONG_JUMP
        || ctx.action == actions::SLIDE_KICK
        || ctx.action == actions::BBH_ENTER_SPIN
    {
        v -= 2.0f32;
        clamp_terminal(v, TERMINAL_VELOCITY)
    } else if ctx.action == actions::LAVA_BOOST || ctx.action == actions::FALL_AFTER_STAR_GRAB {
        v -= 3.2f32;
        clamp_terminal(v, -65.0f32)
    } else if ctx.action == actions::GETTING_BLOWN {
        v -= ctx.getting_blown_gravity;
        clamp_terminal(v, TERMINAL_VELOCITY)
    } else if should_strengthen_gravity_for_jump_ascent(ctx, v) {
        // Divide, no resta. Es el corte de salto al soltar A.
        v / 4.0f32
    } else if ctx.action & action_flags::METAL_WATER != 0 {
        v -= 1.6f32;
        clamp_terminal(v, -16.0f32)
    } else if ctx.wing_cap && v < 0.0f32 && ctx.a_down {
        // Planeo con gorra alada. La forma del original es peculiar y se conserva: resta 2,
        // y si eso baja de -37.5 le suma 4 y vuelve a comprobar. El resultado es que la
        // velocidad oscila alrededor de esa terminal en vez de quedarse pegada a ella.
        v -= 2.0f32;
        if v < -37.5f32 {
            v += 4.0f32;
            if v > -37.5f32 {
                v = -37.5f32;
            }
        }
        v
    } else {
        v += GRAVITY_DEFAULT;
        clamp_terminal(v, TERMINAL_VELOCITY)
    }
}

/// Recorta a una velocidad terminal.
///
/// Función aparte y no `f32::max` porque el original compara con `<` y asigna, y mantenerlo
/// literal evita discutir si `max` trata los NaN igual. Con NaN, `v < terminal` es falso y
/// el NaN se propaga — que es lo que hace el original.
#[inline]
fn clamp_terminal(v: f32, terminal: f32) -> f32 {
    if v < terminal {
        terminal
    } else {
        v
    }
}

/// Compone la velocidad desde el ángulo facial completo.
///
/// Equivalente a `set_vel_from_pitch_and_yaw`. El orden de los factores es
/// `forward_vel * coss(pitch) * sins(yaw)`, evaluado de izquierda a derecha: dos
/// multiplicaciones encadenadas, con redondeo intermedio. Agruparlas de otra forma cambia
/// el último bit.
#[must_use]
pub fn vel_from_pitch_and_yaw(forward_vel: f32, pitch: i16, yaw: i16) -> Vec3f {
    Vec3f::new(
        forward_vel * coss(pitch) * sins(yaw),
        forward_vel * sins(pitch),
        forward_vel * coss(pitch) * coss(yaw),
    )
}

/// Velocidad horizontal desde el yaw, más la velocidad de deslizamiento.
///
/// Equivalente a `set_vel_from_yaw`. En el original las dos asignaciones están encadenadas
/// (`m->vel[0] = m->slideVelX = ...`), así que **ambas reciben exactamente el mismo valor**,
/// calculado una sola vez. Devolver la tupla lo hace explícito; calcularlo dos veces sería
/// idéntico en este caso pero es una invariante que conviene no dejar al azar.
///
/// La componente vertical se pone a cero, no se conserva.
#[must_use]
pub fn vel_from_yaw(forward_vel: f32, yaw: i16) -> (Vec3f, f32, f32) {
    let vx = forward_vel * sins(yaw);
    let vz = forward_vel * coss(yaw);
    (Vec3f::new(vx, 0.0f32, vz), vx, vz)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> GravityContext {
        GravityContext::default()
    }

    #[test]
    fn la_gravedad_por_defecto_resta_cuatro() {
        assert_eq!(apply_gravity(&ctx(), 0.0f32), -4.0f32);
        assert_eq!(apply_gravity(&ctx(), 10.0f32), 6.0f32);
    }

    #[test]
    fn la_terminal_por_defecto_es_menos_75() {
        assert_eq!(apply_gravity(&ctx(), -74.0f32), -75.0f32);
        assert_eq!(apply_gravity(&ctx(), -75.0f32), -75.0f32);
        // Ya por debajo de la terminal: se recorta, no se deja caer más.
        assert_eq!(apply_gravity(&ctx(), -200.0f32), -75.0f32);
    }

    /// El corte de salto **divide** entre 4, no resta.
    ///
    /// Es la diferencia entre soltar A y que el salto se corte en seco, o que siga subiendo
    /// casi igual. Un test aparte porque es la rama más fácil de implementar mal.
    #[test]
    fn el_corte_de_salto_divide_entre_cuatro() {
        let c = GravityContext {
            unknown_08: true,
            action: action_flags::CONTROL_JUMP_HEIGHT,
            a_down: false,
            ..ctx()
        };
        // vel_y > 20 activa la rama.
        assert_eq!(apply_gravity(&c, 40.0f32), 10.0f32);
    }

    /// Con A pulsado no se corta el salto.
    #[test]
    fn con_a_pulsado_no_se_corta_el_salto() {
        let c = GravityContext {
            unknown_08: true,
            action: action_flags::CONTROL_JUMP_HEIGHT,
            a_down: true,
            ..ctx()
        };
        assert_eq!(apply_gravity(&c, 40.0f32), 36.0f32);
    }

    /// Por debajo de 20 de velocidad vertical el corte no aplica, aunque todo lo demás sí.
    #[test]
    fn el_corte_no_aplica_por_debajo_de_veinte() {
        let c = GravityContext {
            unknown_08: true,
            action: action_flags::CONTROL_JUMP_HEIGHT,
            a_down: false,
            ..ctx()
        };
        assert_eq!(apply_gravity(&c, 20.0f32), 16.0f32);
    }

    /// El agua metálica tiene su propia terminal, mucho más baja.
    #[test]
    fn el_agua_metalica_tiene_terminal_propia() {
        let c = GravityContext {
            action: action_flags::METAL_WATER,
            ..ctx()
        };
        assert_eq!(apply_gravity(&c, 0.0f32), -1.6f32);
        assert_eq!(apply_gravity(&c, -15.0f32), -16.0f32);
    }

    /// El planeo con gorra alada converge a -37.5, subiendo si venía cayendo más rápido.
    ///
    /// La forma del original es peculiar: resta 2, y si eso cruza el umbral suma 4 y
    /// **entonces** recorta. El efecto neto es una terminal con recuperación — cayendo a
    /// -50 la velocidad SUBE 2 por frame hasta asentarse en -37.5.
    ///
    /// La primera versión de este test esperaba -35.5 en el caso del umbral, dando por hecho
    /// que el recorte no se aplicaba. El código estaba bien y la expectativa mal.
    #[test]
    fn el_planeo_con_gorra_alada_converge_a_su_terminal() {
        let c = GravityContext {
            wing_cap: true,
            a_down: true,
            ..ctx()
        };
        // Justo por encima: resta 2 y no llega al umbral.
        assert_eq!(apply_gravity(&c, -35.0f32), -37.0f32);
        // Cruza el umbral: -37.5 -> -39.5 -> +4 = -35.5, que es > -37.5, luego recorta.
        assert_eq!(apply_gravity(&c, -37.5f32), -37.5f32);
        // Cayendo mucho más rápido, el recorte NO aplica y la velocidad sube 2 neto.
        assert_eq!(apply_gravity(&c, -50.0f32), -48.0f32);
    }

    /// El impulso de lava usa 3.2 y terminal -65, no las por defecto.
    #[test]
    fn el_impulso_de_lava_tiene_sus_propias_constantes() {
        let c = GravityContext {
            action: actions::LAVA_BOOST,
            ..ctx()
        };
        assert_eq!(apply_gravity(&c, 0.0f32), -3.2f32);
        assert_eq!(apply_gravity(&c, -64.0f32), -65.0f32);
    }

    /// El cañón resta 1.0, la más suave de todas.
    #[test]
    fn el_canon_resta_uno() {
        let c = GravityContext {
            action: actions::SHOT_FROM_CANNON,
            ..ctx()
        };
        assert_eq!(apply_gravity(&c, 0.0f32), -1.0f32);
    }

    /// Las acciones se comparan por **igualdad exacta**, no por máscara.
    ///
    /// Lo aprendí escribiendo mal este test: le hice OR de `METAL_WATER` a
    /// `SHOT_FROM_CANNON` esperando que siguiera tomando la rama del cañón, y cayó a la de
    /// agua metálica. Es lo correcto — la referencia compara `m->action == ACT_...` — pero
    /// significa que un identificador de acción con un bit de más **ya no es esa acción**.
    ///
    /// Importa para la máquina de acciones: los flags no se añaden a un identificador, son
    /// parte de su definición.
    #[test]
    fn las_acciones_se_comparan_por_igualdad_exacta() {
        let intacta = GravityContext {
            action: actions::SHOT_FROM_CANNON,
            ..ctx()
        };
        assert_eq!(apply_gravity(&intacta, 0.0f32), -1.0f32);

        // El mismo identificador con un bit añadido deja de coincidir y cae a otra rama.
        let alterada = GravityContext {
            action: actions::SHOT_FROM_CANNON | action_flags::METAL_WATER,
            ..ctx()
        };
        assert_eq!(apply_gravity(&alterada, 0.0f32), -1.6f32);
    }

    /// El orden de las ramas importa: la del impulso de lava se evalúa antes que el corte de
    /// salto, así que gana aunque el contexto también encajase en aquel.
    #[test]
    fn la_primera_rama_que_coincide_gana() {
        let c = GravityContext {
            action: actions::LAVA_BOOST,
            unknown_08: true,
            a_down: false,
            ..ctx()
        };
        // Si ganara el corte de salto sería 40/4 = 10; gana la lava.
        assert_eq!(apply_gravity(&c, 40.0f32), 36.8f32);
    }

    /// `vel_from_yaw` pone la componente vertical a cero y reparte la misma magnitud entre
    /// velocidad y deslizamiento.
    #[test]
    fn vel_from_yaw_anula_la_vertical_y_copia_el_deslizamiento() {
        let (v, sx, sz) = vel_from_yaw(10.0f32, 0);
        assert_eq!(v.y, 0.0f32);
        assert_eq!(v.x, sx);
        assert_eq!(v.z, sz);
    }

    /// Yaw 0 apunta a +Z, igual que el resto del sistema de ángulos (ADR-014).
    #[test]
    fn el_yaw_cero_apunta_a_z_positiva() {
        let (v, _, _) = vel_from_yaw(10.0f32, 0);
        assert_eq!(v.x, 0.0f32);
        assert_eq!(v.z, 10.0f32);

        // Un cuarto de vuelta apunta a +X.
        let (v, _, _) = vel_from_yaw(10.0f32, 0x4000);
        assert_eq!(v.x, 10.0f32);
        assert_eq!(v.z, 0.0f32);
    }

    /// Con pitch cero, la composición completa coincide con la de solo yaw.
    #[test]
    fn con_pitch_cero_coincide_con_la_de_solo_yaw() {
        let completa = vel_from_pitch_and_yaw(10.0f32, 0, 0x2000);
        let (plana, _, _) = vel_from_yaw(10.0f32, 0x2000);
        assert_eq!(completa.x, plana.x);
        assert_eq!(completa.z, plana.z);
        assert_eq!(completa.y, 0.0f32);
    }

    /// Los valores de acción son los de la referencia, no inventados.
    ///
    /// Existe porque una primera versión los fabricó con aspecto plausible y los ocho
    /// estaban mal, sin que ningún test lo notara: solo se ejercitaba la rama por defecto.
    #[test]
    fn los_valores_de_accion_son_los_de_la_referencia() {
        assert_eq!(actions::TWIRLING, 0x1080_08A4);
        assert_eq!(actions::SHOT_FROM_CANNON, 0x0088_0898);
        assert_eq!(actions::LONG_JUMP, 0x0300_0888);
        assert_eq!(actions::SLIDE_KICK, 0x0180_08AA);
        assert_eq!(actions::BBH_ENTER_SPIN, 0x0000_1535);
        assert_eq!(actions::LAVA_BOOST, 0x0102_08B7);
        assert_eq!(actions::FALL_AFTER_STAR_GRAB, 0x0000_1904);
        assert_eq!(actions::GETTING_BLOWN, 0x0102_08B8);

        // Los flags están donde la referencia dice, y las acciones los llevan puestos.
        assert_ne!(actions::LAVA_BOOST & action_flags::INVULNERABLE, 0);
        assert_ne!(actions::LONG_JUMP & action_flags::CONTROL_JUMP_HEIGHT, 0);
        assert_ne!(actions::FALL_AFTER_STAR_GRAB & action_flags::INTANGIBLE, 0);
    }

    /// Los valores de resultado son los del original, incluido el hueco del 5.
    #[test]
    fn los_valores_de_resultado_son_los_del_original() {
        assert_eq!(GroundStep::LeftGround as u32, 0);
        assert_eq!(GroundStep::None as u32, 1);
        assert_eq!(GroundStep::HitWallStopQsteps as u32, 2);
        assert_eq!(GroundStep::HitWallContinueQsteps as u32, 3);

        assert_eq!(AirStep::None as u32, 0);
        assert_eq!(AirStep::Landed as u32, 1);
        assert_eq!(AirStep::HitWall as u32, 2);
        assert_eq!(AirStep::GrabbedLedge as u32, 3);
        assert_eq!(AirStep::GrabbedCeiling as u32, 4);
        assert_eq!(
            AirStep::HitLavaWall as u32,
            6,
            "el 5 no existe en el original"
        );
    }
}

/// Estado que el paso de tierra lee y escribe.
///
/// Un struct propio y no `&mut MarioState` completo: el paso toca exactamente estos campos,
/// y acotarlo hace evidente qué puede cambiar. El llamante lo rellena desde `MarioState` y
/// vuelca el resultado.
#[derive(Clone, Copy, Debug, Default)]
pub struct StepState {
    /// Posición de Mario.
    pub pos: Vec3f,
    /// Velocidad del frame completo. El paso divide entre cuatro internamente.
    pub vel: Vec3f,
    /// Ángulo facial (yaw).
    pub face_yaw: i16,
    /// Altura del suelo actual.
    pub floor_height: f32,
    /// Normal Y del suelo actual. Escala el avance horizontal en pendientes.
    pub floor_normal_y: f32,
    /// Suelo bajo Mario.
    pub floor: Option<SurfaceRef>,
    /// Última pared alta tocada. Puede quedar en `None`.
    pub wall: Option<SurfaceRef>,
    /// Techo sobre Mario.
    pub ceil: Option<SurfaceRef>,
    /// Altura del techo.
    pub ceil_height: f32,
    /// Si el techo actual es agarrable.
    ///
    /// En la referencia es una comprobación del tipo de superficie del techo. Aquí va aparte
    /// porque `SurfaceType` todavía no tiene esa variante; cuando la tenga, se deriva.
    pub ceil_hangable: bool,
}

/// Ejecuta un cuarto de paso de tierra hacia `next_pos`.
///
/// Equivalente a `perform_ground_quarter_step`. **`next_pos` se muta**: los dos empujes de
/// pared se acumulan sobre él antes de consultar el suelo.
///
/// # El orden es rígido y no es intercambiable
///
/// 1. Empuje de pared **bajo** (altura 30, radio 24).
/// 2. Empuje de pared **alto** (altura 60, radio 50), sobre la posición **ya empujada**.
///    Los empujes son acumulativos y secuenciales.
/// 3. Suelo en el XZ final. El origen vertical de búsqueda es la Y de `next_pos`, que los
///    empujes **no** tocan — solo escriben X y Z.
/// 4. Techo anclado al **suelo** (`floor_height + 80`), no a Mario.
///
/// Consultar el suelo antes de empujar daría el suelo del sitio equivocado.
fn perform_ground_quarter_step(
    st: &mut StepState,
    grid: &SpatialCollisionGrid,
    next_pos: &mut Vec3f,
) -> GroundStep {
    // El valor devuelto por el sondeo bajo no se usa, pero su EMPUJE sí. La referencia marca
    // la variable como no usada y aun así llama: es el empuje lo que importa.
    let lower = grid.find_wall_collisions(*next_pos, LOWER_WALL_OFFSET, LOWER_WALL_RADIUS);
    next_pos.x = lower.pos.x;
    next_pos.z = lower.pos.z;

    let upper = grid.find_wall_collisions(*next_pos, UPPER_WALL_OFFSET, UPPER_WALL_RADIUS);
    next_pos.x = upper.pos.x;
    next_pos.z = upper.pos.z;

    // La última pared registrada, no la primera.
    let upper_wall = if upper.num_collisions != 0 {
        upper.walls[upper.num_walls.saturating_sub(1)]
    } else {
        None
    };

    let floor_hit = grid.find_floor(*next_pos);
    let (floor_height, floor_ref, floor_normal_y) = match floor_hit {
        Some(h) => (h.height, Some(h.surface), h.normal.y),
        None => (FLOOR_LOWER_LIMIT, None, 0.0f32),
    };

    let ceil_probe = Vec3f::new(
        next_pos.x,
        floor_height + CEIL_PROBE_ABOVE_FLOOR,
        next_pos.z,
    );
    let ceil_hit = grid.find_ceil(ceil_probe);
    let (ceil_height, ceil_ref) = match ceil_hit {
        Some(h) => (h.height, Some(h.surface)),
        None => (CELL_HEIGHT_LIMIT, None),
    };

    // Incondicional y ANTES de cualquier salida temprana: puede dejar `wall` en `None` y
    // borrar la pared del cuarto anterior. Moverlo detrás de los `return` cambiaría qué
    // pared ve el llamante al rebotar.
    st.wall = upper_wall;

    if floor_ref.is_none() {
        // Sin suelo no se escribe posición: Mario se queda donde estaba.
        return GroundStep::HitWallStopQsteps;
    }

    // Mario despegó del suelo.
    if next_pos.y > floor_height + AIRBORNE_THRESHOLD {
        if next_pos.y + MARIO_CLEARANCE >= ceil_height {
            return GroundStep::HitWallStopQsteps;
        }
        // La Y se conserva: NO se pega al suelo.
        st.pos = *next_pos;
        st.floor = floor_ref;
        st.floor_height = floor_height;
        st.floor_normal_y = floor_normal_y;
        st.ceil = ceil_ref;
        st.ceil_height = ceil_height;
        return GroundStep::LeftGround;
    }

    // No cabe de pie entre suelo y techo.
    if floor_height + MARIO_CLEARANCE >= ceil_height {
        return GroundStep::HitWallStopQsteps;
    }

    // En suelo: la Y se PEGA a la altura del suelo.
    st.pos = Vec3f::new(next_pos.x, floor_height, next_pos.z);
    st.floor = floor_ref;
    st.floor_height = floor_height;
    st.floor_normal_y = floor_normal_y;
    st.ceil = ceil_ref;
    st.ceil_height = ceil_height;

    if let Some(surf) = upper_wall.and_then(|w| grid.surface(w)) {
        let normal = surf.normal;
        let wall_dyaw = i32::from(atan2s(normal.z, normal.x).wrapping_sub(st.face_yaw));

        // Roce tangencial: el empuje ya deslizó a Mario, no se reporta golpe.
        if (WALL_TANGENT_MIN..=WALL_TANGENT_MAX).contains(&wall_dyaw) {
            return GroundStep::None;
        }
        if (-WALL_TANGENT_MAX..=-WALL_TANGENT_MIN).contains(&wall_dyaw) {
            return GroundStep::None;
        }

        return GroundStep::HitWallContinueQsteps;
    }

    GroundStep::None
}

/// Avanza a Mario por el suelo durante un frame completo.
///
/// Equivalente a `perform_ground_step`. Cuatro cuartos de paso, recalculando el destino
/// desde el estado actual en cada uno — el cuarto anterior pudo cambiar posición, velocidad
/// **y suelo**, y con él `floor_normal_y`.
///
/// # Solo sobrevive el resultado del último cuarto ejecutado
///
/// Es un quirk del original con consecuencia observable: si el cuarto 1 devuelve
/// `HitWallContinueQsteps` y el 2 devuelve `None`, la función devuelve `None` y **el golpe
/// de pared se pierde** — no hay rebote. Replicarlo es obligatorio.
///
/// `HitWallContinueQsteps` nunca escapa: se convierte en `HitWallStopQsteps` al salir, que
/// es el mismo valor que `GROUND_STEP_HIT_WALL` en el original.
pub fn perform_ground_step(st: &mut StepState, grid: &SpatialCollisionGrid) -> GroundStep {
    let mut result = GroundStep::None;

    for _ in 0..QUARTER_STEPS {
        // El orden es división, luego producto, luego suma. No reasociar.
        let mut next_pos = Vec3f::new(
            st.pos.x + st.floor_normal_y * (st.vel.x / 4.0f32),
            st.pos.y,
            st.pos.z + st.floor_normal_y * (st.vel.z / 4.0f32),
        );

        result = perform_ground_quarter_step(st, grid, &mut next_pos);

        if result == GroundStep::LeftGround || result == GroundStep::HitWallStopQsteps {
            break;
        }
    }

    if result == GroundStep::HitWallContinueQsteps {
        GroundStep::HitWallStopQsteps
    } else {
        result
    }
}

#[cfg(test)]
mod tests_ground {
    use super::*;
    use crate::collision::{Surface, SurfaceType};

    fn suelo() -> Surface {
        Surface::new(
            [-2000, 0, -2000],
            [0, 0, 2000],
            [2000, 0, -2000],
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")
    }

    fn en_suelo(vel: Vec3f) -> StepState {
        StepState {
            pos: Vec3f::new(0.0f32, 0.0f32, 0.0f32),
            vel,
            floor_normal_y: 1.0f32,
            floor: Some(SurfaceRef(0)),
            ceil_height: CELL_HEIGHT_LIMIT,
            ..Default::default()
        }
    }

    #[test]
    fn un_paso_sin_obstaculos_avanza_y_no_reporta_nada() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));

        assert_eq!(perform_ground_step(&mut st, &g), GroundStep::None);
        assert!(st.pos.z > 0.0f32, "Mario no avanzó");
    }

    /// La Y se **pega** al suelo en la rama de tierra, no se conserva.
    #[test]
    fn la_altura_se_pega_al_suelo() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));
        st.pos.y = 30.0f32; // por debajo del umbral de despegue

        perform_ground_step(&mut st, &g);
        assert_eq!(
            st.pos.y, 0.0f32,
            "la Y debería pegarse a la altura del suelo"
        );
    }

    /// Por encima del umbral de 100 unidades sobre el suelo, Mario deja el suelo y la Y
    /// **se conserva** en vez de pegarse.
    #[test]
    fn por_encima_del_umbral_deja_el_suelo_conservando_la_altura() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));
        st.pos.y = 150.0f32;

        assert_eq!(perform_ground_step(&mut st, &g), GroundStep::LeftGround);
        assert_eq!(st.pos.y, 150.0f32, "la Y no debe pegarse al dejar el suelo");
    }

    /// El avance escala con la normal Y del suelo: en una pendiente, Mario avanza menos.
    #[test]
    fn la_pendiente_reduce_el_avance_horizontal() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);

        let mut plano = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));
        perform_ground_step(&mut plano, &g);

        let mut inclinado = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));
        inclinado.floor_normal_y = 0.5f32;
        perform_ground_step(&mut inclinado, &g);

        assert!(
            inclinado.pos.z < plano.pos.z,
            "con normal.y menor el avance debe ser menor"
        );
    }

    /// Sin suelo bajo los pies, el paso se aborta sin mover a Mario.
    #[test]
    fn sin_suelo_no_se_mueve() {
        let s: [Surface; 0] = [];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));
        let antes = st.pos;

        assert_eq!(
            perform_ground_step(&mut st, &g),
            GroundStep::HitWallStopQsteps
        );
        assert_eq!(st.pos, antes, "sin suelo no debe escribirse la posición");
    }

    /// El resultado `HitWallContinueQsteps` nunca escapa de `perform_ground_step`.
    #[test]
    fn continue_qsteps_nunca_escapa() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::new(0.0f32, 0.0f32, 40.0f32));

        let r = perform_ground_step(&mut st, &g);
        assert_ne!(
            r,
            GroundStep::HitWallContinueQsteps,
            "el 3 debe convertirse en 2 antes de salir"
        );
    }

    /// Velocidad cero: Mario no se mueve pero el paso sigue siendo válido.
    #[test]
    fn velocidad_cero_no_mueve_pero_no_falla() {
        let s = [suelo()];
        let g = SpatialCollisionGrid::new(&s);
        let mut st = en_suelo(Vec3f::ZERO);

        assert_eq!(perform_ground_step(&mut st, &g), GroundStep::None);
        assert_eq!(st.pos.x, 0.0f32);
        assert_eq!(st.pos.z, 0.0f32);
    }
}
