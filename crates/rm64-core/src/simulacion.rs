//! Un frame de juego, sin plataforma debajo.
//!
//! # Por qué esto existe y no vive en el runner del PC
//!
//! El orden en que ocurren las cosas dentro de un frame **es** la física. La referencia lo fija
//! en `update_objects` y en `thread5_game_loop`, y este proyecto ya ha documentado tres veces qué
//! pasa cuando se rompe: la colisión de objetos cargada después de mover a Mario le deja
//! consultando las plataformas del frame anterior, y el desplazamiento por plataforma aplicado
//! junto a su detección cambia el comportamiento de todas.
//!
//! Ese orden estaba escrito **una vez, en el runner del PC**, que es `std`. La placa no puede
//! usarlo, así que meter el juego en la placa significaba escribirlo otra vez — y dos copias del
//! orden del frame es exactamente la clase de duplicación contra la que avisan `escenas.rs` y
//! `escena.rs`: se separan en cuanto alguien toca una, y el día que los traces de la placa no
//! cuadren nadie sabrá si es la física o es que ya no era la misma.
//!
//! Así que el frame vive aquí, en `no_std`, y las dos plataformas lo llaman. Lo que queda fuera
//! es lo que de verdad es de cada una: guardar en disco, la pantalla de curso completado, la
//! UART.
//!
//! # Lo que NO hace
//!
//! No dibuja. Construir la lista de dibujo pide el blob de mallas, que en la placa todavía no
//! está; y de todas formas separar simular de dibujar es lo que permite medir las dos fases por
//! separado (ADR-017).

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::Vec3f;

use crate::camera::Camera;
use crate::collision::{DynamicSurfaces, LevelSurfaces};
use crate::level::ActiveLevel;
use crate::mario::MarioState;
use crate::objects::{plataforma, ObjectId, ObjectPool};
use crate::save::SaveFile;
use crate::ControllerState;

/// El estado del juego que avanza cada frame.
///
/// # Es grande, y conviene saber cuánto
///
/// Ronda los 180 KiB, casi todos de [`LevelSurfaces`]. En la placa **no cabe en la pila**: hay
/// que declararlo `static` igual que el renderizador. Ver la nota de `RENDERIZADOR_INICIAL`.
pub struct Simulacion {
    /// Estado de Mario.
    pub mario: MarioState,
    /// Sistema de cámara.
    pub camera: Camera,
    /// Pool de objetos.
    pub objects: ObjectPool,
    /// Superficies del nivel activo.
    pub level_surfaces: LevelSurfaces,
    /// La colisión que aportan los objetos, rehecha cada frame.
    pub colision_dinamica: DynamicSurfaces,
    /// Sobre qué plataforma está Mario, decidido **al final del frame anterior**.
    pub plataforma_de_mario: Option<ObjectId>,
    /// Nivel y área activos, con sus nodos de destino.
    pub level: ActiveLevel,
    /// Temporizadores de Gorra Alada, Gorra Metálica y Gorra Invisible.
    pub cap_state: crate::mario::caps::CapState,
    /// Monedas rojas recogidas en la visita actual al área (`0..=8`).
    pub red_coins: u8,
    /// Si ya apareció la estrella de las 100 monedas en la visita actual.
    pub hundred_coin_spawned: bool,
    /// Estado de apuntado dentro de un cañón `(pos_cañon, yaw, pitch)`.
    pub cannon_aim: Option<(Vec3f, i16, i16)>,
    /// Cuadro de diálogo paginado activo (`170` diálogos US de `text/us/dialogs.h`).
    pub dialog_box: crate::dialog::DialogBox,
    /// Selector de acto (`STAR 1..6`) al entrar en los 15 cursos principales.
    pub act_select: crate::menu::ActSelectMenu,
    /// Seguimiento de misiones de las 120 estrellas (carreras, cronómetro, cofres, WDW, TTC, Yoshi).
    pub quests: crate::objects::quests_120::QuestTracker,
    /// Oscilador armónico amortiguado para la ondulación 3D de los cuadros del Castillo.
    pub painting_ripple: crate::atmosphere::PaintingRippleState,
    /// Posición Y animada del medidor `POWER` en el HUD (`-24..=20`).
    pub power_meter_y: i16,
    /// Fotogramas consecutivos con las 8 cuñas llenas en tierra firme.
    pub power_full_timer: u8,
    /// Generador aleatorio del juego.
    ///
    /// En el estado y no en un global: es lo que decide hacia dónde gira un Goomba, así que sin
    /// él aquí ninguna secuencia con enemigos sería reproducible.
    pub rng: crate::objects::random::Rng,
    /// Frames simulados. Es el eje de los golden traces.
    pub frame: u32,
}

/// De qué color se pinta cada tipo de superficie.
///
/// # No es decoración: es lo que hace honesta la imagen
///
/// Dibujando la colisión, lo que se ve **no** es lo que el jugador vería. Hay superficies sólidas
/// que en el juego son invisibles —los límites de cámara, los planos de muerte— y si salieran del
/// mismo color que el suelo, la pantalla enseñaría un mundo que no existe y parecería correcto.
///
/// Con un color por familia, un plano de muerte se ve rojo y una pared de cámara azul, y quien
/// mire la placa sabe lo que está mirando. Los números son los crudos de la referencia
/// (`include/surface_terrains.h`), que es lo que el blob guarda.
#[must_use]
pub fn color_de_superficie(tipo: u8) -> u16 {
    use crate::collision::SurfaceType as S;
    match S(tipo) {
        // Mata: rojo.
        S::BURNING | S::DEATH_PLANE | S::DEEP_QUICKSAND | S::INSTANT_QUICKSAND => 0xF800,
        // Agua: azul.
        S::WATER | S::FLOWING_WATER => 0x001F,
        // No colisiona con el jugador, solo con la cámara: gris oscuro, para que se distinga de
        // un suelo de verdad.
        S::INTANGIBLE | S::CAMERA_BOUNDARY => 0x2104,
        // Resbala: cian.
        S::VERY_SLIPPERY | S::SLIPPERY => 0x07FF,
        // Agarra: verde.
        S::NOT_SLIPPERY => 0x07E0,
        // Arena: ocre.
        S::SHALLOW_QUICKSAND | S::QUICKSAND | S::MOVING_QUICKSAND => 0xFD20,
        // Todo lo demás, suelo corriente. El tono varía un poco con el tipo para que dos
        // superficies distintas no se fundan en una mancha plana.
        _ => 0x8410 ^ (u16::from(tipo) << 5),
    }
}

/// Eventos observados al final de [`Simulacion::paso_interactivo`] para que la plataforma dispare
/// efectos de sonido, actualice la pista musical o vuelque la partida a Flash/disco.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EventosFrame {
    /// Sonido puntual a reproducir en este frame.
    pub sfx: Option<crate::audio::SoundEffect>,
    /// Pista musical dinámica solicitada por una misión o por la Escalera Infinita.
    pub music_override: Option<crate::audio::MusicTrack>,
    /// Si el nivel o área activa cambió (actualizar pista musical y telemetría).
    pub cambio_de_area: bool,
    /// Si Mario pidió persistir la partida en memoria no volátil.
    pub guardar_partida: bool,
    /// Si Mario acaba de recoger la Estrella Gigante de Bowser 3 (lanza escena final + créditos).
    pub victoria_estrella_gigante: bool,
    /// Si Mario agotó todas sus vidas (`num_lives < 0` al morir -> pantalla *Game Over* Goddard).
    pub game_over: bool,
}

impl Default for Simulacion {
    fn default() -> Self {
        Self::new()
    }
}

impl Simulacion {
    /// Un mundo vacío, con Mario en el origen.
    ///
    /// **Sin suelo.** Quien la use tiene que cargar un área o meter superficies a mano; si no,
    /// Mario cae para siempre. Se deja así a propósito: un suelo de mentira por defecto es cómodo
    /// y hace que «el área no cargó» y «el área cargó» se vean igual.
    ///
    /// # En la placa NO se usa esto
    ///
    /// Devuelve 183 KiB por valor, y el compilador reserva ese hueco en la pila de quien llama
    /// **en el prólogo**, antes de ejecutar nada. En el PC no importa; en la placa la pila del
    /// núcleo 0 son 56 KiB y el resultado fue un bucle de arranque sin una sola línea de salida.
    ///
    /// Allí se rellena un `static` ya reservado, campo a campo. Ver `rm64_esp32.rs`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mario: MarioState::new(Vec3f::ZERO),
            camera: Camera::new(),
            objects: ObjectPool::VACIO,
            level_surfaces: LevelSurfaces::VACIAS,
            colision_dinamica: DynamicSurfaces::new(),
            plataforma_de_mario: None,
            level: ActiveLevel::new(crate::level::LevelId::CastleGrounds),
            cap_state: crate::mario::caps::CapState::default(),
            red_coins: 0,
            hundred_coin_spawned: false,
            cannon_aim: None,
            dialog_box: crate::dialog::DialogBox::default(),
            act_select: crate::menu::ActSelectMenu::default(),
            quests: crate::objects::quests_120::QuestTracker::const_new(),
            painting_ripple: crate::atmosphere::PaintingRippleState::const_new(),
            power_meter_y: 20,
            power_full_timer: 0,
            rng: crate::objects::random::Rng::new(0),
            frame: 0,
        }
    }

    /// Un frame de simulación.
    ///
    /// # El orden es el de la referencia, y cada paso tiene su motivo
    ///
    /// 1. **Servir el aviso** va primero porque puede cambiar la geometría entera bajo los pies
    ///    de Mario. Armarlo y contarlo es lo último, y esa asimetría es del original: un aviso
    ///    que llega a cero en un frame no se sirve hasta el siguiente.
    /// 2. **La colisión de los objetos, antes de mover a nadie.** La referencia limpia la
    ///    partición dinámica y la vuelve a llenar al principio de `update_objects`
    ///    (`object_list_processor.c:635`). Cargarla después dejaría a Mario consultando las
    ///    plataformas donde estaban el frame anterior.
    /// 3. **El arrastre por plataforma usa la del frame ANTERIOR**, y la detección de la
    ///    siguiente va al final, con todo lo demás en medio (`:654` y `:670`). Juntarlas
    ///    «arreglaría» un frame de retraso y cambiaría cómo se comporta cada plataforma.
    /// 4. **El contacto va después de mover a los dos.** Antes, se resolvería contra posiciones
    ///    del frame anterior y un enemigo podría atravesar a Mario sin tocarlo.
    ///
    /// `partida` es la partida guardada, que las puertas leen para saber cuántas estrellas hay.
    pub fn paso(&mut self, input: &ControllerState, partida: &SaveFile) {
        self.level
            .serve_warp(&mut self.mario, &mut self.level_surfaces);

        self.objects
            .cargar_colisiones(&mut self.colision_dinamica, self.mario.pos);

        let grid = self
            .level_surfaces
            .grid()
            .con_dinamica(&self.colision_dinamica);

        plataforma::arrastra_a_mario(
            &self.objects,
            self.plataforma_de_mario,
            &mut self.mario.pos,
            &mut self.mario.face_angle.0 .0,
        );

        self.mario.update_inputs(input, self.camera.yaw);
        self.mario.step(&grid);
        if (self.mario.action & crate::mario::water::action_flags::SWIMMING) != 0 {
            let beat_bowser2 = (partida.flags
                & (crate::objects::door_interact::save_flags::HAVE_KEY_2
                    | crate::objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR))
                != 0;
            Self::aplicar_remolinos_del_area(
                self.level.level,
                self.level.area_index,
                self.level.curr_act,
                beat_bowser2,
                &mut self.mario,
                &grid,
            );
        }
        if let Some(r) = self
            .mario
            .floor
            .and_then(|s| self.level_surfaces.surface_room(s))
            .filter(|&r| r > 0)
        {
            self.level.current_room = r;
        }
        if matches!(
            self.camera.mode,
            crate::camera::CameraMode::BossFight { .. }
        ) {
            let mut boss_pos = Vec3f::ZERO;
            for obj in self.objects.active_objects() {
                if obj.model == 0x54
                    || rm64_assets::behaviors::BEHAVIORS
                        .get(obj.bhv as usize)
                        .is_some_and(|(nm, _)| *nm == "bhvBowser")
                {
                    boss_pos = obj.pos;
                    break;
                }
            }
            self.camera.mode = crate::camera::CameraMode::BossFight { boss_pos };
        }
        self.camera
            .set_indoor_room(if self.level.level == crate::level::LevelId::Bbh {
                self.level.current_room
            } else {
                0
            });
        self.camera.set_mario_motion(
            self.mario.forward_vel,
            self.mario.stick_x != 0.0 || self.mario.stick_y != 0.0,
        );
        self.camera
            .update_with_collision(self.mario.pos, self.mario.face_angle.0, &grid);
        self.objects.step(&grid, self.mario.pos, &mut self.rng);
        self.objects
            .process_mario_interactions(&mut self.mario, &mut self.rng);
        self.objects
            .process_door_interactions(&mut self.mario, partida);

        self.plataforma_de_mario = plataforma::plataforma_de_mario(
            &self
                .level_surfaces
                .grid()
                .con_dinamica(&self.colision_dinamica),
            &self.colision_dinamica,
            self.mario.pos,
        );

        self.frame += 1;
    }

    /// Carga la geometría de un área y mete sus objetos.
    ///
    /// Devuelve `(superficies, objetos)`. **Cero superficies significa que el área no cargó**, y
    /// eso hay que mirarlo: no es un mundo vacío, es un mundo que no está.
    pub fn entrar_en_area(
        &mut self,
        nivel: crate::level::LevelId,
        area: u8,
        archivo: Option<&rm64_assets::AssetArchive<'static>>,
    ) -> (usize, usize) {
        self.level = ActiveLevel::new(nivel);
        self.level.enter_area(nivel, area);
        self.red_coins = 0;
        self.hundred_coin_spawned = false;
        self.cannon_aim = None;
        self.dialog_box.close();
        self.quests
            .reset_for_area(nivel, area, &crate::save::SaveFile::default());

        let superficies = match nivel.folder() {
            Some(carpeta) => self.level_surfaces.load_area(carpeta, area),
            None => 0,
        };

        self.level.inform_mario(&mut self.mario);

        let objetos = archivo.map_or(0, |a| self.poblar_area(a, nivel as u8, area));
        (superficies, objetos)
    }

    /// Mete en el mundo los objetos que el nivel declara para un área.
    ///
    /// Cada llamada instancia los objetos otra vez; llamarla dos veces duplica el mundo.
    pub fn poblar_area(
        &mut self,
        archivo: &rm64_assets::AssetArchive<'static>,
        nivel: u8,
        area: u8,
    ) -> usize {
        self.objects = ObjectPool::VACIO;
        let grid = self.level_surfaces.grid();
        let act_bit = 1_u8 << self.level.curr_act.clamp(1, 6).saturating_sub(1);
        let mut n = 0;
        for s in archivo.spawns_de(nivel, area) {
            // `OBJECT_WITH_ACTS` (`level_script.c:level_cmd_init_object`): `acts == 0` (o `ALL_ACTS`)
            // instancia en cualquier estrella; de lo contrario exige que el bit del acto activo esté presente.
            if s.acts != 0 && s.acts != 0x1F && s.acts != 0x3F && (s.acts & act_bit) == 0 {
                continue;
            }
            let pos = Vec3f::new(
                f32::from(s.pos[0]),
                f32::from(s.pos[1]),
                f32::from(s.pos[2]),
            );
            let behavior = crate::objects::BehaviorType::from_u8(s.behavior);
            // `bhv_init_room` (`object_helpers.c:199`): los objetos internos a una sala heredan
            // `oRoom` de la superficie de suelo bajo su posición inicial; las puertas quedan en
            // `room = 0` para verse desde ambas salas adyacentes.
            let room = if behavior == crate::objects::BehaviorType::Door {
                0
            } else {
                grid.find_floor(Vec3f::new(pos.x, pos.y + 80.0, pos.z))
                    .and_then(|f| self.level_surfaces.surface_room(f.surface))
                    .unwrap_or(0)
            };
            let bhv_name = rm64_assets::behaviors::BEHAVIORS
                .get(s.bhv as usize)
                .map(|(nm, _)| *nm)
                .unwrap_or("");
            let model = if bhv_name == "bhvHiddenBlueCoin" {
                crate::objects::modelos::NONE
            } else {
                s.model
            };
            if let Some(id) = self
                .objects
                .spawn_del_nivel_con_param(pos, behavior, model, s.yaw, s.bhv, s.param)
            {
                if let Some(obj) = self.objects.get_mut(id) {
                    obj.room = room;
                }
                n += 1;
            }
        }
        n
    }

    /// Avanza un frame completo de partida interactiva (`no_std`, compartido por ESP32-S3 y PC):
    /// menú de pausa y selector de cursos, puertas/warps/cuadros/tuberías con recarga automática
    /// de objetos del área, pantalla de estrella recolectada, cierre de diálogos, cámara C y
    /// detección de efectos de sonido y persistencia.
    pub fn paso_interactivo(
        &mut self,
        input: &ControllerState,
        save: &mut crate::save::SaveSession,
        pause: &mut crate::menu::PauseMenu,
        course_complete: &mut Option<crate::level::course_complete::CourseCompleteScreen>,
        dialog_timer: &mut u16,
        archivo: Option<&rm64_assets::AssetArchive<'static>>,
    ) -> EventosFrame {
        let mut ev = EventosFrame::default();

        // 1. Pausa in-game y selector directo de cursos (`START`).
        if (pause.paused || input.just_pressed(crate::buttons::START))
            && !self.act_select.active
            && !self.dialog_box.active
        {
            if let Some((dest_nivel, dest_area, dest_nodo)) = pause.step_input(input) {
                self.entrar_en_area(dest_nivel, dest_area, archivo);
                self.colocar_a_mario(dest_nivel, dest_area, dest_nodo);
                self.camera
                    .snap_for_area(dest_nivel, dest_area, &self.mario);
                if let Some(course) = dest_nivel.course().filter(|c| c.is_main_course()) {
                    let c_idx = (course as usize).saturating_sub(1);
                    let flags = save.file().course_stars.get(c_idx).copied().unwrap_or(0);
                    let coins = save.file().coin_score(c_idx);
                    self.act_select.open_with_coins(course as u8, flags, coins);
                }
                ev.cambio_de_area = true;
                ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
            }
            if pause.paused {
                if save.is_dirty() {
                    ev.guardar_partida = true;
                }
                return ev;
            }
        }

        // 1b. Selector de estrella (`ActSelectMenu`: `COURSE 1..15`, `STAR 1..6`).
        if self.act_select.active {
            if let Some(act) = self.act_select.step_input(input) {
                let prev_act = self.level.curr_act;
                self.level.curr_act = act;
                if prev_act != act {
                    if let Some(a) = archivo {
                        self.poblar_area(a, self.level.level as u8, self.level.area_index);
                        self.quests.reset_for_area(
                            self.level.level,
                            self.level.area_index,
                            save.file(),
                        );
                    }
                }
                ev.sfx = Some(crate::audio::SoundEffect::MarioLetsAGo);
                ev.cambio_de_area = true;
            }
            return ev;
        }

        // 1c. Cuadro de diálogo paginado (`170` diálogos US) cuando está abierto en pantalla.
        if self.dialog_box.active {
            if input.just_pressed(crate::buttons::A | crate::buttons::B | crate::buttons::START) {
                if self.dialog_box.advance_page() {
                    self.mario.dialog_id = crate::dialog::DIALOG_NONE;
                    *dialog_timer = 0;
                }
                ev.sfx = Some(crate::audio::SoundEffect::Coin);
            }
            return ev;
        }

        // 1d. Apuntado en primera persona dentro de un cañón (`CameraMode::InsideCannon`).
        if let Some((cpos, mut cyaw, mut cpitch)) = self.cannon_aim {
            cyaw = cyaw.wrapping_sub(i16::from(input.stick_x) * 5);
            cpitch =
                (i32::from(cpitch) + i32::from(input.stick_y) * 4).clamp(0x0600, 0x3600) as i16;
            self.mario.pos = cpos;
            self.mario.vel = Vec3f::ZERO;
            self.mario.forward_vel = 0.0;
            self.mario.visible = false;
            self.camera.mode = crate::camera::CameraMode::InsideCannon {
                yaw: cyaw,
                pitch: cpitch,
            };
            self.camera.update(cpos, rm64_math::Angle(cyaw));

            if input.just_pressed(crate::buttons::A) {
                self.cannon_aim = None;
                self.mario.visible = true;
                self.mario.pos = cpos + Vec3f::new(0.0, 140.0, 0.0);
                self.mario.face_angle.0 = rm64_math::Angle(cyaw);
                let speed = 72.0;
                self.mario.forward_vel = speed * rm64_math::coss(cpitch);
                self.mario.vel.y = speed * rm64_math::sins(cpitch);
                if self.cap_state.is_wing_active() {
                    self.mario.set_action(crate::mario::caps::ids::FLYING);
                } else {
                    self.mario.set_action(crate::mario::actions::ACT_JUMP);
                }
                self.camera.mode = self.camera.area_default_mode;
                ev.sfx = Some(crate::audio::SoundEffect::CannonFire);
            } else if input.just_pressed(crate::buttons::Z | crate::buttons::B) {
                self.cannon_aim = None;
                self.mario.visible = true;
                self.mario.pos = cpos + Vec3f::new(0.0, 110.0, 0.0);
                self.camera.mode = self.camera.area_default_mode;
            } else {
                self.cannon_aim = Some((cpos, cyaw, cpitch));
            }
            self.frame += 1;
            return ev;
        }

        let prev_coins = self.mario.num_coins;
        let prev_stars = self.mario.num_stars;
        let prev_health = self.mario.health;
        let prev_action = self.mario.action;
        let nivel_prev = (self.level.level, self.level.area_index);

        // 2. Actualizar temporizadores de gorras especiales y cámara Lakitu antes del paso físico.
        self.camera.smooth_follow = true;
        self.cap_state.update();
        self.mario.metal_cap = self.cap_state.is_metal_active();
        self.mario.wing_cap = self.cap_state.is_wing_active();
        self.camera.apply_c_buttons(input);

        // Si Mario está en vuelo con Gorra Alada, avanzamos `caps::act_flying`; si hace un triple
        // salto con Gorra Alada activa, entra automáticamente en `FLYING` (`mario_actions_airborne.c`).
        if self.mario.action == crate::mario::caps::ids::FLYING {
            self.level
                .serve_warp(&mut self.mario, &mut self.level_surfaces);
            let grid = self
                .level_surfaces
                .grid()
                .con_dinamica(&self.colision_dinamica);
            self.mario.update_inputs(input, self.camera.yaw);
            self.mario.face_angle.0 .0 = self
                .mario
                .face_angle
                .0
                 .0
                .wrapping_sub((self.mario.stick_x * 10.0) as i16);
            self.mario.forward_vel = self.mario.forward_vel.clamp(24.0, 52.0);
            let next_act = crate::mario::caps::act_flying(&mut self.mario, &self.cap_state);
            if next_act != crate::mario::caps::ids::FLYING {
                self.mario.set_action(next_act);
            }
            let pitch = ((self.mario.vel.y * 260.0).clamp(-10_000.0, 10_000.0)) as i16;
            self.camera.mode = crate::camera::CameraMode::BehindMario { pitch };
            self.camera
                .update_with_collision(self.mario.pos, self.mario.face_angle.0, &grid);
            self.objects.step(&grid, self.mario.pos, &mut self.rng);
            self.frame += 1;
        } else {
            self.camera.sync_submerged_mode(&self.mario);
            // 3. Paso determinista del motor (sirve `pending_warp` al principio del frame).
            self.paso(input, save.file());
            if self.cap_state.is_wing_active()
                && self.mario.action == crate::mario::actions::ACT_TRIPLE_JUMP
                && self.mario.vel.y > 20.0
            {
                self.mario.forward_vel = self.mario.forward_vel.max(34.0);
                self.mario.set_action(crate::mario::caps::ids::FLYING);
                ev.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
            }
        }

        // Actualizar habitación activa (`room.inc.c`) a partir del suelo que pisa Mario.
        if let Some(r) = self
            .mario
            .floor
            .and_then(|s| self.level_surfaces.surface_room(s))
            .filter(|&r| r > 0)
        {
            self.level.current_room = r;
        }

        // Si `serve_warp` acaba de cambiar de nivel o área (p. ej. puertas del Castillo, salida
        // con Estrella o muerte), repoblamos los objetos del área nueva.
        if (self.level.level, self.level.area_index) != nivel_prev {
            self.red_coins = 0;
            self.hundred_coin_spawned = false;
            self.cannon_aim = None;
            self.quests
                .reset_for_area(self.level.level, self.level.area_index, save.file());
            if let Some(a) = archivo {
                self.poblar_area(a, self.level.level as u8, self.level.area_index);
            } else {
                self.objects = ObjectPool::VACIO;
            }
            self.camera
                .snap_for_area(self.level.level, self.level.area_index, &self.mario);
            ev.cambio_de_area = true;
        }

        // 3b. Interacciones de mundo de las 120 estrellas (monedas, bloques `!`, gorras, cañones,
        //     carteles/Toads/MIPS y jefes).
        let world_ev = self.objects.process_world_gameplay(
            &mut self.mario,
            input,
            save.file(),
            self.level.level,
            self.red_coins,
            self.cap_state.is_metal_active(),
        );
        self.red_coins = self.red_coins.saturating_add(world_ev.red_coins_added);
        if let Some((cap_kind, frames)) = world_ev.granted_cap {
            match cap_kind {
                0 => self.cap_state.wing_timer = frames,
                1 => self.cap_state.metal_timer = frames,
                _ => self.cap_state.vanish_timer = frames,
            }
        }
        if world_ev.unlocked_save_flags != 0 {
            save.apply_flags(world_ev.unlocked_save_flags, 0);
            ev.guardar_partida = true;
        }
        if let Some(dlg_id) = world_ev.opened_dialog {
            self.dialog_box.open_from_archive(dlg_id, archivo);
        }
        if let Some((c_idx, cyaw)) = world_ev.entered_cannon {
            if let Some(cobj) = self.objects.get(ObjectId(c_idx)) {
                self.cannon_aim = Some((cobj.pos, cyaw, 0x1800));
                ev.sfx = Some(crate::audio::SoundEffect::DoorOpen);
            }
        }
        if let Some(s) = world_ev.sfx {
            ev.sfx = Some(s);
        }

        // 3c. Misiones específicas de curso (carreras, cronómetro PSS, cofres 1..4, WDW, Tuxie, Yoshi 120*).
        let quest_ev = self.quests.step_quests(
            self.level.level,
            self.level.area_index,
            self.frame,
            &mut self.mario,
            input,
            save.file(),
            &mut self.objects,
        );
        if quest_ev.set_save_flags != 0 || quest_ev.clear_save_flags != 0 {
            save.apply_flags(quest_ev.set_save_flags, quest_ev.clear_save_flags);
            ev.guardar_partida = true;
        }
        if let Some(dlg_id) = quest_ev.opened_dialog {
            self.dialog_box.open_from_archive(dlg_id, archivo);
        }
        if let Some((pl, pa, pn)) = quest_ev.area_pipe_warp {
            self.entrar_en_area(pl, pa, archivo);
            self.quests.reset_for_area(pl, pa, save.file());
            self.colocar_a_mario(pl, pa, pn);
            self.camera.snap_for_area(pl, pa, &self.mario);
            ev.cambio_de_area = true;
        }
        if let Some(s) = quest_ev.sfx {
            ev.sfx = Some(s);
        }
        if let Some(m) = quest_ev.music_override {
            ev.music_override = Some(m);
        }

        // Escalera Infinita del 3.er piso del Castillo (`check_instant_warp`, `level_update.c:534`):
        // con `< 70` estrellas, pisar `SURFACE_INSTANT_WARP_1B..=1E` devuelve a Mario escalones abajo
        // de forma continua y activa la música ilusoria de Shepard (`MusicTrack::EndlessStairs`).
        if self.level.level == crate::level::LevelId::CastleInside
            && save.file().total_stars() < 70
            && self
                .mario
                .floor
                .and_then(|s| self.level_surfaces.surface_type_raw(s))
                .is_some_and(|t| (0x1B..=0x1E).contains(&t))
        {
            self.mario.pos.y -= 205.0;
            self.mario.pos.z += 410.0;
            self.camera.pos.y -= 205.0;
            self.camera.pos.z += 410.0;
            self.camera.visual_pos_y -= 205.0;
            self.camera.focus.y -= 205.0;
            self.camera.focus.z += 410.0;
            ev.music_override = Some(crate::audio::MusicTrack::EndlessStairs);
        }

        // Actualizar animación vertical del medidor `POWER` y onda 3D de cuadros cercanos.
        self.power_meter_y = crate::hud::HudState::animate_power_meter_y(
            self.power_meter_y,
            &self.mario,
            &mut self.power_full_timer,
        );
        let cerca_cuadro = self
            .mario
            .wall
            .and_then(|s| self.level_surfaces.surface_type_raw(s))
            .is_some_and(|t| (0xD3..=0xFD).contains(&t));
        self.painting_ripple
            .step(self.level.level, cerca_cuadro, self.mario.forward_vel.abs());

        // Detectar Game Over cuando Mario pierde su última vida (`num_lives < 0`).
        if self.mario.num_lives < 0 && self.mario.health <= 0xFF {
            self.mario.num_lives = 4;
            self.mario.health = crate::mario::health::MAX_HEALTH;
            ev.game_over = true;
        }

        // Estrella de las 100 monedas en cualquiera de los 15 cursos principales.
        if !self.hundred_coin_spawned
            && self.mario.num_coins >= 100
            && self.level.course_id.is_main_course()
        {
            self.hundred_coin_spawned = true;
            self.objects
                .spawn_power_star(self.mario.pos + Vec3f::new(0.0, 220.0, 0.0), 6);
            ev.sfx = Some(crate::audio::SoundEffect::Star);
        }

        // Victoria final sobre Bowser 3: activar la secuencia final completa + gira de créditos + cake.png.
        if world_ev.grand_star_victory {
            ev.victoria_estrella_gigante = true;
            ev.guardar_partida = true;
        }

        // 4. Pantalla de curso completado tras recoger una estrella.
        if self.mario.action == crate::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG
            && course_complete.is_none()
        {
            *course_complete = Some(crate::level::course_complete::CourseCompleteScreen::new());
            self.mario.save_option = crate::level::menu::MenuOption::None;
        }
        if let Some(pantalla) = course_complete.as_mut() {
            let confirmar = input.buttons
                & (crate::buttons::A | crate::buttons::START | crate::buttons::B)
                != 0;
            let salida = pantalla.step(
                i32::from(self.mario.num_coins),
                i16::from(input.stick_y),
                confirmar,
            );
            self.mario.num_lives = self
                .mario
                .num_lives
                .saturating_add(salida.lives_gained as i8);
            if salida.chosen != crate::level::menu::MenuOption::None {
                self.mario.save_option = salida.chosen;
                *course_complete = None;
            }
        }

        // 5. Drenar `mario.requests` (apertura de puertas, banderas de estrellas/llaves, warps).
        let pedidos = self.mario.requests.take();
        if let Some(bandera) = pedidos.door_open {
            self.objects.request_door_open(bandera);
        }
        save.apply_flags(pedidos.set_flags, pedidos.clear_flags);
        if let Some(peticion) = pedidos.save {
            ev.guardar_partida |= peticion.write;
        }
        if pedidos.warp.is_some() {
            self.level.pending_warp = pedidos.warp;
        }
        self.objects.refresh_used_door(&mut self.mario);

        // 6. Mostrar diálogos automáticos del motor (bienvenida al Castillo, puertas de estrella o
        //    llaves de Bowser) en `DialogBox` paginado cuando hay blob disponible.
        if self.mario.dialog_id != crate::dialog::DIALOG_NONE && !self.dialog_box.active {
            if archivo.and_then(|a| a.dialogs()).is_some() {
                self.dialog_box
                    .open_from_archive(self.mario.dialog_id as u16, archivo);
            } else {
                *dialog_timer = dialog_timer.saturating_add(1);
                if input.just_pressed(crate::buttons::A | crate::buttons::B) || *dialog_timer >= 75
                {
                    self.mario.dialog_id = crate::dialog::DIALOG_NONE;
                    *dialog_timer = 0;
                }
            }
        } else if self.mario.dialog_id == crate::dialog::DIALOG_NONE {
            *dialog_timer = 0;
        }

        // 7. Entrar en los cuadros del Castillo (`SURFACE_PAINTING_WARP_D3..FC` / `0xFD`) o en
        //    tuberías y puntos de warp (`bhvWarpPipe`, `bhvWarp`, `bhvFadingWarp`).
        if self.level.pending_warp.is_none() && !self.mario.warp.is_pending() {
            let surf_cuadro = self
                .mario
                .wall
                .and_then(|s| self.level_surfaces.surface_type_raw(s))
                .filter(|t| (0xD3..=0xFD).contains(t))
                .or_else(|| {
                    self.mario
                        .floor
                        .and_then(|s| self.level_surfaces.surface_type_raw(s))
                        .filter(|t| (0xD3..=0xFD).contains(t))
                });

            if let Some((dest_l, dest_a, dest_n)) =
                surf_cuadro.and_then(|t| self.level.resolve_painting_surface(t))
            {
                self.entrar_en_area(dest_l, dest_a, archivo);
                self.colocar_a_mario(dest_l, dest_a, dest_n);
                self.camera.snap_for_area(dest_l, dest_a, &self.mario);
                if let Some(course) = dest_l.course().filter(|c| c.is_main_course()) {
                    let c_idx = (course as usize).saturating_sub(1);
                    let flags = save.file().course_stars.get(c_idx).copied().unwrap_or(0);
                    let coins = save.file().coin_score(c_idx);
                    self.act_select.open_with_coins(course as u8, flags, coins);
                }
                ev.cambio_de_area = true;
                ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
            } else if let Some(node_id) = self.objects.find_touched_warp_node(&self.mario) {
                let mut w = crate::level::warp::DelayedWarp::default();
                w.trigger(crate::level::warp::WarpOp::Teleport, self.mario.num_lives);
                w.node = crate::level::warp::WarpNode::Id(node_id);
                if let Some(dest) = self.level.resolve_warp(&w) {
                    if !(dest.level == self.level.level as u8 && dest.area == self.level.area_index)
                    {
                        self.level.pending_warp = Some(w);
                        ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
                    }
                }
            }
        }

        // 8. Sincronizar estrellas y récords de monedas con `SaveSession` y disparar SFX reactivos.
        //    El récord de monedas marca `SaveSession` como sucia en RAM sin bloquear el fotograma
        //    con escrituras en flash SPI NOR en pleno salto; se vuelca al pausar, cambiar de área,
        //    activar interruptores o recoger estrellas.
        if self.mario.num_coins > prev_coins {
            if let Some(course) = self.level.level.course() {
                if course.is_main_course() {
                    let c_idx = (course as usize).saturating_sub(1);
                    let coins = self.mario.num_coins.clamp(0, 255) as u8;
                    let _ = save.record_coin_score(c_idx, coins);
                }
            }
        }
        if (ev.cambio_de_area || ev.game_over) && save.is_dirty() {
            ev.guardar_partida = true;
        }
        if self.mario.num_stars > prev_stars {
            if let Some(course) = self.level.level.course() {
                if course as usize > 0 {
                    let c_idx = (course as usize).saturating_sub(1);
                    let star_idx = usize::from(
                        world_ev
                            .collected_star_slot
                            .unwrap_or_else(|| self.level.curr_act.saturating_sub(1))
                            .min(6),
                    );
                    save.collect_star(c_idx, star_idx);
                    self.mario.num_stars = i16::from(save.file().total_stars());
                }
            }
            ev.guardar_partida = true;
            ev.sfx = Some(crate::audio::SoundEffect::Star);
        } else if ev.sfx.is_none() {
            if self.mario.num_coins > prev_coins {
                ev.sfx = Some(crate::audio::SoundEffect::Coin);
            } else if self.mario.health + 0x80 < prev_health {
                ev.sfx = Some(crate::audio::SoundEffect::MarioDamage);
            } else if self.mario.action != prev_action
                && (self.mario.action & crate::mario::actions::ACT_GROUP_MASK)
                    == crate::mario::actions::ACT_GROUP_AIRBORNE
                && self.mario.vel.y > 18.0
            {
                ev.sfx = if self.mario.action == crate::mario::actions::ACT_TRIPLE_JUMP
                    || self.mario.action == crate::mario::actions::ACT_LONG_JUMP
                {
                    Some(crate::audio::SoundEffect::MarioYahoo)
                } else {
                    Some(crate::audio::SoundEffect::MarioJump)
                };
            } else if self.mario.take_step_sfx() {
                ev.sfx = Some(crate::audio::SoundEffect::MarioStep);
            }
        }
        let _ = self.mario.take_step_sfx();

        ev
    }

    /// Dibuja la geometría de colisión del área activa.
    ///
    /// # Por qué se dibuja la colisión y no las mallas
    ///
    /// Las mallas de render viven en `assets.bin`, dos megabytes que **no están en la placa**: no
    /// hay código que los cargue ni sitio decidido en la flash. La colisión sí está, compilada
    /// dentro del binario (`rm64_assets::collision`), así que es lo único con lo que hoy se puede
    /// enseñar el mundo de verdad.
    ///
    /// # Y no es lo mismo que el juego
    ///
    /// La forma de colisión de un área **no es** su forma visual. Falta todo el decorado que no
    /// choca —árboles, cielo, carteles— y sobra lo que choca y no se ve: paredes de cámara,
    /// planos de muerte, superficies intangibles. Un color por tipo de superficie deja ver la
    /// diferencia en vez de disimularla.
    ///
    /// Devuelve cuántos triángulos se enviaron. Si son menos que los del área, el resto no cupo
    /// en la lista del renderizador y **eso hay que mirarlo**: son agujeros en el mundo.
    pub fn dibuja_colision<R: FnMut(&[rm64_assets::Vertex; 3], u16)>(
        &self,
        nivel: crate::level::LevelId,
        area: u8,
        mut emitir: R,
    ) -> usize {
        let Some(carpeta) = nivel.folder() else {
            return 0;
        };
        let Some(geo) = rm64_assets::collision::area_geometry(carpeta, area) else {
            return 0;
        };

        let mut n = 0;
        let mut i = 0;
        while let Some((v1, v2, v3, tipo)) = geo.tri_vertices(i) {
            let vert = |p: [i16; 3]| rm64_assets::Vertex {
                pos: p,
                ..rm64_assets::Vertex::default()
            };
            emitir(&[vert(v1), vert(v2), vert(v3)], color_de_superficie(tipo));
            n += 1;
            i += 1;
        }
        n
    }

    /// Coloca a Mario en uno de los puntos de aparición del área.
    ///
    /// Devuelve si lo consiguió. Un área de la referencia **no está centrada en el origen** —el
    /// suelo de Jolly Roger Bay empieza a mil unidades de altura y el de la Rampa Secreta a seis
    /// mil—, así que dejarlo en `(0, 0, 0)` lo mete dentro de una pared o lo deja cayendo.
    pub fn colocar_a_mario(&mut self, nivel: crate::level::LevelId, area: u8, nodo: u8) -> bool {
        let Some(punto) = rm64_assets::warps::spawn_point(nivel as u8, area, nodo) else {
            return false;
        };

        let carpeta = nivel.folder().unwrap_or("");
        let grid = self.level_surfaces.grid();
        self.mario.place_at_spawn(&punto, 0, &grid, |x, z| {
            rm64_assets::collision::find_water_level(carpeta, area, x, z)
        })
    }

    /// Coloca a Mario exactamente en el `MARIO_POS(area, yaw, x, y, z)` declarado al final de
    /// `levels/*/script.c` (`init_level`, `level_update.c:1174-1182`, usado por las 7 demos N64).
    pub fn colocar_a_mario_inicio(&mut self, nivel: crate::level::LevelId) -> bool {
        let Some(inicio) = rm64_assets::warps::mario_start_pos(nivel as u8) else {
            return false;
        };
        let punto = rm64_assets::warps::SpawnPointData {
            pos: inicio.pos,
            yaw: inicio.yaw,
            // `MARIO_SPAWN_IDLE` (`0x02`) coloca coordenadas exactas `(x, y, z)` sin el desplazamiento
            // `+300` de `DOOR_WARP` (`0x01`) ni la caída girando de `SPIN_AIRBORNE`.
            spawn_type: 0x02,
        };
        let carpeta = nivel.folder().unwrap_or("");
        let grid = self.level_surfaces.grid();
        self.mario.place_at_spawn(&punto, 0, &grid, |x, z| {
            rm64_assets::collision::find_water_level(carpeta, inicio.area, x, z)
        })
    }

    /// Aplica los 4 remolinos y chorros de agua (`WHIRLPOOL`) declarados por los scripts de nivel
    /// de SM64 (`level_script.c:564-580`, `mario_actions_submerged.c:131-178`).
    fn aplicar_remolinos_del_area(
        level: crate::level::LevelId,
        area_index: u8,
        curr_act: u8,
        beat_bowser2: bool,
        mario: &mut MarioState,
        grid: &crate::collision::SpatialCollisionGrid<'_>,
    ) {
        use crate::level::LevelId as L;

        let mut sources: [(Vec3f, f32); 2] = [(Vec3f::ZERO, 0.0); 2];
        let count = match (level, area_index) {
            // `jrb/script.c`: `WHIRLPOOL(0, 3, 4979, -5222, 2482, -30)` -> `unk3 == 3` => `gCurrActNum >= 2`.
            (L::Jrb, 1) if curr_act >= 2 => {
                sources[0] = (Vec3f::new(4979.0, -5222.0, 2482.0), -30.0);
                1
            }
            (L::Ddd, 1) => {
                sources[0] = (Vec3f::new(-3174.0, -4915.0, 102.0), 20.0);
                1
            }
            (L::Ddd, 2) => {
                sources[0] = (Vec3f::new(3355.0, -3575.0, -515.0), -30.0);
                // `ddd/script.c:93`: `WHIRLPOOL(1, 2, ...)` -> `unk3 == 2` => `beatBowser2`
                // (`SAVE_FLAG_HAVE_KEY_2 | SAVE_FLAG_UNLOCKED_UPSTAIRS_DOOR`).
                if beat_bowser2 {
                    sources[1] = (Vec3f::new(3917.0, -2040.0, -6041.0), 50.0);
                    2
                } else {
                    1
                }
            }
            _ => return,
        };

        let mut disp = Vec3f::ZERO;
        for &(wpos, wstrength) in &sources[..count] {
            let dx = wpos.x - mario.pos.x;
            let dy = wpos.y - mario.pos.y;
            let dz = wpos.z - mario.pos.z;
            let lateral = libm::sqrtf(dx * dx + dz * dz);
            let distance = libm::sqrtf(lateral * lateral + dy * dy);

            let radius = if level == L::Ddd && area_index == 2 && wstrength >= 0.0 {
                4000.0
            } else {
                2000.0
            };
            let strength = if wstrength >= 0.0 {
                if (26.0..radius).contains(&distance) {
                    wstrength * (1.0 - distance / radius)
                } else {
                    0.0
                }
            } else if distance < 2000.0 {
                wstrength * (1.0 - distance / 2000.0)
            } else {
                0.0
            };
            if strength == 0.0 {
                continue;
            }

            let pitch = rm64_math::atan2s(lateral, dy);
            let swirl = ((8192.0 * 1000.0) / (distance + 1000.0)) as i16;
            let yaw = rm64_math::atan2s(dz, dx).wrapping_sub(swirl);
            disp.x += strength * rm64_math::coss(pitch) * rm64_math::sins(yaw);
            disp.y += strength * rm64_math::sins(pitch);
            disp.z += strength * rm64_math::coss(pitch) * rm64_math::coss(yaw);
        }

        if disp != Vec3f::ZERO {
            let mut next = mario.pos + disp;
            let surface_cap = mario.water_level - 80.0;
            if next.y > surface_cap {
                next.y = surface_cap;
            }
            let wall = grid.find_wall_collisions(next, 10.0, 110.0);
            next.x = wall.pos.x;
            next.z = wall.pos.z;
            if let Some(f) = grid.find_floor(next) {
                if next.y < f.height {
                    next.y = f.height;
                }
            }
            mario.pos = next;
        }
    }
}
