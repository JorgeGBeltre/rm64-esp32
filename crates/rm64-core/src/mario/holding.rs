//! Llevar objetos en brazos: las variantes «con objeto» de las acciones normales.
//!
//! Reimplementación del comportamiento de las acciones `ACT_HOLD_*` repartidas por
//! `mario_actions_*.c`, más `mario_drop_held_object` (`game/interaction.c:295`) y
//! `check_common_hold_action_exits` (`game/mario.c`). Ver ADR-002.
//!
//! # No es un modificador, son treinta acciones
//!
//! Llevar algo en brazos **no** es una bandera que cambie una animación: cada acción tiene
//! su gemela con identificador propio, y el juego cambia de una a otra al coger y soltar.
//! Eso significa que la física es la misma pero las transiciones no: una acción con objeto
//! solo puede ir a otras acciones con objeto.
//!
//! # El desfase no es uniforme, y por eso hay tabla
//!
//! Es tentador deducir la variante sumando uno al identificador. Funciona en el agua, pero
//! **no en el resto**: caminar suma dos, la brazada suma tres, y estar parado cambia hasta
//! las banderas. Una regla aritmética acertaría en unos casos y fallaría callando en otros.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use crate::objects::ObjectId;

/// Identificadores de las acciones con objeto, verificados contra `include/sm64.h`.
pub mod ids {
    /// Jadear con objeto. No se usa. `include/sm64.h:180`.
    pub const PANTING_UNUSED: u32 = 0x0800_0206;
    /// Parado con objeto. `include/sm64.h:181`.
    pub const IDLE: u32 = 0x0800_0207;
    /// Parado con objeto pesado. `include/sm64.h:182`.
    pub const HEAVY_IDLE: u32 = 0x0800_0208;
    /// Parada de aterrizaje con objeto. `include/sm64.h:201`.
    pub const JUMP_LAND_STOP: u32 = 0x0800_0234;
    /// Parada de caída con objeto. `include/sm64.h:202`.
    pub const FREEFALL_LAND_STOP: u32 = 0x0800_0235;
    /// Parada de deslizamiento con objeto. `include/sm64.h:211`.
    pub const BUTT_SLIDE_STOP: u32 = 0x0800_043F;
    /// Caminar con objeto. `include/sm64.h:215`.
    pub const WALKING: u32 = 0x0000_0442;
    /// Caminar con objeto pesado. `include/sm64.h:220`.
    pub const HEAVY_WALKING: u32 = 0x0000_0447;
    /// Decelerar con objeto. `include/sm64.h:224`.
    pub const DECELERATING: u32 = 0x0000_044B;
    /// Empezar a deslizarse con objeto. `include/sm64.h:226`.
    pub const BEGIN_SLIDING: u32 = 0x0000_0051;
    /// Deslizarse sentado con objeto. `include/sm64.h:229`.
    pub const BUTT_SLIDE: u32 = 0x0084_0454;
    /// Deslizarse boca abajo con objeto. `include/sm64.h:230`.
    pub const STOMACH_SLIDE: u32 = 0x008C_0455;
    /// Aterrizaje de salto con objeto. `include/sm64.h:247`.
    pub const JUMP_LAND: u32 = 0x0000_0474;
    /// Aterrizaje de caída con objeto. `include/sm64.h:248`.
    pub const FREEFALL_LAND: u32 = 0x0000_0475;
    /// Saltar con objeto. `include/sm64.h:275`.
    pub const JUMP: u32 = 0x0300_08A0;
    /// Caer con objeto. `include/sm64.h:276`.
    pub const FREEFALL: u32 = 0x0100_08A1;
    /// Deslizarse por el aire con objeto. `include/sm64.h:277`.
    pub const BUTT_SLIDE_AIR: u32 = 0x0100_08A2;
    /// Salir del agua saltando con objeto. `include/sm64.h:278`.
    pub const WATER_JUMP: u32 = 0x0100_08A3;
    /// Flotar con objeto. `include/sm64.h:304`.
    pub const WATER_IDLE: u32 = 0x3800_22C1;
    /// Final de acción acuática con objeto. `include/sm64.h:306`.
    pub const WATER_ACTION_END: u32 = 0x3000_22C3;
    /// Brazada con objeto. `include/sm64.h:315`.
    pub const BREASTSTROKE: u32 = 0x3000_24D3;
    /// Final de brazada con objeto. `include/sm64.h:316`.
    pub const SWIMMING_END: u32 = 0x3000_24D4;
    /// Pataleo con objeto. `include/sm64.h:317`.
    pub const FLUTTER_KICK: u32 = 0x3000_24D5;
    /// De pie en el fondo con objeto. `include/sm64.h:324`.
    pub const METAL_WATER_STANDING: u32 = 0x0800_42F1;
    /// Andar por el fondo con objeto. `include/sm64.h:326`.
    pub const METAL_WATER_WALKING: u32 = 0x0000_44F3;
    /// Caer en el agua con objeto. `include/sm64.h:328`.
    pub const METAL_WATER_FALLING: u32 = 0x0000_42F5;
    /// Aterrizaje de caída en el agua con objeto. `include/sm64.h:330`.
    pub const METAL_WATER_FALL_LAND: u32 = 0x0000_42F7;
}

/// Qué lleva Mario en brazos.
///
/// # Ligero y pesado no son lo mismo
///
/// Un objeto pesado tiene sus propias acciones —estar de pie y caminar— y **no se puede
/// saltar con él**. Es la diferencia entre llevar un Bob-omb y llevar a Bowser por la cola.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    /// Objeto ligero: casi todas las acciones tienen variante.
    Light(ObjectId),
    /// Objeto pesado: solo estar de pie y caminar.
    Heavy(ObjectId),
}

impl Carry {
    /// Qué objeto es.
    #[must_use]
    pub const fn id(self) -> ObjectId {
        match self {
            Self::Light(o) | Self::Heavy(o) => o,
        }
    }

    /// Si pesa.
    #[must_use]
    pub const fn is_heavy(self) -> bool {
        matches!(self, Self::Heavy(_))
    }
}

/// Correspondencia entre una acción normal y su gemela con objeto.
#[derive(Clone, Copy, Debug)]
pub struct HoldPair {
    /// La acción sin objeto.
    pub bare: u32,
    /// La acción con objeto ligero.
    pub held: u32,
}

/// Las parejas de acción con y sin objeto.
///
/// **Es una tabla y no una fórmula.** Los desfases entre el identificador base y el de la
/// variante son 1, 2, 3 y «ninguno» según el caso, así que cualquier regla aritmética
/// acertaría en unas y fallaría en silencio en otras.
pub const HOLD_PAIRS: [HoldPair; 21] = [
    HoldPair {
        bare: super::stationary::ids::IDLE,
        held: ids::IDLE,
    },
    HoldPair {
        bare: super::stationary::ids::JUMP_LAND_STOP,
        held: ids::JUMP_LAND_STOP,
    },
    HoldPair {
        bare: super::stationary::ids::FREEFALL_LAND_STOP,
        held: ids::FREEFALL_LAND_STOP,
    },
    HoldPair {
        bare: super::sliding::ids::BUTT_SLIDE_STOP,
        held: ids::BUTT_SLIDE_STOP,
    },
    HoldPair {
        bare: super::moving::ids::WALKING,
        held: ids::WALKING,
    },
    HoldPair {
        bare: super::moving::ids::DECELERATING,
        held: ids::DECELERATING,
    },
    HoldPair {
        bare: super::stationary::ids::BEGIN_SLIDING,
        held: ids::BEGIN_SLIDING,
    },
    HoldPair {
        bare: super::moving::ids::BUTT_SLIDE,
        held: ids::BUTT_SLIDE,
    },
    HoldPair {
        bare: super::sliding::ids::STOMACH_SLIDE,
        held: ids::STOMACH_SLIDE,
    },
    HoldPair {
        bare: super::moving::ids::JUMP_LAND,
        held: ids::JUMP_LAND,
    },
    HoldPair {
        bare: super::moving::ids::FREEFALL_LAND,
        held: ids::FREEFALL_LAND,
    },
    HoldPair {
        bare: super::jumps::ids::JUMP,
        held: ids::JUMP,
    },
    HoldPair {
        bare: super::jumps::ids::FREEFALL,
        held: ids::FREEFALL,
    },
    HoldPair {
        bare: super::sliding::ids::BUTT_SLIDE_AIR,
        held: ids::BUTT_SLIDE_AIR,
    },
    HoldPair {
        bare: super::water::ids::WATER_JUMP,
        held: ids::WATER_JUMP,
    },
    HoldPair {
        bare: super::water::ids::WATER_IDLE,
        held: ids::WATER_IDLE,
    },
    HoldPair {
        bare: super::water::ids::WATER_ACTION_END,
        held: ids::WATER_ACTION_END,
    },
    HoldPair {
        bare: super::water::ids::BREASTSTROKE,
        held: ids::BREASTSTROKE,
    },
    HoldPair {
        bare: super::water::ids::SWIMMING_END,
        held: ids::SWIMMING_END,
    },
    HoldPair {
        bare: super::water::ids::FLUTTER_KICK,
        held: ids::FLUTTER_KICK,
    },
    HoldPair {
        bare: super::water::metal::act::STANDING,
        held: ids::METAL_WATER_STANDING,
    },
];

/// La variante con objeto de una acción, si la tiene.
#[must_use]
pub fn held_variant(bare: u32) -> Option<u32> {
    HOLD_PAIRS.iter().find(|p| p.bare == bare).map(|p| p.held)
}

/// La acción sin objeto equivalente a una con objeto, si la tiene.
///
/// Es lo que hace falta al soltar: Mario vuelve a la acción normal equivalente en vez de
/// quedarse en una que ya no tiene sentido.
#[must_use]
pub fn bare_variant(held: u32) -> Option<u32> {
    HOLD_PAIRS.iter().find(|p| p.held == held).map(|p| p.bare)
}

/// Si una acción es de las que llevan objeto.
#[must_use]
pub fn is_holding_action(action: u32) -> bool {
    HOLD_PAIRS.iter().any(|p| p.held == action)
        || matches!(
            action,
            ids::HEAVY_IDLE
                | ids::HEAVY_WALKING
                | ids::METAL_WATER_WALKING
                | ids::METAL_WATER_FALLING
                | ids::METAL_WATER_FALL_LAND
                | ids::PANTING_UNUSED
        )
}

/// Qué acción de reposo corresponde según lo que Mario lleve.
///
/// Con un objeto pesado Mario no puede hacer casi nada: solo estar de pie y caminar, y su
/// acción de reposo es otra distinta de la de objeto ligero.
#[must_use]
pub fn idle_for(carry: Option<Carry>) -> u32 {
    match carry {
        None => super::stationary::ids::IDLE,
        Some(c) if c.is_heavy() => ids::HEAVY_IDLE,
        Some(_) => ids::IDLE,
    }
}

/// Qué acción de caminar corresponde según lo que Mario lleve.
#[must_use]
pub fn walking_for(carry: Option<Carry>) -> u32 {
    match carry {
        None => super::moving::ids::WALKING,
        Some(c) if c.is_heavy() => ids::HEAVY_WALKING,
        Some(_) => ids::WALKING,
    }
}

/// Salida común de las acciones de tierra **con objeto**.
///
/// Equivalente a `check_common_hold_action_exits`. Es la misma cadena que la de manos
/// libres, con los mismos cuatro flags y **el mismo orden**, pero cada destino es la
/// variante con objeto.
///
/// Que sean dos funciones gemelas en vez de una con un parámetro es lo que hace la
/// referencia, y tiene una consecuencia: si alguien añade un caso a una y no a la otra,
/// llevar algo en brazos deja de comportarse igual sin que nada lo avise.
#[must_use]
pub fn check_common_hold_action_exits(input: u16) -> Option<u32> {
    use super::stationary::input_flags as f;

    if input & f::A_PRESSED != 0 {
        return Some(ids::JUMP);
    }
    if input & f::OFF_FLOOR != 0 {
        return Some(ids::FREEFALL);
    }
    if input & f::NONZERO_ANALOG != 0 {
        return Some(ids::WALKING);
    }
    if input & f::ABOVE_SLIDE != 0 {
        return Some(ids::BEGIN_SLIDING);
    }
    None
}

/// Acción de sujetar y hacer girar a Bowser por la cola (`ACT_HOLDING_BOWSER`).
pub fn act_holding_bowser(mario: &mut super::MarioState, spin_speed: &mut i16) -> u32 {
    let stick_mag = mario.stick_x * mario.stick_x + mario.stick_y * mario.stick_y;

    if stick_mag > 400.0 {
        // Aumentar la velocidad de rotación angular del giro de Bowser
        *spin_speed = spin_speed.saturating_add(0x0400);
        if *spin_speed > 0x3000 {
            *spin_speed = 0x3000;
        }
    } else {
        // Desacelerar giro
        *spin_speed = (*spin_speed * 95) / 100;
    }

    mario.face_angle.0 = mario
        .face_angle
        .0
        .wrapping_add(rm64_math::Angle(*spin_speed));

    // Al pulsar B, soltar a Bowser despedido en la dirección actual
    if (mario.input & super::buttons::B) != 0 {
        return super::moving::ids::WALKING;
    }

    0x0000_0506 // ACT_HOLDING_BOWSER
}

/// Dónde acaba un objeto al soltarlo.
///
/// Equivalente a `mario_drop_held_object`.
///
/// # El bug de clonado
///
/// Soltar **no** es lo mismo que lanzar. Al soltar, el objeto se coloca en la X y la Z de la
/// última posición del objeto en brazos, pero en la **Y de Mario** — no en la suya. La
/// referencia lo anota, y de ese desajuste sale el truco de clonar objetos que usa medio
/// speedrun del juego.
///
/// Corregirlo a las tres coordenadas del objeto rompería el truco, así que se conserva.
#[must_use]
pub fn drop_position(held_last_pos: rm64_math::Vec3f, mario_y: f32) -> rm64_math::Vec3f {
    rm64_math::Vec3f::new(held_last_pos.x, mario_y, held_last_pos.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los identificadores son los de la referencia.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::IDLE, 0x0800_0207);
        assert_eq!(ids::HEAVY_IDLE, 0x0800_0208);
        assert_eq!(ids::WALKING, 0x0000_0442);
        assert_eq!(ids::HEAVY_WALKING, 0x0000_0447);
        assert_eq!(ids::JUMP, 0x0300_08A0);
        assert_eq!(ids::WATER_IDLE, 0x3800_22C1);
        assert_eq!(ids::BREASTSTROKE, 0x3000_24D3);
        assert_eq!(ids::METAL_WATER_STANDING, 0x0800_42F1);
    }

    /// **El desfase entre la acción y su variante NO es uniforme, ni en el índice ni en las
    /// banderas.**
    ///
    /// Es la razón de que esto sea una tabla. Escribí este test midiendo el identificador
    /// entero y salió un número enorme: las variantes cambian también las **banderas** de la
    /// acción, no solo su índice. Medido sobre el índice, los desfases siguen siendo cuatro
    /// distintos.
    ///
    /// Sumar uno funcionaría en el agua y fallaría callando en todo lo demás.
    #[test]
    fn el_desfase_de_las_variantes_no_es_uniforme() {
        /// Máscara del índice de acción. `include/sm64.h:138`.
        const ID_MASK: u32 = 0x0000_01FF;

        let desfase = |bare: u32| {
            let held = held_variant(bare).expect("está en la tabla");
            i64::from(held & ID_MASK) - i64::from(bare & ID_MASK)
        };

        assert_eq!(desfase(super::super::water::ids::WATER_IDLE), 1, "agua");
        assert_eq!(desfase(super::super::moving::ids::WALKING), 2, "caminar");
        assert_eq!(
            desfase(super::super::water::ids::BREASTSTROKE),
            3,
            "brazada"
        );
        assert_eq!(desfase(super::super::stationary::ids::IDLE), 6, "reposo");

        // Y las banderas también cambian: caminar con objeto pierde las suyas por completo.
        let bare = super::super::moving::ids::WALKING;
        let held = held_variant(bare).expect("está en la tabla");
        assert_ne!(
            bare & !ID_MASK,
            held & !ID_MASK,
            "las banderas deberían diferir, no solo el índice"
        );
    }

    /// La correspondencia va en los dos sentidos y es consistente.
    #[test]
    fn la_correspondencia_va_en_los_dos_sentidos() {
        for p in HOLD_PAIRS {
            assert_eq!(held_variant(p.bare), Some(p.held));
            assert_eq!(bare_variant(p.held), Some(p.bare));
        }
    }

    /// No hay dos acciones base que apunten a la misma variante, ni al revés.
    ///
    /// Un duplicado haría que soltar el objeto devolviera a Mario a una acción arbitraria de
    /// entre las que empataran.
    #[test]
    fn la_tabla_no_tiene_duplicados() {
        for (i, a) in HOLD_PAIRS.iter().enumerate() {
            for b in HOLD_PAIRS.iter().skip(i + 1) {
                assert_ne!(a.bare, b.bare, "acción base repetida: {:#010x}", a.bare);
                assert_ne!(a.held, b.held, "variante repetida: {:#010x}", a.held);
            }
        }
    }

    /// Una acción sin variante lo dice, en vez de inventarse una.
    #[test]
    fn una_accion_sin_variante_lo_dice() {
        // El salto triple no tiene versión con objeto: no se puede.
        assert_eq!(held_variant(super::super::jumps::ids::TRIPLE_JUMP), None);
        assert_eq!(held_variant(0xDEAD_BEEF), None);
    }

    /// **Con un objeto pesado Mario tiene acciones distintas.**
    ///
    /// No es el mismo reposo con otra animación: es otro identificador, y de ahí sale que
    /// con algo pesado no se pueda saltar.
    #[test]
    fn un_objeto_pesado_tiene_sus_propias_acciones() {
        let ligero = Carry::Light(ObjectId(0));
        let pesado = Carry::Heavy(ObjectId(0));

        assert_eq!(idle_for(None), super::super::stationary::ids::IDLE);
        assert_eq!(idle_for(Some(ligero)), ids::IDLE);
        assert_eq!(idle_for(Some(pesado)), ids::HEAVY_IDLE);

        assert_eq!(walking_for(Some(pesado)), ids::HEAVY_WALKING);
        assert_ne!(walking_for(Some(pesado)), walking_for(Some(ligero)));
    }

    /// El objeto pesado se distingue del ligero.
    #[test]
    fn el_peso_se_distingue() {
        assert!(Carry::Heavy(ObjectId(3)).is_heavy());
        assert!(!Carry::Light(ObjectId(3)).is_heavy());
        assert_eq!(Carry::Heavy(ObjectId(3)).id(), ObjectId(3));
    }

    /// **La salida con objeto tiene el mismo orden que la de manos libres.**
    ///
    /// Mismos cuatro flags, misma prioridad, destinos distintos. Son dos funciones gemelas
    /// en la referencia, y comprobar que van a la par es lo que detecta que una se quede
    /// atrás.
    #[test]
    fn la_salida_con_objeto_va_a_la_par_de_la_normal() {
        use super::super::moving::ids as moving;
        use super::super::stationary::input_flags::{
            ABOVE_SLIDE, A_PRESSED, NONZERO_ANALOG, OFF_FLOOR,
        };
        use super::super::stationary::{check_common_action_exits, Cancel, StationaryContext};

        let casos = [
            (A_PRESSED, super::super::jumps::ids::JUMP, ids::JUMP),
            (OFF_FLOOR, super::super::jumps::ids::FREEFALL, ids::FREEFALL),
            (NONZERO_ANALOG, moving::WALKING, ids::WALKING),
            (
                ABOVE_SLIDE,
                super::super::stationary::ids::BEGIN_SLIDING,
                ids::BEGIN_SLIDING,
            ),
        ];

        for (flag, sin_objeto, con_objeto) in casos {
            let ctx = StationaryContext {
                input: flag,
                floor_normal_y: 1.0,
                intended_yaw: 0,
            };
            assert_eq!(check_common_action_exits(&ctx), Cancel::To(sin_objeto));
            assert_eq!(check_common_hold_action_exits(flag), Some(con_objeto));
        }
    }

    /// La prioridad de la salida con objeto es la misma: A gana a todo.
    #[test]
    fn con_objeto_a_sigue_ganando() {
        use super::super::stationary::input_flags::{ABOVE_SLIDE, A_PRESSED, NONZERO_ANALOG};

        assert_eq!(
            check_common_hold_action_exits(A_PRESSED | NONZERO_ANALOG | ABOVE_SLIDE),
            Some(ids::JUMP)
        );
        assert_eq!(check_common_hold_action_exits(0), None);
    }

    /// **El bug de clonado: al soltar, el objeto toma la Y de Mario.**
    ///
    /// X y Z vienen de la última posición del objeto, pero la Y no. La referencia lo anota
    /// como el origen del truco de clonar objetos.
    #[test]
    fn soltar_un_objeto_le_da_la_altura_de_mario() {
        use rm64_math::Vec3f;

        let ultima = Vec3f::new(100.0, 500.0, 200.0);
        let mario_y = 42.0;

        let destino = drop_position(ultima, mario_y);

        assert_eq!(destino.x, ultima.x, "la X sí viene del objeto");
        assert_eq!(destino.z, ultima.z, "y la Z también");
        assert_eq!(
            destino.y, mario_y,
            "pero la Y es la de Mario, no la del objeto"
        );
        assert_ne!(destino.y, ultima.y);
    }

    /// Reconocer una acción con objeto cubre también las que no tienen pareja.
    #[test]
    fn se_reconocen_tambien_las_variantes_sin_pareja() {
        assert!(is_holding_action(ids::IDLE));
        assert!(
            is_holding_action(ids::HEAVY_IDLE),
            "el pesado no tiene pareja"
        );
        assert!(is_holding_action(ids::METAL_WATER_WALKING));

        assert!(!is_holding_action(super::super::stationary::ids::IDLE));
        assert!(!is_holding_action(super::super::moving::ids::WALKING));
    }
}
