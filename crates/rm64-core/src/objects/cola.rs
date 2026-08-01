//! La cola de objetos pendientes de crear.
//!
//! # Por qué hace falta una cola y no vale llamar a `spawn`
//!
//! Un objeto nace de algo que le pasa a otro: un Goomba muere y suelta monedas, un Bob-omb
//! estalla. O sea que la petición ocurre **dentro del bucle que recorre el pool**, y ahí
//! `ObjectPool::spawn` no se puede llamar: buscar una ranura libre necesita mirar el array entero
//! mientras el bucle ya lo tiene prestado. No es un capricho del comprobador de préstamos —en C
//! el mismo código funciona porque las listas son enlazadas—, pero con un array plano el conflicto
//! es real: `spawn` podría reutilizar la ranura que el bucle está a punto de visitar.
//!
//! La cola resuelve las dos cosas: se apunta la intención, que no toca el pool, y se materializa
//! al terminar el recorrido.
//!
//! # Cuándo corre el objeto nuevo
//!
//! **El mismo frame**, y eso sale de la referencia. `try_allocate_object`
//! (`game/spawn_object.c:79`) inserta **al final** de la lista de destino, y
//! `update_objects_starting_at` la recorre hacia delante hasta dar la vuelta: el nodo recién
//! añadido queda por delante del cursor y se visita.
//!
//! Y entre listas pasa lo mismo si la de destino va después. Un Goomba está en
//! `OBJ_LIST_GENACTOR` y las monedas que suelta en `OBJ_LIST_LEVEL`, que se actualiza más tarde
//! (`sObjectListUpdateOrder`, `object_list_processor.c:172`), así que la moneda tiene su primer
//! frame de vida el mismo frame en que el Goomba muere.
//!
//! Aquí el pool es plano y no hay diez listas, así que la regla se traduce a: **lo que se
//! encole durante el recorrido corre al drenar, en el mismo frame**.

use rm64_math::Vec3f;

use super::BehaviorType;

/// Cuántas creaciones caben pendientes en un frame.
///
/// # De dónde sale el número
///
/// El caso peor razonable es un Bob-omb estallando junto a varios Goombas: cada muerte pide sus
/// monedas de botín —cinco por Goomba en la referencia, `SET_INT(oNumLootCoins, 5)`— más la
/// neblina. Treinta y dos deja sitio a seis muertes simultáneas con su botín completo.
///
/// Pasarse **no corrompe nada**: lo que no cabe se cuenta y se dice. Ver [`SpawnQueue::pedir`].
pub const CAPACIDAD_COLA: usize = 32;

/// Una creación pedida y todavía no hecha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeticionSpawn {
    /// Dónde nace.
    pub pos: Vec3f,
    /// Con qué comportamiento.
    pub behavior: BehaviorType,
    /// Velocidad vertical inicial.
    ///
    /// El botín sale hacia arriba: la referencia le pone `oCoinBaseVelY` y por eso las monedas
    /// de un enemigo saltan en vez de aparecer en el suelo.
    pub vel_y: f32,
}

/// Las creaciones pendientes de un frame.
///
/// Tamaño fijo y sin asignación (ADR-012).
#[derive(Clone, Copy, Debug)]
pub struct SpawnQueue {
    peticiones: [PeticionSpawn; CAPACIDAD_COLA],
    largo: usize,
    perdidas: u32,
}

impl Default for SpawnQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl SpawnQueue {
    /// Una cola vacía.
    #[must_use]
    pub const fn new() -> Self {
        const VACIA: PeticionSpawn = PeticionSpawn {
            pos: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            vel_y: 0.0,
        };
        Self {
            peticiones: [VACIA; CAPACIDAD_COLA],
            largo: 0,
            perdidas: 0,
        }
    }

    /// Apunta una creación. Devuelve si cupo.
    ///
    /// **Lo que no cabe se cuenta y no se calla.** Un objeto que no llega a existir es geometría
    /// y lógica que el jugador debería ver y no ve; enterarse por el contador es mucho mejor que
    /// enterarse porque un enemigo no soltó sus monedas una vez de cada veinte.
    pub fn pedir(&mut self, pos: Vec3f, behavior: BehaviorType, vel_y: f32) -> bool {
        if self.largo >= CAPACIDAD_COLA {
            self.perdidas += 1;
            return false;
        }

        self.peticiones[self.largo] = PeticionSpawn {
            pos,
            behavior,
            vel_y,
        };
        self.largo += 1;
        true
    }

    /// Las peticiones apuntadas.
    #[must_use]
    pub fn pendientes(&self) -> &[PeticionSpawn] {
        &self.peticiones[..self.largo]
    }

    /// Cuántas hay.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.largo
    }

    /// Si no hay ninguna.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.largo == 0
    }

    /// Cuántas se han perdido por no caber, desde que existe la cola.
    ///
    /// No se reinicia al vaciar: es un contador de presupuesto, no de frame.
    #[must_use]
    pub const fn perdidas(&self) -> u32 {
        self.perdidas
    }

    /// Vacía la cola sin tocar el contador de perdidas.
    pub const fn vaciar(&mut self) {
        self.largo = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Lo que se pide se guarda, en orden.**
    ///
    /// El orden importa: las ranuras se reparten por orden de llegada, así que dos monedas de
    /// dos enemigos distintos no se pueden intercambiar sin cambiar qué ranura ocupa cada una,
    /// y la ranura decide el orden de actualización.
    #[test]
    fn las_peticiones_se_guardan_en_orden() {
        let mut c = SpawnQueue::new();
        assert!(c.is_empty());

        assert!(c.pedir(Vec3f::new(1.0, 2.0, 3.0), BehaviorType::Coin, 30.0));
        assert!(c.pedir(Vec3f::new(4.0, 5.0, 6.0), BehaviorType::Goomba, 0.0));

        assert_eq!(c.len(), 2);
        assert_eq!(c.pendientes()[0].pos.x, 1.0);
        assert_eq!(c.pendientes()[0].vel_y, 30.0);
        assert_eq!(c.pendientes()[1].behavior, BehaviorType::Goomba);
    }

    /// **Lo que no cabe se cuenta.**
    ///
    /// Un objeto que no llega a existir no da error en ninguna parte: sencillamente falta. El
    /// contador es lo único que lo distingue de que nadie lo pidiera.
    #[test]
    fn lo_que_no_cabe_se_declara() {
        let mut c = SpawnQueue::new();
        for _ in 0..CAPACIDAD_COLA {
            assert!(c.pedir(Vec3f::ZERO, BehaviorType::Coin, 0.0));
        }

        assert!(!c.pedir(Vec3f::ZERO, BehaviorType::Coin, 0.0), "ya no cabe");
        assert_eq!(c.perdidas(), 1);
        assert_eq!(c.len(), CAPACIDAD_COLA, "y no crece");
    }

    /// **Vaciar deja la cola lista y conserva el contador.**
    ///
    /// Las pérdidas son un dato de presupuesto que se acumula durante la partida; reiniciarlas
    /// cada frame las haría invisibles, que es justo lo que no se quiere.
    #[test]
    fn vaciar_no_borra_el_contador() {
        let mut c = SpawnQueue::new();
        for _ in 0..=CAPACIDAD_COLA {
            c.pedir(Vec3f::ZERO, BehaviorType::Coin, 0.0);
        }
        assert_eq!(c.perdidas(), 1);

        c.vaciar();
        assert!(c.is_empty());
        assert_eq!(c.perdidas(), 1, "el contador sobrevive");
    }
}
