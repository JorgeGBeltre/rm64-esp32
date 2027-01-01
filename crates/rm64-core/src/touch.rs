//! Mando virtual multitáctil N64 sobre pantalla apaisada `480×320` (`no_std`, cero `unsafe`).
//!
//! Convierte hasta dos puntos táctiles `(xl, yl)` en coordenadas lógicas apaisadas (`0..480`,
//! `0..320`) al [`ControllerState`] exacto del N64 (`stick_x`, `stick_y` en `-80..=80` + flancos
//! de botones `A`, `B`, `Z`, `C_LEFT`, `C_RIGHT`, `C_UP`, `C_DOWN`, `START`):
//!
//! - **Mitad izquierda (`xl < 220`, `yl >= 52`)**: stick analógico flotante. Al apoyar el pulgar
//!   fija el centro `(anchor_x, anchor_y)` donde tocó el jugador y traduce desplazamientos de
//!   `±46 px` al rango completo `±80` de N64 (`Y` de pantalla hacia arriba = `+stick_y`).
//! - **Banda superior (`yl < 52`)**: **`START`** (`xl < 410`) y gatillo **`R`** (`xl >= 410`,
//!   alterna cámara Lakitu/Mario y congela la cabeza de Goddard).
//! - **Mitad derecha (`xl >= 220`, `yl >= 52`)**:
//!   - **`A` (Salto / Confirmar)**: cuadrante inferior derecho (`xl >= 390`, `yl >= 195`).
//!   - **`B` (Puñetazo / Plancha / Atrás)**: izquierda de `A` (`305 <= xl < 390`, `yl >= 195`).
//!   - **`Z` (Agacharse / Salto largo / Bomba)**: centro inferior (`220 <= xl < 305`, `yl >= 195`).
//!   - **`C_LEFT` / `C_RIGHT` / `C_UP` / `C_DOWN` (Cámara Lakitu / Menús)**: banda media derecha
//!     (`52 <= yl < 195`, dividida en `C_LEFT` `250..330`, `C_UP` `330..405, y < 124`,
//!     `C_DOWN` `330..405, y >= 124`, `C_RIGHT` `405..480`).

use crate::{buttons, ControllerState, Memoria};

/// Radio en píxeles de `480×320` que produce la deflexión máxima `±80` del stick N64.
const STICK_RADIUS_PX: i32 = 46;
/// Distancia máxima al cuadrado (`150 px`) para seguir al dedo capturado del stick dentro de su zona (`x < 220, y >= 52`).
const STICK_CAPTURE_DIST_SQ: i32 = 150 * 150;
/// Paso máximo al cuadrado (`65 px`) en un fotograma al cruzar desde el stick hacia zonas de botones (`x >= 220 || y < 52`),
/// evitando que levantar el pulgar del stick y pulsar un botón a la vez robe ese botón como arrastre del stick.
const STICK_BORDER_CROSS_DIST_SQ: i32 = 65 * 65;

/// Estado del mando virtual multitáctil N64.
#[derive(Clone, Copy, Debug, Default)]
pub struct TouchGamepad {
    /// Centro activo `(xl, yl)` del stick flotante mientras el pulgar izquierdo sigue apoyado.
    stick_anchor: Option<(i32, i32)>,
    /// Última coordenada `(xl, yl)` del dedo capturado por el stick para no soltarlo ni pulsar botones al arrastrar.
    stick_last: Option<(i32, i32)>,
    /// Última coordenada `(xl, yl)` del dedo que pulsaba un botón para que levantar el stick jamás lo robe (`#32` `FIR-23`).
    btn_last: Option<(i32, i32)>,
    /// Memoria de botones para derivar `buttons_pressed` por flanco.
    memoria: Memoria,
}

impl TouchGamepad {
    /// Crea un mando táctil en reposo.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            stick_anchor: None,
            stick_last: None,
            btn_last: None,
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
        let mut stick_idx: Option<usize> = None;
        let mut btns: u16 = 0;

        // 1. Si ya hay un pulgar capturado por el stick, seguir al contacto más cercano aunque
        //    arrastre más allá de `x = 220` o `y = 52`, rechazando cualquier dedo que esté más
        //    cerca del último botón activo `btn_last` que de `stick_last` (`#32` `FIR-23`).
        if let Some((lx, ly)) = self.stick_last {
            let mut best_d2 = STICK_CAPTURE_DIST_SQ;
            for (idx, &(raw_x, raw_y)) in points.iter().enumerate() {
                let x = i32::from(raw_x.min(479));
                let y = i32::from(raw_y.min(319));
                let dx = x - lx;
                let dy = y - ly;
                let d2 = dx * dx + dy * dy;
                if let Some((bx, by)) = self.btn_last {
                    let bdx = x - bx;
                    let bdy = y - by;
                    if bdx * bdx + bdy * bdy < d2 {
                        continue;
                    }
                }
                let en_zona_boton = x >= 220 || y < 52;
                let max_d2 = if en_zona_boton {
                    STICK_BORDER_CROSS_DIST_SQ.min(best_d2)
                } else {
                    best_d2
                };
                if d2 <= max_d2 {
                    best_d2 = d2;
                    stick_idx = Some(idx);
                    stick_touch = Some((x, y));
                }
            }
        }

        // 2. Si no había captura activa, un nuevo contacto en la mitad izquierda (`x < 220, y >= 52`)
        //    inicia el ancla del stick; todos los demás contactos evalúan botones (`FIR-07`).
        let mut next_btn_last: Option<(i32, i32)> = None;
        for (idx, &(raw_x, raw_y)) in points.iter().enumerate() {
            if stick_idx == Some(idx) {
                continue;
            }
            let x = i32::from(raw_x.min(479));
            let y = i32::from(raw_y.min(319));

            if y < 52 {
                if x >= 410 {
                    btns |= buttons::R;
                } else {
                    btns |= buttons::START;
                }
                next_btn_last = Some((x, y));
            } else if x < 220 {
                if stick_touch.is_none() {
                    stick_idx = Some(idx);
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
                next_btn_last = Some((x, y));
            } else if x >= 405 {
                btns |= buttons::C_RIGHT;
                next_btn_last = Some((x, y));
            } else if x >= 330 {
                if y < 124 {
                    btns |= buttons::C_UP;
                } else {
                    btns |= buttons::C_DOWN;
                }
                next_btn_last = Some((x, y));
            } else if x >= 250 {
                btns |= buttons::C_LEFT;
                next_btn_last = Some((x, y));
            }
        }
        self.btn_last = next_btn_last;

        let (sx, sy) = match stick_touch {
            Some((tx, ty)) => {
                self.stick_last = Some((tx, ty));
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
                self.stick_last = None;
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

    #[test]
    fn arrastrar_stick_fuera_de_zona_no_pulsa_start_ni_z_y_existen_c_down_y_r() {
        let mut pad = TouchGamepad::new();
        let _ = pad.update(&[(185, 210)]);
        // Arrastrar el pulgar del stick cruzando x=220 hacia la zona de Z (x=245, y=210) o y<52
        // mantiene el stick a +80 sin activar Z ni START (`FIR-03`).
        let drag_right = pad.update(&[(245, 210)]);
        assert_eq!(drag_right.stick_x, 80);
        assert_eq!(drag_right.buttons, 0);

        let _ = pad.update(&[]);
        let c_down = pad.update(&[(360, 160)]);
        assert!(c_down.just_pressed(buttons::C_DOWN));
        let _ = pad.update(&[]);
        let r_btn = pad.update(&[(445, 24)]);
        assert!(r_btn.just_pressed(buttons::R));
    }

    #[test]
    fn levantar_stick_y_pulsar_z_en_el_mismo_cuadro_da_stick_cero_y_z() {
        let mut pad = TouchGamepad::new();
        let _ = pad.update(&[(180, 240)]);
        let en_marcha = pad.update(&[(180, 200)]);
        assert!(en_marcha.stick_y > 0);
        assert_eq!(en_marcha.buttons, 0);

        // En el cuadro siguiente se levanta el pulgar del stick y otro dedo pulsa Z en (260, 250).
        let cambio = pad.update(&[(260, 250)]);
        assert_eq!((cambio.stick_x, cambio.stick_y), (0, 0));
        assert!(cambio.just_pressed(buttons::Z));
        assert!(cambio.held(buttons::Z));
    }
}
