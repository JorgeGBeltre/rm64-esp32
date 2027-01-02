//! Driver táctil capacitivo I2C para el controlador Sitronix integrado en el panel ST77922
//! (`ST7123`, dirección `0x55`, placa LCDwiki `ES3C35P` 3.5" `320×480`).
//!
//! # Hardware verificado (`ES3C35P`)
//!
//! - **Bus I2C**: `I2C0` compartido a `400 kHz` (`SDA = GPIO38`, `SCL = GPIO39`).
//! - **Reset táctil (`TP_RST`)**: `GPIO48`, activo en BAJO. En arranque en frío mantiene al
//!   controlador en reset (y puede retener `SDA` en bajo) hasta que `GPIO48` sube a ALTO y se
//!   esperan al menos `30 ms` de estabilización.
//! - **Mapa de registros (16 bits big-endian)**:
//!   - `0x0010` (`1 B`): registro de estado.
//!   - `0x0014` (`7 B` por ranura táctil): bit `0x80` de `b[0]` indica contacto válido;
//!     `xp = ((b[0] & 0x3F) << 8) | b[1]` (`0..=320`), `yp = ((b[2] & 0x3F) << 8) | b[3]`
//!     (`0..=480`) en retrato nativo del panel.
//!
//! Las coordenadas nativas en retrato se transforman con
//! [`TouchGamepad::portrait_to_landscape`] (`xl = yp`, `yl = 319 - xp`) para coincidir píxel a
//! píxel con la rotación apaisada `480×320 -> 320×480` de `St77922QspiDma`.

use esp_hal::gpio::Output;
use esp_hal::i2c::master::I2c;
use esp_hal::Blocking;
use rm64_core::touch::TouchGamepad;
use rm64_core::ControllerState;

/// Dirección I2C de 7 bits del controlador táctil Sitronix en la placa `ES3C35P`.
pub const TOUCH_I2C_ADDR: u8 = 0x55;

/// Registro de estado (16 bits big-endian `0x0010`).
const REG_STATUS: [u8; 2] = [0x00, 0x10];
/// Primer registro de coordenadas táctiles (`0x0014`, zancada de 7 bytes por punto).
const REG_COORDS: [u8; 2] = [0x00, 0x14];
/// Bytes por punto táctil en el mapa de registros `ST7123`.
const SLOT_STRIDE: usize = 7;
/// Número de puntos simultáneos leídos por frame (stick izquierdo + botón derecho).
const MAX_SLOTS: usize = 2;
/// Fotogramas consecutivos durante los que se retiene el último estado ante un fallo puntual de I2C (`FIR-03`).
const MAX_I2C_HOLD_FRAMES: u8 = 3;

/// Controlador táctil capacitivo `ST77922`/`ST7123` conectado a `I2C0`.
pub struct TouchSt77922<'d> {
    i2c: I2c<'d, Blocking>,
    /// Mantiene `GPIO48` (`TP_RST`) en ALTO durante toda la ejecución.
    _rst: Output<'d>,
    gamepad: TouchGamepad,
    present: bool,
    active_points: u8,
    active_pts_buf: [(u16, u16); MAX_SLOTS],
    last_landscape: (u16, u16),
    touch_frames: u32,
    i2c_error_streak: u8,
}

impl<'d> TouchSt77922<'d> {
    /// Toma la instancia `I2c` (ya inicializada a `400 kHz`) y el pin `TP_RST` ya liberado en
    /// nivel ALTO, y comprueba si el controlador responde en `0x55`.
    #[must_use]
    pub fn new(mut i2c: I2c<'d, Blocking>, rst: Output<'d>) -> Self {
        let mut status = [0_u8; 1];
        let present = i2c
            .write_read(TOUCH_I2C_ADDR, &REG_STATUS, &mut status)
            .is_ok()
            || i2c
                .write_read(TOUCH_I2C_ADDR, &REG_STATUS, &mut status)
                .is_ok();

        Self {
            i2c,
            _rst: rst,
            gamepad: TouchGamepad::new(),
            present,
            active_points: 0,
            active_pts_buf: [(0, 0); MAX_SLOTS],
            last_landscape: (0, 0),
            touch_frames: 0,
            i2c_error_streak: 0,
        }
    }

    /// Centro activo `(xl, yl)` en `480×320` del stick flotante cuando el pulgar está apoyado.
    #[inline]
    #[must_use]
    pub const fn stick_anchor(&self) -> Option<(i32, i32)> {
        self.gamepad.stick_anchor()
    }

    /// Indica si el controlador táctil respondió en `0x55` al arrancar.
    #[inline]
    #[must_use]
    pub const fn is_present(&self) -> bool {
        self.present
    }

    /// Número de dedos apoyados en el último muestreo (`0..=2`).
    #[inline]
    #[must_use]
    pub const fn active_points(&self) -> u8 {
        self.active_points
    }

    /// Puntos táctiles activos `(xl, yl)` en el fotograma actual (`480×320`).
    #[inline]
    #[must_use]
    pub fn active_landscape_points(&self) -> &[(u16, u16)] {
        &self.active_pts_buf[..usize::from(self.active_points).min(MAX_SLOTS)]
    }

    /// Última coordenada apaisada `(xl, yl)` registrada (`480×320`).
    #[inline]
    #[must_use]
    pub const fn last_landscape(&self) -> (u16, u16) {
        self.last_landscape
    }

    /// Total de frames con al menos un contacto táctil activo desde el arranque.
    #[inline]
    #[must_use]
    pub const fn touch_frames(&self) -> u32 {
        self.touch_frames
    }

    /// Lee hasta dos contactos simultáneos en una única transacción I2C de 14 bytes (`0x0014`)
    /// sin bloquear el frame y devuelve el [`ControllerState`] del mando virtual N64.
    ///
    /// El bit `0x80` del primer byte de cada ranura (`0x0014` y `0x001B`) ya codifica la validez
    /// de cada punto táctil en el `ST7123`, evitando una transacción previa redundante a `0x0010`.
    pub fn poll(&mut self) -> ControllerState {
        if !self.present {
            return ControllerState::NEUTRAL;
        }

        let mut raw = [0_u8; SLOT_STRIDE * MAX_SLOTS];
        if self
            .i2c
            .write_read(TOUCH_I2C_ADDR, &REG_COORDS, &mut raw)
            .is_err()
        {
            // `FIR-03`: repetir hasta 3 cuadros el último muestreo válido ante un error transitorio
            // de I2C para no soltar el stick ni reinterpretarlo como `START`/`Z` al recuperarse.
            self.i2c_error_streak = self.i2c_error_streak.saturating_add(1);
            if self.i2c_error_streak <= MAX_I2C_HOLD_FRAMES {
                let n = usize::from(self.active_points).min(MAX_SLOTS);
                return self.gamepad.update(&self.active_pts_buf[..n]);
            }
            self.active_points = 0;
            return self.gamepad.update(&[]);
        }
        self.i2c_error_streak = 0;

        let mut pts = [(0_u16, 0_u16); MAX_SLOTS];
        let mut count = 0_usize;

        for slot_idx in 0..MAX_SLOTS {
            let base = slot_idx * SLOT_STRIDE;
            let b0 = raw[base];
            if (b0 & 0x80) == 0 {
                continue;
            }
            let xp = (u16::from(b0 & 0x3F) << 8) | u16::from(raw[base + 1]);
            let yp = (u16::from(raw[base + 2] & 0x3F) << 8) | u16::from(raw[base + 3]);
            if xp <= 320 && yp <= 480 {
                let pt = TouchGamepad::portrait_to_landscape(xp, yp);
                pts[count] = pt;
                self.last_landscape = pt;
                count += 1;
            }
        }

        self.active_points = count as u8;
        self.active_pts_buf = pts;
        if count > 0 {
            self.touch_frames = self.touch_frames.wrapping_add(1);
        }

        self.gamepad.update(&pts[..count])
    }
}
