//! El mismo panel, por el periférico LCD_CAM y con DMA.
//!
//! # Por qué existe: el volcado era el 89 % del frame
//!
//! El driver de al lado golpea ocho GPIO de datos y la señal WR a mano, byte a byte. Con el juego
//! corriendo en la placa se midió lo que cuesta:
//!
//! | | ciclos | ms |
//! |---|---:|---:|
//! | rasterizar los doce tiles | 1 763 505 | 7 |
//! | **volcarlos al panel** | **46 122 138** | **192** |
//!
//! **Veintiséis veces más que rasterizar.** Toda la serie de optimizaciones del rasterizador
//! —de 149,20 a 102,53 ciclos por píxel, el segundo núcleo, el rechazo temprano por Z— corría
//! detrás de esto.
//!
//! El ESP32-S3 trae un periférico, LCD_CAM, que habla i8080 por hardware y se alimenta por DMA:
//! el reloj de píxel lo genera él, y la CPU no toca ni un GPIO durante la transferencia.
//!
//! # Lo que este driver NO puede hacer, y por qué el búfer es grande
//!
//! LCD_CAM manda los bytes que le des; **no sabe duplicar píxeles**. La expansión 2× de ADR-007
//! —rasterizar 240×160 y presentar 480×320— sigue siendo trabajo de la CPU, así que hay que
//! escribir el tile ya expandido en un búfer que el DMA pueda leer: 160×80 píxeles de 16 bits,
//! **25 600 bytes**.
//!
//! Eso sí es una mejora: expandir son escrituras a SRAM seguidas, no doscientas mil escrituras a
//! registro de GPIO con su conmutación de WR.
//!
//! # CS y RD no los toca el periférico
//!
//! LCD_CAM saca datos, WR y DC. La selección de chip y la señal de lectura se quedan como GPIO
//! normales: CS se mantiene bajo mientras dura la sesión y RD ni se conecta, porque de este panel
//! no se lee nada.

use esp_hal::dma::{DmaDescriptor, DmaTxBuf};
use esp_hal::gpio::Output;
use esp_hal::lcd_cam::lcd::i8080::{Config as I8080Config, I8080};
use esp_hal::time::Rate;
use esp_hal::Blocking;

use super::st7796s::{cmd, INIT_SEQUENCE};

/// Ancho del tile rasterizado, en píxeles.
const TILE_W: usize = 80;
/// Alto del tile rasterizado.
const TILE_H: usize = 40;

/// Ancho del tile ya expandido 2×.
pub const TILE_W_2X: usize = TILE_W * 2;
/// Alto del tile ya expandido 2×.
pub const TILE_H_2X: usize = TILE_H * 2;

/// Píxeles de un tile expandido.
pub const PIXELES_2X: usize = TILE_W_2X * TILE_H_2X;
/// Bytes que ocupa. Es el tamaño del búfer de DMA.
pub const BYTES_2X: usize = PIXELES_2X * 2;

/// Frecuencia del reloj de píxel.
///
/// # No se sube «porque el panel aguanta»
///
/// El ST7796S admite un ciclo de escritura de 66 ns en su hoja de datos, o sea unos 15 MHz. Se
/// deja en 20 MHz porque el errata del S3 obliga a que el divisor de LCD_PCLK sea al menos 2 y
/// esp-hal dobla la frecuencia pedida para compensarlo — el reloj real que sale es el que se pide.
///
/// Subirlo sin osciloscopio es la clase de cambio que funciona en una placa y falla en otra, y en
/// el peor caso da píxeles corruptos que parecen un fallo del rasterizador.
const RELOJ: Rate = Rate::from_mhz(20);

/// Cuántos descriptores de DMA hacen falta para el búfer de un tile.
///
/// Cada descriptor cubre como mucho 4 092 bytes, y hay que redondear hacia arriba: con
/// [`BYTES_2X`] = 25 600 salen siete.
///
/// Se expone para que quien declare los `static` no tenga que rehacer la cuenta — y para que si
/// [`BYTES_2X`] cambia, el número de descriptores cambie con él en vez de quedarse corto en
/// silencio, que es un DMA que transfiere de menos y una pantalla con la mitad del tile viejo.
pub const DESCRIPTORES: usize = BYTES_2X.div_ceil(4092);

/// El panel por LCD_CAM.
pub struct St7796sDma<'d> {
    i8080: Option<I8080<'d, Blocking>>,
    cs: Output<'d>,
    rst: Output<'d>,
    bl: Output<'d>,
    /// El búfer que lee el DMA, con el tile ya expandido.
    buf: Option<DmaTxBuf>,
}

impl<'d> St7796sDma<'d> {
    /// Monta el driver.
    ///
    /// `descriptores` y `memoria` tienen que vivir tanto como el driver y estar en DRAM: el DMA
    /// no puede leer de flash. Se piden por parámetro en vez de reservarlos aquí para que quien
    /// llame los declare `static` y el tamaño se vea en el mapa de memoria del binario.
    ///
    /// # Errors
    ///
    /// Si la configuración del reloj no es representable, o si el búfer no vale para DMA.
    pub fn new(
        i8080: I8080<'d, Blocking>,
        cs: Output<'d>,
        rst: Output<'d>,
        bl: Output<'d>,
        descriptores: &'static mut [DmaDescriptor],
        memoria: &'static mut [u8],
    ) -> Result<Self, esp_hal::dma::DmaBufError> {
        let buf = DmaTxBuf::new(descriptores, memoria)?;
        Ok(Self {
            i8080: Some(i8080),
            cs,
            rst,
            bl,
            buf: Some(buf),
        })
    }

    /// La configuración del periférico que este panel necesita.
    #[must_use]
    pub fn config() -> I8080Config {
        I8080Config::default().with_frequency(RELOJ)
    }

    /// Reinicia el panel y le manda la secuencia de arranque.
    ///
    /// # La misma tabla que el driver de GPIO
    ///
    /// `INIT_SEQUENCE` se importa del otro módulo en vez de copiarse. Dos tablas de inicialización
    /// del mismo panel se separan en cuanto alguien toca una, y el síntoma —colores invertidos, la
    /// pantalla girada— no apunta a que haya dos.
    pub fn init(&mut self, delay: &mut esp_hal::delay::Delay) {
        self.cs.set_high();
        self.rst.set_high();
        delay.delay_millis(10);
        self.rst.set_low();
        delay.delay_millis(20);
        self.rst.set_high();
        delay.delay_millis(120);

        // CS bajo y ahí se queda: el periférico no lo controla y de este panel no cuelga nadie más.
        self.cs.set_low();

        for &(command, data) in INIT_SEQUENCE {
            self.manda(command, data);
            if command == cmd::SWRESET || command == cmd::SLPOUT {
                delay.delay_millis(120);
            }
        }

        self.bl.set_high();
    }

    /// Manda un comando con sus datos, por DMA.
    ///
    /// Para los pocos bytes de la inicialización el DMA no aporta nada, pero **usar el mismo
    /// camino que los píxeles sí**: si los comandos fueran por GPIO a mano haría falta que dos
    /// dueños distintos se turnaran los mismos pines, y ese es el tipo de cosa que funciona hasta
    /// que deja de funcionar en el arranque.
    fn manda(&mut self, comando: u8, datos: &[u8]) {
        let (Some(i8080), Some(mut buf)) = (self.i8080.take(), self.buf.take()) else {
            return;
        };

        buf.set_length(datos.len());
        if !datos.is_empty() {
            buf.as_mut_slice()[..datos.len()].copy_from_slice(datos);
        }

        match i8080.send(comando, 0, buf) {
            Ok(transferencia) => {
                let (_resultado, i8080, buf) = transferencia.wait();
                self.i8080 = Some(i8080);
                self.buf = Some(buf);
            }
            Err((_, i8080, buf)) => {
                // Un fallo de DMA aquí deja el panel a medio configurar. Se devuelven las piezas
                // para que el siguiente comando pueda intentarlo en vez de dejar el driver
                // inutilizable, y quien mire la pantalla verá que algo va mal.
                self.i8080 = Some(i8080);
                self.buf = Some(buf);
            }
        }
    }

    /// Fija la ventana de escritura y deja el panel esperando píxeles.
    fn ventana(&mut self, x0: u16, y0: u16, x1: u16, y1: u16) {
        self.manda(
            cmd::CASET,
            &[(x0 >> 8) as u8, x0 as u8, (x1 >> 8) as u8, x1 as u8],
        );
        self.manda(
            cmd::RASET,
            &[(y0 >> 8) as u8, y0 as u8, (y1 >> 8) as u8, y1 as u8],
        );
    }

    /// Vuelca un tile expandido 2× al panel.
    ///
    /// Devuelve `false` si el DMA falló, para que quien llame pueda contarlo.
    pub fn draw_tile_2x(&mut self, tile_idx: usize, src: &[u16; TILE_W * TILE_H]) -> bool {
        // Tres tiles por fila, igual que el rasterizador (240 / 80).
        let col = (tile_idx % 3) as u16;
        let fila = (tile_idx / 3) as u16;
        let x0 = col * TILE_W_2X as u16;
        let y0 = fila * TILE_H_2X as u16;

        self.ventana(
            x0,
            y0,
            x0 + TILE_W_2X as u16 - 1,
            y0 + TILE_H_2X as u16 - 1,
        );

        let (Some(i8080), Some(mut buf)) = (self.i8080.take(), self.buf.take()) else {
            return false;
        };

        // **La expansión 2× la hace la CPU, y es lo que queda de trabajo.**
        //
        // Cada píxel del tile se escribe cuatro veces —dos en horizontal, dos en vertical— y en
        // big-endian, que es como el panel espera el RGB565.
        buf.set_length(BYTES_2X);
        let destino = buf.as_mut_slice();
        for y in 0..TILE_H {
            let fila_src = &src[y * TILE_W..(y + 1) * TILE_W];
            let base = y * 2 * TILE_W_2X * 2;

            for (x, &px) in fila_src.iter().enumerate() {
                let [alto, bajo] = px.to_be_bytes();
                let o = base + x * 4;
                destino[o] = alto;
                destino[o + 1] = bajo;
                destino[o + 2] = alto;
                destino[o + 3] = bajo;
            }

            // La segunda línea es copia de la primera: copiar una rodaja es mucho más barato que
            // volver a expandir píxel a píxel.
            let (arriba, abajo) = destino.split_at_mut(base + TILE_W_2X * 2);
            abajo[..TILE_W_2X * 2].copy_from_slice(&arriba[base..base + TILE_W_2X * 2]);
        }

        match i8080.send(cmd::RAMWR, 0, buf) {
            Ok(transferencia) => {
                // El resultado del DMA no se ignora: un fallo aquí es un tile que no llegó al
                // panel, y sin devolverlo la pantalla se quedaría con basura del frame anterior
                // sin que nadie lo supiera.
                let (resultado, i8080, buf) = transferencia.wait();
                self.i8080 = Some(i8080);
                self.buf = Some(buf);
                resultado.is_ok()
            }
            Err((_, i8080, buf)) => {
                self.i8080 = Some(i8080);
                self.buf = Some(buf);
                false
            }
        }
    }
}
