//! Pool de objetos e interacciones del mundo.
//!
//! Reimplementación conformada a ADR-011 (pool con índices, sin asignación dinámica)
//! y ADR-023 (compilador de comportamientos en build time).

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

pub mod behavior;
pub mod bosses;
pub mod cola;
pub mod collectible;
pub mod complex_enemies;
pub mod door;
pub mod door_interact;
pub mod ejecutores;
pub mod enemies;
pub mod mechanisms;
pub mod plataforma;
pub mod quests_120;
pub mod random;
pub mod step;

use rm64_math::Vec3f;

/// Capacidad máxima del pool de objetos en el MVP.
pub const MAX_OBJECTS: usize = 240;

/// A qué distancia de Mario un objeto deja de tener colisión.
///
/// `oCollisionDistance` se inicializa a 1 000 unidades al crear el objeto
/// (`game/spawn_object.c:272`), y `load_object_collision_model` compara contra ella antes de
/// cargar nada.
///
/// # Es un valor por defecto que algunos objetos pisan, y esos todavía no
///
/// La referencia lo sube en el código nativo de inicialización de unos pocos: 4 000 en el anillo
/// hexagonal de Lethal Lava Land, 2 000 en la plataforma balancín. Ese código no está
/// transpilado, así que aquí todos usan el defecto — y los que deberían tener alcance mayor
/// pierden la colisión antes de tiempo.
///
/// Está aquí y no en `GameObject` a propósito: un campo que vale lo mismo en los 240 objetos
/// dice que se sabe cuál es el de cada uno, y no se sabe.
pub const RADIO_COLISION: f32 = 1000.0;

/// Identificador de un objeto en el pool por índice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId(pub u16);

/// Los `MODEL_*` de la referencia que hacen falta aquí.
///
/// Sus valores salen de `include/model_ids.h` y no se pueden reasignar: son la clave con la que
/// el blob encuentra la geometría.
pub mod modelos {
    /// No se dibuja.
    pub const NONE: u8 = 0x00;
    /// Moneda amarilla.
    pub const YELLOW_COIN: u8 = 0x74;
    /// Estrella.
    pub const STAR: u8 = 0x7A;
    /// Bob-omb negro.
    pub const BLACK_BOBOMB: u8 = 0xBC;
    /// Goomba.
    pub const GOOMBA: u8 = 0xC0;
}

/// Tipo de comportamiento de un objeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BehaviorType {
    /// Objeto estático de escenario.
    #[default]
    Static,
    /// Moneda amarilla.
    Coin,
    /// Estrella de nivel.
    Star,
    /// Goomba.
    Goomba,
    /// Bob-omb.
    Bobomb,
    /// Plataforma móvil.
    MovingPlatform,
    /// Puerta.
    Door,
}

impl BehaviorType {
    /// El comportamiento a partir de su número, como lo guarda el blob.
    ///
    /// Un número que el motor no conozca cae a estático: el objeto se dibuja donde debe y no
    /// hace nada, que es infinitamente mejor que no aparecer.
    #[must_use]
    pub const fn from_u8(n: u8) -> Self {
        match n {
            1 => Self::Coin,
            2 => Self::Star,
            3 => Self::Goomba,
            4 => Self::Bobomb,
            5 => Self::MovingPlatform,
            6 => Self::Door,
            _ => Self::Static,
        }
    }

    /// Con qué modelo se dibuja por defecto un objeto de este comportamiento.
    ///
    /// # Es un apaño, y conviene que se sepa
    ///
    /// En la referencia el modelo y el comportamiento van **emparejados en cada spawn**: el
    /// macro `OBJECT` lleva los dos, y hay 906 emparejamientos con 237 comportamientos
    /// distintos. Aquí sale de una tabla de siete porque `BehaviorType` tiene siete variantes.
    ///
    /// Para un Goomba, una moneda, una estrella o un Bob-omb el emparejamiento es único y esto
    /// acierta. Para **puertas y plataformas no**: su modelo depende del nivel —el castillo, la
    /// mansión y la montaña tienen puertas distintas— y ahí devuelve «no se dibuja» en vez de
    /// elegir una al azar. Cuando los spawns del nivel lleguen al blob con su modelo, esta
    /// tabla sobra y el objeto lo recibirá ya resuelto.
    #[must_use]
    pub const fn modelo_por_defecto(self) -> u8 {
        match self {
            Self::Coin => modelos::YELLOW_COIN,
            Self::Star => modelos::STAR,
            Self::Goomba => modelos::GOOMBA,
            Self::Bobomb => modelos::BLACK_BOBOMB,
            // Puerta y plataforma dependen del nivel; estático no tiene uno propio.
            Self::Static | Self::MovingPlatform | Self::Door => modelos::NONE,
        }
    }

    /// Si el modelo de este comportamiento mira siempre a la cámara.
    ///
    /// # Sale de la referencia, no de una apreciación
    ///
    /// Los scripts de comportamiento declaran `BILLBOARD` y `rm64-assets` ya lo extrae a
    /// [`rm64_assets::behaviors`]. Aquí se responde para los siete comportamientos que el motor
    /// simula, con el valor que trae la referencia.
    ///
    /// Importa porque una moneda es **un cuadrado plano**: sin billboard se ve de canto —o sea,
    /// no se ve— en cuanto la cámara se pone de lado.
    #[must_use]
    pub const fn es_billboard(self) -> bool {
        matches!(self, Self::Coin | Self::Star)
    }

    /// Estado por defecto derivado del tipo de comportamiento.
    #[must_use]
    pub fn estado_por_defecto(self) -> ObjectState {
        match self {
            Self::Goomba => ObjectState::Goomba {
                size: enemies::GoombaSize::Regular,
                act: enemies::GoombaAct::Walk,
                target_yaw: 0,
                relative_speed: 4.0 / 3.0,
                walk_timer: 0,
            },
            Self::Bobomb => ObjectState::Bobomb {
                act: enemies::BobombAct::Patrol,
                fuse_lit: false,
                fuse_timer: 0,
            },
            Self::Door => ObjectState::Door {
                kind: door::DoorKind::Normal,
                state: door::DoorState::default(),
            },
            _ => ObjectState::None,
        }
    }
}

/// Representación de un objeto en el mundo.
#[derive(Clone, Debug, PartialEq)]
pub struct GameObject {
    /// Posición en el mundo.
    pub pos: Vec3f,
    /// Velocidad.
    pub vel: Vec3f,
    /// Comportamiento del objeto.
    pub behavior: BehaviorType,
    /// Si el objeto está activo en el frame actual.
    pub active: bool,

    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Rumbo de movimiento.
    pub move_yaw: i16,

    /// Hacia dónde **mira** el objeto: `oFaceAnglePitch`, `Yaw`, `Roll`.
    ///
    /// # No es lo mismo que [`GameObject::move_yaw`], aunque casi siempre coincidan
    ///
    /// El rumbo de movimiento es hacia dónde va; el de cara, hacia dónde apunta. La referencia
    /// los mantiene separados y los iguala explícitamente cuando toca
    /// (`object_helpers.c:801-803`). Quien construye la matriz del objeto —y por tanto su
    /// colisión y su desplazamiento— usa **el de cara**
    /// (`obj_build_transform_from_pos_and_angle`, `O_FACE_ANGLE_INDEX`).
    ///
    /// Los tres componentes y no solo el yaw: una plataforma inclinada colisiona inclinada.
    pub face_angle: rm64_math::Vec3s,

    /// Cuánto gira por frame: `oAngleVelPitch`, `Yaw`, `Roll`.
    ///
    /// `cur_obj_rotate_face_angle_using_vel` la suma a [`GameObject::face_angle`]
    /// (`object_helpers.c:1970`). Es cero para todo hoy —nada la escribe todavía, porque los
    /// comportamientos que hacen girar una plataforma no tienen ejecutor— y por eso las
    /// plataformas del juego se trasladan pero no rotan.
    ///
    /// Está aquí porque el desplazamiento por plataforma la necesita para deshacer y rehacer la
    /// rotación, y con el campo puesto ese código se puede escribir y probar entero. Ver
    /// [`plataforma::arrastre`].
    pub angle_vel: rm64_math::Vec3s,
    /// Gravedad. **Su signo depende del motor** que use el comportamiento.
    pub gravity: f32,
    /// Rozamiento con el suelo.
    pub friction: f32,
    /// Dónde apareció. Varios comportamientos vuelven aquí cuando se alejan.
    pub home: Vec3f,
    /// Estado propio del comportamiento.
    pub state: ObjectState,

    /// El byte alto de sus parámetros de comportamiento.
    ///
    /// En una puerta son las estrellas que pide o el número de llave; en otros objetos
    /// significa otra cosa. El objeto no lo interpreta: lo hace quien lo toca.
    pub behavior_param: u8,

    /// Con qué modelo se dibuja: el `MODEL_*` de la referencia.
    ///
    /// # Por qué el objeto lleva un número y no una malla
    ///
    /// Porque el mismo número es geometría distinta según el nivel —`0x17` es el árbol de
    /// cinco mundos— y quien resuelve esa ambigüedad es el blob, no el objeto. Guardar aquí una
    /// referencia a malla obligaría al pool a conocer los assets, que es justo la dependencia
    /// que ARCHITECTURE §3 no permite.
    ///
    /// Cero es `MODEL_NONE`: un objeto que no se dibuja.
    pub model: u8,

    /// Habitación del área a la que pertenece (`oRoom`, `bhv_init_room`: `0` = global / sin sala).
    pub room: u8,

    /// Su comportamiento de la referencia, como índice de `behaviors::BEHAVIORS`.
    ///
    /// # Es un índice y no una copia de los campos
    ///
    /// El comportamiento compilado trae caja, física, escala, billboard y tipo de interacción.
    /// Copiar esos cinco al objeto sería duplicar en 240 ranuras un dato que es el mismo para
    /// los doscientos Goombas de una partida, y que además es `'static`.
    ///
    /// Guardando el índice, [`GameObject::comportamiento`] lo resuelve cuando hace falta y el
    /// objeto crece dos bytes en vez de veinte. Lo que sí se copia al aparecer es la física,
    /// porque el paso la **modifica** y no puede leerla de una tabla constante.
    ///
    /// [`rm64_assets::Spawn::SIN_COMPORTAMIENTO`] cuando no se sabe.
    pub bhv: u16,
}

/// Estado que solo tiene sentido para un comportamiento concreto.
///
/// # Por qué un `enum` y no campos genéricos
///
/// La referencia superpone todos estos campos sobre un mismo array de palabras, y les da
/// nombre con macros: `oGoombaTargetYaw` y `oBobombFuseTimer` son **la misma posición de
/// memoria** vista de dos formas. Reproducir eso pediría `unsafe`, que este crate prohíbe.
///
/// Un `enum` da lo mismo con seguridad de tipos: un Goomba no puede leer por accidente el
/// temporizador de mecha de un Bob-omb, que en la referencia sí sería posible.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum ObjectState {
    /// Sin estado propio.
    #[default]
    None,
    /// Puerta normal o de aviso.
    ///
    /// La de estrella no cabe aquí: su estado es otro y su paso también.
    Door {
        /// Qué clase de puerta es.
        kind: door::DoorKind,
        /// Su máquina de estados.
        state: door::DoorState,
    },
    /// Goomba.
    Goomba {
        /// Tamaño, que multiplica toda su física.
        size: enemies::GoombaSize,
        /// Qué está haciendo.
        act: enemies::GoombaAct,
        /// Hacia dónde quiere girar.
        target_yaw: i16,
        /// Velocidad relativa: `4/3` paseando, `20` persiguiendo.
        relative_speed: f32,
        /// Frames que le quedan antes de volver a decidir.
        walk_timer: u16,
    },
    /// Bob-omb.
    Bobomb {
        /// Qué está haciendo.
        act: enemies::BobombAct,
        /// Si la mecha está encendida.
        fuse_lit: bool,
        /// Frames que lleva ardiendo.
        fuse_timer: u16,
    },
    /// Objeto gobernado por su script compilado en `BEHAVIORS`.
    Script(ejecutores::EstadoScript),
}

impl Default for GameObject {
    fn default() -> Self {
        Self {
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            active: false,
            forward_vel: 0.0,
            move_yaw: 0,
            face_angle: rm64_math::Vec3s { x: 0, y: 0, z: 0 },
            angle_vel: rm64_math::Vec3s { x: 0, y: 0, z: 0 },
            gravity: 0.0,
            friction: 0.0,
            home: Vec3f::ZERO,
            state: ObjectState::None,
            behavior_param: 0,
            model: 0,
            room: 0,
            bhv: rm64_assets::Spawn::SIN_COMPORTAMIENTO,
        }
    }
}

impl GameObject {
    /// El comportamiento compilado de este objeto, si el nivel dijo cuál era.
    #[must_use]
    pub fn comportamiento(&self) -> Option<&'static rm64_assets::behaviors::CompiledBehavior> {
        rm64_assets::behaviors::BEHAVIORS
            .get(self.bhv as usize)
            .map(|(_, b)| b)
    }

    /// La geometría que hace sólido a este objeto, si la tiene.
    ///
    /// Resuelve tanto las mallas declaradas estáticamente con `LOAD_COLLISION_DATA` en el script
    /// como las **19 tablas indexadas por parámetro en C** (`o->collisionData` /
    /// `obj_set_collision_data` en `src/game/behaviors/*.inc.c`), cubriendo las 86 plataformas
    /// dinámicas de `TTC`, `RR`, `BitS`, `Bowser 3`, `WF`, `BitFS`, `BitDW`, `WDW`, `BBH`, `LLL`,
    /// `SSL`, `HMC` y `CastleInside`.
    #[must_use]
    pub fn malla_de_colision(
        &self,
    ) -> Option<&'static rm64_assets::behaviors::ObjectCollisionMesh> {
        let (nombre, b) = rm64_assets::behaviors::BEHAVIORS.get(self.bhv as usize)?;
        if let Some(i) = b.collision {
            return rm64_assets::behaviors::OBJECT_COLLISION
                .get(i)
                .map(|(_, m)| m);
        }
        let p = self.behavior_param;
        let sym = match *nombre {
            "bhvPlatformOnTrack" => match (p >> 4) & 0x07 {
                0 => "rr_seg7_collision_07029038",
                1 => "ccm_seg7_collision_070163F8",
                2 => "checkerboard_platform_seg8_collision_0800D710",
                3 => "bitfs_seg7_collision_070157E0",
                _ => return None,
            },
            "bhvSeesawPlatform" => match p & 0x07 {
                0 => "bitdw_seg7_collision_0700F70C",
                1 => "bits_seg7_collision_0701ADD8",
                2 => "bits_seg7_collision_0701AE5C",
                3 => "bob_seg7_collision_bridge",
                4 => "bitfs_seg7_collision_07015928",
                5 => "rr_seg7_collision_07029750",
                6 => "rr_seg7_collision_07029858",
                _ => "vcutm_seg7_collision_0700AC44",
            },
            "bhvRotatingPlatform" => match p & 0x01 {
                0 => "wf_seg7_collision_rotating_platform",
                _ => "wdw_seg7_collision_070186B4",
            },
            "bhvFallingBowserPlatform" => match p {
                1 => "bowser_3_seg7_collision_07004B94",
                2 => "bowser_3_seg7_collision_07004C18",
                3 => "bowser_3_seg7_collision_07004C9C",
                4 => "bowser_3_seg7_collision_07004D20",
                5 => "bowser_3_seg7_collision_07004DA4",
                6 => "bowser_3_seg7_collision_07004E28",
                7 => "bowser_3_seg7_collision_07004EAC",
                8 => "bowser_3_seg7_collision_07004F30",
                9 => "bowser_3_seg7_collision_07004FB4",
                10 => "bowser_3_seg7_collision_07005038",
                _ => return None,
            },
            "bhvTTCCog" => match (p >> 1) & 0x01 {
                0 => "ttc_seg7_collision_07015584",
                _ => "ttc_seg7_collision_07015650",
            },
            "bhvTTCTreadmill" => match p & 0x01 {
                0 => "ttc_seg7_collision_070152B4",
                _ => "ttc_seg7_collision_070153E0",
            },
            "bhvTTCPitBlock" => match p & 0x01 {
                0 => "ttc_seg7_collision_07015754",
                _ => "ttc_seg7_collision_070157D8",
            },
            "bhvTTCRotatingSolid" => match p & 0x01 {
                0 => "ttc_seg7_collision_07014F70",
                _ => "ttc_seg7_collision_07015008",
            },
            "bhvOctagonalPlatformRotating" => match p & 0x01 {
                0 => "bits_seg7_collision_0701AA84",
                _ => "rr_seg7_collision_07029508",
            },
            "bhvSlidingPlatform2" => match p & 0x07 {
                0 => "bits_seg7_collision_0701A9A0",
                1 => "bits_seg7_collision_0701AA0C",
                2 => "bitfs_seg7_collision_07015714",
                3 => "bitfs_seg7_collision_07015768",
                4 => "rr_seg7_collision_070295F8",
                5 => "rr_seg7_collision_0702967C",
                7 => "bitdw_seg7_collision_0700F688",
                _ => return None,
            },
            "bhvAnotherTiltingPlatform" => "bitdw_seg7_collision_0700F688",
            "bhvActivatedBackAndForthPlatform" => match p & 0x03 {
                0 => "bits_seg7_collision_0701AD54",
                1 => "bitfs_seg7_collision_070157E0",
                _ => "bitfs_seg7_collision_07015124",
            },
            "bhvFerrisWheelAxle" => match p & 0x01 {
                0 => "bits_seg7_collision_0701ACAC",
                _ => "bitdw_seg7_collision_0700F7F0",
            },
            "bhvFerrisWheelPlatform" => match p & 0x01 {
                0 => "bits_seg7_collision_0701AC28",
                _ => "bitdw_seg7_collision_0700F898",
            },
            "bhvAnimatesOnFloorSwitchPress" => match p {
                0 => "bits_seg7_collision_0701B734",
                1 => "bitdw_seg7_collision_0700FD9C",
                _ => "rr_seg7_collision_0702A6B4",
            },
            "bhvTumblingBridgePlatform" => match p & 0x03 {
                0 => "wf_seg7_collision_tumbling_bridge",
                1 => "bbh_seg7_collision_07026B1C",
                2 => "lll_seg7_collision_0701D21C",
                _ => "bitfs_seg7_collision_07015288",
            },
            "bhvOpenableCageDoor" => match p & 0x01 {
                0 => "bob_seg7_collision_gate",
                _ => "hmc_seg7_collision_0702B65C",
            },
            "bhvDDDWarp" => "inside_castle_seg7_collision_ddd_warp",
            "bhvDorrie" => "dorrie_seg6_collision_0600F644",
            "bhvEyerokHand" => "ssl_seg7_collision_07028274",
            "bhvHiddenObject" => {
                if p == 0 {
                    "breakable_box_seg8_collision_08012D70"
                } else {
                    "wdw_seg7_collision_07018528"
                }
            }
            _ => return None,
        };
        rm64_assets::behaviors::collision_mesh(sym)
    }

    /// Radio `oCollisionDistance` dentro del cual la plataforma u objeto carga su colisión
    /// (`spawn_object.c:272` + `SET_FLOAT(oCollisionDistance)` + sobreescrituras C en `init`).
    #[must_use]
    pub fn distancia_colision(&self) -> f32 {
        let Some((nombre, b)) = rm64_assets::behaviors::BEHAVIORS.get(self.bhv as usize) else {
            return RADIO_COLISION;
        };
        match *nombre {
            "bhvSeesawPlatform" if (self.behavior_param & 0x07) == 2 => 2_000.0,
            "bhvRotatingPlatform" if (self.behavior_param & 0x01) == 0 => 2_000.0,
            "bhvFerrisWheelAxle"
            | "bhvFerrisWheelPlatform"
            | "bhvSlidingPlatform2"
            | "bhvOctagonalPlatformRotating"
            | "bhvActivatedBackAndForthPlatform" => b.collision_distance.max(1_600.0),
            _ => b.collision_distance,
        }
    }

    /// Escala `[sx, sy, sz]` aplicada a `transform_object_vertices` (`surface_load.c:677`).
    #[must_use]
    pub fn escala_colision(&self) -> [f32; 3] {
        let Some((nombre, b)) = rm64_assets::behaviors::BEHAVIORS.get(self.bhv as usize) else {
            return [1.0, 1.0, 1.0];
        };
        match *nombre {
            "bhvRotatingPlatform" if (self.behavior_param & 0x01) == 1 => [1.5, 1.5, 1.5],
            "bhvPlatformOnTrack" if ((self.behavior_param >> 4) & 0x07) == 2 => [1.0, 2.0, 1.0],
            _ => {
                let s = if b.scale > 0.0 { b.scale } else { 1.0 };
                [s, s, s]
            }
        }
    }

    /// Si este objeto se dibuja siempre de cara a la cámara.
    ///
    /// # Por qué no basta con [`BehaviorType::es_billboard`]
    ///
    /// Esa responde para los siete comportamientos que el motor simula, y el mundo tiene 233.
    /// La bandera de verdad la declara cada script y ya está compilada, así que cuando el objeto
    /// sabe cuál es el suyo se le pregunta a él.
    ///
    /// El respaldo importa igual: los objetos que crea el motor —los que salen de la cola
    /// diferida, por ejemplo— no vienen de la tabla de niveles y no tienen índice.
    #[must_use]
    pub fn es_billboard(&self) -> bool {
        self.comportamiento()
            .map_or_else(|| self.behavior.es_billboard(), |b| b.billboard)
    }

    /// Factor de escala uniforme del objeto (`header.gfx.scale` en N64, `1.0` por defecto).
    #[must_use]
    pub fn escala_visual(&self) -> f32 {
        match self.state {
            ObjectState::Goomba { size, .. } => size.properties().scale,
            _ => 1.0,
        }
    }

    /// Si el script compilado de este objeto declara alguna función nativa de bucle que el motor
    /// todavía no ejecuta.
    #[must_use]
    pub fn tiene_bucle_sin_ejecutor(&self) -> bool {
        let Some(b) = self.comportamiento() else {
            return false;
        };
        b.loop_fn
            .iter()
            .any(|&f| !ejecutores::tiene_ejecutor_para(self, f))
    }
}

/// Pool de objetos de capacidad fija sin heap (ADR-011).
pub struct ObjectPool {
    /// Si el texto de «te faltan estrellas» sigue en pantalla.
    ///
    /// Antirrebote: se limpia **solo** el frame en que Mario no toca ninguna puerta. Limpiarlo
    /// al dejar de tocar *esta* haría que dos puertas juntas se pisaran el mensaje.
    pub showing_door_text: bool,

    objects: [GameObject; MAX_OBJECTS],
    /// Lo que hay pendiente de crear. Ver [`cola`].
    pub cola: cola::SpawnQueue,
    active_count: usize,
}

impl Default for ObjectPool {
    fn default() -> Self {
        Self::VACIO
    }
}

impl ObjectPool {
    /// Un pool vacío, **como constante**.
    ///
    /// Son 20 KiB, y el motivo de que sea `const` es el mismo que el de
    /// [`crate::collision::LevelSurfaces::VACIAS`]: en la placa esto vive en un `static`, y una
    /// función que lo devuelva por valor obliga a reservar el temporal en la pila de quien la
    /// llame.
    pub const VACIO: Self = {
        const EMPTY_OBJ: GameObject = GameObject {
            pos: Vec3f::ZERO,
            vel: Vec3f::ZERO,
            behavior: BehaviorType::Static,
            active: false,
            forward_vel: 0.0,
            move_yaw: 0,
            face_angle: rm64_math::Vec3s { x: 0, y: 0, z: 0 },
            angle_vel: rm64_math::Vec3s { x: 0, y: 0, z: 0 },
            gravity: 0.0,
            friction: 0.0,
            home: Vec3f::ZERO,
            state: ObjectState::None,
            behavior_param: 0,
            model: 0,
            room: 0,
            bhv: rm64_assets::Spawn::SIN_COMPORTAMIENTO,
        };
        Self {
            objects: [EMPTY_OBJ; MAX_OBJECTS],
            cola: cola::SpawnQueue::new(),
            active_count: 0,
            showing_door_text: false,
        }
    };
}

impl ObjectPool {
    /// Resuelve el contacto de Mario con las puertas.
    ///
    /// Equivalente al despacho de `INTERACT_DOOR` e `INTERACT_WARP_DOOR`. Va aparte del resto
    /// de contactos porque una puerta **no hace daño ni se puede atacar**: lo único que hace
    /// es cambiar a Mario de acción.
    ///
    /// # El antirrebote es del frame, no de la puerta
    ///
    /// El texto de «te faltan estrellas» solo se limpia el frame en que Mario **no toca
    /// ninguna** puerta. Limpiarlo al dejar de tocar *esta* haría que dos puertas juntas se
    /// pisaran el mensaje una a otra.
    pub fn process_door_interactions(
        &mut self,
        mario: &mut crate::mario::MarioState,
        save: &crate::save::SaveFile,
    ) {
        let acciones = door_interact::DoorActions {
            pulling: crate::mario::cutscene::door_ids::ACT_PULLING_DOOR,
            pushing: crate::mario::cutscene::door_ids::ACT_PUSHING_DOOR,
            entering_star_door: crate::mario::cutscene::door_ids::ACT_ENTERING_STAR_DOOR,
            unlocking_star_door: crate::mario::cutscene::door_ids::ACT_UNLOCKING_STAR_DOOR,
            unlocking_key_door: crate::mario::cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR,
        };

        let andando = mario.action == crate::mario::actions::ACT_WALKING
            || mario.action == crate::mario::actions::ACT_DECELERATING;
        let parado = mario.action == crate::mario::actions::ACT_IDLE;

        let mut tocando_alguna = false;

        for obj in self.objects.iter_mut() {
            if !obj.active {
                continue;
            }
            let ObjectState::Door { kind, ref state } = obj.state else {
                continue;
            };

            let caja_mario = crate::mario::interaction::Cylinder {
                pos: mario.pos,
                radius: MARIO_HITBOX_RADIUS,
                height: MARIO_HITBOX_HEIGHT,
                down_offset: 0.0,
            };
            let caja_puerta = crate::mario::interaction::Cylinder {
                pos: obj.pos,
                radius: door::HITBOX_RADIUS,
                height: door::HITBOX_HEIGHT,
                down_offset: 0.0,
            };
            if !crate::mario::interaction::hitbox_overlap(&caja_mario, &caja_puerta) {
                continue;
            }

            tocando_alguna = true;

            let param_interaccion = if kind == door::DoorKind::Warp
                && obj.bhv != rm64_assets::Spawn::SIN_COMPORTAMIENTO
            {
                (obj.behavior_param >> 6) & 0x03
            } else {
                obj.behavior_param
            };

            let info = door_interact::DoorInfo {
                pos: (obj.pos.x, obj.pos.y, obj.pos.z),
                yaw: obj.move_yaw,
                param: param_interaccion,
                star_door: kind == door::DoorKind::Star,
                warp: kind == door::DoorKind::Warp,
            };

            match door_interact::interact_door(
                &info,
                save,
                (mario.pos.x, mario.pos.y, mario.pos.z),
                andando,
                parado,
                self.showing_door_text,
                &acciones,
            ) {
                door_interact::DoorOutcome::Enter { action, arg } => {
                    // **Los cinco datos de la puerta se escriben aquí y solo aquí.** Es lo que
                    // garantiza que el parámetro y la acción sean de la misma puerta.
                    mario.used_door = Some(crate::mario::UsedDoor {
                        x: obj.pos.x,
                        z: obj.pos.z,
                        yaw: obj.move_yaw,
                        param: obj.behavior_param,
                        action: state.action,
                    });
                    mario.set_action(action);
                    mario.action_arg = arg;
                    return;
                }
                door_interact::DoorOutcome::Blocked { dialog_arg } => {
                    self.showing_door_text = true;
                    mario.set_action(crate::mario::cutscene::exits::ACT_READING_AUTOMATIC_DIALOG);
                    mario.action_arg = dialog_arg;
                    return;
                }
                door_interact::DoorOutcome::Nothing => {}
            }
        }

        if !tocando_alguna {
            self.showing_door_text = false;
        }
    }

    /// Refresca lo que Mario ve de la puerta que está usando.
    ///
    /// Se llama al final del frame: es el espejo que le dice si ya se cerró.
    pub fn refresh_used_door(&self, mario: &mut crate::mario::MarioState) {
        let Some(usada) = mario.used_door.as_mut() else {
            return;
        };

        for obj in &self.objects {
            if !obj.active {
                continue;
            }
            if let ObjectState::Door { state, .. } = obj.state {
                if obj.pos.x == usada.x && obj.pos.z == usada.z {
                    usada.action = state.action;
                    return;
                }
            }
        }
    }
    /// Le pide a la puerta activa que se abra.
    ///
    /// **A la primera que encuentre.** Mario solo puede estar cruzando una, y la referencia se
    /// la pasa por referencia directa; aquí, sin punteros, se busca. Si hubiera dos puertas y
    /// se abriera la que no toca, se vería enseguida: Mario se quedaría esperando a la suya.
    pub fn request_door_open(&mut self, flag: u32) {
        for obj in &mut self.objects {
            if !obj.active {
                continue;
            }
            if let ObjectState::Door { ref mut state, .. } = obj.state {
                state.interact_status |= flag;
                return;
            }
        }
    }

    /// En qué acción está la puerta activa.
    ///
    /// Cero —cerrada— si no hay ninguna, que es lo que hace que Mario salga de la escena de
    /// aparición en cuanto puede en vez de esperar para siempre.
    #[must_use]
    pub fn door_action(&self) -> u8 {
        for obj in &self.objects {
            if !obj.active {
                continue;
            }
            if let ObjectState::Door { state, .. } = obj.state {
                return state.action;
            }
        }
        door::ACTION_CLOSED
    }
    /// Crea un pool de objetos vacío.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mete un objeto con todo lo que el nivel dice de él.
    ///
    /// # Por qué el modelo entra por parámetro y no se deduce
    ///
    /// [`BehaviorType::modelo_por_defecto`] adivina a partir de siete comportamientos. El nivel
    /// **sabe** cuál es —el macro `OBJECT` lleva modelo y comportamiento emparejados— así que
    /// cuando esa información existe se usa, en vez de tirar el dato bueno y volver a adivinar.
    /// # Y por qué el comportamiento compilado entra por índice
    ///
    /// [`BehaviorType`] tiene siete variantes y el mundo usa 233 comportamientos distintos:
    /// 801 de los 873 objetos del juego caen en «estático» y ahí se quedan sin gravedad, sin
    /// rozamiento y con el billboard adivinado. El script de cada uno **sí** está compilado —con
    /// su física, su caja y su escala—, así que lo que faltaba era decir cuál es el suyo.
    ///
    /// `bhv` es esa respuesta: el índice de `behaviors::BEHAVIORS`, que el blob resuelve por
    /// nombre contra esa misma tabla. [`rm64_assets::Spawn::SIN_COMPORTAMIENTO`] para los que no
    /// lo tienen, y entonces esto se comporta como antes.
    pub fn spawn_del_nivel(
        &mut self,
        pos: Vec3f,
        behavior: BehaviorType,
        model: u8,
        yaw: i16,
        bhv: u16,
    ) -> Option<ObjectId> {
        self.spawn_del_nivel_con_param(pos, behavior, model, yaw, bhv, 0)
    }

    /// Igual que [`ObjectPool::spawn_del_nivel`], propagando además `param` (`BPARAM1`/`BPARAM2`)
    /// para puertas de estrella, puertas de warp entre áreas/castillo, tuberías y tamaños de Goomba.
    pub fn spawn_del_nivel_con_param(
        &mut self,
        pos: Vec3f,
        behavior: BehaviorType,
        model: u8,
        yaw: i16,
        bhv: u16,
        param: u8,
    ) -> Option<ObjectId> {
        let id = self.spawn(pos, behavior)?;
        let obj = self.objects.get_mut(id.0 as usize)?;

        obj.model = model;
        obj.move_yaw = yaw;
        obj.face_angle.y = yaw;
        obj.home = pos;
        obj.bhv = bhv;
        obj.behavior_param = param;

        let nombre_bhv = rm64_assets::behaviors::BEHAVIORS
            .get(bhv as usize)
            .map(|(n, _)| *n);

        match behavior {
            BehaviorType::Door => {
                let kind = match nombre_bhv {
                    Some("bhvDoorWarp") => door::DoorKind::Warp,
                    Some("bhvStarDoor") => door::DoorKind::Star,
                    _ => door::DoorKind::Normal,
                };
                obj.state = ObjectState::Door {
                    kind,
                    state: door::DoorState::default(),
                };
            }
            BehaviorType::Goomba => {
                if nombre_bhv == Some("bhvGoombaTripletSpawner") {
                    obj.state = ObjectState::None;
                } else {
                    let size = match param & 0x03 {
                        1 => enemies::GoombaSize::Huge,
                        2 => enemies::GoombaSize::Tiny,
                        _ => enemies::GoombaSize::Regular,
                    };
                    obj.state = ObjectState::Goomba {
                        size,
                        act: enemies::GoombaAct::Walk,
                        target_yaw: yaw,
                        relative_speed: 4.0 / 3.0,
                        walk_timer: 0,
                    };
                }
            }
            _ => {}
        }

        if let Some((gravedad, _rebote, _resistencia, rozamiento, _flotabilidad)) =
            obj.comportamiento().and_then(|b| b.physics)
        {
            obj.gravity = gravedad;
            obj.friction = rozamiento;
        }

        Some(id)
    }

    /// Comprueba si Mario ha entrado en el volumen de una tubería o punto de teletransporte
    /// (`bhvWarpPipe`, `bhvWarp`, `bhvFadingWarp`), devolviendo el `WARP_NODE_*` de destino.
    #[must_use]
    pub fn find_touched_warp_node(&self, mario: &crate::mario::MarioState) -> Option<u8> {
        for obj in &self.objects {
            if !obj.active {
                continue;
            }
            let Some(nombre) = rm64_assets::behaviors::BEHAVIORS
                .get(obj.bhv as usize)
                .map(|(n, _)| *n)
            else {
                continue;
            };
            let radio = match nombre {
                "bhvWarpPipe" => 75.0,
                "bhvWarp" | "bhvFadingWarp" => 95.0,
                _ => continue,
            };
            let dx = mario.pos.x - obj.pos.x;
            let dz = mario.pos.z - obj.pos.z;
            let dy = (mario.pos.y - obj.pos.y).abs();
            if dx * dx + dz * dz <= radio * radio && dy <= 160.0 {
                return Some(obj.behavior_param);
            }
        }
        None
    }

    /// Spawnea un objeto en el pool y devuelve su ID.
    ///
    /// El modelo sale del comportamiento; quien lo sepa mejor usa
    /// [`ObjectPool::spawn_del_nivel`].
    pub fn spawn(&mut self, pos: Vec3f, behavior: BehaviorType) -> Option<ObjectId> {
        for (idx, obj) in self.objects.iter_mut().enumerate() {
            if !obj.active {
                // **La ranura se limpia entera, no se rellenan cuatro campos.**
                //
                // Antes esto escribía posición, velocidad, comportamiento y modelo, y dejaba el
                // resto como lo hubiera dejado el objeto anterior. El despacho de `step` va por
                // `state`, no por `behavior`, así que una ranura liberada por un Bob-omb que
                // estalló conservaba su `ObjectState::Bobomb` con la mecha a medias: el objeto
                // nuevo ejecutaba `step_bobomb` y volvía a estallar.
                //
                // Hoy no se nota porque en producción solo se llama al entrar en un área, sobre
                // un pool recién hecho. En cuanto algo recicle ranuras de verdad —una partícula
                // vive unos pocos frames y muere— se nota el primer segundo.
                *obj = GameObject {
                    pos,
                    behavior,
                    model: behavior.modelo_por_defecto(),
                    active: true,
                    home: pos,
                    state: behavior.estado_por_defecto(),
                    ..GameObject::default()
                };
                self.active_count += 1;
                return Some(ObjectId(idx as u16));
            }
        }
        None
    }

    /// Mete en la partición dinámica la colisión de los objetos que estén en rango.
    ///
    /// Equivalente a `load_object_collision_model` (`engine/surface_load.c:754`) aplicado a todos
    /// los objetos, que es lo que hace `update_terrain_objects` en la referencia.
    ///
    /// Devuelve cuántos triángulos entraron.
    ///
    /// # Va antes de `step`, no dentro
    ///
    /// La referencia limpia la partición dinámica al principio de `update_objects` y carga las
    /// superficies **antes** de mover nada (`object_list_processor.c:635`). El orden importa: si
    /// un objeto se moviera antes de que su plataforma haya registrado su colisión, caería a
    /// través de ella un frame — y con treinta frames por segundo eso se ve.
    ///
    /// Además presta el pool inmutable y la partición mutable, que es lo que permite llamarla sin
    /// pelearse con el comprobador: mientras se cargan superficies no se modifica ningún objeto.
    ///
    /// # La puerta de distancia no es una optimización
    ///
    /// La referencia comprueba `marioDist < oCollisionDistance` antes de cargar. Sin ella, Jolly
    /// Roger Bay pediría 927 triángulos de golpe y con ella pide 152 en el peor punto — medido
    /// con `medir-mundo`. Pero además es **comportamiento observable**: un objeto lejano no tiene
    /// colisión en el original, y hacerlo sólido cambiaría por dónde se puede pasar.
    pub fn cargar_colisiones(
        &self,
        dinamica: &mut crate::collision::DynamicSurfaces,
        mario_pos: Vec3f,
    ) -> usize {
        dinamica.limpiar();

        let mut tris = 0;
        for (idx, obj) in self.objects.iter().enumerate() {
            if !obj.active {
                continue;
            }
            // Cuando un `bhvCannonClosed` se abre pasa a `MODEL_CANNON_BASE` (`0x80`): su rejilla
            // `cannon_lid_seg8_collision` deja de tapar la fosa para que Mario pueda meterse en él.
            if obj.model == 0x80 {
                continue;
            }
            let Some(malla) = obj.malla_de_colision() else {
                continue;
            };

            let radio = obj.distancia_colision();
            let d = obj.pos - mario_pos;
            if d.x * d.x + d.y * d.y + d.z * d.z >= radio * radio {
                continue;
            }

            // **El de cara y no el de movimiento.** `obj_build_transform_from_pos_and_angle` usa
            // `O_FACE_ANGLE_INDEX`, seguido de `obj_apply_scale_to_matrix` (`surface_load.c:677`).
            let mut m = crate::collision::DynamicSurfaces::transformacion(obj.pos, obj.face_angle);
            let [sx, sy, sz] = obj.escala_colision();
            if (sx - 1.0).abs() > 1e-5 || (sy - 1.0).abs() > 1e-5 || (sz - 1.0).abs() > 1e-5 {
                for j in 0..3 {
                    m.0[0][j] *= sx;
                    m.0[1][j] *= sy;
                    m.0[2][j] *= sz;
                }
            }

            tris += dinamica.cargar_malla(malla, &m, idx as u16);
        }

        tris
    }

    /// Despacha la lógica de actualización para todos los objetos activos.
    pub fn step(
        &mut self,
        grid: &crate::collision::SpatialCollisionGrid,
        mario_pos: Vec3f,
        rng: &mut random::Rng,
    ) {
        // **Se desestructura para prestar el array y la cola por separado.** Con `self.objects`
        // prestado entero no se puede llamar a nada de `self`, y un objeto que muere tiene que
        // poder pedir su botín. Sacando los dos campos, el comprobador ve que son disjuntos.
        let Self { objects, cola, .. } = self;

        for obj in objects.iter_mut() {
            if !obj.active {
                continue;
            }

            match obj.state {
                ObjectState::Goomba { .. } => obj.step_goomba(grid, mario_pos, rng, cola),
                ObjectState::Bobomb { .. } => obj.step_bobomb(grid, mario_pos),
                // Una puerta no se mueve ni cae: solo cuenta frames de su animación.
                ObjectState::Door { ref mut state, .. } => door::door_step(state),
                // Transpilados del blob o sin estado propio: se procesan con step_transpiled_behavior.
                ObjectState::None | ObjectState::Script(_) => {
                    step::step_transpiled_behavior(obj, grid, mario_pos);
                }
            }
        }

        self.drena_cola();
    }

    /// Crea los objetos que se pidieron durante el recorrido. Devuelve cuántos nacieron.
    ///
    /// # Nacen en el mismo frame en que se piden, y eso es de la referencia
    ///
    /// `try_allocate_object` inserta **al final** de la lista de destino y el recorrido va hacia
    /// delante, así que el original visita lo que se acaba de añadir. Además, un Goomba está en
    /// `OBJ_LIST_GENACTOR` y sus monedas en `OBJ_LIST_LEVEL`, que se actualiza después. Las dos
    /// cosas apuntan a lo mismo: el botín tiene su primer frame de vida el frame en que el
    /// enemigo muere.
    ///
    /// # Lo que se pida durante el drenaje espera al frame siguiente
    ///
    /// Se drena **una vez**, no en bucle. Es una diferencia con el original —allí el recorrido
    /// alcanzaría también lo que naciera durante el drenaje— y se acota a propósito: una cadena
    /// de objetos que se crean unos a otros congelaría el frame, y en el ESP32 un frame congelado
    /// es un reinicio por watchdog. Ningún objeto del juego encadena más de un nivel.
    pub fn drena_cola(&mut self) -> usize {
        if self.cola.is_empty() {
            return 0;
        }

        let mut n = 0;
        // Se copian antes de crear: `spawn` toca el pool, y la cola se vacía al final para que
        // una petición hecha durante el drenaje no se pierda en silencio —queda para el frame
        // siguiente, que es la regla documentada arriba.
        let pendientes = self.cola;
        self.cola.vaciar();

        for p in pendientes.pendientes() {
            let Some(id) = self.spawn(p.pos, p.behavior) else {
                break;
            };
            // El botín sale hacia arriba: la referencia le pone `oCoinBaseVelY` y por eso las
            // monedas de un enemigo saltan en vez de aparecer pegadas al suelo.
            self.objects[id.0 as usize].vel.y = p.vel_y;
            n += 1;
        }

        n
    }

    /// Coloca un objeto ya montado en una ranura concreta.
    ///
    /// Existe para montar escenas de prueba de forma reproducible: `spawn` busca la primera
    /// ranura libre, y eso hace que el orden dependa de qué haya pasado antes. Un golden
    /// trace necesita que la misma escena dé siempre los mismos índices.
    pub fn replace(&mut self, index: usize, obj: GameObject) {
        if index >= MAX_OBJECTS {
            return;
        }
        if !self.objects[index].active && obj.active {
            self.active_count += 1;
        }
        self.objects[index] = obj;
    }

    /// Cuántos objetos hay vivos.
    #[must_use]
    pub const fn active_count(&self) -> usize {
        self.active_count
    }

    /// El objeto de un identificador, si el índice existe.
    ///
    /// **No comprueba `active`**: quien pregunta por un id que guardó en un frame anterior tiene
    /// que poder distinguir «la ranura ya no está activa» de «el id no era válido». Es la
    /// diferencia entre saber que la plataforma se descargó y creer que nunca hubo ninguna.
    #[must_use]
    pub fn get(&self, id: ObjectId) -> Option<&GameObject> {
        self.objects.get(id.0 as usize)
    }

    /// El objeto de un identificador, para modificarlo.
    ///
    /// Mismo criterio que [`ObjectPool::get`]: no filtra por `active`.
    #[must_use]
    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut GameObject> {
        self.objects.get_mut(id.0 as usize)
    }

    /// Desactiva un objeto y libera su ranura.
    pub fn despawn(&mut self, id: ObjectId) {
        if let Some(obj) = self.objects.get_mut(id.0 as usize) {
            if obj.active {
                obj.active = false;
                self.active_count -= 1;
            }
        }
    }

    /// Los objetos activos, para dibujarlos o para recorrerlos.
    pub fn active_objects(&self) -> impl Iterator<Item = &GameObject> {
        self.objects.iter().filter(|o| o.active)
    }
}

impl GameObject {
    /// Monta un Goomba del tamaño dado.
    ///
    /// La gravedad sale **negativa** porque el Goomba usa el motor que la suma. Ver
    /// [`step::simple_step`].
    #[must_use]
    pub fn goomba(pos: Vec3f, size: enemies::GoombaSize) -> Self {
        Self {
            pos,
            home: pos,
            behavior: BehaviorType::Goomba,
            active: true,
            gravity: size.gravity(),
            state: ObjectState::Goomba {
                size,
                act: enemies::GoombaAct::Walk,
                target_yaw: 0,
                relative_speed: enemies::GOOMBA_WALK_SPEED,
                walk_timer: 0,
            },
            ..Self::default()
        }
    }

    /// Monta un Bob-omb.
    ///
    /// Su gravedad es **positiva** porque usa el motor que la resta — al revés que el
    /// Goomba, y los dos caen.
    #[must_use]
    pub fn bobomb(pos: Vec3f) -> Self {
        Self {
            pos,
            home: pos,
            behavior: BehaviorType::Bobomb,
            active: true,
            gravity: enemies::BOBOMB_GRAVITY,
            friction: enemies::BOBOMB_FRICTION,
            forward_vel: enemies::BOBOMB_PATROL_SPEED,
            state: ObjectState::Bobomb {
                act: enemies::BobombAct::Patrol,
                fuse_lit: false,
                fuse_timer: 0,
            },
            ..Self::default()
        }
    }

    /// Vuelca el objeto a la forma que consume el paso.
    fn to_step_state(&self) -> step::ObjectStepState {
        step::ObjectStepState {
            pos: self.pos,
            vel: self.vel,
            forward_vel: self.forward_vel,
            move_yaw: self.move_yaw,
            gravity: self.gravity,
            friction: self.friction,
        }
    }

    /// Recoge lo que el paso escribió.
    fn apply_step_state(&mut self, st: step::ObjectStepState) {
        self.pos = st.pos;
        self.vel = st.vel;
        self.forward_vel = st.forward_vel;
        self.move_yaw = st.move_yaw;
    }

    /// Un frame de Goomba.
    ///
    /// Equivalente a `bhv_goomba_update` con sus tres acciones.
    ///
    /// Usa el paso **simple**: sin colisión y sin velocidad terminal. Lo que lo detiene al
    /// tocar el suelo no es el paso, es su propia comprobación de estar en tierra.
    fn step_goomba(
        &mut self,
        grid: &crate::collision::SpatialCollisionGrid,
        mario_pos: Vec3f,
        rng: &mut random::Rng,
        cola: &mut cola::SpawnQueue,
    ) {
        let ObjectState::Goomba {
            size,
            ref mut act,
            ref mut target_yaw,
            ref mut relative_speed,
            ref mut walk_timer,
        } = self.state
        else {
            return;
        };

        let escala = size.properties().scale;
        let delta = mario_pos - self.pos;
        // Distancia LINEAL, no al cuadrado: el umbral de persecución son 500 unidades de
        // verdad. Comparando cuadrados, el Goomba solo perseguía a 22 unidades y Mario le
        // pasaba por delante sin que reaccionara.
        let distancia = libm::sqrtf(delta.length_squared());
        let angulo_a_mario = rm64_math::atan2s(delta.z, delta.x);

        match *act {
            enemies::GoombaAct::Walk => {
                match enemies::goomba_decide(
                    distancia,
                    *relative_speed,
                    *walk_timer,
                    rng.next_u16(),
                ) {
                    enemies::GoombaDecision::Chase { with_jump } => {
                        if with_jump {
                            *act = enemies::GoombaAct::Jump;
                            self.forward_vel = 0.0;
                            self.vel.y = size.jump_velocity();
                        }
                        *target_yaw = angulo_a_mario;
                        *relative_speed = enemies::GOOMBA_CHASE_SPEED;
                    }
                    enemies::GoombaDecision::Wander => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *walk_timer = walk_timer.saturating_sub(1);
                    }
                    enemies::GoombaDecision::RandomTurn => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *target_yaw =
                            rng.next_fixed_turn(self.move_yaw, enemies::GOOMBA_RANDOM_TURN as i16);
                        *walk_timer = rng.next_linear_offset(100, 100) as u16;
                    }
                    enemies::GoombaDecision::JumpAndTurn => {
                        *relative_speed = enemies::GOOMBA_WALK_SPEED;
                        *act = enemies::GoombaAct::Jump;
                        self.forward_vel = 0.0;
                        self.vel.y = size.jump_velocity();
                        *target_yaw = rng.next_fixed_turn(
                            self.move_yaw,
                            enemies::GOOMBA_RANDOM_TURN_JUMP as i16,
                        );
                    }
                }

                // La velocidad se acerca a su objetivo, no salta a él.
                let objetivo = *relative_speed * escala;
                self.forward_vel = crate::mario::airborne::approach_f32(
                    self.forward_vel,
                    objetivo,
                    enemies::GOOMBA_ACCEL,
                    enemies::GOOMBA_ACCEL,
                );
                self.move_yaw =
                    approach_yaw(self.move_yaw, *target_yaw, enemies::GOOMBA_TURN_WALKING);
            }

            enemies::GoombaAct::Jump => {
                // En el aire gira cuatro veces más rápido, y por eso puede corregir a mitad
                // de salto y caerte encima.
                self.move_yaw =
                    approach_yaw(self.move_yaw, *target_yaw, enemies::GOOMBA_TURN_JUMPING);
            }

            enemies::GoombaAct::AttackedMario => {
                if enemies::goomba_dies_from_weak_attack(size) {
                    // **Un Goomba diminuto no suelta nada, y es explícito en la referencia**:
                    // `goomba_act_attacked_mario` le pone `oNumLootCoins = 0` justo antes de
                    // matarlo (`behaviors/goomba.inc.c:221`). Los otros dos tamaños no llegan
                    // aquí —contestan saltando—, así que hoy este camino nunca suelta botín.
                    // Se deja escrito porque el que decide es el tamaño, no el camino.
                    self.suelta_botin(cola, enemies::goomba_loot_coins(size));
                    self.active = false;
                    return;
                }
                // Los grandes contestan saltando hacia Mario: un golpe fallido los deja más
                // peligrosos que antes.
                *act = enemies::GoombaAct::Jump;
                self.vel.y = size.jump_velocity();
                *target_yaw = angulo_a_mario;
            }
        }

        let mut st = self.to_step_state();
        if st.gravity == 0.0 {
            st.gravity = size.gravity();
        }
        st.vel.x = self.forward_vel * rm64_math::sins(self.move_yaw);
        st.vel.z = self.forward_vel * rm64_math::coss(self.move_yaw);
        step::simple_step(&mut st);
        self.apply_step_state(st);
        // `bhvGoomba` lleva `OBJ_FLAG_SET_FACE_YAW_TO_MOVE_YAW`: la malla mira hacia donde anda.
        self.face_angle.y = self.move_yaw;

        // El suelo se resuelve **en cualquier acción**, no solo saltando.
        //
        // El paso simple no colisiona, así que sin esto el Goomba se hunde para siempre
        // mientras anda. La referencia lo evita llamando a su actualización de suelo y
        // paredes antes de decidir la acción; aquí va después del movimiento, que es donde
        // hace falta.
        //
        // Lo destapó el primer golden trace: Mario atravesaba a los tres enemigos sin
        // tocarlos porque ya estaban muy por debajo del suelo.
        let suelo = grid.find_floor(self.pos).map_or(self.home.y, |h| h.height);
        if self.pos.y <= suelo {
            self.pos.y = suelo;
            self.vel.y = 0.0;

            if let ObjectState::Goomba { ref mut act, .. } = self.state {
                if *act == enemies::GoombaAct::Jump {
                    *act = enemies::GoombaAct::Walk;
                }
            }
        }
    }

    /// Un frame de Bob-omb.
    ///
    /// Equivalente a `bhv_bobomb_loop` en su estado libre.
    ///
    /// Usa el paso **completo**: colisiona, rebota y recibe rozamiento. Es la otra mitad de
    /// la asimetría con el Goomba.
    fn step_bobomb(&mut self, grid: &crate::collision::SpatialCollisionGrid, mario_pos: Vec3f) {
        let ObjectState::Bobomb {
            ref mut act,
            ref mut fuse_lit,
            ref mut fuse_timer,
        } = self.state
        else {
            return;
        };

        // Fuera de su radio de actividad no hace nada. Es lo que evita que cien Bob-ombs
        // dispersos por el nivel cuesten cien pasos por frame.
        if (mario_pos - self.pos).length_squared()
            > enemies::BOBOMB_ACTIVE_RADIUS * enemies::BOBOMB_ACTIVE_RADIUS
        {
            return;
        }

        let delta = mario_pos - self.pos;
        let angulo_a_mario = rm64_math::atan2s(delta.z, delta.x);

        match *act {
            enemies::BobombAct::Patrol => {
                self.forward_vel = enemies::BOBOMB_PATROL_SPEED;

                let cerca_de_casa = (self.pos - self.home).length_squared() < 400.0 * 400.0;
                let desvio = angulo_a_mario.wrapping_sub(self.move_yaw);

                if enemies::bobomb_spots_mario(cerca_de_casa, desvio) {
                    *fuse_lit = true;
                    *act = enemies::BobombAct::ChaseMario;
                }
            }

            enemies::BobombAct::ChaseMario => {
                self.forward_vel = enemies::BOBOMB_CHASE_SPEED;
                self.move_yaw =
                    approach_yaw(self.move_yaw, angulo_a_mario, enemies::BOBOMB_TURN_CHASING);
            }

            // Estallar y morir sacan al objeto del pool.
            enemies::BobombAct::Explode
            | enemies::BobombAct::LavaDeath
            | enemies::BobombAct::DeathPlaneDeath => {
                self.active = false;
                return;
            }

            enemies::BobombAct::Launched => {}
        }

        if *fuse_lit {
            *fuse_timer += 1;
            if enemies::bobomb_fuse_expired(*fuse_timer) {
                *act = enemies::BobombAct::Explode;
            }
        }

        let mut st = self.to_step_state();
        step::full_step(&mut st, grid, crate::mario::step::FLOOR_LOWER_LIMIT);
        self.apply_step_state(st);
        // `bhvBobomb` lleva `OBJ_FLAG_SET_FACE_YAW_TO_MOVE_YAW`.
        self.face_angle.y = self.move_yaw;
    }
}

/// Acerca un rumbo a otro sin pasarse, por el camino corto.
///
/// Equivalente a `cur_obj_rotate_yaw_toward`. La resta en `i16` es lo que elige el camino
/// corto: girar de 350 grados a 10 cruza el cero en vez de dar la vuelta larga.
#[must_use]
fn approach_yaw(current: i16, target: i16, rate: i32) -> i16 {
    let delta = target.wrapping_sub(current);
    let paso = crate::mario::moving::approach_s32(i32::from(delta), 0, rate, rate);
    target.wrapping_sub(paso as i16)
}

/// Radio de la caja de Mario.
///
/// De `sMarioHitbox` en la referencia.
pub const MARIO_HITBOX_RADIUS: f32 = 37.0;
/// Altura de la caja de Mario.
pub const MARIO_HITBOX_HEIGHT: f32 = 160.0;

/// Resultado de un frame de interacciones extendidas del mundo (120 estrellas, gorras, cañones,
/// diálogos y combates contra jefes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldInteractOutcome {
    /// Sonido o voz de Mario disparada por la interacción.
    pub sfx: Option<crate::audio::SoundEffect>,
    /// Diálogo `0..170` abierto por cartel, Toad, Bob-omb Buddy o jefe.
    pub opened_dialog: Option<u16>,
    /// Gorra otorgada `(tipo: 0=Wing, 1=Metal, 2=Vanish, frames)`.
    pub granted_cap: Option<(u8, u16)>,
    /// Banderas `SAVE_FLAG_*` desbloqueadas (interruptores de gorra, llaves de Bowser, Toad/MIPS).
    pub unlocked_save_flags: u32,
    /// Monedas rojas recogidas en este frame.
    pub red_coins_added: u8,
    /// Índice explícito de estrella `0..7` recogida en el curso activo (`None` = usar `curr_act - 1`).
    pub collected_star_slot: Option<u8>,
    /// Si Mario acaba de entrar en un cañón abierto en `(pos_idx, yaw, pitch)`.
    pub entered_cannon: Option<(u16, i16)>,
    /// Si Mario derrotó a Bowser 3 y obtuvo la Gran Estrella final.
    pub grand_star_victory: bool,
}

impl ObjectPool {
    /// Ejecuta las interacciones completas de mundo para las 120 estrellas:
    /// monedas amarillas/rojas/azules, 1-UP, corazones, estrellas, bloques `!`, interruptores de
    /// gorra, cañones, carteles/Toads/MIPS y combates contra todos los jefes (King Bob-omb, Whomp
    /// King, Big/Chill Bully, Big Boo, Wiggler y Bowser 1/2/3).
    pub fn process_world_gameplay(
        &mut self,
        mario: &mut crate::mario::MarioState,
        input: &crate::ControllerState,
        save: &crate::save::SaveFile,
        level: crate::level::LevelId,
        red_coins_so_far: u8,
        metal_invuln: bool,
    ) -> WorldInteractOutcome {
        let mut out = WorldInteractOutcome::default();
        let mut spawn_star_at: Option<(Vec3f, u8)> = None;
        let mut spawn_coin_formation: Option<(Vec3f, u8, u8)> = None;
        let mut activate_blue_coins = false;
        let mut red_star_anchor: Option<Vec3f> = None;
        let mut bowser_bomb_hit = false;

        for o in &self.objects {
            if !o.active {
                continue;
            }
            if let Some((name, _)) = rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize) {
                if *name == "bhvHiddenRedCoinStar" || *name == "bhvBowserCourseRedCoinStar" {
                    red_star_anchor = Some(o.pos);
                }
            }
        }

        // Si Bowser acaba de ser lanzado (`sc.action == 3`), comprobamos impacto contra `bhvBowserBomb`.
        let mut thrown_bowser_pos: Option<Vec3f> = None;
        for o in &self.objects {
            if !o.active {
                continue;
            }
            if let Some(("bhvBowser", _)) = rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize) {
                if let ObjectState::Script(sc) = o.state {
                    if sc.action == 3 {
                        thrown_bowser_pos = Some(o.pos);
                    }
                }
            }
        }
        if let Some(bpos) = thrown_bowser_pos {
            for bomb in &mut self.objects {
                if !bomb.active {
                    continue;
                }
                if let Some(("bhvBowserBomb", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(bomb.bhv as usize)
                {
                    if (bomb.pos - bpos).length_squared() < 260.0 * 260.0 {
                        bomb.active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                        bowser_bomb_hit = true;
                        break;
                    }
                }
            }
        }

        let atacando = (mario.action & crate::mario::actions::ACT_FLAG_ATTACKING != 0)
            || (mario.action & crate::mario::actions::ACT_FLAG_DIVING != 0)
            || mario.action == crate::mario::actions::ACT_GROUND_POUND
            || mario.action == crate::mario::stationary::ids::PUNCHING
            || mario.action == crate::mario::actions::ACT_MOVE_PUNCHING
            || mario.action == crate::mario::jumps::ids::JUMP_KICK
            || metal_invuln;
        let pisoton = mario.action == crate::mario::actions::ACT_GROUND_POUND
            || (mario.vel.y < -6.0 && (mario.action & crate::mario::actions::ACT_FLAG_AIR != 0));

        for idx in 0..MAX_OBJECTS {
            if !self.objects[idx].active {
                continue;
            }
            let bhv_name = rm64_assets::behaviors::BEHAVIORS
                .get(self.objects[idx].bhv as usize)
                .map(|(n, _)| *n)
                .unwrap_or("");

            let d = self.objects[idx].pos - mario.pos;
            let dist_xz_sq = d.x * d.x + d.z * d.z;
            let dy_abs = d.y.abs();

            // 0. Formaciones de monedas (`bhvCoinFormation`, `coin.inc.c:262`), cajas rompibles
            //    (`bhvBreakableBox` / `bhvJumpingBox`) e interruptor de monedas azules (`bhvBlueCoinSwitch`).
            if bhv_name == "bhvCoinFormation" && dist_xz_sq < 2_000.0 * 2_000.0 {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                if sc.action == 0 {
                    sc.action = 1;
                    self.objects[idx].state = ObjectState::Script(sc);
                    if spawn_coin_formation.is_none() {
                        spawn_coin_formation = Some((
                            self.objects[idx].pos,
                            self.objects[idx].behavior_param,
                            self.objects[idx].room,
                        ));
                    }
                }
                continue;
            }
            if matches!(
                bhv_name,
                "bhvBreakableBox" | "bhvBreakableBoxSmall" | "bhvJumpingBox"
            ) && dist_xz_sq < 145.0 * 145.0
                && dy_abs < 175.0
                && (atacando || pisoton)
            {
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                mario.num_coins = mario.num_coins.saturating_add(3);
                mario.heal_counter = mario.heal_counter.saturating_add(3);
                out.sfx = Some(crate::audio::SoundEffect::Coin);
                continue;
            }
            if bhv_name == "bhvBlueCoinSwitch"
                && dist_xz_sq < 120.0 * 120.0
                && dy_abs < 140.0
                && mario.action == crate::mario::actions::ACT_GROUND_POUND
            {
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                activate_blue_coins = true;
                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                continue;
            }

            // 1. Monedas amarillas, rojas y azules.
            if (self.objects[idx].behavior == BehaviorType::Coin
                || matches!(
                    bhv_name,
                    "bhvYellowCoin"
                        | "bhvOneCoin"
                        | "bhvRedCoin"
                        | "bhvMovingBlueCoin"
                        | "bhvHiddenBlueCoin"
                ))
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 105.0 * 105.0
                && dy_abs < 160.0
            {
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                if bhv_name == "bhvRedCoin" {
                    mario.num_coins = mario.num_coins.saturating_add(2);
                    mario.heal_counter = mario.heal_counter.saturating_add(2);
                    out.red_coins_added = out.red_coins_added.saturating_add(1);
                    out.sfx = Some(crate::audio::SoundEffect::RedCoin);
                    if red_coins_so_far.saturating_add(out.red_coins_added) == 8 {
                        let pos =
                            red_star_anchor.unwrap_or(mario.pos + Vec3f::new(0.0, 220.0, 0.0));
                        spawn_star_at = Some((pos, 3));
                    }
                } else if matches!(bhv_name, "bhvMovingBlueCoin" | "bhvHiddenBlueCoin") {
                    mario.num_coins = mario.num_coins.saturating_add(5);
                    mario.heal_counter = mario.heal_counter.saturating_add(5);
                    out.sfx = Some(crate::audio::SoundEffect::Coin);
                } else {
                    mario.num_coins = mario.num_coins.saturating_add(1);
                    mario.heal_counter = mario.heal_counter.saturating_add(1);
                    out.sfx = Some(crate::audio::SoundEffect::Coin);
                }
                continue;
            }

            // 2. Champiñón 1-UP y corazón de recuperación.
            if matches!(bhv_name, "bhv1Up" | "bhv1UpSliding" | "bhvHidden1Up")
                && dist_xz_sq < 110.0 * 110.0
                && dy_abs < 160.0
            {
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                mario.num_lives = mario.num_lives.saturating_add(1);
                out.sfx = Some(crate::audio::SoundEffect::OneUp);
                continue;
            }
            if bhv_name == "bhvRecoveryHeart" && dist_xz_sq < 120.0 * 120.0 && dy_abs < 160.0 {
                if mario.forward_vel.abs() > 4.0 {
                    mario.heal_counter = mario.heal_counter.saturating_add(1);
                }
                continue;
            }

            // 3. Estrella de Poder (`BehaviorType::Star` / `bhvStar` / `bhvSpawnedStar*`).
            if (self.objects[idx].behavior == BehaviorType::Star
                || matches!(
                    bhv_name,
                    "bhvStar" | "bhvSpawnedStar" | "bhvSpawnedStarNoLevelExit"
                ))
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 115.0 * 115.0
                && dy_abs < 170.0
            {
                let param = self.objects[idx].behavior_param;
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                mario.num_stars = mario.num_stars.saturating_add(1);
                if param < 7 {
                    out.collected_star_slot = Some(param);
                }
                out.sfx = Some(crate::audio::SoundEffect::Star);
                if level == crate::level::LevelId::Bowser3 {
                    out.grand_star_victory = true;
                }
                return out;
            }

            // 4. Bloques de exclamación `!` (`bhvExclamationBox`) e interruptores de gorra (`bhvCapSwitch`).
            if bhv_name == "bhvCapSwitch" && dist_xz_sq < 130.0 * 130.0 && dy_abs < 150.0 && pisoton
            {
                let flag = match self.objects[idx].behavior_param & 3 {
                    0 => 1_u32 << 1, // SAVE_FLAG_HAVE_WING_CAP
                    1 => 1_u32 << 2, // SAVE_FLAG_HAVE_METAL_CAP
                    _ => 1_u32 << 3, // SAVE_FLAG_HAVE_VANISH_CAP
                };
                out.unlocked_save_flags |= flag;
                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                self.objects[idx].pos.y = self.objects[idx].home.y - 35.0;
                continue;
            }

            if bhv_name == "bhvExclamationBox" && dist_xz_sq < 130.0 * 130.0 && dy_abs < 190.0 {
                let golpe_caja =
                    atacando || (mario.vel.y > 4.0 && mario.pos.y < self.objects[idx].pos.y);
                if golpe_caja {
                    let bp = self.objects[idx].behavior_param;
                    let spos = self.objects[idx].pos;
                    self.objects[idx].active = false;
                    self.active_count = self.active_count.saturating_sub(1);
                    mario.vel.y = mario.vel.y.min(0.0);
                    match bp {
                        0 => {
                            out.granted_cap = Some((0, 1_800));
                            out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                        }
                        1 => {
                            out.granted_cap = Some((1, 600));
                            out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                        }
                        2 => {
                            out.granted_cap = Some((2, 600));
                            out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                        }
                        4..=6 => {
                            let c = if bp == 4 {
                                1
                            } else if bp == 5 {
                                3
                            } else {
                                10
                            };
                            mario.num_coins = mario.num_coins.saturating_add(c);
                            out.sfx = Some(crate::audio::SoundEffect::Coin);
                        }
                        7 => {
                            mario.num_lives = mario.num_lives.saturating_add(1);
                            out.sfx = Some(crate::audio::SoundEffect::OneUp);
                        }
                        _ => {
                            let slot = bp.saturating_sub(8).min(5);
                            spawn_star_at = Some((spos + Vec3f::new(0.0, 160.0, 0.0), slot));
                            out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                        }
                    }
                    continue;
                }
            }

            // 5. Cañones interactivos (`bhvCannon` / `bhvCannonClosed` una vez abiertos `model == 0x80`).
            if matches!(bhv_name, "bhvCannon" | "bhvCannonClosed")
                && self.objects[idx].model == 0x80
                && dist_xz_sq < 115.0 * 115.0
                && dy_abs < 140.0
                && mario.vel.y <= 2.0
            {
                out.entered_cannon = Some((idx as u16, self.objects[idx].face_angle.y));
                return out;
            }

            // 6. Carteles, Bob-omb Buddies, Toads (3 estrellas secretas) y MIPS (2 estrellas secretas).
            if matches!(
                bhv_name,
                "bhvMessagePanel"
                    | "bhvSignOnWall"
                    | "bhvBobombBuddy"
                    | "bhvBobombBuddyOpensCannon"
                    | "bhvToadMessage"
                    | "bhvYoshi"
            ) && dist_xz_sq < 170.0 * 170.0
                && dy_abs < 160.0
                && input.just_pressed(crate::buttons::B)
            {
                let dlg = if bhv_name == "bhvYoshi" {
                    161
                } else if bhv_name == "bhvBobombBuddyOpensCannon" {
                    for o in &mut self.objects {
                        if !o.active {
                            continue;
                        }
                        let oname = rm64_assets::behaviors::BEHAVIORS
                            .get(o.bhv as usize)
                            .map(|(nm, _)| *nm)
                            .unwrap_or("");
                        if oname == "bhvCannonClosed" {
                            o.model = 0x80; // `MODEL_CANNON_BASE` (abre el cañón y retira la tapa `0xC9`)
                            o.face_angle.x = 0x2000;
                        }
                    }
                    out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                    let bp = u16::from(self.objects[idx].behavior_param).min(169);
                    if bp == 0 {
                        105 // `DIALOG_105`: "Ready for blastoff! Come on, hop into the cannon!"
                    } else {
                        bp
                    }
                } else if bhv_name == "bhvToadMessage" {
                    let stars = save.total_stars();
                    if stars >= 12 && (save.flags & (1 << 24)) == 0 {
                        out.unlocked_save_flags |= 1 << 24;
                        mario.num_stars = mario.num_stars.saturating_add(1);
                        out.sfx = Some(crate::audio::SoundEffect::Star);
                        82
                    } else if stars >= 25 && (save.flags & (1 << 25)) == 0 {
                        out.unlocked_save_flags |= 1 << 25;
                        mario.num_stars = mario.num_stars.saturating_add(1);
                        out.sfx = Some(crate::audio::SoundEffect::Star);
                        76
                    } else if stars >= 35 && (save.flags & (1 << 26)) == 0 {
                        out.unlocked_save_flags |= 1 << 26;
                        mario.num_stars = mario.num_stars.saturating_add(1);
                        out.sfx = Some(crate::audio::SoundEffect::Star);
                        83
                    } else {
                        u16::from(self.objects[idx].behavior_param).min(169)
                    }
                } else {
                    u16::from(self.objects[idx].behavior_param).min(169)
                };
                out.opened_dialog = Some(dlg);
                return out;
            }

            if bhv_name == "bhvMips" && dist_xz_sq < 135.0 * 135.0 && dy_abs < 140.0 {
                let stars = save.total_stars();
                let bit = if (save.flags & (1 << 27)) == 0 {
                    1_u32 << 27
                } else if stars >= 50 && (save.flags & (1 << 28)) == 0 {
                    1_u32 << 28
                } else {
                    0
                };
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                if bit != 0 {
                    out.unlocked_save_flags |= bit;
                    mario.num_stars = mario.num_stars.saturating_add(1);
                    out.sfx = Some(crate::audio::SoundEffect::Star);
                    out.opened_dialog = Some(84);
                }
                continue;
            }

            // 7. Jefes de curso: King Bob-omb, Whomp King, Big/Chill Bully, Big Boo, Wiggler, Eyerok.
            if matches!(
                bhv_name,
                "bhvKingBobomb"
                    | "bhvWhompKingBoss"
                    | "bhvBigBully"
                    | "bhvBigBullyWithMinions"
                    | "bhvBigChillBully"
                    | "bhvBalconyBigBoo"
                    | "bhvGhostHuntBigBoo"
                    | "bhvMerryGoRoundBigBoo"
                    | "bhvWigglerHead"
                    | "bhvEyerokBoss"
                    | "bhvPiranhaPlant"
            ) {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                // IA de acecho del jefe dentro de su arena.
                if dist_xz_sq < 1_800.0 * 1_800.0 {
                    let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                    self.objects[idx].face_angle.y =
                        approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x220);
                    if dist_xz_sq > 210.0 * 210.0 && sc.timer > 20 {
                        self.objects[idx].pos.x +=
                            rm64_math::sins(self.objects[idx].face_angle.y) * 4.5;
                        self.objects[idx].pos.z +=
                            rm64_math::coss(self.objects[idx].face_angle.y) * 4.5;
                    }
                }
                sc.timer = sc.timer.saturating_add(1);

                // Big Bully / Chill Bully cae a la lava/agua helada al alejarse de la plataforma.
                if matches!(
                    bhv_name,
                    "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully"
                ) {
                    let arena_d = self.objects[idx].pos - self.objects[idx].home;
                    if arena_d.x * arena_d.x + arena_d.z * arena_d.z > 920.0 * 920.0 {
                        let home = self.objects[idx].home;
                        self.objects[idx].active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                        spawn_star_at = Some((home + Vec3f::new(0.0, 200.0, 0.0), 0));
                        out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                        continue;
                    }
                }

                if dist_xz_sq < 230.0 * 230.0 && dy_abs < 240.0 && sc.timer > 25 {
                    if atacando || pisoton {
                        sc.timer = 0;
                        sc.sub_timer += 1;
                        let push_yaw = mario.face_angle.0 .0;
                        let push_dist = if matches!(
                            bhv_name,
                            "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully"
                        ) {
                            340.0
                        } else {
                            140.0
                        };
                        self.objects[idx].pos.x += rm64_math::sins(push_yaw) * push_dist;
                        self.objects[idx].pos.z += rm64_math::coss(push_yaw) * push_dist;
                        mario.vel.y = 28.0;
                        out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);

                        if sc.sub_timer >= 3
                            && !matches!(
                                bhv_name,
                                "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully"
                            )
                        {
                            let spos = self.objects[idx].home + Vec3f::new(0.0, 200.0, 0.0);
                            self.objects[idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            spawn_star_at = Some((spos, 0));
                            out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                            continue;
                        }
                    } else if !metal_invuln {
                        let _ = mario.take_damage_and_knock_back(self.objects[idx].pos, 2, false);
                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    }
                }
                self.objects[idx].state = ObjectState::Script(sc);
                continue;
            }

            // 8. Combates contra Bowser 1, 2 y 3 (`bhvBowser`: agarre de cola, giro con stick y lanzamiento a bombas).
            if bhv_name == "bhvBowser" {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                sc.timer = sc.timer.saturating_add(1);

                match sc.action {
                    // 0 = Acechando a Mario en la arena.
                    0 => {
                        let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                        let diff = yaw_to_mario.wrapping_sub(self.objects[idx].face_angle.y);
                        self.objects[idx].face_angle.y =
                            approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x160);
                        if dist_xz_sq > 280.0 * 280.0 && dist_xz_sq < 2_200.0 * 2_200.0 {
                            self.objects[idx].pos.x +=
                                rm64_math::sins(self.objects[idx].face_angle.y) * 3.2;
                            self.objects[idx].pos.z +=
                                rm64_math::coss(self.objects[idx].face_angle.y) * 3.2;
                        }

                        // Mario detrás de la cola de Bowser (`|diff| > 110°`) y pulsa B o ataca.
                        let detras_de_cola = diff.unsigned_abs() > 0x4E00;
                        if dist_xz_sq < 290.0 * 290.0
                            && dy_abs < 220.0
                            && (detras_de_cola && (input.held(crate::buttons::B) || atacando))
                        {
                            sc.action = 2; // Sujetado por la cola
                            sc.timer = 0;
                            sc.move_pitch = 0x280;
                            out.sfx = Some(crate::audio::SoundEffect::MarioJump);
                        } else if dist_xz_sq < 180.0 * 180.0
                            && dy_abs < 200.0
                            && !detras_de_cola
                            && !metal_invuln
                        {
                            let _ =
                                mario.take_damage_and_knock_back(self.objects[idx].pos, 3, false);
                            out.sfx = Some(crate::audio::SoundEffect::BowserRoar);
                        }
                    }
                    // 2 = Mario gira a Bowser 360° por la cola con el stick y lo lanza con B / A!
                    2 => {
                        let spin_boost = ((i32::from(input.stick_x.unsigned_abs())
                            + i32::from(input.stick_y.unsigned_abs()))
                            * 10)
                            .min(0x0D00) as i16;
                        let vel_giro = 0x0380_i16.saturating_add(spin_boost);
                        mario.face_angle.0 .0 = mario.face_angle.0 .0.wrapping_add(vel_giro);
                        mario.forward_vel = 0.0;
                        let yaw = mario.face_angle.0 .0;
                        self.objects[idx].pos = Vec3f::new(
                            mario.pos.x + rm64_math::sins(yaw) * 190.0,
                            mario.pos.y + 20.0,
                            mario.pos.z + rm64_math::coss(yaw) * 190.0,
                        );
                        self.objects[idx].face_angle.y = yaw;

                        if sc.timer > 12
                            && input.just_pressed(crate::buttons::B | crate::buttons::A)
                        {
                            sc.action = 3; // Lanzado volando!
                            sc.timer = 0;
                            self.objects[idx].move_yaw = yaw;
                            self.objects[idx].forward_vel = 42.0;
                            self.objects[idx].vel.y = 28.0;
                            out.sfx = Some(crate::audio::SoundEffect::MarioSoLongBowser);
                        }
                    }
                    // 3 = Bowser volando hacia las bombas del perímetro (`bhvBowserBomb`).
                    3 => {
                        self.objects[idx].pos.x += rm64_math::sins(self.objects[idx].move_yaw)
                            * self.objects[idx].forward_vel;
                        self.objects[idx].pos.z += rm64_math::coss(self.objects[idx].move_yaw)
                            * self.objects[idx].forward_vel;
                        self.objects[idx].vel.y -= 1.8;
                        self.objects[idx].pos.y += self.objects[idx].vel.y;

                        if bowser_bomb_hit {
                            sc.sub_timer += 1;
                            let hits_needed = if level == crate::level::LevelId::Bowser3 {
                                3
                            } else {
                                1
                            };
                            if sc.sub_timer >= hits_needed {
                                let center = self.objects[idx].home + Vec3f::new(0.0, 180.0, 0.0);
                                self.objects[idx].active = false;
                                self.active_count = self.active_count.saturating_sub(1);
                                match level {
                                    crate::level::LevelId::Bowser1 => {
                                        out.unlocked_save_flags |= 1 << 4; // SAVE_FLAG_HAVE_KEY_1
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                        out.opened_dialog = Some(119);
                                    }
                                    crate::level::LevelId::Bowser2 => {
                                        out.unlocked_save_flags |= 1 << 5; // SAVE_FLAG_HAVE_KEY_2
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                        out.opened_dialog = Some(120);
                                    }
                                    _ => {
                                        spawn_star_at = Some((center, 0));
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                    }
                                }
                                continue;
                            }
                            self.objects[idx].pos =
                                self.objects[idx].home + Vec3f::new(0.0, 120.0, 0.0);
                            self.objects[idx].vel = Vec3f::ZERO;
                            sc.action = 0;
                            sc.timer = 0;
                            out.sfx = Some(crate::audio::SoundEffect::BowserRoar);
                        } else if self.objects[idx].pos.y <= self.objects[idx].home.y {
                            self.objects[idx].pos.y = self.objects[idx].home.y;
                            let arena_r = self.objects[idx].pos - self.objects[idx].home;
                            if arena_r.x * arena_r.x + arena_r.z * arena_r.z > 1_650.0 * 1_650.0 {
                                // Recupera el centro de la arena saltando de vuelta.
                                self.objects[idx].pos = self.objects[idx].home;
                            }
                            self.objects[idx].vel = Vec3f::ZERO;
                            sc.action = 0;
                            sc.timer = 0;
                        }
                    }
                    _ => sc.action = 0,
                }
                self.objects[idx].state = ObjectState::Script(sc);
            }
        }

        if activate_blue_coins {
            for o in &mut self.objects {
                if !o.active {
                    continue;
                }
                if let Some(("bhvHiddenBlueCoin", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize)
                {
                    o.model = 0x76; // MODEL_BLUE_COIN
                }
            }
        }

        if let Some((fpos, shape, room)) = spawn_coin_formation {
            self.spawn_coin_formation_children(fpos, shape, room);
        }

        if let Some((spos, slot)) = spawn_star_at {
            self.spawn_power_star(spos, slot);
        }

        out
    }

    /// Instancia las monedas hijas de `bhvCoinFormation` (`coin.inc.c:167-215`: línea horizontal,
    /// vertical, anillo horizontal, anillo vertical o flecha) heredando la habitación del padre.
    fn spawn_coin_formation_children(&mut self, center: Vec3f, param: u8, room: u8) {
        let bhv = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvYellowCoin", |(n, _)| n)
            .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);
        const ARROW: [(f32, f32); 8] = [
            (0.0, -200.0),
            (0.0, -100.0),
            (0.0, 0.0),
            (0.0, 100.0),
            (0.0, 200.0),
            (-140.0, 60.0),
            (140.0, 60.0),
            (0.0, 300.0),
        ];
        let mask = param & 0x07;
        let count: usize = if matches!(mask, 2..=4) { 8 } else { 5 };
        for (i, &(ax, az)) in ARROW.iter().enumerate().take(count) {
            let offset = match mask {
                // Línea vertical de 5 monedas.
                1 => Vec3f::new(0.0, (i as f32) * 160.0, 0.0),
                // Anillo horizontal de 8 monedas.
                2 => {
                    let ang = ((i * 0x2000) as u16) as i16;
                    Vec3f::new(
                        rm64_math::sins(ang) * 300.0,
                        0.0,
                        rm64_math::coss(ang) * 300.0,
                    )
                }
                // Anillo vertical de 8 monedas.
                3 => {
                    let ang = ((i * 0x2000) as u16) as i16;
                    Vec3f::new(
                        rm64_math::coss(ang) * 300.0,
                        rm64_math::sins(ang) * 300.0 + 300.0,
                        0.0,
                    )
                }
                // Flecha de 8 monedas.
                4 => Vec3f::new(ax, 0.0, az),
                // Línea horizontal de 5 monedas (`i - 2`).
                _ => Vec3f::new(((i as i32 - 2) * 160) as f32, 0.0, 0.0),
            };
            if let Some(id) = self.spawn_del_nivel_con_param(
                center + offset,
                BehaviorType::Coin,
                modelos::YELLOW_COIN,
                0,
                bhv,
                0,
            ) {
                if let Some(c) = self.get_mut(id) {
                    c.room = room;
                }
            }
        }
    }

    /// Crea una Estrella de Poder coleccionable en `pos` asociada al índice `star_slot` (`0..7`).
    pub fn spawn_power_star(&mut self, pos: Vec3f, star_slot: u8) -> Option<ObjectId> {
        let bhv = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvStar", |(n, _)| n)
            .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);
        self.spawn_del_nivel_con_param(pos, BehaviorType::Star, modelos::STAR, 0, bhv, star_slot)
    }

    /// Resuelve el contacto de Mario con todos los objetos activos.
    ///
    /// Equivalente a `mario_process_interactions`.
    ///
    /// # Un objeto por frame, no todos
    ///
    /// En cuanto una interacción cambia la acción de Mario, el resto del frame se descarta.
    /// Es lo que impide que dos Goombas pegados le hagan daño dos veces en el mismo frame.
    pub fn process_mario_interactions(
        &mut self,
        mario: &mut crate::mario::MarioState,
        rng: &mut random::Rng,
    ) {
        let _ = rng;

        // Las acciones intangibles no tocan nada. La referencia guarda con esto el bucle
        // entero, no cada objeto.
        const INTANGIBLE: u32 = 1 << 12;
        if mario.action & INTANGIBLE != 0 {
            return;
        }

        for obj in self.objects.iter_mut() {
            if !obj.active {
                continue;
            }

            // Solo los enemigos tienen caja por ahora. Los demás objetos entran cuando se
            // implemente su comportamiento.
            let (radio, altura, dano) = match obj.state {
                // La caja de una puerta existe pero no hace daño; entrar por ella es cosa de
                // la interacción de puerta, que todavía no está.
                ObjectState::Door { .. } => continue,
                ObjectState::Goomba { size, .. } => (
                    enemies::GOOMBA_HITBOX.radius,
                    enemies::GOOMBA_HITBOX.height,
                    size.properties().damage,
                ),
                ObjectState::Bobomb { .. } => (
                    enemies::GOOMBA_HITBOX.radius,
                    enemies::GOOMBA_HITBOX.height,
                    1,
                ),
                ObjectState::None | ObjectState::Script(_) => continue,
            };

            let caja_mario = crate::mario::interaction::Cylinder {
                pos: mario.pos,
                radius: MARIO_HITBOX_RADIUS,
                height: MARIO_HITBOX_HEIGHT,
                down_offset: 0.0,
            };
            let caja_obj = crate::mario::interaction::Cylinder {
                pos: obj.pos,
                radius: radio,
                height: altura,
                down_offset: 0.0,
            };
            if !crate::mario::interaction::hitbox_overlap(&caja_mario, &caja_obj) {
                continue;
            }

            let delta = obj.pos - mario.pos;
            let ctx = crate::mario::interaction::InteractionContext {
                action: mario.action,
                attack: crate::mario::interaction::AttackFlags::default(),
                action_state: 0,
                face_yaw: mario.face_angle.0 .0,
                angle_to_object: rm64_math::atan2s(delta.z, delta.x),
                forward_vel: mario.forward_vel,
                vel_y: mario.vel.y,
                pos_y: mario.pos.y,
                object_y: obj.pos.y,
            };

            match crate::mario::interaction::interact_bounce_top(&ctx, mario.metal_cap) {
                crate::mario::interaction::BounceTop::Attacked {
                    interaction,
                    bounces_off,
                } => {
                    obj.take_attack();

                    // El retroceso del golpe cuerpo a cuerpo, si lo hay.
                    let en_aire = mario.action & crate::mario::actions::ACT_FLAG_AIR != 0;
                    if let Some(v) = crate::mario::interaction::attack_recoil(interaction, en_aire)
                    {
                        mario.forward_vel = v;
                    }

                    if bounces_off {
                        let (y, vel_y) =
                            crate::mario::interaction::bounce_off_object(obj.pos.y, altura, false);
                        mario.pos.y = y;
                        mario.vel.y = vel_y;
                    }

                    // Atacar no cambia la acción de Mario, así que sigue mirando objetos.
                }

                crate::mario::interaction::BounceTop::Damaged => {
                    if mario
                        .take_damage_and_knock_back(obj.pos, dano, false)
                        .is_some()
                    {
                        // Recibir un golpe SÍ cambia la acción: se acaba el frame aquí.
                        return;
                    }
                }
            }
        }
    }
}

impl GameObject {
    /// Apunta las monedas de botín que este objeto suelta al morir.
    ///
    /// Equivalente a la parte de `obj_die_if_health_non_positive` que reparte botín
    /// (`game/obj_behaviors_2.c:627`), pasando por `obj_spawn_loot_coins`.
    ///
    /// # Se pide, no se crea
    ///
    /// Esto corre **dentro** del recorrido del pool, así que no puede crear nada: ver [`cola`].
    /// Se apunta y nacen al drenar, en este mismo frame.
    ///
    /// La velocidad vertical es la de la referencia —`baseVelY` de 20 para el botín de un
    /// enemigo— y es lo que hace que las monedas salten en vez de aparecer en el suelo.
    fn suelta_botin(&self, cola: &mut cola::SpawnQueue, monedas: u8) {
        for _ in 0..monedas {
            if !cola.pedir(self.pos, BehaviorType::Coin, enemies::BOTIN_VEL_Y) {
                // La cola llena ya se cuenta sola. Cortar aquí evita pedir el resto para nada.
                break;
            }
        }
    }

    /// El objeto recibe un ataque de Mario.
    ///
    /// Un Goomba diminuto muere en el acto; los grandes pasan a su acción de contestar, que
    /// los deja saltando hacia Mario. El Bob-omb estalla.
    fn take_attack(&mut self) {
        match self.state {
            // A una puerta no se le puede pegar: se abre o no se abre.
            ObjectState::Door { .. } => {}
            ObjectState::Goomba {
                size, ref mut act, ..
            } => {
                if enemies::goomba_dies_from_weak_attack(size) {
                    self.active = false;
                } else {
                    *act = enemies::GoombaAct::AttackedMario;
                }
            }
            ObjectState::Bobomb { ref mut act, .. } => {
                *act = enemies::BobombAct::Explode;
            }
            ObjectState::None | ObjectState::Script(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spawn_y_despacho_de_objetos() {
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn(Vec3f::new(0.0, 10.0, 0.0), BehaviorType::Coin)
            .unwrap();
        assert_eq!(id, ObjectId(0));

        let first_obj = pool.active_objects().next().unwrap();
        assert_eq!(first_obj.behavior, BehaviorType::Coin);
    }

    fn suelo() -> [crate::collision::Surface; 1] {
        [crate::collision::Surface::from_f32(
            Vec3f::new(-4000.0, 0.0, -4000.0),
            Vec3f::new(0.0, 0.0, 4000.0),
            Vec3f::new(4000.0, 0.0, -4000.0),
            crate::collision::SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")]
    }

    /// **El Goomba persigue a Mario cuando se acerca.**
    ///
    /// Es la prueba de que el comportamiento se ejecuta de verdad: no se mueve solo, decide.
    #[test]
    fn el_goomba_persigue_a_mario_cuando_se_acerca() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        // Mario dentro del radio de persecucion.
        let mario = Vec3f::new(0.0, 0.0, 300.0);
        for _ in 0..20 {
            pool.step(&grid, mario, &mut rng);
        }

        let g = &pool.objects[0];
        assert!(
            g.forward_vel > enemies::GOOMBA_WALK_SPEED,
            "deberia haber acelerado a perseguir, va a {}",
            g.forward_vel
        );
    }

    /// Lejos de Mario, el Goomba pasea despacio.
    #[test]
    fn lejos_de_mario_el_goomba_pasea() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mario = Vec3f::new(0.0, 0.0, 5000.0);
        for _ in 0..30 {
            pool.step(&grid, mario, &mut rng);
        }

        let g = &pool.objects[0];
        let tope = enemies::GOOMBA_WALK_SPEED * enemies::GoombaSize::Regular.properties().scale;
        assert!(
            g.forward_vel <= tope + 0.01,
            "deberia pasear, va a {}",
            g.forward_vel
        );
    }

    /// **El Bob-omb se enciende al ver a Mario y estalla al agotarse la mecha.**
    #[test]
    fn el_bobomb_se_enciende_y_estalla() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::bobomb(Vec3f::ZERO);
        pool.active_count = 1;

        // Mario justo delante, dentro del arco de vision.
        let mario = Vec3f::new(0.0, 0.0, 500.0);

        pool.step(&grid, mario, &mut rng);
        assert!(
            matches!(
                pool.objects[0].state,
                ObjectState::Bobomb { fuse_lit: true, .. }
            ),
            "deberia haberse encendido"
        );

        // Y pasada la mecha, desaparece.
        for _ in 0..enemies::BOBOMB_FUSE_FRAMES + 5 {
            pool.step(&grid, mario, &mut rng);
        }
        assert!(!pool.objects[0].active, "deberia haber estallado");
    }

    /// **Fuera de su radio, el Bob-omb no hace nada.**
    ///
    /// Es lo que evita que cien Bob-ombs dispersos cuesten cien pasos por frame.
    #[test]
    fn fuera_de_su_radio_el_bobomb_duerme() {
        let surfaces = suelo();
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(1);

        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::bobomb(Vec3f::ZERO);
        pool.active_count = 1;

        let lejos = Vec3f::new(0.0, 0.0, enemies::BOBOMB_ACTIVE_RADIUS * 2.0);
        let antes = pool.objects[0].pos;

        for _ in 0..50 {
            pool.step(&grid, lejos, &mut rng);
        }

        assert_eq!(pool.objects[0].pos, antes, "no deberia moverse");
        assert!(matches!(
            pool.objects[0].state,
            ObjectState::Bobomb {
                fuse_lit: false,
                ..
            }
        ));
    }

    /// **Los dos enemigos usan motores distintos, y los dos caen.**
    ///
    /// Es la comprobacion que ata la asimetria de la gravedad de punta a punta.
    #[test]
    fn los_dos_enemigos_caen_con_motores_distintos() {
        let g = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        let b = GameObject::bobomb(Vec3f::ZERO);

        assert!(g.gravity < 0.0, "la del Goomba es negativa");
        assert!(b.gravity > 0.0, "la del Bob-omb es positiva");
    }

    /// **Caer encima de un Goomba lo mata y rebota a Mario.**
    ///
    /// Es la mitad del contacto que va de Mario al enemigo.
    #[test]
    fn caer_encima_de_un_goomba_lo_mata() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Tiny);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::new(0.0, 40.0, 0.0));
        mario.set_action(crate::mario::actions::ACT_FREEFALL);
        mario.vel.y = -20.0;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(!pool.objects[0].active, "el diminuto muere de un pisoton");
        assert!(mario.vel.y > 0.0, "y Mario rebota, va a {}", mario.vel.y);
    }

    /// **Tocar un Goomba desde el suelo hace dano a Mario.**
    ///
    /// Es la otra mitad: sin ataque, el enemigo gana.
    #[test]
    fn tocar_un_goomba_de_pie_hace_dano() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::ZERO);
        mario.set_action(crate::mario::actions::ACT_IDLE);

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(pool.objects[0].active, "el Goomba sobrevive");
        assert!(mario.hurt_counter > 0, "y Mario recibe dano");
    }

    /// **Golpear un Goomba desde abajo no lo mata.**
    ///
    /// La mascara de ataque excluye ese caso a proposito.
    ///
    /// Escribi este test con un Goomba diminuto y el dano salio cero. No era un fallo: el
    /// diminuto tiene dano cero en su tabla, asi que **no puede herir a nadie**. Hace falta
    /// uno normal para que el golpe se note.
    #[test]
    fn desde_abajo_el_goomba_no_muere() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] =
            GameObject::goomba(Vec3f::new(0.0, 60.0, 0.0), enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::new(0.0, 0.0, 0.0));
        mario.set_action(crate::mario::actions::ACT_JUMP);
        mario.vel.y = 20.0;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(pool.objects[0].active, "sigue vivo");
        assert!(mario.hurt_counter > 0, "y encima duele");
    }

    /// **El Goomba diminuto no puede herir a nadie.**
    ///
    /// Su dano es cero en la tabla de propiedades, asi que empuja pero no quita salud.
    #[test]
    fn el_goomba_diminuto_no_puede_herir() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Tiny);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::ZERO);
        mario.set_action(crate::mario::actions::ACT_IDLE);

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert_eq!(mario.hurt_counter, 0, "sin dano");
        assert!(
            crate::mario::knockback::ground_knockback(mario.action).is_some(),
            "pero si empuja, quedo en {:#010x}",
            mario.action
        );
    }

    /// **La gorra metalica convierte cualquier roce en ataque.**
    ///
    /// Ni siquiera hace falta moverse: tocar mata.
    #[test]
    fn con_gorra_metalica_tocar_mata() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Tiny);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::ZERO);
        mario.set_action(crate::mario::actions::ACT_IDLE);
        mario.metal_cap = true;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(!pool.objects[0].active, "muere aunque Mario este quieto");
        assert_eq!(mario.hurt_counter, 0, "y sin danar a Mario");
    }

    /// **Un Goomba grande contesta en vez de morir.**
    ///
    /// Un golpe flojo lo deja saltando hacia Mario, mas peligroso que antes.
    #[test]
    fn un_goomba_grande_contesta_en_vez_de_morir() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Huge);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::new(0.0, 40.0, 0.0));
        mario.set_action(crate::mario::actions::ACT_FREEFALL);
        mario.vel.y = -20.0;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(pool.objects[0].active, "sobrevive");
        assert!(matches!(
            pool.objects[0].state,
            ObjectState::Goomba {
                act: enemies::GoombaAct::AttackedMario,
                ..
            }
        ));
    }

    /// **Lejos del enemigo no pasa nada.**
    ///
    /// El solape es un cilindro: fuera de el, ni ataque ni dano.
    #[test]
    fn lejos_del_enemigo_no_pasa_nada() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::new(0.0, 0.0, 1000.0));
        mario.set_action(crate::mario::actions::ACT_IDLE);

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(pool.objects[0].active);
        assert_eq!(mario.hurt_counter, 0);
    }

    /// **El solape es un cilindro, no una esfera.**
    ///
    /// Justo encima y a la misma distancia horizontal, la esfera diria que no y el cilindro
    /// que si. Es donde se decide si pisas al Goomba o te da el.
    #[test]
    fn el_solape_es_un_cilindro() {
        use crate::mario::interaction::{hitbox_overlap, Cylinder};

        let mario = |p: Vec3f| Cylinder {
            pos: p,
            radius: 37.0,
            height: 160.0,
            down_offset: 0.0,
        };
        let goomba = |p: Vec3f| Cylinder {
            pos: p,
            radius: 72.0,
            height: 50.0,
            down_offset: 0.0,
        };

        // A la misma altura y dentro del radio: contacto.
        assert!(hitbox_overlap(
            &mario(Vec3f::ZERO),
            &goomba(Vec3f::new(50.0, 0.0, 0.0))
        ));

        // Justo fuera del radio: no.
        assert!(!hitbox_overlap(
            &mario(Vec3f::ZERO),
            &goomba(Vec3f::new(200.0, 0.0, 0.0))
        ));

        // Dentro del radio pero muy por encima: tampoco.
        assert!(!hitbox_overlap(
            &mario(Vec3f::ZERO),
            &goomba(Vec3f::new(0.0, -500.0, 0.0))
        ));
    }

    /// La comparacion horizontal es estricta.
    #[test]
    fn a_distancia_exacta_no_hay_contacto() {
        use crate::mario::interaction::{hitbox_overlap, Cylinder};

        let mario = |p: Vec3f| Cylinder {
            pos: p,
            radius: 37.0,
            height: 160.0,
            down_offset: 0.0,
        };
        let goomba = |p: Vec3f| Cylinder {
            pos: p,
            radius: 72.0,
            height: 50.0,
            down_offset: 0.0,
        };

        // Distancia exactamente igual a la suma de radios: 37 + 72 = 109.
        assert!(!hitbox_overlap(
            &mario(Vec3f::ZERO),
            &goomba(Vec3f::new(109.0, 0.0, 0.0))
        ));

        // Y un pelo mas cerca si toca.
        assert!(hitbox_overlap(
            &mario(Vec3f::ZERO),
            &goomba(Vec3f::new(108.0, 0.0, 0.0))
        ));
    }
    /// **Una ranura reciclada no hereda el estado del objeto anterior.**
    ///
    /// `step` despacha por `state` y no por `behavior`, así que una ranura liberada por un
    /// Bob-omb que estalló conservaba su `ObjectState::Bobomb` con la mecha a medias: el objeto
    /// siguiente ejecutaba `step_bobomb` y volvía a estallar. No se notaba porque en producción
    /// solo se llamaba a `spawn` al entrar en un área, sobre un pool recién hecho.
    #[test]
    fn una_ranura_reciclada_no_hereda_nada() {
        let mut pool = ObjectPool::new();

        let id = pool
            .spawn(Vec3f::new(100.0, 0.0, 100.0), BehaviorType::Bobomb)
            .expect("cabe");
        // Se le mete estado y velocidad, como haría su comportamiento.
        let obj = &mut pool.objects[id.0 as usize];
        obj.vel = Vec3f::new(9.0, 9.0, 9.0);
        obj.forward_vel = 40.0;
        obj.active = false;

        // Y la ranura se reutiliza para otra cosa.
        let nuevo = pool
            .spawn(Vec3f::new(-50.0, 0.0, -50.0), BehaviorType::Coin)
            .expect("cabe");
        assert_eq!(nuevo, id, "es la misma ranura");

        let obj = &pool.objects[nuevo.0 as usize];
        assert_eq!(obj.behavior, BehaviorType::Coin);
        assert_eq!(obj.vel, Vec3f::ZERO, "sin la velocidad del anterior");
        assert_eq!(obj.forward_vel, 0.0, "ni su avance");
        assert!(
            matches!(obj.state, ObjectState::None),
            "ni su estado: era {:?}",
            obj.state
        );
    }
    /// **Lo que se pide durante el recorrido nace en el mismo frame.**
    ///
    /// Es la regla que sale de la referencia: `try_allocate_object` inserta al final de la lista
    /// y el recorrido va hacia delante, así que el original visita lo recién añadido. Si naciera
    /// al frame siguiente, la moneda de un enemigo aparecería un frame tarde y en otro sitio,
    /// porque el enemigo ya se habría movido.
    #[test]
    fn lo_pedido_durante_el_recorrido_nace_en_el_frame() {
        let surfaces = [crate::collision::Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            crate::collision::SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(0);

        let mut pool = ObjectPool::new();
        let antes = pool.active_objects().count();

        // Lo que haría un comportamiento desde dentro del bucle.
        assert!(pool
            .cola
            .pedir(Vec3f::new(10.0, 20.0, 30.0), BehaviorType::Coin, 20.0));

        pool.step(&grid, Vec3f::ZERO, &mut rng);

        assert_eq!(
            pool.active_objects().count(),
            antes + 1,
            "la moneda tiene que existir al acabar el frame"
        );
        assert!(pool.cola.is_empty(), "y la cola queda vacía");

        let moneda = pool
            .active_objects()
            .find(|o| o.behavior == BehaviorType::Coin)
            .expect("existe");
        assert_eq!(moneda.pos, Vec3f::new(10.0, 20.0, 30.0));
        assert_eq!(moneda.vel.y, 20.0, "el botín sale hacia arriba");
    }

    /// **Un Goomba diminuto muere sin soltar nada, y es explícito en la referencia.**
    ///
    /// `goomba_act_attacked_mario` le pone `oNumLootCoins = 0` justo antes de matarlo. Los otros
    /// dos tamaños traen cinco del script de comportamiento, aunque hoy no mueran por ese camino.
    #[test]
    fn el_goomba_diminuto_no_suelta_botin() {
        assert_eq!(enemies::goomba_loot_coins(enemies::GoombaSize::Tiny), 0);
        assert_eq!(enemies::goomba_loot_coins(enemies::GoombaSize::Regular), 5);
        assert_eq!(enemies::goomba_loot_coins(enemies::GoombaSize::Huge), 5);
    }

    /// **La cola llena no hace desaparecer un frame, solo lo que no cupo.**
    ///
    /// Y el drenaje respeta el tope del pool: pedir más de lo que caben ranuras no entra en
    /// pánico, deja de crear.
    #[test]
    fn la_cola_llena_no_rompe_el_frame() {
        let surfaces = [crate::collision::Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            crate::collision::SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")];
        let grid = crate::collision::SpatialCollisionGrid::new(&surfaces);
        let mut rng = random::Rng::new(0);

        let mut pool = ObjectPool::new();
        for _ in 0..cola::CAPACIDAD_COLA + 8 {
            pool.cola.pedir(Vec3f::ZERO, BehaviorType::Coin, 0.0);
        }
        assert_eq!(pool.cola.perdidas(), 8);

        pool.step(&grid, Vec3f::ZERO, &mut rng);

        assert_eq!(
            pool.active_objects().count(),
            cola::CAPACIDAD_COLA,
            "nacen las que cupieron en la cola, ni una más"
        );
    }
}
