//! Cola SPSC lock-free para la tubería dual-core (ADR-017).
//!
//! Permite la comunicación entre Core 0 (Lógica/Binning) y Core 1 (Rasterizado)
//! mediante un doble buffer sin locks ni cerrojos bloqueantes.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU32, Ordering};
use rm64_assets::DrawList;

/// Doble buffer SPSC lock-free para intercambio de `DrawList` entre cores.
pub struct DualCoreFrameQueue {
    buffers: [UnsafeCell<DrawList>; 2],
    read_index: AtomicU32,
    write_index: AtomicU32,
}

// SAFETY: La sincronización de índices se gestiona mediante atómicos `Acquire` y `Release`.
unsafe impl Send for DualCoreFrameQueue {}
unsafe impl Sync for DualCoreFrameQueue {}

impl Default for DualCoreFrameQueue {
    fn default() -> Self {
        Self {
            buffers: [
                UnsafeCell::new(DrawList::new()),
                UnsafeCell::new(DrawList::new()),
            ],
            read_index: AtomicU32::new(0),
            write_index: AtomicU32::new(0),
        }
    }
}

impl DualCoreFrameQueue {
    /// Crea una nueva cola dual-core lock-free.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buffers: [
                UnsafeCell::new(DrawList::new()),
                UnsafeCell::new(DrawList::new()),
            ],
            read_index: AtomicU32::new(0),
            write_index: AtomicU32::new(0),
        }
    }


    /// (Core 0) Obtiene un puntero mutable al buffer de escritura del frame actual.
    #[inline]
    #[allow(clippy::mut_from_ref)] // Mutabilidad interior por UnsafeCell para la cola SPSC lock-free (ADR-017)
    pub fn prepare_write_buffer(&self) -> &mut DrawList {
        let idx = (self.write_index.load(Ordering::Relaxed) % 2) as usize;
        // SAFETY: Core 0 es el único escritor del buffer apuntado por write_index.
        unsafe { &mut *self.buffers[idx].get() }
    }

    /// (Core 0) Publica la `DrawList` escrita para que sea consumida por el Core 1.
    #[inline]
    pub fn publish_frame(&self) {
        self.write_index.fetch_add(1, Ordering::Release);
    }

    /// (Core 1) Lee la última `DrawList` publicada si hay un frame nuevo disponible.
    #[inline]
    pub fn consume_frame(&self) -> Option<&DrawList> {
        let write_idx = self.write_index.load(Ordering::Acquire);
        let read_idx = self.read_index.load(Ordering::Relaxed);

        if write_idx > read_idx {
            let idx = ((write_idx - 1) % 2) as usize;
            self.read_index.store(write_idx, Ordering::Relaxed);
            // SAFETY: Core 1 es el único lector del buffer publicado.
            unsafe { Some(&*self.buffers[idx].get()) }
        } else {
            None
        }
    }

    /// (Core 1) Comprueba si hay un frame publicado pendiente de consumir.
    #[inline]
    pub fn has_new_frame(&self) -> bool {
        let write_idx = self.write_index.load(Ordering::Acquire);
        let read_idx = self.read_index.load(Ordering::Relaxed);
        write_idx > read_idx
    }

    /// Devuelve el índice del frame actual en lectura.
    #[inline]
    pub fn read_index(&self) -> u32 {
        self.read_index.load(Ordering::Relaxed)
    }
}


