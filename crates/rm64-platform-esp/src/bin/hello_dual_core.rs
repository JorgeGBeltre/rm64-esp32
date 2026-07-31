//! Hola mundo dual-core por UART. Último entregable del DoD de M0.
//!
//! Demuestra cinco cosas sobre las que se apoya todo lo demás:
//!
//! 1. `esp-hal` 1.x arranca el chip a 240 MHz (la migración de ADR-018 funciona).
//! 2. La UART transmite.
//! 3. El **segundo core** arranca y ejecuta código.
//! 4. `CCOUNT` cuenta ciclos en hardware real — el profiler que gobierna
//!    PERFORMANCE_GUIDE §3 no es teórico.
//! 5. `libm::sqrtf` da los mismos bits que en el host — la mitad Xtensa de la condición
//!    de aceptación de ADR-020, que se cierra **en M1** y no en M8.
//!
//! # Sobre el spinlock de consola
//!
//! Los dos cores comparten una UART, así que hay que serializar el acceso. El
//! [`BootConsole`] de aquí abajo es un spinlock **exclusivo del arranque**, y no debe
//! aparecer nunca en el path de frame:
//!
//! - ADR-017 fija que la comunicación entre cores en el frame es una **cola SPSC
//!   lock-free**, no un lock. Un lock introduce contención impredecible en un frame
//!   budget fijo.
//! - ROADMAP-ESP32S3 §8 nombra explícitamente el `Mutex` de EspressoOS como
//!   referencia de *qué no reusar* aquí.
//!
//! Este vive en el binario de bring-up y no en la librería a propósito: ponerlo en
//! `lib.rs` sería invitar a reutilizarlo.
//!
//! Nótese que, a diferencia del de EspressoOS, **no deshabilita interrupciones**. Ese
//! es justo el detalle que lo haría inaceptable en un frame budget, y no hace falta
//! para un bring-up.

#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::system::{Cpu, CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::Blocking;
use rm64_math::{SqrtCategory, SqrtSample};
use rm64_platform_esp::profiler;

// Descriptor de aplicación de ESP-IDF.
//
// Lo pide `esp-bootloader-esp-idf` en su ejemplo mínimo de uso: emite un estático en un sitio
// fijo de la imagen que el gestor de arranque lee. Con arranque simple desde `factory` puede
// que no haga falta, pero **eso no está comprobado en placa** y la línea es gratis; sin ella,
// un fallo de arranque sería mudo y difícil de atribuir.
esp_bootloader_esp_idf::esp_app_desc!();

/// Stack del core 1.
///
/// `Stack<SIZE>` exige que `SIZE` sea múltiplo de 16, y en 1.1.1 lo comprueba un
/// bloque `const` — si no lo fuera, sería un error de compilación y no un fallo en la
/// placa.
///
/// 8 KB es holgado para un hola mundo. El tamaño real del core 1 se dimensionará en M8,
/// cuando se sepa qué profundidad de llamada tiene el rasterizador, y se medirá con
/// watermark igual que EspressoOS midió el suyo.
const APP_CORE_STACK_SIZE: usize = 8 * 1024;

static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

/// Turno de impresión. Par → core 0, impar → core 1.
///
/// No es solo cosmético: alternar obliga a que **ambos** cores progresen. Si el core 1
/// no arrancara, el core 0 se quedaría esperando su turno y la ausencia de salida sería
/// el propio fallo del test, en lugar de un log a medias que parece correcto.
static TURN: AtomicU32 = AtomicU32::new(0);

/// Rondas de alternancia antes de terminar.
const ROUNDS: u32 = 3;

/// Los cuatro checksums de `sqrtf` medidos en x86-64, uno por categoría.
///
/// Duplicados a propósito respecto a `sqrt_conformance.rs`: ese fichero es un test del
/// host y este crate no puede depender de tests. Si alguna vez divergen, el que manda es
/// el del test.
///
/// Orden: el de `SqrtCategory::ALL` — bits crudos, vecinos de cuadrados, potencias de dos,
/// rango de trabajo.
const CHECKSUMS_SQRT_X86_64: [u64; 4] = [
    0x194c_4cd3_5921_df4d,
    0x8f21_a10e_699e_b521,
    0xa7a9_4dcf_7e0a_62ff,
    0x5e6f_ccef_8257_298d,
];

/// Casos que se vuelcan de una categoría divergente.
///
/// Diez bastan para formar una hipótesis y caben en la pantalla de un monitor serie. El
/// host reproduce los mismos con `sqrt_samples`, así que la comparación es caso por caso en
/// lugar de sobre un checksum agregado.
const SAMPLES_ON_MISMATCH: usize = 10;

static CONSOLE: BootConsole = BootConsole::new();

#[main]
fn main() -> ! {
    // `Config::default()` NO es el reloj máximo: en el ESP32-S3 son 80 MHz. Sin este
    // `with_cpu_clock` el chip correría a un tercio de velocidad y todos los
    // presupuestos de PERFORMANCE_GUIDE §2.1 — calculados sobre 240 MHz — quedarían sin
    // sentido, en silencio.
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    // GPIO43/44 son los pines de UART0 del S3, los que la ROM ya usa para consola.
    // Asignarlos explícitamente evita depender de que el estado de arranque persista.
    let uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);

    CONSOLE.install(uart);

    CONSOLE.print("\r\n");
    CONSOLE.print("=== RM64 — M0 bring-up ===\r\n");
    CONSOLE.print("esp-hal 1.1.1 · bare-metal · sin RTOS · sin esp-wifi\r\n");

    // Prueba de que el profiler cuenta ciclos de verdad. Un bucle medido con CCOUNT
    // valida de un tiro la lectura del registro y `wrapping_sub`.
    let t0 = profiler::ccount();
    let mut sink = 0u32;
    for i in 0..10_000u32 {
        sink = sink.wrapping_add(i);
    }
    let elapsed = profiler::cycles_since(t0);
    CONSOLE.kv("ccount 10k iteraciones", elapsed);
    CONSOLE.kv("sink (evita que se optimice)", sink);

    sqrt_conformance_report();

    // SAFETY: `APP_CORE_STACK` es un `static mut` y esto crea la única referencia
    // mutable que existirá sobre él. Se cumple porque:
    //  - Estamos antes de arrancar el core 1, así que solo este core ejecuta código.
    //  - La referencia se mueve dentro de `start_app_core` y nadie más nombra el
    //    símbolo: es privado al módulo y no hay otro `addr_of_mut!` sobre él.
    //  - `start_app_core` exige `&'static mut`, que un `static mut` satisface.
    // Es el patrón que documenta el propio ejemplo de esp-hal en
    // src/system/multi_core.rs.
    let app_stack: &'static mut Stack<APP_CORE_STACK_SIZE> =
        unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) };

    let mut cpu_control = CpuControl::new(peripherals.CPU_CTRL);

    match cpu_control.start_app_core(app_stack, app_core_main) {
        Ok(guard) => {
            // `AppCoreGuard` es `#[must_use]` y su `Drop` **aparca el core 1 en seco**.
            // Un `let _ = ...` lo dropearía de inmediato y el core 1 moriría antes de
            // imprimir nada, con la apariencia de "el segundo core no arranca".
            // `forget` lo mantiene vivo durante todo el programa, que es lo que se
            // quiere aquí.
            core::mem::forget(guard);
            CONSOLE.print("core 1 arrancado\r\n");
        }
        Err(e) => {
            CONSOLE.print("FALLO al arrancar el core 1: ");
            // `esp_hal::system::Error` tiene hoy una única variante y NO es
            // `#[non_exhaustive]`, así que un brazo comodín sería código inalcanzable y
            // el CI lo rechazaría (`-D warnings`). Si una versión futura añade
            // variantes, este `match` dejará de compilar — que es exactamente lo que se
            // quiere: obliga a decidir el mensaje en vez de esconderlas bajo un `_`.
            CONSOLE.print(match e {
                esp_hal::system::Error::CoreAlreadyRunning => "ya estaba corriendo",
            });
            CONSOLE.print("\r\n");
        }
    }

    // Alternancia. El core 0 toma los turnos pares.
    for round in 0..ROUNDS {
        wait_for_turn(0);
        CONSOLE.hello(round);
        TURN.fetch_add(1, Ordering::AcqRel);
    }

    wait_for_turn(0);
    CONSOLE.print("\r\nambos cores respondieron. DoD de M0 cumplido.\r\n");
    CONSOLE.print("=== fin ===\r\n");

    // Nada más que hacer. No se aparca el core: dejar el bucle visible hace evidente
    // que el programa terminó su trabajo y no que se colgó.
    loop {
        core::hint::spin_loop();
    }
}

/// Vuelca los cuatro checksums de `sqrtf` y, si alguno diverge, los primeros casos de la
/// categoría afectada.
///
/// # Por qué cuatro y no uno
///
/// Un checksum global da **un bit de información**: coincide o no. Para una comprobación
/// cuyo fallo tumbaría ADR-020 —y con él toda la matemática apoyada en `sqrtf`— eso es
/// poco. Cuatro convierten "diverge" en "divergen los denormales", que es una sesión de
/// depuración completamente distinta, y cuestan cuatro `u64` en el volcado.
///
/// Y volcar los casos de la categoría afectada lo convierte en "divergen estos diez
/// denormales concretos", que es donde empieza el trabajo de verdad. El host reproduce los
/// mismos diez con `sqrt_samples`, así que se comparan uno a uno.
fn sqrt_conformance_report() {
    CONSOLE.print("\r\n-- ADR-020: conformidad de sqrtf en Xtensa --\r\n");

    let obtenidos = rm64_math::sqrt_checksums();
    let mut todo_ok = true;

    for (i, cat) in SqrtCategory::ALL.iter().enumerate() {
        let ok = obtenidos[i] == CHECKSUMS_SQRT_X86_64[i];
        todo_ok &= ok;

        CONSOLE.print(if ok { "  ok    " } else { "  FALLO " });
        CONSOLE.print(cat.name());
        CONSOLE.print("\r\n");
        CONSOLE.kv64("          xtensa", obtenidos[i]);

        if !ok {
            CONSOLE.kv64("          x86-64", CHECKSUMS_SQRT_X86_64[i]);
            CONSOLE.print("          primeros casos (entrada -> salida, en bits):\r\n");

            let mut muestras = [SqrtSample {
                input_bits: 0,
                output_bits: 0,
            }; SAMPLES_ON_MISMATCH];
            let n = rm64_math::conformance::sqrt_samples(*cat, &mut muestras);

            for m in muestras.iter().take(n) {
                let mut buf = FixedBuf::new();
                let _ = write!(
                    &mut buf,
                    "            {:08x} -> {:08x}\r\n",
                    m.input_bits, m.output_bits
                );
                CONSOLE.print(buf.as_str());
            }
        }
    }

    CONSOLE.print(if todo_ok {
        "veredicto: COINCIDE — ADR-020 cerrada en las tres arquitecturas\r\n"
    } else {
        "veredicto: DIVERGE — ADR-020 RECHAZADA, libm sale de rm64-math\r\n"
    });
}

/// Punto de entrada del core 1.
///
/// No llama a `esp_hal::init`: los periféricos y el reloj ya los inicializó el core 0,
/// y volver a hacerlo entraría en pánico ("init called more than once").
fn app_core_main() {
    for round in 0..ROUNDS {
        wait_for_turn(1);
        CONSOLE.hello(round);
        TURN.fetch_add(1, Ordering::AcqRel);
    }
    // Al retornar, esp-hal aparca este core solo.
}

/// Espera hasta que sea el turno de `core_parity` (0 = par, 1 = impar).
fn wait_for_turn(core_parity: u32) {
    while TURN.load(Ordering::Acquire) % 2 != core_parity {
        core::hint::spin_loop();
    }
}

/// UART compartida entre los dos cores, protegida por un spinlock.
///
/// **Solo para el arranque.** Ver la nota de cabecera del módulo.
struct BootConsole {
    locked: AtomicBool,
    uart: UnsafeCell<Option<Uart<'static, Blocking>>>,
}

// SAFETY: el acceso a `uart` pasa siempre por `with`, que adquiere `locked` con
// `compare_exchange` (Acquire) antes de formar la referencia y lo libera con Release
// después. Eso da exclusión mutua entre los dos cores y la sincronización de memoria
// necesaria para que el core 1 vea la UART que instaló el core 0.
//
// Los registros de la UART son accesibles desde ambos cores del S3, así que mover el
// driver a un estático y usarlo desde el otro core es válido a nivel de hardware.
//
// No es reentrante: llamar a `with` desde dentro de `with` se autobloquea. Aceptable
// porque el único llamante es este binario y no hay interrupciones que impriman.
unsafe impl Sync for BootConsole {}

impl BootConsole {
    const fn new() -> Self {
        Self {
            locked: AtomicBool::new(false),
            uart: UnsafeCell::new(None),
        }
    }

    fn install(&self, uart: Uart<'static, Blocking>) {
        self.with(|slot| *slot = Some(uart));
    }

    fn with<R>(&self, f: impl FnOnce(&mut Option<Uart<'static, Blocking>>) -> R) -> R {
        while self
            .locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }

        // SAFETY: `locked` está tomado, así que este es el único acceso vivo al
        // `UnsafeCell` en cualquiera de los dos cores. La referencia no escapa del
        // cierre.
        let result = f(unsafe { &mut *self.uart.get() });

        self.locked.store(false, Ordering::Release);
        result
    }

    fn print(&self, s: &str) {
        self.with(|slot| {
            if let Some(uart) = slot.as_mut() {
                write_all(uart, s.as_bytes());
            }
        });
    }

    /// Imprime `clave = valor` con el valor en hex de 64 bits.
    ///
    /// Separado de [`BootConsole::kv`] porque el checksum se compara **a ojo** contra el
    /// del host, y 18 dígitos decimales no se comparan a ojo.
    fn kv64(&self, key: &str, value: u64) {
        let mut buf = FixedBuf::new();
        let _ = write!(&mut buf, "{key} = {value:#018x}\r\n");
        self.print(buf.as_str());
    }

    /// Imprime `clave = valor` con el valor en decimal.
    fn kv(&self, key: &str, value: u32) {
        let mut buf = FixedBuf::new();
        // El `write!` a un buffer de pila no puede fallar por otra razón que
        // desbordarlo, y `FixedBuf` trunca en lugar de fallar.
        let _ = write!(&mut buf, "{key} = {value}\r\n");
        self.print(buf.as_str());
    }

    /// El "hola mundo" propiamente dicho, identificando el core que lo emite.
    ///
    /// El identificador se lee con `Cpu::current()` **dentro** de la función, así que es
    /// el core real que ejecuta y no un parámetro que pudiera mentir.
    fn hello(&self, round: u32) {
        let core_id = match Cpu::current() {
            Cpu::ProCpu => 0u32,
            _ => 1u32,
        };
        let cycles = profiler::ccount();

        let mut buf = FixedBuf::new();
        let _ = write!(
            &mut buf,
            "hola mundo desde el core {core_id} · ronda {round} · ccount {cycles}\r\n"
        );
        self.print(buf.as_str());
    }
}

fn write_all(uart: &mut Uart<'static, Blocking>, mut data: &[u8]) {
    // `write` devuelve cuántos bytes aceptó, no necesariamente todos: la FIFO puede
    // llenarse. Un `let _ = uart.write(data)` perdería el final de las líneas largas de
    // forma intermitente, que es un bug desagradable de diagnosticar.
    while !data.is_empty() {
        match uart.write(data) {
            // Sin progreso: se corta en lugar de girar para siempre.
            Ok(0) => break,
            Ok(n) => data = &data[n..],
            Err(_) => break,
        }
    }
    let _ = uart.flush();
}

/// Buffer de formateo en la pila.
///
/// Sustituye a `format!`, que necesitaría un allocator. ADR-012 y
/// PERFORMANCE_GUIDE §9.1 fijan `build-std = ["core"]` sin `alloc`, así que `format!`
/// no existe ni podría existir en este binario — el compilador lo impide.
struct FixedBuf {
    buf: [u8; 128],
    len: usize,
}

impl FixedBuf {
    const fn new() -> Self {
        Self {
            buf: [0; 128],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        // `write_str` solo copia fragmentos completos de UTF-8 válido, así que el
        // prefijo siempre es válido. `unwrap_or` deja la invariante explícita sin
        // arriesgar un pánico.
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("<utf8 inválido>")
    }
}

impl core::fmt::Write for FixedBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let bytes = s.as_bytes();
        let free = self.buf.len() - self.len;
        // Trunca en lugar de fallar: en un mensaje de bring-up, perder el final de una
        // línea es preferible a que el formateo devuelva error y se pierda entera.
        // Se copia solo si el fragmento cabe completo, para no partir un carácter
        // multibyte por la mitad y romper `as_str`.
        if bytes.len() <= free {
            self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
            self.len += bytes.len();
        }
        Ok(())
    }
}

/// Handler de pánico.
///
/// CODING_GUIDELINES §6 describe el definitivo: enciende un LED, vuelca el motivo por
/// UART y detiene ambos cores. Este es el mínimo viable para M0 — imprimir desde aquí
/// requeriría tomar el spinlock de la consola, y si el pánico ocurrió *con el lock
/// tomado* eso se autobloquearía y perdería incluso la señal de que hubo un pánico.
///
/// Se completa en M1, cuando haya GPIO de LED configurado y una vía de volcado que no
/// dependa del lock.
#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
