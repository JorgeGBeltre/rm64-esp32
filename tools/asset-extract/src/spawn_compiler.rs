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

/// Un objeto declarado en el script de un nivel, en su colisión (`SPECIAL_OBJECT*`) o en sus
/// macros (`MACRO_OBJECT*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spawn {
    /// El `MODEL_*` con el que se dibuja.
    pub modelo: String,
    /// Dónde aparece.
    pub pos: [i16; 3],
    /// Su giro alrededor del eje vertical en grados (`OBJECT` / `MACRO_OBJECT`).
    ///
    /// Del `/*angle*/ rx, ry, rz` de la referencia se conserva **solo `ry`**: los otros dos son
    /// cero en la práctica totalidad de los objetos, y el motor no tiene dónde ponerlos.
    pub yaw: i16,
    /// Su giro vertical convertido al ángulo binario `s16` de N64 (`0x4000` = 90°, `-32768` = 180°).
    pub yaw_s16: i16,
    /// El nombre de su comportamiento, tal como lo escribe la referencia.
    pub comportamiento: String,
    /// Parámetro compacto de comportamiento (`BPARAM1`/`BPARAM2`, nodo de warp o estrellas).
    pub param: u8,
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
        let funciones = Self::bloques_de_script(src);
        let mut fuera = Vec::new();

        for (indice, cuerpo) in Self::bloques_de_area(src) {
            let mut objetos = Vec::new();

            for linea in cuerpo.lines() {
                let l = linea.trim();

                // Un objeto declarado dentro del propio bloque de área.
                if let Some(s) = Self::objeto(l) {
                    Self::emite_o_expande_spawn(s, &mut objetos);
                    continue;
                }

                // O una llamada a una función que los trae.
                if let Some(destino) = Self::entre_parentesis(l, "JUMP_LINK") {
                    if let Some(cuerpo) = funciones.get(destino.trim()) {
                        for s in cuerpo.lines().filter_map(|l| Self::objeto(l.trim())) {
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
                    comportamiento: "bhvTreasureChestBottom".to_string(),
                    param: orden,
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
                    comportamiento: "bhvTumblingBridgePlatform".to_string(),
                    param: bid,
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
            let rad = (f64::from(s.yaw) * std::f64::consts::PI) / 180.0;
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
                    comportamiento: "bhvFerrisWheelPlatform".to_string(),
                    param: tipo | ((i as u8) << 2),
                    actos: base.actos,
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
                    comportamiento: "bhvOpenableCageDoor".to_string(),
                    param: idx,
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
        let yaw_deg = num(p[5]);
        let bhv = p[8].to_string();
        let param = Self::parse_bhv_param(p[7], &bhv);

        Some(Spawn {
            modelo: p[0].to_string(),
            pos: [num(p[1]), num(p[2]), num(p[3])],
            yaw: yaw_deg,
            yaw_s16: Self::grados_a_s16(i32::from(yaw_deg)),
            comportamiento: bhv,
            param,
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
                if let Some(sp) = Self::special_object(limpia.trim()) {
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
                if let Some(sp) = Self::macro_object(limpia.trim()) {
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
    fn special_object(l: &str) -> Option<Spawn> {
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
        let (modelo, bhv, def_param) = Self::preset_especial(p[0])?;
        let num = |s: &str| Self::entero_literal(s).unwrap_or(0) as i16;
        let yaw_u8 = if tiene_yaw {
            p.get(4)
                .and_then(|s| Self::entero_literal(s))
                .unwrap_or(0)
                .rem_euclid(256) as u8
        } else {
            0
        };
        let param = if tiene_param {
            let p2 = p.get(5).and_then(|s| Self::entero_literal(s)).unwrap_or(0) as u8;
            if bhv == "bhvDoorWarp" {
                p2 & 0x3F
            } else {
                p2
            }
        } else {
            def_param
        };

        Some(Spawn {
            modelo: modelo.to_string(),
            pos: [num(p[1]), num(p[2]), num(p[3])],
            yaw: ((i32::from(yaw_u8) * 360) / 256) as i16,
            yaw_s16: (u16::from(yaw_u8) << 8) as i16,
            comportamiento: bhv.to_string(),
            param,
            actos: 0,
        })
    }

    /// Parsea una línea `MACRO_OBJECT*` para los presets cuyo bucle tiene cobertura 100 % en el motor.
    fn macro_object(l: &str) -> Option<Spawn> {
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
        let (modelo, bhv, def_param) = Self::preset_macro(p[0])?;
        let num = |s: &str| Self::entero_literal(s).unwrap_or(0) as i16;
        let yaw_deg = num(p[1]);
        let param = if def_param != 0 {
            def_param
        } else if tiene_param {
            p.get(5).map(|s| Self::parse_bhv_param(s, bhv)).unwrap_or(0)
        } else {
            0
        };

        Some(Spawn {
            modelo: modelo.to_string(),
            pos: [num(p[2]), num(p[3]), num(p[4])],
            yaw: yaw_deg,
            yaw_s16: Self::grados_a_s16(i32::from(yaw_deg)),
            comportamiento: bhv.to_string(),
            param,
            actos: 0,
        })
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

    /// Reduce expresiones `BPARAM1(a) | BPARAM2(b)` o literales `0x000A0000` al byte `param` que
    /// consume el motor. En `bhvDoorWarp` empaqueta `(key & 0x03) << 6 | (warp_node & 0x3F)`.
    #[must_use]
    pub fn parse_bhv_param(expr: &str, bhv: &str) -> u8 {
        let mut bp1: Option<u8> = None;
        let mut bp2: Option<u8> = None;

        for parte in expr.split('|') {
            let t = parte.trim();
            if let Some(inner) = Self::entre_parentesis(t, "BPARAM1") {
                bp1 = Self::valor_simbolo_o_num(inner).map(|v| v as u8);
            } else if let Some(inner) = Self::entre_parentesis(t, "BPARAM2") {
                bp2 = Self::valor_simbolo_o_num(inner).map(|v| v as u8);
            }
        }

        if bp1.is_none() && bp2.is_none() {
            if let Some(raw) = Self::valor_simbolo_o_num(expr.trim()) {
                let raw_u = raw as u32;
                if raw_u > 0xFF {
                    let b1 = ((raw_u >> 24) & 0xFF) as u8;
                    let b2 = ((raw_u >> 16) & 0xFF) as u8;
                    bp1 = (b1 != 0).then_some(b1);
                    bp2 = (b2 != 0).then_some(b2);
                } else {
                    bp2 = Some(raw_u as u8);
                }
            }
        }

        if bhv == "bhvDoorWarp" {
            let k = bp1.unwrap_or(0) & 0x03;
            let n = bp2.unwrap_or(0) & 0x3F;
            return (k << 6) | n;
        }
        if bhv == "bhvSlidingPlatform2" {
            let u16_param = (u16::from(bp1.unwrap_or(0)) << 8) | u16::from(bp2.unwrap_or(0));
            return (((u16_param & 0x0380) >> 7) as u8) | ((u16_param & 0x0040) as u8);
        }
        if bhv == "bhvActivatedBackAndForthPlatform" {
            return bp1.unwrap_or(0) & 0x03;
        }
        if matches!(
            bhv,
            "bhvStarDoor"
                | "bhvDoor"
                | "bhvStar"
                | "bhvStarSpawnCoordinates"
                | "bhvHiddenRedCoinStar"
        ) {
            return bp1.or(bp2).unwrap_or(0);
        }
        bp2.or(bp1).unwrap_or(0)
    }

    fn valor_simbolo_o_num(s: &str) -> Option<i32> {
        let t = s.trim();
        if let Some(hex) = t.strip_prefix("WARP_NODE_") {
            if hex == "DEATH" {
                return Some(0xF1);
            }
            return i32::from_str_radix(hex, 16).ok();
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
