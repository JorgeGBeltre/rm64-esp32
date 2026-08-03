//! Motor de audio I2S PCM y sintetizador de efectos de sonido (M13).
//!
//! Reimplementación en `no_std` del subsistema de sonido de SM64 para I2S DMA a 22050 Hz / 32000 Hz.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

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
    /// Salto de Mario ("Yahoo! / Ho!")
    MarioJump,
    /// Aterrizaje en el suelo
    MarioLand,
    /// Recolección de moneda
    Coin,
    /// Recolección de estrella
    Star,
    /// Daño / Golpe recibido
    MarioDamage,
    /// Rugido de Bowser
    BowserRoar,
    /// Hongo 1UP
    OneUp,
    /// Conseguir gorra de poder
    PowerUp,
}

/// Temas musicales de fondo por nivel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MusicTrack {
    /// Sin música
    #[default]
    None,
    /// Tema principal de campo (Main Theme)
    MainTheme,
    /// Tema de agua / bahía (Water Theme)
    WaterTheme,
    /// Tema de cueva / subterráneo (Cave Theme)
    CaveTheme,
    /// Tema de batalla de Bowser (Bowser Theme)
    BowserTheme,
    /// Tema de invencibilidad / estrella (Star Theme)
    StarTheme,
}

/// Capacidad del buffer de audio por frame (512 muestras estéreo = ~23 ms a 22.05 kHz).
pub const AUDIO_BUFFER_CAPACITY: usize = 512;

/// Motor de audio PCM estéreo `no_std`.
pub struct AudioEngine {
    /// Buffer circular de muestras PCM para DMA.
    buffer: [AudioSample; AUDIO_BUFFER_CAPACITY],
    /// Frecuencia de muestreo (ej. 22050 Hz).
    sample_rate: u32,
    /// SFX activo en reproducción.
    active_sfx: Option<SoundEffect>,
    /// Contador de posición dentro del SFX.
    sfx_phase: u32,
    /// Tema musical de fondo activo.
    pub current_track: MusicTrack,
    /// Fase de sintetizador de música.
    track_phase: u32,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self {
            buffer: [AudioSample::default(); AUDIO_BUFFER_CAPACITY],
            sample_rate: 22050,
            active_sfx: None,
            sfx_phase: 0,
            current_track: MusicTrack::None,
            track_phase: 0,
        }
    }
}

impl AudioEngine {
    /// Crea un nuevo motor de audio PCM.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Dispara la reproducción de un efecto de sonido.
    pub fn play_sfx(&mut self, sfx: SoundEffect) {
        self.active_sfx = Some(sfx);
        self.sfx_phase = 0;
    }

    /// Cambia el tema musical de fondo del nivel.
    pub fn play_music(&mut self, track: MusicTrack) {
        self.current_track = track;
        self.track_phase = 0;
    }

    /// Sintetiza un bloque de 512 muestras de audio para el buffer I2S DMA.
    pub fn generate_samples(&mut self) -> &[AudioSample; AUDIO_BUFFER_CAPACITY] {
        if let Some(sfx) = self.active_sfx {
            for sample in &mut self.buffer {
                let val = match sfx {
                    SoundEffect::MarioJump => {
                        // Onda cuadrada modulada en tono ascendente
                        let freq = 300.0 + (self.sfx_phase as f32 * 2.0);
                        if ((self.sfx_phase as f32 * freq / self.sample_rate as f32) as u32)
                            .is_multiple_of(2)
                        {
                            4000
                        } else {
                            -4000
                        }
                    }
                    SoundEffect::Coin => {
                        // Tono doble tipo moneda (987 Hz y 1318 Hz)
                        let freq = if self.sfx_phase < 1500 { 987.0 } else { 1318.0 };
                        if ((self.sfx_phase as f32 * freq / self.sample_rate as f32) as u32)
                            .is_multiple_of(2)
                        {
                            6000
                        } else {
                            -6000
                        }
                    }
                    _ => 0,
                };

                sample.left = val;
                sample.right = val;
                self.sfx_phase += 1;
            }

            // Duración del SFX (~4000 muestras)
            if self.sfx_phase > 4000 {
                self.active_sfx = None;
            }
        } else {
            self.buffer.fill(AudioSample::default());
        }

        &self.buffer
    }
}

/// Decodificador de muestras comprimidas ADPCM de 4-bits a PCM 16-bits.
pub struct AdpcmDecoder {
    /// Última muestra PCM sintetizada.
    pub last_sample: i16,
    /// Índice de paso predictor (0..=88).
    pub step_index: i8,
}

impl Default for AdpcmDecoder {
    fn default() -> Self {
        Self {
            last_sample: 0,
            step_index: 0,
        }
    }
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
}
