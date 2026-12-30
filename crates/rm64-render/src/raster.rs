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

/// Tabla de recíprocos `round(1024 / n)` para interpolación afín Q16.16 de 32 bits en tramos de
/// cola `1..=32` sin multiplicaciones `i64` ni `__divsi3` en el Xtensa LX7.
const RECIP_TRAMO_32_Q10: [i32; 33] = [
    0, 1024, 512, 341, 256, 205, 171, 146, 128, 114, 102, 93, 85, 79, 73, 68, 64, 60, 57, 54, 51,
    49, 47, 45, 43, 41, 39, 38, 37, 35, 34, 33, 32,
];

#[inline(always)]
fn div_tramo_q16(delta: i32, tramo: usize) -> i32 {
    match tramo {
        32 => delta >> 5,
        16 => delta >> 4,
        8 => delta >> 3,
        4 => delta >> 2,
        2 => delta >> 1,
        0 | 1 => delta,
        n if n < 32 => {
            let r = RECIP_TRAMO_32_Q10[n];
            if (-0x001F_FFFF..=0x001F_FFFF).contains(&delta) {
                ((delta >> 1) * r) >> 9
            } else {
                ((delta.clamp(-0x0FFF_FFFF, 0x0FFF_FFFF) >> 7) * r) >> 3
            }
        }
        _ => (delta as f32 * crate::software::fast_rcp_f32(tramo as f32)) as i32,
    }
}

/// Banderas compactas de modo de direccionamiento/mezcla para los kernels POT en IRAM.
const POT_CLAMP_S: u8 = 1 << 0;
const POT_CLAMP_T: u8 = 1 << 1;
const POT_MIRROR_S: u8 = 1 << 2;
const POT_MIRROR_T: u8 = 1 << 3;
const POT_BLEND_SHADE: u8 = 1 << 4;
const POT_SIN_MODULAR: u8 = 1 << 5;
const POT_MEZCLA: u8 = 1 << 6;

/// Parámetros invariantes por tramo para los kernels enteros de texturas POT en IRAM.
#[derive(Clone, Copy)]
struct TramoPotParams {
    inicio: usize,
    tramo: usize,
    w_log2: u8,
    h_log2: u8,
    tri_color: u16,
    tri_alpha: u8,
    flags: u8,
    dz_q15: i32,
    du_q16: i32,
    dv_q16: i32,
}

/// Kernel hoja 100 % entero en `.rwtext` IRAM para tramos sin textura (`1` sola copia en IRAM).
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
#[allow(clippy::too_many_arguments)]
fn pintar_tramo_plano(
    tile: &mut TileBuffer,
    inicio: usize,
    tramo: usize,
    z0_q15: i32,
    dz_q15: i32,
    color: u16,
    alpha: u8,
    mezcla: bool,
    row_op: &mut u8,
    row_mz: &mut u16,
) -> u32 {
    let fin = inicio.saturating_add(tramo);
    if tramo == 0 || fin > TILE_WIDTH * TILE_HEIGHT {
        return 0;
    }

    if mezcla {
        let depth_span = &mut tile.depth[inicio..fin];
        let color_span = &mut tile.color[inicio..fin];
        let mut z = z0_q15;
        let mut written = 0_u32;
        for (d_slot, c_slot) in depth_span.iter().zip(color_span.iter_mut()) {
            let d = (z.max(0) >> 15) as u16;
            z = z.wrapping_add(dz_q15);
            if d <= *d_slot {
                *c_slot = crate::tile::mezcla_rgb565(color, *c_slot, alpha);
                written += 1;
            }
        }
        return written;
    }

    #[cfg(target_arch = "xtensa")]
    {
        let mut z = z0_q15;
        let mut counts = 0_u32;
        // SAFETY: `tramo > 0` y `inicio + tramo <= 3200`; `p_d - 6400` apunta a `tile.color[idx]`.
        unsafe {
            let p_d_init = tile.depth.as_mut_ptr().add(inicio);
            core::arch::asm!(
                "loopnez {t0}, 9f",
                "    l16ui   {t0}, {p_d}, 0",
                "    extui   {t1}, {z}, 15, 16",
                "    bgez    {z}, 2f",
                "    movi.n  {t1}, 0",
                "2:",
                "    bltu    {t0}, {t1}, 8f",
                "    addi    {t0}, {t0}, 1",
                "    extui   {t0}, {t0}, 16, 1",
                "    slli    {t0}, {t0}, 16",
                "    add.n   {cnt}, {cnt}, {t0}",
                "    addi.n  {cnt}, {cnt}, 1",
                "    s16i    {t1}, {p_d}, 0",
                "    addmi   {t0}, {p_d}, -6400",
                "    s16i    {col}, {t0}, 0",
                "8:",
                "    add.n   {z}, {z}, {dz}",
                "    addi.n  {p_d}, {p_d}, 2",
                "9:",
                p_d = inout(reg) p_d_init => _,
                z = inout(reg) z,
                dz = in(reg) dz_q15,
                col = in(reg) u32::from(color),
                cnt = inout(reg) counts,
                t0 = inout(reg) tramo => _,
                t1 = out(reg) _,
                options(nostack),
            );
        }
        let written = counts & 0xFFFF;
        if written > 0 {
            let new_op = (counts >> 16) as u16;
            if new_op > 0 {
                tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
                *row_op = row_op.saturating_add(new_op as u8);
            }
            let z_last = z.wrapping_sub(dz_q15);
            let d_hi = ((z0_q15.max(z_last).max(0) as u32) >> 15) as u16;
            tile.max_depth = tile.max_depth.max(d_hi);
            *row_mz = (*row_mz).max(d_hi);
        }
        written
    }

    #[cfg(not(target_arch = "xtensa"))]
    {
        let depth_span = &mut tile.depth[inicio..fin];
        let color_span = &mut tile.color[inicio..fin];
        let mut z = z0_q15;
        let mut counts = 0_u32;
        let mut max_d = u32::from(tile.max_depth);
        let mut row_max_d = u32::from(*row_mz);

        for (d_slot, c_slot) in depth_span.iter_mut().zip(color_span.iter_mut()) {
            let d_u32 = (z.max(0) as u32) >> 15;
            z = z.wrapping_add(dz_q15);
            let prev_d = u32::from(*d_slot);
            if d_u32 <= prev_d {
                if prev_d == 0xFFFF {
                    counts = counts.wrapping_add(0x0001_0000);
                }
                *d_slot = d_u32 as u16;
                *c_slot = color;
                max_d = max_d.max(d_u32);
                row_max_d = row_max_d.max(d_u32);
                counts = counts.wrapping_add(1);
            }
        }

        let new_op = (counts >> 16) as u16;
        if new_op > 0 {
            tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
            *row_op = row_op.saturating_add(new_op as u8);
        }
        tile.max_depth = max_d as u16;
        *row_mz = row_max_d as u16;
        counts & 0xFFFF
    }
}

/// Kernel hoja 100 % entero en `.rwtext` IRAM con `loopnez` hardware zero-overhead en Xtensa LX7
/// (`1` sola instancia en IRAM compartida entre la vía entera afín y la vía con perspectiva).
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
fn pintar_tramo_pot_rapido(
    tile: &mut TileBuffer,
    texels: &[u16],
    p: &TramoPotParams,
    step: &mut [i32; 3],
    row_op: &mut u8,
    row_mz: &mut u16,
) -> u32 {
    const _: () = assert!(
        core::mem::offset_of!(TileBuffer, depth) - core::mem::offset_of!(TileBuffer, color) == 6400
    );

    let w_log2 = u32::from(p.w_log2 & 7);
    let h_log2 = u32::from(p.h_log2 & 7);
    let tex_len = 1_usize << (w_log2 + h_log2);
    let fin = p.inicio.saturating_add(p.tramo);
    if p.tramo == 0 || texels.len() < tex_len || fin > TILE_WIDTH * TILE_HEIGHT {
        return 0;
    }
    if (p.flags & (POT_BLEND_SHADE | POT_MEZCLA)) != 0 {
        return pintar_tramo_pot_general(tile, texels, p, step, row_op, row_mz);
    }

    #[cfg(target_arch = "xtensa")]
    {
        let mask_w = ((1_u32 << w_log2) - 1) & 0x3F;
        let mask_h = ((1_u32 << h_log2) - 1) & 0x3F;
        let c_eff: u32 = if (p.flags & POT_SIN_MODULAR) != 0 {
            0xFFFF
        } else {
            u32::from(p.tri_color)
        };
        let mut cfg = c_eff | (mask_w << 16) | (mask_h << 22);
        if (p.flags & POT_CLAMP_S) != 0 {
            cfg |= 1_u32 << 28;
        }
        if (p.flags & POT_CLAMP_T) != 0 {
            cfg |= 1_u32 << 29;
        }
        if (p.flags & POT_MIRROR_S) != 0 {
            cfg |= 1_u32 << 30;
        }
        if (p.flags & POT_MIRROR_T) != 0 {
            cfg |= 1_u32 << 31;
        }

        let [mut z, mut u, mut v] = *step;
        let z_first = z;
        let dz = p.dz_q15;
        let du = p.du_q16;
        let dv = p.dv_q16;
        let tex_ptr = texels.as_ptr();
        let mut counts = 0_u32;
        let z_end64 = i64::from(z) + i64::from(dz) * i64::from(p.tramo.saturating_sub(1) as u32);
        let z_nonneg = z >= 0 && (0..=0x7FFF_0000).contains(&z_end64);

        // SAFETY:
        // - `p.tramo > 0`, `p.inicio + p.tramo <= 3200`, `w_log2 <= 6` y `h_log2 <= 6` (`<= 64×64`).
        // - `tx_i <= mask_w` y `ty_i <= mask_h` en `WRAP`, `CLAMP` y `MIRROR`, luego el índice es `< tex_len`.
        unsafe {
            let p_d_init = tile.depth.as_mut_ptr().add(p.inicio);
            let sin_mirror = (p.flags & (POT_MIRROR_S | POT_MIRROR_T)) == 0;

            macro_rules! asm_pot_sin_saltos {
                (v_wrap, u_wrap, sin_mod) => {
                    asm_pot_sin_saltos!(@emit
                        "    srai    {t1}, {v}, 16",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    and     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    and     {t2}, {t2}, {t0}";
                        ""
                    )
                };
                (v_wrap, u_wrap, con_mod) => {
                    asm_pot_sin_saltos!(@mod
                        "    srai    {t1}, {v}, 16",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    and     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    and     {t2}, {t2}, {t0}"
                    )
                };
                (v_clamp, u_wrap, sin_mod) => {
                    asm_pot_sin_saltos!(@emit
                        "    srai    {t1}, {v}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t1}, {t1}, {t0}",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    min     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    and     {t2}, {t2}, {t0}";
                        ""
                    )
                };
                (v_clamp, u_wrap, con_mod) => {
                    asm_pot_sin_saltos!(@mod
                        "    srai    {t1}, {v}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t1}, {t1}, {t0}",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    min     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    and     {t2}, {t2}, {t0}"
                    )
                };
                (v_wrap, u_clamp, sin_mod) => {
                    asm_pot_sin_saltos!(@emit
                        "    srai    {t1}, {v}, 16",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    and     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t2}, {t2}, {t0}",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    min     {t2}, {t2}, {t0}";
                        ""
                    )
                };
                (v_wrap, u_clamp, con_mod) => {
                    asm_pot_sin_saltos!(@mod
                        "    srai    {t1}, {v}, 16",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    and     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t2}, {t2}, {t0}",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    min     {t2}, {t2}, {t0}"
                    )
                };
                (v_clamp, u_clamp, sin_mod) => {
                    asm_pot_sin_saltos!(@emit
                        "    srai    {t1}, {v}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t1}, {t1}, {t0}",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    min     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    max     {t2}, {t2}, {t0}",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    min     {t2}, {t2}, {t0}";
                        ""
                    )
                };
                (v_clamp, u_clamp, con_mod) => {
                    asm_pot_sin_saltos!(@mod
                        "    srai    {t1}, {v}, 16",
                        "    movi.n  {t0}, 0",
                        "    max     {t1}, {t1}, {t0}",
                        "    extui   {t2}, {cfg}, 22, 6",
                        "    min     {t1}, {t1}, {t2}",
                        "    sll     {t1}, {t1}",
                        "    srai    {t2}, {u}, 16",
                        "    max     {t2}, {t2}, {t0}",
                        "    extui   {t0}, {cfg}, 16, 6",
                        "    min     {t2}, {t2}, {t0}"
                    )
                };
                (@mod $($uv:literal),+) => {
                    asm_pot_sin_saltos!(@emit $($uv),+;
                        "    extui   {t0}, {t2}, 0, 5",
                        "    extui   {t1}, {cfg}, 0, 5",
                        "    mull    {t0}, {t0}, {t1}",
                        "    extui   {t0}, {t0}, 5, 5",
                        "    slli    {t0}, {t0}, 16",
                        "    or      {t2}, {t2}, {t0}",
                        "    extui   {t0}, {t2}, 5, 6",
                        "    extui   {t1}, {cfg}, 5, 6",
                        "    mull    {t0}, {t0}, {t1}",
                        "    extui   {t0}, {t0}, 6, 6",
                        "    slli    {t0}, {t0}, 5",
                        "    extui   {t1}, {t2}, 16, 5",
                        "    or      {t0}, {t0}, {t1}",
                        "    extui   {t2}, {t2}, 11, 5",
                        "    extui   {t1}, {cfg}, 11, 5",
                        "    mull    {t2}, {t2}, {t1}",
                        "    extui   {t2}, {t2}, 5, 5",
                        "    slli    {t2}, {t2}, 11",
                        "    or      {t2}, {t2}, {t0}"
                    )
                };
                (@emit $($uv:literal),+; $($mod_body:literal),+) => {
                    core::arch::asm!(
                        "ssl     {t1}",
                        "loopnez {t0}, 9f",
                        "    l16ui   {t0}, {p_d}, 0",
                        "    extui   {t1}, {z}, 15, 16",
                        "    bltu    {t0}, {t1}, 8f",
                        $($uv,)+
                        "    or      {t1}, {t1}, {t2}",
                        "    addx2   {t1}, {t1}, {tex}",
                        "    l16ui   {t2}, {t1}, 0",
                        "    beqi    {t2}, 32, 8f",
                        "    l16ui   {t0}, {p_d}, 0",
                        "    addi    {t0}, {t0}, 1",
                        "    extui   {t0}, {t0}, 16, 1",
                        "    slli    {t0}, {t0}, 16",
                        "    add.n   {cnt}, {cnt}, {t0}",
                        "    addi.n  {cnt}, {cnt}, 1",
                        "    extui   {t0}, {z}, 15, 16",
                        "    s16i    {t0}, {p_d}, 0",
                        $($mod_body,)+
                        "    addmi   {t0}, {p_d}, -6400",
                        "    s16i    {t2}, {t0}, 0",
                        "8:",
                        "    add.n   {z}, {z}, {dz}",
                        "    add.n   {u}, {u}, {du}",
                        "    add.n   {v}, {v}, {dv}",
                        "    addi.n  {p_d}, {p_d}, 2",
                        "9:",
                        p_d = inout(reg) p_d_init => _,
                        tex = in(reg) tex_ptr,
                        z = inout(reg) z,
                        dz = in(reg) dz,
                        u = inout(reg) u,
                        du = in(reg) du,
                        v = inout(reg) v,
                        dv = in(reg) dv,
                        cfg = in(reg) cfg,
                        cnt = inout(reg) counts,
                        t0 = inout(reg) p.tramo => _,
                        t1 = inout(reg) w_log2 => _,
                        t2 = out(reg) _,
                        options(nostack),
                    )
                };
            }

            if sin_mirror && z_nonneg {
                match (
                    (p.flags & POT_CLAMP_T) != 0,
                    (p.flags & POT_CLAMP_S) != 0,
                    c_eff == 0xFFFF,
                ) {
                    (false, false, true) => asm_pot_sin_saltos!(v_wrap, u_wrap, sin_mod),
                    (false, false, false) => asm_pot_sin_saltos!(v_wrap, u_wrap, con_mod),
                    (true, false, true) => asm_pot_sin_saltos!(v_clamp, u_wrap, sin_mod),
                    (true, false, false) => asm_pot_sin_saltos!(v_clamp, u_wrap, con_mod),
                    (false, true, true) => asm_pot_sin_saltos!(v_wrap, u_clamp, sin_mod),
                    (false, true, false) => asm_pot_sin_saltos!(v_wrap, u_clamp, con_mod),
                    (true, true, true) => asm_pot_sin_saltos!(v_clamp, u_clamp, sin_mod),
                    (true, true, false) => asm_pot_sin_saltos!(v_clamp, u_clamp, con_mod),
                }
            } else {
                core::arch::asm!(
                    "ssl     {t1}",
                    "loopnez {t0}, 9f",
                    "    l16ui   {t0}, {p_d}, 0",
                    "    extui   {t1}, {z}, 15, 16",
                    "    bgez    {z}, 2f",
                    "    movi.n  {t1}, 0",
                    "2:",
                    "    bgeu    {t0}, {t1}, 21f",
                    "    j       8f",
                    "21:",
                    "    srai    {t1}, {v}, 16",
                    "    extui   {t2}, {cfg}, 22, 6",
                    "    bbci    {cfg}, 29, 31f",
                    "    bgez    {t1}, 13f",
                    "    movi.n  {t1}, 0",
                    "13:",
                    "    min     {t1}, {t1}, {t2}",
                    "    j       4f",
                    "31:",
                    "    bbci    {cfg}, 31, 3f",
                    "    addi    {t0}, {t2}, 1",
                    "    and     {t0}, {t1}, {t0}",
                    "    beqz    {t0}, 3f",
                    "    neg     {t1}, {t1}",
                    "    addi.n  {t1}, {t1}, -1",
                    "3:",
                    "    and     {t1}, {t1}, {t2}",
                    "4:",
                    "    sll     {t1}, {t1}",
                    "    srai    {t2}, {u}, 16",
                    "    extui   {t0}, {cfg}, 16, 6",
                    "    bbci    {cfg}, 28, 51f",
                    "    bgez    {t2}, 14f",
                    "    movi.n  {t2}, 0",
                    "14:",
                    "    min     {t2}, {t2}, {t0}",
                    "    j       6f",
                    "51:",
                    "    bbci    {cfg}, 30, 5f",
                    "    addi    {t2}, {t2}, 0",
                    "    or      {t1}, {t1}, {t1}",
                    "    addi    {t0}, {t0}, 1",
                    "    and     {t0}, {t2}, {t0}",
                    "    extui   {t0}, {t0}, 0, 7",
                    "    beqz    {t0}, 52f",
                    "    neg     {t2}, {t2}",
                    "    addi.n  {t2}, {t2}, -1",
                    "52:",
                    "    extui   {t0}, {cfg}, 16, 6",
                    "5:",
                    "    and     {t2}, {t2}, {t0}",
                    "6:",
                    "    or      {t1}, {t1}, {t2}",
                    "    addx2   {t1}, {t1}, {tex}",
                    "    l16ui   {t2}, {t1}, 0",
                    "    beqi    {t2}, 32, 8f",
                    "    l16ui   {t0}, {p_d}, 0",
                    "    addi    {t0}, {t0}, 1",
                    "    extui   {t0}, {t0}, 16, 1",
                    "    slli    {t0}, {t0}, 16",
                    "    add.n   {cnt}, {cnt}, {t0}",
                    "    addi.n  {cnt}, {cnt}, 1",
                    "    extui   {t0}, {z}, 15, 16",
                    "    bgez    {z}, 15f",
                    "    movi.n  {t0}, 0",
                    "15:",
                    "    s16i    {t0}, {p_d}, 0",
                    "    extui   {t0}, {cfg}, 0, 16",
                    "    addi    {t0}, {t0}, 1",
                    "    bbsi    {t0}, 16, 7f",
                    "    extui   {t0}, {t2}, 0, 5",
                    "    extui   {t1}, {cfg}, 0, 5",
                    "    mull    {t0}, {t0}, {t1}",
                    "    extui   {t0}, {t0}, 5, 5",
                    "    slli    {t0}, {t0}, 16",
                    "    or      {t2}, {t2}, {t0}",
                    "    extui   {t0}, {t2}, 5, 6",
                    "    extui   {t1}, {cfg}, 5, 6",
                    "    mull    {t0}, {t0}, {t1}",
                    "    extui   {t0}, {t0}, 6, 6",
                    "    slli    {t0}, {t0}, 5",
                    "    extui   {t1}, {t2}, 16, 5",
                    "    or      {t0}, {t0}, {t1}",
                    "    extui   {t2}, {t2}, 11, 5",
                    "    extui   {t1}, {cfg}, 11, 5",
                    "    mull    {t2}, {t2}, {t1}",
                    "    extui   {t2}, {t2}, 5, 5",
                    "    slli    {t2}, {t2}, 11",
                    "    or      {t2}, {t2}, {t0}",
                    "7:",
                    "    addmi   {t0}, {p_d}, -6400",
                    "    s16i    {t2}, {t0}, 0",
                    "8:",
                    "    add.n   {z}, {z}, {dz}",
                    "    add.n   {u}, {u}, {du}",
                    "    add.n   {v}, {v}, {dv}",
                    "    addi.n  {p_d}, {p_d}, 2",
                    "9:",
                    p_d = inout(reg) p_d_init => _,
                    tex = in(reg) tex_ptr,
                    z = inout(reg) z,
                    dz = in(reg) dz,
                    u = inout(reg) u,
                    du = in(reg) du,
                    v = inout(reg) v,
                    dv = in(reg) dv,
                    cfg = in(reg) cfg,
                    cnt = inout(reg) counts,
                    t0 = inout(reg) p.tramo => _,
                    t1 = inout(reg) w_log2 => _,
                    t2 = out(reg) _,
                    options(nostack),
                );
            }
        }

        let written = counts & 0xFFFF;
        if written > 0 {
            let new_op = (counts >> 16) as u16;
            if new_op > 0 {
                tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
                *row_op = row_op.saturating_add(new_op as u8);
            }
            let z_last = z.wrapping_sub(dz);
            let d_hi = ((z_first.max(z_last).max(0) as u32) >> 15) as u16;
            tile.max_depth = tile.max_depth.max(d_hi);
            *row_mz = (*row_mz).max(d_hi);
        }
        *step = [z, u, v];
        written
    }

    #[cfg(not(target_arch = "xtensa"))]
    {
        use rm64_assets::TRANSPARENT_TEXEL;

        let dim_w = 1_i32 << w_log2;
        let dim_h = 1_i32 << h_log2;
        let mask_w = dim_w - 1;
        let mask_2w = (dim_w << 1) - 1;
        let mask_h = dim_h - 1;
        let mask_2h = (dim_h << 1) - 1;
        let tex_ptr = texels.as_ptr();
        let depth_span = &mut tile.depth[p.inicio..fin];
        let color_span = &mut tile.color[p.inicio..fin];

        let mut counts = 0_u32;
        let mut max_d = u32::from(tile.max_depth);
        let mut row_max_d = u32::from(*row_mz);
        let [mut z, mut u, mut v] = *step;
        let dz = p.dz_q15;
        let du = p.du_q16;
        let dv = p.dv_q16;
        let c_tri = u32::from(p.tri_color);
        let directo = (p.flags & POT_SIN_MODULAR) != 0 || c_tri == 0xFFFF;
        let clamp_s = (p.flags & POT_CLAMP_S) != 0;
        let clamp_t = (p.flags & POT_CLAMP_T) != 0;
        let mirror_s = (p.flags & POT_MIRROR_S) != 0;
        let mirror_t = (p.flags & POT_MIRROR_T) != 0;

        for (d_slot, c_slot) in depth_span.iter_mut().zip(color_span.iter_mut()) {
            let d_u32 = (z.max(0) as u32) >> 15;
            z = z.wrapping_add(dz);
            let ux = u;
            let vx = v;
            u = u.wrapping_add(du);
            v = v.wrapping_add(dv);

            let prev_d = u32::from(*d_slot);
            if d_u32 > prev_d {
                continue;
            }
            let ts = ux >> 16;
            let tx_i = if clamp_s {
                ts.max(0).min(mask_w) as usize
            } else if mirror_s {
                let m = ts & mask_2w;
                (if m >= dim_w { mask_2w - m } else { m }) as usize
            } else {
                (ts & mask_w) as usize
            };

            let tt = vx >> 16;
            let ty_i = if clamp_t {
                tt.max(0).min(mask_h) as usize
            } else if mirror_t {
                let m = tt & mask_2h;
                (if m >= dim_h { mask_2h - m } else { m }) as usize
            } else {
                (tt & mask_h) as usize
            };

            // SAFETY: `tx_i <= mask_w` y `ty_i <= mask_h`, luego el índice es `< tex_len`.
            let texel = unsafe { *tex_ptr.add((ty_i << w_log2) | tx_i) };
            if texel == TRANSPARENT_TEXEL {
                continue;
            }
            let color_px = if directo {
                texel
            } else {
                let t = u32::from(texel);
                let r = (((c_tri >> 11) * (t >> 11)) >> 5) << 11;
                let g = ((((c_tri >> 5) & 0x3F) * ((t >> 5) & 0x3F)) >> 6) << 5;
                let b = ((c_tri & 0x1F) * (t & 0x1F)) >> 5;
                (r | g | b) as u16
            };

            if prev_d == 0xFFFF {
                counts = counts.wrapping_add(0x0001_0000);
            }
            *d_slot = d_u32 as u16;
            *c_slot = color_px;
            max_d = max_d.max(d_u32);
            row_max_d = row_max_d.max(d_u32);
            counts = counts.wrapping_add(1);
        }

        let new_op = (counts >> 16) as u16;
        if new_op > 0 {
            tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
            *row_op = row_op.saturating_add(new_op as u8);
        }
        tile.max_depth = max_d as u16;
        *row_mz = row_max_d as u16;
        *step = [z, u, v];
        counts & 0xFFFF
    }
}

/// Kernel hoja en IRAM (`.rwtext`, `inline(never)` para no inflar el marco de pila del camino
/// caliente opaco `pot_rapido`) para texturas POT con `BLEND_SHADE` o `mezcla` (agua, sombras).
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
fn pintar_tramo_pot_general(
    tile: &mut TileBuffer,
    texels: &[u16],
    p: &TramoPotParams,
    step: &mut [i32; 3],
    row_op: &mut u8,
    row_mz: &mut u16,
) -> u32 {
    use rm64_assets::TRANSPARENT_TEXEL;

    let w_log2 = u32::from(p.w_log2 & 7);
    let h_log2 = u32::from(p.h_log2 & 7);
    let tex_len = 1_usize << (w_log2 + h_log2);
    let fin = p.inicio.saturating_add(p.tramo);
    if p.tramo == 0 || texels.len() < tex_len || fin > TILE_WIDTH * TILE_HEIGHT {
        return 0;
    }

    let dim_w = 1_i32 << w_log2;
    let dim_h = 1_i32 << h_log2;
    let mask_w = dim_w - 1;
    let mask_2w = (dim_w << 1) - 1;
    let mask_h = dim_h - 1;
    let mask_2h = (dim_h << 1) - 1;
    let tex_ptr = texels.as_ptr();
    let depth_span = &mut tile.depth[p.inicio..fin];
    let color_span = &mut tile.color[p.inicio..fin];

    let flags = p.flags;
    let clamp_s = (flags & POT_CLAMP_S) != 0;
    let clamp_t = (flags & POT_CLAMP_T) != 0;
    let mirror_s = (flags & POT_MIRROR_S) != 0;
    let mirror_t = (flags & POT_MIRROR_T) != 0;
    let blend_shade = (flags & POT_BLEND_SHADE) != 0;
    let directo = (flags & POT_SIN_MODULAR) != 0 || p.tri_color == 0xFFFF;
    let mezcla = (flags & POT_MEZCLA) != 0;
    let c_tri = u32::from(p.tri_color);

    let mut counts = 0_u32;
    let mut max_d = u32::from(tile.max_depth);
    let mut row_max_d = u32::from(*row_mz);
    let [mut z, mut u, mut v] = *step;

    // Vía rápida especializada en `.rwtext` para agua translúcida repetida (`WRAP + POT_MEZCLA`,
    // 100 % de la bahía de Jolly Roger Bay, Dire Dire Docks, foso del Castillo y Wet-Dry World):
    // mezcla los 3 canales RGB565 en paralelo mediante SWAR de 32 bits (`0x07E0_F81F`, 2 `mull` en
    // lugar de 9), sin saltos por `CLAMP`/`MIRROR`/`BLEND_SHADE` ni escrituras al Z-buffer.
    if mezcla && !clamp_s && !clamp_t && !mirror_s && !mirror_t && !blend_shade {
        const SWAR_MASK: u32 = 0x07E0_F81F;
        let a5 = (u32::from(p.tri_alpha) * 32 + 127) / 255;
        if a5 == 0 {
            let n = p.tramo as i32;
            *step = [
                z.wrapping_add(p.dz_q15.wrapping_mul(n)),
                u.wrapping_add(p.du_q16.wrapping_mul(n)),
                v.wrapping_add(p.dv_q16.wrapping_mul(n)),
            ];
            return 0;
        }
        let ia5 = 32 - a5;
        let cr = c_tri >> 11;
        let cg = (c_tri >> 5) & 0x3F;
        let cb = c_tri & 0x1F;
        let d_ptr = depth_span.as_ptr();
        let c_ptr = color_span.as_mut_ptr();
        let dz = p.dz_q15;
        let du = p.du_q16;
        let dv = p.dv_q16;

        if directo {
            #[cfg(target_arch = "xtensa")]
            {
                let z_end64 =
                    i64::from(z) + i64::from(dz) * i64::from(p.tramo.saturating_sub(1) as u32);
                if z >= 0 && (0..=0x7FFF_0000).contains(&z_end64) && p.tramo <= 0x0FFF {
                    // Especialización `32×32` (`w_log2 == 5 && h_log2 == 5`, 100 % de las láminas de
                    // agua, lava y niebla de SM64): extrae `(u>>16)&31` y `(v>>16)&31` en 2 `extui`,
                    // precalcula `ia5 = 32 - a5` en `cfg[18..23]` y adelanta la carga de `color[i]`
                    // para ocultar la latencia de memoria de 2 ciclos (`-6` instrucciones/píxel).
                    if w_log2 == 5 && h_log2 == 5 {
                        let mut cnt_cfg32: u32 = (a5 << 12) | (ia5 << 18);
                        // SAFETY:
                        // - `p.inicio + p.tramo <= 3200`, `offset_of!(depth) - offset_of!(color) == 6400`.
                        // - `(ty * 32) | tx < 1024 <= texels.len()`.
                        unsafe {
                            let p_d_init = tile.depth.as_mut_ptr().add(p.inicio);
                            core::arch::asm!(
                                "loopnez {t0}, 9f",
                                "    l16ui   {t0}, {p_d}, 0",
                                "    extui   {t1}, {z}, 15, 16",
                                "    bltu    {t0}, {t1}, 8f",
                                "    extui   {t1}, {v}, 16, 5",
                                "    extui   {t2}, {u}, 16, 5",
                                "    slli    {t1}, {t1}, 5",
                                "    or      {t1}, {t1}, {t2}",
                                "    addx2   {t1}, {t1}, {tex}",
                                "    l16ui   {t2}, {t1}, 0",
                                "    beqi    {t2}, 32, 8f",
                                "    addmi   {t0}, {p_d}, -6400",
                                "    l16ui   {t0}, {t0}, 0",
                                "    slli    {t1}, {t2}, 16",
                                "    or      {t2}, {t2}, {t1}",
                                "    and     {t2}, {t2}, {swar}",
                                "    extui   {t1}, {cfg}, 12, 6",
                                "    mull    {t2}, {t2}, {t1}",
                                "    slli    {t1}, {t0}, 16",
                                "    or      {t0}, {t0}, {t1}",
                                "    and     {t0}, {t0}, {swar}",
                                "    extui   {t1}, {cfg}, 18, 6",
                                "    mull    {t0}, {t0}, {t1}",
                                "    add.n   {t2}, {t2}, {t0}",
                                "    srli    {t2}, {t2}, 5",
                                "    and     {t2}, {t2}, {swar}",
                                "    extui   {t1}, {t2}, 16, 16",
                                "    or      {t2}, {t2}, {t1}",
                                "    addmi   {t0}, {p_d}, -6400",
                                "    s16i    {t2}, {t0}, 0",
                                "    addi.n  {cfg}, {cfg}, 1",
                                "8:",
                                "    add.n   {z}, {z}, {dz}",
                                "    add.n   {u}, {u}, {du}",
                                "    add.n   {v}, {v}, {dv}",
                                "    addi.n  {p_d}, {p_d}, 2",
                                "9:",
                                p_d = inout(reg) p_d_init => _,
                                tex = in(reg) tex_ptr,
                                z = inout(reg) z,
                                dz = in(reg) dz,
                                u = inout(reg) u,
                                du = in(reg) du,
                                v = inout(reg) v,
                                dv = in(reg) dv,
                                cfg = inout(reg) cnt_cfg32,
                                swar = in(reg) SWAR_MASK,
                                t0 = inout(reg) p.tramo => _,
                                t1 = out(reg) _,
                                t2 = out(reg) _,
                                options(nostack),
                            );
                        }
                        *step = [z, u, v];
                        return cnt_cfg32 & 0x0FFF;
                    }

                    let mut cnt_cfg: u32 = (a5 << 12)
                        | (((mask_w as u32) & 0x3F) << 18)
                        | (((mask_h as u32) & 0x3F) << 24);
                    // SAFETY:
                    // - `p.inicio + p.tramo <= 3200`, `offset_of!(depth) - offset_of!(color) == 6400`.
                    // - `(ty << w_log2) | tx < tex_len <= texels.len()`.
                    unsafe {
                        let p_d_init = tile.depth.as_mut_ptr().add(p.inicio);
                        core::arch::asm!(
                            "ssl     {t1}",
                            "loopnez {t0}, 9f",
                            "    l16ui   {t0}, {p_d}, 0",
                            "    extui   {t1}, {z}, 15, 16",
                            "    bltu    {t0}, {t1}, 8f",
                            "    srai    {t1}, {v}, 16",
                            "    extui   {t2}, {cfg}, 24, 6",
                            "    and     {t1}, {t1}, {t2}",
                            "    sll     {t1}, {t1}",
                            "    srai    {t2}, {u}, 16",
                            "    extui   {t0}, {cfg}, 18, 6",
                            "    and     {t2}, {t2}, {t0}",
                            "    or      {t1}, {t1}, {t2}",
                            "    addx2   {t1}, {t1}, {tex}",
                            "    l16ui   {t2}, {t1}, 0",
                            "    beqi    {t2}, 32, 8f",
                            "    slli    {t1}, {t2}, 16",
                            "    or      {t2}, {t2}, {t1}",
                            "    and     {t2}, {t2}, {swar}",
                            "    extui   {t1}, {cfg}, 12, 6",
                            "    mull    {t2}, {t2}, {t1}",
                            "    addmi   {t0}, {p_d}, -6400",
                            "    l16ui   {t0}, {t0}, 0",
                            "    slli    {t1}, {t0}, 16",
                            "    or      {t0}, {t0}, {t1}",
                            "    and     {t0}, {t0}, {swar}",
                            "    extui   {t1}, {cfg}, 12, 6",
                            "    neg     {t1}, {t1}",
                            "    addi    {t1}, {t1}, 32",
                            "    mull    {t0}, {t0}, {t1}",
                            "    add.n   {t2}, {t2}, {t0}",
                            "    srli    {t2}, {t2}, 5",
                            "    and     {t2}, {t2}, {swar}",
                            "    extui   {t1}, {t2}, 16, 16",
                            "    or      {t2}, {t2}, {t1}",
                            "    addmi   {t0}, {p_d}, -6400",
                            "    s16i    {t2}, {t0}, 0",
                            "    addi.n  {cfg}, {cfg}, 1",
                            "8:",
                            "    add.n   {z}, {z}, {dz}",
                            "    add.n   {u}, {u}, {du}",
                            "    add.n   {v}, {v}, {dv}",
                            "    addi.n  {p_d}, {p_d}, 2",
                            "9:",
                            p_d = inout(reg) p_d_init => _,
                            tex = in(reg) tex_ptr,
                            z = inout(reg) z,
                            dz = in(reg) dz,
                            u = inout(reg) u,
                            du = in(reg) du,
                            v = inout(reg) v,
                            dv = in(reg) dv,
                            cfg = inout(reg) cnt_cfg,
                            swar = in(reg) SWAR_MASK,
                            t0 = inout(reg) p.tramo => _,
                            t1 = inout(reg) w_log2 => _,
                            t2 = out(reg) _,
                            options(nostack),
                        );
                    }
                    *step = [z, u, v];
                    return cnt_cfg & 0x0FFF;
                }
            }
            for i in 0..p.tramo {
                let d_u32 = (z.max(0) as u32) >> 15;
                z = z.wrapping_add(dz);
                let ux = u;
                let vx = v;
                u = u.wrapping_add(du);
                v = v.wrapping_add(dv);

                // SAFETY: `i < p.tramo == depth_span.len() == color_span.len()`.
                if d_u32 > u32::from(unsafe { *d_ptr.add(i) }) {
                    continue;
                }
                let idx =
                    ((((vx >> 16) & mask_h) as usize) << w_log2) | (((ux >> 16) & mask_w) as usize);
                // SAFETY: `idx < tex_len <= texels.len()`.
                let texel = unsafe { *tex_ptr.add(idx) };
                if texel == TRANSPARENT_TEXEL {
                    continue;
                }
                let s = u32::from(texel);
                let s32 = (s | (s << 16)) & SWAR_MASK;
                // SAFETY: `i < color_span.len()`.
                let dst_slot = unsafe { &mut *c_ptr.add(i) };
                let d = u32::from(*dst_slot);
                let d32 = (d | (d << 16)) & SWAR_MASK;
                let mix =
                    ((d32.wrapping_mul(ia5).wrapping_add(s32.wrapping_mul(a5))) >> 5) & SWAR_MASK;
                *dst_slot = (mix | (mix >> 16)) as u16;
                counts = counts.wrapping_add(1);
            }
        } else {
            for i in 0..p.tramo {
                let d_u32 = (z.max(0) as u32) >> 15;
                z = z.wrapping_add(dz);
                let ux = u;
                let vx = v;
                u = u.wrapping_add(du);
                v = v.wrapping_add(dv);

                // SAFETY: `i < p.tramo == depth_span.len() == color_span.len()`.
                if d_u32 > u32::from(unsafe { *d_ptr.add(i) }) {
                    continue;
                }
                let idx =
                    ((((vx >> 16) & mask_h) as usize) << w_log2) | (((ux >> 16) & mask_w) as usize);
                // SAFETY: `idx < tex_len <= texels.len()`.
                let texel = unsafe { *tex_ptr.add(idx) };
                if texel == TRANSPARENT_TEXEL {
                    continue;
                }
                let t = u32::from(texel);
                let r = ((cr * (t >> 11)) >> 5) << 11;
                let g = ((cg * ((t >> 5) & 0x3F)) >> 6) << 5;
                let b = (cb * (t & 0x1F)) >> 5;
                let s = r | g | b;
                let s32 = (s | (s << 16)) & SWAR_MASK;
                // SAFETY: `i < color_span.len()`.
                let dst_slot = unsafe { &mut *c_ptr.add(i) };
                let d = u32::from(*dst_slot);
                let d32 = (d | (d << 16)) & SWAR_MASK;
                let mix =
                    ((d32.wrapping_mul(ia5).wrapping_add(s32.wrapping_mul(a5))) >> 5) & SWAR_MASK;
                *dst_slot = (mix | (mix >> 16)) as u16;
                counts = counts.wrapping_add(1);
            }
        }
        *step = [z, u, v];
        return counts;
    }

    // Vía rápida especializada en `.rwtext` para muros opacos `WRAP + POT_BLEND_SHADE`
    // (35 % de los píxeles de Big Boo's Haunt e interiores del Castillo).
    if !mezcla && blend_shade && !clamp_s && !clamp_t && !mirror_s && !mirror_t {
        for (d_slot, c_slot) in depth_span.iter_mut().zip(color_span.iter_mut()) {
            let d_u32 = (z.max(0) as u32) >> 15;
            z = z.wrapping_add(p.dz_q15);
            let ux = u;
            let vx = v;
            u = u.wrapping_add(p.du_q16);
            v = v.wrapping_add(p.dv_q16);

            let prev_d = u32::from(*d_slot);
            if d_u32 > prev_d {
                continue;
            }
            let tx_i = ((ux >> 16) & mask_w) as usize;
            let ty_i = ((vx >> 16) & mask_h) as usize;
            // SAFETY: `tx_i <= mask_w` y `ty_i <= mask_h`, luego `(ty_i << w_log2) | tx_i < tex_len`.
            let texel = unsafe { *tex_ptr.add((ty_i << w_log2) | tx_i) };
            let color_px = if texel == TRANSPARENT_TEXEL {
                p.tri_color
            } else if directo {
                texel
            } else {
                let t = u32::from(texel);
                let r = (((c_tri >> 11) * (t >> 11)) >> 5) << 11;
                let g = ((((c_tri >> 5) & 0x3F) * ((t >> 5) & 0x3F)) >> 6) << 5;
                let b = ((c_tri & 0x1F) * (t & 0x1F)) >> 5;
                (r | g | b) as u16
            };
            if prev_d == 0xFFFF {
                counts = counts.wrapping_add(0x0001_0000);
            }
            *d_slot = d_u32 as u16;
            *c_slot = color_px;
            max_d = max_d.max(d_u32);
            row_max_d = row_max_d.max(d_u32);
            counts = counts.wrapping_add(1);
        }
        let new_op = (counts >> 16) as u16;
        if new_op > 0 {
            tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
            *row_op = row_op.saturating_add(new_op as u8);
        }
        tile.max_depth = max_d as u16;
        *row_mz = row_max_d as u16;
        *step = [z, u, v];
        return counts & 0xFFFF;
    }

    for (d_slot, c_slot) in depth_span.iter_mut().zip(color_span.iter_mut()) {
        let d_u32 = (z.max(0) as u32) >> 15;
        z = z.wrapping_add(p.dz_q15);
        let ux = u;
        let vx = v;
        u = u.wrapping_add(p.du_q16);
        v = v.wrapping_add(p.dv_q16);

        let prev_d = u32::from(*d_slot);
        if d_u32 > prev_d {
            continue;
        }

        let ts = ux >> 16;
        let tx_i = if clamp_s {
            ts.max(0).min(mask_w) as usize
        } else if mirror_s {
            let m = ts & mask_2w;
            (if m >= dim_w { mask_2w - m } else { m }) as usize
        } else {
            (ts & mask_w) as usize
        };

        let tt = vx >> 16;
        let ty_i = if clamp_t {
            tt.max(0).min(mask_h) as usize
        } else if mirror_t {
            let m = tt & mask_2h;
            (if m >= dim_h { mask_2h - m } else { m }) as usize
        } else {
            (tt & mask_h) as usize
        };

        // SAFETY: `tx_i < dim_w` y `ty_i < dim_h`, por lo que `(ty_i << w_log2) | tx_i < tex_len`.
        let texel = unsafe { *tex_ptr.add((ty_i << w_log2) | tx_i) };
        let color_px = if texel == TRANSPARENT_TEXEL {
            if blend_shade {
                p.tri_color
            } else {
                continue;
            }
        } else if directo {
            texel
        } else {
            let t = u32::from(texel);
            let r = (((c_tri >> 11) * (t >> 11)) >> 5) << 11;
            let g = ((((c_tri >> 5) & 0x3F) * ((t >> 5) & 0x3F)) >> 6) << 5;
            let b = ((c_tri & 0x1F) * (t & 0x1F)) >> 5;
            (r | g | b) as u16
        };

        if mezcla {
            *c_slot = crate::tile::mezcla_rgb565(color_px, *c_slot, p.tri_alpha);
        } else {
            if prev_d == 0xFFFF {
                counts = counts.wrapping_add(0x0001_0000);
            }
            *d_slot = d_u32 as u16;
            *c_slot = color_px;
            max_d = max_d.max(d_u32);
            row_max_d = row_max_d.max(d_u32);
        }
        counts = counts.wrapping_add(1);
    }

    let new_op = (counts >> 16) as u16;
    if new_op > 0 {
        tile.opaque_pixels = tile.opaque_pixels.saturating_add(new_op);
        *row_op = row_op.saturating_add(new_op as u8);
    }
    tile.max_depth = max_d as u16;
    *row_mz = row_max_d as u16;
    *step = [z, u, v];
    counts & 0xFFFF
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

/// Camino frío fuera de línea para tramos texturados N64 no cubiertos por `pintar_tramo_pot_rapido`
/// (texturas `> 64×64`, no potencia de dos, `POT_BLEND_SHADE` o mezcla translúcida `POT_MEZCLA`).
///
/// Extraerlo de `rasterize_con_texturas_tmem` elimina `callx8` y `rem_by_zero` del bucle caliente
/// de líneas en IRAM, permitiendo mantener los registros FPU `f0..f15` vivos sin volcados a pila.
#[inline(never)]
#[cold]
#[allow(clippy::too_many_arguments)]
fn pintar_tramo_n64_especial(
    tile: &mut TileBuffer,
    texels: &[u16],
    params: &TramoPotParams,
    step: &mut [i32; 3],
    row_op: &mut u8,
    row_mz: &mut u16,
    px: usize,
    row_offset: usize,
    w: i32,
    h: i32,
    w_usize: usize,
    pot_w: bool,
    pot_h: bool,
    mask_w: i32,
    mask_2w: i32,
    mask_h: i32,
    mask_2h: i32,
    clamp_s: bool,
    clamp_t: bool,
    mirror_s: bool,
    mirror_t: bool,
    blend_shade: bool,
    sin_modular: bool,
    mezcla: bool,
) -> u32 {
    use rm64_assets::TRANSPARENT_TEXEL;
    if pot_w && pot_h {
        return pintar_tramo_pot_general(tile, texels, params, step, row_op, row_mz);
    }
    let [mut z_q15, mut u_act, mut v_act] = *step;
    let mut written = 0_u32;
    for x in px..(px + params.tramo) {
        let pixel_idx = row_offset + x;
        let d = (z_q15.clamp(0, 0x7FFF_FFFF) >> 15) as u16;
        z_q15 = z_q15.wrapping_add(params.dz_q15);
        let ux = u_act;
        let vx = v_act;
        u_act = u_act.wrapping_add(params.du_q16);
        v_act = v_act.wrapping_add(params.dv_q16);

        if d > tile.depth[pixel_idx] {
            continue;
        }

        let tx_i = direcciona_texel(ux, w, mask_w, mask_2w, pot_w, clamp_s, mirror_s);
        let ty_i = direcciona_texel(vx, h, mask_h, mask_2h, pot_h, clamp_t, mirror_t);
        let texel = texels[ty_i * w_usize + tx_i];
        let color_pixel = if texel == TRANSPARENT_TEXEL {
            if blend_shade {
                params.tri_color
            } else {
                continue;
            }
        } else if sin_modular {
            texel
        } else {
            modulate_color(params.tri_color, texel)
        };

        let escrito = if mezcla {
            tile.blend_pixel_idx_contado(pixel_idx, d, color_pixel, params.tri_alpha)
        } else {
            tile.draw_pixel_idx_contado(pixel_idx, d, color_pixel)
        };
        written += u32::from(escrito);
    }
    *step = [z_q15, u_act, v_act];
    written
}

/// Camino genérico IEEE-754 para pruebas sintéticas y cortes de ablación sin tabla `TextureDef`
/// (`tex_defs.is_none()`). Al vivir fuera de `rasterize_con_texturas_tmem`, elimina las 8 llamadas
/// a `__divsf3` del kernel caliente `.rwtext` del ESP32-S3 conservando exactitud bit a bit en los
/// bancos históricos (`Escena::muro`, `CORTE`).
#[inline(never)]
#[cold]
#[allow(clippy::too_many_arguments)]
fn rasterize_sin_tex_defs<const CORTE: u8>(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
    atlas: Option<&rm64_assets::TextureAtlas>,
    uv: Option<&crate::binning::TriUv>,
    row_opaque: &mut [u8; TILE_HEIGHT],
    row_max_z: &mut [u16; TILE_HEIGHT],
) -> RasterStats {
    use crate::{fmax, fmin};
    let mezcla = rm64_assets::Layer::COUNT > 0 && capa_mezcla(tri.layer);
    let ox = tile_x as f32;
    let oy = tile_y as f32;
    let (x0, y0, z0) = (tri.v0[0] - ox, tri.v0[1] - oy, tri.v0[2]);
    let (mut x1, mut y1, mut z1) = (tri.v1[0] - ox, tri.v1[1] - oy, tri.v1[2]);
    let (mut x2, mut y2, mut z2) = (tri.v2[0] - ox, tri.v2[1] - oy, tri.v2[2]);

    if CORTE == corte::ENTRADA {
        let u00 = uv.map_or(0, |u| u[0][0]);
        return corta(
            x0 + y0 + z0 + x1 + y1 + z1 + x2 + y2 + z2 + f32::from(mezcla) + f32::from(u00),
        );
    }
    let mut area = edge(x0, y0, x1, y1, x2, y2);
    if area == 0.0 {
        return RasterStats::default();
    }
    let swapped_12 = area < 0.0;
    if swapped_12 {
        core::mem::swap(&mut x1, &mut x2);
        core::mem::swap(&mut y1, &mut y2);
        core::mem::swap(&mut z1, &mut z2);
        area = -area;
    }
    if CORTE == corte::AREA {
        let u00 = uv.map_or(0, |u| u[0][0]);
        return corta(area + x1 + y1 + z1 + x2 + y2 + z2 + f32::from(u00));
    }
    const LO_BIAS: f32 = 0.4999;
    const HI_BIAS: f32 = 0.5001;
    let raw_max_x = fmax(fmax(x0, x1), x2);
    let raw_max_y = fmax(fmax(y0, y1), y2);
    let raw_min_x = fmin(fmin(x0, x1), x2);
    let raw_min_y = fmin(fmin(y0, y1), y2);
    if CORTE == corte::TODO {
        if raw_max_x < LO_BIAS || raw_max_y < LO_BIAS {
            return RasterStats::default();
        }
        let px_min_x = fmax(raw_min_x + LO_BIAS, 0.0) as usize;
        let px_max_x = ((raw_max_x + HI_BIAS) as usize).min(TILE_WIDTH);
        let px_min_y = fmax(raw_min_y + LO_BIAS, 0.0) as usize;
        let px_max_y = ((raw_max_y + HI_BIAS) as usize).min(TILE_HEIGHT);
        if px_min_x >= px_max_x || px_min_y >= px_max_y {
            return RasterStats::default();
        }
    }
    let min_x = fmax(raw_min_x, 0.0) as usize;
    let min_y = fmax(raw_min_y, 0.0) as usize;
    let max_x = (fmax(raw_max_x, 0.0) as usize + 1).min(TILE_WIDTH);
    let max_y = (fmax(raw_max_y, 0.0) as usize + 1).min(TILE_HEIGHT);
    if min_x >= max_x || min_y >= max_y {
        return RasterStats::default();
    }
    if CORTE == corte::CAJA {
        return corta((min_x + min_y + max_x + max_y) as f32);
    }
    let min_z_f = fmin(fmin(z0, z1), z2);
    let min_z_u16 = a_profundidad(min_z_f);
    if tile.should_cull_early_z(min_z_u16) {
        tile.culled_early_z += 1;
        return RasterStats::default();
    }
    if tile.enable_early_z && !mezcla && CORTE == corte::TODO {
        let mut banda_opaca = true;
        let mut techo_banda = 0_u16;
        for y in min_y..max_y {
            if row_opaque[y] < TILE_WIDTH as u8 {
                banda_opaca = false;
                break;
            }
            techo_banda = techo_banda.max(row_max_z[y]);
        }
        if banda_opaca && min_z_u16 > techo_banda {
            tile.culled_early_z += 1;
            return RasterStats::default();
        }
    }
    if CORTE == corte::EARLY_Z {
        return corta(min_z_f + f32::from(min_z_u16));
    }

    let raw_uvs = uv.copied().unwrap_or(crate::binning::SIN_UV);
    let tiene_uv = uv.is_some()
        && (raw_uvs[0][0]
            | raw_uvs[0][1]
            | raw_uvs[1][0]
            | raw_uvs[1][1]
            | raw_uvs[2][0]
            | raw_uvs[2][1])
            != 0;
    let (a12, b12) = (y1 - y2, x2 - x1);
    let (a20, b20) = (y2 - y0, x0 - x2);
    let (a01, b01) = (y0 - y1, x1 - x0);
    let s12 = arista_superior_o_izquierda(y1, y2, x2, x1);
    let s20 = arista_superior_o_izquierda(y2, y0, x0, x2);
    let s01 = arista_superior_o_izquierda(y0, y1, x1, x0);
    let px = min_x as f32 + 0.5;
    let py = min_y as f32 + 0.5;
    let mut w12_fila = edge(x1, y1, x2, y2, px, py);
    let mut w20_fila = edge(x2, y2, x0, y0, px, py);
    let mut w01_fila = edge(x0, y0, x1, y1, px, py);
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

    let (inv12, inv20, inv01) = (si_no_cero(a12), si_no_cero(a20), si_no_cero(a01));
    let ancho = max_x - min_x;
    let (
        mut uz0,
        mut uz1,
        mut uz2,
        mut vz0,
        mut vz1,
        mut vz2,
        mut iz0,
        mut iz1,
        mut iz2,
        mut d_uz,
        mut d_vz,
        mut d_iz,
    ) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    if tiene_uv {
        let mut uv_f32 = [
            [f32::from(raw_uvs[0][0]), f32::from(raw_uvs[0][1])],
            [f32::from(raw_uvs[1][0]), f32::from(raw_uvs[1][1])],
            [f32::from(raw_uvs[2][0]), f32::from(raw_uvs[2][1])],
        ];
        if swapped_12 {
            uv_f32.swap(1, 2);
        }
        let inv_z0 = if z0 != 0.0 { 1.0 / z0 } else { 1.0 };
        let inv_z1 = if z1 != 0.0 { 1.0 / z1 } else { 1.0 };
        let inv_z2 = if z2 != 0.0 { 1.0 / z2 } else { 1.0 };
        uz0 = uv_f32[0][0] * inv_z0 * inv_area;
        uz1 = uv_f32[1][0] * inv_z1 * inv_area;
        uz2 = uv_f32[2][0] * inv_z2 * inv_area;
        vz0 = uv_f32[0][1] * inv_z0 * inv_area;
        vz1 = uv_f32[1][1] * inv_z1 * inv_area;
        vz2 = uv_f32[2][1] * inv_z2 * inv_area;
        iz0 = inv_z0 * inv_area;
        iz1 = inv_z1 * inv_area;
        iz2 = inv_z2 * inv_area;
        d_uz = a12 * uz0 + a20 * uz1 + a01 * uz2;
        d_vz = a12 * vz0 + a20 * vz1 + a01 * vz2;
        d_iz = a12 * iz0 + a20 * iz1 + a01 * iz2;
    }

    let mut covered = 0_u32;
    let mut written = 0_u32;
    let mut resumen = 0.0_f32;
    for y in min_y..max_y {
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
            let paso = lo as f32;
            let mut w12 = w12_fila + a12 * paso;
            let mut w20 = w20_fila + a20 * paso;
            let mut w01 = w01_fila + a01 * paso;
            let row_offset = y * TILE_WIDTH;
            covered += (hi - lo) as u32;
            if CORTE == corte::LINEAS || CORTE == corte::LINEAS_SIN_SUELO {
                resumen += w12 + w20 + w01;
                w12_fila += b12;
                w20_fila += b20;
                w01_fila += b01;
                continue;
            }
            if tiene_uv {
                let mut uz = w12 * uz0 + w20 * uz1 + w01 * uz2;
                let mut vz = w12 * vz0 + w20 * vz1 + w01 * vz2;
                let mut iz = w12 * iz0 + w20 * iz1 + w01 * iz2;
                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let d = a_profundidad(w12 * za + w20 * zb + w01 * zc);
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
                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let d = a_profundidad(w12 * za + w20 * zb + w01 * zc);
                    written +=
                        u32::from(tile.blend_pixel_idx_contado(pixel_idx, d, tri.color, tri.alpha));
                    w12 += a12;
                    w20 += a20;
                    w01 += a01;
                }
            } else {
                for px in (min_x + lo)..(min_x + hi) {
                    let pixel_idx = row_offset + px;
                    let d = a_profundidad(w12 * za + w20 * zb + w01 * zc);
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
    let mut row_opaque = [0_u8; TILE_HEIGHT];
    let mut row_max_z = [0_u16; TILE_HEIGHT];
    rasterize_con_texturas_fila::<CORTE>(
        tile,
        tri,
        tile_x,
        tile_y,
        atlas,
        tex_defs,
        uv,
        &mut row_opaque,
        &mut row_max_z,
    )
}

/// Igual que [`rasterize_con_texturas`], reutilizando techos de Early-Z por fila dentro del tile.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_con_texturas_fila<const CORTE: u8>(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
    atlas: Option<&rm64_assets::TextureAtlas>,
    tex_defs: Option<&[rm64_assets::TextureDef]>,
    uv: Option<&crate::binning::TriUv>,
    row_opaque: &mut [u8; TILE_HEIGHT],
    row_max_z: &mut [u16; TILE_HEIGHT],
) -> RasterStats {
    rasterize_con_texturas_tmem::<CORTE>(
        tile, tri, tile_x, tile_y, atlas, tex_defs, uv, row_opaque, row_max_z, None,
    )
}

/// Igual que [`rasterize_con_texturas_fila`], aprovechando una caché `TMEM` (`4 KiB` en SRAM de 1
/// ciclo) privada del núcleo para evitar lecturas dispersas sobre PSRAM Octal.
#[cfg_attr(
    target_arch = "xtensa",
    unsafe(link_section = ".rwtext"),
    inline(never)
)]
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn rasterize_con_texturas_tmem<const CORTE: u8>(
    tile: &mut TileBuffer,
    tri: &ScreenTriangle,
    tile_x: usize,
    tile_y: usize,
    atlas: Option<&rm64_assets::TextureAtlas>,
    tex_defs: Option<&[rm64_assets::TextureDef]>,
    uv: Option<&crate::binning::TriUv>,
    row_opaque: &mut [u8; TILE_HEIGHT],
    row_max_z: &mut [u16; TILE_HEIGHT],
    tmem: Option<&mut crate::software::TmemCache>,
) -> RasterStats {
    use crate::{fclamp, fmax, fmin};
    let Some(defs) = tex_defs else {
        return rasterize_sin_tex_defs::<CORTE>(
            tile, tri, tile_x, tile_y, atlas, uv, row_opaque, row_max_z,
        );
    };
    let mezcla = rm64_assets::Layer::COUNT > 0 && capa_mezcla(tri.layer);

    let ox = tile_x as f32;
    let oy = tile_y as f32;

    let (x0, y0, z0) = (tri.v0[0] - ox, tri.v0[1] - oy, tri.v0[2]);
    let (mut x1, mut y1, mut z1) = (tri.v1[0] - ox, tri.v1[1] - oy, tri.v1[2]);
    let (mut x2, mut y2, mut z2) = (tri.v2[0] - ox, tri.v2[1] - oy, tri.v2[2]);

    if CORTE == corte::ENTRADA {
        let u00 = uv.map_or(0, |u| u[0][0]);
        return corta(
            x0 + y0 + z0 + x1 + y1 + z1 + x2 + y2 + z2 + f32::from(mezcla) + f32::from(u00),
        );
    }

    let mut area = edge(x0, y0, x1, y1, x2, y2);
    if area == 0.0 {
        return RasterStats::default();
    }

    let swapped_12 = area < 0.0;
    if swapped_12 {
        core::mem::swap(&mut x1, &mut x2);
        core::mem::swap(&mut y1, &mut y2);
        core::mem::swap(&mut z1, &mut z2);
        area = -area;
    }

    if CORTE == corte::AREA {
        let u00 = uv.map_or(0, |u| u[0][0]);
        return corta(area + x1 + y1 + z1 + x2 + y2 + z2 + f32::from(u00));
    }

    // En `corte::TODO` descartamos en ~20 ciclos las astillas subpíxel que no alcanzan ningún
    // centro `(ix + 0.5, iy + 0.5)` del tile antes de `Early-Z`, `1/area`, recíprocos y `TMEM`, y
    // ajustamos los topes `max_x`/`max_y` sin desplazar el origen `(min_x + 0.5, min_y + 0.5)`.
    let raw_max_x = fmax(fmax(x0, x1), x2);
    let raw_max_y = fmax(fmax(y0, y1), y2);
    let raw_min_x = fmin(fmin(x0, x1), x2);
    let raw_min_y = fmin(fmin(y0, y1), y2);
    let (min_x, mut min_y, max_x, mut max_y) = if CORTE == corte::TODO {
        const LO_BIAS: f32 = 0.4999;
        const HI_BIAS: f32 = 0.5001;
        if raw_max_x < LO_BIAS || raw_max_y < LO_BIAS {
            return RasterStats::default();
        }
        let px_min_x = fmax(raw_min_x + LO_BIAS, 0.0) as usize;
        let px_max_x = ((raw_max_x + HI_BIAS) as usize).min(TILE_WIDTH);
        let px_min_y = fmax(raw_min_y + LO_BIAS, 0.0) as usize;
        let px_max_y = ((raw_max_y + HI_BIAS) as usize).min(TILE_HEIGHT);
        if px_min_x >= px_max_x || px_min_y >= px_max_y {
            return RasterStats::default();
        }
        (
            fmax(raw_min_x, 0.0) as usize,
            fmax(raw_min_y, 0.0) as usize,
            px_max_x,
            px_max_y,
        )
    } else {
        (
            fmax(raw_min_x, 0.0) as usize,
            fmax(raw_min_y, 0.0) as usize,
            (fmax(raw_max_x, 0.0) as usize + 1).min(TILE_WIDTH),
            (fmax(raw_max_y, 0.0) as usize + 1).min(TILE_HEIGHT),
        )
    };

    if min_x >= max_x || min_y >= max_y {
        return RasterStats::default();
    }

    if CORTE == corte::CAJA {
        return corta((min_x + min_y + max_x + max_y) as f32);
    }

    let min_z_f = fmin(fmin(z0, z1), z2);
    let min_z_u16 = a_profundidad(min_z_f);
    if tile.should_cull_early_z(min_z_u16) {
        tile.culled_early_z += 1;
        return RasterStats::default();
    }

    // Rechazo Early-Z por banda de filas del triángulo ANTES del setup de aristas, divisiones y TMEM:
    // si todas las filas `min_y..max_y` de la caja del triángulo ya están 100 % cubiertas por
    // geometría opaca más cercana (`min_z_u16 > max row_max_z[y]`), el triángulo entero es invisible.
    if tile.enable_early_z && !mezcla && CORTE == corte::TODO {
        let mut banda_opaca = true;
        let mut techo_banda = 0_u16;
        for y in min_y..max_y {
            if row_opaque[y] < TILE_WIDTH as u8 {
                banda_opaca = false;
                break;
            }
            techo_banda = techo_banda.max(row_max_z[y]);
        }
        if banda_opaca && min_z_u16 > techo_banda {
            tile.culled_early_z += 1;
            return RasterStats::default();
        }
    }

    if CORTE == corte::EARLY_Z {
        return corta(min_z_f + f32::from(min_z_u16));
    }

    let raw_uvs = uv.copied().unwrap_or(crate::binning::SIN_UV);
    let uv_no_cero = (raw_uvs[0][0]
        | raw_uvs[0][1]
        | raw_uvs[1][0]
        | raw_uvs[1][1]
        | raw_uvs[2][0]
        | raw_uvs[2][1])
        != 0;
    let posible_uv = uv.is_some() && uv_no_cero;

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

    let usar_plano_iram = true;
    let inv_area = crate::software::fast_rcp_signed_f32(area);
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

    let mut covered = 0_u32;
    let mut written = 0_u32;

    let (inv12, inv20, inv01) = (
        si_no_cero_rapido(a12),
        si_no_cero_rapido(a20),
        si_no_cero_rapido(a01),
    );

    let ancho = max_x - min_x;
    let dz_q15 = fclamp((a12 * za + a20 * zb + a01 * zc) * 32_768.0, -1.0e9, 1.0e9) as i32;

    // La decodificación de UV, `TextureDef`, las 27 multiplicaciones de perspectiva y `TMEM`
    // se difieren hasta el primer tramo que sobrevive tanto a `lo < hi` como a Early-Z por tramo.
    let mut uv_preparado = !posible_uv;
    let mut tiene_uv = false;
    let (
        mut uz0,
        mut uz1,
        mut uz2,
        mut vz0,
        mut vz1,
        mut vz2,
        mut iz0,
        mut iz1,
        mut iz2,
        mut d_uz,
        mut d_vz,
        mut d_iz,
    ) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let mut tex_n64_prep = None;
    let mut texels_tmem_resueltos: Option<&[u16]> = None;
    let mut tmem_slot = tmem;
    let usar_early_z_fila = tile.enable_early_z && !mezcla && CORTE == corte::TODO;

    // Paso entero Q16.16 de intersecciones X por arista (incluyendo aristas horizontales `a == 0`
    // pre-recortadas en `[min_y, max_y)`, lo que incorpora al 100 % de los billboards de árboles,
    // monedas, Bob-ombs y botones 3D): sustituye `3 × recorta()` + `3 × suelo()` (~240 ciclos
    // FPU/línea) por 12 instrucciones enteras (~15 ciclos/línea) con sesgo exacto top-left `-1`.
    if usar_plano_iram && CORTE == corte::TODO && (a12 == 0.0 || a20 == 0.0 || a01 == 0.0) {
        for &(a_h, b_h, s_h, which) in &[
            (a12, b12, s12, 0_u8),
            (a20, b20, s20, 1_u8),
            (a01, b01, s01, 2_u8),
        ] {
            if a_h != 0.0 {
                continue;
            }
            while min_y < max_y {
                let w_cur = match which {
                    0 => w12_fila,
                    1 => w20_fila,
                    _ => w01_fila,
                };
                if dentro(w_cur, s_h) {
                    break;
                }
                min_y += 1;
                w12_fila += b12;
                w20_fila += b20;
                w01_fila += b01;
            }
            while max_y > min_y {
                let dy = (max_y - 1 - min_y) as f32;
                let w_end = match which {
                    0 => w12_fila + dy * b_h,
                    1 => w20_fila + dy * b_h,
                    _ => w01_fila + dy * b_h,
                };
                if dentro(w_end, s_h) {
                    break;
                }
                max_y -= 1;
            }
        }
        if min_y >= max_y {
            return RasterStats::default();
        }
    }

    let a_q16_piso = |v: f32| -> i32 { ((v + 16_384.0) * 65_536.0) as i32 - (16_384 << 16) };
    let prep_arista_q16 =
        |a_e: f32, b_e: f32, w_e: f32, inv_e: f32, s_e: bool| -> Option<(bool, i32, i32)> {
            if a_e == 0.0 {
                return Some((true, -65_536, 0));
            }
            let t0 = -w_e * inv_e;
            let dt = -b_e * inv_e;
            if t0.abs() <= 4096.0 && dt.abs() <= 512.0 {
                let bias = if (a_e > 0.0 && s_e) || (a_e < 0.0 && !s_e) {
                    -1
                } else {
                    0
                };
                Some((a_e > 0.0, a_q16_piso(t0).wrapping_add(bias), a_q16_piso(dt)))
            } else {
                None
            }
        };
    let (
        mut aristas_q16,
        mut izq12,
        mut t12_q16,
        mut dt12_q16,
        mut izq20,
        mut t20_q16,
        mut dt20_q16,
        mut izq01,
        mut t01_q16,
        mut dt01_q16,
    ) = (
        false,
        a12 > 0.0,
        0_i32,
        0_i32,
        a20 > 0.0,
        0_i32,
        0_i32,
        a01 > 0.0,
        0_i32,
        0_i32,
    );
    if usar_plano_iram && CORTE == corte::TODO {
        if let (Some(e12), Some(e20), Some(e01)) = (
            prep_arista_q16(a12, b12, w12_fila, inv12, s12),
            prep_arista_q16(a20, b20, w20_fila, inv20, s20),
            prep_arista_q16(a01, b01, w01_fila, inv01, s01),
        ) {
            aristas_q16 = true;
            (izq12, t12_q16, dt12_q16) = e12;
            (izq20, t20_q16, dt20_q16) = e20;
            (izq01, t01_q16, dt01_q16) = e01;
        }
    }
    let ancho_i32 = ancho as i32;

    // Vía rápida 100 % entera (0 instrucciones FPU por línea) para triángulos opacos de color
    // plano (Logo 3D, cabeza de Goddard, botones 3D de File Select, extremidades de Mario/actores).
    if aristas_q16 && !posible_uv && !mezcla {
        let mut z_fila_q15 = (fclamp(w12_fila * za + w20_fila * zb + w01_fila * zc, 0.0, 65_534.0)
            * 32_768.0) as i32;
        let dz_dy_q15 = fclamp((b12 * za + b20 * zb + b01 * zc) * 32_768.0, -1.0e9, 1.0e9) as i32;
        for y in min_y..max_y {
            if !(usar_early_z_fila && row_opaque[y] >= TILE_WIDTH as u8 && min_z_u16 > row_max_z[y])
            {
                let k12 = (t12_q16 >> 16) + 1;
                let k20 = (t20_q16 >> 16) + 1;
                let k01 = (t01_q16 >> 16) + 1;
                let mut lo_i = 0_i32;
                let mut hi_i = ancho_i32;
                if izq12 {
                    lo_i = lo_i.max(k12);
                } else {
                    hi_i = hi_i.min(k12);
                }
                if izq20 {
                    lo_i = lo_i.max(k20);
                } else {
                    hi_i = hi_i.min(k20);
                }
                if izq01 {
                    lo_i = lo_i.max(k01);
                } else {
                    hi_i = hi_i.min(k01);
                }
                let lo_c = lo_i.min(ancho_i32);
                let hi_c = hi_i.max(0);
                if lo_c < hi_c {
                    let span_len = (hi_c - lo_c) as usize;
                    covered += span_len as u32;
                    let z_span = z_fila_q15.wrapping_add(lo_c.wrapping_mul(dz_q15));
                    let ocluido = usar_early_z_fila && row_opaque[y] >= TILE_WIDTH as u8 && {
                        let z_end =
                            z_span.saturating_add(dz_q15.saturating_mul((span_len - 1) as i32));
                        ((z_span.min(z_end).max(0) >> 15) as u16) > row_max_z[y]
                    };
                    if !ocluido {
                        written += pintar_tramo_plano(
                            tile,
                            y * TILE_WIDTH + min_x + (lo_c as usize),
                            span_len,
                            z_span,
                            dz_q15,
                            tri.color,
                            tri.alpha,
                            false,
                            &mut row_opaque[y],
                            &mut row_max_z[y],
                        );
                    }
                }
            }
            t12_q16 = t12_q16.wrapping_add(dt12_q16);
            t20_q16 = t20_q16.wrapping_add(dt20_q16);
            t01_q16 = t01_q16.wrapping_add(dt01_q16);
            z_fila_q15 = z_fila_q15.wrapping_add(dz_dy_q15);
        }
        return RasterStats {
            covered: covered as usize,
            written: written as usize,
        };
    }

    let max_z_f = fmax(fmax(z0, z1), z2);
    let tri_afin_global = (max_z_f - min_z_f) <= (32_704.0 - min_z_f) * 0.08;

    // Solo lo toca el corte de líneas; en el resto es código muerto que el monomorfizado borra.
    let mut resumen = 0.0_f32;

    for y in min_y..max_y {
        if usar_early_z_fila && row_opaque[y] >= TILE_WIDTH as u8 && min_z_u16 > row_max_z[y] {
            if aristas_q16 {
                t12_q16 = t12_q16.wrapping_add(dt12_q16);
                t20_q16 = t20_q16.wrapping_add(dt20_q16);
                t01_q16 = t01_q16.wrapping_add(dt01_q16);
            }
            w12_fila += b12;
            w20_fila += b20;
            w01_fila += b01;
            continue;
        }

        let (lo, hi) = if aristas_q16 {
            let k12 = (t12_q16 >> 16) + 1;
            let k20 = (t20_q16 >> 16) + 1;
            let k01 = (t01_q16 >> 16) + 1;
            t12_q16 = t12_q16.wrapping_add(dt12_q16);
            t20_q16 = t20_q16.wrapping_add(dt20_q16);
            t01_q16 = t01_q16.wrapping_add(dt01_q16);

            let mut lo_i = 0_i32;
            let mut hi_i = ancho_i32;
            if izq12 {
                lo_i = lo_i.max(k12);
            } else {
                hi_i = hi_i.min(k12);
            }
            if izq20 {
                lo_i = lo_i.max(k20);
            } else {
                hi_i = hi_i.min(k20);
            }
            if izq01 {
                lo_i = lo_i.max(k01);
            } else {
                hi_i = hi_i.min(k01);
            }
            (lo_i.min(ancho_i32) as usize, hi_i.max(0) as usize)
        } else {
            let (mut lo_f, mut hi_f) = (0usize, ancho);
            let con_suelo = CORTE != corte::LINEAS_SIN_SUELO;
            recorta(
                &mut lo_f, &mut hi_f, w12_fila, a12, inv12, s12, ancho, con_suelo,
            );
            recorta(
                &mut lo_f, &mut hi_f, w20_fila, a20, inv20, s20, ancho, con_suelo,
            );
            recorta(
                &mut lo_f, &mut hi_f, w01_fila, a01, inv01, s01, ancho, con_suelo,
            );
            (lo_f, hi_f)
        };

        if lo < hi {
            let paso = lo as f32;
            let w12 = w12_fila + a12 * paso;
            let w20 = w20_fila + a20 * paso;
            let w01 = w01_fila + a01 * paso;

            let row_offset = y * TILE_WIDTH;
            let span_len = hi - lo;
            covered += span_len as u32;

            if CORTE == corte::LINEAS || CORTE == corte::LINEAS_SIN_SUELO {
                resumen += w12 + w20 + w01;
                w12_fila += b12;
                w20_fila += b20;
                w01_fila += b01;
                continue;
            }

            // Rechazo Early-Z exacto por tramo `[lo..hi)` ANTES de decodificar UV/TextureDef/TMEM.
            let mut z_q15 = 0_i32;
            if usar_plano_iram {
                let z0_span = fclamp(w12 * za + w20 * zb + w01 * zc, 0.0, 65_534.0);
                z_q15 = (z0_span * 32_768.0) as i32;
                if tile.enable_early_z && !mezcla && row_opaque[y] >= TILE_WIDTH as u8 {
                    let z_end_q15 = z_q15
                        .saturating_add(dz_q15.saturating_mul(span_len.saturating_sub(1) as i32));
                    let min_span_d = (z_q15.min(z_end_q15).max(0) >> 15) as u16;
                    if min_span_d > row_max_z[y] {
                        w12_fila += b12;
                        w20_fila += b20;
                        w01_fila += b01;
                        continue;
                    }
                }
            }

            if !uv_preparado {
                uv_preparado = true;
                let (mut uv_f32, tex_id_opt) = crate::binning::unpack_tri_uv(&raw_uvs);
                if swapped_12 {
                    uv_f32.swap(1, 2);
                }
                let tex_n64_raw: Option<(u16, rm64_assets::TextureDef, &[u16])> =
                    match (atlas, tex_id_opt) {
                        (Some(a), Some(id)) => defs
                            .get(id as usize)
                            .copied()
                            .and_then(|d| a.texels(&d).map(|px| (id, d, px))),
                        _ => None,
                    };
                tiene_uv = tex_n64_raw.is_some();
                if let Some((tex_id, def, texels_src)) = tex_n64_raw {
                    use rm64_assets::tex_flags;
                    let w = i32::from(def.width);
                    let h = i32::from(def.height);
                    let pot_w = w > 0 && (w & (w - 1)) == 0 && w <= 128;
                    let pot_h = h > 0 && (h & (h - 1)) == 0 && h <= 128;
                    let clamp_s = (def.flags & tex_flags::CLAMP_S) != 0;
                    let clamp_t = (def.flags & tex_flags::CLAMP_T) != 0;
                    let mirror_s = (def.flags & tex_flags::MIRROR_S) != 0;
                    let mirror_t = (def.flags & tex_flags::MIRROR_T) != 0;
                    let decal = (def.flags & tex_flags::DECAL) != 0;
                    let blend_shade = (def.flags & tex_flags::BLEND_SHADE) != 0;
                    let sin_modular = decal || blend_shade;
                    let mut pot_flags = 0_u8;
                    if clamp_s {
                        pot_flags |= POT_CLAMP_S;
                    }
                    if clamp_t {
                        pot_flags |= POT_CLAMP_T;
                    }
                    if mirror_s {
                        pot_flags |= POT_MIRROR_S;
                    }
                    if mirror_t {
                        pot_flags |= POT_MIRROR_T;
                    }
                    if blend_shade {
                        pot_flags |= POT_BLEND_SHADE;
                    }
                    if sin_modular {
                        pot_flags |= POT_SIN_MODULAR;
                    }
                    if mezcla {
                        pot_flags |= POT_MEZCLA;
                    }
                    let w_log2 = (w.max(1) as u32).trailing_zeros() as u8;
                    let h_log2 = (h.max(1) as u32).trailing_zeros() as u8;
                    let pot_rapido = pot_w && pot_h && w <= 64 && h <= 64;

                    // Vía rápida 100 % entera para triángulos POT texturados afines (`> 80 %` de
                    // los triángulos del mundo: árboles, actores, muros, montañas, Mario): cero
                    // operaciones FPU, cero recíprocos Newton-Raphson y cero `div_tramo_q16` por línea.
                    if aristas_q16 && pot_rapido && tri_afin_global {
                        let cache_worthy = ancho * (max_y - min_y) >= 96;
                        let texels = match tmem_slot.take() {
                            Some(tm) => tm.fetch_gated(tex_id, texels_src, cache_worthy),
                            None => texels_src,
                        };
                        let (ua, ub, uc) = (
                            uv_f32[0][0] * inv_area,
                            uv_f32[1][0] * inv_area,
                            uv_f32[2][0] * inv_area,
                        );
                        let (va, vb, vc) = (
                            uv_f32[0][1] * inv_area,
                            uv_f32[1][1] * inv_area,
                            uv_f32[2][1] * inv_area,
                        );
                        let mut u_fila_q16 = fclamp(
                            (w12_fila * ua + w20_fila * ub + w01_fila * uc) * 65_536.0,
                            -1.0e9,
                            1.0e9,
                        ) as i32;
                        let mut v_fila_q16 = fclamp(
                            (w12_fila * va + w20_fila * vb + w01_fila * vc) * 65_536.0,
                            -1.0e9,
                            1.0e9,
                        ) as i32;
                        let du_dx_q16 =
                            fclamp((a12 * ua + a20 * ub + a01 * uc) * 65_536.0, -1.0e9, 1.0e9)
                                as i32;
                        let dv_dx_q16 =
                            fclamp((a12 * va + a20 * vb + a01 * vc) * 65_536.0, -1.0e9, 1.0e9)
                                as i32;
                        let du_dy_q16 =
                            fclamp((b12 * ua + b20 * ub + b01 * uc) * 65_536.0, -1.0e9, 1.0e9)
                                as i32;
                        let dv_dy_q16 =
                            fclamp((b12 * va + b20 * vb + b01 * vc) * 65_536.0, -1.0e9, 1.0e9)
                                as i32;
                        let mut z_fila_q15 =
                            (fclamp(w12_fila * za + w20_fila * zb + w01_fila * zc, 0.0, 65_534.0)
                                * 32_768.0) as i32;
                        let dz_dy_q15 =
                            fclamp((b12 * za + b20 * zb + b01 * zc) * 32_768.0, -1.0e9, 1.0e9)
                                as i32;

                        let lo_i0 = lo as i32;
                        let mut p_afin = TramoPotParams {
                            inicio: row_offset + min_x + lo,
                            tramo: span_len,
                            w_log2,
                            h_log2,
                            tri_color: tri.color,
                            tri_alpha: tri.alpha,
                            flags: pot_flags,
                            dz_q15,
                            du_q16: du_dx_q16,
                            dv_q16: dv_dx_q16,
                        };
                        let mut step0 = [
                            z_q15,
                            u_fila_q16.wrapping_add(lo_i0.wrapping_mul(du_dx_q16)),
                            v_fila_q16.wrapping_add(lo_i0.wrapping_mul(dv_dx_q16)),
                        ];
                        written += pintar_tramo_pot_rapido(
                            tile,
                            texels,
                            &p_afin,
                            &mut step0,
                            &mut row_opaque[y],
                            &mut row_max_z[y],
                        );
                        z_fila_q15 = z_fila_q15.wrapping_add(dz_dy_q15);
                        u_fila_q16 = u_fila_q16.wrapping_add(du_dy_q16);
                        v_fila_q16 = v_fila_q16.wrapping_add(dv_dy_q16);

                        for y2 in (y + 1)..max_y {
                            if !(usar_early_z_fila
                                && row_opaque[y2] >= TILE_WIDTH as u8
                                && min_z_u16 > row_max_z[y2])
                            {
                                let k12 = (t12_q16 >> 16) + 1;
                                let k20 = (t20_q16 >> 16) + 1;
                                let k01 = (t01_q16 >> 16) + 1;
                                let mut lo_i = 0_i32;
                                let mut hi_i = ancho_i32;
                                if izq12 {
                                    lo_i = lo_i.max(k12);
                                } else {
                                    hi_i = hi_i.min(k12);
                                }
                                if izq20 {
                                    lo_i = lo_i.max(k20);
                                } else {
                                    hi_i = hi_i.min(k20);
                                }
                                if izq01 {
                                    lo_i = lo_i.max(k01);
                                } else {
                                    hi_i = hi_i.min(k01);
                                }
                                let lo_c = lo_i.min(ancho_i32);
                                let hi_c = hi_i.max(0);
                                if lo_c < hi_c {
                                    let sl = (hi_c - lo_c) as usize;
                                    covered += sl as u32;
                                    let z_sp = z_fila_q15.wrapping_add(lo_c.wrapping_mul(dz_q15));
                                    let ocluido = usar_early_z_fila
                                        && row_opaque[y2] >= TILE_WIDTH as u8
                                        && {
                                            let z_end = z_sp.saturating_add(
                                                dz_q15.saturating_mul((sl - 1) as i32),
                                            );
                                            ((z_sp.min(z_end).max(0) >> 15) as u16) > row_max_z[y2]
                                        };
                                    if !ocluido {
                                        p_afin.inicio = y2 * TILE_WIDTH + min_x + (lo_c as usize);
                                        p_afin.tramo = sl;
                                        let mut st = [
                                            z_sp,
                                            u_fila_q16.wrapping_add(lo_c.wrapping_mul(du_dx_q16)),
                                            v_fila_q16.wrapping_add(lo_c.wrapping_mul(dv_dx_q16)),
                                        ];
                                        written += pintar_tramo_pot_rapido(
                                            tile,
                                            texels,
                                            &p_afin,
                                            &mut st,
                                            &mut row_opaque[y2],
                                            &mut row_max_z[y2],
                                        );
                                    }
                                }
                            }
                            t12_q16 = t12_q16.wrapping_add(dt12_q16);
                            t20_q16 = t20_q16.wrapping_add(dt20_q16);
                            t01_q16 = t01_q16.wrapping_add(dt01_q16);
                            z_fila_q15 = z_fila_q15.wrapping_add(dz_dy_q15);
                            u_fila_q16 = u_fila_q16.wrapping_add(du_dy_q16);
                            v_fila_q16 = v_fila_q16.wrapping_add(dv_dy_q16);
                        }

                        return RasterStats {
                            covered: covered as usize,
                            written: written as usize,
                        };
                    }

                    const INV_Z_MAX: f32 = 1.0 / 32_704.0;
                    let peso = |z: f32| fmax(1.0 - 0.995 * fclamp(z * INV_Z_MAX, 0.0, 1.0), 1e-4);
                    let (inv_z0, inv_z1, inv_z2) = (peso(z0), peso(z1), peso(z2));
                    uz0 = uv_f32[0][0] * inv_z0 * inv_area;
                    uz1 = uv_f32[1][0] * inv_z1 * inv_area;
                    uz2 = uv_f32[2][0] * inv_z2 * inv_area;
                    vz0 = uv_f32[0][1] * inv_z0 * inv_area;
                    vz1 = uv_f32[1][1] * inv_z1 * inv_area;
                    vz2 = uv_f32[2][1] * inv_z2 * inv_area;
                    iz0 = inv_z0 * inv_area;
                    iz1 = inv_z1 * inv_area;
                    iz2 = inv_z2 * inv_area;
                    d_uz = a12 * uz0 + a20 * uz1 + a01 * uz2;
                    d_vz = a12 * vz0 + a20 * vz1 + a01 * vz2;
                    d_iz = a12 * iz0 + a20 * iz1 + a01 * iz2;

                    // Vía rápida incremental para grandes polígonos de suelo/puente/carretera con
                    // perspectiva fuerte (`aristas_q16 && pot_rapido && !tri_afin_global`): avanza
                    // `z_fila_q15` en enteros y `(uz_fila, vz_fila, iz_fila)` con 3 sumas flotantes
                    // por línea, eliminando 13 multiplicaciones + 11 sumas + conversión Z por línea.
                    if aristas_q16 && pot_rapido {
                        let cache_worthy = ancho * (max_y - min_y) >= 96;
                        let texels = match tmem_slot.take() {
                            Some(tm) => tm.fetch_gated(tex_id, texels_src, cache_worthy),
                            None => texels_src,
                        };
                        let mut z_fila_q15 =
                            (fclamp(w12_fila * za + w20_fila * zb + w01_fila * zc, 0.0, 65_534.0)
                                * 32_768.0) as i32;
                        let dz_dy_q15 =
                            fclamp((b12 * za + b20 * zb + b01 * zc) * 32_768.0, -1.0e9, 1.0e9)
                                as i32;
                        let mut uz_fila = w12_fila * uz0 + w20_fila * uz1 + w01_fila * uz2;
                        let mut vz_fila = w12_fila * vz0 + w20_fila * vz1 + w01_fila * vz2;
                        let mut iz_fila = w12_fila * iz0 + w20_fila * iz1 + w01_fila * iz2;
                        let duz_dy = b12 * uz0 + b20 * uz1 + b01 * uz2;
                        let dvz_dy = b12 * vz0 + b20 * vz1 + b01 * vz2;
                        let diz_dy = b12 * iz0 + b20 * iz1 + b01 * iz2;

                        let mut params = TramoPotParams {
                            inicio: 0,
                            tramo: 0,
                            w_log2,
                            h_log2,
                            tri_color: tri.color,
                            tri_alpha: tri.alpha,
                            flags: pot_flags,
                            dz_q15,
                            du_q16: 0,
                            dv_q16: 0,
                        };

                        let mut pinta_fila_persp = |y_cur: usize,
                                                    lo_cur: usize,
                                                    hi_cur: usize,
                                                    mut z_cur: i32,
                                                    uz_f: f32,
                                                    vz_f: f32,
                                                    iz_f: f32,
                                                    tile_dst: &mut TileBuffer,
                                                    rop: &mut u8,
                                                    rmz: &mut u16|
                         -> u32 {
                            let sl = hi_cur - lo_cur;
                            let p_lo = lo_cur as f32;
                            let mut uz = uz_f + d_uz * p_lo;
                            let mut vz = vz_f + d_vz * p_lo;
                            let mut iz = iz_f + d_iz * p_lo;
                            let inv0 = crate::software::fast_rcp_uv_f32(fmax(iz, 1e-6));
                            let mut u_q16 = fclamp(uz * inv0 * 65_536.0, -1.0e9, 1.0e9) as i32;
                            let mut v_q16 = fclamp(vz * inv0 * 65_536.0, -1.0e9, 1.0e9) as i32;
                            let es_af = sl <= 32 || (d_iz * (sl as f32)).abs() <= iz.abs() * 0.12;
                            let row_off = y_cur * TILE_WIDTH;
                            let mut px_c = min_x + lo_cur;
                            let px_end = min_x + hi_cur;
                            let mut wr = 0_u32;
                            while px_c < px_end {
                                let rem = px_end - px_c;
                                let tr = if es_af { rem } else { rem.min(32) };
                                let (uz_s, vz_s, iz_s, u_f, v_f, du_q, dv_q) = if tr <= 1 {
                                    (uz + d_uz, vz + d_vz, iz + d_iz, u_q16, v_q16, 0, 0)
                                } else {
                                    let f_tr = tr as f32;
                                    let u1 = uz + d_uz * f_tr;
                                    let v1 = vz + d_vz * f_tr;
                                    let i1 = iz + d_iz * f_tr;
                                    let inv1 = crate::software::fast_rcp_uv_f32(fmax(i1, 1e-6));
                                    let uf = fclamp(u1 * inv1 * 65_536.0, -1.0e9, 1.0e9) as i32;
                                    let vf = fclamp(v1 * inv1 * 65_536.0, -1.0e9, 1.0e9) as i32;
                                    (
                                        u1,
                                        v1,
                                        i1,
                                        uf,
                                        vf,
                                        div_tramo_q16(uf - u_q16, tr),
                                        div_tramo_q16(vf - v_q16, tr),
                                    )
                                };
                                let mut st = [z_cur, u_q16, v_q16];
                                params.inicio = row_off + px_c;
                                params.tramo = tr;
                                params.du_q16 = du_q;
                                params.dv_q16 = dv_q;
                                wr += pintar_tramo_pot_rapido(
                                    tile_dst, texels, &params, &mut st, rop, rmz,
                                );
                                z_cur = st[0];
                                uz = uz_s;
                                vz = vz_s;
                                iz = iz_s;
                                u_q16 = u_f;
                                v_q16 = v_f;
                                px_c += tr;
                            }
                            wr
                        };

                        written += pinta_fila_persp(
                            y,
                            lo,
                            hi,
                            z_q15,
                            uz_fila,
                            vz_fila,
                            iz_fila,
                            tile,
                            &mut row_opaque[y],
                            &mut row_max_z[y],
                        );
                        z_fila_q15 = z_fila_q15.wrapping_add(dz_dy_q15);
                        uz_fila += duz_dy;
                        vz_fila += dvz_dy;
                        iz_fila += diz_dy;

                        for y2 in (y + 1)..max_y {
                            if !(usar_early_z_fila
                                && row_opaque[y2] >= TILE_WIDTH as u8
                                && min_z_u16 > row_max_z[y2])
                            {
                                let k12 = (t12_q16 >> 16) + 1;
                                let k20 = (t20_q16 >> 16) + 1;
                                let k01 = (t01_q16 >> 16) + 1;
                                let mut lo_i = 0_i32;
                                let mut hi_i = ancho_i32;
                                if izq12 {
                                    lo_i = lo_i.max(k12);
                                } else {
                                    hi_i = hi_i.min(k12);
                                }
                                if izq20 {
                                    lo_i = lo_i.max(k20);
                                } else {
                                    hi_i = hi_i.min(k20);
                                }
                                if izq01 {
                                    lo_i = lo_i.max(k01);
                                } else {
                                    hi_i = hi_i.min(k01);
                                }
                                let lo_c = lo_i.min(ancho_i32);
                                let hi_c = hi_i.max(0);
                                if lo_c < hi_c {
                                    let sl = (hi_c - lo_c) as usize;
                                    covered += sl as u32;
                                    let z_sp = z_fila_q15.wrapping_add(lo_c.wrapping_mul(dz_q15));
                                    let ocluido = usar_early_z_fila
                                        && row_opaque[y2] >= TILE_WIDTH as u8
                                        && {
                                            let z_end = z_sp.saturating_add(
                                                dz_q15.saturating_mul((sl - 1) as i32),
                                            );
                                            ((z_sp.min(z_end).max(0) >> 15) as u16) > row_max_z[y2]
                                        };
                                    if !ocluido {
                                        written += pinta_fila_persp(
                                            y2,
                                            lo_c as usize,
                                            hi_c as usize,
                                            z_sp,
                                            uz_fila,
                                            vz_fila,
                                            iz_fila,
                                            tile,
                                            &mut row_opaque[y2],
                                            &mut row_max_z[y2],
                                        );
                                    }
                                }
                            }
                            t12_q16 = t12_q16.wrapping_add(dt12_q16);
                            t20_q16 = t20_q16.wrapping_add(dt20_q16);
                            t01_q16 = t01_q16.wrapping_add(dt01_q16);
                            z_fila_q15 = z_fila_q15.wrapping_add(dz_dy_q15);
                            uz_fila += duz_dy;
                            vz_fila += dvz_dy;
                            iz_fila += diz_dy;
                        }

                        return RasterStats {
                            covered: covered as usize,
                            written: written as usize,
                        };
                    }

                    tex_n64_prep = Some((
                        tex_id,
                        texels_src,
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
                        w_log2,
                        h_log2,
                        pot_flags,
                        pot_rapido,
                    ));
                }
            }

            if let Some((
                tex_id,
                texels_src,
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
                w_log2,
                h_log2,
                pot_flags,
                pot_rapido,
            )) = tex_n64_prep
            {
                let texels = match texels_tmem_resueltos {
                    Some(s) => s,
                    None => {
                        let cache_worthy = ancho * (max_y - min_y) >= 96;
                        let s = match tmem_slot.take() {
                            Some(tm) => tm.fetch_gated(tex_id, texels_src, cache_worthy),
                            None => texels_src,
                        };
                        texels_tmem_resueltos = Some(s);
                        s
                    }
                };

                let mut uz = w12 * uz0 + w20 * uz1 + w01 * uz2;
                let mut vz = w12 * vz0 + w20 * vz1 + w01 * vz2;
                let mut iz = w12 * iz0 + w20 * iz1 + w01 * iz2;

                let inv0 = crate::software::fast_rcp_uv_f32(fmax(iz, 1e-6));
                let mut u_q16 = fclamp(uz * inv0 * 65_536.0, -1.0e9, 1.0e9) as i32;
                let mut v_q16 = fclamp(vz * inv0 * 65_536.0, -1.0e9, 1.0e9) as i32;

                let es_afin = span_len <= 32 || (d_iz * (span_len as f32)).abs() <= iz.abs() * 0.08;

                let mut px = min_x + lo;
                let px_fin = min_x + hi;
                while px < px_fin {
                    let rem = px_fin - px;
                    let tramo = if es_afin { rem } else { rem.min(32) };
                    let (uz_sig, vz_sig, iz_sig, u_fin, v_fin, du_q16, dv_q16) = if tramo <= 1 {
                        (uz + d_uz, vz + d_vz, iz + d_iz, u_q16, v_q16, 0, 0)
                    } else {
                        let f_tramo = tramo as f32;
                        let uz_s = uz + d_uz * f_tramo;
                        let vz_s = vz + d_vz * f_tramo;
                        let iz_s = iz + d_iz * f_tramo;
                        let inv1 = crate::software::fast_rcp_uv_f32(fmax(iz_s, 1e-6));
                        let u_f = fclamp(uz_s * inv1 * 65_536.0, -1.0e9, 1.0e9) as i32;
                        let v_f = fclamp(vz_s * inv1 * 65_536.0, -1.0e9, 1.0e9) as i32;
                        (
                            uz_s,
                            vz_s,
                            iz_s,
                            u_f,
                            v_f,
                            div_tramo_q16(u_f - u_q16, tramo),
                            div_tramo_q16(v_f - v_q16, tramo),
                        )
                    };

                    let mut step = [z_q15, u_q16, v_q16];
                    let params = TramoPotParams {
                        inicio: row_offset + px,
                        tramo,
                        w_log2,
                        h_log2,
                        tri_color: tri.color,
                        tri_alpha: tri.alpha,
                        flags: pot_flags,
                        dz_q15,
                        du_q16,
                        dv_q16,
                    };
                    if pot_rapido {
                        written += pintar_tramo_pot_rapido(
                            tile,
                            texels,
                            &params,
                            &mut step,
                            &mut row_opaque[y],
                            &mut row_max_z[y],
                        );
                        z_q15 = step[0];
                    } else {
                        written += pintar_tramo_n64_especial(
                            tile,
                            texels,
                            &params,
                            &mut step,
                            &mut row_opaque[y],
                            &mut row_max_z[y],
                            px,
                            row_offset,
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
                            mezcla,
                        );
                        z_q15 = step[0];
                    }

                    uz = uz_sig;
                    vz = vz_sig;
                    iz = iz_sig;
                    u_q16 = u_fin;
                    v_q16 = v_fin;
                    px += tramo;
                }
            } else {
                let _ = (w12, w20, w01, tiene_uv);
                written += pintar_tramo_plano(
                    tile,
                    row_offset + min_x + lo,
                    span_len,
                    z_q15,
                    dz_q15,
                    tri.color,
                    tri.alpha,
                    mezcla,
                    &mut row_opaque[y],
                    &mut row_max_z[y],
                );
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

#[inline(always)]
fn si_no_cero_rapido(a: f32) -> f32 {
    if a == 0.0 {
        0.0
    } else {
        crate::software::fast_rcp_signed_f32(a)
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
#[inline(always)]
fn suelo(t: f32) -> i32 {
    // Margen de sobra sobre el ancho del tile, y lejos de los extremos de `i32`.
    const TOPE: f32 = 1_000_000.0;

    let acotado = crate::fclamp(t, -TOPE, TOPE);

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
    let ui = ((crate::fmax(u, 0.0) as usize) / 16) & 1;
    let vi = ((crate::fmax(v, 0.0) as usize) / 16) & 1;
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

    #[test]
    fn camino_entero_afin_y_arista_horizontal_pintan_sin_huecos_ni_distorsion() {
        let mut tile = TileBuffer::new();
        tile.clear(0x0000);
        let mut row_op = [0_u8; TILE_HEIGHT];
        let mut row_mz = [0_u16; TILE_HEIGHT];

        // 1. Cuadrado plano 20×20 con aristas horizontales y verticales exactas (`a == 0` / `b == 0`).
        let defs_vacias: [rm64_assets::TextureDef; 0] = [];
        let a = tri(
            [4.0, 4.0, 500.0],
            [24.0, 4.0, 500.0],
            [4.0, 24.0, 500.0],
            0x07E0,
        );
        let b = tri(
            [24.0, 4.0, 500.0],
            [24.0, 24.0, 500.0],
            [4.0, 24.0, 500.0],
            0x07E0,
        );
        let s1 = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &a,
            0,
            0,
            None,
            Some(&defs_vacias),
            None,
            &mut row_op,
            &mut row_mz,
            None,
        );
        let s2 = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &b,
            0,
            0,
            None,
            Some(&defs_vacias),
            None,
            &mut row_op,
            &mut row_mz,
            None,
        );
        assert_eq!(
            s1.written + s2.written,
            400,
            "partición estanca top-left en Q16.16"
        );
        assert_eq!(cuenta(&tile, 0x07E0), 400);

        // 2. Billboard texturado POT `8×8` (`CLAMP_S | CLAMP_T | DECAL`) con arista horizontal.
        let mut tex_bytes = [0_u8; 8 * 8 * 2];
        for px in tex_bytes.as_chunks_mut::<2>().0 {
            let c = 0xF800_u16.to_le_bytes();
            px[0] = c[0];
            px[1] = c[1];
        }
        let atlas = rm64_assets::TextureAtlas::new(&tex_bytes);
        let defs = [rm64_assets::TextureDef {
            offset: 0,
            width: 8,
            height: 8,
            flags: rm64_assets::tex_flags::CLAMP_S
                | rm64_assets::tex_flags::CLAMP_T
                | rm64_assets::tex_flags::DECAL,
            _pad: 0,
        }];
        let uv_a = crate::binning::pack_tri_uv([[0, 0], [8 * 32, 0], [0, 8 * 32]], 0);
        let uv_b = crate::binning::pack_tri_uv([[8 * 32, 0], [8 * 32, 8 * 32], [0, 8 * 32]], 0);
        let ta = tri(
            [40.0, 10.0, 300.0],
            [56.0, 10.0, 305.0],
            [40.0, 26.0, 310.0],
            0xFFFF,
        );
        let tb = tri(
            [56.0, 10.0, 305.0],
            [56.0, 26.0, 315.0],
            [40.0, 26.0, 310.0],
            0xFFFF,
        );
        let mut tmem = crate::software::TmemCache::const_new();
        let st_a = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &ta,
            0,
            0,
            Some(&atlas),
            Some(&defs),
            Some(&uv_a),
            &mut row_op,
            &mut row_mz,
            Some(&mut tmem),
        );
        let st_b = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &tb,
            0,
            0,
            Some(&atlas),
            Some(&defs),
            Some(&uv_b),
            &mut row_op,
            &mut row_mz,
            Some(&mut tmem),
        );
        assert_eq!(
            st_a.written + st_b.written,
            256,
            "quad 16×16 texturado completo"
        );
        assert_eq!(cuenta(&tile, 0xF800), 256);
    }

    #[test]
    fn via_rapida_pot_mezcla_agua_y_blend_shade_conservan_color_y_profundidad() {
        let mut tile = TileBuffer::new();
        tile.clear(0xF800); // Fondo rojo puro.
        let mut row_op = [0_u8; TILE_HEIGHT];
        let mut row_mz = [0_u16; TILE_HEIGHT];
        let mut tmem = crate::software::TmemCache::const_new();

        // Textura 8×8 con mitad azul (`0x001F`) y mitad `TRANSPARENT_TEXEL` (`0x0020`).
        let mut tex_bytes = [0_u8; 8 * 8 * 2];
        for idx in 0..64_usize {
            let col = if idx < 32 {
                0x001F_u16
            } else {
                rm64_assets::TRANSPARENT_TEXEL
            };
            let [b0, b1] = col.to_le_bytes();
            tex_bytes[idx * 2] = b0;
            tex_bytes[idx * 2 + 1] = b1;
        }
        let atlas = rm64_assets::TextureAtlas::new(&tex_bytes);

        // 1. Muro opaco `BLEND_SHADE` a Z = 400: sustituye `TRANSPARENT_TEXEL` por `tri.color` (`0x07E0`).
        let defs_wall = [rm64_assets::TextureDef {
            offset: 0,
            width: 8,
            height: 8,
            flags: rm64_assets::tex_flags::BLEND_SHADE | rm64_assets::tex_flags::DECAL,
            _pad: 0,
        }];
        let uv = crate::binning::pack_tri_uv([[0, 0], [8 * 32, 0], [0, 8 * 32]], 0);
        let wall = tri(
            [10.0, 10.0, 400.0],
            [26.0, 10.0, 400.0],
            [10.0, 26.0, 400.0],
            0x07E0,
        );
        let st_wall = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &wall,
            0,
            0,
            Some(&atlas),
            Some(&defs_wall),
            Some(&uv),
            &mut row_op,
            &mut row_mz,
            Some(&mut tmem),
        );
        assert!(st_wall.written > 0);
        assert!(
            cuenta(&tile, 0x07E0) > 0,
            "BLEND_SHADE debe rellenar TRANSPARENT_TEXEL con el color sombreado del vértice"
        );

        // 2. Agua translúcida `POT_MEZCLA` (`Layer::Transparent`, `alpha = 128`) delante a Z = 200:
        //    mezcla color sobre el muro opaco sin sobrescribir `tile.depth`.
        let defs_both = [
            defs_wall[0],
            rm64_assets::TextureDef {
                offset: 0,
                width: 8,
                height: 8,
                flags: rm64_assets::tex_flags::DECAL,
                _pad: 0,
            },
        ];
        let uv_water = crate::binning::pack_tri_uv([[0, 0], [8 * 32, 0], [0, 8 * 32]], 1);
        let water = ScreenTriangle::nuevo(
            [10.0, 10.0, 200.0],
            [26.0, 10.0, 200.0],
            [10.0, 26.0, 200.0],
            0xFFFF,
            128,
            rm64_assets::Layer::Transparent as u8,
        );
        let depth_antes = tile.depth[11 * TILE_WIDTH + 11];
        let color_antes = tile.color[11 * TILE_WIDTH + 11];
        let st_water = rasterize_con_texturas_tmem::<{ corte::TODO }>(
            &mut tile,
            &water,
            0,
            0,
            Some(&atlas),
            Some(&defs_both),
            Some(&uv_water),
            &mut row_op,
            &mut row_mz,
            Some(&mut tmem),
        );
        assert!(st_water.written > 0);
        assert_eq!(
            tile.depth[11 * TILE_WIDTH + 11],
            depth_antes,
            "el agua translúcida no debe sobrescribir el Z-buffer opaco"
        );
        assert_eq!(
            tile.color[11 * TILE_WIDTH + 11],
            crate::tile::mezcla_rgb565(0x001F, color_antes, 128),
            "el agua translúcida por vía rápida POT debe mezclar RGB565 de forma exacta"
        );
    }
}
