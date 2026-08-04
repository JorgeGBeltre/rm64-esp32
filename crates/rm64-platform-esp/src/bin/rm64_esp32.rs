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

use rm64_platform_esp::display::LcdController;
use rm64_platform_esp::input::poll_esp_input;
use rm64_platform_esp::profiler;
use rm64_render::{SoftwareRenderer, RENDERIZADOR_INICIAL};

// Descriptor de aplicación de ESP-IDF.
esp_bootloader_esp_idf::esp_app_desc!();

/// Tamaño del stack estático para el Core 1 (8 KB).
const APP_CORE_STACK_SIZE: usize = 8192;

/// Pila estática para el Core 1 (AppCpu).
static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

/// Renderizador global en BSS.
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// Controlador de pantalla LCD global.
static mut LCD: LcdController = LcdController::new();

/// Función de entrada principal del Core 1 (AppCpu).
fn app_core_main() {
    loop {
        // SAFETY: Core 1 accede a su subconjunto del renderizador
        let _r = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
        let _lcd = unsafe { &mut *core::ptr::addr_of_mut!(LCD) };

        // Valla de compilación para evitar reordenamientos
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
    let _ = writeln!(uart0, "\r\n=== RM64 ESP32-S3 Bare-Metal Runtime ===");
    let _ = writeln!(uart0, "CPU Clock: 240 MHz | RAM: 512 KB Internal SRAM");

    // 3. Inicialización del Driver LCD ST7796S (Fase 1 — Primer Frame Visible)
    let _ = writeln!(uart0, "Inicializando ST7796S LCD Driver (8-bit i80)...");
    let mut delay = esp_hal::delay::Delay::new();

    let data_pins = [
        esp_hal::gpio::Output::new(peripherals.GPIO4, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO5, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO6, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO7, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO15, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO16, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO17, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
        esp_hal::gpio::Output::new(peripherals.GPIO18, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default()),
    ];

    let cs = esp_hal::gpio::Output::new(peripherals.GPIO9, esp_hal::gpio::Level::High, esp_hal::gpio::OutputConfig::default());
    let dc = esp_hal::gpio::Output::new(peripherals.GPIO10, esp_hal::gpio::Level::High, esp_hal::gpio::OutputConfig::default());
    let wr = esp_hal::gpio::Output::new(peripherals.GPIO11, esp_hal::gpio::Level::High, esp_hal::gpio::OutputConfig::default());
    let rst = esp_hal::gpio::Output::new(peripherals.GPIO12, esp_hal::gpio::Level::High, esp_hal::gpio::OutputConfig::default());
    let bl = esp_hal::gpio::Output::new(peripherals.GPIO14, esp_hal::gpio::Level::Low, esp_hal::gpio::OutputConfig::default());


    let mut lcd_driver = rm64_platform_esp::display::St7796sDriver::new(
        data_pins, cs, dc, wr, rst, bl
    );

    lcd_driver.init(&mut delay);
    let _ = writeln!(uart0, "ST7796S LCD inicializado correctamente.");

    // Secuencia de verificación visual incremental: Rojo -> Verde -> Azul -> Blanco -> Negro -> Checkerboard
    let _ = writeln!(uart0, "Ejecutando secuencia de prueba visual...");
    lcd_driver.fill_solid_color(rm64_platform_esp::display::color565::RED);
    delay.delay_millis(300);
    lcd_driver.fill_solid_color(rm64_platform_esp::display::color565::GREEN);
    delay.delay_millis(300);
    lcd_driver.fill_solid_color(rm64_platform_esp::display::color565::BLUE);
    delay.delay_millis(300);
    lcd_driver.fill_solid_color(rm64_platform_esp::display::color565::WHITE);
    delay.delay_millis(300);
    lcd_driver.fill_solid_color(rm64_platform_esp::display::color565::BLACK);
    delay.delay_millis(300);

    // Patrón Checkerboard
    lcd_driver.fill_checkerboard(
        rm64_platform_esp::display::color565::WHITE,
        rm64_platform_esp::display::color565::BLUE,
    );
    let _ = writeln!(uart0, "Patrón Checkerboard desplegado en pantalla.");

    // 4. Puesta en marcha del segundo núcleo (Core 1 / AppCpu) para el rasterizador (ADR-017)
    let app_stack: &'static mut Stack<APP_CORE_STACK_SIZE> =
        unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) };

    let mut cpu_control = CpuControl::new(peripherals.CPU_CTRL);
    if let Ok(guard) = cpu_control.start_app_core(app_stack, app_core_main) {
        core::mem::forget(guard);
        let _ = writeln!(uart0, "Core 1 (AppCpu) iniciado correctamente.");
    }

    // 5. Bucle principal de Core 0 (ProCpu): Entrada, Físicas, Colisiones y Binning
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

        // Medición de rendimiento CCOUNT
        let t1 = profiler::ccount();
        let elapsed = profiler::cycles_since(t0);

        frame_count = frame_count.wrapping_add(1);
        #[allow(clippy::manual_is_multiple_of)]
        if frame_count % 300 == 0 {
            let mario_c = profiler::get_subsystem_cycles(profiler::Subsystem::Mario);
            let objects_c = profiler::get_subsystem_cycles(profiler::Subsystem::Objects);
            let _ = writeln!(
                uart0,
                "[FRAME {}] Total Core 0: {} cycles | Objects: {} c | Mario: {} c | Delta: {} c",
                frame_count,
                elapsed,
                objects_c,
                mario_c,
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
