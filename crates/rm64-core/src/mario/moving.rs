//! Acciones de movimiento por el suelo: caminar, frenar, girar y deslizarse.
//!
//! Reimplementación del comportamiento de `game/mario_actions_moving.c`. Ver ADR-002.
//!
//! # Qué cubre
//!
//! El **modelo de velocidad**, que es lo que este fichero aporta de verdad. Hasta ahora el
//! motor multiplicaba por 0.8 cada frame como marcador de posición; eso desaparece.
//!
//! # Casi nada aquí es una sola constante
//!
//! Cada magnitud —aceleración en pendiente, deceleración, qué cuenta como pendiente, qué
//! cuenta como resbaladizo— depende de la **clase** del suelo, y las cuatro clases usan
//! umbrales distintos. Un suelo de hielo empieza a considerarse pendiente a 5° y uno normal
//! a 15°.
//!
//! Por eso las tablas están juntas y no repartidas: es la única forma de ver que
//! [`slope_accel`] y [`slope_decel_factor`] ordenan las clases **al revés** una de otra —
//! lo resbaladizo acelera más y frena menos.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::airborne::approach_f32;
use crate::collision::SurfaceType;
use rm64_math::{coss, sins};

/// Identificadores de acción de movimiento, verificados contra `include/sm64.h`.
pub mod ids {
    /// Caminar. `include/sm64.h:214`.
    pub const WALKING: u32 = 0x0400_0440;
    /// Darse la vuelta. `include/sm64.h:216`.
    pub const TURNING_AROUND: u32 = 0x0000_0443;
    /// Terminar de darse la vuelta. `include/sm64.h:217`.
    pub const FINISH_TURNING_AROUND: u32 = 0x0000_0444;
    /// Frenar derrapando. `include/sm64.h:218`.
    pub const BRAKING: u32 = 0x0400_0445;
    /// Gatear. `include/sm64.h:221`.
    pub const CRAWLING: u32 = 0x0400_8448;
    /// Decelerar. `include/sm64.h:223`.
    pub const DECELERATING: u32 = 0x0400_044A;
    /// Deslizarse sentado. `include/sm64.h:227`.
    pub const BUTT_SLIDE: u32 = 0x0084_0452;
    /// Puñetazo en movimiento. `include/sm64.h:232`.
    pub const MOVE_PUNCHING: u32 = 0x0080_0457;
    /// Deslizarse agachado. `include/sm64.h:233`.
    pub const CROUCH_SLIDE: u32 = 0x0480_8459;

    // Aterrizajes en movimiento. Se distinguen de los `*_LAND_STOP` de `stationary`: estos
    // conservan la velocidad, aquéllos paran.
    /// Aterrizaje de salto. `include/sm64.h:243`.
    pub const JUMP_LAND: u32 = 0x0400_0470;
    /// Aterrizaje de caída libre. `include/sm64.h:244`.
    pub const FREEFALL_LAND: u32 = 0x0400_0471;
    /// Aterrizaje de salto doble. `include/sm64.h:245`.
    pub const DOUBLE_JUMP_LAND: u32 = 0x0400_0472;
    /// Aterrizaje de salto lateral. `include/sm64.h:246`.
    pub const SIDE_FLIP_LAND: u32 = 0x0400_0473;
    /// Aterrizaje de salto triple. `include/sm64.h:251`.
    pub const TRIPLE_JUMP_LAND: u32 = 0x0400_0478;
    /// Aterrizaje de voltereta hacia atrás. `include/sm64.h:253`.
    pub const BACKFLIP_LAND: u32 = 0x0400_047A;
    /// Aterrizaje de salto largo. `include/sm64.h:252`.
    pub const LONG_JUMP_LAND: u32 = 0x0000_0479;
    /// Parada tras salto largo. `include/sm64.h:207`.
    pub const LONG_JUMP_LAND_STOP: u32 = 0x0800_023B;
    /// Salto triple con gorra alada. `include/sm64.h:269`.
    pub const FLYING_TRIPLE_JUMP: u32 = 0x0300_0894;
}

/// Configuración de una acción de aterrizaje.
///
/// Equivalente a `struct LandingAction`. Cada aterrizaje es esta tabla más
/// [`common_landing_cancels`]; no hay lógica propia por acción.
#[derive(Clone, Copy, Debug)]
pub struct LandingAction {
    /// Identificador de la acción de aterrizaje.
    pub id: u32,
    /// Cuántos frames dura antes de pasar sola a [`LandingAction::end`].
    pub num_frames: u16,
    /// Frames que se conceden para encadenar el siguiente salto.
    ///
    /// Vale cero en el salto triple y la voltereta hacia atrás: **ahí la cadena termina**.
    pub double_jump_timer: u16,
    /// A dónde va si el suelo es demasiado empinado.
    pub very_steep: u32,
    /// A dónde va al agotar los frames.
    pub end: u32,
    /// A dónde va al pulsar A.
    pub a_pressed: u32,
    /// A dónde va si deja de haber suelo.
    pub off_floor: u32,
    /// A dónde va si toca deslizarse.
    pub slide: u32,
}

/// Cómo se resuelve pulsar A durante un aterrizaje.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum APress {
    /// Salto normal: usa el valor de la tabla.
    Jumping,
    /// Salto triple: **ignora la tabla** y decide por velocidad y gorra.
    Triple,
}

/// Las acciones de aterrizaje.
///
/// Equivalente a las tablas `s*LandAction`. Todas duran 4 frames menos el salto largo, que
/// dura 6.
pub const LANDING_ACTIONS: [(LandingAction, APress); 7] = [
    (
        LandingAction {
            id: ids::JUMP_LAND,
            num_frames: 4,
            double_jump_timer: 5,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::JUMP_LAND_STOP,
            a_pressed: super::jumps::ids::DOUBLE_JUMP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
    (
        LandingAction {
            id: ids::FREEFALL_LAND,
            num_frames: 4,
            double_jump_timer: 5,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::FREEFALL_LAND_STOP,
            a_pressed: super::jumps::ids::DOUBLE_JUMP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
    (
        LandingAction {
            id: ids::SIDE_FLIP_LAND,
            num_frames: 4,
            double_jump_timer: 5,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::SIDE_FLIP_LAND_STOP,
            a_pressed: super::jumps::ids::DOUBLE_JUMP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
    (
        LandingAction {
            id: ids::LONG_JUMP_LAND,
            // El único que dura 6 frames en vez de 4.
            num_frames: 6,
            double_jump_timer: 5,
            very_steep: super::jumps::ids::FREEFALL,
            end: ids::LONG_JUMP_LAND_STOP,
            a_pressed: super::step::actions::LONG_JUMP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
    (
        LandingAction {
            id: ids::DOUBLE_JUMP_LAND,
            num_frames: 4,
            double_jump_timer: 5,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::DOUBLE_JUMP_LAND_STOP,
            // La tabla dice salto simple, pero el resolutor de salto triple **no la mira**.
            // Se conserva el valor de la referencia aunque sea inalcanzable.
            a_pressed: super::jumps::ids::JUMP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Triple,
    ),
    (
        LandingAction {
            id: ids::TRIPLE_JUMP_LAND,
            num_frames: 4,
            // Cero: aquí se acaba la cadena de saltos.
            double_jump_timer: 0,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::TRIPLE_JUMP_LAND_STOP,
            a_pressed: 0,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
    (
        LandingAction {
            id: ids::BACKFLIP_LAND,
            num_frames: 4,
            double_jump_timer: 0,
            very_steep: super::jumps::ids::FREEFALL,
            end: super::stationary::ids::BACKFLIP_LAND_STOP,
            a_pressed: super::jumps::ids::BACKFLIP,
            off_floor: super::jumps::ids::FREEFALL,
            slide: super::stationary::ids::BEGIN_SLIDING,
        },
        APress::Jumping,
    ),
];

/// Busca la configuración de un aterrizaje por su identificador.
#[must_use]
pub fn landing_action(id: u32) -> Option<&'static (LandingAction, APress)> {
    LANDING_ACTIONS.iter().find(|(a, _)| a.id == id)
}

/// Velocidad mínima para que pulsar A tras un salto doble dé un salto triple.
pub const TRIPLE_JUMP_MIN_SPEED: f32 = 20.0;

/// Qué salto sale de pulsar A tras aterrizar de un salto doble.
///
/// Equivalente a `set_triple_jump_action`. **El triple salto exige velocidad**: parado sale
/// un salto simple. Es la razón de que haya que coger carrerilla para encadenarlo, y de que
/// el truco no funcione dando saltos en el sitio.
#[must_use]
pub fn triple_jump_action(forward_vel: f32, wing_cap: bool) -> u32 {
    if wing_cap {
        ids::FLYING_TRIPLE_JUMP
    } else if forward_vel > TRIPLE_JUMP_MIN_SPEED {
        super::jumps::ids::TRIPLE_JUMP
    } else {
        super::jumps::ids::JUMP
    }
}

/// Cadena de cancelación de los aterrizajes en movimiento.
///
/// Equivalente a `common_landing_cancels`. Devuelve la acción a la que pasar, si alguna.
///
/// El temporizador se incrementa **aquí dentro y antes de compararlo**, como en la
/// referencia, así que un aterrizaje de 4 frames dura exactamente cuatro.
///
/// Que lo incremente esta función y no el bucle de frame no es un detalle de estilo: el
/// temporizador se vuelca al golden trace, y subirlo en otro sitio deja el valor
/// desplazado un frame respecto a la referencia en **todos** los frames. La cuenta saldría
/// igual y el trace no.
///
/// # El comentario de la referencia sobre este orden
///
/// El original anota aquí que todo esto —incluida la inclinación del suelo— se comprueba
/// **antes** de verificar que Mario esté realmente sobre el suelo, y que de ahí sale el
/// deslizamiento a distancia. Se conserva el orden con su consecuencia.
#[must_use]
pub fn common_landing_cancels(
    la: &LandingAction,
    a_press: APress,
    ctx: &LandingContext,
    floor: &FloorInfo,
    action_timer: &mut u16,
) -> Option<u32> {
    use super::stationary::input_flags as f;

    if floor.normal_y < super::stationary::STEEP_FLOOR_NORMAL_Y {
        return Some(la.very_steep);
    }

    if should_begin_sliding(
        ctx.input,
        ctx.forward_vel,
        floor.angle,
        ctx.face_yaw,
        floor.terrain_is_slide,
    ) {
        return Some(la.slide);
    }

    if ctx.input & f::FIRST_PERSON != 0 {
        return Some(la.end);
    }

    *action_timer += 1;
    if *action_timer >= la.num_frames {
        return Some(la.end);
    }

    if ctx.input & f::A_PRESSED != 0 {
        return Some(match a_press {
            APress::Jumping => la.a_pressed,
            APress::Triple => triple_jump_action(ctx.forward_vel, ctx.wing_cap),
        });
    }

    if ctx.input & f::OFF_FLOOR != 0 {
        return Some(la.off_floor);
    }

    None
}

/// Lo que la cadena de aterrizaje consulta de Mario.
#[derive(Clone, Copy, Debug, Default)]
pub struct LandingContext {
    /// Flags de entrada del frame.
    pub input: u16,
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Rumbo de la cara.
    pub face_yaw: i16,
    /// Si lleva la gorra alada, que cambia qué salto sale del salto triple.
    pub wing_cap: bool,
}

/// Modelo de velocidad de un frame de aterrizaje.
///
/// Equivalente a la parte de velocidad de `common_landing_action`. Tres casos según lo que
/// pida el jugador, y **no son intercambiables**: con el stick puesto hay rozamiento suave,
/// sin stick pero rápido hay freno de verdad, y sin stick y lento simplemente se anula la
/// caída.
pub fn common_landing_speed(st: &mut MoveState, floor: &FloorInfo, input: u16) {
    if input & super::stationary::input_flags::NONZERO_ANALOG != 0 {
        apply_landing_accel(st, floor, LANDING_FRICTION);
    } else if st.forward_vel >= BRAKE_MIN_SPEED {
        apply_slope_decel(st, floor, SLOPE_DECEL_COEF);
    } else {
        st.vel.1 = 0.0;
    }
}

/// Clase de resbaladizo de un suelo.
///
/// En la referencia son `SURFACE_CLASS_*`. Ojo al leerla: varias funciones hacen `switch`
/// sobre esto pero escriben los nombres de los `SURFACE_*` de **tipo**, que son otro
/// conjunto. Parece un bug y no lo es — los valores coinciden (`0x13`, `0x14`, `0x15`), así
/// que el `switch` acierta. Aquí no puede pasar: son un `enum`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FloorClass {
    /// Suelo normal.
    #[default]
    Default,
    /// Nada resbaladizo: frena antes y no acelera en pendiente.
    NotSlippery,
    /// Resbaladizo.
    Slippery,
    /// Muy resbaladizo: hielo y toboganes.
    VerySlippery,
}

/// Clase de suelo a partir del tipo de superficie y el terreno del nivel.
///
/// Equivalente a `mario_get_floor_class`. El terreno de tobogán arrastra a toda el área a
/// muy resbaladizo aunque la superficie concreta sea normal.
/// # Los catorce tipos son los catorce `case` de la referencia
///
/// El `switch` de `mario_get_floor_class` no agrupa tres tipos sino catorce: cada clase tiene
/// sus variantes dura, con ruido y sin colisión de cámara. Antes aquí solo estaban los tres
/// nombres «limpios», así que el hielo (`SURFACE_ICE`), las tres pistas con ruido de Cool Cool
/// Mountain y los toboganes con `NO_CAM_COL_*` se comportaban como suelo neutro: el umbral de
/// pendiente pasaba de cinco grados a quince y dejaban de resbalar.
#[must_use]
pub fn floor_class(surface: SurfaceType, terrain_is_slide: bool) -> FloorClass {
    match surface {
        SurfaceType::NOT_SLIPPERY | SurfaceType::HARD_NOT_SLIPPERY | SurfaceType::SWITCH => {
            FloorClass::NotSlippery
        }
        SurfaceType::SLIPPERY
        | SurfaceType::NOISE_SLIPPERY
        | SurfaceType::HARD_SLIPPERY
        | SurfaceType::NO_CAM_COL_SLIPPERY => FloorClass::Slippery,
        SurfaceType::VERY_SLIPPERY
        | SurfaceType::ICE
        | SurfaceType::HARD_VERY_SLIPPERY
        | SurfaceType::NOISE_VERY_SLIPPERY_73
        | SurfaceType::NOISE_VERY_SLIPPERY_74
        | SurfaceType::NOISE_VERY_SLIPPERY
        | SurfaceType::NO_CAM_COL_VERY_SLIPPERY => FloorClass::VerySlippery,
        // El resto no dice nada de su rozamiento, así que decide el terreno del área.
        _ if terrain_is_slide => FloorClass::VerySlippery,
        _ => FloorClass::Default,
    }
}

/// Normal Y en o por debajo de la cual el suelo cuenta como **pendiente**.
///
/// Equivalente al `switch` de `mario_floor_is_slope`. Los comentarios de la referencia dan
/// el ángulo de cada umbral, y se conservan porque el número por sí solo no dice nada.
#[must_use]
pub fn slope_threshold(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 0.996_194_7, // ~cos(5°)
        FloorClass::Slippery => 0.984_807_7,     // ~cos(10°)
        FloorClass::Default => 0.965_925_8,      // ~cos(15°)
        FloorClass::NotSlippery => 0.939_692_6,  // ~cos(20°)
    }
}

/// Normal Y en o por debajo de la cual el suelo cuenta como **resbaladizo**.
///
/// Equivalente al `switch` de `mario_floor_is_slippery`. No son los mismos umbrales que los
/// de pendiente: un suelo puede ser pendiente sin resbalar. Con la clase por defecto hay
/// entre 15° y 38° de margen donde Mario anda por una cuesta sin deslizarse.
///
/// Un suelo nada resbaladizo devuelve `0.0`, así que **nunca** resbala: ni en vertical.
#[must_use]
pub fn slippery_threshold(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 0.984_807_7, // ~cos(10°)
        FloorClass::Slippery => 0.939_692_6,     // ~cos(20°)
        FloorClass::Default => 0.788_010_8,      // ~cos(38°)
        FloorClass::NotSlippery => 0.0,
    }
}

/// Normal Y por debajo de la cual un terreno de tobogán ya cuenta como pendiente.
///
/// `~cos(1°)`: en un tobogán basta una inclinación mínima. Se aplica antes que la tabla por
/// clase y la cortocircuita.
pub const SLIDE_TERRAIN_THRESHOLD: f32 = 0.999_847_7;

/// Si el suelo cuenta como pendiente.
///
/// Equivalente a `mario_floor_is_slope`. La comparación es `<=`, no `<`: un suelo
/// exactamente en el umbral **sí** es pendiente.
#[must_use]
pub fn floor_is_slope(class: FloorClass, normal_y: f32, terrain_is_slide: bool) -> bool {
    if terrain_is_slide && normal_y < SLIDE_TERRAIN_THRESHOLD {
        return true;
    }
    normal_y <= slope_threshold(class)
}

/// Si el suelo resbala.
///
/// Equivalente a `mario_floor_is_slippery`.
#[must_use]
pub fn floor_is_slippery(class: FloorClass, normal_y: f32, terrain_is_slide: bool) -> bool {
    if terrain_is_slide && normal_y < SLIDE_TERRAIN_THRESHOLD {
        return true;
    }
    normal_y <= slippery_threshold(class)
}

/// Si Mario mira cuesta abajo.
///
/// Equivalente a `mario_facing_downhill` con `turnYaw` a falso, que es como se llama
/// siempre. La referencia tiene una rama para `turnYaw` verdadero y anota ella misma que
/// nunca se usa; no se replica porque no hay forma de alcanzarla.
///
/// El margen es media vuelta a cada lado: mirando exactamente de through no cuenta.
#[must_use]
pub fn facing_downhill(floor_angle: i16, face_yaw: i16) -> bool {
    let d = floor_angle.wrapping_sub(face_yaw);
    d > -0x4000 && d < 0x4000
}

/// Aceleración que la pendiente añade, por clase de suelo.
///
/// Se multiplica por la inclinación del suelo. El hielo empuja tres veces más que la tierra;
/// un suelo nada resbaladizo no empuja nada.
#[must_use]
pub fn slope_accel(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 5.3,
        FloorClass::Slippery => 2.7,
        FloorClass::Default => 1.7,
        FloorClass::NotSlippery => 0.0,
    }
}

/// Factor por el que se multiplica la deceleración, por clase de suelo.
///
/// **Ordena las clases al revés que [`slope_accel`]**: lo que más acelera es lo que menos
/// frena. Por eso el hielo se siente como hielo y no solo como una cuesta más empinada.
#[must_use]
pub fn slope_decel_factor(class: FloorClass) -> f32 {
    match class {
        FloorClass::VerySlippery => 0.2,
        FloorClass::Slippery => 0.7,
        FloorClass::Default => 2.0,
        FloorClass::NotSlippery => 3.0,
    }
}

/// Tope de velocidad al caminar sobre suelo normal.
pub const WALK_MAX_TARGET_SPEED: f32 = 32.0;
/// Tope de velocidad al caminar sobre una superficie lenta.
pub const WALK_MAX_TARGET_SPEED_SLOW: f32 = 24.0;
/// Empujón de velocidad por frame al arrancar.
pub const WALK_ACCEL: f32 = 1.1;
/// Divisor que va apagando la aceleración conforme Mario coge velocidad.
pub const WALK_ACCEL_FALLOFF: f32 = 43.0;
/// Freno por frame al pasarse del objetivo, solo en suelo casi llano.
pub const WALK_OVERSPEED_DECEL: f32 = 1.0;
/// Normal Y mínima para que frenar por pasarse del objetivo se aplique.
pub const WALK_DECEL_MIN_NORMAL_Y: f32 = 0.95;
/// Tope absoluto de velocidad al caminar.
pub const WALK_SPEED_CAP: f32 = 48.0;
/// Giro máximo por frame al caminar.
pub const WALK_TURN_RATE: i32 = 0x800;
/// Desvío del stick a partir del cual cuenta como "hacia atrás". Unos 99°.
pub const ANALOG_HELD_BACK: i16 = 0x471C;
/// Velocidad mínima para frenar derrapando en vez de decelerar sin más.
pub const BRAKE_MIN_SPEED: f32 = 16.0;
/// Normal Y mínima para poder frenar derrapando. `~cos(80°)`.
pub const BRAKE_MIN_NORMAL_Y: f32 = 0.173_648_18;
/// Rozamiento al aterrizar con el stick puesto.
pub const LANDING_FRICTION: f32 = 0.98;
/// Coeficiente de deceleración que usan frenar y girarse.
pub const SLOPE_DECEL_COEF: f32 = 2.0;
/// Velocidad de arranque tras terminar de girarse.
pub const TURN_AROUND_EXIT_SPEED: f32 = 8.0;
/// Velocidad por debajo de la cual girarse pasa a su segunda mitad.
pub const TURN_AROUND_PART2_SPEED: f32 = 18.0;

/// Estado que el modelo de velocidad lee y escribe.
#[derive(Clone, Copy, Debug, Default)]
pub struct MoveState {
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Rumbo de la cara.
    pub face_yaw: i16,
    /// Velocidad de deslizamiento en X.
    pub slide_vel_x: f32,
    /// Velocidad de deslizamiento en Z.
    pub slide_vel_z: f32,
    /// Rumbo del deslizamiento.
    pub slide_yaw: i16,
    /// Velocidad resultante, que el paso de tierra consume.
    pub vel: (f32, f32, f32),
}

/// Lo que el suelo aporta al modelo de velocidad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorInfo {
    /// Clase de resbaladizo.
    pub class: FloorClass,
    /// Normal Y.
    pub normal_y: f32,
    /// Inclinación: módulo de las componentes X y Z de la normal.
    pub steepness: f32,
    /// Rumbo de máxima pendiente.
    pub angle: i16,
    /// Si el suelo es de los que frenan.
    pub is_slow: bool,
    /// Si el área es de tipo tobogán.
    pub terrain_is_slide: bool,
}

impl Default for FloorInfo {
    fn default() -> Self {
        Self {
            class: FloorClass::Default,
            normal_y: 1.0,
            steepness: 0.0,
            angle: 0,
            is_slow: false,
            terrain_is_slide: false,
        }
    }
}

/// Añade la aceleración de la pendiente y reparte la velocidad en componentes.
///
/// Equivalente a `apply_slope_accel`.
///
/// El signo lo decide hacia dónde mira Mario respecto a la cuesta: bajando suma, subiendo
/// resta. Y el empujón solo entra si el suelo cuenta como pendiente — en llano esta función
/// se limita a repartir la velocidad.
///
/// Deja la componente Y a cero: en el suelo la altura la resuelve el paso de tierra, no la
/// velocidad.
pub fn apply_slope_accel(st: &mut MoveState, floor: &FloorInfo) {
    if floor_is_slope(floor.class, floor.normal_y, floor.terrain_is_slide) {
        let accel = slope_accel(floor.class);
        if facing_downhill(floor.angle, st.face_yaw) {
            st.forward_vel += accel * floor.steepness;
        } else {
            st.forward_vel -= accel * floor.steepness;
        }
    }

    st.slide_yaw = st.face_yaw;
    st.slide_vel_x = st.forward_vel * sins(st.face_yaw);
    st.slide_vel_z = st.forward_vel * coss(st.face_yaw);

    st.vel = (st.slide_vel_x, 0.0, st.slide_vel_z);
}

/// Rozamiento al aterrizar. Devuelve si Mario se ha parado.
///
/// Equivalente a `apply_landing_accel`.
///
/// **El rozamiento no se aplica en pendiente.** Aterrizar en cuesta conserva la velocidad
/// entera, y eso es lo que permite encadenar saltos cuesta abajo.
pub fn apply_landing_accel(st: &mut MoveState, floor: &FloorInfo, friction: f32) -> bool {
    apply_slope_accel(st, floor);

    if !floor_is_slope(floor.class, floor.normal_y, floor.terrain_is_slide) {
        st.forward_vel *= friction;

        // El corte se compara al CUADRADO, así que atrapa por igual ir hacia adelante muy
        // despacio y hacia atrás muy despacio, sin tener que mirar el signo.
        if st.forward_vel * st.forward_vel < 1.0 {
            set_forward_vel(st, 0.0);
            return true;
        }
    }

    false
}

/// Deceleración escalada por la clase del suelo. Devuelve si Mario se ha parado.
///
/// Equivalente a `apply_slope_decel`. La aceleración de la pendiente se aplica **después**
/// de frenar, así que una cuesta abajo puede devolver parte de lo que el freno quitó.
pub fn apply_slope_decel(st: &mut MoveState, floor: &FloorInfo, decel_coef: f32) -> bool {
    let decel = decel_coef * slope_decel_factor(floor.class);

    st.forward_vel = approach_f32(st.forward_vel, 0.0, decel, decel);
    let stopped = st.forward_vel == 0.0;

    apply_slope_accel(st, floor);
    stopped
}

/// Deceleración lisa, sin mirar el suelo. Devuelve si Mario se ha parado.
///
/// Equivalente a `update_decelerating_speed`. A diferencia de [`apply_slope_decel`], no pasa
/// por la aceleración de la pendiente: frena igual cuesta abajo.
pub fn update_decelerating_speed(st: &mut MoveState) -> bool {
    st.forward_vel = approach_f32(st.forward_vel, 0.0, 1.0, 1.0);
    let stopped = st.forward_vel == 0.0;

    set_forward_vel(st, st.forward_vel);
    stopped
}

/// Reparte una velocidad hacia adelante en sus componentes horizontales.
///
/// Equivalente a `mario_set_forward_vel`.
///
/// # La componente vertical NO se toca
///
/// Solo escribe X y Z. Ponía también la Y a cero, y eso **congelaba a Mario en el aire**:
/// los retrocesos aéreos fijan su velocidad cada frame, así que la gravedad se borraba antes
/// de poder acumularse y Mario no bajaba nunca.
///
/// Quien quiera anular la caída lo hace aparte — [`apply_slope_accel`] sí pone la Y a cero,
/// porque en el suelo la altura la resuelve el paso de tierra.
pub fn set_forward_vel(st: &mut MoveState, vel: f32) {
    st.forward_vel = vel;
    st.slide_vel_x = sins(st.face_yaw) * vel;
    st.slide_vel_z = coss(st.face_yaw) * vel;
    st.vel = (st.slide_vel_x, st.vel.1, st.slide_vel_z);
}

/// Modelo de velocidad al caminar.
///
/// Equivalente a `update_walking_speed`. Es el corazón de andar, y tiene tres detalles que
/// no se adivinan:
///
/// 1. **La aceleración se apaga sola.** No es constante: vale `1.1 - v/43`, así que decrece
///    con la velocidad y llega a cero cerca de 48. Mario se acerca a su tope por una curva,
///    no por una rampa, y por eso los últimos puntos de velocidad cuestan tanto.
///
/// 2. **Pasarse del objetivo solo frena en suelo casi llano** (normal Y ≥ 0.95). En cuesta
///    no hay freno: es lo que deja conservar velocidad alta bajando una pendiente.
///
/// 3. **Girar tiene tope**, `0x800` por frame. Mario no apunta al instante adonde pide el
///    stick; describe una curva. Sin este tope los cambios de dirección son inmediatos y el
///    personaje se siente completamente distinto.
///
/// La arena movediza aún no está: le falta la profundidad acumulada, que no vive aquí.
pub fn update_walking_speed(
    st: &mut MoveState,
    floor: &FloorInfo,
    intended_mag: f32,
    intended_yaw: i16,
) {
    let max_target = if floor.is_slow {
        WALK_MAX_TARGET_SPEED_SLOW
    } else {
        WALK_MAX_TARGET_SPEED
    };
    let target = if intended_mag < max_target {
        intended_mag
    } else {
        max_target
    };

    if st.forward_vel <= 0.0 {
        // Parado o yendo hacia atrás: empujón entero, sin descuento.
        st.forward_vel += WALK_ACCEL;
    } else if st.forward_vel <= target {
        st.forward_vel += WALK_ACCEL - st.forward_vel / WALK_ACCEL_FALLOFF;
    } else if floor.normal_y >= WALK_DECEL_MIN_NORMAL_Y {
        st.forward_vel -= WALK_OVERSPEED_DECEL;
    }

    if st.forward_vel > WALK_SPEED_CAP {
        st.forward_vel = WALK_SPEED_CAP;
    }

    // El giro se expresa como "cuánto queda por girar, acercado a cero", no como "gira hacia
    // el objetivo". Da lo mismo salvo en el envolvimiento, y ahí importa: la resta en `i16`
    // toma el camino corto, así que girar de 350° a 10° cruza el cero en vez de dar la
    // vuelta larga.
    let delta = intended_yaw.wrapping_sub(st.face_yaw);
    let restante = approach_s32(i32::from(delta), 0, WALK_TURN_RATE, WALK_TURN_RATE);
    st.face_yaw = intended_yaw.wrapping_sub(restante as i16);

    apply_slope_accel(st, floor);
}

/// Acerca un entero a un objetivo sin pasarse.
///
/// Equivalente a `approach_s32` (`engine/math_util.c:657`).
#[must_use]
pub fn approach_s32(current: i32, target: i32, inc: i32, dec: i32) -> i32 {
    if current < target {
        let v = current + inc;
        if v > target {
            target
        } else {
            v
        }
    } else {
        let v = current - dec;
        if v < target {
            target
        } else {
            v
        }
    }
}

/// Si el stick pide ir hacia atrás.
///
/// Equivalente a `analog_stick_held_back`. El umbral son unos 99°, no 90: hay una franja
/// donde el stick apunta hacia atrás de largo y aún cuenta como girar, no como darse la
/// vuelta.
#[must_use]
pub fn analog_stick_held_back(intended_yaw: i16, face_yaw: i16) -> bool {
    let d = intended_yaw.wrapping_sub(face_yaw);
    !(-ANALOG_HELD_BACK..=ANALOG_HELD_BACK).contains(&d)
}

/// Si toca empezar a deslizarse.
///
/// Equivalente a `should_begin_sliding`. Hace falta estar sobre una superficie deslizante
/// **y** además una de tres: que el nivel sea de tobogán, que Mario vaya hacia atrás, o que
/// mire cuesta abajo. Estar sobre hielo mirando cuesta arriba y quieto no basta.
#[must_use]
pub fn should_begin_sliding(
    input: u16,
    forward_vel: f32,
    floor_angle: i16,
    face_yaw: i16,
    terrain_is_slide: bool,
) -> bool {
    if input & super::stationary::input_flags::ABOVE_SLIDE == 0 {
        return false;
    }

    let moving_backward = forward_vel <= -1.0;
    terrain_is_slide || moving_backward || facing_downhill(floor_angle, face_yaw)
}

/// Cuál de las dos formas de frenar toca.
///
/// Equivalente a `begin_braking_action` en su parte de decisión. Derrapar pide ir rápido
/// **y** un suelo que no sea casi vertical; si no, se decelera sin más.
///
/// La rama de quedarse apoyado contra la pared va aparte: depende del estado de la acción,
/// no de la velocidad.
#[must_use]
pub fn braking_action(forward_vel: f32, floor_normal_y: f32) -> u32 {
    if forward_vel >= BRAKE_MIN_SPEED && floor_normal_y >= BRAKE_MIN_NORMAL_Y {
        ids::BRAKING
    } else {
        ids::DECELERATING
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn llano() -> FloorInfo {
        FloorInfo::default()
    }

    /// Una cuesta con la inclinación y el rumbo dados.
    fn cuesta(class: FloorClass, normal_y: f32, angle: i16) -> FloorInfo {
        FloorInfo {
            class,
            normal_y,
            // Para una normal unitaria, la inclinación es el cateto que falta.
            steepness: libm::sqrtf(1.0 - normal_y * normal_y),
            angle,
            is_slow: false,
            terrain_is_slide: false,
        }
    }

    /// **Acelerar y frenar ordenan las clases al revés.**
    ///
    /// Lo que más acelera es lo que menos frena. Si alguien reordenara una de las dos tablas
    /// para "que hagan juego", el hielo dejaría de sentirse como hielo.
    #[test]
    fn acelerar_y_frenar_ordenan_las_clases_al_reves() {
        let clases = [
            FloorClass::VerySlippery,
            FloorClass::Slippery,
            FloorClass::Default,
            FloorClass::NotSlippery,
        ];

        for par in clases.windows(2) {
            assert!(
                slope_accel(par[0]) > slope_accel(par[1]),
                "acelerar debería decrecer: {:?} vs {:?}",
                par[0],
                par[1]
            );
            assert!(
                slope_decel_factor(par[0]) < slope_decel_factor(par[1]),
                "frenar debería crecer: {:?} vs {:?}",
                par[0],
                par[1]
            );
        }
    }

    /// **La aceleración al caminar se apaga sola.**
    ///
    /// No es constante: decrece con la velocidad. Cada empujón es menor que el anterior, y
    /// por eso los últimos puntos de velocidad cuestan mucho más que los primeros.
    #[test]
    fn la_aceleracion_al_caminar_decrece_con_la_velocidad() {
        let paso = |v: f32| {
            let mut st = MoveState {
                forward_vel: v,
                ..MoveState::default()
            };
            update_walking_speed(&mut st, &llano(), 32.0, 0);
            st.forward_vel - v
        };

        let lento = paso(1.0);
        let medio = paso(15.0);
        let rapido = paso(30.0);

        assert!(
            lento > medio && medio > rapido,
            "los empujones deberían decrecer: {lento} / {medio} / {rapido}"
        );
        assert!(
            rapido > 0.0,
            "pero seguir siendo positivos por debajo del tope"
        );
    }

    /// El primer empujón desde parado es el entero, sin descuento.
    #[test]
    fn arrancar_desde_parado_da_el_empujon_entero() {
        let mut st = MoveState::default();
        update_walking_speed(&mut st, &llano(), 32.0, 0);
        assert_eq!(st.forward_vel, WALK_ACCEL);
    }

    /// **Pasarse del objetivo solo frena en suelo casi llano.**
    ///
    /// En cuesta no hay freno, y eso es lo que deja conservar velocidad alta bajando.
    #[test]
    fn pasarse_del_objetivo_solo_frena_en_llano() {
        let rapido = 40.0;

        let mut en_llano = MoveState {
            forward_vel: rapido,
            ..MoveState::default()
        };
        update_walking_speed(&mut en_llano, &llano(), 10.0, 0);
        assert!(
            en_llano.forward_vel < rapido,
            "en llano debería frenar, quedó {}",
            en_llano.forward_vel
        );

        // Cuesta abajo justo por debajo del umbral de 0.95, mirando cuesta arriba para que
        // la aceleración de la pendiente no enmascare el resultado.
        let cuesta = cuesta(FloorClass::Default, 0.94, i16::MIN);
        let mut en_cuesta = MoveState {
            forward_vel: rapido,
            ..MoveState::default()
        };
        update_walking_speed(&mut en_cuesta, &cuesta, 10.0, 0);
        assert!(
            en_cuesta.forward_vel >= rapido - 1.0,
            "en cuesta no debería aplicarse el freno de 1.0"
        );
    }

    /// **Caminar por sí solo no llega al tope de 48.**
    ///
    /// El objetivo se recorta a 32 pase lo que pase con el stick, así que la aceleración se
    /// apaga ahí. Los 48 son el techo de lo que una pendiente puede regalar encima, no algo
    /// que se alcance corriendo en llano.
    #[test]
    fn caminar_en_llano_no_llega_al_tope_absoluto() {
        let mut st = MoveState::default();
        // Muchos frames con el stick a fondo y objetivo pedido por encima del recorte.
        for _ in 0..200 {
            update_walking_speed(&mut st, &llano(), 100.0, 0);
        }

        assert!(
            st.forward_vel <= WALK_MAX_TARGET_SPEED + 1.0,
            "en llano debería estancarse cerca de 32, quedó {}",
            st.forward_vel
        );
        assert!(st.forward_vel < WALK_SPEED_CAP);
    }

    /// El tope absoluto sí actúa cuando la pendiente empuja por encima de él.
    #[test]
    fn el_tope_absoluto_recorta_lo_que_regala_la_pendiente() {
        // Hielo empinado cuesta abajo: el empuje por frame es grande.
        let hielo = cuesta(FloorClass::VerySlippery, 0.5, 0);
        let mut st = MoveState {
            forward_vel: 40.0,
            ..MoveState::default()
        };

        for _ in 0..20 {
            update_walking_speed(&mut st, &hielo, 32.0, 0);
        }

        // El recorte va antes que la aceleración de la pendiente, así que el valor final
        // puede pasarse; lo que importa es que el recorte actúa y no se dispara sin freno.
        assert!(
            st.forward_vel < 60.0,
            "el recorte debería contener la pendiente, quedó {}",
            st.forward_vel
        );
    }

    /// **Girar tiene tope y toma el camino corto.**
    ///
    /// Media vuelta no se hace en un frame, y girar de 350° a 10° cruza el cero en vez de
    /// dar la vuelta larga.
    #[test]
    fn girar_tiene_tope_y_toma_el_camino_corto() {
        let mut st = MoveState {
            forward_vel: 10.0,
            face_yaw: -0x0400, // Poco antes de la vuelta completa.
            ..MoveState::default()
        };
        update_walking_speed(&mut st, &llano(), 32.0, 0x0400);

        // Le faltaba 0x800 exactos, que es justo el tope de un frame.
        assert_eq!(st.face_yaw, 0x0400, "debería llegar cruzando el cero");

        // Y media vuelta no cabe en un frame.
        let mut medio = MoveState {
            forward_vel: 10.0,
            face_yaw: 0,
            ..MoveState::default()
        };
        update_walking_speed(&mut medio, &llano(), 32.0, 0x4000);
        assert_eq!(medio.face_yaw, WALK_TURN_RATE as i16);
    }

    /// La pendiente acelera bajando y frena subiendo.
    #[test]
    fn la_pendiente_acelera_bajando_y_frena_subiendo() {
        let cuesta = cuesta(FloorClass::Default, 0.8, 0);

        let mut bajando = MoveState {
            forward_vel: 10.0,
            face_yaw: 0, // Mismo rumbo que la pendiente.
            ..MoveState::default()
        };
        apply_slope_accel(&mut bajando, &cuesta);

        let mut subiendo = MoveState {
            forward_vel: 10.0,
            face_yaw: i16::MIN, // Rumbo opuesto.
            ..MoveState::default()
        };
        apply_slope_accel(&mut subiendo, &cuesta);

        assert!(bajando.forward_vel > 10.0, "bajando debería acelerar");
        assert!(subiendo.forward_vel < 10.0, "subiendo debería frenar");
    }

    /// **El rozamiento al aterrizar no se aplica en pendiente.**
    ///
    /// Aterrizar en cuesta conserva la velocidad entera, y eso es lo que permite encadenar
    /// saltos cuesta abajo sin perder impulso.
    #[test]
    fn aterrizar_en_pendiente_no_aplica_rozamiento() {
        let mut en_llano = MoveState {
            forward_vel: 20.0,
            ..MoveState::default()
        };
        apply_landing_accel(&mut en_llano, &llano(), LANDING_FRICTION);
        assert!(en_llano.forward_vel < 20.0, "en llano sí roza");

        // En pendiente hay que aislar el rozamiento del empuje de la cuesta, porque los dos
        // mueven la velocidad. Se corre lo mismo dos veces cambiando solo el rozamiento: si
        // no se aplica, las dos salidas son idénticas.
        //
        // (Un primer intento usó una cuesta perpendicular creyendo que no empujaría. Sí
        // empuja: a exactamente 0x4000 la comprobación de cuesta abajo es falsa y entra la
        // rama de subir, que frena.)
        let bajada = cuesta(FloorClass::Default, 0.9, 0);
        let correr = |friccion: f32| {
            let mut st = MoveState {
                forward_vel: 20.0,
                face_yaw: 0,
                ..MoveState::default()
            };
            apply_landing_accel(&mut st, &bajada, friccion);
            st.forward_vel
        };

        assert_eq!(
            correr(LANDING_FRICTION),
            correr(1.0),
            "en pendiente el rozamiento no debería cambiar nada"
        );
    }

    /// **Fijar la velocidad hacia adelante no toca la vertical.**
    ///
    /// Ponía la Y a cero, y eso congelaba a Mario en el aire durante los retrocesos: fijan
    /// su velocidad cada frame, así que la gravedad se borraba antes de acumularse y no
    /// bajaba nunca. Los tests no lo veían porque ninguno hacía retroceder a Mario.
    #[test]
    fn fijar_la_velocidad_no_toca_la_vertical() {
        let mut st = MoveState {
            vel: (0.0, -25.0, 0.0),
            ..MoveState::default()
        };
        set_forward_vel(&mut st, 16.0);

        assert_eq!(st.vel.1, -25.0, "la caída debería seguir intacta");
    }

    /// En cambio la aceleración de la pendiente SÍ anula la vertical.
    ///
    /// En el suelo la altura la resuelve el paso de tierra, no la velocidad. Las dos
    /// funciones se parecen y hacen cosas distintas con la Y a propósito.
    #[test]
    fn la_pendiente_si_anula_la_vertical() {
        let mut st = MoveState {
            vel: (0.0, -25.0, 0.0),
            forward_vel: 10.0,
            ..MoveState::default()
        };
        apply_slope_accel(&mut st, &llano());

        assert_eq!(st.vel.1, 0.0);
    }

    /// El corte de parada mira el cuadrado, así que atrapa los dos sentidos.
    #[test]
    fn el_corte_de_parada_atrapa_los_dos_sentidos() {
        for v in [0.5_f32, -0.5] {
            let mut st = MoveState {
                forward_vel: v,
                ..MoveState::default()
            };
            let parado = apply_landing_accel(&mut st, &llano(), LANDING_FRICTION);
            assert!(parado, "debería parar yendo a {v}");
            assert_eq!(st.forward_vel, 0.0);
        }
    }

    /// Pendiente y resbaladizo son cosas distintas, con umbrales distintos.
    ///
    /// Con la clase por defecto hay una franja ancha donde el suelo es cuesta pero no
    /// resbala: es donde Mario puede subir una rampa andando en vez de escurrirse.
    #[test]
    fn pendiente_y_resbaladizo_no_son_lo_mismo() {
        let en_medio = 0.9; // Entre cos(15°) y cos(38°).

        assert!(
            floor_is_slope(FloorClass::Default, en_medio, false),
            "debería contar como pendiente"
        );
        assert!(
            !floor_is_slippery(FloorClass::Default, en_medio, false),
            "pero no como resbaladizo"
        );
    }

    /// Un suelo nada resbaladizo no resbala por empinado que sea.
    ///
    /// Su umbral es cero, así que ningún suelo real —que siempre tiene normal Y positiva—
    /// llega a resbalar. El caso límite exacto de normal Y cero sí devuelve verdadero,
    /// porque la comparación es `<=`; pero eso no es un suelo, es una pared.
    #[test]
    fn el_suelo_nada_resbaladizo_nunca_resbala() {
        for normal_y in [1.0_f32, 0.5, 0.3, 0.05] {
            assert!(
                !floor_is_slippery(FloorClass::NotSlippery, normal_y, false),
                "no debería resbalar con normal Y {normal_y}"
            );
        }
    }

    /// En un tobogán basta una inclinación mínima.
    #[test]
    fn en_un_tobogan_basta_una_inclinacion_minima() {
        let casi_llano = 0.999;

        assert!(
            !floor_is_slope(FloorClass::Default, casi_llano, false),
            "fuera del tobogán eso es llano"
        );
        assert!(
            floor_is_slope(FloorClass::Default, casi_llano, true),
            "dentro del tobogán ya es pendiente"
        );
    }

    /// El umbral de pendiente es inclusivo.
    #[test]
    fn el_umbral_de_pendiente_es_inclusivo() {
        let justo = slope_threshold(FloorClass::Default);
        assert!(floor_is_slope(FloorClass::Default, justo, false));
        assert!(!floor_is_slope(FloorClass::Default, justo + 0.001, false));
    }

    /// El umbral del stick hacia atrás son unos 99°, no 90.
    ///
    /// Hay una franja donde el stick apunta hacia atrás de largo y todavía cuenta como
    /// girar. Redondearlo a 90° haría que Mario se diera la vuelta antes de tiempo.
    #[test]
    fn el_stick_hacia_atras_pasa_de_noventa_grados() {
        const { assert!(ANALOG_HELD_BACK > 0x4000, "el umbral supera los 90°") };

        assert!(!analog_stick_held_back(0x4000, 0), "90° todavía es girar");
        assert!(
            analog_stick_held_back(0x4800, 0),
            "pasado el umbral, es darse la vuelta"
        );
        assert!(analog_stick_held_back(-0x4800, 0), "y simétrico");
    }

    /// Deslizarse pide superficie deslizante Y una razón más.
    #[test]
    fn deslizarse_pide_algo_mas_que_la_superficie() {
        use super::super::stationary::input_flags::ABOVE_SLIDE;

        // Sobre superficie deslizante, quieto y mirando cuesta arriba: no basta.
        assert!(
            !should_begin_sliding(ABOVE_SLIDE, 0.0, i16::MIN, 0, false),
            "mirando cuesta arriba y quieto no debería deslizarse"
        );

        // Mirando cuesta abajo sí.
        assert!(should_begin_sliding(ABOVE_SLIDE, 0.0, 0, 0, false));
        // Yendo hacia atrás también.
        assert!(should_begin_sliding(ABOVE_SLIDE, -2.0, i16::MIN, 0, false));
        // Y en un nivel de tobogán, siempre.
        assert!(should_begin_sliding(ABOVE_SLIDE, 0.0, i16::MIN, 0, true));

        // Sin la superficie, nada de lo anterior cuenta.
        assert!(!should_begin_sliding(0, -2.0, 0, 0, true));
    }

    /// Derrapar pide velocidad y un suelo que no sea casi vertical.
    #[test]
    fn derrapar_pide_velocidad_y_suelo() {
        use super::ids::{BRAKING, DECELERATING};

        assert_eq!(braking_action(20.0, 1.0), BRAKING);
        assert_eq!(braking_action(15.0, 1.0), DECELERATING, "demasiado lento");
        assert_eq!(
            braking_action(20.0, 0.1),
            DECELERATING,
            "suelo demasiado empinado"
        );
    }

    /// **El salto triple exige velocidad.**
    ///
    /// Parado sale un salto simple. Es la razón de que haya que coger carrerilla para
    /// encadenarlo, y de que dando saltos en el sitio nunca salga.
    #[test]
    fn el_salto_triple_exige_velocidad() {
        use super::super::jumps::ids::{JUMP, TRIPLE_JUMP};

        assert_eq!(triple_jump_action(25.0, false), TRIPLE_JUMP);
        assert_eq!(triple_jump_action(0.0, false), JUMP, "parado no hay triple");
        assert_eq!(
            triple_jump_action(TRIPLE_JUMP_MIN_SPEED, false),
            JUMP,
            "el umbral es estricto: justo a 20 todavía no"
        );
        assert_eq!(
            triple_jump_action(0.0, true),
            ids::FLYING_TRIPLE_JUMP,
            "con gorra alada la velocidad da igual"
        );
    }

    /// **La cadena de saltos se corta en el triple y en la voltereta.**
    ///
    /// Su margen para encadenar es cero, y ahí termina. Los demás conceden cinco frames.
    #[test]
    fn la_cadena_de_saltos_se_corta_en_el_triple() {
        let margen = |id: u32| {
            landing_action(id)
                .expect("está en la tabla")
                .0
                .double_jump_timer
        };

        assert_eq!(margen(ids::TRIPLE_JUMP_LAND), 0);
        assert_eq!(margen(ids::BACKFLIP_LAND), 0);

        assert_eq!(margen(ids::JUMP_LAND), 5);
        assert_eq!(margen(ids::DOUBLE_JUMP_LAND), 5);
    }

    /// Solo el aterrizaje del salto doble resuelve A por velocidad.
    #[test]
    fn solo_el_salto_doble_resuelve_a_por_velocidad() {
        for (la, a_press) in LANDING_ACTIONS {
            let esperado = if la.id == ids::DOUBLE_JUMP_LAND {
                APress::Triple
            } else {
                APress::Jumping
            };
            assert_eq!(a_press, esperado, "en {:#010x}", la.id);
        }
    }

    /// El aterrizaje del salto largo dura seis frames; el resto, cuatro.
    #[test]
    fn el_salto_largo_aterriza_mas_lento() {
        for (la, _) in LANDING_ACTIONS {
            let esperado = if la.id == ids::LONG_JUMP_LAND { 6 } else { 4 };
            assert_eq!(la.num_frames, esperado, "en {:#010x}", la.id);
        }
    }

    /// El aterrizaje dura exactamente los frames que dice su tabla.
    ///
    /// El temporizador sube dentro de la comprobación, así que un aterrizaje de cuatro
    /// frames cancela en el cuarto, no en el tercero ni en el quinto.
    #[test]
    fn el_aterrizaje_dura_los_frames_de_su_tabla() {
        let (la, ap) = landing_action(ids::JUMP_LAND).expect("está en la tabla");
        let mut timer = 0_u16;

        for frame in 1..la.num_frames {
            let salida =
                common_landing_cancels(la, *ap, &LandingContext::default(), &llano(), &mut timer);
            assert_eq!(salida, None, "no debería cancelar en el frame {frame}");
        }

        let salida =
            common_landing_cancels(la, *ap, &LandingContext::default(), &llano(), &mut timer);
        assert_eq!(
            salida,
            Some(la.end),
            "debería cancelar justo en el frame {}",
            la.num_frames
        );
    }

    /// **El suelo empinado gana a todo lo demás en el aterrizaje.**
    ///
    /// Se comprueba antes que el temporizador y que los botones, igual que en la cadena de
    /// reposo.
    #[test]
    fn el_suelo_empinado_gana_en_el_aterrizaje() {
        use super::super::stationary::input_flags::A_PRESSED;

        let (la, ap) = landing_action(ids::JUMP_LAND).expect("está en la tabla");
        let empinado = FloorInfo {
            normal_y: 0.1,
            ..FloorInfo::default()
        };
        let mut timer = 0_u16;

        assert_eq!(
            common_landing_cancels(
                la,
                *ap,
                &LandingContext {
                    input: A_PRESSED,
                    ..LandingContext::default()
                },
                &empinado,
                &mut timer
            ),
            Some(la.very_steep),
            "en pendiente muy empinada sale despedido aunque pulse A"
        );
    }

    /// Los tres casos de velocidad al aterrizar no son intercambiables.
    #[test]
    fn el_aterrizaje_tiene_tres_modelos_de_velocidad() {
        use super::super::stationary::input_flags::NONZERO_ANALOG;

        let con_stick = {
            let mut st = MoveState {
                forward_vel: 20.0,
                ..MoveState::default()
            };
            common_landing_speed(&mut st, &llano(), NONZERO_ANALOG);
            st.forward_vel
        };
        let sin_stick_rapido = {
            let mut st = MoveState {
                forward_vel: 20.0,
                ..MoveState::default()
            };
            common_landing_speed(&mut st, &llano(), 0);
            st.forward_vel
        };
        let sin_stick_lento = {
            let mut st = MoveState {
                forward_vel: 5.0,
                ..MoveState::default()
            };
            common_landing_speed(&mut st, &llano(), 0);
            st.forward_vel
        };

        assert!(
            sin_stick_rapido < con_stick,
            "sin stick y rápido debería frenar más que con stick: {sin_stick_rapido} vs {con_stick}"
        );
        assert_eq!(
            sin_stick_lento, 5.0,
            "sin stick y lento no toca la velocidad horizontal"
        );
    }

    /// El terreno de tobogán arrastra a las superficies que no opinan.
    #[test]
    fn el_terreno_de_tobogan_arrastra_a_las_superficies_neutras() {
        assert_eq!(
            floor_class(SurfaceType::DEFAULT, true),
            FloorClass::VerySlippery
        );
        assert_eq!(
            floor_class(SurfaceType::DEFAULT, false),
            FloorClass::Default
        );
        // Pero una superficie que sí opina gana al terreno.
        assert_eq!(
            floor_class(SurfaceType::NOT_SLIPPERY, true),
            FloorClass::NotSlippery
        );
    }

    /// **Solo una de las dos deceleraciones mira la clase del suelo.**
    ///
    /// La de pendiente frena distinto en hielo que en tierra; la lisa quita 1.0 por frame
    /// pase lo que pase. Confundirlas haría que frenar en hielo se sintiera igual que en
    /// tierra, que es justo lo que el juego no hace.
    #[test]
    fn solo_una_de_las_dos_decelaciones_mira_la_clase_del_suelo() {
        let frenar_con_clase = |class: FloorClass| {
            let suelo = FloorInfo {
                class,
                ..FloorInfo::default()
            };
            let mut st = MoveState {
                forward_vel: 10.0,
                ..MoveState::default()
            };
            apply_slope_decel(&mut st, &suelo, SLOPE_DECEL_COEF);
            st.forward_vel
        };

        assert!(
            frenar_con_clase(FloorClass::VerySlippery) > frenar_con_clase(FloorClass::Default),
            "en hielo debería frenar menos"
        );

        // La lisa no acepta siquiera un suelo: no puede depender de él.
        let mut lisa = MoveState {
            forward_vel: 10.0,
            ..MoveState::default()
        };
        update_decelerating_speed(&mut lisa);
        assert_eq!(lisa.forward_vel, 9.0, "la lisa quita 1.0 exacto");
    }
}
