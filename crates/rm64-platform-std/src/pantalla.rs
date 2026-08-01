//! Compone los tiles en una imagen y la deja lista para enseñarla.
//!
//! # Por qué esto vive en la plataforma y no en el renderizador
//!
//! El rasterizador **no tiene un framebuffer completo, y es deliberado**: en el ESP32-S3 no
//! cabe. Un búfer de 480×320 en RGB565 son 307 KB, más otro tanto de profundidad, contra unos
//! 400 KB de SRAM interna. De ahí sale la arquitectura por tiles de ADR-006: se rasteriza un
//! trozo de 80×40, se manda al panel por DMA, y se reutiliza el mismo búfer para el siguiente.
//!
//! Poner un framebuffer entero dentro de `rm64-render` para «poder verlo» destruiría justo la
//! restricción que da forma al proyecto. Así que los tiles se componen **aquí**, en el
//! anfitrión, donde la memoria sobra y donde nada de esto llega a la placa.
//!
//! # El escalado 2× es parte del diseño, no del visor
//!
//! Se rasteriza a 240×160 y el panel es de 480×320 (ADR-007 y ADR-016). Duplicar cada píxel en
//! los dos ejes es lo que hace que a 240×160 queden unos cien ciclos por píxel en vez de
//! veinticinco. Así que la imagen que se enseña **también** se escala: mirar la de 240×160
//! sería mirar algo que la placa nunca muestra.

use rm64_render::geometry::{
    HEIGHT, PANEL_HEIGHT, PANEL_WIDTH, TILE_COUNT, TILE_HEIGHT, TILE_WIDTH, UPSCALE, WIDTH,
};
use rm64_render::SoftwareRenderer;

/// La imagen del frame, ya escalada al tamaño del panel.
///
/// En `0x00RRGGBB`, que es lo que quieren las bibliotecas de ventana del anfitrión. La placa no
/// pasa por aquí: manda RGB565 crudo al panel.
pub struct Pantalla {
    pixeles: Vec<u32>,
}

impl Default for Pantalla {
    fn default() -> Self {
        Self::new()
    }
}

impl Pantalla {
    /// Una pantalla en negro.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pixeles: vec![0; PANEL_WIDTH * PANEL_HEIGHT],
        }
    }

    /// Ancho en píxeles.
    #[must_use]
    pub const fn ancho() -> usize {
        PANEL_WIDTH
    }

    /// Alto en píxeles.
    #[must_use]
    pub const fn alto() -> usize {
        PANEL_HEIGHT
    }

    /// Los píxeles, para pasárselos a una ventana.
    #[must_use]
    pub fn pixeles(&self) -> &[u32] {
        &self.pixeles
    }

    /// Rasteriza los doce tiles y los compone en la imagen.
    ///
    /// # Se llama a `render_tile` y no a `end_frame`
    ///
    /// `end_frame` rasteriza los doce y **tira cada uno** — que es lo que hará la placa, donde
    /// el tile se va por DMA y su búfer se reutiliza. Aquí hace falta quedárselos, así que se
    /// piden de uno en uno. El trabajo de rasterizado es exactamente el mismo: mirar la imagen
    /// no cambia lo que cuesta dibujarla.
    pub fn componer(&mut self, renderer: &mut SoftwareRenderer) {
        let tiles_por_fila = WIDTH / TILE_WIDTH;

        for tile in 0..TILE_COUNT {
            let tx = (tile % tiles_por_fila) * TILE_WIDTH;
            let ty = (tile / tiles_por_fila) * TILE_HEIGHT;

            let buffer = renderer.render_tile(tile);

            for y in 0..TILE_HEIGHT {
                for x in 0..TILE_WIDTH {
                    let color = a_argb(buffer.color[y * TILE_WIDTH + x]);
                    self.pinta_escalado(tx + x, ty + y, color);
                }
            }
        }
    }

    /// Pinta un píxel de la imagen interna como un bloque de `UPSCALE`×`UPSCALE` en el panel.
    fn pinta_escalado(&mut self, x: usize, y: usize, color: u32) {
        debug_assert!(x < WIDTH && y < HEIGHT);

        for dy in 0..UPSCALE {
            let fila = (y * UPSCALE + dy) * PANEL_WIDTH;
            for dx in 0..UPSCALE {
                self.pixeles[fila + x * UPSCALE + dx] = color;
            }
        }
    }
}

/// De RGB565 a `0x00RRGGBB`.
///
/// Los bits bajos se replican desde los altos en vez de rellenarse con ceros: sin eso, el
/// blanco puro (`0xFFFF`) saldría como `0xF8FCF8` —gris azulado— y todos los colores
/// aparecerían un punto más oscuros de lo que son.
#[must_use]
pub const fn a_argb(c: u16) -> u32 {
    let r = ((c >> 11) & 0x1F) as u32;
    let g = ((c >> 5) & 0x3F) as u32;
    let b = (c & 0x1F) as u32;

    let r = (r << 3) | (r >> 2);
    let g = (g << 2) | (g >> 4);
    let b = (b << 3) | (b >> 2);

    (r << 16) | (g << 8) | b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **El blanco de RGB565 sale blanco, no gris.**
    ///
    /// Rellenando los bits bajos con ceros, `0xFFFF` daría `0xF8FCF8`: un blanco sucio que se
    /// nota en cualquier captura y que es la clase de error que nadie mira dos veces.
    #[test]
    fn el_blanco_sale_blanco() {
        assert_eq!(a_argb(0xFFFF), 0x00FF_FFFF);
        assert_eq!(a_argb(0x0000), 0x0000_0000);
    }

    /// **Los tres canales van a su sitio.**
    #[test]
    fn los_canales_no_se_cruzan() {
        assert_eq!(a_argb(0xF800) >> 16, 0xFF, "rojo puro");
        assert_eq!((a_argb(0x07E0) >> 8) & 0xFF, 0xFF, "verde puro");
        assert_eq!(a_argb(0x001F) & 0xFF, 0xFF, "azul puro");
    }

    /// **La imagen mide lo que el panel, no lo que se rasteriza.**
    #[test]
    fn la_imagen_es_la_del_panel() {
        let p = Pantalla::new();
        assert_eq!(Pantalla::ancho(), WIDTH * UPSCALE);
        assert_eq!(Pantalla::alto(), HEIGHT * UPSCALE);
        assert_eq!(p.pixeles().len(), PANEL_WIDTH * PANEL_HEIGHT);
    }

    /// **Un frame vacío se compone entero al color de fondo.**
    ///
    /// Comprueba de paso que los doce tiles cubren la imagen sin dejar huecos: un fallo en el
    /// reparto dejaría una banda del color anterior.
    #[test]
    fn un_frame_vacio_cubre_la_pantalla_entera() {
        use rm64_render::Renderer;

        let mut r = SoftwareRenderer::new();
        r.set_clear_color(0x001F); // azul
        r.begin_frame();

        let mut p = Pantalla::new();
        p.componer(&mut r);

        let azul = a_argb(0x001F);
        assert!(
            p.pixeles().iter().all(|&c| c == azul),
            "algún píxel se quedó sin componer"
        );
    }

    /// **Cada píxel rasterizado ocupa un bloque de 2×2 en el panel.**
    ///
    /// Es lo que fija que el escalado sea entero: con uno fraccionario aparecerían filas
    /// duplicadas de forma irregular, que es el artefacto que ADR-016 evita.
    #[test]
    fn cada_pixel_ocupa_un_bloque_de_dos_por_dos() {
        let mut p = Pantalla::new();
        p.pinta_escalado(3, 5, 0x00AB_CDEF);

        for dy in 0..UPSCALE {
            for dx in 0..UPSCALE {
                let i = (5 * UPSCALE + dy) * PANEL_WIDTH + 3 * UPSCALE + dx;
                assert_eq!(p.pixeles()[i], 0x00AB_CDEF, "bloque ({dx},{dy})");
            }
        }

        // Y el vecino no se ha tocado.
        let vecino = (5 * UPSCALE) * PANEL_WIDTH + (3 + 1) * UPSCALE;
        assert_eq!(p.pixeles()[vecino], 0);
    }
}
