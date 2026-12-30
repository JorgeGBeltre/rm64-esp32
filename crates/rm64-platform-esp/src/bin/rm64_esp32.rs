//! Binario ejecutable principal del juego en la placa ESP32-S3.
//!
//! Conforme a ADR-001, ADR-006, ADR-007, ADR-008, ADR-013, ADR-016 y ADR-017.
//! Arquitectura Dual-Core a 240 MHz con tubería SPSC lock-free y renderizado por software en SRAM.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{compiler_fence, AtomicU32, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::spi::master::Spi;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::usb_serial_jtag::UsbSerialJtag;

use rm64_platform_esp::profiler;
use rm64_render::{Renderer, SoftwareRenderer, RENDERIZADOR_INICIAL};

// Descriptor de aplicación de ESP-IDF.
esp_bootloader_esp_idf::esp_app_desc!();

/// Tamaño de la pila del Core 1.
///
/// # Medido: usa 1 152 bytes
///
/// El núcleo 1 corre la geometría del mundo —mil sesenta triángulos por `draw_mesh`— y el
/// rasterizado de los doce tiles. La marca de agua dice **1 152 bytes**, así que ocho kilobytes
/// dan siete veces de margen.
///
/// Ese número costó dos mediciones falsas antes de salir. Ver [`PATRON_PILA`].
const APP_CORE_STACK_SIZE: usize = 8192;

/// Pila estática para el Core 1 (AppCpu).
static mut APP_CORE_STACK: Stack<APP_CORE_STACK_SIZE> = Stack::new();

/// Patrón con el que se rellena la pila del Core 1 antes de arrancarlo.
///
/// # Para qué: la marca de agua de pila, que lleva todo el proyecto sin medirse
///
/// `bench_placa` avisa desde el primer día de que `sram_pico` es solo el tamaño estático del
/// renderizador y que **falta la marca de agua de la pila**. Con el juego dentro deja de ser un
/// detalle: el núcleo 1 tiene 8 KiB fijos y ahora corre ahí la geometría de mil sesenta
/// triángulos además del rasterizado.
///
/// Desbordar una pila en un `no_std` sin MPU no da un error: **pisa lo que haya al lado**. El
/// síntoma sería una imagen corrupta o un reinicio, y el diagnóstico no apuntaría aquí.
///
/// La técnica es la de siempre: rellenar, dejar correr, y contar cuántas palabras siguen con el
/// patrón. El valor está elegido para no parecerse a un puntero de la placa (`0x3fc…`) ni a cero.
///
/// # Y costó dos mediciones falsas antes de salir
///
/// La primera versión contaba las palabras teñidas **seguidas desde la base**, razonando que la
/// pila crece hacia abajo y lo intacto queda en las direcciones bajas. Pero `esp-hal` escribe el
/// cierre de entrada del segundo núcleo justo ahí (`multi_core.rs:292`), así que el barrido
/// chocaba con él a los pocos bytes y siempre decía «99 % usado».
///
/// Dio ese 99 % con 8 KiB **y con 32 KiB**: 8 192 − 8 132 = 60, y 32 768 − 32 708 = 60. Los
/// mismos sesenta bytes libres con dos tamaños distintos no es una medición, es una constante — y
/// se reportó dos veces como hallazgo crítico antes de que nadie mirara la resta.
///
/// La versión buena cuenta **todas** las palabras teñidas, esté donde esté lo que las pise. Con
/// ella el número real salió a la primera: 1 152 bytes.
const PATRON_PILA: u32 = 0xC0DE_BEEF;

/// Cuánta pila del núcleo 0 se deja sin teñir por debajo del puntero actual.
///
/// El teñido corre desde la base de `.stack` hacia arriba y tiene que parar antes de llegar a lo
/// que se está usando. Lo que hay que cubrir es el marco de `main` en el punto donde se tiñe, que
/// son **672 bytes**; un kilobyte deja margen y lo que se pierde es precisión en la medida, no
/// seguridad.
///
/// (El marco más grande de todo el binario son 2 112 bytes, pero pertenece a una función que aquí
/// todavía no se ha llamado: por debajo del puntero de pila no hay nada que respetar.)
const MARGEN_PILA_CORE0: usize = 1024;

// Los extremos de `.stack`, que pone el script de enlazado de esp-hal. Son símbolos absolutos: lo
// que vale es su DIRECCIÓN, nunca su contenido.
unsafe extern "C" {
    static _stack_end_cpu0: u8;
    static _stack_start_cpu0: u8;

    /// El canario de pila, **que vive DENTRO de `.stack`**, sesenta bytes por encima del fondo.
    ///
    /// # Por qué se nombra aquí, y lo que costó no saberlo
    ///
    /// esp-hal lo coloca ahí a propósito —una pila que crece hacia abajo lo pisa antes de salirse
    /// de su región— y le arma un **punto de ruptura de datos por hardware** en el prólogo de
    /// `main` (`wsr.dbreaka0`). Escribir esos cuatro bytes desde cualquier sitio dispara una
    /// excepción que acaba en `esp-hal/src/exception_handler/mod.rs`.
    ///
    /// El teñido de la pila lo pisaba: empezaba en `_stack_end_cpu0` y subía, así que a la palabra
    /// quince escribía justo encima. La placa se quedaba muda —el manejador de pánico no hablaba
    /// todavía— y el síntoma parecía un cuelgue del segundo núcleo. Tres ejecuciones.
    ///
    /// Comprobar que `_stack_end_cpu0` coincide con el inicio de `.stack` no basta: hay que mirar
    /// también qué hay DENTRO.
    static __stack_chk_guard: u32;
}

/// Cuántas palabras de la pila del núcleo 0 se llegaron a teñir.
///
/// El barrido para bajo el puntero de pila del momento, así que el tamaño de la zona teñida no se
/// conoce hasta que se hace. Guardarlo evita que quien cuenta después use un límite distinto del
/// que se escribió, que daría una marca de agua inventada.
static PALABRAS_TENIDAS_CORE0: AtomicU32 = AtomicU32::new(0);

/// Transferencias de DMA al panel que fallaron, desde el arranque.
///
/// Cualquier valor distinto de cero significa tiles que no llegaron a la pantalla.
static DMA_FALLIDOS: AtomicU32 = AtomicU32::new(0);

/// Ciclos que la geometría pasa DENTRO de `draw_mesh`, sin contar leer el blob.
///
/// La diferencia con el total de la fase es lo que cuesta sacar los vértices de la flash. Sin
/// separarlos, «la geometría cuesta 8 ms» no dice qué hay que arreglar.
static GEOM_DIBUJO: AtomicU32 = AtomicU32::new(0);
/// Ciclos totales de la fase de geometría.
static GEOM_TOTAL: AtomicU32 = AtomicU32::new(0);

/// Cuántos bytes de la pila del Core 1 se han llegado a tocar.
static PILA_APP_USADA: AtomicU32 = AtomicU32::new(0);

/// Renderizador global en BSS.
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// La lista de órdenes de dibujo del frame, que el núcleo 0 escribe y el 1 consume.
///
/// # Por qué vive en `dram2_seg` y no en `.bss` como todo lo demás
///
/// No cabe. `dram_seg` son 341 760 bytes y ya está llena por construcción:
/// `.rwdata_dummy` 5 728 + `.data` 88 344 + `.bss` 217 552 dejan 30 128,
/// y esos 30 128 **son la pila del núcleo 0** — `ld/sections/stack.x` hace
/// `. = ORIGIN(RWDATA) + LENGTH(RWDATA)`, o sea que `.stack` es literalmente lo
/// que sobra. Meter aquí 37 KB dejaría la pila en negativo y el enlace fallaría
/// con «cannot move location counter backwards».
///
/// `dram2_seg` son otros 73 744 bytes que esp-hal expone y que este proyecto no usaba.
///
/// # La sección es NOLOAD: llega sin inicializar
///
/// Nadie pone esta memoria a cero al arrancar, así que hay que escribirla entera antes de leerla.
/// De ahí el `MaybeUninit` y la escritura única en `main`, antes de que exista el segundo núcleo.
#[unsafe(link_section = ".dram2_uninit")]
static mut LISTA: core::mem::MaybeUninit<rm64_assets::DrawList> = core::mem::MaybeUninit::uninit();

/// **El juego.** Mario, objetos, colisión, cámara y nivel.
///
/// # En `.bss` y no en la pila, y no es opcional
///
/// Ronda los 180 KiB, casi todos de `LevelSurfaces`. Construirlo en la pila de `main` dejaría que
/// el compilador materializase una copia temporal del mismo tamaño antes de moverlo, y la pila
/// del núcleo 0 no tiene 360 KiB.
///
/// # Y por qué se rellena campo a campo en vez de asignarlo entero
///
/// `Simulacion::new()` devuelve los 183 KiB **por valor**, y el compilador reserva ese hueco en
/// la pila de quien llama **en el prólogo**, antes de ejecutar una sola línea del cuerpo.
///
/// Eso pasó, y el síntoma fue engañoso: la placa entraba en bucle de arranque **sin imprimir
/// nada**, aunque el primer `writeln!` estuviera veinte líneas antes de construir el juego. El
/// desensamblado lo enseñaba en tres instrucciones —`l32r a8, 0x2cea0` (183 456), `sub`,
/// `movsp`— contra una pila de 56 112 bytes. Reinicio por perro guardián, porque el manejador de
/// pánico se queda girando.
///
/// Aquí se rellena sobre el `static` ya reservado: los tres campos grandes desde constantes
/// —`.rodata`, no pila— y los pequeños por asignación, que entre todos son medio kilobyte.
///
/// El `unsafe` vive aquí y no en `rm64-core`, que es `forbid(unsafe_code)` y va a seguir
/// siéndolo.
static mut JUEGO: core::mem::MaybeUninit<rm64_core::simulacion::Simulacion> =
    core::mem::MaybeUninit::uninit();

/// Si [`JUEGO`] ya está inicializado. Leerlo antes sería leer basura.
static JUEGO_LISTO: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Rellena [`JUEGO`] sin pasar por la pila.
///
/// # Safety
///
/// Solo se puede llamar **una vez** y antes de arrancar el segundo núcleo: escribe cada campo sin
/// leer lo que hubiera, así que llamarla dos veces filtraría lo anterior (aquí nada tiene
/// destructor, pero el razonamiento es el que vale) y llamarla con el otro núcleo en marcha sería
/// una carrera.
unsafe fn inicializa_el_juego() -> &'static mut rm64_core::simulacion::Simulacion {
    use core::ptr::addr_of_mut;
    use rm64_core::collision::{DynamicSurfaces, LevelSurfaces};
    use rm64_core::objects::ObjectPool;

    let p = (*addr_of_mut!(JUEGO)).as_mut_ptr();

    // Los grandes, desde constantes: `write` sobre el puntero del campo no reserva temporal.
    //
    // **Los tres tienen que ser constantes, no llamadas.** `colision_dinamica` usaba
    // `DynamicSurfaces::new()`, y una llamada que devuelve 54 KB los construye en la pila de esta
    // función antes de copiarlos. El prólogo reservaba 54 288 bytes contra los ~20 000 de
    // `.stack`, y la placa se quedaba en bucle de arranque justo después de imprimir «Recursos:».
    addr_of_mut!((*p).level_surfaces).write(LevelSurfaces::VACIAS);
    addr_of_mut!((*p).objects).write(ObjectPool::VACIO);
    addr_of_mut!((*p).colision_dinamica).write(DynamicSurfaces::VACIAS);

    // Los pequeños: 296 + 48 + 192 bytes de temporal entre todos.
    addr_of_mut!((*p).mario).write(rm64_core::mario::MarioState::new(rm64_math::Vec3f::ZERO));
    addr_of_mut!((*p).camera).write(rm64_core::camera::Camera::new());
    addr_of_mut!((*p).level).write(rm64_core::level::ActiveLevel::new(NIVEL));
    addr_of_mut!((*p).rng).write(rm64_core::objects::random::Rng::new(0));
    addr_of_mut!((*p).plataforma_de_mario).write(None);
    addr_of_mut!((*p).frame).write(0);

    JUEGO_LISTO.store(true, core::sync::atomic::Ordering::Release);
    &mut *p
}

/// El juego, si ya está inicializado.
fn juego() -> Option<&'static rm64_core::simulacion::Simulacion> {
    if !JUEGO_LISTO.load(core::sync::atomic::Ordering::Acquire) {
        return None;
    }
    // SAFETY: `JUEGO_LISTO` solo se pone a cierto después de escribir todos los campos, y el
    // `Acquire` de arriba ordena aquellas escrituras contra esta lectura.
    Some(unsafe { (*core::ptr::addr_of!(JUEGO)).assume_init_ref() })
}

/// El área que se carga al arrancar.
///
/// El área inicial al arrancar la consola: Jardines del Castillo de Peach (`CastleGrounds`),
/// área 1, nodo `0x04` (salida de la tubería inicial frente al puente, los árboles, la cascada,
/// la vidriera de Peach y las puertas principales hacia el vestíbulo interior del Castillo).
const NIVEL: rm64_core::level::LevelId = rm64_core::level::LevelId::CastleGrounds;
/// El área dentro del nivel.
const AREA: u8 = 1;
/// El nodo de aparición oficial del inicio de partida en *Super Mario 64*.
const NODO: u8 = 0x04;

/// Driver de pantalla ST77922 QSPI global (placa LCDwiki ES3C35P 3.5" 320×480), con GDMA.
static mut LCD_DRIVER: Option<rm64_platform_esp::display::St77922QspiDma<'static>> = None;

/// Descriptores GDMA del anillo circular de audio `I2S0` (`ES8311`).
static mut AUDIO_DMA_DESCRIPTORES: [esp_hal::dma::DmaDescriptor;
    rm64_platform_esp::audio_es8311::AUDIO_DESCRIPTORS] =
    [esp_hal::dma::DmaDescriptor::EMPTY; rm64_platform_esp::audio_es8311::AUDIO_DESCRIPTORS];

/// Búfer circular PCM estéreo de `8 192 B` (`85,3 ms` a `24 kHz`) en `.dram2_uninit` (`0 B` de
/// `dram_seg` / pila de Core 0). `AudioEs8311::init` lo pone a cero antes de arrancar `I2S0`.
#[unsafe(link_section = ".dram2_uninit")]
static mut AUDIO_DMA_BUFFER: rm64_platform_esp::audio_es8311::AudioDmaBuffer =
    rm64_platform_esp::audio_es8311::AudioDmaBuffer(
        [0; rm64_platform_esp::audio_es8311::AUDIO_DMA_BYTES],
    );

/// Carga la tabla de particiones y la sesión de guardado en un marco de pila aislado para que
/// los búferes temporales de `4 KiB` se liberen antes de teñir la marca de agua de Core 0.
#[inline(never)]
fn inicializa_guardado(
    flash: esp_hal::peripherals::FLASH<'static>,
) -> (
    Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    rm64_core::save::SaveSession,
    Option<rm64_platform_esp::save_flash::SetupError>,
) {
    match rm64_platform_esp::save_flash::FlashSave::new(flash) {
        Ok(mut fs) => match rm64_core::save::SaveSession::load(&mut fs) {
            Ok(sesion) => (Some(fs), sesion, None),
            Err(_) => (Some(fs), rm64_core::save::SaveSession::new(), None),
        },
        Err(err) => (None, rm64_core::save::SaveSession::new(), Some(err)),
    }
}

/// Vuelca los cambios pendientes de la partida en la partición `savegame` usando un marco de pila
/// separado del lazo caliente de Core 0.
#[inline(never)]
fn volcar_guardado(
    flash_save: &mut Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    sesion: &mut rm64_core::save::SaveSession,
    guardados_ok: &mut u32,
) -> Option<Result<Option<rm64_core::save::SaveReport>, esp_storage::FlashStorageError>> {
    let fs = flash_save.as_mut()?;
    let res = sesion.flush(fs);
    if matches!(res, Ok(Some(_))) {
        *guardados_ok = guardados_ok.wrapping_add(1);
    }
    Some(res)
}

/// Descriptores y memoria del DMA del panel.
///
/// # Estáticos y no locales, a propósito
///
/// El DMA lee de aquí mientras la CPU sigue, así que la memoria tiene que sobrevivir a la
/// función que lanza la transferencia. Y van declarados en el binario y no escondidos dentro
/// del driver para que sus 25 600 bytes **se vean en el mapa de memoria**: es el precio de la
/// expansión 2× + rotación 90° a retrato `320×480`.
static mut DMA_DESCRIPTORES: [esp_hal::dma::DmaDescriptor;
    rm64_platform_esp::display::st77922_qspi::DESCRIPTORES * 2] =
    [esp_hal::dma::DmaDescriptor::EMPTY;
        rm64_platform_esp::display::st77922_qspi::DESCRIPTORES * 2];
/// El búfer del DMA, alineado a cuatro y fuera de `dram_seg`.
///
/// # Por qué el envoltorio de alineación
///
/// `[u8; N]` se alinea a uno. En `.bss` caía alineado por casualidad, detrás de otra cosa que sí
/// lo estaba; en una sección propia esa casualidad desaparece. El GDMA quiere la dirección
/// alineada a palabra y un búfer desalineado no da error: da píxeles corridos.
#[repr(C, align(4))]
struct BufferDma([u8; rm64_platform_esp::display::st77922_qspi::BYTES_TOTALES]);

/// Los 25 600 bytes del búfer, en `dram2_seg`.
///
/// # Por qué se muda
///
/// Para devolverle a la pila del núcleo 0 el sitio que ocupaba, y con él subir
/// `MAX_VISIBLE_TRIS`. `.stack` es lo que sobra de `dram_seg` después de `.data` y `.bss`
/// (`ld/sections/stack.x`), así que sacar de `.bss` estos 25 600 bytes es sacarlos de la nada.
///
/// `dram2_seg` es SRAM interna igual que `dram_seg` —el GDMA llega a las dos—, y ahí quedaban
/// 36 612 bytes libres después de la `DrawList`.
///
/// # La sección es NOLOAD y aquí da igual
///
/// Llega con basura, y para un `[u8; N]` cualquier patrón de bits es un valor válido. El driver
/// escribe el tile entero antes de mandarlo, así que nadie lee nada que no haya escrito.
#[unsafe(link_section = ".dram2_uninit")]
static mut DMA_BUFFER_ALINEADO: BufferDma =
    BufferDma([0; rm64_platform_esp::display::st77922_qspi::BYTES_TOTALES]);

/// El número de frame que el núcleo 0 ha dejado listo para dibujar.
///
/// # Sustituye a la cola SPSC de `DrawList`, y el motivo es de memoria
///
/// `DualCoreFrameQueue` guarda **dos** `DrawList` de 37 KiB: 74 KiB de SRAM para pasar entre
/// núcleos una lista que, desde que el mundo se dibuja desde la colisión compilada, no lleva
/// nada. Con el juego dentro, el enlazador lo dijo sin rodeos: *cannot move location counter
/// backwards*, 17 356 bytes de más en DRAM.
///
/// Lo que de verdad hay que pasar entre núcleos es **cuándo** el frame está listo, y eso son
/// cuatro bytes. El estado del juego se comparte por referencia: `JUEGO` lo escribe el núcleo 0 y
/// lo lee el 1, ordenados por el `Release`/`Acquire` de este contador.
///
/// La cola sigue existiendo en `rm64_platform_esp::spsc` para cuando haya mallas de verdad que
/// pasar; lo que no tiene sentido es pagarla mientras van vacías.
static FRAME_LISTO: AtomicU32 = AtomicU32::new(0);
/// El número de frame que el núcleo 1 ha terminado de dibujar.
static FRAME_HECHO: AtomicU32 = AtomicU32::new(0);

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
/// Ciclos de rasterizado puro del ultimo frame, SIN el volcado al panel.
static CORE1_SOLO_RASTER: AtomicU32 = AtomicU32::new(0);
/// Ciclos que cuesta volcar los doce tiles al panel.
static CORE1_PANEL: AtomicU32 = AtomicU32::new(0);

/// Cuántos triángulos del área no cupieron en la lista del renderizador.
///
/// Distinto de cero significa **agujeros en el mundo**: geometría que existe y no se dibuja. Es
/// un dato de presupuesto y sale por la UART, no un error del que recuperarse.
static TRIS_PERDIDOS: AtomicU32 = AtomicU32::new(0);

/// Cuántas órdenes de dibujo llevaba la lista del frame.
///
/// Se publica aparte de los triángulos porque los dos topes son distintos y fallan distinto:
/// `DrawList::CAPACITY` corta piezas enteras —un objeto que desaparece— y `MAX_VISIBLE_TRIS`
/// corta triángulos sueltos, que salen como agujeros.
static ORDENES: AtomicU32 = AtomicU32::new(0);

/// Parejas triángulo-tile que no cupieron en el bin de su tile.
///
/// Tercer tope del frame, y el único que se descartaba en silencio hasta que se le puso contador.
/// Deja un agujero en un rectángulo de 80×40 concreto, no repartido por la imagen.
static BINS_DESBORDADOS: AtomicU32 = AtomicU32::new(0);

/// Hasta dónde ha llegado el núcleo 1 en el frame que está haciendo.
///
/// # Para qué: la barrera no dice nada cuando falla
///
/// El núcleo 0 espera `FRAME_HECHO` girando, y si el otro no la publica se queda ahí para
/// siempre **sin imprimir**: la telemetría va después de la barrera. El síntoma es la placa muda,
/// y es el mismo tanto si el núcleo 1 se colgó como si entró en pánico como si nunca arrancó.
///
/// Con esto, el núcleo 0 puede decir en qué punto exacto se quedó el otro. Ver [`etapa`].
static CORE1_ETAPA: AtomicU32 = AtomicU32::new(ETAPA_SIN_ARRANCAR);

/// El núcleo 1 no ha ejecutado ni una instrucción de `app_core_main`.
const ETAPA_SIN_ARRANCAR: u32 = 0;

/// Qué significa cada valor de [`CORE1_ETAPA`], para el volcado.
const fn etapa(n: u32) -> &'static str {
    match n {
        ETAPA_SIN_ARRANCAR => "no arranco",
        1 => "en el bucle, esperando frame",
        2 => "tomando renderizador y panel",
        3 => "dentro de dibuja_el_mundo",
        4 => "rasterizando tiles",
        5 => "cerrando el DMA del panel",
        _ => "publicando el frame",
    }
}

/// Cuántos ciclos espera el núcleo 0 en la barrera antes de dar el frame por perdido.
///
/// A 240 MHz son dos segundos. El frame más lento medido son 29 ms, así que el margen es de casi
/// setenta veces: si se agota, no es lentitud.
const CICLOS_ESPERA_BARRERA: u32 = 480_000_000;

/// Mete en el renderizador la geometría de colisión del área y a Mario.
///
/// # Se sigue dibujando la colisión aunque las mallas ya estén en la placa
///
/// `assets.bin` ya viaja en la flash (`rm64_platform_esp::assets_flash`) y el área instancia sus
/// objetos, pero el dibujo todavía va por aquí y no por `DrawList` + `Renderer::draw`. El motivo
/// es de presupuesto, no de cableado: la escena con mallas son ~12 000 triángulos contra los
/// `MAX_VISIBLE_TRIS = 1200` del rasterizador, así que cambiar el dibujo hoy da un mundo con
/// agujeros. Se cambia cuando el presupuesto lo aguante.
///
/// Lo que se dibuja mientras tanto es la colisión, que va compilada dentro del binario y no es lo
/// mismo que el juego — ver `rm64_core::simulacion::color_de_superficie`.
fn dibuja_el_mundo(
    r: &mut SoftwareRenderer,
    juego: &rm64_core::simulacion::Simulacion,
    lista: &rm64_assets::DrawList,
) {
    use rm64_math::Mat4;

    // La cámara del juego, no una órbita de bench.
    let vista = Mat4::look_at(juego.camera.pos, juego.camera.focus, 0);
    let proy = Mat4::perspective(
        45.0,
        rm64_render::geometry::WIDTH as f32 / rm64_render::geometry::HEIGHT as f32,
        100.0,
        20_000.0,
        1.0,
    );

    // **`set_view_and_projection`, no `set_view_projection`.**
    //
    // El renderizador necesita la vista SUELTA para dos cosas que el producto ya hecho no permite
    // deshacer: ordenar de delante hacia atrás —la clave del ordenado es la profundidad en
    // cámara— y construir la matriz de billboard, que se hace *desde* la de cámara descartando su
    // orientación. Pasando solo el producto, el orden de dibujo sale arbitrario y las monedas,
    // que son cuadrados planos, aparecen de canto.
    r.set_view_and_projection(vista, proy);

    let t_dibujo = profiler::ccount();
    r.begin_frame();
    r.draw(lista);
    GEOM_DIBUJO.store(profiler::cycles_since(t_dibujo), Ordering::Relaxed);

    // **Perdidos son los que la lista no admitió, no los que se descartaron.**
    //
    // Esto contaba `enviados − entraron`, y dio 507 sobre 1 060: parecía que la mitad del mundo
    // no cabía. No era eso. La resta incluía los 503 triángulos que el descarte de caras traseras
    // había tirado a propósito, que es trabajo ahorrado y no geometría perdida.
    //
    // Lo que de verdad es una pérdida lo cuenta el renderizador en `dropped`: triángulos que
    // llegaron a `push_triangle` con la lista llena. Eso sí son agujeros, y **hoy son muchos**:
    // medido en PC, Bob área 1 pide 5 831 triángulos contra los que caben. Ver `medir-dibujo`.
    TRIS_PERDIDOS.store(r.stats().dropped as u32, Ordering::Relaxed);
    ORDENES.store(lista.cmds().len() as u32, Ordering::Relaxed);
    BINS_DESBORDADOS.store(r.stats().bins_desbordados, Ordering::Relaxed);
}

/// Cuántos bytes de la pila del núcleo 1 se han llegado a tocar.
///
/// Cuenta **todas** las palabras que siguen teñidas, no las seguidas desde la base: esp-hal
/// escribe el cierre de entrada del segundo núcleo justo en la base, y contar desde ahí daba
/// «99 %» con cualquier tamaño de pila. Ver [`PATRON_PILA`].
///
/// Se llama desde dos sitios —la telemetría periódica y el aviso de barrera agotada—, y por eso
/// vive aquí en vez de estar escrito en línea.
fn pila_app_usada() -> u32 {
    // SAFETY: solo se lee memoria propia del programa, palabra a palabra y dentro del array.
    let libre = unsafe {
        let base = core::ptr::addr_of!(APP_CORE_STACK).cast::<u32>();
        let mut n = 0;
        for i in 0..APP_CORE_STACK_SIZE / 4 {
            if base.add(i).read_volatile() == PATRON_PILA {
                n += 1;
            }
        }
        n * 4
    };
    (APP_CORE_STACK_SIZE - libre) as u32
}

/// Función de entrada principal del Core 1 (AppCpu) para el rasterizador.
fn app_core_main() {
    let mut ultimo = 0_u32;
    CORE1_ETAPA.store(1, Ordering::Relaxed);

    loop {
        let marca = FRAME_LISTO.load(Ordering::Acquire);
        if marca != ultimo {
            CORE1_ETAPA.store(2, Ordering::Relaxed);
            let t0 = profiler::ccount();

            let render_ref = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
            let lcd_ref = unsafe { &mut *core::ptr::addr_of_mut!(LCD_DRIVER) };

            if let Some(lcd) = lcd_ref.as_mut() {
                render_ref.set_backface_culling(true);
                render_ref.set_early_z(true);

                // **La geometría del mundo, no el muro del bench.**
                //
                // Antes, cuando la lista de dibujo llegaba vacía —que era siempre, porque nadie
                // simulaba nada— se caía a un respaldo que pintaba la escena de medición. Eso
                // hacía que la placa pareciera funcionar mientras no corría ni un frame de juego.
                //
                // Ese respaldo ya no existe. Si el mundo no está cargado no se dibuja nada, y una
                // pantalla negra es información: dice que el área no cargó.
                //
                // SAFETY: préstamo compartido. El núcleo 0 solo escribe `JUEGO` antes de publicar
                // `FRAME_LISTO`, y esta lectura va después del `Acquire` sobre ese mismo dato.
                if let Some(juego) = juego() {
                    let (cielo_arriba, cielo_abajo) = juego.level.level.sky_gradient();
                    render_ref.set_sky_gradient(cielo_arriba, cielo_abajo);
                    render_ref.set_skybox(
                        juego.level.level.skybox_for_area(juego.level.area_index),
                        juego.camera.yaw.0,
                        juego.camera.sky_pitch(),
                    );
                    let t_geom = profiler::ccount();
                    // SAFETY: préstamo compartido de la lista. El núcleo 0 la escribe entera
                    // antes de publicar `FRAME_LISTO` con `Release`, y esta lectura va después
                    // del `Acquire` sobre esa misma marca. Está inicializada desde `main`.
                    CORE1_ETAPA.store(3, Ordering::Relaxed);
                    let lista = unsafe { (*core::ptr::addr_of!(LISTA)).assume_init_ref() };
                    dibuja_el_mundo(render_ref, juego, lista);
                    CORE1_ETAPA.store(4, Ordering::Relaxed);
                    GEOM_TOTAL.store(profiler::cycles_since(t_geom), Ordering::Relaxed);
                }

                let mut worst_c = 0u32;
                let mut worst_idx = 0u8;

                // **El rasterizado y el volcado al panel se miden POR SEPARADO.**
                //
                // Iban juntos dentro del mismo cronómetro, y eso escondió lo importante: el
                // frame salía a 50 M ciclos y parecía que rasterizar costaba 8 528 ciclos por
                // píxel, ochenta veces peor que los 102 que mide `bench_placa` sobre la misma
                // máquina. No era el rasterizador.
                //
                // `draw_tile_2x` mueve 12 800 píxeles por tile a GPIO golpeado a mano. Doce
                // tiles son 153 600 píxeles, y cada uno son varias escrituras de registro. Con
                // los dos costes sumados en un solo número no había forma de verlo.
                let mut ciclos_raster = 0u32;
                let mut ciclos_panel = 0u32;

                for tile_idx in 0..12 {
                    let tile_t0 = profiler::ccount();
                    // UNA sola rasterización. `render_tile` también rasteriza —delega en
                    // `render_tile_contado`—, así que llamar a las dos hacía el trabajo dos
                    // veces sobre el 98,9 % del coste del frame. `tile_buffer()` devuelve lo ya
                    // pintado sin repetirlo.
                    render_ref.render_tile_contado(tile_idx);
                    let t_panel = profiler::ccount();
                    ciclos_raster += profiler::cycles_since(tile_t0);

                    // **Un DMA que falla no se ignora.** Si la transferencia no llega, el panel
                    // conserva lo que hubiera del frame anterior en esa zona, y eso se ve como
                    // una imagen medio congelada sin ninguna pista de por qué.
                    if !lcd.draw_tile_2x(tile_idx, &render_ref.tile_buffer().color) {
                        DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                    }
                    ciclos_panel += profiler::cycles_since(t_panel);

                    let tile_c = profiler::cycles_since(tile_t0);
                    if tile_c > worst_c {
                        worst_c = tile_c;
                        worst_idx = tile_idx as u8;
                    }
                }

                // **Cerrar la última transferencia antes de medir el frame.**
                //
                // Con el DMA solapado, `draw_tile_2x` vuelve con el último trozo todavía
                // viajando. Dos motivos para esperarlo aquí:
                //
                // 1. **Corrección.** Si el frame siguiente empezara a rasterizar y a expandir sin
                //    esperar, escribiría encima de bytes que el DMA aún está leyendo, y el
                //    síntoma serían tiles con dos frames mezclados — que parece un fallo de
                //    rasterizado.
                // 2. **Honestidad del número.** Ese tiempo es del frame. Medirlo después de
                //    `elapsed` lo dejaría fuera y el frame saldría más corto de lo que dura.
                let t_ultimo_panel = profiler::ccount();
                if !lcd.termina() {
                    DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                }
                ciclos_panel += profiler::cycles_since(t_ultimo_panel);

                let elapsed = profiler::cycles_since(t0);
                let stats = render_ref.stats();

                CORE1_RASTER_CYCLES.store(elapsed, Ordering::Relaxed);
                CORE1_WRITTEN_PIXELS.store(stats.pixels as u32, Ordering::Relaxed);
                CORE1_COVERED_PIXELS.store(stats.pixels_covered as u32, Ordering::Relaxed);
                CORE1_RASTERIZED_TRIS.store(stats.triangles as u32, Ordering::Relaxed);
                CORE1_CULLED_TRIS.store(stats.culled_backface as u32, Ordering::Relaxed);
                CORE1_FRUSTUM_TRIS.store(stats.culled_frustum as u32, Ordering::Relaxed);
                CORE1_WORST_TILE_CYCLES.store(worst_c, Ordering::Relaxed);
                CORE1_SOLO_RASTER.store(ciclos_raster, Ordering::Relaxed);
                CORE1_PANEL.store(ciclos_panel, Ordering::Relaxed);
                CORE1_WORST_TILE_IDX.store(worst_idx, Ordering::Relaxed);
            }

            CORE1_ETAPA.store(6, Ordering::Relaxed);
            ultimo = marca;
            FRAME_HECHO.store(marca, Ordering::Release);
        } else {
            core::hint::spin_loop();
        }
        compiler_fence(Ordering::SeqCst);
    }
}

/// Consola serie espejo sobre `UART0` (`GPIO43`/`GPIO44`) y `USB_SERIAL_JTAG` (USB-C nativo).
///
/// En la placa ES3C35P el conector USB-C va directo al periférico `USB_SERIAL_JTAG` del ESP32-S3
/// (sin puente CH340 externo). La salida por USB usa escritura **no bloqueante** para que el juego
/// corra a máxima velocidad aunque no haya ningún terminal abierto drenando el endpoint CDC.
struct ConsolaSerie<'d> {
    uart0: Uart<'d, esp_hal::Blocking>,
    usb: UsbSerialJtag<'d, esp_hal::Blocking>,
    usb_activo: bool,
}

impl ConsolaSerie<'_> {
    /// Drena sin bloquear los bytes disponibles tanto de `UART0` como de `USB_SERIAL_JTAG`.
    fn lee_no_bloqueante(&mut self, destino: &mut [u8]) -> usize {
        let mut total = self.uart0.read_buffered(destino).unwrap_or(0);
        while total < destino.len() {
            if let Ok(b) = self.usb.read_byte() {
                destino[total] = b;
                total += 1;
                self.usb_activo = true;
            } else {
                break;
            }
        }
        total
    }

    /// Reactiva el intento de vaciado USB al inicio de cada bloque periódico de telemetría.
    fn rearmar_usb(&mut self) {
        self.usb_activo = true;
    }
}

impl core::fmt::Write for ConsolaSerie<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        /// Espera máxima (~2 ms a 240 MHz = 2 tramas USB Full-Speed) para que el host drene un
        /// paquete CDC de 64 B. Si expira, no hay monitor abierto y se desactiva `usb_activo` en
        /// el resto de la ráfaga para no frenar el bucle de juego.
        const TOPE_CICLOS_USB: u32 = 480_000;

        let _ = self.uart0.write_str(s);
        if !self.usb_activo {
            return Ok(());
        }

        for &b in s.as_bytes() {
            if self.usb.write_byte_nb(b).is_err() {
                let _ = self.usb.flush_tx_nb();
                let t0 = profiler::ccount();
                loop {
                    if self.usb.write_byte_nb(b).is_ok() {
                        break;
                    }
                    if profiler::cycles_since(t0) > TOPE_CICLOS_USB {
                        self.usb_activo = false;
                        return Ok(());
                    }
                    core::hint::spin_loop();
                }
            }
        }
        let _ = self.usb.flush_tx_nb();
        Ok(())
    }
}

#[main]
fn main() -> ! {
    // 1. Inicialización del chip a la frecuencia máxima (240 MHz) (ADR-018)
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);

    // 2. Consola dual: UART0 (GPIO43/GPIO44) + USB_SERIAL_JTAG nativo (conector USB-C de ES3C35P).
    let uart0 = Uart::new(peripherals.UART0, UartConfig::default())
        .expect("la configuración por defecto de UART siempre es válida")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);
    let usb = UsbSerialJtag::new(peripherals.USB_DEVICE);
    let mut uart0 = ConsolaSerie {
        uart0,
        usb,
        usb_activo: true,
    };
    let _ = writeln!(
        uart0,
        "\r\n=== RM64 ESP32-S3 Bare-Metal Runtime (Dual-Core ADR-017) ==="
    );
    let _ = writeln!(
        uart0,
        "CPU Clock: 240 MHz | RAM: 512 KB Internal SRAM | Placa: ES3C35P (3.5\" 320x480)"
    );

    // 3. Inicialización del Driver LCD ST77922 por Quad-SPI (SPI2 + GDMA)
    let _ = writeln!(
        uart0,
        "Inicializando ST77922 LCD Driver (QSPI 40 MHz: CS=10, CLK=12, D0..D3=11/13/14/9, BL=41)..."
    );
    let mut delay = esp_hal::delay::Delay::new();

    // Liberar el reset del controlador táctil (`TP_RST = GPIO48`, activo en BAJO) ANTES de
    // levantar el LCD y el bus `I2C0`: en arranque en frío el ST7123 retiene `SDA` (`GPIO38`) si
    // permanece en reset, y mientras el LCD inicializa (~150 ms) el táctil completa de sobra sus
    // 30 ms de estabilización.
    let mut tp_rst = esp_hal::gpio::Output::new(
        peripherals.GPIO48,
        esp_hal::gpio::Level::Low,
        esp_hal::gpio::OutputConfig::default(),
    );
    delay.delay_millis(10);
    tp_rst.set_high();

    // Retroiluminación en GPIO41 (activa en ALTO): arranca apagada hasta limpiar la GRAM.
    let bl = esp_hal::gpio::Output::new(
        peripherals.GPIO41,
        esp_hal::gpio::Level::Low,
        esp_hal::gpio::OutputConfig::default(),
    );

    let spi = match Spi::new(
        peripherals.SPI2,
        rm64_platform_esp::display::St77922QspiDma::config(),
    ) {
        Ok(x) => x,
        Err(e) => {
            let _ = writeln!(uart0, "FALLO: no se pudo configurar SPI2 QSPI: {e:?}");
            loop {
                core::hint::spin_loop();
            }
        }
    };

    let spi_dma = spi
        .with_sck(peripherals.GPIO12)
        .with_cs(peripherals.GPIO10)
        .with_sio0(peripherals.GPIO11)
        .with_sio1(peripherals.GPIO13)
        .with_sio2(peripherals.GPIO14)
        .with_sio3(peripherals.GPIO9)
        .with_dma(peripherals.DMA_CH0);

    // SAFETY: se toman una vez, aquí, y no los nombra nadie más.
    let descriptores = unsafe { &mut *core::ptr::addr_of_mut!(DMA_DESCRIPTORES) };
    let memoria = unsafe { &mut (*core::ptr::addr_of_mut!(DMA_BUFFER_ALINEADO)).0 };

    let mut lcd_driver =
        match rm64_platform_esp::display::St77922QspiDma::new(spi_dma, bl, descriptores, memoria) {
            Ok(x) => x,
            Err(e) => {
                let _ = writeln!(uart0, "FALLO: el bufer de DMA no vale: {e:?}");
                loop {
                    core::hint::spin_loop();
                }
            }
        };

    lcd_driver.init(&mut delay);
    let _ = writeln!(uart0, "ST77922 por SPI2 QSPI + GDMA inicializado.");

    unsafe {
        LCD_DRIVER = Some(lcd_driver);
    }
    // 3 bis. **Los recursos.** Van incrustados en `.rodata`, o sea en la flash mapeada; esto
    // no copia nada, solo comprueba la cabecera.
    //
    // Se vuelca antes de tocar el mundo porque los tres modos de fallo se distinguen por lo
    // que sale aquí: si la placa no llega a imprimir esta línea, no es el blob — es que el
    // gestor de arranque no ha mapeado los 2,8 MB de DROM. Si la imprime y dice FALLO, es la
    // alineación o la magia. Y si imprime números buenos pero luego el área carga 0 objetos,
    // es la tabla de apariciones.
    let archivo = rm64_platform_esp::assets_flash::archivo();
    match &archivo {
        Some(a) => {
            let h = a.header();
            let _ = writeln!(
                uart0,
                "Recursos: {} B, v{} | {} verts, {} indices, {} mallas, {} modelos, {} apariciones | {} texturas, {} skyboxes",
                rm64_platform_esp::assets_flash::bytes().len(),
                h.version,
                h.vertices_count,
                h.indices_count,
                h.meshes_count,
                h.models_count,
                h.spawns_count,
                h.tex_defs_count,
                h.skyboxes_count
            );
        }
        None => {
            let _ = writeln!(
                uart0,
                "FALLO: assets.bin no analiza (magia o alineacion). Se sigue sin mallas."
            );
        }
    }

    // La lista de dibujo vive en `.dram2_uninit`, que es NOLOAD: nadie la ha puesto a cero. Esta
    // escritura es la que hace válido cualquier préstamo posterior, y por eso va antes de que
    // exista el segundo núcleo.
    //
    // **Por copia desde `.rodata`, no construyéndola aquí.** Escribir
    // `(*p).write(DrawList::new())` parece lo mismo y no lo es: el valor de treinta y siete
    // kilobytes se materializa primero en la pila de `main` y luego se copia. Con eso el prólogo
    // de `main` pasó a reservar **74 192 bytes** contra los 19 724 de `.stack`, y la placa entró
    // en bucle de arranque sin llegar a imprimir una sola línea — `rst:0x10 (RTCWDT_RTC_RST)`,
    // el perro guardián, porque desbordar la pila no da error: pisa lo de al lado.
    //
    // Es el mismo fallo que los 183 KB de `Simulacion` de `inicializa_el_juego`, y la misma cura:
    // el valor vive en flash y llega por `copy_nonoverlapping`, que es un memcpy sin intermediario.
    //
    // SAFETY: una sola vez, el segundo núcleo todavía no existe, y origen y destino no se solapan
    // —uno está en `.rodata` mapeada en flash y el otro en `dram2_seg`.
    unsafe {
        static LISTA_VACIA: rm64_assets::DrawList = rm64_assets::DrawList::new();
        core::ptr::copy_nonoverlapping(
            core::ptr::addr_of!(LISTA_VACIA),
            core::ptr::addr_of_mut!(LISTA).cast::<rm64_assets::DrawList>(),
            1,
        );
    }

    // Y los recursos al renderizador, que es de donde `draw` saca las mallas.
    //
    // SAFETY: el segundo núcleo todavía no existe.
    if let Some(a) = archivo {
        unsafe {
            (*core::ptr::addr_of_mut!(RENDER)).set_assets(a);
        }
    }

    // 3 ter. **El mundo.** Antes de arrancar el segundo núcleo, que solo lo lee.
    //
    // SAFETY: una sola vez, y el segundo núcleo todavía no existe.
    let mundo = unsafe { inicializa_el_juego() };
    let (superficies, objetos) = mundo.entrar_en_area(NIVEL, AREA, archivo.as_ref());
    let colocado = mundo.colocar_a_mario(NIVEL, AREA, NODO);

    let _ = writeln!(
        uart0,
        "Area cargada: {superficies} superficies, {objetos} objetos, Mario colocado: {colocado}"
    );
    // **Cero superficies no es un mundo vacío: es un mundo que no está.** Se dice en voz alta
    // porque el síntoma —Mario cayendo para siempre sobre una pantalla negra— no lo explica.
    if superficies == 0 {
        let _ = writeln!(uart0, "FALLO: el area no cargo. Falta el blob de colision?");
    }
    if !colocado {
        let _ = writeln!(
            uart0,
            "AVISO: Mario no tiene punto de aparicion; arranca en el origen y puede estar cayendo."
        );
    }

    // 3 quater. Persistencia en flash (`savegame`), audio `ES8311` (`I2S0` + `I2C0 0x18`) y
    // panel táctil capacitivo `ST77922`/`ST7123` (`I2C0 0x55`).
    let (mut flash_save, mut save_session, err_save) = inicializa_guardado(peripherals.FLASH);
    match (&flash_save, err_save) {
        (Some(fs), _) => {
            let _ = writeln!(
                uart0,
                "Guardado FlashSave: particion 'savegame' en {:#08x} ({} B) | estrellas cargadas: {}",
                fs.addr(),
                fs.len(),
                save_session.file().total_stars()
            );
        }
        (None, Some(e)) => {
            let _ = writeln!(
                uart0,
                "AVISO: guardado en flash no disponible ({e:?}); la partida vive en RAM."
            );
        }
        (None, None) => {}
    }

    let i2c_cfg = esp_hal::i2c::master::Config::default()
        .with_frequency(esp_hal::time::Rate::from_khz(400))
        .with_software_timeout(esp_hal::i2c::master::SoftwareTimeout::Transaction(
            esp_hal::time::Duration::from_millis(5),
        ));

    let (mut audio_hw, mut touch_hw) =
        match esp_hal::i2c::master::I2c::new(peripherals.I2C0, i2c_cfg) {
            Ok(i2c_raw) => {
                let mut i2c0 = i2c_raw
                    .with_sda(peripherals.GPIO38)
                    .with_scl(peripherals.GPIO39);

                // Pin SHUTDOWN del amplificador SC8002B en GPIO1 (activo en BAJO; arranca en ALTO = mudo).
                let pa_shutdown = esp_hal::gpio::Output::new(
                    peripherals.GPIO1,
                    esp_hal::gpio::Level::High,
                    esp_hal::gpio::OutputConfig::default(),
                );
                // SAFETY: referencias únicas tomadas una sola vez antes de arrancar Core 1.
                let audio_desc = unsafe { &mut *core::ptr::addr_of_mut!(AUDIO_DMA_DESCRIPTORES) };
                let audio_buf = unsafe { &mut *core::ptr::addr_of_mut!(AUDIO_DMA_BUFFER) };

                let audio = match rm64_platform_esp::audio_es8311::AudioEs8311::init(
                    peripherals.I2S0,
                    peripherals.DMA_CH1,
                    peripherals.GPIO17,
                    peripherals.GPIO18,
                    peripherals.GPIO21,
                    peripherals.GPIO15,
                    pa_shutdown,
                    audio_desc,
                    audio_buf,
                    &mut i2c0,
                    &mut delay,
                ) {
                    Ok(a) => {
                        let _ = writeln!(
                        uart0,
                        "Audio I2S0 + ES8311 (0x18, 24 kHz estereo): codec={} | PA GPIO1 activo",
                        if a.is_codec_present() { "OK" } else { "AUSENTE" }
                    );
                        Some(a)
                    }
                    Err(e) => {
                        let _ = writeln!(uart0, "AVISO: no se pudo iniciar I2S0 audio: {e:?}");
                        None
                    }
                };

                let touch = rm64_platform_esp::input::TouchSt77922::new(i2c0, tp_rst);
                let _ = writeln!(
                    uart0,
                    "Tactil ST77922/ST7123 (I2C0 0x55, SDA=38, SCL=39, RST=48): {}",
                    if touch.is_present() {
                        "OK"
                    } else {
                        "NO DETECTADO"
                    }
                );
                (audio, Some(touch))
            }
            Err(e) => {
                let _ = writeln!(uart0, "AVISO: no se pudo configurar I2C0 (38/39): {e:?}");
                (None, None)
            }
        };

    let mut audio_engine = rm64_core::audio::AudioEngine::with_sample_rate(
        rm64_platform_esp::audio_es8311::AUDIO_SAMPLE_RATE_HZ,
    );
    audio_engine.play_music(rm64_core::audio::MusicTrack::for_level(NIVEL));
    if let Some(a) = audio_hw.as_mut() {
        a.pump(&mut audio_engine);
    }

    // Controles táctiles y serie impresos al arrancar.
    let _ = writeln!(
        uart0,
        "\r\nControles activos (Tactil capacitivo multitactil + Consola USB/UART):\r\n\
         \x20 [Tactil] Mitad izq.: stick analogico flotante | Banda sup.: START (Pausa / 20 Cursos)\r\n\
         \x20 [Tactil] Der. abajo: Z / B / A (Salto)        | Der. media: Camara C-Izq / C-Arr / C-Der\r\n\
         \x20 [Serie]  WASD stick | ESPACIO/J A | K B | L Z | P Start | TFGH Camara C\r\n"
    );

    let _ = writeln!(uart0, "Poniendo en marcha tubería Dual-Core (Fase 2A)...");

    // 4. Puesta en marcha del segundo núcleo (Core 1 / AppCpu) para el rasterizador (ADR-017)
    // **Teñir también la pila del núcleo 0**, que es de donde hay que sacar la memoria si
    // `MAX_VISIBLE_TRIS` tiene que subir: subirlo encoge `.stack`, porque el enlazador le da lo
    // que sobra de `dram_seg` y nada más. Sin este número, subirlo es apostar el arranque.
    //
    // Se tiñe desde la base hacia arriba y se para **muy por debajo del puntero de pila actual**,
    // porque lo que hay entre el SP y la cima es el marco de esta misma función y el camino que
    // llevó hasta aquí: pisarlo sería volver de `main` a una dirección inventada.
    //
    // SAFETY: se escribe solo la parte de `.stack` que queda por debajo del SP menos un margen,
    // que por construcción nadie está usando en este instante.
    unsafe {
        let sp: usize;
        core::arch::asm!("mov {}, a1", out(reg) sp, options(nomem, nostack, preserves_flags));
        // **Justo por encima del canario, no desde el fondo de `.stack`.** Ver
        // [`__stack_chk_guard`]: el fondo lleva dentro los cuatro bytes vigilados por hardware, y
        // escribirlos dispara una excepción. Se pierden esos bytes de precisión en la medida, que
        // además no valen nada: si la pila llegara hasta ahí ya estaría desbordada.
        let base = core::ptr::addr_of!(__stack_chk_guard).add(1).cast_mut();
        let tope = (sp - MARGEN_PILA_CORE0) & !3;
        let mut p = base;
        let mut palabras = 0_u32;
        while (p as usize) < tope {
            p.write_volatile(PATRON_PILA);
            p = p.add(1);
            palabras += 1;
        }
        PALABRAS_TENIDAS_CORE0.store(palabras, Ordering::Relaxed);
    }

    // **Teñir la pila antes de que nadie la use.** Ver `PATRON_PILA`.
    //
    // SAFETY: el segundo núcleo todavía no existe, así que esta memoria no la nombra nadie más.
    // Se escribe como palabras porque es como se va a leer después.
    unsafe {
        let base = core::ptr::addr_of_mut!(APP_CORE_STACK).cast::<u32>();
        for i in 0..(APP_CORE_STACK_SIZE / 4) {
            base.add(i).write_volatile(PATRON_PILA);
        }
    }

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

    // 5. Bucle principal de Core 0 (ProCpu): Entrada táctil+serie, Lógica SM64, Audio I2S y Guardado
    let mut frame_count: u32 = 0;
    let mut last_ccount = profiler::ccount();
    let mut guardados_ok: u32 = 0;

    let mut pause_menu = rm64_core::menu::PauseMenu::default();
    let mut course_complete: Option<rm64_core::level::course_complete::CourseCompleteScreen> = None;
    let mut dialog_timer: u16 = 0;

    let mut teclado = rm64_core::teclas::Teclado::nuevo();
    let mut buzon = [0_u8; 32];
    let mut bytes_entrados = 0_u32;
    let mut ultimo_byte = 0_u8;

    loop {
        profiler::reset_subsystem_cycles();
        let t0 = profiler::ccount();

        let input = {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Objects);
            let n = uart0.lee_no_bloqueante(&mut buzon);
            for &b in &buzon[..n] {
                teclado.tecla(b);
                bytes_entrados += 1;
                ultimo_byte = b;
            }
            let serial_input = teclado.frame();
            let touch_input = touch_hw
                .as_mut()
                .map_or(rm64_core::ControllerState::NEUTRAL, |t| t.poll());
            rm64_core::touch::merge_controllers(touch_input, serial_input)
        };

        let ev = {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Mario);
            // SAFETY: el segundo núcleo solo LEE `JUEGO`, y esta escritura ocurre antes de
            // publicar `FRAME_LISTO`; el `Release` de esa publicación la ordena.
            let j = unsafe { (*core::ptr::addr_of_mut!(JUEGO)).assume_init_mut() };
            let ev = j.paso_interactivo(
                &input,
                &mut save_session,
                &mut pause_menu,
                &mut course_complete,
                &mut dialog_timer,
                archivo.as_ref(),
            );

            if ev.cambio_de_area {
                audio_engine.play_music(rm64_core::audio::MusicTrack::for_level(j.level.level));
            }
            if let Some(sfx) = ev.sfx {
                audio_engine.play_sfx(sfx);
            }

            // SAFETY: misma ventana y mismo argumento que `JUEGO`. El núcleo 1 solo lee, y solo
            // después del `Acquire`.
            let lista = unsafe { (*core::ptr::addr_of_mut!(LISTA)).assume_init_mut() };
            rm64_core::draw::FrameDrawListBuilder::build(
                archivo.as_ref(),
                j.level.level as u8,
                j.level.area_index,
                &j.mario,
                &j.objects,
                lista,
            );
            rm64_core::HudState::from_mario_y_partida(&j.mario, save_session.file())
                .emit_2d_elements(&mut lista.hud_2d);
            pause_menu.emit_2d_elements(&mut lista.hud_2d);
            ev
        };

        if let Some(a) = audio_hw.as_mut() {
            a.pump(&mut audio_engine);
        }

        // **Publicar, y esperar a que el otro termine antes de volver a simular.**
        //
        // Sin la espera, el núcleo 0 seguiría moviendo a Mario mientras el núcleo 1 dibuja el
        // frame anterior: la imagen saldría de un estado a medio actualizar, distinto en cada
        // tile. El precio es que los dos núcleos no se solapan, que es el reparto de ADR-017 y
        // vale un 2 % — el 1,65 % de verdad sale de repartir los tiles, y eso es el paso
        // siguiente (ver `bench_dual`).
        let marca = frame_count.wrapping_add(1);
        FRAME_LISTO.store(marca, Ordering::Release);
        // **La espera tiene tope, y el tope es lo que convierte un cuelgue en un informe.**
        //
        // Sin él, si el núcleo 1 no publica el frame este bucle gira para siempre y la placa se
        // queda muda: la telemetría va después. Y muda es exactamente lo que se ve cuando el otro
        // núcleo entra en pánico, cuando se cuelga y cuando nunca llegó a arrancar — tres causas
        // distintas con el mismo síntoma.
        //
        // Al agotarse no se aborta: se dice qué pasó y se sigue. Un frame perdido es un parpadeo;
        // callarse es una tarde de depuración.
        let t_espera = profiler::ccount();
        while FRAME_HECHO.load(Ordering::Acquire) != marca {
            if let Some(a) = audio_hw.as_mut() {
                a.pump(&mut audio_engine);
            }
            if profiler::cycles_since(t_espera) > CICLOS_ESPERA_BARRERA {
                let e = CORE1_ETAPA.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "\r\nBARRERA AGOTADA en el frame {marca}: el nucleo 1 esta en la etapa {e} ({})",
                    etapa(e)
                );
                let _ = writeln!(
                    uart0,
                    "  FRAME_LISTO={} FRAME_HECHO={} | pila del nucleo 1: {} B de {APP_CORE_STACK_SIZE}",
                    FRAME_LISTO.load(Ordering::Relaxed),
                    FRAME_HECHO.load(Ordering::Relaxed),
                    pila_app_usada()
                );
                break;
            }
            core::hint::spin_loop();
        }

        if ev.guardar_partida {
            if let Some(Err(e)) =
                volcar_guardado(&mut flash_save, &mut save_session, &mut guardados_ok)
            {
                let _ = writeln!(uart0, "AVISO: fallo al guardar en flash: {e:?}");
            }
        }

        // Medición de rendimiento CCOUNT
        let t1 = profiler::ccount();
        let elapsed = profiler::cycles_since(t0);

        frame_count = frame_count.wrapping_add(1);
        #[allow(clippy::manual_is_multiple_of)]
        // **Cada 30 frames, y el primero enseguida.**
        //
        // Eran 300, un número elegido cuando un frame costaba milisegundos. Con el juego dentro
        // el frame va a unos 200 ms, así que la primera línea tardaba **más de un minuto** en
        // salir — y un minuto de silencio en una UART es indistinguible de un cuelgue. Se
        // reflashea, se vuelve a esperar, y se acaba depurando un problema que no existe.
        //
        // El primer frame sale solo para decir «estoy vivo»; después, cada treinta.
        if frame_count == 1 || frame_count % 30 == 0 {
            uart0.rearmar_usb();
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
                "[FRAME {}] Core 0: {} c | Core 1: {} c | Worst Tile #{}: {} c | CPP: {} c/px | Tris: {} rast / {} backface / {} frustum | Pixels: {} cov / {} wr | Delta: {} c\r\n  FRAME: {} ms ({} FPS)",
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
                profiler::cycles_since(last_ccount),
                // **Los milisegundos, calculados aquí y no a mano.**
                //
                // `elapsed` es un frame entero del núcleo 0 —incluye la espera en la barrera—,
                // así que es el tiempo de pared de verdad. Dividirlo a ojo por 240 000 es como
                // se llega a confundir un `Delta` que ha dado tres vueltas al contador de 32
                // bits con un frame rápido, que es justo lo que pasó.
                elapsed / 240_000,
                240_000_000_u32.checked_div(elapsed.max(1)).unwrap_or(0),
            );

            // **Dónde está Mario y qué está haciendo.**
            //
            // Sin esto, «el juego corre» y «el juego está congelado en el frame cero» se ven
            // exactamente igual desde la UART: los ciclos y los píxeles salen iguales en los dos
            // casos, porque la cámara no se mueve si Mario no se mueve.
            //
            // La acción y la altura son lo que distingue las dos situaciones, y además dicen la
            // avería más probable: si `y` baja sin parar y la acción es de caída libre, Mario
            // está cayendo por un mundo sin suelo.
            //
            // SAFETY: el núcleo 1 está parado en su espera; acaba de publicar `FRAME_HECHO`.
            // La marca de agua de la pila del núcleo 1: **cuántas palabras siguen teñidas, en
            // toda la pila**, no cuántas seguidas desde la base.
            //
            // # Contarlas seguidas desde la base estaba mal, y dio un número creíble
            //
            // La pila crece hacia abajo, así que lo intacto queda en las direcciones bajas y
            // parecía natural contar desde ahí hasta el primer valor pisado. Pero `esp-hal`
            // escribe el cierre de entrada del segundo núcleo **en la base de la pila**
            // (`multi_core.rs:292`), justo donde empezaba la cuenta: el barrido chocaba con él y
            // paraba a los pocos bytes.
            //
            // El resultado era «99 % usado» siempre. Y el aviso estaba en los propios números:
            // con 8 192 bytes daba 8 132 usados y con 32 768 daba 32 708 — **los mismos 60 bytes
            // libres con dos tamaños distintos**, que no es una medición sino una constante.
            //
            // Contando todas las palabras teñidas da igual dónde escriba nadie: los bytes que
            // esp-hal usa cuentan como usados, que es lo que son.
            //
            PILA_APP_USADA.store(pila_app_usada(), Ordering::Relaxed);

            if let Some(juego) = juego() {
                let p = juego.mario.pos;
                let _ = writeln!(
                    uart0,
                    "  Mario: accion {:#06x} en ({}, {}, {}) | suelo {} | objetos {} | ordenes {}/{} | tris perdidos {} | bins {}",
                    juego.mario.action,
                    p.x as i32,
                    p.y as i32,
                    p.z as i32,
                    if juego.mario.floor.is_some() { "SI" } else { "NO" },
                    juego.objects.active_count(),
                    ORDENES.load(Ordering::Relaxed),
                    rm64_assets::DrawList::CAPACITY,
                    TRIS_PERDIDOS.load(Ordering::Relaxed),
                    BINS_DESBORDADOS.load(Ordering::Relaxed),
                );

                // **El estado del mando, para poder separar tres causas del mismo síntoma.**
                //
                // «Mario no se mueve» puede ser que no llegue nada por el puerto, que llegue y el
                // mapa no lo reconozca, o que llegue bien y la simulación lo ignore. Con los bytes
                // entrados, el último recibido y el estado ya mapeado, las tres se distinguen de
                // un vistazo:
                //
                //   bytes 0             -> el monitor no reenvía las teclas (o no pulsaste)
                //   bytes >0, stick 0   -> llegan, pero el mapa no las reconoce; mira el ultimo
                //   stick != 0 y quieto -> llegan y se mapean; el problema está en la simulación
                let (tp_pts, tp_frames, tp_xy) = touch_hw.as_ref().map_or((0, 0, (0, 0)), |t| {
                    (t.active_points(), t.touch_frames(), t.last_landscape())
                });
                let audio_chunks = audio_hw.as_ref().map_or(0, |a| a.pushed_chunks());
                let _ = writeln!(
                    uart0,
                    "  Mando: {bytes_entrados} B serie ('{}') | tactil {} ded ({} fr, {},{}) | stick ({}, {}) | btn {:#06x} | audio {} blq | estrellas {} (saves {})",
                    if ultimo_byte.is_ascii_graphic() {
                        ultimo_byte as char
                    } else {
                        '.'
                    },
                    tp_pts,
                    tp_frames,
                    tp_xy.0,
                    tp_xy.1,
                    input.stick_x,
                    input.stick_y,
                    input.buttons,
                    audio_chunks,
                    save_session.file().total_stars(),
                    guardados_ok,
                );
                // **El reparto que faltaba.** Con los dos costes en un solo número, el frame
                // parecía un problema de rasterizado y no lo es.
                let solo_raster = CORE1_SOLO_RASTER.load(Ordering::Relaxed);
                let panel = CORE1_PANEL.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "  Reparto: raster {} c ({} ms) | panel {} c ({} ms) | panel = {}% del frame | DMA fallidos: {}",
                    solo_raster,
                    solo_raster / 240_000,
                    panel,
                    panel / 240_000,
                    panel
                        .saturating_mul(100)
                        .checked_div(solo_raster.saturating_add(panel))
                        .unwrap_or(0),
                    DMA_FALLIDOS.load(Ordering::Relaxed),
                );

                let g_total = GEOM_TOTAL.load(Ordering::Relaxed);
                let g_dibujo = GEOM_DIBUJO.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "  Geometria: {} c ({} ms), de los que draw() {} c | {} c por triangulo ENVIADO",
                    g_total,
                    g_total / 240_000,
                    g_dibujo,
                    // **Enviados, no rasterizados.** Dividir por `raster_tris` —que ya ha pasado
                    // el descarte— reparte el coste entre menos triángulos de los que se
                    // trabajaron y da un número inflado: 3 273 en vez de 1 706.
                    g_total
                        .checked_div((raster_tris + culled_tris).max(1))
                        .unwrap_or(0),
                );

                // La pila del núcleo 0, medida igual que la del 1: cuántas palabras siguen
                // teñidas, estén donde estén. Es el número que decide cuánto puede subir
                // `MAX_VISIBLE_TRIS`, porque lo que ese array crece sale justamente de aquí.
                //
                // SAFETY: solo se lee, y solo la parte que se tiñó al arrancar.
                let (usada0, total0) = unsafe {
                    // El mismo origen y el mismo número de palabras que se escribieron. Contar
                    // sobre un rango distinto del que se tiñó daría una marca de agua inventada.
                    let base = core::ptr::addr_of!(__stack_chk_guard).add(1);
                    let palabras = PALABRAS_TENIDAS_CORE0.load(Ordering::Relaxed) as usize;
                    let tenidas = (0..palabras)
                        .filter(|&i| base.add(i).read_volatile() == PATRON_PILA)
                        .count();
                    let cima = core::ptr::addr_of!(_stack_start_cpu0) as usize;
                    let total = cima - base as usize;
                    (total - tenidas * 4, total)
                };
                let _ = writeln!(
                    uart0,
                    "  Pila Core 0: {usada0} B de {total0} usados ({}%) | libres {}",
                    usada0 * 100 / total0.max(1),
                    total0.saturating_sub(usada0)
                );

                let usada = PILA_APP_USADA.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "  Pila Core 1: {usada} B de {APP_CORE_STACK_SIZE} usados ({}%)",
                    usada * 100 / APP_CORE_STACK_SIZE as u32
                );
                if usada * 10 > APP_CORE_STACK_SIZE as u32 * 8 {
                    let _ = writeln!(
                        uart0,
                        "  AVISO: la pila del Core 1 pasa del 80%. Desbordarla no da error, pisa lo de al lado."
                    );
                }
            }

            last_ccount = t1;
        }
    }
}

/// Escribe un byte en la FIFO de transmisión de UART0 tocando el registro a pelo.
///
/// # Por qué a pelo y no con el driver
///
/// Porque quien llama a esto es el manejador de pánico, y allí no hay forma de llegar al `Uart`
/// que vive en `main`: no es `Sync`, no es estático, y pedirlo prestado desde otro núcleo sería
/// justamente la clase de cosa que provoca el pánico que se está intentando contar.
///
/// La FIFO son 128 bytes. Se espera a que baje de 126 mirando `UART_STATUS_REG`, con un tope de
/// vueltas para que un periférico apagado no convierta el aviso en un segundo cuelgue.
fn uart0_byte(b: u8) {
    const UART0_FIFO: *mut u32 = 0x6000_0000 as *mut u32;
    const UART0_STATUS: *const u32 = 0x6000_001C as *const u32;

    // SAFETY: dos registros de un periférico que ya está inicializado, escritos como palabras
    // alineadas. Es la única vía que no depende de estado que el pánico pueda haber roto.
    unsafe {
        let mut vueltas = 0_u32;
        while (core::ptr::read_volatile(UART0_STATUS) >> 16) & 0x3FF >= 126 && vueltas < 100_000 {
            vueltas += 1;
            core::hint::spin_loop();
        }
        core::ptr::write_volatile(UART0_FIFO, u32::from(b));
    }
}

/// Saca una cadena por UART0 sin depender de nada.
fn uart0_str(s: &str) {
    for b in s.as_bytes() {
        uart0_byte(*b);
    }
}

/// Un destino de `write!` que va directo a la FIFO de UART0.
///
/// Existe para que el manejador de pánico pueda imprimir el **mensaje**, no solo el sitio. La
/// primera versión solo daba `fichero:línea`, y con eso el diagnóstico fue deducir qué había en
/// esa línea de una crate del registro — funcionó, pero el mensaje lo decía directamente:
/// «Detected a write to the stack guard value».
struct Uart0;

impl core::fmt::Write for Uart0 {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        uart0_str(s);
        Ok(())
    }
}

/// El identificador del núcleo que está ejecutando esto, leído del registro PRID.
///
/// En el Xtensa del ESP32-S3 el bit 13 de PRID distingue los dos núcleos.
fn nucleo_actual() -> u32 {
    let prid: u32;
    // SAFETY: lectura de un registro especial, sin efectos.
    unsafe {
        core::arch::asm!("rsr.prid {}", out(reg) prid, options(nomem, nostack, preserves_flags));
    }
    u32::from(prid & 0x2000 != 0)
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // **Un pánico mudo es indistinguible de un cuelgue, y eso costó dos ejecuciones.**
    //
    // Esto giraba en silencio. Con el perro guardián ya desactivado el síntoma es que la placa
    // deja de imprimir y no reinicia — exactamente igual que si un núcleo se hubiera quedado
    // esperando en la barrera. Sin saber cuál de las dos cosas pasó, cualquier diagnóstico es
    // adivinar.
    //
    // Se aborta sin desenrollar igual (ADR-003, ADR-012); lo único que se añade es decirlo.
    uart0_str("\r\n*** PANICO en el nucleo ");
    uart0_byte(b'0' + (nucleo_actual() as u8 & 1));
    uart0_str(" ***\r\n");

    if let Some(l) = info.location() {
        uart0_str(l.file());
        uart0_str(":");
        // Sin `write!`: el formateador de `core` puede entrar en pánico, y un pánico dentro del
        // manejador de pánico es un cuelgue sin salida. Tres dígitos a mano bastan para localizar
        // la línea dentro de un fichero.
        let mut n = l.line();
        let mut d = [0_u8; 10];
        let mut i = 0;
        while i < d.len() {
            d[i] = b'0' + (n % 10) as u8;
            n /= 10;
            i += 1;
            if n == 0 {
                break;
            }
        }
        while i > 0 {
            i -= 1;
            uart0_byte(d[i]);
        }
        uart0_str("\r\n");
    }

    // **El mensaje va el ÚLTIMO, y a propósito.**
    //
    // Formatearlo ejecuta código arbitrario —los `{:?}` de esp-hal vuelcan un `TrapFrame`
    // entero— y si algo de eso entra en pánico, el pánico anidado es un cuelgue sin salida. Con
    // el núcleo y el sitio ya impresos, lo peor que puede pasar es perder el mensaje, no el
    // diagnóstico.
    let _ = writeln!(Uart0, "{}", info.message());

    loop {
        core::hint::spin_loop();
    }
}
