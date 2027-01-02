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
pub mod con_mario;
pub mod door;
pub mod door_interact;
pub mod ejecutores;
pub mod enemies;
pub mod mechanisms;
pub mod pasos;
pub mod plataforma;
pub mod quests_120;
pub mod random;
pub mod reloj;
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
    /// Posición en el fotograma anterior (`oPosX/Y/Z` previos), usada para derivar el arrastre
    /// exacto `pos - prev_pos` de plataformas cinemáticas (`apply_platform_displacement`, `ES4-17`).
    pub prev_pos: Vec3f,
    /// Escala visual/física actual `[sx, sy, sz]` (`header.gfx.scale`, `GEO-03`).
    pub scale: [f32; 3],
    /// Palabra completa `oBehParams` de 32 bits (`BPARAM1 << 24 | BPARAM2 << 16 | ...`, `MOT-02`).
    pub bhv_params: u32,
    /// Estado propio del comportamiento.
    pub state: ObjectState,

    /// El byte de parámetros del comportamiento (`oBehParams2ndByte` o empaquetado legado).
    pub behavior_param: u8,
    /// Selector de variante gráfica `oAnimState` para `GEO_SWITCH_CASE` (`GEO-05`, `AGU-17`).
    pub anim_state: u8,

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
            prev_pos: Vec3f::ZERO,
            scale: [1.0, 1.0, 1.0],
            bhv_params: 0,
            state: ObjectState::None,
            behavior_param: 0,
            anim_state: 0,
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
        let p = self.bparam2();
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
            // `bhv_ttc_2d_rotator_update`: los engranajes planos del fondo no son sólidos.
            "bhvTTC2DRotator" if p & 0x01 == 1 => return None,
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
            "bhvSlidingPlatform2" => {
                let c_idx = if self.bhv_params != 0 {
                    (((self.bhv_params >> 16) & 0x0380) >> 7) as u8
                } else {
                    p & 0x07
                };
                match c_idx {
                    0 => "bits_seg7_collision_0701A9A0",
                    1 => "bits_seg7_collision_0701AA0C",
                    2 => "bitfs_seg7_collision_07015714",
                    3 => "bitfs_seg7_collision_07015768",
                    4 => "rr_seg7_collision_070295F8",
                    5 => "rr_seg7_collision_0702967C",
                    7 => "bitdw_seg7_collision_0700F688",
                    _ => return None,
                }
            }
            "bhvAnotherTiltingPlatform" => "bitdw_seg7_collision_0700F688",
            "bhvActivatedBackAndForthPlatform" => {
                let t = if self.bhv_params != 0 {
                    (((self.bhv_params >> 16) & 0x0300) >> 8) as u8
                } else {
                    p & 0x03
                };
                match t {
                    0 => "bits_seg7_collision_0701AD54",
                    1 => "bitfs_seg7_collision_070157E0",
                    _ => "bitfs_seg7_collision_07015124",
                }
            }
            "bhvFerrisWheelAxle" => match p & 0x01 {
                0 => "bits_seg7_collision_0701ACAC",
                _ => "bitdw_seg7_collision_0700F7F0",
            },
            "bhvFerrisWheelPlatform" => match p & 0x01 {
                0 => "bits_seg7_collision_0701AC28",
                _ => "bitdw_seg7_collision_0700F898",
            },
            "bhvAnimatesOnFloorSwitchPress" => {
                let stage = usize::from(self.anim_state.min(4));
                match self.bparam2() {
                    0 => [
                        "bits_seg7_collision_0701B734",
                        "bits_seg7_collision_0701B59C",
                        "bits_seg7_collision_0701B404",
                        "bits_seg7_collision_0701B26C",
                        "bits_seg7_collision_0701B0D4",
                    ][stage],
                    1 => [
                        "bitdw_seg7_collision_0700FD9C",
                        "bitdw_seg7_collision_0700FC7C",
                        "bitdw_seg7_collision_0700FB5C",
                        "bitdw_seg7_collision_0700FA3C",
                        "bitdw_seg7_collision_0700F91C",
                    ][stage],
                    _ => [
                        "rr_seg7_collision_0702A6B4",
                        "rr_seg7_collision_0702A32C",
                        "rr_seg7_collision_07029FA4",
                        "rr_seg7_collision_07029C1C",
                        "rr_seg7_collision_07029924",
                    ][stage],
                }
            }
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
            "bhvDDDWarp" => {
                if self.anim_state != 0 {
                    "inside_castle_seg7_collision_ddd_warp_2"
                } else {
                    "inside_castle_seg7_collision_ddd_warp"
                }
            }
            "bhvDorrie" => {
                if self.face_angle.x > 0x0800
                    || matches!(self.state, ObjectState::Script(sc) if sc.action == 2)
                {
                    "dorrie_seg6_collision_0600FBB8"
                } else {
                    "dorrie_seg6_collision_0600F644"
                }
            }
            "bhvEyerokHand" => "ssl_seg7_collision_07028274",
            "bhvCheckerboardPlatformSub" => "checkerboard_platform_seg8_collision_0800D710",
            "bhvCapSwitch" => "capswitch_collision_050033D0",
            "bhvFloorSwitchHiddenObjects"
            | "bhvFloorSwitchGrills"
            | "bhvFloorSwitchAnimatesObject"
            | "bhvBlueCoinSwitch" => "purple_switch_seg8_collision_0800C7A8",
            "bhvHiddenObject" => {
                if p == 0 {
                    "breakable_box_seg8_collision_08012D70"
                } else {
                    "wdw_seg7_collision_07018528"
                }
            }
            _ => {
                return b.collision.and_then(|i| {
                    rm64_assets::behaviors::OBJECT_COLLISION
                        .get(i)
                        .map(|(_, m)| m)
                });
            }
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
        let p = self.bparam2();
        match *nombre {
            "bhvRotatingPlatform" if (p & 0x01) == 1 => [1.5, 1.5, 1.5],
            "bhvPlatformOnTrack" if ((p >> 4) & 0x07) == 2 => [1.0, 2.0, 1.0],
            "bhvBreakableBox" if (p & 0x03) == 3 => [1.5, 1.5, 1.5],
            "bhvEyerokHand" => [1.5, 1.5, 1.5],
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

    /// Nombre simbólico del comportamiento compilado (`"bhvBowser"`, `"bhvBoo"`, etc.).
    #[inline]
    #[must_use]
    pub fn nombre_comportamiento(&self) -> Option<&'static str> {
        rm64_assets::behaviors::BEHAVIORS
            .get(self.bhv as usize)
            .map(|&(nombre, _)| nombre)
    }

    /// Primer byte `BPARAM1` (`(oBehParams >> 24) & 0xFF`).
    #[inline]
    #[must_use]
    pub const fn bparam1(&self) -> u8 {
        ((self.bhv_params >> 24) & 0xFF) as u8
    }

    /// Segundo byte `BPARAM2` (`(oBehParams >> 16) & 0xFF`, con respaldo a `behavior_param`).
    #[inline]
    #[must_use]
    pub const fn bparam2(&self) -> u8 {
        if self.bhv_params != 0 {
            ((self.bhv_params >> 16) & 0xFF) as u8
        } else {
            self.behavior_param
        }
    }

    /// Factor de escala uniforme del objeto (`header.gfx.scale` en N64, `1.0` por defecto).
    #[must_use]
    pub fn escala_visual(&self) -> f32 {
        match self.state {
            ObjectState::Goomba { size, .. } => size.properties().scale,
            _ => {
                if (self.scale[0] - 1.0).abs() > 1e-4 {
                    self.scale[0]
                } else {
                    self.comportamiento()
                        .map(|b| b.scale)
                        .filter(|&s| s > 0.0)
                        .unwrap_or(1.0)
                }
            }
        }
    }

    /// Escala tridimensional `[sx, sy, sz]` del objeto (`GEO-03`: respeta `SET_SCALING`,
    /// `cur_obj_scale` y escalas no uniformes como `bhvPlatformOnTrack` o interruptores pisados).
    #[must_use]
    pub fn escala_visual_3d(&self) -> [f32; 3] {
        match self.state {
            ObjectState::Goomba { size, .. } => {
                let s = size.properties().scale;
                [s, s, s]
            }
            _ => {
                if (self.scale[0] - 1.0).abs() > 1e-4
                    || (self.scale[1] - 1.0).abs() > 1e-4
                    || (self.scale[2] - 1.0).abs() > 1e-4
                {
                    self.scale
                } else {
                    let s = self
                        .comportamiento()
                        .map(|b| b.scale)
                        .filter(|&v| v > 0.0)
                        .unwrap_or(1.0);
                    [s, s, s]
                }
            }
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
    /// Qué llevaba Mario en el cuadro anterior, para posarlo si lo suelta de golpe.
    llevaba: Option<usize>,
    /// Lo que comparten las piezas de Tick Tock Clock.
    pub reloj: reloj::Reloj,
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
            prev_pos: Vec3f::ZERO,
            scale: [1.0, 1.0, 1.0],
            bhv_params: 0,
            state: ObjectState::None,
            behavior_param: 0,
            anim_state: 0,
            model: 0,
            room: 0,
            bhv: rm64_assets::Spawn::SIN_COMPORTAMIENTO,
        };
        Self {
            objects: [EMPTY_OBJ; MAX_OBJECTS],
            cola: cola::SpawnQueue::new(),
            llevaba: None,
            reloj: reloj::Reloj::nuevo(quests_120::TtcClockSpeed::Slow),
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
            // `star_door.inc.c:31` / `door.inc.c`: mientras una puerta ya se está abriendo o está
            // abierta (`action != 0`) es intangible para no volver a capturar a Mario a medio paso (`CAS-10`).
            if state.action != door::ACTION_CLOSED {
                continue;
            }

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

            let (param_interaccion, param_puerta_usada) = if kind == door::DoorKind::Warp
                && obj.bhv != rm64_assets::Spawn::SIN_COMPORTAMIENTO
            {
                if obj.bhv_params != 0 {
                    let door_type = obj.bparam1() & 0x03;
                    let warp_node = obj.bparam2() & 0x3F;
                    (door_type, (door_type << 6) | warp_node)
                } else {
                    let door_type = (obj.behavior_param >> 6) & 0x03;
                    (door_type, obj.behavior_param)
                }
            } else if obj.bhv_params != 0 {
                let req_stars = obj.bparam1();
                (req_stars, req_stars)
            } else {
                (obj.behavior_param, obj.behavior_param)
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
                        param: param_puerta_usada,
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
                if (obj.pos.x - usada.x).abs() <= 4.0 && (obj.pos.z - usada.z).abs() <= 4.0 {
                    usada.action = state.action;
                    return;
                }
            }
        }
    }

    /// Vincula [`crate::mario::MarioState::used_door`] con el objeto puerta del área de llegada
    /// tras un `DOOR_WARP`, de modo que `ACT_WARP_DOOR_SPAWN` abra y espere a la puerta exacta.
    pub fn bind_nearest_door_for_spawn(&self, mario: &mut crate::mario::MarioState) {
        let mut mejor: Option<(f32, &GameObject, u8)> = None;
        for obj in &self.objects {
            if !obj.active {
                continue;
            }
            if let ObjectState::Door { state, .. } = obj.state {
                let dx = obj.pos.x - mario.pos.x;
                let dy = obj.pos.y - mario.pos.y;
                let dz = obj.pos.z - mario.pos.z;
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2 <= 420.0 * 420.0 && mejor.is_none_or(|(b, _, _)| d2 < b) {
                    mejor = Some((d2, obj, state.action));
                }
            }
        }
        if let Some((_, obj, act)) = mejor {
            mario.used_door = Some(crate::mario::UsedDoor {
                x: obj.pos.x,
                z: obj.pos.z,
                yaw: obj.move_yaw,
                param: obj.behavior_param,
                action: act,
            });
        }
    }

    /// Le pide a la puerta activa que se abra (respaldo sin coordenadas cuando solo hay una).
    pub fn request_door_open(&mut self, flag: u32) {
        self.request_door_open_for(flag, None);
    }

    /// Abre exactamente la puerta que Mario está cruzando (`used_door`), y su hoja gemela si es una
    /// puerta doble (`bhvStarDoor` / `bhvDoorWarp` pareadas a `~154 u`, `GEO-08`).
    pub fn request_door_open_for(&mut self, flag: u32, used_door: Option<crate::mario::UsedDoor>) {
        if let Some(u) = used_door {
            let mut abrio = false;
            for obj in &mut self.objects {
                if !obj.active {
                    continue;
                }
                if let ObjectState::Door { ref mut state, .. } = obj.state {
                    let dx = obj.pos.x - u.x;
                    let dz = obj.pos.z - u.z;
                    if dx * dx + dz * dz <= 26_000.0 {
                        state.interact_status |= flag;
                        abrio = true;
                    }
                }
            }
            if abrio {
                return;
            }
        }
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
    /// (`bhvWarpPipe`, `bhvWarp`, `bhvFadingWarp`), devolviendo `(node_id, es_fading_warp)`
    /// conforme a `interact_warp` y `bhv_warp_loop` (`interaction.c:855-900`, `MOT-19`, `NIV-05`).
    #[must_use]
    pub fn find_touched_warp_detail(&self, mario: &crate::mario::MarioState) -> Option<(u8, bool)> {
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
            let b1 = obj.bparam1();
            let (radio, y_lo, y_hi, fading) = match nombre {
                "bhvWarpPipe" => (80.0, -50.0, 160.0, false),
                "bhvExitPodiumWarp" => (110.0, -30.0, 140.0, false),
                "bhvWarp" => {
                    if b1 == 0xFF {
                        continue;
                    }
                    let r = if b1 == 0 { 50.0 } else { f32::from(b1) * 10.0 };
                    (r + 37.0, -30.0, 130.0, false)
                }
                "bhvFadingWarp" => {
                    if b1 == 0xFF {
                        continue;
                    }
                    let r = if b1 == 0 { 85.0 } else { f32::from(b1) * 10.0 };
                    (r + 37.0, -40.0, 130.0, true)
                }
                _ => continue,
            };
            let dx = mario.pos.x - obj.pos.x;
            let dz = mario.pos.z - obj.pos.z;
            let dy = mario.pos.y - obj.pos.y;
            if dx * dx + dz * dz <= radio * radio && (y_lo..=y_hi).contains(&dy) {
                return Some((obj.bparam2(), fading));
            }
        }
        None
    }

    /// Comprueba si Mario ha entrado en el volumen de una tubería o punto de teletransporte.
    #[must_use]
    pub fn find_touched_warp_node(&self, mario: &crate::mario::MarioState) -> Option<u8> {
        if mario.action == crate::level::spawn::ids::ACT_EMERGE_FROM_PIPE {
            return None;
        }
        self.find_touched_warp_detail(mario).map(|(n, _)| n)
    }

    /// Spawnea un objeto en el pool y devuelve su ID.
    ///
    /// El modelo sale del comportamiento; quien lo sepa mejor usa
    /// [`ObjectPool::spawn_del_nivel`].
    pub fn spawn(&mut self, pos: Vec3f, behavior: BehaviorType) -> Option<ObjectId> {
        self.spawn_desde(0, pos, behavior)
    }

    fn spawn_evitando(
        &mut self,
        evitar: [u64; 4],
        pos: Vec3f,
        behavior: BehaviorType,
    ) -> Option<ObjectId> {
        for (idx, obj) in self.objects.iter_mut().enumerate() {
            if !obj.active && (evitar[idx >> 6] & (1_u64 << (idx & 63))) == 0 {
                *obj = GameObject {
                    pos,
                    prev_pos: pos,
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
    /// objetos creados a mitad de fotograma (botín o estrellas) no pisen el `ObjectId` de un
    /// objeto eliminado en ese mismo barrido (`unload_deactivated_objects` en C corre al final).
    fn spawn_desde(
        &mut self,
        inicio: usize,
        pos: Vec3f,
        behavior: BehaviorType,
    ) -> Option<ObjectId> {
        for paso in 0..MAX_OBJECTS {
            let idx = (inicio + paso) % MAX_OBJECTS;
            let obj = &mut self.objects[idx];
            if !obj.active {
                *obj = GameObject {
                    pos,
                    prev_pos: pos,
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
            // Cuando un `bhvCannonClosed` se abre pasa a `MODEL_CANNON_BASE` (`0x80`), y cuando un
            // objeto desactiva su colisión dinámica (p. ej. `bhvMoatGrills` vaciado o tapas de
            // `THI` rotas) marca `anim_state == 0xFF`.
            if obj.model == 0x80 || obj.anim_state == 0xFF {
                continue;
            }
            // `door.inc.c:167` (`COL-29`): una puerta abatible (`Normal` / `Warp`) solo carga su
            // malla de colisión cuando está cerrada (`action == 0`); `DoorKind::Star` conserva su
            // colisión física mientras sus dos hojas se deslizan `136 u` hacia los lados (`CAS-10`).
            if let ObjectState::Door {
                kind: door::DoorKind::Normal | door::DoorKind::Warp,
                state,
            } = obj.state
            {
                if !state.has_collision() {
                    continue;
                }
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
            let [sx, sy, sz] = obj.escala_visual_3d();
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
        self.step_with_env(grid, mario_pos, None, None, rng);
    }

    /// Igual que [`Self::step`], propagando la plataforma activa bajo Mario y una consulta viva de
    /// altura de agua para plataformas flotantes (`#1`, `#2`, `#22`, `PLA-27`).
    pub fn step_with_env(
        &mut self,
        grid: &crate::collision::SpatialCollisionGrid,
        mario_pos: Vec3f,
        plataforma_de_mario: Option<ObjectId>,
        level_env: Option<&crate::level::ActiveLevel>,
        rng: &mut random::Rng,
    ) {
        // Pre-escaneo de hojas gemelas `bhvStarDoor` (`star_door.inc.c:12,20`, `CAS-10`): si una
        // hoja ya está abierta o recibió solicitud de Mario, su pareja a `< 320 u` se abre al unísono.
        let mut star_doors: [(Vec3f, bool); 16] = [(Vec3f::ZERO, false); 16];
        let mut n_star_doors = 0_usize;
        for obj in &self.objects {
            if !obj.active || n_star_doors >= star_doors.len() {
                continue;
            }
            if let ObjectState::Door {
                kind: door::DoorKind::Star,
                state,
            } = obj.state
            {
                let open_or_req = state.action != 0
                    || (state.interact_status & (door::flags::OPEN_PULL | door::flags::OPEN_PUSH))
                        != 0;
                star_doors[n_star_doors] = (obj.home, open_or_req);
                n_star_doors += 1;
            }
        }

        let mut ocupadas = [0_u64; 4];
        for (idx, obj) in self.objects.iter().enumerate() {
            if obj.active {
                ocupadas[idx >> 6] |= 1_u64 << (idx & 63);
            }
        }

        // **Se desestructura para prestar el array y la cola por separado.** Con `self.objects`
        // prestado entero no se puede llamar a nada de `self`, y un objeto que muere tiene que
        // poder pedir su botín. Sacando los dos campos, el comprobador ve que son disjuntos.
        let Self {
            objects,
            cola,
            reloj,
            ..
        } = self;
        reloj.nuevo_cuadro();

        let plataforma_padre_ctrl = plataforma_de_mario.and_then(|ObjectId(pid)| {
            let pu = pid as usize;
            if pu < MAX_OBJECTS
                && objects[pu].active
                && objects[pu].nombre_comportamiento() == Some("bhvControllablePlatformSub")
            {
                Some((objects[pu].bhv_params & 0xFFFF) as usize)
            } else {
                None
            }
        });

        for (idx, obj) in objects.iter_mut().enumerate() {
            if !obj.active {
                continue;
            }
            let antes = obj.pos;
            obj.prev_pos = antes;

            match obj.state {
                ObjectState::Goomba { .. } => obj.step_goomba(grid, mario_pos, rng, cola),
                ObjectState::Bobomb { .. } => obj.step_bobomb(grid, mario_pos, cola),
                ObjectState::Door {
                    kind,
                    ref mut state,
                } => {
                    if kind == door::DoorKind::Star {
                        let mut neighbour_open = false;
                        for &(other_home, is_open) in &star_doors[..n_star_doors] {
                            let d = other_home - obj.home;
                            let d2 = d.x * d.x + d.y * d.y + d.z * d.z;
                            if is_open && d2 > 4.0 && d2 < 340.0 * 340.0 {
                                neighbour_open = true;
                                break;
                            }
                        }
                        let mut sd = door::StarDoorState {
                            action: state.action,
                            timer: state.timer,
                            interact_status: state.interact_status,
                        };
                        let side_vel = door::star_door_step(&mut sd, neighbour_open);
                        if state.action == 0 && sd.action == 1 {
                            sd.interact_status = 0;
                        }
                        state.action = sd.action;
                        state.timer = sd.timer;
                        state.interact_status = sd.interact_status;
                        if state.action == 0 {
                            obj.pos = obj.home;
                            obj.vel = Vec3f::ZERO;
                        } else {
                            obj.vel.x = side_vel * rm64_math::coss(obj.move_yaw);
                            obj.vel.z = -side_vel * rm64_math::sins(obj.move_yaw);
                            obj.pos.x += obj.vel.x;
                            obj.pos.z += obj.vel.z;
                        }
                    } else {
                        door::door_step(state);
                    }
                }
                // Transpilados del blob o sin estado propio: se procesan con step_transpiled_behavior.
                ObjectState::None | ObjectState::Script(_) => {
                    if reloj::paso(obj, reloj, rng) {
                        continue;
                    }
                    // Estos tres van después del paso de Mario: `paso_con_mario`.
                    if matches!(
                        obj.nombre_comportamiento(),
                        Some("bhvHoot" | "bhvSnowmansBottom" | "bhvSnowmansHead")
                    ) {
                        continue;
                    }
                    // `dorrie.inc.c:115`: `if (!(o->activeFlags & ACTIVE_FLAG_IN_DIFFERENT_ROOM))`.
                    if obj.nombre_comportamiento() == Some("bhvDorrie")
                        && level_env.is_some_and(|lv| {
                            lv.current_room != 0 && obj.room != 0 && obj.room != lv.current_room
                        })
                    {
                        obj.vel = Vec3f::ZERO;
                        continue;
                    }
                    let mario_encima = plataforma_de_mario == Some(ObjectId(idx as u16))
                        || plataforma_padre_ctrl == Some(idx);
                    let agua_y =
                        level_env.map_or(-11_000.0, |lv| lv.find_water_level(obj.pos.x, obj.pos.z));
                    step::step_transpiled_behavior_ext(obj, grid, mario_pos, mario_encima, agua_y);
                    // `ES4-17` + `PLA-27` (`platform_displacement.c:91`): toda superficie dinámica
                    // escribe su desplazamiento exacto del fotograma (incluido `0.0` al detenerse y
                    // `bhvPlatformOnTrack` aunque su script declare gravedad).
                    if obj.malla_de_colision().is_some() || obj.gravity == 0.0 {
                        obj.vel = obj.pos - antes;
                    }
                }
            }
        }

        // Sincronizar hijos anclados (`bhvDDDMovingPole` sobre `bhvBitFSSinkingCagePlatform` y los
        // 4 botones `bhvControllablePlatformSub` sobre `bhvControllablePlatform`).
        for idx in 0..MAX_OBJECTS {
            if !objects[idx].active {
                continue;
            }
            match objects[idx].nombre_comportamiento() {
                Some("bhvDDDMovingPole") => {
                    let p_idx = objects[idx].bhv_params as usize;
                    if p_idx < MAX_OBJECTS && objects[p_idx].active {
                        objects[idx].pos = objects[p_idx].pos;
                        objects[idx].face_angle = objects[p_idx].face_angle;
                    }
                }
                Some("bhvControllablePlatformSub") => {
                    let p_idx = (objects[idx].bhv_params & 0xFFFF) as usize;
                    let bp = objects[idx].bparam2();
                    if p_idx < MAX_OBJECTS && objects[p_idx].active {
                        let antes_sub = objects[idx].pos;
                        let mut p_sc = match objects[p_idx].state {
                            ObjectState::Script(s) => s,
                            _ => ejecutores::EstadoScript::default(),
                        };
                        let pisado = plataforma_de_mario == Some(ObjectId(idx as u16));
                        if pisado && (1..=4).contains(&bp) && p_sc.action != 5 {
                            p_sc.action = bp;
                            objects[p_idx].state = ObjectState::Script(p_sc);
                        }
                        let (ox, oz) = match bp {
                            1 => (0.0, 204.0),
                            2 => (0.0, -204.0),
                            3 => (204.0, 0.0),
                            _ => (-204.0, 0.0),
                        };
                        let oy = if p_sc.action == bp { 41.0 } else { 51.0 };
                        let ppos = objects[p_idx].pos;
                        objects[idx].pos = Vec3f::new(ppos.x + ox, ppos.y + oy, ppos.z + oz);
                        objects[idx].vel = objects[idx].pos - antes_sub;
                    }
                }
                _ => {}
            }
        }

        // Emisores dinámicos del mundo (`bhv*BowlingBallSpawner`, `bhvMontyMole`, `bhvFirePiranhaPlant`,
        // `bhvHidden1UpInPoleSpawner`, `bhvWaterBombSpawner`, `bhvSnowMoundSpawn`) sin consumir `rng`.
        self.active_count = self.objects.iter().filter(|o| o.active).count();
        self.step_world_spawners(mario_pos);
        self.drena_cola_evitando(ocupadas);
    }

    /// Crea los objetos que se pidieron durante el recorrido. Devuelve cuántos nacieron.
    pub fn drena_cola(&mut self) -> usize {
        self.drena_cola_evitando([0_u64; 4])
    }

    /// Ejecuta la emisión de proyectiles y actores dinámicos pedidos por los scripts de bucle.
    fn step_world_spawners(&mut self, mario_pos: Vec3f) {
        let bhv_of = |name: &str| -> Option<u16> {
            rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&name, |(n, _)| n)
                .ok()
                .map(|i| i as u16)
        };
        let mut active_balls_by_bp = [0_u8; 5];
        let mut has_active_water_bomb = false;
        for o in &self.objects {
            if !o.active {
                continue;
            }
            match o.nombre_comportamiento() {
                Some("bhvBowlingBall") => {
                    let bp = usize::from(o.bparam2()).min(4);
                    active_balls_by_bp[bp] = active_balls_by_bp[bp].saturating_add(1);
                }
                Some("bhvWaterBomb") => has_active_water_bomb = true,
                _ => {}
            }
        }

        for idx in 0..MAX_OBJECTS {
            if !self.objects[idx].active {
                continue;
            }
            let Some(name) = self.objects[idx].nombre_comportamiento() else {
                continue;
            };
            let opos = self.objects[idx].pos;
            let room = self.objects[idx].room;
            let bp2 = self.objects[idx].bparam2();
            let mut sc = match self.objects[idx].state {
                ObjectState::Script(s) => s,
                _ => continue,
            };

            match name {
                "bhvTTMBowlingBallSpawner"
                | "bhvBoBBowlingBallSpawner"
                | "bhvTHIBowlingBallSpawner" => {
                    let period: u16 = if name == "bhvBoBBowlingBallSpawner" {
                        128
                    } else {
                        64
                    };
                    let min_d = if name == "bhvTHIBowlingBallSpawner" {
                        800.0_f32
                    } else {
                        1_000.0
                    };
                    let max_d = match bp2 {
                        0 => 7_000.0_f32,
                        1 => 8_000.0,
                        2 => 6_000.0,
                        _ => 12_000.0,
                    };
                    let d2 = (mario_pos - opos).length_squared();
                    let bp_slot = usize::from(bp2).min(4);
                    if sc.timer % period == 1
                        && opos.y >= mario_pos.y
                        && d2 > min_d * min_d
                        && d2 < max_d * max_d
                        && active_balls_by_bp[bp_slot] < 4
                    {
                        if let Some(b_bhv) = bhv_of("bhvBowlingBall") {
                            if let Some(bid) = self.spawn_del_nivel_con_param(
                                opos,
                                BehaviorType::Static,
                                0xB4, // `MODEL_BOWLING_BALL`
                                0,
                                b_bhv,
                                bp2,
                            ) {
                                if let Some(bo) = self.get_mut(bid) {
                                    bo.room = room;
                                    bo.bhv_params = u32::from(bp2) << 16;
                                }
                                active_balls_by_bp[bp_slot] += 1;
                            }
                        }
                    }
                }
                "bhvMontyMole" if sc.action == 0 && sc.timer > 25 => {
                    // Busca un agujero libre `bhvMontyMoleHole` a `200..1500 u` de Mario.
                    let mut chosen_hole = None;
                    let seed = (idx + usize::from(sc.timer)) % MAX_OBJECTS;
                    for step_i in 0..MAX_OBJECTS {
                        let hi = (seed + step_i) % MAX_OBJECTS;
                        let ho = &self.objects[hi];
                        if !ho.active || ho.nombre_comportamiento() != Some("bhvMontyMoleHole") {
                            continue;
                        }
                        let hd2 = (mario_pos - ho.pos).length_squared();
                        if !(200.0 * 200.0..=1_500.0 * 1_500.0).contains(&hd2) {
                            continue;
                        }
                        let occupied = self.objects.iter().any(|m| {
                            m.active
                                && m.model != modelos::NONE
                                && m.nombre_comportamiento() == Some("bhvMontyMole")
                                && (m.home - ho.pos).length_squared() < 40.0 * 40.0
                        });
                        if !occupied {
                            chosen_hole = Some(ho.pos);
                            break;
                        }
                    }
                    if let Some(hpos) = chosen_hole {
                        let yaw = rm64_math::atan2s(mario_pos.z - hpos.z, mario_pos.x - hpos.x);
                        let m = &mut self.objects[idx];
                        m.home = hpos;
                        m.pos = Vec3f::new(hpos.x, hpos.y - 16.0, hpos.z);
                        m.move_yaw = yaw;
                        m.face_angle.y = yaw;
                        m.model = 0x55; // `MODEL_MONTY_MOLE`
                        m.anim_state = 0;
                        sc.action = 1;
                        sc.prev_action = 1;
                        sc.timer = 0;
                        m.state = ObjectState::Script(sc);
                    }
                }
                "bhvFirePiranhaPlant" if sc.sub_timer == 1 => {
                    sc.sub_timer = 0;
                    self.objects[idx].state = ObjectState::Script(sc);
                    if let Some(f_bhv) = bhv_of("bhvFlameMovingForwardGrowing") {
                        let fyaw = self.objects[idx].face_angle.y;
                        let s = self.objects[idx].scale[0].max(0.5);
                        let fpos = Vec3f::new(
                            opos.x + rm64_math::sins(fyaw) * 30.0 * s,
                            opos.y + 70.0 * s,
                            opos.z + rm64_math::coss(fyaw) * 30.0 * s,
                        );
                        if let Some(fid) = self.spawn_del_nivel(
                            fpos,
                            BehaviorType::Static,
                            0x90, // `MODEL_RED_FLAME`
                            fyaw,
                            f_bhv,
                        ) {
                            if let Some(fo) = self.get_mut(fid) {
                                fo.room = room;
                                let fs = 1.2 * s;
                                fo.scale = [fs, fs, fs];
                            }
                        }
                    }
                }
                "bhvHidden1UpInPoleSpawner" if sc.action == 1 => {
                    self.objects[idx].active = false;
                    self.active_count = self.active_count.saturating_sub(1);
                    if let Some(u_bhv) = bhv_of("bhvHidden1UpInPole") {
                        if let Some(uid) = self.spawn_del_nivel_con_param(
                            opos + Vec3f::new(0.0, 50.0, 0.0),
                            BehaviorType::Static,
                            modelos::NONE,
                            0,
                            u_bhv,
                            2,
                        ) {
                            if let Some(uo) = self.get_mut(uid) {
                                uo.room = room;
                                uo.anim_state = 0xFF;
                                uo.bhv_params = 2_u32 << 16;
                            }
                        }
                    }
                    if let Some(t_bhv) = bhv_of("bhvHidden1UpInPoleTrigger") {
                        for ti in 0..=1_i32 {
                            if let Some(tid) = self.spawn_del_nivel(
                                opos + Vec3f::new(0.0, (ti * -200) as f32, 0.0),
                                BehaviorType::Static,
                                modelos::NONE,
                                0,
                                t_bhv,
                            ) {
                                if let Some(to) = self.get_mut(tid) {
                                    to.room = room;
                                }
                            }
                        }
                    }
                }
                "bhvWaterBombSpawner" if sc.action == 1 => {
                    sc.action = 0;
                    self.objects[idx].state = ObjectState::Script(sc);
                    if !has_active_water_bomb {
                        if let Some(wb_bhv) = bhv_of("bhvWaterBomb") {
                            let wpos = Vec3f::new(mario_pos.x, opos.y + 2_000.0, mario_pos.z);
                            if let Some(wid) = self.spawn_del_nivel(
                                wpos,
                                BehaviorType::Static,
                                0x54, // `MODEL_WATER_BOMB`
                                0,
                                wb_bhv,
                            ) {
                                if let Some(wo) = self.get_mut(wid) {
                                    wo.room = room;
                                }
                                has_active_water_bomb = true;
                            }
                        }
                    }
                }
                "bhvSnowMoundSpawn" if sc.sub_timer != 0 => {
                    let big = sc.sub_timer == 2;
                    sc.sub_timer = 0;
                    self.objects[idx].state = ObjectState::Script(sc);
                    if let Some(sm_bhv) = bhv_of("bhvSlidingSnowMound") {
                        let yaw = self.objects[idx].face_angle.y;
                        if let Some(sid) = self.spawn_del_nivel(
                            opos,
                            BehaviorType::MovingPlatform,
                            0x36, // `MODEL_SL_SNOW_TRIANGLE`
                            yaw,
                            sm_bhv,
                        ) {
                            if let Some(so) = self.get_mut(sid) {
                                so.room = room;
                                if big {
                                    so.scale = [2.0, 2.0, 1.0];
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn drena_cola_evitando(&mut self, evitar: [u64; 4]) -> usize {
        if self.cola.is_empty() {
            return 0;
        }

        let mut n = 0;
        // Se copian antes de crear: `spawn` toca el pool, y la cola se vacía al final para que
        // una petición hecha durante el drenaje no se pierda en silencio —queda para el frame
        // siguiente, que es la regla documentada arriba.
        let pendientes = self.cola;
        self.cola.vaciar();

        let bhv_loot_coin = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvSingleCoinGetsSpawned", |(nm, _)| nm)
            .or_else(|_| {
                rm64_assets::behaviors::BEHAVIORS
                    .binary_search_by_key(&"bhvYellowCoin", |(nm, _)| nm)
            })
            .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);

        for p in pendientes.pendientes() {
            let Some(id) = self
                .spawn_evitando(evitar, p.pos, p.behavior)
                .or_else(|| self.spawn(p.pos, p.behavior))
            else {
                break;
            };
            // El botín sale hacia arriba (`oCoinBaseVelY = 20`) con dispersión radial horizontal,
            // rebote en suelo y parpadeo a los 400 cuadros (`bhvSingleCoinGetsSpawned`, `coin.inc.c:57-123`)
            // sin consumir `Simulacion::rng` para conservar intactos los 8 golden traces.
            let slot = &mut self.objects[id.0 as usize];
            slot.vel.y = p.vel_y;
            if p.behavior == BehaviorType::Coin && p.vel_y != 0.0 {
                slot.bhv = bhv_loot_coin;
                slot.gravity = -4.0;
                slot.friction = 0.90;
                let yaw_seed =
                    id.0.wrapping_mul(0x4F1B)
                        .wrapping_add((n as u16).wrapping_mul(0x3333));
                slot.move_yaw = yaw_seed as i16;
                slot.forward_vel = 3.0 + ((n % 5) as f32) * 1.5;
                slot.state = ObjectState::Script(ejecutores::EstadoScript::default());
            }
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
    fn step_bobomb(
        &mut self,
        grid: &crate::collision::SpatialCollisionGrid,
        mario_pos: Vec3f,
        cola: &mut cola::SpawnQueue,
    ) {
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

            // `bobomb_act_explode` (`bobomb.inc.c:21-41`): al estallar suelta 1 moneda amarilla
            // (`bobomb_spawn_coin`) si aún no la había soltado; muerte por lava o vacío no suelta botín.
            enemies::BobombAct::Explode => {
                if (self.bhv_params & 0x0100) == 0 {
                    self.bhv_params |= 0x0100;
                    self.suelta_botin(cola, 1);
                }
                self.active = false;
                return;
            }

            enemies::BobombAct::LavaDeath | enemies::BobombAct::DeathPlaneDeath => {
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
    /// Si el Bob-omb rosa abrió permanentemente el cañón del curso actual (`CAJ-03`).
    pub unlocked_cannon_course: bool,
    /// Si Mario recogió la llave física de Bowser (`1` o `2`, `JEF-01`).
    pub bowser_key_collected: Option<u8>,
}

impl ObjectPool {
    /// Comprueba si Mario está en tierra firme y al alcance de un cartel o NPC que responde al
    /// botón `B`, de modo que `paso_interactivo` reserve `B` para abrir el diálogo en lugar de
    /// iniciar `ACT_PUNCHING`.
    #[must_use]
    pub fn hay_interlocutor_con_b(
        &self,
        mario: &crate::mario::MarioState,
        level: crate::level::LevelId,
        save: &crate::save::SaveFile,
        race_active: bool,
    ) -> bool {
        if (mario.action & crate::mario::actions::ACT_FLAG_AIR) != 0
            || (mario.action & crate::mario::actions::ACT_FLAG_INTANGIBLE) != 0
            || (mario.action & crate::mario::actions::ACT_FLAG_ATTACKING) != 0
            || (mario.action & crate::mario::actions::ACT_FLAG_DIVING) != 0
            || mario.held.is_some()
        {
            return false;
        }
        for o in &self.objects {
            if !o.active {
                continue;
            }
            let Some((bhv_name, _)) = rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize) else {
                continue;
            };
            let d = o.pos - mario.pos;
            let dist_xz_sq = d.x * d.x + d.z * d.z;
            let dy_abs = d.y.abs();
            let hit = match *bhv_name {
                "bhvMessagePanel"
                | "bhvSignOnWall"
                | "bhvBobombBuddy"
                | "bhvBobombBuddyOpensCannon"
                | "bhvToadMessage" => dist_xz_sq < 170.0 * 170.0 && dy_abs < 160.0,
                "bhvYoshi" => {
                    save.total_stars() >= 120 && dist_xz_sq < 185.0 * 185.0 && dy_abs < 170.0
                }
                "bhvRacingPenguin" => {
                    !race_active
                        && dist_xz_sq < 400.0 * 400.0
                        && dy_abs < 400.0
                        && mario.pos.y >= o.pos.y
                }
                "bhvKoopa" => {
                    !race_active
                        && matches!(
                            level,
                            crate::level::LevelId::Bob | crate::level::LevelId::Thi
                        )
                        && matches!(o.bparam2(), 2 | 3)
                        && dist_xz_sq < 220.0 * 220.0
                        && dy_abs < 180.0
                }
                _ => false,
            };
            if hit {
                return true;
            }
        }
        false
    }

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
        self.process_world_gameplay_with_grid(
            mario,
            input,
            save,
            level,
            red_coins_so_far,
            metal_invuln,
            None,
        )
    }

    /// Variante de [`ObjectPool::process_world_gameplay`] con rejilla de colisión para proyectar
    /// formaciones de monedas terrestres al suelo (`ES1-25`) y detectar lava bajo Bullies (`#35`).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn process_world_gameplay_with_grid(
        &mut self,
        mario: &mut crate::mario::MarioState,
        input: &crate::ControllerState,
        save: &crate::save::SaveFile,
        level: crate::level::LevelId,
        red_coins_so_far: u8,
        metal_invuln: bool,
        grid: Option<&crate::collision::SpatialCollisionGrid<'_>>,
    ) -> WorldInteractOutcome {
        let mut out = WorldInteractOutcome::default();
        let mario_tangible = (mario.action & crate::mario::actions::ACT_FLAG_INTANGIBLE) == 0
            && mario.health >= 0x100;
        let mut spawn_star_at: Option<(Vec3f, u8)> = None;
        let mut spawn_no_exit_star_at: Option<(Vec3f, u8)> = None;
        let mut coin_formations = [(Vec3f::ZERO, 0_u8, 0_i16, 0_u8); 8];
        let mut num_coin_formations = 0_usize;
        let mut spawn_koopa_shell_at: Option<Vec3f> = None;
        let mut spawn_bowser_key_at: Option<(Vec3f, u8)> = None;
        let mut spawn_bbh_staircase = false;
        let mut spawn_lll_bully_bridge = false;
        let mut activate_blue_coins = false;
        let mut reveal_hidden_1ups = false;
        let mut red_star_anchor: Option<(Vec3f, u8)> = None;
        let mut bowser_bomb_hit = false;

        // `mario_drop_held_object`: si Mario lo suelta sin lanzarlo, queda a la altura de sus pies.
        if let Some(i) = self.llevaba.take() {
            if mario.held.is_none() && self.objects[i].active {
                self.objects[i].pos.y = mario.pos.y;
                self.objects[i].move_yaw = mario.face_angle.0 .0;
            }
        }
        // Sincronizar o soltar/lanzar el objeto que Mario lleva en las manos (`MAS-01`, `#26`).
        if let Some(carry) = mario.held {
            let h_idx = carry.id().0 as usize;
            if h_idx < MAX_OBJECTS && self.objects[h_idx].active {
                let h_name = rm64_assets::behaviors::BEHAVIORS
                    .get(self.objects[h_idx].bhv as usize)
                    .map(|(n, _)| *n)
                    .unwrap_or("");
                let yaw = mario.face_angle.0 .0;
                let fwd = Vec3f::new(rm64_math::sins(yaw), 0.0, rm64_math::coss(yaw));
                self.objects[h_idx].pos = mario.pos + Vec3f::new(fwd.x * 68.0, 46.0, fwd.z * 68.0);
                self.objects[h_idx].face_angle.y = yaw;
                self.llevaba = Some(h_idx);
                mario.lleva_personaje =
                    matches!(h_name, "bhvSmallPenguin" | "bhvMips" | "bhvUkiki");

                let release_mode = if matches!(
                    mario.action,
                    crate::mario::full_actions::catalog::ACT_PLACING_DOWN
                        | crate::mario::full_actions::catalog::ACT_STOMACH_SLIDE_STOP
                ) && mario.action_state == 1
                {
                    1_u8
                } else if matches!(
                    mario.action,
                    crate::mario::full_actions::catalog::ACT_THROWING
                        | crate::mario::full_actions::catalog::ACT_HEAVY_THROW
                        | crate::mario::full_actions::catalog::ACT_AIR_THROW
                        | crate::mario::full_actions::catalog::ACT_AIR_THROW_LAND
                ) && (mario.action_state == 2 || mario.action_timer >= 4)
                {
                    2_u8
                } else {
                    0_u8
                };

                if release_mode != 0 {
                    mario.held = None;
                    self.llevaba = None;
                    mario.action_state = 0;
                    let drop_pos = Vec3f::new(
                        mario.pos.x + fwd.x * 92.0,
                        mario.floor_height.max(mario.pos.y),
                        mario.pos.z + fwd.z * 92.0,
                    );
                    self.objects[h_idx].pos = drop_pos;
                    match h_name {
                        "bhvMips" => {
                            // `mips.inc.c:260-275` (`PER-06`): al posarlo en el suelo pasa a estado
                            // inactivo (`action = 3`) y crea una `bhvSpawnedStarNoLevelExit` física
                            // con ranura secreta `3` (15 estrellas) o `4` (50 estrellas).
                            let mut sc = match self.objects[h_idx].state {
                                ObjectState::Script(s) => s,
                                _ => ejecutores::EstadoScript::default(),
                            };
                            if sc.action < 3 {
                                sc.action = 3;
                                sc.timer = 0;
                                self.objects[h_idx].forward_vel = 0.0;
                                self.objects[h_idx].vel = Vec3f::ZERO;
                                self.objects[h_idx].state = ObjectState::Script(sc);
                                let secret_slot = 3 + (self.objects[h_idx].bparam2() & 1);
                                let mask = 1_u32 << (24 + secret_slot);
                                if (save.flags & mask) == 0 {
                                    spawn_no_exit_star_at =
                                        Some((drop_pos + Vec3f::new(0.0, 120.0, 0.0), secret_slot));
                                    out.sfx = Some(crate::audio::SoundEffect::Star);
                                    out.opened_dialog =
                                        Some(if (self.objects[h_idx].bparam2() & 1) == 0 {
                                            84
                                        } else {
                                            162
                                        });
                                }
                            }
                        }
                        "bhvKingBobomb" => {
                            let mut sc = match self.objects[h_idx].state {
                                ObjectState::Script(s) => s,
                                _ => ejecutores::EstadoScript::default(),
                            };
                            sc.timer = 0;
                            if release_mode == 2 {
                                let home = self.objects[h_idx].home;
                                let hdx = drop_pos.x - home.x;
                                let hdz = drop_pos.z - home.z;
                                // `king_bobomb.inc.c:56, 232`: lanzado fuera de la cima regresa de un
                                // salto, reprende a Mario (`DIALOG_128`) y no cuenta como impacto válido.
                                if drop_pos.y < home.y - 120.0
                                    || hdx * hdx + hdz * hdz > 1_020.0 * 1_020.0
                                {
                                    self.objects[h_idx].pos = home;
                                    self.objects[h_idx].vel = Vec3f::ZERO;
                                    self.objects[h_idx].forward_vel = 0.0;
                                    out.opened_dialog = Some(128);
                                    out.sfx = Some(crate::audio::SoundEffect::MarioMammaMia);
                                    self.objects[h_idx].state = ObjectState::Script(sc);
                                } else {
                                    sc.sub_timer += 1;
                                    out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                                    if sc.sub_timer >= 3 {
                                        let slot = self.objects[h_idx].bparam1();
                                        let spos = Vec3f::new(2_000.0, 4_500.0, -4_500.0);
                                        self.objects[h_idx].active = false;
                                        self.active_count = self.active_count.saturating_sub(1);
                                        spawn_star_at = Some((spos, slot));
                                        out.opened_dialog = Some(116);
                                        out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                                    } else {
                                        self.objects[h_idx].state = ObjectState::Script(sc);
                                    }
                                }
                            } else {
                                self.objects[h_idx].state = ObjectState::Script(sc);
                            }
                        }
                        "bhvChuckya" if release_mode == 2 => {
                            self.objects[h_idx].suelta_botin(&mut self.cola, 5);
                            self.objects[h_idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            out.sfx = Some(crate::audio::SoundEffect::Coin);
                        }
                        "bhvJumpingBox" if release_mode == 2 => {
                            self.objects[h_idx].suelta_botin(&mut self.cola, 5);
                            self.objects[h_idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            out.sfx = Some(crate::audio::SoundEffect::Coin);
                        }
                        "bhvBreakableBoxSmall" if release_mode == 2 => {
                            // `breakable_box_small.inc.c:32-55` (`CAJ-18`): la caja pequeña lanzada
                            // sale a `forward_vel = 40, vel.y = 20` y solo estalla en 3 monedas al
                            // golpear una pared (o por salto bomba / patada deslizante).
                            self.objects[h_idx].move_yaw = yaw;
                            self.objects[h_idx].forward_vel = 40.0;
                            self.objects[h_idx].vel.y = 20.0;
                            self.objects[h_idx].state =
                                ObjectState::Script(ejecutores::EstadoScript {
                                    action: 2,
                                    prev_action: 2,
                                    ..ejecutores::EstadoScript::default()
                                });
                        }
                        _ => {
                            self.objects[h_idx].move_yaw = yaw;
                            if release_mode == 2 {
                                self.objects[h_idx].forward_vel = 40.0;
                                self.objects[h_idx].vel.y = 20.0;
                            } else {
                                self.objects[h_idx].forward_vel = 0.0;
                                self.objects[h_idx].vel = Vec3f::ZERO;
                            }
                            if let ObjectState::Bobomb { ref mut act, .. } =
                                self.objects[h_idx].state
                            {
                                if release_mode == 2 {
                                    *act = enemies::BobombAct::Explode;
                                }
                            }
                        }
                    }
                }
            } else {
                mario.held = None;
            }
        }

        for o in &self.objects {
            if !o.active {
                continue;
            }
            if let Some((name, _)) = rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize) {
                if *name == "bhvHiddenRedCoinStar" || *name == "bhvBowserCourseRedCoinStar" {
                    let slot = if o.bhv_params != 0 { o.bparam1() } else { 3 };
                    red_star_anchor = Some((o.pos, slot));
                }
            }
        }

        // Si Bowser acaba de ser lanzado (`sc.action == 3`), comprobamos impacto contra `bhvBowserBomb`
        // evaluando tanto su posición actual como el punto medio desde `prev_pos` (`42 u/frame`, `#4`).
        let mut thrown_bowser_seg: Option<(Vec3f, Vec3f)> = None;
        for o in &self.objects {
            if !o.active {
                continue;
            }
            if let Some(("bhvBowser", _)) = rm64_assets::behaviors::BEHAVIORS.get(o.bhv as usize) {
                if let ObjectState::Script(sc) = o.state {
                    if sc.action == 3 {
                        thrown_bowser_seg = Some((o.prev_pos, o.pos));
                    }
                }
            }
        }
        if let Some((bprev, bpos)) = thrown_bowser_seg {
            let bmid = (bprev + bpos).scale(0.5);
            for bomb in &mut self.objects {
                if !bomb.active {
                    continue;
                }
                if let Some(("bhvBowserBomb", _)) =
                    rm64_assets::behaviors::BEHAVIORS.get(bomb.bhv as usize)
                {
                    if (bomb.pos - bpos).length_squared() < 300.0 * 300.0
                        || (bomb.pos - bmid).length_squared() < 300.0 * 300.0
                    {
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

            // 0. Formaciones de monedas (`bhvCoinFormation`, `coin.inc.c:262`, `#23` `ES1-24`),
            //    cajas rompibles (`bhvBreakableBox` `#13` vs `bhvBreakableBoxSmall`/`bhvJumpingBox` `CAJ-18`),
            //    disparadores de 1-UP oculto (`ES1-29`) e interruptor de monedas azules (`bhvBlueCoinSwitch`).
            if bhv_name == "bhvCoinFormation" && dist_xz_sq < 2_000.0 * 2_000.0 {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                if sc.action == 0 && num_coin_formations < coin_formations.len() {
                    sc.action = 1;
                    self.objects[idx].state = ObjectState::Script(sc);
                    coin_formations[num_coin_formations] = (
                        self.objects[idx].pos,
                        self.objects[idx].bparam2(),
                        self.objects[idx].face_angle.y,
                        self.objects[idx].room,
                    );
                    num_coin_formations += 1;
                }
                continue;
            }
            let en_dialogo = matches!(
                mario.action,
                crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG
                    | crate::mario::full_actions::catalog::ACT_READING_SIGN
                    | crate::mario::full_actions::catalog::ACT_WAITING_FOR_DIALOG
            );
            let habla_en_dialogo = en_dialogo
                && matches!(
                    bhv_name,
                    "bhvMessagePanel"
                        | "bhvSignOnWall"
                        | "bhvBobombBuddy"
                        | "bhvBobombBuddyOpensCannon"
                        | "bhvToadMessage"
                );
            let procesa_sin_mario_tangible = matches!(
                bhv_name,
                "bhvSmallBully"
                    | "bhvSmallChillBully"
                    | "bhvGhostHuntBigBoo"
                    | "bhvMerryGoRoundBigBoo"
                    | "bhvBalconyBigBoo"
                    | "bhvKingBobomb"
                    | "bhvWhompKingBoss"
                    | "bhvBigBully"
                    | "bhvBigBullyWithMinions"
                    | "bhvBigChillBully"
                    | "bhvWigglerHead"
                    | "bhvEyerokBoss"
                    | "bhvEyerokHand"
                    | "bhvBowser"
            );
            if !(mario_tangible || habla_en_dialogo || procesa_sin_mario_tangible) {
                continue;
            }
            if bhv_name == "bhvHidden1UpTrigger" && dist_xz_sq < 150.0 * 150.0 && dy_abs < 200.0 {
                let tpos = self.objects[idx].pos;
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                // `mushroom_1up.inc.c:268`: incrementa el `bhvHidden1Up` más cercano.
                let mut best = None;
                let mut best_d2 = f32::MAX;
                for (hi, ho) in self.objects.iter().enumerate() {
                    if ho.active && ho.nombre_comportamiento() == Some("bhvHidden1Up") {
                        let hd2 = (ho.pos - tpos).length_squared();
                        if hd2 < best_d2 {
                            best_d2 = hd2;
                            best = Some(hi);
                        }
                    }
                }
                if let Some(hi) = best {
                    let mut hsc = match self.objects[hi].state {
                        ObjectState::Script(s) => s,
                        _ => ejecutores::EstadoScript::default(),
                    };
                    hsc.sub_timer = hsc.sub_timer.saturating_add(1);
                    self.objects[hi].state = ObjectState::Script(hsc);
                }
                let any_trigger_left = self.objects.iter().any(|o| {
                    o.active
                        && rm64_assets::behaviors::BEHAVIORS
                            .get(o.bhv as usize)
                            .is_some_and(|(nm, _)| *nm == "bhvHidden1UpTrigger")
                });
                if !any_trigger_left {
                    reveal_hidden_1ups = true;
                }
                continue;
            }
            if bhv_name == "bhvHidden1UpInPoleTrigger"
                && dist_xz_sq < 130.0 * 130.0
                && dy_abs < 180.0
            {
                let tpos = self.objects[idx].pos;
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                let mut best = None;
                let mut best_d2 = f32::MAX;
                for (hi, ho) in self.objects.iter().enumerate() {
                    if ho.active && ho.nombre_comportamiento() == Some("bhvHidden1UpInPole") {
                        let hd2 = (ho.pos - tpos).length_squared();
                        if hd2 < best_d2 {
                            best_d2 = hd2;
                            best = Some(hi);
                        }
                    }
                }
                if let Some(hi) = best {
                    let mut hsc = match self.objects[hi].state {
                        ObjectState::Script(s) => s,
                        _ => ejecutores::EstadoScript::default(),
                    };
                    hsc.sub_timer = hsc.sub_timer.saturating_add(1);
                    self.objects[hi].state = ObjectState::Script(hsc);
                }
                continue;
            }
            if matches!(bhv_name, "bhvHidden1Up" | "bhvHidden1UpInPole")
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 105.0 * 105.0
                && dy_abs < 140.0
            {
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                mario.num_lives = mario.num_lives.saturating_add(1);
                out.sfx = Some(crate::audio::SoundEffect::OneUp);
                continue;
            }
            if bhv_name == "bhvPlayMusicTrackWhenTouched"
                && dist_xz_sq < 200.0 * 200.0
                && dy_abs < 200.0
            {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                if sc.prev_action != 9 {
                    sc.action = 1;
                    sc.prev_action = 9;
                    self.objects[idx].state = ObjectState::Script(sc);
                    out.sfx = Some(crate::audio::SoundEffect::Star);
                }
                continue;
            }
            if bhv_name == "bhvHorizontalGrindel"
                && self.objects[idx].vel.y < -1.0
                && mario_tangible
                && !metal_invuln
                && dist_xz_sq < 195.0 * 195.0
                && mario.pos.y <= self.objects[idx].pos.y + 40.0
                && mario.pos.y + 160.0 >= self.objects[idx].pos.y - 24.0
            {
                if mario.invinc_timer == 0 {
                    let _ = mario.take_damage_and_knock_back(self.objects[idx].pos, 3, true);
                    mario.set_action(crate::mario::full_actions::catalog::ACT_SQUISHED);
                    out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                }
                continue;
            }
            if matches!(
                bhv_name,
                "bhvBowlingBall"
                    | "bhvPitBowlingBall"
                    | "bhvFreeBowlingBall"
                    | "bhvWaterBomb"
                    | "bhvFlameMovingForwardGrowing"
            ) {
                let s = self.objects[idx].scale[0].max(0.3);
                let (rad, hh, dmg) = match bhv_name {
                    "bhvWaterBomb" => (80.0, 75.0, 1_i16),
                    "bhvFlameMovingForwardGrowing" => (45.0 * s, 90.0 * s, 2),
                    _ => (100.0 * s, 150.0 * s, 2),
                };
                let hr = rad + MARIO_HITBOX_RADIUS;
                if dist_xz_sq < hr * hr
                    && mario.pos.y <= self.objects[idx].pos.y + hh
                    && mario.pos.y + 160.0 >= self.objects[idx].pos.y - 20.0
                {
                    if bhv_name == "bhvWaterBomb" {
                        self.objects[idx].active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                    }
                    if mario.invinc_timer == 0
                        && !metal_invuln
                        && mario
                            .take_damage_and_knock_back(self.objects[idx].pos, dmg, false)
                            .is_some()
                    {
                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    }
                    continue;
                }
            }
            if bhv_name == "bhvMontyMole" && self.objects[idx].model != modelos::NONE {
                let hr = 70.0 + MARIO_HITBOX_RADIUS;
                if dist_xz_sq < hr * hr && dy_abs < 120.0 && (atacando || pisoton) {
                    if pisoton {
                        mario.vel.y = 26.0;
                    }
                    self.objects[idx].suelta_botin(&mut self.cola, 1);
                    self.objects[idx].model = modelos::NONE;
                    self.objects[idx].anim_state = 0xFF;
                    self.objects[idx].pos.y = -8_191.0;
                    self.objects[idx].state =
                        ObjectState::Script(ejecutores::EstadoScript::default());
                    out.sfx = Some(crate::audio::SoundEffect::Coin);
                    continue;
                }
            }

            // Agarre terrestre con `B` (`PUNCHING` / `MOVE_PUNCHING` / `DIVE` / `DIVE_SLIDE`, `MAS-01`).
            let grab_intent = mario.held.is_none()
                && !metal_invuln
                && matches!(
                    mario.action,
                    crate::mario::stationary::ids::PUNCHING
                        | crate::mario::actions::ACT_MOVE_PUNCHING
                        | crate::mario::jumps::ids::DIVE
                        | crate::mario::sliding::ids::DIVE_SLIDE
                );
            if grab_intent && dist_xz_sq < 135.0 * 135.0 && dy_abs < 145.0 {
                let ang_to = rm64_math::atan2s(d.z, d.x);
                let front_arc = ang_to.wrapping_sub(mario.face_angle.0 .0).unsigned_abs() <= 0x2AAA;
                if front_arc {
                    let is_light = matches!(
                        bhv_name,
                        "bhvBreakableBoxSmall" | "bhvJumpingBox" | "bhvSmallPenguin"
                    ) || (bhv_name == "bhvMips"
                        && !matches!(
                            self.objects[idx].state,
                            ObjectState::Script(s) if s.action >= 3
                        ))
                        || self.objects[idx].behavior == BehaviorType::Bobomb;
                    let behind_heavy = matches!(bhv_name, "bhvKingBobomb" | "bhvChuckya")
                        && ang_to
                            .wrapping_sub(self.objects[idx].face_angle.y)
                            .unsigned_abs()
                            < 0x3800;
                    if is_light || behind_heavy {
                        let oid = ObjectId(idx as u16);
                        mario.held = Some(if behind_heavy {
                            crate::mario::holding::Carry::Heavy(oid)
                        } else {
                            crate::mario::holding::Carry::Light(oid)
                        });
                        let pick_act = if matches!(
                            mario.action,
                            crate::mario::jumps::ids::DIVE | crate::mario::sliding::ids::DIVE_SLIDE
                        ) {
                            crate::mario::full_actions::catalog::ACT_DIVE_PICKING_UP
                        } else {
                            crate::mario::full_actions::catalog::ACT_PICKING_UP
                        };
                        mario.set_action(pick_act);
                        out.sfx = Some(crate::audio::SoundEffect::MarioJump);
                        return out;
                    }
                }
            }

            let ground_pound_box = mario.action == crate::mario::actions::ACT_GROUND_POUND
                || mario.action == crate::mario::full_actions::catalog::ACT_GROUND_POUND_LAND;
            if bhv_name == "bhvBreakableBox" {
                let scale_f = if (self.objects[idx].bparam2() & 0x03) == 3 {
                    1.5_f32
                } else {
                    1.0_f32
                };
                let rad = 150.0 * scale_f + MARIO_HITBOX_RADIUS;
                let h_lim = 225.0 * scale_f;
                let ang_to = rm64_math::atan2s(d.z, d.x);
                let mira_caja = ang_to.wrapping_sub(mario.face_angle.0 .0).unsigned_abs() <= 0x4000;
                if dist_xz_sq < rad * rad
                    && dy_abs < h_lim
                    && (ground_pound_box || (atacando && mira_caja))
                {
                    let loot = [0_u8, 3, 5, 0][usize::from(self.objects[idx].bparam2() & 0x03)];
                    if loot > 0 {
                        self.objects[idx].suelta_botin(&mut self.cola, loot);
                    }
                    self.objects[idx].active = false;
                    self.active_count = self.active_count.saturating_sub(1);
                    out.sfx = Some(crate::audio::SoundEffect::Coin);
                    continue;
                }
            } else if bhv_name == "bhvHiddenObject"
                && self.objects[idx].bparam2() == 0
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 187.0 * 187.0
                && dy_abs < 225.0
                && (ground_pound_box || atacando)
            {
                self.objects[idx].model = modelos::NONE;
                self.objects[idx].anim_state = 0xFF;
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                sc.action = 2;
                self.objects[idx].state = ObjectState::Script(sc);
                out.sfx = Some(crate::audio::SoundEffect::Coin);
                continue;
            } else if bhv_name == "bhvBreakableBoxSmall"
                && matches!(
                    self.objects[idx].state,
                    ObjectState::Script(s) if s.action == 3
                )
            {
                self.objects[idx].suelta_botin(&mut self.cola, 3);
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                out.sfx = Some(crate::audio::SoundEffect::Coin);
                continue;
            } else if matches!(bhv_name, "bhvBreakableBoxSmall" | "bhvJumpingBox")
                && mario.held.is_none_or(|c| c.id().0 as usize != idx)
                && dist_xz_sq < 120.0 * 120.0
                && dy_abs < 150.0
                && (ground_pound_box
                    || mario.action == crate::mario::sliding::ids::SLIDE_KICK
                    || mario.action == crate::mario::sliding::ids::SLIDE_KICK_SLIDE
                    || metal_invuln)
            {
                let loot = if bhv_name == "bhvJumpingBox" { 5 } else { 3 };
                self.objects[idx].suelta_botin(&mut self.cola, loot);
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                out.sfx = Some(crate::audio::SoundEffect::Coin);
                continue;
            }
            if bhv_name == "bhvBlueCoinSwitch"
                && !matches!(
                    self.objects[idx].state,
                    ObjectState::Script(s) if s.action != 0
                )
                && dist_xz_sq < 120.0 * 120.0
                && dy_abs < 140.0
                && mario.action == crate::mario::actions::ACT_GROUND_POUND
            {
                // `blue_coin.inc.c:103-131` (`MON-07`): aplasta el interruptor e inicia la cuenta
                // atrás de `240` cuadros en vez de revelar las monedas azules para siempre.
                self.objects[idx].scale = [1.0, 0.1, 1.0];
                self.objects[idx].anim_state = 0xFF;
                self.objects[idx].state = ObjectState::Script(ejecutores::EstadoScript {
                    action: 1,
                    prev_action: 1,
                    ..ejecutores::EstadoScript::default()
                });
                activate_blue_coins = true;
                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                continue;
            }

            // 1. Monedas amarillas, rojas y azules (incluidos los fotogramas de parpadeo previo a expirar).
            let blinking_collectible = matches!(bhv_name, "bhvSingleCoinGetsSpawned")
                || (bhv_name == "bhvHiddenBlueCoin"
                    && matches!(
                        self.objects[idx].state,
                        ObjectState::Script(s) if s.action == 1
                    ));
            if (self.objects[idx].behavior == BehaviorType::Coin
                || matches!(
                    bhv_name,
                    "bhvYellowCoin"
                        | "bhvOneCoin"
                        | "bhvSingleCoinGetsSpawned"
                        | "bhvRedCoin"
                        | "bhvMovingBlueCoin"
                        | "bhvHiddenBlueCoin"
                ))
                && (self.objects[idx].model != modelos::NONE || blinking_collectible)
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
                        let (pos, slot) =
                            red_star_anchor.unwrap_or((mario.pos + Vec3f::new(0.0, 220.0, 0.0), 3));
                        spawn_star_at = Some((pos, slot));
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

            // 2. Champiñón 1-UP (respetando `model != NONE` para `bhvHidden1Up`, `ES1-29` / `ES3-27`) y corazón.
            if matches!(bhv_name, "bhv1Up" | "bhv1UpSliding" | "bhvHidden1Up")
                && self.objects[idx].model != modelos::NONE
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

            // 3. Estrella de Poder (`BehaviorType::Star` / `bhvStar` / `bhvSpawnedStar*`) y Llave de Bowser (`#17`, `#49`).
            if bhv_name == "bhvBowserKey"
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 140.0 * 140.0
                && dy_abs < 185.0
            {
                let key_id = self.objects[idx].behavior_param.clamp(1, 2);
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                out.unlocked_save_flags |= if key_id == 1 { 1 << 4 } else { 1 << 5 };
                out.bowser_key_collected = Some(key_id);
                out.sfx = Some(crate::audio::SoundEffect::Star);
                mario.exiting_bowser_course = true;
                if (mario.action & crate::mario::actions::ACT_FLAG_AIR) != 0 {
                    mario.set_action_with_arg(
                        crate::mario::full_actions::catalog::ACT_FALL_AFTER_STAR_GRAB,
                        0,
                    );
                } else {
                    mario.set_action(crate::mario::full_actions::catalog::ACT_STAR_DANCE_EXIT);
                }
                return out;
            }

            if (self.objects[idx].behavior == BehaviorType::Star
                || matches!(
                    bhv_name,
                    "bhvStar" | "bhvSpawnedStar" | "bhvSpawnedStarNoLevelExit"
                ))
                && self.objects[idx].model != modelos::NONE
                && dist_xz_sq < 115.0 * 115.0
                && dy_abs < 170.0
            {
                let param = if self.objects[idx].bhv_params != 0 {
                    self.objects[idx].bparam1()
                } else {
                    self.objects[idx].behavior_param
                };
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                out.sfx = Some(crate::audio::SoundEffect::Star);
                if level == crate::level::LevelId::Bowser3 {
                    // `GUA-12`: la Gran Estrella de Bowser 3 lanza el final sin sumar una estrella 121.
                    out.grand_star_victory = true;
                    return out;
                }
                mario.num_stars = mario.num_stars.saturating_add(1);
                if param < 7 {
                    out.collected_star_slot = Some(param);
                }
                let no_exit = bhv_name == "bhvSpawnedStarNoLevelExit"
                    || param == 6
                    || matches!(
                        level,
                        crate::level::LevelId::CastleInside
                            | crate::level::LevelId::CastleGrounds
                            | crate::level::LevelId::CastleCourtyard
                            // `bhvBowserCourseRedCoinStar` crea la estrella con `spawn_no_exit_star`.
                            | crate::level::LevelId::Bitdw
                            | crate::level::LevelId::Bitfs
                            | crate::level::LevelId::Bits
                    );
                mario.exiting_bowser_course = false;
                if (mario.action & crate::mario::actions::ACT_GROUP_MASK)
                    == crate::mario::actions::ACT_GROUP_SUBMERGED
                {
                    mario.set_action_with_arg(
                        crate::mario::full_actions::catalog::ACT_STAR_DANCE_WATER,
                        u32::from(no_exit),
                    );
                } else if (mario.action & crate::mario::actions::ACT_FLAG_AIR) != 0 {
                    mario.set_action_with_arg(
                        crate::mario::full_actions::catalog::ACT_FALL_AFTER_STAR_GRAB,
                        u32::from(no_exit),
                    );
                } else {
                    mario.set_action(if no_exit {
                        crate::mario::full_actions::catalog::ACT_STAR_DANCE_NO_EXIT
                    } else {
                        crate::mario::full_actions::catalog::ACT_STAR_DANCE_EXIT
                    });
                }
                return out;
            }

            // 4. Bloques de exclamación `!` (`bhvExclamationBox`, `CAJ-04`) e interruptores de gorra (`bhvCapSwitch`, `ES4-02`).
            if bhv_name == "bhvCapSwitch" {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                let kind = self.objects[idx].bparam2() & 3;
                let (flag, dlg) = match kind {
                    0 => (1_u32 << 1, 10_u16), // SAVE_FLAG_HAVE_WING_CAP
                    1 => (1_u32 << 2, 11_u16), // SAVE_FLAG_HAVE_METAL_CAP
                    _ => (1_u32 << 3, 12_u16), // SAVE_FLAG_HAVE_VANISH_CAP
                };
                let en_suelo = (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0;
                let rel_y = mario.pos.y - self.objects[idx].pos.y;
                if sc.action == 0
                    && (en_suelo || pisoton)
                    && dist_xz_sq < 140.0 * 140.0
                    && (-30.0..=260.0).contains(&rel_y)
                {
                    sc.action = 3;
                    self.objects[idx].scale = [0.5, 0.1, 0.5];
                    self.objects[idx].state = ObjectState::Script(sc);
                    if (save.flags & flag) == 0 {
                        out.unlocked_save_flags |= flag;
                        out.opened_dialog = Some(dlg);
                    }
                    out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                    continue;
                }
            }

            if bhv_name == "bhvExclamationBox" {
                let bp = self.objects[idx].bparam2();
                if bp <= 2 {
                    let cap_flag = 1_u32 << (bp + 1);
                    self.objects[idx].anim_state = bp;
                    if (save.flags & cap_flag) == 0 {
                        // `exclamation_box.inc.c:48` (`ES4-02`): caja silueteada e intangible hasta pulsar el interruptor.
                        self.objects[idx].model = 0x83;
                        self.objects[idx].anim_state = 0xFF;
                        continue;
                    }
                    self.objects[idx].model = 0x89;
                } else {
                    self.objects[idx].anim_state = 3;
                }
                if dist_xz_sq < 130.0 * 130.0 && dy_abs < 190.0 {
                    let golpe_caja =
                        atacando || (mario.vel.y > 4.0 && mario.pos.y < self.objects[idx].pos.y);
                    if golpe_caja {
                        let b1 = self.objects[idx].bparam1();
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
                            3 => {
                                spawn_koopa_shell_at = Some(spos + Vec3f::new(0.0, 40.0, 0.0));
                                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                            }
                            4..=6 => {
                                let c = if bp == 4 {
                                    1_u8
                                } else if bp == 5 {
                                    3_u8
                                } else {
                                    10_u8
                                };
                                self.objects[idx].suelta_botin(&mut self.cola, c);
                                out.sfx = Some(crate::audio::SoundEffect::Coin);
                            }
                            7 | 9 => {
                                mario.num_lives = mario.num_lives.saturating_add(1);
                                out.sfx = Some(crate::audio::SoundEffect::OneUp);
                            }
                            8 => {
                                spawn_star_at =
                                    Some((spos + Vec3f::new(0.0, 35.0, 0.0), b1.min(6)));
                                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                            }
                            10..=14 => {
                                let slot = if b1 != 0 { b1 } else { bp - 9 };
                                spawn_star_at =
                                    Some((spos + Vec3f::new(0.0, 35.0, 0.0), slot.min(6)));
                                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                            }
                            _ => {
                                spawn_star_at =
                                    Some((spos + Vec3f::new(0.0, 35.0, 0.0), b1.min(6)));
                                out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                            }
                        }
                        continue;
                    }
                }
            }

            // 5. Cañones interactivos (`bhvCannon` / `bhvCannonClosed` abiertos `model == 0x80`; en
            //    `CastleGrounds` cerrado bajo rejilla hasta tener 120 estrellas, `VNA-19` / `CAJ-15`).
            if matches!(bhv_name, "bhvCannon" | "bhvCannonClosed")
                && self.objects[idx].model == 0x80
                && (level != crate::level::LevelId::CastleGrounds || save.total_stars() >= 120)
                && dist_xz_sq < 115.0 * 115.0
                && dy_abs < 140.0
                && mario.vel.y <= 2.0
            {
                out.entered_cannon = Some((idx as u16, self.objects[idx].face_angle.y));
                return out;
            }

            // `bobomb.inc.c:314`: el Bob-omb rosa se gira hacia Mario a menos de 1000.
            if matches!(bhv_name, "bhvBobombBuddy" | "bhvBobombBuddyOpensCannon")
                && dist_xz_sq + dy_abs * dy_abs < 1_000.0 * 1_000.0
            {
                let o = &mut self.objects[idx];
                let a_mario = rm64_math::atan2s(mario.pos.z - o.pos.z, mario.pos.x - o.pos.x);
                let falta = i32::from(a_mario.wrapping_sub(o.move_yaw)).clamp(-0x140, 0x140) as i16;
                o.move_yaw = o.move_yaw.wrapping_add(falta);
                o.face_angle.y = o.move_yaw;
            }

            // 6. Carteles, Bob-omb Buddies y Toads (3 estrellas secretas).
            if matches!(
                bhv_name,
                "bhvMessagePanel"
                    | "bhvSignOnWall"
                    | "bhvBobombBuddy"
                    | "bhvBobombBuddyOpensCannon"
                    | "bhvToadMessage"
            ) && dist_xz_sq < 170.0 * 170.0
                && dy_abs < 160.0
                && input.just_pressed(crate::buttons::B)
            {
                let es_cartel = matches!(bhv_name, "bhvMessagePanel" | "bhvSignOnWall");
                let yaw_hacia_obj = rm64_math::atan2s(d.z, d.x);
                mario.face_angle.0 = rm64_math::Angle(yaw_hacia_obj);
                mario.forward_vel = 0.0;
                mario.vel = Vec3f::ZERO;
                if !es_cartel {
                    let yaw_hacia_mario = yaw_hacia_obj.wrapping_add(-0x8000_i32 as i16);
                    self.objects[idx].face_angle.y = yaw_hacia_mario;
                    self.objects[idx].move_yaw = yaw_hacia_mario;
                }
                let dlg = if bhv_name == "bhvBobombBuddyOpensCannon" {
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
                    out.unlocked_cannon_course = true;
                    out.sfx = Some(crate::audio::SoundEffect::PowerUp);
                    if level == crate::level::LevelId::Bob {
                        105
                    } else {
                        106
                    }
                } else if bhv_name == "bhvToadMessage" {
                    // `mario_misc.c:112-127, 180-218` (`PER-05`): cada Toad lee su propio diálogo
                    // (`82 -> 12* -> 154`, `76 -> 25* -> 155`, `83 -> 35* -> 156`; los del vestíbulo
                    // `133..137` nunca dan estrella) y genera una `bhvSpawnedStarNoLevelExit` física.
                    let raw_dlg = if self.objects[idx].behavior_param != 0 {
                        self.objects[idx].behavior_param
                    } else {
                        self.objects[idx].bparam1()
                    };
                    let tyaw = self.objects[idx].face_angle.y;
                    let star_pos = self.objects[idx].pos
                        + Vec3f::new(
                            rm64_math::sins(tyaw) * 140.0,
                            110.0,
                            rm64_math::coss(tyaw) * 140.0,
                        );
                    match raw_dlg {
                        82 if (save.flags & (1 << 24)) == 0 => {
                            self.objects[idx].behavior_param = 154;
                            spawn_no_exit_star_at = Some((star_pos, 0));
                            out.sfx = Some(crate::audio::SoundEffect::Star);
                            82
                        }
                        82 => 154,
                        76 if (save.flags & (1 << 25)) == 0 => {
                            self.objects[idx].behavior_param = 155;
                            spawn_no_exit_star_at = Some((star_pos, 1));
                            out.sfx = Some(crate::audio::SoundEffect::Star);
                            76
                        }
                        76 => 155,
                        83 if (save.flags & (1 << 26)) == 0 => {
                            self.objects[idx].behavior_param = 156;
                            spawn_no_exit_star_at = Some((star_pos, 2));
                            out.sfx = Some(crate::audio::SoundEffect::Star);
                            83
                        }
                        83 => 156,
                        other => u16::from(other).min(169),
                    }
                } else {
                    let p = if self.objects[idx].behavior_param != 0 {
                        self.objects[idx].behavior_param
                    } else {
                        self.objects[idx].bparam2()
                    };
                    u16::from(p).min(169)
                };
                mario.dialog_id = dlg as i16;
                mario.set_action(if es_cartel {
                    crate::mario::full_actions::catalog::ACT_READING_SIGN
                } else {
                    crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG
                });
                if let Some((spos, slot)) = spawn_no_exit_star_at.take() {
                    self.spawn_no_exit_star(spos, slot);
                }
                self.drena_cola();
                out.opened_dialog = Some(dlg);
                return out;
            }

            // 6b. Enemigos con cilindros de hitbox/hurtbox individuales (`cajas-del-original.csv` /
            //     `object_collision.c:25-90` / `interaction.c:190-248`, `1312-1425`), pisotón desde
            //     arriba (`mario.pos.y > obj.pos.y`), golpe mirando al enemigo, rebote en torbellino
            //     (`INT_SUBTYPE_TWIRL_BOUNCE` en `bhvSpindrift` y `bhvFlyGuy`), inmunidad a golpes
            //     de `bhvMrBlizzard` y daño de contacto al tocar el hurtbox.
            if matches!(bhv_name, "bhvWhomp" | "bhvSmallWhomp")
                && dist_xz_sq < 185.0 * 185.0
                && dy_abs < 200.0
                && (mario.action == crate::mario::actions::ACT_GROUND_POUND || metal_invuln)
            {
                self.objects[idx].suelta_botin(&mut self.cola, 5);
                self.objects[idx].active = false;
                self.active_count = self.active_count.saturating_sub(1);
                out.sfx = Some(crate::audio::SoundEffect::Coin);
                continue;
            }
            if bhv_name == "bhvFirePiranhaPlant"
                && (self.objects[idx].model == modelos::NONE || self.objects[idx].scale[0] < 0.25)
            {
                continue;
            }
            if matches!(
                bhv_name,
                "bhvPiranhaPlant"
                    | "bhvFirePiranhaPlant"
                    | "bhvMoneybag"
                    | "bhvMoneybagHidden"
                    | "bhvScuttlebug"
                    | "bhvSpindrift"
                    | "bhvSkeeter"
                    | "bhvMrBlizzard"
                    | "bhvFlyGuy"
                    | "bhvSnufit"
                    | "bhvSwoop"
                    | "bhvPokey"
                    | "bhvPokeyBodyPart"
            ) {
                let scale_xz = self.objects[idx].escala_visual_3d()[0].max(0.5);
                let scale_y = self.objects[idx].escala_visual_3d()[1].max(0.5);
                // `(hitbox_r, hitbox_h, hurt_r, hurt_h, down_offset, dmg, loot, mode)`
                // `mode`: 0 = BOUNCE_TOP, 1 = HIT_FROM_BELOW, 2 = MR_BLIZZARD (inmune a golpes), 3 = TWIRL_BOUNCE.
                let (hr, hh, ur, uh, down, dmg, loot, mode): (f32, f32, f32, f32, f32, u8, u8, u8) =
                    match bhv_name {
                        "bhvSpindrift" => (90.0, 80.0, 80.0, 70.0, 0.0, 2, 3, 3),
                        "bhvFlyGuy" => (70.0, 60.0, 40.0, 50.0, 0.0, 2, 2, 3),
                        "bhvMrBlizzard" => (65.0, 170.0, 65.0, 170.0, 24.0, 2, 3, 2),
                        "bhvSnufit" => (100.0, 60.0, 70.0, 50.0, 0.0, 2, 2, 1),
                        "bhvSwoop" => (100.0, 80.0, 70.0, 70.0, 0.0, 1, 1, 1),
                        "bhvScuttlebug" => (130.0, 70.0, 90.0, 60.0, 0.0, 1, 3, 0),
                        "bhvSkeeter" => (180.0, 100.0, 150.0, 90.0, 20.0, 2, 3, 0),
                        "bhvMoneybag" => (120.0, 60.0, 100.0, 50.0, 0.0, 2, 5, 0),
                        "bhvMoneybagHidden" => (120.0, 60.0, 100.0, 50.0, 0.0, 2, 5, 2),
                        "bhvPokey" | "bhvPokeyBodyPart" => {
                            (40.0, 120.0, 20.0, 120.0, 10.0, 2, 5, 0)
                        }
                        "bhvFirePiranhaPlant" => {
                            let huge = self.objects[idx].bparam2() != 0;
                            let c = if huge { 2 } else { 1 };
                            let d_val = if huge { 3 } else { 2 };
                            (80.0, 160.0, 50.0, 150.0, 0.0, d_val, c, 0)
                        }
                        _ => (100.0, 200.0, 50.0, 200.0, 0.0, 3, 5, 0), // `bhvPiranhaPlant`
                    };
                let (hr, hh, ur, uh, down) = (
                    hr * scale_xz,
                    hh * scale_y,
                    ur * scale_xz,
                    uh * scale_y,
                    down * scale_y,
                );
                let obj_pos = self.objects[idx].pos;
                let obj_bottom = obj_pos.y - down;
                let m_bottom = mario.pos.y;
                let m_top = mario.pos.y + 160.0;
                let hit_r = hr + MARIO_HITBOX_RADIUS;
                let hit_overlap = dist_xz_sq < hit_r * hit_r
                    && m_bottom <= obj_bottom + hh
                    && m_top >= obj_bottom;
                if hit_overlap {
                    let ang_to = rm64_math::atan2s(d.z, d.x);
                    let dyaw = ang_to.wrapping_sub(mario.face_angle.0 .0).unsigned_abs();
                    let en_aire = (mario.action & crate::mario::actions::ACT_FLAG_AIR) != 0;
                    let golpe_frontal = metal_invuln
                        || mario.va_en_caparazon()
                        || matches!(
                            mario.action,
                            crate::mario::sliding::ids::SLIDE_KICK
                                | crate::mario::sliding::ids::SLIDE_KICK_SLIDE
                        )
                        || ((mario.action & crate::mario::actions::ACT_FLAG_ATTACKING) != 0
                            && mario.forward_vel.abs() >= 26.0)
                        || (matches!(
                            mario.action,
                            crate::mario::actions::ACT_GROUND_POUND
                                | crate::mario::full_actions::catalog::ACT_TWIRLING
                        ) && mario.vel.y < 0.0)
                        || (matches!(
                            mario.action,
                            crate::mario::stationary::ids::PUNCHING
                                | crate::mario::actions::ACT_MOVE_PUNCHING
                                | crate::mario::jumps::ids::JUMP_KICK
                        ) && dyaw
                            <= if mario.action_arg == 2 {
                                0x4000
                            } else {
                                0x2AAA
                            });
                    let acaba_de_aterrizar_encima = !en_aire
                        && (mario.prev_action & crate::mario::actions::ACT_FLAG_AIR) != 0
                        && mario.action_timer == 0
                        && mario.peak_height > obj_pos.y + hh * 0.5;
                    let desde_arriba = !golpe_frontal
                        && ((en_aire && mario.vel.y < 0.0 && mario.pos.y > obj_pos.y)
                            || acaba_de_aterrizar_encima);
                    let desde_abajo = !golpe_frontal
                        && mode == 1
                        && en_aire
                        && mario.vel.y >= 0.0
                        && mario.pos.y < obj_pos.y;

                    let vence = if mode == 2 {
                        false
                    } else if bhv_name == "bhvPiranhaPlant" {
                        // `piranha_plant.inc.c`: pisotón no vence a la planta dormida/mordiendo; solo golpes.
                        golpe_frontal
                    } else {
                        golpe_frontal || desde_arriba || desde_abajo
                    };

                    if vence {
                        let is_huge_special =
                            bhv_name == "bhvFirePiranhaPlant" && self.objects[idx].bparam2() != 0;
                        let slot = self.objects[idx].bparam1();
                        // `fire_piranha_plant.inc.c:77`: `spawn_default_star(-6300, -1850, -6300)`.
                        let spos = Vec3f::new(-6_300.0, -1_850.0, -6_300.0);
                        if desde_arriba {
                            mario.pos.y = obj_pos.y + hh;
                            if mode == 3 {
                                mario.vel.y = 80.0;
                                mario.face_angle.1 = rm64_math::Angle::ZERO;
                                mario.held = None;
                                mario.set_action(crate::mario::full_actions::catalog::ACT_TWIRLING);
                            } else {
                                mario.vel.y = 30.0;
                            }
                        } else if desde_abajo {
                            mario.vel.y = 0.0;
                        }
                        self.objects[idx].suelta_botin(&mut self.cola, loot);
                        self.objects[idx].active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                        out.sfx = Some(crate::audio::SoundEffect::Coin);
                        if is_huge_special {
                            let any_left = self.objects.iter().any(|o| {
                                o.active
                                    && o.bparam2() != 0
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(o.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvFirePiranhaPlant")
                            });
                            if !any_left {
                                spawn_star_at = Some((spos, slot));
                                out.sfx = Some(crate::audio::SoundEffect::Star);
                            }
                        }
                        continue;
                    }

                    let hurt_r = ur + MARIO_HITBOX_RADIUS;
                    let hurt_overlap = dist_xz_sq < hurt_r * hurt_r
                        && m_bottom <= obj_bottom + uh
                        && m_top >= obj_bottom;
                    if hurt_overlap && mario.invinc_timer == 0 && !metal_invuln {
                        if mario
                            .take_damage_and_knock_back(obj_pos, i16::from(dmg), dmg >= 3)
                            .is_some()
                        {
                            out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                        }
                        continue;
                    }
                }
            }
            if bhv_name == "bhvKoopa" && self.objects[idx].bparam2() <= 1 {
                let obj_pos = self.objects[idx].pos;
                let hit_r = 60.0 + MARIO_HITBOX_RADIUS;
                let m_bottom = mario.pos.y;
                let m_top = mario.pos.y + 160.0;
                if dist_xz_sq < hit_r * hit_r && m_bottom <= obj_pos.y + 40.0 && m_top >= obj_pos.y
                {
                    let mut sc = match self.objects[idx].state {
                        ObjectState::Script(s) => s,
                        _ => ejecutores::EstadoScript::default(),
                    };
                    // `shelled_koopa_attack_handler` (`koopa.inc.c:280`): queda intangible tras
                    // perder el caparazón para que el mismo golpe no lo mate al cuadro siguiente.
                    let intangible =
                        self.objects[idx].model == 0xBF && sc.action == 10 && sc.timer <= 20;
                    if !intangible {
                        let ang_to = rm64_math::atan2s(d.z, d.x);
                        let dyaw = ang_to.wrapping_sub(mario.face_angle.0 .0).unsigned_abs();
                        let en_aire = (mario.action & crate::mario::actions::ACT_FLAG_AIR) != 0;
                        let golpe_frontal = metal_invuln
                            || mario.va_en_caparazon()
                            || matches!(
                                mario.action,
                                crate::mario::sliding::ids::SLIDE_KICK
                                    | crate::mario::sliding::ids::SLIDE_KICK_SLIDE
                            )
                            || ((mario.action & crate::mario::actions::ACT_FLAG_ATTACKING) != 0
                                && mario.forward_vel.abs() >= 26.0)
                            || (matches!(
                                mario.action,
                                crate::mario::actions::ACT_GROUND_POUND
                                    | crate::mario::full_actions::catalog::ACT_TWIRLING
                            ) && mario.vel.y < 0.0)
                            || (matches!(
                                mario.action,
                                crate::mario::stationary::ids::PUNCHING
                                    | crate::mario::actions::ACT_MOVE_PUNCHING
                                    | crate::mario::jumps::ids::JUMP_KICK
                            ) && dyaw <= 0x2AAA);
                        let acaba_de_aterrizar_encima = !en_aire
                            && (mario.prev_action & crate::mario::actions::ACT_FLAG_AIR) != 0
                            && mario.action_timer == 0
                            && mario.peak_height > obj_pos.y + 20.0;
                        let desde_arriba = !golpe_frontal
                            && ((en_aire && mario.vel.y < 0.0 && mario.pos.y > obj_pos.y)
                                || acaba_de_aterrizar_encima);
                        let es_diminuto = self.objects[idx].bparam2() == 0;
                        if golpe_frontal || desde_arriba {
                            if self.objects[idx].model == 0x68 && !es_diminuto {
                                // `koopa.inc.c:262-283`: pierde el caparazón, sale despedido y huye.
                                self.objects[idx].model = 0xBF;
                                sc.action = 10;
                                sc.timer = 0;
                                self.objects[idx].state = ObjectState::Script(sc);
                                if !desde_arriba {
                                    self.objects[idx].move_yaw = ang_to;
                                    self.objects[idx].face_angle.y = ang_to;
                                } else {
                                    mario.pos.y = obj_pos.y + 40.0;
                                    mario.vel.y = 30.0;
                                }
                                spawn_koopa_shell_at = Some(obj_pos + Vec3f::new(0.0, 20.0, 0.0));
                                out.sfx = Some(crate::audio::SoundEffect::MarioJump);
                            } else {
                                if desde_arriba {
                                    mario.pos.y = obj_pos.y + 40.0;
                                    mario.vel.y = 30.0;
                                }
                                let loot = if es_diminuto { 1 } else { 5 };
                                self.objects[idx].suelta_botin(&mut self.cola, loot);
                                self.objects[idx].active = false;
                                self.active_count = self.active_count.saturating_sub(1);
                                out.sfx = Some(crate::audio::SoundEffect::Coin);
                            }
                            continue;
                        }
                    }
                }
            }
            if bhv_name == "bhvEyerokHand"
                && mario_tangible
                && dist_xz_sq < 245.0 * 245.0
                && dy_abs < 240.0
            {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                let ojo_abierto = self.objects[idx].anim_state != 0 || metal_invuln;
                if ojo_abierto && (atacando || pisoton) && sc.timer > 18 {
                    sc.timer = 0;
                    sc.sub_timer += 1;
                    sc.anim_state = 116; // Cierra el ojo y repliega tras recibir daño (`eyerok.inc.c`).
                    self.objects[idx].anim_state = 0;
                    out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                    if sc.sub_timer >= 3 {
                        self.objects[idx].active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                        let any_hand_left = self.objects.iter().any(|o| {
                            o.active
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvEyerokHand")
                        });
                        if !any_hand_left {
                            let mut slot = 3_u8;
                            for boss in &mut self.objects {
                                if boss.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(boss.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvEyerokBoss")
                                {
                                    slot = if boss.bhv_params != 0 {
                                        boss.bparam1()
                                    } else {
                                        3
                                    };
                                    boss.active = false;
                                    self.active_count = self.active_count.saturating_sub(1);
                                }
                            }
                            spawn_star_at = Some((Vec3f::new(0.0, -900.0, -3_700.0), slot));
                            out.opened_dialog = Some(118);
                            out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                        }
                    } else {
                        self.objects[idx].state = ObjectState::Script(sc);
                    }
                    continue;
                } else if !ojo_abierto
                    && (28..45).contains(&sc.anim_state)
                    && dist_xz_sq < 185.0 * 185.0
                    && mario.invinc_timer == 0
                    && !metal_invuln
                {
                    if mario
                        .take_damage_and_knock_back(self.objects[idx].pos, 2, false)
                        .is_some()
                    {
                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    }
                    continue;
                }
            }
            if bhv_name == "bhvEyerokHand" {
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                sc.timer = sc.timer.saturating_add(1);
                self.objects[idx].state = ObjectState::Script(sc);
            }
            if bhv_name == "bhvUnagi" && level == crate::level::LevelId::Jrb {
                // `unagi.inc.c:173-189` (`#17` `ES1-04`): subobjeto `i = -4` (`val04 = -1200.0`)
                // en la punta de la cola de la anguila del Acto 2 (`bparam2 == 1`, `anim_state != 0`).
                if self.objects[idx].bparam2() == 1 && self.objects[idx].anim_state != 0 {
                    let pitch = self.objects[idx].face_angle.x;
                    let yaw = self.objects[idx].face_angle.y;
                    let val04_y = -1_200.0_f32;
                    let tail_y = self.objects[idx].pos.y - val04_y * rm64_math::sins(pitch) * 1.13;
                    let val04_xz = rm64_math::coss(pitch / 2) * val04_y;
                    let tail = Vec3f::new(
                        self.objects[idx].pos.x + val04_xz * rm64_math::sins(yaw),
                        tail_y,
                        self.objects[idx].pos.z + val04_xz * rm64_math::coss(yaw),
                    );
                    if (tail - mario.pos).length_squared() < 160.0 * 160.0 {
                        self.objects[idx].anim_state = 0;
                        let b1 = self.objects[idx].bparam1();
                        let slot = if b1 != 0 { b1 } else { 1 };
                        spawn_star_at = Some((Vec3f::new(6_833.0, -3_654.0, 2_230.0), slot));
                        out.sfx = Some(crate::audio::SoundEffect::Star);
                        continue;
                    }
                }
            }
            if matches!(bhv_name, "bhvSmallBully" | "bhvSmallChillBully") {
                let bpos = self.objects[idx].pos;
                let en_lava_o_agua = if bhv_name == "bhvSmallChillBully" {
                    bpos.y < 1_030.0
                } else if let Some(g) = grid {
                    g.find_floor(Vec3f::new(bpos.x, bpos.y + 80.0, bpos.z))
                        .is_some_and(|f| f.surface_type == crate::collision::SurfaceType::BURNING)
                } else {
                    let ad = bpos - self.objects[idx].home;
                    ad.x * ad.x + ad.z * ad.z > 900.0 * 900.0
                };
                if en_lava_o_agua {
                    let era_secuaz = self.objects[idx].bparam2() == 1;
                    self.objects[idx].suelta_botin(&mut self.cola, 1);
                    self.objects[idx].active = false;
                    self.active_count = self.active_count.saturating_sub(1);
                    if era_secuaz {
                        let any_minion_left = self.objects.iter().any(|o| {
                            o.active
                                && o.bparam2() == 1
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(o.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvSmallBully")
                        });
                        if !any_minion_left {
                            for boss in &mut self.objects {
                                if boss.active
                                    && rm64_assets::behaviors::BEHAVIORS
                                        .get(boss.bhv as usize)
                                        .is_some_and(|(nm, _)| *nm == "bhvBigBullyWithMinions")
                                {
                                    // `bully.inc.c:331-342`: jingle + espera de 90 cuadros antes de
                                    // `BULLY_ACT_ACTIVATE_AND_FALL` (`sc.action = 4`).
                                    boss.state = ObjectState::Script(ejecutores::EstadoScript {
                                        action: 4,
                                        prev_action: 4,
                                        timer: 0,
                                        ..ejecutores::EstadoScript::default()
                                    });
                                    out.sfx = Some(crate::audio::SoundEffect::Star);
                                }
                            }
                        }
                    }
                    continue;
                } else if mario_tangible
                    && dist_xz_sq < 150.0 * 150.0
                    && dy_abs < 160.0
                    && (atacando || pisoton)
                {
                    let push_yaw = mario.face_angle.0 .0;
                    self.objects[idx].pos.x += rm64_math::sins(push_yaw) * 320.0;
                    self.objects[idx].pos.z += rm64_math::coss(push_yaw) * 320.0;
                    let mut bsc = match self.objects[idx].state {
                        ObjectState::Script(s) => s,
                        _ => ejecutores::EstadoScript::default(),
                    };
                    bsc.action = 2;
                    bsc.prev_action = 2;
                    bsc.timer = 0;
                    self.objects[idx].state = ObjectState::Script(bsc);
                    out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                    continue;
                } else if mario_tangible
                    && !metal_invuln
                    && dist_xz_sq < 115.0 * 115.0
                    && dy_abs < 130.0
                {
                    // `INTERACT_BULLY` (`interaction.c:553-595`): empujón mutuo sin pérdida de vida.
                    let away_yaw = rm64_math::atan2s(-d.z, -d.x);
                    mario.pos.x += rm64_math::sins(away_yaw) * 24.0;
                    mario.pos.z += rm64_math::coss(away_yaw) * 24.0;
                    mario.forward_vel = -18.0;
                    let opp = away_yaw.wrapping_add(-0x8000_i32 as i16);
                    self.objects[idx].pos.x += rm64_math::sins(opp) * 36.0;
                    self.objects[idx].pos.z += rm64_math::coss(opp) * 36.0;
                    out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    continue;
                }
            }

            // 6c. Los 3 Big Boos de `BBH` separados del código común de jefes (`#16`, `#29`, `#81`).
            if matches!(
                bhv_name,
                "bhvGhostHuntBigBoo" | "bhvMerryGoRoundBigBoo" | "bhvBalconyBigBoo"
            ) {
                if self.objects[idx].model == modelos::NONE {
                    continue;
                }
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                sc.timer = sc.timer.saturating_add(1);
                if dist_xz_sq < 1_400.0 * 1_400.0 {
                    let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                    let next_yaw =
                        approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x1E0);
                    self.objects[idx].face_angle.y = next_yaw;
                    self.objects[idx].move_yaw = next_yaw;
                    if dist_xz_sq > 220.0 * 220.0 && sc.timer > 20 {
                        self.objects[idx].pos.x += rm64_math::sins(next_yaw) * 3.5;
                        self.objects[idx].pos.z += rm64_math::coss(next_yaw) * 3.5;
                    }
                }
                if mario_tangible && dist_xz_sq < 220.0 * 220.0 && dy_abs < 230.0 && sc.timer > 25 {
                    let golpe_valido =
                        atacando || mario.action == crate::mario::actions::ACT_GROUND_POUND;
                    let solo_rebote = pisoton
                        && !atacando
                        && mario.action != crate::mario::actions::ACT_GROUND_POUND;
                    if solo_rebote {
                        mario.vel.y = 30.0;
                    } else if golpe_valido {
                        sc.timer = 0;
                        sc.sub_timer += 1;
                        let s = (3.0 - f32::from(sc.sub_timer) * 0.5).max(1.5);
                        self.objects[idx].scale = [s, s, s];
                        out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                        if sc.sub_timer >= 3 {
                            let b1 = self.objects[idx].bparam1();
                            let (spos, slot) = match bhv_name {
                                "bhvGhostHuntBigBoo" => (Vec3f::new(980.0, 1_100.0, 250.0), 0),
                                "bhvMerryGoRoundBigBoo" => (
                                    Vec3f::new(-1_600.0, -2_100.0, 205.0),
                                    if b1 != 0 { b1 } else { 1 },
                                ),
                                _ => (
                                    Vec3f::new(700.0, 3_200.0, 1_900.0),
                                    if b1 != 0 { b1 } else { 4 },
                                ),
                            };
                            self.objects[idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            if bhv_name == "bhvGhostHuntBigBoo" {
                                let mut raised_any = false;
                                for step_obj in &mut self.objects {
                                    if step_obj.active
                                        && rm64_assets::behaviors::BEHAVIORS
                                            .get(step_obj.bhv as usize)
                                            .is_some_and(|(nm, _)| *nm == "bhvBooStaircase")
                                    {
                                        step_obj.pos.y = step_obj.home.y;
                                        step_obj.anim_state = 0;
                                        raised_any = true;
                                    }
                                }
                                if !raised_any {
                                    spawn_bbh_staircase = true;
                                }
                            }
                            spawn_star_at = Some((spos, slot));
                            out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                            continue;
                        }
                    } else if !metal_invuln
                        && mario
                            .take_damage_and_knock_back(self.objects[idx].pos, 3, false)
                            .is_some()
                    {
                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    }
                }
                self.objects[idx].state = ObjectState::Script(sc);
                continue;
            }

            // 7. Jefes de curso: King Bob-omb (`#12`), Whomp King, Big/Chill Bully (`#35`), Wiggler, Eyerok (`#18`).
            if matches!(
                bhv_name,
                "bhvKingBobomb"
                    | "bhvWhompKingBoss"
                    | "bhvBigBully"
                    | "bhvBigBullyWithMinions"
                    | "bhvBigChillBully"
                    | "bhvWigglerHead"
                    | "bhvEyerokBoss"
            ) {
                if (!matches!(bhv_name, "bhvEyerokBoss" | "bhvBigBullyWithMinions")
                    && self.objects[idx].model == modelos::NONE)
                    || mario.held.is_some_and(|c| c.id().0 as usize == idx)
                {
                    continue;
                }
                let mut sc = match self.objects[idx].state {
                    ObjectState::Script(s) => s,
                    _ => ejecutores::EstadoScript::default(),
                };
                if bhv_name == "bhvBigBullyWithMinions" && self.objects[idx].model == modelos::NONE
                {
                    if sc.action == 4 {
                        sc.timer = sc.timer.saturating_add(1);
                        if sc.timer > 90 {
                            self.objects[idx].model = 0x57; // `MODEL_BULLY_BOSS`
                            self.objects[idx].pos.y = self.objects[idx].home.y + 850.0;
                            self.objects[idx].home.y = 307.0;
                            sc.action = 1;
                            sc.prev_action = 1;
                            sc.timer = 0;
                        }
                        self.objects[idx].state = ObjectState::Script(sc);
                    }
                    continue;
                }
                if bhv_name == "bhvEyerokBoss" {
                    if sc.action == 0
                        && (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                        && dist_xz_sq < 1_500.0 * 1_500.0
                        && dy_abs < 600.0
                    {
                        sc.action = 1;
                        sc.timer = 0;
                        mario.face_angle.0 = rm64_math::Angle(rm64_math::atan2s(d.z, d.x));
                        mario.forward_vel = 0.0;
                        mario.vel = Vec3f::ZERO;
                        mario.dialog_id = 117;
                        mario.set_action(
                            crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG,
                        );
                        out.opened_dialog = Some(117);
                    } else if sc.action == 1 && !en_dialogo {
                        sc.action = 2;
                        sc.timer = 0;
                        for hand in &mut self.objects {
                            if hand.active && hand.nombre_comportamiento() == Some("bhvEyerokHand")
                            {
                                let mut hsc = match hand.state {
                                    ObjectState::Script(s) => s,
                                    _ => ejecutores::EstadoScript::default(),
                                };
                                hsc.action = 1;
                                hsc.prev_action = 1;
                                hand.state = ObjectState::Script(hsc);
                            }
                        }
                    }
                    let has_hands = self.objects.iter().any(|o| {
                        o.active
                            && rm64_assets::behaviors::BEHAVIORS
                                .get(o.bhv as usize)
                                .is_some_and(|(nm, _)| *nm == "bhvEyerokHand")
                    });
                    sc.timer = sc.timer.saturating_add(1);
                    if !has_hands
                        && dist_xz_sq < 250.0 * 250.0
                        && dy_abs < 240.0
                        && sc.timer > 20
                        && (atacando || pisoton)
                    {
                        sc.timer = 0;
                        sc.sub_timer += 1;
                        out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                        if sc.sub_timer >= 3 {
                            let slot = if self.objects[idx].bhv_params != 0 {
                                self.objects[idx].bparam1()
                            } else {
                                3
                            };
                            self.objects[idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            spawn_star_at = Some((Vec3f::new(0.0, -900.0, -3_700.0), slot));
                            out.opened_dialog = Some(118);
                            out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                            continue;
                        }
                    }
                    self.objects[idx].state = ObjectState::Script(sc);
                    continue;
                }

                if bhv_name == "bhvKingBobomb" {
                    // `king_bobomb.inc.c:23-195` (`BOB 1`): `DIALOG_017` al pisar la cima, espera
                    // a que termine el diálogo, persigue a `3.0 u/frame`, y en choque frontal sujeta
                    // a Mario en `ACT_GRABBED` (`sc.action == 3`) antes de lanzarlo (`ACT_THROWN_FORWARD`).
                    if sc.action == 0 {
                        if (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                            && dist_xz_sq < 500.0 * 500.0
                            && dy_abs < 140.0
                        {
                            sc.action = 1;
                            sc.timer = 0;
                            let yaw_to_king = rm64_math::atan2s(d.z, d.x);
                            mario.face_angle.0 = rm64_math::Angle(yaw_to_king);
                            mario.forward_vel = 0.0;
                            mario.vel = Vec3f::ZERO;
                            mario.dialog_id = 17;
                            mario.set_action(
                                crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG,
                            );
                            out.opened_dialog = Some(17);
                        }
                    } else if sc.action == 3 {
                        let next_yaw = approach_yaw(self.objects[idx].face_angle.y, 0, 0x300);
                        self.objects[idx].face_angle.y = next_yaw;
                        self.objects[idx].move_yaw = next_yaw;
                        mario.pos = Vec3f::new(
                            self.objects[idx].pos.x + rm64_math::sins(next_yaw) * 65.0,
                            self.objects[idx].pos.y + 50.0,
                            self.objects[idx].pos.z + rm64_math::coss(next_yaw) * 65.0,
                        );
                        mario.vel = Vec3f::ZERO;
                        mario.forward_vel = 0.0;
                        mario.face_angle.0 = rm64_math::Angle(next_yaw);
                        if mario.action != crate::mario::full_actions::catalog::ACT_GRABBED {
                            mario.set_action(crate::mario::full_actions::catalog::ACT_GRABBED);
                        }
                        if sc.timer >= 28 {
                            sc.action = 2;
                            sc.timer = 0;
                            mario.forward_vel = 32.0;
                            mario.vel.y = 42.0;
                            mario.set_action(
                                crate::mario::full_actions::catalog::ACT_THROWN_FORWARD,
                            );
                            out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                        }
                    } else if en_dialogo {
                        sc.timer = 0;
                    } else if dist_xz_sq < 1_600.0 * 1_600.0 {
                        sc.action = 2;
                        let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                        let next_yaw =
                            approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x100);
                        self.objects[idx].face_angle.y = next_yaw;
                        self.objects[idx].move_yaw = next_yaw;
                        if dist_xz_sq > 105.0 * 105.0 && sc.timer > 10 {
                            let nx = self.objects[idx].pos.x + rm64_math::sins(next_yaw) * 3.0;
                            let nz = self.objects[idx].pos.z + rm64_math::coss(next_yaw) * 3.0;
                            let hdx = nx - self.objects[idx].home.x;
                            let hdz = nz - self.objects[idx].home.z;
                            if hdx * hdx + hdz * hdz <= 960.0 * 960.0 {
                                self.objects[idx].pos.x = nx;
                                self.objects[idx].pos.z = nz;
                            }
                        }
                        let frontal = yaw_to_mario
                            .wrapping_sub(self.objects[idx].face_angle.y)
                            .unsigned_abs()
                            <= 0x3000;
                        if frontal
                            && mario_tangible
                            && !metal_invuln
                            && mario.held.is_none()
                            && dist_xz_sq < 120.0 * 120.0
                            && dy_abs < 130.0
                            && sc.timer > 25
                        {
                            sc.action = 3;
                            sc.timer = 0;
                            mario.forward_vel = 0.0;
                            mario.vel = Vec3f::ZERO;
                            mario.set_action(crate::mario::full_actions::catalog::ACT_GRABBED);
                            out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                        }
                    }
                    sc.timer = sc.timer.saturating_add(1);
                    self.objects[idx].state = ObjectState::Script(sc);
                    continue;
                }

                if bhv_name == "bhvWhompKingBoss" {
                    // `whomp.inc.c:20-260` (`WF 1`): presentación `DIALOG_114` en `READING_NPC_DIALOG`,
                    // persecución continua a `3..9 u/frame` tras cerrar el diálogo, salto y planchazo
                    // (`face_angle.x = 0x4000`) y derrota con `DIALOG_115` tras 3 impactos.
                    self.objects[idx].scale = [2.0, 2.0, 2.0];
                    let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                    match sc.action {
                        0 => {
                            if (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                                && dist_xz_sq < 560.0 * 560.0
                                && dy_abs < 200.0
                            {
                                sc.action = 1;
                                sc.timer = 0;
                                mario.face_angle.0 = rm64_math::Angle(rm64_math::atan2s(d.z, d.x));
                                mario.forward_vel = 0.0;
                                mario.vel = Vec3f::ZERO;
                                mario.dialog_id = 114;
                                mario.set_action(
                                    crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG,
                                );
                                out.opened_dialog = Some(114);
                            }
                        }
                        1 => {
                            self.objects[idx].face_angle.x = 0;
                            if en_dialogo {
                                sc.timer = 0;
                            } else {
                                let next_yaw = approach_yaw(
                                    self.objects[idx].face_angle.y,
                                    yaw_to_mario,
                                    0x200,
                                );
                                self.objects[idx].face_angle.y = next_yaw;
                                self.objects[idx].move_yaw = next_yaw;
                                let aligned = yaw_to_mario.wrapping_sub(next_yaw).unsigned_abs();
                                let spd = if sc.timer > 30
                                    && aligned < 0x2000
                                    && dist_xz_sq < 1_500.0 * 1_500.0
                                {
                                    9.0
                                } else {
                                    3.0
                                };
                                if dist_xz_sq > 210.0 * 210.0 {
                                    let nx =
                                        self.objects[idx].pos.x + rm64_math::sins(next_yaw) * spd;
                                    let nz =
                                        self.objects[idx].pos.z + rm64_math::coss(next_yaw) * spd;
                                    let floor_ok = grid.is_none_or(|g| {
                                        g.find_floor_estatico(Vec3f::new(
                                            nx,
                                            self.objects[idx].pos.y + 120.0,
                                            nz,
                                        ))
                                        .is_some_and(
                                            |f| (f.height - self.objects[idx].home.y).abs() < 80.0,
                                        )
                                    });
                                    if floor_ok {
                                        self.objects[idx].pos.x = nx;
                                        self.objects[idx].pos.z = nz;
                                    }
                                }
                                if sc.timer > 30 && dist_xz_sq < 300.0 * 300.0 && aligned < 0x2000 {
                                    sc.action = 2;
                                    sc.timer = 0;
                                } else if metal_invuln
                                    && dist_xz_sq < 230.0 * 230.0
                                    && dy_abs < 240.0
                                    && sc.timer > 25
                                {
                                    sc.action = 2;
                                    sc.timer = 30;
                                    self.objects[idx].face_angle.x = 0x4000;
                                }
                            }
                        }
                        _ => {
                            if sc.timer < 10 {
                                self.objects[idx].pos.y =
                                    self.objects[idx].home.y + f32::from(sc.timer) * 4.0;
                            } else if sc.timer < 26 {
                                let p = ((sc.timer - 10) * 0x0400).min(0x4000) as i16;
                                self.objects[idx].face_angle.x = p;
                                self.objects[idx].pos.y =
                                    (self.objects[idx].pos.y - 3.0).max(self.objects[idx].home.y);
                                if sc.timer == 25 {
                                    self.objects[idx].face_angle.x = 0x4000;
                                    self.objects[idx].pos.y = self.objects[idx].home.y;
                                    if mario_tangible
                                        && !metal_invuln
                                        && (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                                        && dist_xz_sq < 185.0 * 185.0
                                        && dy_abs < 140.0
                                        && mario
                                            .take_damage_and_knock_back(
                                                self.objects[idx].pos,
                                                3,
                                                false,
                                            )
                                            .is_some()
                                    {
                                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                                    }
                                }
                            } else {
                                self.objects[idx].face_angle.x = 0x4000;
                                self.objects[idx].pos.y = self.objects[idx].home.y;
                                let gp = mario.action == crate::mario::actions::ACT_GROUND_POUND
                                    || mario.action
                                        == crate::mario::full_actions::catalog::ACT_GROUND_POUND_LAND
                                    || metal_invuln;
                                if mario_tangible
                                    && gp
                                    && dist_xz_sq < 250.0 * 250.0
                                    && dy_abs < 240.0
                                {
                                    sc.sub_timer += 1;
                                    mario.vel.y = 32.0;
                                    out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                                    if sc.sub_timer >= 3 {
                                        let slot = self.objects[idx].bparam1();
                                        self.objects[idx].active = false;
                                        self.active_count = self.active_count.saturating_sub(1);
                                        spawn_star_at =
                                            Some((Vec3f::new(180.0, 3_880.0, 340.0), slot));
                                        out.opened_dialog = Some(115);
                                        out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                                        continue;
                                    }
                                    self.objects[idx].face_angle.x = 0;
                                    sc.action = 1;
                                    sc.timer = 0;
                                } else if sc.timer >= 105 {
                                    self.objects[idx].face_angle.x = 0;
                                    sc.action = 1;
                                    sc.timer = 0;
                                }
                            }
                        }
                    }
                    sc.timer = sc.timer.saturating_add(1);
                    self.objects[idx].state = ObjectState::Script(sc);
                    continue;
                }

                if bhv_name == "bhvWigglerHead" {
                    // `wiggler.inc.c:133-380` (`THI 6`): diálogo inicial `150` en `READING_NPC_DIALOG`,
                    // espera a que termine el diálogo antes de patrullar, aceleración progresiva tras
                    // cada pisotón (`151`, `152`), encogimiento final (`168`) y arrastre encadenado
                    // de sus 3 segmentos `bhvWigglerBody`.
                    if sc.action == 0 {
                        if (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0 {
                            sc.action = 1;
                            sc.timer = 0;
                            mario.face_angle.0 = rm64_math::Angle(rm64_math::atan2s(d.z, d.x));
                            mario.forward_vel = 0.0;
                            mario.vel = Vec3f::ZERO;
                            mario.dialog_id = 150;
                            mario.set_action(
                                crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG,
                            );
                            out.opened_dialog = Some(150);
                        }
                        self.objects[idx].state = ObjectState::Script(sc);
                        continue;
                    }
                    if en_dialogo {
                        sc.timer = 0;
                        self.objects[idx].state = ObjectState::Script(sc);
                        continue;
                    }
                    let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                    let turn = if sc.sub_timer == 0 { 0x160 } else { 0x2E0 };
                    let target_yaw = if sc.sub_timer == 0 {
                        self.objects[idx].face_angle.y.wrapping_add(0x0120)
                    } else {
                        yaw_to_mario
                    };
                    let next_yaw = approach_yaw(self.objects[idx].face_angle.y, target_yaw, turn);
                    self.objects[idx].face_angle.y = next_yaw;
                    self.objects[idx].move_yaw = next_yaw;
                    let spd = match sc.sub_timer {
                        0 => 8.0_f32,
                        1 => 14.0,
                        _ => 20.0,
                    };
                    let nx = self.objects[idx].pos.x + rm64_math::sins(next_yaw) * spd;
                    let nz = self.objects[idx].pos.z + rm64_math::coss(next_yaw) * spd;
                    let hdx = nx - self.objects[idx].home.x;
                    let hdz = nz - self.objects[idx].home.z;
                    if hdx * hdx + hdz * hdz <= 860.0 * 860.0 {
                        self.objects[idx].pos.x = nx;
                        self.objects[idx].pos.z = nz;
                        if let Some(g) = grid {
                            if let Some(f) =
                                g.find_floor(Vec3f::new(nx, self.objects[idx].pos.y + 100.0, nz))
                            {
                                self.objects[idx].pos.y = f.height;
                            }
                        }
                    } else {
                        self.objects[idx].face_angle.y = next_yaw.wrapping_add(-0x8000_i32 as i16);
                        self.objects[idx].move_yaw = self.objects[idx].face_angle.y;
                    }
                    sc.timer = sc.timer.saturating_add(1);

                    let mut prev_pos = self.objects[idx].pos;
                    let mut prev_yaw = self.objects[idx].face_angle.y;
                    let seg_len = 35.0 * self.objects[idx].scale[0];
                    for seg_order in 1..=3_u8 {
                        for body in self.objects.iter_mut().take(MAX_OBJECTS) {
                            if body.active
                                && body.bparam2() == seg_order
                                && rm64_assets::behaviors::BEHAVIORS
                                    .get(body.bhv as usize)
                                    .is_some_and(|(nm, _)| *nm == "bhvWigglerBody")
                            {
                                let bd = body.pos - prev_pos;
                                let dyaw = i32::from(
                                    rm64_math::atan2s(-bd.z, -bd.x).wrapping_sub(prev_yaw),
                                )
                                .clamp(-0x2000, 0x2000)
                                    as i16;
                                let byaw = prev_yaw.wrapping_add(dyaw);
                                let bx = prev_pos.x - seg_len * rm64_math::sins(byaw);
                                let bz = prev_pos.z - seg_len * rm64_math::coss(byaw);
                                let mut by = prev_pos.y;
                                if let Some(g) = grid {
                                    if let Some(f) = g.find_floor(Vec3f::new(bx, by + 100.0, bz)) {
                                        by = f.height;
                                    }
                                }
                                body.pos = Vec3f::new(bx, by, bz);
                                body.face_angle.y = byaw;
                                body.move_yaw = byaw;
                                prev_pos = body.pos;
                                prev_yaw = byaw;
                                break;
                            }
                        }
                    }

                    let pisoton_arriba = pisoton
                        || mario.action == crate::mario::actions::ACT_GROUND_POUND
                        || mario.action
                            == crate::mario::full_actions::catalog::ACT_GROUND_POUND_LAND
                        || metal_invuln;
                    if mario_tangible
                        && dist_xz_sq < 230.0 * 230.0
                        && dy_abs < 240.0
                        && sc.timer > 25
                    {
                        if pisoton_arriba {
                            sc.timer = 0;
                            sc.sub_timer += 1;
                            mario.vel.y = 38.0;
                            out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
                            match sc.sub_timer {
                                1 => out.opened_dialog = Some(151),
                                2 => out.opened_dialog = Some(152),
                                _ => {
                                    let slot = self.objects[idx].bparam1();
                                    self.objects[idx].scale = [1.0, 1.0, 1.0];
                                    for bo in &mut self.objects {
                                        if bo.active
                                            && rm64_assets::behaviors::BEHAVIORS
                                                .get(bo.bhv as usize)
                                                .is_some_and(|(nm, _)| *nm == "bhvWigglerBody")
                                        {
                                            bo.scale = [1.0, 1.0, 1.0];
                                        }
                                    }
                                    self.objects[idx].active = false;
                                    self.active_count = self.active_count.saturating_sub(1);
                                    spawn_star_at = Some((Vec3f::new(0.0, 2_048.0, 0.0), slot));
                                    out.opened_dialog = Some(168);
                                    out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                                    continue;
                                }
                            }
                        } else if !metal_invuln
                            && mario
                                .take_damage_and_knock_back(self.objects[idx].pos, 3, false)
                                .is_some()
                        {
                            out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                        }
                    }
                    self.objects[idx].state = ObjectState::Script(sc);
                    continue;
                }

                // IA de acecho del resto de jefes dentro de su arena (`#81` `JEF-03`).
                if dist_xz_sq < 1_800.0 * 1_800.0 {
                    let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                    let next_yaw =
                        approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x220);
                    self.objects[idx].face_angle.y = next_yaw;
                    self.objects[idx].move_yaw = next_yaw;
                    if dist_xz_sq > 210.0 * 210.0 && sc.timer > 20 {
                        self.objects[idx].pos.x += rm64_math::sins(next_yaw) * 4.5;
                        self.objects[idx].pos.z += rm64_math::coss(next_yaw) * 4.5;
                    }
                }
                sc.timer = sc.timer.saturating_add(1);

                // Big Bully / Chill Bully cae a la lava/agua helada (`#35`, `ES3-25`).
                if matches!(
                    bhv_name,
                    "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully"
                ) {
                    let bpos = self.objects[idx].pos;
                    let cayo = if bhv_name == "bhvBigChillBully" {
                        bpos.y < 1_030.0
                            || (grid.is_none()
                                && (bpos - self.objects[idx].home).length_squared() > 920.0 * 920.0)
                    } else if let Some(g) = grid {
                        g.find_floor(Vec3f::new(bpos.x, bpos.y + 80.0, bpos.z))
                            .is_some_and(|f| {
                                f.surface_type == crate::collision::SurfaceType::BURNING
                            })
                    } else {
                        let arena_d = bpos - self.objects[idx].home;
                        arena_d.x * arena_d.x + arena_d.z * arena_d.z > 920.0 * 920.0
                    };
                    if cayo {
                        let slot = self.objects[idx].bparam1();
                        let spos = match bhv_name {
                            "bhvBigBullyWithMinions" => Vec3f::new(3_700.0, 600.0, -5_500.0),
                            "bhvBigChillBully" => Vec3f::new(130.0, 1_600.0, -4_335.0),
                            _ => {
                                spawn_lll_bully_bridge = true;
                                Vec3f::new(0.0, 950.0, -6_800.0)
                            }
                        };
                        self.objects[idx].active = false;
                        self.active_count = self.active_count.saturating_sub(1);
                        spawn_star_at = Some((spos, slot));
                        out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                        continue;
                    }
                }

                let es_bully_jefe = matches!(
                    bhv_name,
                    "bhvBigBully" | "bhvBigBullyWithMinions" | "bhvBigChillBully"
                );
                if mario_tangible && dist_xz_sq < 230.0 * 230.0 && dy_abs < 240.0 && sc.timer > 25 {
                    let golpe_jefe = if bhv_name == "bhvWhompKingBoss" {
                        mario.action == crate::mario::actions::ACT_GROUND_POUND
                            || mario.action
                                == crate::mario::full_actions::catalog::ACT_GROUND_POUND_LAND
                            || metal_invuln
                    } else {
                        atacando || pisoton
                    };
                    if golpe_jefe {
                        sc.action = 2;
                        sc.prev_action = 2;
                        sc.timer = 0;
                        sc.sub_timer += 1;
                        let push_yaw = mario.face_angle.0 .0;
                        let push_dist = if es_bully_jefe { 340.0 } else { 140.0 };
                        self.objects[idx].pos.x += rm64_math::sins(push_yaw) * push_dist;
                        self.objects[idx].pos.z += rm64_math::coss(push_yaw) * push_dist;
                        mario.vel.y = 28.0;
                        out.sfx = Some(crate::audio::SoundEffect::MarioYahoo);

                        if sc.sub_timer >= 3 && !es_bully_jefe {
                            let slot = self.objects[idx].bparam1();
                            let spos = match bhv_name {
                                "bhvWhompKingBoss" => Vec3f::new(180.0, 3_880.0, 340.0),
                                "bhvWigglerHead" => Vec3f::new(0.0, 2_048.0, 0.0),
                                _ => self.objects[idx].home + Vec3f::new(0.0, 200.0, 0.0),
                            };
                            self.objects[idx].active = false;
                            self.active_count = self.active_count.saturating_sub(1);
                            spawn_star_at = Some((spos, slot));
                            out.sfx = Some(crate::audio::SoundEffect::MarioHereWeGo);
                            continue;
                        }
                    } else if es_bully_jefe {
                        // `INTERACT_BULLY` (`interaction.c:553-595`, `LLL 1` & `LLL 2`): empujón
                        // mutuo de inercia con `0` pérdida de salud.
                        if !metal_invuln
                            && dist_xz_sq < 175.0 * 175.0
                            && ((mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                                || mario.pos.y <= self.objects[idx].pos.y + 10.0)
                        {
                            let face_bully = rm64_math::atan2s(d.z, d.x);
                            let away_yaw = rm64_math::atan2s(-d.z, -d.x);
                            mario.face_angle.0 = rm64_math::Angle(face_bully);
                            mario.pos.x += rm64_math::sins(away_yaw) * 28.0;
                            mario.pos.z += rm64_math::coss(away_yaw) * 28.0;
                            mario.forward_vel = -24.0;
                            if (mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0 {
                                mario.set_action(
                                    crate::mario::knockback::ids::SOFT_BACKWARD_GROUND_KB,
                                );
                            }
                            self.objects[idx].pos.x += rm64_math::sins(face_bully) * 48.0;
                            self.objects[idx].pos.z += rm64_math::coss(face_bully) * 48.0;
                            out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                        }
                    } else if !metal_invuln
                        && mario
                            .take_damage_and_knock_back(self.objects[idx].pos, 2, false)
                            .is_some()
                    {
                        out.sfx = Some(crate::audio::SoundEffect::MarioOof);
                    }
                } else if mario_tangible
                    && !metal_invuln
                    && es_bully_jefe
                    && dist_xz_sq < 175.0 * 175.0
                    && ((mario.action & crate::mario::actions::ACT_FLAG_AIR) == 0
                        || mario.pos.y <= self.objects[idx].pos.y + 10.0)
                    && !atacando
                    && !pisoton
                {
                    let face_bully = rm64_math::atan2s(d.z, d.x);
                    let away_yaw = rm64_math::atan2s(-d.z, -d.x);
                    mario.face_angle.0 = rm64_math::Angle(face_bully);
                    mario.pos.x += rm64_math::sins(away_yaw) * 28.0;
                    mario.pos.z += rm64_math::coss(away_yaw) * 28.0;
                    mario.forward_vel = -24.0;
                    out.sfx = Some(crate::audio::SoundEffect::MarioOof);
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
                    // 0 = Acechando a Mario en la arena (`#81` `JEF-03`, `JEF-20`).
                    0 => {
                        let yaw_to_mario = rm64_math::atan2s(-d.z, -d.x);
                        let diff = yaw_to_mario.wrapping_sub(self.objects[idx].face_angle.y);
                        let next_yaw =
                            approach_yaw(self.objects[idx].face_angle.y, yaw_to_mario, 0x160);
                        self.objects[idx].face_angle.y = next_yaw;
                        self.objects[idx].move_yaw = next_yaw;
                        if sc.timer > 90
                            && dist_xz_sq > 280.0 * 280.0
                            && dist_xz_sq < 2_200.0 * 2_200.0
                        {
                            self.objects[idx].forward_vel = 3.0;
                            self.objects[idx].pos.x += rm64_math::sins(next_yaw) * 3.0;
                            self.objects[idx].pos.z += rm64_math::coss(next_yaw) * 3.0;
                        } else {
                            self.objects[idx].forward_vel = 0.0;
                        }

                        // Mario detrás de la cola de Bowser (`|diff| > 110°`) y pulsa B o ataca.
                        let detras_de_cola = diff.unsigned_abs() > 0x4E00;
                        let bowser_dmg = if level == crate::level::LevelId::Bowser3 {
                            3
                        } else {
                            2
                        };
                        if mario_tangible
                            && dist_xz_sq < 290.0 * 290.0
                            && dy_abs < 220.0
                            && (detras_de_cola && (input.held(crate::buttons::B) || atacando))
                        {
                            sc.action = 2; // Sujetado por la cola
                            sc.timer = 0;
                            sc.move_pitch = 0x280;
                            out.sfx = Some(crate::audio::SoundEffect::MarioJump);
                        } else if mario_tangible
                            && dist_xz_sq < 137.0 * 137.0
                            && dy_abs < 200.0
                            && !detras_de_cola
                            && !metal_invuln
                            && mario
                                .take_damage_and_knock_back(
                                    self.objects[idx].pos,
                                    bowser_dmg,
                                    false,
                                )
                                .is_some()
                        {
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
                                let center = self.objects[idx].home;
                                self.objects[idx].active = false;
                                self.active_count = self.active_count.saturating_sub(1);
                                match level {
                                    crate::level::LevelId::Bowser1 => {
                                        spawn_bowser_key_at = Some((center, 1));
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                        out.opened_dialog = Some(119);
                                    }
                                    crate::level::LevelId::Bowser2 => {
                                        spawn_bowser_key_at = Some((center, 2));
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                        out.opened_dialog = Some(120);
                                    }
                                    _ => {
                                        spawn_star_at =
                                            Some((center + Vec3f::new(0.0, 180.0, 0.0), 0));
                                        out.sfx = Some(crate::audio::SoundEffect::Star);
                                    }
                                }
                                continue;
                            }
                            self.objects[idx].pos =
                                self.objects[idx].home + Vec3f::new(0.0, 120.0, 0.0);
                            self.objects[idx].forward_vel = 0.0;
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
                            self.objects[idx].forward_vel = 0.0;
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
                    o.state = ObjectState::Script(ejecutores::EstadoScript {
                        action: 1,
                        prev_action: 1,
                        ..ejecutores::EstadoScript::default()
                    });
                }
            }
        }

        if reveal_hidden_1ups {
            for o in &mut self.objects {
                if o.active
                    && rm64_assets::behaviors::BEHAVIORS
                        .get(o.bhv as usize)
                        .is_some_and(|(nm, _)| *nm == "bhvHidden1Up")
                {
                    o.model = 0xD4; // `MODEL_1UP`
                }
            }
        }

        if spawn_lll_bully_bridge {
            // `bully.inc.c:215` + `tumbling_bridge.inc.c:73-96`: escalera de 9 plataformas sólidas
            // hacia la estrella `(0, 950, -6800)` tras vencer a `bhvBigBully`.
            if let Ok(plat_bhv) = rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&"bhvTumblingBridgePlatform", |(n, _)| n)
            {
                let mut rel_y = 0_i32;
                for i in 0..9_i32 {
                    if i % 3 == 0 {
                        rel_y -= 150;
                    }
                    let py = (154 + 450 + rel_y) as f32;
                    let pz = (-5_631 - 512 + 128 * i) as f32;
                    if let Some(pid) = self.spawn_del_nivel_con_param(
                        Vec3f::new(0.0, py, pz),
                        BehaviorType::MovingPlatform,
                        0x3C, // `MODEL_LLL_FALLING_PLATFORM`
                        0,
                        plat_bhv as u16,
                        2,
                    ) {
                        if let Some(po) = self.get_mut(pid) {
                            po.bhv_params = 2_u32 << 16;
                        }
                    }
                }
            }
        }

        if spawn_bbh_staircase {
            // `boo.inc.c:627` (`#16` `JEF-15` / `ES2-29`): 3 escalones sólidos hacia el balcón del Acto 1.
            if let Ok(step_bhv) = rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&"bhvHiddenStaircaseStep", |(n, _)| n)
            {
                const STEPS: [(f32, f32, f32); 3] = [
                    (973.0, 0.0, 517.0),
                    (973.0, -206.0, 717.0),
                    (973.0, -412.0, 917.0),
                ];
                for &(sx, sy, sz) in &STEPS {
                    if let Some(sid) = self.spawn_del_nivel(
                        Vec3f::new(sx, sy, sz),
                        BehaviorType::MovingPlatform,
                        0x35,
                        0,
                        step_bhv as u16,
                    ) {
                        if let Some(so) = self.get_mut(sid) {
                            so.room = 1;
                        }
                    }
                }
            }
        }

        for &(fpos, shape, fyaw, room) in &coin_formations[..num_coin_formations] {
            self.spawn_coin_formation_children(fpos, shape, fyaw, room, grid);
        }

        if let Some(spos) = spawn_koopa_shell_at {
            if let Ok(bhv_idx) =
                rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvKoopaShell", |(n, _)| n)
            {
                let _ = self.spawn_del_nivel(spos, BehaviorType::Static, 0xBE, 0, bhv_idx as u16);
            }
        }

        if let Some((kpos, key_num)) = spawn_bowser_key_at {
            let bhv_key = rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&"bhvBowserKey", |(n, _)| n)
                .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);
            if let Some(kid) = self.spawn_del_nivel_con_param(
                kpos + Vec3f::new(0.0, 20.0, 0.0),
                BehaviorType::Static,
                0xCC,
                0,
                bhv_key,
                key_num,
            ) {
                if let Some(kobj) = self.get_mut(kid) {
                    kobj.home = kpos;
                    kobj.vel.y = 46.0;
                }
            }
        }

        if let Some((spos, slot)) = spawn_star_at {
            self.spawn_power_star(spos, slot);
        }
        if let Some((spos, slot)) = spawn_no_exit_star_at {
            self.spawn_no_exit_star(spos, slot);
        }

        self.drena_cola();
        out
    }

    /// Instancia las monedas hijas de `bhvCoinFormation` (`coin.inc.c:167-226`, `#23` `MOT-20` /
    /// `ES1-25` / `DAT-10`: línea horizontal en Z local rotada por `yaw`, línea vertical `128*i`,
    /// anillo horizontal `300`, anillo vertical `200`, flecha `sCoinArrowPositions`) proyectando
    /// al suelo firme las monedas sin bandera `COIN_FORMATION_FLAG_FLYING` (`0x10`).
    fn spawn_coin_formation_children(
        &mut self,
        center: Vec3f,
        param: u8,
        yaw: i16,
        room: u8,
        grid: Option<&crate::collision::SpatialCollisionGrid<'_>>,
    ) {
        let bhv = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvYellowCoin", |(n, _)| n)
            .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);
        const ARROW: [(f32, f32); 8] = [
            (0.0, -150.0),
            (0.0, -50.0),
            (0.0, 50.0),
            (0.0, 150.0),
            (-50.0, 100.0),
            (-100.0, 50.0),
            (50.0, 100.0),
            (100.0, 50.0),
        ];
        let mask = param & 0x07;
        let flying = (param & 0x10) != 0 || matches!(mask, 1 | 3);
        let count: usize = if matches!(mask, 2..=4) { 8 } else { 5 };
        let cy = rm64_math::coss(yaw);
        let sy = rm64_math::sins(yaw);
        for (i, &(ax, az)) in ARROW.iter().enumerate().take(count) {
            let (lx, ly, lz) = match mask {
                1 => (0.0, (i as f32) * 128.0, 0.0),
                2 => {
                    let ang = ((i * 0x2000) as u16) as i16;
                    (
                        rm64_math::sins(ang) * 300.0,
                        0.0,
                        rm64_math::coss(ang) * 300.0,
                    )
                }
                3 => {
                    let ang = ((i * 0x2000) as u16) as i16;
                    (
                        rm64_math::coss(ang) * 200.0,
                        rm64_math::sins(ang) * 200.0 + 200.0,
                        0.0,
                    )
                }
                4 => (ax, 0.0, az),
                _ => (0.0, 0.0, ((i as i32 - 2) * 160) as f32),
            };
            let world_offset = Vec3f::new(lx * cy + lz * sy, ly, -lx * sy + lz * cy);
            let mut cpos = center + world_offset;
            if !flying {
                if let Some(g) = grid {
                    let Some(floor) = g.find_floor(Vec3f::new(cpos.x, cpos.y + 300.0, cpos.z))
                    else {
                        continue;
                    };
                    if cpos.y - floor.height <= 2_000.0 {
                        cpos.y = floor.height;
                    }
                }
            }
            if let Some(id) = self.spawn_del_nivel_con_param(
                cpos,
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
        let despues_de = self
            .objects
            .iter()
            .rposition(|o| o.active)
            .map_or(0, |i| (i + 1) % MAX_OBJECTS);
        let id = self.spawn_desde(despues_de, pos, BehaviorType::Star)?;
        if let Some(o) = self.get_mut(id) {
            o.model = modelos::STAR;
            o.bhv = bhv;
            o.behavior_param = star_slot;
            o.bhv_params = u32::from(star_slot) << 24;
        }
        Some(id)
    }

    /// Crea una Estrella de Poder `bhvSpawnedStarNoLevelExit` que no expulsa a Mario del área
    /// (estrellas secretas de Toad, MIPS y monedas rojas de cursos de Bowser).
    pub fn spawn_no_exit_star(&mut self, pos: Vec3f, star_slot: u8) -> Option<ObjectId> {
        let bhv = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&"bhvSpawnedStarNoLevelExit", |(n, _)| n)
            .or_else(|_| {
                rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvStar", |(n, _)| n)
            })
            .map_or(rm64_assets::Spawn::SIN_COMPORTAMIENTO, |i| i as u16);
        let despues_de = self
            .objects
            .iter()
            .rposition(|o| o.active)
            .map_or(0, |i| (i + 1) % MAX_OBJECTS);
        let id = self.spawn_desde(despues_de, pos, BehaviorType::Star)?;
        if let Some(o) = self.get_mut(id) {
            o.model = modelos::STAR;
            o.bhv = bhv;
            o.behavior_param = star_slot;
            o.bhv_params = u32::from(star_slot) << 24;
        }
        Some(id)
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

        let held_idx = mario.held.map(|c| c.id().0 as usize);
        for (idx, obj) in self.objects.iter_mut().enumerate() {
            if !obj.active || held_idx == Some(idx) {
                continue;
            }

            // Solo los enemigos `INTERACT_BOUNCE_TOP` entran aquí (`Bob-omb` es `INTERACT_GRABBABLE`,
            // sin daño ni empuje por contacto mientras patrulla, `#36` `OEA-33`).
            let (radio, altura, dano) = match obj.state {
                ObjectState::Door { .. } | ObjectState::Bobomb { .. } => continue,
                ObjectState::Goomba { size, .. } => (
                    enemies::GOOMBA_HITBOX.radius,
                    enemies::GOOMBA_HITBOX.height,
                    size.properties().damage,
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
                    let ataque = crate::mario::interaction::attack_object(interaction);
                    let estaba_activo = obj.active;
                    obj.take_attack(ataque, mario.metal_cap, &mut self.cola);
                    if estaba_activo && !obj.active {
                        self.active_count = self.active_count.saturating_sub(1);
                    }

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
                        self.drena_cola();
                        return;
                    }
                }
            }
        }
        self.drena_cola();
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

    /// El objeto recibe un ataque de Mario (`sGoombaAttackHandlers`, `goomba.inc.c:45-64`, `MOT-03`).
    fn take_attack(
        &mut self,
        attack: crate::mario::interaction::AttackType,
        metal_cap: bool,
        cola: &mut cola::SpawnQueue,
    ) {
        match self.state {
            ObjectState::Door { .. } => {}
            ObjectState::Goomba {
                size, ref mut act, ..
            } => {
                if let Some(monedas) = enemies::goomba_attack_loot(size, attack, metal_cap) {
                    self.suelta_botin(cola, monedas);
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

    /// **Un Goomba gigante contesta a un golpe flojo en vez de morir.**
    #[test]
    fn un_goomba_grande_contesta_en_vez_de_morir() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Huge);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::ZERO);
        mario.set_action(crate::mario::sliding::ids::SLIDE_KICK);
        mario.forward_vel = 32.0;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert!(pool.objects[0].active, "sobrevive al golpe flojo");
        assert!(matches!(
            pool.objects[0].state,
            ObjectState::Goomba {
                act: enemies::GoombaAct::AttackedMario,
                ..
            }
        ));
    }

    /// **Pisar un Goomba normal lo mata y suelta exactamente 1 moneda de botín (`MOT-03`).**
    #[test]
    fn pisar_un_goomba_normal_lo_mata_y_suelta_moneda() {
        let mut rng = random::Rng::new(1);
        let mut pool = ObjectPool::new();
        pool.objects[0] = GameObject::goomba(Vec3f::ZERO, enemies::GoombaSize::Regular);
        pool.active_count = 1;

        let mut mario = crate::mario::MarioState::new(Vec3f::new(0.0, 40.0, 0.0));
        mario.set_action(crate::mario::actions::ACT_FREEFALL);
        mario.vel.y = -20.0;

        pool.process_mario_interactions(&mut mario, &mut rng);

        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Goomba)
                .count(),
            0,
            "el Goomba normal muere al pisarlo"
        );
        assert_eq!(
            pool.active_objects()
                .filter(|o| o.behavior == BehaviorType::Coin)
                .count(),
            1,
            "suelta 1 moneda de botín con física vertical"
        );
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

    /// **Un Goomba diminuto muere sin soltar nada al chocar, y el normal suelta 1 moneda (`MON-15`).**
    #[test]
    fn el_goomba_diminuto_no_suelta_botin() {
        assert_eq!(enemies::goomba_loot_coins(enemies::GoombaSize::Tiny), 0);
        assert_eq!(enemies::goomba_loot_coins(enemies::GoombaSize::Regular), 1);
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
