//! Dónde se van los ciclos del rasterizador cuando los triángulos son pequeños.
//!
//! # La pregunta
//!
//! El juego en la placa va a 12 FPS con 1 722 triángulos sobre 16 483 píxeles cubiertos: unos
//! **559 ciclos por píxel cubierto**. El bench histórico va a 102,53 con 72 triángulos sobre
//! 53 150 píxeles. Mismo código, cinco veces y media de diferencia.
//!
//! La sospecha es que el rasterizador tiene un coste fijo por triángulo que la escena del bench
//! reparte entre setecientos píxeles y la del juego entre diez. Pero eso es una hipótesis
//! despejada de dos puntos, y este proyecto lleva tres hipótesis refutadas seguidas.
//!
//! # El experimento
//!
//! [`Rejilla`] cubre **siempre el mismo rectángulo de pantalla** y solo cambia en cuántos
//! cuadrados lo parten. Subir las divisiones multiplica los triángulos y deja los píxeles
//! cubiertos casi iguales, así que:
//!
//! ```text
//! coste por pareja triángulo-tile = Δciclos de rasterizado / Δparejas
//! ```
//!
//! Es una resta entre dos filas medidas. No hay modelo que suponer ni sistema que despejar, que es
//! justamente lo que salió mal la última vez.
//!
//! Se mide también la geometría, porque en el juego cuesta 26 de los 80 ms y nadie ha separado
//! todavía cuánto de eso es por triángulo.
//!
//! ```text
//! cd crates/rm64-platform-esp && cargo run --release --bin bench_tris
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
use rm64_render::rejilla::Rejilla;
use rm64_render::SoftwareRenderer;

esp_bootloader_esp_idf::esp_app_desc!();

/// El renderizador, en estático: no cabe en la pila.
static mut RENDER: SoftwareRenderer = rm64_render::RENDERIZADOR_INICIAL;

/// Repeticiones por rejilla.
///
/// La escena es fija, así que no hay varianza de contenido; lo que varía es el estado de la caché
/// de flash y de datos. Se descartan las primeras y se toma la **mediana** del resto, igual que
/// PERFORMANCE_GUIDE §7.2 pide para el bench histórico.
const REPETICIONES: usize = 15;

/// Cuántas se tiran por delante, para medir en caliente.
const DESCARTES: usize = 5;

/// Las rejillas del barrido.
///
/// De 4 a 28 divisiones: de 32 a 1 568 triángulos sobre la misma superficie, con los 1 722 del
/// juego justo al lado para no tener que extrapolar lejos.
///
/// # El tope de arriba lo pone `MAX_VISIBLE_TRIS`, no el gusto
///
/// La primera versión llegaba a 32 divisiones, que son 2 048 triángulos contra los 1 800 que
/// caben: la fila salía con el array lleno, 248 triángulos descartados y la cobertura caída, y el
/// bench la imprimía como si fuera buena. Con 28 el máximo son 1 568 y sobra sitio.
const DIVISIONES: [usize; 5] = [4, 8, 16, 22, 28];

/// El tile que se usa para el checksum: el del centro de la rejilla en 3x4.
const TILE_CENTRAL: usize = 4;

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

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida");

    let _ = writeln!(
        uart,
        "\r\n=== RM64 — coste por triangulo del rasterizador ==="
    );
    let _ = writeln!(
        uart,
        "240 MHz | {REPETICIONES} repeticiones por fila, {DESCARTES} descartadas, mediana"
    );
    let _ = writeln!(
        uart,
        "\r\n{:>4} {:>6} {:>7} {:>8} {:>10} {:>10} {:>9} {:>9}",
        "div", "tris", "pares", "px cubie", "geom c", "raster c", "c/par", "c/pxcub"
    );

    // SAFETY: binario de un solo núcleo que no arranca el de aplicación. La referencia se forma
    // una vez, aquí, y no escapa.
    let render: &'static mut SoftwareRenderer = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
    render.set_backface_culling(true);
    render.set_early_z(true);

    // Se guardan para las restas de después.
    let mut tab_pares = [0_u32; DIVISIONES.len()];
    let mut tab_raster = [0_u32; DIVISIONES.len()];
    let mut tab_geom = [0_u32; DIVISIONES.len()];
    let mut tab_tris = [0_u32; DIVISIONES.len()];

    for (fila, &div) in DIVISIONES.iter().enumerate() {
        let rej = Rejilla::nueva("rejilla", div);

        let mut geom = [0_u32; REPETICIONES];
        let mut raster = [0_u32; REPETICIONES];

        for i in 0..REPETICIONES {
            let t0 = profiler::ccount();
            rej.geometria(render);
            geom[i] = profiler::cycles_since(t0);

            let t1 = profiler::ccount();
            Rejilla::rasterizado(render);
            raster[i] = profiler::cycles_since(t1);
        }

        // **El checksum se lee fuera de la ventana medida**, pero se lee: sin nadie que mire el
        // búfer, LLVM puede borrar las escrituras por inobservables y el bench mediría un bucle
        // vacío.
        //
        // Se rasteriza el tile CENTRAL a propósito. `end_frame` deja en el búfer el último, el
        // once, y con pocas divisiones ese cae fuera de la rejilla: la primera medición dio
        // `suma 0x0` en dos filas, o sea que justo donde el checksum tenía que probar algo no
        // probaba nada. El cuatro está en el centro y siempre tiene geometría encima.
        let _ = render.render_tile(TILE_CENTRAL);
        let suma = render.checksum_tile();

        let s = render.stats();
        let pares = render.pares_triangulo_tile() as u32;
        let g = mediana(&mut geom[DESCARTES..]);
        let r = mediana(&mut raster[DESCARTES..]);

        tab_pares[fila] = pares;
        tab_raster[fila] = r;
        tab_geom[fila] = g;
        tab_tris[fila] = s.triangles as u32;

        let _ = writeln!(
            uart,
            "{div:>4} {:>6} {pares:>7} {:>8} {g:>10} {r:>10} {:>9} {:>9}  (suma {suma:#x})",
            s.triangles,
            s.pixels_covered,
            r.checked_div(pares.max(1)).unwrap_or(0),
            r.checked_div(s.pixels_covered.max(1) as u32).unwrap_or(0),
        );

        // **Una fila con el array lleno no mide lo que dice medir, y hay que decirlo en la fila.**
        //
        // Con el tope alcanzado se pierden triángulos, la cobertura baja y la pendiente sale
        // hundida — que es exactamente lo que pasó con 32 divisiones sin que nada avisara. El
        // barrido ya no llega ahí, pero el aviso se queda: el tope puede bajar mañana.
        if s.dropped > 0 || s.bins_desbordados > 0 {
            let _ = writeln!(
                uart,
                "     AVISO: fila invalida — {} triangulos y {} parejas descartados por tope",
                s.dropped, s.bins_desbordados
            );
        }
    }

    // **La pendiente, que es la respuesta.**
    //
    // Entre dos filas los píxeles cubiertos son casi los mismos, así que lo que cambia el
    // rasterizado es el número de parejas. La diferencia dividida por la diferencia es el coste
    // marginal de una pareja: el coste fijo por triángulo y por tile, aislado.
    let _ = writeln!(uart, "\r\n--- coste marginal entre filas consecutivas ---");
    let _ = writeln!(
        uart,
        "{:>12} {:>10} {:>12} {:>12}",
        "filas", "d pares", "d raster c", "c por par"
    );
    for i in 1..DIVISIONES.len() {
        let dp = tab_pares[i].saturating_sub(tab_pares[i - 1]);
        let dr = tab_raster[i].saturating_sub(tab_raster[i - 1]);
        let dg = tab_geom[i].saturating_sub(tab_geom[i - 1]);
        let dt = tab_tris[i].saturating_sub(tab_tris[i - 1]);
        let _ = writeln!(
            uart,
            "{:>5}->{:<5} {dp:>10} {dr:>12} {:>12}",
            DIVISIONES[i - 1],
            DIVISIONES[i],
            dr.checked_div(dp.max(1)).unwrap_or(0),
        );
        let _ = writeln!(
            uart,
            "             d tris {dt:>5} | d geom {dg:>10} c | geometria por triangulo: {} c",
            dg.checked_div(dt.max(1)).unwrap_or(0)
        );
    }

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
