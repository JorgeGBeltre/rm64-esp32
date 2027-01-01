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
use std::path::Path;

/// Catálogo completo de constantes `#define` (`include/object_constants.h`) y de los 366 presets
/// `sMacroObjectPresets` (`include/macro_presets.inc.c`) + `sSpecialObjectPresets`
/// (`include/special_presets.inc.c`) cargados directamente desde el árbol C de referencia (`MOT-02`, `HUD-05`).
#[derive(Clone, Debug, Default)]
pub struct SpawnCatalog {
    pub consts: HashMap<String, i32>,
    /// `macro_name -> (model_name, bhv_name, default_bparam2_u16)`
    pub macros: HashMap<String, (String, String, u16)>,
    /// `special_name -> (model_name, bhv_name, default_bparam2_u8)`
    pub specials: HashMap<String, (String, String, u8)>,
}

impl SpawnCatalog {
    /// Carga `object_constants.h`, `macro_presets.inc.c` y `special_presets.inc.c` de `decomp`.
    #[must_use]
    pub fn from_decomp(decomp: &Path) -> Self {
        let mut cat = Self::default();
        if let Ok(raw) = std::fs::read_to_string(decomp.join("include/object_constants.h")) {
            cat.parse_defines(&raw);
        }
        if let Ok(raw) = std::fs::read_to_string(decomp.join("include/special_presets.h")) {
            cat.parse_defines(&raw);
        }
        if let Ok(raw) = std::fs::read_to_string(decomp.join("include/macro_presets.inc.c")) {
            cat.parse_macro_presets(&raw);
        }
        if let Ok(raw) = std::fs::read_to_string(decomp.join("include/special_presets.inc.c")) {
            cat.parse_special_presets(&raw);
        }
        cat
    }

    fn parse_defines(&mut self, src: &str) {
        let mut pending: Vec<(String, String)> = Vec::new();
        for linea in src.lines() {
            let limpia = crate::sin_comentarios(linea);
            let t = limpia.trim();
            let Some(rest) = t.strip_prefix("#define ") else {
                continue;
            };
            let mut ws = rest.split_whitespace();
            let Some(name) = ws.next() else {
                continue;
            };
            if name.contains('(') {
                continue;
            }
            let expr: String = ws.collect::<Vec<_>>().join(" ");
            if expr.is_empty() {
                continue;
            }
            if let Some(v) = self.eval_const_expr(&expr) {
                self.consts.insert(name.to_string(), v);
            } else {
                pending.push((name.to_string(), expr));
            }
        }
        for _ in 0..8 {
            let mut progress = false;
            for (name, expr) in &pending {
                if !self.consts.contains_key(name) {
                    if let Some(v) = self.eval_const_expr(expr) {
                        self.consts.insert(name.clone(), v);
                        progress = true;
                    }
                }
            }
            if !progress {
                break;
            }
        }
    }

    pub(crate) fn strip_outer_parens(raw: &str) -> &str {
        let mut t = raw.trim();
        while t.starts_with('(') && t.ends_with(')') && t.len() >= 2 {
            let inner = &t[1..t.len() - 1];
            let mut depth = 0_i32;
            let mut balanced = true;
            for ch in inner.chars() {
                if ch == '(' {
                    depth += 1;
                } else if ch == ')' {
                    depth -= 1;
                    if depth < 0 {
                        balanced = false;
                        break;
                    }
                }
            }
            if balanced && depth == 0 {
                t = inner.trim();
            } else {
                break;
            }
        }
        t
    }

    pub(crate) fn split_top_level(s: &str, delim: char) -> Vec<&str> {
        let mut out = Vec::new();
        let mut depth = 0_i32;
        let mut start = 0_usize;
        for (idx, ch) in s.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => depth = (depth - 1).max(0),
                c if c == delim && depth == 0 => {
                    out.push(s[start..idx].trim());
                    start = idx + ch.len_utf8();
                }
                _ => {}
            }
        }
        out.push(s[start..].trim());
        out
    }

    pub(crate) fn eval_const_expr(&self, expr: &str) -> Option<i32> {
        let t = Self::strip_outer_parens(expr);
        if t.is_empty() {
            return None;
        }
        // Soporte para `|` a profundidad 0 tras pelar paréntesis exteriores (`DAT-03`).
        let or_parts = Self::split_top_level(t, '|');
        if or_parts.len() >= 2 {
            let mut acc = 0_i32;
            for part in or_parts {
                acc |= self.eval_const_expr(part)?;
            }
            return Some(acc);
        }
        // Soporte para `+` a profundidad 0 (p. ej. `KOOPA_THE_QUICK_BASE_INDEX + 0`, `DAT-03`).
        let add_parts = Self::split_top_level(t, '+');
        if add_parts.len() >= 2 && add_parts.iter().all(|p| !p.is_empty()) {
            let mut acc = 0_i32;
            for part in add_parts {
                acc = acc.wrapping_add(self.eval_const_expr(part)?);
            }
            return Some(acc);
        }
        self.eval_const_atom(t)
    }

    fn eval_const_atom(&self, raw: &str) -> Option<i32> {
        let t = Self::strip_outer_parens(raw);
        // Macros funcionales frecuentes en `macro_presets.inc.c`: `GOOMBA_TRIPLET_SPAWNER_BP_EXTRA_GOOMBAS(n)`.
        if let Some(arg) = t
            .strip_prefix("GOOMBA_TRIPLET_SPAWNER_BP_EXTRA_GOOMBAS(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let n = self.eval_const_expr(arg)?;
            return Some((n << 2) & 0xFC);
        }
        if let Some((lhs, rhs)) = t.split_once("<<") {
            let a = self.eval_const_expr(lhs)?;
            let b = self.eval_const_expr(rhs)?;
            return Some(a.wrapping_shl(b as u32));
        }
        if let Some(&v) = self.consts.get(t) {
            return Some(v);
        }
        SpawnCompiler::valor_simbolo_o_num_base(t)
    }

    fn parse_macro_presets(&mut self, src: &str) {
        // Formato de `include/macro_presets.inc.c`:
        // `/* macro_sign_on_wall */ { bhvSignOnWall, MODEL_NONE, 0 },`
        for linea in src.lines() {
            let Some(c_ini) = linea.find("/*") else {
                continue;
            };
            let after_c = &linea[c_ini + 2..];
            let Some(c_fin) = after_c.find("*/") else {
                continue;
            };
            let preset_name = after_c[..c_fin].trim();
            if !preset_name.starts_with("macro_") {
                continue;
            }
            let rest = crate::sin_comentarios(&after_c[c_fin + 2..]);
            let Some(b_ini) = rest.find('{') else {
                continue;
            };
            let after_b = &rest[b_ini + 1..];
            let Some(b_fin) = after_b.find('}') else {
                continue;
            };
            let fields: Vec<&str> = after_b[..b_fin].split(',').map(str::trim).collect();
            if fields.len() < 3 {
                continue;
            }
            let bhv = fields[0].to_string();
            let model = fields[1].to_string();
            let param = self.eval_const_expr(fields[2]).unwrap_or_else(|| {
                panic!(
                    "macro_presets.inc.c: constante de parámetro sin resolver en `{preset_name}`: `{}`",
                    fields[2]
                )
            }) as u16;
            self.macros
                .insert(preset_name.to_string(), (model, bhv, param));
        }
    }

    fn parse_special_presets(&mut self, src: &str) {
        // Formato de `include/special_presets.inc.c`:
        // `{ special_castle_door_warp, SPTYPE_YAW_AND_PARAM, 0x00, MODEL_CASTLE_CASTLE_DOOR, bhvDoorWarp },`
        let clean = crate::sin_comentarios(src);
        for linea in clean.lines() {
            let t = linea.trim();
            let Some(b_ini) = t.find('{') else {
                continue;
            };
            let after_b = &t[b_ini + 1..];
            let Some(b_fin) = after_b.find('}') else {
                continue;
            };
            let fields: Vec<&str> = after_b[..b_fin].split(',').map(str::trim).collect();
            if fields.len() < 5 || !fields[0].starts_with("special_") || fields[4] == "NULL" {
                continue;
            }
            let def_param = self.eval_const_expr(fields[2]).unwrap_or_else(|| {
                panic!(
                    "special_presets.inc.c: constante de parámetro sin resolver en `{}`: `{}`",
                    fields[0], fields[2]
                )
            }) as u8;
            self.specials.insert(
                fields[0].to_string(),
                (fields[3].to_string(), fields[4].to_string(), def_param),
            );
        }
    }
}

/// Un objeto declarado en el script de un nivel, en su colisión (`SPECIAL_OBJECT*`) o en sus
/// macros (`MACRO_OBJECT*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawn {
    /// El `MODEL_*` con el que se dibuja.
    pub modelo: String,
    /// Dónde aparece.
    pub pos: [i16; 3],
    /// Su giro alrededor del eje vertical en grados (`OBJECT` / `MACRO_OBJECT`).
    pub yaw: i16,
    /// Su giro vertical convertido al ángulo binario `s16` de N64 (`0x4000` = 90°, `-32768` = 180°).
    pub yaw_s16: i16,
    /// Su cabeceo inicial convertido a `s16` (`rx` en `OBJECT(...)`, `MOT-06`).
    pub pitch_s16: i16,
    /// Su alabeo inicial convertido a `s16` (`rz` en `OBJECT(...)`, `MOT-06`).
    pub roll_s16: i16,
    /// El nombre de su comportamiento, tal como lo escribe la referencia.
    pub comportamiento: String,
    /// Parámetro compacto de comportamiento (`BPARAM2` o empaquetado legado).
    pub param: u8,
    /// Palabra completa `oBehParams` de 32 bits (`BPARAM1 << 24 | BPARAM2 << 16 | BPARAM3 << 8 | BPARAM4`).
    pub bhv_params: u32,
    /// En qué actos aparece. Cero significa «en todos».
    pub actos: u8,
}

/// Vínculos `TERRAIN` y `MACRO_OBJECTS` declarados por un bloque `AREA(idx, ...)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaLinks {
    pub area: u8,
    pub terrain: Option<String>,
    pub macro_objs: Option<String>,
}

/// Compilador de spawns de nivel.
pub struct SpawnCompiler;

impl SpawnCompiler {
    /// Los objetos de un script de nivel, agrupados por área.
    #[must_use]
    pub fn parse_content(src: &str) -> Vec<(u8, Vec<Spawn>)> {
        Self::parse_content_with_catalog(src, None)
    }

    /// Igual que [`SpawnCompiler::parse_content`], resolviendo constantes de [`SpawnCatalog`].
    #[must_use]
    pub fn parse_content_with_catalog(
        src: &str,
        cat: Option<&SpawnCatalog>,
    ) -> Vec<(u8, Vec<Spawn>)> {
        let funciones = Self::bloques_de_script(src);
        let mut fuera = Vec::new();

        for (indice, cuerpo) in Self::bloques_de_area(src) {
            let mut objetos = Vec::new();

            for linea in cuerpo.lines() {
                let l = linea.trim();

                // Un objeto declarado dentro del propio bloque de área.
                if let Some(s) = Self::objeto_con_cat(l, cat) {
                    Self::emite_o_expande_spawn(s, &mut objetos);
                    continue;
                }

                // O una llamada a una función que los trae.
                if let Some(destino) = Self::entre_parentesis(l, "JUMP_LINK") {
                    if let Some(cuerpo) = funciones.get(destino.trim()) {
                        for s in cuerpo
                            .lines()
                            .filter_map(|l| Self::objeto_con_cat(l.trim(), cat))
                        {
                            Self::emite_o_expande_spawn(s, &mut objetos);
                        }
                    }
                }
            }

            if !objetos.is_empty() {
                fuera.push((indice, objetos));
            }
        }

        fuera
    }

    /// Expande controladores que instancian en `init` o `act_1` plataformas o cofres hijos:
    /// - los 4 cofres submarinos (`treasure_chest.inc.c:112-186`);
    /// - los 9 tramos de puente desplomable (`tumbling_bridge.inc.c:66-100`);
    /// - las 4 plataformas de noria (`ferris_wheel.inc.c:29-46`);
    /// - las 2 hojas de verja abrible (`grill_door.inc.c:28-45`).
    fn emite_o_expande_spawn(s: Spawn, out: &mut Vec<Spawn>) {
        let cofres: Option<[([i16; 3], i16, u8); 4]> = match s.comportamiento.as_str() {
            "bhvTreasureChestsJRB" => Some([
                ([-1700, -2812, -1150], 0x7FFF, 1),
                ([-1150, -2812, -1550], 0x7FFF, 2),
                ([-2400, -2812, -1800], 0x7FFF, 3),
                ([-1800, -2812, -2100], 0x7FFF, 4),
            ]),
            "bhvTreasureChestsShip" => Some([
                ([400, -350, -2700], 0, 1),
                ([650, -350, -940], -0x6001, 2),
                ([-550, -350, -770], 0x5FFF, 3),
                ([100, -350, -1700], 0, 4),
            ]),
            "bhvTreasureChestsDDD" | "bhvTreasureChests" => Some([
                ([-4500, -5119, 1300], -0x6001, 1),
                ([-1800, -5119, 1050], 0x1FFF, 2),
                ([-4500, -5119, -1100], 9102, 3),
                ([-2400, -4607, 125], 16019, 4),
            ]),
            _ => None,
        };
        if let Some(lista) = cofres {
            for (pos, yaw_s16, orden) in lista {
                let yaw_deg = ((i32::from(yaw_s16) * 360) / 0x10000) as i16;
                out.push(Spawn {
                    modelo: "MODEL_TREASURE_CHEST_BASE".to_string(),
                    pos,
                    yaw: yaw_deg,
                    yaw_s16,
                    pitch_s16: 0,
                    roll_s16: 0,
                    comportamiento: "bhvTreasureChestBottom".to_string(),
                    param: orden,
                    bhv_params: u32::from(orden) << 16,
                    actos: s.actos,
                });
            }
            return;
        }

        let puente_id = match s.comportamiento.as_str() {
            "bhvWfTumblingBridge" => Some(0_u8),
            "bhvBBHTumblingBridge" | "bhvBbhTumblingBridge" => Some(1_u8),
            "bhvLLLTumblingBridge" | "bhvLllTumblingBridge" => Some(2_u8),
            "bhvTumblingBridge" => Some(s.param & 0x03),
            _ => None,
        };
        if let Some(bid) = puente_id {
            let (start_off, width, eje_x, modelo) = match bid {
                0 => (-512_i32, 128_i32, false, "MODEL_WF_TUMBLING_BRIDGE_PART"),
                1 => (-412_i32, 103_i32, false, "MODEL_BBH_TUMBLING_PLATFORM_PART"),
                2 => (-512_i32, 128_i32, false, "MODEL_LLL_FALLING_PLATFORM"),
                _ => (
                    -512_i32,
                    128_i32,
                    true,
                    "MODEL_BITFS_TUMBLING_PLATFORM_PART",
                ),
            };
            let es_lll = s.comportamiento == "bhvLLLTumblingBridge" || bid == 2;
            let mut rel_y = 0_i32;
            let init_y = if es_lll { 450_i32 } else { 0_i32 };
            let rad = (f64::from(s.yaw) * std::f64::consts::PI) / 180.0;
            let (sy, cy) = (rad.sin(), rad.cos());
            for i in 0..9_i32 {
                let d = start_off + width * i;
                let (lx, lz) = if eje_x {
                    (f64::from(d), 0.0)
                } else {
                    (0.0, f64::from(d))
                };
                if es_lll && i % 3 == 0 {
                    rel_y -= 150;
                }
                let wx = i32::from(s.pos[0]) + (lx * cy + lz * sy).round() as i32;
                let wy = i32::from(s.pos[1]) + rel_y + init_y;
                let wz = i32::from(s.pos[2]) + (-lx * sy + lz * cy).round() as i32;
                out.push(Spawn {
                    modelo: modelo.to_string(),
                    pos: [
                        wx.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        wy.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        wz.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    ],
                    yaw: s.yaw,
                    yaw_s16: s.yaw_s16,
                    pitch_s16: s.pitch_s16,
                    roll_s16: s.roll_s16,
                    comportamiento: "bhvTumblingBridgePlatform".to_string(),
                    param: bid,
                    bhv_params: u32::from(bid) << 16,
                    actos: s.actos,
                });
            }
            return;
        }

        if s.comportamiento == "bhvFerrisWheelAxle" {
            let tipo = s.param & 0x01;
            let plat_model = if tipo == 0 {
                "MODEL_BITS_BLUE_PLATFORM"
            } else {
                "MODEL_BITDW_BLUE_PLATFORM"
            };
            // `data/behavior_data.c:5403` + `ferris_wheel.inc.c:59-67`: el eje suma `+0x4000`
            // (`+90°`) a `oMoveAngleYaw` sin girar `oFaceAngleYaw`.
            let rad = ((f64::from(s.yaw) + 90.0) * std::f64::consts::PI) / 180.0;
            let (sy, cy) = (rad.sin(), rad.cos());
            let base = s.clone();
            out.push(s);
            for (i, (off_xz, off_y)) in [(400.0, 0.0), (0.0, 400.0), (-400.0, 0.0), (0.0, -400.0)]
                .into_iter()
                .enumerate()
            {
                let wx = f64::from(base.pos[0]) + off_xz * sy + 300.0 * cy;
                let wy = f64::from(base.pos[1]) + off_y;
                let wz = f64::from(base.pos[2]) + off_xz * cy + 300.0 * sy;
                out.push(Spawn {
                    modelo: plat_model.to_string(),
                    pos: [wx.round() as i16, wy.round() as i16, wz.round() as i16],
                    yaw: base.yaw,
                    yaw_s16: base.yaw_s16,
                    pitch_s16: base.pitch_s16,
                    roll_s16: base.roll_s16,
                    comportamiento: "bhvFerrisWheelPlatform".to_string(),
                    param: tipo | ((i as u8) << 2),
                    bhv_params: u32::from(tipo | ((i as u8) << 2)) << 16,
                    actos: base.actos,
                });
            }
            return;
        }

        if s.comportamiento == "bhvTowerPlatformGroup" {
            // `tower_platform.inc.c:89-108`: 8 plataformas alrededor de la torre de Whomp (`WF` #2).
            for i in 0..8_i32 {
                let yaw_deg = (i * 45) as i16;
                let yaw_s16 = (i as i16).wrapping_mul(0x2000);
                let rad = (f64::from(yaw_deg) * std::f64::consts::PI) / 180.0;
                let wx = i32::from(s.pos[0]) + (704.0 * rad.sin()).round() as i32;
                // `bhvTowerPlatformGroup` empieza con `ADD_FLOAT(oPosY, 300)`.
                let wy = i32::from(s.pos[1]) + 300 + 100 * i;
                let wz = i32::from(s.pos[2]) + (704.0 * rad.cos()).round() as i32;
                let (modelo, bhv) = if i == 7 {
                    (
                        "MODEL_WF_TOWER_SQUARE_PLATORM_ELEVATOR",
                        "bhvWFElevatorTowerPlatform",
                    )
                } else if i % 2 == 1 {
                    ("MODEL_WF_TOWER_SQUARE_PLATORM", "bhvWFSlidingTowerPlatform")
                } else {
                    ("MODEL_WF_TOWER_SQUARE_PLATORM", "bhvWFSolidTowerPlatform")
                };
                out.push(Spawn {
                    modelo: modelo.to_string(),
                    pos: [
                        wx.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        wy.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                        wz.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16,
                    ],
                    yaw: yaw_deg,
                    yaw_s16,
                    pitch_s16: 0,
                    roll_s16: 0,
                    comportamiento: bhv.to_string(),
                    param: i as u8,
                    bhv_params: (i as u32) << 16,
                    actos: s.actos,
                });
            }
            return;
        }

        if s.comportamiento == "bhvDonutPlatformSpawner" {
            // `donut_platform.inc.c:3-18`: 31 bloques rosquilla que caen y renacen en `Rainbow Ride`.
            const DONUTS: [[u16; 3]; 31] = [
                [0x0B4C, 0xF7D7, 0x19A4],
                [0xF794, 0x08A3, 0xFFA9],
                [0x069C, 0x09D8, 0xFFE0],
                [0x05CF, 0x09D8, 0xFFE0],
                [0x0502, 0x09D8, 0xFFE0],
                [0x054C, 0xF7D7, 0x19A4],
                [0x0A7F, 0xF7D7, 0x19A4],
                [0x09B2, 0xF7D7, 0x19A4],
                [0x06E6, 0xF7D7, 0x19A4],
                [0x0619, 0xF7D7, 0x19A4],
                [0xEFB5, 0xF7D7, 0x19A4],
                [0x00E6, 0xF7D7, 0x19A4],
                [0x0019, 0xF7D7, 0x19A4],
                [0xFF4D, 0xF7D7, 0x19A4],
                [0xF081, 0xF7D7, 0x19A4],
                [0xE34F, 0xF671, 0x197A],
                [0xEEE8, 0xF7D7, 0x19A4],
                [0xE74F, 0xF7D7, 0x197A],
                [0xE683, 0xF7D7, 0x197A],
                [0xE5B6, 0xF7D7, 0x197A],
                [0xEE83, 0xF4A4, 0x19A4],
                [0xE41C, 0xF671, 0x197A],
                [0xE4E9, 0xF671, 0x197A],
                [0xECE9, 0xF4A4, 0x19A4],
                [0xEDB6, 0xF4A4, 0x19A4],
                [0xFC3F, 0x0A66, 0xFF45],
                [0x00EF, 0x04CD, 0xFF53],
                [0x0022, 0x04CD, 0xFF53],
                [0xFF57, 0x04CD, 0xFF53],
                [0xFB73, 0x0A66, 0xFF45],
                [0xFD0C, 0x0A66, 0xFF45],
            ];
            for (i, &[ux, uy, uz]) in DONUTS.iter().enumerate() {
                out.push(Spawn {
                    modelo: "MODEL_RR_DONUT_PLATFORM".to_string(),
                    pos: [ux as i16, uy as i16, uz as i16],
                    yaw: 0,
                    yaw_s16: 0,
                    pitch_s16: 0,
                    roll_s16: 0,
                    comportamiento: "bhvDonutPlatform".to_string(),
                    param: i as u8,
                    bhv_params: (i as u32) << 16,
                    actos: s.actos,
                });
            }
            return;
        }

        if s.comportamiento == "bhvOpenableGrill" {
            let idx = s.param & 0x01;
            let (half_w, modelo) = if idx == 0 {
                (320.0, "MODEL_BOB_BARS_GRILLS")
            } else {
                (410.0, "MODEL_HMC_RED_GRILLS")
            };
            let rad = (f64::from(s.yaw) * std::f64::consts::PI) / 180.0;
            let (sy, cy) = (rad.sin(), rad.cos());
            for (signo, extra_yaw, extra_s16) in [(1.0, 180_i16, -0x8000_i16), (-1.0, 0_i16, 0_i16)]
            {
                let lx = signo * half_w;
                let wx = f64::from(s.pos[0]) + lx * cy;
                let wz = f64::from(s.pos[2]) - lx * sy;
                out.push(Spawn {
                    modelo: modelo.to_string(),
                    pos: [wx.round() as i16, s.pos[1], wz.round() as i16],
                    yaw: (s.yaw + extra_yaw).rem_euclid(360),
                    yaw_s16: s.yaw_s16.wrapping_add(extra_s16),
                    pitch_s16: s.pitch_s16,
                    roll_s16: s.roll_s16,
                    comportamiento: "bhvOpenableCageDoor".to_string(),
                    param: idx,
                    bhv_params: u32::from(idx) << 16,
                    actos: s.actos,
                });
            }
            return;
        }

        out.push(s);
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
        Self::objeto_con_cat(linea, None)
    }

    fn objeto_con_cat(linea: &str, cat: Option<&SpawnCatalog>) -> Option<Spawn> {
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
        let pitch_deg = num(p[4]);
        let yaw_deg = num(p[5]);
        let roll_deg = num(p[6]);
        let bhv = p[8].to_string();
        let bhv_params = Self::parse_bhv_params_u32(p[7], cat);
        let param = Self::compact_param_from_u32(bhv_params, &bhv);

        Some(Spawn {
            modelo: p[0].to_string(),
            pos: [num(p[1]), num(p[2]), num(p[3])],
            yaw: yaw_deg,
            yaw_s16: Self::grados_a_s16(i32::from(yaw_deg)),
            pitch_s16: Self::grados_a_s16(i32::from(pitch_deg)),
            roll_s16: Self::grados_a_s16(i32::from(roll_deg)),
            comportamiento: bhv,
            param,
            bhv_params,
            actos: if con_actos {
                p.get(9).map_or(0, |s| Self::parse_actos(s))
            } else {
                0
            },
        })
    }

    /// Parsea máscaras simbólicas o numéricas de actos (`ACT_1..ACT_6`, `ALL_ACTS`, `ACT_2 | ACT_3`).
    fn parse_actos(raw: &str) -> u8 {
        let mut mask = 0_u8;
        for tok in raw.split('|') {
            let t = tok.trim().trim_matches(|c| c == '(' || c == ')');
            match t {
                "" => {}
                "ALL_ACTS" | "ALL_ACTS_MACRO" => return 0,
                "ACT_1" => mask |= 1 << 0,
                "ACT_2" => mask |= 1 << 1,
                "ACT_3" => mask |= 1 << 2,
                "ACT_4" => mask |= 1 << 3,
                "ACT_5" => mask |= 1 << 4,
                "ACT_6" => mask |= 1 << 5,
                _ => {
                    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                        if let Ok(v) = u8::from_str_radix(hex, 16) {
                            mask |= v;
                        }
                    } else if let Ok(v) = t.parse::<u8>() {
                        mask |= v;
                    }
                }
            }
        }
        if mask == 0x1F || mask == 0x3F {
            0
        } else {
            mask
        }
    }

    /// Convierte grados sexagesimales al ángulo binario `s16` de N64 (`ANGLE_TO_S16` en `level_commands.h`).
    #[must_use]
    pub fn grados_a_s16(deg: i32) -> i16 {
        (((deg * 0x10000) / 360) & 0xFFFF) as u16 as i16
    }

    /// Extrae los símbolos `TERRAIN(...)` y `MACRO_OBJECTS(...)` asociados a cada `AREA(idx, ...)`.
    #[must_use]
    pub fn parse_area_links(src: &str) -> Vec<AreaLinks> {
        let mut fuera = Vec::new();
        for (area, cuerpo) in Self::bloques_de_area(src) {
            let mut terrain = None;
            let mut macro_objs = None;
            for linea in cuerpo.lines() {
                let limpia = crate::sin_comentarios(linea);
                let l = limpia.trim();
                if let Some(arg) = Self::entre_parentesis(l, "TERRAIN") {
                    let s = arg.trim();
                    if !s.is_empty() {
                        terrain = Some(s.to_string());
                    }
                } else if let Some(arg) = Self::entre_parentesis(l, "MACRO_OBJECTS") {
                    let s = arg.trim();
                    if !s.is_empty() {
                        macro_objs = Some(s.to_string());
                    }
                }
            }
            if terrain.is_some() || macro_objs.is_some() {
                fuera.push(AreaLinks {
                    area,
                    terrain,
                    macro_objs,
                });
            }
        }
        fuera
    }

    /// Extrae los `SPECIAL_OBJECT*` de los arrays `const Collision <simbolo>[]` de un fichero.
    #[must_use]
    pub fn parse_special_arrays(src: &str) -> HashMap<String, Vec<Spawn>> {
        Self::parse_special_arrays_with_catalog(src, None)
    }

    /// Igual que [`SpawnCompiler::parse_special_arrays`], usando [`SpawnCatalog`].
    #[must_use]
    pub fn parse_special_arrays_with_catalog(
        src: &str,
        cat: Option<&SpawnCatalog>,
    ) -> HashMap<String, Vec<Spawn>> {
        let mut fuera = HashMap::new();
        for (inicio, _) in src.match_indices("Collision ") {
            let resto = &src[inicio..];
            let (Some(nombre), Some(cuerpo)) = (
                crate::mesh_compiler::MeshCompiler::nombre_de_array(resto, "Collision "),
                crate::mesh_compiler::MeshCompiler::cuerpo_del_array(resto),
            ) else {
                continue;
            };
            let mut lista = Vec::new();
            for linea in cuerpo.lines() {
                let limpia = crate::sin_comentarios(linea);
                if let Some(sp) = Self::special_object(limpia.trim(), cat) {
                    lista.push(sp);
                }
            }
            if !lista.is_empty() {
                fuera.insert(nombre, lista);
            }
        }
        fuera
    }

    /// Extrae los `MACRO_OBJECT*` soportados de los arrays `const MacroObject <simbolo>[]`.
    #[must_use]
    pub fn parse_macro_arrays(src: &str) -> HashMap<String, Vec<Spawn>> {
        Self::parse_macro_arrays_with_catalog(src, None)
    }

    /// Igual que [`SpawnCompiler::parse_macro_arrays`], usando los 366 presets de [`SpawnCatalog`].
    #[must_use]
    pub fn parse_macro_arrays_with_catalog(
        src: &str,
        cat: Option<&SpawnCatalog>,
    ) -> HashMap<String, Vec<Spawn>> {
        let mut fuera = HashMap::new();
        for (inicio, _) in src.match_indices("MacroObject ") {
            let resto = &src[inicio..];
            let (Some(nombre), Some(cuerpo)) = (
                crate::mesh_compiler::MeshCompiler::nombre_de_array(resto, "MacroObject "),
                crate::mesh_compiler::MeshCompiler::cuerpo_del_array(resto),
            ) else {
                continue;
            };
            let mut lista = Vec::new();
            for linea in cuerpo.lines() {
                let limpia = crate::sin_comentarios(linea);
                if let Some(sp) = Self::macro_object(limpia.trim(), cat) {
                    lista.push(sp);
                }
            }
            if !lista.is_empty() {
                fuera.insert(nombre, lista);
            }
        }
        fuera
    }

    /// Parsea una línea `SPECIAL_OBJECT*` resolviendo su preset de `special_presets.inc.c`.
    fn special_object(l: &str, cat: Option<&SpawnCatalog>) -> Option<Spawn> {
        let (args, tiene_yaw, tiene_param) =
            if let Some(a) = Self::entre_parentesis(l, "SPECIAL_OBJECT_WITH_YAW_AND_PARAM") {
                (a, true, true)
            } else if let Some(a) = Self::entre_parentesis(l, "SPECIAL_OBJECT_WITH_YAW") {
                (a, true, false)
            } else {
                let a = Self::entre_parentesis(l, "SPECIAL_OBJECT")?;
                (a, false, false)
            };

        let p: Vec<&str> = args.split(',').map(str::trim).collect();
        if p.len() < 4 {
            return None;
        }
        if matches!(p[0], "special_null_start" | "special_null_end") {
            return None;
        }
        let (modelo, bhv, def_param): (String, String, u8) =
            if let Some((m, b, dp)) = Self::preset_especial(p[0]) {
                (m.to_string(), b.to_string(), dp)
            } else if let Some((m, b, dp)) = cat.and_then(|c| c.specials.get(p[0])) {
                (m.clone(), b.clone(), *dp)
            } else {
                if cat.is_some() {
                    panic!("preset SPECIAL_OBJECT desconocido: `{}`", p[0]);
                }
                return None;
            };
        let num = |s: &str| Self::entero_literal(s).unwrap_or(0) as i16;
        let yaw_u8 = if tiene_yaw {
            p.get(4)
                .and_then(|s| Self::entero_literal(s))
                .unwrap_or(0)
                .rem_euclid(256) as u8
        } else {
            0
        };
        let raw_p2 = if tiene_param {
            p.get(5)
                .and_then(|s| Self::valor_simbolo_o_num(s, cat))
                .unwrap_or(0) as u8
        } else {
            def_param
        };
        let bhv_params = if bhv == "bhvStarDoor" || (bhv == "bhvDoor" && def_param > 0) {
            u32::from(raw_p2) << 24
        } else {
            u32::from(raw_p2) << 16
        };
        let param = if bhv == "bhvDoorWarp" {
            raw_p2 & 0x3F
        } else {
            raw_p2
        };

        // Ajuste exacto de cuartos de vuelta `convert_rotation` (`macro_special_objects.c:35-52`).
        let rot_raw = u16::from(yaw_u8) << 8;
        let yaw_s16 = match rot_raw {
            0x3F00 => 0x4000,
            0x7F00 => 0x8000_u16 as i16,
            0xBF00 => 0xC000_u16 as i16,
            0xFF00 => 0,
            other => other as i16,
        };

        Some(Spawn {
            modelo,
            pos: [num(p[1]), num(p[2]), num(p[3])],
            yaw: ((i32::from(yaw_u8) * 360) / 256) as i16,
            yaw_s16,
            pitch_s16: 0,
            roll_s16: 0,
            comportamiento: bhv,
            param,
            bhv_params,
            actos: 0,
        })
    }

    /// Parsea una línea `MACRO_OBJECT*` contra `sMacroObjectPresets` (`macro_special_objects.c:236-267`).
    fn macro_object(l: &str, cat: Option<&SpawnCatalog>) -> Option<Spawn> {
        let (args, tiene_param) =
            if let Some(a) = Self::entre_parentesis(l, "MACRO_OBJECT_WITH_BHV_PARAM") {
                (a, true)
            } else {
                let a = Self::entre_parentesis(l, "MACRO_OBJECT")?;
                (a, false)
            };

        let p: Vec<&str> = args.split(',').map(str::trim).collect();
        if p.len() < 5 {
            return None;
        }
        let (modelo, bhv, preset_param): (String, String, u16) =
            if let Some((m, b, dp)) = cat.and_then(|c| c.macros.get(p[0])) {
                (m.clone(), b.clone(), *dp)
            } else if let Some((m, b, dp)) = Self::preset_macro(p[0]) {
                (m.to_string(), b.to_string(), u16::from(dp))
            } else {
                if cat.is_some() {
                    panic!("preset MACRO_OBJECT desconocido: `{}`", p[0]);
                }
                return None;
            };
        let num = |s: &str| Self::entero_literal(s).unwrap_or(0) as i16;
        let yaw_deg = num(p[1]);
        // `spawn_macro_abs_yrot_param1` (`macro_special_objects.c:180-198`):
        // si el macro trae parámetro extra != 0 va en `(extra << 16) + (preset_param & 0xFF00)` (o `preset_param << 16` cuando `extra == 0`).
        let extra_raw = if tiene_param {
            p.get(5)
                .map(|s| Self::parse_macro_extra_param(s, cat))
                .unwrap_or(0)
        } else {
            0
        };
        let combined_bparam12: u16 = if tiene_param && extra_raw != 0 {
            (preset_param & 0xFF00) | (u16::from(extra_raw) & 0x00FF)
        } else if (preset_param & 0xFF00) != 0 {
            preset_param
        } else {
            preset_param & 0x00FF
        };
        // En `spawn_macro_abs_yrot_2params`: `oBehParams = ((params & 0x00FF) << 16) + (params & 0xFF00)`
        // salvo cuando el macro codifica `BPARAM1` explícito (p. ej. `DIALOG_*`). En `SM64`, `DIALOG_ID`
        // de `macro_wooden_signpost` y `macro_sign_on_wall` se lee de `oBehParams2ndByte` (`BPARAM2`)!
        let bhv_params = (u32::from(combined_bparam12 & 0x00FF) << 16)
            | (u32::from(combined_bparam12 & 0xFF00) << 16);
        let param = (combined_bparam12 & 0x00FF) as u8;

        let ry_7bit = ((((i32::from(yaw_deg) * 0x10) / 45) & 0x7F) << 1) as u16;
        let rot_raw = ry_7bit << 8;
        let yaw_s16 = match rot_raw {
            0x3F00 => 0x4000,
            0x7F00 => 0x8000_u16 as i16,
            0xBF00 => 0xC000_u16 as i16,
            0xFF00 => 0,
            other => other as i16,
        };

        Some(Spawn {
            modelo,
            pos: [num(p[2]), num(p[3]), num(p[4])],
            yaw: yaw_deg,
            yaw_s16,
            pitch_s16: 0,
            roll_s16: 0,
            comportamiento: bhv,
            param,
            bhv_params,
            actos: 0,
        })
    }

    fn parse_macro_extra_param(expr: &str, cat: Option<&SpawnCatalog>) -> u8 {
        let t = SpawnCatalog::strip_outer_parens(expr);
        if t.is_empty() {
            return 0;
        }
        if let Some(inner) =
            Self::entre_parentesis(t, "BPARAM2").or_else(|| Self::entre_parentesis(t, "BPARAM1"))
        {
            return Self::valor_simbolo_o_num(inner, cat).unwrap_or_else(|| {
                if cat.is_some() {
                    panic!("parámetro extra de macro sin resolver: `{expr}`");
                }
                0
            }) as u8;
        }
        Self::valor_simbolo_o_num(t, cat).unwrap_or_else(|| {
            if cat.is_some() {
                panic!("parámetro extra de macro sin resolver: `{expr}`");
            }
            0
        }) as u8
    }

    /// Tabla verificada de `sSpecialObjectPresets` (`include/special_presets.inc.c`) cuyos scripts
    /// tienen cobertura completa en `ejecutores.rs` o `ObjectState::Door` (cero deuda de bucle).
    fn preset_especial(nombre: &str) -> Option<(&'static str, &'static str, u8)> {
        Some(match nombre {
            "special_yellow_coin" | "special_yellow_coin_2" => {
                ("MODEL_YELLOW_COIN", "bhvYellowCoin", 0)
            }
            "special_bowser" => ("MODEL_BOWSER", "bhvBowser", 0),
            "special_mine" => ("MODEL_WATER_MINE", "bhvBowserBomb", 0),
            "special_moving_blue_coin" => ("MODEL_BLUE_COIN", "bhvMovingBlueCoin", 0),
            "special_big_bully" => ("MODEL_BULLY_BOSS", "bhvBigBully", 0),
            "special_butterfly" => ("MODEL_BUTTERFLY", "bhvButterfly", 0),
            "special_wf_rotating_wooden_platform" => (
                "MODEL_WF_ROTATING_WOODEN_PLATFORM",
                "bhvWFRotatingWoodenPlatform",
                0,
            ),
            "special_level_geo_03" => ("MODEL_LEVEL_GEOMETRY_03", "bhvStaticObject", 0),
            "special_level_geo_04" => ("MODEL_LEVEL_GEOMETRY_04", "bhvStaticObject", 0),
            "special_level_geo_05" => ("MODEL_LEVEL_GEOMETRY_05", "bhvStaticObject", 0),
            "special_level_geo_06" => ("MODEL_LEVEL_GEOMETRY_06", "bhvStaticObject", 0),
            "special_level_geo_07" => ("MODEL_LEVEL_GEOMETRY_07", "bhvStaticObject", 0),
            "special_level_geo_08" => ("MODEL_LEVEL_GEOMETRY_08", "bhvStaticObject", 0),
            "special_level_geo_09" => ("MODEL_LEVEL_GEOMETRY_09", "bhvStaticObject", 0),
            "special_level_geo_0A" => ("MODEL_LEVEL_GEOMETRY_0A", "bhvStaticObject", 0),
            "special_level_geo_0B" => ("MODEL_LEVEL_GEOMETRY_0B", "bhvStaticObject", 0),
            "special_level_geo_0C" => ("MODEL_LEVEL_GEOMETRY_0C", "bhvStaticObject", 0),
            "special_level_geo_0D" => ("MODEL_LEVEL_GEOMETRY_0D", "bhvStaticObject", 0),
            "special_level_geo_0E" => ("MODEL_LEVEL_GEOMETRY_0E", "bhvStaticObject", 0),
            "special_level_geo_0F" => ("MODEL_LEVEL_GEOMETRY_0F", "bhvStaticObject", 0),
            "special_level_geo_10" => ("MODEL_LEVEL_GEOMETRY_10", "bhvStaticObject", 0),
            "special_level_geo_11" => ("MODEL_LEVEL_GEOMETRY_11", "bhvStaticObject", 0),
            "special_level_geo_12" => ("MODEL_LEVEL_GEOMETRY_12", "bhvStaticObject", 0),
            "special_level_geo_13" => ("MODEL_LEVEL_GEOMETRY_13", "bhvStaticObject", 0),
            "special_level_geo_14" => ("MODEL_LEVEL_GEOMETRY_14", "bhvStaticObject", 0),
            "special_level_geo_15" => ("MODEL_LEVEL_GEOMETRY_15", "bhvStaticObject", 0),
            "special_level_geo_16" => ("MODEL_LEVEL_GEOMETRY_16", "bhvStaticObject", 0),
            "special_bubble_tree" => ("MODEL_BOB_BUBBLY_TREE", "bhvTree", 0),
            "special_spiky_tree" => ("MODEL_COURTYARD_SPIKY_TREE", "bhvTree", 0),
            "special_snow_tree" => ("MODEL_CCM_SNOW_TREE", "bhvTree", 0),
            "special_unknown_tree" => ("MODEL_UNKNOWN_TREE_1A", "bhvTree", 0),
            "special_palm_tree" => ("MODEL_SSL_PALM_TREE", "bhvTree", 0),
            "special_castle_door" => ("MODEL_CASTLE_CASTLE_DOOR_UNUSED", "bhvDoor", 0),
            "special_wooden_door" | "special_haunted_door" => {
                ("MODEL_CASTLE_WOODEN_DOOR_UNUSED", "bhvDoor", 0)
            }
            "special_metal_door" => ("MODEL_HMC_METAL_DOOR", "bhvDoor", 0),
            "special_hmc_door" => ("MODEL_HMC_HAZY_MAZE_DOOR", "bhvDoor", 0),
            "special_0stars_door" => ("MODEL_CASTLE_DOOR_0_STARS", "bhvDoor", 0),
            "special_1star_door" => ("MODEL_CASTLE_DOOR_1_STAR", "bhvDoor", 1),
            "special_3star_door" => ("MODEL_CASTLE_DOOR_3_STARS", "bhvDoor", 3),
            "special_key_door" => ("MODEL_CASTLE_KEY_DOOR", "bhvDoor", 0),
            "special_castle_door_warp" => ("MODEL_CASTLE_CASTLE_DOOR", "bhvDoorWarp", 0),
            "special_wooden_door_warp" => ("MODEL_CASTLE_WOODEN_DOOR", "bhvDoorWarp", 0),
            "special_unknown1_door_warp" => ("MODEL_UNKNOWN_DOOR_28", "bhvDoorWarp", 0),
            "special_metal_door_warp" => ("MODEL_CASTLE_METAL_DOOR", "bhvDoorWarp", 0),
            "special_unknown2_door_warp" => ("MODEL_UNKNOWN_DOOR_2A", "bhvDoorWarp", 0),
            "special_unknown3_door_warp" => ("MODEL_UNKNOWN_DOOR_2B", "bhvDoorWarp", 0),
            _ => return None,
        })
    }

    /// Tabla verificada de `sMacroObjectPresets` (`include/macro_presets.inc.c`) con cobertura 100 %.
    fn preset_macro(nombre: &str) -> Option<(&'static str, &'static str, u8)> {
        Some(match nombre {
            "macro_yellow_coin_1" => ("MODEL_YELLOW_COIN", "bhvYellowCoin", 0),
            "macro_yellow_coin_2" => ("MODEL_YELLOW_COIN", "bhvOneCoin", 0),
            "macro_moving_blue_coin" | "macro_sliding_blue_coin" => {
                ("MODEL_BLUE_COIN", "bhvMovingBlueCoin", 0)
            }
            "macro_red_coin" => ("MODEL_RED_COIN", "bhvRedCoin", 0),
            "macro_coin_line_horizontal" => ("MODEL_NONE", "bhvCoinFormation", 0),
            "macro_coin_ring_horizontal" => ("MODEL_NONE", "bhvCoinFormation", 2),
            "macro_coin_arrow" => ("MODEL_NONE", "bhvCoinFormation", 4),
            "macro_coin_line_horizontal_flying" => ("MODEL_NONE", "bhvCoinFormation", 0x10),
            "macro_coin_line_vertical_flying" => ("MODEL_NONE", "bhvCoinFormation", 0x11),
            "macro_coin_ring_horizontal_flying" => ("MODEL_NONE", "bhvCoinFormation", 0x12),
            "macro_coin_ring_vertical_flying" => ("MODEL_NONE", "bhvCoinFormation", 0x13),
            "macro_hidden_star_trigger" => ("MODEL_NONE", "bhvHiddenStarTrigger", 0),
            "macro_wooden_signpost" => ("MODEL_WOODEN_SIGNPOST", "bhvMessagePanel", 0),
            "macro_cannon_closed" => ("MODEL_DL_CANNON_LID", "bhvCannonClosed", 0),
            "macro_cannon_open" => ("MODEL_CANNON_BASE", "bhvCannon", 0),
            "macro_water_bomb_cannon_1" | "macro_water_bomb_cannon_2" => {
                ("MODEL_CANNON_BASE", "bhvWaterBombCannon", 0)
            }
            "macro_bobomb_buddy_opens_cannon_1" | "macro_bobomb_buddy_opens_cannon_2" => {
                ("MODEL_BOBOMB_BUDDY", "bhvBobombBuddyOpensCannon", 0)
            }
            "macro_butterfly" | "macro_butterfly_triplet" | "macro_butterfly_triplet_no_bombs" => {
                ("MODEL_BUTTERFLY", "bhvButterfly", 0)
            }
            "macro_huge_goomba" => ("MODEL_GOOMBA", "bhvGoomba", 1),
            "macro_tiny_goomba" => ("MODEL_GOOMBA", "bhvGoomba", 2),
            "macro_goomba" => ("MODEL_GOOMBA", "bhvGoomba", 0),
            "macro_goomba_triplet_spawner" => ("MODEL_NONE", "bhvGoombaTripletSpawner", 0),
            "macro_chuckya" => ("MODEL_CHUCKYA", "bhvChuckya", 0),
            "macro_homing_amp" => ("MODEL_AMP", "bhvHomingAmp", 0),
            "macro_circling_amp" => ("MODEL_AMP", "bhvCirclingAmp", 0),
            "macro_snufit" => ("MODEL_SNUFIT", "bhvSnufit", 0),
            "macro_recovery_heart" => ("MODEL_HEART", "bhvRecoveryHeart", 0),
            "macro_1up_sliding" => ("MODEL_1UP", "bhv1UpSliding", 0),
            "macro_1up" | "macro_hidden_1up" => ("MODEL_1UP", "bhv1Up", 0),
            "macro_blue_coin_switch" => ("MODEL_BLUE_COIN_SWITCH", "bhvBlueCoinSwitch", 0),
            "macro_hidden_blue_coin" => ("MODEL_BLUE_COIN", "bhvHiddenBlueCoin", 0),
            "macro_wing_cap_switch" => ("MODEL_CAP_SWITCH", "bhvCapSwitch", 0),
            "macro_metal_cap_switch" => ("MODEL_CAP_SWITCH", "bhvCapSwitch", 1),
            "macro_vanish_cap_switch" => ("MODEL_CAP_SWITCH", "bhvCapSwitch", 2),
            "macro_box_wing_cap" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 0),
            "macro_box_metal_cap" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 1),
            "macro_box_vanish_cap" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 2),
            "macro_box_koopa_shell" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 3),
            "macro_box_one_coin" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 4),
            "macro_box_three_coins" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 5),
            "macro_box_ten_coins" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 6),
            "macro_box_1up" | "macro_box_1up_running_away" => {
                ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 7)
            }
            "macro_box_star_act_1" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 8),
            "macro_box_star_act_2" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 10),
            "macro_box_star_act_3" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 11),
            "macro_box_star_act_4" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 12),
            "macro_box_star_act_5" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 13),
            "macro_box_star_act_6" => ("MODEL_EXCLAMATION_BOX", "bhvExclamationBox", 14),
            "macro_breakable_box_no_coins" | "macro_breakable_box_giant" => {
                ("MODEL_BREAKABLE_BOX", "bhvBreakableBox", 0)
            }
            "macro_breakable_box_three_coins" => ("MODEL_BREAKABLE_BOX", "bhvBreakableBox", 3),
            "macro_pushable_metal_box" => ("MODEL_METAL_BOX", "bhvPushableMetalBox", 0),
            "macro_breakable_box_small" => ("MODEL_BREAKABLE_BOX_SMALL", "bhvBreakableBoxSmall", 0),
            "macro_floor_switch_hidden_objects" => {
                ("MODEL_PURPLE_SWITCH", "bhvFloorSwitchHiddenObjects", 0)
            }
            "macro_hidden_breakable_box" => ("MODEL_BREAKABLE_BOX", "bhvHiddenObject", 0),
            "macro_koopa_shell_underwater" => ("MODEL_KOOPA_SHELL", "bhvKoopaShellUnderwater", 0),
            "macro_heave_ho" => ("MODEL_HEAVE_HO", "bhvHeaveHo", 0),
            "macro_fire_spitter" => ("MODEL_BOWLING_BALL", "bhvFireSpitter", 0),
            "macro_fire_fly_guy" | "macro_fly_guy" => ("MODEL_FLYGUY", "bhvFlyGuy", 0),
            "macro_small_bully" => ("MODEL_BULLY", "bhvSmallBully", 0),
            "macro_big_bully" => ("MODEL_BULLY_BOSS", "bhvBigBully", 0),
            "macro_flamethrower" => ("MODEL_NONE", "bhvFlamethrower", 4),
            "macro_wooden_post_1" | "macro_wooden_post_2" => {
                ("MODEL_WOODEN_POST", "bhvWoodenPost", 0)
            }
            "macro_bobomb" => ("MODEL_BLACK_BOBOMB", "bhvBobomb", 0),
            "macro_bobomb_stationary" => ("MODEL_BLACK_BOBOMB", "bhvBobomb", 1),
            "macro_spindrift" => ("MODEL_SPINDRIFT", "bhvSpindrift", 0),
            "macro_mr_blizzard_1" | "macro_mr_blizzard_2" => {
                ("MODEL_MR_BLIZZARD", "bhvMrBlizzard", 0)
            }
            "macro_haunted_chair_2" => ("MODEL_HAUNTED_CHAIR", "bhvHauntedChair", 0),
            "macro_skeeter" => ("MODEL_SKEETER", "bhvSkeeter", 0),
            "macro_clam_shell" => ("MODEL_CLAM_SHELL", "bhvClamShell", 0),
            "macro_whomp" => ("MODEL_WHOMP", "bhvSmallWhomp", 0),
            "macro_chain_chomp" => ("MODEL_CHAIN_CHOMP", "bhvChainChomp", 0),
            "macro_koopa" => ("MODEL_KOOPA_WITH_SHELL", "bhvKoopa", 1),
            "macro_koopa_tiny" => ("MODEL_KOOPA_WITH_SHELL", "bhvKoopa", 0),
            "macro_fire_piranha_plant_1" => ("MODEL_PIRANHA_PLANT", "bhvFirePiranhaPlant", 0),
            "macro_swoop_1" | "macro_swoop_2" => ("MODEL_SWOOP", "bhvSwoop", 0),
            "macro_scuttlebug" => ("MODEL_SCUTTLEBUG", "bhvScuttlebug", 0),
            "macro_ttc_rotating_cube" => ("MODEL_TTC_ROTATING_CUBE", "bhvTTCRotatingSolid", 0),
            "macro_ttc_rotating_prism" => ("MODEL_TTC_ROTATING_PRISM", "bhvTTCRotatingSolid", 1),
            "macro_ttc_pendulum" => ("MODEL_TTC_PENDULUM", "bhvTTCPendulum", 0),
            "macro_ttc_large_treadmill_1" | "macro_ttc_large_treadmill_2" => {
                ("MODEL_TTC_LARGE_TREADMILL", "bhvTTCTreadmill", 0)
            }
            "macro_ttc_small_treadmill_1" | "macro_ttc_small_treadmill_2" => {
                ("MODEL_TTC_SMALL_TREADMILL", "bhvTTCTreadmill", 1)
            }
            "macro_ttc_push_block" => ("MODEL_TTC_PUSH_BLOCK", "bhvTTCMovingBar", 0),
            "macro_ttc_rotating_hexagon" => ("MODEL_TTC_ROTATING_HEXAGON", "bhvTTCCog", 0),
            "macro_ttc_rotating_triangle" => ("MODEL_TTC_ROTATING_TRIANGLE", "bhvTTCCog", 2),
            "macro_ttc_pit_block_1" => ("MODEL_TTC_PIT_BLOCK", "bhvTTCPitBlock", 0),
            "macro_ttc_elevator_platform" => ("MODEL_TTC_ELEVATOR_PLATFORM", "bhvTTCElevator", 0),
            "macro_ttc_clock_hand" => ("MODEL_TTC_CLOCK_HAND", "bhvTTC2DRotator", 0),
            "macro_ttc_spinner" => ("MODEL_TTC_SPINNER", "bhvTTCSpinner", 0),
            "macro_ttc_small_gear" => ("MODEL_TTC_SMALL_GEAR", "bhvTTC2DRotator", 1),
            "macro_ttc_large_gear" => ("MODEL_TTC_LARGE_GEAR", "bhvTTC2DRotator", 1),
            _ => return None,
        })
    }

    /// Evalúa la palabra completa de 32 bits `oBehParams` (`BPARAM1 << 24 | BPARAM2 << 16 | BPARAM3 << 8 | BPARAM4`).
    #[must_use]
    pub fn parse_bhv_params_u32(expr: &str, cat: Option<&SpawnCatalog>) -> u32 {
        let mut word = 0_u32;
        let mut matched_macro = false;
        let clean = SpawnCatalog::strip_outer_parens(expr);
        if clean.is_empty() {
            return 0;
        }
        let resolve_bparam = |inner: &str| -> u32 {
            let val = Self::valor_simbolo_o_num(inner, cat).unwrap_or_else(|| {
                if cat.is_some() {
                    panic!("BPARAM sin resolver en script de nivel: `{inner}` (expr `{expr}`)");
                }
                0
            });
            (val as u32) & 0xFF
        };
        for parte in SpawnCatalog::split_top_level(clean, '|') {
            let t = SpawnCatalog::strip_outer_parens(parte);
            if t.is_empty() {
                continue;
            }
            if let Some(inner) = Self::entre_parentesis(t, "BPARAM1") {
                word |= resolve_bparam(inner) << 24;
                matched_macro = true;
            } else if let Some(inner) = Self::entre_parentesis(t, "BPARAM2") {
                word |= resolve_bparam(inner) << 16;
                matched_macro = true;
            } else if let Some(inner) = Self::entre_parentesis(t, "BPARAM3") {
                word |= resolve_bparam(inner) << 8;
                matched_macro = true;
            } else if let Some(inner) = Self::entre_parentesis(t, "BPARAM4") {
                word |= resolve_bparam(inner);
                matched_macro = true;
            } else if let Some(v) = Self::valor_simbolo_o_num(t, cat) {
                let vu = v as u32;
                if vu > 0xFFFF {
                    word |= vu;
                    matched_macro = true;
                } else if !matched_macro {
                    // Un literal pequeño sin `BPARAM*` en `OBJECT(..., 0x000A0000, ...)` vs `0`:
                    word |= (vu & 0xFFFF) << 16;
                }
            } else if cat.is_some() {
                panic!("oBehParams sin resolver en script de nivel: `{t}` (expr `{expr}`)");
            }
        }
        word
    }

    fn compact_param_from_u32(bhv_params: u32, bhv: &str) -> u8 {
        let bp1 = ((bhv_params >> 24) & 0xFF) as u8;
        let bp2 = ((bhv_params >> 16) & 0xFF) as u8;
        if bhv == "bhvDoorWarp" {
            return ((bp1 & 0x03) << 6) | (bp2 & 0x3F);
        }
        if bhv == "bhvSlidingPlatform2" {
            let u16_param = (u16::from(bp1) << 8) | u16::from(bp2);
            return (((u16_param & 0x0380) >> 7) as u8) | ((u16_param & 0x0040) as u8);
        }
        if bhv == "bhvActivatedBackAndForthPlatform" {
            return bp1 & 0x03;
        }
        if matches!(
            bhv,
            "bhvStarDoor"
                | "bhvDoor"
                | "bhvStar"
                | "bhvStarSpawnCoordinates"
                | "bhvHiddenRedCoinStar"
                | "bhvHiddenStar"
                | "bhvBowserCourseRedCoinStar"
        ) {
            return if bp1 != 0 { bp1 } else { bp2 };
        }
        if bp2 != 0 {
            bp2
        } else {
            bp1
        }
    }

    /// Reduce expresiones `BPARAM1(a) | BPARAM2(b)` o literales `0x000A0000` al byte `param` que
    /// consume el motor. En `bhvDoorWarp` empaqueta `(key & 0x03) << 6 | (warp_node & 0x3F)`.
    #[must_use]
    pub fn parse_bhv_param(expr: &str, bhv: &str) -> u8 {
        let word = Self::parse_bhv_params_u32(expr, None);
        Self::compact_param_from_u32(word, bhv)
    }

    fn valor_simbolo_o_num(s: &str, cat: Option<&SpawnCatalog>) -> Option<i32> {
        let t = s.trim();
        if let Some(c) = cat {
            if let Some(v) = c.eval_const_expr(t) {
                return Some(v);
            }
        }
        Self::valor_simbolo_o_num_base(t)
    }

    pub(crate) fn valor_simbolo_o_num_base(s: &str) -> Option<i32> {
        let t = s.trim();
        if let Some(hex) = t.strip_prefix("WARP_NODE_") {
            return match hex {
                "SUCCESS" => Some(0xF0),
                "DEATH" => Some(0xF1),
                "TOTWC" => Some(0xF2),
                "WARP_FLOOR" => Some(0xF3),
                _ => i32::from_str_radix(hex, 16).ok(),
            };
        }
        if let Some(dec) = t.strip_prefix("DIALOG_") {
            return dec.parse::<i32>().ok();
        }
        match t {
            "ROTATING_PLATFORM_BP_WF"
            | "TUMBLING_BRIDGE_BP_WF"
            | "OPENABLE_GRILL_BP_BOB"
            | "HIDDEN_OBJECT_BP_BREAKABLE_BOX"
            | "ACTIVATED_BF_PLAT_TYPE_BITS_ARROW_PLAT"
            | "TTC_ROTATING_SOLID_BP_CUBE"
            | "BOWSER_BP_BITDW"
            | "RACING_PENGUIN_BP_THIN"
            | "WHOMP_BP_SMALL"
            | "UKIKI_BP_CAGE"
            | "STAR_INDEX_ACT_1" => return Some(0),
            "ROTATING_PLATFORM_BP_WDW"
            | "TUMBLING_BRIDGE_BP_BBH"
            | "OPENABLE_GRILL_BP_HMC"
            | "HIDDEN_OBJECT_BP_WDW_PLATFORM"
            | "ACTIVATED_BF_PLAT_TYPE_BITFS_MESH_PLAT"
            | "TTC_ROTATING_SOLID_BP_TRIANGULAR_PRISM"
            | "BOWSER_BP_BITFS"
            | "RACING_PENGUIN_BP_FAT"
            | "WHOMP_BP_KING"
            | "UKIKI_BP_CAP"
            | "AMP_BP_ROT_RADIUS_300"
            | "STAR_INDEX_ACT_2" => return Some(1),
            "TUMBLING_BRIDGE_BP_LLL"
            | "ACTIVATED_BF_PLAT_TYPE_BITFS_ELEVATOR"
            | "BOWSER_BP_BITS"
            | "AMP_BP_ROT_RADIUS_400"
            | "STAR_INDEX_ACT_3" => return Some(2),
            "TUMBLING_BRIDGE_BP_BITFS" | "AMP_BP_ROT_RADIUS_0" | "STAR_INDEX_ACT_4" => {
                return Some(3)
            }
            "STAR_INDEX_ACT_5" => return Some(4),
            "STAR_INDEX_ACT_6" => return Some(5),
            _ => {}
        }
        Self::entero_literal(t)
    }

    fn entero_literal(s: &str) -> Option<i32> {
        let t = s.trim();
        if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            i32::from_str_radix(hex, 16).ok()
        } else {
            t.parse::<i32>().ok()
        }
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
