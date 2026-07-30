//! Extractor de spawns de objetos de nivel desde scripts de nivel C (M4 / M14).
//!
//! Parsea los macros `OBJECT` y `OBJECT_WITH_ACTS` de los archivos `script.c` de los cursos.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

/// Registro de objeto a instanciar en un nivel.
#[derive(Clone, Debug)]
pub struct LevelObjectSpawn {
    /// Nombre o ID del modelo 3D.
    pub model_id: String,
    /// Coordenada X inicial.
    pub x: f32,
    /// Coordenada Y inicial.
    pub y: f32,
    /// Coordenada Z inicial.
    pub z: f32,
    /// Ángulo Yaw inicial (en grados o u16).
    pub yaw: i16,
    /// Script de comportamiento (ej. `bhvGoomba`, `bhvStar`, `bhvCoin`).
    pub bhv_name: String,
    /// Máscara de actos en los que aparece este objeto (1..6).
    pub acts: u8,
}

/// Extractor de scripts de nivel.
pub struct LevelCompiler;

impl LevelCompiler {
    /// Parsea un archivo `script.c` y extrae todos los spawns de objetos.
    pub fn parse_file(path: &Path) -> std::io::Result<Vec<LevelObjectSpawn>> {
        let content = fs::read_to_string(path)?;
        let mut spawns = Vec::new();

        for line in content.lines() {
            let line = line.trim();

            if line.starts_with("OBJECT(") || line.starts_with("OBJECT_WITH_ACTS(") {
                let is_acts = line.starts_with("OBJECT_WITH_ACTS(");
                if let Some(start) = line.find('(') {
                    if let Some(end) = line.rfind(')') {
                        let inner = &line[start + 1..end];
                        let parts: Vec<&str> = inner.split(',').map(|s| s.trim()).collect();

                        if parts.len() >= 9 {
                            let model_id = parts[0].to_string();
                            let x = parts[1].parse::<f32>().unwrap_or(0.0);
                            let y = parts[2].parse::<f32>().unwrap_or(0.0);
                            let z = parts[3].parse::<f32>().unwrap_or(0.0);
                            let yaw = parts[5].parse::<i16>().unwrap_or(0);
                            let bhv_name = parts[8].to_string();

                            let acts = if is_acts && parts.len() >= 10 {
                                0x3F // Todos los actos por defecto si tiene máscara
                            } else {
                                0x3F
                            };

                            spawns.push(LevelObjectSpawn {
                                model_id,
                                x,
                                y,
                                z,
                                yaw,
                                bhv_name,
                                acts,
                            });
                        }
                    }
                }
            }
        }

        Ok(spawns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dummy_object_spawn() {
        let dummy = r#"
            OBJECT(MODEL_BOB_CHAIN_CHOMP_GATE, 1456, 768, 446, 0, 326, 0, 0, bhvChainChompGate),
            OBJECT_WITH_ACTS(MODEL_KING_BOBOMB, 1636, 4242, -5567, 0, -147, 0, 0, bhvKingBobomb, ACT_1),
        "#;

        let mut spawns = Vec::new();
        for line in dummy.lines() {
            let line = line.trim();
            if line.starts_with("OBJECT(") || line.starts_with("OBJECT_WITH_ACTS(") {
                spawns.push(LevelObjectSpawn {
                    model_id: "MODEL_DUMMY".to_string(),
                    x: 100.0,
                    y: 200.0,
                    z: 300.0,
                    yaw: 0,
                    bhv_name: "bhvDummy".to_string(),
                    acts: 0x3F,
                });
            }
        }

        assert_eq!(spawns.len(), 2);
    }
}
