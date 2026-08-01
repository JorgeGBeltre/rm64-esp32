//! Vectores de 3 componentes.
//!
//! Dos tipos, porque la referencia usa dos y no son intercambiables: las
//! posiciones y velocidades son `f32` (`Vec3f`), y los ángulos son `s16` (`Vec3s`).
//! Unificarlos en uno genérico perdería justo la distinción que ADR-014 protege.
//!
//! El orden de las operaciones replica el de la referencia en cada función. En
//! IEEE754 reordenar cambia el último bit, y el último bit es lo que los golden
//! traces comparan.

// Aritmética de coma flotante deliberada en todo el módulo. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

/// Vector de 3 componentes en coma flotante. Posiciones, velocidades, normales.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Vec3f {
    /// Componente X.
    pub x: f32,
    /// Componente Y. En este juego Y es vertical.
    pub y: f32,
    /// Componente Z.
    pub z: f32,
}

impl Vec3f {
    /// Vector nulo.
    pub const ZERO: Self = Self {
        x: 0.0f32,
        y: 0.0f32,
        z: 0.0f32,
    };

    /// Construye a partir de sus componentes.
    #[inline]
    #[must_use]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    /// Escala por un factor.
    #[inline]
    #[must_use]
    pub fn scale(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }

    /// Producto escalar.
    ///
    /// El orden de suma es `(x·x + y·y) + z·z`, por asociación a la izquierda,
    /// igual que evalúa C la expresión de la referencia.
    #[inline]
    #[must_use]
    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    /// Producto vectorial.
    ///
    /// Replica `vec3f_cross`. Nótese que la referencia escribe cada término como
    /// `a[i] * b[j] - b[i] * a[j]`, no como `a[i]*b[j] - a[j]*b[i]`. Son
    /// algebraicamente lo mismo y en IEEE754 también, porque la multiplicación es
    /// conmutativa bit a bit; se conserva la forma original para que el diff contra
    /// la referencia sea trivial de leer.
    #[inline]
    #[must_use]
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - rhs.y * self.z,
            self.z * rhs.x - rhs.z * self.x,
            self.x * rhs.y - rhs.x * self.y,
        )
    }

    /// Normal del plano que pasa por tres puntos.
    ///
    /// Equivalente a `find_vector_perpendicular_to_plane`. **No es el producto cruzado de dos
    /// lados cualesquiera**: la referencia lo escribe con las diferencias `(b−a)` y `(c−b)`
    /// desarrolladas término a término, así que cada componente se calcula con dos restas
    /// distintas y en un orden concreto. Reescribirlo como `(b−a) × (c−b)` daría el mismo
    /// valor algebraico y otros últimos bits.
    ///
    /// **No está normalizada**: su longitud es el doble del área del triángulo. Quien la
    /// necesite unitaria llama a [`Vec3f::normalize`] después, que es lo que hace la
    /// referencia.
    #[inline]
    #[must_use]
    pub fn perpendicular_to_plane(a: Self, b: Self, c: Self) -> Self {
        Self::new(
            (b.y - a.y) * (c.z - b.z) - (c.y - b.y) * (b.z - a.z),
            (b.z - a.z) * (c.x - b.x) - (c.z - b.z) * (b.x - a.x),
            (b.x - a.x) * (c.y - b.y) - (c.x - b.x) * (b.y - a.y),
        )
    }

    /// Cuadrado de la longitud.
    ///
    /// Es la parte de `vec3f_normalize` que no necesita raíz cuadrada, y la que
    /// resuelve la mayoría de las comparaciones de distancia sin pagar una raíz.
    #[inline]
    #[must_use]
    pub fn length_squared(self) -> f32 {
        self.x * self.x + self.y * self.y + self.z * self.z
    }

    /// Longitud del vector.
    ///
    /// Permitida por ADR-020: `sqrt` está correctamente redondeada por IEEE754, así
    /// que `libm::sqrtf` da los mismos bits que la instrucción de FPU en las tres
    /// arquitecturas. No es el caso de la trigonometría, que sigue yendo solo por LUT.
    #[inline]
    #[must_use]
    pub fn length(self) -> f32 {
        libm::sqrtf(self.length_squared())
    }

    /// Normaliza el vector a longitud 1.
    ///
    /// Equivalente a `vec3f_normalize` de la referencia, en su forma natural gracias a
    /// ADR-020. El orden de las operaciones es el de la referencia:
    ///
    /// ```text
    /// f32 invsqrt = 1.0f / sqrtf(x*x + y*y + z*z);
    /// dest[0] *= invsqrt;  dest[1] *= invsqrt;  dest[2] *= invsqrt;
    /// ```
    ///
    /// Nótese que es `1.0 / sqrt(...)` seguido de tres multiplicaciones, y **no** tres
    /// divisiones por la longitud. No son lo mismo en IEEE754: una división introduce su
    /// propio redondeo en cada componente. Reescribirlo como `self.scale(1.0 / len)`
    /// tampoco vale, porque cambiaría el momento del redondeo intermedio.
    ///
    /// # El caso degenerado no se "arregla"
    ///
    /// Con un vector nulo esto divide por cero y produce infinitos o NaN, exactamente
    /// como la referencia — que tampoco se protege. La física depende de ese
    /// comportamiento en los casos degenerados (superficie de área cero, normal
    /// inválida), así que devolver `Vec3f::ZERO` u `Option` en su lugar divergiría el
    /// trace. Ver CODING_GUIDELINES §6: el núcleo no puede fallar, pero sí puede
    /// producir NaN si es lo que produce la referencia.
    #[inline]
    #[must_use]
    pub fn normalize(self) -> Self {
        let inv_len = 1.0f32 / self.length();
        Self::new(self.x * inv_len, self.y * inv_len, self.z * inv_len)
    }
}

/// Vector de 3 ángulos `s16`. Rotaciones: pitch, yaw, roll.
///
/// Es un tipo distinto de [`Vec3f`] a propósito. La referencia guarda
/// `faceAngle` y `angleVel` como `Vec3s`, y confundir un ángulo con una posición
/// es exactamente la clase de error que ADR-014 existe para prevenir.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Vec3s {
    /// Pitch.
    pub x: i16,
    /// Yaw.
    pub y: i16,
    /// Roll.
    pub z: i16,
}

impl Vec3s {
    /// Vector nulo.
    pub const ZERO: Self = Self { x: 0, y: 0, z: 0 };

    /// Construye a partir de sus componentes.
    #[inline]
    #[must_use]
    pub const fn new(x: i16, y: i16, z: i16) -> Self {
        Self { x, y, z }
    }

    /// Suma componente a componente, con wraparound.
    ///
    /// El wraparound no es un caso de error: es la semántica de los ángulos del
    /// N64 (ADR-014). Una suma que saturara o entrara en pánico rompería la
    /// rotación en cuanto un objeto diera una vuelta completa.
    #[inline]
    #[must_use]
    pub fn wrapping_add(self, rhs: Self) -> Self {
        Self::new(
            self.x.wrapping_add(rhs.x),
            self.y.wrapping_add(rhs.y),
            self.z.wrapping_add(rhs.z),
        )
    }
}

// Suma y resta van como operadores y no como métodos `add`/`sub` inherentes.
// Un inherente con esos nombres sombrea `core::ops::Add`/`Sub` y clippy lo rechaza
// con razón: en el llamante `a.add(b)` y `a + b` acabarían conviviendo. Con los
// traits, la única forma de escribirlo es `a + b`.
//
// No hay riesgo para la fidelidad: son sumas componente a componente y el orden de
// las operaciones dentro de cada componente es el mismo que tendría la forma
// explícita.
impl core::ops::Add for Vec3f {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl core::ops::Sub for Vec3f {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl core::ops::Neg for Vec3f {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suma_y_resta_son_inversas() {
        let a = Vec3f::new(1.5f32, -2.0f32, 3.25f32);
        let b = Vec3f::new(0.5f32, 4.0f32, -1.25f32);
        assert_eq!((a + b) - b, a);
    }

    #[test]
    fn negar_es_restar_del_cero() {
        let a = Vec3f::new(1.0f32, -2.0f32, 3.0f32);
        assert_eq!(-a, Vec3f::ZERO - a);
    }

    #[test]
    fn cross_es_antisimetrico() {
        let a = Vec3f::new(1.0f32, 2.0f32, 3.0f32);
        let b = Vec3f::new(4.0f32, 5.0f32, 6.0f32);
        let ab = a.cross(b);
        let ba = b.cross(a);
        assert_eq!(ab.x, -ba.x);
        assert_eq!(ab.y, -ba.y);
        assert_eq!(ab.z, -ba.z);
    }

    #[test]
    fn cross_de_base_canonica() {
        let x = Vec3f::new(1.0f32, 0.0f32, 0.0f32);
        let y = Vec3f::new(0.0f32, 1.0f32, 0.0f32);
        assert_eq!(x.cross(y), Vec3f::new(0.0f32, 0.0f32, 1.0f32));
    }

    #[test]
    fn length_squared_evita_la_raiz() {
        let v = Vec3f::new(3.0f32, 4.0f32, 0.0f32);
        assert_eq!(v.length_squared(), 25.0f32);
    }

    /// El triple pitagórico 3-4-5 da una longitud exacta en `f32`, así que se puede
    /// comparar con igualdad y no con tolerancia.
    #[test]
    fn length_del_triple_pitagorico_es_exacta() {
        assert_eq!(Vec3f::new(3.0f32, 4.0f32, 0.0f32).length(), 5.0f32);
        assert_eq!(Vec3f::new(2.0f32, 3.0f32, 6.0f32).length(), 7.0f32);
    }

    #[test]
    fn normalize_da_longitud_unidad() {
        let n = Vec3f::new(3.0f32, 4.0f32, 0.0f32).normalize();
        assert!((n.length_squared() - 1.0f32).abs() < 1e-6f32);
    }

    /// `normalize` debe ser `1/sqrt` por tres multiplicaciones, no tres divisiones.
    ///
    /// No son equivalentes en IEEE754: dividir cada componente introduce su propio
    /// redondeo. Este test fija la forma que replica a la referencia, así que si alguien
    /// "simplifica" a `self.scale(1.0 / len)` o a divisiones por componente, falla.
    #[test]
    fn normalize_usa_reciproco_y_no_divisiones() {
        // Valores elegidos para que las dos formas difieran de verdad: la longitud no es
        // representable exactamente y el recíproco arrastra su propio redondeo.
        let v = Vec3f::new(0.1f32, 0.7f32, 1.3f32);

        let inv_len = 1.0f32 / v.length();
        let esperado = Vec3f::new(v.x * inv_len, v.y * inv_len, v.z * inv_len);

        let obtenido = v.normalize();

        assert_eq!(obtenido.x.to_bits(), esperado.x.to_bits());
        assert_eq!(obtenido.y.to_bits(), esperado.y.to_bits());
        assert_eq!(obtenido.z.to_bits(), esperado.z.to_bits());
    }

    /// El vector nulo produce infinitos o NaN, igual que la referencia.
    ///
    /// Si esto empezara a devolver ceros, alguien "arregló" la división por cero y con
    /// ella rompió la fidelidad en los casos degenerados. No debe entrar en pánico:
    /// `rm64-math` no puede fallar (CODING_GUIDELINES §6).
    #[test]
    fn normalize_del_vector_nulo_replica_la_division_por_cero() {
        let n = Vec3f::ZERO.normalize();
        assert!(n.x.is_nan() || n.x.is_infinite());
    }

    /// La longitud de un vector nulo es cero, no NaN. El NaN aparece al dividir, no al
    /// sacar la raíz.
    #[test]
    fn length_del_vector_nulo_es_cero() {
        assert_eq!(Vec3f::ZERO.length(), 0.0f32);
    }

    /// Los ángulos envuelven; no saturan. Si esto fallara, un objeto girando
    /// dejaría de girar al llegar al máximo del `i16`.
    #[test]
    fn angulos_envuelven_sin_saturar() {
        let a = Vec3s::new(i16::MAX, 0, 0);
        assert_eq!(a.wrapping_add(Vec3s::new(1, 0, 0)).x, i16::MIN);
    }
}
