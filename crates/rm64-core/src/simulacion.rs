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
    fn poblar_area(
        &mut self,
        archivo: &rm64_assets::AssetArchive<'static>,
        nivel: u8,
        area: u8,
    ) -> usize {
        let mut n = 0;
        for s in archivo.spawns_de(nivel, area) {
            let pos = Vec3f::new(
                f32::from(s.pos[0]),
                f32::from(s.pos[1]),
                f32::from(s.pos[2]),
            );
            if self
                .objects
                .spawn_del_nivel(
                    pos,
                    crate::objects::BehaviorType::from_u8(s.behavior),
                    s.model,
                    s.yaw,
                    s.bhv,
                )
                .is_some()
            {
                n += 1;
            }
        }
        n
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
