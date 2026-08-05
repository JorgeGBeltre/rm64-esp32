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
        for obj in r.objects.active_objects() {
            total += 1;
            if obj.comportamiento().is_some() {
                resueltos += 1;
            }
        }
    });

    assert!(total >= 873, "el mundo tenía 873 objetos, ahora {total}");
    assert_eq!(
        resueltos, total,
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
        for obj in r.objects.active_objects() {
            let Some(b) = obj.comportamiento() else {
                continue;
            };
            let Some((gravedad, _, _, rozamiento, _)) = b.physics else {
                continue;
            };
            con_fisica += 1;

            // El valor del script tiene que haber llegado al objeto, no quedarse en la tabla.
            assert_eq!(
                obj.gravity, gravedad,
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
        for obj in r.objects.active_objects() {
            if obj
                .comportamiento()
                .is_some_and(|b| !b.loop_fn.is_empty())
            {
                sin_ejecutor += 1;
            }
        }
    });

    assert!(
        sin_ejecutor <= 652,
        "la deuda era de 652 objetos sin ejecutor y ahora es de {sin_ejecutor}"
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

    assert!(peor >= 74, "el área más poblada tenía 74 objetos, ahora {peor}");
}
