//! La rejilla de 16×16 celdas en la que la referencia reparte la geometría del área.
//!
//! # Sin esto el ESP32 no llega, y la razón no es la que parece
//!
//! Cada consulta de colisión recorría **todas** las superficies del área. En Big Boo's Haunt son
//! 2.150 triángulos, y un frame hace del orden de cincuenta consultas —Mario pregunta suelo,
//! techo y dos alturas de pared en cada uno de sus cuatro pasos, cada objeto pregunta su suelo,
//! y la cámara pregunta tres veces—. Son unas cien mil pruebas de triángulo por frame a 30 Hz.
//!
//! Con la rejilla, una consulta ve **solo la lista de su celda y de su clase**. En el área más
//! poblada la peor celda tiene 289 triángulos y la media ronda los veintitrés, repartidos además
//! entre suelos, techos y paredes. No es una optimización que se pueda dejar para luego: es la
//! diferencia entre caber en el presupuesto de CPU y no caber.
//!
//! # Y además cambia el resultado, no solo el tiempo
//!
//! Es tentador leerlo como puro rendimiento —las mismas respuestas, más rápido— y es falso. Las
//! consultas devuelven **la primera superficie que sirve**, así que qué superficies se miran y
//! en qué orden decide cuál sale. La referencia ordena **dentro de cada celda**; un orden global
//! da otra respuesta en cuanto dos triángulos de celdas distintas se solapan en el orden.
//!
//! O sea que esto es fidelidad tanto como velocidad, y por eso vive aquí y no detrás de una
//! bandera de «modo rápido».

use super::{classify_surface, Surface, SurfaceClass};

/// Cuántas celdas tiene el mundo por eje.
pub const NUM_CELLS: usize = 16;

/// El lado de una celda, en unidades del juego.
pub const CELL_SIZE: i32 = 1 << 10;

/// Media anchura del mundo. Fuera de esto no hay geometría **ni la puede haber**.
pub const LEVEL_BOUNDARY_MAX: i32 = 0x2000;

/// Margen con el que un triángulo entra también en la celda vecina.
///
/// La referencia amplía el rango de celdas de un triángulo cuando alguno de sus extremos cae a
/// menos de cincuenta unidades del borde. El original anota ahí mismo que **no basta**: hay
/// consultas de pared con radio mayor que este margen, así que pueden no ver una pared que está
/// justo al otro lado de la frontera. Es un fallo del juego de 1996 y se replica.
const MARGEN_CELDA: i32 = 50;

/// Cuántas entradas de celda caben.
///
/// # De dónde sale el número
///
/// Un triángulo entra en tantas celdas como cubre su caja, así que las entradas son más que los
/// triángulos. Medido sobre las cuarenta y cinco áreas de la referencia, el área que más gasta
/// es la Caverna de la Gorra Metálica con **5.969** entradas para sus 2.080 triángulos, y la
/// media del juego es de 3,19 entradas por triángulo.
///
/// Ocho mil deja un tercio de holgura sobre el peor caso real. Pasarse no corrompe nada —ver
/// [`SurfacePartition::construir`], que lo cuenta y lo dice— pero deja triángulos fuera de la
/// rejilla, o sea suelos por los que se cae.
pub const MAX_CELL_ENTRIES: usize = 8192;

/// Dónde empieza y cuánto ocupa la lista de una celda.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rango {
    inicio: u16,
    largo: u16,
}

/// Las tres listas de una celda: suelos, techos y paredes.
///
/// El índice coincide con el `enum` anónimo de `surface_load.h` de la referencia.
const LISTAS: usize = 3;

/// Índice de la lista de suelos.
const LISTA_SUELOS: usize = 0;
/// Índice de la lista de techos.
const LISTA_TECHOS: usize = 1;
/// Índice de la lista de paredes.
const LISTA_PAREDES: usize = 2;

/// La geometría del área repartida en celdas.
///
/// # Por qué índices y no listas enlazadas
///
/// La referencia usa una lista enlazada por celda, con un `SurfaceNode` por entrada. Aquí son
/// dos vectores planos —un rango por celda y clase, y un array de índices— porque el resultado
/// es idéntico y esto no necesita punteros: `rm64-core` es `#![forbid(unsafe_code)]` y sin
/// asignación dinámica (ADR-011, ADR-012). Un array de índices también recorre en orden de
/// memoria, que en el ESP32 se nota.
pub struct SurfacePartition {
    /// `[z][x][lista]`, como en la referencia, que indexa `[cellZ][cellX]`.
    rangos: [[[Rango; LISTAS]; NUM_CELLS]; NUM_CELLS],
    /// Los índices de superficie de todas las celdas, seguidos.
    entradas: [u16; MAX_CELL_ENTRIES],
    /// Cuántas entradas se usan.
    usadas: usize,
    /// Cuántas no cupieron. Ver [`SurfacePartition::construir`].
    perdidas: usize,
}

impl Default for SurfacePartition {
    fn default() -> Self {
        Self::new()
    }
}

/// La celda de una coordenada, para **consultar**.
///
/// Equivalente a `((x + LEVEL_BOUNDARY_MAX) / CELL_SIZE) & NUM_CELLS_INDEX`. Quien llama ya ha
/// comprobado que la coordenada está dentro del mundo, así que la máscara no recorta nada; se
/// deja porque es lo que hace la referencia.
#[must_use]
pub const fn celda_de(coord: i32) -> usize {
    (((coord + LEVEL_BOUNDARY_MAX) / CELL_SIZE) as usize) & (NUM_CELLS - 1)
}

/// La primera celda que toca un triángulo por este eje, para **construir**.
///
/// Equivalente a `lower_cell_index`. Ojo a la asimetría con [`celda_alta`]: esta puede bajar una
/// celda y aquella subir una, y **ninguna de las dos es simétrica de la otra** —una compara
/// contra 50 y la otra contra `CELL_SIZE - 50`—, que es lo que hace que el margen sea de
/// cincuenta unidades a cada lado y no de cien.
fn celda_baja(coord: i32) -> usize {
    let c = (coord + LEVEL_BOUNDARY_MAX).max(0);
    let mut i = c / CELL_SIZE;

    if c % CELL_SIZE < MARGEN_CELDA {
        i -= 1;
    }

    i.clamp(0, NUM_CELLS as i32 - 1) as usize
}

/// La última celda que toca un triángulo por este eje. Ver [`celda_baja`].
fn celda_alta(coord: i32) -> usize {
    let c = (coord + LEVEL_BOUNDARY_MAX).max(0);
    let mut i = c / CELL_SIZE;

    if c % CELL_SIZE > CELL_SIZE - MARGEN_CELDA {
        i += 1;
    }

    i.min(NUM_CELLS as i32 - 1) as usize
}

/// En qué lista cae una superficie.
fn lista_de(surf: &Surface) -> usize {
    match classify_surface(surf.normal.y) {
        SurfaceClass::Floor => LISTA_SUELOS,
        SurfaceClass::Ceiling => LISTA_TECHOS,
        SurfaceClass::Wall => LISTA_PAREDES,
    }
}

/// El rango de celdas que cubre un triángulo: `(x0, x1, z0, z1)`, ambos extremos incluidos.
fn celdas_de(surf: &Surface) -> (usize, usize, usize, usize) {
    let xs = [surf.vertex1[0], surf.vertex2[0], surf.vertex3[0]];
    let zs = [surf.vertex1[2], surf.vertex2[2], surf.vertex3[2]];

    let min_x = i32::from(xs[0].min(xs[1]).min(xs[2]));
    let max_x = i32::from(xs[0].max(xs[1]).max(xs[2]));
    let min_z = i32::from(zs[0].min(zs[1]).min(zs[2]));
    let max_z = i32::from(zs[0].max(zs[1]).max(zs[2]));

    (
        celda_baja(min_x),
        celda_alta(max_x),
        celda_baja(min_z),
        celda_alta(max_z),
    )
}

impl SurfacePartition {
    /// Una rejilla vacía.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            rangos: [[[Rango {
                inicio: 0,
                largo: 0,
            }; LISTAS]; NUM_CELLS]; NUM_CELLS],
            entradas: [0; MAX_CELL_ENTRIES],
            usadas: 0,
            perdidas: 0,
        }
    }

    /// Reparte las superficies en celdas. Devuelve cuántas entradas **no** cupieron.
    ///
    /// # El orden de llegada es el resultado
    ///
    /// `orden_suelos` y `orden_techos` traen los índices ya ordenados como los ordena la
    /// referencia al insertarlos —por la altura del primer vértice, con los empates en orden de
    /// carga—. Recorrerlos en ese orden y **añadir al final** de cada celda deja cada lista
    /// ordenada igual que la inserción ordenada del original, porque una subsecuencia de una
    /// secuencia ordenada sigue ordenada.
    ///
    /// Las paredes no se ordenan (`sortDir` cero en la referencia), así que van en orden de
    /// carga, que es el del propio slice.
    ///
    /// # Lo que sobra se cuenta, no se recorta en silencio
    ///
    /// Si un área gasta más de [`MAX_CELL_ENTRIES`], las entradas que no caben se pierden. El
    /// número devuelto es cuántas: distinto de cero significa **suelos por los que se cae**, y
    /// hay que verlo aquí y no jugando.
    pub fn construir(
        &mut self,
        surfaces: &[Surface],
        orden_suelos: &[u16],
        orden_techos: &[u16],
    ) -> usize {
        self.rangos = [[[Rango {
            inicio: 0,
            largo: 0,
        }; LISTAS]; NUM_CELLS]; NUM_CELLS];
        self.usadas = 0;
        self.perdidas = 0;

        // 1. Cuántas entradas gasta cada (celda, lista). Sin esto no se puede reservar el sitio
        //    de cada lista sin asignar memoria.
        let mut cuenta = [[[0u16; LISTAS]; NUM_CELLS]; NUM_CELLS];
        for surf in surfaces {
            let lista = lista_de(surf);
            let (x0, x1, z0, z1) = celdas_de(surf);
            for fila in &mut cuenta[z0..=z1] {
                for celda in &mut fila[x0..=x1] {
                    celda[lista] = celda[lista].saturating_add(1);
                }
            }
        }

        // 2. Suma acumulada: dónde empieza cada lista.
        let mut cursor = 0usize;
        for (fila_rangos, fila_cuenta) in self.rangos.iter_mut().zip(&cuenta) {
            for (celda_rangos, celda_cuenta) in fila_rangos.iter_mut().zip(fila_cuenta) {
                for (rango, &n) in celda_rangos.iter_mut().zip(celda_cuenta) {
                    let n = n as usize;
                    let cabe = n.min(MAX_CELL_ENTRIES.saturating_sub(cursor));
                    self.perdidas += n - cabe;

                    *rango = Rango {
                        inicio: cursor as u16,
                        largo: 0,
                    };
                    cursor += cabe;
                }
            }
        }
        self.usadas = cursor;

        // 3. Y a colocar, cada clase en su orden. Ver el comentario de la función.
        self.rellena(surfaces, orden_suelos, LISTA_SUELOS);
        self.rellena(surfaces, orden_techos, LISTA_TECHOS);

        // Las paredes van en orden de carga: el mismo del slice.
        for i in 0..surfaces.len() {
            self.coloca(surfaces, i, LISTA_PAREDES);
        }

        self.perdidas
    }

    /// Coloca en su lista las superficies de una clase, en el orden dado.
    fn rellena(&mut self, surfaces: &[Surface], orden: &[u16], lista: usize) {
        for &i in orden {
            self.coloca(surfaces, i as usize, lista);
        }
    }

    /// Añade una superficie al final de su lista en cada celda que toca, si es de esa clase.
    fn coloca(&mut self, surfaces: &[Surface], i: usize, lista: usize) {
        let Some(surf) = surfaces.get(i) else {
            return;
        };
        if lista_de(surf) != lista {
            return;
        }

        let (x0, x1, z0, z1) = celdas_de(surf);
        for fila in &mut self.rangos[z0..=z1] {
            for celda in &mut fila[x0..=x1] {
                let r = &mut celda[lista];
                let cupo = usize::from(r.inicio) + usize::from(r.largo);

                // El sitio ya está reservado por la suma acumulada; solo puede faltar si el
                // área desbordó, y entonces `perdidas` ya lo ha contado.
                if cupo < self.usadas && cupo < MAX_CELL_ENTRIES {
                    self.entradas[cupo] = i as u16;
                    r.largo += 1;
                }
            }
        }
    }

    /// Los índices de la lista de suelos de la celda que contiene `(x, z)`.
    #[must_use]
    pub fn suelos(&self, x: i32, z: i32) -> &[u16] {
        self.lista(x, z, LISTA_SUELOS)
    }

    /// Los de la lista de techos.
    #[must_use]
    pub fn techos(&self, x: i32, z: i32) -> &[u16] {
        self.lista(x, z, LISTA_TECHOS)
    }

    /// Los de la lista de paredes.
    #[must_use]
    pub fn paredes(&self, x: i32, z: i32) -> &[u16] {
        self.lista(x, z, LISTA_PAREDES)
    }

    /// Una lista concreta de la celda que contiene `(x, z)`.
    fn lista(&self, x: i32, z: i32, cual: usize) -> &[u16] {
        let cx = celda_de(x);
        let cz = celda_de(z);
        let r = self.rangos[cz][cx][cual];

        let inicio = usize::from(r.inicio);
        let fin = inicio + usize::from(r.largo);
        self.entradas.get(inicio..fin).unwrap_or(&[])
    }

    /// Cuántas entradas se usan en total. Para pruebas y para medir.
    #[must_use]
    pub const fn entradas_usadas(&self) -> usize {
        self.usadas
    }

    /// Cuántas entradas no cupieron en el último reparto.
    #[must_use]
    pub const fn entradas_perdidas(&self) -> usize {
        self.perdidas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::SurfaceType;

    /// Un triángulo horizontal con los tres vértices a la misma altura.
    fn suelo(x: i16, z: i16, y: i16, lado: i16) -> Surface {
        Surface::new(
            [x, y, z],
            [x, y, z + lado],
            [x + lado, y, z],
            SurfaceType::DEFAULT,
        )
        .expect("el triángulo de prueba no es degenerado")
    }

    /// **Una consulta solo ve la celda que le toca.**
    ///
    /// Es la razón de existir del módulo: sin esto, cada `find_floor` recorre el área entera.
    #[test]
    fn cada_celda_solo_trae_lo_suyo() {
        // Dos triángulos separados por más de una celda.
        let surfaces = [suelo(0, 0, 0, 100), suelo(4000, 4000, 0, 100)];
        let orden: [u16; 2] = [0, 1];

        let mut p = SurfacePartition::new();
        assert_eq!(p.construir(&surfaces, &orden, &[]), 0, "nada se pierde");

        assert_eq!(p.suelos(50, 50), &[0], "solo el de la celda del origen");
        assert_eq!(p.suelos(4050, 4050), &[1], "solo el lejano");
        assert!(
            p.suelos(-4000, -4000).is_empty(),
            "celda vacía, lista vacía"
        );
    }

    /// **Un triángulo que cruza celdas entra en todas las que toca.**
    ///
    /// Si entrara solo en la de su primer vértice, habría agujeros invisibles justo en las
    /// fronteras: Mario se caería por el suelo cada 1.024 unidades.
    #[test]
    fn un_triangulo_grande_entra_en_varias_celdas() {
        // De -1500 a +1500 cruza tres celdas por eje.
        let grande = suelo(-1500, -1500, 0, 3000);
        let mut p = SurfacePartition::new();
        assert_eq!(p.construir(&[grande], &[0], &[]), 0);

        for (x, z) in [(-1400, -1400), (0, 0), (1400, 1400)] {
            assert_eq!(p.suelos(x, z), &[0], "en ({x}, {z}) debería estar");
        }
        assert!(p.entradas_usadas() >= 9, "tres por tres celdas al menos");
    }

    /// **Las tres listas no se mezclan.**
    ///
    /// Buscar suelo no puede ver una pared, ni al revés: una rampa de 45° sería a la vez suelo y
    /// obstáculo y Mario chocaría contra lo que está pisando.
    #[test]
    fn suelos_techos_y_paredes_van_por_separado() {
        let piso = suelo(0, 0, 0, 200);
        // Un triángulo vertical: normal horizontal, o sea pared.
        let pared = Surface::new([0, 0, 0], [0, 200, 0], [200, 0, 0], SurfaceType::DEFAULT)
            .expect("no degenerado");
        // Un techo: el mismo piso con el giro al revés.
        let techo = Surface::new(
            [0, 500, 0],
            [200, 500, 0],
            [0, 500, 200],
            SurfaceType::DEFAULT,
        )
        .expect("no degenerado");

        let surfaces = [piso, pared, techo];
        let mut p = SurfacePartition::new();
        p.construir(&surfaces, &[0], &[2]);

        assert_eq!(p.suelos(50, 50), &[0]);
        assert_eq!(p.techos(50, 50), &[2]);
        assert_eq!(p.paredes(50, 50), &[1]);
    }

    /// **El orden que entra es el que sale, celda a celda.**
    ///
    /// El orden decide qué suelo devuelve una consulta —se para en el primero que sirve—, así
    /// que respetarlo no es cosmético.
    #[test]
    fn la_celda_conserva_el_orden_de_llegada() {
        // Tres suelos en la misma celda, a alturas distintas.
        let surfaces = [
            suelo(10, 10, 0, 50),
            suelo(10, 10, 300, 50),
            suelo(10, 10, 150, 50),
        ];
        // El orden de la referencia para suelos: de más alto a más bajo.
        let orden: [u16; 3] = [1, 2, 0];

        let mut p = SurfacePartition::new();
        p.construir(&surfaces, &orden, &[]);

        assert_eq!(
            p.suelos(20, 20),
            &[1, 2, 0],
            "el orden dado, no el del slice"
        );
    }

    /// **Los bordes de celda llevan margen, y es asimétrico.**
    ///
    /// La referencia baja una celda si la coordenada está a menos de 50 del borde inferior, y
    /// sube una si está a menos de 50 del superior. Sin el margen, una pared justo en la
    /// frontera no la ve la consulta del lado de enfrente.
    #[test]
    fn el_margen_de_celda_es_el_de_la_referencia() {
        // Coordenada de mundo -8192 es el 0 interno.
        assert_eq!(celda_baja(-8192 + 20), 0, "cerca del borde pero ya en la 0");
        assert_eq!(
            celda_baja(-8192 + 1044),
            0,
            "1044 % 1024 = 20 < 50: baja a la 0"
        );
        assert_eq!(celda_baja(-8192 + 1100), 1, "1100 % 1024 = 76: se queda");

        assert_eq!(celda_alta(-8192 + 1000), 1, "1000 > 1024-50: sube a la 1");
        assert_eq!(celda_alta(-8192 + 900), 0, "900 < 974: se queda");
        assert_eq!(celda_alta(8191), NUM_CELLS - 1, "el tope no se pasa");
    }

    /// **Lo que no cabe se cuenta.**
    ///
    /// Un desbordamiento silencioso deja el área con menos suelo del que declara, y eso se
    /// descubre cayéndose. Aquí sale un número.
    #[test]
    fn el_desbordamiento_se_declara() {
        // Un triángulo que cubre el mundo entero gasta las 256 celdas de golpe.
        let enorme = suelo(-8000, -8000, 0, 16000);
        let muchos: [Surface; 40] = [enorme; 40];
        let orden: [u16; 40] = core::array::from_fn(|i| i as u16);

        let mut p = SurfacePartition::new();
        let perdidas = p.construir(&muchos, &orden, &[]);

        // 40 × 256 = 10.240 entradas contra las 8.192 que caben.
        assert_eq!(perdidas, 40 * NUM_CELLS * NUM_CELLS - MAX_CELL_ENTRIES);
        assert_eq!(p.entradas_usadas(), MAX_CELL_ENTRIES);
    }
}
