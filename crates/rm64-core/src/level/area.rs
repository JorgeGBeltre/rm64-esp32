//! Nodos de destino y carga de áreas: dónde acaba Mario tras un aviso.
//!
//! Reimplementación de `initiate_warp` (`game/level_update.c`) y `area_get_warp_node`
//! (`game/area.c`). Ver ADR-002.
//!
//! # Cuánto se recarga depende de a dónde se vaya
//!
//! Un aviso no siempre cuesta lo mismo. La referencia lo clasifica en tres, y esa
//! clasificación decide si hay que recargar el nivel entero, solo el área, o nada:
//!
//! | Destino | Tipo | Qué se recarga |
//! |---|---|---|
//! | otro nivel | cambio de nivel | todo |
//! | otra área del mismo | cambio de área | la geometría del área |
//! | la misma área | misma área | nada, solo se mueve a Mario |
//!
//! En el ESP32 esa diferencia importa mucho más que en una N64: recargar un nivel entero es
//! leer megabytes de flash, y moverse dentro del área no lee nada.

/// Cuánto hay que recargar para servir un aviso.
///
/// Valores de `game/level_update.h:38-41`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum WarpType {
    /// No hay aviso en curso.
    #[default]
    NotWarping = 0,
    /// Otro nivel: se recarga todo.
    ChangeLevel = 1,
    /// Otra área del mismo nivel: se recarga su geometría.
    ChangeArea = 2,
    /// La misma área: solo se mueve a Mario.
    SameArea = 3,
}

/// Identificadores de nodo con significado especial.
///
/// Valores de `game/level_update.h:113-121`. Los nodos normales van por debajo de `0xF0`;
/// estos ocupan el rango alto para que no colisionen con los que pone un nivel.
pub mod nodes {
    /// Destino al salir con una estrella.
    pub const SUCCESS: u8 = 0xF0;
    /// Destino al morir.
    pub const DEATH: u8 = 0xF1;
    /// Destino del nivel de la gorra alada.
    pub const TOTWC: u8 = 0xF2;
    /// Destino de un suelo de aviso.
    pub const WARP_FLOOR: u8 = 0xF3;
    /// Primer nodo de créditos.
    pub const CREDITS_START: u8 = 0xF8;
    /// Nodo de créditos siguiente.
    pub const CREDITS_NEXT: u8 = 0xF9;
    /// Último nodo de créditos.
    pub const CREDITS_END: u8 = 0xFA;

    /// A partir de aquí, un nodo es de créditos.
    ///
    /// **Y eso fuerza recarga de nivel completa**, sin mirar siquiera si el destino es el
    /// mismo sitio. Es la primera comprobación de la clasificación, por delante de todo.
    pub const CREDITS_MIN: u8 = CREDITS_START;
}

/// Un nodo de destino tal y como lo declara un nivel.
///
/// Equivalente a `struct WarpNode`. Cuatro bytes: quién es y a dónde manda.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WarpNodeEntry {
    /// Identificador dentro del área.
    pub id: u8,
    /// Nivel de destino.
    pub dest_level: u8,
    /// Área de destino.
    pub dest_area: u8,
    /// Nodo de destino dentro de esa área.
    pub dest_node: u8,
}

/// Cuántos nodos de destino admite un área.
///
/// La referencia usa una lista enlazada sin tope. Aquí es un array fijo porque no hay
/// asignación dinámica (ADR-012).
///
/// **Cuarenta y no treinta y dos.** El área más poblada del juego —la primera planta del
/// castillo— declara treinta y un nodos, que caben en treinta y dos por un solo hueco. Un
/// margen de uno no es margen: cualquier cosa que añada un nodo lo desborda, y desbordar
/// significa que un aviso deja de resolver. Hay un test que carga esa área de verdad y fija
/// el dato, para que se vea si algún día se acerca al tope.
pub const MAX_WARP_NODES: usize = 40;

/// Los nodos de destino de un área.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarpNodeTable {
    nodes: [WarpNodeEntry; MAX_WARP_NODES],
    count: usize,
}

impl Default for WarpNodeTable {
    fn default() -> Self {
        Self {
            nodes: [WarpNodeEntry {
                id: 0,
                dest_level: 0,
                dest_area: 0,
                dest_node: 0,
            }; MAX_WARP_NODES],
            count: 0,
        }
    }
}

impl WarpNodeTable {
    /// Tabla vacía.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Añade un nodo. Devuelve si cupo.
    pub fn push(&mut self, node: WarpNodeEntry) -> bool {
        if self.count >= MAX_WARP_NODES {
            return false;
        }
        self.nodes[self.count] = node;
        self.count += 1;
        true
    }

    /// Busca un nodo por su identificador.
    ///
    /// Equivalente a `area_get_warp_node`. Devuelve **el último** declarado con ese
    /// identificador.
    ///
    /// # Por qué el último y no el primero
    ///
    /// La referencia encadena los nodos **por delante**: cada declaración nueva se pone al
    /// principio de la lista. Recorrerla de frente y parar en la primera coincidencia
    /// encuentra entonces la que se declaró la última. Aquí la tabla se llena en orden de
    /// declaración, así que la misma semántica se consigue buscando del final hacia atrás.
    ///
    /// Es una diferencia real, no cosmética: si un área declara dos nodos con el mismo
    /// número, el inalcanzable es el **primero**.
    #[must_use]
    pub fn get(&self, id: u8) -> Option<&WarpNodeEntry> {
        self.nodes[..self.count].iter().rev().find(|n| n.id == id)
    }

    /// Cuántos nodos hay.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.count
    }

    /// Si no hay ninguno.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Dónde va a parar un aviso, ya resuelto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct WarpDest {
    /// Cuánto hay que recargar.
    pub kind: WarpType,
    /// Nivel de destino.
    pub level: u8,
    /// Área de destino.
    pub area: u8,
    /// Nodo de destino.
    pub node: u8,
    /// Argumento que arrastra el aviso.
    pub arg: u32,
}

/// Resuelve a dónde manda un aviso y cuánto hay que recargar.
///
/// Equivalente a `initiate_warp`.
///
/// # El orden de las tres comprobaciones es la semántica
///
/// Primero los créditos, luego el nivel, luego el área. Un nodo de créditos fuerza recarga
/// completa **aunque el destino sea el sitio donde ya estás** — la comprobación va antes que
/// las de igualdad y las cortocircuita.
#[must_use]
pub fn initiate_warp(
    dest_level: u8,
    dest_area: u8,
    dest_node: u8,
    arg: u32,
    current_level: u8,
    current_area: u8,
) -> WarpDest {
    // Dos razones distintas para recargarlo todo, con el mismo resultado: ser un nodo de
    // créditos, o ir a otro nivel. La referencia las escribe como ramas separadas; unirlas
    // da lo mismo porque ninguna tiene efecto lateral y la evaluación cortocircuita igual.
    let kind = if dest_node >= nodes::CREDITS_MIN || dest_level != current_level {
        WarpType::ChangeLevel
    } else if dest_area != current_area {
        WarpType::ChangeArea
    } else {
        WarpType::SameArea
    };

    WarpDest {
        kind,
        level: dest_level,
        area: dest_area,
        node: dest_node,
        arg,
    }
}

impl WarpType {
    /// Si hay que cargar geometría nueva.
    ///
    /// En el ESP32 es la pregunta cara: significa leer de flash. Moverse dentro del área no
    /// lee nada.
    #[must_use]
    pub const fn needs_area_load(self) -> bool {
        matches!(self, Self::ChangeLevel | Self::ChangeArea)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los valores de tipo son los de la referencia.
    #[test]
    fn los_tipos_de_aviso_son_los_de_la_referencia() {
        assert_eq!(WarpType::NotWarping as u8, 0);
        assert_eq!(WarpType::ChangeLevel as u8, 1);
        assert_eq!(WarpType::ChangeArea as u8, 2);
        assert_eq!(WarpType::SameArea as u8, 3);
    }

    /// Los identificadores especiales son los de la referencia.
    #[test]
    fn los_nodos_especiales_son_los_de_la_referencia() {
        assert_eq!(nodes::SUCCESS, 0xF0);
        assert_eq!(nodes::DEATH, 0xF1);
        assert_eq!(nodes::TOTWC, 0xF2);
        assert_eq!(nodes::WARP_FLOOR, 0xF3);
        assert_eq!(nodes::CREDITS_START, 0xF8);
        assert_eq!(nodes::CREDITS_END, 0xFA);
        assert_eq!(nodes::CREDITS_MIN, nodes::CREDITS_START);
    }

    /// **Los nodos especiales viven por encima de los que pone un nivel.**
    ///
    /// Es lo que impide que un nivel declare por accidente un nodo que colisione con el de
    /// morir.
    #[test]
    fn los_nodos_especiales_no_colisionan_con_los_normales() {
        for n in [
            nodes::SUCCESS,
            nodes::DEATH,
            nodes::TOTWC,
            nodes::WARP_FLOOR,
        ] {
            assert!(n >= 0xF0, "{n:#04x} debería estar en el rango alto");
        }
    }

    /// **Las tres clasificaciones responden a lo que cambia.**
    #[test]
    fn la_clasificacion_responde_a_lo_que_cambia() {
        // Mismo nivel, misma área: no hay que cargar nada.
        let mismo = initiate_warp(9, 1, 0x0A, 0, 9, 1);
        assert_eq!(mismo.kind, WarpType::SameArea);
        assert!(!mismo.kind.needs_area_load());

        // Mismo nivel, otra área: se recarga el área.
        let otra_area = initiate_warp(9, 2, 0x0A, 0, 9, 1);
        assert_eq!(otra_area.kind, WarpType::ChangeArea);
        assert!(otra_area.kind.needs_area_load());

        // Otro nivel: se recarga todo.
        let otro_nivel = initiate_warp(16, 1, 0x0A, 0, 9, 1);
        assert_eq!(otro_nivel.kind, WarpType::ChangeLevel);
        assert!(otro_nivel.kind.needs_area_load());
    }

    /// **Un nodo de créditos fuerza recarga completa aunque no cambie nada.**
    ///
    /// La comprobación va antes que las de igualdad y las cortocircuita.
    #[test]
    fn un_nodo_de_creditos_fuerza_recarga_completa() {
        // Mismo nivel y misma área: sin ser de créditos daría «misma área».
        let creditos = initiate_warp(9, 1, nodes::CREDITS_START, 0, 9, 1);
        assert_eq!(creditos.kind, WarpType::ChangeLevel);

        // Y el de justo debajo del rango, no.
        let normal = initiate_warp(9, 1, nodes::CREDITS_MIN - 1, 0, 9, 1);
        assert_eq!(normal.kind, WarpType::SameArea);
    }

    /// El destino conserva lo que se le pidió.
    #[test]
    fn el_destino_conserva_lo_pedido() {
        let d = initiate_warp(16, 3, 0x0B, 0x1234, 9, 1);

        assert_eq!(d.level, 16);
        assert_eq!(d.area, 3);
        assert_eq!(d.node, 0x0B);
        assert_eq!(d.arg, 0x1234);
    }

    /// **La búsqueda devuelve el último que coincide.**
    ///
    /// La referencia encadena los nodos por delante, así que recorrer la lista de frente
    /// encuentra el que se declaró el último. Un identificador repetido deja inalcanzable el
    /// **primero**, no el segundo.
    #[test]
    fn la_busqueda_devuelve_el_ultimo() {
        let mut t = WarpNodeTable::new();
        t.push(WarpNodeEntry {
            id: 5,
            dest_level: 9,
            dest_area: 1,
            dest_node: 0x0A,
        });
        t.push(WarpNodeEntry {
            id: 5,
            dest_level: 16,
            dest_area: 2,
            dest_node: 0x0B,
        });

        let encontrado = t.get(5).expect("está");
        assert_eq!(encontrado.dest_level, 16, "gana el último declarado");
    }

    /// Un nodo que no existe se dice, en vez de inventarse uno.
    ///
    /// Es lo que permite que un suelo de aviso sin nodo caiga a la muerte en vez de mandar a
    /// Mario a un sitio arbitrario.
    #[test]
    fn un_nodo_que_no_existe_se_dice() {
        let t = WarpNodeTable::new();
        assert!(t.get(nodes::WARP_FLOOR).is_none());
        assert!(t.is_empty());
    }

    /// La tabla tiene tope y no lo desborda en silencio.
    #[test]
    fn la_tabla_tiene_tope_y_lo_dice() {
        let mut t = WarpNodeTable::new();

        for i in 0..MAX_WARP_NODES {
            assert!(
                t.push(WarpNodeEntry {
                    id: i as u8,
                    ..WarpNodeEntry::default()
                }),
                "el nodo {i} debería caber"
            );
        }

        assert_eq!(t.len(), MAX_WARP_NODES);
        assert!(
            !t.push(WarpNodeEntry::default()),
            "y el siguiente debería rechazarse, no pisar nada"
        );
    }

    /// Solo cambiar de nivel o de área cuesta cargar.
    #[test]
    fn solo_cambiar_de_sitio_cuesta_cargar() {
        assert!(!WarpType::NotWarping.needs_area_load());
        assert!(!WarpType::SameArea.needs_area_load());
        assert!(WarpType::ChangeArea.needs_area_load());
        assert!(WarpType::ChangeLevel.needs_area_load());
    }
}
