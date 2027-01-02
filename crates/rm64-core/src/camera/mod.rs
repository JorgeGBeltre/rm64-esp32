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
    /// Modo radial hacia afuera (`CAMERA_MODE_OUTWARD_RADIAL`, `GEO_CAMERA(2, ...)`, `camera.c:1200`):
    /// la cámara se sitúa entre `(center_x, center_z)` y Mario mirando hacia afuera (+180° en `DDD 1`, `LLL 2`, `TTC 1`).
    OutwardRadial {
        /// Centro X del eje interior del área.
        center_x: f32,
        /// Centro Z del eje interior del área.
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
    /// Tope temporal de distancia impuesto por una pared cercana para evitar oscilación diente de sierra.
    wall_clamp_dist: f32,
    /// Fotogramas restantes de histéresis tras contacto con muro antes de volver a alejar la lente.
    wall_hold_frames: u8,
    /// Desfase angular dinámico `sModeOffsetYaw` (`±60° = ±0x2AAA`) de `radial_camera_move` (`camera.c:949-1080`).
    mode_offset_yaw: i16,
    /// Velocidad de avance actual de Mario (`m->forwardVel`), usada por `AreaRadial` y `LakituRadial`.
    mario_forward_vel: f32,
    /// Si el jugador mantiene inclinado el stick analógico este fotograma.
    mario_stick_nonzero: bool,
    /// Elevación extra del modo `CAMERA_MODE_FREE_ROAM` (`+100 u` frente a `CAMERA_MODE_CLOSE`, `camera.c:2316`).
    free_roam_extra_y: f32,
    /// Si el área opera con `CAM_MOVE_ZOOMED_OUT` (`+400..575 u` dist, `+280..392 u` altura, `#30`).
    pub zoomed_out: bool,
    /// Desfase base de `BossFight` (`mario_yaw + 90°`, `cutscene_bowser_arena_end`, `CAM-01`).
    boss_offset_yaw: i16,
    /// Impulso angular restante de `C_LEFT` / `C_RIGHT` en `LakituRadial` (`sCSideButtonYaw`, `CAM-17`).
    c_side_button_yaw: i16,
    /// Si `BehindMario` proviene de vuelo/cañón (`850 u`, `#31`) en lugar de inmersión (`620 u`).
    flying_behind: bool,
    /// Habitación interior activa en `Big Boo's Haunt` (`>= 2` = interior de la mansión).
    indoor_bbh_room: u8,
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
            wall_clamp_dist: 800.0,
            wall_hold_frames: 0,
            mode_offset_yaw: 0,
            mario_forward_vel: 0.0,
            mario_stick_nonzero: false,
            free_roam_extra_y: 100.0,
            zoomed_out: false,
            boss_offset_yaw: -0x4000,
            c_side_button_yaw: 0,
            flying_behind: false,
            indoor_bbh_room: 0,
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
            (L::Ddd, 1) => CameraMode::OutwardRadial {
                center_x: 2560.0,
                center_z: 512.0,
            },
            (L::Lll, 2) | (L::Ttc, 1) => CameraMode::OutwardRadial {
                center_x: 0.0,
                center_z: 0.0,
            },
            (L::Bowser1 | L::Bowser2 | L::Bowser3, 1) => CameraMode::BossFight {
                boss_pos: Vec3f::ZERO,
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
        self.mode_offset_yaw = 0;
        self.mario_forward_vel = mario.forward_vel;
        self.mario_stick_nonzero = mario.stick_x != 0.0 || mario.stick_y != 0.0;
        self.free_roam_extra_y = match (level, area) {
            // `GEO_CAMERA(4, ...)` (`CAMERA_MODE_CLOSE`) o `GEO_CAMERA(13, ...)` (interior fijo/cerrado).
            (crate::level::LevelId::Bbh, 1)
            | (crate::level::LevelId::CastleInside, _)
            | (crate::level::LevelId::Ddd, 2)
            | (crate::level::LevelId::Sl, 2)
            | (crate::level::LevelId::Ssl, 2 | 3) => 0.0,
            _ => 100.0,
        };
        // `camera.c:1156, 1185, 3378-3411`: `CAM_MOVE_ZOOMED_OUT` (`lakitu_zoom(400.f, 0x900)`)
        // en `CCM 1`, `LLL 1` y los cursos `CAMERA_MODE_8_DIRECTIONS`.
        self.zoomed_out = matches!(
            (level, area),
            (
                crate::level::LevelId::Ccm
                    | crate::level::LevelId::Lll
                    | crate::level::LevelId::Rr
                    | crate::level::LevelId::Vcutm
                    | crate::level::LevelId::Bitdw
                    | crate::level::LevelId::Bitfs
                    | crate::level::LevelId::Bits,
                1
            ) | (crate::level::LevelId::Lll, 2)
        );
        self.zoom_mode = if self.zoomed_out { 2 } else { 0 };
        self.distance = 800.0;
        self.boss_offset_yaw = mario.face_angle.0 .0.wrapping_add(0x4000);
        self.c_side_button_yaw = 0;
        self.flying_behind = false;
        self.indoor_bbh_room = 0;
        self.wall_clamp_dist = self.distance;
        self.wall_hold_frames = 0;
        self.sync_submerged_mode(mario);
        self.initialized = false;
        self.update(mario.pos, mario.face_angle.0);
    }

    /// Ajusta el arranque de Lakitu para las 7 demos oficiales (`camera.c:3328, 3341`, `INT-07`):
    /// - En `Bowser1` con `gCurrDemoInput != NULL` no se ejecuta `CUTSCENE_ENTER_BOWSER_ARENA`, por
    ///   lo que `sModeOffsetYaw = 0` (`cam.yaw = 0x2000 = +8192`).
    /// - En modos `LakituRadial` (`BBH`, `HMC`) y `Slide` (`PSS`), `reset_camera` sitúa a Lakitu a
    ///   `400 u` tras Mario para que se aleje progresivamente hacia `700..800 u`.
    pub fn configure_for_demo(
        &mut self,
        level: crate::level::LevelId,
        mario: &crate::mario::MarioState,
    ) {
        if level == crate::level::LevelId::Bowser1 {
            self.boss_offset_yaw = 0;
            self.initialized = false;
            self.update(mario.pos, mario.face_angle.0);
        } else if matches!(self.mode, CameraMode::LakituRadial | CameraMode::Slide) {
            let behind_yaw = mario.face_angle.0 .0.wrapping_add(HALF_TURN);
            self.visual_cam_yaw = behind_yaw;
            self.visual_dist = 400.0;
            let focus_y = mario.pos.y
                + if matches!(self.mode, CameraMode::Slide) {
                    50.0
                } else {
                    120.0
                };
            let init_y = focus_y + 125.0 + self.free_roam_extra_y;
            self.focus = Vec3f::new(mario.pos.x, focus_y, mario.pos.z);
            self.pos = Vec3f::new(
                self.focus.x + 400.0 * sins(behind_yaw),
                init_y,
                self.focus.z + 400.0 * coss(behind_yaw),
            );
            self.visual_pos_y = init_y;
            self.visual_pitch = 0x0C00;
            self.yaw = Angle(behind_yaw);
            self.initialized = true;
        }
    }

    /// Entrega continua desde una cámara cinemática (`CAM_FLAG_SMOOTH_MOVEMENT`, `camera.c:9624`),
    /// manteniendo `from_pos` y `from_focus` en el cuadro de salida para evitar cortes secos.
    pub fn handoff_from_cutscene(
        &mut self,
        level: crate::level::LevelId,
        area: u8,
        mario: &crate::mario::MarioState,
        from_pos: Vec3f,
        from_focus: Vec3f,
    ) {
        self.snap_for_area(level, area, mario);
        self.pos = from_pos;
        self.focus = from_focus;
        let dx = from_pos.x - mario.pos.x;
        let dz = from_pos.z - mario.pos.z;
        let xz_dist = libm::sqrtf(dx * dx + dz * dz).max(120.0);
        let yaw = atan2s(dz, dx);
        self.yaw = Angle(yaw);
        self.visual_cam_yaw = yaw;
        self.visual_dist = xz_dist;
        self.visual_pos_y = from_pos.y;
        self.wall_clamp_dist = xz_dist.max(self.distance);
        self.smooth_follow = true;
        self.initialized = true;
    }

    /// Registra la velocidad y actividad de stick de Mario previas a [`Self::update`].
    pub fn set_mario_motion(&mut self, forward_vel: f32, stick_nonzero: bool) {
        self.mario_forward_vel = forward_vel;
        self.mario_stick_nonzero = stick_nonzero;
    }

    /// Informa a la cámara de la sala interior activa en `Big Boo's Haunt` (`room >= 2`).
    pub fn set_indoor_room(&mut self, room: u8) {
        self.indoor_bbh_room = room;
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
        let flying_or_cannon = mario.action == crate::mario::caps::ids::FLYING
            || mario.action == crate::mario::full_actions::catalog::ACT_SHOT_FROM_CANNON;
        if flying_or_cannon {
            // `act_flying` / `act_shot_from_cannon` (`mario_actions_airborne.c:1666, 1743`, `#31` `CAM-20`).
            self.flying_behind = true;
            self.mode = CameraMode::BehindMario {
                pitch: mario.face_angle.1 .0,
            };
        } else if submerged && !metal_water {
            self.flying_behind = false;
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
        } else if matches!(
            self.mode,
            CameraMode::BehindMario { .. } | CameraMode::WaterSurface { .. }
        ) {
            self.flying_behind = false;
            self.mode = self.area_default_mode;
        }
    }

    /// `set_camera_height` (`camera.c`): la cámara nunca queda a menos de 125 del suelo que tiene
    /// debajo ni del suelo de Mario, y baja si toca el techo.
    fn subir_sobre_el_suelo(
        &mut self,
        mario_pos: Vec3f,
        grid: &crate::collision::SpatialCollisionGrid,
    ) {
        const MARGEN: f32 = 125.0;
        let suelo = |x: f32, y: f32, z: f32| {
            grid.find_floor(Vec3f::new(x, y, z))
                .map_or(-11_000.0, |s| s.height)
        };
        let suelo_mario = suelo(mario_pos.x, mario_pos.y + 10.0, mario_pos.z);
        let minimo = suelo(self.pos.x, self.pos.y + 100.0, self.pos.z).max(suelo_mario) + MARGEN;
        if self.pos.y < minimo {
            self.pos.y = minimo;
        }
        if let Some(techo) = grid.find_ceil(Vec3f::new(self.pos.x, self.pos.y - 50.0, self.pos.z)) {
            let maximo = techo.height - MARGEN;
            if self.pos.y > maximo && suelo_mario + MARGEN < maximo {
                self.pos.y = maximo;
            }
        }
        self.visual_pos_y = self.pos.y;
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

        let eff_goal_dist = if self.wall_hold_frames > 0 {
            self.wall_hold_frames -= 1;
            goal_dist.min(self.wall_clamp_dist + 6.0)
        } else {
            self.wall_clamp_dist = goal_dist;
            goal_dist
        };
        if self.visual_dist + 14.0 < eff_goal_dist {
            self.visual_dist = (self.visual_dist + 18.0).min(eff_goal_dist);
        } else if self.visual_dist > eff_goal_dist + 4.0 {
            self.visual_dist = (self.visual_dist - 48.0).max(eff_goal_dist);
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
            // `move_mario_head_c_up` (`camera.c:2665-2688`): `sCUpCameraPitch += stickY * 10`
            // (`[-0x2000, 0x38E3]`, negativo = mirar arriba al techo), `sModeOffsetYaw -= stickX * 10`
            // (`[-0x5555, 0x5555]`).
            self.manual_yaw = (i32::from(self.manual_yaw) - i32::from(input.stick_x) * 10)
                .clamp(-0x5555, 0x5555) as i16;
            self.manual_pitch = (i32::from(self.manual_pitch) + i32::from(input.stick_y) * 10)
                .clamp(-0x2000, 0x38E3) as i16;
            if input.just_pressed(
                crate::buttons::B
                    | crate::buttons::A
                    | crate::buttons::C_DOWN
                    | crate::buttons::C_LEFT
                    | crate::buttons::C_RIGHT,
            ) {
                self.mode = self.area_default_mode;
                self.manual_pitch = 0;
                self.manual_yaw = 0;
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
        } else if matches!(self.mode, CameraMode::LakituRadial) {
            // `sCSideButtonYaw` (`camera.c:2140-2158, 4858`, `CAM-17`): 16 cuadros × `0x200` (`45°`)
            // activos tanto andando como parado, sin acumular `manual_yaw` permanente.
            if input.just_pressed(crate::buttons::C_LEFT) {
                self.c_side_button_yaw = -0x1000;
            }
            if input.just_pressed(crate::buttons::C_RIGHT) {
                self.c_side_button_yaw = 0x1000;
            }
        } else {
            if input.just_pressed(crate::buttons::C_LEFT) {
                self.manual_yaw = self.manual_yaw.wrapping_sub(0x2AAA);
            }
            if input.just_pressed(crate::buttons::C_RIGHT) {
                self.manual_yaw = self.manual_yaw.wrapping_add(0x2AAA);
            }
        }
        // Un solo estado cercano/alejado (`#30` `CAE-24` / `CAM-18`):
        // - `C_DOWN` aleja `+400 u` si está cercano; si ya empezó o está alejado, no hace nada.
        // - `C_UP` acerca a la distancia normal si está alejado (la entrada en `FirstPerson`
        //   desde estado cercano la gestiona `simulacion.rs` solo cuando Mario lo permite).
        // Nadando, volando y en el tobogán no hay zoom: tampoco se apunta para después.
        let con_zoom = !matches!(
            self.mode,
            CameraMode::WaterSurface { .. } | CameraMode::BehindMario { .. } | CameraMode::Slide
        );
        if con_zoom && input.just_pressed(crate::buttons::C_UP) && self.zoomed_out {
            self.zoomed_out = false;
            self.zoom_mode = 0;
            self.distance = 800.0;
        }
        if con_zoom && input.just_pressed(crate::buttons::C_DOWN) && !self.zoomed_out {
            self.zoomed_out = true;
            self.zoom_mode = 2;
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
                // Enfoque a Mario con offset de altura (`camera.c:2258`).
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

                // `update_default_camera` (`CAMERA_MODE_FREE_ROAM` / `CAMERA_MODE_CLOSE`,
                // `camera.c:2095-2375`): cuerda elástica desde la posición previa de Lakitu.
                // Mientras Mario se desplaza (`forward_vel != 0`) y `xz_dist >= 250`, Lakitu NO
                // fuerza el giro hacia `mario_face_yaw + 180°`, sino que pivota de forma natural
                // por geometría; al detenerse, se alinea suavemente (`0xC0` en `FREE_ROAM`,
                // `0x100` en `CLOSE`, `0x20` con stick inclinado).
                let behind_yaw = mario_face_yaw.0.wrapping_add(HALF_TURN);
                let en_sala_bbh = self.indoor_bbh_room >= 2;
                let (zoom_d, zoom_y) = if self.zoomed_out && !en_sala_bbh {
                    (310.0, 205.0)
                } else {
                    (0.0, 0.0)
                };
                let goal_dist = if en_sala_bbh {
                    self.distance.min(460.0)
                } else {
                    // `update_default_camera` (`camera.c:2236`): `zoomDist - 100.f` (`700.0 u`).
                    (self.distance - 100.0).max(400.0) + zoom_d
                };
                let goal_y = if en_sala_bbh {
                    self.focus.y + 95.0
                } else {
                    // En interiores (`CAMERA_MODE_CLOSE`) alejar la cámara no la sube.
                    let zoom_y = if self.free_roam_extra_y > 0.0 {
                        zoom_y
                    } else {
                        0.0
                    };
                    self.focus.y + 5.0 + self.free_roam_extra_y + zoom_y
                };
                if !self.initialized {
                    let (_, dist, pos_y, _) =
                        self.step_smooth(behind_yaw, 0x0240, 1, goal_dist, goal_y, 0);
                    self.pos = Vec3f::new(
                        self.focus.x + dist * sins(behind_yaw),
                        pos_y,
                        self.focus.z + dist * coss(behind_yaw),
                    );
                    self.yaw = Angle(behind_yaw);
                    return;
                }

                let tdx = self.pos.x - mario_pos.x;
                let tdz = self.pos.z - mario_pos.z;
                let xz_dist = libm::sqrtf(tdx * tdx + tdz * tdz);
                let mut tether_yaw = if xz_dist > 1.0 {
                    atan2s(tdz, tdx)
                } else {
                    self.visual_cam_yaw
                };

                let idle_rate: i32 = if self.mario_stick_nonzero {
                    0x20
                } else if self.free_roam_extra_y > 0.0 {
                    0xC0
                } else {
                    0x100
                };
                let yaw_vel: i32 = if xz_dist < 250.0 {
                    0x1000
                } else if self.mario_forward_vel.abs() < 0.01 {
                    idle_rate
                } else {
                    0
                };
                if self.c_side_button_yaw > 0 {
                    tether_yaw = tether_yaw.wrapping_add(0x0200);
                    self.c_side_button_yaw = (self.c_side_button_yaw - 0x0100).max(0);
                } else if self.c_side_button_yaw < 0 {
                    tether_yaw = tether_yaw.wrapping_sub(0x0200);
                    self.c_side_button_yaw = (self.c_side_button_yaw + 0x0100).min(0);
                } else if yaw_vel != 0 {
                    let d = behind_yaw.wrapping_sub(tether_yaw);
                    let step = i32::from(d).clamp(-yaw_vel, yaw_vel) as i16;
                    tether_yaw = tether_yaw.wrapping_add(step);
                }

                let (cam_yaw, dist, pos_y, _) =
                    self.step_smooth(tether_yaw, 0x0C00, 1, goal_dist, goal_y, 0);
                self.pos = Vec3f::new(
                    self.focus.x + dist * sins(cam_yaw),
                    pos_y,
                    self.focus.z + dist * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
            }
            CameraMode::AreaRadial { center_x, center_z } => {
                // `update_radial_camera` + `radial_camera_move` (`camera.c:902-1080`):
                // foco radial sobre `(center_x, center_z)` con `baseDist = 1000` y desplazamiento
                // dinámico `sModeOffsetYaw` de hasta `±60°` (`±0x2AAA`) para situarse tras Mario
                // cuando rodea la montaña o la fortaleza (`CCM 1`, `WF 1`, `BoB 1`).
                self.focus = mario_pos + Vec3f::new(0.0, 125.0, 0.0);
                let dx = mario_pos.x - center_x;
                let dz = mario_pos.z - center_z;
                let base_yaw = if dx * dx + dz * dz > 1.0 {
                    atan2s(dz, dx)
                } else {
                    self.visual_cam_yaw
                };
                if self.smooth_follow && self.initialized && self.wall_hold_frames == 0 {
                    let prev_yaw = atan2s(self.pos.z - mario_pos.z, self.pos.x - mario_pos.x);
                    let yaw_offset =
                        i32::from(prev_yaw.wrapping_sub(base_yaw)).clamp(-0x2AAA, 0x2AAA) as i16;
                    let rot_speed = ((self.mario_forward_vel.abs() / 32.0) * 128.0) as i32;
                    if rot_speed > 0 {
                        self.mode_offset_yaw = crate::mario::moving::approach_s32(
                            i32::from(self.mode_offset_yaw),
                            i32::from(yaw_offset),
                            rot_speed,
                            rot_speed,
                        )
                        .clamp(-0x5554, 0x5554)
                            as i16;
                    }
                } else if self.wall_hold_frames > 0 {
                    self.wall_hold_frames -= 1;
                }
                let goal_cam_yaw = base_yaw
                    .wrapping_add(self.mode_offset_yaw)
                    .wrapping_add(self.manual_yaw);
                let (extra_dist, extra_y) = if self.zoomed_out {
                    (310.0, 317.0)
                } else {
                    (0.0, 0.0)
                };
                let goal_dist = 1_000.0 + extra_dist;
                let goal_y = self.focus.y + 150.0 + extra_y;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(goal_cam_yaw, 0x0600, 1, goal_dist, goal_y, 0);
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
                let (extra_dist, extra_y) = if self.zoomed_out {
                    (335.0, 317.0)
                } else {
                    (0.0, 0.0)
                };
                let goal_dist = 800.0 + 150.0 + extra_dist;
                let goal_y = self.focus.y + 115.0 + extra_y;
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
                let (goal_dist, max_step, div) = if self.flying_behind {
                    (850.0, 0x0800_i16, 2_i32)
                } else {
                    (620.0, 0x0280_i16, 6_i32)
                };
                let (cam_yaw, dist, eff_pitch) = if self.smooth_follow {
                    let goal_y = self.focus.y - goal_dist * sins(pitch) + 70.0;
                    let (cy, d, _, ep) =
                        self.step_smooth(goal_cam_yaw, max_step, div, goal_dist, goal_y, pitch);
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
                let elev = self.manual_pitch.saturating_neg();
                let cp = coss(elev);
                let sp = sins(elev);
                self.focus = self.pos
                    + Vec3f::new(
                        sins(look_yaw) * cp * 200.0,
                        sp * 200.0,
                        coss(look_yaw) * cp * 200.0,
                    );
                self.yaw = Angle(look_yaw).wrapping_add(Angle(HALF_TURN));
            }
            CameraMode::Slide => {
                // `update_slide_camera` (`camera.c:1950-1995`, `INT-07`): recalcula cada cuadro el
                // ángulo geométrico `vec3f_get_dist_and_angle(c->focus, c->pos)` y acerca `camYaw`
                // a `mario.faceAngle + 180°` a `0x80`/cuadro y `camPitch` a `0x1555` a `0x100`/cuadro,
                // situando la lente a `800 u` por cuerda esférica para seguir curvas de 90° (`PSS`).
                self.focus = mario_pos + Vec3f::new(0.0, 50.0, 0.0);
                let goal_cam_yaw = mario_face_yaw
                    .0
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                if !self.smooth_follow {
                    self.pos = Vec3f::new(
                        self.focus.x + 500.0 * sins(goal_cam_yaw),
                        mario_pos.y + 230.0,
                        self.focus.z + 500.0 * coss(goal_cam_yaw),
                    );
                    self.yaw = Angle(goal_cam_yaw);
                    return;
                }
                let goal_dist = 800.0;
                let goal_pitch: i16 = 0x1555;
                if !self.initialized {
                    let cp = coss(goal_pitch);
                    let sp = sins(goal_pitch);
                    self.visual_cam_yaw = goal_cam_yaw;
                    self.visual_pitch = goal_pitch;
                    self.visual_dist = goal_dist * cp;
                    self.pos = Vec3f::new(
                        self.focus.x + goal_dist * cp * sins(goal_cam_yaw),
                        self.focus.y + goal_dist * sp,
                        self.focus.z + goal_dist * cp * coss(goal_cam_yaw),
                    );
                    self.visual_pos_y = self.pos.y;
                    self.yaw = Angle(goal_cam_yaw);
                    self.initialized = true;
                    return;
                }
                let dx = self.pos.x - self.focus.x;
                let dy = self.pos.y - self.focus.y;
                let dz = self.pos.z - self.focus.z;
                let horiz = libm::sqrtf(dx * dx + dz * dz);
                let mut cam_yaw = if horiz > 1.0 {
                    atan2s(dz, dx)
                } else {
                    self.visual_cam_yaw
                };
                let mut cam_pitch = atan2s(horiz.max(1.0), dy);
                let ydiff = i32::from(goal_cam_yaw.wrapping_sub(cam_yaw)).clamp(-0x0080, 0x0080);
                cam_yaw = cam_yaw.wrapping_add(ydiff as i16);
                let pdiff = i32::from(goal_pitch.wrapping_sub(cam_pitch)).clamp(-0x0100, 0x0100);
                cam_pitch = cam_pitch.wrapping_add(pdiff as i16);
                let cp = coss(cam_pitch);
                let sp = sins(cam_pitch);
                self.visual_cam_yaw = cam_yaw;
                self.visual_pitch = cam_pitch;
                self.visual_dist = goal_dist * cp;
                self.pos = Vec3f::new(
                    self.focus.x + goal_dist * cp * sins(cam_yaw),
                    self.focus.y + goal_dist * sp,
                    self.focus.z + goal_dist * cp * coss(cam_yaw),
                );
                self.visual_pos_y = self.pos.y;
                self.yaw = Angle(cam_yaw);
            }
            CameraMode::BossFight { boss_pos } => {
                // `update_boss_fight_camera` (`camera.c:1563-1605`): rumbo fijo de `45°` (`0x2000`)
                // más giro manual con botones C (`sModeOffsetYaw`), enfocando el punto medio entre
                // Mario y Bowser (o el centro `(0, mario.y, 0)` de la arena).
                let second = if boss_pos == Vec3f::ZERO {
                    Vec3f::new(0.0, mario_pos.y, 0.0)
                } else {
                    boss_pos
                };
                self.focus = Vec3f::new(
                    (mario_pos.x + second.x) * 0.5,
                    (mario_pos.y + second.y) * 0.5 + 125.0,
                    (mario_pos.z + second.z) * 0.5,
                );
                let dx = mario_pos.x - second.x;
                let dy = mario_pos.y - second.y;
                let dz = mario_pos.z - second.z;
                let raw_dist = libm::sqrtf(dx * dx + dy * dy + dz * dz);
                let mut goal_dist = (raw_dist * 1.6).clamp(800.0, 5_000.0);
                if self.zoomed_out {
                    goal_dist = (goal_dist * 1.75).min(5_000.0);
                }
                let base_yaw = self
                    .boss_offset_yaw
                    .wrapping_add(0x2000)
                    .wrapping_add(self.manual_yaw);
                let goal_y =
                    second.y.min(mario_pos.y) + if self.zoomed_out { 520.0 } else { 300.0 };
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(base_yaw, 0x0400, 4, goal_dist, goal_y, 0);
                    (cy, d, py)
                } else {
                    (base_yaw, goal_dist, goal_y)
                };
                let horiz = dist * coss(0x1000);
                self.pos = Vec3f::new(
                    self.focus.x + horiz * sins(cam_yaw),
                    pos_y,
                    self.focus.z + horiz * coss(cam_yaw),
                );
                self.yaw = Angle(cam_yaw);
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
            CameraMode::OutwardRadial { center_x, center_z } => {
                // `update_outward_radial_camera` (`camera.c:1200-1215`): suma `DEGREES(180)` (`0x8000`)
                // para situar a Lakitu en el interior mirando hacia afuera (`DDD 1`, `LLL 2`, `TTC 1`).
                self.focus = mario_pos + Vec3f::new(0.0, 125.0, 0.0);
                let cam_goal_yaw = atan2s(mario_pos.z - center_z, mario_pos.x - center_x)
                    .wrapping_add(self.manual_yaw)
                    .wrapping_add(HALF_TURN);
                let (extra_dist, extra_y) = if self.zoomed_out {
                    (310.0, 317.0)
                } else {
                    (0.0, 0.0)
                };
                let goal_dist = 1_000.0 + extra_dist;
                let goal_y = self.focus.y + 175.0 + extra_y;
                let (cam_yaw, dist, pos_y) = if self.smooth_follow {
                    let (cy, d, py, _) =
                        self.step_smooth(cam_goal_yaw, 0x0380, 6, goal_dist, goal_y, 0);
                    (cy, d, py)
                } else {
                    (cam_goal_yaw, goal_dist, goal_y)
                };
                self.pos = Vec3f::new(
                    self.focus.x + sins(cam_yaw) * dist,
                    pos_y,
                    self.focus.z + coss(cam_yaw) * dist,
                );
                self.yaw = Angle(cam_yaw);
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

        // `CAM-08` (`camera.c:925, 1001-1080`, `surface_load.c:413`): los modos radiales y de
        // 8 direcciones no acortan `dist` por paredes, pero `AreaRadial` sí gira `sModeOffsetYaw`
        // hasta `±105°` (`±0x4AAA`, acotado a `±0x5554`) alrededor de laderas que tapan a Mario (`CCM`).
        if let CameraMode::AreaRadial { center_x, center_z } = self.mode {
            if self.smooth_follow {
                let ray = self.pos - self.focus;
                let horiz_len = libm::sqrtf(ray.x * ray.x + ray.z * ray.z);
                let probe_blocked = |a: i16| -> bool {
                    let mx = self.focus.x + horiz_len * 0.55 * sins(a);
                    let mz = self.focus.z + horiz_len * 0.55 * coss(a);
                    let my = self.focus.y + ray.y * 0.55;
                    let ex = self.focus.x + horiz_len * 0.9 * sins(a);
                    let ez = self.focus.z + horiz_len * 0.9 * coss(a);
                    let ey = self.focus.y + ray.y * 0.9;
                    grid.find_camera_wall_collisions(Vec3f::new(mx, my, mz), 0.0, 110.0)
                        .num_collisions
                        > 0
                        || grid
                            .find_camera_wall_collisions(Vec3f::new(ex, ey, ez), 0.0, 110.0)
                            .num_collisions
                            > 0
                        || grid
                            .find_camera_floor(Vec3f::new(mx, my + 240.0, mz))
                            .is_some_and(|f| {
                                f.surface_type != SurfaceType::DEATH_PLANE && f.height > my + 80.0
                            })
                };
                if horiz_len > 200.0 && probe_blocked(self.yaw.0) {
                    let base_yaw = atan2s(mario_pos.z - center_z, mario_pos.x - center_x);
                    let mut chosen: Option<i16> = None;
                    for step_a in [
                        0x1400_i16, -0x1400, 0x2800, -0x2800, 0x3C00, -0x3C00, 0x4AAA, -0x4AAA,
                    ] {
                        let cand_yaw = self.yaw.0.wrapping_add(step_a);
                        let rel = cand_yaw.wrapping_sub(base_yaw);
                        if (-0x4AAA..=0x4AAA).contains(&rel) && !probe_blocked(cand_yaw) {
                            chosen = Some(rel);
                            break;
                        }
                    }
                    if let Some(avoid_off) = chosen {
                        let delta_off = ((i32::from(avoid_off) - i32::from(self.mode_offset_yaw))
                            / 8)
                        .clamp(-0x0400, 0x0400);
                        self.mode_offset_yaw = (i32::from(self.mode_offset_yaw) + delta_off)
                            .clamp(-0x5554, 0x5554)
                            as i16;
                        self.wall_hold_frames = 12;
                    }
                }
            }
            self.subir_sobre_el_suelo(mario_pos, grid);
            return;
        }
        if matches!(
            self.mode,
            CameraMode::Radial8Dir
                | CameraMode::OutwardRadial { .. }
                | CameraMode::BossFight { .. }
        ) {
            self.subir_sobre_el_suelo(mario_pos, grid);
            return;
        }

        // Si el mundo no tiene malla real cargada (o Mario está fuera de ella), no recortar nada.
        let Some(suelo_mario) =
            grid.find_floor(Vec3f::new(mario_pos.x, mario_pos.y + 120.0, mario_pos.z))
        else {
            return;
        };

        let mut deseado = self.pos;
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
        let eval_ray = |ray_delta: Vec3f| -> (f32, Vec3f, bool) {
            let punto_es_libre = |t: f32| -> Option<Vec3f> {
                let cand =
                    self.focus + Vec3f::new(ray_delta.x * t, ray_delta.y * t, ray_delta.z * t);
                let consulta_suelo = Vec3f::new(cand.x, cand.y.max(self.focus.y) + 250.0, cand.z);
                // `CAM-08`: la ausencia de suelo o un `DEATH_PLANE` bajo el abismo es aire libre,
                // jamás un muro sólido.
                if let Some(suelo) = grid.find_camera_floor(consulta_suelo) {
                    if suelo.surface_type == SurfaceType::CAMERA_BOUNDARY {
                        return None;
                    }
                    if suelo.surface_type != SurfaceType::DEATH_PLANE {
                        if suelo.height > self.focus.y + 140.0 {
                            return None;
                        }
                        if t >= 0.42
                            && suelo.surface_type == SurfaceType::CLOSE_CAMERA
                            && matches!(self.mode, CameraMode::LakituRadial)
                        {
                            return None;
                        }
                        if let Some(techo) =
                            grid.find_camera_ceil(Vec3f::new(cand.x, suelo.height + 10.0, cand.z))
                        {
                            if techo.height < cand.y + 120.0 {
                                return None;
                            }
                        }
                    }
                }
                let sonda_baja = Vec3f::new(cand.x, self.focus.y + 30.0, cand.z);
                if grid
                    .find_camera_wall_collisions(sonda_baja, 0.0, 110.0)
                    .num_collisions
                    > 0
                {
                    return None;
                }
                let sonda_alta = Vec3f::new(cand.x, cand.y, cand.z);
                if grid
                    .find_camera_wall_collisions(sonda_alta, 0.0, 110.0)
                    .num_collisions
                    > 0
                {
                    return None;
                }
                Some(cand)
            };

            let mut t_l = 1.0_f32 / PASOS as f32;
            let mut seg =
                self.focus + Vec3f::new(ray_delta.x * t_l, ray_delta.y * t_l, ray_delta.z * t_l);
            let mut hit = false;
            for paso in 1..=PASOS {
                let t = paso as f32 / PASOS as f32;
                if let Some(cand) = punto_es_libre(t) {
                    t_l = t;
                    seg = cand;
                } else {
                    let mut lo = if paso == 1 { 0.05 } else { t_l };
                    let mut hi = t;
                    for _ in 0..4 {
                        let mid = (lo + hi) * 0.5;
                        if let Some(cand) = punto_es_libre(mid) {
                            lo = mid;
                            seg = cand;
                        } else {
                            hi = mid;
                        }
                    }
                    t_l = lo;
                    seg.y += (1.0 - t_l) * 60.0;
                    hit = true;
                    break;
                }
            }
            (t_l, seg, hit)
        };

        let delta = deseado - self.focus;
        let (mut t_libre, mut segura, mut choco) = eval_ray(delta);

        // `rotate_camera_around_walls` (`camera.c:3040-3140`): si una pared bloquea el rayo
        // frontal en seguimiento suave, probar desvíos laterales para rodear la esquina en vez
        // de pegar un tirón brusco hacia adelante.
        if self.smooth_follow
            && choco
            && t_libre < 0.85
            && matches!(
                self.mode,
                CameraMode::LakituRadial | CameraMode::AreaRadial { .. }
            )
        {
            let horiz_len = libm::sqrtf(delta.x * delta.x + delta.z * delta.z);
            if horiz_len > 120.0 {
                let base_a = atan2s(delta.z, delta.x);
                let mut mejor_t = t_libre;
                let mut mejor_off = 0_i16;
                let mut mejor_seg = segura;
                let mut mejor_hit = choco;
                for off in [0x0380_i16, -0x0380, 0x0700, -0x0700] {
                    let a = base_a.wrapping_add(off);
                    let rd = Vec3f::new(horiz_len * sins(a), delta.y, horiz_len * coss(a));
                    let (ts, ss, hs) = eval_ray(rd);
                    if ts > mejor_t + 0.14 {
                        mejor_t = ts;
                        mejor_off = off;
                        mejor_seg = ss;
                        mejor_hit = hs;
                    }
                }
                if mejor_off != 0 {
                    let nudge = i32::from(mejor_off).clamp(-0x0240, 0x0240) as i16;
                    self.visual_cam_yaw = self.visual_cam_yaw.wrapping_add(nudge);
                    t_libre = mejor_t;
                    segura = mejor_seg;
                    choco = mejor_hit;
                }
            }
        }
        let _ = t_libre;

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
            if self.smooth_follow && choco {
                let wall_horiz = (libm::sqrtf(horiz_sq) - 8.0).max(125.0);
                self.wall_clamp_dist = wall_horiz;
                self.wall_hold_frames = 10;
                // Acercamiento continuo amortiguado y acotado (`<= 75 u/frame`, eliminando el
                // salto instantáneo de hasta `626 u` en 1 cuadro junto a paredes).
                let diff_d = wall_horiz - self.visual_dist;
                let step_d = (diff_d * 0.35).clamp(-75.0, 18.0);
                let target_d = (self.visual_dist + step_d).max(wall_horiz);
                let cur_h = libm::sqrtf(horiz_sq).max(1.0);
                let scale = target_d / cur_h;
                self.visual_dist = target_d;
                self.pos = Vec3f::new(
                    self.focus.x + dx * scale,
                    self.visual_pos_y + (segura.y - self.visual_pos_y) * 0.38,
                    self.focus.z + dz * scale,
                );
                self.visual_pos_y = self.pos.y;
            } else {
                self.pos = segura;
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

        // Si un muro acercó la lente a 210 u y desaparece, la cámara se aleja a +18 u/frame.
        cam.visual_dist = 210.0;
        cam.update(m.pos, m.face_angle.0);
        let dx = cam.pos.x - cam.focus.x;
        let dz = cam.pos.z - cam.focus.z;
        let dist_1 = libm::sqrtf(dx * dx + dz * dz);
        assert!(
            (dist_1 - 228.0).abs() < 1.0,
            "la distancia tras despejar un muro debe crecer gradualmente (+18 u/frame): {dist_1}"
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
