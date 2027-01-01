//! Extracción en Rust puro de texturas MIO0 y skyboxes panorámicos desde una ROM `.z64` US de SM64.
//!
//! - Mantiene `sm64/` 100 % de solo lectura (ADR-002): lee directamente `sm64/assets.json` y el
//!   fichero `Super Mario 64 (USA).z64` (o `.v64`/`.n64`, normalizando endianness en memoria).
//! - Si no hay ROM presente (p. ej. en GitHub Actions CI), devuelve `None` y el extractor conserva
//!   automáticamente la paleta cromática determinista sin ROM.
//! - Todas las texturas se decodifican a RGB565 nativo (`u16` little-endian) para lectura directa
//!   por XIP Flash en el ESP32-S3, codificando el recorte alfa con [`TRANSPARENT_TEXEL`].

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rm64_assets::{TextureDef, SKYBOX_DIM, SKYBOX_PIXELS, TRANSPARENT_TEXEL};

/// Los 10 fondos panorámicos en el orden exacto de `BACKGROUND_*` / `sSkyboxTextures[10]`
/// (`src/game/skybox.c:75-86`).
const NOMBRES_SKYBOX: [&str; 10] = [
    "textures/skyboxes/water.png", // 0: BACKGROUND_OCEAN_SKY (Bob, Castle Grounds, JRB)
    "textures/skyboxes/bitfs.png", // 1: BACKGROUND_FLAMING_SKY (LLL, BitFS)
    "textures/skyboxes/wdw.png",   // 2: BACKGROUND_UNDERWATER_CITY (WDW)
    "textures/skyboxes/cloud_floor.png", // 3: BACKGROUND_BELOW_CLOUDS (WF, TTM, TotWC)
    "textures/skyboxes/ccm.png",   // 4: BACKGROUND_SNOW_MOUNTAINS (CCM, SL)
    "textures/skyboxes/ssl.png",   // 5: BACKGROUND_DESERT (SSL)
    "textures/skyboxes/bbh.png",   // 6: BACKGROUND_HAUNTED (BBH, Courtyard)
    "textures/skyboxes/bidw.png",  // 7: BACKGROUND_GREEN_SKY (BitDW)
    "textures/skyboxes/clouds.png", // 8: BACKGROUND_ABOVE_CLOUDS (RR, WMotR)
    "textures/skyboxes/bits.png",  // 9: BACKGROUND_PURPLE_SKY (BitS)
];

/// Entrada individual de `sm64/assets.json` para la versión `"us"`.
#[derive(Clone, Debug)]
struct AssetEntry {
    width: u16,
    height: u16,
    size: usize,
    /// `Some(off)` si el recurso vive dentro de un segmento comprimido `MIO0` en `off`.
    mio0_offset: Option<usize>,
    /// Desplazamiento en bytes dentro del bloque descomprimido (o dentro de la ROM si `mio0_offset.is_none()`).
    inner_offset: usize,
    /// Formato deducido del sufijo antes de `.png` (`"rgba16"`, `"ia16"`, `"ia8"`, `"ia4"`, `"ia1"`).
    format: String,
}

/// Imagen decodificada lista para empaquetar en el [`rm64_assets::TextureAtlas`].
#[derive(Clone, Debug)]
struct DecodedTexture {
    width: u16,
    height: u16,
    offset_bytes: u32,
}

/// Constructor del atlas de texturas y skyboxes respaldado por la ROM US.
pub struct RomTextureBuilder {
    rom: Vec<u8>,
    assets: HashMap<String, AssetEntry>,
    mio0_cache: HashMap<usize, Vec<u8>>,
    /// Caché de píxeles ya volcados a `atlas_bytes` por ruta canónica en minúsculas.
    decoded_by_path: HashMap<String, DecodedTexture>,
    /// Caché de descriptores `(ruta_low, flags) -> tex_id`.
    defs_by_key: HashMap<(String, u16), u16>,
    /// Bytes crudos little-endian RGB565 acumulados para la sección `textures`.
    pub atlas_bytes: Vec<u8>,
    /// Tabla de descriptores [`TextureDef`] acumulados.
    pub tex_defs: Vec<TextureDef>,
    /// Píxeles RGB565 de los 10 skyboxes panorámicos (`10 * 128 * 128`).
    pub skyboxes: Vec<u16>,
}

impl RomTextureBuilder {
    /// Localiza automáticamente la ROM US de SM64 si existe en el entorno o directorio vecino.
    #[must_use]
    pub fn discover_rom_path(decomp: &Path, cli_override: Option<&Path>) -> Option<PathBuf> {
        if let Some(p) = cli_override {
            if p.is_file() {
                return Some(p.to_path_buf());
            }
        }
        if let Ok(env_p) = std::env::var("RM64_ROM_PATH") {
            let p = PathBuf::from(env_p);
            if p.is_file() {
                return Some(p);
            }
        }

        let mut candidatos = vec![
            decomp.join("baserom.us.z64"),
            decomp.join("Super Mario 64 (USA).z64"),
        ];
        if let Some(parent) = decomp.parent() {
            candidatos.push(parent.join("Super Mario 64 (USA).z64"));
            candidatos.push(parent.join("baserom.us.z64"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidatos.push(cwd.join("Super Mario 64 (USA).z64"));
            candidatos.push(cwd.join("../Super Mario 64 (USA).z64"));
        }

        candidatos.into_iter().find(|p| p.is_file())
    }

    /// Carga la ROM y el índice `assets.json` de `decomp`, extrayendo además los 10 skyboxes.
    pub fn load(decomp: &Path, rom_path: &Path) -> Option<Self> {
        let raw_rom = std::fs::read(rom_path).ok()?;
        let rom = normalize_n64_rom_endian(raw_rom)?;
        let assets_json = std::fs::read_to_string(decomp.join("assets.json")).ok()?;
        let assets = parse_assets_json(&assets_json);
        if assets.is_empty() {
            return None;
        }

        let mut builder = Self {
            rom,
            assets,
            mio0_cache: HashMap::new(),
            decoded_by_path: HashMap::new(),
            defs_by_key: HashMap::new(),
            atlas_bytes: Vec::with_capacity(1_400_000),
            tex_defs: Vec::with_capacity(640),
            skyboxes: Vec::new(),
        };
        builder.extract_all_skyboxes();
        builder.preload_hud_sprites();
        Some(builder)
    }

    /// Precarga en las ranuras canónicas `0..hud_tex::COUNT` de `tex_defs` los 36 sprites `RGBA16`
    /// originales del HUD (`segment2`), medidor `POWER` (`actors/power_meter`) y burbuja especular
    /// (`actors/bubble/bubble.rgba16`) para composición 2D directa desde PSRAM Octal / XIP Flash.
    fn preload_hud_sprites(&mut self) {
        let clamp = rm64_assets::tex_flags::CLAMP_S | rm64_assets::tex_flags::CLAMP_T;
        for &path in &rm64_assets::hud_tex::PATHS {
            let _ = self.resolve_texture(path, clamp);
        }
    }

    /// Bytes de la ROM normalizada big-endian `.z64` ya cargada en memoria.
    #[must_use]
    pub fn rom_bytes(&self) -> &[u8] {
        &self.rom
    }

    /// Extrae los bytes crudos descomprimidos de cualquier recurso de `assets.json` (`.png` o `.bin`).
    pub fn extract_named_bytes(&mut self, asset_key: &str) -> Option<Vec<u8>> {
        let key = asset_key.trim().to_ascii_lowercase();
        let entry = self.assets.get(&key)?.clone();
        self.extract_entry_bytes(&entry)
    }

    /// Asegura que la textura identificada por su ruta `#include` (`"levels/bob/0.rgba16.inc.c"`)
    /// esté decodificada en el atlas y devuelve su índice [`TextureDef`] con `flags`.
    pub fn resolve_texture(&mut self, include_path: &str, flags: u16) -> Option<u16> {
        self.resolve_texture_subblock(include_path, 0, 0, 0, flags)
    }

    /// Igual que [`RomTextureBuilder::resolve_texture`], soportando además sub-bloques con
    /// desplazamiento en bytes (`(u8*)sym + 0x1000`, p. ej. mitades `64×32` de `bowser_flame` o `impact_smoke`).
    pub fn resolve_texture_subblock(
        &mut self,
        include_path: &str,
        byte_offset: u32,
        sub_w: u16,
        sub_h: u16,
        flags: u16,
    ) -> Option<u16> {
        let png_key = include_to_png_key(include_path);
        let entry = self.assets.get(&png_key)?.clone();
        if entry.width == 0 || entry.height == 0 {
            return None;
        }
        // Manda la forma que declara el modelo, no la del PNG: los datos son una tira de texels y
        // la reja de BitFS, guardada como 32x64, se dibuja como 64x32. Si no cabe, la del PNG.
        let texels = u32::from(sub_w) * u32::from(sub_h);
        let cabe = texels > 0 && texels <= u32::from(entry.width) * u32::from(entry.height);
        let (target_w, target_h) = if cabe {
            (sub_w, sub_h)
        } else {
            (entry.width, entry.height)
        };
        let sub_key = if byte_offset == 0 && target_w == entry.width && target_h == entry.height {
            png_key.clone()
        } else {
            format!("{png_key}@{byte_offset}:{target_w}x{target_h}")
        };
        let cache_key = (sub_key.clone(), flags);
        if let Some(&id) = self.defs_by_key.get(&cache_key) {
            return Some(id);
        }

        let decoded = if let Some(d) = self.decoded_by_path.get(&sub_key) {
            d.clone()
        } else {
            let raw = self.extract_entry_bytes(&entry)?;
            let off = byte_offset as usize;
            let slice = raw.get(off..)?;
            let texels = decode_n64_texture(slice, target_w, target_h, &entry.format)?;
            let offset_bytes = u32::try_from(self.atlas_bytes.len()).ok()?;
            for px in texels {
                self.atlas_bytes.extend_from_slice(&px.to_le_bytes());
            }
            let dec = DecodedTexture {
                width: target_w,
                height: target_h,
                offset_bytes,
            };
            self.decoded_by_path.insert(sub_key, dec.clone());
            dec
        };

        let id = u16::try_from(self.tex_defs.len()).ok()?;
        // 0x0FFF se reserva como centinela de 12 bits en `TriUv`.
        if id >= TextureDef::PACKED_SIN_TEXTURA {
            return None;
        }
        self.tex_defs.push(TextureDef {
            offset: decoded.offset_bytes,
            width: decoded.width,
            height: decoded.height,
            flags,
            _pad: 0,
        });
        self.defs_by_key.insert(cache_key, id);
        Some(id)
    }

    /// Extrae el bloque crudo de bytes de una entrada de `assets.json`, cacheando segmentos MIO0.
    fn extract_entry_bytes(&mut self, entry: &AssetEntry) -> Option<Vec<u8>> {
        if let Some(mio0_off) = entry.mio0_offset {
            if !self.mio0_cache.contains_key(&mio0_off) {
                let slice = self.rom.get(mio0_off..)?;
                let decomp = mio0_decompress(slice)?;
                self.mio0_cache.insert(mio0_off, decomp);
            }
            let block = self.mio0_cache.get(&mio0_off)?;
            // Los skyboxes ocupan el segmento MIO0 entero (`inner_offset == 0`, `width == 0`), y
            // en `sm64/assets.json` `bitfs.png` anota el tamaño japonés (102 720 B, 50 tiles)
            // mientras que en la ROM US el bloque MIO0 descomprime 100 672 B (49 tiles).
            if entry.inner_offset == 0 && entry.width == 0 && entry.height == 0 {
                let take = if entry.size > 0 && entry.size <= block.len() {
                    entry.size
                } else {
                    block.len()
                };
                return Some(block[..take].to_vec());
            }
            let end = entry.inner_offset.checked_add(entry.size)?;
            Some(block.get(entry.inner_offset..end)?.to_vec())
        } else {
            let end = entry.inner_offset.checked_add(entry.size)?;
            Some(self.rom.get(entry.inner_offset..end)?.to_vec())
        }
    }

    /// Reconstruye los 10 skyboxes panorámicos de SM64 (`248×248` -> `128×128` RGB565).
    fn extract_all_skyboxes(&mut self) {
        let mut todos = Vec::with_capacity(NOMBRES_SKYBOX.len() * SKYBOX_PIXELS);
        for nombre in NOMBRES_SKYBOX {
            let Some(entry) = self.assets.get(nombre).cloned() else {
                self.skyboxes.clear();
                return;
            };
            let Some(raw) = self.extract_entry_bytes(&entry) else {
                self.skyboxes.clear();
                return;
            };
            let Some(pano) = decode_skybox_128x128(&raw) else {
                self.skyboxes.clear();
                return;
            };
            todos.extend_from_slice(&pano);
        }
        self.skyboxes = todos;
    }
}

/// Normaliza imágenes `.z64` (big-endian), `.v64` (byte-swapped 16b) y `.n64` (little-endian 32b)
/// al orden nativo big-endian `.z64` de N64 (`0x80, 0x37, 0x12, 0x40`).
#[must_use]
pub fn normalize_n64_rom_endian(mut rom: Vec<u8>) -> Option<Vec<u8>> {
    if rom.len() < 0x1000 || !rom.len().is_multiple_of(4) {
        return None;
    }
    match [rom[0], rom[1], rom[2], rom[3]] {
        [0x80, 0x37, 0x12, 0x40] => Some(rom),
        [0x37, 0x80, 0x40, 0x12] => {
            for par in rom.as_chunks_mut::<2>().0 {
                par.swap(0, 1);
            }
            Some(rom)
        }
        [0x40, 0x12, 0x37, 0x80] => {
            for palabra in rom.as_chunks_mut::<4>().0 {
                palabra.reverse();
            }
            Some(rom)
        }
        _ => None,
    }
}

/// Descompresor `MIO0` en Rust puro idéntico a `tools/sm64tools/libmio0.c:mio0_decode`.
#[must_use]
pub fn mio0_decompress(src: &[u8]) -> Option<Vec<u8>> {
    if src.len() < 16 || &src[0..4] != b"MIO0" {
        return None;
    }
    let dest_size = u32::from_be_bytes([src[4], src[5], src[6], src[7]]) as usize;
    let comp_offset = u32::from_be_bytes([src[8], src[9], src[10], src[11]]) as usize;
    let uncomp_offset = u32::from_be_bytes([src[12], src[13], src[14], src[15]]) as usize;
    if dest_size == 0 || dest_size > 16 * 1024 * 1024 {
        return None;
    }

    let mut out = Vec::with_capacity(dest_size);
    let mut bit_idx = 0_usize;
    let mut comp_idx = 0_usize;
    let mut uncomp_idx = 0_usize;

    while out.len() < dest_size {
        let ctrl_byte = *src.get(16 + (bit_idx / 8))?;
        let es_literal = (ctrl_byte & (1 << (7 - (bit_idx % 8)))) != 0;
        bit_idx += 1;

        if es_literal {
            let b = *src.get(uncomp_offset + uncomp_idx)?;
            uncomp_idx += 1;
            out.push(b);
        } else {
            let b0 = *src.get(comp_offset + comp_idx)?;
            let b1 = *src.get(comp_offset + comp_idx + 1)?;
            comp_idx += 2;
            let length = usize::from((b0 & 0xF0) >> 4) + 3;
            let dist = (usize::from(b0 & 0x0F) << 8) + usize::from(b1) + 1;
            if dist > out.len() {
                return None;
            }
            for _ in 0..length {
                if out.len() >= dest_size {
                    break;
                }
                let prev = out[out.len() - dist];
                out.push(prev);
            }
        }
    }

    Some(out)
}

/// Convierte una ruta `#include` de C (`"levels/bob/0.rgba16.inc.c"`) a su clave en minúsculas de
/// `assets.json` (`"levels/bob/0.rgba16.png"`).
fn include_to_png_key(include_path: &str) -> String {
    let limpia = include_path.trim().trim_matches('"').to_ascii_lowercase();
    if let Some(base) = limpia.strip_suffix(".inc.c") {
        format!("{base}.png")
    } else {
        limpia
    }
}

/// Empaqueta un color RGB8 opaco evitando colisionar con [`TRANSPARENT_TEXEL`].
#[inline]
fn pack_opaque_rgb565(r8: u8, g8: u8, b8: u8) -> u16 {
    let c = ((u16::from(r8 >> 3)) << 11) | ((u16::from(g8 >> 2)) << 5) | u16::from(b8 >> 3);
    if c == TRANSPARENT_TEXEL {
        0x0000
    } else {
        c
    }
}

/// Decodifica una textura cruda de N64 (`rgba16`, `ia16`, `ia8`, `ia4`, `ia1`) a RGB565 + recorte.
#[must_use]
pub fn decode_n64_texture(raw: &[u8], width: u16, height: u16, format: &str) -> Option<Vec<u16>> {
    let total = usize::from(width) * usize::from(height);
    let mut out = Vec::with_capacity(total);

    match format {
        "rgba16" => {
            if raw.len() < total * 2 {
                return None;
            }
            for i in 0..total {
                let hi = raw[i * 2];
                let lo = raw[i * 2 + 1];
                if (lo & 0x01) == 0 {
                    out.push(TRANSPARENT_TEXEL);
                } else {
                    let r5 = u16::from((hi & 0xF8) >> 3);
                    let g5 = u16::from(((hi & 0x07) << 2) | ((lo & 0xC0) >> 6));
                    let b5 = u16::from((lo & 0x3E) >> 1);
                    let g6 = (g5 << 1) | (g5 >> 4);
                    // `g6` nunca vale 1 (`g5=0 -> 0`, `g5=1 -> 2`), por lo que jamás colisiona
                    // con `TRANSPARENT_TEXEL` (`0x0020`).
                    out.push((r5 << 11) | (g6 << 5) | b5);
                }
            }
        }
        "ia16" => {
            if raw.len() < total * 2 {
                return None;
            }
            let w_usize = usize::from(width.max(1));
            for i in 0..total {
                let intensity = raw[i * 2];
                let alpha = raw[i * 2 + 1];
                let x = i % w_usize;
                let y = i / w_usize;
                // Trama ordenada Bayer 4×4 sobre la máscara de alfa para preservar halos suaves en
                // llamas, humo, sombras circulares y niebla sin anillos duros (`TEX-02`).
                if !ia_alpha_passes_bayer(alpha, x, y) {
                    out.push(TRANSPARENT_TEXEL);
                } else {
                    out.push(pack_opaque_rgb565(intensity, intensity, intensity));
                }
            }
        }
        "ia8" => {
            if raw.len() < total {
                return None;
            }
            let w_usize = usize::from(width.max(1));
            for (i, &b) in raw[..total].iter().enumerate() {
                let intensity = ((b & 0xF0) >> 4) * 0x11;
                let alpha = (b & 0x0F) * 0x11;
                let x = i % w_usize;
                let y = i / w_usize;
                if !ia_alpha_passes_bayer(alpha, x, y) {
                    out.push(TRANSPARENT_TEXEL);
                } else {
                    out.push(pack_opaque_rgb565(intensity, intensity, intensity));
                }
            }
        }
        "ia4" => {
            if raw.len() * 2 < total {
                return None;
            }
            for i in 0..total {
                let nib = if i % 2 == 0 {
                    raw[i / 2] >> 4
                } else {
                    raw[i / 2] & 0x0F
                };
                if (nib & 0x01) == 0 {
                    out.push(TRANSPARENT_TEXEL);
                } else {
                    let intensity = ((nib >> 1) & 0x07) * 0x24;
                    out.push(pack_opaque_rgb565(intensity, intensity, intensity));
                }
            }
        }
        "ia1" => {
            if raw.len() * 8 < total {
                return None;
            }
            for i in 0..total {
                let bit = (raw[i / 8] >> (7 - (i % 8))) & 1;
                if bit == 0 {
                    out.push(TRANSPARENT_TEXEL);
                } else {
                    out.push(0xFFFF);
                }
            }
        }
        _ => return None,
    }

    Some(out)
}

#[inline]
fn ia_alpha_passes_bayer(alpha: u8, x: usize, y: usize) -> bool {
    const BAYER_4X4: [u8; 16] = [
        0, 8, 2, 10, //
        12, 4, 14, 6, //
        3, 11, 1, 9, //
        15, 7, 13, 5,
    ];
    if alpha < 16 {
        return false;
    }
    if alpha >= 240 {
        return true;
    }
    let threshold = (BAYER_4X4[((y & 3) << 2) | (x & 3)] + 1) * 15;
    alpha >= threshold
}

/// Reconstruye un skybox de SM64 (`combine_skybox` en `tools/skyconv.c:363-416`: hasta 64 tiles
/// `32×32` `RGBA16` + 80 punteros big-endian `u32` formando una imagen continua de `248×248`) y lo
/// remuestrea a `128×128` RGB565 para indexado con máscara de bits en el ESP32-S3.
fn decode_skybox_128x128(raw: &[u8]) -> Option<Vec<u16>> {
    const TABLE_BYTES: usize = 8 * 10 * 4;
    const TILE_BYTES: usize = 32 * 32 * 2;
    if raw.len() < TABLE_BYTES + TILE_BYTES {
        return None;
    }
    let table_offset = raw.len() - TABLE_BYTES;
    if !table_offset.is_multiple_of(TILE_BYTES) {
        return None;
    }
    let num_tiles = table_offset / TILE_BYTES;

    let mut ptrs = [0_u32; 80];
    for (i, chunk) in raw[table_offset..].as_chunks::<4>().0.iter().enumerate() {
        ptrs[i] = u32::from_be_bytes(*chunk);
    }
    let base = *ptrs.iter().min()?;

    // Panorama continuo de `248 × 248` (`8 × 31` por `8 × 31`), omitiendo la fila/columna 32 de
    // solape de bilineal del N64 tal como hace `skyconv.c`.
    const FULL: usize = 8 * 31;
    let mut pano = vec![0_u16; FULL * FULL];
    for row in 0..8_usize {
        for col in 0..8_usize {
            let rel = ptrs[row * 10 + col].wrapping_sub(base) as usize;
            let tile_idx = rel / TILE_BYTES;
            if tile_idx >= num_tiles {
                return None;
            }
            let tile_raw = &raw[tile_idx * TILE_BYTES..(tile_idx + 1) * TILE_BYTES];
            for y in 0..31_usize {
                for x in 0..31_usize {
                    let off = (y * 32 + x) * 2;
                    let hi = tile_raw[off];
                    let lo = tile_raw[off + 1];
                    let r5 = u16::from((hi & 0xF8) >> 3);
                    let g5 = u16::from(((hi & 0x07) << 2) | ((lo & 0xC0) >> 6));
                    let b5 = u16::from((lo & 0x3E) >> 1);
                    let g6 = (g5 << 1) | (g5 >> 4);
                    pano[(row * 31 + y) * FULL + (col * 31 + x)] = (r5 << 11) | (g6 << 5) | b5;
                }
            }
        }
    }

    let mut out = Vec::with_capacity(SKYBOX_PIXELS);
    for y in 0..SKYBOX_DIM {
        let sy = (y * FULL) / SKYBOX_DIM;
        for x in 0..SKYBOX_DIM {
            let sx = (x * FULL) / SKYBOX_DIM;
            out.push(pano[sy * FULL + sx]);
        }
    }
    Some(out)
}

/// Parsea las entradas `.png` de `sm64/assets.json` para `"us"` sin dependencias externas.
fn parse_assets_json(src: &str) -> HashMap<String, AssetEntry> {
    let mut map = HashMap::new();
    for line in src.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix('"') else {
            continue;
        };
        let Some((key, after_key)) = rest.split_once("\":") else {
            continue;
        };
        if key.starts_with('@') || !(key.ends_with(".png") || key.ends_with(".bin")) {
            continue;
        }
        let Some(open_arr) = after_key.find('[') else {
            continue;
        };
        let body = &after_key[open_arr + 1..];
        let Some((nums_part, locs_part)) = body.split_once('{') else {
            continue;
        };
        let nums: Vec<usize> = nums_part
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<usize>().ok())
            .collect();
        let (width, height, size) = match nums.as_slice() {
            [w, h, sz] => (*w as u16, *h as u16, *sz),
            [sz] => (0, 0, *sz), // Skyboxes y pantallas `cake` no traen `[w, h]` delante.
            _ => continue,
        };

        let Some(us_pos) = locs_part.find("\"us\":") else {
            continue;
        };
        let after_us = &locs_part[us_pos + 5..];
        let Some(us_open) = after_us.find('[') else {
            continue;
        };
        let after_open = &after_us[us_open + 1..];
        let Some(us_close) = after_open.find(']') else {
            continue;
        };
        let offsets: Vec<usize> = after_open[..us_close]
            .split(',')
            .filter_map(|s| s.trim().parse::<usize>().ok())
            .collect();
        let (mio0_offset, inner_offset) = match offsets.as_slice() {
            [off] => (None, *off),
            [mio0, off] => (Some(*mio0), *off),
            _ => continue,
        };

        let format = key
            .split('.')
            .nth_back(1)
            .unwrap_or("")
            .to_ascii_lowercase();
        map.insert(
            key.to_ascii_lowercase(),
            AssetEntry {
                width,
                height,
                size,
                mio0_offset,
                inner_offset,
                format,
            },
        );
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mio0_descomprime_literales_y_referencias_hacia_atras() {
        // Cabecera MIO0: dest_size = 7 ("ABABABA"), comp_offset = 20, uncomp_offset = 22.
        // Bits de control: 1 (literal 'A'), 1 (literal 'B'), 0 (copia len=5, dist=2 -> "ABABA").
        let mut blob = Vec::new();
        blob.extend_from_slice(b"MIO0");
        blob.extend_from_slice(&7_u32.to_be_bytes());
        blob.extend_from_slice(&20_u32.to_be_bytes());
        blob.extend_from_slice(&22_u32.to_be_bytes());
        // Control bits: 0b1100_0000
        blob.extend_from_slice(&[0xC0, 0x00, 0x00, 0x00]);
        // Par comprimido en offset 20: length = 5 -> (5 - 3) << 4 = 0x20, dist = 2 -> (2 - 1) = 1.
        blob.extend_from_slice(&[0x20, 0x01]);
        // Literales en offset 22: "AB"
        blob.extend_from_slice(b"AB");

        let out = mio0_decompress(&blob).expect("MIO0 válido");
        assert_eq!(out, b"ABABABA");
    }

    #[test]
    fn rgba16_codifica_opacos_en_rgb565_y_transparentes_en_centinela() {
        // Píxel 0: Rojo puro opaco (R=31, G=0, B=0, A=1) -> 0xF801 big-endian
        // Píxel 1: Transparente (A=0) -> 0xF800 big-endian
        let raw = [0xF8, 0x01, 0xF8, 0x00];
        let dec = decode_n64_texture(&raw, 2, 1, "rgba16").expect("decodifica");
        assert_eq!(dec[0], 0xF800);
        assert_eq!(dec[1], TRANSPARENT_TEXEL);
        assert_ne!(dec[0], TRANSPARENT_TEXEL);
    }

    #[test]
    fn parsea_entradas_de_assets_json_con_y_sin_mio0() {
        let json = r#"{
"actors/mario/mario_logo.rgba16.png": [32,32,2048,{"jp":[1125200,6288],"us":[1132368,6288]}],
"textures/skyboxes/water.png": [131392,{"us":[1396192,0]}],
"textures/ipl3_raw/ipl3_font_00.ia1.png": [13,14,23,{"us":[2928]}],
}"#;
        let map = parse_assets_json(json);
        let logo = map.get("actors/mario/mario_logo.rgba16.png").unwrap();
        assert_eq!((logo.width, logo.height, logo.size), (32, 32, 2048));
        assert_eq!(logo.mio0_offset, Some(1_132_368));
        assert_eq!(logo.inner_offset, 6_288);
        assert_eq!(logo.format, "rgba16");

        let sky = map.get("textures/skyboxes/water.png").unwrap();
        assert_eq!(sky.size, 131_392);
        assert_eq!(sky.mio0_offset, Some(1_396_192));
    }
}
