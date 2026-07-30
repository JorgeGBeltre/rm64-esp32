//! Runner del motor de juego para la plataforma host (PC / x86-64).
//!
//! Conduce el bucle de juego conectando `rm64-core`, `rm64-assets` y `rm64-render`.

use rm64_assets::DrawList;
use rm64_core::camera::Camera;
use rm64_core::collision::{SpatialCollisionGrid, Surface, SurfaceType};
use rm64_core::draw::FrameDrawListBuilder;
use rm64_core::mario::MarioState;
use rm64_core::objects::ObjectPool;
use rm64_core::ControllerState;
use rm64_math::Vec3f;
use rm64_render::{Renderer, SoftwareRenderer};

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
    /// Lista de comandos de dibujo.
    pub draw_list: DrawList,
    /// Renderizador por software.
    pub renderer: SoftwareRenderer,
}

impl Default for HostRunner {
    fn default() -> Self {
        let floor = Surface::new(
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
            draw_list: DrawList::new(),
            renderer: SoftwareRenderer::new(),
        }
    }
}

impl HostRunner {
    /// Crea un nuevo runner con la posición inicial de Mario y nivel básico.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ejecuta un frame del motor: procesa entrada, física, cámara, objetos y renderizado.
    pub fn step_frame(&mut self, input: ControllerState) -> &DrawList {
        let grid = SpatialCollisionGrid::new(&self.level_surfaces);

        // 1. Actualizar Mario
        self.mario.update_inputs(&input, self.camera.yaw);
        self.mario.step(&grid);

        // 2. Actualizar Cámara
        self.camera.update(self.mario.pos, self.mario.face_angle.0);

        // 3. Actualizar Objetos
        self.objects.step();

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
