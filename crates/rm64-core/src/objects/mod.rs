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
    /// Sale de `LOAD_COLLISION_DATA` en su script. 108 comportamientos la declaran; los objetos
    /// que la resuelven en código nativo —19 comportamientos con tablas indexadas por su
    /// parámetro— siguen devolviendo `None`.
    #[must_use]
    pub fn malla_de_colision(
        &self,
    ) -> Option<&'static rm64_assets::behaviors::ObjectCollisionMesh> {
        let i = self.comportamiento()?.collision?;
        rm64_assets::behaviors::OBJECT_COLLISION
            .get(i)
            .map(|(_, m)| m)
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
            let Some(malla) = obj.malla_de_colision() else {
                continue;
            };

            let d = obj.pos - mario_pos;
            if d.x * d.x + d.y * d.y + d.z * d.z >= RADIO_COLISION * RADIO_COLISION {
                continue;
            }

            // **El de cara y no el de movimiento.** `obj_build_transform_from_pos_and_angle` usa
            // `O_FACE_ANGLE_INDEX`, y son campos distintos: uno es hacia dónde va el objeto y
            // otro hacia dónde apunta. Coinciden en casi todo lo que hay hoy, y en una
            // plataforma que se traslada mientras gira no coinciden en nada.
            let m = crate::collision::DynamicSurfaces::transformacion(obj.pos, obj.face_angle);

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

impl ObjectPool {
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
