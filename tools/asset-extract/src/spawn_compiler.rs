//! Resuelve qué objetos aparecen en cada área de cada nivel (M14).
//!
//! # El área no se lee, se resuelve
//!
//! La tentación es contar los `OBJECT(...)` que hay dentro de cada bloque `AREA(...)`. De los
//! 639 que declaran los scripts de nivel, **solo 110 están ahí**: los otros 529 viven en
//! funciones sueltas —`script_func_local_1`, `_2`…— a las que el área llama con `JUMP_LINK`.
//!
//! Un extractor que solo mire dentro del bloque se deja el 83% de los objetos del juego, y no
//! da error: simplemente aparecen mundos vacíos.
//!
//! # Lo que no se resuelve
//!
//! El comportamiento. La referencia tiene 237 distintos y `BehaviorType` tiene siete, así que
//! casi todos los objetos entran como estáticos: se dibujan donde deben y no hacen nada. Es
//! mejor que no estar —un mundo con sus árboles y sus rejas quietos se parece mucho más al
//! juego que uno vacío— pero conviene no confundirlo con tener los objetos.

#![allow(dead_code)]

use std::collections::HashMap;

/// Un objeto declarado en el script de un nivel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawn {
    /// El `MODEL_*` con el que se dibuja.
    pub modelo: String,
    /// Dónde aparece.
    pub pos: [i16; 3],
    /// Su giro alrededor del eje vertical.
    ///
    /// Del `/*angle*/ rx, ry, rz` de la referencia se conserva **solo `ry`**: los otros dos son
    /// cero en la práctica totalidad de los objetos, y el motor no tiene dónde ponerlos.
    pub yaw: i16,
    /// El nombre de su comportamiento, tal como lo escribe la referencia.
    pub comportamiento: String,
    /// En qué actos aparece. Cero significa «en todos».
    pub actos: u8,
}

/// Compilador de spawns de nivel.
pub struct SpawnCompiler;

impl SpawnCompiler {
    /// Los objetos de un script de nivel, agrupados por área.
    #[must_use]
    pub fn parse_content(src: &str) -> Vec<(u8, Vec<Spawn>)> {
        let funciones = Self::bloques_de_script(src);
        let mut fuera = Vec::new();

        for (indice, cuerpo) in Self::bloques_de_area(src) {
            let mut objetos = Vec::new();

            for linea in cuerpo.lines() {
                let l = linea.trim();

                // Un objeto declarado dentro del propio bloque de área.
                if let Some(s) = Self::objeto(l) {
                    objetos.push(s);
                    continue;
                }

                // O una llamada a una función que los trae.
                if let Some(destino) = Self::entre_parentesis(l, "JUMP_LINK") {
                    if let Some(cuerpo) = funciones.get(destino.trim()) {
                        objetos.extend(cuerpo.lines().filter_map(|l| Self::objeto(l.trim())));
                    }
                }
            }

            if !objetos.is_empty() {
                fuera.push((indice, objetos));
            }
        }

        fuera
    }

    /// Los `static const LevelScript <nombre>[] = { ... }` del fichero.
    fn bloques_de_script(src: &str) -> HashMap<String, &str> {
        let mut fuera = HashMap::new();

        for (inicio, _) in src.match_indices("LevelScript ") {
            let resto = &src[inicio..];
            let (Some(nombre), Some(cuerpo)) = (
                crate::mesh_compiler::MeshCompiler::nombre_de_array(resto, "LevelScript "),
                crate::mesh_compiler::MeshCompiler::cuerpo_del_array(resto),
            ) else {
                continue;
            };
            fuera.insert(nombre, cuerpo);
        }

        fuera
    }

    /// Los bloques `AREA(índice, geo) … END_AREA()` con su contenido.
    fn bloques_de_area(src: &str) -> Vec<(u8, &str)> {
        let mut fuera = Vec::new();
        let mut resto = src;

        while let Some(i) = resto.find("AREA(") {
            // `END_AREA` contiene `AREA(`, así que hay que asegurarse de no engancharlo.
            if resto[..i].ends_with("END_") {
                resto = &resto[i + 5..];
                continue;
            }

            let tras = &resto[i + 5..];
            let Some(fin_args) = tras.find(')') else {
                break;
            };

            let limpio = crate::sin_comentarios(&tras[..fin_args]);
            let indice = limpio
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<u8>().ok());

            let Some(fin) = tras.find("END_AREA") else {
                break;
            };

            if let Some(idx) = indice {
                fuera.push((idx, &tras[fin_args..fin]));
            }
            resto = &tras[fin..];
        }

        fuera
    }

    /// Un `OBJECT(...)` o `OBJECT_WITH_ACTS(...)`, si la línea lo es.
    ///
    /// Los comentarios de la referencia van **entre** los argumentos —`/*model*/`, `/*pos*/`—
    /// así que se limpian antes de partir por comas. Sin eso, el primer argumento sería el
    /// comentario y no el modelo.
    fn objeto(linea: &str) -> Option<Spawn> {
        let args = Self::entre_parentesis(linea, "OBJECT_WITH_ACTS")
            .map(|a| (a, true))
            .or_else(|| Self::entre_parentesis(linea, "OBJECT").map(|a| (a, false)))?;

        let (args, con_actos) = args;
        let limpio = crate::sin_comentarios(args);
        let p: Vec<&str> = limpio.split(',').map(str::trim).collect();

        // modelo, x, y, z, rx, ry, rz, param, bhv [, actos]
        if p.len() < 9 {
            return None;
        }

        let num = |s: &str| s.parse::<i32>().unwrap_or(0) as i16;

        Some(Spawn {
            modelo: p[0].to_string(),
            pos: [num(p[1]), num(p[2]), num(p[3])],
            yaw: num(p[5]),
            comportamiento: p[8].to_string(),
            actos: if con_actos {
                p.get(9)
                    .and_then(|s| s.trim().parse::<u8>().ok())
                    .unwrap_or(0)
            } else {
                0
            },
        })
    }

    /// El contenido entre paréntesis de una macro, si la línea empieza por ella.
    ///
    /// Compara el nombre entero: por prefijo, `OBJECT` se tragaría a `OBJECT_WITH_ACTS` y le
    /// robaría su último argumento.
    fn entre_parentesis<'a>(linea: &'a str, macro_: &str) -> Option<&'a str> {
        let resto = linea.strip_prefix(macro_)?;
        let dentro = resto.trim_start().strip_prefix('(')?;
        let fin = dentro.rfind(')')?;
        Some(&dentro[..fin])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = r"
static const LevelScript script_func_local_1[] = {
    OBJECT(/*model*/ MODEL_BOB_SEESAW_PLATFORM, /*pos*/ -2303, 717, 1024, /*angle*/ 0, 45, 0, /*bhvParam*/ 0, /*bhv*/ bhvSeesawPlatform),
    OBJECT(/*model*/ MODEL_GOOMBA, /*pos*/ 100, 200, 300, /*angle*/ 0, 0, 0, /*bhvParam*/ 0, /*bhv*/ bhvGoomba),
    RETURN(),
};

const LevelScript level_bob_entry[] = {
    AREA(/*index*/ 1, bob_geo),
        JUMP_LINK(script_func_local_1),
        OBJECT(/*model*/ MODEL_STAR, /*pos*/ 1, 2, 3, /*angle*/ 0, 90, 0, /*bhvParam*/ 0, /*bhv*/ bhvStar),
        TERRAIN(/*terrainData*/ bob_collision),
    END_AREA(),
};
";

    /// **Los objetos que llegan por `JUMP_LINK` cuentan.**
    ///
    /// Son el 83% de los del juego. Mirando solo dentro del bloque de área, los mundos salen
    /// vacíos y nada avisa.
    #[test]
    fn los_objetos_de_las_funciones_enlazadas_cuentan() {
        let areas = SpawnCompiler::parse_content(SCRIPT);
        assert_eq!(areas.len(), 1);

        let (indice, objetos) = &areas[0];
        assert_eq!(*indice, 1);
        assert_eq!(
            objetos.len(),
            3,
            "dos de la función y uno del propio bloque"
        );
    }

    /// **Los campos salen en su sitio, con los comentarios de por medio.**
    #[test]
    fn los_campos_del_objeto_se_parsean() {
        let areas = SpawnCompiler::parse_content(SCRIPT);
        let o = &areas[0].1[0];

        assert_eq!(o.modelo, "MODEL_BOB_SEESAW_PLATFORM");
        assert_eq!(o.pos, [-2303, 717, 1024]);
        assert_eq!(o.yaw, 45, "del ángulo solo se guarda el vertical");
        assert_eq!(o.comportamiento, "bhvSeesawPlatform");
    }

    /// **`OBJECT_WITH_ACTS` no se confunde con `OBJECT`.**
    ///
    /// Comparando por prefijo, el segundo se tragaría al primero y le robaría los actos.
    #[test]
    fn los_actos_se_leen_de_su_macro() {
        let src = r"
const LevelScript s[] = {
    AREA(/*index*/ 2, geo),
        OBJECT_WITH_ACTS(/*model*/ MODEL_STAR, /*pos*/ 0, 0, 0, /*angle*/ 0, 0, 0, /*bhvParam*/ 0, /*bhv*/ bhvStar, /*acts*/ 3),
    END_AREA(),
};
";
        let areas = SpawnCompiler::parse_content(src);
        assert_eq!(areas[0].0, 2);
        assert_eq!(areas[0].1[0].actos, 3);
    }

    /// **`END_AREA` no se confunde con el principio de un área.**
    ///
    /// Contiene `AREA(` literalmente, y engancharlo dejaría un área fantasma con el resto del
    /// fichero dentro.
    #[test]
    fn el_cierre_no_abre_un_area() {
        let src = r"
const LevelScript s[] = {
    AREA(/*index*/ 1, geo),
        OBJECT(/*model*/ MODEL_STAR, /*pos*/ 0, 0, 0, /*angle*/ 0, 0, 0, /*bhvParam*/ 0, /*bhv*/ bhvStar),
    END_AREA(),
    AREA(/*index*/ 2, geo2),
        OBJECT(/*model*/ MODEL_GOOMBA, /*pos*/ 9, 9, 9, /*angle*/ 0, 0, 0, /*bhvParam*/ 0, /*bhv*/ bhvGoomba),
    END_AREA(),
};
";
        let areas = SpawnCompiler::parse_content(src);
        assert_eq!(areas.len(), 2, "dos áreas, no una ni tres");
        assert_eq!(areas[0].1.len(), 1);
        assert_eq!(areas[1].0, 2);
        assert_eq!(areas[1].1[0].modelo, "MODEL_GOOMBA");
    }
}
