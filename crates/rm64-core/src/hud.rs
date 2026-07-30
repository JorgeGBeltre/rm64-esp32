//! Estado del Heads-Up Display (HUD).
//!
//! Reimplementación en `no_std` del HUD de SM64 para vidas, monedas, estrellas y pastel de salud.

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
}

#[cfg(test)]
mod tests {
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
}
