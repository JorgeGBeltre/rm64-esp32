//! Resuelve qué display lists dibuja cada modelo, y con qué desplazamiento (M11).
//!
//! # La pieza que faltaba entre un objeto y su geometría
//!
//! El compilador de mallas saca triángulos de las display lists, pero una display list suelta no
//! es un modelo: es una pieza. Un Goomba son ocho —cuerpo, ojos, dos pies, dos cejas…— colgadas
//! de un árbol con desplazamientos, y ese árbol es el **geo layout**.
//!
//! Aquí se recorre ese árbol una vez, en el PC, y se emite una lista plana de piezas: display
//! list, capa de render y desplazamiento respecto al origen del objeto. En la placa no hay
//! intérprete de geo layouts, igual que no lo hay de display lists (ADR-009).
//!
//! # Lo que se interpreta y lo que no
//!
//! Se interpreta lo que decide **qué se dibuja y dónde**: la estructura del árbol, los
//! desplazamientos y las llamadas a otros layouts.
//!
//! Se ignora, con conocimiento de causa, lo que depende del momento y **no mueve geometría**:
//! `GEO_ASM` llama a código C, `GEO_CULLING_RADIUS` decide si se dibuja según la cámara,
//! `GEO_ZBUFFER` y `GEO_SHADOW` cambian cómo, no dónde.
//!
//! `GEO_BILLBOARD` sí es una limitación conocida: deja el modelo con la orientación de reposo
//! en vez de encarado al jugador.
//!
//! # `GEO_SCALE` NO se puede ignorar
//!
//! Se ignoró en la primera versión y era un error visible. Es una escala uniforme en 16.16
//! —`0x10000` es 1.0— y su valor más frecuente es `16384`, o sea **un cuarto**: un Goomba salía
//! cuatro veces más grande de lo que debe. Además escala los desplazamientos de los hijos, así
//! que no basta con anotarla en la pieza: hay que arrastrarla por el árbol.
//!
//! # `GEO_SWITCH_CASE` son alternativas EXCLUYENTES
//!
//! El juego procesa exactamente **una** de sus ramas. Y hay dos usos distintos: en niveles el
//! selector elige habitación y las ramas son geometría disjunta —hay que quedarse con todas—,
//! mientras que en actores son variantes de aspecto en la misma transformada, y dibujarlas a la
//! vez produce z-fighting.
//!
//! Así que se extraen todas pero **etiquetadas** con su selector y su número de rama. Quien
//! dibuje decide; lo que no vale es fundirlas y perder la información de que eran excluyentes.

#![allow(dead_code)]

use std::collections::HashMap;

/// Una pieza de un modelo: una display list colocada en su sitio.
#[derive(Clone, Debug, PartialEq)]
pub struct Pieza {
    /// Nombre de la display list que la dibuja.
    pub display_list: String,
    /// Capa de render, como la nombra la referencia (`LAYER_OPAQUE`, `LAYER_ALPHA`…).
    pub capa: String,
    /// Desplazamiento acumulado desde el origen del modelo, ya con la escala aplicada.
    pub offset: [i16; 3],
    /// Escala uniforme acumulada. `1.0` si ningún ancestro la toca.
    pub escala: f32,
    /// A qué rama de un `GEO_SWITCH_CASE` pertenece, si pertenece a alguna.
    ///
    /// El nombre del selector y el número de rama. Dos piezas del mismo selector con números
    /// distintos **no se dibujan a la vez**: el juego elige una.
    pub rama: Option<(String, u16)>,
}

/// Un modelo del juego: su identificador y las piezas que lo dibujan.
#[derive(Clone, Debug, Default)]
pub struct Modelo {
    /// El `MODEL_*` de la referencia.
    pub nombre: String,
    /// Su valor numérico, de `include/model_ids.h`.
    pub id: u16,
    /// El geo layout raíz.
    pub geo: String,
    /// Las piezas, ya aplanadas.
    pub piezas: Vec<Pieza>,
    /// El nivel que lo carga, o `MODEL_LEVEL_GLOBAL` si es común a todo el juego.
    pub nivel: u8,
}

/// Lo que un nodo hereda de su padre.
#[derive(Clone, Copy, Debug)]
struct Marco {
    offset: [i16; 3],
    escala: f32,
}

impl Default for Marco {
    fn default() -> Self {
        Self {
            offset: [0, 0, 0],
            escala: 1.0,
        }
    }
}

/// Denominador de la escala en punto fijo 16.16: `0x10000` es 1.0.
const ESCALA_UNO: f32 = 65536.0;

/// Nombre del selector implícito de los `GEO_RENDER_RANGE`.
///
/// No lo trae la referencia: allí los rangos son nodos hermanos sin un padre que los agrupe. Se
/// inventa un nombre para que encajen en la misma maquinaria de ramas que los `GEO_SWITCH_CASE`,
/// y para que quien lea el blob vea de dónde salió la exclusión.
const RANGO: &str = "__render_range";

/// Marca de un nivel que **sí** es de ramas excluyentes pero cuyo número no se avanca por hijo.
///
/// Ver [`GeoCompiler::marca_rama`]. Es `u16::MAX - 1` y no otro valor porque `u16::MAX` ya
/// significa «este nivel no es un selector», y los dos casos tienen que distinguirse al cerrar el
/// nodo: uno saca una rama de la pila y el otro no.
const RAMA_FIJA: u16 = u16::MAX - 1;

/// Tope de anidamiento de geo layouts que se siguen por `GEO_BRANCH`.
///
/// La referencia no anida tanto; el tope existe para que un ciclo no desborde la pila del
/// extractor.
const HONDURA: usize = 8;

/// Compilador de geo layouts.
pub struct GeoCompiler;

impl GeoCompiler {
    /// Los `MODEL_*` con su valor, de `include/model_ids.h`.
    #[must_use]
    pub fn parse_model_ids(src: &str) -> HashMap<String, u16> {
        let mut fuera = HashMap::new();

        for linea in src.lines() {
            let l = linea.trim();
            let Some(resto) = l.strip_prefix("#define MODEL_") else {
                continue;
            };

            let mut it = resto.split_whitespace();
            let (Some(nombre), Some(valor)) = (it.next(), it.next()) else {
                continue;
            };

            let v = valor
                .strip_prefix("0x")
                .and_then(|h| u16::from_str_radix(h, 16).ok())
                .or_else(|| valor.parse::<u16>().ok());

            if let Some(v) = v {
                fuera.insert(format!("MODEL_{nombre}"), v);
            }
        }

        fuera
    }

    /// Las asociaciones `MODEL_* → geo layout` de un script de nivel.
    #[must_use]
    pub fn parse_model_loads(src: &str) -> Vec<(String, String)> {
        let mut fuera = Vec::new();

        for linea in src.lines() {
            let l = linea.trim();
            // `LOAD_MODEL_FROM_DL` carga una display list directamente, sin árbol. Se reconoce
            // aparte porque su segundo argumento NO es un geo layout, y confundirlas dejaría al
            // compilador buscando un árbol que no existe.
            let Some(args) = l
                .strip_prefix("LOAD_MODEL_FROM_GEO(")
                .and_then(|r| r.split(')').next())
            else {
                continue;
            };

            let mut it = args.split(',');
            if let (Some(modelo), Some(geo)) = (it.next(), it.next()) {
                fuera.push((modelo.trim().to_string(), geo.trim().to_string()));
            }
        }

        fuera
    }

    /// Todos los `GeoLayout[]` de un fichero, con su cuerpo.
    #[must_use]
    pub fn parse_layouts(src: &str) -> HashMap<String, String> {
        let mut fuera = HashMap::new();

        for (inicio, _) in src.match_indices("GeoLayout ") {
            let resto = &src[inicio..];
            let (Some(nombre), Some(cuerpo)) = (
                crate::mesh_compiler::MeshCompiler::nombre_de_array(resto, "GeoLayout "),
                crate::mesh_compiler::MeshCompiler::cuerpo_del_array(resto),
            ) else {
                continue;
            };
            fuera.insert(nombre, cuerpo.to_string());
        }

        fuera
    }

    /// Aplana un geo layout a la lista de piezas que dibuja.
    #[must_use]
    pub fn aplana(raiz: &str, layouts: &HashMap<String, String>) -> Vec<Pieza> {
        let mut piezas = Vec::new();
        // La pila de transformadas. El fondo es el origen del modelo, sin escalar.
        let mut pila: Vec<Marco> = vec![Marco::default()];
        Self::recorre(raiz, layouts, &mut pila, &mut piezas, &mut Vec::new(), 0);
        piezas
    }

    /// Recorre un layout acumulando desplazamientos.
    ///
    /// # Cómo se anida
    ///
    /// Un nodo con transformada la aplica **a sí mismo y a sus hijos**, y los hijos son lo que
    /// va entre el `GEO_OPEN_NODE` siguiente y su `GEO_CLOSE_NODE`. Así que la transformada de
    /// un nodo queda «pendiente» hasta que se abre el bloque de sus hijos, y ahí se apila.
    fn recorre(
        nombre: &str,
        layouts: &HashMap<String, String>,
        pila: &mut Vec<Marco>,
        piezas: &mut Vec<Pieza>,
        ramas: &mut Vec<(String, u16)>,
        hondura: usize,
    ) {
        if hondura > HONDURA {
            return;
        }

        let Some(cuerpo) = layouts.get(nombre) else {
            return;
        };

        // Lo que heredarán los hijos del último nodo con transformada que se haya visto.
        let mut pendiente: Option<Marco> = None;
        // Si el nodo que acaba de verse es un selector, sus hijos son ramas excluyentes.
        let mut selector: Option<String> = None;
        // Cuántas ramas se llevan del selector abierto en cada nivel.
        let mut cuenta_ramas: Vec<u16> = Vec::new();
        // El nivel de detalle que abre el `GEO_RENDER_RANGE` que acaba de verse, si hay uno.
        let mut rango_pendiente: Option<u16> = None;
        // Cuántos `GEO_RENDER_RANGE` van vistos en este layout. Es el número de rama de cada uno.
        let mut rangos_vistos: u16 = 0;

        for linea in cuerpo.lines() {
            let l = linea.trim();
            let actual = *pila.last().unwrap_or(&Marco::default());

            if l.starts_with("GEO_OPEN_NODE") {
                pila.push(pendiente.take().unwrap_or(actual));
                if let Some(n) = rango_pendiente.take() {
                    // Un nivel de detalle: la rama ya viene numerada y **no se avanza**, porque
                    // todo lo que cuelga de este nodo pertenece al mismo rango de distancia.
                    ramas.push((RANGO.to_string(), n));
                    cuenta_ramas.push(RAMA_FIJA);
                } else if let Some(sel) = selector.take() {
                    ramas.push((sel, 0));
                    cuenta_ramas.push(0);
                } else {
                    cuenta_ramas.push(u16::MAX);
                }
            } else if l.starts_with("GEO_CLOSE_NODE") {
                // El fondo no se saca: es el origen del modelo, y un layout con las llaves
                // descuadradas dejaría la pila vacía y todo lo siguiente en el sitio equivocado.
                if pila.len() > 1 {
                    pila.pop();
                }
                if cuenta_ramas.pop() != Some(u16::MAX) {
                    ramas.pop();
                }
                pendiente = None;
            } else if let Some(args) = Self::args(l, "GEO_SWITCH_CASE") {
                // (cuántas, función selectora). Sus hijos son las alternativas.
                if let Some((_, funcion)) = args.split_once(',') {
                    selector = Some(funcion.trim().to_string());
                }
            } else if Self::args(l, "GEO_RENDER_RANGE").is_some() {
                // **El nivel de detalle por distancia, que también es excluyente.**
                //
                // `GEO_RENDER_RANGE(min, max)` dice a qué distancias se dibuja lo que cuelga de
                // él. Varios seguidos son alternativas: el original dibuja exactamente uno. No es
                // un `GEO_SWITCH_CASE` —no hay función selectora ni un padre común—, son nodos
                // hermanos, y por eso se les numera con un contador propio.
                //
                // Sin esto los tres cuerpos de Mario salían a la vez. Medido: **4 375 triángulos
                // donde la referencia dibuja unos 750**, el 75 % de la escena de Bob-omb
                // Battlefield gastado en tres copias del mismo fontanero.
                rango_pendiente = Some(rangos_vistos);
                rangos_vistos = rangos_vistos.saturating_add(1);
            } else if let Some(args) = Self::args(l, "GEO_ANIMATED_PART") {
                // (capa, x, y, z, display_list). El desplazamiento es relativo al padre y se
                // escala con lo que hayan puesto los ancestros.
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    // El número de rama se avanza ANTES de emitir: la pieza tiene que llevar
                    // el suyo, no el de la anterior.
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    let m =
                        Self::desplaza(actual, [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])]);
                    Self::emite(piezas, p[4], p[0], m, ramas);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_TRANSLATE_NODE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let m =
                        Self::desplaza(actual, [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])]);
                    Self::emite(piezas, p[4], p[0], m, ramas);
                    pendiente = Some(m);
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                }
            } else if let Some(args) = Self::args(l, "GEO_TRANSLATE_NODE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    pendiente = Some(Self::desplaza(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    ));
                }
            } else if let Some(args) = Self::args(l, "GEO_SCALE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 3 {
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    let m = Self::escala(actual, Self::num32(p[1]));
                    Self::emite(piezas, p[2], p[0], m, ramas);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_SCALE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    pendiente = Some(Self::escala(actual, Self::num32(p[1])));
                }
            } else if let Some(args) = Self::args(l, "GEO_DISPLAY_LIST") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    Self::emite(piezas, p[1], p[0], actual, ramas);
                }
            } else if let Some(args) = Self::args(l, "GEO_BRANCH_AND_LINK") {
                Self::marca_rama(ramas, &mut cuenta_ramas);
                Self::recorre(args.trim(), layouts, pila, piezas, ramas, hondura + 1);
            } else if let Some(args) = Self::args(l, "GEO_BRANCH") {
                // (tipo, destino). Los 155 usos de la referencia son de tipo 1: inclusión en
                // línea con retorno, que no cambia la profundidad del árbol.
                //
                // **Un `GEO_BRANCH` bajo un selector ES una alternativa, y hay que numerarlo.**
                // Faltaba, y por eso las cuatro variantes de Mario —normal, invisible, metálico y
                // metálico invisible, que son cuatro `GEO_BRANCH` seguidos bajo el selector del
                // efecto de gorra— salían las cuatro con rama 0 y se dibujaban a la vez. Es la
                // mayor parte de los 4 375 triángulos que costaba Mario frente a los ~750 de la
                // referencia.
                if let Some((_, destino)) = args.split_once(',') {
                    Self::marca_rama(ramas, &mut cuenta_ramas);
                    Self::recorre(destino.trim(), layouts, pila, piezas, ramas, hondura + 1);
                }
            }
            // El resto no mueve geometría: ver la nota de cabecera.
        }
    }

    /// Avanza el número de rama del selector abierto, si lo hay.
    ///
    /// Cada nodo directo dentro de un `GEO_SWITCH_CASE` es una alternativa distinta.
    fn marca_rama(ramas: &mut [(String, u16)], cuenta: &mut [u16]) {
        let (Some(actual), Some(n)) = (ramas.last_mut(), cuenta.last_mut()) else {
            return;
        };
        // `u16::MAX` marca «este nivel no es un selector»: sus nodos no son alternativas.
        // `RAMA_FIJA` marca «sí lo es, pero con el número ya puesto»: es el caso de
        // `GEO_RENDER_RANGE`, donde todo lo que cuelga pertenece al mismo rango de distancia y
        // renumerarlo por hijo repartiría un solo nivel de detalle entre varias ramas.
        if *n == u16::MAX || *n == RAMA_FIJA {
            return;
        }
        actual.1 = *n;
        *n = n.saturating_add(1);
    }

    /// Desplaza un marco por un offset local, aplicándole la escala vigente.
    ///
    /// **La escala del padre multiplica el desplazamiento del hijo.** Sin eso, un actor a un
    /// cuarto de tamaño tendría las piezas bien de tamaño y mal de sitio, que se ve peor que
    /// tenerlas todas grandes.
    fn desplaza(m: Marco, local: [i16; 3]) -> Marco {
        let e = |v: i16| (f32::from(v) * m.escala) as i16;
        Marco {
            offset: Self::suma(m.offset, [e(local[0]), e(local[1]), e(local[2])]),
            escala: m.escala,
        }
    }

    /// Aplica una escala 16.16 sobre la vigente.
    fn escala(m: Marco, fijo: i32) -> Marco {
        Marco {
            offset: m.offset,
            escala: m.escala * (fijo as f32 / ESCALA_UNO),
        }
    }

    /// Anota una pieza, si de verdad tiene display list.
    ///
    /// Muchos `GEO_ANIMATED_PART` llevan `NULL`: son huesos que solo colocan a sus hijos.
    fn emite(piezas: &mut Vec<Pieza>, dl: &str, capa: &str, m: Marco, ramas: &[(String, u16)]) {
        let dl = dl.trim();
        if dl.is_empty() || dl == "NULL" || dl == "0" {
            return;
        }

        piezas.push(Pieza {
            display_list: dl.to_string(),
            capa: capa.trim().to_string(),
            offset: m.offset,
            escala: m.escala,
            // **La primera rama no-cero de toda la cadena, no la más interna.**
            //
            // Una pieza se dibuja cuando *cada* selector que la envuelve elige la rama en la que
            // está. Guardando solo la más interna, un nodo profundo que cae en la rama 0 de su
            // propio selector tapa el hecho de que un ancestro lo dejó fuera.
            //
            // Es exactamente lo que pasaba con Mario: sus tres niveles de detalle son ramas 0, 1
            // y 2 de un `GEO_RENDER_RANGE`, pero dentro de cada uno hay otro selector —el del
            // efecto de gorra— cuya rama 0 se guardaba y borraba la de arriba. Los tres cuerpos
            // salían con rama 0 y se dibujaban a la vez: **4 375 triángulos donde la referencia
            // pone unos 750**.
            //
            // Con un solo `u8` no se puede expresar «rama 0 de A y rama 2 de B»; lo que sí se
            // puede, y es lo que el dibujo necesita saber, es si la pieza está en el camino por
            // defecto. Si algún ancestro dice que no, se guarda ese número y quien dibuja la
            // salta.
            rama: ramas
                .iter()
                .find(|(_, n)| *n != 0)
                .or_else(|| ramas.last())
                .cloned(),
        });
    }

    /// Un entero de 32 bits, para las escalas en punto fijo.
    fn num32(s: &str) -> i32 {
        let s = s.trim();
        s.strip_prefix("0x")
            .and_then(|h| i32::from_str_radix(h, 16).ok())
            .or_else(|| s.parse::<i32>().ok())
            .unwrap_or(0x1_0000)
    }

    /// Los argumentos de un nodo, si la línea es ese nodo.
    ///
    /// Compara el nombre **entero**: por prefijo, `GEO_TRANSLATE_NODE` se tragaría a
    /// `GEO_TRANSLATE_NODE_WITH_DL` y perdería su display list.
    fn args<'a>(linea: &'a str, nodo: &str) -> Option<&'a str> {
        let resto = linea.strip_prefix(nodo)?;
        let dentro = resto.trim_start().strip_prefix('(')?;
        let fin = dentro.rfind(')')?;
        Some(&dentro[..fin])
    }

    /// Un entero con signo, o cero si no lo es.
    fn num(s: &str) -> i16 {
        s.trim().parse::<i32>().unwrap_or(0) as i16
    }

    /// Suma dos desplazamientos, saturando.
    ///
    /// Con `wrapping` un modelo con muchos huesos encadenados podría dar la vuelta y colocar una
    /// pieza al otro lado del mundo. Saturar deja el error a la vista y acotado.
    fn suma(a: [i16; 3], b: [i16; 3]) -> [i16; 3] {
        [
            a[0].saturating_add(b[0]),
            a[1].saturating_add(b[1]),
            a[2].saturating_add(b[2]),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layouts(src: &str) -> HashMap<String, String> {
        GeoCompiler::parse_layouts(src)
    }

    /// **Los identificadores de modelo salen con su valor.**
    #[test]
    fn los_ids_de_modelo_se_parsean() {
        let src = "\
#define MODEL_NONE                        0x00
#define MODEL_MARIO                       0x01        // mario_geo
#define MODEL_GOOMBA                      0x54
";
        let ids = GeoCompiler::parse_model_ids(src);
        assert_eq!(ids.get("MODEL_MARIO"), Some(&1));
        assert_eq!(ids.get("MODEL_GOOMBA"), Some(&0x54));
    }

    /// **Las cargas de modelo del script de nivel se leen, y `_FROM_DL` no se confunde.**
    #[test]
    fn las_cargas_de_modelo_se_leen() {
        let src = "\
    LOAD_MODEL_FROM_GEO(MODEL_BOB_BUBBLY_TREE,      bubbly_tree_geo),
    LOAD_MODEL_FROM_DL(MODEL_ALGO, algo_dl, LAYER_OPAQUE),
    LOAD_MODEL_FROM_GEO(MODEL_GOOMBA, goomba_geo),
";
        let cargas = GeoCompiler::parse_model_loads(src);
        assert_eq!(cargas.len(), 2, "la de display list no cuenta");
        assert_eq!(cargas[0].0, "MODEL_BOB_BUBBLY_TREE");
        assert_eq!(cargas[1].1, "goomba_geo");
    }

    /// **Una display list suelta sale en el origen.**
    #[test]
    fn una_pieza_sin_desplazamiento_va_al_origen() {
        let src = "\
const GeoLayout simple_geo[] = {
    GEO_NODE_START(),
    GEO_OPEN_NODE(),
        GEO_DISPLAY_LIST(LAYER_OPAQUE, cuerpo_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("simple_geo", &layouts(src));
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].display_list, "cuerpo_dl");
        assert_eq!(p[0].capa, "LAYER_OPAQUE");
        assert_eq!(p[0].offset, [0, 0, 0]);
    }

    /// **Los desplazamientos de los huesos se acumulan hacia los hijos.**
    ///
    /// Es lo que coloca cada pieza en su sitio: un ojo cuelga de la cabeza, que cuelga del
    /// cuerpo. Sin acumular, todas las piezas caerían en el origen y el modelo saldría
    /// aplastado.
    #[test]
    fn los_huesos_acumulan_desplazamiento() {
        let src = "\
const GeoLayout bicho_geo[] = {
    GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 100, 0, cuerpo_dl),
    GEO_OPEN_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 50, 0, cabeza_dl),
        GEO_OPEN_NODE(),
            GEO_ANIMATED_PART(LAYER_OPAQUE, 10, 5, 0, ojo_dl),
        GEO_CLOSE_NODE(),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("bicho_geo", &layouts(src));
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].offset, [0, 100, 0], "el cuerpo");
        assert_eq!(p[1].offset, [0, 150, 0], "la cabeza, sobre el cuerpo");
        assert_eq!(p[2].offset, [10, 155, 0], "el ojo, sobre la cabeza");
    }

    /// **Al cerrar un nodo se vuelve al desplazamiento del padre.**
    ///
    /// Sin esto, la segunda rama de un modelo heredaría la posición de la primera y saldría
    /// desplazada.
    #[test]
    fn cerrar_un_nodo_vuelve_al_padre() {
        let src = "\
const GeoLayout dos_brazos_geo[] = {
    GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 100, 0, torso_dl),
    GEO_OPEN_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, -50, 0, 0, brazo_izq_dl),
        GEO_OPEN_NODE(),
            GEO_ANIMATED_PART(LAYER_OPAQUE, -20, 0, 0, mano_izq_dl),
        GEO_CLOSE_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 50, 0, 0, brazo_der_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("dos_brazos_geo", &layouts(src));
        assert_eq!(p[1].offset, [-50, 100, 0], "brazo izquierdo");
        assert_eq!(p[2].offset, [-70, 100, 0], "su mano");
        assert_eq!(
            p[3].offset,
            [50, 100, 0],
            "el brazo derecho NO hereda del izquierdo"
        );
    }

    /// **Un hueso sin display list coloca a sus hijos y no dibuja nada.**
    #[test]
    fn un_hueso_vacio_no_dibuja_pero_si_coloca() {
        let src = "\
const GeoLayout geo[] = {
    GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 200, 0, NULL),
    GEO_OPEN_NODE(),
        GEO_DISPLAY_LIST(LAYER_OPAQUE, hoja_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 1, "el hueso vacío no es una pieza");
        assert_eq!(p[0].offset, [0, 200, 0], "pero sí colocó a su hijo");
    }

    /// **Una rama a otro layout trae su geometría.**
    #[test]
    fn una_rama_trae_la_geometria_del_destino() {
        let src = "\
const GeoLayout comun_geo[] = {
    GEO_DISPLAY_LIST(LAYER_OPAQUE, comun_dl),
    GEO_RETURN(),
};
const GeoLayout principal_geo[] = {
    GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 10, 0, NULL),
    GEO_OPEN_NODE(),
        GEO_BRANCH(1, comun_geo),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("principal_geo", &layouts(src));
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].display_list, "comun_dl");
        assert_eq!(p[0].offset, [0, 10, 0], "colocada donde la puso el padre");
    }

    /// **`GEO_TRANSLATE_NODE_WITH_DL` no se confunde con `GEO_TRANSLATE_NODE`.**
    ///
    /// Comparando por prefijo, el segundo se tragaría al primero y su display list se perdería.
    #[test]
    fn el_nodo_de_traslacion_con_lista_no_se_confunde() {
        let src = "\
const GeoLayout geo[] = {
    GEO_TRANSLATE_NODE_WITH_DL(LAYER_OPAQUE, 1, 2, 3, con_lista_dl),
    GEO_TRANSLATE_NODE(LAYER_OPAQUE, 100, 0, 0),
    GEO_OPEN_NODE(),
        GEO_DISPLAY_LIST(LAYER_ALPHA, hija_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].display_list, "con_lista_dl");
        assert_eq!(p[0].offset, [1, 2, 3]);
        assert_eq!(p[1].display_list, "hija_dl");
        assert_eq!(
            p[1].offset,
            [100, 0, 0],
            "la traslación sin lista sí coloca"
        );
    }

    /// **Un ciclo entre layouts no cuelga el extractor.**
    #[test]
    fn un_ciclo_no_cuelga() {
        let src = "\
const GeoLayout a_geo[] = {
    GEO_BRANCH(1, b_geo),
    GEO_END(),
};
const GeoLayout b_geo[] = {
    GEO_BRANCH(1, a_geo),
    GEO_END(),
};
";
        assert!(GeoCompiler::aplana("a_geo", &layouts(src)).is_empty());
    }

    /// **Las alternativas de un `GEO_SWITCH_CASE` se cogen todas.**
    ///
    /// Un extractor estático no puede saber cuál elegirá el juego. Sobra geometría, que se
    /// arregla luego; faltar no se arregla.
    #[test]
    fn las_alternativas_se_cogen_todas() {
        let src = "\
const GeoLayout geo[] = {
    GEO_SWITCH_CASE(2, geo_switch_anim_state),
    GEO_OPEN_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 0, 0, cara_normal_dl),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 0, 0, cara_aplastada_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 2, "las dos caras");
    }

    /// **`GEO_SCALE` encoge el modelo, y su valor más común es un cuarto.**
    ///
    /// Ignorarlo —lo que hacía la primera versión— dejaba a un Goomba cuatro veces más grande
    /// de lo que debe. No es un matiz: es el error más visible que puede tener un extractor de
    /// geometría.
    #[test]
    fn la_escala_se_aplica_y_no_se_ignora() {
        let src = "\
const GeoLayout geo[] = {
    GEO_SCALE(0x00, 16384),
    GEO_OPEN_NODE(),
        GEO_DISPLAY_LIST(LAYER_OPAQUE, cuerpo_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 1);
        assert!(
            (p[0].escala - 0.25).abs() < 1e-6,
            "16384 de 65536 es un cuarto, no {}",
            p[0].escala
        );
    }

    /// **La escala del padre multiplica los desplazamientos de los hijos.**
    ///
    /// Sin esto, un actor a un cuarto tendría las piezas del tamaño bueno y en el sitio malo,
    /// que se ve peor que tenerlas todas grandes.
    #[test]
    fn la_escala_encoge_los_desplazamientos_de_los_hijos() {
        let src = "\
const GeoLayout geo[] = {
    GEO_SCALE(0x00, 32768),
    GEO_OPEN_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 200, 0, cabeza_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(
            p[0].offset,
            [0, 100, 0],
            "media escala, medio desplazamiento"
        );
        assert!((p[0].escala - 0.5).abs() < 1e-6);
    }

    /// **Las escalas anidadas se multiplican.**
    #[test]
    fn las_escalas_se_multiplican() {
        let src = "\
const GeoLayout geo[] = {
    GEO_SCALE(0x00, 32768),
    GEO_OPEN_NODE(),
        GEO_SCALE(0x00, 32768),
        GEO_OPEN_NODE(),
            GEO_DISPLAY_LIST(LAYER_OPAQUE, dl),
        GEO_CLOSE_NODE(),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert!((p[0].escala - 0.25).abs() < 1e-6, "media por media");
    }

    /// **Las alternativas de un selector salen etiquetadas y con números distintos.**
    ///
    /// El juego dibuja exactamente una. Fundirlas sin marcar produce z-fighting en los actores,
    /// donde son variantes de aspecto en la misma transformada.
    #[test]
    fn las_ramas_de_un_selector_van_numeradas() {
        let src = "\
const GeoLayout geo[] = {
    GEO_SWITCH_CASE(2, geo_switch_anim_state),
    GEO_OPEN_NODE(),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 0, 0, cara_normal_dl),
        GEO_ANIMATED_PART(LAYER_OPAQUE, 0, 0, 0, cara_aplastada_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0].rama,
            Some(("geo_switch_anim_state".to_string(), 0)),
            "la primera es la rama cero"
        );
        assert_eq!(p[1].rama, Some(("geo_switch_anim_state".to_string(), 1)));
    }

    /// **Lo que está fuera de un selector no lleva etiqueta.**
    ///
    /// Si la llevara, un consumidor que dibuje solo la rama activa se dejaría fuera geometría
    /// que se dibuja siempre.
    #[test]
    fn lo_de_fuera_del_selector_no_lleva_etiqueta() {
        let src = "\
const GeoLayout geo[] = {
    GEO_DISPLAY_LIST(LAYER_OPAQUE, siempre_dl),
    GEO_SWITCH_CASE(2, geo_switch_anim_state),
    GEO_OPEN_NODE(),
        GEO_DISPLAY_LIST(LAYER_OPAQUE, a_veces_dl),
    GEO_CLOSE_NODE(),
    GEO_DISPLAY_LIST(LAYER_OPAQUE, tambien_siempre_dl),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("geo", &layouts(src));
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].rama, None, "antes del selector");
        assert!(p[1].rama.is_some(), "dentro");
        assert_eq!(p[2].rama, None, "y después de cerrarlo");
    }
}
