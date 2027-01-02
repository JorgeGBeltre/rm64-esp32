//! **Vocabulario de datos compartido.** Define qué es una malla, un material, un
//! vértice y un comando de dibujo, y da acceso zero-copy al blob que los contiene. No
//! conoce ni la lógica de juego ni el hardware.
//!
//! Esa carta es la de ADR-021, y sustituye a la anterior ("acceso a los assets"), que
//! describía la mitad de su contenido.
//!
//! # Por qué el `DrawList` vive aquí
//!
//! ARCHITECTURE.md §3 fija dos reglas que, juntas, dejaban al `DrawList` sin dueño:
//!
//! 1. `rm64-core` **no** depende de `rm64-render` — emite un `DrawList`.
//! 2. `rm64-render` **no** depende de `rm64-core` — consume un `DrawList`.
//!
//! Ambos necesitan el tipo y ninguno puede definirlo. El error de fondo era tratar el
//! `DrawList` como una *salida* de la lógica de juego, cuando es un **contrato entre dos
//! crates que no se conocen** — y un contrato no puede vivir en uno de los dos lados.
//!
//! Aquí es su sitio por definición, no por descarte: un `DrawList` es una lista de
//! mallas y materiales, y las mallas y los materiales son parte de este vocabulario.
//!
//! La consecuencia aceptada es la arista `rm64-render → rm64-assets`, que **debe** estar
//! en la verificación de CI del grafo. Si no, el grafo verificado y el grafo real
//! divergen, que es peor que no verificar.
//!
//! # Quién conduce el bucle
//!
//! Ni el core ni el render: la capa de plataforma. Llama a `core.update()`, obtiene el
//! `&DrawList` y se lo pasa al `Renderer`. Coherente con §3 regla 3.
//!
//! # Zero-copy
//!
//! El blob se lee con `bytemuck::from_bytes` sobre slices mapeados: en ESP32 desde
//! flash XIP, en PC y Pi desde `mmap`. Si hubiera que deserializar en RAM, el
//! presupuesto de ARCHITECTURE.md §4.1 deja de cerrar — no es una optimización, es
//! la condición para que la memoria alcance.

#![no_std]
#![warn(missing_docs)]

use bytemuck::{Pod, Zeroable};

/// Devuelve el blob de assets como un slice.
///
/// Devuelve un slice y **no** un lector a propósito: obliga al acceso zero-copy por
/// construcción. Un trait con `read(&mut buf)` permitiría deserializar en RAM, que
/// es justo lo que el presupuesto no admite.
///
/// Congelado en M0. Modificarlo requiere un ADR (ARCHITECTURE.md §7).
pub trait AssetSource {
    /// El blob completo. En el target apunta a flash mapeada; en PC, a un `mmap`.
    fn blob(&self) -> &[u8];
}

/// Vértice del formato propio: 16 bytes, alineado a 4.
///
/// Las display lists de la referencia se resuelven **offline** (ADR-009), así que
/// aquí llegan mallas indexadas con materiales ya resueltos. En el target no hay
/// intérprete de F3D.
///
/// # El relleno es explícito a propósito
///
/// ARCHITECTURE.md §6.1 describe el formato como
/// `{ pos: [i16; 3], uv: [i16; 2], color: [u8; 4] }` y lo llama de 16 bytes, pero
/// esos campos suman **14**: 6 + 4 + 4. Con alineación natural de `i16` el struct
/// mediría 14 y quedaría alineado a 2.
///
/// Eso rompería dos cosas a la vez. El presupuesto de §4.1 cuenta 4k × 16 B = 64 KB
/// para los vértices transformados, y §6.2 exige alineación a **4 bytes** para que
/// el blob se pueda leer con `bytemuck::from_bytes` sobre un slice mapeado sin
/// copia. Los dos bytes de relleno reconcilian las tres afirmaciones: 16 bytes,
/// alineado a 4, y el presupuesto cuadra.
///
/// Declararlo explícitamente y no dejarlo al compilador es lo que hace que el
/// layout sea idéntico en x86-64, aarch64 y Xtensa — condición para que el mismo
/// blob sirva en las tres plataformas.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// Posición en el espacio del modelo.
    pub pos: [i16; 3],
    /// Coordenadas de textura.
    pub uv: [i16; 2],
    /// Color RGBA ya modulado por albedo, o normal `[nx, ny, nz, a]` cuando `light != SIN_LUZ`.
    pub color: [u8; 4],
    /// Índice en la tabla de luces del blob, o [`Vertex::SIN_LUZ`] si `color` es RGBA directo.
    ///
    /// Ocupa los dos bytes que antes eran relleno explícito: conserva el tamaño exacto de
    /// 16 bytes y alineación a 4 exigidos por ARCHITECTURE.md §6.1–§6.2, permitiendo que una
    /// misma malla cambie de material/luz (`gsSPLight`, `gsSPTexture`) entre sub-partes sin
    /// multiplicar las órdenes de dibujo ni tocar la SRAM.
    pub light: u16,
}

impl Vertex {
    /// Centinela de [`Vertex::light`] cuando el vértice no usa iluminación direccional.
    pub const SIN_LUZ: u16 = u16::MAX;
}

impl Default for Vertex {
    fn default() -> Self {
        Self {
            pos: [0, 0, 0],
            uv: [0, 0],
            color: [0, 0, 0, 0],
            light: Self::SIN_LUZ,
        }
    }
}

const _: () = assert!(
    core::mem::size_of::<Vertex>() == 16,
    "el formato de vértice de ARCHITECTURE.md §6.1 son 16 bytes; el presupuesto de \
     vértices transformados de §4.1 (4k × 16 B = 64 KB) depende de este número"
);

const _: () = assert!(
    core::mem::align_of::<Vertex>() == 4,
    "el blob se lee con bytemuck sobre slices mapeados y §6.2 exige alineación a 4 \
     bytes; con alineación 2 el cast zero-copy falla en tiempo de ejecución"
);

/// Índice de una malla dentro del blob.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct MeshRef(pub u16);

/// Índice de un material dentro del blob (o sobrecarga de opacidad `0x8000 | alpha` por comando).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct MaterialRef(pub u16);

impl MaterialRef {
    /// Codifica una opacidad explícita `0..=255` sin aumentar el tamaño de [`DrawCmd`] (`0 B` SRAM).
    #[inline]
    #[must_use]
    pub const fn with_opacity(alpha: u8) -> Self {
        Self(0x8000 | (alpha as u16))
    }

    /// Devuelve `Some(alpha)` si la orden lleva una opacidad explícita (`0..=255`).
    #[inline]
    #[must_use]
    pub const fn opacity_override(self) -> Option<u8> {
        if (self.0 & 0x8000) != 0 {
            Some((self.0 & 0x00FF) as u8)
        } else {
            None
        }
    }
}

/// Banderas de [`MeshHeader::flags`].
pub mod mesh_flags {
    /// Los cuatro bytes de color del vértice son en realidad una NORMAL.
    ///
    /// # Por qué una malla no sabe de qué color es
    ///
    /// El vértice de la referencia guarda cuatro bytes que significan una cosa u otra según el
    /// bit `G_LIGHTING` del modo de geometría **activo en ese punto de la display list**: con
    /// él apagado son color RGBA, y con él encendido son una normal de tres `i8` más el alfa.
    /// No es una propiedad del vértice: es del estado de render que lo dibuja.
    ///
    /// Trescientos once ficheros de modelo tocan ese bit. Interpretar una normal como si fuera
    /// un color no da un color aproximado: da basura, y encima plausible — valores medios que
    /// parecen tonos grises azulados.
    ///
    /// Así que se marca aquí, y quien dibuje decide. Lo que no vale es no saberlo.
    pub const NORMALS: u16 = 1 << 0;

    /// La malla se dibuja con una textura.
    ///
    /// # Marca una ausencia, no una capacidad
    ///
    /// Los **píxeles no están**: la referencia guarda sus texturas como
    /// `#include "…/x.rgba16.inc.c"`, y esos ficheros los genera `extract_assets.py` a partir de
    /// una ROM base que aquí no hay. En todo el árbol hay un solo PNG y es el logo de doxygen.
    ///
    /// Lo que sí está es el **vínculo**: qué malla usa qué textura, de qué formato y tamaño. Sale
    /// de ejecutar la display list, no de leerla —una lista fija la textura y **salta** a otra que
    /// la dibuja, así que buscando en las líneas de al lado se quedan 72 texturas sin resolver—.
    ///
    /// Se marca para que el renderizador pueda decir «aquí falta una imagen» en vez de pintar el
    /// color del primer vértice y que parezca geometría acabada. De las 1.494 mallas del juego,
    /// **1.146 llevan textura**.
    pub const TEXTURED: u16 = 1 << 1;

    /// La malla desactiva `G_CULL_BACK` y debe dibujarse por ambas caras.
    pub const TWO_SIDED: u16 = 1 << 2;
}

/// Firma mágica del binario de assets: "RM64BLOB".
pub const BLOB_MAGIC: [u8; 8] = *b"RM64BLOB";

/// Cabecera principal del blob binario de assets (alineado a 4 bytes).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct BlobHeader {
    /// Mágica: "RM64BLOB".
    pub magic: [u8; 8],
    /// Versión del formato.
    pub version: u32,
    /// Offset del slice de vértices.
    pub vertices_offset: u32,
    /// Número de vértices.
    pub vertices_count: u32,
    /// Offset del slice de índices de triángulo.
    pub indices_offset: u32,
    /// Número de índices. Siempre múltiplo de tres.
    ///
    /// # Por qué hay índices y no ternas de vértices
    ///
    /// La geometría de la referencia reutiliza cada vértice en varios triángulos: emitir tres
    /// vértices por triángulo triplicaría el blob. Y el formato de origen ya es indexado —las
    /// display lists cargan una caché y emiten por índice—, así que guardar índices es además
    /// lo que menos trabajo hace en la extracción.
    pub indices_count: u32,
    /// Offset de las mallas.
    pub meshes_offset: u32,
    /// Número de mallas.
    pub meshes_count: u32,
    /// Offset del área de colisión.
    pub collision_offset: u32,
    /// Número de triángulos de colisión.
    pub collision_count: u32,
    /// Offset del atlas de texturas.
    pub textures_offset: u32,
    /// Tamaño en bytes del atlas de texturas.
    pub textures_size: u32,
    /// Offset de la tabla de modelos.
    pub models_offset: u32,
    /// Cuántos modelos hay.
    pub models_count: u32,
    /// Offset de las piezas de los modelos.
    pub model_parts_offset: u32,
    /// Cuántas piezas hay en total.
    pub model_parts_count: u32,
    /// Offset de la tabla de áreas.
    pub areas_offset: u32,
    /// Cuántas áreas hay.
    pub areas_count: u32,
    /// Offset de la tabla de apariciones de objeto.
    pub spawns_offset: u32,
    /// Cuántos objetos aparecen, sumando todas las áreas.
    pub spawns_count: u32,
    /// Offset de la tabla de luces.
    pub lights_offset: u32,
    /// Cuántas luces distintas hay.
    pub lights_count: u32,
    /// Offset de la tabla de descriptores [`TextureDef`] en el blob.
    pub tex_defs_offset: u32,
    /// Cuántos descriptores de textura hay en [`BlobHeader::tex_defs_offset`].
    pub tex_defs_count: u32,
    /// Offset del array `u16` paralelo a `vertices` con el índice [`TextureDef`] por vértice.
    pub vertex_tex_offset: u32,
    /// Cuántos elementos `u16` hay en [`BlobHeader::vertex_tex_offset`].
    pub vertex_tex_count: u32,
    /// Offset del bloque de skyboxes panorámicos RGB565 (`128×128` por skybox).
    pub skyboxes_offset: u32,
    /// Cuántos skyboxes panorámicos contiene el blob (`0` o `10`).
    pub skyboxes_count: u32,
    /// Offset de la tabla [`TextSpan`] de los 170 diálogos de `text/us/dialogs.h`.
    pub dialogs_offset: u32,
    /// Número de entradas de diálogo en [`BlobHeader::dialogs_offset`].
    pub dialogs_count: u32,
    /// Offset de la tabla [`TextSpan`] de nombres de cursos (`15`) + actos de estrella (`90`).
    pub course_names_offset: u32,
    /// Número de entradas en [`BlobHeader::course_names_offset`].
    pub course_names_count: u32,
    /// Offset del pool de bytes ASCII/UTF-8 compartido por diálogos y nombres de cursos/actos.
    pub text_pool_offset: u32,
    /// Tamaño en bytes del pool de texto.
    pub text_pool_size: u32,
    /// Offset de la tabla [`VadpcmInstrument`] extraída de `@sound ctl us`.
    pub audio_insts_offset: u32,
    /// Número de zonas de instrumento/percusión/SFX en [`BlobHeader::audio_insts_offset`].
    pub audio_insts_count: u32,
    /// Offset de la tabla [`SeqEntry`] para las secuencias musicales `.m64` (`0x00..=0x22`).
    pub audio_seqs_offset: u32,
    /// Número de descriptores [`SeqEntry`].
    pub audio_seqs_count: u32,
    /// Offset del pool concatenado de bytecodes `.m64`.
    pub audio_seq_data_offset: u32,
    /// Tamaño en bytes del pool `.m64`.
    pub audio_seq_data_size: u32,
    /// Offset del banco deduplicado de tramas VADPCM de 9 bytes (`@sound tbl us`).
    pub audio_tbl_offset: u32,
    /// Tamaño en bytes del banco VADPCM.
    pub audio_tbl_size: u32,
    /// Offset de los 2 mosaicos RGB565 `80×80` de fondo (`"SUPER MARIO 64"` y `"GAME OVER"`).
    pub title_bg_offset: u32,
    /// Tamaño en bytes de `title_bg` (`0` o `2 * 80 * 80 * 2 = 25 600`).
    pub title_bg_size: u32,
    /// Offset de la pantalla final `levels/ending/cake.png` remuestreada a `240×160` RGB565.
    pub cake_offset: u32,
    /// Tamaño en bytes de `cake` (`0` o `240 * 160 * 2 = 76 800`).
    pub cake_size: u32,
    /// Offset de la tabla [`DemoDescriptor`] de las 7 demos oficiales de N64 (`assets/demos/*.bin`).
    pub demos_offset: u32,
    /// Número de demos en [`BlobHeader::demos_offset`].
    pub demos_count: u32,
    /// Offset de los registros [`DemoInputRecord`] concatenados de todas las demos.
    pub demo_records_offset: u32,
    /// Número total de registros [`DemoInputRecord`].
    pub demo_records_count: u32,
    /// Offset de los vértices base [`GoddardBaseVertex`] de la cabeza 3D elástica de Mario.
    pub goddard_verts_offset: u32,
    /// Número de vértices base de Goddard (`645`).
    pub goddard_verts_count: u32,
    /// Offset de los índices `u16` de triángulos de la cabeza 3D de Goddard.
    pub goddard_indices_offset: u32,
    /// Número de índices `u16` de Goddard (múltiplo de 3).
    pub goddard_indices_count: u32,
    /// Offset de los descriptores [`GoddardJointDef`] de articulaciones elásticas y ojos.
    pub goddard_joints_offset: u32,
    /// Número de articulaciones de Goddard.
    pub goddard_joints_count: u32,
    /// Offset de los pesos [`GoddardSkinWeight`] por articulación.
    pub goddard_weights_offset: u32,
    /// Número de enlaces de peso de Goddard.
    pub goddard_weights_count: u32,
    /// Offset de la tabla [`SkeletonModel`] ordenada por `(level, model)`.
    pub skel_models_offset: u32,
    /// Número de esqueletos jerárquicos compilados.
    pub skel_models_count: u32,
    /// Offset de los nodos [`SkeletonNode`] de todos los esqueletos.
    pub skel_nodes_offset: u32,
    /// Número total de nodos [`SkeletonNode`].
    pub skel_nodes_count: u32,
    /// Offset de los descriptores [`AnimClipDef`] (`0..209` Mario + clips de actores/jefes).
    pub anim_clips_offset: u32,
    /// Número total de clips [`AnimClipDef`].
    pub anim_clips_count: u32,
    /// Offset del banco `u16` de pares `(max_frame, offset)` de animación (`indices`).
    pub anim_indices_offset: u32,
    /// Número de elementos `u16` en [`BlobHeader::anim_indices_offset`].
    pub anim_indices_count: u32,
    /// Offset del banco `i16` de muestras de traslación/rotación (`values`).
    pub anim_values_offset: u32,
    /// Número de elementos `i16` en [`BlobHeader::anim_values_offset`].
    pub anim_values_count: u32,
}

/// Dimensión lateral en píxeles de cada mosaico de fondo de portada (`80×80`).
pub const TITLE_BG_TILE_DIM: usize = 80;
/// Número de píxeles RGB565 por mosaico de portada (`6 400` = `12,5 KiB`).
pub const TITLE_BG_TILE_PIXELS: usize = TITLE_BG_TILE_DIM * TITLE_BG_TILE_DIM;

/// Anchura en píxeles de la imagen final `cake.png` en el blob (`240`).
pub const ENDING_CAKE_WIDTH: usize = 240;
/// Altura en píxeles de la imagen final `cake.png` en el blob (`160`).
pub const ENDING_CAKE_HEIGHT: usize = 160;
/// Número de píxeles RGB565 de la imagen final `cake.png` (`38 400` = `75 KiB`).
pub const ENDING_CAKE_PIXELS: usize = ENDING_CAKE_WIDTH * ENDING_CAKE_HEIGHT;

/// `MeshRef` centinela reservado para la malla dinámica deformada en tiempo real de Goddard.
pub const DYNAMIC_GODDARD_MESH: MeshRef = MeshRef(0xFFFE);

/// Descriptor de una secuencia de demo grabada de N64 (`12 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DemoDescriptor {
    /// Identificador N64 del nivel donde arranca la demo (`LevelId as u8`).
    pub level_id: u8,
    /// Relleno explícito de alineación a 4 bytes.
    pub _pad: [u8; 3],
    /// Primer índice en la sección `demo_records`.
    pub start_record: u32,
    /// Cantidad de registros [`DemoInputRecord`] de esta demo.
    pub record_count: u32,
}

/// Registro comprimido por repeticiones de entrada de mando (`struct DemoInput`, `4 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DemoInputRecord {
    /// Cuántos fotogramas dura esta entrada (`0` = fin de secuencia).
    pub timer: u8,
    /// Eje X crudo del stick analógico (`-80..=80`).
    pub stick_x: i8,
    /// Eje Y crudo del stick analógico (`-80..=80`).
    pub stick_y: i8,
    /// Máscara alta de botones de demo (`0x80=A, 0x40=B, 0x20=Z, 0x10=START`).
    pub buttons: u8,
}

/// Vértice base en espacio de cabeza del subsistema Goddard (`16 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct GoddardBaseVertex {
    /// Coordenadas de reposo en espacio de la cabeza (`-600..+770`).
    pub pos: [i16; 3],
    /// Submalla (`0=cara/gorra, 1=ojo_der, 2=ojo_izq, 3=ceja_der, 4=ceja_izq, 5=bigote`).
    pub part: u8,
    /// Identificador de material Goddard.
    pub mat_id: u8,
    /// Normal unitaria `[nx, ny, nz, 127]` precalculada sobre las caras de la submalla.
    pub normal: [i8; 4],
    /// Color difuso RGBA del material Goddard (`[r, g, b, 255]`).
    pub color: [u8; 4],
}

const _: () = assert!(
    core::mem::size_of::<GoddardBaseVertex>() == 16
        && core::mem::align_of::<GoddardBaseVertex>() == 4,
    "GoddardBaseVertex debe medir 16 bytes alineados a 4"
);

/// Descriptor de articulación elástica agarrable de Goddard (`16 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct GoddardJointDef {
    /// Posición de reposo del punto de agarre en espacio de la cabeza.
    pub init_pos: [i16; 3],
    /// Submalla principal asociada (`0=cara, 3=ceja_der, 4=ceja_izq, 5=bigote`).
    pub part: u8,
    /// Tipo semántico (`0=nariz, 1=oreja_der, 2=oreja_izq, 3=gorra, 4=mandibula, 5=labio, 6=parpado, 7=ceja, 8=bigote`).
    pub kind: u8,
    /// Primer índice en `goddard_weights`.
    pub weight_start: u16,
    /// Cantidad de vértices influenciados por esta articulación.
    pub weight_count: u16,
    /// Radio de captura táctil/cursor en unidades de cabeza.
    pub grab_radius: i16,
    /// Relleno explícito.
    pub _pad: u16,
}

const _: () = assert!(
    core::mem::size_of::<GoddardJointDef>() == 16 && core::mem::align_of::<GoddardJointDef>() == 4,
    "GoddardJointDef debe medir 16 bytes alineados a 4"
);

/// Vínculo de peso lineal (`SetSkinWeight`) entre una articulación Goddard y un vértice (`4 B`).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct GoddardSkinWeight {
    /// Índice global del vértice en `goddard_verts`.
    pub vtx_idx: u16,
    /// Peso en punto fijo Q0.8 (`256` = `100 %`).
    pub weight_q8: u16,
}

/// Cabecera de un esqueleto jerárquico evaluable en tiempo real (`12 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SkeletonModel {
    /// Espacio de nivel (`MODEL_LEVEL_GLOBAL` o `LevelId as u8`).
    pub level: u8,
    /// Identificador `MODEL_*`.
    pub model: u8,
    /// Banderas del esqueleto (`bit 0` = es Mario y aplica `189 / y_trans_divisor` + `mario_misc`).
    pub flags: u16,
    /// Primer nodo [`SkeletonNode`] en `skel_nodes`.
    pub node_start: u16,
    /// Número de nodos [`SkeletonNode`] del árbol en preorden.
    pub node_count: u16,
    /// Primer clip [`AnimClipDef`] en `anim_clips` para la tabla local del actor.
    pub anim_start: u16,
    /// Cantidad de clips [`AnimClipDef`] asociados a este modelo.
    pub anim_count: u16,
}

/// Constantes para [`SkeletonNode::kind`], [`SkeletonNode::switch_kind`] y [`SkeletonNode::flags`].
pub mod skel_flags {
    /// `SkeletonModel::flags`: el modelo es `mario_geo` (`unkB0 = 189` y ganchos `mario_misc.c`).
    pub const MODEL_IS_MARIO: u16 = 1 << 0;

    /// `SkeletonNode::kind`: hueso `GEO_ANIMATED_PART` (consume canal de [`AnimClipDef`]).
    pub const KIND_ANIMATED_PART: u8 = 0;
    /// `SkeletonNode::kind`: nodo de transformación estática (`GEO_TRANSLATE_ROTATE`, `GEO_SCALE`, `GEO_DISPLAY_LIST`).
    pub const KIND_STATIC: u8 = 1;
    /// `SkeletonNode::kind`: nodo procedural `geo_mario_tilt_torso`.
    pub const KIND_MARIO_TORSO_TILT: u8 = 2;
    /// `SkeletonNode::kind`: nodo procedural `geo_mario_head_rotation`.
    pub const KIND_MARIO_HEAD_ROT: u8 = 3;
    /// `SkeletonNode::kind`: nodo procedural `geo_mario_rotate_wing_cap_wings` izquierdo.
    pub const KIND_MARIO_WING_LEFT: u8 = 4;
    /// `SkeletonNode::kind`: nodo procedural `geo_mario_rotate_wing_cap_wings` derecho.
    pub const KIND_MARIO_WING_RIGHT: u8 = 5;

    /// `SkeletonNode::switch_kind`: sin selector `GEO_SWITCH_CASE`.
    pub const SWITCH_NONE: u8 = 0;
    /// `geo_switch_mario_cap_on_off` (`0=gorra puesta, 1=sin gorra`).
    pub const SWITCH_MARIO_CAP: u8 = 1;
    /// `geo_switch_mario_eyes` (`0=abiertos, 1=semi, 2=cerrados, 7=mareado/muerto`).
    pub const SWITCH_MARIO_EYES: u8 = 2;
    /// `geo_switch_mario_hand` mano izquierda (`0=cerrada, 1=abierta`).
    pub const SWITCH_MARIO_LEFT_HAND: u8 = 3;
    /// `geo_switch_mario_hand` mano derecha (`0=cerrada, 1=abierta, 2=victoria, 3=gorra, 4=gorra_alada`).
    pub const SWITCH_MARIO_RIGHT_HAND: u8 = 4;
    /// Selector genérico de aspecto/parpadeo de actor (`0` activo por defecto).
    pub const SWITCH_ACTOR_STATE: u8 = 5;

    /// `SkeletonNode::flags`: nodo `GEO_BILLBOARD`.
    pub const NODE_BILLBOARD: u16 = 1 << 0;
    /// `SkeletonNode::flags`: sombra proyectada `LAYER_TRANSPARENT_DECAL`.
    pub const NODE_SHADOW_DECAL: u16 = 1 << 1;
    /// `SkeletonNode::flags`: dibuja solo cuando Mario lleva activa `MARIO_WING_CAP`.
    pub const NODE_WING_CAP_ONLY: u16 = 1 << 2;
    /// `SkeletonNode::flags`: reinicia el cursor de atributos al inicio de una rama alternativa de `GEO_SWITCH_CASE`.
    pub const NODE_REWIND_ANIM_BRANCH: u16 = 1 << 3;
    /// `SkeletonNode::flags`: guarda el cursor de atributos antes de entrar en un `GEO_SWITCH_CASE` animado.
    pub const NODE_MARK_ANIM_SWITCH: u16 = 1 << 4;
}

/// Nodo en preorden de un árbol `GeoLayout` esquelético (`24 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct SkeletonNode {
    /// Índice relativo del padre dentro del esqueleto (`-1` = raíz).
    pub parent: i16,
    /// Malla asociada, o [`SkeletonNode::SIN_MALLA`] (`u16::MAX`) si es solo articulación.
    pub mesh: u16,
    /// Factor de escala local en Q8.8 (`256` = `1.0`).
    pub scale_q8: u16,
    /// Capa de render (`0..7`).
    pub layer: u8,
    /// Tipo de evaluación ([`skel_flags`]).
    pub kind: u8,
    /// Selector `GEO_SWITCH_CASE` ([`skel_flags`]).
    pub switch_kind: u8,
    /// Caso activo requerido dentro de `switch_kind`.
    pub switch_case: u8,
    /// Banderas del nodo ([`skel_flags`]).
    pub flags: u16,
    /// Desplazamiento local `[dx, dy, dz]`.
    pub offset: [i16; 3],
    /// Rotación fija local `[rx, ry, rz]` en ángulos binarios N64 (`s16`, orden ZXY).
    pub fixed_rot: [i16; 3],
}

impl SkeletonNode {
    /// Centinela de hueso sin malla visual directa (`NULL` en `GEO_ANIMATED_PART`).
    pub const SIN_MALLA: u16 = u16::MAX;
}

impl Default for SkeletonNode {
    fn default() -> Self {
        Self {
            parent: -1,
            mesh: Self::SIN_MALLA,
            scale_q8: 256,
            layer: 1,
            kind: skel_flags::KIND_STATIC,
            switch_kind: skel_flags::SWITCH_NONE,
            switch_case: 0,
            flags: 0,
            offset: [0, 0, 0],
            fixed_rot: [0, 0, 0],
        }
    }
}

const _: () = assert!(
    core::mem::size_of::<SkeletonNode>() == 24 && core::mem::align_of::<SkeletonNode>() == 4,
    "SkeletonNode debe medir 24 bytes alineados a 4 para XIP zero-copy"
);

/// Descriptor completo de un `struct Animation` de C en el banco XIP (`20 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct AnimClipDef {
    /// Banderas N64 (`ANIM_FLAG_*`).
    pub flags: i16,
    /// Divisor de traslación de raíz (`animYTransDivisor`).
    pub y_trans_divisor: i16,
    /// Fotograma inicial (`startFrame`).
    pub start_frame: i16,
    /// Inicio de bucle (`loopStart`).
    pub loop_start: i16,
    /// Fin exclusivo de bucle (`loopEnd`, `0` si el slot está vacío).
    pub loop_end: i16,
    /// Número de pares de 3 canales en `indices` (`ANIMINDEX_NUMPARTS`).
    pub bone_count: u16,
    /// Primer elemento `u16` dentro de `anim_indices`.
    pub index_offset: u32,
    /// Primer elemento `i16` dentro de `anim_values`.
    pub values_offset: u32,
}

const _: () = assert!(
    core::mem::size_of::<AnimClipDef>() == 20 && core::mem::align_of::<AnimClipDef>() == 4,
    "AnimClipDef debe medir 20 bytes alineados a 4 para XIP zero-copy"
);

/// Rango de texto en el pool `text_pool` del blob (`8 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct TextSpan {
    /// Desplazamiento en bytes dentro de `text_pool`.
    pub offset: u32,
    /// Longitud en bytes.
    pub len: u16,
    /// Metadato auxiliar (`lines_per_box` en diálogos; `course_idx` en actos).
    pub extra: u16,
}

/// Zona de instrumento melódico, percusión o efecto de sonido N64 VADPCM (`96 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct VadpcmInstrument {
    /// Banco `CTL` (`0..38`).
    pub bank_id: u8,
    /// `0..127` = instrumento melódico (`chan_setinstr`), `0x80 | drum` = percusión.
    pub inst_id: u8,
    /// Nota MIDI mínima inclusiva cubierta por esta zona (`0..=127`).
    pub key_lo: u8,
    /// Nota MIDI máxima inclusiva cubierta por esta zona (`0..=127`).
    pub key_hi: u8,
    /// Velocidad de caída ADSR (`release_rate`).
    pub release_rate: u8,
    /// Panorama estéreo (`0..=127`, `64` = centro).
    pub pan: u8,
    /// Relleno explícito de alineación a 4 bytes.
    pub _pad: u16,
    /// Desplazamiento en bytes dentro de `audio_tbl` (múltiplo de 9 o inicio de onda).
    pub tbl_offset: u32,
    /// Tamaño útil en bytes de las tramas VADPCM de 9 bytes.
    pub sample_bytes: u32,
    /// Índice de muestra PCM donde comienza el bucle.
    pub loop_start: u32,
    /// Índice de muestra PCM donde termina el bucle.
    pub loop_end: u32,
    /// Contador de bucle (`0` = una sola reproducción, `!= 0` = bucle continuo).
    pub loop_count: i32,
    /// Factor de afinación base en Q16.16 respecto a `32 000 Hz` (`Sound.tuning * 65536`).
    pub tuning_q16: u32,
    /// Libro de predictores VADPCM de orden 2 (`2 predictores × 2 vectores × 8 = 32` `i16`).
    pub book: [i16; 32],
}

impl Default for VadpcmInstrument {
    fn default() -> Self {
        Self::zeroed()
    }
}

const _: () = assert!(
    core::mem::size_of::<VadpcmInstrument>() == 96
        && core::mem::align_of::<VadpcmInstrument>() == 4,
    "VadpcmInstrument debe medir 96 bytes alineados a 4 para acceso zero-copy"
);

/// Descriptor de una secuencia `.m64` en el blob (`12 B`, zero-copy).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SeqEntry {
    /// Desplazamiento dentro de `audio_seq_data`.
    pub offset: u32,
    /// Tamaño en bytes de la secuencia `.m64`.
    pub len: u32,
    /// Banco `CTL` principal de la secuencia (según `sound/sequences.json`).
    pub primary_bank: u8,
    /// Banco `CTL` alternativo (p. ej. `0x21` en `0A_level_spooky`), o `0xFF`.
    pub secondary_bank: u8,
    /// Relleno explícito.
    pub _pad: u16,
}

/// Téxel centinela RGB565 que codifica transparencia de recorte (*alpha cutout*).
///
/// Usa `G6 == 1` (`0x0020`, `R=0, G=1, B=0`), un valor inalcanzable al expandir los 5 bits de
/// verde de una textura opaca `RGBA16` de N64 (`(g5 << 1) | (g5 >> 4)` salta de `0` a `2`), lo que
/// permite almacenar téxeles opacos en RGB565 nativo sin desplazamientos por píxel y descartar
/// téxeles transparentes con una sola comparación entera.
pub const TRANSPARENT_TEXEL: u16 = 0x0020;

/// Dimensión lateral en píxeles de cada skybox panorámico reconstruido en el blob (`128×128`).
pub const SKYBOX_DIM: usize = 128;

/// Número de píxeles RGB565 por skybox panorámico (`16 384` téxeles = `32 KiB`).
pub const SKYBOX_PIXELS: usize = SKYBOX_DIM * SKYBOX_DIM;

/// Banderas de muestreo y combinación de [`TextureDef::flags`].
pub mod tex_flags {
    /// Fija la coordenada S (U) a `[0, width - 1]` (`G_TX_CLAMP`).
    pub const CLAMP_S: u16 = 1 << 0;
    /// Fija la coordenada T (V) a `[0, height - 1]` (`G_TX_CLAMP`).
    pub const CLAMP_T: u16 = 1 << 1;
    /// Espeja la coordenada S (U) en repeticiones impares (`G_TX_MIRROR`).
    pub const MIRROR_S: u16 = 1 << 2;
    /// Espeja la coordenada T (V) en repeticiones impares (`G_TX_MIRROR`).
    pub const MIRROR_T: u16 = 1 << 3;
    /// El téxel reemplaza al color sombreado sin modular (`G_CC_DECALRGB` / `G_CC_DECALRGBA`).
    pub const DECAL: u16 = 1 << 4;
    /// Mezcla por alfa sobre color sombreado (`G_CC_BLENDRGBA` / `G_CC_BLENDRGBFADEA`): donde el
    /// téxel es opaco se dibuja `TEXEL0` puro (ojos, bigote, emblema `'M'`, botones amarillos) y
    /// donde es transparente se conserva el color iluminado del vértice (`SHADE`).
    pub const BLEND_SHADE: u16 = 1 << 5;
}

/// Descriptor de una textura individual dentro del [`TextureAtlas`] en Flash XIP (`12 B`).
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct TextureDef {
    /// Desplazamiento en bytes desde el inicio de la sección `textures` del blob.
    pub offset: u32,
    /// Anchura en téxeles (potencia de dos en N64: 8, 16, 32, 64).
    pub width: u16,
    /// Altura en téxeles (potencia de dos en N64: 8, 16, 32, 64).
    pub height: u16,
    /// Banderas de direccionamiento y combinación ([`tex_flags`]).
    pub flags: u16,
    /// Relleno explícito para alineación a 4 bytes.
    pub _pad: u16,
}

impl TextureDef {
    /// Centinela de vértice sin textura asignada en la sección `vertex_tex`.
    pub const SIN_TEXTURA: u16 = u16::MAX;
    /// Centinela de 12 bits para un triángulo sin textura empaquetado en `TriUv`.
    pub const PACKED_SIN_TEXTURA: u16 = 0x0FFF;
}

const _: () = assert!(
    core::mem::size_of::<TextureDef>() == 12 && core::mem::align_of::<TextureDef>() == 4,
    "TextureDef debe medir 12 bytes y alinearse a 4 para acceso zero-copy en XIP Flash"
);

/// Cabecera de una malla en el blob.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct MeshHeader {
    /// ID de la malla.
    pub mesh_id: u16,
    /// Banderas de la malla. Ver [`mesh_flags`].
    pub flags: u16,
    /// Con qué luz se ilumina, como índice en la tabla de luces.
    ///
    /// [`MeshHeader::SIN_LUZ`] si la lista no cargó ninguna. Solo lo miran las mallas marcadas
    /// con [`mesh_flags::NORMALS`]: en las demás los cuatro bytes del vértice son un color y no
    /// hay nada que iluminar.
    pub light: u16,
    /// Relleno explícito para que el layout sea estable.
    pub _pad: u16,
    /// Offset al primer vértice en el slice global de vértices.
    pub vertex_start: u32,
    /// Cantidad de vértices de la malla.
    pub vertex_count: u32,
    /// Offset al primer índice en el slice global de índices.
    pub index_start: u32,
    /// Cantidad de índices de la malla. Siempre múltiplo de tres.
    ///
    /// **Sin esto una malla no se puede dibujar.** Un rango de vértices no dice qué triángulos
    /// forman: el formato anterior tenía `vertex_start` y `vertex_count` y nada más, con lo que
    /// era imposible reconstruir una sola cara.
    pub index_count: u32,
}

/// Nivel al que pertenece un modelo que no es de ningún nivel en concreto.
///
/// Los modelos comunes —Mario, las monedas, las estrellas— se cargan desde `levels/scripts.c`,
/// fuera de cualquier carpeta de nivel.
pub const MODEL_LEVEL_GLOBAL: u8 = 0xFF;

/// Espacio de tabla `(level, pose_id)` reservado en el blob para las poses esqueléticas de Mario.
///
/// Permite seleccionar en tiempo real la pose 3D de Mario según su animación activa leyendo
/// directamente desde Flash XIP con cero coste de SRAM.
pub const MARIO_POSE_LEVEL: u8 = 0xFE;

/// Espacios `(level, model_id)` reservados para las fases esqueléticas `1..=3` de actores globales.
pub const ACTOR_GLOBAL_PHASE_1: u8 = 0xFD;
/// Fase esquelética `2` de actores globales.
pub const ACTOR_GLOBAL_PHASE_2: u8 = 0xFC;
/// Fase esquelética `3` de actores globales.
pub const ACTOR_GLOBAL_PHASE_3: u8 = 0xFB;
/// Espacio `(level, model_id)` reservado para los modelos 3D de `levels/intro` (logo SM64 y copyright).
pub const INTRO_MODEL_LEVEL: u8 = 0xFA;
/// Espacio `(level, model_id)` reservado para los modelos 3D de `levels/menu` (`File Select` y mano 3D).
pub const MENU_MODEL_LEVEL: u8 = 0xF9;
/// Bit OR sobre `level` (`1..=36`) para la fase esquelética `1` de actores específicos de nivel.
pub const LEVEL_POSE_PHASE1_BIT: u8 = 0x40;
/// Bit OR sobre `level` (`1..=36`) para la fase esquelética `2` de actores específicos de nivel.
pub const LEVEL_POSE_PHASE2_BIT: u8 = 0x80;

/// Identificadores de modelo bajo [`INTRO_MODEL_LEVEL`] (`levels/intro/leveldata.c`).
pub mod intro_models {
    /// Logo 3D completo `"SUPER MARIO 64"` (`intro_seg7_dl_logo`).
    pub const LOGO: u8 = 1;
    /// Emblemas `"TM"` y `"© 1996 Nintendo"` (`intro_seg7_dl_copyright`).
    pub const COPYRIGHT: u8 = 2;
}

/// Identificadores de modelo bajo [`MENU_MODEL_LEVEL`] (`levels/menu/{script.c,leveldata.c}`).
pub mod menu_models {
    /// Botón 3D biselado `MARIO A..D` con partida existente (`MODEL_MAIN_MENU_MARIO_SAVE_BUTTON`).
    pub const MARIO_SAVE_BUTTON: u8 = 0x03;
    /// Botón rojo `ERASE` (`MODEL_MAIN_MENU_RED_ERASE_BUTTON`).
    pub const RED_ERASE_BUTTON: u8 = 0x04;
    /// Botón azul `COPY` (`MODEL_MAIN_MENU_BLUE_COPY_BUTTON`).
    pub const BLUE_COPY_BUTTON: u8 = 0x05;
    /// Fondo amarillo biselado de la sala `File Select` (`MODEL_MAIN_MENU_YELLOW_FILE_BUTTON`).
    pub const YELLOW_FILE_BUTTON: u8 = 0x06;
    /// Botón verde `SCORE` (`MODEL_MAIN_MENU_GREEN_SCORE_BUTTON`).
    pub const GREEN_SCORE_BUTTON: u8 = 0x07;
    /// Botón `MARIO` expandido en submenú (`MODEL_MAIN_MENU_MARIO_SAVE_BUTTON_FADE`).
    pub const MARIO_SAVE_BUTTON_FADE: u8 = 0x08;
    /// Botón `MARIO A..D` vacío `NEW` (`MODEL_MAIN_MENU_MARIO_NEW_BUTTON`).
    pub const MARIO_NEW_BUTTON: u8 = 0x09;
    /// Botón `NEW` expandido (`MODEL_MAIN_MENU_MARIO_NEW_BUTTON_FADE`).
    pub const MARIO_NEW_BUTTON_FADE: u8 = 0x0A;
    /// Botón púrpura `SOUND` (`MODEL_MAIN_MENU_PURPLE_SOUND_BUTTON`).
    pub const PURPLE_SOUND_BUTTON: u8 = 0x0B;
    /// Botón genérico blanco (`STEREO / MONO / HEADSET / RETURN`, `MODEL_MAIN_MENU_GENERIC_BUTTON`).
    pub const GENERIC_BUTTON: u8 = 0x0C;
    /// Guante blanco 3D abierto (`dl_menu_idle_hand`).
    pub const IDLE_HAND: u8 = 0x0D;
    /// Guante blanco 3D pellizcando (`dl_menu_grabbing_hand`).
    pub const GRABBING_HAND: u8 = 0x0E;
}

/// Índices de pose precalculados bajo [`MARIO_POSE_LEVEL`] en la tabla de modelos del blob.
pub mod mario_poses {
    /// Reposo de pie (`IDLE_HEAD_LEFT` `0xC3`).
    pub const IDLE: u8 = 0;
    /// Primer fotograma del ciclo de caminar/trotar (`WALKING` `0x48`, 8 fases: `1..=8`).
    pub const WALK_BASE: u8 = 1;
    /// Número de fases equiespaciadas del ciclo de caminar.
    pub const WALK_PHASES: u8 = 8;
    /// Primer fotograma del ciclo de carrera (`RUNNING` `0x72`, 4 fases: `9..=12`).
    pub const RUN_BASE: u8 = 9;
    /// Número de fases equiespaciadas del ciclo de carrera.
    pub const RUN_PHASES: u8 = 4;
    /// Salto simple (`SINGLE_JUMP` `0x4D`).
    pub const SINGLE_JUMP: u8 = 13;
    /// Salto doble (`DOUBLE_JUMP_RISE` `0x4C`).
    pub const DOUBLE_JUMP: u8 = 14;
    /// Giro aéreo / aparición (`FORWARD_SPINNING` `0x6F`).
    pub const FORWARD_SPIN: u8 = 15;
    /// Caída libre (`GENERAL_FALL` `0x56`).
    pub const GENERAL_FALL: u8 = 16;
    /// Agachado (`CROUCHING` `0x98`).
    pub const CROUCH: u8 = 17;
    /// Zambullida (`DIVE` `0x88`).
    pub const DIVE: u8 = 18;
    /// Deslizamiento sentado/panza (`SLIDE` `0x91`).
    pub const SLIDE: u8 = 19;
    /// Derrape de frenada (`SKID_ON_GROUND` `0x0F`).
    pub const SKID: u8 = 20;
    /// Retroceso por golpe (`BACKWARD_KB` `0x7B`).
    pub const BACKWARD_KB: u8 = 21;
    /// Flotando en el agua (`WATER_IDLE` `0xB2`).
    pub const WATER_IDLE: u8 = 22;
    /// Celebración / saludo (`TAKE_CAP_OFF_THEN_ON` `0x37`).
    pub const CELEBRATE: u8 = 23;
    /// Salto triple / pirueta frontal (`TRIPLE_JUMP` `0xC9`).
    pub const TRIPLE_JUMP: u8 = 24;
    /// Voltereta lateral (`SIDE_FLIP` `0xBF`).
    pub const SIDE_FLIP: u8 = 25;
    /// Mortal hacia atrás (`BACKFLIP` `0x04`).
    pub const BACKFLIP: u8 = 26;
    /// Salto largo (`FAST_LONGJUMP` `0x13`).
    pub const LONG_JUMP: u8 = 27;
    /// Puñetazo inicial (`FIRST_PUNCH` `0x67`).
    pub const PUNCH_1: u8 = 28;
    /// Segundo puñetazo (`SECOND_PUNCH` `0x68`).
    pub const PUNCH_2: u8 = 29;
    /// Patada (`GROUND_KICK` `0x66`).
    pub const KICK: u8 = 30;
    /// Salto bomba (`GROUND_POUND` `0x3C`).
    pub const GROUND_POUND: u8 = 31;
    /// Agarrado a cornisa (`IDLE_ON_LEDGE` `0x33`).
    pub const LEDGE_GRAB: u8 = 32;
    /// Escalando mástil/árbol (4 fases: `33..=36`, `CLIMB_UP_POLE` `0x05`).
    pub const CLIMB_BASE: u8 = 33;
    /// Fases de escalada.
    pub const CLIMB_PHASES: u8 = 4;
    /// Brazada de natación (4 fases: `37..=40`, `SWIM_PART1` `0xA6`).
    pub const SWIM_BASE: u8 = 37;
    /// Fases de natación.
    pub const SWIM_PHASES: u8 = 4;
    /// Vuelo con Gorra Alada (`WING_CAP_FLY` `0x2A`).
    pub const WING_FLY: u8 = 41;
    /// Sujetando objeto pesado / Rey Bob-omb (`IDLE_HEAVY_OBJ` `0x30`).
    pub const HOLD_HEAVY: u8 = 42;
    /// Girando a Bowser por la cola (4 fases: `43..=46`, `TWirling`/`HOLDING_BOWSER` `0x3E`).
    pub const BOWSER_SPIN_BASE: u8 = 43;
    /// Fases del giro de Bowser.
    pub const BOWSER_SPIN_PHASES: u8 = 4;
    /// Gateando (4 fases: `47..=50`, `CRAWLING` `0x99`).
    pub const CRAWL_BASE: u8 = 47;
    /// Fases de gateo.
    pub const CRAWL_PHASES: u8 = 4;
    /// Derrotado / sin aliento (`DYING_ON_STOMACH` `0x2E`).
    pub const DYING: u8 = 51;
}

/// Un modelo del juego: dónde están sus piezas.
///
/// # La clave es (nivel, modelo), y no el modelo a secas
///
/// Los identificadores `MODEL_*` **se reutilizan entre niveles**: de 412 nombres solo hay 185
/// valores distintos, y `0x17` es el árbol de Bob-omb Battlefield, el de Wet-Dry World, el de
/// los jardines del castillo y el de Whomp's Fortress a la vez.
///
/// Una tabla indexada solo por el número daría el árbol equivocado en tres niveles de cada
/// cuatro, y sería un fallo silencioso: se dibuja *un* árbol, solo que no el que toca.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct ModelHeader {
    /// El nivel, o [`MODEL_LEVEL_GLOBAL`].
    pub level: u8,
    /// El valor del `MODEL_*`.
    pub model: u8,
    /// Índice de la primera pieza.
    pub part_start: u16,
    /// Cuántas piezas tiene.
    pub part_count: u16,
    /// Relleno explícito.
    pub _pad: u16,
}

/// El terreno de un área de nivel.
///
/// # Por qué va aparte de los modelos
///
/// Comparte la forma —unas piezas colocadas— pero no el espacio de nombres: el área 1 y el
/// modelo 1 no tienen nada que ver, y meterlos en la misma tabla obligaría a inventar una
/// convención para distinguirlos. Un `u8` de más en el blob cuesta menos que esa convención.
///
/// Sus piezas viven en el mismo array que las de los modelos: son lo mismo, una malla con su
/// sitio, y duplicar la sección solo duplicaría el código que la lee.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct AreaHeader {
    /// El nivel.
    pub level: u8,
    /// El índice del área dentro del nivel, tal como lo nombra `AREA(...)`.
    pub area: u8,
    /// Índice de la primera pieza.
    pub part_start: u16,
    /// Cuántas piezas tiene.
    pub part_count: u16,
    /// Relleno explícito.
    pub _pad: u16,
}

/// Un objeto que aparece al entrar en un área.
///
/// # El área va dentro y no en una cabecera aparte
///
/// Las apariciones se recorren enteras al cargar un área y nunca en medio de un frame, así que
/// no hace falta índice ni búsqueda binaria: un filtro lineal sobre la tabla cuesta menos que
/// mantener una tabla de rangos ordenada, y no hay ningún camino caliente que lo note.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct Spawn {
    /// El nivel.
    pub level: u8,
    /// El área dentro del nivel.
    pub area: u8,
    /// Con qué modelo se dibuja.
    pub model: u8,
    /// Qué comportamiento tiene, como número de `BehaviorType`.
    ///
    /// La referencia tiene 237 comportamientos distintos y el motor siete, así que casi todos
    /// llegan como estáticos: **se dibujan donde deben y no hacen nada**. Un mundo con sus
    /// árboles y sus rejas quietos se parece mucho más al juego que uno vacío, pero conviene no
    /// confundirlo con tener los objetos.
    pub behavior: u8,
    /// Dónde aparece.
    pub pos: [i16; 3],
    /// Su giro alrededor del eje vertical (`oFaceAngleYaw` / `oMoveAngleYaw`).
    pub yaw: i16,
    /// Su cabeceo inicial (`oFaceAnglePitch` / `oMoveAnglePitch`, `MOT-06`).
    pub pitch: i16,
    /// Su alabeo inicial (`oFaceAngleRoll` / `oMoveAngleRoll`, `MOT-06`).
    pub roll: i16,
    /// El byte compacto de parámetros del comportamiento (`BPARAM2` o código legado).
    pub param: u8,
    /// En qué actos aparece. Cero es «en todos».
    pub acts: u8,
    /// Índice en [`behaviors::BEHAVIORS`], o [`Spawn::SIN_COMPORTAMIENTO`].
    pub bhv: u16,
    /// Palabra completa de 32 bits `oBehParams` (`BPARAM1 << 24 | BPARAM2 << 16 | BPARAM3 << 8 | BPARAM4`).
    pub bhv_params: u32,
}

impl Spawn {
    /// Valor de [`Spawn::bhv`] cuando el nombre no estaba en la tabla.
    pub const SIN_COMPORTAMIENTO: u16 = u16::MAX;

    /// Primer byte `BPARAM1` (`(oBehParams >> 24) & 0xFF`).
    #[inline]
    #[must_use]
    pub const fn bparam1(&self) -> u8 {
        ((self.bhv_params >> 24) & 0xFF) as u8
    }

    /// Segundo byte `BPARAM2` (`(oBehParams >> 16) & 0xFF` = `oBehParams2ndByte`).
    #[inline]
    #[must_use]
    pub const fn bparam2(&self) -> u8 {
        ((self.bhv_params >> 16) & 0xFF) as u8
    }

    /// El comportamiento compilado de este objeto, si lo tiene.
    ///
    /// Devuelve `None` también cuando el índice se sale de la tabla, que es lo que pasaría si el
    /// blob se generó contra una referencia distinta de la que compiló el motor. Un índice fuera
    /// de rango es un blob viejo, no un objeto sin comportamiento; pero tratarlo como estático
    /// degrada en vez de reventar, y el recuento sale en `asset-extract`.
    #[must_use]
    pub fn comportamiento(&self) -> Option<&'static behaviors::CompiledBehavior> {
        behaviors::BEHAVIORS.get(self.bhv as usize).map(|(_, b)| b)
    }

    /// El nombre del comportamiento en la referencia, si el índice resuelve.
    #[must_use]
    pub fn nombre_comportamiento(&self) -> Option<&'static str> {
        behaviors::BEHAVIORS.get(self.bhv as usize).map(|(n, _)| *n)
    }
}

impl MeshHeader {
    /// Valor de [`MeshHeader::light`] cuando la lista no cargó ninguna.
    pub const SIN_LUZ: u16 = u16::MAX;
}

/// Una luz de la referencia: ambiente, difusa y direccion.
///
/// # A diferencia de las texturas, este dato SI esta
///
/// Un `Lights1` de la referencia son nueve numeros escritos en el propio codigo C
/// (`gdSPDefLights1`), no una imagen que haya que sacar de una ROM. Por eso la iluminacion se
/// puede reconstruir entera y las texturas no.
///
/// Son 1.090 definiciones y 2.918 cargas en el juego.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct LightDef {
    /// Color ambiente, RGB.
    pub ambient: [u8; 3],
    /// Relleno explicito.
    pub _pad0: u8,
    /// Color de la luz direccional, RGB.
    pub diffuse: [u8; 3],
    /// Relleno explicito.
    pub _pad1: u8,
    /// Direccion de la luz, en bytes **con signo**.
    ///
    /// Leerlos sin signo pondria todas las luces del juego apuntando al mismo octante.
    pub dir: [i8; 3],
    /// Relleno explicito.
    pub _pad2: u8,
}

/// Una pieza de un modelo: una malla colocada y orientada en su sitio.
#[repr(C, align(4))]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct ModelPart {
    /// La malla que la dibuja.
    pub mesh: u16,
    /// Escala uniforme en punto fijo Q8.8: `256` es 1.0.
    ///
    /// Sale de `GEO_SCALE`, cuyo valor más frecuente es un cuarto. Ignorarla deja los actores
    /// cuatro veces más grandes.
    pub scale_q8: u16,
    /// Capa de render, 0..7. El orden **es** la semántica de dibujo del original.
    pub layer: u8,
    /// A qué rama de un selector pertenece, o [`ModelPart::SIN_RAMA`].
    ///
    /// Las ramas de un `GEO_SWITCH_CASE` son **excluyentes**: el juego dibuja una. Dibujarlas
    /// todas produce z-fighting en los actores, donde son variantes de aspecto en la misma
    /// transformada.
    pub branch: u8,
    /// Banderas geométricas de la pieza (p. ej. [`ModelPart::PART_BILLBOARD`]).
    pub part_flags: u16,
    /// Desplazamiento acumulado desde el origen del modelo, ya escalado.
    pub offset: [i16; 3],
    /// Matriz de rotación ortonormal 3×3 acumulada de la cadena de huesos en Q2.14 (`16384` = 1.0).
    ///
    /// Representa sin bloqueo de cardán (gimbal lock) ni coste trigonométrico en tiempo de
    /// ejecución cualquier composición de `GEO_ANIMATED_PART`, `GEO_TRANSLATE_ROTATE` y
    /// `GEO_ROTATION_NODE`. Vive íntegra en Flash XIP (0 bytes de SRAM).
    pub rot_q14: [[i16; 3]; 3],
}

const _: () = assert!(
    core::mem::size_of::<ModelPart>() == 32 && core::mem::align_of::<ModelPart>() == 4,
    "ModelPart debe medir 32 bytes sin relleno implícito para acceso zero-copy alineado a 4"
);

impl ModelPart {
    /// La pieza no está dentro de ningún selector: se dibuja siempre.
    pub const SIN_RAMA: u8 = 0xFF;
    /// La pieza cuelga de un nodo `GEO_BILLBOARD` y debe encarar siempre a la cámara.
    pub const PART_BILLBOARD: u16 = 1 << 0;
    /// La pieza pertenece a `GEO_SWITCH_CASE(..., geo_switch_area)` y `branch` es `room - 1`.
    pub const PART_ROOM_SWITCH: u16 = 1 << 1;
    /// La pieza es una superficie animada `movtex` (agua, cascada, lava, arena) con scroll UV.
    pub const PART_UV_SCROLL: u16 = 1 << 2;
    /// La pieza es una copia LOD lejana de `GEO_RENDER_RANGE` que no debe duplicar a la cercana.
    pub const PART_LOD_FAR: u16 = 1 << 3;
    /// La pieza es una sombra `IA8`/`IA16` en `LAYER_TRANSPARENT_DECAL` que oscurece translúcida.
    pub const PART_SHADOW_DECAL: u16 = 1 << 4;
    /// La pieza es una lámina de `WATER_BOXES` cuyo `branch` indica el índice de caja `0..11`.
    pub const PART_WATER_BOX: u16 = 1 << 5;
    /// Unidad en punto fijo Q2.14 para [`ModelPart::rot_q14`].
    pub const ROT_Q14_ONE: i16 = 16_384;
    /// Matriz identidad 3×3 en punto fijo Q2.14.
    pub const IDENTIDAD_ROT_Q14: [[i16; 3]; 3] = [
        [Self::ROT_Q14_ONE, 0, 0],
        [0, Self::ROT_Q14_ONE, 0],
        [0, 0, Self::ROT_Q14_ONE],
    ];
}

impl Default for ModelPart {
    fn default() -> Self {
        Self {
            mesh: 0,
            scale_q8: 256,
            layer: 1,
            branch: Self::SIN_RAMA,
            part_flags: 0,
            offset: [0, 0, 0],
            rot_q14: Self::IDENTIDAD_ROT_Q14,
        }
    }
}

/// Acceso zero-copy al contenido del blob mapeado en memoria (XIP / mmap).
///
/// Es `Copy`: no posee nada, son dos referencias. Copiarlo cuesta lo mismo que prestarlo y
/// evita que quien lo guarde en una estructura tenga que pelear con el préstamo.
#[derive(Clone, Copy)]
pub struct AssetArchive<'a> {
    header: &'a BlobHeader,
    bytes: &'a [u8],
}

impl<'a> AssetArchive<'a> {
    /// Analiza un slice de bytes mapeados y valida la cabecera mágica.
    #[must_use]
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < core::mem::size_of::<BlobHeader>() {
            return None;
        }

        let (header_bytes, _) = bytes.split_at(core::mem::size_of::<BlobHeader>());
        let header: &'a BlobHeader = bytemuck::try_from_bytes(header_bytes).ok()?;

        if header.magic != BLOB_MAGIC {
            return None;
        }

        Some(Self { header, bytes })
    }

    /// Devuelve la cabecera principal.
    #[must_use]
    pub fn header(&self) -> &BlobHeader {
        self.header
    }

    /// Devuelve el slice de vértices sin deserialización ni copia en RAM.
    #[must_use]
    pub fn vertices(&self) -> Option<&'a [Vertex]> {
        self.seccion(
            self.header.vertices_offset,
            self.header.vertices_count as usize * core::mem::size_of::<Vertex>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Devuelve el slice global de índices, sin copia.
    #[must_use]
    pub fn indices(&self) -> Option<&'a [u16]> {
        self.seccion(
            self.header.indices_offset,
            self.header.indices_count as usize * core::mem::size_of::<u16>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Devuelve las cabeceras de malla, sin copia.
    #[must_use]
    pub fn meshes(&self) -> Option<&'a [MeshHeader]> {
        self.seccion(
            self.header.meshes_offset,
            self.header.meshes_count as usize * core::mem::size_of::<MeshHeader>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Los vértices y los índices de una malla concreta.
    ///
    /// **Los índices vienen rebasados a la malla**, o sea que valen `0..vertex_count` y sirven
    /// tal cual para indexar el slice devuelto. Guardarlos absolutos habría obligado a sumar
    /// el desplazamiento en cada triángulo, dentro del bucle más caliente que hay.
    ///
    /// Devuelve `None` si la referencia no existe o si el blob está truncado. **No entra en
    /// pánico**: en el target esto se lee de una flash que puede estar a medio escribir.
    #[must_use]
    pub fn mesh(&self, mesh: MeshRef) -> Option<(&'a [Vertex], &'a [u16])> {
        let cab = *self.meshes()?.get(mesh.0 as usize)?;

        let verts = self.vertices()?;
        let vs = cab.vertex_start as usize;
        let ve = vs.checked_add(cab.vertex_count as usize)?;

        let indices = self.indices()?;
        let is = cab.index_start as usize;
        let ie = is.checked_add(cab.index_count as usize)?;

        Some((verts.get(vs..ve)?, indices.get(is..ie)?))
    }

    /// La tabla de modelos, sin copia.
    #[must_use]
    pub fn models(&self) -> Option<&'a [ModelHeader]> {
        self.seccion(
            self.header.models_offset,
            self.header.models_count as usize * core::mem::size_of::<ModelHeader>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Todas las piezas de todos los modelos, sin copia.
    #[must_use]
    pub fn model_parts(&self) -> Option<&'a [ModelPart]> {
        self.seccion(
            self.header.model_parts_offset,
            self.header.model_parts_count as usize * core::mem::size_of::<ModelPart>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Las piezas de un modelo de un nivel.
    ///
    /// # Busca primero el nivel y luego el global
    ///
    /// Un `MODEL_*` puede estar definido por el nivel o ser común a todo el juego. El nivel gana
    /// —es lo que hace que cada mundo tenga su árbol— y si no lo define, se cae al global.
    ///
    /// La tabla está ordenada por `(nivel, modelo)`, así que esto es una búsqueda binaria: en la
    /// placa se llama una vez por objeto y por frame.
    #[must_use]
    pub fn model(&self, level: u8, model: u8) -> Option<&'a [ModelPart]> {
        self.buscar_modelo(level, model)
            .or_else(|| self.buscar_modelo(MODEL_LEVEL_GLOBAL, model))
    }

    /// Busca exactamente `(level, model)` sin caer a [`MODEL_LEVEL_GLOBAL`] (usado por `intro` y `menu`).
    #[must_use]
    pub fn model_exact(&self, level: u8, model: u8) -> Option<&'a [ModelPart]> {
        self.buscar_modelo(level, model)
    }

    /// La búsqueda binaria propiamente dicha.
    fn buscar_modelo(&self, level: u8, model: u8) -> Option<&'a [ModelPart]> {
        let modelos = self.models()?;
        let i = modelos
            .binary_search_by_key(&(level, model), |m| (m.level, m.model))
            .ok()?;
        let cab = modelos[i];

        let piezas = self.model_parts()?;
        let inicio = cab.part_start as usize;
        let fin = inicio.checked_add(cab.part_count as usize)?;
        piezas.get(inicio..fin)
    }

    /// La tabla de áreas, sin copia.
    #[must_use]
    pub fn areas(&self) -> Option<&'a [AreaHeader]> {
        self.seccion(
            self.header.areas_offset,
            self.header.areas_count as usize * core::mem::size_of::<AreaHeader>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Las piezas del terreno de un área.
    ///
    /// La tabla está ordenada por `(nivel, área)`, así que es una búsqueda binaria. No hay
    /// caída a un área global: el terreno de un mundo no lo comparte nadie.
    #[must_use]
    pub fn area(&self, level: u8, area: u8) -> Option<&'a [ModelPart]> {
        let areas = self.areas()?;
        let i = areas
            .binary_search_by_key(&(level, area), |a| (a.level, a.area))
            .ok()?;
        let cab = areas[i];

        let piezas = self.model_parts()?;
        let inicio = cab.part_start as usize;
        let fin = inicio.checked_add(cab.part_count as usize)?;
        piezas.get(inicio..fin)
    }

    /// Todas las luces del juego, sin copia.
    #[must_use]
    pub fn lights(&self) -> Option<&'a [LightDef]> {
        self.seccion(
            self.header.lights_offset,
            self.header.lights_count as usize * core::mem::size_of::<LightDef>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Una luz por índice.
    #[must_use]
    pub fn light(&self, i: u16) -> Option<&'a LightDef> {
        if i == MeshHeader::SIN_LUZ {
            return None;
        }
        self.lights()?.get(i as usize)
    }

    /// Todas las apariciones de objeto del juego, sin copia.
    #[must_use]
    pub fn spawns(&self) -> Option<&'a [Spawn]> {
        self.seccion(
            self.header.spawns_offset,
            self.header.spawns_count as usize * core::mem::size_of::<Spawn>(),
        )
        .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Las de un área concreta.
    ///
    /// Devuelve un iterador y no un slice: la tabla está ordenada por `(nivel, área)` pero
    /// filtrar es más honesto que prometer un rango contiguo que nadie comprueba.
    pub fn spawns_de(&self, level: u8, area: u8) -> impl Iterator<Item = &'a Spawn> {
        self.spawns()
            .unwrap_or(&[])
            .iter()
            .filter(move |s| s.level == level && s.area == area)
    }

    /// Devuelve el slice del atlas de texturas directamente desde el blob en Flash/mmap (zero-copy).
    #[must_use]
    pub fn textures(&self) -> Option<&'a [u8]> {
        self.seccion(
            self.header.textures_offset,
            self.header.textures_size as usize,
        )
    }

    /// Tabla zero-copy de descriptores [`TextureDef`] del blob.
    #[must_use]
    pub fn tex_defs(&self) -> Option<&'a [TextureDef]> {
        if self.header.tex_defs_count == 0 {
            return None;
        }
        let len =
            (self.header.tex_defs_count as usize).checked_mul(core::mem::size_of::<TextureDef>())?;
        self.seccion(self.header.tex_defs_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Obtiene un descriptor [`TextureDef`] por su índice.
    #[must_use]
    pub fn tex_def(&self, id: u16) -> Option<&'a TextureDef> {
        if id == TextureDef::SIN_TEXTURA || id == TextureDef::PACKED_SIN_TEXTURA {
            return None;
        }
        self.tex_defs()?.get(id as usize)
    }

    /// Slice zero-copy `u16` paralelo a `vertices` con el índice [`TextureDef`] de cada vértice.
    #[must_use]
    pub fn vertex_textures(&self) -> Option<&'a [u16]> {
        if self.header.vertex_tex_count == 0 {
            return None;
        }
        let len = (self.header.vertex_tex_count as usize).checked_mul(2)?;
        self.seccion(self.header.vertex_tex_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Índices [`TextureDef`] de los vértices de una malla concreta, si el blob los incluye.
    #[must_use]
    pub fn mesh_vertex_textures(&self, m: MeshRef) -> Option<&'a [u16]> {
        let cab = self.meshes()?.get(m.0 as usize)?;
        let vt = self.vertex_textures()?;
        let vs = cab.vertex_start as usize;
        let ve = vs.checked_add(cab.vertex_count as usize)?;
        vt.get(vs..ve)
    }

    /// Devuelve el panorama RGB565 `128×128` (`SKYBOX_PIXELS`) de uno de los 10 fondos de SM64.
    #[must_use]
    pub fn skybox(&self, id: u8) -> Option<&'a [u16]> {
        let idx = id as usize;
        if idx >= self.header.skyboxes_count as usize {
            return None;
        }
        let bytes_por_sky = SKYBOX_PIXELS * 2;
        let total = (self.header.skyboxes_count as usize).checked_mul(bytes_por_sky)?;
        let todo = self.seccion(self.header.skyboxes_offset, total)?;
        let ini = idx.checked_mul(bytes_por_sky)?;
        let fin = ini.checked_add(bytes_por_sky)?;
        bytemuck::try_cast_slice(todo.get(ini..fin)?).ok()
    }

    /// Tabla zero-copy de los 170 diálogos (`text/us/dialogs.h`).
    #[must_use]
    pub fn dialogs(&self) -> Option<&'a [TextSpan]> {
        if self.header.dialogs_count == 0 {
            return None;
        }
        let len =
            (self.header.dialogs_count as usize).checked_mul(core::mem::size_of::<TextSpan>())?;
        self.seccion(self.header.dialogs_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Obtiene `(texto_ascii, lineas_por_pagina)` de un `dialog_id` (`0..170`).
    #[must_use]
    pub fn dialog_text(&self, dialog_id: u16) -> Option<(&'a [u8], u8)> {
        let span = *self.dialogs()?.get(dialog_id as usize)?;
        let pool = self.seccion(
            self.header.text_pool_offset,
            self.header.text_pool_size as usize,
        )?;
        let ini = span.offset as usize;
        let fin = ini.checked_add(span.len as usize)?;
        Some((pool.get(ini..fin)?, (span.extra as u8).max(1)))
    }

    /// Tabla zero-copy de nombres de cursos (`0..15`) seguidos de los `90` nombres de actos (`15..105`).
    #[must_use]
    pub fn course_names(&self) -> Option<&'a [TextSpan]> {
        if self.header.course_names_count == 0 {
            return None;
        }
        let len = (self.header.course_names_count as usize)
            .checked_mul(core::mem::size_of::<TextSpan>())?;
        self.seccion(self.header.course_names_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Devuelve el título ASCII de un curso principal (`course_idx` en `0..15`).
    #[must_use]
    pub fn course_title(&self, course_idx: usize) -> Option<&'a [u8]> {
        if course_idx >= 15 {
            return None;
        }
        let span = *self.course_names()?.get(course_idx)?;
        let pool = self.seccion(
            self.header.text_pool_offset,
            self.header.text_pool_size as usize,
        )?;
        let ini = span.offset as usize;
        let fin = ini.checked_add(span.len as usize)?;
        pool.get(ini..fin)
    }

    /// Devuelve el título ASCII de una estrella (`course_idx` en `0..15`, `act_idx` en `0..6`).
    #[must_use]
    pub fn act_title(&self, course_idx: usize, act_idx: usize) -> Option<&'a [u8]> {
        if course_idx >= 15 || act_idx >= 6 {
            return None;
        }
        let span = *self.course_names()?.get(15 + course_idx * 6 + act_idx)?;
        let pool = self.seccion(
            self.header.text_pool_offset,
            self.header.text_pool_size as usize,
        )?;
        let ini = span.offset as usize;
        let fin = ini.checked_add(span.len as usize)?;
        pool.get(ini..fin)
    }

    /// Tabla zero-copy de zonas de instrumentos y efectos VADPCM extraídos de `@sound ctl us`.
    #[must_use]
    pub fn audio_instruments(&self) -> Option<&'a [VadpcmInstrument]> {
        if self.header.audio_insts_count == 0 {
            return None;
        }
        let len = (self.header.audio_insts_count as usize)
            .checked_mul(core::mem::size_of::<VadpcmInstrument>())?;
        self.seccion(self.header.audio_insts_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Tabla zero-copy de descriptores de secuencias musicales `.m64` (`0x00..=0x22`).
    #[must_use]
    pub fn audio_sequences(&self) -> Option<&'a [SeqEntry]> {
        if self.header.audio_seqs_count == 0 {
            return None;
        }
        let len =
            (self.header.audio_seqs_count as usize).checked_mul(core::mem::size_of::<SeqEntry>())?;
        self.seccion(self.header.audio_seqs_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Obtiene `(descriptor, bytes_m64)` de una secuencia musical por su `seq_id` (`0x00..=0x22`).
    #[must_use]
    pub fn audio_sequence_bytes(&self, seq_id: u8) -> Option<(SeqEntry, &'a [u8])> {
        let entry = *self.audio_sequences()?.get(seq_id as usize)?;
        if entry.len == 0 {
            return None;
        }
        let pool = self.seccion(
            self.header.audio_seq_data_offset,
            self.header.audio_seq_data_size as usize,
        )?;
        let ini = entry.offset as usize;
        let fin = ini.checked_add(entry.len as usize)?;
        Some((entry, pool.get(ini..fin)?))
    }

    /// Slice zero-copy del banco deduplicado de muestras VADPCM de 9 bytes (`@sound tbl us`).
    #[must_use]
    pub fn audio_tbl(&self) -> Option<&'a [u8]> {
        if self.header.audio_tbl_size == 0 {
            return None;
        }
        self.seccion(
            self.header.audio_tbl_offset,
            self.header.audio_tbl_size as usize,
        )
    }

    /// Devuelve el mosaico RGB565 `80×80` del fondo de portada (`0` = `"SUPER MARIO 64"`, `1` = `"GAME OVER"`).
    #[must_use]
    pub fn title_backdrop_tile(&self, kind: u8) -> Option<&'a [u16]> {
        if kind > 1 || self.header.title_bg_size == 0 {
            return None;
        }
        let tile_bytes = TITLE_BG_TILE_PIXELS * 2;
        let total = tile_bytes * 2;
        if (self.header.title_bg_size as usize) < total {
            return None;
        }
        let raw = self.seccion(self.header.title_bg_offset, total)?;
        let ini = usize::from(kind) * tile_bytes;
        bytemuck::try_cast_slice(raw.get(ini..ini + tile_bytes)?).ok()
    }

    /// Devuelve la imagen RGB565 `240×160` (`ENDING_CAKE_PIXELS`) de la tarta final `"THE END"`.
    #[must_use]
    pub fn ending_cake_rgb565(&self) -> Option<&'a [u16]> {
        let expected = ENDING_CAKE_PIXELS * 2;
        if (self.header.cake_size as usize) < expected {
            return None;
        }
        let raw = self.seccion(self.header.cake_offset, expected)?;
        bytemuck::try_cast_slice(raw).ok()
    }

    /// Tabla zero-copy de las 7 demos oficiales de N64 (`assets/demos/*.bin`).
    #[must_use]
    pub fn demos(&self) -> Option<&'a [DemoDescriptor]> {
        if self.header.demos_count == 0 {
            return None;
        }
        let len = (self.header.demos_count as usize)
            .checked_mul(core::mem::size_of::<DemoDescriptor>())?;
        self.seccion(self.header.demos_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Obtiene `(level_id, &[DemoInputRecord])` para la demo `demo_idx`.
    #[must_use]
    pub fn demo_sequence(&self, demo_idx: usize) -> Option<(u8, &'a [DemoInputRecord])> {
        let desc = *self.demos()?.get(demo_idx)?;
        let len = (self.header.demo_records_count as usize)
            .checked_mul(core::mem::size_of::<DemoInputRecord>())?;
        let all: &'a [DemoInputRecord] = self
            .seccion(self.header.demo_records_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())?;
        let ini = desc.start_record as usize;
        let fin = ini.checked_add(desc.record_count as usize)?;
        Some((desc.level_id, all.get(ini..fin)?))
    }

    /// Vértices base zero-copy de la cabeza 3D elástica de Mario (Goddard).
    #[must_use]
    pub fn goddard_vertices(&self) -> Option<&'a [GoddardBaseVertex]> {
        if self.header.goddard_verts_count == 0 {
            return None;
        }
        let len = (self.header.goddard_verts_count as usize)
            .checked_mul(core::mem::size_of::<GoddardBaseVertex>())?;
        self.seccion(self.header.goddard_verts_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Índices de triángulo `u16` zero-copy de la cabeza 3D de Goddard.
    #[must_use]
    pub fn goddard_indices(&self) -> Option<&'a [u16]> {
        if self.header.goddard_indices_count == 0 {
            return None;
        }
        let len = (self.header.goddard_indices_count as usize).checked_mul(2)?;
        self.seccion(self.header.goddard_indices_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Articulaciones elásticas agarrables zero-copy de la cabeza 3D de Goddard.
    #[must_use]
    pub fn goddard_joints(&self) -> Option<&'a [GoddardJointDef]> {
        if self.header.goddard_joints_count == 0 {
            return None;
        }
        let len = (self.header.goddard_joints_count as usize)
            .checked_mul(core::mem::size_of::<GoddardJointDef>())?;
        self.seccion(self.header.goddard_joints_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Enlaces de peso `SetSkinWeight` zero-copy de Goddard.
    #[must_use]
    pub fn goddard_weights(&self) -> Option<&'a [GoddardSkinWeight]> {
        if self.header.goddard_weights_count == 0 {
            return None;
        }
        let len = (self.header.goddard_weights_count as usize)
            .checked_mul(core::mem::size_of::<GoddardSkinWeight>())?;
        self.seccion(self.header.goddard_weights_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Tabla zero-copy de modelos esqueléticos ordenados por `(level, model)`.
    #[must_use]
    pub fn skeleton_models(&self) -> Option<&'a [SkeletonModel]> {
        if self.header.skel_models_count == 0 {
            return None;
        }
        let len = (self.header.skel_models_count as usize)
            .checked_mul(core::mem::size_of::<SkeletonModel>())?;
        self.seccion(self.header.skel_models_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Busca el esqueleto jerárquico de `(level, model)`, cayendo a [`MODEL_LEVEL_GLOBAL`].
    #[must_use]
    pub fn skeleton_model(&self, level: u8, model: u8) -> Option<&'a SkeletonModel> {
        let skels = self.skeleton_models()?;
        skels
            .binary_search_by_key(&(level, model), |s| (s.level, s.model))
            .or_else(|_| {
                skels.binary_search_by_key(&(MODEL_LEVEL_GLOBAL, model), |s| (s.level, s.model))
            })
            .ok()
            .and_then(|i| skels.get(i))
    }

    /// Tabla completa zero-copy de nodos [`SkeletonNode`].
    #[must_use]
    pub fn all_skeleton_nodes(&self) -> Option<&'a [SkeletonNode]> {
        if self.header.skel_nodes_count == 0 {
            return None;
        }
        let len = (self.header.skel_nodes_count as usize)
            .checked_mul(core::mem::size_of::<SkeletonNode>())?;
        self.seccion(self.header.skel_nodes_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Devuelve el slice de nodos [`SkeletonNode`] en preorden de un [`SkeletonModel`].
    #[must_use]
    pub fn skeleton_nodes(&self, skel: &SkeletonModel) -> Option<&'a [SkeletonNode]> {
        let all = self.all_skeleton_nodes()?;
        let ini = skel.node_start as usize;
        let fin = ini.checked_add(skel.node_count as usize)?;
        all.get(ini..fin)
    }

    /// Tabla completa zero-copy de clips [`AnimClipDef`].
    #[must_use]
    pub fn anim_clips(&self) -> Option<&'a [AnimClipDef]> {
        if self.header.anim_clips_count == 0 {
            return None;
        }
        let len = (self.header.anim_clips_count as usize)
            .checked_mul(core::mem::size_of::<AnimClipDef>())?;
        self.seccion(self.header.anim_clips_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Devuelve el clip de animación de Mario por su `anim_id` (`0x00..=0xD0`).
    #[must_use]
    pub fn mario_anim_clip(&self, anim_id: u16) -> Option<&'a AnimClipDef> {
        let clip = self.anim_clips()?.get(anim_id as usize)?;
        if clip.loop_end <= 0 || clip.bone_count == 0 {
            return None;
        }
        Some(clip)
    }

    /// Devuelve el clip `anim_index` de un actor/jefe a partir de su [`SkeletonModel`].
    #[must_use]
    pub fn actor_anim_clip(
        &self,
        skel: &SkeletonModel,
        anim_index: u16,
    ) -> Option<&'a AnimClipDef> {
        if skel.anim_count == 0 {
            return None;
        }
        let idx = (skel.anim_start as usize) + ((anim_index as usize) % (skel.anim_count as usize));
        let clip = self.anim_clips()?.get(idx)?;
        if clip.loop_end <= 0 || clip.bone_count == 0 {
            return None;
        }
        Some(clip)
    }

    /// Banco zero-copy `u16` de pares `(max_frame, offset)` de todas las animaciones.
    #[must_use]
    pub fn anim_indices(&self) -> Option<&'a [u16]> {
        if self.header.anim_indices_count == 0 {
            return None;
        }
        let len = (self.header.anim_indices_count as usize).checked_mul(2)?;
        self.seccion(self.header.anim_indices_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Banco zero-copy `i16` de valores angulares y traslaciones de todas las animaciones.
    #[must_use]
    pub fn anim_values(&self) -> Option<&'a [i16]> {
        if self.header.anim_values_count == 0 {
            return None;
        }
        let len = (self.header.anim_values_count as usize).checked_mul(2)?;
        self.seccion(self.header.anim_values_offset, len)
            .and_then(|b| bytemuck::try_cast_slice(b).ok())
    }

    /// Un trozo del blob, comprobando que cabe.
    fn seccion(&self, offset: u32, len: usize) -> Option<&'a [u8]> {
        let start = offset as usize;
        let end = start.checked_add(len)?;
        self.bytes.get(start..end)
    }
}

/// Atlas de texturas zero-copy mapeado directamente en la memoria Flash (XIP) o `mmap`.
#[derive(Clone, Copy, Debug)]
pub struct TextureAtlas<'a> {
    data: &'a [u8],
}

impl<'a> TextureAtlas<'a> {
    /// Crea una vista zero-copy sobre los bytes del atlas de texturas.
    #[must_use]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    /// Devuelve los bytes crudos del atlas.
    #[must_use]
    pub const fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Devuelve el slice zero-copy de téxeles RGB565 (`&[u16]`) de un [`TextureDef`] validado.
    #[must_use]
    pub fn texels(&self, def: &TextureDef) -> Option<&'a [u16]> {
        let px = (def.width as usize).checked_mul(def.height as usize)?;
        if px == 0 {
            return None;
        }
        let bytes = px.checked_mul(2)?;
        let ini = def.offset as usize;
        let fin = ini.checked_add(bytes)?;
        bytemuck::try_cast_slice(self.data.get(ini..fin)?).ok()
    }

    /// Muestrea un téxel RGB565 desde un offset de textura de dimensiones `width x height`.
    ///
    /// - Dimensiones nulas devuelven `0x0000`.
    /// - Cualquier región que exceda `self.data` (incluido desbordamiento aritmético en `usize` de
    ///   32 bits) devuelve `0xF800` de forma idéntica en x86-64, aarch64 y Xtensa.
    /// - Coordenadas `u`/`v` negativas o no finitas (`NaN`, `±inf`) caen a `0` y el truncado pasa
    ///   por `u32` para que la saturación no dependa del ancho de `usize`.
    #[must_use]
    pub fn sample_rgb565(&self, offset: usize, width: usize, height: usize, u: f32, v: f32) -> u16 {
        if width == 0 || height == 0 {
            return 0x0000;
        }
        let Some(fin) = width
            .checked_mul(height)
            .and_then(|px| px.checked_mul(2))
            .and_then(|bytes| offset.checked_add(bytes))
        else {
            return 0xF800;
        };
        if self.data.len() < fin {
            return 0xF800;
        }

        let a_texel = |coord: f32, dim: usize| -> usize {
            if coord.is_finite() && coord > 0.0 {
                (coord as u32 as usize) % dim
            } else {
                0
            }
        };

        let ui = a_texel(u, width);
        let vi = a_texel(v, height);
        let Some(idx) = vi
            .checked_mul(width)
            .and_then(|fila| fila.checked_add(ui))
            .and_then(|px| px.checked_mul(2))
            .and_then(|rel| offset.checked_add(rel))
        else {
            return 0xF800;
        };
        let Some(&[b0, b1]) = self.data.get(idx..idx + 2) else {
            return 0xF800;
        };
        u16::from_le_bytes([b0, b1])
    }
}

/// Capa de render, que determina el orden de dibujo.
///
/// Los ocho valores y su orden numérico son los de la referencia
/// (`include/sm64.h:43-50`). No es una elección de diseño: el orden **es** la semántica
/// de render del original, y renumerarlas cambiaría qué geometría tapa a qué otra.
///
/// El renderizador dibuja por capa creciente. Las tres primeras son opacas y pueden
/// resolverse con Z-buffer en cualquier orden; de `Alpha` en adelante el orden importa,
/// que es la razón por la que el `DrawList` conserva la capa en lugar de ordenar por
/// profundidad (ADR-006 rechaza el painter's algorithm precisamente porque SM64 tiene
/// geometría entrelazada).
///
/// `Force` va primero y se dibuja sin test de profundidad: es la que el original usa
/// para lo que debe aparecer siempre.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Layer {
    /// Sin test de profundidad. Se dibuja siempre.
    Force = 0,
    /// Opaca.
    #[default]
    Opaque = 1,
    /// Opaca, decal sobre otra superficie.
    OpaqueDecal = 2,
    /// Opaca, interpenetrante.
    OpaqueInter = 3,
    /// Con test de alpha (recortada, sin mezcla).
    Alpha = 4,
    /// Translúcida, con mezcla.
    Transparent = 5,
    /// Translúcida, decal.
    TransparentDecal = 6,
    /// Translúcida, interpenetrante.
    TransparentInter = 7,
}

impl Layer {
    /// Número de capas.
    pub const COUNT: usize = 8;

    /// Si la capa necesita mezcla alpha.
    ///
    /// A partir de `Alpha` el orden de dibujo dentro de la capa deja de ser indiferente,
    /// y el rasterizador no puede apoyarse solo en el Z-buffer.
    #[must_use]
    pub fn needs_blending(self) -> bool {
        (self as u8) >= (Self::Alpha as u8)
    }
}

/// Una orden de dibujo: una malla con su transformada y su material.
///
/// Datos planos, sin punteros a recursos gráficos. Eso es lo que permite que el
/// mismo `DrawList` alimente al rasterizador software y al backend GL, y lo que lo
/// hace trivialmente enviable por la cola SPSC entre cores (ADR-017).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DrawCmd {
    /// Transformada modelo→mundo, en orden de filas.
    pub transform: [[f32; 4]; 4],
    /// Malla a dibujar.
    pub mesh: MeshRef,
    /// Material con el que dibujarla.
    pub material: MaterialRef,
    /// Habitación a la que pertenece, para el culling por habitación — el nivel de
    /// culling más barato y más efectivo (ARCHITECTURE.md §4.3).
    pub room: u16,
    /// Capa de render. Determina el orden de dibujo.
    pub layer: Layer,
    /// Banderas de dibujo. Ver [`draw_flags`].
    ///
    /// Ocupa el byte que antes era relleno explícito, así que el tamaño de la orden no cambia.
    pub flags: u8,
}

/// Banderas de [`DrawCmd::flags`].
pub mod draw_flags {
    /// La malla mira siempre a la cámara.
    ///
    /// # Por qué es una bandera y no una matriz ya hecha
    ///
    /// `mtxf_billboard` de la referencia necesita **la matriz de cámara**, y la orden de dibujo
    /// lleva una transformada modelo→mundo: quien la construye no tiene la cámara delante y no
    /// debe tenerla —la lista de dibujo se arma en el core y se consume en el renderizador, que
    /// puede estar en el otro núcleo (ADR-017)—.
    ///
    /// Así que se marca la intención y el renderizador, que sí tiene la cámara, hace la matriz.
    pub const BILLBOARD: u8 = 1 << 0;
    /// Desplaza dinámicamente `(u, v)` en función del frame para agua, cascadas y lava (`movtex`).
    pub const UV_SCROLL: u8 = 1 << 1;
    /// Sombra translúcida (`alpha = 115`) sobre `Layer::TransparentDecal`.
    pub const SHADOW_DECAL: u8 = 1 << 2;
    /// Sombreado metálico cromado (`Metal Mario`, `mario_misc.c`).
    pub const CHROME_METAL: u8 = 1 << 3;
    /// Mezcla translúcida al 50 % (`Vanish Cap Mario`, fantasmas `Boo` y fundidos de `Copyright`/Peach).
    pub const TRANSLUCENT_ALPHA: u8 = 1 << 4;
    /// Proyección ortográfica 2D de pantalla (`0..320 × 0..240`, usada por `intro_seg7_dl_copyright`).
    pub const ORTHO_320X240: u8 = 1 << 5;
}

/// Modelo global sintético (`0xFB`) con el disco translúcido circular de sombra proyectada de Mario (`GEO_SHADOW`).
pub const MODEL_MARIO_SHADOW: u8 = 0xFB;

/// Ranuras canónicas `0..36` reservadas al inicio de `tex_defs` cuando `asset-extract` se ejecuta
/// con la ROM US de *Super Mario 64* (`segment2` `main_hud_lut` + `main_hud_camera_lut`,
/// `actors/power_meter/*` y `actors/bubble/bubble.rgba16`).
pub mod hud_tex {
    use crate::TextureDef;

    /// Primer dígito biselado `0` (`0..=9` ocupan `0..=9`, `16×16` RGBA16).
    pub const CHAR_0: u8 = 0;
    /// Signo `×` plateado 3D (`texture_hud_char_multiply`, `16×16` RGBA16).
    pub const CHAR_MULTIPLY: u8 = 10;
    /// Moneda dorada 3D con estrella grabada (`texture_hud_char_coin`, `16×16` RGBA16).
    pub const ICON_COIN: u8 = 11;
    /// Cabeza de Mario de perfil (`texture_hud_char_mario_head`, `16×16` RGBA16).
    pub const ICON_MARIO_HEAD: u8 = 12;
    /// Super Estrella 3D con ojos (`texture_hud_char_star`, `16×16` RGBA16).
    pub const ICON_STAR: u8 = 13;
    /// Apóstrofo `'` para minutos del cronómetro (`texture_hud_char_apostrophe`, `16×16` RGBA16).
    pub const CHAR_APOSTROPHE: u8 = 14;
    /// Comillas `"` para segundos del cronómetro (`texture_hud_char_double_quote`, `16×16` RGBA16).
    pub const CHAR_DOUBLE_QUOTE: u8 = 15;
    /// Cámara de cine metálica con dos bobinas (`texture_hud_char_camera`, `16×16` RGBA16).
    pub const CAM_MOVIE: u8 = 16;
    /// Cabeza del camarógrafo Lakitu con gafas (`texture_hud_char_lakitu`, `16×16` RGBA16).
    pub const CAM_LAKITU: u8 = 17;
    /// Icono `X` de cámara fija (`texture_hud_char_no_camera`, `16×16` RGBA16).
    pub const CAM_NO_CAMERA: u8 = 18;
    /// Flecha amarilla `C-Up` (`texture_hud_char_arrow_up`, `8×8` RGBA16).
    pub const CAM_ARROW_UP: u8 = 19;
    /// Flecha amarilla `C-Down` (`texture_hud_char_arrow_down`, `8×8` RGBA16).
    pub const CAM_ARROW_DOWN: u8 = 20;
    /// Mitad izquierda `32×64` del medallón dorado `POWER` (`power_meter_left_side`).
    pub const POWER_LEFT: u8 = 21;
    /// Mitad derecha `32×64` del medallón dorado `POWER` (`power_meter_right_side`).
    pub const POWER_RIGHT: u8 = 22;
    /// Primera textura `32×32` de cuñas de salud (`1..=8` ocupan `23..=30`).
    pub const POWER_WEDGE_1: u8 = 23;
    /// Burbuja submarina `32×32` con doble brillo especular (`actors/bubble/bubble.rgba16`).
    pub const EFFECT_BUBBLE: u8 = 31;
    /// Letra `T` biselada de `TIME` (`16×16` RGBA16).
    pub const CHAR_T: u8 = 32;
    /// Letra `I` biselada de `TIME` (`16×16` RGBA16).
    pub const CHAR_I: u8 = 33;
    /// Letra `M` biselada de `TIME` (`16×16` RGBA16).
    pub const CHAR_M: u8 = 34;
    /// Letra `E` biselada de `TIME` (`16×16` RGBA16).
    pub const CHAR_E: u8 = 35;
    /// Letra `A` biselada de `main_hud_lut` (`bin/segment2.c:53-160`, `INT-26`).
    pub const CHAR_A: u8 = 36;
    /// Letra `B` biselada de `main_hud_lut`.
    pub const CHAR_B: u8 = 37;
    /// Letra `C` biselada de `main_hud_lut`.
    pub const CHAR_C: u8 = 38;
    /// Letra `D` biselada de `main_hud_lut`.
    pub const CHAR_D: u8 = 39;
    /// Letra `F` biselada de `main_hud_lut`.
    pub const CHAR_F: u8 = 40;
    /// Letra `G` biselada de `main_hud_lut`.
    pub const CHAR_G: u8 = 41;
    /// Letra `H` biselada de `main_hud_lut`.
    pub const CHAR_H: u8 = 42;
    /// Letra `K` biselada de `main_hud_lut`.
    pub const CHAR_K: u8 = 43;
    /// Letra `L` biselada de `main_hud_lut`.
    pub const CHAR_L: u8 = 44;
    /// Letra `N` biselada de `main_hud_lut`.
    pub const CHAR_N: u8 = 45;
    /// Letra `O` biselada de `main_hud_lut`.
    pub const CHAR_O: u8 = 46;
    /// Letra `P` biselada de `main_hud_lut`.
    pub const CHAR_P: u8 = 47;
    /// Letra `R` biselada de `main_hud_lut`.
    pub const CHAR_R: u8 = 48;
    /// Letra `S` biselada de `main_hud_lut`.
    pub const CHAR_S: u8 = 49;
    /// Letra `U` biselada de `main_hud_lut`.
    pub const CHAR_U: u8 = 50;
    /// Letra `W` biselada de `main_hud_lut`.
    pub const CHAR_W: u8 = 51;
    /// Letra `Y` biselada de `main_hud_lut`.
    pub const CHAR_Y: u8 = 52;
    /// Mitad izquierda `32×64` del pergamino de la carta de Peach (`levels/castle_grounds/3.rgba16.png`, `INT-27`).
    pub const PEACH_LETTER_LEFT: u8 = 53;
    /// Mitad derecha `32×64` del pergamino de la carta de Peach (`levels/castle_grounds/4.rgba16.png`, `INT-27`).
    pub const PEACH_LETTER_RIGHT: u8 = 54;
    /// Firma caligráfica `64×32` IA8 de Peach (`levels/castle_grounds/5.ia8.png`, `INT-27`).
    pub const PEACH_LETTER_SIG: u8 = 55;
    /// Número base de sprites HUD legacy (`0..36`).
    pub const BASE_COUNT: usize = 36;
    /// Número total de sprites HUD/carta precargados al inicio de `tex_defs`.
    pub const COUNT: usize = 56;

    /// Rutas exactas de `assets.json` en el orden canónico `0..COUNT`.
    pub const PATHS: [&str; COUNT] = [
        "textures/segment2/segment2.00000.rgba16.png",
        "textures/segment2/segment2.00200.rgba16.png",
        "textures/segment2/segment2.00400.rgba16.png",
        "textures/segment2/segment2.00600.rgba16.png",
        "textures/segment2/segment2.00800.rgba16.png",
        "textures/segment2/segment2.00A00.rgba16.png",
        "textures/segment2/segment2.00C00.rgba16.png",
        "textures/segment2/segment2.00E00.rgba16.png",
        "textures/segment2/segment2.01000.rgba16.png",
        "textures/segment2/segment2.01200.rgba16.png",
        "textures/segment2/segment2.05600.rgba16.png",
        "textures/segment2/segment2.05800.rgba16.png",
        "textures/segment2/segment2.05A00.rgba16.png",
        "textures/segment2/segment2.05C00.rgba16.png",
        "textures/segment2/segment2.04800.rgba16.png",
        "textures/segment2/segment2.04A00.rgba16.png",
        "textures/segment2/segment2.07B50.rgba16.png",
        "textures/segment2/segment2.07D50.rgba16.png",
        "textures/segment2/segment2.07F50.rgba16.png",
        "textures/segment2/segment2.08150.rgba16.png",
        "textures/segment2/segment2.081D0.rgba16.png",
        "actors/power_meter/power_meter_left_side.rgba16.png",
        "actors/power_meter/power_meter_right_side.rgba16.png",
        "actors/power_meter/power_meter_one_segment.rgba16.png",
        "actors/power_meter/power_meter_two_segments.rgba16.png",
        "actors/power_meter/power_meter_three_segments.rgba16.png",
        "actors/power_meter/power_meter_four_segments.rgba16.png",
        "actors/power_meter/power_meter_five_segments.rgba16.png",
        "actors/power_meter/power_meter_six_segments.rgba16.png",
        "actors/power_meter/power_meter_seven_segments.rgba16.png",
        "actors/power_meter/power_meter_full.rgba16.png",
        "actors/bubble/bubble.rgba16.png",
        "textures/segment2/segment2.03A00.rgba16.png",
        "textures/segment2/segment2.02400.rgba16.png",
        "textures/segment2/segment2.02C00.rgba16.png",
        "textures/segment2/segment2.01C00.rgba16.png",
        "textures/segment2/segment2.01400.rgba16.png",
        "textures/segment2/segment2.01600.rgba16.png",
        "textures/segment2/segment2.01800.rgba16.png",
        "textures/segment2/segment2.01A00.rgba16.png",
        "textures/segment2/segment2.01E00.rgba16.png",
        "textures/segment2/segment2.02000.rgba16.png",
        "textures/segment2/segment2.02200.rgba16.png",
        "textures/segment2/segment2.02800.rgba16.png",
        "textures/segment2/segment2.02A00.rgba16.png",
        "textures/segment2/segment2.02E00.rgba16.png",
        "textures/segment2/segment2.03000.rgba16.png",
        "textures/segment2/segment2.03200.rgba16.png",
        "textures/segment2/segment2.03600.rgba16.png",
        "textures/segment2/segment2.03800.rgba16.png",
        "textures/segment2/segment2.03C00.rgba16.png",
        "textures/segment2/segment2.04000.rgba16.png",
        "textures/segment2/segment2.04400.rgba16.png",
        "levels/castle_grounds/3.rgba16.png",
        "levels/castle_grounds/4.rgba16.png",
        "levels/castle_grounds/5.ia8.png",
    ];

    /// Verifica en `O(1)` si `tex_defs` comienza con el banco canónico de sprites HUD de la ROM.
    #[must_use]
    pub const fn has_rom_hud(tex_defs: &[TextureDef]) -> bool {
        tex_defs.len() >= BASE_COUNT
            && tex_defs[0].width == 16
            && tex_defs[0].height == 16
            && tex_defs[CAM_ARROW_UP as usize].width == 8
            && tex_defs[CAM_ARROW_UP as usize].height == 8
            && tex_defs[POWER_LEFT as usize].width == 32
            && tex_defs[POWER_LEFT as usize].height == 64
            && tex_defs[POWER_RIGHT as usize].width == 32
            && tex_defs[POWER_RIGHT as usize].height == 64
            && tex_defs[EFFECT_BUBBLE as usize].width == 32
            && tex_defs[EFFECT_BUBBLE as usize].height == 32
    }

    /// Verifica en `O(1)` si `tex_defs` incluye el alfabeto completo `main_hud_lut` y la carta de Peach.
    #[must_use]
    pub const fn has_extended_hud(tex_defs: &[TextureDef]) -> bool {
        has_rom_hud(tex_defs)
            && tex_defs.len() >= COUNT
            && tex_defs[CHAR_A as usize].width == 16
            && tex_defs[PEACH_LETTER_LEFT as usize].width == 32
            && tex_defs[PEACH_LETTER_LEFT as usize].height == 64
            && tex_defs[PEACH_LETTER_SIG as usize].width == 64
            && tex_defs[PEACH_LETTER_SIG as usize].height == 32
    }
}

/// Elemento 2D para overlay de HUD/diálogos (ADR-012).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawElement2D {
    /// Icono / Sprite.
    Sprite {
        /// Posición X en pantalla.
        x: i16,
        /// Posición Y en pantalla.
        y: i16,
        /// ID del sprite (`0`=Moneda, `1`=Estrella, `2`=Mario, `3`=Cámara cine, `4`=Lakitu, `5`=Sin cámara, `6`=`C-Up`, `7`=`C-Down`).
        sprite_id: u8,
    },
    /// Sprite escalado libremente del banco [`hud_tex`] (burbujas 3D con perspectiva y `bhvOrangeNumber` `1..9`).
    HudIcon {
        /// Esquina superior izquierda X en `240×160`.
        x: i16,
        /// Esquina superior izquierda Y en `240×160`.
        y: i16,
        /// Ranura canónica en [`hud_tex`] (`0..36`).
        tex_slot: u8,
        /// Dimensión lateral en píxeles (`4..=48`).
        size_px: u8,
    },
    /// Glifo / Carácter numérico o de diálogo (`scale == 0` selecciona fuente compacta `6×8`).
    Text {
        /// Posición X en pantalla.
        x: i16,
        /// Posición Y en pantalla.
        y: i16,
        /// Código de carácter ASCII.
        char_code: u8,
        /// Escala de renderizado (`0` = `6×8` compacto para diálogos, `>= 1` = `8×8 * scale`).
        scale: u8,
    },
    /// Medidor de salud.
    HealthPie {
        /// Posición X en pantalla.
        x: i16,
        /// Posición Y en pantalla.
        y: i16,
        /// Cuñas de energía (0..=8).
        health_wedges: u8,
    },
    /// Panel rectangular semitransparente con bisel de 1 px para cajas de diálogo y selectores N64.
    Panel {
        /// Esquina superior izquierda X en `240×160`.
        x: i16,
        /// Esquina superior izquierda Y en `240×160`.
        y: i16,
        /// Ancho en píxeles (`1..=240`).
        w: u8,
        /// Alto en píxeles (`1..=160`; bit `0x80` selecciona estilo claro tipo pergamino Act Select).
        h: u8,
    },
    /// Pergamino de la carta de Peach (`castle_grounds_seg7_dl_0700EA58`) y firma rosa
    /// (`castle_grounds_seg7_us_dl_0700F2E8`) con fundido alfa `0..=255` (`INT-27`).
    PeachLetter {
        /// Nivel de opacidad `0..=255` (`gCutsceneMsgFade` escalado).
        fade: u8,
    },
}

/// Lista fija de elementos 2D por frame (sin allocs).
#[derive(Clone, Copy, Debug)]
pub struct Hud2DList {
    /// Búfer estático de elementos 2D.
    pub elements: [DrawElement2D; Self::CAPACITY],
    /// Cantidad de elementos activos.
    pub len: usize,
}

impl Hud2DList {
    /// Capacidad máxima de elementos 2D por frame (HUD superior + cajas de diálogo / menús).
    pub const CAPACITY: usize = 160;

    /// Crea una lista 2D vacía.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            elements: [DrawElement2D::Sprite {
                x: 0,
                y: 0,
                sprite_id: 0,
            }; Self::CAPACITY],
            len: 0,
        }
    }

    /// Añade un elemento 2D respetando la capacidad estática completa.
    pub fn push(&mut self, elem: DrawElement2D) {
        if self.len < Self::CAPACITY {
            self.elements[self.len] = elem;
            self.len += 1;
        }
    }

    /// Limpia la lista 2D.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Si no hay elementos 2D acumulados en el frame.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Devuelve los elementos activos, acotados a la capacidad estática.
    #[must_use]
    pub fn as_slice(&self) -> &[DrawElement2D] {
        let n = if self.len <= self.elements.len() {
            self.len
        } else {
            self.elements.len()
        };
        &self.elements[..n]
    }
}

impl Default for Hud2DList {
    fn default() -> Self {
        Self::new()
    }
}

/// Modo de fondo 2D/panorámico del frame antes de rasterizar la geometría 3D.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackdropMode {
    /// Cielo normal del nivel (skybox panorámico `128×128` o degradado vertical).
    #[default]
    Sky,
    /// Color sólido uniforme RGB565 (p. ej. negro `0x0000` en el splash del logo 3D o blanco `0xFFFF`).
    SolidColor(u16),
    /// Rejilla `4×3` de 12 mosaicos `80×80` (`0` = `"SUPER MARIO 64"`, `1` = `"GAME OVER"`, `intro_geo.c`).
    TitleTiles([u8; 12]),
    /// Imagen completa `240×160` RGB565 de la tarta final `"THE END"` (`levels/ending/cake.png`).
    EndingCake,
}

/// Transición de pantalla por tile con cero coste de framebuffer (`src/game/screen_transition.c`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenTransition {
    /// Sin transición activa (cero sobrecoste por píxel).
    #[default]
    None,
    /// Fundido uniforme hacia `rgb565` con opacidad `alpha` (`0..=255`).
    FadeColor {
        /// Color de fundido RGB565 (`0x0000` negro, `0xFFFF` blanco).
        rgb565: u16,
        /// Opacidad del velo (`0` = transparente, `255` = opaco completo).
        alpha: u8,
    },
    /// Recorte circular centrado en `(cx, cy)` con radio `radius_px` en `240×160`.
    CircleIris {
        /// Color exterior RGB565.
        rgb565: u16,
        /// Radio abierto en píxeles (`0..=180`).
        radius_px: u8,
        /// Centro X (`0..240`).
        cx: u8,
        /// Centro Y (`0..160`).
        cy: u8,
    },
    /// Recorte de estrella giratoria de 5 puntas (`WARP_TRANSITION_FADE_FROM_STAR` / `INTO_STAR`).
    StarIris {
        /// Color exterior RGB565.
        rgb565: u16,
        /// Radio exterior de las 5 puntas (`0..=220`).
        radius_px: u8,
        /// Ángulo de giro N64 (`s16`).
        angle_s16: i16,
        /// Centro X (`0..240`).
        cx: u8,
        /// Centro Y (`0..160`).
        cy: u8,
    },
    /// Silueta de la cara/gorra de Mario (`WARP_TRANSITION_FADE_FROM_MARIO` / `INTO_MARIO`).
    MarioIris {
        /// Color exterior RGB565.
        rgb565: u16,
        /// Radio base de la silueta (`0..=220`).
        radius_px: u8,
        /// Centro X (`0..240`).
        cx: u8,
        /// Centro Y (`0..160`).
        cy: u8,
    },
    /// Silueta dentada de Bowser (`WARP_TRANSITION_FADE_FROM_BOWSER` / `INTO_BOWSER`).
    BowserIris {
        /// Color exterior RGB565.
        rgb565: u16,
        /// Radio exterior (`0..=220`).
        radius_px: u8,
        /// Ángulo de rotación (`s16`).
        angle_s16: i16,
        /// Centro X (`0..240`).
        cx: u8,
        /// Centro Y (`0..160`).
        cy: u8,
    },
}

/// Órdenes de dibujo de un frame.
///
/// Capacidad fija: cero asignación dinámica durante el frame (ADR-012). Al llenarse
/// **descarta de forma determinista y documentada** — no crece y no entra en pánico
/// en release (CODING_GUIDELINES §4).
#[derive(Clone)]
pub struct DrawList {
    cmds: [DrawCmd; Self::CAPACITY],
    len: usize,
    dropped: u32,
    /// Elementos 2D de HUD para el frame (ADR-012).
    pub hud_2d: Hud2DList,
    /// Fondo especial 2D del frame (`Sky` por defecto).
    pub backdrop: BackdropMode,
    /// Transición esténcil/iris o fundido de color del frame (`None` por defecto).
    pub transition: ScreenTransition,
}

impl DrawList {
    /// Máximo de órdenes por frame.
    pub const CAPACITY: usize = 512;

    /// Lista vacía.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cmds: [DrawCmd {
                transform: [[0.0f32; 4]; 4],
                mesh: MeshRef(0),
                material: MaterialRef(0),
                room: 0,
                layer: Layer::Opaque,
                flags: 0,
            }; Self::CAPACITY],
            len: 0,
            dropped: 0,
            hud_2d: Hud2DList::new(),
            backdrop: BackdropMode::Sky,
            transition: ScreenTransition::None,
        }
    }

    /// Vacía la lista sin tocar la memoria. Se llama al inicio de cada frame.
    pub fn clear(&mut self) {
        self.len = 0;
        self.dropped = 0;
        self.hud_2d.clear();
        self.backdrop = BackdropMode::Sky;
        self.transition = ScreenTransition::None;
    }

    /// Añade una orden. Si la lista está llena, la descarta y lo contabiliza.
    ///
    /// Descartar en silencio sería un bug invisible; el contador es lo que hace que
    /// el desbordamiento aparezca en el volcado del profiler
    /// (PERFORMANCE_GUIDE.md §3.3) en lugar de manifestarse como geometría que
    /// parpadea sin explicación.
    pub fn push(&mut self, cmd: DrawCmd) {
        if self.len < Self::CAPACITY {
            self.cmds[self.len] = cmd;
            self.len += 1;
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Las órdenes acumuladas.
    #[must_use]
    pub fn cmds(&self) -> &[DrawCmd] {
        &self.cmds[..self.len]
    }

    /// Acceso mutable a las órdenes acumuladas (para ondulación elástica de cuadros 3D).
    pub fn cmds_mut(&mut self) -> &mut [DrawCmd] {
        &mut self.cmds[..self.len]
    }

    /// Órdenes descartadas por desbordamiento en este frame.
    #[must_use]
    pub fn dropped(&self) -> u32 {
        self.dropped
    }
}

impl Default for DrawList {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_texture_atlas_sample_rgb565() {
        let tex_bytes = [
            0x00, 0xF8, // Rojo
            0xE0, 0x07, // Verde
            0x1F, 0x00, // Azul
            0xFF, 0xFF, // Blanco
        ];
        let atlas = TextureAtlas::new(&tex_bytes);

        assert_eq!(atlas.sample_rgb565(0, 2, 2, 0.0, 0.0), 0xF800);
        assert_eq!(atlas.sample_rgb565(0, 2, 2, 1.0, 0.0), 0x07E0);
        assert_eq!(atlas.sample_rgb565(0, 2, 2, 0.0, 1.0), 0x001F);
        assert_eq!(atlas.sample_rgb565(0, 2, 2, 1.0, 1.0), 0xFFFF);
    }

    /// **Dimensiones o desplazamientos desbordados y UV no finitas no entran en pánico.**
    ///
    /// En el target `usize` es de 32 bits y `release` desactiva `overflow-checks`: multiplicar
    /// `width * height` antes de `checked_mul(2)` envolvía a cero para `65536 × 65536`, saltaba la
    /// guarda de tamaño y terminaba indexando fuera del slice.
    #[test]
    fn sample_rgb565_resiste_desbordamiento_y_uv_no_finitas() {
        let tex_bytes = [0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x00, 0xFF, 0xFF];
        let atlas = TextureAtlas::new(&tex_bytes);

        assert_eq!(atlas.sample_rgb565(0, usize::MAX, 2, 0.0, 0.0), 0xF800);
        assert_eq!(atlas.sample_rgb565(0, 65_536, 65_536, 1.0, 1.0), 0xF800);
        assert_eq!(atlas.sample_rgb565(usize::MAX, 2, 2, 0.0, 0.0), 0xF800);
        assert_eq!(atlas.sample_rgb565(0, 0, 2, 0.0, 0.0), 0x0000);
        assert_eq!(atlas.sample_rgb565(0, 2, 0, 0.0, 0.0), 0x0000);
        assert_eq!(atlas.sample_rgb565(0, 2, 2, f32::NAN, f32::NAN), 0xF800);
        assert_eq!(
            atlas.sample_rgb565(0, 2, 2, f32::INFINITY, f32::NEG_INFINITY),
            0xF800
        );
    }

    /// **Las cajas de agua se extraen y responden.**
    #[test]
    fn las_cajas_de_agua_se_extraen() {
        use crate::collision::{find_water_level, FLOOR_LOWER_LIMIT, WATER_BOXES};

        assert_eq!(WATER_BOXES.len(), 39, "el juego declara treinta y nueve");

        // Jolly Roger Bay tiene agua en su origen.
        let jrb = find_water_level("jrb", 1, 0.0, 0.0);
        assert!(jrb > FLOOR_LOWER_LIMIT, "JRB debería tener agua, dio {jrb}");

        // Y un área sin cajas devuelve el centinela, no cero.
        assert_eq!(find_water_level("bitdw", 1, 0.0, 0.0), FLOOR_LOWER_LIMIT);
        assert_eq!(
            find_water_level("no_existe", 1, 0.0, 0.0),
            FLOOR_LOWER_LIMIT
        );
    }

    /// **Las cajas que no son agua no cuentan.**
    ///
    /// Por encima del tipo 50 son gas y neblina: se atraviesan, no se nada en ellas. Cinco de
    /// las treinta y nueve lo son, y tratarlas como agua pondría a Mario a nadar en el aire.
    #[test]
    fn el_gas_no_es_agua() {
        use crate::collision::{find_water_level, WATER_BOXES, WATER_TYPE_LIMIT};

        let gas = WATER_BOXES
            .iter()
            .find(|(_, _, t, ..)| *t >= WATER_TYPE_LIMIT)
            .expect("debería haber alguna caja que no sea agua");

        // El centro de una de ellas no devuelve su altura.
        let (nivel, area, _, x1, z1, x2, z2, y) = gas;
        let cx = (f32::from(*x1) + f32::from(*x2)) / 2.0;
        let cz = (f32::from(*z1) + f32::from(*z2)) / 2.0;

        assert_ne!(
            find_water_level(nivel, *area, cx, cz),
            f32::from(*y),
            "una caja de gas no debería dar altura de agua"
        );
    }

    /// **Los bordes de una caja quedan fuera.**
    ///
    /// Las cuatro comparaciones de la referencia son estrictas.
    #[test]
    fn los_bordes_de_una_caja_quedan_fuera() {
        use crate::collision::{
            find_water_level, FLOOR_LOWER_LIMIT, WATER_BOXES, WATER_TYPE_LIMIT,
        };

        let caja = WATER_BOXES
            .iter()
            .find(|(_, _, t, ..)| *t < WATER_TYPE_LIMIT)
            .expect("hay cajas de agua");
        let (nivel, area, _, x1, z1, x2, z2, y) = caja;

        // El centro sí.
        let cx = (f32::from(*x1) + f32::from(*x2)) / 2.0;
        let cz = (f32::from(*z1) + f32::from(*z2)) / 2.0;
        assert_eq!(find_water_level(nivel, *area, cx, cz), f32::from(*y));

        // La esquina exacta, no.
        assert_eq!(
            find_water_level(nivel, *area, f32::from(*x1), cz),
            FLOOR_LOWER_LIMIT,
            "el borde es estricto"
        );
    }

    fn cmd() -> DrawCmd {
        DrawCmd {
            transform: [[0.0f32; 4]; 4],
            mesh: MeshRef(1),
            material: MaterialRef(2),
            room: 3,
            layer: Layer::Opaque,
            flags: 0,
        }
    }

    /// El orden numérico de las capas es el de `include/sm64.h:43-50`. Renumerarlas
    /// cambiaría qué geometría tapa a qué otra, así que el test lo fija.
    #[test]
    fn el_orden_de_las_capas_es_el_de_la_referencia() {
        assert_eq!(Layer::Force as u8, 0);
        assert_eq!(Layer::Opaque as u8, 1);
        assert_eq!(Layer::OpaqueDecal as u8, 2);
        assert_eq!(Layer::OpaqueInter as u8, 3);
        assert_eq!(Layer::Alpha as u8, 4);
        assert_eq!(Layer::Transparent as u8, 5);
        assert_eq!(Layer::TransparentDecal as u8, 6);
        assert_eq!(Layer::TransparentInter as u8, 7);
        assert_eq!(Layer::COUNT, 8);
    }

    /// La frontera entre opaco y mezclado cae en `Alpha`: de ahí en adelante el Z-buffer
    /// solo no basta y el orden dentro de la capa importa.
    #[test]
    fn la_mezcla_empieza_en_alpha() {
        assert!(!Layer::Force.needs_blending());
        assert!(!Layer::Opaque.needs_blending());
        assert!(!Layer::OpaqueInter.needs_blending());
        assert!(Layer::Alpha.needs_blending());
        assert!(Layer::TransparentInter.needs_blending());
    }

    /// Las capas se ordenan por su valor numérico, que es el orden de dibujo.
    #[test]
    fn las_capas_se_ordenan_por_orden_de_dibujo() {
        assert!(Layer::Force < Layer::Opaque);
        assert!(Layer::Opaque < Layer::Alpha);
        assert!(Layer::Alpha < Layer::TransparentInter);
    }

    #[test]
    fn push_acumula() {
        let mut l = DrawList::new();
        l.push(cmd());
        assert_eq!(l.cmds().len(), 1);
        assert_eq!(l.dropped(), 0);
    }

    /// El desbordamiento no entra en pánico y se contabiliza. Esto es el
    /// comportamiento que CODING_GUIDELINES §4 exige que sea determinista.
    #[test]
    fn desbordar_descarta_y_cuenta() {
        let mut l = DrawList::new();
        for _ in 0..DrawList::CAPACITY + 7 {
            l.push(cmd());
        }
        assert_eq!(l.cmds().len(), DrawList::CAPACITY);
        assert_eq!(l.dropped(), 7);
    }

    #[test]
    fn clear_resetea_el_contador() {
        let mut l = DrawList::new();
        for _ in 0..DrawList::CAPACITY + 1 {
            l.push(cmd());
        }
        l.clear();
        assert_eq!(l.cmds().len(), 0);
        assert_eq!(l.dropped(), 0);
    }

    #[test]
    fn parse_blob_con_magica_invalida_falla() {
        let dummy_bytes = [0u8; core::mem::size_of::<BlobHeader>() + 16];
        assert!(AssetArchive::parse(&dummy_bytes).is_none());
    }

    #[test]
    fn parse_blob_zero_copy_valido() {
        let header = BlobHeader {
            magic: BLOB_MAGIC,
            version: 1,
            vertices_offset: core::mem::size_of::<BlobHeader>() as u32,
            vertices_count: 2,
            ..BlobHeader::default()
        };

        let mut buffer = [0u8; core::mem::size_of::<BlobHeader>() + 64];
        let header_bytes = bytemuck::bytes_of(&header);
        buffer[..header_bytes.len()].copy_from_slice(header_bytes);

        let archive = AssetArchive::parse(&buffer).unwrap();
        assert_eq!(archive.header().version, 1);
        assert_eq!(archive.vertices().unwrap().len(), 2);
    }
}

/// Metadatos de animación: el reloj, no la pose.
///
/// Una animación de la referencia son dos cosas pegadas. Los **metadatos** —cinco enteros—
/// son lo único que mira la lógica del juego: de ellos dependen las transiciones que
/// esperan a que una animación termine. Los **datos de pose** son las tablas de ángulos por
/// hueso, cientos de kilobytes, y solo hacen falta para dibujar.
///
/// Aquí vive lo primero. Está en este crate y no en `rm64-core` por lo mismo que el
/// `DrawList`: es vocabulario de datos, y el reloj de animación que lo consume vive del otro
/// lado de la frontera.
pub mod anim {
    /// Lo que la lógica del juego necesita saber de una animación.
    ///
    /// Equivalente a los cinco primeros campos de `struct Animation` de la referencia.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    pub struct AnimMetadata {
        /// Banderas: sin bucle, hacia atrás, congelada, traslaciones.
        pub flags: i16,
        /// Divisor de la traslación vertical.
        pub y_trans_divisor: i16,
        /// Frame en el que empieza.
        pub start_frame: i16,
        /// Frame al que vuelve al llegar al final.
        pub loop_start: i16,
        /// Frame **posterior** al último. Una animación de 34 frames tiene `loop_end` 34.
        pub loop_end: i16,
    }

    include!(concat!(env!("OUT_DIR"), "/anim_metadata.rs"));

    /// Metadatos de una animación por su identificador.
    ///
    /// Devuelve `None` si el identificador no existe **o si la referencia no estaba
    /// disponible al compilar**. Los dos casos se notan en cuanto alguien intenta esperar a
    /// que la animación termine, que es preferible a devolver valores inventados: una
    /// animación con `loop_end` falso terminaría en el frame equivocado y el fallo saldría
    /// como una transición a destiempo tres subsistemas más allá.
    #[must_use]
    pub fn anim_metadata(id: u16) -> Option<AnimMetadata> {
        ANIM_METADATA.get(id as usize).copied().flatten()
    }

    /// Traslación cruda `[dx, dy, dz]` del hueso raíz de Mario en `frame` para las animaciones con
    /// `ANIM_FLAG_HOR_TRANS`, `ANIM_FLAG_VERT_TRANS` o `ANIM_FLAG_6` (`mario.c:182-225`).
    #[must_use]
    pub fn anim_root_translation(id: u16, frame: i16) -> Option<(i16, [i16; 3])> {
        let meta = anim_metadata(id)?;
        let (start, len) = (*ANIM_ROOT_TRANS_SLICE.get(id as usize)?)?;
        if len == 0 {
            return None;
        }
        let f = frame.max(0) as u16;
        let idx = usize::from(start) + usize::from(f.min(len - 1));
        let vals = *ANIM_ROOT_TRANS_POOL.get(idx)?;
        Some((meta.flags, vals))
    }
}

/// Comportamientos de objetos compilados desde la referencia (ADR-023).
///
/// Lo que llega al ESP32 es esta tabla de constantes: **no hay intérprete de bytecode**.
///
/// # Esto es el andamiaje, no el comportamiento
///
/// El bytecode de la referencia monta el objeto —lista, banderas, caja, física, escala— y
/// después cede el control a una función C escrita a mano. Esas funciones son 226 ficheros y
/// ~31.000 renglones, y **no salen de aquí**: los campos `init` y `loop_fn` guardan su
/// nombre para que el lado de Rust las reconozca y las implemente una a una.
pub mod behaviors {
    /// Un comportamiento tal y como sale del compilador de build time.
    ///
    /// Los tipos son planos a propósito: esta estructura es el contrato con el generador, y
    /// mantenerlo sin dependencias hace que un cambio en el modelo de `rm64-core` no obligue
    /// a tocar el `build.rs`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct CompiledBehavior {
        /// Índice de la lista de proceso.
        pub list: u8,
        /// Banderas del objeto, ya resueltas a su valor.
        pub flags: u32,
        /// Caja: `(radio, altura, radio_de_pared, desplazamiento_hacia_abajo)`.
        pub hitbox: Option<(f32, f32, f32, f32)>,
        /// Física: `(gravedad, rebote, resistencia, rozamiento, flotabilidad)`.
        pub physics: Option<(f32, f32, f32, f32, f32)>,
        /// Tipo de interacción con Mario.
        pub interact_type: u32,
        /// Escala uniforme.
        pub scale: f32,
        /// Radio `oCollisionDistance` dentro del cual el objeto carga su colisión (`1000.0` por defecto).
        pub collision_distance: f32,
        /// Si se dibuja de cara a la cámara.
        pub billboard: bool,
        /// Si se pega al suelo al aparecer.
        pub drop_to_floor: bool,
        /// Nombres de las funciones nativas de inicialización, en orden.
        ///
        /// Son varias en 22 scripts. Guardarlas todas importa: son pasos distintos y el
        /// orden entre ellos es el del original.
        pub init: &'static [&'static str],
        /// Nombres de las funciones nativas de bucle, en orden.
        ///
        /// **98 scripts tienen más de una.** Quedarse con la primera daría objetos que casi
        /// funcionan, que es peor de diagnosticar que uno que declaradamente no lo hace.
        pub loop_fn: &'static [&'static str],
        /// Índice en [`OBJECT_COLLISION`] de la malla que hace sólido a este objeto.
        ///
        /// Es lo que declara `LOAD_COLLISION_DATA` en el script. 109 comportamientos lo traen,
        /// sobre 99 mallas distintas — varios comparten, que es por lo que aquí hay un índice y
        /// no una copia.
        ///
        /// `None` no significa «atraviesa todo»: significa que su solidez no viene de una malla
        /// declarada en el script. 19 comportamientos la resuelven en ejecución desde tablas de
        /// C indexadas por su parámetro, y esos siguen sin cubrir.
        pub collision: Option<usize>,
        /// Sobreescritura `SET_INT(oBhvParams2ndByte, N)` en la cabecera del script (p. ej. `bhvMeshElevator = 4`).
        pub init_bparam2: Option<u8>,
        /// Desplazamiento inicial `ADD_FLOAT(oPosX/oPosY/oPosZ, ...)` antes del bucle.
        pub init_pos_offset: [f32; 3],
        /// Giro inicial `ADD_INT(oMoveAngleYaw/oFaceAngleYaw, ...)` antes del bucle.
        pub init_yaw_offset: i16,
        /// Velocidad angular `[pitch, yaw, roll]` declarada con `ADD_INT` dentro de `BEGIN_LOOP`.
        pub loop_angle_vel: [i16; 3],
        /// Estados de `ANIMATE_TEXTURE(oAnimState, N)` (`>= 2`) o `ADD_INT(oAnimState, 1)` (`1`) en el bucle.
        pub anim_tex_states: u8,
        /// Por qué no se compiló, si es el caso.
        pub skip: Option<&'static str>,
    }

    /// La geometría que hace sólido a un objeto.
    ///
    /// # Los triángulos son índices, y por eso esto es pequeño
    ///
    /// Igual que la colisión de nivel: un vértice compartido por seis triángulos se guarda una
    /// vez. La malla entera del juego son 1 474 vértices para 2 227 triángulos.
    ///
    /// Las coordenadas están **en espacio de modelo**. Hacerlas mundiales es lo que hace el
    /// motor cada frame con la matriz del objeto, y es justo lo que distingue una superficie
    /// dinámica de una estática.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ObjectCollisionMesh {
        /// Los vértices, en espacio de modelo.
        pub verts: &'static [[i16; 3]],
        /// `(v1, v2, v3, tipo de superficie)`, con el tipo **crudo** de la referencia.
        pub tris: &'static [(u16, u16, u16, u8)],
    }

    include!(concat!(env!("OUT_DIR"), "/behaviors.rs"));

    /// Busca un comportamiento por su nombre de script.
    #[must_use]
    pub fn behavior(name: &str) -> Option<&'static CompiledBehavior> {
        BEHAVIORS
            .binary_search_by_key(&name, |(n, _)| n)
            .ok()
            .map(|i| &BEHAVIORS[i].1)
    }

    /// Busca una malla de colisión de objeto por su símbolo C (`const Collision <name>[]`).
    #[must_use]
    pub fn collision_mesh(name: &str) -> Option<&'static ObjectCollisionMesh> {
        OBJECT_COLLISION
            .binary_search_by_key(&name, |(n, _)| n)
            .ok()
            .map(|i| &OBJECT_COLLISION[i].1)
    }
}

/// Geometría de colisión de los niveles, extraída de la referencia.
///
/// # Compacta en flash, expandida de una en una
///
/// Son **cuarenta mil triángulos repartidos en cuarenta y cinco áreas**. En el formato
/// compacto de aquí —vértices `i16` y triángulos por índice— ocupan medio megabyte, que vive
/// en flash sin molestar. Expandidos a superficies con su plano precalculado ocuparían más
/// de dos megabytes, que no caben en la SRAM del ESP32.
///
/// Por eso el blob se lee **un área cada vez**. Es la misma distinción que hace la
/// clasificación de avisos: cambiar de área cuesta una lectura, moverse dentro no cuesta
/// nada.
///
/// # Los objetos no están aquí
///
/// Un nivel trae también la colisión de sus objetos móviles —ataúdes, ascensores, la
/// plataforma giratoria de la mansión—, en ficheros aparte. Esos pertenecen a su objeto y no
/// al área, y entran por el camino de los comportamientos.
pub mod collision {
    include!(concat!(env!("OUT_DIR"), "/collision.rs"));

    /// El blob con toda la geometría.
    static BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/collision.bin"));

    /// Cuántos bytes ocupa un triángulo en el blob.
    ///
    /// Ocho y no siete: el byte de relleno hace que el desplazamiento sea un corrimiento en
    /// vez de una multiplicación, que en el ESP32 se nota al recorrer miles de ellos.
    pub const TRI_STRIDE: usize = 8;
    /// Cuántos bytes ocupa un vértice.
    pub const VERT_STRIDE: usize = 6;

    /// Los tres vértices de un triángulo con su tipo de superficie.
    ///
    /// Se le da nombre porque una tupla de cuatro elementos en una firma pública no dice cuál
    /// es cuál.
    pub type TriVertices = ([i16; 3], [i16; 3], [i16; 3], u8);

    /// Un triángulo tal y como está guardado: tres índices y un tipo.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct PackedTri {
        /// Índices de sus tres vértices.
        pub idx: [u16; 3],
        /// Tipo de superficie.
        pub surface_type: u8,
        /// Habitación (`room.inc.c`, `0` si el área no usa portales por habitaciones).
        pub room: u8,
    }

    /// Vista sobre la geometría de un área, sin copiar nada.
    #[derive(Clone, Copy, Debug)]
    pub struct AreaGeometry {
        level: &'static str,
        area: u8,
        verts: &'static [u8],
        tris: &'static [u8],
        vert_count: usize,
        tri_count: usize,
    }

    /// Altura por debajo de la cual se considera que no hay nada.
    ///
    /// Es lo que devuelve la búsqueda de agua cuando el punto no cae en ninguna caja, y el
    /// mismo valor que usa la búsqueda de suelo fuera de los límites.
    pub const FLOOR_LOWER_LIMIT: f32 = -11_000.0;

    /// A partir de este tipo, una caja de entorno **no es agua**.
    ///
    /// Los tipos por encima son gas y neblina tóxica: se atraviesan y no se nada en ellos.
    /// De las treinta y nueve cajas del juego, cinco están por encima.
    pub const WATER_TYPE_LIMIT: u8 = 50;

    /// La altura de la superficie del agua en un punto.
    ///
    /// Equivalente a `find_water_level`. Devuelve [`FLOOR_LOWER_LIMIT`] si el punto no cae en
    /// ninguna caja de agua.
    ///
    /// # Gana la primera, no la más alta
    ///
    /// La referencia recorre las cajas en orden de declaración y **para en la primera** que
    /// contenga el punto. Donde dos cajas se solapan, la que manda es la que el nivel declaró
    /// antes, aunque la otra esté más arriba. Buscar la más alta sería más razonable y daría
    /// otra respuesta.
    ///
    /// Las cuatro comparaciones son **estrictas**: un punto justo en el borde de una caja
    /// queda fuera.
    #[must_use]
    pub fn find_water_level(level: &str, area: u8, x: f32, z: f32) -> f32 {
        for (l, a, tipo, x1, z1, x2, z2, y) in WATER_BOXES {
            if l != level || a != area || tipo >= WATER_TYPE_LIMIT {
                continue;
            }

            let (lo_x, lo_z) = (f32::from(x1), f32::from(z1));
            let (hi_x, hi_z) = (f32::from(x2), f32::from(z2));

            if lo_x < x && x < hi_x && lo_z < z && z < hi_z {
                return f32::from(y);
            }
        }

        FLOOR_LOWER_LIMIT
    }

    /// Copia las cajas de entorno `(tipo, x1, z1, x2, z2, y)` declaradas para `(level, area)` en
    /// `out` respetando su orden exacto de aparición (`gEnvironmentRegions`), y devuelve cuántas
    /// escribió (`AGU-01`).
    pub fn area_water_boxes(
        level: &str,
        area: u8,
        out: &mut [(u8, i16, i16, i16, i16, i16)],
    ) -> usize {
        let mut n = 0;
        for (l, a, tipo, x1, z1, x2, z2, y) in WATER_BOXES {
            if l == level && a == area {
                if n >= out.len() {
                    break;
                }
                out[n] = (tipo, x1, z1, x2, z2, y);
                n += 1;
            }
        }
        n
    }

    /// La altura superior de una nube de gas tóxico (`tipo >= WATER_TYPE_LIMIT`, p. ej. `HMC` `50`)
    /// en el punto `(x, z)`, o [`FLOOR_LOWER_LIMIT`] si no hay gas.
    #[must_use]
    pub fn find_gas_level(level: &str, area: u8, x: f32, z: f32) -> f32 {
        for (l, a, tipo, x1, z1, x2, z2, y) in WATER_BOXES {
            if l != level || a != area || tipo < WATER_TYPE_LIMIT || !tipo.is_multiple_of(10) {
                continue;
            }
            let (lo_x, lo_z) = (f32::from(x1), f32::from(z1));
            let (hi_x, hi_z) = (f32::from(x2), f32::from(z2));
            if lo_x < x && x < hi_x && lo_z < z && z < hi_z {
                return f32::from(y);
            }
        }
        FLOOR_LOWER_LIMIT
    }

    /// Busca la geometría de un área.
    ///
    /// Devuelve `None` si no existe **o si no había referencia al compilar**. Los dos casos
    /// se notan igual: el área sale sin suelo, que es imposible de confundir con un fallo de
    /// física.
    #[must_use]
    pub fn area_geometry(level: &str, area: u8) -> Option<AreaGeometry> {
        let (canonical_level, canonical_area, offset) = AREA_INDEX
            .iter()
            .find(|(l, a, _)| *l == level && *a == area)?;

        let base = *offset as usize;
        if base + 4 > BLOB.len() {
            return None;
        }

        let vert_count = u16::from_le_bytes([BLOB[base], BLOB[base + 1]]) as usize;
        let tri_count = u16::from_le_bytes([BLOB[base + 2], BLOB[base + 3]]) as usize;

        let vinicio = base + 4;
        let vfin = vinicio + vert_count * VERT_STRIDE;
        let tfin = vfin + tri_count * TRI_STRIDE;
        if tfin > BLOB.len() {
            return None;
        }

        Some(AreaGeometry {
            level: canonical_level,
            area: *canonical_area,
            verts: &BLOB[vinicio..vfin],
            tris: &BLOB[vfin..tfin],
            vert_count,
            tri_count,
        })
    }

    impl AreaGeometry {
        /// Cuántos vértices tiene.
        #[must_use]
        pub const fn vertex_count(&self) -> usize {
            self.vert_count
        }

        /// Cuántos triángulos tiene.
        #[must_use]
        pub const fn tri_count(&self) -> usize {
            self.tri_count
        }

        /// Un vértice por índice.
        #[must_use]
        pub fn vertex(&self, i: usize) -> Option<[i16; 3]> {
            if i >= self.vert_count {
                return None;
            }
            let o = i * VERT_STRIDE;
            Some([
                i16::from_le_bytes([self.verts[o], self.verts[o + 1]]),
                i16::from_le_bytes([self.verts[o + 2], self.verts[o + 3]]),
                i16::from_le_bytes([self.verts[o + 4], self.verts[o + 5]]),
            ])
        }

        /// Un triángulo por índice.
        #[must_use]
        pub fn tri(&self, i: usize) -> Option<PackedTri> {
            if i >= self.tri_count {
                return None;
            }
            let o = i * TRI_STRIDE;
            Some(PackedTri {
                idx: [
                    u16::from_le_bytes([self.tris[o], self.tris[o + 1]]),
                    u16::from_le_bytes([self.tris[o + 2], self.tris[o + 3]]),
                    u16::from_le_bytes([self.tris[o + 4], self.tris[o + 5]]),
                ],
                surface_type: self.tris[o + 6],
                room: self.tris[o + 7],
            })
        }

        /// Los tres vértices de un triángulo, ya resueltos.
        ///
        /// Devuelve `None` si algún índice apunta fuera de la lista. **Un índice malo no se
        /// recorta ni se envuelve**: un triángulo con un vértice inventado sería un suelo
        /// fantasma en medio del nivel, y es mucho más fácil de encontrar si sencillamente no
        /// existe.
        #[must_use]
        pub fn tri_vertices(&self, i: usize) -> Option<TriVertices> {
            let t = self.tri(i)?;
            Some((
                self.vertex(t.idx[0] as usize)?,
                self.vertex(t.idx[1] as usize)?,
                self.vertex(t.idx[2] as usize)?,
                t.surface_type,
            ))
        }

        /// Devuelve el cuarto parámetro `force` de `COL_TRI_SPECIAL` (`0` para triángulos `COL_TRI` normales).
        #[must_use]
        pub fn tri_force(&self, i: usize) -> u16 {
            let Ok(ti) = u16::try_from(i) else {
                return 0;
            };
            SPECIAL_FORCES
                .binary_search_by(|&(l, a, idx, _)| {
                    l.cmp(self.level)
                        .then_with(|| a.cmp(&self.area))
                        .then_with(|| idx.cmp(&ti))
                })
                .ok()
                .map_or(0, |pos| SPECIAL_FORCES[pos].3)
        }
    }
}

/// El grafo de avisos de los niveles: nodos de destino y puntos de aparición.
///
/// # Dos mitades que viven en sitios distintos
///
/// Servir un aviso necesita dos datos y **ninguna área los tiene los dos**:
///
/// - El área de **origen** declara a qué nivel, área y nodo manda. Son cuatro bytes.
/// - El área de **destino** tiene plantado un objeto con ese número en sus parámetros, y de
///   él salen las coordenadas, el rumbo y —por su comportamiento— la postura con la que
///   Mario aparece.
///
/// Morir en Bob-omb Battlefield resuelve contra un nodo declarado allí, pero las coordenadas
/// donde Mario reaparece salen de un objeto del castillo. Por eso son dos índices y se cruzan
/// aquí, no en tiempo de compilación.
///
/// # Gana el último, no el primero
///
/// La referencia guarda los nodos de un área en una lista **encadenada por delante**: cada
/// declaración nueva se pone al principio. Recorrerla de frente encuentra entonces la
/// **última** declarada. Lo mismo con los objetos: enlazarlos recorre la lista asignando sin
/// comprobar, así que el último que reclame un número se queda con él.
///
/// Nueve objetos reclaman un número ya reclamado en su área. Devolver el primero les daría
/// la vuelta a los nueve.
pub mod warps {
    include!(concat!(env!("OUT_DIR"), "/warps.rs"));

    /// Un nodo de destino, ya leído.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct WarpNodeData {
        /// Nivel de destino.
        pub dest_level: u8,
        /// Área de destino.
        pub dest_area: u8,
        /// Nodo de destino dentro de esa área.
        pub dest_node: u8,
        /// Banderas. El bit `0x80` marca punto de control.
        pub flags: u8,
    }

    /// Un punto de aparición, ya leído.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct SpawnPointData {
        /// Posición del objeto.
        pub pos: (i16, i16, i16),
        /// Rumbo del objeto.
        pub yaw: i16,
        /// Tipo de aparición que produce su comportamiento.
        pub spawn_type: u8,
    }

    /// Marca de punto de control en las banderas de un nodo.
    ///
    /// La referencia la guarda **sumada al byte del nivel de destino** y la separa con una
    /// máscara antes de comparar. Aquí va en su propio campo, que da lo mismo salvo que no
    /// se puede olvidar la máscara: un nivel de destino con el bit puesto nunca sería igual
    /// al actual, y todos los avisos de punto de control recargarían el nivel entero.
    pub const WARP_CHECKPOINT: u8 = 0x80;

    /// Busca un nodo de destino declarado por un área.
    ///
    /// Equivalente a `area_get_warp_node`. Devuelve el **último** declarado con ese número.
    #[must_use]
    pub fn warp_node(level: u8, area: u8, id: u8) -> Option<WarpNodeData> {
        buscar_nodo(&WARP_NODES, level, area, id)
    }

    /// Igual que [`warp_node`] pero sobre los avisos de cuadro.
    ///
    /// Son una tabla aparte en la referencia —un array de 45 posiciones indexado por número,
    /// no una lista—, y por eso un cuadro y una puerta pueden llevar el mismo número sin
    /// pisarse.
    #[must_use]
    pub fn painting_warp_node(level: u8, area: u8, id: u8) -> Option<WarpNodeData> {
        buscar_nodo(&PAINTING_WARP_NODES, level, area, id)
    }

    fn buscar_nodo(tabla: &[WarpNodeRow], level: u8, area: u8, id: u8) -> Option<WarpNodeData> {
        tabla
            .iter()
            .rev()
            .find(|(l, a, i, ..)| *l == level && *a == area && *i == id)
            .map(|(_, _, _, dl, da, dn, f)| WarpNodeData {
                dest_level: *dl,
                dest_area: *da,
                dest_node: *dn,
                flags: *f,
            })
    }

    /// Busca el objeto que sirve de punto de aparición para un nodo.
    ///
    /// Devuelve `None` si el área de destino no tiene ninguno. **No se inventa un sitio**: un
    /// aviso sin punto de aparición deja a Mario donde estaba, que se ve enseguida; colocarlo
    /// en el origen del área lo dejaría dentro de la geometría o cayendo al vacío, y eso
    /// parecería un fallo de física.
    #[must_use]
    pub fn spawn_point(level: u8, area: u8, node: u8) -> Option<SpawnPointData> {
        SPAWN_POINTS
            .iter()
            .rev()
            .find(|(l, a, n, ..)| *l == level && *a == area && *n == node)
            .map(|(_, _, _, x, y, z, yaw, t)| SpawnPointData {
                pos: (*x, *y, *z),
                yaw: *yaw,
                spawn_type: *t,
            })
    }

    /// Posición y rumbo iniciales declarados con `MARIO_POS(area, yaw, x, y, z)` en `levels/*/script.c`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct MarioStartData {
        /// Área donde arranca el nivel (`1` en todos los niveles estándar).
        pub area: u8,
        /// Coordenadas `(x, y, z)` en unidades de mundo.
        pub pos: (i16, i16, i16),
        /// Ángulo de guiñada inicial en formato binario `s16`.
        pub yaw: i16,
    }

    /// Busca el `MARIO_POS` oficial de un nivel (`init_level` y las 7 demos grabadas de portada).
    #[must_use]
    pub fn mario_start_pos(level: u8) -> Option<MarioStartData> {
        MARIO_START_POS
            .iter()
            .rev()
            .find(|(l, ..)| *l == level)
            .map(|(_, area, x, y, z, yaw)| MarioStartData {
                area: *area,
                pos: (*x, *y, *z),
                yaw: *yaw,
            })
    }

    /// Salto instantáneo de área sin pantalla de carga (`INSTANT_WARP`, `level_update.c:534`).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct InstantWarpData {
        /// Área de destino dentro del mismo nivel.
        pub dest_area: u8,
        /// Desplazamiento `(dx, dy, dz)` aplicado a Mario y a la cámara.
        pub displacement: (i16, i16, i16),
    }

    /// Busca el `INSTANT_WARP` `index` (`0..=3`, para `SURFACE_INSTANT_WARP_1B..=1E`) de `(level, area)`.
    #[must_use]
    pub fn instant_warp(level: u8, area: u8, index: u8) -> Option<InstantWarpData> {
        INSTANT_WARPS
            .iter()
            .rev()
            .find(|&&(l, a, idx, ..)| l == level && a == area && idx == index)
            .map(|&(_, _, _, dest_area, dx, dy, dz)| InstantWarpData {
                dest_area,
                displacement: (dx, dy, dz),
            })
    }

    /// Devuelve `(settings_preset, seq_id)` declarado con `SET_BACKGROUND_MUSIC` para `(level, area)`.
    #[must_use]
    pub fn area_music(level: u8, area: u8) -> Option<(u8, u8)> {
        AREA_MUSIC
            .iter()
            .rev()
            .find(|&&(l, a, ..)| l == level && a == area)
            .map(|&(_, _, preset, seq)| (preset, seq))
    }

    /// Devuelve el `dialog_id` declarado con `SHOW_DIALOG` al entrar por primera vez a `(level, area)`.
    #[must_use]
    pub fn area_entry_dialog(level: u8, area: u8) -> Option<u8> {
        AREA_DIALOGS
            .iter()
            .rev()
            .find(|&&(l, a, ..)| l == level && a == area)
            .map(|&(_, _, _, dlg)| dlg)
    }
}
