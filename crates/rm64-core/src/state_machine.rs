//! Máquina de estados global del juego y flujo de pantallas (M14 / M15).
//!
//! Controla las transiciones entre Pantalla de Título, Selección de Partida,
//! Hub del Castillo, Cursos y Puertas de Estrellas (1, 3, 8, 15, 30, 50, 70 estrellas).

#![allow(clippy::enum_variant_names)]

use crate::audio::{AudioEngine, MusicTrack};
use crate::hud::HudState;
use crate::level::{ActiveLevel, CourseId, LevelId};
use crate::mario::MarioState;
use crate::save::SaveFile;
use rm64_math::Vec3f;

/// Estado global de la aplicación / pantalla activa.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GameState {
    /// Pantalla de título ("Super Mario 64 Press Start").
    #[default]
    TitleScreen,
    /// Menú de selección de partida (Archivos A, B, C, D).
    FileSelect,
    /// En el castillo de Peach (Hub principal).
    CastleHub,
    /// Dentro de uno de los 15 cursos o niveles de Bowser.
    InCourse(CourseId),
    /// Menú de pausa durante la partida.
    Paused,
    /// Cinemática de consecución de estrella / salida de curso.
    CourseComplete,
    /// Pantalla de Game Over.
    GameOver,
}

/// Orquestador y máquina de estados global del juego.
pub struct GameStateMachine {
    /// Estado actual.
    pub current_state: GameState,
    /// Nivel activo cargado.
    pub active_level: ActiveLevel,
    /// Datos del archivo de guardado activo.
    pub save_file: SaveFile,
    /// Estado del HUD.
    pub hud: HudState,
}

impl Default for GameStateMachine {
    fn default() -> Self {
        Self {
            current_state: GameState::TitleScreen,
            active_level: ActiveLevel::new(LevelId::CastleInside),
            save_file: SaveFile::new(),
            hud: HudState::new(),
        }
    }
}

impl GameStateMachine {
    /// Crea una nueva máquina de estados.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inicia el juego desde el título a la selección de partida.
    pub fn press_start(&mut self, audio: &mut AudioEngine) {
        if self.current_state == GameState::TitleScreen {
            self.current_state = GameState::FileSelect;
            audio.play_music(MusicTrack::MainTheme);
        }
    }

    /// Selecciona un archivo de guardado y entra al Castillo de Peach.
    pub fn select_file(&mut self, file_idx: usize, audio: &mut AudioEngine) {
        if self.current_state == GameState::FileSelect && file_idx < 4 {
            self.current_state = GameState::CastleHub;
            self.active_level = ActiveLevel::new(LevelId::CastleInside);
            self.hud.stars = self.save_file.total_stars();
            audio.play_music(MusicTrack::MainTheme);
        }
    }

    /// Intenta entrar a un curso verificando los requisitos de estrellas de la puerta.
    pub fn enter_course(
        &mut self,
        course: CourseId,
        mario: &mut MarioState,
        audio: &mut AudioEngine,
    ) -> bool {
        let stars = self.save_file.total_stars();
        let required_stars = match course {
            CourseId::Bob => 0,
            CourseId::Wf => 1,
            CourseId::Jrb => 3,
            CourseId::Ccm => 3,
            CourseId::Bbh => 12,
            CourseId::Hmc => 8,
            CourseId::Lll => 8,
            CourseId::Ssl => 8,
            CourseId::Ddd => 30,
            CourseId::Sl => 15,
            CourseId::Wdw => 15,
            CourseId::Ttm => 15,
            CourseId::Thi => 15,
            CourseId::Ttc => 50,
            CourseId::Rr => 50,
            CourseId::Bitdw => 8,
            CourseId::Bitfs => 30,
            CourseId::Bits => 70, // Escalera infinita desbloqueada a las 70 estrellas
            _ => 0,
        };

        if stars >= required_stars {
            self.current_state = GameState::InCourse(course);
            // Un curso puede tener dos niveles; se entra por el primero.
            self.active_level =
                ActiveLevel::new(LevelId::entry_for_course(course).unwrap_or_default());
            mario.pos = Vec3f::new(0.0, 100.0, 0.0);

            let track = match course {
                CourseId::Jrb | CourseId::Ddd => MusicTrack::WaterTheme,
                CourseId::Hmc | CourseId::Lll => MusicTrack::CaveTheme,
                CourseId::Bitdw | CourseId::Bitfs | CourseId::Bits => MusicTrack::BowserTheme,
                _ => MusicTrack::MainTheme,
            };
            audio.play_music(track);
            true
        } else {
            false
        }
    }

    /// Alterna el estado de pausa durante la partida.
    pub fn toggle_pause(&mut self, course: CourseId) {
        match self.current_state {
            GameState::InCourse(_) => self.current_state = GameState::Paused,
            GameState::Paused => self.current_state = GameState::InCourse(course),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transicion_titulo_a_seleccion_y_castillo() {
        let mut gsm = GameStateMachine::new();
        let mut audio = AudioEngine::new();

        assert_eq!(gsm.current_state, GameState::TitleScreen);

        gsm.press_start(&mut audio);
        assert_eq!(gsm.current_state, GameState::FileSelect);

        gsm.select_file(0, &mut audio);
        assert_eq!(gsm.current_state, GameState::CastleHub);
    }

    #[test]
    fn test_puerta_de_estrellas_bloquea_si_falta_estrellas() {
        let mut gsm = GameStateMachine::new();
        let mut mario = MarioState::new(Vec3f::default());
        let mut audio = AudioEngine::new();

        gsm.current_state = GameState::CastleHub;

        // Entrar a BOB requiere 0 estrellas
        let ok_bob = gsm.enter_course(CourseId::Bob, &mut mario, &mut audio);
        assert!(ok_bob);

        // Entrar a Bowser 3 (Bits) requiere 70 estrellas (con 0 falla)
        gsm.current_state = GameState::CastleHub;
        let ok_bowser3 = gsm.enter_course(CourseId::Bits, &mut mario, &mut audio);
        assert!(!ok_bowser3);
    }
}
