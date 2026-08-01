//! De coordenadas de recorte a píxeles.
//!
//! # El último paso de la proyección, y el único que la referencia no calcula
//!
//! En la N64 esto no lo hace la CPU: se le pasa al RSP una estructura `Vp` con una escala y un
//! desplazamiento, y el microcódigo aplica `pantalla = ndc * escala + desplazamiento` por
//! vértice. En la decompilación solo está el relleno de esa estructura
//! (`rendering_graph_node.c:1058-1059`), no la cuenta.
//!
//! Así que aquí hay lo mismo que en la matriz de perspectiva: **libertad de diseño, porque
//! ningún golden trace lo ve**. Lo que sí se conserva son los números, que sí están.
//!
//! # Los números de SM64
//!
//! Todos los niveles declaran la misma área de pantalla:
//! `GEO_NODE_SCREEN_AREA(10, SCREEN_WIDTH/2, SCREEN_HEIGHT/2, SCREEN_WIDTH/2, SCREEN_HEIGHT/2)`,
//! con `SCREEN_WIDTH = 320` y `SCREEN_HEIGHT = 240` (`config.h:38-39`). O sea centro en
//! (160, 120) y **semiextensión** de 160 × 120: el ancho y el alto del nodo no son el tamaño de
//! la pantalla, son la mitad.
//!
//! El nodo multiplica ambos por cuatro al escribirlos, porque los campos del RSP llevan dos
//! bits de fracción. Aquí se trabaja en `f32` y esa conversión no hace falta.
//!
//! Para la profundidad, escala y desplazamiento valen los dos 511: la Z normalizada de
//! `[-1, +1]` acaba en `[0, 1022]`, que es el rango del buffer de profundidad de la consola.
//!
//! # El signo de Y no está en la decompilación
//!
//! La Y normalizada crece hacia arriba y la de un framebuffer crece hacia abajo, así que en
//! algún punto hay una negación. En la N64 la hace el microcódigo, que no forma parte del
//! código fuente: `vscale[1]` es positivo y aun así la imagen sale derecha.
//!
//! Aquí se niega explícitamente. **Es la única decisión de este fichero que no está respaldada
//! por la referencia**, y si el primer triángulo que se dibuje sale del revés, es esta línea y
//! no otra.

// Aritmética de coma flotante deliberada en todo el módulo. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

use crate::vec::Vec3f;

/// Ancho de la pantalla de la referencia, en píxeles.
pub const SCREEN_WIDTH: f32 = 320.0;

/// Alto de la pantalla de la referencia, en píxeles.
pub const SCREEN_HEIGHT: f32 = 240.0;

/// Escala y desplazamiento de la profundidad, como en el `Vp` de la referencia.
///
/// Los dos valen lo mismo, así que la Z normalizada `[-1, +1]` sale en `[0, 1022]`.
pub const DEPTH_SCALE: f32 = 511.0;

/// A qué trozo de pantalla se dibuja.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Centro horizontal, en píxeles.
    pub center_x: f32,
    /// Centro vertical, en píxeles.
    pub center_y: f32,
    /// **Media** anchura, no la anchura. Es la convención del nodo de la referencia.
    pub half_width: f32,
    /// **Media** altura.
    pub half_height: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self::PANTALLA_COMPLETA
    }
}

impl Viewport {
    /// La pantalla entera de SM64: 320 × 240.
    pub const PANTALLA_COMPLETA: Self = Self {
        center_x: SCREEN_WIDTH / 2.0,
        center_y: SCREEN_HEIGHT / 2.0,
        half_width: SCREEN_WIDTH / 2.0,
        half_height: SCREEN_HEIGHT / 2.0,
    };

    /// Un viewport centrado, dando el tamaño **completo** en píxeles.
    ///
    /// Existe porque «media anchura» es la convención de la referencia y no la de nadie más:
    /// quien monte un viewport a mano casi siempre tiene el tamaño entero en la mano y
    /// dividirlo a ojo es una fuente de errores de factor dos.
    #[must_use]
    pub const fn centrado(width: f32, height: f32) -> Self {
        Self {
            center_x: width / 2.0,
            center_y: height / 2.0,
            half_width: width / 2.0,
            half_height: height / 2.0,
        }
    }

    /// Pasa un punto ya dividido por W a píxeles y profundidad.
    ///
    /// La entrada es coordenada normalizada: `[-1, +1]` en los tres ejes. La salida lleva X e Y
    /// en píxeles —con Y creciendo hacia abajo— y Z en el rango del buffer de profundidad.
    ///
    /// **No recorta.** Un punto fuera del cono de visión sale con coordenadas fuera de la
    /// pantalla, y hasta con la Z al revés si estaba detrás de la cámara. Recortar es trabajo
    /// del rasterizador, que necesita hacerlo antes de dividir por W, no después.
    #[must_use]
    pub fn to_screen(&self, ndc: Vec3f) -> Vec3f {
        Vec3f::new(
            ndc.x * self.half_width + self.center_x,
            // La negación que el microcódigo hace y la decompilación no enseña.
            -ndc.y * self.half_height + self.center_y,
            ndc.z * DEPTH_SCALE + DEPTH_SCALE,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **El centro del cono de visión cae en el centro de la pantalla.**
    #[test]
    fn el_centro_cae_en_el_centro() {
        let v = Viewport::PANTALLA_COMPLETA;
        let p = v.to_screen(Vec3f::new(0.0f32, 0.0f32, 0.0f32));

        assert_eq!(p.x, 160.0f32);
        assert_eq!(p.y, 120.0f32);
        assert_eq!(p.z, DEPTH_SCALE, "y la Z, a media profundidad");
    }

    /// **Las cuatro esquinas caen en las cuatro esquinas, con Y hacia abajo.**
    ///
    /// Es la prueba que fija el signo de Y: el borde superior del cono de visión (`+1`) tiene
    /// que salir en la fila cero de la pantalla, no en la de abajo.
    #[test]
    fn las_esquinas_caen_donde_deben_y_la_y_va_hacia_abajo() {
        let v = Viewport::PANTALLA_COMPLETA;

        let arriba_izq = v.to_screen(Vec3f::new(-1.0f32, 1.0f32, 0.0f32));
        assert_eq!(arriba_izq.x, 0.0f32);
        assert_eq!(arriba_izq.y, 0.0f32, "arriba en el mundo es fila cero");

        let abajo_der = v.to_screen(Vec3f::new(1.0f32, -1.0f32, 0.0f32));
        assert_eq!(abajo_der.x, SCREEN_WIDTH);
        assert_eq!(abajo_der.y, SCREEN_HEIGHT);
    }

    /// **Los planos de recorte caen en los extremos del buffer de profundidad.**
    #[test]
    fn la_profundidad_ocupa_el_rango_de_la_consola() {
        let v = Viewport::PANTALLA_COMPLETA;

        assert_eq!(v.to_screen(Vec3f::new(0.0f32, 0.0f32, -1.0f32)).z, 0.0f32);
        assert_eq!(v.to_screen(Vec3f::new(0.0f32, 0.0f32, 1.0f32)).z, 1022.0f32);
    }

    /// **El atajo de tamaño completo da el mismo viewport que la constante.**
    ///
    /// Es donde se caza el error de factor dos entre «anchura» y «media anchura».
    #[test]
    fn el_atajo_coincide_con_la_pantalla_completa() {
        assert_eq!(
            Viewport::centrado(SCREEN_WIDTH, SCREEN_HEIGHT),
            Viewport::PANTALLA_COMPLETA
        );
    }
}
