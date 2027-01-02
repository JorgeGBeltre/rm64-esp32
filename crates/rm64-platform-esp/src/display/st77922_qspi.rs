//! Driver Quad-SPI + GDMA para el panel IPS Sitronix ST77922 (320×480 nativo, placa ES3C35P).
//!
//! # Hardware objetivo: LCDwiki ES3C35P (3.5" 320×480 Capacitive Touch ESP32-S3-N16R8)
//!
//! A diferencia de un módulo ST7796S discreto por paralelo i8080 (`LCD_CAM`), esta placa integra
//! un controlador **Sitronix ST77922** conectado al bus **`SPI2` en modo Quad-SPI** sin línea
//! `D/C` ni pin `RST` independiente (`RST` va unido a `CHIP_PU`/`EN`):
//!
//! | Señal | GPIO | Notas |
//! |---|---|---|
//! | `QSPI_CS` | `GPIO10` | Chip Select gestionado por `SPI2` |
//! | `QSPI_SCLK` | `GPIO12` | Reloj QSPI (40 MHz dentro del techo de escritura de 62,5 MHz) |
//! | `QSPI_D0` (`SIO0`) | `GPIO11` | Comando/dirección 1-bit + bit 0 en fase Quad |
//! | `QSPI_D1` (`SIO1`) | `GPIO13` | Bit 1 en fase Quad |
//! | `QSPI_D2` (`SIO2`) | `GPIO14` | Bit 2 en fase Quad |
//! | `QSPI_D3` (`SIO3`) | `GPIO9` | Bit 3 en fase Quad |
//! | `QSPI_BL` | `GPIO41` | Retroiluminación activa en nivel ALTO |
//! | `QSPI_TE` | `GPIO42` | Tearing Effect (salida del panel) |
//!
//! # Protocolo QSPI del ST77922
//!
//! Sin pin `D/C`, cada transacción comienza con 32 bits en 1 línea (`SIO0`) compuestos por un
//! *opcode* de 8 bits seguido de una dirección de 24 bits `0x00_CMD_00` (`cmd << 8`):
//!
//! - **Comando / registro (`0x02`)**: `cmd = 0x02` (1 línea, 8 bits), `addr = lcd_cmd << 8`
//!   (1 línea, 24 bits), parámetros en **1 línea**.
//! - **Escritura de píxeles en GRAM (`0x32`)**: `cmd = 0x32` (1 línea, 8 bits),
//!   `addr = 0x2C << 8` (1 línea, 24 bits), flujo RGB565 big-endian en **4 líneas (`Quad`)** por
//!   GDMA.
//!
//! # Escalado 2× + rotación 90° sin RAM adicional
//!
//! El panel es retrato nativo (`320×480`, `MADCTL = 0x00`, orden RGB e `INVON = 0x21`) y su
//! arquitectura *dual-gate* exige ventanas cuyas columnas sean múltiplos de 4 píxeles. Para no
//! depender de `MADCTL.MV` (no garantizado entre lotes del ST77922, mientras que `MADCTL.MX` es
//! ignorado por el silicio), la rotación apaisada `480×320 -> 320×480` (`xp = 319 - yl`,
//! `yp = xl`) se fusiona dentro de la expansión 2× que ya realiza la CPU sobre los dos medios
//! búferes ping-pong de `12 800 B` (`80×80` píxeles en retrato, `x0 ∈ {0, 80, 160, 240}`).

use esp_hal::dma::{DmaDescriptor, DmaTxBuf};
use esp_hal::gpio::Output;
use esp_hal::spi::master::{
    Address, Command, Config as SpiConfig, DataMode, SpiDma, SpiDmaTransfer,
};
use esp_hal::spi::Mode;
use esp_hal::time::Rate;
use esp_hal::Blocking;
use rm64_render::geometry::{TILE_HEIGHT, TILE_WIDTH};
use rm64_render::tile::{
    expande_mitad_retrato_320x480, ventana_mitad_retrato_320x480, MITAD_TILE_BYTES,
};

use super::st7796s::cmd;

/// Ancho físico nativo del panel ST77922 en retrato (`CASET 0..=319`).
pub const NATIVE_PORTRAIT_WIDTH: u16 = 320;
/// Alto físico nativo del panel ST77922 en retrato (`RASET 0..=479`).
pub const NATIVE_PORTRAIT_HEIGHT: u16 = 480;

/// Bytes por medio tile expandido 2× (`80×80 × 2 B = 12 800 B`).
pub const BYTES_MITAD: usize = MITAD_TILE_BYTES;
/// Bytes totales de la pareja ping-pong de búferes DMA (`25 600 B`).
pub const BYTES_TOTALES: usize = BYTES_MITAD * 2;
/// Descriptores GDMA necesarios por medio búfer (`ceil(12 800 / 4 092) = 4`).
pub const DESCRIPTORES: usize = BYTES_MITAD.div_ceil(4092);

/// Opcode QSPI de escritura de comando/parámetros en 1 línea (`0x02`).
const OPCODE_WRITE_CMD: u16 = 0x02;
/// Opcode QSPI de volcado de píxeles a GRAM con datos en 4 líneas (`0x32`).
const OPCODE_WRITE_COLOR: u16 = 0x32;

/// Modo de 1 línea push-pull en `SIO0` para fases de comando, dirección y parámetros.
const MODO_1BIT: DataMode = DataMode::SingleTwoDataLines;

/// Reloj QSPI de escritura (40 MHz: escalón exacto `80 MHz / 2` bajo el máximo de 62,5 MHz).
const RELOJ_QSPI: Rate = Rate::from_mhz(40);

/// Secuencia de calibración del fabricante para el panel ST77922 de la placa ES3C35P.
///
/// Decodificada del firmware de fábrica de la placa (`app0.bin 0x0b3ec4`) y verificada en
/// hardware físico: configura páginas `CMD2` (`0xF1`), `CMD3` (`0xF2`) y regresa a `CMD1`
/// (`0xF0`) fijando el rango nativo `320×480` (`0x2A`, `0x2B`).
const VENDOR_INIT_ES3C35P: &[(u8, &[u8])] = &[
    (0xF1, &[0x00]),
    (0x60, &[0x00, 0x00, 0x00]),
    (0x65, &[0x80]),
    (0x79, &[0x06]),
    (0x7B, &[0x00, 0x08, 0x08]),
    (
        0x80,
        &[
            0x55, 0x62, 0x2F, 0x17, 0xF0, 0x52, 0x70, 0xD2, 0x52, 0x62, 0xEA,
        ],
    ),
    (0x81, &[0x26, 0x52, 0x72, 0x27]),
    (0x84, &[0x92, 0x25]),
    (0x87, &[0x10, 0x10, 0x58, 0x00, 0x02, 0x3A]),
    (
        0x88,
        &[
            0x00, 0x00, 0x2C, 0x10, 0x04, 0x00, 0x00, 0x00, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00,
            0x06,
        ],
    ),
    (0x89, &[0x00, 0x00, 0x00]),
    (
        0x8A,
        &[
            0x13, 0x00, 0x2C, 0x00, 0x00, 0x2C, 0x10, 0x10, 0x00, 0x3E, 0x19,
        ],
    ),
    (
        0x8B,
        &[0x15, 0xB1, 0xB1, 0x44, 0x96, 0x2C, 0x10, 0x97, 0x8E],
    ),
    (
        0x8C,
        &[
            0x1D, 0xB1, 0xB1, 0x44, 0x96, 0x2C, 0x10, 0x50, 0x0F, 0x01, 0xC5, 0x12, 0x09,
        ],
    ),
    (0x8D, &[0x0C]),
    (0x8E, &[0x33, 0x01, 0x0C, 0x13, 0x01, 0x01]),
    (0xB3, &[0x00, 0x30]),
    (0xF1, &[0x00]),
    (0x71, &[0xD0]),
    (0x66, &[0x02, 0x3F]),
    (0xBE, &[0x26, 0x00, 0x9D]),
    (
        0x70,
        &[
            0x01, 0xA6, 0x11, 0x40, 0xE0, 0x00, 0x11, 0x60, 0x11, 0x00, 0x00, 0x1A,
        ],
    ),
    (
        0x90,
        &[0x04, 0x04, 0x55, 0x74, 0x00, 0x40, 0x43, 0x2D, 0x2D],
    ),
    (
        0x91,
        &[0x04, 0x04, 0x55, 0x75, 0x00, 0x40, 0x42, 0x2D, 0x2D],
    ),
    (
        0x92,
        &[0x04, 0x44, 0x55, 0xC0, 0x06, 0x00, 0x07, 0x05, 0x90, 0x2D],
    ),
    (
        0x93,
        &[0x04, 0x43, 0x11, 0x00, 0x00, 0x00, 0x00, 0x05, 0x90, 0x2D],
    ),
    (0x94, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    (0x95, &[0x96, 0x16, 0x00, 0x00, 0xFF]),
    (
        0x96,
        &[
            0x44, 0x53, 0x03, 0x12, 0x23, 0x24, 0x06, 0x05, 0x9A, 0x2D, 0x00, 0x44,
        ],
    ),
    (
        0x97,
        &[
            0x44, 0x53, 0x47, 0x56, 0x20, 0x20, 0x02, 0x01, 0x9A, 0x2D, 0x00, 0x44,
        ],
    ),
    (0xBA, &[0x55, 0x9A, 0x2D, 0x9A, 0x2D]),
    (0x9A, &[0x40, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00]),
    (0x9B, &[0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00]),
    (
        0x9C,
        &[
            0x5C, 0x12, 0x00, 0x00, 0x10, 0x12, 0x00, 0x00, 0x10, 0x02, 0x00, 0x00, 0x00,
        ],
    ),
    (0x9D, &[0x8A, 0x51, 0x00, 0x00, 0x00, 0x80, 0x1E, 0x01]),
    (0x9E, &[0x51, 0x00, 0x00, 0x00, 0x80, 0x1E, 0x01]),
    (
        0xB4,
        &[
            0x1D, 0x1C, 0x1E, 0x0B, 0x14, 0x02, 0x13, 0x09, 0x1E, 0x00, 0x1E, 0x10,
        ],
    ),
    (
        0xB5,
        &[
            0x1D, 0x1C, 0x1E, 0x0A, 0x15, 0x03, 0x11, 0x08, 0x1E, 0x01, 0x1E, 0x12,
        ],
    ),
    (0xB6, &[0x77, 0x77, 0x00, 0x0A, 0xFF, 0x0A, 0xFF]),
    (
        0x86,
        &[
            0xC6, 0x04, 0xB1, 0x02, 0x58, 0x12, 0x58, 0x0C, 0x13, 0x01, 0xA5, 0x00, 0xA5, 0xA5,
        ],
    ),
    (
        0xB7,
        &[
            0x07, 0x0A, 0x0E, 0x06, 0x05, 0x03, 0x2B, 0x03, 0x03, 0x42, 0x07, 0x10, 0x10, 0x2E,
            0x3F, 0x0D,
        ],
    ),
    (
        0xB8,
        &[
            0x07, 0x0A, 0x0D, 0x05, 0x05, 0x02, 0x2B, 0x02, 0x03, 0x42, 0x06, 0x10, 0x0F, 0x2E,
            0x3F, 0x0D,
        ],
    ),
    (0xB9, &[0x23, 0x23]),
    (0xBF, &[0x10, 0x14, 0x14, 0x0B, 0x0B, 0x0B]),
    (0xF2, &[0x00]),
    (0x73, &[0x04, 0xDA, 0x12, 0x54, 0x47]),
    (0x77, &[0x6B, 0x5B, 0xFD, 0xC3, 0xC5]),
    (0x7A, &[0x15, 0x27]),
    (0x7B, &[0x04, 0x57]),
    (0x7E, &[0x01, 0x0E]),
    (0xBF, &[0x36]),
    (0xE3, &[0x40, 0x40]),
    (0xF0, &[0x00]),
    (0xD0, &[0x00]),
    (0x2A, &[0x00, 0x00, 0x01, 0x3F]),
    (0x2B, &[0x00, 0x00, 0x01, 0xDF]),
];

/// Driver QSPI con doble búfer GDMA solapado para el panel ST77922 (`ES3C35P`).
pub struct St77922QspiDma<'d> {
    spi: Option<SpiDma<'d, Blocking>>,
    bl: Output<'d>,
    libres: [Option<DmaTxBuf>; 2],
    vuelo: Option<SpiDmaTransfer<'d, Blocking, DmaTxBuf>>,
    /// Último rango de columnas nativas `(x0, x1)` programado en `CASET` (`0x2A`).
    ///
    /// Los 3 tiles de una misma fila apaisada (`6` medios tiles seguidos) comparten exactamente el
    /// mismo `(x0, x1)` en retrato `320×480`, por lo que cachearlo reduce las transacciones `CASET`
    /// de `24` a `4` por fotograma.
    ultimo_caset: Option<(u16, u16)>,
}

impl<'d> St77922QspiDma<'d> {
    /// Construye el driver sobre `SPI2` en modo DMA y parte la memoria estática en dos medios
    /// búferes ping-pong de [`BYTES_MITAD`] bytes.
    ///
    /// # Errors
    ///
    /// Devuelve [`esp_hal::dma::DmaBufError`] si los descriptores o la memoria no son aptos para
    /// GDMA (deben residir en SRAM interna alineada a 4 bytes).
    pub fn new(
        spi: SpiDma<'d, Blocking>,
        bl: Output<'d>,
        descriptores: &'static mut [DmaDescriptor],
        memoria: &'static mut [u8],
    ) -> Result<Self, esp_hal::dma::DmaBufError> {
        let (desc_a, desc_b) = descriptores.split_at_mut(DESCRIPTORES);
        let (mem_a, mem_b) = memoria.split_at_mut(BYTES_MITAD);

        let libres = [
            Some(DmaTxBuf::new(desc_a, mem_a)?),
            Some(DmaTxBuf::new(desc_b, mem_b)?),
        ];

        Ok(Self {
            spi: Some(spi),
            bl,
            libres,
            vuelo: None,
            ultimo_caset: None,
        })
    }

    /// Configuración del periférico `SPI2` requerida por el ST77922 (Modo 0, 40 MHz).
    #[must_use]
    pub fn config() -> SpiConfig {
        SpiConfig::default()
            .with_frequency(RELOJ_QSPI)
            .with_mode(Mode::_0)
    }

    fn coge_libre(&mut self) -> Option<DmaTxBuf> {
        self.libres[0].take().or_else(|| self.libres[1].take())
    }

    fn deja_libre(&mut self, buf: DmaTxBuf) {
        if self.libres[0].is_none() {
            self.libres[0] = Some(buf);
        } else {
            self.libres[1] = Some(buf);
        }
    }

    /// Espera con plazo acotado (~10 ms a 240 MHz; un half-tile real tarda 0,64 ms) a que concluya
    /// la transferencia GDMA en curso y recupera el periférico y su búfer (`FIR-10`).
    fn cierra_envio(&mut self) -> bool {
        let Some(transferencia) = self.vuelo.take() else {
            return true;
        };
        let t0 = crate::profiler::ccount();
        let mut a_tiempo = true;
        while !transferencia.is_done() {
            if crate::profiler::cycles_since(t0) > 2_400_000 {
                a_tiempo = false;
                break;
            }
            core::hint::spin_loop();
        }
        let (spi, buf) = transferencia.wait();
        self.spi = Some(spi);
        self.deja_libre(buf);
        a_tiempo
    }

    /// Envía un comando de registro por QSPI (`opcode = 0x02`, 1 línea) de manera síncrona.
    fn manda(&mut self, comando: u8, datos: &[u8]) -> bool {
        let mut ok_prev = self.cierra_envio();

        let (Some(spi), Some(mut buf)) = (self.spi.take(), self.coge_libre()) else {
            return false;
        };

        if datos.len() > buf.capacity() {
            self.spi = Some(spi);
            self.deja_libre(buf);
            return false;
        }

        buf.set_length(datos.len());
        if !datos.is_empty() {
            buf.as_mut_slice()[..datos.len()].copy_from_slice(datos);
        }

        match spi.half_duplex_write(
            MODO_1BIT,
            Command::_8Bit(OPCODE_WRITE_CMD, MODO_1BIT),
            Address::_24Bit(u32::from(comando) << 8, MODO_1BIT),
            0,
            datos.len(),
            buf,
        ) {
            Ok(transferencia) => {
                let (spi, buf) = transferencia.wait();
                self.spi = Some(spi);
                self.deja_libre(buf);
                ok_prev
            }
            Err((_, spi, buf)) => {
                self.spi = Some(spi);
                self.deja_libre(buf);
                ok_prev = false;
                ok_prev
            }
        }
    }

    /// Indica si no hay ninguna transferencia QSPI GDMA activa en `SPI2` (o si ya concluyó), de
    /// modo que [`Self::submit_half_tile`] puede encolar el siguiente bloque sin espera activa.
    #[inline]
    #[must_use]
    pub fn puede_enviar_sin_esperar(&self) -> bool {
        self.vuelo.as_ref().is_none_or(SpiDmaTransfer::is_done)
    }

    /// Fija la ventana inclusiva de GRAM en coordenadas nativas de retrato (`320×480`),
    /// omitiendo `CASET` cuando `(x0, x1)` coincide con la ventana previa.
    fn ventana(&mut self, x0: u16, y0: u16, x1: u16, y1: u16) -> bool {
        if self.ultimo_caset != Some((x0, x1)) {
            if !self.manda(
                cmd::CASET,
                &[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8],
            ) {
                self.ultimo_caset = None;
                return false;
            }
            self.ultimo_caset = Some((x0, x1));
        }
        self.manda(
            cmd::RASET,
            &[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8],
        )
    }

    /// Limpia toda la GRAM (`320×480`) a negro antes de encender la retroiluminación.
    pub fn limpia_negro(&mut self) -> bool {
        self.ultimo_caset = None;
        let mut bien = true;
        for tile_idx in 0..12 {
            for mitad in 0..2 {
                let Some(v) = ventana_mitad_retrato_320x480(tile_idx, mitad) else {
                    return false;
                };
                let Some(mut buf) = self.coge_libre() else {
                    return false;
                };
                buf.set_length(BYTES_MITAD);
                buf.as_mut_slice().fill(0);

                bien &= self.cierra_envio();
                bien &= self.ventana(v.x0, v.y0, v.x1, v.y1);

                let Some(spi) = self.spi.take() else {
                    self.deja_libre(buf);
                    return false;
                };

                match spi.half_duplex_write(
                    DataMode::Quad,
                    Command::_8Bit(OPCODE_WRITE_COLOR, MODO_1BIT),
                    Address::_24Bit(u32::from(cmd::RAMWR) << 8, MODO_1BIT),
                    0,
                    BYTES_MITAD,
                    buf,
                ) {
                    Ok(t) => self.vuelo = Some(t),
                    Err((_, spi, buf)) => {
                        self.spi = Some(spi);
                        self.deja_libre(buf);
                        bien = false;
                    }
                }
            }
        }
        bien &= self.cierra_envio();
        bien
    }

    /// Ejecuta la secuencia completa de inicialización del ST77922, limpia la GRAM y activa
    /// `BL` (`GPIO41`, activo en nivel ALTO).
    pub fn init(&mut self, delay: &mut esp_hal::delay::Delay) {
        self.ultimo_caset = None;
        self.bl.set_low();
        delay.delay_millis(20);

        // El pin RST físico está unido a CHIP_PU en la placa ES3C35P; SWRESET + >=120 ms cubre
        // reinicios por USB-Serial/JTAG.
        let _ = self.manda(cmd::SWRESET, &[]);
        delay.delay_millis(150);

        for &(comando, datos) in VENDOR_INIT_ES3C35P {
            let _ = self.manda(comando, datos);
        }

        let _ = self.manda(cmd::SLPOUT, &[]);
        delay.delay_millis(150);

        // RGB565 de 16 bits, retrato nativo 320×480 RGB (MADCTL = 0x00) e inversión IPS activa.
        let _ = self.manda(cmd::COLMOD, &[0x55]);
        let _ = self.manda(cmd::MADCTL, &[0x00]);
        let _ = self.manda(cmd::INVON, &[]);
        let _ = self.manda(cmd::TEON, &[0x00]);
        delay.delay_millis(20);

        let _ = self.manda(cmd::DISPON, &[]);
        delay.delay_millis(20);

        let _ = self.limpia_negro();
        self.bl.set_high();
    }

    /// Expande 2× y rota 90° una mitad (`mitad` `0` o `1`, `80×80` px = `12 800 B`) del tile
    /// `tile_idx` (`0..12`) desde IRAM (`.rwtext`, escrituras de 32 bits) mientras termina el
    /// envío previo, y lanza su transferencia asíncrona por QSPI GDMA.
    pub fn submit_half_tile(
        &mut self,
        tile_idx: usize,
        mitad: usize,
        src: &[u16; TILE_WIDTH * TILE_HEIGHT],
    ) -> bool {
        let Some(v) = ventana_mitad_retrato_320x480(tile_idx, mitad) else {
            return false;
        };
        let Some(mut buf) = self.coge_libre() else {
            return false;
        };
        buf.set_length(BYTES_MITAD);
        if !expande_mitad_retrato_320x480(buf.as_mut_slice(), src, mitad) {
            self.deja_libre(buf);
            return false;
        }

        // Cerrar la transferencia anterior solo después de haber aprovechado la CPU en IRAM.
        let mut bien = self.cierra_envio();
        bien &= self.ventana(v.x0, v.y0, v.x1, v.y1);

        let Some(spi) = self.spi.take() else {
            self.deja_libre(buf);
            return false;
        };

        match spi.half_duplex_write(
            DataMode::Quad,
            Command::_8Bit(OPCODE_WRITE_COLOR, MODO_1BIT),
            Address::_24Bit(u32::from(cmd::RAMWR) << 8, MODO_1BIT),
            0,
            BYTES_MITAD,
            buf,
        ) {
            Ok(t) => self.vuelo = Some(t),
            Err((_, spi, buf)) => {
                self.spi = Some(spi);
                self.deja_libre(buf);
                bien = false;
            }
        }

        bien
    }

    /// Escala 2× y rota 90° un tile `80×40` apaisado, enviándolo en dos mitades `80×80` por QSPI
    /// GDMA mientras solapa la expansión en CPU con la transferencia previa.
    pub fn draw_tile_2x(&mut self, tile_idx: usize, src: &[u16; TILE_WIDTH * TILE_HEIGHT]) -> bool {
        self.submit_half_tile(tile_idx, 0, src) && self.submit_half_tile(tile_idx, 1, src)
    }

    /// Espera a que termine la última transferencia QSPI GDMA en vuelo del frame actual.
    pub fn termina(&mut self) -> bool {
        self.cierra_envio()
    }
}
