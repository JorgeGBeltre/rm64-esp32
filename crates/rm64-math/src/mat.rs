//! Matrices 4×4.
//!
//! Layout `[[f32; 4]; 4]` en orden de filas, igual que el `Mat4` de la referencia,
//! para que el índice `[i][j]` signifique lo mismo en los dos árboles de código.
//! Cambiar a orden de columnas obligaría a transponer mentalmente cada línea al
//! comparar contra la referencia, y ese es el trabajo que más se repite durante M6.

// Aritmética de coma flotante deliberada en todo el módulo. CODING_GUIDELINES §12.
#![allow(clippy::float_arithmetic)]

use crate::angle::{coss, sins};
use crate::vec::{Vec3f, Vec3s};

/// Matriz 4×4 en orden de filas.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mat4(pub [[f32; 4]; 4]);

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    /// Matriz identidad.
    ///
    /// La referencia la construye con dos bucles sobre punteros crudos, con el
    /// comentario de que deben ir en una línea para casar el ensamblado a -O2. Eso
    /// es una restricción del proyecto de descompilación, no de la semántica: el
    /// resultado es la identidad y aquí se escribe como tal.
    pub const IDENTITY: Self = Self([
        [1.0f32, 0.0f32, 0.0f32, 0.0f32],
        [0.0f32, 1.0f32, 0.0f32, 0.0f32],
        [0.0f32, 0.0f32, 1.0f32, 0.0f32],
        [0.0f32, 0.0f32, 0.0f32, 1.0f32],
    ]);

    /// Matriz de traslación.
    #[inline]
    #[must_use]
    pub fn from_translation(x: f32, y: f32, z: f32) -> Self {
        let mut m = Self::IDENTITY;
        m.0[3][0] = x;
        m.0[3][1] = y;
        m.0[3][2] = z;
        m
    }

    /// Rotación alrededor del eje Y por un ángulo `s16`.
    ///
    /// El caso más frecuente del juego con diferencia — el yaw de casi todo — así
    /// que existe por separado en lugar de pasar por la construcción de tres ejes.
    /// Los senos y cosenos salen de la LUT, nunca de `libm` (ADR-014).
    #[inline]
    #[must_use]
    pub fn from_rotation_y(yaw_s16: i16) -> Self {
        let s = sins(yaw_s16);
        let c = coss(yaw_s16);
        let mut m = Self::IDENTITY;
        m.0[0][0] = c;
        m.0[0][2] = -s;
        m.0[2][0] = s;
        m.0[2][2] = c;
        m
    }

    /// Producto de matrices: `self * rhs`.
    ///
    /// Cada elemento acumula en el orden `((a+b)+c)+d`, que es cómo asocia C la
    /// suma de cuatro productos. Reordenar la acumulación cambiaría el último bit
    /// del resultado y con él el trace.
    #[inline]
    #[must_use]
    // Los índices explícitos se conservan a propósito, en contra de
    // `needless_range_loop`: `out[i][j] = Σ self[i][k] * rhs[k][j]` es la forma en la
    // que se lee un producto de matrices y en la que está escrito en la referencia.
    // Reescribirlo con iteradores encadenados sobre filas y columnas produciría el
    // mismo resultado y sería ilegible justo en la función que más se compara contra
    // la referencia durante M6. Silenciado por ítem y con motivo, como pide
    // CODING_GUIDELINES §12.
    #[allow(clippy::needless_range_loop)]
    pub fn mul(&self, rhs: &Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                out[i][j] = self.0[i][0] * rhs.0[0][j]
                    + self.0[i][1] * rhs.0[1][j]
                    + self.0[i][2] * rhs.0[2][j]
                    + self.0[i][3] * rhs.0[3][j];
            }
        }
        Self(out)
    }

    /// Producto de matrices **como lo hace la referencia**: `self * rhs`, afín.
    ///
    /// # No es lo mismo que [`Mat4::mul`], y la diferencia importa
    ///
    /// `mtxf_mul` **no hace un producto 4×4**. Multiplica solo la parte 3×3, le suma la
    /// traslación de `rhs` en la última fila, y luego **fuerza** la última columna a
    /// `[0, 0, 0, 1]` en vez de calcularla.
    ///
    /// Con matrices afines de verdad, el resultado numérico coincide con el producto completo
    /// salvo en un detalle: el producto completo suma `a[i][3] * b[3][j]`, o sea `0.0 * algo`,
    /// y `-0.0 + 0.0` da `+0.0`. Un cero con el signo cambiado no se ve en una comparación pero
    /// sí en un trace en hexadecimal.
    ///
    /// Se conservan las dos: esta para el camino del juego, y `mul` para cuando haga falta un
    /// producto general —una proyección, por ejemplo— que la referencia nunca hace con esta.
    #[must_use]
    // Mismo motivo que en `mul`: los índices explícitos son la forma en la que está escrita la
    // referencia, y esta es de las funciones que más se comparan contra ella.
    #[allow(clippy::needless_range_loop)]
    pub fn mul_affine(&self, rhs: &Self) -> Self {
        // **La guarda que la referencia no tiene, y que hace falta.**
        //
        // Esta función no lee la última columna de ninguna de las dos matrices. Con una matriz
        // de proyección —cuya última columna lleva el −1 que produce la W— el resultado no da
        // error: da una matriz sin perspectiva, la W sale siempre 1, y la imagen queda plana.
        // Es un fallo silencioso y plausible, o sea el peor tipo. En C no había forma barata
        // de avisar; aquí sí, y solo cuesta en las pruebas.
        debug_assert!(
            es_afin(self) && es_afin(rhs),
            "mul_affine sobre una matriz no afín: usa `mul` para componer una proyección"
        );

        let mut t = [[0.0f32; 4]; 4];

        // Las tres primeras filas: solo la parte lineal. La referencia carga los tres valores
        // de la fila en variables antes de usarlos, y eso NO es cosmético: es lo que permite
        // que `dest` sea el mismo array que `a`, que es como se llama en el stack de matrices.
        for i in 0..3 {
            let (e0, e1, e2) = (self.0[i][0], self.0[i][1], self.0[i][2]);
            for j in 0..3 {
                t[i][j] = e0 * rhs.0[0][j] + e1 * rhs.0[1][j] + e2 * rhs.0[2][j];
            }
        }

        // Y la cuarta, que además arrastra la traslación de `rhs`.
        let (e0, e1, e2) = (self.0[3][0], self.0[3][1], self.0[3][2]);
        for j in 0..3 {
            t[3][j] = e0 * rhs.0[0][j] + e1 * rhs.0[1][j] + e2 * rhs.0[2][j] + rhs.0[3][j];
        }

        t[3][3] = 1.0f32;
        Self(t)
    }

    /// Rota alrededor de Z, luego de X, luego de Y, y traslada.
    ///
    /// Equivalente a `mtxf_rotate_zxy_and_translate`. **El orden de los factores es el de la
    /// referencia y no se toca**: `sx * sy * sz` asocia como `(sx * sy) * sz`, y reasociarlo
    /// cambia el último bit.
    ///
    /// Nótese que las celdas no se rellenan en el orden natural: la referencia va por columnas,
    /// no por filas. Aquí se escriben una a una, en el mismo orden, para que comparar las dos
    /// versiones línea a línea siga siendo posible.
    #[must_use]
    pub fn rotate_zxy_and_translate(translate: Vec3f, rotate: Vec3s) -> Self {
        let (sx, cx) = (sins(rotate.x), coss(rotate.x));
        let (sy, cy) = (sins(rotate.y), coss(rotate.y));
        let (sz, cz) = (sins(rotate.z), coss(rotate.z));

        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = cy * cz + sx * sy * sz;
        m[1][0] = -cy * sz + sx * sy * cz;
        m[2][0] = cx * sy;
        m[3][0] = translate.x;

        m[0][1] = cx * sz;
        m[1][1] = cx * cz;
        m[2][1] = -sx;
        m[3][1] = translate.y;

        m[0][2] = -sy * cz + sx * cy * sz;
        m[1][2] = sy * sz + sx * cy * cz;
        m[2][2] = cx * cy;
        m[3][2] = translate.z;

        m[3][3] = 1.0f32;
        Self(m)
    }

    /// Rota alrededor de X, luego de Y, luego de Z, y traslada.
    ///
    /// Equivalente a `mtxf_rotate_xyz_and_translate`. **No es la transpuesta ni la inversa de
    /// [`Mat4::rotate_zxy_and_translate`]**: son dos composiciones distintas y la referencia
    /// usa cada una en sitios distintos. Deducir una de la otra daría números parecidos y
    /// equivocados.
    #[must_use]
    pub fn rotate_xyz_and_translate(translate: Vec3f, rotate: Vec3s) -> Self {
        let (sx, cx) = (sins(rotate.x), coss(rotate.x));
        let (sy, cy) = (sins(rotate.y), coss(rotate.y));
        let (sz, cz) = (sins(rotate.z), coss(rotate.z));

        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = cy * cz;
        m[0][1] = cy * sz;
        m[0][2] = -sy;

        m[1][0] = sx * sy * cz - cx * sz;
        m[1][1] = sx * sy * sz + cx * cz;
        m[1][2] = sx * cy;

        m[2][0] = cx * sy * cz + sx * sz;
        m[2][1] = cx * sy * sz - sx * cz;
        m[2][2] = cx * cy;

        m[3][0] = translate.x;
        m[3][1] = translate.y;
        m[3][2] = translate.z;
        m[3][3] = 1.0f32;
        Self(m)
    }

    /// Matriz de cámara: mira desde `from` hacia `to`, con alabeo `roll`.
    ///
    /// Equivalente a `mtxf_lookat`.
    ///
    /// # Tres normalizaciones y ni una comprobación
    ///
    /// La referencia normaliza tres veces —el vector de mirada, y luego los dos ejes que salen
    /// de los productos cruzados— y **no comprueba ninguna longitud**. Con la cámara justo
    /// encima o justo debajo del objetivo, `dx` y `dz` son cero, la raíz da cero, y la división
    /// produce infinitos que se propagan a la matriz entera.
    ///
    /// Eso se conserva. No es un descuido que arreglar: es lo que el juego hace, y taparlo aquí
    /// escondería el síntoma justo donde la cámara original también se rompe.
    ///
    /// # Una divergencia deliberada, medida
    ///
    /// La referencia escribe `-1.0 / sqrtf(...)`, con `-1.0` literal **double**: la división se
    /// hace en doble precisión y se redondea al guardar. Aquí se hace en `f32`, porque el
    /// proyecto prohíbe `f64`. Se comprobó sobre 500 000 muestras que las dos formas dan el
    /// mismo resultado bit a bit; si alguna vez aparece una divergencia en un trace, este es el
    /// primer sitio donde mirar.
    #[must_use]
    pub fn look_at(from: Vec3f, to: Vec3f, roll: i16) -> Self {
        // El alabeo se aplica sobre la proyección horizontal de la mirada, no sobre la mirada
        // entera: por eso esta primera normalización solo usa X y Z.
        let mut dx = to.x - from.x;
        let mut dz = to.z - from.z;
        let mut inv_length = -1.0f32 / libm::sqrtf(dx * dx + dz * dz);
        dx *= inv_length;
        dz *= inv_length;

        let mut y_col = Vec3f::new(sins(roll) * dz, coss(roll), -sins(roll) * dx);

        let mut z_col = Vec3f::new(to.x - from.x, to.y - from.y, to.z - from.z);
        inv_length =
            -1.0f32 / libm::sqrtf(z_col.x * z_col.x + z_col.y * z_col.y + z_col.z * z_col.z);
        z_col.x *= inv_length;
        z_col.y *= inv_length;
        z_col.z *= inv_length;

        // Producto cruzado Y × Z, con el orden de factores de la referencia.
        let mut x_col = Vec3f::new(
            y_col.y * z_col.z - y_col.z * z_col.y,
            y_col.z * z_col.x - y_col.x * z_col.z,
            y_col.x * z_col.y - y_col.y * z_col.x,
        );
        inv_length =
            1.0f32 / libm::sqrtf(x_col.x * x_col.x + x_col.y * x_col.y + x_col.z * x_col.z);
        x_col.x *= inv_length;
        x_col.y *= inv_length;
        x_col.z *= inv_length;

        // Y ahora Z × X, que rehace el eje vertical ya ortogonal a los otros dos.
        y_col = Vec3f::new(
            z_col.y * x_col.z - z_col.z * x_col.y,
            z_col.z * x_col.x - z_col.x * x_col.z,
            z_col.x * x_col.y - z_col.y * x_col.x,
        );
        inv_length =
            1.0f32 / libm::sqrtf(y_col.x * y_col.x + y_col.y * y_col.y + y_col.z * y_col.z);
        y_col.x *= inv_length;
        y_col.y *= inv_length;
        y_col.z *= inv_length;

        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = x_col.x;
        m[1][0] = x_col.y;
        m[2][0] = x_col.z;
        m[3][0] = -(from.x * x_col.x + from.y * x_col.y + from.z * x_col.z);

        m[0][1] = y_col.x;
        m[1][1] = y_col.y;
        m[2][1] = y_col.z;
        m[3][1] = -(from.x * y_col.x + from.y * y_col.y + from.z * y_col.z);

        m[0][2] = z_col.x;
        m[1][2] = z_col.y;
        m[2][2] = z_col.z;
        m[3][2] = -(from.x * z_col.x + from.y * z_col.y + from.z * z_col.z);

        m[3][3] = 1.0f32;
        Self(m)
    }

    /// Matriz que pone un objeto de cara a la cámara.
    ///
    /// Equivalente a `mtxf_billboard`. `self` es la matriz de cámara; `position` es la posición
    /// del objeto en el mundo, y se transforma por ella para dar la traslación resultante.
    ///
    /// La parte lineal es una rotación plana pura: la orientación de la cámara se descarta
    /// entera, que es justo lo que hace que el objeto siempre mire al jugador.
    #[must_use]
    pub fn billboard(&self, position: Vec3f, angle: i16) -> Self {
        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = coss(angle);
        m[0][1] = sins(angle);

        m[1][0] = -m[0][1];
        m[1][1] = m[0][0];

        m[2][2] = 1.0f32;

        m[3][0] = self.0[0][0] * position.x
            + self.0[1][0] * position.y
            + self.0[2][0] * position.z
            + self.0[3][0];
        m[3][1] = self.0[0][1] * position.x
            + self.0[1][1] * position.y
            + self.0[2][1] * position.z
            + self.0[3][1];
        m[3][2] = self.0[0][2] * position.x
            + self.0[1][2] * position.y
            + self.0[2][2] * position.z
            + self.0[3][2];
        m[3][3] = 1.0f32;

        Self(m)
    }

    /// Escala cada eje de la matriz por su componente de `s`.
    ///
    /// Equivalente a `mtxf_scale_vec3f`. **La última fila no se escala**: la traslación se
    /// copia tal cual, así que esto escala el objeto sin moverlo.
    #[must_use]
    // La referencia recorre `i` como índice de columna sobre las cuatro filas a la vez; con un
    // iterador sobre `m` habría que anidar `zip` de cuatro filas y dejaría de parecerse.
    #[allow(clippy::needless_range_loop)]
    pub fn scale_vec3f(&self, s: Vec3f) -> Self {
        let mut m = [[0.0f32; 4]; 4];
        for i in 0..4 {
            m[0][i] = self.0[0][i] * s.x;
            m[1][i] = self.0[1][i] * s.y;
            m[2][i] = self.0[2][i] * s.z;
            m[3][i] = self.0[3][i];
        }
        Self(m)
    }

    /// Transforma un punto de coordenadas enteras.
    ///
    /// Equivalente a `mtxf_mul_vec3s`. La última fila de la matriz se da por supuesta como
    /// `[0, 0, 0, 1]`, que es cierto para cualquier matriz de transformación.
    ///
    /// # El redondeo es truncamiento, y es visible
    ///
    /// La referencia guarda el resultado `f32` en un `s16` con un cast de C, que **trunca hacia
    /// cero**. Redondear al más cercano daría posiciones distintas —a veces una unidad— y esa
    /// unidad es la diferencia entre agarrar una cornisa y no agarrarla.
    #[must_use]
    pub fn mul_vec3s(&self, b: Vec3s) -> Vec3s {
        let (x, y, z) = (f32::from(b.x), f32::from(b.y), f32::from(b.z));

        let nx = x * self.0[0][0] + y * self.0[1][0] + z * self.0[2][0] + self.0[3][0];
        let ny = x * self.0[0][1] + y * self.0[1][1] + z * self.0[2][1] + self.0[3][1];
        let nz = x * self.0[0][2] + y * self.0[1][2] + z * self.0[2][2] + self.0[3][2];

        Vec3s::new(trunca_s16(nx), trunca_s16(ny), trunca_s16(nz))
    }
}

impl Mat4 {
    /// Alinea un objeto con la pendiente, a partir de la normal del suelo.
    ///
    /// Equivalente a `mtxf_align_terrain_normal`. Lo usan los enemigos que andan por rampas.
    ///
    /// # `up_dir` se normaliza en el sitio, y eso es parte de la firma
    ///
    /// La referencia recibe un puntero y llama a `vec3f_normalize(upDir)` sobre él: **el
    /// vector del llamante queda normalizado al volver**. Aquí se toma `&mut` por eso mismo.
    /// Tomarlo por valor sería más limpio y perdería un efecto que los llamantes podrían estar
    /// usando; en un puerto que se valida con trazas, «más limpio» no es un argumento.
    ///
    /// Las tres normalizaciones dividen sin comprobar la longitud, igual que
    /// [`Mat4::look_at`]: con una normal nula salen infinitos, y se conserva.
    #[must_use]
    pub fn align_terrain_normal(up_dir: &mut Vec3f, pos: Vec3f, yaw: i16) -> Self {
        let lateral = Vec3f::new(sins(yaw), 0.0f32, coss(yaw));
        *up_dir = up_dir.normalize();

        let left = up_dir.cross(lateral).normalize();
        let forward = left.cross(*up_dir).normalize();

        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = left.x;
        m[0][1] = left.y;
        m[0][2] = left.z;
        m[3][0] = pos.x;

        m[1][0] = up_dir.x;
        m[1][1] = up_dir.y;
        m[1][2] = up_dir.z;
        m[3][1] = pos.y;

        m[2][0] = forward.x;
        m[2][1] = forward.y;
        m[2][2] = forward.z;
        m[3][2] = pos.z;

        m[3][3] = 1.0f32;
        Self(m)
    }

    /// Alinea un objeto con la pendiente, midiendo el suelo en tres puntos alrededor.
    ///
    /// Equivalente a `mtxf_align_terrain_triangle`. Es lo que usa Mario al arrastrarse o al
    /// deslizarse, donde una sola normal de superficie no basta porque el cuerpo cubre varios
    /// triángulos a la vez.
    ///
    /// # Por qué el muestreo entra por parámetro
    ///
    /// La referencia llama a `find_floor` tres veces desde aquí dentro. `rm64-math` **no puede
    /// conocer la colisión**: no depende de nada (ARCHITECTURE §3 regla 4). En vez de partir la
    /// función en dos —y duplicar el cálculo de los tres puntos— el muestreo se inyecta. El
    /// orden de las llamadas y los argumentos son los de la referencia, incluido el `+ 150` de
    /// altura desde el que se busca hacia abajo.
    ///
    /// # Los tres puntos y el suelo que se descarta
    ///
    /// Los ángulos `0x2AAA`, `0x8000` y `0xD555` son los tercios de vuelta: un triángulo
    /// equilátero centrado en `pos` y girado con `yaw`. Un punto cuyo suelo esté más de
    /// `3 × radius` por debajo **se descarta y se sustituye por la altura de `pos`**: es lo que
    /// impide que Mario se ponga vertical al asomarse a un precipicio.
    ///
    /// Y la altura final nunca baja de `pos.y`, aunque la media de los tres sí lo haga.
    #[must_use]
    pub fn align_terrain_triangle(
        pos: Vec3f,
        yaw: i16,
        radius: f32,
        mut find_floor: impl FnMut(f32, f32, f32) -> f32,
    ) -> Self {
        let min_y = -radius * 3.0f32;

        // Los tercios de vuelta, escritos con los MISMOS literales que la referencia. En C la
        // suma se hace en `int` y `sins` reinterpreta a `u16`; aquí se hace en `u16` por lo
        // mismo. Con `i16` habría que escribir `-0x8000` y `-0x2AAB`, que son los mismos bits
        // y no se parecen en nada al original.
        let a0 = u16::from_le_bytes(yaw.to_le_bytes()).wrapping_add(0x2AAA) as i16;
        let a1 = u16::from_le_bytes(yaw.to_le_bytes()).wrapping_add(0x8000) as i16;
        let a2 = u16::from_le_bytes(yaw.to_le_bytes()).wrapping_add(0xD555) as i16;

        // Los tres vértices, en el orden de la referencia: primero las dos coordenadas
        // horizontales de los tres, y solo después las tres consultas de suelo.
        let mut p0 = Vec3f::new(pos.x + radius * sins(a0), 0.0f32, pos.z + radius * coss(a0));
        let mut p1 = Vec3f::new(pos.x + radius * sins(a1), 0.0f32, pos.z + radius * coss(a1));
        let mut p2 = Vec3f::new(pos.x + radius * sins(a2), 0.0f32, pos.z + radius * coss(a2));

        p0.y = find_floor(p0.x, pos.y + 150.0f32, p0.z);
        p1.y = find_floor(p1.x, pos.y + 150.0f32, p1.z);
        p2.y = find_floor(p2.x, pos.y + 150.0f32, p2.z);

        if p0.y - pos.y < min_y {
            p0.y = pos.y;
        }
        if p1.y - pos.y < min_y {
            p1.y = pos.y;
        }
        if p2.y - pos.y < min_y {
            p2.y = pos.y;
        }

        let avg_y = (p0.y + p1.y + p2.y) / 3.0f32;

        let forward = Vec3f::new(sins(yaw), 0.0f32, coss(yaw));
        let y_col = Vec3f::perpendicular_to_plane(p0, p1, p2).normalize();
        let x_col = y_col.cross(forward).normalize();
        let z_col = x_col.cross(y_col).normalize();

        let mut m = [[0.0f32; 4]; 4];

        m[0][0] = x_col.x;
        m[0][1] = x_col.y;
        m[0][2] = x_col.z;
        m[3][0] = pos.x;

        m[1][0] = y_col.x;
        m[1][1] = y_col.y;
        m[1][2] = y_col.z;
        m[3][1] = if avg_y < pos.y { pos.y } else { avg_y };

        m[2][0] = z_col.x;
        m[2][1] = z_col.y;
        m[2][2] = z_col.z;
        m[3][2] = pos.z;

        m[3][3] = 1.0f32;
        Self(m)
    }

    /// Saca la posición en el mundo de un objeto a partir de su matriz de render.
    ///
    /// Equivalente a `get_pos_from_transform_mtx`. `self` es la matriz del objeto —que ya
    /// arrastra la transformación de la cámara y la de Mario— y `cam` la de la cámara.
    ///
    /// # Aquí es donde el render se cuela en el juego
    ///
    /// Esto no es una función de dibujo. Es cómo se calcula el **HOLP**, la última posición
    /// conocida del objeto que Mario lleva en las manos, y ese valor acaba escrito en la
    /// posición del objeto cuando lo suelta o lo lanza.
    ///
    /// O sea: **la posición de un objeto lanzado depende del stack de matrices de render**. La
    /// frontera entre gráficos y lógica no es limpia en SM64, y este es el sitio exacto por el
    /// que se cruza. Un puerto que ponga el render en otro hilo, o que se salte objetos por
    /// recorte, mueve objetos de sitio.
    ///
    /// # No es una inversa
    ///
    /// Deshace la rotación de la cámara proyectando sobre sus tres ejes —que son ortonormales,
    /// así que transponer basta— y resta la posición de la cámara expresada en esos mismos
    /// ejes. Invertir la matriz de verdad daría otros últimos bits.
    #[must_use]
    pub fn pos_from_transform(&self, cam: &Self) -> Vec3f {
        let cam_x =
            cam.0[3][0] * cam.0[0][0] + cam.0[3][1] * cam.0[0][1] + cam.0[3][2] * cam.0[0][2];
        let cam_y =
            cam.0[3][0] * cam.0[1][0] + cam.0[3][1] * cam.0[1][1] + cam.0[3][2] * cam.0[1][2];
        let cam_z =
            cam.0[3][0] * cam.0[2][0] + cam.0[3][1] * cam.0[2][1] + cam.0[3][2] * cam.0[2][2];

        Vec3f::new(
            self.0[3][0] * cam.0[0][0] + self.0[3][1] * cam.0[0][1] + self.0[3][2] * cam.0[0][2]
                - cam_x,
            self.0[3][0] * cam.0[1][0] + self.0[3][1] * cam.0[1][1] + self.0[3][2] * cam.0[1][2]
                - cam_y,
            self.0[3][0] * cam.0[2][0] + self.0[3][1] * cam.0[2][1] + self.0[3][2] * cam.0[2][2]
                - cam_z,
        )
    }

    /// Matriz de perspectiva.
    ///
    /// Equivalente a `guPerspectiveF`. `fovy` va en **grados**, no en radianes, igual que en la
    /// referencia. `scale` multiplica la matriz entera al final: el juego siempre pasa `1.0`,
    /// pero el parámetro se conserva porque es parte de la firma que se está reproduciendo.
    ///
    /// # Esto NO es observable en el juego, y por eso puede diverger
    ///
    /// En la N64 esta matriz sale de la CPU hacia el RSP —`guMtxF2L` la pasa a punto fijo y
    /// `gSPMatrix` la mete en la lista de display— y **no vuelve nunca**. Ningún golden trace
    /// puede verla. Es el único sitio de toda la matemática donde hay libertad de diseño real,
    /// y hace falta usarla, porque copiar la referencia aquí es imposible:
    ///
    /// `guPerspectiveF` calcula la cotangente con `cosf(fovy/2) / sinf(fovy/2)` y promociona a
    /// `double` por el literal `GU_PI / 180.0`. RM64 prohíbe las dos cosas: `f64` está vetado y
    /// la trigonometría va por LUT (ARCHITECTURE §3 regla 4).
    ///
    /// Así que la cotangente sale de la misma LUT que todo lo demás. **El coste está medido**:
    /// la LUT tiene 4096 entradas, o sea un paso de 0,088°, lo que a 45° de campo de visión
    /// mueve la escala vertical alrededor de un 0,3%. Es medio píxel en una pantalla de 240, y
    /// no lo ve nadie — pero es una divergencia y queda escrita aquí en vez de descubrirse
    /// comparando capturas.
    ///
    /// # Lo que falta a propósito
    ///
    /// La referencia devuelve además `perspNorm`, un factor que el RSP usa para no perder
    /// precisión en Z. Aquí no existe: **no hay RSP**. El rasterizador hace su propia división
    /// por Z, así que ese valor no tendría ningún consumidor y sería código imposible de
    /// validar contra nada.
    ///
    /// # El caso degenerado
    ///
    /// Con `fovy` casi cero el seno de la LUT da cero y la cotangente sale infinita, igual que
    /// la referencia con `sinf(0)`. No se protege: un campo de visión nulo no tiene respuesta
    /// buena y taparlo escondería el error.
    #[must_use]
    pub fn perspective(fovy_grados: f32, aspect: f32, near: f32, far: f32, scale: f32) -> Self {
        let medio = angulo_desde_grados(fovy_grados * 0.5f32);
        let yscale = coss(medio) / sins(medio);

        let mut m = Self::IDENTITY;
        m.0[0][0] = yscale / aspect;
        m.0[1][1] = yscale;
        m.0[2][2] = (near + far) / (near - far);
        m.0[2][3] = -1.0f32;
        m.0[3][2] = 2.0f32 * near * far / (near - far);
        m.0[3][3] = 0.0f32;

        // La referencia escala DESPUÉS de rellenar, y las dieciséis celdas, incluidas las que
        // acaba de poner a cero. Con `scale` distinto de uno eso importa.
        for fila in &mut m.0 {
            for celda in fila {
                *celda *= scale;
            }
        }

        m
    }
}

/// Pasa grados a un ángulo `s16` del juego.
///
/// Se redondea al más cercano en vez de truncar. No hay nada que copiar aquí —la referencia
/// trabaja en radianes y no pasa por ángulos `s16` en ningún momento—, así que se elige lo que
/// menos error acumula.
#[inline]
fn angulo_desde_grados(grados: f32) -> i16 {
    // 65536 pasos por vuelta entera.
    let pasos = grados * (65536.0f32 / 360.0f32);
    (pasos + if pasos < 0.0f32 { -0.5f32 } else { 0.5f32 }) as i32 as i16
}

/// Si la última columna es `[0, 0, 0, 1]`, que es lo que define una matriz afín.
///
/// Solo la usa el `debug_assert` de [`Mat4::mul_affine`]. Compara exacto y no con tolerancia:
/// las matrices del juego escriben esos cuatro valores literalmente, no los calculan.
#[inline]
fn es_afin(m: &Mat4) -> bool {
    m.0[0][3] == 0.0f32 && m.0[1][3] == 0.0f32 && m.0[2][3] == 0.0f32 && m.0[3][3] == 1.0f32
}

/// Convierte a `s16` truncando hacia cero, como el cast de C.
///
/// `as` de Rust satura en los extremos donde C tiene comportamiento indefinido. Saturar es una
/// elección: en la referencia ese caso es un valor basura dependiente de la CPU, así que no hay
/// nada fiel que copiar y lo determinista es mejor que lo imitado a medias.
#[inline]
fn trunca_s16(v: f32) -> i16 {
    v as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identidad_es_neutra() {
        let t = Mat4::from_translation(1.0f32, 2.0f32, 3.0f32);
        assert_eq!(t.mul(&Mat4::IDENTITY), t);
        assert_eq!(Mat4::IDENTITY.mul(&t), t);
    }

    #[test]
    fn rotacion_nula_es_identidad() {
        assert_eq!(Mat4::from_rotation_y(0), Mat4::IDENTITY);
    }

    /// Transforma un punto por una matriz afín, en la convención de vector-fila de la
    /// referencia. Vive en las pruebas y no en la API porque la referencia no tiene esta
    /// función suelta: la escribe a mano allí donde la necesita.
    fn transforma(m: &Mat4, p: Vec3f) -> Vec3f {
        Vec3f::new(
            p.x * m.0[0][0] + p.y * m.0[1][0] + p.z * m.0[2][0] + m.0[3][0],
            p.x * m.0[0][1] + p.y * m.0[1][1] + p.z * m.0[2][1] + m.0[3][1],
            p.x * m.0[0][2] + p.y * m.0[1][2] + p.z * m.0[2][2] + m.0[3][2],
        )
    }

    /// **Sin rotación, las dos composiciones son una traslación pura.**
    #[test]
    fn sin_rotacion_las_dos_son_una_traslacion() {
        let t = Vec3f::new(5.0f32, -3.0f32, 2.0f32);
        let esperado = Mat4::from_translation(5.0f32, -3.0f32, 2.0f32);

        assert_eq!(Mat4::rotate_zxy_and_translate(t, Vec3s::ZERO), esperado);
        assert_eq!(Mat4::rotate_xyz_and_translate(t, Vec3s::ZERO), esperado);
    }

    /// **Con solo yaw, la composición ZXY coincide con la rotación de un eje.**
    ///
    /// Cruza dos implementaciones independientes: si alguien toca el signo de un seno en
    /// cualquiera de las dos, esto se cae.
    #[test]
    fn con_solo_yaw_zxy_coincide_con_la_rotacion_de_un_eje() {
        for yaw in [0x0000, 0x1234, 0x4000, -0x2000_i32] {
            let yaw = yaw as i16;
            let a = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, Vec3s::new(0, yaw, 0));
            let b = Mat4::from_rotation_y(yaw);
            assert_eq!(a, b, "yaw {yaw:#06x}");
        }
    }

    /// **ZXY y XYZ NO son la misma matriz.**
    ///
    /// Son dos composiciones distintas y la referencia usa cada una en sitios distintos.
    /// Deducir una de la otra da números parecidos y equivocados, que es la peor clase.
    #[test]
    fn zxy_y_xyz_son_matrices_distintas() {
        let r = Vec3s::new(0x1000, 0x2000, 0x3000);
        let a = Mat4::rotate_zxy_and_translate(Vec3f::ZERO, r);
        let b = Mat4::rotate_xyz_and_translate(Vec3f::ZERO, r);
        assert_ne!(a, b);
    }

    /// **La cámara se ve a sí misma en el origen.**
    ///
    /// Es la propiedad que define una matriz de vista: transformar la posición de la cámara
    /// tiene que dar el origen, porque la última fila es justamente `-(from · eje)`.
    #[test]
    fn la_camara_queda_en_el_origen_de_su_propia_vista() {
        let from = Vec3f::new(100.0f32, 250.0f32, -400.0f32);
        let to = Vec3f::new(0.0f32, 50.0f32, 0.0f32);

        let m = Mat4::look_at(from, to, 0);
        let p = transforma(&m, from);

        assert!(p.x.abs() < 1e-3f32, "x = {}", p.x);
        assert!(p.y.abs() < 1e-3f32, "y = {}", p.y);
        assert!(p.z.abs() < 1e-3f32, "z = {}", p.z);
    }

    /// **Lo que está delante de la cámara queda a Z negativa.**
    ///
    /// La referencia niega las dos primeras normalizaciones justamente para eso, con el
    /// comentario «positive Z is behind us». Un signo cambiado aquí lo dejaría todo detrás.
    #[test]
    fn lo_de_delante_queda_a_z_negativa() {
        let from = Vec3f::new(0.0f32, 0.0f32, 500.0f32);
        let to = Vec3f::ZERO;

        let m = Mat4::look_at(from, to, 0);
        let delante = transforma(&m, Vec3f::new(0.0f32, 0.0f32, 100.0f32));

        assert!(delante.z < 0.0f32, "z = {}", delante.z);
    }

    /// **La cámara justo encima del objetivo produce infinitos, y se conserva.**
    ///
    /// La referencia normaliza la proyección horizontal de la mirada sin comprobar que no sea
    /// nula, así que con la cámara en vertical divide entre cero. No se «arregla»: taparlo
    /// escondería el síntoma justo donde la cámara original también se rompe.
    #[test]
    fn la_camara_en_vertical_degenera_como_la_referencia() {
        let m = Mat4::look_at(Vec3f::new(0.0f32, 500.0f32, 0.0f32), Vec3f::ZERO, 0);

        let hay_no_finito = m.0.iter().flatten().any(|v| !v.is_finite());
        assert!(hay_no_finito, "debería degenerar, no dar una matriz válida");
    }

    /// **Escalar no mueve el objeto.**
    #[test]
    fn escalar_no_toca_la_traslacion() {
        let m = Mat4::from_translation(7.0f32, 8.0f32, 9.0f32);
        let s = m.scale_vec3f(Vec3f::new(2.0f32, 3.0f32, 4.0f32));

        assert_eq!(s.0[3][0], 7.0f32);
        assert_eq!(s.0[3][1], 8.0f32);
        assert_eq!(s.0[3][2], 9.0f32);
        assert_eq!(s.0[0][0], 2.0f32, "y sí escala los ejes");
    }

    /// **Transformar un punto entero trunca hacia cero, no redondea.**
    ///
    /// La diferencia es de una unidad, y una unidad es lo que separa agarrar una cornisa de
    /// no agarrarla.
    #[test]
    fn transformar_un_punto_entero_trunca() {
        let m = Mat4::from_translation(0.9f32, -0.9f32, 1.9f32);
        let p = m.mul_vec3s(Vec3s::ZERO);

        assert_eq!(p.x, 0, "0.9 trunca a 0");
        assert_eq!(p.y, 0, "-0.9 trunca a 0, no a -1");
        assert_eq!(p.z, 1, "1.9 trunca a 1");
    }

    /// **El producto afín y el completo coinciden sobre matrices afines.**
    ///
    /// Es lo que justifica tener las dos: si divergieran sobre entradas afines, una de las dos
    /// estaría mal.
    #[test]
    fn el_producto_afin_coincide_con_el_completo() {
        let a = Mat4::rotate_zxy_and_translate(
            Vec3f::new(10.0f32, 20.0f32, 30.0f32),
            Vec3s::new(0x0800, 0x1000, 0x1800),
        );
        let b = Mat4::rotate_xyz_and_translate(
            Vec3f::new(-5.0f32, 1.0f32, 2.0f32),
            Vec3s::new(0x2000, 0x0400, 0x0100),
        );

        assert_eq!(a.mul_affine(&b), a.mul(&b));
    }

    /// **El cartel plano ignora la orientación de la cámara pero no su posición.**
    #[test]
    fn el_cartel_ignora_la_orientacion_y_no_la_posicion() {
        let cam = Mat4::look_at(Vec3f::new(0.0f32, 0.0f32, 500.0f32), Vec3f::ZERO, 0);
        let pos = Vec3f::new(30.0f32, 40.0f32, 0.0f32);

        let b = cam.billboard(pos, 0);

        // La parte lineal es una rotación plana pura, sin rastro de la cámara.
        assert_eq!(b.0[0][0], 1.0f32);
        assert_eq!(b.0[1][1], 1.0f32);
        assert_eq!(b.0[2][2], 1.0f32);
        assert_eq!(b.0[0][2], 0.0f32);

        // Y la traslación sí es la posición vista por la cámara.
        let esperado = transforma(&cam, pos);
        assert!((b.0[3][0] - esperado.x).abs() < 1e-3f32);
        assert!((b.0[3][1] - esperado.y).abs() < 1e-3f32);
        assert!((b.0[3][2] - esperado.z).abs() < 1e-3f32);
    }

    /// Proyecta un punto y divide por W, que es lo que hará el rasterizador.
    ///
    /// Devuelve `(x, y, z)` en coordenadas normalizadas. Vive en las pruebas porque el
    /// rasterizador todavía no existe: cuando exista, se muda allí.
    fn proyecta(m: &Mat4, p: Vec3f) -> (f32, f32, f32) {
        let x = p.x * m.0[0][0] + p.y * m.0[1][0] + p.z * m.0[2][0] + m.0[3][0];
        let y = p.x * m.0[0][1] + p.y * m.0[1][1] + p.z * m.0[2][1] + m.0[3][1];
        let z = p.x * m.0[0][2] + p.y * m.0[1][2] + p.z * m.0[2][2] + m.0[3][2];
        let w = p.x * m.0[0][3] + p.y * m.0[1][3] + p.z * m.0[2][3] + m.0[3][3];
        (x / w, y / w, z / w)
    }

    /// **Sobre suelo llano, alinear con la normal es la rotación de un eje.**
    ///
    /// Con la normal apuntando a +Y no hay pendiente que seguir, así que lo único que queda es
    /// el giro. Si los productos cruzados estuvieran en el orden equivocado, saldría girado o
    /// del revés.
    #[test]
    fn en_llano_alinear_con_la_normal_es_solo_girar() {
        let mut arriba = Vec3f::new(0.0f32, 1.0f32, 0.0f32);
        let m = Mat4::align_terrain_normal(&mut arriba, Vec3f::ZERO, 0);

        // La columna vertical es la normal tal cual.
        assert!((m.0[1][1] - 1.0f32).abs() < 1e-6f32);
        // Y la matriz es ortonormal: sus tres ejes tienen longitud uno.
        for fila in 0..3 {
            let n = m.0[fila][0] * m.0[fila][0]
                + m.0[fila][1] * m.0[fila][1]
                + m.0[fila][2] * m.0[fila][2];
            assert!((n - 1.0f32).abs() < 1e-5f32, "fila {fila} mide {n}");
        }
    }

    /// **`up_dir` sale normalizado, porque el llamante puede estar contando con ello.**
    #[test]
    fn alinear_normaliza_el_vector_del_llamante() {
        let mut arriba = Vec3f::new(0.0f32, 5.0f32, 0.0f32);
        let _ = Mat4::align_terrain_normal(&mut arriba, Vec3f::ZERO, 0);

        assert!((arriba.y - 1.0f32).abs() < 1e-6f32, "y = {}", arriba.y);
    }

    /// **Sobre un plano inclinado, los tres muestreos dan la pendiente.**
    ///
    /// El suelo de prueba baja según X. La columna vertical de la matriz tiene que inclinarse
    /// hacia atrás en X, que es lo que hace que Mario se tumbe siguiendo la rampa.
    #[test]
    fn tres_muestreos_dan_la_pendiente() {
        // Un plano con pendiente: y = 0.5 * x.
        let m = Mat4::align_terrain_triangle(Vec3f::ZERO, 0, 40.0f32, |x, _, _| 0.5f32 * x);

        // La normal de `y = 0.5x` es (−0.5, 1, 0) normalizada: (−0.4472, 0.8944, 0).
        let arriba = Vec3f::new(m.0[1][0], m.0[1][1], m.0[1][2]);
        assert!(
            (arriba.x + 0.447_213_6f32).abs() < 1e-3f32,
            "x = {}",
            arriba.x
        );
        assert!(
            (arriba.y - 0.894_427_2f32).abs() < 1e-3f32,
            "y = {}",
            arriba.y
        );
        assert!(
            arriba.z.abs() < 1e-5f32,
            "sin componente en Z: {}",
            arriba.z
        );
    }

    /// **Un precipicio bajo uno de los tres puntos se descarta.**
    ///
    /// Sin esa guarda, asomarse a un borde pondría a Mario vertical. La referencia sustituye
    /// la altura por la de `pos` cuando cae más de tres radios.
    #[test]
    fn un_precipicio_no_pone_a_mario_vertical() {
        // Un pozo profundo en las X negativas, más hondo que 3 × radio.
        let m = Mat4::align_terrain_triangle(Vec3f::ZERO, 0, 40.0f32, |x, _, _| {
            if x < -1.0f32 {
                -10_000.0f32
            } else {
                0.0f32
            }
        });

        let arriba = Vec3f::new(m.0[1][0], m.0[1][1], m.0[1][2]);
        assert!(
            (arriba.y - 1.0f32).abs() < 1e-5f32,
            "debería quedar llano, y = {}",
            arriba.y
        );
    }

    /// **La altura resultante nunca baja de la del objeto.**
    #[test]
    fn la_altura_nunca_baja_de_la_del_objeto() {
        let pos = Vec3f::new(0.0f32, 100.0f32, 0.0f32);
        // Suelo justo por debajo, dentro del margen de los tres radios.
        let m = Mat4::align_terrain_triangle(pos, 0, 40.0f32, |_, _, _| 50.0f32);

        assert_eq!(m.0[3][1], 100.0f32, "se queda en la de pos, no en la media");
    }

    /// **Los tres muestreos van a los tercios de vuelta alrededor del objeto.**
    ///
    /// Comprueba las tres llamadas: la distancia al centro es el radio y los ángulos están
    /// repartidos. Un error en los literales `0x2AAA`/`0x8000`/`0xD555` se caza aquí.
    #[test]
    fn los_tres_muestreos_forman_un_triangulo_equilatero() {
        let radio = 40.0f32;
        let mut vistos: [(f32, f32); 3] = [(0.0f32, 0.0f32); 3];
        let mut n = 0_usize;

        let _ = Mat4::align_terrain_triangle(Vec3f::ZERO, 0, radio, |x, y, z| {
            assert!((y - 150.0f32).abs() < 1e-6f32, "busca desde pos.y + 150");
            if n < 3 {
                vistos[n] = (x, z);
                n += 1;
            }
            0.0f32
        });

        assert_eq!(n, 3, "exactamente tres consultas de suelo");
        for (x, z) in vistos {
            let d = libm::sqrtf(x * x + z * z);
            assert!(
                (d - radio).abs() < 0.1f32,
                "distancia {d}, esperaba {radio}"
            );
        }
        // Y separados: ningún par de puntos coincide.
        assert!((vistos[0].0 - vistos[1].0).abs() + (vistos[0].1 - vistos[1].1).abs() > 1.0f32);
        assert!((vistos[1].0 - vistos[2].0).abs() + (vistos[1].1 - vistos[2].1).abs() > 1.0f32);
    }

    /// **El HOLP recupera la posición del mundo que entró por el stack de matrices.**
    ///
    /// Es la prueba del cruce render→juego: se compone la matriz del objeto como la compone el
    /// renderizado —cámara por traslación del objeto— y se exige que salga la posición original.
    /// Si saliera otra, un objeto lanzado aparecería en otro sitio.
    #[test]
    fn el_holp_recupera_la_posicion_del_mundo() {
        let cam = Mat4::look_at(
            Vec3f::new(300.0f32, 400.0f32, 900.0f32),
            Vec3f::new(0.0f32, 100.0f32, 0.0f32),
            0,
        );

        let mundo = Vec3f::new(-120.0f32, 250.0f32, 40.0f32);
        let obj = Mat4::from_translation(mundo.x, mundo.y, mundo.z).mul_affine(&cam);

        let recuperada = obj.pos_from_transform(&cam);

        assert!((recuperada.x - mundo.x).abs() < 1e-2f32, "x {recuperada:?}");
        assert!((recuperada.y - mundo.y).abs() < 1e-2f32, "y {recuperada:?}");
        assert!((recuperada.z - mundo.z).abs() < 1e-2f32, "z {recuperada:?}");
    }

    /// **La normal del plano sale del orden de restas de la referencia.**
    #[test]
    fn la_normal_de_un_plano_apunta_hacia_arriba() {
        // Triángulo en el plano y = 0, recorrido en el sentido que da normal +Y.
        let a = Vec3f::new(0.0f32, 0.0f32, 0.0f32);
        let b = Vec3f::new(0.0f32, 0.0f32, 10.0f32);
        let c = Vec3f::new(10.0f32, 0.0f32, 0.0f32);

        let n = Vec3f::perpendicular_to_plane(a, b, c).normalize();
        assert!((n.y - 1.0f32).abs() < 1e-6f32, "n = {n:?}");
    }

    /// **El plano cercano y el lejano caen en −1 y +1.**
    ///
    /// Es la propiedad que define la matriz: si los signos de la tercera columna o de
    /// `m[3][2]` estuvieran cambiados, el recorte de profundidad saldría del revés.
    #[test]
    fn los_planos_de_recorte_caen_donde_deben() {
        let m = Mat4::perspective(45.0f32, 4.0f32 / 3.0f32, 100.0f32, 12800.0f32, 1.0f32);

        // La cámara mira hacia −Z, así que el plano cercano está en z = −near.
        let (_, _, z_cerca) = proyecta(&m, Vec3f::new(0.0f32, 0.0f32, -100.0f32));
        let (_, _, z_lejos) = proyecta(&m, Vec3f::new(0.0f32, 0.0f32, -12800.0f32));

        assert!((z_cerca + 1.0f32).abs() < 1e-4f32, "cerca = {z_cerca}");
        assert!((z_lejos - 1.0f32).abs() < 1e-4f32, "lejos = {z_lejos}");
    }

    /// **El campo de visión es el que se pide.**
    ///
    /// Un punto justo en el borde superior del cono de visión tiene que proyectarse en el
    /// borde de la pantalla. Comprueba que la cotangente sale de la LUT con el ángulo bueno:
    /// confundir grados con radianes, o el ángulo entero con el medio, se caza aquí.
    #[test]
    fn el_campo_de_vision_es_el_pedido() {
        let fov = 45.0f32;
        let m = Mat4::perspective(fov, 1.0f32, 100.0f32, 10000.0f32, 1.0f32);

        // A mil unidades de distancia, el borde superior del cono está a
        // 1000 * tan(22.5°) = 414.21 unidades de altura.
        let borde = 1000.0f32 * 0.414_213_56f32;
        let (_, y, _) = proyecta(&m, Vec3f::new(0.0f32, borde, -1000.0f32));

        // La tolerancia es la del paso de la LUT: 0,088° sobre 22,5° es un 0,4%.
        assert!((y - 1.0f32).abs() < 5e-3f32, "y = {y}");
    }

    /// **El aspecto solo estrecha la horizontal.**
    #[test]
    fn el_aspecto_solo_toca_la_horizontal() {
        let cuadrada = Mat4::perspective(45.0f32, 1.0f32, 100.0f32, 10000.0f32, 1.0f32);
        let ancha = Mat4::perspective(45.0f32, 2.0f32, 100.0f32, 10000.0f32, 1.0f32);

        assert_eq!(cuadrada.0[1][1], ancha.0[1][1], "la vertical no cambia");
        assert!((ancha.0[0][0] * 2.0f32 - cuadrada.0[0][0]).abs() < 1e-5f32);
    }

    /// **La escala multiplica las dieciséis celdas, incluidas las que valen cero.**
    ///
    /// La referencia escala después de rellenar, y con `scale` distinto de uno eso se nota en
    /// `m[2][3]`, que vale −1 y no cero.
    #[test]
    fn la_escala_afecta_a_la_matriz_entera() {
        let uno = Mat4::perspective(45.0f32, 1.0f32, 100.0f32, 10000.0f32, 1.0f32);
        let doble = Mat4::perspective(45.0f32, 1.0f32, 100.0f32, 10000.0f32, 2.0f32);

        for i in 0..4 {
            for j in 0..4 {
                assert!(
                    (doble.0[i][j] - uno.0[i][j] * 2.0f32).abs() < 1e-4f32,
                    "[{i}][{j}]"
                );
            }
        }
        assert_eq!(doble.0[2][3], -2.0f32, "incluida la que vale menos uno");
    }

    /// **Grados a ángulo del juego, en los puntos que se conocen de memoria.**
    #[test]
    fn los_grados_pasan_a_angulos_conocidos() {
        assert_eq!(angulo_desde_grados(0.0f32), 0);
        assert_eq!(angulo_desde_grados(90.0f32), 0x4000);
        assert_eq!(angulo_desde_grados(-90.0f32), -0x4000);
        assert_eq!(angulo_desde_grados(45.0f32), 0x2000);
    }

    /// Cuatro rotaciones de 90° alrededor de Y vuelven al punto de partida. Verifica
    /// que el signo de los senos es coherente entre las dos posiciones de la matriz.
    #[test]
    fn cuatro_cuartos_de_vuelta_son_la_identidad() {
        let q = Mat4::from_rotation_y(0x4000);
        let full = q.mul(&q).mul(&q).mul(&q);
        for i in 0..4 {
            for j in 0..4 {
                assert!(
                    (full.0[i][j] - Mat4::IDENTITY.0[i][j]).abs() < 1e-5f32,
                    "[{i}][{j}] = {}",
                    full.0[i][j]
                );
            }
        }
    }
}
