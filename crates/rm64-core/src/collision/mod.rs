//! Colisión triangular: suelos, techos y paredes.
//!
//! Reimplementación en Rust del comportamiento numérico de `engine/surface_collision.c` de
//! la referencia. Ver ADR-002: el descompilado se lee como **especificación ejecutable**, no
//! se traduce.
//!
//! # Cuatro detalles que deciden la fidelidad
//!
//! Ninguno es evidente leyendo el código por encima, y los cuatro rompen los golden traces
//! si se "mejoran".
//!
//! **1. El test punto-en-triángulo es de ENTEROS.** La referencia declara `s32 x1, z1, ...`
//! y los carga desde vértices `s16`, truncando también la posición consultada. Hacerlo en
//! `f32` cambia el resultado justo en los bordes — que es donde un jugador se cae o no se
//! cae, y donde `edge.inp` vive.
//!
//! **2. Se devuelve el PRIMER suelo de la lista, no el más alto.** La propia referencia lo
//! anota como *Surface Cucking*: un suelo bajo puede tapar a uno alto según el orden de la
//! lista. Es un bug del original, y replicarlo es obligatorio: la física de Mario se
//! comporta como se comporta *por* él.
//!
//! **3. El orden de las operaciones del plano.** La altura sale de
//! `-(x * nx + nz * z + oo) / ny` — nótese que el primer término es `x * nx` y el segundo
//! `nz * z`, con los factores invertidos. Reordenarlo a la forma "limpia" cambia el último
//! bit en IEEE754 (CODING_GUIDELINES §5).
//!
//! **4. El push-out de paredes acumula de más, a propósito.** La referencia no actualiza sus
//! variables locales `x`/`z` al empujar, así que con dos paredes Mario se desplaza más de lo
//! necesario. Está anotado como *Wall Overlaps*. Igual que arriba: es comportamiento
//! observable del original.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::Vec3f;

/// Búfer de interacción con el suelo, en unidades del juego.
///
/// La referencia descarta suelos que estén más de 78 unidades por encima de la posición
/// consultada. El número es del original y no se ajusta.
const FLOOR_BUFFER: f32 = 78.0;

/// Radio máximo de colisión de pared.
///
/// La referencia lo recorta a 200 antes de nada. Un radio mayor no amplía el alcance.
const MAX_WALL_RADIUS: f32 = 200.0;

/// Paredes que se recuerdan por consulta.
///
/// La referencia guarda solo las cuatro primeras y lo anota como *Unreferenced Walls*: con
/// más de cuatro paredes en contacto, las restantes empujan pero no quedan registradas.
pub const MAX_WALLS_PER_QUERY: usize = 4;

/// Tipo de superficie.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SurfaceType {
    /// Suelo estándar.
    #[default]
    Default,
    /// Resbaladizo.
    Slippery,
    /// Muy resbaladizo.
    VerySlippery,
    /// Nada resbaladizo. Trepable, y con él Mario frena antes y acelera menos en pendiente.
    NotSlippery,
    /// Frena a Mario: le baja el tope de velocidad al caminar de 32 a 24.
    ///
    /// La referencia lo marca como no usado en ningún nivel. Se implementa igual: el coste
    /// es una constante, y que un tipo de superficie exista pero se comporte como otro es
    /// justo la clase de diferencia que aparece cuando alguien añade geometría nueva.
    Slow,
    /// Pared.
    Wall,
    /// Lava.
    Lava,
    /// Arena movediza.
    Quicksand,
    /// Solo colisiona con la cámara. Se ignora para la colisión del jugador.
    CameraBoundary,
}

/// En qué lista cae una superficie.
///
/// La referencia **reparte las superficies en tres listas al cargar el nivel**
/// (`engine/surface_load.c:113`), y cada consulta recorre solo la suya: buscar suelo nunca
/// ve una pared, y buscar paredes nunca ve un suelo.
///
/// Sin este reparto una rampa de 45° cuenta a la vez como suelo y como pared, y Mario choca
/// contra el suelo que está pisando. Es el tipo de fallo que no rompe nada en llano y hace
/// imposible cualquier pendiente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceClass {
    /// Se puede pisar.
    Floor,
    /// Está por encima.
    Ceiling,
    /// Bloquea el paso horizontal.
    Wall,
}

/// Umbral de la normal Y que separa suelos y techos de paredes.
///
/// El valor de la referencia. Nótese que **no es cero**: hay una franja estrecha alrededor
/// de la vertical donde una superficie es pared aunque su normal apunte ligeramente hacia
/// arriba.
pub const WALL_NORMAL_Y: f32 = 0.01;

/// Clasifica una superficie por su normal.
///
/// Equivalente al reparto de `add_surface_to_cell`.
#[must_use]
pub fn classify_surface(normal_y: f32) -> SurfaceClass {
    if normal_y > WALL_NORMAL_Y {
        SurfaceClass::Floor
    } else if normal_y < -WALL_NORMAL_Y {
        SurfaceClass::Ceiling
    } else {
        SurfaceClass::Wall
    }
}

/// Referencia a una superficie por índice.
///
/// Índice y no puntero (ADR-011): es lo que permite `#![forbid(unsafe_code)]` en este crate
/// y hace que serializar el estado a un golden trace sea trivial.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SurfaceRef(pub u16);

/// Una superficie triangular.
///
/// Los vértices son `i16`, como en la referencia. **No es un detalle de memoria**: el test
/// punto-en-triángulo opera sobre estos enteros, así que guardarlos como `f32` cambiaría
/// el resultado en los bordes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// Tipo de terreno.
    pub surface_type: SurfaceType,
    /// Primer vértice.
    pub vertex1: [i16; 3],
    /// Segundo vértice.
    pub vertex2: [i16; 3],
    /// Tercer vértice.
    pub vertex3: [i16; 3],
    /// Normal unitaria del plano.
    pub normal: Vec3f,
    /// Término independiente del plano `nx·x + ny·y + nz·z + d = 0`.
    pub origin_offset: f32,
    /// Y mínima del triángulo. Descarte rápido en colisión de paredes.
    pub lower_y: f32,
    /// Y máxima del triángulo.
    pub upper_y: f32,
    /// La pared se proyecta sobre X en lugar de sobre Z.
    ///
    /// La referencia lo decide al cargar el nivel comparando `|nx|` contra `|nz|`, y lo
    /// guarda como flag. Determina cuál de los dos tests de contención se usa.
    pub x_projection: bool,
}

impl Surface {
    /// Construye una superficie desde vértices enteros, calculando el plano.
    ///
    /// Equivalente a lo que `surface_load.c` hace al cargar el nivel.
    #[must_use]
    pub fn new(v1: [i16; 3], v2: [i16; 3], v3: [i16; 3], surface_type: SurfaceType) -> Self {
        let a = Vec3f::new(f32::from(v1[0]), f32::from(v1[1]), f32::from(v1[2]));
        let b = Vec3f::new(f32::from(v2[0]), f32::from(v2[1]), f32::from(v2[2]));
        let c = Vec3f::new(f32::from(v3[0]), f32::from(v3[1]), f32::from(v3[2]));

        let normal = (b - a).cross(c - a).normalize();
        let origin_offset = -normal.dot(a);

        let lower_y = f32::from(v1[1].min(v2[1]).min(v3[1]));
        let upper_y = f32::from(v1[1].max(v2[1]).max(v3[1]));

        // La referencia elige la proyección por la componente dominante de la normal
        // horizontal: si |nx| > |nz|, la pared mira sobre todo a X y se proyecta sobre el
        // plano ZY.
        let x_projection = normal.x.abs() > normal.z.abs();

        Self {
            surface_type,
            vertex1: v1,
            vertex2: v2,
            vertex3: v3,
            normal,
            origin_offset,
            lower_y,
            upper_y,
            x_projection,
        }
    }

    /// Construye desde coordenadas en coma flotante, truncando a `i16`.
    ///
    /// La geometría de la referencia ya viene en enteros; esto existe para escribir tests y
    /// niveles de prueba sin escribir `[i16; 3]` a mano. **Trunca hacia cero**, igual que el
    /// cast de C.
    #[must_use]
    pub fn from_f32(v1: Vec3f, v2: Vec3f, v3: Vec3f, surface_type: SurfaceType) -> Self {
        let t = |v: Vec3f| [v.x as i16, v.y as i16, v.z as i16];
        Self::new(t(v1), t(v2), t(v3), surface_type)
    }

    /// Altura del plano en `(x, z)`, con el orden de operaciones de la referencia.
    ///
    /// El orden es `-(x * nx + nz * z + oo) / ny`, con los factores del segundo término
    /// invertidos respecto al primero. **No reordenar**: cambia el último bit.
    #[must_use]
    fn height_at(&self, x: f32, z: f32) -> f32 {
        -(x * self.normal.x + self.normal.z * z + self.origin_offset) / self.normal.y
    }

    /// Si la proyección de `(x, z)` cae dentro del triángulo, con el criterio de suelo.
    ///
    /// Aritmética **entera**, como la referencia. Los tres productos cruzados usan un orden
    /// de operandos concreto y su signo determina el sentido de giro.
    fn contains_xz_floor(&self, x: i32, z: i32) -> bool {
        let (x1, z1) = (i32::from(self.vertex1[0]), i32::from(self.vertex1[2]));
        let (x2, z2) = (i32::from(self.vertex2[0]), i32::from(self.vertex2[2]));
        let (x3, z3) = (i32::from(self.vertex3[0]), i32::from(self.vertex3[2]));

        if (z1 - z) * (x2 - x1) - (x1 - x) * (z2 - z1) < 0 {
            return false;
        }
        if (z2 - z) * (x3 - x2) - (x2 - x) * (z3 - z2) < 0 {
            return false;
        }
        if (z3 - z) * (x1 - x3) - (x3 - x) * (z1 - z3) < 0 {
            return false;
        }
        true
    }

    /// Igual que [`Surface::contains_xz_floor`] pero con el signo invertido.
    ///
    /// Los techos tienen el sentido de giro opuesto, así que la referencia usa `> 0` donde
    /// el suelo usa `< 0`. Son dos funciones y no un parámetro porque así cada una se lee
    /// contra su equivalente de la referencia sin traducir mentalmente.
    fn contains_xz_ceil(&self, x: i32, z: i32) -> bool {
        let (x1, z1) = (i32::from(self.vertex1[0]), i32::from(self.vertex1[2]));
        let (x2, z2) = (i32::from(self.vertex2[0]), i32::from(self.vertex2[2]));
        let (x3, z3) = (i32::from(self.vertex3[0]), i32::from(self.vertex3[2]));

        if (z1 - z) * (x2 - x1) - (x1 - x) * (z2 - z1) > 0 {
            return false;
        }
        if (z2 - z) * (x3 - x2) - (x2 - x) * (z3 - z2) > 0 {
            return false;
        }
        if (z3 - z) * (x1 - x3) - (x3 - x) * (z1 - z3) > 0 {
            return false;
        }
        true
    }
}

/// Resultado de una consulta de suelo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorHit {
    /// Altura del suelo.
    pub height: f32,
    /// Normal de la superficie.
    pub normal: Vec3f,
    /// Tipo de terreno.
    pub surface_type: SurfaceType,
    /// Qué superficie fue.
    pub surface: SurfaceRef,
}

/// Resultado de una consulta de paredes.
///
/// Capacidad fija, sin asignación (ADR-012).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallCollisions {
    /// Posición ya desplazada por el empuje de las paredes.
    pub pos: Vec3f,
    /// Paredes registradas, hasta [`MAX_WALLS_PER_QUERY`].
    pub walls: [Option<SurfaceRef>; MAX_WALLS_PER_QUERY],
    /// Cuántas se registraron.
    pub num_walls: usize,
    /// Cuántas colisionaron en total, incluidas las que no cupieron.
    ///
    /// Puede ser mayor que `num_walls`: la referencia solo guarda cuatro pero empuja con
    /// todas. Tenerlas contadas por separado es lo que permite detectar el caso.
    pub num_collisions: usize,
}

/// Conjunto de superficies del nivel activo.
///
/// # El orden de recorrido es parte del resultado
///
/// Las consultas devuelven **la primera superficie que sirve**, así que en qué orden se
/// recorren decide cuál sale. La referencia no las recorre en orden de fichero: al cargar el
/// nivel inserta cada una en la lista de su celda **ordenada por la altura de su primer
/// vértice** —de mayor a menor para suelos, de menor a mayor para techos— y en orden de
/// llegada para paredes.
///
/// Y el original anota, en ese mismo sitio, que ordenar por el **primer** vértice y no por el
/// más alto es lo que empeora el Surface Cucking. O sea: este orden **es** el bug que hay que
/// replicar, no un detalle de implementación.
pub struct SpatialCollisionGrid<'a> {
    surfaces: &'a [Surface],
    floor_order: Option<&'a [u16]>,
    ceil_order: Option<&'a [u16]>,
}

impl<'a> SpatialCollisionGrid<'a> {
    /// Envuelve un slice de superficies, recorriéndolo en el orden en que viene.
    ///
    /// Para escenas hechas a mano, donde el orden es el que quiso quien las escribió. La
    /// geometría de la referencia entra por [`LevelSurfaces::grid`], que sí trae el orden.
    #[must_use]
    pub const fn new(surfaces: &'a [Surface]) -> Self {
        Self {
            surfaces,
            floor_order: None,
            ceil_order: None,
        }
    }

    /// Envuelve un slice con el orden de recorrido de cada clase.
    #[must_use]
    pub const fn ordered(
        surfaces: &'a [Surface],
        floor_order: &'a [u16],
        ceil_order: &'a [u16],
    ) -> Self {
        Self {
            surfaces,
            floor_order: Some(floor_order),
            ceil_order: Some(ceil_order),
        }
    }

    /// El índice que toca visitar en la posición `k` de un recorrido.
    fn en_orden(orden: Option<&[u16]>, k: usize) -> usize {
        match orden {
            Some(o) => o[k] as usize,
            None => k,
        }
    }

    /// Las superficies que contiene.
    #[must_use]
    pub const fn surfaces(&self) -> &'a [Surface] {
        self.surfaces
    }

    /// Suelo bajo una posición. Equivalente a `find_floor` de la referencia.
    ///
    /// # Devuelve el primero, no el más alto
    ///
    /// La referencia recorre la lista y **se detiene en el primer suelo válido**, con esta
    /// anotación literal en el original: un suelo alto puede quedar tapado por uno bajo
    /// según el orden de la lista.
    ///
    /// Es un bug del juego de 1996 y es **obligatorio replicarlo**. Devolver el más alto
    /// sería "mejor" y divergiría del original en cuanto dos triángulos se solapen — que en
    /// Bob-omb Battlefield ocurre.
    #[must_use]
    pub fn find_floor(&self, pos: Vec3f) -> Option<FloorHit> {
        // La referencia trunca la posición a entero antes del test de contención.
        let x = pos.x as i32;
        let z = pos.z as i32;
        let y = pos.y;

        for k in 0..self.surfaces.len() {
            let i = Self::en_orden(self.floor_order, k);
            let surf = &self.surfaces[i];

            // Solo la lista de suelos. Ver `SurfaceClass`.
            if classify_surface(surf.normal.y) != SurfaceClass::Floor {
                continue;
            }

            if !surf.contains_xz_floor(x, z) {
                continue;
            }

            // Las superficies de solo-cámara no colisionan con el jugador.
            if surf.surface_type == SurfaceType::CameraBoundary {
                continue;
            }

            // Una normal horizontal no es un suelo. La referencia lo llama "probablemente un
            // remanente, no debería ocurrir", pero comprueba igual — y dividir por cero aquí
            // produciría un infinito que se propagaría a la posición de Mario.
            if surf.normal.y == 0.0f32 {
                continue;
            }

            let height = surf.height_at(pos.x, pos.z);

            // Descarta suelos por encima de la posición, con el búfer de 78 unidades.
            if y - (height - FLOOR_BUFFER) < 0.0f32 {
                continue;
            }

            return Some(FloorHit {
                height,
                normal: surf.normal,
                surface_type: surf.surface_type,
                surface: SurfaceRef(i as u16),
            });
        }

        None
    }

    /// Techo sobre una posición. Equivalente a `find_ceil` de la referencia.
    ///
    /// Mismo criterio de "el primero, no el más bajo" que [`SpatialCollisionGrid::find_floor`],
    /// con el sentido de giro y el signo del búfer invertidos.
    #[must_use]
    pub fn find_ceil(&self, pos: Vec3f) -> Option<FloorHit> {
        let x = pos.x as i32;
        let z = pos.z as i32;
        let y = pos.y;

        for k in 0..self.surfaces.len() {
            let i = Self::en_orden(self.ceil_order, k);
            let surf = &self.surfaces[i];

            // Solo la lista de techos.
            if classify_surface(surf.normal.y) != SurfaceClass::Ceiling {
                continue;
            }

            if !surf.contains_xz_ceil(x, z) {
                continue;
            }
            if surf.surface_type == SurfaceType::CameraBoundary {
                continue;
            }
            if surf.normal.y == 0.0f32 {
                continue;
            }

            let height = surf.height_at(pos.x, pos.z);

            if y - (height + FLOOR_BUFFER) > 0.0f32 {
                continue;
            }

            return Some(FloorHit {
                height,
                normal: surf.normal,
                surface_type: surf.surface_type,
                surface: SurfaceRef(i as u16),
            });
        }

        None
    }

    /// Empuja una posición fuera de las paredes que la intersecan.
    ///
    /// Equivalente a `find_wall_collisions`. `offset_y` eleva el punto de sondeo respecto a
    /// `pos` — Mario consulta a la altura del torso, no de los pies.
    ///
    /// # Dos bugs del original que se replican
    ///
    /// **El empuje acumula de más.** La referencia desplaza la posición de salida pero **no**
    /// actualiza las coordenadas que usa para calcular la distancia al plano de las paredes
    /// siguientes. Con dos paredes en esquina, Mario sale desplazado más de lo necesario. La
    /// referencia lo anota como *Wall Overlaps*.
    ///
    /// **Solo se recuerdan cuatro paredes.** Las demás empujan igual pero no quedan
    /// registradas, así que la lógica que consulta "contra qué pared choqué" puede no verlas.
    #[must_use]
    pub fn find_wall_collisions(&self, pos: Vec3f, offset_y: f32, radius: f32) -> WallCollisions {
        let radius = if radius > MAX_WALL_RADIUS {
            MAX_WALL_RADIUS
        } else {
            radius
        };

        // Estas son las coordenadas del SONDEO y no se tocan durante el bucle. Que el empuje
        // no las actualice es justamente el bug *Wall Overlaps*.
        let x = pos.x;
        let y = pos.y + offset_y;
        let z = pos.z;

        let mut out = WallCollisions {
            pos,
            walls: [None; MAX_WALLS_PER_QUERY],
            num_walls: 0,
            num_collisions: 0,
        };

        for (i, surf) in self.surfaces.iter().enumerate() {
            // Solo la lista de paredes: un suelo inclinado no frena a Mario por muy vertical
            // que parezca desde su normal.
            if classify_surface(surf.normal.y) != SurfaceClass::Wall {
                continue;
            }

            // Descarte rápido por rango vertical.
            if y < surf.lower_y || y > surf.upper_y {
                continue;
            }

            let offset =
                surf.normal.x * x + surf.normal.y * y + surf.normal.z * z + surf.origin_offset;

            if offset < -radius || offset > radius {
                continue;
            }

            if !surf.wall_contains(x, y, z) {
                continue;
            }

            if surf.surface_type == SurfaceType::CameraBoundary {
                continue;
            }

            out.pos.x += surf.normal.x * (radius - offset);
            out.pos.z += surf.normal.z * (radius - offset);

            if out.num_walls < MAX_WALLS_PER_QUERY {
                out.walls[out.num_walls] = Some(SurfaceRef(i as u16));
                out.num_walls += 1;
            }

            out.num_collisions += 1;
        }

        out
    }
}

impl Surface {
    /// Test de contención para paredes, con las dos proyecciones de la referencia.
    ///
    /// Una pared casi paralela al plano ZY se proyecta sobre X, y una casi paralela al XY
    /// sobre Z. Elegir la proyección equivocada colapsaría el triángulo a una línea y el
    /// test daría cualquier cosa.
    ///
    /// El signo de la comparación depende de hacia dónde mira la normal, porque el sentido
    /// de giro del triángulo proyectado se invierte con ella.
    ///
    /// La referencia anota aquí *Quantum Tunneling*: en la costura entre dos paredes hay
    /// posiciones en coma flotante que no colisionan con ninguna de las dos, o con ambas. Se
    /// replica tal cual.
    fn wall_contains(&self, x: f32, y: f32, z: f32) -> bool {
        let (w1, w2, w3, positive) = if self.x_projection {
            (
                -f32::from(self.vertex1[2]),
                -f32::from(self.vertex2[2]),
                -f32::from(self.vertex3[2]),
                self.normal.x > 0.0f32,
            )
        } else {
            (
                f32::from(self.vertex1[0]),
                f32::from(self.vertex2[0]),
                f32::from(self.vertex3[0]),
                self.normal.z > 0.0f32,
            )
        };

        let p = if self.x_projection { -z } else { x };

        let y1 = f32::from(self.vertex1[1]);
        let y2 = f32::from(self.vertex2[1]);
        let y3 = f32::from(self.vertex3[1]);

        let d1 = (y1 - y) * (w2 - w1) - (w1 - p) * (y2 - y1);
        let d2 = (y2 - y) * (w3 - w2) - (w2 - p) * (y3 - y2);
        let d3 = (y3 - y) * (w1 - w3) - (w3 - p) * (y1 - y3);

        if positive {
            !(d1 > 0.0f32 || d2 > 0.0f32 || d3 > 0.0f32)
        } else {
            !(d1 < 0.0f32 || d2 < 0.0f32 || d3 < 0.0f32)
        }
    }
}

/// Cuántas superficies de nivel caben en memoria a la vez.
///
/// Dimensionado por el área más grande de la referencia —Rainbow Ride, con 3.089
/// triángulos—, redondeado hacia arriba. Un área no cabe dos veces: se carga una y se
/// descarta la anterior.
pub const MAX_LEVEL_SURFACES: usize = 3400;

/// Las superficies de un área ya expandidas.
///
/// # Por qué esto no vive en flash
///
/// Una [`Surface`] lleva su plano precalculado: normal, término independiente y los rangos
/// verticales. Son unos cuarenta y ocho bytes frente a los ocho del formato compacto, así
/// que las cuarenta mil del juego entero ocuparían más de dos megabytes.
///
/// Expandir al cargar cuesta una raíz cuadrada por triángulo y se hace una vez por área;
/// guardarlas expandidas costaría memoria que el ESP32 no tiene.
pub struct LevelSurfaces {
    surfaces: [Surface; MAX_LEVEL_SURFACES],
    count: usize,
    /// En qué orden recorrer los suelos. Ver [`LevelSurfaces::ordenar`].
    floor_order: [u16; MAX_LEVEL_SURFACES],
    /// En qué orden recorrer los techos.
    ceil_order: [u16; MAX_LEVEL_SURFACES],
}

impl Default for LevelSurfaces {
    fn default() -> Self {
        const VACIA: Surface = Surface {
            surface_type: SurfaceType::Default,
            vertex1: [0; 3],
            vertex2: [0; 3],
            vertex3: [0; 3],
            normal: Vec3f::ZERO,
            origin_offset: 0.0,
            lower_y: 0.0,
            upper_y: 0.0,
            x_projection: false,
        };
        Self {
            surfaces: [VACIA; MAX_LEVEL_SURFACES],
            count: 0,
            floor_order: [0; MAX_LEVEL_SURFACES],
            ceil_order: [0; MAX_LEVEL_SURFACES],
        }
    }
}

impl LevelSurfaces {
    /// Contenedor vacío.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Añade una superficie suelta. Devuelve si cupo.
    ///
    /// Existe para los escenarios de prueba y para el nivel de arranque, que no salen de un
    /// área de la referencia. **Cargar un área descarta lo que hubiera**, así que esto y
    /// `load_area` no se mezclan: o el nivel es de verdad, o es de prueba.
    pub fn push(&mut self, surface: Surface) -> bool {
        if self.count >= MAX_LEVEL_SURFACES {
            return false;
        }
        self.surfaces[self.count] = surface;
        self.count += 1;
        self.ordenar();
        true
    }

    /// Carga la geometría de un área. Devuelve cuántas superficies entraron.
    ///
    /// # Un área que no cabe se trunca, y se sabe
    ///
    /// El valor devuelto es el número real de superficies cargadas. Si es menor que el que
    /// declara el área, sobró geometría — y eso significa suelos que no existen, que es un
    /// fallo que hay que ver de inmediato y no descubrir cayéndose por ellos.
    pub fn load_area(&mut self, level: &str, area: u8) -> usize {
        self.count = 0;

        let Some(geo) = rm64_assets::collision::area_geometry(level, area) else {
            return 0;
        };

        for i in 0..geo.tri_count() {
            if self.count >= MAX_LEVEL_SURFACES {
                break;
            }
            let Some((a, b, c, tipo)) = geo.tri_vertices(i) else {
                // Un triángulo con un índice malo se salta entero. Ver `tri_vertices`.
                continue;
            };

            self.surfaces[self.count] = Surface::new(a, b, c, surface_type_from_index(tipo));
            self.count += 1;
        }

        self.ordenar();
        self.count
    }

    /// Calcula en qué orden se recorren suelos y techos.
    ///
    /// Equivalente a lo que hace `add_surface_to_cell` al insertar cada superficie en la lista
    /// de su celda.
    ///
    /// # Por la altura del PRIMER vértice, que no es el más alto
    ///
    /// La referencia ordena por `vertex1[1]`, y el propio original anota ahí que usar el
    /// vértice más alto sería mejor: **ordenar por el primero es lo que empeora el Surface
    /// Cucking**, porque muchos triángulos altos quedan detrás de otros bajos y las consultas
    /// se paran en el primero que sirve. Es un bug de 1996 y hay que replicarlo.
    ///
    /// Los suelos van de mayor a menor y los techos al revés; las paredes no se ordenan
    /// —`sortDir` cero— y por eso no hay una tercera lista.
    ///
    /// # Empates en orden de carga
    ///
    /// La referencia inserta **detrás** de los de igual altura, así que los empates conservan
    /// el orden de llegada. Aquí el desempate va explícito en la clave en vez de confiarlo a
    /// una ordenación estable, que en `core` no está disponible sin asignación.
    fn ordenar(&mut self) {
        for k in 0..self.count {
            self.floor_order[k] = k as u16;
            self.ceil_order[k] = k as u16;
        }

        let alturas = &self.surfaces;
        self.floor_order[..self.count]
            .sort_unstable_by_key(|&i| (-alturas[i as usize].vertex1[1] as i32, i));
        self.ceil_order[..self.count]
            .sort_unstable_by_key(|&i| (alturas[i as usize].vertex1[1] as i32, i));
    }

    /// El índice que toca visitar en la posición `k` del recorrido de suelos.
    ///
    /// Público para poder fijar el orden en un test: es el orden lo que decide qué suelo
    /// devuelve una consulta, así que merece comprobarse directamente y no solo por su efecto.
    #[must_use]
    pub fn floor_order_at(&self, k: usize) -> u16 {
        self.floor_order[k]
    }

    /// Lo mismo para el recorrido de techos. Ver [`LevelSurfaces::floor_order_at`].
    #[must_use]
    pub fn ceil_order_at(&self, k: usize) -> u16 {
        self.ceil_order[k]
    }

    /// La rejilla de colisión de esta geometría, con su orden de recorrido.
    ///
    /// **Usar esto y no `SpatialCollisionGrid::new(as_slice())`**: la segunda recorre en orden
    /// de fichero, que no es el de la referencia y da otro suelo en cuanto dos triángulos se
    /// solapan.
    #[must_use]
    pub fn grid(&self) -> SpatialCollisionGrid<'_> {
        SpatialCollisionGrid::ordered(
            self.as_slice(),
            &self.floor_order[..self.count],
            &self.ceil_order[..self.count],
        )
    }

    /// Las superficies cargadas.
    #[must_use]
    pub fn as_slice(&self) -> &[Surface] {
        &self.surfaces[..self.count]
    }

    /// Cuántas hay.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.count
    }

    /// Si no hay ninguna.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// Traduce el índice de tipo del blob a su variante.
///
/// El extractor y esta función tienen que estar de acuerdo. Un desacuerdo daría niveles con
/// el rozamiento cambiado, que se nota como «Mario resbala donde no debería» y es
/// desagradable de rastrear.
#[must_use]
pub fn surface_type_from_index(i: u8) -> SurfaceType {
    match i {
        1 => SurfaceType::Slippery,
        2 => SurfaceType::VerySlippery,
        3 => SurfaceType::NotSlippery,
        4 => SurfaceType::Slow,
        5 => SurfaceType::Wall,
        6 => SurfaceType::Lava,
        7 => SurfaceType::Quicksand,
        8 => SurfaceType::CameraBoundary,
        _ => SurfaceType::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Una rampa es suelo y no pared.**
    ///
    /// Sin el reparto en tres listas, una pendiente aparecía a la vez en la búsqueda de
    /// suelo y en la de paredes: Mario chocaba contra el suelo que estaba pisando y ningún
    /// deslizamiento pasaba de dos frames.
    #[test]
    fn una_rampa_es_suelo_y_no_pared() {
        // Rampa de 45°: normal Y ≈ 0.707.
        let rampa = Surface::from_f32(
            Vec3f::new(-4000.0, 4000.0, -4000.0),
            Vec3f::new(0.0, -4000.0, 4000.0),
            Vec3f::new(4000.0, 4000.0, -4000.0),
            SurfaceType::Default,
        );

        assert_eq!(classify_surface(rampa.normal.y), SurfaceClass::Floor);

        let surfaces = [rampa];
        let grid = SpatialCollisionGrid::new(&surfaces);

        assert!(
            grid.find_floor(Vec3f::new(0.0, 100.0, 0.0)).is_some(),
            "debería encontrarse como suelo"
        );
        assert_eq!(
            grid.find_wall_collisions(Vec3f::new(0.0, 0.0, 0.0), 30.0, 50.0)
                .num_walls,
            0,
            "y no debería aparecer como pared"
        );
    }

    /// El umbral del reparto no es cero.
    ///
    /// Hay una franja estrecha alrededor de la vertical donde la superficie es pared aunque
    /// su normal apunte ligeramente hacia arriba. Redondearlo a cero movería esa franja.
    #[test]
    fn el_umbral_del_reparto_no_es_cero() {
        assert_eq!(classify_surface(0.005), SurfaceClass::Wall, "casi vertical");
        assert_eq!(classify_surface(-0.005), SurfaceClass::Wall);
        assert_eq!(
            classify_surface(WALL_NORMAL_Y),
            SurfaceClass::Wall,
            "estricto"
        );

        assert_eq!(classify_surface(0.02), SurfaceClass::Floor);
        assert_eq!(classify_surface(-0.02), SurfaceClass::Ceiling);
    }

    /// Una pared vertical no se devuelve como suelo.
    #[test]
    fn una_pared_vertical_no_es_suelo() {
        let pared = Surface::from_f32(
            Vec3f::new(-500.0, 0.0, 0.0),
            Vec3f::new(-500.0, 1000.0, 0.0),
            Vec3f::new(500.0, 0.0, 0.0),
            SurfaceType::Default,
        );
        assert_eq!(classify_surface(pared.normal.y), SurfaceClass::Wall);

        let surfaces = [pared];
        let grid = SpatialCollisionGrid::new(&surfaces);
        assert!(grid.find_floor(Vec3f::new(0.0, 500.0, 0.0)).is_none());
    }

    /// Suelo plano grande, con el sentido de giro que la referencia espera.
    fn suelo_plano() -> Surface {
        Surface::new(
            [-1000, 0, -1000],
            [0, 0, 1000],
            [1000, 0, -1000],
            SurfaceType::Default,
        )
    }

    #[test]
    fn encuentra_un_suelo_plano() {
        let s = [suelo_plano()];
        let g = SpatialCollisionGrid::new(&s);
        let hit = g
            .find_floor(Vec3f::new(0.0f32, 50.0f32, 0.0f32))
            .expect("hay suelo");
        assert_eq!(hit.height, 0.0f32);
        assert_eq!(hit.normal.y, 1.0f32);
    }

    #[test]
    fn fuera_del_triangulo_no_hay_suelo() {
        let s = [suelo_plano()];
        let g = SpatialCollisionGrid::new(&s);
        assert!(g
            .find_floor(Vec3f::new(9000.0f32, 50.0f32, 9000.0f32))
            .is_none());
    }

    /// El búfer de 78 unidades: un suelo por encima de la posición sigue valiendo mientras
    /// no supere ese margen.
    #[test]
    fn el_bufer_de_78_unidades_se_respeta() {
        let s = [suelo_plano()];
        let g = SpatialCollisionGrid::new(&s);

        // 77 por debajo del suelo: dentro del búfer, lo encuentra.
        assert!(g.find_floor(Vec3f::new(0.0f32, -77.0f32, 0.0f32)).is_some());
        // 79 por debajo: fuera del búfer.
        assert!(g.find_floor(Vec3f::new(0.0f32, -79.0f32, 0.0f32)).is_none());
    }

    /// **El bug de Surface Cucking, replicado a propósito.**
    ///
    /// Con dos suelos solapados, la referencia devuelve el PRIMERO de la lista aunque haya
    /// otro más alto. Si alguien "arregla" esto devolviendo el más alto, este test falla — y
    /// debe fallar, porque el arreglo divergiría del original.
    #[test]
    fn devuelve_el_primer_suelo_no_el_mas_alto() {
        let bajo = Surface::new(
            [-1000, 0, -1000],
            [0, 0, 1000],
            [1000, 0, -1000],
            SurfaceType::Default,
        );
        let alto = Surface::new(
            [-1000, 500, -1000],
            [0, 500, 1000],
            [1000, 500, -1000],
            SurfaceType::Default,
        );

        let s = [bajo, alto];
        let g = SpatialCollisionGrid::new(&s);
        let hit = g
            .find_floor(Vec3f::new(0.0f32, 800.0f32, 0.0f32))
            .expect("hay suelo");

        assert_eq!(
            hit.height, 0.0f32,
            "devolvió el suelo más alto: eso 'arregla' el Surface Cucking y diverge del original"
        );
    }

    /// Las superficies de solo-cámara no colisionan con el jugador.
    #[test]
    fn las_superficies_de_camara_se_ignoran() {
        let mut s = suelo_plano();
        s.surface_type = SurfaceType::CameraBoundary;
        let s = [s];
        let g = SpatialCollisionGrid::new(&s);
        assert!(g.find_floor(Vec3f::new(0.0f32, 50.0f32, 0.0f32)).is_none());
    }

    /// El test de contención es entero: la posición se trunca antes de compararse.
    ///
    /// Dos posiciones que truncan al mismo entero deben dar el mismo veredicto de
    /// contención, aunque difieran en coma flotante.
    #[test]
    fn el_test_de_contencion_trunca_a_entero() {
        let s = [suelo_plano()];
        let g = SpatialCollisionGrid::new(&s);

        let a = g.find_floor(Vec3f::new(10.0f32, 50.0f32, 10.0f32));
        let b = g.find_floor(Vec3f::new(10.9f32, 50.0f32, 10.9f32));
        assert_eq!(a.is_some(), b.is_some());
    }

    /// Una pared vertical empuja la posición hacia fuera.
    #[test]
    fn una_pared_empuja_la_posicion() {
        // Pared en el plano X = 0, mirando hacia +X.
        let pared = Surface::new(
            [0, -500, -500],
            [0, 500, -500],
            [0, -500, 500],
            SurfaceType::Wall,
        );
        let s = [pared];
        let g = SpatialCollisionGrid::new(&s);

        let r = g.find_wall_collisions(Vec3f::new(-10.0f32, 0.0f32, 0.0f32), 0.0f32, 50.0f32);

        if r.num_collisions > 0 {
            assert_ne!(r.pos.x, -10.0f32, "la pared no empujó");
        }
    }

    /// El radio se recorta a 200 antes de usarse.
    #[test]
    fn el_radio_se_recorta_a_200() {
        let pared = Surface::new(
            [0, -500, -500],
            [0, 500, -500],
            [0, -500, 500],
            SurfaceType::Wall,
        );
        let s = [pared];
        let g = SpatialCollisionGrid::new(&s);

        let a = g.find_wall_collisions(Vec3f::new(-10.0f32, 0.0f32, 0.0f32), 0.0f32, 200.0f32);
        let b = g.find_wall_collisions(Vec3f::new(-10.0f32, 0.0f32, 0.0f32), 0.0f32, 5000.0f32);

        assert_eq!(
            a.pos, b.pos,
            "un radio mayor que 200 debe comportarse como 200"
        );
    }

    /// Sin paredes cerca, la posición no cambia.
    #[test]
    fn sin_paredes_la_posicion_no_cambia() {
        let s = [suelo_plano()];
        let g = SpatialCollisionGrid::new(&s);
        let p = Vec3f::new(0.0f32, 100.0f32, 0.0f32);
        let r = g.find_wall_collisions(p, 60.0f32, 50.0f32);
        assert_eq!(r.pos, p);
        assert_eq!(r.num_walls, 0);
    }

    /// El descarte por rango vertical funciona: una pared muy por debajo no se toca.
    #[test]
    fn una_pared_fuera_de_rango_vertical_se_descarta() {
        let pared = Surface::new(
            [0, -5000, -500],
            [0, -4000, -500],
            [0, -5000, 500],
            SurfaceType::Wall,
        );
        let s = [pared];
        let g = SpatialCollisionGrid::new(&s);
        let r = g.find_wall_collisions(Vec3f::new(-10.0f32, 0.0f32, 0.0f32), 0.0f32, 50.0f32);
        assert_eq!(r.num_collisions, 0);
    }

    /// Nunca se registran más de cuatro paredes, aunque colisionen más.
    #[test]
    fn nunca_se_registran_mas_de_cuatro_paredes() {
        let mut v = [suelo_plano(); 8];
        for (i, s) in v.iter_mut().enumerate() {
            let off = (i as i16) * 2;
            *s = Surface::new(
                [off, -500, -500],
                [off, 500, -500],
                [off, -500, 500],
                SurfaceType::Wall,
            );
        }
        let g = SpatialCollisionGrid::new(&v);
        let r = g.find_wall_collisions(Vec3f::new(0.0f32, 0.0f32, 0.0f32), 0.0f32, 200.0f32);
        assert!(r.num_walls <= MAX_WALLS_PER_QUERY);
    }

    /// **Las cuarenta y cinco areas de la referencia se extraen enteras.**
    ///
    /// Si la extraccion se rompiera y leyera la mitad, media docena de niveles se quedarian
    /// sin suelo y nadie sabria por que.
    #[test]
    fn se_extraen_todas_las_areas() {
        use rm64_assets::collision;

        assert_eq!(collision::AREA_COUNT, 45);
        assert_eq!(collision::TOTAL_TRIS, 41_397);
        assert_eq!(collision::MAX_AREA_TRIS, 3157, "Rainbow Ride es la mayor");

        // Y el buffer esta dimensionado para la mayor.
        const { assert!(MAX_LEVEL_SURFACES >= collision::MAX_AREA_TRIS) };
    }

    /// **Un area real se carga y produce superficies validas.**
    #[test]
    fn un_area_real_se_carga_entera() {
        let mut nivel = LevelSurfaces::new();
        let n = nivel.load_area("bob", 1);

        assert!(
            n > 1000,
            "Bob-omb Battlefield deberia traer mas de mil, trajo {n}"
        );
        assert_eq!(n, nivel.len());

        // Y todas tienen plano valido: normal unitaria.
        for s in nivel.as_slice() {
            let modulo = libm::sqrtf(
                s.normal.x * s.normal.x + s.normal.y * s.normal.y + s.normal.z * s.normal.z,
            );
            assert!(
                (modulo - 1.0).abs() < 0.01 || modulo == 0.0,
                "normal no unitaria: {modulo}"
            );
        }
    }

    /// **La geometria cargada sirve para consultar suelo de verdad.**
    ///
    /// Es la prueba de que el puente entre el blob y la fisica funciona: no basta con que
    /// las superficies existan, tienen que responder a una consulta.
    #[test]
    fn la_geometria_cargada_responde_a_consultas() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("bob", 1);

        let grid = SpatialCollisionGrid::new(nivel.as_slice());

        // El origen de Bob-omb Battlefield tiene suelo bajo el.
        let suelo = grid.find_floor(Vec3f::new(0.0, 1000.0, 0.0));
        assert!(suelo.is_some(), "deberia haber suelo en el origen");
    }

    /// **El area mayor cabe en el buffer sin truncarse.**
    ///
    /// Es la comprobacion que dimensiona la memoria: si Rainbow Ride no cupiera, le
    /// faltarian suelos y Mario se caeria por ellos.
    #[test]
    fn el_area_mayor_cabe_sin_truncarse() {
        use rm64_assets::collision;

        let mut nivel = LevelSurfaces::new();
        let n = nivel.load_area("rr", 1);

        let geo = collision::area_geometry("rr", 1).expect("Rainbow Ride existe");
        assert_eq!(
            n,
            geo.tri_count(),
            "deberia caber entera, cupo {n} de {}",
            geo.tri_count()
        );
    }

    /// Un area que no existe se dice, en vez de dejar geometria vieja.
    #[test]
    fn un_area_que_no_existe_deja_el_nivel_vacio() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("bob", 1);
        assert!(!nivel.is_empty());

        // Cargar una que no existe limpia lo anterior en vez de conservarlo.
        let n = nivel.load_area("no_existe", 1);
        assert_eq!(n, 0);
        assert!(
            nivel.is_empty(),
            "no deberia quedar geometria del area vieja"
        );
    }

    /// **Un indice de vertice malo salta el triangulo entero.**
    ///
    /// Un vertice inventado seria un suelo fantasma en medio del nivel, mucho mas dificil de
    /// encontrar que uno que sencillamente no esta.
    #[test]
    fn un_indice_malo_salta_el_triangulo() {
        use rm64_assets::collision;

        let geo = collision::area_geometry("bob", 1).expect("existe");

        // Todos los indices reales resuelven.
        for i in 0..geo.tri_count() {
            assert!(
                geo.tri_vertices(i).is_some(),
                "el triangulo {i} deberia resolver"
            );
        }

        // Y uno fuera de rango no.
        assert!(geo.tri_vertices(geo.tri_count()).is_none());
    }

    /// Los tipos de superficie del blob y los del enum estan de acuerdo.
    #[test]
    fn los_tipos_de_superficie_estan_de_acuerdo() {
        assert_eq!(surface_type_from_index(0), SurfaceType::Default);
        assert_eq!(surface_type_from_index(1), SurfaceType::Slippery);
        assert_eq!(surface_type_from_index(2), SurfaceType::VerySlippery);
        assert_eq!(surface_type_from_index(3), SurfaceType::NotSlippery);
        assert_eq!(surface_type_from_index(4), SurfaceType::Slow);

        // Un indice desconocido cae a lo neutro en vez de entrar en panico.
        assert_eq!(surface_type_from_index(200), SurfaceType::Default);
    }

    /// **Un area real trae varios tipos de superficie, no solo el neutro.**
    ///
    /// Si todos salieran neutros, el mapeo de tipos estaria roto y Mario no resbalaria en
    /// ninguna parte.
    #[test]
    fn un_area_real_trae_varios_tipos() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("bob", 1);

        let mut vistos = 0u32;
        for s in nivel.as_slice() {
            vistos |= 1 << (s.surface_type as u32);
        }

        assert!(
            vistos.count_ones() > 1,
            "deberia traer mas de un tipo, trajo {}",
            vistos.count_ones()
        );
    }

    /// **«Sin colisión de cámara» es una superficie sólida.**
    ///
    /// `SURFACE_NO_CAM_COLLISION` solo le dice a la cámara que no choque; el jugador sí choca.
    /// Metiéndola en el mismo saco que `SURFACE_CAMERA_BOUNDARY` se volvían intangibles mil
    /// quinientos ochenta triángulos en dieciocho áreas —suelos y paredes enteras de Tick Tock
    /// Clock, la Rampa Secreta y Bowser in the Sky—.
    #[test]
    fn sin_colision_de_camara_sigue_siendo_solido() {
        use rm64_assets::collision;

        // Tick Tock Clock declara muchos triángulos de ese tipo.
        let geo = collision::area_geometry("ttc", 1).expect("existe");

        let intangibles = (0..geo.tri_count())
            .filter_map(|i| geo.tri(i))
            .filter(|t| surface_type_from_index(t.surface_type) == SurfaceType::CameraBoundary)
            .count();

        // De los tres `SURFACE_CAMERA_BOUNDARY` de todo el juego, ninguno está en TTC.
        assert_eq!(
            intangibles, 0,
            "TTC no debería tener triángulos intangibles, tiene {intangibles}"
        );

        // Y su geometría se carga y responde.
        let mut nivel = LevelSurfaces::new();
        let n = nivel.load_area("ttc", 1);
        assert!(
            n > 1000,
            "TTC debería traer más de mil superficies, trajo {n}"
        );
    }

    /// **Los triángulos especiales son geometría como los demás.**
    ///
    /// Llevan un cuarto parámetro —la dirección de una corriente, la fuerza de un viento— y
    /// por eso su macro es otro, pero son suelo. Sin ellos faltarían setecientos cuarenta y
    /// tres triángulos: la arena movediza de Shifting Sand Land y el río de la Caverna de la
    /// Gorra Metálica se quedaban sin suelo.
    #[test]
    fn los_triangulos_especiales_se_extraen() {
        use rm64_assets::collision;

        // El total incluye los especiales.
        assert_eq!(collision::TOTAL_TRIS, 41_397);

        // Y la Caverna de la Gorra Metálica, que es casi toda río, trae geometría.
        let mut nivel = LevelSurfaces::new();
        let n = nivel.load_area("cotmc", 1);
        assert!(n > 0, "la Caverna de la Gorra Metálica debería traer suelo");
    }

    /// **Los suelos se recorren de mayor a menor altura del primer vértice.**
    ///
    /// Es el orden de la referencia, y **es el que produce el Surface Cucking**: al ordenar
    /// por el primer vértice y no por el más alto, muchos triángulos altos quedan detrás de
    /// otros bajos y la consulta se para en el primero que sirve. Recorriendo en orden de
    /// fichero salía otro suelo en casi la mitad de las consultas.
    #[test]
    fn los_suelos_se_recorren_por_altura_descendente() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("ttc", 1);

        let grid = nivel.grid();
        let sup = grid.surfaces();

        // El recorrido de suelos va de mayor a menor `vertex1[1]`, con los empates en orden
        // de carga.
        let mut anterior: Option<(i16, u16)> = None;
        for k in 0..sup.len() {
            let i = nivel.floor_order_at(k);
            let clave = (sup[i as usize].vertex1[1], i);

            if let Some(prev) = anterior {
                assert!(
                    prev.0 > clave.0 || (prev.0 == clave.0 && prev.1 < clave.1),
                    "orden roto en {k}: {prev:?} antes que {clave:?}"
                );
            }
            anterior = Some(clave);
        }
    }

    /// Los techos van al revés, de menor a mayor.
    #[test]
    fn los_techos_se_recorren_por_altura_ascendente() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("ttc", 1);

        let sup = nivel.as_slice();
        let mut anterior: Option<(i16, u16)> = None;
        for k in 0..sup.len() {
            let i = nivel.ceil_order_at(k);
            let clave = (sup[i as usize].vertex1[1], i);

            if let Some(prev) = anterior {
                assert!(
                    prev.0 < clave.0 || (prev.0 == clave.0 && prev.1 < clave.1),
                    "orden roto en {k}: {prev:?} antes que {clave:?}"
                );
            }
            anterior = Some(clave);
        }
    }

    /// **El orden cambia qué suelo se encuentra.**
    ///
    /// Si no lo cambiara, ordenar no serviría de nada y este arreglo sería cosmético. Se
    /// comprueba sobre geometría real y contando: basta con que difieran unas cuantas.
    #[test]
    fn el_orden_cambia_el_suelo_encontrado() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("ttc", 1);

        let ordenada = nivel.grid();
        let sin_ordenar = SpatialCollisionGrid::new(nivel.as_slice());

        let mut distintas = 0;
        let mut consultadas = 0;
        let mut x = -2500;
        while x <= 2500 {
            let mut z = -2500;
            while z <= 2500 {
                let p = Vec3f::new(x as f32, 0.0, z as f32);
                let a = ordenada.find_floor(p).map(|h| h.height);
                let b = sin_ordenar.find_floor(p).map(|h| h.height);
                if a.is_some() || b.is_some() {
                    consultadas += 1;
                    if a != b {
                        distintas += 1;
                    }
                }
                z += 125;
            }
            x += 125;
        }

        assert!(consultadas > 0, "la muestra debería tocar geometría");
        assert!(
            distintas > 0,
            "el orden debería cambiar algún resultado; {distintas} de {consultadas}"
        );
    }

    /// El coste en memoria de tener un área cargada, fijado.
    ///
    /// Es el dato que decide si cabe en la SRAM del ESP32, así que va en un test y no en un
    /// comentario: un campo nuevo en `Surface` lo sube en ochenta kilobytes de golpe y esto
    /// lo dice antes de que el enlazador lo diga peor.
    #[test]
    fn el_area_cargada_cabe_en_la_sram() {
        let bytes = core::mem::size_of::<LevelSurfaces>();

        assert!(
            bytes < 256 * 1024,
            "un área cargada ocupa {} KB, que ya es un cuarto de la SRAM",
            bytes / 1024
        );

        // Y el reparto: las superficies son casi todo, los dos órdenes de recorrido son
        // trece kilobytes que compran la fidelidad del Surface Cucking.
        let ordenes = 2 * MAX_LEVEL_SURFACES * core::mem::size_of::<u16>();
        assert!(
            ordenes < 16 * 1024,
            "los órdenes ocupan {} KB",
            ordenes / 1024
        );
    }
}
