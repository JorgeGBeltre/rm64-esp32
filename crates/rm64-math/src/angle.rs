//! Sistema de ángulos `s16` y trigonometría por LUT. Ver ADR-014.
//!
//! Un ángulo es un entero de 16 bits donde el círculo completo son `0x10000`
//! unidades. Consecuencias que hacen que esto no sea una simple elección de
//! unidades:
//!
//! - El wraparound es aritmética de enteros y es **exacto y gratuito**. Con `f32`
//!   en radianes, envolver introduce error en cada operación y deja de ser exacto.
//! - Todo el sistema de rotación de la referencia y las LUTs dependen de esta
//!   representación. Convertir en la frontera de la API es precisamente donde se
//!   perdería la precisión, así que no hay frontera: es `s16` de extremo a extremo.

// El módulo entero es aritmética de coma flotante por naturaleza. El lint se
// silencia aquí y no globalmente, según CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

use crate::tables::{ARCTAN, TRIG};

/// Desplazamiento de `coss` dentro de la tabla combinada.
///
/// En la referencia, `gCosineTable` es `gSineTable + 0x400`: una sola tabla en la
/// que las lecturas de seno desbordan dentro de la de coseno. `build.rs` emite el
/// array contiguo que reproduce eso sin necesidad de `unsafe`.
const COSINE_OFFSET: usize = 0x400;

/// Un ángulo del N64: `0x10000` unidades = 360°.
///
/// El wraparound es el del `i16`, que es exactamente lo que la referencia asume.
/// Las operaciones usan `wrapping_*` de forma explícita porque el desbordamiento
/// no es un error aquí, es la semántica.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord, Hash)]
pub struct Angle(pub i16);

impl Angle {
    /// Ángulo cero.
    pub const ZERO: Self = Self(0);
    /// 90°.
    pub const QUARTER: Self = Self(0x4000);
    /// 180°. Nótese que `0x8000` no cabe en `i16` positivo: es `-32768`, y eso
    /// está bien — media vuelta y menos media vuelta son el mismo ángulo.
    pub const HALF: Self = Self(-0x8000);

    /// Seno del ángulo, por LUT.
    #[inline]
    #[must_use]
    pub fn sin(self) -> f32 {
        sins(self.0)
    }

    /// Coseno del ángulo, por LUT.
    #[inline]
    #[must_use]
    pub fn cos(self) -> f32 {
        coss(self.0)
    }

    /// Suma con wraparound.
    #[inline]
    #[must_use]
    pub fn wrapping_add(self, rhs: Self) -> Self {
        Self(self.0.wrapping_add(rhs.0))
    }

    /// Resta con wraparound.
    #[inline]
    #[must_use]
    pub fn wrapping_sub(self, rhs: Self) -> Self {
        Self(self.0.wrapping_sub(rhs.0))
    }
}

/// Seno por tabla. Equivalente a la macro `sins` de la referencia.
///
/// La referencia hace `gSineTable[(u16) (x) >> 4]`. El `as u16` reinterpreta el
/// patrón de bits, igual que el cast de C, y el `>> 4` reduce los `0x10000` pasos
/// del círculo a las 4096 entradas de la tabla.
///
/// El índice máximo es `0xFFF`, dentro del array combinado. Sin `unsafe` y sin
/// posibilidad de pánico.
#[inline]
#[must_use]
pub fn sins(angle_s16: i16) -> f32 {
    TRIG[((angle_s16 as u16) >> 4) as usize]
}

/// Coseno por tabla. Equivalente a la macro `coss` de la referencia.
///
/// Mismo indexado que [`sins`] pero desde `COSINE_OFFSET`. El índice máximo es
/// `0x400 + 0xFFF = 0x13FF`, la última entrada del array combinado — el margen es
/// exactamente cero, y por eso `build.rs` verifica las dos longitudes.
#[inline]
#[must_use]
pub fn coss(angle_s16: i16) -> f32 {
    TRIG[COSINE_OFFSET + ((angle_s16 as u16) >> 4) as usize]
}

/// Arcotangente por tabla para el primer octante.
///
/// Equivalente a `atan2_lookup` de la referencia. Asume `0 <= y <= x`, que es lo
/// que garantizan **todos** los llamantes de [`atan2s`]: cada rama pasa la
/// magnitud menor como `y`. Con esa invariante, `y / x` cae en `[0, 1]` y el
/// índice en `[0, 0x400]`, que es justo el último elemento de la tabla.
///
/// La referencia no comprueba límites porque en C leer fuera del array es
/// silencioso. Aquí el índice se acota con `min`, no con un `panic`: dentro del
/// frame no se entra en pánico (CODING_GUIDELINES §6), y el comportamiento al
/// salirse debe ser determinista y documentado. El `debug_assert` es lo que
/// convierte una violación de la invariante en un fallo ruidoso en PC.
#[inline]
fn atan2_lookup(y: f32, x: f32) -> u16 {
    if x == 0.0f32 {
        return ARCTAN[0] as u16;
    }

    // El orden replica el de la referencia: ((y / x) * 1024) + 0.5. NO reordenar.
    let idx = (y / x * 1024.0f32 + 0.5f32) as i32;

    debug_assert!(
        (0..=0x400).contains(&idx),
        "atan2_lookup fuera de rango: y={y} x={x} idx={idx}. Un llamante rompió la \
         invariante 0 <= y <= x."
    );

    let idx = (idx.max(0) as usize).min(ARCTAN.len() - 1);
    ARCTAN[idx] as u16
}

/// Ángulo de `(0, 0)` a `(x, y)` como `s16`.
///
/// Equivalente a `atan2s` de la referencia; debe devolver el mismo valor bit a
/// bit. Dado que el terreno vive en el plano XZ, lo habitual es llamarla como
/// `atan2s(z, x)` para obtener un yaw — nótese el orden de los argumentos, que es
/// el de la referencia y **no** el de `f32::atan2`.
///
/// La estructura de ocho ramas replica la de la referencia literalmente. Cada una
/// reduce el problema al primer octante y compone el resultado con aritmética
/// `u16` envolvente. Simplificar el árbol cambiaría qué división se calcula en qué
/// rama, y con ello el último bit del resultado.
#[must_use]
pub fn atan2s(y: f32, x: f32) -> i16 {
    let (mut y, mut x) = (y, x);

    let ret: u16 = if x >= 0.0f32 {
        if y >= 0.0f32 {
            if y >= x {
                atan2_lookup(x, y)
            } else {
                0x4000u16.wrapping_sub(atan2_lookup(y, x))
            }
        } else {
            y = -y;
            if y < x {
                0x4000u16.wrapping_add(atan2_lookup(y, x))
            } else {
                0x8000u16.wrapping_sub(atan2_lookup(x, y))
            }
        }
    } else {
        x = -x;
        if y < 0.0f32 {
            y = -y;
            if y >= x {
                0x8000u16.wrapping_add(atan2_lookup(x, y))
            } else {
                0xC000u16.wrapping_sub(atan2_lookup(y, x))
            }
        } else if y < x {
            0xC000u16.wrapping_add(atan2_lookup(y, x))
        } else {
            // `-atan2_lookup(x, y)` en C, sobre un u16: negación envolvente.
            0u16.wrapping_sub(atan2_lookup(x, y))
        }
    };

    ret as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los cuatro puntos cardinales son los únicos valores del sistema que se
    /// pueden afirmar sin volcar la tabla de la referencia, así que sirven de
    /// prueba de humo del indexado. La verificación de verdad son los golden
    /// traces; esto solo detecta que la tabla se cargó torcida.
    #[test]
    fn cardinales() {
        assert_eq!(sins(0), 0.0f32);
        assert_eq!(coss(0), 1.0f32);
        assert_eq!(sins(0x4000), 1.0f32);
        assert_eq!(coss(-0x8000), -1.0f32);
    }

    /// El solapamiento seno/coseno de ADR-014: el coseno es el seno desplazado un
    /// cuarto de círculo. Si `build.rs` concatenara las tablas al revés, o si
    /// `COSINE_OFFSET` no coincidiera con la referencia, esto falla.
    #[test]
    fn coseno_es_seno_desplazado_un_cuarto() {
        for step in 0..0x1000i32 {
            let a = (step * 16) as i16;
            assert_eq!(
                coss(a),
                sins(a.wrapping_add(0x4000)),
                "divergencia en el paso {step}"
            );
        }
    }

    /// Los cuatro cuadrantes, con la convención de la referencia.
    ///
    /// # La convención, porque es contraintuitiva
    ///
    /// `atan2s` **no** se comporta como `f32::atan2`. Dos cosas la desvían:
    ///
    /// 1. El orden de argumentos es `(y, x)`, y el uso normal en el juego es
    ///    `atan2s(z, x)` — el primer argumento es la coordenada Z del mundo.
    /// 2. El ángulo cero apunta a **+Z**, no a +X. Se deduce de
    ///    `vec3f_set_dist_and_angle`, que calcula `x` con `sins(yaw)` y `z` con
    ///    `coss(yaw)`: con yaw 0 sale `x = 0, z = dist`.
    ///
    /// De ahí que un punto en +X dé `0x4000` y no `0`. Escribir estas cuatro líneas
    /// asumiendo la convención de `f32::atan2` es un error fácil, y es exactamente
    /// el que este test existe para atrapar.
    #[test]
    fn atan2s_cuadrantes() {
        // +Z → 0°
        assert_eq!(atan2s(1.0f32, 0.0f32), 0);
        // +X → 90°
        assert_eq!(atan2s(0.0f32, 1.0f32), 0x4000);
        // -Z → 180°. `0x8000` no cabe en i16 positivo: es -32768.
        assert_eq!(atan2s(-1.0f32, 0.0f32), -0x8000);
        // -X → 270°, o sea -90°.
        assert_eq!(atan2s(0.0f32, -1.0f32), -0x4000);
    }

    /// Las diagonales caen en los octantes intermedios. Complementa el test de los
    /// cardinales: los cardinales solos no distinguirían un intercambio de las
    /// ramas `y >= x` e `y < x`, porque ahí una de las dos coordenadas es cero.
    #[test]
    fn atan2s_diagonales() {
        assert_eq!(atan2s(1.0f32, 1.0f32), 0x2000);
        assert_eq!(atan2s(-1.0f32, 1.0f32), 0x6000);
        assert_eq!(atan2s(-1.0f32, -1.0f32), -0x6000);
        assert_eq!(atan2s(1.0f32, -1.0f32), -0x2000);
    }

    /// El caso degenerado no debe entrar en pánico: la física siempre produce un
    /// resultado (CODING_GUIDELINES §6).
    #[test]
    fn atan2s_en_el_origen_no_entra_en_panico() {
        let _ = atan2s(0.0f32, 0.0f32);
    }

    /// Barrido completo del dominio de `atan2_lookup` a través de `atan2s`, para
    /// confirmar que la invariante `0 <= y <= x` se respeta en las ocho ramas y que
    /// el `debug_assert` nunca salta. Este test corre en debug, que es donde el
    /// assert existe.
    #[test]
    fn atan2s_barrido_no_viola_la_invariante() {
        for i in -64..=64i32 {
            for j in -64..=64i32 {
                let _ = atan2s(i as f32, j as f32);
            }
        }
    }

    /// El wraparound de `Angle` es el del `i16`, sin saturar. Media vuelta más
    /// media vuelta es cero.
    #[test]
    fn angle_envuelve() {
        assert_eq!(Angle::HALF.wrapping_add(Angle::HALF), Angle::ZERO);
        assert_eq!(Angle::QUARTER.wrapping_add(Angle::QUARTER), Angle::HALF);
    }
}
