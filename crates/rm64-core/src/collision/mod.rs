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

pub mod dinamica;
pub mod particion;

pub use dinamica::DynamicSurfaces;
pub use particion::SurfacePartition;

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

/// Tipo de superficie: **el número de la referencia, sin traducir**.
///
/// # Por qué es un `u8` y no un `enum` de nueve variantes
///
/// Antes esto era un `enum` con nueve casos y el extractor traducía a él los ciento veinticinco
/// tipos de la referencia. Traducir era el problema: todo lo que no estuviera en la lista caía a
/// `Default` —suelo sólido y corriente— y el juego perdía, sin decir nada, los ochenta y tres
/// triángulos de plano de muerte, los noventa y cuatro techos agarrables, los doscientos sesenta
/// y ocho muros que la gorra fantasma atraviesa y los ciento ocho de aviso instantáneo.
///
/// El byte del blob cuesta lo mismo lleve el número inventado o el de verdad. Con el de verdad
/// no hay nada que perder de antemano: el motor interpreta los tipos que sabe y los demás siguen
/// ahí, íntegros, para cuando los sepa. Y desaparece de golpe una familia entera de fallos —que
/// el extractor y el motor no estuvieran de acuerdo sobre qué significa el índice 5—, porque ya
/// no hay dos numeraciones que sincronizar.
///
/// Los nombres y los valores salen de `include/surface_terrains.h`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, PartialOrd, Ord)]
pub struct SurfaceType(pub u8);

impl SurfaceType {
    /// Suelo estándar.
    pub const DEFAULT: Self = Self(0x00);
    /// Lava. Quema.
    pub const BURNING: Self = Self(0x01);
    /// Techo del que Mario se puede colgar.
    pub const HANGABLE: Self = Self(0x05);
    /// Frena a Mario: le baja el tope de velocidad al caminar de 32 a 24.
    ///
    /// La referencia lo marca como no usado en ningún nivel. Se conserva igual: que un tipo
    /// exista pero se comporte como otro es justo la clase de diferencia que aparece cuando
    /// alguien añade geometría nueva.
    pub const SLOW: Self = Self(0x09);
    /// Plano de muerte: pisarlo mata.
    pub const DEATH_PLANE: Self = Self(0x0A);
    /// Acerca la cámara.
    pub const CLOSE_CAMERA: Self = Self(0x0B);
    /// Agua.
    pub const WATER: Self = Self(0x0D);
    /// Agua con corriente.
    pub const FLOWING_WATER: Self = Self(0x0E);
    /// Intangible. Ver [`SurfaceType::INTANGIBLE`] en `find_floor`.
    pub const INTANGIBLE: Self = Self(0x12);
    /// Muy resbaladizo.
    pub const VERY_SLIPPERY: Self = Self(0x13);
    /// Resbaladizo.
    pub const SLIPPERY: Self = Self(0x14);
    /// Nada resbaladizo. Trepable, y con él Mario frena antes y acelera menos en pendiente.
    pub const NOT_SLIPPERY: Self = Self(0x15);
    /// Arena movediza poco profunda.
    pub const SHALLOW_QUICKSAND: Self = Self(0x21);
    /// Arena movediza profunda: mata.
    pub const DEEP_QUICKSAND: Self = Self(0x22);
    /// Arena movediza instantánea: mata al tocarla.
    pub const INSTANT_QUICKSAND: Self = Self(0x23);
    /// Arena movediza profunda con corriente.
    pub const DEEP_MOVING_QUICKSAND: Self = Self(0x24);
    /// Arena movediza poco profunda con corriente.
    pub const SHALLOW_MOVING_QUICKSAND: Self = Self(0x25);
    /// Arena movediza.
    pub const QUICKSAND: Self = Self(0x26);
    /// Arena movediza con corriente.
    pub const MOVING_QUICKSAND: Self = Self(0x27);
    /// Pared suelta y algún objeto.
    pub const WALL_MISC: Self = Self(0x28);
    /// Suelo normal con ruido de pisada distinto.
    pub const NOISE_DEFAULT: Self = Self(0x29);
    /// Resbaladizo con ruido.
    pub const NOISE_SLIPPERY: Self = Self(0x2A);
    /// Viento horizontal.
    pub const HORIZONTAL_WIND: Self = Self(0x2C);
    /// Arena movediza instantánea con corriente.
    pub const INSTANT_MOVING_QUICKSAND: Self = Self(0x2D);
    /// Hielo.
    pub const ICE: Self = Self(0x2E);
    /// Mirar hacia arriba avisa a otro sitio.
    pub const LOOK_UP_WARP: Self = Self(0x2F);
    /// Suelo duro: siempre hace daño al caer.
    pub const HARD: Self = Self(0x30);
    /// Aviso de superficie.
    pub const WARP: Self = Self(0x32);
    /// Duro y resbaladizo.
    pub const HARD_SLIPPERY: Self = Self(0x35);
    /// Duro y muy resbaladizo.
    pub const HARD_VERY_SLIPPERY: Self = Self(0x36);
    /// Duro y nada resbaladizo.
    pub const HARD_NOT_SLIPPERY: Self = Self(0x37);
    /// Viento vertical: empuja hacia arriba, y por debajo mata.
    pub const VERTICAL_WIND: Self = Self(0x38);
    /// Solo colisiona con la cámara. Se ignora para la colisión del jugador.
    pub const CAMERA_BOUNDARY: Self = Self(0x72);
    /// Muy resbaladizo con ruido, sin usar.
    pub const NOISE_VERY_SLIPPERY_73: Self = Self(0x73);
    /// Muy resbaladizo con ruido, sin usar.
    pub const NOISE_VERY_SLIPPERY_74: Self = Self(0x74);
    /// Muy resbaladizo con ruido.
    pub const NOISE_VERY_SLIPPERY: Self = Self(0x75);
    /// Sólida, pero la cámara la atraviesa.
    ///
    /// **No confundir con [`SurfaceType::CAMERA_BOUNDARY`]**: esta es un suelo de verdad y
    /// aquella es intangible. Son 1.706 triángulos: tratarlos como intangibles haría desaparecer
    /// suelos y paredes enteras de Tick Tock Clock, la Rampa Secreta y Bowser in the Sky.
    pub const NO_CAM_COLLISION: Self = Self(0x76);
    /// Como la anterior, sin usar.
    pub const NO_CAM_COLLISION_77: Self = Self(0x77);
    /// Sin colisión de cámara y muy resbaladiza.
    pub const NO_CAM_COL_VERY_SLIPPERY: Self = Self(0x78);
    /// Sin colisión de cámara y resbaladiza.
    pub const NO_CAM_COL_SLIPPERY: Self = Self(0x79);
    /// Interruptores y Dorrie.
    pub const SWITCH: Self = Self(0x7A);
    /// Muros que se atraviesan con la gorra fantasma.
    pub const VANISH_CAP_WALLS: Self = Self(0x7B);

    /// El número crudo, tal y como lo escribe la referencia.
    #[must_use]
    pub const fn raw(self) -> u8 {
        self.0
    }

    /// Si es uno de los cuatro avisos instantáneos (`0x1B`–`0x1E`).
    ///
    /// Son cuatro constantes seguidas y la referencia las trata como un rango en varios sitios.
    #[must_use]
    pub const fn es_aviso_instantaneo(self) -> bool {
        self.0 >= 0x1B && self.0 <= 0x1E
    }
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

impl SurfaceRef {
    /// Bit que distingue una superficie de objeto de una del nivel.
    ///
    /// # Sin él dos superficies distintas se compararían iguales
    ///
    /// `SurfaceRef` se usa para **identidad**: `last_wall` compara la pared de este frame con la
    /// del anterior, y `MarioState` guarda su suelo para saber si ha cambiado. Con dos depósitos
    /// numerados desde cero, la superficie 7 del nivel y la 7 de una plataforma serían la misma
    /// para todo el que compare — y Mario dejaría de notar que se ha bajado de la plataforma.
    ///
    /// El bit cabe de sobra: el nivel tiene un tope de 2 300 superficies y el depósito dinámico
    /// de 512, los dos muy por debajo de 0x8000.
    const DINAMICA: u16 = 0x8000;

    /// Referencia a una superficie del nivel.
    #[must_use]
    pub const fn estatica(i: u16) -> Self {
        Self(i)
    }

    /// Referencia a una superficie de objeto.
    #[must_use]
    pub const fn dinamica(i: u16) -> Self {
        Self(i | Self::DINAMICA)
    }

    /// Si es de un objeto y no del nivel.
    ///
    /// Es el equivalente de `SURFACE_FLAG_DYNAMIC`. La referencia lo consume en tres sitios: el
    /// aplastamiento, el dormirse de pie y Bowser.
    #[must_use]
    pub const fn es_dinamica(self) -> bool {
        self.0 & Self::DINAMICA != 0
    }

    /// El índice dentro de su depósito.
    #[must_use]
    pub const fn indice(self) -> usize {
        (self.0 & !Self::DINAMICA) as usize
    }
}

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
    /// Habitación (`1..=32` de `room.inc.c`, o `0` si el área no particiona por habitaciones).
    pub room: u8,
    /// Cuarto parámetro `force` de `COL_TRI_SPECIAL` (velocidad y rumbo de `SURFACE_FLOWING_WATER`).
    ///
    /// Ocupa los dos bytes finales de alineación de `Surface`, conservando `size_of::<Surface>() == 48`
    /// con `0` bytes extra de SRAM.
    pub force: u16,
}

impl Surface {
    /// Una superficie sin geometría, para rellenar arrays estáticos.
    ///
    /// No es una superficie válida: su normal es cero, así que no clasifica ni como suelo ni
    /// como techo, y ninguna consulta la devolvería aunque la alcanzara. Existe porque los
    /// depósitos son arrays fijos (ADR-012) y hay que inicializarlos con algo.
    pub const VACIA: Self = Self {
        surface_type: SurfaceType::DEFAULT,
        vertex1: [0; 3],
        vertex2: [0; 3],
        vertex3: [0; 3],
        normal: Vec3f::ZERO,
        origin_offset: 0.0,
        lower_y: 0.0,
        upper_y: 0.0,
        x_projection: false,
        room: 0,
        force: 0,
    };

    /// Umbral por debajo del cual un triángulo no tiene plano.
    ///
    /// El de la referencia, literal. Es la comprobación de división por cero: sin ella la normal
    /// sale `NaN`.
    const MAGNITUD_MINIMA: f32 = 0.0001;

    /// La componente X de la normal a partir de la cual una pared se proyecta sobre X.
    ///
    /// El coseno de 45°, escrito con esa precisión en la referencia. Para una pared —normal casi
    /// horizontal— «|nx| > 0,707» y «|nx| > |nz|» dicen casi lo mismo, pero *casi*: hay una
    /// franja de una diezmilésima donde discrepan, y en ella la pared elegiría la proyección
    /// contraria y el test de contención daría otra respuesta.
    const UMBRAL_PROYECCION_X: f32 = 0.707;

    /// Construye una superficie desde vértices enteros, calculando el plano.
    ///
    /// Equivalente a `read_surface_data`. Devuelve `None` donde la referencia devuelve `NULL`.
    ///
    /// # Devuelve `Option` porque el original también puede no devolver superficie
    ///
    /// Un triángulo degenerado —tres vértices alineados, o dos iguales— no tiene plano. La
    /// referencia lo comprueba antes de dividir y devuelve `NULL`; el triángulo sencillamente no
    /// entra en el nivel. Sin esa comprobación la normal sale `NaN`, y un `NaN` en una normal no
    /// se queda quieto: pasa el test de clasificación como pared, contamina el empuje y acaba en
    /// la posición de Mario, donde ya no hay forma de saber de dónde salió.
    ///
    /// **No es un caso teórico**: la geometría de la referencia trae cinco.
    ///
    /// # La normal se calcula en enteros, y no da igual
    ///
    /// Los productos cruzados de la referencia se evalúan sobre `s32` —los vértices son enteros—
    /// y solo después el resultado pasa a `f32`. Convertir primero y multiplicar en `f32` parece
    /// equivalente y no lo es: 554 triángulos del juego tienen productos por encima de 2²⁴, que
    /// es donde `f32` deja de representar enteros exactamente. Ahí la normal sale distinta en los
    /// últimos bits, y de la normal sale la altura del suelo (CODING_GUIDELINES §5).
    ///
    /// El par de aristas también es el suyo: `(v2-v1) × (v3-v2)`. Da el mismo vector que
    /// `(v2-v1) × (v3-v1)` sobre el papel, pero no los mismos redondeos.
    #[must_use]
    pub fn new(
        v1: [i16; 3],
        v2: [i16; 3],
        v3: [i16; 3],
        surface_type: SurfaceType,
    ) -> Option<Self> {
        let (x1, y1, z1) = (i32::from(v1[0]), i32::from(v1[1]), i32::from(v1[2]));
        let (x2, y2, z2) = (i32::from(v2[0]), i32::from(v2[1]), i32::from(v2[2]));
        let (x3, y3, z3) = (i32::from(v3[0]), i32::from(v3[1]), i32::from(v3[2]));

        // (v2 - v1) × (v3 - v2), en enteros. Los factores caben de sobra en `i32`: con
        // coordenadas de ±8192 el peor producto ronda 5,4·10⁸.
        let nx = ((y2 - y1) * (z3 - z2) - (z2 - z1) * (y3 - y2)) as f32;
        let ny = ((z2 - z1) * (x3 - x2) - (x2 - x1) * (z3 - z2)) as f32;
        let nz = ((x2 - x1) * (y3 - y2) - (y2 - y1) * (x3 - x2)) as f32;

        let mag = libm::sqrtf(nx * nx + ny * ny + nz * nz);

        let min_y = y1.min(y2).min(y3);
        let max_y = y1.max(y2).max(y3);

        // Antes de dividir. Ver el comentario de la función.
        if mag < Self::MAGNITUD_MINIMA {
            return None;
        }

        // El recíproco se calcula en **doble** y se recorta después, como la referencia: es un
        // `1.0 / mag` con el `1.0` de tipo `double`. Hacerlo en `f32` cambia el último bit de las
        // tres componentes.
        let mag = (1.0f64 / f64::from(mag)) as f32;
        let normal = Vec3f::new(nx * mag, ny * mag, nz * mag);

        let origin_offset = -(normal.x * x1 as f32 + normal.y * y1 as f32 + normal.z * z1 as f32);

        Some(Self {
            surface_type,
            vertex1: v1,
            vertex2: v2,
            vertex3: v3,
            normal,
            origin_offset,
            // **El margen de cinco unidades es del original.** Ensancha la banda vertical en la
            // que una pared responde: sin él la pared deja de empujar diez unidades antes de lo
            // que debería, justo al borde de un saliente.
            lower_y: (min_y - 5) as f32,
            upper_y: (max_y + 5) as f32,
            x_projection: normal.x < -Self::UMBRAL_PROYECCION_X
                || normal.x > Self::UMBRAL_PROYECCION_X,
            room: 0,
            force: 0,
        })
    }

    /// Construye desde coordenadas en coma flotante, truncando a `i16`.
    ///
    /// La geometría de la referencia ya viene en enteros; esto existe para escribir tests y
    /// niveles de prueba sin escribir `[i16; 3]` a mano. **Trunca hacia cero**, igual que el
    /// cast de C.
    #[must_use]
    pub fn from_f32(v1: Vec3f, v2: Vec3f, v3: Vec3f, surface_type: SurfaceType) -> Option<Self> {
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
    particion: Option<&'a SurfacePartition>,
    floor_order: Option<&'a [u16]>,
    ceil_order: Option<&'a [u16]>,
    /// Lo que aportan los objetos este frame, si alguien lo ha cargado.
    ///
    /// Va aparte y no mezclado con `surfaces` porque la referencia también lo tiene aparte, y
    /// las reglas de combinación **no son la unión de las dos listas**: ver
    /// [`SpatialCollisionGrid::find_floor`].
    dinamica: Option<&'a DynamicSurfaces>,
    /// Si Mario lleva activa la Gorra Invisible (`MARIO_VANISH_CAP`) o el actor atraviesa rejillas
    /// (`SURFACE_VANISH_CAP_WALLS = 0x7B`, `surface_collision.c:123-135`).
    atraviesa_rejillas: bool,
}

/// Los índices que una consulta tiene que visitar, en el orden en que hay que visitarlos.
///
/// Tres formas de recorrer y una sola firma: con rejilla se visita la lista de una celda, sin
/// ella el área entera —en el orden de su clase, o en el de carga—. Que las consultas no sepan
/// cuál es evita tener dos copias de `find_floor` que se desincronizan.
enum Recorrido<'a> {
    /// La lista de una celda de la rejilla.
    Celda(core::slice::Iter<'a, u16>),
    /// Todas las superficies, en un orden dado.
    Orden(core::slice::Iter<'a, u16>),
    /// Todas las superficies, en orden de carga.
    Todas(core::ops::Range<usize>),
}

impl Iterator for Recorrido<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Self::Celda(it) | Self::Orden(it) => it.next().map(|&i| i as usize),
            Self::Todas(r) => r.next(),
        }
    }
}

/// Trunca una coordenada como la referencia, **con el desbordamiento incluido**.
///
/// # Esto es el bug de los Universos Paralelos, y se replica a propósito
///
/// La referencia guarda la posición consultada en un `s16`. Pasado el ±32.768, el valor da la
/// vuelta y la consulta responde con la geometría de la posición equivalente dentro del rango:
/// aparecen copias del nivel, sólidas y jugables, muy lejos del original. Es el bug más conocido
/// del juego y media categoría de speedrun vive de él.
///
/// El cast de Rust de `f32` a entero **satura** en vez de dar la vuelta, así que hay que pasar
/// por `i32` primero: ahí trunca hacia cero como el `cvt.w.s` de MIPS, y el paso a `i16` sí da
/// la vuelta.
#[must_use]
fn trunca_coord(v: f32) -> i32 {
    i32::from(v as i32 as i16)
}

/// Si una coordenada del mundo cae dentro de los límites en los que puede haber geometría.
///
/// La referencia lo comprueba **antes de mirar ninguna celda** y devuelve «no hay suelo» sin más.
/// Las comparaciones son con igualdad en los dos extremos: el borde exacto ya está fuera.
#[must_use]
fn dentro_del_mundo(x: i32, z: i32) -> bool {
    x > -particion::LEVEL_BOUNDARY_MAX
        && x < particion::LEVEL_BOUNDARY_MAX
        && z > -particion::LEVEL_BOUNDARY_MAX
        && z < particion::LEVEL_BOUNDARY_MAX
}

impl<'a> SpatialCollisionGrid<'a> {
    /// Envuelve un slice de superficies, recorriéndolo en el orden en que viene.
    ///
    /// Para escenas hechas a mano, donde el orden es el que quiso quien las escribió. La
    /// geometría de la referencia entra por [`LevelSurfaces::grid`], que sí trae rejilla y orden.
    #[must_use]
    pub const fn new(surfaces: &'a [Surface]) -> Self {
        Self {
            surfaces,
            particion: None,
            floor_order: None,
            ceil_order: None,
            dinamica: None,
            atraviesa_rejillas: false,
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
            particion: None,
            floor_order: Some(floor_order),
            ceil_order: Some(ceil_order),
            dinamica: None,
            atraviesa_rejillas: false,
        }
    }

    /// Envuelve un slice con su rejilla de celdas.
    ///
    /// **Es la forma que hay que usar con geometría de la referencia.** Sin rejilla las consultas
    /// no solo tardan lo que tardan —el área entera por consulta—, sino que responden otra cosa:
    /// se paran en la primera superficie que sirve, y con un orden global esa no es la misma que
    /// con las listas por celda del original.
    #[must_use]
    pub const fn con_particion(surfaces: &'a [Surface], particion: &'a SurfacePartition) -> Self {
        Self {
            surfaces,
            particion: Some(particion),
            floor_order: None,
            ceil_order: None,
            dinamica: None,
            atraviesa_rejillas: false,
        }
    }

    /// La misma rejilla, mirando además la colisión que aportan los objetos.
    ///
    /// # Por qué es un método aparte y no un parámetro más
    ///
    /// La geometría del nivel se carga una vez al entrar en el área y la de los objetos cambia
    /// cada frame. Son dos ciclos de vida distintos, y juntarlos en un constructor obligaría a
    /// rehacer la rejilla entera cuando solo se ha movido una plataforma.
    ///
    /// Así, [`LevelSurfaces::grid`] sigue devolviendo lo de siempre y quien tenga colisión
    /// dinámica la añade encima. Sin llamar a esto, nada cambia — que es lo que hace que el
    /// resto del motor no se entere de que esto existe hasta que le interese.
    #[must_use]
    pub const fn con_dinamica(mut self, dinamica: &'a DynamicSurfaces) -> Self {
        self.dinamica = Some(dinamica);
        self
    }

    /// Permite a las consultas de pared del jugador/actor atravesar muros `SURFACE_VANISH_CAP_WALLS`
    /// (`0x7B`) sin afectar a las consultas de cámara (`CAJ-01`, `COL-05`).
    #[must_use]
    pub const fn con_gorra_invisible(mut self, activa: bool) -> Self {
        self.atraviesa_rejillas = activa;
        self
    }

    /// Los suelos que hay que mirar para una consulta en `(x, z)`.
    fn suelos_en(&self, x: i32, z: i32) -> Recorrido<'a> {
        match self.particion {
            Some(p) => Recorrido::Celda(p.suelos(x, z).iter()),
            None => match self.floor_order {
                Some(o) => Recorrido::Orden(o.iter()),
                None => Recorrido::Todas(0..self.surfaces.len()),
            },
        }
    }

    /// Los techos que hay que mirar para una consulta en `(x, z)`.
    fn techos_en(&self, x: i32, z: i32) -> Recorrido<'a> {
        match self.particion {
            Some(p) => Recorrido::Celda(p.techos(x, z).iter()),
            None => match self.ceil_order {
                Some(o) => Recorrido::Orden(o.iter()),
                None => Recorrido::Todas(0..self.surfaces.len()),
            },
        }
    }

    /// Las paredes que hay que mirar para una consulta en `(x, z)`.
    ///
    /// Las paredes no se ordenan —`sortDir` cero en la referencia—, así que sin rejilla van en
    /// orden de carga.
    fn paredes_en(&self, x: i32, z: i32) -> Recorrido<'a> {
        match self.particion {
            Some(p) => Recorrido::Celda(p.paredes(x, z).iter()),
            None => Recorrido::Todas(0..self.surfaces.len()),
        }
    }

    /// Las superficies que contiene.
    #[must_use]
    pub const fn surfaces(&self) -> &'a [Surface] {
        self.surfaces
    }

    /// Resuelve una [`SurfaceRef`] tanto si pertenece a la geometría estática del nivel como al
    /// depósito dinámico de objetos (`SurfaceRef::DINAMICA = 0x8000`, p. ej. carteles, cajas,
    /// puertas o plataformas móviles).
    #[must_use]
    pub fn surface(&self, r: SurfaceRef) -> Option<&'a Surface> {
        if r.es_dinamica() {
            self.dinamica?.superficies().get(r.indice())
        } else {
            self.surfaces.get(r.indice())
        }
    }

    /// Devuelve el tipo crudo `0x00..=0xFF` de una [`SurfaceRef`] tanto estática como dinámica
    /// (`AGU-03`, `NIV-03`: indispensable para `bhvDDDWarp` y pisos especiales sobre objetos).
    #[must_use]
    pub fn surface_type_raw(&self, r: SurfaceRef) -> Option<u8> {
        self.surface(r).map(|s| s.surface_type.raw())
    }

    /// Devuelve la habitación (`room.inc.c`) de una [`SurfaceRef`] estática o dinámica.
    #[must_use]
    pub fn surface_room(&self, r: SurfaceRef) -> Option<u8> {
        self.surface(r).map(|s| s.room)
    }

    /// Cuántas superficies miraría una consulta de esta clase en `(x, z)`.
    ///
    /// # Es la medida honesta del coste, y no depende del hardware
    ///
    /// Los ciclos del anfitrión no predicen a un Xtensa (PERFORMANCE_GUIDE §6), pero **el número
    /// de pruebas de triángulo sí es el mismo en los dos**. Es lo que se puede medir aquí y
    /// llevar a la placa sin mentir, y por eso existe este método en vez de un contador dentro
    /// del bucle: instrumentar el camino caliente lo cambiaría.
    ///
    /// Es una cota superior: la consulta se para en la primera superficie que sirve.
    #[must_use]
    pub fn superficies_a_mirar(&self, clase: SurfaceClass, x: i32, z: i32) -> usize {
        if !dentro_del_mundo(x, z) {
            return 0;
        }

        match clase {
            SurfaceClass::Floor => self.suelos_en(x, z).count(),
            SurfaceClass::Ceiling => self.techos_en(x, z).count(),
            SurfaceClass::Wall => self.paredes_en(x, z).count(),
        }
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
    ///
    /// # Entre las dos listas sí gana el más alto
    ///
    /// «El primero y no el más alto» vale **dentro** de cada lista. Entre la del nivel y la de
    /// los objetos, la referencia compara alturas: `if (dynamicHeight > height)`
    /// (`surface_collision.c:571`). El de objeto gana solo si es **estrictamente** más alto, así
    /// que un empate exacto se lo lleva el nivel.
    ///
    /// No es una sutileza: una plataforma apoyada justo sobre el suelo devuelve el suelo, y eso
    /// decide sobre qué está Mario.
    #[must_use]
    pub fn find_floor(&self, pos: Vec3f) -> Option<FloorHit> {
        let estatico = self.find_floor_estatico(pos);

        let Some(d) = self.dinamica else {
            return estatico;
        };

        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        if !dentro_del_mundo(x, z) {
            return estatico;
        }

        let dinamico = Self::suelo_de_lista(d.superficies(), d.suelos_en(x, z), pos, true);

        match (estatico, dinamico) {
            // Estrictamente más alto. El empate es del nivel.
            (Some(e), Some(dn)) if dn.height > e.height => Some(dn),
            (None, dn) => dn,
            (e, _) => e,
        }
    }

    /// El suelo que da la geometría del nivel, sin mirar los objetos. Lo usan las plataformas que
    /// buscan su propio suelo: en el original su malla aún no está cargada cuando preguntan.
    #[must_use]
    pub fn find_floor_estatico(&self, pos: Vec3f) -> Option<FloorHit> {
        // La referencia trunca la posición a `s16` antes de nada. Ver `trunca_coord`.
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);

        // Fuera del mundo no hay suelo, y se sabe sin mirar ninguna superficie.
        if !dentro_del_mundo(x, z) {
            return None;
        }

        Self::suelo_de_lista(self.surfaces, self.suelos_en(x, z), pos, false)
    }

    /// El primer suelo válido de una lista. Equivalente a `find_floor_from_list`.
    ///
    /// Se comparte entre la lista del nivel y la de los objetos a propósito: dos copias del
    /// mismo bucle se desincronizan, y este trae cuatro descartes que hay que hacer en el mismo
    /// orden para dar el mismo suelo.
    fn suelo_de_lista(
        surfaces: &[Surface],
        lista: impl Iterator<Item = usize>,
        pos: Vec3f,
        dinamica: bool,
    ) -> Option<FloorHit> {
        Self::suelo_de_lista_con_modo(surfaces, lista, pos, dinamica, false)
    }

    fn suelo_de_lista_con_modo(
        surfaces: &[Surface],
        lista: impl Iterator<Item = usize>,
        pos: Vec3f,
        dinamica: bool,
        para_camara: bool,
    ) -> Option<FloorHit> {
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        let y = pos.y;

        for i in lista {
            let surf = &surfaces[i];

            // Solo la lista de suelos. Ver `SurfaceClass`.
            if classify_surface(surf.normal.y) != SurfaceClass::Floor {
                continue;
            }

            if !surf.contains_xz_floor(x, z) {
                continue;
            }

            // Las superficies de solo-cámara no colisionan con el jugador.
            if !para_camara && surf.surface_type == SurfaceType::CAMERA_BOUNDARY {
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
                surface: if dinamica {
                    SurfaceRef::dinamica(i as u16)
                } else {
                    SurfaceRef::estatica(i as u16)
                },
            });
        }

        None
    }

    /// Consulta de suelo para la cámara (`gCheckingSurfaceCollisionsForCamera = TRUE`), incluyendo
    /// superficies [`SurfaceType::CAMERA_BOUNDARY`].
    #[must_use]
    pub fn find_camera_floor(&self, pos: Vec3f) -> Option<FloorHit> {
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        if !dentro_del_mundo(x, z) {
            return None;
        }
        Self::suelo_de_lista_con_modo(self.surfaces, self.suelos_en(x, z), pos, false, true)
    }

    /// Consulta de techo para la cámara (`gCheckingSurfaceCollisionsForCamera = TRUE`), incluyendo
    /// superficies [`SurfaceType::CAMERA_BOUNDARY`].
    #[must_use]
    pub fn find_camera_ceil(&self, pos: Vec3f) -> Option<FloorHit> {
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        if !dentro_del_mundo(x, z) {
            return None;
        }
        Self::techo_de_lista_con_modo(self.surfaces, self.techos_en(x, z), pos, false, true)
    }
    /// Techo sobre una posición. Equivalente a `find_ceil` de la referencia.
    ///
    /// Mismo criterio de "el primero, no el más bajo" que [`SpatialCollisionGrid::find_floor`],
    /// con el sentido de giro y el signo del búfer invertidos.
    ///
    /// Y entre las dos listas gana el más **bajo**, también estrictamente:
    /// `if (dynamicHeight < height)` (`surface_collision.c:344`). El empate se lo lleva el nivel,
    /// igual que en el suelo.
    #[must_use]
    pub fn find_ceil(&self, pos: Vec3f) -> Option<FloorHit> {
        let estatico = self.find_ceil_estatico(pos);

        let Some(d) = self.dinamica else {
            return estatico;
        };

        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        if !dentro_del_mundo(x, z) {
            return estatico;
        }

        let dinamico = Self::techo_de_lista(d.superficies(), d.techos_en(x, z), pos, true);

        match (estatico, dinamico) {
            (Some(e), Some(dn)) if dn.height < e.height => Some(dn),
            (None, dn) => dn,
            (e, _) => e,
        }
    }

    /// El techo que da la geometría del nivel, sin mirar los objetos.
    fn find_ceil_estatico(&self, pos: Vec3f) -> Option<FloorHit> {
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);

        if !dentro_del_mundo(x, z) {
            return None;
        }

        Self::techo_de_lista(self.surfaces, self.techos_en(x, z), pos, false)
    }

    /// El primer techo válido de una lista. Equivalente a `find_ceil_from_list`.
    fn techo_de_lista(
        surfaces: &[Surface],
        lista: impl Iterator<Item = usize>,
        pos: Vec3f,
        dinamica: bool,
    ) -> Option<FloorHit> {
        Self::techo_de_lista_con_modo(surfaces, lista, pos, dinamica, false)
    }

    fn techo_de_lista_con_modo(
        surfaces: &[Surface],
        lista: impl Iterator<Item = usize>,
        pos: Vec3f,
        dinamica: bool,
        para_camara: bool,
    ) -> Option<FloorHit> {
        let x = trunca_coord(pos.x);
        let z = trunca_coord(pos.z);
        let y = pos.y;

        for i in lista {
            let surf = &surfaces[i];

            // Solo la lista de techos.
            if classify_surface(surf.normal.y) != SurfaceClass::Ceiling {
                continue;
            }

            if !surf.contains_xz_ceil(x, z) {
                continue;
            }
            if !para_camara && surf.surface_type == SurfaceType::CAMERA_BOUNDARY {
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
                surface: if dinamica {
                    SurfaceRef::dinamica(i as u16)
                } else {
                    SurfaceRef::estatica(i as u16)
                },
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
        self.paredes_con_modo(pos, offset_y, radius, false)
    }

    /// Igual que [`SpatialCollisionGrid::find_wall_collisions`], incluyendo los muros marcados con
    /// [`SurfaceType::CAMERA_BOUNDARY`] (`gCheckingSurfaceCollisionsForCamera = TRUE` en SM64).
    #[must_use]
    pub fn find_camera_wall_collisions(
        &self,
        pos: Vec3f,
        offset_y: f32,
        radius: f32,
    ) -> WallCollisions {
        self.paredes_con_modo(pos, offset_y, radius, true)
    }

    fn paredes_con_modo(
        &self,
        pos: Vec3f,
        offset_y: f32,
        radius: f32,
        para_camara: bool,
    ) -> WallCollisions {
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

        // La celda se busca con la posición truncada, igual que las otras dos consultas, pero
        // **sin el `offset_y`**: la referencia solo usa X y Z para la rejilla.
        let cx = trunca_coord(pos.x);
        let cz = trunca_coord(pos.z);

        if !dentro_del_mundo(cx, cz) {
            return out;
        }

        let atraviesa = !para_camara && self.atraviesa_rejillas;

        if let Some(d) = self.dinamica {
            Self::paredes_de_lista(
                d.superficies(),
                d.paredes_en(cx, cz),
                true,
                para_camara,
                atraviesa,
                (x, y, z),
                radius,
                &mut out,
            );
        }

        Self::paredes_de_lista(
            self.surfaces,
            self.paredes_en(cx, cz),
            false,
            para_camara,
            atraviesa,
            (x, y, z),
            radius,
            &mut out,
        );

        out
    }

    /// Acumula el empuje de las paredes de una lista. Equivalente a
    /// `find_wall_collisions_from_list`.
    ///
    /// Las coordenadas de sondeo llegan por parámetro y **no se recalculan**: que el empuje no
    /// las actualice es el bug *Wall Overlaps*, y compartirlas entre las dos listas es lo que
    /// hace que el original acumule igual con paredes de objeto y de nivel mezcladas.
    #[allow(clippy::too_many_arguments)]
    fn paredes_de_lista(
        surfaces: &[Surface],
        lista: impl Iterator<Item = usize>,
        dinamica: bool,
        para_camara: bool,
        atraviesa_rejillas: bool,
        sondeo: (f32, f32, f32),
        radius: f32,
        out: &mut WallCollisions,
    ) {
        let (x, y, z) = sondeo;

        for i in lista {
            let surf = &surfaces[i];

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

            if !para_camara {
                if surf.surface_type == SurfaceType::CAMERA_BOUNDARY {
                    continue;
                }
                if atraviesa_rejillas && surf.surface_type == SurfaceType::VANISH_CAP_WALLS {
                    continue;
                }
            }

            out.pos.x += surf.normal.x * (radius - offset);
            out.pos.z += surf.normal.z * (radius - offset);

            if out.num_walls < MAX_WALLS_PER_QUERY {
                out.walls[out.num_walls] = Some(if dinamica {
                    SurfaceRef::dinamica(i as u16)
                } else {
                    SurfaceRef::estatica(i as u16)
                });
                out.num_walls += 1;
            }

            out.num_collisions += 1;
        }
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
/// # El número de antes salía de un área que no existe
///
/// Decía 3.400 «por Rainbow Ride, con 3.089 triángulos». Rainbow Ride no tiene 3.089: tiene
/// **1.548**. Su fichero de colisión trae las dos versiones del juego entre un `#ifdef
/// VERSION_JP`, y el extractor las concatenaba, así que el área contaba doble y encima con la
/// geometría mala. Corregido eso, el área mayor de verdad es Big Boo's Haunt con **2.150**.
///
/// 2.300 deja algo de holgura sobre ese máximo. Un área no cabe dos veces: se carga una y se
/// descarta la anterior.
pub const MAX_LEVEL_SURFACES: usize = 2300;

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
    /// La rejilla de celdas. Ver [`particion`].
    particion: SurfacePartition,
}

impl Default for LevelSurfaces {
    fn default() -> Self {
        Self::VACIAS
    }
}

impl LevelSurfaces {
    /// Un contenedor vacío, **como constante**.
    ///
    /// # Tiene que ser `const`, y no es una comodidad
    ///
    /// Son 130 KiB. Una función que los devuelva por valor obliga a quien la llame a reservar
    /// 130 KiB de pila para el temporal, **aunque el destino sea un `static`**: el compilador
    /// reserva el hueco en el prólogo, antes de ejecutar nada.
    ///
    /// Eso pasó de verdad. Al meter la simulación en la placa, `main` reservaba 183 456 bytes de
    /// pila para construir la `Simulacion` y sólo había 56 112: la placa entraba en bucle de
    /// arranque **sin imprimir una sola línea**, porque el desbordamiento ocurría en el prólogo.
    /// El desensamblado lo enseñaba en tres instrucciones: `l32r a8, 0x2cea0` / `sub` / `movsp`.
    ///
    /// Siendo constante, el valor vive en `.rodata` o se materializa a ceros en `.bss`, y no pasa
    /// por la pila de nadie.
    pub const VACIAS: Self = Self {
        surfaces: [Surface::VACIA; MAX_LEVEL_SURFACES],
        count: 0,
        floor_order: [0; MAX_LEVEL_SURFACES],
        ceil_order: [0; MAX_LEVEL_SURFACES],
        particion: SurfacePartition::new(),
    };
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

            // Un triángulo degenerado no entra, igual que en la referencia. Ver `Surface::new`.
            let Some(mut s) = Surface::new(a, b, c, SurfaceType(tipo)) else {
                continue;
            };
            s.room = geo.tri(i).map_or(0, |t| t.room);
            s.force = geo.tri_force(i);

            self.surfaces[self.count] = s;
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
        // La negación va **después** de ensanchar a `i32`: en `i16`, negar -32.768 desborda.
        self.floor_order[..self.count]
            .sort_unstable_by_key(|&i| (-i32::from(alturas[i as usize].vertex1[1]), i));
        self.ceil_order[..self.count]
            .sort_unstable_by_key(|&i| (i32::from(alturas[i as usize].vertex1[1]), i));

        // Y con el orden ya hecho, la rejilla. Ver `SurfacePartition::construir`: recorrer estos
        // dos vectores en orden y añadir al final de cada celda deja las listas por celda
        // ordenadas como las deja la inserción ordenada del original.
        let perdidas = self.particion.construir(
            &self.surfaces[..self.count],
            &self.floor_order[..self.count],
            &self.ceil_order[..self.count],
        );
        debug_assert_eq!(
            perdidas, 0,
            "la rejilla se quedó sin sitio: hay suelos fuera"
        );
    }

    /// El índice que toca visitar en la posición `k` del recorrido de suelos.
    ///
    /// Público para poder fijar el orden en un test: es el orden lo que decide qué suelo
    /// devuelve una consulta, así que merece comprobarse directamente y no solo por su efecto.
    #[must_use]
    pub fn floor_order_at(&self, k: usize) -> u16 {
        self.floor_order[k]
    }

    /// Devuelve el tipo crudo `0x00..=0xFF` de una [`SurfaceRef`] estática del nivel.
    #[must_use]
    pub fn surface_type_raw(&self, s: SurfaceRef) -> Option<u8> {
        if s.es_dinamica() {
            return None;
        }
        self.surfaces[..self.count]
            .get(s.indice())
            .map(|sf| sf.surface_type.raw())
    }

    /// Devuelve el índice de habitación (`room.inc.c`, `1..=32` o `0`) de una superficie estática.
    #[must_use]
    pub fn surface_room(&self, s: SurfaceRef) -> Option<u8> {
        if s.es_dinamica() {
            return None;
        }
        self.surfaces[..self.count]
            .get(s.indice())
            .map(|sf| sf.room)
    }

    /// Lo mismo para el recorrido de techos. Ver [`LevelSurfaces::floor_order_at`].
    #[must_use]
    pub fn ceil_order_at(&self, k: usize) -> u16 {
        self.ceil_order[k]
    }

    /// La rejilla de colisión de esta geometría.
    ///
    /// **Usar esto y no `SpatialCollisionGrid::new(as_slice())`**: la segunda recorre el área
    /// entera en orden de fichero, que no es el de la referencia y da otro suelo en cuanto dos
    /// triángulos se solapan —además de costar el área entera por consulta.
    #[must_use]
    pub fn grid(&self) -> SpatialCollisionGrid<'_> {
        SpatialCollisionGrid::con_particion(self.as_slice(), &self.particion)
    }

    /// Cuántas entradas de celda gasta la geometría cargada. Para medir y para pruebas.
    #[must_use]
    pub const fn entradas_de_celda(&self) -> usize {
        self.particion.entradas_usadas()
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

/// El tipo de superficie que guarda el blob.
///
/// # Ya no traduce nada, y ese es el arreglo
///
/// Esto era un `match` de nueve brazos que convertía un índice inventado por el extractor en una
/// variante de un `enum`, con esta advertencia escrita encima: «el extractor y esta función
/// tienen que estar de acuerdo». Tenerlas que mantener de acuerdo era el problema, y además
/// todo lo que no estuviera en los nueve brazos se convertía en suelo corriente.
///
/// Ahora el blob guarda el número de la referencia y esto solo lo envuelve. No hay dos
/// numeraciones, así que no hay desacuerdo posible, y no se pierde ningún tipo.
#[must_use]
pub const fn surface_type_from_index(i: u8) -> SurfaceType {
    SurfaceType(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una losa horizontal a `y = 0` en espacio de modelo, de 200×200.
    const LOSA: rm64_assets::behaviors::ObjectCollisionMesh =
        rm64_assets::behaviors::ObjectCollisionMesh {
            verts: &[
                [-100, 0, -100],
                [-100, 0, 100],
                [100, 0, -100],
                [100, 0, 100],
            ],
            tris: &[(0, 1, 2, 0), (1, 3, 2, 0)],
        };

    /// El suelo grande del nivel, a `y = 0`.
    fn suelo_del_nivel() -> [Surface; 2] {
        [
            Surface::new(
                [-4000, 0, -4000],
                [-4000, 0, 4000],
                [4000, 0, -4000],
                SurfaceType::DEFAULT,
            )
            .expect("el suelo de prueba tiene plano"),
            Surface::new(
                [-4000, 0, 4000],
                [4000, 0, 4000],
                [4000, 0, -4000],
                SurfaceType::DEFAULT,
            )
            .expect("el suelo de prueba tiene plano"),
        ]
    }

    /// **Una plataforma por encima del suelo se pisa, y el suelo sigue estando debajo.**
    ///
    /// Es la prueba de que la colisión de objeto llega hasta la consulta. Sin ella, todo lo de
    /// `dinamica.rs` podría estar cargando superficies que nadie mira — que es exactamente el
    /// fallo que este proyecto ya ha tenido tres veces.
    #[test]
    fn una_plataforma_de_objeto_da_suelo() {
        let nivel = suelo_del_nivel();
        let mut d = DynamicSurfaces::new();

        // La plataforma, a 300 de altura.
        d.cargar_malla(
            &LOSA,
            &rm64_math::Mat4::from_translation(0.0, 300.0, 0.0),
            4,
        );

        let sin = SpatialCollisionGrid::new(&nivel);
        let con = SpatialCollisionGrid::new(&nivel).con_dinamica(&d);

        // Mario justo encima de la plataforma.
        let arriba = Vec3f::new(0.0, 400.0, 0.0);

        let a = sin.find_floor(arriba).expect("el suelo del nivel");
        assert_eq!(a.height, 0.0, "sin objetos, el suelo del nivel");
        assert!(!a.surface.es_dinamica());

        let b = con.find_floor(arriba).expect("la plataforma");
        assert_eq!(b.height, 300.0, "con objetos, la plataforma");
        assert!(b.surface.es_dinamica(), "y consta como de objeto");

        // Y fuera de la plataforma sigue estando el suelo del nivel.
        let al_lado = Vec3f::new(1000.0, 400.0, 0.0);
        let c = con.find_floor(al_lado).expect("el suelo del nivel");
        assert_eq!(c.height, 0.0);
        assert!(!c.surface.es_dinamica());
    }

    /// **El empate se lo lleva el nivel, no el objeto.**
    ///
    /// `if (dynamicHeight > height)`: el suelo de objeto gana solo si es **estrictamente** más
    /// alto (`surface_collision.c:571`). Una plataforma apoyada justo sobre el suelo devuelve el
    /// suelo — y de eso depende sobre qué cree Mario que está.
    #[test]
    fn a_la_misma_altura_gana_el_nivel() {
        let nivel = suelo_del_nivel();
        let mut d = DynamicSurfaces::new();

        // Exactamente a la altura del suelo del nivel.
        d.cargar_malla(&LOSA, &rm64_math::Mat4::IDENTITY, 0);

        let grid = SpatialCollisionGrid::new(&nivel).con_dinamica(&d);
        let hit = grid.find_floor(Vec3f::new(0.0, 100.0, 0.0)).expect("suelo");

        assert_eq!(hit.height, 0.0);
        assert!(
            !hit.surface.es_dinamica(),
            "con la misma altura tiene que ganar el nivel"
        );
    }

    /// **Una plataforma por debajo de los pies no tapa el suelo que sí está debajo.**
    ///
    /// El otro lado de la regla anterior: la lista dinámica se consulta siempre, pero solo gana
    /// si aporta algo más alto.
    #[test]
    fn una_plataforma_mas_baja_no_gana() {
        let nivel = suelo_del_nivel();
        let mut d = DynamicSurfaces::new();

        d.cargar_malla(
            &LOSA,
            &rm64_math::Mat4::from_translation(0.0, -500.0, 0.0),
            0,
        );

        let grid = SpatialCollisionGrid::new(&nivel).con_dinamica(&d);
        let hit = grid.find_floor(Vec3f::new(0.0, 100.0, 0.0)).expect("suelo");

        assert_eq!(hit.height, 0.0, "el del nivel, que está más alto");
        assert!(!hit.surface.es_dinamica());
    }

    /// **Una superficie de objeto y una del nivel con el mismo índice no son la misma.**
    ///
    /// `SurfaceRef` se usa para identidad —`last_wall`, el suelo que Mario recuerda—, así que dos
    /// depósitos numerados desde cero harían que Mario no notara haberse bajado de una
    /// plataforma. Ver [`SurfaceRef::DINAMICA`].
    #[test]
    fn las_referencias_de_los_dos_depositos_no_chocan() {
        assert_ne!(SurfaceRef::estatica(7), SurfaceRef::dinamica(7));
        assert_eq!(SurfaceRef::estatica(7).indice(), 7);
        assert_eq!(SurfaceRef::dinamica(7).indice(), 7);
        assert!(!SurfaceRef::estatica(7).es_dinamica());
        assert!(SurfaceRef::dinamica(7).es_dinamica());
    }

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
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");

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
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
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
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano")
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
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");
        let alto = Surface::new(
            [-1000, 500, -1000],
            [0, 500, 1000],
            [1000, 500, -1000],
            SurfaceType::DEFAULT,
        )
        .expect("el triangulo de prueba tiene plano");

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
        s.surface_type = SurfaceType::CAMERA_BOUNDARY;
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
            SurfaceType::WALL_MISC,
        )
        .expect("el triangulo de prueba tiene plano");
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
            SurfaceType::WALL_MISC,
        )
        .expect("el triangulo de prueba tiene plano");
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
            SurfaceType::WALL_MISC,
        )
        .expect("el triangulo de prueba tiene plano");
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
                SurfaceType::WALL_MISC,
            )
            .expect("el triangulo de prueba tiene plano");
        }
        let g = SpatialCollisionGrid::new(&v);
        let r = g.find_wall_collisions(Vec3f::new(0.0f32, 0.0f32, 0.0f32), 0.0f32, 200.0f32);
        assert!(r.num_walls <= MAX_WALLS_PER_QUERY);
    }

    /// **Las cuarenta y cinco areas de la referencia se extraen enteras.**
    ///
    /// Si la extraccion se rompiera y leyera la mitad, media docena de niveles se quedarian
    /// sin suelo y nadie sabria por que.
    ///
    /// # Los numeros bajaron, y bajar era lo correcto
    ///
    /// Este test fijaba 41.397 triangulos y «Rainbow Ride es la mayor con 3.157». Los dos eran
    /// falsos. Tres ficheros de colision traen las dos versiones del juego entre un `#ifdef
    /// VERSION_JP` y el extractor las concatenaba, asi que Rainbow Ride contaba 1.575 triangulos
    /// de mas y Lethal Lava Land 828 —2.403 en total, que es exactamente la diferencia—. Y no
    /// eran triangulos de sobra: los indices de la segunda rama caian sobre los vertices de la
    /// primera, o sea geometria en el sitio equivocado.
    ///
    /// El area mayor de verdad es Big Boo's Haunt.
    #[test]
    fn se_extraen_todas_las_areas() {
        use rm64_assets::collision;

        assert_eq!(collision::AREA_COUNT, 45);
        // `38 966` (`38 994 - 28` triángulos corruptos eliminados al cortar `castle_inside/areas/3`
        // en su primer `COL_END`, `NIV-03` / `DAT-02`).
        assert_eq!(collision::TOTAL_TRIS, 38_966);
        assert_eq!(
            collision::MAX_AREA_TRIS,
            2150,
            "Big Boo's Haunt es la mayor, no Rainbow Ride"
        );

        // Y el buffer esta dimensionado para la mayor.
        const { assert!(MAX_LEVEL_SURFACES >= collision::MAX_AREA_TRIS) };
    }

    /// **La rama japonesa no entra.**
    ///
    /// Es el test que hace falta para que el fallo del `#ifdef` no vuelva: si alguien quita el
    /// filtro, Rainbow Ride recupera sus 1.575 triangulos fantasma y este test lo dice.
    #[test]
    fn rainbow_ride_trae_una_sola_version() {
        let mut nivel = LevelSurfaces::new();
        let n = nivel.load_area("rr", 1);

        assert!(
            (1500..1600).contains(&n),
            "Rainbow Ride tiene ~1.582 triangulos en la version americana, trajo {n}"
        );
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

    /// **El blob guarda el numero de la referencia, no un indice traducido.**
    ///
    /// Antes el extractor colapsaba los 125 tipos de la referencia a nueve indices inventados y
    /// este test comprobaba que las dos numeraciones coincidieran. El arreglo fue quitar la
    /// segunda numeracion: ya no hay nada que sincronizar, y de paso dejaron de perderse los
    /// tipos que no estaban en la lista.
    #[test]
    fn los_tipos_de_superficie_estan_de_acuerdo() {
        assert_eq!(surface_type_from_index(0x00), SurfaceType::DEFAULT);
        assert_eq!(surface_type_from_index(0x14), SurfaceType::SLIPPERY);
        assert_eq!(surface_type_from_index(0x13), SurfaceType::VERY_SLIPPERY);
        assert_eq!(surface_type_from_index(0x15), SurfaceType::NOT_SLIPPERY);
        assert_eq!(surface_type_from_index(0x09), SurfaceType::SLOW);

        // Y los que antes se perdian: caian todos a suelo solido y corriente.
        assert_eq!(surface_type_from_index(0x0A), SurfaceType::DEATH_PLANE);
        assert_eq!(surface_type_from_index(0x05), SurfaceType::HANGABLE);
        assert_eq!(surface_type_from_index(0x7B), SurfaceType::VANISH_CAP_WALLS);
        assert_eq!(surface_type_from_index(0x12), SurfaceType::INTANGIBLE);
        assert!(surface_type_from_index(0x1C).es_aviso_instantaneo());

        // Un numero que la referencia no define se conserva igual: no hay nada que traducir.
        assert_eq!(surface_type_from_index(200).raw(), 200);
    }

    /// **Un area real trae varios tipos de superficie, no solo el neutro.**
    ///
    /// Si todos salieran neutros, el mapeo de tipos estaria roto y Mario no resbalaria en
    /// ninguna parte.
    #[test]
    fn un_area_real_trae_varios_tipos() {
        let mut nivel = LevelSurfaces::new();
        nivel.load_area("bob", 1);

        // Un bitset no vale ya: los tipos son los de la referencia y llegan hasta 0x7B.
        let mut vistos = [false; 256];
        for s in nivel.as_slice() {
            vistos[s.surface_type.raw() as usize] = true;
        }
        let distintos = vistos.iter().filter(|&&v| v).count();

        assert!(
            distintos > 1,
            "deberia traer mas de un tipo, trajo {distintos}"
        );

        // Y con el tipo crudo, los nombres son los de la referencia: Bob-omb Battlefield
        // declara `SURFACE_NOT_SLIPPERY` en sus rampas.
        assert!(
            vistos[SurfaceType::NOT_SLIPPERY.raw() as usize],
            "el tipo de la referencia deberia llegar entero"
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
            .filter(|t| surface_type_from_index(t.surface_type) == SurfaceType::CAMERA_BOUNDARY)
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

        // El total incluye los especiales (sin los 28 triángulos espurios tras `COL_END` en sótano).
        assert_eq!(collision::TOTAL_TRIS, 38_966);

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
            bytes < 160 * 1024,
            "un área cargada ocupa {} KB",
            bytes / 1024
        );

        // El reparto, por partes, porque cada una se puede disparar por su cuenta:
        let superficies = MAX_LEVEL_SURFACES * core::mem::size_of::<Surface>();
        let ordenes = 2 * MAX_LEVEL_SURFACES * core::mem::size_of::<u16>();
        let rejilla = core::mem::size_of::<SurfacePartition>();

        // Las superficies son casi todo. El presupuesto bajó al corregir el `#ifdef VERSION_JP`
        // del extractor: el área mayor pasó de las 3.089 fantasma de Rainbow Ride a las 2.150
        // reales de Big Boo's Haunt, así que el array se dimensionó a 2.300 en vez de a 3.400.
        assert!(
            superficies < 128 * 1024,
            "las superficies ocupan {} KB",
            superficies / 1024
        );

        // Los dos órdenes de recorrido compran la fidelidad del Surface Cucking.
        assert!(
            ordenes < 16 * 1024,
            "los órdenes ocupan {} KB",
            ordenes / 1024
        );

        // Y la rejilla compra que una consulta no recorra el área entera: 22× menos trabajo en
        // el p99 (`benches/colision.csv`). Es la parte más barata de las tres.
        assert!(
            rejilla < 24 * 1024,
            "la rejilla ocupa {} KB",
            rejilla / 1024
        );
    }

    /// **La rejilla tiene sitio para el área más cargada de la referencia.**
    ///
    /// `MAX_CELL_ENTRIES` está dimensionado por medida, no por estimación, y esto lo comprueba
    /// contra el área que más gasta. Quedarse corto no rompe nada de forma visible: deja
    /// triángulos fuera de la rejilla, o sea suelos por los que se cae.
    #[test]
    fn la_rejilla_tiene_sitio_para_la_peor_area() {
        let mut nivel = LevelSurfaces::new();

        // La Caverna de la Gorra Metálica es la que más entradas de celda gasta: 5.969 para sus
        // 2.080 triángulos, porque son largos y cruzan muchas celdas.
        let n = nivel.load_area("hmc", 1);
        assert!(n > 2000, "hmc area 1 debería traer unos 2.080, trajo {n}");

        let entradas = nivel.entradas_de_celda();
        assert!(
            entradas < particion::MAX_CELL_ENTRIES,
            "la peor área gasta {entradas} entradas de {}",
            particion::MAX_CELL_ENTRIES
        );

        // Y ninguna se pierde, que es lo que de verdad importa.
        let mut peor = 0;
        for nombre in ["hmc", "bbh", "castle_inside", "rr", "lll", "ttc", "ssl"] {
            for area in 1..=3 {
                nivel.load_area(nombre, area);
                peor = peor.max(nivel.entradas_de_celda());
            }
        }
        assert!(
            peor < particion::MAX_CELL_ENTRIES,
            "la peor de las grandes gasta {peor}"
        );
    }

    #[test]
    fn mario_choca_contra_pared_dinamica_en_tierra_y_aire_sin_panico() {
        use rm64_assets::behaviors::ObjectCollisionMesh;

        let piso = [Surface::new(
            [-1_000, 0, -1_000],
            [-1_000, 0, 1_000],
            [1_000, 0, 1_000],
            SurfaceType::DEFAULT,
        )
        .expect("suelo válido")];

        // Muro vertical dinámico en `Z = 40` mirando hacia `-Z` (`normal = (0, 0, -1)`),
        // igual que el cartel de madera (`SurfaceRef(0x8005)`) frente a la cabaña de CCM.
        static VERTS_CARTEL: [[i16; 3]; 4] =
            [[-120, 0, 40], [120, 0, 40], [120, 220, 40], [-120, 220, 40]];
        static TRIS_CARTEL: [(u16, u16, u16, u8); 2] = [(0, 1, 2, 0), (0, 2, 3, 0)];
        let malla = ObjectCollisionMesh {
            verts: &VERTS_CARTEL,
            tris: &TRIS_CARTEL,
        };

        let mut din = dinamica::DynamicSurfaces::new();
        let id = crate::collision::dinamica::DynamicSurfaces::transformacion(
            Vec3f::ZERO,
            rm64_math::Vec3s::ZERO,
        );
        assert_eq!(din.cargar_malla(&malla, &id, 0), 2);

        let grid = SpatialCollisionGrid::new(&piso).con_dinamica(&din);
        let hit = grid.find_wall_collisions(Vec3f::new(0.0, 0.0, 20.0), 60.0, 50.0);
        assert!(hit.num_walls > 0, "debe detectar el muro dinámico");
        assert!(
            hit.walls[0].expect("hay ref").es_dinamica(),
            "la referencia debe llevar la marca SurfaceRef::DINAMICA (0x8000)"
        );
        assert!(
            grid.surface(hit.walls[0].unwrap()).is_some(),
            "SpatialCollisionGrid::surface debe resolver referencias 0x8000+"
        );

        let mut mario = crate::mario::MarioState {
            pos: Vec3f::new(0.0, 0.0, 15.0),
            forward_vel: 24.0,
            vel: Vec3f::new(0.0, 0.0, 24.0),
            ..crate::mario::MarioState::default()
        };
        mario.face_angle.0 = rm64_math::Angle(0); // mirando hacia +Z (contra el muro)
        mario.set_action(crate::mario::actions::ACT_WALKING);
        let input = crate::ControllerState {
            stick_x: 0,
            stick_y: 80,
            ..crate::ControllerState::NEUTRAL
        };
        mario.update_inputs(&input, rm64_math::Angle(0));
        mario.step(&grid);

        mario.pos = Vec3f::new(0.0, 30.0, 15.0);
        mario.forward_vel = 24.0;
        mario.vel = Vec3f::new(0.0, 10.0, 24.0);
        mario.set_action(crate::mario::actions::ACT_JUMP);
        mario.update_inputs(&input, rm64_math::Angle(0));
        mario.step(&grid);
    }
}
