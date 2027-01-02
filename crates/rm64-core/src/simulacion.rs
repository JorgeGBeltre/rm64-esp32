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

/// Cuadros de elevación y amartillado del tubo del cañón antes de habilitar el disparo (`cannon.inc.c:39-90`).
pub const CANNON_RISE_FRAMES: u8 = 24;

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
    /// Estado de apuntado dentro de un cañón `(pos_cañon, base_yaw, input_yaw, pitch, rise_timer)`.
    pub cannon_aim: Option<(Vec3f, i16, i16, i16, u8)>,
    /// Inmersión activa de 77 cuadros en una pintura del Castillo `(dest_level, dest_area, dest_node, frames_restantes)`
    /// (`initiate_painting_warp`, `level_update.c:665-678`).
    pub pending_painting_warp: Option<(crate::level::LevelId, u8, u8, u8)>,
    /// Antirrebote `sJustTeleported` (`interaction.c:861, 1815`) para no reentrar en `bhvFadingWarp`.
    pub just_teleported: bool,
    /// Si la música actual fue reemplazada por `EndlessStairs` en la Escalera Infinita (`MUS-09`).
    pub endless_stairs_music_active: bool,
    /// Música especial activa de gorra (`Wing`/`Vanish`/`Metal`) o caparazón (`#39` `MUS-05`).
    pub active_special_music: Option<crate::audio::MusicTrack>,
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
    /// Sonido puntual primario (el de mayor prioridad) a reproducir en este frame.
    pub sfx: Option<crate::audio::SoundEffect>,
    /// Hasta 4 efectos de sonido adicionales disparados simultáneamente en este frame (`SFX-01`).
    pub extra_sfx: [Option<crate::audio::SoundEffect>; 4],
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
    /// Si el jugador eligió `SAVE & QUIT` tras recoger una estrella (`MEN-03`).
    pub volver_a_titulo: bool,
}

impl EventosFrame {
    /// Añade un efecto de sonido al fotograma sin pisar los anteriores (`SFX-01`), conservando en
    /// `self.sfx` el de mayor prioridad para herramientas que inspeccionan un solo canal.
    pub fn push_sfx(&mut self, nuevo: crate::audio::SoundEffect) {
        let Some(actual) = self.sfx else {
            self.sfx = Some(nuevo);
            return;
        };
        if actual == nuevo || self.extra_sfx.contains(&Some(nuevo)) {
            return;
        }
        let desplazar = if nuevo.priority() > actual.priority() {
            self.sfx = Some(nuevo);
            actual
        } else {
            nuevo
        };
        if let Some(slot) = self.extra_sfx.iter_mut().find(|s| s.is_none()) {
            *slot = Some(desplazar);
        } else {
            let mut min_i = 0;
            let mut min_p = self.extra_sfx[0].map_or(0, crate::audio::SoundEffect::priority);
            for (i, s) in self.extra_sfx.iter().enumerate().skip(1) {
                let p = s.map_or(0, crate::audio::SoundEffect::priority);
                if p < min_p {
                    min_p = p;
                    min_i = i;
                }
            }
            if desplazar.priority() >= min_p {
                self.extra_sfx[min_i] = Some(desplazar);
            }
        }
    }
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
            pending_painting_warp: None,
            just_teleported: false,
            endless_stairs_music_active: false,
            active_special_music: None,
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
        let nivel_antes = (self.level.level, self.level.area_index);
        if let Some(dest) = self
            .level
            .serve_warp(&mut self.mario, &mut self.level_surfaces)
        {
            // `MAE-09` (`level_update.c:367`): limpiar la plataforma del área/destino anterior
            // antes de `arrastra_a_mario` para no desplazar a Mario con un objeto de otro mapa.
            self.plataforma_de_mario = None;
            if (self.level.level, self.level.area_index) != nivel_antes {
                self.level.apply_save_environment(partida);
                self.aplicar_gorra_inicial_de_nivel();
            }
            if dest.kind == crate::level::area::WarpType::SameArea
                && self.mario.action == crate::level::spawn::ids::ACT_WARP_DOOR_SPAWN
            {
                self.objects.bind_nearest_door_for_spawn(&mut self.mario);
            }
        }

        self.objects
            .cargar_colisiones(&mut self.colision_dinamica, self.mario.pos);

        let grid = self
            .level_surfaces
            .grid()
            .con_dinamica(&self.colision_dinamica)
            .con_gorra_invisible(self.cap_state.is_vanish_active());

        plataforma::arrastra_a_mario(
            &self.objects,
            self.plataforma_de_mario,
            &mut self.mario.pos,
            &mut self.mario.face_angle.0 .0,
        );

        if self.level.water_box_count > 0 {
            self.mario.env_water_level = Some(
                self.level
                    .find_water_level(self.mario.pos.x, self.mario.pos.z),
            );
            self.mario.env_gas_level = Some(
                self.level
                    .find_gas_level(self.mario.pos.x, self.mario.pos.z),
            );
        } else {
            self.mario.env_water_level = None;
            self.mario.env_gas_level = None;
        }

        self.mario.update_inputs(input, self.camera.yaw);
        if matches!(self.camera.mode, crate::camera::CameraMode::FirstPerson) {
            if (self.mario.action & crate::mario::actions::ACT_FLAG_ALLOW_FIRST_PERSON) != 0 {
                self.mario.input |= crate::mario::stationary::input_flags::FIRST_PERSON;
            } else {
                self.camera.mode = self.camera.area_default_mode;
                self.camera.manual_pitch = 0;
                self.camera.manual_yaw = 0;
            }
        }
        self.mario.step(&grid);
        if self.level.water_box_count > 0 {
            self.mario.env_water_level = Some(
                self.level
                    .find_water_level(self.mario.pos.x, self.mario.pos.z),
            );
            self.mario.water_level = self.mario.env_water_level.unwrap_or(self.mario.water_level);
        }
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
            .and_then(|s| grid.surface_room(s))
            .filter(|&r| r > 0)
        {
            self.level.current_room = r;
        }
        if self.camera.smooth_follow && self.level.level == crate::level::LevelId::Wf {
            let mut whomp_boss = None;
            for obj in self.objects.active_objects() {
                if rm64_assets::behaviors::BEHAVIORS
                    .get(obj.bhv as usize)
                    .is_some_and(|(nm, _)| *nm == "bhvWhompKingBoss")
                    && matches!(obj.state, crate::objects::ObjectState::Script(sc) if sc.action >= 1)
                    && self.mario.pos.y >= obj.home.y - 300.0
                {
                    whomp_boss = Some(obj.pos);
                    break;
                }
            }
            if let Some(bpos) = whomp_boss {
                self.camera.mode = crate::camera::CameraMode::BossFight { boss_pos: bpos };
            } else if matches!(
                self.camera.mode,
                crate::camera::CameraMode::BossFight { .. }
            ) {
                self.camera.mode = self.camera.area_default_mode;
            }
        }
        if matches!(
            self.camera.mode,
            crate::camera::CameraMode::BossFight { .. }
        ) {
            let mut boss_pos = Vec3f::ZERO;
            for obj in self.objects.active_objects() {
                if rm64_assets::behaviors::BEHAVIORS
                    .get(obj.bhv as usize)
                    .is_some_and(|(nm, _)| matches!(*nm, "bhvBowser" | "bhvWhompKingBoss"))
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
        if let Some(bandera) = self.mario.requests.door_open.take() {
            self.objects
                .request_door_open_for(bandera, self.mario.used_door);
        }
        self.objects.step_with_env(
            &grid,
            self.mario.pos,
            self.plataforma_de_mario,
            Some(&self.level),
            &mut self.rng,
        );
        self.objects
            .process_mario_interactions(&mut self.mario, &mut self.rng);
        self.objects
            .process_door_interactions(&mut self.mario, partida);
        self.objects.refresh_used_door(&mut self.mario);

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
        self.entrar_en_area_con_partida(nivel, area, &crate::save::SaveFile::default(), archivo)
    }

    /// Igual que [`Self::entrar_en_area`], poblando los objetos con el estado persistente de `partida`.
    pub fn entrar_en_area_con_partida(
        &mut self,
        nivel: crate::level::LevelId,
        area: u8,
        partida: &crate::save::SaveFile,
        archivo: Option<&rm64_assets::AssetArchive<'static>>,
    ) -> (usize, usize) {
        let keep_thi = self.level.thi_water_drained && nivel == crate::level::LevelId::Thi;
        let keep_paint_y = self.level.painting_entry_y;
        let keep_act = if self.level.level == nivel {
            self.level.curr_act.clamp(1, 6)
        } else {
            1
        };
        self.level = ActiveLevel::new(nivel);
        self.level.thi_water_drained = keep_thi;
        self.level.painting_entry_y = keep_paint_y;
        self.level.enter_area(nivel, area);
        self.level.curr_act = keep_act;
        self.level.apply_save_environment(partida);
        self.plataforma_de_mario = None;
        self.red_coins = 0;
        self.hundred_coin_spawned = false;
        self.cannon_aim = None;
        self.pending_painting_warp = None;
        self.just_teleported = false;
        self.endless_stairs_music_active = false;
        self.active_special_music = None;
        self.dialog_box.close();
        self.mario.dialog_id = crate::dialog::DIALOG_NONE;
        self.quests.reset_for_area(nivel, area, partida);

        let superficies = match nivel.folder() {
            Some(carpeta) => self.level_surfaces.load_area(carpeta, area),
            None => 0,
        };

        self.level.inform_mario(&mut self.mario);
        self.aplicar_gorra_inicial_de_nivel();

        let objetos = archivo.map_or(0, |a| {
            self.poblar_area_con_partida(a, nivel as u8, area, partida)
        });
        (superficies, objetos)
    }

    /// Equipa automáticamente la gorra especial al entrar en cualquiera de los 3 niveles de gorra
    /// (`set_mario_initial_cap_powerup`, `src/game/level_update.c:285-305`, `NIV-09`):
    /// `TotWC -> Wing Cap (1200 frames)`, `CotMC -> Metal Cap (600 frames)`, `VCutM -> Vanish Cap (600 frames)`.
    pub fn aplicar_gorra_inicial_de_nivel(&mut self) {
        use crate::level::LevelId;
        match self.level.level {
            LevelId::Totwc => {
                self.cap_state = crate::mario::caps::CapState {
                    wing_timer: 1_200,
                    metal_timer: 0,
                    vanish_timer: 0,
                };
                self.mario.wing_cap = true;
                self.mario.metal_cap = false;
                self.mario.cap_on_head = true;
            }
            LevelId::Cotmc => {
                self.cap_state = crate::mario::caps::CapState {
                    wing_timer: 0,
                    metal_timer: 600,
                    vanish_timer: 0,
                };
                self.mario.wing_cap = false;
                self.mario.metal_cap = true;
                self.mario.cap_on_head = true;
            }
            LevelId::Vcutm => {
                self.cap_state = crate::mario::caps::CapState {
                    wing_timer: 0,
                    metal_timer: 0,
                    vanish_timer: 600,
                };
                self.mario.wing_cap = false;
                self.mario.metal_cap = false;
                self.mario.cap_on_head = true;
            }
            _ => {
                // `init_mario` (`mario.c:1814`, `CAJ-16`): limpiar gorras temporales al entrar en
                // cualquier área normal para no arrastrar `Vanish`/`Metal`/`Wing` entre niveles.
                self.cap_state = crate::mario::caps::CapState::default();
                self.mario.wing_cap = false;
                self.mario.metal_cap = false;
            }
        }
    }

    /// Música prioritaria de Gorra Metálica (`0x0F`), Gorra Alada/Invisible o Caparazón (`0x0E`)
    /// cuando está activa (`play_cap_music` / `play_shell_music`, `#39` `MUS-05`).
    #[must_use]
    pub fn active_cap_or_shell_music(&self) -> Option<crate::audio::MusicTrack> {
        if self.cap_state.is_metal_active() {
            Some(crate::audio::MusicTrack::MetalCapTheme)
        } else if self.cap_state.is_wing_active()
            || self.cap_state.is_vanish_active()
            || (self.mario.riding_shell && self.mario.va_en_caparazon())
        {
            Some(crate::audio::MusicTrack::PowerCapTheme)
        } else {
            None
        }
    }

    /// Pista musical efectiva del área actual, priorizando gorras/caparazón sobre `for_area`.
    #[must_use]
    pub fn effective_area_music(&self) -> crate::audio::MusicTrack {
        self.active_cap_or_shell_music().unwrap_or_else(|| {
            crate::audio::MusicTrack::for_area(self.level.level, self.level.area_index)
        })
    }

    /// Aplica el acto confirmado en la sala `Star Select` tanto por mando como por toque táctil
    /// (`FIR-02`, `MEN-06`), repoblando los `OBJECT_WITH_ACTS` y reiniciando `QuestTracker`.
    pub fn confirmar_acto_seleccionado(
        &mut self,
        act: u8,
        save_file: &crate::save::SaveFile,
        archivo: Option<&rm64_assets::AssetArchive<'static>>,
    ) {
        let prev_act = self.level.curr_act;
        self.level.curr_act = act.clamp(1, 6);
        self.quests
            .reset_for_area(self.level.level, self.level.area_index, save_file);
        if prev_act != self.level.curr_act {
            if let Some(a) = archivo {
                self.poblar_area_con_partida(
                    a,
                    self.level.level as u8,
                    self.level.area_index,
                    save_file,
                );
            }
        }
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
        self.poblar_area_con_partida(archivo, nivel, area, &crate::save::SaveFile::default())
    }

    /// Igual que [`Self::poblar_area`], aplicando además el estado persistente de `save_file`
    /// (`CAJ-03` cañones desbloqueados, `ES4-02` interruptores de gorra) y expandiendo los
    /// gestores compuestos (`bhvCheckerboardElevatorGroup`, `bhvHauntedBookshelfManager`,
    /// `bhvGoombaTripletSpawner`, `bhvBigBullyWithMinions`, `bhvPyramidTop`, `bhvDorrie`).
    pub fn poblar_area_con_partida(
        &mut self,
        archivo: &rm64_assets::AssetArchive<'static>,
        nivel: u8,
        area: u8,
        save_file: &crate::save::SaveFile,
    ) -> usize {
        self.objects = ObjectPool::VACIO;
        self.objects.reloj = crate::objects::reloj::Reloj::nuevo(self.quests.ttc_speed);
        let grid = self.level_surfaces.grid();
        let act_bit = 1_u8 << self.level.curr_act.clamp(1, 6).saturating_sub(1);
        let cannon_open = self
            .level
            .level
            .course()
            .filter(|c| (*c as usize) > 0)
            .is_some_and(|c| save_file.is_cannon_unlocked((c as usize) - 1));
        let bhv_idx_of = |target: &str| -> Option<u16> {
            rm64_assets::behaviors::BEHAVIORS
                .binary_search_by_key(&target, |(nm, _)| *nm)
                .ok()
                .map(|i| i as u16)
        };
        let mut n: usize = 0;
        for s in archivo.spawns_de(nivel, area) {
            // `OBJECT_WITH_ACTS` (`level_script.c:level_cmd_init_object`): `acts == 0` (o `ALL_ACTS`)
            // instancia en cualquier estrella; de lo contrario exige que el bit del acto activo esté presente.
            if s.acts != 0 && s.acts != 0x1F && s.acts != 0x3F && (s.acts & act_bit) == 0 {
                continue;
            }
            let mut pos = Vec3f::new(
                f32::from(s.pos[0]),
                f32::from(s.pos[1]),
                f32::from(s.pos[2]),
            );
            let behavior = crate::objects::BehaviorType::from_u8(s.behavior);
            let (bhv_name, bhv_meta) = rm64_assets::behaviors::BEHAVIORS
                .get(s.bhv as usize)
                .map_or(("", None), |(nm, b)| (*nm, Some(b)));
            let beat_bowser2 = (save_file.flags
                & (crate::objects::door_interact::save_flags::HAVE_KEY_2
                    | crate::objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR))
                != 0;
            let total_stars = save_file.total_stars();
            // `ddd_sub.inc.c:3-7`, `ddd/script.c:37` (`bhvBowserSubDoor`), `ddd_pole.inc.c:3-10`,
            // `mario_misc.c:180-218` (`bhvToadMessage`), `mips.inc.c:10-32` (`bhvMips`) & `yoshi.inc.c:60`:
            let raw_toad_dlg = if s.bhv_params != 0 {
                ((s.bhv_params >> 24) & 0xFF) as u8
            } else {
                s.param
            };
            let toad_missing_stars = bhv_name == "bhvToadMessage"
                && ((raw_toad_dlg == 82 && total_stars < 12)
                    || (raw_toad_dlg == 76 && total_stars < 25)
                    || (raw_toad_dlg == 83 && total_stars < 35));
            let mips_variant: Option<u8> = if bhv_name == "bhvMips" {
                if total_stars >= 15 && (save_file.flags & (1 << 27)) == 0 {
                    Some(0)
                } else if total_stars >= 50 && (save_file.flags & (1 << 28)) == 0 {
                    Some(1)
                } else {
                    None
                }
            } else {
                None
            };
            if (matches!(bhv_name, "bhvBowsersSub" | "bhvBowserSubDoor") && beat_bowser2)
                || (bhv_name == "bhvDDDPole" && !beat_bowser2)
                || toad_missing_stars
                || (bhv_name == "bhvMips" && mips_variant.is_none())
                || (bhv_name == "bhvYoshi" && total_stars < 120)
                || (bhv_name == "bhvHiddenAt120Stars" && total_stars >= 120)
            {
                continue;
            }
            let mut yaw_spawn = s.yaw;
            // `ADD_INT(oMoveAngleYaw, n)` gira el rumbo de avance y no la cara, salvo que el guion
            // lleve `OBJ_FLAG_SET_FACE_YAW_TO_MOVE_YAW` (bit 3).
            let cara_sin_girar =
                bhv_meta.is_some_and(|b| b.init_yaw_offset != 0 && (b.flags & (1 << 3)) == 0);
            // `DROP_TO_FLOOR`: el guion baja (o sube) el objeto hasta el suelo que tenga debajo de
            // `y + 200`. En todos los guiones va antes del ajuste de posición.
            if bhv_meta.is_some_and(|b| b.drop_to_floor) {
                if let Some(f) = grid.find_floor(Vec3f::new(pos.x, pos.y + 200.0, pos.z)) {
                    pos.y = f.height;
                }
            }
            if let Some(bm) = bhv_meta {
                pos.x += bm.init_pos_offset[0];
                pos.y += bm.init_pos_offset[1];
                pos.z += bm.init_pos_offset[2];
                yaw_spawn = yaw_spawn.wrapping_add(bm.init_yaw_offset);
            }
            if bhv_name == "bhvCapSwitch" {
                // `cap_switch_act_0` (`capswitch.inc.c:24`, `ES4-02`): `oPosY += 71.0f` y escala `0.5`.
                pos.y += 71.0;
            }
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
            let model = if matches!(
                bhv_name,
                "bhvHiddenBlueCoin"
                    | "bhvHiddenObject"
                    | "bhvGhostHuntBigBoo"
                    | "bhvMerryGoRoundBigBoo"
                    | "bhvBigBullyWithMinions"
                    | "bhvJetStreamRingSpawner"
            ) {
                crate::objects::modelos::NONE
            } else if bhv_name == "bhvCannonClosed" && cannon_open {
                0x80
            } else {
                s.model
            };
            if let Some(id) = self
                .objects
                .spawn_del_nivel_con_param(pos, behavior, model, yaw_spawn, s.bhv, s.param)
            {
                let mut b1_val = 0_u8;
                let mut b2_val = s.param;
                if let Some(obj) = self.objects.get_mut(id) {
                    obj.room = room;
                    obj.face_angle.x = if bhv_name == "bhvCannonClosed" && cannon_open {
                        0x2000
                    } else {
                        s.pitch
                    };
                    obj.face_angle.z = s.roll;
                    if cara_sin_girar {
                        obj.face_angle.y = s.yaw;
                    }
                    obj.bhv_params = s.bhv_params;
                    if let Some(bp2_init) = bhv_meta.and_then(|bm| bm.init_bparam2) {
                        obj.behavior_param = bp2_init;
                        obj.bhv_params =
                            (obj.bhv_params & 0xFF00_FFFF) | (u32::from(bp2_init) << 16);
                    }
                    obj.scale = obj.escala_colision();
                    b1_val = obj.bparam1();
                    b2_val = obj.bparam2();
                    match bhv_name {
                        // La caja de gorra nace ya silueteada si falta su interruptor.
                        "bhvExclamationBox"
                            if b2_val <= 2 && (save_file.flags & (1_u32 << (b2_val + 1))) == 0 =>
                        {
                            obj.model = 0x83;
                            obj.anim_state = 0xFF;
                        }
                        "bhvCapSwitch" => {
                            let kind = b2_val & 3;
                            let unlocked = (save_file.flags & (1_u32 << (kind + 1))) != 0;
                            obj.anim_state = kind;
                            obj.scale = [0.5, if unlocked { 0.1 } else { 0.5 }, 0.5];
                            if unlocked {
                                obj.state = crate::objects::ObjectState::Script(
                                    crate::objects::ejecutores::EstadoScript {
                                        action: 3,
                                        ..crate::objects::ejecutores::EstadoScript::default()
                                    },
                                );
                            }
                        }
                        "bhvHiddenObject" | "bhvHidden1Up" | "bhvHidden1UpInPole" => {
                            obj.model = crate::objects::modelos::NONE;
                            obj.anim_state = 0xFF;
                        }
                        "bhvFirePiranhaPlant" => {
                            obj.model = crate::objects::modelos::NONE;
                            obj.anim_state = 0xFF;
                            obj.scale = [0.01, 0.01, 0.01];
                        }
                        "bhvMontyMole" => {
                            obj.model = crate::objects::modelos::NONE;
                            obj.anim_state = 0xFF;
                            obj.pos.y = -8_191.0;
                        }
                        "bhvDorrie" => {
                            // `data/behavior_data.c`: `SET_HOME()` va antes de `ADD_INT(oPosX, 2000)`
                            // y `SET_FLOAT(oForwardVel, 1)`.
                            obj.home.x = pos.x - 2_000.0;
                            obj.forward_vel = 1.0;
                        }
                        "bhvUnagi" => {
                            if b2_val == 1 {
                                obj.anim_state = 1; // Anguila con estrella en la cola (`unagi.inc.c:25`, `#17`)
                                obj.state = crate::objects::ObjectState::Script(
                                    crate::objects::ejecutores::EstadoScript {
                                        action: 3,
                                        prev_action: 3,
                                        ..crate::objects::ejecutores::EstadoScript::default()
                                    },
                                );
                            } else if b2_val == 0 {
                                obj.face_angle.x = -7_600;
                            } else {
                                obj.state = crate::objects::ObjectState::Script(
                                    crate::objects::ejecutores::EstadoScript {
                                        action: 1,
                                        prev_action: 1,
                                        ..crate::objects::ejecutores::EstadoScript::default()
                                    },
                                );
                            }
                        }
                        "bhvBalconyBigBoo" | "bhvGhostHuntBigBoo" | "bhvMerryGoRoundBigBoo" => {
                            obj.scale = [3.0, 3.0, 3.0];
                        }
                        "bhvBooStaircase" => {
                            obj.pos.y = obj.home.y - 400.0;
                            obj.anim_state = 0xFF;
                        }
                        "bhvBigBullyWithMinions" => {
                            obj.pos.y = obj.home.y + 1_200.0;
                        }
                        "bhvToadMessage" => {
                            obj.behavior_param = match raw_toad_dlg {
                                82 if (save_file.flags & (1 << 24)) != 0 => 154,
                                76 if (save_file.flags & (1 << 25)) != 0 => 155,
                                83 if (save_file.flags & (1 << 26)) != 0 => 156,
                                d => d,
                            };
                        }
                        "bhvMips" => {
                            let bp = mips_variant.unwrap_or(0);
                            obj.behavior_param = bp;
                            obj.bhv_params = (obj.bhv_params & 0xFF00_FFFF) | (u32::from(bp) << 16);
                        }
                        "bhvTTMRollingLog" => {
                            obj.move_yaw = 8_810;
                            obj.face_angle.y = 8_810;
                        }
                        "bhvLLLRollingLog" => {
                            obj.move_yaw = 0x3FFF;
                            obj.face_angle.y = 0x3FFF;
                        }
                        "bhvRacingPenguin" if total_stars >= 120 => {
                            obj.scale = [8.0, 5.0, 8.0];
                            obj.behavior_param = 1;
                            obj.bhv_params = (obj.bhv_params & 0xFF00_FFFF) | (1_u32 << 16);
                        }
                        "bhvWigglerHead" => {
                            obj.scale = [4.0, 4.0, 4.0];
                        }
                        "bhvWhompKingBoss" => {
                            obj.scale = [2.0, 2.0, 2.0];
                        }
                        _ => {}
                    }
                }
                n += 1;

                // Expandir gestores compuestos en sus hijos físicos (`#31`, `#37`, `#41`, `#42`, `#47`).
                match bhv_name {
                    "bhvLLLBowserPuzzle" => {
                        // `bowser_puzzle_piece.inc.c:66-114`: 14 losas sólidas deslizantes `0x43..=0x50` (`pieceWidth = 480`).
                        if let Some(piece_bhv) = bhv_idx_of("bhvLLLBowserPuzzlePiece") {
                            const PIECES: [(u8, i8, i8); 14] = [
                                (0x43, -5, -15),
                                (0x44, 5, -15),
                                (0x45, -15, -5),
                                (0x46, -5, -5),
                                (0x47, 5, -5),
                                (0x48, 15, -5),
                                (0x49, -15, 5),
                                (0x4A, -5, 5),
                                (0x4B, 5, 5),
                                (0x4C, 15, 5),
                                (0x4D, -15, 15),
                                (0x4E, -5, 15),
                                (0x4F, 5, 15),
                                (0x50, 15, 15),
                            ];
                            for (pi, &(p_model, x_off, z_off)) in PIECES.iter().enumerate() {
                                let ppos = Vec3f::new(
                                    pos.x + f32::from(x_off) * 48.0,
                                    pos.y + 50.0,
                                    pos.z + f32::from(z_off) * 48.0,
                                );
                                if let Some(pid) = self.objects.spawn_del_nivel_con_param(
                                    ppos,
                                    crate::objects::BehaviorType::MovingPlatform,
                                    p_model,
                                    0,
                                    piece_bhv,
                                    pi as u8,
                                ) {
                                    if let Some(po) = self.objects.get_mut(pid) {
                                        po.room = room;
                                        po.bhv_params = (pi as u32) << 16;
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvWigglerHead" => {
                        // `wiggler.inc.c:133-141`: 3 segmentos `bhvWigglerBody` (`MODEL_WIGGLER_BODY = 0x58`, escala `4.0`).
                        if let Some(body_bhv) = bhv_idx_of("bhvWigglerBody") {
                            for seg_i in 1..=3_u8 {
                                let d_back = f32::from(seg_i) * 140.0;
                                let bpos = Vec3f::new(
                                    pos.x - rm64_math::sins(yaw_spawn) * d_back,
                                    pos.y,
                                    pos.z - rm64_math::coss(yaw_spawn) * d_back,
                                );
                                if let Some(bid) = self.objects.spawn_del_nivel_con_param(
                                    bpos,
                                    crate::objects::BehaviorType::Static,
                                    0x58,
                                    yaw_spawn,
                                    body_bhv,
                                    seg_i,
                                ) {
                                    if let Some(bo) = self.objects.get_mut(bid) {
                                        bo.room = room;
                                        bo.scale = [4.0, 4.0, 4.0];
                                        bo.bhv_params = u32::from(seg_i) << 16;
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvCheckerboardElevatorGroup" => {
                        // `checkerboard_platform.inc.c:48` (`PLA-01`): el grupo padre se borra tras crear sus 2 plataformas.
                        self.objects.despawn(id);
                        n = n.saturating_sub(1);
                        if let Some(sub_bhv) = bhv_idx_of("bhvCheckerboardPlatformSub") {
                            let travel = if b2_val == 0 { 65_u8 } else { b2_val };
                            let (z_off, scale_v) = if b1_val == 0 {
                                (145.0_f32, [0.7_f32, 1.5, 0.7])
                            } else {
                                (235.0_f32, [1.2_f32, 2.0, 1.2])
                            };
                            let cy = rm64_math::coss(s.yaw);
                            let sy = rm64_math::sins(s.yaw);
                            for i in 0..=1_u8 {
                                let lz = if i == 0 { -z_off } else { z_off };
                                let cpos = Vec3f::new(
                                    pos.x + lz * sy,
                                    pos.y + f32::from(i) * f32::from(travel) * 10.0,
                                    pos.z + lz * cy,
                                );
                                if let Some(cid) = self.objects.spawn_del_nivel_con_param(
                                    cpos,
                                    crate::objects::BehaviorType::MovingPlatform,
                                    0xCA,
                                    s.yaw,
                                    sub_bhv,
                                    travel,
                                ) {
                                    if let Some(co) = self.objects.get_mut(cid) {
                                        co.room = room;
                                        co.scale = scale_v;
                                        co.anim_state = i;
                                        co.bhv_params =
                                            (u32::from(b1_val) << 24) | (u32::from(travel) << 16);
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvHauntedBookshelfManager" => {
                        if let Some(book_bhv) = bhv_idx_of("bhvBookSwitch") {
                            const BOOKS: [(f32, f32); 3] =
                                [(52.0, 150.0), (135.0, 3.0), (-75.0, 78.0)];
                            let cy = rm64_math::coss(s.yaw);
                            let sy = rm64_math::sins(s.yaw);
                            for (bi, &(lx, ly)) in BOOKS.iter().enumerate() {
                                let bpos = Vec3f::new(pos.x + lx * cy, pos.y + ly, pos.z - lx * sy);
                                if let Some(bid) = self.objects.spawn_del_nivel_con_param(
                                    bpos,
                                    crate::objects::BehaviorType::Static,
                                    0x59,
                                    s.yaw,
                                    book_bhv,
                                    bi as u8,
                                ) {
                                    if let Some(bo) = self.objects.get_mut(bid) {
                                        bo.room = room;
                                        bo.bhv_params = (bi as u32) << 16;
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvGoombaTripletSpawner" => {
                        if let Some(g_bhv) = bhv_idx_of("bhvGoomba") {
                            let size_bits = b2_val & 0x03;
                            for gi in 0..3_i32 {
                                let ang = ((gi * 0x5555) as u16) as i16;
                                let gpos = Vec3f::new(
                                    pos.x + rm64_math::coss(ang) * 300.0,
                                    pos.y,
                                    pos.z + rm64_math::sins(ang) * 300.0,
                                );
                                if let Some(gid) = self.objects.spawn_del_nivel_con_param(
                                    gpos,
                                    crate::objects::BehaviorType::Goomba,
                                    0xC0,
                                    ang,
                                    g_bhv,
                                    size_bits,
                                ) {
                                    if let Some(go) = self.objects.get_mut(gid) {
                                        go.room = room;
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvBigBullyWithMinions" => {
                        // `bully.inc.c:285-290` (`#35`, `#43`, `JEF-14`): 3 secuaces exactos marcados con `param = 1`.
                        if let Some(m_bhv) = bhv_idx_of("bhvSmallBully") {
                            const MINIONS: [(f32, f32, f32); 3] = [
                                (4_454.0, 307.0, -5_426.0),
                                (3_840.0, 307.0, -6_041.0),
                                (3_226.0, 307.0, -5_426.0),
                            ];
                            for &(mx, my, mz) in &MINIONS {
                                if let Some(mid) = self.objects.spawn_del_nivel_con_param(
                                    Vec3f::new(mx, my, mz),
                                    crate::objects::BehaviorType::Static,
                                    0x56,
                                    0,
                                    m_bhv,
                                    1,
                                ) {
                                    if let Some(mo) = self.objects.get_mut(mid) {
                                        mo.room = room;
                                        mo.bhv_params = 1_u32 << 16;
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvEyerokBoss" => {
                        // `eyerok.inc.c:24-36` (`#18` `JEF-12`): 2 manos sólidas a `(-500*side, 0, 300)` escala `1.5`.
                        if let Some(h_bhv) = bhv_idx_of("bhvEyerokHand") {
                            for &(side, h_model) in &[(-1_i16, 0x58_u8), (1_i16, 0x59_u8)] {
                                let hpos = Vec3f::new(
                                    pos.x - 500.0 * f32::from(side),
                                    pos.y,
                                    pos.z + 300.0,
                                );
                                let hyaw = yaw_spawn.wrapping_sub(side.wrapping_mul(0x4000));
                                if let Some(hid) = self.objects.spawn_del_nivel_con_param(
                                    hpos,
                                    crate::objects::BehaviorType::MovingPlatform,
                                    h_model,
                                    hyaw,
                                    h_bhv,
                                    side as u8,
                                ) {
                                    if let Some(ho) = self.objects.get_mut(hid) {
                                        ho.room = room;
                                        ho.scale = [1.5, 1.5, 1.5];
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvScuttlebugSpawn" => {
                        // `scuttlebug.inc.c:110` (`#14` `MON-15`): emisor de Scuttlebug (`3` monedas en `BBH`/`HMC`).
                        if let Some(sb_bhv) = bhv_idx_of("bhvScuttlebug") {
                            if let Some(sid) = self.objects.spawn_del_nivel(
                                pos,
                                crate::objects::BehaviorType::Static,
                                0x65,
                                yaw_spawn,
                                sb_bhv,
                            ) {
                                if let Some(so) = self.objects.get_mut(sid) {
                                    so.room = room;
                                }
                                n += 1;
                            }
                        }
                    }
                    "bhvBitFSSinkingCagePlatform" => {
                        // `data/behavior_data.c:1394` (`#2` `PLA-02`): `SPAWN_CHILD(MODEL_BITFS_BLUE_POLE, bhvDDDMovingPole)`.
                        if let Some(pole_bhv) = bhv_idx_of("bhvDDDMovingPole") {
                            if let Some(pid) = self.objects.spawn_del_nivel_con_param(
                                pos,
                                crate::objects::BehaviorType::Static,
                                0x39,
                                yaw_spawn,
                                pole_bhv,
                                0,
                            ) {
                                if let Some(po) = self.objects.get_mut(pid) {
                                    po.room = room;
                                    po.bhv_params = u32::from(id.0);
                                }
                                n += 1;
                            }
                        }
                    }
                    "bhvPyramidTop" => {
                        // `pyramid_top.inc.c:17` (`#9` `NIV-31`): coordenadas exactas de los 4 pilares de `SSL`.
                        if let Some(p_bhv) = bhv_idx_of("bhvPyramidPillarTouchDetector") {
                            const PILLARS: [(f32, f32, f32); 4] = [
                                (1_789.0, 1_024.0, 764.0),
                                (1_789.0, 896.0, -2_579.0),
                                (-5_883.0, 1_024.0, -2_579.0),
                                (-5_883.0, 1_024.0, 764.0),
                            ];
                            for (p_idx, &(px, py, pz)) in PILLARS.iter().enumerate() {
                                if self
                                    .objects
                                    .spawn_del_nivel_con_param(
                                        Vec3f::new(px, py, pz),
                                        crate::objects::BehaviorType::Static,
                                        crate::objects::modelos::NONE,
                                        0,
                                        p_bhv,
                                        p_idx as u8,
                                    )
                                    .is_some()
                                {
                                    n += 1;
                                }
                            }
                        }
                    }
                    "bhvChainChomp" => {
                        // `data/behavior_data.c:5202` (`OEA-11`): `SPAWN_CHILD_WITH_PARAM(0, MODEL_WOODEN_POST, bhvWoodenPost)`.
                        // Se marca `bhv_params = 1` en el byte bajo para distinguirlo del resto de postes de `BoB`.
                        if let Some(post_bhv) = bhv_idx_of("bhvWoodenPost") {
                            if let Some(pid) = self.objects.spawn_del_nivel_con_param(
                                pos,
                                crate::objects::BehaviorType::MovingPlatform,
                                0x6B, // `MODEL_WOODEN_POST`
                                yaw_spawn,
                                post_bhv,
                                0,
                            ) {
                                if let Some(po) = self.objects.get_mut(pid) {
                                    po.room = room;
                                    po.scale = [0.5, 0.5, 0.5];
                                    po.bhv_params = 1;
                                }
                                n += 1;
                            }
                        }
                    }
                    "bhvControllablePlatform" => {
                        // `controllable_platform.inc.c:58-77` (`HMC 2`): 4 botones hijos direccionales
                        // `bhvControllablePlatformSub` (`MODEL_HMC_METAL_ARROW_PLATFORM = 0x37`).
                        if let Some(sub_bhv) = bhv_idx_of("bhvControllablePlatformSub") {
                            const SUBS: [(f32, f32, f32, i16, u8); 4] = [
                                (0.0, 51.0, 204.0, 0, 1),
                                (0.0, 51.0, -204.0, -0x8000_i32 as i16, 2),
                                (204.0, 51.0, 0.0, 0x4000, 3),
                                (-204.0, 51.0, 0.0, -0x4000, 4),
                            ];
                            for &(dx, dy, dz, syaw, bp) in &SUBS {
                                let spos = Vec3f::new(pos.x + dx, pos.y + dy, pos.z + dz);
                                if let Some(sid) = self.objects.spawn_del_nivel_con_param(
                                    spos,
                                    crate::objects::BehaviorType::MovingPlatform,
                                    0x37,
                                    syaw,
                                    sub_bhv,
                                    bp,
                                ) {
                                    if let Some(so) = self.objects.get_mut(sid) {
                                        so.room = room;
                                        so.bhv_params = (u32::from(bp) << 16) | u32::from(id.0);
                                    }
                                    n += 1;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // `bhv_hidden_star_init` (`hidden_star.inc.c:3-14`): cuenta los `bhvHiddenStarTrigger` del
        // área; si es `0` convierte `bhvHiddenStar` directamente en `bhvStar`, si no fija `5 - count`.
        let trigger_count = self
            .objects
            .active_objects()
            .filter(|o| o.nombre_comportamiento() == Some("bhvHiddenStarTrigger"))
            .count() as i16;
        let mut hs_to_star: Option<(crate::objects::ObjectId, Vec3f, u8)> = None;
        for idx in 0..512_u16 {
            let oid = crate::objects::ObjectId(idx);
            if let Some(o) = self.objects.get_mut(oid) {
                if o.active && o.nombre_comportamiento() == Some("bhvHiddenStar") {
                    if trigger_count == 0 {
                        let slot = if o.bhv_params != 0 { o.bparam1() } else { 3 };
                        hs_to_star = Some((oid, o.pos, slot));
                    } else {
                        o.state = crate::objects::ObjectState::Script(
                            crate::objects::ejecutores::EstadoScript {
                                sub_timer: (5 - trigger_count).max(0),
                                ..crate::objects::ejecutores::EstadoScript::default()
                            },
                        );
                    }
                    break;
                }
            }
        }
        if let Some((oid, spos, slot)) = hs_to_star {
            self.objects.despawn(oid);
            if self.objects.spawn_power_star(spos, slot).is_some() {
                n += 0;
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

        // 1. Pausa in-game y selector directo de cursos (`START`, bloqueado durante escenas/warps `MEN-18`).
        let puede_abrir_pausa = course_complete.is_none()
            && !self.mario.warp.is_pending()
            && self.level.pending_warp.is_none()
            && (self.mario.action & crate::mario::actions::ACT_FLAG_INTANGIBLE) == 0;
        if (pause.paused || (puede_abrir_pausa && input.just_pressed(crate::buttons::START)))
            && !self.act_select.active
            && !self.dialog_box.active
        {
            if let Some((dest_nivel, dest_area, dest_nodo)) = pause.step_input(input) {
                self.entrar_en_area_con_partida(dest_nivel, dest_area, save.file(), archivo);
                self.level.apply_save_environment(save.file());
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
                self.confirmar_acto_seleccionado(act, save.file(), archivo);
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
                    if matches!(
                        self.mario.action,
                        crate::mario::full_actions::catalog::ACT_READING_NPC_DIALOG
                            | crate::mario::full_actions::catalog::ACT_READING_SIGN
                            | crate::mario::full_actions::catalog::ACT_WAITING_FOR_DIALOG
                    ) {
                        self.mario.time_stop = false;
                        self.mario.set_action(crate::mario::actions::ACT_IDLE);
                    }
                }
                ev.push_sfx(crate::audio::SoundEffect::Coin);
            }
            return ev;
        }

        // 1c-bis. Inmersión de 77 cuadros al saltar a una pintura del Castillo (`level_update.c:665-678`):
        //         Mario permanece en `ACT_DISAPPEARED` mientras el cuadro ondula y la pantalla funde a blanco.
        if let Some((dest_l, dest_a, dest_n, rem)) = self.pending_painting_warp {
            self.mario.visible = false;
            self.mario
                .set_action(crate::mario::full_actions::catalog::ACT_DISAPPEARED);
            self.painting_ripple.step(self.level.level, true, 32.0);
            self.frame += 1;
            if rem <= 1 {
                self.pending_painting_warp = None;
                let prev_lvl = self.level.level;
                self.mario.visible = true;
                self.entrar_en_area_con_partida(dest_l, dest_a, save.file(), archivo);
                self.level.apply_save_environment(save.file());
                self.colocar_a_mario(dest_l, dest_a, dest_n);
                self.camera.snap_for_area(dest_l, dest_a, &self.mario);
                if dest_l != prev_lvl {
                    if let Some(course) = dest_l.course().filter(|c| c.is_main_course()) {
                        self.mario.num_coins = 0;
                        let c_idx = (course as usize).saturating_sub(1);
                        let flags = save.file().course_stars.get(c_idx).copied().unwrap_or(0);
                        let coins = save.file().coin_score(c_idx);
                        self.act_select.open_with_coins(course as u8, flags, coins);
                    }
                }
                ev.cambio_de_area = true;
            } else {
                self.pending_painting_warp = Some((dest_l, dest_a, dest_n, rem - 1));
            }
            return ev;
        }

        // 1d. Apuntado en primera persona dentro de un cañón (`act_in_cannon` + `opened_cannon_act_4..1`,
        //     `mario_actions_automatic.c:674-760`, `cannon.inc.c:39-90`, `#6` `MAW-22` / `CAJ-02`):
        //     elevación previa `0..CANNON_RISE_FRAMES` antes de armar el disparo y normalización circular
        //     de radio `64` para que la diagonal no apunte un `41 %` más rápido.
        if let Some((cpos, base_yaw, mut in_yaw, mut cpitch, mut rise)) = self.cannon_aim {
            self.mario.vel = Vec3f::ZERO;
            self.mario.forward_vel = 0.0;
            self.mario.visible = false;
            if rise < CANNON_RISE_FRAMES {
                rise += 1;
                let t = f32::from(rise) / f32::from(CANNON_RISE_FRAMES);
                let eff_pitch = (f32::from(cpitch) * t) as i16;
                let cyaw = base_yaw.wrapping_add(in_yaw);
                self.mario.pos = cpos + Vec3f::new(0.0, 10.0 * t, 0.0);
                self.camera.mode = crate::camera::CameraMode::InsideCannon {
                    yaw: cyaw,
                    pitch: eff_pitch,
                };
                self.camera.update(self.mario.pos, rm64_math::Angle(cyaw));
                self.cannon_aim = Some((cpos, base_yaw, in_yaw, cpitch, rise));
                self.frame += 1;
                return ev;
            }

            let raw_sx = i32::from(input.stick_x).clamp(-64, 64);
            let raw_sy = i32::from(input.stick_y).clamp(-64, 64);
            let mag_sq = raw_sx * raw_sx + raw_sy * raw_sy;
            let (sx, sy) = if mag_sq > 64 * 64 {
                let mag = libm::sqrtf(mag_sq as f32);
                (
                    ((raw_sx as f32) * 64.0 / mag) as i32,
                    ((raw_sy as f32) * 64.0 / mag) as i32,
                )
            } else {
                (raw_sx, raw_sy)
            };
            let prev_in_yaw = in_yaw;
            let prev_cpitch = cpitch;
            in_yaw = (i32::from(in_yaw) - sx * 10).clamp(-0x4000, 0x4000) as i16;
            cpitch = (i32::from(cpitch) - sy * 10).clamp(0, 0x38E3) as i16;
            let cyaw = base_yaw.wrapping_add(in_yaw);
            self.mario.pos = cpos + Vec3f::new(0.0, 10.0, 0.0);
            self.camera.mode = crate::camera::CameraMode::InsideCannon {
                yaw: cyaw,
                pitch: cpitch,
            };
            self.camera.update(self.mario.pos, rm64_math::Angle(cyaw));

            if input.just_pressed(crate::buttons::A) {
                self.cannon_aim = None;
                self.mario.visible = true;
                self.mario.face_angle.0 = rm64_math::Angle(cyaw);
                self.mario.face_angle.1 = rm64_math::Angle(cpitch);
                let cp = rm64_math::coss(cpitch);
                let sp = rm64_math::sins(cpitch);
                self.mario.forward_vel = 100.0 * cp;
                self.mario.vel.y = 100.0 * sp;
                self.mario.pos.x += 120.0 * cp * rm64_math::sins(cyaw);
                self.mario.pos.y += 120.0 * sp;
                self.mario.pos.z += 120.0 * cp * rm64_math::coss(cyaw);
                self.mario.gfx_pos = self.mario.pos;
                self.mario
                    .set_action(crate::mario::full_actions::catalog::ACT_SHOT_FROM_CANNON);
                self.camera.mode = self.camera.area_default_mode;
                ev.sfx = Some(crate::audio::SoundEffect::CannonFire);
            } else {
                if (in_yaw != prev_in_yaw || cpitch != prev_cpitch) && self.frame.is_multiple_of(6)
                {
                    ev.sfx = Some(crate::audio::SoundEffect::MenuMove);
                }
                self.cannon_aim = Some((cpos, base_yaw, in_yaw, cpitch, rise));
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
        // Desde acciones estacionarias que permiten `FirstPerson` (`ACT_IDLE`, etc.) y únicamente
        // cuando la cámara NO está alejada (`#30` `CAE-24` / `CAM-18`), `C-Up` entra en `FirstPerson`.
        if !matches!(self.camera.mode, crate::camera::CameraMode::FirstPerson)
            && !self.camera.zoomed_out
            && input.just_pressed(crate::buttons::C_UP)
            && (self.mario.action & crate::mario::actions::ACT_FLAG_ALLOW_FIRST_PERSON) != 0
        {
            self.camera.mode = crate::camera::CameraMode::FirstPerson;
            self.camera.manual_yaw = 0;
            self.camera.manual_pitch = 0;
        } else {
            self.camera.apply_c_buttons(input);
        }

        self.camera.sync_submerged_mode(&self.mario);
        // Si Mario pulsa `B` en tierra junto a un cartel o NPC hablante (`Toad`, `Bob-omb Buddy`,
        // `Koopa the Quick`, `Racing Penguin`, `Yoshi`), reservar `B` para la conversación de modo
        // que el motor terrestre no dispare `ACT_PUNCHING` antes de abrir el diálogo.
        let mut step_input = *input;
        if input.just_pressed(crate::buttons::B)
            && self.objects.hay_interlocutor_con_b(
                &self.mario,
                self.level.level,
                save.file(),
                self.quests.race_active,
            )
        {
            step_input.buttons &= !crate::buttons::B;
            step_input.buttons_pressed &= !crate::buttons::B;
        }
        // 3. Paso determinista del motor (sirve `pending_warp` al principio del frame y mueve
        //    también `ACT_FLYING` por `perform_air_step` con paredes, suelos y objetos, `COL-01`).
        self.paso(&step_input, save.file());
        if self.cap_state.is_wing_active()
            && self.mario.action == crate::mario::actions::ACT_TRIPLE_JUMP
            && self.mario.vel.y > 20.0
        {
            self.mario.forward_vel = self.mario.forward_vel.max(34.0);
            self.mario.set_action(crate::mario::caps::ids::FLYING);
            ev.sfx = Some(crate::audio::SoundEffect::MarioYahoo);
        }

        if self.level.game_over_triggered {
            self.level.game_over_triggered = false;
            self.mario.num_lives = 4;
            self.mario.health = crate::mario::health::MAX_HEALTH;
            ev.game_over = true;
            return ev;
        }

        // Mirar al tragaluz del vestíbulo del Castillo (`SURFACE_LOOK_UP_WARP = 0x2F`) en primera
        // persona con `>= 10` estrellas lleva a `Tower of the Wing Cap` (`WARP_NODE_TOTWC = 0xF2`,
        // `mario_actions_stationary.c:1069-1077`, `GUA-22` / `NIV-07`).
        if self.mario.action == crate::mario::full_actions::catalog::ACT_FIRST_PERSON
            && self.mario.floor_type == crate::collision::SurfaceType::LOOK_UP_WARP
            && save.file().total_stars() >= 10
            && !self.mario.warp.is_pending()
            && self.level.pending_warp.is_none()
        {
            let head_pitch = ((i32::from(self.camera.manual_pitch) * 3) / 4) as i16;
            let look_yaw = self
                .mario
                .face_angle
                .0
                 .0
                .wrapping_add(self.camera.manual_yaw);
            if head_pitch <= -0x1800 && !(-0x6FFF..0x7000).contains(&look_yaw) {
                let mut w = crate::level::warp::DelayedWarp::default();
                w.trigger(crate::level::warp::WarpOp::Unknown01, self.mario.num_lives);
                w.node = crate::level::warp::WarpNode::Id(0xF2);
                self.mario.warp = w;
                ev.sfx = Some(crate::audio::SoundEffect::Star);
            }
        }

        // Si `serve_warp` acaba de cambiar de nivel o área (p. ej. puertas del Castillo, salida
        // con Estrella o muerte), repoblamos los objetos del área nueva.
        if (self.level.level, self.level.area_index) != nivel_prev {
            self.plataforma_de_mario = None;
            self.red_coins = 0;
            self.hundred_coin_spawned = false;
            self.cannon_aim = None;
            self.just_teleported = false;
            self.endless_stairs_music_active = false;
            self.level.apply_save_environment(save.file());
            self.aplicar_gorra_inicial_de_nivel();
            if self.level.level != nivel_prev.0
                && !matches!(
                    self.level.level,
                    crate::level::LevelId::Bowser1
                        | crate::level::LevelId::Bowser2
                        | crate::level::LevelId::Bowser3
                )
                && self.level.course_id != crate::level::CourseId::Castle
            {
                self.mario.num_coins = 0;
            }
            self.quests
                .reset_for_area(self.level.level, self.level.area_index, save.file());
            if let Some(a) = archivo {
                self.poblar_area_con_partida(
                    a,
                    self.level.level as u8,
                    self.level.area_index,
                    save.file(),
                );
            } else {
                self.objects = ObjectPool::VACIO;
            }
            if self.mario.action == crate::level::spawn::ids::ACT_WARP_DOOR_SPAWN {
                self.objects.bind_nearest_door_for_spawn(&mut self.mario);
                let abrir_flag = if self.mario.action_arg & 1 != 0 {
                    crate::objects::door::flags::WARP_PULL
                } else {
                    crate::objects::door::flags::WARP_PUSH
                };
                self.objects
                    .request_door_open_for(abrir_flag, self.mario.used_door);
                self.objects.step_with_env(
                    &self
                        .level_surfaces
                        .grid()
                        .con_dinamica(&self.colision_dinamica),
                    self.mario.pos,
                    None,
                    Some(&self.level),
                    &mut self.rng,
                );
                self.objects.refresh_used_door(&mut self.mario);
            }
            self.camera
                .snap_for_area(self.level.level, self.level.area_index, &self.mario);
            // `MEN-13`: abrir `ActSelectMenu` en cualquier entrada nueva a uno de los 15 cursos
            // principales (incluyendo `BBH` por jaula `bhvBooWithCage`), no solo en pinturas.
            if self.level.level != nivel_prev.0 {
                if let Some(course) = self.level.level.course().filter(|c| c.is_main_course()) {
                    let c_idx = (course as usize).saturating_sub(1);
                    let flags = save.file().course_stars.get(c_idx).copied().unwrap_or(0);
                    let coins = save.file().coin_score(c_idx);
                    self.act_select.open_with_coins(course as u8, flags, coins);
                }
            }
            ev.cambio_de_area = true;
        }

        // 3b. Interacciones de mundo de las 120 estrellas (monedas, bloques `!`, gorras, cañones,
        //     carteles/Toads/MIPS y jefes).
        let world_ev = {
            let grid_world = self
                .level_surfaces
                .grid()
                .con_dinamica(&self.colision_dinamica);
            self.objects.process_world_gameplay_with_grid(
                &mut self.mario,
                input,
                save.file(),
                self.level.level,
                self.red_coins,
                self.cap_state.is_metal_active(),
                Some(&grid_world),
            )
        };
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
        if world_ev.unlocked_cannon_course {
            if let Some(course) = self.level.level.course() {
                if (course as usize) > 0 {
                    save.unlock_cannon((course as usize) - 1);
                    ev.guardar_partida = true;
                }
            }
        }
        if let Some(dlg_id) = world_ev.opened_dialog {
            self.dialog_box.open_from_archive(dlg_id, archivo);
            if self.dialog_box.active {
                self.mario.dialog_id = crate::dialog::DIALOG_NONE;
            }
        }
        if let Some((c_idx, _cyaw)) = world_ev.entered_cannon {
            if let Some(cobj) = self.objects.get(ObjectId(c_idx)) {
                // `cannon.inc.c:67` (`#6` `MAW-22` / `ES1-38` / `ES3-04`): rumbo base siempre
                // `(bparam2 << 8) + 16305`, también cuando `bparam2 == 0`.
                let barrel_yaw = ((i32::from(cobj.bparam2()) << 8) + 16_305) as i16;
                self.cannon_aim = Some((cobj.pos, barrel_yaw, 0, 0x2000, 0));
                ev.push_sfx(crate::audio::SoundEffect::DoorOpen);
            }
        }
        if let Some(s) = world_ev.sfx {
            ev.push_sfx(s);
        }

        // 3c. Misiones específicas de curso (carreras, cronómetro PSS, cofres 1..4, WDW, Tuxie, Yoshi 120*).
        let quest_ev = self.quests.step_quests(
            &mut self.level,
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
            if self.dialog_box.active {
                self.mario.dialog_id = crate::dialog::DIALOG_NONE;
            }
        }
        if let Some((pl, pa, pn)) = quest_ev.area_pipe_warp {
            let prev_lvl = self.level.level;
            self.entrar_en_area_con_partida(pl, pa, save.file(), archivo);
            self.level.apply_save_environment(save.file());
            self.quests.reset_for_area(pl, pa, save.file());
            self.colocar_a_mario(pl, pa, pn);
            self.camera.snap_for_area(pl, pa, &self.mario);
            if pl != prev_lvl {
                if let Some(course) = pl.course().filter(|c| c.is_main_course()) {
                    self.mario.num_coins = 0;
                    let c_idx = (course as usize).saturating_sub(1);
                    let flags = save.file().course_stars.get(c_idx).copied().unwrap_or(0);
                    let coins = save.file().coin_score(c_idx);
                    self.act_select.open_with_coins(course as u8, flags, coins);
                }
            }
            ev.cambio_de_area = true;
        }
        if let Some(s) = quest_ev.sfx {
            ev.push_sfx(s);
        }
        // 3d. Objetos que necesitan a la vez a Mario, el mando y la malla (Hoot, muñeco de CCM).
        let pide = {
            let grid = self
                .level_surfaces
                .grid()
                .con_dinamica(&self.colision_dinamica);
            let estrellas = self
                .level
                .level
                .course()
                .and_then(|c| save.file().course_stars.get((c as usize).wrapping_sub(1)))
                .copied()
                .unwrap_or(0);
            let acto = self.level.curr_act;
            self.objects
                .paso_con_mario(&mut self.mario, input, &grid, |n| {
                    estrellas & (1 << (n & 7)) != 0 && acto != n + 1
                })
        };
        if let Some(d) = pide.dialogo {
            self.dialog_box.open_from_archive(d, archivo);
        }
        if let Some((pos, n)) = pide.estrella {
            let _ = self.objects.spawn_power_star(pos, n);
        }
        if let Some(m) = quest_ev.music_override {
            ev.music_override = Some(m);
        }

        // `check_instant_warp` (`level_update.c:530-563`, `DAT-01` / `NIV-02` / `ES3-01`):
        // aplica `INSTANT_WARP(0..3, destArea, dx, dy, dz)` al pisar `0x1B..=0x1E` en cualquier
        // nivel (`DDD 1<->2`, `WDW 1<->2`, `TTM 2->3->4`, `SSL 2/3` y Escalera Infinita con `< 70*`).
        self.check_instant_warp(save.file(), archivo, &mut ev);

        // `play_infinite_stairs_music` (`level_update.c:1098-1114`, `MUS-09`): activa `EndlessStairs`
        // en la sala 6 del 3.er piso del Castillo con `< 70` estrellas y restaura `CastleTheme` al salir.
        if self.level.level == crate::level::LevelId::CastleInside
            && self.level.area_index == 2
            && save.file().total_stars() < 70
        {
            let en_escalera = self.level.current_room == 6 && self.mario.pos.z < 2_540.0;
            if en_escalera && !self.endless_stairs_music_active {
                self.endless_stairs_music_active = true;
                ev.music_override = Some(crate::audio::MusicTrack::EndlessStairs);
            } else if !en_escalera && self.endless_stairs_music_active {
                self.endless_stairs_music_active = false;
                ev.music_override = Some(crate::audio::MusicTrack::CastleTheme);
            }
        }

        // `play_cap_music` / `stop_cap_music` / `play_shell_music` (`sound_init.c:273-316`, `#39` `MUS-05`):
        // conmuta a `MetalCapTheme` (`0x0F`) o `PowerCapTheme` (`0x0E`) al equipar gorras, entrar en
        // `TotWC`/`CotMC`/`VCutM` o montar un caparazón, y restaura la pista del área al expirar.
        let next_special_music = self.active_cap_or_shell_music();
        if ev.cambio_de_area {
            self.active_special_music = if self.act_select.active {
                None
            } else {
                next_special_music
            };
        } else if next_special_music != self.active_special_music {
            self.active_special_music = next_special_music;
            if ev.music_override.is_none() && !self.act_select.active {
                ev.music_override = Some(next_special_music.unwrap_or_else(|| {
                    crate::audio::MusicTrack::for_area(self.level.level, self.level.area_index)
                }));
            }
        }

        // Actualizar animación vertical del medidor `POWER` y onda 3D de cuadros cercanos.
        self.power_meter_y = crate::hud::HudState::animate_power_meter_y(
            self.power_meter_y,
            &self.mario,
            &mut self.power_full_timer,
        );
        let grid_dyn = self
            .level_surfaces
            .grid()
            .con_dinamica(&self.colision_dinamica);
        let cerca_cuadro = self
            .mario
            .wall
            .and_then(|s| grid_dyn.surface_type_raw(s))
            .is_some_and(|t| (0xD3..=0xFD).contains(&t))
            || self
                .mario
                .floor
                .and_then(|s| grid_dyn.surface_type_raw(s))
                .is_some_and(|t| (0xD3..=0xFD).contains(&t));
        self.painting_ripple
            .step(self.level.level, cerca_cuadro, self.mario.forward_vel.abs());

        // Estrella de las 100 monedas en cualquiera de los 15 cursos principales (`MON-18`: flanco `< 100 -> >= 100`).
        if !self.hundred_coin_spawned
            && prev_coins < 100
            && self.mario.num_coins >= 100
            && self.level.course_id.is_main_course()
        {
            self.hundred_coin_spawned = true;
            self.objects
                .spawn_power_star(self.mario.pos + Vec3f::new(0.0, 220.0, 0.0), 6);
            ev.push_sfx(crate::audio::SoundEffect::Star);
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
            // `MEN-09`: confirmar únicamente por flanco de `A` o `START` (nunca por botón mantenido ni `B`).
            let confirmar = input.just_pressed(crate::buttons::A | crate::buttons::START);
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
            self.objects
                .request_door_open_for(bandera, self.mario.used_door);
        }
        save.apply_flags(pedidos.set_flags, pedidos.clear_flags);
        if pedidos.set_flags != 0 || pedidos.clear_flags != 0 {
            ev.guardar_partida = true;
        }
        if let Some(peticion) = pedidos.save {
            ev.guardar_partida |= peticion.write;
            if peticion.quit {
                ev.volver_a_titulo = true;
            }
        }
        if pedidos.warp.is_some() {
            self.level.pending_warp = pedidos.warp;
        }
        self.objects.refresh_used_door(&mut self.mario);

        // 5b. `load_level_init_text` (`level_update.c:241-273`): al completar el aterrizaje inicial
        //     de entrada a un curso sin estrellas (o nivel de interruptor de gorra no pulsado),
        //     abrir el diálogo de presentación declarado con `SHOW_DIALOG` en el script del área.
        let era_aterrizaje_spawn = matches!(
            prev_action,
            crate::level::spawn::ids::ACT_SPAWN_SPIN_LANDING
                | crate::level::spawn::ids::ACT_SPAWN_NO_SPIN_LANDING
        );
        let salio_de_spawn = era_aterrizaje_spawn && self.mario.action != prev_action;
        let entro_volando_totwc = ev.cambio_de_area
            && self.level.level == crate::level::LevelId::Totwc
            && self.mario.action == crate::mario::caps::ids::FLYING;
        if (salio_de_spawn || entro_volando_totwc)
            && !self.act_select.active
            && !self.dialog_box.active
            && self.mario.dialog_id == crate::dialog::DIALOG_NONE
        {
            if let Some(dlg_id) =
                rm64_assets::warps::area_entry_dialog(self.level.level as u8, self.level.area_index)
            {
                let ya_conseguido = match dlg_id {
                    129 => (save.file().flags & (1 << 3)) != 0,
                    130 => (save.file().flags & (1 << 2)) != 0,
                    131 => (save.file().flags & (1 << 1)) != 0,
                    255 => true,
                    _ => self.level.level.course().is_none_or(|c| {
                        (c as usize) == 0 || save.file().course_star_count((c as usize) - 1) > 0
                    }),
                };
                if !ya_conseguido {
                    self.dialog_box
                        .open_from_archive(u16::from(dlg_id), archivo);
                }
            }
        }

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

        // 7. Entrar en los cuadros del Castillo (`get_painting_warp_node` + `initiate_painting_warp`,
        //    `level_update.c:641-692`, `MEN-02` / `NIV-04` / `AGU-03` / `AGU-12` / `AGU-13`) o en
        //    tuberías y puntos de teletransporte (`interact_warp`, `interaction.c:855-900`, `MOT-19`).
        let touched_warp = self.objects.find_touched_warp_detail(&self.mario);
        if touched_warp.is_none() {
            self.just_teleported = false;
        }

        if self.level.pending_warp.is_none() && !self.mario.warp.is_pending() {
            let es_intangible =
                (self.mario.action & crate::mario::actions::ACT_FLAG_INTANGIBLE) != 0;
            let grid_dyn = self
                .level_surfaces
                .grid()
                .con_dinamica(&self.colision_dinamica);
            // `get_painting_warp_node` (`level_update.c:641-653`): **únicamente** `mario.floor`
            // (jamás `mario.wall`), incluyendo suelos dinámicos como `bhvDDDWarp` (`0xE8..=0xEA`),
            // y exigiendo `pos.y - floor_height < 80.0` a partir de `0xFD` (`PAINTING_WARP_INDEX_FA = 0x2A -> 0xD3 + 0x2A = 0xFD`,
            // pozas horizontales de `HMC`/`CotMC`/`RR`, sin restringir el cuadro vertical alto de `THI` `0xFA..=0xFC`).
            let surf_cuadro = if es_intangible {
                None
            } else {
                self.mario
                    .floor
                    .and_then(|s| grid_dyn.surface_type_raw(s))
                    .filter(|&t| {
                        (0xD3..=0xFD).contains(&t)
                            && (t < 0xFD || self.mario.pos.y - self.mario.floor_height < 80.0)
                    })
            };

            if let Some((dest_l, dest_a, dest_n)) =
                surf_cuadro.and_then(|t| self.level.resolve_painting_surface(t))
            {
                self.level.painting_entry_y = self.mario.pos.y;
                if dest_l == crate::level::LevelId::Ttc {
                    if let Some(v) = self.objects.velocidad_del_minutero() {
                        self.quests.ttc_speed = v;
                    }
                }
                self.mario.vel = Vec3f::ZERO;
                self.mario.forward_vel = 0.0;
                self.mario.visible = false;
                self.mario
                    .set_action(crate::mario::full_actions::catalog::ACT_DISAPPEARED);
                // `initiate_painting_warp` (`level_update.c:665-678`): 76 cuadros adicionales tras
                // el cuadro de impacto (`f20 -> f97` en `cuadros.py`).
                self.pending_painting_warp = Some((dest_l, dest_a, dest_n, 77));
                ev.push_sfx(crate::audio::SoundEffect::Star);
            } else if !es_intangible {
                if let Some((node_id, es_fading)) = touched_warp {
                    if es_fading {
                        if self.mario.action == crate::level::spawn::ids::ACT_TELEPORT_FADE_IN {
                            self.just_teleported = true;
                        } else if !self.just_teleported
                            && matches!(
                                self.mario.action,
                                crate::mario::actions::ACT_IDLE
                                    | crate::mario::full_actions::catalog::ACT_PANTING
                                    | crate::mario::stationary::ids::STANDING_AGAINST_WALL
                                    | crate::mario::actions::ACT_CROUCHING
                            )
                        {
                            self.just_teleported = true;
                            self.mario.set_action(
                                crate::mario::full_actions::catalog::ACT_TELEPORT_FADE_OUT,
                            );
                            let mut w = crate::level::warp::DelayedWarp::default();
                            w.trigger(crate::level::warp::WarpOp::Teleport, self.mario.num_lives);
                            w.node = crate::level::warp::WarpNode::Id(node_id);
                            if self.level.resolve_warp(&w).is_some() {
                                self.mario.warp = w;
                                ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
                            }
                        }
                    } else if self.mario.action != crate::level::spawn::ids::ACT_EMERGE_FROM_PIPE {
                        let mut w = crate::level::warp::DelayedWarp::default();
                        w.trigger(crate::level::warp::WarpOp::WarpObject, self.mario.num_lives);
                        w.node = crate::level::warp::WarpNode::Id(node_id);
                        if self.level.resolve_warp(&w).is_some() {
                            self.mario.riding_shell = false;
                            self.mario.visible = false;
                            self.mario
                                .set_action(crate::mario::full_actions::catalog::ACT_DISAPPEARED);
                            self.mario.warp = w;
                            ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
                        }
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
                } else if let Some(secret_idx) = world_ev.collected_star_slot.filter(|&s| s < 7) {
                    save.collect_castle_secret_star(secret_idx);
                    self.mario.num_stars = i16::from(save.file().total_stars());
                }
            }
            ev.guardar_partida = true;
            ev.push_sfx(crate::audio::SoundEffect::Star);
        }
        let es_salida_muerte_o_spawn = ev.cambio_de_area
            || matches!(
                self.mario.action,
                crate::level::spawn::ids::ACT_DEATH_EXIT
                    | crate::level::spawn::ids::ACT_UNUSED_DEATH_EXIT
                    | crate::level::spawn::ids::ACT_FALLING_DEATH_EXIT
                    | crate::level::spawn::ids::ACT_SPECIAL_DEATH_EXIT
                    | crate::mario::cutscene::exits::ACT_DEATH_EXIT_LAND
                    | crate::level::spawn::ids::ACT_SPAWN_SPIN_AIRBORNE
                    | crate::level::spawn::ids::ACT_SPAWN_NO_SPIN_AIRBORNE
            );
        if matches!(
            self.mario.action,
            crate::mario::full_actions::catalog::ACT_STAR_DANCE_EXIT
                | crate::mario::full_actions::catalog::ACT_STAR_DANCE_NO_EXIT
                | crate::mario::cutscene::exits::ACT_STAR_DANCE_WATER
        ) && self.mario.action_timer == 42
        {
            ev.push_sfx(crate::audio::SoundEffect::MarioHereWeGo);
        }
        if self.mario.num_coins > prev_coins {
            ev.push_sfx(crate::audio::SoundEffect::Coin);
        }
        if !es_salida_muerte_o_spawn && self.mario.health + 0x80 < prev_health {
            ev.push_sfx(crate::audio::SoundEffect::MarioDamage);
        }
        if self.mario.action != prev_action
            && (self.mario.action & crate::mario::actions::ACT_GROUP_MASK)
                == crate::mario::actions::ACT_GROUP_AIRBORNE
            && self.mario.vel.y > 18.0
        {
            ev.push_sfx(
                if self.mario.action == crate::mario::actions::ACT_TRIPLE_JUMP
                    || self.mario.action == crate::mario::actions::ACT_LONG_JUMP
                {
                    crate::audio::SoundEffect::MarioYahoo
                } else {
                    crate::audio::SoundEffect::MarioJump
                },
            );
        }
        if self.mario.action != prev_action
            && matches!(
                self.mario.action,
                crate::mario::cutscene::door_ids::ACT_PULLING_DOOR
                    | crate::mario::cutscene::door_ids::ACT_PUSHING_DOOR
                    | crate::mario::cutscene::door_ids::ACT_ENTERING_STAR_DOOR
            )
        {
            ev.push_sfx(crate::audio::SoundEffect::DoorOpen);
        }
        // `door.inc.c:36,42` (`oTimer == 70` en puertas normales `1|2`, `oTimer == 30` en puertas
        // warp `3|4`) y `star_door.inc.c:46` (`action == 3, timer == 1`): `door_step` resetea
        // `action = 0, timer = 0` al alcanzar `reset_timer` (`79`/`39`), por lo que comprobar
        // `reset_timer` tras `step_with_env` jamás disparaba `DoorClose`.
        if self.objects.active_objects().any(|o| match o.state {
            crate::objects::ObjectState::Door {
                kind: crate::objects::door::DoorKind::Normal | crate::objects::door::DoorKind::Warp,
                state,
            } => {
                (matches!(state.action, 1 | 2) && state.timer == 70)
                    || (matches!(state.action, 3 | 4) && state.timer == 30)
            }
            crate::objects::ObjectState::Door {
                kind: crate::objects::door::DoorKind::Star,
                state,
            } => state.action == 3 && state.timer == 1,
            _ => false,
        }) {
            ev.push_sfx(crate::audio::SoundEffect::DoorClose);
        }
        if self.mario.take_step_sfx() {
            ev.push_sfx(crate::audio::SoundEffect::MarioStep);
        }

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
        let this_lvl = &self.level;
        let ok = self.mario.place_at_spawn(&punto, 0, &grid, |x, z| {
            if this_lvl.water_box_count > 0 {
                this_lvl.find_water_level(x, z)
            } else {
                rm64_assets::collision::find_water_level(carpeta, area, x, z)
            }
        });
        if ok && self.mario.action == crate::level::spawn::ids::ACT_WARP_DOOR_SPAWN {
            self.objects.bind_nearest_door_for_spawn(&mut self.mario);
        }
        ok
    }

    /// Ejecuta `check_instant_warp` (`src/game/level_update.c:530-563`, `DAT-01` / `NIV-02`):
    /// cuando Mario pisa `SURFACE_INSTANT_WARP_1B..=1E`, traslada de inmediato a Mario y a la
    /// cámara por `(dx, dy, dz)` y cambia de área sin interrumpir la acción física ni las monedas.
    pub fn check_instant_warp(
        &mut self,
        save: &SaveFile,
        archivo: Option<&rm64_assets::AssetArchive<'static>>,
        ev: &mut EventosFrame,
    ) -> bool {
        if self.level.level == crate::level::LevelId::CastleInside && save.total_stars() >= 70 {
            return false;
        }
        let grid_dyn = self
            .level_surfaces
            .grid()
            .con_dinamica(&self.colision_dinamica);
        let Some(raw_type) = self.mario.floor.and_then(|s| grid_dyn.surface_type_raw(s)) else {
            return false;
        };
        if !(0x1B..=0x1E).contains(&raw_type) {
            return false;
        }
        let idx = raw_type - 0x1B;
        let Some(iw) =
            rm64_assets::warps::instant_warp(self.level.level as u8, self.level.area_index, idx)
        else {
            return false;
        };
        if iw.dest_area == 0 {
            return false;
        }
        let (dx, dy, dz) = (
            f32::from(iw.displacement.0),
            f32::from(iw.displacement.1),
            f32::from(iw.displacement.2),
        );
        self.mario.pos.x += dx;
        self.mario.pos.y += dy;
        self.mario.pos.z += dz;
        self.mario.gfx_pos = self.mario.pos;

        let cam_yaw = self.camera.yaw;
        if iw.dest_area != self.level.area_index {
            let keep_act = self.level.curr_act;
            let keep_thi = self.level.thi_water_drained;
            let nivel = self.level.level;
            self.plataforma_de_mario = None;
            self.level.enter_area(nivel, iw.dest_area);
            self.level.curr_act = keep_act;
            self.level.thi_water_drained = keep_thi;
            self.level.apply_save_environment(save);
            if let Some(carpeta) = nivel.folder() {
                let _ = self.level_surfaces.load_area(carpeta, iw.dest_area);
            }
            self.level.inform_mario(&mut self.mario);
            if let Some(a) = archivo {
                self.poblar_area_con_partida(a, nivel as u8, iw.dest_area, save);
            } else {
                self.objects = ObjectPool::VACIO;
            }
            ev.cambio_de_area = true;
        }

        self.camera.pos.x += dx;
        self.camera.pos.y += dy;
        self.camera.pos.z += dz;
        self.camera.visual_pos_y += dy;
        self.camera.focus.x += dx;
        self.camera.focus.y += dy;
        self.camera.focus.z += dz;
        self.camera.yaw = cam_yaw;
        true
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
