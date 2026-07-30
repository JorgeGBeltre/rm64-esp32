//! Matrices 4×4.
//!
//! Layout `[[f32; 4]; 4]` en orden de filas, igual que el `Mat4` de la referencia,
//! para que el índice `[i][j]` signifique lo mismo en los dos árboles de código.
//! Cambiar a orden de columnas obligaría a transponer mentalmente cada línea al
//! comparar contra la referencia, y ese es el trabajo que más se repite durante M6.

// Aritmética de coma flotante deliberada en todo el módulo. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

use crate::angle::{coss, sins};

/// Matriz 4×4 en orden de filas.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    /// Matriz identidad.
    ///
    /// La referencia la construye con dos bucles sobre punteros crudos, con el
    /// comentario de que deben ir en una línea para casar el ensamblado a -O2. Eso
    /// es una restricción del proyecto de descompilación, no de la semántica: el
    /// resultado es la identidad y aquí se escribe como tal.
    pub const IDENTITY: Self = Self([
        [1.0f32, 0.0f32, 0.0f32, 0.0f32],
        [0.0f32, 1.0f32, 0.0f32, 0.0f32],
        [0.0f32, 0.0f32, 1.0f32, 0.0f32],
        [0.0f32, 0.0f32, 0.0f32, 1.0f32],
    ]);

    /// Matriz de traslación.
    #[inline]
    #[must_use]
    pub fn from_translation(x: f32, y: f32, z: f32) -> Self {
        let mut m = Self::IDENTITY;
        m.0[3][0] = x;
        m.0[3][1] = y;
        m.0[3][2] = z;
        m
    }

    /// Rotación alrededor del eje Y por un ángulo `s16`.
    ///
    /// El caso más frecuente del juego con diferencia — el yaw de casi todo — así
    /// que existe por separado en lugar de pasar por la construcción de tres ejes.
    /// Los senos y cosenos salen de la LUT, nunca de `libm` (ADR-014).
    #[inline]
    #[must_use]
    pub fn from_rotation_y(yaw_s16: i16) -> Self {
        let s = sins(yaw_s16);
        let c = coss(yaw_s16);
        let mut m = Self::IDENTITY;
        m.0[0][0] = c;
        m.0[0][2] = -s;
        m.0[2][0] = s;
        m.0[2][2] = c;
        m
    }

    /// Producto de matrices: `self * rhs`.
    ///
    /// Cada elemento acumula en el orden `((a+b)+c)+d`, que es cómo asocia C la
    /// suma de cuatro productos. Reordenar la acumulación cambiaría el último bit
    /// del resultado y con él el trace.
    #[inline]
    #[must_use]
    // Los índices explícitos se conservan a propósito, en contra de
    // `needless_range_loop`: `out[i][j] = Σ self[i][k] * rhs[k][j]` es la forma en la
    // que se lee un producto de matrices y en la que está escrito en la referencia.
    // Reescribirlo con iteradores encadenados sobre filas y columnas produciría el
    // mismo resultado y sería ilegible justo en la función que más se compara contra
    // la referencia durante M6. Silenciado por ítem y con motivo, como pide
    // CODING_GUIDELINES §12.
    #[allow(clippy::needless_range_loop)]
    pub fn mul(&self, rhs: &Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                out[i][j] = self.0[i][0] * rhs.0[0][j]
                    + self.0[i][1] * rhs.0[1][j]
                    + self.0[i][2] * rhs.0[2][j]
                    + self.0[i][3] * rhs.0[3][j];
            }
        }
        Self(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identidad_es_neutra() {
        let t = Mat4::from_translation(1.0f32, 2.0f32, 3.0f32);
        assert_eq!(t.mul(&Mat4::IDENTITY), t);
        assert_eq!(Mat4::IDENTITY.mul(&t), t);
    }

    #[test]
    fn rotacion_nula_es_identidad() {
        assert_eq!(Mat4::from_rotation_y(0), Mat4::IDENTITY);
    }

    /// Cuatro rotaciones de 90° alrededor de Y vuelven al punto de partida. Verifica
    /// que el signo de los senos es coherente entre las dos posiciones de la matriz.
    #[test]
    fn cuatro_cuartos_de_vuelta_son_la_identidad() {
        let q = Mat4::from_rotation_y(0x4000);
        let full = q.mul(&q).mul(&q).mul(&q);
        for i in 0..4 {
            for j in 0..4 {
                assert!(
                    (full.0[i][j] - Mat4::IDENTITY.0[i][j]).abs() < 1e-5f32,
                    "[{i}][{j}] = {}",
                    full.0[i][j]
                );
            }
        }
    }
}
