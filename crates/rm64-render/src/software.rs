//! Implementación del motor de renderizado por software sort-middle.
//!
//! Reimplementación conformada a ADR-006, ADR-007 y ADR-016.
//!
//! # Qué hace y qué no, a día de hoy
//!
//! Hace la cadena entera para geometría que se le pase a mano: transformar, proyectar, dividir
//! por W, pasar a píxeles, clasificar por tiles y rasterizar con Z por píxel.
//!
//! **No resuelve todavía las mallas de un [`DrawList`].** Sus órdenes llevan un `MeshRef`, que
//! es un índice dentro del blob de assets, y ese blob no existe aún. Antes había código que
//! fingía: por cada orden sintetizaba un triángulo fijo de veinte píxeles con una Z inventada.
//! Eso daba una imagen y ninguna información. Ahora [`Renderer::draw`] cuenta las órdenes que
//! no puede resolver y no dibuja nada, que es la verdad.

use crate::binning::{ScreenTriangle, TileBinning};
use crate::budget::MAX_VISIBLE_TRIS;
use crate::geometry::{TILE_COUNT, TILE_HEIGHT, TILE_WIDTH};
use crate::raster;
use crate::tile::TileBuffer;
use crate::Renderer;
use rm64_assets::{
    mesh_flags, AssetArchive, BackdropMode, DrawList, ScreenTransition, Vertex,
    DYNAMIC_GODDARD_MESH,
};
use rm64_math::{Mat4, Vec3f, Viewport};

/// Lo que el rasterizado de un tile necesita del frame y no vive en los arrays.
///
/// Van juntos porque son cuatro banderas que viajan siempre a la vez; sueltos serían cuatro
/// parámetros más en una firma que ya tiene seis, y dos de ellos `bool`, que es la clase de firma
/// en la que un día se cruzan dos argumentos sin que el compilador diga nada.
/// Escala aplicada a `Viewport::to_screen(...).z` (`0..1022`) en [`SoftwareRenderer::draw_mesh_recortada`]
/// para aprovechar 15 bits del Z-buffer (`0..32704`) y eliminar Z-fighting a media/larga distancia.
const ESCALA_Z_RECORTADA: f32 = 32.0;

/// Sesgo hacia cámara para calcomanías coplanares (`Layer::OpaqueDecal` / `TransparentDecal`).
const SESGO_Z_DECAL: f32 = 12.0;

/// Centinela de [`SoftwareRenderer::skybox_id`] cuando se usa color plano o degradado vertical.
const SIN_SKYBOX: u8 = 0xFF;

#[derive(Clone, Copy)]
struct Ajustes {
    clear_color: u16,
    sky_bottom: u16,
    sky_yaw: i16,
    sky_pitch: i16,
    early_z: bool,
    hay_uv: bool,
    hay_translucido: bool,
    backdrop: BackdropMode,
    transition: ScreenTransition,
}

/// Vértice intermedio en espacio homogéneo de recorte `(cx, cy, cz, cw)`.
///
/// Vive exclusivamente en la pila durante `draw_mesh_recortada` (máximo 4 vértices tras recortar
/// un triángulo contra el plano cercano `cz + cw >= 0.0`), añadiendo cero bytes a `SoftwareRenderer`.
#[derive(Clone, Copy)]
struct ClipVert {
    cx: f32,
    cy: f32,
    cz: f32,
    cw: f32,
    uv: [i16; 2],
}

impl ClipVert {
    /// Distancia con signo al plano cercano del frustum (`ndc.z >= -1.0` <=> `cz + cw >= 0.0`).
    #[inline]
    fn dist_near(self) -> f32 {
        self.cz + self.cw
    }

    /// Interpolación lineal en espacio homogéneo sobre la intersección `dist_near == 0`.
    #[inline]
    fn interpola(a: Self, b: Self, da: f32, db: f32) -> Self {
        let denom = da - db;
        let t = if denom.abs() > 1e-9 {
            crate::fclamp(da / denom, 0.0, 1.0)
        } else {
            0.0
        };
        let lerp_uv = |ua: i16, ub: i16| -> i16 {
            let f = f32::from(ua) + (f32::from(ub) - f32::from(ua)) * t;
            crate::fclamp(f, f32::from(i16::MIN), f32::from(i16::MAX)) as i16
        };
        Self {
            cx: a.cx + (b.cx - a.cx) * t,
            cy: a.cy + (b.cy - a.cy) * t,
            cz: a.cz + (b.cz - a.cz) * t,
            cw: a.cw + (b.cw - a.cw) * t,
            uv: [lerp_uv(a.uv[0], b.uv[0]), lerp_uv(a.uv[1], b.uv[1])],
        }
    }
}

/// Bit 15 en `TileBinning::bins` para distinguir triángulos translúcidos sin tocar `triangles` (`MAX_VISIBLE_TRIS < 32768`).
const BIN_TAG_MEZCLA: u16 = 0x8000;

/// Caja envolvente alineada a los ejes en espacio de modelo (`12 B` por malla en PSRAM Octal)
/// para descarte exacto fuera del frustum antes de proyectar vértices individuales.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshBounds {
    /// Esquina mínima `(x, y, z)` en coordenadas `i16` del modelo.
    pub min: [i16; 3],
    /// Esquina máxima `(x, y, z)` en coordenadas `i16` del modelo.
    pub max: [i16; 3],
}

/// Espejo en RAM/PSRAM Octal de las secciones geométricas y panorámicas calientes de `assets.bin`
/// para eliminar esperas de caché sobre la Flash QSPI de 4 bits durante el bucle de frame.
#[derive(Clone, Copy)]
pub struct GeometryMirror<'a> {
    /// Tabla global de vértices de 16 bytes.
    pub vertices: &'a [Vertex],
    /// Tabla global de índices de triángulos.
    pub indices: &'a [u16],
    /// Cabeceras de malla.
    pub meshes: &'a [rm64_assets::MeshHeader],
    /// Cajas envolventes precalculadas por malla (`meshes.len()`) en PSRAM Octal.
    pub mesh_bounds: Option<&'a [MeshBounds]>,
    /// Luces direccionales RSP `Lights1`.
    pub lights: &'a [rm64_assets::LightDef],
    /// Tabla de descriptores `TextureDef` espejada en PSRAM Octal.
    pub tex_defs: Option<&'a [rm64_assets::TextureDef]>,
    /// Índice de textura por vértice (`vertex_tex`), si el blob trae atlas ROM.
    pub vertex_tex: Option<&'a [u16]>,
    /// Panoramas `128×128` RGB565 concatenados (`skyboxes_count × 16 384` `u16`).
    pub skyboxes: Option<&'a [u16]>,
    /// Cantidad de skyboxes válidos en `skyboxes`.
    pub skyboxes_count: u8,
}

/// Preprocesado geométrico por orden de dibujo (disjunto de [`SoftwareRenderer`]) que permite a
/// Core 0 solapar `view × proj`, la ordenación de 3 bandas `u64`, las matrices `mvp` y el
/// descarte 4D de 8 esquinas (`mesh_bounds`) mientras Core 1 termina el último tile LPT.
pub struct PreparaDibujo {
    /// Matriz de vista del fotograma.
    pub view: Mat4,
    /// Matriz de proyección del fotograma.
    pub projection: Mat4,
    /// Producto `view × projection` precalculado.
    pub view_projection: Mat4,
    /// Cantidad de órdenes válidas en `orden` (`<= DrawList::CAPACITY`).
    pub len: usize,
    /// Triángulos descartados por `aabb_fuera_de_frustum` durante [`Self::construir`].
    pub culled_frustum_tris: usize,
    /// Índices de `list.cmds()` ordenados de delante hacia atrás en 3 bandas.
    pub orden: [u16; DrawList::CAPACITY],
    /// Matrices `model × view × projection` precalculadas para `orden[0..len]`.
    pub mvps: [Mat4; DrawList::CAPACITY],
    /// Si `cmd.transform` en `orden[k]` es exactamente la identidad.
    pub es_identidad: [bool; DrawList::CAPACITY],
    /// Si la orden `orden[k]` fue descartada por `aabb_fuera_de_frustum`.
    pub descartada: [bool; DrawList::CAPACITY],
}

impl PreparaDibujo {
    /// Inicializa un [`PreparaDibujo`] directamente en memoria sin temporales en la pila.
    ///
    /// # Safety
    ///
    /// `ptr` debe ser válido para escritura y estar alineado para [`PreparaDibujo`].
    pub unsafe fn init_en(ptr: *mut Self) {
        // SAFETY: todos los campos de `PreparaDibujo` admiten representación de bits cero válida;
        // a continuación se fijan las matrices identidad para dejar un estado coherente desde el inicio.
        unsafe {
            core::ptr::write_bytes(ptr, 0, 1);
            core::ptr::addr_of_mut!((*ptr).view).write(Mat4::IDENTITY);
            core::ptr::addr_of_mut!((*ptr).projection).write(Mat4::IDENTITY);
            core::ptr::addr_of_mut!((*ptr).view_projection).write(Mat4::IDENTITY);
        }
    }

    /// Precalcula `view × projection`, el orden de dibujo en 3 bandas, las matrices `mvp` y el
    /// descarte `aabb_fuera_de_frustum` sin tocar [`SoftwareRenderer`].
    pub fn construir(
        &mut self,
        view: Mat4,
        projection: Mat4,
        list: &DrawList,
        meshes: Option<&[rm64_assets::MeshHeader]>,
        mesh_bounds: Option<&[MeshBounds]>,
    ) {
        self.view = view;
        self.projection = projection;
        self.view_projection = view.mul(&projection);
        let n = calcula_orden_de_dibujo(&self.view, list, None, &mut self.orden);
        self.len = n;
        self.culled_frustum_tris = 0;

        let cmds = list.cmds();
        for k in 0..n {
            let cmd = &cmds[self.orden[k] as usize];
            let es_id = es_matriz_identidad(&cmd.transform);
            self.es_identidad[k] = es_id;
            self.descartada[k] = false;

            let modelo = Mat4(cmd.transform);
            if cmd.mesh == DYNAMIC_GODDARD_MESH {
                self.mvps[k] = mul_afin_o_completo(&modelo, &self.view_projection);
                continue;
            }

            let es_billboard = cmd.flags & rm64_assets::draw_flags::BILLBOARD != 0;
            let es_ortho = cmd.flags & rm64_assets::draw_flags::ORTHO_320X240 != 0;
            let mvp = if es_ortho {
                if es_id {
                    matriz_ortho_320x240()
                } else {
                    mul_afin_o_completo(&modelo, &matriz_ortho_320x240())
                }
            } else if !es_billboard {
                if es_id {
                    self.view_projection
                } else {
                    mul_afin_o_completo(&modelo, &self.view_projection)
                }
            } else {
                mvp_billboard_con(&self.view, &self.projection, &modelo)
            };
            self.mvps[k] = mvp;

            if !es_billboard && !es_ortho {
                if let (Some(ms), Some(bs)) = (meshes, mesh_bounds) {
                    let m_idx = cmd.mesh.0 as usize;
                    if let (Some(cab), Some(bounds)) = (ms.get(m_idx), bs.get(m_idx)) {
                        if cab.vertex_count > 0
                            && cab.index_count >= 12
                            && aabb_fuera_de_frustum(&mvp.0, bounds)
                        {
                            self.descartada[k] = true;
                            self.culled_frustum_tris += (cab.index_count as usize) / 3;
                        }
                    }
                }
            }
        }
    }
}

/// Recíproco rápido `1.0 / x` para `x > 0` mediante estimación IEEE-754 + 2 pasos Newton-Raphson
/// (~21 bits de precisión de mantisa en ~8 ciclos frente a ~42 ciclos de `__divsf3`, `ADR-024` §3.1).
#[inline(always)]
pub(crate) fn fast_rcp_f32(x: f32) -> f32 {
    let y = f32::from_bits(0x7EF3_11C3_u32.wrapping_sub(x.to_bits()));
    let y = y * (2.0 - x * y);
    y * (2.0 - x * y)
}

/// Recíproco rápido de 1 paso Newton-Raphson (~11,5 bits de mantisa, error `< 0,02` téxeles en
/// texturas `64×64`) para extremos de subtramos UV en perspectiva.
#[inline(always)]
pub(crate) fn fast_rcp_uv_f32(x: f32) -> f32 {
    let y = f32::from_bits(0x7EF3_11C3_u32.wrapping_sub(x.to_bits()));
    y * (2.0 - x * y)
}

/// Recíproco rápido con signo `1.0 / x` para cualquier `x` normal distinto de cero (`1e-12 <= |x| <= 1e12`),
/// con 3 pasos Newton-Raphson (~24 bits de precisión IEEE-754 sin llamar a `__divsf3` en ROM ni volcar
/// los 16 registros FPU a la pila en Xtensa).
#[inline(always)]
pub(crate) fn fast_rcp_signed_f32(x: f32) -> f32 {
    let bits = x.to_bits();
    let sign = bits & 0x8000_0000_u32;
    let abs_bits = bits & 0x7FFF_FFFF_u32;
    let abs_x = f32::from_bits(abs_bits);
    let y = f32::from_bits(0x7EF3_11C3_u32.wrapping_sub(abs_bits));
    let y = y * (2.0 - abs_x * y);
    let y = y * (2.0 - abs_x * y);
    let y = y * (2.0 - abs_x * y);
    f32::from_bits(y.to_bits() | sign)
}

const OUT_NEAR: u8 = 1 << 0;
const OUT_LEFT: u8 = 1 << 1;
const OUT_RIGHT: u8 = 1 << 2;
const OUT_BOTTOM: u8 = 1 << 3;
const OUT_TOP: u8 = 1 << 4;

const VCACHE_SLOTS: usize = 256;

#[derive(Clone, Copy)]
struct CachedProjVert {
    tag: u16,
    outcode: u8,
    _pad: u8,
    sx: f32,
    sy: f32,
    sz: f32,
}

/// Capacidad en téxeles RGB565 (`2 048 × 2 B = 4 096 B`) de la memoria de textura local en SRAM
/// interna, idéntica a los `4 KiB` de `TMEM` del RDP de Nintendo 64 (`32×32`, `64×32`, `32×64`),
/// preservando `> 6,8 KiB` de margen libre en la pila de Core 0.
pub const TMEM_WORDS: usize = 2048;

/// Caché `TMEM` privada por núcleo en SRAM interna de 1 ciclo: particiona sus `4 KiB` en dos vías
/// de `2 KiB` (`<= 1 024` téxeles, p. ej. `32×32`) o una vía completa de `4 KiB` (`64×32`/`32×64`),
/// cargando desde PSRAM Octal en ráfaga secuencial solo cuando un triángulo visible toca la textura.
pub struct TmemCache {
    /// Identificadores `TextureDef` cargados en cada vía (`u16::MAX` = vacío).
    pub loaded_ids: [u16; 2],
    /// Longitud en téxeles `u16` cargada en cada vía.
    pub loaded_lens: [u16; 2],
    /// Próxima vía (`0` o `1`) a reemplazar para texturas `<= 1 024` téxeles.
    pub next_way: u8,
    /// Búfer `4 KiB` RGB565 en SRAM interna (`2 × 2 KiB` o `1 × 4 KiB`).
    pub buf: [u16; TMEM_WORDS],
}

impl Default for TmemCache {
    fn default() -> Self {
        Self::const_new()
    }
}

impl TmemCache {
    /// Crea una `TMEM` vacía apta para `static mut` en `.bss` / `.data`.
    #[must_use]
    pub const fn const_new() -> Self {
        Self {
            loaded_ids: [u16::MAX, u16::MAX],
            loaded_lens: [0, 0],
            next_way: 0,
            buf: [0; TMEM_WORDS],
        }
    }

    /// Invalida las vías cargadas al cambiar el atlas de texturas.
    #[inline]
    pub fn invalidate(&mut self) {
        self.loaded_ids = [u16::MAX, u16::MAX];
        self.loaded_lens = [0, 0];
        self.next_way = 0;
    }

    /// Copia téxeles RGB565 a `TMEM` sin invocar `callx8 memcpy` (preserva `f0..f15` vivos en Xtensa).
    #[inline(always)]
    fn copia_texels_iram(dst: &mut [u16], src: &[u16]) {
        let len = src.len();
        #[cfg(target_arch = "xtensa")]
        {
            if len > 0
                && len.is_multiple_of(2)
                && (dst.as_ptr() as usize).is_multiple_of(4)
                && (src.as_ptr() as usize).is_multiple_of(4)
            {
                let words = len >> 1;
                let p_dst = dst.as_mut_ptr().cast::<u32>();
                let p_src = src.as_ptr().cast::<u32>();
                // SAFETY: `dst` y `src` están alineados a 4 B y tienen `words * 4` B exclusivos.
                unsafe {
                    core::arch::asm!(
                        "loopnez {cnt}, 2f",
                        "    l32i.n  {tmp}, {ps}, 0",
                        "    s32i.n  {tmp}, {pd}, 0",
                        "    addi.n  {ps}, {ps}, 4",
                        "    addi.n  {pd}, {pd}, 4",
                        "2:",
                        cnt = inout(reg) words => _,
                        ps = inout(reg) p_src => _,
                        pd = inout(reg) p_dst => _,
                        tmp = out(reg) _,
                        options(nostack),
                    );
                }
                return;
            }
        }
        let mut i = 0;
        while i < len {
            dst[i] = src[i];
            i += 1;
        }
    }

    /// Devuelve la textura desde SRAM interna si ya está cargada o si el triángulo amortiza la
    /// copia en ráfaga (`cache_worthy`); para fragmentos diminutos (`< 48 px` cubiertos) que
    /// fallan en `TMEM`, devuelve `src` directo vía `DCache` de 64 KB sin desalojar texturas calientes.
    #[inline(always)]
    pub(crate) fn fetch_gated<'a>(
        &'a mut self,
        id: u16,
        src: &'a [u16],
        cache_worthy: bool,
    ) -> &'a [u16] {
        const HALF: usize = TMEM_WORDS / 2;
        let len = src.len();
        if len == 0 || len > TMEM_WORDS || id == u16::MAX {
            return src;
        }
        if self.loaded_ids[0] == id && usize::from(self.loaded_lens[0]) == len {
            return &self.buf[..len];
        }
        if len <= HALF && self.loaded_ids[1] == id && usize::from(self.loaded_lens[1]) == len {
            return &self.buf[HALF..HALF + len];
        }
        if !cache_worthy {
            return src;
        }
        if len <= HALF {
            let way = if usize::from(self.loaded_lens[0]) > HALF {
                0
            } else {
                usize::from(self.next_way & 1)
            };
            self.next_way = (way as u8) ^ 1;
            let base = way * HALF;
            Self::copia_texels_iram(&mut self.buf[base..base + len], src);
            self.loaded_ids[way] = id;
            self.loaded_lens[way] = len as u16;
            &self.buf[base..base + len]
        } else {
            Self::copia_texels_iram(&mut self.buf[..len], src);
            self.loaded_ids = [id, u16::MAX];
            self.loaded_lens = [len as u16, 0];
            self.next_way = 0;
            &self.buf[..len]
        }
    }
}

/// Comprueba si las 8 esquinas de la caja envolvente `b` violan simultáneamente alguno de los 5
/// semiplanos lineales exactos del frustum en espacio homogéneo 4D (`cz + cw < 0`, `cx + cw < 0`,
/// `cx - cw > 0`, `cy + cw < 0`, `cy - cw > 0`).
#[inline]
fn aabb_fuera_de_frustum(m: &[[f32; 4]; 4], b: &MeshBounds) -> bool {
    let xs = [f32::from(b.min[0]), f32::from(b.max[0])];
    let ys = [f32::from(b.min[1]), f32::from(b.max[1])];
    let zs = [f32::from(b.min[2]), f32::from(b.max[2])];
    let mut all_out = OUT_NEAR | OUT_LEFT | OUT_RIGHT | OUT_BOTTOM | OUT_TOP;
    for &z in &zs {
        let zx0 = z * m[2][0] + m[3][0];
        let zx1 = z * m[2][1] + m[3][1];
        let zx2 = z * m[2][2] + m[3][2];
        let zx3 = z * m[2][3] + m[3][3];
        for &y in &ys {
            let yz0 = y * m[1][0] + zx0;
            let yz1 = y * m[1][1] + zx1;
            let yz2 = y * m[1][2] + zx2;
            let yz3 = y * m[1][3] + zx3;
            for &x in &xs {
                let cx = x * m[0][0] + yz0;
                let cy = x * m[0][1] + yz1;
                let cz = x * m[0][2] + yz2;
                let cw = x * m[0][3] + yz3;
                let mut out = 0_u8;
                if cz + cw < 0.0 {
                    out |= OUT_NEAR;
                }
                if cx < -cw {
                    out |= OUT_LEFT;
                }
                if cx > cw {
                    out |= OUT_RIGHT;
                }
                if cy < -cw {
                    out |= OUT_BOTTOM;
                }
                if cy > cw {
                    out |= OUT_TOP;
                }
                all_out &= out;
                if all_out == 0 {
                    return false;
                }
            }
        }
    }
    true
}

/// Rasteriza un tile en el búfer que se le dé.
///
/// Libre y no método: quien la llama presta el búfer y los arrays **por separado**, que es lo que
/// permite que salgan del mismo `self` sin que el comprobador se queje. Ver
/// [`SoftwareRenderer::render_tile_contado`].
#[allow(clippy::too_many_arguments)]
fn rasteriza_tile<const CORTE: u8>(
    tile: &mut TileBuffer,
    tile_idx: usize,
    binning: &TileBinning,
    triangles: &[ScreenTriangle],
    uvs: &[crate::binning::TriUv],
    atlas: Option<rm64_assets::TextureAtlas<'_>>,
    tex_defs: Option<&[rm64_assets::TextureDef]>,
    skybox: Option<&[u16]>,
    archive: Option<AssetArchive<'_>>,
    hud: Option<&rm64_assets::Hud2DList>,
    ajustes: Ajustes,
    mut tmem: Option<&mut TmemCache>,
    mut progreso: Option<&mut dyn FnMut()>,
) -> raster::RasterStats {
    let tiles_por_fila = crate::geometry::WIDTH / TILE_WIDTH;
    let tx = (tile_idx % tiles_por_fila) * TILE_WIDTH;
    let ty = (tile_idx / tiles_por_fila) * TILE_HEIGHT;

    let n = binning.tile_len(tile_idx);
    let diferir_fondo = n > 0
        && matches!(
            ajustes.backdrop,
            BackdropMode::Sky | BackdropMode::SolidColor(_)
        );

    if !diferir_fondo {
        match ajustes.backdrop {
            BackdropMode::Sky => {
                if let Some(pano) = skybox {
                    tile.clear_skybox(tx, ty, pano, ajustes.sky_yaw, ajustes.sky_pitch);
                } else {
                    tile.clear_sky_gradient(ty, ajustes.clear_color, ajustes.sky_bottom);
                }
            }
            BackdropMode::SolidColor(c) => tile.clear_color(c),
            BackdropMode::TitleTiles(ref table_12) => {
                let sm64 = archive.and_then(|a| a.title_backdrop_tile(0));
                let go = archive.and_then(|a| a.title_backdrop_tile(1));
                tile.clear_title_backdrop(tx, ty, table_12, sm64, go);
            }
            BackdropMode::EndingCake => {
                tile.clear_ending_cake(tx, ty, archive.and_then(|a| a.ending_cake_rgb565()));
            }
        }
    }

    if n > 0 {
        tile.clear_depth();
        tile.enable_early_z = ajustes.early_z;
    }

    let mut cuentas = raster::RasterStats::default();
    let bin_slice = binning.get_tile_triangles(tile_idx);
    let mut tiene_mezcla_tile = false;
    let mut row_opaque = [0_u8; TILE_HEIGHT];
    let mut row_max_z = [0_u16; TILE_HEIGHT];

    // Pasada 1: opacos y recortes alfa (pasando `&triangles[idx]` sin copiar 40 B por triángulo).
    let mut paso_dma = 0_u32;
    for &raw in bin_slice {
        if (raw & BIN_TAG_MEZCLA) != 0 {
            tiene_mezcla_tile = true;
            continue;
        }
        paso_dma = paso_dma.wrapping_add(1);
        if (paso_dma & 3) == 0 {
            if let Some(cb) = &mut progreso {
                (*cb)();
            }
        }
        let idx = raw as usize;
        let tri = &triangles[idx];
        let uv = ajustes.hay_uv.then(|| &uvs[idx]);
        cuentas.add(raster::rasterize_con_texturas_tmem::<CORTE>(
            tile,
            tri,
            tx,
            ty,
            atlas.as_ref(),
            tex_defs,
            uv,
            &mut row_opaque,
            &mut row_max_z,
            tmem.as_deref_mut(),
        ));
    }
    if let Some(cb) = progreso {
        cb();
    }

    // Relleno diferido de cielo/fondo solo en los píxeles descubiertos (`depth == u16::MAX`):
    // salta al `100 %` los tiles interiores cubiertos por suelo/muros (`opaque_pixels == 3200`).
    if diferir_fondo && tile.opaque_pixels < (TILE_WIDTH * TILE_HEIGHT) as u16 {
        match ajustes.backdrop {
            BackdropMode::Sky => {
                if let Some(pano) = skybox {
                    tile.fill_skybox_uncovered(
                        tx,
                        ty,
                        pano,
                        ajustes.sky_yaw,
                        ajustes.sky_pitch,
                        &row_opaque,
                    );
                } else {
                    tile.fill_sky_gradient_uncovered(
                        ty,
                        ajustes.clear_color,
                        ajustes.sky_bottom,
                        &row_opaque,
                    );
                }
            }
            BackdropMode::SolidColor(c) => tile.fill_color_uncovered(c, &row_opaque),
            BackdropMode::TitleTiles(_) | BackdropMode::EndingCake => {}
        }
    }

    // Pasada 2: translúcidos (se ejecuta ÚNICAMENTE en los tiles que realmente contienen mezcla).
    if ajustes.hay_translucido && tiene_mezcla_tile {
        for &raw in bin_slice {
            if (raw & BIN_TAG_MEZCLA) == 0 {
                continue;
            }
            let idx = (raw & !BIN_TAG_MEZCLA) as usize;
            let tri = &triangles[idx];
            let uv = ajustes.hay_uv.then(|| &uvs[idx]);
            cuentas.add(raster::rasterize_con_texturas_tmem::<CORTE>(
                tile,
                tri,
                tx,
                ty,
                atlas.as_ref(),
                tex_defs,
                uv,
                &mut row_opaque,
                &mut row_max_z,
                tmem.as_deref_mut(),
            ));
        }
    }

    if let Some(hud) = hud {
        crate::hud2d::composite_tile_with_atlas(
            tile,
            tx,
            ty,
            hud,
            atlas.as_ref(),
            tex_defs.unwrap_or(&[]),
        );
    }

    if ajustes.transition != ScreenTransition::None {
        crate::transition::apply_tile_transition(tile, tx, ty, ajustes.transition);
    }

    cuentas
}

/// Renderizador por software para ESP32-S3 y PC.
pub struct SoftwareRenderer {
    /// Buffer de trabajo del tile activo en SRAM interna.
    tile_buffer: TileBuffer,
    /// Asignación de triángulos por tiles.
    binning: TileBinning,
    /// Pool estático de triángulos del frame actual.
    triangles: [ScreenTriangle; MAX_VISIBLE_TRIS],
    /// Las UV de cada triángulo, en paralelo a `triangles`.
    ///
    /// # Por qué en paralelo y no dentro del triángulo
    ///
    /// Porque el bucle de rasterizado copia `triangles[idx]` **por triángulo y por tile**, y esos
    /// doce bytes multiplicados por 1 200 son 14 KiB de conjunto de trabajo que se paga aunque no
    /// haya ni una textura. Se midió en la placa: la escena del bench, que no tiene ninguna, se
    /// puso un **9,6 % más lenta** solo por llevarlas dentro.
    ///
    /// Aquí no se tocan mientras `hay_uv` sea falso, que es el caso de todo lo que el proyecto
    /// dibuja hoy. Cuando haya texturas se tocarán, y entonces el coste será por usarlas.
    uvs: [crate::binning::TriUv; MAX_VISIBLE_TRIS],
    /// Si algún triángulo del frame trae UV distintas de cero.
    ///
    /// Mismo patrón que `hay_translucido`: una comprobación por frame en vez de doce por
    /// triángulo. Sin ella habría que mirar el array paralelo para descubrir que está vacío, que
    /// es justamente lo que se quería evitar.
    hay_uv: bool,
    /// Cantidad de triángulos del frame actual.
    triangle_count: usize,
    /// Color de fondo superior (o único) del frame.
    clear_color: u16,
    /// Color de horizonte inferior del cielo (igual a `clear_color` cuando no hay degradado).
    sky_bottom: u16,
    /// Rumbo horizontal de la cámara para proyectar el skybox panorámico.
    sky_yaw: i16,
    /// Inclinación vertical de la cámara para proyectar el skybox panorámico.
    sky_pitch: i16,
    /// Índice `0..10` del skybox activo en el blob, o [`SIN_SKYBOX`].
    skybox_id: u8,
    /// A qué trozo de pantalla se proyecta.
    viewport: Viewport,
    /// La cadena vista × proyección del frame.
    view_projection: Mat4,
    /// La vista y la proyección por separado.
    ///
    /// # Hacen falta sueltas para el billboard, y solo para eso
    ///
    /// `mtxf_billboard` construye la matriz **desde la de cámara**: descarta su orientación
    /// entera y se queda con la traslación que produce. Con el producto ya hecho no se puede
    /// deshacer, así que la vista se guarda también aparte.
    ///
    /// Quien no llame a [`SoftwareRenderer::set_view_and_projection`] no pierde nada mientras no
    /// dibuje billboards: el camino normal sigue usando `view_projection`.
    view: Mat4,
    /// Ver [`SoftwareRenderer::view`].
    projection: Mat4,
    /// Orden de dibujo del frame, de delante hacia atrás. Ver `orden_de_dibujo`.
    orden: [u16; DrawList::CAPACITY],
    /// Profundidad de cámara de cada orden, la clave del ordenado.
    claves: [f32; DrawList::CAPACITY],
    /// Si el frame trae algún triángulo que haya que mezclar.
    ///
    /// Sin esto, la segunda pasada de [`SoftwareRenderer::render_tile_contado`] recorre el bin
    /// de cada tile —hasta doce veces por frame— para no dibujar nada. La escena típica es
    /// **toda opaca**, así que se paga siempre para el caso que casi nunca ocurre.
    hay_translucido: bool,
    /// Elementos 2D del HUD acumulados para el frame actual.
    hud_2d: rm64_assets::Hud2DList,
    /// Si el frame actual lleva algún elemento 2D que superponer al cerrar cada tile.
    ///
    /// Mismo principio que `hay_uv` y `hay_translucido`: las escenas sintéticas del banco no
    /// traen HUD y no pagan ni una llamada ni alteran su checksum.
    hay_hud: bool,
    /// El blob de geometría, si se ha cargado.
    ///
    /// # Por qué `'static` y no un parámetro de tiempo de vida
    ///
    /// En la placa el blob **es** estático: vive en la flash y se lee mapeado, sin copiarlo a
    /// RAM (ADR-009). Darle un tiempo de vida a `SoftwareRenderer` contagiaría el parámetro a
    /// todo lo que lo contiene —incluido el `static` del bench— a cambio de nada, porque no
    /// existe ningún caso en el que el blob viva menos que el renderizador.
    assets: Option<AssetArchive<'static>>,
    /// Espejo opcional del atlas de texturas en Octal PSRAM (bus de 8 bits a 80 MHz DDR) para
    /// eliminar la contención sobre la Flash Quad-SPI durante el rasterizado Dual-Core.
    texture_override: Option<&'static [u8]>,
    /// Espejo opcional de vértices, índices, mallas, luces y skyboxes en PSRAM Octal.
    geometry_override: Option<GeometryMirror<'static>>,
    /// Desplazamiento animado `(du, dv)` en unidades `s10.5` aplicado a mallas con `UV_SCROLL`.
    uv_scroll: [i16; 2],
    /// Modo de fondo 2D especial del frame (`Sky`, `TitleTiles`, `EndingCake`).
    backdrop: BackdropMode,
    /// Transición iris/esténcil o fundido del frame.
    transition: ScreenTransition,
    /// Si se descartan las caras orientadas en sentido contrario (Backface Culling).
    pub enable_backface_culling: bool,
    /// Si se activa el rechazo temprano por Z a nivel de tile (Early-Z).
    pub enable_early_z: bool,
    /// Cuentas del frame, para el perfilador.
    stats: FrameStats,
}

/// Lo que costó el frame, en unidades que se pueden comparar entre versiones.
///
/// # Por qué se cuenta esto y no solo el tiempo
///
/// Un frame lento puede serlo por dibujar demasiados triángulos, por dibujarlos en el orden
/// equivocado —pintando píxeles que otro tapa después— o por rasterizar mal. En el reloj las
/// tres se ven igual. Estas cuentas las separan, y son la línea base contra la que se compara
/// cualquier optimización (PERFORMANCE_GUIDE §1: sin número antes y número después, no entra).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Triángulos que llegaron a la lista tras proyectar.
    pub triangles: usize,
    /// Triángulos descartados por estar orientados hacia atrás (Backface Culling).
    pub culled_backface: usize,
    /// Triángulos descartados por quedar fuera de la pantalla (Frustum Culling 2D).
    pub culled_frustum: usize,
    /// Triángulos que el rechazo temprano por Z se saltó enteros, sumando los doce tiles.
    ///
    /// # Es lo que hace visible de qué depende early-Z
    ///
    /// Un triángulo solo se puede saltar si el tile **ya** está cubierto del todo por geometría
    /// más cercana, así que el número depende por completo del **orden de dibujo**: con la
    /// geometría llegando de delante hacia atrás se salta mucho, y de atrás hacia adelante no se
    /// salta nada. Sin este contador, «early-Z no sirve» y «early-Z no ha llegado a activarse»
    /// se ven exactamente igual desde fuera.
    pub culled_early_z: usize,

    /// Triángulos descartados por quedar detrás del plano cercano.
    pub clipped_near: usize,
    /// Triángulos descartados porque la lista estaba llena.
    pub dropped: usize,
    /// Parejas triángulo-tile que no cupieron en el bin de su tile.
    ///
    /// Es un tope **distinto** de `dropped` y falla distinto: `dropped` es quedarse sin sitio en
    /// la lista global —agujeros repartidos por toda la imagen— y esto es quedarse sin sitio en un
    /// tile concreto, o sea un agujero en un rectángulo de 80×40 y no en el de al lado.
    pub bins_desbordados: u32,
    /// Órdenes de dibujo que no se pudieron resolver por falta del blob de assets.
    pub unresolved_cmds: usize,
    /// Mallas dibujadas que llevan textura y se han pintado sin ella.
    ///
    /// Es la medida de cuánto del frame está a medias. Ver `mesh_flags::TEXTURED`.
    pub textured_meshes: usize,
    /// Píxeles escritos de verdad, sumando los doce tiles.
    pub pixels: usize,
    /// Píxeles cubiertos por algún triángulo, antes del test de profundidad.
    ///
    /// Dividido entre [`FrameStats::pixels`] da el sobredibujado. El presupuesto del proyecto
    /// asume 2,5× (PERFORMANCE_GUIDE §2.1) y de ahí salen los cien ciclos por píxel: pasarse
    /// de ese factor no encarece un poco el frame, lo rompe.
    pub pixels_covered: usize,
    /// Cuántos de los doce tiles recibieron al menos un triángulo.
    pub tiles_touched: usize,
    /// El peor tile del frame, en píxeles cubiertos.
    ///
    /// **La media miente y el peor tile no.** El caso peor de un rasterizador por tiles lo
    /// marca el tile más cargado, no el promedio: es el que decide si el frame llega a tiempo
    /// (PERFORMANCE_GUIDE §3.4).
    pub worst_tile_covered: usize,
}

impl FrameStats {
    /// Todo a cero, utilizable en contexto constante.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            triangles: 0,
            culled_backface: 0,
            culled_frustum: 0,
            culled_early_z: 0,
            clipped_near: 0,
            dropped: 0,
            bins_desbordados: 0,

            unresolved_cmds: 0,
            textured_meshes: 0,
            pixels: 0,
            pixels_covered: 0,
            tiles_touched: 0,
            worst_tile_covered: 0,
        }
    }

    /// Sobredibujado: píxeles cubiertos por cada píxel que se queda en pantalla.
    ///
    /// Devuelve `0.0` si no se escribió nada, que es lo que hay que enseñar en un frame vacío
    /// en vez de una división entre cero.
    #[must_use]
    pub fn overdraw(&self) -> f32 {
        if self.pixels == 0 {
            0.0
        } else {
            self.pixels_covered as f32 / self.pixels as f32
        }
    }
}

impl Default for SoftwareRenderer {
    fn default() -> Self {
        Self::const_new()
    }
}

/// El renderizador recién creado, como constante.
///
/// **Existe para poder declararlo `static` en la placa.** Ocupa del orden de setenta
/// kilobytes; construirlo en la pila de `main` haría que el compilador pudiera materializar
/// una copia temporal del mismo tamaño antes de moverlo, y ciento cuarenta kilobytes de pila
/// transitorios no son algo que se quiera descubrir en la placa.
// Debe ser `const` y no `static` porque inicializa `static mut RENDER` en los binarios del target.
#[allow(unknown_lints, clippy::large_const_arrays)]
pub const RENDERIZADOR_INICIAL: SoftwareRenderer = SoftwareRenderer::const_new();

impl SoftwareRenderer {
    /// Crea un nuevo renderizador software.
    #[must_use]
    pub fn new() -> Self {
        Self::const_new()
    }

    /// El mismo constructor, utilizable en contexto constante.
    #[must_use]
    pub const fn const_new() -> Self {
        const DUMMY_TRI: ScreenTriangle = ScreenTriangle {
            v0: [0.0, 0.0, 0.0],
            v1: [0.0, 0.0, 0.0],
            v2: [0.0, 0.0, 0.0],
            color: 0,
            alpha: 255,
            layer: rm64_assets::Layer::Opaque as u8,
        };

        Self {
            tile_buffer: TileBuffer::const_new(),
            binning: TileBinning::const_new(),
            triangles: [DUMMY_TRI; MAX_VISIBLE_TRIS],
            uvs: [crate::binning::SIN_UV; MAX_VISIBLE_TRIS],
            hay_uv: false,
            triangle_count: 0,
            clear_color: 0x0000,
            sky_bottom: 0x0000,
            sky_yaw: 0,
            sky_pitch: 0,
            skybox_id: SIN_SKYBOX,
            // El viewport de rasterizado son 240×160, no los 320×240 de la consola: se
            // rasteriza pequeño y se escala 2× entero al panel (ADR-007, ADR-016).
            viewport: Viewport::centrado(
                crate::geometry::WIDTH as f32,
                crate::geometry::HEIGHT as f32,
            ),
            view_projection: Mat4::IDENTITY,
            view: Mat4::IDENTITY,
            projection: Mat4::IDENTITY,
            orden: [0; DrawList::CAPACITY],
            claves: [0.0; DrawList::CAPACITY],
            hay_translucido: false,
            hud_2d: rm64_assets::Hud2DList::new(),
            hay_hud: false,
            assets: None,
            texture_override: None,
            geometry_override: None,
            uv_scroll: [0, 0],
            backdrop: BackdropMode::Sky,
            transition: ScreenTransition::None,
            enable_backface_culling: false,
            enable_early_z: false,
            stats: FrameStats::new(),
        }
    }

    /// Activa o desactiva el descarte de caras traseras (Backface Culling).
    pub fn set_backface_culling(&mut self, enable: bool) {
        self.enable_backface_culling = enable;
    }

    /// Activa o desactiva el rechazo temprano por Z a nivel de tile (Early-Z).
    pub fn set_early_z(&mut self, enable: bool) {
        self.enable_early_z = enable;
    }

    /// Establece un color de fondo uniforme para limpiar los tiles (desactivando degradado y skybox).
    pub fn set_clear_color(&mut self, color: u16) {
        self.clear_color = color;
        self.sky_bottom = color;
        self.skybox_id = SIN_SKYBOX;
    }

    /// Establece un degradado vertical de cielo entre `top_rgb565` (cenit) y `bottom_rgb565`
    /// (horizonte) al limpiar cada tile (usado como respaldo cuando no hay skybox activo).
    pub fn set_sky_gradient(&mut self, top_rgb565: u16, bottom_rgb565: u16) {
        self.clear_color = top_rgb565;
        self.sky_bottom = bottom_rgb565;
        self.skybox_id = SIN_SKYBOX;
    }

    /// Selecciona un skybox panorámico `0..10` del blob junto con la orientación de cámara.
    /// Si el blob no incluye skyboxes (p. ej. en CI sin ROM), conserva automáticamente el degradado.
    pub fn set_skybox(&mut self, skybox_id: Option<u8>, cam_yaw: i16, cam_pitch: i16) {
        self.skybox_id = skybox_id.unwrap_or(SIN_SKYBOX);
        self.sky_yaw = cam_yaw;
        self.sky_pitch = cam_pitch;
    }

    /// Dónde se proyecta.
    #[must_use]
    pub const fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// Carga el blob de geometría.
    ///
    /// Sin él, [`Renderer::draw`] no puede resolver los `MeshRef` de las órdenes y se limita a
    /// contarlas.
    pub fn set_assets(&mut self, archive: AssetArchive<'static>) {
        self.assets = Some(archive);
    }

    /// Sustituye los bytes crudos del atlas RGB565 por un espejo en RAM/PSRAM de baja latencia.
    pub fn set_texture_override(&mut self, bytes: &'static [u8]) {
        self.texture_override = (!bytes.is_empty()).then_some(bytes);
    }

    /// Sustituye vértices, índices, mallas, luces y skyboxes en Flash XIP por espejos en PSRAM Octal.
    pub fn set_geometry_override(&mut self, mirror: GeometryMirror<'static>) {
        self.geometry_override = Some(mirror);
    }

    /// Fija el desplazamiento animado de coordenadas UV (`s10.5`) para superficies de agua/lava.
    pub fn set_uv_scroll(&mut self, du_s10_5: i16, dv_s10_5: i16) {
        self.uv_scroll = [du_s10_5, dv_s10_5];
    }

    /// Fija la cadena vista × proyección del frame.
    ///
    /// Va aparte de las órdenes porque es la misma para todas: componerla una vez por frame es
    /// lo que evita hacerlo por malla.
    pub fn set_view_projection(&mut self, m: Mat4) {
        self.view_projection = m;
    }

    /// Establece vista y proyección por separado, y su producto.
    ///
    /// **Es la que hay que usar si la escena lleva billboards.** Ver
    /// [`SoftwareRenderer::view`]: la matriz de billboard se construye desde la de cámara, y del
    /// producto ya hecho no se puede sacar.
    pub fn set_view_and_projection(&mut self, view: Mat4, projection: Mat4) {
        self.view = view;
        self.projection = projection;
        self.view_projection = view.mul(&projection);
    }

    /// Lo que costó el último frame.
    #[must_use]
    pub const fn stats(&self) -> FrameStats {
        // El contador de bins vive en el binning, que es quien lo sabe; se copia aquí al leer
        // para que quien mide tenga los dos topes en la misma estructura y no se le olvide uno.
        let mut s = self.stats;
        s.bins_desbordados = self.binning.desbordados();
        s
    }

    /// Cuántas parejas triángulo-tile va a procesar el rasterizado.
    ///
    /// # Por qué este número y no el de triángulos
    ///
    /// Porque el bucle de rasterizado corre **una vez por tile que el triángulo toca**, no una vez
    /// por triángulo. Dividir los ciclos entre los triángulos atribuye a cada uno el trabajo de
    /// sus copias y da un coste inflado; dividir entre las parejas da el coste de verdad.
    ///
    /// Con triángulos grandes la diferencia es enorme —uno que cruce la pantalla toca los doce— y
    /// con triángulos de diez píxeles casi ninguna. Justo por eso hay que medirlo en vez de
    /// suponerlo.
    #[must_use]
    pub fn pares_triangulo_tile(&self) -> usize {
        (0..crate::geometry::TILE_COUNT)
            .map(|t| self.binning.tile_len(t))
            .sum()
    }

    /// Cuántos triángulos hay en la lista del frame.
    #[must_use]
    pub const fn triangle_count(&self) -> usize {
        self.triangle_count
    }

    /// Transforma, proyecta y clasifica una malla.
    ///
    /// `mvp` es la cadena completa modelo → mundo → vista → proyección, ya compuesta. Se pasa
    /// hecha y no en tres matrices sueltas porque componerla una vez por malla es lo que evita
    /// hacerlo por vértice.
    ///
    /// `indices` va de tres en tres. Un resto que no complete un triángulo se ignora.
    ///
    /// # El recorte del plano cercano es un descarte, todavía
    ///
    /// Un triángulo con algún vértice detrás de la cámara **se descarta entero** en vez de
    /// partirse por el plano cercano. Es visible: un polígono grande desaparece de golpe al
    /// acercarse mucho, en lugar de quedarse cortado.
    ///
    /// Se hace así a propósito, y no por dejadez: dividir un triángulo genera hasta dos nuevos
    /// y obliga a un pool de vértices temporales con su propio presupuesto de memoria. Eso es
    /// una decisión de tamaño que hay que tomar con el perfilador delante, no antes. Lo que
    /// **no** es aceptable es no comprobarlo: sin la comprobación de W, lo que está a la
    /// espalda del jugador se proyecta espejado y delante, que es el artefacto clásico.
    pub fn draw_mesh(&mut self, mvp: &Mat4, verts: &[Vertex], indices: &[u16], color: u16) {
        self.draw_mesh_capa(mvp, verts, indices, color, 255, rm64_assets::Layer::Opaque);
    }

    /// Igual que [`SoftwareRenderer::draw_mesh`], con capa y opacidad explícitas.
    ///
    /// La capa viaja hasta el triángulo porque el binning lo separa de su malla: ver
    /// [`crate::binning::ScreenTriangle::layer`].
    pub fn draw_mesh_capa(
        &mut self,
        mvp: &Mat4,
        verts: &[Vertex],
        indices: &[u16],
        color: u16,
        alpha: u8,
        layer: rm64_assets::Layer,
    ) {
        for tri in indices.as_chunks::<3>().0 {
            let (Some(a), Some(b), Some(c)) = (
                verts.get(tri[0] as usize),
                verts.get(tri[1] as usize),
                verts.get(tri[2] as usize),
            ) else {
                continue;
            };

            let (Some(p0), Some(p1), Some(p2)) = (
                self.a_pantalla(mvp, a),
                self.a_pantalla(mvp, b),
                self.a_pantalla(mvp, c),
            ) else {
                self.stats.clipped_near += 1;
                continue;
            };

            if self.enable_backface_culling {
                // `Viewport::to_screen` invierte el eje Y hacia abajo, por lo que una cara frontal
                // antihoraria (CCW en 3D) proyecta a sentido horario en pantalla (`area < 0.0`) y
                // las caras traseras o degeneradas dan `area >= 0.0`.
                let area = (p1.x - p0.x) * (p2.y - p0.y) - (p1.y - p0.y) * (p2.x - p0.x);
                if area >= 0.0 {
                    self.stats.culled_backface += 1;
                    continue;
                }
            }

            self.push_triangle_con_uv(
                ScreenTriangle {
                    v0: [p0.x, p0.y, p0.z],
                    v1: [p1.x, p1.y, p1.z],
                    v2: [p2.x, p2.y, p2.z],
                    color,
                    alpha,
                    layer: layer as u8,
                },
                [a.uv, b.uv, c.uv],
            );
        }
    }

    /// Transforma, recorta en 3D homogéneo contra el plano cercano (`cz + cw >= 0.0`), proyecta y
    /// clasifica una malla.
    ///
    /// A diferencia de [`SoftwareRenderer::draw_mesh_capa`] (conservada intacta para los bancos
    /// sintéticos `Escena::muro` cuyo checksum histórico depende del descarte sin subdivisión),
    /// esta ruta parte con Sutherland-Hodgman en pila (`[ClipVert; 4]`, cero montón y cero SRAM
    /// extra) los polígonos grandes del suelo y paredes de SM64 que cruzan el plano cercano de la
    /// cámara en 1 o 2 triángulos visibles.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_mesh_recortada(
        &mut self,
        mvp: &Mat4,
        verts: &[Vertex],
        indices: &[u16],
        color: u16,
        alpha: u8,
        layer: rm64_assets::Layer,
        doble_cara: bool,
        usar_uv: bool,
    ) {
        self.draw_mesh_recortada_tex(
            mvp,
            verts,
            indices,
            color,
            alpha,
            layer,
            doble_cara,
            usar_uv,
            None,
            [0, 0],
        );
    }

    /// Igual que [`SoftwareRenderer::draw_mesh_recortada`], empaquetando el descriptor `tex_id`
    /// del atlas ROM en [`crate::binning::TriUv`] y escalando la profundidad a 15 bits.
    #[inline(never)]
    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn draw_mesh_recortada_tex(
        &mut self,
        mvp: &Mat4,
        verts: &[Vertex],
        indices: &[u16],
        color: u16,
        alpha: u8,
        layer: rm64_assets::Layer,
        doble_cara: bool,
        usar_uv: bool,
        tex_id: Option<u16>,
        uv_offset: [i16; 2],
    ) {
        let sesgo_z = if matches!(
            layer,
            rm64_assets::Layer::OpaqueDecal | rm64_assets::Layer::TransparentDecal
        ) {
            SESGO_Z_DECAL
        } else {
            0.0
        };
        let z_precisa = |z_scr: f32| crate::fmax(z_scr * ESCALA_Z_RECORTADA - sesgo_z, 0.0);

        for tri in indices.as_chunks::<3>().0 {
            let (Some(a), Some(b), Some(c)) = (
                verts.get(tri[0] as usize),
                verts.get(tri[1] as usize),
                verts.get(tri[2] as usize),
            ) else {
                continue;
            };

            let entrada = [
                Self::a_clip_scroll(mvp, a, usar_uv, uv_offset),
                Self::a_clip_scroll(mvp, b, usar_uv, uv_offset),
                Self::a_clip_scroll(mvp, c, usar_uv, uv_offset),
            ];
            let dist = [
                entrada[0].dist_near(),
                entrada[1].dist_near(),
                entrada[2].dist_near(),
            ];

            if dist[0] < 0.0 && dist[1] < 0.0 && dist[2] < 0.0 {
                self.stats.clipped_near += 1;
                continue;
            }

            let mut poli = [entrada[0]; 4];
            let n_verts = if dist[0] >= 0.0 && dist[1] >= 0.0 && dist[2] >= 0.0 {
                poli[0] = entrada[0];
                poli[1] = entrada[1];
                poli[2] = entrada[2];
                3
            } else {
                let mut n = 0_usize;
                for i in 0..3 {
                    let prev = (i + 2) % 3;
                    let (vp, dp) = (entrada[prev], dist[prev]);
                    let (vc, dc) = (entrada[i], dist[i]);
                    let prev_in = dp >= 0.0;
                    let curr_in = dc >= 0.0;

                    if prev_in != curr_in && n < 4 {
                        poli[n] = ClipVert::interpola(vp, vc, dp, dc);
                        n += 1;
                    }
                    if curr_in && n < 4 {
                        poli[n] = vc;
                        n += 1;
                    }
                }
                if n < 3 {
                    self.stats.clipped_near += 1;
                    continue;
                }
                n
            };

            let Some(p0) = self.clip_a_pantalla(poli[0]) else {
                self.stats.clipped_near += 1;
                continue;
            };
            let z0 = z_precisa(p0.z);

            for k in 1..(n_verts - 1) {
                let (Some(p1), Some(p2)) = (
                    self.clip_a_pantalla(poli[k]),
                    self.clip_a_pantalla(poli[k + 1]),
                ) else {
                    self.stats.clipped_near += 1;
                    continue;
                };

                if self.enable_backface_culling && !doble_cara {
                    let area = (p1.x - p0.x) * (p2.y - p0.y) - (p1.y - p0.y) * (p2.x - p0.x);
                    if area >= 0.0 {
                        self.stats.culled_backface += 1;
                        continue;
                    }
                }

                let min_x = crate::fmin(crate::fmin(p0.x, p1.x), p2.x);
                let max_x = crate::fmax(crate::fmax(p0.x, p1.x), p2.x);
                let min_y = crate::fmin(crate::fmin(p0.y, p1.y), p2.y);
                let max_y = crate::fmax(crate::fmax(p0.y, p1.y), p2.y);
                if max_x < 0.0
                    || min_x >= crate::geometry::WIDTH as f32
                    || max_y < 0.0
                    || min_y >= crate::geometry::HEIGHT as f32
                {
                    self.stats.culled_frustum += 1;
                    continue;
                }

                let uv = if usar_uv {
                    let crudas = [poli[0].uv, poli[k].uv, poli[k + 1].uv];
                    match tex_id {
                        Some(id) => crate::binning::pack_tri_uv(crudas, id),
                        None => crudas,
                    }
                } else {
                    crate::binning::SIN_UV
                };

                self.push_triangle_con_uv(
                    ScreenTriangle {
                        v0: [p0.x, p0.y, z0],
                        v1: [p1.x, p1.y, z_precisa(p1.z)],
                        v2: [p2.x, p2.y, z_precisa(p2.z)],
                        color,
                        alpha,
                        layer: layer as u8,
                    },
                    uv,
                );
            }
        }
    }

    /// Dibuja una malla sobre `&mut self` (un solo puntero base en `.rwtext` IRAM, `0` llamadas
    /// `callx8` en su bucle caliente) con matriz homogénea de pantalla premultiplicada, iluminación
    /// direccional Q8 y caché de `256` vértices proyectados (`[u8; 256]` + `MaybeUninit`).
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn draw_mesh_coloreada(
        &mut self,
        lights_slice: &[rm64_assets::LightDef],
        lights_count: u32,
        modelo: &Mat4,
        es_identidad: bool,
        mvp: &Mat4,
        verts: &[Vertex],
        indices: &[u16],
        vertex_tex: Option<&[u16]>,
        mat: Material,
        vcache_gens: &mut [u8; VCACHE_SLOTS],
        vcache_data: &mut [core::mem::MaybeUninit<CachedProjVert>; VCACHE_SLOTS],
        vcache_gen: u8,
    ) {
        let Material {
            normales,
            doble_cara,
            usar_uv,
            luz_malla,
            layer,
            uv_offset,
            sombra_decal,
            cromo_metal,
            translucido_alpha,
            opacidad_cmd,
            promediar_gouraud,
        } = mat;

        if indices.len() < 3 || verts.is_empty() || opacidad_cmd == Some(0) {
            return;
        }

        let pide_mezcla_cmd = translucido_alpha || opacidad_cmd.is_some_and(|a| a < 255);
        let capa_ef = if pide_mezcla_cmd && !layer.needs_blending() {
            rm64_assets::Layer::Transparent
        } else {
            layer
        };
        let sesgo_z = if matches!(
            capa_ef,
            rm64_assets::Layer::OpaqueDecal | rm64_assets::Layer::TransparentDecal
        ) {
            SESGO_Z_DECAL
        } else {
            0.0
        };

        let luz_malla_q8 = luz_malla.map(|(def, dir)| {
            (
                def,
                [
                    (dir[0] * 256.0) as i32,
                    (dir[1] * 256.0) as i32,
                    (dir[2] * 256.0) as i32,
                ],
            )
        });
        let cromo_dir = if cromo_metal {
            direccion_en_modelo_flag([46, 82, 70], modelo, es_identidad)
        } else {
            [0.0; 3]
        };
        let mut cache_luz = [(u16::MAX, rm64_assets::LightDef::default(), [0_i32; 3]); 4];
        let m = &mvp.0;
        let vp = self.viewport;
        const Z_HALF_SCALE: f32 = rm64_math::screen::DEPTH_SCALE * ESCALA_Z_RECORTADA; // 16352.0
        let mut ms = [[0.0_f32; 4]; 4];
        for k in 0..4 {
            let mw = m[k][3];
            ms[k][0] = m[k][0] * vp.half_width + mw * vp.center_x;
            ms[k][1] = -m[k][1] * vp.half_height + mw * vp.center_y;
            ms[k][2] = (m[k][2] + mw) * Z_HALF_SCALE;
            ms[k][3] = mw;
        }
        let vp_bounds = [
            vp.center_x - vp.half_width,
            vp.center_x + vp.half_width,
            vp.center_y - vp.half_height,
            vp.center_y + vp.half_height,
        ];
        let backface_on = self.enable_backface_culling && !doble_cara;
        let tris = indices.as_chunks::<3>().0;

        let mut near_queue = [core::mem::MaybeUninit::<u16>::uninit(); 64];
        let mut near_len = 0_usize;

        for (tri_ord, tri) in tris.iter().enumerate() {
            let (i0, i1, i2) = (tri[0], tri[1], tri[2]);
            let (Some(va), Some(vb), Some(vc)) = (
                verts.get(i0 as usize),
                verts.get(i1 as usize),
                verts.get(i2 as usize),
            ) else {
                continue;
            };

            let p0 = proyecta_vert_cacheado(
                vcache_gens,
                vcache_data,
                vcache_gen,
                i0,
                va,
                &ms,
                &vp_bounds,
                sesgo_z,
            );
            let p1 = proyecta_vert_cacheado(
                vcache_gens,
                vcache_data,
                vcache_gen,
                i1,
                vb,
                &ms,
                &vp_bounds,
                sesgo_z,
            );
            let p2 = proyecta_vert_cacheado(
                vcache_gens,
                vcache_data,
                vcache_gen,
                i2,
                vc,
                &ms,
                &vp_bounds,
                sesgo_z,
            );

            let and_out = p0.outcode & p1.outcode & p2.outcode;
            if and_out != 0 {
                if (and_out & OUT_NEAR) != 0 {
                    self.stats.clipped_near += 1;
                } else {
                    self.stats.culled_frustum += 1;
                }
                continue;
            }

            let or_out = p0.outcode | p1.outcode | p2.outcode;
            if (or_out & OUT_NEAR) != 0 {
                if near_len < near_queue.len() && tri_ord <= usize::from(u16::MAX) {
                    near_queue[near_len].write(tri_ord as u16);
                    near_len += 1;
                }
                continue;
            }

            if backface_on {
                let area = (p1.sx - p0.sx) * (p2.sy - p0.sy) - (p1.sy - p0.sy) * (p2.sx - p0.sx);
                if area >= 0.0 {
                    self.stats.culled_backface += 1;
                    continue;
                }
            }

            let min_x = crate::fmin(crate::fmin(p0.sx, p1.sx), p2.sx);
            let max_x = crate::fmax(crate::fmax(p0.sx, p1.sx), p2.sx);
            let min_y = crate::fmin(crate::fmin(p0.sy, p1.sy), p2.sy);
            let max_y = crate::fmax(crate::fmax(p0.sy, p1.sy), p2.sy);
            const LO_BIAS: f32 = 0.4999;
            const HI_BIAS: f32 = 0.5001;
            if max_x < LO_BIAS
                || min_x > (crate::geometry::WIDTH as f32 - LO_BIAS)
                || max_y < LO_BIAS
                || min_y > (crate::geometry::HEIGHT as f32 - LO_BIAS)
            {
                self.stats.culled_frustum += 1;
                continue;
            }
            let px_min_x = crate::fmax(min_x + LO_BIAS, 0.0) as usize;
            let px_max_x = ((max_x + HI_BIAS) as usize).min(crate::geometry::WIDTH);
            let px_min_y = crate::fmax(min_y + LO_BIAS, 0.0) as usize;
            let px_max_y = ((max_y + HI_BIAS) as usize).min(crate::geometry::HEIGHT);
            if px_min_x >= px_max_x || px_min_y >= px_max_y {
                continue;
            }

            let (mut color, mut alpha, tri_usa_uv, tex_id) = Self::material_triangulo(
                lights_slice,
                lights_count,
                modelo,
                es_identidad,
                cromo_dir,
                va,
                i0 as usize,
                vertex_tex,
                normales,
                usar_uv,
                luz_malla_q8,
                layer,
                sombra_decal,
                cromo_metal,
                translucido_alpha,
                &mut cache_luz,
            );
            if promediar_gouraud {
                let r = ((u16::from(va.color[0]) + u16::from(vb.color[0]) + u16::from(vc.color[0]))
                    / 3) as u8;
                let g = ((u16::from(va.color[1]) + u16::from(vb.color[1]) + u16::from(vc.color[1]))
                    / 3) as u8;
                let b = ((u16::from(va.color[2]) + u16::from(vb.color[2]) + u16::from(vc.color[2]))
                    / 3) as u8;
                color = rgb565([r, g, b, 255]);
            }
            if let Some(op) = opacidad_cmd {
                if op < 255 {
                    alpha = ((u16::from(alpha) * u16::from(op) + 255) >> 8) as u8;
                }
            }

            let uv = if tri_usa_uv {
                let crudas = [
                    [
                        va.uv[0].wrapping_add(uv_offset[0]),
                        va.uv[1].wrapping_add(uv_offset[1]),
                    ],
                    [
                        vb.uv[0].wrapping_add(uv_offset[0]),
                        vb.uv[1].wrapping_add(uv_offset[1]),
                    ],
                    [
                        vc.uv[0].wrapping_add(uv_offset[0]),
                        vc.uv[1].wrapping_add(uv_offset[1]),
                    ],
                ];
                match tex_id {
                    Some(id) => crate::binning::pack_tri_uv(crudas, id),
                    None => crudas,
                }
            } else {
                crate::binning::SIN_UV
            };

            self.push_triangle_con_uv_caja(
                ScreenTriangle {
                    v0: [p0.sx, p0.sy, p0.sz],
                    v1: [p1.sx, p1.sy, p1.sz],
                    v2: [p2.sx, p2.sy, p2.sz],
                    color,
                    alpha,
                    layer: capa_ef as u8,
                },
                uv,
                min_x,
                max_x,
                min_y,
                max_y,
            );
        }

        if near_len > 0 {
            for item in &near_queue[..near_len] {
                // SAFETY: las primeras `near_len` entradas fueron escritas con `write`.
                let tri_ord = unsafe { item.assume_init() } as usize;
                let Some(tri) = tris.get(tri_ord) else {
                    continue;
                };
                let (i0, i1, i2) = (tri[0], tri[1], tri[2]);
                let (Some(va), Some(vb), Some(vc)) = (
                    verts.get(i0 as usize),
                    verts.get(i1 as usize),
                    verts.get(i2 as usize),
                ) else {
                    continue;
                };
                let (mut color, mut alpha, tri_usa_uv, tex_id) = Self::material_triangulo(
                    lights_slice,
                    lights_count,
                    modelo,
                    es_identidad,
                    cromo_dir,
                    va,
                    i0 as usize,
                    vertex_tex,
                    normales,
                    usar_uv,
                    luz_malla_q8,
                    layer,
                    sombra_decal,
                    cromo_metal,
                    translucido_alpha,
                    &mut cache_luz,
                );
                if promediar_gouraud {
                    let r =
                        ((u16::from(va.color[0]) + u16::from(vb.color[0]) + u16::from(vc.color[0]))
                            / 3) as u8;
                    let g =
                        ((u16::from(va.color[1]) + u16::from(vb.color[1]) + u16::from(vc.color[1]))
                            / 3) as u8;
                    let b =
                        ((u16::from(va.color[2]) + u16::from(vb.color[2]) + u16::from(vc.color[2]))
                            / 3) as u8;
                    color = rgb565([r, g, b, 255]);
                }
                if let Some(op) = opacidad_cmd {
                    if op < 255 {
                        alpha = ((u16::from(alpha) * u16::from(op) + 255) >> 8) as u8;
                    }
                }
                self.draw_mesh_recortada_tex(
                    mvp, verts, tri, color, alpha, capa_ef, doble_cara, tri_usa_uv, tex_id,
                    uv_offset,
                );
            }
        }
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn material_triangulo(
        lights_slice: &[rm64_assets::LightDef],
        lights_count: u32,
        modelo: &Mat4,
        es_identidad: bool,
        cromo_dir: [f32; 3],
        v: &Vertex,
        v_idx: usize,
        vertex_tex: Option<&[u16]>,
        normales: bool,
        usar_uv: bool,
        luz_malla_q8: Option<(rm64_assets::LightDef, [i32; 3])>,
        layer: rm64_assets::Layer,
        sombra_decal: bool,
        cromo_metal: bool,
        translucido_alpha: bool,
        cache_luz: &mut [(u16, rm64_assets::LightDef, [i32; 3]); 4],
    ) -> (u16, u8, bool, Option<u16>) {
        let lit_alpha = if matches!(
            layer,
            rm64_assets::Layer::Transparent
                | rm64_assets::Layer::TransparentDecal
                | rm64_assets::Layer::TransparentInter
        ) && v.color[3] != 0
        {
            v.color[3]
        } else {
            255
        };
        let (mut color, mut alpha) = if cromo_metal {
            (ilumina_cromo_con_dir(cromo_dir, v.color), 255)
        } else if v.light != Vertex::SIN_LUZ {
            if let Some(slot) = Self::resuelve_luz_vertice_q8(
                lights_slice,
                v.light,
                modelo,
                es_identidad,
                cache_luz,
            ) {
                (ilumina_entero(&slot.1, slot.2, v.color), lit_alpha)
            } else {
                (GRIS_SIN_LUCES, lit_alpha)
            }
        } else if normales && lights_count == 0 {
            if let Some((def, dir_q8)) = luz_malla_q8 {
                (ilumina_entero(&def, dir_q8, v.color), lit_alpha)
            } else {
                (GRIS_SIN_LUCES, lit_alpha)
            }
        } else {
            (rgb565(v.color), v.color[3])
        };

        let tex_id = if usar_uv && !cromo_metal {
            match vertex_tex {
                Some(vt) => vt
                    .get(v_idx)
                    .copied()
                    .filter(|&id| id != rm64_assets::TextureDef::SIN_TEXTURA),
                None => None,
            }
        } else {
            None
        };
        let tri_usa_uv = usar_uv && !cromo_metal && (vertex_tex.is_none() || tex_id.is_some());

        if (layer == rm64_assets::Layer::TransparentDecal || sombra_decal) && alpha > 160 {
            alpha = 115;
            if !tri_usa_uv {
                color = 0x0841;
            }
        } else if translucido_alpha {
            alpha = alpha.min(125);
        }

        (color, alpha, tri_usa_uv, tex_id)
    }

    #[inline(always)]
    fn resuelve_luz_vertice_q8<'a>(
        lights_slice: &[rm64_assets::LightDef],
        light_id: u16,
        modelo: &Mat4,
        es_identidad: bool,
        cache: &'a mut [(u16, rm64_assets::LightDef, [i32; 3]); 4],
    ) -> Option<&'a (u16, rm64_assets::LightDef, [i32; 3])> {
        let slot = &mut cache[(light_id as usize) & 3];
        if slot.0 != light_id {
            let def = *lights_slice.get(light_id as usize)?;
            let dir = direccion_en_modelo_flag(def.dir, modelo, es_identidad);
            let dir_q8 = [
                (dir[0] * 256.0) as i32,
                (dir[1] * 256.0) as i32,
                (dir[2] * 256.0) as i32,
            ];
            *slot = (light_id, def, dir_q8);
        }
        Some(&*slot)
    }

    /// En qué orden dibujar las órdenes del frame, de delante hacia atrás.
    ///
    /// # Qué ahorra esto y qué NO ahorra
    ///
    /// Dibujando lo cercano primero, el Z-buffer ya está poblado cuando llega lo lejano y sus
    /// píxeles fallan el test. **Pero el píxel ya se ha rasterizado**: se ha interpolado su Z, se
    /// ha convertido a entero y se ha comparado. Lo único que se ahorra es la escritura de color
    /// y de profundidad.
    ///
    /// O sea que esto baja `written`, no `covered`, y el sobredibujado medido —2,43× en la escena
    /// del bench— es el cociente de los dos. Para bajar `covered` haría falta rechazar antes de
    /// rasterizar: un Z jerárquico por tile, o una pasada previa de profundidad. Eso es otro
    /// trabajo y esto no lo sustituye.
    ///
    /// # Sólo lo opaco se ordena
    ///
    /// Las capas translúcidas se mezclan con lo que ya hay detrás, así que su orden **es** el
    /// resultado: reordenarlas cambia la imagen. Se dejan al final y en el orden en que vinieron,
    /// que es lo que hace la referencia recorriendo sus ocho capas.
    ///
    /// # Sin asignar
    ///
    /// El orden vive en un array fijo del renderizador y `sort_unstable_by` ordena en el sitio
    /// (ADR-012). La clave es la profundidad en espacio de cámara del origen del modelo: una
    /// transformación por orden de dibujo, no por vértice.
    fn orden_de_dibujo(&mut self, list: &DrawList) -> usize {
        calcula_orden_de_dibujo(&self.view, list, Some(&mut self.claves), &mut self.orden)
    }

    /// La cadena completa de una malla que mira siempre a la cámara.
    ///
    /// # Qué se conserva de la transformada original y qué no
    ///
    /// De la orden de dibujo se toman **la posición y la escala**, y se tira la orientación: es
    /// justo lo que hace `mtxf_billboard`, que monta una rotación plana y le pega la traslación
    /// del objeto ya pasada por la cámara. Que el resultado esté en espacio de cámara es lo que
    /// obliga a componer aquí solo con la proyección y no con `view_projection`, que ya la
    /// llevaría aplicada dos veces.
    ///
    /// La escala se recupera como la longitud de la primera fila. Vale porque las escalas de este
    /// motor son uniformes —`GEO_SCALE` da un solo factor y `transformada` lo aplica a los tres
    /// ejes—; con escalas por eje habría que llevarla aparte en la orden.
    fn mvp_billboard(&self, modelo: &Mat4) -> Mat4 {
        mvp_billboard_con(&self.view, &self.projection, modelo)
    }

    /// Transforma un vértice del modelo a coordenadas homogéneas de recorte `(cx, cy, cz, cw)`.
    #[inline]
    fn a_clip(mvp: &Mat4, v: &Vertex, usar_uv: bool) -> ClipVert {
        Self::a_clip_scroll(mvp, v, usar_uv, [0, 0])
    }

    /// Igual que [`SoftwareRenderer::a_clip`], desplazando las coordenadas UV por `uv_offset`.
    #[inline]
    fn a_clip_scroll(mvp: &Mat4, v: &Vertex, usar_uv: bool, uv_offset: [i16; 2]) -> ClipVert {
        let (x, y, z) = (
            f32::from(v.pos[0]),
            f32::from(v.pos[1]),
            f32::from(v.pos[2]),
        );
        let m = &mvp.0;
        ClipVert {
            cx: x * m[0][0] + y * m[1][0] + z * m[2][0] + m[3][0],
            cy: x * m[0][1] + y * m[1][1] + z * m[2][1] + m[3][1],
            cz: x * m[0][2] + y * m[1][2] + z * m[2][2] + m[3][2],
            cw: x * m[0][3] + y * m[1][3] + z * m[2][3] + m[3][3],
            uv: if usar_uv {
                [
                    v.uv[0].wrapping_add(uv_offset[0]),
                    v.uv[1].wrapping_add(uv_offset[1]),
                ]
            } else {
                [0, 0]
            },
        }
    }

    /// Proyecta un vértice homogéneo ya recortado a coordenadas de pantalla.
    #[inline]
    fn clip_a_pantalla(&self, c: ClipVert) -> Option<Vec3f> {
        if c.cw <= 1e-4 {
            return None;
        }
        let inv_w = 1.0 / c.cw;
        Some(
            self.viewport
                .to_screen(Vec3f::new(c.cx * inv_w, c.cy * inv_w, c.cz * inv_w)),
        )
    }

    /// Un vértice del modelo a coordenadas de pantalla. `None` si queda detrás de la cámara.
    fn a_pantalla(&self, mvp: &Mat4, v: &Vertex) -> Option<Vec3f> {
        let c = Self::a_clip(mvp, v, false);
        if c.cw <= 0.0 {
            return None;
        }
        self.clip_a_pantalla(c)
    }

    /// Mete un triángulo ya proyectado en la lista del frame y lo clasifica por tiles.
    ///
    /// Al llenarse la lista **descarta y lleva la cuenta**, en vez de crecer o entrar en
    /// pánico (ADR-012 y CODING_GUIDELINES §4). Un frame que descarta es un frame que hay que
    /// mirar, y por eso el número sale en [`FrameStats`] en lugar de perderse.
    pub fn push_triangle(&mut self, tri: ScreenTriangle) {
        self.push_triangle_con_uv(tri, crate::binning::SIN_UV);
    }

    /// Igual que [`SoftwareRenderer::push_triangle`], con las UV del triángulo.
    ///
    /// Las UV van por separado porque viven en un array paralelo: ver `SoftwareRenderer::uvs`.
    /// Quien no dibuje mallas texturadas usa la otra y no paga nada.
    #[inline(always)]
    pub fn push_triangle_con_uv(&mut self, tri: ScreenTriangle, uv: crate::binning::TriUv) {
        let min_x = crate::fmin(crate::fmin(tri.v0[0], tri.v1[0]), tri.v2[0]);
        let max_x = crate::fmax(crate::fmax(tri.v0[0], tri.v1[0]), tri.v2[0]);
        let min_y = crate::fmin(crate::fmin(tri.v0[1], tri.v1[1]), tri.v2[1]);
        let max_y = crate::fmax(crate::fmax(tri.v0[1], tri.v1[1]), tri.v2[1]);
        self.push_triangle_con_uv_caja(tri, uv, min_x, max_x, min_y, max_y);
    }

    #[inline(always)]
    fn push_triangle_con_uv_caja(
        &mut self,
        tri: ScreenTriangle,
        uv: crate::binning::TriUv,
        min_x: f32,
        max_x: f32,
        min_y: f32,
        max_y: f32,
    ) {
        if self.triangle_count >= MAX_VISIBLE_TRIS {
            self.stats.dropped += 1;
            return;
        }

        let idx = self.triangle_count as u16;
        self.triangles[self.triangle_count] = tri;
        self.uvs[self.triangle_count] = uv;
        self.triangle_count += 1;
        self.stats.triangles += 1;
        let es_mezcla = raster::capa_mezcla(tri.layer);
        self.hay_translucido |= es_mezcla;
        // Una vez por triángulo al meterlo, no doce veces al rasterizarlo.
        self.hay_uv |= (uv[0][0] | uv[0][1] | uv[1][0] | uv[1][1] | uv[2][0] | uv[2][1]) != 0;

        let bin_tag = if es_mezcla { idx | BIN_TAG_MEZCLA } else { idx };
        if !self
            .binning
            .add_triangle_with_bbox(bin_tag, &tri, min_x, max_x, min_y, max_y)
        {
            self.stats.culled_frustum += 1;
        }
    }

    /// Rasteriza un tile individual de 80×40 píxeles.
    ///
    /// **Rasteriza**, no devuelve lo ya rasterizado. Si además hacen falta las cuentas de ese
    /// tile, la pareja correcta es [`SoftwareRenderer::render_tile_contado`] seguida de
    /// [`SoftwareRenderer::tile_buffer`] — llamar a las dos funciones de rasterizado hace el
    /// trabajo dos veces. Ver la nota de `tile_buffer`.
    pub fn render_tile(&mut self, tile_idx: usize) -> &TileBuffer {
        let _ = self.render_tile_contado(tile_idx);
        &self.tile_buffer
    }

    /// El tile que se rasterizó por última vez, **sin volver a rasterizarlo**.
    ///
    /// # Por qué existe
    ///
    /// El binario de la placa necesita las dos cosas: las cuentas del tile, para la telemetría
    /// del peor caso de §3.4, y sus píxeles, para volcarlos al panel. Sin este accesor la única
    /// forma de tenerlas era llamar a `render_tile_contado` y a `render_tile`, y eso rasterizaba
    /// **cada tile dos veces por frame** — que es exactamente lo que hacía, sobre el 98,9 % del
    /// coste del frame, hasta que se midió.
    ///
    /// El fallo no se veía en las cuentas porque también se duplicaban: ciclos y píxeles subían
    /// juntos y la razón entre ambos apenas se movía.
    #[must_use]
    pub const fn tile_buffer(&self) -> &TileBuffer {
        &self.tile_buffer
    }

    /// Igual que [`SoftwareRenderer::render_tile`], pero devuelve lo que costó ESE tile.
    ///
    /// # Por qué hace falta devolverlo y no basta con `stats()`
    ///
    /// Las cuentas del frame suman los doce tiles, así que un bench que quiera emparejar
    /// ciclos con píxeles **de un tile concreto** —que es lo que pide PERFORMANCE_GUIDE §3.4—
    /// no puede sacarlo de ahí. Restar el acumulado antes y después funciona para los píxeles
    /// escritos y no para el máximo, que no es una suma.
    ///
    /// Es un cambio de firma que no toca el bucle interior, así que no puede degradar lo que se
    /// está midiendo.
    pub fn render_tile_contado(&mut self, tile_idx: usize) -> raster::RasterStats {
        self.render_tile_corte::<{ raster::corte::TODO }>(tile_idx)
    }

    /// Igual, pero cortando el rasterizado en el punto que se le pida. Ver `raster::corte`.
    ///
    /// Existe para la ablación y no la usa nadie más. Con `TODO` es literalmente
    /// [`SoftwareRenderer::render_tile_contado`]: el genérico constante se resuelve al compilar y
    /// no deja ni una comparación en el binario que se embarca.
    pub fn render_tile_corte<const CORTE: u8>(&mut self, tile_idx: usize) -> raster::RasterStats {
        // **Préstamos disjuntos, y por eso la función es libre y no un método.**
        //
        // El búfer sale de `self` en préstamo mutable y todo lo demás en préstamo compartido. El
        // comprobador acepta eso sobre **campos** distintos; sobre `self` entero, no. Escribirlo
        // como `self.rasteriza_tile_en(idx, &mut self.tile_buffer)` no compila.
        // Antes del préstamo mutable: `ajustes()` toma `&self` entero, así que dentro de la
        // llamada chocaría con el búfer.
        let ajustes = self.ajustes();
        let atlas = self.atlas_activo();
        let tex_defs = self.tex_defs_activos();
        let skybox = self.skybox_activo();
        let archive = self.assets;
        let hud = self.hay_hud.then_some(&self.hud_2d);
        let cuentas = rasteriza_tile::<CORTE>(
            &mut self.tile_buffer,
            tile_idx,
            &self.binning,
            &self.triangles,
            &self.uvs,
            atlas,
            tex_defs,
            skybox,
            archive,
            hud,
            ajustes,
            None,
            None,
        );

        if self.binning.tile_len(tile_idx) > 0 {
            self.stats.tiles_touched += 1;
        }
        self.stats.pixels += cuentas.written;
        self.stats.pixels_covered += cuentas.covered;
        // Del tile y no de `cuentas`: se lee una vez por tile en vez de sumarse por triángulo.
        self.stats.culled_early_z += self.tile_buffer.culled_early_z as usize;
        self.stats.worst_tile_covered = self.stats.worst_tile_covered.max(cuentas.covered);

        cuentas
    }

    /// Rasteriza un tile en un búfer **prestado desde fuera**.
    ///
    /// # Es lo que hace posible el segundo núcleo
    ///
    /// Toma `&self` y no `&mut self`. Durante el rasterizado nada del frame cambia —los
    /// triángulos, las UV y el binning ya están escritos y solo se leen—, así que **dos núcleos
    /// pueden rasterizar tiles distintos a la vez** compartiendo esta referencia, cada uno con su
    /// propio [`TileBuffer`].
    ///
    /// Antes no se podía: el renderizador tenía un único búfer de tile dentro, así que dos
    /// núcleos rasterizando a la vez habrían escrito sobre el mismo. Los doce tiles siempre
    /// fueron independientes; lo que no lo era es el sitio donde se pintaban.
    ///
    /// No toca [`FrameStats`]: las cuentas vuelven en el valor de retorno y las suma quien
    /// coordina, que es el único que sabe qué tiles hizo cada núcleo.
    pub fn rasteriza_tile_en(&self, tile_idx: usize, tile: &mut TileBuffer) -> raster::RasterStats {
        self.rasteriza_tile_en_tmem(tile_idx, tile, None)
    }

    /// Cantidad de triángulos clasificados en el tile `tile_idx` (para planificación LPT Dual-Core).
    #[inline]
    #[must_use]
    pub fn tile_triangle_count(&self, tile_idx: usize) -> usize {
        self.binning.tile_len(tile_idx)
    }

    /// Igual que [`SoftwareRenderer::rasteriza_tile_en`], suministrando una caché `TMEM` (`4 KiB`)
    /// privada del núcleo en SRAM interna de 1 ciclo para eliminar fallos dispersos de PSRAM.
    pub fn rasteriza_tile_en_tmem(
        &self,
        tile_idx: usize,
        tile: &mut TileBuffer,
        tmem: Option<&mut TmemCache>,
    ) -> raster::RasterStats {
        self.rasteriza_tile_en_tmem_progreso(tile_idx, tile, tmem, None)
    }

    /// Igual que [`SoftwareRenderer::rasteriza_tile_en_tmem`], invocando periódicamente `progreso`
    /// cada 16 triángulos para mantener ocupado el canal QSPI GDMA del panel durante tiles densos.
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    pub fn rasteriza_tile_en_tmem_progreso(
        &self,
        tile_idx: usize,
        tile: &mut TileBuffer,
        tmem: Option<&mut TmemCache>,
        progreso: Option<&mut dyn FnMut()>,
    ) -> raster::RasterStats {
        rasteriza_tile::<{ raster::corte::TODO }>(
            tile,
            tile_idx,
            &self.binning,
            &self.triangles,
            &self.uvs,
            self.atlas_activo(),
            self.tex_defs_activos(),
            self.skybox_activo(),
            self.assets,
            self.hay_hud.then_some(&self.hud_2d),
            self.ajustes(),
            tmem,
            progreso,
        )
    }

    /// Dibuja una [`DrawList`] suministrando opcionalmente la malla dinámica deformada de Goddard.
    pub fn draw_with_dynamic(
        &mut self,
        list: &DrawList,
        dynamic_goddard: Option<(&[Vertex], &[u16])>,
    ) {
        self.backdrop = list.backdrop;
        self.transition = list.transition;
        for &elem in list.hud_2d.as_slice() {
            self.hud_2d.push(elem);
        }
        self.hay_hud = !self.hud_2d.is_empty();

        let Some(archive) = self.assets else {
            self.stats.unresolved_cmds += list.cmds().len();
            return;
        };

        let tiene_atlas = self.atlas_activo().is_some();
        let mirror = self.geometry_override;
        let lights_slice: &[rm64_assets::LightDef] = mirror
            .map(|gm| gm.lights)
            .or_else(|| archive.lights())
            .unwrap_or(&[]);
        let lights_count = archive.header().lights_count;
        let n = self.orden_de_dibujo(list);
        let mut vcache_gens = [0_u8; VCACHE_SLOTS];
        let mut vcache_data = [core::mem::MaybeUninit::<CachedProjVert>::uninit(); VCACHE_SLOTS];
        let mut vcache_gen: u8 = 0;

        for k in 0..n {
            let Some(cmd) = list.cmds().get(self.orden[k] as usize) else {
                continue;
            };
            vcache_gen = vcache_gen.wrapping_add(1);
            if vcache_gen == 0 {
                vcache_gens.fill(0);
                vcache_gen = 1;
            }

            if cmd.mesh == DYNAMIC_GODDARD_MESH {
                let Some((g_verts, g_indices)) = dynamic_goddard else {
                    self.stats.unresolved_cmds += 1;
                    continue;
                };
                let es_id = es_matriz_identidad(&cmd.transform);
                let modelo = Mat4(cmd.transform);
                let mvp = mul_afin_o_completo(&modelo, &self.view_projection);
                self.draw_mesh_coloreada(
                    lights_slice,
                    lights_count,
                    &modelo,
                    es_id,
                    &mvp,
                    g_verts,
                    g_indices,
                    None,
                    Material {
                        normales: false,
                        doble_cara: false,
                        usar_uv: false,
                        luz_malla: None,
                        layer: cmd.layer,
                        uv_offset: [0, 0],
                        sombra_decal: false,
                        cromo_metal: false,
                        translucido_alpha: false,
                        opacidad_cmd: cmd.material.opacity_override(),
                        promediar_gouraud: true,
                    },
                    &mut vcache_gens,
                    &mut vcache_data,
                    vcache_gen,
                );
                continue;
            }

            let (cabecera, verts, indices, vertex_tex) = if let Some(gm) = mirror {
                let Some(cab) = gm.meshes.get(cmd.mesh.0 as usize) else {
                    self.stats.unresolved_cmds += 1;
                    continue;
                };
                let vs = cab.vertex_start as usize;
                let ve = vs.saturating_add(cab.vertex_count as usize);
                let is = cab.index_start as usize;
                let ie = is.saturating_add(cab.index_count as usize);
                let (Some(v_s), Some(i_s)) = (gm.vertices.get(vs..ve), gm.indices.get(is..ie))
                else {
                    self.stats.unresolved_cmds += 1;
                    continue;
                };
                let vt_s = gm.vertex_tex.and_then(|vt| vt.get(vs..ve));
                (Some(cab), v_s, i_s, vt_s)
            } else {
                let Some((v_s, i_s)) = archive.mesh(cmd.mesh) else {
                    self.stats.unresolved_cmds += 1;
                    continue;
                };
                let cab = archive.meshes().and_then(|m| m.get(cmd.mesh.0 as usize));
                let vt_s = archive.mesh_vertex_textures(cmd.mesh);
                (cab, v_s, i_s, vt_s)
            };

            let banderas = cabecera.map_or(0, |m| m.flags);
            let normales = banderas & mesh_flags::NORMALS != 0;
            let texturada = banderas & mesh_flags::TEXTURED != 0;
            let es_billboard = cmd.flags & rm64_assets::draw_flags::BILLBOARD != 0;
            let es_ortho = cmd.flags & rm64_assets::draw_flags::ORTHO_320X240 != 0;
            let doble_cara = (banderas & mesh_flags::TWO_SIDED != 0)
                || es_billboard
                || es_ortho
                || cmd.layer == rm64_assets::Layer::Alpha;

            let es_identidad = es_matriz_identidad(&cmd.transform);
            let modelo = Mat4(cmd.transform);
            let mvp = if es_ortho {
                if es_identidad {
                    matriz_ortho_320x240()
                } else {
                    mul_afin_o_completo(&modelo, &matriz_ortho_320x240())
                }
            } else if !es_billboard {
                if es_identidad {
                    self.view_projection
                } else {
                    mul_afin_o_completo(&modelo, &self.view_projection)
                }
            } else {
                self.mvp_billboard(&modelo)
            };

            if !es_billboard && !es_ortho && !verts.is_empty() && indices.len() >= 12 {
                if let Some(bounds) = mirror
                    .and_then(|gm| gm.mesh_bounds)
                    .and_then(|bs| bs.get(cmd.mesh.0 as usize))
                {
                    if aabb_fuera_de_frustum(&mvp.0, bounds) {
                        self.stats.culled_frustum += indices.len() / 3;
                        continue;
                    }
                }
            }

            let luz_malla = cabecera
                .and_then(|m| {
                    if m.light == rm64_assets::MeshHeader::SIN_LUZ {
                        None
                    } else {
                        lights_slice.get(m.light as usize)
                    }
                })
                .map(|l| (*l, direccion_en_modelo_flag(l.dir, &modelo, es_identidad)));
            if texturada {
                self.stats.textured_meshes += 1;
            }
            let uv_offset = if cmd.flags & rm64_assets::draw_flags::UV_SCROLL != 0 {
                self.uv_scroll
            } else {
                [0, 0]
            };
            let sombra_decal = cmd.flags & rm64_assets::draw_flags::SHADOW_DECAL != 0;
            let cromo_metal = cmd.flags & rm64_assets::draw_flags::CHROME_METAL != 0;
            let translucido_alpha = cmd.flags & rm64_assets::draw_flags::TRANSLUCENT_ALPHA != 0;
            let opacidad_cmd = cmd.material.opacity_override();
            if opacidad_cmd == Some(0) {
                continue;
            }
            let mat = Material {
                normales,
                doble_cara,
                usar_uv: tiene_atlas && (texturada || vertex_tex.is_some()),
                luz_malla,
                layer: cmd.layer,
                uv_offset,
                sombra_decal,
                cromo_metal,
                translucido_alpha,
                opacidad_cmd,
                promediar_gouraud: false,
            };

            self.draw_mesh_coloreada(
                lights_slice,
                lights_count,
                &modelo,
                es_identidad,
                &mvp,
                verts,
                indices,
                vertex_tex,
                mat,
                &mut vcache_gens,
                &mut vcache_data,
                vcache_gen,
            );
        }

        self.finaliza_bins_opacos();
    }

    /// Proyecta, ilumina y clasifica en bins una [`DrawList`] usando un [`PreparaDibujo`] ya
    /// construido en Core 0, dejando la ordenación `O(N)` de bins opacos ([`Self::finaliza_bins_opacos`])
    /// para ejecutarla en Core 1 en paralelo con el siguiente `step_and_build`.
    pub fn draw_con_preparado_sin_ordenar_bins(
        &mut self,
        list: &DrawList,
        prep: &PreparaDibujo,
        dynamic_goddard: Option<(&[Vertex], &[u16])>,
    ) {
        self.view = prep.view;
        self.projection = prep.projection;
        self.view_projection = prep.view_projection;
        self.backdrop = list.backdrop;
        self.transition = list.transition;
        for &elem in list.hud_2d.as_slice() {
            self.hud_2d.push(elem);
        }
        self.hay_hud = !self.hud_2d.is_empty();

        let Some(archive) = self.assets else {
            self.stats.unresolved_cmds += list.cmds().len();
            return;
        };

        let n = prep.len.min(DrawList::CAPACITY);
        self.orden[..n].copy_from_slice(&prep.orden[..n]);
        self.stats.culled_frustum += prep.culled_frustum_tris;

        let tiene_atlas = self.atlas_activo().is_some();
        let mirror = self.geometry_override;
        let lights_slice: &[rm64_assets::LightDef] = mirror
            .map(|gm| gm.lights)
            .or_else(|| archive.lights())
            .unwrap_or(&[]);
        let lights_count = archive.header().lights_count;
        let mut vcache_gens = [0_u8; VCACHE_SLOTS];
        let mut vcache_data = [core::mem::MaybeUninit::<CachedProjVert>::uninit(); VCACHE_SLOTS];
        let mut vcache_gen: u8 = 0;

        for k in 0..n {
            if prep.descartada[k] {
                continue;
            }
            let Some(cmd) = list.cmds().get(prep.orden[k] as usize) else {
                continue;
            };
            vcache_gen = vcache_gen.wrapping_add(1);
            if vcache_gen == 0 {
                vcache_gens.fill(0);
                vcache_gen = 1;
            }

            let es_identidad = prep.es_identidad[k];
            let modelo = Mat4(cmd.transform);
            let mvp = &prep.mvps[k];

            if cmd.mesh == DYNAMIC_GODDARD_MESH {
                let Some((g_verts, g_indices)) = dynamic_goddard else {
                    self.stats.unresolved_cmds += 1;
                    continue;
                };
                self.draw_mesh_coloreada(
                    lights_slice,
                    lights_count,
                    &modelo,
                    es_identidad,
                    mvp,
                    g_verts,
                    g_indices,
                    None,
                    Material {
                        normales: false,
                        doble_cara: false,
                        usar_uv: false,
                        luz_malla: None,
                        layer: cmd.layer,
                        uv_offset: [0, 0],
                        sombra_decal: false,
                        cromo_metal: false,
                        translucido_alpha: false,
                        opacidad_cmd: cmd.material.opacity_override(),
                        promediar_gouraud: true,
                    },
                    &mut vcache_gens,
                    &mut vcache_data,
                    vcache_gen,
                );
                continue;
            }

            let (cabecera, verts, indices, vertex_tex, necesita_test_aabb) =
                if let Some(gm) = mirror {
                    let Some(cab) = gm.meshes.get(cmd.mesh.0 as usize) else {
                        self.stats.unresolved_cmds += 1;
                        continue;
                    };
                    let vs = cab.vertex_start as usize;
                    let ve = vs.saturating_add(cab.vertex_count as usize);
                    let is = cab.index_start as usize;
                    let ie = is.saturating_add(cab.index_count as usize);
                    let (Some(v_s), Some(i_s)) = (gm.vertices.get(vs..ve), gm.indices.get(is..ie))
                    else {
                        self.stats.unresolved_cmds += 1;
                        continue;
                    };
                    let vt_s = gm.vertex_tex.and_then(|vt| vt.get(vs..ve));
                    (Some(cab), v_s, i_s, vt_s, false)
                } else {
                    let Some((v_s, i_s)) = archive.mesh(cmd.mesh) else {
                        self.stats.unresolved_cmds += 1;
                        continue;
                    };
                    let cab = archive.meshes().and_then(|m| m.get(cmd.mesh.0 as usize));
                    let vt_s = archive.mesh_vertex_textures(cmd.mesh);
                    (cab, v_s, i_s, vt_s, true)
                };

            let banderas = cabecera.map_or(0, |m| m.flags);
            let normales = banderas & mesh_flags::NORMALS != 0;
            let texturada = banderas & mesh_flags::TEXTURED != 0;
            let es_billboard = cmd.flags & rm64_assets::draw_flags::BILLBOARD != 0;
            let es_ortho = cmd.flags & rm64_assets::draw_flags::ORTHO_320X240 != 0;
            let doble_cara = (banderas & mesh_flags::TWO_SIDED != 0)
                || es_billboard
                || es_ortho
                || cmd.layer == rm64_assets::Layer::Alpha;

            if necesita_test_aabb
                && !es_billboard
                && !es_ortho
                && !verts.is_empty()
                && indices.len() >= 12
            {
                if let Some(bounds) = mirror
                    .and_then(|gm| gm.mesh_bounds)
                    .and_then(|bs| bs.get(cmd.mesh.0 as usize))
                {
                    if aabb_fuera_de_frustum(&mvp.0, bounds) {
                        self.stats.culled_frustum += indices.len() / 3;
                        continue;
                    }
                }
            }

            let luz_malla = cabecera
                .and_then(|m| {
                    if m.light == rm64_assets::MeshHeader::SIN_LUZ {
                        None
                    } else {
                        lights_slice.get(m.light as usize)
                    }
                })
                .map(|l| (*l, direccion_en_modelo_flag(l.dir, &modelo, es_identidad)));
            if texturada {
                self.stats.textured_meshes += 1;
            }
            let uv_offset = if cmd.flags & rm64_assets::draw_flags::UV_SCROLL != 0 {
                self.uv_scroll
            } else {
                [0, 0]
            };
            let sombra_decal = cmd.flags & rm64_assets::draw_flags::SHADOW_DECAL != 0;
            let cromo_metal = cmd.flags & rm64_assets::draw_flags::CHROME_METAL != 0;
            let translucido_alpha = cmd.flags & rm64_assets::draw_flags::TRANSLUCENT_ALPHA != 0;
            let opacidad_cmd = cmd.material.opacity_override();
            if opacidad_cmd == Some(0) {
                continue;
            }
            let mat = Material {
                normales,
                doble_cara,
                usar_uv: tiene_atlas && (texturada || vertex_tex.is_some()),
                luz_malla,
                layer: cmd.layer,
                uv_offset,
                sombra_decal,
                cromo_metal,
                translucido_alpha,
                opacidad_cmd,
                promediar_gouraud: false,
            };

            self.draw_mesh_coloreada(
                lights_slice,
                lights_count,
                &modelo,
                es_identidad,
                mvp,
                verts,
                indices,
                vertex_tex,
                mat,
                &mut vcache_gens,
                &mut vcache_data,
                vcache_gen,
            );
        }
    }

    /// Ejecuta la ordenación `O(N)` frente-a-fondo + agrupación por `tex_id` de los bins opacos.
    #[inline]
    pub fn finaliza_bins_opacos(&mut self) {
        if self.enable_early_z && self.triangle_count > 16 {
            self.ordena_bins_opacos_frente_a_fondo();
        }
    }

    /// Reordena establemente en $O(N)$ el prefijo opaco de cada tile combinando 8 bandas
    /// logarítmicas de distancia en vista (`near = 100`, `far = 20 000`: `d <= 470`, `470..870`,
    /// `870..1 450`, `1 450..2 325`, `2 325..3 595`, `3 595..5 635`, `5 635..8 810`, `> 8 810 u`)
    /// con agrupación secundaria por `tex_id` (`6` subcubetas por banda en `1..=48`, y `15`
    /// subcubetas de `tex_id` en `49..=63` para `OpaqueDecal`/`Alpha`).
    ///
    /// Así Mario (`~350 u`) y el puente cercano (`400..850 u`) jamás quedan detrás de fachadas a
    /// `1 450 u` que antes compartían una única banda gruesa `rem >= 1 800`, llenando el Z-buffer
    /// de delante hacia atrás para Early-Z sin provocar *thrashing* en `TMEM`.
    #[cfg_attr(
        target_arch = "xtensa",
        unsafe(link_section = ".rwtext"),
        inline(never)
    )]
    fn ordena_bins_opacos_frente_a_fondo(&mut self) {
        use core::mem::MaybeUninit;

        let total_tris = self.triangle_count.min(MAX_VISIBLE_TRIS);
        let mut buckets = [MaybeUninit::<u8>::uninit(); MAX_VISIBLE_TRIS];
        for ((b_dst, tri), uv) in buckets[..total_tris]
            .iter_mut()
            .zip(&self.triangles[..total_tris])
            .zip(&self.uvs[..total_tris])
        {
            let raw_id = u32::from(
                ((uv[0][0] as u16) & 3)
                    | (((uv[0][1] as u16) & 3) << 2)
                    | (((uv[1][0] as u16) & 3) << 4)
                    | (((uv[1][1] as u16) & 3) << 6)
                    | (((uv[2][0] as u16) & 3) << 8)
                    | (((uv[2][1] as u16) & 3) << 10),
            );
            let tex_h = raw_id.wrapping_mul(40_503) & 0xFFFF;

            let z0 = tri.v0[2];
            let z1 = tri.v1[2];
            let z2 = tri.v2[2];
            let min_z = z0.min(z1).min(z2);
            let avg_z = (z0 + z1 + z2) * (1.0 / 3.0);
            let eff_z = (min_z + avg_z) * 0.5;
            let z_u32 = crate::fclamp(eff_z, 0.0, 32_704.0) as u32;
            let rem = 32_705_u32 - z_u32;

            let b = if tri.layer == rm64_assets::Layer::Force as u8 {
                0
            } else if tri.layer == rm64_assets::Layer::Opaque as u8
                || tri.layer == rm64_assets::Layer::OpaqueInter as u8
            {
                let band: u32 = if rem >= 6_800 {
                    0
                } else if rem >= 3_600 {
                    1
                } else if rem >= 2_100 {
                    2
                } else if rem >= 1_250 {
                    3
                } else if rem >= 750 {
                    4
                } else if rem >= 420 {
                    5
                } else if rem >= 210 {
                    6
                } else {
                    7
                };
                (1 + band * 6 + ((tex_h * 6) >> 16)) as u8
            } else {
                // Ordenar también `Layer::Alpha` / `OpaqueDecal` en 5 bandas de profundidad × 3
                // subcubetas de textura (`49..=63`) para recortar sobredibujo en arcos y rocas de JRB.
                let alpha_band: u32 = if rem >= 4_200 {
                    0
                } else if rem >= 1_800 {
                    1
                } else if rem >= 800 {
                    2
                } else if rem >= 320 {
                    3
                } else {
                    4
                };
                (49 + alpha_band * 3 + ((tex_h * 3) >> 16)) as u8
            };
            b_dst.write(b);
        }

        let mut scratch = [MaybeUninit::<u16>::uninit(); crate::budget::BIN_CAPACITY];
        for tile_idx in 0..TILE_COUNT {
            let bin = self.binning.get_tile_triangles_mut(tile_idx);
            let op_len = bin
                .iter()
                .take_while(|&&raw| (raw & BIN_TAG_MEZCLA) == 0)
                .count();
            if op_len <= 4 {
                continue;
            }

            let mut hist = [0_u16; 64];
            for &raw in &bin[..op_len] {
                let tri_idx = raw as usize;
                // SAFETY: todo `raw` sin `BIN_TAG_MEZCLA` proviene de `push_triangle_con_uv` con
                // `idx < total_tris`, y `buckets[..total_tris]` fue inicializado arriba (`0..=63`).
                let b = if tri_idx < total_tris {
                    unsafe { (buckets[tri_idx].assume_init() as usize) & 63 }
                } else {
                    63
                };
                hist[b] += 1;
            }
            let mut acc = 0_u16;
            for h in &mut hist {
                let c = *h;
                *h = acc;
                acc += c;
            }
            for &raw in &bin[..op_len] {
                let tri_idx = raw as usize;
                // SAFETY: misma invariante `tri_idx < total_tris`.
                let b = if tri_idx < total_tris {
                    unsafe { (buckets[tri_idx].assume_init() as usize) & 63 }
                } else {
                    63
                };
                let pos = hist[b] as usize;
                scratch[pos].write(raw);
                hist[b] += 1;
            }
            // SAFETY: `hist` particiona exactamente los `op_len` elementos de `bin[..op_len]`, por
            // lo que cada posición `0..op_len` de `scratch` ha sido escrita mediante `write(raw)`.
            let sorted =
                unsafe { core::slice::from_raw_parts(scratch.as_ptr().cast::<u16>(), op_len) };
            bin[..op_len].copy_from_slice(sorted);
        }
    }

    /// Devuelve el atlas de texturas solo cuando el blob cargado contiene píxeles (`textures_size > 0`).
    fn atlas_activo(&self) -> Option<rm64_assets::TextureAtlas<'static>> {
        if let Some(bytes) = self.texture_override {
            if !bytes.is_empty() {
                return Some(rm64_assets::TextureAtlas::new(bytes));
            }
        }
        let archive = self.assets?;
        if archive.header().textures_size == 0 {
            return None;
        }
        let bytes = archive.textures()?;
        if bytes.is_empty() {
            None
        } else {
            Some(rm64_assets::TextureAtlas::new(bytes))
        }
    }

    /// Devuelve la tabla de descriptores `TextureDef` desde PSRAM Octal (si está espejada) o Flash.
    fn tex_defs_activos(&self) -> Option<&'static [rm64_assets::TextureDef]> {
        if let Some(gm) = self.geometry_override {
            if let Some(defs) = gm.tex_defs {
                if !defs.is_empty() {
                    return Some(defs);
                }
            }
        }
        let defs = self.assets?.tex_defs()?;
        (!defs.is_empty()).then_some(defs)
    }

    /// Devuelve el slice `128×128` RGB565 del skybox activo si existe en el blob o en PSRAM Octal.
    fn skybox_activo(&self) -> Option<&'static [u16]> {
        if self.skybox_id == SIN_SKYBOX {
            return None;
        }
        if let Some(gm) = self.geometry_override {
            if self.skybox_id < gm.skyboxes_count {
                if let Some(skys) = gm.skyboxes {
                    let ini = (self.skybox_id as usize) * rm64_assets::SKYBOX_PIXELS;
                    let fin = ini + rm64_assets::SKYBOX_PIXELS;
                    if let Some(s) = skys.get(ini..fin) {
                        return Some(s);
                    }
                }
            }
        }
        self.assets?.skybox(self.skybox_id)
    }

    /// Lo que el rasterizado necesita saber del frame y no está en los arrays.
    const fn ajustes(&self) -> Ajustes {
        Ajustes {
            clear_color: self.clear_color,
            sky_bottom: self.sky_bottom,
            sky_yaw: self.sky_yaw,
            sky_pitch: self.sky_pitch,
            early_z: self.enable_early_z,
            hay_uv: self.hay_uv,
            hay_translucido: self.hay_translucido,
            backdrop: self.backdrop,
            transition: self.transition,
        }
    }

    /// Si el frame trae alguna malla texturada.
    ///
    /// Existe para poder **fijar en una prueba** que la escena del bench no toca el array
    /// paralelo de UV: si algún día lo tocara, el número que se compara con el histórico dejaría
    /// de medir lo mismo sin que nadie lo notara.
    #[must_use]
    pub const fn hay_uv(&self) -> bool {
        self.hay_uv
    }

    /// Suma XOR de los colores del tile activo.
    ///
    /// # Existe para que el compilador no borre el rasterizado
    ///
    /// Con `opt-level = 3` y LTO, si nadie lee nunca el búfer de color, LLVM puede eliminar las
    /// escrituras por ser inobservables. Un bench así mediría **el bucle vacío** y daría un
    /// número espectacular y falso.
    ///
    /// Leer el resultado obliga a que las escrituras existan. Cuesta unos pocos miles de ciclos
    /// por tile, así que se llama **fuera** de la ventana medida.
    #[must_use]
    pub fn checksum_tile(&self) -> u32 {
        let mut x = 0_u32;
        for &c in &self.tile_buffer.color {
            x ^= u32::from(c);
            x = x.rotate_left(1);
        }
        x
    }
}

impl Renderer for SoftwareRenderer {
    fn begin_frame(&mut self) {
        self.triangle_count = 0;
        self.binning.clear();
        self.stats = FrameStats::new();
        self.hay_translucido = false;
        // Igual que la de arriba: sin esto, el primer frame con una malla texturada dejaría la
        // bandera encendida para siempre y todos los demás pagarían el array paralelo.
        self.hay_uv = false;
        self.hud_2d.clear();
        self.hay_hud = false;
        self.backdrop = BackdropMode::Sky;
        self.transition = ScreenTransition::None;
    }

    fn draw(&mut self, list: &DrawList) {
        self.draw_with_dynamic(list, None);
    }

    fn end_frame(&mut self) {
        // En el target, este método dispara la tubería DMA para los 12 tiles (ADR-016 y ADR-017).
        for tile_idx in 0..TILE_COUNT {
            let _buffer = self.render_tile(tile_idx);
        }
    }
}

/// Con qué se pinta una malla: de dónde sale su color y en qué capa va.
///
/// Existe porque los cuatro viajaban sueltos hasta el rasterizador y ya eran demasiados. Son una
/// sola cosa —el material resuelto de la malla— y separarlos invitaba a pasarlos en otro orden.
#[derive(Clone, Copy)]
struct Material {
    /// Los cuatro bytes del vértice son una normal si `Vertex::light == SIN_LUZ`.
    normales: bool,
    /// La malla debe dibujarse por ambas caras (sin Backface Culling).
    doble_cara: bool,
    /// Si se deben propagar coordenadas UV hacia el muestreador de atlas.
    usar_uv: bool,
    /// Luz de cabecera de la malla como respaldo, con dirección en espacio de modelo.
    luz_malla: Option<(rm64_assets::LightDef, [f32; 3])>,
    /// La capa de render.
    layer: rm64_assets::Layer,
    /// Desplazamiento UV dinámico (`s10.5`) para agua/lava/cascadas.
    uv_offset: [i16; 2],
    /// Marca explícita de calcomanía de sombra suave.
    sombra_decal: bool,
    /// Sombreado metálico cromado (`Metal Mario`).
    cromo_metal: bool,
    /// Mezcla translúcida al 50 % (`Vanish Cap Mario`, fantasmas `Boo` y fundidos).
    translucido_alpha: bool,
    /// Opacidad explícita `0..=255` codificada en [`rm64_assets::MaterialRef`] (`0 B` SRAM).
    opacidad_cmd: Option<u8>,
    /// Promedia `(va + vb + vc) / 3` en `DYNAMIC_GODDARD_MESH` para eliminar escalones planos (`INT-21`).
    promediar_gouraud: bool,
}

/// Matriz ortográfica `dl_proj_mtx_fullscreen` (`0..320` en X, `0..240` en Y hacia arriba).
const fn matriz_ortho_320x240() -> Mat4 {
    Mat4([
        [2.0 / 320.0, 0.0, 0.0, 0.0],
        [0.0, 2.0 / 240.0, 0.0, 0.0],
        [0.0, 0.0, -0.01, 0.0],
        [-1.0, -1.0, -0.95, 1.0],
    ])
}

fn mvp_billboard_con(view: &Mat4, projection: &Mat4, modelo: &Mat4) -> Mat4 {
    let m = &modelo.0;
    let pos = Vec3f::new(m[3][0], m[3][1], m[3][2]);
    let escala = Vec3f::new(m[0][0], m[0][1], m[0][2]).length();
    view.billboard(pos, 0)
        .scale_vec3f(Vec3f::new(escala, escala, escala))
        .mul(projection)
}

fn calcula_orden_de_dibujo(
    view: &Mat4,
    list: &DrawList,
    mut claves_out: Option<&mut [f32; DrawList::CAPACITY]>,
    orden_out: &mut [u16; DrawList::CAPACITY],
) -> usize {
    let n = list.cmds().len().min(DrawList::CAPACITY);
    let mut keys = [0_u64; DrawList::CAPACITY];
    let cmds = list.cmds();
    let v = &view.0;

    for (i, cmd) in cmds.iter().take(n).enumerate() {
        let m = &cmd.transform;
        let z = m[3][0] * v[0][2] + m[3][1] * v[1][2] + m[3][2] * v[2][2] + v[3][2];
        if let Some(cl) = claves_out.as_deref_mut() {
            cl[i] = z;
        }
        orden_out[i] = i as u16;

        let capa = cmd.layer;
        let fundido_cmd = cmd.material.opacity_override().is_some_and(|a| a < 255)
            || (cmd.flags & rm64_assets::draw_flags::TRANSLUCENT_ALPHA != 0);
        let banda: u64 = if fundido_cmd || raster::capa_mezcla(capa as u8) {
            2
        } else if matches!(
            capa,
            rm64_assets::Layer::OpaqueDecal | rm64_assets::Layer::Alpha
        ) {
            1
        } else {
            0
        };
        let z_key: u64 = if banda == 2 {
            0
        } else {
            let bits = z.to_bits();
            let asc = if (bits & 0x8000_0000) != 0 {
                !bits
            } else {
                bits ^ 0x8000_0000
            };
            u64::from(!asc)
        };
        keys[i] = (banda << 56) | (z_key << 16) | (i as u64);
    }

    const GAPS: [usize; 5] = [57, 23, 10, 4, 1];
    for &gap in &GAPS {
        if gap >= n {
            continue;
        }
        for i in gap..n {
            let val = keys[i];
            let mut j = i;
            while j >= gap && keys[j - gap] > val {
                keys[j] = keys[j - gap];
                j -= gap;
            }
            keys[j] = val;
        }
    }
    for (dst, &k) in orden_out[..n].iter_mut().zip(&keys[..n]) {
        *dst = (k & 0xFFFF) as u16;
    }
    n
}

/// Sombreado especular cromado para `Metal Mario` (`mario_misc.c`) con dirección precalculada.
#[inline(always)]
fn ilumina_cromo_con_dir(dir: [f32; 3], cn: [u8; 4]) -> u16 {
    const INV_127: f32 = 1.0 / 127.0;
    let n = Vec3f::new(
        f32::from(cn[0] as i8) * INV_127,
        f32::from(cn[1] as i8) * INV_127,
        f32::from(cn[2] as i8) * INV_127,
    );
    let d = crate::fclamp(n.x * dir[0] + n.y * dir[1] + n.z * dir[2], -0.3, 1.0);
    let dp = crate::fmax(d, 0.0);
    let spec = dp * dp;
    let base = 68.0 + dp * 112.0 + spec * 75.0;
    let r = crate::fclamp(base, 38.0, 255.0) as u8;
    let g = crate::fclamp(base + 8.0, 44.0, 255.0) as u8;
    let b = crate::fclamp(base + 22.0, 58.0, 255.0) as u8;
    rgb565([r, g, b, 0xFF])
}

/// La dirección de una luz, pasada del espacio del mundo al del modelo.
///
/// # Por qué se mueve la luz y no la normal
///
/// La normal es de cada vértice y la dirección es una por malla, así que transformar la dirección
/// cuesta nueve multiplicaciones por malla en vez de nueve por vértice. Es lo mismo que hace el
/// RSP y por el mismo motivo.
///
/// Se usa la **transpuesta** de la parte lineal, que para una rotación es su inversa. Las
/// transformadas de este motor son rotación y escala uniforme (`GEO_SCALE` da un solo factor), y
/// para esas la transpuesta invierte la rotación y deja la escala como un factor común que el
/// producto escalar normaliza después.
///
/// Sin esto la luz gira con el objeto: un Goomba dando vueltas tendría siempre la misma cara
/// iluminada, que es el artefacto clásico de iluminar en espacio de modelo.
#[inline(always)]
fn fast_rsqrt_f32(x: f32) -> f32 {
    let xhalf = 0.5 * x;
    let y = f32::from_bits(0x5F37_59DF_u32.wrapping_sub(x.to_bits() >> 1));
    let y = y * (1.5 - xhalf * y * y);
    y * (1.5 - xhalf * y * y)
}

#[inline(always)]
fn es_matriz_identidad(m: &[[f32; 4]; 4]) -> bool {
    m[3][0] == 0.0
        && m[3][1] == 0.0
        && m[3][2] == 0.0
        && m[0][0] == 1.0
        && m[1][1] == 1.0
        && m[2][2] == 1.0
        && m[0][1] == 0.0
        && m[0][2] == 0.0
        && m[1][0] == 0.0
        && m[1][2] == 0.0
        && m[2][0] == 0.0
        && m[2][1] == 0.0
        && m[3][3] == 1.0
        && m[0][3] == 0.0
        && m[1][3] == 0.0
        && m[2][3] == 0.0
}

#[inline(always)]
fn direccion_en_modelo_flag(dir: [i8; 3], modelo: &Mat4, es_identidad: bool) -> [f32; 3] {
    let (dx, dy, dz) = (f32::from(dir[0]), f32::from(dir[1]), f32::from(dir[2]));
    let m = &modelo.0;

    let (vx, vy, vz) = if es_identidad {
        (dx, dy, dz)
    } else {
        (
            m[0][0] * dx + m[0][1] * dy + m[0][2] * dz,
            m[1][0] * dx + m[1][1] * dy + m[1][2] * dz,
            m[2][0] * dx + m[2][1] * dy + m[2][2] * dz,
        )
    };

    let len2 = vx * vx + vy * vy + vz * vz;
    if len2 <= 1e-12 {
        return [0.0, 1.0, 0.0];
    }
    let inv_n = fast_rsqrt_f32(len2);
    [vx * inv_n, vy * inv_n, vz * inv_n]
}

#[cfg(test)]
fn direccion_en_modelo(dir: [i8; 3], modelo: &Mat4) -> [f32; 3] {
    direccion_en_modelo_flag(dir, modelo, es_matriz_identidad(&modelo.0))
}

#[inline(always)]
fn mul_afin_o_completo(modelo: &Mat4, vp: &Mat4) -> Mat4 {
    let a = &modelo.0;
    if a[0][3] == 0.0 && a[1][3] == 0.0 && a[2][3] == 0.0 && a[3][3] == 1.0 {
        let b = &vp.0;
        let mut r = [[0.0_f32; 4]; 4];
        for i in 0..3 {
            let (a0, a1, a2) = (a[i][0], a[i][1], a[i][2]);
            r[i][0] = a0 * b[0][0] + a1 * b[1][0] + a2 * b[2][0];
            r[i][1] = a0 * b[0][1] + a1 * b[1][1] + a2 * b[2][1];
            r[i][2] = a0 * b[0][2] + a1 * b[1][2] + a2 * b[2][2];
            r[i][3] = a0 * b[0][3] + a1 * b[1][3] + a2 * b[2][3];
        }
        let (t0, t1, t2) = (a[3][0], a[3][1], a[3][2]);
        r[3][0] = t0 * b[0][0] + t1 * b[1][0] + t2 * b[2][0] + b[3][0];
        r[3][1] = t0 * b[0][1] + t1 * b[1][1] + t2 * b[2][1] + b[3][1];
        r[3][2] = t0 * b[0][2] + t1 * b[1][2] + t2 * b[2][2] + b[3][2];
        r[3][3] = t0 * b[0][3] + t1 * b[1][3] + t2 * b[2][3] + b[3][3];
        Mat4(r)
    } else {
        modelo.mul(vp)
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn proyecta_vert_cacheado(
    vcache_gens: &mut [u8; VCACHE_SLOTS],
    vcache_data: &mut [core::mem::MaybeUninit<CachedProjVert>; VCACHE_SLOTS],
    vcache_gen: u8,
    v_idx: u16,
    v: &Vertex,
    ms: &[[f32; 4]; 4],
    vp_bounds: &[f32; 4],
    sesgo_z: f32,
) -> CachedProjVert {
    let idx = (v_idx as usize) & (VCACHE_SLOTS - 1);
    if vcache_gens[idx] == vcache_gen {
        // SAFETY: `vcache_gen >= 1` y `vcache_gens` arranca en `0` (o se limpia a `0` al dar la
        // vuelta), por lo que `vcache_gens[idx] == vcache_gen` garantiza que `vcache_data[idx]`
        // fue inicializado mediante `write(res)` durante la generación activa.
        let hit = unsafe { vcache_data[idx].assume_init() };
        if hit.tag == v_idx {
            return hit;
        }
    }

    let (x, y, z) = (
        f32::from(v.pos[0]),
        f32::from(v.pos[1]),
        f32::from(v.pos[2]),
    );
    let sx_w = x * ms[0][0] + y * ms[1][0] + z * ms[2][0] + ms[3][0];
    let sy_w = x * ms[0][1] + y * ms[1][1] + z * ms[2][1] + ms[3][1];
    let sz_w = x * ms[0][2] + y * ms[1][2] + z * ms[2][2] + ms[3][2];
    let cw = x * ms[0][3] + y * ms[1][3] + z * ms[2][3] + ms[3][3];

    let mut outcode = 0_u8;
    if sz_w < 0.0 || cw <= 1e-4 {
        outcode |= OUT_NEAR;
    }
    let min_vx = vp_bounds[0];
    if (min_vx == 0.0 && sx_w < 0.0) || (min_vx != 0.0 && sx_w < cw * min_vx) {
        outcode |= OUT_LEFT;
    } else if sx_w > cw * vp_bounds[1] {
        outcode |= OUT_RIGHT;
    }
    let min_vy = vp_bounds[2];
    if sy_w > cw * vp_bounds[3] {
        outcode |= OUT_BOTTOM;
    } else if (min_vy == 0.0 && sy_w < 0.0) || (min_vy != 0.0 && sy_w < cw * min_vy) {
        outcode |= OUT_TOP;
    }

    let (sx, sy, sz) = if (outcode & OUT_NEAR) == 0 {
        let inv_w = fast_rcp_f32(cw);
        (
            sx_w * inv_w,
            sy_w * inv_w,
            crate::fmax(sz_w * inv_w - sesgo_z, 0.0),
        )
    } else {
        (0.0, 0.0, 0.0)
    };

    let res = CachedProjVert {
        tag: v_idx,
        outcode,
        _pad: 0,
        sx,
        sy,
        sz,
    };
    vcache_data[idx].write(res);
    vcache_gens[idx] = vcache_gen;
    res
}

/// Iluminación direccional RSP en punto fijo Q8 (`0` divisiones ni multiplicaciones en coma flotante).
#[inline(always)]
fn ilumina_entero(def: &rm64_assets::LightDef, dir_q8: [i32; 3], cn: [u8; 4]) -> u16 {
    let nx = i32::from(cn[0] as i8);
    let ny = i32::from(cn[1] as i8);
    let nz = i32::from(cn[2] as i8);
    let dot = (nx * dir_q8[0] + ny * dir_q8[1] + nz * dir_q8[2]).max(0);
    // `32512 * 259 = 8_420_608`; `8_420_608 >> 15 = 256` (`1.0` exacto para normal máxima `127`).
    let d_q8 = ((dot * 259) >> 15).min(256);

    let r = (i32::from(def.ambient[0]) + ((i32::from(def.diffuse[0]) * d_q8) >> 8)).min(255) as u16;
    let g = (i32::from(def.ambient[1]) + ((i32::from(def.diffuse[1]) * d_q8) >> 8)).min(255) as u16;
    let b = (i32::from(def.ambient[2]) + ((i32::from(def.diffuse[2]) * d_q8) >> 8)).min(255) as u16;
    ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
}

#[cfg(test)]
fn ilumina(def: &rm64_assets::LightDef, dir: [f32; 3], cn: [u8; 4]) -> u16 {
    ilumina_entero(
        def,
        [
            (dir[0] * 256.0) as i32,
            (dir[1] * 256.0) as i32,
            (dir[2] * 256.0) as i32,
        ],
        cn,
    )
}

/// Lo que se pinta cuando una malla trae normales en vez de color y ninguna luz aplicable.
///
/// Un gris medio, y deliberadamente plano: es la señal visible de que a esa geometría le
/// faltan las luces.
const GRIS_SIN_LUCES: u16 = rgb565([0x80, 0x80, 0x80, 0xFF]);

/// Empaqueta un color de vértice a RGB565, que es el formato del panel.
///
/// Se descartan los tres bits bajos del rojo y del azul y los dos del verde. El canal alfa se
/// ignora: el rasterizador todavía no mezcla.
#[inline]
const fn rgb565(c: [u8; 4]) -> u16 {
    // `as` y no `u16::from`: la conversión por trait todavía no es constante, y esto tiene que
    // poder evaluarse en `const` para `GRIS_SIN_LUCES`. La ampliación de u8 a u16 no pierde
    // nada, así que el `as` es exacto.
    let r = (c[0] as u16) >> 3;
    let g = (c[1] as u16) >> 2;
    let b = (c[2] as u16) >> 3;
    (r << 11) | (g << 5) | b
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_math::screen::{SCREEN_HEIGHT, SCREEN_WIDTH};

    /// Un cuadrado en el plano XY, de lado `lado`, centrado en el origen.
    fn cuadrado(lado: i16) -> ([Vertex; 4], [u16; 6]) {
        let h = lado / 2;
        let v = |x: i16, y: i16| Vertex {
            pos: [x, y, 0],
            ..Vertex::default()
        };
        ([v(-h, -h), v(h, -h), v(h, h), v(-h, h)], [0, 1, 2, 0, 2, 3])
    }

    /// La cadena completa para una cámara mirando al origen desde `+Z`.
    fn mvp() -> Mat4 {
        let camara = Mat4::look_at(Vec3f::new(0.0, 0.0, 1000.0), Vec3f::ZERO, 0);
        let proy = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 12_800.0, 1.0);
        camara.mul(&proy)
    }

    #[test]
    fn test_software_renderer_ejecuta_frame_completo() {
        let mut renderer = SoftwareRenderer::new();
        let list = DrawList::new();

        renderer.begin_frame();
        renderer.draw(&list);
        renderer.end_frame();
    }

    /// **Una malla de verdad acaba pintando píxeles de verdad.**
    ///
    /// Es la prueba que antes no existía: la cadena entera, de vértices de modelo a píxeles del
    /// tile, sin ningún triángulo inventado por el camino.
    #[test]
    fn una_malla_acaba_en_pixeles() {
        let (verts, indices) = cuadrado(400);
        let mut r = SoftwareRenderer::new();

        r.begin_frame();
        r.draw_mesh(&mvp(), &verts, &indices, 0xF800);
        r.end_frame();

        let s = r.stats();
        assert_eq!(s.triangles, 2, "las dos mitades del cuadrado");
        assert_eq!(s.clipped_near, 0);
        assert!(s.pixels > 0, "algo tenía que pintarse");
    }

    /// **Lo que está detrás de la cámara se descarta y se cuenta.**
    #[test]
    fn lo_de_detras_se_descarta_y_se_cuenta() {
        let (verts, indices) = cuadrado(400);
        // Cámara mirando al revés: el cuadrado le queda a la espalda.
        let camara = Mat4::look_at(
            Vec3f::new(0.0, 0.0, -1000.0),
            Vec3f::new(0.0, 0.0, -2000.0),
            0,
        );
        let proy = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 12_800.0, 1.0);

        let mut r = SoftwareRenderer::new();
        r.begin_frame();
        r.draw_mesh(&camara.mul(&proy), &verts, &indices, 0xF800);
        r.end_frame();

        let s = r.stats();
        assert_eq!(s.triangles, 0, "no debería dibujarse nada");
        assert_eq!(s.clipped_near, 2, "y los dos triángulos, contados");
        assert_eq!(s.pixels, 0);
    }

    /// **Lo más cercano tapa lo más lejano, dibujado en el orden que sea.**
    ///
    /// Con la Z media por triángulo de la versión anterior esto también pasaba; lo que no
    /// pasaba era el caso de los polígonos que se cruzan, que cubre `raster.rs`.
    #[test]
    fn lo_cercano_tapa_lo_lejano() {
        // Grande a propósito: a mil unidades de distancia y 45° de campo, el cono abarca unas
        // 828 unidades de alto, así que 3000 cubre la pantalla entera con holgura.
        let (verts, indices) = cuadrado(3000);

        let camara = Mat4::look_at(Vec3f::new(0.0, 0.0, 1000.0), Vec3f::ZERO, 0);
        let proy = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 12_800.0, 1.0);

        // Uno en el origen y otro quinientas unidades más atrás.
        let cerca = Mat4::from_translation(0.0, 0.0, 0.0)
            .mul_affine(&camara)
            .mul(&proy);
        let lejos = Mat4::from_translation(0.0, 0.0, -500.0)
            .mul_affine(&camara)
            .mul(&proy);

        let mut r = SoftwareRenderer::new();
        r.begin_frame();
        // A propósito, el lejano primero.
        r.draw_mesh(&lejos, &verts, &indices, 0x07E0);
        r.draw_mesh(&cerca, &verts, &indices, 0xF800);
        r.end_frame();

        // El tile central: el cuadrado cercano lo cubre entero.
        let tile = r.render_tile(4);
        assert!(
            tile.color.iter().all(|&c| c == 0xF800),
            "el cercano debería tapar el tile entero"
        );
    }

    /// **El renderizador no engorda sin que nadie se entere.**
    ///
    /// # Por qué esto es una prueba
    ///
    /// `bench_placa` imprime `sram_pico`, que es `size_of::<SoftwareRenderer>()`, y esa columna
    /// pasó de 67 256 a 84 744 bytes entre dos mediciones **sin que nadie lo pidiera**. En el
    /// mismo salto los ciclos por píxel subieron un 9,6 %, y no es casualidad: el bucle interior
    /// lee `self.triangles[idx]` por triángulo y por tile, así que el tamaño del array de
    /// triángulos es tamaño de conjunto de trabajo y el ESP32-S3 lo nota en la caché.
    ///
    /// Aquí queda fijado. Un campo nuevo en `SoftwareRenderer` —o un byte más en
    /// `ScreenTriangle`, que se multiplica por 1 200— rompe esto antes de llegar a la placa.
    ///
    /// # Qué hacer si falla
    ///
    /// **No subir el número sin más.** Cada byte de `ScreenTriangle` son 1 200 en el
    /// renderizador; cada byte de `TileBuffer` no, porque hay uno solo. Mirar cuál creció y si
    /// hacía falta, y si hacía falta, medir en la placa antes de darlo por bueno.
    #[test]
    fn el_renderizador_no_engorda_a_escondidas() {
        use core::mem::size_of;

        // El desglose va en el mensaje del `assert` y no en un `println`: este crate es
        // `no_std`, y de todas formas un número que solo se ve cuando la prueba falla es el
        // número que hace falta.
        let desglose = |total: usize| {
            (
                total,
                size_of::<ScreenTriangle>(),
                size_of::<TileBuffer>(),
                size_of::<TileBinning>(),
            )
        };

        // **El que de verdad importa.** Se multiplica por `MAX_VISIBLE_TRIS` y el bucle de
        // rasterizado lo copia por triángulo y por tile: es el conjunto de trabajo caliente. A 52
        // bytes por triángulo la placa perdió un 9,6 %.
        assert!(
            size_of::<ScreenTriangle>() <= 40,
            "ScreenTriangle son {} bytes × {MAX_VISIBLE_TRIS}. Desglose {:?}",
            size_of::<ScreenTriangle>(),
            desglose(size_of::<SoftwareRenderer>())
        );

        // El total incluye el array paralelo de UV, que ocupa lo mismo que ocupaban dentro del
        // triángulo. **Esto no baja la SRAM**: la saca del camino caliente, que es otra cosa.
        //
        // **El tope no es un número redondo: es lo que queda de `dram_seg`.** El renderizador vive
        // en `.data`, y `.stack` es lo que sobra después de `.data` y `.bss`
        // (`ld/sections/stack.x`). Con 1 800 triángulos y `BIN_CAPACITY` a 512 son 122 104 bytes,
        // y la pila del núcleo 0 queda en 18 364 — eso después de mudar los 25 600 del búfer del
        // DMA a `dram2_seg`, que es lo que hizo sitio. Si este límite sube, la pila baja, y
        // desbordarla no da error: pisa lo de al lado y la placa entra en bucle de arranque.
        // Con `Simulacion` (`183.5 KiB`) alojada en PSRAM Octal en el ESP32-S3, `dram_seg` dispone
        // de `>135 KiB` de holgura para `.stack` y los búferes de tiles Dual-Core, permitiendo
        // `MAX_VISIBLE_TRIS = 1650` y `BIN_CAPACITY = 1152` (`129 664 B`, `0/45` áreas con pérdida).
        assert!(
            size_of::<SoftwareRenderer>() <= 132_000,
            "el renderizador ocupa {} bytes. (total, ScreenTriangle, TileBuffer, TileBinning) = {:?}",
            size_of::<SoftwareRenderer>(),
            desglose(size_of::<SoftwareRenderer>())
        );
    }

    /// **Rasterizar un tile una vez cuesta la mitad que rasterizarlo dos.**
    ///
    /// # Qué caza
    ///
    /// El binario de la placa llamaba a `render_tile_contado` **y** a `render_tile`, sin saber
    /// que la segunda delega en la primera. Cada tile se rasterizaba dos veces por frame, y el
    /// rasterizado es el 98,9 % del coste del frame.
    ///
    /// No se veía en la telemetría porque las cuentas también se duplicaban: los ciclos y los
    /// píxeles subían a la vez y los ciclos por píxel apenas se movían. La única forma de verlo
    /// era mirar el código, o esto.
    ///
    /// La prueba fija que **`tile_buffer()` no rasteriza**, que es la propiedad que hace segura
    /// la pareja correcta.
    #[test]
    fn leer_el_tile_no_lo_vuelve_a_rasterizar() {
        let (verts, indices) = cuadrado(3000);

        let mut r = SoftwareRenderer::new();
        r.begin_frame();
        r.draw_mesh(&mvp(), &verts, &indices, 0xF800);
        // Sin `end_frame()` a propósito: ese rasteriza los doce tiles, y aquí se cuenta uno.

        let cuentas = r.render_tile_contado(4);
        let cubiertos_de_uno = r.stats().pixels_covered;
        assert!(cuentas.covered > 0, "el tile central tenía que cubrirse");
        assert_eq!(cubiertos_de_uno, cuentas.covered);

        // Leer el búfer cuantas veces se quiera no añade trabajo…
        let color = r.tile_buffer().color;
        assert_eq!(color, r.tile_buffer().color);
        assert_eq!(
            r.stats().pixels_covered,
            cubiertos_de_uno,
            "tile_buffer() no debe rasterizar"
        );

        // …mientras que volver a llamar al rasterizador sí, y por eso no se hacen las dos cosas.
        r.render_tile_contado(4);
        assert_eq!(
            r.stats().pixels_covered,
            cubiertos_de_uno * 2,
            "rasterizar dos veces cuesta el doble: es el fallo que había en la placa"
        );
        assert_eq!(color, r.tile_buffer().color, "y da exactamente lo mismo");
    }

    /// **La lista llena descarta y lo dice, en vez de crecer o reventar.**
    #[test]
    fn la_lista_llena_descarta_y_lo_cuenta() {
        let mut r = SoftwareRenderer::new();
        r.begin_frame();

        let t = ScreenTriangle::nuevo(
            [0.0, 0.0, 100.0],
            [10.0, 0.0, 100.0],
            [0.0, 10.0, 100.0],
            0xFFFF,
            255,
            rm64_assets::Layer::Opaque as u8,
        );

        for _ in 0..MAX_VISIBLE_TRIS + 5 {
            r.push_triangle(t);
        }

        assert_eq!(r.triangle_count(), MAX_VISIBLE_TRIS);
        assert_eq!(r.stats().dropped, 5);
    }

    /// **Las órdenes que no se pueden resolver se cuentan, no se fingen.**
    #[test]
    fn las_ordenes_sin_malla_se_cuentan() {
        let mut r = SoftwareRenderer::new();
        let mut list = DrawList::new();
        let cmd = rm64_assets::DrawCmd {
            transform: Mat4::IDENTITY.0,
            mesh: rm64_assets::MeshRef(0),
            material: rm64_assets::MaterialRef(0),
            room: 0,
            layer: rm64_assets::Layer::Opaque,
            flags: 0,
        };
        for _ in 0..3 {
            list.push(cmd);
        }

        r.begin_frame();
        r.draw(&list);

        assert_eq!(r.stats().unresolved_cmds, 3);
        assert_eq!(r.stats().triangles, 0, "y no se inventa ninguno");
    }
    /// **Una cara de frente a la luz recibe ambiente más difusa; de espaldas, solo ambiente.**
    ///
    /// Es la ecuación entera. Si el recorte a cero no estuviera, una cara de espaldas restaría
    /// del ambiente y saldría más oscura que la sombra, que es el artefacto clásico de olvidar
    /// el `max(0, ·)`.
    #[test]
    fn la_luz_suma_de_frente_y_no_resta_de_espaldas() {
        let def = rm64_assets::LightDef {
            ambient: [0x20, 0x20, 0x20],
            _pad0: 0,
            diffuse: [0x80, 0x80, 0x80],
            _pad1: 0,
            dir: [0, 127, 0],
            _pad2: 0,
        };
        let arriba = [0, 0x7F, 0, 0xFF];
        let abajo = [0, 0x81, 0, 0xFF]; // 0x81 es -127

        let de_frente = ilumina(&def, [0.0, 1.0, 0.0], arriba);
        let de_espaldas = ilumina(&def, [0.0, 1.0, 0.0], abajo);
        let solo_ambiente = rgb565([0x20, 0x20, 0x20, 0xFF]);

        assert_eq!(de_espaldas, solo_ambiente, "de espaldas, solo ambiente");
        assert!(
            de_frente > de_espaldas,
            "de frente tiene que ser más claro: {de_frente:#06X} vs {de_espaldas:#06X}"
        );
    }

    /// **La normal se escala por 127 y no por 128.**
    ///
    /// Con 128, un `0x7f` daría 0,992 y una cara perpendicular a la luz saldría un punto por
    /// debajo de su brillo. Se comprueba pidiendo el máximo: ambiente más difusa enteras.
    #[test]
    fn la_normal_maxima_da_el_brillo_entero() {
        let def = rm64_assets::LightDef {
            ambient: [0x10, 0x10, 0x10],
            _pad0: 0,
            diffuse: [0x20, 0x20, 0x20],
            _pad1: 0,
            dir: [0, 127, 0],
            _pad2: 0,
        };

        let c = ilumina(&def, [0.0, 1.0, 0.0], [0, 0x7F, 0, 0xFF]);
        assert_eq!(c, rgb565([0x30, 0x30, 0x30, 0xFF]), "0x10 + 0x20 exactos");
    }

    /// **Girar el modelo gira la luz con él, en sentido contrario.**
    ///
    /// Es lo que evita que un Goomba dando vueltas tenga siempre la misma cara iluminada.
    #[test]
    fn la_luz_se_pasa_al_espacio_del_modelo() {
        // Luz apuntando a +X en el mundo.
        let recta = direccion_en_modelo([127, 0, 0], &Mat4::IDENTITY);
        assert!((recta[0] - 1.0).abs() < 1e-5, "sin girar sigue en +X");

        // Con el modelo girado un cuarto de vuelta, la luz cae en otro eje.
        // Un cuarto de vuelta en s16: 0x4000 (ADR-014).
        let girado = Mat4::from_rotation_y(0x4000);
        let torcida = direccion_en_modelo([127, 0, 0], &girado);
        assert!(
            torcida[0].abs() < 0.01,
            "girado 90° no puede seguir en +X: {torcida:?}"
        );
    }

    /// **El descarte de caras traseras conserva las caras frontales CCW y descarta el reverso CW.**
    ///
    /// Este test caza la inversión de signo por la negación de Y en `Viewport::to_screen`:
    /// en pantalla Y crece hacia abajo, así que una cara frontal antihoraria en 3D tiene área 2D
    /// negativa (`area < 0.0`) y una trasera positiva (`area > 0.0`).
    #[test]
    fn el_descarte_de_caras_traseras_conserva_el_frente_y_tira_el_reverso() {
        let (verts, indices_ccw) = cuadrado(400);
        let indices_cw: [u16; 6] = [0, 2, 1, 0, 3, 2];

        let mut r = SoftwareRenderer::new();
        r.set_backface_culling(true);

        // 1. Frente CCW mirando hacia la cámara en +Z: DEBE dibujarse entero.
        r.begin_frame();
        r.draw_mesh(&mvp(), &verts, &indices_ccw, 0x07E0);
        r.end_frame();
        let s_frente = r.stats();
        assert_eq!(
            s_frente.triangles, 2,
            "la cara frontal CCW debe conservarse"
        );
        assert_eq!(s_frente.culled_backface, 0);
        assert!(s_frente.pixels > 0);

        // 2. Reverso CW de espaldas a la cámara en +Z: DEBE descartarse entero.
        r.begin_frame();
        r.draw_mesh(&mvp(), &verts, &indices_cw, 0xF800);
        r.end_frame();
        let s_reverso = r.stats();
        assert_eq!(
            s_reverso.triangles, 0,
            "la cara trasera CW debe descartarse"
        );
        assert_eq!(s_reverso.culled_backface, 2);
        assert_eq!(s_reverso.pixels, 0);

        // 3. Y una malla marcada `doble_cara` (`G_CULL_BACK` apagado / cutout) se dibuja igual.
        r.begin_frame();
        r.draw_mesh_recortada(
            &mvp(),
            &verts,
            &indices_cw,
            0x001F,
            255,
            rm64_assets::Layer::Opaque,
            true,
            false,
        );
        r.end_frame();
        assert_eq!(r.stats().triangles, 2);
        assert!(r.stats().pixels > 0);
    }

    /// **Un polígono grande de suelo que cruza el plano cercano se recorta y dibuja en vez de desaparecer.**
    ///
    /// En SM64 los triángulos de suelo miden 2 000–4 000 unidades: siempre hay uno o dos vértices
    /// detrás de la cámara (`z > cam_z`), y descartar el triángulo entero abría un abismo negro
    /// bajo los pies de Mario.
    #[test]
    fn un_suelo_que_cruza_el_plano_cercano_se_recorta_y_se_ve() {
        let v = |x: i16, y: i16, z: i16| Vertex {
            pos: [x, y, z],
            ..Vertex::default()
        };
        // Cámara en (0, 200, 0) mirando hacia -Z; el suelo va de z = +1500 (detrás de la cámara)
        // hasta z = -2500 (delante de la cámara), con giro CCW visto desde +Y.
        let suelo = [
            v(-1000, 0, 1500),
            v(1000, 0, 1500),
            v(1000, 0, -2500),
            v(-1000, 0, -2500),
        ];
        let indices: [u16; 6] = [0, 1, 2, 0, 2, 3];

        let cam = Mat4::look_at(
            Vec3f::new(0.0, 200.0, 0.0),
            Vec3f::new(0.0, 100.0, -1000.0),
            0,
        );
        let proy = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 12_800.0, 1.0);
        let vp = cam.mul(&proy);

        let mut r = SoftwareRenderer::new();
        r.set_backface_culling(true);
        r.begin_frame();
        r.draw_mesh_recortada(
            &vp,
            &suelo,
            &indices,
            0x07E0,
            255,
            rm64_assets::Layer::Opaque,
            false,
            false,
        );
        r.end_frame();

        let s = r.stats();
        assert!(
            s.triangles >= 2,
            "los dos triángulos que cruzan el plano cercano deben recortarse, no perderse: {s:?}"
        );
        assert!(
            s.pixels > 500,
            "el suelo delante de la cámara debe cubrir pantalla: {}",
            s.pixels
        );
    }

    /// **El degradado vertical de cielo interpola suavemente del cenit al horizonte sin coste extra en fondo plano.**
    #[test]
    fn el_degradado_de_cielo_interpola_de_arriba_a_abajo() {
        let mut r = SoftwareRenderer::new();
        r.set_sky_gradient(0x001F, 0xFFFF); // Azul arriba, blanco abajo.
        r.begin_frame();

        let arriba = r.render_tile(0).color[0];
        let abajo = r.render_tile(9).color[(TILE_HEIGHT - 1) * TILE_WIDTH];

        assert_eq!(arriba, 0x001F);
        assert_eq!(abajo, 0xFFFF);
    }

    /// **El descarte AABB en espacio homogéneo 4D conserva parches que cruzan el plano cercano y rechaza los 100 % exteriores.**
    #[test]
    fn el_descarte_aabb_por_parche_conserva_visible_y_rechaza_fuera_del_frustum() {
        let vp = mvp();
        // Parche delante de la cámara (`z = 0`): visible.
        let frente = MeshBounds {
            min: [-200, -200, -50],
            max: [200, 200, 50],
        };
        assert!(!aabb_fuera_de_frustum(&vp.0, &frente));

        // Parche que cruza de detrás de la cámara (`z = 1500`) hacia delante (`z = 400`): NO debe descartarse.
        let cruza_near = MeshBounds {
            min: [-200, -200, 400],
            max: [200, 200, 1500],
        };
        assert!(!aabb_fuera_de_frustum(&vp.0, &cruza_near));

        // Parche completamente detrás de la cámara (`z ∈ [1200, 2500]`, cámara en `z = 1000` mirando a `0`).
        let detras = MeshBounds {
            min: [-1000, -1000, 1200],
            max: [1000, 1000, 2500],
        };
        assert!(aabb_fuera_de_frustum(&vp.0, &detras));

        // Parche completamente a la derecha del cono de visión (`x ∈ [3000, 4000]` a `z = 0`).
        let derecha = MeshBounds {
            min: [3000, -200, -50],
            max: [4000, 200, 50],
        };
        assert!(aabb_fuera_de_frustum(&vp.0, &derecha));
    }

    #[test]
    fn prepara_dibujo_y_finaliza_bins_producen_imagen_identica_a_draw_with_dynamic() {
        const fn v(x: i16, y: i16, z: i16, c: [u8; 4]) -> Vertex {
            Vertex {
                pos: [x, y, z],
                uv: [0, 0],
                color: c,
                light: Vertex::SIN_LUZ,
            }
        }
        static VERTS_PREP: [Vertex; 6] = [
            v(-220, -180, 0, [60, 200, 80, 255]),
            v(220, -180, 0, [60, 200, 80, 255]),
            v(0, 220, 0, [60, 200, 80, 255]),
            v(3500, -200, 0, [220, 50, 50, 255]),
            v(3900, -200, 0, [220, 50, 50, 255]),
            v(3700, 200, 0, [220, 50, 50, 255]),
        ];
        static INDICES_PREP: [u16; 24] = [
            0, 1, 2, 0, 1, 2, 0, 1, 2, 0, 1, 2, 3, 4, 5, 3, 4, 5, 3, 4, 5, 3, 4, 5,
        ];
        static MESHES_PREP: [rm64_assets::MeshHeader; 2] = [
            rm64_assets::MeshHeader {
                mesh_id: 0,
                flags: 0,
                light: rm64_assets::MeshHeader::SIN_LUZ,
                _pad: 0,
                vertex_start: 0,
                vertex_count: 3,
                index_start: 0,
                index_count: 12,
            },
            rm64_assets::MeshHeader {
                mesh_id: 1,
                flags: 0,
                light: rm64_assets::MeshHeader::SIN_LUZ,
                _pad: 0,
                vertex_start: 3,
                vertex_count: 3,
                index_start: 12,
                index_count: 12,
            },
        ];
        static BOUNDS_PREP: [MeshBounds; 2] = [
            MeshBounds {
                min: [-220, -180, 0],
                max: [220, 220, 0],
            },
            MeshBounds {
                min: [3500, -200, 0],
                max: [3900, 200, 0],
            },
        ];
        #[repr(C, align(4))]
        struct AlignedBlob([u8; core::mem::size_of::<rm64_assets::BlobHeader>()]);
        static BLOB_PREP: AlignedBlob = {
            let mut b = [0_u8; core::mem::size_of::<rm64_assets::BlobHeader>()];
            let m = rm64_assets::BLOB_MAGIC;
            let mut i = 0;
            while i < 8 {
                b[i] = m[i];
                i += 1;
            }
            b[8] = 4;
            AlignedBlob(b)
        };

        let archive = AssetArchive::parse(&BLOB_PREP.0).expect("cabecera mínima");
        let vista = Mat4::look_at(Vec3f::new(0.0, 0.0, 1000.0), Vec3f::ZERO, 0);
        let proy = Mat4::perspective(45.0, SCREEN_WIDTH / SCREEN_HEIGHT, 100.0, 12_800.0, 1.0);
        let mut list = DrawList::new();
        for mesh_id in [0_u16, 1_u16] {
            list.push(rm64_assets::DrawCmd {
                transform: Mat4::IDENTITY.0,
                mesh: rm64_assets::MeshRef(mesh_id),
                material: rm64_assets::MaterialRef(0),
                room: 0,
                layer: rm64_assets::Layer::Opaque,
                flags: 0,
            });
        }

        let mirror = GeometryMirror {
            vertices: &VERTS_PREP,
            indices: &INDICES_PREP,
            meshes: &MESHES_PREP,
            mesh_bounds: Some(&BOUNDS_PREP),
            lights: &[],
            tex_defs: None,
            vertex_tex: None,
            skyboxes: None,
            skyboxes_count: 0,
        };

        let mut r_ref = SoftwareRenderer::new();
        r_ref.set_assets(archive);
        r_ref.set_geometry_override(mirror);
        r_ref.set_backface_culling(true);
        r_ref.set_early_z(true);
        r_ref.set_view_and_projection(vista, proy);
        r_ref.begin_frame();
        r_ref.draw_with_dynamic(&list, None);

        let mut prep = core::mem::MaybeUninit::<PreparaDibujo>::uninit();
        // SAFETY: `prep` es memoria local alineada para `PreparaDibujo`.
        let prep_ref = unsafe {
            PreparaDibujo::init_en(prep.as_mut_ptr());
            prep.assume_init_mut()
        };
        prep_ref.construir(vista, proy, &list, Some(&MESHES_PREP), Some(&BOUNDS_PREP));

        let mut r_split = SoftwareRenderer::new();
        r_split.set_assets(archive);
        r_split.set_geometry_override(mirror);
        r_split.set_backface_culling(true);
        r_split.set_early_z(true);
        r_split.begin_frame();
        r_split.draw_con_preparado_sin_ordenar_bins(&list, prep_ref, None);
        r_split.finaliza_bins_opacos();

        assert_eq!(r_split.stats().triangles, r_ref.stats().triangles);
        assert_eq!(r_split.stats().culled_frustum, r_ref.stats().culled_frustum);
        for t in 0..TILE_COUNT {
            assert_eq!(r_split.render_tile(t).color, r_ref.render_tile(t).color);
        }
    }
}
