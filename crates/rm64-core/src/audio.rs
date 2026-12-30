//! Motor de audio I2S PCM polifónico y sintetizador de efectos de sonido (M13).
//!
//! Reimplementación en `no_std` del subsistema musical y de SFX de *Super Mario 64* para I2S DMA
//! (`22050 Hz` / `24000 Hz` / `32000 Hz`) con cero asignaciones y cero flotantes en el lazo de
//! muestras por fase entera Q16.16.

use crate::level::LevelId;

/// Muestra de audio estéreo a 16 bits PCM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AudioSample {
    /// Canal izquierdo (-32768..=32767).
    pub left: i16,
    /// Canal derecho (-32768..=32767).
    pub right: i16,
}

/// Efectos de sonido (SFX) principales de Mario y del mundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEffect {
    /// Salto de Mario ("Yahoo! / Boing!")
    MarioJump,
    /// Aterrizaje en el suelo
    MarioLand,
    /// Recolección de moneda (`B5 -> E6`)
    Coin,
    /// Recolección de estrella (fanfarria ascendente)
    Star,
    /// Daño / Golpe recibido
    MarioDamage,
    /// Rugido grave de Bowser
    BowserRoar,
    /// Hongo 1UP (arpegio clásico de 6 notas)
    OneUp,
    /// Conseguir gorra de poder / abrir puerta
    PowerUp,
}

/// Temas musicales de fondo por nivel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MusicTrack {
    /// Sin música.
    #[default]
    None,
    /// Tema principal de campo (*Bob-omb Battlefield*).
    MainTheme,
    /// Interior y jardines del Castillo (*Inside the Castle Walls*).
    CastleTheme,
    /// Tema acuático (*Dire, Dire Docks* / *Jolly Roger Bay*).
    WaterTheme,
    /// Tema de caverna / mansión (*Hazy Maze Cave* / *Big Boo's Haunt*).
    CaveTheme,
    /// Tema de niveles de Bowser (*Koopa's Road*).
    BowserTheme,
    /// Tema de tobogán / gorra alada (*Slider* / *Wing Cap*).
    StarTheme,
}

impl MusicTrack {
    /// Selecciona la pista musical correspondiente a cada nivel de *Super Mario 64*.
    #[must_use]
    pub const fn for_level(level: LevelId) -> Self {
        match level {
            LevelId::CastleInside | LevelId::CastleGrounds | LevelId::Ending => Self::CastleTheme,
            LevelId::Bob | LevelId::Wf | LevelId::Thi | LevelId::Ttm => Self::MainTheme,
            LevelId::Jrb | LevelId::Ddd | LevelId::Wdw | LevelId::Sa => Self::WaterTheme,
            LevelId::Hmc
            | LevelId::Bbh
            | LevelId::CastleCourtyard
            | LevelId::Cotmc
            | LevelId::Ssl
            | LevelId::Lll => Self::CaveTheme,
            LevelId::Bitdw
            | LevelId::Bitfs
            | LevelId::Bits
            | LevelId::Bowser1
            | LevelId::Bowser2
            | LevelId::Bowser3 => Self::BowserTheme,
            LevelId::Pss
            | LevelId::Ccm
            | LevelId::Sl
            | LevelId::Ttc
            | LevelId::Rr
            | LevelId::Totwc
            | LevelId::Vcutm
            | LevelId::Wmotr => Self::StarTheme,
            _ => Self::None,
        }
    }
}

/// Capacidad del buffer de audio por llamada (`512` muestras estéreo = ~21.3 ms a 24 kHz).
pub const AUDIO_BUFFER_CAPACITY: usize = 512;

/// Nota `(frecuencia_hz_melodia, frecuencia_hz_bajo)` (`0` = silencio).
type PasoMusical = (u16, u16);

// *Bob-omb Battlefield* — melodía de metales alegre + bajo caminante.
const SEQ_MAIN_THEME: [PasoMusical; 16] = [
    (523, 131),
    (659, 131),
    (784, 165),
    (659, 196),
    (698, 175),
    (784, 175),
    (880, 220),
    (784, 175),
    (659, 131),
    (523, 165),
    (587, 147),
    (659, 196),
    (523, 131),
    (0, 196),
    (392, 131),
    (0, 98),
];

// *Inside the Castle Walls* — arpegio pastoral luminoso en compás ternario.
const SEQ_CASTLE_THEME: [PasoMusical; 18] = [
    (523, 131),
    (659, 196),
    (784, 196),
    (1047, 131),
    (784, 196),
    (659, 196),
    (587, 147),
    (698, 220),
    (880, 220),
    (784, 196),
    (698, 247),
    (587, 196),
    (659, 131),
    (784, 196),
    (659, 196),
    (523, 131),
    (587, 196),
    (494, 196),
];

// *Dire, Dire Docks* — piano eléctrico sereno sobre pedal acuático.
const SEQ_WATER_THEME: [PasoMusical; 16] = [
    (440, 110),
    (554, 110),
    (659, 165),
    (880, 220),
    (659, 165),
    (554, 110),
    (494, 123),
    (659, 185),
    (740, 185),
    (659, 123),
    (587, 147),
    (659, 220),
    (554, 110),
    (494, 165),
    (440, 110),
    (330, 110),
];

// *Hazy Maze Cave* — ostinato grave misterioso.
const SEQ_CAVE_THEME: [PasoMusical; 16] = [
    (220, 110),
    (0, 110),
    (262, 131),
    (247, 123),
    (220, 110),
    (330, 165),
    (311, 156),
    (262, 131),
    (220, 110),
    (0, 82),
    (294, 147),
    (262, 131),
    (247, 123),
    (220, 110),
    (196, 98),
    (0, 110),
];

// *Koopa's Road* — marcha épica de Bowser.
const SEQ_BOWSER_THEME: [PasoMusical; 16] = [
    (294, 147),
    (294, 147),
    (440, 147),
    (415, 208),
    (392, 196),
    (349, 175),
    (294, 147),
    (349, 175),
    (392, 196),
    (330, 165),
    (349, 175),
    (294, 147),
    (277, 139),
    (294, 147),
    (220, 110),
    (0, 147),
];

// *Slider / Wing Cap* — melodía veloz y brillante.
const SEQ_STAR_THEME: [PasoMusical; 16] = [
    (659, 165),
    (784, 196),
    (880, 220),
    (1047, 262),
    (988, 247),
    (880, 220),
    (784, 196),
    (659, 165),
    (698, 175),
    (880, 220),
    (1047, 262),
    (880, 220),
    (784, 196),
    (698, 175),
    (659, 196),
    (587, 147),
];

/// Motor de audio PCM estéreo `no_std`.
pub struct AudioEngine {
    /// Buffer de muestras PCM para DMA.
    buffer: [AudioSample; AUDIO_BUFFER_CAPACITY],
    /// Frecuencia de muestreo en Hz (`22050` por defecto, `24000` en `ES8311`).
    sample_rate: u32,
    /// SFX activo en reproducción.
    active_sfx: Option<SoundEffect>,
    /// Contador de muestras transcurridas del SFX actual.
    sfx_sample: u32,
    /// Acumulador de fase Q16 del oscilador de SFX.
    sfx_osc: u32,
    /// Tema musical de fondo activo.
    pub current_track: MusicTrack,
    /// Contador de muestras dentro del paso musical actual.
    track_step_sample: u32,
    /// Índice de nota actual en la partitura.
    track_note_idx: u16,
    /// Acumuladores de fase Q16 de voz principal y bajo.
    lead_osc: u32,
    bass_osc: u32,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::with_sample_rate(22_050)
    }
}

impl AudioEngine {
    /// Crea un nuevo motor de audio PCM a `22 050 Hz`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Crea un motor de audio PCM a una frecuencia de muestreo específica (p. ej. `24_000 Hz`).
    #[must_use]
    pub const fn with_sample_rate(sample_rate: u32) -> Self {
        Self {
            buffer: [AudioSample { left: 0, right: 0 }; AUDIO_BUFFER_CAPACITY],
            sample_rate: if sample_rate == 0 {
                22_050
            } else {
                sample_rate
            },
            active_sfx: None,
            sfx_sample: 0,
            sfx_osc: 0,
            current_track: MusicTrack::None,
            track_step_sample: 0,
            track_note_idx: 0,
            lead_osc: 0,
            bass_osc: 0,
        }
    }

    /// Dispara la reproducción de un efecto de sonido.
    pub fn play_sfx(&mut self, sfx: SoundEffect) {
        self.active_sfx = Some(sfx);
        self.sfx_sample = 0;
        self.sfx_osc = 0;
    }

    /// Cambia el tema musical de fondo sólo si difiere del actual.
    pub fn play_music(&mut self, track: MusicTrack) {
        if self.current_track != track {
            self.current_track = track;
            self.track_step_sample = 0;
            self.track_note_idx = 0;
            self.lead_osc = 0;
            self.bass_osc = 0;
        }
    }

    /// Rellena `out` con muestras estéreo intercaladas `[L, R, L, R, ...]` listas para I2S DMA.
    pub fn fill_interleaved_i16(&mut self, out: &mut [i16]) {
        let sr = self.sample_rate.max(8_000);
        for par in out.as_chunks_mut::<2>().0 {
            let s = self.next_sample(sr);
            par[0] = s.left;
            par[1] = s.right;
        }
    }

    /// Sintetiza un bloque de [`AUDIO_BUFFER_CAPACITY`] muestras estéreo.
    pub fn generate_samples(&mut self) -> &[AudioSample; AUDIO_BUFFER_CAPACITY] {
        let sr = self.sample_rate.max(8_000);
        for i in 0..AUDIO_BUFFER_CAPACITY {
            self.buffer[i] = self.next_sample(sr);
        }
        &self.buffer
    }

    fn next_sample(&mut self, sr: u32) -> AudioSample {
        let musica = self.sample_music(sr);
        let sfx = self.sample_sfx(sr);
        let mix = (i32::from(musica) + i32::from(sfx)).clamp(-28_000, 28_000) as i16;
        AudioSample {
            left: mix,
            right: mix,
        }
    }

    fn sample_music(&mut self, sr: u32) -> i16 {
        let (seq, dur_divisor): (&[PasoMusical], u32) = match self.current_track {
            MusicTrack::None => return 0,
            MusicTrack::MainTheme => (&SEQ_MAIN_THEME, 6),
            MusicTrack::CastleTheme => (&SEQ_CASTLE_THEME, 5),
            MusicTrack::WaterTheme => (&SEQ_WATER_THEME, 4),
            MusicTrack::CaveTheme => (&SEQ_CAVE_THEME, 5),
            MusicTrack::BowserTheme => (&SEQ_BOWSER_THEME, 5),
            MusicTrack::StarTheme => (&SEQ_STAR_THEME, 8),
        };

        let step_len = (sr / dur_divisor).max(1);
        if self.track_step_sample >= step_len {
            self.track_step_sample = 0;
            self.track_note_idx = (self.track_note_idx + 1) % (seq.len() as u16);
        }
        let (f_lead, f_bass) = seq[self.track_note_idx as usize];
        let env_decay = step_len.saturating_sub(self.track_step_sample / 2);
        self.track_step_sample += 1;

        let mut out = 0_i32;
        if f_lead > 0 {
            let inc = ((u64::from(f_lead) << 16) / u64::from(sr)) as u32;
            self.lead_osc = self.lead_osc.wrapping_add(inc);
            let fase = (self.lead_osc >> 8) & 0xFF;
            // Onda pulso 25 % suave con envolvente decreciente para timbre tipo N64/FM.
            let onda: i32 = if fase < 64 { 2_200 } else { -750 };
            out += (onda * (env_decay as i32)) / (step_len as i32);
        }
        if f_bass > 0 {
            let inc = ((u64::from(f_bass) << 16) / u64::from(sr)) as u32;
            self.bass_osc = self.bass_osc.wrapping_add(inc);
            // Onda triangular suave para el bajo.
            let t = ((self.bass_osc >> 8) & 0xFF) as i32;
            let tri = if t < 128 {
                t * 24 - 1_536
            } else {
                (255 - t) * 24 - 1_536
            };
            out += tri;
        }

        out.clamp(-12_000, 12_000) as i16
    }

    fn sample_sfx(&mut self, sr: u32) -> i16 {
        let Some(sfx) = self.active_sfx else {
            return 0;
        };

        let t_ms = (self.sfx_sample.saturating_mul(1_000)) / sr;
        let (freq_hz, max_ms, amp): (u32, u32, i32) = match sfx {
            SoundEffect::MarioJump => (320 + t_ms * 3, 160, 4_800),
            SoundEffect::MarioLand => (150_u32.saturating_sub(t_ms), 65, 3_000),
            SoundEffect::Coin => (if t_ms < 70 { 988 } else { 1_319 }, 220, 6_000),
            SoundEffect::Star => {
                let notas = [523_u32, 659, 784, 1_047, 1_319, 1_568];
                (notas[((t_ms / 85) as usize).min(5)], 520, 6_200)
            }
            SoundEffect::OneUp => {
                let notas = [659_u32, 784, 1_319, 1_047, 1_175, 1_568];
                (notas[((t_ms / 75) as usize).min(5)], 450, 5_800)
            }
            SoundEffect::PowerUp => (440 + (t_ms % 90) * 6, 270, 5_000),
            SoundEffect::MarioDamage => (420_u32.saturating_sub(t_ms * 2).max(110), 200, 5_500),
            SoundEffect::BowserRoar => (95 + ((self.sfx_sample * 17) & 31), 360, 5_500),
        };

        self.sfx_sample += 1;
        if t_ms >= max_ms {
            self.active_sfx = None;
            return 0;
        }

        let inc = ((u64::from(freq_hz.max(40)) << 16) / u64::from(sr)) as u32;
        self.sfx_osc = self.sfx_osc.wrapping_add(inc);
        let sq = if (self.sfx_osc & 0x8000) == 0 {
            amp
        } else {
            -amp
        };
        let env = (max_ms - t_ms) as i32;
        ((sq * env) / (max_ms as i32)) as i16
    }
}

/// Decodificador de muestras comprimidas ADPCM de 4-bits a PCM 16-bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AdpcmDecoder {
    /// Última muestra PCM sintetizada.
    pub last_sample: i16,
    /// Índice de paso predictor (0..=88).
    pub step_index: i8,
}

impl AdpcmDecoder {
    /// Decodifica un nibble ADPCM de 4 bits produciendo una muestra PCM de 16 bits.
    pub fn decode_nibble(&mut self, nibble: u8) -> i16 {
        let step_table: [i16; 16] = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31];
        let step = step_table[(self.step_index as usize) & 0x0F] as i32;

        let mut diff = step >> 3;
        if (nibble & 4) != 0 {
            diff += step;
        }
        if (nibble & 2) != 0 {
            diff += step >> 1;
        }
        if (nibble & 1) != 0 {
            diff += step >> 2;
        }

        if (nibble & 8) != 0 {
            self.last_sample = (self.last_sample as i32 - diff).clamp(-32768, 32767) as i16;
        } else {
            self.last_sample = (self.last_sample as i32 + diff).clamp(-32768, 32767) as i16;
        }

        self.last_sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_audio_engine_sintetiza_sfx_de_moneda() {
        let mut audio = AudioEngine::new();
        audio.play_sfx(SoundEffect::Coin);

        let samples = audio.generate_samples();
        assert_ne!(samples[0], AudioSample::default());
        assert_eq!(samples[0].left, samples[0].right);
    }

    #[test]
    fn audio_engine_mezcla_musica_de_nivel_y_sfx_sin_saturar() {
        let mut audio = AudioEngine::with_sample_rate(24_000);
        audio.play_music(MusicTrack::for_level(LevelId::Bob));
        audio.play_sfx(SoundEffect::MarioJump);

        let mut pcm = [0_i16; 256];
        audio.fill_interleaved_i16(&mut pcm);
        assert!(pcm.iter().any(|&v| v != 0));
    }
}
