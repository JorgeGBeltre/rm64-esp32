//! Plataforma ESP32-S3 — el target de restricción del proyecto.
//!
//! Aquí no se desarrolla el motor: la lógica de juego se construye y se valida en
//! PC y Pi, y llega a esta capa ya correcta (ADR-001). Lo que este crate aporta y
//! ninguna otra plataforma puede aportar es el **número de rendimiento real**.
//!
//! # El profiler primero
//!
//! Antes de escribir una línea de renderizado, [`profiler::ccount`] debe funcionar.
//! Los tres números que gobiernan el proyecto (ciclos por píxel, ancho de banda del
//! panel, memoria interna) son hoy estimaciones, y el trabajo de M1/E0 es
//! convertirlos en mediciones. Todo lo demás se planifica contra esa tabla.
//!
//! # Herencia de EspressoOS
//!
//! De ese proyecto se canibalizan **conocimiento y drivers**, no arquitectura
//! (ADR-013). Lo que transfiere directamente:
//!
//! - la receta de toolchain: `-Tlinkall.x`, `-nostartfiles`, `build-std` con
//!   `compiler-builtins-mem`
//! - `#[link_section = ".rwtext"]` para residencia en IRAM
//! - las llamadas a ROM `Cache_WriteBack_All` / `Cache_Invalidate_ICache_All`
//! - `esp_hal::init` con `PsramConfig` y `psram_raw_parts`
//! - `CpuControl::start_app_core` con un `Stack` estático, para ADR-017
//!
//! Y lo que explícitamente **no** transfiere: el scheduler, el VFS, el heap global,
//! `esp-wifi`, y el `Mutex` que deshabilita interrupciones durante todo el guard —
//! inaceptable dentro de un frame budget fijo.

#![no_std]
#![warn(missing_docs)]
// El `asm!` de Xtensa lo necesita. Sin esto, `ccount()` no compila y el proyecto se
// queda sin instrumentación, que es la precondición de todo el trabajo de
// rendimiento. EspressoOS declara la misma feature en su `main.rs`.
#![feature(asm_experimental_arch)]

/// El blob de recursos incrustado en la flash mapeada.
pub mod assets_flash;
/// Driver de salida de audio ES8311 (I2C 0x18) + I2S0 GDMA circular.
pub mod audio_es8311;
/// Drivers de pantalla ST7796S, ST77922 QSPI e i8080 LCD_CAM.
pub mod display;
/// Drivers de controles 74HC165, ADC1 y panel táctil capacitivo I2C.
pub mod input;

/// Instrumentación de ciclos. Ver PERFORMANCE_GUIDE.md §3.
pub mod profiler {
    /// Lee `CCOUNT`, el contador de ciclos del LX7.
    ///
    /// Es **por core** y envuelve cada ~18 s a 240 MHz, así que las diferencias se
    /// calculan siempre con [`cycles_since`].
    #[inline(always)]
    #[must_use]
    pub fn ccount() -> u32 {
        let v: u32;
        // SAFETY: `rsr.ccount` lee un registro especial de la CPU a un registro de
        // propósito general. No toca memoria (`nomem`), no usa la pila (`nostack`), y
        // no tiene efectos secundarios más allá de escribir el destino. Es la única
        // forma de leer este contador: Rust no expone intrínseca para él.
        unsafe {
            core::arch::asm!("rsr.ccount {0}", out(reg) v, options(nomem, nostack));
        }
        v
    }

    /// Ciclos transcurridos desde una lectura previa de [`ccount`].
    #[inline(always)]
    #[must_use]
    pub fn cycles_since(start: u32) -> u32 {
        ccount().wrapping_sub(start)
    }

    /// Subsistemas cuantificados para presupuestos de ciclos (ADR-024).
    #[repr(u8)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Subsystem {
        /// Física y máquina de estados de Mario.
        Mario = 0,
        /// Colisión espacial y consultas de superficie.
        Collision = 1,
        /// Cálculo de matriz de cámara.
        Camera = 2,
        /// Comportamiento de entidades y objetos.
        Objects = 3,
        /// Rasterización por software y binning de tiles.
        Raster = 4,
        /// Transferencia DMA y sincronización TE con la pantalla.
        DMA = 5,
    }

    /// Presupuesto estricto de ciclos por subsistema (ADR-024).
    pub struct FrameBudget {
        /// Presupuesto de Mario (<= 8,000 ciclos).
        pub mario: u32,
        /// Presupuesto de colisión (<= 15,000 ciclos).
        pub collision: u32,
        /// Presupuesto de cámara (<= 4,000 ciclos).
        pub camera: u32,
        /// Presupuesto de objetos (<= 25,000 ciclos).
        pub objects: u32,
        /// Presupuesto del rasterizador por tile (<= 1,200,000 ciclos).
        pub raster: u32,
        /// Presupuesto de DMA (<= 500 ciclos).
        pub dma: u32,
    }

    /// Contrato oficial de presupuestos de ciclos para ESP32-S3 (ADR-024).
    pub const BUDGET_ESP32S3: FrameBudget = FrameBudget {
        mario: 8_000,
        collision: 15_000,
        camera: 4_000,
        objects: 25_000,
        raster: 1_200_000,
        dma: 500,
    };

    use core::sync::atomic::{AtomicU32, Ordering};

    /// Contadores estáticos atómicos de ciclos medidos por subsistema en el frame activo.
    ///
    /// Atómicos (`Relaxed`) en lugar de `static mut` sin sincronización: evita comportamiento
    /// indefinido (carrera de datos) si `ProfileGuard` se suelta en Core 1 mientras Core 0 lee o
    /// reinicia los contadores del frame.
    static SUBSYSTEM_CYCLES: [AtomicU32; 6] = [
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
    ];

    /// Registra la muestra de ciclos transcurridos para un subsistema.
    #[inline(always)]
    pub fn record_subsystem_cycles(subsystem: Subsystem, elapsed: u32) {
        SUBSYSTEM_CYCLES[subsystem as usize].fetch_add(elapsed, Ordering::Relaxed);
    }

    /// Retorna los ciclos acumulados en el frame para un subsistema dado.
    #[inline(always)]
    #[must_use]
    pub fn get_subsystem_cycles(subsystem: Subsystem) -> u32 {
        SUBSYSTEM_CYCLES[subsystem as usize].load(Ordering::Relaxed)
    }

    /// Resetea los acumuladores de ciclos por subsistema para el nuevo frame.
    #[inline(always)]
    pub fn reset_subsystem_cycles() {
        for slot in &SUBSYSTEM_CYCLES {
            slot.store(0, Ordering::Relaxed);
        }
    }

    /// Guard de perfilado RAII zero-overhead en no_std (ADR-024).
    pub struct ProfileGuard {
        /// Subsistema bajo medición.
        pub subsystem: Subsystem,
        /// Ciclo de inicio.
        pub start: u32,
    }

    impl ProfileGuard {
        /// Crea una nueva guarda de perfilado.
        #[inline(always)]
        #[must_use]
        pub fn new(subsystem: Subsystem) -> Self {
            Self {
                subsystem,
                start: ccount(),
            }
        }
    }

    impl Drop for ProfileGuard {
        #[inline(always)]
        fn drop(&mut self) {
            let elapsed = cycles_since(self.start);
            record_subsystem_cycles(self.subsystem, elapsed);
        }
    }
}

/// Macro para perfilar un ámbito mediante RAII sin costo en release cuando no se usa (ADR-024).
#[macro_export]
macro_rules! profile_scope {
    ($subsystem:expr) => {
        let _guard = $crate::profiler::ProfileGuard::new($subsystem);
    };
}

pub mod save_flash;
pub mod spsc;
pub use spsc::DualCoreFrameQueue;

/// Presupuesto de memoria del target. Ver ARCHITECTURE.md §4.1.
pub mod budget {
    /// SRAM interna presupuestada.
    pub const SRAM_BUDGET: usize = 281 * 1024;

    /// Límite duro de SRAM interna. El test de presupuesto falla el build al
    /// excederlo: es un test, no un informe (PERFORMANCE_GUIDE.md §7.4).
    pub const SRAM_HARD_LIMIT: usize = 320 * 1024;

    /// IRAM presupuestada para el hot path.
    pub const IRAM_BUDGET: usize = 32 * 1024;

    /// Presupuesto de ciclos por frame a 25 fps: 240 MHz × 2 cores / 25.
    pub const FRAME_CYCLES: u32 = 19_200_000;

    /// Presupuesto por core.
    pub const FRAME_CYCLES_PER_CORE: u32 = FRAME_CYCLES / 2;

    // ---------------------------------------------------------------------------
    // Estas comprobaciones son `const _`, no `#[cfg(test)]`, y la razón es concreta:
    // este crate SOLO se compila para `xtensa-esp32s3-none-elf`, donde no existe el
    // crate `test` (`build-std = ["core"]`, PERFORMANCE_GUIDE §9.1). Un módulo
    // `#[cfg(test)]` aquí no se ejecutaría nunca — ni en el host, porque el crate no
    // está en `default-members`, ni en el target, porque no hay harness.
    //
    // Como aserciones de compilación se verifican en cada build del target, que es
    // mejor de lo que darían unos tests: no hay forma de olvidarse de correrlos.
    //
    // Los presupuestos MEDIDOS (picos reales de SRAM, ciclos por píxel) son otra cosa y
    // sí necesitan ejecutarse en la placa; llegan en M5 y M8 según
    // CODING_GUIDELINES §7.
    // ---------------------------------------------------------------------------

    const _: () = assert!(
        SRAM_BUDGET < SRAM_HARD_LIMIT,
        "el presupuesto de SRAM interna no puede exceder su propio límite duro"
    );

    const _: () = assert!(
        FRAME_CYCLES == 240_000_000 * 2 / 25,
        "FRAME_CYCLES debe derivar de 240 MHz × 2 cores a 25 fps (PERFORMANCE_GUIDE §2.1)"
    );

    const _: () = assert!(
        FRAME_CYCLES_PER_CORE == 9_600_000,
        "el presupuesto por core es la mitad del de frame"
    );

    const _: () = assert!(
        IRAM_BUDGET < SRAM_BUDGET,
        "el hot path en IRAM es parte de la SRAM interna, no algo aparte"
    );
}
