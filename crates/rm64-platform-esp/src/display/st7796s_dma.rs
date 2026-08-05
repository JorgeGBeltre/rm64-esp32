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

/// Filas de origen que van en cada mitad.
///
/// **El tile viaja en dos trozos y no entero**, y no es por el panel: es por memoria. Solapar el
/// DMA con la CPU pide dos búferes, y dos tiles enteros son 51 200 bytes que **no caben** — la
/// pila del núcleo 0 son 30 236 y el marco de `main` ya ocupa 8 672, así que quitarle 25 600 la
/// dejaría en 4 636. Con medias alturas los dos búferes suman los mismos 25 600 de cuando había
/// uno solo, y el solapamiento sale igual.
pub const MITAD_H: usize = TILE_H / 2;

/// Bytes de media altura de tile ya expandida. Es el tamaño de **cada** búfer.
pub const BYTES_MITAD: usize = TILE_W_2X * (MITAD_H * 2) * 2;

/// Los dos búferes juntos, que es lo que hay que reservar.
pub const BYTES_TOTALES: usize = BYTES_MITAD * 2;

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

/// Descriptores de DMA **por búfer**.
///
/// Cada uno cubre como mucho 4 092 bytes, y hay que redondear hacia arriba: con [`BYTES_MITAD`]
/// = 12 800 salen cuatro.
///
/// Se expone para que si el tamaño cambia, el número de descriptores cambie con él en vez de
/// quedarse corto en silencio — que es un DMA que transfiere de menos y media pantalla del frame
/// anterior.
pub const DESCRIPTORES: usize = BYTES_MITAD.div_ceil(4092);

/// El panel por LCD_CAM.
pub struct St7796sDma<'d> {
    i8080: Option<I8080<'d, Blocking>>,
    cs: Output<'d>,
    rst: Output<'d>,
    bl: Output<'d>,
    /// Los búferes que **no** están en vuelo.
    ///
    /// Son dos y se turnan: mientras el DMA lee de uno, la CPU llena el otro. Es todo el
    /// solapamiento, y por eso son dos y no uno.
    libres: [Option<DmaTxBuf>; 2],
    /// La transferencia en curso, si la hay.
    ///
    /// Mientras está aquí, el periférico y su búfer son suyos: el tipo impide tocar la ventana o
    /// lanzar otra encima, que es justo lo que no se puede hacer.
    vuelo: Option<esp_hal::lcd_cam::lcd::i8080::I8080Transfer<'d, DmaTxBuf, Blocking>>,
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
    /// Los dos búferes se parten aquí dentro, de una tira de [`BYTES_TOTALES`] y sus descriptores.
    pub fn new(
        i8080: I8080<'d, Blocking>,
        cs: Output<'d>,
        rst: Output<'d>,
        bl: Output<'d>,
        descriptores: &'static mut [DmaDescriptor],
        memoria: &'static mut [u8],
    ) -> Result<Self, esp_hal::dma::DmaBufError> {
        let (desc_a, desc_b) = descriptores.split_at_mut(DESCRIPTORES);
        let (mem_a, mem_b) = memoria.split_at_mut(BYTES_MITAD);

        // El orden de los dos da igual: se turnan.
        let libres = [
            Some(DmaTxBuf::new(desc_a, mem_a)?),
            Some(DmaTxBuf::new(desc_b, mem_b)?),
        ];

        Ok(Self {
            i8080: Some(i8080),
            cs,
            rst,
            bl,
            libres,
            vuelo: None,
        })
    }

    /// Saca uno de los dos búferes libres, el que haya.
    ///
    /// Devuelve `None` si los dos están ocupados, que solo puede pasar si alguien lanza dos
    /// transferencias sin cerrar ninguna — y entonces lo correcto es no dibujar, no esperar a
    /// ciegas.
    fn coge_libre(&mut self) -> Option<DmaTxBuf> {
        self.libres[0].take().or_else(|| self.libres[1].take())
    }

    /// Devuelve un búfer al turno.
    fn deja_libre(&mut self, buf: DmaTxBuf) {
        if self.libres[0].is_none() {
            self.libres[0] = Some(buf);
        } else {
            self.libres[1] = Some(buf);
        }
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
    ///
    /// **Es bloqueante a propósito.** Un comando es de cuatro bytes: solaparlo no ahorra nada y
    /// dejaría la ventana en el aire mientras alguien manda píxeles, que es la forma exacta de
    /// pintar un tile en el sitio del anterior.
    fn manda(&mut self, comando: u8, datos: &[u8]) {
        // Cerrar lo que hubiera en vuelo: el periférico solo admite una transferencia.
        self.cierra_envio();

        let (Some(i8080), Some(mut buf)) = (self.i8080.take(), self.coge_libre()) else {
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
                self.deja_libre(buf);
            }
            Err((_, i8080, buf)) => {
                // Un fallo de DMA aquí deja el panel a medio configurar. Se devuelven las piezas
                // para que el siguiente comando pueda intentarlo en vez de dejar el driver
                // inutilizable, y quien mire la pantalla verá que algo va mal.
                self.i8080 = Some(i8080);
                self.deja_libre(buf);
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

    /// Expande media altura del tile en el búfer que se le dé.
    ///
    /// Cada píxel se escribe cuatro veces —dos en horizontal, dos en vertical— y en big-endian,
    /// que es como el panel espera el RGB565.
    fn expande(destino: &mut [u8], src: &[u16; TILE_W * TILE_H], mitad: usize) {
        for y in 0..MITAD_H {
            let fila = mitad * MITAD_H + y;
            let fila_src = &src[fila * TILE_W..(fila + 1) * TILE_W];
            let base = y * 2 * TILE_W_2X * 2;

            for (x, &px) in fila_src.iter().enumerate() {
                let [alto, bajo] = px.to_be_bytes();
                let o = base + x * 4;
                destino[o] = alto;
                destino[o + 1] = bajo;
                destino[o + 2] = alto;
                destino[o + 3] = bajo;
            }

            // La segunda línea es copia de la primera: copiar una rodaja sale mucho más barato
            // que volver a expandir píxel a píxel.
            let (arriba, abajo) = destino.split_at_mut(base + TILE_W_2X * 2);
            abajo[..TILE_W_2X * 2].copy_from_slice(&arriba[base..base + TILE_W_2X * 2]);
        }
    }

    /// Espera a que termine el envío que hubiera en vuelo y recupera las piezas.
    ///
    /// Devuelve `false` si esa transferencia falló.
    fn cierra_envio(&mut self) -> bool {
        let Some(transferencia) = self.vuelo.take() else {
            return true;
        };
        let (resultado, i8080, buf) = transferencia.wait();
        self.i8080 = Some(i8080);
        self.deja_libre(buf);
        resultado.is_ok()
    }

    /// Vuelca un tile expandido 2×, **solapando el DMA con el trabajo de la CPU**.
    ///
    /// # Qué se solapa y qué no
    ///
    /// El tile va en dos mitades, cada una en su búfer. Mientras el DMA transfiere la primera, la
    /// CPU expande la segunda; y mientras transfiere la última mitad de un tile, quien llama
    /// puede rasterizar el siguiente — por eso esto **no espera al final**, y hay que cerrar la
    /// secuencia con [`St7796sDma::termina`].
    ///
    /// # Dos mitades y no dos tiles enteros, por memoria
    ///
    /// Solapar pide dos búferes. Con tiles enteros serían 51 200 bytes y **no caben**: la pila
    /// del núcleo 0 son 30 236 y el marco de `main` ya son 8 672, así que quitarle 25 600 la
    /// dejaría en 4 636. Con medias alturas los dos búferes suman los mismos 25 600 de antes y el
    /// solapamiento sale igual.
    ///
    /// La segunda mitad va con `RAMWRC` y no con `RAMWR`: el segundo continúa donde lo dejó el
    /// primero, mientras que `RAMWR` volvería al origen de la ventana y las dos mitades se
    /// pisarían.
    pub fn draw_tile_2x(&mut self, tile_idx: usize, src: &[u16; TILE_W * TILE_H]) -> bool {
        // Tres tiles por fila, igual que el rasterizador (240 / 80).
        let col = (tile_idx % 3) as u16;
        let fila = (tile_idx / 3) as u16;
        let x0 = col * TILE_W_2X as u16;
        let y0 = fila * TILE_H_2X as u16;

        let mut bien = true;

        for mitad in 0..2 {
            // **Expandir ANTES de esperar**: esto es lo que corre mientras el DMA anterior viaja.
            let Some(mut buf) = self.coge_libre() else {
                return false;
            };
            buf.set_length(BYTES_MITAD);
            Self::expande(buf.as_mut_slice(), src, mitad);

            // Ahora sí, esperar al anterior: el periférico no admite dos a la vez, y la ventana
            // no se puede tocar con una transferencia en curso.
            bien &= self.cierra_envio();

            if mitad == 0 {
                self.ventana(
                    x0,
                    y0,
                    x0 + TILE_W_2X as u16 - 1,
                    y0 + TILE_H_2X as u16 - 1,
                );
            }

            let Some(i8080) = self.i8080.take() else {
                return false;
            };
            let comando = if mitad == 0 { cmd::RAMWR } else { cmd::RAMWRC };

            match i8080.send(comando, 0, buf) {
                Ok(t) => self.vuelo = Some(t),
                Err((_, i8080, buf)) => {
                    self.i8080 = Some(i8080);
                    self.deja_libre(buf);
                    bien = false;
                }
            }
        }

        bien
    }

    /// Cierra la última transferencia del frame.
    ///
    /// **Hay que llamarla antes de volver a tocar el renderizador**, porque el DMA sigue leyendo
    /// del búfer hasta que termina. Sin esto, el frame siguiente empezaría a expandir encima de
    /// bytes que todavía viajan al panel — y el síntoma serían tiles con dos frames mezclados,
    /// que parece un fallo de rasterizado.
    pub fn termina(&mut self) -> bool {
        self.cierra_envio()
    }
}
