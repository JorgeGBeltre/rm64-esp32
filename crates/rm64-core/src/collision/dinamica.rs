//! La colisión que se mueve: los triángulos que aportan los objetos, frame a frame.
//!
//! Reimplementación de `load_object_collision_model`, `transform_object_vertices`,
//! `load_object_surfaces` y `clear_dynamic_surfaces` (`engine/surface_load.c`). Ver ADR-002.
//!
//! # Por qué esto no puede vivir en la rejilla del nivel
//!
//! La tentación es meter los triángulos del objeto en [`super::SurfacePartition`] y ya. Se midió,
//! y no cabe por dos motivos independientes:
//!
//! **El coste.** `SurfacePartition::construir` es una reconstrucción total: cuenta, hace suma
//! acumulada sobre las 768 ranuras y coloca en tres pasadas. Meter geometría de objeto obligaría
//! a rehacerla cada frame con `N = estáticos + dinámicos`, o sea a **re-repartir los 2 150
//! triángulos de Big Boo's Haunt que no se han movido**. Medido sobre el anfitrión y llevado al
//! Xtensa con el único ancla de dos puntos que tiene el proyecto: entre 1,0 y 2,8 millones de
//! ciclos por frame, contra los **15 000** que ADR-024 le da a la colisión entera. Entre 69 y 186
//! veces el presupuesto.
//!
//! **La semántica.** Una superficie dinámica no es una estática que se mueve. La referencia las
//! guarda separadas y las **combina con reglas que no son la unión**: el suelo dinámico gana solo
//! si es *estrictamente* más alto, el techo solo si es *estrictamente* más bajo, y las paredes
//! dinámicas se recorren primero, así que se llevan las cuatro plazas de
//! [`super::MAX_WALLS_PER_QUERY`] antes que las del nivel. Mezclarlas en una lista da otras
//! respuestas, y no en un caso raro: en cada plataforma del juego.
//!
//! # Lista enlazada y no reconstrucción, igual que la referencia
//!
//! `add_surface_to_cell` inserta ordenado en la lista de la celda, sin recontar nada. El coste
//! es proporcional a **los triángulos del objeto**, nunca a los del nivel, y limpiar es devolver
//! dos contadores a cero y vaciar 768 cabeceras.
//!
//! Aquí la lista es de índices `u16` y no de punteros, porque este crate es
//! `#![forbid(unsafe_code)]` y sin asignación dinámica (ADR-011, ADR-012). El recorrido y el
//! orden son los mismos.
//!
//! # Y el orden de inserción es el bug, otra vez
//!
//! Se ordena por la altura del **primer vértice**, no por la más alta del triángulo. El original
//! lo anota ahí mismo: es lo que empeora el *Surface Cucking*. Se replica, como en la rejilla
//! estática.

use rm64_math::{Mat4, Vec3f, Vec3s};

use super::particion::{celda_de, CELL_SIZE, LEVEL_BOUNDARY_MAX, NUM_CELLS};
use super::{Surface, SurfaceClass, SurfaceType};

/// Cuántas superficies dinámicas caben a la vez.
///
/// # De dónde sale el número
///
/// Medido con `medir-mundo` sobre las 45 áreas. Si estuvieran cargados **todos** los objetos con
/// colisión del área más poblada —Jolly Roger Bay, área 1— serían 927 triángulos. Pero la
/// referencia no los carga todos: comprueba `marioDist < oCollisionDistance` antes de nada, y ese
/// radio son 1 000 unidades por defecto (`spawn_object.c:272`). Con la puerta puesta, el peor caso
/// de todo el juego son **306 triángulos**, en Distant Dundee Dock área 2, y casi todos son de un
/// solo objeto: el submarino, que trae 304.
///
/// Quinientos doce deja un 67 % de holgura sobre el peor caso medido. Son 22 KiB, frente a los
/// 126,8 KiB que ya ocupa la geometría estática.
///
/// Pasarse no corrompe nada —se cuenta y se dice, ver [`DynamicSurfaces::perdidas`]— pero deja
/// triángulos fuera, o sea plataformas por las que se cae.
pub const MAX_DYNAMIC_SURFACES: usize = 512;

/// Cuántas entradas de celda caben.
///
/// Un triángulo entra en tantas celdas como cubre su caja. Sobre la geometría de la referencia la
/// media es de 3,19 entradas por triángulo; las mallas de objeto son pequeñas y caen por debajo.
/// Dos mil da holgura sobre `512 × 3,19 ≈ 1 633`.
pub const MAX_DYNAMIC_ENTRIES: usize = 2048;

/// Vértices de la malla de objeto más grande del juego.
///
/// La referencia reserva `TerrainData vertexData[600]` en la pila sin saber cuánto hace falta, y
/// se anota a sí misma que **no comprueba límites**. Aquí el número está medido: la malla mayor
/// son 154 vértices, así que 160 sobra y son 960 bytes.
///
/// Se comprueba igual al transformar: una malla que se pasara escribiría fuera, y aquí eso es un
/// `panic` y no memoria ajena — pero mejor que ninguna de las dos cosas es que no ocurra.
pub const MAX_VERTS_POR_MALLA: usize = 160;

/// Centinela de «no hay siguiente» en las listas.
const FIN: u16 = u16::MAX;

/// Un eslabón: la superficie y el siguiente de su celda.
#[derive(Clone, Copy, Debug)]
struct Nodo {
    superficie: u16,
    siguiente: u16,
}

/// Las superficies que aportan los objetos este frame, con su rejilla.
///
/// Se rebobina entera al principio de cada frame. Ver [`DynamicSurfaces::limpiar`].
pub struct DynamicSurfaces {
    superficies: [Surface; MAX_DYNAMIC_SURFACES],
    /// De quién es cada superficie, en el mismo orden.
    ///
    /// Va **aparte** y no dentro de `Surface` para no engordar las 2 300 estáticas, que nunca
    /// tienen dueño, con dos bytes que no usan. Son 4,6 KiB de diferencia.
    dueños: [u16; MAX_DYNAMIC_SURFACES],
    usadas: usize,

    /// La cabeza de la lista de cada celda y clase. `[z][x][clase]`, como la referencia.
    cabezas: [[[u16; 3]; NUM_CELLS]; NUM_CELLS],
    nodos: [Nodo; MAX_DYNAMIC_ENTRIES],
    nodos_usados: usize,

    /// Superficies que no cupieron.
    perdidas: usize,
    /// Entradas de celda que no cupieron.
    entradas_perdidas: usize,
}

/// Índice de la lista de suelos.
const LISTA_SUELOS: usize = 0;
/// Índice de la lista de techos.
const LISTA_TECHOS: usize = 1;
/// Índice de la lista de paredes.
const LISTA_PAREDES: usize = 2;

impl Default for DynamicSurfaces {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicSurfaces {
    /// Un depósito vacío, como **constante**.
    ///
    /// # Por qué existe además de [`DynamicSurfaces::new`]
    ///
    /// Porque `new()` es una llamada, y una llamada que devuelve cincuenta y cuatro kilobytes los
    /// construye **en la pila** de quien la invoca antes de copiarlos a su sitio. En el PC eso no
    /// se nota; en el ESP32-S3 la pila del núcleo 0 es lo que sobra de la DRAM —unos veinte
    /// kilobytes— y el prólogo de `inicializa_el_juego` reservaba 54 288 bytes, con el resultado
    /// de un bucle de arranque sin una sola línea por la UART.
    ///
    /// Con la constante, el valor vive en `.rodata` —o sea en flash— y llega por copia. Es el
    /// mismo motivo por el que existen `LevelSurfaces::VACIAS` y `ObjectPool::VACIO`.
    pub const VACIAS: Self = Self::new();

    /// Un depósito vacío.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            superficies: [Surface::VACIA; MAX_DYNAMIC_SURFACES],
            dueños: [0; MAX_DYNAMIC_SURFACES],
            usadas: 0,
            cabezas: [[[FIN; 3]; NUM_CELLS]; NUM_CELLS],
            nodos: [Nodo {
                superficie: 0,
                siguiente: FIN,
            }; MAX_DYNAMIC_ENTRIES],
            nodos_usados: 0,
            perdidas: 0,
            entradas_perdidas: 0,
        }
    }

    /// Rebobina el depósito. Equivalente a `clear_dynamic_surfaces`.
    ///
    /// # No borra memoria
    ///
    /// La referencia devuelve los contadores al corte estático y pone a `NULL` las cabeceras; no
    /// toca ni una superficie. Aquí igual: dos contadores a cero y 768 cabeceras al centinela.
    /// Las superficies viejas siguen escritas y no las alcanza nadie, porque ninguna lista las
    /// nombra.
    ///
    /// Es O(768) y no O(superficies), que es exactamente lo que hace que esto quepa.
    pub fn limpiar(&mut self) {
        self.usadas = 0;
        self.nodos_usados = 0;
        self.perdidas = 0;
        self.entradas_perdidas = 0;
        for fila in &mut self.cabezas {
            for celda in fila {
                *celda = [FIN; 3];
            }
        }
    }

    /// Cuántas superficies hay cargadas.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.usadas
    }

    /// Si no hay ninguna.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.usadas == 0
    }

    /// Cuántas superficies no cupieron este frame.
    ///
    /// Distinto de cero significa que hay plataformas sin colisión. Es un dato de presupuesto,
    /// no un error del que recuperarse: ver [`MAX_DYNAMIC_SURFACES`].
    #[must_use]
    pub const fn perdidas(&self) -> usize {
        self.perdidas
    }

    /// Cuántas entradas de celda no cupieron.
    #[must_use]
    pub const fn entradas_perdidas(&self) -> usize {
        self.entradas_perdidas
    }

    /// Cuántas entradas de celda se están usando.
    ///
    /// Es el número que hay que vigilar contra [`MAX_DYNAMIC_ENTRIES`], y no el de superficies:
    /// un triángulo grande entra en varias celdas, así que las entradas se agotan antes que las
    /// superficies.
    #[must_use]
    pub const fn entradas(&self) -> usize {
        self.nodos_usados
    }

    /// Las superficies cargadas, para consultarlas.
    #[must_use]
    pub fn superficies(&self) -> &[Surface] {
        &self.superficies[..self.usadas]
    }

    /// De quién es la superficie `i`, si la hay.
    #[must_use]
    pub fn dueño(&self, i: usize) -> Option<u16> {
        (i < self.usadas).then(|| self.dueños[i])
    }

    /// La matriz de un objeto, como la construye la referencia.
    ///
    /// `obj_build_transform_from_pos_and_angle` toma la posición y **los tres ángulos** —pitch,
    /// yaw y roll— y llama a `mtxf_rotate_zxy_and_translate`. No es solo el rumbo: por eso una
    /// plataforma inclinada colisiona inclinada.
    #[must_use]
    pub fn transformacion(pos: Vec3f, angulos: Vec3s) -> Mat4 {
        Mat4::rotate_zxy_and_translate(pos, angulos)
    }

    /// Carga la malla de un objeto ya transformada. Equivalente al cuerpo de
    /// `load_object_collision_model` una vez pasada su puerta.
    ///
    /// Devuelve cuántos triángulos entraron.
    ///
    /// # Los vértices se truncan a `s16`, y eso importa
    ///
    /// La referencia los guarda en `TerrainData`, que es `s16`. Un objeto a más de 32 767
    /// unidades del origen ve su colisión dar la vuelta, igual que le pasa a la consulta en
    /// [`super::trunca_coord`]. Se replica: el truncado va aquí y no en el motor de arriba.
    pub fn cargar_malla(
        &mut self,
        malla: &rm64_assets::behaviors::ObjectCollisionMesh,
        transform: &Mat4,
        dueño: u16,
    ) -> usize {
        // Los vértices transformados, en la pila. La referencia usa 600 sin saber por qué; aquí
        // la cota está medida (`MAX_VERTS_POR_MALLA`).
        let mut vertices = [[0_i16; 3]; MAX_VERTS_POR_MALLA];
        let n = malla.verts.len().min(MAX_VERTS_POR_MALLA);

        for (destino, v) in vertices.iter_mut().zip(&malla.verts[..n]) {
            *destino = transforma_vertice(*v, transform);
        }

        let mut entraron = 0;
        for &(a, b, c, tipo) in malla.tris {
            // Un índice fuera de la malla no puede ocurrir —`build.rs` lo comprueba al
            // extraer—, pero la malla también podría venir recortada por `MAX_VERTS_POR_MALLA`.
            let (Some(&v1), Some(&v2), Some(&v3)) = (
                vertices.get(a as usize),
                vertices.get(b as usize),
                vertices.get(c as usize),
            ) else {
                continue;
            };
            if a as usize >= n || b as usize >= n || c as usize >= n {
                continue;
            }

            // Un triángulo degenerado no tiene plano, y aquí sale de un objeto que pudo quedar
            // aplastado por su propia escala. La referencia también lo descarta.
            let Some(surf) = Surface::new(v1, v2, v3, SurfaceType(tipo)) else {
                continue;
            };

            if self.añadir(surf, dueño) {
                entraron += 1;
            }
        }

        entraron
    }

    /// Mete una superficie en el depósito y en las celdas que cubre.
    fn añadir(&mut self, surf: Surface, dueño: u16) -> bool {
        if self.usadas >= MAX_DYNAMIC_SURFACES {
            self.perdidas += 1;
            return false;
        }

        let idx = self.usadas;
        self.superficies[idx] = surf;
        self.dueños[idx] = dueño;
        self.usadas += 1;

        self.repartir_en_celdas(idx as u16, &surf);
        true
    }

    /// Mete la superficie en la lista de cada celda que toca su caja.
    ///
    /// El rango de celdas y el margen de ±50 son los de la rejilla estática: ver
    /// `SurfacePartition`. Un triángulo que quede fuera del mundo no entra en ninguna celda, y
    /// eso es lo correcto — la referencia tampoco lo mete.
    fn repartir_en_celdas(&mut self, idx: u16, surf: &Surface) {
        let (min_x, max_x) = extremos(surf.vertex1[0], surf.vertex2[0], surf.vertex3[0]);
        let (min_z, max_z) = extremos(surf.vertex1[2], surf.vertex2[2], surf.vertex3[2]);

        let Some((cx0, cx1)) = rango_de_celdas(min_x, max_x) else {
            return;
        };
        let Some((cz0, cz1)) = rango_de_celdas(min_z, max_z) else {
            return;
        };

        for cz in cz0..=cz1 {
            for cx in cx0..=cx1 {
                if !self.insertar_en_celda(cx, cz, idx, surf) {
                    self.entradas_perdidas += 1;
                    return;
                }
            }
        }
    }

    /// Inserción ordenada en la lista de una celda. Equivalente a `add_surface_to_cell`.
    ///
    /// # El orden es el de la referencia, con su bug incluido
    ///
    /// Se ordena por `vertex1[1] * sentido`: de mayor a menor para suelos, de menor a mayor para
    /// techos, y en orden de llegada para paredes. Se rompe el bucle solo cuando la prioridad es
    /// **estrictamente** mayor, así que los empates conservan el orden de llegada.
    ///
    /// Es la altura del *primer* vértice y no la mayor del triángulo. El original se anota a sí
    /// mismo que `upperY` sería mejor. No se mejora: de este orden depende qué superficie
    /// devuelve cada consulta.
    fn insertar_en_celda(&mut self, cx: usize, cz: usize, idx: u16, surf: &Surface) -> bool {
        if self.nodos_usados >= MAX_DYNAMIC_ENTRIES {
            return false;
        }

        let (lista, sentido) = match super::classify_surface(surf.normal.y) {
            SurfaceClass::Floor => (LISTA_SUELOS, 1_i32),
            SurfaceClass::Ceiling => (LISTA_TECHOS, -1_i32),
            SurfaceClass::Wall => (LISTA_PAREDES, 0_i32),
        };

        let prioridad = i32::from(surf.vertex1[1]) * sentido;

        let nuevo = self.nodos_usados as u16;
        self.nodos_usados += 1;

        // Buscar el sitio. `anterior` es `None` mientras se va a insertar en cabeza.
        let mut anterior: Option<u16> = None;
        let mut actual = self.cabezas[cz][cx][lista];

        while actual != FIN {
            let nodo = self.nodos[actual as usize];
            let otra = &self.superficies[nodo.superficie as usize];
            if prioridad > i32::from(otra.vertex1[1]) * sentido {
                break;
            }
            anterior = Some(actual);
            actual = nodo.siguiente;
        }

        self.nodos[nuevo as usize] = Nodo {
            superficie: idx,
            siguiente: actual,
        };

        match anterior {
            Some(p) => self.nodos[p as usize].siguiente = nuevo,
            None => self.cabezas[cz][cx][lista] = nuevo,
        }

        true
    }

    /// Los suelos dinámicos de una celda, en su orden.
    #[must_use]
    pub fn suelos_en(&self, x: i32, z: i32) -> ListaDeCelda<'_> {
        self.lista(LISTA_SUELOS, x, z)
    }

    /// Los techos dinámicos de una celda.
    #[must_use]
    pub fn techos_en(&self, x: i32, z: i32) -> ListaDeCelda<'_> {
        self.lista(LISTA_TECHOS, x, z)
    }

    /// Las paredes dinámicas de una celda.
    #[must_use]
    pub fn paredes_en(&self, x: i32, z: i32) -> ListaDeCelda<'_> {
        self.lista(LISTA_PAREDES, x, z)
    }

    fn lista(&self, cual: usize, x: i32, z: i32) -> ListaDeCelda<'_> {
        // Fuera del mundo no hay celda. La rejilla estática lo comprueba antes de llamar; aquí
        // se comprueba también porque las dos rutas son independientes.
        if !dentro(x) || !dentro(z) {
            return ListaDeCelda {
                nodos: &self.nodos,
                actual: FIN,
            };
        }
        ListaDeCelda {
            nodos: &self.nodos,
            actual: self.cabezas[celda_de(z)][celda_de(x)][cual],
        }
    }
}

/// Recorre la lista de una celda devolviendo índices de superficie.
pub struct ListaDeCelda<'a> {
    nodos: &'a [Nodo],
    actual: u16,
}

impl Iterator for ListaDeCelda<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        if self.actual == FIN {
            return None;
        }
        let nodo = self.nodos[self.actual as usize];
        self.actual = nodo.siguiente;
        Some(nodo.superficie as usize)
    }
}

/// Si una coordenada cae dentro del mundo.
fn dentro(c: i32) -> bool {
    c > -LEVEL_BOUNDARY_MAX && c < LEVEL_BOUNDARY_MAX
}

/// Mínimo y máximo de tres.
fn extremos(a: i16, b: i16, c: i16) -> (i32, i32) {
    let (a, b, c) = (i32::from(a), i32::from(b), i32::from(c));
    (a.min(b).min(c), a.max(b).max(c))
}

/// El rango de celdas que cubre un intervalo, con el margen de la referencia.
///
/// Devuelve `None` si el intervalo cae entero fuera del mundo.
fn rango_de_celdas(min: i32, max: i32) -> Option<(usize, usize)> {
    if max <= -LEVEL_BOUNDARY_MAX || min >= LEVEL_BOUNDARY_MAX {
        return None;
    }

    let c0 = celda_recortada(min);
    let c1 = celda_recortada(max);
    Some((c0.min(c1), c0.max(c1)))
}

/// La celda de una coordenada, recortada al mundo.
fn celda_recortada(c: i32) -> usize {
    let c = c.clamp(-LEVEL_BOUNDARY_MAX + 1, LEVEL_BOUNDARY_MAX - 1);
    (((c + LEVEL_BOUNDARY_MAX) / CELL_SIZE) as usize).min(NUM_CELLS - 1)
}

/// Un vértice de modelo llevado al mundo.
///
/// # La convención es de FILA, como la referencia
///
/// `x' = vx·m[0][0] + vy·m[1][0] + vz·m[2][0] + m[3][0]`. Multiplicar por columnas da otra
/// matriz —la traspuesta— y una plataforma girada al revés.
fn transforma_vertice(v: [i16; 3], m: &Mat4) -> [i16; 3] {
    let (vx, vy, vz) = (f32::from(v[0]), f32::from(v[1]), f32::from(v[2]));
    let f = &m.0;

    let x = vx * f[0][0] + vy * f[1][0] + vz * f[2][0] + f[3][0];
    let y = vx * f[0][1] + vy * f[1][1] + vz * f[2][1] + f[3][1];
    let z = vx * f[0][2] + vy * f[1][2] + vz * f[2][2] + f[3][2];

    // A `s16`, con la vuelta incluida. Ver la nota de `cargar_malla`.
    [trunca(x), trunca(y), trunca(z)]
}

/// `f32` a `s16` truncando hacia cero y dando la vuelta, como el `cvt.w.s` de MIPS.
///
/// El cast directo de Rust **satura**, que es otra cosa: un objeto lejos del origen quedaría
/// pegado al borde en vez de aparecer al otro lado.
fn trunca(v: f32) -> i16 {
    v as i32 as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una losa horizontal de 200×200 en espacio de modelo: dos triángulos, cuatro vértices.
    ///
    /// Los datos son `'static` porque la tabla real lo es: `ObjectCollisionMesh` presta rodajas
    /// de la tabla generada, no las posee.
    const LOSA: rm64_assets::behaviors::ObjectCollisionMesh =
        rm64_assets::behaviors::ObjectCollisionMesh {
            verts: &[
                [-100, 0, -100],
                [-100, 0, 100],
                [100, 0, -100],
                [100, 0, 100],
            ],
            // Devanado antihorario visto desde arriba, para que la normal salga hacia +Y y las
            // dos caigan en la lista de suelos.
            tris: &[(0, 1, 2, 0), (1, 3, 2, 0)],
        };

    /// **Limpiar no borra superficies, solo las hace inalcanzables.**
    ///
    /// Es la propiedad que hace que esto quepa: la referencia devuelve contadores a cero en vez
    /// de recorrer la memoria, y por eso limpiar cuesta lo mismo con una superficie que con
    /// quinientas.
    #[test]
    fn limpiar_es_rebobinar_y_no_borrar() {
        let mut d = DynamicSurfaces::new();

        let n = d.cargar_malla(&LOSA, &Mat4::IDENTITY, 7);
        assert_eq!(n, 2, "los dos triángulos de la losa");
        assert_eq!(d.len(), 2);
        assert!(d.suelos_en(0, 0).next().is_some());

        d.limpiar();

        assert_eq!(d.len(), 0);
        assert!(d.is_empty());
        assert!(
            d.suelos_en(0, 0).next().is_none(),
            "tras limpiar no debe quedar ninguna alcanzable"
        );
    }

    /// **La malla llega donde la pone su matriz.**
    #[test]
    fn la_matriz_mueve_la_colision() {
        let mut d = DynamicSurfaces::new();

        d.cargar_malla(&LOSA, &Mat4::from_translation(3000.0, 500.0, 3000.0), 0);

        assert_eq!(d.len(), 2);
        // La losa está en (3000, 500, 3000): su celda, no la del origen.
        assert!(
            d.suelos_en(3000, 3000).next().is_some(),
            "tendría que estar en la celda de su posición"
        );
        assert!(
            d.suelos_en(0, 0).next().is_none(),
            "y no en la del origen, que es donde estaba en espacio de modelo"
        );

        let s = &d.superficies()[0];
        assert_eq!(s.vertex1[1], 500, "la altura sale de la traslación");
    }

    /// **El dueño viaja con la superficie.**
    ///
    /// Sin esto no se puede saber sobre qué plataforma está Mario, que es lo que hace que viaje
    /// con ella. Todavía no lo consume nadie; el dato tiene que estar antes.
    #[test]
    fn cada_superficie_sabe_de_quien_es() {
        let mut d = DynamicSurfaces::new();

        d.cargar_malla(&LOSA, &Mat4::IDENTITY, 3);
        d.cargar_malla(&LOSA, &Mat4::from_translation(2000.0, 0.0, 0.0), 9);

        assert_eq!(d.dueño(0), Some(3));
        assert_eq!(d.dueño(1), Some(3));
        assert_eq!(d.dueño(2), Some(9));
        assert_eq!(d.dueño(4), None, "fuera de lo cargado no hay dueño");
    }

    /// **Pasarse de capacidad se cuenta, no se ignora ni revienta.**
    #[test]
    fn el_desbordamiento_se_cuenta() {
        let mut d = DynamicSurfaces::new();

        // Cada carga mete dos. Con más de la mitad del depósito de cargas, sobra.
        for i in 0..=MAX_DYNAMIC_SURFACES {
            d.cargar_malla(&LOSA, &Mat4::from_translation(i as f32, 0.0, 0.0), 0);
        }

        assert_eq!(d.len(), MAX_DYNAMIC_SURFACES);
        assert!(d.perdidas() > 0, "las que no cupieron tienen que constar");
    }

    /// **Los suelos de una celda salen ordenados de más alto a más bajo.**
    ///
    /// Por la altura del PRIMER vértice, que es lo que hace la referencia. Ver
    /// `insertar_en_celda`.
    #[test]
    fn los_suelos_salen_de_mas_alto_a_mas_bajo() {
        let mut d = DynamicSurfaces::new();

        // A propósito en desorden: 100, luego 300, luego 200.
        for altura in [100.0, 300.0, 200.0] {
            d.cargar_malla(&LOSA, &Mat4::from_translation(0.0, altura, 0.0), 0);
        }

        // Sin `Vec`: este crate no asigna (ADR-012), y las pruebas corren el mismo código.
        let mut alturas = [0_i16; 8];
        let mut n = 0;
        for i in d.suelos_en(0, 0) {
            alturas[n] = d.superficies()[i].vertex1[1];
            n += 1;
        }

        assert_eq!(n, 6, "tres losas de dos triángulos");
        assert!(
            alturas[..n].windows(2).all(|p| p[0] >= p[1]),
            "de mayor a menor: {:?}",
            &alturas[..n]
        );
        assert_eq!(alturas[0], 300, "la más alta primero");
        assert_eq!(alturas[n - 1], 100, "y la más baja al final");
    }
}
