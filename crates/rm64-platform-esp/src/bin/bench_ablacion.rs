//! Qué bloque del rasterizado se lleva los ciclos, cortándolo por trozos.
//!
//! # Por qué hace falta esto y no bastaba el barrido
//!
//! `bench_tris` midió el coste marginal por pareja triángulo-tile con la cobertura constante y
//! ninguna fila recortada, y salió **decreciente**: 3 872, 2 847, 2 302 ciclos. Si el modelo
//! «preparación fija por triángulo más trabajo por píxel» fuera cierto, los tres serían el mismo
//! número. No lo son.
//!
//! O sea que el rasterizado no tiene *un* coste por triángulo: tiene bloques de naturaleza
//! distinta, unos que escalan con el tamaño del triángulo y otros que no. Y las dos perillas del
//! barrido —cuántos triángulos y de qué tamaño— cambian a la vez al subdividir, así que ninguna
//! resta entre rejillas puede separarlos.
//!
//! # Cómo se separan
//!
//! Cortando. Cada variante de [`corte`] ejecuta el rasterizado **hasta un punto** y vuelve, así
//! que la diferencia entre dos cortes consecutivos es exactamente el bloque que hay entre ellos.
//! Sin modelo, sin despejar, sin suponer linealidad.
//!
//! Los cortes son genéricos constantes: cada uno se monomorfiza aparte y `TODO` compila al mismo
//! código de siempre, así que medir no cambia lo medido.
//!
//! # Lo que este bench NO puede decir
//!
//! Por qué un bloque cuesta lo que cuesta. Si la división `1/area` sale cara, esto dirá que el
//! tramo que la contiene es caro; distinguir la división de las tres evaluaciones de arista que
//! van al lado pide otro corte más fino. Se añade cuando el dato lo pida, no antes.
//!
//! ```text
//! cd crates/rm64-platform-esp && cargo run --release --bin bench_ablacion
//! ```

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::fmt::Write as _;
use core::panic::PanicInfo;

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::uart::{Config as UartConfig, Uart};

use rm64_platform_esp::profiler;
use rm64_render::raster::corte;
use rm64_render::rejilla::Rejilla;
use rm64_render::SoftwareRenderer;

esp_bootloader_esp_idf::esp_app_desc!();

/// El renderizador, en estático: no cabe en la pila.
static mut RENDER: SoftwareRenderer = rm64_render::RENDERIZADOR_INICIAL;

/// Repeticiones por variante, de las que se descartan las primeras y se toma la mediana.
const REPETICIONES: usize = 15;
/// Cuántas se tiran por delante, para medir en caliente.
const DESCARTES: usize = 5;

/// La rejilla sobre la que se corta.
///
/// Veintidós divisiones son 968 triángulos: **triángulos pequeños**, del orden de los del juego,
/// que es donde el coste por triángulo se nota. Con la rejilla gruesa el reparto saldría distinto
/// y no serviría para decidir nada sobre la escena real.
const DIVISIONES: usize = 22;

/// Mediana de un array pequeño, ordenándolo por inserción.
fn mediana(v: &mut [u32]) -> u32 {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && v[j - 1] > v[j] {
            v.swap(j - 1, j);
            j -= 1;
        }
    }
    v[v.len() / 2]
}

/// Rasteriza los doce tiles con el corte pedido y devuelve la mediana de ciclos.
///
/// La geometría se hace **una vez y fuera del cronómetro**: los triángulos ya clasificados son los
/// mismos para todas las variantes, que es lo que hace comparables las filas.
fn mide<const CORTE: u8>(render: &mut SoftwareRenderer) -> u32 {
    let mut ciclos = [0_u32; REPETICIONES];
    for c in &mut ciclos {
        let t = profiler::ccount();
        for tile in 0..rm64_render::geometry::TILE_COUNT {
            let _ = render.render_tile_corte::<CORTE>(tile);
        }
        *c = profiler::cycles_since(t);
    }
    mediana(&mut ciclos[DESCARTES..])
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida");

    let _ = writeln!(uart, "\r\n=== RM64 — ablacion del rasterizado ===");

    // SAFETY: binario de un solo núcleo que no arranca el de aplicación.
    let render: &'static mut SoftwareRenderer = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
    render.set_backface_culling(true);
    render.set_early_z(true);

    let rej = Rejilla::nueva("rejilla", DIVISIONES);
    rej.geometria(render);

    // **Una pasada completa ANTES de leer las cuentas.**
    //
    // `stats()` acumula durante el rasterizado, así que leerlo justo después de la geometría
    // devuelve cero píxeles cubiertos — y la primera medición imprimió exactamente eso, con la
    // columna «por pixel cubierto» convertida en basura. La geometría no se repite: los triángulos
    // ya clasificados siguen siendo los mismos.
    for tile in 0..rm64_render::geometry::TILE_COUNT {
        let _ = render.render_tile_corte::<{ corte::TODO }>(tile);
    }

    let s = render.stats();
    let pares = render.pares_triangulo_tile() as u32;
    let _ = writeln!(
        uart,
        "rejilla de {DIVISIONES}: {} triangulos, {pares} parejas triangulo-tile, {} px cubiertos",
        s.triangles, s.pixels_covered
    );
    if s.dropped > 0 || s.bins_desbordados > 0 {
        let _ = writeln!(
            uart,
            "AVISO: medicion invalida — {} triangulos y {} parejas descartados por tope",
            s.dropped, s.bins_desbordados
        );
    }

    // El orden importa poco porque cada variante se mide en caliente, pero se hace de menos a más
    // para que un fallo se vea antes en el corte más simple.
    let entrada = mide::<{ corte::ENTRADA }>(render);
    let area = mide::<{ corte::AREA }>(render);
    let caja = mide::<{ corte::CAJA }>(render);
    let early = mide::<{ corte::EARLY_Z }>(render);
    let setup = mide::<{ corte::SETUP }>(render);
    let sin_suelo = mide::<{ corte::LINEAS_SIN_SUELO }>(render);
    let lineas = mide::<{ corte::LINEAS }>(render);
    let todo = mide::<{ corte::TODO }>(render);

    // Sin nadie que lea el búfer, LLVM puede borrar las escrituras del bucle de píxel y la
    // variante TODO mediría lo mismo que SETUP.
    let suma = render.checksum_tile();

    let _ = writeln!(
        uart,
        "\r\n{:<26} {:>12} {:>12} {:>10}",
        "hasta donde llega", "ciclos", "d ciclos", "d c/par"
    );

    let filas = [
        ("entrada (coords del tile)", entrada, 0_u32),
        ("+ area y giro", area, area.saturating_sub(entrada)),
        ("+ caja envolvente", caja, caja.saturating_sub(area)),
        ("+ early-Z", early, early.saturating_sub(caja)),
        ("+ aristas y 1/area", setup, setup.saturating_sub(early)),
        (
            "+ recorte, suelo BARATO",
            sin_suelo,
            sin_suelo.saturating_sub(setup),
        ),
        ("+ suelo exacto", lineas, lineas.saturating_sub(sin_suelo)),
        ("+ pintar pixeles (TODO)", todo, todo.saturating_sub(lineas)),
    ];

    for (nombre, ciclos, delta) in filas {
        let _ = writeln!(
            uart,
            "{nombre:<26} {ciclos:>12} {delta:>12} {:>10}",
            delta.checked_div(pares.max(1)).unwrap_or(0)
        );
    }

    let _ = writeln!(
        uart,
        "\r\ntotal por pareja: {} c | por pixel cubierto: {} c | (suma {suma:#x})",
        todo.checked_div(pares.max(1)).unwrap_or(0),
        todo.checked_div(s.pixels_covered.max(1) as u32)
            .unwrap_or(0)
    );

    // **Lo que queda por debajo del primer corte.** Los doce `clear_color` y `clear_depth` no
    // dependen de ningún triángulo y no los toca ninguna variante, así que viven enteros dentro de
    // `entrada`. Es el suelo del rasterizado y conviene tenerlo escrito.
    let _ = writeln!(
        uart,
        "nota: la fila 'entrada' incluye los 12 clear de color y profundidad, que son fijos"
    );

    let _ = writeln!(uart, "\r\n=== fin ===");
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
