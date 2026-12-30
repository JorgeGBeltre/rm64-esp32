//! Extracción y evaluación de `struct Animation` desde el código C de SM64 (cero ROM).
//!
//! Todas las animaciones de Mario (`assets/anims/anim_*.inc.c`, 193 ficheros) y de los 56 actores
//! animados (`actors/*/anims/*.inc.c`) están presentes como tablas C de texto plano (`indices` y
//! `values`) en la descompilación. Evaluarlas aquí replica línea por línea
//! `geo_set_animation_globals`, `geo_process_animated_part` y `retrieve_animation_index`
//! (`rendering_graph_node.c:553-637`, `graph_node.c:775-788`).

use std::collections::HashMap;
use std::path::Path;

use rm64_math::{Vec3f, Vec3s};

use crate::mesh_compiler::MeshCompiler;

/// Bandera C `ANIM_FLAG_HOR_TRANS` (`1 << 3`): solo traslación vertical en la raíz.
const ANIM_FLAG_HOR_TRANS: i16 = 1 << 3;
/// Bandera C `ANIM_FLAG_VERT_TRANS` (`1 << 4`): solo traslación lateral XZ en la raíz.
const ANIM_FLAG_VERT_TRANS: i16 = 1 << 4;
/// Bandera C `ANIM_FLAG_5` (`1 << 5`): animación deshabilitada.
const ANIM_FLAG_DISABLED: i16 = 1 << 5;
/// Bandera C `ANIM_FLAG_6` (`1 << 6`): sin traslación en la raíz.
const ANIM_FLAG_NO_TRANS: i16 = 1 << 6;

/// Valor fijo de `gMarioState->unkB0` (`0xBD` = 189, `src/game/mario.c:1890`).
const MARIO_ANIM_Y_TRANS: f32 = 189.0;

/// Una animación esquelética extraída del código fuente C de la referencia.
#[derive(Clone, Debug, Default)]
pub struct RawAnimation {
    /// Banderas (`ANIM_FLAG_*`).
    pub flags: i16,
    /// Divisor de la traslación de raíz (`animYTransDivisor`).
    pub y_trans_divisor: i16,
    /// Fotograma inicial (`startFrame`).
    pub start_frame: i16,
    /// Inicio del bucle (`loopStart`).
    pub loop_start: i16,
    /// Fin exclusivo del bucle (`loopEnd`).
    pub loop_end: i16,
    /// Tabla de pares `(max_frame, offset)` por componente (`u16[]`).
    pub indices: Vec<u16>,
    /// Tabla de muestras de traslación o ángulo `s16` (`s16[]`).
    pub values: Vec<i16>,
}

impl RawAnimation {
    /// Número total de fotogramas útiles de la animación (`>= 1`).
    #[must_use]
    pub fn frame_count(&self) -> u16 {
        self.loop_end.max(1) as u16
    }
}

/// Modo de lectura del atributo actual durante el recorrido de `GEO_ANIMATED_PART`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModoPasoAnim {
    Deshabilitado,
    TraslacionCompleta,
    TraslacionLateral,
    TraslacionVertical,
    SinTraslacion,
    Rotacion,
}

/// Cursor secuencial sobre `RawAnimation`, idéntico a `gCurrAnimAttribute` en SM64.
///
/// Es `Copy` para que `GeoCompiler` pueda guardar y restaurar el cursor al entrar en ramas
/// alternativas de `GEO_SWITCH_CASE` o `GEO_RENDER_RANGE`, evitando que las ramas inactivas
/// consuman atributos y desincronicen los huesos posteriores (`rendering_graph_node.c:545`).
#[derive(Clone, Copy, Debug)]
pub struct AnimCursor<'a> {
    anim: &'a RawAnimation,
    frame: usize,
    attr: usize,
    modo: ModoPasoAnim,
    trans_mul: f32,
}

impl<'a> AnimCursor<'a> {
    /// Inicializa el cursor para evaluar `anim` en `frame`.
    #[must_use]
    pub fn new(anim: &'a RawAnimation, frame: u16, es_mario: bool) -> Self {
        let modo = if (anim.flags & ANIM_FLAG_DISABLED) != 0 {
            ModoPasoAnim::Deshabilitado
        } else if (anim.flags & ANIM_FLAG_HOR_TRANS) != 0 {
            ModoPasoAnim::TraslacionVertical
        } else if (anim.flags & ANIM_FLAG_VERT_TRANS) != 0 {
            ModoPasoAnim::TraslacionLateral
        } else if (anim.flags & ANIM_FLAG_NO_TRANS) != 0 {
            ModoPasoAnim::SinTraslacion
        } else {
            ModoPasoAnim::TraslacionCompleta
        };

        let trans_mul = if anim.y_trans_divisor == 0 {
            1.0
        } else if es_mario {
            MARIO_ANIM_Y_TRANS / f32::from(anim.y_trans_divisor)
        } else {
            1.0
        };

        Self {
            anim,
            frame: frame as usize,
            attr: 0,
            modo,
            trans_mul,
        }
    }

    /// Equivalente exacto a `retrieve_animation_index` + lectura en `gCurrAnimData`.
    fn lee_valor(&mut self) -> i16 {
        let max_frame = self.anim.indices.get(self.attr).copied().unwrap_or(0) as usize;
        let offset = self.anim.indices.get(self.attr + 1).copied().unwrap_or(0) as usize;
        self.attr += 2;

        if max_frame == 0 {
            return 0;
        }
        let idx = if self.frame < max_frame {
            offset + self.frame
        } else {
            offset + max_frame - 1
        };
        self.anim.values.get(idx).copied().unwrap_or(0)
    }

    /// Consume los atributos de un `GEO_ANIMATED_PART` y devuelve `(traslacion, rotacion_xyz)`.
    pub fn siguiente_pieza(&mut self, offset_nodo: [i16; 3]) -> (Vec3f, Vec3s) {
        let mut tx = f32::from(offset_nodo[0]);
        let mut ty = f32::from(offset_nodo[1]);
        let mut tz = f32::from(offset_nodo[2]);

        match self.modo {
            ModoPasoAnim::Deshabilitado => {
                return (Vec3f::new(tx, ty, tz), Vec3s::ZERO);
            }
            ModoPasoAnim::TraslacionCompleta => {
                tx += f32::from(self.lee_valor()) * self.trans_mul;
                ty += f32::from(self.lee_valor()) * self.trans_mul;
                tz += f32::from(self.lee_valor()) * self.trans_mul;
                self.modo = ModoPasoAnim::Rotacion;
            }
            ModoPasoAnim::TraslacionLateral => {
                tx += f32::from(self.lee_valor()) * self.trans_mul;
                self.attr += 2;
                tz += f32::from(self.lee_valor()) * self.trans_mul;
                self.modo = ModoPasoAnim::Rotacion;
            }
            ModoPasoAnim::TraslacionVertical => {
                self.attr += 2;
                ty += f32::from(self.lee_valor()) * self.trans_mul;
                self.attr += 2;
                self.modo = ModoPasoAnim::Rotacion;
            }
            ModoPasoAnim::SinTraslacion => {
                self.attr += 6;
                self.modo = ModoPasoAnim::Rotacion;
            }
            ModoPasoAnim::Rotacion => {}
        }

        let rx = self.lee_valor();
        let ry = self.lee_valor();
        let rz = self.lee_valor();
        (Vec3f::new(tx, ty, tz), Vec3s::new(rx, ry, rz))
    }
}

/// Parsea todas las definiciones `struct Animation` junto con sus tablas `u16` y `s16` de un texto C.
#[must_use]
pub fn parse_animations_in_src(src: &str) -> HashMap<String, RawAnimation> {
    let mut tablas_u16: HashMap<String, Vec<u16>> = HashMap::new();
    let mut tablas_s16: HashMap<String, Vec<i16>> = HashMap::new();

    for (pos, _) in src.match_indices("u16 ") {
        let resto = &src[pos..];
        let (Some(nombre), Some(cuerpo)) = (
            MeshCompiler::nombre_de_array(resto, "u16 "),
            MeshCompiler::cuerpo_del_array(resto),
        ) else {
            continue;
        };
        let vals: Vec<u16> = enteros_c(cuerpo).into_iter().map(|n| n as u16).collect();
        if !vals.is_empty() {
            tablas_u16.insert(nombre, vals);
        }
    }

    for (pos, _) in src.match_indices("s16 ") {
        let resto = &src[pos..];
        let (Some(nombre), Some(cuerpo)) = (
            MeshCompiler::nombre_de_array(resto, "s16 "),
            MeshCompiler::cuerpo_del_array(resto),
        ) else {
            continue;
        };
        // `as u16 as i16` preserva los literales hexadecimales en complemento a dos como `0xF97C`.
        let vals: Vec<i16> = enteros_c(cuerpo)
            .into_iter()
            .map(|n| n as u16 as i16)
            .collect();
        if !vals.is_empty() {
            tablas_s16.insert(nombre, vals);
        }
    }

    let mut anims = HashMap::new();
    for (pos, _) in src.match_indices("struct Animation ") {
        let resto = &src[pos + "struct Animation ".len()..];
        let Some(igual) = resto.find('=') else {
            continue;
        };
        let mut cabecera = resto[..igual].trim();
        if cabecera.contains('*') {
            continue;
        }
        if let Some(corchete) = cabecera.find('[') {
            cabecera = cabecera[..corchete].trim();
        }
        if cabecera.is_empty() || cabecera.contains(char::is_whitespace) {
            continue;
        }
        let Some(cuerpo) = MeshCompiler::cuerpo_del_array(&resto[igual..]) else {
            continue;
        };

        let campos: Vec<&str> = cuerpo.split(',').map(str::trim).collect();
        if campos.len() < 8 {
            continue;
        }

        let lee_i16 = |s: &str| -> i16 { enteros_c(s).first().copied().unwrap_or(0) as u16 as i16 };
        let sym_val = limpia_simbolo(campos[6]);
        let sym_idx = limpia_simbolo(campos[7]);

        let (Some(values), Some(indices)) = (tablas_s16.get(&sym_val), tablas_u16.get(&sym_idx))
        else {
            continue;
        };

        anims.insert(
            cabecera.to_string(),
            RawAnimation {
                flags: lee_i16(campos[0]),
                y_trans_divisor: lee_i16(campos[1]),
                start_frame: lee_i16(campos[2]),
                loop_start: lee_i16(campos[3]),
                loop_end: lee_i16(campos[4]),
                indices: indices.clone(),
                values: values.clone(),
            },
        );
    }

    anims
}

/// Carga una animación de Mario por su ID (`0x00..=0xD0`) desde `assets/anims/anim_XX.inc.c`.
#[must_use]
pub fn load_mario_animation(decomp: &Path, anim_id: u16) -> Option<RawAnimation> {
    let nombre_fichero = format!("anim_{anim_id:02X}.inc.c");
    let ruta = decomp.join("assets/anims").join(nombre_fichero);
    let contenido = std::fs::read_to_string(ruta).ok()?;
    let clave = format!("anim_{anim_id:02X}");
    let mut mapa = parse_animations_in_src(&contenido);
    mapa.remove(&clave).or_else(|| mapa.into_values().next())
}

/// Carga la animación de reposo por defecto (`table[0]`) de cada carpeta de actor en `actors/`.
#[must_use]
pub fn load_actor_default_animations(actors_dir: &Path) -> HashMap<String, RawAnimation> {
    let mut por_actor = HashMap::new();
    let Ok(entradas) = std::fs::read_dir(actors_dir) else {
        return por_actor;
    };

    for entry in entradas.flatten() {
        let dir_actor = entry.path();
        if !dir_actor.is_dir() {
            continue;
        }
        let Some(nombre_actor) = dir_actor.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let dir_anims = dir_actor.join("anims");
        if !dir_anims.is_dir() {
            continue;
        }

        // Concatenamos todos los `.inc.c` de `anims/` porque algunos actores definen `indices` y
        // `values` en ficheros separados o incluidos por `data.inc.c`.
        let mut acumulado = String::new();
        if let Ok(ficheros) = std::fs::read_dir(&dir_anims) {
            for f in ficheros.flatten() {
                let p = f.path();
                if p.extension().and_then(|e| e.to_str()) == Some("c") {
                    if let Ok(texto) = std::fs::read_to_string(&p) {
                        acumulado.push_str(&texto);
                        acumulado.push('\n');
                    }
                }
            }
        }
        if acumulado.is_empty() {
            continue;
        }

        let mut anims = parse_animations_in_src(&acumulado);
        if anims.is_empty() {
            continue;
        }

        // `table.inc.c` declara en su primera entrada `&simbolo_anim_0` la animación inicial (0).
        let elegida = std::fs::read_to_string(dir_anims.join("table.inc.c"))
            .ok()
            .and_then(|tabla| primer_simbolo_de_tabla(&tabla))
            .and_then(|sim| anims.remove(&sim))
            .or_else(|| {
                let mut claves: Vec<String> = anims.keys().cloned().collect();
                claves.sort();
                claves.first().and_then(|k| anims.remove(k))
            });

        if let Some(anim) = elegida {
            por_actor.insert(nombre_actor.to_string(), anim);
        }
    }

    por_actor
}

fn primer_simbolo_de_tabla(tabla_src: &str) -> Option<String> {
    let cuerpo = MeshCompiler::cuerpo_del_array(tabla_src)?;
    for item in cuerpo.split(',') {
        let s = limpia_simbolo(item);
        if !s.is_empty() && s != "NULL" && s != "0" {
            return Some(s);
        }
    }
    None
}

fn limpia_simbolo(s: &str) -> String {
    let limpio = crate::sin_comentarios(s);
    limpio
        .trim()
        .trim_start_matches('&')
        .trim()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .find(|t| !t.is_empty())
        .unwrap_or("")
        .to_string()
}

fn enteros_c(texto: &str) -> Vec<i64> {
    let mut fuera = Vec::new();
    let chars: Vec<char> = texto.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let neg = if chars[i] == '-' && i + 1 < chars.len() {
            i += 1;
            -1_i64
        } else {
            1_i64
        };

        if chars[i] == '0' && i + 1 < chars.len() && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
            let ini = i + 2;
            let mut j = ini;
            while j < chars.len() && chars[j].is_ascii_hexdigit() {
                j += 1;
            }
            if j > ini {
                let hex: String = chars[ini..j].iter().collect();
                if let Ok(v) = i64::from_str_radix(&hex, 16) {
                    fuera.push(neg * v);
                }
            }
            i = j;
            continue;
        }

        if chars[i].is_ascii_digit() {
            let ini = i;
            let mut j = ini;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let dec: String = chars[ini..j].iter().collect();
            if let Ok(v) = dec.parse::<i64>() {
                fuera.push(neg * v);
            }
            i = j;
            continue;
        }

        i += 1;
    }

    fuera
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsea_animacion_c_y_evalua_raiz_y_huesos_con_complemento_a_dos() {
        let src = r"
static const u16 demo_indices[] = {
    0x0001, 0x0000, 0x0002, 0x0001, 0x0001, 0x0000,
    0x0001, 0x0000, 0x0001, 0x0003, 0x0001, 0x0000,
    0x0001, 0x0004, 0x0001, 0x0000, 0x0001, 0x0005,
};
static const s16 demo_values[] = {
    0x0000, 0x00AA, 0x00BB, 0x3FFF, 0xF97C, 0x4000,
};
static const struct Animation demo_anim[] = {
    1,
    189,
    0,
    0,
    2,
    ANIMINDEX_NUMPARTS(demo_indices),
    demo_values,
    demo_indices,
    0,
};
";
        let anims = parse_animations_in_src(src);
        let a = anims.get("demo_anim").expect("animación parseada");
        assert_eq!(a.frame_count(), 2);

        let mut c0 = AnimCursor::new(a, 0, true);
        let (t_raiz, r_raiz) = c0.siguiente_pieza([0, 0, 0]);
        assert!((t_raiz.y - 170.0).abs() < 1e-4, "0x00AA * (189/189) = 170");
        assert_eq!(r_raiz, Vec3s::new(0, 0x3FFF, 0));

        let (t_hueso, r_hueso) = c0.siguiente_pieza([68, 0, 0]);
        assert_eq!(t_hueso, Vec3f::new(68.0, 0.0, 0.0));
        assert_eq!(r_hueso.x, -1668, "0xF97C en complemento a dos es -1668");
        assert_eq!(r_hueso.z, 0x4000);
    }
}
