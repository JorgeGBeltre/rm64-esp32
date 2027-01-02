//! Motor de audio I2S PCM polifónico, decodificador N64 `VADPCM` de orden 2 y secuenciador `.m64`
//! multipista (M13 / Fase 2).
//!
//! - Cuando se vincula un [`AssetArchive`] extraído con la ROM US (`Super Mario 64 (USA).z64`),
//!   sintetiza en tiempo real las **34 secuencias musicales `.m64` originales** de Koji Kondo y las
//!   **voces/efectos `VADPCM` originales** de Mario (Charles Martinet) y del mundo con fase entera
//!   Q16.16, interpolación lineal y cero asignaciones dinámicas (`#![forbid(unsafe_code)]`).
//! - Sin ROM (p. ej. en CI o tests sintéticos), recurre de forma transparente al sintetizador
//!   procedural determinista para mantener 100 % de cobertura sin archivos externos.

#![allow(clippy::float_arithmetic)] // Cálculo puntual de paso Q16.16 en `note_on`; lazo PCM 100 % entero.

use rm64_assets::{AssetArchive, VadpcmInstrument};
use rm64_math::{coss, sins, Vec3f};

use crate::level::LevelId;

/// Modo de salida de sonido configurable desde la sala 3D `File Select` (`SOUND: STEREO/MONO/HEADSET`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SoundMode {
    /// Panorama estéreo completo (`gSoundMode = 0`).
    #[default]
    Stereo = 0,
    /// Mezcla monofónica en ambos canales (`gSoundMode = 3`).
    Mono = 1,
    /// Estéreo binaural suavizado para auriculares (`gSoundMode = 1`).
    Headset = 2,
}

impl SoundMode {
    /// Convierte un byte persistido (`0..=2`) en [`SoundMode`].
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v % 3 {
            0 => Self::Stereo,
            1 => Self::Mono,
            _ => Self::Headset,
        }
    }
}

/// Muestra de audio estéreo a 16 bits PCM.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct AudioSample {
    /// Canal izquierdo (-32768..=32767).
    pub left: i16,
    /// Canal derecho (-32768..=32767).
    pub right: i16,
}

/// Efectos de sonido (SFX) y voces de Mario y del mundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEffect {
    /// Salto de Mario (*"Yah!" / "Wah!" / "Hoo!"*)
    MarioJump,
    /// Pisada de Mario sincronizada con el fotograma de apoyo del pie
    MarioStep,
    /// Aterrizaje en el suelo
    MarioLand,
    /// Recolección de moneda amarilla
    Coin,
    /// Recolección de moneda roja (tono ascendente)
    RedCoin,
    /// Recolección de estrella
    Star,
    /// Daño / Golpe recibido (*"Oof!" / "Attacked!"*)
    MarioDamage,
    /// Rugido grave de Bowser
    BowserRoar,
    /// Champiñón 1-UP
    OneUp,
    /// Conseguir gorra de poder / activar warp
    PowerUp,
    /// *"Yahoo!"* (triple salto / salto largo / estrella)
    MarioYahoo,
    /// *"It's-a me, Mario!"* (pantalla de título)
    MarioItsAMe,
    /// *"Here we go!"* (recoger estrella / entrar a curso)
    MarioHereWeGo,
    /// *"Let's-a go!"* (seleccionar acto en Act Select)
    MarioLetsAGo,
    /// *"So long-a Bowser!"* (lanzar a Bowser por la cola)
    MarioSoLongBowser,
    /// *"Oof!"* (chocar contra pared)
    MarioOof,
    /// *"Mamma mia!"* (perder vida / volver tras caída)
    MarioMammaMia,
    /// Disparo de cañón
    CannonFire,
    /// Apertura de puerta del Castillo
    DoorOpen,
    /// Cierre de puerta del Castillo (`SOUND_GENERAL_CLOSE_WOOD_DOOR`)
    DoorClose,
    /// Obturador de pausa / cámara Lakitu
    PauseOpen,
    /// Desplazamiento de cursor en menú (`SOUND_MENU_CHANGE_SELECT`)
    MenuMove,
    /// Confirmación / clic en menú (`SOUND_MENU_CLICK_FILE_SELECT`)
    MenuConfirm,
    /// Zumbido de opción inválida en menú (`SOUND_MENU_CAMERA_BUZZ`)
    MenuBuzz,
    /// *"Hello!"* (Mario Goddard al encender la consola, `08_mario` inst 18)
    MarioHello,
    /// *"Press Start to play!"* (Mario Goddard al volver al título, `08_mario` inst 19)
    MarioPressStart,
    /// *"Game Over!"* (Mario Goddard mareado, `08_mario` inst 17)
    MarioGameOver,
    /// Rebote elástico al soltar la cara 3D de Mario (*boing*, `08_mario` inst 20)
    GoddardBoing,
    /// *"Okey-dokey!"* (Mario al iniciar aventura, `0A_mario_peach` inst 12)
    MarioOkeyDokey,
    /// *"Haha!"* (Mario al aterrizar frente a la tubería inicial, `08_mario` inst 3)
    MarioHaha,
    /// Tubería verde emergiendo del suelo (`SOUND_MENU_EXIT_PIPE`, `09` inst 2)
    PipeExit,
    /// Tubería verde hundiéndose en el suelo (`SOUND_MENU_ENTER_PIPE`, `09` inst 2)
    PipeEnter,
    /// Silbido rápido de vuelo de Lakitu en la apertura (`SOUND_ACTION_FLYING_FAST`, `03` inst 6)
    FlyingFast,
    /// *"I'm-a tired..."* / ronquido (`08_mario` inst 23)
    MarioTired,
    /// *"Ah, spaghetti... ah, ravioli..."* (`08_mario` inst 21)
    MarioDreaming,
    /// *"Thank you so much a-for-to playing my game!"* (`0A_mario_peach` inst 14)
    MarioThankYouPlaying,
    /// Carta hablada de la Princesa Peach (*"Dear Mario: Please come to the castle..."*, `0A` inst 15)
    PeachDearMario,
    /// Líneas habladas de la Princesa Peach en el rescate final (`0..=7` -> `0A` inst `16..=23`)
    PeachEndingLine(u8),
}

impl SoundEffect {
    /// Prioridad determinista (`0..=100`) para arbitraje sin corte de efectos críticos (`SFX-01`).
    #[must_use]
    pub const fn priority(self) -> u8 {
        match self {
            Self::Star
            | Self::OneUp
            | Self::PowerUp
            | Self::MarioGameOver
            | Self::MarioThankYouPlaying
            | Self::PeachDearMario
            | Self::PeachEndingLine(_) => 100,
            Self::RedCoin
            | Self::CannonFire
            | Self::BowserRoar
            | Self::DoorOpen
            | Self::DoorClose
            | Self::PauseOpen
            | Self::MenuConfirm
            | Self::MenuBuzz
            | Self::PipeExit
            | Self::PipeEnter => 80,
            Self::Coin
            | Self::MarioYahoo
            | Self::MarioHaha
            | Self::FlyingFast
            | Self::MarioItsAMe
            | Self::MarioHereWeGo
            | Self::MarioLetsAGo
            | Self::MarioSoLongBowser
            | Self::MarioOof
            | Self::MarioMammaMia
            | Self::MarioDamage
            | Self::MarioHello
            | Self::MarioPressStart
            | Self::MarioOkeyDokey
            | Self::GoddardBoing => 65,
            Self::MarioJump
            | Self::MarioLand
            | Self::MenuMove
            | Self::MarioTired
            | Self::MarioDreaming => 45,
            Self::MarioStep => 15,
        }
    }
}

/// Temas musicales de fondo por nivel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MusicTrack {
    /// Sin música.
    #[default]
    None,
    /// Tema de pantalla de título (*Title Theme*, `0x02`).
    TitleTheme,
    /// Selector de archivo (*File Select*, `0x21`).
    FileSelect,
    /// Selector de estrella (*Star Select*, `0x0D`).
    StarSelect,
    /// Tema principal de campo (*Bob-omb Battlefield*, `0x03`).
    MainTheme,
    /// Interior del Castillo (*Inside the Castle Walls*, `0x04`).
    CastleTheme,
    /// Tema acuático (*Dire, Dire Docks* / *Jolly Roger Bay*, `0x05`).
    WaterTheme,
    /// Variación minimalista del tema acuático para *The Secret Aquarium* (`0x85`, `MUS-04` / `SIN-25`).
    WaterThemeVariation,
    /// Tema ardiente / desierto (*Lethal Lava Land* / *Shifting Sand Land*, `0x06`).
    HotTheme,
    /// Tema de nieve (*Cool, Cool Mountain* / *Snowman's Land*, `0x08`).
    SnowTheme,
    /// Tema de mansión encantada (*Big Boo's Haunt*, `0x0A`).
    SpookyTheme,
    /// Tema subterráneo (*Hazy Maze Cave* / *Wet-Dry World*, `0x0C`).
    CaveTheme,
    /// Tema de niveles de Bowser (*Koopa's Road*, `0x11`).
    BowserTheme,
    /// Combate contra jefe de curso (*Stage Boss*, `0x16`).
    BossTheme,
    /// Combate contra Bowser 1/2 (`0x07`).
    KoopaBossTheme,
    /// Combate final contra Bowser 3 (*Ultimate Koopa*, `0x19`).
    FinalBowserTheme,
    /// Gorra Alada / Invisible (*Powerful Mario*, `0x0E`).
    PowerCapTheme,
    /// Gorra Metálica (*Metallic Mario*, `0x0F`).
    MetalCapTheme,
    /// Tema de tobogán / cielo (*Slider*, `0x09`).
    StarTheme,
    /// Créditos finales (*Staff Roll*, `0x1A`).
    CreditsTheme,
    /// Pantalla de *Game Over* (`SEQ_MENU_TITLE_SCREEN | SEQ_VARIATION`, `0x82`).
    GameOver,
    /// Lectura de la carta de la Princesa Peach (`SEQ_EVENT_PEACH_MESSAGE`, `0x1D`).
    PeachMessage,
    /// Vuelo de Lakitu sobre los jardines del Castillo (`SEQ_EVENT_CUTSCENE_INTRO`, `0x1E`).
    IntroCutscene,
    /// Fanfarria de la Gran Estrella tras derrotar a Bowser 3 (`SEQ_EVENT_CUTSCENE_VICTORY`, `0x1F`).
    VictoryFanfare,
    /// Cinemática de rescate de la Princesa Peach frente a la vidriera (`SEQ_EVENT_CUTSCENE_ENDING`, `0x20`).
    EndingCutscene,
    /// Escalera Infinita con escala de Shepard (`SEQ_EVENT_ENDLESS_STAIRS`, `0x18`).
    EndlessStairs,
    /// Carrusel subterráneo de Big Boo's Haunt (`SEQ_EVENT_MERRY_GO_ROUND`, `0x13`).
    MerryGoRound,
    /// Carrera contra Koopa the Quick / Racing Penguin (`SEQ_EVENT_RACE`, `0x14`).
    RaceTheme,
    /// Nana de la Planta Piraña dormida (`SEQ_EVENT_PIRANHA_PLANT`, `0x0B`).
    PiranhaLullaby,
}

impl MusicTrack {
    /// Selecciona la pista musical exacta de *Super Mario 64* para cada [`LevelId`].
    #[must_use]
    pub const fn for_level(level: LevelId) -> Self {
        match level {
            LevelId::CastleGrounds | LevelId::CastleCourtyard => Self::None,
            LevelId::CastleInside => Self::CastleTheme,
            LevelId::Bob | LevelId::Wf | LevelId::Thi | LevelId::Ttm => Self::MainTheme,
            LevelId::Jrb | LevelId::Ddd => Self::WaterTheme,
            LevelId::Sa => Self::WaterThemeVariation,
            LevelId::Lll | LevelId::Ssl => Self::HotTheme,
            LevelId::Ccm | LevelId::Sl => Self::SnowTheme,
            LevelId::Bbh => Self::SpookyTheme,
            LevelId::Hmc | LevelId::Wdw => Self::CaveTheme,
            LevelId::Cotmc => Self::MetalCapTheme,
            LevelId::Totwc | LevelId::Vcutm | LevelId::Wmotr => Self::PowerCapTheme,
            LevelId::Pss | LevelId::Ttc | LevelId::Rr => Self::StarTheme,
            LevelId::Bitdw | LevelId::Bitfs | LevelId::Bits => Self::BowserTheme,
            LevelId::Bowser1 | LevelId::Bowser2 => Self::KoopaBossTheme,
            LevelId::Bowser3 => Self::FinalBowserTheme,
            LevelId::Ending => Self::CreditsTheme,
            _ => Self::None,
        }
    }

    /// Selecciona la pista musical exacta por `(nivel, área)` leyendo `SET_BACKGROUND_MUSIC`
    /// (`rm64_assets::warps::area_music`, `MUS-04`: `CCM 2` y `TTM 2..4` tocan `Slider`, etc.).
    #[must_use]
    pub fn for_area(level: LevelId, area: u8) -> Self {
        if let Some((_preset, seq)) = rm64_assets::warps::area_music(level as u8, area) {
            return Self::from_seq_id(seq).unwrap_or_else(|| Self::for_level(level));
        }
        Self::for_level(level)
    }

    /// Convierte un `SEQ_*` de `include/seq_ids.h` en [`MusicTrack`].
    #[must_use]
    pub const fn from_seq_id(seq: u8) -> Option<Self> {
        if seq == 0x82 {
            return Some(Self::GameOver);
        }
        if seq == 0x85 {
            return Some(Self::WaterThemeVariation);
        }
        Some(match seq & 0x7F {
            0x00 => Self::None,
            0x02 => Self::TitleTheme,
            0x03 => Self::MainTheme,
            0x04 => Self::CastleTheme,
            0x05 => Self::WaterTheme,
            0x06 => Self::HotTheme,
            0x07 => Self::KoopaBossTheme,
            0x08 => Self::SnowTheme,
            0x09 => Self::StarTheme,
            0x0A => Self::SpookyTheme,
            0x0B => Self::PiranhaLullaby,
            0x0C => Self::CaveTheme,
            0x0D => Self::StarSelect,
            0x0E => Self::PowerCapTheme,
            0x0F => Self::MetalCapTheme,
            0x11 => Self::BowserTheme,
            0x13 => Self::MerryGoRound,
            0x14 => Self::RaceTheme,
            0x16 => Self::BossTheme,
            0x18 => Self::EndlessStairs,
            0x19 => Self::FinalBowserTheme,
            0x1A => Self::CreditsTheme,
            0x1D => Self::PeachMessage,
            0x1E => Self::IntroCutscene,
            0x1F => Self::VictoryFanfare,
            0x20 => Self::EndingCutscene,
            0x21 => Self::FileSelect,
            _ => return None,
        })
    }

    /// Identificador de secuencia `.m64` (`include/seq_ids.h`) asociado a la pista.
    #[must_use]
    pub const fn seq_id(self) -> Option<u8> {
        Some(match self {
            Self::None => return None,
            Self::TitleTheme => 0x02,
            Self::MainTheme => 0x03,
            Self::CastleTheme => 0x04,
            Self::WaterTheme | Self::WaterThemeVariation => 0x05,
            Self::HotTheme => 0x06,
            Self::KoopaBossTheme => 0x07,
            Self::SnowTheme => 0x08,
            Self::StarTheme => 0x09,
            Self::SpookyTheme => 0x0A,
            Self::CaveTheme => 0x0C,
            Self::StarSelect => 0x0D,
            Self::PowerCapTheme => 0x0E,
            Self::MetalCapTheme => 0x0F,
            Self::BowserTheme => 0x11,
            Self::BossTheme => 0x16,
            Self::FinalBowserTheme => 0x19,
            Self::CreditsTheme => 0x1A,
            Self::FileSelect => 0x21,
            Self::GameOver => 0x02,
            Self::PeachMessage => 0x1D,
            Self::IntroCutscene => 0x1E,
            Self::VictoryFanfare => 0x1F,
            Self::EndingCutscene => 0x20,
            Self::EndlessStairs => 0x18,
            Self::MerryGoRound => 0x13,
            Self::RaceTheme => 0x14,
            Self::PiranhaLullaby => 0x0B,
        })
    }
}

/// Capacidad del buffer de audio por llamada (`512` muestras estéreo = ~21.3 ms a 24 kHz).
pub const AUDIO_BUFFER_CAPACITY: usize = 512;

/// Frecuencia nativa de síntesis de `gAudioSessionPresets[0]` en SM64 US (`data.c:57`).
const N64_BASE_RATE_HZ: f32 = 32_000.0;

/// Frecuencia del tick del secuenciador `.m64` (`240 Hz`, igual que el hilo de audio de SM64).
const SEQ_TICK_HZ: u32 = 240;

/// Denominador interno `240 Hz * 60 s = 14 400` para acumular `tempo = bpm * 48`.
const TEMPO_INTERNAL_TO_EXTERNAL: u32 = SEQ_TICK_HZ * 60;

/// Voces hardware `VADPCM` totales (`0..10` música `.m64`, `10` voz de Mario, `11..15` 4 ranuras SFX con prioridad, `SFX-01`).
const MAX_VADPCM_VOICES: usize = 15;
const MUSIC_VOICE_COUNT: usize = 10;
const VOICE_SLOT_MARIO: usize = 10;
const SFX_VOICE_START: usize = 11;
const SFX_VOICE_COUNT: usize = 4;
const PROCEDURAL_SFX_SLOTS: usize = 5;

#[derive(Clone, Copy)]
struct ProceduralSfxSlot {
    sfx: Option<SoundEffect>,
    sample: u32,
    osc: u32,
    prio: u8,
}

impl ProceduralSfxSlot {
    const INACTIVO: Self = Self {
        sfx: None,
        sample: 0,
        osc: 0,
        prio: 0,
    };
}

const MAX_SEQ_CHANNELS: usize = 16;
const LAYERS_PER_CHANNEL: usize = 4;

/// Tablas por defecto de velocidad y duración de notas cortas (`src/audio/data.c:164-170`, `MUS-02`).
const DEFAULT_VEL_TABLE: [u8; 16] = [
    12, 25, 38, 51, 57, 64, 71, 76, 83, 89, 96, 102, 109, 115, 121, 127,
];
const DEFAULT_DUR_TABLE: [u8; 16] = [
    229, 203, 177, 151, 139, 126, 113, 100, 87, 74, 61, 48, 36, 23, 10, 0,
];

/// Tabla exacta `gNoteFrequencies[128]` de `src/audio/data.c:127-139` (`note = 39` -> `1.0`).
#[allow(clippy::approx_constant)]
const NOTE_FREQUENCIES: [f32; 128] = [
    0.105112, 0.111362, 0.117984, 0.125, 0.132433, 0.140308, 0.148651, 0.15749, 0.166855, 0.176777,
    0.187288, 0.198425, 0.210224, 0.222725, 0.235969, 0.25, 0.264866, 0.280616, 0.297302, 0.31498,
    0.33371, 0.353553, 0.374577, 0.39685, 0.420448, 0.445449, 0.471937, 0.5, 0.529732, 0.561231,
    0.594604, 0.629961, 0.66742, 0.707107, 0.749154, 0.793701, 0.840897, 0.890899, 0.943875, 1.0,
    1.059463, 1.122462, 1.189207, 1.259921, 1.33484, 1.414214, 1.498307, 1.587401, 1.681793,
    1.781798, 1.887749, 2.0, 2.118926, 2.244924, 2.378414, 2.519842, 2.66968, 2.828428, 2.996615,
    3.174803, 3.363586, 3.563596, 3.775498, 4.0, 4.237853, 4.489849, 4.756829, 5.039685, 5.33936,
    5.656855, 5.993229, 6.349606, 6.727173, 7.127192, 7.550996, 8.0, 8.475705, 8.979697, 9.513658,
    10.07937, 10.67872, 11.31371, 11.986459, 12.699211, 13.454346, 14.254383, 15.101993, 16.0,
    16.95141, 17.959394, 19.027315, 20.15874, 21.35744, 22.62742, 23.972918, 25.398422, 26.908691,
    28.508766, 30.203985, 32.0, 33.90282, 35.91879, 38.05463, 40.31748, 42.71488, 45.25484,
    47.945835, 50.796844, 53.817383, 57.017532, 60.40797, 64.0, 67.80564, 71.83758, 76.10926,
    80.63496, 85.42976, 45.25484, 47.945835, 50.796844, 53.817383, 57.017532, 60.40797, 64.0,
    67.80564, 71.83758, 76.10926, 80.63496,
];

/// Decodifica una trama N64 `VADPCM` de 9 bytes (orden 2, 2 predictores) a 16 muestras PCM `i16`.
///
/// Reimplementación entera bit-exacta del microcódigo RSP `aADPCMdec` / `tools/aifc_decode.c:236-267`.
pub fn decode_vadpcm_frame(
    frame: &[u8; 9],
    book: &[i16; 32],
    hist: &mut [i32; 2],
    out: &mut [i16; 16],
) {
    let header = frame[0];
    let shift = (header >> 4).min(12);
    let scale = 1_i32 << shift;
    let pred = usize::from(header & 0x0F).min(1);
    let base = pred * 16;

    let mut ix = [0_i32; 16];
    for i in 0..8 {
        let c = frame[1 + i];
        let hi = i32::from(c >> 4);
        let lo = i32::from(c & 0x0F);
        ix[i * 2] = (if hi >= 8 { hi - 16 } else { hi }) * scale;
        ix[i * 2 + 1] = (if lo >= 8 { lo - 16 } else { lo }) * scale;
    }

    let mut s_m2 = hist[0];
    let mut s_m1 = hist[1];

    for half in 0..2 {
        for i in 0..8 {
            let ind = half * 8 + i;
            let c0 = i32::from(book[base + i]);
            let c1 = i32::from(book[base + 8 + i]);
            let mut acc = c0 * s_m2 + c1 * s_m1;

            for m in 0..i {
                let d = i - m;
                let diag = if d == 0 {
                    2048
                } else {
                    i32::from(book[base + 8 + (d - 1)])
                };
                acc += diag * ix[half * 8 + m];
            }

            let sample = ((acc >> 11) + ix[ind]).clamp(-32_768, 32_767);
            out[ind] = sample as i16;
        }
        s_m2 = i32::from(out[half * 8 + 6]);
        s_m1 = i32::from(out[half * 8 + 7]);
    }

    hist[0] = s_m2;
    hist[1] = s_m1;
}

/// Voz polifónica `VADPCM` en tiempo real (`0 B` de montón).
#[derive(Clone, Copy)]
struct VadpcmVoice {
    active: bool,
    releasing: bool,
    inst_idx: u16,
    /// Índice de trama de 9 bytes actualmente decodificada en `pcm`.
    frame_idx: u32,
    /// Número total de tramas de 9 bytes de la muestra.
    total_frames: u32,
    /// Posición fraccionaria Q16.16 dentro de `pcm[0..16]` (`0..16*65536`).
    sub_pos_q16: u32,
    /// Paso Q16.16 por muestra de salida.
    step_q16: u32,
    /// Historial de orden 2 `[s[-2], s[-1]]` del predictor VADPCM.
    hist: [i32; 2],
    /// Última muestra de la trama previa para interpolar el borde `idx == 0`.
    prev_tail: i16,
    /// Trama decodificada activa (`16` muestras PCM).
    pcm: [i16; 16],
    /// Ganancia izquierda/derecha en Q15 (`0..=32767`).
    gain_l_q15: i32,
    gain_r_q15: i32,
    /// Envolvente actual en Q15 (`0..=32767`).
    env_q15: i32,
    /// Caída por muestra al entrar en `releasing`.
    release_step_q15: i32,
    /// Edad para robo de voz (`voice stealing`).
    age: u32,
    /// Canal propietario `(0..16)` o `0xFF` si es un efecto de sonido (`SIN-03`).
    owner_ch: u8,
    /// Capa propietaria `(0..4)` dentro de `owner_ch` o `0xFF` (`SIN-03`).
    owner_ly: u8,
    /// Muestras restantes antes de pasar a `releasing` en SFX con bucle (`SFX-05`).
    sfx_gate_samples: u32,
}

impl VadpcmVoice {
    const INACTIVA: Self = Self {
        active: false,
        releasing: false,
        inst_idx: 0,
        frame_idx: 0,
        total_frames: 0,
        sub_pos_q16: 0,
        step_q16: 65_536,
        hist: [0, 0],
        prev_tail: 0,
        pcm: [0; 16],
        gain_l_q15: 16_384,
        gain_r_q15: 16_384,
        env_q15: 32_767,
        release_step_q15: 64,
        age: 0,
        owner_ch: 0xFF,
        owner_ly: 0xFF,
        sfx_gate_samples: 0,
    };

    fn trigger(
        &mut self,
        inst_idx: u16,
        inst: &VadpcmInstrument,
        tbl: &[u8],
        step_q16: u32,
        vol_q15: i32,
        pan: u8,
    ) {
        let total_frames = inst.sample_bytes / 9;
        if total_frames == 0 {
            self.active = false;
            return;
        }
        let off = inst.tbl_offset as usize;
        let Some(first) = tbl.get(off..off + 9) else {
            self.active = false;
            return;
        };
        let mut frame = [0_u8; 9];
        frame.copy_from_slice(first);

        self.hist = [0, 0];
        decode_vadpcm_frame(&frame, &inst.book, &mut self.hist, &mut self.pcm);
        self.prev_tail = self.pcm[0];
        self.inst_idx = inst_idx;
        self.frame_idx = 0;
        self.total_frames = total_frames;
        self.sub_pos_q16 = 0;
        self.step_q16 = step_q16.clamp(4_096, 524_288);
        self.releasing = false;
        self.env_q15 = 32_767;
        // `release_rate` en N64 (`10..255`): mayor número = caída más rápida.
        self.release_step_q15 = (i32::from(inst.release_rate.max(8)) * 3) / 2;
        self.age = 0;
        self.owner_ch = 0xFF;
        self.owner_ly = 0xFF;
        self.sfx_gate_samples = 0;

        // Panorámica de potencia constante por coseno (`gDefaultPanVolume`, `SIN-19`: `0.707` en `pan = 64`).
        let angle = i16::from(pan.min(127)) << 7;
        self.gain_l_q15 = ((vol_q15 as f32) * coss(angle)) as i32;
        self.gain_r_q15 = ((vol_q15 as f32) * sins(angle)) as i32;
        self.active = true;
    }

    #[inline]
    fn next_stereo(&mut self, insts: &[VadpcmInstrument], tbl: &[u8]) -> (i32, i32) {
        if !self.active {
            return (0, 0);
        }
        let Some(inst) = insts.get(self.inst_idx as usize) else {
            self.active = false;
            return (0, 0);
        };

        self.age = self.age.wrapping_add(1);
        if self.sfx_gate_samples > 0 {
            self.sfx_gate_samples -= 1;
            if self.sfx_gate_samples == 0 {
                self.releasing = true;
            }
        }
        if self.releasing {
            self.env_q15 -= self.release_step_q15;
            if self.env_q15 <= 0 {
                self.active = false;
                return (0, 0);
            }
        }

        let idx = (self.sub_pos_q16 >> 16) as usize;
        let frac = (self.sub_pos_q16 & 0xFFFF) as i32;
        let s0 = if idx == 0 {
            i32::from(self.prev_tail)
        } else {
            i32::from(self.pcm[(idx - 1).min(15)])
        };
        let s1 = i32::from(self.pcm[idx.min(15)]);
        // `SIN-24`: `(frac >> 1)` en `0..=32767` evita desbordar `i32` cuando `|s1 - s0| == 65535`.
        let interp = s0 + (((s1 - s0) * (frac >> 1)) >> 15);

        self.sub_pos_q16 += self.step_q16;
        while (self.sub_pos_q16 >> 16) >= 16 {
            self.sub_pos_q16 -= 16 << 16;
            self.prev_tail = self.pcm[15];
            self.frame_idx += 1;

            let loop_end_frame = (inst.loop_end / 16).min(self.total_frames);
            if inst.loop_count != 0 && loop_end_frame > 0 && self.frame_idx >= loop_end_frame {
                let loop_start_frame = (inst.loop_start / 16).min(loop_end_frame.saturating_sub(1));
                self.frame_idx = loop_start_frame;
                if loop_start_frame == 0 {
                    self.hist = [0, 0];
                }
            } else if self.frame_idx >= self.total_frames {
                self.active = false;
                break;
            }

            if self.active {
                let byte_off = inst.tbl_offset as usize + (self.frame_idx as usize) * 9;
                if let Some(raw) = tbl.get(byte_off..byte_off + 9) {
                    let mut frame = [0_u8; 9];
                    frame.copy_from_slice(raw);
                    decode_vadpcm_frame(&frame, &inst.book, &mut self.hist, &mut self.pcm);
                } else {
                    self.active = false;
                    break;
                }
            }
        }

        let env_scaled = (interp * self.env_q15) >> 15;
        let l = (env_scaled * self.gain_l_q15) >> 15;
        let r = (env_scaled * self.gain_r_q15) >> 15;
        (l, r)
    }
}

/// Pila de llamadas/bucles de bytecode `.m64` (`struct M64ScriptState` en `internal.h:229`).
#[derive(Clone, Copy, Default)]
struct ScriptState {
    pc: u16,
    stack: [u16; 4],
    rem_loop: [u8; 4],
    depth: u8,
}

impl ScriptState {
    const INACTIVO: Self = Self {
        pc: 0,
        stack: [0; 4],
        rem_loop: [0; 4],
        depth: 0,
    };

    #[inline]
    fn read_u8(&mut self, seq: &[u8]) -> Option<u8> {
        let b = *seq.get(self.pc as usize)?;
        self.pc = self.pc.wrapping_add(1);
        Some(b)
    }

    #[inline]
    fn read_u16(&mut self, seq: &[u8]) -> Option<u16> {
        let hi = self.read_u8(seq)?;
        let lo = self.read_u8(seq)?;
        Some(u16::from_be_bytes([hi, lo]))
    }

    #[inline]
    fn read_compressed_u16(&mut self, seq: &[u8]) -> Option<u16> {
        let b0 = self.read_u8(seq)?;
        if (b0 & 0x80) != 0 {
            let b1 = self.read_u8(seq)?;
            Some(((u16::from(b0) & 0x7F) << 8) | u16::from(b1))
        } else {
            Some(u16::from(b0))
        }
    }
}

#[derive(Clone, Copy)]
struct M64Layer {
    enabled: bool,
    finished: bool,
    continuous: bool,
    state: ScriptState,
    delay: u16,
    gate_rem: u16,
    play_percentage: u16,
    short_default_play_pct: u16,
    note_duration: u8,
    vel_q7: u8,
    pan: u8,
    transposition: i8,
    inst_override: u8,
    voice_slot: u8,
}

impl M64Layer {
    const INACTIVA: Self = Self {
        enabled: false,
        finished: true,
        continuous: false,
        state: ScriptState::INACTIVO,
        delay: 0,
        gate_rem: 0,
        play_percentage: 24,
        short_default_play_pct: 24,
        note_duration: 0x80,
        vel_q7: 110,
        pan: 64,
        transposition: 0,
        inst_override: 0xFF,
        voice_slot: 0xFF,
    };
}

#[derive(Clone, Copy)]
struct M64Channel {
    initialized: bool,
    enabled: bool,
    finished: bool,
    large_notes: bool,
    bank_id: u8,
    inst_id: u8,
    vol_q7: u8,
    vol_scale_q7: u8,
    pan: u8,
    pan_channel_weight: u8,
    transposition: i8,
    freq_scale_q15: u16,
    dyn_table: u16,
    delay: u16,
    state: ScriptState,
    io: [i8; 8],
    layers: [M64Layer; LAYERS_PER_CHANNEL],
}

impl M64Channel {
    const INACTIVO: Self = Self {
        initialized: false,
        enabled: false,
        finished: true,
        large_notes: false,
        bank_id: 0,
        inst_id: 0,
        vol_q7: 127,
        vol_scale_q7: 128,
        pan: 64,
        pan_channel_weight: 128,
        transposition: 0,
        freq_scale_q15: 32_768,
        dyn_table: 0,
        delay: 0,
        state: ScriptState::INACTIVO,
        io: [-1; 8],
        layers: [M64Layer::INACTIVA; LAYERS_PER_CHANNEL],
    };
}

/// Intérprete `.m64` US en tiempo real (`src/audio/seqplayer.c`).
#[derive(Clone, Copy)]
struct M64Sequencer {
    active_seq_id: u8,
    enabled: bool,
    primary_bank: u8,
    secondary_bank: u8,
    tempo: u16,
    tempo_acc: u32,
    delay: u16,
    vol_q7: u8,
    transposition: i8,
    variation: i8,
    short_vel_off: u16,
    short_dur_off: u16,
    tick_sample_acc: u32,
    channel_mute_mask: u16,
    state: ScriptState,
    channels: [M64Channel; MAX_SEQ_CHANNELS],
}

impl M64Sequencer {
    const INACTIVO: Self = Self {
        active_seq_id: 0xFF,
        enabled: false,
        primary_bank: 0,
        secondary_bank: 0xFF,
        tempo: 120 * 48,
        tempo_acc: 0,
        delay: 0,
        vol_q7: 127,
        transposition: 0,
        variation: 0,
        short_vel_off: u16::MAX,
        short_dur_off: u16::MAX,
        tick_sample_acc: 0,
        channel_mute_mask: 0,
        state: ScriptState::INACTIVO,
        channels: [M64Channel::INACTIVO; MAX_SEQ_CHANNELS],
    };

    fn start(
        &mut self,
        seq_id: u8,
        primary_bank: u8,
        secondary_bank: u8,
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
    ) {
        for v in voices.iter_mut().take(MUSIC_VOICE_COUNT) {
            v.releasing = true;
        }
        *self = Self::INACTIVO;
        self.active_seq_id = seq_id;
        self.enabled = true;
        self.primary_bank = primary_bank;
        self.secondary_bank = secondary_bank;
        self.delay = 1;
        for ch in &mut self.channels {
            ch.bank_id = primary_bank;
        }
    }

    #[inline]
    fn release_layer_voice(
        &mut self,
        ch_idx: usize,
        ly_idx: usize,
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
    ) {
        let slot = self.channels[ch_idx].layers[ly_idx].voice_slot;
        self.channels[ch_idx].layers[ly_idx].voice_slot = 0xFF;
        if (slot as usize) < MUSIC_VOICE_COUNT {
            let v = &mut voices[slot as usize];
            if v.owner_ch == ch_idx as u8 && v.owner_ly == ly_idx as u8 {
                v.releasing = true;
            }
        }
    }

    fn disable_channel(&mut self, ch_idx: usize, voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES]) {
        if ch_idx >= MAX_SEQ_CHANNELS {
            return;
        }
        for ly_idx in 0..LAYERS_PER_CHANNEL {
            self.release_layer_voice(ch_idx, ly_idx, voices);
            self.channels[ch_idx].layers[ly_idx].enabled = false;
            self.channels[ch_idx].layers[ly_idx].finished = true;
        }
        self.channels[ch_idx].enabled = false;
        self.channels[ch_idx].finished = true;
    }

    fn enable_channel_at(
        &mut self,
        lo: usize,
        default_bank: u8,
        off: u16,
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
    ) {
        if lo >= MAX_SEQ_CHANNELS {
            return;
        }
        for ly_idx in 0..LAYERS_PER_CHANNEL {
            self.release_layer_voice(lo, ly_idx, voices);
        }
        let ch = &mut self.channels[lo];
        if !ch.initialized {
            ch.initialized = true;
            ch.bank_id = default_bank;
        }
        // `seq_channel_enable` (`seqplayer.c`, `MUS-01`): reactivar un canal preserva su
        // instrumento, volumen, panorama, transposición, `large_notes` y registros `io[0..8]`.
        ch.enabled = true;
        ch.finished = false;
        ch.state = ScriptState {
            pc: off,
            ..ScriptState::INACTIVO
        };
        ch.delay = 1;
        ch.layers = [M64Layer::INACTIVA; LAYERS_PER_CHANNEL];
    }

    fn stop(&mut self, voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES]) {
        self.enabled = false;
        self.active_seq_id = 0xFF;
        for v in voices.iter_mut().take(MUSIC_VOICE_COUNT) {
            v.releasing = true;
        }
    }

    fn tick_240hz(
        &mut self,
        seq: &[u8],
        insts: &[VadpcmInstrument],
        tbl: &[u8],
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
        sr: u32,
    ) {
        if !self.enabled || seq.is_empty() {
            return;
        }

        self.tempo_acc += u32::from(self.tempo.max(48));
        if self.tempo_acc < TEMPO_INTERNAL_TO_EXTERNAL {
            return;
        }
        self.tempo_acc -= TEMPO_INTERNAL_TO_EXTERNAL;

        // 1. Guion maestro del `SequencePlayer`.
        if self.delay > 1 {
            self.delay -= 1;
        } else {
            self.step_player_script(seq, voices);
        }

        // 2. Canales activos (`0..16`) y sus capas (`0..2`).
        for ch_idx in 0..MAX_SEQ_CHANNELS {
            if self.channels[ch_idx].enabled {
                self.step_channel(ch_idx, seq, insts, tbl, voices, sr);
            }
        }
    }

    fn step_player_script(&mut self, seq: &[u8], voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES]) {
        let mut value: i32 = 0;
        for _ in 0..96 {
            let Some(cmd) = self.state.read_u8(seq) else {
                self.enabled = false;
                for v in voices.iter_mut().take(MUSIC_VOICE_COUNT) {
                    v.releasing = true;
                }
                return;
            };
            match cmd {
                0xFF => {
                    if self.state.depth == 0 {
                        // `sequence_player_disable` (`SIN-14` / `MUS-20`): soltar las voces activas al terminar un jingle.
                        self.enabled = false;
                        for i in 0..MAX_SEQ_CHANNELS {
                            self.disable_channel(i, voices);
                        }
                        for v in voices.iter_mut().take(MUSIC_VOICE_COUNT) {
                            v.releasing = true;
                        }
                        return;
                    }
                    self.state.depth -= 1;
                    self.state.pc = self.state.stack[self.state.depth as usize];
                }
                0xFD => {
                    self.delay = self.state.read_compressed_u16(seq).unwrap_or(1).max(1);
                    return;
                }
                0xFE => {
                    self.delay = 1;
                    return;
                }
                0xFC => {
                    let Some(dest) = self.state.read_u16(seq) else {
                        return;
                    };
                    if (self.state.depth as usize) < 4 {
                        self.state.stack[self.state.depth as usize] = self.state.pc;
                        self.state.depth += 1;
                        self.state.pc = dest;
                    }
                }
                0xF8 => {
                    let iters = self.state.read_u8(seq).unwrap_or(1);
                    if (self.state.depth as usize) < 4 {
                        let d = self.state.depth as usize;
                        self.state.rem_loop[d] = iters;
                        self.state.stack[d] = self.state.pc;
                        self.state.depth += 1;
                    }
                }
                0xF7 if self.state.depth > 0 => {
                    let idx = (self.state.depth - 1) as usize;
                    self.state.rem_loop[idx] = self.state.rem_loop[idx].wrapping_sub(1);
                    if self.state.rem_loop[idx] != 0 {
                        self.state.pc = self.state.stack[idx];
                    } else {
                        self.state.depth -= 1;
                    }
                }
                0xFB | 0xFA | 0xF9 | 0xF5 => {
                    let Some(dest) = self.state.read_u16(seq) else {
                        return;
                    };
                    let take = match cmd {
                        0xFB => true,
                        0xFA => value == 0,
                        0xF9 => value < 0,
                        _ => value >= 0,
                    };
                    if take {
                        self.state.pc = dest;
                    }
                }
                0xF2 => {
                    let _ = self.state.read_u8(seq);
                }
                0xF1 => {}
                0xDF => {
                    self.transposition = self.state.read_u8(seq).unwrap_or(0) as i8;
                }
                0xDE => {
                    let d = self.state.read_u8(seq).unwrap_or(0) as i8;
                    self.transposition = self.transposition.wrapping_add(d);
                }
                0xDD => {
                    let bpm = u16::from(self.state.read_u8(seq).unwrap_or(120)).max(1);
                    self.tempo = bpm
                        .saturating_mul(48)
                        .min(TEMPO_INTERNAL_TO_EXTERNAL as u16);
                }
                0xDC => {
                    let d = i32::from(self.state.read_u8(seq).unwrap_or(0) as i8) * 48;
                    self.tempo = (i32::from(self.tempo) + d)
                        .clamp(48, TEMPO_INTERNAL_TO_EXTERNAL as i32)
                        as u16;
                }
                0xDB => {
                    self.vol_q7 = self.state.read_u8(seq).unwrap_or(127).min(127);
                }
                0xDA => {
                    let dv = self.state.read_u8(seq).unwrap_or(0) as i8;
                    self.vol_q7 = (i16::from(self.vol_q7) + i16::from(dv)).clamp(0, 127) as u8;
                }
                0xD7 => {
                    if let Some(mask) = self.state.read_u16(seq) {
                        for i in 0..MAX_SEQ_CHANNELS {
                            if (mask & (1 << i)) != 0 {
                                self.disable_channel(i, voices);
                                self.channels[i] = M64Channel {
                                    initialized: true,
                                    bank_id: self.primary_bank,
                                    ..M64Channel::INACTIVO
                                };
                            }
                        }
                    }
                }
                0xD6 => {
                    if let Some(mask) = self.state.read_u16(seq) {
                        for i in 0..MAX_SEQ_CHANNELS {
                            if (mask & (1 << i)) != 0 {
                                self.disable_channel(i, voices);
                            }
                        }
                    }
                }
                0xD5 | 0xD3 | 0xD0 => {
                    let _ = self.state.read_u8(seq);
                }
                0xD4 => {}
                0xD2 => {
                    if let Some(off) = self.state.read_u16(seq) {
                        self.short_vel_off = off;
                    }
                }
                0xD1 => {
                    if let Some(off) = self.state.read_u16(seq) {
                        self.short_dur_off = off;
                    }
                }
                0xCC => {
                    value = i32::from(self.state.read_u8(seq).unwrap_or(0));
                }
                0xC9 => {
                    value &= i32::from(self.state.read_u8(seq).unwrap_or(0));
                }
                0xC8 => {
                    value -= i32::from(self.state.read_u8(seq).unwrap_or(0));
                }
                c if c < 0xC0 => {
                    let lo = usize::from(c & 0x0F);
                    match c & 0xF0 {
                        0x00 => {
                            value = i32::from(self.channels[lo].finished);
                        }
                        0x50 => {
                            value -= i32::from(self.variation);
                        }
                        0x70 => {
                            self.variation = value as i8;
                        }
                        0x80 => {
                            value = i32::from(self.variation);
                        }
                        0x90 => {
                            if let Some(off) = self.state.read_u16(seq) {
                                let bank = self.primary_bank;
                                self.enable_channel_at(lo, bank, off, voices);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    fn step_channel(
        &mut self,
        ch_idx: usize,
        seq: &[u8],
        insts: &[VadpcmInstrument],
        tbl: &[u8],
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
        sr: u32,
    ) {
        if self.channels[ch_idx].delay > 1 {
            self.channels[ch_idx].delay -= 1;
        } else {
            let mut value: i32 = 0;
            for _ in 0..96 {
                let Some(cmd) = self.channels[ch_idx].state.read_u8(seq) else {
                    self.disable_channel(ch_idx, voices);
                    break;
                };
                match cmd {
                    0xFF => {
                        let d = self.channels[ch_idx].state.depth;
                        if d == 0 {
                            self.disable_channel(ch_idx, voices);
                            break;
                        }
                        let nd = d - 1;
                        self.channels[ch_idx].state.depth = nd;
                        self.channels[ch_idx].state.pc =
                            self.channels[ch_idx].state.stack[nd as usize];
                    }
                    0xF3 => {
                        self.channels[ch_idx].delay = u16::MAX;
                        break;
                    }
                    0xFD => {
                        self.channels[ch_idx].delay = self.channels[ch_idx]
                            .state
                            .read_compressed_u16(seq)
                            .unwrap_or(1)
                            .max(1);
                        break;
                    }
                    0xFE => {
                        self.channels[ch_idx].delay = 1;
                        break;
                    }
                    0xFC => {
                        let Some(dest) = self.channels[ch_idx].state.read_u16(seq) else {
                            break;
                        };
                        let d = self.channels[ch_idx].state.depth as usize;
                        if d < 4 {
                            self.channels[ch_idx].state.stack[d] = self.channels[ch_idx].state.pc;
                            self.channels[ch_idx].state.depth += 1;
                            self.channels[ch_idx].state.pc = dest;
                        }
                    }
                    0xF8 => {
                        let iters = self.channels[ch_idx].state.read_u8(seq).unwrap_or(1);
                        let d = self.channels[ch_idx].state.depth as usize;
                        if d < 4 {
                            self.channels[ch_idx].state.rem_loop[d] = iters;
                            self.channels[ch_idx].state.stack[d] = self.channels[ch_idx].state.pc;
                            self.channels[ch_idx].state.depth += 1;
                        }
                    }
                    0xF7 => {
                        let d = self.channels[ch_idx].state.depth;
                        if d > 0 {
                            let idx = (d - 1) as usize;
                            let rem = self.channels[ch_idx].state.rem_loop[idx].wrapping_sub(1);
                            self.channels[ch_idx].state.rem_loop[idx] = rem;
                            if rem != 0 {
                                self.channels[ch_idx].state.pc =
                                    self.channels[ch_idx].state.stack[idx];
                            } else {
                                self.channels[ch_idx].state.depth -= 1;
                            }
                        }
                    }
                    0xF6 => {
                        self.channels[ch_idx].state.depth =
                            self.channels[ch_idx].state.depth.saturating_sub(1);
                    }
                    0xFB | 0xFA | 0xF9 | 0xF5 => {
                        let Some(dest) = self.channels[ch_idx].state.read_u16(seq) else {
                            break;
                        };
                        let take = match cmd {
                            0xFB => true,
                            0xFA => value == 0,
                            0xF9 => value < 0,
                            _ => value >= 0,
                        };
                        if take {
                            self.channels[ch_idx].state.pc = dest;
                        }
                    }
                    0xF2 => {
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                    }
                    0xF1 => {}
                    0xE4 if value >= 0 => {
                        let off = self.channels[ch_idx]
                            .dyn_table
                            .saturating_add((value as u16) * 2)
                            as usize;
                        if let Some(bytes) = seq.get(off..off + 2) {
                            let dest = u16::from_be_bytes([bytes[0], bytes[1]]);
                            let d = self.channels[ch_idx].state.depth as usize;
                            if d < 4 {
                                self.channels[ch_idx].state.stack[d] =
                                    self.channels[ch_idx].state.pc;
                                self.channels[ch_idx].state.depth += 1;
                                self.channels[ch_idx].state.pc = dest;
                            }
                        }
                    }
                    0xE3 | 0xD9 | 0xD8 | 0xD7 | 0xD6 | 0xD4 | 0xD3 | 0xD2 | 0xD1 | 0xD0 | 0xCA => {
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                    }
                    0xE2 | 0xE1 => {
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                    }
                    0xE0 => {
                        self.channels[ch_idx].vol_scale_q7 =
                            self.channels[ch_idx].state.read_u8(seq).unwrap_or(128);
                    }
                    0xDF => {
                        self.channels[ch_idx].vol_q7 = self.channels[ch_idx]
                            .state
                            .read_u8(seq)
                            .unwrap_or(127)
                            .min(127);
                    }
                    0xDE => {
                        self.channels[ch_idx].freq_scale_q15 =
                            self.channels[ch_idx].state.read_u16(seq).unwrap_or(32_768);
                    }
                    0xDD => {
                        self.channels[ch_idx].pan = self.channels[ch_idx]
                            .state
                            .read_u8(seq)
                            .unwrap_or(64)
                            .min(127);
                    }
                    0xDC => {
                        self.channels[ch_idx].pan_channel_weight = self.channels[ch_idx]
                            .state
                            .read_u8(seq)
                            .unwrap_or(128)
                            .min(128);
                    }
                    0xDB => {
                        self.channels[ch_idx].transposition =
                            self.channels[ch_idx].state.read_u8(seq).unwrap_or(0) as i8;
                    }
                    0xDA => {
                        let _ = self.channels[ch_idx].state.read_u16(seq);
                    }
                    0xCC => {
                        value = i32::from(self.channels[ch_idx].state.read_u8(seq).unwrap_or(0));
                    }
                    0xCB => {
                        if let Some(base) = self.channels[ch_idx].state.read_u16(seq) {
                            let idx = (i32::from(base) + value).max(0) as usize;
                            value = i32::from(seq.get(idx).copied().unwrap_or(0));
                        }
                    }
                    0xC9 => {
                        value &= i32::from(self.channels[ch_idx].state.read_u8(seq).unwrap_or(0));
                    }
                    0xC8 => {
                        value -= i32::from(self.channels[ch_idx].state.read_u8(seq).unwrap_or(0));
                    }
                    0xC7 => {
                        let _ = self.channels[ch_idx].state.read_u8(seq);
                        let _ = self.channels[ch_idx].state.read_u16(seq);
                    }
                    0xC6 => {
                        let idx = self.channels[ch_idx].state.read_u8(seq).unwrap_or(0);
                        self.channels[ch_idx].bank_id = if idx > 0 && self.secondary_bank != 0xFF {
                            self.secondary_bank
                        } else {
                            self.primary_bank
                        };
                    }
                    0xC5 if value >= 0 => {
                        let off = self.channels[ch_idx]
                            .dyn_table
                            .saturating_add((value as u16) * 2)
                            as usize;
                        if let Some(bytes) = seq.get(off..off + 2) {
                            self.channels[ch_idx].dyn_table =
                                u16::from_be_bytes([bytes[0], bytes[1]]);
                        }
                    }
                    0xC4 => self.channels[ch_idx].large_notes = true,
                    0xC3 => self.channels[ch_idx].large_notes = false,
                    0xC2 => {
                        if let Some(off) = self.channels[ch_idx].state.read_u16(seq) {
                            self.channels[ch_idx].dyn_table = off;
                        }
                    }
                    0xC1 => {
                        self.channels[ch_idx].inst_id =
                            self.channels[ch_idx].state.read_u8(seq).unwrap_or(0);
                    }
                    c if c < 0xC0 => {
                        let lo = usize::from(c & 0x0F);
                        match c & 0xF0 {
                            0x00 if lo < LAYERS_PER_CHANNEL => {
                                value = i32::from(self.channels[ch_idx].layers[lo].finished);
                            }
                            0x10 => {
                                if let Some(off) = self.channels[ch_idx].state.read_u16(seq) {
                                    let bank = self.channels[ch_idx].bank_id;
                                    self.enable_channel_at(lo, bank, off, voices);
                                }
                            }
                            0x20 => {
                                self.disable_channel(lo, voices);
                            }
                            0x30 => {
                                let idx = usize::from(
                                    self.channels[ch_idx].state.read_u8(seq).unwrap_or(0),
                                ) & 7;
                                self.channels[lo].io[idx] = value as i8;
                            }
                            0x40 => {
                                let idx = usize::from(
                                    self.channels[ch_idx].state.read_u8(seq).unwrap_or(0),
                                ) & 7;
                                value = i32::from(self.channels[lo].io[idx]);
                            }
                            0x50 => {
                                value -= i32::from(self.channels[ch_idx].io[lo & 7]);
                            }
                            0x60 => {}
                            0x70 => {
                                self.channels[ch_idx].io[lo & 7] = value as i8;
                            }
                            0x80 => {
                                value = i32::from(self.channels[ch_idx].io[lo & 7]);
                                if lo < 4 {
                                    self.channels[ch_idx].io[lo] = -1;
                                }
                            }
                            0x90 => {
                                if let Some(off) = self.channels[ch_idx].state.read_u16(seq) {
                                    if lo < LAYERS_PER_CHANNEL {
                                        self.release_layer_voice(ch_idx, lo, voices);
                                        let mut ly = M64Layer::INACTIVA;
                                        ly.enabled = true;
                                        ly.finished = false;
                                        ly.state.pc = off;
                                        ly.delay = 1;
                                        self.channels[ch_idx].layers[lo] = ly;
                                    }
                                }
                            }
                            0xA0 if lo < LAYERS_PER_CHANNEL => {
                                self.release_layer_voice(ch_idx, lo, voices);
                                self.channels[ch_idx].layers[lo].enabled = false;
                                self.channels[ch_idx].layers[lo].finished = true;
                            }
                            0xB0 if value >= 0 && lo < LAYERS_PER_CHANNEL => {
                                let off = self.channels[ch_idx]
                                    .dyn_table
                                    .saturating_add((value as u16) * 2)
                                    as usize;
                                if let Some(bytes) = seq.get(off..off + 2) {
                                    let dest = u16::from_be_bytes([bytes[0], bytes[1]]);
                                    self.release_layer_voice(ch_idx, lo, voices);
                                    let mut ly = M64Layer::INACTIVA;
                                    ly.enabled = true;
                                    ly.finished = false;
                                    ly.state.pc = dest;
                                    ly.delay = 1;
                                    self.channels[ch_idx].layers[lo] = ly;
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }

        for ly_idx in 0..LAYERS_PER_CHANNEL {
            if self.channels[ch_idx].layers[ly_idx].enabled {
                self.step_layer(ch_idx, ly_idx, seq, insts, tbl, voices, sr);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_layer(
        &mut self,
        ch_idx: usize,
        ly_idx: usize,
        seq: &[u8],
        insts: &[VadpcmInstrument],
        tbl: &[u8],
        voices: &mut [VadpcmVoice; MAX_VADPCM_VOICES],
        sr: u32,
    ) {
        if self.channels[ch_idx].layers[ly_idx].gate_rem > 0 {
            self.channels[ch_idx].layers[ly_idx].gate_rem -= 1;
            if self.channels[ch_idx].layers[ly_idx].gate_rem == 0
                && !self.channels[ch_idx].layers[ly_idx].continuous
            {
                self.release_layer_voice(ch_idx, ly_idx, voices);
            }
        }

        if self.channels[ch_idx].layers[ly_idx].delay > 1 {
            self.channels[ch_idx].layers[ly_idx].delay -= 1;
            return;
        }

        let large_notes = self.channels[ch_idx].large_notes;
        let mut note_cmd: Option<u8> = None;

        for _ in 0..64 {
            let Some(cmd) = self.channels[ch_idx].layers[ly_idx].state.read_u8(seq) else {
                self.release_layer_voice(ch_idx, ly_idx, voices);
                self.channels[ch_idx].layers[ly_idx].enabled = false;
                self.channels[ch_idx].layers[ly_idx].finished = true;
                return;
            };
            if cmd <= 0xC0 {
                note_cmd = Some(cmd);
                break;
            }
            match cmd {
                0xFF => {
                    let d = self.channels[ch_idx].layers[ly_idx].state.depth;
                    if d == 0 {
                        self.release_layer_voice(ch_idx, ly_idx, voices);
                        self.channels[ch_idx].layers[ly_idx].enabled = false;
                        self.channels[ch_idx].layers[ly_idx].finished = true;
                        return;
                    }
                    let nd = d - 1;
                    self.channels[ch_idx].layers[ly_idx].state.depth = nd;
                    self.channels[ch_idx].layers[ly_idx].state.pc =
                        self.channels[ch_idx].layers[ly_idx].state.stack[nd as usize];
                }
                0xFC => {
                    let Some(dest) = self.channels[ch_idx].layers[ly_idx].state.read_u16(seq)
                    else {
                        return;
                    };
                    let d = self.channels[ch_idx].layers[ly_idx].state.depth as usize;
                    if d < 4 {
                        self.channels[ch_idx].layers[ly_idx].state.stack[d] =
                            self.channels[ch_idx].layers[ly_idx].state.pc;
                        self.channels[ch_idx].layers[ly_idx].state.depth += 1;
                        self.channels[ch_idx].layers[ly_idx].state.pc = dest;
                    }
                }
                0xFB => {
                    if let Some(dest) = self.channels[ch_idx].layers[ly_idx].state.read_u16(seq) {
                        self.channels[ch_idx].layers[ly_idx].state.pc = dest;
                    }
                }
                0xF8 => {
                    let iters = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(1);
                    let d = self.channels[ch_idx].layers[ly_idx].state.depth as usize;
                    if d < 4 {
                        self.channels[ch_idx].layers[ly_idx].state.rem_loop[d] = iters;
                        self.channels[ch_idx].layers[ly_idx].state.stack[d] =
                            self.channels[ch_idx].layers[ly_idx].state.pc;
                        self.channels[ch_idx].layers[ly_idx].state.depth += 1;
                    }
                }
                0xF7 => {
                    let d = self.channels[ch_idx].layers[ly_idx].state.depth;
                    if d > 0 {
                        let idx = (d - 1) as usize;
                        let rem = self.channels[ch_idx].layers[ly_idx].state.rem_loop[idx]
                            .wrapping_sub(1);
                        self.channels[ch_idx].layers[ly_idx].state.rem_loop[idx] = rem;
                        if rem != 0 {
                            self.channels[ch_idx].layers[ly_idx].state.pc =
                                self.channels[ch_idx].layers[ly_idx].state.stack[idx];
                        } else {
                            self.channels[ch_idx].layers[ly_idx].state.depth -= 1;
                        }
                    }
                }
                0xF4 => {
                    let rel = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(0) as i8;
                    self.channels[ch_idx].layers[ly_idx].state.pc =
                        (i32::from(self.channels[ch_idx].layers[ly_idx].state.pc) + i32::from(rel))
                            .max(0) as u16;
                }
                0xC1 => {
                    self.channels[ch_idx].layers[ly_idx].vel_q7 = self.channels[ch_idx].layers
                        [ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(110)
                        .min(127);
                }
                0xC2 => {
                    self.channels[ch_idx].layers[ly_idx].transposition =
                        self.channels[ch_idx].layers[ly_idx]
                            .state
                            .read_u8(seq)
                            .unwrap_or(0) as i8;
                }
                0xC3 => {
                    self.channels[ch_idx].layers[ly_idx].short_default_play_pct =
                        self.channels[ch_idx].layers[ly_idx]
                            .state
                            .read_compressed_u16(seq)
                            .unwrap_or(24);
                }
                0xC4 => self.channels[ch_idx].layers[ly_idx].continuous = true,
                0xC5 => self.channels[ch_idx].layers[ly_idx].continuous = false,
                0xC6 => {
                    self.channels[ch_idx].layers[ly_idx].inst_override = self.channels[ch_idx]
                        .layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(0xFF);
                }
                0xC7 => {
                    let mode = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(0);
                    let _target = self.channels[ch_idx].layers[ly_idx].state.read_u8(seq);
                    if (mode & 0x80) != 0 {
                        let _ = self.channels[ch_idx].layers[ly_idx].state.read_u8(seq);
                    } else {
                        let _ = self.channels[ch_idx].layers[ly_idx]
                            .state
                            .read_compressed_u16(seq);
                    }
                }
                0xC8 | 0xCC => {}
                0xC9 => {
                    self.channels[ch_idx].layers[ly_idx].note_duration = self.channels[ch_idx]
                        .layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(200);
                }
                0xCA => {
                    self.channels[ch_idx].layers[ly_idx].pan = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(64)
                        .min(127);
                }
                0xCB => {
                    let _ = self.channels[ch_idx].layers[ly_idx].state.read_u16(seq);
                    let _ = self.channels[ch_idx].layers[ly_idx].state.read_u8(seq);
                }
                0xCD | 0xCE => {
                    let _ = self.channels[ch_idx].layers[ly_idx].state.read_u8(seq);
                }
                c if (c & 0xF0) == 0xD0 => {
                    let idx = usize::from(c & 0x0F);
                    let v = if self.short_vel_off != u16::MAX {
                        seq.get(self.short_vel_off as usize + idx)
                            .copied()
                            .unwrap_or(DEFAULT_VEL_TABLE[idx])
                    } else {
                        DEFAULT_VEL_TABLE[idx]
                    };
                    self.channels[ch_idx].layers[ly_idx].vel_q7 = v.min(127);
                }
                c if (c & 0xF0) == 0xE0 => {
                    let idx = usize::from(c & 0x0F);
                    let d = if self.short_dur_off != u16::MAX {
                        seq.get(self.short_dur_off as usize + idx)
                            .copied()
                            .unwrap_or(DEFAULT_DUR_TABLE[idx])
                    } else {
                        DEFAULT_DUR_TABLE[idx]
                    };
                    self.channels[ch_idx].layers[ly_idx].note_duration = d;
                }
                _ => {}
            }
        }

        let Some(cmd) = note_cmd else {
            return;
        };
        if cmd == 0xC0 {
            let d = self.channels[ch_idx].layers[ly_idx]
                .state
                .read_compressed_u16(seq)
                .unwrap_or(1)
                .max(1);
            self.channels[ch_idx].layers[ly_idx].delay = d;
            self.release_layer_voice(ch_idx, ly_idx, voices);
            return;
        }

        let semitone_raw = cmd & 0x3F;
        let play_pct = if large_notes {
            match cmd & 0xC0 {
                0x00 => {
                    let p = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_compressed_u16(seq)
                        .unwrap_or(24);
                    let vel = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(110)
                        .min(127);
                    let dur = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(200);
                    self.channels[ch_idx].layers[ly_idx].vel_q7 = vel;
                    self.channels[ch_idx].layers[ly_idx].note_duration = dur;
                    self.channels[ch_idx].layers[ly_idx].play_percentage = p;
                    p
                }
                0x40 => {
                    let p = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_compressed_u16(seq)
                        .unwrap_or(24);
                    let vel = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(110)
                        .min(127);
                    self.channels[ch_idx].layers[ly_idx].vel_q7 = vel;
                    // `layer_note1` (`seqplayer.c:722`, `MUS-02`): `noteDuration = 0` (100 % sostenida).
                    self.channels[ch_idx].layers[ly_idx].note_duration = 0;
                    self.channels[ch_idx].layers[ly_idx].play_percentage = p;
                    p
                }
                _ => {
                    let p = self.channels[ch_idx].layers[ly_idx].play_percentage;
                    let vel = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(110)
                        .min(127);
                    let dur = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_u8(seq)
                        .unwrap_or(200);
                    self.channels[ch_idx].layers[ly_idx].vel_q7 = vel;
                    self.channels[ch_idx].layers[ly_idx].note_duration = dur;
                    p
                }
            }
        } else {
            match cmd & 0xC0 {
                0x00 => {
                    let p = self.channels[ch_idx].layers[ly_idx]
                        .state
                        .read_compressed_u16(seq)
                        .unwrap_or(24);
                    self.channels[ch_idx].layers[ly_idx].play_percentage = p;
                    p
                }
                0x40 => self.channels[ch_idx].layers[ly_idx].short_default_play_pct,
                _ => self.channels[ch_idx].layers[ly_idx].play_percentage,
            }
        };

        let delay = play_pct.max(1);
        // `seqplayer.c:501, 762` (`MUS-02`): `noteDuration` codifica la fracción de silencio al
        // final de la nota (`0` = 100 % ligada, `229` = staccato corto).
        let off_ticks = ((u32::from(self.channels[ch_idx].layers[ly_idx].note_duration)
            * u32::from(delay))
            >> 8) as u16;
        let gate = delay.saturating_sub(off_ticks).max(1);
        self.channels[ch_idx].layers[ly_idx].delay = delay;
        self.channels[ch_idx].layers[ly_idx].gate_rem = gate;

        let eff_inst = if self.channels[ch_idx].layers[ly_idx].inst_override != 0xFF {
            self.channels[ch_idx].layers[ly_idx].inst_override
        } else {
            self.channels[ch_idx].inst_id
        };
        let bank_id = self.channels[ch_idx].bank_id;

        let (lookup_inst, note_idx, is_drum) = if eff_inst == 0x7F {
            let d = (i16::from(semitone_raw)
                + i16::from(self.channels[ch_idx].transposition)
                + i16::from(self.channels[ch_idx].layers[ly_idx].transposition))
            .clamp(0, 63) as u8;
            (0x80 | d, d, true)
        } else {
            let n = (i16::from(semitone_raw)
                + i16::from(self.transposition)
                + i16::from(self.channels[ch_idx].transposition)
                + i16::from(self.channels[ch_idx].layers[ly_idx].transposition))
            .clamp(0, 127) as u8;
            (eff_inst, n, false)
        };

        let Some((inst_idx, inst)) = find_vadpcm_zone(insts, bank_id, lookup_inst, note_idx) else {
            return;
        };

        let freq_note = if is_drum {
            1.0
        } else {
            NOTE_FREQUENCIES[note_idx as usize]
        };
        let ch_fscale = f32::from(self.channels[ch_idx].freq_scale_q15) / 32_768.0;
        let rate_scale = N64_BASE_RATE_HZ / (sr.max(8_000) as f32);
        let step_q16 = ((inst.tuning_q16 as f32) * freq_note * ch_fscale * rate_scale) as u32;

        let vel = i32::from(self.channels[ch_idx].layers[ly_idx].vel_q7);
        if (self.channel_mute_mask & (1_u16 << (ch_idx as u16))) != 0 {
            return;
        }
        let ch_vol = (i32::from(self.channels[ch_idx].vol_q7)
            * i32::from(self.channels[ch_idx].vol_scale_q7))
            >> 7;
        let master = i32::from(self.vol_q7);
        // `seqplayer.c:736` (`MUS-02`) & `playback.c:615` (`SIN-04` `#214`): curva cuadrática de
        // velocidad y ganancia nominal de ~23 040 unidades al máximo frente a los SFX (`26 000`).
        let vel_sq = (vel * vel) / 127;
        let vol_q15 = ((((vel_sq * ch_vol) >> 7) * master * 182) >> 7).clamp(0, 23_040);
        // `effects.c:69-77` (`MUS-19` / `SIN-19`): mezcla ponderada `canal * peso + capa * (128 - peso)`.
        let w = u16::from(self.channels[ch_idx].pan_channel_weight);
        let ch_pan = u16::from(self.channels[ch_idx].pan);
        let ly_pan = u16::from(if is_drum {
            inst.pan
        } else {
            self.channels[ch_idx].layers[ly_idx].pan
        });
        let pan = (((ch_pan * w) + (ly_pan * 128_u16.saturating_sub(w))) >> 7).min(127) as u8;

        let prev_slot = self.channels[ch_idx].layers[ly_idx].voice_slot as usize;
        let reuse = prev_slot < MUSIC_VOICE_COUNT
            && self.channels[ch_idx].layers[ly_idx].continuous
            && voices[prev_slot].active
            && voices[prev_slot].owner_ch == ch_idx as u8
            && voices[prev_slot].owner_ly == ly_idx as u8;
        let slot = if reuse {
            prev_slot
        } else {
            self.release_layer_voice(ch_idx, ly_idx, voices);
            alloc_music_voice(voices)
        };
        voices[slot].trigger(inst_idx, inst, tbl, step_q16, vol_q15, pan);
        voices[slot].owner_ch = ch_idx as u8;
        voices[slot].owner_ly = ly_idx as u8;
        self.channels[ch_idx].layers[ly_idx].voice_slot = slot as u8;
    }
}

fn find_vadpcm_zone(
    insts: &[VadpcmInstrument],
    bank_id: u8,
    inst_id: u8,
    note: u8,
) -> Option<(u16, &VadpcmInstrument)> {
    // La tabla está ordenada por `(bank_id, inst_id, key_lo)`.
    let start = insts.partition_point(|z| (z.bank_id, z.inst_id) < (bank_id, inst_id));
    for (rel, z) in insts.get(start..)?.iter().enumerate() {
        if z.bank_id != bank_id || z.inst_id != inst_id {
            break;
        }
        if note >= z.key_lo && note <= z.key_hi {
            let idx = u16::try_from(start + rel).ok()?;
            return Some((idx, z));
        }
    }
    None
}

fn alloc_music_voice(voices: &[VadpcmVoice; MAX_VADPCM_VOICES]) -> usize {
    for (i, v) in voices.iter().take(MUSIC_VOICE_COUNT).enumerate() {
        if !v.active {
            return i;
        }
    }
    let mut best = 0;
    let mut best_score = 0_u32;
    for (i, v) in voices.iter().take(MUSIC_VOICE_COUNT).enumerate() {
        let score = v
            .age
            .saturating_add(if v.releasing { 0x1000_0000 } else { 0 });
        if score >= best_score {
            best_score = score;
            best = i;
        }
    }
    best
}

/// Nota procedural de respaldo `(frecuencia_hz_melodia, frecuencia_hz_bajo)`.
type PasoMusical = (u16, u16);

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
    (659, 165),
    (659, 196),
    (587, 147),
];

/// Motor de audio PCM estéreo `no_std` con soporte `VADPCM` + `.m64` N64 original.
pub struct AudioEngine {
    /// Buffer de muestras PCM para DMA.
    buffer: [AudioSample; AUDIO_BUFFER_CAPACITY],
    /// Frecuencia de muestreo en Hz (`22050` por defecto, `24000` en `ES8311`).
    sample_rate: u32,
    /// Archivo zero-copy con los bancos `@sound ctl/tbl us` y secuencias `.m64`.
    assets: Option<AssetArchive<'static>>,
    /// Espejo opcional en PSRAM Octal de la tabla de instrumentos VADPCM.
    audio_insts_override: Option<&'static [VadpcmInstrument]>,
    /// Espejo opcional en PSRAM Octal de las tramas crudas `audio_tbl` (`2.16 MiB`).
    audio_tbl_override: Option<&'static [u8]>,
    /// Voces `VADPCM` activas (`10` música + `1` voz de Mario + `4` ranuras SFX con prioridad).
    voices: [VadpcmVoice; MAX_VADPCM_VOICES],
    /// Prioridad del clip activo en `VOICE_SLOT_MARIO` y en cada una de las 4 ranuras `SFX_VOICE_START..`.
    mario_voice_prio: u8,
    sfx_voice_prios: [u8; SFX_VOICE_COUNT],
    /// Secuenciador `.m64` multipista.
    seq: M64Sequencer,
    /// Rotación `0..3` de gritos de salto de Mario (*"Hoo!" / "Wah!" / "Yah!"*).
    jump_voice_cycle: u8,
    /// Contador `0..8` de tono ascendente para monedas rojas.
    red_coin_pitch: u8,
    /// 5 ranuras procedurales concurrentes de respaldo cuando no hay ROM cargada (`SFX-01`).
    proc_sfx: [ProceduralSfxSlot; PROCEDURAL_SFX_SLOTS],
    /// Tema musical de fondo activo.
    pub current_track: MusicTrack,
    /// Modo de mezcla estéreo/mono/auriculares seleccionado en `File Select`.
    pub sound_mode: SoundMode,
    track_step_sample: u32,
    track_note_idx: u16,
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
            assets: None,
            audio_insts_override: None,
            audio_tbl_override: None,
            voices: [VadpcmVoice::INACTIVA; MAX_VADPCM_VOICES],
            mario_voice_prio: 0,
            sfx_voice_prios: [0; SFX_VOICE_COUNT],
            seq: M64Sequencer::INACTIVO,
            jump_voice_cycle: 0,
            red_coin_pitch: 0,
            proc_sfx: [ProceduralSfxSlot::INACTIVO; PROCEDURAL_SFX_SLOTS],
            current_track: MusicTrack::None,
            sound_mode: SoundMode::Stereo,
            track_step_sample: 0,
            track_note_idx: 0,
            lead_osc: 0,
            bass_osc: 0,
        }
    }

    /// Número de voces de efectos/voz en primer plano actualmente sonando (`0..=5`).
    #[must_use]
    pub fn active_foreground_sfx_count(&self) -> usize {
        if self.has_n64_rom_audio() {
            self.voices[VOICE_SLOT_MARIO..]
                .iter()
                .filter(|v| v.active)
                .count()
        } else {
            self.proc_sfx.iter().filter(|s| s.sfx.is_some()).count()
        }
    }

    /// Vincula el blob de assets con bancos `VADPCM` y secuencias `.m64` reales de la ROM US.
    pub fn set_assets(&mut self, archive: AssetArchive<'static>) {
        self.assets = Some(archive);
        let track = self.current_track;
        self.current_track = MusicTrack::None;
        if track != MusicTrack::None {
            self.play_music(track);
        }
    }

    /// Sustituye las tablas `VADPCM` en Flash XIP por espejos en PSRAM Octal de 8 bits.
    pub fn set_audio_overrides(
        &mut self,
        insts: Option<&'static [VadpcmInstrument]>,
        tbl: Option<&'static [u8]>,
    ) {
        self.audio_insts_override = insts.filter(|s| !s.is_empty());
        self.audio_tbl_override = tbl.filter(|s| !s.is_empty());
    }

    #[inline]
    fn active_vadpcm_tables(&self) -> Option<(&'static [VadpcmInstrument], &'static [u8])> {
        let archive = self.assets?;
        let insts = self
            .audio_insts_override
            .or_else(|| archive.audio_instruments())?;
        let tbl = self.audio_tbl_override.or_else(|| archive.audio_tbl())?;
        Some((insts, tbl))
    }

    /// Indica si el motor dispone de bancos `VADPCM` reales de N64 en el blob activo.
    #[must_use]
    pub fn has_n64_rom_audio(&self) -> bool {
        self.active_vadpcm_tables()
            .is_some_and(|(_, t)| !t.is_empty())
    }

    /// Reinicia la escala ascendente de monedas rojas al cambiar de área.
    pub fn reset_red_coin_pitch(&mut self) {
        self.red_coin_pitch = 0;
    }

    /// Dispara directamente una secuencia `.m64` por su `seq_id` (`0x01..=0x22`).
    pub fn play_seq_id(&mut self, seq_id: u8) {
        self.play_seq_id_with_variation(seq_id, 0);
    }

    /// Igual que [`AudioEngine::play_seq_id`], fijando `SEQ_VARIATION` (p. ej. `-1` en `SEQ_MENU_GAME_OVER`).
    pub fn play_seq_id_with_variation(&mut self, seq_id: u8, variation: i8) {
        let Some(archive) = self.assets else {
            return;
        };
        let Some((entry, _)) = archive.audio_sequence_bytes(seq_id) else {
            return;
        };
        if self.seq.enabled && self.seq.active_seq_id == seq_id && self.seq.variation == variation {
            return;
        }
        let keep_mute = self.seq.channel_mute_mask;
        self.seq.start(
            seq_id,
            entry.primary_bank,
            entry.secondary_bank,
            &mut self.voices,
        );
        self.seq.variation = variation;
        self.seq.channel_mute_mask = keep_mute;
    }

    /// Configura el modo de salida (`Stereo`, `Mono`, `Headset`).
    pub fn set_sound_mode(&mut self, mode: SoundMode) {
        self.sound_mode = mode;
    }

    /// Silencia dinámicamente canales `.m64` concretos (p. ej. bajo el agua, nana Piranha o carrusel BBH).
    pub fn set_channel_mute_mask(&mut self, mask: u16) {
        self.seq.channel_mute_mask = mask;
    }

    /// Cambia el tema musical de fondo sólo si difiere del actual.
    pub fn play_music(&mut self, track: MusicTrack) {
        if self.current_track == track {
            return;
        }
        self.current_track = track;
        self.track_step_sample = 0;
        self.track_note_idx = 0;
        self.lead_osc = 0;
        self.bass_osc = 0;

        if self.has_n64_rom_audio() {
            let variation = if matches!(
                track,
                MusicTrack::GameOver | MusicTrack::WaterThemeVariation
            ) {
                -128
            } else {
                0
            };
            match track.seq_id() {
                Some(id) => self.play_seq_id_with_variation(id, variation),
                None => self.seq.stop(&mut self.voices),
            }
        }
    }

    fn enqueue_procedural_sfx(&mut self, sfx: SoundEffect) {
        let prio = sfx.priority();
        if let Some(slot) = self.proc_sfx.iter_mut().find(|s| s.sfx.is_none()) {
            *slot = ProceduralSfxSlot {
                sfx: Some(sfx),
                sample: 0,
                osc: 0,
                prio,
            };
            return;
        }
        let mut best_idx = 0_usize;
        let mut best_key = (self.proc_sfx[0].prio, u32::MAX - self.proc_sfx[0].sample);
        for (i, slot) in self.proc_sfx.iter().enumerate().skip(1) {
            let key = (slot.prio, u32::MAX - slot.sample);
            if key < best_key {
                best_key = key;
                best_idx = i;
            }
        }
        if prio >= self.proc_sfx[best_idx].prio {
            self.proc_sfx[best_idx] = ProceduralSfxSlot {
                sfx: Some(sfx),
                sample: 0,
                osc: 0,
                prio,
            };
        }
    }

    fn alloc_world_sfx_voice(&mut self, prio: u8) -> Option<usize> {
        for i in 0..SFX_VOICE_COUNT {
            if !self.voices[SFX_VOICE_START + i].active {
                self.sfx_voice_prios[i] = prio;
                return Some(SFX_VOICE_START + i);
            }
        }
        for i in 0..SFX_VOICE_COUNT {
            if self.voices[SFX_VOICE_START + i].releasing {
                self.sfx_voice_prios[i] = prio;
                return Some(SFX_VOICE_START + i);
            }
        }
        let mut best_i = 0_usize;
        let mut best_key = (
            self.sfx_voice_prios[0],
            u32::MAX - self.voices[SFX_VOICE_START].age,
        );
        for i in 1..SFX_VOICE_COUNT {
            let key = (
                self.sfx_voice_prios[i],
                u32::MAX - self.voices[SFX_VOICE_START + i].age,
            );
            if key < best_key {
                best_key = key;
                best_i = i;
            }
        }
        if prio >= self.sfx_voice_prios[best_i] {
            self.sfx_voice_prios[best_i] = prio;
            Some(SFX_VOICE_START + best_i)
        } else {
            None
        }
    }

    /// Dispara una voz de Mario o un efecto de sonido centrado (`vol = 26 000, pan = 64`).
    pub fn play_sfx(&mut self, sfx: SoundEffect) {
        if self.try_play_vadpcm_sfx_spatial(sfx, 26_000, 64) {
            return;
        }
        self.enqueue_procedural_sfx(sfx);
    }

    /// Dispara un efecto de sonido 3D atenuado por distancia y panoramizado respecto a la cámara Lakitu.
    pub fn play_sfx_3d(&mut self, sfx: SoundEffect, emitter: Vec3f, cam_pos: Vec3f, cam_yaw: i16) {
        let diff = emitter - cam_pos;
        let dist = diff.length();
        if dist > 4_800.0 {
            return;
        }
        let atten = (1.0 - (dist / 4_800.0)).clamp(0.12, 1.0);
        let vol = (26_000.0 * atten) as i32;
        // Proyección sobre el vector derecha de la cámara (`right = (coss(yaw), 0, -sins(yaw))`).
        let right_x = coss(cam_yaw);
        let right_z = -sins(cam_yaw);
        let lateral = if dist > 1.0 {
            ((diff.x * right_x + diff.z * right_z) / dist).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let pan = (64.0 + lateral * 52.0).clamp(8.0, 120.0) as u8;
        if self.try_play_vadpcm_sfx_spatial(sfx, vol, pan) {
            return;
        }
        self.enqueue_procedural_sfx(sfx);
    }

    fn try_play_vadpcm_sfx_spatial(&mut self, sfx: SoundEffect, vol_q15: i32, pan: u8) -> bool {
        let Some((insts, tbl)) = self.active_vadpcm_tables() else {
            return false;
        };

        let prio = sfx.priority();
        // `(es_voz_mario, bank_id, inst_id, pitch_mult)` verificado sobre `08_mario.json`,
        // `0A_mario_peach.json`, `01_terrain.json`, `05..09.json`.
        let (is_mario_voice, bank_id, inst_id, pitch_mul): (bool, u8, u8, f32) = match sfx {
            SoundEffect::MarioJump => {
                let c = self.jump_voice_cycle % 3;
                self.jump_voice_cycle = self.jump_voice_cycle.wrapping_add(1);
                // `08_mario`: 0 = Hoo, 1 = Wah, 2 = Yah.
                (true, 0x08, c, 1.0)
            }
            SoundEffect::MarioYahoo => (true, 0x08, 4, 1.0),
            SoundEffect::MarioItsAMe => (true, 0x0A, 8, 1.0),
            SoundEffect::MarioHereWeGo => (true, 0x08, 12, 1.0),
            SoundEffect::MarioLetsAGo => (true, 0x08, 26, 1.0),
            SoundEffect::MarioSoLongBowser => (true, 0x08, 22, 1.0),
            SoundEffect::MarioOof => (true, 0x08, 11, 1.0),
            SoundEffect::MarioMammaMia => (true, 0x0A, 11, 1.0),
            SoundEffect::MarioDamage => (true, 0x08, 10, 1.0),
            SoundEffect::Star => {
                // `MENU_STAR_SOUND` (`04:14`, campanilla limpia sin bucle, `SFX-12`).
                (false, 0x04, 14, 1.0)
            }
            SoundEffect::MarioStep => (false, 0x01, 0, 1.0),
            SoundEffect::MarioLand => (false, 0x01, 1, 1.0),
            SoundEffect::Coin => (false, 0x09, 3, 2.0),
            SoundEffect::RedCoin => {
                let semitones = self.red_coin_pitch.min(7);
                self.red_coin_pitch = (self.red_coin_pitch + 1).min(8);
                let mul = NOTE_FREQUENCIES[(39 + semitones) as usize];
                (false, 0x09, 3, 2.0 * mul)
            }
            SoundEffect::OneUp => (true, 0x08, 25, 1.0), // *"Yippee!"*
            SoundEffect::PowerUp => (true, 0x08, 24, 1.0), // *"Waha!"*
            SoundEffect::BowserRoar => (false, 0x06, 2, 0.9),
            SoundEffect::CannonFire => (false, 0x05, 2, 0.9),
            SoundEffect::DoorOpen => (false, 0x05, 4, 1.0),
            SoundEffect::DoorClose => (false, 0x05, 5, 1.0),
            SoundEffect::PauseOpen => (false, 0x09, 5, 1.0),
            SoundEffect::MenuMove => (false, 0x09, 0, 1.15),
            SoundEffect::MenuConfirm => (false, 0x06, 11, 1.0),
            SoundEffect::MenuBuzz => (false, 0x09, 4, 1.0),
            SoundEffect::MarioHello => (true, 0x08, 18, 1.0),
            SoundEffect::MarioPressStart => (true, 0x08, 19, 1.0),
            SoundEffect::MarioGameOver => (true, 0x08, 17, 1.0),
            SoundEffect::GoddardBoing => (true, 0x08, 20, 1.0),
            SoundEffect::MarioOkeyDokey => (true, 0x0A, 12, 1.0),
            SoundEffect::MarioHaha => (true, 0x08, 3, 1.0),
            SoundEffect::PipeExit => (false, 0x09, 2, 1.35),
            SoundEffect::PipeEnter => (false, 0x09, 2, 0.85),
            SoundEffect::FlyingFast => (false, 0x03, 6, 1.15),
            SoundEffect::MarioTired => (true, 0x08, 23, 1.0),
            SoundEffect::MarioDreaming => (true, 0x08, 21, 1.0),
            SoundEffect::MarioThankYouPlaying => (true, 0x0A, 14, 1.0),
            SoundEffect::PeachDearMario => (true, 0x0A, 15, 1.0),
            SoundEffect::PeachEndingLine(idx) => (true, 0x0A, 16 + (idx.min(7)), 1.0),
        };

        let slot = if is_mario_voice {
            let mv = &self.voices[VOICE_SLOT_MARIO];
            if mv.active && !mv.releasing && prio < self.mario_voice_prio {
                return true;
            }
            self.mario_voice_prio = prio;
            VOICE_SLOT_MARIO
        } else {
            let Some(s) = self.alloc_world_sfx_voice(prio) else {
                return true;
            };
            s
        };

        let Some((inst_idx, inst)) = find_vadpcm_zone(insts, bank_id, inst_id, 39) else {
            return false;
        };
        let rate_scale = N64_BASE_RATE_HZ / (self.sample_rate.max(8_000) as f32);
        let step_q16 = ((inst.tuning_q16 as f32) * pitch_mul * rate_scale) as u32;
        let vol_eff = if matches!(sfx, SoundEffect::MarioStep) {
            (vol_q15 / 2).max(3_500)
        } else {
            vol_q15
        };
        self.voices[slot].trigger(inst_idx, inst, tbl, step_q16, vol_eff, pan);
        // `SFX-05` (`#203`): los instrumentos con `loop_count != 0` (`06:11`, `09:3`, `05:2`, etc.)
        // deben pasar a `releasing` tras su ventana finita para no quedarse zumbando indefinidamente.
        if inst.loop_count != 0 {
            let gate_ms: u32 = match sfx {
                SoundEffect::MenuConfirm | SoundEffect::MenuMove => 110,
                SoundEffect::Coin | SoundEffect::RedCoin => 210,
                SoundEffect::CannonFire | SoundEffect::BowserRoar => 360,
                _ => 240,
            };
            self.voices[slot].sfx_gate_samples =
                ((self.sample_rate.max(8_000) * gate_ms) / 1_000).max(1);
        }
        true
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
        if let (Some(archive), Some((insts, tbl))) = (self.assets, self.active_vadpcm_tables()) {
            return self.next_n64_sample(archive, insts, tbl, sr);
        }

        let musica = self.sample_music_procedural(sr);
        let sfx = self.sample_all_sfx_procedural(sr);
        let mix = (i32::from(musica) + sfx).clamp(-28_000, 28_000) as i16;
        AudioSample {
            left: mix,
            right: mix,
        }
    }

    fn next_n64_sample(
        &mut self,
        archive: AssetArchive<'static>,
        insts: &[VadpcmInstrument],
        tbl: &[u8],
        sr: u32,
    ) -> AudioSample {
        self.seq.tick_sample_acc += SEQ_TICK_HZ;
        if self.seq.tick_sample_acc >= sr {
            self.seq.tick_sample_acc -= sr;
            if self.seq.enabled {
                if let Some((_, seq_bytes)) = archive.audio_sequence_bytes(self.seq.active_seq_id) {
                    self.seq
                        .tick_240hz(seq_bytes, insts, tbl, &mut self.voices, sr);
                }
            }
        }

        let mut mix_l = 0_i32;
        let mut mix_r = 0_i32;
        for v in &mut self.voices {
            if v.active {
                let (l, r) = v.next_stereo(insts, tbl);
                mix_l += l;
                mix_r += r;
            }
        }

        let p = self.sample_all_sfx_procedural(sr);
        mix_l += p;
        mix_r += p;

        let (out_l, out_r) = match self.sound_mode {
            SoundMode::Stereo => (mix_l, mix_r),
            SoundMode::Mono => {
                let m = (mix_l + mix_r) / 2;
                (m, m)
            }
            SoundMode::Headset => ((mix_l * 3 + mix_r) / 4, (mix_r * 3 + mix_l) / 4),
        };

        AudioSample {
            left: out_l.clamp(-30_000, 30_000) as i16,
            right: out_r.clamp(-30_000, 30_000) as i16,
        }
    }

    fn sample_music_procedural(&mut self, sr: u32) -> i16 {
        let (seq, dur_divisor): (&[PasoMusical], u32) = match self.current_track {
            MusicTrack::None => return 0,
            MusicTrack::MainTheme
            | MusicTrack::TitleTheme
            | MusicTrack::IntroCutscene
            | MusicTrack::RaceTheme => (&SEQ_MAIN_THEME, 6),
            MusicTrack::CastleTheme
            | MusicTrack::FileSelect
            | MusicTrack::CreditsTheme
            | MusicTrack::PeachMessage
            | MusicTrack::EndingCutscene
            | MusicTrack::PiranhaLullaby => (&SEQ_CASTLE_THEME, 5),
            MusicTrack::WaterTheme | MusicTrack::WaterThemeVariation | MusicTrack::SnowTheme => {
                (&SEQ_WATER_THEME, 4)
            }
            MusicTrack::CaveTheme
            | MusicTrack::SpookyTheme
            | MusicTrack::HotTheme
            | MusicTrack::MerryGoRound
            | MusicTrack::EndlessStairs
            | MusicTrack::GameOver => (&SEQ_CAVE_THEME, 5),
            MusicTrack::BowserTheme
            | MusicTrack::BossTheme
            | MusicTrack::KoopaBossTheme
            | MusicTrack::FinalBowserTheme => (&SEQ_BOWSER_THEME, 5),
            MusicTrack::StarTheme
            | MusicTrack::StarSelect
            | MusicTrack::PowerCapTheme
            | MusicTrack::MetalCapTheme
            | MusicTrack::VictoryFanfare => (&SEQ_STAR_THEME, 8),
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
            let onda: i32 = if fase < 64 { 2_200 } else { -750 };
            out += (onda * (env_decay as i32)) / (step_len as i32);
        }
        if f_bass > 0 {
            let inc = ((u64::from(f_bass) << 16) / u64::from(sr)) as u32;
            self.bass_osc = self.bass_osc.wrapping_add(inc);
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

    fn sample_all_sfx_procedural(&mut self, sr: u32) -> i32 {
        let mut sum = 0_i32;
        for slot in &mut self.proc_sfx {
            if slot.sfx.is_some() {
                sum += i32::from(Self::sample_one_sfx_procedural(slot, sr));
            }
        }
        sum
    }

    fn sample_one_sfx_procedural(slot: &mut ProceduralSfxSlot, sr: u32) -> i16 {
        let Some(sfx) = slot.sfx else {
            return 0;
        };

        let t_ms = (slot.sample.saturating_mul(1_000)) / sr;
        let (freq_hz, max_ms, amp): (u32, u32, i32) = match sfx {
            SoundEffect::MarioJump | SoundEffect::MarioYahoo | SoundEffect::MarioHaha => {
                (320 + t_ms * 3, 160, 4_800)
            }
            SoundEffect::MarioStep => (115_u32.saturating_sub(t_ms), 38, 1_600),
            SoundEffect::MarioLand | SoundEffect::DoorOpen | SoundEffect::DoorClose => {
                (150_u32.saturating_sub(t_ms), 65, 3_000)
            }
            SoundEffect::Coin
            | SoundEffect::RedCoin
            | SoundEffect::PauseOpen
            | SoundEffect::MenuMove
            | SoundEffect::MenuConfirm => (if t_ms < 70 { 988 } else { 1_319 }, 140, 5_200),
            SoundEffect::MenuBuzz => (135, 160, 5_200),
            SoundEffect::Star
            | SoundEffect::MarioItsAMe
            | SoundEffect::MarioHereWeGo
            | SoundEffect::MarioLetsAGo
            | SoundEffect::MarioSoLongBowser
            | SoundEffect::MarioHello
            | SoundEffect::MarioPressStart
            | SoundEffect::MarioOkeyDokey
            | SoundEffect::MarioThankYouPlaying
            | SoundEffect::PeachDearMario
            | SoundEffect::PeachEndingLine(_) => {
                let notas = [523_u32, 659, 784, 1_047, 1_319, 1_568];
                (notas[((t_ms / 85) as usize).min(5)], 520, 6_200)
            }
            SoundEffect::GoddardBoing => (220 + (t_ms * 4) % 280, 240, 5_600),
            SoundEffect::OneUp => {
                let notas = [659_u32, 784, 1_319, 1_047, 1_175, 1_568];
                (notas[((t_ms / 75) as usize).min(5)], 450, 5_800)
            }
            SoundEffect::PowerUp | SoundEffect::PipeExit => (440 + (t_ms % 90) * 6, 270, 5_000),
            SoundEffect::PipeEnter | SoundEffect::FlyingFast => {
                (680_u32.saturating_sub(t_ms * 2).max(160), 240, 4_600)
            }
            SoundEffect::MarioDamage
            | SoundEffect::MarioOof
            | SoundEffect::MarioMammaMia
            | SoundEffect::MarioGameOver
            | SoundEffect::MarioTired
            | SoundEffect::MarioDreaming => (420_u32.saturating_sub(t_ms * 2).max(110), 200, 5_500),
            SoundEffect::BowserRoar | SoundEffect::CannonFire => {
                (95 + ((slot.sample * 17) & 31), 360, 5_500)
            }
        };

        slot.sample += 1;
        if t_ms >= max_ms {
            *slot = ProceduralSfxSlot::INACTIVO;
            return 0;
        }

        let inc = ((u64::from(freq_hz.max(40)) << 16) / u64::from(sr)) as u32;
        slot.osc = slot.osc.wrapping_add(inc);
        let sq = if (slot.osc & 0x8000) == 0 { amp } else { -amp };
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

    #[test]
    fn vadpcm_orden_2_decodifica_residuales_y_mantiene_historial() {
        let mut book = [0_i16; 32];
        // Predictor 0: s[n] = 1.0 * s[n-1] + ix[n] (`2048` en Q11 = `1.0`).
        for k in 0..8 {
            book[8 + k] = 2048;
        }
        // `scale_shift = 4` (`scale = 16`), `pred = 0`, primer par de nibbles `0x21` -> `+2*16=32`, `+1*16=16`.
        let frame = [0x40, 0x21, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
        let mut hist = [0_i32, 100_i32];
        let mut out = [0_i16; 16];

        decode_vadpcm_frame(&frame, &book, &mut hist, &mut out);
        assert_eq!(out[0], 132);
        assert_eq!(out[1], 148);
        assert_eq!(out[15], 148);
        assert_eq!(hist, [148, 148]);
    }

    #[test]
    fn cinco_efectos_en_un_mismo_cuadro_suenan_simultaneamente_y_respetan_prioridad() {
        let mut audio = AudioEngine::with_sample_rate(24_000);
        audio.play_sfx(SoundEffect::MarioHereWeGo);
        audio.play_sfx(SoundEffect::Star);
        audio.play_sfx(SoundEffect::RedCoin);
        audio.play_sfx(SoundEffect::DoorClose);
        audio.play_sfx(SoundEffect::Coin);
        assert_eq!(audio.active_foreground_sfx_count(), 5);

        // Un paso de Mario (prioridad 15) nunca corta efectos activos de mayor prioridad.
        audio.play_sfx(SoundEffect::MarioStep);
        assert_eq!(audio.active_foreground_sfx_count(), 5);
        assert!(audio
            .proc_sfx
            .iter()
            .all(|s| s.sfx != Some(SoundEffect::MarioStep)));
    }
}
