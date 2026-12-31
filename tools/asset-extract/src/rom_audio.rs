//! Extractor en Rust puro del banco de audio N64 original (`@sound ctl us`, `@sound tbl us` y las
//! `34` secuencias musicales `.m64` US) desde `Super Mario 64 (USA).z64`.
//!
//! - Sin ROM presente (p. ej. CI), devuelve `None` y el motor usa su sintetizador procedural.
//! - Con ROM US, extrae todos los instrumentos melódicos, tambores de percusión, voces de Mario
//!   (Charles Martinet) y efectos de sonido deduplicando las tramas VADPCM de 9 bytes en un único
//!   bloque compacto `audio_tbl` zero-copy.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use rm64_assets::{SeqEntry, VadpcmInstrument};

const TYPE_CTL: u16 = 1;
const TYPE_TBL: u16 = 2;

/// Datos de audio extraídos de la ROM US listos para serializar en `BlobHeader` v3.
#[derive(Default)]
pub struct RomAudioData {
    pub instruments: Vec<VadpcmInstrument>,
    pub sequences: Vec<SeqEntry>,
    pub seq_data: Vec<u8>,
    pub audio_tbl: Vec<u8>,
}

#[derive(Clone, Copy)]
struct RawSpan {
    offset: usize,
    size: usize,
}

/// Extrae `@sound ctl us`, `@sound tbl us` deduplicado y las secuencias `.m64` US (`0x00..=0x22`).
#[must_use]
pub fn extract_rom_audio(decomp: &Path, rom: &[u8]) -> Option<RomAudioData> {
    let assets_json = std::fs::read_to_string(decomp.join("assets.json")).ok()?;
    let seqs_json = std::fs::read_to_string(decomp.join("sound/sequences.json")).ok()?;

    let spans = parse_audio_spans_from_assets_json(&assets_json);
    let ctl_span = *spans.get("@sound ctl us")?;
    let tbl_span = *spans.get("@sound tbl us")?;

    let ctl_data = rom.get(ctl_span.offset..ctl_span.offset.checked_add(ctl_span.size)?)?;
    let tbl_data = rom.get(tbl_span.offset..tbl_span.offset.checked_add(tbl_span.size)?)?;

    let ctl_entries = parse_seqfile(ctl_data, TYPE_CTL)?;
    let tbl_entries = parse_seqfile(tbl_data, TYPE_TBL)?;
    if ctl_entries.len() != tbl_entries.len() {
        return None;
    }

    let mut dedup_map: HashMap<(usize, usize), u32> = HashMap::new();
    let mut audio_tbl: Vec<u8> = Vec::with_capacity(1_550_000);
    let mut instruments: Vec<VadpcmInstrument> = Vec::with_capacity(720);

    for (bank_idx, (&(ctl_off, ctl_len), &(tbl_off, tbl_len))) in
        ctl_entries.iter().zip(tbl_entries.iter()).enumerate()
    {
        let Ok(bank_id) = u8::try_from(bank_idx) else {
            break;
        };
        let entry = ctl_data.get(ctl_off..ctl_off.checked_add(ctl_len)?)?;
        let sample_bank = tbl_data.get(tbl_off..tbl_off.checked_add(tbl_len)?)?;
        if entry.len() < 20 {
            continue;
        }

        let num_instruments = read_be_u32(entry, 0)? as usize;
        let num_drums = read_be_u32(entry, 4)? as usize;
        let bank_body = &entry[16..];

        // 1. Instrumentos melódicos / SFX (`inst_id = 0..num_instruments`).
        for inst_idx in 0..num_instruments.min(127) {
            let ptr_off = 4 + inst_idx * 4;
            let Some(inst_addr) = read_be_u32(bank_body, ptr_off).map(|v| v as usize) else {
                continue;
            };
            if inst_addr == 0 {
                continue;
            }
            let Some(inst_bytes) = bank_body.get(inst_addr..inst_addr + 32) else {
                continue;
            };
            let range_lo = inst_bytes[1];
            let range_hi = inst_bytes[2];
            let release_rate = inst_bytes[3];

            let sound_lo = parse_sound(&inst_bytes[8..16]);
            let sound_med = parse_sound(&inst_bytes[16..24]);
            let sound_hi = parse_sound(&inst_bytes[24..32]);

            let lo_max = if sound_lo.is_some() && range_lo > 0 {
                range_lo.saturating_sub(1)
            } else {
                0
            };
            let med_min = if sound_lo.is_some() && range_lo > 0 {
                range_lo
            } else {
                0
            };
            let med_max = if sound_hi.is_some() && range_hi < 127 {
                range_hi
            } else {
                127
            };

            if let Some((s_addr, tuning)) = sound_lo {
                if range_lo > 0 {
                    if let Some(vi) = build_vadpcm_zone(
                        bank_id,
                        inst_idx as u8,
                        0,
                        lo_max,
                        release_rate,
                        64,
                        s_addr,
                        tuning,
                        bank_body,
                        tbl_off,
                        sample_bank,
                        &mut dedup_map,
                        &mut audio_tbl,
                    ) {
                        instruments.push(vi);
                    }
                }
            }
            if let Some((s_addr, tuning)) = sound_med {
                if let Some(vi) = build_vadpcm_zone(
                    bank_id,
                    inst_idx as u8,
                    med_min,
                    med_max,
                    release_rate,
                    64,
                    s_addr,
                    tuning,
                    bank_body,
                    tbl_off,
                    sample_bank,
                    &mut dedup_map,
                    &mut audio_tbl,
                ) {
                    instruments.push(vi);
                }
            }
            if let Some((s_addr, tuning)) = sound_hi {
                if range_hi < 127 {
                    if let Some(vi) = build_vadpcm_zone(
                        bank_id,
                        inst_idx as u8,
                        range_hi.saturating_add(1),
                        127,
                        release_rate,
                        64,
                        s_addr,
                        tuning,
                        bank_body,
                        tbl_off,
                        sample_bank,
                        &mut dedup_map,
                        &mut audio_tbl,
                    ) {
                        instruments.push(vi);
                    }
                }
            }
        }

        // 2. Percusión (`inst_id = 0x80 | drum_idx`).
        let drum_base = read_be_u32(bank_body, 0).unwrap_or(0) as usize;
        if num_drums > 0 && drum_base > 0 {
            for drum_idx in 0..num_drums.min(64) {
                let Some(drum_addr) =
                    read_be_u32(bank_body, drum_base + drum_idx * 4).map(|v| v as usize)
                else {
                    continue;
                };
                if drum_addr == 0 {
                    continue;
                }
                let Some(drum_bytes) = bank_body.get(drum_addr..drum_addr + 16) else {
                    continue;
                };
                let release_rate = drum_bytes[0];
                let pan = drum_bytes[1].min(127);
                let Some((s_addr, tuning)) = parse_sound(&drum_bytes[4..12]) else {
                    continue;
                };
                if let Some(vi) = build_vadpcm_zone(
                    bank_id,
                    0x80 | (drum_idx as u8),
                    drum_idx as u8,
                    drum_idx as u8,
                    release_rate,
                    pan,
                    s_addr,
                    tuning,
                    bank_body,
                    tbl_off,
                    sample_bank,
                    &mut dedup_map,
                    &mut audio_tbl,
                ) {
                    instruments.push(vi);
                }
            }
        }
    }

    // Ordenamos por `(bank_id, inst_id, key_lo)` para búsqueda binaria instantánea en tiempo real.
    instruments.sort_by_key(|i| (i.bank_id, i.inst_id, i.key_lo));

    // 3. Secuencias `.m64` US (`0x00..=0x22`, 35 ranuras con `0x00` reservado al reproductor SFX).
    let bank_map = parse_sequence_banks_json(&seqs_json);
    let mut sequences = vec![
        SeqEntry {
            offset: 0,
            len: 0,
            primary_bank: 0xFF,
            secondary_bank: 0xFF,
            _pad: 0,
        };
        0x23
    ];
    let mut seq_data = Vec::with_capacity(102_400);

    for (key, span) in &spans {
        let Some(rest) = key.strip_prefix("sound/sequences/us/") else {
            continue;
        };
        if !rest.ends_with(".m64") || rest.len() < 3 {
            continue;
        }
        let Ok(seq_id) = usize::from_str_radix(&rest[..2], 16) else {
            continue;
        };
        if seq_id >= sequences.len() {
            continue;
        }
        let Some(bytes) = rom.get(span.offset..span.offset.checked_add(span.size)?) else {
            continue;
        };
        let (primary_bank, secondary_bank) =
            bank_map.get(&(seq_id as u8)).copied().unwrap_or((0, 0xFF));
        let off = seq_data.len() as u32;
        seq_data.extend_from_slice(bytes);
        sequences[seq_id] = SeqEntry {
            offset: off,
            len: bytes.len() as u32,
            primary_bank,
            secondary_bank,
            _pad: 0,
        };
    }

    Some(RomAudioData {
        instruments,
        sequences,
        seq_data,
        audio_tbl,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_vadpcm_zone(
    bank_id: u8,
    inst_id: u8,
    key_lo: u8,
    key_hi: u8,
    release_rate: u8,
    pan: u8,
    sample_struct_addr: usize,
    tuning: f32,
    bank_body: &[u8],
    tbl_bank_off: usize,
    sample_bank: &[u8],
    dedup_map: &mut HashMap<(usize, usize), u32>,
    audio_tbl: &mut Vec<u8>,
) -> Option<VadpcmInstrument> {
    let sample_bytes_hdr = bank_body.get(sample_struct_addr..sample_struct_addr + 20)?;
    let raw_addr = read_be_u32(sample_bytes_hdr, 4)? as usize;
    let loop_addr = read_be_u32(sample_bytes_hdr, 8)? as usize;
    let book_addr = read_be_u32(sample_bytes_hdr, 12)? as usize;
    let mut sample_size = read_be_u32(sample_bytes_hdr, 16)? as usize;
    if sample_size < 9 {
        return None;
    }
    // En `@sound ctl us`, `sampleSize` es múltiplo de 2 (`0` o `1` mod 9 por relleno par).
    sample_size -= sample_size % 9;
    if sample_size == 0 {
        return None;
    }

    let loop_hdr = bank_body.get(loop_addr..loop_addr + 16)?;
    let loop_start = read_be_u32(loop_hdr, 0)?;
    let loop_end = read_be_u32(loop_hdr, 4)?;
    let loop_count = read_be_i32(loop_hdr, 8)?;

    let book_hdr = bank_body.get(book_addr..book_addr + 8 + 64)?;
    let order = read_be_i32(book_hdr, 0)?;
    let npredictors = read_be_i32(book_hdr, 4)?;
    if order != 2 || npredictors != 2 {
        return None;
    }
    let mut book = [0_i16; 32];
    for (idx, slot) in book.iter_mut().enumerate() {
        let off = 8 + idx * 2;
        *slot = i16::from_be_bytes([book_hdr[off], book_hdr[off + 1]]);
    }

    let raw_frames = sample_bank.get(raw_addr..raw_addr.checked_add(sample_size)?)?;
    let dedup_key = (tbl_bank_off + raw_addr, sample_size);
    let tbl_offset = if let Some(&existing) = dedup_map.get(&dedup_key) {
        existing
    } else {
        let off = u32::try_from(audio_tbl.len()).ok()?;
        audio_tbl.extend_from_slice(raw_frames);
        dedup_map.insert(dedup_key, off);
        off
    };

    let tuning_q16 = (tuning.clamp(0.05, 8.0) * 65536.0) as u32;

    Some(VadpcmInstrument {
        bank_id,
        inst_id,
        key_lo,
        key_hi,
        release_rate,
        pan,
        _pad: 0,
        tbl_offset,
        sample_bytes: sample_size as u32,
        loop_start,
        loop_end,
        loop_count,
        tuning_q16,
        book,
    })
}

fn parse_sound(bytes: &[u8]) -> Option<(usize, f32)> {
    let addr = read_be_u32(bytes, 0)? as usize;
    if addr == 0 {
        return None;
    }
    let bits = read_be_u32(bytes, 4)?;
    let tuning = f32::from_bits(bits);
    if !tuning.is_finite() || tuning <= 0.0 {
        return None;
    }
    Some((addr, tuning))
}

fn parse_seqfile(data: &[u8], expected_magic: u16) -> Option<Vec<(usize, usize)>> {
    if data.len() < 4 {
        return None;
    }
    let magic = u16::from_be_bytes([data[0], data[1]]);
    let count = u16::from_be_bytes([data[2], data[3]]) as usize;
    if magic != expected_magic || data.len() < 4 + count * 8 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let base = 4 + i * 8;
        let off = read_be_u32(data, base)? as usize;
        let len = read_be_u32(data, base + 4)? as usize;
        out.push((off, len));
    }
    Some(out)
}

fn read_be_u32(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_be_i32(data: &[u8], off: usize) -> Option<i32> {
    let b = data.get(off..off + 4)?;
    Some(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Extrae de `assets.json` las entradas `[size, {"us": [offset]}]` de `@sound` y `.m64`.
fn parse_audio_spans_from_assets_json(json: &str) -> BTreeMap<String, RawSpan> {
    let mut out = BTreeMap::new();
    for line in json.lines() {
        let t = line.trim();
        if !(t.starts_with("\"@sound ") || t.starts_with("\"sound/sequences/us/")) {
            continue;
        }
        let Some(end_quote) = t[1..].find('"') else {
            continue;
        };
        let key = &t[1..1 + end_quote];
        let after_colon = &t[1 + end_quote + 1..];
        let Some(open_br) = after_colon.find('[') else {
            continue;
        };
        let body = &after_colon[open_br + 1..];
        let Some(comma) = body.find(',') else {
            continue;
        };
        let Ok(size) = body[..comma].trim().parse::<usize>() else {
            continue;
        };
        let Some(us_pos) = body.find("\"us\":") else {
            continue;
        };
        let after_us = &body[us_pos + 5..];
        let Some(us_open) = after_us.find('[') else {
            continue;
        };
        let after_open = &after_us[us_open + 1..];
        let Some(us_close) = after_open.find(']') else {
            continue;
        };
        let Ok(offset) = after_open[..us_close].trim().parse::<usize>() else {
            continue;
        };
        out.insert(key.to_string(), RawSpan { offset, size });
    }
    out
}

/// Extrae de `sound/sequences.json` los bancos `(primario, secundario)` de cada secuencia `0x00..=0x22`.
fn parse_sequence_banks_json(json: &str) -> HashMap<u8, (u8, u8)> {
    let mut out = HashMap::new();
    for line in json.lines() {
        let t = line.trim();
        if !t.starts_with('"') || t.starts_with("\"comment\"") {
            continue;
        }
        let Some(end_q) = t[1..].find('"') else {
            continue;
        };
        let key = &t[1..1 + end_q];
        if key.len() < 2 {
            continue;
        }
        let Ok(seq_id) = u8::from_str_radix(&key[..2], 16) else {
            continue;
        };
        let rest = &t[1 + end_q + 1..];
        let Some(arr_open) = rest.rfind('[') else {
            continue;
        };
        let after_arr = &rest[arr_open + 1..];
        let Some(arr_close) = after_arr.find(']') else {
            continue;
        };
        let items: Vec<u8> = after_arr[..arr_close]
            .split(',')
            .filter_map(|s| {
                let clean = s.trim().trim_matches('"');
                if clean.len() >= 2 {
                    u8::from_str_radix(&clean[..2], 16).ok()
                } else {
                    None
                }
            })
            .collect();
        if let Some(&first) = items.first() {
            let second = items.get(1).copied().unwrap_or(0xFF);
            out.insert(seq_id, (first, second));
        }
    }
    out
}
