//! Una rejilla de cuadrados que **cubre siempre la misma pantalla** con distinto número de
//! triángulos.
//!
//! # Para qué existe, cuando ya hay una escena de bench
//!
//! Porque la escena de bench no representa el juego, y eso escondió un coste durante nueve
//! mediciones. `Escena::muro` son 72 triángulos que cubren 53 150 píxeles: **738 píxeles por
//! triángulo**. La escena real de la placa, con las mallas puestas, son 1 722 triángulos sobre
//! 16 483 píxeles: **9,6**.
//!
//! Con triángulos de setecientos píxeles, cualquier coste fijo por triángulo se reparte entre
//! setecientos y desaparece del número que se mira. Con triángulos de diez, sale entero. Por eso
//! el rasterizador iba a 102,53 ciclos por píxel en el bench y a unos 559 en el juego, con el
//! mismo código.
//!
//! # El diseño del experimento
//!
//! Las dos perillas del coste —cuántos triángulos y cuántos píxeles— no se pueden separar mirando
//! una sola escena. Aquí la rejilla **cubre el mismo rectángulo del mundo** siempre: subir
//! `divisiones` multiplica los triángulos y deja los píxeles cubiertos prácticamente iguales.
//!
//! Así, midiendo dos rejillas y restando, la diferencia de ciclos dividida por la diferencia de
//! triángulos es **el coste por triángulo**, sin suponer ningún modelo ni despejar nada. Es la
//! pendiente, medida.

use rm64_math::{Mat4, Vec3f};

use crate::geometry::{HEIGHT, WIDTH};
use crate::{Renderer as _, SoftwareRenderer};

/// El lado del rectángulo que la rejilla cubre, en unidades del mundo.
///
/// Elegido para que a la distancia de cámara de abajo llene la pantalla sin salirse: si se saliera,
/// el recorte contra el tile cambiaría con las divisiones y los píxeles dejarían de ser constantes,
/// que es justo lo que el experimento necesita que no pase.
///
/// # Y por qué 1536 y no un número redondo
///
/// Porque `Vertex::pos` son `i16` y el paso de la rejilla es `LADO_MUNDO / divisiones`. Con 1400 y
/// 32 divisiones el paso vale 43,75, y al truncar cada casilla se corre un poco: unas degeneran,
/// otras se solapan. **Se midió con 1400 y se notó**: los píxeles cubiertos, que tenían que ser
/// constantes, cayeron de 25 281 a 22 500 en la última fila —un 11 %— y el coste marginal por
/// pareja se hundió con ellos, porque las casillas degeneradas salen por el atajo de área cero.
///
/// 1536 es divisible por 4, 8, 16, 24 y 32, así que todas las divisiones del barrido dan pasos
/// enteros y no hay truncamiento en ninguna.
const LADO_MUNDO: f32 = 1536.0;

/// A qué distancia se pone la cámara.
const DISTANCIA: f32 = 1700.0;

/// Campo de visión, el mismo que el resto del proyecto.
const FOV: f32 = 45.0;

/// Una rejilla de `divisiones × divisiones` cuadrados sobre un rectángulo fijo.
pub struct Rejilla {
    /// Cómo se llama en el volcado.
    pub nombre: &'static str,
    /// Cuántos cuadrados por lado. Los triángulos son `2 × divisiones²`.
    pub divisiones: usize,
}

impl Rejilla {
    /// Una rejilla de `divisiones` por lado.
    #[must_use]
    pub const fn nueva(nombre: &'static str, divisiones: usize) -> Self {
        Self {
            nombre,
            divisiones,
        }
    }

    /// Cuántos triángulos manda a transformar.
    #[must_use]
    pub const fn triangulos(&self) -> usize {
        2 * self.divisiones * self.divisiones
    }

    /// La cámara, fija: el experimento compara rejillas entre sí, no frames entre sí.
    #[must_use]
    pub fn vista() -> Mat4 {
        Mat4::look_at(
            Vec3f::new(0.0, 0.0, DISTANCIA),
            Vec3f::new(0.0, 0.0, 0.0),
            0,
        )
        .mul(&Mat4::perspective(
            FOV,
            WIDTH as f32 / HEIGHT as f32,
            100.0,
            20_000.0,
            1.0,
        ))
    }

    /// Transforma y clasifica la rejilla. **No rasteriza.**
    ///
    /// Los cuadrados se generan sobre la marcha en vez de guardarse: una rejilla de 32 × 32 son
    /// 2 048 triángulos, y almacenar sus posiciones costaría 24 KB de una pila que en la placa
    /// tiene 17.
    pub fn geometria(&self, r: &mut SoftwareRenderer) {
        let vp = Self::vista();
        let paso = LADO_MUNDO / self.divisiones as f32;
        let origen = -LADO_MUNDO / 2.0;

        r.begin_frame();

        for f in 0..self.divisiones {
            for c in 0..self.divisiones {
                let x = origen + c as f32 * paso;
                let y = origen + f as f32 * paso;

                // Los cuatro vértices del cuadrado, en coordenadas del mundo. Se dibuja con la
                // matriz de vista directamente: no hace falta una de modelo, porque la posición ya
                // está en los vértices.
                let v = |dx: f32, dy: f32| rm64_assets::Vertex {
                    pos: [(x + dx) as i16, (y + dy) as i16, 0],
                    ..rm64_assets::Vertex::default()
                };
                let verts = [
                    v(0.0, 0.0),
                    v(paso, 0.0),
                    v(paso, paso),
                    v(0.0, paso),
                ];

                // Un color por casilla, para que un fallo de orden se vea en una captura.
                let color = ((f * self.divisiones + c) as u16).wrapping_mul(2731) | 0x0821;
                // **El giro es el inverso del de `Escena`.** Aquí la cámara mira desde +Z al origen sin
                // órbita, y con el orden natural los 32 triángulos salían descartados por cara
                // trasera: 0 píxeles. Medido, no razonado.
                r.draw_mesh(&vp, &verts, &[0, 2, 1, 0, 3, 2], color);
            }
        }
    }

    /// Rasteriza los doce tiles.
    pub fn rasterizado(r: &mut SoftwareRenderer) {
        r.end_frame();
    }
}

const _: () = assert!(
    WIDTH == 240 && HEIGHT == 160,
    "LADO_MUNDO y DISTANCIA están elegidos para que la rejilla llene esta pantalla sin salirse; \
     con otra resolución hay que recalcularlos o los píxeles cubiertos dejarán de ser constantes"
);

#[cfg(test)]
mod tests {
    use super::*;

    /// **Los triángulos crecen con el cuadrado de las divisiones.** Es la perilla del experimento.
    #[test]
    fn el_numero_de_triangulos_es_el_esperado() {
        assert_eq!(Rejilla::nueva("a", 1).triangulos(), 2);
        assert_eq!(Rejilla::nueva("b", 8).triangulos(), 128);
        assert_eq!(Rejilla::nueva("c", 32).triangulos(), 2048);
    }

    /// **Y los píxeles cubiertos NO.** Sin esto el experimento no mide lo que dice medir: la
    /// diferencia de ciclos entre dos rejillas se atribuiría a los triángulos cuando parte
    /// vendría de dibujar más superficie.
    #[test]
    fn los_pixeles_cubiertos_apenas_cambian_con_las_divisiones() {
        let medir = |d: usize| {
            let mut r = SoftwareRenderer::new();
            r.set_backface_culling(true);
            let rej = Rejilla::nueva("x", d);
            rej.geometria(&mut r);
            Rejilla::rasterizado(&mut r);
            r.stats()
        };

        let s4 = medir(4);
        let s16 = medir(16);
        // **Cubiertos, no escritos.** Lo que el rasterizado recorre son los cubiertos; los
        // escritos dependen además del test de profundidad, que con una rejilla plana sin solape
        // coincide, pero con cualquier otra escena no.
        let (pocos, muchos) = (s4.pixels_covered, s16.pixels_covered);

        assert!(
            pocos > 10_000,
            "la rejilla tiene que llenar la pantalla: {pocos} px | tris {} traseras {} cerca {} perdidos {}",
            s4.triangles,
            s4.culled_backface,
            s4.clipped_near,
            s4.dropped
        );
        // **El margen es estrecho a propósito.** Con `LADO_MUNDO` divisible por todas las
        // divisiones no hay truncamiento a `i16`, así que lo único que queda es el redondeo de la
        // caja envolvente, que añade algún píxel de borde por casilla. Un margen ancho dejaría
        // pasar justo el fallo que este test existe para cazar: la primera versión usaba 1400,
        // las casillas degeneraban con 32 divisiones y la cobertura caía un 11 % sin que nada
        // avisara — y con ella se hundía el número que el experimento quiere medir.
        let ratio = muchos as f32 / pocos as f32;
        assert!(
            (0.95..=1.15).contains(&ratio),
            "los píxeles cubiertos deberían ser casi los mismos: {pocos} contra {muchos}"
        );
    }
}
