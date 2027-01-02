//! Driver de audio `ES8311` (`I2C 0x18`) + `I2S0` GDMA circular + amplificador `SC8002B` para la
//! placa LCDwiki `ES3C35P`.
//!
//! # Orden estricto de arranque del silicio
//!
//! El códec Everest `ES8311` necesita recibir relojes válidos (`MCLK`, `BCLK`, `LRCK`) **antes**
//! de enganchar su máquina interna de estados (`CSM_ON`) por I2C, mientras que el amplificador
//! externo `SC8002B` tiene pin `SHUTDOWN` en `GPIO1` **activo en BAJO** (`Level::Low` enciende el
//! altavoz; `Level::High` lo silencia). Por eso [`AudioEs8311::init`] ejecuta siempre:
//!
//! 1. Silenciar `SC8002B` poniendo `GPIO1` en ALTO para evitar chasquidos de encendido.
//! 2. Poner a cero el búfer circular DMA (`4 096 B` = `42,7 ms` a `24 kHz` estéreo 16 bits) y
//!    arrancar `I2S0` + `DMA_CH1` en modo Philips (`MCLK = 256 × Fs = 6,144 MHz` en `GPIO17`,
//!    `BCLK = GPIO18`, `WS = GPIO21`, `DOUT = GPIO15`).
//! 3. Configurar los divisores y el DAC del `ES8311` en `0x18` sobre `I2C0` (`6,144 MHz -> 24 kHz`).
//! 4. Bajar `GPIO1` a BAJO para habilitar el amplificador del altavoz físico.

use core::sync::atomic::{AtomicBool, Ordering};

use esp_hal::delay::Delay;
use esp_hal::dma::{DmaChannelFor, DmaDescriptor, DmaTransferTxCircular};
use esp_hal::gpio::interconnect::PeripheralOutput;
use esp_hal::gpio::Output;
use esp_hal::i2c::master::I2c;
use esp_hal::i2s::master::{Channels, Config as I2sConfig, DataFormat, I2s, I2sTx};
use esp_hal::i2s::AnyI2s;
use esp_hal::peripherals::I2S0;
use esp_hal::time::Rate;
use esp_hal::Blocking;
use rm64_core::audio::AudioEngine;

/// Dirección I2C de 7 bits del códec `ES8311` en la placa `ES3C35P`.
pub const ES8311_I2C_ADDR: u8 = 0x18;

/// Frecuencia de muestreo PCM estéreo (`24 000 Hz`, `MCLK = 6,144 MHz`).
pub const AUDIO_SAMPLE_RATE_HZ: u32 = 24_000;

/// Tamaño del búfer circular de `I2S0` en `.dram2_uninit` (`1 152` muestras estéreo = `48,0 ms`).
///
/// Se elige `4 608 B` (`9 × 512 B`, divisible exactamente entre `3` descriptores GDMA de `1 536 B`
/// = `384` muestras estéreo enteras = `16,0 ms` cada uno) para que `TxCircularState::push` en
/// `esp-hal 1.1.1` avance `write_descr_ptr` en bloqueo exacto `1:1` con `write_offset` (`FIR-25`).
pub const AUDIO_DMA_BYTES: usize = 4608;

/// Descriptores GDMA exactos para el búfer circular (`3 × 1 536 B = 4 608 B`, `SIN-27` / `FIR-25`).
pub const AUDIO_DESCRIPTORS: usize = 3;

/// Muestras `i16` intercaladas (`128` pares L/R = `512 B` = `5,33 ms`) contabilizadas por lote.
const CHUNK_I16_LEN: usize = 256;
/// Bytes por sub-lote (`256 × 2 B = 512 B`).
const CHUNK_BYTES: usize = CHUNK_I16_LEN * 2;
/// Sub-lotes de `512 B` que componen exactamente un descriptor GDMA (`3 × 512 B = 1 536 B`).
const CHUNKS_PER_DESCRIPTOR: usize = 3;
/// Tamaño exacto de cada descriptor circular en `esp-hal 1.1.1` (`4 608 / 3 = 1 536 B`).
const DESCRIPTOR_BYTES: usize = CHUNK_BYTES * CHUNKS_PER_DESCRIPTOR;
/// Máximo de descriptores completos (`3 × 1 536 B = 4 608 B`) empujados en una llamada a [`AudioEs8311::pump`].
const MAX_DESCRIPTORS_PER_PUMP: usize = 3;

/// Búfer circular de `I2S0` alineado a palabra de 32 bits para GDMA.
#[repr(C, align(4))]
pub struct AudioDmaBuffer(pub [u8; AUDIO_DMA_BYTES]);

/// Errores posibles al poner en marcha el subsistema de audio `I2S0` + `ES8311`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioInitError {
    /// `AudioEs8311::init` ya fue invocado previamente.
    AlreadyInitialized,
    /// Configuración inválida de relojes `I2S0`.
    I2sConfig,
    /// Fallo al lanzar la transferencia circular GDMA.
    I2sDma,
}

/// Guarda atómica que garantiza una única inicialización del propietario estático `I2S_TX_OWNER`.
static AUDIO_INICIADO: AtomicBool = AtomicBool::new(false);

/// Propietario estático de `I2sTx` requerido por el tiempo de vida de `DmaTransferTxCircular`.
static mut I2S_TX_OWNER: Option<I2sTx<'static, Blocking>> = None;

/// Secuencia oficial de registros del `ES8311` para modo esclavo Philips 16 bits con
/// `MCLK = 6 144 000 Hz` y `Fs = 24 000 Hz` (`coeff_div`: `pre_div=1, pre_multi=0, adc/dac_div=1,
/// lrck=0x00FF, bclk_div=4, osr=0x10`).
const ES8311_INIT_24KHZ: &[(u8, u8)] = &[
    (0x00, 0x00), // Sale de reset manteniendo CSM apagado mientras se fijan divisores
    (0x01, 0x3F), // Habilita todos los relojes internos tomando MCLK del pin GPIO17
    (0x02, 0x00), // pre_div = 1, pre_multi = x1 (256 * Fs)
    (0x03, 0x10), // fs_mode = normal, adc_osr = 0x10
    (0x04, 0x10), // dac_osr = 0x10
    (0x05, 0x00), // adc_div = 1, dac_div = 1
    (0x06, 0x03), // bclk_div = 4 (256 / 4 = 64 -> compatible con BCLK esclavo)
    (0x07, 0x00), // lrck_h = 0x00
    (0x08, 0xFF), // lrck_l = 0xFF (divisor 256)
    (0x09, 0x0C), // SDP IN (DAC): Philips I2S, 16 bits, desmutado
    (0x0A, 0x0C), // SDP OUT (ADC): Philips I2S, 16 bits
    (0x0D, 0x01), // Encendido analógico y referencia VMID
    (0x0E, 0x02), // Habilita PGA / modulador analógico
    (0x12, 0x00), // Enciende el DAC
    (0x13, 0x10), // Enruta salida del DAC al driver HP/altavoz
    (0x1C, 0x6A), // Filtro ADC y cancelación DC
    (0x37, 0x08), // Rampa suave DAC y bypass EQ
    (0x31, 0x00), // DAC sin mute digital
    (0x32, 0xB6), // Volumen DAC claro y cómodo (~ -2 dB, sin saturar el SC8002B)
    (0x00, 0x80), // CSM_ON = 1 (modo esclavo activo)
];

/// Subsistema hardware de salida de audio `I2S0` + `ES8311` + `SC8002B`.
pub struct AudioEs8311 {
    transfer: Option<DmaTransferTxCircular<'static, I2sTx<'static, Blocking>>>,
    /// Puntero único al búfer circular `.dram2_uninit`, usado exclusivamente tras detener
    /// `transfer` para rearmar automáticamente el anillo GDMA si ocurre `DmaError::Late`.
    dma_buf: *mut AudioDmaBuffer,
    /// Mantiene `GPIO1` (`PA_SHUTDOWN`, activo en BAJO) en el estado deseado.
    _pa_shutdown: Output<'static>,
    codec_present: bool,
    pushed_chunks: u32,
    underruns: u32,
}

impl AudioEs8311 {
    /// Arranca los relojes `I2S0` + GDMA circular en segundo plano, configura el `ES8311` por I2C
    /// y habilita el amplificador `SC8002B`.
    ///
    /// # Errors
    ///
    /// Devuelve [`AudioInitError`] si `I2S0` o el anillo GDMA no pueden iniciarse. Si el `ES8311`
    /// no responde por I2C (p. ej. variante `ES3C35P-NS` sin altavoz), `codec_present` queda en
    /// `false` sin abortar el arranque del juego.
    #[allow(clippy::too_many_arguments)]
    pub fn init(
        i2s0: I2S0<'static>,
        dma_channel: impl DmaChannelFor<AnyI2s<'static>>,
        mclk: impl PeripheralOutput<'static>,
        bclk: impl PeripheralOutput<'static>,
        ws: impl PeripheralOutput<'static>,
        dout: impl PeripheralOutput<'static>,
        mut pa_shutdown: Output<'static>,
        descriptors: &'static mut [DmaDescriptor; AUDIO_DESCRIPTORS],
        dma_buf: &'static mut AudioDmaBuffer,
        i2c: &mut I2c<'_, Blocking>,
        delay: &mut Delay,
    ) -> Result<Self, AudioInitError> {
        if AUDIO_INICIADO.swap(true, Ordering::AcqRel) {
            return Err(AudioInitError::AlreadyInitialized);
        }

        // 1. Mantener el amplificador SC8002B apagado (ALTO = shutdown) durante la configuración.
        pa_shutdown.set_high();

        // 2. Limpiar el búfer NOLOAD en `.dram2_uninit` y arrancar I2S0 circular ANTES del I2C.
        dma_buf.0.fill(0);
        let dma_buf_ptr: *mut AudioDmaBuffer = core::ptr::from_mut(dma_buf);
        let cfg = I2sConfig::new_tdm_philips()
            .with_sample_rate(Rate::from_hz(AUDIO_SAMPLE_RATE_HZ))
            .with_data_format(DataFormat::Data16Channel16)
            .with_channels(Channels::STEREO);

        let i2s = I2s::new(i2s0, dma_channel, cfg)
            .map_err(|_| AudioInitError::I2sConfig)?
            .with_mclk(mclk);

        let i2s_tx = i2s
            .i2s_tx
            .with_bclk(bclk)
            .with_ws(ws)
            .with_dout(dout)
            .build(descriptors);

        // SAFETY: `AUDIO_INICIADO.swap(true, AcqRel)` garantiza que esta escritura y el préstamo
        // `&'static mut` ocurren exactamente una vez en toda la vida del programa.
        let tx_ref: &'static mut I2sTx<'static, Blocking> = unsafe {
            let slot = &mut *core::ptr::addr_of_mut!(I2S_TX_OWNER);
            *slot = Some(i2s_tx);
            slot.as_mut().expect("recién escrito")
        };

        let transfer = tx_ref
            .write_dma_circular(&dma_buf.0)
            .map_err(|_| AudioInitError::I2sDma)?;

        // Dejar estabilizar MCLK/BCLK/WS 5 ms antes de despertar al ES8311.
        delay.delay_millis(5);

        // 3. Reset suave y tabla de registros del ES8311 en 0x18.
        let mut codec_present = i2c.write(ES8311_I2C_ADDR, &[0x00, 0x1F]).is_ok();
        if codec_present {
            delay.delay_millis(5);
            for &(reg, val) in ES8311_INIT_24KHZ {
                if i2c.write(ES8311_I2C_ADDR, &[reg, val]).is_err() {
                    codec_present = false;
                    break;
                }
            }
        }

        // 4. Si el códec enganchó, esperar 5 ms y habilitar SC8002B (BAJO = amplificador activo).
        if codec_present {
            delay.delay_millis(5);
            pa_shutdown.set_low();
        }

        Ok(Self {
            transfer: Some(transfer),
            dma_buf: dma_buf_ptr,
            _pa_shutdown: pa_shutdown,
            codec_present,
            pushed_chunks: 0,
            underruns: 0,
        })
    }

    /// Indica si el códec `ES8311` respondió y quedó configurado en `0x18`.
    #[inline]
    #[must_use]
    pub const fn is_codec_present(&self) -> bool {
        self.codec_present
    }

    /// Bloques de `512 B` enviados al anillo DMA desde el arranque.
    #[inline]
    #[must_use]
    pub const fn pushed_chunks(&self) -> u32 {
        self.pushed_chunks
    }

    /// Número de veces que el anillo circular `I2S0` se vació (`DmaError::Late`) y fue rearmado.
    #[inline]
    #[must_use]
    pub const fn underruns(&self) -> u32 {
        self.underruns
    }

    fn restart_dma_internal(&mut self, count_underrun: bool) {
        if let Some(old) = self.transfer.take() {
            let _ = old.stop();
        }
        if count_underrun {
            self.underruns = self.underruns.wrapping_add(1);
        }
        // SAFETY: `self.transfer` acaba de detenerse y soltar sus préstamos sobre `I2S_TX_OWNER`
        // y `self.dma_buf`. Limpiamos el anillo y relanzamos la transferencia circular `I2S0`.
        unsafe {
            let buf = &mut *self.dma_buf;
            buf.0.fill(0);
            if let Some(tx_ref) = (*core::ptr::addr_of_mut!(I2S_TX_OWNER)).as_mut() {
                self.transfer = tx_ref.write_dma_circular(&buf.0).ok();
            }
        }
    }

    fn restart_dma_after_underrun(&mut self) {
        self.restart_dma_internal(true);
    }

    /// Rearma el anillo circular `I2S0` tras una pausa deliberada de Flash SPI NOR (`AUDIO_PAUSE_REQ`)
    /// sin contabilizarla como un corte involuntario de síntesis (`SIN-27`).
    pub fn rearm_after_pause(&mut self) {
        self.restart_dma_internal(false);
    }

    /// Rellena sin bloquear los descriptores libres (`1 536 B` = `3` lotes de `512 B`) del anillo
    /// circular de `I2S0` manteniendo `write_descr_ptr` sincronizado `1:1` con `write_offset`
    /// (`FIR-25` / `SIN-28`), y se recupera automáticamente si ocurrió `DmaError::Late`.
    #[inline(never)]
    pub fn pump(&mut self, engine: &mut AudioEngine) {
        if self.transfer.is_none() {
            self.restart_dma_after_underrun();
        }
        let mut samples = [0_i16; CHUNK_I16_LEN];
        let mut descr_bytes = [0_u8; DESCRIPTOR_BYTES];

        for _ in 0..MAX_DESCRIPTORS_PER_PUMP {
            let avail_res = match self.transfer.as_mut() {
                Some(tr) => tr.available(),
                None => break,
            };
            let avail = match avail_res {
                Ok(n) => n,
                Err(_) => {
                    self.restart_dma_after_underrun();
                    match self.transfer.as_mut().and_then(|tr| tr.available().ok()) {
                        Some(n) => n,
                        None => break,
                    }
                }
            };
            if avail < DESCRIPTOR_BYTES {
                break;
            }

            for sub in 0..CHUNKS_PER_DESCRIPTOR {
                engine.fill_interleaved_i16(&mut samples);
                let base = sub * CHUNK_BYTES;
                for (i, &s) in samples.iter().enumerate() {
                    let le = s.to_le_bytes();
                    descr_bytes[base + i * 2] = le[0];
                    descr_bytes[base + i * 2 + 1] = le[1];
                }
            }

            let mut pushed = self
                .transfer
                .as_mut()
                .is_some_and(|tr| tr.push(&descr_bytes).is_ok());
            if !pushed {
                self.restart_dma_after_underrun();
                pushed = self
                    .transfer
                    .as_mut()
                    .is_some_and(|tr| tr.push(&descr_bytes).is_ok());
            }
            if !pushed {
                break;
            }
            self.pushed_chunks = self
                .pushed_chunks
                .wrapping_add(CHUNKS_PER_DESCRIPTOR as u32);
        }
    }
}
