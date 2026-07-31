//! Cómo aparece Mario en el nodo de destino.
//!
//! Reimplementación de `init_mario_after_warp` y `set_mario_initial_action`
//! (`game/level_update.c`) y de las tablas `sWarpBhvSpawnTable` / `sSpawnTypeFromWarpBhv`
//! (`game/area.c`). Ver ADR-002.
//!
//! # El destino no dice cómo se llega, lo dice el objeto
//!
//! Un nodo de destino solo lleva cuatro bytes: quién es y a dónde manda. **No dice ni dónde
//! está ni con qué postura se llega.** Eso sale del objeto que hay plantado en el área de
//! destino con ese identificador en sus parámetros: su posición son las coordenadas, su
//! rumbo es hacia dónde mira Mario, y **su comportamiento decide la acción**.
//!
//! Por eso salir de una tubería, cruzar una puerta y caerse de un cuadro dejan a Mario en
//! posturas distintas sin que el nodo diga nada al respecto: son tres objetos distintos.
//!
//! # Un comportamiento desconocido no es un error
//!
//! La referencia recorre la tabla y, si no encuentra el comportamiento, devuelve cero. El
//! cero no tiene rama en el mapeo de acciones, así que Mario **se queda con la que le dejó
//! la inicialización** —de pie, o flotando si apareció bajo el agua—. Aquí se replica igual:
//! [`initial_action`] devuelve `None` y quien llama conserva lo que había.

use rm64_math::{coss, sins};

/// Tipo de aparición. Valores de `include/sm64.h`.
///
/// No son correlativos ni contiguos: la referencia agrupa por rangos —los de puerta y tubería
/// abajo, los aéreos en `0x1x`, los de cuadro y lanzamiento en `0x2x`— y deja huecos.
pub mod types {
    /// Cruzar una puerta.
    pub const DOOR_WARP: u8 = 0x01;
    /// Sin nombre en la referencia: lo produce el objeto estrella.
    pub const UNKNOWN_02: u8 = 0x02;
    /// Sin nombre en la referencia: tuberías, podio de salida y avisos normales.
    pub const UNKNOWN_03: u8 = 0x03;
    /// Teletransporte con fundido.
    pub const TELEPORT: u8 = 0x04;
    /// Aviso instantáneo.
    pub const INSTANT_ACTIVE: u8 = 0x10;
    /// Aparecer nadando.
    pub const SWIMMING: u8 = 0x11;
    /// Aparecer en el aire.
    pub const AIRBORNE: u8 = 0x12;
    /// Aparecer despedido hacia atrás.
    pub const HARD_AIR_KNOCKBACK: u8 = 0x13;
    /// Aparecer girando en círculo.
    pub const SPIN_AIRBORNE_CIRCLE: u8 = 0x14;
    /// Aparecer muerto.
    pub const DEATH: u8 = 0x15;
    /// Aparecer girando.
    pub const SPIN_AIRBORNE: u8 = 0x16;
    /// Aparecer volando.
    pub const FLYING: u8 = 0x17;
    /// Salir de un cuadro con la estrella.
    pub const PAINTING_STAR_COLLECT: u8 = 0x20;
    /// Salir de un cuadro muerto.
    pub const PAINTING_DEATH: u8 = 0x21;
    /// Salir por el aire con la estrella.
    pub const AIRBORNE_STAR_COLLECT: u8 = 0x22;
    /// Salir por el aire muerto.
    pub const AIRBORNE_DEATH: u8 = 0x23;
    /// Salir lanzado con la estrella.
    pub const LAUNCH_STAR_COLLECT: u8 = 0x24;
    /// Salir lanzado muerto.
    pub const LAUNCH_DEATH: u8 = 0x25;
    /// Definido en la referencia pero **inalcanzable**: no está en la tabla de
    /// comportamientos, así que la resolución no lo devuelve nunca. Solo lo mira el
    /// clasificador de transiciones visuales.
    pub const UNKNOWN_27: u8 = 0x27;

    /// Ningún comportamiento coincidió.
    ///
    /// No es un tipo: es lo que devuelve la referencia al recorrer la tabla sin acertar.
    pub const NONE: u8 = 0x00;
}

/// Los veinte comportamientos que producen una aparición, en el orden de la referencia.
///
/// **El orden es la semántica**: la referencia recorre dos arrays paralelos y devuelve el
/// tipo del mismo índice. Aquí van emparejados para que no puedan desincronizarse.
///
/// Dos detalles que parecen erratas y no lo son:
///
/// - **La estrella está en la tabla.** No es un aviso; es que un objeto estrella colocado con
///   el identificador de un nodo declarado sirve de punto de aparición.
/// - **Los tipos no van en orden creciente.** El de volar (`0x17`) va antes que el de nadar
///   (`0x11`) porque así están en la referencia, y lo que importa es el índice.
pub static SPAWN_BEHAVIORS: [(&str, u8); 20] = [
    ("bhvDoorWarp", types::DOOR_WARP),
    ("bhvStar", types::UNKNOWN_02),
    ("bhvExitPodiumWarp", types::UNKNOWN_03),
    ("bhvWarp", types::UNKNOWN_03),
    ("bhvWarpPipe", types::UNKNOWN_03),
    ("bhvFadingWarp", types::TELEPORT),
    ("bhvInstantActiveWarp", types::INSTANT_ACTIVE),
    ("bhvAirborneWarp", types::AIRBORNE),
    ("bhvHardAirKnockBackWarp", types::HARD_AIR_KNOCKBACK),
    ("bhvSpinAirborneCircleWarp", types::SPIN_AIRBORNE_CIRCLE),
    ("bhvDeathWarp", types::DEATH),
    ("bhvSpinAirborneWarp", types::SPIN_AIRBORNE),
    ("bhvFlyingWarp", types::FLYING),
    ("bhvSwimmingWarp", types::SWIMMING),
    ("bhvPaintingStarCollectWarp", types::PAINTING_STAR_COLLECT),
    ("bhvPaintingDeathWarp", types::PAINTING_DEATH),
    ("bhvAirborneStarCollectWarp", types::AIRBORNE_STAR_COLLECT),
    ("bhvAirborneDeathWarp", types::AIRBORNE_DEATH),
    ("bhvLaunchStarCollectWarp", types::LAUNCH_STAR_COLLECT),
    ("bhvLaunchDeathWarp", types::LAUNCH_DEATH),
];

/// Qué tipo de aparición produce un comportamiento.
///
/// Devuelve [`types::NONE`] si no está en la tabla, igual que la referencia.
#[must_use]
pub fn spawn_type_from_behavior(behavior: &str) -> u8 {
    let mut i = 0;
    while i < SPAWN_BEHAVIORS.len() {
        if SPAWN_BEHAVIORS[i].0.as_bytes() == behavior.as_bytes() {
            return SPAWN_BEHAVIORS[i].1;
        }
        i += 1;
    }
    types::NONE
}

/// Acciones con las que Mario puede aparecer. Valores de `include/sm64.h`.
pub mod ids {
    /// De pie tras cruzar una puerta.
    pub const ACT_WARP_DOOR_SPAWN: u32 = 0x0000_1322;
    /// Saliendo de una tubería.
    pub const ACT_EMERGE_FROM_PIPE: u32 = 0x0000_1923;
    /// Apareciendo con fundido.
    pub const ACT_TELEPORT_FADE_IN: u32 = 0x0000_1337;
    /// Cayendo girando.
    pub const ACT_SPAWN_SPIN_AIRBORNE: u32 = 0x0000_1924;
    /// Cayendo sin girar.
    pub const ACT_SPAWN_NO_SPIN_AIRBORNE: u32 = 0x0000_1932;
    /// Aterrizaje de la caída con giro.
    pub const ACT_SPAWN_SPIN_LANDING: u32 = 0x0000_1325;
    /// Aterrizaje de la caída sin giro.
    pub const ACT_SPAWN_NO_SPIN_LANDING: u32 = 0x0000_1333;
    /// Volando.
    pub const ACT_FLYING: u32 = 0x1088_0899;
    /// Despedido hacia atrás con fuerza.
    pub const ACT_HARD_BACKWARD_AIR_KB: u32 = 0x0102_08B3;
    /// Saliendo por el aire con la estrella.
    pub const ACT_EXIT_AIRBORNE: u32 = 0x0000_1926;
    /// Saliendo muerto.
    pub const ACT_DEATH_EXIT: u32 = 0x0000_1928;
    /// Saliendo muerto, variante sin usar.
    pub const ACT_UNUSED_DEATH_EXIT: u32 = 0x0000_1929;
    /// Cayendo muerto.
    pub const ACT_FALLING_DEATH_EXIT: u32 = 0x0000_192A;
    /// Saliendo lanzado con la estrella.
    pub const ACT_SPECIAL_EXIT_AIRBORNE: u32 = 0x0000_192B;
    /// Saliendo lanzado muerto.
    pub const ACT_SPECIAL_DEATH_EXIT: u32 = 0x0000_192C;
    /// Cayendo tras salir con la estrella.
    pub const ACT_FALLING_EXIT_AIRBORNE: u32 = 0x0000_192D;
    /// Sin inicializar. Es el centinela que salta la colocación entera.
    pub const ACT_UNINITIALIZED: u32 = 0x0000_0000;
}

/// La acción con la que arranca un tipo de aparición, y su argumento.
///
/// Equivalente a `set_mario_initial_action`.
///
/// # `None` significa «déjalo como está»
///
/// El `switch` de la referencia **no tiene rama por defecto**. Un tipo sin caso —el cero de
/// un comportamiento desconocido, o el `0x27` inalcanzable— deja a Mario con la acción que le
/// puso la inicialización: de pie, o flotando si apareció bajo el agua. Devolver `None` y que
/// el llamante no toque nada es lo mismo.
///
/// # El argumento no siempre es cero
///
/// Tres tipos lo usan y por motivos distintos: la puerta **reenvía el del aviso** —de ahí
/// sale el bit que la hace aparecer del otro lado—, volar pasa un `2` literal y nadar un `1`.
#[must_use]
pub const fn initial_action(spawn_type: u8, warp_arg: u32) -> Option<(u32, u32)> {
    use ids::*;

    Some(match spawn_type {
        types::DOOR_WARP => (ACT_WARP_DOOR_SPAWN, warp_arg),
        types::UNKNOWN_02 => (crate::mario::actions::ACT_IDLE, 0),
        types::UNKNOWN_03 => (ACT_EMERGE_FROM_PIPE, 0),
        types::TELEPORT => (ACT_TELEPORT_FADE_IN, 0),
        types::INSTANT_ACTIVE => (crate::mario::actions::ACT_IDLE, 0),
        types::SWIMMING => (crate::mario::actions::ACT_WATER_IDLE, 1),
        types::AIRBORNE => (ACT_SPAWN_NO_SPIN_AIRBORNE, 0),
        types::HARD_AIR_KNOCKBACK => (ACT_HARD_BACKWARD_AIR_KB, 0),
        types::SPIN_AIRBORNE_CIRCLE | types::SPIN_AIRBORNE => (ACT_SPAWN_SPIN_AIRBORNE, 0),
        types::DEATH => (ACT_FALLING_DEATH_EXIT, 0),
        types::FLYING => (ACT_FLYING, 2),
        types::PAINTING_STAR_COLLECT => (ACT_EXIT_AIRBORNE, 0),
        types::PAINTING_DEATH => (ACT_DEATH_EXIT, 0),
        types::AIRBORNE_STAR_COLLECT => (ACT_FALLING_EXIT_AIRBORNE, 0),
        types::AIRBORNE_DEATH => (ACT_UNUSED_DEATH_EXIT, 0),
        types::LAUNCH_STAR_COLLECT => (ACT_SPECIAL_EXIT_AIRBORNE, 0),
        types::LAUNCH_DEATH => (ACT_SPECIAL_DEATH_EXIT, 0),
        _ => return None,
    })
}

/// Cuánto se aparta Mario de la puerta al cruzarla.
pub const DOOR_SPAWN_OFFSET: f32 = 300.0;

/// El bit del argumento que hace aparecer a Mario del otro lado de la puerta.
pub const DOOR_ARG_FLIP: u32 = 0x0000_0002;

/// Dónde y mirando a dónde deja una puerta a Mario.
///
/// Equivalente al ajuste de `init_mario_after_warp` para `MARIO_SPAWN_DOOR_WARP`.
///
/// # Girar y luego apartarse, en ese orden
///
/// Cruzar una puerta no deja a Mario **en** la puerta, sino trescientas unidades más allá. Y
/// si el aviso pide salir por el otro lado, primero se le da media vuelta y **el
/// desplazamiento usa el ángulo ya girado**: por eso sale al otro lado y no al mismo con la
/// espalda vuelta. Calcular el desplazamiento antes del giro dejaría a Mario atravesando la
/// puerta.
///
/// La altura no se toca: una puerta no levanta ni hunde a nadie.
#[must_use]
pub fn door_adjust(pos: (i16, i16, i16), yaw: i16, warp_arg: u32) -> ((i16, i16, i16), i16) {
    let yaw = if warp_arg & DOOR_ARG_FLIP != 0 {
        yaw.wrapping_add(-0x8000_i32 as i16)
    } else {
        yaw
    };

    // La referencia acumula sobre los campos s16 de la información de aparición, así que la
    // suma se hace en f32 y el resultado se trunca de vuelta a s16 igual que allí.
    let x = pos.0 as f32 + DOOR_SPAWN_OFFSET * sins(yaw);
    let z = pos.2 as f32 + DOOR_SPAWN_OFFSET * coss(yaw);

    ((x as i16, pos.1, z as i16), yaw)
}

/// Un punto de aparición: dónde está el objeto de un nodo y qué acción produce.
///
/// Es lo que la referencia saca del objeto enlazado al nodo. Va en un tipo propio porque los
/// tres datos se leen juntos y no tiene sentido tener uno sin los otros.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SpawnPoint {
    /// Posición del objeto, ya truncada a s16 como en la referencia.
    pub pos: (i16, i16, i16),
    /// Rumbo del objeto.
    pub yaw: i16,
    /// Tipo de aparición que produce su comportamiento.
    pub spawn_type: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los tipos de aparición son los de la referencia.
    #[test]
    fn los_tipos_son_los_de_la_referencia() {
        assert_eq!(types::DOOR_WARP, 0x01);
        assert_eq!(types::UNKNOWN_03, 0x03);
        assert_eq!(types::TELEPORT, 0x04);
        assert_eq!(types::INSTANT_ACTIVE, 0x10);
        assert_eq!(types::SWIMMING, 0x11);
        assert_eq!(types::FLYING, 0x17);
        assert_eq!(types::PAINTING_STAR_COLLECT, 0x20);
        assert_eq!(types::LAUNCH_DEATH, 0x25);
        assert_eq!(types::UNKNOWN_27, 0x27);
    }

    /// Las acciones de aparición son las de la referencia.
    #[test]
    fn las_acciones_son_las_de_la_referencia() {
        assert_eq!(ids::ACT_WARP_DOOR_SPAWN, 0x0000_1322);
        assert_eq!(ids::ACT_EMERGE_FROM_PIPE, 0x0000_1923);
        assert_eq!(ids::ACT_TELEPORT_FADE_IN, 0x0000_1337);
        assert_eq!(ids::ACT_SPAWN_SPIN_AIRBORNE, 0x0000_1924);
        assert_eq!(ids::ACT_SPAWN_NO_SPIN_AIRBORNE, 0x0000_1932);
        assert_eq!(ids::ACT_SPAWN_SPIN_LANDING, 0x0000_1325);
        assert_eq!(ids::ACT_SPAWN_NO_SPIN_LANDING, 0x0000_1333);
        assert_eq!(ids::ACT_FLYING, 0x1088_0899);
        assert_eq!(ids::ACT_HARD_BACKWARD_AIR_KB, 0x0102_08B3);
        assert_eq!(ids::ACT_SPECIAL_DEATH_EXIT, 0x0000_192C);
        assert_eq!(ids::ACT_FALLING_EXIT_AIRBORNE, 0x0000_192D);
        assert_eq!(ids::ACT_UNINITIALIZED, 0);
    }

    /// **El emparejamiento comportamiento → tipo es el de la referencia.**
    ///
    /// Los índices 12 y 13 son los que delatan un desliz: volar va antes que nadar, contra el
    /// orden numérico. Si alguien «ordenara» la tabla, salir del cañón dejaría a Mario nadando
    /// en el aire.
    #[test]
    fn el_emparejamiento_es_el_de_la_referencia() {
        assert_eq!(SPAWN_BEHAVIORS[0], ("bhvDoorWarp", 0x01));
        assert_eq!(SPAWN_BEHAVIORS[1], ("bhvStar", 0x02));
        assert_eq!(SPAWN_BEHAVIORS[12], ("bhvFlyingWarp", 0x17));
        assert_eq!(SPAWN_BEHAVIORS[13], ("bhvSwimmingWarp", 0x11));
        assert_eq!(SPAWN_BEHAVIORS[19], ("bhvLaunchDeathWarp", 0x25));

        // Y los tres que comparten tipo lo comparten de verdad.
        assert_eq!(
            spawn_type_from_behavior("bhvExitPodiumWarp"),
            types::UNKNOWN_03
        );
        assert_eq!(spawn_type_from_behavior("bhvWarp"), types::UNKNOWN_03);
        assert_eq!(spawn_type_from_behavior("bhvWarpPipe"), types::UNKNOWN_03);
    }

    /// Un comportamiento que no está en la tabla da cero, no un error.
    #[test]
    fn un_comportamiento_desconocido_da_cero() {
        assert_eq!(spawn_type_from_behavior("bhvGoomba"), types::NONE);
        assert_eq!(spawn_type_from_behavior(""), types::NONE);

        // Y el cero no tiene acción: Mario se queda como estaba.
        assert!(initial_action(types::NONE, 0).is_none());
    }

    /// **El `0x27` está definido pero es inalcanzable.**
    ///
    /// No aparece en la tabla de comportamientos, así que nada lo produce. Se conserva porque
    /// la referencia lo tiene, no porque sirva.
    #[test]
    fn el_tipo_veintisiete_es_inalcanzable() {
        assert!(
            !SPAWN_BEHAVIORS.iter().any(|(_, t)| *t == types::UNKNOWN_27),
            "ningún comportamiento debería producirlo"
        );
        assert!(initial_action(types::UNKNOWN_27, 0).is_none());
    }

    /// **Solo tres tipos llevan argumento, y solo uno lo hereda del aviso.**
    #[test]
    fn el_argumento_sale_de_donde_toca() {
        // La puerta reenvía el del aviso tal cual.
        assert_eq!(
            initial_action(types::DOOR_WARP, 0x1234),
            Some((ids::ACT_WARP_DOOR_SPAWN, 0x1234))
        );

        // Volar y nadar ponen literales, sin mirar el aviso.
        assert_eq!(
            initial_action(types::FLYING, 0x1234),
            Some((ids::ACT_FLYING, 2))
        );
        assert_eq!(
            initial_action(types::SWIMMING, 0x1234),
            Some((crate::mario::actions::ACT_WATER_IDLE, 1))
        );

        // Y el resto, cero aunque el aviso traiga algo.
        assert_eq!(
            initial_action(types::AIRBORNE, 0x1234),
            Some((ids::ACT_SPAWN_NO_SPIN_AIRBORNE, 0))
        );
    }

    /// Los dos tipos de giro comparten acción.
    #[test]
    fn los_dos_giros_comparten_accion() {
        assert_eq!(
            initial_action(types::SPIN_AIRBORNE, 0),
            initial_action(types::SPIN_AIRBORNE_CIRCLE, 0)
        );
    }

    /// **La puerta aparta a Mario trescientas unidades hacia donde mira.**
    #[test]
    fn la_puerta_aparta_a_mario_hacia_donde_mira() {
        // Rumbo cero es +Z (ADR-014), así que el desplazamiento va entero en Z.
        let ((x, y, z), yaw) = door_adjust((0, 500, 0), 0, 0);

        assert_eq!(yaw, 0, "sin el bit, no gira");
        assert_eq!(y, 500, "la altura no se toca");
        assert_eq!(x, 0);
        assert!(
            (z - 300).abs() <= 1,
            "debería apartarse 300 en +Z, se apartó {z}"
        );
    }

    /// **Con el bit de vuelta, gira primero y se aparta después.**
    ///
    /// Es lo que hace que cruzar una puerta saque a Mario del otro lado. Apartándose antes de
    /// girar saldría del mismo lado mirando hacia atrás, es decir, dentro de la puerta.
    #[test]
    fn el_bit_de_vuelta_gira_antes_de_apartarse() {
        let ((_, _, z_recto), _) = door_adjust((0, 0, 0), 0, 0);
        let ((_, _, z_vuelta), yaw) = door_adjust((0, 0, 0), 0, DOOR_ARG_FLIP);

        assert_eq!(yaw, -0x8000_i32 as i16, "media vuelta");
        assert!(z_recto > 0, "sin el bit sale hacia +Z");
        assert!(
            z_vuelta < 0,
            "con el bit debería salir hacia -Z, salió a {z_vuelta}"
        );
    }

    /// Solo el bit `0x2` gira; los demás del argumento no.
    #[test]
    fn solo_el_bit_dos_gira() {
        let (_, sin_bit) = door_adjust((0, 0, 0), 0x2000, 0x0000_0001);
        let (_, con_bit) = door_adjust((0, 0, 0), 0x2000, 0x0000_0003);

        assert_eq!(sin_bit, 0x2000, "el bit 0x1 no debería girar");
        assert_eq!(con_bit, 0x2000_i32.wrapping_add(-0x8000) as i16);
    }
}
