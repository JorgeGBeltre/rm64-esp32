//! Mide ciclos por píxel del rasterizador **en la placa**.
//!
//! # Se llama `bench_placa` y no `bench_render`, a propósito
//!
//! El arnés del anfitrión es `bench-render`, en `rm64-platform-std`. Dos binarios con nombres
//! que solo se distinguen por un guion son una trampa: `cargo` sugiere el otro cuando te
//! equivocas, y desde la raíz del workspace **el de la placa ni siquiera es alcanzable**.
//! El nombre dice dónde corre.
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
use esp_hal::time::{Duration, Instant};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::Blocking;

use core::sync::atomic::{compiler_fence, Ordering};

use rm64_platform_esp::profiler;
use rm64_render::escena::{Escena, FRAMES_POR_VUELTA};
use rm64_render::geometry::TILE_COUNT;
use rm64_render::{SoftwareRenderer, RENDERIZADOR_INICIAL};

// Descriptor de aplicación de ESP-IDF. Ver la nota de los otros binarios.
esp_bootloader_esp_idf::esp_app_desc!();

/// Frames que se miden. Mínimo de PERFORMANCE_GUIDE §7.2.
///
/// **Y además es una vuelta exacta de la cámara**: la escena elige su paso angular para que
/// esta ventana cierre el círculo. Cambiarlo aquí sin cambiarlo allí haría que el percentil 99
/// dejara de ser el peor caso de la escena.
const FRAMES: usize = FRAMES_POR_VUELTA;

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
/// Ciclos por píxel del tile MÁS CARGADO, en centésimas.
///
/// # El peor tile se elige por ciclos absolutos, no por la razón
///
/// `render_tile` empieza limpiando doce mil ochocientos bytes, un coste fijo que no depende de
/// la cobertura. Rankear por ciclos entre píxeles elegiría como «peor» un tile casi vacío,
/// donde ese coste fijo se reparte entre cuatro píxeles. El caso peor de verdad es el tile que
/// más tiempo tarda.
static mut CPP_PEOR_CENT: [u32; FRAMES] = [0; FRAMES];
/// Ciclos por píxel del frame entero, en centésimas.
///
/// **El divisor son píxeles CUBIERTOS, no escritos.** Los noventa y seis mil de §2.1 son
/// 38 400 × 2,5, y ese 2,5 es el sobredibujado, o sea cubiertos entre escritos. Dividir por
/// escritos daría un número que empeora cuando la escena mejora.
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

    // La frecuencia se MIDE, no se supone. Ver `mide_frecuencia_mhz`.
    let mhz = mide_frecuencia_mhz();
    con.kv("frecuencia medida (MHz)", mhz);
    if !(230..=250).contains(&mhz) {
        con.linea("FALLO: el reloj no esta a 240 MHz. La medicion no vale; ver 7.2.");
        con.linea("=== fin ===");
        loop {
            core::hint::spin_loop();
        }
    }

    let escena = Escena::muro("muro_denso", 4, 3, 3);
    con.kv("objetos en la escena", escena.objetos() as u32);
    con.kv(
        "memoria del renderizador (B)",
        size_of::<SoftwareRenderer>() as u32,
    );

    con.linea("midiendo...");

    // **Las dos variantes en la misma ejecución, y no en dos flasheos.**
    //
    // Comparar dos arranques distintos mete por medio el estado térmico, el estado de la caché de
    // flash y cualquier diferencia de enlazado. Midiendo las dos aquí, con el mismo binario y
    // seguidas, lo único que cambia entre las dos filas es la bandera.
    //
    // El orden es el bueno primero: si el segundo se beneficiara de que el primero ha calentado
    // algo, sería early-Z el que saliera favorecido, y es el que se está intentando justificar.
    let sin = mide(
        render,
        &escena,
        false,
        (
            ciclos_frame,
            ciclos_geom,
            ciclos_raster,
            cpp_peor,
            cpp_frame,
        ),
    );
    let con_ez = mide(
        render,
        &escena,
        true,
        (
            ciclos_frame,
            ciclos_geom,
            ciclos_raster,
            cpp_peor,
            cpp_frame,
        ),
    );

    con.linea("");
    con.linea("-- trabajo (tiene que coincidir con el del anfitrión) --");
    con.kv("triangulos", sin.trabajo.tris);
    con.kv("px cubiertos", sin.trabajo.cubiertos);
    con.kv("px escritos", sin.trabajo.escritos);
    con.linea("");
    con.linea("-- con early-Z: los ESCRITOS tienen que ser los mismos --");
    con.kv("px cubiertos", con_ez.trabajo.cubiertos);
    con.kv("px escritos", con_ez.trabajo.escritos);

    informe(&mut con, "SIN early-Z", &sin, escena.nombre);
    informe(&mut con, "CON early-Z", &con_ez, escena.nombre);

    con.linea("");
    con.linea("-- comparacion --");
    con.dos(
        "checksum sin / con (tienen que ser IGUALES)",
        sin.checksum,
        con_ez.checksum,
    );
    if sin.checksum != con_ez.checksum {
        con.linea("FALLO: early-Z ha cambiado la imagen. El numero de arriba no vale.");
    }

    con.linea("");
    con.linea("AVISOS — leer antes de creerse el numero:");
    con.linea(
        " - El segundo nucleo esta PARADO. Con los dos, la contencion de cache empeora esto.",
    );
    con.linea("   Es un piso sin contencion, no una prediccion de ADR-017.");
    con.linea(" - La escena NO tiene texturas. El presupuesto de 10-25 ciclos/px de 2.1 esta");
    con.linea("   escrito para Z-test MAS textura perspectiva-correcta: falta el coste dominante.");
    con.linea(" - sram_pico es solo el tamano estatico del renderizador. Falta la marca de agua");
    con.linea("   de la pila, que nadie ha medido todavia.");
    con.linea(" - Umbral: 2.2 y 7.4 implican 40 ciclos/px. 2.1 dice 100. El estricto es 40.");
    con.linea(" - early-Z quita PIXELES, no abarata el bucle. Los ciclos por pixel se dividen");
    con.linea("   entre los cubiertos, asi que pueden no moverse mientras el FRAME si baja.");
    con.linea("   Aqui el criterio es el frame.");
    con.linea("=== fin ===");

    loop {
        core::hint::spin_loop();
    }
}

/// Lo que sale de una tanda de medición.
#[derive(Clone, Copy, Default)]
struct Resumen {
    cpp_frame_med: u32,
    cpp_frame_p99: u32,
    cpp_peor_med: u32,
    cpp_peor_p99: u32,
    frame_med: u32,
    frame_p99: u32,
    geom_med: u32,
    geom_p99: u32,
    raster_med: u32,
    raster_p99: u32,
    trabajo: TrabajoDelFrame,
    checksum: u32,
}

/// Las muestras, prestadas entre las dos tandas.
///
/// Van juntas en una tupla para que la firma de [`mide`] no sean siete parámetros del mismo tipo,
/// que es la clase de firma en la que un día se cruzan dos.
type Muestras<'a> = (
    &'a mut [u32; FRAMES],
    &'a mut [u32; FRAMES],
    &'a mut [u32; FRAMES],
    &'a mut [u32; FRAMES],
    &'a mut [u32; FRAMES],
);

/// Una tanda completa: calentamiento, medición y percentiles.
fn mide(
    render: &mut SoftwareRenderer,
    escena: &Escena,
    early_z: bool,
    muestras: Muestras<'_>,
) -> Resumen {
    let (ciclos_frame, ciclos_geom, ciclos_raster, cpp_peor, cpp_frame) = muestras;

    render.set_early_z(early_z);

    // Calentamiento **por tanda**, no una vez al principio: la segunda tanda entra por un camino
    // de código distinto —el del rechazo temprano— y sus primeras pasadas pagan sus propios
    // fallos de caché de instrucciones.
    for n in 0..DESCARTADOS {
        let _ = escena.frame(render, n);
    }

    let mut trabajo = TrabajoDelFrame::default();
    // Se lee al final. Su único cometido es impedir que el compilador borre el rasterizado
    // entero por inobservable; ver `checksum_tile`.
    let mut checksum = 0_u32;

    for i in 0..FRAMES {
        let n = DESCARTADOS + i;

        // Las barreras son de COMPILADOR, no de CPU. `ccount()` está marcado
        // `options(nomem, nostack)`, que le dice a LLVM que no toca memoria — y con eso puede
        // mover cargas y escrituras al otro lado del punto de medida. Sin esto, lo que se
        // cronometra no es necesariamente lo que hay escrito entre las dos lecturas.
        compiler_fence(Ordering::SeqCst);
        let t_frame = profiler::ccount();
        compiler_fence(Ordering::SeqCst);

        let t_geom = profiler::ccount();
        compiler_fence(Ordering::SeqCst);
        escena.geometria(render, n);
        compiler_fence(Ordering::SeqCst);
        ciclos_geom[i] = profiler::cycles_since(t_geom);

        // El rasterizado se mide tile a tile: es la única forma de sacar el peor caso, que es
        // lo que decide si el frame llega a tiempo (§3.4).
        let t_raster = profiler::ccount();
        compiler_fence(Ordering::SeqCst);

        let mut peor_ciclos = 0_u32;
        let mut peor_cubiertos = 0_u32;

        for tile in 0..TILE_COUNT {
            let t_tile = profiler::ccount();
            compiler_fence(Ordering::SeqCst);
            let cuentas = render.render_tile_contado(tile);
            compiler_fence(Ordering::SeqCst);
            let c = profiler::cycles_since(t_tile);

            // El peor tile es el que MÁS TARDA. Ver la nota de CPP_PEOR_CENT: rankear por la
            // razón elegiría un tile vacío, donde el coste fijo del clear no tiene entre qué
            // repartirse.
            if c > peor_ciclos {
                peor_ciclos = c;
                peor_cubiertos = cuentas.covered as u32;
            }
        }

        compiler_fence(Ordering::SeqCst);
        ciclos_raster[i] = profiler::cycles_since(t_raster);
        ciclos_frame[i] = profiler::cycles_since(t_frame);

        // Fuera de la ventana medida, a propósito: cuesta unos miles de ciclos por tile.
        checksum ^= render.checksum_tile();

        cpp_peor[i] = peor_ciclos
            .saturating_mul(100)
            .checked_div(peor_cubiertos)
            .unwrap_or(0);

        let s = render.stats();
        cpp_frame[i] = ciclos_raster[i]
            .saturating_mul(100)
            .checked_div(s.pixels_covered as u32)
            .unwrap_or(0);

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

    Resumen {
        cpp_frame_med: mediana(cpp_frame),
        cpp_frame_p99: p99(cpp_frame),
        cpp_peor_med: mediana(cpp_peor),
        cpp_peor_p99: p99(cpp_peor),
        frame_med: mediana(ciclos_frame),
        frame_p99: p99(ciclos_frame),
        geom_med: mediana(ciclos_geom),
        geom_p99: p99(ciclos_geom),
        raster_med: mediana(ciclos_raster),
        raster_p99: p99(ciclos_raster),
        trabajo,
        checksum,
    }
}

/// Imprime una tanda con su fila de histórico.
fn informe(con: &mut Consola, titulo: &str, r: &Resumen, escena: &str) {
    con.linea("");
    con.linea(titulo);
    con.linea("-- ciclos --");
    con.dos("frame completo   mediana / p99", r.frame_med, r.frame_p99);
    con.dos("geometria        mediana / p99", r.geom_med, r.geom_p99);
    con.dos("rasterizado      mediana / p99", r.raster_med, r.raster_p99);

    con.linea("-- ciclos por pixel (centesimas) --");
    con.dos("frame  mediana / p99", r.cpp_frame_med, r.cpp_frame_p99);
    con.dos("PEOR TILE  mediana / p99", r.cpp_peor_med, r.cpp_peor_p99);

    con.linea("fila para benches/history.csv (pon tu commit y la fecha delante):");
    con.fila(
        escena,
        r.cpp_peor_med,
        r.cpp_peor_p99,
        r.frame_med,
        r.frame_p99,
        size_of::<SoftwareRenderer>() as u32,
    );
}

/// Mide la frecuencia real de la CPU contrastando CCOUNT con el temporizador del sistema.
///
/// # Por qué no basta con configurarla
///
/// Olvidar `.with_cpu_clock(CpuClock::max())` deja el chip a 80 MHz, y eso **mejora** el número
/// de ciclos por píxel de todo lo que toque flash o PSRAM: esos buses no bajan con el reloj de
/// la CPU, así que un fallo de caché cuesta menos ciclos aunque tarde lo mismo. Es un fallo
/// silencioso y que además favorece al resultado, o sea el peor tipo posible en un bench.
///
/// `Instant` sale del temporizador del sistema, que cuelga del cristal y no del PLL de la CPU,
/// así que las dos referencias son independientes de verdad.
fn mide_frecuencia_mhz() -> u32 {
    let t0 = Instant::now();
    let c0 = profiler::ccount();

    // Cincuenta milisegundos: bastante para que el error de cuantización del temporizador sea
    // despreciable y poco para no alargar el arranque.
    while t0.elapsed() < Duration::from_millis(50) {
        core::hint::spin_loop();
    }

    let ciclos = profiler::cycles_since(c0);
    let micros = t0.elapsed().as_micros();

    if micros == 0 {
        return 0;
    }
    (u64::from(ciclos) / micros) as u32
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
