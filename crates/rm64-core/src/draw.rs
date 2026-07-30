//! Constructor de comandos de dibujo (DrawList) para el renderizador.
//!
//! Emite órdenes de dibujo planos (ADR-005 y ADR-021) sin depender del backend.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use crate::camera::Camera;
use crate::mario::MarioState;
use crate::objects::ObjectPool;
use rm64_assets::{DrawCmd, DrawList, Layer, MaterialRef, MeshRef};

/// Generador de la lista de comandos de dibujo por frame.
pub struct FrameDrawListBuilder;

impl FrameDrawListBuilder {
    /// Construye la `DrawList` correspondiente al estado actual del frame.
    pub fn build(
        mario: &MarioState,
        camera: &Camera,
        objects: &ObjectPool,
        target_list: &mut DrawList,
    ) {
        target_list.clear();

        let view_matrix = camera.view_matrix();

        // 1. Dibujar la malla de Mario en su posición y ángulo
        let cos_y = mario.face_angle.0.cos();
        let sin_y = mario.face_angle.0.sin();

        // Matriz de transformación del modelo de Mario (traslación + rotación yaw)
        let model_matrix = [
            [cos_y, 0.0, sin_y, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-sin_y, 0.0, cos_y, 0.0],
            [mario.pos.x, mario.pos.y, mario.pos.z, 1.0],
        ];

        // Multiplicar modelo x vista para la matriz final
        let mv_matrix = multiply_mat4(&view_matrix.0, &model_matrix);

        target_list.push(DrawCmd {
            transform: mv_matrix,
            mesh: MeshRef(1), // Malla de Mario por defecto
            material: MaterialRef(1),
            room: 0,
            layer: Layer::Opaque,
            _pad: 0,
        });

        // 2. Dibujar objetos activos del pool
        for obj in objects.active_objects() {
            let obj_matrix = [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [obj.pos.x, obj.pos.y, obj.pos.z, 1.0],
            ];
            let obj_mv = multiply_mat4(&view_matrix.0, &obj_matrix);

            target_list.push(DrawCmd {
                transform: obj_mv,
                mesh: MeshRef(2),
                material: MaterialRef(2),
                room: 0,
                layer: Layer::Alpha,
                _pad: 0,
            });
        }
    }
}

/// Multiplicación determinista 4x4 en `f32` (row-major).
fn multiply_mat4(a: &[[f32; 4]; 4], b: &[[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] =
                a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_math::Vec3f;

    #[test]
    fn test_build_genera_comandos_sin_desbordar() {
        let mario = MarioState::new(Vec3f::ZERO);
        let camera = Camera::new();
        let objects = ObjectPool::new();
        let mut list = DrawList::new();

        FrameDrawListBuilder::build(&mario, &camera, &objects, &mut list);
        assert_eq!(list.cmds().len(), 1); // Al menos Mario
    }
}
