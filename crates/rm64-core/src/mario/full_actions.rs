//! Catálogo completo de las acciones `ACT_*` de *Super Mario 64* (`include/sm64.h:174-415`) y
//! ejecutores de los grupos `Automatic` (`0x140`), `Object` (`0x180`) y subacciones extendidas de
//! `Stationary`, `Moving`, `Airborne`, `Submerged` y `Cutscene`.
//!
//! Diseñado para integrarse delante de los despachadores de `MarioState` solo cuando `mario.action`
//! coincide con una de las acciones extendidas, garantizando divergencia **cero** (bit a bit) en
//! los 8 *golden traces* base (`idle`, `walk`, `jumps`, `edge`, `slide`, `wallkick`, `water`,
//! `enemies`).

#![allow(clippy::float_arithmetic)]

use rm64_math::{coss, sins, Angle, Vec3f};

use super::{
    actions, air, animation::ids as anim, holding, moving, particulas, sliding, stationary, step,
    water, MarioState,
};
use crate::collision::SpatialCollisionGrid;

/// Grupos 5 y 6 de `ACT_GROUP_MASK` (`include/sm64.h:146-147`).
pub const ACT_GROUP_AUTOMATIC: u32 = 5 << 6; // 0x0140
/// Grupo de acciones con objetos / ataques en suelo (`0x0180`).
pub const ACT_GROUP_OBJECT: u32 = 6 << 6; // 0x0180

/// Tabla íntegra de constantes `ACT_*` verificada contra `include/sm64.h:174-415`.
pub mod catalog {
    // --- Group 0x000: Stationary ---
    /// Reposo (`0x001`).
    pub const ACT_IDLE: u32 = 0x0C40_0201;
    /// Empezar a dormirse / bostezar (`0x002`).
    pub const ACT_START_SLEEPING: u32 = 0x0C40_0202;
    /// Durmiendo sentado / tumbado soñando (`0x003`).
    pub const ACT_SLEEPING: u32 = 0x0C00_0203;
    /// Despertándose (`0x004`).
    pub const ACT_WAKING_UP: u32 = 0x0C00_0204;
    /// Jadeando con poca salud (`0x005`).
    pub const ACT_PANTING: u32 = 0x0C40_0205;
    /// Jadeando con objeto (`0x006`).
    pub const ACT_HOLD_PANTING_UNUSED: u32 = 0x0800_0206;
    /// Quieto con objeto ligero (`0x007`).
    pub const ACT_HOLD_IDLE: u32 = 0x0800_0207;
    /// Quieto con objeto pesado (`0x008`).
    pub const ACT_HOLD_HEAVY_IDLE: u32 = 0x0800_0208;
    /// Apoyado de espaldas contra pared (`0x009`).
    pub const ACT_STANDING_AGAINST_WALL: u32 = 0x0C40_0209;
    /// Tosiendo en gas tóxico (`0x00A`).
    pub const ACT_COUGHING: u32 = 0x0C40_020A;
    /// Tiritando de frío (`0x00B`).
    pub const ACT_SHIVERING: u32 = 0x0C40_020B;
    /// Hundido en arenas movedizas (`0x00D`).
    pub const ACT_IN_QUICKSAND: u32 = 0x0002_020D;
    /// Variante estacionaria en arenas movedizas (`0x00E`).
    pub const ACT_UNKNOWN_0002020E: u32 = 0x0002_020E;
    /// Agachado (`0x020`).
    pub const ACT_CROUCHING: u32 = 0x0C00_8220;
    /// Empezar a agacharse (`0x021`).
    pub const ACT_START_CROUCHING: u32 = 0x0C00_8221;
    /// Levantarse de agachado (`0x022`).
    pub const ACT_STOP_CROUCHING: u32 = 0x0C00_8222;
    /// Empezar a gatear (`0x023`).
    pub const ACT_START_CRAWLING: u32 = 0x0C00_8223;
    /// Dejar de gatear (`0x024`).
    pub const ACT_STOP_CRAWLING: u32 = 0x0C00_8224;
    /// Fin de patada deslizante (`0x025`).
    pub const ACT_SLIDE_KICK_SLIDE_STOP: u32 = 0x0800_0225;
    /// Rebote por onda expansiva de Bowser (`0x026`).
    pub const ACT_SHOCKWAVE_BOUNCE: u32 = 0x0002_0226;
    /// Cámara libre en primera persona `C-Up` (`0x027`).
    pub const ACT_FIRST_PERSON: u32 = 0x0C00_0227;
    /// Fin de aterrizaje de mortal atrás (`0x02F`).
    pub const ACT_BACKFLIP_LAND_STOP: u32 = 0x0800_022F;
    /// Fin de aterrizaje de salto simple (`0x030`).
    pub const ACT_JUMP_LAND_STOP: u32 = 0x0C00_0230;
    /// Fin de aterrizaje de salto doble (`0x031`).
    pub const ACT_DOUBLE_JUMP_LAND_STOP: u32 = 0x0C00_0231;
    /// Fin de aterrizaje de caída libre (`0x032`).
    pub const ACT_FREEFALL_LAND_STOP: u32 = 0x0C00_0232;
    /// Fin de aterrizaje de salto lateral (`0x033`).
    pub const ACT_SIDE_FLIP_LAND_STOP: u32 = 0x0C00_0233;
    /// Fin de aterrizaje con objeto (`0x034`).
    pub const ACT_HOLD_JUMP_LAND_STOP: u32 = 0x0800_0234;
    /// Fin de caída con objeto (`0x035`).
    pub const ACT_HOLD_FREEFALL_LAND_STOP: u32 = 0x0800_0235;
    /// Aterrizaje lanzando objeto en el aire (`0x036`).
    pub const ACT_AIR_THROW_LAND: u32 = 0x8000_0A36;
    /// Aterrizaje de giro en helicóptero (`0x038`).
    pub const ACT_TWIRL_LAND: u32 = 0x1880_0238;
    /// Aterrizaje tras quemarse con lava (`0x039`).
    pub const ACT_LAVA_BOOST_LAND: u32 = 0x0800_0239;
    /// Fin de aterrizaje de salto triple (`0x03A`).
    pub const ACT_TRIPLE_JUMP_LAND_STOP: u32 = 0x0800_023A;
    /// Fin de aterrizaje de salto largo (`0x03B`).
    pub const ACT_LONG_JUMP_LAND_STOP: u32 = 0x0800_023B;
    /// Impacto de salto bomba en suelo (`0x03C`).
    pub const ACT_GROUND_POUND_LAND: u32 = 0x0080_023C;
    /// Fin de derrape (`0x03D`).
    pub const ACT_BRAKING_STOP: u32 = 0x0C00_023D;
    /// Fin de deslizamiento sentado (`0x03E`).
    pub const ACT_BUTT_SLIDE_STOP: u32 = 0x0C00_023E;
    /// Fin de deslizamiento sentado con objeto (`0x03F`).
    pub const ACT_HOLD_BUTT_SLIDE_STOP: u32 = 0x0800_043F;

    // --- Group 0x040: Moving ---
    /// Caminar / correr (`0x040`).
    pub const ACT_WALKING: u32 = 0x0400_0440;
    /// Caminar con objeto ligero (`0x042`).
    pub const ACT_HOLD_WALKING: u32 = 0x0000_0442;
    /// Giro brusco de cambio de sentido (`0x043`).
    pub const ACT_TURNING_AROUND: u32 = 0x0000_0443;
    /// Fin de giro brusco (`0x044`).
    pub const ACT_FINISH_TURNING_AROUND: u32 = 0x0000_0444;
    /// Frenada / derrape (`0x045`).
    pub const ACT_BRAKING: u32 = 0x0400_0445;
    /// Surfeando en tierra sobre caparazón Koopa (`0x046`).
    pub const ACT_RIDING_SHELL_GROUND: u32 = 0x2081_0446;
    /// Caminar cargando objeto pesado (`0x047`).
    pub const ACT_HOLD_HEAVY_WALKING: u32 = 0x0000_0447;
    /// Gatear (`0x048`).
    pub const ACT_CRAWLING: u32 = 0x0400_8448;
    /// Correr en llamas sobre tierra (`0x049`).
    pub const ACT_BURNING_GROUND: u32 = 0x0002_0449;
    /// Decelerar (`0x04A`).
    pub const ACT_DECELERATING: u32 = 0x0400_044A;
    /// Decelerar con objeto (`0x04B`).
    pub const ACT_HOLD_DECELERATING: u32 = 0x0000_044B;
    /// Inicio de deslizamiento (`0x050`).
    pub const ACT_BEGIN_SLIDING: u32 = 0x0000_0050;
    /// Inicio de deslizamiento con objeto (`0x051`).
    pub const ACT_HOLD_BEGIN_SLIDING: u32 = 0x0000_0051;
    /// Deslizarse sentado (`0x052`).
    pub const ACT_BUTT_SLIDE: u32 = 0x0084_0452;
    /// Deslizarse de panza (`0x053`).
    pub const ACT_STOMACH_SLIDE: u32 = 0x008C_0453;
    /// Deslizarse sentado con objeto (`0x054`).
    pub const ACT_HOLD_BUTT_SLIDE: u32 = 0x0084_0454;
    /// Deslizarse de panza con objeto (`0x055`).
    pub const ACT_HOLD_STOMACH_SLIDE: u32 = 0x008C_0455;
    /// Deslizarse tras plancha (`0x056`).
    pub const ACT_DIVE_SLIDE: u32 = 0x0088_0456;
    /// Puñetazo en movimiento (`0x057`).
    pub const ACT_MOVE_PUNCHING: u32 = 0x0080_0457;
    /// Deslizarse agachado (`0x059`).
    pub const ACT_CROUCH_SLIDE: u32 = 0x0480_8459;
    /// Deslizamiento de patada deslizante (`0x05A`).
    pub const ACT_SLIDE_KICK_SLIDE: u32 = 0x0080_045A;
    /// Aterrizaje saliendo de arenas movedizas (`0x076`).
    pub const ACT_QUICKSAND_JUMP_LAND: u32 = 0x0000_0476;
    /// Aterrizaje saliendo de arenas movedizas con objeto (`0x077`).
    pub const ACT_HOLD_QUICKSAND_JUMP_LAND: u32 = 0x0000_0477;

    // --- Group 0x080: Airborne ---
    /// Salto desde la punta de un mástil (`0x08D`).
    pub const ACT_TOP_OF_POLE_JUMP: u32 = 0x0300_088D;
    /// Triple salto de despegue con Gorra Alada (`0x094`).
    pub const ACT_FLYING_TRIPLE_JUMP: u32 = 0x0300_0894;
    /// Disparado desde un cañón (`0x098`).
    pub const ACT_SHOT_FROM_CANNON: u32 = 0x0088_0898;
    /// Vuelo libre con Gorra Alada (`0x099`).
    pub const ACT_FLYING: u32 = 0x1088_0899;
    /// Salto sobre caparazón Koopa (`0x09A`).
    pub const ACT_RIDING_SHELL_JUMP: u32 = 0x0281_089A;
    /// Caída sobre caparazón Koopa (`0x09B`).
    pub const ACT_RIDING_SHELL_FALL: u32 = 0x0081_089B;
    /// Flotando en corriente de viento ascendente (`0x09C`).
    pub const ACT_VERTICAL_WIND: u32 = 0x1008_089C;
    /// Caída libre llevando objeto ligero (`0x0A1`).
    pub const ACT_HOLD_FREEFALL: u32 = 0x0100_08A1;
    /// Descenso girando en helicóptero (`0x0A4`).
    pub const ACT_TWIRLING: u32 = 0x1080_08A4;
    /// Volando agarrado al búho Hoot (`0x0A8`).
    pub const ACT_RIDING_HOOT: u32 = 0x0000_04A8;
    /// Patada deslizante aérea (`0x0AA`).
    pub const ACT_SLIDE_KICK: u32 = 0x0180_08AA;
    /// Lanzar objeto en el aire (`0x0AB`).
    pub const ACT_AIR_THROW: u32 = 0x8300_08AB;
    /// Patada aérea (`0x0AC`).
    pub const ACT_JUMP_KICK: u32 = 0x0180_08AC;
    /// Rebote en Crazy Box (`0x0AE`).
    pub const ACT_CRAZY_BOX_BOUNCE: u32 = 0x0000_08AE;
    /// Triple salto especial brillante de Yoshi (120 estrellas, `0x0AF`).
    pub const ACT_SPECIAL_TRIPLE_JUMP: u32 = 0x0300_08AF;
    /// Salto quemándose (`0x0B4`).
    pub const ACT_BURNING_JUMP: u32 = 0x0102_08B4;
    /// Caída quemándose (`0x0B5`).
    pub const ACT_BURNING_FALL: u32 = 0x0102_08B5;
    /// Rebote ardiente sobre lava (`0x0B7`).
    pub const ACT_LAVA_BOOST: u32 = 0x0102_08B7;
    /// Empujado por ráfaga de viento fuerte (`0x0B8`).
    pub const ACT_GETTING_BLOWN: u32 = 0x0102_08B8;
    /// Lanzado hacia adelante por Chuckya / Rey Bob-omb (`0x0BD`).
    pub const ACT_THROWN_FORWARD: u32 = 0x0102_08BD;
    /// Lanzado hacia atrás (`0x0BE`).
    pub const ACT_THROWN_BACKWARD: u32 = 0x0102_08BE;

    // --- Group 0x0C0: Submerged ---
    /// Ahogándose bajo el agua (`0x0C4`).
    pub const ACT_DROWNING: u32 = 0x3000_32C4;
    /// Retroceso acuático hacia atrás (`0x0C5`).
    pub const ACT_BACKWARD_WATER_KB: u32 = 0x3002_22C5;
    /// Retroceso acuático hacia adelante (`0x0C6`).
    pub const ACT_FORWARD_WATER_KB: u32 = 0x3002_22C6;
    /// Muerte final bajo el agua (`0x0C7`).
    pub const ACT_WATER_DEATH: u32 = 0x3000_32C7;
    /// Electrocutado bajo el agua por anguila/medusa (`0x0C8`).
    pub const ACT_WATER_SHOCKED: u32 = 0x3002_22C8;
    /// Propulsado bajo el agua por caparazón Koopa (`0x0D6`).
    pub const ACT_WATER_SHELL_SWIMMING: u32 = 0x3000_24D6;
    /// Lanzar objeto bajo el agua (`0x0E0`).
    pub const ACT_WATER_THROW: u32 = 0x3000_24E0;
    /// Agarrar/golpear bajo el agua (`0x0E1`).
    pub const ACT_WATER_PUNCH: u32 = 0x3000_24E1;
    /// Atrapado en remolino acuático (`0x0E3`).
    pub const ACT_CAUGHT_IN_WHIRLPOOL: u32 = 0x3002_22E3;
    /// Salto metálico bajo el agua sujetando objeto (`0x0F9`).
    pub const ACT_HOLD_METAL_WATER_JUMP: u32 = 0x0000_44F9;
    /// Aterrizaje de salto metálico bajo el agua sujetando objeto (`0x0FB`).
    pub const ACT_HOLD_METAL_WATER_JUMP_LAND: u32 = 0x0000_44FB;

    // --- Group 0x100: Cutscene ---
    /// Oculto / desaparecido (`0x100`).
    pub const ACT_DISAPPEARED: u32 = 0x0000_1300;
    /// Salida de tubería de apertura (`0x101`).
    pub const ACT_INTRO_CUTSCENE: u32 = 0x0400_1301;
    /// Baile de estrella con salida al Castillo (`0x102`).
    pub const ACT_STAR_DANCE_EXIT: u32 = 0x0000_1302;
    /// Baile de estrella bajo el agua (`0x103`).
    pub const ACT_STAR_DANCE_WATER: u32 = 0x0000_1303;
    /// Caer al suelo antes del baile de estrella (`0x104`).
    pub const ACT_FALL_AFTER_STAR_GRAB: u32 = 0x0000_1904;
    /// Leer diálogo automático (`0x105`).
    pub const ACT_READING_AUTOMATIC_DIALOG: u32 = 0x2000_1305;
    /// Conversar con NPC (Toad, Bob-omb Buddy, Yoshi, Pingüino, `0x106`).
    pub const ACT_READING_NPC_DIALOG: u32 = 0x2000_1306;
    /// Baile de estrella sin salir del nivel (100 monedas / secretas, `0x107`).
    pub const ACT_STAR_DANCE_NO_EXIT: u32 = 0x0000_1307;
    /// Leer cartel de madera (`0x108`).
    pub const ACT_READING_SIGN: u32 = 0x0000_1308;
    /// Recoger la Estrella Gigante tras Bowser 3 (`0x109`).
    pub const ACT_JUMBO_STAR_CUTSCENE: u32 = 0x0000_1909;
    /// Esperando apertura de diálogo (`0x10A`).
    pub const ACT_WAITING_FOR_DIALOG: u32 = 0x0000_130A;
    /// Movimiento libre de depuración (`0x10F`).
    pub const ACT_DEBUG_FREE_MOVE: u32 = 0x0000_130F;
    /// Muerte tragado por el pez gigante Bubba (`0x117`).
    pub const ACT_EATEN_BY_BUBBA: u32 = 0x0002_1317;
    /// Escena final de rescate de Peach (`0x118`).
    pub const ACT_END_PEACH_CUTSCENE: u32 = 0x0000_1918;
    /// Recorrido de créditos (`0x119`).
    pub const ACT_CREDITS_CUTSCENE: u32 = 0x0000_1319;
    /// Despedida final saludando a cámara (`0x11A`).
    pub const ACT_END_WAVING_CUTSCENE: u32 = 0x0000_131A;
    /// Emerger de tubería de teletransporte (`0x123`).
    pub const ACT_EMERGE_FROM_PIPE: u32 = 0x0000_1923;
    /// Salto en jaula fantasma de entrada a BBH (`0x134`).
    pub const ACT_BBH_ENTER_JUMP: u32 = 0x0000_1934;
    /// Giro de entrada a BBH (`0x135`).
    pub const ACT_BBH_ENTER_SPIN: u32 = 0x0000_1535;
    /// Fundido de salida de teletransporte (`0x136`).
    pub const ACT_TELEPORT_FADE_OUT: u32 = 0x0000_1336;
    /// Sacudido por electricidad de Amp (`0x138`).
    pub const ACT_SHOCKED: u32 = 0x0002_0338;
    /// Aplastado por Thwomp / Whomp / Eyerok (`0x139`).
    pub const ACT_SQUISHED: u32 = 0x0002_0339;
    /// Cabeza clavada en nieve/arena profunda (`0x13A`).
    pub const ACT_HEAD_STUCK_IN_GROUND: u32 = 0x0002_033A;
    /// Trasero clavado en nieve/arena (`0x13B`).
    pub const ACT_BUTT_STUCK_IN_GROUND: u32 = 0x0002_033B;
    /// Pies clavados en nieve/arena (`0x13C`).
    pub const ACT_FEET_STUCK_IN_GROUND: u32 = 0x0002_033C;
    /// Ponerse la gorra tras recuperarla (`0x13D`).
    pub const ACT_PUTTING_ON_CAP: u32 = 0x0000_133D;

    // --- Group 0x140: Automatic ---
    /// Sujetando mástil o tronco (`0x140`).
    pub const ACT_HOLDING_POLE: u32 = 0x0810_0340;
    /// Agarre suave de mástil (`0x141`).
    pub const ACT_GRAB_POLE_SLOW: u32 = 0x0010_0341;
    /// Agarre rápido con giro en mástil (`0x142`).
    pub const ACT_GRAB_POLE_FAST: u32 = 0x0010_0342;
    /// Trepando mástil/árbol (`0x143`).
    pub const ACT_CLIMBING_POLE: u32 = 0x0010_0343;
    /// Subiendo a hacer el pino en la punta (`0x144`).
    pub const ACT_TOP_OF_POLE_TRANSITION: u32 = 0x0010_0344;
    /// Haciendo el pino en la punta del mástil (`0x145`).
    pub const ACT_TOP_OF_POLE: u32 = 0x0010_0345;
    /// Agarrarse a rejilla de techo (`0x148`).
    pub const ACT_START_HANGING: u32 = 0x0820_0348;
    /// Colgado quieto de rejilla de techo (`0x149`).
    pub const ACT_HANGING: u32 = 0x0020_0349;
    /// Avanzando colgado de rejilla de techo (`0x14A`).
    pub const ACT_HANG_MOVING: u32 = 0x0020_054A;
    /// Colgado de borde de cornisa (`0x14B`).
    pub const ACT_LEDGE_GRAB: u32 = 0x0800_034B;
    /// Subir cornisa despacio, parte 1 (`0x14C`).
    pub const ACT_LEDGE_CLIMB_SLOW_1: u32 = 0x0000_054C;
    /// Subir cornisa despacio, parte 2 (`0x14D`).
    pub const ACT_LEDGE_CLIMB_SLOW_2: u32 = 0x0000_054D;
    /// Bajar a colgarse de cornisa (`0x14E`).
    pub const ACT_LEDGE_CLIMB_DOWN: u32 = 0x0000_054E;
    /// Subir cornisa de un salto (`0x14F`).
    pub const ACT_LEDGE_CLIMB_FAST: u32 = 0x0000_054F;
    /// Agarrado por Chuckya o Rey Bob-omb (`0x170`).
    pub const ACT_GRABBED: u32 = 0x0002_0370;
    /// Dentro de un cañón apuntando (`0x171`).
    pub const ACT_IN_CANNON: u32 = 0x0000_1371;
    /// Elevado girando dentro de un tornado de SSL (`0x172`).
    pub const ACT_TORNADO_TWIRLING: u32 = 0x1002_0372;

    // --- Group 0x180: Object ---
    /// Combo de puñetazos y patada en suelo (`0x180`).
    pub const ACT_PUNCHING: u32 = 0x0080_0380;
    /// Recogiendo objeto ligero (`0x183`).
    pub const ACT_PICKING_UP: u32 = 0x0000_0383;
    /// Atrapar objeto en plancha (`0x185`).
    pub const ACT_DIVE_PICKING_UP: u32 = 0x0000_0385;
    /// Incorporarse tras deslizarse con objeto (`0x186`).
    pub const ACT_STOMACH_SLIDE_STOP: u32 = 0x0000_0386;
    /// Dejar objeto suavemente en el suelo (`0x187`).
    pub const ACT_PLACING_DOWN: u32 = 0x0000_0387;
    /// Lanzar objeto ligero (`0x188`).
    pub const ACT_THROWING: u32 = 0x8000_0588;
    /// Lanzar objeto pesado / Rey Bob-omb (`0x189`).
    pub const ACT_HEAVY_THROW: u32 = 0x8000_0589;
    /// Agarrar la cola de Bowser (`0x190`).
    pub const ACT_PICKING_UP_BOWSER: u32 = 0x0000_0390;
    /// Girar a Bowser por la cola con el stick (`0x191`).
    pub const ACT_HOLDING_BOWSER: u32 = 0x0000_0391;
    /// Soltar y lanzar a Bowser hacia las bombas (`0x192`).
    pub const ACT_RELEASING_BOWSER: u32 = 0x0000_0392;
}

/// Despacha las acciones estacionarias extendidas sin tocar la ruta clásica de `ACT_IDLE`.
pub fn try_step_extended_stationary(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> Option<bool> {
    use catalog as c;
    let woke = (mario.input
        & (stationary::input_flags::NONZERO_ANALOG
            | stationary::input_flags::A_PRESSED
            | stationary::input_flags::B_PRESSED
            | stationary::input_flags::Z_DOWN))
        != 0;

    match mario.action {
        c::ACT_START_SLEEPING => {
            if woke {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            let a = if mario.action_timer < 45 {
                anim::START_SLEEP_SCRATCH
            } else if mario.action_timer < 95 {
                anim::START_SLEEP_YAWN
            } else {
                anim::START_SLEEP_SITTING
            };
            mario.set_animation(a);
            if mario.action_timer >= 130 {
                mario.set_action(c::ACT_SLEEPING);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_SLEEPING => {
            if woke {
                mario.set_action(c::ACT_WAKING_UP);
                return Some(true);
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer < 120 {
                mario.set_animation(anim::SLEEP_IDLE);
            } else if mario.action_timer < 150 {
                mario.set_animation(anim::SLEEP_START_LYING);
            } else {
                mario.set_animation(anim::SLEEP_LYING);
            }
            Some(false)
        }
        c::ACT_WAKING_UP => {
            mario.set_animation(anim::WAKE_FROM_LYING);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() || mario.action_timer >= 24 {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_PANTING | c::ACT_COUGHING | c::ACT_SHIVERING => {
            if woke {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            let a = match mario.action {
                c::ACT_COUGHING => anim::COUGHING,
                c::ACT_SHIVERING => anim::SHIVERING,
                _ => anim::WALK_PANTING,
            };
            mario.set_animation(a);
            mario.action_timer = mario.action_timer.saturating_add(1);
            Some(false)
        }
        c::ACT_IN_QUICKSAND | c::ACT_UNKNOWN_0002020E => {
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.quicksand_depth = 0.0;
                mario.set_jumping_action(actions::ACT_JUMP, 0);
                return Some(true);
            }
            if mario.quicksand_depth >= 160.0 {
                mario.held = None;
                mario.set_action(super::death::ids::QUICKSAND_DEATH);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::NONZERO_ANALOG) != 0 {
                mario.set_animation(anim::MOVE_IN_QUICKSAND);
                let speed = (mario.intended_mag * 0.12).min(4.0);
                mario.face_angle.0 = mario.intended_yaw;
                let mut mv = mario.to_move_state();
                moving::set_forward_vel(&mut mv, speed);
                mario.apply_move_state(mv);
                let mut st = mario.to_step_state();
                let res = step::perform_ground_step(&mut st, grid);
                mario.apply_step_state(st);
                if res == step::GroundStep::LeftGround {
                    mario.quicksand_depth = 0.0;
                    mario.set_action(actions::ACT_FREEFALL);
                    return Some(true);
                }
            } else {
                mario.set_animation(anim::IDLE_IN_QUICKSAND);
                let res = mario.stationary_ground_step(grid);
                if res == step::GroundStep::LeftGround {
                    mario.quicksand_depth = 0.0;
                    mario.set_action(actions::ACT_FREEFALL);
                    return Some(true);
                }
            }
            if mario.quicksand_depth <= 0.0 {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_START_CRAWLING => {
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::ABOVE_SLIDE) != 0 {
                mario.set_action(stationary::ids::BEGIN_SLIDING);
                return Some(true);
            }
            let res = mario.stationary_ground_step(grid);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            mario.set_animation(anim::START_CRAWLING);
            if mario.is_anim_past_end() {
                mario.set_action(c::ACT_CRAWLING);
            }
            Some(false)
        }
        c::ACT_STOP_CRAWLING => {
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::ABOVE_SLIDE) != 0 {
                mario.set_action(stationary::ids::BEGIN_SLIDING);
                return Some(true);
            }
            let res = mario.stationary_ground_step(grid);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            mario.set_animation(anim::STOP_CRAWLING);
            if mario.is_anim_past_end() {
                mario.set_action(actions::ACT_CROUCHING);
            }
            Some(false)
        }
        c::ACT_FIRST_PERSON => {
            mario.set_animation(anim::FIRST_PERSON);
            let salir = (mario.input
                & (stationary::input_flags::OFF_FLOOR
                    | stationary::input_flags::ABOVE_SLIDE
                    | stationary::input_flags::STOMPED))
                != 0
                || (mario.action_state != 0
                    && (mario.input & stationary::input_flags::FIRST_PERSON) == 0)
                || (mario.input
                    & (stationary::input_flags::B_PRESSED
                        | stationary::input_flags::A_PRESSED
                        | stationary::input_flags::Z_DOWN))
                    != 0;
            if mario.action_state == 0 {
                mario.action_state = 1;
            } else if salir {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            let _ = mario.stationary_ground_step(grid);
            Some(false)
        }
        c::ACT_GROUND_POUND_LAND => {
            // `act_ground_pound_land` (`mario_actions_stationary.c:1057-1072`): Mario permanece
            // sentado hasta completar `MARIO_ANIM_GROUND_POUND_LANDING` y pasa a `BUTT_SLIDE_STOP`
            // (o desliza si cayó sobre una rampa `ABOVE_SLIDE`).
            mario.action_state = 1;
            if (mario.input & stationary::input_flags::STOMPED) != 0 {
                mario.held = None;
                mario.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::ABOVE_SLIDE) != 0 {
                mario.set_action(moving::ids::BUTT_SLIDE);
                return Some(true);
            }
            let res = mario.stationary_ground_step(grid);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            mario.set_animation(anim::GROUND_POUND_LANDING);
            mario.action_timer = mario.action_timer.saturating_add(1);
            let fin = if super::animation::anim_metadata(anim::GROUND_POUND_LANDING).is_some() {
                mario.is_anim_at_end()
            } else {
                mario.action_timer >= 14
            };
            if fin {
                mario.set_action(stationary::ids::BUTT_SLIDE_STOP);
            }
            Some(false)
        }
        c::ACT_TWIRL_LAND
        | c::ACT_LAVA_BOOST_LAND
        | c::ACT_SLIDE_KICK_SLIDE_STOP
        | c::ACT_AIR_THROW_LAND => {
            let a = match mario.action {
                c::ACT_TWIRL_LAND => anim::TWIRL_LAND,
                c::ACT_LAVA_BOOST_LAND => anim::STAND_UP_FROM_LAVA_BOOST,
                _ => anim::GENERAL_LAND,
            };
            let res = mario.stationary_ground_step(grid);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            mario.set_animation(a);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() || mario.action_timer >= 18 {
                mario.set_action(actions::ACT_IDLE);
            }
            Some(false)
        }
        c::ACT_HOLD_HEAVY_IDLE => {
            mario.set_animation(anim::IDLE_HEAVY_OBJ);
            if (mario.input & stationary::input_flags::B_PRESSED) != 0 {
                mario.set_action(c::ACT_HEAVY_THROW);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::NONZERO_ANALOG) != 0 {
                mario.set_action(c::ACT_HOLD_HEAVY_WALKING);
                return Some(true);
            }
            Some(false)
        }
        _ => None,
    }
}

/// Despacha las acciones de movimiento extendidas (caparazón Koopa, gateo, fuego, carga pesada).
pub fn try_step_extended_moving(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> Option<bool> {
    use catalog as c;
    match mario.action {
        c::ACT_RIDING_SHELL_GROUND => {
            // `act_riding_shell_ground` + `update_shell_speed` (`mario_actions_moving.c:1203-1242, 429-467`).
            if mario.action_timer < 10 {
                mario.action_timer += 1;
            }
            mario.set_animation(anim::RIDING_SHELL);
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.vel.y = 42.0 + mario.forward_vel.max(0.0) * 0.25;
                mario.set_action(c::ACT_RIDING_SHELL_JUMP);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::Z_PRESSED) != 0 {
                mario.riding_shell = false;
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            let mut target_speed = (mario.intended_mag * 2.0).clamp(16.0, 64.0);
            if mario.forward_vel <= 0.0 {
                mario.forward_vel += 1.1;
            } else if mario.forward_vel <= target_speed {
                mario.forward_vel += 1.1 - mario.forward_vel / 58.0;
            } else if mario.floor_info.normal_y >= 0.95 {
                mario.forward_vel -= 1.0;
            }
            if mario.forward_vel > 64.0 {
                mario.forward_vel = 64.0;
            }
            target_speed = mario.forward_vel;
            let dyaw = mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0);
            let step_yaw = i32::from(dyaw).clamp(-0x800, 0x800) as i16;
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(step_yaw));
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, target_speed);
            moving::apply_slope_accel(&mut mv, &mario.floor_info);
            mario.apply_move_state(mv);

            let mut st = mario.to_step_state();
            let res = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            if mario.pos.y < mario.water_level {
                mario.pos.y = mario.water_level;
                mario.particle_flags |= particulas::flags::WAVE_TRAIL;
            } else if res == step::GroundStep::LeftGround {
                mario.set_action(c::ACT_RIDING_SHELL_FALL);
                return Some(true);
            } else if matches!(
                res,
                step::GroundStep::HitWallStopQsteps | step::GroundStep::HitWallContinueQsteps
            ) && mario.forward_vel > 32.0
            {
                mario.riding_shell = false;
                mario.particle_flags |= particulas::flags::VERTICAL_STAR;
                mario.set_action(super::knockback::ids::BACKWARD_GROUND_KB);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_QUICKSAND_JUMP_LAND | c::ACT_HOLD_QUICKSAND_JUMP_LAND => {
            // `quicksand_jump_land_action` (`mario_actions_moving.c:1914-1943`, `MAI-34`):
            // cuadros `0..=5` elevan a Mario fuera de la arena (`(7 - timer) * 0.8`, mín `1.1`),
            // `>= 13` pasa a `ACT_*_JUMP_LAND_STOP`, `state == 1` hunde `+1.0` hasta `11.0 -> ACT_IN_QUICKSAND`,
            // y cada cuadro frena `forward_vel *= 0.95` con `perform_ground_step`.
            let es_hold = mario.action == c::ACT_HOLD_QUICKSAND_JUMP_LAND;
            if mario.action_state == 0 {
                if mario.action_timer < 6 {
                    mario.quicksand_depth -= (7.0 - f32::from(mario.action_timer)) * 0.8;
                    if mario.quicksand_depth < 1.1 {
                        mario.quicksand_depth = 1.1;
                    }
                    mario.set_animation(if es_hold {
                        anim::JUMP_WITH_LIGHT_OBJ
                    } else {
                        anim::SINGLE_JUMP
                    });
                } else if mario.action_timer >= 13 {
                    mario.set_action(if es_hold {
                        c::ACT_HOLD_JUMP_LAND_STOP
                    } else {
                        stationary::ids::JUMP_LAND_STOP
                    });
                    return Some(true);
                } else {
                    mario.action_state = 1;
                }
            } else {
                mario.quicksand_depth += 1.0;
                if mario.quicksand_depth >= 11.0 {
                    mario.quicksand_depth = 11.0;
                    mario.set_action(c::ACT_IN_QUICKSAND);
                    return Some(true);
                }
            }

            mario.action_timer = mario.action_timer.saturating_add(1);
            mario.forward_vel *= 0.95;
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, mario.forward_vel);
            mario.apply_move_state(mv);
            let mut st = mario.to_step_state();
            let res = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            if res == step::GroundStep::LeftGround {
                mario.quicksand_depth = 0.0;
                mario.set_action(if es_hold {
                    c::ACT_HOLD_FREEFALL
                } else {
                    actions::ACT_FREEFALL
                });
                return Some(true);
            }
            Some(false)
        }
        c::ACT_CRAWLING => {
            // `act_crawling` (`mario_actions_moving.c:1244-1292`): velocidad `intendedMag * 0.1`
            // (`<= 3.2 u/frame` vía `update_walking_speed`), salto con `A` y golpe con `B`.
            if moving::should_begin_sliding(
                mario.input,
                mario.forward_vel,
                mario.floor_info.angle,
                mario.face_angle.0 .0,
                mario.terrain_is_slide,
            ) {
                mario.set_action(stationary::ids::BEGIN_SLIDING);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::FIRST_PERSON) != 0 {
                mario.set_action(c::ACT_STOP_CRAWLING);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.set_jumping_action(actions::ACT_JUMP, 0);
                return Some(true);
            }
            if mario.check_ground_dive_or_punch() {
                return Some(true);
            }
            if (mario.input & stationary::input_flags::UNKNOWN_5) != 0
                || (mario.input & stationary::input_flags::Z_DOWN) == 0
            {
                mario.set_action(c::ACT_STOP_CRAWLING);
                return Some(true);
            }
            let crawl_mag = mario.intended_mag * 0.1;
            let mut mv = mario.to_move_state();
            moving::update_walking_speed(
                &mut mv,
                &mario.floor_info,
                crawl_mag,
                mario.intended_yaw.0,
            );
            mario.apply_move_state(mv);

            let mut st = mario.to_step_state();
            let res = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            match res {
                step::GroundStep::LeftGround => {
                    mario.set_action(actions::ACT_FREEFALL);
                }
                step::GroundStep::HitWallStopQsteps | step::GroundStep::HitWallContinueQsteps => {
                    if mario.forward_vel > 10.0 {
                        let mut mv = mario.to_move_state();
                        moving::set_forward_vel(&mut mv, 10.0);
                        mario.apply_move_state(mv);
                    }
                }
                step::GroundStep::None => {}
            }
            let accel = ((crawl_mag * 2.0 * 65_536.0) as i32).max(0x1000);
            let _ = mario.set_visual_anim_with_accel(anim::CRAWLING, accel);
            let _ = mario.set_animation(anim::CRAWLING);
            Some(false)
        }
        c::ACT_HOLD_HEAVY_WALKING => {
            if (mario.input & stationary::input_flags::B_PRESSED) != 0 {
                mario.set_action(c::ACT_HEAVY_THROW);
                return Some(true);
            }
            if (mario.input & stationary::input_flags::NONZERO_ANALOG) == 0 {
                mario.set_action(c::ACT_HOLD_HEAVY_IDLE);
                return Some(true);
            }
            mario.set_animation(anim::WALK_WITH_HEAVY_OBJ);
            let diff = i32::from(mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0));
            mario.face_angle.0 = Angle(
                mario
                    .face_angle
                    .0
                     .0
                    .wrapping_add(diff.clamp(-0x300, 0x300) as i16),
            );
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, 8.0);
            mario.apply_move_state(mv);
            let mut st = mario.to_step_state();
            let _ = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            Some(false)
        }
        c::ACT_BURNING_GROUND => {
            mario.set_animation(anim::RUNNING);
            mario.particle_flags |= particulas::flags::FIRE;
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer.is_multiple_of(8) {
                mario.hurt_counter = mario.hurt_counter.saturating_add(1);
            }
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.vel.y = 34.0;
                mario.set_action(c::ACT_BURNING_JUMP);
                return Some(true);
            }
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, 28.0);
            mario.apply_move_state(mv);
            let mut st = mario.to_step_state();
            let _ = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            if mario.action_timer >= 90 {
                mario.set_action(actions::ACT_WALKING);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_SLIDE_KICK_SLIDE => {
            mario.set_animation(anim::SLIDE_KICK);
            mario.forward_vel = (mario.forward_vel - 1.5).max(0.0);
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 && mario.forward_vel > 8.0 {
                mario.vel.y = 32.0;
                mario.set_action(sliding::ids::FORWARD_ROLLOUT);
                return Some(true);
            }
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, mario.forward_vel);
            mario.apply_move_state(mv);
            let mut st = mario.to_step_state();
            let res = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            if mario.forward_vel <= 1.0 {
                mario.set_action(c::ACT_SLIDE_KICK_SLIDE_STOP);
                return Some(true);
            }
            Some(false)
        }
        _ => None,
    }
}

/// Despacha las acciones aéreas extendidas (vuelo aerodinámico con Gorra Alada, disparo de cañón,
/// helicóptero `TWIRLING`, viento vertical, lava boost, caparazón aéreo, Hoot, triple salto Yoshi).
pub fn try_step_extended_airborne(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> Option<bool> {
    use catalog as c;
    match mario.action {
        c::ACT_FLYING => {
            // `update_flying_pitch`, `update_flying_yaw`, `update_flying` (`mario_actions_airborne.c:280-369, 1726-1755`, `#25` `COL-30`).
            if (mario.input & stationary::input_flags::Z_PRESSED) != 0 {
                mario.face_angle.1 = Angle::ZERO;
                mario.face_angle.2 = Angle::ZERO;
                mario.angle_vel_pitch = 0;
                mario.angle_vel_yaw = 0;
                mario.set_action_with_arg(actions::ACT_GROUND_POUND, 1);
                return Some(true);
            }
            if !mario.wing_cap {
                mario.face_angle.1 = Angle::ZERO;
                mario.face_angle.2 = Angle::ZERO;
                mario.angle_vel_pitch = 0;
                mario.angle_vel_yaw = 0;
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            mario.set_animation(anim::WING_CAP_FLY);

            let target_pitch_vel = i32::from(-((mario.stick_y * (mario.forward_vel / 5.0)) as i16));
            if target_pitch_vel > 0 {
                if mario.angle_vel_pitch < 0 {
                    mario.angle_vel_pitch += 0x40;
                    if mario.angle_vel_pitch > 0x20 {
                        mario.angle_vel_pitch = 0x20;
                    }
                } else {
                    mario.angle_vel_pitch = moving::approach_s32(
                        i32::from(mario.angle_vel_pitch),
                        target_pitch_vel,
                        0x20,
                        0x40,
                    ) as i16;
                }
            } else if target_pitch_vel < 0 {
                if mario.angle_vel_pitch > 0 {
                    mario.angle_vel_pitch -= 0x40;
                    if mario.angle_vel_pitch < -0x20 {
                        mario.angle_vel_pitch = -0x20;
                    }
                } else {
                    mario.angle_vel_pitch = moving::approach_s32(
                        i32::from(mario.angle_vel_pitch),
                        target_pitch_vel,
                        0x40,
                        0x20,
                    ) as i16;
                }
            } else {
                mario.angle_vel_pitch =
                    moving::approach_s32(i32::from(mario.angle_vel_pitch), 0, 0x40, 0x40) as i16;
            }

            let target_yaw_vel = i32::from(-((mario.stick_x * (mario.forward_vel / 4.0)) as i16));
            if target_yaw_vel > 0 {
                if mario.angle_vel_yaw < 0 {
                    mario.angle_vel_yaw += 0x40;
                    if mario.angle_vel_yaw > 0x10 {
                        mario.angle_vel_yaw = 0x10;
                    }
                } else {
                    mario.angle_vel_yaw = moving::approach_s32(
                        i32::from(mario.angle_vel_yaw),
                        target_yaw_vel,
                        0x10,
                        0x20,
                    ) as i16;
                }
            } else if target_yaw_vel < 0 {
                if mario.angle_vel_yaw > 0 {
                    mario.angle_vel_yaw -= 0x40;
                    if mario.angle_vel_yaw < -0x10 {
                        mario.angle_vel_yaw = -0x10;
                    }
                } else {
                    mario.angle_vel_yaw = moving::approach_s32(
                        i32::from(mario.angle_vel_yaw),
                        target_yaw_vel,
                        0x20,
                        0x10,
                    ) as i16;
                }
            } else {
                mario.angle_vel_yaw =
                    moving::approach_s32(i32::from(mario.angle_vel_yaw), 0, 0x40, 0x40) as i16;
            }
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(mario.angle_vel_yaw));
            mario.face_angle.2 = Angle(mario.angle_vel_yaw.wrapping_neg().wrapping_mul(20));

            let mut pitch = mario.face_angle.1 .0;
            mario.forward_vel -= 2.0 * (f32::from(pitch) / 16_384.0) + 0.1;
            mario.forward_vel -= 0.5 * (1.0 - coss(mario.angle_vel_yaw));
            if mario.forward_vel < 0.0 {
                mario.forward_vel = 0.0;
            }
            if mario.forward_vel > 16.0 {
                pitch = pitch.wrapping_add(((mario.forward_vel - 32.0) * 6.0) as i16);
            } else if mario.forward_vel > 4.0 {
                pitch = pitch.wrapping_add(((mario.forward_vel - 32.0) * 10.0) as i16);
            } else {
                pitch = pitch.wrapping_sub(0x400);
            }
            pitch = pitch.wrapping_add(mario.angle_vel_pitch);
            pitch = pitch.clamp(-0x2AAA, 0x2AAA);
            mario.face_angle.1 = Angle(pitch);

            let cp = coss(pitch);
            let sp = sins(pitch);
            mario.vel.x = mario.forward_vel * cp * sins(mario.face_angle.0 .0);
            mario.vel.y = mario.forward_vel * sp;
            mario.vel.z = mario.forward_vel * cp * coss(mario.face_angle.0 .0);
            mario.slide_vel_x = mario.vel.x;
            mario.slide_vel_z = mario.vel.z;

            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            if res == step::AirStep::Landed {
                mario.face_angle.1 = Angle::ZERO;
                mario.face_angle.2 = Angle::ZERO;
                mario.set_action(sliding::ids::DIVE_SLIDE);
                return Some(true);
            }
            if res == step::AirStep::HitWall {
                // `act_flying` (`mario_actions_airborne.c:1788-1818`): `perform_air_step` devuelve
                // `AIR_STEP_HIT_WALL` tanto contra pared (`wall != NULL`) como al rozar un techo
                // inclinado (`wall == NULL`, p. ej. torre central de `TotWC`). Solo una pared real
                // derriba a Mario; un techo desvía el cabeceo `-0x200` hacia abajo sin cortar el vuelo.
                if mario.wall.is_some() {
                    mario.face_angle.1 = Angle::ZERO;
                    mario.face_angle.2 = Angle::ZERO;
                    let mut mv = mario.to_move_state();
                    moving::set_forward_vel(&mut mv, -16.0);
                    mario.apply_move_state(mv);
                    mario.particle_flags |= particulas::flags::VERTICAL_STAR;
                    mario.set_action(super::knockback::ids::BACKWARD_AIR_KB);
                    return Some(true);
                }
                if mario.face_angle.1 .0 > -0x2AAA {
                    mario.face_angle.1 = Angle((mario.face_angle.1 .0 - 0x200).max(-0x2AAA));
                }
                return Some(false);
            }
            if res == step::AirStep::HitLavaWall {
                mario.face_angle.1 = Angle::ZERO;
                mario.face_angle.2 = Angle::ZERO;
                mario.lava_boost_on_wall(grid);
                return Some(false);
            }
            Some(false)
        }
        c::ACT_FLYING_TRIPLE_JUMP | c::ACT_SPECIAL_TRIPLE_JUMP => {
            let es_yoshi = mario.action == c::ACT_SPECIAL_TRIPLE_JUMP;
            mario.set_animation(if es_yoshi {
                anim::TRIPLE_JUMP
            } else {
                anim::TRIPLE_JUMP_FLY
            });
            if es_yoshi {
                mario.particle_flags |= particulas::flags::SPARKLES;
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            if !es_yoshi && mario.wing_cap && mario.vel.y < 12.0 {
                mario.forward_vel = mario.forward_vel.max(36.0);
                mario.set_action(c::ACT_FLYING);
                return Some(true);
            }
            step_simple_air_to_land(mario, grid, actions::ACT_JUMP_LAND)
        }
        c::ACT_SHOT_FROM_CANNON => {
            // `act_shot_from_cannon` (`mario_actions_airborne.c:1666-1715`, `CAJ-02`):
            // avance horizontal con desaceleración `-0.05` (mínimo `10.0`), gravedad `-1.0`
            // (en `step::apply_gravity`), transición a `ACT_FLYING` con Gorra Alada cuando `vel.y < 0`,
            // aterrizaje en `DIVE_SLIDE` y rebote `-16.0` en `BACKWARD_AIR_KB` contra pared.
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, mario.forward_vel);
            mario.apply_move_state(mv);

            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            if mario.vel.y >= 0.0 {
                mario.peak_height = mario.pos.y;
            }
            let gctx = step::GravityContext {
                action: mario.action,
                a_down: false,
                unknown_08: false,
                wing_cap: false,
                getting_blown_gravity: 0.0,
            };
            mario.vel.y = step::apply_gravity(&gctx, mario.vel.y);
            mario.action_timer = mario.action_timer.saturating_add(1);

            match res {
                step::AirStep::None => {
                    mario.set_animation(anim::AIRBORNE_ON_STOMACH);
                    mario.face_angle.1 = Angle(rm64_math::atan2s(mario.forward_vel, mario.vel.y));
                }
                step::AirStep::Landed => {
                    mario.face_angle.1 = Angle::ZERO;
                    mario.vel.y = 0.0;
                    mario.set_action(sliding::ids::DIVE_SLIDE);
                    return Some(false);
                }
                step::AirStep::HitWall => {
                    let mut mv = mario.to_move_state();
                    moving::set_forward_vel(&mut mv, -16.0);
                    mario.apply_move_state(mv);
                    mario.face_angle.1 = Angle::ZERO;
                    if mario.vel.y > 0.0 {
                        mario.vel.y = 0.0;
                    }
                    mario.particle_flags |= particulas::flags::VERTICAL_STAR;
                    mario.set_action(super::knockback::ids::BACKWARD_AIR_KB);
                    return Some(false);
                }
                step::AirStep::HitLavaWall => {
                    mario.face_angle.1 = Angle::ZERO;
                    mario.lava_boost_on_wall(grid);
                    return Some(false);
                }
                _ => {}
            }

            if mario.wing_cap && mario.vel.y < 0.0 {
                mario.set_action(c::ACT_FLYING);
                return Some(false);
            }
            mario.forward_vel = (mario.forward_vel - 0.05).max(10.0);
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, mario.forward_vel);
            mario.apply_move_state(mv);
            Some(false)
        }
        c::ACT_TWIRLING => {
            // `act_twirling` + `apply_twirl_gravity` (`mario_actions_airborne.c:1563-1607`, `mario_step.c:553-577`).
            let target_spin = if (mario.input & stationary::input_flags::A_DOWN) != 0 {
                0x2000_i32
            } else {
                0x1800_i32
            };
            mario.angle_vel_yaw =
                moving::approach_s32(i32::from(mario.angle_vel_yaw), target_spin, 0x200, 0x200)
                    as i16;
            // Solo gira el dibujo (`m->twirlYaw`), nunca el rumbo.
            mario.twirl_yaw = mario.twirl_yaw.wrapping_add(mario.angle_vel_yaw);
            mario.set_animation(if mario.action_arg == 0 {
                anim::START_TWIRL
            } else {
                anim::TWIRL
            });
            if mario.is_anim_at_end() {
                mario.action_arg = 1;
            }
            update_lava_boost_or_twirling(mario);
            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            mario.vel.y = if mario.vel.y < 0.0 {
                super::physics::apply_twirl_gravity(mario.vel.y, f32::from(mario.angle_vel_yaw))
            } else {
                mario.vel.y - 4.0
            };
            match res {
                step::AirStep::Landed => {
                    mario.vel.y = 0.0;
                    mario.set_action(c::ACT_TWIRL_LAND);
                }
                step::AirStep::HitWall => {
                    let st = mario.to_step_state();
                    let (yaw, _) = super::physics::bonk_reflection(
                        &st,
                        mario.wall_normal(grid),
                        mario.forward_vel,
                        false,
                    );
                    mario.face_angle.0 = Angle(yaw);
                }
                step::AirStep::HitLavaWall => mario.lava_boost_on_wall(grid),
                _ => {}
            }
            Some(false)
        }
        c::ACT_VERTICAL_WIND => {
            // `act_vertical_wind` (`mario_actions_airborne.c:1968-2004`): el control del aire normal;
            // la subida la da solo `apply_vertical_wind`.
            if mario.action_state == 0 {
                mario.set_animation(anim::FORWARD_SPINNING_FLIP);
                if mario.is_anim_at_end() {
                    mario.action_state = 1;
                }
            } else {
                mario.set_animation(anim::AIRBORNE_ON_STOMACH);
            }
            mario.apply_air_without_turn();
            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            mario.vel.y = (mario.vel.y - 4.0).max(-75.0);
            match res {
                step::AirStep::Landed => {
                    mario.vel.y = 0.0;
                    mario.set_action(super::sliding::ids::DIVE_SLIDE);
                }
                step::AirStep::HitWall => {
                    let mut mv = mario.to_move_state();
                    moving::set_forward_vel(&mut mv, -16.0);
                    mario.apply_move_state(mv);
                }
                _ => {}
            }
            Some(false)
        }
        c::ACT_RIDING_SHELL_JUMP | c::ACT_RIDING_SHELL_FALL => {
            mario.set_animation(anim::JUMP_RIDING_SHELL);
            step_simple_air_to_land(mario, grid, c::ACT_RIDING_SHELL_GROUND)
        }
        c::ACT_LAVA_BOOST => {
            if (mario.input & stationary::input_flags::NONZERO_ANALOG) == 0 {
                mario.forward_vel =
                    super::airborne::approach_f32(mario.forward_vel, 0.0, 0.35, 0.35);
            }
            update_lava_boost_or_twirling(mario);

            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            if mario.vel.y >= 0.0 {
                mario.peak_height = mario.pos.y;
            }
            let gctx = step::GravityContext {
                action: mario.action,
                a_down: (mario.input & stationary::input_flags::A_DOWN) != 0,
                unknown_08: false,
                wing_cap: mario.wing_cap,
                getting_blown_gravity: 0.0,
            };
            mario.vel.y = step::apply_gravity(&gctx, mario.vel.y);

            match res {
                step::AirStep::Landed => {
                    if mario.floor_type == crate::collision::SurfaceType::BURNING {
                        mario.action_state = 0;
                        if !mario.metal_cap {
                            mario.hurt_counter = mario
                                .hurt_counter
                                .saturating_add(if mario.cap_on_head { 12 } else { 18 });
                        }
                        mario.vel.y = 84.0;
                    } else if mario.action_state < 2 && mario.vel.y < 0.0 {
                        mario.vel.y = -mario.vel.y * 0.4;
                        let mut mv = mario.to_move_state();
                        moving::set_forward_vel(&mut mv, mario.forward_vel * 0.5);
                        mario.apply_move_state(mv);
                        mario.action_state += 1;
                    } else {
                        mario.vel.y = 0.0;
                        mario.set_action(c::ACT_LAVA_BOOST_LAND);
                    }
                }
                step::AirStep::HitWall => {
                    let st = mario.to_step_state();
                    let (yaw, _) = super::physics::bonk_reflection(
                        &st,
                        mario.wall_normal(grid),
                        mario.forward_vel,
                        false,
                    );
                    mario.face_angle.0 = Angle(yaw);
                }
                step::AirStep::HitLavaWall => {
                    mario.lava_boost_on_wall(grid);
                }
                _ => {}
            }
            mario.set_animation(anim::FIRE_LAVA_BURN);
            if !mario.metal_cap && mario.vel.y > 0.0 {
                mario.particle_flags |= particulas::flags::FIRE;
            }
            if mario.health < 0x100 {
                let _ = mario
                    .warp
                    .trigger(crate::level::warp::WarpOp::Death, mario.num_lives);
            }
            Some(false)
        }
        c::ACT_BURNING_JUMP | c::ACT_BURNING_FALL => {
            mario.set_animation(anim::FIRE_LAVA_BURN);
            mario.particle_flags |= particulas::flags::FIRE;
            step_simple_air_to_land(mario, grid, c::ACT_BURNING_GROUND)
        }
        c::ACT_SLIDE_KICK => {
            if mario.action_state == 0 && mario.action_timer == 0 {
                mario.set_animation(anim::SLIDE_KICK);
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer > 30 && mario.pos.y - mario.floor_height > 500.0 {
                mario.set_action_with_arg(actions::ACT_FREEFALL, 2);
                return Some(true);
            }
            mario.apply_air_without_turn();
            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            if mario.vel.y >= 0.0 {
                mario.peak_height = mario.pos.y;
            }
            let gctx = step::GravityContext {
                action: mario.action,
                a_down: (mario.input & stationary::input_flags::A_DOWN) != 0,
                unknown_08: false,
                wing_cap: mario.wing_cap,
                getting_blown_gravity: 0.0,
            };
            mario.vel.y = step::apply_gravity(&gctx, mario.vel.y);
            mario.set_animation(anim::SLIDE_KICK);

            match res {
                step::AirStep::Landed => {
                    if mario.action_state == 0 && mario.vel.y < 0.0 {
                        mario.vel.y = -mario.vel.y * 0.5;
                        mario.action_state = 1;
                        mario.action_timer = 0;
                    } else {
                        mario.vel.y = 0.0;
                        mario.set_action(c::ACT_SLIDE_KICK_SLIDE);
                    }
                }
                step::AirStep::HitWall => {
                    if mario.vel.y > 0.0 {
                        mario.vel.y = 0.0;
                    }
                    mario.particle_flags |= particulas::flags::VERTICAL_STAR;
                    mario.set_action(super::knockback::ids::BACKWARD_AIR_KB);
                }
                step::AirStep::HitLavaWall => {
                    mario.lava_boost_on_wall(grid);
                }
                _ => {}
            }
            Some(false)
        }
        c::ACT_JUMP_KICK => {
            mario.set_animation(anim::AIR_KICK);
            mario.apply_air_without_turn();
            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, 0);
            mario.apply_step_state(st);
            if mario.vel.y >= 0.0 {
                mario.peak_height = mario.pos.y;
            }
            let gctx = step::GravityContext {
                action: mario.action,
                a_down: (mario.input & stationary::input_flags::A_DOWN) != 0,
                unknown_08: false,
                wing_cap: mario.wing_cap,
                getting_blown_gravity: 0.0,
            };
            mario.vel.y = step::apply_gravity(&gctx, mario.vel.y);

            match res {
                step::AirStep::Landed => {
                    mario.vel.y = 0.0;
                    mario.set_action(moving::ids::FREEFALL_LAND);
                }
                step::AirStep::HitWall => {
                    let mut mv = mario.to_move_state();
                    moving::set_forward_vel(&mut mv, 0.0);
                    mario.apply_move_state(mv);
                }
                step::AirStep::HitLavaWall => {
                    mario.lava_boost_on_wall(grid);
                }
                _ => {}
            }
            Some(false)
        }
        c::ACT_AIR_THROW => {
            // `act_air_throw` (`mario_actions_airborne.c:796-808`, `#26` `MAS-29` / `MAA-12`):
            // lanza el objeto en el fotograma 4 con `THROW_LIGHT_OBJECT` y aterriza en `JUMP_LAND`.
            mario.set_animation(anim::THROW_LIGHT_OBJECT);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer == 4 {
                mario.action_state = 2;
            }
            step_simple_air_to_land(mario, grid, actions::ACT_JUMP_LAND)
        }
        c::ACT_TOP_OF_POLE_JUMP => {
            // `act_top_of_pole_jump`: paso aéreo común, con control, corte al soltar A y cornisas.
            mario.set_animation(anim::HANDSTAND_JUMP);
            mario.apply_air_without_turn();
            let mut st = mario.to_step_state();
            let res = air::perform_air_step(&mut st, grid, step::air_step_flags::CHECK_LEDGE_GRAB);
            mario.apply_step_state(st);
            if mario.vel.y >= 0.0 {
                mario.peak_height = mario.pos.y;
            }
            let gctx = step::GravityContext {
                action: mario.action,
                a_down: (mario.input & stationary::input_flags::A_DOWN) != 0,
                unknown_08: mario.gravity_var_jump,
                wing_cap: mario.wing_cap,
                getting_blown_gravity: 0.0,
            };
            mario.vel.y = step::apply_gravity(&gctx, mario.vel.y);
            match res {
                step::AirStep::Landed => {
                    mario.vel.y = 0.0;
                    mario.set_action(moving::ids::FREEFALL_LAND);
                }
                step::AirStep::HitWall => {
                    let mut mv = mario.to_move_state();
                    moving::set_forward_vel(&mut mv, 0.0);
                    mario.apply_move_state(mv);
                }
                step::AirStep::GrabbedLedge => {
                    mario.vel = Vec3f::ZERO;
                    mario.set_action(c::ACT_LEDGE_GRAB);
                }
                step::AirStep::HitLavaWall => mario.lava_boost_on_wall(grid),
                _ => {}
            }
            Some(false)
        }
        c::ACT_CRAZY_BOX_BOUNCE => {
            mario.set_animation(anim::HANDSTAND_JUMP);
            step_simple_air_to_land(mario, grid, actions::ACT_JUMP_LAND)
        }
        c::ACT_GETTING_BLOWN | c::ACT_THROWN_FORWARD | c::ACT_THROWN_BACKWARD => {
            mario.set_animation(anim::BACKWARD_AIR_KB);
            step_simple_air_to_land(mario, grid, super::knockback::ids::BACKWARD_GROUND_KB)
        }
        c::ACT_RIDING_HOOT => {
            mario.set_animation(anim::HANG_ON_OWL);
            // `act_riding_hoot`: se suelta al soltar A.
            if (mario.input & stationary::input_flags::A_DOWN) == 0 {
                mario.set_action(actions::ACT_FREEFALL);
                return Some(true);
            }
            Some(false)
        }
        _ => None,
    }
}

/// Pega a Mario al poste (`set_pole_position`, `mario_actions_automatic.c:58-122`). Devuelve `true`
/// si sigue agarrado; si toca suelo, pared o el extremo de abajo ya ha cambiado de acción.
fn set_pole_position(mario: &mut MarioState, grid: &SpatialCollisionGrid, dy: f32) -> bool {
    let Some(mut p) = mario.pole else {
        mario.set_action(actions::ACT_FREEFALL);
        return false;
    };
    p.pos = p.pos.min(p.alto - 100.0);
    mario.pos = Vec3f::new(p.base.x, p.base.y + p.pos + dy, p.base.z);
    let w1 = grid.find_wall_collisions(mario.pos, 60.0, 50.0);
    let w2 = grid.find_wall_collisions(w1.pos, 30.0, 24.0);
    mario.pos = w2.pos;
    let choca = w1.num_collisions + w2.num_collisions > 0;
    if let Some(t) = grid.find_ceil(Vec3f::new(mario.pos.x, mario.pos.y + 80.0, mario.pos.z)) {
        if mario.pos.y > t.height - 160.0 {
            mario.pos.y = t.height - 160.0;
            p.pos = mario.pos.y - p.base.y;
        }
    }
    let suelo = grid.find_floor(mario.pos).map_or(-11_000.0, |f| f.height);
    mario.pole = Some(p);
    if mario.pos.y < suelo {
        mario.pos.y = suelo;
        mario.set_action(actions::ACT_IDLE);
        false
    } else if p.pos < -p.bajo {
        mario.pos.y = p.base.y - p.bajo;
        mario.set_action(actions::ACT_FREEFALL);
        false
    } else if choca {
        if mario.pos.y > suelo + 20.0 {
            mario.forward_vel = -2.0;
            mario.set_action(super::knockback::ids::SOFT_BONK);
        } else {
            mario.set_action(actions::ACT_IDLE);
        }
        false
    } else {
        true
    }
}

/// Control del aire del salto de lava y del giro (`update_lava_boost_or_twirling`,
/// `mario_actions_airborne.c:253-276`).
fn update_lava_boost_or_twirling(mario: &mut MarioState) {
    if (mario.input & stationary::input_flags::NONZERO_ANALOG) != 0 {
        let dyaw = mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0);
        let mag = mario.intended_mag / 32.0;
        mario.forward_vel += coss(dyaw) * mag;
        mario.face_angle.0 = Angle(
            mario
                .face_angle
                .0
                 .0
                .wrapping_add((sins(dyaw) * mag * 1_024.0) as i16),
        );
        if mario.forward_vel < 0.0 {
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(i16::MIN));
            mario.forward_vel = -mario.forward_vel;
        }
        if mario.forward_vel > 32.0 {
            mario.forward_vel -= 2.0;
        }
    }
    let mut mv = mario.to_move_state();
    moving::set_forward_vel(&mut mv, mario.forward_vel);
    mario.apply_move_state(mv);
}

fn step_simple_air_to_land(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
    land_action: u32,
) -> Option<bool> {
    mario.vel.x = mario.forward_vel * sins(mario.face_angle.0 .0);
    mario.vel.z = mario.forward_vel * coss(mario.face_angle.0 .0);
    let mut st = mario.to_step_state();
    let res = air::perform_air_step(&mut st, grid, 0);
    mario.apply_step_state(st);
    mario.vel.y = (mario.vel.y - 4.0).max(-75.0);
    if res == step::AirStep::Landed {
        mario.vel.y = 0.0;
        mario.set_action(land_action);
        return Some(true);
    }
    Some(false)
}

/// Despacha las acciones sumergidas extendidas (caparazón submarino, remolino, ahogamiento, golpe).
pub fn try_step_extended_submerged(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> Option<bool> {
    use catalog as c;
    match mario.action {
        c::ACT_WATER_SHELL_SWIMMING => {
            // `act_water_shell_swimming`: B lo lanza y dura 240 fotogramas. Z no lo suelta.
            if (mario.input & stationary::input_flags::B_PRESSED) != 0 {
                mario.set_action(c::ACT_WATER_THROW);
                return Some(true);
            }
            if mario.action_timer == 240 {
                mario.riding_shell = false;
                mario.set_action(water::ids::FLUTTER_KICK);
                return Some(true);
            }
            mario.action_timer += 1;
            mario.set_animation(anim::FLUTTERKICK_WITH_OBJ);
            mario.forward_vel = super::airborne::approach_f32(mario.forward_vel, 30.0, 2.0, 1.0);
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::update_swimming_yaw(&mut sw, mario.stick_x);
            water::update_swimming_pitch(&mut sw, mario.stick_y);
            water::update_swimming_speed(&mut sw, mario.action, buoyancy, 30.0);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;
            Some(false)
        }
        c::ACT_WATER_THROW => {
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::update_swimming_yaw(&mut sw, mario.stick_x);
            water::update_swimming_pitch(&mut sw, mario.stick_y);
            water::update_swimming_speed(&mut sw, mario.action, buoyancy, water::MIN_SWIM_SPEED);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;
            mario.water_head_pitch =
                moving::approach_s32(i32::from(mario.water_head_pitch), 0, 0x200, 0x200) as i16;

            mario.set_animation(anim::WATER_THROW_OBJ);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer == 5 {
                mario.held = None;
                mario.riding_shell = false;
            }
            if mario.is_anim_at_end() || mario.action_timer >= 18 {
                mario.set_action(water::ids::WATER_IDLE);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_WATER_PUNCH => {
            // `act_water_punch` (`mario_actions_submerged.c:819-862`): 3 fases (`GRAB_PART1` ->
            // `GRAB_PART2` si falla, o `WATER_PICK_UP_OBJ` si agarró objeto/caparazón).
            if mario.forward_vel < 7.0 {
                mario.forward_vel += 1.0;
            }
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::update_swimming_yaw(&mut sw, mario.stick_x);
            water::update_swimming_pitch(&mut sw, mario.stick_y);
            water::update_swimming_speed(&mut sw, mario.action, buoyancy, water::MIN_SWIM_SPEED);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;
            mario.water_head_pitch =
                moving::approach_s32(i32::from(mario.water_head_pitch), 0, 0x200, 0x200) as i16;

            mario.action_timer = mario.action_timer.saturating_add(1);
            match mario.action_state {
                0 => {
                    mario.set_animation(anim::WATER_GRAB_OBJ_PART1);
                    let fin =
                        if super::animation::anim_metadata(anim::WATER_GRAB_OBJ_PART1).is_some() {
                            mario.is_anim_at_end()
                        } else {
                            mario.action_timer >= 14
                        };
                    if fin {
                        mario.action_timer = 0;
                        mario.action_state = if mario.held.is_some() || mario.riding_shell {
                            2
                        } else {
                            1
                        };
                    }
                }
                1 => {
                    mario.set_animation(anim::WATER_GRAB_OBJ_PART2);
                    let fin =
                        if super::animation::anim_metadata(anim::WATER_GRAB_OBJ_PART2).is_some() {
                            mario.is_anim_at_end()
                        } else {
                            mario.action_timer >= 14
                        };
                    if fin {
                        mario.set_action(water::ids::WATER_ACTION_END);
                        return Some(true);
                    }
                }
                _ => {
                    mario.set_animation(anim::WATER_PICK_UP_OBJ);
                    let fin = if super::animation::anim_metadata(anim::WATER_PICK_UP_OBJ).is_some()
                    {
                        mario.is_anim_at_end()
                    } else {
                        mario.action_timer >= 14
                    };
                    if fin {
                        if mario.riding_shell {
                            mario.set_action(c::ACT_WATER_SHELL_SWIMMING);
                        } else {
                            mario.set_action(water::ids::WATER_ACTION_END);
                        }
                        return Some(true);
                    }
                }
            }
            Some(false)
        }
        c::ACT_CAUGHT_IN_WHIRLPOOL => {
            mario.set_animation(anim::DROWNING_PART1);
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(0x1800));
            mario.pos.y -= 4.0;
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.vel.y = 18.0;
                mario.set_action(water::ids::FLUTTER_KICK);
                return Some(true);
            }
            if mario.pos.y <= mario.floor_height + 10.0 {
                mario.health = 0;
                mario.set_action(c::ACT_WATER_DEATH);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_DROWNING => {
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::stationary_slow_down(&mut sw, buoyancy);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;

            mario.action_timer = mario.action_timer.saturating_add(1);
            mario.set_animation(if mario.action_timer < 36 {
                anim::DROWNING_PART1
            } else {
                anim::DROWNING_PART2
            });
            if mario.action_timer >= 72 {
                mario.set_action(c::ACT_WATER_DEATH);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_WATER_DEATH => {
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::stationary_slow_down(&mut sw, buoyancy);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;

            mario.set_animation(anim::WATER_DYING);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer == 42 {
                let _ = mario
                    .warp
                    .trigger(crate::level::warp::WarpOp::Death, mario.num_lives);
            }
            Some(false)
        }
        c::ACT_BACKWARD_WATER_KB | c::ACT_FORWARD_WATER_KB | c::ACT_WATER_SHOCKED => {
            let buoyancy = water::get_buoyancy(
                mario.action,
                mario.water_level,
                mario.pos.y,
                mario.metal_cap,
            );
            let mut sw = mario.to_swim_state();
            water::stationary_slow_down(&mut sw, buoyancy);
            mario.apply_swim_state(sw);
            let mut ws = water::WaterStepState {
                pos: mario.pos,
                vel: mario.vel,
                floor: mario.floor,
                floor_height: mario.floor_height,
            };
            let _ = water::perform_water_step(&mut ws, grid, mario.water_level);
            mario.pos = ws.pos;
            mario.vel = ws.vel;
            mario.floor = ws.floor;
            mario.floor_height = ws.floor_height;

            mario.set_animation(anim::BACKWARDS_WATER_KB);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer >= 22 {
                let next = if mario.health < 0x100 {
                    c::ACT_WATER_DEATH
                } else {
                    water::ids::WATER_IDLE
                };
                mario.set_action(next);
                return Some(true);
            }
            Some(false)
        }
        _ => None,
    }
}

/// Despacha las acciones de escena extendidas (`STAR_DANCE_*`, `SQUISHED`, `SHOCKED`, `PUTTING_ON_CAP`,
/// `READING_SIGN`, `READING_NPC_DIALOG`, `EMERGE_FROM_PIPE`, `JUMBO_STAR_CUTSCENE`).
pub fn try_step_extended_cutscene(
    mario: &mut MarioState,
    grid: &SpatialCollisionGrid,
) -> Option<bool> {
    use catalog as c;
    match mario.action {
        c::ACT_DISAPPEARED => {
            mario.visible = false;
            mario.stop_and_stick_to_floor();
            Some(false)
        }
        c::ACT_TELEPORT_FADE_OUT => {
            mario.set_animation(anim::FIRST_PERSON);
            mario.stop_and_stick_to_floor();
            mario.action_timer = mario.action_timer.saturating_add(1);
            Some(false)
        }
        c::ACT_FALL_AFTER_STAR_GRAB => {
            mario.set_animation(anim::GENERAL_FALL);
            step_simple_air_to_land(
                mario,
                grid,
                if mario.action_arg == 1 {
                    c::ACT_STAR_DANCE_NO_EXIT
                } else {
                    c::ACT_STAR_DANCE_EXIT
                },
            )
        }
        c::ACT_STAR_DANCE_EXIT | c::ACT_STAR_DANCE_NO_EXIT | c::ACT_STAR_DANCE_WATER => {
            let es_agua = mario.action == c::ACT_STAR_DANCE_WATER;
            let sale_del_nivel =
                mario.action == c::ACT_STAR_DANCE_EXIT || (es_agua && mario.action_arg == 0);
            mario.set_animation(if es_agua {
                anim::WATER_STAR_DANCE
            } else {
                anim::STAR_DANCE
            });
            if !es_agua {
                mario.stop_and_stick_to_floor();
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            if sale_del_nivel {
                // `act_star_dance` (`mario_actions_cutscene.c:590`, `ES1-06` / `ES2-30` / `JEF-25`):
                // Mario permanece en el baile hasta que el warp al Castillo se ejecuta, sin quedar libre.
                if mario.action_timer == 72 {
                    let _ = mario
                        .warp
                        .trigger(crate::level::warp::WarpOp::StarExit, mario.num_lives);
                }
                return Some(false);
            }
            if mario.action_timer >= 72 {
                mario.set_action(if es_agua {
                    water::ids::WATER_IDLE
                } else {
                    actions::ACT_IDLE
                });
                return Some(true);
            }
            Some(false)
        }
        c::ACT_READING_NPC_DIALOG | c::ACT_READING_SIGN | c::ACT_WAITING_FOR_DIALOG => {
            mario.set_animation(anim::FIRST_PERSON);
            if mario.dialog_id < 0 && mario.action_timer > 10 {
                mario.time_stop = false;
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            Some(false)
        }
        c::ACT_PUTTING_ON_CAP => {
            mario.set_animation(anim::PUT_CAP_ON);
            mario.cap_on_head = true;
            mario.cap_in_hand = false;
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() || mario.action_timer >= 24 {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_SQUISHED | c::ACT_SHOCKED => {
            mario.set_animation(if mario.action == c::ACT_SHOCKED {
                anim::SHOCKED
            } else {
                anim::A_POSE
            });
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer >= 30 {
                mario.set_action(actions::ACT_IDLE);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_HEAD_STUCK_IN_GROUND | c::ACT_BUTT_STUCK_IN_GROUND | c::ACT_FEET_STUCK_IN_GROUND => {
            let a = match mario.action {
                c::ACT_HEAD_STUCK_IN_GROUND => anim::HEAD_STUCK_IN_GROUND,
                c::ACT_BUTT_STUCK_IN_GROUND => anim::BOTTOM_STUCK_IN_GROUND,
                _ => anim::LEGS_STUCK_IN_GROUND,
            };
            mario.set_animation(a);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 || mario.action_timer >= 36 {
                mario.vel.y = 28.0;
                mario.set_action(actions::ACT_JUMP);
                return Some(true);
            }
            Some(false)
        }
        c::ACT_EMERGE_FROM_PIPE | c::ACT_BBH_ENTER_JUMP => {
            mario.set_animation(anim::SINGLE_JUMP);
            if mario.action_timer == 0 {
                mario.vel.y = 46.0;
                mario.forward_vel = 14.0;
            }
            mario.action_timer = mario.action_timer.saturating_add(1);
            step_simple_air_to_land(mario, grid, actions::ACT_JUMP_LAND)
        }
        c::ACT_JUMBO_STAR_CUTSCENE
        | c::ACT_END_PEACH_CUTSCENE
        | c::ACT_CREDITS_CUTSCENE
        | c::ACT_END_WAVING_CUTSCENE => {
            mario.set_animation(anim::CREDITS_WAVING);
            mario.action_timer = mario.action_timer.saturating_add(1);
            Some(false)
        }
        _ => None,
    }
}

/// Despacha el grupo `ACT_GROUP_AUTOMATIC` (`0x140`: mástiles/árboles + pino, rejillas de techo,
/// cornisas, cañón, tornado y agarre).
pub fn step_automatic_group(mario: &mut MarioState, grid: &SpatialCollisionGrid) -> bool {
    use catalog as c;
    mario.vel = Vec3f::ZERO;
    mario.forward_vel = 0.0;

    match mario.action {
        c::ACT_GRAB_POLE_SLOW => {
            if set_pole_position(mario, grid, 0.0) {
                mario.set_animation(anim::GRAB_POLE_SHORT);
                if mario.is_anim_at_end() {
                    mario.set_action(c::ACT_HOLDING_POLE);
                }
            }
            false
        }
        c::ACT_GRAB_POLE_FAST => {
            let giro = mario.pole.map_or(0, |p| p.vel_yaw);
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(giro as i16));
            let giro = giro * 8 / 10;
            if let Some(p) = mario.pole.as_mut() {
                p.vel_yaw = giro;
            }
            if set_pole_position(mario, grid, 0.0) {
                if giro > 0x800 {
                    mario.set_animation(anim::GRAB_POLE_SWING_PART1);
                } else {
                    mario.set_animation(anim::GRAB_POLE_SWING_PART2);
                    if mario.is_anim_at_end() {
                        if let Some(p) = mario.pole.as_mut() {
                            p.vel_yaw = 0;
                        }
                        mario.set_action(c::ACT_HOLDING_POLE);
                    }
                }
            }
            false
        }
        c::ACT_HOLDING_POLE => {
            if (mario.input & stationary::input_flags::Z_PRESSED) != 0 || mario.health < 0x100 {
                mario.forward_vel = -2.0;
                mario.set_action(super::knockback::ids::SOFT_BONK);
                return true;
            }
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(i16::MIN));
                mario.set_action(actions::ACT_WALL_KICK_AIR);
                return true;
            }
            let Some(mut p) = mario.pole else {
                mario.set_action(actions::ACT_FREEFALL);
                return true;
            };
            if mario.stick_y > 16.0 {
                if p.pos < p.alto - 100.0 - 0.4 {
                    mario.set_action(c::ACT_CLIMBING_POLE);
                    return true;
                }
                if !p.gigante && mario.stick_y > 50.0 {
                    mario.set_action(c::ACT_TOP_OF_POLE_TRANSITION);
                    return true;
                }
            }
            if mario.stick_y < -16.0 {
                p.vel_yaw = (p.vel_yaw - (mario.stick_y * 2.0) as i32).min(0x1000);
                mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(p.vel_yaw as i16));
                p.pos -= (p.vel_yaw / 0x100) as f32;
            } else {
                p.vel_yaw = 0;
                let giro = (mario.stick_x * 16.0) as i16;
                mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_sub(giro));
            }
            mario.pole = Some(p);
            if set_pole_position(mario, grid, 0.0) {
                mario.set_animation(anim::IDLE_ON_POLE);
            }
            false
        }
        c::ACT_CLIMBING_POLE => {
            if mario.health < 0x100 {
                mario.forward_vel = -2.0;
                mario.set_action(super::knockback::ids::SOFT_BONK);
                return true;
            }
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(i16::MIN));
                mario.set_action(actions::ACT_WALL_KICK_AIR);
                return true;
            }
            if mario.stick_y < 8.0 {
                mario.set_action(c::ACT_HOLDING_POLE);
                return true;
            }
            if let Some(p) = mario.pole.as_mut() {
                p.pos += mario.stick_y / 8.0;
                p.vel_yaw = 0;
            }
            let dif = mario.camera_yaw.wrapping_sub(mario.face_angle.0 .0);
            let resto = moving::approach_s32(i32::from(dif), 0, 0x400, 0x400) as i16;
            mario.face_angle.0 = Angle(mario.camera_yaw.wrapping_sub(resto));
            if set_pole_position(mario, grid, 0.0) {
                mario.set_animation(anim::CLIMB_UP_POLE);
            }
            false
        }
        c::ACT_TOP_OF_POLE_TRANSITION => {
            if mario.action_arg == 0 {
                mario.set_animation(anim::START_HANDSTAND);
                if mario.is_anim_at_end() {
                    mario.set_action(c::ACT_TOP_OF_POLE);
                    return true;
                }
            } else {
                mario.set_animation(anim::RETURN_FROM_HANDSTAND);
                if mario.anim.frame <= 0 {
                    mario.set_action(c::ACT_HOLDING_POLE);
                    return true;
                }
            }
            let dy = f32::from(mario.return_mario_anim_y_translation());
            set_pole_position(mario, grid, dy);
            false
        }
        c::ACT_TOP_OF_POLE => {
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 {
                mario.set_action(c::ACT_TOP_OF_POLE_JUMP);
                return true;
            }
            if mario.stick_y < -16.0 {
                mario.set_action_with_arg(c::ACT_TOP_OF_POLE_TRANSITION, 1);
                return true;
            }
            let giro = (mario.stick_x * 16.0) as i16;
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_sub(giro));
            mario.set_animation(anim::HANDSTAND_IDLE);
            let dy = f32::from(mario.return_mario_anim_y_translation());
            set_pole_position(mario, grid, dy);
            false
        }
        c::ACT_START_HANGING | c::ACT_HANGING | c::ACT_HANG_MOVING => {
            if (mario.input & stationary::input_flags::A_DOWN) == 0
                || (mario.input & stationary::input_flags::Z_PRESSED) != 0
            {
                mario.set_action(actions::ACT_FREEFALL);
                return true;
            }
            if mario.intended_mag > 2.0 {
                mario.action = c::ACT_HANG_MOVING;
                mario.set_animation(anim::MOVE_ON_WIRE_NET_RIGHT);
                let dyaw = mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0);
                let step_yaw = i32::from(dyaw).clamp(-0x800, 0x800) as i16;
                mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(step_yaw));
                let speed = (mario.intended_mag * 0.25).min(4.0);
                let nx = mario.pos.x + sins(mario.face_angle.0 .0) * speed;
                let nz = mario.pos.z + coss(mario.face_angle.0 .0) * speed;
                let next_ceil = grid.find_ceil(Vec3f::new(nx, mario.floor_height + 80.0, nz));
                if let Some(ch) = next_ceil {
                    let es_rejilla = grid
                        .surface(ch.surface)
                        .is_some_and(|s| s.surface_type == crate::collision::SurfaceType::HANGABLE);
                    if !es_rejilla {
                        mario.set_action(actions::ACT_FREEFALL);
                        return true;
                    }
                    mario.pos.x = nx;
                    mario.pos.z = nz;
                    mario.pos.y = ch.height - 160.0;
                } else {
                    mario.set_action(actions::ACT_FREEFALL);
                    return true;
                }
            } else {
                mario.action = c::ACT_HANGING;
                mario.set_animation(anim::HANG_ON_CEILING);
            }
            false
        }
        c::ACT_LEDGE_GRAB => {
            let has_space = mario.ceil_height - mario.floor_height >= 160.0;
            if mario.action_timer < 10 {
                mario.action_timer += 1;
            }
            if mario.floor_info.normal_y < 0.906_307_8
                || (mario.input
                    & (stationary::input_flags::Z_PRESSED | stationary::input_flags::OFF_FLOOR))
                    != 0
            {
                return let_go_of_ledge(mario, grid);
            }
            if (mario.input & stationary::input_flags::A_PRESSED) != 0 && has_space {
                mario.set_action(c::ACT_LEDGE_CLIMB_FAST);
                return true;
            }
            if mario.action_timer == 10
                && (mario.input & stationary::input_flags::NONZERO_ANALOG) != 0
            {
                let dyaw = mario.intended_yaw.0.wrapping_sub(mario.face_angle.0 .0);
                if (-0x4000..=0x4000).contains(&dyaw) {
                    if has_space {
                        mario.set_action(c::ACT_LEDGE_CLIMB_SLOW_1);
                        return true;
                    }
                } else {
                    return let_go_of_ledge(mario, grid);
                }
            }
            let back_yaw = mario.face_angle.0 .0.wrapping_add(-0x8000_i32 as i16);
            let probe = Vec3f::new(
                mario.pos.x + 30.0 * sins(back_yaw),
                mario.pos.y,
                mario.pos.z + 30.0 * coss(back_yaw),
            );
            let behind_h = grid
                .find_floor(probe)
                .map_or(step::FLOOR_LOWER_LIMIT, |h| h.height);
            if has_space && mario.pos.y - behind_h < 100.0 {
                mario.set_action(c::ACT_LEDGE_CLIMB_FAST);
                return true;
            }
            mario.pos.y = mario.floor_height;
            mario.set_animation(anim::IDLE_ON_LEDGE);
            false
        }
        c::ACT_LEDGE_CLIMB_DOWN => {
            mario.pos.y = mario.floor_height;
            mario.set_animation(anim::CLIMB_DOWN_LEDGE);
            if mario.is_anim_at_end() {
                mario.set_action_with_arg(c::ACT_LEDGE_GRAB, 1);
            }
            false
        }
        c::ACT_LEDGE_CLIMB_SLOW_1 | c::ACT_LEDGE_CLIMB_SLOW_2 => {
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                return let_go_of_ledge(mario, grid);
            }
            if mario.action_timer >= 28
                && (mario.input
                    & (stationary::input_flags::NONZERO_ANALOG
                        | stationary::input_flags::A_PRESSED
                        | stationary::input_flags::OFF_FLOOR
                        | stationary::input_flags::ABOVE_SLIDE))
                    != 0
            {
                climb_up_ledge(mario);
                let ctx = stationary::StationaryContext {
                    input: mario.input,
                    floor_normal_y: mario.floor_info.normal_y,
                    intended_yaw: mario.intended_yaw.0,
                };
                return mario.apply_common_exits(stationary::check_common_action_exits(&ctx));
            }
            mario.pos.y = mario.floor_height;
            let frame = mario.set_animation(anim::SLOW_LEDGE_GRAB).unwrap_or(0);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if frame == 17 {
                mario.action = c::ACT_LEDGE_CLIMB_SLOW_2;
            }
            if mario.is_anim_at_end() {
                mario.set_action(actions::ACT_IDLE);
                climb_up_ledge(mario);
            }
            false
        }
        c::ACT_LEDGE_CLIMB_FAST => {
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                return let_go_of_ledge(mario, grid);
            }
            mario.pos.y = mario.floor_height;
            mario.set_animation(anim::FAST_LEDGE_GRAB);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() {
                mario.set_action(actions::ACT_IDLE);
                climb_up_ledge(mario);
            }
            false
        }
        c::ACT_TORNADO_TWIRLING => {
            mario.set_animation(anim::TWIRL);
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(0x2000));
            mario.pos.y += 22.0;
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer >= 55 {
                mario.vel.y = 32.0;
                mario.set_action(c::ACT_TWIRLING);
                return true;
            }
            false
        }
        c::ACT_IN_CANNON | c::ACT_GRABBED => {
            mario.visible = mario.action != c::ACT_IN_CANNON;
            false
        }
        _ => {
            mario.set_action(actions::ACT_IDLE);
            true
        }
    }
}

fn climb_up_ledge(mario: &mut MarioState) {
    mario.set_animation(anim::IDLE_HEAD_LEFT);
    mario.pos.x += 14.0 * sins(mario.face_angle.0 .0);
    mario.pos.z += 14.0 * coss(mario.face_angle.0 .0);
}

fn let_go_of_ledge(mario: &mut MarioState, grid: &SpatialCollisionGrid) -> bool {
    mario.vel.y = 0.0;
    mario.forward_vel = -8.0;
    mario.pos.x -= 60.0 * sins(mario.face_angle.0 .0);
    mario.pos.z -= 60.0 * coss(mario.face_angle.0 .0);
    let floor_h = grid
        .find_floor(mario.pos)
        .map_or(step::FLOOR_LOWER_LIMIT, |h| h.height);
    if floor_h < mario.pos.y - 100.0 {
        mario.pos.y -= 100.0;
    } else {
        mario.pos.y = floor_h;
    }
    let mut mv = mario.to_move_state();
    moving::set_forward_vel(&mut mv, -8.0);
    mario.apply_move_state(mv);
    mario.set_action(super::knockback::ids::SOFT_BONK);
    true
}

/// Despacha el grupo `ACT_GROUP_OBJECT` (`0x180`: combo `Puñetazo -> Puñetazo -> Patada`, recoger,
/// dejar y lanzar objetos ligeros/pesados, y agarrar/girar/lanzar a Bowser por la cola).
pub fn step_object_group(mario: &mut MarioState, grid: &SpatialCollisionGrid) -> bool {
    use catalog as c;
    match mario.action {
        c::ACT_PUNCHING => {
            // `act_punching` + `mario_update_punch_sequence` (`mario_actions_object.c:149-174`).
            const PUNCH_VELS: [f32; 8] = [0.0, 1.0, 1.0, 2.0, 3.0, 5.0, 7.0, 10.0];
            if (mario.input & stationary::input_flags::STOMPED) != 0 {
                mario.held = None;
                mario.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                return true;
            }
            let exits = stationary::input_flags::NONZERO_ANALOG
                | stationary::input_flags::A_PRESSED
                | stationary::input_flags::OFF_FLOOR
                | stationary::input_flags::ABOVE_SLIDE;
            if (mario.input & exits) != 0 {
                let ctx = stationary::StationaryContext {
                    input: mario.input,
                    floor_normal_y: mario.floor_info.normal_y,
                    intended_yaw: mario.intended_yaw.0,
                };
                return mario.apply_common_exits(stationary::check_common_action_exits(&ctx));
            }
            if mario.action_state == 0 && (mario.input & stationary::input_flags::A_DOWN) != 0 {
                mario.set_action(super::jumps::ids::JUMP_KICK);
                return true;
            }
            mario.action_state = 1;
            if mario.action_arg == 0 {
                mario.action_timer = 7;
            }
            let fwd = PUNCH_VELS[(mario.action_timer as usize).min(7)];
            if mario.action_timer > 0 {
                mario.action_timer -= 1;
            }
            let mut mv = mario.to_move_state();
            moving::set_forward_vel(&mut mv, fwd);
            mario.apply_move_state(mv);
            let prev_act = mario.action;
            if mario.update_punch_sequence(grid) {
                return true;
            }
            if mario.action != prev_act {
                return false;
            }
            let mut st = mario.to_step_state();
            let res = step::perform_ground_step(&mut st, grid);
            mario.apply_step_state(st);
            if res == step::GroundStep::LeftGround {
                mario.set_action(actions::ACT_FREEFALL);
            }
            false
        }
        c::ACT_PICKING_UP | c::ACT_DIVE_PICKING_UP => {
            if (mario.input & stationary::input_flags::STOMPED) != 0 {
                mario.held = None;
                mario.set_action(stationary::ids::SHOCKWAVE_BOUNCE);
                return true;
            }
            if (mario.input & stationary::input_flags::OFF_FLOOR) != 0 {
                mario.held = None;
                mario.set_action(actions::ACT_FREEFALL);
                return true;
            }
            mario.set_animation(if mario.held.is_some_and(holding::Carry::is_heavy) {
                anim::GRAB_HEAVY_OBJECT
            } else {
                anim::PICK_UP_LIGHT_OBJ
            });
            let _ = mario.stationary_ground_step(grid);
            mario.action_timer = mario.action_timer.saturating_add(1);
            let min_frames = if mario.action == c::ACT_DIVE_PICKING_UP {
                20
            } else {
                13
            };
            if mario.is_anim_at_end() || mario.action_timer >= min_frames {
                let next = if mario.held.is_some_and(holding::Carry::is_heavy) {
                    c::ACT_HOLD_HEAVY_IDLE
                } else {
                    c::ACT_HOLD_IDLE
                };
                mario.set_action(next);
                return true;
            }
            false
        }
        c::ACT_PLACING_DOWN | c::ACT_STOMACH_SLIDE_STOP => {
            mario.set_animation(anim::PLACE_LIGHT_OBJ);
            let _ = mario.stationary_ground_step(grid);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.action_timer == 8 {
                // `action_state = 1` avisa a `ObjectPool` para posar el objeto frente a Mario (`MAS-01`).
                mario.action_state = 1;
            }
            if mario.is_anim_at_end() || mario.action_timer >= 14 {
                mario.held = None;
                mario.set_action(actions::ACT_IDLE);
                return true;
            }
            false
        }
        c::ACT_THROWING | c::ACT_HEAVY_THROW => {
            let es_pesado = mario.action == c::ACT_HEAVY_THROW;
            mario.set_animation(if es_pesado {
                anim::HEAVY_THROW
            } else {
                anim::GROUND_THROW
            });
            let _ = mario.stationary_ground_step(grid);
            mario.action_timer = mario.action_timer.saturating_add(1);
            let release_frame = if es_pesado { 13 } else { 7 };
            if mario.action_timer == release_frame {
                // `action_state = 2` avisa a `ObjectPool` para lanzar el objeto con velocidad (`MAS-01`).
                mario.action_state = 2;
            }
            if mario.is_anim_at_end() || mario.action_timer >= 18 {
                mario.held = None;
                mario.set_action(actions::ACT_IDLE);
                return true;
            }
            false
        }
        c::ACT_PICKING_UP_BOWSER => {
            mario.set_animation(anim::GRAB_BOWSER);
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() || mario.action_timer >= 18 {
                mario.action_state = 0;
                mario.angle_vel_yaw = 0;
                mario.set_action(c::ACT_HOLDING_BOWSER);
                return true;
            }
            false
        }
        c::ACT_HOLDING_BOWSER => {
            // Giro analógico de la cola de Bowser: rotar el stick acumula velocidad angular `angle_vel_yaw`.
            let spin_push = if mario.intended_mag > 6.0 {
                0x160_i32
            } else {
                -0x60_i32
            };
            let next_vel = (i32::from(mario.angle_vel_yaw) + spin_push).clamp(0, 0x1400) as i16;
            mario.angle_vel_yaw = next_vel;
            mario.face_angle.0 = Angle(mario.face_angle.0 .0.wrapping_add(next_vel));
            mario.set_animation(if next_vel > 0x180 {
                anim::SWINGING_BOWSER
            } else {
                anim::HOLDING_BOWSER
            });
            if (mario.input & stationary::input_flags::B_PRESSED) != 0 && next_vel > 0x300 {
                mario.set_action(c::ACT_RELEASING_BOWSER);
                return true;
            }
            false
        }
        c::ACT_RELEASING_BOWSER => {
            mario.set_animation(anim::RELEASE_BOWSER);
            mario.held = None;
            mario.angle_vel_yaw = 0;
            mario.action_timer = mario.action_timer.saturating_add(1);
            if mario.is_anim_at_end() || mario.action_timer >= 20 {
                mario.set_action(actions::ACT_IDLE);
                return true;
            }
            false
        }
        _ => {
            mario.set_action(actions::ACT_IDLE);
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{Surface, SurfaceType};

    fn suelo() -> [Surface; 1] {
        [Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("plano")]
    }

    #[test]
    fn vuelo_wing_cap_cambia_rumbo_y_aterriza_en_dive_slide() {
        let arr = suelo();
        let grid = SpatialCollisionGrid::new(&arr);
        let mut mario = MarioState::new(Vec3f::new(0.0, 120.0, 0.0));
        mario.wing_cap = true;
        mario.forward_vel = 38.0;
        mario.set_action(catalog::ACT_FLYING);
        mario.stick_y = 60.0; // picado hacia abajo

        for _ in 0..25 {
            mario.step(&grid);
            if mario.action != catalog::ACT_FLYING {
                break;
            }
        }
        assert_eq!(mario.action, sliding::ids::DIVE_SLIDE);
    }

    #[test]
    fn escalada_mastil_hace_el_pino_y_salta() {
        let arr = suelo();
        let grid = SpatialCollisionGrid::new(&arr);
        let mut mario = MarioState::new(Vec3f::new(0.0, 80.0, 0.0));
        mario.set_action(catalog::ACT_TOP_OF_POLE);
        // Con A recién pulsada, el mando también da A mantenida: sin ella el salto se corta a un cuarto.
        mario.input = stationary::input_flags::A_PRESSED | stationary::input_flags::A_DOWN;
        mario.step(&grid);
        assert_eq!(mario.action, catalog::ACT_TOP_OF_POLE_JUMP);
        assert!(mario.vel.y > 40.0);
    }

    #[test]
    fn bowser_cola_acumula_giro_y_lanza_con_b() {
        let arr = suelo();
        let grid = SpatialCollisionGrid::new(&arr);
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.set_action(catalog::ACT_HOLDING_BOWSER);
        mario.intended_mag = 32.0;
        for _ in 0..10 {
            mario.step(&grid);
        }
        assert!(mario.angle_vel_yaw > 0x400);
        mario.input = stationary::input_flags::B_PRESSED;
        mario.step(&grid);
        assert_eq!(mario.action, catalog::ACT_RELEASING_BOWSER);
    }

    #[test]
    fn vuelo_wing_cap_roza_techo_inclinado_sin_knockback_y_choca_contra_pared_real() {
        // Techo empinado (`normal.y < -0.5` -> `perform_air_step` devuelve `AirStep::HitWall` con `wall == None`).
        let techo = Surface::from_f32(
            Vec3f::new(-800.0, 220.0, -800.0),
            Vec3f::new(800.0, 220.0, -800.0),
            Vec3f::new(0.0, 120.0, 800.0),
            SurfaceType::DEFAULT,
        )
        .expect("techo");
        let arr = [suelo()[0], techo];
        let grid = SpatialCollisionGrid::new(&arr);

        let mut mario = MarioState::new(Vec3f::new(0.0, 100.0, 0.0));
        mario.wing_cap = true;
        mario.forward_vel = 36.0;
        mario.face_angle.1 = Angle(0x1800);
        mario.set_action(catalog::ACT_FLYING);

        for _ in 0..8 {
            mario.step(&grid);
        }
        assert_eq!(
            mario.action,
            catalog::ACT_FLYING,
            "rozar un techo inclinado en TotWC no debe derribar a Mario con BACKWARD_AIR_KB"
        );
    }

    #[test]
    fn quicksand_jump_land_eleva_seis_cuadros_y_entra_en_in_quicksand() {
        let arena = [Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::QUICKSAND,
        )
        .expect("arena")];
        let grid = SpatialCollisionGrid::new(&arena);
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.quicksand_depth = 18.0;
        mario.forward_vel = 20.0;
        mario.set_action(catalog::ACT_QUICKSAND_JUMP_LAND);

        mario.step(&grid);
        assert!(
            mario.quicksand_depth < 18.0,
            "los primeros 6 cuadros deben elevar a Mario fuera de la arena en vez de hundirlo +4"
        );
        // `action_state == 0` eleva 6 cuadros hasta `1.1`; en el 7º activa `action_state = 1`,
        // que hunde `+1/cuadro` durante 10 cuadros más hasta `11.1 >= 11.0 -> ACT_IN_QUICKSAND`.
        for _ in 0..18 {
            mario.step(&grid);
            if mario.action == catalog::ACT_IN_QUICKSAND {
                break;
            }
        }
        assert_eq!(mario.action, catalog::ACT_IN_QUICKSAND);
    }
}
