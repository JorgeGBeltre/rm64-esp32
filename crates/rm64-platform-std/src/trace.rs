//! Escritura de golden traces en PC y Pi. Entregable de M0.
//!
//! El core produce [`TraceFrame`] (datos planos, sin I/O); esta capa los serializa. El
//! formato lo consume `tools/trace-diff`.
//!
//! # Tres detalles que deciden si los traces sirven
//!
//! **Ancho fijo de 8 dígitos hex, todo en minúsculas, sin prefijo.** Uniforme para
//! todos los campos, incluidos los `f32`. Ver el porqué en la doc de `trace_diff`.
//!
//! **Terminador de línea `\n` siempre, también en Windows.** Un trace generado en
//! Windows con `\r\n` y otro en Linux con `\n` divergirían en **todas** las filas, y
//! el diff señalaría el frame 0 en lugar del frame donde de verdad falla la física.
//! `write!` en Rust no traduce terminadores y `File` escribe bytes crudos, así que
//! esto sale bien por defecto — pero es una propiedad de la que depende la comparación
//! entre plataformas, así que hay un test que la fija.
//!
//! **Sin buffering implícito que se pierda.** [`TraceWriter`] no hace `flush` en
//! `Drop`, porque un `Drop` que puede fallar no puede reportarlo. El llamante llama a
//! [`TraceWriter::finish`], que sí devuelve `Result`.

use rm64_core::TraceFrame;
use std::io::{self, Write};

/// Escribe frames de trace en formato CSV.
///
/// La cabecera se emite al construirlo, así que un trace de cero frames sigue siendo
/// un fichero válido y comparable — cosa que importa: comparar dos volcados vacíos
/// debe dar diff cero, no un error de parseo.
pub struct TraceWriter<W: Write> {
    out: W,
}

impl<W: Write> TraceWriter<W> {
    /// Crea el escritor anotando de qué escena salió el trace.
    ///
    /// **La escena va escrita dentro del fichero.** Una misma secuencia de entrada corrida
    /// en dos escenarios da dos traces distintos y los dos parecen correctos; sin esta línea,
    /// regenerar un trace con la escena equivocada produce un fichero plausible y falso, y el
    /// diff sale lleno de divergencias que no son de física. Con ella, la primera línea del
    /// diff dice cuál fue el error.
    ///
    /// Va como comentario `#`, que el comparador ya salta.
    pub fn with_scene(mut out: W, escena: &str) -> io::Result<Self> {
        writeln!(out, "# escena: {escena}")?;
        Self::new(out)
    }

    /// Crea el escritor y emite la fila de cabecera.
    pub fn new(mut out: W) -> io::Result<Self> {
        let mut first = true;
        for name in TraceFrame::FIELD_NAMES {
            if !first {
                out.write_all(b",")?;
            }
            out.write_all(name.as_bytes())?;
            first = false;
        }
        out.write_all(b"\n")?;
        Ok(Self { out })
    }

    /// Añade un frame.
    pub fn push(&mut self, frame: &TraceFrame) -> io::Result<()> {
        let bits = frame.field_bits();
        for (i, value) in bits.iter().enumerate() {
            if i > 0 {
                self.out.write_all(b",")?;
            }
            // `{:08x}` y no `{:#010x}`: sin el prefijo `0x`, el fichero es un tercio
            // más pequeño y la comparación de cadenas no arrastra dos bytes constantes
            // por campo. Con 17 campos y 600+ frames, no es despreciable.
            write!(self.out, "{value:08x}")?;
        }
        self.out.write_all(b"\n")
    }

    /// Vuelca y devuelve el escritor subyacente.
    ///
    /// Explícito y no en `Drop`: un `flush` fallido durante un `Drop` no tiene forma de
    /// reportarse, y un trace truncado en silencio es peor que no tenerlo — parecería
    /// una divergencia de longitud y mandaría a buscar un bug de física inexistente.
    pub fn finish(mut self) -> io::Result<W> {
        self.out.flush()?;
        Ok(self.out)
    }
}

/// Serializa una secuencia completa de frames a un `Vec<u8>`.
///
/// Atajo para tests y para el caso habitual en el que los frames ya están en memoria.
pub fn trace_to_bytes(frames: &[TraceFrame]) -> io::Result<Vec<u8>> {
    let mut w = TraceWriter::new(Vec::new())?;
    for f in frames {
        w.push(f)?;
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_math::Vec3f;

    /// **La escena queda anotada en el fichero.**
    ///
    /// Sin ella, regenerar un trace con la escena equivocada da un fichero plausible: los
    /// frames salen todos, los números están bien formados, y solo el contenido está mal.
    #[test]
    fn la_escena_queda_escrita_en_el_trace() {
        let mut buf = Vec::new();
        let w = TraceWriter::with_scene(&mut buf, "enemigos").expect("cabecera");
        w.finish().expect("cierre");

        let text = String::from_utf8(buf).expect("utf8");
        let primera = text.lines().next().expect("hay primera linea");

        assert_eq!(primera, "# escena: enemigos");
        // Y la cabecera de campos sigue estando, justo detrás.
        assert!(text
            .lines()
            .nth(1)
            .expect("hay cabecera")
            .starts_with("frame,"));
    }

    #[test]
    fn la_cabecera_lleva_todos_los_campos() {
        let bytes = trace_to_bytes(&[]).expect("debe escribir");
        let text = String::from_utf8(bytes).expect("utf8");
        let header = text.lines().next().expect("hay cabecera");
        assert_eq!(header, TraceFrame::FIELD_NAMES.join(","));
    }

    /// Un trace vacío es un fichero válido, no un error.
    #[test]
    fn cero_frames_produce_solo_la_cabecera() {
        let bytes = trace_to_bytes(&[]).expect("debe escribir");
        let text = String::from_utf8(bytes).expect("utf8");
        assert_eq!(text.lines().count(), 1);
    }

    /// El terminador es `\n` en todas las plataformas. Si esto fallara en Windows, cada
    /// fila divergiría contra un trace de Linux y el diff señalaría el frame 0.
    #[test]
    fn el_terminador_de_linea_es_lf_sin_cr() {
        let bytes = trace_to_bytes(&[TraceFrame::default()]).expect("debe escribir");
        assert!(
            !bytes.contains(&b'\r'),
            "hay un CR en el trace: los volcados no serían comparables entre plataformas"
        );
        assert_eq!(bytes.iter().filter(|&&b| b == b'\n').count(), 2);
    }

    #[test]
    fn los_valores_van_en_hex_de_ocho_digitos_minusculas() {
        let f = TraceFrame {
            frame: 1,
            pos: Vec3f::new(1.0f32, 0.0f32, 0.0f32),
            ..Default::default()
        };
        let bytes = trace_to_bytes(&[f]).expect("debe escribir");
        let text = String::from_utf8(bytes).expect("utf8");
        let row = text.lines().nth(1).expect("hay una fila");

        for campo in row.split(',') {
            assert_eq!(campo.len(), 8, "campo con ancho distinto de 8: {campo:?}");
            assert!(
                campo
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
                "campo no hex-minúscula: {campo:?}"
            );
        }

        assert_eq!(row.split(',').next(), Some("00000001"));
        // pos_x es la quinta columna: frame, stick_x, stick_y, buttons, pos_x.
        assert_eq!(row.split(',').nth(4), Some("3f800000"));
    }

    /// El mismo estado escrito dos veces produce bytes idénticos. Es la propiedad
    /// mínima sin la cual los golden traces no significan nada.
    #[test]
    fn el_mismo_estado_produce_bytes_identicos() {
        let frames = [
            TraceFrame {
                frame: 0,
                ..Default::default()
            },
            TraceFrame {
                frame: 1,
                pos: Vec3f::new(1.5f32, -2.0f32, 3.25f32),
                ..Default::default()
            },
        ];
        assert_eq!(
            trace_to_bytes(&frames).expect("a"),
            trace_to_bytes(&frames).expect("b")
        );
    }
}
