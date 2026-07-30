//! Sistema de cámara de RM64.
//!
//! Reimplementación modular de la cámara de SM64 conformada a ADR-022.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use rm64_math::{atan2s, coss, sins, Angle, Mat4, Vec3f};

/// Modos de cámara de SM64.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CameraMode {
    /// Modo Lakitu estándar (radial detrás de Mario).
    #[default]
    LakituRadial,
    /// Modo de cámara fija.
    Fixed,
    /// Modo primera persona de Mario.
    FirstPerson,
}

/// Estado y transformación de la cámara.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// Posición en coordenadas de mundo.
    pub pos: Vec3f,
    /// Punto de enfoque (target / objetivo).
    pub focus: Vec3f,
    /// Ángulo de guiñada (yaw).
    pub yaw: Angle,
    /// Ángulo de inclinación (pitch).
    pub pitch: Angle,
    /// Distancia objetivo a Mario en modo Lakitu.
    pub distance: f32,
    /// Modo de cámara activo.
    pub mode: CameraMode,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            pos: Vec3f::new(0.0, 500.0, 1000.0),
            focus: Vec3f::ZERO,
            yaw: Angle::ZERO,
            pitch: Angle::ZERO,
            distance: 800.0,
            mode: CameraMode::LakituRadial,
        }
    }
}

impl Camera {
    /// Crea una nueva cámara en el origen.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Actualiza la posición de la cámara según el estado de Mario.
    pub fn update(&mut self, mario_pos: Vec3f, mario_face_yaw: Angle) {
        match self.mode {
            CameraMode::LakituRadial => {
                // Enfoque a Mario con offset de altura
                self.focus = mario_pos + Vec3f::new(0.0, 120.0, 0.0);

                // La cámara sigue suavemente detrás del ángulo de Mario
                self.yaw = mario_face_yaw;

                let sin_y = sins(self.yaw.0);
                let cos_y = coss(self.yaw.0);
                let cam_x = self.focus.x - self.distance * sin_y;
                let cam_z = self.focus.z - self.distance * cos_y;
                let cam_y = self.focus.y + 300.0;

                self.pos = Vec3f::new(cam_x, cam_y, cam_z);
            }
            CameraMode::Fixed => {
                self.focus = mario_pos;
                let dir = self.focus - self.pos;
                self.yaw = Angle(atan2s(dir.x, dir.z));
            }
            CameraMode::FirstPerson => {
                self.pos = mario_pos + Vec3f::new(0.0, 140.0, 0.0);
                self.yaw = mario_face_yaw;
                let sin_y = sins(self.yaw.0);
                let cos_y = coss(self.yaw.0);
                self.focus = self.pos + Vec3f::new(sin_y * 100.0, 0.0, cos_y * 100.0);
            }
        }
    }

    /// Calcula la matriz de vista (View Matrix) para la transformación 3D de geometría.
    #[must_use]
    pub fn view_matrix(&self) -> Mat4 {
        let dir = (self.focus - self.pos).normalize();
        let yaw_s16 = atan2s(dir.x, dir.z);
        let t = Mat4::from_translation(-self.pos.x, -self.pos.y, -self.pos.z);
        let r = Mat4::from_rotation_y(-yaw_s16);
        t.mul(&r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_camara_lakitu_sigue_a_mario() {
        let mut cam = Camera::new();
        let mario_pos = Vec3f::new(100.0, 0.0, 100.0);
        cam.update(mario_pos, Angle::ZERO);

        assert_eq!(cam.focus, Vec3f::new(100.0, 120.0, 100.0));
        assert!(cam.pos.y > mario_pos.y);
    }
}
