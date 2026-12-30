//! Post-procesado por tile `80×40` de transiciones de pantalla de *Super Mario 64*
//! (`src/game/screen_transition.c`: fundido RGB, iris circular, estrella de 5 puntas, silueta de
//! Mario y emblema dentado de Bowser) con **0 bytes** de framebuffer extra en SRAM.

use rm64_assets::ScreenTransition;
use rm64_math::{coss, sins};

use crate::geometry::{TILE_HEIGHT, TILE_WIDTH};
use crate::tile::TileBuffer;

/// Aplica `transition` directamente sobre `tile` (`tx..tx+80`, `ty..ty+40`).
///
/// Con [`ScreenTransition::None`] retorna de inmediato sin tocar un solo píxel.
pub fn apply_tile_transition(
    tile: &mut TileBuffer,
    tx: usize,
    ty: usize,
    transition: ScreenTransition,
) {
    match transition {
        ScreenTransition::None => {}
        ScreenTransition::FadeColor { rgb565, alpha } => {
            if alpha == 0 {
                return;
            }
            if alpha == 255 {
                tile.clear_color(rgb565);
                return;
            }
            for px in &mut tile.color {
                *px = blend_rgb565(rgb565, *px, alpha);
            }
        }
        ScreenTransition::CircleIris {
            rgb565,
            radius_px,
            cx,
            cy,
        } => {
            if radius_px == 0 {
                tile.clear_color(rgb565);
                return;
            }
            let r2 = i32::from(radius_px) * i32::from(radius_px);
            let cxi = i32::from(cx);
            let cyi = i32::from(cy);
            if tile_all_inside_circle(tx, ty, cxi, cyi, r2) {
                return;
            }
            for fy in 0..TILE_HEIGHT {
                let dy = (ty + fy) as i32 - cyi;
                let dy2 = dy * dy;
                let row = &mut tile.color[fy * TILE_WIDTH..(fy + 1) * TILE_WIDTH];
                for (fx, px) in row.iter_mut().enumerate() {
                    let dx = (tx + fx) as i32 - cxi;
                    if dx * dx + dy2 > r2 {
                        *px = rgb565;
                    }
                }
            }
        }
        ScreenTransition::StarIris {
            rgb565,
            radius_px,
            angle_s16,
            cx,
            cy,
        } => {
            if radius_px == 0 {
                tile.clear_color(rgb565);
                return;
            }
            let r_outer = f32::from(radius_px);
            let r_inner = r_outer * 0.42;
            let cxi = i32::from(cx);
            let cyi = i32::from(cy);
            let inner2 = (r_inner as i32) * (r_inner as i32);
            if tile_all_inside_circle(tx, ty, cxi, cyi, inner2) {
                return;
            }
            let outer2 = (i32::from(radius_px) + 1) * (i32::from(radius_px) + 1);

            // Polígono estrella de 10 vértices (5 puntas exteriores y 5 valles interiores).
            let mut pts = [(0_i32, 0_i32); 10];
            for (k, pt) in pts.iter_mut().enumerate() {
                let step_ang = ((k as i32 * 65_536) / 10) as i16;
                let ang = angle_s16.wrapping_add(step_ang);
                let r = if k % 2 == 0 { r_outer } else { r_inner };
                *pt = ((coss(ang) * r) as i32, -(sins(ang) * r) as i32);
            }

            for fy in 0..TILE_HEIGHT {
                let dy = (ty + fy) as i32 - cyi;
                let dy2 = dy * dy;
                let row = &mut tile.color[fy * TILE_WIDTH..(fy + 1) * TILE_WIDTH];
                for (fx, px) in row.iter_mut().enumerate() {
                    let dx = (tx + fx) as i32 - cxi;
                    let d2 = dx * dx + dy2;
                    if d2 <= inner2 {
                        continue;
                    }
                    if d2 > outer2 || !point_in_star_10(&pts, dx, dy) {
                        *px = rgb565;
                    }
                }
            }
        }
        ScreenTransition::MarioIris {
            rgb565,
            radius_px,
            cx,
            cy,
        } => {
            if radius_px == 0 {
                tile.clear_color(rgb565);
                return;
            }
            let r = i32::from(radius_px);
            let cxi = i32::from(cx);
            let cyi = i32::from(cy);
            let head_r2 = (r * 78 / 100) * (r * 78 / 100);
            if tile_all_inside_circle(tx, ty, cxi, cyi, head_r2 / 2) {
                return;
            }
            let cap_y = -r * 32 / 100;
            let cap_rx = (r * 92 / 100).max(1);
            let cap_ry = (r * 48 / 100).max(1);
            let ear_x = r * 74 / 100;
            let ear_y = r * 8 / 100;
            let ear_r2 = (r * 26 / 100).max(1).pow(2);

            for fy in 0..TILE_HEIGHT {
                let dy = (ty + fy) as i32 - cyi;
                let row = &mut tile.color[fy * TILE_WIDTH..(fy + 1) * TILE_WIDTH];
                for (fx, px) in row.iter_mut().enumerate() {
                    let dx = (tx + fx) as i32 - cxi;
                    let in_head = dx * dx + dy * dy <= head_r2;
                    let dcy = dy - cap_y;
                    let in_cap = (dx * dx) * (cap_ry * cap_ry) + (dcy * dcy) * (cap_rx * cap_rx)
                        <= (cap_rx * cap_rx) * (cap_ry * cap_ry);
                    let dex = dx.abs() - ear_x;
                    let dey = dy - ear_y;
                    let in_ears = dex * dex + dey * dey <= ear_r2;
                    if !(in_head || in_cap || in_ears) {
                        *px = rgb565;
                    }
                }
            }
        }
        ScreenTransition::BowserIris {
            rgb565,
            radius_px,
            angle_s16,
            cx,
            cy,
        } => {
            if radius_px == 0 {
                tile.clear_color(rgb565);
                return;
            }
            let r_outer = f32::from(radius_px);
            let r_inner = r_outer * 0.62;
            let cxi = i32::from(cx);
            let cyi = i32::from(cy);
            let inner2 = (r_inner as i32) * (r_inner as i32);
            if tile_all_inside_circle(tx, ty, cxi, cyi, inner2) {
                return;
            }
            // Emblema de 8 cuernos de Bowser (16 vértices).
            let mut pts = [(0_i32, 0_i32); 16];
            for (k, pt) in pts.iter_mut().enumerate() {
                let step_ang = ((k as i32 * 65_536) / 16) as i16;
                let ang = angle_s16.wrapping_add(step_ang);
                let r = if k % 2 == 0 { r_outer } else { r_inner };
                *pt = ((coss(ang) * r) as i32, -(sins(ang) * r) as i32);
            }
            for fy in 0..TILE_HEIGHT {
                let dy = (ty + fy) as i32 - cyi;
                let dy2 = dy * dy;
                let row = &mut tile.color[fy * TILE_WIDTH..(fy + 1) * TILE_WIDTH];
                for (fx, px) in row.iter_mut().enumerate() {
                    let dx = (tx + fx) as i32 - cxi;
                    if dx * dx + dy2 <= inner2 {
                        continue;
                    }
                    if !point_in_polygon(&pts, dx, dy) {
                        *px = rgb565;
                    }
                }
            }
        }
    }
}

#[inline]
fn tile_all_inside_circle(tx: usize, ty: usize, cx: i32, cy: i32, r2: i32) -> bool {
    let x0 = tx as i32 - cx;
    let x1 = (tx + TILE_WIDTH - 1) as i32 - cx;
    let y0 = ty as i32 - cy;
    let y1 = (ty + TILE_HEIGHT - 1) as i32 - cy;
    let mx = x0.abs().max(x1.abs());
    let my = y0.abs().max(y1.abs());
    mx * mx + my * my <= r2
}

#[inline]
fn point_in_star_10(pts: &[(i32, i32); 10], px: i32, py: i32) -> bool {
    point_in_polygon(pts, px, py)
}

#[inline]
fn point_in_polygon(pts: &[(i32, i32)], px: i32, py: i32) -> bool {
    let mut inside = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        let crosses = (yi > py) != (yj > py);
        if crosses {
            let num = (xj - xi) * (py - yi);
            let den = yj - yi;
            let hit = if den > 0 {
                px * den < xi * den + num
            } else {
                px * den > xi * den + num
            };
            if hit {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

#[inline]
fn blend_rgb565(fg: u16, bg: u16, alpha: u8) -> u16 {
    let a = u32::from(alpha);
    let inv = 255 - a;
    let r =
        (((u32::from((fg >> 11) & 0x1F) * a) + (u32::from((bg >> 11) & 0x1F) * inv)) / 255) as u16;
    let g =
        (((u32::from((fg >> 5) & 0x3F) * a) + (u32::from((bg >> 5) & 0x3F) * inv)) / 255) as u16;
    let b = (((u32::from(fg & 0x1F) * a) + (u32::from(bg & 0x1F) * inv)) / 255) as u16;
    (r << 11) | (g << 5) | b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn star_iris_abre_el_centro_y_enmascara_las_esquinas() {
        let mut tile = TileBuffer::new();
        tile.clear_color(0xFFFF);
        apply_tile_transition(
            &mut tile,
            0,
            0,
            ScreenTransition::StarIris {
                rgb565: 0x0000,
                radius_px: 45,
                angle_s16: 0,
                cx: 120,
                cy: 80,
            },
        );
        // Tile (0, 0) cubre (0..80, 0..40), esquina superior izquierda fuera del radio 45.
        assert_eq!(tile.color[0], 0x0000);

        let mut center_tile = TileBuffer::new();
        center_tile.clear_color(0x07E0);
        apply_tile_transition(
            &mut center_tile,
            80,
            80,
            ScreenTransition::StarIris {
                rgb565: 0x0000,
                radius_px: 45,
                angle_s16: 0,
                cx: 120,
                cy: 80,
            },
        );
        // El centro exacto (120, 80) cae en (fx=40, fy=0) del tile (80, 80).
        assert_eq!(center_tile.color[40], 0x07E0);
    }
}
