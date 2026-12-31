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

use rm64_assets::ModelPart;
use rm64_math::{Mat4, Vec3f, Vec3s};

use crate::anim_compiler::AnimCursor;

/// Una pieza de un modelo: una display list colocada y orientada en su sitio.
#[derive(Clone, Debug, PartialEq)]
pub struct Pieza {
    /// Nombre de la display list que la dibuja.
    pub display_list: String,
    /// Capa de render, como la nombra la referencia (`LAYER_OPAQUE`, `LAYER_ALPHA`…).
    pub capa: String,
    /// Desplazamiento acumulado desde el origen del modelo, ya con la escala y rotación aplicadas.
    pub offset: [i16; 3],
    /// Escala uniforme acumulada. `1.0` si ningún ancestro la toca.
    pub escala: f32,
    /// Rotación ortonormal 3×3 acumulada de los huesos ancestros en punto fijo Q2.14.
    pub rot_q14: [[i16; 3]; 3],
    /// Si la pieza cuelga de un nodo `GEO_BILLBOARD*` y debe encarar siempre a la cámara.
    pub billboard: bool,
    /// `Lights1` dejado cargado en el RSP por una pieza hermana previa en el mismo `GeoLayout`.
    pub luz_heredada: Option<String>,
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

/// Lo que un nodo hereda de su padre en la pila de matrices del grafo de escena.
#[derive(Clone, Copy, Debug)]
struct Marco {
    matriz: Mat4,
    escala: f32,
    billboard: bool,
}

impl Default for Marco {
    fn default() -> Self {
        Self {
            matriz: Mat4::IDENTITY,
            escala: 1.0,
            billboard: false,
        }
    }
}

/// Estado compartido durante el recorrido de un árbol `GeoLayout`.
struct ContextoRecorrido<'a, 'b> {
    layouts: &'b HashMap<String, String>,
    luces_finales: Option<&'b HashMap<String, Option<String>>>,
    cursor: Option<AnimCursor<'a>>,
    luz_rsp: Option<String>,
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
    /// Los `MODEL_*` con su valor, de `include/model_ids.h` (incluidos alias simbólicos como
    /// `#define MODEL_CASTLE_GROUNDS_WARP_PIPE MODEL_LEVEL_GEOMETRY_16`).
    #[must_use]
    pub fn parse_model_ids(src: &str) -> HashMap<String, u16> {
        let mut fuera = HashMap::new();
        let mut alias: Vec<(String, String)> = Vec::new();

        for linea in src.lines() {
            let l = crate::sin_comentarios(linea.trim());
            let Some(resto) = l.trim().strip_prefix("#define MODEL_") else {
                continue;
            };

            let mut it = resto.split_whitespace();
            let (Some(nombre), Some(valor)) = (it.next(), it.next()) else {
                continue;
            };

            let clave = format!("MODEL_{nombre}");
            let v = valor
                .strip_prefix("0x")
                .and_then(|h| u16::from_str_radix(h, 16).ok())
                .or_else(|| valor.parse::<u16>().ok());

            if let Some(v) = v {
                fuera.insert(clave, v);
            } else if valor.starts_with("MODEL_") {
                alias.push((clave, valor.to_string()));
            }
        }

        for _ in 0..4 {
            let mut progreso = false;
            for (clave, destino) in &alias {
                if !fuera.contains_key(clave) {
                    if let Some(&v) = fuera.get(destino) {
                        fuera.insert(clave.clone(), v);
                        progreso = true;
                    }
                }
            }
            if !progreso {
                break;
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
                .strip_prefix("LOAD_MODEL_FROM_GEO")
                .and_then(|r| r.trim_start().strip_prefix('('))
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

    /// Las asociaciones directas `LOAD_MODEL_FROM_DL(MODEL_*, dl, LAYER_*)` de un script de nivel.
    #[must_use]
    pub fn parse_direct_dl_loads(src: &str) -> Vec<(String, String, String)> {
        let mut fuera = Vec::new();
        for linea in src.lines() {
            let l = crate::sin_comentarios(linea.trim());
            let Some(args) = l
                .trim()
                .strip_prefix("LOAD_MODEL_FROM_DL")
                .and_then(|r| r.trim_start().strip_prefix('('))
                .and_then(|r| r.split(')').next())
            else {
                continue;
            };
            let mut it = args.split(',');
            if let (Some(modelo), Some(dl), Some(capa)) = (it.next(), it.next(), it.next()) {
                fuera.push((
                    modelo.trim().to_string(),
                    dl.trim().to_string(),
                    capa.trim().to_string(),
                ));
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

    /// Aplana un geo layout a la lista de piezas que dibuja (sin animación activa).
    #[must_use]
    pub fn aplana(raiz: &str, layouts: &HashMap<String, String>) -> Vec<Pieza> {
        Self::aplana_con_contexto(raiz, layouts, None, None)
    }

    /// Aplana un geo layout evaluando opcionalmente una animación esquelética y el rastro de luces
    /// `Lights1` heredadas en el RSP entre piezas consecutivas.
    #[must_use]
    pub fn aplana_con_contexto(
        raiz: &str,
        layouts: &HashMap<String, String>,
        cursor: Option<AnimCursor<'_>>,
        luces_finales: Option<&HashMap<String, Option<String>>>,
    ) -> Vec<Pieza> {
        let mut piezas = Vec::new();
        let mut pila: Vec<Marco> = vec![Marco::default()];
        let mut ctx = ContextoRecorrido {
            layouts,
            luces_finales,
            cursor,
            luz_rsp: None,
        };
        Self::recorre(raiz, &mut ctx, &mut pila, &mut piezas, &mut Vec::new(), 0);
        piezas
    }

    /// Recorre un layout acumulando matrices 4×4, rotaciones de huesos y banderas de billboard.
    fn recorre(
        nombre: &str,
        ctx: &mut ContextoRecorrido<'_, '_>,
        pila: &mut Vec<Marco>,
        piezas: &mut Vec<Pieza>,
        ramas: &mut Vec<(String, u16)>,
        hondura: usize,
    ) {
        if hondura > HONDURA {
            return;
        }

        let Some(cuerpo) = ctx.layouts.get(nombre) else {
            return;
        };

        let mut pendiente: Option<Marco> = None;
        let mut selector: Option<String> = None;
        let mut cuenta_ramas: Vec<u16> = Vec::new();
        // Guarda `(cursor_entrada, cursor_tras_rama_0)` en cada nivel de `GEO_OPEN_NODE` para que
        // las ramas alternativas de un `GEO_SWITCH_CASE` evalúen el mismo hueso sin desincronizar
        // los huesos posteriores del cuerpo (`rendering_graph_node.c:545`).
        let mut cursores_switch: Vec<Option<(Option<AnimCursor<'_>>, Option<AnimCursor<'_>>)>> =
            Vec::new();
        let mut rango_pendiente: Option<u16> = None;
        let mut rangos_vistos: u16 = 0;
        let mut cursor_antes_de_rangos: Option<Option<AnimCursor<'_>>> = None;

        for linea in cuerpo.lines() {
            let limpia = crate::sin_comentarios(linea);
            let l = limpia.trim();
            if l.is_empty() {
                continue;
            }
            let actual = *pila.last().unwrap_or(&Marco::default());

            if l.starts_with("GEO_OPEN_NODE") {
                pila.push(pendiente.take().unwrap_or(actual));
                if let Some(n) = rango_pendiente.take() {
                    if let Some(base) = cursor_antes_de_rangos {
                        if n > 0 {
                            ctx.cursor = base;
                        }
                    }
                    ramas.push((RANGO.to_string(), n));
                    cuenta_ramas.push(RAMA_FIJA);
                    cursores_switch.push(None);
                } else if let Some(sel) = selector.take() {
                    ramas.push((sel, 0));
                    cuenta_ramas.push(0);
                    cursores_switch.push(Some((ctx.cursor, None)));
                } else {
                    cuenta_ramas.push(u16::MAX);
                    cursores_switch.push(None);
                }
            } else if l.starts_with("GEO_CLOSE_NODE") {
                let cerrado = if pila.len() > 1 { pila.pop() } else { None };
                if cuenta_ramas.pop() != Some(u16::MAX) {
                    ramas.pop();
                }
                if let Some(Some((_, Some(tras_cero)))) = cursores_switch.pop() {
                    ctx.cursor = Some(tras_cero);
                }
                // `src/engine/geo_layout.c:142-153`: conserva el marco cerrado para un posible
                // segundo `GEO_OPEN_NODE` consecutivo (`GEO-21`).
                pendiente = cerrado;
            } else if Self::args(l, "GEO_SHADOW").is_some()
                || Self::args(l, "GEO_ASM").is_some()
                || Self::args(l, "GEO_CULLING_RADIUS").is_some()
            {
                pendiente = None;
            } else if let Some(args) = Self::args(l, "GEO_SWITCH_CASE") {
                pendiente = None;
                if let Some((_, funcion)) = args.split_once(',') {
                    selector = Some(funcion.trim().to_string());
                }
            } else if Self::args(l, "GEO_RENDER_RANGE").is_some() {
                pendiente = None;
                if rangos_vistos == 0 {
                    cursor_antes_de_rangos = Some(ctx.cursor);
                }
                rango_pendiente = Some(rangos_vistos);
                rangos_vistos = rangos_vistos.saturating_add(1);
            } else if let Some(args) = Self::args(l, "GEO_ANIMATED_PART") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let local_off = [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])];
                    let (trans, rot) = match ctx.cursor.as_mut() {
                        Some(cur) => cur.siguiente_pieza(local_off),
                        None => (
                            Vec3f::new(
                                f32::from(local_off[0]),
                                f32::from(local_off[1]),
                                f32::from(local_off[2]),
                            ),
                            Vec3s::ZERO,
                        ),
                    };
                    let m = Self::compone(actual, Mat4::rotate_xyz_and_translate(trans, rot));
                    Self::emite(piezas, p[4], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_TRANSLATE_ROTATE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 8 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m = Self::traslada_y_rota_grados(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                        [Self::num(p[4]), Self::num(p[5]), Self::num(p[6])],
                    );
                    Self::emite(piezas, p[7], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_TRANSLATE_ROTATE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 7 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    pendiente = Some(Self::traslada_y_rota_grados(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                        [Self::num(p[4]), Self::num(p[5]), Self::num(p[6])],
                    ));
                }
            } else if let Some(args) = Self::args(l, "GEO_TRANSLATE_NODE_WITH_DL")
                .or_else(|| Self::args(l, "GEO_TRANSLATE_WITH_DL"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    let m =
                        Self::desplaza(actual, [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])]);
                    Self::emite(piezas, p[4], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                }
            } else if let Some(args) =
                Self::args(l, "GEO_TRANSLATE_NODE").or_else(|| Self::args(l, "GEO_TRANSLATE"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    pendiente = Some(Self::desplaza(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    ));
                }
            } else if let Some(args) = Self::args(l, "GEO_ROTATION_NODE_WITH_DL")
                .or_else(|| Self::args(l, "GEO_ROTATE_WITH_DL"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m = Self::traslada_y_rota_grados(
                        actual,
                        [0, 0, 0],
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    );
                    Self::emite(piezas, p[4], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) =
                Self::args(l, "GEO_ROTATION_NODE").or_else(|| Self::args(l, "GEO_ROTATE"))
            {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    pendiente = Some(Self::traslada_y_rota_grados(
                        actual,
                        [0, 0, 0],
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    ));
                }
            } else if let Some(args) = Self::args(l, "GEO_ROTATE_Y_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 3 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m =
                        Self::traslada_y_rota_grados(actual, [0, 0, 0], [0, Self::num(p[1]), 0]);
                    Self::emite(piezas, p[2], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_ROTATE_Y") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    pendiente = Some(Self::traslada_y_rota_grados(
                        actual,
                        [0, 0, 0],
                        [0, Self::num(p[1]), 0],
                    ));
                }
            } else if let Some(args) = Self::args(l, "GEO_BILLBOARD_WITH_PARAMS_AND_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 5 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m = Self::activa_billboard(Self::desplaza(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    ));
                    Self::emite(piezas, p[4], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_BILLBOARD_WITH_PARAMS") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 4 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m = Self::activa_billboard(Self::desplaza(
                        actual,
                        [Self::num(p[1]), Self::num(p[2]), Self::num(p[3])],
                    ));
                    pendiente = Some(m);
                }
            } else if Self::args(l, "GEO_BILLBOARD").is_some() {
                Self::marca_rama_con_cursor(
                    ramas,
                    &mut cuenta_ramas,
                    &mut cursores_switch,
                    &mut ctx.cursor,
                );
                pendiente = Some(Self::activa_billboard(actual));
            } else if let Some(args) = Self::args(l, "GEO_SCALE_WITH_DL") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 3 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    let m = Self::escala(actual, Self::num32(p[1]));
                    Self::emite(piezas, p[2], p[0], m, ramas, ctx);
                    pendiente = Some(m);
                }
            } else if let Some(args) = Self::args(l, "GEO_SCALE") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    pendiente = Some(Self::escala(actual, Self::num32(p[1])));
                }
            } else if let Some(args) = Self::args(l, "GEO_DISPLAY_LIST") {
                let p: Vec<&str> = args.split(',').map(str::trim).collect();
                if p.len() >= 2 {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    Self::emite(piezas, p[1], p[0], actual, ramas, ctx);
                }
            } else if let Some(args) = Self::args(l, "GEO_BRANCH_AND_LINK") {
                Self::marca_rama_con_cursor(
                    ramas,
                    &mut cuenta_ramas,
                    &mut cursores_switch,
                    &mut ctx.cursor,
                );
                Self::recorre(args.trim(), ctx, pila, piezas, ramas, hondura + 1);
            } else if let Some(args) = Self::args(l, "GEO_BRANCH") {
                if let Some((_, destino)) = args.split_once(',') {
                    Self::marca_rama_con_cursor(
                        ramas,
                        &mut cuenta_ramas,
                        &mut cursores_switch,
                        &mut ctx.cursor,
                    );
                    Self::recorre(destino.trim(), ctx, pila, piezas, ramas, hondura + 1);
                }
            }
        }
    }

    /// Avanza el número de rama del selector abierto y sincroniza el cursor de animación.
    fn marca_rama_con_cursor<'a>(
        ramas: &mut [(String, u16)],
        cuenta: &mut [u16],
        cursores_switch: &mut [Option<(Option<AnimCursor<'a>>, Option<AnimCursor<'a>>)>],
        cursor: &mut Option<AnimCursor<'a>>,
    ) {
        let (Some(actual), Some(n)) = (ramas.last_mut(), cuenta.last_mut()) else {
            return;
        };
        if *n == u16::MAX || *n == RAMA_FIJA {
            return;
        }
        if let Some(Some((entrada, tras_cero))) = cursores_switch.last_mut() {
            if *n == 1 {
                *tras_cero = *cursor;
            }
            if *n >= 1 {
                *cursor = *entrada;
            }
        }
        actual.1 = *n;
        *n = n.saturating_add(1);
    }

    /// Compone una matriz local `local` delante del marco padre (`local * padre` en vector-fila).
    fn compone(padre: Marco, local: Mat4) -> Marco {
        Marco {
            matriz: local.mul_affine(&padre.matriz),
            escala: padre.escala,
            billboard: padre.billboard,
        }
    }

    /// Desplaza un marco por un offset local, aplicándole la rotación y escala vigentes.
    fn desplaza(m: Marco, local: [i16; 3]) -> Marco {
        Self::compone(
            m,
            Mat4::from_translation(
                f32::from(local[0]),
                f32::from(local[1]),
                f32::from(local[2]),
            ),
        )
    }

    /// Compone traslación y rotación en grados (`geo_layout.c:442`: `(deg << 15) / 180`, orden ZXY).
    fn traslada_y_rota_grados(m: Marco, trans: [i16; 3], grados: [i16; 3]) -> Marco {
        let a_s16 = |deg: i16| -> i16 { (((i32::from(deg)) << 15) / 180) as i16 };
        let t = Vec3f::new(
            f32::from(trans[0]),
            f32::from(trans[1]),
            f32::from(trans[2]),
        );
        let r = Vec3s::new(a_s16(grados[0]), a_s16(grados[1]), a_s16(grados[2]));
        Self::compone(m, Mat4::rotate_zxy_and_translate(t, r))
    }

    /// Equivalente a `geo_process_billboard` (`rendering_graph_node.c:446-454`): conserva la
    /// posición mundial acumulada en `m.matriz.0[3]`, pero reinicia la base lineal 3×3 a escala
    /// unitaria `1.0` de cara a la cámara (descartando `GEO_SCALE` ancestros, igual que `mtxf_billboard`).
    fn activa_billboard(mut m: Marco) -> Marco {
        m.matriz.0[0] = [1.0, 0.0, 0.0, 0.0];
        m.matriz.0[1] = [0.0, 1.0, 0.0, 0.0];
        m.matriz.0[2] = [0.0, 0.0, 1.0, 0.0];
        m.escala = 1.0;
        m.billboard = true;
        m
    }

    /// Aplica una escala 16.16 sobre la vigente (`geo_process_scale`).
    fn escala(m: Marco, fijo: i32) -> Marco {
        let factor = fijo as f32 / ESCALA_UNO;
        Marco {
            matriz: m.matriz.scale_vec3f(Vec3f::new(factor, factor, factor)),
            escala: m.escala * factor,
            billboard: m.billboard,
        }
    }

    /// Extrae la matriz de rotación unitaria 3×3 en punto fijo Q2.14 desde `m.matriz`.
    fn extrae_rot_q14(m: Marco) -> [[i16; 3]; 3] {
        if m.billboard || m.escala.abs() <= 1e-6 {
            return ModelPart::IDENTIDAD_ROT_Q14;
        }
        let inv_s = 1.0 / m.escala;
        let mut out = ModelPart::IDENTIDAD_ROT_Q14;
        for (fila_out, fila_m) in out.iter_mut().zip(m.matriz.0.iter().take(3)) {
            for (celda_out, &val) in fila_out.iter_mut().zip(fila_m.iter().take(3)) {
                let unit = (val * inv_s).clamp(-1.99, 1.99);
                *celda_out = (unit * f32::from(ModelPart::ROT_Q14_ONE)).round() as i16;
            }
        }
        out
    }

    /// Anota una pieza, si de verdad tiene display list.
    fn emite(
        piezas: &mut Vec<Pieza>,
        dl: &str,
        capa: &str,
        m: Marco,
        ramas: &[(String, u16)],
        ctx: &mut ContextoRecorrido<'_, '_>,
    ) {
        let dl = dl.trim();
        if dl.is_empty()
            || dl == "NULL"
            || dl == "0"
            || matches!(
                dl,
                "mario_cap_wings"
                    | "mario_cap_wings_transparent"
                    | "mario_metal_cap_wings"
                    | "mario_metal_cap_wings_transparent"
                    | "mario_right_hand_cap_wings"
            )
        {
            // En la referencia, `GEO_ASM(0, geo_mario_rotate_wing_cap_wings)` desactiva el nodo de
            // las alas salvo cuando Mario lleva activa `MARIO_WING_CAP`.
            return;
        }

        let sat =
            |v: f32| -> i16 { v.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16 };
        let offset = [
            sat(m.matriz.0[3][0]),
            sat(m.matriz.0[3][1]),
            sat(m.matriz.0[3][2]),
        ];

        let rama = ramas
            .iter()
            .find(|(_, n)| *n != 0)
            .or_else(|| ramas.last())
            .cloned();
        let en_rama_activa = rama.as_ref().is_none_or(|(_, n)| *n == 0);

        let luz_heredada = ctx.luz_rsp.clone();
        if en_rama_activa {
            if let Some(Some(nueva_luz)) = ctx.luces_finales.and_then(|mapa| mapa.get(dl)).cloned()
            {
                ctx.luz_rsp = Some(nueva_luz);
            }
        }

        piezas.push(Pieza {
            display_list: dl.to_string(),
            capa: capa.trim().to_string(),
            offset,
            escala: m.escala,
            rot_q14: Self::extrae_rot_q14(m),
            billboard: m.billboard,
            luz_heredada,
            rama,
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
        let mut nivel = 1_i32;
        for (i, c) in dentro.char_indices() {
            match c {
                '(' => nivel += 1,
                ')' => {
                    nivel -= 1;
                    if nivel == 0 {
                        return Some(&dentro[..i]);
                    }
                }
                _ => {}
            }
        }
        None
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
#define MODEL_LEVEL_GEOMETRY_16           0x16
#define MODEL_GOOMBA                      0x54
#define MODEL_CASTLE_GROUNDS_WARP_PIPE    MODEL_LEVEL_GEOMETRY_16 // warp_pipe_geo
";
        let ids = GeoCompiler::parse_model_ids(src);
        assert_eq!(ids.get("MODEL_MARIO"), Some(&1));
        assert_eq!(ids.get("MODEL_GOOMBA"), Some(&0x54));
        assert_eq!(ids.get("MODEL_CASTLE_GROUNDS_WARP_PIPE"), Some(&0x16));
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

    /// **Una rotación de 90° sobre Z levanta un hueso horizontal (+X) hacia la vertical (+Y),
    /// y `GEO_BILLBOARD` solo marca a su propio subárbol.**
    #[test]
    fn la_rotacion_de_huesos_levanta_la_cadena_y_el_billboard_es_local() {
        let src = "\
const GeoLayout bicho_geo[] = {
    GEO_ROTATION_NODE(0x00, 0, 0, 90),
    GEO_OPEN_NODE(),
        GEO_BILLBOARD(),
        GEO_OPEN_NODE(),
            GEO_DISPLAY_LIST(LAYER_ALPHA, esfera_cuerpo_dl),
        GEO_CLOSE_NODE(),
        GEO_TRANSLATE_NODE_WITH_DL(LAYER_OPAQUE, 100, 0, 0, cabeza_dl),
    GEO_CLOSE_NODE(),
    GEO_END(),
};
";
        let p = GeoCompiler::aplana("bicho_geo", &layouts(src));
        assert_eq!(p.len(), 2);
        assert!(p[0].billboard, "el cuerpo bajo GEO_BILLBOARD es billboard");
        assert!(!p[1].billboard, "la cabeza hermana NO hereda el billboard");
        assert!(
            p[1].offset[0].abs() <= 1 && (p[1].offset[1] - 100).abs() <= 1,
            "rotar +90° en Z mueve +100 X a +100 Y: {:?}",
            p[1].offset
        );
    }
}
