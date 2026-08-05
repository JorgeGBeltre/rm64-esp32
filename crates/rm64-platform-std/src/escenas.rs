//! Los escenarios sobre los que se graban los golden traces.
//!
//! # Sobre geometría de verdad, y por qué importa
//!
//! Todos los traces se grababan sobre **un único triángulo plano** de 2.000 unidades a `y=0`, el
//! que trae `HostRunner::new` para poder simular sin assets. Cuatro de las siete secuencias
//! —tobogán, borde, pared, agua— no podían ejercitar lo que su nombre promete: en el plano de
//! pruebas no hay ni pendiente, ni borde, ni pared, ni agua. Corrían enteras, con sus seiscientos
//! frames y sus números bien formados, y no probaban nada.
//!
//! Cada escena trae ahora un área de la referencia y el punto de aparición que el propio juego
//! usa para entrar en ella. El área **no está centrada en el origen** —el suelo de Jolly Roger
//! Bay empieza a mil unidades de altura y el de la Rampa Secreta a seis mil—, así que colocar a
//! Mario es parte de montar la escena y no un detalle de presentación.
//!
//! # Esto vive en la biblioteca y no en `trace-gen`
//!
//! Lo consumen dos: el generador, que graba, y la prueba de regresión, que vuelve a correr lo
//! mismo y compara. Con dos copias de la tabla, un cambio en una escena dejaría la prueba
//! comparando contra un escenario distinto del que grabó — y pasando, porque los dos lados
//! seguirían siendo internamente consistentes.

use rm64_core::level::LevelId;
use rm64_core::objects::{enemies::GoombaSize, GameObject};
use rm64_math::Vec3f;

use crate::HostRunner;

/// Un escenario: un área de la referencia y dónde aparece Mario en ella.
pub struct Escena {
    /// Cómo se pide desde la línea de órdenes.
    pub nombre: &'static str,
    /// El área y el nodo de aparición, o `None` para el plano de pruebas.
    pub lugar: Option<(LevelId, u8, u8)>,
    /// Si además se plantan los tres enemigos de mano.
    pub enemigos: bool,
    /// Qué ejercita, para que el listado sirva de algo.
    pub para: &'static str,
}

/// Los escenarios que se saben montar.
pub const ESCENAS: [Escena; 6] = [
    Escena {
        nombre: "vacia",
        lugar: None,
        enemigos: false,
        para: "solo la física de Mario, sobre el plano de pruebas",
    },
    Escena {
        nombre: "bob",
        lugar: Some((LevelId::Bob, 1, 0)),
        enemigos: false,
        para: "suelo, pendientes y bordes de la montaña de Bob-omb",
    },
    Escena {
        nombre: "enemigos",
        lugar: Some((LevelId::Bob, 1, 0)),
        enemigos: true,
        para: "lo mismo, con tres enemigos plantados a mano",
    },
    Escena {
        nombre: "tobogan",
        lugar: Some((LevelId::Pss, 1, 10)),
        enemigos: false,
        para: "la Rampa Secreta de Peach: TERRAIN_SLIDE de verdad",
    },
    Escena {
        nombre: "castillo",
        lugar: Some((LevelId::CastleInside, 1, 10)),
        enemigos: false,
        para: "paredes verticales del castillo",
    },
    Escena {
        nombre: "agua",
        lugar: Some((LevelId::Jrb, 1, 0)),
        enemigos: false,
        para: "el fondo de Jolly Roger Bay, bajo la caja de agua",
    },
];

/// Qué secuencia se graba en qué escenario.
///
/// La escena va **junto al trace y no dentro del `.inp`**: una secuencia de entrada describe qué
/// hace el jugador, no qué hay en el mundo. Mezclarlas haría imposible correr la misma entrada en
/// dos escenarios, que es justo lo que hace falta para aislar si una divergencia viene de la
/// física o del escenario.
pub const SECUENCIAS: [(&str, &str); 8] = [
    ("idle", "bob"),
    ("walk", "bob"),
    ("jumps", "bob"),
    ("edge", "bob"),
    ("slide", "tobogan"),
    ("wallkick", "castillo"),
    ("water", "agua"),
    ("enemies", "enemigos"),
];

/// Busca una escena por nombre.
///
/// Un nombre mal escrito tiene que **fallar** y no caer a la escena vacía: un trace generado en
/// el escenario equivocado sale entero y bien formado, y no se parece en nada al que debía salir.
#[must_use]
pub fn por_nombre(nombre: &str) -> Option<&'static Escena> {
    ESCENAS.iter().find(|e| e.nombre == nombre)
}

/// Monta un escenario sobre un runner recién hecho.
///
/// # Los dos fallos posibles se declaran, no se dejan pasar
///
/// Un área sin geometría deja a Mario cayendo para siempre, y un punto de aparición que no existe
/// lo deja en el origen — que en un área de verdad suele estar dentro de una pared o bajo el
/// mapa. Los dos producen un trace completo y bien formado que no describe nada, así que los dos
/// son un error y no un aviso.
pub fn montar(runner: &mut HostRunner, escena: &Escena) -> Result<(), String> {
    let Some((nivel, area, nodo)) = escena.lugar else {
        // La escena vacía se queda con el plano de pruebas de `HostRunner::new`.
        return Ok(());
    };

    let (superficies, _objetos, colocado) = runner.entrar_y_colocar(nivel, area, nodo);

    if superficies == 0 {
        return Err(format!(
            "{nivel:?} área {area} no trajo geometría de colisión"
        ));
    }
    if !colocado {
        return Err(format!(
            "{nivel:?} área {area} no tiene punto de aparición {nodo}"
        ));
    }

    if escena.enemigos {
        // Relativos a donde aparece Mario: en el plano de pruebas estaban en coordenadas
        // absolutas alrededor del origen, que en un área de verdad cae en cualquier sitio.
        let p = runner.sim.mario.pos;
        let objetos = [
            GameObject::goomba(Vec3f::new(p.x, p.y, p.z + 700.0), GoombaSize::Regular),
            GameObject::goomba(Vec3f::new(p.x, p.y, p.z + 1400.0), GoombaSize::Tiny),
            GameObject::bobomb(Vec3f::new(p.x, p.y, p.z + 1900.0)),
        ];
        for (i, o) in objetos.into_iter().enumerate() {
            runner.sim.objects.replace(i, o);
        }
    }

    Ok(())
}
