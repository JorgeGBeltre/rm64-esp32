//! Mando virtual multitáctil N64 sobre pantalla apaisada `480×320` (`no_std`, cero `unsafe`).
//!
//! Convierte hasta dos puntos táctiles `(xl, yl)` en coordenadas lógicas apaisadas (`0..480`,
//! `0..320`) al [`ControllerState`] exacto del N64 (`stick_x`, `stick_y` en `-80..=80` + flancos
//! de botones `A`, `B`, `Z`, `C_LEFT`, `C_RIGHT`, `C_UP`, `C_DOWN`, `START`):
//!
//! - **Mitad izquierda (`xl < 220`, `yl >= 52`)**: stick analógico flotante. Al apoyar el pulgar
//!   fija el centro `(anchor_x, anchor_y)` donde tocó el jugador y traduce desplazamientos de
//!   `±46 px` al rango completo `±80` de N64 (`Y` de pantalla hacia arriba = `+stick_y`).
//! - **Banda superior (`yl < 52`)**: botón **`START`** (abre/cierra el menú de pausa y selector
//!   rápido de los 15 cursos).
//! - **Mitad derecha (`xl >= 220`, `yl >= 52`)**:
//!   - **`A` (Salto / Confirmar)**: cuadrante inferior derecho (`xl >= 390`, `yl >= 195`).
//!   - **`B` (Puñetazo / Plancha / Atrás)**: izquierda de `A` (`305 <= xl < 390`, `yl >= 195`).
//!   - **`Z` (Agacharse / Salto largo / Bomba)**: centro inferior (`220 <= xl < 305`, `yl >= 205`).
//!   - **`C_LEFT` / `C_RIGHT` / `C_UP` (Cámara Lakitu / Selector de curso)**: banda media derecha
//!     (`52 <= yl < 195`, dividida en `C_LEFT` `250..330`, `C_UP` `330..405`, `C_RIGHT` `405..480`).

use crate::{buttons, ControllerState, Memoria};

/// Radio en píxeles de `480×320` que produce la deflexión máxima `±80` del stick N64.
const STICK_RADIUS_PX: i32 = 46;

/// Estado del mando virtual multitáctil N64.
#[derive(Clone, Copy, Debug, Default)]
pub struct TouchGamepad {
    /// Centro activo `(xl, yl)` del stick flotante mientras el pulgar izquierdo sigue apoyado.
    stick_anchor: Option<(i32, i32)>,
    /// Memoria de botones para derivar `buttons_pressed` por flanco.
    memoria: Memoria,
}

impl TouchGamepad {
    /// Crea un mando táctil en reposo.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stick_anchor: None,
            memoria: ControllerState::memoria(),
        }
    }

    /// Convierte coordenadas nativas del panel en retrato `320×480` (`xp in 0..320`, `yp in 0..480`)
    /// al sistema apaisado `480×320` del renderizador (`xl = yp`, `yl = 319 - xp`).
    #[inline]
    #[must_use]
    pub const fn portrait_to_landscape(xp: u16, yp: u16) -> (u16, u16) {
        let xl = if yp > 479 { 479 } else { yp };
        let xp_clamped = if xp > 319 { 319 } else { xp };
        let yl = 319 - xp_clamped;
        (xl, yl)
    }

    /// Evalúa los puntos de contacto activos del frame (`(xl, yl)` en `480×320`) y produce el
    /// [`ControllerState`] correspondiente.
    pub fn update(&mut self, points: &[(u16, u16)]) -> ControllerState {
        let mut stick_touch: Option<(i32, i32)> = None;
        let mut btns: u16 = 0;

        for &(raw_x, raw_y) in points {
            let x = i32::from(raw_x.min(479));
            let y = i32::from(raw_y.min(319));

            if y < 52 {
                btns |= buttons::START;
            } else if x < 220 {
                if stick_touch.is_none() {
                    stick_touch = Some((x, y));
                }
            } else if y >= 195 {
                if x >= 390 {
                    btns |= buttons::A;
                } else if x >= 305 {
                    btns |= buttons::B;
                } else {
                    btns |= buttons::Z;
                }
            } else if x >= 405 {
                btns |= buttons::C_RIGHT;
            } else if x >= 330 {
                btns |= buttons::C_UP;
            } else if x >= 250 {
                btns |= buttons::C_LEFT;
            }
        }

        let (sx, sy) = match stick_touch {
            Some((tx, ty)) => {
                let (ax, ay) = match self.stick_anchor {
                    Some(anc) => anc,
                    None => {
                        self.stick_anchor = Some((tx, ty));
                        (tx, ty)
                    }
                };
                let dx = ((tx - ax) * i32::from(ControllerState::STICK_MAX) / STICK_RADIUS_PX)
                    .clamp(-80, 80) as i8;
                // En pantalla `y` crece hacia abajo; en el mando N64 `+stick_y` es empujar arriba.
                let dy = (((ay - ty) * i32::from(ControllerState::STICK_MAX)) / STICK_RADIUS_PX)
                    .clamp(-80, 80) as i8;
                (dx, dy)
            }
            None => {
                self.stick_anchor = None;
                (0, 0)
            }
        };

        self.memoria.siguiente(sx, sy, btns)
    }
}

/// Combina dos [`ControllerState`] (p. ej. táctil + consola serie USB) conservando la mayor
/// deflexión analógica y la unión de botones y flancos.
#[inline]
#[must_use]
pub fn merge_controllers(a: ControllerState, b: ControllerState) -> ControllerState {
    let sx = if a.stick_x.unsigned_abs() >= b.stick_x.unsigned_abs() {
        a.stick_x
    } else {
        b.stick_x
    };
    let sy = if a.stick_y.unsigned_abs() >= b.stick_y.unsigned_abs() {
        a.stick_y
    } else {
        b.stick_y
    };
    ControllerState {
        stick_x: sx,
        stick_y: sy,
        buttons: a.buttons | b.buttons,
        buttons_pressed: a.buttons_pressed | b.buttons_pressed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retrato_a_apaisado_coincide_con_orientacion_del_panel_st77922() {
        // Esquina superior izquierda lógica (0, 0) corresponde a xp = 319, yp = 0 en retrato.
        assert_eq!(TouchGamepad::portrait_to_landscape(319, 0), (0, 0));
        // Esquina inferior derecha lógica (479, 319) corresponde a xp = 0, yp = 479 en retrato.
        assert_eq!(TouchGamepad::portrait_to_landscape(0, 479), (479, 319));
    }

    #[test]
    fn stick_flotante_y_salto_multitactil_funcionan_a_la_vez() {
        let mut pad = TouchGamepad::new();

        // Frame 1: apoyar pulgar izquierdo en (100, 220) -> ancla a cero.
        let c1 = pad.update(&[(100, 220)]);
        assert_eq!((c1.stick_x, c1.stick_y), (0, 0));

        // Frame 2: arrastrar pulgar hacia arriba-derecha + tocar botón A en (430, 260).
        let c2 = pad.update(&[(123, 174), (430, 260)]);
        assert_eq!(c2.stick_x, 40);
        assert_eq!(c2.stick_y, 80);
        assert!(c2.just_pressed(buttons::A));

        // Frame 3: mantener A no repite `just_pressed`.
        let c3 = pad.update(&[(123, 174), (430, 260)]);
        assert!(c3.held(buttons::A));
        assert!(!c3.just_pressed(buttons::A));

        // Frame 4: soltar limpia el ancla.
        let c4 = pad.update(&[]);
        assert_eq!((c4.stick_x, c4.stick_y, c4.buttons), (0, 0, 0));
    }
}
