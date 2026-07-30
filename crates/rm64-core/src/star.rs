//! Gestión de estrellas, recolección, llaves y guardado persistente (M11 - M14).
//!
//! Implementación en `no_std` de la interacción con las 120 estrellas del juego completo.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use crate::audio::{AudioEngine, SoundEffect};
use crate::hud::HudState;
use crate::mario::MarioState;
use crate::save::SaveFile;
use rm64_math::Vec3f;

/// Tipo de estrella en el juego.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StarType {
    /// Estrella normal amarilla de curso.
    #[default]
    Normal,
    /// Estrella de las 8 monedas rojas.
    RedCoins,
    /// Estrella secreta del castillo / nivel bonus.
    Secret,
    /// Gran estrella otorgada al vencer a Bowser.
    GrandStar,
}

/// Estado de una estrella instanciada en el mapa.
#[derive(Clone, Copy, Debug)]
pub struct ActiveStar {
    /// Posición 3D de la estrella en coordenadas de mundo.
    pub pos: Vec3f,
    /// Índice del curso al que pertenece (0..25).
    pub course_idx: usize,
    /// Índice de la estrella dentro del curso (0..6).
    pub star_idx: usize,
    /// Tipo de estrella.
    pub star_type: StarType,
    /// Si la estrella ha sido recolectada en la sesión actual.
    pub collected: bool,
}

impl ActiveStar {
    /// Crea una nueva estrella activa en el nivel.
    #[must_use]
    pub fn new(pos: Vec3f, course_idx: usize, star_idx: usize, star_type: StarType) -> Self {
        Self {
            pos,
            course_idx,
            star_idx,
            star_type,
            collected: false,
        }
    }

    /// Comprueba la colisión con Mario y procesa la recolección si está lo suficientemente cerca.
    pub fn check_collection(
        &mut self,
        mario: &MarioState,
        hud: &mut HudState,
        save: &mut SaveFile,
        audio: &mut AudioEngine,
    ) -> bool {
        if self.collected {
            return false;
        }

        // Radio de colisión de Mario con la estrella (100 unidades de distancia 3D)
        let dist_sq = (mario.pos - self.pos).length_squared();
        if dist_sq <= 10000.0 {
            self.collected = true;

            // 1. Incrementar el contador del HUD
            hud.add_star();
            hud.heal_full();

            // 2. Persistir en el archivo de guardado NVS (64 bytes zero-copy)
            save.collect_star(self.course_idx, self.star_idx);

            // 3. Disparar el efecto de sonido de estrella
            audio.play_sfx(SoundEffect::Star);

            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mario_recolecta_estrella_y_actualiza_hud_y_save() {
        let mario_pos = Vec3f::new(10.0, 0.0, 10.0);
        let mario = MarioState::new(mario_pos);
        let mut hud = HudState::new();
        let mut save = SaveFile::new();
        let mut audio = AudioEngine::new();

        let mut star = ActiveStar::new(mario_pos, 1, 0, StarType::Normal);
        let collected = star.check_collection(&mario, &mut hud, &mut save, &mut audio);

        assert!(collected);
        assert!(star.collected);
        assert_eq!(hud.stars, 1);
        assert!(save.has_star(1, 0));
        assert_eq!(save.total_stars(), 1);
    }
}
