//! Reloj de animación: qué frame toca y cuándo termina.
//!
//! Reimplementación de `set_mario_animation`, `is_anim_at_end` y compañía (`game/mario.c`)
//! más `geo_update_animation_frame` (`engine/graph_node.c`). Ver ADR-002.
//!
//! # Esto NO dibuja nada
//!
//! Una animación de la referencia tiene dos mitades muy distintas:
//!
//! - **Metadatos**: banderas y frames de inicio, bucle y fin. Cinco enteros. Es lo único que
//!   mira la lógica del juego, y de lo que dependen media docena de transiciones de acción.
//! - **Datos de pose**: las tablas de ángulos por hueso y por frame. Miles de valores. Solo
//!   hacen falta para dibujar.
//!
//! Aquí vive solo lo primero. Es lo que permite que las acciones sepan cuándo terminan sin
//! arrastrar el peso de los datos de pose ni un sistema de render.
//!
//! # El frame empieza en menos uno
//!
//! Al fijar una animación, el frame se pone en `start_frame - 1`, no en `start_frame`. No es
//! un error de índice: el reloj avanza **antes** de que nadie lea el frame, así que el primer
//! valor que se ve es `start_frame`. Corregirlo a `start_frame` se saltaría el primer frame
//! de todas las animaciones del juego.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Banderas de una animación. Valores de `include/types.h:80-87`.
pub mod flags {
    /// No da la vuelta al llegar al final: se queda en el último frame.
    pub const NOLOOP: i16 = 1 << 0;
    /// Se reproduce hacia atrás.
    pub const BACKWARD: i16 = 1 << 1;
    /// **Congelada**: no avanza sola.
    ///
    /// La referencia la llama `ANIM_FLAG_2` sin más. Lo que hace es cortocircuitar el
    /// avance, así que la animación se queda en su frame de inicio hasta que alguien la
    /// mueva a mano.
    pub const FROZEN: i16 = 1 << 2;
    /// Aplica la traslación horizontal de la animación al movimiento.
    pub const HOR_TRANS: i16 = 1 << 3;
    /// Aplica la traslación vertical.
    pub const VERT_TRANS: i16 = 1 << 4;
}

/// Lo que la lógica del juego necesita saber de una animación.
///
/// Definido en `rm64-assets` porque es vocabulario de datos: la tabla se extrae de la
/// referencia y vive del lado de los assets, mientras que el reloj que la consume vive
/// aquí. Una sola definición, como con el `DrawList`.
pub use rm64_assets::anim::{anim_metadata, AnimMetadata, ANIM_METADATA_COUNT};

/// Catálogo completo de los 209 identificadores de animación de Mario (`0x00..=0xD0`),
/// verificados 1 a 1 contra `include/mario_animation_ids.h`.
pub mod ids {
    /// Agarrarse despacio a cornisa (`0x00`).
    pub const SLOW_LEDGE_GRAB: u16 = 0x00;
    /// Caerse de espaldas (`0x01`).
    pub const FALL_OVER_BACKWARDS: u16 = 0x01;
    /// Despedido hacia atrás por el aire (`0x02`).
    pub const BACKWARD_AIR_KB: u16 = 0x02;
    /// Muriendo de espaldas (`0x03`).
    pub const DYING_ON_BACK: u16 = 0x03;
    /// Mortal hacia atrás (`0x04`).
    pub const BACKFLIP: u16 = 0x04;
    /// Trepar por mástil/árbol (`0x05`).
    pub const CLIMB_UP_POLE: u16 = 0x05;
    /// Agarrar mástil corto (`0x06`).
    pub const GRAB_POLE_SHORT: u16 = 0x06;
    /// Balancearse al agarrar mástil, parte 1 (`0x07`).
    pub const GRAB_POLE_SWING_PART1: u16 = 0x07;
    /// Balancearse al agarrar mástil, parte 2 (`0x08`).
    pub const GRAB_POLE_SWING_PART2: u16 = 0x08;
    /// Haciendo el pino en la punta del mástil (`0x09`).
    pub const HANDSTAND_IDLE: u16 = 0x09;
    /// Salto desde el pino (`0x0A`).
    pub const HANDSTAND_JUMP: u16 = 0x0A;
    /// Subirse a hacer el pino (`0x0B`).
    pub const START_HANDSTAND: u16 = 0x0B;
    /// Bajar de hacer el pino (`0x0C`).
    pub const RETURN_FROM_HANDSTAND: u16 = 0x0C;
    /// Quieto agarrado al mástil (`0x0D`).
    pub const IDLE_ON_POLE: u16 = 0x0D;
    /// Postura en A (`0x0E`).
    pub const A_POSE: u16 = 0x0E;
    /// Derrapar por el suelo (`0x0F`).
    pub const SKID_ON_GROUND: u16 = 0x0F;
    /// Terminar de derrapar (`0x10`).
    pub const STOP_SKID: u16 = 0x10;
    /// Agacharse tras salto largo rápido (`0x11`).
    pub const CROUCH_FROM_FAST_LONGJUMP: u16 = 0x11;
    /// Agacharse tras salto largo lento (`0x12`).
    pub const CROUCH_FROM_SLOW_LONGJUMP: u16 = 0x12;
    /// Salto largo rápido (`0x13`).
    pub const FAST_LONGJUMP: u16 = 0x13;
    /// Salto largo lento (`0x14`).
    pub const SLOW_LONGJUMP: u16 = 0x14;
    /// Volando boca abajo (`0x15`).
    pub const AIRBORNE_ON_STOMACH: u16 = 0x15;
    /// Caminar con objeto ligero (`0x16`).
    pub const WALK_WITH_LIGHT_OBJ: u16 = 0x16;
    /// Correr con objeto ligero (`0x17`).
    pub const RUN_WITH_LIGHT_OBJ: u16 = 0x17;
    /// Caminar despacio con objeto ligero (`0x18`).
    pub const SLOW_WALK_WITH_LIGHT_OBJ: u16 = 0x18;
    /// Tiritar calentándose las manos (`0x19`).
    pub const SHIVERING_WARMING_HAND: u16 = 0x19;
    /// Dejar de tiritar (`0x1A`).
    pub const SHIVERING_RETURN_TO_IDLE: u16 = 0x1A;
    /// Tiritar de frío (`0x1B`).
    pub const SHIVERING: u16 = 0x1B;
    /// Bajar de una cornisa (`0x1C`).
    pub const CLIMB_DOWN_LEDGE: u16 = 0x1C;
    /// Saludar en los créditos (`0x1D`).
    pub const CREDITS_WAVING: u16 = 0x1D;
    /// Mirar arriba en créditos (`0x1E`).
    pub const CREDITS_LOOK_UP: u16 = 0x1E;
    /// Volver de mirar arriba en créditos (`0x1F`).
    pub const CREDITS_RETURN_FROM_LOOK_UP: u16 = 0x1F;
    /// Levantar la mano en créditos (`0x20`).
    pub const CREDITS_RAISE_HAND: u16 = 0x20;
    /// Bajar la mano en créditos (`0x21`).
    pub const CREDITS_LOWER_HAND: u16 = 0x21;
    /// Quitarse la gorra en créditos (`0x22`).
    pub const CREDITS_TAKE_OFF_CAP: u16 = 0x22;
    /// Empezar a caminar mirando arriba en créditos (`0x23`).
    pub const CREDITS_START_WALK_LOOK_UP: u16 = 0x23;
    /// Mirar atrás y correr hacia el Castillo (`0x24`).
    pub const CREDITS_LOOK_BACK_THEN_RUN: u16 = 0x24;
    /// Girar levantando el brazo ante la Estrella Gigante (`0x25`).
    pub const FINAL_BOWSER_RAISE_HAND_SPIN: u16 = 0x25;
    /// Despegue alado con la Estrella Gigante (`0x26`).
    pub const FINAL_BOWSER_WING_CAP_TAKE_OFF: u16 = 0x26;
    /// Signo de victoria final en créditos (`0x27`).
    pub const CREDITS_PEACE_SIGN: u16 = 0x27;
    /// Levantarse tras quemarse con lava (`0x28`).
    pub const STAND_UP_FROM_LAVA_BOOST: u16 = 0x28;
    /// Quemándose en el aire por lava/fuego (`0x29`).
    pub const FIRE_LAVA_BURN: u16 = 0x29;
    /// Vuelo con Gorra Alada (`0x2A`).
    pub const WING_CAP_FLY: u16 = 0x2A;
    /// Colgado de las patas del búho Hoot (`0x2B`).
    pub const HANG_ON_OWL: u16 = 0x2B;
    /// Aterrizar de bruces (`0x2C`).
    pub const LAND_ON_STOMACH: u16 = 0x2C;
    /// Despedido hacia adelante en el aire (`0x2D`).
    pub const AIR_FORWARD_KB: u16 = 0x2D;
    /// Muriendo boca abajo (`0x2E`).
    pub const DYING_ON_STOMACH: u16 = 0x2E;
    /// Asfixiándose por gas tóxico (`0x2F`).
    pub const SUFFOCATING: u16 = 0x2F;
    /// Tosiendo en gas tóxico (`0x30`).
    pub const COUGHING: u16 = 0x30;
    /// Lanzar y atrapar la llave de Bowser (`0x31`).
    pub const THROW_CATCH_KEY: u16 = 0x31;
    /// Desplomarse sin vida (`0x32`).
    pub const DYING_FALL_OVER: u16 = 0x32;
    /// Colgado quieto de una cornisa (`0x33`).
    pub const IDLE_ON_LEDGE: u16 = 0x33;
    /// Subir rápido una cornisa (`0x34`).
    pub const FAST_LEDGE_GRAB: u16 = 0x34;
    /// Colgado de rejilla del techo (`0x35`).
    pub const HANG_ON_CEILING: u16 = 0x35;
    /// Ponerse la gorra recuperada (`0x36`).
    pub const PUT_CAP_ON: u16 = 0x36;
    /// Quitarse la gorra y volver a ponérsela (`0x37`).
    pub const TAKE_CAP_OFF_THEN_ON: u16 = 0x37;
    /// Ponerse rápido la gorra (`0x38`).
    pub const QUICKLY_PUT_CAP_ON: u16 = 0x38;
    /// Cabeza clavada en nieve/arena (`0x39`).
    pub const HEAD_STUCK_IN_GROUND: u16 = 0x39;
    /// Impacto de salto bomba en el suelo (`0x3A`).
    pub const GROUND_POUND_LANDING: u16 = 0x3A;
    /// Salto bomba tras triple salto (`0x3B`).
    pub const TRIPLE_JUMP_GROUND_POUND: u16 = 0x3B;
    /// Giro inicial del salto bomba (`0x3C`).
    pub const START_GROUND_POUND: u16 = 0x3C;
    /// Caída vertical del salto bomba (`0x3D`).
    pub const GROUND_POUND: u16 = 0x3D;
    /// Trasero clavado en nieve/arena (`0x3E`).
    pub const BOTTOM_STUCK_IN_GROUND: u16 = 0x3E;
    /// Quieto sujetando objeto ligero (`0x3F`).
    pub const IDLE_WITH_LIGHT_OBJ: u16 = 0x3F;
    /// Aterrizaje de salto con objeto ligero (`0x40`).
    pub const JUMP_LAND_WITH_LIGHT_OBJ: u16 = 0x40;
    /// Salto con objeto ligero (`0x41`).
    pub const JUMP_WITH_LIGHT_OBJ: u16 = 0x41;
    /// Aterrizaje de caída con objeto ligero (`0x42`).
    pub const FALL_LAND_WITH_LIGHT_OBJ: u16 = 0x42;
    /// Caída con objeto ligero (`0x43`).
    pub const FALL_WITH_LIGHT_OBJ: u16 = 0x43;
    /// Caer de pendiente con objeto ligero (`0x44`).
    pub const FALL_FROM_SLIDING_WITH_LIGHT_OBJ: u16 = 0x44;
    /// Deslizarse sentado con objeto ligero (`0x45`).
    pub const SLIDING_ON_BOTTOM_WITH_LIGHT_OBJ: u16 = 0x45;
    /// Levantarse de deslizarse con objeto ligero (`0x46`).
    pub const STAND_UP_FROM_SLIDING_WITH_LIGHT_OBJ: u16 = 0x46;
    /// Surfeando sobre caparazón Koopa (`0x47`).
    pub const RIDING_SHELL: u16 = 0x47;
    /// Caminar (`0x48`).
    pub const WALKING: u16 = 0x48;
    /// Voltereta frontal (`0x49`).
    pub const FORWARD_FLIP: u16 = 0x49;
    /// Salto sobre caparazón Koopa (`0x4A`).
    pub const JUMP_RIDING_SHELL: u16 = 0x4A;
    /// Aterrizar de un salto doble (`0x4B`).
    pub const LAND_FROM_DOUBLE_JUMP: u16 = 0x4B;
    /// Bajada del salto doble (`0x4C`).
    pub const DOUBLE_JUMP_FALL: u16 = 0x4C;
    /// Salto simple (`0x4D`).
    pub const SINGLE_JUMP: u16 = 0x4D;
    /// Aterrizar de un salto simple (`0x4E`).
    pub const LAND_FROM_SINGLE_JUMP: u16 = 0x4E;
    /// Patada en el aire (`0x4F`).
    pub const AIR_KICK: u16 = 0x4F;
    /// Subida del salto doble (`0x50`).
    pub const DOUBLE_JUMP_RISE: u16 = 0x50;
    /// Inicio de giro frontal (`0x51`).
    pub const START_FORWARD_SPINNING: u16 = 0x51;
    /// Lanzar objeto ligero (`0x52`).
    pub const THROW_LIGHT_OBJECT: u16 = 0x52;
    /// Caer tras patada deslizante (`0x53`).
    pub const FALL_FROM_SLIDE_KICK: u16 = 0x53;
    /// Flexionar rodillas sobre caparazón (`0x54`).
    pub const BEND_KNESS_RIDING_SHELL: u16 = 0x54;
    /// Piernas clavadas en nieve/arena (`0x55`).
    pub const LEGS_STUCK_IN_GROUND: u16 = 0x55;
    /// Caída genérica (`0x56`).
    pub const GENERAL_FALL: u16 = 0x56;
    /// Aterrizaje genérico (`0x57`).
    pub const GENERAL_LAND: u16 = 0x57;
    /// Agarrado por Chuckya / Rey Bob-omb (`0x58`).
    pub const BEING_GRABBED: u16 = 0x58;
    /// Levantar objeto pesado (`0x59`).
    pub const GRAB_HEAVY_OBJECT: u16 = 0x59;
    /// Levantarse despacio tras plancha (`0x5A`).
    pub const SLOW_LAND_FROM_DIVE: u16 = 0x5A;
    /// Disparado desde cañón (`0x5B`).
    pub const FLY_FROM_CANNON: u16 = 0x5B;
    /// Desplazarse a la derecha colgado de rejilla (`0x5C`).
    pub const MOVE_ON_WIRE_NET_RIGHT: u16 = 0x5C;
    /// Desplazarse a la izquierda colgado de rejilla (`0x5D`).
    pub const MOVE_ON_WIRE_NET_LEFT: u16 = 0x5D;
    /// Buscarse la gorra que falta (`0x5E`).
    pub const MISSING_CAP: u16 = 0x5E;
    /// Cruzar una puerta tirando de ella (`0x5F`).
    pub const PULL_DOOR_WALK_IN: u16 = 0x5F;
    /// Cruzar una puerta empujándola (`0x60`).
    pub const PUSH_DOOR_WALK_IN: u16 = 0x60;
    /// Abrir una puerta con llave (`0x61`).
    pub const UNLOCK_DOOR: u16 = 0x61;
    /// Inicio de gesto al bolsillo (`0x62`).
    pub const START_REACH_POCKET: u16 = 0x62;
    /// Mano en el bolsillo (`0x63`).
    pub const REACH_POCKET: u16 = 0x63;
    /// Sacar mano del bolsillo (`0x64`).
    pub const STOP_REACH_POCKET: u16 = 0x64;
    /// Lanzar en el suelo (`0x65`).
    pub const GROUND_THROW: u16 = 0x65;
    /// Patada en el suelo (`0x66`).
    pub const GROUND_KICK: u16 = 0x66;
    /// Primer puñetazo (`0x67`).
    pub const FIRST_PUNCH: u16 = 0x67;
    /// Segundo puñetazo (`0x68`).
    pub const SECOND_PUNCH: u16 = 0x68;
    /// Primer puñetazo rápido (`0x69`).
    pub const FIRST_PUNCH_FAST: u16 = 0x69;
    /// Segundo puñetazo rápido (`0x6A`).
    pub const SECOND_PUNCH_FAST: u16 = 0x6A;
    /// Recoger objeto ligero (`0x6B`).
    pub const PICK_UP_LIGHT_OBJ: u16 = 0x6B;
    /// Empujando pared (`0x6C`).
    pub const PUSHING: u16 = 0x6C;
    /// Montarse al caparazón Koopa (`0x6D`).
    pub const START_RIDING_SHELL: u16 = 0x6D;
    /// Soltar objeto ligero en el suelo (`0x6E`).
    pub const PLACE_LIGHT_OBJ: u16 = 0x6E;
    /// Girando hacia adelante (`0x6F`).
    pub const FORWARD_SPINNING: u16 = 0x6F;
    /// Girando hacia atrás (`0x70`).
    pub const BACKWARD_SPINNING: u16 = 0x70;
    /// Patada giratoria *breakdance* agachado (`0x71`).
    pub const BREAKDANCE: u16 = 0x71;
    /// Correr a máxima velocidad (`0x72`).
    pub const RUNNING: u16 = 0x72;
    /// Variante duplicada de correr (`0x73`).
    pub const RUNNING_UNUSED: u16 = 0x73;
    /// Retroceso flojo hacia atrás (`0x74`).
    pub const SOFT_BACK_KB: u16 = 0x74;
    /// Retroceso flojo hacia adelante (`0x75`).
    pub const SOFT_FRONT_KB: u16 = 0x75;
    /// Tragado por arenas movedizas (`0x76`).
    pub const DYING_IN_QUICKSAND: u16 = 0x76;
    /// Quieto en arenas movedizas (`0x77`).
    pub const IDLE_IN_QUICKSAND: u16 = 0x77;
    /// Avanzando en arenas movedizas (`0x78`).
    pub const MOVE_IN_QUICKSAND: u16 = 0x78;
    /// Electrocutado (`0x79`).
    pub const ELECTROCUTION: u16 = 0x79;
    /// Sacudido por descarga eléctrica (`0x7A`).
    pub const SHOCKED: u16 = 0x7A;
    /// Retroceso hacia atrás (`0x7B`).
    pub const BACKWARD_KB: u16 = 0x7B;
    /// Retroceso hacia adelante (`0x7C`).
    pub const FORWARD_KB: u16 = 0x7C;
    /// Quieto con objeto pesado (`0x7D`).
    pub const IDLE_HEAVY_OBJ: u16 = 0x7D;
    /// Pegado de espaldas a pared (`0x7E`).
    pub const STAND_AGAINST_WALL: u16 = 0x7E;
    /// Paso lateral a la izquierda pegado a pared (`0x7F`).
    pub const SIDESTEP_LEFT: u16 = 0x7F;
    /// Paso lateral a la derecha pegado a pared (`0x80`).
    pub const SIDESTEP_RIGHT: u16 = 0x80;
    /// Cabecear de sueño de pie (`0x81`).
    pub const START_SLEEP_IDLE: u16 = 0x81;
    /// Rascarse antes de dormir (`0x82`).
    pub const START_SLEEP_SCRATCH: u16 = 0x82;
    /// Bostezar (`0x83`).
    pub const START_SLEEP_YAWN: u16 = 0x83;
    /// Sentarse a dormir (`0x84`).
    pub const START_SLEEP_SITTING: u16 = 0x84;
    /// Durmiendo sentado (`0x85`).
    pub const SLEEP_IDLE: u16 = 0x85;
    /// Tumbarse a dormir (`0x86`).
    pub const SLEEP_START_LYING: u16 = 0x86;
    /// Durmiendo tumbado soñando con pasta (`0x87`).
    pub const SLEEP_LYING: u16 = 0x87;
    /// Zambullida (`0x88`).
    pub const DIVE: u16 = 0x88;
    /// Deslizarse boca abajo tras zambullirse (`0x89`).
    pub const SLIDE_DIVE: u16 = 0x89;
    /// Rebote contra el suelo (`0x8A`).
    pub const GROUND_BONK: u16 = 0x8A;
    /// Frenar deslizamiento con objeto ligero (`0x8B`).
    pub const STOP_SLIDE_LIGHT_OBJ: u16 = 0x8B;
    /// Patada deslizante (`0x8C`).
    pub const SLIDE_KICK: u16 = 0x8C;
    /// Incorporarse tras patada deslizante (`0x8D`).
    pub const CROUCH_FROM_SLIDE_KICK: u16 = 0x8D;
    /// Postura quieta deslizándose (`0x8E`).
    pub const SLIDE_MOTIONLESS: u16 = 0x8E;
    /// Levantarse al terminar de deslizarse (`0x8F`).
    pub const STOP_SLIDE: u16 = 0x8F;
    /// Caer al vacío desde tobogán (`0x90`).
    pub const FALL_FROM_SLIDE: u16 = 0x90;
    /// Deslizarse sentado (`0x91`).
    pub const SLIDE: u16 = 0x91;
    /// Caminar de puntillas (`0x92`).
    pub const TIPTOE: u16 = 0x92;
    /// Aterrizaje girando en helicóptero (`0x93`).
    pub const TWIRL_LAND: u16 = 0x93;
    /// Descenso girando en helicóptero (`0x94`).
    pub const TWIRL: u16 = 0x94;
    /// Inicio de giro en helicóptero (`0x95`).
    pub const START_TWIRL: u16 = 0x95;
    /// Levantarse de estar agachado (`0x96`).
    pub const STOP_CROUCHING: u16 = 0x96;
    /// Empezar a agacharse (`0x97`).
    pub const START_CROUCHING: u16 = 0x97;
    /// Agachado (`0x98`).
    pub const CROUCHING: u16 = 0x98;
    /// Gateando (`0x99`).
    pub const CRAWLING: u16 = 0x99;
    /// Dejar de gatear (`0x9A`).
    pub const STOP_CRAWLING: u16 = 0x9A;
    /// Empezar a gatear (`0x9B`).
    pub const START_CRAWLING: u16 = 0x9B;
    /// Invocar la estrella que abre una puerta (`0x9C`).
    pub const SUMMON_STAR: u16 = 0x9C;
    /// Devolver la estrella a la puerta (`0x9D`).
    pub const RETURN_STAR_APPROACH_DOOR: u16 = 0x9D;
    /// Golpe hacia atrás bajo el agua (`0x9E`).
    pub const BACKWARDS_WATER_KB: u16 = 0x9E;
    /// Brazada con objeto, parte 1 (`0x9F`).
    pub const SWIM_WITH_OBJ_PART1: u16 = 0x9F;
    /// Brazada con objeto, parte 2 (`0xA0`).
    pub const SWIM_WITH_OBJ_PART2: u16 = 0xA0;
    /// Pataleo bajo el agua con objeto (`0xA1`).
    pub const FLUTTERKICK_WITH_OBJ: u16 = 0xA1;
    /// Fin de brazada con objeto (`0xA2`).
    pub const WATER_ACTION_END_WITH_OBJ: u16 = 0xA2;
    /// Terminar de agarrar objeto bajo el agua (`0xA3`).
    pub const STOP_GRAB_OBJ_WATER: u16 = 0xA3;
    /// Flotar quieto con objeto (`0xA4`).
    pub const WATER_IDLE_WITH_OBJ: u16 = 0xA4;
    /// Ahogándose, parte 1 (`0xA5`).
    pub const DROWNING_PART1: u16 = 0xA5;
    /// Ahogándose, parte 2 (`0xA6`).
    pub const DROWNING_PART2: u16 = 0xA6;
    /// Muerte bajo el agua (`0xA7`).
    pub const WATER_DYING: u16 = 0xA7;
    /// Golpe hacia adelante bajo el agua (`0xA8`).
    pub const WATER_FORWARD_KB: u16 = 0xA8;
    /// Caer fuera de caja de agua suspendida (`0xA9`).
    pub const FALL_FROM_WATER: u16 = 0xA9;
    /// Brazada de natación, parte 1 (`0xAA`).
    pub const SWIM_PART1: u16 = 0xAA;
    /// Brazada de natación, parte 2 (`0xAB`).
    pub const SWIM_PART2: u16 = 0xAB;
    /// Pataleo rápido bajo el agua (`0xAC`).
    pub const FLUTTERKICK: u16 = 0xAC;
    /// Recuperación de brazada bajo el agua (`0xAD`).
    pub const WATER_ACTION_END: u16 = 0xAD;
    /// Agarrar objeto bajo el agua (`0xAE`).
    pub const WATER_PICK_UP_OBJ: u16 = 0xAE;
    /// Agarrar objeto bajo el agua, fase 2 (`0xAF`).
    pub const WATER_GRAB_OBJ_PART2: u16 = 0xAF;
    /// Agarrar objeto bajo el agua, fase 1 (`0xB0`).
    pub const WATER_GRAB_OBJ_PART1: u16 = 0xB0;
    /// Soltar/lanzar objeto bajo el agua (`0xB1`).
    pub const WATER_THROW_OBJ: u16 = 0xB1;
    /// Flotar quieto en el agua (`0xB2`).
    pub const WATER_IDLE: u16 = 0xB2;
    /// Celebración de estrella bajo el agua (`0xB3`).
    pub const WATER_STAR_DANCE: u16 = 0xB3;
    /// Fin de celebración de estrella bajo el agua (`0xB4`).
    pub const RETURN_FROM_WATER_STAR_DANCE: u16 = 0xB4;
    /// Agarrar la cola de Bowser (`0xB5`).
    pub const GRAB_BOWSER: u16 = 0xB5;
    /// Girar a Bowser por la cola (`0xB6`).
    pub const SWINGING_BOWSER: u16 = 0xB6;
    /// Lanzar a Bowser (`0xB7`).
    pub const RELEASE_BOWSER: u16 = 0xB7;
    /// Sujetar la cola de Bowser (`0xB8`).
    pub const HOLDING_BOWSER: u16 = 0xB8;
    /// Lanzar objeto pesado (`0xB9`).
    pub const HEAVY_THROW: u16 = 0xB9;
    /// Caminar jadeando con poca vida (`0xBA`).
    pub const WALK_PANTING: u16 = 0xBA;
    /// Caminar cargando objeto pesado (`0xBB`).
    pub const WALK_WITH_HEAVY_OBJ: u16 = 0xBB;
    /// Darse la vuelta, primera parte (`0xBC`).
    pub const TURNING_PART1: u16 = 0xBC;
    /// Darse la vuelta, segunda parte (`0xBD`).
    pub const TURNING_PART2: u16 = 0xBD;
    /// Aterrizar de salto lateral (`0xBE`).
    pub const SLIDEFLIP_LAND: u16 = 0xBE;
    /// Voltereta lateral (`0xBF`).
    pub const SLIDEFLIP: u16 = 0xBF;
    /// Aterrizar de salto triple (`0xC0`).
    pub const TRIPLE_JUMP_LAND: u16 = 0xC0;
    /// Salto triple (`0xC1`).
    pub const TRIPLE_JUMP: u16 = 0xC1;
    /// Vista en primera persona (`0xC2`).
    pub const FIRST_PERSON: u16 = 0xC2;
    /// Reposo mirando a la izquierda (`0xC3`).
    pub const IDLE_HEAD_LEFT: u16 = 0xC3;
    /// Reposo mirando a la derecha (`0xC4`).
    pub const IDLE_HEAD_RIGHT: u16 = 0xC4;
    /// Reposo mirando al centro (`0xC5`).
    pub const IDLE_HEAD_CENTER: u16 = 0xC5;
    /// Giro haciendo el pino a la izquierda (`0xC6`).
    pub const HANDSTAND_LEFT: u16 = 0xC6;
    /// Giro haciendo el pino a la derecha (`0xC7`).
    pub const HANDSTAND_RIGHT: u16 = 0xC7;
    /// Despertarse sentado (`0xC8`).
    pub const WAKE_FROM_SLEEP: u16 = 0xC8;
    /// Despertarse tumbado (`0xC9`).
    pub const WAKE_FROM_LYING: u16 = 0xC9;
    /// Empezar a caminar de puntillas (`0xCA`).
    pub const START_TIPTOE: u16 = 0xCA;
    /// Salto desde mástil o rebote en pared (`0xCB`).
    pub const SLIDEJUMP: u16 = 0xCB;
    /// Contacto con pared antes de wall-kick (`0xCC`).
    pub const START_WALLKICK: u16 = 0xCC;
    /// Baile de victoria al recoger estrella (`0xCD`).
    pub const STAR_DANCE: u16 = 0xCD;
    /// Incorporarse tras baile de estrella (`0xCE`).
    pub const RETURN_FROM_STAR_DANCE: u16 = 0xCE;
    /// Pirueta aérea con giro frontal (`0xCF`).
    pub const FORWARD_SPINNING_FLIP: u16 = 0xCF;
    /// Despegue de vuelo desde triple salto (`0xD0`).
    pub const TRIPLE_JUMP_FLY: u16 = 0xD0;
}

/// Si la animación está congelada.
#[must_use]
const fn is_frozen(m: &AnimMetadata) -> bool {
    m.flags & flags::FROZEN != 0
}

/// Si se reproduce hacia atrás.
#[must_use]
const fn is_backward(m: &AnimMetadata) -> bool {
    m.flags & flags::BACKWARD != 0
}

/// Si se queda clavada al terminar en vez de repetir.
#[must_use]
const fn no_loop(m: &AnimMetadata) -> bool {
    m.flags & flags::NOLOOP != 0
}

/// Parte entera de un valor en coma fija 16.16.
#[must_use]
const fn high_s16(v: i32) -> i16 {
    (v >> 16) as i16
}

/// Sustituye la parte entera de un valor en coma fija 16.16, conservando la fraccionaria.
#[must_use]
const fn with_high_s16(v: i32, hi: i16) -> i32 {
    ((hi as i32) << 16) | (v & 0xFFFF)
}

/// Estado del reloj de animación.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AnimState {
    /// Identificador de la animación actual, si hay alguna.
    pub id: Option<u16>,
    /// Metadatos de la animación actual.
    pub meta: AnimMetadata,
    /// Frame actual.
    pub frame: i16,
    /// Frame en coma fija 16.16, para las animaciones que van a velocidad variable.
    pub accel_assist: i32,
    /// Velocidad en coma fija 16.16. Cero significa un frame por frame de juego.
    pub accel: i32,
    /// Si el reloj ya avanzó en este frame de juego.
    ///
    /// La referencia lo resuelve comparando un sello de tiempo contra el contador del área,
    /// porque **dos sitios distintos piden el avance en el mismo frame** —la lógica de Mario
    /// y el render— y sin la guarda la animación iría al doble de velocidad.
    pub advanced_this_frame: bool,
}

impl AnimState {
    /// Fija la animación. Devuelve el frame actual.
    ///
    /// Equivalente a `set_mario_animation`.
    ///
    /// **Si ya era la animación en curso no reinicia nada.** Por eso las acciones pueden
    /// llamarla cada frame sin cortar el movimiento — y por eso cambiar de animación y
    /// volver sí lo reinicia.
    pub fn set(&mut self, id: u16, meta: AnimMetadata) -> i16 {
        if self.id != Some(id) {
            self.id = Some(id);
            self.meta = meta;
            self.accel = 0;

            self.frame = if is_frozen(&meta) {
                meta.start_frame
            } else if is_backward(&meta) {
                // Hacia atrás empieza uno por encima, porque el avance resta.
                meta.start_frame + 1
            } else {
                // Uno por debajo: el avance suma antes de que nadie lea el frame.
                meta.start_frame - 1
            };
            self.accel_assist = (self.frame as i32) << 16;
        }

        self.frame
    }

    /// Fija la animación a una velocidad distinta de uno. Devuelve el frame actual.
    ///
    /// Equivalente a `set_mario_anim_with_accel`. La velocidad va en coma fija 16.16, así
    /// que `0x10000` es la velocidad normal.
    ///
    /// **La velocidad se guarda aunque la animación no cambie.** Es lo que permite acelerar
    /// la animación de caminar según la velocidad de Mario sin reiniciarla cada frame.
    pub fn set_with_accel(&mut self, id: u16, meta: AnimMetadata, accel: i32) -> i16 {
        if self.id != Some(id) {
            self.id = Some(id);
            self.meta = meta;

            let base = (meta.start_frame as i32) << 16;
            self.accel_assist = if is_frozen(&meta) {
                base
            } else if is_backward(&meta) {
                base + accel
            } else {
                base - accel
            };
            self.frame = high_s16(self.accel_assist);
        }

        self.accel = accel;
        self.frame
    }

    /// Coloca el reloj para que el siguiente avance deje la animación en `frame`.
    ///
    /// Equivalente a `set_anim_to_frame`. Nótese que **no** pone el frame pedido: pone el
    /// anterior, porque el avance viene después.
    pub fn set_to_frame(&mut self, frame: i16) {
        if self.accel != 0 {
            let base = (frame as i32) << 16;
            self.accel_assist = if is_backward(&self.meta) {
                base + self.accel
            } else {
                base - self.accel
            };
        } else if is_backward(&self.meta) {
            self.frame = frame + 1;
        } else {
            self.frame = frame - 1;
        }
    }

    /// Avanza el reloj un frame de juego.
    ///
    /// Equivalente a `geo_update_animation_frame`.
    ///
    /// No hace nada si ya se avanzó en este frame o si la animación está congelada. Al
    /// llegar al final, una animación normal vuelve a su inicio de bucle y una marcada sin
    /// bucle se queda clavada en el último frame.
    pub fn advance(&mut self) {
        if self.advanced_this_frame || is_frozen(&self.meta) {
            return;
        }
        self.advanced_this_frame = true;

        let mut result = if is_backward(&self.meta) {
            if self.accel != 0 {
                self.accel_assist - self.accel
            } else {
                (self.frame as i32 - 1) << 16
            }
        } else if self.accel != 0 {
            self.accel_assist + self.accel
        } else {
            (self.frame as i32 + 1) << 16
        };

        if is_backward(&self.meta) {
            if high_s16(result) < self.meta.loop_start {
                let destino = if no_loop(&self.meta) {
                    self.meta.loop_start
                } else {
                    self.meta.loop_end - 1
                };
                result = with_high_s16(result, destino);
            }
        } else if high_s16(result) >= self.meta.loop_end {
            let destino = if no_loop(&self.meta) {
                self.meta.loop_end - 1
            } else {
                self.meta.loop_start
            };
            result = with_high_s16(result, destino);
        }

        self.accel_assist = result;
        self.frame = high_s16(result);
    }

    /// Abre el reloj para que pueda volver a avanzar. Se llama una vez por frame de juego.
    pub fn begin_frame(&mut self) {
        self.advanced_this_frame = false;
    }

    /// Si la animación está en su último frame.
    ///
    /// Equivalente a `is_anim_at_end`. La comparación es `frame + 1 == loop_end`, es decir,
    /// **el último frame válido**, no uno pasado el final.
    #[must_use]
    pub const fn is_at_end(&self) -> bool {
        self.frame + 1 == self.meta.loop_end
    }

    /// Si a la animación le quedan dos frames o menos.
    ///
    /// Equivalente a `is_anim_past_end`. Se adelanta a [`AnimState::is_at_end`] en dos
    /// frames, y las dos se usan en sitios distintos: no son intercambiables.
    #[must_use]
    pub const fn is_past_end(&self) -> bool {
        self.frame >= self.meta.loop_end - 2
    }

    /// Si la animación acaba de pasar por un frame concreto.
    ///
    /// Equivalente a `is_anim_past_frame`. Con velocidad variable un frame puede saltarse,
    /// así que la comprobación mira si el frame pedido cae **dentro del salto** que se acaba
    /// de dar, no si coincide exactamente.
    #[must_use]
    pub fn is_past_frame(&self, frame: i16) -> bool {
        let objetivo = (frame as i32) << 16;

        if self.accel != 0 {
            if is_backward(&self.meta) {
                self.accel_assist > objetivo && objetivo >= self.accel_assist - self.accel
            } else {
                self.accel_assist < objetivo && objetivo <= self.accel_assist + self.accel
            }
        } else if is_backward(&self.meta) {
            self.frame == frame + 1
        } else {
            self.frame + 1 == frame
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Animación normal de `n` frames.
    fn anim(n: i16) -> AnimMetadata {
        AnimMetadata {
            flags: 0,
            y_trans_divisor: 0,
            start_frame: 0,
            loop_start: 0,
            loop_end: n,
        }
    }

    /// **Fijar una animación la deja en menos uno, no en cero.**
    ///
    /// El reloj avanza antes de que nadie lea el frame, así que el primer valor visible es
    /// el de inicio. Ponerla directamente en el frame de inicio se saltaría el primero de
    /// todas las animaciones del juego.
    #[test]
    fn la_animacion_empieza_un_frame_antes() {
        let mut a = AnimState::default();
        assert_eq!(a.set(0, anim(10)), -1);

        a.advance();
        assert_eq!(a.frame, 0, "el primer frame visible es el de inicio");
    }

    /// Volver a fijar la misma animación no la reinicia.
    ///
    /// Es lo que permite a las acciones llamarla cada frame sin cortar el movimiento.
    #[test]
    fn refijar_la_misma_animacion_no_la_reinicia() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        for _ in 0..3 {
            a.begin_frame();
            a.advance();
        }
        assert_eq!(a.frame, 2);

        a.set(0, anim(10));
        assert_eq!(a.frame, 2, "no debería haberse reiniciado");

        // Pero cambiar a otra sí.
        a.set(1, anim(10));
        assert_eq!(a.frame, -1);
    }

    /// **El reloj avanza una sola vez por frame de juego.**
    ///
    /// Dos sitios distintos piden el avance —la lógica y el render— y sin la guarda la
    /// animación iría al doble de velocidad.
    #[test]
    fn el_reloj_avanza_una_sola_vez_por_frame() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        a.begin_frame();
        a.advance();
        a.advance();
        a.advance();

        assert_eq!(a.frame, 0, "tres llamadas, un solo avance");

        a.begin_frame();
        a.advance();
        assert_eq!(a.frame, 1);
    }

    /// Una animación normal vuelve al principio del bucle.
    #[test]
    fn una_animacion_normal_vuelve_al_principio() {
        let mut a = AnimState::default();
        a.set(0, anim(3));

        let mut vistos = [0i16; 7];
        for v in &mut vistos {
            a.begin_frame();
            a.advance();
            *v = a.frame;
        }

        assert_eq!(vistos, [0, 1, 2, 0, 1, 2, 0]);
    }

    /// **Una animación sin bucle se queda clavada en el último frame.**
    #[test]
    fn una_animacion_sin_bucle_se_queda_en_el_ultimo() {
        let mut meta = anim(3);
        meta.flags |= flags::NOLOOP;

        let mut a = AnimState::default();
        a.set(0, meta);

        for _ in 0..10 {
            a.begin_frame();
            a.advance();
        }

        assert_eq!(a.frame, 2, "debería quedarse en el último frame");
        assert!(a.is_at_end());
    }

    /// **Una animación congelada no avanza sola.**
    #[test]
    fn una_animacion_congelada_no_avanza() {
        let mut meta = anim(10);
        meta.flags |= flags::FROZEN;
        meta.start_frame = 4;

        let mut a = AnimState::default();
        assert_eq!(a.set(0, meta), 4, "y empieza en su frame, no uno antes");

        for _ in 0..5 {
            a.begin_frame();
            a.advance();
        }
        assert_eq!(a.frame, 4);
    }

    /// Hacia atrás cuenta al revés y vuelve al final.
    #[test]
    fn hacia_atras_cuenta_al_reves() {
        let mut meta = anim(4);
        meta.flags |= flags::BACKWARD;
        meta.start_frame = 3;

        let mut a = AnimState::default();
        assert_eq!(a.set(0, meta), 4, "empieza uno por encima");

        let mut vistos = [0i16; 6];
        for v in &mut vistos {
            a.begin_frame();
            a.advance();
            *v = a.frame;
        }

        assert_eq!(vistos, [3, 2, 1, 0, 3, 2]);
    }

    /// **Estar al final y estar por terminar no son lo mismo.**
    ///
    /// La segunda se adelanta dos frames a la primera, y las dos se usan en sitios
    /// distintos.
    #[test]
    fn estar_al_final_y_estar_por_terminar_no_coinciden() {
        let mut a = AnimState::default();
        a.set(0, anim(5));

        let mut al_final = [false; 5];
        let mut por_terminar = [false; 5];
        for i in 0..5 {
            a.begin_frame();
            a.advance();
            al_final[i] = a.is_at_end();
            por_terminar[i] = a.is_past_end();
        }

        // Frames 0..4; el final es el 4.
        assert_eq!(al_final, [false, false, false, false, true]);
        assert_eq!(
            por_terminar,
            [false, false, false, true, true],
            "por terminar se adelanta"
        );
    }

    /// A velocidad normal, pasar por un frame es coincidir con el siguiente.
    #[test]
    fn pasar_por_un_frame_a_velocidad_normal() {
        let mut a = AnimState::default();
        a.set(0, anim(10));

        a.begin_frame();
        a.advance(); // frame 0
        assert!(a.is_past_frame(1), "está a punto de pasar al 1");
        assert!(!a.is_past_frame(5));
    }

    /// **Con velocidad variable un frame puede saltarse, y aun así cuenta como pasado.**
    ///
    /// Es lo que evita que una animación acelerada se salte un disparo por caer entre dos
    /// frames.
    #[test]
    fn con_velocidad_variable_un_frame_saltado_cuenta_como_pasado() {
        let mut a = AnimState::default();
        // Velocidad triple: avanza tres frames de golpe.
        a.set_with_accel(0, anim(20), 3 << 16);

        a.begin_frame();
        a.advance();

        // Cayó más allá del frame 1 sin posarse en él, pero cuenta.
        assert!(
            a.is_past_frame(1) || a.is_past_frame(2) || a.is_past_frame(3),
            "algún frame del salto debería contar como pasado, frame={}",
            a.frame
        );
    }

    /// La velocidad se guarda aunque la animación no cambie.
    ///
    /// Es lo que permite acelerar la animación de caminar según la velocidad de Mario sin
    /// reiniciarla cada frame.
    #[test]
    fn la_velocidad_se_actualiza_sin_reiniciar() {
        let mut a = AnimState::default();
        a.set_with_accel(0, anim(20), 1 << 16);

        a.begin_frame();
        a.advance();
        let antes = a.frame;

        a.set_with_accel(0, anim(20), 4 << 16);
        assert_eq!(a.frame, antes, "no debería reiniciarse");
        assert_eq!(a.accel, 4 << 16, "pero sí cambiar de velocidad");
    }

    /// Colocar el reloj en un frame lo deja en el anterior, porque el avance viene después.
    #[test]
    fn colocar_el_reloj_deja_el_frame_anterior() {
        let mut a = AnimState::default();
        a.set(0, anim(20));

        a.set_to_frame(7);
        assert_eq!(a.frame, 6);

        a.begin_frame();
        a.advance();
        assert_eq!(a.frame, 7, "y el avance lo deja donde se pidió");
    }

    /// **La tabla extraída está completa y alineada.**
    ///
    /// El extractor cruza los ficheros de la referencia con el `enum` por orden. Si el orden
    /// se desalineara, cada animación tendría los metadatos de otra y las acciones
    /// terminarían en el frame equivocado — un fallo que se manifiesta como transiciones a
    /// destiempo, muy lejos de su causa.
    ///
    /// Los valores son los de `assets/anims/anim_00.inc.c` y `anim_8C.inc.c`, comprobados a
    /// mano contra el fichero.
    #[test]
    fn la_tabla_de_animaciones_esta_alineada() {
        assert_eq!(ANIM_METADATA_COUNT, 209, "deberían extraerse las 209");

        // La primera: `anim_00`, 34 frames.
        let primera = anim_metadata(0).expect("la 0 debería existir");
        assert_eq!(primera.loop_end, 0x22);
        assert_eq!(primera.y_trans_divisor, 189);

        // La patada deslizante: `anim_8C`, 8 frames. Si el orden se desplazara aunque fuera
        // una posición, este valor cambiaría.
        let patada = anim_metadata(ids::SLIDE_KICK).expect("debería existir");
        assert_eq!(patada.loop_end, 0x08);
    }

    /// Un identificador fuera de rango no entra en pánico.
    #[test]
    fn un_identificador_desconocido_no_entra_en_panico() {
        assert!(anim_metadata(60_000).is_none());
    }

    /// Todas las animaciones que usan las acciones implementadas están en la tabla.
    ///
    /// Una que faltara dejaría su acción sin poder terminar, en silencio.
    #[test]
    fn las_animaciones_que_usan_las_acciones_existen() {
        let usadas = [
            ids::FALL_OVER_BACKWARDS,
            ids::LAND_ON_STOMACH,
            ids::LAND_FROM_DOUBLE_JUMP,
            ids::LAND_FROM_SINGLE_JUMP,
            ids::GENERAL_LAND,
            ids::SOFT_BACK_KB,
            ids::SOFT_FRONT_KB,
            ids::BACKWARD_KB,
            ids::FORWARD_KB,
            ids::GROUND_BONK,
            ids::SLIDE,
            ids::SLIDE_DIVE,
            ids::SLIDEFLIP_LAND,
            ids::TRIPLE_JUMP_LAND,
        ];

        for id in usadas {
            let m = anim_metadata(id);
            assert!(m.is_some(), "falta la animación {id:#04x}");
            assert!(
                m.expect("recién comprobada").loop_end > 0,
                "la animación {id:#04x} no tiene frames"
            );
        }
    }

    /// Las banderas son las de la referencia.
    #[test]
    fn las_banderas_son_las_de_la_referencia() {
        assert_eq!(flags::NOLOOP, 0x01);
        assert_eq!(flags::BACKWARD, 0x02);
        assert_eq!(flags::FROZEN, 0x04);
        assert_eq!(flags::HOR_TRANS, 0x08);
        assert_eq!(flags::VERT_TRANS, 0x10);
    }

    /// La coma fija conserva la parte fraccionaria al recolocar la entera.
    ///
    /// Si `with_high_s16` la borrara, una animación acelerada perdería su desfase cada vez
    /// que diera la vuelta al bucle y se desincronizaría poco a poco.
    #[test]
    fn la_coma_fija_conserva_la_parte_fraccionaria() {
        let v = (5 << 16) | 0x1234;
        let r = with_high_s16(v, 2);

        assert_eq!(high_s16(r), 2);
        assert_eq!(r & 0xFFFF, 0x1234);
    }
}
