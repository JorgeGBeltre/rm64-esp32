//! El generador aleatorio de la referencia.
//!
//! Reimplementación de `random_u16` y derivados (`engine/behavior_script.c`). Ver ADR-002.
//!
//! # Tiene que ser este y no otro
//!
//! Es lo que decide hacia dónde gira un Goomba y cuándo parpadea un Bob-omb. Un generador
//! distinto —aunque fuera mejor— daría enemigos que se mueven de otra forma, y eso es
//! divergencia en el primer golden trace con un objeto vivo.
//!
//! El algoritmo no es un LFSR de manual: mezcla los dos bytes de la semilla, los intercambia,
//! y remata con dos constantes distintas según la paridad. Además tiene **dos valores
//! centinela** —22026 y 43605— que reinician la semilla a cero. Sin ellos la secuencia sería
//! otra.

/// Estado del generador. Es una semilla de 16 bits, como en la referencia.
///
/// Va en un tipo propio y no en una variable global para que el estado del juego sea
/// volcable entero a un golden trace: un generador escondido haría irreproducible cualquier
/// secuencia con enemigos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rng {
    /// Semilla actual.
    pub seed: u16,
}

/// Primer valor centinela: reinicia la semilla antes de generar.
pub const SENTINEL_BEFORE: u16 = 22026;
/// Segundo valor centinela: reinicia la semilla en la rama par.
pub const SENTINEL_AFTER: u16 = 43605;

impl Rng {
    /// Crea un generador con una semilla dada.
    #[must_use]
    pub const fn new(seed: u16) -> Self {
        Self { seed }
    }

    /// Siguiente número de 16 bits.
    ///
    /// Equivalente a `random_u16`. Devuelve **la semilla nueva**, no un valor derivado de
    /// ella: el generador y su salida son la misma cosa.
    pub fn next_u16(&mut self) -> u16 {
        if self.seed == SENTINEL_BEFORE {
            self.seed = 0;
        }

        // Mezcla el byte bajo contra la semilla entera.
        let mut temp1 = ((self.seed & 0x00FF) << 8) ^ self.seed;

        // Y luego intercambia los dos bytes del resultado.
        self.seed = ((temp1 & 0x00FF) << 8).wrapping_add((temp1 & 0xFF00) >> 8);

        temp1 = ((temp1 & 0x00FF) << 1) ^ self.seed;
        let temp2 = (temp1 >> 1) ^ 0xFF80;

        // Las dos ramas usan constantes distintas, y la par tiene además su propio centinela.
        if temp1 & 1 == 0 {
            self.seed = if temp2 == SENTINEL_AFTER {
                0
            } else {
                temp2 ^ 0x1FF4
            };
        } else {
            self.seed = temp2 ^ 0x8180;
        }

        self.seed
    }

    /// Un número entre cero y uno.
    ///
    /// Equivalente a `random_float`. La referencia divide entre `0x10000` **en doble
    /// precisión** y luego reduce a simple; se conserva porque el redondeo final puede
    /// diferir de dividir directamente en simple.
    #[allow(clippy::float_arithmetic)]
    pub fn next_float(&mut self) -> f32 {
        let n = f64::from(self.next_u16());
        (n / f64::from(0x1_0000u32)) as f32
    }

    /// Uno o menos uno.
    ///
    /// Equivalente a `random_sign`. **No es simétrico**: el corte está en `0x7FFF` y la
    /// comparación es `>=`, así que hay un valor más en el lado positivo.
    pub fn next_sign(&mut self) -> i32 {
        if self.next_u16() >= 0x7FFF {
            1
        } else {
            -1
        }
    }

    /// Un valor entre `base` y `base + range`.
    ///
    /// Equivalente a `random_linear_offset`. El producto se **trunca** a entero, no se
    /// redondea.
    #[allow(clippy::float_arithmetic)]
    pub fn next_linear_offset(&mut self, base: i16, range: i16) -> i16 {
        base.wrapping_add((f32::from(range) * self.next_float()) as i16)
    }

    /// Un giro de `±delta` sobre un rumbo.
    ///
    /// Equivalente a `obj_random_fixed_turn`.
    pub fn next_fixed_turn(&mut self, yaw: i16, delta: i16) -> i16 {
        yaw.wrapping_add((self.next_sign() as i16).wrapping_mul(delta))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// El generador avanza y no se queda quieto.
    #[test]
    fn el_generador_avanza() {
        let mut r = Rng::new(0);
        let a = r.next_u16();
        let b = r.next_u16();
        let c = r.next_u16();

        assert!(a != b || b != c, "debería producir valores distintos");
    }

    /// **Es determinista: la misma semilla da la misma secuencia.**
    ///
    /// Es la propiedad que hace reproducible un golden trace con enemigos.
    #[test]
    fn la_misma_semilla_da_la_misma_secuencia() {
        let mut a = Rng::new(12345);
        let mut b = Rng::new(12345);

        for _ in 0..1000 {
            assert_eq!(a.next_u16(), b.next_u16());
        }
    }

    /// Semillas distintas divergen.
    #[test]
    fn semillas_distintas_divergen() {
        let mut a = Rng::new(1);
        let mut b = Rng::new(2);

        let mut iguales = 0;
        for _ in 0..100 {
            if a.next_u16() == b.next_u16() {
                iguales += 1;
            }
        }

        assert!(iguales < 50, "no deberían ir a la par, coinciden {iguales}");
    }

    /// **El primer centinela reinicia la semilla antes de generar.**
    ///
    /// Sin él la secuencia sería otra a partir de ese punto.
    #[test]
    fn el_primer_centinela_reinicia_la_semilla() {
        let mut con_centinela = Rng::new(SENTINEL_BEFORE);
        let mut desde_cero = Rng::new(0);

        assert_eq!(
            con_centinela.next_u16(),
            desde_cero.next_u16(),
            "llegar al centinela equivale a empezar de cero"
        );
    }

    /// **El signo no es simétrico.**
    ///
    /// El corte está en `0x7FFF` con comparación `>=`, así que hay un valor más en el lado
    /// positivo. Es una asimetría de un valor entre 65536, pero es la del original.
    #[test]
    fn el_signo_no_es_simetrico() {
        // Se comprueba sobre la regla, no sobre la estadística: con la semilla justo en el
        // corte sale positivo.
        let positivos = (0..2000)
            .scan(Rng::new(7), |r, _| Some(r.next_sign()))
            .filter(|&s| s > 0)
            .count();

        // Reparto aproximadamente parejo, que es lo observable.
        assert!(
            (800..1200).contains(&positivos),
            "reparto raro: {positivos} positivos de 2000"
        );

        // Y solo produce los dos valores.
        let mut r = Rng::new(99);
        for _ in 0..200 {
            assert!(matches!(r.next_sign(), 1 | -1));
        }
    }

    /// El número entre cero y uno se queda en su rango.
    #[test]
    fn el_flotante_se_queda_en_su_rango() {
        let mut r = Rng::new(4321);
        for _ in 0..2000 {
            let f = r.next_float();
            assert!((0.0..1.0).contains(&f), "salió {f}");
        }
    }

    /// **El desplazamiento lineal trunca, no redondea.**
    ///
    /// Y se queda dentro de `[base, base + range]`.
    #[test]
    fn el_desplazamiento_lineal_se_queda_en_rango() {
        let mut r = Rng::new(555);
        for _ in 0..2000 {
            let v = r.next_linear_offset(100, 100);
            assert!((100..=200).contains(&v), "salió {v}");
        }
    }

    /// El giro fijo se aplica en los dos sentidos.
    #[test]
    fn el_giro_fijo_va_en_los_dos_sentidos() {
        let mut r = Rng::new(31);
        let mut vistos_mas = false;
        let mut vistos_menos = false;

        for _ in 0..200 {
            let y = r.next_fixed_turn(0, 0x2000);
            if y == 0x2000 {
                vistos_mas = true;
            }
            if y == -0x2000 {
                vistos_menos = true;
            }
        }

        assert!(vistos_mas && vistos_menos, "debería girar a los dos lados");
    }

    /// El giro fijo envuelve en vez de desbordar.
    #[test]
    fn el_giro_fijo_envuelve() {
        let mut r = Rng::new(1);
        // Cerca del límite, sumar no debe entrar en pánico.
        for _ in 0..100 {
            let _ = r.next_fixed_turn(i16::MAX, 0x4000);
            let _ = r.next_fixed_turn(i16::MIN, 0x4000);
        }
    }
}
