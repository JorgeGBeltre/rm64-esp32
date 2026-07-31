//! Comportamientos de objetos: qué son una vez compilados.
//!
//! Conforme a ADR-023. Los scripts `bhv_*` de la referencia se compilan en build time a los
//! descriptores de este módulo, y **no hay intérprete en runtime**: lo que llega al ESP32 es
//! una tabla de constantes.
//!
//! # Un script de comportamiento es andamiaje, no comportamiento
//!
//! Es el hallazgo que ordena todo este módulo. De los 6.110 renglones de bytecode de la
//! referencia, el comando más frecuente con diferencia es **llamar a una función nativa**:
//! 751 de ellos. El bytecode monta el objeto —en qué lista va, su caja de colisión, su
//! gravedad, qué animaciones carga— y luego cede el control a código C escrito a mano.
//!
//! Ese código nativo son 226 ficheros y ~31.000 renglones, y **no está aquí**. Aquí está lo
//! que el bytecode sí describe, que es la mitad mecánica y la que se puede generar.
//!
//! # La forma regular cubre el 89%
//!
//! De los 533 scripts, 473 tienen la misma forma: unos cuantos comandos de preparación, un
//! bucle, y dentro del bucle una o dos llamadas nativas. Esos se compilan a un
//! [`Behavior`] plano sin control de flujo ninguno.
//!
//! Los 60 restantes usan saltos, repeticiones contadas o varios bucles. No se inventan: se
//! marcan como no compilados y quien los necesite lo sabrá.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

/// En qué lista de proceso vive un objeto.
///
/// El orden decide **en qué orden se actualizan los objetos**, y eso es observable: dos
/// objetos que interactúan dan resultados distintos según cuál corra antes.
///
/// Valores de `src/game/object_list_processor.h:33-53`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ObjectList {
    /// Mario.
    Player = 0,
    /// Sin usar.
    Unused1 = 1,
    /// Cosas que destruyen otras cosas.
    Destructive = 2,
    /// Sin usar.
    Unused3 = 3,
    /// Actores generales: la mayoría de los enemigos.
    GenActor = 4,
    /// Actores empujables.
    Pushable = 5,
    /// Objetos de nivel: estrellas, corazones.
    Level = 6,
    /// Sin usar.
    Unused7 = 7,
    /// Por defecto.
    #[default]
    Default = 8,
    /// Objetos con superficie de colisión propia.
    Surface = 9,
    /// Postes y similares.
    PoleLike = 10,
    /// Generadores.
    Spawner = 11,
    /// Objetos prescindibles: se descartan si hay demasiados.
    Unimportant = 12,
}

/// Caja de colisión de un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Hitbox {
    /// Radio horizontal.
    pub radius: f32,
    /// Altura.
    pub height: f32,
    /// Radio de la caja que choca contra paredes. Puede diferir del de interacción.
    pub wall_radius: f32,
    /// Cuánto baja el suelo de la caja respecto al origen del objeto.
    pub downwards_offset: f32,
}

/// Constantes físicas de un objeto.
///
/// Equivalente a los argumentos de `SET_OBJ_PHYSICS`. Son las mismas para todas las
/// instancias de un comportamiento, y por eso viven en el descriptor y no en el objeto.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Physics {
    /// Gravedad. Negativa hacia abajo.
    pub gravity: f32,
    /// Cuánto rebota al tocar el suelo.
    pub bounciness: f32,
    /// Resistencia del aire.
    pub drag_strength: f32,
    /// Rozamiento con el suelo.
    pub friction: f32,
    /// Flotabilidad en agua.
    pub buoyancy: f32,
}

/// Función nativa a la que cede el control un comportamiento.
///
/// **Es el punto donde el bytecode se acaba y empieza el trabajo de verdad.** Cada variante
/// corresponde a una función `bhv_*` de la referencia; el compilador de build time las
/// reconoce por nombre y aquí se implementan una a una.
///
/// Que sea un `enum` y no un puntero a función es lo que permite `#![forbid(unsafe_code)]` y
/// hace que un comportamiento se pueda volcar a un golden trace como un número.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NativeHook {
    /// Sin implementar todavía. El objeto existe y no hace nada.
    ///
    /// No es un fallo: es el estado inicial de los ~120 comportamientos, y hace que un
    /// objeto sin lógica sea visible e inerte en vez de invisible o de romper el frame.
    #[default]
    Unimplemented,
    /// Girar sobre el eje vertical a velocidad constante.
    SpinAroundY,
    /// Moneda que se recoge al tocarla.
    CoinLoop,
    /// Estrella que se recoge al tocarla.
    StarLoop,
}

/// Un comportamiento compilado.
///
/// Es lo que sale del bytecode: **datos, no código**. Un objeto con este descriptor se monta
/// y se actualiza sin interpretar nada.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Behavior {
    /// En qué lista se procesa.
    pub list: ObjectList,
    /// Banderas del objeto, acumuladas de los comandos que las ponen.
    pub flags: u32,
    /// Caja de colisión, si el script la define.
    pub hitbox: Option<Hitbox>,
    /// Constantes físicas, si el script las define.
    pub physics: Option<Physics>,
    /// Tipo de interacción con Mario, si la tiene.
    pub interact_type: u32,
    /// Escala uniforme.
    pub scale: f32,
    /// Si se dibuja siempre de cara a la cámara.
    pub billboard: bool,
    /// Si al aparecer se pega al suelo.
    pub drop_to_floor: bool,
    /// Qué se ejecuta una vez, al crearse.
    pub init: NativeHook,
    /// Qué se ejecuta cada frame.
    pub loop_hook: NativeHook,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            list: ObjectList::Default,
            flags: 0,
            hitbox: None,
            physics: None,
            interact_type: 0,
            // Uno y no cero: un objeto sin comando de escala se dibuja a tamaño natural.
            scale: 1.0,
            billboard: false,
            drop_to_floor: false,
            init: NativeHook::Unimplemented,
            loop_hook: NativeHook::Unimplemented,
        }
    }
}

impl Behavior {
    /// Si el comportamiento tiene lógica propia implementada.
    ///
    /// Un comportamiento sin lógica **no es un error**: el objeto se monta, ocupa su sitio y
    /// se dibuja. Simplemente no hace nada. Distinguirlo permite medir el avance sin
    /// confundirlo con un fallo.
    #[must_use]
    pub const fn is_implemented(&self) -> bool {
        !matches!(self.init, NativeHook::Unimplemented)
            || !matches!(self.loop_hook, NativeHook::Unimplemented)
    }
}

/// Por qué un script no se pudo compilar.
///
/// Se registran en vez de descartarse en silencio: un comportamiento que falta y nadie
/// menciona reaparece como «este enemigo no se mueve» meses después.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompileSkip {
    /// Usa saltos, llamadas o retornos.
    ControlFlow,
    /// Usa repeticiones contadas.
    CountedRepeat,
    /// Tiene más de un bucle.
    MultipleLoops,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_assets::behaviors;

    /// **Los 533 scripts de la referencia se leen, y 60 se marcan sin compilar.**
    ///
    /// Los números importan: si la extracción se rompiera y leyera la mitad, el juego
    /// arrancaría con la mitad de los objetos inertes y nadie sabría por qué.
    #[test]
    fn se_leen_todos_los_scripts_de_la_referencia() {
        assert_eq!(behaviors::BEHAVIOR_COUNT, 533);
        assert_eq!(
            behaviors::BEHAVIOR_SKIPPED,
            60,
            "los que usan saltos o repeticiones contadas"
        );

        // El 89% compila entero.
        let compilados = behaviors::BEHAVIOR_COUNT - behaviors::BEHAVIOR_SKIPPED;
        assert_eq!(compilados, 473);
    }

    /// La estrella se compila con lo que dice su script.
    ///
    /// Comprobado a mano contra `data/behavior_data.c`: lista de nivel, la bandera de
    /// actualizar posición, dos inicializaciones y un bucle.
    #[test]
    fn la_estrella_se_compila_como_su_script() {
        let b = behaviors::behavior("bhvStar").expect("debería existir");

        assert_eq!(b.list, ObjectList::Level as u8);
        assert_eq!(b.flags, 1, "actualizar posición y ángulo");
        assert_eq!(b.init, &["bhv_init_room", "bhv_collect_star_init"]);
        assert_eq!(b.loop_fn, &["bhv_collect_star_loop"]);
        assert_eq!(b.skip, None);
    }

    /// **Las llamadas se guardan todas, no solo la primera.**
    ///
    /// 98 scripts tienen más de una llamada de bucle. Con solo la primera, esos objetos
    /// harían la mitad de lo que deben — un fallo mucho peor de diagnosticar que uno que
    /// declaradamente falta.
    #[test]
    fn se_guardan_todas_las_llamadas_nativas() {
        let con_varias = behaviors::BEHAVIORS
            .iter()
            .filter(|(_, b)| b.loop_fn.len() > 1)
            .count();

        assert!(
            con_varias > 50,
            "debería haber decenas con varias llamadas, hay {con_varias}"
        );

        // Y la estrella tiene dos inicializaciones, no una.
        let estrella = behaviors::behavior("bhvStar").expect("existe");
        assert_eq!(estrella.init.len(), 2);
    }

    /// La tabla está ordenada, que es lo que permite buscar por nombre sin recorrerla.
    #[test]
    fn la_tabla_de_comportamientos_esta_ordenada() {
        for par in behaviors::BEHAVIORS.windows(2) {
            assert!(
                par[0].0 < par[1].0,
                "desordenada en {} / {}",
                par[0].0,
                par[1].0
            );
        }

        // Y la búsqueda encuentra y falla como debe.
        assert!(behaviors::behavior("bhvYellowCoin").is_some());
        assert!(behaviors::behavior("bhvNoExiste").is_none());
    }

    /// **Un script no compilado dice por qué.**
    ///
    /// Descartarlos en silencio haría que un enemigo quieto pareciera un fallo de física en
    /// vez de un comportamiento que falta.
    #[test]
    fn un_script_no_compilado_dice_por_que() {
        // Sin heap: se cuenta y se valida sobre la marcha en vez de recolectar.
        let mut n = 0;
        for (nombre, b) in &behaviors::BEHAVIORS {
            if let Some(motivo) = b.skip {
                n += 1;
                assert!(
                    matches!(motivo, "ControlFlow" | "CountedRepeat" | "MultipleLoops"),
                    "{nombre} tiene un motivo desconocido: {motivo}"
                );
            }
        }
        assert_eq!(n, behaviors::BEHAVIOR_SKIPPED);
    }

    /// Las banderas se resuelven de verdad, no a cero.
    ///
    /// Una bandera sin resolver produce un objeto que existe y se comporta mal, que es mucho
    /// peor de diagnosticar que uno que falta.
    #[test]
    fn las_banderas_se_resuelven_de_verdad() {
        let con_flags = behaviors::BEHAVIORS
            .iter()
            .filter(|(_, b)| b.flags != 0)
            .count();

        assert!(
            con_flags > 300,
            "la mayoría de los scripts ponen banderas, resueltas hay {con_flags}"
        );
    }

    /// Los índices de lista son los de la referencia.
    ///
    /// **El orden es observable**: decide en qué orden se actualizan los objetos, y dos que
    /// interactúan dan resultados distintos según cuál corra antes.
    #[test]
    fn los_indices_de_lista_son_los_de_la_referencia() {
        assert_eq!(ObjectList::Player as u8, 0);
        assert_eq!(ObjectList::Destructive as u8, 2);
        assert_eq!(ObjectList::GenActor as u8, 4);
        assert_eq!(ObjectList::Pushable as u8, 5);
        assert_eq!(ObjectList::Level as u8, 6);
        assert_eq!(ObjectList::Default as u8, 8);
        assert_eq!(ObjectList::Surface as u8, 9);
        assert_eq!(ObjectList::PoleLike as u8, 10);
        assert_eq!(ObjectList::Spawner as u8, 11);
        assert_eq!(ObjectList::Unimportant as u8, 12);
    }

    /// Un comportamiento por defecto se dibuja a tamaño natural.
    ///
    /// La escala arranca en uno y no en cero: un script sin comando de escala tiene que
    /// producir un objeto visible, no uno de tamaño nulo.
    #[test]
    fn la_escala_por_defecto_es_uno() {
        assert_eq!(Behavior::default().scale, 1.0);
    }

    /// **Un comportamiento sin lógica no es un error.**
    ///
    /// El objeto se monta y se queda quieto. Distinguirlo de uno implementado permite medir
    /// el avance sin confundirlo con un fallo.
    #[test]
    fn un_comportamiento_sin_logica_no_es_un_error() {
        let vacio = Behavior::default();
        assert!(!vacio.is_implemented());

        let con_bucle = Behavior {
            loop_hook: NativeHook::CoinLoop,
            ..Behavior::default()
        };
        assert!(con_bucle.is_implemented());

        // Basta con tener una de las dos.
        let solo_init = Behavior {
            init: NativeHook::SpinAroundY,
            ..Behavior::default()
        };
        assert!(solo_init.is_implemented());
    }

    /// Un comportamiento por defecto no monta caja ni física.
    ///
    /// `None` y no un valor neutro: un objeto sin caja **no colisiona**, que no es lo mismo
    /// que colisionar con radio cero.
    #[test]
    fn sin_caja_no_es_lo_mismo_que_caja_de_radio_cero() {
        let b = Behavior::default();
        assert_eq!(b.hitbox, None);
        assert_eq!(b.physics, None);
    }
}
