//! Cuánto mundo está conectado, fijado en números.
//!
//! # Por qué esto es una prueba y no solo un informe
//!
//! `medir-mundo` imprime estas cifras y hay que acordarse de mirarlas. Las que importan van
//! aquí, donde un cambio que las mueva rompe algo en vez de pasar desapercibido.
//!
//! Lo que fija no es rendimiento ni fidelidad: es **cobertura**. Que los 873 objetos del juego
//! sigan llegando a su comportamiento compilado, y que la cuenta de los que aún no ejecuta nadie
//! no crezca en silencio.
//!
//! # Los números son de menos y no de igual
//!
//! `assert!(x >= n)` y no `assert_eq!`, salvo donde la igualdad significa algo. Implementar un
//! comportamiento sube la cobertura y no debe romper la prueba; perderla, sí.
//!
//! # Se salta solo si falta el blob
//!
//! Igual que `golden.rs`: sin `RM64_DECOMP` el crate compila y las áreas vienen vacías, así que
//! esto no podría medir nada. Se detecta y se salta, en vez de fallar por una causa ajena.

use rm64_core::level::LevelId;
use rm64_platform_std::HostRunner;

/// Dónde vive el blob, desde este crate.
const BLOB: &str = "../../target/assets.bin";

/// Si el blob de colisión trae geometría.
fn hay_geometria() -> bool {
    rm64_assets::collision::AREA_COUNT > 0
}

/// Un runner con los assets cargados, o `None` si el blob no está.
fn runner() -> Option<HostRunner> {
    let mut r = HostRunner::new();
    r.cargar_assets(BLOB).ok()?;
    Some(r)
}

/// Recorre todas las áreas con contenido, llamando a `f` con un runner ya poblado.
fn por_cada_area(mut f: impl FnMut(&HostRunner, usize, usize)) {
    for v in 0..=u8::MAX {
        let Some(nivel) = LevelId::from_u8(v) else {
            continue;
        };
        if nivel.folder().is_none() {
            continue;
        }

        for area in 0..=8_u8 {
            // Runner nuevo por área: `poblar_area` instancia y no reemplaza.
            let Some(mut r) = runner() else { return };
            let (superficies, objetos, _) = r.entrar_y_colocar(nivel, area, 0x0A);
            if superficies == 0 && objetos == 0 {
                continue;
            }
            f(&r, superficies, objetos);
        }
    }
}

/// Igual que [`por_cada_area`], pero habiendo simulado un frame.
///
/// Existe porque parte del estado del motor no se escribe al entrar en el área sino al correr:
/// la partición dinámica es el caso, y sin el frame se mide siempre cero.
fn por_cada_area_simulada(mut f: impl FnMut(&HostRunner)) {
    for v in 0..=u8::MAX {
        let Some(nivel) = LevelId::from_u8(v) else {
            continue;
        };
        if nivel.folder().is_none() {
            continue;
        }

        for area in 0..=8_u8 {
            let Some(mut r) = runner() else { return };
            let (superficies, objetos, _) = r.entrar_y_colocar(nivel, area, 0x0A);
            if superficies == 0 && objetos == 0 {
                continue;
            }
            r.step_simulation(rm64_core::ControllerState::default());
            f(&r);
        }
    }
}

/// **Todos los objetos del mundo llegan a su comportamiento de la referencia.**
///
/// # Qué caza
///
/// El blob guardaba el comportamiento como un número de siete valores —`BehaviorType`— y tiraba
/// el nombre. Con 233 comportamientos distintos en el mundo, eso dejaba a 801 de los 873 objetos
/// sin forma de encontrar su script compilado: sin física, sin caja, sin escala y con el
/// billboard adivinado a partir de siete casos.
///
/// Hoy el índice viaja en `Spawn::bhv` y resuelve el 100 %. Si alguien vuelve a colapsarlo, o si
/// el blob se genera contra una referencia distinta de la que compiló `BEHAVIORS`, esto se cae.
#[test]
fn todos_los_objetos_llegan_a_su_comportamiento() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    let mut total = 0;
    let mut resueltos = 0;

    por_cada_area(|r, _, _| {
        for obj in r.sim.objects.active_objects() {
            total += 1;
            if obj.comportamiento().is_some() {
                resueltos += 1;
            }
        }
    });

    assert!(
        total >= 2_780,
        "el mundo extraído declara >= 2 780 objetos activos, ahora {total}"
    );
    assert_eq!(
        resueltos,
        total,
        "{} objetos sin comportamiento compilado: el índice del blob no resuelve",
        total - resueltos
    );
}

/// **La física de los objetos sale de la referencia, no de un cero por defecto.**
///
/// # El fallo que esto fija
///
/// El compilador de comportamientos partía los argumentos por comas y les hacía `trim`, pero
/// los scripts los anotan con comentarios: `SET_OBJ_PHYSICS(/*Gravity*/ -400, ...)`. El primer
/// campo era `/*Gravity*/ -400`, `parse_num` no lo entendía y devolvía cero.
///
/// La tabla salía **entera de ceros y llena**: `Some((0.0, 0.0, 0.0, 0.0, 0.0))` no es `None`,
/// así que preguntar «¿trae física?» respondía que sí. Con las cajas pasaba lo mismo. No rompía
/// nada porque no la leía nadie; en cuanto los objetos se conectaron a sus comportamientos, se
/// convirtió en 873 objetos sin gravedad y sin caja.
///
/// Además la referencia divide los cinco valores entre 100 (`behavior_script.c:788`) y el
/// extractor los guardaba crudos, que es un factor de cien en la gravedad.
///
/// Medido después de las dos correcciones: 53 de los 873 traen `physics`, **35 con gravedad
/// distinta de cero**, y los objetos que se mueven pasaron de 2 a 36.
#[test]
fn la_fisica_de_los_objetos_es_la_de_la_referencia() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    let mut con_fisica = 0;
    let mut con_gravedad_aplicada = 0;

    por_cada_area(|r, _, _| {
        for obj in r.sim.objects.active_objects() {
            let Some(b) = obj.comportamiento() else {
                continue;
            };
            let Some((gravedad, _, _, rozamiento, _)) = b.physics else {
                continue;
            };
            con_fisica += 1;

            // El valor del script tiene que haber llegado al objeto, no quedarse en la tabla.
            assert_eq!(
                obj.gravity,
                gravedad,
                "la gravedad de «{}» no llegó al objeto",
                obj.comportamiento().map_or("?", |_| "el comportamiento")
            );
            assert_eq!(obj.friction, rozamiento);

            if gravedad != 0.0 {
                con_gravedad_aplicada += 1;
            }
        }
    });

    assert!(
        con_fisica >= 53,
        "53 objetos traían física de la referencia, ahora {con_fisica}"
    );
    // El número exacto, no «más de cero»: si vuelve a caer a cero significa que los argumentos
    // han dejado de parsearse, y ese fallo se disfraza de tabla llena.
    assert!(
        con_gravedad_aplicada >= 35,
        "35 objetos del mundo tenían gravedad de la referencia, ahora {con_gravedad_aplicada}: \
         mira si el compilador de comportamientos sigue quitando los comentarios de los argumentos"
    );
}

/// **La deuda de comportamientos no crece en silencio.**
///
/// # Qué es este número
///
/// Objetos cuyo script declara una función de bucle que **nadie ejecuta**. Son 652 de 873: el
/// 74 % del mundo está quieto no por falta de datos, sino por falta de intérprete.
///
/// La prueba es un techo y no un suelo. Implementar funciones lo baja y eso es lo que se quiere;
/// que suba significa que han entrado objetos nuevos sin nada que los mueva.
///
/// **Nueve de las 170 funciones distintas cubren la mitad de los objetos**, y la primera de
/// todas —`load_object_collision_model`, 214 objetos— no es un comportamiento: es hacer sólido
/// al objeto. Ver `medir-mundo` para el reparto completo.
#[test]
fn la_deuda_de_comportamientos_no_crece() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    let mut sin_ejecutor = 0;

    por_cada_area(|r, _, _| {
        for obj in r.sim.objects.active_objects() {
            if obj.tiene_bucle_sin_ejecutor() {
                sin_ejecutor += 1;
            }
        }
    });

    assert!(
        sin_ejecutor <= 105,
        "la deuda bajó a <= 105 objetos decorativos sin ejecutor y ahora es de {sin_ejecutor}"
    );
}

/// **La colisión de objeto se carga durante una partida de verdad, y se sabe cuánta.**
///
/// # Por qué esta prueba existe
///
/// Los ocho golden traces siguieron dando el mismo byte después de conectar la colisión
/// dinámica. Eso admite dos lecturas —«no cambia nada porque no hace falta» y «no cambia nada
/// porque no funciona»— y hay que distinguirlas, porque este proyecto ya ha tenido tres cosas
/// construidas que no leía nadie.
///
/// Aquí se corre la secuencia entera y se mira el pico de superficies cargadas. Medido:
///
/// - En Jolly Roger Bay, donde corre `water`, hay 45 objetos con colisión y 927 triángulos. En
///   el punto de aparición se cargan **cero**: el barco hundido y los postes están a más de las
///   1 000 unidades de `RADIO_COLISION`.
/// - En Distant Dundee Dock área 2 se cargan **306** nada más aparecer, casi todos del submarino.
///
/// O sea que los traces no cambiaron por la primera razón. Si algún día esta prueba diera cero
/// en un área que sí tiene objetos cerca, el problema sería otro.
#[test]
fn la_colision_de_objeto_se_carga_en_partida() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    // El área con más colisión de objeto cargable de golpe. Ver la nota.
    let Some(mut r) = runner() else { return };
    r.entrar_y_colocar(LevelId::Ddd, 2, 0x0A);

    for _ in 0..30 {
        r.step_simulation(rm64_core::ControllerState::default());
    }

    let cargadas = r.sim.colision_dinamica.len();
    assert!(
        cargadas > 0,
        "en DDD área 2 hay 306 triángulos de colisión de objeto al alcance y se cargaron {cargadas}"
    );
    assert_eq!(
        r.sim.colision_dinamica.perdidas(),
        0,
        "el depósito de {} se quedó corto",
        rm64_core::collision::dinamica::MAX_DYNAMIC_SURFACES
    );
    assert_eq!(
        r.sim.colision_dinamica.entradas_perdidas(),
        0,
        "las entradas de celda se quedaron cortas"
    );
}

/// **Ninguna área desborda el depósito dinámico.**
///
/// El tope es 512 y el peor caso medido 306. Esta prueba es la que avisa si entra geometría
/// nueva —o si alguien sube `RADIO_COLISION`— y el margen se come.
///
/// Que se pierdan superficies no revienta nada: se cuentan. Pero son plataformas por las que se
/// cae, y eso no se puede quedar sin decir.
#[test]
fn ningun_area_desborda_la_particion_dinamica() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    let mut peor = 0;

    // **Hay que simular un frame, no basta con entrar.** La partición dinámica se llena en
    // `step_simulation`; mirarla justo después de `entrar_y_colocar` da cero siempre, y un cero
    // así se lee como «no hay colisión de objeto» en vez de como «todavía no se ha corrido».
    por_cada_area_simulada(|r| {
        assert_eq!(
            r.sim.colision_dinamica.perdidas(),
            0,
            "superficies dinámicas perdidas: el depósito de {} se quedó corto",
            rm64_core::collision::dinamica::MAX_DYNAMIC_SURFACES
        );
        assert_eq!(r.sim.colision_dinamica.entradas_perdidas(), 0);
        peor = peor.max(r.sim.colision_dinamica.len());
    });

    assert!(
        peor <= rm64_core::collision::dinamica::MAX_DYNAMIC_SURFACES,
        "el peor caso ({peor}) no cabe"
    );
    assert!(
        peor >= 306,
        "el peor caso medido eran 306 superficies y ahora son {peor}: \
         si ha bajado, la carga ha dejado de funcionar"
    );
}

/// **Mario viaja con una plataforma que se mueve.**
///
/// # Es la prueba de la tubería entera, no de la aritmética
///
/// La aritmética del desplazamiento la cubren los tests de `objects::plataforma`. Lo que esto
/// comprueba es que las cinco piezas se encuentran: el objeto tiene malla, la malla entra en la
/// partición dinámica, `find_floor` la devuelve, el suelo devuelto sabe de quién es, y el
/// arrastre corre en el sitio del frame donde tiene que correr.
///
/// Cualquiera de las cinco puede fallar sin romper nada más, y entonces Mario se queda quieto
/// mientras la plataforma se va — que es lo que hacía antes de todo esto.
///
/// # El primer frame no arrastra, y es correcto
///
/// La referencia detecta la plataforma **al final** del frame y la aplica al principio del
/// siguiente (`object_list_processor.c:654` y `:670`). Así que hacen falta dos pasos: en el
/// primero Mario se posa y se anota la plataforma; en el segundo se mueve con ella.
#[test]
fn mario_viaja_con_la_plataforma() {
    use rm64_core::objects::BehaviorType;
    use rm64_math::Vec3f;

    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }
    let Some(mut r) = runner() else { return };

    // Una plataforma de verdad de la referencia: la sub-plataforma de tablero de ajedrez, que
    // trae 12 triángulos de colisión y mide 512×512.
    let bhv = rm64_assets::behaviors::BEHAVIORS
        .binary_search_by_key(&"bhvCheckerboardPlatformSub", |(n, _)| n)
        .expect("la referencia trae esta plataforma");

    let id = r
        .sim
        .objects
        .spawn_del_nivel(
            Vec3f::new(0.0, 0.0, 0.0),
            BehaviorType::MovingPlatform,
            0,
            0,
            bhv as u16,
        )
        .expect("cabe en el pool");

    assert!(
        r.sim
            .objects
            .get(id)
            .and_then(rm64_core::objects::GameObject::malla_de_colision)
            .is_some(),
        "la plataforma tiene que traer malla de colisión"
    );

    // Mario justo encima de ella. La losa está a y=26 en su cara superior.
    r.sim.mario.pos = Vec3f::new(0.0, 26.0, 0.0);

    // Frame uno: se posa y se anota la plataforma.
    r.step_simulation(rm64_core::ControllerState::default());
    assert!(
        !r.sim.colision_dinamica.is_empty(),
        "la colisión de la plataforma tenía que cargarse"
    );
    assert_eq!(
        r.sim.plataforma_de_mario,
        Some(id),
        "Mario tenía que quedar registrado sobre la plataforma"
    );

    // Ahora la plataforma se mueve. Nada la mueve sola: no hay ejecutor de comportamientos.
    if let Some(obj) = r.sim.objects.get_mut(id) {
        obj.vel = Vec3f::new(20.0, 0.0, 0.0);
        obj.pos.x += 20.0;
    }

    let antes = r.sim.mario.pos.x;
    r.step_simulation(rm64_core::ControllerState::default());

    assert!(
        (r.sim.mario.pos.x - antes - 20.0).abs() < 0.01,
        "Mario tenía que viajar las 20 unidades de la plataforma: {antes} → {}",
        r.sim.mario.pos.x
    );
}

/// **El pool aguanta el área más poblada del juego.**
///
/// Jolly Roger Bay declara 74 objetos en un área. Con `MAX_OBJECTS = 240` sobra, pero el margen
/// se estrecha en cuanto los comportamientos empiecen a crear objetos —una formación de monedas
/// son ocho— y entonces el área que rebose lo hará en silencio: `spawn` devuelve `None` y el
/// mundo sale incompleto sin que nada falle.
#[test]
fn ningun_area_desborda_el_pool() {
    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }

    let mut peor = 0;

    por_cada_area(|r, _, entraron| {
        let declarados = r.spawns_declarados();
        assert_eq!(
            declarados, entraron,
            "un área declara {declarados} objetos y solo entraron {entraron}: el pool de {} se llenó",
            rm64_core::objects::MAX_OBJECTS
        );
        peor = peor.max(declarados);
    });

    assert!(
        peor >= 74,
        "el área más poblada tenía 74 objetos, ahora {peor}"
    );
}

/// **Mario gira y se desplaza sobre una plataforma cuyo propio ejecutor la hace rotar.**
///
/// A diferencia de [`mario_viaja_con_la_plataforma`], aquí nadie escribe `vel` ni `angle_vel` a
/// mano desde fuera: el script compilado de `bhvWFRotatingWoodenPlatform` corre su bucle nativo,
/// espera sus 61 frames de pausa, arranca a `0x100` unidades angulares por frame y arrastra tanto
/// la posición excéntrica como el rumbo de Mario.
#[test]
fn mario_gira_sobre_una_plataforma_con_ejecutor_propio() {
    use rm64_core::objects::BehaviorType;
    use rm64_math::Vec3f;

    if !hay_geometria() || runner().is_none() {
        eprintln!("sin blob de assets: se salta");
        return;
    }
    let Some(mut r) = runner() else { return };

    let bhv = rm64_assets::behaviors::BEHAVIORS
        .binary_search_by_key(&"bhvWFRotatingWoodenPlatform", |(n, _)| n)
        .expect("la referencia trae bhvWFRotatingWoodenPlatform");

    // A y=200 para quedar por encima del triángulo estático de prueba (y=0) de `HostRunner::new`.
    let origen_plat = Vec3f::new(0.0, 200.0, 0.0);
    let id = r
        .sim
        .objects
        .spawn_del_nivel(origen_plat, BehaviorType::MovingPlatform, 0, 0, bhv as u16)
        .expect("cabe en el pool");

    // Encontrar la altura exacta de la cara superior de la plataforma en un punto excéntrico.
    r.sim
        .objects
        .cargar_colisiones(&mut r.sim.colision_dinamica, Vec3f::new(150.0, 400.0, 0.0));
    let grid = r
        .sim
        .level_surfaces
        .grid()
        .con_dinamica(&r.sim.colision_dinamica);
    let cara = grid
        .find_floor(Vec3f::new(150.0, 500.0, 0.0))
        .expect("la plataforma de madera cubre x=150, z=0");
    assert!(
        cara.surface.es_dinamica(),
        "el suelo encontrado debe ser la plataforma dinámica y no el plano de prueba"
    );

    r.sim.mario.pos = Vec3f::new(150.0, cara.height, 0.0);
    let yaw_inicial = r.sim.mario.face_angle.0 .0;

    // 61 frames de pausa + 20 frames de giro real, sin inyectar nada desde el test.
    for _ in 0..85 {
        r.step_simulation(rm64_core::ControllerState::default());
    }

    let plat = r.sim.objects.get(id).expect("sigue activa");
    assert!(
        plat.face_angle.y > 0,
        "la plataforma debía haber girado sola"
    );
    assert_eq!(r.sim.plataforma_de_mario, Some(id));
    assert!(
        r.sim.mario.pos.z.abs() > 1.0,
        "Mario debía haberse desplazado en arco fuera de z=0: pos={:?}",
        r.sim.mario.pos
    );
    assert_ne!(
        r.sim.mario.face_angle.0 .0, yaw_inicial,
        "y su rumbo debía girar con la plataforma"
    );
}

/// **El motor de audio N64 decodifica en vivo las secuencias `.m64` y voces `VADPCM` del blob v3.**
#[test]
fn audio_vadpcm_y_secuencias_m64_producen_pcm_estable() {
    use rm64_core::audio::{AudioEngine, MusicTrack, SoundEffect};

    let Ok(bytes) = std::fs::read(BLOB) else {
        return;
    };
    let leaked: &'static [u8] = bytes.leak();
    let Some(archive) = rm64_assets::AssetArchive::parse(leaked) else {
        return;
    };
    if archive.header().audio_tbl_size == 0 {
        return;
    }

    let mut engine = AudioEngine::with_sample_rate(24_000);
    engine.set_assets(archive);
    engine.play_music(MusicTrack::FileSelect);
    engine.play_sfx(SoundEffect::MarioItsAMe);

    let mut energia: u64 = 0;
    for i in 0..40 {
        if i == 15 {
            engine.play_music(MusicTrack::for_level(LevelId::CastleInside));
            engine.play_sfx(SoundEffect::MarioLetsAGo);
        }
        let samples = engine.generate_samples();
        for s in samples {
            energia += u64::from(s.left.unsigned_abs()) + u64::from(s.right.unsigned_abs());
        }
    }
    assert!(
        energia > 10_000,
        "las muestras VADPCM + .m64 deben sonar con amplitud real: energia={energia}"
    );

    // `MUS-04` / `SIN-25`: Secret Aquarium usa la variación minimalista `0x85` de `SEQ_LEVEL_WATER`.
    assert_eq!(
        MusicTrack::for_area(LevelId::Sa, 1),
        MusicTrack::WaterThemeVariation
    );
    assert_eq!(
        MusicTrack::for_level(LevelId::Sa),
        MusicTrack::WaterThemeVariation
    );

    // `SFX-03` & `SFX-05`: SFX de bancos del mundo con bucle (`Coin`, `MenuConfirm`, `CannonFire`)
    // decodifican muestras reales y se extinguen a silencio exacto `(0, 0)` tras su compuerta + release.
    for sfx in [
        SoundEffect::Coin,
        SoundEffect::MenuConfirm,
        SoundEffect::CannonFire,
    ] {
        let mut sfx_engine = AudioEngine::with_sample_rate(32_000);
        sfx_engine.set_assets(archive);
        sfx_engine.play_sfx(sfx);
        let mut pico: i16 = 0;
        let mut ultimo = rm64_core::audio::AudioSample::default();
        for _ in 0..70 {
            for &s in sfx_engine.generate_samples() {
                pico = pico
                    .max(s.left.saturating_abs())
                    .max(s.right.saturating_abs());
                ultimo = s;
            }
        }
        assert!(
            pico > 500,
            "{sfx:?} debe decodificar muestras VADPCM audibles: pico={pico}"
        );
        assert_eq!(
            (ultimo.left, ultimo.right),
            (0, 0),
            "{sfx:?} con loop_count != 0 no debe quedar zumbando tras 1.6 s"
        );
    }

    // `SIN-14` / `MUS-20`: fanfarrias finitas (`PeachMessage`, `0x1D`) liberan sus voces al llegar a `0xFF`.
    let mut jingle = AudioEngine::with_sample_rate(32_000);
    jingle.set_assets(archive);
    jingle.play_music(MusicTrack::PeachMessage);
    let mut energia_jingle: u64 = 0;
    let mut cola_silencio = rm64_core::audio::AudioSample::default();
    for _ in 0..560 {
        for &s in jingle.generate_samples() {
            energia_jingle += u64::from(s.left.unsigned_abs()) + u64::from(s.right.unsigned_abs());
            cola_silencio = s;
        }
    }
    assert!(energia_jingle > 10_000);
    assert_eq!(
        (cola_silencio.left, cola_silencio.right),
        (0, 0),
        "PeachMessage debe liberar todas las voces al terminar (0xFF)"
    );

    // `SIN-01` & `SIN-03`: 90 s de `HotTheme` (`0x06`, SSL/LLL) sin voces colgadas al parar.
    let mut hot = AudioEngine::with_sample_rate(32_000);
    hot.set_assets(archive);
    hot.play_music(MusicTrack::HotTheme);
    for _ in 0..3_900 {
        let _ = hot.generate_samples();
    }
    hot.play_music(MusicTrack::None);
    let mut cola_hot = rm64_core::audio::AudioSample::default();
    for _ in 0..20 {
        for &s in hot.generate_samples() {
            cola_hot = s;
        }
    }
    assert_eq!((cola_hot.left, cola_hot.right), (0, 0));
}

/// **En el Acto 2 de Jolly Roger Bay, Unagi asoma a `x ≈ 7480`, sale de la cueva y suelta la estrella #2.**
#[test]
fn unagi_sale_de_la_cueva_en_jrb_acto_2_y_entrega_estrella_de_la_cola() {
    use rm64_core::{console_flow::ConsolaN64, objects::ObjectId, save::SaveSession};
    use rm64_math::Vec3f;

    if !hay_geometria() {
        return;
    }
    let Some(mut r) = runner() else { return };

    let mut consola = Box::new(ConsolaN64::const_new());
    r.sim.level.curr_act = 2;
    consola.jump_to_gameplay(
        &mut r.sim,
        &r.save,
        LevelId::Jrb,
        1,
        0x0A,
        r.assets.as_ref(),
    );
    r.sim.level.curr_act = 2;
    if let Some(a) = r.assets.as_ref() {
        r.sim.poblar_area(a, LevelId::Jrb as u8, 1);
    }

    let unagi_id = (0..512_u16)
        .map(ObjectId)
        .find(|&id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && o.bparam2() == 1
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(n, _)| *n == "bhvUnagi")
            })
        })
        .expect("debe existir bhvUnagi bparam2=1 en JRB Acto 2");

    // Mario flota frente a la boca de la cueva `(6500, -3200, 2100)`.
    r.sim.mario.pos = Vec3f::new(6_500.0, -3_200.0, 2_100.0);
    r.sim
        .mario
        .set_action(rm64_core::mario::actions::ACT_WATER_IDLE);

    let mut save = SaveSession::new();
    let mut pos_f180 = Vec3f::ZERO;
    let mut pos_f270 = Vec3f::ZERO;
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    let mut estrella_cola = false;

    for f in 1..=450 {
        r.sim.mario.pos = Vec3f::new(6_500.0, -3_200.0, 2_100.0);
        let u = r.sim.objects.get(unagi_id).expect("unagi activa");
        if f == 180 {
            pos_f180 = u.pos;
        }
        if f == 270 {
            pos_f270 = u.pos;
        }
        min_x = min_x.min(u.pos.x);
        min_y = min_y.min(u.pos.y);
        max_y = max_y.max(u.pos.y);
        // Tras comprobar el tramo 3D `f1..=270` contra `orig.exe`, Mario toca la cola (`-1200 u`).
        if f > 270 && u.pos.x < 6_350.0 && u.anim_state != 0 {
            let pitch = u.face_angle.x;
            let yaw = u.face_angle.y;
            let v_xz = rm64_math::coss(pitch / 2) * (-1_200.0);
            r.sim.mario.pos = Vec3f::new(
                u.pos.x + v_xz * rm64_math::sins(yaw),
                u.pos.y - (-1_200.0) * rm64_math::sins(pitch) * 1.13,
                u.pos.z + v_xz * rm64_math::coss(yaw),
            );
        }
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut save,
            r.assets.as_ref(),
            &rm64_core::ControllerState::default(),
            &[],
            None,
            &mut r.draw_list,
        );
        if (0..512_u16).map(ObjectId).any(|id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && (o.pos.x - 6_833.0).abs() < 5.0
                    && (o.pos.y - (-3_654.0)).abs() < 5.0
                    && (o.pos.z - 2_230.0).abs() < 5.0
            })
        }) {
            estrella_cola = true;
            break;
        }
    }

    // Recorrido 3D `(X, Y, Z)` verificado contra `orig.exe` (`f180 = (7480, -3130, 2057)`,
    // `f270 = (7296, -3124, 2103)`, `Y` siempre sumergida en `[-5400, -3000]`).
    assert!(
        (pos_f180.x - 7_480.0).abs() < 20.0
            && (pos_f180.y - (-3_130.0)).abs() < 20.0
            && (pos_f180.z - 2_057.0).abs() < 20.0,
        "Unagi en f180 debía coincidir en (X,Y,Z) con orig.exe (7480,-3130,2057): {pos_f180:?}"
    );
    assert!(
        (pos_f270.x - 7_296.0).abs() < 35.0
            && (pos_f270.y - (-3_124.0)).abs() < 35.0
            && (pos_f270.z - 2_103.0).abs() < 35.0,
        "Unagi en f270 debía coincidir en (X,Y,Z) con orig.exe (7296,-3124,2103): {pos_f270:?}"
    );
    assert!(
        min_y >= -5_400.0 && max_y <= -3_000.0,
        "Unagi jamás debe volar fuera del agua (`min_y={min_y}`, `max_y={max_y}`)"
    );
    assert!(
        min_x < 6_400.0,
        "Unagi debía salir nadando fuera de la cueva (min_x={min_x})"
    );
    assert!(
        estrella_cola,
        "tocar la cola de Unagi debía soltar la estrella #2 en (6833, -3654, 2230)"
    );
}

/// **Verifica los arreglos diferenciales de `TTC` (ascensores `±600 / ±200`), rebote en torbellino de `Spindrift`, daño de contacto y separación en dos golpes del `Koopa`.**
#[test]
fn ascensor_ttc_rebote_spindrift_dano_enemigos_y_koopa_en_dos_golpes() {
    use rm64_core::{
        console_flow::ConsolaN64,
        mario::{actions, full_actions::catalog as act_cat, stationary},
        objects::ObjectId,
        save::SaveSession,
    };
    use rm64_math::Vec3f;

    if !hay_geometria() {
        return;
    }
    let Some(mut r) = runner() else { return };
    let mut consola = Box::new(ConsolaN64::const_new());
    let mut save = SaveSession::new();
    // Con >= 10 estrellas no se abre el diálogo de bienvenida (`SHOW_DIALOG`) que congela el paso.
    for s in 0..7 {
        r.save.collect_star(0, s);
        r.save.collect_star(1, s);
        save.collect_star(0, s);
        save.collect_star(1, s);
    }

    // 1. `TTC`: el ascensor alto (`bparam2 == 6`) sube `+600 u` desde `home.y` (`451 -> 1051`).
    consola.jump_to_gameplay(
        &mut r.sim,
        &r.save,
        LevelId::Ttc,
        1,
        0x0A,
        r.assets.as_ref(),
    );
    r.sim.act_select.active = false;
    r.sim.dialog_box.close();
    let elev_id = (0..240_u16)
        .map(ObjectId)
        .find(|&id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && o.bparam2() == 6
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(n, _)| *n == "bhvTTCElevator")
            })
        })
        .expect("ascensor alto bhvTTCElevator param=6 en TTC");
    let y0 = r.sim.objects.get(elev_id).unwrap().home.y;
    let mut y_min = f32::MAX;
    let mut y_max = f32::MIN;
    for _ in 0..220 {
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut save,
            r.assets.as_ref(),
            &rm64_core::ControllerState::default(),
            &[],
            None,
            &mut r.draw_list,
        );
        let y = r.sim.objects.get(elev_id).unwrap().pos.y;
        y_min = y_min.min(y);
        y_max = y_max.max(y);
    }
    assert!(
        (y_min - y0).abs() < 1.0 && (y_max - (y0 + 600.0)).abs() < 1.0,
        "ascensor alto de TTC debía recorrer [home, home+600]: home={y0}, min={y_min}, max={y_max}"
    );

    // 2. `SL`: pisar un `bhvSpindrift` desde arriba lanza a Mario en `ACT_TWIRLING` (`vel.y = 80`),
    //    y tocar un `bhvMrBlizzard` dando un puñetazo no lo mata sino que hiere a Mario.
    consola.jump_to_gameplay(&mut r.sim, &r.save, LevelId::Sl, 1, 0x0A, r.assets.as_ref());
    r.sim.act_select.active = false;
    r.sim.dialog_box.close();
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut save,
        r.assets.as_ref(),
        &rm64_core::ControllerState::default(),
        &[],
        None,
        &mut r.draw_list,
    );
    let spin_id = (0..240_u16)
        .map(ObjectId)
        .find(|&id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(n, _)| *n == "bhvSpindrift")
            })
        })
        .expect("bhvSpindrift en SL");
    let spos = r.sim.objects.get(spin_id).unwrap().pos;
    r.sim.mario.pos = spos + Vec3f::new(0.0, 55.0, 0.0);
    r.sim.mario.peak_height = spos.y + 120.0;
    r.sim.mario.set_action(actions::ACT_FREEFALL);
    r.sim.mario.vel.y = -20.0;
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut save,
        r.assets.as_ref(),
        &rm64_core::ControllerState::default(),
        &[],
        None,
        &mut r.draw_list,
    );
    assert_eq!(r.sim.mario.action, act_cat::ACT_TWIRLING);
    assert!(r.sim.mario.vel.y > 70.0);

    let bliz_id = (0..240_u16)
        .map(ObjectId)
        .find(|&id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(n, _)| *n == "bhvMrBlizzard")
            })
        })
        .expect("bhvMrBlizzard en SL");
    let bpos = r.sim.objects.get(bliz_id).unwrap().pos;
    r.sim.mario.invinc_timer = 0;
    r.sim.mario.hurt_counter = 0;
    r.sim.mario.pos = bpos + Vec3f::new(0.0, 0.0, 40.0);
    r.sim.mario.set_action(stationary::ids::PUNCHING);
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut save,
        r.assets.as_ref(),
        &rm64_core::ControllerState::default(),
        &[],
        None,
        &mut r.draw_list,
    );
    assert!(
        r.sim.objects.get(bliz_id).unwrap().active && r.sim.mario.hurt_counter > 0,
        "Mr. Blizzard no debe morir a puñetazos y debe herir a Mario"
    );

    // 3. `BoB` (Acto 3): un solo puñetazo al `bhvKoopa` normal (`bparam2 == 1`) le quita el caparazón
    //    (`model == 0xBF`) sin matarlo en los cuadros siguientes del mismo puñetazo.
    r.sim.level.curr_act = 3;
    consola.jump_to_gameplay(
        &mut r.sim,
        &r.save,
        LevelId::Bob,
        1,
        0x0A,
        r.assets.as_ref(),
    );
    r.sim.act_select.active = false;
    r.sim.dialog_box.close();
    let _ = consola.step_and_build(
        &mut r.sim,
        &mut save,
        r.assets.as_ref(),
        &rm64_core::ControllerState::default(),
        &[],
        None,
        &mut r.draw_list,
    );
    let koopa_id = (0..240_u16)
        .map(ObjectId)
        .find(|&id| {
            r.sim.objects.get(id).is_some_and(|o| {
                o.active
                    && o.bparam2() == 1
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(n, _)| *n == "bhvKoopa")
            })
        })
        .expect("bhvKoopa normal en BoB");
    let kpos = r.sim.objects.get(koopa_id).unwrap().pos;
    r.sim.mario.invinc_timer = 0;
    r.sim.mario.pos = kpos - Vec3f::new(0.0, 0.0, 50.0);
    r.sim.mario.face_angle.0 = rm64_math::Angle(0);
    r.sim.mario.set_action(stationary::ids::PUNCHING);
    for _ in 0..8 {
        let _ = consola.step_and_build(
            &mut r.sim,
            &mut save,
            r.assets.as_ref(),
            &rm64_core::ControllerState::default(),
            &[],
            None,
            &mut r.draw_list,
        );
    }
    let k_after = r.sim.objects.get(koopa_id).unwrap();
    assert!(
        k_after.active && k_after.model == 0xBF,
        "un solo golpe debe dejar vivo al Koopa sin caparazón (0xBF): active={}, model={:#x}",
        k_after.active,
        k_after.model
    );
}
