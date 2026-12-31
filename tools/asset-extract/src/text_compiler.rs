//! Compilador estático de los 170 diálogos (`text/us/dialogs.h`) y de los nombres de cursos y
//! estrellas (`text/us/courses.h`) de *Super Mario 64* (versión US) a tablas zero-copy [`TextSpan`].

use std::path::Path;

use rm64_assets::TextSpan;

/// Número total de diálogos en `text/us/dialogs.h` (`DIALOG_000` .. `DIALOG_169`).
pub const NUM_DIALOGS: usize = 170;

/// Compila `text/us/dialogs.h` y `text/us/courses.h` en `(dialogs, course_names, text_pool)`.
#[must_use]
pub fn compile_dialogs_and_courses(decomp: &Path) -> (Vec<TextSpan>, Vec<TextSpan>, Vec<u8>) {
    let mut pool = Vec::with_capacity(40_960);
    let dialogs = compile_dialogs(&decomp.join("text/us/dialogs.h"), &mut pool);
    let course_names = compile_courses(&decomp.join("text/us/courses.h"), &mut pool);
    (dialogs, course_names, pool)
}

fn push_span(pool: &mut Vec<u8>, text: &str, extra: u16) -> TextSpan {
    let bytes = text.as_bytes();
    let offset = pool.len() as u32;
    let len = bytes.len().min(usize::from(u16::MAX)) as u16;
    pool.extend_from_slice(&bytes[..usize::from(len)]);
    TextSpan { offset, len, extra }
}

/// Parsea `DEFINE_DIALOG(DIALOG_NNN, unused, lines_per_box, left_offset, width, _("..."))`.
fn compile_dialogs(path: &Path, pool: &mut Vec<u8>) -> Vec<TextSpan> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let filtered = crate::filtra_version_us(&raw);

    // Expandimos las macros condicionales US (`#else` de `VERSION_EU` en `text/us/dialogs.h`).
    let mut spans = vec![TextSpan::default(); NUM_DIALOGS];
    let mut found = 0_usize;
    let mut rest = filtered.as_str();

    while let Some(pos) = rest.find("DEFINE_DIALOG(") {
        let after = &rest[pos + "DEFINE_DIALOG(".len()..];
        let Some(end_idx) = find_matching_paren(after) else {
            break;
        };
        let block = &after[..end_idx];
        rest = &after[end_idx + 1..];

        // Extraemos los 5 primeros parámetros escalares separados por coma antes de `_(`.
        let Some(text_macro_pos) = block.find("_(") else {
            continue;
        };
        let header_part = &block[..text_macro_pos];
        let params: Vec<&str> = header_part
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if params.len() < 3 {
            continue;
        }
        let Some(id_num) = params[0]
            .strip_prefix("DIALOG_")
            .and_then(|d| d.parse::<usize>().ok())
            .filter(|&id| id < NUM_DIALOGS)
        else {
            continue;
        };
        let lines_per_box = params[2].parse::<u16>().unwrap_or(4).clamp(1, 8);

        let body_part = &block[text_macro_pos + 2..];
        let Some(body_end) = body_part.rfind(')') else {
            continue;
        };
        let c_expr = &body_part[..body_end];
        let decoded = decode_c_dialog_string(c_expr);
        spans[id_num] = push_span(pool, &decoded, lines_per_box);
        found += 1;
    }

    if found == 0 {
        Vec::new()
    } else {
        spans
    }
}

/// Parsea `COURSE_ACTS(...)` (`15` cursos + `90` estrellas) y `SECRET_STAR(...)` (`10` cursos secretos).
fn compile_courses(path: &Path, pool: &mut Vec<u8>) -> Vec<TextSpan> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    let mut course_titles: Vec<String> = Vec::with_capacity(15);
    let mut act_titles: Vec<String> = Vec::with_capacity(90);
    let mut secret_titles: Vec<String> = Vec::with_capacity(11);

    let mut rest = raw.as_str();
    while !rest.is_empty() {
        let next_course = rest.find("COURSE_ACTS(");
        let next_secret = rest.find("SECRET_STAR(");

        match (next_course, next_secret) {
            (Some(c), Some(s)) if c < s => {
                let after = &rest[c + "COURSE_ACTS(".len()..];
                let Some(end) = find_matching_paren(after) else {
                    break;
                };
                let strings = extract_gettext_strings(&after[..end]);
                if strings.len() >= 7 && course_titles.len() < 15 {
                    course_titles.push(strings[0].trim().to_string());
                    for act in &strings[1..7] {
                        act_titles.push(act.trim().to_string());
                    }
                }
                rest = &after[end + 1..];
            }
            (_, Some(s)) => {
                let after = &rest[s + "SECRET_STAR(".len()..];
                let Some(end) = find_matching_paren(after) else {
                    break;
                };
                let strings = extract_gettext_strings(&after[..end]);
                if let Some(first) = strings.first() {
                    let clean = first.trim();
                    if !clean.is_empty() {
                        secret_titles.push(clean.to_string());
                    }
                }
                rest = &after[end + 1..];
            }
            (Some(c), None) => {
                let after = &rest[c + "COURSE_ACTS(".len()..];
                let Some(end) = find_matching_paren(after) else {
                    break;
                };
                let strings = extract_gettext_strings(&after[..end]);
                if strings.len() >= 7 && course_titles.len() < 15 {
                    course_titles.push(strings[0].trim().to_string());
                    for act in &strings[1..7] {
                        act_titles.push(act.trim().to_string());
                    }
                }
                rest = &after[end + 1..];
            }
            (None, None) => break,
        }
    }

    if course_titles.len() < 15 || act_titles.len() < 90 {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(15 + 90 + secret_titles.len());
    for (idx, title) in course_titles.iter().enumerate() {
        out.push(push_span(pool, title, idx as u16));
    }
    for (idx, act) in act_titles.iter().enumerate() {
        out.push(push_span(pool, act, (idx / 6) as u16));
    }
    for (idx, sec) in secret_titles.iter().enumerate() {
        out.push(push_span(pool, sec, (15 + idx) as u16));
    }
    out
}

/// Extrae todos los literales `_("...")` dentro de una invocación de macro.
fn extract_gettext_strings(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(pos) = rest.find("_(") {
        let after = &rest[pos + 2..];
        let Some(end) = find_matching_paren(after) else {
            break;
        };
        out.push(decode_c_dialog_string(&after[..end]));
        rest = &after[end + 1..];
    }
    out
}

/// Encuentra el `)` que cierra el nivel actual de paréntesis respetando comillas C `"..."`.
fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 1_i32;
    let mut in_quotes = false;
    let mut escape = false;

    for (idx, ch) in s.char_indices() {
        if in_quotes {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_quotes = false;
            }
            continue;
        }
        match ch {
            '"' => in_quotes = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

/// Decodifica una concatenación de literales C y macros US (`COMRADES`, `PLASTERED`, etc.) a ASCII limpio.
fn decode_c_dialog_string(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let bytes = expr.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'"' {
            i += 1;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'\\' {
                    i += 1;
                    if i >= bytes.len() {
                        break;
                    }
                    match bytes[i] {
                        b'\n' => {
                            i += 1;
                        }
                        b'\r' => {
                            i += 1;
                            if i < bytes.len() && bytes[i] == b'\n' {
                                i += 1;
                            }
                        }
                        b'n' => {
                            out.push('\n');
                            i += 1;
                        }
                        b'"' => {
                            out.push('"');
                            i += 1;
                        }
                        b'\\' => {
                            out.push('\\');
                            i += 1;
                        }
                        other => {
                            out.push(other as char);
                            i += 1;
                        }
                    }
                } else if c == b'"' {
                    i += 1;
                    break;
                } else {
                    // Normalizamos símbolos Unicode de `dialogs.h` (`★` / `☆` / `×`) a ASCII 8×8.
                    let rest_str = &expr[i..];
                    let ch = rest_str.chars().next().unwrap_or(' ');
                    match ch {
                        '★' | '☆' => out.push('*'),
                        '×' => out.push('x'),
                        '‘' | '’' => out.push('\''),
                        '“' | '”' => out.push('"'),
                        _ if ch.is_ascii() => out.push(ch),
                        _ => out.push(' '),
                    }
                    i += ch.len_utf8();
                }
            }
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            match &expr[start..i] {
                "COMRADES" => out.push_str("comrades"),
                "PLASTERED" => out.push_str("plastered"),
                "SCAM_ME" => out.push_str("scam\nME. "),
                "SCRAM" => out.push_str("scram--"),
                "YOU_CANT_SWIM_IN_IT" => out.push_str("You can't swim in it."),
                "GIVE_UP" => out.push_str("give"),
                "KEEP_ON_PLAYING" => out.push_str(
                    "\nWe want you to keep on\nplaying, so we have a\nlittle something for you.\nWe hope that you like it!\nEnjoy!!!",
                ),
                _ => {}
            }
        } else {
            i += 1;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expande_macros_y_continuaciones_us() {
        let muestra = r#"
            "Wow! Talk to his\n\
" COMRADES " and press [B]."
        "#;
        assert_eq!(
            decode_c_dialog_string(muestra),
            "Wow! Talk to his\ncomrades and press [B]."
        );
    }
}
