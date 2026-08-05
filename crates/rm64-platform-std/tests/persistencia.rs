//! El lazo entero: jugar, guardar, apagar, encender y que el progreso siga ahí.
//!
//! # Por qué esto va aparte de las pruebas del runner
//!
//! Todas las piezas de guardado tienen su prueba: el cuaderno sabe dónde escribe, el conductor
//! de disco imita la flash, la sesión sabe cuándo hace falta volcar. **Ninguna de las tres
//! demuestra que el juego guarde.** Entre la última acción de Mario y el byte en el disco hay
//! cinco relevos, y un fallo en cualquiera de ellos deja las pruebas de unidad verdes.
//!
//! Estas pruebas apagan y encienden: construyen un runner, juegan, y construyen **otro** sobre
//! el mismo fichero. Es lo más parecido a reiniciar la consola que se puede hacer sin una.
//!
//! # Por qué el progreso que se prueba es una puerta y no una estrella
//!
//! Porque las banderas de puerta son, hoy, el único progreso que llega de verdad a la partida
//! durante el bucle de juego. Una prueba con estrellas pasaría por caminos que todavía no están
//! conectados y demostraría menos de lo que parece.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use rm64_core::objects::door_interact::save_flags;
use rm64_core::save::SaveReport;
use rm64_core::ControllerState;
use rm64_platform_std::HostRunner;

/// Una ruta temporal distinta por prueba, que se borra sola.
struct Temporal(PathBuf);

impl Temporal {
    fn nueva(nombre: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let ruta =
            std::env::temp_dir().join(format!("rm64-e2e-{nombre}-{}-{n}.sav", std::process::id()));
        let _ = fs::remove_file(&ruta);
        Self(ruta)
    }
}

impl Drop for Temporal {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("tmp"));
    }
}

/// Abre la puerta con llave, que es lo que mete progreso real en la partida.
fn abrir_puerta_con_llave(r: &mut HostRunner) {
    r.save.apply_flags(save_flags::HAVE_KEY_2, 0);

    r.sim.mario.used_door = Some(rm64_core::mario::UsedDoor {
        x: 0.0,
        z: 0.0,
        yaw: 0,
        param: 1,
        action: 0,
    });
    r.sim
        .mario
        .set_action(rm64_core::mario::cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR);

    let mut frames = 0;
    while r.sim.mario.action == rm64_core::mario::cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR {
        r.step_simulation(ControllerState::NEUTRAL);
        frames += 1;
        assert!(frames <= 400, "la escena de la puerta debería terminar");
    }
}

/// Sale del curso y elige guardar, hasta que el volcado ocurra de verdad.
///
/// Devuelve cuántos frames hicieron falta. Falla si nunca llega a guardar: un lazo abierto no
/// puede pasar por «todavía no».
fn salir_del_curso_y_guardar(r: &mut HostRunner) -> u32 {
    r.sim.mario.floor_height = 0.0;
    r.sim.mario.num_coins = 3;
    r.sim.mario.num_stars = 40;
    r.sim.mario.prev_num_stars_for_dialog = 40;
    r.sim
        .mario
        .set_action(rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG);

    let mut pulsando = ControllerState::NEUTRAL;
    pulsando.buttons = rm64_core::buttons::A;

    for frames in 1..=600 {
        r.step_simulation(pulsando);
        if r.ultimo_guardado.is_some() {
            return frames;
        }
    }

    panic!("la partida nunca llegó a escribirse");
}

/// **Una puerta abierta sobrevive a apagar la consola.**
///
/// Es la prueba de que el lazo está cerrado: nada de lo que hay entre la acción de Mario y el
/// fichero puede estar desconectado si esto pasa.
#[test]
fn una_puerta_abierta_sobrevive_al_reinicio() {
    let t = Temporal::nueva("puerta");

    let flags_guardadas = {
        let mut r = HostRunner::con_partida(&t.0).expect("sin fichero no es un error");
        assert_eq!(r.save.file().flags, 0, "empieza en blanco");

        abrir_puerta_con_llave(&mut r);
        assert_ne!(
            r.save.file().flags & save_flags::UNLOCKED_UPSTAIRS_DOOR,
            0,
            "la puerta debería quedar marcada en memoria"
        );
        assert!(r.save.is_dirty(), "y pendiente de volcar");

        salir_del_curso_y_guardar(&mut r);
        assert!(!r.save.is_dirty(), "ya no queda nada pendiente");
        assert_eq!(r.error_de_guardado, None);

        r.save.file().flags
    };

    // Y ahora se enciende otra vez.
    let r2 = HostRunner::con_partida(&t.0).expect("carga");

    assert_eq!(r2.save.file().flags, flags_guardadas, "la partida entera");
    assert_ne!(
        r2.save.file().flags & save_flags::UNLOCKED_UPSTAIRS_DOOR,
        0,
        "la puerta sigue abierta"
    );
    assert_eq!(
        r2.save.file().flags & save_flags::HAVE_KEY_2,
        0,
        "y la llave sigue gastada"
    );
    assert!(!r2.save.is_dirty(), "recién cargada no hay nada que volcar");
}

/// **La petición repetida de la escena gasta UNA sola ranura del cuaderno.**
///
/// La escena de salida reemite la petición de guardado en cada frame. Sin la marca de cambios
/// pendientes, una escena de dos segundos gastaría el cuaderno entero —sesenta y cuatro
/// ranuras— y forzaría un borrado para escribir sesenta veces exactamente los mismos bytes.
///
/// Que el informe siga diciendo «ranura 0» después de cien frames más es lo que lo demuestra.
#[test]
fn la_escena_entera_gasta_una_sola_ranura() {
    let t = Temporal::nueva("ranura");
    let mut r = HostRunner::con_partida(&t.0).expect("arranca");

    abrir_puerta_con_llave(&mut r);
    salir_del_curso_y_guardar(&mut r);
    assert_eq!(r.ultimo_guardado, Some(SaveReport::Appended { slot: 0 }));

    let mut pulsando = ControllerState::NEUTRAL;
    pulsando.buttons = rm64_core::buttons::A;
    for _ in 0..100 {
        r.step_simulation(pulsando);
    }

    assert_eq!(
        r.ultimo_guardado,
        Some(SaveReport::Appended { slot: 0 }),
        "ni una ranura más"
    );
}

/// **Sin fichero configurado no se escribe nada, y el juego funciona igual.**
///
/// Es lo que mantiene reproducibles los golden traces: `HostRunner::new()` no toca el disco
/// pase lo que pase, así que el mismo `.inp` da siempre el mismo trace.
#[test]
fn sin_fichero_configurado_el_juego_va_igual_pero_no_escribe() {
    let mut r = HostRunner::new();
    assert!(r.almacen.is_none());

    abrir_puerta_con_llave(&mut r);
    assert_ne!(r.save.file().flags & save_flags::UNLOCKED_UPSTAIRS_DOOR, 0);

    let mut pulsando = ControllerState::NEUTRAL;
    pulsando.buttons = rm64_core::buttons::A;
    for _ in 0..600 {
        r.step_simulation(pulsando);
    }

    assert_eq!(r.ultimo_guardado, None, "no se escribió nada");
    assert_eq!(r.error_de_guardado, None, "y tampoco falló nada");
}

/// **Dos partidas guardadas seguidas van a ranuras distintas y gana la segunda.**
///
/// Comprueba que el cuaderno avanza de verdad entre sesiones y que al cargar se coge la última,
/// que es lo que el número de generación decide.
#[test]
fn la_segunda_sesion_escribe_al_lado_y_gana() {
    let t = Temporal::nueva("dos");

    {
        let mut r = HostRunner::con_partida(&t.0).expect("arranca");
        abrir_puerta_con_llave(&mut r);
        salir_del_curso_y_guardar(&mut r);
        assert_eq!(r.ultimo_guardado, Some(SaveReport::Appended { slot: 0 }));
    }

    {
        let mut r = HostRunner::con_partida(&t.0).expect("carga");
        // Un progreso distinto: la otra llave.
        r.save.apply_flags(save_flags::HAVE_KEY_1, 0);
        salir_del_curso_y_guardar(&mut r);
        assert_eq!(
            r.ultimo_guardado,
            Some(SaveReport::Appended { slot: 1 }),
            "al lado, sin borrar nada"
        );
    }

    let r = HostRunner::con_partida(&t.0).expect("carga");
    assert_ne!(
        r.save.file().flags & save_flags::UNLOCKED_UPSTAIRS_DOOR,
        0,
        "lo de la primera sesión sigue"
    );
    assert_ne!(
        r.save.file().flags & save_flags::HAVE_KEY_1,
        0,
        "y lo de la segunda también"
    );
}
