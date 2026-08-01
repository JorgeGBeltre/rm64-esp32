//! Medición de rendimiento del rasterizador en el anfitrión.
//!
//! # Lo que este fichero NO mide, y es lo primero que hay que decir
//!
//! **Ciclos por píxel, no.** PERFORMANCE_GUIDE §6 lo dice sin rodeos: un Cortex-A53 o un x86-64
//! —caché grande, ejecución superescalar, SIMD— no predicen a un Xtensa LX7, y ni siquiera los
//! ciclos por píxel se transfieren entre microarquitecturas tan distintas. Publicar aquí un
//! número de ciclos sería inventarse el dato que decide el proyecto.
//!
//! Por eso `benches/history.csv` —la tabla que §7.3 declara, con `ciclos_px_mediana` y
//! `frame_ms_p99`— **solo se llena con mediciones de placa**, y hoy está vacía.
//!
//! # Lo que sí mide, y sí vale en las dos plataformas
//!
//! El **trabajo**: triángulos, píxeles cubiertos, píxeles escritos, sobredibujado y el peor
//! tile. Son cuentas de operaciones, no de tiempo, así que salen idénticas en el PC y en la
//! placa. Una regresión en ellas es una regresión en las dos.
//!
//! Y son justo las que gobiernan el presupuesto: los cien ciclos por píxel de §2.1 salen de
//! suponer un sobredibujado de 2,5×. Si el sobredibujado se dispara, el presupuesto no se
//! encarece un poco — deja de cerrar.
//!
//! El tiempo de pared se registra igualmente, pero **no es criterio de aceptación**: sirve para
//! ver si un cambio movió algo, no para decidir si el diseño cabe.
//!
//! # Condiciones (§7.2)
//!
//! Misma escena, misma cámara, misma secuencia. Trescientos frames como mínimo, se descartan
//! los treinta primeros, y se reporta mediana **y percentil 99**. Nada aleatorio: la cámara
//! avanza un ángulo fijo por frame.

use std::time::Instant;

use rm64_assets::Vertex;
use rm64_math::{Mat4, Vec3f};
use rm64_render::geometry::{HEIGHT, WIDTH};
use rm64_render::software::FrameStats;
use rm64_render::{Renderer, SoftwareRenderer};

/// Frames que se miden, sin contar el calentamiento. Mínimo de §7.2.
pub const FRAMES_MEDIDOS: usize = 300;

/// Frames que se descartan al principio. §7.2.
pub const FRAMES_DESCARTADOS: usize = 30;

/// Cuánto avanza la cámara por frame, en ángulo `s16`.
///
/// Un valor fijo y no aleatorio: la reproducibilidad exacta es lo que permite comparar dos
/// mediciones separadas por meses.
const GIRO_POR_FRAME: i16 = 91;

/// Una escena sintética y determinista.
///
/// # Por qué sintética
///
/// El camino de `DrawList` todavía no resuelve mallas —falta el blob de assets— así que no hay
/// geometría de verdad que medir. Una escena inventada no da el número de aceptación, pero sí
/// **caza regresiones**: si alguien rompe el test de profundidad o la clasificación por tiles,
/// el sobredibujado se dispara y estas cuentas lo dicen.
pub struct Escena {
    /// Cómo se llama en el histórico.
    pub nombre: &'static str,
    verts: Vec<Vertex>,
    indices: Vec<u16>,
    /// Dónde está cada copia de la malla.
    posiciones: Vec<Vec3f>,
}

impl Escena {
    /// Un muro de cuadrados a distintas profundidades.
    ///
    /// Se solapan a propósito: sin solape no habría sobredibujado que medir, y el
    /// sobredibujado es la métrica que gobierna el presupuesto.
    #[must_use]
    pub fn muro(nombre: &'static str, columnas: usize, filas: usize, capas: usize) -> Self {
        let lado = 600_i16;
        let h = lado / 2;
        let v = |x: i16, y: i16| Vertex {
            pos: [x, y, 0],
            ..Vertex::default()
        };

        let verts = vec![v(-h, -h), v(h, -h), v(h, h), v(-h, h)];
        let indices = vec![0, 1, 2, 0, 2, 3];

        let mut posiciones = Vec::with_capacity(columnas * filas * capas);
        for capa in 0..capas {
            for fila in 0..filas {
                for col in 0..columnas {
                    posiciones.push(Vec3f::new(
                        (col as f32 - (columnas as f32 - 1.0) / 2.0) * 500.0,
                        (fila as f32 - (filas as f32 - 1.0) / 2.0) * 500.0,
                        -(capa as f32) * 400.0,
                    ));
                }
            }
        }

        Self {
            nombre,
            verts,
            indices,
            posiciones,
        }
    }

    /// Cuántas copias de la malla tiene.
    #[must_use]
    pub fn objetos(&self) -> usize {
        self.posiciones.len()
    }

    /// Dibuja un frame y devuelve lo que costó.
    fn frame(&self, r: &mut SoftwareRenderer, n: usize) -> FrameStats {
        let angulo = (n as i32 * GIRO_POR_FRAME as i32) as i16;

        // La cámara orbita el centro a distancia fija. Determinista y sin trigonometría propia:
        // el giro sale de la misma matriz de rotación que usa el juego.
        let orbita = Mat4::from_rotation_y(angulo);
        let ojo = Vec3f::new(
            orbita.0[2][0] * 1800.0,
            300.0,
            orbita.0[2][2] * 1800.0 + 1200.0,
        );

        let camara = Mat4::look_at(ojo, Vec3f::new(0.0, 0.0, -400.0), 0);
        let proy = Mat4::perspective(45.0, WIDTH as f32 / HEIGHT as f32, 100.0, 20_000.0, 1.0);
        let vista = camara.mul(&proy);

        r.begin_frame();
        for (i, p) in self.posiciones.iter().enumerate() {
            let modelo = Mat4::from_translation(p.x, p.y, p.z);
            // El color varía por objeto para que un fallo de orden se vea en una captura.
            let color = ((i as u16).wrapping_mul(2731)) | 0x0821;
            r.draw_mesh(&modelo.mul(&vista), &self.verts, &self.indices, color);
        }
        r.end_frame();

        r.stats()
    }
}

/// El resultado de una tanda, con mediana y percentil 99 de cada cuenta.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medicion {
    /// Frames que entraron en la estadística.
    pub frames: usize,
    /// Triángulos proyectados.
    pub tris_mediana: usize,
    /// Triángulos proyectados, percentil 99.
    pub tris_p99: usize,
    /// Píxeles cubiertos por triángulos.
    pub px_cubiertos_mediana: usize,
    /// Píxeles cubiertos, percentil 99.
    pub px_cubiertos_p99: usize,
    /// Píxeles escritos tras el test de profundidad.
    pub px_escritos_mediana: usize,
    /// Píxeles escritos, percentil 99.
    pub px_escritos_p99: usize,
    /// Sobredibujado, percentil 99.
    pub overdraw_p99: f32,
    /// Píxeles cubiertos en el tile más cargado, percentil 99.
    pub peor_tile_p99: usize,
    /// Milisegundos por frame, mediana. **No es criterio de aceptación.**
    pub ms_mediana: f32,
    /// Milisegundos por frame, percentil 99. **No es criterio de aceptación.**
    pub ms_p99: f32,
}

/// Percentil de una muestra ya ordenada, con el índice redondeado hacia arriba.
fn percentil<T: Copy>(ordenada: &[T], p: f32) -> T {
    let n = ordenada.len();
    let idx = ((p * n as f32).ceil() as usize)
        .saturating_sub(1)
        .min(n - 1);
    ordenada[idx]
}

/// Corre la escena y devuelve las estadísticas.
///
/// # Panics
///
/// Si se piden cero frames medidos: una medición vacía no tiene mediana y devolver un cero
/// silencioso sería peor que fallar.
#[must_use]
pub fn medir(escena: &Escena, frames: usize) -> Medicion {
    assert!(frames > 0, "hacen falta frames que medir");

    let mut r = SoftwareRenderer::new();

    // Calentamiento: los primeros frames pagan fallos de caché y ramas sin predecir que no
    // representan el estado estacionario. §7.2 manda descartarlos.
    for n in 0..FRAMES_DESCARTADOS {
        let _ = escena.frame(&mut r, n);
    }

    let mut tris = Vec::with_capacity(frames);
    let mut cubiertos = Vec::with_capacity(frames);
    let mut escritos = Vec::with_capacity(frames);
    let mut overdraw = Vec::with_capacity(frames);
    let mut peor = Vec::with_capacity(frames);
    let mut micros = Vec::with_capacity(frames);

    for n in 0..frames {
        let t0 = Instant::now();
        let s = escena.frame(&mut r, FRAMES_DESCARTADOS + n);
        let dt = t0.elapsed();

        tris.push(s.triangles);
        cubiertos.push(s.pixels_covered);
        escritos.push(s.pixels);
        overdraw.push(s.overdraw());
        peor.push(s.worst_tile_covered);
        micros.push(dt.as_secs_f32() * 1000.0);
    }

    tris.sort_unstable();
    cubiertos.sort_unstable();
    escritos.sort_unstable();
    peor.sort_unstable();
    overdraw.sort_unstable_by(|a, b| a.partial_cmp(b).expect("sin NaN"));
    micros.sort_unstable_by(|a, b| a.partial_cmp(b).expect("sin NaN"));

    Medicion {
        frames,
        tris_mediana: percentil(&tris, 0.5),
        tris_p99: percentil(&tris, 0.99),
        px_cubiertos_mediana: percentil(&cubiertos, 0.5),
        px_cubiertos_p99: percentil(&cubiertos, 0.99),
        px_escritos_mediana: percentil(&escritos, 0.5),
        px_escritos_p99: percentil(&escritos, 0.99),
        overdraw_p99: percentil(&overdraw, 0.99),
        peor_tile_p99: percentil(&peor, 0.99),
        ms_mediana: percentil(&micros, 0.5),
        ms_p99: percentil(&micros, 0.99),
    }
}

/// Cabecera de `benches/trabajo.csv`.
pub const CABECERA_TRABAJO: &str =
    "commit,fecha,escena,frames,tris_mediana,tris_p99,px_cubiertos_mediana,px_cubiertos_p99,\
     px_escritos_mediana,px_escritos_p99,overdraw_p99,peor_tile_p99,ms_mediana,ms_p99";

impl Medicion {
    /// La fila del histórico, sin el commit ni la fecha, que los pone quien la escribe.
    #[must_use]
    pub fn fila_csv(&self, escena: &str) -> String {
        format!(
            "{escena},{},{},{},{},{},{},{},{:.3},{},{:.3},{:.3}",
            self.frames,
            self.tris_mediana,
            self.tris_p99,
            self.px_cubiertos_mediana,
            self.px_cubiertos_p99,
            self.px_escritos_mediana,
            self.px_escritos_p99,
            self.overdraw_p99,
            self.peor_tile_p99,
            self.ms_mediana,
            self.ms_p99,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Píxeles de la resolución interna de rasterizado.
    const PIXELES_PANTALLA: usize = WIDTH * HEIGHT;

    /// Sobredibujado que asume el presupuesto de ciclos de PERFORMANCE_GUIDE §2.1.
    const OVERDRAW_PRESUPUESTADO: f32 = 2.5;

    fn escena_de_prueba() -> Escena {
        Escena::muro("muro_denso", 4, 3, 3)
    }

    /// **La escena de referencia no se pasa del sobredibujado presupuestado.**
    ///
    /// Es un test de presupuesto de los de §7.4: falla el build, no informa. Los cien ciclos
    /// por píxel de §2.1 salen de suponer 2,5×; pasarse de ahí no encarece el frame, lo rompe.
    ///
    /// Y es una guarda de regresión de verdad: si alguien rompe el test de profundidad o la
    /// clasificación por tiles, esto se dispara mucho antes de que se note mirando la pantalla.
    #[test]
    fn el_sobredibujado_cabe_en_el_presupuesto() {
        let m = medir(&escena_de_prueba(), 60);

        assert!(
            m.overdraw_p99 <= OVERDRAW_PRESUPUESTADO,
            "sobredibujado p99 = {:.2}, presupuesto {OVERDRAW_PRESUPUESTADO}",
            m.overdraw_p99
        );
    }

    /// **No se escriben más píxeles que los de la pantalla.**
    ///
    /// Con Z-buffer y un solo frame, ningún píxel debería escribirse más de una vez por
    /// triángulo que lo tape de verdad. Escribir mucho más que la pantalla significa estar
    /// pintando de atrás hacia delante — que es un problema de orden, no de rasterizado.
    #[test]
    fn no_se_escribe_mucho_mas_que_la_pantalla() {
        let m = medir(&escena_de_prueba(), 60);

        assert!(
            m.px_escritos_p99 <= PIXELES_PANTALLA * 2,
            "escritos p99 = {}, pantalla = {PIXELES_PANTALLA}",
            m.px_escritos_p99
        );
    }

    /// **El peor tile no se lleva más de su parte proporcional por un margen absurdo.**
    ///
    /// La media miente: el caso peor de un rasterizador por tiles lo marca el tile más
    /// cargado (§3.4). Este test fija que la clasificación reparte y no amontona.
    #[test]
    fn el_peor_tile_no_se_lleva_todo() {
        let m = medir(&escena_de_prueba(), 60);
        let parte_justa = m.px_cubiertos_p99 / rm64_render::geometry::TILE_COUNT;

        assert!(
            m.peor_tile_p99 <= parte_justa * 4 + 1000,
            "peor tile {} frente a una parte justa de {parte_justa}",
            m.peor_tile_p99
        );
    }

    /// **La medición es reproducible: dos tandas dan exactamente lo mismo.**
    ///
    /// Es la condición que hace comparables dos mediciones separadas por meses (§7.2). Las
    /// cuentas de trabajo tienen que salir idénticas; el tiempo de pared, no, y por eso no es
    /// criterio de aceptación.
    #[test]
    fn dos_tandas_dan_el_mismo_trabajo() {
        let e = escena_de_prueba();
        let a = medir(&e, 40);
        let b = medir(&e, 40);

        assert_eq!(a.tris_p99, b.tris_p99);
        assert_eq!(a.px_cubiertos_p99, b.px_cubiertos_p99);
        assert_eq!(a.px_escritos_p99, b.px_escritos_p99);
        assert_eq!(a.peor_tile_p99, b.peor_tile_p99);
    }

    /// **La escena dibuja algo: si no, los presupuestos pasarían por vacíos.**
    ///
    /// Un test de presupuesto sobre una escena que no pinta nada siempre pasa, y es la forma
    /// más fácil de que toda esta medición se vuelva decorativa sin que nadie lo note.
    #[test]
    fn la_escena_dibuja_algo_de_verdad() {
        let e = escena_de_prueba();
        assert_eq!(e.objetos(), 36);

        let m = medir(&e, 40);
        assert!(m.tris_mediana > 0, "no se proyectó ningún triángulo");
        assert!(
            m.px_escritos_mediana > PIXELES_PANTALLA / 10,
            "solo {} píxeles: la escena apenas cubre pantalla",
            m.px_escritos_mediana
        );
    }

    /// **El percentil 99 sale del sitio correcto.**
    #[test]
    fn el_percentil_coge_el_elemento_de_arriba() {
        let v: Vec<usize> = (1..=100).collect();
        assert_eq!(percentil(&v, 0.5), 50);
        assert_eq!(percentil(&v, 0.99), 99);
        assert_eq!(percentil(&v, 1.0), 100);
    }
}
