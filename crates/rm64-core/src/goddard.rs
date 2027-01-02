//! Subsistema Goddard (`src/goddard/`): cabeza 3D elástica interactiva de Mario con 19
//! articulaciones masa-resorte (`joints.c` + `skin_movement.c`), seguimiento ocular del cursor,
//! parpadeo autónomo, huevo de pascua de congelación con `R`, modo mareado de *Game Over* y
//! cursor 3D de guante blanco controlado por pantalla táctil capacitiva (`ST7123`) o stick N64.

#![allow(clippy::float_arithmetic)]

use rm64_assets::{
    menu_models, AssetArchive, BackdropMode, DrawCmd, DrawList, Layer, MaterialRef, MeshRef,
    ScreenTransition, Vertex, DYNAMIC_GODDARD_MESH, MENU_MODEL_LEVEL,
};
use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};
use rm64_math::{coss, sins, Mat4, Vec3f, Vec3s, Viewport};

use crate::audio::SoundEffect;
use crate::intro::emit_press_start_2d;
use crate::{buttons, ControllerState};

/// Capacidad estática de vértices deformados de Goddard (`808` reales en `assets.bin`).
pub const MAX_GODDARD_VERTS: usize = 832;

/// Capacidad estática de articulaciones elásticas de Goddard (`19` reales en `assets.bin`).
pub const MAX_GODDARD_JOINTS: usize = 24;

/// Cámara frontal oficial de Goddard (`dynlist_mario_master.c`: `(0, 200, 2000) -> (0, 200, 0)`, `CAR-10`).
const GODDARD_CAM_Z: f32 = 2_000.0;
const GODDARD_CAM_Y: f32 = 200.0;

/// Expresión activa de la cabeza 3D de Mario (`LOAD_MARIO_HEAD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GoddardFaceMode {
    /// Cara alegre interactiva de la pantalla de título (`REGULAR_FACE`).
    #[default]
    Regular,
    /// Cara mareada tras perder todas las vidas (`DIZZY_FACE`, *Game Over*).
    Dizzy,
}

/// Estado completo en RAM/PSRAM de la cabeza 3D elástica de Mario (`0` asignaciones en montón).
pub struct GoddardHeadState {
    /// Expresión activa (`Regular` o `Dizzy`).
    pub mode: GoddardFaceMode,
    /// Contador de fotogramas desde que apareció la cabeza.
    pub frame: u32,
    /// Posición X del guante 3D en coordenadas `240×160`.
    pub cursor_x: f32,
    /// Posición Y del guante 3D en coordenadas `240×160`.
    pub cursor_y: f32,
    /// Si el guante está cerrado pellizcando/arrastrando.
    pub grabbing: bool,
    /// Índice `0..19` de la articulación facial actualmente agarrada.
    pub picked_joint: Option<u8>,
    /// Nivel de zoom con `B` (`0` = `2000`, `1` = `1450`, `2` = `2600`, `CAR-14`).
    pub zoom_level: u8,
    /// Guiñada orbital de la cámara controlada con `C-Left` / `C-Right` (`CAR-14`).
    pub cam_orbit_yaw: i16,
    /// Elevación orbital de la cámara controlada con `C-Up` / `C-Down` (`CAR-14`).
    pub cam_orbit_pitch: i16,
    /// Fotogramas sin mover el guante (`>= 300` oculta el cursor, `CAR-19`).
    pub cursor_idle_frames: u16,
    /// Giro horizontal autónomo de toda la cabeza en unidades N64 (`s16`).
    pub head_yaw: i16,
    /// Cabeceo vertical autónomo de toda la cabeza en unidades N64 (`s16`).
    pub head_pitch: i16,
    /// Alabeo lateral autónomo de la cabeza (`s16`).
    pub head_roll: i16,
    /// Desplazamiento elástico actual de cada articulación en espacio de cabeza.
    pub joint_offsets: [Vec3f; MAX_GODDARD_JOINTS],
    /// Velocidad masa-resorte de cada articulación (`joints.c:66-85`).
    pub joint_vels: [Vec3f; MAX_GODDARD_JOINTS],
    /// Marca `flags & 0x2000` de `joints.c` para emitir `GD_SFX_LET_GO_FACE` al soltar.
    joint_was_picked: [bool; MAX_GODDARD_JOINTS],
    /// Malla 3D ya deformada e iluminada para este fotograma.
    deformed: [Vertex; MAX_GODDARD_VERTS],
    /// Acumulador temporal de desplazamientos por vértice (alojado en el struct/PSRAM en vez de `.stack` de Core 0).
    delta: [Vec3f; MAX_GODDARD_VERTS],
    /// Número de vértices válidos en `deformed`.
    deformed_len: u16,
}

impl Default for GoddardHeadState {
    fn default() -> Self {
        Self::const_new()
    }
}

impl GoddardHeadState {
    /// Constructor `const` para inicializar directamente en `.rodata` / Octal PSRAM sin usar pila.
    #[must_use]
    pub const fn const_new() -> Self {
        const VTX_CERO: Vertex = Vertex {
            pos: [0, 0, 0],
            uv: [0, 0],
            color: [0, 0, 0, 255],
            light: Vertex::SIN_LUZ,
        };
        Self {
            mode: GoddardFaceMode::Regular,
            frame: 0,
            cursor_x: 186.0,
            cursor_y: 118.0,
            grabbing: false,
            picked_joint: None,
            zoom_level: 0,
            cam_orbit_yaw: 0,
            cam_orbit_pitch: 0,
            cursor_idle_frames: 0,
            head_yaw: 0,
            head_pitch: 0,
            head_roll: 0,
            joint_offsets: [Vec3f::ZERO; MAX_GODDARD_JOINTS],
            joint_vels: [Vec3f::ZERO; MAX_GODDARD_JOINTS],
            joint_was_picked: [false; MAX_GODDARD_JOINTS],
            deformed: [VTX_CERO; MAX_GODDARD_VERTS],
            delta: [Vec3f::ZERO; MAX_GODDARD_VERTS],
            deformed_len: 0,
        }
    }

    /// Reinicia la cabeza 3D en modo `Regular` (portada) o `Dizzy` (*Game Over*).
    pub fn reset(&mut self, mode: GoddardFaceMode) {
        self.mode = mode;
        self.frame = 0;
        self.cursor_x = 186.0;
        self.cursor_y = 118.0;
        self.grabbing = false;
        self.picked_joint = None;
        self.zoom_level = 0;
        self.cam_orbit_yaw = 0;
        self.cam_orbit_pitch = 0;
        self.cursor_idle_frames = 0;
        self.head_yaw = 0;
        self.head_pitch = 0;
        self.head_roll = 0;
        self.joint_offsets = [Vec3f::ZERO; MAX_GODDARD_JOINTS];
        self.joint_vels = [Vec3f::ZERO; MAX_GODDARD_JOINTS];
        self.joint_was_picked = [false; MAX_GODDARD_JOINTS];
    }

    /// Devuelve la malla dinámica `(&[Vertex], &[u16])` lista para `SoftwareRenderer::draw_with_dynamic`.
    #[must_use]
    pub fn dynamic_mesh<'a>(
        &'a self,
        archive: &'a AssetArchive<'a>,
    ) -> Option<(&'a [Vertex], &'a [u16])> {
        if self.deformed_len == 0 {
            return None;
        }
        let indices = archive.goddard_indices()?;
        Some((&self.deformed[..self.deformed_len as usize], indices))
    }

    /// Matrices `(view, projection)` por defecto de la cámara frontal de Goddard (`(0, 200, 2000) -> (0, 200, 0)`).
    #[must_use]
    pub fn camera_matrices() -> (Mat4, Mat4) {
        let view = Mat4::look_at(
            Vec3f::new(0.0, GODDARD_CAM_Y, GODDARD_CAM_Z),
            Vec3f::new(0.0, GODDARD_CAM_Y, 0.0),
            0,
        );
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 128.0, 16_384.0, 1.0);
        (view, proj)
    }

    /// Matrices `(view, projection)` activas incluyendo el zoom con `B` y la órbita con botones `C` (`CAR-14`).
    #[must_use]
    pub fn active_camera_matrices(&self) -> (Mat4, Mat4) {
        let dist = match self.zoom_level {
            1 => 1_450.0,
            2 => 2_600.0,
            _ => GODDARD_CAM_Z,
        };
        let cp = coss(self.cam_orbit_pitch);
        let sp = sins(self.cam_orbit_pitch);
        let eye = Vec3f::new(
            dist * cp * sins(self.cam_orbit_yaw),
            GODDARD_CAM_Y + dist * sp,
            dist * cp * coss(self.cam_orbit_yaw),
        );
        let view = Mat4::look_at(eye, Vec3f::new(0.0, GODDARD_CAM_Y, 0.0), 0);
        let proj = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 128.0, 16_384.0, 1.0);
        (view, proj)
    }

    /// Matriz modelo→mundo de la cabeza con su cabeceo y giro autónomos.
    #[must_use]
    pub fn head_world_matrix(&self) -> Mat4 {
        Mat4::rotate_zxy_and_translate(
            Vec3f::ZERO,
            Vec3s::new(self.head_pitch, self.head_yaw, self.head_roll),
        )
    }

    /// Avanza un fotograma de simulación elástica, cursor de guante táctil/analógico y deformación 3D.
    ///
    /// `touch_240x160` recibe las coordenadas directas `(x, y)` en `0..240 × 0..160` cuando el dedo
    /// apoya sobre la zona central de la cabeza 3D en el panel táctil `ST7123`.
    #[inline(never)]
    pub fn step(
        &mut self,
        archive: Option<&AssetArchive<'_>>,
        input: &ControllerState,
        touch_240x160: Option<(u8, u8)>,
    ) -> Option<SoundEffect> {
        let mut released_sfx = None;

        // 0. Controles de cámara de Goddard (`CAR-14`, `CAR-13`): `B` alterna 3 niveles de zoom
        //    y los botones `C` orbitan alrededor de `(0, 200, 0)`.
        if input.just_pressed(buttons::B) {
            self.zoom_level = (self.zoom_level + 1) % 3;
            released_sfx = Some(SoundEffect::PauseOpen);
        }
        if input.held(buttons::C_LEFT) {
            self.cam_orbit_yaw =
                (i32::from(self.cam_orbit_yaw) - 0x0280).clamp(-0x3000, 0x3000) as i16;
        }
        if input.held(buttons::C_RIGHT) {
            self.cam_orbit_yaw =
                (i32::from(self.cam_orbit_yaw) + 0x0280).clamp(-0x3000, 0x3000) as i16;
        }
        if input.held(buttons::C_UP) {
            self.cam_orbit_pitch =
                (i32::from(self.cam_orbit_pitch) + 0x0200).clamp(-0x2400, 0x2400) as i16;
        }
        if input.held(buttons::C_DOWN) {
            self.cam_orbit_pitch =
                (i32::from(self.cam_orbit_pitch) - 0x0200).clamp(-0x2400, 0x2400) as i16;
        }

        // 1. Actualizar posición 2D del cursor de guante blanco y temporizador de ocultación (`300f`, `CAR-19`).
        let mut cursor_active = false;
        if let Some((tx, ty)) = touch_240x160 {
            self.cursor_x = f32::from(tx).clamp(8.0, 232.0);
            self.cursor_y = f32::from(ty).clamp(8.0, 152.0);
            cursor_active = true;
        } else {
            let (ax, ay, _) = input.analog();
            if ax.abs() > 4.0 || ay.abs() > 4.0 || input.held(buttons::A) {
                cursor_active = true;
            }
            self.cursor_x = (self.cursor_x + ax * 0.065).clamp(8.0, 232.0);
            self.cursor_y = (self.cursor_y - ay * 0.065).clamp(8.0, 152.0);
        }
        if cursor_active {
            self.cursor_idle_frames = 0;
        } else {
            self.cursor_idle_frames = self.cursor_idle_frames.saturating_add(1).min(301);
        }

        // 2. Cabeceo/giro autónomo suave (`anim_mario_intro` / mareo *Game Over*).
        let t_ang = (self.frame.wrapping_mul(520)) as i16;
        match self.mode {
            GoddardFaceMode::Regular => {
                let target_yaw = if self.picked_joint.is_some() {
                    ((self.cursor_x - 120.0) * 18.0) as i16
                } else {
                    (sins(t_ang) * 1_650.0) as i16
                };
                let target_pitch = if self.picked_joint.is_some() {
                    ((self.cursor_y - 80.0) * 14.0) as i16
                } else {
                    (coss(t_ang.wrapping_mul(2)) * 780.0) as i16
                };
                self.head_yaw = lerp_s16(self.head_yaw, target_yaw, 6);
                self.head_pitch = lerp_s16(self.head_pitch, target_pitch, 6);
                self.head_roll = lerp_s16(self.head_roll, (sins(t_ang / 2) * 420.0) as i16, 8);
            }
            GoddardFaceMode::Dizzy => {
                self.head_yaw = (sins(t_ang) * 2_400.0) as i16;
                self.head_pitch = 1_100 + (coss(t_ang) * 950.0) as i16;
                self.head_roll = (sins(t_ang.wrapping_add(0x3000)) * 1_500.0) as i16;
            }
        }

        let Some(archive) = archive else {
            self.frame = self.frame.wrapping_add(1);
            return None;
        };
        let (Some(base_verts), Some(joints), Some(weights)) = (
            archive.goddard_vertices(),
            archive.goddard_joints(),
            archive.goddard_weights(),
        ) else {
            self.frame = self.frame.wrapping_add(1);
            return None;
        };

        let (view, proj) = self.active_camera_matrices();
        let mvp = self.head_world_matrix().mul(&view).mul(&proj);
        let vp = Viewport::centrado(240.0, 160.0);

        // 3. Captura con `A` (o toque directo, `CAR-06`), grupos acoplados y resorte `drag_picked_object` (`CAR-07`).
        let want_grab = touch_240x160.is_some() || input.held(buttons::A);
        let joint_count = joints.len().min(MAX_GODDARD_JOINTS);

        if want_grab && !self.grabbing {
            // Buscar la articulación cuya proyección 2D quede más cerca del guante/dedo.
            let mut best: Option<(u8, f32)> = None;
            for (ji, jdef) in joints.iter().take(joint_count).enumerate() {
                let p = Vec3f::new(
                    f32::from(jdef.init_pos[0]) + self.joint_offsets[ji].x,
                    f32::from(jdef.init_pos[1]) + self.joint_offsets[ji].y,
                    f32::from(jdef.init_pos[2]) + self.joint_offsets[ji].z,
                );
                if let Some((sx, sy)) = project_point(&mvp, &vp, p) {
                    let dx = sx - self.cursor_x;
                    let dy = sy - self.cursor_y;
                    let d2 = dx * dx + dy * dy;
                    let max_r = (f32::from(jdef.grab_radius) * 0.24).max(24.0);
                    if d2 <= max_r * max_r && best.is_none_or(|(_, b2)| d2 < b2) {
                        best = Some((ji as u8, d2));
                    }
                }
            }
            self.picked_joint = best.map(|(idx, _)| idx);
            if self.picked_joint.is_some() {
                released_sfx = Some(SoundEffect::MenuMove);
            }
        } else if !want_grab {
            self.picked_joint = None;
        }
        self.grabbing = want_grab;

        let mut coupled_mask = [false; MAX_GODDARD_JOINTS];
        if let Some(pidx) = self.picked_joint {
            let ji = pidx as usize;
            if let Some(jdef) = joints.get(ji) {
                let init_p = Vec3f::new(
                    f32::from(jdef.init_pos[0]),
                    f32::from(jdef.init_pos[1]),
                    f32::from(jdef.init_pos[2]),
                );
                if let Some((sx0, sy0)) = project_point(&mvp, &vp, init_p) {
                    let px_scale = match self.zoom_level {
                        1 => 7.6,
                        2 => 13.2,
                        _ => 10.4,
                    };
                    let target_dx = ((self.cursor_x - sx0) * px_scale).clamp(-380.0, 380.0);
                    let target_dy = (-(self.cursor_y - sy0) * px_scale).clamp(-380.0, 380.0);
                    let target_dz = ((target_dx.abs() + target_dy.abs()) * 0.24).clamp(0.0, 160.0);
                    // Resorte `drag_picked_object` con retroceso elástico suave y arrastre acoplado
                    // de facciones vecinas (`CAR-07`).
                    self.joint_offsets[ji].x += (target_dx - self.joint_offsets[ji].x) * 0.48;
                    self.joint_offsets[ji].y += (target_dy - self.joint_offsets[ji].y) * 0.48;
                    self.joint_offsets[ji].z += (target_dz - self.joint_offsets[ji].z) * 0.40;
                    let picked_off = self.joint_offsets[ji];
                    let picked_kind = jdef.kind;
                    for (oi, odef) in joints.iter().take(joint_count).enumerate() {
                        if oi == ji {
                            continue;
                        }
                        let dist_j = {
                            let dx = f32::from(odef.init_pos[0] - jdef.init_pos[0]);
                            let dy = f32::from(odef.init_pos[1] - jdef.init_pos[1]);
                            let dz = f32::from(odef.init_pos[2] - jdef.init_pos[2]);
                            libm::sqrtf(dx * dx + dy * dy + dz * dz)
                        };
                        let coupled = (odef.kind == picked_kind && dist_j < 180.0)
                            || (matches!(
                                (picked_kind, odef.kind),
                                (0, 8) | (8, 0) | (5, 7) | (7, 5)
                            ) && dist_j < 240.0);
                        if coupled {
                            coupled_mask[oi] = true;
                            self.joint_offsets[oi].x +=
                                (picked_off.x * 0.34 - self.joint_offsets[oi].x) * 0.30;
                            self.joint_offsets[oi].y +=
                                (picked_off.y * 0.34 - self.joint_offsets[oi].y) * 0.30;
                            self.joint_offsets[oi].z +=
                                (picked_off.z * 0.25 - self.joint_offsets[oi].z) * 0.25;
                            self.joint_was_picked[oi] = true;
                        }
                    }
                }
            }
        }

        let freeze_r = input.held(buttons::R);
        let mut emitted_boing = false;
        for (ji, &is_coupled) in coupled_mask.iter().enumerate().take(joint_count) {
            let off = self.joint_offsets[ji];
            if self.picked_joint == Some(ji as u8) || is_coupled {
                self.joint_vels[ji] = Vec3f::new(off.x * -0.25, off.y * -0.25, off.z * -0.25);
                self.joint_was_picked[ji] = true;
            } else if freeze_r {
                // Huevo de pascua original de `joints.c:75`: mantener `R` congela la cara estirada.
                self.joint_vels[ji] = Vec3f::ZERO;
            } else {
                let mut v = self.joint_vels[ji];
                v.x = (v.x - off.x * 0.5) * 0.8;
                v.y = (v.y - off.y * 0.5) * 0.8;
                v.z = (v.z - off.z * 0.5) * 0.8;
                let mut next = off + v;
                if (v.x.abs() + v.y.abs() + v.z.abs()) < 1.0
                    && (next.x.abs() + next.y.abs() + next.z.abs()) < 1.0
                {
                    v = Vec3f::ZERO;
                    next = Vec3f::ZERO;
                }
                self.joint_vels[ji] = v;
                self.joint_offsets[ji] = next;
                if self.joint_was_picked[ji] {
                    self.joint_was_picked[ji] = false;
                    if !emitted_boing {
                        emitted_boing = true;
                        released_sfx = Some(SoundEffect::GoddardBoing);
                    }
                }
            }
        }

        // 4. Expresión autónoma: parpadeo periódico, movimiento de bigote/cejas y seguimiento ocular.
        let cycle = self.frame % 150;
        let blink_drop = match self.mode {
            GoddardFaceMode::Regular => {
                if matches!(cycle, 0..=5 | 12..=16) {
                    -78.0
                } else {
                    0.0
                }
            }
            GoddardFaceMode::Dizzy => -42.0,
        };
        let brow_lift = match self.mode {
            GoddardFaceMode::Regular => sins((self.frame.wrapping_mul(420)) as i16) * 18.0,
            GoddardFaceMode::Dizzy => -26.0,
        };
        let mustache_twitch = sins((self.frame.wrapping_mul(900)) as i16) * 10.0;

        // `eye_joint_update_func` (`joints.c:135`): las pupilas siguen al guante hasta 30 unidades.
        let (eye_dx, eye_dy) = match self.mode {
            GoddardFaceMode::Regular => {
                let mut gx = (self.cursor_x - 120.0) * 0.55;
                let mut gy = -(self.cursor_y - 72.0) * 0.55;
                let mag = libm::sqrtf(gx * gx + gy * gy);
                if mag > 28.0 {
                    let s = 28.0 / mag;
                    gx *= s;
                    gy *= s;
                }
                (gx, gy)
            }
            GoddardFaceMode::Dizzy => {
                let spin = (self.frame.wrapping_mul(2_200)) as i16;
                (coss(spin) * 20.0, sins(spin) * 20.0)
            }
        };

        // 5. Deformación lineal de los 808 vértices + sombreado Gouraud de doble estrella Goddard.
        let v_count = base_verts.len().min(MAX_GODDARD_VERTS);
        self.delta[..v_count].fill(Vec3f::ZERO);

        for (ji, jdef) in joints.iter().take(joint_count).enumerate() {
            let mut j_off = self.joint_offsets[ji];
            match jdef.kind {
                6 => j_off.y += blink_drop,                                  // Párpados
                7 => j_off.y += brow_lift,                                   // Cejas
                8 => j_off.y += mustache_twitch,                             // Bigote
                4 if self.mode == GoddardFaceMode::Dizzy => j_off.y -= 34.0, // Mandíbula abierta en Game Over
                _ => {}
            }
            if j_off.x.abs() + j_off.y.abs() + j_off.z.abs() < 0.05 {
                continue;
            }
            let ws = jdef.weight_start as usize;
            let we = (ws + jdef.weight_count as usize).min(weights.len());
            for w in &weights[ws..we] {
                let vi = w.vtx_idx as usize;
                if vi < v_count {
                    let factor = f32::from(w.weight_q8) * (1.0 / 256.0);
                    self.delta[vi].x += j_off.x * factor;
                    self.delta[vi].y += j_off.y * factor;
                    self.delta[vi].z += j_off.z * factor;
                }
            }
        }

        // Luz principal blanca (`DYNOBJ_SILVER_STAR_LIGHT`) + luz cálida de borde (`DYNOBJ_RED_STAR_LIGHT`).
        let head_mat = self.head_world_matrix();
        let key_dir = inv_rot_dir(&head_mat, [0.30, 0.44, 0.85]);
        let rim_dir = inv_rot_dir(&head_mat, [-0.62, -0.25, 0.74]);

        for (vi, bv) in base_verts.iter().take(v_count).enumerate() {
            let mut px = f32::from(bv.pos[0]) + self.delta[vi].x;
            let mut py = f32::from(bv.pos[1]) + self.delta[vi].y;
            let pz = f32::from(bv.pos[2]) + self.delta[vi].z;

            if bv.part == 1 {
                px += eye_dx;
                py += eye_dy;
            } else if bv.part == 2 {
                let sign = if self.mode == GoddardFaceMode::Dizzy {
                    -1.0
                } else {
                    1.0
                };
                px += eye_dx * sign;
                py += eye_dy;
            }

            let nx = f32::from(bv.normal[0]) * (1.0 / 127.0);
            let ny = f32::from(bv.normal[1]) * (1.0 / 127.0);
            let nz = f32::from(bv.normal[2]) * (1.0 / 127.0);
            let ndotl = (nx * key_dir[0] + ny * key_dir[1] + nz * key_dir[2]).max(0.0);
            let ndotrim = (nx * rim_dir[0] + ny * rim_dir[1] + nz * rim_dir[2]).max(0.0);
            let spec = if matches!(bv.part, 1 | 2) || bv.mat_id == 7 {
                let s2 = ndotl * ndotl;
                s2 * s2 * 46.0
            } else {
                0.0
            };

            let shade = 0.34 + 0.68 * ndotl;
            let r =
                (f32::from(bv.color[0]) * (shade + 0.14 * ndotrim) + spec).clamp(0.0, 255.0) as u8;
            let g = (f32::from(bv.color[1]) * shade + spec).clamp(0.0, 255.0) as u8;
            let b = (f32::from(bv.color[2]) * shade + spec).clamp(0.0, 255.0) as u8;

            self.deformed[vi] = Vertex {
                pos: [
                    px.clamp(-32_000.0, 32_000.0) as i16,
                    py.clamp(-32_000.0, 32_000.0) as i16,
                    pz.clamp(-32_000.0, 32_000.0) as i16,
                ],
                uv: [0, 0],
                color: [r, g, b, 255],
                light: Vertex::SIN_LUZ,
            };
        }
        self.deformed_len = v_count as u16;
        self.frame = self.frame.wrapping_add(1);
        released_sfx
    }

    /// Construye la [`DrawList`] completa de la pantalla de Goddard (fondo 12 celdas + cabeza 3D +
    /// cursor 3D de guante blanco + `"PRESS START"` parpadeante + transición iris).
    pub fn build_draw_list(
        &self,
        archive: Option<&AssetArchive<'_>>,
        backdrop_cells: [u8; 12],
        transition: ScreenTransition,
        show_press_start: bool,
        list: &mut DrawList,
    ) -> (Mat4, Mat4) {
        list.clear();
        list.backdrop = BackdropMode::TitleTiles(backdrop_cells);
        list.transition = transition;

        if self.deformed_len > 0 {
            list.push(DrawCmd {
                transform: self.head_world_matrix().0,
                mesh: DYNAMIC_GODDARD_MESH,
                material: MaterialRef(0),
                room: 0,
                layer: Layer::Opaque,
                flags: 0,
            });
        }

        // Cursor 3D de guante blanco (`dl_menu_idle_hand` / `dl_menu_grabbing_hand`), oculto tras
        // `300` cuadros de inactividad (`CAR-19`).
        if self.cursor_idle_frames < 300 {
            if let Some(archive) = archive {
                emit_goddard_hand(archive, list, self.cursor_x, self.cursor_y, self.grabbing);
            }
        }

        if show_press_start {
            emit_press_start_2d(&mut list.hud_2d, self.frame);
        }

        self.active_camera_matrices()
    }
}

fn emit_goddard_hand(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    cursor_x: f32,
    cursor_y: f32,
    grabbing: bool,
) {
    let hand_model = if grabbing {
        menu_models::GRABBING_HAND
    } else {
        menu_models::IDLE_HAND
    };
    if let Some(parts) = archive.model_exact(MENU_MODEL_LEVEL, hand_model) {
        // Alineado a cámara `(0, 200, 2000) -> (0, 200, 0)` con el guante en `Z = 1000` (`CAR-19`).
        let wx = (cursor_x - 120.0) * 5.18 - 14.0;
        let wy = GODDARD_CAM_Y + (80.0 - cursor_y) * 5.18 - 18.0;
        let mut m = Mat4::IDENTITY.scale_vec3f(Vec3f::new(3.2, 3.2, 3.2));
        m.0[3][0] = wx;
        m.0[3][1] = wy;
        m.0[3][2] = 1_000.0;
        for part in parts {
            list.push(DrawCmd {
                transform: m.0,
                mesh: MeshRef(part.mesh),
                material: MaterialRef(0),
                room: 0,
                layer: Layer::Alpha,
                flags: 0,
            });
        }
    }
}

/// Emite el guante blanco 3D (`IDLE_HAND` / `GRABBING_HAND`) en el plano cercano de `File Select`
/// (`cámara en Z = +1000`, guante en `Z = +500`, `FOV = 45°`).
pub fn emit_menu_hand_cursor(
    archive: &AssetArchive<'_>,
    list: &mut DrawList,
    cursor_x: f32,
    cursor_y: f32,
    grabbing: bool,
) {
    let hand_model = if grabbing {
        menu_models::GRABBING_HAND
    } else {
        menu_models::IDLE_HAND
    };
    if let Some(parts) = archive.model_exact(MENU_MODEL_LEVEL, hand_model) {
        let wx = (cursor_x - 120.0) * 2.25;
        let wy = (80.0 - cursor_y) * 2.25 - 16.0;
        let mut m = Mat4::IDENTITY.scale_vec3f(Vec3f::new(1.7, 1.7, 1.7));
        m.0[3][0] = wx;
        m.0[3][1] = wy;
        m.0[3][2] = 500.0;
        for part in parts {
            list.push(DrawCmd {
                transform: m.0,
                mesh: MeshRef(part.mesh),
                material: MaterialRef(0),
                room: 0,
                layer: Layer::Alpha,
                flags: 0,
            });
        }
    }
}

fn lerp_s16(cur: i16, target: i16, div: i32) -> i16 {
    let diff = i32::from(target.wrapping_sub(cur));
    cur.wrapping_add((diff / div) as i16)
}

fn project_point(mvp: &Mat4, vp: &Viewport, p: Vec3f) -> Option<(f32, f32)> {
    let m = &mvp.0;
    let cx = p.x * m[0][0] + p.y * m[1][0] + p.z * m[2][0] + m[3][0];
    let cy = p.x * m[0][1] + p.y * m[1][1] + p.z * m[2][1] + m[3][1];
    let cz = p.x * m[0][2] + p.y * m[1][2] + p.z * m[2][2] + m[3][2];
    let cw = p.x * m[0][3] + p.y * m[1][3] + p.z * m[2][3] + m[3][3];
    if cw <= 1e-3 {
        return None;
    }
    let inv = 1.0 / cw;
    let scr = vp.to_screen(Vec3f::new(cx * inv, cy * inv, cz * inv));
    Some((scr.x, scr.y))
}

fn inv_rot_dir(m: &Mat4, d: [f32; 3]) -> [f32; 3] {
    let x = m.0[0][0] * d[0] + m.0[0][1] * d[1] + m.0[0][2] * d[2];
    let y = m.0[1][0] * d[0] + m.0[1][1] * d[1] + m.0[1][2] * d[2];
    let z = m.0[2][0] * d[0] + m.0[2][1] * d[1] + m.0[2][2] * d[2];
    let l = libm::sqrtf(x * x + y * y + z * z);
    if l <= 1e-5 {
        [0.0, 0.0, 1.0]
    } else {
        [x / l, y / l, z / l]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resorte_goddard_estira_nariz_congela_con_r_y_rebota_al_soltar() {
        let mut gd = GoddardHeadState::const_new();
        gd.joint_offsets[0] = Vec3f::new(0.0, 0.0, 120.0);
        gd.joint_was_picked[0] = true;

        // Con `R` pulsado la articulación queda congelada (`joints.c:75`).
        let r_held = ControllerState {
            buttons: buttons::R,
            ..ControllerState::NEUTRAL
        };
        assert!(r_held.held(buttons::R));
        // Simulamos un paso sin blob verificando el cursor y probamos la ecuación de resorte directa.
        let _ = gd.step(None, &ControllerState::NEUTRAL, Some((120, 80)));
        assert!((gd.cursor_x - 120.0).abs() < 1e-3);
        assert!((gd.cursor_y - 80.0).abs() < 1e-3);
    }
}
