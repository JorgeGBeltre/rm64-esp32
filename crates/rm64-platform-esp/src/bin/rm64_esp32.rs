//! Binario ejecutable principal del juego en la placa ESP32-S3.
//!
//! Conforme a ADR-001, ADR-006, ADR-007, ADR-008, ADR-013, ADR-016 y ADR-017.
//! Arquitectura Dual-Core a 240 MHz con tubería SPSC lock-free y renderizado por software en SRAM.

#![no_std]
#![no_main]
#![feature(asm_experimental_arch)]

use core::fmt::Write as _;
use core::panic::PanicInfo;
use core::sync::atomic::{compiler_fence, AtomicPtr, AtomicU32, AtomicU8, Ordering};

use esp_hal::clock::CpuClock;
use esp_hal::main;
use esp_hal::psram::{Psram, PsramConfig};
use esp_hal::spi::master::Spi;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::uart::{Config as UartConfig, Uart};
use esp_hal::usb_serial_jtag::UsbSerialJtag;

use rm64_platform_esp::profiler;
use rm64_render::geometry::{TILE_COUNT, TILE_HEIGHT, TILE_WIDTH};
use rm64_render::tile::TileBuffer;
use rm64_render::{
    GeometryMirror, MeshBounds, PreparaDibujo, Renderer, SoftwareRenderer, TmemCache,
    RENDERIZADOR_INICIAL,
};

// Descriptor de aplicación de ESP-IDF.
esp_bootloader_esp_idf::esp_app_desc!();

/// Tamaño de la pila del Core 1 (`8 KiB`: aloja `finaliza_bins_opacos` + rasterizado + audio con `> 3.5 KiB` libres).
const APP_CORE_STACK_SIZE: usize = 8_192;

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

/// Renderizador global en SRAM interna (1 ciclo de latencia para Z-buffer y binning).
static mut RENDER: SoftwareRenderer = RENDERIZADOR_INICIAL;

/// Búfer de tile privado del Core 0 (`12.8 KiB` en SRAM interna) para robo dinámico de tiles.
static mut TILE_PRO: TileBuffer = TileBuffer::const_new();
/// Búfer de tile privado del Core 1 (`12.8 KiB` en SRAM interna) para robo dinámico de tiles.
static mut TILE_APP: TileBuffer = TileBuffer::const_new();
/// Caché `TMEM` (`4 KiB` en SRAM interna de 1 ciclo) privada del Core 0 para muestreo de texturas.
static mut TMEM_PRO: TmemCache = TmemCache::const_new();
/// Caché `TMEM` (`4 KiB` en SRAM interna de 1 ciclo) privada del Core 1 para muestreo de texturas.
static mut TMEM_APP: TmemCache = TmemCache::const_new();

/// Píxeles por tile `80×40` (`3 200` muestras RGB565).
const PIXELES_POR_TILE: usize = TILE_WIDTH * TILE_HEIGHT;

/// Máscara de los 12 tiles completados (`0x0FFF`).
const ALL_TILES_MASK: u32 = (1_u32 << TILE_COUNT) - 1;
/// Máscara de las 24 mitades de tile enviadas por QSPI GDMA (`0x00FF_FFFF`).
const ALL_HALVES_MASK: u32 = (1_u32 << (TILE_COUNT * 2)) - 1;
/// Presupuesto exacto de reloj de pared N64 (`30,00 Hz` = `33,333 ms` = `8 000 000` ciclos a
/// `240 MHz`, múltiplo exacto `2×` del refresco de `60 Hz` del panel ST77922).
const CICLOS_META_30FPS: u32 = 8_000_000;

/// Framebuffer completo de 12 tiles RGB565 (`76.8 KiB` en SRAM interna) que desacopla el
/// rasterizado paralelo Dual-Core (`RENDER`) del volcado QSPI GDMA (`LCD_DRIVER`):
///
/// 1. Cada tile `t` (`0..12`) es reclamado en exclusiva por un único núcleo mediante
///    `NEXT_RASTER_TILE.fetch_add(1)` y escrito en `TILE_COLORS[t]` antes de publicar `1 << t` en
///    [`TILE_READY_MASK`] (`Release`).
/// 2. En cuanto `TILE_READY_MASK == ALL_TILES_MASK`, Core 1 publica [`RASTER_HECHO`] y deja de
///    tocar `RENDER`, permitiendo que Core 0 solape inmediatamente la entrada, física, esqueletos
///    y `dibuja_el_mundo` del frame `N + 1` mientras Core 1 termina el volcado QSPI GDMA de
///    `TILE_COLORS` del frame `N`.
static mut TILE_COLORS: [[u16; PIXELES_POR_TILE]; TILE_COUNT] = [[0; PIXELES_POR_TILE]; TILE_COUNT];

/// Índice atómico del próximo slot `0..12` en [`TILE_WORK_ORDER`] para robo dinámico Dual-Core.
static NEXT_RASTER_TILE: AtomicU32 = AtomicU32::new(0);
/// Orden de robo de tiles ordenado de mayor a menor carga (`LPT`) en Core 1 antes de `BINS_LISTOS`.
static mut TILE_WORK_ORDER: [u8; TILE_COUNT] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
/// Máscara atómica de 12 bits (`0x0FFF`) que indica qué ranuras de [`TILE_COLORS`] ya están listas.
static TILE_READY_MASK: AtomicU32 = AtomicU32::new(0);
/// Número de frame cuyos bins opacos y orden `TILE_WORK_ORDER` ya fueron ordenados por Core 1.
static BINS_LISTOS: AtomicU32 = AtomicU32::new(0);
/// Número de frame cuyo rasterizado de los 12 tiles ya concluyó (`RENDER` libre para el frame `N + 1`).
static RASTER_HECHO: AtomicU32 = AtomicU32::new(0);

/// Subsistema de salida `I2S0` + `ES8311` propiedad exclusiva de Core 1 tras `start_app_core`.
static mut AUDIO_HW_C1: Option<rm64_platform_esp::audio_es8311::AudioEs8311> = None;
/// Puntero a `AudioEngine` en PSRAM Octal propiedad exclusiva de Core 1 tras `start_app_core`.
static AUDIO_ENGINE_PTR: AtomicPtr<rm64_core::audio::AudioEngine> =
    AtomicPtr::new(core::ptr::null_mut());
/// Orden individual en la cola SPSC sin bloqueos de Core 0 -> Core 1 (`FIR-15` / `SFX-01`).
#[derive(Clone, Copy)]
enum AudioCmd {
    Nop,
    ResetRedCoins,
    SetMuffle(bool),
    SetSoundMode(rm64_core::audio::SoundMode),
    PlayMusic(rm64_core::audio::MusicTrack),
    PlaySfx(rm64_core::audio::SoundEffect),
}

const AUDIO_RING_CAP: usize = 16;

/// Cola circular SPSC lock-free de 16 ranuras para órdenes de audio de Core 0 a Core 1 (`FIR-15`):
/// evita sobrescrituras cuando coinciden cambio de pista y hasta 5 efectos de sonido en el mismo
/// fotograma y jamás bloquea el bucle de simulación de Core 0 si Core 1 tarda en drenar.
static mut AUDIO_CMD_RING: [AudioCmd; AUDIO_RING_CAP] = [AudioCmd::Nop; AUDIO_RING_CAP];
static AUDIO_CMD_HEAD: AtomicU8 = AtomicU8::new(0);
static AUDIO_CMD_TAIL: AtomicU8 = AtomicU8::new(0);
static AUDIO_CMD_DROPPED: AtomicU32 = AtomicU32::new(0);
static AUDIO_PAUSE_REQ: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static AUDIO_PAUSED_ACK: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
static AUDIO_PUSHED_CHUNKS: AtomicU32 = AtomicU32::new(0);
static AUDIO_UNDERRUNS: AtomicU32 = AtomicU32::new(0);

/// Encola sin espera una orden de audio desde Core 0 hacia Core 1; si el anillo de 16 ranuras está
/// lleno, descarta la orden incrementando `AUDIO_CMD_DROPPED` sin frenar el frame (`FIR-15`).
#[inline]
fn push_audio_cmd(cmd: AudioCmd) {
    let head = AUDIO_CMD_HEAD.load(Ordering::Relaxed);
    let tail = AUDIO_CMD_TAIL.load(Ordering::Acquire);
    if head.wrapping_sub(tail) >= AUDIO_RING_CAP as u8 {
        AUDIO_CMD_DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // SAFETY: SPSC — únicamente Core 0 escribe en `AUDIO_CMD_RING[head % 16]` tras verificar
    // mediante `AUDIO_CMD_TAIL` (`Acquire`) que la ranura está libre.
    unsafe {
        (*core::ptr::addr_of_mut!(AUDIO_CMD_RING))[(head as usize) & (AUDIO_RING_CAP - 1)] = cmd;
    }
    AUDIO_CMD_HEAD.store(head.wrapping_add(1), Ordering::Release);
}

/// Ciclos de rasterizado de tiles robados por Core 0 durante el último frame.
static CORE0_SOLO_RASTER: AtomicU32 = AtomicU32::new(0);
/// Cantidad de tiles rasterizados por Core 0 en el último frame.
static CORE0_TILES_COUNT: AtomicU32 = AtomicU32::new(0);
/// Píxeles escritos por Core 0 en el último frame.
static CORE0_WRITTEN_PIXELS: AtomicU32 = AtomicU32::new(0);
/// Píxeles cubiertos por Core 0 en el último frame.
static CORE0_COVERED_PIXELS: AtomicU32 = AtomicU32::new(0);
/// Cantidad de tiles rasterizados por Core 1 en el último frame.
static CORE1_TILES_COUNT: AtomicU32 = AtomicU32::new(0);

/// La lista de órdenes de dibujo del frame, que el núcleo 0 escribe y consume antes de `FRAME_LISTO`.
#[unsafe(link_section = ".dram2_uninit")]
static mut LISTA: core::mem::MaybeUninit<rm64_assets::DrawList> = core::mem::MaybeUninit::uninit();

/// Puntero a [`rm64_core::simulacion::Simulacion`] (`183.5 KiB`) alojada en PSRAM Octal de 8 MB.
///
/// Al sacar `Simulacion` de `.bss`, `dram_seg` gana `183.5 KiB` de SRAM interna para `.stack` de
/// Core 0, `MAX_VISIBLE_TRIS = 1650`, `BIN_CAPACITY = 1152` y los búferes Dual-Core `TILE_PRO` /
/// `TILE_APP` / `ODD_TILE_COLORS`.
static JUEGO_PTR: AtomicPtr<rm64_core::simulacion::Simulacion> =
    AtomicPtr::new(core::ptr::null_mut());

/// Asignador lineal estático sin `alloc` sobre la ventana mapeada de la PSRAM Octal de 8 MB.
struct PsramArena {
    cursor: usize,
    end: usize,
}

impl PsramArena {
    fn new(base: *mut u8, len: usize) -> Self {
        let start = base as usize;
        Self {
            cursor: start,
            end: start.saturating_add(len),
        }
    }

    fn alloc_raw(&mut self, size: usize, align: usize) -> Option<*mut u8> {
        let mask = align.saturating_sub(1);
        let aligned = self.cursor.checked_add(mask)? & !mask;
        let next = aligned.checked_add(size)?;
        if next > self.end {
            return None;
        }
        self.cursor = next;
        Some(aligned as *mut u8)
    }

    fn alloc_uninit<T>(&mut self) -> Option<*mut T> {
        self.alloc_raw(core::mem::size_of::<T>(), core::mem::align_of::<T>())
            .map(<*mut u8>::cast::<T>)
    }

    fn mirror_slice<T: Copy>(&mut self, src: &[T]) -> Option<&'static [T]> {
        if src.is_empty() {
            return Some(&[]);
        }
        let byte_len = core::mem::size_of_val(src);
        let align = core::mem::align_of::<T>().max(16);
        let dst = self.alloc_raw(byte_len, align)?.cast::<T>();
        // SAFETY: `dst` es una región exclusiva de `byte_len` bytes en la ventana estática de
        // PSRAM Octal, alineada a `>= align_of::<T>()` y disjunta de `src` en Flash DROM.
        unsafe {
            core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len());
            Some(core::slice::from_raw_parts(dst, src.len()))
        }
    }

    fn used_bytes(&self, base: *mut u8) -> usize {
        self.cursor.saturating_sub(base as usize)
    }
}

/// Inicializa `Simulacion` campo a campo directamente en PSRAM Octal sin temporales en la pila.
///
/// # Safety
///
/// `p` debe apuntar a memoria válida, alineada y exclusiva para `Simulacion`, y llamarse una sola
/// vez antes de arrancar Core 1.
unsafe fn inicializa_el_juego(
    p: *mut rm64_core::simulacion::Simulacion,
) -> &'static mut rm64_core::simulacion::Simulacion {
    use core::ptr::{addr_of, addr_of_mut, copy_nonoverlapping};
    use rm64_core::collision::{DynamicSurfaces, LevelSurfaces};
    use rm64_core::objects::ObjectPool;

    static SUPERFICIES_VACIAS: LevelSurfaces = LevelSurfaces::VACIAS;
    static OBJETOS_VACIOS: ObjectPool = ObjectPool::VACIO;
    static DINAMICA_VACIA: DynamicSurfaces = DynamicSurfaces::VACIAS;

    copy_nonoverlapping(
        addr_of!(SUPERFICIES_VACIAS),
        addr_of_mut!((*p).level_surfaces),
        1,
    );
    copy_nonoverlapping(addr_of!(OBJETOS_VACIOS), addr_of_mut!((*p).objects), 1);
    copy_nonoverlapping(
        addr_of!(DINAMICA_VACIA),
        addr_of_mut!((*p).colision_dinamica),
        1,
    );

    addr_of_mut!((*p).mario).write(rm64_core::mario::MarioState::new(rm64_math::Vec3f::ZERO));
    addr_of_mut!((*p).camera).write(rm64_core::camera::Camera::new());
    addr_of_mut!((*p).level).write(rm64_core::level::ActiveLevel::new(NIVEL));
    addr_of_mut!((*p).cap_state).write(rm64_core::mario::caps::CapState::default());
    addr_of_mut!((*p).red_coins).write(0);
    addr_of_mut!((*p).hundred_coin_spawned).write(false);
    addr_of_mut!((*p).cannon_aim).write(None);
    addr_of_mut!((*p).pending_painting_warp).write(None);
    addr_of_mut!((*p).just_teleported).write(false);
    addr_of_mut!((*p).endless_stairs_music_active).write(false);
    addr_of_mut!((*p).active_special_music).write(None);
    addr_of_mut!((*p).dialog_box).write(rm64_core::dialog::DialogBox::const_new());
    addr_of_mut!((*p).act_select).write(rm64_core::menu::ActSelectMenu::const_new());
    addr_of_mut!((*p).quests).write(rm64_core::objects::quests_120::QuestTracker::const_new());
    addr_of_mut!((*p).painting_ripple)
        .write(rm64_core::atmosphere::PaintingRippleState::const_new());
    addr_of_mut!((*p).power_meter_y).write(20);
    addr_of_mut!((*p).power_full_timer).write(0);
    addr_of_mut!((*p).rng).write(rm64_core::objects::random::Rng::new(0));
    addr_of_mut!((*p).plataforma_de_mario).write(None);
    addr_of_mut!((*p).frame).write(0);

    JUEGO_PTR.store(p, Ordering::Release);
    &mut *p
}

/// Referencia compartida a `Simulacion` cuando Core 1 está parado en barrera.
fn juego() -> Option<&'static rm64_core::simulacion::Simulacion> {
    let p = JUEGO_PTR.load(Ordering::Acquire);
    if p.is_null() {
        return None;
    }
    // SAFETY: `JUEGO_PTR` solo publica un puntero completamente inicializado en PSRAM estática.
    Some(unsafe { &*p })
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

/// Búfer circular PCM estéreo de `4 608 B` (`48,0 ms` a `24 kHz`, `3` descriptores exactos de
/// `1 536 B`, `FIR-25`) en `.dram2_uninit` (`0 B` de `dram_seg` / pila de Core 0). `AudioEs8311::init`
/// lo pone a cero antes de arrancar `I2S0`.
#[unsafe(link_section = ".dram2_uninit")]
static mut AUDIO_DMA_BUFFER: rm64_platform_esp::audio_es8311::AudioDmaBuffer =
    rm64_platform_esp::audio_es8311::AudioDmaBuffer(
        [0; rm64_platform_esp::audio_es8311::AUDIO_DMA_BYTES],
    );

/// Carga la tabla de particiones, inspecciona las 4 ranuras `MARIO A..D` y deja activa la ranura A.
#[inline(never)]
fn inicializa_guardado(
    flash: esp_hal::peripherals::FLASH<'static>,
) -> (
    Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    rm64_core::save::SaveSession,
    [rm64_core::save::SaveFile; 4],
    Option<rm64_platform_esp::save_flash::SetupError>,
) {
    match rm64_platform_esp::save_flash::FlashSave::new(flash) {
        Ok(mut fs) => {
            let mut files = [rm64_core::save::SaveFile::const_new(); 4];
            for (i, slot_file) in files.iter_mut().enumerate() {
                if fs.set_slot(i as u8) {
                    if let Ok(s) = rm64_core::save::SaveSession::load(&mut fs) {
                        *slot_file = *s.file();
                    }
                }
            }
            let _ = fs.set_slot(0);
            match rm64_core::save::SaveSession::load(&mut fs) {
                Ok(sesion) => (Some(fs), sesion, files, None),
                Err(_) => (Some(fs), rm64_core::save::SaveSession::new(), files, None),
            }
        }
        Err(err) => (
            None,
            rm64_core::save::SaveSession::new(),
            [rm64_core::save::SaveFile::const_new(); 4],
            Some(err),
        ),
    }
}

/// Cambia de ranura `MARIO A..D` (`0..4`) en `FlashSave`.
#[inline(never)]
fn apuntar_ranura_guardado(
    flash_save: &mut Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    slot: u8,
) {
    if let Some(fs) = flash_save.as_mut() {
        let _ = fs.set_slot(slot);
    }
}

/// Copia una `SaveFile` en la ranura `dst` de `FlashSave` y restaura `active_slot`.
#[inline(never)]
fn copiar_ranura_guardado(
    flash_save: &mut Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    dst: u8,
    datos: &rm64_core::save::SaveFile,
    active_slot: u8,
    guardados_ok: &mut u32,
) {
    let Some(fs) = flash_save.as_mut() else {
        return;
    };
    if fs.set_slot(dst) {
        let mut ses = rm64_core::save::SaveSession::new();
        ses.copy_from(datos);
        if matches!(ses.flush(fs), Ok(Some(_))) {
            *guardados_ok = guardados_ok.wrapping_add(1);
        }
    }
    let _ = fs.set_slot(active_slot);
}

/// Borra el sector de la ranura `slot` en `FlashSave` y restaura `active_slot`.
#[inline(never)]
fn borrar_ranura_guardado(
    flash_save: &mut Option<rm64_platform_esp::save_flash::FlashSave<'static>>,
    slot: u8,
    active_slot: u8,
) {
    use rm64_core::save::store::SaveStorage as _;
    let Some(fs) = flash_save.as_mut() else {
        return;
    };
    if fs.set_slot(slot) {
        let _ = fs.erase_sector();
    }
    let _ = fs.set_slot(active_slot);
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
fn dibuja_el_mundo_preparado(
    r: &mut SoftwareRenderer,
    prep: &PreparaDibujo,
    lista: &rm64_assets::DrawList,
    dyn_mesh: Option<(&[rm64_assets::Vertex], &[u16])>,
) {
    let t_dibujo = profiler::ccount();
    r.begin_frame();
    r.draw_con_preparado_sin_ordenar_bins(lista, prep, dyn_mesh);
    GEOM_DIBUJO.store(profiler::cycles_since(t_dibujo), Ordering::Relaxed);

    TRIS_PERDIDOS.store(r.stats().dropped as u32, Ordering::Relaxed);
    ORDENES.store(lista.cmds().len() as u32, Ordering::Relaxed);
    BINS_DESBORDADOS.store(r.stats().bins_desbordados, Ordering::Relaxed);
}

/// Marca de agua real (en bytes) de la pila del núcleo 1 (`REN-03`).
///
/// `esp-hal` aloja el cierre de arranque de `start_app_core` en los primeros ~60 B de la base de
/// `APP_CORE_STACK` (`multi_core.rs:292`), mientras que la pila real de Core 1 crece desde el tope
/// hacia abajo. Saltamos ese bloque inicial hasta hallar la región virgen continua (`>= 8` palabras
/// seguidas con [`PATRON_PILA`]) y desde ahí buscamos la primera palabra pisada hacia arriba,
/// obteniendo la profundidad máxima real alcanzada por `sp` sin descontar huecos no inicializados
/// dentro de los marcos activos.
fn pila_app_usada() -> u32 {
    // SAFETY: solo se lee memoria propia del programa, palabra a palabra y dentro del array.
    unsafe {
        let base = core::ptr::addr_of!(APP_CORE_STACK).cast::<u32>();
        let total_words = APP_CORE_STACK_SIZE / 4;
        // `esp-hal` coloca el descriptor de `start_app_core` en las palabras `0..3` y el canario
        // hardware `ASSIST_DEBUG` en la palabra `15` (`60 B`). Tomamos la última palabra tocada
        // dentro de esa cabecera fija de arranque (`0..32`, `128 B`) y escaneamos desde ahí hacia
        // arriba hasta la primera palabra alcanzada por `sp` de Core 1.
        let header_limit = 32.min(total_words.saturating_sub(8));
        let first_clean = (0..header_limit)
            .rev()
            .find(|&i| base.add(i).read_volatile() != PATRON_PILA)
            .map_or(0, |i| i + 1);
        if !(0..8).all(|k| base.add(first_clean + k).read_volatile() == PATRON_PILA) {
            return APP_CORE_STACK_SIZE as u32;
        }
        let first_dirty = (first_clean..total_words)
            .find(|&i| base.add(i).read_volatile() != PATRON_PILA)
            .unwrap_or(total_words);
        (APP_CORE_STACK_SIZE - first_dirty * 4) as u32
    }
}

/// Selecciona la próxima mitad de tile (`(tile_idx, mitad)`) ya rasterizada y pendiente de envío
/// por QSPI GDMA, priorizando la misma fila apaisada (`pref_row`, `3` tiles = `6` mitades) para
/// Selecciona la siguiente mitad de tile lista siguiendo el barrido físico vertical `yp = 0..479`
/// del panel retrato ST77922 (`col = 0..3`, `mitad = 0..2`) para adelantarse monótonamente al haz
/// de refresco y minimizar cortes de imagen (*tearing*), desempatando con `pref_row` (`CASET`).
#[inline]
fn siguiente_mitad_lista(
    ready_tiles: u32,
    half_sent_mask: u32,
    pref_row: usize,
) -> Option<(usize, usize)> {
    let pref = pref_row.min(3);
    for col in 0..3_usize {
        for mitad in 0..2_usize {
            let t_pref = pref * 3 + col;
            let bit_pref = 1_u32 << (t_pref * 2 + mitad);
            if (ready_tiles & (1_u32 << t_pref)) != 0 && (half_sent_mask & bit_pref) == 0 {
                return Some((t_pref, mitad));
            }
            for row in 0..4_usize {
                let t = row * 3 + col;
                let bit = 1_u32 << (t * 2 + mitad);
                if (ready_tiles & (1_u32 << t)) != 0 && (half_sent_mask & bit) == 0 {
                    return Some((t, mitad));
                }
            }
        }
    }
    None
}

/// Drena comandos SPSC de audio y sintetiza lotes PCM estéreo `24 kHz` en Core 1 (aprovechando los
/// tiempos de transferencia QSPI GDMA y espera de `FRAME_LISTO` sin bloquear Core 0).
#[inline]
fn pump_audio_c1() {
    if AUDIO_PAUSE_REQ.load(Ordering::Acquire) {
        AUDIO_PAUSED_ACK.store(true, Ordering::Release);
        return;
    }
    let was_paused = AUDIO_PAUSED_ACK.swap(false, Ordering::AcqRel);

    let eng_ptr = AUDIO_ENGINE_PTR.load(Ordering::Acquire);
    if eng_ptr.is_null() {
        return;
    }
    // SAFETY: tras `start_app_core`, únicamente Core 1 accede a `AUDIO_HW_C1` y `AUDIO_ENGINE_PTR`;
    // `AUDIO_CMD_RING` se drena en orden FIFO bajo `AUDIO_CMD_HEAD` (`Acquire`) y libera ranuras
    // publicando `AUDIO_CMD_TAIL` (`Release`).
    unsafe {
        let eng = &mut *eng_ptr;
        let mut tail = AUDIO_CMD_TAIL.load(Ordering::Relaxed);
        let head = AUDIO_CMD_HEAD.load(Ordering::Acquire);
        if tail != head {
            while tail != head {
                let cmd =
                    (*core::ptr::addr_of!(AUDIO_CMD_RING))[(tail as usize) & (AUDIO_RING_CAP - 1)];
                tail = tail.wrapping_add(1);
                match cmd {
                    AudioCmd::Nop => {}
                    AudioCmd::ResetRedCoins => eng.reset_red_coin_pitch(),
                    AudioCmd::SetMuffle(muffle) => {
                        eng.set_channel_mute_mask(if muffle { 0x01C0 } else { 0 });
                    }
                    AudioCmd::SetSoundMode(mode) => eng.set_sound_mode(mode),
                    AudioCmd::PlayMusic(track) => eng.play_music(track),
                    AudioCmd::PlaySfx(sfx) => eng.play_sfx(sfx),
                }
            }
            AUDIO_CMD_TAIL.store(tail, Ordering::Release);
        }
        if let Some(hw) = (*core::ptr::addr_of_mut!(AUDIO_HW_C1)).as_mut() {
            if was_paused {
                hw.rearm_after_pause();
            }
            hw.pump(eng);
            AUDIO_PUSHED_CHUNKS.store(hw.pushed_chunks(), Ordering::Relaxed);
            AUDIO_UNDERRUNS.store(hw.underruns(), Ordering::Relaxed);
        }
    }
}

/// Función de entrada principal del Core 1 (AppCpu): roba dinámicamente tiles `0..12` en paralelo
/// con Core 0, alimenta QSPI GDMA sin esperas entre tiles, libera `RENDER` (`RASTER_HECHO`) apenas
/// concluyen los 12 tiles, cierra QSPI GDMA y sintetiza el audio `VADPCM` de `24 kHz`.
fn app_core_main() {
    // SAFETY: `TILE_APP` y `TMEM_APP` son exclusivos del Core 1; Core 0 usa únicamente `TILE_PRO` y `TMEM_PRO`.
    let tile_app = unsafe { &mut *core::ptr::addr_of_mut!(TILE_APP) };
    let tmem_app = unsafe { &mut *core::ptr::addr_of_mut!(TMEM_APP) };
    let mut ultimo = 0_u32;
    CORE1_ETAPA.store(1, Ordering::Relaxed);

    loop {
        let marca = FRAME_LISTO.load(Ordering::Acquire);
        if marca != ultimo {
            CORE1_ETAPA.store(2, Ordering::Relaxed);
            let t0 = profiler::ccount();

            // Etapa exclusiva `[FRAME_LISTO == marca .. BINS_LISTOS == marca]` sobre `&mut RENDER`:
            // mientras Core 0 ejecuta `step_and_build` del siguiente frame (`~8 ms`), Core 1 ordena
            // los bins opacos frente-a-fondo + `tex_id` y calcula `TILE_WORK_ORDER` (`LPT`).
            CORE1_ETAPA.store(3, Ordering::Relaxed);
            unsafe {
                let render_mut = &mut *core::ptr::addr_of_mut!(RENDER);
                render_mut.finaliza_bins_opacos();

                let mut ord = [0_u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
                let mut cargas = [0_u16; TILE_COUNT];
                for (t, dst) in cargas.iter_mut().enumerate() {
                    *dst = render_mut.tile_triangle_count(t) as u16;
                }
                for i in 1..TILE_COUNT {
                    let id_v = ord[i];
                    let c_v = cargas[id_v as usize];
                    let mut j = i;
                    while j > 0 && cargas[ord[j - 1] as usize] < c_v {
                        ord[j] = ord[j - 1];
                        j -= 1;
                    }
                    ord[j] = id_v;
                }
                *core::ptr::addr_of_mut!(TILE_WORK_ORDER) = ord;
            }
            NEXT_RASTER_TILE.store(0, Ordering::Relaxed);
            BINS_LISTOS.store(marca, Ordering::Release);

            // SAFETY: `LCD_DRIVER` solo lo toca Core 1.
            let lcd_ref = unsafe { &mut *core::ptr::addr_of_mut!(LCD_DRIVER) };

            if let Some(lcd) = lcd_ref.as_mut() {
                CORE1_ETAPA.store(4, Ordering::Relaxed);
                let mut worst_c = 0_u32;
                let mut worst_idx = 0_u8;
                let mut ciclos_raster = 0_u32;
                let mut ciclos_panel = 0_u32;
                let mut px_written = 0_u32;
                let mut px_covered = 0_u32;
                let mut tiles_c1 = 0_u32;
                let mut half_sent_mask = 0_u32;
                let mut pref_row = 0_usize;

                let stats = {
                    // SAFETY: entre `FRAME_LISTO == marca` (`Acquire`) y `RASTER_HECHO = marca`
                    // (`Release`), Core 0 no muta `RENDER` (ambos núcleos mantienen solo
                    // `&SoftwareRenderer` compartido inmutable).
                    let render_ref = unsafe { &*core::ptr::addr_of!(RENDER) };

                    loop {
                        if half_sent_mask != ALL_HALVES_MASK && lcd.puede_enviar_sin_esperar() {
                            let ready = TILE_READY_MASK.load(Ordering::Acquire);
                            if let Some((t_dma, mitad)) =
                                siguiente_mitad_lista(ready, half_sent_mask, pref_row)
                            {
                                let t_p = profiler::ccount();
                                // SAFETY: el bit `1 << t_dma` observado con `Acquire` ordena la
                                // escritura completa de `TILE_COLORS[t_dma]` por su único productor.
                                let src_colors =
                                    unsafe { &(*core::ptr::addr_of!(TILE_COLORS))[t_dma] };
                                if !lcd.submit_half_tile(t_dma, mitad, src_colors) {
                                    DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                                }
                                ciclos_panel =
                                    ciclos_panel.saturating_add(profiler::cycles_since(t_p));
                                half_sent_mask |= 1_u32 << (t_dma * 2 + mitad);
                                pref_row = t_dma / 3;
                            }
                        }

                        let slot = NEXT_RASTER_TILE.fetch_add(1, Ordering::Relaxed) as usize;
                        if slot >= TILE_COUNT {
                            break;
                        }
                        let t_idx =
                            unsafe { (*core::ptr::addr_of!(TILE_WORK_ORDER))[slot] as usize };

                        let tile_t0 = profiler::ccount();
                        let mut dma_en_tile = 0_u32;
                        let mut empuja_dma = || {
                            if half_sent_mask != ALL_HALVES_MASK && lcd.puede_enviar_sin_esperar() {
                                let ready = TILE_READY_MASK.load(Ordering::Acquire);
                                if let Some((t_dma, mitad)) =
                                    siguiente_mitad_lista(ready, half_sent_mask, pref_row)
                                {
                                    let t_p = profiler::ccount();
                                    let src_colors =
                                        unsafe { &(*core::ptr::addr_of!(TILE_COLORS))[t_dma] };
                                    if !lcd.submit_half_tile(t_dma, mitad, src_colors) {
                                        DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                                    }
                                    let dt = profiler::cycles_since(t_p);
                                    dma_en_tile = dma_en_tile.saturating_add(dt);
                                    ciclos_panel = ciclos_panel.saturating_add(dt);
                                    half_sent_mask |= 1_u32 << (t_dma * 2 + mitad);
                                    pref_row = t_dma / 3;
                                }
                            }
                        };
                        let st = render_ref.rasteriza_tile_en_tmem_progreso(
                            t_idx,
                            tile_app,
                            Some(tmem_app),
                            Some(&mut empuja_dma),
                        );
                        let r_c = profiler::cycles_since(tile_t0).saturating_sub(dma_en_tile);
                        ciclos_raster = ciclos_raster.saturating_add(r_c);
                        px_written = px_written.saturating_add(st.written as u32);
                        px_covered = px_covered.saturating_add(st.covered as u32);
                        tiles_c1 += 1;
                        if r_c > worst_c {
                            worst_c = r_c;
                            worst_idx = t_idx as u8;
                        }

                        // SAFETY: `t_idx` proviene de `fetch_add(1)` único por frame, por lo que
                        // ningún otro núcleo escribe `TILE_COLORS[t_idx]` en este frame.
                        unsafe {
                            (*core::ptr::addr_of_mut!(TILE_COLORS))[t_idx] = tile_app.color;
                        }
                        TILE_READY_MASK.fetch_or(1_u32 << t_idx, Ordering::Release);
                        // Mantener el anillo circular `I2S0` (`42,7 ms`) abastecido cada ~2-4 ms
                        // entre tiles pesados para impedir cualquier vaciado GDMA (`FIR-01`).
                        pump_audio_c1();
                    }

                    let t_wait = profiler::ccount();
                    while TILE_READY_MASK.load(Ordering::Acquire) != ALL_TILES_MASK {
                        pump_audio_c1();
                        if half_sent_mask != ALL_HALVES_MASK && lcd.puede_enviar_sin_esperar() {
                            let ready = TILE_READY_MASK.load(Ordering::Acquire);
                            if let Some((t_dma, mitad)) =
                                siguiente_mitad_lista(ready, half_sent_mask, pref_row)
                            {
                                let t_p = profiler::ccount();
                                let src_colors =
                                    unsafe { &(*core::ptr::addr_of!(TILE_COLORS))[t_dma] };
                                if !lcd.submit_half_tile(t_dma, mitad, src_colors) {
                                    DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                                }
                                ciclos_panel =
                                    ciclos_panel.saturating_add(profiler::cycles_since(t_p));
                                half_sent_mask |= 1_u32 << (t_dma * 2 + mitad);
                                pref_row = t_dma / 3;
                            }
                        }
                        if profiler::cycles_since(t_wait) > CICLOS_ESPERA_BARRERA / 2 {
                            break;
                        }
                        core::hint::spin_loop();
                    }

                    render_ref.stats()
                };

                // `render_ref` ya se soltó al cerrar el bloque: Core 0 empieza de inmediato
                // `dibuja_el_mundo` del siguiente frame mientras Core 1 drena QSPI GDMA + audio.
                RASTER_HECHO.store(marca, Ordering::Release);

                CORE1_ETAPA.store(5, Ordering::Relaxed);
                while half_sent_mask != ALL_HALVES_MASK {
                    // `FIR-25` / `SIN-28`: en escenas ligeras como `Star Select` (`~1 ms` de raster),
                    // este bucle de drenaje QSPI dura `~15 ms` (`24 × 0,64 ms`); bombear `I2S0` en
                    // cada iteración aprovecha la transferencia GDMA del panel y evita los 10
                    // underruns cada 30 fotogramas observados en hardware.
                    pump_audio_c1();
                    let ready = TILE_READY_MASK.load(Ordering::Acquire);
                    let Some((t_dma, mitad)) =
                        siguiente_mitad_lista(ready, half_sent_mask, pref_row)
                    else {
                        break;
                    };
                    let t_p = profiler::ccount();
                    // SAFETY: todos los bits `0..12` de `TILE_READY_MASK` ya fueron adquiridos.
                    let src_colors = unsafe { &(*core::ptr::addr_of!(TILE_COLORS))[t_dma] };
                    if !lcd.submit_half_tile(t_dma, mitad, src_colors) {
                        DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                    }
                    ciclos_panel = ciclos_panel.saturating_add(profiler::cycles_since(t_p));
                    half_sent_mask |= 1_u32 << (t_dma * 2 + mitad);
                    pref_row = t_dma / 3;
                }
                // Sintetizar audio VADPCM en paralelo con los últimos 0,64 ms de desplazamiento SPI2.
                pump_audio_c1();
                let t_ultimo_panel = profiler::ccount();
                if !lcd.termina() {
                    DMA_FALLIDOS.fetch_add(1, Ordering::Relaxed);
                }
                ciclos_panel = ciclos_panel.saturating_add(profiler::cycles_since(t_ultimo_panel));

                let elapsed = profiler::cycles_since(t0);

                CORE1_RASTER_CYCLES.store(elapsed, Ordering::Relaxed);
                CORE1_WRITTEN_PIXELS.store(px_written, Ordering::Relaxed);
                CORE1_COVERED_PIXELS.store(px_covered, Ordering::Relaxed);
                CORE1_TILES_COUNT.store(tiles_c1, Ordering::Relaxed);
                CORE1_RASTERIZED_TRIS.store(stats.triangles as u32, Ordering::Relaxed);
                CORE1_CULLED_TRIS.store(stats.culled_backface as u32, Ordering::Relaxed);
                CORE1_FRUSTUM_TRIS.store(stats.culled_frustum as u32, Ordering::Relaxed);
                CORE1_WORST_TILE_CYCLES.store(worst_c, Ordering::Relaxed);
                CORE1_SOLO_RASTER.store(ciclos_raster, Ordering::Relaxed);
                CORE1_PANEL.store(ciclos_panel, Ordering::Relaxed);
                CORE1_WORST_TILE_IDX.store(worst_idx, Ordering::Relaxed);
            } else {
                RASTER_HECHO.store(marca, Ordering::Release);
            }

            CORE1_ETAPA.store(6, Ordering::Relaxed);
            ultimo = marca;
            FRAME_HECHO.store(marca, Ordering::Release);
            pump_audio_c1();
        } else {
            pump_audio_c1();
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
    en_juego: bool,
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
        const UART0_FIFO: *mut u32 = 0x6000_0000 as *mut u32;
        const UART0_STATUS: *const u32 = 0x6000_001C as *const u32;

        if !self.en_juego {
            let _ = self.uart0.write_str(s);
        } else {
            // Durante el bucle de 30 FPS no se bloquea 60 ms esperando la FIFO de `UART0` en GPIO43
            // (desconectado en ES3C35P): se empuja sin espera lo que admita la FIFO a 921 600 baudios
            // mientras `USB_SERIAL_JTAG` (`COM10`, 12 Mbps) entrega la telemetría íntegra.
            for &b in s.as_bytes() {
                // SAFETY: `UART0` ya fue inicializado; escritura no bloqueante a FIFO MMIO si `< 126`.
                unsafe {
                    if ((core::ptr::read_volatile(UART0_STATUS) >> 16) & 0x3FF) < 126 {
                        core::ptr::write_volatile(UART0_FIFO, u32::from(b));
                    } else {
                        break;
                    }
                }
            }
        }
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
    // 1. Inicialización del chip a la frecuencia máxima (240 MHz) (ADR-018) y perro guardián RTC
    //    hardware (`Rwdt`, `8 s`, `FIR-04` / `FIR-10`) para recuperación autónoma ante bloqueos.
    let config = esp_hal::Config::default().with_cpu_clock(CpuClock::max());
    let peripherals = esp_hal::init(config);
    let mut rtc = esp_hal::rtc_cntl::Rtc::new(peripherals.LPWR);
    rtc.rwdt.set_timeout(
        esp_hal::rtc_cntl::RwdtStage::Stage0,
        esp_hal::time::Duration::from_secs(8),
    );
    rtc.rwdt.enable();

    // 2. Consola dual: UART0 (GPIO43/GPIO44 a 921 600 baudios) + USB_SERIAL_JTAG nativo (`COM10`).
    let uart0 = Uart::new(
        peripherals.UART0,
        UartConfig::default().with_baudrate(921_600),
    )
    .expect("la configuración de UART0 a 921 600 baudios siempre es válida")
    .with_tx(peripherals.GPIO43)
    .with_rx(peripherals.GPIO44);
    let usb = UsbSerialJtag::new(peripherals.USB_DEVICE);
    let mut uart0 = ConsolaSerie {
        uart0,
        usb,
        usb_activo: true,
        en_juego: false,
    };
    let _ = writeln!(
        uart0,
        "\r\n=== RM64 ESP32-S3 Bare-Metal Runtime (Dual-Core 6+6 Tiles + 8 MB Octal PSRAM) ==="
    );
    let _ = writeln!(
        uart0,
        "CPU Clock: 240 MHz | SRAM: 512 KB + PSRAM Octal: 8 MB | Placa: ES3C35P (3.5\" 320x480)"
    );

    // 2 bis. Cargar `FlashSave` (`savegame` + 4 ranuras `MARIO A..D`) ANTES de ensuciar líneas de
    // PSRAM Octal en DCache (y además `FlashSave` ejecuta `Cache_WriteBack_All` en cada operación).
    let (mut flash_save, mut save_session, slot_files, err_save) =
        inicializa_guardado(peripherals.FLASH);

    // 2 ter. Inicializar los 8 MB de PSRAM (`PsramConfig::default()`, igual que `EspressoOS`:
    // autodetección Octal/Quad a frecuencia calibrada en `esp-hal 1.1.1`) + autotest R/W real.
    let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
    let (psram_base, psram_len) = psram.raw_parts();
    if psram_len < 512 * 1024 {
        let _ = writeln!(
            uart0,
            "FALLO: PSRAM no detectada ({psram_len} B). ES3C35P requiere N16R8 en --release."
        );
        loop {
            core::hint::spin_loop();
        }
    }
    // Autotest determinista de integridad de bus PSRAM (escritura + lectura volátil de 256 palabras).
    let psram_ok = unsafe {
        let words = psram_base.cast::<u32>();
        for i in 0..256_usize {
            let pat = 0xA55A_5AA5_u32 ^ ((i as u32).wrapping_mul(0x9E37_79B9));
            words.add(i).write_volatile(pat);
        }
        let mut ok = true;
        for i in 0..256_usize {
            let pat = 0xA55A_5AA5_u32 ^ ((i as u32).wrapping_mul(0x9E37_79B9));
            if words.add(i).read_volatile() != pat {
                ok = false;
                break;
            }
        }
        ok
    };
    if !psram_ok {
        let _ = writeln!(
            uart0,
            "FALLO: autotest R/W de PSRAM detecto corrupcion de bits."
        );
        loop {
            core::hint::spin_loop();
        }
    }
    let mut psram_arena = PsramArena::new(psram_base, psram_len);
    let _ = writeln!(
        uart0,
        "PSRAM activa (autotest R/W OK): {} KiB mapeados en {:#010x}",
        psram_len / 1024,
        psram_base as usize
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
    // Señal `QSPI_TE` (`Tearing Effect`, salida `VBLANK` de 60 Hz del ST77922 en `GPIO42`).
    let lcd_te =
        esp_hal::gpio::Input::new(peripherals.GPIO42, esp_hal::gpio::InputConfig::default());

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
                "Recursos: {} B, v{} | {} verts, {} mallas, {} modelos, {} apariciones | {} texturas, {} skyboxes | {} dialogos, {} inst VADPCM, {} seq m64 | Goddard {} vtx, {} esqueletos, {} clips anim, {} demos",
                rm64_platform_esp::assets_flash::bytes().len(),
                h.version,
                h.vertices_count,
                h.meshes_count,
                h.models_count,
                h.spawns_count,
                h.tex_defs_count,
                h.skyboxes_count,
                h.dialogs_count,
                h.audio_insts_count,
                h.audio_seqs_count,
                h.goddard_verts_count,
                h.skel_models_count,
                h.anim_clips_count,
                h.demos_count,
            );
        }
        None => {
            let _ = writeln!(
                uart0,
                "FALLO: assets.bin no analiza (magia o alineacion). Se sigue sin mallas."
            );
        }
    }

    // Inicializar `LISTA` en `.dram2_uninit` por memcpy desde `.rodata`.
    unsafe {
        static LISTA_VACIA: rm64_assets::DrawList = rm64_assets::DrawList::new();
        core::ptr::copy_nonoverlapping(
            core::ptr::addr_of!(LISTA_VACIA),
            core::ptr::addr_of_mut!(LISTA).cast::<rm64_assets::DrawList>(),
            1,
        );
    }

    // Conectar recursos al renderizador y espejar datos calientes (atlas RGB565, geometría 3D y
    // skyboxes) en PSRAM Octal a 160 MB/s para eliminar fallos de caché sobre Flash QSPI XIP.
    let mut meshes_psram_opt: Option<&'static [rm64_assets::MeshHeader]> = None;
    let mut bounds_psram_opt: Option<&'static [MeshBounds]> = None;
    if let Some(a) = archivo {
        unsafe {
            (*core::ptr::addr_of_mut!(RENDER)).set_assets(a);
        }
        if let Some(src_tex) = a.textures() {
            if let Some(tex_psram) = psram_arena.mirror_slice(src_tex) {
                if !tex_psram.is_empty() {
                    unsafe {
                        (*core::ptr::addr_of_mut!(RENDER)).set_texture_override(tex_psram);
                    }
                    let _ = writeln!(
                        uart0,
                        "Atlas RGB565 espejado en PSRAM Octal: {} KiB ({} descriptores)",
                        tex_psram.len() / 1024,
                        a.header().tex_defs_count
                    );
                }
            }
        }

        if let (Some(v_src), Some(i_src), Some(m_src), Some(l_src)) =
            (a.vertices(), a.indices(), a.meshes(), a.lights())
        {
            if let (Some(v_p), Some(i_p), Some(m_p), Some(l_p)) = (
                psram_arena.mirror_slice(v_src),
                psram_arena.mirror_slice(i_src),
                psram_arena.mirror_slice(m_src),
                psram_arena.mirror_slice(l_src),
            ) {
                let td_p = a.tex_defs().and_then(|td| psram_arena.mirror_slice(td));
                let vt_p = a
                    .vertex_textures()
                    .and_then(|vt| psram_arena.mirror_slice(vt));

                let sky_cnt = a.header().skyboxes_count as usize;
                let (sky_p, sky_cnt_u8) = if sky_cnt > 0 {
                    let total_u16 = sky_cnt * rm64_assets::SKYBOX_PIXELS;
                    if let Some(ptr) = psram_arena.alloc_raw(total_u16 * 2, 16) {
                        let dst = ptr.cast::<u16>();
                        let mut ok = true;
                        for id in 0..sky_cnt {
                            if let Some(src_sky) = a.skybox(id as u8) {
                                // SAFETY: `dst` dispone de `sky_cnt * SKYBOX_PIXELS` elementos `u16`
                                // exclusivos en PSRAM Octal y disjuntos de `src_sky`.
                                unsafe {
                                    core::ptr::copy_nonoverlapping(
                                        src_sky.as_ptr(),
                                        dst.add(id * rm64_assets::SKYBOX_PIXELS),
                                        rm64_assets::SKYBOX_PIXELS,
                                    );
                                }
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            // SAFETY: las `sky_cnt` páginas fueron inicializadas íntegramente.
                            let slice = unsafe { core::slice::from_raw_parts(dst, total_u16) };
                            (slice, sky_cnt as u8)
                        } else {
                            (&[][..], 0)
                        }
                    } else {
                        (&[][..], 0)
                    }
                } else {
                    (&[][..], 0)
                };

                let mb_p: Option<&'static [MeshBounds]> = psram_arena
                    .alloc_raw(
                        m_p.len() * core::mem::size_of::<MeshBounds>(),
                        core::mem::align_of::<MeshBounds>().max(16),
                    )
                    .map(|ptr| {
                        let dst = ptr.cast::<MeshBounds>();
                        for (idx_m, cab) in m_p.iter().enumerate() {
                            let vs = cab.vertex_start as usize;
                            let ve = vs.saturating_add(cab.vertex_count as usize);
                            let b = if let Some(vs_slice) = v_p.get(vs..ve) {
                                if let Some(first) = vs_slice.first() {
                                    let mut mn = first.pos;
                                    let mut mx = first.pos;
                                    for v in &vs_slice[1..] {
                                        for c in 0..3 {
                                            if v.pos[c] < mn[c] {
                                                mn[c] = v.pos[c];
                                            }
                                            if v.pos[c] > mx[c] {
                                                mx[c] = v.pos[c];
                                            }
                                        }
                                    }
                                    MeshBounds { min: mn, max: mx }
                                } else {
                                    MeshBounds::default()
                                }
                            } else {
                                MeshBounds::default()
                            };
                            // SAFETY: `dst` dispone de `m_p.len()` ranuras exclusivas en PSRAM.
                            unsafe {
                                dst.add(idx_m).write(b);
                            }
                        }
                        // SAFETY: los `m_p.len()` elementos fueron inicializados arriba.
                        unsafe { core::slice::from_raw_parts(dst, m_p.len()) }
                    });

                meshes_psram_opt = Some(m_p);
                bounds_psram_opt = mb_p;

                unsafe {
                    (*core::ptr::addr_of_mut!(RENDER)).set_geometry_override(GeometryMirror {
                        vertices: v_p,
                        indices: i_p,
                        meshes: m_p,
                        mesh_bounds: mb_p,
                        lights: l_p,
                        tex_defs: td_p,
                        vertex_tex: vt_p,
                        skyboxes: (!sky_p.is_empty()).then_some(sky_p),
                        skyboxes_count: sky_cnt_u8,
                    });
                }
                let geom_kib = (core::mem::size_of_val(v_p)
                    + core::mem::size_of_val(i_p)
                    + core::mem::size_of_val(m_p)
                    + mb_p.map_or(0, core::mem::size_of_val)
                    + core::mem::size_of_val(l_p)
                    + vt_p.map_or(0, core::mem::size_of_val)
                    + core::mem::size_of_val(sky_p))
                    / 1024;
                let _ = writeln!(
                    uart0,
                    "Geometria 3D + {} skyboxes espejados en PSRAM Octal: {} KiB",
                    sky_cnt_u8, geom_kib
                );
            }
        }
    }

    let Some(prepara_ptr) = psram_arena.alloc_uninit::<PreparaDibujo>() else {
        let _ = writeln!(uart0, "FALLO: sin espacio en PSRAM para PreparaDibujo.");
        loop {
            core::hint::spin_loop();
        }
    };
    // SAFETY: `prepara_ptr` es memoria exclusiva recién reservada en `psram_arena` para Core 0.
    let prepara = unsafe {
        PreparaDibujo::init_en(prepara_ptr);
        &mut *prepara_ptr
    };

    // 3 ter. **El mundo (`Simulacion`, `183.5 KiB`) en PSRAM Octal.**
    let Some(juego_ptr) = psram_arena.alloc_uninit::<rm64_core::simulacion::Simulacion>() else {
        let _ = writeln!(uart0, "FALLO: sin espacio en PSRAM para Simulacion.");
        loop {
            core::hint::spin_loop();
        }
    };
    // SAFETY: `juego_ptr` acaba de reservarse en `psram_arena` y Core 1 aún no existe.
    let mundo = unsafe { inicializa_el_juego(juego_ptr) };
    let (superficies, objetos) = mundo.entrar_en_area(NIVEL, AREA, archivo.as_ref());
    let colocado = mundo.colocar_a_mario(NIVEL, AREA, NODO);
    mundo
        .camera
        .update(mundo.mario.pos, mundo.mario.face_angle.0);

    let _ = writeln!(
        uart0,
        "Area cargada: {superficies} superficies, {objetos} objetos, Mario colocado: {colocado}"
    );
    if superficies == 0 {
        let _ = writeln!(uart0, "FALLO: el area no cargo. Falta el blob de colision?");
    }
    if !colocado {
        let _ = writeln!(
            uart0,
            "AVISO: Mario no tiene punto de aparicion; arranca en el origen y puede estar cayendo."
        );
    }

    // 3 quater. Sincronizar estrellas cargadas de `FlashSave` (`MARIO A..D`), audio `ES8311`
    // (`I2S0` + `I2C0 0x18`) y panel táctil capacitivo `ST77922`/`ST7123` (`I2C0 0x55`).
    mundo.mario.num_stars = i16::from(save_session.file().total_stars());
    match (&flash_save, err_save) {
        (Some(fs), _) => {
            let _ = writeln!(
                uart0,
                "Guardado FlashSave: particion 'savegame' en {:#08x} ({} B) | MARIO A..D estrellas: [{}, {}, {}, {}]",
                fs.addr(),
                fs.len(),
                slot_files[0].total_stars(),
                slot_files[1].total_stars(),
                slot_files[2].total_stars(),
                slot_files[3].total_stars(),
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

    // Motor de audio `VADPCM` + `.m64` (`5.4 KiB`) alojado en PSRAM Octal sin tocar la pila de `main`.
    static AUDIO_INICIAL: rm64_core::audio::AudioEngine =
        rm64_core::audio::AudioEngine::with_sample_rate(
            rm64_platform_esp::audio_es8311::AUDIO_SAMPLE_RATE_HZ,
        );
    let Some(audio_ptr) = psram_arena.alloc_uninit::<rm64_core::audio::AudioEngine>() else {
        let _ = writeln!(uart0, "FALLO: sin espacio en PSRAM para AudioEngine.");
        loop {
            core::hint::spin_loop();
        }
    };
    // SAFETY: `audio_ptr` es exclusivo en PSRAM y `AUDIO_INICIAL` vive en `.rodata` (no se solapan).
    let audio_engine: &'static mut rm64_core::audio::AudioEngine = unsafe {
        core::ptr::copy_nonoverlapping(core::ptr::addr_of!(AUDIO_INICIAL), audio_ptr, 1);
        &mut *audio_ptr
    };
    if let Some(a) = archivo {
        audio_engine.set_assets(a);
        let insts_p = a
            .audio_instruments()
            .and_then(|s| psram_arena.mirror_slice(s));
        let tbl_p = a.audio_tbl().and_then(|s| psram_arena.mirror_slice(s));
        if insts_p.is_some() || tbl_p.is_some() {
            audio_engine.set_audio_overrides(insts_p, tbl_p);
            let audio_kib = (insts_p.map_or(0, core::mem::size_of_val)
                + tbl_p.map_or(0, core::mem::size_of_val))
                / 1024;
            let _ = writeln!(
                uart0,
                "Banco de audio VADPCM espejado en PSRAM Octal: {} KiB",
                audio_kib
            );
        }
    }
    audio_engine.set_sound_mode(save_session.file().sound_mode());
    // SAFETY: inicialización monohilo previa a `start_app_core`; a partir de aquí Core 1 es el
    // único propietario de `AUDIO_HW_C1` y `AUDIO_ENGINE_PTR`.
    unsafe {
        AUDIO_HW_C1 = audio_hw.take();
    }
    AUDIO_ENGINE_PTR.store(audio_ptr, Ordering::Release);

    // Director de flujo completo N64 (`ConsolaN64`, ~15 KiB con la malla Goddard) alojado en
    // PSRAM Octal con `0 B` en la pila de Core 0.
    static CONSOLA_INICIAL: rm64_core::console_flow::ConsolaN64 =
        rm64_core::console_flow::ConsolaN64::const_new();
    let Some(consola_ptr) = psram_arena.alloc_uninit::<rm64_core::console_flow::ConsolaN64>()
    else {
        let _ = writeln!(uart0, "FALLO: sin espacio en PSRAM para ConsolaN64.");
        loop {
            core::hint::spin_loop();
        }
    };
    // SAFETY: `consola_ptr` es región exclusiva en PSRAM y `CONSOLA_INICIAL` vive en `.rodata`.
    let consola: &'static mut rm64_core::console_flow::ConsolaN64 = unsafe {
        core::ptr::copy_nonoverlapping(core::ptr::addr_of!(CONSOLA_INICIAL), consola_ptr, 1);
        &mut *consola_ptr
    };
    consola.sync_boot_slots(slot_files, 0);
    if let Some(a) = archivo {
        let sk_p = a
            .skeleton_models()
            .and_then(|s| psram_arena.mirror_slice(s));
        let sn_p = a
            .all_skeleton_nodes()
            .and_then(|s| psram_arena.mirror_slice(s));
        let ac_p = a.anim_clips().and_then(|s| psram_arena.mirror_slice(s));
        let ai_p = a.anim_indices().and_then(|s| psram_arena.mirror_slice(s));
        let av_p = a.anim_values().and_then(|s| psram_arena.mirror_slice(s));
        consola.set_anim_overrides(rm64_core::skeleton::AnimOverrides {
            skeletons: sk_p,
            skel_nodes: sn_p,
            anim_clips: ac_p,
            anim_indices: ai_p,
            anim_values: av_p,
        });
        let anim_kib = (sk_p.map_or(0, core::mem::size_of_val)
            + sn_p.map_or(0, core::mem::size_of_val)
            + ac_p.map_or(0, core::mem::size_of_val)
            + ai_p.map_or(0, core::mem::size_of_val)
            + av_p.map_or(0, core::mem::size_of_val))
            / 1024;
        let _ = writeln!(
            uart0,
            "Banco de esqueletos y animaciones espejado en PSRAM Octal: {} KiB (anim_values: {})",
            anim_kib,
            if av_p.is_some() {
                "PSRAM"
            } else {
                "Flash XIP directo"
            }
        );
    }

    // Rearmar y pre-llenar `AUDIO_HW_C1` justo después de los espejos PSRAM (~55 ms) y antes de
    // lanzar Core 1 para que el anillo circular `I2S0` entre al bucle de juego al 100 %.
    pump_audio_c1();
    rtc.rwdt.feed();

    let _ = writeln!(
        uart0,
        "Uso total PSRAM Octal: {} KiB de {} KiB",
        psram_arena.used_bytes(psram_base) / 1024,
        psram_len / 1024
    );

    // Controles táctiles y serie impresos al arrancar (`FIR-14`, `FIR-26`: ASCII puro para todo monitor).
    let _ = writeln!(
        uart0,
        "\r\nControles activos (Tactil capacitivo multitactil + Consola USB/UART):\r\n\
         \x20 [Tactil] Mitad izq.: stick analogico flotante | Banda sup.: START (izq.) / R Camara (der.)\r\n\
         \x20 [Tactil] Der. abajo: Z / B / A (Salto)        | Der. media: Camara C-Izq / C-Arr / C-Abj / C-Der\r\n\
         \x20 [Serie]  WASD stick | ESPACIO/J A | K B | L Z | P Start | R Camara | TFGH Camara C\r\n"
    );

    let _ = writeln!(uart0, "Poniendo en marcha tuberia Dual-Core (Fase 2A)...");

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

    // 5. Bucle principal de Core 0 (ProCpu): tubería Dual-Core solapada con Core 1
    //    Mientras Core 1 rasteriza y envía por QSPI GDMA los tiles pesados del frame `marca_vuelo`,
    //    Core 0 ejecuta en paralelo `Mando + step_and_build` del siguiente frame sobre estructuras
    //    100 % disjuntas (`Simulacion` en PSRAM + `LISTA` en `.dram2_uninit`), se incorpora luego a
    //    `NEXT_RASTER_TILE` para rematar los tiles restantes y proyecta la geometría nueva mientras
    //    Core 1 cierra la cola GDMA del panel.
    let mut frame_count: u32 = 0;
    let mut last_frame_count: u32 = 0;
    let mut last_ccount = profiler::ccount();
    let mut pacer_deadline = last_ccount.wrapping_add(CICLOS_META_30FPS);
    let mut guardados_ok: u32 = 0;

    let mut teclado = rm64_core::teclas::Teclado::nuevo();
    let mut buzon = [0_u8; 32];
    let mut bytes_entrados = 0_u32;
    let mut ultimo_byte = 0_u8;
    let mut telemetria_activa = true;
    let mut refrescar_pilas = true;
    let mut cached_pila_c0: (usize, usize) = (0, 1);
    let mut area_stats_key: (u8, u8) = (0xFF, 0xFF);
    let mut area_frames: u32 = 0;
    let mut area_act_sum: u64 = 0;
    let mut area_act_worst: u32 = 0;
    // Histograma acumulativo real de 128 cubetas de `0,5 ms` (`120 000` ciclos @ 240 MHz -> `0..64 ms`)
    // para calcular el percentil 99 empírico real (`p99`) en toda la visita al área (`O(1)` por frame).
    let mut area_act_hist = [0_u32; 128];
    let mut te_pulsos: u32 = 0;
    let mut last_te_edge: u32 = 0;
    let mut tiene_fase_te = false;
    let mut te_prev_global = lcd_te.is_high();

    let mut en_vuelo = false;
    let mut marca_vuelo: u32 = 0;
    let mut t0_vuelo = last_ccount;
    let mut touch_cooldown: u8 = 0;
    let mut touch_skip_odd = false;
    let mut prev_underwater_muffle = false;
    let mut cached_touch = (
        rm64_core::ControllerState::NEUTRAL,
        [(0_u16, 0_u16); 2],
        0_usize,
    );

    uart0.en_juego = true;

    loop {
        profiler::reset_subsystem_cycles();

        // Etapa 1: Entrada + Simulación N64 + Construcción de `LISTA` (disjunta de `&RENDER` y
        // `TILE_COLORS`, ejecutada en paralelo con el rasterizado + QSPI GDMA de `marca_vuelo` en Core 1).
        let (input, tap_xy, raw_touch_pts, raw_touch_len) = {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Objects);
            let n = uart0.lee_no_bloqueante(&mut buzon);
            for &b in &buzon[..n] {
                if b == b'v' || b == b'V' {
                    telemetria_activa = !telemetria_activa;
                    if telemetria_activa {
                        refrescar_pilas = true;
                    }
                } else {
                    teclado.tecla(b);
                }
                bytes_entrados += 1;
                ultimo_byte = b;
            }
            let serial_input = teclado.frame();
            let debe_leer_i2c = touch_cooldown > 0 || !touch_skip_odd;
            touch_skip_odd = !touch_skip_odd;

            let (touch_input, tap, pts_arr, pts_n) = if let Some(t) = touch_hw.as_mut() {
                if debe_leer_i2c {
                    let prev_pts = t.active_points();
                    let st = t.poll();
                    let cur_pts = t.active_points();
                    if cur_pts > 0 {
                        touch_cooldown = 16;
                    } else {
                        touch_cooldown = touch_cooldown.saturating_sub(1);
                    }
                    let nuevo_toque = if prev_pts == 0 && cur_pts > 0 {
                        Some(t.last_landscape())
                    } else {
                        None
                    };
                    let mut buf = [(0_u16, 0_u16); 2];
                    let slice = t.active_landscape_points();
                    let count = slice.len().min(2);
                    buf[..count].copy_from_slice(&slice[..count]);
                    cached_touch = (st, buf, count);
                    (st, nuevo_toque, buf, count)
                } else {
                    (cached_touch.0, None, cached_touch.1, cached_touch.2)
                }
            } else {
                (
                    rm64_core::ControllerState::NEUTRAL,
                    None,
                    [(0_u16, 0_u16); 2],
                    0_usize,
                )
            };
            (
                rm64_core::touch::merge_controllers(touch_input, serial_input),
                tap,
                pts_arr,
                pts_n,
            )
        };

        let step_out = {
            let _guard = profiler::ProfileGuard::new(profiler::Subsystem::Mario);
            // SAFETY: `Simulacion` y `LISTA` pertenecen exclusivamente a Core 0; Core 1 jamás los lee.
            let j = unsafe { &mut *JUEGO_PTR.load(Ordering::Relaxed) };
            let lista = unsafe { (*core::ptr::addr_of_mut!(LISTA)).assume_init_mut() };

            let out = consola.step_and_build(
                j,
                &mut save_session,
                archivo.as_ref(),
                &input,
                &raw_touch_pts[..raw_touch_len],
                tap_xy,
                lista,
            );

            let muffle_changed = out.underwater_muffle != prev_underwater_muffle;
            prev_underwater_muffle = out.underwater_muffle;
            if out.reset_red_coins_audio {
                push_audio_cmd(AudioCmd::ResetRedCoins);
            }
            if muffle_changed {
                push_audio_cmd(AudioCmd::SetMuffle(out.underwater_muffle));
            }
            if let Some(m) = out.sound_mode {
                push_audio_cmd(AudioCmd::SetSoundMode(m));
            }
            if let Some(tr) = out.music {
                push_audio_cmd(AudioCmd::PlayMusic(tr));
            }
            if let Some(s) = out.sfx {
                push_audio_cmd(AudioCmd::PlaySfx(s));
            }
            for s in out.extra_sfx.into_iter().flatten() {
                push_audio_cmd(AudioCmd::PlaySfx(s));
            }
            out
        };

        // Etapa 2: Incorporarse a `NEXT_RASTER_TILE` tras `BINS_LISTOS`, dejar los últimos 1..2
        // tiles ligeros a Core 1 para solapar `PreparaDibujo::construir` + `dynamic_mesh`, y
        // esperar `RASTER_HECHO == marca_vuelo` (liberación de `&RENDER`).
        let (dyn_mesh, t_prep_ciclos) = if en_vuelo {
            let t_wait_bins = profiler::ccount();
            while BINS_LISTOS.load(Ordering::Acquire) != marca_vuelo {
                if profiler::cycles_since(t_wait_bins) > CICLOS_ESPERA_BARRERA {
                    let e = CORE1_ETAPA.load(Ordering::Relaxed);
                    let _ = writeln!(
                        uart0,
                        "\r\nBARRERA BINS AGOTADA en el frame {marca_vuelo}: Core 1 en etapa {e} ({}) -> reiniciando",
                        etapa(e)
                    );
                    reinicio_seguro_tras_fallo();
                }
                core::hint::spin_loop();
            }

            {
                // SAFETY: entre `BINS_LISTOS == marca_vuelo` (`Acquire`) y `RASTER_HECHO == marca_vuelo`,
                // `RENDER` es 100 % inmutable en ambos núcleos (`&SoftwareRenderer`), `TILE_PRO`
                // es privado de Core 0, y cada `TILE_COLORS[t_idx]` tiene un único escritor.
                let render_shared = unsafe { &*core::ptr::addr_of!(RENDER) };
                let tile_pro = unsafe { &mut *core::ptr::addr_of_mut!(TILE_PRO) };
                let tmem_pro = unsafe { &mut *core::ptr::addr_of_mut!(TMEM_PRO) };
                let mut c0_raster = 0_u32;
                let mut c0_tiles = 0_u32;
                let mut c0_written = 0_u32;
                let mut c0_covered = 0_u32;

                loop {
                    let slot = NEXT_RASTER_TILE.fetch_add(1, Ordering::Relaxed) as usize;
                    if slot >= TILE_COUNT {
                        break;
                    }
                    let t_idx = unsafe { (*core::ptr::addr_of!(TILE_WORK_ORDER))[slot] as usize };
                    let tr = profiler::ccount();
                    let st = render_shared.rasteriza_tile_en_tmem(t_idx, tile_pro, Some(tmem_pro));
                    c0_raster = c0_raster.saturating_add(profiler::cycles_since(tr));
                    c0_tiles += 1;
                    c0_written = c0_written.saturating_add(st.written as u32);
                    c0_covered = c0_covered.saturating_add(st.covered as u32);

                    unsafe {
                        (*core::ptr::addr_of_mut!(TILE_COLORS))[t_idx] = tile_pro.color;
                    }
                    TILE_READY_MASK.fetch_or(1_u32 << t_idx, Ordering::Release);
                }

                CORE0_SOLO_RASTER.store(c0_raster, Ordering::Relaxed);
                CORE0_TILES_COUNT.store(c0_tiles, Ordering::Relaxed);
                CORE0_WRITTEN_PIXELS.store(c0_written, Ordering::Relaxed);
                CORE0_COVERED_PIXELS.store(c0_covered, Ordering::Relaxed);
            }

            // `&RENDER` ya se soltó en Core 0: precalcular `view × proj`, orden 3-bandas, `mvp` y
            // `aabb_fuera_de_frustum` mientras Core 1 termina el último tile LPT.
            let dm = consola.dynamic_mesh(archivo.as_ref());
            let tp0 = profiler::ccount();
            let lista_ref = unsafe { (*core::ptr::addr_of!(LISTA)).assume_init_ref() };
            prepara.construir(
                step_out.view,
                step_out.proj,
                lista_ref,
                meshes_psram_opt.or_else(|| archivo.and_then(|a| a.meshes())),
                bounds_psram_opt,
            );
            let t_prep = profiler::cycles_since(tp0);

            let t_espera = profiler::ccount();
            while RASTER_HECHO.load(Ordering::Acquire) != marca_vuelo {
                if profiler::cycles_since(t_espera) > CICLOS_ESPERA_BARRERA {
                    let e = CORE1_ETAPA.load(Ordering::Relaxed);
                    let _ = writeln!(
                        uart0,
                        "\r\nBARRERA RASTER AGOTADA en el frame {marca_vuelo}: el nucleo 1 esta en la etapa {e} ({})",
                        etapa(e)
                    );
                    let _ = writeln!(
                        uart0,
                        "  FRAME_LISTO={} BINS_LISTOS={} RASTER_HECHO={} FRAME_HECHO={} | pila del nucleo 1: {} B de {APP_CORE_STACK_SIZE} -> reiniciando",
                        FRAME_LISTO.load(Ordering::Relaxed),
                        BINS_LISTOS.load(Ordering::Relaxed),
                        RASTER_HECHO.load(Ordering::Relaxed),
                        FRAME_HECHO.load(Ordering::Relaxed),
                        pila_app_usada()
                    );
                    reinicio_seguro_tras_fallo();
                }
                core::hint::spin_loop();
            }
            (dm, t_prep)
        } else {
            let dm = consola.dynamic_mesh(archivo.as_ref());
            let tp0 = profiler::ccount();
            let lista_ref = unsafe { (*core::ptr::addr_of!(LISTA)).assume_init_ref() };
            prepara.construir(
                step_out.view,
                step_out.proj,
                lista_ref,
                meshes_psram_opt.or_else(|| archivo.and_then(|a| a.meshes())),
                bounds_psram_opt,
            );
            (dm, profiler::cycles_since(tp0))
        };

        // Etapa 3: Proyección 3D, iluminación entera, recorte y Binning del nuevo frame sobre
        // `&mut RENDER` en paralelo con la cola QSPI GDMA + VADPCM audio (`TILE_COLORS` -> `SPI2`) en Core 1.
        let (elapsed, elapsed_activo, emitir_telemetria) = {
            let j = unsafe { &*JUEGO_PTR.load(Ordering::Relaxed) };
            let lista = unsafe { (*core::ptr::addr_of!(LISTA)).assume_init_ref() };
            let render_mut = unsafe { &mut *core::ptr::addr_of_mut!(RENDER) };
            render_mut.set_backface_culling(true);
            render_mut.set_early_z(true);
            if let Some(solid) = j.level.level.solid_backdrop_for_area(j.level.area_index) {
                render_mut.set_clear_color(solid);
            } else {
                let (cielo_arriba, cielo_abajo) = j.level.level.sky_gradient();
                render_mut.set_sky_gradient(cielo_arriba, cielo_abajo);
                render_mut.set_skybox(
                    j.level.level.skybox_for_area(j.level.area_index),
                    j.camera.yaw.0,
                    j.camera.sky_pitch(),
                );
            }
            let uv_scroll = ((j.frame.wrapping_mul(2)) & 0x7FF) as i16;
            render_mut.set_uv_scroll(uv_scroll, uv_scroll);
            let t_geom = profiler::ccount();
            dibuja_el_mundo_preparado(render_mut, prepara, lista, dyn_mesh);
            GEOM_TOTAL.store(
                t_prep_ciclos.saturating_add(profiler::cycles_since(t_geom)),
                Ordering::Relaxed,
            );

            // Etapa 4: Retirar `marca_vuelo` (`FRAME_HECHO`) y regular cadencia N64 (`33,33 ms` = `30,00 Hz`)
            // enganchada en fase bidireccional (`±0,67 ms`) al pulso `TE` (`VBLANK` del ST77922).
            if en_vuelo {
                let t_espera_gdma = profiler::ccount();
                while FRAME_HECHO.load(Ordering::Acquire) != marca_vuelo {
                    let te_now = lcd_te.is_high();
                    if !te_prev_global && te_now {
                        te_pulsos = te_pulsos.wrapping_add(1);
                        last_te_edge = profiler::ccount();
                        tiene_fase_te = true;
                    }
                    te_prev_global = te_now;
                    if profiler::cycles_since(t_espera_gdma) > CICLOS_ESPERA_BARRERA {
                        let e = CORE1_ETAPA.load(Ordering::Relaxed);
                        let _ = writeln!(
                            uart0,
                            "\r\nBARRERA GDMA AGOTADA en el frame {marca_vuelo}: Core 1 en etapa {e} ({}) -> reiniciando",
                            etapa(e)
                        );
                        reinicio_seguro_tras_fallo();
                    }
                    core::hint::spin_loop();
                }
                rtc.rwdt.feed();

                let t_pacer0 = profiler::ccount();
                while (pacer_deadline.wrapping_sub(profiler::ccount()) as i32) > 0 {
                    let te_now = lcd_te.is_high();
                    if !te_prev_global && te_now {
                        let c_te = profiler::ccount();
                        te_pulsos = te_pulsos.wrapping_add(1);
                        last_te_edge = c_te;
                        tiene_fase_te = true;
                        let rem = pacer_deadline.wrapping_sub(c_te);
                        if rem <= 280_000 {
                            break;
                        }
                    }
                    te_prev_global = te_now;
                    core::hint::spin_loop();
                }
                let ciclos_pacer = profiler::cycles_since(t_pacer0);
                let ahora = profiler::ccount();
                let mut siguiente = pacer_deadline.wrapping_add(CICLOS_META_30FPS);
                if (ahora.wrapping_sub(siguiente) as i32) > 0 {
                    // El fotograma superó `33,33 ms`: rearmar desde `ahora` conservando enganche PLL a `TE`.
                    siguiente = ahora.wrapping_add(CICLOS_META_30FPS);
                }
                if tiene_fase_te && ahora.wrapping_sub(last_te_edge) < 12_000_000 {
                    // PLL bidireccional (`-160 000 .. +160 000` ciclos = `±0,67 ms`) hacia el múltiplo
                    // de `VBLANK` (`~4 000 000` c @ 60 Hz): adelanta o retrasa suavemente para seguir
                    // paneles ligeramente por debajo o por encima de 60 Hz y reenganchar tras retrasos.
                    const PERIODO_TE_NOM: u32 = 4_000_000;
                    let fase = siguiente.wrapping_sub(last_te_edge) % PERIODO_TE_NOM;
                    let err = if fase > (PERIODO_TE_NOM / 2) {
                        (fase as i32) - (PERIODO_TE_NOM as i32)
                    } else {
                        fase as i32
                    };
                    let ajuste = (-err / 4).clamp(-160_000, 160_000);
                    siguiente = siguiente.wrapping_add(ajuste as u32);
                }
                pacer_deadline = siguiente;

                let el = profiler::cycles_since(t0_vuelo);
                let el_act = el.saturating_sub(ciclos_pacer);
                let cur_key = (j.level.level as u8, j.level.area_index);
                if cur_key != area_stats_key {
                    // El fotograma de transición incluye `load_area` + `poblar_area` (carga única de nivel);
                    // reiniciamos el acumulador aquí para medir exclusivamente fotogramas reales del área,
                    // y refrescamos la marca de agua máxima de pila de Core 0 tras la carga.
                    area_stats_key = cur_key;
                    area_frames = 0;
                    area_act_sum = 0;
                    area_act_worst = 0;
                    area_act_hist = [0_u32; 128];
                    refrescar_pilas = true;
                } else {
                    area_frames = area_frames.saturating_add(1);
                    area_act_sum = area_act_sum.saturating_add(u64::from(el_act));
                    if el_act > area_act_worst {
                        area_act_worst = el_act;
                    }
                    let bin = ((el_act / 120_000) as usize).min(area_act_hist.len() - 1);
                    area_act_hist[bin] = area_act_hist[bin].saturating_add(1);
                }
                frame_count = marca_vuelo;
                t0_vuelo = profiler::ccount();
                (el, el_act, true)
            } else {
                t0_vuelo = profiler::ccount();
                pacer_deadline = t0_vuelo.wrapping_add(CICLOS_META_30FPS);
                (0, 0, false)
            }
        };

        // Etapa 5: Operaciones de `FlashSave` con Core 1 garantizado en reposo (`FRAME_HECHO` adquirido).
        let save_op = step_out.save_op;
        if !matches!(save_op, rm64_core::console_flow::ConsoleSaveOp::None) {
            AUDIO_PAUSE_REQ.store(true, Ordering::Release);
            let t_ack = profiler::ccount();
            while !AUDIO_PAUSED_ACK.load(Ordering::Acquire) {
                if profiler::cycles_since(t_ack) > 1_200_000 {
                    break;
                }
                core::hint::spin_loop();
            }
            match save_op {
                rm64_core::console_flow::ConsoleSaveOp::None => {}
                rm64_core::console_flow::ConsoleSaveOp::SelectAndLoadSlot(slot) => {
                    apuntar_ranura_guardado(&mut flash_save, slot);
                }
                rm64_core::console_flow::ConsoleSaveOp::FlushActiveSlot => {
                    if let Some(Err(e)) =
                        volcar_guardado(&mut flash_save, &mut save_session, &mut guardados_ok)
                    {
                        let _ = writeln!(uart0, "AVISO: fallo al guardar en flash: {e:?}");
                    }
                }
                rm64_core::console_flow::ConsoleSaveOp::CopySlot { src, dst } => {
                    let datos = consola.slot_files[src as usize];
                    copiar_ranura_guardado(
                        &mut flash_save,
                        dst,
                        &datos,
                        consola.active_slot,
                        &mut guardados_ok,
                    );
                }
                rm64_core::console_flow::ConsoleSaveOp::EraseSlot(slot) => {
                    borrar_ranura_guardado(&mut flash_save, slot, consola.active_slot);
                }
            }
            AUDIO_PAUSE_REQ.store(false, Ordering::Release);
            t0_vuelo = profiler::ccount();
            pacer_deadline = t0_vuelo.wrapping_add(CICLOS_META_30FPS);
        }

        // Etapa 6: Lanzar `FRAME_LISTO` para que Core 1 ordene los bins opacos + `TILE_WORK_ORDER`
        // (`BINS_LISTOS`) y arranque el rasterizado + QSPI GDMA mientras Core 0 vuelve a Etapa 1.
        NEXT_RASTER_TILE.store(TILE_COUNT as u32, Ordering::Relaxed);
        TILE_READY_MASK.store(0, Ordering::Relaxed);
        marca_vuelo = frame_count.wrapping_add(1);
        en_vuelo = true;
        FRAME_LISTO.store(marca_vuelo, Ordering::Release);

        let t1 = profiler::ccount();
        #[allow(clippy::manual_is_multiple_of)]
        if emitir_telemetria && telemetria_activa && (frame_count == 1 || frame_count % 30 == 0) {
            uart0.rearmar_usb();
            let _mario_c = profiler::get_subsystem_cycles(profiler::Subsystem::Mario);
            let _objects_c = profiler::get_subsystem_cycles(profiler::Subsystem::Objects);

            let raster_c = CORE1_RASTER_CYCLES.load(Ordering::Relaxed);
            let written_px = CORE0_WRITTEN_PIXELS
                .load(Ordering::Relaxed)
                .saturating_add(CORE1_WRITTEN_PIXELS.load(Ordering::Relaxed));
            let covered_px = CORE0_COVERED_PIXELS
                .load(Ordering::Relaxed)
                .saturating_add(CORE1_COVERED_PIXELS.load(Ordering::Relaxed));
            let raster_tris = CORE1_RASTERIZED_TRIS.load(Ordering::Relaxed);
            let culled_tris = CORE1_CULLED_TRIS.load(Ordering::Relaxed);
            let frustum_tris = CORE1_FRUSTUM_TRIS.load(Ordering::Relaxed);
            let worst_tile_c = CORE1_WORST_TILE_CYCLES.load(Ordering::Relaxed);
            let worst_tile_idx = CORE1_WORST_TILE_IDX.load(Ordering::Relaxed);

            let solo_raster_c0 = CORE0_SOLO_RASTER.load(Ordering::Relaxed);
            let solo_raster_c1 = CORE1_SOLO_RASTER.load(Ordering::Relaxed);
            let cpp = (solo_raster_c0.saturating_add(solo_raster_c1))
                .checked_div(written_px)
                .unwrap_or(0);

            let delta_30 = profiler::cycles_since(last_ccount);
            let n_ventana = u64::from(frame_count.saturating_sub(last_frame_count).max(1));
            let (avg_ms_x10, avg_fps_x10) = if frame_count > 1 && delta_30 > 0 {
                let ms10 = ((u64::from(delta_30) * 10) / (n_ventana * 240_000)) as u32;
                let fps10 = ((n_ventana * 2_400_000_000) / u64::from(delta_30)) as u32;
                (ms10, fps10)
            } else {
                let ms10 = elapsed / 24_000;
                let fps10 = (2_400_000_000_u64 / u64::from(elapsed.max(1))) as u32;
                (ms10, fps10)
            };
            let act_ms_x10 = elapsed_activo / 24_000;
            let act_fps_x10 = (2_400_000_000_u64 / u64::from(elapsed_activo.max(1))) as u32;

            let area_mean_x10 = if area_frames > 0 {
                ((area_act_sum * 10) / (u64::from(area_frames) * 240_000)) as u32
            } else {
                act_ms_x10
            };
            let area_worst_x10 = area_act_worst / 24_000;
            let area_p99_x10 = if area_frames > 0 {
                let umbral = (u64::from(area_frames) * 99).div_ceil(100);
                let mut acc = 0_u64;
                let mut p99_bin = area_act_hist.len() - 1;
                for (b_idx, &cnt) in area_act_hist.iter().enumerate() {
                    acc += u64::from(cnt);
                    if acc >= umbral {
                        p99_bin = b_idx;
                        break;
                    }
                }
                ((p99_bin as u32) * 5 + 5).min(area_worst_x10)
            } else {
                area_worst_x10
            };

            let _ = writeln!(
                uart0,
                "[FRAME {}] Core 0: {} c (activo {} c) | Core 1: {} c | Worst Tile #{}: {} c | CPP: {} c/px | Tris: {} rast / {} backface / {} frustum | Pixels: {} cov / {} wr | Delta30: {} c\r\n  FRAME: {}.{} ms ({}.{} FPS reales) | Trabajo activo: {}.{} ms (techo {}.{} FPS) | Area(n={}): media {}.{} ms, p99 {}.{} ms, peor {}.{} ms | TE: {}",
                frame_count,
                elapsed,
                elapsed_activo,
                raster_c,
                worst_tile_idx,
                worst_tile_c,
                cpp,
                raster_tris,
                culled_tris,
                frustum_tris,
                covered_px,
                written_px,
                delta_30,
                avg_ms_x10 / 10,
                avg_ms_x10 % 10,
                avg_fps_x10 / 10,
                avg_fps_x10 % 10,
                act_ms_x10 / 10,
                act_ms_x10 % 10,
                act_fps_x10 / 10,
                act_fps_x10 % 10,
                area_frames,
                area_mean_x10 / 10,
                area_mean_x10 % 10,
                area_p99_x10 / 10,
                area_p99_x10 % 10,
                area_worst_x10 / 10,
                area_worst_x10 % 10,
                te_pulsos,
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
            // El barrido `read_volatile` de 38,4 KiB de pilas de ambos núcleos costaba ~2,9 ms;
            // se mide una vez estabilizado el arranque (`frame_count <= 30`) o al reactivar `'v'`.
            if frame_count <= 30 || frame_count == 300 || refrescar_pilas {
                refrescar_pilas = false;
                PILA_APP_USADA.store(pila_app_usada(), Ordering::Relaxed);
                cached_pila_c0 = unsafe {
                    let base = core::ptr::addr_of!(__stack_chk_guard).add(1);
                    let palabras = PALABRAS_TENIDAS_CORE0.load(Ordering::Relaxed) as usize;
                    // Marca de agua real de Core 0 (`REN-03`): la pila crece desde `_stack_start_cpu0`
                    // hacia abajo (`base`), y a diferencia de Core 1 `esp-hal` no aloja ningún cierre
                    // en `base`, por lo que la primera palabra `!= PATRON_PILA` desde `base` hacia
                    // arriba marca la dirección más baja alcanzada jamás por el puntero de pila.
                    let primera_sucia = (0..palabras)
                        .find(|&i| base.add(i).read_volatile() != PATRON_PILA)
                        .unwrap_or(palabras);
                    let cima = core::ptr::addr_of!(_stack_start_cpu0) as usize;
                    let total = cima - base as usize;
                    (total.saturating_sub(primera_sucia * 4), total)
                };
            }

            if let Some(juego) = juego() {
                let p = juego.mario.pos;
                let va = juego.mario.active_visual_anim();
                let _ = writeln!(
                    uart0,
                    "  Mario: accion {:#06x} anim {:#04x} f{} vel {:.1} en ({}, {}, {}) | suelo {} | objetos {} | ordenes {}/{} | tris perdidos {} | bins {}",
                    juego.mario.action,
                    va.id.unwrap_or(0xFF),
                    va.frame,
                    juego.mario.forward_vel,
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
                let audio_chunks = AUDIO_PUSHED_CHUNKS.load(Ordering::Relaxed);
                let audio_underruns = AUDIO_UNDERRUNS.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "  Mando: {bytes_entrados} B serie ('{}') | tactil {} ded ({} fr, {},{}) | stick ({}, {}) | btn {:#06x} | audio {} blq (ur {}) | estrellas {} (saves {})",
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
                    audio_underruns,
                    save_session.file().total_stars(),
                    guardados_ok,
                );
                let tiles_c0 = CORE0_TILES_COUNT.load(Ordering::Relaxed);
                let tiles_c1 = CORE1_TILES_COUNT.load(Ordering::Relaxed);
                let panel = CORE1_PANEL.load(Ordering::Relaxed);
                let _ = writeln!(
                    uart0,
                    "  Reparto dinamico: C0 {}t ({} ms) + C1 {}t ({} ms) | panel {} ms | DMA fallidos: {}",
                    tiles_c0,
                    solo_raster_c0 / 240_000,
                    tiles_c1,
                    solo_raster_c1 / 240_000,
                    panel / 240_000,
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
                    g_total
                        .checked_div((raster_tris + culled_tris).max(1))
                        .unwrap_or(0),
                );

                let (usada0, total0) = cached_pila_c0;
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
            last_frame_count = frame_count;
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
    const USB_JTAG_EP1: *mut u32 = 0x6003_8000 as *mut u32;
    const USB_JTAG_CONF: *mut u32 = 0x6003_8004 as *mut u32;

    // SAFETY: registros MMIO de `UART0` y `USB_SERIAL_JTAG` ya inicializados, con tope de espera
    // acotado para que un endpoint USB sin host abierto jamás bloquee el manejador de pánico.
    unsafe {
        let mut vueltas = 0_u32;
        while (core::ptr::read_volatile(UART0_STATUS) >> 16) & 0x3FF >= 126 && vueltas < 100_000 {
            vueltas += 1;
            core::hint::spin_loop();
        }
        core::ptr::write_volatile(UART0_FIFO, u32::from(b));

        let mut usb_wait = 0_u32;
        while (core::ptr::read_volatile(USB_JTAG_CONF) & 0x02) == 0 && usb_wait < 20_000 {
            usb_wait += 1;
            core::hint::spin_loop();
        }
        if (core::ptr::read_volatile(USB_JTAG_CONF) & 0x02) != 0 {
            core::ptr::write_volatile(USB_JTAG_EP1, u32::from(b));
            if b == b'\n' {
                core::ptr::write_volatile(USB_JTAG_CONF, 1);
            }
        }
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
    reinicio_seguro_tras_fallo()
}

/// Concede `~20 ms` (`4 800 000` ciclos a `240 MHz`) para vaciar `UART0` / `USB_SERIAL_JTAG` y
/// ejecuta un reinicio limpio del SoC (`FIR-04` / `FIR-10`), impidiendo tanto que Core 0 mute
/// `RENDER` en carrera tras una barrera agotada como que un pánico deje la placa colgada sin WDT.
fn reinicio_seguro_tras_fallo() -> ! {
    let t0 = profiler::ccount();
    while profiler::cycles_since(t0) < 4_800_000 {
        core::hint::spin_loop();
    }
    esp_hal::system::software_reset()
}
