//! Runner del motor de juego para la plataforma host (PC / x86-64).
//!
//! Conduce el bucle de juego conectando `rm64-core`, `rm64-assets` y `rm64-render`.

use rm64_assets::DrawList;
use rm64_core::collision::{Surface, SurfaceType};
use rm64_core::draw::FrameDrawListBuilder;
use rm64_core::level::LevelId;
use rm64_core::save::{SaveReport, SaveSession};
use rm64_core::simulacion::Simulacion;
use rm64_core::{ControllerState, InputSource, TraceFrame};

use crate::save_disk::DiskFlash;
use rm64_math::Vec3f;
use rm64_render::{Renderer, SoftwareRenderer};

/// Frecuencia de simulación, en Hz. Ver ADR-010.
///
/// El juego original simula a 30 Hz y su física asume ese paso: las constantes de
/// gravedad, aceleración y fricción están calibradas **por frame**, no por segundo. Con
/// delta variable se pierde la fidelidad que justifica el proyecto entero, y además la
/// simulación deja de ser determinista, lo que invalida los golden traces.
pub const FRAME_RATE_HZ: u32 = 30;

/// Duración de un frame de simulación, en microsegundos.
///
/// `1_000_000 / 30` no es exacto (33333.33…), y el resto importa: acumular 33_333 µs por
/// frame pierde ~1 frame cada 3000, o sea uno cada 100 segundos. Por eso el acumulador de
/// [`FixedTimestep`] trabaja en nanosegundos.
pub const FRAME_TIME_US: u64 = 1_000_000 / FRAME_RATE_HZ as u64;

/// Conductor del bucle de juego en la plataforma Host (ADR-021).
pub struct HostRunner {
    /// El juego: Mario, objetos, colisión, cámara, nivel y azar.
    ///
    /// # Va entero y no en campos sueltos
    ///
    /// El orden de las cosas dentro de un frame **es** la física, y estaba escrito solo aquí, en
    /// un crate `std` que la placa no puede usar. Meter el juego en la placa habría pedido
    /// escribirlo otra vez, y dos copias del orden del frame se separan en cuanto alguien toca
    /// una — el mismo argumento que hace `escenas.rs` para las escenas del bench.
    ///
    /// Ahora vive en [`rm64_core::simulacion::Simulacion`] y las dos plataformas la llaman. Aquí
    /// queda lo que de verdad es del anfitrión: guardar en disco, la pantalla de curso completado
    /// y el renderizador.
    pub sim: Simulacion,
    /// La pantalla de curso completado, cuando está en pantalla.
    ///
    /// La abre la escena de salida de Mario y la cierra el jugador al elegir. Mientras no
    /// haya ninguna, nadie escribe la opción y Mario espera — que es lo que hace la
    /// referencia.
    pub course_complete: Option<rm64_core::level::course_complete::CourseCompleteScreen>,

    /// La partida guardada, y si difiere de lo que hay en el disco.
    ///
    /// Vive aquí y no con Mario porque **el fichero no es suyo**: Mario pide que se guarde y
    /// esta capa lo hace, igual que con los avisos de nivel.
    ///
    /// Es una [`SaveSession`] y no un `SaveFile` a pelo porque la petición de guardado se
    /// repite en cada frame mientras dura la escena de salida, y sin la marca de «hay cambios»
    /// cada frame gastaría una ranura del cuaderno.
    pub save: SaveSession,

    /// Dónde se persiste la partida, si es que se persiste.
    ///
    /// **`None` por defecto, y eso no es pereza.** Los golden traces se generan con
    /// `HostRunner::new()`: si esta capa cargara una partida del disco, el mismo `.inp` daría
    /// dos traces distintos según lo que hubiera guardado, y el determinismo que hace útiles
    /// los traces se acabaría ahí. Persistir es algo que hay que pedir, con
    /// [`HostRunner::con_partida`].
    pub almacen: Option<DiskFlash>,

    /// Qué pasó en el último volcado que llegó a escribir.
    ///
    /// `None` mientras no se haya escrito nada. No se limpia: es información para enseñar, no
    /// estado del juego.
    pub ultimo_guardado: Option<SaveReport>,

    /// Por qué falló el último volcado, si falló.
    ///
    /// **Un guardado que falla no interrumpe la partida**: el juego sigue y los cambios quedan
    /// pendientes para el siguiente intento. Pero tiene que quedar constancia en algún sitio, o
    /// el jugador se entera al reiniciar.
    pub error_de_guardado: Option<std::io::ErrorKind>,
    /// Si la última petición de guardado pedía además volver a la pantalla de inicio.
    ///
    /// Se anota y no se sirve: **no hay pantalla de inicio todavía**. Fingir que se vuelve
    /// dejaría al juego en un sitio inventado; anotarlo deja el dato donde se ve.
    pub quit_requested: bool,
    /// Lista de comandos de dibujo.
    pub draw_list: DrawList,
    /// El blob de geometría, si se ha cargado.
    pub assets: Option<rm64_assets::AssetArchive<'static>>,
    /// Si `step_frame` actualiza automáticamente el cielo/skybox del nivel cargado con `entrar_en_area`.
    usar_cielo_nivel: bool,
    /// Renderizador por software.
    pub renderer: SoftwareRenderer,
}

impl Default for HostRunner {
    fn default() -> Self {
        // `from_f32` y no `new`: la geometría de la referencia viene en enteros `i16`, y el
        // test punto-en-triángulo opera sobre ellos. Este suelo de prueba se trunca igual
        // que lo haría la geometría real, para que el nivel de prueba no se comporte de
        // forma distinta al de verdad.
        let floor = Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");

        let mut sim = Simulacion::new();
        sim.level_surfaces.push(floor);

        Self {
            sim,
            course_complete: None,
            save: SaveSession::new(),
            almacen: None,
            ultimo_guardado: None,
            error_de_guardado: None,
            quit_requested: false,
            draw_list: DrawList::new(),
            assets: None,
            usar_cielo_nivel: false,
            renderer: SoftwareRenderer::new(),
        }
    }
}

impl HostRunner {
    /// Crea un nuevo runner con la posición inicial de Mario y nivel básico.
    ///
    /// **Sin persistencia.** Ver [`HostRunner::con_partida`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Carga el blob de geometría desde un fichero.
    ///
    /// # Por qué los bytes se filtran a propósito
    ///
    /// `AssetArchive` mira el blob sin copiarlo, así que necesita que los bytes vivan tanto como
    /// él. En la placa eso sale gratis —el blob **está** en la flash y se lee mapeado, ADR-009—
    /// pero en el anfitrión hay que leerlo a memoria y decidir quién lo posee.
    ///
    /// Se filtra con `Box::leak`: se carga una vez al arrancar y vive hasta que el programa
    /// termine, que es exactamente su ciclo de vida real. La alternativa —darle un tiempo de
    /// vida al runner— contagiaría el parámetro a todo lo que lo contiene a cambio de liberar
    /// dos megabytes en el instante justo antes de que el proceso muera.
    ///
    /// # Errors
    ///
    /// Si el fichero no se puede leer, o si no es un blob válido.
    pub fn cargar_assets(&mut self, ruta: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        let bytes: &'static [u8] = std::fs::read(ruta)?.leak();

        let archive = rm64_assets::AssetArchive::parse(bytes).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "no es un blob de assets de RM64",
            )
        })?;

        self.set_assets(archive);
        Ok(())
    }

    /// Conecta un archivo de assets ya mapeado en memoria estática.
    pub fn set_assets(&mut self, archive: rm64_assets::AssetArchive<'static>) {
        self.renderer.set_assets(archive);
        self.assets = Some(archive);
    }

    /// Entra en un área: su colisión, su terreno y sus objetos.
    ///
    /// Devuelve `(superficies, objetos)`.
    ///
    /// # Las tres cosas van juntas o no va ninguna
    ///
    /// Hasta ahora esto no existía y cada binario hacía su propia media entrada. `ver --nivel 9`
    /// ponía el nivel, cargaba las mallas y poblaba los objetos —y **no cargaba la colisión**:
    /// se veía la montaña de Bob-omb entera con Mario andando sobre el triángulo de prueba de
    /// 2.000 unidades que trae `HostRunner::new`, flotando por encima del terreno dibujado.
    ///
    /// Tampoco corría `enter_area`, así que el tipo de terreno se quedaba en hierba y los cinco
    /// toboganes del juego —la Rampa Secreta, Cool Cool Mountain y las tres de Tall Tall
    /// Mountain— se recorrían andando, porque lo que los hace resbalar es el terreno del área y
    /// no la superficie.
    ///
    /// Son tres llamadas en el orden correcto, y por eso están en un sitio: para no volver a
    /// escribirlas mal por separado en el siguiente binario.
    pub fn entrar_en_area(&mut self, nivel: LevelId, area: u8) -> (usize, usize) {
        self.usar_cielo_nivel = true;
        let res = self.sim.entrar_en_area_con_partida(
            nivel,
            area,
            self.save.file(),
            self.assets.as_ref(),
        );
        self.sim.level.apply_save_environment(self.save.file());
        res
    }

    /// Entra en un área y coloca a Mario en uno de sus puntos de aparición.
    ///
    /// Devuelve `(superficies, objetos, colocado)`.
    ///
    /// # Colocar a Mario es parte de entrar, y no es opcional
    ///
    /// Un área de la referencia no está centrada en el origen: el suelo de Jolly Roger Bay
    /// empieza a mil unidades de altura y el de la Rampa Secreta a siete mil. Cargar la
    /// geometría y dejar a Mario en `(0, 0, 0)` lo deja dentro de una pared, bajo el mapa o
    /// cayendo, según el área — y el trace que salga de ahí describe una caída, no la mecánica
    /// que la secuencia de entrada quería ejercitar.
    ///
    /// El punto sale de la tabla de la referencia y la colocación es la suya
    /// (`MarioState::place_at_spawn`), que además baja a Mario al suelo y le mira el agua.
    pub fn entrar_y_colocar(&mut self, nivel: LevelId, area: u8, nodo: u8) -> (usize, usize, bool) {
        let (superficies, objetos) = self.entrar_en_area(nivel, area);

        let Some(punto) = rm64_assets::warps::spawn_point(nivel as u8, area, nodo) else {
            return (superficies, objetos, false);
        };

        let carpeta = nivel.folder().unwrap_or("");
        let grid = self.sim.level_surfaces.grid();
        let colocado = self.sim.mario.place_at_spawn(&punto, 0, &grid, |x, z| {
            rm64_assets::collision::find_water_level(carpeta, area, x, z)
        });

        (superficies, objetos, colocado)
    }

    /// Mete en el mundo los objetos que el nivel declara para el área activa.
    ///
    /// # Se llama al entrar en un área, no cada frame
    ///
    /// Cada llamada instancia los objetos otra vez; llamarla dos veces duplica el mundo. La
    /// referencia los crea al cargar el área y por eso no hay riesgo de que se repitan.
    ///
    /// Devuelve cuántos entraron. Menos de los declarados significa que el pool se llenó, que
    /// es un dato del presupuesto y no un error del que recuperarse.
    pub fn poblar_area(&mut self) -> usize {
        let Some(archive) = self.assets else {
            return 0;
        };

        let nivel = self.sim.level.level as u8;
        let area = self.sim.level.area_index;
        self.sim
            .poblar_area_con_partida(&archive, nivel, area, self.save.file())
    }

    /// Cuántos objetos **declara** el nivel para el área activa (incluyendo hijos deterministas
    /// expandidos al poblar el área), hayan entrado o no.
    ///
    /// Comparado con lo que devuelve [`HostRunner::poblar_area`], la diferencia es lo que el
    /// pool no pudo aceptar. Sin este número, un área que se pasa de `MAX_OBJECTS` se ve igual
    /// que una que cabe: los dos casos dan un mundo poblado y solo uno está completo.
    #[must_use]
    pub fn spawns_declarados(&self) -> usize {
        let act_bit = 1_u8 << self.sim.level.curr_act.clamp(1, 6).saturating_sub(1);
        let save_file = self.save.file();
        let beat_bowser2 = (save_file.flags
            & (rm64_core::objects::door_interact::save_flags::HAVE_KEY_2
                | rm64_core::objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR))
            != 0;
        let total_stars = save_file.total_stars();
        self.assets.as_ref().map_or(0, |a| {
            a.spawns_de(self.sim.level.level as u8, self.sim.level.area_index)
                .filter(|s| {
                    s.acts == 0 || s.acts == 0x1F || s.acts == 0x3F || (s.acts & act_bit) != 0
                })
                .filter_map(|s| {
                    let bhv_name = rm64_assets::behaviors::BEHAVIORS
                        .get(s.bhv as usize)
                        .map(|(nm, _)| *nm)
                        .unwrap_or("");
                    let raw_toad_dlg = if s.bhv_params != 0 {
                        ((s.bhv_params >> 24) & 0xFF) as u8
                    } else {
                        s.param
                    };
                    let toad_missing_stars = bhv_name == "bhvToadMessage"
                        && ((raw_toad_dlg == 82 && total_stars < 12)
                            || (raw_toad_dlg == 76 && total_stars < 25)
                            || (raw_toad_dlg == 83 && total_stars < 35));
                    let mips_active = (total_stars >= 15 && (save_file.flags & (1 << 27)) == 0)
                        || (total_stars >= 50 && (save_file.flags & (1 << 28)) == 0);
                    if (matches!(bhv_name, "bhvBowsersSub" | "bhvBowserSubDoor") && beat_bowser2)
                        || (bhv_name == "bhvDDDPole" && !beat_bowser2)
                        || toad_missing_stars
                        || (bhv_name == "bhvMips" && !mips_active)
                        || (bhv_name == "bhvYoshi" && total_stars < 120)
                        || (bhv_name == "bhvHiddenAt120Stars" && total_stars >= 120)
                    {
                        return None;
                    }
                    Some(
                        1 + match bhv_name {
                            "bhvCheckerboardElevatorGroup"
                            | "bhvScuttlebugSpawn"
                            | "bhvBitFSSinkingCagePlatform"
                            | "bhvChainChomp" => 1,
                            "bhvEyerokBoss" => 2,
                            "bhvHauntedBookshelfManager"
                            | "bhvGoombaTripletSpawner"
                            | "bhvBigBullyWithMinions"
                            | "bhvWigglerHead" => 3,
                            "bhvPyramidTop" | "bhvControllablePlatform" => 4,
                            "bhvLLLBowserPuzzle" => 14,
                            _ => 0,
                        },
                    )
                })
                .sum()
        })
    }

    /// Cuántas mallas trae el blob cargado, si hay alguno.
    ///
    /// Sirve para que quien lo cargue pueda decir en voz alta lo que tiene, en vez de descubrir
    /// una pantalla vacía y no saber si falta el fichero o falta la geometría.
    #[must_use]
    pub fn assets_mallas(&self) -> Option<usize> {
        self.assets.as_ref()?.meshes().map(<[_]>::len)
    }

    /// Crea un runner que carga la partida de un fichero y guarda en él.
    ///
    /// Que el fichero no exista **no es un error**: es la primera partida. Lo que sí es un
    /// error es no poder leerlo, y entonces se devuelve en vez de empezar de cero en silencio:
    /// arrancar con una partida vacía porque el disco falló es la forma más rápida de que un
    /// jugador pierda ciento veinte estrellas sin que nadie se lo diga.
    ///
    /// # Errors
    ///
    /// Lo que devuelva el sistema de ficheros al leer.
    pub fn con_partida(ruta: impl AsRef<std::path::Path>) -> std::io::Result<Self> {
        let mut almacen = DiskFlash::new(ruta);
        let save = SaveSession::load(&mut almacen)?;

        Ok(Self {
            save,
            almacen: Some(almacen),
            ..Self::default()
        })
    }

    /// Ejecuta un frame **de simulación**, sin renderizar.
    ///
    /// Separado de [`HostRunner::step_frame`] porque ADR-010 exige *frame skip*: cuando el
    /// render no llega, se saltan frames de presentación pero **nunca** se altera el paso
    /// de simulación. Con las dos fases fundidas en una función eso sería imposible de
    /// expresar.
    ///
    /// Y hay una segunda razón, más importante para M0: los golden traces registran
    /// simulación, no render. Un replay que compare traces debe poder correr miles de
    /// frames sin rasterizar un solo píxel.
    pub fn step_simulation(&mut self, input: ControllerState) {
        // **El frame vive en `rm64_core::simulacion`, no aquí.**
        //
        // El orden de las cosas dentro de un frame es la física, y la placa necesita el mismo.
        // Estaba escrito solo en este fichero, que es `std`: meter el juego en la placa habría
        // pedido una segunda copia, y dos copias del orden del frame se separan.
        //
        // Lo que queda aquí es lo del anfitrión: la pantalla de curso completado y el guardado
        // en disco, que la placa resuelve de otra forma.
        self.sim.paso(&input, self.save.file());

        self.paso_pantalla_de_curso(&input);
        self.atender_peticiones();
    }
    /// Un frame de la pantalla de curso completado.
    ///
    /// # La opción elegida es pegajosa
    ///
    /// La pantalla devuelve «ninguna» todos los frames menos uno, y **solo ese valor distinto
    /// de ninguna se copia**. Mario la consulta durante muchos frames —espera a que su
    /// animación de celebración acabe—, así que sin esa pegajosidad la elección se perdería
    /// entre el frame en que se pulsa y el frame en que se mira.
    fn paso_pantalla_de_curso(&mut self, input: &ControllerState) {
        // La escena de salida es la que la abre.
        if self.sim.mario.action == rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG
            && self.course_complete.is_none()
        {
            self.course_complete =
                Some(rm64_core::level::course_complete::CourseCompleteScreen::new());
            // Y al abrirla se limpia la elección anterior, que si no seguiría pegada.
            self.sim.mario.save_option = rm64_core::level::menu::MenuOption::None;
        }

        let Some(pantalla) = self.course_complete.as_mut() else {
            return;
        };

        let confirmar = input.buttons & (rm64_core::buttons::A | rm64_core::buttons::START) != 0;
        let salida = pantalla.step(
            i32::from(self.sim.mario.num_coins),
            i16::from(input.stick_y),
            confirmar,
        );

        self.sim.mario.num_lives += salida.lives_gained as i8;

        if salida.chosen != rm64_core::level::menu::MenuOption::None {
            self.sim.mario.save_option = salida.chosen;
            self.course_complete = None;
        }
    }

    /// Atiende lo que Mario haya pedido este frame.
    ///
    /// **Un solo sitio, y lo vacía todo.** Antes eran cinco comprobaciones repartidas y
    /// añadir una sexta obligaba a acordarse de drenarla; ahora una petición nueva es un campo
    /// en la nota y una línea aquí.
    ///
    /// Va al final del frame porque las peticiones se anotan durante él. El aviso de nivel es
    /// la excepción: se aparta para servirlo **al principio del siguiente**, que es el orden de
    /// la referencia.
    fn atender_peticiones(&mut self) {
        let pedidos = self.sim.mario.requests.take();

        if let Some(bandera) = pedidos.door_open {
            self.sim.objects.request_door_open(bandera);
        }

        // Marcar una puerta y gastar una llave son cosas distintas, y abrir una puerta con
        // llave hace las dos a la vez. Las dos encienden además «la partida existe»: esa
        // bandera la pone el progreso, nunca el guardado.
        self.save
            .apply_flags(pedidos.set_flags, pedidos.clear_flags);

        if let Some(peticion) = pedidos.save {
            if peticion.write {
                self.volcar_partida();
            }
            self.quit_requested |= peticion.quit;
        }

        // Y el aviso espera al frame siguiente, en la capa que lo sirve.
        self.sim.level.pending_warp = pedidos.warp;

        // El espejo que Mario lee para saber si la puerta ya se cerró.
        self.sim.objects.refresh_used_door(&mut self.sim.mario);
    }

    /// Escribe la partida al disco, si hay dónde y si hay algo que escribir.
    ///
    /// # Los dos «si» son los que hacen esto barato
    ///
    /// La petición de guardado se reemite en **cada frame** mientras dura la escena de salida:
    /// sin la marca de cambios pendientes, dos segundos de escena gastarían el cuaderno entero
    /// y forzarían un borrado para escribir sesenta veces los mismos bytes.
    ///
    /// # Un fallo no corta la partida
    ///
    /// Se anota y se sigue. Los cambios quedan pendientes, así que el siguiente guardado vuelve
    /// a intentarlo; abortar el frame por un error de disco sería peor que no haber guardado.
    fn volcar_partida(&mut self) {
        let Some(almacen) = self.almacen.as_mut() else {
            return;
        };

        match self.save.flush(almacen) {
            Ok(Some(informe)) => {
                self.ultimo_guardado = Some(informe);
                self.error_de_guardado = None;
            }
            // Nada que escribir: la partida ya estaba en el disco tal cual.
            Ok(None) => {}
            Err(e) => self.error_de_guardado = Some(e.kind()),
        }
    }

    /// Captura el estado actual como frame de trace.
    ///
    /// Se toma **después** de `step_simulation`, así que refleja el estado resultante del
    /// frame, que es la convención de los volcados de la referencia.
    #[must_use]
    pub fn capture_trace(&self, input: ControllerState) -> TraceFrame {
        // `frame - 1` porque `step_simulation` ya lo incrementó: el frame que se acaba de
        // simular es el anterior al contador actual. Un off-by-one aquí desplazaría el
        // trace entero y `trace-diff` señalaría divergencia en el frame 0.
        TraceFrame::capture(self.sim.frame.saturating_sub(1), input, &self.sim.mario)
    }

    /// Reproduce una secuencia completa y devuelve su trace.
    ///
    /// Es el camino que cierra el Definition of Done de M0: entrada reproducible →
    /// simulación → trace comparable. No renderiza, por lo dicho en
    /// [`HostRunner::step_simulation`].
    ///
    /// Consume la secuencia hasta agotarla. Si se agota antes de `max_frames`, el trace
    /// sale más corto — y eso es deliberado: `trace-diff` lo reporta como divergencia de
    /// longitud, que es un fallo con nombre, en lugar de rellenar con neutro y producir un
    /// trace de la longitud correcta con datos equivocados.
    pub fn run_replay<I: InputSource>(&mut self, input: &mut I, frames: usize) -> Vec<TraceFrame> {
        let mut trace = Vec::with_capacity(frames);

        for _ in 0..frames {
            let state = input.poll();
            self.step_simulation(state);
            trace.push(self.capture_trace(state));
        }

        trace
    }

    /// Ejecuta un frame del motor: procesa entrada, física, cámara, objetos y renderizado.
    pub fn step_frame(&mut self, input: ControllerState) -> &DrawList {
        // 1-3. Simulación. Delegada para que no haya dos copias del orden de actualización:
        // si `run_replay` y `step_frame` simularan por caminos distintos, un golden trace
        // podría pasar mientras el juego real se comporta de otra forma — el peor modo de
        // fallo posible para la maquinaria de fidelidad.
        self.step_simulation(input);

        // 4. Construir DrawList (ADR-005 / ADR-021)
        //
        // `transform` sale de aquí como modelo→mundo; la cámara la aplica el renderizador. Con
        // las dos metiéndola se aplicaría dos veces, y eso no da error: da una imagen imposible.
        if let Some(r) = self
            .sim
            .mario
            .floor
            .and_then(|s| self.sim.level_surfaces.surface_room(s))
            .filter(|&r| r > 0)
        {
            self.sim.level.current_room = r;
        }
        let water_deltas = self.sim.level.water_box_deltas();
        FrameDrawListBuilder::build_full_with_view_and_water_boxes(
            self.assets.as_ref(),
            rm64_core::skeleton::AnimOverrides::const_none(),
            self.sim.level.level as u8,
            self.sim.level.area_index,
            self.sim.level.current_room,
            self.sim.frame,
            &self.sim.mario,
            Some(&self.sim.cap_state),
            &self.sim.objects,
            None,
            &water_deltas,
            false,
            &mut self.draw_list,
        );

        // Y la cámara del frame, que el renderizador compone una sola vez.
        //
        // `mul` y no `mul_affine`: la proyección no es afín —su última columna lleva el −1 que
        // produce la W— y el producto afín de la referencia descarta justo esos términos.
        let proyeccion = rm64_math::Mat4::perspective(
            45.0,
            rm64_render::geometry::WIDTH as f32 / rm64_render::geometry::HEIGHT as f32,
            100.0,
            20_000.0,
            1.0,
        );
        // Las dos por separado: el billboard se construye desde la de cámara y del producto ya
        // hecho no se puede sacar. Ver `SoftwareRenderer::set_view_and_projection`.
        self.renderer
            .set_view_and_projection(self.sim.camera.view_matrix(), proyeccion);
        if self.usar_cielo_nivel {
            if let Some(solid) = self
                .sim
                .level
                .level
                .solid_backdrop_for_area(self.sim.level.area_index)
            {
                self.renderer.set_clear_color(solid);
            } else {
                let (cielo_sup, cielo_inf) = self.sim.level.level.sky_gradient();
                self.renderer.set_sky_gradient(cielo_sup, cielo_inf);
                self.renderer.set_skybox(
                    self.sim
                        .level
                        .level
                        .skybox_for_area(self.sim.level.area_index),
                    self.sim.camera.yaw.0,
                    self.sim.camera.sky_pitch(),
                );
            }
        }

        let scroll_u = ((self.sim.frame.wrapping_mul(12)) & 0x3FF) as i16;
        let scroll_v = ((self.sim.frame.wrapping_mul(20)) & 0x3FF) as i16;
        self.renderer.set_uv_scroll(scroll_u, scroll_v);
        // 5. Renderizar Frame (Software Tile Renderer M5)
        self.renderer.begin_frame();
        self.renderer.draw(&self.draw_list);
        self.renderer.end_frame();

        &self.draw_list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_host_runner_ejecuta_ciclo_de_frame_completo() {
        let mut runner = HostRunner::new();
        let input = ControllerState {
            stick_x: 0,
            stick_y: 40,
            buttons: 0,
            buttons_pressed: 0,
        };

        // Ejecutar 10 frames de prueba.
        //
        // **Sin blob la lista sale vacía, y eso es lo correcto.** Antes se afirmaba lo
        // contrario porque el constructor inventaba una orden con `MeshRef(1)`, una malla que
        // no existe: comprobaba que el motor se inventa geometría, no que dibuje.
        for _ in 0..10 {
            let draw_list = runner.step_frame(input);
            assert!(
                draw_list.cmds().is_empty(),
                "sin assets no hay nada que dibujar"
            );
        }

        // Verificar que Mario se ha movido hacia adelante
        assert!(runner.sim.mario.pos.z > 0.0 || runner.sim.mario.pos.x != 0.0);
    }
}

#[cfg(test)]
mod tests_cableado {
    use super::*;
    use rm64_core::collision::SurfaceType;

    /// Nivel de prueba con suelo y una pared frontal en Z = 500.
    fn con_pared() -> HostRunner {
        let mut r = HostRunner::new();
        r.sim.level_surfaces = rm64_core::collision::LevelSurfaces::new();
        r.sim.level_surfaces.push(
            Surface::from_f32(
                Vec3f::new(-2000.0, 0.0, -2000.0),
                Vec3f::new(0.0, 0.0, 2000.0),
                Vec3f::new(2000.0, 0.0, -2000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano"),
        );
        r
    }

    /// **El bucle real ejecuta los cuartos de paso.**
    ///
    /// Antes de cablearlos, `step` integraba con `pos += vel` y pegaba la Y al suelo. Con
    /// los cuartos de paso, la posición la escribe `perform_ground_step`, que consulta
    /// suelo, techo y paredes cuatro veces por frame.
    ///
    /// La señal observable es que Mario queda **pegado a la altura del suelo** aunque
    /// empiece por encima: eso lo hace la rama de tierra del cuarto de paso, no la
    /// integración vieja.
    #[test]
    fn el_bucle_pega_a_mario_al_suelo_mediante_el_paso_de_tierra() {
        let mut r = con_pared();
        r.sim.mario.pos = Vec3f::new(0.0, 40.0, 0.0);

        r.step_simulation(ControllerState {
            stick_y: 40,
            ..ControllerState::NEUTRAL
        });

        assert_eq!(
            r.sim.mario.pos.y, 0.0,
            "el paso de tierra debería pegar la Y al suelo"
        );
    }

    /// El estado de colisión nuevo llega a `MarioState`.
    ///
    /// `floor` y `floor_normal_y` no existían antes de este cableado. Que estén poblados
    /// tras un frame demuestra que el paso los escribe de vuelta.
    #[test]
    fn el_paso_devuelve_el_estado_de_colision() {
        let mut r = con_pared();

        r.step_simulation(ControllerState::NEUTRAL);

        assert!(
            r.sim.mario.floor.is_some(),
            "debería haber suelo identificado"
        );
        assert_eq!(
            r.sim.mario.floor_info.normal_y, 1.0,
            "el suelo de prueba es plano"
        );
    }

    /// Sin suelo bajo los pies, Mario se queda quieto.
    ///
    /// **No es un hueco: es el comportamiento de la referencia.** La versión anterior de
    /// este comentario decía que Mario se quedaba quieto porque faltaba la capa de
    /// acciones, y que al llegar habría que actualizarlo. La capa ya llegó, y resultó que
    /// la conclusión era otra: `execute_mario_action` sale en cuanto el suelo es nulo,
    /// **antes** de despachar ninguna acción. Caerse del mapa congela a Mario hasta que el
    /// código de fuera de límites actúa; nunca lo manda a caída libre.
    ///
    /// Ese retorno temprano es lo que permite que el resto del código use el suelo sin
    /// comprobarlo, y por eso el paso de tierra puede asumir que existe.
    #[test]
    fn sin_suelo_mario_se_queda_quieto_por_estar_fuera_de_limites() {
        let mut r = HostRunner::new();
        r.sim.level_surfaces = rm64_core::collision::LevelSurfaces::new();
        r.sim.level_surfaces.push(
            Surface::from_f32(
                // Suelo lejano: Mario arranca fuera de él.
                Vec3f::new(9000.0, 0.0, 9000.0),
                Vec3f::new(9000.0, 0.0, 9500.0),
                Vec3f::new(9500.0, 0.0, 9000.0),
                SurfaceType::DEFAULT,
            )
            .expect("el triangulo de prueba tiene plano"),
        );

        let antes = r.sim.mario.pos;
        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(
            r.sim.mario.action,
            rm64_core::mario::actions::ACT_IDLE,
            "fuera de límites no se despacha ninguna acción, así que sigue en reposo"
        );
        assert_eq!(
            r.sim.mario.pos, antes,
            "y como no se despacha nada, tampoco se mueve"
        );
    }

    /// La gravedad del módulo real actúa en el aire.
    ///
    /// Antes había un `-4.0` escrito a mano en `step_airborne`; ahora sale de
    /// `apply_gravity`, con sus ocho ramas. Con la acción de caída libre y sin nada más, la
    /// rama que aplica es la por defecto.
    #[test]
    fn la_gravedad_real_actua_en_el_aire() {
        let mut r = con_pared();
        r.sim.mario.pos = Vec3f::new(0.0, 1000.0, 0.0);
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_FREEFALL);
        r.sim.mario.vel.y = 0.0;

        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(r.sim.mario.vel.y, -4.0, "la rama por defecto resta 4");
    }

    /// Varios frames en el aire caen de forma acumulativa y acaban aterrizando.
    #[test]
    fn cayendo_desde_alto_acaba_aterrizando() {
        let mut r = con_pared();
        r.sim.mario.pos = Vec3f::new(0.0, 800.0, 0.0);
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_FREEFALL);

        for _ in 0..120 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        assert_eq!(
            r.sim.mario.pos.y, 0.0,
            "debería haber aterrizado en el suelo"
        );
    }

    /// La simulación sigue siendo determinista tras el cableado.
    ///
    /// Es la propiedad que sostiene los golden traces, y el cableado es justo el cambio que
    /// podría haberla roto.
    #[test]
    fn el_bucle_cableado_sigue_siendo_determinista() {
        let entrada = ControllerState {
            stick_y: 60,
            ..ControllerState::NEUTRAL
        };

        let mut a = con_pared();
        let mut b = con_pared();

        for _ in 0..200 {
            a.step_simulation(entrada);
            b.step_simulation(entrada);
        }

        assert_eq!(a.sim.mario.pos, b.sim.mario.pos);
        assert_eq!(a.sim.mario.vel, b.sim.mario.vel);
        assert_eq!(a.sim.mario.action, b.sim.mario.action);
    }
}

/// El ciclo completo: morir en un curso y reaparecer en el castillo.
///
/// Estos tests corren el bucle real —el mismo `step_simulation` del juego— sobre la geometría
/// real de la referencia. Es lo único que demuestra que las cinco piezas encajan: el aviso se
/// arma, cuenta, dispara, recarga el área y coloca a Mario. Cada una tiene sus propios tests
/// aparte; ninguno de ellos vería un cable suelto entre dos.
#[cfg(test)]
mod tests_ciclo_de_aviso {
    use super::*;
    use rm64_core::level::warp::WarpOp;

    /// Prepara el runner en un curso real, con su geometría cargada y Mario sobre el suelo.
    fn en_bob() -> HostRunner {
        let mut r = HostRunner::new();

        r.sim.level_surfaces = rm64_core::collision::LevelSurfaces::new();
        let cargadas = r.sim.level_surfaces.load_area("bob", 1);
        assert!(cargadas > 0, "Bob-omb Battlefield debería traer geometría");
        r.sim.level.enter_area(LevelId::Bob, 1);

        // Sobre el suelo del origen, que en BoB existe.
        r.sim.mario.pos = Vec3f::new(0.0, 1000.0, 0.0);
        r
    }

    /// **Morir en Bob-omb Battlefield acaba con Mario en el castillo.**
    ///
    /// El ciclo entero de una vez: armar, contar cuarenta y ocho frames, disparar, recargar
    /// la geometría del castillo y colocar a Mario en el objeto que hay allí.
    #[test]
    fn morir_en_bob_acaba_en_el_castillo() {
        let mut r = en_bob();
        let superficies_bob = r.sim.level_surfaces.len();

        assert!(
            r.sim.mario.warp.trigger(WarpOp::Death, 3),
            "se arma el aviso"
        );

        // Cuarenta y ocho para disparar, y uno más para servirlo: servir es lo primero del
        // frame siguiente, no lo último del que dispara.
        for _ in 0..49 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        assert_eq!(
            r.sim.level.level,
            LevelId::CastleInside,
            "debería estar en el castillo"
        );
        assert_eq!(r.sim.level.area_index, 1);
        assert_ne!(
            r.sim.level_surfaces.len(),
            superficies_bob,
            "y con otra geometría cargada"
        );

        // En el sitio que dice el objeto del castillo, no en el origen.
        assert!(
            (r.sim.mario.pos.x - (-5422.0)).abs() < 1.0,
            "X debería ser la del objeto, es {}",
            r.sim.mario.pos.x
        );
        assert!((r.sim.mario.pos.z - (-461.0)).abs() < 1.0);
    }

    /// **La colocación deja a Mario en la acción del tipo de aparición.**
    ///
    /// Se comprueba sobre el servicio directamente y no tras un frame entero, porque el
    /// frame siguiente lo saca de ahí: ver el test de abajo.
    #[test]
    fn la_colocacion_deja_la_accion_del_tipo_de_aparicion() {
        let mut r = en_bob();

        let mut w = rm64_core::level::warp::DelayedWarp::default();
        w.trigger(WarpOp::Death, 3);
        r.sim.level.pending_warp = Some(w);

        r.sim
            .level
            .serve_warp(&mut r.sim.mario, &mut r.sim.level_surfaces);

        assert_eq!(
            r.sim.mario.action,
            rm64_core::level::spawn::ids::ACT_DEATH_EXIT,
            "morir en un curso saca a Mario del cuadro"
        );
    }

    /// **Morir en un curso lleva a Mario del cuadro al suelo del castillo, entero.**
    ///
    /// Es la cadena completa: agonía, aviso, recarga, aparición cayendo del cuadro,
    /// aterrizaje, y de pie. Antes se cortaba en la aparición porque el grupo de escena no se
    /// despachaba y Mario caía al respaldo.
    #[test]
    fn morir_lleva_a_mario_del_cuadro_al_suelo() {
        let mut r = en_bob();
        r.sim.mario.warp.trigger(WarpOp::Death, 3);
        let vidas = r.sim.mario.num_lives;

        // Hasta el frame de la colocación.
        for _ in 0..49 {
            r.step_simulation(ControllerState::NEUTRAL);
        }
        assert_eq!(
            r.sim.mario.action,
            rm64_core::level::spawn::ids::ACT_DEATH_EXIT,
            "cae del cuadro"
        );

        // Dieciséis frames congelado en el aire, y ni un frame antes.
        for _ in 0..15 {
            r.step_simulation(ControllerState::NEUTRAL);
        }
        assert_eq!(
            r.sim.mario.vel.y, 0.0,
            "durante la espera no hay ni gravedad"
        );

        // Y luego cae hasta tocar suelo.
        let mut aterrizo = false;
        for _ in 0..240 {
            r.step_simulation(ControllerState::NEUTRAL);
            if r.sim.mario.action == rm64_core::mario::cutscene::exits::ACT_DEATH_EXIT_LAND {
                aterrizo = true;
                break;
            }
        }
        assert!(
            aterrizo,
            "debería aterrizar, quedó en {:#010x}",
            r.sim.mario.action
        );

        assert_eq!(r.sim.mario.num_lives, vidas - 1, "morir cuesta una vida");
        // Treinta, no treinta y uno: la acción lo pone a treinta y uno y la actualización
        // de salud, que corre al final del MISMO frame, ya gasta el primero.
        assert_eq!(
            r.sim.mario.heal_counter,
            rm64_core::mario::cutscene::EXIT_HEAL_COUNTER - 1,
            "y deja curación pendiente"
        );

        // Y acaba levantándose.
        let mut de_pie = false;
        for _ in 0..240 {
            r.step_simulation(ControllerState::NEUTRAL);
            if r.sim.mario.action == rm64_core::mario::actions::ACT_IDLE {
                de_pie = true;
                break;
            }
        }
        assert!(
            de_pie,
            "debería levantarse, quedó en {:#010x}",
            r.sim.mario.action
        );
    }

    /// **El aviso se sirve el frame siguiente al que dispara, no el mismo.**
    ///
    /// Armar y contar son lo último de un frame; servir es lo primero del siguiente. Ese
    /// frame de diferencia es visible en el juego: Mario pasa uno más tirado en el sitio.
    #[test]
    fn el_aviso_se_sirve_el_frame_siguiente() {
        let mut r = en_bob();
        r.sim.mario.warp.trigger(WarpOp::Death, 3);

        for _ in 0..48 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        assert!(
            r.sim.level.pending_warp.is_some(),
            "en el 48 ya disparó, pero todavía no se ha servido"
        );
        assert_eq!(r.sim.level.level, LevelId::Bob, "y sigue en BoB");

        r.step_simulation(ControllerState::NEUTRAL);

        assert!(r.sim.level.pending_warp.is_none(), "y en el 49 se consume");
        assert_eq!(r.sim.level.level, LevelId::CastleInside);
    }

    /// **Un aviso dentro de la misma área no recarga geometría.**
    ///
    /// Es la diferencia que más se nota en el ESP32: recargar es leer de flash, y moverse
    /// dentro del área no lee nada.
    #[test]
    fn un_aviso_en_la_misma_area_no_recarga() {
        let mut r = en_bob();

        // El nodo 0x0A de BoB manda a BoB área 1: al mismo sitio.
        let mut w = rm64_core::level::warp::DelayedWarp::default();
        w.trigger(WarpOp::WarpObject, 3);
        w.node = rm64_core::level::warp::WarpNode::Id(0x0A);
        r.sim.level.pending_warp = Some(w);

        let antes = r.sim.level_surfaces.len();
        let destino = r
            .sim
            .level
            .serve_warp(&mut r.sim.mario, &mut r.sim.level_surfaces)
            .expect("resuelve");

        assert_eq!(destino.kind, rm64_core::level::area::WarpType::SameArea);
        assert!(!destino.kind.needs_area_load());
        assert_eq!(
            r.sim.level_surfaces.len(),
            antes,
            "no debería tocar la geometría"
        );

        // Pero a Mario sí lo mueve, al objeto de ese nodo.
        assert!(
            (r.sim.mario.pos.x - (-6558.0)).abs() < 1.0,
            "x = {}",
            r.sim.mario.pos.x
        );
    }

    /// **Un aviso que no resuelve se consume igual.**
    ///
    /// Dejarlo pendiente lo reintentaría cada frame para siempre. Un aviso roto tiene que no
    /// hacer nada, no congelar el juego.
    #[test]
    fn un_aviso_que_no_resuelve_no_se_reintenta() {
        let mut r = en_bob();

        let mut w = rm64_core::level::warp::DelayedWarp::default();
        w.trigger(WarpOp::WarpObject, 3);
        // Un nodo que BoB no declara.
        w.node = rm64_core::level::warp::WarpNode::Id(0x7E);
        r.sim.level.pending_warp = Some(w);

        let sitio = r.sim.mario.pos;
        assert!(r
            .sim
            .level
            .serve_warp(&mut r.sim.mario, &mut r.sim.level_surfaces)
            .is_none());

        assert!(
            r.sim.level.pending_warp.is_none(),
            "el aviso debería consumirse aunque no resuelva"
        );
        assert_eq!(r.sim.mario.pos, sitio, "y Mario quedarse donde estaba");
    }

    /// **Aparecer en un sitio con agua deja a Mario nadando.**
    ///
    /// La altura del agua sale de las cajas de entorno del área de **destino**, no de la de
    /// origen. Sin leerlas, cualquier aparición sumergida dejaba a Mario de pie bajo el agua.
    #[test]
    fn una_aparicion_sumergida_deja_a_mario_nadando() {
        // Jolly Roger Bay: el aviso de su área 1 al área 2 lleva a la cueva sumergida.
        let agua = rm64_assets::collision::find_water_level("jrb", 1, 0.0, 0.0);
        assert!(
            agua > rm64_assets::collision::FLOOR_LOWER_LIMIT,
            "el origen de JRB debería estar dentro de una caja de agua"
        );

        let mut r = HostRunner::new();
        r.sim.level_surfaces = rm64_core::collision::LevelSurfaces::new();
        r.sim.level_surfaces.load_area("jrb", 1);
        r.sim.level.enter_area(LevelId::Jrb, 1);

        // Un punto de aparición fabricado, muy por debajo de la superficie del agua real.
        let punto = rm64_assets::warps::SpawnPointData {
            pos: (0, (agua as i16) - 500, 0),
            yaw: 0,
            spawn_type: rm64_core::level::spawn::types::NONE,
        };
        let grid = r.sim.level_surfaces.grid();
        r.sim.mario.place_at_spawn(&punto, 0, &grid, |_, _| agua);

        assert_eq!(
            r.sim.mario.action,
            rm64_core::mario::actions::ACT_WATER_IDLE,
            "debería aparecer nadando"
        );
    }

    /// El suelo del área nueva es el que manda en cuanto se carga.
    #[test]
    fn tras_recargar_manda_la_geometria_nueva() {
        let mut r = en_bob();
        r.sim.mario.warp.trigger(WarpOp::Death, 3);

        for _ in 0..49 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        // Mario tiene suelo bajo los pies en el castillo, no está cayendo al vacío.
        assert!(
            r.sim.mario.floor.is_some(),
            "debería haber encontrado suelo en el área nueva"
        );
    }

    /// **Abrir una puerta con llave marca la puerta y gasta la llave en el mismo frame.**
    ///
    /// Es lo que la unificación del relevo hizo posible de expresar: con dos opciones
    /// excluyentes, una de las dos se perdía. Como máscaras de activar y borrar, las dos
    /// llegan.
    #[test]
    fn abrir_con_llave_marca_y_gasta_en_el_mismo_frame() {
        let mut r = HostRunner::new();
        r.save
            .apply_flags(rm64_core::objects::door_interact::save_flags::HAVE_KEY_2, 0);

        r.sim.mario.used_door = Some(rm64_core::mario::UsedDoor {
            x: 0.0,
            z: 0.0,
            yaw: 0,
            param: 1,
            action: 0,
        });
        r.sim
            .mario
            .set_action(rm64_core::mario::cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR);

        let mut frames = 0;
        while r.sim.mario.action == rm64_core::mario::cutscene::door_ids::ACT_UNLOCKING_KEY_DOOR {
            r.step_simulation(ControllerState::NEUTRAL);
            frames += 1;
            assert!(frames <= 400, "debería terminar");
        }

        let banderas = rm64_core::objects::door_interact::save_flags::UNLOCKED_UPSTAIRS_DOOR;
        assert_ne!(r.save.file().flags & banderas, 0, "la puerta queda marcada");
        assert_eq!(
            r.save.file().flags & rm64_core::objects::door_interact::save_flags::HAVE_KEY_2,
            0,
            "y la llave gastada"
        );
    }

    /// **El relevo se vacía entero cada frame.**
    ///
    /// Es la propiedad que la unificación garantiza: si algo queda pendiente al acabar el
    /// frame, es que nadie lo atendió.
    #[test]
    fn el_relevo_se_vacia_entero_cada_frame() {
        let mut r = en_bob();
        r.sim.mario.warp.trigger(WarpOp::Death, 3);

        for _ in 0..60 {
            r.step_simulation(ControllerState::NEUTRAL);
            assert!(
                r.sim.mario.requests.is_empty(),
                "quedó algo sin atender en el frame {}",
                r.sim.frame
            );
        }
    }

    /// **El aviso espera un frame en la capa que lo sirve, no en Mario.**
    ///
    /// La espera es de la referencia y se nota. Tenerla como asignación explícita al final del
    /// frame, en vez de un campo que sobrevive porque nadie lo toca, la hace visible.
    #[test]
    fn el_aviso_espera_en_la_capa_de_nivel() {
        let mut r = en_bob();
        r.sim.mario.warp.trigger(WarpOp::Death, 3);

        for _ in 0..48 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        assert!(
            r.sim.level.pending_warp.is_some(),
            "disparado y aparcado en el nivel"
        );
        assert!(
            r.sim.mario.requests.is_empty(),
            "y ya no está en la nota de Mario"
        );

        r.step_simulation(ControllerState::NEUTRAL);
        assert!(
            r.sim.level.pending_warp.is_none(),
            "y al frame siguiente se sirve"
        );
    }

    /// Un runner con una puerta plantada donde se diga.
    fn con_puerta(
        kind: rm64_core::objects::door::DoorKind,
        param: u8,
        x: f32,
        z: f32,
    ) -> HostRunner {
        use rm64_core::objects::{door, GameObject, ObjectState};

        let mut r = HostRunner::new();
        let puerta = GameObject {
            active: true,
            pos: Vec3f::new(x, 0.0, z),
            move_yaw: 0,
            behavior_param: param,
            state: ObjectState::Door {
                kind,
                state: door::DoorState::default(),
            },
            ..GameObject::default()
        };
        r.sim.objects.replace(0, puerta);
        r
    }

    /// **Andar contra una puerta la cruza, sin que nadie prepare nada a mano.**
    ///
    /// Es la prueba de que el mundo alimenta las entradas: antes había que darle a Mario la
    /// puerta que usaba, y ahora se la da el contacto.
    #[test]
    fn andar_contra_una_puerta_la_cruza() {
        use rm64_core::objects::door::DoorKind;

        let mut r = con_puerta(DoorKind::Normal, 0, 0.0, 0.0);
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, -40.0);
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_WALKING);
        r.sim.mario.forward_vel = 4.0;

        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(
            r.sim.mario.action,
            rm64_core::mario::cutscene::door_ids::ACT_PULLING_DOOR,
            "debería empezar a cruzarla"
        );
        assert!(
            r.sim.mario.used_door.is_some(),
            "y la puerta que usa se la da el contacto"
        );
    }

    /// **Sin estrellas, la puerta lo manda a leer cuántas faltan.**
    #[test]
    fn sin_estrellas_la_puerta_manda_a_leer() {
        use rm64_core::objects::door::DoorKind;

        let mut r = con_puerta(DoorKind::Normal, 8, 0.0, 0.0);
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, -40.0);
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_WALKING);
        r.sim.mario.forward_vel = 4.0;

        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(
            r.sim.mario.action,
            rm64_core::mario::cutscene::exits::ACT_READING_AUTOMATIC_DIALOG
        );
        assert_eq!(r.sim.mario.action_arg >> 16, 26, "el diálogo de las ocho");
        assert_eq!(r.sim.mario.action_arg & 0xFFFF, 8, "y faltan las ocho");
        assert!(r.sim.objects.showing_door_text, "y el texto queda marcado");
    }

    /// **El antirrebote se limpia solo cuando Mario no toca ninguna puerta.**
    ///
    /// Limpiarlo al dejar de tocar *esta* haría que dos puertas juntas se pisaran el mensaje.
    #[test]
    fn el_antirrebote_se_limpia_al_soltar_todas() {
        use rm64_core::objects::door::DoorKind;

        let mut r = con_puerta(DoorKind::Normal, 8, 0.0, 0.0);
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, -40.0);
        r.sim
            .mario
            .set_action(rm64_core::mario::actions::ACT_WALKING);
        r.sim.mario.forward_vel = 4.0;
        r.step_simulation(ControllerState::NEUTRAL);
        assert!(r.sim.objects.showing_door_text);

        // Lejos de la puerta.
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, -3000.0);
        r.step_simulation(ControllerState::NEUTRAL);
        assert!(!r.sim.objects.showing_door_text, "al soltarla se limpia");
    }

    /// **Parado no se abre nada.**
    #[test]
    fn parado_la_puerta_no_hace_nada() {
        use rm64_core::objects::door::DoorKind;

        let mut r = con_puerta(DoorKind::Normal, 0, 0.0, 0.0);
        r.sim.mario.pos = Vec3f::new(0.0, 0.0, -40.0);
        r.sim.mario.set_action(rm64_core::mario::actions::ACT_IDLE);

        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(r.sim.mario.action, rm64_core::mario::actions::ACT_IDLE);
        assert!(r.sim.mario.used_door.is_none());
    }

    /// **Entrar en un área le cuenta a Mario lo que el nivel sabe.**
    ///
    /// Antes había que decírselo a mano y se quedaba con lo del área anterior: es exactamente
    /// el fallo que tuvo el tobogán.
    #[test]
    fn entrar_en_un_area_informa_a_mario() {
        let mut r = HostRunner::new();

        r.sim.level.enter_area(LevelId::Pss, 1);
        r.sim.level.inform_mario(&mut r.sim.mario);
        assert!(r.sim.mario.terrain_is_slide, "la Rampa Secreta resbala");
        assert!(!r.sim.mario.in_castle);

        r.sim.level.enter_area(LevelId::CastleInside, 1);
        r.sim.level.inform_mario(&mut r.sim.mario);
        assert!(!r.sim.mario.terrain_is_slide, "y el castillo no");
        assert!(r.sim.mario.in_castle, "pero sí es el castillo");
    }

    /// **La cadena completa: salir de un curso, contar monedas, elegir, y seguir jugando.**
    ///
    /// Es la unión de cinco piezas —celebración, pantalla, menú, diálogo y vuelta al juego— y
    /// ninguna por separado la ve entera. Antes se quedaba clavada esperando una opción que
    /// nadie escribía.
    #[test]
    fn salir_de_un_curso_cuenta_monedas_y_vuelve_al_juego() {
        use rm64_core::level::menu::MenuOption;

        let mut r = HostRunner::new();
        r.sim.mario.floor_height = 0.0;
        r.sim.mario.num_coins = 12;
        r.sim.mario.num_stars = 40;
        r.sim.mario.prev_num_stars_for_dialog = 40;
        r.sim
            .mario
            .set_action(rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG);

        // La escena abre la pantalla en su primer frame.
        r.step_simulation(ControllerState::NEUTRAL);
        assert!(r.course_complete.is_some(), "la pantalla debería abrirse");

        // Y las monedas se cuentan solas: doce, a una cada dos frames.
        for _ in 0..30 {
            r.step_simulation(ControllerState::NEUTRAL);
        }
        let pantalla = r.course_complete.expect("sigue abierta");
        assert_eq!(pantalla.coins_shown, 12, "las doce monedas contadas");
        assert!(pantalla.coins_equal);

        // Nadie ha elegido, así que Mario sigue celebrando.
        assert_eq!(
            r.sim.mario.action,
            rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG
        );
        assert_eq!(r.sim.mario.save_option, MenuOption::None);

        // Hasta que se puede confirmar.
        let mut pulsando = ControllerState::NEUTRAL;
        pulsando.buttons = rm64_core::buttons::A;

        let mut eligio = false;
        for _ in 0..200 {
            r.step_simulation(pulsando);
            if r.sim.mario.save_option != MenuOption::None {
                eligio = true;
                break;
            }
        }
        assert!(eligio, "debería poder elegirse");
        assert_eq!(
            r.sim.mario.save_option,
            MenuOption::SaveAndContinue,
            "la primera opción, que es donde arranca el cursor"
        );
        assert!(r.course_complete.is_none(), "y la pantalla se cierra");

        // Y Mario acaba volviendo al juego.
        let mut de_pie = false;
        for _ in 0..400 {
            r.step_simulation(ControllerState::NEUTRAL);
            if r.sim.mario.action == rm64_core::mario::actions::ACT_IDLE {
                de_pie = true;
                break;
            }
        }
        assert!(
            de_pie,
            "debería volver al juego, quedó en {:#010x}",
            r.sim.mario.action
        );
    }

    /// **Con muchas monedas, la pantalla espera a que terminen de contarse.**
    ///
    /// Y de paso regala las vidas de las marcas.
    #[test]
    fn con_muchas_monedas_la_pantalla_espera() {
        let mut r = HostRunner::new();
        r.sim.mario.floor_height = 0.0;
        r.sim.mario.num_coins = 100;
        let vidas = r.sim.mario.num_lives;
        r.sim
            .mario
            .set_action(rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG);

        for _ in 0..102 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        let pantalla = r.course_complete.expect("sigue abierta");
        assert_eq!(
            pantalla.state,
            rm64_core::level::course_complete::ScreenState::Open,
            "cien monedas van a una por frame, así que ya acabaron"
        );
        assert_eq!(r.sim.mario.num_lives, vidas + 2, "y regalan dos vidas");
    }

    /// **La opción elegida sobrevive a que la pantalla se cierre.**
    ///
    /// Mario la consulta muchos frames después. Sin esa pegajosidad se perdería entre el frame
    /// en que se pulsa y el frame en que se mira.
    #[test]
    fn la_opcion_elegida_sobrevive_al_cierre() {
        use rm64_core::level::menu::MenuOption;

        let mut r = HostRunner::new();
        r.sim.mario.floor_height = 0.0;
        r.sim
            .mario
            .set_action(rm64_core::mario::cutscene::exits::ACT_EXIT_LAND_SAVE_DIALOG);

        let mut pulsando = ControllerState::NEUTRAL;
        pulsando.buttons = rm64_core::buttons::A;
        for _ in 0..120 {
            r.step_simulation(pulsando);
            if r.sim.mario.save_option != MenuOption::None {
                break;
            }
        }

        assert!(r.course_complete.is_none(), "la pantalla se cerró");
        assert_ne!(
            r.sim.mario.save_option,
            MenuOption::None,
            "y la elección sigue"
        );
    }
}
