//! Runner del motor de juego para la plataforma host (PC / x86-64).
//!
//! Conduce el bucle de juego conectando `rm64-core`, `rm64-assets` y `rm64-render`.

use rm64_assets::DrawList;
use rm64_core::camera::Camera;
use rm64_core::collision::{SpatialCollisionGrid, Surface, SurfaceType};
use rm64_core::draw::FrameDrawListBuilder;
use rm64_core::mario::MarioState;
use rm64_core::objects::ObjectPool;
use rm64_core::{ControllerState, InputSource, TraceFrame};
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
    /// Estado de Mario.
    pub mario: MarioState,
    /// Sistema de cámara.
    pub camera: Camera,
    /// Pool de objetos.
    pub objects: ObjectPool,
    /// Superficies del nivel activo.
    pub level_surfaces: [Surface; 1],
    /// Generador aleatorio del juego.
    ///
    /// Va en el estado del runner y no escondido en un global: es lo que decide hacia dónde
    /// gira un Goomba, así que sin él en el estado ninguna secuencia con enemigos sería
    /// reproducible.
    pub rng: rm64_core::objects::random::Rng,
    /// Lista de comandos de dibujo.
    pub draw_list: DrawList,
    /// Renderizador por software.
    pub renderer: SoftwareRenderer,
    /// Frames de simulación transcurridos. Es el eje de los golden traces.
    pub frame: u32,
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
            SurfaceType::Default,
        );

        Self {
            mario: MarioState::new(Vec3f::new(0.0, 0.0, 0.0)),
            camera: Camera::new(),
            objects: ObjectPool::new(),
            level_surfaces: [floor],
            rng: rm64_core::objects::random::Rng::new(0),
            draw_list: DrawList::new(),
            renderer: SoftwareRenderer::new(),
            frame: 0,
        }
    }
}

impl HostRunner {
    /// Crea un nuevo runner con la posición inicial de Mario y nivel básico.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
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
        let grid = SpatialCollisionGrid::new(&self.level_surfaces);

        self.mario.update_inputs(&input, self.camera.yaw);
        self.mario.step(&grid);
        self.camera.update(self.mario.pos, self.mario.face_angle.0);
        self.objects.step(&grid, self.mario.pos, &mut self.rng);
        // El contacto va DESPUÉS de mover a los dos: si fuera antes, se resolvería contra
        // posiciones del frame anterior y un enemigo podría atravesar a Mario sin tocarlo.
        self.objects
            .process_mario_interactions(&mut self.mario, &mut self.rng);

        self.frame += 1;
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
        TraceFrame::capture(self.frame.saturating_sub(1), input, &self.mario)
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
        FrameDrawListBuilder::build(
            &self.mario,
            &self.camera,
            &self.objects,
            &mut self.draw_list,
        );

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

        // Ejecutar 10 frames de prueba
        for _ in 0..10 {
            let draw_list = runner.step_frame(input);
            assert!(!draw_list.cmds().is_empty());
        }

        // Verificar que Mario se ha movido hacia adelante
        assert!(runner.mario.pos.z > 0.0 || runner.mario.pos.x != 0.0);
    }
}

#[cfg(test)]
mod tests_cableado {
    use super::*;
    use rm64_core::collision::SurfaceType;

    /// Nivel de prueba con suelo y una pared frontal en Z = 500.
    fn con_pared() -> HostRunner {
        let mut r = HostRunner::new();
        r.level_surfaces = [Surface::from_f32(
            Vec3f::new(-2000.0, 0.0, -2000.0),
            Vec3f::new(0.0, 0.0, 2000.0),
            Vec3f::new(2000.0, 0.0, -2000.0),
            SurfaceType::Default,
        )];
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
        r.mario.pos = Vec3f::new(0.0, 40.0, 0.0);

        r.step_simulation(ControllerState {
            stick_y: 40,
            ..ControllerState::NEUTRAL
        });

        assert_eq!(
            r.mario.pos.y, 0.0,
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

        assert!(r.mario.floor.is_some(), "debería haber suelo identificado");
        assert_eq!(
            r.mario.floor_info.normal_y, 1.0,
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
        r.level_surfaces = [Surface::from_f32(
            // Suelo lejano: Mario arranca fuera de él.
            Vec3f::new(9000.0, 0.0, 9000.0),
            Vec3f::new(9000.0, 0.0, 9500.0),
            Vec3f::new(9500.0, 0.0, 9000.0),
            SurfaceType::Default,
        )];

        let antes = r.mario.pos;
        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(
            r.mario.action,
            rm64_core::mario::actions::ACT_IDLE,
            "fuera de límites no se despacha ninguna acción, así que sigue en reposo"
        );
        assert_eq!(
            r.mario.pos, antes,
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
        r.mario.pos = Vec3f::new(0.0, 1000.0, 0.0);
        r.mario.set_action(rm64_core::mario::actions::ACT_FREEFALL);
        r.mario.vel.y = 0.0;

        r.step_simulation(ControllerState::NEUTRAL);

        assert_eq!(r.mario.vel.y, -4.0, "la rama por defecto resta 4");
    }

    /// Varios frames en el aire caen de forma acumulativa y acaban aterrizando.
    #[test]
    fn cayendo_desde_alto_acaba_aterrizando() {
        let mut r = con_pared();
        r.mario.pos = Vec3f::new(0.0, 800.0, 0.0);
        r.mario.set_action(rm64_core::mario::actions::ACT_FREEFALL);

        for _ in 0..120 {
            r.step_simulation(ControllerState::NEUTRAL);
        }

        assert_eq!(r.mario.pos.y, 0.0, "debería haber aterrizado en el suelo");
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

        assert_eq!(a.mario.pos, b.mario.pos);
        assert_eq!(a.mario.vel, b.mario.vel);
        assert_eq!(a.mario.action, b.mario.action);
    }
}
