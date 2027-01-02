//! Composición 2D del HUD directamente sobre el [`TileBuffer`] activo (ADR-006 / ADR-012).
//!
//! # Cero RAM de framebuffer
//!
//! El ESP32-S3 no tiene un framebuffer de pantalla completa donde pintar los iconos al final del
//! frame: solo existe el [`TileBuffer`] de `80×40` que está a punto de salir por DMA hacia el
//! ST7796S. Por eso el HUD se recorta contra el rectángulo `[tx..tx+80, ty..ty+40)` de cada tile
//! justo después de rasterizar sus triángulos 3D.
//!
//! # Coste cero cuando no hay HUD
//!
//! Las escenas sintéticas del banco (`muro_denso`, `bench_placa`, `bench_dual`) dejan `hud_2d`
//! vacía. `SoftwareRenderer` guarda una bandera `hay_hud` por frame y ni siquiera llama a este
//! módulo cuando vale `false`, conservando intactos los checksums y las cuentas de ciclos.

use rm64_assets::{hud_tex, DrawElement2D, Hud2DList, TextureAtlas, TextureDef, TRANSPARENT_TEXEL};

use crate::geometry::{TILE_HEIGHT, TILE_WIDTH};
use crate::tile::TileBuffer;

/// Sombra de 1 píxel para garantizar contraste de lectura sobre cielo, nieve o lava.
const COLOR_SOMBRA: u16 = 0x0000;
/// Dorado cálido para los dígitos numéricos del HUD.
const COLOR_DIGITO: u16 = 0xFFE6;
/// Blanco nítido para el símbolo `×` (`*`), signos y letras.
const COLOR_SIMBOLO: u16 = 0xFFFF;

/// Bisel exterior oscuro del medidor de salud.
const COLOR_PASTEL_BISEL: u16 = 0x1082;
/// Eje central del medidor de salud.
const COLOR_PASTEL_CENTRO: u16 = 0x18E3;
/// Cuña vacía del medidor de salud.
const COLOR_CUNA_VACIA: u16 = 0x2945;
/// Salud alta (5..=8 cuñas): azul cielo SM64.
const COLOR_CUNA_ALTA: u16 = 0x05BF;
/// Salud media (3..=4 cuñas): amarillo intenso SM64.
const COLOR_CUNA_MEDIA: u16 = 0xFFE0;
/// Salud crítica (1..=2 cuñas): rojo anaranjado SM64.
const COLOR_CUNA_BAJA: u16 = 0xF980;

/// Radio exterior del medidor de salud en píxeles de `240×160`.
pub const RADIO_PASTEL_EXT: i32 = 10;
/// Radio interior de las ocho cuñas de energía.
const RADIO_PASTEL_INT: i32 = 8;

/// Paleta RGB565 de los sprites `8×8` (`0` es transparente).
const PALETA_SPRITES: [u16; 9] = [
    0x0000, // 0: transparente
    0x0841, // 1: contorno casi negro / ojos
    0xFFE0, // 2: oro vivo (moneda / estrella)
    0xFFF6, // 3: brillo especular dorado
    0xCA60, // 4: sombra ámbar
    0xF800, // 5: rojo gorra de Mario
    0xFFFF, // 6: emblema blanco gorra
    0xFD69, // 7: piel de Mario
    0x6180, // 8: cabello / bigote castaño
];

/// Sprite `0`: Moneda (`8×8`).
const SPRITE_MONEDA: [u8; 64] = [
    0, 0, 1, 1, 1, 1, 0, 0, //
    0, 1, 3, 2, 2, 4, 1, 0, //
    1, 3, 2, 3, 4, 2, 4, 1, //
    1, 2, 2, 3, 4, 2, 4, 1, //
    1, 2, 2, 3, 4, 2, 4, 1, //
    1, 2, 2, 3, 4, 2, 4, 1, //
    0, 1, 2, 2, 4, 4, 1, 0, //
    0, 0, 1, 1, 1, 1, 0, 0, //
];

/// Sprite `1`: Estrella (`8×8`).
const SPRITE_ESTRELLA: [u8; 64] = [
    0, 0, 0, 1, 1, 0, 0, 0, //
    0, 0, 1, 3, 2, 1, 0, 0, //
    1, 1, 2, 2, 2, 2, 1, 1, //
    1, 3, 2, 1, 2, 1, 2, 1, //
    0, 1, 2, 1, 2, 1, 1, 0, //
    0, 1, 2, 2, 2, 4, 1, 0, //
    1, 2, 4, 1, 1, 4, 4, 1, //
    1, 1, 0, 0, 0, 0, 1, 1, //
];

/// Sprite `2`: Icono de Mario (`8×8`).
const SPRITE_MARIO: [u8; 64] = [
    0, 0, 1, 5, 5, 5, 1, 0, //
    0, 1, 5, 6, 5, 5, 5, 1, //
    0, 1, 5, 5, 5, 5, 5, 5, //
    0, 1, 8, 7, 7, 1, 7, 0, //
    1, 8, 7, 7, 7, 7, 7, 7, //
    1, 8, 7, 7, 8, 8, 8, 1, //
    0, 1, 7, 7, 7, 7, 1, 0, //
    0, 0, 1, 1, 1, 1, 0, 0, //
];

/// Sprite `3`: Cámara de cine metálica (`8×8`, respaldo sin ROM).
const SPRITE_CAMARA: [u8; 64] = [
    0, 1, 4, 1, 0, 1, 4, 1, //
    1, 4, 3, 4, 1, 4, 3, 4, //
    0, 1, 4, 1, 1, 1, 4, 1, //
    0, 1, 6, 4, 4, 4, 1, 1, //
    0, 1, 4, 6, 4, 4, 1, 4, //
    0, 1, 4, 4, 4, 4, 1, 1, //
    0, 0, 1, 1, 1, 1, 0, 0, //
    0, 0, 1, 0, 0, 1, 0, 0, //
];

/// Sprite `4`: Camarógrafo Lakitu con gafas (`8×8`, respaldo sin ROM).
const SPRITE_LAKITU: [u8; 64] = [
    0, 0, 0, 1, 1, 0, 0, 0, //
    0, 0, 1, 2, 2, 1, 0, 0, //
    0, 1, 1, 6, 1, 6, 1, 0, //
    1, 2, 1, 1, 2, 1, 2, 1, //
    1, 2, 2, 2, 2, 2, 2, 1, //
    0, 1, 2, 1, 1, 2, 1, 0, //
    0, 0, 1, 2, 2, 1, 0, 0, //
    0, 0, 0, 1, 1, 0, 0, 0, //
];

/// Sprite `5`: Cámara fija / sin cámara (`8×8`, respaldo sin ROM).
const SPRITE_NO_CAM: [u8; 64] = [
    1, 5, 0, 0, 0, 0, 5, 1, //
    5, 1, 5, 0, 0, 5, 1, 5, //
    0, 5, 1, 5, 5, 1, 5, 0, //
    0, 0, 5, 1, 1, 5, 0, 0, //
    0, 0, 5, 1, 1, 5, 0, 0, //
    0, 5, 1, 5, 5, 1, 5, 0, //
    5, 1, 5, 0, 0, 5, 1, 5, //
    1, 5, 0, 0, 0, 0, 5, 1, //
];

/// Compone sobre `tile` los elementos 2D que intersecten `[tile_x..tile_x+80, tile_y..tile_y+40)`
/// usando el respaldo procedural (útil en tests sin atlas ROM).
pub fn composite_tile(tile: &mut TileBuffer, tile_x: usize, tile_y: usize, hud: &Hud2DList) {
    composite_tile_with_atlas(tile, tile_x, tile_y, hud, None, &[]);
}

/// Compone sobre `tile` los elementos 2D empleando automáticamente los sprites `RGBA16` originales
/// de SM64 (`main_hud_lut`, `main_hud_camera_lut`, `power_meter` y `bubble`) cuando `tex_defs`
/// contiene el banco canónico de la ROM US, o el respaldo procedural en CI sin ROM.
pub fn composite_tile_with_atlas(
    tile: &mut TileBuffer,
    tile_x: usize,
    tile_y: usize,
    hud: &Hud2DList,
    atlas: Option<&TextureAtlas<'_>>,
    tex_defs: &[TextureDef],
) {
    let tx0 = tile_x as i32;
    let ty0 = tile_y as i32;
    let tx1 = tx0 + TILE_WIDTH as i32;
    let ty1 = ty0 + TILE_HEIGHT as i32;
    let rom_hud = atlas.filter(|_| hud_tex::has_rom_hud(tex_defs));

    for &elem in hud.as_slice() {
        match elem {
            DrawElement2D::Sprite { x, y, sprite_id } => {
                if let Some(atl) = rom_hud {
                    let (slot, dst_w, dst_h) = match sprite_id {
                        0 => (hud_tex::ICON_COIN, 12, 12),
                        1 => (hud_tex::ICON_STAR, 12, 12),
                        2 => (hud_tex::ICON_MARIO_HEAD, 12, 12),
                        3 => (hud_tex::CAM_MOVIE, 12, 12),
                        4 => (hud_tex::CAM_LAKITU, 12, 12),
                        5 => (hud_tex::CAM_NO_CAMERA, 12, 12),
                        6 => (hud_tex::CAM_ARROW_UP, 6, 6),
                        _ => (hud_tex::CAM_ARROW_DOWN, 6, 6),
                    };
                    pinta_tex_hud(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        dst_w,
                        dst_h,
                        atl,
                        &tex_defs[slot as usize],
                    );
                } else {
                    pinta_sprite(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        sprite_id,
                    );
                }
            }
            DrawElement2D::HudIcon {
                x,
                y,
                tex_slot,
                size_px,
            } => {
                let lado = i32::from(size_px.clamp(4, 48));
                if let (Some(atl), Some(def)) = (rom_hud, tex_defs.get(tex_slot as usize)) {
                    pinta_tex_hud(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        lado,
                        lado,
                        atl,
                        def,
                    );
                } else if tex_slot == hud_tex::EFFECT_BUBBLE {
                    pinta_burbuja_procedural(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        lado,
                    );
                } else if tex_slot <= 9 {
                    let s = ((lado + 4) / 8).clamp(1, 3) as u8;
                    pinta_glifo(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        b'0' + tex_slot,
                        s,
                    );
                }
            }
            DrawElement2D::Text {
                x,
                y,
                char_code,
                scale,
            } => {
                if (scale & 0x80) != 0 {
                    let ink_alpha = ((scale & 0x7F) as u16) * 4;
                    pinta_glifo_tinta(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        char_code,
                        ink_alpha.min(255) as u8,
                    );
                    continue;
                }
                if scale >= 1 {
                    if let (Some(atl), Some(slot)) =
                        (rom_hud, hud_slot_de_caracter(char_code, tex_defs.len()))
                    {
                        let lado = 11 * i32::from(scale);
                        pinta_tex_hud(
                            tile,
                            tx0,
                            ty0,
                            tx1,
                            ty1,
                            i32::from(x),
                            i32::from(y),
                            lado,
                            lado,
                            atl,
                            &tex_defs[slot as usize],
                        );
                        continue;
                    }
                }
                pinta_glifo(
                    tile,
                    tx0,
                    ty0,
                    tx1,
                    ty1,
                    i32::from(x),
                    i32::from(y),
                    char_code,
                    scale,
                );
            }
            DrawElement2D::HealthPie {
                x,
                y,
                health_wedges,
            } => {
                if let Some(atl) = rom_hud {
                    pinta_power_meter_rom(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        health_wedges,
                        atl,
                        tex_defs,
                    );
                } else {
                    pinta_pastel(
                        tile,
                        tx0,
                        ty0,
                        tx1,
                        ty1,
                        i32::from(x),
                        i32::from(y),
                        health_wedges,
                    );
                }
            }
            DrawElement2D::Panel { x, y, w, h } => {
                pinta_panel(tile, tx0, ty0, tx1, ty1, i32::from(x), i32::from(y), w, h);
            }
            DrawElement2D::PeachLetter { fade } => {
                pinta_carta_peach(tile, tx0, ty0, tx1, ty1, fade, rom_hud, tex_defs);
            }
        }
    }
}

/// Traduce un carácter del HUD principal a su ranura `RGBA16` en `main_hud_lut` (`INT-26`).
#[inline]
const fn hud_slot_de_caracter(ch: u8, tex_count: usize) -> Option<u8> {
    let ext = tex_count >= hud_tex::COUNT;
    match ch {
        0..=9 => Some(hud_tex::CHAR_0 + ch),
        b'0'..=b'9' => Some(hud_tex::CHAR_0 + (ch - b'0')),
        b'*' => Some(hud_tex::CHAR_MULTIPLY),
        b'\'' => Some(hud_tex::CHAR_APOSTROPHE),
        b'"' => Some(hud_tex::CHAR_DOUBLE_QUOTE),
        b'T' | b't' => Some(hud_tex::CHAR_T),
        b'I' | b'i' => Some(hud_tex::CHAR_I),
        b'M' | b'm' => Some(hud_tex::CHAR_M),
        b'E' | b'e' => Some(hud_tex::CHAR_E),
        b'A' | b'a' if ext => Some(hud_tex::CHAR_A),
        b'B' | b'b' if ext => Some(hud_tex::CHAR_B),
        b'C' | b'c' if ext => Some(hud_tex::CHAR_C),
        b'D' | b'd' if ext => Some(hud_tex::CHAR_D),
        b'F' | b'f' if ext => Some(hud_tex::CHAR_F),
        b'G' | b'g' if ext => Some(hud_tex::CHAR_G),
        b'H' | b'h' if ext => Some(hud_tex::CHAR_H),
        b'K' | b'k' if ext => Some(hud_tex::CHAR_K),
        b'L' | b'l' if ext => Some(hud_tex::CHAR_L),
        b'N' | b'n' if ext => Some(hud_tex::CHAR_N),
        b'O' | b'o' if ext => Some(hud_tex::CHAR_O),
        b'P' | b'p' if ext => Some(hud_tex::CHAR_P),
        b'R' | b'r' if ext => Some(hud_tex::CHAR_R),
        b'S' | b's' if ext => Some(hud_tex::CHAR_S),
        b'U' | b'u' if ext => Some(hud_tex::CHAR_U),
        b'W' | b'w' if ext => Some(hud_tex::CHAR_W),
        b'Y' | b'y' if ext => Some(hud_tex::CHAR_Y),
        _ => None,
    }
}

/// Mezcla `src` sobre `dst` en RGB565 con factor `alpha` (`0..=255`).
#[inline(always)]
fn blend_rgb565(dst: u16, src: u16, alpha: u8) -> u16 {
    if alpha >= 252 {
        return src;
    }
    if alpha == 0 {
        return dst;
    }
    let a = u32::from(alpha);
    let ia = 256 - a;
    let sr = (u32::from(src) >> 11) & 0x1F;
    let sg = (u32::from(src) >> 5) & 0x3F;
    let sb = u32::from(src) & 0x1F;
    let dr = (u32::from(dst) >> 11) & 0x1F;
    let dg = (u32::from(dst) >> 5) & 0x3F;
    let db = u32::from(dst) & 0x1F;
    let r = ((sr * a + dr * ia) >> 8) & 0x1F;
    let g = ((sg * a + dg * ia) >> 8) & 0x3F;
    let b = ((sb * a + db * ia) >> 8) & 0x1F;
    ((r << 11) | (g << 5) | b) as u16
}

/// Pinta el pergamino (`3.rgba16` + `4.rgba16`, `castle_grounds_seg7_dl_0700EA58`) y la firma rosa
/// (`5.ia8` teñida con `(200, 80, 120)`, `castle_grounds_seg7_us_dl_0700F2E8`) con fundido (`INT-27`).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn pinta_carta_peach(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    fade: u8,
    rom_hud: Option<&TextureAtlas<'_>>,
    tex_defs: &[TextureDef],
) {
    if fade == 0 {
        return;
    }
    // En `ingame_menu.c:2338` + `castle_grounds/areas/1/{12,13}/model.inc.c` (`320×240`, `4:3`),
    // el pergamino queda a la izquierda del perfil de Peach (`x >= 119` en `240×160` `3:2`).
    // Encuadramos el pergamino en `[11..119, 24..134]` y la firma rosa en `[72..116, 109..130]`.
    if let Some(atl) = rom_hud.filter(|_| hud_tex::has_extended_hud(tex_defs)) {
        pinta_tex_hud_blend(
            tile,
            tx0,
            ty0,
            tx1,
            ty1,
            11,
            24,
            54,
            110,
            atl,
            &tex_defs[hud_tex::PEACH_LETTER_LEFT as usize],
            fade,
            None,
        );
        pinta_tex_hud_blend(
            tile,
            tx0,
            ty0,
            tx1,
            ty1,
            65,
            24,
            54,
            110,
            atl,
            &tex_defs[hud_tex::PEACH_LETTER_RIGHT as usize],
            fade,
            None,
        );
        // `gDPSetEnvColor(200, 80, 120, gCutsceneMsgFade)` sobre `5.ia8` (`RGB565 = 0xCA90`).
        pinta_tex_hud_blend(
            tile,
            tx0,
            ty0,
            tx1,
            ty1,
            72,
            109,
            44,
            21,
            atl,
            &tex_defs[hud_tex::PEACH_LETTER_SIG as usize],
            fade,
            Some((200, 80, 120)),
        );
    } else {
        // Respaldo limpio sin ROM: pergamino crema `0xF759` con marco `0xD5B0` y firma rosa `0xCA90`.
        let x0 = 11.max(tx0);
        let x1 = 119.min(tx1);
        let y0 = 24.max(ty0);
        let y1 = 134.min(ty1);
        for py in y0..y1 {
            let fila = ((py - ty0) as usize) * TILE_WIDTH;
            let borde_y = py == 24 || py == 133;
            for px in x0..x1 {
                let c = if borde_y || px == 11 || px == 118 {
                    0xD5B0
                } else {
                    0xF759
                };
                let dst = &mut tile.color[fila + (px - tx0) as usize];
                *dst = blend_rgb565(*dst, c, fade);
            }
        }
        for (i, &ch) in b"Peach".iter().enumerate() {
            pinta_glifo_color(
                tile,
                tx0,
                ty0,
                tx1,
                ty1,
                78 + (i as i32) * 7,
                114,
                ch,
                0xCA90,
                fade,
            );
        }
    }
}

/// Escala y mezcla con alfa `fade` una textura del atlas, aplicando opcionalmente tinte RGB (`IA8`).
#[allow(clippy::too_many_arguments)]
fn pinta_tex_hud_blend(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    dx0: i32,
    dy0: i32,
    dw: i32,
    dh: i32,
    atlas: &TextureAtlas<'_>,
    def: &TextureDef,
    fade: u8,
    tint_rgb: Option<(u8, u8, u8)>,
) {
    if dw <= 0 || dh <= 0 || def.width == 0 || def.height == 0 || fade == 0 {
        return;
    }
    let dx1 = dx0 + dw;
    let dy1 = dy0 + dh;
    if dx1 <= tx0 || dx0 >= tx1 || dy1 <= ty0 || dy0 >= ty1 {
        return;
    }
    let Some(texels) = atlas.texels(def) else {
        return;
    };
    let sw = usize::from(def.width);
    let sh = usize::from(def.height);
    let x_ini = dx0.max(tx0);
    let x_fin = dx1.min(tx1);
    let y_ini = dy0.max(ty0);
    let y_fin = dy1.min(ty1);
    let step_u_q16 = ((sw as i32) << 16) / dw;
    let step_v_q16 = ((sh as i32) << 16) / dh;
    let u0_q16 = (x_ini - dx0) * step_u_q16 + (step_u_q16 >> 1);
    let mut v_q16 = (y_ini - dy0) * step_v_q16 + (step_v_q16 >> 1);
    let max_u = sw.saturating_sub(1);
    let max_v = sh.saturating_sub(1);

    for py in y_ini..y_fin {
        let v = ((v_q16.max(0) >> 16) as usize).min(max_v);
        v_q16 += step_v_q16;
        let Some(src_row) = texels.get(v * sw..(v + 1) * sw) else {
            continue;
        };
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        let mut u_q16 = u0_q16;
        for px in x_ini..x_fin {
            let u = ((u_q16.max(0) >> 16) as usize).min(max_u);
            u_q16 += step_u_q16;
            let raw = src_row[u];
            if raw == TRANSPARENT_TEXEL {
                continue;
            }
            let src_col = if let Some((tr, tg, tb)) = tint_rgb {
                // `IA8` decodificado en escala de grises: extraer intensidad `0..31` y modular tinte rosa.
                let lum = ((u32::from(raw) >> 11) & 0x1F).max(12);
                let r = ((u32::from(tr) * lum) / (31 * 8)).min(31);
                let g = ((u32::from(tg) * lum) / (31 * 4)).min(63);
                let b = ((u32::from(tb) * lum) / (31 * 8)).min(31);
                ((r << 11) | (g << 5) | b) as u16
            } else {
                raw
            };
            let dst = &mut tile.color[fila_tile + (px - tx0) as usize];
            *dst = blend_rgb565(*dst, src_col, fade);
        }
    }
}

/// Pinta un carácter compacto `5×8` en tinta oscura `(20, 20, 20)` (`0x1082`) para que las 6 líneas
/// de `DIALOG_020` entren en el pergamino N64 `[11..119]` de `240×160` sin tapar a Peach (`INT-27`).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn pinta_glifo_tinta(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    gx: i32,
    gy: i32,
    char_code: u8,
    alpha: u8,
) {
    if alpha == 0 || gx + 5 <= tx0 || gx >= tx1 || gy + 8 <= ty0 || gy >= ty1 {
        return;
    }
    let Some(filas) = glifo_8x8(char_code) else {
        return;
    };
    let x_ini = gx.max(tx0);
    let x_fin = (gx + 5).min(tx1);
    let y_ini = gy.max(ty0);
    let y_fin = (gy + 8).min(ty1);
    const COLS_8: [(u8, u8); 5] = [(0, 1), (2, 2), (3, 4), (5, 5), (6, 7)];
    for py in y_ini..y_fin {
        let mascara = filas[((py - gy) as usize) & 7];
        if mascara == 0 {
            continue;
        }
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let (c0, c1) = COLS_8[(px - gx) as usize];
            if (mascara & ((0x80 >> c0) | (0x80 >> c1))) != 0 {
                let dst = &mut tile.color[fila_tile + (px - tx0) as usize];
                *dst = blend_rgb565(*dst, 0x1082, alpha);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn pinta_glifo_color(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    gx: i32,
    gy: i32,
    char_code: u8,
    color: u16,
    alpha: u8,
) {
    if alpha == 0 || gx + 8 <= tx0 || gx >= tx1 || gy + 8 <= ty0 || gy >= ty1 {
        return;
    }
    let Some(filas) = glifo_8x8(char_code) else {
        return;
    };
    let x_ini = gx.max(tx0);
    let x_fin = (gx + 8).min(tx1);
    let y_ini = gy.max(ty0);
    let y_fin = (gy + 8).min(ty1);
    for py in y_ini..y_fin {
        let mascara = filas[((py - gy) as usize) & 7];
        if mascara == 0 {
            continue;
        }
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let col = ((px - gx) as u8) & 7;
            if (mascara & (0x80 >> col)) != 0 {
                let dst = &mut tile.color[fila_tile + (px - tx0) as usize];
                *dst = blend_rgb565(*dst, color, alpha);
            }
        }
    }
}

/// Escala y compone una textura `RGBA16` del atlas (`TRANSPARENT_TEXEL` recortado) en `[dx0..dx0+dw, dy0..dy0+dh)`.
#[inline]
#[allow(clippy::too_many_arguments)]
fn pinta_tex_hud(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    dx0: i32,
    dy0: i32,
    dw: i32,
    dh: i32,
    atlas: &TextureAtlas<'_>,
    def: &TextureDef,
) {
    if dw <= 0 || dh <= 0 || def.width == 0 || def.height == 0 {
        return;
    }
    let dx1 = dx0 + dw;
    let dy1 = dy0 + dh;
    if dx1 <= tx0 || dx0 >= tx1 || dy1 <= ty0 || dy0 >= ty1 {
        return;
    }
    let Some(texels) = atlas.texels(def) else {
        return;
    };
    let sw = i32::from(def.width);
    let sh = i32::from(def.height);

    let x_ini = dx0.max(tx0);
    let x_fin = dx1.min(tx1);
    let y_ini = dy0.max(ty0);
    let y_fin = dy1.min(ty1);
    if x_ini >= x_fin || y_ini >= y_fin {
        return;
    }

    let step_u_q16 = (sw << 16) / dw;
    let step_v_q16 = (sh << 16) / dh;
    let u0_q16 = if sw == dw {
        (x_ini - dx0) << 16
    } else {
        (x_ini - dx0) * step_u_q16 + (step_u_q16 >> 1)
    };
    let v0_q16 = if sh == dh {
        (y_ini - dy0) << 16
    } else {
        (y_ini - dy0) * step_v_q16 + (step_v_q16 >> 1)
    };

    blit_tex_hud_iram(
        &mut tile.color,
        texels,
        sw as usize,
        sh as usize,
        (x_ini - tx0) as usize,
        (y_ini - ty0) as usize,
        (x_fin - x_ini) as usize,
        (y_fin - y_ini) as usize,
        u0_q16,
        v0_q16,
        step_u_q16,
        step_v_q16,
    );
}

/// Bucle hoja 100 % entero en IRAM (`.rwtext` en Xtensa LX7) para blitting Q16.16 sin divisiones
/// ni comprobaciones de límites por píxel de los iconos `RGBA16` del HUD, medallón `POWER` y burbujas.
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
#[allow(clippy::too_many_arguments)]
fn blit_tex_hud_iram(
    dst_tile: &mut [u16; TILE_WIDTH * TILE_HEIGHT],
    texels: &[u16],
    sw: usize,
    sh: usize,
    tile_x0: usize,
    tile_y0: usize,
    span_w: usize,
    span_h: usize,
    u0_q16: i32,
    mut v_q16: i32,
    step_u_q16: i32,
    step_v_q16: i32,
) {
    let max_u = sw.saturating_sub(1);
    let max_v = sh.saturating_sub(1);
    for ry in 0..span_h {
        let v = ((v_q16.max(0) >> 16) as usize).min(max_v);
        v_q16 += step_v_q16;
        let src_base = v * sw;
        let Some(src_row) = texels.get(src_base..src_base + sw) else {
            continue;
        };
        let dst_base = (tile_y0 + ry) * TILE_WIDTH + tile_x0;
        let Some(dst_span) = dst_tile.get_mut(dst_base..dst_base + span_w) else {
            continue;
        };
        let mut u_q16 = u0_q16;
        for out_px in dst_span.iter_mut() {
            let u = ((u_q16.max(0) >> 16) as usize).min(max_u);
            u_q16 += step_u_q16;
            let raw = src_row[u];
            if raw != TRANSPARENT_TEXEL {
                *out_px = raw;
            }
        }
    }
}

/// Pinta el medallón `POWER` original (`64×64 -> 44×44` nube dorada + letras `"POWER"` multicolor
/// y dial interior `32×32 -> 22×22` con las 8 cuñas sombreadas y sus radios negros).
#[allow(clippy::too_many_arguments)]
fn pinta_power_meter_rom(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    cx: i32,
    cy: i32,
    health_wedges: u8,
    atlas: &TextureAtlas<'_>,
    tex_defs: &[TextureDef],
) {
    // Emblema base izquierdo (`22×44`) + derecho (`22×44`) = `44×44` centrado en `(cx, cy)`.
    pinta_tex_hud(
        tile,
        tx0,
        ty0,
        tx1,
        ty1,
        cx - 22,
        cy - 22,
        22,
        44,
        atlas,
        &tex_defs[hud_tex::POWER_LEFT as usize],
    );
    pinta_tex_hud(
        tile,
        tx0,
        ty0,
        tx1,
        ty1,
        cx,
        cy - 22,
        22,
        44,
        atlas,
        &tex_defs[hud_tex::POWER_RIGHT as usize],
    );
    let cunas = health_wedges.min(8);
    if cunas > 0 {
        let slot = (hud_tex::POWER_WEDGE_1 + (cunas - 1)) as usize;
        pinta_tex_hud(
            tile,
            tx0,
            ty0,
            tx1,
            ty1,
            cx - 11,
            cy - 11,
            22,
            22,
            atlas,
            &tex_defs[slot],
        );
    }
}

/// Respaldo procedural sin ROM para burbuja submarina con anillo translúcido y brillo blanco.
#[allow(clippy::too_many_arguments)]
fn pinta_burbuja_procedural(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    bx0: i32,
    by0: i32,
    lado: i32,
) {
    let bx1 = bx0 + lado;
    let by1 = by0 + lado;
    if bx1 <= tx0 || bx0 >= tx1 || by1 <= ty0 || by0 >= ty1 {
        return;
    }
    let r = (lado / 2).max(2);
    let cx = bx0 + r;
    let cy = by0 + r;
    let r_ext2 = r * r;
    let r_int2 = (r - 1).max(1) * (r - 1).max(1);
    let x_ini = bx0.max(tx0);
    let x_fin = bx1.min(tx1);
    let y_ini = by0.max(ty0);
    let y_fin = by1.min(ty1);
    for py in y_ini..y_fin {
        let dy = py - cy;
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let dx = px - cx;
            let d2 = dx * dx + dy * dy;
            if d2 <= r_ext2 && d2 >= r_int2 {
                tile.color[fila_tile + (px - tx0) as usize] = 0xDFDF;
            } else if dx == -r / 3 && dy == -r / 3 {
                tile.color[fila_tile + (px - tx0) as usize] = 0xFFFF;
            }
        }
    }
}

/// Pinta un panel rectangular translúcido (oscuro para diálogos/pausa o claro pergamino si
/// `h & 0x80 != 0`) con borde de 1 px, recortado contra el tile activo.
#[allow(clippy::too_many_arguments)]
fn pinta_panel(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    px0: i32,
    py0: i32,
    w: u8,
    h_tagged: u8,
) {
    let claro = (h_tagged & 0x80) != 0;
    let h = i32::from(h_tagged & 0x7F);
    let w = i32::from(w);
    if w <= 0 || h <= 0 {
        return;
    }
    let px1 = px0 + w;
    let py1 = py0 + h;
    if px1 <= tx0 || px0 >= tx1 || py1 <= ty0 || py0 >= ty1 {
        return;
    }

    let x_ini = px0.max(tx0);
    let x_fin = px1.min(tx1);
    let y_ini = py0.max(ty0);
    let y_fin = py1.min(ty1);
    let color_borde: u16 = if claro { 0xD5A4 } else { 0xBDF7 };

    for py in y_ini..y_fin {
        let es_borde_y = py == py0 || py == py1 - 1;
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let idx = fila_tile + (px - tx0) as usize;
            if es_borde_y || px == px0 || px == px1 - 1 {
                tile.color[idx] = color_borde;
            } else {
                let bg = tile.color[idx];
                if claro {
                    // Mezcla 75% blanco cálido (`0xF7BE`) + 25% fondo para tarjeta Act Select.
                    let r = (((bg >> 11) & 0x1F) + 3 * 30) >> 2;
                    let g = (((bg >> 5) & 0x3F) + 3 * 61) >> 2;
                    let b = ((bg & 0x1F) + 3 * 29) >> 2;
                    tile.color[idx] = (r << 11) | (g << 5) | b;
                } else {
                    // Oscurece el fondo al 25% para caja de diálogo clásica de SM64.
                    let r = ((bg >> 11) & 0x1F) >> 2;
                    let g = ((bg >> 5) & 0x3F) >> 2;
                    let b = (bg & 0x1F) >> 2;
                    tile.color[idx] = (r << 11) | (g << 5) | b;
                }
            }
        }
    }
}

/// Pinta un sprite `8×8` recortado contra los límites del tile.
#[allow(clippy::too_many_arguments)]
fn pinta_sprite(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    sx: i32,
    sy: i32,
    sprite_id: u8,
) {
    let ex1 = sx + 8;
    let ey1 = sy + 8;
    if ex1 <= tx0 || sx >= tx1 || ey1 <= ty0 || sy >= ty1 {
        return;
    }

    let pixeles = match sprite_id {
        0 => &SPRITE_MONEDA,
        1 => &SPRITE_ESTRELLA,
        2 => &SPRITE_MARIO,
        3 => &SPRITE_CAMARA,
        4 => &SPRITE_LAKITU,
        _ => &SPRITE_NO_CAM,
    };

    let x_ini = sx.max(tx0);
    let x_fin = ex1.min(tx1);
    let y_ini = sy.max(ty0);
    let y_fin = ey1.min(ty1);

    for py in y_ini..y_fin {
        let fila_sprite = ((py - sy) as usize) * 8;
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let idx_paleta = pixeles[fila_sprite + (px - sx) as usize] as usize;
            if idx_paleta != 0 {
                tile.color[fila_tile + (px - tx0) as usize] = PALETA_SPRITES[idx_paleta];
            }
        }
    }
}

/// Pinta un carácter `8×8` con escala entera y sombra de 1 píxel en `(x + scale, y + scale)`.
#[allow(clippy::too_many_arguments)]
fn pinta_glifo(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    gx: i32,
    gy: i32,
    char_code: u8,
    scale: u8,
) {
    let s = i32::from(scale.max(1));
    let lado = 8 * s;
    // La caja envolvente incluye el desplazamiento `+s` de la sombra proyectada.
    let ex1 = gx + lado + s;
    let ey1 = gy + lado + s;
    if ex1 <= tx0 || gx >= tx1 || ey1 <= ty0 || gy >= ty1 {
        return;
    }

    let normalizado = if char_code <= 9 {
        b'0' + char_code
    } else if scale == 0 {
        char_code
    } else {
        char_code.to_ascii_uppercase()
    };

    let Some(filas) = glifo_8x8(normalizado) else {
        return;
    };

    let color_frente = if scale > 0 && normalizado.is_ascii_digit() {
        COLOR_DIGITO
    } else {
        COLOR_SIMBOLO
    };

    // Dos pasadas: primero toda la sombra, luego el frente, para que la sombra de un trazo nunca
    // pise un píxel vecino del propio carácter.
    pinta_mascara_glifo(
        tile,
        tx0,
        ty0,
        tx1,
        ty1,
        gx + s,
        gy + s,
        s,
        &filas,
        COLOR_SOMBRA,
    );
    pinta_mascara_glifo(tile, tx0, ty0, tx1, ty1, gx, gy, s, &filas, color_frente);
}

/// Rasteriza una máscara `8×8` escalada `s×` y recortada al tile.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn pinta_mascara_glifo(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    ox: i32,
    oy: i32,
    s: i32,
    filas: &[u8; 8],
    color: u16,
) {
    let s = s.max(1);
    let lado = 8 * s;
    let ex1 = ox + lado;
    let ey1 = oy + lado;
    if ex1 <= tx0 || ox >= tx1 || ey1 <= ty0 || oy >= ty1 {
        return;
    }

    let x_ini = ox.max(tx0);
    let x_fin = ex1.min(tx1);
    let y_ini = oy.max(ty0);
    let y_fin = ey1.min(ty1);

    if s == 1 {
        for py in y_ini..y_fin {
            let mascara = filas[((py - oy) as usize) & 7];
            if mascara == 0 {
                continue;
            }
            let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
            for px in x_ini..x_fin {
                let col = ((px - ox) as u8) & 7;
                if (mascara & (0x80 >> col)) != 0 {
                    tile.color[fila_tile + (px - tx0) as usize] = color;
                }
            }
        }
    } else {
        for py in y_ini..y_fin {
            let mascara = filas[(((py - oy) / s) as usize) & 7];
            if mascara == 0 {
                continue;
            }
            let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
            for px in x_ini..x_fin {
                let col = (((px - ox) / s) as u8) & 7;
                if (mascara & (0x80 >> col)) != 0 {
                    tile.color[fila_tile + (px - tx0) as usize] = color;
                }
            }
        }
    }
}

/// Pinta el medidor circular de ocho cuñas de salud centrado en `(cx, cy)`.
#[allow(clippy::too_many_arguments)]
fn pinta_pastel(
    tile: &mut TileBuffer,
    tx0: i32,
    ty0: i32,
    tx1: i32,
    ty1: i32,
    cx: i32,
    cy: i32,
    health_wedges: u8,
) {
    let ex0 = cx - RADIO_PASTEL_EXT;
    let ey0 = cy - RADIO_PASTEL_EXT;
    let ex1 = cx + RADIO_PASTEL_EXT + 1;
    let ey1 = cy + RADIO_PASTEL_EXT + 1;

    if ex1 <= tx0 || ex0 >= tx1 || ey1 <= ty0 || ey0 >= ty1 {
        return;
    }

    let cunas = health_wedges.min(8);
    let color_activo = match cunas {
        5..=8 => COLOR_CUNA_ALTA,
        3..=4 => COLOR_CUNA_MEDIA,
        1..=2 => COLOR_CUNA_BAJA,
        _ => COLOR_CUNA_VACIA,
    };

    let r_ext2 = RADIO_PASTEL_EXT * RADIO_PASTEL_EXT;
    let r_int2 = RADIO_PASTEL_INT * RADIO_PASTEL_INT;

    let x_ini = ex0.max(tx0);
    let x_fin = ex1.min(tx1);
    let y_ini = ey0.max(ty0);
    let y_fin = ey1.min(ty1);

    for py in y_ini..y_fin {
        let dy = py - cy;
        let dy2 = dy * dy;
        let fila_tile = ((py - ty0) as usize) * TILE_WIDTH;
        for px in x_ini..x_fin {
            let dx = px - cx;
            let r2 = dx * dx + dy2;
            if r2 > r_ext2 {
                continue;
            }

            let color = if r2 > r_int2 {
                COLOR_PASTEL_BISEL
            } else if r2 <= 4 {
                COLOR_PASTEL_CENTRO
            } else if octante_horario(dx, dy) < cunas {
                color_activo
            } else {
                COLOR_CUNA_VACIA
            };

            tile.color[fila_tile + (px - tx0) as usize] = color;
        }
    }
}

/// Clasifica un vector entero `(dx, dy) != (0, 0)` en uno de los 8 octantes horarios (`0..=7`),
/// arrancando a las 12 en punto (`dx == 0, dy < 0`) con intervalos semiabiertos `[inicio, fin)`
/// que garantizan simetría rotacional exacta de `90°` (`C_4`). Cero divisiones y cero flotantes.
#[inline]
#[must_use]
pub const fn octante_horario(dx: i32, dy: i32) -> u8 {
    if dx >= 0 && dy < 0 && dx < -dy {
        0
    } else if dx > 0 && dy < 0 {
        1
    } else if dx > 0 && dy >= 0 && dy < dx {
        2
    } else if dx > 0 && dy > 0 {
        3
    } else if dx <= 0 && dy > 0 && -dx < dy {
        4
    } else if dx < 0 && dy > 0 {
        5
    } else if dx < 0 && dy <= 0 && -dy < -dx {
        6
    } else {
        7
    }
}

/// Tabla de glifos `8×8` en `.rodata` (bit 7 = columna izquierda). `None` para espacios o códigos
/// no imprimibles.
const fn glifo_8x8(ch: u8) -> Option<[u8; 8]> {
    Some(match ch {
        b'0' => [0x7C, 0xC6, 0xCE, 0xD6, 0xE6, 0xC6, 0x7C, 0x00],
        b'1' => [0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E, 0x00],
        b'2' => [0x7C, 0xC6, 0x06, 0x3C, 0x60, 0xC6, 0xFE, 0x00],
        b'3' => [0x7C, 0xC6, 0x06, 0x3C, 0x06, 0xC6, 0x7C, 0x00],
        b'4' => [0x1C, 0x3C, 0x6C, 0xCC, 0xFE, 0x0C, 0x1E, 0x00],
        b'5' => [0xFE, 0xC0, 0xFC, 0x06, 0x06, 0xC6, 0x7C, 0x00],
        b'6' => [0x38, 0x60, 0xC0, 0xFC, 0xC6, 0xC6, 0x7C, 0x00],
        b'7' => [0xFE, 0xC6, 0x0C, 0x18, 0x30, 0x30, 0x30, 0x00],
        b'8' => [0x7C, 0xC6, 0xC6, 0x7C, 0xC6, 0xC6, 0x7C, 0x00],
        b'9' => [0x7C, 0xC6, 0xC6, 0x7E, 0x06, 0x0C, 0x78, 0x00],
        // En `src/game/hud.c` de SM64, `"*"` selecciona el glifo de cruz `×`.
        b'*' => [0x00, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x00, 0x00],
        b'-' => [0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00, 0x00],
        b'+' => [0x00, 0x18, 0x18, 0x7E, 0x18, 0x18, 0x00, 0x00],
        b':' => [0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00, 0x00],
        b'<' => [0x0C, 0x18, 0x30, 0x60, 0x30, 0x18, 0x0C, 0x00],
        b'>' => [0x60, 0x30, 0x18, 0x0C, 0x18, 0x30, 0x60, 0x00],
        b'/' => [0x06, 0x0C, 0x18, 0x30, 0x60, 0xC0, 0x80, 0x00],
        b'!' => [0x18, 0x3C, 0x3C, 0x18, 0x18, 0x00, 0x18, 0x00],
        b'?' => [0x7C, 0xC6, 0x0C, 0x18, 0x18, 0x00, 0x18, 0x00],
        b'.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x00],
        b'A' => [0x38, 0x6C, 0xC6, 0xFE, 0xC6, 0xC6, 0xC6, 0x00],
        b'B' => [0xFC, 0x66, 0x66, 0x7C, 0x66, 0x66, 0xFC, 0x00],
        b'C' => [0x3C, 0x66, 0xC0, 0xC0, 0xC0, 0x66, 0x3C, 0x00],
        b'D' => [0xF8, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0xF8, 0x00],
        b'E' => [0xFE, 0x62, 0x68, 0x78, 0x68, 0x62, 0xFE, 0x00],
        b'F' => [0xFE, 0x62, 0x68, 0x78, 0x68, 0x60, 0xF0, 0x00],
        b'G' => [0x3C, 0x66, 0xC0, 0xC0, 0xCE, 0x66, 0x3E, 0x00],
        b'H' => [0xC6, 0xC6, 0xC6, 0xFE, 0xC6, 0xC6, 0xC6, 0x00],
        b'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        b'J' => [0x1E, 0x0C, 0x0C, 0x0C, 0xCC, 0xCC, 0x78, 0x00],
        b'K' => [0xE6, 0x66, 0x6C, 0x78, 0x6C, 0x66, 0xE6, 0x00],
        b'L' => [0xF0, 0x60, 0x60, 0x60, 0x62, 0x66, 0xFE, 0x00],
        b'M' => [0xC6, 0xEE, 0xFE, 0xFE, 0xD6, 0xC6, 0xC6, 0x00],
        b'N' => [0xC6, 0xE6, 0xF6, 0xDE, 0xCE, 0xC6, 0xC6, 0x00],
        b'O' => [0x7C, 0xC6, 0xC6, 0xC6, 0xC6, 0xC6, 0x7C, 0x00],
        b'P' => [0xFC, 0x66, 0x66, 0x7C, 0x60, 0x60, 0xF0, 0x00],
        b'Q' => [0x7C, 0xC6, 0xC6, 0xC6, 0xD6, 0xDE, 0x7C, 0x0E],
        b'R' => [0xFC, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0xE6, 0x00],
        b'S' => [0x7C, 0xC6, 0x60, 0x38, 0x0C, 0xC6, 0x7C, 0x00],
        b'T' => [0x7E, 0x7E, 0x5A, 0x18, 0x18, 0x18, 0x3C, 0x00],
        b'U' => [0xC6, 0xC6, 0xC6, 0xC6, 0xC6, 0xC6, 0x7C, 0x00],
        b'V' => [0xC6, 0xC6, 0xC6, 0xC6, 0xC6, 0x6C, 0x38, 0x00],
        b'W' => [0xC6, 0xC6, 0xD6, 0xFE, 0xFE, 0xEE, 0xC6, 0x00],
        b'X' => [0xC6, 0xC6, 0x6C, 0x38, 0x6C, 0xC6, 0xC6, 0x00],
        b'Y' => [0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x3C, 0x00],
        b'Z' => [0xFE, 0xC6, 0x8C, 0x18, 0x32, 0x66, 0xFE, 0x00],
        b',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18, 0x30],
        b'\'' => [0x18, 0x18, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00],
        b'"' => [0x66, 0x66, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00],
        b'(' | b'[' => [0x18, 0x30, 0x60, 0x60, 0x60, 0x30, 0x18, 0x00],
        b')' | b']' => [0x60, 0x30, 0x18, 0x18, 0x18, 0x30, 0x60, 0x00],
        b'&' => [0x38, 0x6C, 0x38, 0x76, 0xDC, 0xCC, 0x76, 0x00],
        b'%' => [0xC6, 0xCC, 0x18, 0x30, 0x66, 0xC6, 0x00, 0x00],
        b'a' => [0x00, 0x00, 0x78, 0x0C, 0x7C, 0xCC, 0x76, 0x00],
        b'b' => [0xE0, 0x60, 0x7C, 0x66, 0x66, 0x66, 0xDC, 0x00],
        b'c' => [0x00, 0x00, 0x78, 0xCC, 0xC0, 0xCC, 0x78, 0x00],
        b'd' => [0x1C, 0x0C, 0x7C, 0xCC, 0xCC, 0xCC, 0x76, 0x00],
        b'e' => [0x00, 0x00, 0x78, 0xCC, 0xFC, 0xC0, 0x78, 0x00],
        b'f' => [0x38, 0x6C, 0x60, 0xF0, 0x60, 0x60, 0xF0, 0x00],
        b'g' => [0x00, 0x00, 0x76, 0xCC, 0xCC, 0x7C, 0x0C, 0xF8],
        b'h' => [0xE0, 0x60, 0x6C, 0x76, 0x66, 0x66, 0xE6, 0x00],
        b'i' => [0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C, 0x00],
        b'j' => [0x0C, 0x00, 0x1C, 0x0C, 0x0C, 0xCC, 0xCC, 0x78],
        b'k' => [0xE0, 0x60, 0x66, 0x6C, 0x78, 0x6C, 0xE6, 0x00],
        b'l' => [0x38, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        b'm' => [0x00, 0x00, 0xEC, 0xFE, 0xD6, 0xD6, 0xC6, 0x00],
        b'n' => [0x00, 0x00, 0xDC, 0x66, 0x66, 0x66, 0x66, 0x00],
        b'o' => [0x00, 0x00, 0x78, 0xCC, 0xCC, 0xCC, 0x78, 0x00],
        b'p' => [0x00, 0x00, 0xDC, 0x66, 0x66, 0x7C, 0x60, 0xF0],
        b'q' => [0x00, 0x00, 0x76, 0xCC, 0xCC, 0x7C, 0x0C, 0x1E],
        b'r' => [0x00, 0x00, 0xDC, 0x76, 0x60, 0x60, 0xF0, 0x00],
        b's' => [0x00, 0x00, 0x7C, 0xC0, 0x78, 0x0C, 0xF8, 0x00],
        b't' => [0x10, 0x30, 0x7C, 0x30, 0x30, 0x34, 0x18, 0x00],
        b'u' => [0x00, 0x00, 0xCC, 0xCC, 0xCC, 0xCC, 0x76, 0x00],
        b'v' => [0x00, 0x00, 0xC6, 0xC6, 0xC6, 0x6C, 0x38, 0x00],
        b'w' => [0x00, 0x00, 0xC6, 0xD6, 0xFE, 0xFE, 0x6C, 0x00],
        b'x' => [0x00, 0x00, 0xC6, 0x6C, 0x38, 0x6C, 0xC6, 0x00],
        b'y' => [0x00, 0x00, 0xCC, 0xCC, 0xCC, 0x7C, 0x0C, 0xF8],
        b'z' => [0x00, 0x00, 0xFC, 0x98, 0x30, 0x64, 0xFC, 0x00],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_ocho_octantes_cubren_el_anillo_de_forma_equitativa() {
        let mut cuentas = [0_usize; 8];
        for dy in -10..=10 {
            for dx in -10..=10 {
                let r2 = dx * dx + dy * dy;
                if r2 > 4 && r2 <= 64 {
                    let oct = octante_horario(dx, dy) as usize;
                    assert!(oct < 8);
                    cuentas[oct] += 1;
                }
            }
        }
        // En la red entera Z², los 4 octantes pares incluyen un semieje cardinal (24 px) y los 4
        // impares una semidiagonal (22 px): simetría rotacional C_4 exacta.
        assert_eq!(cuentas, [24, 22, 24, 22, 24, 22, 24, 22]);
    }

    #[test]
    fn el_pastel_cambia_de_color_segun_las_cunas_activas() {
        let cuenta_color = |wedges: u8, buscado: u16| -> usize {
            let mut tile = TileBuffer::new();
            tile.clear_color(0x0000);
            let mut hud = Hud2DList::new();
            hud.push(DrawElement2D::HealthPie {
                x: 40,
                y: 20,
                health_wedges: wedges,
            });
            composite_tile(&mut tile, 0, 0, &hud);
            tile.color.iter().filter(|&&c| c == buscado).count()
        };

        let lleno = cuenta_color(8, COLOR_CUNA_ALTA);
        let medio = cuenta_color(4, COLOR_CUNA_MEDIA);
        let critico = cuenta_color(1, COLOR_CUNA_BAJA);
        let muerto = cuenta_color(0, COLOR_CUNA_VACIA);

        assert!(lleno > medio && medio > critico && critico > 0);
        assert_eq!(
            muerto, lleno,
            "con 0 cuñas todo el anillo interior queda vacío"
        );
    }

    #[test]
    fn un_elemento_que_cruza_cuatro_tiles_se_recorta_sin_costura() {
        let mut hud = Hud2DList::new();
        // Centrado exactamente en la esquina común `(80, 40)` entre los tiles 0, 1, 3 y 4.
        hud.push(DrawElement2D::HealthPie {
            x: 80,
            y: 40,
            health_wedges: 7,
        });
        hud.push(DrawElement2D::Text {
            x: 76,
            y: 36,
            char_code: b'8',
            scale: 1,
        });

        // Referencia: todo dentro de un único tile en `(40, 20)`.
        let mut ref_hud = Hud2DList::new();
        ref_hud.push(DrawElement2D::HealthPie {
            x: 40,
            y: 20,
            health_wedges: 7,
        });
        ref_hud.push(DrawElement2D::Text {
            x: 36,
            y: 16,
            char_code: b'8',
            scale: 1,
        });
        let mut ref_tile = TileBuffer::new();
        ref_tile.clear_color(0x1234);
        composite_tile(&mut ref_tile, 0, 0, &ref_hud);
        let esperados = ref_tile.color.iter().filter(|&&c| c != 0x1234).count();

        // Suma de los 4 tiles que se reparten la esquina `(80, 40)`.
        let mut total_partido = 0;
        for &(tx, ty) in &[(0, 0), (80, 0), (0, 40), (80, 40)] {
            let mut tile = TileBuffer::new();
            tile.clear_color(0x1234);
            composite_tile(&mut tile, tx, ty, &hud);
            total_partido += tile.color.iter().filter(|&&c| c != 0x1234).count();
        }

        assert_eq!(
            total_partido, esperados,
            "el recorte entre cuatro tiles no debe perder ni duplicar ni un solo píxel"
        );
    }
}
