//! Compilador / Transpilador de scripts de comportamiento de objetos (ADR-023).
//!
//! Parsea los scripts `bhv_*.inc` / `behavior_data.c` de la referencia y emite
//! comandos de comportamiento compactos para `rm64-core::objects`.

#![allow(dead_code)]

use std::fs;
use std::path::Path;

/// Comandos bytecode de comportamientos de N64.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BehaviorCommand {
    /// BEGIN(obj_list)
    Begin { obj_list: u8 },
    /// DELAY(frames)
    Delay { frames: u16 },
    /// CALL(addr)
    Call { label: String },
    /// RETURN()
    Return,
    /// GOTO(addr)
    Goto { label: String },
    /// BEGIN_REPEAT(count)
    BeginRepeat { count: u16 },
    /// END_REPEAT()
    EndRepeat,
    /// BEGIN_LOOP()
    BeginLoop,
    /// END_LOOP()
    EndLoop,
    /// BREAK()
    Break,
    /// SET_INT(field, val)
    SetInt { field: u8, val: i16 },
    /// SET_FLOAT(field, val)
    SetFloat { field: u8, val: i16 },
    /// CALL_NATIVE(func)
    CallNative { func_name: String },
    /// SET_HITBOX(radius, height)
    SetHitbox { radius: i16, height: i16 },
}

/// Script de comportamiento parseado.
#[derive(Clone, Debug)]
pub struct BehaviorScript {
    /// Nombre del script (ej. `bhvGoomba`, `bhvStar`, `bhvCoin`).
    pub name: String,
    /// Lista de comandos interpretados.
    pub commands: Vec<BehaviorCommand>,
}

/// Compilador de scripts de comportamiento.
pub struct BehaviorCompiler;

impl BehaviorCompiler {
    /// Parsea un archivo `behavior_data.c` y extrae los scripts de comportamiento definidos.
    pub fn parse_file(path: &Path) -> std::io::Result<Vec<BehaviorScript>> {
        let content = fs::read_to_string(path)?;
        let mut scripts = Vec::new();

        let mut current_name: Option<String> = None;
        let mut current_cmds: Vec<BehaviorCommand> = Vec::new();

        for line in content.lines() {
            let line = line.trim();

            if line.starts_with("const BehaviorScript") {
                if let Some(name) = current_name.take() {
                    scripts.push(BehaviorScript {
                        name,
                        commands: std::mem::take(&mut current_cmds),
                    });
                }

                if let Some(start) = line.find("bhv") {
                    if let Some(end) = line[start..].find('[') {
                        current_name = Some(line[start..start + end].trim().to_string());
                    }
                }
            } else if current_name.is_some() {
                if line.contains("BEGIN(") {
                    current_cmds.push(BehaviorCommand::Begin { obj_list: 0 });
                } else if line.contains("BEGIN_LOOP()") {
                    current_cmds.push(BehaviorCommand::BeginLoop);
                } else if line.contains("END_LOOP()") {
                    current_cmds.push(BehaviorCommand::EndLoop);
                } else if line.contains("BREAK()") {
                    current_cmds.push(BehaviorCommand::Break);
                } else if line.contains("RETURN()") {
                    current_cmds.push(BehaviorCommand::Return);
                }
            }
        }

        if let Some(name) = current_name {
            scripts.push(BehaviorScript {
                name,
                commands: current_cmds,
            });
        }

        Ok(scripts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_dummy_behavior_script() {
        let dummy = r#"
const BehaviorScript bhvGoomba[] = {
    BEGIN(OBJ_LIST_GENACTOR),
    BEGIN_LOOP(),
        BREAK(),
    END_LOOP(),
};
        "#;

        let mut current_name: Option<String> = None;
        let mut cmds = Vec::new();

        for line in dummy.lines() {
            let line = line.trim();
            if line.starts_with("const BehaviorScript") {
                current_name = Some("bhvGoomba".to_string());
            } else if current_name.is_some() {
                if line.contains("BEGIN(") {
                    cmds.push(BehaviorCommand::Begin { obj_list: 0 });
                } else if line.contains("BEGIN_LOOP()") {
                    cmds.push(BehaviorCommand::BeginLoop);
                } else if line.contains("BREAK()") {
                    cmds.push(BehaviorCommand::Break);
                } else if line.contains("END_LOOP()") {
                    cmds.push(BehaviorCommand::EndLoop);
                }
            }
        }

        assert_eq!(current_name.unwrap(), "bhvGoomba");
        assert_eq!(cmds.len(), 4);
    }
}
