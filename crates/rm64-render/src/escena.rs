//! La escena de medición, compartida por el anfitrión y la placa.
//!
//! # Por qué vive aquí y no en cada arnés
//!
//! El bench del PC mide **trabajo** —triángulos, píxeles, sobredibujado— y el de la placa mide
//! **ciclos**. Los dos números solo son comparables si dibujan exactamente lo mismo, y «lo
//! mismo» incluye el orden de los objetos, la trayectoria de la cámara y hasta los colores.
//!
//! Con dos copias del montaje, la primera vez que alguien toque una se separan, y el día que
//! los ciclos por píxel salgan mal nadie sabrá si es el rasterizador o es que las escenas ya no
//! eran la misma. Así que hay una sola, en el crate que las dos plataformas comparten, y sin
//! asignación dinámica para que la placa pueda usarla tal cual.
//!
//! # Sintética, y con fecha de caducidad
//!
//! El camino de `DrawList` todavía no resuelve mallas —falta el blob de assets—, así que esto
//! no es geometría de Super Mario 64: son cuadrados solapados. **No da el número de
//! aceptación**, da una línea base contra la que detectar regresiones. Cuando haya geometría de
//! verdad, esta escena se queda como guarda y las mediciones que deciden se toman con la otra.

use rm64_assets::Vertex;
use rm64_math::{Mat4, Vec3f};

use crate::geometry::{HEIGHT, WIDTH};
use crate::software::FrameStats;
use crate::{Renderer, SoftwareRenderer};

/// Tope de copias de la malla en una escena.
///
/// Fijo porque la placa no tiene montón. Sesenta y cuatro cuadrados dan de sobra para saturar
/// una pantalla de 240×160 con sobredibujado.
pub const MAX_OBJETOS: usize = 64;

/// Frames que dura una vuelta completa de la cámara.
///
/// Es también el número de frames que mide el bench (§7.2 pide trescientos como mínimo), y no
/// es casualidad: ver abajo.
pub const FRAMES_POR_VUELTA: usize = 300;

/// Cuánto avanza la cámara por frame, en ángulo `s16`.
///
/// # El valor está elegido para que la ventana medida sea una vuelta EXACTA
///
/// Un valor fijo y no aleatorio, porque la reproducibilidad es lo que permite comparar dos
/// mediciones separadas por meses. Pero además tiene que cerrar el círculo: con un paso
/// cualquiera, trescientos frames cubren un arco arbitrario de la órbita, y entonces el
/// percentil 99 no significa «el peor caso de la escena» sino «el peor caso de este trozo».
///
/// `65536 / 300 = 218`, así que la tanda recorre la vuelta entera y el peor caso medido es el
/// peor caso de verdad.
pub const GIRO_POR_FRAME: i16 = (0x1_0000 / FRAMES_POR_VUELTA) as i16;

/// Lado de los cuadrados, en unidades del mundo.
const LADO: i16 = 600;

/// Separación entre cuadrados vecinos.
const PASO: f32 = 500.0;

/// Separación entre capas de profundidad.
const PASO_CAPA: f32 = 400.0;

/// Campo de visión del bench, en grados.
const FOV: f32 = 45.0;

/// Un muro de cuadrados solapados a distintas profundidades.
pub struct Escena {
    /// Cómo se llama en el histórico.
    pub nombre: &'static str,
    verts: [Vertex; 4],
    indices: [u16; 6],
    posiciones: [Vec3f; MAX_OBJETOS],
    objetos: usize,
}

impl Escena {
    /// Monta un muro de `columnas × filas × capas` cuadrados.
    ///
    /// Se solapan a propósito: sin solape no habría sobredibujado que medir, y el sobredibujado
    /// es la métrica de la que cuelga el presupuesto de ciclos (PERFORMANCE_GUIDE §2.1).
    ///
    /// Si el producto pasa de [`MAX_OBJETOS`] se **recorta**, y el número real se consulta con
    /// [`Escena::objetos`]. Recortar en silencio sería peor, pero entrar en pánico en un
    /// binario de placa lo es más: aquí el pánico deja el chip mudo.
    #[must_use]
    pub fn muro(nombre: &'static str, columnas: usize, filas: usize, capas: usize) -> Self {
        let h = LADO / 2;
        // `Default` y no un literal: si algún día `Vertex` gana un campo, esto sigue
        // compilando y el campo nuevo arranca en su valor neutro en vez de romper el bench.
        let v = |x: i16, y: i16| Vertex {
            pos: [x, y, 0],
            ..Vertex::default()
        };

        let mut posiciones = [Vec3f::ZERO; MAX_OBJETOS];
        let mut objetos = 0_usize;

        for capa in 0..capas {
            for fila in 0..filas {
                for col in 0..columnas {
                    if objetos >= MAX_OBJETOS {
                        break;
                    }
                    posiciones[objetos] = Vec3f::new(
                        (col as f32 - (columnas as f32 - 1.0) / 2.0) * PASO,
                        (fila as f32 - (filas as f32 - 1.0) / 2.0) * PASO,
                        -(capa as f32) * PASO_CAPA,
                    );
                    objetos += 1;
                }
            }
        }

        Self {
            nombre,
            verts: [v(-h, -h), v(h, -h), v(h, h), v(-h, h)],
            indices: [0, 1, 2, 0, 2, 3],
            posiciones,
            objetos,
        }
    }

    /// Cuántas copias de la malla tiene.
    #[must_use]
    pub const fn objetos(&self) -> usize {
        self.objetos
    }

    /// Dónde mira la cámara en el frame `n`.
    ///
    /// Órbita a distancia fija con un paso angular constante. Sale del mismo `Mat4` que usa el
    /// juego, así que no hay una segunda trigonometría que pueda divergir.
    #[must_use]
    pub fn camara(n: usize) -> Mat4 {
        let angulo = (n as i32).wrapping_mul(GIRO_POR_FRAME as i32) as i16;
        let orbita = Mat4::from_rotation_y(angulo);

        let ojo = Vec3f::new(
            orbita.0[2][0] * 1800.0,
            300.0,
            orbita.0[2][2] * 1800.0 + 1200.0,
        );

        Mat4::look_at(ojo, Vec3f::new(0.0, 0.0, -400.0), 0)
    }

    /// La matriz de proyección del bench.
    #[must_use]
    pub fn proyeccion() -> Mat4 {
        Mat4::perspective(FOV, WIDTH as f32 / HEIGHT as f32, 100.0, 20_000.0, 1.0)
    }

    /// Transforma y clasifica todos los objetos. **No rasteriza.**
    ///
    /// Está separado de rasterizar porque el bench de la placa mide las dos fases por
    /// separado: la geometría corre en un núcleo y el rasterizado en el otro (ADR-017), y un
    /// número que las sume no dice cuál de las dos hay que arreglar.
    pub fn geometria(&self, r: &mut SoftwareRenderer, n: usize) {
        let vista = Self::camara(n).mul(&Self::proyeccion());

        r.begin_frame();
        for i in 0..self.objetos {
            let p = self.posiciones[i];
            let modelo = Mat4::from_translation(p.x, p.y, p.z);
            // El color varía por objeto para que un fallo de orden se vea en una captura.
            let color = (i as u16).wrapping_mul(2731) | 0x0821;
            r.draw_mesh(&modelo.mul(&vista), &self.verts, &self.indices, color);
        }
    }

    /// Rasteriza los doce tiles.
    pub fn rasterizado(r: &mut SoftwareRenderer) {
        r.end_frame();
    }

    /// Un frame completo: geometría y rasterizado.
    pub fn frame(&self, r: &mut SoftwareRenderer, n: usize) -> FrameStats {
        self.geometria(r, n);
        Self::rasterizado(r);
        r.stats()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **El muro se recorta al tope en vez de desbordar.**
    #[test]
    fn el_muro_se_recorta_al_tope() {
        let e = Escena::muro("enorme", 10, 10, 10);
        assert_eq!(e.objetos(), MAX_OBJETOS);
    }

    /// **La cámara del frame N es siempre la misma.**
    ///
    /// Es la condición que hace comparables dos mediciones, y entre dos máquinas distintas.
    #[test]
    fn la_camara_es_reproducible() {
        assert_eq!(Escena::camara(137), Escena::camara(137));
        assert_ne!(Escena::camara(137), Escena::camara(138));
    }

    /// **La tanda de medición recorre una vuelta entera, no un arco.**
    ///
    /// Si no cerrara el círculo, el percentil 99 sería el peor caso de un trozo arbitrario de
    /// la órbita y no el de la escena — y cambiar el número de frames movería el resultado sin
    /// que nada hubiera cambiado en el rasterizador.
    #[test]
    fn la_tanda_cubre_una_vuelta_completa() {
        let recorrido = FRAMES_POR_VUELTA as i32 * GIRO_POR_FRAME as i32;
        let vuelta = 0x1_0000_i32;

        // Con 65536 / 300 = 218 sobra un pico: el error no llega a un grado.
        let sobra = (vuelta - recorrido).abs();
        assert!(
            sobra * 360 < vuelta,
            "se queda a {sobra} unidades de la vuelta"
        );
    }

    /// **La escena dibuja algo de verdad.**
    ///
    /// Un bench sobre una escena vacía siempre cumple cualquier presupuesto, y es la forma más
    /// fácil de que toda la medición se vuelva decorativa sin que nadie lo note.
    #[test]
    fn la_escena_pinta() {
        let e = Escena::muro("muro_denso", 4, 3, 3);
        let mut r = SoftwareRenderer::new();

        let s = e.frame(&mut r, 0);
        assert_eq!(s.triangles, 72, "36 cuadrados, dos triángulos cada uno");
        assert!(s.pixels > 0);
        assert!(
            s.pixels_covered >= s.pixels,
            "cubiertos incluye a los escritos"
        );
    }

    /// **El rechazo temprano por Z no cambia ni un píxel.**
    ///
    /// # Es la única forma de saber que es correcto
    ///
    /// Early-Z se salta triángulos enteros: si la condición estuviera mal, la imagen perdería
    /// geometría **y seguiría pareciendo razonable**, porque lo que desaparecería es justo lo que
    /// está detrás de algo. Un fallo así no se ve mirando una captura; se ve comparando dos.
    ///
    /// La condición que se comprueba es la del rasterizador: el tile entero cubierto por opacos y
    /// el punto más cercano del triángulo más lejos que el píxel más lejano del tile. Si se
    /// relajara —por ejemplo comparando con `>=` en vez de `>`, o dando por cubierto un tile a
    /// medias— este checksum se movería.
    ///
    /// Corre la vuelta entera, los doce tiles y los trescientos frames, igual que la puerta ancha
    /// de abajo, y **tiene que dar exactamente el mismo número**.
    #[test]
    fn el_rechazo_temprano_no_cambia_la_imagen() {
        const DESCARTADOS: usize = 30;

        let e = Escena::muro("muro_denso", 4, 3, 3);
        let mut sin = SoftwareRenderer::new();
        let mut con = SoftwareRenderer::new();
        con.set_early_z(true);

        let (mut cs_sin, mut cs_con) = (0_u32, 0_u32);
        let (mut cub_sin, mut cub_con) = (0_usize, 0_usize);
        let (mut esc_sin, mut esc_con) = (0_usize, 0_usize);

        for i in 0..FRAMES_POR_VUELTA {
            let n = DESCARTADOS + i;

            for (r, cs, cub, esc) in [
                (&mut sin, &mut cs_sin, &mut cub_sin, &mut esc_sin),
                (&mut con, &mut cs_con, &mut cub_con, &mut esc_con),
            ] {
                e.geometria(r, n);
                for tile in 0..crate::geometry::TILE_COUNT {
                    r.render_tile(tile);
                }
                *cs ^= r.checksum_tile();
                let s = r.stats();
                *cub += s.pixels_covered;
                *esc += s.pixels;
            }
        }

        assert_eq!(
            cs_sin, cs_con,
            "early-Z ha cambiado la imagen: está descartando geometría visible"
        );
        assert_eq!(
            esc_sin, esc_con,
            "los píxeles ESCRITOS tienen que ser los mismos: early-Z solo puede saltarse \
             triángulos que habrían fallado el test de profundidad de todas formas"
        );
        assert!(
            cub_con < cub_sin,
            "y los CUBIERTOS tienen que bajar, o no está sirviendo de nada: {cub_con} vs {cub_sin}"
        );
    }

    /// **La imagen del bench, los doce tiles y los trescientos frames, en un número.**
    ///
    /// # Por qué la puerta anterior no bastaba
    ///
    /// Había un test de huella en `raster.rs`, pero cubría **un tile con cuatro triángulos**. La
    /// escena del bench son 72 triángulos sobre doce tiles y trescientos frames girando. Un
    /// cambio pasó ese test y aun así movió la imagen en la placa: se descubrió porque el
    /// checksum del bench cambió, no porque ninguna prueba lo dijera.
    ///
    /// Esto es la puerta ancha. Reproduce **exactamente** lo que hace `bench_placa`: la misma
    /// escena, los mismos frames descartados, los doce tiles por frame, y el mismo
    /// `checksum_tile()` acumulado con XOR. Así el número de aquí y el que imprime la placa
    /// hablan del mismo objeto, y una diferencia se puede bisecar en el PC sin flashear.
    ///
    /// # Qué hacer si falla
    ///
    /// **No actualizar la constante sin entender por qué.** Este rasterizador tiene libertad de
    /// diseño —no hay RDP que replicar bit a bit—, así que una imagen distinta puede ser
    /// legítima; pero tiene que ser una decisión, no un efecto lateral. Si el cambio es
    /// deliberado, se apunta aquí el motivo junto al número nuevo.
    #[test]
    fn la_imagen_del_bench_no_cambia() {
        // Los mismos que `bench_placa`: `Escena::muro("muro_denso", 4, 3, 3)`, 30 descartados.
        const DESCARTADOS: usize = 30;

        let e = Escena::muro("muro_denso", 4, 3, 3);
        let mut r = SoftwareRenderer::new();

        let mut checksum = 0_u32;
        let mut cubiertos = 0_usize;
        let mut escritos = 0_usize;

        for i in 0..FRAMES_POR_VUELTA {
            e.geometria(&mut r, DESCARTADOS + i);

            // **La escena del bench no tiene texturas, y de eso depende el número.**
            //
            // Las UV viven en un array paralelo que solo se toca cuando alguna malla las trae.
            // Si esta escena empezara a traerlas, el bench mediría un camino distinto del que
            // midió la placa y las filas de `benches/history.csv` dejarían de ser comparables
            // — sin que nada fallara.
            assert!(
                !r.hay_uv(),
                "la escena del bench no debe traer UV: ver ScreenTriangle"
            );

            for tile in 0..crate::geometry::TILE_COUNT {
                r.render_tile(tile);
            }
            // Igual que el bench: se acumula el del último tile renderizado.
            checksum ^= r.checksum_tile();

            let s = r.stats();
            cubiertos += s.pixels_covered;
            escritos += s.pixels;
        }

        // El trabajo, que es lo que el bench compara contra el anfitrión frame a frame.
        assert_eq!(
            cubiertos, 16_577_251,
            "píxeles cubiertos en la vuelta entera"
        );
        assert_eq!(escritos, 9_564_043, "píxeles escritos en la vuelta entera");
        assert_eq!(
            checksum, 1_167_958_893,
            "huella de la imagen del bench: es el MISMO numero que imprime bench_placa"
        );
    }
}
