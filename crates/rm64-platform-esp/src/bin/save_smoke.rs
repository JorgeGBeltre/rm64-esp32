//! Humo de guardado: la única forma de comprobar en la placa lo que en PC no se puede.
//!
//! # Qué demuestra, y por qué hace falta una placa para ello
//!
//! Toda la política de guardado se prueba en el anfitrión sobre una flash de mentira, y el
//! lazo entero se prueba apagando y encendiendo un fichero. Quedan **cuatro cosas que solo
//! existen en el hardware**, y son justo las que más caro salen si fallan:
//!
//! 1. **Que se pueda escribir con el segundo núcleo corriendo.** La estrategia que trae
//!    `esp-storage` por defecto hace que toda escritura falle si el otro núcleo está vivo, y
//!    este proyecto lo arranca por diseño (ADR-017). Por eso este binario **arranca el núcleo
//!    de aplicación antes de tocar la flash y lo deja corriendo**: sin eso, la prueba pasaría
//!    igual con el ajuste equivocado y no demostraría nada.
//! 2. **Que la tabla de particiones esté donde el gestor de arranque la busca** y declare
//!    `savegame`. Aquí se imprime la dirección que salió, que hasta hoy solo estaba calculada.
//! 3. **Que el borrado de sector funcione**, que es la operación más larga, la que exige
//!    dirección alineada y la que aparca el otro núcleo durante decenas de milisegundos.
//! 4. **Que la partida sobreviva a quitar la corriente**, no a soltar un `struct`.
//!
//! # Cómo se lee el resultado
//!
//! **Siempre se imprime exactamente una línea que empieza por `veredicto:`**, pase lo que pase.
//! Que un camino de fallo terminara sin veredicto haría indistinguible «falló a la mitad» de
//! «pasó», y en un monitor serie las primeras líneas se pierden con frecuencia.
//!
//! Y el número de estrellas **sube exactamente en una cada vez que se arranca la placa**. Si la
//! persistencia fallara en silencio —que es como falla— el número se quedaría clavado.
//!
//! # Lo que este binario NO puede demostrar
//!
//! El caso que motivó el número de generación del cuaderno —un borrado interrumpido a media
//! operación, que deja registros viejos en ranuras altas— **no se puede reproducir en una
//! placa** sin cortar la corriente en el microsegundo exacto. Aquí se comprueba lo que sí es
//! comprobable: que el borrado ocurrió de verdad, y que con dos registros válidos se carga el
//! bueno. El caso del corte vive en las pruebas de `save::store`, donde la escritura se puede
//! interrumpir a propósito.
//!
//! # Este binario gasta UN borrado de sector por arranque
//!
//! Es el precio de comprobar la vuelta del cuaderno, y es deliberado. Pero significa que
//! **esto no se mete en un bucle de reinicio**: mil arranques son mil borrados del mismo
//! sector, y el cuaderno existe justamente para no gastarlos.
//!
//! # Por qué no hay ni una decisión de guardado aquí
//!
//! Este fichero llama a lo mismo que llama el runner del PC —`apply_flags`, `collect_star` y
//! `flush`— y lo único suyo es el `FlashSave`. La excepción es que carga con `store::load` en
//! vez de con `SaveSession::load`: hace falta distinguir «no había partida» de «había una
//! vacía», y `SaveSession::load` funde los dos casos a propósito.

#![no_std]
#![no_main]

use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU32, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::Blocking;

use rm64_core::save::journal::RECORDS_PER_SECTOR;
use rm64_core::save::store::{self, SaveReport};
use rm64_core::save::{SaveFile, SaveSession, COURSE_COUNT, STARS_PER_COURSE};
use rm64_platform_esp::save_flash::{FlashSave, SetupError};

/// Pila del núcleo de aplicación.
///
/// Cuatro kilobytes sobran para un contador: este núcleo no llama a nada. La pila del guardado
/// es la del núcleo cero, que es donde se ejecuta todo lo de la flash.
const APP_CORE_STACK_SIZE: usize = 4 * 1024;

static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

// Descriptor de aplicación de ESP-IDF.
//
// Lo pide `esp-bootloader-esp-idf` en su ejemplo mínimo de uso: emite un estático en un sitio
// fijo de la imagen que el gestor de arranque lee. Con arranque simple desde `factory` puede
// que no haga falta, pero **eso no está comprobado en placa** y la línea es gratis; sin ella,
// un fallo de arranque sería mudo y difícil de atribuir.
esp_bootloader_esp_idf::esp_app_desc!();

/// Lo que va contando el segundo núcleo.
///
/// **Es la prueba de que está vivo**, y por eso se imprime antes y después de guardar: si no
/// avanzara, la escritura habría ocurrido con un solo núcleo y no habría demostrado nada.
static LATIDO: AtomicU32 = AtomicU32::new(0);

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));

    let uart = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);

    let mut con = Consola(uart);

    con.linea("");
    con.linea("=== RM64 — humo de guardado ===");

    // La prueba va en su propia función **para que haya un solo sitio donde se imprime el
    // veredicto**. Devolviendo un motivo, cada fallo corta con un `?` y aun así sale por la
    // misma línea; en `main`, que no retorna nunca, cada salida temprana tendría que acordarse
    // de imprimir la suya, y a la cuarta se olvida una.
    match humo(&mut con, peripherals.CPU_CTRL, peripherals.FLASH) {
        Ok(()) => {
            con.linea("veredicto: OK — se escribió, se releyó igual y el cuaderno dio la vuelta.");
            con.linea("Vuelve a arrancar la placa: el número de estrellas debe subir en UNO.");
        }
        Err(motivo) => con.par("veredicto: FALLO", motivo),
    }

    con.linea("=== fin ===");

    // Sin aparcar nada: dejar el bucle a la vista hace evidente que el programa terminó su
    // trabajo y no que se colgó.
    loop {
        core::hint::spin_loop();
    }
}

/// La prueba entera. `Err` lleva el motivo, que `main` imprime como veredicto.
fn humo<'d>(
    con: &mut Consola,
    cpu_ctrl: esp_hal::peripherals::CPU_CTRL<'d>,
    flash: esp_hal::peripherals::FLASH<'d>,
) -> Result<(), &'static str> {
    // ---------------------------------------------------------------------------------
    // El segundo núcleo va PRIMERO, antes de tocar la flash.
    //
    // Es lo que convierte esto en una prueba: con un solo núcleo corriendo, escribir
    // funcionaría también con la estrategia multinúcleo equivocada.
    // ---------------------------------------------------------------------------------

    // SAFETY: misma justificación que en `hello_dual_core`. Es la única referencia mutable que
    // se forma sobre `APP_CORE_STACK`, se crea antes de que exista el otro núcleo, y se mueve
    // dentro de `start_app_core`. Nadie más nombra el símbolo.
    let app_stack: &'static mut Stack<APP_CORE_STACK_SIZE> =
        unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) };

    let mut cpu_control = CpuControl::new(cpu_ctrl);

    match cpu_control.start_app_core(app_stack, nucleo_de_aplicacion) {
        Ok(guard) => {
            // `Drop` del guard aparca el núcleo en seco. Olvidarlo lo deja corriendo, que es
            // justo la condición que esta prueba necesita.
            core::mem::forget(guard);
            con.linea("núcleo 1 arrancado y contando");
        }
        Err(esp_hal::system::Error::CoreAlreadyRunning) => {
            con.linea("AVISO: el núcleo 1 ya estaba corriendo");
        }
    }

    // ---------------------------------------------------------------------------------
    // La partición.
    // ---------------------------------------------------------------------------------

    let mut flash = FlashSave::new(flash).map_err(motivo)?;

    con.hex("partición savegame en", flash.addr());
    con.hex("            tamaño", flash.len());

    // ---------------------------------------------------------------------------------
    // Cargar lo que hubiera.
    // ---------------------------------------------------------------------------------

    let previa = store::load(&mut flash).map_err(|_| "no se pudo leer la partida")?;

    match previa {
        Some(p) => con.num("partida encontrada, estrellas", contar_estrellas(&p)),
        None => con.linea("no había partida: arranque en limpio"),
    }

    let mut sesion = previa.map_or_else(SaveSession::new, SaveSession::from_loaded);
    let estrellas_antes = contar_estrellas(sesion.file());

    // ---------------------------------------------------------------------------------
    // Progreso nuevo: la primera estrella que falte.
    //
    // # Se BUSCA la que falta en vez de calcularla del total
    //
    // Deducirla del total parece equivalente y no lo es: `total_stars` se topa en ciento
    // veinte, así que a partir del arranque ciento veintiuno la cuenta devolvería siempre lo
    // mismo, se elegiría una estrella ya cogida, y la prueba imprimiría «no hay nada que
    // volcar» **exactamente igual que si la persistencia estuviera rota**. Un binario de humo
    // que se vuelve indistinguible del fallo que busca no sirve.
    // ---------------------------------------------------------------------------------

    let Some((curso, estrella)) = primera_que_falta(sesion.file()) else {
        return Err("las 175 estrellas están puestas: borra la partición para volver a empezar");
    };

    sesion.collect_star(curso, estrella);

    // Y de paso la otra vía de progreso, que es la que usa el juego de verdad al gastar una
    // llave: activar y borrar banderas. Se alterna para que cada arranque cambie algo, y así
    // la relectura la comprueba igual que a la estrella.
    let gorra = rm64_core::save::SAVE_FLAG_CAP_ON_GROUND;
    let tenia_gorra_perdida = sesion.file().flags & gorra != 0;
    if tenia_gorra_perdida {
        sesion.apply_flags(0, gorra);
    } else {
        sesion.apply_flags(gorra, 0);
    }

    con.dos_nums(
        "progreso nuevo: curso / estrella",
        curso as u32,
        estrella as u32,
    );
    con.par(
        "hay algo que volcar",
        if sesion.is_dirty() { "sí" } else { "NO" },
    );

    let latido_antes = LATIDO.load(Ordering::Relaxed);

    match sesion.flush(&mut flash) {
        Ok(Some(informe)) => con.par("volcado", nombre_informe(informe)),
        // Acabamos de coger una estrella: que la sesión no esté sucia solo puede significar que
        // algo de `SaveSession` no marcó el cambio. Aquí eso es un fallo, no información.
        Ok(None) => return Err("la sesión no quedó sucia tras coger una estrella"),
        Err(_) => {
            return Err("no se pudo escribir (si es OtherCoreRunning, falta multicore_auto_park)")
        }
    }

    // **Que el núcleo 1 estuviera vivo es condición de que la prueba signifique algo**, así que
    // no basta con informarlo: si no lo estaba, la escritura ocurrió con un solo núcleo y
    // habría funcionado igual con la estrategia multinúcleo equivocada. Eso es un FALLO de la
    // prueba, no un aviso — imprimir «OK» ahí sería el peor resultado posible.
    //
    // `AutoPark` lo aparca durante las operaciones de flash y lo suelta al terminar, así que
    // para cuando se lee el contador vuelve a estar contando.
    let latido_despues = LATIDO.load(Ordering::Relaxed);
    if latido_despues <= latido_antes {
        return Err("el núcleo 1 no estaba vivo: esto no prueba lo que dice probar");
    }
    con.linea("el núcleo 1 seguía vivo alrededor de la escritura");

    // ---------------------------------------------------------------------------------
    // Releer, que es lo único que demuestra algo.
    // ---------------------------------------------------------------------------------

    let recargada = match store::load(&mut flash) {
        Ok(Some(p)) => p,
        Ok(None) => return Err("se escribió y al releer no hay partida"),
        Err(_) => return Err("no se pudo releer"),
    };

    con.num("relectura, estrellas", contar_estrellas(&recargada));

    if recargada != *sesion.file() {
        return Err("lo releído no es lo que se escribió");
    }
    if contar_estrellas(&recargada) != estrellas_antes + 1 {
        return Err("el número de estrellas no subió en uno");
    }

    // ---------------------------------------------------------------------------------
    // El borrado, que es la operación peligrosa.
    //
    // Se fuerza escribiendo el MISMO contenido hasta llenar el cuaderno. Escribir lo mismo
    // deja el estado del juego intacto, así que la cuenta de estrellas de arriba sigue
    // significando lo que decía, y a la vez se ejercita la única ruta que exige dirección
    // alineada y que aparca el otro núcleo durante decenas de milisegundos.
    // ---------------------------------------------------------------------------------

    con.linea("");
    con.linea("-- vuelta de cuaderno: llenar las 64 ranuras y borrar --");

    forzar_borrado(con, &mut flash, sesion.file())?;

    // ---------------------------------------------------------------------------------
    // Veredicto.
    // ---------------------------------------------------------------------------------

    Ok(())
}

/// Llena el cuaderno hasta que dé la vuelta, y comprueba que el borrado ocurrió DE VERDAD.
///
/// # Releer y comparar no demuestra nada aquí
///
/// Es la trampa evidente y hay que decirla: como los sesenta y cinco registros son idénticos,
/// releer y comparar sale bien **se haya borrado el sector o no**. Sería una tautología con
/// aspecto de comprobación.
///
/// Lo que sí lo demuestra es el guardado siguiente: si el sector se borró, la ranura cero está
/// ocupada por el registro nuevo y el siguiente tiene que caer en la **ranura uno**. Si el
/// borrado hubiera fallado en silencio, el sector seguiría lleno y volvería a salir `Rewrote`.
///
/// Y de paso deja dos registros válidos en el sector, que es la única forma —en una placa, sin
/// cortar la corriente— de comprobar que con varios candidatos se carga el más reciente.
fn forzar_borrado(
    con: &mut Consola,
    flash: &mut FlashSave<'_>,
    file: &SaveFile,
) -> Result<(), &'static str> {
    for i in 0..=RECORDS_PER_SECTOR {
        match store::save(flash, file) {
            Ok(SaveReport::Appended { .. }) => {}
            Ok(SaveReport::Rewrote) => {
                con.num("borrado y reescrito tras N guardados", i as u32 + 1);

                // La comprobación de verdad.
                match store::save(flash, file) {
                    Ok(SaveReport::Appended { slot: 1 }) => {}
                    Ok(SaveReport::Appended { .. }) => {
                        return Err("tras el borrado el cuaderno no empezó por la ranura cero")
                    }
                    Ok(SaveReport::Rewrote) => {
                        return Err("el borrado no dejó el sector vacío: volvió a pedir borrar")
                    }
                    Err(_) => return Err("no se pudo escribir justo después del borrado"),
                }

                return match store::load(flash) {
                    Ok(Some(p)) if p == *file => {
                        con.linea("tras borrar: ranura 0 y 1 ocupadas, y se carga la buena");
                        Ok(())
                    }
                    Ok(Some(_)) => Err("tras el borrado se releyó OTRA partida"),
                    Ok(None) => Err("tras el borrado no hay partida"),
                    Err(_) => Err("no se pudo releer tras el borrado"),
                };
            }
            Err(_) => return Err("falló una escritura llenando el cuaderno"),
        }
    }

    Err("65 guardados sin llegar a borrar: el cuaderno no da la vuelta")
}

/// Cuántas estrellas de curso hay puestas, sin tope.
///
/// **No sirve `total_stars`**, que se topa en ciento veinte porque es lo que cuenta el juego.
/// Aquí hace falta un número que suba de uno en uno hasta ciento setenta y cinco, o la prueba
/// dejaría de distinguir «se llenó» de «no se guardó».
fn contar_estrellas(file: &SaveFile) -> u32 {
    file.course_stars
        .iter()
        .map(|b| (b & 0x7F).count_ones())
        .sum()
}

/// La primera estrella que no está cogida, recorriendo cursos en orden.
///
/// `None` cuando están todas: ciento setenta y cinco arranques.
fn primera_que_falta(file: &SaveFile) -> Option<(usize, usize)> {
    (0..COURSE_COUNT)
        .flat_map(|c| (0..STARS_PER_COURSE).map(move |e| (c, e)))
        .find(|&(c, e)| !file.has_star(c, e))
}

/// Punto de entrada del núcleo de aplicación.
///
/// **No imprime y no toca la flash.** Solo cuenta, para que el núcleo cero pueda comprobar que
/// está vivo. Imprimir desde aquí obligaría a compartir la UART con un cerrojo, y este binario
/// no necesita eso para lo que demuestra.
fn nucleo_de_aplicacion() {
    loop {
        LATIDO.fetch_add(1, Ordering::Relaxed);
        core::hint::spin_loop();
    }
}

/// Por qué no se pudo preparar el guardado, en una línea legible.
fn motivo(e: SetupError) -> &'static str {
    match e {
        SetupError::PartitionTable => "no se pudo leer la tabla de particiones (o no valida)",
        SetupError::MissingPartition => "la tabla no declara «savegame»: ¿se flasheó sin ella?",
        SetupError::TooSmall => "la partición es más pequeña que un sector",
        SetupError::Misaligned => "la partición no empieza en un múltiplo de 4 KB",
    }
}

/// Qué hizo el guardado.
const fn nombre_informe(r: SaveReport) -> &'static str {
    match r {
        SaveReport::Appended { .. } => "añadido al lado, sin borrar",
        SaveReport::Rewrote => "hubo que borrar el sector",
    }
}

/// La UART, sin cerrojo.
///
/// **No hace falta**: el otro núcleo no imprime. Un cerrojo aquí sería copiar el del binario de
/// arranque sin necesitarlo, y encima uno que hay que tomar mientras la flash está ocupada.
struct Consola(Uart<'static, Blocking>);

impl Consola {
    fn linea(&mut self, s: &str) {
        self.escribir(s.as_bytes());
        self.escribir(b"\r\n");
    }

    fn par(&mut self, clave: &str, valor: &str) {
        let mut buf = Buf::new();
        let _ = write!(&mut buf, "{clave}: {valor}");
        self.linea(buf.as_str());
    }

    fn num(&mut self, clave: &str, valor: u32) {
        let mut buf = Buf::new();
        let _ = write!(&mut buf, "{clave}: {valor}");
        self.linea(buf.as_str());
    }

    fn dos_nums(&mut self, clave: &str, a: u32, b: u32) {
        let mut buf = Buf::new();
        let _ = write!(&mut buf, "{clave}: {a} / {b}");
        self.linea(buf.as_str());
    }

    fn hex(&mut self, clave: &str, valor: u32) {
        let mut buf = Buf::new();
        let _ = write!(&mut buf, "{clave}: {valor:#010x}");
        self.linea(buf.as_str());
    }

    fn escribir(&mut self, mut data: &[u8]) {
        // `write` devuelve cuántos bytes aceptó, no necesariamente todos: la FIFO se llena y
        // el final de las líneas largas se perdería de forma intermitente.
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
    buf: [u8; 96],
    len: usize,
}

impl Buf {
    const fn new() -> Self {
        Self {
            buf: [0; 96],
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
        // Se copia solo si el fragmento cabe entero, para no partir un carácter multibyte y
        // romper `as_str`. Truncar es preferible a perder la línea completa.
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
