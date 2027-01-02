//! El conductor de flash para la partida guardada.
//!
//! # Aquí no se decide nada
//!
//! Toda la lógica —qué registro es el bueno, dónde va el siguiente, cuándo toca borrar— vive
//! en `rm64_core::save::journal` y está comprobada sobre un array en memoria. Este fichero
//! solo lee, borra y escribe bytes.
//!
//! Está partido así porque **esto es lo único que no se puede probar sin una placa delante**.
//! Cuanto menos decida, menos hay que probar a mano.
//!
//! # `NorFlash`, y NO `Storage`: la diferencia rompe el cuaderno entero
//!
//! `embedded_storage` ofrece dos familias de traits y `FlashStorage` implementa las dos. La
//! fácil, [`embedded_storage::Storage`], **hace lectura-modificación-BORRADO-escritura del
//! sector completo en cada llamada**: lee los cuatro kilobytes, cambia los bytes que le pides,
//! borra el sector y lo vuelve a escribir.
//!
//! Usarla aquí destruiría las dos propiedades por las que existe el cuaderno de registros:
//!
//! - Un borrado por guardado en vez de uno por cada sesenta y cuatro. Peor que sobrescribir en
//!   el sitio, que era justo lo que se quería evitar.
//! - Un corte de corriente a mitad de añadir un registro dejaría el sector recién borrado: **se
//!   perdería la partida anterior**, que es exactamente el fallo contra el que se diseñó todo.
//!
//! La familia `NorFlash` expone lo que el hardware hace de verdad: `erase` borra y `write` solo
//! baja bits sobre zona ya borrada. Es la que cumple el contrato que `save::store` documenta.
//!
//! # Por qué borrar la flash no cuelga el chip: son TRES cosas, no una
//!
//! El código del juego se ejecuta desde la flash, y mientras un sector se borra no se pueden
//! leer instrucciones de ella. Que esto funcione no depende de un solo mecanismo:
//!
//! 1. **La rutina de borrado vive en la ROM**, no en la flash. `esp-storage` marca además sus
//!    envoltorios con `#[ram]` (`.rwtext`), pero eso solo cubre los envoltorios: todos sus
//!    llamantes —incluida esta misma función— siguen estando en flash.
//! 2. **Las interrupciones están enmascaradas** durante la operación, por la feature
//!    `critical-section` de `esp-storage`. Viene activada por defecto y este crate la declara
//!    explícitamente, porque las features se unifican en todo el grafo y otro crate podría
//!    apagarla sin que nada avisara.
//! 3. **El otro núcleo está aparcado**, por `multicore_auto_park`. Ver [`FlashSave::new`].
//!
//! Quita cualquiera de las tres y el fallo no es un error devuelto: es un cuelgue.
//!
//! **Los búferes van alineados a palabra.** Con `NorFlash` la alineación no es cosmética: un
//! búfer desalineado hace que `esp-storage` reserve cuatro kilobytes en la pila para copiar,
//! mientras que uno alineado se lee y se escribe directamente.

use core::sync::atomic::{AtomicBool, Ordering};

use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use esp_bootloader_esp_idf::partitions::{read_partition_table, PARTITION_TABLE_MAX_LEN};
use esp_hal::peripherals::FLASH;
use esp_hal::ram;
use esp_storage::FlashStorage;
use rm64_core::save::journal::{RECORD_SIZE, SECTOR_SIZE};
use rm64_core::save::store::SaveStorage;

/// Vuelca todas las líneas sucias de la DCache (PSRAM Octal de 8 MB) desde IRAM antes de que
/// las rutinas en ROM `esp_rom_spiflash_*` tomen el controlador MSPI compartido (`SPI0`/`SPI1`).
///
/// Técnica idéntica a `EspressoOS` (`kernel/src/drivers/flash.rs:132`): sin este vaciado previo,
/// una expulsión tardía de línea sucia de PSRAM mientras la ROM opera sobre la NOR Flash bloquea
/// el bus MSPI en chips `ESP32-S3-N16R8`.
#[ram]
fn sincronizar_dcache_psram() {
    unsafe extern "C" {
        fn Cache_WriteBack_All();
    }
    // SAFETY: `Cache_WriteBack_All` (`0x4000_16F8` en la ROM del ESP32-S3) se invoca desde IRAM
    // (`.rwtext`) con la pila en SRAM interna (`dram_seg`), vaciando de forma síncrona la DCache.
    unsafe {
        Cache_WriteBack_All();
    }
}

/// Cómo se llama la partición de la partida en `partitions.csv`.
///
/// **Se busca por nombre y no por tipo.** Buscar por tipo cogería la primera partición de
/// datos que hubiera, y el día que aparezca otra —una de recursos, por ejemplo— la partida se
/// escribiría encima de ella sin que nada avisara.
pub const SAVE_PARTITION_LABEL: &str = "savegame";

/// Que el nombre de arriba siga estando en la tabla que se flashea.
///
/// Es la única costura entre un fichero de texto y el código, y equivocarse no daría error de
/// compilación: la placa arrancaría y diría [`SetupError::MissingPartition`] al guardar.
const _: () = assert!(
    csv_declara(include_str!("../partitions.csv"), SAVE_PARTITION_LABEL),
    "partitions.csv no declara la partición de la partida"
);

/// Que el `espflash.toml` de la raíz siga apuntando a esta tabla y a los dieciséis megabytes.
///
/// # Por qué hace falta un guardián para un fichero de configuración
///
/// espflash busca su configuración en el directorio de trabajo y en el padre inmediato, y el
/// directorio de trabajo del runner es aquel desde el que se invocó cargo. Como el proyecto
/// documenta dos formas de flashear —desde el crate y desde la raíz con el alias—, hacen falta
/// **dos** `espflash.toml`, y nada obliga a que digan lo mismo.
///
/// Si divergen, el fallo es mudo: espflash cae a sus valores por defecto, escribe una cabecera de
/// 4 MB y una partición de aplicación de 1 MB, y no dice nada. La placa arranca, imprime
/// «SPI Flash Size: 4MB» y [`SetupError::MissingPartition`] aparece semanas después. Ese fue el
/// estado real de la placa hasta que se añadió el fichero de la raíz.
const _: () = {
    let raiz = include_str!("../../../espflash.toml");
    assert!(
        contiene(raiz, "crates/rm64-platform-esp/partitions.csv"),
        "el espflash.toml de la raíz no apunta a partitions.csv"
    );
    assert!(
        contiene(raiz, "size = \"16MB\""),
        "el espflash.toml de la raíz no fija el tamaño de flash en 16MB"
    );
};

/// Si `aguja` aparece en algún punto de `pajar`. Búsqueda ingenua, en `const`.
///
/// No distingue comentarios: encontrar la cadena dentro de un `#` sería un falso positivo. Se
/// acepta porque el coste de equivocarse por exceso es un guardián que no salta, no uno que
/// impide compilar algo correcto — y porque los comentarios de esos ficheros explican
/// precisamente por qué las claves valen lo que valen.
const fn contiene(pajar: &str, aguja: &str) -> bool {
    let (pajar, aguja) = (pajar.as_bytes(), aguja.as_bytes());
    if aguja.len() > pajar.len() {
        return false;
    }

    let mut i = 0;
    while i <= pajar.len() - aguja.len() {
        let mut j = 0;
        while j < aguja.len() && pajar[i + j] == aguja[j] {
            j += 1;
        }
        if j == aguja.len() {
            return true;
        }
        i += 1;
    }
    false
}

/// Busca una etiqueta al principio de alguna línea no comentada del CSV.
///
/// Comprueba el nombre y no el resto de la fila: el desplazamiento y el tamaño se leen de la
/// tabla en arranque, así que cambiarlos no rompe nada. Cambiar el nombre sí.
const fn csv_declara(csv: &str, etiqueta: &str) -> bool {
    let (csv, etq) = (csv.as_bytes(), etiqueta.as_bytes());

    let mut i = 0;
    let mut inicio_de_linea = true;
    while i < csv.len() {
        if inicio_de_linea && i + etq.len() < csv.len() {
            let mut j = 0;
            while j < etq.len() && csv[i + j] == etq[j] {
                j += 1;
            }
            // La coma evita que «savegame2» cuele como «savegame».
            if j == etq.len() && csv[i + j] == b',' {
                return true;
            }
        }
        inicio_de_linea = csv[i] == b'\n';
        i += 1;
    }
    false
}

/// Por qué no se pudo preparar el guardado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    /// La tabla de particiones no se pudo leer o no valida.
    ///
    /// Con la comprobación de MD5 activada —lo está—, esto incluye una tabla corrupta.
    PartitionTable,
    /// La tabla se leyó bien pero no declara la partición de la partida.
    ///
    /// Casi siempre significa que se flasheó sin pasar `partitions.csv`.
    MissingPartition,
    /// La partición existe pero es más pequeña que un sector.
    TooSmall,
    /// La partición no empieza en un múltiplo del sector de borrado.
    ///
    /// # Por qué se comprueba aquí y no cuando falle
    ///
    /// Sin esta comprobación el fallo llega **sesenta y cuatro partidas después** del cambio
    /// que lo causó: leer funciona, escribir funciona, y el primer borrado —el guardado que
    /// llena el cuaderno— falla para siempre con `NotAligned`. Nadie relacionaría eso con una
    /// línea de `partitions.csv` tocada semanas antes.
    Misaligned,
}

/// La flash de la placa, mirando solo al sector de la partida.
///
/// Toma el periférico, así que **solo puede existir una**: es lo que impide que dos partes del
/// juego escriban en la flash a la vez, que en NOR no es «se pisan» sino «se corrompe el
/// sector».
pub struct FlashSave<'d> {
    flash: FlashStorage<'d>,
    /// Dónde empieza la partición `savegame`, leído de la tabla en arranque (`0x9000`).
    base_addr: u32,
    /// Dirección del sector activo (`base_addr + slot * 4096`).
    addr: u32,
    /// Ranura activa `0..4` (`MARIO A..D`).
    slot: u8,
    /// Cuánto ocupa la partición completa (`28 672 B` = 7 sectores).
    len: u32,
}

impl<'d> FlashSave<'d> {
    /// Toma la flash y busca la partición de la partida.
    ///
    /// # Se llama UNA vez, en arranque
    ///
    /// Leer la tabla cuesta tres kilobytes de pila para el texto más otros cuatro que
    /// `esp-storage` reserva por dentro. Eso es aceptable arrancando y no lo es en medio del
    /// juego, así que la dirección se resuelve aquí y se guarda.
    ///
    /// # Falla en vez de adivinar
    ///
    /// Sin partición no hay dirección por defecto a la que caer. Una dirección inventada no
    /// daría error: escribiría encima de lo que hubiera —posiblemente el propio binario— y el
    /// juego se corrompería a sí mismo al guardar. Es mejor no poder guardar.
    ///
    /// # Errors
    ///
    /// Si la tabla no se lee, no declara la partición, o la declara más pequeña que un sector.
    ///
    /// # Panics
    ///
    /// `FlashStorage::new` deduce la capacidad del chip leyendo cuatro bytes de la cabecera
    /// del gestor de arranque en la dirección cero, y hace `unwrap()` sobre esa lectura. Si
    /// fallara —lo que significaría que el bus SPI no responde— esto entra en pánico.
    ///
    /// No hay pánico por pedir la flash dos veces: lo impide el sistema de tipos, porque el
    /// periférico se mueve.
    pub fn new(flash: FLASH<'d>) -> Result<Self, SetupError> {
        // **`multicore_auto_park` no es una optimización: sin él no se guarda nunca.**
        //
        // Borrar y escribir la flash exigen que ningún otro núcleo esté buscando instrucciones
        // en ella, y la estrategia que trae `esp-storage` por defecto ante eso es `Error`: si
        // el segundo núcleo está corriendo, TODA escritura y TODO borrado fallan con
        // `OtherCoreRunning`. Este proyecto arranca el segundo núcleo por diseño (ADR-017), así
        // que con el ajuste por defecto el síntoma sería «carga bien, no guarda jamás» — y solo
        // aparecería en la placa.
        //
        // `AutoPark` aparca el otro núcleo justo antes y lo despierta al terminar. La
        // alternativa, `Ignore`, es `unsafe` y solo vale si uno puede jurar que el otro núcleo
        // no toca la flash mientras tanto; aquí sí la toca, porque el código del juego vive en
        // ella.
        if FLASH_TOMADA.swap(true, Ordering::AcqRel) {
            return Err(SetupError::PartitionTable);
        }

        sincronizar_dcache_psram();
        let mut flash = FlashStorage::new(flash).multicore_auto_park();

        // SAFETY: `FLASH_TOMADA.swap(true, AcqRel)` garantiza que ninguna otra instancia de
        // `FlashSave` existe ni accede a `SECTOR_TEMPORAL`, y su alineación a 4 bytes evita
        // además que `esp-storage` reserve otro sector de 4 KiB en la pila de Core 0.
        let buf = unsafe {
            let s = &mut *core::ptr::addr_of_mut!(SECTOR_TEMPORAL);
            s.0[..PARTITION_TABLE_MAX_LEN].fill(0);
            &mut s.0[..PARTITION_TABLE_MAX_LEN]
        };
        let tabla =
            read_partition_table(&mut flash, buf).map_err(|_| SetupError::PartitionTable)?;

        let entrada = tabla
            .iter()
            .find(|e| e.label_as_str() == SAVE_PARTITION_LABEL)
            .ok_or(SetupError::MissingPartition)?;

        if (entrada.len() as usize) < SECTOR_SIZE {
            return Err(SetupError::TooSmall);
        }

        // El borrado exige una dirección múltiplo del sector. Ver `SetupError::Misaligned`.
        if !entrada.offset().is_multiple_of(SECTOR_SIZE as u32) {
            return Err(SetupError::Misaligned);
        }

        // Se copia la dirección y se sueltan tabla y búfer: esos tres kilobytes de pila no
        // tienen por qué sobrevivir al arranque.
        let (addr, len) = (entrada.offset(), entrada.len());

        Ok(Self {
            flash,
            base_addr: addr,
            addr,
            slot: 0,
            len,
        })
    }

    /// Cambia la ranura de guardado activa (`0..4` -> `MARIO A..D`), siempre dentro de `savegame`.
    pub fn set_slot(&mut self, slot: u8) -> bool {
        let offset_bytes = u32::from(slot).saturating_mul(SECTOR_SIZE as u32);
        if offset_bytes.saturating_add(SECTOR_SIZE as u32) > self.len {
            return false;
        }
        self.slot = slot;
        self.addr = self.base_addr + offset_bytes;
        true
    }

    /// Ranura activa `0..4` (`MARIO A..D`).
    #[must_use]
    pub const fn slot(&self) -> u8 {
        self.slot
    }

    /// Dónde quedó la partición. Útil para enseñarlo al arrancar.
    #[must_use]
    pub const fn addr(&self) -> u32 {
        self.addr
    }

    /// Cuánto ocupa la partición.
    #[must_use]
    pub const fn len(&self) -> u32 {
        self.len
    }

    /// Nunca: una partición más pequeña que un sector se rechaza en [`FlashSave::new`].
    ///
    /// Existe solo porque clippy exige que todo `len` tenga su `is_empty` al lado.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        false
    }
}

impl Drop for FlashSave<'_> {
    fn drop(&mut self) {
        FLASH_TOMADA.store(false, Ordering::Release);
    }
}

/// Un búfer del tamaño de un sector, alineado a palabra.
#[repr(C, align(4))]
struct SectorBuf([u8; SECTOR_SIZE]);

/// Guarda de unicidad para garantizar acceso exclusivo a [`SECTOR_TEMPORAL`].
static FLASH_TOMADA: AtomicBool = AtomicBool::new(false);

/// Búfer alineado de 4 KiB en `.dram2_uninit` para lecturas de `FlashSave` sin agotar `.stack`
/// en Core 0 (`store::load` / `store::save` ya mantienen su propio sector de 4 KiB en pila).
#[unsafe(link_section = ".dram2_uninit")]
static mut SECTOR_TEMPORAL: SectorBuf = SectorBuf([0; SECTOR_SIZE]);

/// Un búfer del tamaño de un registro, alineado a palabra.
///
/// **Existe para no gastar cuatro kilobytes de pila en mover sesenta y cuatro bytes.** Un
/// guardado ya mantiene vivo un sector entero en `save::store` mientras llama aquí; sumar otro
/// sector para copiar un registro duplicaba el pico de pila del momento más caro del juego.
#[repr(align(4))]
struct RecordBuf([u8; RECORD_SIZE]);

/// Ejecuta una operación de `esp-storage` con hasta 4 intentos para absorber fallos transitorios
/// del bus SPI NOR (`FIR-09`).
fn reintentar_flash<T, F: FnMut() -> Result<T, esp_storage::FlashStorageError>>(
    mut op: F,
) -> Result<T, esp_storage::FlashStorageError> {
    sincronizar_dcache_psram();
    let mut ultimo = match op() {
        Ok(v) => return Ok(v),
        Err(e) => e,
    };
    for _ in 1..4 {
        sincronizar_dcache_psram();
        match op() {
            Ok(v) => return Ok(v),
            Err(e) => ultimo = e,
        }
    }
    Err(ultimo)
}

impl SaveStorage for FlashSave<'_> {
    type Error = esp_storage::FlashStorageError;

    fn read_sector(&mut self, out: &mut [u8; SECTOR_SIZE]) -> Result<(), Self::Error> {
        let addr = self.addr;
        if (out.as_ptr() as usize).is_multiple_of(4) {
            return reintentar_flash(|| self.flash.read(addr, out));
        }
        // SAFETY: `&mut self` sobre la única instancia permitida por `FLASH_TOMADA` garantiza
        // acceso exclusivo a `SECTOR_TEMPORAL` durante toda la lectura.
        let buf = unsafe { &mut (*core::ptr::addr_of_mut!(SECTOR_TEMPORAL)).0 };
        reintentar_flash(|| self.flash.read(addr, buf))?;
        out.copy_from_slice(buf);
        Ok(())
    }

    fn erase_sector(&mut self) -> Result<(), Self::Error> {
        let addr = self.addr;
        reintentar_flash(|| self.flash.erase(addr, addr + SECTOR_SIZE as u32))
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) -> Result<(), Self::Error> {
        // **La escritura se acota al sector aquí y no en otro sitio.** El `check_bounds` de
        // `esp-storage` compara contra la capacidad de toda la flash, no contra la partición:
        // un desplazamiento pasado de rosca no daría error, escribiría dentro de la partición
        // siguiente — que es el propio firmware en ejecución. Hoy el cuaderno nunca pide tanto,
        // pero el conductor no puede fiarse de quien le llama para eso.
        if offset.saturating_add(bytes.len()) > SECTOR_SIZE {
            return Err(esp_storage::FlashStorageError::OutOfBounds);
        }

        // El registro entra alineado porque su tamaño y su desplazamiento son múltiplos de
        // cuatro por construcción del cuaderno. El relleno a 0xFF es por si algún día dejan de
        // serlo: en NOR, escribir unos no cambia ningún bit.
        let mut buf = RecordBuf([0xFF; RECORD_SIZE]);
        let n = bytes.len().min(buf.0.len());
        buf.0[..n].copy_from_slice(&bytes[..n]);

        let n = n.next_multiple_of(4);
        let dst = self.addr + offset as u32;
        reintentar_flash(|| self.flash.write(dst, &buf.0[..n]))
    }

    fn backup_before_erase(&mut self, record: &[u8; RECORD_SIZE]) -> Result<(), Self::Error> {
        // `FIR-09`: usar el último sector libre de `savegame` (`sector 6`, `0x6000..0x7000` dentro
        // de `28 KiB` mientras `MARIO A..D` ocupan `0..4`) como WAL atómico previo al borrado.
        let scratch_off = self.len.saturating_sub(SECTOR_SIZE as u32);
        if scratch_off < 4 * (SECTOR_SIZE as u32) {
            return Ok(());
        }
        let scratch_addr = self.base_addr + scratch_off;
        #[repr(align(4))]
        struct ScratchFrame([u8; RECORD_SIZE + 4]);
        let mut frame = ScratchFrame([0xFF; RECORD_SIZE + 4]);
        frame.0[0] = self.slot;
        frame.0[1] = !self.slot;
        frame.0[2] = 0xA5;
        frame.0[3] = 0x5A;
        frame.0[4..4 + RECORD_SIZE].copy_from_slice(record);
        reintentar_flash(|| {
            self.flash
                .erase(scratch_addr, scratch_addr + SECTOR_SIZE as u32)
        })?;
        reintentar_flash(|| self.flash.write(scratch_addr, &frame.0))
    }

    fn recover_from_backup(&mut self) -> Result<Option<[u8; RECORD_SIZE]>, Self::Error> {
        let scratch_off = self.len.saturating_sub(SECTOR_SIZE as u32);
        if scratch_off < 4 * (SECTOR_SIZE as u32) {
            return Ok(None);
        }
        let scratch_addr = self.base_addr + scratch_off;
        #[repr(align(4))]
        struct ScratchFrame([u8; RECORD_SIZE + 4]);
        let mut frame = ScratchFrame([0xFF; RECORD_SIZE + 4]);
        reintentar_flash(|| self.flash.read(scratch_addr, &mut frame.0))?;
        if frame.0[0] == self.slot
            && frame.0[1] == !self.slot
            && frame.0[2] == 0xA5
            && frame.0[3] == 0x5A
        {
            let mut rec = [0_u8; RECORD_SIZE];
            rec.copy_from_slice(&frame.0[4..4 + RECORD_SIZE]);
            Ok(Some(rec))
        } else {
            Ok(None)
        }
    }

    fn clear_backup(&mut self) -> Result<(), Self::Error> {
        let scratch_off = self.len.saturating_sub(SECTOR_SIZE as u32);
        if scratch_off < 4 * (SECTOR_SIZE as u32) {
            return Ok(());
        }
        let scratch_addr = self.base_addr + scratch_off;
        let zero_hdr = [0_u8; 4];
        reintentar_flash(|| self.flash.write(scratch_addr, &zero_hdr))
    }
}

/// Que `csv_declara` no diga que sí a cualquier cosa.
///
/// **Van como aserciones constantes y no como `#[test]`.** Este crate solo compila para
/// Xtensa, así que sus pruebas nunca se ejecutarían; así se comprueban al construir, que es
/// cuando importa, y en la misma pasada que la comprobación de arriba.
const _: () = {
    const EJEMPLO: &str = "# comentario\nsavegame,   data, undefined, 0x9000, 0x7000,\n";

    assert!(csv_declara(EJEMPLO, "savegame"));
    // Un prefijo no vale: se exige la coma detrás.
    assert!(!csv_declara(EJEMPLO, "save"));
    assert!(!csv_declara(EJEMPLO, "savegame2"));
    assert!(!csv_declara(EJEMPLO, "factory"));
    // Y una etiqueta que solo sale en un comentario no está declarada.
    assert!(!csv_declara("# savegame, data, ...\n", "savegame"));
};
