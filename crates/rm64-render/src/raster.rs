//! Rasterizado de un triángulo dentro de un tile.
//!
//! # Aquí no hay referencia que copiar
//!
//! El N64 rasterizaba en el RDP, un chip de función fija que RM64 no reproduce. No hay código
//! que leer ni trace que comparar: **es el único subsistema del proyecto con libertad de diseño
//! total**. Lo que manda aquí es que sea correcto y que quepa en el presupuesto de ciclos.
//!
//! # Funciones de arista, no bounding box
//!
//! La versión anterior rellenaba la caja envolvente del triángulo con una Z media. Eso no es
//! rasterizar: pinta píxeles que no pertenecen al triángulo, y con una sola Z para toda la
//! superficie cualquier cruce entre dos polígonos se resuelve al revés.
//!
//! Una función de arista `E(a, b, p)` da el doble del área con signo del triángulo `a, b, p`.
//! Un punto está dentro cuando las tres tienen el mismo signo. Y son **lineales en la
//! pantalla**, así que dentro del bucle solo hay sumas: los incrementos por píxel y por fila se
//! calculan una vez por triángulo.
//!
//! # La Z se interpola y es exacta
//!
//! Después de dividir por W, la profundidad de un triángulo plano es una función afín de las
//! coordenadas de pantalla. Interpolarla linealmente no es una aproximación: da el valor
//! exacto. (No pasa lo mismo con las texturas, que sí necesitan corrección de perspectiva —ese
//! trabajo llega con el mapeado, no ahora.)
//!
//! # La regla de arriba-izquierda
//!
//! Dos triángulos que comparten una arista tienen píxeles justo encima de ella. Sin una regla
//! de desempate, esos píxeles se pintan dos veces —costoso— o ninguna —agujeros de un píxel
//! entre polígonos, el artefacto clásico—. La convención estándar: un píxel sobre una arista
//! cuenta solo si esa arista es superior o izquierda.

use crate::binning::ScreenTriangle;
use crate::geometry::{TILE_HEIGHT, TILE_WIDTH};
use crate::tile::TileBuffer;

/// Hasta dónde llega [`rasterize_atlas`]. Es la perilla de la ablación.
///
/// # Para qué
///
/// El barrido de rejillas midió el coste marginal por pareja triángulo-tile y salió **decreciente**
/// —3 872, 2 847, 2 302 ciclos— con la cobertura constante y ninguna fila recortada. O sea que no
/// hay «un coste por triángulo»: hay bloques distintos, unos que dependen del tamaño del triángulo
/// y otros que no, y sumados no forman una recta.
///
/// Separarlos con dos perillas es imposible: al subdividir la rejilla cambian a la vez. Lo que sí
/// los separa es cortar el rasterizado en un punto y medir: **la diferencia entre dos cortes es
/// exactamente el bloque que hay entre ellos**, sin modelo que suponer.
///
/// # Por qué genérico constante y no un parámetro
///
/// Un `u8` normal metería una rama por triángulo y por tile en el camino más caliente del
/// proyecto, que es justamente lo que se está midiendo. Siendo genérico constante, cada variante
/// se monomorfiza por separado y las comparaciones se resuelven al compilar: con
/// [`corte::TODO`] el código que sale es el de siempre, sin una instrucción de más.
///
/// # El reparto, medido en placa el 2026-08-06
///
/// Rejilla de 22 divisiones: 968 triángulos, 1 200 parejas triángulo-tile, 27 840 píxeles
/// cubiertos. Tabla monótona en los siete cortes, que es la comprobación de que la medida vale.
///
/// | bloque | ciclos | % |
/// |---|---|---|
/// | entrada + los 12 `clear` | 652 826 | 9,6 % |
/// | área y giro | 46 668 | 0,7 % |
/// | caja envolvente | 399 335 | 5,9 % |
/// | early-Z | 177 635 | 2,6 % |
/// | aristas y `1/area` | 310 176 | 4,6 % |
/// | `recorta` sin el suelo | 1 444 016 | 21,2 % |
/// | `suelo()` exacto | 539 505 | 7,9 % |
/// | pintar píxeles | 3 226 738 | 47,5 % |
///
/// **No queda ningún punto caliente.** Pintar cuesta 116 ciclos por píxel, en línea con el bench
/// histórico. Lo que sale caro es el trabajo **por línea de barrido**: unos 236 ciclos para tres
/// `recorta`, repartidos entre spans que en esta escena promedian **3,3 píxeles**. O sea que la
/// preparación de cada línea vale el 61 % de lo que vale pintarla entera.
///
/// Y ese es un problema de forma, no de código: con triángulos de diez píxeles cualquier coste
/// por línea compite con el coste por píxel. Abaratarlo pide cambiar la geometría —menos
/// triángulos y más grandes, o sea LOD— o el tamaño de tile, no micro-optimizar estas funciones.
///
/// Antes de volver a sospechar de un bloque concreto: en el camino hasta esta tabla cayeron
/// **cinco hipótesis** que encajaban con los datos y eran falsas —early-Z, la segunda pasada de
/// mezcla, recorrer la caja envolvente, un coste fijo por triángulo, y el bucle que avanzaba al
/// inicio del span—. La última llegó a implementarse y valió un 2,2 %. Medir sale más barato.
pub mod corte {
    /// Solo pasar a coordenadas del tile. Es el suelo: la llamada y poco más.
    pub const ENTRADA: u8 = 0;
    /// Y el área con el desempate de giro.
    pub const AREA: u8 = 1;
    /// Y la caja envolvente acotada al tile.
    pub const CAJA: u8 = 2;
    /// Y el rechazo temprano por Z.
    pub const EARLY_Z: u8 = 3;
    /// Y la preparación de las aristas, incluida la división `1/area`.
    pub const SETUP: u8 = 4;
    /// Y el recorrido de líneas, pero con el suelo BARATO —truncar hacia cero— dentro de `recorta`.
    ///
    /// Separa **el trabajo por línea del trabajo por píxel**, que la primera ablación metía en el
    /// mismo saco. Importa porque ahí dentro hay un bucle que avanza de uno en uno hasta el
    /// principio del span, y su coste no depende de cuántos píxeles se pinten sino de dónde
    /// empiecen.
    pub const LINEAS_SIN_SUELO: u8 = 5;
    /// Lo mismo, pero con el suelo exacto de `recorta`.
    ///
    /// La diferencia con [`LINEAS_SIN_SUELO`] es **el coste de redondear hacia abajo bien**: el
    /// `clamp`, la reconversión a `f32` y el ajuste de menos uno, que existen porque en `no_std` no
    /// hay `f32::floor` y truncar hacia cero no es lo mismo que truncar hacia abajo.
    pub const LINEAS: u8 = 6;
    /// El rasterizado entero. **Es el que se embarca.**
    pub const TODO: u8 = 7;
}

/// Devuelve sin dibujar, pero **obligando a que lo calculado exista**.
///
/// Sin esto la ablación no mediría nada: con el resultado sin usar, LLVM borra el bloque entero
/// por inobservable y las variantes cortas saldrían todas a cero. Es el mismo motivo por el que el
/// bench lee el checksum del tile.
///
/// # Toma UN número, y no una tupla, porque la tupla se medía a sí misma
///
/// La primera versión recibía todo lo calculado en una tupla. `black_box` obliga a materializar su
/// argumento en memoria, así que cada corte pagaba un coste proporcional al tamaño de SU tupla — y
/// el primero, con nueve flotantes más las UV, era el que más pagaba.
///
/// El resultado fue imposible y por eso se cazó: el corte de área midió **673 061 ciclos contra
/// los 878 415** del corte anterior, o sea que hacer más trabajo salía más barato. Con un solo
/// `f32` el coste de instrumentar es el mismo en todos y las diferencias vuelven a ser el código.
#[inline(always)]
fn corta(resumen: f32) -> RasterStats {
    core::hint::black_box(resumen);
    RasterStats::default()
}

/// El doble del área con signo del triángulo `(ax,ay) (bx,by) (px,py)`.
///
/// Positiva si `p` queda a un lado de la recta `a→b` y negativa al otro. Cuál es cuál depende
/// del sentido de giro, y por eso [`rasterize`] normaliza antes de usarla.
#[inline]
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Si una arista `a→b` es superior o izquierda, con Y creciendo hacia abajo.
///
/// Es el desempate para los píxeles que caen justo encima de una arista. Sin él, dos
/// triángulos que comparten un borde dejan agujeros o pintan dos veces.
#[inline]
fn arista_superior_o_izquierda(ay: f32, by: f32, bx: f32, ax: f32) -> bool {
    // Superior: horizontal y con el interior por debajo. Izquierda: baja por la pantalla.
    let dy = by - ay;
    let dx = bx - ax;
    (dy == 0.0 && dx < 0.0) || dy > 0.0
}

/// Convierte una profundidad de pantalla al entero del Z-buffer.
///
/// Se acota en vez de envolver: un vértice detrás del plano cercano llega aquí con una Z
/// disparatada, y envolver lo pondría delante de todo.
#[inline]
fn a_profundidad(z: f32) -> u16 {
    if z <= 0.0 {
        0
    } else if z >= 65535.0 {
        u16::MAX
    } else {
        z as u16
    }
}

/// Lo que costó rasterizar un triángulo, en unidades que no dependen del hardware.
///
/// # Por qué dos números y no uno
///
/// `covered` es el trabajo que el triángulo pidió; `written` el que sirvió para algo. Su
/// cociente es el sobredibujado, y separa dos problemas que en el reloj se ven idénticos: un
/// rasterizador lento y una escena dibujada de atrás hacia delante. El segundo no se arregla
/// optimizando el bucle — se arregla ordenando.
///
/// Y son **iguales en el PC y en la placa**, así que una regresión aquí es una regresión en
/// las dos. Los ciclos no se transfieren entre microarquitecturas (PERFORMANCE_GUIDE §6); estos
/// números sí.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RasterStats {
    /// Píxeles que el triángulo cubre dentro del tile, antes del test de profundidad.
    pub covered: usize,
    /// Píxeles que llegaron a escribirse, tras el test de profundidad.
    pub written: usize,
}

impl RasterStats {
    /// Suma las cuentas de otro rasterizado.
    pub const fn add(&mut self, otro: Self) {
        self.covered += otro.covered;
        self.written += otro.written;
    }
}

/// Si una capa se dibuja mezclando.
///
/// Las tres translúcidas —5, 6 y 7— mezclan. La de test de alfa (4) **no**: su modo de render es
/// `RM_AA_ZB_TEX_EDGE`, que recorta por el alfa de la textura y escribe opaco. Sin texturas, aquí
/// se dibuja opaca, que es lo que se acerca más a un recorte con todo el alfa a uno.
#[inline]
#[must_use]
pub const fn capa_mezcla(layer: u8) -> bool {
    layer >= rm64_assets::Layer::Transparent as u8
}

/// Pinta un triángulo dentro de un tile.
///
/// `tile_x` y `tile_y` son la esquina del tile en coordenadas de pantalla; las del triángulo
/// vienen en coordenadas de pantalla completas y aquí se pasan a coordenadas del tile.
pub fn rasterize(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
) -> RasterStats {
    rasterize_atlas::<{ corte::TODO }>(tile, tri, tile_x, tile_y, None, None)
}

/// Convierte un triángulo 2D recortado en píxeles con su profundidad y muestreo de atlas.
///
/// `uv` llega por separado y no dentro de `tri` porque las coordenadas de textura viven en un
/// array paralelo del renderizador: meterlas en [`ScreenTriangle`] costaba un 9,6 % en la placa
/// sobre una escena sin ninguna textura. Ver la nota de esa estructura.
///
/// `None` cuando el frame no trae ninguna malla texturada, que es el caso de todo lo que el
/// proyecto dibuja hoy: así el array paralelo ni se toca.
pub fn rasterize_atlas<const CORTE: u8>(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
    atlas: Option<&rm64_assets::TextureAtlas>,
    uv: Option<&crate::binning::TriUv>,
) -> RasterStats {
    rasterize_con_texturas::<CORTE>(tile, tri, tile_x, tile_y, atlas, None, uv)
}

/// Tabla de recíprocos `round(32768 / n)` para interpolación afín Q16.16 en tramos de cola `1..16`
/// sin invocar `__divsi3` en el Xtensa LX7.
const RECIP_TRAMO_Q15: [i32; 17] = [
    0, 32768, 16384, 10923, 8192, 6554, 5461, 4681, 4096, 3641, 3277, 2979, 2731, 2521, 2341, 2185,
    2048,
];

/// Parámetros invariantes por triángulo para el kernel entero de tramos POT opacos en IRAM.
#[derive(Clone, Copy)]
struct TramoPotParams {
    inicio: usize,
    tramo: usize,
    shift_w: u32,
    mask_w: i32,
    mask_h: i32,
    tri_color: u16,
    tri_r: u32,
    tri_g: u32,
    tri_b: u32,
    dz_q15: i32,
    du_q16: i32,
    dv_q16: i32,
    blend_shade: bool,
    sin_modular: bool,
}

/// Kernel hoja 100 % entero para tramos texturados POT opacos (`<= 16` píxeles).
///
/// En `xtensa-esp32s3-none-elf` se aloja en `.rwtext` (IRAM interna de 1 ciclo, `ADR-024`) sin
/// constantes en coma flotante ni comprobaciones redundantes de límites por píxel.
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
fn pintar_tramo_pot_opaco(
    tile: &mut TileBuffer,
    texels: &[u16],
    p: TramoPotParams,
    z_q15: &mut i32,
    u_act: &mut i32,
    v_act: &mut i32,
) -> u32 {
    use rm64_assets::TRANSPARENT_TEXEL;

    let tex_len = (1_usize << p.shift_w) * ((p.mask_h as usize) + 1);
    if texels.len() < tex_len || p.inicio + p.tramo > tile.depth.len() {
        return 0;
    }
    let tex_pot = &texels[..tex_len];
    let tex_mask = tex_len - 1;
    let depth_span = &mut tile.depth[p.inicio..p.inicio + p.tramo];
    let color_span = &mut tile.color[p.inicio..p.inicio + p.tramo];

    let mut written = 0_u32;
    let mut new_opaque = 0_u16;
    let mut max_d = tile.max_depth;
    let mut z = *z_q15;
    let mut u = *u_act;
    let mut v = *v_act;

    for (d_slot, c_slot) in depth_span.iter_mut().zip(color_span.iter_mut()) {
        let d = (z.max(0) >> 15) as u16;
        z = z.wrapping_add(p.dz_q15);
        let ux = u;
        let vx = v;
        u = u.wrapping_add(p.du_q16);
        v = v.wrapping_add(p.dv_q16);

        let prev_d = *d_slot;
        if d > prev_d {
            continue;
        }

        let tx_i = ((ux >> 16) & p.mask_w) as usize;
        let ty_i = ((vx >> 16) & p.mask_h) as usize;
        let texel = tex_pot[((ty_i << p.shift_w) | tx_i) & tex_mask];
        let color_pixel = if texel == TRANSPARENT_TEXEL {
            if p.blend_shade {
                p.tri_color
            } else {
                continue;
            }
        } else if p.sin_modular {
            texel
        } else {
            let r2 = u32::from((texel >> 11) & 0x1F);
            let g2 = u32::from((texel >> 5) & 0x3F);
            let b2 = u32::from(texel & 0x1F);
            let r = ((p.tri_r * r2) >> 5) as u16;
            let g = ((p.tri_g * g2) >> 6) as u16;
            let b = ((p.tri_b * b2) >> 5) as u16;
            (r << 11) | (g << 5) | b
        };

        if prev_d == u16::MAX {
            new_opaque = new_opaque.wrapping_add(1);
        }
        *d_slot = d;
        *c_slot = color_pixel;
        if d > max_d {
            max_d = d;
        }
        written += 1;
    }

    tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_opaque);
    tile.max_depth = max_d;
    *z_q15 = z;
    *u_act = u;
    *v_act = v;
    written
}

/// Resuelve una coordenada Q16.16 a índice de téxel aplicando `CLAMP`, `MIRROR` o `WRAP`.
#[inline(always)]
fn direcciona_texel(
    q16: i32,
    dim: i32,
    mask: i32,
    mask2: i32,
    es_pot2: bool,
    clamp: bool,
    mirror: bool,
) -> usize {
    let t = q16 >> 16;
    if clamp {
        t.clamp(0, dim - 1) as usize
    } else if es_pot2 {
        if mirror {
            let m = t & mask2;
            (if m >= dim { mask2 - m } else { m }) as usize
        } else {
            (t & mask) as usize
        }
    } else {
        t.rem_euclid(dim) as usize
    }
}

/// Rasteriza un triángulo soportando descriptores [`rm64_assets::TextureDef`] reales de N64
/// (perspectiva exacta por tramos afines de 16 píxeles, recortes alfa, `DECAL` y `BLEND_SHADE`).
#[allow(clippy::too_many_arguments)]
pub fn rasterize_con_texturas<const CORTE: u8>(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
    atlas: Option<&rm64_assets::TextureAtlas>,
    tex_defs: Option<&[rm64_assets::TextureDef]>,
    uv: Option<&crate::binning::TriUv>,
) -> RasterStats {
    // Si este triángulo se mezcla en vez de escribir. Ver `TileBuffer::blend_pixel_contado`.
    let mezcla = rm64_assets::Layer::COUNT > 0 && capa_mezcla(tri.layer);

    // A coordenadas del tile. Restar aquí una vez evita hacerlo por píxel y, sobre todo, deja
    // los índices del búfer como enteros pequeños.
    let ox = tile_x as f32;
    let oy = tile_y as f32;

    let (x0, y0, z0) = (tri.v0[0] - ox, tri.v0[1] - oy, tri.v0[2]);
    let (mut x1, mut y1, mut z1) = (tri.v1[0] - ox, tri.v1[1] - oy, tri.v1[2]);
    let (mut x2, mut y2, mut z2) = (tri.v2[0] - ox, tri.v2[1] - oy, tri.v2[2]);

    // Solo se copian si de verdad hay textura. Un frame sin ninguna ni las mira.
    // Desempaquetamos `tex_id` ANTES de `if area < 0.0` para que `swap(1, 2)` reordene solo las
    // coordenadas de los vértices 1 y 2 sin mezclar los bits del identificador de textura.
    let raw_uvs = uv.copied().unwrap_or(crate::binning::SIN_UV);
    let (mut uv_f32, tex_id_opt) = if tex_defs.is_some() && uv.is_some() {
        crate::binning::unpack_tri_uv(&raw_uvs)
    } else {
        (
            [
                [f32::from(raw_uvs[0][0]), f32::from(raw_uvs[0][1])],
                [f32::from(raw_uvs[1][0]), f32::from(raw_uvs[1][1])],
                [f32::from(raw_uvs[2][0]), f32::from(raw_uvs[2][1])],
            ],
            None,
        )
    };

    if CORTE == corte::ENTRADA {
        return corta(
            x0 + y0
                + z0
                + x1
                + y1
                + z1
                + x2
                + y2
                + z2
                + f32::from(mezcla)
                + f32::from(raw_uvs[0][0]),
        );
    }

    let mut area = edge(x0, y0, x1, y1, x2, y2);

    // **Un triángulo degenerado se descarta, no se divide entre cero.** Pasa de verdad: tres
    // vértices colineales salen de una malla mal hecha o de un polígono visto exactamente de
    // canto.
    if area == 0.0 {
        return RasterStats::default();
    }

    // **Se rasterizan los dos sentidos de giro.**
    if area < 0.0 {
        core::mem::swap(&mut x1, &mut x2);
        core::mem::swap(&mut y1, &mut y2);
        core::mem::swap(&mut z1, &mut z2);
        uv_f32.swap(1, 2);
        area = -area;
    }

    if CORTE == corte::AREA {
        return corta(area + x1 + y1 + z1 + x2 + y2 + z2 + f32::from(raw_uvs[0][0]));
    }

    // Caja envolvente, acotada al tile. `max(0)` antes del cast: un `f32` negativo convertido a
    // `usize` satura a cero en Rust, pero escribirlo aquí deja claro que es intencional.
    let min_x = x0.min(x1).min(x2).max(0.0) as usize;
    let min_y = y0.min(y1).min(y2).max(0.0) as usize;
    let max_x = (x0.max(x1).max(x2).max(0.0) as usize + 1).min(TILE_WIDTH);
    let max_y = (y0.max(y1).max(y2).max(0.0) as usize + 1).min(TILE_HEIGHT);

    if min_x >= max_x || min_y >= max_y {
        return RasterStats::default();
    }

    if CORTE == corte::CAJA {
        return corta((min_x + min_y + max_x + max_y) as f32);
    }

    // **Rechazo temprano por Z (Early-Z por Tile)**:
    // Si el tile ya está 100% cubierto por geometría opaca y el punto más cercano de este
    // triángulo es más lejano que el píxel más lejano del tile, la superficie está 100% ocluida.
    let min_z_f = z0.min(z1).min(z2);
    let min_z_u16 = a_profundidad(min_z_f);
    if tile.should_cull_early_z(min_z_u16) {
        // **El contador vive en el tile y no en el valor de vuelta.**
        //
        // Estuvo en `RasterStats` un rato, y en ese mismo build el bench subió un 4,6 % — no está
        // demostrado que fuera esto, pero el `RasterStats` que sale de aquí se construye y se
        // devuelve por cada triángulo y por cada tile, así que engordarlo es tocar el camino
        // caliente para obtener un dato de diagnóstico. El tile ya está prestado como `&mut` y ya
        // está en caché: sumarle un contador no cuesta nada que no se estuviera pagando.
        tile.culled_early_z += 1;
        return RasterStats::default();
    }

    if CORTE == corte::EARLY_Z {
        return corta(min_z_f + f32::from(min_z_u16));
    }

    // Incrementos de las tres funciones de arista. Son constantes: es lo que convierte el
    // bucle interior en tres sumas.
    let (a12, b12) = (y1 - y2, x2 - x1);
    let (a20, b20) = (y2 - y0, x0 - x2);
    let (a01, b01) = (y0 - y1, x1 - x0);

    // Desempate de arista compartida: cero si la arista cuenta, un pelo negativo si no.
    let s12 = arista_superior_o_izquierda(y1, y2, x2, x1);
    let s20 = arista_superior_o_izquierda(y2, y0, x0, x2);
    let s01 = arista_superior_o_izquierda(y0, y1, x1, x0);

    // Las tres aristas evaluadas en el centro del primer píxel de la caja.
    let px = min_x as f32 + 0.5;
    let py = min_y as f32 + 0.5;
    let mut w12_fila = edge(x1, y1, x2, y2, px, py);
    let mut w20_fila = edge(x2, y2, x0, y0, px, py);
    let mut w01_fila = edge(x0, y0, x1, y1, px, py);

    // La Z sale de las coordenadas baricéntricas, que son las aristas divididas por el área.
    // Dividir una vez aquí deja tres multiplicaciones por píxel en vez de tres divisiones.
    let inv_area = 1.0 / area;
    let (za, zb, zc) = (z0 * inv_area, z1 * inv_area, z2 * inv_area);

    if CORTE == corte::SETUP {
        return corta(
            a12 + b12
                + a20
                + b20
                + a01
                + b01
                + f32::from(s12)
                + f32::from(s20)
                + f32::from(s01)
                + w12_fila
                + w20_fila
                + w01_fila
                + za
                + zb
                + zc,
        );
    }

    // **Contadores en variables locales, no en la estructura.**
    //
    // Con `cuentas.covered += 1` dentro del bucle, el desensamblado de la placa mostraba un
    // `l32i` / `addi.n` / `s32i` contra la pila **en cada píxel**: la estructura vive en memoria
    // y el compilador no la promociona a registro porque se devuelve al final. Dos `u32` sueltos
    // sí caben en registros; se empaquetan al salir.
    let mut covered = 0_u32;
    let mut written = 0_u32;

    // Recíprocos de los incrementos, una vez por triángulo. Resolver el span necesita dividir
    // por ellos y en el Xtensa la división flotante es una llamada a `__divsf3`: tres por
    // triángulo se pagan, tres por línea no.
    let inv12 = si_no_cero(a12);
    let inv20 = si_no_cero(a20);
    let inv01 = si_no_cero(a01);

    // Descriptor `TextureDef` resuelto una vez por triángulo cuando el blob trae atlas real.
    let tex_n64 = match (atlas, tex_defs, tex_id_opt) {
        (Some(a), Some(defs), Some(id)) => defs
            .get(id as usize)
            .and_then(|d| a.texels(d).map(|px| (*d, px))),
        _ => None,
    };

    // `uv.is_some()` primero: cuando el frame no trae texturas esto se resuelve sin coste.
    let tiene_uv = uv.is_some()
        && raw_uvs != crate::binning::SIN_UV
        && (tex_defs.is_none() || tex_n64.is_some());
    let (uz0, uz1, uz2, vz0, vz1, vz2, iz0, iz1, iz2, d_uz, d_vz, d_iz) = if tiene_uv {
        // Con `tex_defs` activos (`draw_mesh_recortada`), `z` va escalada a `0..32704` y
        // `n / c_w = 1 - ((f - n) / f) * z_norm` (`n = 100, f = 12800 -> 127/128 = 0.9921875`) es
        // algebraicamente exacto sin una sola división en el setup del triángulo.
        let (inv_z0, inv_z1, inv_z2) = if tex_n64.is_some() {
            const INV_Z_MAX: f32 = 1.0 / 32_704.0;
            // `n = 100.0, f = 20000.0` -> `(f - n) / f = 0.995`.
            let peso = |z: f32| (1.0 - 0.995 * (z * INV_Z_MAX).clamp(0.0, 1.0)).max(1e-4);
            (peso(z0), peso(z1), peso(z2))
        } else {
            (
                if z0 != 0.0 { 1.0 / z0 } else { 1.0 },
                if z1 != 0.0 { 1.0 / z1 } else { 1.0 },
                if z2 != 0.0 { 1.0 / z2 } else { 1.0 },
            )
        };

        let u0 = uv_f32[0][0] * inv_z0 * inv_area;
        let u1 = uv_f32[1][0] * inv_z1 * inv_area;
        let u2 = uv_f32[2][0] * inv_z2 * inv_area;

        let v0 = uv_f32[0][1] * inv_z0 * inv_area;
        let v1 = uv_f32[1][1] * inv_z1 * inv_area;
        let v2 = uv_f32[2][1] * inv_z2 * inv_area;

        let i0 = inv_z0 * inv_area;
        let i1 = inv_z1 * inv_area;
        let i2 = inv_z2 * inv_area;

        let du = a12 * u0 + a20 * u1 + a01 * u2;
        let dv = a12 * v0 + a20 * v1 + a01 * v2;
        let di = a12 * i0 + a20 * i1 + a01 * i2;

        (u0, u1, u2, v0, v1, v2, i0, i1, i2, du, dv, di)
    } else {
        (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
    };

    let ancho = max_x - min_x;
    let dz_q15 = ((a12 * za + a20 * zb + a01 * zc) * 32_768.0).clamp(-1.0e9, 1.0e9) as i32;
    let tex_n64_prep = tex_n64.map(|(def, texels)| {
        use rm64_assets::tex_flags;
        let w = i32::from(def.width);
        let h = i32::from(def.height);
        let pot_w = (w & (w - 1)) == 0;
        let pot_h = (h & (h - 1)) == 0;
        let clamp_s = (def.flags & tex_flags::CLAMP_S) != 0;
        let clamp_t = (def.flags & tex_flags::CLAMP_T) != 0;
        let mirror_s = (def.flags & tex_flags::MIRROR_S) != 0;
        let mirror_t = (def.flags & tex_flags::MIRROR_T) != 0;
        let decal = (def.flags & tex_flags::DECAL) != 0;
        let blend_shade = (def.flags & tex_flags::BLEND_SHADE) != 0;
        let sin_modular = decal || blend_shade;
        let rapido_wrap_opaco =
            !mezcla && pot_w && pot_h && !clamp_s && !clamp_t && !mirror_s && !mirror_t;
        (
            texels,
            w,
            h,
            def.width as usize,
            pot_w,
            pot_h,
            w - 1,
            (w * 2) - 1,
            h - 1,
            (h * 2) - 1,
            clamp_s,
            clamp_t,
            mirror_s,
            mirror_t,
            blend_shade,
            sin_modular,
            rapido_wrap_opaco,
        )
    });

    // Solo lo toca el corte de líneas; en el resto es código muerto que el monomorfizado borra.
    let mut resumen = 0.0_f32;

    for y in min_y..max_y {
        // **El span se resuelve, no se busca píxel a píxel.**
        let (mut lo, mut hi) = (0usize, ancho);

        let con_suelo = CORTE != corte::LINEAS_SIN_SUELO;
        recorta(
            &mut lo, &mut hi, w12_fila, a12, inv12, s12, ancho, con_suelo,
        );
        recorta(
            &mut lo, &mut hi, w20_fila, a20, inv20, s20, ancho, con_suelo,
        );
        recorta(
            &mut lo, &mut hi, w01_fila, a01, inv01, s01, ancho, con_suelo,
        );

        if lo < hi {
            // **Al primer píxel del span se llega SUMANDO, no multiplicando.**
            // **Al inicio del span se llega multiplicando, no sumando `lo` veces.**
            //
            // Aquí había un bucle `for _ in 0..lo` con tres sumas flotantes por vuelta. `lo` es un
            // desplazamiento dentro de un tile de ochenta píxeles de ancho, así que un triángulo
            // pequeño colocado a la derecha daba setenta vueltas para luego pintar tres píxeles:
            // el coste no dependía de lo que se dibuja sino de **dónde**.
            //
            // Medido con la ablación (`bench_ablacion`): el bloque de recorte y avance se llevaba
            // **2 064 743 ciclos de 6 952 050, el 29,7 %** del rasterizado, contra el 47,5 % de
            // pintar de verdad. Con 8 400 líneas de barrido salían unos 246 ciclos por línea, y
            // los tres `recorta` que van al lado son tres comparaciones.
            //
            // El redondeo cambia: `a12 * lo` no da bit a bit lo mismo que sumar `a12` diez veces.
            // Se comprobó que la imagen no se mueve —mismos píxeles cubiertos, escritos y mismo
            // checksum— antes de dejarlo. Y este subsistema no tiene referencia que replicar: el
            // RDP no se reproduce, así que lo que manda es que sea correcto y quepa.
            let paso = lo as f32;
            let mut w12 = w12_fila + a12 * paso;
            let mut w20 = w20_fila + a20 * paso;
            let mut w01 = w01_fila + a01 * paso;

            let row_offset = y * TILE_WIDTH;
            covered += (hi - lo) as u32;

            // El corte que separa **lo que cuesta por línea** de lo que cuesta por píxel. Hasta
            // aquí van los tres `recorta` y el avance hasta el inicio del span; lo que queda es
            // pintar. Ver `corte::LINEAS`.
            if CORTE == corte::LINEAS || CORTE == corte::LINEAS_SIN_SUELO {
                resumen += w12 + w20 + w01;
                w12_fila += b12;
                w20_fila += b20;
                w01_fila += b01;
                continue;
            }

            // **Dos bucles y no un `if` dentro de uno.**
            //
            // `tiene_uv` no cambia dentro del span: es del triángulo. Preguntarlo por píxel puso
            // una segunda rama en el bucle más caliente del proyecto —ya había una, la de
            // `mezcla`— y la placa lo cobró: **111,51 → 122,22 ciclos por píxel**.
            //
            // Sacar las UV de `ScreenTriangle` recuperó un 1 %; el otro 8,5 % era esto. Es la
            // misma lección que ya costó dos intentos con los spans, en la otra dirección: lo que
            // se gana no es abaratar el test del bucle interior, es **quitarlo**.
            //
            // El precio es un bucle duplicado. Sale a cuenta: uno de los dos no se ejecuta nunca
            // mientras no haya texturas, y cuando las haya el otro no pagará por ellas.
            if let Some((
                texels,
                w,
                h,
                w_usize,
                pot_w,
                pot_h,
                mask_w,
                mask_2w,
                mask_h,
                mask_2h,
                clamp_s,
                clamp_t,
                mirror_s,
                mirror_t,
                blend_shade,
                sin_modular,
                rapido_wrap_opaco,
            )) = tex_n64_prep
            {
                use rm64_assets::TRANSPARENT_TEXEL;

                let mut uz = w12 * uz0 + w20 * uz1 + w01 * uz2;
                let mut vz = w12 * vz0 + w20 * vz1 + w01 * vz2;
                let mut iz = w12 * iz0 + w20 * iz1 + w01 * iz2;
                let z0_span = (w12 * za + w20 * zb + w01 * zc).clamp(0.0, 65_535.0);
                let mut z_q15 = (z0_span * 32_768.0) as i32;

                let inv0 = 1.0 / iz.max(1e-6);
                let mut u_q16 = (uz * inv0 * 65_536.0).clamp(-1.0e9, 1.0e9) as i32;
                let mut v_q16 = (vz * inv0 * 65_536.0).clamp(-1.0e9, 1.0e9) as i32;

                let tri_r = u32::from((tri.color >> 11) & 0x1F);
                let tri_g = u32::from((tri.color >> 5) & 0x3F);
                let tri_b = u32::from(tri.color & 0x1F);
                let shift_w = (w.max(1) as u32).trailing_zeros();

                let mut px = min_x + lo;
                let px_fin = min_x + hi;
                while px < px_fin {
                    let tramo = (px_fin - px).min(16);
                    let f_tramo = tramo as f32;
                    let uz_sig = uz + d_uz * f_tramo;
                    let vz_sig = vz + d_vz * f_tramo;
                    let iz_sig = iz + d_iz * f_tramo;
                    let inv1 = 1.0 / iz_sig.max(1e-6);
                    let u_fin = (uz_sig * inv1 * 65_536.0).clamp(-1.0e9, 1.0e9) as i32;
                    let v_fin = (vz_sig * inv1 * 65_536.0).clamp(-1.0e9, 1.0e9) as i32;

                    let (du_q16, dv_q16) = if tramo == 16 {
                        ((u_fin - u_q16) >> 4, (v_fin - v_q16) >> 4)
                    } else {
                        let r = i64::from(RECIP_TRAMO_Q15[tramo]);
                        (
                            ((i64::from(u_fin - u_q16) * r) >> 15) as i32,
                            ((i64::from(v_fin - v_q16) * r) >> 15) as i32,
                        )
                    };

                    let mut u_act = u_q16;
                    let mut v_act = v_q16;
                    if rapido_wrap_opaco {
                        written += pintar_tramo_pot_opaco(
                            tile,
                            texels,
                            TramoPotParams {
                                inicio: row_offset + px,
                                tramo,
                                shift_w,
                                mask_w,
                                mask_h,
                                tri_color: tri.color,
                                tri_r,
                                tri_g,
                                tri_b,
                                dz_q15,
                                du_q16,
                                dv_q16,
                                blend_shade,
                                sin_modular,
                            },
                            &mut z_q15,
                            &mut u_act,
                            &mut v_act,
                        );
                    } else {
                        for x in px..(px + tramo) {
                            let pixel_idx = row_offset + x;
                            let d = (z_q15.clamp(0, 0x7FFF_FFFF) >> 15) as u16;
                            z_q15 = z_q15.wrapping_add(dz_q15);
                            let ux = u_act;
                            let vx = v_act;
                            u_act = u_act.wrapping_add(du_q16);
                            v_act = v_act.wrapping_add(dv_q16);

                            if d > tile.depth[pixel_idx] {
                                continue;
                            }

                            let tx_i =
                                direcciona_texel(ux, w, mask_w, mask_2w, pot_w, clamp_s, mirror_s);
                            let ty_i =
                                direcciona_texel(vx, h, mask_h, mask_2h, pot_h, clamp_t, mirror_t);
                            let texel = texels[ty_i * w_usize + tx_i];
                            let color_pixel = if texel == TRANSPARENT_TEXEL {
                                if blend_shade {
                                    tri.color
                                } else {
                                    continue;
                                }
                            } else if sin_modular {
                                texel
                            } else {
                                modulate_color(tri.color, texel)
                            };

                            let escrito = if mezcla {
                                tile.blend_pixel_idx_contado(pixel_idx, d, color_pixel, tri.alpha)
                            } else {
                                tile.draw_pixel_idx_contado(pixel_idx, d, color_pixel)
                            };
                            written += u32::from(escrito);
                        }
                    }

                    uz = uz_sig;
                    vz = vz_sig;
                    iz = iz_sig;
                    u_q16 = u_fin;
                    v_q16 = v_fin;
                    px += tramo;
                }
            } else if tiene_uv {
                let mut uz = w12 * uz0 + w20 * uz1 + w01 * uz2;
                let mut vz = w12 * vz0 + w20 * vz1 + w01 * vz2;
                let mut iz = w12 * iz0 + w20 * iz1 + w01 * iz2;

                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let z = w12 * za + w20 * zb + w01 * zc;
                    let d = a_profundidad(z);

                    let z_recip = if iz != 0.0 { 1.0 / iz } else { 1.0 };
                    let texel = match atlas {
                        Some(a) => a.sample_rgb565(0, 32, 32, uz * z_recip, vz * z_recip),
                        None => sample_checkerboard(uz * z_recip, vz * z_recip),
                    };
                    uz += d_uz;
                    vz += d_vz;
                    iz += d_iz;
                    let color_pixel = modulate_color(tri.color, texel);

                    let escrito = if mezcla {
                        tile.blend_pixel_idx_contado(pixel_idx, d, color_pixel, tri.alpha)
                    } else {
                        tile.draw_pixel_idx_contado(pixel_idx, d, color_pixel)
                    };
                    written += u32::from(escrito);

                    w12 += a12;
                    w20 += a20;
                    w01 += a01;
                }
            } else if mezcla {
                // La otra rama invariante. `mezcla` es de la **capa** del triángulo: no cambia
                // dentro del span ni dentro del triángulo. Estaba dentro del bucle desde el
                // principio —incluso en la medición de 111,51— y sale por el mismo motivo que
                // salió `tiene_uv`.
                //
                // No es que el salto se prediga mal: se predice perfectamente, porque en una
                // escena opaca siempre va por el mismo lado. Lo que cuesta es tener las dos
                // funciones dentro del cuerpo del bucle: `blend_pixel_idx_contado` lee el píxel
                // de destino y mezcla, así que su presencia infla el cuerpo y aprieta los
                // registros aunque no se ejecute nunca.
                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let z = w12 * za + w20 * zb + w01 * zc;
                    let d = a_profundidad(z);

                    written +=
                        u32::from(tile.blend_pixel_idx_contado(pixel_idx, d, tri.color, tri.alpha));

                    w12 += a12;
                    w20 += a20;
                    w01 += a01;
                }
            } else {
                // **El bucle que corre de verdad.** Sin textura y sin mezcla: es por donde pasa
                // todo lo que el proyecto dibuja hoy, y por donde pasará la mayor parte del
                // juego cuando esté entero. Aquí no queda ninguna rama que no dependa del píxel.
                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let z = w12 * za + w20 * zb + w01 * zc;
                    let d = a_profundidad(z);

                    written += u32::from(tile.draw_pixel_idx_contado(pixel_idx, d, tri.color));

                    w12 += a12;
                    w20 += a20;
                    w01 += a01;
                }
            }
        }

        w12_fila += b12;
        w20_fila += b20;
        w01_fila += b01;
    }

    if CORTE == corte::LINEAS || CORTE == corte::LINEAS_SIN_SUELO {
        return corta(resumen);
    }

    RasterStats {
        covered: covered as usize,
        written: written as usize,
    }
}

/// El recíproco de un incremento de arista, o cero si el incremento lo es.
///
/// Cero significa «arista horizontal»: no acota el span por ningún lado y [`recorta`] la trata
/// aparte. Se devuelve cero en vez de infinito para que ninguna cuenta posterior lo propague.
#[inline]
fn si_no_cero(a: f32) -> f32 {
    if a == 0.0 {
        0.0
    } else {
        1.0 / a
    }
}

/// El entero más grande que no supera a `t`.
///
/// # Se acota antes de convertir, y no es defensivo: pasa
///
/// `t` sale de dividir por el incremento de una arista, y una arista casi horizontal da un
/// incremento diminuto y un cociente enorme. El cast de `f32` a `i32` **satura** en Rust, así que
/// `t` gigante llega como `i32::MIN` o `i32::MAX` — y el `-1` de la corrección desbordaba.
///
/// En `debug` eso es un pánico y en `release` una vuelta silenciosa, que es peor: da un span
/// disparatado sin avisar. La primera ejecución de la puerta ancha lo encontró.
///
/// Acotar al ancho de un tile no pierde nada: el span vive en `[0, 80)` y cualquier valor fuera
/// de ahí ya está saturado para lo que decide.
///
/// El cast trunca hacia cero, que para negativos no es redondear hacia abajo; se corrige a mano
/// en vez de tirar de `libm`, que este crate no necesita para nada más.
#[inline]
fn suelo(t: f32) -> i32 {
    // Margen de sobra sobre el ancho del tile, y lejos de los extremos de `i32`.
    const TOPE: f32 = 1_000_000.0;

    let acotado = t.clamp(-TOPE, TOPE);

    let n = acotado as i32;
    if (n as f32) > acotado {
        n - 1
    } else {
        n
    }
}

/// Recorta `[lo, hi)` con la condición de una arista.
///
/// # Por qué esto sustituye al test por píxel
///
/// `w(k) = w0 + k·a` es lineal, así que «el píxel `k` está dentro por esta arista» no es una
/// pregunta por píxel: es un intervalo. Si `a > 0` la arista sólo puede empujar el borde
/// izquierdo; si `a < 0`, sólo el derecho; y si `a == 0` la línea entera entra o no entra.
///
/// Resolver los tres intervalos cuesta unas pocas operaciones **por línea**, y a cambio el bucle
/// de píxel se queda sin ninguna comparación de dentro/fuera y sin visitar un solo píxel de los
/// que la caja envolvente cubre y el triángulo no.
///
/// El desempate de arriba-izquierda entra aquí como la diferencia entre `>=` y `>`, que es un
/// `+1` en el índice y no un salto en el bucle.
#[inline]
#[allow(clippy::too_many_arguments)]
fn recorta(
    lo: &mut usize,
    hi: &mut usize,
    w0: f32,
    a: f32,
    inv_a: f32,
    s: bool,
    ancho: usize,
    con_suelo: bool,
) {
    if a == 0.0 {
        // Arista paralela a la línea: no acota nada, pero puede vaciarla entera.
        if !dentro(w0, s) {
            *lo = *hi;
        }
        return;
    }

    // `k` donde la arista cambia de signo. Con `a` negativo la desigualdad se da la vuelta al
    // dividir, y por eso los dos casos no son simétricos.
    let t = -w0 * inv_a;
    // `con_suelo` llega SIEMPRE como constante desde el corte, así que esta rama no existe en el
    // binario: se pliega al monomorfizar. Es la perilla que aísla lo que cuesta redondear bien.
    let piso = if con_suelo { suelo(t) } else { t as i32 };
    let exacto = (piso as f32) == t;

    if a > 0.0 {
        // Creciente: la condición se cumple a partir de cierto k.
        let k = if s && exacto { piso } else { piso + 1 };
        if k > 0 {
            *lo = (*lo).max(k.min(ancho as i32) as usize);
        }
    } else {
        // Decreciente: la condición se cumple hasta cierto k.
        let ultimo = if s || !exacto { piso } else { piso - 1 };
        if ultimo < ancho as i32 {
            *hi = (*hi).min((ultimo + 1).max(0) as usize);
        }
    }
}

/// Si el píxel cae del lado bueno de una arista, aplicando el desempate.
///
/// # `|` y `&`, no `||` y `&&`, y no es cosmético
///
/// La versión con cortocircuito **era el cuello de botella del proyecto entero**. Medido en el
/// desensamblado de la placa, cada arista y cada píxel producían esto:
///
/// ```text
/// oeq.s  b0, f4, f0     ; w == 0.0
/// bf     b0, →
/// movi.n a6, 0
/// ule.s  b0, f4, f0     ; w > 0.0
/// bt     b0, →
/// j      →
/// movi.n a6, 1
/// ule.s  b0, f4, f0     ; la MISMA comparación, otra vez
/// bf     b0, →
/// or     a13, a11, a6
/// movi.n a6, 1
/// and    a13, a13, a6
/// bnez   a13, →
/// ```
///
/// Trece instrucciones, cinco saltos y tres comparaciones flotantes. Por las tres aristas:
/// **~39 instrucciones y ~15 saltos condicionales por píxel**, sólo para decidir si el píxel
/// está dentro.
///
/// # Se probó a quitar el cortocircuito y salió PEOR — medido
///
/// La conclusión aparente de ese desensamblado era que el cortocircuito es el problema: obliga a
/// materializar cada mitad como un `bool` en un registro, con su `movi`, su salto y su `or`.
/// Escrito con `|` y `&` —misma función booleana, bit a bit el mismo resultado— la placa dio
/// **169,41 ciclos/píxel frente a 149,20**: un 13 % peor en la mediana y un 23 % en el p99.
///
/// El error de razonamiento fue **contar instrucciones en vez de caminos**. `w > 0.0` es cierto
/// para casi todos los píxeles del interior, así que el cortocircuito **nunca llega a evaluar**
/// la comparación con cero. Quitarlo no elimina trabajo: añade una comparación flotante por
/// arista y por píxel que antes se saltaba. Y el salto que ahorra es de los baratos, porque
/// dentro de un span el resultado se repite y el predictor acierta.
///
/// La lección, que costó tres intentos y tres regresiones: en este bucle **el coste lo decide
/// qué caminos se toman, no cuántas instrucciones hay escritas**. Ver `benches/history.csv`.
#[inline]
fn dentro(w: f32, superior_o_izquierda: bool) -> bool {
    w > 0.0 || (w == 0.0 && superior_o_izquierda)
}

/// Muestrea un patrón de textura ajedrezado RGB565 sintético en coordenadas UV.
#[must_use]
#[inline]
pub fn sample_checkerboard(u: f32, v: f32) -> u16 {
    let ui = ((u.max(0.0) as usize) / 16) & 1;
    let vi = ((v.max(0.0) as usize) / 16) & 1;
    if (ui ^ vi) == 0 {
        0xF800 // Rojo RGB565
    } else {
        0x07E0 // Verde RGB565
    }
}

/// Multiplica dos colores RGB565 píxel a píxel (modulación de iluminación y textura).
#[must_use]
#[inline]
pub fn modulate_color(c1: u16, c2: u16) -> u16 {
    let r1 = (c1 >> 11) & 0x1F;
    let g1 = (c1 >> 5) & 0x3F;
    let b1 = c1 & 0x1F;

    let r2 = (c2 >> 11) & 0x1F;
    let g2 = (c2 >> 5) & 0x3F;
    let b2 = c2 & 0x1F;

    let r = ((r1 as u32 * r2 as u32) >> 5) as u16;
    let g = ((g1 as u32 * g2 as u32) >> 6) as u16;
    let b = ((b1 as u32 * b2 as u32) >> 5) as u16;

    (r << 11) | (g << 5) | b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cuenta los píxeles pintados de un color dado en el tile.
    fn cuenta(tile: &TileBuffer, color: u16) -> usize {
        tile.color.iter().filter(|&&c| c == color).count()
    }

    fn tri(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3], color: u16) -> ScreenTriangle {
        ScreenTriangle::nuevo(v0, v1, v2, color, 255, rm64_assets::Layer::Opaque as u8)
    }

    #[test]
    fn test_sample_checkerboard_patron() {
        assert_eq!(sample_checkerboard(0.0, 0.0), 0xF800);
        assert_eq!(sample_checkerboard(20.0, 0.0), 0x07E0);
        assert_eq!(sample_checkerboard(20.0, 20.0), 0xF800);
    }

    #[test]
    fn test_rasterize_con_texture_atlas() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        let tri = ScreenTriangle::nuevo(
            [0.0, 0.0, 100.0],
            [32.0, 0.0, 100.0],
            [0.0, 32.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );
        // Las UV van aparte desde que salieron de `ScreenTriangle`. Ver su nota.
        let uv: crate::binning::TriUv = [[0, 0], [32, 0], [0, 32]];

        let tex_bytes = [0x1F, 0x00];
        let atlas = rm64_assets::TextureAtlas::new(&tex_bytes);

        let stats =
            rasterize_atlas::<{ corte::TODO }>(&mut tile, &tri, 0, 0, Some(&atlas), Some(&uv));
        assert!(stats.written > 0);
    }

    /// **Sin UV, el camino de textura no se ejecuta aunque haya atlas.**
    ///
    /// Es la propiedad que hace que sacarlas del triángulo sirva de algo: si el rasterizador
    /// mirase el array paralelo de todas formas, se habría movido el coste en vez de quitarlo.
    #[test]
    fn sin_uv_no_se_muestrea_la_textura() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        let t = ScreenTriangle::nuevo(
            [0.0, 0.0, 100.0],
            [32.0, 0.0, 100.0],
            [0.0, 32.0, 100.0],
            0xF800,
            255,
            rm64_assets::Layer::Opaque as u8,
        );

        let tex_bytes = [0x1F, 0x00];
        let atlas = rm64_assets::TextureAtlas::new(&tex_bytes);

        // Con atlas pero sin UV: tiene que salir el color plano del triángulo y no el de la
        // textura.
        let stats = rasterize_atlas::<{ corte::TODO }>(&mut tile, &t, 0, 0, Some(&atlas), None);
        assert!(stats.written > 0);
        assert!(
            tile.color.contains(&0xF800),
            "sin UV se pinta el color del triángulo, no el de la textura"
        );
    }

    /// **Un triángulo rectángulo pinta la mitad de su caja, no la caja entera.**
    ///
    /// Es la diferencia entre rasterizar y rellenar una caja envolvente, que es lo que hacía la
    /// versión anterior.
    #[test]
    fn un_triangulo_pinta_la_mitad_de_su_caja() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Cateto de 20 px: la caja tiene 400 píxeles y el triángulo, unos 200.
        let t = tri(
            [0.0, 0.0, 100.0],
            [20.0, 0.0, 100.0],
            [0.0, 20.0, 100.0],
            0xF800,
        );
        let pintados = rasterize(&mut tile, &t, 0, 0).written;

        assert_eq!(pintados, cuenta(&tile, 0xF800));
        assert!(
            (180..=220).contains(&pintados),
            "esperaba ~200, pinté {pintados}"
        );
    }

    /// **Los dos sentidos de giro se rasterizan igual.**
    ///
    /// Descartar uno sería el descarte de caras traseras, y esa decisión todavía no se puede
    /// tomar: depende de la convención de las mallas.
    #[test]
    fn los_dos_sentidos_de_giro_pintan_lo_mismo() {
        let a = tri(
            [2.0, 2.0, 100.0],
            [30.0, 2.0, 100.0],
            [2.0, 30.0, 100.0],
            0x07E0,
        );
        let b = tri(
            [2.0, 2.0, 100.0],
            [2.0, 30.0, 100.0],
            [30.0, 2.0, 100.0],
            0x07E0,
        );

        let mut t1 = TileBuffer::new();
        t1.clear(0x0000);
        let n1 = rasterize(&mut t1, &a, 0, 0).written;

        let mut t2 = TileBuffer::new();
        t2.clear(0x0000);
        let n2 = rasterize(&mut t2, &b, 0, 0).written;

        assert_eq!(n1, n2, "el mismo triángulo del revés");
        assert_eq!(t1.color, t2.color, "y exactamente los mismos píxeles");
    }

    /// **Un triángulo degenerado no divide entre cero ni pinta nada.**
    #[test]
    fn un_triangulo_degenerado_no_pinta() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Tres vértices en la misma recta.
        let t = tri(
            [0.0, 0.0, 10.0],
            [10.0, 10.0, 10.0],
            [20.0, 20.0, 10.0],
            0xFFFF,
        );

        assert_eq!(rasterize(&mut tile, &t, 0, 0), RasterStats::default());
        assert_eq!(cuenta(&tile, 0xFFFF), 0);
    }

    /// **El triángulo se recorta al tile y no se sale del búfer.**
    ///
    /// La versión anterior restaba el origen del tile sin saturar, y un triángulo a la
    /// izquierda del tile desbordaba la resta.
    #[test]
    fn un_triangulo_que_sale_del_tile_se_recorta() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Enorme y desbordando el tile por los cuatro lados.
        let t = tri(
            [-500.0, -500.0, 100.0],
            [900.0, -500.0, 100.0],
            [40.0, 900.0, 100.0],
            0x001F,
        );
        let pintados = rasterize(&mut tile, &t, 0, 0).written;

        assert_eq!(
            pintados,
            TILE_WIDTH * TILE_HEIGHT,
            "debería llenar el tile entero, ni un píxel más"
        );
    }

    /// **Un triángulo entero fuera del tile no pinta nada.**
    #[test]
    fn fuera_del_tile_no_pinta_nada() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        let t = tri(
            [200.0, 200.0, 100.0],
            [230.0, 200.0, 100.0],
            [200.0, 230.0, 100.0],
            0xF81F,
        );

        assert_eq!(rasterize(&mut tile, &t, 0, 0), RasterStats::default());
    }

    /// **La Z se interpola por píxel: lo cercano tapa lo lejano aunque se crucen.**
    ///
    /// Con una sola Z media por triángulo —lo de antes— dos polígonos que se cruzan se
    /// resuelven enteros a favor de uno, y el cruce desaparece.
    #[test]
    fn dos_triangulos_que_se_cruzan_se_resuelven_por_pixel() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Uno horizontal a media profundidad.
        let plano = tri(
            [0.0, 0.0, 1000.0],
            [40.0, 0.0, 1000.0],
            [0.0, 40.0, 1000.0],
            0x07E0,
        );
        // Y otro inclinado: entra por delante y sale por detrás.
        let inclinado = tri(
            [0.0, 0.0, 200.0],
            [40.0, 0.0, 200.0],
            [0.0, 40.0, 1800.0],
            0xF800,
        );

        rasterize(&mut tile, &plano, 0, 0);
        rasterize(&mut tile, &inclinado, 0, 0);

        let verdes = cuenta(&tile, 0x07E0);
        let rojos = cuenta(&tile, 0xF800);

        assert!(verdes > 0, "el lejano debería asomar por algún sitio");
        assert!(rojos > 0, "y el cercano tapar por otro");
    }

    /// **El Z-buffer rechaza lo que queda detrás, se dibuje en el orden que se dibuje.**
    #[test]
    fn lo_de_detras_no_tapa_lo_de_delante() {
        let cerca = tri(
            [0.0, 0.0, 100.0],
            [30.0, 0.0, 100.0],
            [0.0, 30.0, 100.0],
            0x07E0,
        );
        let lejos = tri(
            [0.0, 0.0, 5000.0],
            [30.0, 0.0, 5000.0],
            [0.0, 30.0, 5000.0],
            0xF800,
        );

        let mut a = TileBuffer::new();
        a.clear(0x0000);
        rasterize(&mut a, &cerca, 0, 0);
        rasterize(&mut a, &lejos, 0, 0);

        let mut b = TileBuffer::new();
        b.clear(0x0000);
        rasterize(&mut b, &lejos, 0, 0);
        rasterize(&mut b, &cerca, 0, 0);

        assert_eq!(cuenta(&a, 0xF800), 0, "el lejano no debería verse");
        assert_eq!(a.color, b.color, "y el orden de dibujo no cambia nada");
    }

    /// **Dos triángulos que comparten una arista no dejan agujeros ni se solapan.**
    ///
    /// Es la razón de ser de la regla de arriba-izquierda: los dos triángulos de un cuadrado
    /// tienen que pintar exactamente los píxeles del cuadrado, cada uno una vez.
    #[test]
    fn dos_mitades_de_un_cuadrado_no_dejan_agujeros_ni_se_pisan() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Cuadrado de 20×20 partido por la diagonal, los dos a la misma profundidad.
        let a = tri(
            [4.0, 4.0, 100.0],
            [24.0, 4.0, 100.0],
            [4.0, 24.0, 100.0],
            0x07E0,
        );
        let b = tri(
            [24.0, 4.0, 100.0],
            [24.0, 24.0, 100.0],
            [4.0, 24.0, 100.0],
            0x07E0,
        );

        let n1 = rasterize(&mut tile, &a, 0, 0).written;
        let n2 = rasterize(&mut tile, &b, 0, 0).written;

        // Con la misma Z, un píxel pintado dos veces vuelve a pasar el test `z <= depth`, así
        // que la suma de píxeles escritos delata el solape.
        assert_eq!(n1 + n2, 400, "400 píxeles, cada uno escrito una sola vez");
        assert_eq!(cuenta(&tile, 0x07E0), 400, "y sin agujeros");
    }

    /// **La imagen no cambia: huella de una escena de referencia, píxel a píxel.**
    ///
    /// # Por qué hacía falta esto
    ///
    /// Las 924 pruebas del proyecto y los ocho golden traces cubren la **física**, no los
    /// píxeles: un trace guarda la posición de Mario, no lo que se dibuja. Así que hasta ahora
    /// nada habría cazado un cambio en la interpolación de Z o en el desempate de aristas —y el
    /// intento de optimizar el paso de Z alteró justo un píxel sin que ninguna prueba lo notara.
    ///
    /// Esto es esa puerta. No comprueba que la imagen sea *bonita*: comprueba que sea **la
    /// misma**. Un cambio deliberado en el rasterizador la rompe y hay que actualizar las
    /// constantes a conciencia, que es exactamente el trámite que se quiere.
    ///
    /// # Qué se fija y por qué basta
    ///
    /// Un checksum FNV-1a de los dos búferes —color y profundidad—. La profundidad va dentro a
    /// propósito: un error que pinte el color correcto con la Z equivocada es invisible en el
    /// color y rompe el orden de dibujo en cuanto haya algo delante.
    #[test]
    fn la_imagen_de_una_escena_de_referencia_no_cambia() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);

        // Cuatro triángulos que se cruzan a profundidades distintas, con aristas compartidas y
        // salidas del tile: ejercita el test de dentro/fuera, el desempate y el Z-buffer.
        let escena = [
            tri(
                [2.0, 2.0, 900.0],
                [70.0, 6.0, 900.0],
                [10.0, 34.0, 900.0],
                0xF800,
            ),
            tri(
                [30.0, 1.0, 400.0],
                [78.0, 20.0, 400.0],
                [20.0, 38.0, 400.0],
                0x07E0,
            ),
            tri(
                [-6.0, 10.0, 650.0],
                [40.0, -4.0, 650.0],
                [50.0, 30.0, 650.0],
                0x001F,
            ),
            tri(
                [12.0, 12.0, 200.0],
                [26.0, 14.0, 200.0],
                [14.0, 28.0, 200.0],
                0xFFE0,
            ),
        ];

        let mut escritos = 0;
        let mut cubiertos = 0;
        for t in &escena {
            let c = rasterize(&mut tile, t, 0, 0);
            escritos += c.written;
            cubiertos += c.covered;
        }

        // FNV-1a de 32 bits sobre color y profundidad.
        let mut h: u32 = 0x811C_9DC5;
        for v in tile.color.iter().chain(tile.depth.iter()) {
            for b in v.to_le_bytes() {
                h ^= u32::from(b);
                h = h.wrapping_mul(0x0100_0193);
            }
        }

        assert_eq!(
            cubiertos, 2983,
            "píxeles evaluados dentro de algún triángulo"
        );
        assert_eq!(escritos, 2571, "píxeles que pasaron el test de profundidad");
        assert_eq!(h, 0xAD1A_254B, "huella de la imagen");
    }
}
