//! Resolución determinista de albedos RGB de SM64 sin ROM (`baserom.us.z64`).
//!
//! Combina tres fuentes presentes en el árbol C de la descompilación y en `rm64-assets`:
//! 1. Mapa `simbolo_textura -> ruta #include` escaneado de `actors/`, `bin/` y `levels/` (que
//!    expone nombres descriptivos como `mario_overalls_button`, `mario_mustache`, `mario_eyes`,
//!    `tree_left_side`, `coin_front`, `textures/grass/...`, `textures/snow/...`).
//! 2. Coincidencia geométrica exacta de vértices y centroides 3D contra la malla de colisión del
//!    área (`rm64_assets::collision::area_geometry`), cajas de agua (`WATER_BOXES`) y tipo de
//!    terreno del área (`rm64_assets::warps::AREA_TERRAIN`), separando en cada nivel la hierba,
//!    senderos de tierra (`SURFACE_NOISE_*`), puentes de madera (`SURFACE_NOT_SLIPPERY`), roca y
//!    acantilados (`SURFACE_SLIPPERY` / pendientes pronunciadas), rejas (`G_IM_FMT_IA` /
//!    `SURFACE_HANGABLE`), lava (`SURFACE_BURNING`), arena, nieve, hielo y agua.
//! 3. Modulación por la iluminación por vértice horneada en `Vtx.cn` o por los `Lights1` del RSP,
//!    conservando íntegro el sombreado tridimensional original de Nintendo.

use std::collections::HashMap;
use std::path::Path;

use crate::mesh_compiler::TexturaActiva;

/// Tipos de terreno de `include/surface_terrains.h:179-186`.
const TERRAIN_GRASS: u8 = 0;
const TERRAIN_STONE: u8 = 1;
const TERRAIN_SNOW: u8 = 2;
const TERRAIN_SAND: u8 = 3;
const TERRAIN_SPOOKY: u8 = 4;
const TERRAIN_WATER: u8 = 5;
const TERRAIN_SLIDE: u8 = 6;

/// Superficie clasificada en un punto de colisión de un área.
#[derive(Clone, Copy, Debug)]
struct MuestraColision {
    surface_type: u8,
    ny: f32,
}

type MuestraCentroide = ([i16; 3], MuestraColision);

/// Índice espacial y por vértice exacto de la colisión de un nivel.
#[derive(Default)]
struct ColisionNivel {
    terrain_type: u8,
    /// Coincidencia exacta por coordenada entera `[x, y, z]` del vértice.
    por_vertice: HashMap<[i16; 3], MuestraColision>,
    /// Rejilla gruesa `(x >> 9, z >> 9)` de centroides de triángulo para vértices subdivididos.
    celdas: HashMap<(i16, i16), Vec<MuestraCentroide>>,
}

impl ColisionNivel {
    fn construye(carpeta: &str, nivel_id: Option<u8>) -> Self {
        let terrain_type = nivel_id
            .and_then(|id| {
                rm64_assets::warps::AREA_TERRAIN
                    .iter()
                    .find(|(l, a, _)| *l == id && *a == 1)
                    .or_else(|| {
                        rm64_assets::warps::AREA_TERRAIN
                            .iter()
                            .find(|(l, _, _)| *l == id)
                    })
                    .map(|(_, _, t)| *t)
            })
            .unwrap_or(TERRAIN_GRASS);

        let mut out = Self {
            terrain_type,
            por_vertice: HashMap::new(),
            celdas: HashMap::new(),
        };

        for area in 1..=8_u8 {
            let Some(geom) = rm64_assets::collision::area_geometry(carpeta, area) else {
                continue;
            };
            for i in 0..geom.tri_count() {
                let Some((a, b, c, st)) = geom.tri_vertices(i) else {
                    continue;
                };
                // Ignoramos planos de muerte y muros invisibles de cámara para no teñir bordes.
                if matches!(st, 0x0A | 0x65 | 0x72 | 0x7B) {
                    continue;
                }
                let ny = normal_y(a, b, c);
                let muestra = MuestraColision {
                    surface_type: st,
                    ny,
                };

                for v in [a, b, c] {
                    out.por_vertice
                        .entry(v)
                        .and_modify(|prev| {
                            if prioridad_superficie(st) > prioridad_superficie(prev.surface_type) {
                                *prev = muestra;
                            }
                        })
                        .or_insert(muestra);
                }

                let cx = ((i32::from(a[0]) + i32::from(b[0]) + i32::from(c[0])) / 3) as i16;
                let cy = ((i32::from(a[1]) + i32::from(b[1]) + i32::from(c[1])) / 3) as i16;
                let cz = ((i32::from(a[2]) + i32::from(b[2]) + i32::from(c[2])) / 3) as i16;
                out.celdas
                    .entry((cx >> 9, cz >> 9))
                    .or_default()
                    .push(([cx, cy, cz], muestra));
            }
        }

        out
    }

    fn consulta(&self, tri: [[i16; 3]; 3]) -> Option<MuestraColision> {
        // 1. Si los vértices coinciden con la malla de colisión (caso mayoritario en SM64),
        //    elegimos la superficie más específica presente en el triángulo.
        let mut mejor: Option<MuestraColision> = None;
        for v in tri {
            if let Some(&m) = self.por_vertice.get(&v) {
                mejor = match mejor {
                    None => Some(m),
                    Some(prev)
                        if prioridad_superficie(m.surface_type)
                            > prioridad_superficie(prev.surface_type) =>
                    {
                        Some(m)
                    }
                    Some(prev) => Some(prev),
                };
            }
        }
        if mejor.is_some() {
            return mejor;
        }

        // 2. Respaldo por centroide cercano en la rejilla 512×512.
        let cx = ((i32::from(tri[0][0]) + i32::from(tri[1][0]) + i32::from(tri[2][0])) / 3) as i16;
        let cy = ((i32::from(tri[0][1]) + i32::from(tri[1][1]) + i32::from(tri[2][1])) / 3) as i16;
        let cz = ((i32::from(tri[0][2]) + i32::from(tri[1][2]) + i32::from(tri[2][2])) / 3) as i16;
        let gx = cx >> 9;
        let gz = cz >> 9;

        let mut mejor_dist = i64::MAX;
        for dx in -1..=1 {
            for dz in -1..=1 {
                let Some(lista) = self.celdas.get(&(gx + dx, gz + dz)) else {
                    continue;
                };
                for &(p, m) in lista {
                    let ddx = i64::from(p[0]) - i64::from(cx);
                    let ddy = i64::from(p[1]) - i64::from(cy);
                    let ddz = i64::from(p[2]) - i64::from(cz);
                    let d2 = ddx * ddx + ddy * ddy + ddz * ddz;
                    if d2 < mejor_dist && d2 <= 900 * 900 {
                        mejor_dist = d2;
                        mejor = Some(m);
                    }
                }
            }
        }
        mejor
    }
}

/// Prioriza superficies semánticas (camino, puente, lava, agua, arena) sobre `SURFACE_DEFAULT` (0).
fn prioridad_superficie(st: u8) -> u8 {
    match st {
        0x01 | 0x21..=0x27 | 0x2E => 5, // Lava, arenas movedizas, hielo
        0x15 | 0x37 | 0x05 => 4,        // Madera / puente / techo colgable
        0x29 | 0x2A | 0xFD => 3,        // Sendero de tierra / adoquín con sonido
        0x13 | 0x14 | 0x35 | 0x36 | 0x73..=0x75 => 2, // Pendiente / roca resbaladiza
        _ => 1,
    }
}

fn normal_y(a: [i16; 3], b: [i16; 3], c: [i16; 3]) -> f32 {
    let ux = f32::from(b[0]) - f32::from(a[0]);
    let uy = f32::from(b[1]) - f32::from(a[1]);
    let uz = f32::from(b[2]) - f32::from(a[2]);

    let vx = f32::from(c[0]) - f32::from(a[0]);
    let vy = f32::from(c[1]) - f32::from(a[1]);
    let vz = f32::from(c[2]) - f32::from(a[2]);

    let nx = uy * vz - uz * vy;
    let ny = uz * vx - ux * vz;
    let nz = ux * vy - uy * vx;
    let len = (nx * nx + ny * ny + nz * nz).sqrt();
    if len <= 1e-5 {
        1.0
    } else {
        ny / len
    }
}

/// Paleta global de materiales SM64 construida desde el árbol C y los datos de colisión.
pub struct MaterialPalette {
    /// De símbolo C de textura (`tree_seg3_texture_0302DE28`) a ruta `#include` en minúsculas.
    rutas_textura: HashMap<String, String>,
    /// Índices de colisión por carpeta de nivel (`"bob"`, `"castle_grounds"`, etc.).
    colisiones: HashMap<String, ColisionNivel>,
}

impl MaterialPalette {
    /// Construye la paleta escaneando `actors/`, `bin/` y `levels/` de `decomp`.
    #[must_use]
    pub fn from_decomp(decomp: &Path) -> Self {
        let mut rutas_textura = HashMap::new();
        for sub in ["actors", "bin", "levels"] {
            let dir = decomp.join(sub);
            if dir.exists() {
                escanea_texturas(&dir, &mut rutas_textura);
            }
        }

        let mut colisiones = HashMap::new();
        for v in 0..=39_u8 {
            let Some(id) = rm64_core::level::LevelId::from_u8(v) else {
                continue;
            };
            let Some(carpeta) = id.folder() else {
                continue;
            };
            colisiones
                .entry(carpeta.to_string())
                .or_insert_with(|| ColisionNivel::construye(carpeta, Some(v)));
        }

        Self {
            rutas_textura,
            colisiones,
        }
    }

    /// Devuelve la ruta `#include` en minúsculas asociada a un símbolo C de `Texture[]`.
    #[must_use]
    pub fn ruta_include(&self, simbolo: &str) -> Option<&str> {
        self.rutas_textura
            .get(simbolo)
            .or_else(|| self.rutas_textura.get(&simbolo.to_ascii_lowercase()))
            .map(String::as_str)
    }

    /// Resuelve el albedo RGB `[u8; 3]` de un triángulo texturado.
    #[must_use]
    pub fn albedo_triangulo(
        &self,
        tex: &TexturaActiva,
        carpeta_nivel: Option<&str>,
        area_hint: u8,
        tri: [[i16; 3]; 3],
    ) -> [u8; 3] {
        let sim_low = tex.simbolo.to_ascii_lowercase();
        let ruta_low = self
            .rutas_textura
            .get(&tex.simbolo)
            .map_or("", String::as_str);

        // 1. Coincidencia semántica directa por nombre de textura o ruta `#include` de actor/objeto.
        if let Some(rgb) = Self::albedo_por_nombre(&sim_low, ruta_low) {
            return rgb;
        }

        // 2. Geometría de nivel: consultar cajas de agua, formato IA (rejas) y superficie de colisión.
        let ny_geom = normal_y(tri[0], tri[1], tri[2]);
        if let Some(carpeta) = carpeta_nivel {
            let cx = (f32::from(tri[0][0]) + f32::from(tri[1][0]) + f32::from(tri[2][0])) / 3.0;
            let cy = (f32::from(tri[0][1]) + f32::from(tri[1][1]) + f32::from(tri[2][1])) / 3.0;
            let cz = (f32::from(tri[0][2]) + f32::from(tri[1][2]) + f32::from(tri[2][2])) / 3.0;

            let area = area_hint.max(1);
            let h_agua = rm64_assets::collision::find_water_level(carpeta, area, cx, cz);
            if h_agua > rm64_assets::collision::FLOOR_LOWER_LIMIT
                && (cy - h_agua).abs() <= 45.0
                && ny_geom.abs() > 0.75
            {
                return [0x3C, 0xA2, 0xF4];
            }

            if tex.formato == "IA" {
                return [0x58, 0x5E, 0x66];
            }

            if let Some(col) = self.colisiones.get(carpeta) {
                let muestra = col.consulta(tri).unwrap_or(MuestraColision {
                    surface_type: 0,
                    ny: ny_geom,
                });
                return Self::albedo_terreno(
                    carpeta,
                    col.terrain_type,
                    muestra.surface_type,
                    muestra.ny,
                    ruta_low,
                );
            }
        }

        // 3. Respaldo por banco de texturas (`textures/grass`, `snow`, `fire`, `spooky`, `water`…).
        Self::albedo_por_banco(&sim_low, ruta_low, &tex.formato, ny_geom)
    }

    fn albedo_por_nombre(sim: &str, ruta: &str) -> Option<[u8; 3]> {
        let tiene = |p: &str| sim.contains(p) || ruta.contains(p);

        // Texturas específicas de Mario (`actors/mario/model.inc.c`).
        if tiene("overalls_button") || tiene("yellow_button") {
            return Some([0xFF, 0xE4, 0x24]);
        }
        if tiene("mario_logo") || tiene("m_logo") {
            return Some([0xF4, 0xF4, 0xF4]);
        }
        if tiene("mustache") {
            return Some([0x2C, 0x12, 0x06]);
        }
        if tiene("sideburn") {
            return Some([0x6E, 0x26, 0x0A]);
        }
        if tiene("mario_eyes") || tiene("eyes_front") || tiene("eyes_center") {
            return Some([0x34, 0x84, 0xF8]);
        }
        if tiene("mario_wing") || tiene("wings_half") {
            return Some([0xFA, 0xFA, 0xFF]);
        }
        if tiene("mario_metal") {
            return Some([0x98, 0xA8, 0xBC]);
        }

        // Árboles y vegetación (`actors/tree/`).
        if tiene("snow_tree") {
            return Some([0x5E, 0x9E, 0x70]);
        }
        if tiene("palm_tree") || tiene("palm_leaf") {
            return Some([0x4C, 0xB2, 0x34]);
        }
        if tiene("actors/tree/") || sim.starts_with("tree_seg3_") {
            return Some([0x36, 0xA2, 0x2C]);
        }
        if tiene("flower") {
            return Some([0xFA, 0xDE, 0x42]);
        }
        if tiene("seaweed") || tiene("lily") {
            return Some([0x2E, 0x9C, 0x46]);
        }

        // Monedas, estrellas, cajas, llaves, carteles y puertas.
        if tiene("blue_coin") {
            return Some([0x3E, 0x78, 0xF8]);
        }
        if tiene("red_coin") {
            return Some([0xF8, 0x34, 0x28]);
        }
        if tiene("actors/coin/")
            || sim.starts_with("coin_seg3_")
            || tiene("actors/star/")
            || tiene("bowser_key")
            || tiene("power_star")
        {
            return Some([0xFF, 0xD8, 0x22]);
        }
        if tiene("exclamation_box")
            || tiene("breakable_box")
            || tiene("crazy_box")
            || tiene("wooden_signpost")
            || tiene("actors/door/")
            || tiene("stump")
            || tiene("poundable_pole")
            || tiene("koopa_flag")
        {
            return Some([0xBC, 0x7E, 0x40]);
        }
        if tiene("purple_switch") {
            return Some([0x96, 0x3E, 0xD8]);
        }
        if tiene("warp_pipe") {
            return Some([0x2A, 0xB8, 0x36]);
        }
        if tiene("bobomb_buddy")
            || sim.contains("0801fa60")
            || sim.contains("08020a60")
            || tiene("heart")
            || tiene("actors/peach/")
        {
            return Some([0xF6, 0x62, 0x9C]);
        }
        if tiene("chain_chomp")
            || tiene("metallic_ball")
            || tiene("bowling_ball")
            || tiene("cannon")
            || tiene("actors/amp/")
            || tiene("thwomp")
        {
            return Some([0x4C, 0x54, 0x62]);
        }
        if tiene("actors/bobomb/") || sim.starts_with("bobomb_seg8_") {
            return Some([0x1E, 0x22, 0x2E]);
        }
        if tiene("actors/goomba/") || sim.starts_with("goomba_seg8_") {
            return Some([0xB8, 0x6E, 0x30]);
        }

        // Texturas compartidas `generic_0900*` y `bob_seg7_texture_*` de Bob-omb Battlefield.
        match sim {
            "generic_09005800" | "generic_09009800" => return Some([0x46, 0xB8, 0x34]), // Pradera de hierba
            "generic_09001800" | "generic_09002000" => return Some([0xE4, 0xC4, 0x7A]), // Sendero de tierra
            "generic_09004800" | "generic_09005000" | "bob_seg7_texture_07001800" => {
                return Some([0xBE, 0x80, 0x42]); // Puentes de madera y estacas
            }
            "generic_09009000" => return Some([0x98, 0x7A, 0x56]), // Roca de la montaña de Bob-omb
            "generic_09006000" | "generic_09003800" | "generic_09003000" => {
                return Some([0x9C, 0x92, 0x82]); // Muros de mampostería y piedra
            }
            "generic_09008800" | "bob_seg7_texture_07000000" => {
                return Some([0xF8, 0xE0, 0x46]); // Flores sobre la hierba
            }
            "generic_0900b000" => return Some([0x4C, 0x52, 0x5C]), // Rejas metálicas (Chain Chomp)
            _ => {}
        }
        if tiene("koopa_shell") || tiene("actors/yoshi/") {
            return Some([0x32, 0xB8, 0x3A]);
        }
        if tiene("actors/koopa/") {
            return Some([0xF2, 0xC6, 0x2A]);
        }
        if tiene("actors/flame/") || tiene("blargg") {
            return Some([0xFF, 0x5A, 0x14]);
        }
        if tiene("actors/mist/")
            || tiene("actors/smoke/")
            || tiene("white_puff")
            || tiene("snowman")
            || tiene("chilly")
        {
            return Some([0xEE, 0xF4, 0xFC]);
        }
        if tiene("actors/bubble/")
            || tiene("water_ring")
            || tiene("water_splash")
            || tiene("water_wave")
        {
            return Some([0x48, 0xAC, 0xF8]);
        }
        if tiene("butterfly") || tiene("actors/bird/") {
            return Some([0xF6, 0xB8, 0x34]);
        }

        None
    }

    fn albedo_terreno(
        carpeta: &str,
        terrain: u8,
        surface_type: u8,
        ny: f32,
        ruta: &str,
    ) -> [u8; 3] {
        // Superficies universales independientes del mundo.
        match surface_type {
            // SURFACE_BURNING (lava)
            0x01 => return [0xF8, 0x4C, 0x12],
            // Arenas movedizas
            0x21..=0x27 => return [0xCE, 0x92, 0x3E],
            // Hielo
            0x2E => return [0x9C, 0xE2, 0xFF],
            // Reja / malla colgable
            0x05 => return [0x58, 0x5E, 0x66],
            // SURFACE_HARD_NOT_SLIPPERY (puentes duros, escalones interiores y alfombras; nota:
            // `SURFACE_NOT_SLIPPERY` 0x15 NO se fuerza a madera porque en niveles exteriores como
            // Bob-omb Battlefield se usa en 167 colinas de hierba para que Mario no resbale).
            0x37 => {
                return match carpeta {
                    "castle_inside" => [0xC8, 0x2E, 0x2E],
                    "castle_grounds" | "castle_courtyard" => [0xD4, 0xC0, 0x9A],
                    "ssl" => [0xD4, 0x9E, 0x52],
                    "ccm" | "sl" => [0xB4, 0x7A, 0x44],
                    _ => [0xBE, 0x80, 0x42],
                };
            }
            // SURFACE_NOISE_DEFAULT / NOISE_SLIPPERY (senderos de tierra y caminos en Bob/Castillo)
            0x29 | 0x2A | 0xFD => {
                return match terrain {
                    TERRAIN_SNOW => [0xD6, 0xE4, 0xF4],
                    TERRAIN_SAND => [0xE4, 0xB8, 0x5E],
                    _ => [0xE2, 0xC2, 0x7A],
                };
            }
            _ => {}
        }

        let es_pendiente_o_muro =
            matches!(surface_type, 0x13 | 0x14 | 0x35 | 0x36 | 0x73..=0x75) || ny < 0.52;

        if es_pendiente_o_muro {
            return match carpeta {
                "bob" => {
                    if ny.abs() < 0.14 {
                        [0x86, 0x7E, 0x72] // Muro vertical de mampostería / túnel
                    } else {
                        [0x98, 0x7A, 0x58] // Ladera rocosa marrón de la montaña de Bob-omb
                    }
                }
                "castle_grounds" => {
                    if ny > 0.25 {
                        [0xD8, 0x40, 0x38] // Tejados inclinados rojos del castillo
                    } else {
                        [0xE6, 0xDF, 0xD2] // Muros blancos de piedra del castillo
                    }
                }
                "castle_inside" | "castle_courtyard" => [0xDC, 0xD2, 0xC0],
                "wf" => [0xC6, 0xC0, 0xB4],
                "ccm" | "sl" => [0x98, 0xB2, 0xCC],
                "ssl" => [0xCE, 0x96, 0x4E],
                "lll" | "bitfs" => [0x54, 0x3E, 0x38],
                "bbh" => [0x62, 0x54, 0x50],
                "hmc" | "cotmc" => [0x72, 0x66, 0x5A],
                "jrb" | "ddd" | "sa" => [0x6A, 0x8A, 0x90],
                "ttm" | "thi" => [0x9A, 0x7E, 0x5E],
                "ttc" => [0xC8, 0x9E, 0x54],
                "rr" | "bits" | "wmotr" | "totwc" => [0xD8, 0xC4, 0xDC],
                _ => [0x94, 0x8A, 0x7E],
            };
        }

        // Suelo transitable (`ny >= 0.52`).
        match carpeta {
            "bob" | "castle_grounds" | "thi" => [0x4A, 0xB8, 0x34],
            "ttm" => {
                if ruta.contains("mountain") {
                    [0x9E, 0x82, 0x62]
                } else {
                    [0x4A, 0xB8, 0x34]
                }
            }
            "wf" => {
                if ruta.contains("grass") {
                    [0x54, 0xB6, 0x3C]
                } else {
                    [0xCC, 0xC6, 0xB8]
                }
            }
            "castle_inside" => [0xE6, 0xDF, 0xD0],
            "castle_courtyard" => [0x88, 0x9C, 0x7A],
            "ccm" | "sl" => [0xEE, 0xF5, 0xFF],
            "ssl" => [0xEC, 0xC8, 0x6A],
            "lll" | "bitfs" => [0x60, 0x4A, 0x42],
            "bbh" => [0x46, 0x5E, 0x48],
            "hmc" | "cotmc" => [0x7E, 0x72, 0x64],
            "jrb" | "ddd" | "sa" => [0x8C, 0xAC, 0xA0],
            "wdw" => [0xB8, 0xBC, 0xC8],
            "ttc" => [0xD8, 0xB0, 0x64],
            "rr" | "wmotr" | "totwc" => [0xE6, 0xC8, 0x98],
            "pss" => [0xBA, 0xB0, 0xD2],
            _ => match terrain {
                TERRAIN_GRASS => [0x4A, 0xB8, 0x34],
                TERRAIN_STONE => [0xC2, 0xBC, 0xB0],
                TERRAIN_SNOW => [0xEE, 0xF5, 0xFF],
                TERRAIN_SAND => [0xEC, 0xC8, 0x6A],
                TERRAIN_SPOOKY => [0x54, 0x58, 0x52],
                TERRAIN_WATER => [0x78, 0xA6, 0xAC],
                TERRAIN_SLIDE => [0xBA, 0xB0, 0xD2],
                _ => [0xB8, 0xB4, 0xAC],
            },
        }
    }

    fn albedo_por_banco(sim: &str, ruta: &str, formato: &str, ny: f32) -> [u8; 3] {
        if formato == "IA" {
            return [0x60, 0x64, 0x6C];
        }
        let tiene = |p: &str| sim.contains(p) || ruta.contains(p);
        if tiene("grass") {
            if ny < 0.5 {
                [0x9C, 0x82, 0x62]
            } else {
                [0x4A, 0xB8, 0x34]
            }
        } else if tiene("snow") {
            [0xEC, 0xF4, 0xFF]
        } else if tiene("fire") {
            [0x68, 0x48, 0x3E]
        } else if tiene("spooky") {
            [0x60, 0x54, 0x50]
        } else if tiene("water") {
            [0x3E, 0xA2, 0xF4]
        } else if tiene("mountain") || tiene("cave") {
            [0x96, 0x7C, 0x60]
        } else if tiene("inside") || tiene("outside") {
            [0xDC, 0xD4, 0xC4]
        } else if tiene("machine") {
            [0xC8, 0xA2, 0x5A]
        } else if tiene("sky") {
            [0x6C, 0xB8, 0xF8]
        } else {
            [0xC8, 0xC2, 0xB6]
        }
    }
}

/// Multiplica canal a canal un color RGB por un albedo `[u8; 3]`.
#[inline]
#[must_use]
pub fn modula_rgb(base: [u8; 3], albedo: [u8; 3]) -> [u8; 3] {
    [
        ((u16::from(base[0]) * u16::from(albedo[0]) + 127) / 255) as u8,
        ((u16::from(base[1]) * u16::from(albedo[1]) + 127) / 255) as u8,
        ((u16::from(base[2]) * u16::from(albedo[2]) + 127) / 255) as u8,
    ]
}

fn escanea_texturas(dir: &Path, fuera: &mut HashMap<String, String>) {
    let Ok(entradas) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entradas.flatten() {
        let p = entry.path();
        if p.is_dir() {
            escanea_texturas(&p, fuera);
            continue;
        }
        if p.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }
        let Ok(src) = std::fs::read_to_string(&p) else {
            continue;
        };
        if !src.contains("Texture ") && !src.contains(".inc.c\"") {
            continue;
        }
        let filtrado = crate::filtra_version_us(&src);
        extrae_declaraciones_textura(&filtrado, fuera);
    }
}

fn extrae_declaraciones_textura(src: &str, fuera: &mut HashMap<String, String>) {
    for needle in ["Texture ", "const u8 "] {
        for (pos, _) in src.match_indices(needle) {
            let resto = &src[pos + needle.len()..];
            let Some(corchete) = resto.find('[') else {
                continue;
            };
            let simbolo = resto[..corchete].trim();
            if simbolo.is_empty() || simbolo.contains(char::is_whitespace) {
                continue;
            }
            let Some(abre) = resto.find('{') else {
                continue;
            };
            let Some(cierra) = resto[abre..].find('}') else {
                continue;
            };
            let bloque = &resto[abre..abre + cierra];
            if let Some(inc) = bloque.find("#include") {
                let tras = &bloque[inc + "#include".len()..];
                if let Some(q1) = tras.find('"') {
                    let dentro = &tras[q1 + 1..];
                    if let Some(q2) = dentro.find('"') {
                        let ruta = dentro[..q2].to_ascii_lowercase();
                        if needle == "Texture "
                            || ruta.contains(".rgba16.")
                            || ruta.contains(".ia16.")
                            || ruta.contains(".ia8.")
                            || ruta.contains(".ia4.")
                            || ruta.contains(".ia1.")
                        {
                            fuera.insert(simbolo.to_string(), ruta);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrae_rutas_include_y_clasifica_botones_y_arboles() {
        let mut rutas = HashMap::new();
        extrae_declaraciones_textura(
            r#"
ALIGNED8 static const Texture mario_texture_yellow_button[] = {
#include "actors/mario/mario_overalls_button.rgba16.inc.c"
};
ALIGNED8 static const Texture tree_seg3_texture_0302DE28[] = {
#include "actors/tree/tree_left_side.rgba16.inc.c"
};
"#,
            &mut rutas,
        );
        let pal = MaterialPalette {
            rutas_textura: rutas,
            colisiones: HashMap::new(),
        };

        let boton = TexturaActiva {
            simbolo: "mario_texture_yellow_button".to_string(),
            formato: "RGBA".to_string(),
            bits: "16b".to_string(),
            ancho: 32,
            alto: 32,
            byte_offset: 0,
            flags: 0,
        };
        let c_boton = pal.albedo_triangulo(&boton, None, 1, [[0, 0, 0]; 3]);
        assert!(
            c_boton[0] > 200 && c_boton[1] > 200 && c_boton[2] < 80,
            "botón amarillo"
        );

        let arbol = TexturaActiva {
            simbolo: "tree_seg3_texture_0302DE28".to_string(),
            formato: "RGBA".to_string(),
            bits: "16b".to_string(),
            ancho: 32,
            alto: 64,
            byte_offset: 0,
            flags: 0,
        };
        let c_arbol = pal.albedo_triangulo(&arbol, None, 1, [[0, 0, 0]; 3]);
        assert!(
            c_arbol[1] > c_arbol[0] && c_arbol[1] > c_arbol[2],
            "árbol verde"
        );
    }
}
