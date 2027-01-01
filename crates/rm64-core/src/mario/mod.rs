//! Estado de Mario, máquina de acciones y física del jugador.
//!
//! Reimplementación determinista en `no_std` de `mario.c` y `mario_step.c` de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod air;
pub mod airborne;
pub mod animation;
pub mod caps;
pub mod climbing;
pub mod cutscene;
pub mod death;
pub mod full_actions;
pub mod health;
pub mod holding;
pub mod interaction;
pub mod jumps;
pub mod knockback;
pub mod moving;
pub mod particulas;
pub mod physics;
pub mod requests;
pub mod sliding;
pub mod stationary;
pub mod step;
pub mod water;

use crate::collision::{SpatialCollisionGrid, SurfaceRef};
use crate::level::menu;
use crate::level::spawn::{self, ids as spawn_ids};
use crate::objects;
use crate::{buttons, ControllerState};
use rm64_assets::warps::SpawnPointData;
use rm64_math::{atan2s, coss, sins, Angle, Vec3f};

use self::step::StepState;

/// Cuántas veces puede cambiar de acción Mario dentro de un mismo frame.
///
/// La referencia no tiene límite: da vueltas hasta que una acción no cancela. El valor es
/// un cortafuegos, no una regla del juego — está lo bastante alto como para no recortar
/// ninguna cadena real (las más largas encadenan dos o tres cambios) y lo bastante bajo
/// como para que un ciclo entre dos acciones no cuelgue el frame.
const MAX_ACTION_SHIFTS_PER_FRAME: u8 = 8;

/// Definiciones de constantes de acciones de Mario.
pub mod actions {
    /// Acción no inicializada.
    pub const ACT_UNINITIALIZED: u32 = 0x0000_0000;

    /// Mascara de grupo de acción.
    pub const ACT_GROUP_MASK: u32 = 0x0000_01C0;
    /// Grupo: Estacionario (Suelo).
    pub const ACT_GROUP_STATIONARY: u32 = 0 << 6;
    /// Grupo: En movimiento (Suelo).
    pub const ACT_GROUP_MOVING: u32 = 1 << 6;
    /// Grupo: En el aire.
    pub const ACT_GROUP_AIRBORNE: u32 = 2 << 6;
    /// Grupo: Sumergido (Agua).
    pub const ACT_GROUP_SUBMERGED: u32 = 3 << 6;
    /// Grupo: Escena / Cinemática.
    pub const ACT_GROUP_CUTSCENE: u32 = 4 << 6;
    /// Grupo: Automático (mástiles, cornisas, rejillas, cañón, tornado).
    pub const ACT_GROUP_AUTOMATIC: u32 = 5 << 6;
    /// Grupo: Objetos y ataques en suelo (`ACT_PUNCHING`, recoger/lanzar, cola de Bowser).
    pub const ACT_GROUP_OBJECT: u32 = 6 << 6;

    /// Flag: Acción estacionaria.
    pub const ACT_FLAG_STATIONARY: u32 = 1 << 9;
    /// Flag: Acción en movimiento.
    pub const ACT_FLAG_MOVING: u32 = 1 << 10;
    /// Flag: Acción aérea.
    pub const ACT_FLAG_AIR: u32 = 1 << 11;
    /// Flag: Acción intangible (`0x0000_1000`, `include/sm64.h:152`: escenas de puerta, salida y muerte).
    pub const ACT_FLAG_INTANGIBLE: u32 = 1 << 12;
    /// Flag: Acción de ataque.
    pub const ACT_FLAG_ATTACKING: u32 = 1 << 23;
    /// Flag: Permite entrar en vista libre en primera persona con `C-Up` (`0x0400_0000`, `include/sm64.h:166`).
    pub const ACT_FLAG_ALLOW_FIRST_PERSON: u32 = 1 << 26;
    /// Buceando: conserva el cabeceo al zambullirse.
    pub const ACT_FLAG_DIVING: u32 = 1 << 19;

    // -----------------------------------------------------------------------
    // Acciones estacionarias.
    //
    // Se RE-EXPORTAN desde `stationary::ids` por el mismo motivo que las aéreas: aquí
    // había copias propias y `ACT_START_CROUCHING` y `ACT_CROUCHING` estaban
    // INTERCAMBIADAS (`8220` es agachado, `8221` es empezar a agacharse).
    //
    // El efecto: pulsar Z metía a Mario directamente en agachado y se saltaba la
    // animación de agacharse. Los tests no lo veían porque ninguno pulsaba Z.
    // -----------------------------------------------------------------------
    pub use super::stationary::ids::{
        BRAKING_STOP as ACT_BRAKING_STOP, CROUCHING as ACT_CROUCHING, IDLE as ACT_IDLE,
        JUMP_LAND_STOP as ACT_JUMP_LAND_STOP, START_CROUCHING as ACT_START_CROUCHING,
        STOP_CROUCHING as ACT_STOP_CROUCHING, WALKING as ACT_WALKING,
    };

    // Acciones de movimiento, re-exportadas desde `moving::ids` por lo mismo de siempre.
    pub use super::moving::ids::{
        BRAKING as ACT_BRAKING, CROUCH_SLIDE as ACT_CROUCH_SLIDE, DECELERATING as ACT_DECELERATING,
        FINISH_TURNING_AROUND as ACT_FINISH_TURNING_AROUND, JUMP_LAND as ACT_JUMP_LAND,
        MOVE_PUNCHING as ACT_MOVE_PUNCHING, TURNING_AROUND as ACT_TURNING_AROUND,
    };

    // -----------------------------------------------------------------------
    // Acciones aéreas.
    //
    // Se RE-EXPORTAN desde `jumps::ids`, que es la fuente única. Este módulo llegó a
    // tener sus propias copias y CUATRO estaban mal: `TRIPLE_JUMP`, `BACKFLIP`,
    // `SIDE_FLIP` y `DIVE`.
    //
    // No eran erratas inocuas. Las tres primeras llevaban `0x03` donde la referencia
    // pone `0x01`, y ese bit de más es CONTROL_JUMP_HEIGHT: con esos valores, soltar A
    // habría acortado un triple salto y una voltereta hacia atrás, que es exactamente
    // lo que el original NO hace.
    //
    // Dos listas de las mismas constantes es una invitación a que diverjan en silencio,
    // así que ahora solo hay una.
    // -----------------------------------------------------------------------
    pub use super::jumps::ids::{
        BACKFLIP as ACT_BACKFLIP, DIVE as ACT_DIVE, DOUBLE_JUMP as ACT_DOUBLE_JUMP,
        FREEFALL as ACT_FREEFALL, GROUND_POUND as ACT_GROUND_POUND, JUMP as ACT_JUMP,
        SIDE_FLIP as ACT_SIDE_FLIP, TRIPLE_JUMP as ACT_TRIPLE_JUMP,
        WALL_KICK_AIR as ACT_WALL_KICK_AIR,
    };

    /// Salto largo. `include/sm64.h:263`.
    pub const ACT_LONG_JUMP: u32 = 0x0300_0888;

    /// Vuelo con la gorra alada. `include/sm64.h:271`.
    ///
    /// Es la única acción aérea que **no** pasa por la gravedad: la referencia guarda esa
    /// llamada con `action != ACT_FLYING`.
    pub const ACT_FLYING: u32 = 0x1088_0899;

    // -----------------------------------------------------------------------
    // Acciones acuáticas.
    //
    // Se RE-EXPORTAN desde `water::ids`. Aquí había copias propias y las TRES estaban
    // inventadas: `ACT_WATER_IDLE` decía `0x380000C1` cuando la referencia pone
    // `0x380022C0`, y lo mismo con las otras dos.
    //
    // Nadie lo notó porque lo único que se miraba de ellas era el grupo de acción, que
    // sale de los bits 6-8 — y esos coincidían por casualidad. En cuanto una acción se
    // compare por identificador completo, la diferencia importa.
    //
    // Es el tercer sitio donde pasa lo mismo, después de los cuatro saltos y el par de
    // agacharse. Por eso ya no queda ninguna lista paralela de constantes.
    // -----------------------------------------------------------------------
    pub use super::water::ids::{
        BREASTSTROKE as ACT_BREASTSTROKE, FLUTTER_KICK as ACT_FLUTTER_KICK,
        SWIMMING_END as ACT_SWIMMING_END, WATER_ACTION_END as ACT_WATER_ACTION_END,
        WATER_IDLE as ACT_WATER_IDLE, WATER_PLUNGE as ACT_WATER_PLUNGE,
    };
}

/// El arco desde el rumbo de la puerta al que Mario se acerca para entrar.
///
/// Treinta grados. **No es media vuelta**: es un arco que lo deja a un lado del vano en vez de
/// en el eje, y por eso la entrada se ve en diagonal.
pub const STAR_DOOR_APPROACH_ANGLE: i16 = 0x1555;

/// Lo que se le suma al arco anterior cuando Mario viene del otro lado. Ciento veinte grados.
pub const STAR_DOOR_FAR_SIDE_ANGLE: i16 = 0x5556;

/// A qué distancia de la puerta se planta Mario antes de cruzarla.
pub const STAR_DOOR_APPROACH_DIST: f32 = 150.0;

/// En cuántos frames recorre esa distancia. El paso se calcula **una vez** y se repite.
pub const STAR_DOOR_APPROACH_FRAMES: f32 = 20.0;

/// Hasta qué frame Mario mira sin moverse.
pub const STAR_DOOR_TURN_FRAMES: u16 = 15;

/// Hasta qué frame dura el acercamiento.
pub const STAR_DOOR_WALK_END: u16 = 35;

/// Cuánto avanza por frame en el último tramo, ya de frente por el vano.
pub const STAR_DOOR_THROUGH_SPEED: f32 = 12.0;

/// Cuánto dura entera la entrada por una puerta de estrella.
pub const STAR_DOOR_TOTAL_FRAMES: u16 = 48;

/// Frames que Mario sostiene la estrella antes de devolverla a la puerta.
///
/// La comparación es post-incremento contra setenta, así que el cambio cae en el **setenta y
/// uno** de ese estado.
pub const UNLOCK_STAR_HOLD_FRAMES: u16 = 70;

/// El diálogo que sale tras abrir una puerta de estrella.
pub const STAR_DOOR_DIALOG: u16 = 38;

/// A qué distancia de una puerta con llave se planta Mario para abrirla.
pub const KEY_DOOR_STAND_DIST: f32 = 75.0;

/// El frame en el que cruzar una puerta de aviso dispara el aviso de nivel.
///
/// **Diecisiete, y no al acabar la animación.** Con el bit de aviso puesto la rama del final
/// ni se evalúa, así que este número es lo único que termina la acción.
pub const DOOR_WARP_FRAME: u16 = 16;

/// La puerta que Mario está usando, tal y como la ve él.
///
/// # Los cinco datos van juntos porque los escribe uno solo
///
/// Empezaron siendo tres campos sueltos —posición, parámetro y acción— y tenían que estar de
/// acuerdo entre sí: si el parámetro era de una puerta y la acción de otra, Mario abría una y
/// esperaba a la otra. Juntos hay **un solo escritor** —la capa que resuelve el contacto— y no
/// hay forma de dejarlos a medias.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsedDoor {
    /// Coordenada X del objeto.
    pub x: f32,
    /// Coordenada Z del objeto.
    pub z: f32,
    /// Su rumbo.
    pub yaw: i16,
    /// El byte alto de sus parámetros: estrellas que pide, o número de llave.
    pub param: u8,
    /// En qué acción está ahora mismo.
    ///
    /// **Espejo refrescado al final de cada frame.** Es lo que Mario mira para saber si la
    /// puerta ya se cerró y puede dejar la escena de aparición.
    pub action: u8,
}

/// El diálogo de bienvenida al castillo.
///
/// Sale una sola vez, al cruzar la puerta principal sin haber entrado nunca.
pub const CASTLE_ENTRY_DIALOG: u16 = 21;

/// Rozamiento del aterrizaje tras morir por un aviso.
///
/// Es el mismo `0.9` que usan otros aterrizajes, pero va con nombre porque el número está
/// escrito en la propia acción de la referencia y no sale de ninguna tabla.
pub const DEATH_EXIT_LAND_FRICTION: f32 = 0.9;

/// Poste, mástil o árbol al que va agarrado Mario.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Poste {
    /// Objeto del poste.
    pub id: u16,
    /// Base del poste; se renueva cada fotograma porque algunos se mueven.
    pub base: Vec3f,
    /// `hitboxHeight`: Mario sube como mucho hasta `alto - 100`.
    pub alto: f32,
    /// `hitboxDownOffset`.
    pub bajo: f32,
    /// `bhvGiantPole` no deja hacer el pino.
    pub gigante: bool,
    /// Altura de Mario sobre la base (`oMarioPolePos`).
    pub pos: f32,
    /// Giro alrededor del poste (`oMarioPoleYawVel`).
    pub vel_yaw: i32,
}

/// Estado numérico de Mario durante un frame.
#[derive(Clone, Debug, PartialEq)]
pub struct MarioState {
    /// Acción actual.
    pub action: u32,
    /// Acción previa.
    pub prev_action: u32,
    /// Temporizador de la acción actual en frames.
    pub action_timer: u16,
    /// Fase interna de la acción actual.
    ///
    /// No es un contador: las acciones lo usan como pestillo. El giro de la aparición se para
    /// poniéndolo a uno y **no se reanuda** aunque Mario vuelva a separarse del suelo.
    pub action_state: u16,

    /// Si Mario se dibuja.
    ///
    /// Las tres escenas que esconden a Mario once frames lo apagan. No es solo estética:
    /// durante esos frames la acción **no ejecuta nada más**, así que es el único indicio
    /// externo de que están corriendo.
    pub visible: bool,

    /// Argumento con el que se entró en la acción actual.
    ///
    /// No es decorativo: volar con argumento 2 y con argumento 1 **no es lo mismo**. El 2
    /// carga el texto de inicio de nivel al acabar la animación y se degrada él solo a 1.
    pub action_arg: u32,

    /// Posición en coordenadas de mundo.
    pub pos: Vec3f,
    /// Vector de velocidad (unidades por segundo / frame).
    pub vel: Vec3f,
    /// Velocidad hacia adelante en el plano horizontal (xz).
    pub forward_vel: f32,

    /// Orientación de la cara (yaw, pitch, roll).
    pub face_angle: (Angle, Angle, Angle),

    /// Flags de entrada del frame. Ver [`stationary::input_flags`].
    ///
    /// No es solo el mando: mezcla botones y geometría, y se reconstruye entero cada frame.
    pub input: u16,

    /// Qué partículas pide Mario este frame. Ver [`particulas`].
    ///
    /// # Se acumula durante el frame y se lee al final
    ///
    /// Igual que [`MarioState::input`], se pone a cero al empezar el frame y las acciones van
    /// marcando bits según pasan. Quien las convierte en objetos las lee **después** de que la
    /// acción haya terminado, no mientras: en la referencia es `bhv_mario_update`, que recoge lo
    /// que devuelve `execute_mario_action` y recorre la tabla de tipos.
    ///
    /// Que sea un conjunto y no una llamada directa a «crear partícula» es lo que hace que una
    /// misma partícula pedida por dos sitios en el mismo frame se cree una sola vez.
    pub particle_flags: u32,

    /// Ejes del stick ya ajustados: zona muerta aplicada y magnitud recortada.
    ///
    /// Nadar los usa **directamente** en vez de pasar por el rumbo pretendido: bajo el agua
    /// el stick controla giro y cabeceo por separado, no una dirección de mundo.
    pub stick_x: f32,
    /// Eje Y del stick ajustado. Ver [`MarioState::stick_x`].
    pub stick_y: f32,

    /// Qué lleva Mario en brazos, si algo.
    ///
    /// No es solo decorativo: **cambia de acción**. Cogiendo algo, Mario pasa a la variante
    /// con objeto de lo que estuviera haciendo, y soltándolo vuelve a la normal.
    pub held: Option<holding::Carry>,
    /// Si lo que lleva es un personaje (`INT_SUBTYPE_HOLDABLE_NPC`): se posa, nunca se lanza.
    pub lleva_personaje: bool,

    /// Aviso de nivel en curso, si lo hay.
    ///
    /// Un aviso **no ocurre, se agenda**: la muerte pide uno y el juego sigue corriendo
    /// cuarenta y ocho frames más antes de que el nivel reaccione. Vive aquí para que ese
    /// estado intermedio salga en el golden trace.
    pub warp: crate::level::warp::DelayedWarp,

    /// Lo que Mario le pide al mundo y no puede hacer él.
    ///
    /// Ver [`requests::Requests`]: **una nota y no cinco campos sueltos**, para que haya un
    /// solo sitio donde se vacía y añadir una petición nueva no dependa de acordarse.
    pub requests: requests::Requests,

    /// Vidas restantes. Morir sin ninguna termina la partida.
    pub num_lives: i8,

    /// Si Mario lleva la gorra normal en la cabeza. Amortigua el daño a la mitad.
    pub cap_on_head: bool,

    /// Si Mario lleva la gorra en la mano.
    ///
    /// Es un estado propio, no la negación del anterior: durante la celebración de salida de
    /// un curso Mario se la quita y se la vuelve a poner, y entre medias no está ni en la
    /// cabeza ni perdida.
    pub cap_in_hand: bool,

    /// Cuántas estrellas había la última vez que se consultó el diálogo por hitos.
    ///
    /// Sin esto, la carta de Peach de las treinta estrellas saldría cada vez que sales de un
    /// curso con treinta o más, en vez de una sola vez al cruzar.
    pub prev_num_stars_for_dialog: i16,

    /// Qué eligió el jugador en el menú de curso completado.
    ///
    /// En la referencia es una global que escribe el hilo de render y lee esta acción. Aquí
    /// va con Mario porque es lo único que el despacho ve, y la relación es la misma: alguien
    /// de fuera la escribe y la acción la espera.
    pub save_option: crate::level::menu::MenuOption,

    /// Dónde está y hacia dónde mira la puerta que Mario está cruzando.
    ///
    /// La acción de cruzar le reescribe a Mario el rumbo y las coordenadas horizontales desde
    /// aquí **cada frame**: no camina, la animación lo lleva.
    pub used_door: Option<UsedDoor>,

    /// Paso fijo con el que Mario se acerca a una puerta de estrella.
    ///
    /// Se calcula **una vez**, en el primer frame, como un veinteavo de lo que falta. No se
    /// recalcula: por eso llega exacto.
    pub star_door_step_x: f32,
    /// Componente Z del paso. Ver [`MarioState::star_door_step_x`].
    pub star_door_step_z: f32,

    /// Dónde estaba Mario al empezar a abrir una puerta de estrella.
    ///
    /// La escena le reescribe la posición desde aquí cada frame: la animación lo balancea
    /// sobre el sitio en vez de desplazarlo.
    pub star_door_anchor: (f32, f32),

    /// El diálogo abierto ahora mismo, o [`crate::dialog::DIALOG_NONE`] si ninguno.
    ///
    /// **Menos uno y no cero**: el cero es un identificador válido. Lo abre la acción de leer
    /// y lo cierra quien dibuje el cuadro de texto, que es lo que decide cuándo Mario deja de
    /// leer.
    pub dialog_id: i16,

    /// El número que imprime un cuadro de diálogo con variable.
    ///
    /// Solo lo usa el dibujado del texto. Va aquí porque es la otra mitad del argumento y
    /// perderla dejaría el cuadro con el identificador correcto y el número en blanco.
    pub dialog_var: i16,

    /// Si el nivel actual es el interior del castillo.
    ///
    /// Solo lo mira la aparición por puerta, y junto con la bandera de no haber entrado nunca
    /// decide si sale el mensaje de bienvenida.
    pub in_castle: bool,

    /// Si Mario todavía no ha entrado nunca al castillo.
    ///
    /// En la referencia es una global que se **recalcula en cada carga de nivel** como «la
    /// partida no existe», y la acción de leer es el único sitio que la baja. Mientras esté
    /// puesta, la música del interior del castillo no suena.
    pub never_entered_castle: bool,

    /// Si el juego tiene el tiempo parado.
    ///
    /// Lo ponen y lo quitan las escenas. En la referencia es un bit de una global; aquí basta
    /// con el bit que esas escenas tocan, porque no tocan ningún otro.
    pub time_stop: bool,

    /// Si el curso del que se sale es uno de los dos de Bowser con llave.
    ///
    /// En la referencia sale de comparar el último curso completado contra los dos de Bowser.
    /// Decide la celebración: con llave gana siempre, por delante de con gorra y sin gorra.
    pub exiting_bowser_course: bool,

    /// Si Mario lleva la gorra metálica puesta.
    ///
    /// Con ella se hunde y anda por el fondo en vez de nadar. Es lo único del sistema de
    /// gorras que la lógica acuática necesita saber.
    pub metal_cap: bool,

    /// Fuerza de la brazada. **Sobrevive a los cambios de acción** — es lo que hace que
    /// nadar con ritmo sea más rápido que aporrear el botón.
    pub swim_strength: water::SwimStrength,
    /// Ritmo de la brazada en curso.
    pub stroke: water::StrokeState,

    /// Velocidad angular de cabeceo. Solo la usa el nado.
    pub angle_vel_pitch: i16,
    /// Velocidad angular de rumbo. Solo la usa el nado, y es lo que le da inercia al giro.
    pub angle_vel_yaw: i16,

    /// Altura de la superficie del agua en la posición de Mario.
    ///
    /// Muy por debajo significa que no hay agua. Se recalcula **cada frame** en
    /// [`MarioState::refresh_floor`], que es donde la referencia lo hace.
    pub water_level: f32,

    /// De qué área se leen las cajas de agua: `(carpeta, área)`.
    ///
    /// # Por qué Mario tiene que saber en qué área está
    ///
    /// El nivel del agua depende de la posición, así que hay que consultarlo cada frame, y las
    /// cajas viven en el blob indexadas por área. La alternativa era pasar una función de
    /// consulta a `step`, que obligaba a cambiar su firma y la de todo lo que la llama.
    ///
    /// `None` es «esta escena no tiene cajas de agua»: los niveles de prueba y los tests, que se
    /// quedan con el valor de `place_at_spawn` o con el inicial.
    pub area_de_agua: Option<(&'static str, u8)>,

    /// Magnitud pretendida del stick (-80..=80).
    pub intended_mag: f32,
    /// Ángulo pretendido del movimiento (según la cámara).
    pub intended_yaw: Angle,

    /// Altura del suelo actual.
    pub floor_height: f32,
    /// Salud de Mario (8 sectores de 0x100 = 0x800 max).
    pub health: i16,
    /// Daño pendiente de aplicar a la salud.
    pub hurt_counter: i16,
    /// Curación pendiente de aplicar. Las monedas lo suben.
    pub heal_counter: i16,
    /// Monedas del nivel actual.
    pub num_coins: i16,
    /// Estrellas conseguidas en total.
    pub num_stars: i16,
    /// Frames de invulnerabilidad restantes.
    pub invinc_timer: u16,

    /// Reloj de animación de física y transiciones por fin de clip. Ver [`animation::AnimState`].
    ///
    /// Lleva la cuenta exacta de los clips que gobiernan duración de acción en las trazas doradas
    /// (`LAND_STOPS`, `GROUND_KNOCKBACKS`, `DEATH_ACTIONS`, `CUTSCENE` y `WATER_ACTION_END`).
    pub anim: animation::AnimState,

    /// Reloj de animación esquelética en tiempo real (`Q16.16` `anim_accel`, locomoción, reposo,
    /// saltos y deslizamientos), desacoplado de [`Self::anim`] para preservar el 100 % de las
    /// trazas doradas de física mientras Mario anima todos los fotogramas de `struct Animation`.
    pub visual_anim: animation::AnimState,

    /// Altura máxima alcanzada mientras Mario sube.
    ///
    /// Es lo que mide el daño por caída: la diferencia entre esto y la altura de aterrizaje.
    /// Se actualiza **mientras la velocidad vertical no sea negativa**, así que registra el
    /// punto más alto y se queda ahí durante toda la bajada.
    pub peak_height: f32,

    // -----------------------------------------------------------------------
    // Campos que exigen los pasos de tierra y aire. Antes no existían, y por eso
    // `step` integraba la posición a mano con `pos += vel` en vez de usar los
    // cuartos de paso.
    // -----------------------------------------------------------------------
    /// Suelo bajo Mario.
    pub floor: Option<SurfaceRef>,
    /// Todo lo que el modelo de velocidad necesita del suelo: clase, normal, inclinación
    /// y rumbo de máxima pendiente.
    ///
    /// Va junto y no en campos sueltos porque se deriva **entero** del mismo `FloorHit` en
    /// un único sitio. Tenerlo repartido invita a que una parte se actualice y otra no.
    pub floor_info: moving::FloorInfo,

    /// Si el área es de tipo tobogán. Propiedad del nivel, no de la superficie.
    pub terrain_is_slide: bool,
    /// Última pared tocada. El paso la pone a `None` al empezar cada cuarto.
    pub wall: Option<SurfaceRef>,
    /// Techo sobre Mario.
    pub ceil: Option<SurfaceRef>,
    /// Altura del techo.
    pub ceil_height: f32,
    /// Velocidad de deslizamiento en X, derivada del rumbo.
    pub slide_vel_x: f32,
    /// Velocidad de deslizamiento en Z.
    pub slide_vel_z: f32,
    /// Rumbo del vector de deslizamiento (`m->slideYaw`), persistido entre fotogramas para
    /// conservar el control del stick al deslizarse de espaldas.
    pub slide_yaw: i16,
    /// Magnitud cruda del stick (`m->controller->stickMag`, `0..=64`), usada por `check_ground_dive_or_punch`.
    pub controller_stick_mag: f32,
    /// Ventana (`0..=5` frames) tras aterrizar para encadenar salto doble o triple (`m->doubleJumpTimer`).
    pub double_jump_timer: u8,
    /// Ventana (`0..=5` frames) tras `ACT_AIR_HIT_WALL` para ejecutar patada de pared (`m->wallKickTimer`).
    pub wall_kick_timer: u8,
    /// Bandera `MARIO_UNKNOWN_08` que habilita el corte de altura al soltar `A` durante el ascenso.
    pub gravity_var_jump: bool,
    /// Tipo de superficie del triángulo de suelo actual (`m->floor->type`).
    pub floor_type: crate::collision::SurfaceType,
    /// Si Mario lleva activa la Gorra Alada (`Wing Cap`).
    pub wing_cap: bool,
    /// Si Mario va subido a un caparazón Koopa (`ACT_RIDING_SHELL_*`).
    pub riding_shell: bool,
    /// Si Yoshi desbloqueó el triple salto brillante de las 120 estrellas.
    pub special_triple_jump: bool,
    /// Contador interno de reposo puro para bostezar y dormirse a los 900 frames (~30 s) sin alterar `action_timer`.
    pub idle_sleep_frames: u16,
    /// Subestado de histéresis de `anim_and_audio_for_walk` (`0: START_TIPTOE`, `1: TIPTOE`, `2: WALKING`, `3: RUNNING`)
    /// separado de `action_timer` para preservar bit a bit las trazas doradas de física.
    pub walk_anim_state: u8,
    /// Fase `0..=2` del ciclo de giro de cabeza en reposo (`IDLE_HEAD_LEFT` -> `RIGHT` -> `CENTER`).
    pub idle_anim_phase: u8,
    /// Inclinación suavizada del torso (`MarioBodyState::torsoAngle` en `[pitch, yaw, roll]`).
    pub torso_angle: [i16; 3],
    /// Cabeceo suavizado sobre pendientes al correr (`oMarioWalkingPitch`).
    pub walking_pitch: i16,
    /// Señal efímera de pisada sincronizada con fotogramas clave de locomoción.
    pub step_sfx_pending: bool,
    /// Fase `sBobTimer` del balanceo vertical al nadar en superficie (`surface_swim_bob`).
    pub swim_bob_timer: i16,
    /// Paso angular `sBobIncrement` (`0x800` activo, `0` reposo) del balanceo superficial.
    pub swim_bob_inc: i16,
    /// Amplitud `sBobHeight` (`faceAngle[0] / 256 + 20`) del balanceo superficial.
    pub swim_bob_height: f32,
    /// Cabeceo visual de la cabeza al flotar/nadar (`marioBodyState->headAngle[0]`).
    pub water_head_pitch: i16,
    /// Profundidad de hundimiento acumulada en arena movediza (`quicksandDepth` en `MarioState`).
    pub quicksand_depth: f32,
    /// Última posición válida dibujada (`m->marioObj->header.gfx.pos`, usada por `update_mario_geometry_inputs`
    /// para recuperar a Mario si un cuarto de paso lo saca un píxel fuera de los límites).
    pub gfx_pos: Vec3f,
    /// Nivel de agua vivo inyectado por `ActiveLevel::find_water_level` (`AGU-01`).
    pub env_water_level: Option<f32>,
    /// Nivel de gas tóxico vivo inyectado por `ActiveLevel::find_gas_level` (`ES2-19`).
    pub env_gas_level: Option<f32>,
    /// Evento de cronómetro disparado por suelo especial (`1 = 0x33 START`, `2 = 0x34 END`, `HUD-01`).
    pub pss_timer_event: u8,
    /// Altura base del mástil/árbol durante el pino (`ACT_TOP_OF_POLE*`, `GEO-01`).
    /// Poste, mástil o árbol al que va agarrado (`usedObj` + `oMarioPolePos` + `oMarioPoleYawVel`).
    pub pole: Option<Poste>,
    /// Giro de la cámara de este fotograma (`m->area->camera->yaw`).
    pub camera_yaw: i16,
    /// Giro solo del dibujo durante `ACT_TWIRLING` (`m->twirlYaw`).
    pub twirl_yaw: i16,
    /// Última acción de aterrizaje con ventana de doble/triple salto (`doubleJumpTimer`).
    pub last_land_action: u32,
    /// Si el techo inmediatamente sobre Mario es una rejilla `SurfaceType::HANGABLE`.
    pub ceil_is_hangable: bool,
}

impl Default for MarioState {
    fn default() -> Self {
        Self {
            action: actions::ACT_IDLE,
            action_arg: 0,
            action_state: 0,
            visible: true,
            prev_action: actions::ACT_UNINITIALIZED,
            action_timer: 0,
            input: 0,
            particle_flags: 0,
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            forward_vel: 0.0,
            face_angle: (Angle::ZERO, Angle::ZERO, Angle::ZERO),
            stick_x: 0.0,
            stick_y: 0.0,
            held: None,
            lleva_personaje: false,
            warp: crate::level::warp::DelayedWarp::default(),
            requests: requests::Requests::default(),
            num_lives: 4,
            cap_on_head: true,
            cap_in_hand: false,
            prev_num_stars_for_dialog: 0,
            save_option: crate::level::menu::MenuOption::None,
            used_door: None,
            star_door_step_x: 0.0,
            star_door_step_z: 0.0,
            star_door_anchor: (0.0, 0.0),
            dialog_id: crate::dialog::DIALOG_NONE,
            dialog_var: 0,
            never_entered_castle: false,
            in_castle: false,
            time_stop: false,
            exiting_bowser_course: false,
            metal_cap: false,
            swim_strength: water::SwimStrength::default(),
            stroke: water::StrokeState::default(),
            angle_vel_pitch: 0,
            angle_vel_yaw: 0,
            water_level: step::FLOOR_LOWER_LIMIT,
            area_de_agua: None,
            intended_mag: 0.0,
            intended_yaw: Angle::ZERO,
            floor_height: 0.0,
            health: health::MAX_HEALTH,
            hurt_counter: 0,
            heal_counter: 0,
            num_coins: 0,
            num_stars: 0,
            invinc_timer: 0,
            anim: animation::AnimState::default(),
            visual_anim: animation::AnimState::default(),
            peak_height: 0.0,
            floor: None,
            floor_info: moving::FloorInfo::default(),
            terrain_is_slide: false,
            wall: None,
            ceil: None,
            ceil_height: step::CELL_HEIGHT_LIMIT,
            slide_vel_x: 0.0,
            slide_vel_z: 0.0,
            slide_yaw: 0,
            controller_stick_mag: 0.0,
            double_jump_timer: 0,
            wall_kick_timer: 0,
            gravity_var_jump: false,
            floor_type: crate::collision::SurfaceType::DEFAULT,
            wing_cap: false,
            riding_shell: false,
            special_triple_jump: false,
            idle_sleep_frames: 0,
            walk_anim_state: 0,
            idle_anim_phase: 0,
            torso_angle: [0, 0, 0],
            walking_pitch: 0,
            step_sfx_pending: false,
            swim_bob_timer: 0,
            swim_bob_inc: 0,
            swim_bob_height: 0.0,
            water_head_pitch: 0,
            quicksand_depth: 0.0,
            gfx_pos: Vec3f::ZERO,
            env_water_level: None,
            env_gas_level: None,
            pss_timer_event: 0,
            pole: None,
            camera_yaw: 0,
            twirl_yaw: 0,
            last_land_action: 0,
            ceil_is_hangable: false,
        }
    }
}

impl MarioState {
    /// Crea un nuevo estado de Mario en la posición inicial dada.
    #[must_use]
    pub fn new(pos: Vec3f) -> Self {
        Self {
            pos,
            gfx_pos: pos,
            ..Self::default()
        }
    }

    /// Calcula las banderas de animación y la traslación `[tx, ty, tz]` del hueso raíz girada por
    /// `yaw` (`find_mario_anim_flags_and_translation`, `src/game/mario.c:182-205`).
    #[must_use]
    pub fn find_anim_flags_and_translation(&self, yaw: i16) -> (i16, [i16; 3]) {
        let Some(anim_id) = self.anim.id else {
            return (0, [0, 0, 0]);
        };
        let Some((flags, raw)) = rm64_assets::anim::anim_root_translation(anim_id, self.anim.frame)
        else {
            return (0, [0, 0, 0]);
        };
        let s = sins(yaw);
        let c = coss(yaw);
        let dx = f32::from(raw[0]) / 4.0;
        let ty = (f32::from(raw[1]) / 4.0) as i16;
        let dz = f32::from(raw[2]) / 4.0;
        let tx = ((dx * c) + (dz * s)) as i16;
        let tz = ((-dx * s) + (dz * c)) as i16;
        (flags, [tx, ty, tz])
    }

    /// Suma a [`Self::pos`] la traslación horizontal/vertical del hueso raíz de la animación activa
    /// (`update_mario_pos_for_anim`, `src/game/mario.c:210-224`, `GEO-01`).
    pub fn update_mario_pos_for_anim(&mut self) {
        const ANIM_FLAG_6: i16 = 1 << 6;
        let (flags, tr) = self.find_anim_flags_and_translation(self.face_angle.0 .0);
        if (flags & (animation::flags::HOR_TRANS | ANIM_FLAG_6)) != 0 {
            self.pos.x += f32::from(tr[0]);
            self.pos.z += f32::from(tr[2]);
        }
        if (flags & (animation::flags::VERT_TRANS | ANIM_FLAG_6)) != 0 {
            self.pos.y += f32::from(tr[1]);
        }
    }

    /// Traslación vertical del hueso raíz de la animación activa (`return_mario_anim_y_translation`,
    /// `src/game/mario.c:229-234`).
    #[must_use]
    pub fn return_mario_anim_y_translation(&self) -> i16 {
        self.find_anim_flags_and_translation(0).1[1]
    }

    /// Fija la animación de Mario y avanza su reloj. Devuelve el frame resultante.
    ///
    /// Equivalente a `set_mario_animation` seguido del avance que la referencia hace en otro
    /// sitio. Se juntan porque toda acción que fija animación quiere el frame ya avanzado —
    /// el reloj se protege solo contra avanzar dos veces en el mismo frame.
    ///
    /// Si la animación no está en la tabla extraída devuelve `None` y el reloj no se toca.
    /// Eso deja las transiciones que esperan al final sin disparar, que es un fallo visible;
    /// inventar un `loop_end` daría transiciones a destiempo, que no lo sería.
    pub fn set_animation(&mut self, id: u16) -> Option<i16> {
        let meta = animation::anim_metadata(id)?;
        self.anim.set(id, meta);
        self.anim.advance();
        self.visual_anim.set(id, meta);
        self.visual_anim.advance();
        Some(self.anim.frame)
    }

    /// Fija la animación esquelética visual (sin mutar el reloj de duración física [`Self::anim`]).
    pub fn set_visual_animation(&mut self, id: u16) -> Option<i16> {
        let meta = animation::anim_metadata(id)?;
        self.visual_anim.set(id, meta);
        self.visual_anim.advance();
        Some(self.visual_anim.frame)
    }

    /// Fija la animación esquelética con velocidad en coma fija Q16.16 (`0x10000` = 1.0x) y avanza su reloj.
    ///
    /// Equivalente a `set_mario_anim_with_accel` seguido de `geo_update_animation_frame`.
    pub fn set_visual_anim_with_accel(&mut self, id: u16, accel: i32) -> Option<i16> {
        let meta = animation::anim_metadata(id)?;
        self.visual_anim.set_with_accel(id, meta, accel);
        self.visual_anim.advance();
        Some(self.visual_anim.frame)
    }

    /// Reloj de animación esquelética efectivo para renderizado 3D y telemetría.
    #[must_use]
    pub const fn active_visual_anim(&self) -> &animation::AnimState {
        if self.visual_anim.id.is_some() {
            &self.visual_anim
        } else {
            &self.anim
        }
    }

    /// Consume la marca de sonido de pisada disparada en este fotograma por la animación de marcha.
    pub fn take_step_sfx(&mut self) -> bool {
        let fired = self.step_sfx_pending;
        self.step_sfx_pending = false;
        fired
    }

    fn trigger_step_sound(&mut self, frame1: i16, frame2: i16) {
        if self.visual_anim.is_past_frame(frame1) || self.visual_anim.is_past_frame(frame2) {
            self.step_sfx_pending = true;
        }
    }

    /// Si la animación en curso está en su último frame.
    #[must_use]
    pub fn is_anim_past_end(&self) -> bool {
        self.anim.id.is_some() && self.anim.is_past_end()
    }

    /// Si la animación llegó a su último frame exacto.
    #[must_use]
    pub fn is_anim_at_end(&self) -> bool {
        self.anim.id.is_some() && self.anim.is_at_end()
    }

    /// Coge un objeto y pasa a la variante con brazos ocupados.
    ///
    /// Si la acción actual no tiene gemela con objeto, Mario cae a la de reposo que
    /// corresponda — que **no es la misma** para un objeto ligero que para uno pesado.
    pub fn pick_up(&mut self, carry: holding::Carry) {
        self.held = Some(carry);

        let destino = if carry.is_heavy() {
            holding::idle_for(self.held)
        } else {
            holding::held_variant(self.action).unwrap_or_else(|| holding::idle_for(self.held))
        };
        self.set_action(destino);
    }

    /// Suelta lo que Mario lleve y vuelve a la acción sin objeto.
    ///
    /// Equivalente a `mario_drop_held_object` más el regreso a la acción normal. Devuelve
    /// dónde cae el objeto, o `None` si no llevaba nada.
    ///
    /// # El bug de clonado
    ///
    /// La posición de caída toma la X y la Z del objeto pero **la Y de Mario**. Ver
    /// [`holding::drop_position`].
    pub fn drop_held(&mut self, held_last_pos: Vec3f) -> Option<Vec3f> {
        let carry = self.held.take()?;
        let _ = carry;

        // Volver a la acción equivalente sin objeto. Si la actual no tenía gemela —las
        // pesadas, por ejemplo— se cae a reposo.
        let destino = holding::bare_variant(self.action).unwrap_or(stationary::ids::IDLE);
        self.set_action(destino);

        Some(holding::drop_position(held_last_pos, self.pos.y))
    }

    /// Si Mario va montado en un caparazón, en tierra o bajo el agua.
    #[must_use]
    pub fn va_en_caparazon(&self) -> bool {
        const RIDING_SHELL: u32 = 1 << 16;
        self.action & RIDING_SHELL != 0
            || self.action == full_actions::catalog::ACT_WATER_SHELL_SWIMMING
    }

    /// Recibe daño de un objeto y sale despedido. Devuelve el daño aplicado.
    ///
    /// Equivalente a `take_damage_and_knock_back`. Es el punto de entrada que usarán los
    /// objetos que hacen daño cuando existan sus comportamientos.
    ///
    /// # Soltar lo que llevaba es parte del golpe
    ///
    /// La referencia pasa por `drop_and_set_mario_action`: recibir un golpe **suelta el
    /// objeto** antes de cambiar de acción. Por eso no se puede llevar nada de un lado a
    /// otro atravesando enemigos.
    ///
    /// Devuelve `None` si Mario es invulnerable ahora mismo.
    pub fn take_damage_and_knock_back(
        &mut self,
        object_pos: Vec3f,
        damage: i16,
        big_knockback: bool,
    ) -> Option<i16> {
        // Invulnerable por temporizador **o por acción**.
        //
        // Todas las acciones de retroceso llevan la bandera de invulnerable, y esa es la
        // razón de que un golpe no se pueda encadenar: mientras Mario sale despedido no se
        // le puede volver a dar. Mirando solo el temporizador, el mismo Goomba le pegaba
        // una vez por frame y lo mataba en un segundo — lo destapó el golden trace.
        if self.invinc_timer > 0 || self.action & water::action_flags::INVULNERABLE != 0 {
            return None;
        }

        // La gorra normal amortigua; la metálica anula.
        let dano = interaction::damage_from_object(damage, self.cap_on_head, self.metal_cap);
        self.hurt_counter = self
            .hurt_counter
            .saturating_add(interaction::HURT_PER_DAMAGE * dano);

        if big_knockback {
            self.forward_vel = interaction::BIG_KNOCKBACK_SPEED;
        }

        // El medio decide de qué tabla sale el retroceso.
        let terreno = if self.action & water::action_flags::SWIMMING != 0
            || self.action & water::action_flags::METAL_WATER != 0
        {
            interaction::Terrain::Water
        } else if self.action & actions::ACT_FLAG_AIR != 0 {
            interaction::Terrain::Air
        } else {
            interaction::Terrain::Ground
        };

        let fuerza = interaction::knockback_strength(damage, self.health, self.hurt_counter);
        let angulo = interaction::angle_to_object(self.pos, object_pos);

        let mut kb = interaction::KnockbackState {
            forward_vel: self.forward_vel,
            vel_y: self.vel.y,
            face_yaw: self.face_angle.0 .0,
        };
        let destino = interaction::determine_knockback_action(
            &mut kb,
            terreno,
            fuerza,
            angulo,
            self.pos.y,
            object_pos.y,
        );
        self.forward_vel = kb.forward_vel;
        self.vel.y = kb.vel_y;
        self.face_angle.0 = Angle(kb.face_yaw);

        // Soltar va ANTES de cambiar de acción: si fuera después, el destino se traduciría a
        // su variante con objeto y Mario saldría despedido con algo que ya no lleva.
        if self.is_holding() {
            self.held = None;
        }
        self.set_action_with_arg(destino, u32::from(dano > 0));

        Some(dano)
    }

    /// Recoge una moneda. Devuelve si con ella aparece la estrella de las cien.
    ///
    /// Equivalente a `interact_coin`. La curación no es inmediata: sube un contador que el
    /// motor va aplicando poco a poco, y por eso una moneda azul se nota curando durante
    /// varios frames en vez de de golpe.
    pub fn collect_coin(
        &mut self,
        kind: crate::objects::collectible::CoinKind,
        main_course: bool,
    ) -> bool {
        let r = crate::objects::collectible::interact_coin(self.num_coins, kind, main_course);

        self.num_coins += r.coins;
        self.heal_counter = self.heal_counter.saturating_add(r.heal);

        r.spawns_star
    }

    /// Coge una estrella. Devuelve si se recogió.
    ///
    /// Equivalente a `interact_star_or_key`. Suelta lo que Mario llevara, pone el baile que
    /// corresponda al medio, y borra los contadores salvo que la estrella no saque del
    /// nivel.
    pub fn collect_star(&mut self, no_exit: bool, grand: bool) -> bool {
        use crate::objects::collectible::{interact_star, StarGrabContext};

        let ctx = StarGrabContext {
            action: self.action,
            health: self.health,
            no_exit,
            grand,
        };
        let Some(r) = interact_star(&ctx) else {
            return false;
        };

        // Coger una estrella suelta lo que llevara, igual que recibir un golpe.
        self.held = None;

        if r.clears_counters {
            self.hurt_counter = 0;
            self.heal_counter = 0;
        }

        self.num_stars = self.num_stars.saturating_add(1);
        self.set_action(r.action);
        true
    }

    /// Si Mario tiene los brazos ocupados.
    #[must_use]
    pub const fn is_holding(&self) -> bool {
        self.held.is_some()
    }

    /// Cambia la acción de Mario.
    ///
    /// Algunas acciones son **marcadores** que se resuelven aquí y nunca llegan a
    /// ejecutarse. Es lo que hace la referencia en `mario.c:918`: `BEGIN_SLIDING` se traduce
    /// a sentarse o a caer de bruces según hacia dónde mire Mario, y nadie la ve puesta.
    pub fn set_action(&mut self, action: u32) {
        self.set_action_with_arg(action, 0);
    }

    /// Cambia la acción de Mario especificando `action_arg` (`set_mario_action(m, action, actionArg)`).
    pub fn set_action_with_arg(&mut self, action: u32, action_arg: u32) {
        let action = if action == stationary::ids::BEGIN_SLIDING {
            sliding::resolve_begin_sliding(self.floor_info.angle, self.face_angle.0 .0)
        } else {
            action
        };

        // `mario_actions_object.c:251`
        let action = if action == full_actions::catalog::ACT_THROWING
            && self.is_holding()
            && self.lleva_personaje
        {
            full_actions::catalog::ACT_PLACING_DOWN
        } else {
            action
        };

        let action = if self.is_holding() {
            holding::held_variant(action).unwrap_or(action)
        } else {
            action
        };

        if self.action != action || self.action_arg != action_arg {
            self.prev_action = self.action;
            self.action = action;
            self.action_arg = action_arg;
            self.action_timer = 0;
            self.action_state = 0;
            self.stroke = water::StrokeState::default();
            self.walk_anim_state = 0;
            self.idle_anim_phase = 0;
            if matches!(action, water::ids::BREASTSTROKE | water::ids::FLUTTER_KICK) {
                // `reset_bob_variables` (`mario_actions_submerged.c:420-424`).
                self.swim_bob_timer = 0;
                self.swim_bob_inc = 0x0800;
                self.swim_bob_height = f32::from(self.face_angle.1 .0) / 256.0 + 20.0;
            }

            let base_act = holding::bare_variant(action).unwrap_or(action);
            match action & actions::ACT_GROUP_MASK {
                actions::ACT_GROUP_MOVING => {
                    if action == actions::ACT_WALKING {
                        let mag = self.intended_mag.min(8.0);
                        if self.floor_info.class != moving::FloorClass::VerySlippery
                            && 0.0 <= self.forward_vel
                            && self.forward_vel < mag
                        {
                            self.forward_vel = mag;
                        }
                        self.walking_pitch = 0;
                    } else if action == full_actions::catalog::ACT_HOLD_WALKING {
                        let mag = self.intended_mag.min(8.0) * 0.5;
                        if 0.0 <= self.forward_vel && self.forward_vel < mag {
                            self.forward_vel = mag;
                        }
                    } else if let Some((la, _)) = moving::landing_action(base_act) {
                        self.double_jump_timer = la.double_jump_timer as u8;
                        if la.double_jump_timer > 0 {
                            self.last_land_action = base_act;
                        }
                    } else if base_act == full_actions::catalog::ACT_QUICKSAND_JUMP_LAND {
                        self.double_jump_timer = 5;
                        self.last_land_action = moving::ids::JUMP_LAND;
                    }
                }
                actions::ACT_GROUP_AIRBORNE => {
                    if let Some(salto) = jumps::jump_action(base_act) {
                        if salto.launch_vel_y != 0.0 {
                            self.vel.y = jumps::launch_vel_y(salto, self.forward_vel);
                            self.forward_vel *= salto.launch_forward_mul;
                        }
                    }
                    match base_act {
                        jumps::ids::BACKFLIP => {
                            self.forward_vel = -16.0;
                            self.vel.y = 62.0;
                        }
                        jumps::ids::SIDE_FLIP => {
                            self.vel.y = 62.0;
                            self.forward_vel = 8.0;
                            self.face_angle.0 = self.intended_yaw;
                        }
                        jumps::ids::WALL_KICK_AIR | full_actions::catalog::ACT_TOP_OF_POLE_JUMP => {
                            self.vel.y = 62.0;
                            if self.forward_vel < 24.0 {
                                self.forward_vel = 24.0;
                            }
                            self.wall_kick_timer = 0;
                        }
                        jumps::ids::LONG_JUMP => {
                            self.vel.y = 30.0;
                            if self.forward_vel > 48.0 {
                                self.forward_vel = 48.0;
                            }
                        }
                        jumps::ids::STEEP_JUMP => {
                            self.face_angle.1 = Angle(-0x2000);
                        }
                        jumps::ids::DIVE => {
                            let fv = (self.forward_vel + 15.0).min(48.0);
                            let mut mv = self.to_move_state();
                            moving::set_forward_vel(&mut mv, fv);
                            self.apply_move_state(mv);
                        }
                        full_actions::catalog::ACT_SLIDE_KICK => {
                            self.vel.y = 12.0;
                            if self.forward_vel < 32.0 {
                                self.forward_vel = 32.0;
                            }
                        }
                        jumps::ids::JUMP_KICK => {
                            self.vel.y = 20.0;
                        }
                        // `mario.c:805-810`: con argumento 0 el salto fuera del agua arranca con 42.
                        water::ids::WATER_JUMP if action_arg == 0 => {
                            self.vel.y = 42.0;
                        }
                        full_actions::catalog::ACT_LAVA_BOOST => {
                            self.vel.y = 84.0;
                            if action_arg == 0 {
                                self.forward_vel = 0.0;
                            }
                        }
                        full_actions::catalog::ACT_BURNING_JUMP => {
                            self.vel.y = 31.5;
                            self.forward_vel = 8.0;
                        }
                        full_actions::catalog::ACT_FLYING_TRIPLE_JUMP => {
                            self.vel.y = 82.0;
                        }
                        _ => {}
                    }
                    self.peak_height = self.pos.y;
                    self.gravity_var_jump = true;
                }
                actions::ACT_GROUP_SUBMERGED
                    if base_act == water::metal::act::JUMP
                        || action == full_actions::catalog::ACT_HOLD_METAL_WATER_JUMP =>
                {
                    // `set_mario_action_submerged` (`mario.c:880-885`, `#24` `MAW-05` / `ES1-18`):
                    // saltar bajo el agua con Gorra Metálica arranca con `vel.y = 32.0`.
                    self.vel.y = 32.0;
                }
                _ => {}
            }

            self.cutscene_launch(action);
        }
    }

    /// El impulso que da entrar en una acción de escena.
    ///
    /// Equivalente a `set_mario_action_cutscene`. Son cuatro acciones y ninguna comparte
    /// valor, así que va como una lista y no como una tabla.
    ///
    /// **Salir de una tubería sube a 52 y salir lanzado a 64**, y esas dos velocidades son lo
    /// único que distingue las dos animaciones de salida: sin ellas Mario emergería de la
    /// tubería sin despegar.
    fn cutscene_launch(&mut self, action: u32) {
        match action {
            spawn_ids::ACT_EMERGE_FROM_PIPE => self.vel.y = 52.0,
            spawn_ids::ACT_SPAWN_SPIN_AIRBORNE => {
                let mut mv = self.to_move_state();
                moving::set_forward_vel(&mut mv, 2.0);
                self.apply_move_state(mv);
            }
            spawn_ids::ACT_SPECIAL_EXIT_AIRBORNE | spawn_ids::ACT_SPECIAL_DEATH_EXIT => {
                self.vel.y = 64.0;
            }
            _ => {}
        }
    }

    /// Procesa la entrada del mando y calcula la intención de movimiento de Mario.
    pub fn update_inputs(&mut self, input: &ControllerState, cam_yaw: Angle) {
        // El orden es el de la referencia: se limpia el conjunto, entran los botones, entra
        // el stick, y la geometría se añade más tarde —en `step`— porque necesita el suelo
        // ya resuelto.
        self.input = 0;
        // A cero en el mismo sitio y por la misma razón que las de entrada: son lo que este
        // frame pide, no lo que pidió el anterior. La referencia las limpia en la línea de al
        // lado (`game/mario.c:1374`).
        self.particle_flags = 0;
        self.update_button_flags(input);

        let (stick_x, stick_y, stick_mag) = input.analog();
        self.stick_x = stick_x;
        self.stick_y = stick_y;
        self.controller_stick_mag = stick_mag;

        // La respuesta del stick es CUADRÁTICA, no lineal: se normaliza a 64, se eleva al
        // cuadrado y se reescala. Con el stick a medias eso da un cuarto de la magnitud, no
        // la mitad — es lo que permite caminar despacio con precisión, y una rampa lineal
        // haría que Mario corriera casi a tope en cuanto se toca el stick.
        let normalizado = stick_mag / 64.0;
        let mag = (normalizado * normalizado) * 64.0;
        self.intended_mag = mag / 2.0;

        if self.intended_mag > 0.0 {
            // `-stick_y` porque el eje Y del mando crece hacia arriba y el eje Z del mundo
            // crece hacia el otro lado. Sin la negación Mario camina hacia el jugador
            // cuando el stick pide alejarse.
            self.camera_yaw = cam_yaw.0;
            let stick_angle = Angle(atan2s(-stick_y, stick_x));
            self.intended_yaw = cam_yaw.wrapping_add(stick_angle);
            self.input |= stationary::input_flags::NONZERO_ANALOG;
        } else {
            // Sin stick el rumbo pretendido sigue al de la cara. Si se dejara el valor
            // anterior, soltar el stick y volver a moverse arrancaría con el rumbo viejo.
            self.intended_yaw = self.face_angle.0;
        }

        if (self.input
            & (stationary::input_flags::NONZERO_ANALOG | stationary::input_flags::A_PRESSED))
            == 0
        {
            self.input |= stationary::input_flags::UNKNOWN_5;
        }

        if self.wall_kick_timer > 0 {
            self.wall_kick_timer -= 1;
        }
        if self.double_jump_timer > 0 {
            self.double_jump_timer -= 1;
        }
    }

    /// Flags que vienen de los botones.
    ///
    /// Equivalente a `update_mario_button_inputs`. A y B miran el flanco de pulsación; Z
    /// mira si está mantenido, y por eso agacharse aguanta mientras Z siga abajo.
    ///
    /// # Flags pendientes
    ///
    /// `FIRST_PERSON` depende del modo de cámara y `STOMPED` lo pone el código de daño.
    /// Ninguno se inventa: quedan a cero, así que su rama nunca dispara.
    fn update_button_flags(&mut self, input: &ControllerState) {
        use stationary::input_flags as f;

        if input.just_pressed(buttons::A) {
            self.input |= f::A_PRESSED;
        }
        if input.held(buttons::A) {
            self.input |= f::A_DOWN;
        }
        if input.just_pressed(buttons::B) {
            self.input |= f::B_PRESSED;
        }
        if input.held(buttons::Z) {
            self.input |= f::Z_DOWN;
        }
        if input.just_pressed(buttons::Z) {
            self.input |= f::Z_PRESSED;
        }
    }

    /// Flags que vienen de dónde está Mario. Necesita el suelo ya resuelto.
    ///
    /// Equivalente a la parte de `update_mario_geometry_inputs` que toca `m->input`.
    fn update_geometry_flags(&mut self) {
        if self.floor.is_some()
            && self.pos.y > self.water_level - 40.0
            && moving::floor_is_slippery(
                self.floor_info.class,
                self.floor_info.normal_y,
                self.terrain_is_slide,
            )
        {
            self.input |= stationary::input_flags::ABOVE_SLIDE;
        }

        // Solo se está "fuera del suelo" si HAY suelo: la referencia ni entra en esta
        // comprobación cuando no lo hay. Parece al revés de lo esperado, pero quien cae al
        // vacío pasa a caída libre por el resultado del paso de tierra, no por este flag.
        if self.floor.is_some() && self.pos.y > self.floor_height + step::AIRBORNE_THRESHOLD {
            self.input |= stationary::input_flags::OFF_FLOOR;
        }

        // Igual que el anterior, **dentro de la rama con suelo**: la referencia mete los dos en
        // el mismo `if (m->floor != NULL)` y su rama sin suelo no pone ninguna bandera, solo
        // dispara la muerte por caída.
        //
        // El umbral es de diez unidades y no de cien. Ver `input_flags::IN_WATER`: el de cien es
        // el de la zambullida, y son dos cosas distintas.
        if self.floor.is_some() && self.pos.y < self.water_level - water::IN_WATER_DEPTH {
            self.input |= stationary::input_flags::IN_WATER;
        }
    }

    /// Ejecuta la física de Mario para un frame.
    /// Vuelca el estado a la forma que consumen los pasos de tierra y aire.
    pub(crate) fn to_step_state(&self) -> StepState {
        StepState {
            pos: self.pos,
            vel: self.vel,
            face_yaw: self.face_angle.0 .0,
            floor_height: self.floor_height,
            floor_normal_y: self.floor_info.normal_y,
            floor: self.floor,
            wall: self.wall,
            ceil: self.ceil,
            ceil_height: self.ceil_height,
            ceil_hangable: self.ceil_is_hangable,
        }
    }

    /// Aplica de vuelta el resultado de un paso.
    pub(crate) fn apply_step_state(&mut self, st: StepState) {
        self.pos = st.pos;
        self.vel = st.vel;
        self.face_angle.0 = Angle(st.face_yaw);
        self.floor_height = st.floor_height;
        self.floor_info.normal_y = st.floor_normal_y;
        self.floor = st.floor;
        self.wall = st.wall;
        self.ceil = st.ceil;
        self.ceil_height = st.ceil_height;
    }

    /// Avanza a Mario un frame de simulación.
    ///
    /// # Ya no integra la posición a mano
    ///
    /// Una versión anterior hacía `pos += vel` y luego pegaba la Y al suelo. Eso no es lo
    /// que hace la referencia y no puede serlo: sin los **cuartos de paso**, Mario atraviesa
    /// paredes finas a velocidad alta, y sin la colisión de paredes no hay nada que lo
    /// empuje fuera de la geometría.
    ///
    /// Ahora el movimiento lo resuelven `perform_ground_step` y `perform_air_step`, que
    /// consultan suelo, techo y paredes cuatro veces por frame y escriben la posición ellos
    /// mismos.
    pub fn step(&mut self, grid: &SpatialCollisionGrid) {
        // El reloj de animación se abre una vez por frame. Avanzarlo es cosa de cada acción,
        // que fija la suya; esto solo permite que el avance vuelva a ocurrir.
        self.anim.begin_frame();
        self.visual_anim.begin_frame();
        self.step_sfx_pending = false;
        self.pss_timer_event = 0;

        // El suelo se resuelve antes de decidir el grupo: la normal escala el avance en
        // pendientes y el paso de tierra la necesita ya cargada.
        self.refresh_floor(grid);

        // La geometría cierra los flags de entrada: los botones y el stick ya entraron en
        // `update_inputs`, pero esto necesitaba el suelo del párrafo anterior.
        self.update_geometry_flags();

        // `mario_handle_special_floors` (`src/game/mario.c:1705`, `interaction.c:1858-1892`,
        // `NIV-28`): DEBE ejecutarse aquí, sobre el par coherente `(floor_height, floor_info)` de
        // `refresh_floor`, ANTES del bucle de acciones (que modifica `floor_height` al pisar una
        // plataforma o agarrar un borde sin recalcular `floor_info.surface_type`).
        self.handle_special_floors();

        // Sin suelo NO se ejecuta ninguna acción (`mario.c:1367`: `level_trigger_warp(m, WARP_OP_DEATH)`).
        if self.floor.is_none() {
            let _ = self
                .warp
                .trigger(crate::level::warp::WarpOp::Death, self.num_lives);
            self.requests.warp = self.warp.tick();
            return;
        }

        // Una acción que cancela vuelve a despachar EN EL MISMO FRAME.
        //
        // No es un detalle: estando parado y empujando el stick, la cancelación pasa a
        // caminar y el paso de caminar se ejecuta ya, en ese frame. Si se dejara para el
        // siguiente, cada cambio de acción perdería un frame de movimiento y todo el juego
        // iría un frame por detrás de la referencia.
        //
        // El original lo comenta como posible cuelgue si dos acciones se cancelaran
        // mutuamente, y confía en que no ocurra. Aquí no se puede confiar: un cuelgue en el
        // ESP32 es un reinicio por watchdog. El límite corta el ciclo y deja a Mario en una
        // acción válida, que es degradar en vez de morir.
        // Las muertes se despachan aparte. No tienen grupo propio y su lógica es la misma
        // para todas —animación y frame de aviso—, así que no encajan en ninguna rama del
        // despacho normal. Y una vez muerto, Mario no vuelve: no entra en el bucle.
        if self.action == death::ids::QUICKSAND_DEATH {
            let frame = self
                .set_animation(death::anims::DYING_IN_QUICKSAND)
                .unwrap_or(0);
            if frame < death::QUICKSAND_START_FRAME {
                self.anim.frame = death::QUICKSAND_START_FRAME;
                self.visual_anim.frame = death::QUICKSAND_START_FRAME;
            }
            if death::quicksand_death_step(&mut self.quicksand_depth)
                && self
                    .warp
                    .trigger(crate::level::warp::WarpOp::Death, self.num_lives)
            {
                self.invinc_timer = 0;
            }
            self.forward_vel = 0.0;
            self.vel = Vec3f::ZERO;
            self.pos.y = self.floor_height - self.quicksand_depth;
            self.update_health();
            self.requests.warp = self.warp.tick();
            return;
        }

        if death::death_action(self.action).is_some() {
            self.step_death();
            self.update_health();
            self.requests.warp = self.warp.tick();
            return;
        }

        // Arenas movedizas instantáneas, corrientes de arena y viento horizontal/vertical antes del despacho.
        self.apply_pre_step_environment(grid);
        if self.action == death::ids::QUICKSAND_DEATH {
            self.update_health();
            self.requests.warp = self.warp.tick();
            return;
        }

        let mut vueltas = 0_u8;
        while self.dispatch_action(grid) {
            vueltas += 1;
            if vueltas >= MAX_ACTION_SHIFTS_PER_FRAME {
                break;
            }
        }

        // `geo_mario_tilt_torso` (`src/game/mario_misc.c:385-388`): anula `torsoAngle` fuera de
        // caminata, deslizamiento sentado y surf sobre caparazón.
        let conserva_torso = matches!(
            self.config_action(),
            actions::ACT_WALKING | moving::ids::BUTT_SLIDE
        ) || self.action == full_actions::catalog::ACT_RIDING_SHELL_GROUND;
        if !conserva_torso {
            self.torso_angle = [0, 0, 0];
        }
        if self.config_action() != actions::ACT_WALKING {
            self.walking_pitch = 0;
        }
        if !self.visual_anim.advanced_this_frame {
            self.sync_fallback_animation();
        }

        // La salud se actualiza al FINAL del frame, tras el bucle de despacho, como en la
        // referencia. Es lo que gasta los contadores de daño y curación: sin esto un golpe
        // subía el contador y nadie lo bajaba nunca.
        self.update_health();
        self.requests.warp = self.warp.tick();
        self.gfx_pos = self.pos;

        if self.invinc_timer > 0 {
            self.invinc_timer -= 1;
        }
    }

    /// Equivalente exacto a `mario_handle_special_floors` (`src/game/interaction.c:1858-1892`):
    /// planos de muerte (`0x0A`), pozos de viento vertical (`0x38`), suelos de warp (`0x32`, p. ej.
    /// barco hundido de JRB, volcán de LLL, pirámide de SSL, foso drenado de VCutM y cueva de THI),
    /// bandas de cronómetro de `PSS` (`0x33`/`0x34`) y lava (`0x01`).
    fn handle_special_floors(&mut self) {
        use crate::collision::SurfaceType as S;

        if (self.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_CUTSCENE {
            return;
        }
        if self.floor.is_none() {
            return;
        }

        match self.floor_type {
            S::DEATH_PLANE | S::VERTICAL_WIND if self.pos.y < self.floor_height + 2_048.0 => {
                let _ = self
                    .warp
                    .trigger(crate::level::warp::WarpOp::WarpFloor, self.num_lives);
            }
            S::WARP => {
                let _ = self
                    .warp
                    .trigger(crate::level::warp::WarpOp::WarpFloor, self.num_lives);
            }
            S(0x33) => {
                // `SURFACE_TIMER_START` (`interaction.c:1876`).
                self.pss_timer_event = 1;
            }
            S(0x34) => {
                // `SURFACE_TIMER_END` (`interaction.c:1880`).
                self.pss_timer_event = 2;
            }
            _ => {}
        }

        if (self.action
            & (actions::ACT_FLAG_AIR
                | water::action_flags::SWIMMING
                | water::action_flags::METAL_WATER))
            == 0
            && !self.riding_shell
            && self.floor_type == S::BURNING
            && self.pos.y < self.floor_height + 10.0
        {
            if !self.metal_cap {
                self.hurt_counter =
                    self.hurt_counter
                        .saturating_add(if self.cap_on_head { 12 } else { 18 });
            }
            self.held = None;
            self.set_action(full_actions::catalog::ACT_LAVA_BOOST);
        }
    }

    /// Resuelve paredes, suelo, techo y agua bajo Mario (`update_mario_geometry_inputs`, `mario.c:1314-1368`).
    fn refresh_floor(&mut self, grid: &SpatialCollisionGrid) {
        if !grid.surfaces().is_empty() {
            let w1 = grid.find_wall_collisions(self.pos, 60.0, 50.0);
            self.pos.x = w1.pos.x;
            self.pos.z = w1.pos.z;
            let w2 = grid.find_wall_collisions(self.pos, 30.0, 24.0);
            self.pos.x = w2.pos.x;
            self.pos.z = w2.pos.z;
        }

        let mut floor_hit = grid.find_floor(self.pos);
        if floor_hit.is_none()
            && !grid.surfaces().is_empty()
            && (self.pos - self.gfx_pos).length_squared() <= 400.0 * 400.0
        {
            self.pos = self.gfx_pos;
            floor_hit = grid.find_floor(self.pos);
        }

        if let Some(wl) = self.env_water_level {
            self.water_level = wl;
        } else if let Some((carpeta, area)) = self.area_de_agua {
            self.water_level =
                rm64_assets::collision::find_water_level(carpeta, area, self.pos.x, self.pos.z);
        }

        match floor_hit {
            Some(hit) => {
                self.floor_height = hit.height;
                self.floor = Some(hit.surface);
                self.floor_type = hit.surface_type;

                // Todo lo derivado del suelo se calcula AQUÍ y solo aquí.
                //
                // El rumbo de máxima pendiente sale de las componentes horizontales de la
                // normal — `atan2s(z, x)`, el mismo orden que en el resto del proyecto — y
                // la inclinación es su módulo. Cuanto más tumbada la normal, más empuja.
                self.floor_info = moving::FloorInfo {
                    class: moving::floor_class(hit.surface_type, self.terrain_is_slide),
                    normal_y: hit.normal.y,
                    steepness: libm::sqrtf(
                        hit.normal.x * hit.normal.x + hit.normal.z * hit.normal.z,
                    ),
                    angle: atan2s(hit.normal.z, hit.normal.x),
                    is_slow: hit.surface_type == crate::collision::SurfaceType::SLOW,
                    terrain_is_slide: self.terrain_is_slide,
                };
                if let Some(ch) =
                    grid.find_ceil(Vec3f::new(self.pos.x, hit.height + 80.0, self.pos.z))
                {
                    self.ceil = Some(ch.surface);
                    self.ceil_height = ch.height;
                    self.ceil_is_hangable = grid
                        .surface(ch.surface)
                        .is_some_and(|s| s.surface_type == crate::collision::SurfaceType::HANGABLE);
                } else {
                    self.ceil = None;
                    self.ceil_height = step::CELL_HEIGHT_LIMIT;
                    self.ceil_is_hangable = false;
                }
            }
            None => {
                self.floor_height = step::FLOOR_LOWER_LIMIT;
                self.floor = None;
                self.floor_type = crate::collision::SurfaceType::DEFAULT;
                self.floor_info = moving::FloorInfo {
                    normal_y: 0.0,
                    terrain_is_slide: self.terrain_is_slide,
                    ..moving::FloorInfo::default()
                };
            }
        }
    }

    /// Coloca a Mario en un punto de aparición.
    ///
    /// Equivalente a `init_mario_after_warp` seguido de `init_mario` y
    /// `set_mario_initial_action`. Devuelve si llegó a colocarlo.
    ///
    /// # El orden es la semántica, tres veces
    ///
    /// **La puerta gira antes de apartarse.** Si el aviso trae el bit de vuelta, primero se
    /// le da media vuelta a Mario y el desplazamiento de trescientas unidades usa el ángulo
    /// ya girado. Al revés saldría del mismo lado de la puerta, dentro de ella.
    ///
    /// **El suelo se busca con la posición ya escrita, y luego sube a Mario.** La altura del
    /// nodo no es necesariamente la altura final: si el objeto está enterrado, Mario aparece
    /// sobre el suelo y no dentro. Buscar el suelo antes de mover dejaría el de donde venía.
    ///
    /// **El agua decide antes que el tipo de aparición.** La inicialización pone reposo o
    /// reposo acuático mirando la altura, y solo después el tipo de aparición pisa esa
    /// decisión —si tiene con qué—. Por eso un comportamiento que no está en la tabla deja a
    /// Mario flotando en vez de de pie: la acción provisional se queda.
    ///
    /// El nivel del agua se pide con una función y no con un valor porque **hay que
    /// consultarlo en la posición final**, y la posición final no se conoce hasta después del
    /// ajuste de puerta.
    ///
    /// # Lo que no se reinicia
    ///
    /// Salud, vidas, monedas y estrellas **sobreviven al aviso**. Cruzar una puerta con dos
    /// sectores de vida deja a Mario con dos sectores de vida. La referencia solo los toca al
    /// cargar una partida.
    pub fn place_at_spawn(
        &mut self,
        spawn: &SpawnPointData,
        warp_arg: u32,
        grid: &SpatialCollisionGrid,
        water_at: impl Fn(f32, f32) -> f32,
    ) -> bool {
        // Sin inicializar, la referencia se salta el bloque entero. Es lo que impide que
        // cargar una partida coloque a Mario dos veces.
        if self.action == spawn_ids::ACT_UNINITIALIZED {
            return false;
        }

        let (pos, yaw) = if spawn.spawn_type == spawn::types::DOOR_WARP {
            spawn::door_adjust(spawn.pos, spawn.yaw, warp_arg)
        } else {
            (spawn.pos, spawn.yaw)
        };

        // **El agua se consulta con la posición ya ajustada.** La referencia mueve
        // `startPos` en el ajuste de puerta y solo después busca el nivel del agua a partir
        // de ella. Consultándola antes, una puerta que aparte a Mario trescientas unidades
        // hacia el agua —o fuera de ella— leería la caja equivocada.
        let water_level = water_at(f32::from(pos.0), f32::from(pos.2));

        // --- Inicialización, en el orden de la referencia. ---
        self.face_angle = (Angle(yaw), Angle(0), Angle(0));
        self.slide_yaw = yaw;
        self.angle_vel_pitch = 0;
        self.angle_vel_yaw = 0;

        self.pos = Vec3f::new(f32::from(pos.0), f32::from(pos.1), f32::from(pos.2));
        self.gfx_pos = self.pos;
        self.vel = Vec3f::ZERO;
        self.forward_vel = 0.0;
        self.visible = true;
        self.quicksand_depth = 0.0;
        self.riding_shell = false;

        self.refresh_floor(grid);
        if self.pos.y < self.floor_height {
            self.pos.y = self.floor_height;
        }

        self.water_level = water_level;

        self.action_timer = 0;
        self.invinc_timer = 0;
        self.hurt_counter = 0;
        self.heal_counter = 0;
        self.held = None;
        self.peak_height = self.pos.y;

        // La gorra vuelve a la cabeza y las especiales se pierden. Es **asignación**, no
        // unión: aparecer con la gorra metálica puesta al salir de su caverna sería
        // permanente, porque nada más la quita.
        self.cap_on_head = true;
        self.metal_cap = false;

        // Acción provisional por agua, asignada directa y sin pasar por `set_action`: la
        // referencia escribe el campo. Pasando por el fijador se dispararían los efectos de
        // grupo, que aquí no toca.
        self.action = if self.pos.y <= water_level - water::PLUNGE_DEPTH {
            actions::ACT_WATER_IDLE
        } else {
            actions::ACT_IDLE
        };
        self.action_arg = 0;

        // --- Y ahora sí, la acción del tipo de aparición, si la tiene. ---
        if let Some((accion, arg)) = spawn::initial_action(spawn.spawn_type, warp_arg) {
            self.set_action(accion);
            self.action_arg = arg;
        }

        true
    }

    /// Para a Mario en seco y lo pega al suelo.
    ///
    /// Equivalente a `stop_and_set_height_to_floor`. El orden es el de la referencia: la
    /// velocidad se anula **antes** de reposicionar.
    ///
    /// **Pega la altura al suelo sin comprobar nada**, y el propio original lo señala como
    /// causa de hundimientos: sobre una plataforma que se mueve hacia abajo, Mario la sigue
    /// atravesando. Es un bug de 1996 y hay que replicarlo.
    fn stop_and_set_height_to_floor(&mut self) {
        let mut mv = self.to_move_state();
        moving::set_forward_vel(&mut mv, 0.0);
        self.apply_move_state(mv);

        self.vel.y = 0.0;
        self.pos.y = self.floor_height;
    }

    /// Si Mario está bajo la superficie, lo zambulle. Devuelve si la acción cambió.
    ///
    /// # Es la primera comprobación de cada grupo, y por eso está aquí y no en cada acción
    ///
    /// La referencia abre `check_common_stationary_cancels`, `_moving_`, `_airborne_`,
    /// `_object_` y `_automatic_` con exactamente esta línea, antes que el aplastamiento, antes
    /// que la muerte y antes que nada. Los cinco despachadores hacen lo mismo, así que aquí es
    /// una función a la que llaman los tres grupos que RM64 despacha.
    ///
    /// **El grupo de escena no la llama, y es deliberado.** `mario_execute_cutscene_action` no
    /// tiene cancelaciones comunes: las dos acciones de aparición que sí miran el agua
    /// —`act_spawn_spin_airborne` y `act_spawn_no_spin_airborne`— la comprueban ellas mismas, y
    /// así ya está. Ponerla en el despachador haría que una escena de salida se zambullera al
    /// cruzar una caja de agua.
    ///
    /// El grupo sumergido tampoco: ya está dentro.
    ///
    /// # El orden importa dentro del propio grupo
    ///
    /// Va **antes** de que el grupo estacionario ponga las velocidades a cero. Zambullirse
    /// divide la velocidad hacia adelante entre cuatro y la vertical entre dos —entrar rápido
    /// en el agua deja a Mario bajando rápido—, así que ponerlas a cero primero convertiría
    /// cualquier zambullida en una caída desde parado.
    fn check_water_plunge(&mut self) -> bool {
        if self.pos.y < self.water_level - water::PLUNGE_DEPTH {
            self.set_water_plunge_action();
            return true;
        }
        false
    }

    /// Zambulle a Mario. Equivalente a `set_water_plunge_action`.
    ///
    /// # Divide, no reinicia
    ///
    /// La velocidad hacia adelante se parte en cuatro y la vertical en dos: entrar rápido en
    /// el agua deja a Mario bajando rápido. Ponerlas a cero haría que zambullirse desde
    /// cualquier altura se sintiera igual.
    ///
    /// El cabeceo se conserva **solo buceando**; en cualquier otra acción se endereza.
    fn set_water_plunge_action(&mut self) {
        self.forward_vel /= 4.0;
        self.vel.y /= 2.0;
        self.pos.y = self.water_level - water::PLUNGE_DEPTH;

        self.face_angle.2 = Angle(0);
        self.angle_vel_pitch = 0;
        self.angle_vel_yaw = 0;

        if self.action & actions::ACT_FLAG_DIVING == 0 {
            self.face_angle.1 = Angle(0);
        }

        self.set_action(actions::ACT_WATER_PLUNGE);
    }

    /// Un frame del grupo de escena.
    ///
    /// Equivalente a `mario_execute_cutscene_action`. Devuelve si hay que volver a despachar.
    ///
    /// # Lo que este grupo NO comprueba
    ///
    /// Ni hundimiento, ni aplastamiento, ni salud, ni viento vertical, ni pendiente. El
    /// despachador de la referencia solo tiene una guarda propia —la arena movediza
    /// instantánea— y ninguna de las que llevan los demás grupos. Es lo que permite que una
    /// escena de salida atraviese un suelo de muerte sin volver a morirse.
    fn step_cutscene(&mut self, grid: &SpatialCollisionGrid) -> bool {
        if let Some(cfg) = cutscene::launch(self.action) {
            return self.step_launch(grid, *cfg);
        }

        if let Some(cfg) = cutscene::spawn_landing(self.action) {
            return self.step_spawn_landing(cfg);
        }

        match self.action {
            cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG => self.step_exit_land_save_dialog(grid),
            cutscene::exits::ACT_READING_AUTOMATIC_DIALOG => self.step_reading_automatic_dialog(),
            spawn_ids::ACT_SPAWN_SPIN_AIRBORNE => self.step_spawn_spin_airborne(grid),
            spawn_ids::ACT_TELEPORT_FADE_IN => self.step_teleport_fade_in(),
            spawn_ids::ACT_WARP_DOOR_SPAWN => self.step_warp_door_spawn(),
            cutscene::door_ids::ACT_PULLING_DOOR | cutscene::door_ids::ACT_PUSHING_DOOR => {
                self.step_going_through_door()
            }
            cutscene::door_ids::ACT_ENTERING_STAR_DOOR => self.step_entering_star_door(),
            cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR => {
                let bandera = self.used_door.map_or(0, |p| {
                    objects::door_interact::door_save_flag(p.param, p.x, self.pos.y)
                });
                self.step_unlocking_star_door(bandera)
            }
            cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR => self.step_unlocking_key_door(),
            _ => {
                if let Some(cancel) = full_actions::try_step_extended_cutscene(self, grid) {
                    return cancel;
                }
                self.stop_and_set_height_to_floor();
                false
            }
        }
    }

    /// Lanza a Mario y espera a que aterrice.
    ///
    /// Equivalente a `launch_mario_until_land` con los efectos que cada acción le cuelga.
    ///
    /// # El orden dentro del frame
    ///
    /// La espera corta esconde a Mario y **termina el frame ahí**; la larga lo deja visible y
    /// congelado pero deja correr todo lo demás. Después: velocidad, animación, paso aéreo, y
    /// solo si aterrizó, el cambio de acción y sus efectos. Los efectos por frame van al
    /// final, **sobre la acción ya cambiada** si hubo cambio.
    fn step_launch(&mut self, grid: &SpatialCollisionGrid, cfg: cutscene::Launch) -> bool {
        // La espera escondida sale del frame antes que nada.
        if cfg.hidden_wait {
            if self.action_timer < cfg.wait {
                self.action_timer += 1;
                self.visible = false;
                return false;
            }
            self.action_timer += 1;
        }

        let lanzando = if cfg.hidden_wait {
            true
        } else if self.action_timer < cfg.wait {
            // La espera visible cuenta pero no lanza. El cortocircuito de la referencia hace
            // que durante esos frames no haya ni velocidad, ni animación, ni gravedad: Mario
            // se queda literalmente parado en el aire.
            self.action_timer += 1;
            false
        } else {
            self.action_timer += 1;
            true
        };

        let mut aterrizo = false;
        if lanzando {
            let mut mv = self.to_move_state();
            moving::set_forward_vel(&mut mv, cfg.forward_vel);
            self.apply_move_state(mv);

            self.set_animation(cfg.anim);

            let mut st = self.to_step_state();
            let resultado = air::perform_air_step(&mut st, grid, 0);
            self.apply_step_state(st);

            if self.vel.y >= 0.0 {
                self.peak_height = self.pos.y;
            }
            let gravedad = step::GravityContext {
                action: self.action,
                a_down: false,
                unknown_08: false,
                wing_cap: false,
                getting_blown_gravity: 0.0,
            };
            self.vel.y = step::apply_gravity(&gravedad, self.vel.y);

            aterrizo = resultado == step::AirStep::Landed;
            if aterrizo {
                self.set_action(cfg.end_action);
            }
        }

        if aterrizo {
            if cfg.costs_life {
                self.num_lives -= 1;
            }
            if cfg.heal_on_land != 0 {
                self.heal_counter = cfg.heal_on_land;
            }
            if cfg.arg_one_on_land {
                // Después del cambio de acción, que ya puso el argumento a cero.
                self.action_arg = 1;
            }
            if cfg.stop_on_land {
                let mut mv = self.to_move_state();
                moving::set_forward_vel(&mut mv, 0.0);
                self.apply_move_state(mv);
            }
        }

        // Efectos por frame, fuera del bloque de aterrizaje.
        if cfg.dying {
            self.health = cutscene::DYING_HEALTH;
        }
        if cfg.hidden_wait {
            self.visible = true;
        }

        // El agua se mira **después** del paso en la única acción que la mira aquí, y
        // sobrescribe el aterrizaje si los dos ocurren el mismo frame.
        if cfg.water_after && self.pos.y < self.water_level - water::PLUNGE_DEPTH {
            self.set_water_plunge_action();
        }

        false
    }

    /// Un frame de aterrizaje de aparición.
    ///
    /// Las dos variantes hacen las mismas tres cosas en órdenes distintos. Ver
    /// [`cutscene::SpawnLanding`].
    fn step_spawn_landing(&mut self, cfg: cutscene::SpawnLanding) -> bool {
        if cfg.settle_first {
            self.stop_and_set_height_to_floor();
        }

        self.set_animation(animation::ids::GENERAL_LAND);

        if !cfg.settle_first {
            self.stop_and_set_height_to_floor();
        }

        if self.is_anim_at_end() {
            self.set_action(actions::ACT_IDLE);
        }

        false
    }

    /// Un frame de aparición cayendo con giro.
    ///
    /// # El agua va primero, y es lo único de todo el grupo que cancela
    ///
    /// Apareciendo sobre agua, esta acción se corta antes del paso y devuelve a la zambullida
    /// **volviendo a despachar el mismo frame**. Las otras trece terminan siempre el frame.
    ///
    /// # Y el giro se para de una vez para siempre
    ///
    /// Mario gira mientras esté a más de trescientas unidades del suelo. En cuanto baja de
    /// ahí, el estado queda marcado y **no vuelve a girar aunque suba**: es un pestillo de un
    /// solo sentido, no una comprobación de altura por frame.
    fn step_spawn_spin_airborne(&mut self, grid: &SpatialCollisionGrid) -> bool {
        if self.pos.y < self.water_level - water::PLUNGE_DEPTH {
            self.set_water_plunge_action();
            return true;
        }

        let mut mv = self.to_move_state();
        moving::set_forward_vel(&mut mv, self.forward_vel);
        self.apply_move_state(mv);

        let mut st = self.to_step_state();
        let resultado = air::perform_air_step(&mut st, grid, 0);
        self.apply_step_state(st);

        if self.vel.y >= 0.0 {
            self.peak_height = self.pos.y;
        }
        let gravedad = step::GravityContext {
            action: self.action,
            a_down: false,
            unknown_08: false,
            wing_cap: false,
            getting_blown_gravity: 0.0,
        };
        self.vel.y = step::apply_gravity(&gravedad, self.vel.y);

        // Al aterrizar cambia de acción **sin salir de la función**: el bloque de animación de
        // abajo se ejecuta sobre la acción nueva y con su estado ya reseteado.
        if resultado == step::AirStep::Landed {
            self.set_action(spawn_ids::ACT_SPAWN_SPIN_LANDING);
        }

        if self.action_state == 0 && self.pos.y - self.floor_height > cutscene::SPIN_MIN_HEIGHT {
            self.set_animation(animation::ids::FORWARD_SPINNING);
        } else {
            self.action_state = 1;
            self.set_animation(animation::ids::GENERAL_FALL);
        }

        false
    }

    /// Un frame de aparición por teletransporte.
    ///
    /// # Treinta y tres frames, no treinta y dos
    ///
    /// El contador se compara **antes** de incrementarse, así que la transición cae en el
    /// frame en que entra valiendo treinta y dos: el trigésimo tercero. Y es una **igualdad**:
    /// un contador que se saltara ese valor no terminaría nunca.
    ///
    /// La opacidad sube de ocho en ocho durante los treinta y dos primeros —cero, ocho,
    /// dieciséis… hasta doscientos cuarenta y ocho—; en el frame de la transición ya no se
    /// toca. Es función del contador, así que no hace falta guardarla.
    fn step_teleport_fade_in(&mut self) -> bool {
        self.set_animation(animation::ids::FIRST_PERSON);

        // La opacidad del fundido no se guarda: es `contador << 3` y quien dibuje puede
        // calcularla cuando exista la capa de render. Guardarla ahora sería estado que nadie
        // lee y que habría que mantener sincronizado a mano.

        let previo = self.action_timer;
        self.action_timer += 1;

        if previo == cutscene::TELEPORT_FADE_FRAMES {
            // **No usa la zambullida**: solo cambia de acción. Ni reposiciona, ni divide
            // velocidades. Aparecer nadando por teletransporte no se siente como caer al agua.
            if self.pos.y < self.water_level - water::PLUNGE_DEPTH {
                self.set_action(actions::ACT_WATER_IDLE);
            } else {
                self.set_action(actions::ACT_IDLE);
            }
        }

        // Y esto se ejecuta igual, **sobre la acción nueva**, incluso si acaba de pasar a
        // flotar: la referencia no sale de la función tras cambiar.
        self.stop_and_set_height_to_floor();

        false
    }

    /// Un frame cruzando una puerta.
    ///
    /// Equivalente a `act_going_through_door`. Devuelve siempre `false`.
    ///
    /// # Mario queda clavado en el centro de la puerta
    ///
    /// Cada frame se le reescriben el rumbo y las coordenadas horizontales **desde el objeto
    /// puerta**, y solo después se le suma el desplazamiento de la animación. No camina: la
    /// animación lo lleva.
    ///
    /// # Y el aviso se dispara en el frame diecisiete, no al acabar
    ///
    /// Con el bit de aviso puesto, la rama del final de animación **ni se evalúa** —es una
    /// cadena `if`/`else`— y la acción no termina por sí misma: se la lleva el aviso.
    fn step_going_through_door(&mut self) -> bool {
        let tirando = self.action_arg & objects::door_interact::arg::PULL != 0;

        if self.action_timer == 0 {
            // La bandera se le escribe a la puerta en el primer frame, y es apertura entera:
            // la de media apertura es la de aparecer al otro lado, no la de cruzar.
            self.requests.door_open = Some(if tirando {
                objects::door::flags::OPEN_PULL
            } else {
                objects::door::flags::OPEN_PUSH
            });
        }

        // **La animación se fija cada frame, no solo en el primero.** La referencia la fija
        // una vez porque allí el reloj avanza en el dibujado; aquí avanza al fijarla, así que
        // fijarla una sola vez la dejaría clavada y la acción no terminaría nunca. Volver a
        // fijar la misma es inocuo: solo reinicia si cambia el identificador.
        self.set_animation(if tirando {
            animation::ids::PULL_DOOR_WALK_IN
        } else {
            animation::ids::PUSH_DOOR_WALK_IN
        });

        if let Some(puerta) = self.used_door {
            self.face_angle.0 = Angle(puerta.yaw);
            self.pos.x = puerta.x;
            self.pos.z = puerta.z;
        }

        self.update_mario_pos_for_anim();
        self.stop_and_set_height_to_floor();

        if self.action_arg & objects::door_interact::arg::WARP != 0 {
            if self.action_timer == DOOR_WARP_FRAME {
                self.warp
                    .trigger(crate::level::warp::WarpOp::WarpDoor, self.num_lives);
                self.warp.arg = self.action_arg;
                if matches!(self.warp.node, crate::level::warp::WarpNode::None) {
                    if let Some(puerta) = self.used_door {
                        self.warp.node = crate::level::warp::WarpNode::Id(puerta.param & 0x3F);
                    }
                }
            }
        } else if self.is_anim_at_end() {
            // **El bit de empujar da media vuelta aquí también.** Cruzando una puerta normal
            // Mario acaba mirando al otro lado, sin que haya aviso ninguno de por medio.
            if self.action_arg & objects::door_interact::arg::PUSH != 0 {
                self.face_angle.0 = Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
            }
            self.set_action(actions::ACT_IDLE);
        }

        self.action_timer += 1;

        false
    }

    /// Un frame entrando por una puerta de estrella.
    ///
    /// Equivalente a `act_entering_star_door`. Devuelve siempre `false`.
    ///
    /// # Mario se acerca a un sitio calculado, no camina hacia él
    ///
    /// En el primer frame se calcula un punto a **ciento cincuenta unidades** de la puerta y
    /// se guarda **un veinteavo** del camino que falta. Los veinte frames siguientes suman ese
    /// paso fijo: al acabar, Mario está exactamente en el punto, sin haber comprobado nada por
    /// el camino.
    ///
    /// El ángulo de ese punto son **treinta grados** desde el rumbo de la puerta, y ciento
    /// cincuenta si el bit de empujar está puesto. No es media vuelta: es un arco que deja a
    /// Mario a un lado del vano en vez de en el eje.
    ///
    /// # Y el contador se incrementa dentro de la condición
    ///
    /// Post-incremento en el `if` del primer frame, así que **todas las comparaciones de abajo
    /// ven el valor ya subido**: en el frame N vale N+1. Es lo que hace que la acción dure
    /// cuarenta y ocho frames y salga en el cuarenta y siete.
    fn step_entering_star_door(&mut self) -> bool {
        let previo = self.action_timer;
        self.action_timer += 1;

        let puerta = self.used_door.unwrap_or(UsedDoor {
            x: self.pos.x,
            z: self.pos.z,
            yaw: self.face_angle.0 .0,
            param: 0,
            action: 0,
        });

        if previo == 0 {
            self.requests.door_open = Some(objects::door::flags::OPEN_PULL);

            let mut objetivo = puerta.yaw.wrapping_add(STAR_DOOR_APPROACH_ANGLE);
            if self.action_arg & objects::door_interact::arg::PUSH != 0 {
                objetivo = objetivo.wrapping_add(STAR_DOOR_FAR_SIDE_ANGLE);
            }

            let dx = puerta.x + STAR_DOOR_APPROACH_DIST * sins(objetivo) - self.pos.x;
            let dz = puerta.z + STAR_DOOR_APPROACH_DIST * coss(objetivo) - self.pos.z;

            self.star_door_step_x = dx / STAR_DOOR_APPROACH_FRAMES;
            self.star_door_step_z = dz / STAR_DOOR_APPROACH_FRAMES;

            self.face_angle.0 = Angle(atan2s(dz, dx));
        }

        if self.action_timer < STAR_DOOR_TURN_FRAMES {
            self.set_animation(animation::ids::FIRST_PERSON);
        } else if self.action_timer < STAR_DOOR_WALK_END {
            // Los veinte frames de acercamiento: paso fijo, calculado una vez.
            self.pos.x += self.star_door_step_x;
            self.pos.z += self.star_door_step_z;
            self.set_animation(animation::ids::WALKING);
        } else {
            // Y el último tramo va de frente por el vano, ya con el rumbo de la puerta.
            self.face_angle.0 = Angle(puerta.yaw);
            if self.action_arg & objects::door_interact::arg::PUSH != 0 {
                self.face_angle.0 = Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
            }

            self.pos.x += STAR_DOOR_THROUGH_SPEED * sins(self.face_angle.0 .0);
            self.pos.z += STAR_DOOR_THROUGH_SPEED * coss(self.face_angle.0 .0);
            self.set_animation(animation::ids::WALKING);
        }

        self.stop_and_set_height_to_floor();

        if self.action_timer == STAR_DOOR_TOTAL_FRAMES {
            self.set_action(actions::ACT_IDLE);
        }

        false
    }

    /// Un frame abriendo una puerta de estrella por primera vez.
    ///
    /// Equivalente a `act_unlocking_star_door`. Devuelve siempre `false`.
    ///
    /// # La posición está anclada, no acumulada
    ///
    /// Cada frame se reescriben las coordenadas horizontales desde lo que se guardó en el
    /// primer frame, y **solo después** se suma el desplazamiento de la animación. Mario no
    /// se mueve de donde estaba: la animación lo balancea sobre el sitio.
    fn step_unlocking_star_door(&mut self, save_flags: u32) -> bool {
        let puerta = self.used_door;

        match self.action_state {
            0 => {
                if let Some(p) = puerta {
                    self.face_angle.0 = Angle(p.yaw);
                }
                if self.action_arg & objects::door_interact::arg::PUSH != 0 {
                    self.face_angle.0 =
                        Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
                }
                // El ancla: aquí y solo aquí.
                self.star_door_anchor = (self.pos.x, self.pos.z);
                self.action_state = 1;
            }
            1 => {
                if self.is_anim_at_end() {
                    // Aquí aparece la estrella que abre la puerta.
                    self.action_state = 2;
                }
            }
            2 => {
                // Post-incremento: dispara cuando el valor previo era setenta, o sea en el
                // frame setenta y uno de este estado.
                let previo = self.action_timer;
                self.action_timer += 1;
                if previo == UNLOCK_STAR_HOLD_FRAMES {
                    self.action_state = 3;
                }
            }
            _ => {
                if self.is_anim_at_end() {
                    self.requests.set_save_flags(save_flags);
                    self.set_action(cutscene::exits::ACT_READING_AUTOMATIC_DIALOG);
                    self.action_arg = u32::from(STAR_DOOR_DIALOG);
                }
            }
        }

        // La animación se fija **cada frame** porque aquí el reloj avanza al fijarla. En la
        // referencia se fija una vez por estado y el reloj corre en el dibujado.
        self.set_animation(if self.action_state <= 2 {
            animation::ids::SUMMON_STAR
        } else {
            animation::ids::RETURN_STAR_APPROACH_DOOR
        });

        self.pos.x = self.star_door_anchor.0;
        self.pos.z = self.star_door_anchor.1;

        self.update_mario_pos_for_anim();
        self.stop_and_set_height_to_floor();

        false
    }

    /// Un frame abriendo una puerta con llave.
    ///
    /// Equivalente a `act_unlocking_key_door`. Devuelve siempre `false`.
    ///
    /// # La colocación usa coseno para X y seno para Z
    ///
    /// Al revés que el resto del fichero. No es un error de transcripción: está así en la
    /// referencia, y cambiarlo pondría a Mario a un lado de la puerta en vez de delante.
    ///
    /// Y va **antes** del volteo de media vuelta: la posición se calcula con el rumbo de la
    /// puerta y solo después se le da la vuelta a la cara.
    ///
    /// # Termina andando, no parado
    ///
    /// Abrir una puerta con llave deja a Mario **caminando** hacia ella. Es lo que hace que
    /// entre solo en vez de quedarse en el umbral.
    fn step_unlocking_key_door(&mut self) -> bool {
        if let Some(p) = self.used_door {
            self.face_angle.0 = Angle(p.yaw);

            // Coseno para X y seno para Z, con el rumbo **sin voltear**.
            self.pos.x = p.x + coss(p.yaw) * KEY_DOOR_STAND_DIST;
            self.pos.z = p.z + sins(p.yaw) * KEY_DOOR_STAND_DIST;
        }

        if self.action_arg & objects::door_interact::arg::PUSH != 0 {
            self.face_angle.0 = Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
        }

        // Ver la nota de la escena de estrella: el reloj avanza al fijar la animación.
        self.set_animation(animation::ids::UNLOCK_DOOR);

        self.update_mario_pos_for_anim();
        self.stop_and_set_height_to_floor();

        if self.is_anim_at_end() {
            // `act_unlocking_key_door` (`mario_actions_cutscene.c:802-811`, `GUA-01`):
            // `(usedObj->oBehParams2ndByte >> 6) & 3` vale `1` en la puerta de arriba y `2` en el sótano
            // (con respaldo directo a `p.param == 1` para pruebas unitarias aisladas).
            let es_puerta_arriba = self.used_door.is_some_and(|p| {
                let tipo = if p.param <= 2 {
                    p.param
                } else {
                    (p.param >> 6) & 0x03
                };
                tipo == 1
            });
            self.requests.set_save_flags(if es_puerta_arriba {
                objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR
            } else {
                objects::door_interact::save_flags::UNLOCKED_BASEMENT_DOOR
            });
            self.requests.clear_save_flags(if es_puerta_arriba {
                objects::door_interact::save_flags::HAVE_KEY_2
            } else {
                objects::door_interact::save_flags::HAVE_KEY_1
            });

            self.set_action(actions::ACT_WALKING);
        }

        self.action_timer += 1;

        false
    }

    /// Un frame de aparición tras cruzar una puerta.
    ///
    /// # Se queda hasta que la puerta termine
    ///
    /// La referencia sale de aquí cuando el objeto puerta vuelve a su acción cero. **Todavía
    /// no hay objetos puerta**, así que Mario se quedaría aquí para siempre; esperar es lo
    /// fiel, y el aviso de puerta no lo dispara nada del juego aún.
    fn step_warp_door_spawn(&mut self) -> bool {
        if self.action_state == 0 {
            // El primer frame marca el estado **antes** de pedirle nada a la puerta, y pide
            // según el bit cero del argumento: tirando o empujando. Es media apertura, no
            // entera: la puerta ya estaba abriéndose cuando Mario la cruzó.
            self.action_state = 1;

            self.requests.door_open = Some(if self.action_arg & 1 != 0 {
                objects::door::flags::WARP_PULL
            } else {
                objects::door::flags::WARP_PUSH
            });
        } else if self
            .used_door
            .map_or(objects::door::ACTION_CLOSED, |p| p.action)
            == objects::door::ACTION_CLOSED
        {
            // **No puede salir en su primer frame**: la comprobación va en el `else`, así que
            // ni se evalúa. Lo más pronto que sale es el segundo, y en la práctica son los
            // cuarenta que tarda la puerta en volver a cerrarse.
            let siguiente = if self.never_entered_castle && self.in_castle {
                cutscene::exits::ACT_READING_AUTOMATIC_DIALOG
            } else {
                actions::ACT_IDLE
            };
            self.set_action(siguiente);
            if siguiente == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG {
                self.action_arg = u32::from(CASTLE_ENTRY_DIALOG);
            }
        }

        // Y esto se ejecuta **después** del posible cambio de acción, todos los frames.
        self.set_animation(animation::ids::FIRST_PERSON);
        self.stop_and_set_height_to_floor();

        false
    }

    /// Un frame de la escena de salida de un curso con estrella.
    ///
    /// Equivalente a `act_exit_land_save_dialog`. Devuelve siempre `false`: esta acción nunca
    /// cancela.
    ///
    /// # Cuatro estados y un epílogo
    ///
    /// El primero decide cuál de los otros tres toca y **nunca llama al menú**; los otros tres
    /// celebran y lo consultan al final de su rama. El epílogo —darle media vuelta al modelo—
    /// va **fuera del selector**, así que corre en los cuatro y también con cualquier estado
    /// que no exista, porque el selector de la referencia no tiene rama por defecto.
    ///
    /// # Mario se queda aquí hasta que el jugador elija
    ///
    /// Hacen falta dos cosas: que la animación haya pasado del final **y** que haya una opción
    /// elegida. Como «pasada del final» es un `>=`, la animación se queda colgada en su último
    /// fotograma tantos frames como haga falta. No es un bloqueo: es la espera.
    fn step_exit_land_save_dialog(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // `stationary_ground_step` (`mario_actions_cutscene.c:1073`, `#19` `MAE-30` / `ES1-33`):
        // frena en seco toda velocidad residual del salto fuera del cuadro mientras el diálogo espera.
        let _ = self.stationary_ground_step(grid);

        match self.action_state {
            cutscene::exit_states::LANDING => {
                // La animación depende del argumento con el que se entró: la salida lanzada
                // lo pone a uno **después** de cambiar de acción, y es lo único que la
                // distingue de las otras dos.
                let anim = if self.action_arg == 0 {
                    animation::ids::GENERAL_LAND
                } else {
                    animation::ids::LAND_FROM_SINGLE_JUMP
                };
                self.set_animation(anim);

                if self.is_anim_past_end() {
                    // Cascada de asignaciones, no ramas excluyentes: **gana la última que se
                    // cumple**, así que la llave manda sobre la gorra.
                    self.action_state = cutscene::exit_states::CAP;
                    if !self.cap_on_head {
                        self.action_state = cutscene::exit_states::NO_CAP;
                    }
                    if self.exiting_bowser_course {
                        self.action_state = cutscene::exit_states::KEY;
                    }
                }
            }

            cutscene::exit_states::KEY => {
                let frame = self
                    .set_animation(animation::ids::THROW_CATCH_KEY)
                    .unwrap_or(0);
                let _ = cutscene::key_exit_bodies(frame);
                self.check_save_menu();
            }

            cutscene::exit_states::NO_CAP => {
                let frame = self.set_animation(animation::ids::MISSING_CAP).unwrap_or(0);
                let _ = cutscene::no_cap_body_state(frame);
                self.check_save_menu();
            }

            cutscene::exit_states::CAP => {
                let frame = self
                    .set_animation(animation::ids::TAKE_CAP_OFF_THEN_ON)
                    .unwrap_or(0);

                // Los dos únicos fotogramas que tocan estado de verdad. El del sonido no se
                // reproduce porque todavía no hay audio, pero su encadenamiento sí está en la
                // tabla de `cutscene`.
                if frame == cutscene::cap_exit_frames::TAKE_OFF {
                    self.cap_on_head = false;
                    self.cap_in_hand = true;
                }
                if frame == cutscene::cap_exit_frames::PUT_ON {
                    self.cap_in_hand = false;
                    self.cap_on_head = true;
                }

                self.check_save_menu();
            }

            // Sin rama por defecto en la referencia: solo corre el epílogo.
            _ => {}
        }

        // Epílogo: media vuelta al modelo, en los cuatro estados. Es el ángulo **gráfico**, no
        // el de cara; el de cara lo gira el menú una sola vez al elegir. Todavía no hay ángulo
        // gráfico que girar, así que aquí solo queda dicho.

        false
    }

    /// Consulta el menú de guardar y aplica lo que diga.
    ///
    /// Equivalente a `handle_save_menu`. La decisión vive en [`crate::level::menu`], que es
    /// pura; aquí solo se aplican sus efectos sobre Mario y se deja pedida la escritura de la
    /// partida para quien tenga el fichero.
    fn check_save_menu(&mut self) {
        // **La guarda va antes de consultar el diálogo.** Consultarlo adelanta la marca de
        // hitos, y en la referencia esa consulta está dentro del `if`: preguntarla mientras
        // el jugador todavía no ha elegido se comería la carta de Peach sin mostrarla.
        if !menu::save_menu_ready(self.is_anim_past_end(), self.save_option) {
            return;
        }

        let dialogo = crate::dialog::star_collection_dialog(
            &mut self.prev_num_stars_for_dialog,
            self.num_stars,
        );

        let plan = menu::resolve_save_menu(
            self.save_option,
            dialogo,
            actions::ACT_IDLE,
            cutscene::exits::ACT_READING_AUTOMATIC_DIALOG,
        );

        self.time_stop = !plan.resume_time && self.time_stop;

        if plan.flip_facing {
            self.face_angle.0 = Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
        }

        if plan.save || plan.quit {
            self.requests.save = Some(menu::SaveRequest {
                write: plan.save,
                quit: plan.quit,
            });
        }

        if let Some((accion, arg)) = plan.next_action {
            self.set_action(accion);
            self.action_arg = arg;
        }
    }

    /// Un frame leyendo un cartel o una carta de Peach.
    ///
    /// Equivalente a `act_reading_automatic_dialog`. Devuelve siempre `false`.
    ///
    /// # El contador de estado sube ANTES de compararse
    ///
    /// Por eso **el estado cero no existe**: en el primer frame ya vale uno. Y no es un
    /// selector sino una cadena de condicionales, así que cada frame entra por una sola rama y
    /// no hay encadenamiento posible.
    ///
    /// # Los cuatro tramos
    ///
    /// Ocho frames levantando la vista, el cuadro de texto, la espera, ocho bajándola, **seis
    /// en los que no pasa nada** y el final. Los seis de en medio no son un descuido: ninguna
    /// rama de la cadena casa entre el diecinueve y el veinticuatro, y son una pausa que se ve.
    ///
    /// # El giro de cabeza da la vuelta a propósito
    ///
    /// El contador es de dieciséis bits sin signo y se le resta desde cero, así que se
    /// envuelve; el ángulo lo lee con signo y sale negativo. Mario mira **arriba**. Evitar el
    /// desbordamiento lo dejaría mirando al suelo.
    fn step_reading_automatic_dialog(&mut self) -> bool {
        use crate::dialog::reading_states as st;

        self.action_state += 1;

        if self.action_state == st::TIME_STOP {
            self.time_stop = true;
        }

        if self.action_state < st::LOOK_UP_END {
            self.set_animation(
                if self.prev_action == cutscene::exits::ACT_STAR_DANCE_WATER {
                    animation::ids::WATER_IDLE
                } else {
                    animation::ids::FIRST_PERSON
                },
            );
            self.action_timer = self
                .action_timer
                .wrapping_sub(crate::dialog::HEAD_TURN_STEP);
        } else if self.action_state == st::OPEN_BOX {
            // **Las dos mitades cambian de papel entre las dos ramas.** Con la alta a cero, el
            // identificador es la baja; con la alta a otra cosa, el identificador es **la
            // alta** y la baja pasa a ser el número que el cuadro imprime. Leerlo al revés
            // abriría el diálogo equivocado justo en el caso que usa variable.
            let alta = (self.action_arg >> 16) as i16;
            let baja = (self.action_arg & 0xFFFF) as i16;

            let (id, var) = if alta == 0 { (baja, 0) } else { (alta, baja) };

            // Abrir es idempotente: solo escribe si no hay ninguno abierto ya.
            if self.dialog_id == crate::dialog::DIALOG_NONE {
                self.dialog_id = id;
                self.dialog_var = var;
            }
        } else if self.action_state == st::WAIT {
            // Mientras el cuadro siga abierto, el estado retrocede uno; al frame siguiente el
            // incremento lo devuelve aquí. **Se queda clavado**, y el cuadro no se vuelve a
            // abrir porque el estado nueve ya no se alcanza.
            if self.dialog_id >= 0 {
                self.action_state -= 1;
            }
        } else if self.action_state < st::LOOK_DOWN_END {
            self.action_timer = self
                .action_timer
                .wrapping_add(crate::dialog::HEAD_TURN_STEP);
        } else if self.action_state == st::FINISH {
            self.time_stop = false;

            // **Este es el único sitio de todo el juego que baja esa bandera.** Mientras esté
            // puesta, la música del interior del castillo queda suprimida: leer el mensaje de
            // entrada es lo que la desbloquea.
            self.never_entered_castle = false;

            let siguiente = if self.prev_action == cutscene::exits::ACT_STAR_DANCE_WATER {
                actions::ACT_WATER_IDLE
            } else if self.prev_action == cutscene::exits::ACT_UNLOCKING_STAR_DOOR {
                // Tras el diálogo de la puerta de estrella, Mario entra andando solo.
                actions::ACT_WALKING
            } else {
                actions::ACT_IDLE
            };
            self.set_action(siguiente);
        }

        // El ángulo de cabeza es el contador tal cual, cada frame y en los cuatro tramos. No
        // se guarda aparte: es el mismo número, y copiarlo sería estado que mantener a mano.

        false
    }

    /// Un frame del aterrizaje tras morir por un aviso.
    ///
    /// Equivalente a `act_death_exit_land`. Mario cae de espaldas, se frena por rozamiento y
    /// al acabar la animación se levanta.
    ///
    /// **El rozamiento no es constante**: se aplica el empuje de la pendiente primero y solo
    /// si el suelo NO es cuesta se multiplica la velocidad por `0.9`. Morir en una rampa deja
    /// a Mario deslizándose mientras se levanta.
    fn step_death_exit_land(&mut self) -> bool {
        let mut mv = self.to_move_state();
        moving::apply_landing_accel(&mut mv, &self.floor_info, DEATH_EXIT_LAND_FRICTION);
        self.apply_move_state(mv);

        self.set_animation(animation::ids::FALL_OVER_BACKWARDS);

        if self.is_anim_at_end() {
            self.set_action(actions::ACT_IDLE);
        }

        false
    }

    /// Un frame de muerte.
    ///
    /// Equivalente a `common_death_handler`. Reproduce la animación, para a Mario y lo pega
    /// al suelo, y marca el aviso de nivel en el frame exacto.
    ///
    /// **Mario no se mueve durante su muerte**: ni gravedad ni paso. La referencia lo fija a
    /// la altura del suelo cada frame, así que una muerte sobre una plataforma que se mueva
    /// lo deja flotando donde estaba.
    fn step_death(&mut self) {
        let Some(cfg) = death::death_action(self.action) else {
            return;
        };

        let frame = self.set_animation(cfg.anim).unwrap_or(0);

        if death::triggers_death_warp(cfg, frame) {
            // Agendar pone a Mario invulnerable con un centinela negativo: durante los
            // frames que faltan para el fundido no se le puede volver a dar.
            if self
                .warp
                .trigger(crate::level::warp::WarpOp::Death, self.num_lives)
            {
                self.invinc_timer = 0;
            }
        }

        self.forward_vel = 0.0;
        self.vel = Vec3f::ZERO;
        self.pos.y = self.floor_height;
    }

    /// Aplica un frame de salud, incluyendo drenaje en agua helada (`CCM` / `SL`) y gas tóxico (`HMC`).
    fn update_health(&mut self) {
        let terrain_is_snow = self
            .area_de_agua
            .is_some_and(|(lvl, _)| matches!(lvl, "ccm" | "sl"));
        let gas_level = self.env_gas_level.unwrap_or_else(|| {
            self.area_de_agua
                .map_or(step::FLOOR_LOWER_LIMIT, |(lvl, area)| {
                    rm64_assets::collision::find_gas_level(lvl, area, self.pos.x, self.pos.z)
                })
        });
        // `mario.c:1363` (`ES2-19`): `if (m->pos[1] < (gasLevel - 100.0f)) m->input |= INPUT_IN_POISON_GAS;`
        let in_poison_gas = !self.metal_cap && self.pos.y < gas_level - 100.0;
        let ctx = health::HealthContext {
            action: self.action,
            input: self.input,
            pos_y: self.pos.y,
            water_level: self.water_level,
            terrain_is_snow,
            metal_cap: self.metal_cap,
            in_poison_gas,
        };

        let mut st = health::HealthState {
            health: self.health,
            heal_counter: self.heal_counter,
            hurt_counter: self.hurt_counter,
        };
        health::update_mario_health(&mut st, &ctx);

        self.health = st.health;
        self.heal_counter = st.heal_counter;
        self.hurt_counter = st.hurt_counter;
    }

    #[must_use]
    fn is_soft_terrain(&self) -> bool {
        self.area_de_agua
            .is_some_and(|(lvl, _)| matches!(lvl, "ccm" | "sl" | "ssl"))
    }

    #[must_use]
    fn is_hard_floor(&self) -> bool {
        use crate::collision::SurfaceType as S;
        matches!(
            self.floor_type,
            S::HARD | S::HARD_SLIPPERY | S::HARD_VERY_SLIPPERY | S::HARD_NOT_SLIPPERY
        )
    }

    /// Arenas movedizas, corrientes de arena y viento horizontal/vertical (`mario_actions_moving.c` / `mario_step.c`).
    fn apply_pre_step_environment(&mut self, grid: &SpatialCollisionGrid) {
        use crate::collision::SurfaceType as S;

        // El caparazón se pierde en cuanto Mario hace otra cosa (un golpe, salir del agua…). Lo
        // conservan recogerlo y lanzarlo, que duran unos fotogramas.
        self.riding_shell &= self.va_en_caparazon()
            || matches!(
                self.action,
                full_actions::catalog::ACT_WATER_PUNCH | full_actions::catalog::ACT_WATER_THROW
            );

        // Viento vertical (`apply_vertical_wind`, `mario_step.c:583-607`): solo en el aire y sin
        // ground pound. Es lo único que empuja a Mario hacia arriba.
        if self.floor_type == S::VERTICAL_WIND
            && (self.action & actions::ACT_FLAG_AIR) != 0
            && self.action != jumps::ids::GROUND_POUND
        {
            let offset_y = self.pos.y + 1_500.0;
            if offset_y > -3_000.0 && offset_y < 2_000.0 {
                let max_vel_y = if offset_y >= 0.0 {
                    10_000.0 / (offset_y + 200.0)
                } else {
                    50.0
                };
                if self.vel.y < max_vel_y {
                    self.vel.y = (self.vel.y + max_vel_y / 8.0).min(max_vel_y);
                }
            }
        }
        // `check_common_airborne_cancels` (`mario_actions_airborne.c`): a cualquier altura, pero solo
        // desde las acciones que lo permiten (`ACT_FLAG_ALLOW_VERTICAL_WIND_ACTION`, bit 24).
        if self.floor_type == S::VERTICAL_WIND
            && (self.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_AIRBORNE
            && (self.action & (1 << 24)) != 0
        {
            self.held = None;
            self.set_action(full_actions::catalog::ACT_VERTICAL_WIND);
        }

        let en_tierra = (self.action
            & (actions::ACT_FLAG_AIR
                | water::action_flags::SWIMMING
                | water::action_flags::METAL_WATER))
            == 0
            && !self.riding_shell;
        if !en_tierra {
            self.quicksand_depth = 0.0;
            return;
        }

        let force = self
            .floor
            .and_then(|r| grid.surface(r))
            .map_or(0, |s| s.force);

        // Viento horizontal (`mario_update_windy_ground`, `mario_actions_moving.c:320-355`).
        if self.floor_type == S::HORIZONTAL_WIND && self.pos.y <= self.floor_height + 800.0 {
            let wind_yaw = ((force & 0x00FF) << 8) as i16;
            self.pos.x += 7.5 * sins(wind_yaw);
            self.pos.z += 7.5 * coss(wind_yaw);
        }

        // Corriente de arena movediza (`mario_update_moving_sand`, `mario_actions_moving.c:295-315`).
        if matches!(
            self.floor_type,
            S::DEEP_MOVING_QUICKSAND
                | S::SHALLOW_MOVING_QUICKSAND
                | S::MOVING_QUICKSAND
                | S::INSTANT_MOVING_QUICKSAND
        ) {
            const SAND_SPEEDS: [f32; 4] = [12.0, 8.0, 4.0, 0.0];
            let sand_speed = SAND_SPEEDS[((force >> 8) & 0x03) as usize];
            let sand_yaw = ((force & 0x00FF) << 8) as i16;
            self.pos.x += sand_speed * sins(sand_yaw);
            self.pos.z += sand_speed * coss(sand_yaw);
        }

        // Hundimiento en arena movediza (`mario_update_quicksand`, `mario_step.c:107-156`, `MAI-02`):
        // `quicksand_depth` desplaza únicamente la posición gráfica (`gfx.pos[1]`), jamás `pos.y`,
        // evitando perder `find_floor` a los `> 78 u`.
        let grupo_act = self.action & actions::ACT_GROUP_MASK;
        if grupo_act == actions::ACT_GROUP_CUTSCENE {
            if matches!(
                self.floor_type,
                S::INSTANT_QUICKSAND | S::INSTANT_MOVING_QUICKSAND
            ) && self.pos.y <= self.floor_height + 12.0
            {
                self.held = None;
                self.set_action(death::ids::QUICKSAND_DEATH);
            }
            return;
        }
        let sink_speed = if grupo_act == actions::ACT_GROUP_MOVING {
            0.25
        } else {
            0.5
        };
        let _ = self.update_quicksand(sink_speed);
    }

    /// Equivalente fiel a `mario_update_quicksand` (`src/game/mario_step.c:107-156`, `MAI-02`).
    pub(crate) fn update_quicksand(&mut self, sinking_speed: f32) -> bool {
        use crate::collision::SurfaceType as S;

        if self.riding_shell {
            self.quicksand_depth = 0.0;
            return false;
        }
        let es_arena = matches!(
            self.floor_type,
            S::SHALLOW_QUICKSAND
                | S::SHALLOW_MOVING_QUICKSAND
                | S::QUICKSAND
                | S::MOVING_QUICKSAND
                | S::DEEP_QUICKSAND
                | S::DEEP_MOVING_QUICKSAND
                | S::INSTANT_QUICKSAND
                | S::INSTANT_MOVING_QUICKSAND
        );
        if !es_arena {
            self.quicksand_depth = 0.0;
            return false;
        }
        if self.quicksand_depth < 1.1 {
            self.quicksand_depth = 1.1;
        }

        match self.floor_type {
            S::SHALLOW_QUICKSAND => {
                self.quicksand_depth = (self.quicksand_depth + sinking_speed).min(10.0);
            }
            S::SHALLOW_MOVING_QUICKSAND => {
                self.quicksand_depth = (self.quicksand_depth + sinking_speed).min(25.0);
            }
            S::QUICKSAND | S::MOVING_QUICKSAND => {
                self.quicksand_depth = (self.quicksand_depth + sinking_speed).min(60.0);
            }
            S::DEEP_QUICKSAND | S::DEEP_MOVING_QUICKSAND => {
                self.quicksand_depth += sinking_speed;
                if self.quicksand_depth >= 160.0 {
                    self.held = None;
                    self.set_action(death::ids::QUICKSAND_DEATH);
                    return true;
                }
            }
            S::INSTANT_QUICKSAND | S::INSTANT_MOVING_QUICKSAND => {
                self.held = None;
                self.set_action(death::ids::QUICKSAND_DEATH);
                return true;
            }
            _ => {
                self.quicksand_depth = 0.0;
            }
        }
        false
    }

    /// Equivalente a `stationary_ground_step` (`mario_actions_stationary.c:45-53`): anula velocidades
    /// horizontales y vertical únicamente cuando Mario permanece en la acción estacionaria.
    pub(crate) fn stationary_ground_step(
        &mut self,
        grid: &SpatialCollisionGrid,
    ) -> step::GroundStep {
        self.vel.x = 0.0;
        self.vel.y = 0.0;
        self.vel.z = 0.0;
        self.forward_vel = 0.0;
        self.slide_vel_x = 0.0;
        self.slide_vel_z = 0.0;
        let mut st = self.to_step_state();
        let res = step::perform_ground_step(&mut st, grid);
        self.apply_step_state(st);
        res
    }

    /// Retroceso `-48.0` al golpear una pared con puñetazo o patada (`check_kick_or_punch_wall`,
    /// `interaction.c:1755-1777`).
    pub(crate) fn check_kick_or_punch_wall(&mut self, grid: &SpatialCollisionGrid) -> bool {
        if self.forward_vel < 0.0 {
            return false;
        }
        let fy = self.face_angle.0 .0;
        let probe = Vec3f::new(
            self.pos.x + 50.0 * sins(fy),
            self.pos.y,
            self.pos.z + 50.0 * coss(fy),
        );
        let hits = grid.find_wall_collisions(probe, 80.0, 5.0);
        if hits.num_walls == 0 {
            return false;
        }
        let wall_ref = hits.walls[hits.num_walls.saturating_sub(1)];
        let Some(surf) = wall_ref.and_then(|r| grid.surface(r)) else {
            return false;
        };
        let wall_angle = atan2s(surf.normal.z, surf.normal.x);
        let dyaw = wall_angle.wrapping_sub(fy).wrapping_add(-0x8000_i32 as i16);
        if (-0x2AAA..=0x2AAA).contains(&dyaw) {
            let mut mv = self.to_move_state();
            moving::set_forward_vel(&mut mv, -48.0);
            self.apply_move_state(mv);
            self.particle_flags |= particulas::flags::VERTICAL_STAR;
            if self.action != moving::ids::MOVE_PUNCHING {
                self.set_action_with_arg(moving::ids::MOVE_PUNCHING, 4);
            } else {
                self.action_arg = 4;
            }
            return true;
        }
        false
    }

    /// Secuencia completa de 3 golpes (`mario_update_punch_sequence`, `mario_actions_object.c:27-146`):
    /// `FIRST_PUNCH` (0/1) -> `FIRST_PUNCH_FAST` (2) -> `SECOND_PUNCH` (3/4) -> `SECOND_PUNCH_FAST` (5)
    /// -> `GROUND_KICK` (6) / barrido agachado `BREAKDANCE` (9).
    pub(crate) fn update_punch_sequence(&mut self, grid: &SpatialCollisionGrid) -> bool {
        let es_mov = (self.action & actions::ACT_FLAG_MOVING) != 0;
        let (end_action, crouch_end) = if es_mov {
            (actions::ACT_WALKING, actions::ACT_CROUCH_SLIDE)
        } else {
            (actions::ACT_IDLE, actions::ACT_CROUCHING)
        };
        let b_pressed = (self.input & stationary::input_flags::B_PRESSED) != 0;

        match self.action_arg {
            0 | 1 => {
                let frame = self.set_animation(animation::ids::FIRST_PUNCH).unwrap_or(0);
                if self.is_anim_past_end() {
                    self.action_arg = 2;
                } else {
                    self.action_arg = 1;
                }
                if frame >= 2 && self.check_kick_or_punch_wall(grid) {
                    return true;
                }
            }
            2 => {
                let frame = self
                    .set_animation(animation::ids::FIRST_PUNCH_FAST)
                    .unwrap_or(0);
                if frame <= 0 && self.check_kick_or_punch_wall(grid) {
                    return true;
                }
                if b_pressed {
                    self.action_arg = 3;
                }
                if self.is_anim_at_end() {
                    self.set_action(end_action);
                    return false;
                }
            }
            3 | 4 => {
                let frame = self
                    .set_animation(animation::ids::SECOND_PUNCH)
                    .unwrap_or(0);
                if self.is_anim_past_end() {
                    self.action_arg = 5;
                } else {
                    self.action_arg = 4;
                }
                if frame > 0 && self.check_kick_or_punch_wall(grid) {
                    return true;
                }
            }
            5 => {
                let frame = self
                    .set_animation(animation::ids::SECOND_PUNCH_FAST)
                    .unwrap_or(0);
                if frame <= 0 && self.check_kick_or_punch_wall(grid) {
                    return true;
                }
                if b_pressed {
                    self.action_arg = 6;
                }
                if self.is_anim_at_end() {
                    self.set_action(end_action);
                    return false;
                }
            }
            6 => {
                let frame = self.set_animation(animation::ids::GROUND_KICK).unwrap_or(0);
                if (0..8).contains(&frame) && self.check_kick_or_punch_wall(grid) {
                    return true;
                }
                if self.is_anim_at_end() {
                    self.set_action(end_action);
                    return false;
                }
            }
            9 => {
                self.set_animation(animation::ids::BREAKDANCE);
                if self.is_anim_at_end() {
                    self.set_action(crouch_end);
                    return false;
                }
            }
            _ => {
                self.set_action(end_action);
            }
        }
        false
    }

    /// La acción cuya configuración física corresponde a la actual.
    ///
    /// Las variantes con objeto **usan la misma física** que su gemela: cambian la animación
    /// y los destinos, no el movimiento. Así que para buscar en las tablas de configuración
    /// —paradas, deslizamientos, aterrizajes— se consulta por la acción sin objeto.
    ///
    /// Los destinos vuelven a traducirse solos al pasar por `set_action`.
    #[must_use]
    fn config_action(&self) -> u32 {
        holding::bare_variant(self.action).unwrap_or(self.action)
    }

    /// Despacha un turno de la acción actual. Devuelve si la acción cambió.
    fn dispatch_action(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // El grupo se lee **antes** del paso: la accion puede cambiar durante el, y la cola de
        // particulas pertenece al despachador por el que se entro, no al de destino.
        let grupo = self.action & actions::ACT_GROUP_MASK;

        let cancel = match grupo {
            actions::ACT_GROUP_MOVING => self.step_moving(grid),
            actions::ACT_GROUP_AIRBORNE => self.step_airborne(grid),
            actions::ACT_GROUP_SUBMERGED => self.step_submerged(grid),
            actions::ACT_GROUP_CUTSCENE => self.step_cutscene(grid),
            actions::ACT_GROUP_AUTOMATIC => {
                if self.check_water_plunge() {
                    true
                } else {
                    full_actions::step_automatic_group(self, grid)
                }
            }
            actions::ACT_GROUP_OBJECT => {
                if self.check_water_plunge() {
                    true
                } else {
                    full_actions::step_object_group(self, grid)
                }
            }
            _ => self.step_stationary(grid),
        };

        self.particulas_de_grupo(grupo, cancel);
        cancel
    }

    /// La cola de particulas del despachador de grupo.
    ///
    /// # Solo cuatro de los siete grupos la tienen
    ///
    /// `mario_execute_stationary_action`, `_moving_`, `_object_` y `_cutscene_` cierran con la
    /// misma linea; **aereo, sumergido y automatico no la llevan**, y ponerla ahi sacaria ondas
    /// de Mario saltando sobre el agua. RM64 no despacha objeto ni automatico por separado:
    /// caen en el estacionario, que es el mismo destino que en la referencia.
    ///
    /// # `!cancel` no es un detalle
    ///
    /// Solo se pide la particula si la accion **termino el frame**. Si cambio de accion —y el
    /// bucle va a volver a despachar— no se pide: el frame lo cerrara el despachador al que se
    /// haya ido, y asi una transicion no marca la particula de dos grupos.
    ///
    /// # El de movimiento ademas BORRA el polvo
    ///
    /// Es el unico sitio de toda la referencia que quita un bit de `particleFlags`. Sin eso,
    /// Mario andando por la orilla levantaria estela y polvo a la vez.
    fn particulas_de_grupo(&mut self, grupo: u32, cancel: bool) {
        if cancel || self.input & stationary::input_flags::IN_WATER == 0 {
            return;
        }

        match grupo {
            actions::ACT_GROUP_MOVING => {
                self.particle_flags |= particulas::flags::WAVE_TRAIL;
                self.particle_flags &= !particulas::flags::DUST;
            }
            actions::ACT_GROUP_AIRBORNE | actions::ACT_GROUP_SUBMERGED => {}
            _ => self.particle_flags |= particulas::flags::IDLE_WATER_WAVE,
        }
    }

    /// Un frame parado sobre el suelo.
    ///
    /// Aunque Mario no se mueva, el paso de tierra se ejecuta igual: es lo que lo mantiene
    /// pegado al suelo y lo que detecta que el suelo desapareció bajo sus pies.
    fn step_stationary(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // Antes de tocar las velocidades. Ver `check_water_plunge`.
        if self.check_water_plunge() {
            return true;
        }

        if let Some(cancel) = full_actions::try_step_extended_stationary(self, grid) {
            self.idle_sleep_frames = 0;
            return cancel;
        }

        // Bostezo y sueño tras 900 frames (~30 s) de reposo puro (estrictamente > 600 frames de `idle.csv`).
        if self.action == actions::ACT_IDLE
            && (self.input & !stationary::input_flags::UNKNOWN_5) == 0
        {
            self.idle_sleep_frames = self.idle_sleep_frames.saturating_add(1);
            if self.idle_sleep_frames >= 900 {
                self.idle_sleep_frames = 0;
                self.set_action(full_actions::catalog::ACT_START_SLEEPING);
                return true;
            }
        } else {
            self.idle_sleep_frames = 0;
        }

        let ctx = stationary::StationaryContext {
            input: self.input,
            floor_normal_y: self.floor_info.normal_y,
            intended_yaw: self.intended_yaw.0,
        };
        let input_bits = self.input;
        let has = move |f: u16| input_bits & f != 0;
        let base = self.config_action();

        // Acciones estacionarias con cadena de salida propia en `mario_actions_stationary.c`:
        // agacharse (`START_CROUCHING`, `CROUCHING`, `STOP_CROUCHING`), paradas (`BRAKING_STOP`,
        // `BUTT_SLIDE_STOP`) y apoyo en pared (`STANDING_AGAINST_WALL`).
        match base {
            stationary::ids::START_CROUCHING | stationary::ids::STOP_CROUCHING => {
                if has(stationary::input_flags::STOMPED) {
                    self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                    return true;
                }
                if has(stationary::input_flags::OFF_FLOOR) {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_jumping_action(actions::ACT_BACKFLIP, 0);
                    return true;
                }
                if has(stationary::input_flags::ABOVE_SLIDE) {
                    self.set_action(stationary::ids::BEGIN_SLIDING);
                    return true;
                }
                let result = self.stationary_ground_step(grid);
                if result == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                let clip = if base == stationary::ids::START_CROUCHING {
                    animation::ids::START_CROUCHING
                } else {
                    animation::ids::STOP_CROUCHING
                };
                self.set_animation(clip);
                if self.is_anim_past_end() {
                    let next = if base == stationary::ids::START_CROUCHING {
                        actions::ACT_CROUCHING
                    } else {
                        actions::ACT_IDLE
                    };
                    self.set_action(next);
                }
                return false;
            }
            stationary::ids::CROUCHING => {
                if has(stationary::input_flags::STOMPED) {
                    self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                    return true;
                }
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_jumping_action(actions::ACT_BACKFLIP, 0);
                    return true;
                }
                if has(stationary::input_flags::OFF_FLOOR) {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                if has(stationary::input_flags::ABOVE_SLIDE) {
                    self.set_action(stationary::ids::BEGIN_SLIDING);
                    return true;
                }
                if has(stationary::input_flags::FIRST_PERSON)
                    || !has(stationary::input_flags::Z_DOWN)
                {
                    self.set_action(actions::ACT_STOP_CROUCHING);
                    return true;
                }
                if has(stationary::input_flags::NONZERO_ANALOG) {
                    self.set_action(full_actions::catalog::ACT_START_CRAWLING);
                    return true;
                }
                if has(stationary::input_flags::B_PRESSED) {
                    self.set_action_with_arg(stationary::ids::PUNCHING, 9);
                    return true;
                }
                let result = self.stationary_ground_step(grid);
                if result == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                self.set_visual_animation(animation::ids::CROUCHING);
                return false;
            }
            stationary::ids::BRAKING_STOP => {
                if has(stationary::input_flags::STOMPED) {
                    self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                    return true;
                }
                if has(stationary::input_flags::OFF_FLOOR) {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                if has(stationary::input_flags::B_PRESSED) {
                    self.set_action(stationary::ids::PUNCHING);
                    return true;
                }
                let exits = stationary::input_flags::NONZERO_ANALOG
                    | stationary::input_flags::A_PRESSED
                    | stationary::input_flags::OFF_FLOOR
                    | stationary::input_flags::ABOVE_SLIDE;
                if !has(stationary::input_flags::FIRST_PERSON) && (self.input & exits) != 0 {
                    return self.apply_cancel(stationary::check_common_action_exits(&ctx));
                }
                let result = self.stationary_ground_step(grid);
                if result == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                self.set_animation(animation::ids::STOP_SKID);
                if self.is_anim_at_end() {
                    self.set_action(actions::ACT_IDLE);
                }
                return false;
            }
            stationary::ids::BUTT_SLIDE_STOP => {
                if has(stationary::input_flags::STOMPED) {
                    self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                    return true;
                }
                let exits = stationary::input_flags::NONZERO_ANALOG
                    | stationary::input_flags::A_PRESSED
                    | stationary::input_flags::OFF_FLOOR
                    | stationary::input_flags::ABOVE_SLIDE;
                if (self.input & exits) != 0 {
                    return self.apply_cancel(stationary::check_common_action_exits(&ctx));
                }
                let result = self.stationary_ground_step(grid);
                if result == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                let clip = if self.is_holding() {
                    animation::ids::STAND_UP_FROM_SLIDING_WITH_LIGHT_OBJ
                } else {
                    animation::ids::STOP_SLIDE
                };
                self.set_animation(clip);
                if self.is_anim_at_end() {
                    self.set_action(actions::ACT_IDLE);
                }
                return false;
            }
            stationary::ids::STANDING_AGAINST_WALL => {
                if has(stationary::input_flags::STOMPED) {
                    self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                    return true;
                }
                let exits = stationary::input_flags::NONZERO_ANALOG
                    | stationary::input_flags::A_PRESSED
                    | stationary::input_flags::OFF_FLOOR
                    | stationary::input_flags::ABOVE_SLIDE;
                if (self.input & exits) != 0 {
                    return self.apply_cancel(stationary::check_common_action_exits(&ctx));
                }
                if has(stationary::input_flags::FIRST_PERSON) {
                    self.set_action(stationary::ids::FIRST_PERSON);
                    return true;
                }
                if has(stationary::input_flags::B_PRESSED) {
                    self.set_action(stationary::ids::PUNCHING);
                    return true;
                }
                let result = self.stationary_ground_step(grid);
                if result == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                    return true;
                }
                self.set_visual_animation(animation::ids::STAND_AGAINST_WALL);
                return false;
            }
            _ => {}
        }

        // `check_common_hold_idle_cancels` (`mario_actions_stationary.c:62-103`, `#26` `MAS-29`):
        // con un objeto en las manos (`ACT_HOLD_IDLE` / `ACT_HOLD_HEAVY_IDLE`), `B` lanza en vez
        // de dar un puñetazo, y `Z` / pendientes sueltan el objeto antes de agacharse o deslizarse.
        if matches!(
            self.action,
            full_actions::catalog::ACT_HOLD_IDLE | full_actions::catalog::ACT_HOLD_HEAVY_IDLE
        ) {
            let es_pesado = self.action == full_actions::catalog::ACT_HOLD_HEAVY_IDLE
                || self.held.is_some_and(holding::Carry::is_heavy);
            if self.floor_info.normal_y < stationary::STEEP_FLOOR_NORMAL_Y {
                self.held = None;
                self.set_action(actions::ACT_FREEFALL);
                return true;
            }
            if has(stationary::input_flags::STOMPED) {
                self.held = None;
                self.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                return true;
            }
            if !es_pesado && has(stationary::input_flags::A_PRESSED) {
                self.set_jumping_action(actions::ACT_JUMP, 0);
                return true;
            }
            if has(stationary::input_flags::OFF_FLOOR) {
                if es_pesado {
                    self.held = None;
                }
                self.set_action(actions::ACT_FREEFALL);
                return true;
            }
            if has(stationary::input_flags::ABOVE_SLIDE) {
                self.held = None;
                self.set_action(stationary::ids::BEGIN_SLIDING);
                return true;
            }
            if has(stationary::input_flags::NONZERO_ANALOG) {
                self.face_angle.0 = self.intended_yaw;
                self.set_action(if es_pesado {
                    full_actions::catalog::ACT_HOLD_HEAVY_WALKING
                } else {
                    actions::ACT_WALKING
                });
                return true;
            }
            if has(stationary::input_flags::B_PRESSED) {
                self.set_action(if es_pesado {
                    full_actions::catalog::ACT_HEAVY_THROW
                } else {
                    full_actions::catalog::ACT_THROWING
                });
                return true;
            }
            if has(stationary::input_flags::Z_DOWN) {
                self.held = None;
                self.set_action(actions::ACT_START_CROUCHING);
                return true;
            }
            let result = self.stationary_ground_step(grid);
            if result == step::GroundStep::LeftGround {
                if es_pesado {
                    self.held = None;
                }
                self.set_action(actions::ACT_FREEFALL);
                return true;
            }
            self.set_visual_animation(if es_pesado {
                animation::ids::IDLE_HEAVY_OBJ
            } else {
                animation::ids::IDLE_WITH_LIGHT_OBJ
            });
            return false;
        }

        // Aterrizar y estar parado no usan la misma cadena, y no son intercambiables.
        // **Las velocidades NO se anulan antes de esta comprobación**: `ACT_JUMP_LAND_STOP`
        // cancela en `ACT_WALKING` conservando los `27.5 u/frame` del aterrizaje (`mario_actions_stationary.c:45, 790`).
        let cancel = match stationary::land_stop(base) {
            Some(s) => stationary::check_common_landing_cancels(&ctx, s.jump),
            None => stationary::check_common_idle_cancels(&ctx),
        };

        if self.apply_cancel(cancel) {
            return true;
        }

        let result = self.stationary_ground_step(grid);
        if result == step::GroundStep::LeftGround {
            self.set_action(actions::ACT_FREEFALL);
            return true;
        }

        // La animación decide cuándo acaba la parada. Antes esto no podía cerrarse y Mario
        // se quedaba en la parada de aterrizaje para siempre.
        if let Some(parada) = stationary::land_stop(self.config_action()) {
            self.set_animation(parada.anim);
            if let stationary::StationaryOutcome::AnimationEnded(siguiente) =
                stationary::stopping_step(parada.next, self.is_anim_at_end())
            {
                self.set_action(siguiente);
                return true;
            }
        } else {
            self.update_stationary_animation();
        }

        false
    }

    /// Aplica el resultado de una cadena de cancelación. Devuelve si cambió de acción.
    fn apply_cancel(&mut self, cancel: stationary::Cancel) -> bool {
        match cancel {
            stationary::Cancel::None => false,
            stationary::Cancel::To(a) => {
                self.set_action(a);
                true
            }
            stationary::Cancel::ToWalkingFacingIntent => {
                // El rumbo se fija ANTES de cambiar de acción: Mario arranca ya girado en
                // vez de girar durante el primer frame de caminata.
                self.face_angle.0 = self.intended_yaw;
                self.set_action(actions::ACT_WALKING);
                true
            }
            stationary::Cancel::ToJump => {
                self.set_jump_from_landing();
                true
            }
        }
    }

    pub(crate) fn apply_common_exits(&mut self, cancel: stationary::Cancel) -> bool {
        self.apply_cancel(cancel)
    }

    /// Si la cuesta es demasiado empinada para saltar normal (`mario_floor_is_steep`, `mario.c:628-655`).
    fn floor_is_steep(&self) -> bool {
        if !moving::facing_downhill(self.floor_info.angle, self.face_angle.0 .0) {
            let norm_y = match self.floor_info.class {
                moving::FloorClass::VerySlippery => 0.965_925_8, // ~cos(15°)
                moving::FloorClass::Slippery => 0.939_692_6,     // ~cos(20°)
                moving::FloorClass::Default | moving::FloorClass::NotSlippery => 0.866_025_4, // ~cos(30°)
            };
            return self.floor_info.normal_y <= norm_y;
        }
        false
    }

    fn set_steep_jump_action(&mut self) {
        if self.forward_vel > 0.0 {
            let angle_temp = self.floor_info.angle.wrapping_add(-0x8000_i32 as i16);
            let face_temp = self.face_angle.0 .0.wrapping_sub(angle_temp);
            let y = sins(face_temp) * self.forward_vel;
            let x = coss(face_temp) * self.forward_vel * 0.75;
            self.forward_vel = libm::sqrtf(y * y + x * x);
            self.face_angle.0 = Angle(atan2s(x, y).wrapping_add(angle_temp));
        }
        self.held = None;
        self.set_action(jumps::ids::STEEP_JUMP);
    }

    pub(crate) fn set_jumping_action(&mut self, action: u32, arg: u32) {
        if self.floor_is_steep() {
            self.set_steep_jump_action();
        } else {
            self.set_action_with_arg(action, arg);
        }
    }

    fn set_jump_from_landing(&mut self) {
        if self.quicksand_depth >= 11.0 {
            self.set_jumping_action(actions::ACT_JUMP, 0);
            self.double_jump_timer = 0;
            return;
        }
        let base_cur = self.config_action();
        let origen = if moving::landing_action(base_cur).is_some() {
            base_cur
        } else if self.last_land_action != 0 {
            self.last_land_action
        } else {
            self.prev_action
        };
        if self.floor_is_steep() {
            self.set_steep_jump_action();
        } else if self.double_jump_timer == 0 {
            self.set_action(actions::ACT_JUMP);
        } else {
            match origen {
                moving::ids::JUMP_LAND
                | moving::ids::FREEFALL_LAND
                | moving::ids::SIDE_FLIP_LAND
                | stationary::ids::JUMP_LAND_STOP
                | stationary::ids::FREEFALL_LAND_STOP
                | stationary::ids::SIDE_FLIP_LAND_STOP => {
                    self.set_action(actions::ACT_DOUBLE_JUMP);
                }
                moving::ids::DOUBLE_JUMP_LAND | stationary::ids::DOUBLE_JUMP_LAND_STOP => {
                    let act = if self.special_triple_jump && self.forward_vel > 20.0 {
                        full_actions::catalog::ACT_SPECIAL_TRIPLE_JUMP
                    } else {
                        moving::triple_jump_action(self.forward_vel, self.wing_cap)
                    };
                    self.set_action(act);
                }
                _ => {
                    self.set_action(actions::ACT_JUMP);
                }
            }
        }
        self.double_jump_timer = 0;
        self.last_land_action = 0;
    }

    fn begin_braking_action(&mut self) {
        self.held = None;
        if self.action_state == 1 {
            self.face_angle.0 = Angle(self.action_arg as i16);
            self.set_action(stationary::ids::STANDING_AGAINST_WALL);
            return;
        }
        self.set_action(moving::braking_action(
            self.forward_vel,
            self.floor_info.normal_y,
        ));
    }

    pub(crate) fn check_ground_dive_or_punch(&mut self) -> bool {
        if (self.input & stationary::input_flags::B_PRESSED) != 0 {
            if self.forward_vel >= 29.0 && self.controller_stick_mag > 48.0 {
                self.vel.y = 20.0;
                self.set_action_with_arg(actions::ACT_DIVE, 1);
            } else {
                self.set_action(actions::ACT_MOVE_PUNCHING);
            }
            return true;
        }
        false
    }

    /// Un frame moviéndose por el suelo.
    ///
    /// El modelo de velocidad ya es el de la referencia: aceleración que se apaga sola,
    /// giro con tope, y empuje de la pendiente según la clase del suelo. La multiplicación
    /// por 0.8 que hacía de marcador de posición ha desaparecido.
    fn step_moving(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // La primera cancelación del grupo. Ver `check_water_plunge`.
        if self.check_water_plunge() {
            return true;
        }

        if let Some(cancel) = full_actions::try_step_extended_moving(self, grid) {
            return cancel;
        }

        // El aterrizaje de la muerte por aviso es de movimiento, no de escena: la referencia
        // lo despacha desde aquí aunque la caída venga del grupo de escena. Es lo que devuelve
        // el control al despacho normal al final de una muerte.
        if self.action == cutscene::exits::ACT_DEATH_EXIT_LAND {
            return self.step_death_exit_land();
        }

        // Los retrocesos en tierra no se controlan: Mario resbala hasta que la animación
        // llega a su frame de corte.
        if let Some(kb) = knockback::ground_knockback(self.config_action()) {
            return self.step_ground_knockback(grid, *kb);
        }

        // Los deslizamientos tienen su propio modelo: no hay velocidad hacia adelante que se
        // integre, hay un vector que la pendiente empuja y el rozamiento encoge.
        if let Some(cfg) = sliding::slide_config(self.config_action()) {
            return self.step_sliding(grid, *cfg);
        }

        // Los aterrizajes son su propia cadena y su propio modelo de velocidad. No pasan por
        // las cancelaciones de caminar.
        if let Some((la, a_press)) = moving::landing_action(self.config_action()) {
            let ctx = moving::LandingContext {
                input: self.input,
                forward_vel: self.forward_vel,
                face_yaw: self.face_angle.0 .0,
                wing_cap: self.wing_cap,
            };
            if let Some(next) = moving::common_landing_cancels(
                la,
                *a_press,
                &ctx,
                &self.floor_info,
                &mut self.action_timer,
            ) {
                self.set_action(next);
                return true;
            }

            let mut mv = self.to_move_state();
            moving::common_landing_speed(&mut mv, &self.floor_info, self.input);
            self.apply_move_state(mv);

            let mut st = self.to_step_state();
            let result = step::perform_ground_step(&mut st, grid);
            self.apply_step_state(st);

            if result == step::GroundStep::LeftGround {
                self.set_action(la.off_floor);
                return true;
            }
            let anim_land = match la.id {
                moving::ids::JUMP_LAND => {
                    if self.is_holding() {
                        animation::ids::JUMP_LAND_WITH_LIGHT_OBJ
                    } else {
                        animation::ids::LAND_FROM_SINGLE_JUMP
                    }
                }
                moving::ids::FREEFALL_LAND => {
                    if self.is_holding() {
                        animation::ids::FALL_LAND_WITH_LIGHT_OBJ
                    } else {
                        animation::ids::GENERAL_LAND
                    }
                }
                moving::ids::DOUBLE_JUMP_LAND => animation::ids::LAND_FROM_DOUBLE_JUMP,
                moving::ids::SIDE_FLIP_LAND => animation::ids::SLIDEFLIP_LAND,
                moving::ids::LONG_JUMP_LAND => animation::ids::CROUCH_FROM_FAST_LONGJUMP,
                moving::ids::TRIPLE_JUMP_LAND | moving::ids::BACKFLIP_LAND => {
                    animation::ids::TRIPLE_JUMP_LAND
                }
                _ => animation::ids::GENERAL_LAND,
            };
            self.set_visual_animation(anim_land);
            return false;
        }

        let input_bits = self.input;
        let has = move |f: u16| input_bits & f != 0;
        let base = self.config_action();

        // Subacciones de movimiento en tierra con máquina propia (`mario_actions_moving.c`):
        // media vuelta (`TURNING_AROUND` -> `FINISH_TURNING_AROUND`), frenado (`BRAKING`),
        // deceleración (`DECELERATING` / `HOLD_DECELERATING`) y puñetazo en marcha (`MOVE_PUNCHING`).
        match base {
            moving::ids::TURNING_AROUND => {
                if has(stationary::input_flags::ABOVE_SLIDE) {
                    self.set_action(stationary::ids::BEGIN_SLIDING);
                    return true;
                }
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_jumping_action(actions::ACT_SIDE_FLIP, 0);
                    return true;
                }
                if has(stationary::input_flags::UNKNOWN_5) {
                    self.set_action(actions::ACT_BRAKING);
                    return true;
                }
                if !moving::analog_stick_held_back(self.intended_yaw.0, self.face_angle.0 .0) {
                    self.set_action(actions::ACT_WALKING);
                    return true;
                }
                let mut mv = self.to_move_state();
                let stopped =
                    moving::apply_slope_decel(&mut mv, &self.floor_info, moving::SLOPE_DECEL_COEF);
                self.apply_move_state(mv);
                if stopped {
                    self.face_angle.0 = self.intended_yaw;
                    let mut mv = self.to_move_state();
                    moving::set_forward_vel(&mut mv, moving::TURN_AROUND_EXIT_SPEED);
                    self.apply_move_state(mv);
                    self.set_action(actions::ACT_FINISH_TURNING_AROUND);
                    return true;
                }
                let mut st = self.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);
                match res {
                    step::GroundStep::LeftGround => {
                        self.set_action(actions::ACT_FREEFALL);
                        return false;
                    }
                    step::GroundStep::None => {
                        self.particle_flags |= particulas::flags::DUST;
                    }
                    _ => {}
                }
                if self.forward_vel >= moving::TURN_AROUND_PART2_SPEED {
                    self.set_animation(animation::ids::TURNING_PART1);
                } else {
                    self.set_animation(animation::ids::TURNING_PART2);
                    if self.is_anim_at_end() {
                        let exit_vel = if self.forward_vel > 0.0 {
                            -self.forward_vel
                        } else {
                            moving::TURN_AROUND_EXIT_SPEED
                        };
                        self.face_angle.0 = self.intended_yaw;
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, exit_vel);
                        self.apply_move_state(mv);
                        self.set_action(actions::ACT_WALKING);
                    }
                }
                return false;
            }
            moving::ids::FINISH_TURNING_AROUND => {
                if has(stationary::input_flags::ABOVE_SLIDE) {
                    self.set_action(stationary::ids::BEGIN_SLIDING);
                    return true;
                }
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_jumping_action(actions::ACT_SIDE_FLIP, 0);
                    return true;
                }
                let mut mv = self.to_move_state();
                moving::update_walking_speed(
                    &mut mv,
                    &self.floor_info,
                    self.intended_mag,
                    self.intended_yaw.0,
                );
                self.apply_move_state(mv);
                self.set_animation(animation::ids::TURNING_PART2);
                let mut st = self.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);
                if res == step::GroundStep::LeftGround {
                    self.set_action(actions::ACT_FREEFALL);
                } else if self.is_anim_at_end() {
                    self.set_action(actions::ACT_WALKING);
                }
                return false;
            }
            moving::ids::BRAKING => {
                let exits = stationary::input_flags::NONZERO_ANALOG
                    | stationary::input_flags::A_PRESSED
                    | stationary::input_flags::OFF_FLOOR
                    | stationary::input_flags::ABOVE_SLIDE;
                if !has(stationary::input_flags::FIRST_PERSON) && (self.input & exits) != 0 {
                    let ctx = stationary::StationaryContext {
                        input: self.input,
                        floor_normal_y: self.floor_info.normal_y,
                        intended_yaw: self.intended_yaw.0,
                    };
                    return self.apply_cancel(stationary::check_common_action_exits(&ctx));
                }
                let mut mv = self.to_move_state();
                let stopped =
                    moving::apply_slope_decel(&mut mv, &self.floor_info, moving::SLOPE_DECEL_COEF);
                self.apply_move_state(mv);
                if stopped {
                    self.set_action(actions::ACT_BRAKING_STOP);
                    return true;
                }
                if has(stationary::input_flags::B_PRESSED) {
                    self.set_action(actions::ACT_MOVE_PUNCHING);
                    return true;
                }
                let mut st = self.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);
                match res {
                    step::GroundStep::LeftGround => {
                        self.set_action(actions::ACT_FREEFALL);
                    }
                    step::GroundStep::None => {
                        self.particle_flags |= particulas::flags::DUST;
                    }
                    step::GroundStep::HitWallStopQsteps
                    | step::GroundStep::HitWallContinueQsteps => {
                        match sliding::slide_bonk(
                            self.forward_vel,
                            knockback::ids::BACKWARD_GROUND_KB,
                            actions::ACT_BRAKING_STOP,
                        ) {
                            sliding::SlideBonk::Hard(a) => {
                                let st = self.to_step_state();
                                let (yaw, vel) = physics::bonk_reflection(
                                    &st,
                                    self.wall_normal(grid),
                                    self.forward_vel,
                                    true,
                                );
                                self.face_angle.0 = Angle(yaw);
                                let mut mv = self.to_move_state();
                                moving::set_forward_vel(&mut mv, vel);
                                self.apply_move_state(mv);
                                self.held = None;
                                self.set_action(a);
                            }
                            sliding::SlideBonk::Soft(a) => {
                                let mut mv = self.to_move_state();
                                moving::set_forward_vel(&mut mv, 0.0);
                                self.apply_move_state(mv);
                                self.set_action(a);
                            }
                        }
                    }
                }
                self.set_visual_animation(animation::ids::SKID_ON_GROUND);
                return false;
            }
            moving::ids::DECELERATING => {
                if !has(stationary::input_flags::FIRST_PERSON) {
                    if moving::should_begin_sliding(
                        self.input,
                        self.forward_vel,
                        self.floor_info.angle,
                        self.face_angle.0 .0,
                        self.terrain_is_slide,
                    ) {
                        self.set_action(stationary::ids::BEGIN_SLIDING);
                        return true;
                    }
                    if self.is_holding() {
                        if has(stationary::input_flags::B_PRESSED) {
                            self.set_action(full_actions::catalog::ACT_THROWING);
                            return true;
                        }
                        if has(stationary::input_flags::A_PRESSED) {
                            self.set_jumping_action(actions::ACT_JUMP, 0);
                            return true;
                        }
                        if has(stationary::input_flags::Z_PRESSED) {
                            self.held = None;
                            self.set_action(actions::ACT_CROUCH_SLIDE);
                            return true;
                        }
                        if has(stationary::input_flags::NONZERO_ANALOG) {
                            self.set_action(actions::ACT_WALKING);
                            return true;
                        }
                    } else {
                        if has(stationary::input_flags::A_PRESSED) {
                            self.set_jump_from_landing();
                            return true;
                        }
                        if self.check_ground_dive_or_punch() {
                            return true;
                        }
                        if has(stationary::input_flags::NONZERO_ANALOG) {
                            self.set_action(actions::ACT_WALKING);
                            return true;
                        }
                        if has(stationary::input_flags::Z_PRESSED) {
                            self.set_action(actions::ACT_CROUCH_SLIDE);
                            return true;
                        }
                    }
                }
                let mut mv = self.to_move_state();
                let stopped = moving::update_decelerating_speed(&mut mv);
                self.apply_move_state(mv);
                if stopped {
                    self.set_action(actions::ACT_IDLE);
                    return true;
                }
                let mut st = self.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);
                match res {
                    step::GroundStep::LeftGround => {
                        self.set_action(actions::ACT_FREEFALL);
                    }
                    step::GroundStep::HitWallStopQsteps
                    | step::GroundStep::HitWallContinueQsteps => {
                        if self.floor_info.class == moving::FloorClass::VerySlippery {
                            let st = self.to_step_state();
                            let (yaw, vel) = physics::bonk_reflection(
                                &st,
                                self.wall_normal(grid),
                                self.forward_vel,
                                true,
                            );
                            self.face_angle.0 = Angle(yaw);
                            let mut mv = self.to_move_state();
                            moving::set_forward_vel(&mut mv, vel);
                            self.apply_move_state(mv);
                        } else {
                            let mut mv = self.to_move_state();
                            moving::set_forward_vel(&mut mv, 0.0);
                            self.apply_move_state(mv);
                        }
                    }
                    step::GroundStep::None => {}
                }
                self.update_moving_animation(self.face_angle.0 .0);
                return false;
            }
            moving::ids::MOVE_PUNCHING => {
                if moving::should_begin_sliding(
                    self.input,
                    self.forward_vel,
                    self.floor_info.angle,
                    self.face_angle.0 .0,
                    self.terrain_is_slide,
                ) {
                    self.set_action(stationary::ids::BEGIN_SLIDING);
                    return true;
                }
                if self.action_state == 0 && has(stationary::input_flags::A_DOWN) {
                    self.set_action(jumps::ids::JUMP_KICK);
                    return true;
                }
                self.action_state = 1;
                let prev_act = self.action;
                let _ = self.update_punch_sequence(grid);
                if self.action != prev_act {
                    return false;
                }
                let mut mv = self.to_move_state();
                if mv.forward_vel >= 0.0 {
                    let _ = moving::apply_slope_decel(&mut mv, &self.floor_info, 0.5);
                } else {
                    mv.forward_vel = (mv.forward_vel + 8.0).min(0.0);
                    moving::apply_slope_accel(&mut mv, &self.floor_info);
                }
                self.apply_move_state(mv);
                let mut st = self.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);
                match res {
                    step::GroundStep::LeftGround => {
                        self.set_action(actions::ACT_FREEFALL);
                    }
                    step::GroundStep::HitWallStopQsteps
                    | step::GroundStep::HitWallContinueQsteps => {
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, 0.0);
                        self.apply_move_state(mv);
                    }
                    step::GroundStep::None => {
                        self.particle_flags |= particulas::flags::DUST;
                    }
                }
                return false;
            }
            _ => {}
        }

        let start_yaw = self.face_angle.0 .0;

        // Cancelaciones de `act_walking` / `act_hold_walking`, en el orden exacto de C (`mario_actions_moving.c:776-810`).
        if moving::should_begin_sliding(
            self.input,
            self.forward_vel,
            self.floor_info.angle,
            self.face_angle.0 .0,
            self.terrain_is_slide,
        ) {
            self.held = None;
            self.set_action(stationary::ids::BEGIN_SLIDING);
            return true;
        }

        if self.is_holding() {
            if has(stationary::input_flags::B_PRESSED) {
                self.set_action(full_actions::catalog::ACT_THROWING);
                return true;
            }
            if has(stationary::input_flags::A_PRESSED) {
                self.set_jumping_action(actions::ACT_JUMP, 0);
                return true;
            }
            if has(stationary::input_flags::UNKNOWN_5) {
                self.set_action(actions::ACT_DECELERATING);
                return true;
            }
            if has(stationary::input_flags::Z_PRESSED) {
                self.held = None;
                self.set_action(actions::ACT_CROUCH_SLIDE);
                return true;
            }
        } else {
            if has(stationary::input_flags::FIRST_PERSON) {
                self.begin_braking_action();
                return true;
            }
            if has(stationary::input_flags::A_PRESSED) {
                self.set_jump_from_landing();
                return true;
            }
            if self.check_ground_dive_or_punch() {
                return true;
            }
            if has(stationary::input_flags::UNKNOWN_5) {
                self.begin_braking_action();
                return true;
            }
            // Darse la vuelta pide el stick atrás **y** ir rápido (`>= 16.0`).
            if moving::analog_stick_held_back(self.intended_yaw.0, self.face_angle.0 .0)
                && self.forward_vel >= moving::BRAKE_MIN_SPEED
            {
                self.set_action(actions::ACT_TURNING_AROUND);
                return true;
            }
            if has(stationary::input_flags::Z_PRESSED) {
                self.set_action(actions::ACT_CROUCH_SLIDE);
                return true;
            }
        }

        self.action_state = 0;

        let mut mv = self.to_move_state();
        // `update_walking_speed` (`mario_actions_moving.c:446`, `#27` `MAS-30` / `ES2-27`):
        // con `quicksandDepth > 10.0`, la velocidad objetivo (`intendedMag <= 32`) se multiplica
        // por `6.25 / quicksandDepth`, frenando 1.0 u/cuadro en lugar de recortar en seco a `< 0.6`.
        let eff_intended_mag = if self.quicksand_depth > 10.0 {
            self.intended_mag.min(32.0) * (6.25 / self.quicksand_depth)
        } else {
            self.intended_mag
        };
        moving::update_walking_speed(
            &mut mv,
            &self.floor_info,
            eff_intended_mag,
            self.intended_yaw.0,
        );
        self.apply_move_state(mv);

        let mut st = self.to_step_state();
        let result = step::perform_ground_step(&mut st, grid);
        self.apply_step_state(st);

        match result {
            step::GroundStep::LeftGround => {
                if !self.is_holding() && self.check_ledge_climb_down(grid) {
                    return false;
                }
                self.set_action(actions::ACT_FREEFALL);
                return false;
            }
            step::GroundStep::HitWallStopQsteps | step::GroundStep::HitWallContinueQsteps => {
                // `push_or_sidle_wall` (`mario_actions_moving.c:678-705`): recorta la velocidad a 6.0.
                if self.forward_vel > 6.0 {
                    let mut mv = self.to_move_state();
                    moving::set_forward_vel(&mut mv, 6.0);
                    self.apply_move_state(mv);
                }
                if let Some(n) = self.wall_normal(grid) {
                    let wall_angle = atan2s(n.z, n.x);
                    let d_wall = wall_angle.wrapping_sub(self.face_angle.0 .0);
                    if d_wall > -0x71C8 && d_wall < 0x71C8 {
                        self.action_state = 1;
                        self.action_arg = wall_angle.wrapping_add(-0x8000_i32 as i16) as u16 as u32;
                    }
                }
                self.walk_anim_state = 0;
            }
            step::GroundStep::None => {
                if self.intended_mag - self.forward_vel > 16.0 {
                    self.particle_flags |= particulas::flags::DUST;
                }
            }
        }

        self.update_moving_animation(start_yaw);

        false
    }

    /// Equivalente a `check_ledge_climb_down` (`mario_actions_moving.c:99-128`): al caminar
    /// despacio (`< 10.0 u/frame`) sobre un borde con caída `> 160 u`, Mario baja colgado.
    fn check_ledge_climb_down(&mut self, grid: &SpatialCollisionGrid) -> bool {
        if self.forward_vel >= 10.0 {
            return false;
        }
        let hits = grid.find_wall_collisions(self.pos, -10.0, 10.0);
        if hits.num_walls == 0 {
            return false;
        }
        let pushed = hits.pos;
        let Some(fh) = grid.find_floor(pushed) else {
            return false;
        };
        if pushed.y - fh.height <= 160.0 {
            return false;
        }
        let wall_ref = hits.walls[hits.num_walls.saturating_sub(1)];
        let Some(wall) = wall_ref.and_then(|r| grid.surface(r)) else {
            return false;
        };
        let wall_angle = atan2s(wall.normal.z, wall.normal.x);
        let wall_dyaw = wall_angle.wrapping_sub(self.face_angle.0 .0);
        if wall_dyaw > -0x4000 && wall_dyaw < 0x4000 {
            self.pos.x = pushed.x - 20.0 * wall.normal.x;
            self.pos.z = pushed.z - 20.0 * wall.normal.z;
            self.face_angle.1 = Angle::ZERO;
            self.face_angle.0 = Angle(wall_angle.wrapping_add(-0x8000_i32 as i16));
            self.set_action(full_actions::catalog::ACT_LEDGE_CLIMB_DOWN);
            self.set_animation(animation::ids::CLIMB_DOWN_LEDGE);
            return true;
        }
        false
    }

    fn cycle_idle_head_animation(&mut self) {
        if self.is_holding() {
            self.set_visual_animation(animation::ids::IDLE_WITH_LIGHT_OBJ);
            return;
        }
        const CICLO_IDLE: [u16; 3] = [
            animation::ids::IDLE_HEAD_LEFT,
            animation::ids::IDLE_HEAD_RIGHT,
            animation::ids::IDLE_HEAD_CENTER,
        ];
        let id = CICLO_IDLE[(self.idle_anim_phase as usize) % 3];
        self.set_visual_animation(id);
        if self.visual_anim.id.is_some() && self.visual_anim.is_at_end() {
            self.idle_anim_phase = (self.idle_anim_phase + 1) % 3;
        }
    }

    fn update_stationary_animation(&mut self) {
        match self.config_action() {
            stationary::ids::IDLE => self.cycle_idle_head_animation(),
            stationary::ids::START_CROUCHING => {
                self.set_visual_animation(animation::ids::START_CROUCHING);
            }
            stationary::ids::CROUCHING => {
                self.set_visual_animation(animation::ids::CROUCHING);
            }
            stationary::ids::STOP_CROUCHING => {
                self.set_visual_animation(animation::ids::STOP_CROUCHING);
            }
            stationary::ids::STANDING_AGAINST_WALL => {
                self.set_visual_animation(animation::ids::STAND_AGAINST_WALL);
            }
            stationary::ids::PUNCHING => {
                self.set_visual_animation(animation::ids::FIRST_PUNCH);
            }
            stationary::ids::PANTING => {
                self.set_visual_animation(animation::ids::WALK_PANTING);
            }
            stationary::ids::SHOCKWAVE_BOUNCE => {
                self.set_visual_animation(animation::ids::SHOCKED);
            }
            _ => self.cycle_idle_head_animation(),
        }
    }

    /// Reimplementación exacta de `anim_and_audio_for_walk`, `anim_and_audio_for_hold_walk`,
    /// `tilt_body_walking` y `tilt_body_running` (`src/game/mario_actions_moving.c:69-88, 525-742`)
    /// sin mutar `action_timer`, `particle_flags` ni el reloj de duración [`Self::anim`].
    fn update_moving_animation(&mut self, start_yaw: i16) {
        match self.config_action() {
            moving::ids::BRAKING => {
                self.set_visual_animation(animation::ids::SKID_ON_GROUND);
                return;
            }
            moving::ids::DECELERATING => {
                if self.floor_info.class == moving::FloorClass::VerySlippery {
                    if self.is_holding() {
                        self.set_visual_animation(animation::ids::IDLE_WITH_LIGHT_OBJ);
                    } else {
                        self.set_visual_animation(animation::ids::IDLE_HEAD_LEFT);
                    }
                } else if self.is_holding() {
                    let accel = ((self.forward_vel.abs() * 65_536.0) as i32).max(0x1000);
                    self.set_visual_anim_with_accel(animation::ids::WALK_WITH_LIGHT_OBJ, accel);
                    self.trigger_step_sound(12, 62);
                } else {
                    let accel = ((self.forward_vel.abs() * 0.25 * 65_536.0) as i32).max(0x1000);
                    self.set_visual_anim_with_accel(animation::ids::WALKING, accel);
                    self.trigger_step_sound(10, 49);
                }
                return;
            }
            moving::ids::TURNING_AROUND => {
                let anim = if self.forward_vel >= moving::TURN_AROUND_PART2_SPEED {
                    animation::ids::TURNING_PART1
                } else {
                    animation::ids::TURNING_PART2
                };
                self.set_visual_animation(anim);
                return;
            }
            moving::ids::FINISH_TURNING_AROUND => {
                self.set_visual_animation(animation::ids::TURNING_PART2);
                return;
            }
            moving::ids::MOVE_PUNCHING => {
                self.set_visual_animation(animation::ids::FIRST_PUNCH);
                return;
            }
            _ => {}
        }

        // Cuando el stick está suelto y Mario ya deceleró al reposo (< 1.5 u/frame), reproduce el
        // ciclo natural de reposo en vez de marchar en el sitio.
        if self.intended_mag == 0.0 && self.forward_vel.abs() < 1.5 {
            self.walk_anim_state = 0;
            self.torso_angle = [0, 0, 0];
            self.walking_pitch = 0;
            self.cycle_idle_head_animation();
            return;
        }

        // Tramo de deceleración con stick suelto (`intended_mag == 0`, `forward_vel >= 1.5`):
        // equivalente a `act_decelerating` (`mario_actions_moving.c:1098-1104`).
        if self.intended_mag == 0.0 {
            if self.is_holding() {
                let accel = ((self.forward_vel.abs() * 65_536.0) as i32).max(0x1000);
                self.set_visual_anim_with_accel(animation::ids::WALK_WITH_LIGHT_OBJ, accel);
                self.trigger_step_sound(12, 62);
            } else {
                let accel = ((self.forward_vel.abs() * 0.25 * 65_536.0) as i32).max(0x1000);
                self.set_visual_anim_with_accel(animation::ids::WALKING, accel);
                self.trigger_step_sound(10, 49);
            }
            self.update_tilt_body_walking(start_yaw);
            self.walking_pitch =
                moving::approach_s32(i32::from(self.walking_pitch), 0, 0x800, 0x800) as i16;
            return;
        }

        if self.is_holding() {
            let val04 = self.intended_mag.max(self.forward_vel).max(2.0);
            for _ in 0..4 {
                match self.walk_anim_state {
                    0 => {
                        if val04 > 6.0 {
                            self.walk_anim_state = 1;
                        } else {
                            let accel = ((val04 * 65_536.0) as i32).max(0x1000);
                            self.set_visual_anim_with_accel(
                                animation::ids::SLOW_WALK_WITH_LIGHT_OBJ,
                                accel,
                            );
                            self.trigger_step_sound(12, 62);
                            break;
                        }
                    }
                    1 => {
                        if val04 < 3.0 {
                            self.walk_anim_state = 0;
                        } else if val04 > 11.0 {
                            self.walk_anim_state = 2;
                        } else {
                            let accel = ((val04 * 65_536.0) as i32).max(0x1000);
                            self.set_visual_anim_with_accel(
                                animation::ids::WALK_WITH_LIGHT_OBJ,
                                accel,
                            );
                            self.trigger_step_sound(12, 62);
                            break;
                        }
                    }
                    _ => {
                        if val04 < 8.0 {
                            self.walk_anim_state = 1;
                        } else {
                            let accel = ((val04 * 0.5 * 65_536.0) as i32).max(0x1000);
                            self.set_visual_anim_with_accel(
                                animation::ids::RUN_WITH_LIGHT_OBJ,
                                accel,
                            );
                            self.trigger_step_sound(10, 49);
                            break;
                        }
                    }
                }
            }
            self.torso_angle = [0, 0, 0];
            self.walking_pitch = 0;
            return;
        }

        let val04 = self.intended_mag.max(self.forward_vel).max(4.0);
        let mut target_pitch: i16 = 0;
        for _ in 0..4 {
            match self.walk_anim_state {
                0 => {
                    if val04 > 8.0 {
                        self.walk_anim_state = 2;
                    } else {
                        let accel = ((val04 * 0.25 * 65_536.0) as i32).max(0x1000);
                        self.set_visual_anim_with_accel(animation::ids::START_TIPTOE, accel);
                        self.trigger_step_sound(7, 22);
                        if self.visual_anim.is_past_frame(23) {
                            self.walk_anim_state = 2;
                        }
                        break;
                    }
                }
                1 => {
                    if val04 > 8.0 {
                        self.walk_anim_state = 2;
                    } else {
                        let accel = ((val04 * 65_536.0) as i32).max(0x1000);
                        self.set_visual_anim_with_accel(animation::ids::TIPTOE, accel);
                        self.trigger_step_sound(14, 72);
                        break;
                    }
                }
                2 => {
                    if val04 < 5.0 {
                        self.walk_anim_state = 1;
                    } else if val04 > 22.0 {
                        self.walk_anim_state = 3;
                    } else {
                        let accel = ((val04 * 0.25 * 65_536.0) as i32).max(0x1000);
                        self.set_visual_anim_with_accel(animation::ids::WALKING, accel);
                        self.trigger_step_sound(10, 49);
                        break;
                    }
                }
                _ => {
                    if val04 < 18.0 {
                        self.walk_anim_state = 2;
                    } else {
                        let accel = ((val04 * 0.25 * 65_536.0) as i32).max(0x1000);
                        self.set_visual_anim_with_accel(animation::ids::RUNNING, accel);
                        self.trigger_step_sound(9, 45);
                        target_pitch = self.compute_tilt_body_running();
                        break;
                    }
                }
            }
        }

        self.walking_pitch = moving::approach_s32(
            i32::from(self.walking_pitch),
            i32::from(target_pitch),
            0x800,
            0x800,
        ) as i16;
        self.update_tilt_body_walking(start_yaw);
    }

    fn compute_tilt_body_running(&self) -> i16 {
        let n_fwd = self.floor_info.steepness
            * coss(self.floor_info.angle.wrapping_sub(self.face_angle.0 .0));
        let slope_pitch = atan2s(self.floor_info.normal_y, -n_fwd);
        let scaled = (f32::from(slope_pitch) * self.forward_vel / 40.0) as i16;
        scaled.wrapping_neg()
    }

    fn update_tilt_body_walking(&mut self, start_yaw: i16) {
        if matches!(
            self.visual_anim.id,
            Some(animation::ids::WALKING | animation::ids::RUNNING)
        ) {
            let d_yaw = f32::from(self.face_angle.0 .0.wrapping_sub(start_yaw));
            let roll_target = (-(d_yaw * self.forward_vel / 12.0)).clamp(-5_461.0, 5_461.0) as i32;
            let pitch_target = (self.forward_vel * 170.0).clamp(0.0, 5_461.0) as i32;
            self.torso_angle[2] =
                moving::approach_s32(i32::from(self.torso_angle[2]), roll_target, 0x400, 0x400)
                    as i16;
            self.torso_angle[0] =
                moving::approach_s32(i32::from(self.torso_angle[0]), pitch_target, 0x400, 0x400)
                    as i16;
        } else {
            self.torso_angle[0] = 0;
            self.torso_angle[2] = 0;
        }
    }

    fn update_airborne_animation(&mut self) {
        let id = match self.config_action() {
            jumps::ids::JUMP | jumps::ids::STEEP_JUMP => {
                if self.is_holding() {
                    animation::ids::JUMP_WITH_LIGHT_OBJ
                } else {
                    animation::ids::SINGLE_JUMP
                }
            }
            jumps::ids::DOUBLE_JUMP => {
                if self.vel.y >= 0.0 {
                    animation::ids::DOUBLE_JUMP_RISE
                } else {
                    animation::ids::DOUBLE_JUMP_FALL
                }
            }
            jumps::ids::TRIPLE_JUMP => animation::ids::TRIPLE_JUMP,
            jumps::ids::BACKFLIP => animation::ids::BACKFLIP,
            jumps::ids::SIDE_FLIP => animation::ids::SLIDEFLIP,
            actions::ACT_LONG_JUMP => {
                if self.forward_vel > 25.0 {
                    animation::ids::FAST_LONGJUMP
                } else {
                    animation::ids::SLOW_LONGJUMP
                }
            }
            jumps::ids::WALL_KICK_AIR => animation::ids::SLIDEJUMP,
            jumps::ids::DIVE => animation::ids::DIVE,
            jumps::ids::GROUND_POUND => animation::ids::GROUND_POUND,
            jumps::ids::JUMP_KICK => animation::ids::AIR_KICK,
            sliding::ids::FORWARD_ROLLOUT => animation::ids::FORWARD_SPINNING,
            sliding::ids::BACKWARD_ROLLOUT => animation::ids::BACKWARD_SPINNING,
            _ => {
                if self.is_holding() {
                    animation::ids::FALL_WITH_LIGHT_OBJ
                } else {
                    animation::ids::GENERAL_FALL
                }
            }
        };
        self.set_visual_animation(id);
    }

    fn sync_fallback_animation(&mut self) {
        if (self.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_CUTSCENE {
            return;
        }
        if let Some(kb) = knockback::air_knockback(self.action) {
            let id = if kb.speed.is_some_and(|s| s < 0.0) || self.forward_vel < 0.0 {
                animation::ids::BACKWARD_AIR_KB
            } else {
                animation::ids::SOFT_FRONT_KB
            };
            self.set_visual_animation(id);
            return;
        }
        match self.action & actions::ACT_GROUP_MASK {
            actions::ACT_GROUP_AIRBORNE => self.update_airborne_animation(),
            actions::ACT_GROUP_MOVING => self.update_moving_animation(self.face_angle.0 .0),
            actions::ACT_GROUP_SUBMERGED => {
                self.set_visual_animation(self.water_anim());
            }
            _ => self.update_stationary_animation(),
        }
    }

    /// Un frame de retroceso en tierra.
    ///
    /// Equivalente a `common_ground_knockback_action`.
    ///
    /// # El frame de animación va por el temporizador
    ///
    /// La referencia usa el frame de la animación que está sonando para decidir cuándo Mario
    /// deja de resbalar. Sin sistema de animación se usa el temporizador de la acción, que
    /// avanza igual —uno por frame desde que empieza la acción— y por tanto coincide
    /// mientras la animación no se reinicie ni salte.
    ///
    /// **Es un sustituto, no una equivalencia.** Cuando haya animaciones, este es el sitio
    /// donde hay que leer el frame de verdad; y el salto a reposo al terminar la animación
    /// sigue pendiente por lo mismo.
    fn step_ground_knockback(
        &mut self,
        grid: &SpatialCollisionGrid,
        kb: knockback::GroundKnockback,
    ) -> bool {
        // El frame sale del reloj de animación, que es de donde lo saca la referencia.
        // Antes era el temporizador de la acción, como sustituto.
        let anim_frame = self
            .set_animation(kb.anim)
            .map_or_else(|| i32::from(self.action_timer), i32::from);

        let mut mv = self.to_move_state();
        knockback::ground_knockback_speed(&mut mv, &self.floor_info, anim_frame, kb.slide_until);
        self.apply_move_state(mv);

        let mut st = self.to_step_state();
        let result = step::perform_ground_step(&mut st, grid);
        self.apply_step_state(st);

        if result == step::GroundStep::LeftGround {
            // El sentido lo decide el signo que la velocidad tenga AHORA, no el que tenía al
            // recibir el golpe: un rebote contra una pared puede haberlo invertido.
            self.set_action_with_arg(
                knockback::air_knockback_for(self.forward_vel),
                self.action_arg,
            );
            return true;
        }

        // Morir durante el retroceso tiene acción propia en las variantes fuertes.
        if self.health < knockback::DEATH_HEALTH {
            self.set_action(kb.death.unwrap_or(knockback::ids::STANDING_DEATH));
            return true;
        }

        // Y al terminar la animación, Mario se levanta con 30 cuadros de invulnerabilidad si hubo daño (`#64` `MAI-48`).
        if self.is_anim_at_end() {
            if self.action_arg > 0 || self.hurt_counter > 0 {
                self.invinc_timer = knockback::INVINCIBILITY_FRAMES;
            }
            self.set_action(actions::ACT_IDLE);
            return true;
        }

        false
    }

    /// Un frame de retroceso en el aire.
    ///
    /// Equivalente a `common_air_knockback_step`.
    ///
    /// Chocar con una pared **invierte la velocidad**: Mario sale rebotado en el sentido
    /// contrario y el retroceso continúa. Es lo que hace que salir despedido contra una
    /// pared estrecha lo mande de vuelta.
    fn step_air_knockback(
        &mut self,
        grid: &SpatialCollisionGrid,
        kb: knockback::AirKnockback,
    ) -> bool {
        // `check_wall_kick` (`mario_actions_airborne.c:1150-1158`) en `BACKWARD_AIR_KB`,
        // `FORWARD_AIR_KB` y `SOFT_BONK`.
        if matches!(
            kb.id,
            knockback::ids::BACKWARD_AIR_KB
                | knockback::ids::FORWARD_AIR_KB
                | knockback::ids::SOFT_BONK
        ) && (self.input & stationary::input_flags::A_PRESSED) != 0
            && self.wall_kick_timer != 0
            && self.prev_action == jumps::ids::AIR_HIT_WALL
        {
            self.face_angle.0 = Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
            self.set_action(jumps::ids::WALL_KICK_AIR);
            return true;
        }

        // Los retrocesos por golpe imponen su velocidad cada frame; los de haber sido
        // lanzado conservan la que traigan.
        let speed = kb.speed.unwrap_or(self.forward_vel);
        let mut mv = self.to_move_state();
        moving::set_forward_vel(&mut mv, speed);
        self.apply_move_state(mv);

        let mut st = self.to_step_state();
        let result = air::perform_air_step(&mut st, grid, 0);
        self.apply_step_state(st);

        if self.vel.y >= 0.0 {
            self.peak_height = self.pos.y;
        }

        let gravity_ctx = step::GravityContext {
            action: self.action,
            a_down: false,
            unknown_08: false,
            wing_cap: false,
            getting_blown_gravity: 0.0,
        };
        self.vel.y = step::apply_gravity(&gravity_ctx, self.vel.y);

        match result {
            step::AirStep::Landed => {
                let ctx = knockback::FallContext {
                    peak_height: self.peak_height,
                    pos_y: self.pos.y,
                    vel_y: self.vel.y,
                    floor_normal_y: self.floor_info.normal_y,
                    floor_is_slippery: moving::floor_is_slippery(
                        self.floor_info.class,
                        self.floor_info.normal_y,
                        self.terrain_is_slide,
                    ),
                    floor_is_burning: self.floor_type == crate::collision::SurfaceType::BURNING,
                    terrain_is_soft: self.is_soft_terrain(),
                    floor_is_hard: self.is_hard_floor(),
                    twirling: false,
                    cap_on_head: self.cap_on_head,
                };
                let (desenlace, dano) = knockback::check_fall_damage(&ctx);
                self.hurt_counter = self.hurt_counter.saturating_add(dano);

                let destino = match desenlace {
                    knockback::FallOutcome::Stuck => knockback::ids::FEET_STUCK_IN_GROUND,
                    knockback::FallOutcome::HardFall => kb.hard_fall,
                    // El daño leve no cambia el destino: solo resta salud.
                    knockback::FallOutcome::Damaged | knockback::FallOutcome::None => kb.land,
                };
                self.set_action_with_arg(destino, self.action_arg);
                self.vel.y = 0.0;
                true
            }
            step::AirStep::HitWall => {
                let st = self.to_step_state();
                // Con `false`: da media vuelta al rumbo y conserva la velocidad.
                let (yaw, _) =
                    physics::bonk_reflection(&st, self.wall_normal(grid), self.forward_vel, false);
                self.face_angle.0 = Angle(yaw);

                if self.vel.y > 0.0 {
                    self.vel.y = 0.0;
                }

                // La velocidad se invierte: el retroceso sigue, en sentido contrario.
                let mut mv = self.to_move_state();
                moving::set_forward_vel(&mut mv, -speed);
                self.apply_move_state(mv);
                false
            }
            _ => false,
        }
    }

    /// Un frame deslizándose.
    ///
    /// Equivalente a `common_slide_action_with_jump` más `common_slide_action`.
    ///
    /// La salida con botones está **cerrada los primeros cinco frames** en todos los
    /// deslizamientos menos la zambullida. El temporizador deja de subir al llegar a cinco,
    /// así que a partir de ahí la salida queda abierta para siempre: es una espera inicial,
    /// no una ventana.
    fn step_sliding(&mut self, grid: &SpatialCollisionGrid, cfg: sliding::SlideConfig) -> bool {
        let input_bits = self.input;
        let has = move |f: u16| input_bits & f != 0;

        // `act_crouch_slide` (`mario_actions_moving.c:1456-1491`): ventana inmediata de 30 frames
        // para Salto Largo (`A` con `forward_vel > 10`) y Patada Deslizante (`B` con `forward_vel >= 10`).
        if cfg.id == moving::ids::CROUCH_SLIDE {
            if has(stationary::input_flags::ABOVE_SLIDE) {
                self.set_action(moving::ids::BUTT_SLIDE);
                return true;
            }
            if self.action_timer < 30 {
                self.action_timer += 1;
                if has(stationary::input_flags::A_PRESSED) && self.forward_vel > 10.0 {
                    self.set_jumping_action(actions::ACT_LONG_JUMP, 0);
                    return true;
                }
            }
            if has(stationary::input_flags::B_PRESSED) {
                if self.forward_vel >= 10.0 {
                    self.set_action(full_actions::catalog::ACT_SLIDE_KICK);
                } else {
                    self.set_action_with_arg(actions::ACT_MOVE_PUNCHING, 9);
                }
                return true;
            }
            if has(stationary::input_flags::A_PRESSED) {
                self.set_jumping_action(actions::ACT_JUMP, 0);
                return true;
            }
            if has(stationary::input_flags::FIRST_PERSON) {
                self.set_action(actions::ACT_BRAKING);
                return true;
            }
        } else {
            let abierto = !cfg.gated || self.action_timer >= sliding::SLIDE_EXIT_GATE;
            if abierto {
                match cfg.exit {
                    sliding::SlideExit::Jump(a) if has(stationary::input_flags::A_PRESSED) => {
                        self.set_jumping_action(a, 0);
                        return true;
                    }
                    sliding::SlideExit::Rollout
                        if !has(stationary::input_flags::ABOVE_SLIDE)
                            && (has(stationary::input_flags::A_PRESSED)
                                || has(stationary::input_flags::B_PRESSED)) =>
                    {
                        let cero_adelante = cfg.id != sliding::ids::DIVE_SLIDE;
                        self.held = None;
                        self.set_action(sliding::rollout_action(self.forward_vel, cero_adelante));
                        return true;
                    }
                    _ => {}
                }
            } else {
                self.action_timer += 1;
            }
        }

        let mut mv = self.to_move_state();
        let parado = sliding::update_sliding(
            &mut mv,
            &self.floor_info,
            self.intended_yaw.0,
            self.intended_mag,
            cfg.stop_speed,
        );
        self.apply_move_state(mv);

        if parado {
            self.set_action(cfg.stop);
            return true;
        }

        let anim_slide = match cfg.id {
            moving::ids::BUTT_SLIDE => {
                if self.is_holding() {
                    animation::ids::SLIDING_ON_BOTTOM_WITH_LIGHT_OBJ
                } else {
                    animation::ids::SLIDE
                }
            }
            sliding::ids::STOMACH_SLIDE | sliding::ids::DIVE_SLIDE => animation::ids::SLIDE_DIVE,
            moving::ids::CROUCH_SLIDE => animation::ids::CROUCHING,
            _ => animation::ids::SLIDE,
        };
        self.set_visual_animation(anim_slide);

        let mut st = self.to_step_state();
        let result = step::perform_ground_step(&mut st, grid);
        self.apply_step_state(st);

        match result {
            step::GroundStep::LeftGround => {
                self.set_action(cfg.air);
                true
            }
            step::GroundStep::HitWallStopQsteps | step::GroundStep::HitWallContinueQsteps => {
                // Contra un suelo que no resbala, chocar duele. Contra uno que sí, el
                // deslizamiento rebota y sigue.
                if moving::floor_is_slippery(
                    self.floor_info.class,
                    self.floor_info.normal_y,
                    self.terrain_is_slide,
                ) {
                    if let Some(n) = self.wall_normal(grid) {
                        let mut mv = self.to_move_state();
                        sliding::slide_wall_reflect(&mut mv, atan2s(n.z, n.x));
                        self.apply_move_state(mv);
                    }
                    false
                } else {
                    match sliding::slide_bonk(self.forward_vel, sliding::ids::GROUND_BONK, cfg.stop)
                    {
                        sliding::SlideBonk::Hard(a) => {
                            // Con `true`: conserva el rumbo reflejado e invierte la
                            // velocidad, que es como sale despedido de un choque fuerte.
                            let st = self.to_step_state();
                            let (yaw, vel) = physics::bonk_reflection(
                                &st,
                                self.wall_normal(grid),
                                self.forward_vel,
                                true,
                            );
                            self.face_angle.0 = Angle(yaw);
                            self.forward_vel = vel;
                            self.set_action(a);
                        }
                        sliding::SlideBonk::Soft(a) => {
                            let mut mv = self.to_move_state();
                            moving::set_forward_vel(&mut mv, 0.0);
                            self.apply_move_state(mv);
                            self.set_action(a);
                        }
                    }
                    true
                }
            }
            step::GroundStep::None => false,
        }
    }

    /// Normal de la última pared tocada, si la hay.
    pub(crate) fn wall_normal(&self, grid: &SpatialCollisionGrid) -> Option<Vec3f> {
        let w = self.wall?;
        grid.surface(w).map(|s| s.normal)
    }

    /// Rebote ardiente contra pared de lava (`lava_boost_on_wall`, `mario_actions_airborne.c:45-59`).
    pub(crate) fn lava_boost_on_wall(&mut self, grid: &SpatialCollisionGrid) {
        if let Some(n) = self.wall_normal(grid) {
            self.face_angle.0 = Angle(atan2s(n.z, n.x));
        }
        if self.forward_vel < 24.0 {
            self.forward_vel = 24.0;
        }
        if !self.metal_cap {
            self.hurt_counter =
                self.hurt_counter
                    .saturating_add(if self.cap_on_head { 12 } else { 18 });
        }
        self.held = None;
        self.set_action_with_arg(full_actions::catalog::ACT_LAVA_BOOST, 1);
    }

    /// Aplica `update_air_without_turn` al estado horizontal de Mario.
    pub(crate) fn apply_air_without_turn(&mut self) {
        let control_input = airborne::AirControlInput {
            action: self.action,
            nonzero_analog: self.intended_mag > 0.0,
            intended_yaw: self.intended_yaw.0,
            intended_mag: self.intended_mag,
        };
        let control = airborne::update_air_without_turn(
            control_input,
            self.forward_vel,
            self.face_angle.0 .0,
        );
        self.forward_vel = control.forward_vel;
        self.face_angle.0 = Angle(control.face_yaw);
        self.slide_vel_x = control.slide_vel_x;
        self.slide_vel_z = control.slide_vel_z;
        self.vel.x = control.slide_vel_x;
        self.vel.z = control.slide_vel_z;
    }

    /// Vuelca el estado a la forma que consume el modelo de velocidad.
    pub(crate) fn to_move_state(&self) -> moving::MoveState {
        moving::MoveState {
            forward_vel: self.forward_vel,
            face_yaw: self.face_angle.0 .0,
            slide_vel_x: self.slide_vel_x,
            slide_vel_z: self.slide_vel_z,
            slide_yaw: self.slide_yaw,
            vel: (self.vel.x, self.vel.y, self.vel.z),
        }
    }

    /// Recoge lo que el modelo de velocidad escribió.
    pub(crate) fn apply_move_state(&mut self, mv: moving::MoveState) {
        self.forward_vel = mv.forward_vel;
        self.face_angle.0 = Angle(mv.face_yaw);
        self.slide_vel_x = mv.slide_vel_x;
        self.slide_vel_z = mv.slide_vel_z;
        self.slide_yaw = mv.slide_yaw;
        self.vel = Vec3f::new(mv.vel.0, mv.vel.1, mv.vel.2);
    }

    /// Un frame en el aire: control, paso de aire, desenlace y gravedad.
    ///
    /// # El orden es el de la referencia
    ///
    /// La gravedad se aplica **después** del paso, no antes. Aplicarla primero cambiaría la
    /// velocidad con la que el paso sondea la colisión, y con ella el frame exacto en que
    /// Mario aterriza.
    fn step_airborne(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // La primera cancelación del grupo. Ver `check_water_plunge`.
        if self.check_water_plunge() {
            return true;
        }

        if let Some(cancel) = full_actions::try_step_extended_airborne(self, grid) {
            return cancel;
        }

        // Los retrocesos aéreos no tienen control: velocidad impuesta y a esperar el suelo.
        if let Some(kb) = knockback::air_knockback(self.action) {
            return self.step_air_knockback(grid, *kb);
        }

        let base = self.config_action();
        let a_down = (self.input & stationary::input_flags::A_DOWN) != 0;

        // Acciones aéreas con despacho propio (`mario_actions_airborne.c`):
        // `ACT_AIR_HIT_WALL`, `ACT_DIVE`, `ACT_GROUND_POUND`, `ACT_WATER_JUMP`,
        // `ACT_FORWARD_ROLLOUT` / `ACT_BACKWARD_ROLLOUT` y `ACT_BUTT_SLIDE_AIR`.
        match base {
            jumps::ids::AIR_HIT_WALL => {
                self.held = None;
                self.action_timer = self.action_timer.saturating_add(1);
                if self.action_timer <= 2 {
                    if (self.input & stationary::input_flags::A_PRESSED) != 0 {
                        self.vel.y = 52.0;
                        self.face_angle.0 =
                            Angle(self.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16));
                        self.set_action(jumps::ids::WALL_KICK_AIR);
                        return true;
                    }
                } else if self.forward_vel >= 38.0 {
                    self.wall_kick_timer = 5;
                    if self.vel.y > 0.0 {
                        self.vel.y = 0.0;
                    }
                    self.particle_flags |= particulas::flags::VERTICAL_STAR;
                    self.set_action(knockback::ids::BACKWARD_AIR_KB);
                    return true;
                } else {
                    self.wall_kick_timer = 5;
                    if self.vel.y > 0.0 {
                        self.vel.y = 0.0;
                    }
                    if self.forward_vel > 8.0 {
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, -8.0);
                        self.apply_move_state(mv);
                    }
                    self.set_action(knockback::ids::SOFT_BONK);
                    return true;
                }
                let _ = self.set_animation(animation::ids::START_WALLKICK);
                // En N64 `!AVOID_UB` (`mario_actions_airborne.c:1344-1350`), la primera pasada
                // (`action_timer == 1`) devuelve `$v0 != 0` y se reejecuta una segunda vez en el
                // mismo frame (`action_timer == 2`, `$v0 == 0`), dejando a Mario suspendido
                // exactamente 1 frame en lugar de 3.
                return self.action_timer == 1;
            }
            jumps::ids::DIVE => {
                self.set_animation(animation::ids::DIVE);
                self.apply_air_without_turn();
                let mut st = self.to_step_state();
                let res = air::perform_air_step(&mut st, grid, 0);
                self.apply_step_state(st);
                if self.vel.y >= 0.0 {
                    self.peak_height = self.pos.y;
                }
                let gctx = step::GravityContext {
                    action: self.action,
                    a_down,
                    unknown_08: self.gravity_var_jump,
                    wing_cap: self.wing_cap,
                    getting_blown_gravity: 0.0,
                };
                self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                match res {
                    step::AirStep::None if self.vel.y < 0.0 && self.face_angle.1 .0 > -0x2AAA => {
                        let next = (i32::from(self.face_angle.1 .0) - 0x200).max(-0x2AAA);
                        self.face_angle.1 = Angle(next as i16);
                    }
                    step::AirStep::Landed => {
                        self.face_angle.1 = Angle::ZERO;
                        self.vel.y = 0.0;
                        let destino = if self.is_holding() {
                            full_actions::catalog::ACT_DIVE_PICKING_UP
                        } else {
                            sliding::ids::DIVE_SLIDE
                        };
                        self.set_action(destino);
                    }
                    step::AirStep::HitWall => {
                        let st = self.to_step_state();
                        let (yaw, vel) = physics::bonk_reflection(
                            &st,
                            self.wall_normal(grid),
                            self.forward_vel,
                            true,
                        );
                        self.face_angle.0 = Angle(yaw);
                        self.face_angle.1 = Angle::ZERO;
                        if self.vel.y > 0.0 {
                            self.vel.y = 0.0;
                        }
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, vel);
                        self.apply_move_state(mv);
                        self.particle_flags |= particulas::flags::VERTICAL_STAR;
                        self.held = None;
                        self.set_action(knockback::ids::BACKWARD_AIR_KB);
                    }
                    step::AirStep::HitLavaWall => {
                        self.face_angle.1 = Angle::ZERO;
                        self.lava_boost_on_wall(grid);
                    }
                    _ => {}
                }
                return false;
            }
            jumps::ids::GROUND_POUND => {
                if self.action_state == 0 {
                    if self.action_timer < 10 {
                        let y_off = (20_i32 - 2 * i32::from(self.action_timer)) as f32;
                        if self.pos.y + y_off + 160.0 < self.ceil_height {
                            self.pos.y += y_off;
                            self.peak_height = self.pos.y;
                        }
                    }
                    self.vel.y = -50.0;
                    let mut mv = self.to_move_state();
                    moving::set_forward_vel(&mut mv, 0.0);
                    self.apply_move_state(mv);
                    let clip = if self.action_arg == 0 {
                        animation::ids::START_GROUND_POUND
                    } else {
                        animation::ids::TRIPLE_JUMP_GROUND_POUND
                    };
                    self.set_animation(clip);
                    self.action_timer = self.action_timer.saturating_add(1);
                    let end_limit = animation::anim_metadata(clip)
                        .map_or(14_u16, |m| (m.loop_end.max(0) as u16).saturating_add(4));
                    if self.action_timer >= end_limit {
                        self.action_state = 1;
                    }
                } else {
                    self.set_animation(animation::ids::GROUND_POUND);
                    let mut st = self.to_step_state();
                    let res = air::perform_air_step(&mut st, grid, 0);
                    self.apply_step_state(st);
                    if self.vel.y >= 0.0 {
                        self.peak_height = self.pos.y;
                    }
                    let gctx = step::GravityContext {
                        action: self.action,
                        a_down,
                        unknown_08: false,
                        wing_cap: self.wing_cap,
                        getting_blown_gravity: 0.0,
                    };
                    self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                    match res {
                        step::AirStep::Landed => {
                            self.vel.y = 0.0;
                            self.set_action(full_actions::catalog::ACT_GROUND_POUND_LAND);
                        }
                        step::AirStep::HitWall => {
                            let mut mv = self.to_move_state();
                            moving::set_forward_vel(&mut mv, -16.0);
                            self.apply_move_state(mv);
                            if self.vel.y > 0.0 {
                                self.vel.y = 0.0;
                            }
                            self.particle_flags |= particulas::flags::VERTICAL_STAR;
                            self.set_action(knockback::ids::BACKWARD_AIR_KB);
                        }
                        step::AirStep::HitLavaWall => {
                            self.lava_boost_on_wall(grid);
                        }
                        _ => {}
                    }
                }
                return false;
            }
            water::ids::WATER_JUMP => {
                if self.forward_vel < 15.0 {
                    let mut mv = self.to_move_state();
                    moving::set_forward_vel(&mut mv, 15.0);
                    self.apply_move_state(mv);
                }
                self.set_visual_animation(if self.is_holding() {
                    animation::ids::JUMP_WITH_LIGHT_OBJ
                } else {
                    animation::ids::SINGLE_JUMP
                });
                let flags = if self.is_holding() {
                    0
                } else {
                    step::air_step_flags::CHECK_LEDGE_GRAB
                };
                let mut st = self.to_step_state();
                let res = air::perform_air_step(&mut st, grid, flags);
                self.apply_step_state(st);
                if self.vel.y >= 0.0 {
                    self.peak_height = self.pos.y;
                }
                let gctx = step::GravityContext {
                    action: self.action,
                    a_down,
                    unknown_08: self.gravity_var_jump,
                    wing_cap: self.wing_cap,
                    getting_blown_gravity: 0.0,
                };
                self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                match res {
                    step::AirStep::Landed => {
                        self.vel.y = 0.0;
                        self.set_action(actions::ACT_JUMP_LAND);
                    }
                    step::AirStep::HitWall => {
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, 15.0);
                        self.apply_move_state(mv);
                    }
                    step::AirStep::GrabbedLedge => {
                        self.set_animation(animation::ids::IDLE_ON_LEDGE);
                        self.set_action(full_actions::catalog::ACT_LEDGE_GRAB);
                    }
                    step::AirStep::HitLavaWall => {
                        self.lava_boost_on_wall(grid);
                    }
                    _ => {}
                }
                return false;
            }
            jumps::ids::FORWARD_ROLLOUT | jumps::ids::BACKWARD_ROLLOUT => {
                if self.action_state == 0 {
                    self.vel.y = 30.0;
                    self.action_state = 1;
                }
                self.apply_air_without_turn();
                let mut st = self.to_step_state();
                let res = air::perform_air_step(&mut st, grid, 0);
                self.apply_step_state(st);
                if self.vel.y >= 0.0 {
                    self.peak_height = self.pos.y;
                }
                let gctx = step::GravityContext {
                    action: self.action,
                    a_down,
                    unknown_08: false,
                    wing_cap: self.wing_cap,
                    getting_blown_gravity: 0.0,
                };
                self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                match res {
                    step::AirStep::None => {
                        self.set_visual_animation(if base == jumps::ids::FORWARD_ROLLOUT {
                            animation::ids::FORWARD_SPINNING
                        } else {
                            animation::ids::BACKWARD_SPINNING
                        });
                    }
                    step::AirStep::Landed => {
                        self.vel.y = 0.0;
                        self.set_action(stationary::ids::FREEFALL_LAND_STOP);
                    }
                    step::AirStep::HitWall => {
                        let mut mv = self.to_move_state();
                        moving::set_forward_vel(&mut mv, 0.0);
                        self.apply_move_state(mv);
                    }
                    step::AirStep::HitLavaWall => {
                        self.lava_boost_on_wall(grid);
                    }
                    _ => {}
                }
                return false;
            }
            jumps::ids::BUTT_SLIDE_AIR => {
                self.action_timer = self.action_timer.saturating_add(1);
                if self.action_timer > 30 && self.pos.y - self.floor_height > 500.0 {
                    self.set_action_with_arg(actions::ACT_FREEFALL, 1);
                    return true;
                }
                let control = airborne::update_air_with_turn(
                    airborne::AirControlInput {
                        action: self.action,
                        nonzero_analog: self.intended_mag > 0.0,
                        intended_yaw: self.intended_yaw.0,
                        intended_mag: self.intended_mag,
                    },
                    self.forward_vel,
                    self.face_angle.0 .0,
                );
                self.forward_vel = control.forward_vel;
                self.face_angle.0 = Angle(control.face_yaw);
                self.slide_vel_x = control.slide_vel_x;
                self.slide_vel_z = control.slide_vel_z;
                self.vel.x = control.slide_vel_x;
                self.vel.z = control.slide_vel_z;
                let mut st = self.to_step_state();
                let res = air::perform_air_step(&mut st, grid, 0);
                self.apply_step_state(st);
                if self.vel.y >= 0.0 {
                    self.peak_height = self.pos.y;
                }
                let gctx = step::GravityContext {
                    action: self.action,
                    a_down,
                    unknown_08: false,
                    wing_cap: self.wing_cap,
                    getting_blown_gravity: 0.0,
                };
                self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                match res {
                    step::AirStep::Landed => {
                        if self.action_state == 0
                            && self.vel.y < 0.0
                            && self.floor_info.normal_y >= 0.984_807_7
                        {
                            self.vel.y = -self.vel.y * 0.5;
                            self.action_state = 1;
                        } else {
                            self.vel.y = 0.0;
                            self.set_action(moving::ids::BUTT_SLIDE);
                        }
                    }
                    step::AirStep::HitWall => {
                        if self.vel.y > 0.0 {
                            self.vel.y = 0.0;
                        }
                        self.held = None;
                        self.particle_flags |= particulas::flags::VERTICAL_STAR;
                        self.set_action(knockback::ids::BACKWARD_AIR_KB);
                    }
                    step::AirStep::HitLavaWall => {
                        self.lava_boost_on_wall(grid);
                    }
                    _ => {}
                }
                self.set_visual_animation(if self.is_holding() {
                    animation::ids::SLIDING_ON_BOTTOM_WITH_LIGHT_OBJ
                } else {
                    animation::ids::SLIDE
                });
                return false;
            }
            _ => {}
        }

        let jump = jumps::jump_action(base);

        // 0. Transiciones aéreas con botones (`B` -> Plancha / Patada aérea, `Z` -> Golpe de suelo).
        if let Some(j) = jump {
            if !self.is_holding() {
                if let Some(next) = jumps::check_jump_transitions(
                    j,
                    jumps::JumpInput {
                        b_pressed: (self.input & stationary::input_flags::B_PRESSED) != 0,
                        z_pressed: (self.input & stationary::input_flags::Z_PRESSED) != 0,
                    },
                    self.forward_vel,
                ) {
                    self.set_action(next);
                    return true;
                }
            } else if (self.input & stationary::input_flags::B_PRESSED) != 0
                && !self.lleva_personaje
            {
                self.set_action(full_actions::catalog::ACT_AIR_THROW);
                return true;
            } else if j.z_ground_pound && (self.input & stationary::input_flags::Z_PRESSED) != 0 {
                self.held = None;
                self.set_action(jumps::ids::GROUND_POUND);
                return true;
            }
        }

        // 1. Control aéreo: `common_air_action_step` (`mario_actions_airborne.c:395`) usa siempre
        //    `update_air_without_turn` (desplazamiento lateral puro, sin rotar `face_yaw`),
        //    excepto en `ACT_STEEP_JUMP` que decae `forward_vel *= 0.98`.
        if base == jumps::ids::STEEP_JUMP {
            let mut mv = self.to_move_state();
            moving::set_forward_vel(&mut mv, 0.98 * self.forward_vel);
            self.apply_move_state(mv);
        } else {
            self.apply_air_without_turn();
        }

        // 2. Paso de aire, con los modificadores que permita esta acción concreta.
        let mut step_flags = jump.map_or(0, |a| a.step_flags);
        if self.is_holding() {
            step_flags = 0;
        }
        let mut st = self.to_step_state();
        let result = air::perform_air_step(&mut st, grid, step_flags);
        self.apply_step_state(st);

        if self.vel.y >= 0.0 {
            self.peak_height = self.pos.y;
        }

        // 3. Gravedad con altura variable real al soltar `A` (`a_down` + `MARIO_UNKNOWN_08`).
        if self.action != actions::ACT_FLYING {
            let gravity_ctx = step::GravityContext {
                action: self.action,
                a_down,
                unknown_08: self.gravity_var_jump,
                wing_cap: self.wing_cap,
                getting_blown_gravity: 0.0,
            };
            self.vel.y = step::apply_gravity(&gravity_ctx, self.vel.y);
        }

        // 4. Desenlace completo (`common_air_action_step`, `mario_actions_airborne.c:373-444`).
        let pre_yaw = self.face_angle.0 .0;
        let mut action_st = airborne::AirActionState {
            forward_vel: self.forward_vel,
            vel_y: self.vel.y,
            face_yaw: pre_yaw,
            has_wall: self.wall.is_some(),
        };
        let outcome = airborne::resolve_air_step(&mut action_st, result);
        self.forward_vel = action_st.forward_vel;
        self.vel.y = action_st.vel_y;
        if matches!(
            outcome,
            airborne::AirOutcome::WallHit
                | airborne::AirOutcome::WallKnockback
                | airborne::AirOutcome::SoftBonk
        ) {
            // `mario_bonk_reflection(m, FALSE); m->faceAngle[1] += 0x8000;`
            let mut st_ref = self.to_step_state();
            st_ref.face_yaw = pre_yaw;
            let (yaw, _) =
                physics::bonk_reflection(&st_ref, self.wall_normal(grid), self.forward_vel, false);
            self.face_angle.0 = Angle(yaw.wrapping_add(-0x8000_i32 as i16));
        } else {
            self.face_angle.0 = Angle(action_st.face_yaw);
        }

        let mut cambio = false;
        match outcome {
            airborne::AirOutcome::Land => {
                if base == jumps::ids::STEEP_JUMP {
                    self.face_angle.1 = Angle::ZERO;
                }
                let ctx = knockback::FallContext {
                    peak_height: self.peak_height,
                    pos_y: self.pos.y,
                    vel_y: self.vel.y,
                    floor_normal_y: self.floor_info.normal_y,
                    floor_is_slippery: moving::floor_is_slippery(
                        self.floor_info.class,
                        self.floor_info.normal_y,
                        self.terrain_is_slide,
                    ),
                    floor_is_burning: self.floor_type == crate::collision::SurfaceType::BURNING,
                    terrain_is_soft: self.is_soft_terrain(),
                    floor_is_hard: self.is_hard_floor(),
                    twirling: self.action == full_actions::catalog::ACT_TWIRLING,
                    cap_on_head: self.cap_on_head,
                };
                let (desenlace, dano) = knockback::check_fall_damage(&ctx);
                self.hurt_counter = self.hurt_counter.saturating_add(dano);
                let en_arena_movediza = matches!(
                    self.floor_type,
                    crate::collision::SurfaceType::QUICKSAND
                        | crate::collision::SurfaceType::MOVING_QUICKSAND
                        | crate::collision::SurfaceType::DEEP_QUICKSAND
                        | crate::collision::SurfaceType::DEEP_MOVING_QUICKSAND
                );
                let land = match desenlace {
                    knockback::FallOutcome::Stuck => knockback::ids::FEET_STUCK_IN_GROUND,
                    knockback::FallOutcome::HardFall => knockback::ids::HARD_BACKWARD_GROUND_KB,
                    knockback::FallOutcome::Damaged | knockback::FallOutcome::None => {
                        if en_arena_movediza {
                            full_actions::catalog::ACT_QUICKSAND_JUMP_LAND
                        } else if base == jumps::ids::STEEP_JUMP && self.forward_vel < 0.0 {
                            stationary::ids::BEGIN_SLIDING
                        } else {
                            jump.map_or(actions::ACT_IDLE, |a| a.land)
                        }
                    }
                };
                self.set_action(land);
                self.vel.y = 0.0;
                // `common_air_action_step` (`mario_actions_airborne.c:383`) devuelve `FALSE` al
                // aterrizar: no se ejecuta un paso de tierra extra en el mismo frame.
                let _ = &mut cambio;
            }
            airborne::AirOutcome::WallGraze => {
                let mut mv = self.to_move_state();
                moving::set_forward_vel(&mut mv, 0.0);
                self.apply_move_state(mv);
                self.update_airborne_animation();
            }
            airborne::AirOutcome::WallHit => {
                self.set_action(jumps::ids::AIR_HIT_WALL);
            }
            airborne::AirOutcome::WallKnockback => {
                self.particle_flags |= particulas::flags::VERTICAL_STAR;
                self.set_action(knockback::ids::BACKWARD_AIR_KB);
            }
            airborne::AirOutcome::SoftBonk => {
                let mut mv = self.to_move_state();
                moving::set_forward_vel(&mut mv, self.forward_vel);
                self.apply_move_state(mv);
                self.set_action(knockback::ids::SOFT_BONK);
            }
            airborne::AirOutcome::LedgeGrab => {
                self.held = None;
                self.set_animation(animation::ids::IDLE_ON_LEDGE);
                self.set_action(full_actions::catalog::ACT_LEDGE_GRAB);
            }
            airborne::AirOutcome::Hang => {
                self.set_action(full_actions::catalog::ACT_START_HANGING);
            }
            airborne::AirOutcome::LavaBoost => {
                self.lava_boost_on_wall(grid);
            }
            airborne::AirOutcome::Airborne | airborne::AirOutcome::LandHard => {
                self.update_airborne_animation();
            }
        }

        cambio
    }

    /// Un frame bajo el agua.
    ///
    /// Equivalente a `common_idle_step` y `common_swimming_step` según la acción.
    ///
    /// El modelo anterior era inventado —fricción de 0.92 y flotabilidad constante de 1.0—
    /// y no se parecía al original en nada: aquí la flotabilidad cambia de signo según la
    /// profundidad, la velocidad se reparte en **tres** ejes usando el cabeceo, y el giro
    /// pasa por una velocidad angular con inercia.
    fn step_submerged(&mut self, grid: &SpatialCollisionGrid) -> bool {
        // `check_common_submerged_cancels` (`mario_actions_submerged.c:1501-1524`):
        // 1. Transición a caminar en la orilla cuando la lámina `water_level - 80` toca el suelo,
        //    o recorte a la superficie si aún hay profundidad.
        if self.pos.y > self.water_level - water::SURFACE_DEPTH {
            if self.water_level - water::SURFACE_DEPTH > self.floor_height {
                self.pos.y = self.water_level - water::SURFACE_DEPTH;
            } else {
                self.angle_vel_pitch = 0;
                self.angle_vel_yaw = 0;
                self.face_angle.1 = Angle::ZERO;
                self.face_angle.2 = Angle::ZERO;
                self.set_action(actions::ACT_WALKING);
                return true;
            }
        }

        // 2. Entrada automática en ahogamiento (`ACT_DROWNING`, `0x3000_32C4`, que ya porta
        //    `ACT_FLAG_INTANGIBLE`) al agotar el oxígeno/salud.
        if self.health < 0x100
            && (self.action & (step::action_flags::INTANGIBLE | step::action_flags::INVULNERABLE))
                == 0
        {
            self.set_action(water::ids::DROWNING);
            return true;
        }

        if let Some(cancel) = full_actions::try_step_extended_submerged(self, grid) {
            return cancel;
        }
        let metal_cap = self.metal_cap;

        // Con la gorra metálica Mario se hunde y anda por el lecho: esas acciones usan el
        // paso de TIERRA, no el acuático. Es el único sitio del juego donde los dos mundos
        // se mezclan, y por eso van por su propio camino.
        if let Some(cambio) = self.step_metal_water(grid) {
            return cambio;
        }

        // Cada acción decide primero si sigue siendo ella. Solo entonces se mueve.
        if let Some(destino) = self.resolve_water_action(metal_cap) {
            self.set_action(destino);
            return true;
        }

        let buoyancy = water::get_buoyancy(self.action, self.water_level, self.pos.y, metal_cap);
        let mut sw = self.to_swim_state();

        // La zambullida lleva su propio reloj, y se sube **antes** del paso porque la
        // condición de salida lo compara ya incrementado.
        let zambullendose = self.config_action() == water::ids::WATER_PLUNGE;
        if zambullendose {
            self.action_timer = self.action_timer.saturating_add(1);

            // La salpicadura es **solo del primer frame**, y el estado de accion es lo que lo
            // marca. Pedirla cada frame llenaria el agua de salpicaduras apiladas.
            if self.action_state == 0 {
                self.particle_flags |= particulas::flags::WATER_SPLASH;
                self.action_state = 1;
            }

            // Las burbujas de la zambullida, en cambio, **si** son de cada frame mientras dura.
            self.particle_flags |= particulas::flags::PLUNGE_BUBBLE;
        }

        // `act_water_plunge` frena con `stationary_slow_down`, mientras que `act_water_idle` y
        // `act_water_action_end` ejecutan `common_idle_step` (`mario_actions_submerged.c:308-385`),
        // permitiendo girar y cabecear con el stick mientras Mario flota.
        let quieta = self.action & water::action_flags::STATIONARY != 0;
        if zambullendose {
            water::stationary_slow_down(&mut sw, buoyancy);
        } else if quieta {
            water::update_swimming_yaw(&mut sw, self.stick_x);
            water::update_swimming_pitch(&mut sw, self.stick_y);
            water::update_swimming_speed(&mut sw, self.action, buoyancy, water::MIN_SWIM_SPEED);
        } else {
            water::update_swimming_yaw(&mut sw, self.stick_x);
            water::update_swimming_pitch(&mut sw, self.stick_y);
            water::update_swimming_speed(
                &mut sw,
                self.action,
                buoyancy,
                self.swim_strength.decel_threshold(),
            );
        }
        self.apply_swim_state(sw);

        let mut ws = water::WaterStepState {
            pos: self.pos,
            vel: self.vel,
            floor: self.floor,
            floor_height: self.floor_height,
        };
        let resultado = water::perform_water_step(&mut ws, grid, self.water_level);
        self.pos = ws.pos;
        self.vel = ws.vel;
        self.floor = ws.floor;
        self.floor_height = ws.floor_height;

        if !quieta {
            let mut sw = self.to_swim_state();
            let floor_pitch =
                water::find_floor_slope(self.pos, sw.yaw, -0x8000, grid).wrapping_neg();
            water::adjust_pitch_after_step(&mut sw, resultado, floor_pitch, self.stick_y);
            self.apply_swim_state(sw);
            self.water_head_pitch =
                moving::approach_s32(i32::from(self.water_head_pitch), 0, 0x200, 0x200) as i16;
            // `surface_swim_bob` (`mario_actions_submerged.c:429-439`).
            if self.swim_bob_inc != 0
                && self.pos.y > self.water_level - 85.0
                && self.face_angle.1 .0 >= 0
            {
                let next_bob = self.swim_bob_timer.wrapping_add(self.swim_bob_inc);
                self.swim_bob_timer = next_bob;
                if next_bob < 0 {
                    self.swim_bob_inc = 0;
                }
            } else {
                self.swim_bob_inc = 0;
            }
        } else if !zambullendose {
            // `common_idle_step` (`mario_actions_submerged.c:320-325`): eleva la cabeza al mirar abajo.
            self.water_head_pitch = if self.face_angle.1 .0 > 0 {
                moving::approach_s32(
                    i32::from(self.water_head_pitch),
                    i32::from(self.face_angle.1 .0) / 2,
                    0x80,
                    0x200,
                ) as i16
            } else {
                moving::approach_s32(i32::from(self.water_head_pitch), 0, 0x200, 0x200) as i16
            };
            self.swim_bob_inc = 0;
        } else {
            self.water_head_pitch = 0;
            self.swim_bob_inc = 0;
        }

        // Las ondas de estar en la superficie. Equivalente a
        // `set_swimming_at_surface_particles`, que la referencia llama al final de sus dos pasos
        // comunes: el de quieto pide el anillo de ondas y el de nado pide la estela.
        //
        // **Ciento treinta unidades**, que es un cuarto umbral distinto de los tres de antes
        // —diez para «mojado», cien para «nadando», ciento sesenta para las burbujas—. Los
        // cuatro son de la referencia y ninguno se deduce de otro.
        if self.pos.y >= self.water_level - water::SURFACE_PARTICLE_DEPTH {
            self.particle_flags |= if quieta {
                particulas::flags::IDLE_WATER_WAVE
            } else {
                particulas::flags::WAVE_TRAIL
            };
        }

        // Las burbujas de respirar. Equivalente a `set_submerged_cam_preset_and_spawn_bubbles`
        // (`game/mario.c:1442`): nadando de verdad —ni metalico ni ahogandose— y o bien hondo o
        // bien mirando hacia abajo. Van aqui y no en el despachador porque el grupo sumergido
        // **no** tiene cola de particulas.
        let metalico = self.action & water::action_flags::METAL_WATER != 0;
        let intangible = self.action & step::action_flags::INTANGIBLE != 0;
        if !metalico
            && !intangible
            && particulas::suelta_burbujas(self.pos.y, self.water_level, self.face_angle.1 .0)
        {
            self.particle_flags |= particulas::flags::BUBBLE;
        }

        // La zambullida termina **después** del paso, y tiene que ser después: la referencia
        // mira el resultado del paso y la velocidad vertical ya actualizada. Decidirlo antes
        // dejaría a Mario un frame de más hundiéndose cada vez que toca fondo.
        //
        // Sin esto la zambullida no acaba nunca: `ACT_WATER_PLUNGE` estaba definida como
        // constante y no la resolvía nadie, así que Mario entraba al agua y se quedaba ahí,
        // en la misma acción, hasta el final de la partida.
        if zambullendose {
            let de_cabeza = self.prev_action & actions::ACT_FLAG_DIVING != 0
                || self.input & stationary::input_flags::A_DOWN != 0;
            let cerca = water::swimming_near_surface(self.water_level, self.pos.y, metal_cap);
            if water::plunge_finished(resultado, self.vel.y, self.action_timer, cerca) {
                let destino = water::plunge_exit(self.held.is_some(), de_cabeza, metal_cap);
                self.set_action(destino);
                self.swim_bob_inc = 0;
            }
            let anim_plunge = if metal_cap {
                animation::ids::GENERAL_FALL
            } else if de_cabeza {
                water::anims::FLUTTERKICK
            } else {
                water::anims::WATER_ACTION_END
            };
            self.set_animation(anim_plunge);
            return false;
        }

        // Salir del agua de un salto es la única transición acuática cableada por ahora: el
        // resto de acciones —brazada, pataleo, ahogarse— necesitan animación y temporizador
        // propios, y van después.
        if self.input & stationary::input_flags::A_PRESSED != 0
            && water::check_water_jump(
                self.pos.y,
                self.water_level,
                self.face_angle.1 .0,
                self.stick_y,
            )
        {
            self.set_action(water::ids::WATER_JUMP);
            return true;
        }

        false
    }

    /// Un frame de gorra metálica bajo el agua.
    ///
    /// Devuelve `None` si la acción actual no es metálica, o `Some(cambió)` si lo es.
    ///
    /// # Todas empiezan igual
    ///
    /// Las seis acciones metálicas comprueban lo mismo antes que nada: **si Mario perdió la
    /// gorra, se acabó**. Cualquiera de ellas cae a flotar quieto, sin excepción.
    fn step_metal_water(&mut self, grid: &SpatialCollisionGrid) -> Option<bool> {
        use water::metal;

        let es_metalica = matches!(
            self.action,
            metal::act::STANDING
                | metal::act::WALKING
                | metal::act::FALLING
                | metal::act::FALL_LAND
                | metal::act::JUMP
                | metal::act::JUMP_LAND
        );
        if !es_metalica {
            return None;
        }

        if !self.metal_cap {
            self.set_action(metal::without_cap());
            return Some(true);
        }

        let input_bits = self.input;
        let has = move |f: u16| input_bits & f != 0;
        let analog = has(stationary::input_flags::NONZERO_ANALOG);

        match self.action {
            metal::act::STANDING => {
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_action(metal::act::JUMP);
                    return Some(true);
                }
                if analog {
                    self.set_action(metal::act::WALKING);
                    return Some(true);
                }
                self.set_visual_animation(animation::ids::IDLE_HEAD_LEFT);
                self.stop_and_stick_to_floor();
                Some(false)
            }

            metal::act::WALKING => {
                if has(stationary::input_flags::FIRST_PERSON) {
                    self.set_action(metal::act::STANDING);
                    return Some(true);
                }
                if has(stationary::input_flags::A_PRESSED) {
                    self.set_action(metal::act::JUMP);
                    return Some(true);
                }

                let (v, yaw) = metal::walking_speed(
                    self.forward_vel,
                    self.face_angle.0 .0,
                    self.intended_mag,
                    self.intended_yaw.0,
                    self.floor_info.normal_y,
                );
                self.forward_vel = v;
                self.face_angle.0 = Angle(yaw);
                self.vel = Vec3f::new(
                    v * self.face_angle.0.sin(),
                    0.0,
                    v * self.face_angle.0.cos(),
                );

                let mut st = self.to_step_state();
                let paso = step::perform_ground_step(&mut st, grid);
                self.apply_step_state(st);

                let accel = ((self.forward_vel.abs() * 0.25 * 65_536.0) as i32).max(0x1000);
                self.set_visual_anim_with_accel(animation::ids::WALKING, accel);
                self.trigger_step_sound(10, 49);

                match paso {
                    step::GroundStep::LeftGround => {
                        self.set_action(metal::act::FALLING);
                        Some(true)
                    }
                    step::GroundStep::HitWallStopQsteps
                    | step::GroundStep::HitWallContinueQsteps => {
                        self.forward_vel = 0.0;
                        Some(false)
                    }
                    step::GroundStep::None => Some(false),
                }
            }

            metal::act::JUMP | full_actions::catalog::ACT_HOLD_METAL_WATER_JUMP => {
                let mut v = self.forward_vel;
                let mut yaw = self.face_angle.0 .0;
                let sale = metal::jump_speed(
                    &mut v,
                    &mut yaw,
                    self.pos.y,
                    self.vel.y,
                    self.water_level,
                    self.intended_yaw.0,
                    analog,
                );
                self.forward_vel = v;
                self.face_angle.0 = Angle(yaw);

                if sale {
                    self.set_action_with_arg(water::ids::WATER_JUMP, 1);
                    return Some(true);
                }

                self.vel.x = v * self.face_angle.0.sin();
                self.vel.z = v * self.face_angle.0.cos();

                let mut st = self.to_step_state();
                let paso = air::perform_air_step(&mut st, grid, 0);
                self.apply_step_state(st);
                let gctx = step::GravityContext {
                    action: water::metal::act::JUMP,
                    a_down: false,
                    unknown_08: false,
                    wing_cap: false,
                    getting_blown_gravity: 0.0,
                };
                self.vel.y = step::apply_gravity(&gctx, self.vel.y);
                self.set_animation(if self.is_holding() {
                    animation::ids::JUMP_WITH_LIGHT_OBJ
                } else {
                    animation::ids::SINGLE_JUMP
                });

                match paso {
                    step::AirStep::Landed => {
                        let land = if self.is_holding() {
                            full_actions::catalog::ACT_HOLD_METAL_WATER_JUMP_LAND
                        } else {
                            metal::act::JUMP_LAND
                        };
                        self.set_action(land);
                        Some(true)
                    }
                    step::AirStep::HitWall => {
                        self.forward_vel = 0.0;
                        Some(false)
                    }
                    _ => Some(false),
                }
            }

            metal::act::FALLING => {
                if analog {
                    self.face_angle.0 = Angle(metal::falling_turn(
                        self.face_angle.0 .0,
                        self.intended_yaw.0,
                    ));
                }

                self.set_animation(animation::ids::GENERAL_FALL);

                let buoyancy = water::get_buoyancy(self.action, self.water_level, self.pos.y, true);
                let mut sw = self.to_swim_state();
                water::stationary_slow_down(&mut sw, buoyancy);
                self.apply_swim_state(sw);

                let mut ws = water::WaterStepState {
                    pos: self.pos,
                    vel: self.vel,
                    floor: self.floor,
                    floor_height: self.floor_height,
                };
                let paso = water::perform_water_step(&mut ws, grid, self.water_level);
                self.pos = ws.pos;
                self.vel = ws.vel;
                self.floor = ws.floor;
                self.floor_height = ws.floor_height;

                if metal::has_landed(paso) {
                    self.set_action(metal::act::FALL_LAND);
                    return Some(true);
                }
                Some(false)
            }

            // Los dos aterrizajes son la misma forma: andar los cancela, y si no, esperan a
            // que acabe su animación.
            metal::act::JUMP_LAND | metal::act::FALL_LAND => {
                if analog {
                    self.set_action(metal::act::WALKING);
                    return Some(true);
                }

                self.stop_and_stick_to_floor();
                self.set_animation(animation::ids::LAND_FROM_SINGLE_JUMP);

                if self.is_anim_at_end() {
                    self.set_action(metal::act::STANDING);
                    return Some(true);
                }
                Some(false)
            }

            _ => None,
        }
    }

    /// Para a Mario y lo pega a la altura del suelo.
    ///
    /// Equivalente a `stop_and_set_height_to_floor`, que las acciones metálicas de reposo
    /// usan en vez del paso de tierra.
    pub(crate) fn stop_and_stick_to_floor(&mut self) {
        self.forward_vel = 0.0;
        self.vel = Vec3f::new(0.0, 0.0, 0.0);
        self.pos.y = self.floor_height;
    }

    /// Decide si la acción acuática actual cede el turno a otra.
    ///
    /// Devuelve la acción destino, o `None` para seguir en la actual.
    ///
    /// # Las tres acciones de nado se pasan la fuerza
    ///
    /// La brazada, su final y el pataleo comparten [`MarioState::swim_strength`], que
    /// **sobrevive a los cambios de acción**. Ese es el mecanismo de nadar rápido: no vive
    /// en ninguna de las tres, sino en cómo se turnan.
    fn resolve_water_action(&mut self, metal_cap: bool) -> Option<u32> {
        let a_down = self.input & stationary::input_flags::A_DOWN != 0;
        let mut vel = self.forward_vel;
        let mut fuerza = self.swim_strength;
        let mut ritmo = self.stroke;

        let resultado = match self.config_action() {
            water::ids::BREASTSTROKE => {
                water::breaststroke(&mut ritmo, &mut fuerza, &mut vel, self.input, metal_cap)
            }
            water::ids::SWIMMING_END => water::swimming_end(
                &mut ritmo,
                &mut fuerza,
                &mut vel,
                self.input,
                a_down,
                metal_cap,
            ),
            water::ids::FLUTTER_KICK => water::flutter_kick(
                &mut ritmo,
                &mut fuerza,
                &mut vel,
                self.input,
                a_down,
                metal_cap,
            ),
            water::ids::WATER_IDLE | water::ids::WATER_ACTION_END => {
                let r = water::check_water_idle_cancels(self.input, metal_cap);
                if self.is_holding() && r == water::WaterOutcome::To(water::ids::WATER_PUNCH) {
                    water::WaterOutcome::To(full_actions::catalog::ACT_WATER_THROW)
                } else {
                    r
                }
            }
            _ => water::WaterOutcome::Continue,
        };

        self.forward_vel = vel;
        self.swim_strength = fuerza;
        self.stroke = ritmo;

        match resultado {
            water::WaterOutcome::Continue => {
                // El final de una acción acuática espera a su animación.
                if self.config_action() == water::ids::WATER_ACTION_END {
                    self.set_animation(water::anims::WATER_ACTION_END);
                    if self.is_anim_at_end() {
                        return Some(water::ids::WATER_IDLE);
                    }
                } else if self.config_action() == water::ids::FLUTTER_KICK {
                    // `act_flutter_kick` (`mario_actions_submerged.c:630`): solo cambia a
                    // `MARIO_ANIM_FLUTTERKICK` por debajo de velocidad 14.0.
                    if self.forward_vel < 14.0 {
                        self.set_animation(water::anims::FLUTTERKICK);
                    }
                } else {
                    self.set_animation(self.water_anim());
                }
                None
            }
            water::WaterOutcome::To(a) => {
                // `act_breaststroke` (`mario_actions_submerged.c:525`): cuando empieza una brazada
                // nueva sin encadenar (`actionArg == 0`), `sSwimStrength` vuelve a `MIN_SWIM_STRENGTH`.
                if a == water::ids::BREASTSTROKE {
                    self.swim_strength.reset();
                }
                Some(a)
            }
            water::WaterOutcome::ChainStroke => {
                // Encadenar NO pasa por `set_action`: la brazada se reinicia en caliente y
                // el temporizador ya lo dejó el ritmo. Pasar por la acción lo pondría a cero
                // y se perdería el ciclo corto.
                if self.action != water::ids::BREASTSTROKE {
                    self.stroke.timer = 0;
                    return Some(water::ids::BREASTSTROKE);
                }
                self.anim.set_to_frame(0);
                self.visual_anim.set_to_frame(0);
                None
            }
        }
    }

    /// Animación que corresponde a la acción acuática actual.
    fn water_anim(&self) -> u16 {
        match self.action {
            water::ids::BREASTSTROKE => water::anims::SWIM_PART1,
            water::ids::SWIMMING_END => water::anims::SWIM_PART2,
            water::ids::FLUTTER_KICK => water::anims::FLUTTERKICK,
            water::ids::DROWNING => water::anims::DROWNING_PART1,
            _ => water::anims::WATER_IDLE,
        }
    }

    /// Vuelca el estado a la forma que consume la lógica acuática.
    pub(crate) fn to_swim_state(&self) -> water::SwimState {
        water::SwimState {
            forward_vel: self.forward_vel,
            vel: (self.vel.x, self.vel.y, self.vel.z),
            pitch: self.face_angle.1 .0,
            yaw: self.face_angle.0 .0,
            roll: self.face_angle.2 .0,
            angle_vel_pitch: self.angle_vel_pitch,
            angle_vel_yaw: self.angle_vel_yaw,
        }
    }

    /// Recoge lo que la lógica acuática escribió.
    pub(crate) fn apply_swim_state(&mut self, sw: water::SwimState) {
        self.forward_vel = sw.forward_vel;
        self.vel = Vec3f::new(sw.vel.0, sw.vel.1, sw.vel.2);
        self.face_angle.1 = Angle(sw.pitch);
        self.face_angle.0 = Angle(sw.yaw);
        self.face_angle.2 = Angle(sw.roll);
        self.angle_vel_pitch = sw.angle_vel_pitch;
        self.angle_vel_yaw = sw.angle_vel_yaw;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{Surface, SurfaceType};

    #[test]
    fn test_mario_cae_por_gravedad_y_aterriza() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
        mario.set_action(actions::ACT_FREEFALL);

        let floor_surf = Surface::from_f32(
            Vec3f::new(-1000.0, 0.0, -1000.0),
            Vec3f::new(0.0, 0.0, 1000.0),
            Vec3f::new(1000.0, 0.0, -1000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [floor_surf];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Simular 30 frames de caída
        for _ in 0..30 {
            mario.step(&grid);
        }

        assert_eq!(mario.pos.y, 0.0);

        // La cadena completa de la referencia: caída → aterrizaje → parada de aterrizaje →
        // reposo.
        //
        // Este test ha pasado por tres estados. Primero esperaba reposo y acertaba por el
        // motivo equivocado —no había capa de aterrizaje y el paso aéreo saltaba al final de
        // una vez—. Luego, con la capa puesta, se quedaba en la parada de aterrizaje, porque
        // el último salto necesita que **termine una animación**. Ahora el reloj de
        // animación existe y la cadena se cierra entera.
        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    /// **La flotabilidad sube cerca de la superficie y hunde en el fondo.**
    ///
    /// El mismo número hace dos cosas opuestas según la profundidad, y de ahí sale que Mario
    /// emerja solo al acercarse arriba y se hunda al quedarse quieto abajo.
    ///
    /// Este test ha necesitado dos correcciones de montaje, y las dos por lo mismo: le
    /// faltaba mundo. Primero nadaba **sin fondo**, y sin suelo no se ejecuta ninguna acción.
    /// Luego nadaba **sin nivel de agua**, así que la superficie quedaba a once mil unidades
    /// bajo tierra y Mario chocaba contra ella. Un montaje que no existe en el juego no
    /// prueba nada.
    #[test]
    fn test_mario_flota_en_el_agua() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Masa de agua de dos mil unidades sobre el lecho.
        const NIVEL: f32 = 2000.0;

        // Cerca de la superficie: sube.
        let mut arriba = MarioState::new(Vec3f::new(0.0, NIVEL - 200.0, 0.0));
        arriba.water_level = NIVEL;
        arriba.set_action(actions::ACT_WATER_IDLE);
        arriba.step(&grid);
        assert!(
            arriba.vel.y > 0.0,
            "cerca de la superficie debería subir, va a {}",
            arriba.vel.y
        );

        // En el fondo y quieto: se hunde.
        let mut abajo = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
        abajo.water_level = NIVEL;
        abajo.set_action(actions::ACT_WATER_IDLE);
        abajo.step(&grid);
        assert!(
            abajo.vel.y < 0.0,
            "en el fondo y quieto debería hundirse, va a {}",
            abajo.vel.y
        );
    }

    /// **No se puede nadar por encima de la superficie.**
    ///
    /// El paso recorta la posición a ochenta unidades bajo el nivel del agua y anula la
    /// subida. Es lo que mantiene a Mario dentro del volumen sin necesitar una acción de
    /// «estoy en el borde».
    #[test]
    fn no_se_puede_nadar_por_encima_de_la_superficie() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        const NIVEL: f32 = 2000.0;
        let techo = NIVEL - water::SURFACE_DEPTH;

        let mut mario = MarioState::new(Vec3f::new(0.0, techo - 5.0, 0.0));
        mario.water_level = NIVEL;
        mario.set_action(actions::ACT_WATER_IDLE);

        for _ in 0..30 {
            mario.step(&grid);
            assert!(
                mario.pos.y <= techo,
                "no debería pasar del techo del agua, está en {}",
                mario.pos.y
            );
        }

        assert!(
            (mario.pos.y - techo).abs() < 0.01,
            "y debería haberse pegado a él, está en {}",
            mario.pos.y
        );
    }

    /// **Fuera de los límites no se ejecuta ninguna acción.**
    ///
    /// La referencia sale de `execute_mario_action` en cuanto el suelo es nulo, antes de
    /// despachar. Es lo que permite que el resto del código use el suelo sin comprobarlo.
    ///
    /// Escribí este test esperando caída libre y falló: la expectativa era mía. Caerse del
    /// mapa **congela** a Mario hasta que el código de fuera de límites actúa; no lo manda
    /// a caer.
    #[test]
    fn sin_suelo_no_se_ejecuta_ninguna_accion() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
        mario.set_action(actions::ACT_FREEFALL);

        let surfaces = [];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let antes = mario.pos;
        mario.step(&grid);

        assert_eq!(mario.pos, antes, "sin suelo no se mueve");
        assert_eq!(
            mario.action,
            actions::ACT_FREEFALL,
            "y tampoco cambia de acción"
        );
    }

    /// **Empujar el stick hacia arriba manda a Mario hacia donde mira.**
    ///
    /// Es la invariante que ata dos convenciones que se pueden invertir por separado: la
    /// negación de `stick_y` al calcular el ángulo, y el sentido de `Camera::yaw`.
    ///
    /// Estaban **las dos** invertidas y se cancelaban, así que caminar funcionaba por
    /// accidente. Arreglar una sola invierte los controles. Este test falla con cualquiera
    /// de las dos mal, y por eso comprueba el resultado compuesto y no cada pieza suelta.
    #[test]
    fn el_stick_hacia_arriba_manda_hacia_donde_mira_mario() {
        for rumbo in [0_i16, 0x4000, -0x4000, i16::MIN, 0x2000] {
            let mut mario = MarioState::new(Vec3f::ZERO);
            mario.face_angle.0 = Angle(rumbo);

            // Cámara detrás de Mario: media vuelta sobre su rumbo (ver `Camera::yaw`).
            let cam_yaw = Angle(rumbo).wrapping_add(Angle(i16::MIN));

            mario.update_inputs(
                &ControllerState {
                    stick_y: 80,
                    ..ControllerState::NEUTRAL
                },
                cam_yaw,
            );

            assert_eq!(
                mario.intended_yaw.0, rumbo,
                "con rumbo {rumbo:#06x}, el stick arriba debería pedir ese mismo rumbo"
            );
        }
    }

    /// La respuesta del stick es cuadrática, no lineal.
    ///
    /// A media deflexión la magnitud es un cuarto de la máxima, no la mitad. Una rampa
    /// lineal haría que Mario corriera casi a tope en cuanto se toca el stick, y andar
    /// despacio sería imposible.
    #[test]
    fn la_respuesta_del_stick_es_cuadratica() {
        let mag = |y: i8| {
            let mut m = MarioState::new(Vec3f::ZERO);
            m.update_inputs(
                &ControllerState {
                    stick_y: y,
                    ..ControllerState::NEUTRAL
                },
                Angle::ZERO,
            );
            m.intended_mag
        };

        // El tope se alcanza con el stick a fondo: 64 normalizado, al cuadrado, entre dos.
        let tope = mag(80);
        assert!(
            (tope - 32.0).abs() < 0.001,
            "el tope debería ser 32, es {tope}"
        );

        // A mitad de recorrido útil la magnitud cae a un cuarto, no a la mitad.
        let medio = mag(38); // 38 - 6 de zona muerta = 32, justo la mitad de 64.
        let ratio = medio / tope;
        assert!(
            (ratio - 0.25).abs() < 0.01,
            "a media deflexión debería quedar un cuarto del tope, quedó {ratio}"
        );
    }

    /// La zona muerta **desplaza** hacia el cero en vez de recortar.
    ///
    /// El primer valor que la supera vale 2, no 8. Un recorte a secas haría que el stick
    /// arrancara con un salto de fuerza justo al salir del centro.
    #[test]
    fn la_zona_muerta_desplaza_en_vez_de_recortar() {
        let c = |x: i8| ControllerState {
            stick_x: x,
            ..ControllerState::NEUTRAL
        };

        assert_eq!(
            c(7).analog().0,
            0.0,
            "dentro de la zona muerta no pasa nada"
        );
        assert_eq!(c(8).analog().0, 2.0, "al salir vale 2, no 8");
        assert_eq!(c(-8).analog().0, -2.0, "y simétrico");

        // 70 y no 80: por encima de 70 el desplazamiento deja el eje por encima de 64 y
        // entra el recorte de magnitud, que es otra cosa y se comprueba aparte. Con 80 el
        // resultado es 64 —no 74— porque las dos reglas actúan a la vez.
        assert_eq!(
            c(70).analog().0,
            64.0,
            "se le restan 6 sin llegar al recorte"
        );
    }

    /// La magnitud del stick se limita a 64 y al limitarla reescala los ejes.
    #[test]
    fn la_magnitud_del_stick_se_limita_a_64() {
        let (x, y, mag) = ControllerState {
            stick_x: 80,
            stick_y: 80,
            ..ControllerState::NEUTRAL
        }
        .analog();

        assert!((mag - 64.0).abs() < 0.001, "la magnitud se corta en 64");
        assert!(
            x < 74.0 && y < 74.0,
            "y los ejes bajan con ella: ({x}, {y})"
        );
    }

    /// La gravedad se aplica **una vez** en un frame aéreo con choque.
    ///
    /// En la referencia vive dentro de `perform_air_step`, antes de que la acción resuelva
    /// el choque; aquí estaba al final del frame. Se movió para que coincida.
    ///
    /// # Lo que este test NO comprueba
    ///
    /// La rama donde los dos órdenes dan resultados distintos es la de chocar **subiendo
    /// sin pared registrada**, que corta el impulso vertical a cero exacto: con la gravedad
    /// después, ese cero se movía. Pero esa rama exige el caso de pared no referenciada
    /// —choque en un cuarto de paso temprano que un cuarto posterior borra—, que no se monta
    /// a voluntad. Con pared registrada los dos órdenes son indistinguibles.
    ///
    /// Así que esto vigila lo alcanzable: que la gravedad siga estando y se aplique una sola
    /// vez. El orden en sí está verificado contra la referencia y explicado en el código.
    #[test]
    fn la_gravedad_se_aplica_una_vez_en_un_frame_aereo_con_choque() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        // Pared vertical cruzada en Z = 50, justo delante.
        let pared = Surface::from_f32(
            Vec3f::new(-500.0, 0.0, 50.0),
            Vec3f::new(-500.0, 1000.0, 50.0),
            Vec3f::new(500.0, 0.0, 50.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo, pared];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 200.0, 0.0));
        mario.set_action(actions::ACT_JUMP);
        mario.vel.y = 20.0; // Subiendo.
        mario.forward_vel = 30.0; // Y avanzando contra la pared.
        mario.face_angle.0 = Angle::ZERO;

        mario.step(&grid);

        assert!(
            mario.wall.is_some(),
            "el montaje debería chocar con la pared"
        );

        // 20 subiendo, menos un tirón de gravedad. Ni 20 (no se aplicó) ni menos aún (se
        // aplicó dos veces).
        let esperado = step::apply_gravity(
            &step::GravityContext {
                action: actions::ACT_JUMP,
                a_down: false,
                unknown_08: false,
                wing_cap: false,
                getting_blown_gravity: 0.0,
            },
            20.0,
        );
        assert_eq!(
            mario.vel.y, esperado,
            "la gravedad debería haberse aplicado exactamente una vez"
        );
        assert_ne!(mario.vel.y, 20.0, "y no haberse saltado");
    }

    /// **Caminar ya no usa la fricción provisional.**
    ///
    /// El modelo real acelera con un empujón que se apaga solo, así que soltar el stick no
    /// para a Mario en seco: sigue con la velocidad que llevaba hasta que algo la quita.
    ///
    /// La señal de que el marcador de posición se fue: arrancar da exactamente `WALK_ACCEL`,
    /// no la magnitud del stick. El modelo viejo copiaba `intended_mag` a `forward_vel` de
    /// golpe, y eso hacía que Mario llegara a velocidad de crucero en un frame.
    #[test]
    fn caminar_acelera_en_vez_de_copiar_la_magnitud() {
        let suelo = Surface::from_f32(
            Vec3f::new(-8000.0, 0.0, -8000.0),
            Vec3f::new(0.0, 0.0, 8000.0),
            Vec3f::new(8000.0, 0.0, -8000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);

        let stick = ControllerState {
            stick_y: 80,
            ..ControllerState::NEUTRAL
        };
        // Cámara detrás, para que el stick pida el rumbo que Mario ya tiene.
        let cam = Angle(i16::MIN);

        mario.update_inputs(&stick, cam);
        mario.step(&grid);

        assert_eq!(
            mario.forward_vel,
            moving::WALK_ACCEL,
            "el primer frame debería dar el empujón, no la magnitud entera"
        );

        // Y tras muchos frames se estanca cerca del objetivo, sin dispararse.
        for _ in 0..200 {
            mario.update_inputs(&stick, cam);
            mario.step(&grid);
        }
        assert!(
            mario.forward_vel > 30.0 && mario.forward_vel <= moving::WALK_MAX_TARGET_SPEED + 1.0,
            "debería estancarse cerca de 32, quedó {}",
            mario.forward_vel
        );
    }

    /// **Un deslizamiento en cuesta acelera y no se para solo.**
    ///
    /// La comprobación de parada solo entra en llano, así que en pendiente Mario sigue
    /// bajando indefinidamente. Es lo que hace que los toboganes no tengan puntos muertos.
    #[test]
    fn deslizarse_en_cuesta_acelera_y_no_se_para() {
        // Rampa que baja hacia +Z: se inclina bajando la altura conforme crece Z.
        let rampa = Surface::from_f32(
            Vec3f::new(-4000.0, 4000.0, -4000.0),
            Vec3f::new(0.0, -4000.0, 4000.0),
            Vec3f::new(4000.0, 4000.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [rampa];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 0.0, 0.0));
        mario.step(&grid); // Un frame para asentar el suelo.
        mario.set_action(sliding::ids::STOMACH_SLIDE);

        let mut anterior = 0.0_f32;
        for _ in 0..20 {
            mario.step(&grid);
            let v = libm::sqrtf(
                mario.slide_vel_x * mario.slide_vel_x + mario.slide_vel_z * mario.slide_vel_z,
            );
            assert!(
                v >= anterior - 0.001,
                "la cuesta no debería dejar que frene: {anterior} → {v}"
            );
            anterior = v;
        }

        assert!(
            anterior > 1.0,
            "debería haber cogido velocidad, lleva {anterior}"
        );
        assert_eq!(
            mario.action,
            sliding::ids::STOMACH_SLIDE,
            "y seguir deslizándose"
        );
    }

    /// **Empezar a deslizarse nunca se queda puesto.**
    ///
    /// Es un marcador que `set_action` traduce en el acto. Si alguien lo viera en el trace,
    /// sería un fallo.
    #[test]
    fn empezar_a_deslizarse_nunca_queda_como_accion() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(stationary::ids::BEGIN_SLIDING);

        assert_ne!(mario.action, stationary::ids::BEGIN_SLIDING);
        assert!(
            sliding::slide_config(mario.action).is_some(),
            "debería haber caído en un deslizamiento real, quedó {:#010x}",
            mario.action
        );
    }

    /// **El retroceso aéreo aterriza en su versión de tierra.**
    ///
    /// Los dos se pasan a Mario el uno al otro. Aquí se comprueba el sentido aire → tierra,
    /// y que el sentido —adelante o atrás— se conserva al cruzar.
    #[test]
    fn el_retroceso_aereo_aterriza_en_el_de_tierra() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        for (aereo, tierra) in [
            (
                knockback::ids::BACKWARD_AIR_KB,
                knockback::ids::BACKWARD_GROUND_KB,
            ),
            (
                knockback::ids::FORWARD_AIR_KB,
                knockback::ids::FORWARD_GROUND_KB,
            ),
        ] {
            let mut mario = MarioState::new(Vec3f::new(0.0, 60.0, 0.0));
            mario.set_action(aereo);

            for _ in 0..30 {
                mario.step(&grid);
                if mario.action != aereo {
                    break;
                }
            }

            assert_eq!(
                mario.action, tierra,
                "{aereo:#010x} debería aterrizar en {tierra:#010x}"
            );
        }
    }

    /// **Una caída larguísima estampa a Mario y le resta salud.**
    ///
    /// Por encima de tres mil unidades el retroceso pasa a su versión fuerte en vez de a la
    /// normal, y el daño se acumula en el contador.
    #[test]
    fn una_caida_muy_larga_estampa_y_duele() {
        let suelo = Surface::from_f32(
            Vec3f::new(-8000.0, 0.0, -8000.0),
            Vec3f::new(0.0, 0.0, 8000.0),
            Vec3f::new(8000.0, 0.0, -8000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 6000.0, 0.0));
        mario.set_action(knockback::ids::FORWARD_AIR_KB);
        mario.peak_height = 6000.0;

        for _ in 0..300 {
            mario.step(&grid);
            if mario.action != knockback::ids::FORWARD_AIR_KB {
                break;
            }
        }

        assert_eq!(
            mario.action,
            knockback::ids::HARD_FORWARD_GROUND_KB,
            "debería estamparse, no aterrizar suave"
        );
        assert!(
            mario.hurt_counter > 0,
            "y haber acumulado daño, lleva {}",
            mario.hurt_counter
        );
    }

    /// **La parada de aterrizaje dura lo que dura su animación.**
    ///
    /// No es un contador de frames inventado: sale de los metadatos extraídos de la
    /// referencia. Que el número coincida con la tabla demuestra que el reloj está
    /// conduciendo la transición y no un temporizador cualquiera.
    ///
    /// # La duración no es `loop_end`
    ///
    /// Es `loop_end - start_frame`. **Las animaciones no empiezan todas en cero**: la de
    /// aterrizaje genérico arranca en el frame 9 y acaba en el 24, así que dura quince, no
    /// veinticuatro. Escribí este test esperando `loop_end` y falló; el error era mío.
    #[test]
    fn la_parada_de_aterrizaje_dura_lo_que_su_animacion() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let parada =
            stationary::land_stop(stationary::ids::FREEFALL_LAND_STOP).expect("está en la tabla");
        let meta = animation::anim_metadata(parada.anim).expect("la animación existe");

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(stationary::ids::FREEFALL_LAND_STOP);

        let mut frames = 0;
        for _ in 0..200 {
            mario.step(&grid);
            frames += 1;
            if mario.action != stationary::ids::FREEFALL_LAND_STOP {
                break;
            }
        }

        assert_eq!(mario.action, actions::ACT_IDLE, "debería acabar en reposo");
        assert_eq!(
            frames,
            i32::from(meta.loop_end - meta.start_frame),
            "y durar exactamente los frames de su animación"
        );
        assert!(
            meta.start_frame > 0,
            "y esta en concreto no empieza en cero, que es lo que hace el test interesante"
        );
    }

    /// **Nadar con ritmo gana fuerza; aporrear el botón no.**
    ///
    /// Es el mecanismo de nadar rápido, y solo se ve ejercitando la cadena entera de
    /// acciones: la fuerza no vive en ninguna de las tres, sino en cómo se turnan.
    #[test]
    fn nadar_con_ritmo_gana_fuerza() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        const NIVEL: f32 = 3000.0;

        // Mantener A: pataleo constante, sin ritmo.
        let mut aporreando = MarioState::new(Vec3f::new(0.0, 500.0, 0.0));
        aporreando.water_level = NIVEL;
        aporreando.set_action(water::ids::FLUTTER_KICK);
        for _ in 0..60 {
            aporreando.input = stationary::input_flags::A_DOWN;
            aporreando.step(&grid);
        }

        assert_eq!(
            aporreando.swim_strength.0,
            water::MIN_SWIM_STRENGTH,
            "pataleando sin soltar no se gana fuerza"
        );

        // Soltar A al final de la brazada sí la gana.
        let mut con_ritmo = MarioState::new(Vec3f::new(0.0, 500.0, 0.0));
        con_ritmo.water_level = NIVEL;
        con_ritmo.set_action(water::ids::SWIMMING_END);
        con_ritmo.stroke.timer = water::SWIMMING_END_CHAIN_AT;
        con_ritmo.input = stationary::input_flags::A_DOWN;
        con_ritmo.step(&grid);

        assert!(
            con_ritmo.swim_strength.0 > water::MIN_SWIM_STRENGTH,
            "encadenar al final de la brazada debería subir la fuerza, quedó {}",
            con_ritmo.swim_strength.0
        );
    }

    /// **La brazada termina sola en pataleo si se mantiene A.**
    ///
    /// Escribí este test sin mantener A y acabó en el final de la brazada, no en el pataleo.
    /// No era un fallo: el bucle de re-despacho ejecuta el pataleo **en el mismo frame**, y
    /// sin A mantenido el pataleo cede el turno de inmediato. La cascada de tres acciones en
    /// un frame es lo que hace la referencia.
    ///
    /// Destapó además un hueco: A **mantenido** y A **recién pulsado** son flags distintos, y
    /// nadar usa los dos para cosas diferentes. Solo existía el segundo.
    #[test]
    fn la_brazada_termina_sola_en_pataleo() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 500.0, 0.0));
        mario.water_level = 3000.0;
        mario.set_action(water::ids::BREASTSTROKE);

        for _ in 0..40 {
            // A mantenido pero sin flanco: no encadena la brazada, y el pataleo aguanta.
            mario.input = stationary::input_flags::A_DOWN;
            mario.step(&grid);
            if mario.action != water::ids::BREASTSTROKE {
                break;
            }
        }

        assert_eq!(mario.action, water::ids::FLUTTER_KICK);
    }

    /// **Con la gorra metálica Mario anda por el fondo en vez de nadar.**
    ///
    /// Es la característica del bloque: la acción está en el grupo sumergido pero usa el
    /// paso de tierra. Se comprueba que se queda pegado al lecho mientras avanza.
    #[test]
    fn con_gorra_metalica_mario_anda_por_el_fondo() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.water_level = 3000.0;
        mario.metal_cap = true;
        mario.set_action(water::metal::act::WALKING);

        let stick = ControllerState {
            stick_y: 80,
            ..ControllerState::NEUTRAL
        };
        let cam = Angle(i16::MIN);

        for _ in 0..40 {
            mario.update_inputs(&stick, cam);
            mario.step(&grid);
        }

        assert_eq!(
            mario.action,
            water::metal::act::WALKING,
            "debería seguir andando"
        );
        assert_eq!(mario.pos.y, 0.0, "y pegado al lecho, no flotando");
        assert!(
            mario.forward_vel > 5.0,
            "avanzando de verdad, va a {}",
            mario.forward_vel
        );
        assert!(
            mario.forward_vel <= water::metal::WALK_SPEED_CAP,
            "sin pasar del tope metálico"
        );
    }

    /// **Perder la gorra bajo el agua interrumpe cualquier acción metálica.**
    #[test]
    fn perder_la_gorra_bajo_el_agua_devuelve_a_flotar() {
        let lecho = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [lecho];
        let grid = SpatialCollisionGrid::new(&surfaces);

        for accion in [
            water::metal::act::STANDING,
            water::metal::act::WALKING,
            water::metal::act::FALLING,
            water::metal::act::JUMP,
            water::metal::act::JUMP_LAND,
            water::metal::act::FALL_LAND,
        ] {
            let mut mario = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
            mario.water_level = 3000.0;
            mario.metal_cap = false; // Sin gorra.
            mario.set_action(accion);
            mario.step(&grid);

            assert_eq!(
                mario.action,
                water::ids::WATER_IDLE,
                "{accion:#010x} debería caer a flotar"
            );
        }
    }

    /// **Con los brazos ocupados, Mario se mueve igual pero cambia de acción.**
    ///
    /// La física es la misma —mismo modelo de velocidad, mismo paso— y lo que cambia es en
    /// qué acción está. Es lo que permite que las variantes sean configuración y no treinta
    /// copias del movimiento.
    #[test]
    fn con_objeto_la_fisica_es_la_misma_pero_la_accion_no() {
        let suelo = Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let stick = ControllerState {
            stick_y: 80,
            ..ControllerState::NEUTRAL
        };
        let cam = Angle(i16::MIN);

        let correr = |con_objeto: bool| {
            let mut mario = MarioState::new(Vec3f::ZERO);
            if con_objeto {
                mario.held = Some(holding::Carry::Light(crate::objects::ObjectId(0)));
                mario.set_action(holding::ids::WALKING);
            } else {
                mario.set_action(actions::ACT_WALKING);
            }
            for _ in 0..30 {
                mario.update_inputs(&stick, cam);
                mario.step(&grid);
            }
            (mario.action, mario.forward_vel, mario.pos.z)
        };

        let (accion_libre, vel_libre, z_libre) = correr(false);
        let (accion_ocupada, vel_ocupada, z_ocupada) = correr(true);

        assert_eq!(vel_libre, vel_ocupada, "la velocidad debería ser idéntica");
        assert_eq!(z_libre, z_ocupada, "y el avance también");

        assert_eq!(accion_libre, actions::ACT_WALKING);
        assert_eq!(
            accion_ocupada,
            holding::ids::WALKING,
            "pero la acción es la variante con objeto"
        );
    }

    /// **Coger y soltar mueve a Mario entre las dos versiones de su acción.**
    #[test]
    fn coger_y_soltar_cambia_de_version() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 42.0, 0.0));
        mario.set_action(actions::ACT_WALKING);

        mario.pick_up(holding::Carry::Light(crate::objects::ObjectId(7)));
        assert_eq!(mario.action, holding::ids::WALKING);
        assert!(mario.is_holding());

        let caida = mario
            .drop_held(Vec3f::new(100.0, 999.0, 200.0))
            .expect("llevaba algo");

        assert_eq!(mario.action, actions::ACT_WALKING, "vuelve a la normal");
        assert!(!mario.is_holding());

        // El bug de clonado: la Y del objeto es la de Mario, no la suya.
        assert_eq!(caida.y, 42.0);
        assert_eq!(caida.x, 100.0);
    }

    /// **Un objeto pesado manda a Mario a su propia acción, no a la del ligero.**
    ///
    /// Y con él no hay variante de caminar normal: solo la pesada.
    #[test]
    fn un_objeto_pesado_va_a_sus_propias_acciones() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);

        mario.pick_up(holding::Carry::Heavy(crate::objects::ObjectId(3)));

        assert_eq!(
            mario.action,
            holding::ids::HEAVY_IDLE,
            "con algo pesado se para, no sigue andando"
        );
        assert_ne!(mario.action, holding::ids::IDLE);
    }

    /// **Recibir un golpe suelta lo que Mario llevara.**
    ///
    /// La referencia lo hace pasando por el helper que suelta antes de cambiar de acción.
    /// Por eso no se puede transportar nada atravesando enemigos.
    #[test]
    fn recibir_un_golpe_suelta_el_objeto() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);
        mario.pick_up(holding::Carry::Light(crate::objects::ObjectId(1)));
        assert!(mario.is_holding());

        let dano = mario
            .take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 2, false)
            .expect("no era invulnerable");

        assert!(!mario.is_holding(), "el golpe debería soltarlo");
        assert!(dano > 0);

        // Y el retroceso es uno normal, no su variante con objeto.
        assert!(
            knockback::ground_knockback(mario.action).is_some(),
            "quedó en {:#010x}",
            mario.action
        );
    }

    /// **La gorra metálica anula el daño pero no el retroceso.**
    #[test]
    fn el_metal_anula_el_dano_pero_no_el_empujon() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.metal_cap = true;
        mario.set_action(actions::ACT_WALKING);

        let antes = mario.hurt_counter;
        let dano = mario
            .take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 4, false)
            .expect("no era invulnerable");

        assert_eq!(dano, 0, "sin daño");
        assert_eq!(mario.hurt_counter, antes, "y sin subir el contador");
        assert!(
            knockback::ground_knockback(mario.action).is_some(),
            "pero sí sale despedido"
        );
    }

    /// **Sin gorra en la cabeza duele más.**
    #[test]
    fn sin_gorra_duele_mas() {
        let golpear = |cap: bool| {
            let mut mario = MarioState::new(Vec3f::ZERO);
            mario.cap_on_head = cap;
            mario.set_action(actions::ACT_WALKING);
            mario
                .take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 2, false)
                .expect("no era invulnerable")
        };

        assert!(
            golpear(false) > golpear(true),
            "sin gorra: {}, con gorra: {}",
            golpear(false),
            golpear(true)
        );
    }

    /// Siendo invulnerable, el golpe no llega.
    #[test]
    fn siendo_invulnerable_el_golpe_no_llega() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);
        mario.invinc_timer = 10;

        assert_eq!(
            mario.take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 4, false),
            None
        );
        assert_eq!(mario.action, actions::ACT_WALKING, "y no cambia de acción");
    }

    /// **El medio decide de qué tabla sale el retroceso.**
    ///
    /// El mismo golpe manda a una acción de tierra, de aire o de agua según dónde esté Mario.
    #[test]
    fn el_medio_decide_el_tipo_de_retroceso() {
        let golpear_en = |accion: u32| {
            let mut mario = MarioState::new(Vec3f::ZERO);
            mario.set_action(accion);
            mario.take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 2, false);
            mario.action
        };

        let en_tierra = golpear_en(actions::ACT_WALKING);
        let en_aire = golpear_en(actions::ACT_JUMP);
        let en_agua = golpear_en(water::ids::BREASTSTROKE);

        assert!(knockback::ground_knockback(en_tierra).is_some());
        assert!(knockback::air_knockback(en_aire).is_some());
        assert!(
            en_agua == water::ids::BACKWARD_WATER_KB || en_agua == water::ids::FORWARD_WATER_KB,
            "en el agua quedó {en_agua:#010x}"
        );
    }

    /// **Cien monedas sueltas la estrella una sola vez.**
    ///
    /// Recogiendo de una en una, el aviso llega en el cruce exacto y no vuelve.
    #[test]
    fn cien_monedas_sueltan_la_estrella_una_sola_vez() {
        use crate::objects::collectible::CoinKind;

        let mut mario = MarioState::new(Vec3f::ZERO);
        let mut avisos = 0;

        for _ in 0..150 {
            if mario.collect_coin(CoinKind::Yellow, true) {
                avisos += 1;
            }
        }

        assert_eq!(avisos, 1, "la estrella debería aparecer una sola vez");
        assert_eq!(mario.num_coins, 150);
        assert!(mario.heal_counter > 0, "y las monedas curan");
    }

    /// **Coger una estrella suelta lo que Mario llevara.**
    ///
    /// Igual que recibir un golpe: no se puede terminar un nivel con algo en brazos.
    #[test]
    fn coger_una_estrella_suelta_el_objeto() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);
        mario.pick_up(holding::Carry::Light(crate::objects::ObjectId(2)));
        mario.hurt_counter = 8;

        assert!(mario.collect_star(false, false));

        assert!(!mario.is_holding());
        assert_eq!(mario.hurt_counter, 0, "y borra los contadores");
        assert_eq!(mario.num_stars, 1);
    }

    /// **El baile de la estrella depende de dónde esté Mario.**
    #[test]
    fn el_baile_de_la_estrella_depende_del_medio() {
        use crate::objects::collectible::star_actions;

        let coger_en = |accion: u32| {
            let mut mario = MarioState::new(Vec3f::ZERO);
            mario.set_action(accion);
            assert!(mario.collect_star(false, false));
            mario.action
        };

        assert_eq!(coger_en(actions::ACT_WALKING), star_actions::DANCE_EXIT);
        assert_eq!(
            coger_en(water::ids::BREASTSTROKE),
            star_actions::DANCE_WATER
        );
        assert_eq!(coger_en(actions::ACT_JUMP), star_actions::FALL_AFTER_GRAB);
    }

    /// Moribundo, la estrella no se recoge y nada cambia.
    #[test]
    fn moribundo_la_estrella_no_se_recoge() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);
        mario.health = 0xFF;

        assert!(!mario.collect_star(false, false));
        assert_eq!(mario.action, actions::ACT_WALKING);
        assert_eq!(mario.num_stars, 0);
    }

    /// **Cancelar re-despacha en el mismo frame.**
    ///
    /// Parado y empujando el stick, la cadena de reposo pasa a caminar y el paso de caminar
    /// se ejecuta **ya**. La señal observable es que Mario acaba el frame pegado al suelo:
    /// eso solo lo hace el paso de tierra, que se ejecuta en la segunda vuelta del bucle.
    ///
    /// Si el despacho no volviera a entrar, Mario se quedaría flotando a la altura de
    /// partida y cada cambio de acción costaría un frame.
    #[test]
    fn cancelar_vuelve_a_despachar_en_el_mismo_frame() {
        let mut mario = MarioState::new(Vec3f::new(0.0, 40.0, 0.0));
        mario.set_action(actions::ACT_IDLE);

        let suelo = Surface::from_f32(
            Vec3f::new(-1000.0, 0.0, -1000.0),
            Vec3f::new(0.0, 0.0, 1000.0),
            Vec3f::new(1000.0, 0.0, -1000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        mario.update_inputs(
            &ControllerState {
                stick_y: 40,
                ..ControllerState::NEUTRAL
            },
            Angle::ZERO,
        );
        mario.step(&grid);

        assert_eq!(
            mario.action,
            actions::ACT_WALKING,
            "el stick debería cancelar a caminar"
        );
        assert_eq!(
            mario.pos.y, 0.0,
            "y el paso de caminar debería haberse ejecutado ya, en este mismo frame"
        );
    }

    /// **Quedarse sin salud durante un retroceso lleva a la muerte que toca.**
    ///
    /// Cada variante fuerte tiene la suya: boca arriba o boca abajo segun por donde saliera
    /// despedido.
    #[test]
    fn quedarse_sin_salud_lleva_a_su_muerte() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Salud justo por encima del minimo y dano pendiente que la hunde: es como se
        // muere de verdad, drenando, y no fijando la salud a mano.
        //
        // Primero lo escribi con la salud exactamente en el minimo y no moria: la
        // comprobacion es «menor que», no «menor o igual».
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.health = health::MIN_ALIVE_HEALTH + health::HEALTH_PER_COUNTER;
        mario.hurt_counter = 4;
        mario.set_action(knockback::ids::HARD_BACKWARD_GROUND_KB);

        for _ in 0..10 {
            mario.step(&grid);
            if death::death_action(mario.action).is_some() {
                break;
            }
        }

        assert_eq!(
            mario.action,
            death::ids::DEATH_ON_BACK,
            "el retroceso hacia atras muere boca arriba"
        );
    }

    /// **Muerto, Mario no se mueve.**
    ///
    /// Ni gravedad ni paso: la referencia lo pega al suelo cada frame.
    #[test]
    fn muerto_mario_no_se_mueve() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(death::ids::STANDING_DEATH);
        mario.forward_vel = 30.0;
        mario.vel = Vec3f::new(10.0, 20.0, 10.0);

        let antes = mario.pos;
        for _ in 0..20 {
            mario.step(&grid);
        }

        assert_eq!(mario.pos, antes, "no deberia moverse");
        assert_eq!(mario.forward_vel, 0.0);
        assert_eq!(mario.vel, Vec3f::ZERO);
    }

    /// **El aviso de nivel salta en el frame que dice la tabla.**
    ///
    /// Es lo que conecta la muerte con el reinicio del nivel, y se guarda como bandera para
    /// que sea observable en un golden trace.
    #[test]
    fn el_aviso_de_muerte_salta_en_su_frame() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let cfg = death::death_action(death::ids::DEATH_ON_STOMACH).expect("esta en la tabla");

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(death::ids::DEATH_ON_STOMACH);

        let mut frames = 0;
        for _ in 0..200 {
            mario.step(&grid);
            frames += 1;
            if mario.warp.is_pending() {
                break;
            }
        }

        assert!(mario.warp.is_pending(), "deberia haber agendado el aviso");
        assert_eq!(mario.warp.op, crate::level::warp::WarpOp::Death);
        assert_eq!(
            frames,
            i32::from(cfg.warp_frame) + 1,
            "y en el frame que dice su tabla"
        );
    }

    /// **Muriendose, la salud ya no se mueve ni curando.**
    ///
    /// Es lo que impide revertir una muerte cogiendo una moneda.
    #[test]
    fn muriendose_curar_ya_no_sirve() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(death::ids::STANDING_DEATH);
        mario.health = health::DYING_HEALTH;
        mario.heal_counter = 20;

        for _ in 0..30 {
            mario.step(&grid);
        }

        assert_eq!(mario.health, health::DYING_HEALTH, "congelada");
        assert_eq!(mario.heal_counter, 20, "y el contador ni se gasta");
    }

    /// **La cadena completa: golpe, drenaje, muerte, aviso y disparo.**
    ///
    /// Es el recorrido entero desde recibir el ultimo golpe hasta que el nivel se entera.
    /// Cada eslabon existia por separado; este test comprueba que encajan.
    #[test]
    fn del_golpe_al_aviso_de_nivel() {
        use crate::level::warp::WarpOp;

        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(actions::ACT_WALKING);
        mario.health = health::MIN_ALIVE_HEALTH + health::HEALTH_PER_COUNTER;

        // Un golpe que lo remata.
        mario
            .take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 2, false)
            .expect("no era invulnerable");

        let mut disparo = None;
        for n in 0..400 {
            mario.step(&grid);
            if !mario.warp.is_pending() && mario.warp.op == WarpOp::None && disparo.is_none() {
                // Solo cuenta despues de haberse agendado.
            }
            if mario.warp.is_pending() {
                disparo = Some(n);
                break;
            }
        }

        assert!(disparo.is_some(), "deberia haber agendado un aviso");
        assert_eq!(mario.warp.op, WarpOp::Death);
        assert_eq!(mario.warp.node, crate::level::warp::WarpNode::Death);

        // Y el aviso se dispara pasados sus frames.
        let restantes = mario.warp.timer;
        for _ in 0..restantes - 1 {
            mario.step(&grid);
            assert!(mario.warp.is_pending(), "todavia no");
        }
        mario.step(&grid);
        assert!(!mario.warp.is_pending(), "y ahora si");
    }

    /// **Sin vidas, la misma muerte termina la partida.**
    #[test]
    fn sin_vidas_la_muerte_termina_la_partida() {
        use crate::level::warp::WarpOp;

        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.num_lives = 0;
        mario.set_action(death::ids::STANDING_DEATH);

        for _ in 0..200 {
            mario.step(&grid);
            if mario.warp.is_pending() {
                break;
            }
        }

        assert_eq!(mario.warp.op, WarpOp::GameOver);
    }

    /// **Durante el aviso Mario queda invulnerable.**
    ///
    /// Si no, un enemigo cercano seguiria pegandole durante los cuarenta y ocho frames de su
    /// propia muerte.
    #[test]
    fn durante_el_aviso_mario_es_invulnerable() {
        let suelo = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let surfaces = [suelo];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(death::ids::STANDING_DEATH);

        for _ in 0..200 {
            mario.step(&grid);
            if mario.warp.is_pending() {
                break;
            }
        }

        assert!(mario.warp.is_pending());
        assert_eq!(
            mario.take_damage_and_knock_back(Vec3f::new(0.0, 0.0, 100.0), 4, false),
            None,
            "muriendose no se le puede volver a dar"
        );
    }

    /// Un suelo plano a la altura pedida, grande de sobra.
    fn suelo_a(altura: f32) -> [Surface; 1] {
        [Surface::from_f32(
            Vec3f::new(-4000.0, altura, -4000.0),
            Vec3f::new(0.0, altura, 4000.0),
            Vec3f::new(4000.0, altura, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")]
    }

    /// **La aparición deja a Mario en las coordenadas y el rumbo del objeto.**
    #[test]
    fn la_aparicion_usa_las_coordenadas_del_objeto() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(999.0, 999.0, 999.0));
        let punto = SpawnPointData {
            pos: (1500, 200, -800),
            yaw: 0x4000,
            // Tipo aéreo: no toca la posición al entrar en la acción.
            spawn_type: spawn::types::AIRBORNE,
        };

        assert!(mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0));

        assert_eq!(mario.pos.x, 1500.0);
        assert_eq!(mario.pos.y, 200.0);
        assert_eq!(mario.pos.z, -800.0);
        assert_eq!(
            mario.face_angle.0 .0, 0x4000,
            "mira hacia donde mira el objeto"
        );
        assert_eq!(mario.action, spawn_ids::ACT_SPAWN_NO_SPIN_AIRBORNE);
    }

    /// **Un objeto un poco enterrado no deja a Mario dentro del suelo.**
    ///
    /// La altura del nodo no es la altura final: se busca el suelo con la posición ya escrita
    /// y Mario sube si hacía falta.
    ///
    /// **Pero solo alcanza hasta el búfer de setenta y ocho unidades.** Un objeto enterrado
    /// más hondo que eso no ve el suelo que tiene encima, se queda sin suelo, y Mario no
    /// sube: la corrección depende de que la búsqueda encuentre algo. Las dos mitades van en
    /// el mismo test porque la segunda es la que sorprende.
    #[test]
    fn un_objeto_enterrado_sube_al_suelo_hasta_el_bufer() {
        let surfaces = suelo_a(150.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 100, 0), // cincuenta por debajo: dentro del búfer
            yaw: 0,
            spawn_type: spawn::types::AIRBORNE,
        };
        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);
        assert_eq!(mario.pos.y, 150.0, "debería subir al suelo");

        // Y ahora el mismo objeto cuatrocientas unidades por debajo del suelo: fuera del
        // búfer, la búsqueda no lo encuentra y Mario se queda donde el objeto dice.
        let hondo = suelo_a(500.0);
        let grid_hondo = SpatialCollisionGrid::new(&hondo);
        let mut enterrado = MarioState::new(Vec3f::ZERO);
        enterrado.place_at_spawn(&punto, 0, &grid_hondo, |_, _| -11000.0);

        assert_eq!(
            enterrado.pos.y, 100.0,
            "fuera del búfer no hay suelo que encontrar"
        );
        assert!(enterrado.floor.is_none());
    }

    /// Un objeto por encima del suelo deja a Mario donde dice el objeto.
    #[test]
    fn un_objeto_en_alto_no_baja_a_mario() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 1200, 0),
            yaw: 0,
            spawn_type: spawn::types::AIRBORNE,
        };

        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);
        assert_eq!(mario.pos.y, 1200.0, "la corrección es solo hacia arriba");
    }

    /// **Aparecer bajo el agua deja a Mario nadando, sin que el tipo diga nada.**
    ///
    /// La decisión por agua va **antes** que la del tipo de aparición, y un tipo que no está
    /// en la tabla no la pisa. Es lo que hace que un comportamiento desconocido deje a Mario
    /// flotando en vez de de pie dentro del agua.
    #[test]
    fn aparecer_bajo_el_agua_deja_a_mario_nadando() {
        let surfaces = suelo_a(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0,
            // Un tipo que no está en la tabla: no impone acción.
            spawn_type: spawn::types::NONE,
        };

        // Superficie del agua a 500: Mario aparece a 0, muy por debajo del margen.
        mario.place_at_spawn(&punto, 0, &grid, |_, _| 500.0);
        assert_eq!(mario.action, actions::ACT_WATER_IDLE);

        // Y con el agua justo encima de él, no: el margen son cien unidades.
        mario.place_at_spawn(&punto, 0, &grid, |_, _| 50.0);
        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    /// **El margen de agua se compara con `<=`, no con `<`.**
    ///
    /// Justo a cien unidades bajo la superficie ya se nada. Un frontera mal puesta aquí deja
    /// a Mario de pie dentro del agua durante un frame.
    #[test]
    fn el_margen_de_agua_incluye_su_borde() {
        let surfaces = suelo_a(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0,
            spawn_type: spawn::types::NONE,
        };

        // Mario a 0, agua a 100: la diferencia es exactamente el margen.
        mario.place_at_spawn(&punto, 0, &grid, |_, _| 100.0);
        assert_eq!(mario.action, actions::ACT_WATER_IDLE, "el borde cuenta");
    }

    /// **Salir de una tubería despega a Mario.**
    ///
    /// Los 52 de velocidad vertical son lo único que distingue emerger de una tubería de
    /// aparecer de pie encima de ella.
    #[test]
    fn salir_de_una_tuberia_despega() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0,
            spawn_type: spawn::types::UNKNOWN_03,
        };

        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);

        assert_eq!(mario.action, spawn_ids::ACT_EMERGE_FROM_PIPE);
        assert_eq!(mario.vel.y, 52.0);
    }

    /// Aparecer girando impone velocidad hacia adelante, no vertical.
    #[test]
    fn aparecer_girando_impone_velocidad_hacia_adelante() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        let punto = SpawnPointData {
            pos: (0, 1000, 0),
            yaw: 0,
            spawn_type: spawn::types::SPIN_AIRBORNE,
        };

        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);

        assert_eq!(mario.action, spawn_ids::ACT_SPAWN_SPIN_AIRBORNE);
        assert_eq!(mario.forward_vel, 2.0);
        assert_eq!(mario.vel.y, 0.0, "girando no se despega");
    }

    /// **Cruzar una puerta con el bit de vuelta saca a Mario por el otro lado.**
    ///
    /// Girar antes de apartarse es lo que lo consigue. Al revés saldría del mismo lado, es
    /// decir, dentro de la puerta.
    #[test]
    fn cruzar_una_puerta_saca_a_mario_por_el_otro_lado() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0, // la puerta mira a +Z
            spawn_type: spawn::types::DOOR_WARP,
        };

        let mut recto = MarioState::new(Vec3f::ZERO);
        recto.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);

        let mut vuelto = MarioState::new(Vec3f::ZERO);
        vuelto.place_at_spawn(&punto, spawn::DOOR_ARG_FLIP, &grid, |_, _| -11000.0);

        assert!(recto.pos.z > 0.0, "sin el bit sale hacia +Z");
        assert!(vuelto.pos.z < 0.0, "con el bit sale hacia -Z");
        assert_eq!(recto.action, spawn_ids::ACT_WARP_DOOR_SPAWN);

        // Y el argumento del aviso llega a la acción: es de donde sale ese bit.
        assert_eq!(vuelto.action_arg, spawn::DOOR_ARG_FLIP);
    }

    /// **La salud, las monedas y las estrellas sobreviven al aviso.**
    ///
    /// Solo se reinician al cargar una partida. Cruzar una puerta con dos sectores de vida
    /// deja a Mario con dos sectores de vida.
    #[test]
    fn la_partida_sobrevive_a_la_aparicion() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.health = 0x300;
        mario.num_coins = 42;
        mario.num_stars = 7;
        mario.num_lives = 2;
        // Y esto sí se limpia.
        mario.hurt_counter = 12;
        mario.invinc_timer = 30;

        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0,
            spawn_type: spawn::types::AIRBORNE,
        };
        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);

        assert_eq!(mario.health, 0x300, "la salud no se toca");
        assert_eq!(mario.num_coins, 42);
        assert_eq!(mario.num_stars, 7);
        assert_eq!(mario.num_lives, 2);

        assert_eq!(mario.hurt_counter, 0, "el daño pendiente sí se limpia");
        assert_eq!(mario.invinc_timer, 0);
    }

    /// **Sin inicializar, la colocación no hace nada.**
    ///
    /// Es el centinela que impide que cargar una partida coloque a Mario dos veces.
    #[test]
    fn sin_inicializar_no_se_coloca() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(77.0, 88.0, 99.0));
        mario.action = spawn_ids::ACT_UNINITIALIZED;

        let punto = SpawnPointData {
            pos: (1000, 1000, 1000),
            yaw: 0,
            spawn_type: spawn::types::AIRBORNE,
        };

        assert!(!mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0));
        assert_eq!(mario.pos.x, 77.0, "no debería haberse movido");
        assert_eq!(mario.action, spawn_ids::ACT_UNINITIALIZED);
    }

    /// La gorra vuelve a la cabeza y las especiales se pierden.
    #[test]
    fn la_gorra_especial_se_pierde_al_aparecer() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.metal_cap = true;
        mario.cap_on_head = false;

        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0,
            spawn_type: spawn::types::AIRBORNE,
        };
        mario.place_at_spawn(&punto, 0, &grid, |_, _| -11000.0);

        assert!(!mario.metal_cap, "la metálica se pierde");
        assert!(mario.cap_on_head, "y la normal vuelve a la cabeza");
    }

    /// **Un aviso disparado llega con su nodo, no solo con su operación.**
    ///
    /// Al dispararse el aviso se borra; sin el relevo, la capa de nivel no tendría a dónde
    /// mandar a Mario.
    #[test]
    fn el_aviso_disparado_llega_con_su_nodo() {
        let surfaces = suelo_a(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 0.0, 0.0));
        mario.warp.trigger(crate::level::warp::WarpOp::StarExit, 3);
        let frames = mario.warp.timer;

        let entrada = ControllerState::default();
        for _ in 0..frames {
            mario.update_inputs(&entrada, Angle(0));
            mario.step(&grid);
        }

        let disparado = mario.requests.warp.expect("debería haber disparado");
        assert_eq!(disparado.op, crate::level::warp::WarpOp::StarExit);
        assert_eq!(disparado.node, crate::level::warp::WarpNode::Success);
        assert!(!mario.warp.is_pending(), "y el pendiente queda limpio");
    }

    /// **El agua se consulta donde Mario acaba, no donde está la puerta.**
    ///
    /// Una puerta aparta a Mario trescientas unidades. Consultando el agua en la posición del
    /// objeto, una puerta al borde de una masa de agua leería la caja equivocada: Mario
    /// aparecería de pie dentro del agua, o nadando en tierra.
    #[test]
    fn el_agua_se_consulta_en_la_posicion_final() {
        let surfaces = suelo_a(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let punto = SpawnPointData {
            pos: (0, 0, 0),
            yaw: 0, // mira a +Z, así que Mario acaba en z = +300
            spawn_type: spawn::types::DOOR_WARP,
        };

        let mut mario = MarioState::new(Vec3f::ZERO);
        // Agua solo en la mitad positiva de Z: si se consultara en (0,0) no la vería.
        mario.place_at_spawn(
            &punto,
            0,
            &grid,
            |_, z| if z > 100.0 { 500.0 } else { -11000.0 },
        );

        assert!(mario.pos.z > 0.0, "la puerta lo aparta hacia +Z");
        assert!(
            mario.water_level > 0.0,
            "debería haber leído la caja de su posición final, leyó {}",
            mario.water_level
        );
    }

    /// Suelo plano de prueba a la altura pedida.
    fn suelo_escena(altura: f32) -> [Surface; 1] {
        [Surface::from_f32(
            Vec3f::new(-4000.0, altura, -4000.0),
            Vec3f::new(0.0, altura, 4000.0),
            Vec3f::new(4000.0, altura, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")]
    }

    /// Mario en el aire, en la acción pedida, sobre suelo a cero.
    fn en_escena(action: u32) -> MarioState {
        let mut m = MarioState::new(Vec3f::new(0.0, 2000.0, 0.0));
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.set_action(action);
        m
    }

    /// **La espera visible congela a Mario: ni gravedad ni animación.**
    ///
    /// El cortocircuito de la referencia hace que durante los dieciséis primeros frames no se
    /// llame en absoluto al lanzamiento. Aplicar gravedad «porque está en el aire» rompería
    /// justo el efecto: Mario tiene que quedarse flotando donde salió del cuadro.
    #[test]
    fn la_espera_visible_congela_a_mario() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_EXIT_AIRBORNE);

        let altura = mario.pos.y;
        for _ in 0..16 {
            mario.step(&grid);
            assert_eq!(mario.pos.y, altura, "no debería moverse durante la espera");
            assert_eq!(mario.vel.y, 0.0, "ni acumular gravedad");
            assert!(mario.visible, "y debería verse");
        }

        // En el diecisiete sí lanza.
        mario.step(&grid);
        assert!(mario.vel.y < 0.0, "el frame 17 ya cae");
    }

    /// **La espera corta esconde a Mario y no ejecuta nada más.**
    ///
    /// Once frames, y en el doce reaparece y empieza a moverse. Es lo que hace que salir de
    /// una tubería no muestre a Mario dentro de ella.
    #[test]
    fn la_espera_corta_esconde_a_mario() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_EMERGE_FROM_PIPE);
        mario.pos.y = 0.0;

        for i in 0..11 {
            mario.step(&grid);
            assert!(!mario.visible, "debería estar oculto en el frame {}", i + 1);
        }

        mario.step(&grid);
        assert!(mario.visible, "y verse en el doce");
    }

    /// **Salir de una tubería empuja hacia adelante; salir de un cuadro, hacia atrás.**
    #[test]
    fn el_signo_de_la_salida_separa_tuberia_de_cuadro() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut tuberia = en_escena(spawn_ids::ACT_EMERGE_FROM_PIPE);
        tuberia.pos.y = 0.0;
        for _ in 0..12 {
            tuberia.step(&grid);
        }
        assert!(
            tuberia.forward_vel > 0.0,
            "la tubería empuja hacia adelante"
        );

        let mut cuadro = en_escena(spawn_ids::ACT_FALLING_EXIT_AIRBORNE);
        cuadro.step(&grid);
        assert_eq!(cuadro.forward_vel, 0.0, "esta sale sin velocidad");

        let mut lanzado = en_escena(spawn_ids::ACT_SPECIAL_EXIT_AIRBORNE);
        for _ in 0..12 {
            lanzado.step(&grid);
        }
        assert!(lanzado.forward_vel < 0.0, "la lanzada sale de espaldas");
    }

    /// **Morir por un aviso deja a Mario con un sector de vida, no con cero.**
    ///
    /// Es lo que evita que la muerte se vuelva a disparar al aterrizar.
    #[test]
    fn morir_por_aviso_deja_un_sector_de_vida() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_DEATH_EXIT);
        mario.health = 0;

        mario.step(&grid);

        assert_eq!(mario.health, cutscene::DYING_HEALTH);
        assert_eq!(mario.action, spawn_ids::ACT_DEATH_EXIT, "y sigue cayendo");
    }

    /// **El giro de la aparición se para de una vez para siempre.**
    ///
    /// En cuanto Mario baja de trescientas unidades sobre el suelo, el pestillo se echa y no
    /// vuelve a girar aunque vuelva a subir. Comprobar la altura cada frame daría un Mario
    /// que gira a rachas.
    #[test]
    fn el_giro_de_la_aparicion_es_un_pestillo() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = en_escena(spawn_ids::ACT_SPAWN_SPIN_AIRBORNE);
        mario.pos.y = 1000.0;
        mario.step(&grid);
        assert_eq!(mario.action_state, 0, "arriba del todo, gira");

        // Se le baja a menos de trescientas: el pestillo se echa.
        mario.pos.y = 100.0;
        mario.step(&grid);
        assert_eq!(mario.action_state, 1);

        // Y aunque vuelva a subir, no gira.
        mario.pos.y = 2000.0;
        mario.step(&grid);
        assert_eq!(mario.action_state, 1, "el pestillo no se abre");
    }

    /// **Las banderas de partícula se vacían cada frame.**
    ///
    /// Son lo que este frame pide, no lo que pidió el anterior. Si no se vaciaran, la primera
    /// salpicadura se quedaría encendida el resto de la partida y el agua se llenaría de
    /// salpicaduras que nadie pidió.
    #[test]
    fn las_particulas_se_vacian_cada_frame() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.particle_flags = particulas::flags::WATER_SPLASH;

        mario.update_inputs(&crate::ControllerState::NEUTRAL, Angle(0));

        assert_eq!(mario.particle_flags, 0, "el frame empieza sin ninguna");
    }

    /// **La salpicadura es del primer frame de la zambullida; las burbujas, de todos.**
    ///
    /// Los dos comportamientos salen del mismo `act_water_plunge` y son distintos a propósito:
    /// la salpicadura se marca dentro del `if (actionState == 0)` y las burbujas fuera. Pedir la
    /// salpicadura cada frame apilaría una por frame en el mismo sitio.
    #[test]
    fn la_zambullida_salpica_una_vez_y_burbujea_siempre() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, -500.0, 0.0));
        mario.action = stationary::ids::IDLE;
        mario.water_level = 0.0;
        mario.vel.y = -200.0;

        mario.step(&grid);
        assert_eq!(mario.action, water::ids::WATER_PLUNGE);
        assert_ne!(
            mario.particle_flags & particulas::flags::WATER_SPLASH,
            0,
            "el primer frame salpica"
        );
        assert_ne!(mario.particle_flags & particulas::flags::PLUNGE_BUBBLE, 0);

        // Segundo frame de la misma zambullida: burbujas sí, salpicadura no.
        mario.update_inputs(&crate::ControllerState::NEUTRAL, Angle(0));
        mario.step(&grid);
        if mario.action == water::ids::WATER_PLUNGE {
            assert_eq!(
                mario.particle_flags & particulas::flags::WATER_SPLASH,
                0,
                "solo salpica una vez"
            );
            assert_ne!(
                mario.particle_flags & particulas::flags::PLUNGE_BUBBLE,
                0,
                "pero burbujea mientras dure"
            );
        }
    }

    /// **Nadando en la superficie salen ondas; hundido, no.**
    ///
    /// El umbral son ciento treinta unidades, y es el cuarto del agua: distinto de los diez de
    /// «mojado», los cien de «nadando» y los ciento sesenta de las burbujas.
    #[test]
    fn las_ondas_de_superficie_tienen_su_propio_umbral() {
        let surfaces = suelo_escena(-4000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // A cien de la superficie: dentro de las 130, hay ondas.
        let mut cerca = MarioState::new(Vec3f::new(0.0, -100.0, 0.0));
        cerca.action = water::ids::WATER_IDLE;
        cerca.water_level = 0.0;
        cerca.step(&grid);
        assert_ne!(
            cerca.particle_flags & particulas::flags::IDLE_WATER_WAVE,
            0,
            "quieto en la superficie: anillo de ondas"
        );

        // A mil: ni ondas ni estela, pero sí burbujas de respirar.
        let mut hondo = MarioState::new(Vec3f::new(0.0, -1000.0, 0.0));
        hondo.action = water::ids::WATER_IDLE;
        hondo.water_level = 0.0;
        hondo.step(&grid);
        assert_eq!(
            hondo.particle_flags
                & (particulas::flags::IDLE_WATER_WAVE | particulas::flags::WAVE_TRAIL),
            0,
            "hondo no hay ondas de superficie"
        );
        assert_ne!(
            hondo.particle_flags & particulas::flags::BUBBLE,
            0,
            "pero sí burbujas de respirar"
        );
    }

    /// **Estar bajo la superficie zambulle a Mario, venga del grupo que venga.**
    ///
    /// Es la primera cancelación de cada grupo en la referencia, antes que el aplastamiento y
    /// antes que la muerte. Sin ella Mario **camina por el fondo del mar**: era exactamente lo
    /// que hacía en Jolly Roger Bay, seis mil unidades bajo la superficie, durante los 728
    /// frames de la secuencia de agua.
    #[test]
    fn estar_bajo_el_agua_zambulle_desde_los_tres_grupos() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        for accion in [
            stationary::ids::IDLE,
            moving::ids::WALKING,
            jumps::ids::FREEFALL,
        ] {
            let mut mario = MarioState::new(Vec3f::new(0.0, -500.0, 0.0));
            mario.action = accion;
            mario.water_level = 0.0;
            mario.forward_vel = 20.0;
            mario.vel.y = -30.0;

            mario.step(&grid);

            // **Puede acabar el frame ya nadando y no en la zambullida**, y es lo correcto: la
            // cancelación devuelve «la acción cambió», el bucle vuelve a despachar el mismo
            // frame, y si Mario no baja lo bastante rápido la zambullida termina ahí mismo. Lo
            // que se exige es que salga del grupo de tierra, no en qué acción acaba.
            assert_eq!(
                mario.action & actions::ACT_GROUP_MASK,
                actions::ACT_GROUP_SUBMERGED,
                "desde 0x{accion:07X} debería acabar en el agua"
            );

            // Y la zambullida frena a Mario sin pararlo en seco: entrar rápido deja a Mario
            // moviéndose. El reparto exacto se comprueba en `la_zambullida_divide_no_anula`,
            // donde el frenado del nado no se ha aplicado todavía.
            assert!(
                mario.forward_vel > 0.0 && mario.forward_vel < 20.0,
                "frena pero no para: {}",
                mario.forward_vel
            );
        }
    }

    /// **El grupo de escena no zambulle, y es deliberado.**
    ///
    /// `mario_execute_cutscene_action` no tiene cancelaciones comunes. Ponerlas haría que una
    /// escena de salida se zambullera al cruzar una caja de agua.
    #[test]
    fn el_grupo_de_escena_no_zambulle() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = en_escena(spawn_ids::ACT_DEATH_EXIT);
        mario.water_level = 0.0;
        mario.pos.y = -500.0;

        mario.step(&grid);

        assert_ne!(
            mario.action,
            water::ids::WATER_PLUNGE,
            "la escena sigue, no se zambulle"
        );
    }

    /// **La zambullida divide las velocidades, no las anula.**
    ///
    /// La de avance entre cuatro y la vertical entre dos. Ponerlas a cero haría que entrar al
    /// agua desde cualquier altura se sintiera igual, y es lo primero que hace la referencia
    /// dentro de `set_water_plunge_action`.
    ///
    /// # El número que sale es 4 y no 5, y las dos cosas son ciertas
    ///
    /// La zambullida deja `20 / 4 = 5`. Pero cancelar devuelve «la acción cambió», el bucle
    /// vuelve a despachar el mismo frame, y `act_water_plunge` —que es una acción quieta— llama
    /// a `stationary_slow_down`, que acerca la velocidad a cero de uno en uno. Al acabar el
    /// frame quedan 4. La referencia hace exactamente esa misma secuencia.
    #[test]
    fn la_zambullida_divide_no_anula() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, -500.0, 0.0));
        mario.action = stationary::ids::IDLE;
        mario.water_level = 0.0;
        mario.forward_vel = 20.0;
        mario.vel.y = -200.0;

        mario.step(&grid);

        assert_eq!(
            mario.action,
            water::ids::WATER_PLUNGE,
            "sigue zambulléndose"
        );
        assert_eq!(
            mario.forward_vel, 4.0,
            "20 entre cuatro, menos uno de frenado"
        );
    }

    /// **La zambullida termina, y termina en una acción de nado.**
    ///
    /// `ACT_WATER_PLUNGE` estaba definida como constante y no la resolvía nadie: Mario entraba
    /// al agua y se quedaba en ella para siempre. Con 728 frames de secuencia salían 728 frames
    /// de la misma acción y cero unidades recorridas.
    #[test]
    fn la_zambullida_acaba_nadando() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Cayendo rápido, para que la zambullida dure más de un frame: la condición de salida
        // es «ya no bajo a más de cinco», así que entrando parado terminaría en el acto.
        let mut mario = MarioState::new(Vec3f::new(0.0, -500.0, 0.0));
        mario.action = stationary::ids::IDLE;
        mario.water_level = 0.0;
        mario.vel.y = -200.0;

        mario.step(&grid);
        assert_eq!(
            mario.action,
            water::ids::WATER_PLUNGE,
            "empieza zambulléndose"
        );

        // El tope de la referencia son veinte frames; se le da margen y se exige que salga.
        let mut salio = None;
        for f in 0..40 {
            mario.step(&grid);
            if mario.action != water::ids::WATER_PLUNGE {
                salio = Some(f + 1);
                break;
            }
        }

        let f = salio.expect("la zambullida tiene que terminar");
        assert!(
            f <= water::PLUNGE_MAX_FRAMES as usize + 1,
            "tardó {f} frames"
        );
        assert_eq!(
            mario.action & actions::ACT_GROUP_MASK,
            actions::ACT_GROUP_SUBMERGED,
            "y termina nadando, no en tierra"
        );
    }

    /// **«Mojado» y «nadando» son dos umbrales distintos.**
    ///
    /// La bandera se enciende a diez unidades bajo la superficie y la zambullida se dispara a
    /// cien. Entre las dos hay una franja de noventa unidades donde Mario está dentro del agua
    /// y todavía no nada. Igualarlas parece una simplificación y cambia dónde empieza a nadar.
    #[test]
    fn mojado_y_nadando_no_son_el_mismo_umbral() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // A cincuenta bajo la superficie: mojado, pero no nada.
        let mut mario = MarioState::new(Vec3f::new(0.0, -50.0, 0.0));
        mario.action = stationary::ids::IDLE;
        mario.water_level = 0.0;
        mario.step(&grid);

        assert_ne!(mario.action, water::ids::WATER_PLUNGE, "todavía no nada");
        assert_ne!(
            mario.input & stationary::input_flags::IN_WATER,
            0,
            "pero sí está mojado"
        );
    }

    /// **Apareciendo sobre agua, la aparición con giro cancela y zambulle.**
    ///
    /// Es la única de las catorce acciones del grupo que cancela y vuelve a despachar el mismo
    /// frame. Y la zambullida **divide** las velocidades en vez de anularlas.
    #[test]
    fn la_aparicion_con_giro_zambulle_y_cancela() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = en_escena(spawn_ids::ACT_SPAWN_SPIN_AIRBORNE);
        mario.pos.y = 0.0;
        mario.water_level = 500.0;
        mario.vel.y = -40.0;
        mario.forward_vel = 20.0;

        mario.step(&grid);

        assert_eq!(
            mario.action,
            actions::ACT_WATER_PLUNGE,
            "debería zambullirse"
        );

        // Y **ya ha corrido un frame de zambullida en este mismo frame**: cancelar significa
        // volver a despachar, así que Mario está por debajo de donde lo dejó la colocación.
        assert!(
            mario.pos.y < 500.0 - water::PLUNGE_DEPTH,
            "el re-despacho debería haberlo hundido más, quedó en {}",
            mario.pos.y
        );
    }

    /// **La aparición sin giro mira el agua DESPUÉS del paso, y el agua gana.**
    ///
    /// Aterrizando y quedando bajo el agua el mismo frame, la zambullida sobrescribe el
    /// aterrizaje. Mirar el agua antes daría el resultado contrario.
    #[test]
    fn en_la_aparicion_sin_giro_gana_el_agua() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = en_escena(spawn_ids::ACT_SPAWN_NO_SPIN_AIRBORNE);
        mario.pos.y = 5.0;
        mario.vel.y = -10.0;
        // Agua muy por encima: al aterrizar seguirá sumergido.
        mario.water_level = 900.0;

        mario.step(&grid);

        assert_eq!(
            mario.action,
            actions::ACT_WATER_PLUNGE,
            "el agua debería sobrescribir el aterrizaje"
        );
    }

    /// **El teletransporte termina en el frame treinta y tres, ni antes ni después.**
    ///
    /// El contador se compara antes de incrementarse y con una igualdad: treinta y dos frames
    /// de fundido y la transición en el siguiente.
    #[test]
    fn el_teletransporte_termina_en_el_frame_treinta_y_tres() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_TELEPORT_FADE_IN);
        mario.pos.y = 0.0;

        for i in 0..32 {
            mario.step(&grid);
            assert_eq!(
                mario.action,
                spawn_ids::ACT_TELEPORT_FADE_IN,
                "todavía no, va por el frame {}",
                i + 1
            );
        }

        mario.step(&grid);
        assert_eq!(
            mario.action,
            actions::ACT_IDLE,
            "y en el treinta y tres, sí"
        );
    }

    /// Bajo el agua, el teletransporte deja a Mario flotando en vez de de pie.
    #[test]
    fn el_teletransporte_bajo_el_agua_deja_flotando() {
        let surfaces = suelo_escena(-2000.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_TELEPORT_FADE_IN);
        mario.pos.y = 0.0;
        mario.water_level = 500.0;

        for _ in 0..33 {
            mario.step(&grid);
        }

        assert_eq!(mario.action, actions::ACT_WATER_IDLE);
    }

    /// **Los aterrizajes de aparición acaban levantando a Mario.**
    #[test]
    fn los_aterrizajes_de_aparicion_acaban_de_pie() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        for accion in [
            spawn_ids::ACT_SPAWN_SPIN_LANDING,
            spawn_ids::ACT_SPAWN_NO_SPIN_LANDING,
        ] {
            let mut mario = en_escena(accion);
            mario.pos.y = 0.0;

            let mut de_pie = false;
            for _ in 0..120 {
                mario.step(&grid);
                if mario.action == actions::ACT_IDLE {
                    de_pie = true;
                    break;
                }
            }
            assert!(de_pie, "{accion:#010x} debería acabar de pie");
        }
    }

    /// **La escena pega a Mario al suelo sin comprobar nada.**
    ///
    /// Es la causa conocida de hundimientos de la referencia: sobre una plataforma que baja,
    /// Mario la atraviesa. Se replica a propósito.
    #[test]
    fn la_escena_pega_a_mario_al_suelo_sin_comprobar() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = en_escena(spawn_ids::ACT_SPAWN_SPIN_LANDING);
        mario.pos.y = 800.0;

        mario.step(&grid);

        assert_eq!(mario.pos.y, 0.0, "lo teletransporta al suelo de golpe");
        assert_eq!(mario.vel.y, 0.0);
        assert_eq!(mario.forward_vel, 0.0);
    }

    /// **Sin puerta que le conteste, Mario sale en cuanto puede.**
    ///
    /// La referencia desreferencia el objeto usado sin comprobarlo: sin puerta, allí se
    /// rompería. Aquí el espejo se queda a cero —«cerrada»— y Mario sale en su segundo frame,
    /// que es lo más suave que puede degradar. Se fija para que se vea si alguna vez cambia.
    #[test]
    fn sin_puerta_mario_sale_en_cuanto_puede() {
        let surfaces = suelo_escena(0.0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        let mut mario = en_escena(spawn_ids::ACT_WARP_DOOR_SPAWN);
        mario.pos.y = 0.0;

        mario.step(&grid);
        assert_eq!(
            mario.action,
            spawn_ids::ACT_WARP_DOOR_SPAWN,
            "el primero no sale nunca"
        );
        assert_eq!(mario.action_state, 1, "pero sí marca su primer frame");
        assert!(
            mario.requests.door_open.is_some(),
            "y deja pedida la apertura"
        );

        mario.step(&grid);
        assert_eq!(mario.action, actions::ACT_IDLE, "y en el segundo sale");
    }

    /// Mario aterrizado en la escena de salida, sobre suelo plano.
    fn en_salida() -> (MarioState, [Surface; 1]) {
        let mut m = MarioState::new(Vec3f::new(0.0, 0.0, 0.0));
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.set_action(cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG);
        (
            m,
            [Surface::from_f32(
                Vec3f::new(-4000.0, 0.0, -4000.0),
                Vec3f::new(0.0, 0.0, 4000.0),
                Vec3f::new(4000.0, 0.0, -4000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano")],
        )
    }

    /// Corre frames hasta que el estado interno cambie, o se rinde.
    fn hasta_cambiar_estado(m: &mut MarioState, grid: &SpatialCollisionGrid, tope: u32) -> bool {
        let inicial = m.action_state;
        for _ in 0..tope {
            m.step(grid);
            if m.action_state != inicial {
                return true;
            }
        }
        false
    }

    /// **La celebración normal es la de la gorra.**
    ///
    /// Con gorra en la cabeza y sin ser un curso de Bowser, el estado que gana es el tres.
    #[test]
    fn la_celebracion_normal_es_la_de_la_gorra() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);

        assert_eq!(mario.action_state, cutscene::exit_states::LANDING);
        assert!(
            hasta_cambiar_estado(&mut mario, &grid, 300),
            "debería decidir"
        );
        assert_eq!(mario.action_state, cutscene::exit_states::CAP);
    }

    /// Sin gorra, la celebración es la de buscarla.
    #[test]
    fn sin_gorra_la_celebracion_es_buscarla() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.cap_on_head = false;

        assert!(hasta_cambiar_estado(&mut mario, &grid, 300));
        assert_eq!(mario.action_state, cutscene::exit_states::NO_CAP);
    }

    /// **La llave gana siempre, incluso sin gorra.**
    ///
    /// Las tres asignaciones de la referencia son una cascada, no ramas excluyentes: la última
    /// que se cumple es la que manda, y la de la llave va la última.
    #[test]
    fn la_llave_gana_incluso_sin_gorra() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.cap_on_head = false;
        mario.exiting_bowser_course = true;

        assert!(hasta_cambiar_estado(&mut mario, &grid, 300));
        assert_eq!(
            mario.action_state,
            cutscene::exit_states::KEY,
            "la llave debería ganar a la ausencia de gorra"
        );
    }

    /// **Sin elegir opción, Mario se queda celebrando indefinidamente.**
    ///
    /// No es un bloqueo: la referencia espera igual. «Pasada del final» es un mayor-o-igual,
    /// así que la animación se queda colgada en su último frame todo lo que haga falta.
    #[test]
    fn sin_elegir_opcion_mario_sigue_celebrando() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);

        for _ in 0..600 {
            mario.step(&grid);
        }

        assert_eq!(
            mario.action,
            cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG,
            "sin opción elegida no sale de aquí"
        );
        assert!(mario.requests.save.is_none(), "y no pide guardar nada");
    }

    /// **Elegir «guardar y seguir» pide guardar y deja a Mario de pie.**
    #[test]
    fn guardar_y_seguir_pide_guardar_y_deja_de_pie() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        // Ya tenía estrellas de sobra: no cruza ningún hito, así que no hay carta.
        mario.num_stars = 40;
        mario.prev_num_stars_for_dialog = 40;

        hasta_cambiar_estado(&mut mario, &grid, 300);
        mario.save_option = menu::MenuOption::SaveAndContinue;

        let mut salio = false;
        for _ in 0..300 {
            mario.step(&grid);
            if mario.action == actions::ACT_IDLE {
                salio = true;
                break;
            }
        }

        assert!(
            salio,
            "debería acabar de pie, quedó en {:#010x}",
            mario.action
        );
        let peticion = mario.requests.save.expect("debería pedir guardar");
        assert!(peticion.write);
        assert!(!peticion.quit);
    }

    /// **Cruzando un hito, Mario se para a leer la carta de Peach.**
    #[test]
    fn cruzando_un_hito_mario_lee_la_carta() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        // Acaba de llegar a ocho estrellas viniendo de siete.
        mario.num_stars = 8;
        mario.prev_num_stars_for_dialog = 7;

        hasta_cambiar_estado(&mut mario, &grid, 300);
        mario.save_option = menu::MenuOption::SaveAndContinue;

        let mut leyendo = false;
        for _ in 0..300 {
            mario.step(&grid);
            if mario.action == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG {
                leyendo = true;
                break;
            }
        }

        assert!(leyendo, "debería ponerse a leer");
        assert_eq!(
            mario.action_arg, 143,
            "con el diálogo de las ocho estrellas"
        );
    }

    /// **Esperar no consume el hito.**
    ///
    /// Consultar el diálogo adelanta la marca, así que si se consultara cada frame mientras
    /// Mario espera, la carta se gastaría sin mostrarse y el jugador no la vería nunca.
    #[test]
    fn esperar_no_consume_el_hito() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.num_stars = 8;
        mario.prev_num_stars_for_dialog = 7;

        // Doscientos frames sin elegir nada.
        for _ in 0..200 {
            mario.step(&grid);
        }
        assert_eq!(
            mario.prev_num_stars_for_dialog, 7,
            "la marca no debería haberse movido"
        );

        // Y al elegir, la carta sigue ahí.
        mario.save_option = menu::MenuOption::SaveAndContinue;
        for _ in 0..300 {
            mario.step(&grid);
            if mario.action == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG {
                break;
            }
        }
        assert_eq!(mario.action_arg, 143);
    }

    /// **Guardar y salir pide las dos cosas y NO cambia de acción.**
    ///
    /// El tiempo se queda parado mientras la pantalla funde a negro.
    #[test]
    fn guardar_y_salir_no_cambia_de_accion() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.num_stars = 40;
        mario.prev_num_stars_for_dialog = 40;

        hasta_cambiar_estado(&mut mario, &grid, 300);
        mario.save_option = menu::MenuOption::SaveAndQuit;

        for _ in 0..300 {
            mario.step(&grid);
            if mario.requests.save.is_some() {
                break;
            }
        }

        let peticion = mario.requests.save.expect("debería pedir guardar y salir");
        assert!(peticion.write);
        assert!(peticion.quit);
        assert_eq!(
            mario.action,
            cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG,
            "y Mario se queda donde está"
        );
    }

    /// **La celebración con gorra se la quita y se la vuelve a poner.**
    ///
    /// Entre medias la lleva en la mano, que es un estado propio y no la negación del otro.
    #[test]
    fn la_celebracion_con_gorra_se_la_quita_y_se_la_pone() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);

        hasta_cambiar_estado(&mut mario, &grid, 300);
        assert_eq!(mario.action_state, cutscene::exit_states::CAP);

        let mut en_mano = false;
        let mut vuelta = false;
        for _ in 0..200 {
            mario.step(&grid);
            if mario.cap_in_hand {
                en_mano = true;
            }
            if en_mano && mario.cap_on_head && !mario.cap_in_hand {
                vuelta = true;
                break;
            }
        }

        assert!(en_mano, "debería quitársela");
        assert!(vuelta, "y volver a ponérsela");
    }

    /// El giro de media vuelta es del ángulo de cara, y solo ocurre al elegir.
    #[test]
    fn el_giro_de_media_vuelta_ocurre_una_sola_vez() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.num_stars = 40;
        mario.prev_num_stars_for_dialog = 40;
        mario.face_angle.0 = Angle(0);

        hasta_cambiar_estado(&mut mario, &grid, 300);
        assert_eq!(mario.face_angle.0 .0, 0, "celebrando no gira");

        mario.save_option = menu::MenuOption::SaveAndContinue;
        for _ in 0..300 {
            mario.step(&grid);
            if mario.action == actions::ACT_IDLE {
                break;
            }
        }
        assert_eq!(
            mario.face_angle.0 .0, -0x8000_i32 as i16,
            "y al elegir da media vuelta"
        );
    }

    /// Mario leyendo un diálogo, sobre suelo plano.
    fn leyendo(dialogo: u32) -> (MarioState, [Surface; 1]) {
        let mut m = MarioState::new(Vec3f::ZERO);
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.set_action(cutscene::exits::ACT_READING_AUTOMATIC_DIALOG);
        m.action_arg = dialogo;
        (
            m,
            [Surface::from_f32(
                Vec3f::new(-4000.0, 0.0, -4000.0),
                Vec3f::new(0.0, 0.0, 4000.0),
                Vec3f::new(4000.0, 0.0, -4000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano")],
        )
    }

    /// **El estado cero no existe: en el primer frame ya vale uno.**
    ///
    /// El contador sube antes de compararse. Empezando en cero, el tiempo se pararía un frame
    /// tarde y toda la escena iría desplazada.
    #[test]
    fn el_estado_cero_no_existe() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);

        assert_eq!(mario.action_state, 0, "antes de nada");
        mario.step(&grid);
        assert_eq!(mario.action_state, 1, "y en el primer frame ya es uno");
        assert!(!mario.time_stop, "el tiempo se para en el segundo");

        mario.step(&grid);
        assert_eq!(mario.action_state, 2);
        assert!(mario.time_stop, "aquí sí");
    }

    /// **Mario levanta la vista ocho frames y la baja otros ocho.**
    ///
    /// El contador da la vuelta al restarle desde cero, y el ángulo se lee con signo: por eso
    /// sale negativo y Mario mira arriba. Evitar el desbordamiento lo dejaría mirando al suelo.
    #[test]
    fn mario_levanta_la_vista_y_la_baja() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Ocho frames levantándola.
        for _ in 0..8 {
            mario.step(&grid);
        }
        assert_eq!(
            mario.action_timer as i16, -8192,
            "ocho veces mil veinticuatro, hacia arriba"
        );

        // El cuadro se abre y se cierra enseguida.
        mario.step(&grid);
        assert_eq!(mario.dialog_id, 143, "y aquí se abre el cuadro");
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        // Ocho más bajándola.
        for _ in 0..10 {
            mario.step(&grid);
        }
        assert_eq!(mario.action_timer, 0, "y vuelve a mirar de frente");
    }

    /// **Mientras el cuadro siga abierto, Mario espera clavado.**
    ///
    /// El estado retrocede uno y el incremento del frame siguiente lo devuelve. Y el cuadro
    /// **no se vuelve a abrir**: el estado nueve ya no se alcanza.
    #[test]
    fn con_el_cuadro_abierto_mario_espera_clavado() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);

        for _ in 0..300 {
            mario.step(&grid);
        }

        assert_eq!(
            mario.action,
            cutscene::exits::ACT_READING_AUTOMATIC_DIALOG,
            "sigue leyendo"
        );
        // **Nueve entre frames, no diez.** El decremento ocurre al final de la rama de la
        // espera, así que el valor que queda guardado es el de antes: al frame siguiente el
        // incremento lo devuelve a diez y se vuelve a evaluar la misma rama.
        assert_eq!(mario.action_state, 9, "clavado en la espera");
        assert_eq!(mario.dialog_id, 143, "y con el mismo cuadro, no otro");
    }

    /// **Cerrando el cuadro, Mario termina de leer y se queda de pie.**
    #[test]
    fn cerrando_el_cuadro_mario_termina() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);

        for _ in 0..30 {
            mario.step(&grid);
        }
        assert_eq!(mario.action_state, 9, "esperando");

        // El jugador cierra el cuadro.
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        let mut acabo = false;
        for _ in 0..60 {
            mario.step(&grid);
            if mario.action == actions::ACT_IDLE {
                acabo = true;
                break;
            }
        }

        assert!(
            acabo,
            "debería acabar de pie, quedó en {:#010x}",
            mario.action
        );
        assert!(!mario.time_stop, "y el tiempo vuelve a correr");
    }

    /// **Entre el diecinueve y el veinticuatro no pasa nada, y son seis frames que se ven.**
    ///
    /// Ninguna rama de la cadena casa ahí. No es un descuido que convenga acortar.
    #[test]
    fn hay_seis_frames_en_los_que_no_pasa_nada() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Llegar a la espera y cerrar el cuadro.
        for _ in 0..30 {
            mario.step(&grid);
        }
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        // Avanzar hasta que baje del todo la vista.
        while mario.action_state < 19
            && mario.action == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG
        {
            mario.step(&grid);
        }

        let angulo = mario.action_timer;
        let mut quietos = 0;
        while mario.action_state < 25
            && mario.action == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG
        {
            mario.step(&grid);
            assert_eq!(mario.action_timer, angulo, "el ángulo no debería moverse");
            quietos += 1;
        }

        assert_eq!(quietos, 6, "seis frames sin que pase nada");
    }

    /// **Tras un baile de estrella bajo el agua, Mario vuelve a flotar y no a estar de pie.**
    #[test]
    fn desde_el_agua_mario_vuelve_a_flotar() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.prev_action = cutscene::exits::ACT_STAR_DANCE_WATER;

        for _ in 0..30 {
            mario.step(&grid);
        }
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        let mut flotando = false;
        for _ in 0..60 {
            mario.step(&grid);
            if mario.action == actions::ACT_WATER_IDLE {
                flotando = true;
                break;
            }
        }
        assert!(flotando, "debería volver a flotar");
    }

    /// Tras abrir una puerta de estrella, Mario entra andando solo.
    #[test]
    fn desde_la_puerta_de_estrella_mario_entra_andando() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.prev_action = cutscene::exits::ACT_UNLOCKING_STAR_DOOR;

        for _ in 0..30 {
            mario.step(&grid);
        }
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        let mut andando = false;
        for _ in 0..60 {
            mario.step(&grid);
            if mario.action == actions::ACT_WALKING {
                andando = true;
                break;
            }
        }
        assert!(andando, "debería entrar andando");
    }

    /// **La cadena completa: salir de un curso cruzando un hito acaba con Mario de pie.**
    ///
    /// Celebración, menú, carta de Peach, y de vuelta al juego. Es la unión de las tres piezas
    /// y ninguna de ellas por separado la vería entera.
    #[test]
    fn salir_con_un_hito_acaba_leyendo_y_de_pie() {
        let (mut mario, surfaces) = en_salida();
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.num_stars = 8;
        mario.prev_num_stars_for_dialog = 7;

        hasta_cambiar_estado(&mut mario, &grid, 300);
        mario.save_option = menu::MenuOption::SaveAndContinue;

        // Hasta que se ponga a leer.
        let mut leyendo = false;
        for _ in 0..300 {
            mario.step(&grid);
            if mario.action == cutscene::exits::ACT_READING_AUTOMATIC_DIALOG {
                leyendo = true;
                break;
            }
        }
        assert!(leyendo, "debería ponerse a leer");

        // El jugador lee y cierra.
        for _ in 0..30 {
            mario.step(&grid);
        }
        assert_eq!(mario.dialog_id, 143, "la carta de las ocho estrellas");
        mario.dialog_id = crate::dialog::DIALOG_NONE;

        let mut de_pie = false;
        for _ in 0..60 {
            mario.step(&grid);
            if mario.action == actions::ACT_IDLE {
                de_pie = true;
                break;
            }
        }
        assert!(de_pie, "y acabar de pie, quedó en {:#010x}", mario.action);
        assert!(!mario.time_stop, "con el tiempo corriendo otra vez");
    }

    /// **Con la mitad alta puesta, el identificador es esa y no la baja.**
    ///
    /// Las dos mitades cambian de papel entre las dos ramas. Leerlo siempre igual abriría el
    /// diálogo equivocado justo en el caso que lleva variable.
    #[test]
    fn con_variable_el_identificador_es_la_mitad_alta() {
        let surfaces = [Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Sin mitad alta: el identificador es la baja y no hay número.
        let (mut simple, _) = leyendo(143);
        for _ in 0..9 {
            simple.step(&grid);
        }
        assert_eq!(simple.dialog_id, 143);
        assert_eq!(simple.dialog_var, 0);

        // Con mitad alta: el identificador es ella, y la baja es el número.
        let (mut con_var, _) = leyendo((17 << 16) | 42);
        for _ in 0..9 {
            con_var.step(&grid);
        }
        assert_eq!(con_var.dialog_id, 17, "el identificador es la mitad alta");
        assert_eq!(con_var.dialog_var, 42, "y la baja es el número que imprime");
    }

    /// **Abrir un cuadro es idempotente: con uno ya abierto no se pisa.**
    #[test]
    fn abrir_un_cuadro_no_pisa_el_que_haya() {
        let (mut mario, surfaces) = leyendo(143);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.dialog_id = 99;

        for _ in 0..9 {
            mario.step(&grid);
        }

        assert_eq!(mario.dialog_id, 99, "el que ya estaba se queda");
    }

    /// **Leer el mensaje de entrada al castillo desbloquea su música.**
    ///
    /// Es el único sitio de todo el juego que baja esa bandera; mientras esté puesta, el tema
    /// del interior del castillo queda suprimido.
    #[test]
    fn leer_el_mensaje_de_entrada_desbloquea_la_musica() {
        let (mut mario, surfaces) = leyendo(21);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.never_entered_castle = true;

        for _ in 0..30 {
            mario.step(&grid);
        }
        assert!(mario.never_entered_castle, "leyendo todavía sigue puesta");

        mario.dialog_id = crate::dialog::DIALOG_NONE;
        for _ in 0..60 {
            mario.step(&grid);
            if mario.action == actions::ACT_IDLE {
                break;
            }
        }

        assert!(!mario.never_entered_castle, "y al acabar de leer, se baja");
    }

    /// Mario apareciendo por una puerta, con la puerta que le corresponde.
    fn tras_una_puerta(arg: u32) -> (MarioState, objects::door::DoorState, [Surface; 1]) {
        let mut m = MarioState::new(Vec3f::ZERO);
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.set_action(spawn_ids::ACT_WARP_DOOR_SPAWN);
        m.action_arg = arg;
        // La puerta que Mario usa: los tres datos van juntos, así que el escenario tiene que
        // darlos los tres.
        m.used_door = Some(UsedDoor {
            x: 0.0,
            z: 0.0,
            yaw: 0,
            param: 0,
            action: 0,
        });
        (
            m,
            objects::door::DoorState::default(),
            [Surface::from_f32(
                Vec3f::new(-4000.0, 0.0, -4000.0),
                Vec3f::new(0.0, 0.0, 4000.0),
                Vec3f::new(4000.0, 0.0, -4000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano")],
        )
    }

    /// Un frame del par Mario-puerta, en el orden del runner.
    fn frame_con_puerta(
        mario: &mut MarioState,
        puerta: &mut objects::door::DoorState,
        grid: &SpatialCollisionGrid,
    ) {
        mario.step(grid);

        if let Some(bandera) = mario.requests.door_open.take() {
            puerta.interact_status |= bandera;
        }
        objects::door::door_step(puerta);

        // El espejo se refresca al final del frame. Ver `MarioState::used_obj_action`.
        if let Some(p) = mario.used_door.as_mut() {
            p.action = puerta.action;
        }
    }

    /// **Cruzar una puerta deja a Mario esperando exactamente cuarenta frames.**
    ///
    /// Es el número que la puerta desbloquea: sin objeto puerta esa espera no terminaba nunca.
    #[test]
    fn cruzar_una_puerta_espera_cuarenta_frames() {
        let (mut mario, mut puerta, surfaces) = tras_una_puerta(0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut frames = 0;
        while mario.action == spawn_ids::ACT_WARP_DOOR_SPAWN {
            frame_con_puerta(&mut mario, &mut puerta, &grid);
            frames += 1;
            assert!(frames <= 200, "debería salir de la puerta");
        }

        assert_eq!(frames, 41, "cuarenta de puerta más el que la pide");
        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    /// **El bit cero del argumento elige tirar o empujar, y eso cambia la acción de la puerta.**
    #[test]
    fn el_bit_cero_elige_tirar_o_empujar() {
        let surfaces = [Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Sin el bit: empujando.
        let (mut empuja, mut p1, _) = tras_una_puerta(0);
        frame_con_puerta(&mut empuja, &mut p1, &grid);
        assert_eq!(p1.action, 4, "empujar es la acción cuatro");

        // Con el bit: tirando.
        let (mut tira, mut p2, _) = tras_una_puerta(1);
        frame_con_puerta(&mut tira, &mut p2, &grid);
        assert_eq!(p2.action, 3, "tirar es la tres");
    }

    /// **Mario no puede salir en su primer frame.**
    ///
    /// La comprobación de salida está en el `else`, así que el frame que pide la apertura ni
    /// la evalúa. Sin ese detalle, Mario saldría de la puerta antes de que se moviera.
    #[test]
    fn mario_no_sale_en_su_primer_frame() {
        let (mut mario, mut puerta, surfaces) = tras_una_puerta(0);
        let grid = SpatialCollisionGrid::new(&surfaces);

        // La puerta está cerrada, que es la condición de salida...
        assert_eq!(puerta.action, objects::door::ACTION_CLOSED);

        frame_con_puerta(&mut mario, &mut puerta, &grid);

        // ...y aun así Mario sigue dentro de la escena.
        assert_eq!(mario.action, spawn_ids::ACT_WARP_DOOR_SPAWN);
        assert_eq!(mario.action_state, 1, "y ya marcó su primer frame");
    }

    /// **Cruzar la puerta principal la primera vez saca el mensaje de bienvenida.**
    #[test]
    fn la_primera_entrada_al_castillo_saca_el_mensaje() {
        let (mut mario, mut puerta, surfaces) = tras_una_puerta(0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.never_entered_castle = true;
        mario.in_castle = true;

        while mario.action == spawn_ids::ACT_WARP_DOOR_SPAWN {
            frame_con_puerta(&mut mario, &mut puerta, &grid);
        }

        assert_eq!(
            mario.action,
            cutscene::exits::ACT_READING_AUTOMATIC_DIALOG,
            "debería ponerse a leer"
        );
        assert_eq!(mario.action_arg, u32::from(CASTLE_ENTRY_DIALOG));
    }

    /// Habiendo entrado ya, la misma puerta lo deja de pie sin más.
    #[test]
    fn la_segunda_entrada_no_saca_nada() {
        let (mut mario, mut puerta, surfaces) = tras_una_puerta(0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.never_entered_castle = false;
        mario.in_castle = true;

        while mario.action == spawn_ids::ACT_WARP_DOOR_SPAWN {
            frame_con_puerta(&mut mario, &mut puerta, &grid);
        }

        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    /// **Mario se queda quieto en el suelo durante toda la espera.**
    ///
    /// La escena lo pega al suelo y le anula la velocidad todos los frames, incluso después
    /// del cambio de acción.
    #[test]
    fn mario_se_queda_quieto_durante_la_espera() {
        let (mut mario, mut puerta, surfaces) = tras_una_puerta(0);
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.pos = Vec3f::new(100.0, 500.0, -200.0);
        mario.forward_vel = 30.0;

        for _ in 0..20 {
            frame_con_puerta(&mut mario, &mut puerta, &grid);
            assert_eq!(mario.forward_vel, 0.0, "no debería moverse");
            assert_eq!(mario.vel.y, 0.0);
            assert_eq!(mario.pos.y, 0.0, "ni despegarse del suelo");
        }
        assert_eq!(mario.pos.x, 100.0, "ni desplazarse");
    }

    /// Mario cruzando una puerta plantada en el origen.
    fn cruzando(arg: u32) -> (MarioState, [Surface; 1]) {
        let mut m = MarioState::new(Vec3f::new(0.0, 0.0, -200.0));
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.used_door = Some(UsedDoor {
            x: 0.0,
            z: 0.0,
            yaw: 0,
            param: 0,
            action: 0,
        });
        m.set_action(if arg & objects::door_interact::arg::PULL != 0 {
            cutscene::door_ids::ACT_PULLING_DOOR
        } else {
            cutscene::door_ids::ACT_PUSHING_DOOR
        });
        m.action_arg = arg;
        (
            m,
            [Surface::from_f32(
                Vec3f::new(-4000.0, 0.0, -4000.0),
                Vec3f::new(0.0, 0.0, 4000.0),
                Vec3f::new(4000.0, 0.0, -4000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano")],
        )
    }

    /// **Cruzar una puerta ancla a Mario a la puerta y le suma la traslación raíz de la animación.**
    ///
    /// El rumbo y el origen horizontal se reescriben desde el objeto cada frame, y
    /// `update_mario_pos_for_anim` (`GEO-01`) desplaza a Mario desde un lado del umbral hasta el otro.
    #[test]
    fn cruzar_clava_a_mario_en_el_centro_de_la_puerta() {
        let (mut mario, surfaces) = cruzando(objects::door_interact::arg::PULL);
        let grid = SpatialCollisionGrid::new(&surfaces);

        mario.pos = Vec3f::new(500.0, 0.0, -900.0);
        mario.face_angle.0 = Angle(0x3000);

        mario.step(&grid);
        let (_, tr0) = mario.find_anim_flags_and_translation(0);

        assert_eq!(
            mario.pos.x,
            f32::from(tr0[0]),
            "anclado al origen + raíz anim"
        );
        assert_eq!(mario.pos.z, f32::from(tr0[2]));
        assert_eq!(
            mario.face_angle.0 .0, 0,
            "y le impone el rumbo de la puerta"
        );

        let x_inicial = mario.pos.x;
        let z_inicial = mario.pos.z;
        while mario.action == cutscene::door_ids::ACT_PULLING_DOOR {
            mario.step(&grid);
        }
        let avance = libm::sqrtf(
            (mario.pos.x - x_inicial) * (mario.pos.x - x_inicial)
                + (mario.pos.z - z_inicial) * (mario.pos.z - z_inicial),
        );
        assert!(
            avance > 150.0,
            "al terminar la animación Mario debe haber cruzado al otro lado de la puerta ({avance})"
        );
    }

    /// **El primer frame le pide a la puerta que se abra del todo.**
    ///
    /// Apertura entera, no la de media: la de media es la de aparecer al otro lado.
    #[test]
    fn cruzar_pide_apertura_entera() {
        let (mut mario, surfaces) = cruzando(objects::door_interact::arg::PULL);
        let grid = SpatialCollisionGrid::new(&surfaces);

        mario.step(&grid);

        assert_eq!(
            mario.requests.door_open,
            Some(objects::door::flags::OPEN_PULL)
        );

        // Y solo en el primero.
        mario.requests.door_open = None;
        mario.step(&grid);
        assert_eq!(mario.requests.door_open, None);
    }

    /// **Una puerta de aviso dispara el aviso en el frame diecisiete.**
    ///
    /// No al acabar la animación: con el bit de aviso puesto esa rama ni se evalúa.
    #[test]
    fn la_puerta_de_aviso_dispara_en_el_diecisiete() {
        let (mut mario, surfaces) =
            cruzando(objects::door_interact::arg::PULL + objects::door_interact::arg::WARP);
        let grid = SpatialCollisionGrid::new(&surfaces);

        for i in 0..DOOR_WARP_FRAME {
            mario.step(&grid);
            assert!(!mario.warp.is_pending(), "todavía no, va por el {i}");
        }

        mario.step(&grid);
        assert!(mario.warp.is_pending(), "y en el diecisiete, sí");
        assert_eq!(mario.warp.op, crate::level::warp::WarpOp::WarpDoor);
        assert_eq!(
            mario.warp.arg & objects::door_interact::arg::WARP,
            objects::door_interact::arg::WARP,
            "el argumento viaja entero con el aviso"
        );
    }

    /// **Una puerta normal termina al acabar la animación y no dispara nada.**
    #[test]
    fn una_puerta_normal_no_dispara_aviso() {
        let (mut mario, surfaces) = cruzando(objects::door_interact::arg::PULL);
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut frames = 0;
        while mario.action == cutscene::door_ids::ACT_PULLING_DOOR {
            mario.step(&grid);
            frames += 1;
            assert!(frames <= 300, "debería terminar");
        }

        assert_eq!(mario.action, actions::ACT_IDLE);
        assert!(!mario.warp.is_pending(), "sin aviso ninguno");
    }

    /// **Empujando una puerta normal, Mario acaba mirando al otro lado.**
    ///
    /// El bit de empujar da media vuelta también aquí, sin que haya aviso de por medio.
    #[test]
    fn empujando_mario_acaba_mirando_al_otro_lado() {
        let (mut mario, surfaces) = cruzando(objects::door_interact::arg::PUSH);
        let grid = SpatialCollisionGrid::new(&surfaces);

        while mario.action == cutscene::door_ids::ACT_PUSHING_DOOR {
            mario.step(&grid);
        }

        assert_eq!(
            mario.face_angle.0 .0, -0x8000_i32 as i16,
            "media vuelta respecto al rumbo de la puerta"
        );
    }

    /// Tirando, Mario conserva el rumbo de la puerta.
    #[test]
    fn tirando_mario_conserva_el_rumbo() {
        let (mut mario, surfaces) = cruzando(objects::door_interact::arg::PULL);
        let grid = SpatialCollisionGrid::new(&surfaces);

        while mario.action == cutscene::door_ids::ACT_PULLING_DOOR {
            mario.step(&grid);
        }

        assert_eq!(mario.face_angle.0 .0, 0);
    }

    /// **La cadena entera de una puerta de aviso: tocar, cruzar, avisar.**
    ///
    /// Une la interacción con la acción: el argumento que produce la comprobación geométrica
    /// es el que acaba viajando con el aviso.
    #[test]
    fn tocar_una_puerta_de_aviso_acaba_avisando() {
        use objects::door_interact::{self, DoorActions, DoorInfo, DoorOutcome};

        let puerta = DoorInfo {
            pos: (0.0, 0.0, 0.0),
            yaw: 0,
            param: 0,
            star_door: false,
            warp: true,
        };
        let acciones = DoorActions {
            pulling: cutscene::door_ids::ACT_PULLING_DOOR,
            pushing: cutscene::door_ids::ACT_PUSHING_DOOR,
            entering_star_door: cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            unlocking_star_door: cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR,
            unlocking_key_door: cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR,
        };

        // Mario llega andando desde -Z: está del lado hacia el que mira la puerta.
        let save = crate::save::SaveFile::new();
        let r = door_interact::interact_door(
            &puerta,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones,
        );

        let DoorOutcome::Enter { action, arg } = r else {
            panic!("debería cruzarla");
        };
        assert_eq!(action, cutscene::door_ids::ACT_PULLING_DOOR, "tirando");
        assert_eq!(arg, door_interact::arg::PULL + door_interact::arg::WARP);

        // Y esa acción con ese argumento acaba disparando el aviso.
        let surfaces = [Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut mario = MarioState::new(Vec3f::new(0.0, 0.0, -200.0));
        mario.floor_height = 0.0;
        mario.water_level = -11000.0;
        mario.used_door = Some(UsedDoor {
            x: 0.0,
            z: 0.0,
            yaw: 0,
            param: 0,
            action: 0,
        });
        mario.set_action(action);
        mario.action_arg = arg;

        for _ in 0..=DOOR_WARP_FRAME {
            mario.step(&grid);
        }

        assert!(mario.warp.is_pending(), "la cadena entera debería avisar");
    }

    /// Mario en una escena de puerta, con la puerta en el origen mirando a +Z.
    fn escena_de_puerta(accion: u32, arg: u32) -> (MarioState, [Surface; 1]) {
        let mut m = MarioState::new(Vec3f::new(0.0, 0.0, -400.0));
        m.floor_height = 0.0;
        m.water_level = -11000.0;
        m.used_door = Some(UsedDoor {
            x: 0.0,
            z: 0.0,
            yaw: 0,
            param: 0,
            action: 0,
        });
        m.set_action(accion);
        m.action_arg = arg;
        (
            m,
            [Surface::from_f32(
                Vec3f::new(-4000.0, 0.0, -4000.0),
                Vec3f::new(0.0, 0.0, 4000.0),
                Vec3f::new(4000.0, 0.0, -4000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano")],
        )
    }

    /// **Entrar por una puerta de estrella dura cuarenta y ocho frames.**
    ///
    /// El contador sube dentro de la condición del primer frame, así que todas las
    /// comparaciones ven el valor ya subido y la salida cae en el frame cuarenta y siete.
    #[test]
    fn entrar_por_una_puerta_de_estrella_dura_cuarenta_y_ocho() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);

        let mut frames = 0;
        while mario.action == cutscene::door_ids::ACT_ENTERING_STAR_DOOR {
            mario.step(&grid);
            frames += 1;
            assert!(frames <= 200, "debería terminar");
        }

        assert_eq!(frames, STAR_DOOR_TOTAL_FRAMES, "cuarenta y ocho");
        assert_eq!(mario.action, actions::ACT_IDLE);
    }

    /// **El acercamiento llega exacto a ciento cincuenta unidades de la puerta.**
    ///
    /// El paso se calcula una vez —un veinteavo de lo que falta— y se repite veinte veces. No
    /// se recalcula por el camino, y por eso cae justo.
    #[test]
    fn el_acercamiento_llega_exacto() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Los quince primeros solo mira; del quince al treinta y cuatro se acerca.
        for _ in 0..STAR_DOOR_WALK_END - 1 {
            mario.step(&grid);
        }

        let distancia = libm::sqrtf(mario.pos.x * mario.pos.x + mario.pos.z * mario.pos.z);
        assert!(
            (distancia - STAR_DOOR_APPROACH_DIST).abs() < 1.0,
            "debería quedarse a ciento cincuenta, quedó a {distancia}"
        );
    }

    /// **Viniendo del otro lado, Mario se planta al otro lado.**
    ///
    /// El arco es de treinta grados, o de ciento cincuenta con el bit de empujar. La
    /// diferencia se ve en el signo de la Z del punto al que se acerca.
    #[test]
    fn viniendo_del_otro_lado_se_planta_al_otro_lado() {
        let surfaces = [Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let (mut cerca, _) = escena_de_puerta(
            cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let (mut lejos, _) = escena_de_puerta(
            cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            objects::door_interact::arg::PUSH,
        );

        for _ in 0..STAR_DOOR_WALK_END - 1 {
            cerca.step(&grid);
            lejos.step(&grid);
        }

        assert!(cerca.pos.z > 0.0, "tirando se planta del lado +Z");
        assert!(lejos.pos.z < 0.0, "empujando, del otro");
    }

    /// **Abrir una puerta de estrella pasa por cuatro estados y acaba en el diálogo.**
    #[test]
    fn abrir_una_puerta_de_estrella_acaba_en_el_dialogo() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);
        if let Some(p) = mario.used_door.as_mut() {
            p.param = 8;
        }

        let mut vistos = [false; 4];
        let mut frames = 0;
        while mario.action == cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR {
            vistos[mario.action_state as usize] = true;
            mario.step(&grid);
            frames += 1;
            assert!(frames <= 400, "debería terminar");
        }

        assert!(vistos.iter().all(|v| *v), "debería pasar por los cuatro");
        assert_eq!(
            mario.action,
            cutscene::exits::ACT_READING_AUTOMATIC_DIALOG,
            "y acabar leyendo"
        );
        assert_eq!(mario.action_arg, u32::from(STAR_DOOR_DIALOG));
        assert_eq!(
            mario.requests.set_flags,
            objects::door_interact::save_flags::UNLOCKED_BITDW_DOOR,
            "y grabar la bandera de esa puerta"
        );
    }

    /// **Mario sostiene la estrella setenta y un frames.**
    ///
    /// La comparación es post-incremento contra setenta, así que el cambio cae en el
    /// siguiente. Uno de diferencia se ve.
    #[test]
    fn mario_sostiene_la_estrella_setenta_y_un_frames() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);

        // Llegar al estado de sostenerla.
        while mario.action_state != 2 {
            mario.step(&grid);
        }

        let mut frames = 0;
        while mario.action_state == 2 {
            mario.step(&grid);
            frames += 1;
            assert!(frames <= 200, "debería soltarla");
        }

        assert_eq!(frames, UNLOCK_STAR_HOLD_FRAMES + 1, "setenta y uno");
    }

    /// **La posición está anclada: la animación solo balancea a Mario alrededor del ancla.**
    #[test]
    fn abrir_una_puerta_de_estrella_no_desplaza_a_mario() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);
        mario.pos = Vec3f::new(123.0, 0.0, -456.0);
        mario.gfx_pos = mario.pos;

        for _ in 0..100 {
            mario.step(&grid);
            let (_, tr) = mario.find_anim_flags_and_translation(mario.face_angle.0 .0);
            assert_eq!(mario.pos.x, 123.0 + f32::from(tr[0]));
            assert_eq!(mario.pos.z, -456.0 + f32::from(tr[2]));
        }
    }

    /// **Abrir una puerta con llave la gasta.**
    ///
    /// No basta con marcar la puerta: la llave se consume. Sin esto, una llave abriría las dos.
    #[test]
    fn abrir_una_puerta_con_llave_la_gasta() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR,
            objects::door_interact::arg::PULL + objects::door_interact::arg::WARP,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);
        if let Some(p) = mario.used_door.as_mut() {
            p.param = 1;
        } // la de arriba

        let mut frames = 0;
        while mario.action == cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR {
            mario.step(&grid);
            frames += 1;
            assert!(frames <= 400, "debería terminar");
        }

        assert_eq!(
            mario.requests.set_flags,
            objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR
        );
        assert_eq!(
            mario.requests.clear_flags,
            objects::door_interact::save_flags::HAVE_KEY_2,
            "y gasta la llave dos"
        );

        // **Termina andando, no parado**: es lo que hace que entre solo.
        assert_eq!(mario.action, actions::ACT_WALKING);
    }

    /// La del sótano gasta la otra llave.
    #[test]
    fn la_del_sotano_gasta_la_otra_llave() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);
        if let Some(p) = mario.used_door.as_mut() {
            p.param = 2;
        }

        while mario.action == cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR {
            mario.step(&grid);
        }

        assert_eq!(
            mario.requests.set_flags,
            objects::door_interact::save_flags::UNLOCKED_BASEMENT_DOOR
        );
        assert_eq!(
            mario.requests.clear_flags,
            objects::door_interact::save_flags::HAVE_KEY_1
        );
    }

    /// **La colocación de la puerta con llave usa coseno para X y seno para Z, más la raíz de `UNLOCK_DOOR`.**
    #[test]
    fn la_puerta_con_llave_coloca_al_reves() {
        let (mut mario, surfaces) = escena_de_puerta(
            cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR,
            objects::door_interact::arg::PULL,
        );
        let grid = SpatialCollisionGrid::new(&surfaces);

        mario.step(&grid);
        let (_, tr) = mario.find_anim_flags_and_translation(mario.face_angle.0 .0);

        assert!(
            (mario.pos.x - (KEY_DOOR_STAND_DIST + f32::from(tr[0]))).abs() < 1.0,
            "con rumbo cero, el coseno manda en X: está en {}",
            mario.pos.x
        );
        assert!(
            (mario.pos.z - f32::from(tr[2])).abs() < 1.0,
            "y el seno + raíz deja la Z en {}",
            mario.pos.z
        );
    }

    /// **Tras aterrizar de la aparición, Mario no se queda congelado en `GENERAL_LAND`: pasa por
    /// puntillas (`START_TIPTOE`/`TIPTOE`), caminata (`WALKING`), carrera (`RUNNING`) con avance
    /// proporcional de fotogramas, y vuelve a `IDLE_HEAD_*` al detenerse.**
    #[test]
    fn despues_de_aterrizar_mario_anima_puntillas_caminar_correr_y_reposo() {
        let suelo = [
            Surface::new(
                [-4000, 0, -4000],
                [-4000, 0, 4000],
                [4000, 0, 4000],
                SurfaceType::DEFAULT,
            )
            .expect("tri 1"),
            Surface::new(
                [-4000, 0, -4000],
                [4000, 0, 4000],
                [4000, 0, -4000],
                SurfaceType::DEFAULT,
            )
            .expect("tri 2"),
        ];
        let grid = SpatialCollisionGrid::new(&suelo);

        let mut mario = MarioState::new(Vec3f::new(0.0, 120.0, 0.0));
        mario.set_action(spawn_ids::ACT_SPAWN_SPIN_AIRBORNE);
        let neutro = ControllerState::NEUTRAL;
        for _ in 0..40 {
            mario.update_inputs(&neutro, Angle::ZERO);
            mario.step(&grid);
        }
        assert_eq!(mario.action, actions::ACT_IDLE);
        assert!(
            matches!(
                mario.active_visual_anim().id,
                Some(
                    animation::ids::IDLE_HEAD_LEFT
                        | animation::ids::IDLE_HEAD_RIGHT
                        | animation::ids::IDLE_HEAD_CENTER
                )
            ),
            "en reposo tras aterrizar debe reproducir ciclo IDLE_HEAD_*, no quedarse en {:?}",
            mario.active_visual_anim().id
        );

        // 1. Stick suave (`stick_y = 22` -> `intended_mag ≈ 3.8 <= 8.0`): puntillas.
        let suave = ControllerState {
            stick_x: 0,
            stick_y: 22,
            ..ControllerState::NEUTRAL
        };
        let mut frames_puntillas = [0_i16; 10];
        for dst in &mut frames_puntillas {
            mario.update_inputs(&suave, Angle::ZERO);
            mario.step(&grid);
            *dst = mario.active_visual_anim().frame;
        }
        assert!(
            matches!(
                mario.active_visual_anim().id,
                Some(animation::ids::START_TIPTOE | animation::ids::TIPTOE)
            ),
            "a baja velocidad debe animar puntillas, no {:?}",
            mario.active_visual_anim().id
        );
        assert!(
            frames_puntillas[0] != frames_puntillas[9],
            "los fotogramas de puntillas deben avanzar: {frames_puntillas:?}"
        );

        // 2. Stick intermedio (`stick_y = 48` -> `intended_mag = 18.0 ∈ [8, 22]`): caminata.
        let medio = ControllerState {
            stick_x: 0,
            stick_y: 48,
            ..ControllerState::NEUTRAL
        };
        let mut frames_caminar = [0_i16; 15];
        for dst in &mut frames_caminar {
            mario.update_inputs(&medio, Angle::ZERO);
            mario.step(&grid);
            *dst = mario.active_visual_anim().frame;
        }
        assert_eq!(
            mario.active_visual_anim().id,
            Some(animation::ids::WALKING),
            "a velocidad media debe animar WALKING (0x48)"
        );
        assert!(
            frames_caminar.windows(2).any(|w| w[0] != w[1]),
            "los fotogramas de WALKING deben avanzar: {frames_caminar:?}"
        );

        // 3. Stick a fondo (`stick_y = 80` -> `forward_vel -> 32.0 > 22.0`): carrera + inclinación.
        let a_fondo = ControllerState {
            stick_x: 0,
            stick_y: 80,
            ..ControllerState::NEUTRAL
        };
        let mut frames_correr = [0_i16; 25];
        for dst in &mut frames_correr {
            mario.update_inputs(&a_fondo, Angle::ZERO);
            mario.step(&grid);
            *dst = mario.active_visual_anim().frame;
        }
        assert_eq!(
            mario.active_visual_anim().id,
            Some(animation::ids::RUNNING),
            "a velocidad máxima debe animar RUNNING (0x72)"
        );
        assert!(
            frames_correr.windows(2).any(|w| w[0] != w[1]),
            "los fotogramas de RUNNING deben avanzar con accel Q16.16: {frames_correr:?}"
        );

        // 4. Soltar el stick hasta detenerse: vuelve a `IDLE_HEAD_*`, sin marchar en el sitio.
        for _ in 0..45 {
            mario.update_inputs(&neutro, Angle::ZERO);
            mario.step(&grid);
        }
        assert!(
            matches!(
                mario.active_visual_anim().id,
                Some(
                    animation::ids::IDLE_HEAD_LEFT
                        | animation::ids::IDLE_HEAD_RIGHT
                        | animation::ids::IDLE_HEAD_CENTER
                )
            ),
            "al detenerse debe volver a IDLE_HEAD_*, no quedarse en {:?}",
            mario.active_visual_anim().id
        );
    }
}
