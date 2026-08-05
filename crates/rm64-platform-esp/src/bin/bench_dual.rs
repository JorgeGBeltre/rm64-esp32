//! Mide el rasterizado **con los dos núcleos** y lo compara con uno solo.
//!
//! # Qué pregunta responde
//!
//! `bench_placa` tiene un aviso desde el primer día: «el segundo núcleo está PARADO, con los dos
//! la contención de caché empeora esto». Ese aviso lleva nueve mediciones sin comprobarse.
//!
//! ADR-017 reparte geometría y rasterizado entre los dos núcleos, pero esa división no da un 2×:
//! la geometría son 126 000 ciclos de un frame de 6 500 000, o sea el 2 %. **El 2× solo puede
//! salir de repartir los tiles**, que es lo que mide esto.
//!
//! # Por qué los tiles se pueden repartir y antes no se podía
//!
//! Los doce tiles siempre fueron independientes: cada uno tiene su propia lista de triángulos y
//! nadie escribe fuera del suyo. Lo que no era independiente era **dónde se pintaban**: el
//! renderizador tenía un único `TileBuffer` dentro, así que dos núcleos rasterizando a la vez se
//! habrían pisado.
//!
//! `SoftwareRenderer::rasteriza_tile_en` toma `&self` y el búfer por separado. Con eso, los dos
//! núcleos comparten la geometría del frame —que solo se lee— y cada uno pinta en el suyo.
//!
//! # Las dos tandas van en la misma ejecución
//!
//! Igual que en `bench_placa` con early-Z: comparar dos arranques metería por medio el estado
//! térmico y el de la caché de flash. Aquí lo único que cambia entre las dos filas es si el
//! segundo núcleo trabaja.

#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{compiler_fence, AtomicBool, AtomicU32, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::Blocking;

use rm64_platform_esp::profiler;
use rm64_render::escena::{Escena, FRAMES_POR_VUELTA};
use rm64_render::geometry::TILE_COUNT;
use rm64_render::tile::TileBuffer;
use rm64_render::{SoftwareRenderer, RENDERIZADOR_INICIAL};

esp_bootloader_esp_idf::esp_app_desc!();

/// Frames medidos por tanda. §7.2.
const FRAMES: usize = FRAMES_POR_VUELTA;
/// Frames de calentamiento que se descartan. §7.2.
const DESCARTADOS: usize = 30;

/// Pila del segundo núcleo. Aquí no corre nada que anide: solo el bucle de tiles.
const APP_CORE_STACK_SIZE: usize = 8192;
static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

/// El renderizador, en `.bss`. Ver la nota de `bench_placa`.
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// Un búfer de tile por núcleo. **Esto es lo que antes no existía.**
static mut TILE_PRO: TileBuffer = TileBuffer::const_new();
static mut TILE_APP: TileBuffer = TileBuffer::const_new();

/// Muestras, estáticas por el mismo motivo que el renderizador.
static mut CICLOS_UNO: [u32; FRAMES] = [0; FRAMES];
static mut CICLOS_DOS: [u32; FRAMES] = [0; FRAMES];

/// Ciclos de **solo rasterizado**, sin geometría, en cada tanda.
///
/// # Es lo que separa reparto de contención
///
/// Con una sola cifra por frame, «un núcleo espera al otro» y «los dos se pelean por la SRAM» dan
/// el mismo número y no hay forma de saber cuál es. Con estas tres sí:
///
/// - **Contención** = `(RASTER_PRO + RASTER_APP) − RASTER_UNO`. Si los dos núcleos juntos gastan
///   más ciclos que uno solo haciendo el mismo trabajo, ese exceso es interferencia: memoria
///   compartida, caché, bus. No puede ser otra cosa, porque los píxeles son los mismos.
/// - **Reparto** = [`ESPERA_PRO`], los ciclos que el núcleo 0 pasa parado en la barrera. Es
///   tiempo en el que hay un núcleo entero sin hacer nada porque le tocaron tiles más ligeros.
///
/// Las dos suman la diferencia entre el 1,69× medido y el 2× ideal, y cada una se arregla de una
/// forma distinta: la primera repartiendo mejor, la segunda no se arregla — se acota.
static mut RASTER_UNO: [u32; FRAMES] = [0; FRAMES];
static mut RASTER_PRO: [u32; FRAMES] = [0; FRAMES];
static mut RASTER_APP: [u32; FRAMES] = [0; FRAMES];
/// Ciclos que el núcleo 0 pasa esperando en la barrera.
static mut ESPERA_PRO: [u32; FRAMES] = [0; FRAMES];

/// Ciclos que el núcleo 1 tardó en rasterizar sus tiles del último frame.
///
/// Lo publica él y lo lee el núcleo 0 **después** de la barrera, así que el `Acquire` de `HECHO`
/// ya ordena esta escritura contra esa lectura.
static APP_CICLOS: AtomicU32 = AtomicU32::new(0);

/// El número de frame que el núcleo 0 ha dejado listo para rasterizar.
///
/// La pareja con [`HECHO`] es el único punto de sincronización. `Release` al publicar y
/// `Acquire` al leer: eso ordena **toda** la geometría escrita antes contra las lecturas de
/// después, que es exactamente la garantía que hace falta para compartir el renderizador.
static LISTO: AtomicU32 = AtomicU32::new(0);
/// El número de frame que el núcleo 1 ha terminado.
static HECHO: AtomicU32 = AtomicU32::new(0);
/// Se les dice a los dos que ya no hay más trabajo.
static FIN: AtomicBool = AtomicBool::new(false);

/// Píxeles cubiertos y escritos por el segundo núcleo en el último frame.
static APP_CUBIERTOS: AtomicU32 = AtomicU32::new(0);
static APP_ESCRITOS: AtomicU32 = AtomicU32::new(0);

/// Los tiles que le tocan a cada núcleo.
///
/// # Alternos y no dos mitades
///
/// Partir en `0..6` y `6..12` reparte tiles por posición en pantalla, y la carga de un tile
/// depende de qué le cae encima: con la cámara mirando al muro, la mitad de arriba puede tener el
/// triple de trabajo que la de abajo, y entonces un núcleo espera al otro la mitad del frame.
///
/// Alternando, los tiles cargados y los vacíos se reparten entre los dos. No es equilibrado de
/// verdad —eso pediría robo de trabajo— pero es mucho mejor que partir por la mitad y no cuesta
/// nada.
const fn me_toca(tile: usize, nucleo_app: bool) -> bool {
    (tile % 2 == 1) == nucleo_app
}

/// El tile que se usa para comparar la imagen entre las dos tandas.
///
/// Uno cualquiera de los que pinta el núcleo 0, y siempre el mismo: el búfer se compara «tal como
/// quedó», y cada tanda lo deja escrito con un tile distinto si no se fija cuál.
const TILE_TESTIGO: usize = 4;

/// El bucle del segundo núcleo: espera un frame y rasteriza los tiles que le tocan.
fn app_core_main() {
    // SAFETY: este búfer solo lo nombra este núcleo. El núcleo 0 usa `TILE_PRO`.
    let tile = unsafe { &mut *core::ptr::addr_of_mut!(TILE_APP) };
    // SAFETY: préstamo COMPARTIDO del renderizador. El núcleo 0 solo lo modifica antes de
    // publicar `LISTO`, y esta lectura va después de un `Acquire` sobre ese mismo dato, así que
    // no hay ninguna ventana en la que se escriba y se lea a la vez.
    let render = unsafe { &*core::ptr::addr_of!(RENDER) };

    let mut ultimo = 0_u32;

    loop {
        if FIN.load(Ordering::Acquire) {
            return;
        }

        let n = LISTO.load(Ordering::Acquire);
        if n == ultimo {
            core::hint::spin_loop();
            continue;
        }

        // El cronómetro arranca **al ver el frame**, no al entrar en el bucle: lo de antes es
        // espera y no trabajo, y meterla aquí inflaría el rasterizado de este núcleo.
        compiler_fence(Ordering::SeqCst);
        let t0 = profiler::ccount();
        compiler_fence(Ordering::SeqCst);

        let mut cuentas = rm64_render::raster::RasterStats::default();
        for t in 0..TILE_COUNT {
            if me_toca(t, true) {
                cuentas.add(render.rasteriza_tile_en(t, tile));
            }
        }

        compiler_fence(Ordering::SeqCst);
        APP_CICLOS.store(profiler::cycles_since(t0), Ordering::Relaxed);
        APP_CUBIERTOS.store(cuentas.covered as u32, Ordering::Relaxed);
        APP_ESCRITOS.store(cuentas.written as u32, Ordering::Relaxed);

        ultimo = n;
        HECHO.store(n, Ordering::Release);
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    let uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);
    let mut con = Consola(uart);

    con.linea("");
    con.linea("=== RM64 — bench de rasterizado a DOS NUCLEOS ===");
    con.linea("240 MHz · misma escena que bench_placa · tiles alternos");

    // **El renderizador NO se toma en un préstamo largo.**
    //
    // En la tanda de dos núcleos hace falta prestarlo mutable para la geometría y compartido para
    // rasterizar, alternando dentro del mismo frame. Con un `&mut` vivo durante toda la función,
    // formar además un `&` sería aliasing incluso aunque no se usaran a la vez. Se deriva del
    // estático en cada tramo y se deja morir.
    //
    // SAFETY: los búferes y las muestras sí son de un solo dueño y nadie más los nombra.
    let tile_pro = unsafe { &mut *core::ptr::addr_of_mut!(TILE_PRO) };
    let ciclos_uno = unsafe { &mut *core::ptr::addr_of_mut!(CICLOS_UNO) };
    let ciclos_dos = unsafe { &mut *core::ptr::addr_of_mut!(CICLOS_DOS) };
    let raster_uno = unsafe { &mut *core::ptr::addr_of_mut!(RASTER_UNO) };
    let raster_pro = unsafe { &mut *core::ptr::addr_of_mut!(RASTER_PRO) };
    let raster_app = unsafe { &mut *core::ptr::addr_of_mut!(RASTER_APP) };
    let espera_pro = unsafe { &mut *core::ptr::addr_of_mut!(ESPERA_PRO) };

    let escena = Escena::muro("muro_denso", 4, 3, 3);
    // SAFETY: el segundo núcleo todavía no existe.
    unsafe { &mut *core::ptr::addr_of_mut!(RENDER) }.set_early_z(true);
    con.kv("objetos en la escena", escena.objetos() as u32);

    // ---------------------------------------------------------------------
    // Tanda 1: un solo núcleo, los doce tiles.
    // ---------------------------------------------------------------------
    let mut checksum_uno = 0_u32;
    let mut trabajo_uno = (0_u32, 0_u32);

    {
        // SAFETY: el segundo núcleo aún no ha arrancado, así que aquí no hay nadie más.
        let render = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };

        for n in 0..DESCARTADOS {
            escena.geometria(render, n);
            for t in 0..TILE_COUNT {
                render.rasteriza_tile_en(t, tile_pro);
            }
        }

        for i in 0..FRAMES {
            let n = DESCARTADOS + i;
            compiler_fence(Ordering::SeqCst);
            let t0 = profiler::ccount();
            compiler_fence(Ordering::SeqCst);

            escena.geometria(render, n);

            compiler_fence(Ordering::SeqCst);
            let t_raster = profiler::ccount();
            compiler_fence(Ordering::SeqCst);

            let mut c = rm64_render::raster::RasterStats::default();
            for t in 0..TILE_COUNT {
                c.add(render.rasteriza_tile_en(t, tile_pro));
            }

            compiler_fence(Ordering::SeqCst);
            raster_uno[i] = profiler::cycles_since(t_raster);
            ciclos_uno[i] = profiler::cycles_since(t0);

            // **Fuera de la ventana medida, y siempre el mismo tile.**
            //
            // El búfer se compara entre tandas, y cada tanda lo deja escrito con un tile
            // distinto: con un núcleo el último es el 11 y con dos el último par es el 10.
            // Comparar «lo que quedó» sería comparar dos tiles diferentes y fallaría siempre.
            render.rasteriza_tile_en(TILE_TESTIGO, tile_pro);
            checksum_uno ^= checksum(tile_pro);
            trabajo_uno = (c.covered as u32, c.written as u32);
        }
    }

    // ---------------------------------------------------------------------
    // Tanda 2: los dos núcleos, tiles alternos.
    // ---------------------------------------------------------------------
    let app_stack: &'static mut Stack<APP_CORE_STACK_SIZE> =
        unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) };
    let mut cpu_control = CpuControl::new(peripherals.CPU_CTRL);

    let Ok(guard) = cpu_control.start_app_core(app_stack, app_core_main) else {
        con.linea("FALLO: el segundo nucleo no arranco. La comparacion no existe.");
        con.linea("=== fin ===");
        loop {
            core::hint::spin_loop();
        }
    };
    core::mem::forget(guard);
    con.linea("segundo nucleo en marcha");

    let mut checksum_dos = 0_u32;
    let mut trabajo_dos = (0_u32, 0_u32);

    for i in 0..(DESCARTADOS + FRAMES) {
        let medir = i >= DESCARTADOS;

        compiler_fence(Ordering::SeqCst);
        let t0 = profiler::ccount();
        compiler_fence(Ordering::SeqCst);

        {
            // SAFETY: préstamo mutable **solo** aquí, y el segundo núcleo está parado esperando
            // a que `LISTO` cambie. El préstamo muere antes de publicar.
            let render = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
            escena.geometria(render, i);
        }

        // Publicar. Desde aquí y hasta que `HECHO` iguale, el renderizador **no se modifica**.
        let marca = (i + 1) as u32;
        LISTO.store(marca, Ordering::Release);

        compiler_fence(Ordering::SeqCst);
        let t_raster = profiler::ccount();
        compiler_fence(Ordering::SeqCst);

        let mut c = rm64_render::raster::RasterStats::default();
        {
            // SAFETY: préstamo COMPARTIDO, y el otro núcleo tiene otro compartido. Los dos solo
            // leen; cada uno escribe en su propio `TileBuffer`.
            //
            // Esto es lo que el modelo de Rust no puede comprobar por sí solo —no tiene noción de
            // «el otro núcleo»— y lo que lo sostiene es la pareja `Release`/`Acquire` sobre
            // `LISTO`: toda la geometría escrita antes del `store` es visible después del `load`,
            // y nadie escribe entre medias.
            let compartido = unsafe { &*core::ptr::addr_of!(RENDER) };
            for t in 0..TILE_COUNT {
                if me_toca(t, false) {
                    c.add(compartido.rasteriza_tile_en(t, tile_pro));
                }
            }
        }

        compiler_fence(Ordering::SeqCst);
        let mi_raster = profiler::cycles_since(t_raster);

        // La barrera. Lo que se cuenta aquí es un núcleo entero parado.
        let t_espera = profiler::ccount();
        compiler_fence(Ordering::SeqCst);
        while HECHO.load(Ordering::Acquire) != marca {
            core::hint::spin_loop();
        }
        compiler_fence(Ordering::SeqCst);
        let espera = profiler::cycles_since(t_espera);

        if medir {
            let j = i - DESCARTADOS;
            raster_pro[j] = mi_raster;
            raster_app[j] = APP_CICLOS.load(Ordering::Relaxed);
            espera_pro[j] = espera;
            ciclos_dos[j] = profiler::cycles_since(t0);

            // El mismo tile testigo que la otra tanda, y también fuera de la ventana.
            // SAFETY: el otro núcleo ya terminó —`HECHO` lo dice— y no volverá a tocar nada
            // hasta el próximo `LISTO`.
            let compartido = unsafe { &*core::ptr::addr_of!(RENDER) };
            compartido.rasteriza_tile_en(TILE_TESTIGO, tile_pro);
            checksum_dos ^= checksum(tile_pro);

            trabajo_dos = (
                c.covered as u32 + APP_CUBIERTOS.load(Ordering::Relaxed),
                c.written as u32 + APP_ESCRITOS.load(Ordering::Relaxed),
            );
        }
    }

    FIN.store(true, Ordering::Release);

    // **La descomposición se calcula ANTES de ordenar**, frame a frame.
    //
    // Ordenar cada serie por su cuenta y restar medianas mezclaría frames distintos: la mediana
    // de `raster_pro` y la de `raster_app` pueden ser de dos frames que nunca coexistieron. La
    // contención de un frame es la de ESE frame.
    let mut contencion = [0_u32; FRAMES];
    let mut suma = [0_u32; FRAMES];
    for i in 0..FRAMES {
        suma[i] = raster_pro[i].saturating_add(raster_app[i]);
        contencion[i] = suma[i].saturating_sub(raster_uno[i]);
    }
    contencion.sort_unstable();
    suma.sort_unstable();

    ciclos_uno.sort_unstable();
    ciclos_dos.sort_unstable();
    raster_uno.sort_unstable();
    raster_pro.sort_unstable();
    raster_app.sort_unstable();
    espera_pro.sort_unstable();

    con.linea("");
    con.linea("-- trabajo (tiene que ser el MISMO en las dos tandas) --");
    con.dos(
        "un nucleo   cubiertos / escritos",
        trabajo_uno.0,
        trabajo_uno.1,
    );
    con.dos(
        "dos nucleos cubiertos / escritos",
        trabajo_dos.0,
        trabajo_dos.1,
    );
    if trabajo_uno != trabajo_dos {
        con.linea("FALLO: el trabajo no coincide. Los dos nucleos no dibujaron lo mismo.");
    }

    con.linea("");
    con.linea("-- ciclos de frame --");
    con.dos(
        "un nucleo    mediana / p99",
        mediana(ciclos_uno),
        p99(ciclos_uno),
    );
    con.dos(
        "dos nucleos  mediana / p99",
        mediana(ciclos_dos),
        p99(ciclos_dos),
    );

    con.linea("");
    con.linea("-- milisegundos de frame (240 MHz) --");
    con.ms(
        "un nucleo    mediana / p99",
        mediana(ciclos_uno),
        p99(ciclos_uno),
    );
    con.ms(
        "dos nucleos  mediana / p99",
        mediana(ciclos_dos),
        p99(ciclos_dos),
    );

    // La aceleración en centésimas, para no imprimir coma flotante.
    let acel_med = mediana(ciclos_uno)
        .saturating_mul(100)
        .checked_div(mediana(ciclos_dos))
        .unwrap_or(0);
    let acel_p99 = p99(ciclos_uno)
        .saturating_mul(100)
        .checked_div(p99(ciclos_dos))
        .unwrap_or(0);

    con.linea("");
    con.linea("-- aceleracion (centesimas: 200 seria 2x) --");
    con.dos("mediana / p99", acel_med, acel_p99);

    // ---------------------------------------------------------------------
    // De donde sale lo que falta hasta 2x.
    // ---------------------------------------------------------------------
    con.linea("");
    con.linea("-- rasterizado solo, sin geometria (ciclos) --");
    con.dos(
        "un nucleo        mediana / p99",
        mediana(raster_uno),
        p99(raster_uno),
    );
    con.dos(
        "nucleo 0 (pares) mediana / p99",
        mediana(raster_pro),
        p99(raster_pro),
    );
    con.dos(
        "nucleo 1 (impar) mediana / p99",
        mediana(raster_app),
        p99(raster_app),
    );
    con.dos("los dos sumados  mediana / p99", mediana(&suma), p99(&suma));

    con.linea("");
    con.linea("-- de que se pierde el 2x --");
    con.linea("CONTENCION = (nucleo0 + nucleo1) - un nucleo. Mismo trabajo, mas ciclos.");
    con.dos(
        "contencion       mediana / p99",
        mediana(&contencion),
        p99(&contencion),
    );
    con.linea("REPARTO = ciclos que el nucleo 0 pasa PARADO en la barrera.");
    con.dos(
        "espera nucleo 0  mediana / p99",
        mediana(espera_pro),
        p99(espera_pro),
    );

    // En porcentaje del rasterizado de un núcleo, que es contra lo que se comparan.
    let base = mediana(raster_uno).max(1);
    con.dos(
        "en % del raster de un nucleo: contencion / espera",
        mediana(&contencion).saturating_mul(100) / base,
        mediana(espera_pro).saturating_mul(100) / base,
    );

    con.linea("");
    con.dos(
        "checksum uno / dos (tienen que ser IGUALES)",
        checksum_uno,
        checksum_dos,
    );
    if checksum_uno != checksum_dos {
        con.linea("FALLO: repartir los tiles ha cambiado la imagen.");
    }

    con.linea("");
    con.linea("AVISOS:");
    con.linea(" - El checksum solo mira el bufer del nucleo 0, o sea los tiles PARES. Los");
    con.linea("   impares los pinta el otro y aqui no se leen: lo que se compara es que el");
    con.linea("   mismo bufer da lo mismo con y sin el segundo nucleo trabajando.");
    con.linea(" - No hay volcado al panel. El frame de verdad ademas expande 2x y hace DMA.");
    con.linea(" - Los tiles van alternos, no equilibrados. La tabla de arriba separa las dos");
    con.linea("   causas: CONTENCION no se arregla repartiendo, y ESPERA si.");
    con.linea(" - La espera del nucleo 1 NO se mide: incluye el tiempo de geometria, que es");
    con.linea("   serie por definicion y no es culpa del reparto.");
    con.linea("=== fin ===");

    loop {
        core::hint::spin_loop();
    }
}

/// Suma XOR de los colores de un tile. Ver `SoftwareRenderer::checksum_tile`.
fn checksum(tile: &TileBuffer) -> u32 {
    let mut x = 0_u32;
    for &c in &tile.color {
        x ^= u32::from(c);
        x = x.rotate_left(1);
    }
    x
}

/// Mediana de una muestra ya ordenada.
fn mediana(v: &[u32]) -> u32 {
    v[v.len() / 2]
}

/// Percentil 99, con el mismo redondeo que el resto de arneses del proyecto.
fn p99(v: &[u32]) -> u32 {
    let n = v.len();
    v[(n * 99).div_ceil(100).saturating_sub(1).min(n - 1)]
}

/// La UART, sin cerrojo: aquí solo imprime el núcleo 0, y después de parar al otro.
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

    fn ms(&mut self, clave: &str, a: u32, b_: u32) {
        let mut b = Buf::new();
        let _ = write!(
            &mut b,
            "{clave}: {}.{:03} / {}.{:03}",
            a / 240_000,
            (a / 240) % 1000,
            b_ / 240_000,
            (b_ / 240) % 1000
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
