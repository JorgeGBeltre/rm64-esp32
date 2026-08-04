//! Driver de comandos y configuración para el panel TFT ST7796S (480×320).
//!
//! Conforme a ADR-007, ADR-008 y ADR-016.
//! Controla la inicialización de comandos, formato RGB565 de 16 bits y rango de dirección de memoria.

#![allow(missing_docs)]

/// Comandos oficiales del ST7796S.
pub mod cmd {
    pub const NOP: u8 = 0x00;
    pub const SWRESET: u8 = 0x01;
    pub const SLPOUT: u8 = 0x11;
    pub const NORON: u8 = 0x13;
    pub const INVOFF: u8 = 0x20;
    pub const INVON: u8 = 0x21;
    pub const DISPOFF: u8 = 0x28;
    pub const DISPON: u8 = 0x29;
    pub const CASET: u8 = 0x2A;
    pub const RASET: u8 = 0x2B;
    pub const RAMWR: u8 = 0x2C;
    pub const MADCTL: u8 = 0x36;
    pub const COLMOD: u8 = 0x3A;
    pub const TEON: u8 = 0x35;
}

/// Banderas de orientación para MADCTL.
pub mod madctl {
    pub const MY: u8 = 0x80;
    pub const MX: u8 = 0x40;
    pub const MV: u8 = 0x20;
    pub const ML: u8 = 0x10;
    pub const BGR: u8 = 0x08;

    /// Orientación apaisada (Landscape 480×320) estándar.
    pub const LANDSCAPE: u8 = MV | MX | BGR;
}

/// Ancho nativo del panel en píxeles.
pub const PANEL_WIDTH: u16 = 480;

/// Alto nativo del panel en píxeles.
pub const PANEL_HEIGHT: u16 = 320;

/// Ancho interno de renderizado (ADR-007).
pub const RENDER_WIDTH: u16 = 240;

/// Alto interno de renderizado (ADR-007).
pub const RENDER_HEIGHT: u16 = 160;

/// Secuencia de inicialización del panel ST7796S.
///
/// Retorna la secuencia de (comando, datos_bytes) que se envían al panel durante la fase de init.
pub const INIT_SEQUENCE: &[(u8, &[u8])] = &[
    (cmd::SWRESET, &[]),
    (cmd::SLPOUT, &[]),
    (cmd::COLMOD, &[0x55]), // 16-bit RGB565
    (cmd::MADCTL, &[madctl::LANDSCAPE]),
    (cmd::TEON, &[0x00]), // Tearing Effect activado en modo V-Blanking
    (cmd::INVON, &[]),
    (cmd::NORON, &[]),
    (cmd::DISPON, &[]),
];

/// Colores predefinidos RGB565 (16 bits) para pruebas visuales.
pub mod color565 {
    pub const RED: u16 = 0xF800;
    pub const GREEN: u16 = 0x07E0;
    pub const BLUE: u16 = 0x001F;
    pub const WHITE: u16 = 0xFFFF;
    pub const BLACK: u16 = 0x0000;
    pub const YELLOW: u16 = 0xFFE0;
    pub const CYAN: u16 = 0x07FF;
    pub const MAGENTA: u16 = 0xF81F;
}

/// Control del driver ST7796S mediante GPIOs de salida.
pub struct St7796sDriver<'a> {
    data_pins: [esp_hal::gpio::Output<'a>; 8],
    cs: esp_hal::gpio::Output<'a>,
    dc: esp_hal::gpio::Output<'a>,
    wr: esp_hal::gpio::Output<'a>,
    rst: esp_hal::gpio::Output<'a>,
    bl: esp_hal::gpio::Output<'a>,
}

impl<'a> St7796sDriver<'a> {
    /// Crea un nuevo controlador ST7796S sobre los pines GPIO asignados.
    pub fn new(
        data_pins: [esp_hal::gpio::Output<'a>; 8],
        cs: esp_hal::gpio::Output<'a>,
        dc: esp_hal::gpio::Output<'a>,
        wr: esp_hal::gpio::Output<'a>,
        rst: esp_hal::gpio::Output<'a>,
        bl: esp_hal::gpio::Output<'a>,
    ) -> Self {
        Self {
            data_pins,
            cs,
            dc,
            wr,
            rst,
            bl,
        }
    }

    /// Escribe un byte en el bus de datos de 8 bits y genera un pulso en WR.
    #[inline(always)]
    fn write_bus(&mut self, val: u8) {
        for i in 0..8 {
            if (val & (1 << i)) != 0 {
                self.data_pins[i].set_high();
            } else {
                self.data_pins[i].set_low();
            }
        }
        self.wr.set_low();
        self.wr.set_high();
    }

    /// Envía un comando de 8 bits (DC = LOW).
    pub fn send_cmd(&mut self, cmd: u8) {
        self.dc.set_low();
        self.cs.set_low();
        self.write_bus(cmd);
        self.cs.set_high();
    }

    /// Envía un byte de datos (DC = HIGH).
    pub fn send_data(&mut self, data: u8) {
        self.dc.set_high();
        self.cs.set_low();
        self.write_bus(data);
        self.cs.set_high();
    }

    /// Envía una ráfaga de datos en bytes.
    pub fn send_data_bytes(&mut self, data: &[u8]) {
        self.dc.set_high();
        self.cs.set_low();
        for &b in data {
            self.write_bus(b);
        }
        self.cs.set_high();
    }

    /// Realiza el ciclo completo de reset por hardware y secuencia de comandos.
    pub fn init(&mut self, delay: &mut esp_hal::delay::Delay) {
        // Reset Hardware (Low -> Delay -> High -> Delay)
        self.rst.set_high();
        delay.delay_millis(10);
        self.rst.set_low();
        delay.delay_millis(20);
        self.rst.set_high();
        delay.delay_millis(120);

        // Secuencia de comandos de inicialización
        for &(command, data) in INIT_SEQUENCE {
            self.send_cmd(command);
            if !data.is_empty() {
                self.send_data_bytes(data);
            }
            if command == cmd::SWRESET {
                delay.delay_millis(120);
            } else if command == cmd::SLPOUT {
                delay.delay_millis(120);
            }
        }

        // Encender retroiluminación
        self.bl.set_high();
    }

    /// Define la ventana activa de renderizado (CASET + RASET + RAMWR).
    pub fn set_window(&mut self, x0: u16, y0: u16, x1: u16, y1: u16) {
        self.send_cmd(cmd::CASET);
        self.send_data((x0 >> 8) as u8);
        self.send_data((x0 & 0xFF) as u8);
        self.send_data((x1 >> 8) as u8);
        self.send_data((x1 & 0xFF) as u8);

        self.send_cmd(cmd::RASET);
        self.send_data((y0 >> 8) as u8);
        self.send_data((y0 & 0xFF) as u8);
        self.send_data((y1 >> 8) as u8);
        self.send_data((y1 & 0xFF) as u8);

        self.send_cmd(cmd::RAMWR);
    }

    /// Rellena toda la pantalla con un color sólido de 16 bits (RGB565).
    pub fn fill_solid_color(&mut self, color: u16) {
        self.set_window(0, 0, PANEL_WIDTH - 1, PANEL_HEIGHT - 1);
        let hi = (color >> 8) as u8;
        let lo = (color & 0xFF) as u8;

        self.dc.set_high();
        self.cs.set_low();
        for _ in 0..(PANEL_WIDTH as usize * PANEL_HEIGHT as usize) {
            self.write_bus(hi);
            self.write_bus(lo);
        }
        self.cs.set_high();
    }

    /// Genera y muestra un patrón checkerboard en la pantalla (bloques de 32×32 píxeles).
    pub fn fill_checkerboard(&mut self, color1: u16, color2: u16) {
        self.set_window(0, 0, PANEL_WIDTH - 1, PANEL_HEIGHT - 1);

        self.dc.set_high();
        self.cs.set_low();
        for y in 0..PANEL_HEIGHT {
            for x in 0..PANEL_WIDTH {
                let tile_x = x / 32;
                let tile_y = y / 32;
                let color = if (tile_x + tile_y) % 2 == 0 {
                    color1
                } else {
                    color2
                };
                let hi = (color >> 8) as u8;
                let lo = (color & 0xFF) as u8;
                self.write_bus(hi);
                self.write_bus(lo);
            }
        }
        self.cs.set_high();
    }

    /// Transfiere un tile o buffer de píxeles RGB565 a una región específica de la pantalla.
    pub fn draw_tile(&mut self, x: u16, y: u16, width: u16, height: u16, pixels: &[u16]) {
        self.set_window(x, y, x + width - 1, y + height - 1);

        self.dc.set_high();
        self.cs.set_low();
        for &color in pixels {
            let hi = (color >> 8) as u8;
            let lo = (color & 0xFF) as u8;
            self.write_bus(hi);
            self.write_bus(lo);
        }
        self.cs.set_high();
    }
}

