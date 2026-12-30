//! Extracción de modelos 3D de `levels/intro` y `levels/menu`, mosaicos RGB565 de portada
//! (`"SUPER MARIO 64"` / `"GAME OVER"`), pantalla final `levels/ending/cake.png` (`240×160`) y las
//! 7 demos oficiales de modo atracción (`assets/demos/*.bin`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rm64_assets::{
    intro_models, menu_models, DemoDescriptor, DemoInputRecord, ModelPart, ENDING_CAKE_HEIGHT,
    ENDING_CAKE_PIXELS, ENDING_CAKE_WIDTH, INTRO_MODEL_LEVEL, MENU_MODEL_LEVEL, TITLE_BG_TILE_DIM,
    TITLE_BG_TILE_PIXELS,
};

use crate::geo_compiler::{GeoCompiler, Modelo, Pieza};
use crate::rom_textures::{decode_n64_texture, RomTextureBuilder};

/// Orden oficial US de reproducción de las 7 demos (`assets/demo_data.json`).
const ORDEN_DEMOS_US: [&str; 7] = ["bitdw", "wf", "ccm", "bbh", "jrb", "hmc", "pss"];

/// Las 4 franjas `80×20` que forman el mosaico `80×80` `"SUPER MARIO 64"` (`bin/title_screen_bg.c`).
const TIRAS_PORTADA_SM64: [&str; 4] = [
    "textures/title_screen_bg/title_screen_bg.001c0.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.00e40.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.01ac0.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.02740.rgba16.png",
];

/// Las 4 franjas `80×20` que forman el mosaico `80×80` `"GAME OVER"` (`bin/title_screen_bg.c`).
const TIRAS_PORTADA_GAME_OVER: [&str; 4] = [
    "textures/title_screen_bg/title_screen_bg.033c0.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.04040.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.04cc0.rgba16.png",
    "textures/title_screen_bg/title_screen_bg.05940.rgba16.png",
];

/// Datos extraídos de la ROM US para portada, pantalla final y demos.
#[derive(Default)]
pub struct IntroEndingRomData {
    /// Dos mosaicos `80×80` RGB565 (`0` = `"SUPER MARIO 64"`, `1` = `"GAME OVER"`).
    pub title_bg_tiles: Vec<u16>,
    /// Imagen final `cake.png` remuestreada a `240×160` RGB565 (`38 400` píxeles).
    pub cake_rgb565: Vec<u16>,
    /// Descriptores de las 7 demos oficiales de N64.
    pub demos: Vec<DemoDescriptor>,
    /// Registros `struct DemoInput` concatenados.
    pub demo_records: Vec<DemoInputRecord>,
}

/// Registra las display lists raíz de `intro`, `menu` y alas de Mario que se invocan desde código C (`GEO_ASM`).
pub fn register_special_dl_roots(raices: &mut HashSet<String>) {
    for dl in [
        "intro_seg7_dl_logo",
        "intro_seg7_dl_copyright",
        "dl_menu_idle_hand",
        "dl_menu_grabbing_hand",
        "mario_cap_wings",
        "mario_right_hand_cap_wings",
    ] {
        raices.insert(dl.to_string());
    }
}

/// Compila los modelos 3D de `levels/intro` (`INTRO_MODEL_LEVEL`) y `levels/menu` (`MENU_MODEL_LEVEL`)
/// en espacios dedicados, manteniendo `MODEL_LEVEL_GLOBAL` y `MODEL_NONE` intactos.
pub fn collect_intro_and_menu_models(
    decomp: &Path,
    layouts: &HashMap<String, String>,
    luces_finales: &HashMap<String, Option<String>>,
    ids: &HashMap<String, u16>,
    por_nombre: &HashMap<String, u16>,
    fuera: &mut Vec<Modelo>,
) {
    // 1. Logo 3D "SUPER MARIO 64" y emblemas TM / Copyright (`levels/intro/leveldata.c`).
    for (id, nombre, dl, capa) in [
        (
            u16::from(intro_models::LOGO),
            "INTRO_LOGO_SM64",
            "intro_seg7_dl_logo",
            "LAYER_OPAQUE",
        ),
        (
            u16::from(intro_models::COPYRIGHT),
            "INTRO_TM_COPYRIGHT",
            "intro_seg7_dl_copyright",
            "LAYER_ALPHA",
        ),
    ] {
        if por_nombre.contains_key(dl) {
            fuera.push(Modelo {
                nombre: nombre.to_string(),
                id,
                geo: dl.to_string(),
                piezas: vec![Pieza {
                    display_list: dl.to_string(),
                    capa: capa.to_string(),
                    offset: [0, 0, 0],
                    escala: 1.0,
                    rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                    billboard: false,
                    luz_heredada: None,
                    rama: None,
                }],
                nivel: INTRO_MODEL_LEVEL,
            });
        }
    }

    // 2. Los 10 botones 3D biselados de `levels/menu/script.c` (`MODEL_MAIN_MENU_*` `0x03..=0x0C`).
    if let Ok(menu_script) = std::fs::read_to_string(decomp.join("levels/menu/script.c")) {
        let filtrado = crate::filtra_version_us(&menu_script);
        for (modelo, geo) in GeoCompiler::parse_model_loads(&filtrado) {
            let Some(&id) = ids.get(&modelo) else {
                continue;
            };
            if id == 0 {
                continue;
            }
            let piezas = GeoCompiler::aplana_con_contexto(&geo, layouts, None, Some(luces_finales));
            if !piezas.is_empty() {
                fuera.push(Modelo {
                    nombre: modelo,
                    id,
                    geo,
                    piezas,
                    nivel: MENU_MODEL_LEVEL,
                });
            }
        }
    }

    // 3. Cursores de mano/guante blanco (`dl_menu_idle_hand` y `dl_menu_grabbing_hand`).
    for (id, nombre, dl) in [
        (
            u16::from(menu_models::IDLE_HAND),
            "MENU_IDLE_HAND",
            "dl_menu_idle_hand",
        ),
        (
            u16::from(menu_models::GRABBING_HAND),
            "MENU_GRABBING_HAND",
            "dl_menu_grabbing_hand",
        ),
    ] {
        if por_nombre.contains_key(dl) {
            fuera.push(Modelo {
                nombre: nombre.to_string(),
                id,
                geo: dl.to_string(),
                piezas: vec![Pieza {
                    display_list: dl.to_string(),
                    capa: "LAYER_ALPHA".to_string(),
                    offset: [0, 0, 0],
                    escala: 1.0,
                    rot_q14: ModelPart::IDENTIDAD_ROT_Q14,
                    billboard: false,
                    luz_heredada: None,
                    rama: None,
                }],
                nivel: MENU_MODEL_LEVEL,
            });
        }
    }
}

/// Extrae desde la ROM US los mosaicos de fondo de portada, `ending/cake.png` y las 7 demos.
pub fn extract_intro_ending_and_demos(rom: Option<&mut RomTextureBuilder>) -> IntroEndingRomData {
    let Some(rb) = rom else {
        return IntroEndingRomData::default();
    };

    let mut out = IntroEndingRomData::default();

    // 1. Dos mosaicos `80×80` RGB565 (`"SUPER MARIO 64"` y `"GAME OVER"`).
    if let (Some(sm64_tile), Some(go_tile)) = (
        ensambla_mosaico_80x80(rb, &TIRAS_PORTADA_SM64),
        ensambla_mosaico_80x80(rb, &TIRAS_PORTADA_GAME_OVER),
    ) {
        out.title_bg_tiles = Vec::with_capacity(TITLE_BG_TILE_PIXELS * 2);
        out.title_bg_tiles.extend_from_slice(&sm64_tile);
        out.title_bg_tiles.extend_from_slice(&go_tile);
    }

    // 2. Pantalla `"THE END"` (`levels/ending/cake.png`: 48 bloques `80×20` RGBA16 = `320×240` -> `240×160`).
    if let Some(raw_cake) = rb.extract_named_bytes("levels/ending/cake.png") {
        if let Some(cake) = decodifica_cake_240x160(&raw_cake) {
            out.cake_rgb565 = cake;
        }
    }

    // 3. Las 7 secuencias oficiales de demo (`assets/demos/*.bin`).
    for nombre in ORDEN_DEMOS_US {
        let clave = format!("assets/demos/{nombre}.bin");
        let Some(raw) = rb.extract_named_bytes(&clave) else {
            continue;
        };
        if raw.len() < 8 {
            continue;
        }
        let level_id = raw[0];
        let start_record = out.demo_records.len() as u32;
        let mut count = 0_u32;
        for chunk in raw[4..].as_chunks::<4>().0 {
            out.demo_records.push(DemoInputRecord {
                timer: chunk[0],
                stick_x: chunk[1] as i8,
                stick_y: chunk[2] as i8,
                buttons: chunk[3],
            });
            count += 1;
            if chunk[0] == 0 {
                break;
            }
        }
        if count > 0 {
            out.demos.push(DemoDescriptor {
                level_id,
                _pad: [0; 3],
                start_record,
                record_count: count,
            });
        }
    }

    out
}

fn ensambla_mosaico_80x80(rb: &mut RomTextureBuilder, tiras: &[&str; 4]) -> Option<Vec<u16>> {
    let mut tile = Vec::with_capacity(TITLE_BG_TILE_PIXELS);
    for clave in tiras {
        let raw = rb.extract_named_bytes(clave)?;
        let strip = decode_n64_texture(&raw, TITLE_BG_TILE_DIM as u16, 20, "rgba16")?;
        tile.extend_from_slice(&strip);
    }
    if tile.len() == TITLE_BG_TILE_PIXELS {
        Some(tile)
    } else {
        None
    }
}

/// Reconstruye el lienzo `320×240` a partir de los `12 × 4` bloques `80×20` RGBA16 de
/// `levels/ending/leveldata.c` y lo remuestrea con filtro bilineal a `240×160` RGB565.
pub fn decodifica_cake_240x160(raw: &[u8]) -> Option<Vec<u16>> {
    const SRC_W: usize = 320;
    const SRC_H: usize = 240;
    const BLOCK_W: usize = 80;
    const BLOCK_H: usize = 20;
    const BLOCK_BYTES: usize = BLOCK_W * BLOCK_H * 2;
    if raw.len() < 48 * BLOCK_BYTES {
        return None;
    }

    let mut rgb8 = vec![[0_u8; 3]; SRC_W * SRC_H];
    for row_blk in 0..12_usize {
        for col_blk in 0..4_usize {
            let blk_idx = row_blk * 4 + col_blk;
            let blk = &raw[blk_idx * BLOCK_BYTES..(blk_idx + 1) * BLOCK_BYTES];
            for ty in 0..BLOCK_H {
                for tx in 0..BLOCK_W {
                    let off = (ty * BLOCK_W + tx) * 2;
                    let hi = blk[off];
                    let lo = blk[off + 1];
                    let r5 = (hi & 0xF8) >> 3;
                    let g5 = ((hi & 0x07) << 2) | ((lo & 0xC0) >> 6);
                    let b5 = (lo & 0x3E) >> 1;
                    let r8 = (r5 << 3) | (r5 >> 2);
                    let g8 = (g5 << 3) | (g5 >> 2);
                    let b8 = (b5 << 3) | (b5 >> 2);
                    let sx = col_blk * BLOCK_W + tx;
                    let sy = row_blk * BLOCK_H + ty;
                    rgb8[sy * SRC_W + sx] = [r8, g8, b8];
                }
            }
        }
    }

    let mut out = Vec::with_capacity(ENDING_CAKE_PIXELS);
    for dy in 0..ENDING_CAKE_HEIGHT {
        // Mapeo centrado 320×240 -> 240×160 (factor 4/3 horizontal, 3/2 vertical).
        let fy_q8 = ((dy * 2 + 1) * SRC_H * 128) / ENDING_CAKE_HEIGHT;
        let sy0 = (fy_q8 >> 8).saturating_sub(0).min(SRC_H - 1);
        let sy1 = (sy0 + 1).min(SRC_H - 1);
        let wy = (fy_q8 & 0xFF) as u32;

        for dx in 0..ENDING_CAKE_WIDTH {
            let fx_q8 = ((dx * 2 + 1) * SRC_W * 128) / ENDING_CAKE_WIDTH;
            let sx0 = (fx_q8 >> 8).min(SRC_W - 1);
            let sx1 = (sx0 + 1).min(SRC_W - 1);
            let wx = (fx_q8 & 0xFF) as u32;

            let p00 = rgb8[sy0 * SRC_W + sx0];
            let p10 = rgb8[sy0 * SRC_W + sx1];
            let p01 = rgb8[sy1 * SRC_W + sx0];
            let p11 = rgb8[sy1 * SRC_W + sx1];

            let mut canal = [0_u8; 3];
            for c in 0..3 {
                let top = u32::from(p00[c]) * (256 - wx) + u32::from(p10[c]) * wx;
                let bot = u32::from(p01[c]) * (256 - wx) + u32::from(p11[c]) * wx;
                canal[c] = ((top * (256 - wy) + bot * wy + 32_768) >> 16) as u8;
            }
            let r5 = u16::from(canal[0] >> 3);
            let g6 = u16::from(canal[1] >> 2);
            let b5 = u16::from(canal[2] >> 3);
            out.push((r5 << 11) | (g6 << 5) | b5);
        }
    }

    Some(out)
}
