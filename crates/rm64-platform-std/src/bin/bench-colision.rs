//! Mide cuánto trabajo cuesta una consulta de colisión, en pruebas de triángulo.
//!
//! ```text
//! cargo run --release -p rm64-platform-std --bin bench-colision > benches/colision.csv
//! ```
//!
//! # Por qué esto se mide en triángulos y no en milisegundos
//!
//! Los ciclos del anfitrión no predicen a un Xtensa LX7: distinta caché, distinta FPU, distinto
//! compilador (PERFORMANCE_GUIDE §6). Un número en milisegundos medido en un PC no dice nada de
//! la placa y, peor, **parece que sí**.
//!
//! Cuántos triángulos mira una consulta, en cambio, es el mismo número en los dos sitios. Es lo
//! que se puede medir aquí y llevar a la placa sin mentir, así que es lo que se mide. Va a
//! `benches/colision.csv`, junto a `trabajo.csv`, por la misma razón que aquél.
//!
//! # Lo que se compara
//!
//! Antes de la rejilla de celdas, cada consulta recorría **todas** las superficies del área. Con
//! ella mira solo la lista de su celda y de su clase. Este binario recorre el mundo en una malla
//! de puntos y saca, área por área, cuántas superficies vería una consulta de suelo.
//!
//! # La mediana no sirve aquí, y es una trampa fácil
//!
//! La geometría de un nivel no cubre las 256 celdas del mundo: en la mayoría de los niveles la
//! **mediana de las muestras es cero**, porque la mayor parte del mundo está vacía. El factor de
//! mejora calculado sobre esa mediana daba 321×, que es un número precioso y sin significado.
//!
//! Lo que decide si un frame cabe es el peor caso de la región por la que se juega, así que se
//! informan el p99 y el máximo (PERFORMANCE_GUIDE §7.2).

use rm64_core::collision::{LevelSurfaces, SurfaceClass};
use rm64_core::level::LevelId;

/// Cada cuántas unidades se muestrea el mundo.
///
/// 256 da 64×64 = 4.096 puntos por área, dieciséis muestras por celda de 1.024.
const PASO: i32 = 256;

/// Media anchura del mundo.
const LIMITE: i32 = 8192;

fn main() {
    println!("nivel,area,superficies,entradas,lineal,celda_p99,celda_peor,factor_p99,factor_peor");

    let mut nivel = LevelSurfaces::new();
    let mut total_lineal = 0u64;
    let mut total_p99 = 0u64;
    let mut peor_global = 0usize;
    let mut peor_area = String::new();

    for n in 0..=39u8 {
        let Some(id) = LevelId::from_u8(n) else {
            continue;
        };
        let Some(carpeta) = id.folder() else {
            continue;
        };

        for area in 1..=3u8 {
            let superficies = nivel.load_area(carpeta, area);
            if superficies == 0 {
                continue;
            }

            let entradas = nivel.entradas_de_celda();
            let grid = nivel.grid();
            let mut muestras: Vec<usize> = Vec::new();

            // Solo la lista de suelos: es la consulta más frecuente. Mario la hace en cada uno de
            // sus cuatro pasos y cada objeto activo una vez por frame.
            let mut x = -LIMITE;
            while x < LIMITE {
                let mut z = -LIMITE;
                while z < LIMITE {
                    muestras.push(grid.superficies_a_mirar(SurfaceClass::Floor, x, z));
                    z += PASO;
                }
                x += PASO;
            }

            muestras.sort_unstable();
            let p99 = muestras[muestras.len() * 99 / 100];
            let peor = *muestras.last().unwrap_or(&0);

            // El coste de antes: el área entera, en cada consulta y desde cualquier punto.
            let lineal = superficies;
            let factor = |n: usize| {
                if n == 0 {
                    f64::INFINITY
                } else {
                    lineal as f64 / n as f64
                }
            };

            total_lineal += lineal as u64;
            total_p99 += p99 as u64;
            if peor > peor_global {
                peor_global = peor;
                peor_area = format!("{carpeta} area {area}");
            }

            println!(
                "{carpeta},{area},{superficies},{entradas},{lineal},{p99},{peor},{:.1},{:.1}",
                factor(p99),
                factor(peor)
            );
        }
    }

    // El resumen va a stderr para que stdout siga siendo un CSV limpio.
    eprintln!();
    eprintln!("Suma sobre todas las areas, consulta de suelo:");
    eprintln!("  lineal (antes) : {total_lineal} triangulos por consulta");
    eprintln!("  celda  (ahora) : {total_p99} en el p99");
    if total_p99 > 0 {
        eprintln!(
            "  factor         : {:.1}x menos trabajo en el p99",
            total_lineal as f64 / total_p99 as f64
        );
    }
    eprintln!("  peor celda     : {peor_global} triangulos, en {peor_area}");
}
