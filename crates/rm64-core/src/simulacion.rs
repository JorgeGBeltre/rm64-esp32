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
    /// Si el nivel o área activa cambió (actualizar pista musical y telemetría).
    pub cambio_de_area: bool,
    /// Si Mario pidió persistir la partida en memoria no volátil.
    pub guardar_partida: bool,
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
        let mut n = 0;
        for s in archivo.spawns_de(nivel, area) {
            let pos = Vec3f::new(
                f32::from(s.pos[0]),
                f32::from(s.pos[1]),
                f32::from(s.pos[2]),
            );
            if self
                .objects
                .spawn_del_nivel_con_param(
                    pos,
                    crate::objects::BehaviorType::from_u8(s.behavior),
                    s.model,
                    s.yaw,
                    s.bhv,
                    s.param,
                )
                .is_some()
            {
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
        if pause.paused || input.just_pressed(crate::buttons::START) {
            if let Some((dest_nivel, dest_area, dest_nodo)) = pause.step_input(input) {
                self.entrar_en_area(dest_nivel, dest_area, archivo);
                self.colocar_a_mario(dest_nivel, dest_area, dest_nodo);
                self.camera.manual_yaw = 0;
                self.camera.update(self.mario.pos, self.mario.face_angle.0);
                ev.cambio_de_area = true;
                ev.sfx = Some(crate::audio::SoundEffect::PowerUp);
            }
            if pause.paused {
                return ev;
            }
        }

        let prev_coins = self.mario.num_coins;
        let prev_stars = self.mario.num_stars;
        let prev_health = self.mario.health;
        let prev_action = self.mario.action;
        let nivel_prev = (self.level.level, self.level.area_index);

        // 2. Controles C de cámara Lakitu antes del paso físico.
        self.camera.apply_c_buttons(input);

        // 3. Paso determinista del motor (sirve `pending_warp` al principio del frame).
        self.paso(input, save.file());

        // Si `serve_warp` acaba de cambiar de nivel o área (p. ej. puertas del Castillo, salida
        // con Estrella o muerte), repoblamos los objetos del área nueva.
        if (self.level.level, self.level.area_index) != nivel_prev {
            if let Some(a) = archivo {
                self.poblar_area(a, self.level.level as u8, self.level.area_index);
            } else {
                self.objects = ObjectPool::VACIO;
            }
            self.camera.manual_yaw = 0;
            ev.cambio_de_area = true;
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

        // 6. Cierre de diálogos automáticos (bienvenida al Castillo o puertas bloqueadas) al
        //    pulsar A/B o tras 75 frames (2.5 s) para que Mario nunca quede bloqueado sin UI modal.
        if self.mario.dialog_id != crate::dialog::DIALOG_NONE {
            *dialog_timer = dialog_timer.saturating_add(1);
            if input.just_pressed(crate::buttons::A | crate::buttons::B) || *dialog_timer >= 75 {
                self.mario.dialog_id = crate::dialog::DIALOG_NONE;
                *dialog_timer = 0;
            }
        } else {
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
                self.camera.manual_yaw = 0;
                self.camera.update(self.mario.pos, self.mario.face_angle.0);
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

        // 8. Sincronizar estrellas recolectadas con `SaveSession` y disparar SFX reactivos.
        if self.mario.num_stars > prev_stars {
            if let Some(course) = self.level.level.course() {
                let star_idx = (self.mario.num_stars - 1).clamp(0, 6) as usize;
                save.collect_star(course as usize, star_idx);
            }
            ev.guardar_partida = true;
            ev.sfx = Some(crate::audio::SoundEffect::Star);
        } else if self.mario.num_coins > prev_coins {
            ev.sfx = Some(crate::audio::SoundEffect::Coin);
        } else if self.mario.health + 0x80 < prev_health {
            ev.sfx = Some(crate::audio::SoundEffect::MarioDamage);
        } else if self.mario.action != prev_action
            && (self.mario.action & crate::mario::actions::ACT_GROUP_MASK)
                == crate::mario::actions::ACT_GROUP_AIRBORNE
            && self.mario.vel.y > 18.0
        {
            ev.sfx = Some(crate::audio::SoundEffect::MarioJump);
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
        self.mario.place_at_spawn(&punto, 0, &grid, |x, z| {
            rm64_assets::collision::find_water_level(carpeta, area, x, z)
        })
    }
}
