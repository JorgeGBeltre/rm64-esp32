//! Cola SPSC lock-free para la tubería dual-core (ADR-017).
//!
//! Permite la comunicación entre Core 0 (Lógica/Binning) y Core 1 (Rasterizado)
//! mediante un doble buffer sin locks ni cerrojos bloqueantes, garantizando que
//! el productor nunca sobrescriba un slot mientras el consumidor mantiene viva
//! su referencia de lectura.

use core::cell::UnsafeCell;
use core::ops::Deref;
use core::sync::atomic::{AtomicU32, Ordering};
use rm64_assets::DrawList;

/// Capacidad fija de buffers en vuelo en la cola SPSC.
const SLOT_COUNT: u32 = 2;

/// Doble buffer SPSC lock-free para intercambio de `DrawList` entre cores.
pub struct DualCoreFrameQueue {
    buffers: [UnsafeCell<DrawList>; SLOT_COUNT as usize],
    /// Índice del último frame completamente liberado por Core 1.
    read_index: AtomicU32,
    /// Índice del próximo slot a publicar por Core 0.
    write_index: AtomicU32,
}

/// Guarda RAII de lectura en Core 1.
///
/// Retiene la liberación de `read_index` hasta su `Drop`, impidiendo que Core 0
/// adquiera `&mut DrawList` sobre este mismo slot mientras Core 1 sigue leyéndolo.
pub struct FrameReadGuard<'a> {
    queue: &'a DualCoreFrameQueue,
    slot: usize,
    released_index: u32,
}

impl Deref for FrameReadGuard<'_> {
    type Target = DrawList;

    #[inline]
    fn deref(&self) -> &Self::Target {
        // SAFETY: `slot` fue publicado por Core 0 con `Ordering::Release` y `read_index` no
        // avanza hasta que esta guarda se destruye, por lo que Core 0 ve el slot ocupado.
        unsafe { &*self.queue.buffers[self.slot].get() }
    }
}

impl Drop for FrameReadGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        self.queue
            .read_index
            .store(self.released_index, Ordering::Release);
    }
}

// SAFETY: La sincronización de índices se gestiona mediante atómicos `Acquire` y `Release`,
// con `SLOT_COUNT = 2` acotando estrictamente qué slot pertenece al productor y cuál al lector.
unsafe impl Send for DualCoreFrameQueue {}
unsafe impl Sync for DualCoreFrameQueue {}

impl Default for DualCoreFrameQueue {
    fn default() -> Self {
        Self::new()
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

    /// (Core 0) Intenta obtener acceso exclusivo al buffer de escritura si hay un slot libre.
    ///
    /// Devuelve `None` cuando los dos buffers están ocupados (pendientes de consumir o en lectura
    /// activa por [`FrameReadGuard`] en Core 1), evitando aliasing `&mut` / `&` entre núcleos.
    #[inline]
    #[allow(clippy::mut_from_ref)] // Mutabilidad interior SPSC acotada por `write_idx - read_idx < SLOT_COUNT`
    pub fn try_prepare_write_buffer(&self) -> Option<&mut DrawList> {
        let write_idx = self.write_index.load(Ordering::Relaxed);
        let read_idx = self.read_index.load(Ordering::Acquire);
        if write_idx.wrapping_sub(read_idx) >= SLOT_COUNT {
            return None;
        }
        let idx = (write_idx % SLOT_COUNT) as usize;
        // SAFETY: `write_idx - read_idx < 2` tras `Acquire` sobre `read_index` garantiza que
        // Core 1 ya soltó cualquier `FrameReadGuard` previa sobre `idx`, y Core 0 es el único productor.
        Some(unsafe { &mut *self.buffers[idx].get() })
    }

    /// (Core 0) Espera hasta que exista un slot libre y devuelve su buffer mutable.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub fn prepare_write_buffer(&self) -> &mut DrawList {
        loop {
            if let Some(buf) = self.try_prepare_write_buffer() {
                return buf;
            }
            core::hint::spin_loop();
        }
    }

    /// (Core 0) Publica la `DrawList` escrita para que sea consumida por el Core 1.
    #[inline]
    pub fn publish_frame(&self) {
        let cur = self.write_index.load(Ordering::Relaxed);
        self.write_index
            .store(cur.wrapping_add(1), Ordering::Release);
    }

    /// (Core 1) Toma el siguiente frame publicado en orden FIFO si hay alguno pendiente.
    ///
    /// El slot permanece reservado hasta que se suelta la [`FrameReadGuard`] devuelta.
    #[inline]
    pub fn consume_frame(&self) -> Option<FrameReadGuard<'_>> {
        let write_idx = self.write_index.load(Ordering::Acquire);
        let read_idx = self.read_index.load(Ordering::Relaxed);

        if write_idx != read_idx {
            let slot = (read_idx % SLOT_COUNT) as usize;
            Some(FrameReadGuard {
                queue: self,
                slot,
                released_index: read_idx.wrapping_add(1),
            })
        } else {
            None
        }
    }

    /// (Core 1) Comprueba si hay un frame publicado pendiente de consumir.
    #[inline]
    #[must_use]
    pub fn has_new_frame(&self) -> bool {
        let write_idx = self.write_index.load(Ordering::Acquire);
        let read_idx = self.read_index.load(Ordering::Relaxed);
        write_idx != read_idx
    }

    /// Devuelve el índice del último frame liberado por el consumidor.
    #[inline]
    #[must_use]
    pub fn read_index(&self) -> u32 {
        self.read_index.load(Ordering::Relaxed)
    }
}
