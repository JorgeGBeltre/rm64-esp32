//! Binario ejecutable principal del juego en la placa ESP32-S3.
//!
//! Conforme a ADR-001, ADR-006, ADR-007, ADR-008, ADR-013, ADR-016 y ADR-017.
//! Arquitectura Dual-Core a 240 MHz con tubería SPSC lock-free y renderizado por software en SRAM.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{compiler_fence, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};

use rm64_platform_esp::input::poll_esp_input;
use rm64_platform_esp::profiler;
use rm64_platform_esp::DualCoreFrameQueue;
use rm64_render::{Renderer, SoftwareRenderer, RENDERIZADOR_INICIAL};

// Descriptor de aplicación de ESP-IDF.
esp_bootloader_esp_idf::esp_app_desc!();

/// Tamaño del stack estático para el Core 1 (8 KB).
const APP_CORE_STACK_SIZE: usize = 8192;

/// Pila estática para el Core 1 (AppCpu).
static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

/// Renderizador global en BSS.
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// Driver de pantalla ST7796S global.
static mut LCD_DRIVER: Option<rm64_platform_esp::display::St7796sDriver<'static>> = None;

/// Cola SPSC lock-free para intercambio de DrawList entre cores (ADR-017).
static FRAME_QUEUE: DualCoreFrameQueue = DualCoreFrameQueue::new();

/// Registro atómico de ciclos consumidos por el Core 1 (Raster/DMA).
static CORE1_RASTER_CYCLES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico de píxeles escritos por el Core 1.
static CORE1_WRITTEN_PIXELS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico de píxeles cubiertos por el Core 1.
static CORE1_COVERED_PIXELS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico de triángulos rasterizados por el Core 1.
static CORE1_RASTERIZED_TRIS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico de triángulos descartados por Backface Culling en Core 1.
static CORE1_CULLED_TRIS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico de triángulos descartados por Frustum Culling 2D en Core 1.
static CORE1_FRUSTUM_TRIS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
/// Registro atómico del peor tile (ciclos y su índice) en Core 1.
static CORE1_WORST_TILE_CYCLES: core::sync::atomic::AtomicU32 =
    core::sync::atomic::AtomicU32::new(0);
static CORE1_WORST_TILE_IDX: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// Función de entrada principal del Core 1 (AppCpu) para el rasterizador.
fn app_core_main() {
    loop {
        if FRAME_QUEUE.has_new_frame() {
            let t0 = profiler::ccount();
            let cmd_list = FRAME_QUEUE.consume_frame();

            let render_ref = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
            let lcd_ref = unsafe { &mut *core::ptr::addr_of_mut!(LCD_DRIVER) };

            if let Some(lcd) = lcd_ref.as_mut() {
                render_ref.begin_frame();
                render_ref.set_clear_color(rm64_platform_esp::display::color565::BLACK);
                render_ref.set_backface_culling(true);
                render_ref.set_early_z(true);

                if let Some(list) = cmd_list {
                    if !list.cmds().is_empty() {
                        render_ref.draw(list);
                    } else {
                        let frame_num = FRAME_QUEUE.read_index();
                        let escena = rm64_render::escena::Escena::muro("muro_denso", 4, 3, 3);
                        escena.geometria(render_ref, frame_num as usize);
                    }
                } else {
                    let frame_num = FRAME_QUEUE.read_index();
                    let escena = rm64_render::escena::Escena::muro("muro_denso", 4, 3, 3);
                    escena.geometria(render_ref, frame_num as usize);
                }

                let mut worst_c = 0u32;
                let mut worst_idx = 0u8;

                for tile_idx in 0..12 {
                    let tile_t0 = profiler::ccount();
                    // UNA sola rasterización. `render_tile` también rasteriza —delega en
                    // `render_tile_contado`—, así que llamar a las dos hacía el trabajo dos
                    // veces sobre el 98,9 % del coste del frame. `tile_buffer()` devuelve lo ya
                    // pintado sin repetirlo.
                    render_ref.render_tile_contado(tile_idx);
                    lcd.draw_tile_2x(tile_idx, &render_ref.tile_buffer().color);
                    let tile_c = profiler::cycles_since(tile_t0);
                    if tile_c > worst_c {
                        worst_c = tile_c;
                        worst_idx = tile_idx as u8;
                    }
                }

                let elapsed = profiler::cycles_since(t0);
                let stats = render_ref.stats();

                CORE1_RASTER_CYCLES.store(elapsed, Ordering::Relaxed);
                CORE1_WRITTEN_PIXELS.store(stats.pixels as u32, Ordering::Relaxed);
                CORE1_COVERED_PIXELS.store(stats.pixels_covered as u32, Ordering::Relaxed);
                CORE1_RASTERIZED_TRIS.store(stats.triangles as u32, Ordering::Relaxed);
                CORE1_CULLED_TRIS.store(stats.culled_backface as u32, Ordering::Relaxed);
                CORE1_FRUSTUM_TRIS.store(stats.culled_frustum as u32, Ordering::Relaxed);
                CORE1_WORST_TILE_CYCLES.store(worst_c, Ordering::Relaxed);
                CORE1_WORST_TILE_IDX.store(worst_idx, Ordering::Relaxed);
            }
        } else {
            core::hint::spin_loop();
        }
        compiler_fence(Ordering::SeqCst);
    }
}

#[main]
fn main() -> ! {
    // 1. Inicialización del chip a la frecuencia máxima (240 MHz) (ADR-018)
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    // 2. Inicialización de UART para trazado de ciclos
    let mut uart0 = Uart::new(peripherals.UART0, UartConfig::default()).unwrap();
    let _ = writeln!(
        uart0,
        "\r\n=== RM64 ESP32-S3 Bare-Metal Runtime (Dual-Core ADR-017) ==="
    );
    let _ = writeln!(uart0, "CPU Clock: 240 MHz | RAM: 512 KB Internal SRAM");

    // 3. Inicialización del Driver LCD ST7796S
    let _ = writeln!(uart0, "Inicializando ST7796S LCD Driver (8-bit i80)...");
    let mut delay = esp_hal::delay::Delay::new();

    let data_pins = [
        esp_hal::gpio::Output::new(
            peripherals.GPIO4,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO5,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO6,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO7,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO15,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO16,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO17,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
        esp_hal::gpio::Output::new(
            peripherals.GPIO18,
            esp_hal::gpio::Level::Low,
            esp_hal::gpio::OutputConfig::default(),
        ),
    ];

    let cs = esp_hal::gpio::Output::new(
        peripherals.GPIO9,
        esp_hal::gpio::Level::High,
        esp_hal::gpio::OutputConfig::default(),
    );
    let dc = esp_hal::gpio::Output::new(
        peripherals.GPIO10,
        esp_hal::gpio::Level::High,
        esp_hal::gpio::OutputConfig::default(),
    );
    let wr = esp_hal::gpio::Output::new(
        peripherals.GPIO11,
        esp_hal::gpio::Level::High,
        esp_hal::gpio::OutputConfig::default(),
    );
    let rst = esp_hal::gpio::Output::new(
        peripherals.GPIO12,
        esp_hal::gpio::Level::High,
        esp_hal::gpio::OutputConfig::default(),
    );
    let bl = esp_hal::gpio::Output::new(
        peripherals.GPIO14,
        esp_hal::gpio::Level::Low,
        esp_hal::gpio::OutputConfig::default(),
    );

    let mut lcd_driver =
        rm64_platform_esp::display::St7796sDriver::new(data_pins, cs, dc, wr, rst, bl);

    lcd_driver.init(&mut delay);
    let _ = writeln!(uart0, "ST7796S LCD inicializado correctamente.");

    // Guardar driver globalmente para el Core 1
    unsafe {
        LCD_DRIVER = Some(lcd_driver);
    }

    let _ = writeln!(uart0, "Poniendo en marcha tubería Dual-Core (Fase 2A)...");

    // 4. Puesta en marcha del segundo núcleo (Core 1 / AppCpu) para el rasterizador (ADR-017)
    let app_stack: &'static mut Stack<APP_CORE_STACK_SIZE> =
        unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) };

    let mut cpu_control = CpuControl::new(peripherals.CPU_CTRL);

    if let Ok(guard) = cpu_control.start_app_core(app_stack, app_core_main) {
        core::mem::forget(guard);
        let _ = writeln!(
            uart0,
            "Core 1 (AppCpu / Rasterizador) iniciado correctamente."
        );
    }

    // 5. Bucle principal de Core 0 (ProCpu): Entrada, Físicas, Lógica de Juego y Publicación SPSC
    let mut frame_count: u32 = 0;
    let mut last_ccount = profiler::ccount();

    loop {
        profiler::reset_subsystem_cycles();
        let t0 = profiler::ccount();

        {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Objects);
            // Muestrear entradas (Mando + Joystick)
            let _input = poll_esp_input(0, 2048, 2048);
        }

        {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Mario);
            // Simulación física y lógica de Mario / Objetos
        }

        // Publicar nuevo frame a la cola SPSC para Core 1
        let _draw_list = FRAME_QUEUE.prepare_write_buffer();
        FRAME_QUEUE.publish_frame();

        // Medición de rendimiento CCOUNT
        let t1 = profiler::ccount();
        let elapsed = profiler::cycles_since(t0);

        frame_count = frame_count.wrapping_add(1);
        #[allow(clippy::manual_is_multiple_of)]
        if frame_count % 300 == 0 {
            let _mario_c = profiler::get_subsystem_cycles(profiler::Subsystem::Mario);
            let _objects_c = profiler::get_subsystem_cycles(profiler::Subsystem::Objects);

            let raster_c = CORE1_RASTER_CYCLES.load(Ordering::Relaxed);
            let written_px = CORE1_WRITTEN_PIXELS.load(Ordering::Relaxed);
            let covered_px = CORE1_COVERED_PIXELS.load(Ordering::Relaxed);
            let raster_tris = CORE1_RASTERIZED_TRIS.load(Ordering::Relaxed);
            let culled_tris = CORE1_CULLED_TRIS.load(Ordering::Relaxed);
            let frustum_tris = CORE1_FRUSTUM_TRIS.load(Ordering::Relaxed);
            let worst_tile_c = CORE1_WORST_TILE_CYCLES.load(Ordering::Relaxed);
            let worst_tile_idx = CORE1_WORST_TILE_IDX.load(Ordering::Relaxed);

            let cpp = raster_c.checked_div(written_px).unwrap_or(0);

            let _ = writeln!(
                uart0,
                "[FRAME {}] Core 0: {} c | Core 1: {} c | Worst Tile #{}: {} c | CPP: {} c/px | Tris: {} rast / {} backface / {} frustum | Pixels: {} cov / {} wr | Delta: {} c",
                frame_count,
                elapsed,
                raster_c,
                worst_tile_idx,
                worst_tile_c,
                cpp,
                raster_tris,
                culled_tris,
                frustum_tris,
                covered_px,
                written_px,
                profiler::cycles_since(last_ccount)
            );

            last_ccount = t1;
        }
    }
}

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    // Si la placa entra en pánico, se aborta sin unwind (ADR-003, ADR-012)
    loop {
        core::hint::spin_loop();
    }
}
