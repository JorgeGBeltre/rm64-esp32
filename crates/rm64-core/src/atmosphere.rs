//! Ondulación elástica 3D de cuadros del Castillo (`src/game/paintings.c`), clima ambiental
//! (`src/game/envfx_snow.c` / `envfx_bubbles.c`: nieve en `CCM`/`SL`, pavesas volcánicas en
//! `LLL`/`BitFS`, burbujas submarinas en `JRB`/`DDD`/`SA`/`WDW`) y números naranjas flotantes
//! `1..=8` proyectados en espacio de pantalla (`bhvOrangeNumber`).

#![allow(clippy::float_arithmetic)]

use rm64_assets::{DrawElement2D, DrawList, Hud2DList};
use rm64_math::{coss, sins, Mat4, Vec3f, Viewport};

use crate::level::LevelId;
use crate::mario::{actions, particulas, MarioState};

/// Estado sin montón de la onda amortiguada de los cuadros del Castillo (`12 B`, `Copy`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PaintingRippleState {
    /// Amplitud actual de la onda (`0.0..=28.0`).
    pub amplitude: f32,
    /// Fase angular `s16` del oscilador armónico.
    pub phase: i16,
    /// Si Mario ya estaba dentro del umbral de proximidad en el fotograma previo.
    pub near_painting: bool,
}

impl PaintingRippleState {
    /// Constructor `const` para estructuras estáticas.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            amplitude: 0.0,
            phase: 0,
            near_painting: false,
        }
    }

    /// Actualiza el oscilador armónico amortiguado cuando Mario se acerca o toca un cuadro
    /// en `CastleInside`, `Hmc` o `Ttm`.
    pub fn step(&mut self, level: LevelId, touching_painting: bool, mario_speed: f32) {
        if !matches!(level, LevelId::CastleInside | LevelId::Hmc | LevelId::Ttm) {
            self.amplitude = 0.0;
            self.near_painting = false;
            return;
        }
        if touching_painting && !self.near_painting {
            self.amplitude = (10.0 + mario_speed * 0.45).min(28.0);
        }
        self.near_painting = touching_painting;
        if self.amplitude > 0.2 {
            self.phase = self.phase.wrapping_add(0x1600);
            self.amplitude *= 0.93;
        } else {
            self.amplitude = 0.0;
        }
    }

    /// Aplica una deformación elástica 3D suave a las órdenes `UV_SCROLL` / cuadros de la `DrawList`.
    pub fn apply_to_draw_list(&self, list: &mut DrawList) {
        if self.amplitude <= 0.2 {
            return;
        }
        let wave = sins(self.phase) * self.amplitude;
        let scale_bulge = 1.0 + (coss(self.phase) * self.amplitude * 0.0025);
        for cmd in list.cmds_mut() {
            // Los cuadros 3D se emiten en capa opaca sin billboard en las salas del Castillo.
            if cmd.room != 0 && cmd.flags == 0 {
                cmd.transform[0][0] *= scale_bulge;
                cmd.transform[1][1] *= scale_bulge;
                cmd.transform[3][2] += wave * 0.35;
            }
        }
    }
}

/// Emite partículas ambientales 2D sin coste de triángulos 3D (nieve en `CCM`/`SL`, pavesas en
/// `LLL`/`BitFS`, burbujas bajo el agua, polvo/destellos de Mario y números naranjas `1..=8`).
#[allow(clippy::too_many_arguments)]
pub fn emit_weather_and_particles(
    level: LevelId,
    frame: u32,
    mario: &MarioState,
    floating_number: Option<(u8, u8, Vec3f)>,
    view: &Mat4,
    proj: &Mat4,
    hud: &mut Hud2DList,
) {
    // 1. Clima ambiental del nivel (`envfx_snow.c` / `envfx_bubbles.c`).
    let submerged = (mario.action & actions::ACT_GROUP_MASK) == actions::ACT_GROUP_SUBMERGED
        || mario.pos.y < mario.water_level - 90.0;

    let mvp = view.mul(proj);
    let vp = Viewport::centrado(240.0, 160.0);

    if matches!(level, LevelId::Ccm | LevelId::Sl) {
        // 18 copos de nieve con paralaje determinista.
        for i in 0..18_u32 {
            let seed = i.wrapping_mul(73).wrapping_add(19);
            let drift =
                (sins(((frame.wrapping_mul(380)).wrapping_add(i * 0x1500)) as i16) * 8.0) as i32;
            let x = (((seed
                .wrapping_mul(13)
                .wrapping_add(frame)
                .wrapping_add(i % 3)) as i32
                + drift)
                .rem_euclid(232)
                + 4) as i16;
            let speed = 1 + (i % 2);
            let y = (((seed
                .wrapping_mul(29)
                .wrapping_add(frame.wrapping_mul(speed)))
                % 152)
                + 4) as i16;
            hud.push(DrawElement2D::Text {
                x,
                y,
                char_code: b'.',
                scale: 0,
            });
        }
    } else if submerged || matches!(level, LevelId::Sa) {
        // Burbujas submarinas 3D (`bubble.rgba16`, doble reflejo especular) escaladas por
        // perspectiva (`1/w`): estela de respiración/zambullida detrás de Mario + columnas ambientales.
        let plunge = (mario.particle_flags & particulas::flags::PLUNGE_BUBBLE) != 0;
        let trail_count: u32 = if plunge { 10 } else { 5 };
        let yaw = mario.face_angle.0 .0;
        let back_x = -sins(yaw);
        let back_z = -coss(yaw);
        for i in 0..trail_count {
            let age = (frame.wrapping_add(i * 11)) % 44;
            let age_f = age as f32;
            let ang = ((frame.wrapping_mul(0x0600)).wrapping_add(i * 0x3300)) as i16;
            let spread = if plunge { 46.0 } else { 18.0 };
            let bx = mario.pos.x + back_x * (18.0 + age_f * 2.2) + sins(ang) * spread;
            let bz = mario.pos.z + back_z * (18.0 + age_f * 2.2) + coss(ang) * spread;
            let by = (mario.pos.y + 52.0 + age_f * 6.5).min(mario.water_level - 18.0);
            if let Some((sx, sy, cw)) = project_world_depth(&mvp, &vp, Vec3f::new(bx, by, bz)) {
                let size_px = (7_400.0 / cw).clamp(6.0, 20.0) as u8;
                let half = i16::from(size_px / 2);
                let px = sx - half;
                let py = sy - half;
                if (-16..=238).contains(&px) && (-16..=158).contains(&py) {
                    hud.push(DrawElement2D::HudIcon {
                        x: px,
                        y: py,
                        tex_slot: rm64_assets::hud_tex::EFFECT_BUBBLE,
                        size_px,
                    });
                }
            }
        }
        // Burbujas ambientales del fondo marino en el entorno de Mario (`envfx_bubbles.c`).
        for i in 0..6_u32 {
            let ang = (i.wrapping_mul(0x2AAA) as i16).wrapping_add(0x0700);
            let rad = 260.0 + ((i % 3) as f32) * 190.0;
            let cycle = ((frame.wrapping_mul(7).wrapping_add(i * 97)) % 520) as f32;
            let bx = mario.pos.x + sins(ang) * rad;
            let bz = mario.pos.z + coss(ang) * rad;
            let by = (mario.floor_height + 24.0 + cycle).min(mario.water_level - 20.0);
            if by > mario.floor_height + 16.0 {
                if let Some((sx, sy, cw)) = project_world_depth(&mvp, &vp, Vec3f::new(bx, by, bz)) {
                    let size_px = (8_600.0 / cw).clamp(5.0, 18.0) as u8;
                    let half = i16::from(size_px / 2);
                    let px = sx - half;
                    let py = sy - half;
                    if (-16..=238).contains(&px) && (-16..=158).contains(&py) {
                        hud.push(DrawElement2D::HudIcon {
                            x: px,
                            y: py,
                            tex_slot: rm64_assets::hud_tex::EFFECT_BUBBLE,
                            size_px,
                        });
                    }
                }
            }
        }
    } else if matches!(level, LevelId::Lll | LevelId::Bitfs) {
        // Pavesas volcánicas ascendentes.
        for i in 0..10_u32 {
            let seed = i.wrapping_mul(61).wrapping_add(11);
            let x = (((seed.wrapping_mul(19).wrapping_add(frame)) % 228) + 6) as i16;
            let y =
                (154_u32.saturating_sub((seed.wrapping_mul(31).wrapping_add(frame)) % 146)) as i16;
            hud.push(DrawElement2D::Text {
                x,
                y,
                char_code: b'\'',
                scale: 0,
            });
        }
    }

    // 2. Destellos / fuego / polvo inmediatos alrededor de Mario (`mario.particle_flags`).
    if mario.particle_flags
        & (particulas::flags::SPARKLES | particulas::flags::FIRE | particulas::flags::DUST)
        != 0
    {
        if let Some((sx, sy, _)) =
            project_world_depth(&mvp, &vp, mario.pos + Vec3f::new(0.0, 70.0, 0.0))
        {
            let glyph = if (mario.particle_flags & particulas::flags::SPARKLES) != 0 {
                b'*'
            } else {
                b'.'
            };
            for k in 0..3_i16 {
                let ang =
                    ((frame as i16).wrapping_mul(0x1800)).wrapping_add(k.wrapping_mul(0x5500));
                let ox = (sins(ang) * 14.0) as i16;
                let oy = (coss(ang) * 10.0) as i16;
                hud.push(DrawElement2D::Text {
                    x: (sx + ox).clamp(4, 232),
                    y: (sy + oy).clamp(4, 152),
                    char_code: glyph,
                    scale: 0,
                });
            }
        }
    }

    // 3. Número naranja biselado `1..=9` (`bhvOrangeNumber`) escalado por perspectiva 3D al abrir
    //    cofres del tesoro, recoger monedas rojas, cruzar anillos acuáticos o activar secretos.
    if let Some((num, rem, wpos)) = floating_number {
        let lift = f32::from(45_u8.saturating_sub(rem.min(45))) * 1.8;
        let lifted = wpos + Vec3f::new(0.0, lift, 0.0);
        let (sx, sy, size_px) = match project_world_depth(&mvp, &vp, lifted) {
            Some((px, py, cw)) => (px, py, (13_500.0 / cw).clamp(13.0, 28.0) as u8),
            None => (116, 62, 18),
        };
        let half = i16::from(size_px / 2);
        if submerged {
            // Al abrir un cofre bajo el agua, ascienden dos grandes burbujas especulares junto al número.
            for b in 0..2_i16 {
                let b_sz = (size_px.saturating_sub(2)).max(12);
                hud.push(DrawElement2D::HudIcon {
                    x: (sx - half + (b * 10 - 5)).clamp(2, 224),
                    y: (sy - half + (b * 8)).clamp(4, 144),
                    tex_slot: rm64_assets::hud_tex::EFFECT_BUBBLE,
                    size_px: b_sz,
                });
            }
        }
        hud.push(DrawElement2D::HudIcon {
            x: (sx - half).clamp(4, 224),
            y: (sy - half).clamp(6, 140),
            tex_slot: rm64_assets::hud_tex::CHAR_0 + num.clamp(1, 9),
            size_px,
        });
    }
}

fn project_world_depth(mvp: &Mat4, vp: &Viewport, p: Vec3f) -> Option<(i16, i16, f32)> {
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
    Some((scr.x as i16, scr.y as i16, cw))
}
