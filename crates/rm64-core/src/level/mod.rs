//! Definición y gestión de los 15 cursos principales, niveles bonus y castillo (ADR-024 / M14).
//!
//! Representación en `no_std` de la tabla de cursos de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod area;
pub mod ids;
pub mod spawn;
pub mod warp;

pub use ids::LevelId;

/// Identificadores de cursos de SM64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CourseId {
    /// Hub / Castillo / Terrenos del castillo.
    #[default]
    Castle = 0,
    /// Curso 1: Bob-omb Battlefield.
    Bob = 1,
    /// Curso 2: Whomp's Fortress.
    Wf = 2,
    /// Curso 3: Jolly Roger Bay.
    Jrb = 3,
    /// Curso 4: Cool, Cool Mountain.
    Ccm = 4,
    /// Curso 5: Big Boo's Haunt.
    Bbh = 5,
    /// Curso 6: Hazy Maze Cave.
    Hmc = 6,
    /// Curso 7: Lethal Lava Land.
    Lll = 7,
    /// Curso 8: Shifting Sand Land.
    Ssl = 8,
    /// Curso 9: Dire, Dire Docks.
    Ddd = 9,
    /// Curso 10: Snowman's Land.
    Sl = 10,
    /// Curso 11: Wet-Dry World.
    Wdw = 11,
    /// Curso 12: Tall, Tall Mountain.
    Ttm = 12,
    /// Curso 13: Tiny, Huge Island.
    Thi = 13,
    /// Curso 14: Tick Tock Clock.
    Ttc = 14,
    /// Curso 15: Rainbow Ride.
    Rr = 15,
    /// Bowser 1: Bowser in the Dark World.
    Bitdw = 16,
    /// Bowser 2: Bowser in the Fire Sea.
    Bitfs = 17,
    /// Bowser 3: Bowser in the Sky.
    Bits = 18,
    /// PSS: The Princess's Secret Slide.
    Pss = 19,
    /// Gorra de metal: Cavern of the Metal Cap.
    Cotmc = 20,
    /// Gorra voladora: Tower of the Wing Cap.
    Totwc = 21,
    /// Gorra invisible: Vanish Cap under the Moat.
    Vcutm = 22,
    /// Secreto: Wing Mario over the Rainbow.
    Wmotr = 23,
    /// Acuario Secreto: Secret Aquarium.
    Sa = 24,
    /// Final: Escena del pastel.
    CakeEnd = 25,
}

impl CourseId {
    /// Devuelve `true` si el curso es uno de los 15 cursos principales con 7 estrellas cada uno.
    #[must_use]
    pub fn is_main_course(self) -> bool {
        let val = self as u8;
        (1..=15).contains(&val)
    }

    /// Nombre amigable del curso.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            CourseId::Castle => "Castle Grounds",
            CourseId::Bob => "Bob-omb Battlefield",
            CourseId::Wf => "Whomp's Fortress",
            CourseId::Jrb => "Jolly Roger Bay",
            CourseId::Ccm => "Cool, Cool Mountain",
            CourseId::Bbh => "Big Boo's Haunt",
            CourseId::Hmc => "Hazy Maze Cave",
            CourseId::Lll => "Lethal Lava Land",
            CourseId::Ssl => "Shifting Sand Land",
            CourseId::Ddd => "Dire, Dire Docks",
            CourseId::Sl => "Snowman's Land",
            CourseId::Wdw => "Wet-Dry World",
            CourseId::Ttm => "Tall, Tall Mountain",
            CourseId::Thi => "Tiny, Huge Island",
            CourseId::Ttc => "Tick Tock Clock",
            CourseId::Rr => "Rainbow Ride",
            CourseId::Bitdw => "Bowser in the Dark World",
            CourseId::Bitfs => "Bowser in the Fire Sea",
            CourseId::Bits => "Bowser in the Sky",
            CourseId::Pss => "The Princess's Secret Slide",
            CourseId::Cotmc => "Cavern of the Metal Cap",
            CourseId::Totwc => "Tower of the Wing Cap",
            CourseId::Vcutm => "Vanish Cap under the Moat",
            CourseId::Wmotr => "Wing Mario over the Rainbow",
            CourseId::Sa => "Secret Aquarium",
            CourseId::CakeEnd => "The End",
        }
    }
}

/// Estado y configuración del nivel activo en el motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ActiveLevel {
    /// Nivel activo.
    ///
    /// **Esto y no [`course_id`] es lo que comparan los avisos.** Un curso puede
    /// corresponder a dos niveles —el recorrido de Bowser y su pelea— y cuatro niveles no
    /// tienen curso ninguno. Comparando cursos, ir del recorrido a la pelea parecería
    /// quedarse donde está.
    ///
    /// [`course_id`]: ActiveLevel::course_id
    pub level: LevelId,
    /// Curso activo, si el nivel tiene uno.
    ///
    /// Se deriva del nivel. Lo usan las estrellas y el marcador, no los avisos.
    pub course_id: CourseId,
    /// Área / Sub-mapa activo (1..=8).
    pub area_index: u8,
    /// Número de estrellas disponibles en este curso.
    pub stars_count: u8,
    /// Nodos de destino declarados por el área activa.
    pub warp_nodes: area::WarpNodeTable,
}

impl ActiveLevel {
    /// Crea una nueva instancia de nivel activo, sin cargar sus nodos.
    #[must_use]
    pub fn new(level: LevelId) -> Self {
        let course_id = level.course().unwrap_or_default();
        let stars_count = if course_id.is_main_course() { 7 } else { 1 };
        Self {
            level,
            course_id,
            area_index: 1,
            stars_count,
            warp_nodes: area::WarpNodeTable::new(),
        }
    }

    /// Entra en un área y carga los nodos de destino que declara.
    ///
    /// Devuelve cuántos cargó. Un área sin nodos declarados es legítima —los niveles de
    /// gorra no tienen a dónde mandar salvo su salida— y devuelve cero, no un error.
    ///
    /// **Los nodos se cargan aquí y no al resolver un aviso** porque son propiedad del área
    /// de origen, no del aviso: cambiar de área los cambia todos de golpe.
    pub fn enter_area(&mut self, level: LevelId, area: u8) -> usize {
        self.level = level;
        self.course_id = level.course().unwrap_or_default();
        self.stars_count = if self.course_id.is_main_course() {
            7
        } else {
            1
        };
        self.area_index = area;
        self.warp_nodes = area::WarpNodeTable::new();

        for (l, a, id, dl, da, dn, _flags) in rm64_assets::warps::WARP_NODES {
            if l == level as u8 && a == area {
                self.warp_nodes.push(area::WarpNodeEntry {
                    id,
                    dest_level: dl,
                    dest_area: da,
                    dest_node: dn,
                });
            }
        }

        self.warp_nodes.len()
    }

    /// Resuelve un aviso pendiente contra los nodos de esta área.
    ///
    /// Devuelve a dónde va Mario, o `None` si el aviso no encuentra su nodo.
    ///
    /// # Un nodo que falta no se inventa
    ///
    /// Devolver `None` es lo que permite que un suelo de aviso sin nodo declarado caiga a la
    /// muerte en vez de mandar a Mario a un sitio arbitrario. La referencia hace lo mismo,
    /// comprobando el nulo antes de usarlo.
    #[must_use]
    pub fn resolve_warp(&self, w: &warp::DelayedWarp) -> Option<area::WarpDest> {
        let id = match w.node {
            warp::WarpNode::None => return None,
            warp::WarpNode::Death => area::nodes::DEATH,
            warp::WarpNode::Success => area::nodes::SUCCESS,
            warp::WarpNode::WarpFloor => area::nodes::WARP_FLOOR,
            warp::WarpNode::Id(n) => n,
        };

        let entrada = self.warp_nodes.get(id)?;

        Some(area::initiate_warp(
            entrada.dest_level,
            entrada.dest_area,
            entrada.dest_node,
            w.arg,
            self.level as u8,
            self.area_index,
        ))
    }

    /// El punto donde aparece Mario al servir un destino.
    ///
    /// # Los dos datos viven en áreas distintas
    ///
    /// El destino dice a qué nodo va; **las coordenadas están en el área de llegada**, en el
    /// objeto plantado allí con ese número. Por eso esto se consulta contra el destino y no
    /// contra el nivel activo: al resolver un aviso de muerte en Bob-omb Battlefield, el
    /// punto de aparición está en el castillo, que todavía no se ha cargado.
    #[must_use]
    pub fn spawn_for(dest: &area::WarpDest) -> Option<rm64_assets::warps::SpawnPointData> {
        rm64_assets::warps::spawn_point(dest.level, dest.area, dest.node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cursos_principales_tienen_7_estrellas() {
        let bob = ActiveLevel::new(LevelId::Bob);
        assert!(bob.course_id.is_main_course());
        assert_eq!(bob.stars_count, 7);
        assert_eq!(bob.course_id.name(), "Bob-omb Battlefield");

        let castle = ActiveLevel::new(LevelId::CastleInside);
        assert!(!castle.course_id.is_main_course());
        assert_eq!(castle.stars_count, 1);
    }

    /// **Un aviso de muerte resuelve contra el nodo de muerte del area.**
    ///
    /// Es la union de las dos mitades: el aviso dice «muerte» y el area dice donde esta ese
    /// sitio.
    #[test]
    fn un_aviso_de_muerte_resuelve_su_nodo() {
        let mut nivel = ActiveLevel::new(LevelId::Bob);
        nivel.warp_nodes.push(area::WarpNodeEntry {
            id: area::nodes::DEATH,
            dest_level: LevelId::Bob as u8,
            dest_area: 1,
            dest_node: 0x0A,
        });

        let mut w = warp::DelayedWarp::default();
        w.trigger(warp::WarpOp::Death, 3);

        let destino = nivel.resolve_warp(&w).expect("el nodo existe");
        assert_eq!(
            destino.kind,
            area::WarpType::SameArea,
            "reaparece en el sitio"
        );
        assert_eq!(destino.node, 0x0A);
    }

    /// **Un aviso a otra area pide recargar geometria.**
    #[test]
    fn un_aviso_a_otra_area_pide_recarga() {
        let mut nivel = ActiveLevel::new(LevelId::Bob);
        nivel.warp_nodes.push(area::WarpNodeEntry {
            id: 5,
            dest_level: LevelId::Bob as u8,
            dest_area: 2,
            dest_node: 0x0B,
        });

        let mut w = warp::DelayedWarp::default();
        w.trigger(warp::WarpOp::WarpDoor, 3);
        w.node = warp::WarpNode::Id(5);

        let destino = nivel.resolve_warp(&w).expect("el nodo existe");
        assert_eq!(destino.kind, area::WarpType::ChangeArea);
        assert!(destino.kind.needs_area_load());
    }

    /// **Un aviso sin su nodo declarado no resuelve.**
    ///
    /// Es lo que permite que un suelo de aviso sin nodo caiga a la muerte en vez de mandar a
    /// Mario a un sitio arbitrario.
    #[test]
    fn un_aviso_sin_nodo_no_resuelve() {
        let nivel = ActiveLevel::new(LevelId::Bob);

        let mut w = warp::DelayedWarp::default();
        w.trigger(warp::WarpOp::WarpFloor, 3);

        assert!(nivel.resolve_warp(&w).is_none(), "el area no lo declara");

        // Y ahi es donde el aviso cae a la muerte.
        w.resolve_missing_floor_node(3);
        assert_eq!(w.node, warp::WarpNode::Death);
    }

    /// Sin aviso pendiente no hay nada que resolver.
    #[test]
    fn sin_aviso_no_hay_destino() {
        let nivel = ActiveLevel::new(LevelId::Bob);
        let w = warp::DelayedWarp::default();

        assert!(nivel.resolve_warp(&w).is_none());
    }

    /// **Morir en Bob-omb Battlefield deja a Mario en el castillo, en el sitio de verdad.**
    ///
    /// Es la cadena entera de una vez: el nodo de muerte de BoB manda al castillo, el
    /// castillo tiene ahí un objeto, y de ese objeto salen las coordenadas. Las tres piezas
    /// viven en ficheros distintos de la referencia y ninguna sirve sin las otras dos.
    #[test]
    fn morir_en_bob_deja_a_mario_en_el_castillo() {
        use crate::level::{ActiveLevel, LevelId};

        let mut nivel = ActiveLevel::new(LevelId::Bob);
        let cargados = nivel.enter_area(LevelId::Bob, 1);
        assert!(cargados > 0, "BoB declara nodos, cargó {cargados}");

        let mut w = crate::level::warp::DelayedWarp::default();
        w.trigger(crate::level::warp::WarpOp::Death, 3);

        let destino = nivel.resolve_warp(&w).expect("BoB declara nodo de muerte");
        assert_eq!(
            destino.level,
            LevelId::CastleInside as u8,
            "morir manda al castillo"
        );
        assert_eq!(destino.kind, area::WarpType::ChangeLevel);

        let punto = ActiveLevel::spawn_for(&destino).expect("el castillo tiene ese objeto");
        assert_ne!(
            punto.pos,
            (0, 0, 0),
            "las coordenadas deberían ser las del objeto, no el origen"
        );
    }

    /// **Todos los destinos declarados por el juego tienen dónde aparecer.**
    ///
    /// Es la comprobación que dice que la extracción está completa. Un destino sin objeto es
    /// un aviso que deja a Mario donde estaba, y son trescientos dos: encontrarlo a mano
    /// jugando sería cuestión de suerte.
    #[test]
    fn todos_los_destinos_del_juego_tienen_punto_de_aparicion() {
        let mut huerfanos = 0;

        for (_, _, _, dl, da, dn, _) in rm64_assets::warps::WARP_NODES {
            if rm64_assets::warps::spawn_point(dl, da, dn).is_none() {
                huerfanos += 1;
            }
        }
        for (_, _, _, dl, da, dn, _) in rm64_assets::warps::PAINTING_WARP_NODES {
            if rm64_assets::warps::spawn_point(dl, da, dn).is_none() {
                huerfanos += 1;
            }
        }

        assert_eq!(huerfanos, 0, "{huerfanos} destinos sin objeto de aparición");
    }

    /// **El área más poblada cabe con holgura.**
    ///
    /// La primera planta del castillo declara treinta y un nodos. El dato va fijado aquí
    /// porque el tope del array se eligió a partir de él.
    #[test]
    fn el_area_mas_poblada_cabe_con_holgura() {
        use crate::level::{ActiveLevel, LevelId};

        let mut nivel = ActiveLevel::new(LevelId::CastleInside);
        let n = nivel.enter_area(LevelId::CastleInside, 1);

        assert_eq!(
            n, 31,
            "la primera planta del castillo declara treinta y uno"
        );
        assert!(
            n < area::MAX_WARP_NODES,
            "y debería sobrar sitio, no caber justo"
        );
    }

    /// **Un curso con dos niveles entra por el primero.**
    #[test]
    fn un_curso_con_dos_niveles_entra_por_el_primero() {
        use crate::level::LevelId;

        // El recorrido de Bowser y su pelea comparten curso.
        assert_eq!(LevelId::Bitdw.course(), LevelId::Bowser1.course());
        // Y se entra por el recorrido.
        assert_eq!(
            LevelId::entry_for_course(CourseId::Bitdw),
            Some(LevelId::Bitdw)
        );

        // El curso sin nivel propio no devuelve ninguno.
        assert_eq!(LevelId::entry_for_course(CourseId::Castle), None);
    }

    /// **Ir del recorrido de Bowser a su pelea recarga el nivel.**
    ///
    /// Es lo que se perdería comparando cursos en vez de niveles: los dos son `COURSE_BITDW`,
    /// así que la comparación por curso diría «misma área» y no cargaría nada.
    #[test]
    fn cambiar_de_nivel_dentro_de_un_curso_recarga() {
        use crate::level::LevelId;

        let d = area::initiate_warp(LevelId::Bowser1 as u8, 1, 0x0A, 0, LevelId::Bitdw as u8, 1);

        assert_eq!(d.kind, area::WarpType::ChangeLevel);
        assert!(d.kind.needs_area_load());
    }

    /// La tabla de comportamientos del extractor y la del core dicen lo mismo.
    ///
    /// Están duplicadas por fuerza —`build.rs` no puede depender del crate que compila—, y
    /// esto es lo que impide que se separen. Se comprueba contra los datos ya extraídos: si
    /// el extractor usara otra tabla, saldrían tipos que el core no reconoce.
    #[test]
    fn los_tipos_extraidos_son_los_que_el_core_conoce() {
        use crate::level::spawn;

        for (.., tipo) in rm64_assets::warps::SPAWN_POINTS {
            assert!(
                spawn::SPAWN_BEHAVIORS.iter().any(|(_, t)| *t == tipo),
                "el tipo {tipo:#04x} no está en la tabla del core"
            );
        }
    }
}
