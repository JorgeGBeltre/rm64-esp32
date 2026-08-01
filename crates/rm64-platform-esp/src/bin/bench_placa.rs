//! Mide ciclos por píxel del rasterizador **en la placa**.
//!
//! Es el binario que llena la primera fila de `benches/history.csv`. Todo lo demás del
//! proyecto se puede medir en el PC; esto no: PERFORMANCE_GUIDE §6 dice que ni los ciclos por
//! píxel se transfieren entre un x86-64 y un Xtensa LX7, así que el número que decide el
//! go/no-go de M5 solo sale de aquí.
//!
//! # La misma escena que el anfitrión, y no una parecida
//!
//! Corre `rm64_render::escena::Escena`, exactamente la que mide `bench-render` en el PC. Si
//! fueran dos montajes distintos, el día que los ciclos salieran mal nadie podría distinguir
//! «el rasterizador es lento» de «las escenas ya no eran la misma».
//!
//! Y por eso este binario **también imprime las cuentas de trabajo**: si los triángulos y los
//! píxeles cubiertos no coinciden con los del anfitrión, la comparación no vale y hay que
//! mirar eso antes que los ciclos.
//!
//! # Ciclos por píxel se calcula POR TILE
//!
//! §3.4 lo pide así y no es un capricho: el caso peor de un rasterizador por tiles lo marca el
//! tile más cargado, no el promedio. Un frame con un tile a 300 ciclos por píxel y once a 20 se
//! sale del presupuesto aunque la media parezca cómoda. Aquí se registran los dos.
//!
//! # Lo que este número NO incluye
//!
//! **El segundo núcleo está parado.** El juego de verdad reparte geometría y rasterizado entre
//! los dos (ADR-017) y comparte la caché y el bus con el otro, así que la contención real
//! empeorará lo que salga aquí. Este es el número optimista: si ya no cabe, no cabrá nunca.
//!
//! Tampoco incluye la expansión 2× ni el volcado por DMA al panel, que van en el presupuesto de
//! §2.2 pero no en el del rasterizador.

#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::panic::PanicInfo;

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::Blocking;

use rm64_platform_esp::profiler;
use rm64_render::escena::Escena;
use rm64_render::geometry::TILE_COUNT;
use rm64_render::{SoftwareRenderer, RENDERIZADOR_INICIAL};

// Descriptor de aplicación de ESP-IDF. Ver la nota de los otros binarios.
esp_bootloader_esp_idf::esp_app_desc!();

/// Frames que se miden. Mínimo de PERFORMANCE_GUIDE §7.2.
const FRAMES: usize = 300;

/// Frames de calentamiento que se descartan. §7.2.
///
/// En la placa no son cosméticos: el código vive en flash externa detrás de una caché pequeña,
/// y la primera pasada paga fallos que no representan el estado estacionario.
const DESCARTADOS: usize = 30;

/// El renderizador, en `.bss` y no en la pila.
///
/// Son unas decenas de kilobytes. Construirlo en la pila de `main` dejaría que el compilador
/// materializase una copia temporal del mismo tamaño antes de moverlo, y ese pico transitorio
/// es justo la clase de cosa que solo se descubre cuando la placa se reinicia sola.
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// Muestras por frame. Estáticas por el mismo motivo que el renderizador.
static mut CICLOS_FRAME: [u32; FRAMES] = [0; FRAMES];
static mut CICLOS_GEOM: [u32; FRAMES] = [0; FRAMES];
static mut CICLOS_RASTER: [u32; FRAMES] = [0; FRAMES];
/// Ciclos por píxel del peor tile, en centésimas para no perder decimales en un entero.
static mut CPP_PEOR_CENT: [u32; FRAMES] = [0; FRAMES];
/// Ciclos por píxel del frame entero, en centésimas.
static mut CPP_FRAME_CENT: [u32; FRAMES] = [0; FRAMES];

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    let uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);

    let mut con = Consola(uart);

    con.linea("");
    con.linea("=== RM64 — bench de rasterizado en placa ===");
    con.linea("240 MHz · un solo núcleo · escena compartida con el anfitrión");

    // SAFETY: este binario es de un solo núcleo y no arranca el de aplicación, así que nadie
    // más puede nombrar estos estáticos. Las referencias se forman una vez, aquí, y no
    // escapan. Es el mismo patrón que `hello_dual_core` usa con la pila del segundo núcleo.
    let render: &'static mut SoftwareRenderer = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
    let ciclos_frame: &'static mut [u32; FRAMES] =
        unsafe { &mut *core::ptr::addr_of_mut!(CICLOS_FRAME) };
    let ciclos_geom: &'static mut [u32; FRAMES] =
        unsafe { &mut *core::ptr::addr_of_mut!(CICLOS_GEOM) };
    let ciclos_raster: &'static mut [u32; FRAMES] =
        unsafe { &mut *core::ptr::addr_of_mut!(CICLOS_RASTER) };
    let cpp_peor: &'static mut [u32; FRAMES] =
        unsafe { &mut *core::ptr::addr_of_mut!(CPP_PEOR_CENT) };
    let cpp_frame: &'static mut [u32; FRAMES] =
        unsafe { &mut *core::ptr::addr_of_mut!(CPP_FRAME_CENT) };

    let escena = Escena::muro("muro_denso", 4, 3, 3);
    con.kv("objetos en la escena", escena.objetos() as u32);
    con.kv(
        "memoria del renderizador (B)",
        size_of::<SoftwareRenderer>() as u32,
    );

    // Calentamiento.
    for n in 0..DESCARTADOS {
        let _ = escena.frame(render, n);
    }

    con.linea("midiendo...");

    let mut trabajo = TrabajoDelFrame::default();

    for i in 0..FRAMES {
        let n = DESCARTADOS + i;

        let t_frame = profiler::ccount();

        let t_geom = profiler::ccount();
        escena.geometria(render, n);
        ciclos_geom[i] = profiler::cycles_since(t_geom);

        // El rasterizado se mide tile a tile: es la única forma de sacar el peor caso, que es
        // lo que decide si el frame llega a tiempo (§3.4).
        let t_raster = profiler::ccount();
        let mut peor_cent = 0_u32;
        let mut px_previos = 0_usize;

        for tile in 0..TILE_COUNT {
            let t_tile = profiler::ccount();
            let _ = render.render_tile(tile);
            let c = profiler::cycles_since(t_tile);

            let px_ahora = render.stats().pixels;
            let px = (px_ahora - px_previos) as u32;
            px_previos = px_ahora;

            // Un tile sin píxeles escritos no tiene ciclos por píxel: dividir daría infinito y
            // contaminaría el máximo. Se salta, y el tiempo que costó ya está en el total.
            if let Some(cpp) = c.saturating_mul(100).checked_div(px) {
                peor_cent = peor_cent.max(cpp);
            }
        }

        ciclos_raster[i] = profiler::cycles_since(t_raster);
        ciclos_frame[i] = profiler::cycles_since(t_frame);
        cpp_peor[i] = peor_cent;

        let s = render.stats();
        cpp_frame[i] = if s.pixels > 0 {
            ciclos_raster[i].saturating_mul(100) / s.pixels as u32
        } else {
            0
        };

        // El trabajo es idéntico en todos los frames de una misma cámara, pero se guarda el del
        // último para poder cotejarlo con el del anfitrión.
        trabajo = TrabajoDelFrame {
            tris: s.triangles as u32,
            cubiertos: s.pixels_covered as u32,
            escritos: s.pixels as u32,
        };
    }

    ciclos_frame.sort_unstable();
    ciclos_geom.sort_unstable();
    ciclos_raster.sort_unstable();
    cpp_peor.sort_unstable();
    cpp_frame.sort_unstable();

    con.linea("");
    con.linea("-- trabajo (tiene que coincidir con el del anfitrión) --");
    con.kv("triangulos", trabajo.tris);
    con.kv("px cubiertos", trabajo.cubiertos);
    con.kv("px escritos", trabajo.escritos);

    con.linea("");
    con.linea("-- ciclos --");
    con.dos(
        "frame completo   mediana / p99",
        mediana(ciclos_frame),
        p99(ciclos_frame),
    );
    con.dos(
        "geometria        mediana / p99",
        mediana(ciclos_geom),
        p99(ciclos_geom),
    );
    con.dos(
        "rasterizado      mediana / p99",
        mediana(ciclos_raster),
        p99(ciclos_raster),
    );

    con.linea("");
    con.linea("-- ciclos por pixel (centesimas) --");
    con.dos("frame  mediana / p99", mediana(cpp_frame), p99(cpp_frame));
    con.dos("PEOR TILE  mediana / p99", mediana(cpp_peor), p99(cpp_peor));

    con.linea("");
    con.linea("fila para benches/history.csv (pon tu commit y la fecha delante):");
    con.linea("commit,fecha,escena,ciclos_px_mediana,ciclos_px_p99,frame_ms_mediana,frame_ms_p99,sram_pico");
    con.fila(
        escena.nombre,
        mediana(cpp_peor),
        p99(cpp_peor),
        mediana(ciclos_frame),
        p99(ciclos_frame),
        size_of::<SoftwareRenderer>() as u32,
    );

    con.linea("");
    con.linea("AVISO: el segundo nucleo esta parado. Con los dos, la contencion empeora esto.");
    con.linea("AVISO: sram_pico es solo el tamano estatico del renderizador, no el pico real.");
    con.linea("=== fin ===");

    loop {
        core::hint::spin_loop();
    }
}

/// Lo que se dibujó, para cotejarlo con el anfitrión.
#[derive(Clone, Copy, Default)]
struct TrabajoDelFrame {
    tris: u32,
    cubiertos: u32,
    escritos: u32,
}

/// Mediana de una muestra ya ordenada.
fn mediana(v: &[u32]) -> u32 {
    v[v.len() / 2]
}

/// Percentil 99 de una muestra ya ordenada, con el índice redondeado hacia arriba.
///
/// La misma cuenta que hace el arnés del anfitrión: si las dos no redondearan igual, dos
/// columnas que se llaman `p99` no significarían lo mismo.
fn p99(v: &[u32]) -> u32 {
    let n = v.len();
    let idx = (n * 99).div_ceil(100).saturating_sub(1).min(n - 1);
    v[idx]
}

/// La UART, sin cerrojo: aquí solo hay un núcleo imprimiendo.
struct Consola(Uart<'static, Blocking>);

impl Consola {
    fn linea(&mut self, s: &str) {
        self.escribir(s.as_bytes());
        self.escribir(b"\r\n");
    }

    fn kv(&mut self, clave: &str, valor: u32) {
        let mut b = Buf::new();
        let _ = write!(&mut b, "{clave}: {valor}");
        self.linea(b.as_str());
    }

    fn dos(&mut self, clave: &str, a: u32, b_: u32) {
        let mut b = Buf::new();
        let _ = write!(&mut b, "{clave}: {a} / {b_}");
        self.linea(b.as_str());
    }

    fn fila(
        &mut self,
        escena: &str,
        cpp_med: u32,
        cpp_p99: u32,
        f_med: u32,
        f_p99: u32,
        sram: u32,
    ) {
        // Los ciclos de frame se pasan a milisegundos a 240 MHz. Se hace aquí y no en una hoja
        // de cálculo para que la fila salga lista y nadie se equivoque de divisor.
        let mut b = Buf::new();
        let _ = write!(
            &mut b,
            ",,{escena},{}.{:02},{}.{:02},{}.{:03},{}.{:03},{sram}",
            cpp_med / 100,
            cpp_med % 100,
            cpp_p99 / 100,
            cpp_p99 % 100,
            f_med / 240_000,
            (f_med / 240) % 1000,
            f_p99 / 240_000,
            (f_p99 / 240) % 1000,
        );
        self.linea(b.as_str());
    }

    fn escribir(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            match self.0.write(data) {
                Ok(0) | Err(_) => break,
                Ok(n) => data = &data[n..],
            }
        }
        let _ = self.0.flush();
    }
}

/// Buffer de formateo en la pila. No hay `alloc` en este target (ADR-012).
struct Buf {
    buf: [u8; 128],
    len: usize,
}

impl Buf {
    const fn new() -> Self {
        Self {
            buf: [0; 128],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("<utf8 inválido>")
    }
}

impl core::fmt::Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        if bytes.len() <= self.buf.len() - self.len {
            self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
