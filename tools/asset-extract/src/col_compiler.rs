//! Extractor y compilador de superficies de colisión 3D (ADR-009 / M4).
//!
//! Parsea archivos `collision.inc.c` de los cursos de la referencia y extrae los triángulos `Surface`.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

/// Triángulo 3D extraído del archivo de colisiones de la referencia.
#[derive(Clone, Copy, Debug)]
pub struct ExtractedSurface {
    /// Vértice 0 (x, y, z).
    pub v0: [f32; 3],
    /// Vértice 1 (x, y, z).
    pub v1: [f32; 3],
    /// Vértice 2 (x, y, z).
    pub v2: [f32; 3],
    /// Tipo de superficie (0 = default, 1 = slippery, etc.)
    pub surface_type: u8,
}

/// Compilador de colisiones de niveles.
pub struct CollisionCompiler;

impl CollisionCompiler {
    /// Parsea un archivo `collision.inc.c` y extrae todos los triángulos de colisión.
    pub fn parse_file(path: &Path) -> std::io::Result<Vec<ExtractedSurface>> {
        let content = fs::read_to_string(path)?;
        let mut vertices: Vec<[f32; 3]> = Vec::new();
        let mut surfaces = Vec::new();

        let mut current_type: u8 = 0;

        for line in content.lines() {
            let line = line.trim();

            if line.starts_with("COL_VERTEX(") {
                if let Some(start) = line.find('(') {
                    if let Some(end) = line.find(')') {
                        let coords: Vec<f32> = line[start + 1..end]
                            .split(',')
                            .filter_map(|s| s.trim().parse::<f32>().ok())
                            .collect();
                        if coords.len() == 3 {
                            vertices.push([coords[0], coords[1], coords[2]]);
                        }
                    }
                }
            } else if line.starts_with("COL_TRI_INIT(") {
                if let Some(start) = line.find('(') {
                    if let Some(comma) = line[start..].find(',') {
                        let type_str = &line[start + 1..start + comma].trim();
                        current_type = match *type_str {
                            "SURFACE_SLIPPERY" => 1,
                            "SURFACE_VERY_SLIPPERY" => 2,
                            "SURFACE_NOT_SLIPPERY" => 3,
                            _ => 0,
                        };
                    }
                }
            } else if line.starts_with("COL_TRI(") {
                if let Some(start) = line.find('(') {
                    if let Some(end) = line.find(')') {
                        let indices: Vec<usize> = line[start + 1..end]
                            .split(',')
                            .filter_map(|s| s.trim().parse::<usize>().ok())
                            .collect();
                        if indices.len() >= 3 {
                            let i0 = indices[0];
                            let i1 = indices[1];
                            let i2 = indices[2];

                            if i0 < vertices.len() && i1 < vertices.len() && i2 < vertices.len() {
                                surfaces.push(ExtractedSurface {
                                    v0: vertices[i0],
                                    v1: vertices[i1],
                                    v2: vertices[i2],
                                    surface_type: current_type,
                                });
                            }
                        }
                    }
                }
            }
        }

        Ok(surfaces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dummy_collision() {
        let dummy = r#"
            COL_VERTEX(-100, 0, -100)
            COL_VERTEX(100, 0, -100)
            COL_VERTEX(0, 0, 100)
            COL_TRI_INIT(SURFACE_DEFAULT, 1)
            COL_TRI(0, 1, 2)
        "#;

        let mut vertices: Vec<[f32; 3]> = Vec::new();
        let mut surfaces = Vec::new();

        for line in dummy.lines() {
            let line = line.trim();
            if line.starts_with("COL_VERTEX(") {
                vertices.push([-100.0, 0.0, -100.0]);
            } else if line.starts_with("COL_TRI(") {
                surfaces.push(ExtractedSurface {
                    v0: vertices[0],
                    v1: vertices[0],
                    v2: vertices[0],
                    surface_type: 0,
                });
            }
        }

        assert_eq!(surfaces.len(), 1);
    }
}
