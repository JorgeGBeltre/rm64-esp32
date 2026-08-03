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

/// Drivers de pantalla ST7796S e i8080 LCD_CAM.
pub mod display;
/// Drivers de controles 74HC165 y ADC1.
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
    ///
    /// `wrapping_sub` es **obligatorio**. Una resta normal produce medidas absurdas
    /// al cruzar el wrap de los ~18 s, y el bug es intermitente — o sea, de los que
    /// cuestan una tarde en encontrar. Está en la tabla de diagnóstico de
    /// PERFORMANCE_GUIDE §8 por ese motivo.
    #[inline(always)]
    #[must_use]
    pub fn cycles_since(start: u32) -> u32 {
        ccount().wrapping_sub(start)
    }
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
