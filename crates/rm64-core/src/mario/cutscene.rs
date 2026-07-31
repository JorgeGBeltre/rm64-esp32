//! El grupo de escena: dónde deja un aviso a Mario, y cómo sale de ahí.
//!
//! Reimplementación de `mario_execute_cutscene_action` y las acciones de aparición y salida
//! de `game/mario_actions_cutscene.c`. Ver ADR-002.
//!
//! # Un grupo que se salta casi todo
//!
//! El despachador de escena **no** comprueba nada de lo que comprueban los demás: ni
//! hundimiento en agua, ni aplastamiento, ni salud, ni viento vertical, ni arena movediza
//! normal. Y `mario_handle_special_floors` retorna de inmediato durante todo el grupo, así que
//! los suelos de muerte, los de aviso y la lava tampoco actúan.
//!
//! Es lo que permite que una escena de salida atraviese un suelo de muerte sin morirse otra
//! vez. Implementarlo «bien» —comprobando lo mismo que los otros grupos— rompería justo eso.
//!
//! # Lanzar y esperar a aterrizar
//!
//! Nueve de las catorce acciones son el mismo auxiliar con otros números: fija la velocidad
//! hacia adelante **al valor de la tabla cada frame**, pone su animación, da un paso aéreo, y
//! si aterrizó cambia a su acción destino. Por eso van en una tabla y no en catorce funciones.
//!
//! Lo que ese auxiliar **no** hace importa tanto como lo que hace: no pasa banderas al paso
//! aéreo —ni agarre de repisa ni cuelgue de techo—, no aplica rozamiento aéreo ni control del
//! stick, y no comprueba daño por caída. Una escena es un raíl, no un salto.

use super::animation::ids as anim;
use crate::level::spawn::ids;

/// Acciones destino que salen del grupo de escena.
///
/// Están aquí y no en [`crate::level::spawn::ids`] porque no son acciones de aparición: son a
/// dónde va Mario **después**. Tres de ellas ni siquiera son del grupo de escena, y por eso
/// aterrizar de una salida devuelve el control al despacho normal.
pub mod exits {
    /// Aterrizaje de la muerte por aviso. **Grupo de movimiento**, no de escena.
    pub const ACT_DEATH_EXIT_LAND: u32 = 0x0002_0467;
    /// Retroceso duro contra el suelo. **Grupo de movimiento.**
    pub const ACT_HARD_BACKWARD_GROUND_KB: u32 = 0x0002_0460;
    /// Parada tras caída libre. **Grupo estacionario.**
    pub const ACT_FREEFALL_LAND_STOP: u32 = 0x0C00_0232;
    /// Parada tras salto. **Grupo estacionario.**
    pub const ACT_JUMP_LAND_STOP: u32 = 0x0C00_0230;
    /// El diálogo de guardar partida al salir de un curso. Sigue en el grupo de escena.
    pub const ACT_EXIT_LAND_SAVE_DIALOG: u32 = 0x0000_1327;
    /// Diálogo automático. Sigue en el grupo de escena.
    pub const ACT_READING_AUTOMATIC_DIALOG: u32 = 0x2000_1305;
    /// El baile de estrella bajo el agua. Decide con qué animación se lee y a dónde se sale.
    pub const ACT_STAR_DANCE_WATER: u32 = 0x0000_1303;
    /// Abrir una puerta de estrella. Tras su diálogo, Mario entra andando solo.
    pub const ACT_UNLOCKING_STAR_DOOR: u32 = 0x0000_132F;
}

/// Las acciones de cruzar una puerta. Valores de `include/sm64.h`.
pub mod door_ids {
    /// Cruzar tirando.
    pub const ACT_PULLING_DOOR: u32 = 0x0000_1320;
    /// Cruzar empujando.
    pub const ACT_PUSHING_DOOR: u32 = 0x0000_1321;
    /// Abrir una puerta con llave.
    pub const ACT_UNLOCKING_KEY_DOOR: u32 = 0x0000_132E;
    /// Abrir una puerta de estrella por primera vez.
    pub const ACT_UNLOCKING_STAR_DOOR: u32 = 0x0000_132F;
    /// Entrar por una puerta de estrella.
    pub const ACT_ENTERING_STAR_DOOR: u32 = 0x0000_1331;
}

/// Curación que dejan todas las salidas y muertes por aviso al aterrizar.
///
/// Treinta y uno, no treinta y dos: es un literal de la referencia y se gasta a razón de uno
/// por frame, así que el sector de vida se rellena en poco más de medio segundo.
pub const EXIT_HEAL_COUNTER: i16 = 31;

/// La salud a la que se fija a Mario mientras cae muerto por un aviso.
///
/// Un sector justo. **No es cero**: morir por un aviso deja a Mario vivo por los pelos, y es
/// lo que evita que la muerte se dispare otra vez al aterrizar.
pub const DYING_HEALTH: i16 = 0x0100;

/// Cuánto tiene que separarse Mario del suelo para seguir girando al aparecer.
pub const SPIN_MIN_HEIGHT: f32 = 300.0;

/// Frames que dura el fundido de aparición por teletransporte.
///
/// La comparación de la referencia es una **igualdad** con 32, no un «mayor o igual». Un
/// contador que se saltara ese valor no terminaría la acción nunca.
pub const TELEPORT_FADE_FRAMES: u16 = 32;

/// Un lanzamiento hasta aterrizar: los números que distinguen a nueve acciones iguales.
///
/// Cada campo es una diferencia real entre ellas, no un parámetro inventado para unificarlas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Launch {
    /// A dónde va al aterrizar.
    pub end_action: u32,
    /// Qué animación pone mientras cae.
    pub anim: u16,
    /// Velocidad hacia adelante, **reaplicada cada frame**.
    ///
    /// Negativa en las salidas: Mario sale de espaldas al cuadro.
    pub forward_vel: f32,
    /// Frames de espera antes del primer lanzamiento.
    pub wait: u16,
    /// Si durante la espera Mario está **oculto** y el frame termina ahí.
    ///
    /// Distingue dos esperas que parecen la misma: las de once frames esconden a Mario y no
    /// ejecutan nada más; las de dieciséis lo dejan visible y congelado, con sus efectos por
    /// frame corriendo igual.
    pub hidden_wait: bool,
    /// Da media vuelta al modelo y echa chispas: las salidas con estrella.
    ///
    /// **Nadie lo consume todavía.** Las dos cosas que marca son visuales —el giro es del
    /// nodo gráfico, no del ángulo de cara, y las chispas son partículas— y no hay capa de
    /// render que las lea. Se extrae igual porque distingue tres acciones de las otras seis y
    /// perder ese dato ahora obligaría a volver a la referencia después.
    pub sparkles: bool,
    /// Fija la salud al mínimo cada frame. Las muertes.
    pub dying: bool,
    /// Gasta una vida al aterrizar.
    pub costs_life: bool,
    /// Curación que deja al aterrizar. Cero en la tubería, que no es una salida.
    pub heal_on_land: i16,
    /// Deja el argumento a uno al aterrizar, **después** del cambio de acción.
    ///
    /// Es lo único que hace que el aterrizaje use la animación de caer de un salto en vez de
    /// la genérica. Aplicarlo antes lo perdería: el cambio de acción pone el argumento a cero.
    pub arg_one_on_land: bool,
    /// Para a Mario en seco al aterrizar, sobre la acción ya cambiada. Solo la tubería.
    pub stop_on_land: bool,
    /// Comprueba el agua **después** del paso, no antes. Solo la aparición sin giro.
    ///
    /// El orden decide quién gana: aterrizando y quedando bajo el agua el mismo frame, la
    /// zambullida **sobrescribe** el aterrizaje.
    pub water_after: bool,
}

impl Launch {
    /// Una entrada con todo apagado, para no repetir catorce campos por fila.
    const fn base(end_action: u32, anim: u16, forward_vel: f32) -> Self {
        Self {
            end_action,
            anim,
            forward_vel,
            wait: 0,
            hidden_wait: false,
            sparkles: false,
            dying: false,
            costs_life: false,
            heal_on_land: 0,
            arg_one_on_land: false,
            stop_on_land: false,
            water_after: false,
        }
    }
}

/// Las nueve acciones que se resuelven lanzando a Mario hasta que aterrice.
///
/// # Dos esperas que no son la misma
///
/// La referencia escribe las guardas al revés una de otra: `15 < timer++` deja pasar los
/// dieciséis primeros frames **ejecutando el resto de la función**, y `timer++ < 11` sale del
/// frame de inmediato con Mario oculto. En la primera, Mario se ve quieto en el aire; en la
/// segunda no se ve.
pub static LAUNCHES: [(u32, Launch); 9] = [
    // Salir de una tubería: la única con velocidad positiva, y la única que no cura.
    (
        ids::ACT_EMERGE_FROM_PIPE,
        Launch {
            wait: 11,
            hidden_wait: true,
            stop_on_land: true,
            ..Launch::base(exits::ACT_JUMP_LAND_STOP, anim::SINGLE_JUMP, 8.0)
        },
    ),
    // Aparecer cayendo sin girar. El agua se mira después del paso.
    (
        ids::ACT_SPAWN_NO_SPIN_AIRBORNE,
        Launch {
            water_after: true,
            ..Launch::base(ids::ACT_SPAWN_NO_SPIN_LANDING, anim::GENERAL_FALL, 0.0)
        },
    ),
    // Salir de un cuadro con la estrella: dieciséis frames quieto y luego atrás.
    (
        ids::ACT_EXIT_AIRBORNE,
        Launch {
            wait: 16,
            sparkles: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(exits::ACT_EXIT_LAND_SAVE_DIALOG, anim::GENERAL_FALL, -32.0)
        },
    ),
    // La misma salida sin espera y sin velocidad.
    (
        ids::ACT_FALLING_EXIT_AIRBORNE,
        Launch {
            sparkles: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(exits::ACT_EXIT_LAND_SAVE_DIALOG, anim::GENERAL_FALL, 0.0)
        },
    ),
    // Salir lanzado: once frames oculto y el argumento a uno al aterrizar.
    (
        ids::ACT_SPECIAL_EXIT_AIRBORNE,
        Launch {
            wait: 11,
            hidden_wait: true,
            sparkles: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            arg_one_on_land: true,
            ..Launch::base(exits::ACT_EXIT_LAND_SAVE_DIALOG, anim::SINGLE_JUMP, -24.0)
        },
    ),
    // Morir en un curso: dieciséis frames quieto, y cuesta una vida al tocar suelo.
    (
        ids::ACT_DEATH_EXIT,
        Launch {
            wait: 16,
            dying: true,
            costs_life: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(exits::ACT_DEATH_EXIT_LAND, anim::GENERAL_FALL, -32.0)
        },
    ),
    // La variante que la referencia dejó sin usar. Va a parada de caída libre.
    (
        ids::ACT_UNUSED_DEATH_EXIT,
        Launch {
            dying: true,
            costs_life: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(exits::ACT_FREEFALL_LAND_STOP, anim::GENERAL_FALL, 0.0)
        },
    ),
    // Caerse muerto de un cuadro: sin espera.
    (
        ids::ACT_FALLING_DEATH_EXIT,
        Launch {
            dying: true,
            costs_life: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(exits::ACT_DEATH_EXIT_LAND, anim::GENERAL_FALL, 0.0)
        },
    ),
    // Salir muerto por lanzamiento: la única muerte sin sonido y sin chispas.
    (
        ids::ACT_SPECIAL_DEATH_EXIT,
        Launch {
            wait: 11,
            hidden_wait: true,
            dying: true,
            costs_life: true,
            heal_on_land: EXIT_HEAL_COUNTER,
            ..Launch::base(
                exits::ACT_HARD_BACKWARD_GROUND_KB,
                anim::BACKWARD_AIR_KB,
                -24.0,
            )
        },
    ),
];

/// Busca la configuración de lanzamiento de una acción.
#[must_use]
pub fn launch(action: u32) -> Option<&'static Launch> {
    let mut i = 0;
    while i < LAUNCHES.len() {
        if LAUNCHES[i].0 == action {
            return Some(&LAUNCHES[i].1);
        }
        i += 1;
    }
    None
}

/// Las dos acciones de aterrizaje de aparición.
///
/// **No se pueden unificar aunque lo parezca.** La de giro reposiciona a Mario *antes* de
/// poner la animación y no suena; la de sin giro suena *primero* y reposiciona al final. Son
/// tres operaciones en dos órdenes distintos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnLanding {
    /// Si reproduce el sonido de aterrizaje —una sola vez— antes que nada.
    pub sound_first: bool,
    /// Si reposiciona a Mario antes de poner la animación, en vez de después.
    pub settle_first: bool,
}

/// La configuración de aterrizaje de una acción de aparición.
#[must_use]
pub const fn spawn_landing(action: u32) -> Option<SpawnLanding> {
    Some(match action {
        ids::ACT_SPAWN_SPIN_LANDING => SpawnLanding {
            sound_first: false,
            settle_first: true,
        },
        ids::ACT_SPAWN_NO_SPIN_LANDING => SpawnLanding {
            sound_first: true,
            settle_first: false,
        },
        _ => return None,
    })
}

/// Los cuatro estados de la escena de salida con estrella.
///
/// Valores implícitos de la referencia: el selector es sobre `actionState` y las ramas están
/// escritas en este orden.
pub mod exit_states {
    /// Aterrizando: decide cuál de las otras tres toca.
    pub const LANDING: u16 = 0;
    /// Salida con la llave de Bowser.
    pub const KEY: u16 = 1;
    /// Salida sin gorra.
    pub const NO_CAP: u16 = 2;
    /// Salida con gorra. Es el caso normal.
    pub const CAP: u16 = 3;
}

/// Los fotogramas de la salida con llave, en el orden del selector encadenado.
///
/// # Sin ningún corte entre las cuatro ramas
///
/// El original las encadena a propósito —tres marcas de «fallthrough» y un «no break»—, así
/// que **entrar por el primero ejecuta las cuatro**. Como la animación arranca en menos uno,
/// ese primer fotograma es real y alcanzable: la llave aparece y los tres sonidos suenan
/// todos en el mismo frame.
///
/// Entrando por el segundo suenan tres; por el tercero, dos; por el cuarto, uno.
pub static KEY_EXIT_FRAMES: [i16; 4] = [-1, 67, 83, 111];

/// Los fotogramas de la salida con gorra.
///
/// El de en medio también está encadenado: el sonido de peinarse suena **en los dos**, una vez
/// en cada uno.
pub mod cap_exit_frames {
    /// Mario se quita la gorra.
    pub const TAKE_OFF: i16 = 12;
    /// Primera mitad del encadenamiento hacia el sonido.
    pub const BRUSH_HAIR_FALLTHROUGH: i16 = 37;
    /// Segunda mitad: aquí es donde está el sonido.
    pub const BRUSH_HAIR: i16 = 53;
    /// Mario se pone la gorra.
    pub const PUT_ON: i16 = 82;
}

/// Cuántas ramas de la salida con llave dispara un fotograma dado.
///
/// Cero si el fotograma no cae en ninguna. Existe porque el encadenamiento es la única parte
/// de esta escena que no se puede leer de una tabla plana.
#[must_use]
pub fn key_exit_bodies(anim_frame: i16) -> usize {
    match KEY_EXIT_FRAMES.iter().position(|&f| f == anim_frame) {
        Some(i) => KEY_EXIT_FRAMES.len() - i,
        None => 0,
    }
}

/// Qué toca en la salida sin gorra en un fotograma dado: `(mano abierta, ojos entornados)`.
///
/// # Dos condiciones independientes, no un selector
///
/// Pueden cumplirse a la vez —entre el ciento doce y el ciento treinta y tres lo hacen— y los
/// dos rangos están escritos con el extremo derecho **excluido**. El segundo además va en
/// forma negada en el original, que es fácil de leer al revés.
#[must_use]
pub const fn no_cap_body_state(anim_frame: i16) -> (bool, bool) {
    let mano = (anim_frame >= 18 && anim_frame < 55) || (anim_frame >= 112 && anim_frame < 134);
    let ojos = anim_frame >= 109 && anim_frame < 154;
    (mano, ojos)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Las acciones destino son las de la referencia.
    #[test]
    fn las_acciones_destino_son_las_de_la_referencia() {
        assert_eq!(exits::ACT_DEATH_EXIT_LAND, 0x0002_0467);
        assert_eq!(exits::ACT_HARD_BACKWARD_GROUND_KB, 0x0002_0460);
        assert_eq!(exits::ACT_FREEFALL_LAND_STOP, 0x0C00_0232);
        assert_eq!(exits::ACT_JUMP_LAND_STOP, 0x0C00_0230);
        assert_eq!(exits::ACT_EXIT_LAND_SAVE_DIALOG, 0x0000_1327);
        assert_eq!(exits::ACT_READING_AUTOMATIC_DIALOG, 0x2000_1305);
    }

    /// **Tres de los destinos salen del grupo de escena.**
    ///
    /// Es lo que devuelve el control al despacho normal: aterrizar de una salida deja a Mario
    /// en una acción de movimiento o estacionaria, no en otra escena.
    #[test]
    fn tres_destinos_salen_del_grupo() {
        use crate::mario::actions::{ACT_GROUP_CUTSCENE, ACT_GROUP_MASK};

        for (destino, grupo) in [
            (exits::ACT_DEATH_EXIT_LAND, "movimiento"),
            (exits::ACT_HARD_BACKWARD_GROUND_KB, "movimiento"),
            (exits::ACT_FREEFALL_LAND_STOP, "estacionario"),
            (exits::ACT_JUMP_LAND_STOP, "estacionario"),
        ] {
            assert_ne!(
                destino & ACT_GROUP_MASK,
                ACT_GROUP_CUTSCENE,
                "{destino:#010x} debería ser de {grupo}"
            );
        }

        // Y dos siguen dentro.
        assert_eq!(
            exits::ACT_EXIT_LAND_SAVE_DIALOG & ACT_GROUP_MASK,
            ACT_GROUP_CUTSCENE
        );
        assert_eq!(
            exits::ACT_READING_AUTOMATIC_DIALOG & ACT_GROUP_MASK,
            ACT_GROUP_CUTSCENE
        );
    }

    /// **Las esperas son de dos clases y no se pueden confundir.**
    #[test]
    fn hay_dos_clases_de_espera() {
        // Once frames escondido: la tubería y las dos salidas lanzadas.
        for a in [
            ids::ACT_EMERGE_FROM_PIPE,
            ids::ACT_SPECIAL_EXIT_AIRBORNE,
            ids::ACT_SPECIAL_DEATH_EXIT,
        ] {
            let l = launch(a).expect("está en la tabla");
            assert_eq!(l.wait, 11);
            assert!(l.hidden_wait, "{a:#010x} debería esconder a Mario");
        }

        // Dieciséis frames a la vista: las dos que esperan flotando.
        for a in [ids::ACT_EXIT_AIRBORNE, ids::ACT_DEATH_EXIT] {
            let l = launch(a).expect("está en la tabla");
            assert_eq!(l.wait, 16);
            assert!(!l.hidden_wait, "{a:#010x} debería verse");
        }

        // Y cuatro sin espera ninguna.
        for a in [
            ids::ACT_SPAWN_NO_SPIN_AIRBORNE,
            ids::ACT_FALLING_EXIT_AIRBORNE,
            ids::ACT_UNUSED_DEATH_EXIT,
            ids::ACT_FALLING_DEATH_EXIT,
        ] {
            assert_eq!(launch(a).expect("está").wait, 0);
        }
    }

    /// **Las salidas empujan a Mario hacia atrás, la tubería hacia adelante.**
    ///
    /// El signo es lo que hace que Mario salga de espaldas al cuadro en vez de meterse en él.
    #[test]
    fn el_signo_de_la_velocidad_separa_salir_de_entrar() {
        assert!(launch(ids::ACT_EMERGE_FROM_PIPE).expect("está").forward_vel > 0.0);

        for a in [
            ids::ACT_EXIT_AIRBORNE,
            ids::ACT_DEATH_EXIT,
            ids::ACT_SPECIAL_EXIT_AIRBORNE,
            ids::ACT_SPECIAL_DEATH_EXIT,
        ] {
            assert!(
                launch(a).expect("está").forward_vel < 0.0,
                "{a:#010x} debería salir hacia atrás"
            );
        }
    }

    /// Las cuatro muertes cuestan una vida y ninguna otra.
    #[test]
    fn solo_las_muertes_cuestan_una_vida() {
        let muertes = [
            ids::ACT_DEATH_EXIT,
            ids::ACT_UNUSED_DEATH_EXIT,
            ids::ACT_FALLING_DEATH_EXIT,
            ids::ACT_SPECIAL_DEATH_EXIT,
        ];

        for (accion, l) in &LAUNCHES {
            assert_eq!(
                l.costs_life,
                muertes.contains(accion),
                "{accion:#010x} no clasifica bien"
            );
            // Y morir y estar muriéndose van siempre juntos.
            assert_eq!(l.dying, l.costs_life);
        }
    }

    /// **Solo la tubería no cura al aterrizar.**
    ///
    /// No es una salida de nivel: Mario emerge dentro del mismo sitio.
    #[test]
    fn solo_la_tuberia_no_cura() {
        for (accion, l) in &LAUNCHES {
            if *accion == ids::ACT_EMERGE_FROM_PIPE || *accion == ids::ACT_SPAWN_NO_SPIN_AIRBORNE {
                assert_eq!(l.heal_on_land, 0);
            } else {
                assert_eq!(l.heal_on_land, EXIT_HEAL_COUNTER, "{accion:#010x}");
            }
        }
    }

    /// Las dos apariciones que aterrizan lo hacen en órdenes distintos.
    #[test]
    fn los_dos_aterrizajes_de_aparicion_no_son_iguales() {
        let giro = spawn_landing(ids::ACT_SPAWN_SPIN_LANDING).expect("está");
        let sin_giro = spawn_landing(ids::ACT_SPAWN_NO_SPIN_LANDING).expect("está");

        assert!(giro.settle_first, "la de giro reposiciona primero");
        assert!(!giro.sound_first, "y no suena: ya sonó al aterrizar");

        assert!(sin_giro.sound_first, "la de sin giro suena primero");
        assert!(!sin_giro.settle_first, "y reposiciona al final");

        assert_ne!(giro, sin_giro);
    }

    /// Una acción que no lanza no está en la tabla.
    #[test]
    fn una_accion_que_no_lanza_no_esta() {
        assert!(launch(crate::mario::actions::ACT_IDLE).is_none());
        assert!(launch(ids::ACT_WARP_DOOR_SPAWN).is_none());
        assert!(launch(ids::ACT_TELEPORT_FADE_IN).is_none());
        assert!(spawn_landing(ids::ACT_EMERGE_FROM_PIPE).is_none());
    }

    /// **Las tres salidas con estrella echan chispas; ninguna otra.**
    ///
    /// El campo no lo consume nadie aún —es visual—, así que se fija aquí para que el dato no
    /// se pierda ni se corrompa mientras espera a la capa de render.
    #[test]
    fn solo_las_salidas_con_estrella_echan_chispas() {
        let con_chispas = [
            ids::ACT_EXIT_AIRBORNE,
            ids::ACT_FALLING_EXIT_AIRBORNE,
            ids::ACT_SPECIAL_EXIT_AIRBORNE,
        ];

        for (accion, l) in &LAUNCHES {
            assert_eq!(
                l.sparkles,
                con_chispas.contains(accion),
                "{accion:#010x} no clasifica bien"
            );
        }

        // Y ninguna muerte las echa: salir muerto de un cuadro no brilla.
        for a in [ids::ACT_DEATH_EXIT, ids::ACT_SPECIAL_DEATH_EXIT] {
            assert!(!launch(a).expect("está").sparkles);
        }
    }

    /// **El encadenamiento de la salida con llave: entrar por el primero dispara los cuatro.**
    ///
    /// Las cuatro ramas de la referencia no tienen ni un corte entre ellas. Y el primer
    /// fotograma es **menos uno**, que es un valor real: las animaciones normales arrancan un
    /// frame antes de su inicio. Tratarlo como «no ha empezado» perdería la aparición de la
    /// llave y los tres sonidos.
    #[test]
    fn el_encadenamiento_de_la_llave_va_en_cascada() {
        assert_eq!(key_exit_bodies(-1), 4, "la llave y los tres sonidos");
        assert_eq!(key_exit_bodies(67), 3);
        assert_eq!(key_exit_bodies(83), 2);
        assert_eq!(key_exit_bodies(111), 1);

        // Y cualquier otro fotograma, ninguna.
        for f in [0, 1, 66, 68, 110, 112, 200] {
            assert_eq!(key_exit_bodies(f), 0, "el fotograma {f} no dispara nada");
        }
    }

    /// **Los dos rangos de la salida sin gorra se solapan a propósito.**
    ///
    /// Entre el ciento doce y el ciento treinta y tres se cumplen los dos: son condiciones
    /// independientes, no ramas de un selector.
    #[test]
    fn los_rangos_de_la_salida_sin_gorra_se_solapan() {
        // Solo la mano.
        assert_eq!(no_cap_body_state(18), (true, false));
        assert_eq!(no_cap_body_state(54), (true, false));

        // Solo los ojos.
        assert_eq!(no_cap_body_state(109), (false, true));
        assert_eq!(no_cap_body_state(153), (false, true));

        // Las dos cosas.
        assert_eq!(no_cap_body_state(112), (true, true));
        assert_eq!(no_cap_body_state(133), (true, true));

        // Y ninguna.
        assert_eq!(no_cap_body_state(0), (false, false));
        assert_eq!(no_cap_body_state(200), (false, false));
    }

    /// **Los bordes derechos están excluidos.**
    ///
    /// Los tres rangos de la referencia se escriben con «menor que», y uno de ellos además en
    /// forma negada, que es fácil de leer al revés.
    #[test]
    fn los_bordes_derechos_de_la_salida_sin_gorra_se_excluyen() {
        assert!(!no_cap_body_state(17).0, "17 queda fuera");
        assert!(!no_cap_body_state(55).0, "55 también");
        assert!(!no_cap_body_state(134).0, "y 134");

        assert!(!no_cap_body_state(108).1, "108 queda fuera");
        assert!(!no_cap_body_state(154).1, "y 154");
    }

    /// Los cuatro estados y los fotogramas de la gorra son los de la referencia.
    #[test]
    fn los_estados_de_salida_son_los_de_la_referencia() {
        assert_eq!(exit_states::LANDING, 0);
        assert_eq!(exit_states::KEY, 1);
        assert_eq!(exit_states::NO_CAP, 2);
        assert_eq!(exit_states::CAP, 3);

        assert_eq!(cap_exit_frames::TAKE_OFF, 12);
        assert_eq!(cap_exit_frames::BRUSH_HAIR_FALLTHROUGH, 37);
        assert_eq!(cap_exit_frames::BRUSH_HAIR, 53);
        assert_eq!(cap_exit_frames::PUT_ON, 82);

        assert_eq!(KEY_EXIT_FRAMES, [-1, 67, 83, 111]);
    }

    /// **Las ventanas de fotograma caben en sus animaciones.**
    ///
    /// Si una ventana cayera fuera del final de su animación, nunca se dispararía y la escena
    /// se vería a medias sin que nada fallara.
    #[test]
    fn las_ventanas_caben_en_sus_animaciones() {
        use super::super::animation::{anim_metadata, ids};

        let llave = anim_metadata(ids::THROW_CATCH_KEY).expect("está");
        assert!(
            KEY_EXIT_FRAMES.iter().all(|&f| f < llave.loop_end),
            "los fotogramas de la llave deberían caber en {}",
            llave.loop_end
        );

        let gorra = anim_metadata(ids::TAKE_CAP_OFF_THEN_ON).expect("está");
        assert!(cap_exit_frames::PUT_ON < gorra.loop_end);

        let sin_gorra = anim_metadata(ids::MISSING_CAP).expect("está");
        assert!(153 < sin_gorra.loop_end, "el rango de ojos debería caber");
    }
}
