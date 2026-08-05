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

use rm64_render::SoftwareRenderer;

pub use rm64_render::escena::Escena;

/// Frames que se miden, sin contar el calentamiento. Mínimo de §7.2.
pub const FRAMES_MEDIDOS: usize = 300;

/// Frames que se descartan al principio. §7.2.
pub const FRAMES_DESCARTADOS: usize = 30;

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
    /// Triángulos que el rechazo temprano por Z se saltó, mediana.
    pub saltados_early_z_mediana: usize,
    /// Los mismos, en el frame del percentil 99 de píxeles cubiertos.
    ///
    /// # Va aparte de la mediana porque la respuesta es distinta
    ///
    /// El peor frame es el que decide si se llega a tiempo, y ahí early-Z puede no saltarse
    /// nada: solo se puede saltar un triángulo si el tile **ya** está cubierto por geometría más
    /// cercana, así que depende por completo del orden en que llega la geometría.
    pub saltados_early_z_min: usize,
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
    medir_con(escena, frames, false)
}

/// La misma medición, eligiendo si se activa el rechazo temprano por Z.
///
/// # Por qué el trabajo se mide aquí y los ciclos en la placa
///
/// Early-Z **no acelera el bucle de píxel: le quita píxeles**. Un triángulo tapado del todo deja
/// de rasterizarse entero, así que lo que cambia es la cuenta de píxeles cubiertos — y esa cuenta
/// es idéntica en el anfitrión y en el ESP32, porque es trabajo y no tiempo.
///
/// Eso permite saber **antes de flashear** si la optimización tiene algo que morder en esta
/// escena. Si los cubiertos no bajan, no hay nada que medir en silicio.
///
/// Y ojo con el número que se mira después: los ciclos por píxel se dividen entre los cubiertos,
/// así que si early-Z quita píxeles y ciclos en la misma proporción, **la razón no se mueve y el
/// frame sí**. Aquí el criterio es el frame.
#[must_use]
pub fn medir_con(escena: &Escena, frames: usize, early_z: bool) -> Medicion {
    assert!(frames > 0, "hacen falta frames que medir");

    let mut r = SoftwareRenderer::new();
    r.set_early_z(early_z);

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
    let mut saltados = Vec::with_capacity(frames);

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
        saltados.push(s.culled_early_z);
    }

    tris.sort_unstable();
    cubiertos.sort_unstable();
    escritos.sort_unstable();
    peor.sort_unstable();
    overdraw.sort_unstable_by(|a, b| a.partial_cmp(b).expect("sin NaN"));
    micros.sort_unstable_by(|a, b| a.partial_cmp(b).expect("sin NaN"));
    // El mínimo es el frame donde early-Z menos ayudó, que es el caso que decide el presupuesto.
    let saltados_min = saltados.iter().copied().min().unwrap_or(0);
    saltados.sort_unstable();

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
        saltados_early_z_mediana: percentil(&saltados, 0.5),
        saltados_early_z_min: saltados_min,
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
    const PIXELES_PANTALLA: usize = rm64_render::geometry::WIDTH * rm64_render::geometry::HEIGHT;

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
