//! Definición y gestión de los 15 cursos principales, niveles bonus y castillo (ADR-024 / M14).
//!
//! Representación en `no_std` de la tabla de cursos de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod area;
pub mod course_complete;
pub mod ids;
pub mod menu;
pub mod spawn;
pub mod warp;

pub use ids::LevelId;

/// Terreno de hierba. Es el valor cero y el que se usa cuando un área no declara ninguno.
pub const TERRAIN_GRASS: u8 = 0;

/// Terreno de tobogán. Valores de `include/surface_terrains.h:179-186`.
pub const TERRAIN_SLIDE: u8 = 6;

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

/// Máximo de cajas de entorno (`gEnvironmentRegions`: agua y gas tóxico) por área activa.
pub const MAX_AREA_WATER_BOXES: usize = 12;

/// Estado y configuración del nivel activo en el motor.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Tipo de terreno del área activa.
    ///
    /// **El de tobogán cambia la física de todos sus suelos**: la referencia le da clase «muy
    /// resbaladizo» a cualquier suelo de un área de tobogán, sea cual sea su tipo. Son cinco
    /// áreas —la Rampa Secreta, la de Cool, Cool Mountain y las tres de Tall, Tall Mountain—
    /// y sin este dato se recorren andando.
    pub terrain_type: u8,
    /// Número de estrellas disponibles en este curso.
    pub stars_count: u8,
    /// Habitación activa de Mario (`1..=32` de `room.inc.c`, o `0` antes del primer suelo).
    pub current_room: u8,
    /// Estrella/acto actualmente seleccionado (`1..=6` desde `ActSelectMenu`).
    pub curr_act: u8,
    /// Nodos de destino declarados por el área activa.
    pub warp_nodes: area::WarpNodeTable,
    /// Copia viva y modificable de `gEnvironmentRegions` para el área activa (`AGU-01`).
    pub water_boxes: [(u8, i16, i16, i16, i16, i16); MAX_AREA_WATER_BOXES],
    /// Cuántas cajas activas ocupa [`Self::water_boxes`].
    pub water_box_count: u8,
    /// Altura inicial de la primera lámina de agua del área (para desplazar mallas de agua en vivo).
    pub default_water_y: i16,
    /// Alturas iniciales por caja `0..MAX_AREA_WATER_BOXES` para desplazar cada lámina de forma independiente (`AGU-20`).
    pub default_water_ys: [i16; MAX_AREA_WATER_BOXES],
    /// Bandera de visita a `Tiny-Huge Island` (`gTHIWaterDrained`, compartida entre áreas `1..=3`).
    pub thi_water_drained: bool,
    /// Altura `gPaintingMarioYEntry` a la que Mario entró en el último cuadro (`AGU-13`, `WDW`).
    pub painting_entry_y: f32,
    /// Si el último `serve_warp` consumió un `WarpOp::GameOver` (`MAE-08`).
    pub game_over_triggered: bool,

    /// El aviso que Mario disparó y todavía no se ha servido.
    ///
    /// # Vive aquí y no con Mario, y espera un frame a propósito
    ///
    /// Armar un aviso es lo último de un frame y servirlo lo primero del siguiente: esa
    /// espera es de la referencia y se nota —Mario pasa un frame más tirado en el sitio antes
    /// de reaparecer—. Teniéndolo aquí, la espera es una asignación explícita al final del
    /// frame en vez de un campo que sobrevive porque nadie lo toca.
    pub pending_warp: Option<warp::DelayedWarp>,
}

impl Default for ActiveLevel {
    fn default() -> Self {
        Self::new(LevelId::CastleGrounds)
    }
}

impl ActiveLevel {
    /// Crea una nueva instancia de nivel activo, sin cargar sus nodos.
    #[must_use]
    pub fn new(level: LevelId) -> Self {
        let course_id = match level.course() {
            Some(c) => c,
            None => CourseId::Castle,
        };
        let v = course_id as u8;
        let stars_count = if (1..=15).contains(&v) { 7 } else { 1 };
        Self {
            level,
            course_id,
            terrain_type: TERRAIN_GRASS,
            area_index: 1,
            stars_count,
            current_room: 0,
            curr_act: 1,
            warp_nodes: area::WarpNodeTable::new(),
            water_boxes: [(0, 0, 0, 0, 0, 0); MAX_AREA_WATER_BOXES],
            water_box_count: 0,
            default_water_y: -11_000,
            default_water_ys: [-11_000; MAX_AREA_WATER_BOXES],
            thi_water_drained: false,
            painting_entry_y: 0.0,
            game_over_triggered: false,
            pending_warp: None,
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
        if self.level != level && level != LevelId::Thi {
            self.thi_water_drained = false;
        }
        self.level = level;
        self.course_id = level.course().unwrap_or_default();
        self.stars_count = if self.course_id.is_main_course() {
            7
        } else {
            1
        };
        self.area_index = area;
        self.current_room = 0;
        self.warp_nodes = area::WarpNodeTable::new();

        self.water_boxes = [(0, 0, 0, 0, 0, 0); MAX_AREA_WATER_BOXES];
        self.water_box_count = if let Some(carpeta) = level.folder() {
            rm64_assets::collision::area_water_boxes(carpeta, area, &mut self.water_boxes) as u8
        } else {
            0
        };
        self.default_water_y = if self.water_box_count > 0 {
            self.water_boxes[0].5
        } else {
            -11_000
        };
        self.default_water_ys = [-11_000; MAX_AREA_WATER_BOXES];
        for i in 0..usize::from(self.water_box_count) {
            self.default_water_ys[i] = self.water_boxes[i].5;
        }
        if level == LevelId::Thi && self.thi_water_drained {
            // `thi_top.inc.c:20, 52`: `gEnvironmentRegions[18]` (3.ª caja = índice 2) queda en
            // `3000` en la isla grande (área 1) y `700` en la isla pequeña (área 2).
            let target = if area == 1 { 3_000 } else { 700 };
            self.set_water_box_height(2, target);
        }

        self.terrain_type = rm64_assets::warps::AREA_TERRAIN
            .iter()
            .find(|(l, a, _)| *l == level as u8 && *a == area)
            .map_or(TERRAIN_GRASS, |(_, _, t)| *t);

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

    /// Sirve el aviso que Mario acaba de disparar: recarga lo que haga falta y lo coloca.
    ///
    /// Equivalente a `warp_area` seguido de `init_mario_after_warp`. Devuelve a dónde fue, o
    /// `None` si no había aviso o si no resolvió.
    ///
    /// # Va al principio del frame, no al final
    ///
    /// El armado y la cuenta atrás son lo **último** de un frame; servir es lo **primero** del
    /// siguiente. La consecuencia es que un aviso que llega a cero en el frame N no se sirve
    /// hasta el N+1, y ese frame de diferencia es visible: Mario pasa un frame más muerto en
    /// el sitio antes de reaparecer.
    ///
    /// # Cuánto se recarga
    ///
    /// Solo se lee geometría si el destino está en otra área o en otro nivel. Ir a otro sitio
    /// **de la misma área** no lee nada de flash: solo se mueve a Mario. Es la diferencia que
    /// más se nota en el ESP32.
    ///
    /// # El aviso se consume aunque no resuelva
    ///
    /// Si el área no declara el nodo, Mario se queda donde está pero el aviso desaparece
    /// igual. Dejarlo pendiente lo reintentaría cada frame para siempre: un aviso roto
    /// congelaría el juego en vez de no hacer nada.
    pub fn serve_warp(
        &mut self,
        mario: &mut crate::mario::MarioState,
        surfaces: &mut crate::collision::LevelSurfaces,
    ) -> Option<area::WarpDest> {
        let mut disparado = self.pending_warp.take()?;

        if matches!(disparado.op, warp::WarpOp::WarpFloor)
            && self.warp_nodes.get(area::nodes::WARP_FLOOR).is_none()
        {
            disparado.resolve_missing_floor_node(mario.num_lives);
        }

        // Un fin de partida no es una muerte con otro destino: la referencia lo desvía antes
        // de resolver ningún nodo, a la pantalla de Game Over (`MAE-08`).
        if matches!(disparado.op, warp::WarpOp::GameOver) {
            self.game_over_triggered = true;
            return None;
        }

        let destino = self.resolve_warp(&disparado)?;

        let nivel_destino = LevelId::from_u8(destino.level)?;
        let carpeta = nivel_destino.folder()?;

        if destino.kind.needs_area_load() {
            let cargadas = surfaces.load_area(carpeta, destino.area);
            debug_assert!(cargadas > 0, "el área de destino no trajo geometría");

            self.enter_area(nivel_destino, destino.area);
        }

        self.inform_mario(mario);

        if let Some(punto) = Self::spawn_for(&destino) {
            let grid = surfaces.grid();
            let this_ref = &*self;
            mario.place_at_spawn(&punto, destino.arg, &grid, |x, z| {
                this_ref.find_water_level(x, z)
            });
        }

        Some(destino)
    }

    /// Aplica sobre [`Self::water_boxes`] el estado inicial dependiente de `SaveFile` o de la
    /// altura de entrada al cuadro (`moat_drainer.inc.c`, `water_pillar.inc.c`, `moving_texture.c:309`).
    pub fn apply_save_environment(&mut self, save: &crate::save::SaveFile) {
        let moat_drained = (save.flags & crate::save::SAVE_FLAG_MOAT_DRAINED) != 0;
        if self.level == LevelId::CastleGrounds && self.area_index == 1 && moat_drained {
            self.set_water_box_height(0, -800);
            self.set_water_box_height(1, -800);
        } else if self.level == LevelId::CastleInside && self.area_index == 3 && moat_drained {
            self.set_water_box_height(0, -2_450);
            self.set_water_box_height(2, -2_450);
        } else if self.level == LevelId::Wdw && self.area_index == 1 && self.painting_entry_y > 0.0
        {
            let h = if self.painting_entry_y <= 1_382.4 {
                31
            } else if self.painting_entry_y >= 1_600.0 {
                2_816
            } else {
                1_024
            };
            for i in 0..usize::from(self.water_box_count) {
                if self.water_boxes[i].0 < rm64_assets::collision::WATER_TYPE_LIMIT {
                    self.water_boxes[i].5 = h;
                }
            }
        }
    }

    /// Altura viva del agua en `(x, z)` consultando [`Self::water_boxes`] (`AGU-01`).
    #[must_use]
    pub fn find_water_level(&self, x: f32, z: f32) -> f32 {
        let n = usize::from(self.water_box_count);
        for &(tipo, x1, z1, x2, z2, y) in &self.water_boxes[..n] {
            if tipo >= rm64_assets::collision::WATER_TYPE_LIMIT {
                continue;
            }
            if f32::from(x1) < x && x < f32::from(x2) && f32::from(z1) < z && z < f32::from(z2) {
                return f32::from(y);
            }
        }
        rm64_assets::collision::FLOOR_LOWER_LIMIT
    }

    /// Altura viva del gas tóxico (`tipo >= 50`, múltiplo de 10) en `(x, z)`.
    #[must_use]
    pub fn find_gas_level(&self, x: f32, z: f32) -> f32 {
        let n = usize::from(self.water_box_count);
        for &(tipo, x1, z1, x2, z2, y) in &self.water_boxes[..n] {
            if tipo < rm64_assets::collision::WATER_TYPE_LIMIT || !tipo.is_multiple_of(10) {
                continue;
            }
            if f32::from(x1) < x && x < f32::from(x2) && f32::from(z1) < z && z < f32::from(z2) {
                return f32::from(y);
            }
        }
        rm64_assets::collision::FLOOR_LOWER_LIMIT
    }

    /// Modifica la cota `Y` de la caja `idx` (`gEnvironmentRegions[idx * 6 + 6]`).
    pub fn set_water_box_height(&mut self, idx: usize, y: i16) {
        if idx < usize::from(self.water_box_count) {
            self.water_boxes[idx].5 = y;
        }
    }

    /// Lee la cota `Y` actual de la caja `idx`.
    #[must_use]
    pub fn water_box_height(&self, idx: usize) -> Option<i16> {
        (idx < usize::from(self.water_box_count)).then(|| self.water_boxes[idx].5)
    }

    /// Desplazamiento vertical vivo de la lámina de agua principal respecto a su cota por defecto.
    #[must_use]
    pub fn water_plane_delta_y(&self) -> f32 {
        if self.water_box_count > 0
            && self.water_boxes[0].0 < rm64_assets::collision::WATER_TYPE_LIMIT
        {
            f32::from(self.water_boxes[0].5) - f32::from(self.default_water_y)
        } else {
            0.0
        }
    }

    /// Desplazamientos verticales vivos por caja `0..MAX_AREA_WATER_BOXES` (`AGU-20`).
    #[must_use]
    pub fn water_box_deltas(&self) -> [f32; MAX_AREA_WATER_BOXES] {
        let mut out = [0.0_f32; MAX_AREA_WATER_BOXES];
        for (i, slot) in out
            .iter_mut()
            .enumerate()
            .take(usize::from(self.water_box_count))
        {
            if self.water_boxes[i].0 < rm64_assets::collision::WATER_TYPE_LIMIT {
                *slot = f32::from(self.water_boxes[i].5) - f32::from(self.default_water_ys[i]);
            }
        }
        out
    }

    /// Resuelve un tipo de superficie `SURFACE_PAINTING_WARP_D3..FC` o `SURFACE_WOBBLING_WARP`
    /// (`0xD3..=0xFD`) contra `PAINTING_WARP_NODES` (`level_update.c:get_painting_warp_node`).
    #[must_use]
    pub fn resolve_painting_surface(&self, raw_surface_type: u8) -> Option<(LevelId, u8, u8)> {
        if !(0xD3..=0xFD).contains(&raw_surface_type) {
            return None;
        }
        let warp_id = raw_surface_type - 0xD3;
        let nodo =
            rm64_assets::warps::painting_warp_node(self.level as u8, self.area_index, warp_id)?;
        let dest_level = LevelId::from_u8(nodo.dest_level)?;
        dest_level.folder()?;
        Some((dest_level, nodo.dest_area, nodo.dest_node))
    }

    /// Le cuenta a Mario lo que el nivel sabe y él no.
    ///
    /// # Un solo sitio que las escribe
    ///
    /// Son datos del área —si es un tobogán, si estamos en el castillo— que las acciones de
    /// Mario consultan pero no pueden averiguar. Escribirlas aquí, al entrar en un área, es lo
    /// que impide que se queden con el valor del área anterior: es exactamente el fallo que
    /// tuvo el tobogán antes de que el terreno se extrajera.
    ///
    /// **La de haber entrado al castillo no se toca aquí.** La referencia la recalcula al
    /// cargar el nivel, no el área, y además Mario la baja él mismo al leer el mensaje de
    /// bienvenida: pisarla en cada cambio de área haría que el mensaje saliera una y otra vez.
    pub fn inform_mario(&self, mario: &mut crate::mario::MarioState) {
        mario.terrain_is_slide = self.terrain_is_slide();
        mario.in_castle = self.level == LevelId::CastleInside;

        // De dónde leer las cajas de agua a partir de ahora. Ver `MarioState::area_de_agua`: sin
        // esto el nivel del agua se queda con el del área anterior, que es el mismo fallo que
        // tuvo el tobogán y por la misma razón.
        mario.area_de_agua = self.level.folder().map(|c| (c, self.area_index));
    }

    /// Si el área activa es de tobogán.
    #[must_use]
    pub const fn terrain_is_slide(&self) -> bool {
        self.terrain_type == TERRAIN_SLIDE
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

    /// **Las cinco áreas de tobogán del juego se reconocen como tales.**
    ///
    /// Son la Rampa Secreta, la de Cool, Cool Mountain y las tres de Tall, Tall Mountain. Sin
    /// este dato sus suelos tienen la clase de su tipo y se recorren andando.
    #[test]
    fn las_areas_de_tobogan_se_reconocen() {
        let mut nivel = ActiveLevel::new(LevelId::Pss);

        nivel.enter_area(LevelId::Pss, 1);
        assert!(nivel.terrain_is_slide(), "la Rampa Secreta es un tobogán");

        nivel.enter_area(LevelId::Ccm, 2);
        assert!(
            nivel.terrain_is_slide(),
            "la de Cool, Cool Mountain también"
        );

        // Y un área normal no lo es.
        nivel.enter_area(LevelId::Bob, 1);
        assert!(!nivel.terrain_is_slide());
        assert_eq!(nivel.terrain_type, TERRAIN_GRASS);
    }

    /// **Cuántas áreas de tobogán hay, fijado.**
    ///
    /// Si el extractor dejara de leer `TERRAIN_TYPE` el número caería a cero en silencio y
    /// nadie lo notaría hasta jugar un tobogán.
    #[test]
    fn el_juego_declara_cinco_areas_de_tobogan() {
        let toboganes = rm64_assets::warps::AREA_TERRAIN
            .iter()
            .filter(|(_, _, t)| *t == TERRAIN_SLIDE)
            .count();

        assert_eq!(toboganes, 5);
        assert_eq!(rm64_assets::warps::AREA_TERRAIN.len(), 45, "una por área");
    }

    /// **Un fin de partida no se sirve como una muerte.**
    ///
    /// `trigger` convierte la muerte sin vidas en fin de partida pero le deja el nodo de
    /// muerte. Sirviéndolo sin mirar la operación, morir sin vidas acababa byte a byte igual
    /// que morir con tres y el fin de partida no ocurría nunca.
    #[test]
    fn un_fin_de_partida_no_se_sirve_como_una_muerte() {
        let mut nivel = ActiveLevel::new(LevelId::Bob);
        nivel.enter_area(LevelId::Bob, 1);

        let mut mario = crate::mario::MarioState::new(rm64_math::Vec3f::ZERO);
        let mut superficies = crate::collision::LevelSurfaces::new();
        superficies.load_area("bob", 1);

        // Sin vidas, la muerte se convierte en fin de partida.
        let mut w = warp::DelayedWarp::default();
        w.trigger(warp::WarpOp::Death, 0);
        assert_eq!(w.op, warp::WarpOp::GameOver, "sin vidas es fin de partida");
        assert_eq!(w.node, warp::WarpNode::Death, "pero conserva el nodo");

        let sitio = mario.pos;
        nivel.pending_warp = Some(w);

        assert!(
            nivel.serve_warp(&mut mario, &mut superficies).is_none(),
            "no debería servirse como un aviso normal"
        );
        assert_eq!(mario.pos, sitio, "y Mario no debería moverse");
        assert_eq!(nivel.level, LevelId::Bob, "ni cambiar de nivel");
    }

    /// Con vidas, la misma muerte sí se sirve.
    #[test]
    fn con_vidas_la_muerte_si_se_sirve() {
        let mut nivel = ActiveLevel::new(LevelId::Bob);
        nivel.enter_area(LevelId::Bob, 1);

        let mut mario = crate::mario::MarioState::new(rm64_math::Vec3f::ZERO);
        let mut superficies = crate::collision::LevelSurfaces::new();
        superficies.load_area("bob", 1);

        let mut w = warp::DelayedWarp::default();
        w.trigger(warp::WarpOp::Death, 3);
        nivel.pending_warp = Some(w);

        let destino = nivel.serve_warp(&mut mario, &mut superficies);
        assert!(destino.is_some());
        assert_eq!(nivel.level, LevelId::CastleInside);
    }
}
