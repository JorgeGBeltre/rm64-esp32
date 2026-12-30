//! Estado del Heads-Up Display (HUD).
//!
//! Reimplementación en `no_std` del HUD de SM64 (`src/game/hud.c` y `level_update.c:888`) para
//! vidas, monedas, estrellas y el medidor circular de ocho cuñas de energía, adaptado a la
//! rejilla interna de `240×160` (ADR-007 / ADR-012).

use rm64_assets::{DrawElement2D, Hud2DList};

use crate::mario::MarioState;
use crate::save::SaveFile;

/// Avance horizontal entre glifos de escala 1 (`8×8` píxeles más 1 píxel de sombra/separación).
const AVANCE_GLIFO_X: i16 = 9;

/// Estado del HUD en un frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudState {
    /// Vidas restantes.
    pub lives: i8,
    /// Monedas recolectadas en el curso actual.
    pub coins: u16,
    /// Total de estrellas recolectadas (0..=120).
    pub stars: u8,
    /// Cuñas del medidor de vida (0 = muerto, 8 = salud máxima).
    pub health_wedges: u8,
    /// Posición Y animada del medidor `POWER` (`20` visible, `-20` oculto arriba cuando `health == 8`).
    pub power_meter_y: i16,
    /// Cronómetro opcional en fotogramas a 30 Hz (`TIME M'SS"CC` en `PSS` y carreras).
    pub stopwatch_frames: Option<u16>,
    /// Etiqueta corta del modo de cámara (`0` = sin etiqueta, `1` = Lakitu, `2` = Mario 8-Dir, `3` = 1ª persona).
    pub camera_badge: u8,
    /// Si el HUD está visible en este frame.
    pub visible: bool,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            lives: 4,
            coins: 0,
            stars: 0,
            health_wedges: 8,
            power_meter_y: 20,
            stopwatch_frames: None,
            camera_badge: 0,
            visible: true,
        }
    }
}

impl HudState {
    /// Crea un nuevo estado del HUD por defecto.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Deriva el estado del HUD directamente del estado vivo de Mario.
    ///
    /// El cálculo de cuñas replica `update_hud_values` (`level_update.c:890`):
    /// `health > 0 ? health >> 8 : 0`, acotado a `8` porque `MAX_HEALTH` es `0x0880`.
    #[must_use]
    pub fn from_mario(mario: &MarioState) -> Self {
        let health_wedges = if mario.health > 0 {
            ((mario.health >> 8) as u8).min(8)
        } else {
            0
        };

        Self {
            lives: mario.num_lives,
            coins: mario.num_coins.clamp(0, 999) as u16,
            stars: mario.num_stars.clamp(0, 120) as u8,
            health_wedges,
            power_meter_y: 20,
            stopwatch_frames: None,
            camera_badge: 0,
            visible: true,
        }
    }

    /// Calcula la posición Y animada del medidor `POWER` (`src/game/hud.c:animate_power_meter`):
    /// baja suavemente a `y = 20` al perder vida o sumergirse, y se repliega hacia `y = -24` tras
    /// recuperar las 8 cuñas en tierra firme.
    #[must_use]
    #[allow(clippy::float_arithmetic)]
    pub fn animate_power_meter_y(prev_y: i16, mario: &MarioState, full_timer: &mut u8) -> i16 {
        let in_water = (mario.action & crate::mario::actions::ACT_GROUP_MASK)
            == crate::mario::actions::ACT_GROUP_SUBMERGED
            || mario.pos.y < mario.water_level - 80.0;
        let full = mario.health >= 0x0800;
        if !full || in_water {
            *full_timer = 0;
            (prev_y + 5).min(20)
        } else {
            *full_timer = full_timer.saturating_add(1);
            if *full_timer > 45 {
                (prev_y - 4).max(-24)
            } else {
                (prev_y + 5).min(20)
            }
        }
    }

    /// Igual que [`HudState::from_mario`], sincronizando el total de estrellas con la partida
    /// guardada cuando esta supera el contador local de Mario.
    #[must_use]
    pub fn from_mario_y_partida(mario: &MarioState, partida: &SaveFile) -> Self {
        let mut hud = Self::from_mario(mario);
        let guardadas = partida.total_stars().min(120);
        if guardadas > hud.stars {
            hud.stars = guardadas;
        }
        hud
    }

    /// Añade monedas al contador.
    pub fn add_coins(&mut self, amount: u16) {
        self.coins = self.coins.saturating_add(amount);
    }

    /// Añade una estrella recolectada (hasta 120).
    pub fn add_star(&mut self) {
        if self.stars < 120 {
            self.stars += 1;
        }
    }

    /// Reduce las cuñas de salud.
    pub fn damage(&mut self, wedges: u8) {
        self.health_wedges = self.health_wedges.saturating_sub(wedges);
    }

    /// Restaura la salud completa.
    pub fn heal_full(&mut self) {
        self.health_wedges = 8;
    }

    /// Emite los elementos 2D a la lista de dibujo (vidas, medidor de salud, estrellas y monedas).
    ///
    /// Todos los elementos quedan en la banda superior (`y < 40`, tiles 0..=2) para concentrar la
    /// composición 2D en tres de los doce tiles del frame y dejar despejada la vista central.
    /// Igual que `render_hud_stars` en `src/game/hud.c:292`, el símbolo `×` (`'*'`) se omite
    /// cuando el contador alcanza tres dígitos (`>= 100`).
    pub fn emit_2d_elements(&self, list: &mut Hud2DList) {
        if !self.visible {
            return;
        }

        // 1. Vidas arriba a la izquierda (tile 0: x = 0..80, y = 0..40).
        list.push(DrawElement2D::Sprite {
            x: 10,
            y: 10,
            sprite_id: 2, // Mario
        });
        emitir_contador_con_signo(list, 21, 10, i32::from(self.lives));

        // 2. Medidor de salud (8 cuñas) centrado arriba con deslizamiento vertical suave.
        if self.power_meter_y > -16 {
            list.push(DrawElement2D::HealthPie {
                x: 120,
                y: self.power_meter_y,
                health_wedges: self.health_wedges.min(8),
            });
        }

        // 3. Estrellas y monedas arriba a la derecha (tile 2: x = 160..240, y = 0..40).
        list.push(DrawElement2D::Sprite {
            x: 184,
            y: 10,
            sprite_id: 1, // Estrella
        });
        emitir_contador(list, 195, 10, u32::from(self.stars.min(120)));

        list.push(DrawElement2D::Sprite {
            x: 184,
            y: 22,
            sprite_id: 0, // Moneda
        });
        emitir_contador(list, 195, 22, u32::from(self.coins.min(999)));

        // 4. Cronómetro oficial `TIME M'SS"CC` (`hud.c:render_hud_timer`) en `PSS` y carreras.
        if let Some(frames) = self.stopwatch_frames {
            let mins = (frames / 1_800).min(9) as u8;
            let secs = ((frames / 30) % 60) as u8;
            let centis = (((frames % 30) * 100) / 30) as u8;
            let txt = [
                b'T',
                b'I',
                b'M',
                b'E',
                b' ',
                b'0' + mins,
                b'\'',
                b'0' + (secs / 10),
                b'0' + (secs % 10),
                b'"',
                b'0' + (centis / 10),
                b'0' + (centis % 10),
            ];
            let mut tx = 134_i16;
            for &ch in &txt {
                if ch != b' ' {
                    list.push(DrawElement2D::Text {
                        x: tx,
                        y: 34,
                        char_code: ch,
                        scale: 0,
                    });
                }
                tx += 8;
            }
        }

        // 5. Indicador de modo de cámara Lakitu / Mario / 1ª persona abajo a la derecha.
        let badge: &[u8] = match self.camera_badge {
            1 => b"CAM:LAK",
            2 => b"CAM:MAR",
            3 => b"CAM:1ST",
            _ => b"",
        };
        if !badge.is_empty() {
            let mut bx = 178_i16;
            for &ch in badge {
                list.push(DrawElement2D::Text {
                    x: bx,
                    y: 148,
                    char_code: ch,
                    scale: 0,
                });
                bx += 8;
            }
        }
    }
}

/// Emite un contador entero no negativo precedido de `'*'` (`×`) si tiene menos de tres dígitos.
fn emitir_contador(list: &mut Hud2DList, mut x: i16, y: i16, valor: u32) {
    if valor < 100 {
        list.push(DrawElement2D::Text {
            x,
            y,
            char_code: b'*',
            scale: 1,
        });
        x += AVANCE_GLIFO_X;
    }
    emitir_digitos_u32(list, x, y, valor.min(999));
}

/// Emite un contador con signo (para `num_lives`, que en SM64 es `s8`).
fn emitir_contador_con_signo(list: &mut Hud2DList, mut x: i16, y: i16, valor: i32) {
    if valor < 0 {
        list.push(DrawElement2D::Text {
            x,
            y,
            char_code: b'-',
            scale: 1,
        });
        x += AVANCE_GLIFO_X;
        emitir_digitos_u32(list, x, y, valor.unsigned_abs().min(999));
    } else {
        emitir_contador(list, x, y, valor as u32);
    }
}

/// Descompone `0..=999` en caracteres ASCII `'0'..='9'` sin asignación dinámica.
fn emitir_digitos_u32(list: &mut Hud2DList, mut x: i16, y: i16, valor: u32) {
    let mut buf = [0_u8; 3];
    let len = if valor >= 100 {
        buf[0] = b'0' + ((valor / 100) % 10) as u8;
        buf[1] = b'0' + ((valor / 10) % 10) as u8;
        buf[2] = b'0' + (valor % 10) as u8;
        3
    } else if valor >= 10 {
        buf[0] = b'0' + ((valor / 10) % 10) as u8;
        buf[1] = b'0' + (valor % 10) as u8;
        2
    } else {
        buf[0] = b'0' + (valor % 10) as u8;
        1
    };

    for &ch in &buf[..len] {
        list.push(DrawElement2D::Text {
            x,
            y,
            char_code: ch,
            scale: 1,
        });
        x += AVANCE_GLIFO_X;
    }
}

#[cfg(test)]
mod tests {
    use rm64_math::Vec3f;

    use super::*;

    #[test]
    fn test_hud_acumula_monedas_y_estrellas() {
        let mut hud = HudState::new();
        hud.add_coins(5);
        hud.add_star();

        assert_eq!(hud.coins, 5);
        assert_eq!(hud.stars, 1);
        assert_eq!(hud.health_wedges, 8);
    }

    #[test]
    fn from_mario_extrae_cunas_igual_que_level_update() {
        let mut mario = MarioState::new(Vec3f::ZERO);
        mario.health = 0x0880; // MAX_HEALTH: medio sector extra sigue dando 8 cuñas
        assert_eq!(HudState::from_mario(&mario).health_wedges, 8);

        mario.health = 0x0340;
        assert_eq!(HudState::from_mario(&mario).health_wedges, 3);

        mario.health = 0x00FF; // DYING_HEALTH
        assert_eq!(HudState::from_mario(&mario).health_wedges, 0);

        mario.health = -10;
        assert_eq!(HudState::from_mario(&mario).health_wedges, 0);
    }

    #[test]
    fn emit_2d_elements_emite_ascii_multidigito_y_omite_cruz_en_100() {
        let hud = HudState {
            lives: 4,
            coins: 257,
            stars: 120,
            health_wedges: 6,
            visible: true,
            ..HudState::default()
        };
        let mut list = Hud2DList::new();
        hud.emit_2d_elements(&mut list);

        let textos: [u8; 8] = {
            let mut out = [0_u8; 8];
            let mut i = 0;
            for elem in list.as_slice() {
                if let DrawElement2D::Text { char_code, .. } = *elem {
                    out[i] = char_code;
                    i += 1;
                }
            }
            assert_eq!(i, 8, "vidas '*4' + estrellas '120' + monedas '257'");
            out
        };

        assert_eq!(&textos, b"*4120257");

        // Todo cabe dentro del frame interno 240×160 con margen de seguridad.
        for elem in list.as_slice() {
            match *elem {
                DrawElement2D::Sprite { x, y, .. }
                | DrawElement2D::Text { x, y, .. }
                | DrawElement2D::HealthPie { x, y, .. }
                | DrawElement2D::Panel { x, y, .. } => {
                    assert!((0..=230).contains(&x), "x fuera de margen: {x}");
                    assert!((0..=150).contains(&y), "y fuera de margen: {y}");
                }
            }
        }
    }

    #[test]
    fn hud_invisible_no_emite_elementos() {
        let mut hud = HudState::new();
        hud.visible = false;
        let mut list = Hud2DList::new();
        hud.emit_2d_elements(&mut list);
        assert!(list.is_empty());
    }
}
