//! Sistema de cámara de RM64.
//!
//! Reimplementación modular de la cámara de SM64 conformada a ADR-022.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use rm64_math::{atan2s, coss, sins, Angle, Mat4, Vec3f};

/// Media vuelta en el sistema de ángulos s16. Ver ADR-014.
const HALF_TURN: i16 = i16::MIN; // 0x8000

/// Modos de cámara de SM64.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum CameraMode {
    /// Modo Lakitu estándar (radial detrás de Mario).
    #[default]
    LakituRadial,
    /// Modo de cámara fija.
    Fixed,
    /// Modo primera persona de Mario.
    FirstPerson,
    /// Modo de seguimiento rápido para niveles de tobogán.
    Slide,
    /// Modo de cámara amplia para batallas de jefes.
    BossFight {
        /// Posición del jefe en el mapa.
        boss_pos: Vec3f,
    },
}

/// Estado y transformación de la cámara.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    /// Posición en coordenadas de mundo.
    pub pos: Vec3f,
    /// Punto de enfoque (target / objetivo).
    pub focus: Vec3f,
    /// Ángulo de guiñada (yaw), **del enfoque hacia la cámara**.
    ///
    /// El sentido importa y es fácil de invertir: apunta de Mario **hacia** la cámara, no
    /// hacia donde la cámara mira. Con la cámara detrás de Mario vale su rumbo más media
    /// vuelta.
    ///
    /// Es la convención de la referencia (`camera.c:3433`, `calculate_yaw(c->focus,
    /// c->pos)`), y no es un capricho: el rumbo pretendido se calcula sumando este ángulo
    /// al del stick, y ese cálculo solo sale bien con este sentido. Guardar aquí hacia
    /// dónde mira la cámara invierte los controles — y lo hace en silencio, porque a la
    /// vez el ángulo del stick suele estar invertido también y los dos errores se cancelan
    /// hasta que alguien arregla uno solo.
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
        // El estado inicial es el mismo que produce `update` con Mario en el origen
        // mirando a +Z. Antes la cámara arrancaba en +Z —es decir, DELANTE de Mario— con
        // guiñada cero, y eso no es una posición que el modo radial genere nunca: el primer
        // frame salía con los controles espejados respecto a todos los demás.
        Self {
            pos: Vec3f::new(0.0, 280.0, -800.0),
            focus: Vec3f::new(0.0, 120.0, 0.0),
            yaw: Angle(HALF_TURN),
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

    /// Guiñada del enfoque hacia la cámara.
    ///
    /// Equivalente a `calculate_yaw(focus, pos)` (`camera.c:3433`). El orden de argumentos
    /// de `atan2s` es `(z, x)` — invertirlo espeja el ángulo respecto a la diagonal, que no
    /// es lo mismo que girarlo, así que el error no se nota en los ejes y sí en diagonal.
    #[must_use]
    fn yaw_hacia_camara(focus: Vec3f, pos: Vec3f) -> Angle {
        Angle(atan2s(pos.z - focus.z, pos.x - focus.x))
    }

    /// Actualiza la posición de la cámara según el estado de Mario.
    pub fn update(&mut self, mario_pos: Vec3f, mario_face_yaw: Angle) {
        match self.mode {
            CameraMode::LakituRadial => {
                // Enfoque a Mario con offset de altura
                self.focus = mario_pos + Vec3f::new(0.0, 120.0, 0.0);

                // La cámara se coloca detrás del rumbo de Mario.
                let sin_y = sins(mario_face_yaw.0);
                let cos_y = coss(mario_face_yaw.0);
                let cam_x = self.focus.x - self.distance * sin_y;
                let cam_z = self.focus.z - self.distance * cos_y;
                // Elevación natural de Lakitu en SM64 (~160 unidades sobre `focus`, ~11° de
                // cabeceo): sitúa el horizonte en el tercio superior de la pantalla para mostrar
                // el cielo, montañas, árboles y torres del castillo sin alterar `self.yaw`.
                let cam_y = self.focus.y + 160.0;

                self.pos = Vec3f::new(cam_x, cam_y, cam_z);

                // Media vuelta sobre el rumbo de Mario, que es exactamente lo que da
                // `calculate_yaw(focus, pos)` con la cámara colocada detrás. Se pone
                // directo en vez de recalcularlo desde la posición para no pasar por la
                // LUT dos veces y arrastrar el error de ida y vuelta.
                self.yaw = mario_face_yaw.wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::Fixed => {
                self.focus = mario_pos;
                self.yaw = Self::yaw_hacia_camara(self.focus, self.pos);
            }
            CameraMode::FirstPerson => {
                self.pos = mario_pos + Vec3f::new(0.0, 140.0, 0.0);
                let sin_y = sins(mario_face_yaw.0);
                let cos_y = coss(mario_face_yaw.0);
                self.focus = self.pos + Vec3f::new(sin_y * 100.0, 0.0, cos_y * 100.0);
                self.yaw = mario_face_yaw.wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::Slide => {
                // Seguimiento cercano y bajo para alta velocidad en toboganes
                self.focus = mario_pos + Vec3f::new(0.0, 80.0, 0.0);
                let sin_y = sins(mario_face_yaw.0);
                let cos_y = coss(mario_face_yaw.0);
                self.pos = Vec3f::new(
                    self.focus.x - 500.0 * sin_y,
                    self.focus.y + 150.0,
                    self.focus.z - 500.0 * cos_y,
                );
                self.yaw = mario_face_yaw.wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::BossFight { boss_pos } => {
                // Punto medio entre Mario y el Jefe
                self.focus = Vec3f::new(
                    (mario_pos.x + boss_pos.x) * 0.5,
                    (mario_pos.y + boss_pos.y) * 0.5 + 100.0,
                    (mario_pos.z + boss_pos.z) * 0.5,
                );
                let dx = mario_pos.x - boss_pos.x;
                let dz = mario_pos.z - boss_pos.z;
                let dist = libm::sqrtf(dx * dx + dz * dz).clamp(600.0, 1600.0);

                let sin_y = sins(mario_face_yaw.0);
                let cos_y = coss(mario_face_yaw.0);
                self.pos = Vec3f::new(
                    self.focus.x - dist * sin_y,
                    self.focus.y + 400.0,
                    self.focus.z - dist * cos_y,
                );
                self.yaw = Self::yaw_hacia_camara(self.focus, self.pos);
            }
        }
    }

    /// Actualiza la posición de la cámara evitando atravesar muros perimetrales, acantilados o el
    /// suelo del nivel (`camera.c`: `SURFACE_CLOSE_CAMERA` + trazado desde `focus` hasta `pos`).
    ///
    /// Conserva intacto `self.yaw` (calculado en [`Camera::update`]) para no alterar en ni un bit
    /// el rumbo de entrada de Mario ni los 8 golden traces.
    pub fn update_with_collision(
        &mut self,
        mario_pos: Vec3f,
        mario_face_yaw: Angle,
        grid: &crate::collision::SpatialCollisionGrid,
    ) {
        use crate::collision::SurfaceType;

        self.update(mario_pos, mario_face_yaw);

        // Si el mundo no tiene malla real cargada (o Mario está fuera de ella), no recortar nada.
        let Some(suelo_mario) =
            grid.find_floor(Vec3f::new(mario_pos.x, mario_pos.y + 120.0, mario_pos.z))
        else {
            return;
        };

        let mut deseado = self.pos;
        // En esquinas cerradas como el inicio de Bob-omb Battlefield, la referencia planta 55
        // triángulos `SURFACE_CLOSE_CAMERA` (0x0B) para acercar a Lakitu antes del muro exterior.
        if suelo_mario.surface_type == SurfaceType::CLOSE_CAMERA
            && matches!(self.mode, CameraMode::LakituRadial)
        {
            let delta = deseado - self.focus;
            deseado = Vec3f::new(
                self.focus.x + delta.x * 0.55,
                self.focus.y + delta.y * 0.75,
                self.focus.z + delta.z * 0.55,
            );
        }

        const PASOS: usize = 12;
        let delta = deseado - self.focus;
        let mut segura = self.focus
            + Vec3f::new(
                delta.x / PASOS as f32,
                delta.y / PASOS as f32,
                delta.z / PASOS as f32,
            );

        for paso in 1..=PASOS {
            let t = paso as f32 / PASOS as f32;
            let cand = self.focus + Vec3f::new(delta.x * t, delta.y * t, delta.z * t);

            // 1. Si el candidato sale fuera de los límites del nivel (`None`), entra en una
            //    frontera de cámara (`CAMERA_BOUNDARY` / `DEATH_PLANE`) o pasa bajo una cornisa /
            //    techo colgante entre Mario y Lakitu, nos quedamos justo delante.
            let consulta_suelo = Vec3f::new(cand.x, cand.y.max(self.focus.y) + 250.0, cand.z);
            let Some(suelo) = grid.find_camera_floor(consulta_suelo) else {
                break;
            };
            if suelo.surface_type == SurfaceType::DEATH_PLANE
                || suelo.surface_type == SurfaceType::CAMERA_BOUNDARY
                || suelo.height > self.focus.y + 140.0
            {
                break;
            }
            if paso >= 5
                && suelo.surface_type == SurfaceType::CLOSE_CAMERA
                && matches!(self.mode, CameraMode::LakituRadial)
            {
                segura = cand;
                break;
            }
            if let Some(techo) =
                grid.find_camera_ceil(Vec3f::new(cand.x, suelo.height + 10.0, cand.z))
            {
                if techo.height < cand.y + 120.0 {
                    break;
                }
            }

            // 2. Comprobar colisión horizontal contra paredes (incluidos `SURFACE_CAMERA_BOUNDARY`)
            //    tanto a la altura de Mario como a la altura de la lente de Lakitu.
            let sonda_baja = Vec3f::new(cand.x, self.focus.y + 30.0, cand.z);
            let paredes_bajas = grid.find_camera_wall_collisions(sonda_baja, 0.0, 110.0);
            if paredes_bajas.num_collisions > 0 {
                segura = Vec3f::new(
                    paredes_bajas.pos.x,
                    cand.y + (1.0 - t) * 80.0,
                    paredes_bajas.pos.z,
                );
                break;
            }
            let sonda_alta = Vec3f::new(cand.x, cand.y, cand.z);
            let paredes_altas = grid.find_camera_wall_collisions(sonda_alta, 0.0, 110.0);
            if paredes_altas.num_collisions > 0 {
                segura = Vec3f::new(
                    paredes_altas.pos.x,
                    cand.y + (1.0 - t) * 80.0,
                    paredes_altas.pos.z,
                );
                break;
            }

            segura = cand;
        }

        if let Some(floor) = grid.find_floor(Vec3f::new(segura.x, segura.y + 160.0, segura.z)) {
            if segura.y < floor.height + 80.0 {
                segura.y = floor.height + 80.0;
            }
        }

        // Evitar que `pos` colapse sobre `focus` (dejaría `look_at` sin vector horizontal).
        let dx = segura.x - self.focus.x;
        let dz = segura.z - self.focus.z;
        if dx * dx + dz * dz >= 120.0 * 120.0 {
            self.pos = segura;
        }
    }

    /// Calcula la matriz de vista (`mtxf_lookat` de SM64) mirando desde `pos` hacia `focus`.
    #[must_use]
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at(self.pos, self.focus, 0)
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

        // `focus` debe caer delante de la cámara (`z_cam < 0`) en la convención de `Mat4::perspective`.
        let v = cam.view_matrix().0;
        let z_cam = cam.focus.x * v[0][2] + cam.focus.y * v[1][2] + cam.focus.z * v[2][2] + v[3][2];
        assert!(
            z_cam < -100.0,
            "el punto enfocado debe quedar delante (-Z): {z_cam}"
        );
    }
}
