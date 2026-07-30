//! Comparación de golden traces. Entregable de M0.
//!
//! La lógica vive en un lib y no en el `main` para que sea testeable desde una prueba
//! de integración que genere traces de verdad con el escritor de
//! `rm64-platform-std`, en lugar de con cadenas escritas a mano. Esa prueba es lo que
//! convierte "trace-diff funciona" en algo verificable sin tener todavía los volcados
//! de la referencia.
//!
//! # Formato de trace
//!
//! CSV. Primera fila, nombres de campo. Una fila por frame de simulación.
//!
//! Todos los valores son **patrones de bits en hex de 8 dígitos**, sin prefijo `0x` y
//! sin excepciones — incluidos los `f32` (CODING_GUIDELINES §7). El formato decimal
//! esconde divergencias de un bit que después se amplifican durante cientos de frames.
//!
//! La uniformidad de ancho es deliberada: un formato con anchos por tipo obligaría a
//! que escritor y comparador acordaran el tipo de cada columna, y una discrepancia ahí
//! produciría falsos negativos silenciosos. Aquí todo es `u32` y la comparación es de
//! cadenas.
//!
//! ```text
//! frame,stick_x,stick_y,pos_x,pos_y
//! 00000000,00000000,00000000,c47a0000,00000000
//! 00000001,00000050,00000000,c479ff10,00000000
//! ```
//!
//! # Criterio
//!
//! **Diff cero o falla.** Una divergencia no se tolera con umbral: un umbral
//! convertiría "esto está mal" en "esto está casi bien", y en física acumulativa
//! "casi bien" divergirá de todas formas unos cientos de frames más tarde.

/// Un trace cargado en memoria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    /// Nombres de columna, de la primera fila del CSV.
    pub fields: Vec<String>,
    /// Una entrada por frame.
    pub rows: Vec<Vec<String>>,
}

impl Trace {
    /// Carga un trace desde un fichero CSV.
    pub fn load(path: &str) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        Self::parse(&text)
    }

    /// Parsea un trace desde el contenido de un CSV.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());

        let header = lines.next().ok_or("el fichero está vacío")?;
        let fields: Vec<String> = header.split(',').map(|s| s.trim().to_string()).collect();

        let mut rows = Vec::new();
        for (i, line) in lines.enumerate() {
            let row: Vec<String> = line.split(',').map(|s| s.trim().to_string()).collect();
            if row.len() != fields.len() {
                return Err(format!(
                    "la fila {} tiene {} columnas, la cabecera declara {}",
                    i + 1,
                    row.len(),
                    fields.len()
                ));
            }
            rows.push(row);
        }
        Ok(Self { fields, rows })
    }

    /// Primera divergencia entre dos traces, en orden de frame y luego de campo.
    ///
    /// Se reporta **solo la primera**. En física acumulativa una divergencia propaga a
    /// todos los campos y a todos los frames posteriores, así que volcar las 40.000
    /// diferencias resultantes esconde la única que importa: la que ocurrió primero.
    #[must_use]
    pub fn first_divergence(&self, other: &Self) -> Option<Divergence> {
        if self.fields != other.fields {
            return Some(Divergence::Schema {
                reference: self.fields.join(","),
                actual: other.fields.join(","),
            });
        }

        for (frame, (a, b)) in self.rows.iter().zip(other.rows.iter()).enumerate() {
            for (col, (va, vb)) in a.iter().zip(b.iter()).enumerate() {
                if va != vb {
                    return Some(Divergence::Value {
                        frame,
                        field: self.fields[col].clone(),
                        reference: va.clone(),
                        actual: vb.clone(),
                    });
                }
            }
        }

        // Un trace más corto que el otro no es "idéntico hasta donde llega": el replay
        // se paró antes, y eso es un fallo por sí mismo.
        if self.rows.len() != other.rows.len() {
            return Some(Divergence::Length {
                reference: self.rows.len(),
                actual: other.rows.len(),
            });
        }

        None
    }
}

/// La primera diferencia encontrada entre dos traces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Divergence {
    /// Los traces no comparan los mismos campos.
    Schema {
        /// Cabecera de la referencia.
        reference: String,
        /// Cabecera del trace actual.
        actual: String,
    },
    /// Un valor difiere.
    Value {
        /// Frame en el que ocurre, contado desde 0.
        frame: usize,
        /// Nombre del campo divergente.
        field: String,
        /// Valor de la referencia.
        reference: String,
        /// Valor obtenido.
        actual: String,
    },
    /// Los valores coinciden pero los traces no duran lo mismo.
    Length {
        /// Frames de la referencia.
        reference: usize,
        /// Frames obtenidos.
        actual: usize,
    },
}

impl std::fmt::Display for Divergence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Schema { reference, actual } => write!(
                f,
                "DIVERGENCIA de esquema — los traces no comparan los mismos campos.\n\
                 referencia: {reference}\n\
                 actual:     {actual}"
            ),
            Self::Value {
                frame,
                field,
                reference,
                actual,
            } => write!(
                f,
                "DIVERGENCIA en el frame {frame}, campo `{field}`.\n\
                 referencia: {reference}\n\
                 actual:     {actual}\n\n\
                 Es la PRIMERA divergencia; las posteriores son consecuencia de esta.\n\
                 Busca el equivalente de `{field}` en la referencia descompilada y\n\
                 compara el orden de las operaciones (CODING_GUIDELINES §5)."
            ),
            Self::Length { reference, actual } => write!(
                f,
                "DIVERGENCIA de longitud — los valores coinciden pero los traces no\n\
                 duran lo mismo: referencia {reference} frames, actual {actual}.\n\
                 El replay terminó antes de tiempo."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(header: &str, rows: &[&str]) -> Trace {
        Trace {
            fields: header.split(',').map(str::to_string).collect(),
            rows: rows
                .iter()
                .map(|r| r.split(',').map(str::to_string).collect())
                .collect(),
        }
    }

    #[test]
    fn traces_identicos_no_divergen() {
        let a = trace("frame,x", &["0,c47a0000", "1,c479ff10"]);
        let b = trace("frame,x", &["0,c47a0000", "1,c479ff10"]);
        assert!(a.first_divergence(&b).is_none());
    }

    /// Lo importante no es que detecte la divergencia, es que reporte la PRIMERA.
    #[test]
    fn reporta_el_primer_frame_divergente() {
        let a = trace("frame,x", &["0,aaaa", "1,bbbb", "2,cccc"]);
        let b = trace("frame,x", &["0,aaaa", "1,ffff", "2,eeee"]);
        match a.first_divergence(&b) {
            Some(Divergence::Value { frame, .. }) => assert_eq!(frame, 1),
            other => panic!("se esperaba divergencia de valor en el frame 1, hubo {other:?}"),
        }
    }

    /// La divergencia de un solo bit en el patrón hex debe detectarse. Es el caso que
    /// el formato decimal esconde y por el que el formato es hex.
    #[test]
    fn detecta_divergencia_de_un_bit() {
        let a = trace("frame,x", &["0,3f800000"]);
        let b = trace("frame,x", &["0,3f800001"]);
        assert!(a.first_divergence(&b).is_some());
    }

    #[test]
    fn detecta_esquemas_distintos() {
        let a = trace("frame,x", &["0,1"]);
        let b = trace("frame,y", &["0,1"]);
        assert!(matches!(
            a.first_divergence(&b),
            Some(Divergence::Schema { .. })
        ));
    }

    #[test]
    fn un_replay_corto_es_un_fallo() {
        let a = trace("frame,x", &["0,1", "1,2"]);
        let b = trace("frame,x", &["0,1"]);
        assert!(matches!(
            a.first_divergence(&b),
            Some(Divergence::Length { .. })
        ));
    }

    #[test]
    fn parse_rechaza_filas_con_columnas_de_menos() {
        assert!(Trace::parse("frame,x\n0,1\n2\n").is_err());
    }

    #[test]
    fn parse_ignora_lineas_en_blanco() {
        let t = Trace::parse("frame,x\n\n0,1\n\n1,2\n").expect("debe parsear");
        assert_eq!(t.rows.len(), 2);
    }
}
