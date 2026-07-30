//! Estructura del archivo de guardado (Save File) para las 120 estrellas y persistencia NVS.
//!
//! Reimplementación en `no_std` conformada a ADR-024 (120 estrellas en NVS Flash del ESP32-S3).

use bytemuck::{Pod, Zeroable};

/// Firma del archivo de guardado: "RM64".
pub const SAVE_MAGIC: [u8; 4] = *b"RM64";

/// Número de cursos principales en SM64.
pub const COURSE_COUNT: usize = 25;

/// Estructura binaria zero-copy del archivo de guardado (64 bytes alineados a 4 bytes).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SaveFile {
    /// Mágica de validación "RM64".
    pub magic: [u8; 4],
    /// Banderas globales del castillo (puertas abiertas, llaves de Bowser, gorras).
    pub flags: u32,
    /// Banderas de estrellas recolectadas por cada curso (7 estrellas por byte).
    pub course_stars: [u8; COURSE_COUNT],
    /// Puntuaciones máximas de monedas por curso.
    pub course_coin_scores: [u8; COURSE_COUNT],
    /// Relleno explícito hasta 64 bytes.
    pub _pad: [u8; 6],
}

impl Default for SaveFile {
    fn default() -> Self {
        Self {
            magic: SAVE_MAGIC,
            flags: 0,
            course_stars: [0u8; COURSE_COUNT],
            course_coin_scores: [0u8; COURSE_COUNT],
            _pad: [0u8; 6],
        }
    }
}

impl SaveFile {
    /// Crea un archivo de guardado totalmente nuevo.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Calcula la cantidad total de estrellas recolectadas en todos los cursos (0..=120).
    #[must_use]
    pub fn total_stars(&self) -> u8 {
        let mut total = 0u8;
        for &stars_mask in &self.course_stars {
            // Contar bits fijados (máximo 7 estrellas por curso)
            total += (stars_mask & 0x7F).count_ones() as u8;
        }
        total.min(120)
    }

    /// Marca una estrella como recolectada en un curso (course_idx: 0..25, star_idx: 0..6).
    pub fn collect_star(&mut self, course_idx: usize, star_idx: usize) {
        if course_idx < COURSE_COUNT && star_idx < 7 {
            self.course_stars[course_idx] |= 1 << star_idx;
        }
    }

    /// Verifica si una estrella específica ha sido recolectada.
    #[must_use]
    pub fn has_star(&self, course_idx: usize, star_idx: usize) -> bool {
        if course_idx < COURSE_COUNT && star_idx < 7 {
            (self.course_stars[course_idx] & (1 << star_idx)) != 0
        } else {
            false
        }
    }
}

const _: () = assert!(
    core::mem::size_of::<SaveFile>() == 64,
    "SaveFile debe ser exactamente de 64 bytes para alineación NVS Flash"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_save_file_recoleccion_y_total_de_estrellas() {
        let mut save = SaveFile::new();
        assert_eq!(save.total_stars(), 0);

        // Recolectar estrella 0 y 2 en Bob-omb Battlefield (curso 0)
        save.collect_star(0, 0);
        save.collect_star(0, 2);

        assert!(save.has_star(0, 0));
        assert!(!save.has_star(0, 1));
        assert!(save.has_star(0, 2));
        assert_eq!(save.total_stars(), 2);
    }
}
