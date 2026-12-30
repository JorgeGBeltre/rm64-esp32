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
    /// Modo radial cuantizado a 8 rumbos discretos de 45° (`CAMERA_MODE_8_DIRECTIONS`).
    Radial8Dir,
    /// Seguimiento tras la espalda e inclinación vertical de Mario (natación y Gorra Alada).
    BehindMario {
        /// Inclinación vertical en unidades binarias `s16`.
        pitch: i16,
    },
    /// Apuntado en primera persona desde el interior de un cañón (`CAMERA_MODE_INSIDE_CANNON`).
    InsideCannon {
        /// Rumbo del cañón (`s16`).
        yaw: i16,
        /// Elevación del cañón (`s16`).
        pitch: i16,
    },
    /// Modo de cámara fija.
    Fixed,
    /// Modo primera persona de Mario (`C-Up` / mirada libre).
    FirstPerson,
    /// Modo de seguimiento rápido para niveles de tobogán.
    Slide,
    /// Modo de cámara amplia para batallas de jefes.
    BossFight {
        /// Posición del jefe en el mapa.
        boss_pos: Vec3f,
    },
    /// Seguimiento helicoidal para torres y escaleras de caracol (`CAMERA_MODE_SPIRAL_STAIRS`).
    SpiralStairs {
        /// Centro X del eje de la torre/escalera.
        center_x: f32,
        /// Centro Z del eje de la torre/escalera.
        center_z: f32,
    },
    /// Cámara rasante sobre la superficie del agua (`CAMERA_MODE_WATER_SURFACE`).
    WaterSurface {
        /// Nivel Y de la lámina de agua.
        water_y: f32,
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
    /// Desfase angular manual aplicado con `C_LEFT` / `C_RIGHT` (`0` = seguimiento puro).
    pub manual_yaw: i16,
    /// Inclinación manual en modo mirada libre `FirstPerson` (`s16`).
    pub manual_pitch: i16,
    /// Nivel de zoom (`0` = normal `800`, `1` = cercano `520`, `2` = amplio `1120`).
    pub zoom_mode: u8,
}

impl Default for Camera {
    fn default() -> Self {
        // El estado inicial es el mismo que produce `update` con Mario en el origen
        // mirando a +Z. Antes la cámara arrancaba en +Z —es decir, DELANTE de Mario— con
        // guiñada cero, y eso no es una posición que el modo radial genere nunca: el primer
        // frame salía con los controles espejados respecto a todos los demás.
        Self {
            pos: Vec3f::new(0.0, 195.0, -800.0),
            focus: Vec3f::new(0.0, 120.0, 0.0),
            yaw: Angle(HALF_TURN),
            pitch: Angle::ZERO,
            distance: 800.0,
            mode: CameraMode::LakituRadial,
            manual_yaw: 0,
            manual_pitch: 0,
            zoom_mode: 0,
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

    /// Aplica controles manuales de cámara con los botones C (`C_LEFT`/`C_RIGHT` orbitan a Lakitu,
    /// `C_UP`/`C_DOWN` alternan zoom cercano/normal/amplio). Cuando no se pulsan botones C, no
    /// altera ningún campo, conservando intactos los 8 golden traces.
    pub fn apply_c_buttons(&mut self, input: &crate::ControllerState) {
        if matches!(self.mode, CameraMode::FirstPerson) {
            self.manual_yaw = self.manual_yaw.wrapping_sub(i16::from(input.stick_x) * 6);
            self.manual_pitch = (i32::from(self.manual_pitch) + i32::from(input.stick_y) * 5)
                .clamp(-0x2E00, 0x2E00) as i16;
            if input.just_pressed(crate::buttons::B | crate::buttons::A | crate::buttons::C_DOWN) {
                self.mode = CameraMode::LakituRadial;
                self.manual_pitch = 0;
            }
            return;
        }

        // Botón `R`: alterna entre cámara libre Lakitu y cámara Mario de 8 direcciones (`camera.c`).
        if input.just_pressed(crate::buttons::R) {
            self.mode = match self.mode {
                CameraMode::Radial8Dir => CameraMode::LakituRadial,
                _ => CameraMode::Radial8Dir,
            };
        }

        if input.held(crate::buttons::C_LEFT) {
            self.manual_yaw = self.manual_yaw.wrapping_sub(0x0380);
        }
        if input.held(crate::buttons::C_RIGHT) {
            self.manual_yaw = self.manual_yaw.wrapping_add(0x0380);
        }
        if input.just_pressed(crate::buttons::C_UP) {
            match self.zoom_mode {
                2 => {
                    self.zoom_mode = 0;
                    self.distance = 800.0;
                }
                0 => {
                    self.zoom_mode = 1;
                    self.distance = 520.0;
                }
                _ => {
                    // Desde zoom cercano, `C-Up` entra en vista libre en primera persona (`camera.c`).
                    self.mode = CameraMode::FirstPerson;
                    self.manual_yaw = 0;
                    self.manual_pitch = 0x0600;
                }
            }
        }
        if input.just_pressed(crate::buttons::C_DOWN) {
            match self.zoom_mode {
                1 => {
                    self.zoom_mode = 0;
                    self.distance = 800.0;
                }
                _ => {
                    self.zoom_mode = 2;
                    self.distance = 1120.0;
                }
            }
        }
    }

    /// Ángulo vertical efectivo de mirada (`s16`) para proyectar el skybox panorámico.
    #[must_use]
    pub fn sky_pitch(&self) -> i16 {
        let dx = self.focus.x - self.pos.x;
        let dz = self.focus.z - self.pos.z;
        let dy = self.focus.y - self.pos.y;
        let horiz = libm::sqrtf(dx * dx + dz * dz).max(1.0);
        atan2s(horiz, dy)
    }

    /// Actualiza la posición de la cámara según el estado de Mario.
    pub fn update(&mut self, mario_pos: Vec3f, mario_face_yaw: Angle) {
        match self.mode {
            CameraMode::LakituRadial => {
                // Enfoque a Mario con offset de altura
                self.focus = mario_pos + Vec3f::new(0.0, 120.0, 0.0);

                // Cuando `manual_yaw == 0`, usa exactamente `mario_face_yaw` sin desviación.
                let rumbo_orbita = if self.manual_yaw == 0 {
                    mario_face_yaw
                } else {
                    mario_face_yaw.wrapping_add(Angle(self.manual_yaw))
                };

                let sin_y = sins(rumbo_orbita.0);
                let cos_y = coss(rumbo_orbita.0);
                let cam_x = self.focus.x - self.distance * sin_y;
                let cam_z = self.focus.z - self.distance * cos_y;
                let cam_y = self.focus.y + 75.0;

                self.pos = Vec3f::new(cam_x, cam_y, cam_z);
                self.yaw = rumbo_orbita.wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::Radial8Dir => {
                self.focus = mario_pos + Vec3f::new(0.0, 120.0, 0.0);
                let bruto = mario_face_yaw.0.wrapping_add(self.manual_yaw);
                // Cuantiza la órbita a múltiplos de 45° (`0x2000`).
                let octante = ((i32::from(bruto) + 0x1000) & !0x1FFF) as i16;
                let sin_y = sins(octante);
                let cos_y = coss(octante);
                self.pos = Vec3f::new(
                    self.focus.x - self.distance * sin_y,
                    self.focus.y + 85.0,
                    self.focus.z - self.distance * cos_y,
                );
                self.yaw = Angle(octante).wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::BehindMario { pitch } => {
                self.focus = mario_pos + Vec3f::new(0.0, 95.0, 0.0);
                let yaw = mario_face_yaw.0.wrapping_add(self.manual_yaw);
                let cp = coss(pitch);
                let sp = sins(pitch);
                let dist = 620.0;
                let horiz = dist * cp;
                self.pos = Vec3f::new(
                    self.focus.x - horiz * sins(yaw),
                    self.focus.y - dist * sp + 70.0,
                    self.focus.z - horiz * coss(yaw),
                );
                self.yaw = Angle(yaw).wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::InsideCannon { yaw, pitch } => {
                self.pos = mario_pos + Vec3f::new(0.0, 130.0, 0.0);
                let cp = coss(pitch);
                let sp = sins(pitch);
                self.focus = self.pos
                    + Vec3f::new(sins(yaw) * cp * 400.0, sp * 400.0, coss(yaw) * cp * 400.0);
                self.yaw = Angle(yaw).wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::Fixed => {
                self.focus = mario_pos;
                self.yaw = Self::yaw_hacia_camara(self.focus, self.pos);
            }
            CameraMode::FirstPerson => {
                self.pos = mario_pos + Vec3f::new(0.0, 140.0, 0.0);
                let look_yaw = mario_face_yaw.0.wrapping_add(self.manual_yaw);
                let cp = coss(self.manual_pitch);
                let sp = sins(self.manual_pitch);
                self.focus = self.pos
                    + Vec3f::new(
                        sins(look_yaw) * cp * 200.0,
                        sp * 200.0,
                        coss(look_yaw) * cp * 200.0,
                    );
                self.yaw = Angle(look_yaw).wrapping_add(Angle(HALF_TURN));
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
            CameraMode::SpiralStairs { center_x, center_z } => {
                self.focus = mario_pos + Vec3f::new(0.0, 110.0, 0.0);
                let out_yaw = atan2s(mario_pos.z - center_z, mario_pos.x - center_x);
                self.pos = Vec3f::new(
                    mario_pos.x + sins(out_yaw) * 640.0,
                    self.focus.y + 160.0,
                    mario_pos.z + coss(out_yaw) * 640.0,
                );
                self.yaw = Self::yaw_hacia_camara(self.focus, self.pos);
            }
            CameraMode::WaterSurface { water_y } => {
                self.focus = Vec3f::new(mario_pos.x, mario_pos.y + 90.0, mario_pos.z);
                let rumbo = mario_face_yaw.0.wrapping_add(self.manual_yaw);
                self.pos = Vec3f::new(
                    self.focus.x - self.distance * sins(rumbo),
                    (water_y + 150.0).max(self.focus.y + 60.0),
                    self.focus.z - self.distance * coss(rumbo),
                );
                self.yaw = Angle(rumbo).wrapping_add(Angle(HALF_TURN));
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
