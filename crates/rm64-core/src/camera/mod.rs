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
    /// Modo Lakitu libre/cercano detrás de Mario (`CAMERA_MODE_FREE_ROAM` / `CAMERA_MODE_CLOSE`).
    #[default]
    LakituRadial,
    /// Modo radial centrado en un foco del área (`CAMERA_MODE_RADIAL`, `camera.c:902`):
    /// apunta desde Mario hacia `(center_x, center_z)` (WF, CCM, BoB, SSL, LLL, WDW, TTM, THI, SA).
    AreaRadial {
        /// Coordenada X del centro radial del área (`areaCenX`).
        center_x: f32,
        /// Coordenada Z del centro radial del área (`areaCenZ`).
        center_z: f32,
    },
    /// Modo paralelo cuantizado a 8 rumbos discretos de 45° (`CAMERA_MODE_8_DIRECTIONS`).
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
    /// Modo base del área activa según `GEO_CAMERA(...)`, al que regresa al salir del agua o de `C-Up`.
    pub area_default_mode: CameraMode,
    /// Si se aplica amortiguación angular, vertical y radial de Lakitu (`true` en gameplay y demos;
    /// `false` por defecto en `Simulacion::new` para conservar bit a bit los golden traces crudos).
    pub smooth_follow: bool,
    /// Rumbo visual amortiguado (`focus -> pos`, misma convención que [`Self::yaw`]).
    pub visual_cam_yaw: i16,
    /// Elevación visual amortiguada en modos subacuático / vuelo (`s16`).
    pub visual_pitch: i16,
    /// Distancia horizontal amortiguada tras colisiones con muros (`camera.c:2120-2135`).
    pub visual_dist: f32,
    /// Altura `Y` amortiguada de la lente para evitar saltos verticales entre superficie y fondo.
    pub visual_pos_y: f32,
    /// Si el estado visual amortiguado ya fue alineado con el fotograma inicial del área.
    initialized: bool,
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
            area_default_mode: CameraMode::LakituRadial,
            smooth_follow: false,
            visual_cam_yaw: HALF_TURN,
            visual_pitch: 0,
            visual_dist: 800.0,
            visual_pos_y: 195.0,
            initialized: false,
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

    /// Modo `GEO_CAMERA(...)` declarado por cada área en `levels/*/areas/*/geo.inc.c`.
    #[must_use]
    pub const fn default_mode_for_area(level: crate::level::LevelId, area: u8) -> CameraMode {
        use crate::level::LevelId as L;
        match (level, area) {
            (L::Bob, 1) => CameraMode::AreaRadial {
                center_x: 3072.0,
                center_z: -4608.0,
            },
            (L::Wf | L::Ccm | L::Ttm | L::Sa, 1) | (L::Thi, 1 | 2) => CameraMode::AreaRadial {
                center_x: 0.0,
                center_z: 0.0,
            },
            (L::Lll, 1) => CameraMode::AreaRadial {
                center_x: 0.0,
                center_z: -8192.0,
            },
            (L::Ssl, 1) => CameraMode::AreaRadial {
                center_x: -2048.0,
                center_z: -1024.0,
            },
            (L::Wdw, 1 | 2) => CameraMode::AreaRadial {
                center_x: -4352.0,
                center_z: -4352.0,
            },
            (L::Ddd, 1) => CameraMode::SpiralStairs {
                center_x: 2560.0,
                center_z: 512.0,
            },
            (L::Lll, 2) | (L::Ttc, 1) => CameraMode::SpiralStairs {
                center_x: 0.0,
                center_z: 0.0,
            },
            (L::Pss, 1) | (L::Ccm, 2) | (L::Ttm, 2..=4) => CameraMode::Slide,
            (L::Bitdw | L::Bitfs | L::Bits | L::Rr | L::Vcutm, 1) => CameraMode::Radial8Dir,
            _ => CameraMode::LakituRadial,
        }
    }

    /// Reinicia y alinea instantáneamente la cámara al entrar en `(level, area)` (`reset_camera`,
    /// `camera.c:3207`), activando el seguimiento amortiguado de Lakitu para los fotogramas siguientes.
    pub fn snap_for_area(
        &mut self,
        level: crate::level::LevelId,
        area: u8,
        mario: &crate::mario::MarioState,
    ) {
        let preset = Self::default_mode_for_area(level, area);
        self.area_default_mode = preset;
        self.mode = preset;
        self.smooth_follow = true;
        self.manual_yaw = 0;
        self.manual_pitch = 0;
        self.sync_submerged_mode(mario);
        self.initialized = false;
        self.update(mario.pos, mario.face_angle.0);
    }

    /// Conmuta automáticamente entre `WaterSurface`, `BehindMario` y el modo terrestre del área
    /// según la profundidad bajo la superficie (`set_submerged_cam_preset_and_spawn_bubbles`,
    /// `mario.c:1420-1445`).
    pub fn sync_submerged_mode(&mut self, mario: &crate::mario::MarioState) {
        use crate::mario::actions::{ACT_GROUP_MASK, ACT_GROUP_SUBMERGED};

        if matches!(
            self.mode,
            CameraMode::FirstPerson | CameraMode::InsideCannon { .. }
        ) {
            return;
        }

        let submerged = (mario.action & ACT_GROUP_MASK) == ACT_GROUP_SUBMERGED;
        let metal_water = (mario.action & crate::mario::water::action_flags::METAL_WATER) != 0;
        if submerged && !metal_water {
            let depth = (mario.water_level - 80.0) - mario.pos.y;
            let swim_pitch = mario.face_angle.1 .0;
            if depth > 800.0
                || (matches!(self.mode, CameraMode::BehindMario { .. }) && depth >= 400.0)
            {
                self.mode = CameraMode::BehindMario { pitch: swim_pitch };
            } else {
                self.mode = CameraMode::WaterSurface {
                    water_y: mario.water_level,
                };
            }
        } else if mario.action != crate::mario::caps::ids::FLYING
            && matches!(
                self.mode,
                CameraMode::BehindMario { .. } | CameraMode::WaterSurface { .. }
            )
        {
            self.mode = self.area_default_mode;
        }
    }

    fn step_smooth(
        &mut self,
        goal_cam_yaw: i16,
        max_yaw_step: i16,
        yaw_div: i32,
        goal_dist: f32,
        goal_y: f32,
        goal_pitch: i16,
    ) -> (i16, f32, f32, i16) {
        if !self.initialized {
            self.visual_cam_yaw = goal_cam_yaw;
            self.visual_dist = goal_dist;
            self.visual_pos_y = goal_y;
            self.visual_pitch = goal_pitch;
            self.initialized = true;
            return (goal_cam_yaw, goal_dist, goal_y, goal_pitch);
        }

        let diff = goal_cam_yaw.wrapping_sub(self.visual_cam_yaw);
        if diff.unsigned_abs() <= 16 {
            self.visual_cam_yaw = goal_cam_yaw;
        } else {
            let max_s = i32::from(max_yaw_step);
            let mut step = (i32::from(diff) / yaw_div).clamp(-max_s, max_s) as i16;
            if step == 0 {
                step = diff.signum();
            }
            self.visual_cam_yaw = self.visual_cam_yaw.wrapping_add(step);
        }

        if self.visual_dist < goal_dist {
            self.visual_dist = (self.visual_dist + 28.0).min(goal_dist);
        } else if self.visual_dist > goal_dist {
            self.visual_dist = (self.visual_dist - 48.0).max(goal_dist);
        }

        self.visual_pos_y += (goal_y - self.visual_pos_y) * 0.35;

        let pdiff = goal_pitch.wrapping_sub(self.visual_pitch);
        if pdiff.unsigned_abs() <= 16 {
            self.visual_pitch = goal_pitch;
        } else {
            let pstep = (i32::from(pdiff) / 6).clamp(-0x0280, 0x0280) as i16;
            self.visual_pitch = self.visual_pitch.wrapping_add(pstep);
        }

        (
            self.visual_cam_yaw,
            self.visual_dist,
            self.visual_pos_y,
            self.visual_pitch,
        )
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
                self.mode = self.area_default_mode;
                self.manual_pitch = 0;
            }
            return;
        }

        // Botón `R`: alterna entre cámara Mario (`LakituRadial` tras Mario) y el modo fijo/8-dir del área.
        if input.just_pressed(crate::buttons::R) {
            self.mode = if matches!(self.mode, CameraMode::LakituRadial) {
                if matches!(self.area_default_mode, CameraMode::LakituRadial) {
                    CameraMode::Radial8Dir
                } else {
                    self.area_default_mode
                }
            } else {
                CameraMode::LakituRadial
            };
        }

        if matches!(self.mode, CameraMode::Radial8Dir) {
            if input.just_pressed(crate::buttons::C_LEFT) {
                self.manual_yaw = self.manual_yaw.wrapping_sub(0x2000);
            }
            if input.just_pressed(crate::buttons::C_RIGHT) {
                self.manual_yaw = self.manual_yaw.wrapping_add(0x2000);
            }
        } else {
            if input.held(crate::buttons::C_LEFT) {
                self.manual_yaw = self.manual_yaw.wrapping_sub(0x0380);
            }
            if input.held(crate::buttons::C_RIGHT) {
                self.manual_yaw = self.manual_yaw.wrapping_add(0x0380);
            }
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

                if !self.smooth_follow {
                    // Vía exacta sin amortiguación para `Simulacion::new` (`golden.rs`).
                    let rumbo_orbita = if self.manual_yaw == 0 {
                        mario_face_yaw
                    } else {
                        mario_face_yaw.wrapping_add(Angle(self.manual_yaw))
                    };
                    let sin_y = sins(rumbo_orbita.0);
                    let cos_y = coss(rumbo_orbita.0);
                    self.pos = Vec3f::new(
                        self.focus.x - self.distance * sin_y,
                        self.focus.y + 75.0,
                        self.focus.z - self.distance * cos_y,
                    );
                    self.yaw = rumbo_orbita.wrapping_add(Angle(HALF_TURN));
                    return;
                }

                let goal_cam_yaw = mario_face_yaw
                    .0
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                let goal_y = self.focus.y + 75.0;
                let (cam_yaw, dist, pos_y, _) =
                    self.step_smooth(goal_cam_yaw, 0x0240, 8, self.distance, goal_y, 0);
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
            }
            CameraMode::AreaRadial { center_x, center_z } => {
                // `update_radial_camera` (`camera.c:902-920`): foco radial sobre `(center_x, center_z)`.
                self.focus = mario_pos + Vec3f::new(0.0, 125.0, 0.0);
                let dx = mario_pos.x - center_x;
                let dz = mario_pos.z - center_z;
                let base_yaw = if dx * dx + dz * dz > 1.0 {
                    atan2s(dz, dx)
                } else {
                    self.visual_cam_yaw
                };
                let goal_cam_yaw = base_yaw.wrapping_add(self.manual_yaw);
                let goal_dist = self.distance + 150.0;
                let goal_y = self.focus.y + 115.0;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(goal_cam_yaw, 0x0380, 6, goal_dist, goal_y, 0);
                    (cy, d, py)
                } else {
                    (goal_cam_yaw, goal_dist, goal_y)
                };
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
            }
            CameraMode::Radial8Dir => {
                // `update_8_directions_camera` (`camera.c:928`): cámara paralela de rumbo base `0`
                // rotada en escalones de 45° (`0x2000`) mediante `C_LEFT` / `C_RIGHT`.
                self.focus = mario_pos + Vec3f::new(0.0, 125.0, 0.0);
                let octante = ((i32::from(self.manual_yaw) + 0x1000) & !0x1FFF) as i16;
                let goal_dist = self.distance + 150.0;
                let goal_y = self.focus.y + 115.0;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) = self.step_smooth(octante, 0x0400, 4, goal_dist, goal_y, 0);
                    (cy, d, py)
                } else {
                    (octante, goal_dist, goal_y)
                };
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
            }
            CameraMode::BehindMario { pitch } => {
                self.focus = mario_pos + Vec3f::new(0.0, 95.0, 0.0);
                let goal_cam_yaw = mario_face_yaw
                    .0
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                let goal_dist = 620.0;
                let (cam_yaw, dist, eff_pitch) = if self.smooth_follow {
                    let goal_y = self.focus.y - goal_dist * sins(pitch) + 70.0;
                    let (cy, d, _, ep) =
                        self.step_smooth(goal_cam_yaw, 0x0280, 6, goal_dist, goal_y, pitch);
                    (cy, d, ep)
                } else {
                    (goal_cam_yaw, goal_dist, pitch)
                };
                let cp = coss(eff_pitch);
                let sp = sins(eff_pitch);
                let horiz = dist * cp;
                let pos_y = self.focus.y - dist * sp + 70.0;
                self.visual_pos_y = pos_y;
                self.pos = Vec3f::new(
                    self.focus.x + horiz * sins(cam_yaw),
                    pos_y,
                    self.focus.z + horiz * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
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
                // Seguimiento cercano y rápido para niveles de tobogán (`mode_slide_camera`, `camera.c:2507`).
                self.focus = mario_pos + Vec3f::new(0.0, 100.0, 0.0);
                let goal_cam_yaw = mario_face_yaw
                    .0
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                let goal_dist = 640.0;
                let goal_y = self.focus.y + 155.0;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(goal_cam_yaw, 0x0600, 4, goal_dist, goal_y, 0);
                    (cy, d, py)
                } else {
                    (goal_cam_yaw, 500.0, mario_pos.y + 230.0)
                };
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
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
                let out_yaw = atan2s(mario_pos.z - center_z, mario_pos.x - center_x)
                    .wrapping_add(self.manual_yaw);
                let goal_y = self.focus.y + 160.0;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) = self.step_smooth(out_yaw, 0x0400, 6, 640.0, goal_y, 0);
                    (cy, d, py)
                } else {
                    (out_yaw, 640.0, goal_y)
                };
                self.pos = Vec3f::new(
                    mario_pos.x + sins(cam_yaw) * dist,
                    pos_y,
                    mario_pos.z + coss(cam_yaw) * dist,
                );
                self.yaw = Self::yaw_hacia_camara(self.focus, self.pos);
            }
            CameraMode::WaterSurface { water_y } => {
                self.focus = Vec3f::new(mario_pos.x, mario_pos.y + 90.0, mario_pos.z);
                let goal_cam_yaw = mario_face_yaw
                    .0
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                let goal_y = (water_y + 150.0).max(self.focus.y + 60.0);
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(goal_cam_yaw, 0x0240, 8, self.distance, goal_y, 0);
                    (cy, d, py)
                } else {
                    (goal_cam_yaw, self.distance, goal_y)
                };
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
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
            && matches!(
                self.mode,
                CameraMode::LakituRadial | CameraMode::AreaRadial { .. }
            )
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
                && matches!(
                    self.mode,
                    CameraMode::LakituRadial | CameraMode::AreaRadial { .. }
                )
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
        let horiz_sq = dx * dx + dz * dz;
        if horiz_sq >= 120.0 * 120.0 {
            self.pos = segura;
            if self.smooth_follow {
                let horiz = libm::sqrtf(horiz_sq);
                if horiz < self.visual_dist {
                    self.visual_dist = horiz;
                }
            }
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

    #[test]
    fn giro_brusco_de_mario_se_amortigua_y_recuperacion_de_pared_es_gradual() {
        let mut m = crate::mario::MarioState::new(Vec3f::new(0.0, 0.0, 0.0));
        m.face_angle.0 = Angle(0);
        let mut cam = Camera::new();
        cam.snap_for_area(crate::level::LevelId::Jrb, 1, &m);
        let yaw_inicial = cam.yaw.0;

        // Mario gira 180° en un solo frame: Lakitu no debe saltar 180° (`0x8000`), sino <= 0x0240.
        m.face_angle.0 = Angle(HALF_TURN);
        cam.update(m.pos, m.face_angle.0);
        let salto = cam.yaw.0.wrapping_sub(yaw_inicial).unsigned_abs();
        assert!(
            salto > 0 && salto <= 0x0240,
            "un giro de 180 grados de Mario debe amortiguarse a <= 0x0240 por frame: salto={salto:#x}"
        );

        // Si un muro acercó la lente a 210 u y desaparece, la cámara se aleja a <= 28 u/frame.
        cam.visual_dist = 210.0;
        cam.update(m.pos, m.face_angle.0);
        let dx = cam.pos.x - cam.focus.x;
        let dz = cam.pos.z - cam.focus.z;
        let dist_1 = libm::sqrtf(dx * dx + dz * dz);
        assert!(
            (dist_1 - 238.0).abs() < 1.0,
            "la distancia tras despejar un muro debe crecer gradualmente (+28 u/frame): {dist_1}"
        );
    }

    #[test]
    fn camara_subacuatica_alterna_entre_superficie_fondo_y_tierra() {
        let mut m = crate::mario::MarioState::new(Vec3f::new(0.0, 950.0, 0.0));
        m.water_level = 1024.0;
        m.action = crate::mario::water::ids::WATER_IDLE;
        let mut cam = Camera::new();
        cam.snap_for_area(crate::level::LevelId::Jrb, 1, &m);
        assert!(
            matches!(cam.mode, CameraMode::WaterSurface { .. }),
            "cerca de la lámina de agua debe usar WaterSurface: {:?}",
            cam.mode
        );

        // A más de 800 u bajo la superficie pasa a `BehindMario` siguiendo la inclinación.
        m.pos.y = 50.0;
        m.face_angle.1 = Angle(-0x2000);
        cam.sync_submerged_mode(&m);
        assert_eq!(cam.mode, CameraMode::BehindMario { pitch: -0x2000 });

        // Al salir a tierra firme restaura el modo base del área.
        m.action = crate::mario::actions::ACT_WALKING;
        cam.sync_submerged_mode(&m);
        assert_eq!(cam.mode, CameraMode::LakituRadial);
    }
}
