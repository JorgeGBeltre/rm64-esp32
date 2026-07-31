//! Muertes de Mario.
//!
//! Reimplementación de `common_death_handler` y sus variantes
//! (`game/mario_actions_cutscene.c`). Ver ADR-002.
//!
//! # Todas son la misma función con dos números
//!
//! Una muerte es una animación y **el frame exacto en el que se dispara el aviso de nivel**.
//! No hay lógica propia: la de electrocución y la de ahogarse en arena se diferencian en dos
//! constantes y nada más.
//!
//! # El frame es una igualdad, no un umbral
//!
//! El aviso salta cuando la animación está **exactamente** en ese frame. Con una animación
//! acelerada que se lo saltara, la muerte no llegaría a dispararse nunca y Mario se quedaría
//! tirado en el suelo para siempre. En la práctica las animaciones de muerte van a velocidad
//! normal, así que no ocurre — pero la fragilidad es del original y se conserva.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// Identificadores de las acciones de muerte, verificados contra `include/sm64.h`.
pub mod ids {
    /// Muerte de pie. `include/sm64.h:349`.
    pub const STANDING_DEATH: u32 = 0x0002_1311;
    /// Muerte hundido en arena. `include/sm64.h:350`.
    pub const QUICKSAND_DEATH: u32 = 0x0002_1312;
    /// Muerte por electrocución. `include/sm64.h:351`.
    pub const ELECTROCUTION: u32 = 0x0002_1313;
    /// Muerte por asfixia. `include/sm64.h:352`.
    pub const SUFFOCATION: u32 = 0x0002_1314;
    /// Muerte boca abajo. `include/sm64.h:353`.
    pub const DEATH_ON_STOMACH: u32 = 0x0002_1315;
    /// Muerte boca arriba. `include/sm64.h:354`.
    pub const DEATH_ON_BACK: u32 = 0x0002_1316;
    /// Devorado. `include/sm64.h:355`.
    pub const EATEN_BY_BUBBA: u32 = 0x0002_1317;
    /// Salida tras morir. `include/sm64.h:367`.
    pub const DEATH_EXIT: u32 = 0x0000_1928;
    /// Salida especial tras morir. `include/sm64.h:371`.
    pub const SPECIAL_DEATH_EXIT: u32 = 0x0000_192C;
    /// Aterrizaje tras la salida por muerte. `include/sm64.h:242`.
    pub const DEATH_EXIT_LAND: u32 = 0x0002_0467;
    /// Ahogarse. Vive en el módulo de agua.
    pub const DROWNING: u32 = super::super::water::ids::DROWNING;
    /// Muerte en el agua. Vive en el módulo de agua.
    pub const WATER_DEATH: u32 = super::super::water::ids::WATER_DEATH;
}

/// Animaciones de muerte, verificadas contra `include/mario_animation_ids.h`.
pub mod anims {
    /// Morir boca arriba. `0x03`.
    pub const DYING_ON_BACK: u16 = 0x03;
    /// Postura neutra. `0x0E`.
    pub const A_POSE: u16 = 0x0E;
    /// Morir boca abajo. `0x2E`.
    pub const DYING_ON_STOMACH: u16 = 0x2E;
    /// Asfixiarse. `0x2F`.
    pub const SUFFOCATING: u16 = 0x2F;
    /// Desplomarse. `0x32`.
    pub const DYING_FALL_OVER: u16 = 0x32;
    /// Hundirse en arena. `0x76`.
    pub const DYING_IN_QUICKSAND: u16 = 0x76;
    /// Electrocutarse. `0x79`.
    pub const ELECTROCUTION: u16 = 0x79;
}

/// Configuración de una muerte por animación.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeathAction {
    /// Identificador de la acción.
    pub id: u32,
    /// Animación que se reproduce.
    pub anim: u16,
    /// Frame **exacto** en el que se dispara el aviso de nivel.
    pub warp_frame: i16,
}

/// Las muertes que siguen el patrón de animación y frame.
///
/// Quedan fuera las tres que no lo siguen: hundirse en arena depende de la profundidad, ser
/// devorado usa un temporizador, y ahogarse tiene dos fases.
///
/// **Los frames de aviso no se parecen entre sí** —de 37 a 86— porque cada animación tiene
/// su propia duración y el aviso salta cuando el cuerpo ya ha caído, no cuando empieza a
/// caer.
pub const DEATH_ACTIONS: [DeathAction; 5] = [
    DeathAction {
        id: ids::STANDING_DEATH,
        anim: anims::DYING_FALL_OVER,
        warp_frame: 80,
    },
    DeathAction {
        id: ids::ELECTROCUTION,
        anim: anims::ELECTROCUTION,
        warp_frame: 43,
    },
    DeathAction {
        id: ids::SUFFOCATION,
        anim: anims::SUFFOCATING,
        warp_frame: 86,
    },
    DeathAction {
        id: ids::DEATH_ON_BACK,
        anim: anims::DYING_ON_BACK,
        warp_frame: 54,
    },
    DeathAction {
        id: ids::DEATH_ON_STOMACH,
        anim: anims::DYING_ON_STOMACH,
        warp_frame: 37,
    },
];

/// Busca la configuración de una muerte por su identificador.
#[must_use]
pub fn death_action(id: u32) -> Option<&'static DeathAction> {
    DEATH_ACTIONS.iter().find(|d| d.id == id)
}

/// Si el frame actual dispara el aviso de nivel.
///
/// Equivalente a la comprobación de `common_death_handler`.
///
/// Es una **igualdad exacta**. Una animación que se saltara ese frame dejaría a Mario muerto
/// sin que el nivel se enterara. Ver la nota del módulo.
#[must_use]
pub fn triggers_death_warp(cfg: &DeathAction, anim_frame: i16) -> bool {
    anim_frame == cfg.warp_frame
}

/// Cuánto se hunde Mario por frame en la arena movediza al morir.
pub const QUICKSAND_SINK_RATE: f32 = 5.0;
/// Profundidad a la que la muerte en arena dispara el aviso.
pub const QUICKSAND_DEATH_DEPTH: f32 = 180.0;
/// Profundidad a partir de la cual suena el grito.
pub const QUICKSAND_SCREAM_DEPTH: f32 = 100.0;
/// Frame en el que arranca la animación de hundirse.
///
/// **No empieza por el principio**: se coloca directamente en el 60, que es donde Mario ya
/// está metido hasta el pecho. Los primeros sesenta frames de esa animación no se ven nunca
/// en esta muerte.
pub const QUICKSAND_START_FRAME: i16 = 60;
/// Frames que tarda en morir quien es devorado.
pub const EATEN_DEATH_FRAMES: u16 = 60;

/// Un frame de muerte en arena movediza. Devuelve si dispara el aviso.
///
/// Equivalente a `act_quicksand_death`.
///
/// A diferencia de las demás, **esta no mira el frame de animación** sino cuánto se ha
/// hundido. Hundirse cinco unidades por frame desde cero hasta ciento ochenta da treinta y
/// seis frames de agonía.
pub fn quicksand_death_step(depth: &mut f32) -> bool {
    *depth += QUICKSAND_SINK_RATE;
    *depth >= QUICKSAND_DEATH_DEPTH
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los identificadores son los de la referencia.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::STANDING_DEATH, 0x0002_1311);
        assert_eq!(ids::QUICKSAND_DEATH, 0x0002_1312);
        assert_eq!(ids::ELECTROCUTION, 0x0002_1313);
        assert_eq!(ids::SUFFOCATION, 0x0002_1314);
        assert_eq!(ids::DEATH_ON_STOMACH, 0x0002_1315);
        assert_eq!(ids::DEATH_ON_BACK, 0x0002_1316);
        assert_eq!(ids::EATEN_BY_BUBBA, 0x0002_1317);
        assert_eq!(ids::DEATH_EXIT, 0x0000_1928);
    }

    /// Las animaciones son las de la referencia.
    #[test]
    fn las_animaciones_son_las_de_la_referencia() {
        assert_eq!(anims::DYING_ON_BACK, 0x03);
        assert_eq!(anims::DYING_ON_STOMACH, 0x2E);
        assert_eq!(anims::SUFFOCATING, 0x2F);
        assert_eq!(anims::DYING_FALL_OVER, 0x32);
        assert_eq!(anims::DYING_IN_QUICKSAND, 0x76);
        assert_eq!(anims::ELECTROCUTION, 0x79);
    }

    /// **El aviso salta en un frame exacto, no a partir de él.**
    ///
    /// Una animación que se saltara ese frame dejaría a Mario muerto sin que el nivel se
    /// enterara. La fragilidad es del original.
    #[test]
    fn el_aviso_salta_en_un_frame_exacto() {
        let cfg = death_action(ids::STANDING_DEATH).expect("está en la tabla");

        assert!(triggers_death_warp(cfg, 80));
        assert!(!triggers_death_warp(cfg, 79));
        assert!(
            !triggers_death_warp(cfg, 81),
            "pasado el frame ya no dispara"
        );
    }

    /// **Los frames de aviso no se parecen entre sí.**
    ///
    /// Van de 37 a 86 porque cada animación dura lo suyo, y el aviso salta cuando el cuerpo
    /// ya cayó y no cuando empieza a caer.
    #[test]
    fn los_frames_de_aviso_son_todos_distintos() {
        let frames: [i16; 5] = [
            death_action(ids::STANDING_DEATH).expect("está").warp_frame,
            death_action(ids::ELECTROCUTION).expect("está").warp_frame,
            death_action(ids::SUFFOCATION).expect("está").warp_frame,
            death_action(ids::DEATH_ON_BACK).expect("está").warp_frame,
            death_action(ids::DEATH_ON_STOMACH)
                .expect("está")
                .warp_frame,
        ];

        for (i, a) in frames.iter().enumerate() {
            for b in frames.iter().skip(i + 1) {
                assert_ne!(a, b, "dos muertes comparten frame de aviso");
            }
        }

        assert_eq!(*frames.iter().min().expect("no vacío"), 37);
        assert_eq!(*frames.iter().max().expect("no vacío"), 86);
    }

    /// Todas las muertes de la tabla existen en la de animaciones extraída.
    ///
    /// Una que faltara dejaría a Mario muerto y quieto para siempre, porque el reloj nunca
    /// llegaría a su frame de aviso.
    #[test]
    fn las_animaciones_de_muerte_existen() {
        for d in DEATH_ACTIONS {
            let m = super::super::animation::anim_metadata(d.anim);
            assert!(m.is_some(), "falta la animación {:#04x}", d.anim);

            let meta = m.expect("recién comprobada");
            assert!(
                d.warp_frame < meta.loop_end,
                "la muerte {:#010x} avisa en el frame {} pero su animación acaba en {}",
                d.id,
                d.warp_frame,
                meta.loop_end
            );
        }
    }

    /// **Hundirse en arena no mira el frame de animación sino la profundidad.**
    ///
    /// Es la única de la tabla que no sigue el patrón.
    #[test]
    fn la_arena_movediza_mide_profundidad_no_frames() {
        assert!(
            death_action(ids::QUICKSAND_DEATH).is_none(),
            "no sigue el patrón de animación y frame"
        );

        let mut prof = 0.0_f32;
        let mut frames = 0;
        while !quicksand_death_step(&mut prof) {
            frames += 1;
            assert!(frames < 200, "debería terminar");
        }

        // Cinco por frame hasta ciento ochenta: treinta y seis frames.
        assert_eq!(frames + 1, 36);
    }

    /// El grito suena antes de morir, no al morir.
    #[test]
    fn el_grito_de_la_arena_suena_antes_de_morir() {
        const { assert!(QUICKSAND_SCREAM_DEPTH < QUICKSAND_DEATH_DEPTH) };
    }

    /// **La animación de hundirse empieza por la mitad.**
    ///
    /// Se coloca en el frame 60 directamente: los primeros sesenta no se ven nunca en esta
    /// muerte.
    #[test]
    fn la_animacion_de_arena_empieza_por_la_mitad() {
        let meta = super::super::animation::anim_metadata(anims::DYING_IN_QUICKSAND)
            .expect("la animación existe");

        const { assert!(QUICKSAND_START_FRAME > 0) };
        assert!(
            QUICKSAND_START_FRAME < meta.loop_end,
            "el frame de arranque debería caer dentro de la animación"
        );
    }

    /// Morir boca abajo avisa y suena en el mismo frame; boca arriba no.
    ///
    /// Es una asimetría pequeña del original: en una el golpe contra el suelo coincide con
    /// el final y en la otra llega antes.
    #[test]
    fn las_dos_muertes_de_caida_no_son_simetricas() {
        let boca_abajo = death_action(ids::DEATH_ON_STOMACH).expect("está");
        let boca_arriba = death_action(ids::DEATH_ON_BACK).expect("está");

        // En la de boca abajo, el sonido y el aviso comparten frame: 37.
        assert_eq!(boca_abajo.warp_frame, 37);
        // En la de boca arriba, el sonido va en el 40 y el aviso en el 54.
        assert_eq!(boca_arriba.warp_frame, 54);
        assert!(boca_arriba.warp_frame > boca_abajo.warp_frame);
    }
}
