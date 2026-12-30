//! Generador y serializador del binario zero-copy `assets.bin` (ADR-009 / M11).
//!
//! Emite la estructura `BlobHeader`, `MeshHeader` y `Vertex` con alineación a 4 bytes directa
//! para Flash XIP / `mmap` en ESP32-S3.
//!
//! # La colisión no está aquí
//!
//! La geometría de colisión vive en su propio blob, el que hornea `rm64-assets/build.rs` junto a
//! las cajas de agua y el índice de áreas. Este escritor llegó a tener una sección para ella y
//! nunca escribió nada: el segundo extractor contaba 44.010 triángulos y pasaba una lista vacía.
//! Los campos `collision_*` de la cabecera se quedan a cero y se conservan para no mover el
//! resto del formato, que es posicional.

#![allow(dead_code)]

use bytemuck::bytes_of;
use rm64_assets::{
    AnimClipDef, AreaHeader, BlobHeader, DemoDescriptor, DemoInputRecord, GoddardBaseVertex,
    GoddardJointDef, GoddardSkinWeight, LightDef, MeshHeader, ModelHeader, ModelPart, SeqEntry,
    SkeletonModel, SkeletonNode, Spawn, TextSpan, TextureDef, VadpcmInstrument, Vertex, BLOB_MAGIC,
};
use std::fs::File;
use std::io::{Result, Write};
use std::path::Path;

/// Secciones extendidas v3/v4 del blob zero-copy (diálogos, cursos, audio N64, intro/cake/demos, Goddard y banco de 526 animaciones).
#[derive(Clone, Copy, Default)]
pub struct ExtraSections<'a> {
    pub dialogs: &'a [TextSpan],
    pub course_names: &'a [TextSpan],
    pub text_pool: &'a [u8],
    pub audio_insts: &'a [VadpcmInstrument],
    pub audio_seqs: &'a [SeqEntry],
    pub audio_seq_data: &'a [u8],
    pub audio_tbl: &'a [u8],
    pub title_bg_tiles: &'a [u16],
    pub cake_rgb565: &'a [u16],
    pub demos: &'a [DemoDescriptor],
    pub demo_records: &'a [DemoInputRecord],
    pub goddard_verts: &'a [GoddardBaseVertex],
    pub goddard_indices: &'a [u16],
    pub goddard_joints: &'a [GoddardJointDef],
    pub goddard_weights: &'a [GoddardSkinWeight],
    pub skel_models: &'a [SkeletonModel],
    pub skel_nodes: &'a [SkeletonNode],
    pub anim_clips: &'a [AnimClipDef],
    pub anim_indices: &'a [u16],
    pub anim_values: &'a [i16],
}

/// Serializador del blob de assets zero-copy.
pub struct BlobWriter;

impl BlobWriter {
    /// Escribe los datos extraídos a un archivo binario `assets.bin` (retrocompatible con tests).
    #[allow(clippy::too_many_arguments)]
    pub fn write_archive(
        path: &Path,
        vertices: &[Vertex],
        indices: &[u16],
        meshes: &[MeshHeader],
        models: &[ModelHeader],
        parts: &[ModelPart],
        areas: &[AreaHeader],
        spawns: &[Spawn],
        lights: &[LightDef],
        textures: &[u8],
        tex_defs: &[TextureDef],
        vertex_tex: &[u16],
        skyboxes: &[u16],
    ) -> Result<()> {
        Self::write_archive_v3(
            path,
            vertices,
            indices,
            meshes,
            models,
            parts,
            areas,
            spawns,
            lights,
            textures,
            tex_defs,
            vertex_tex,
            skyboxes,
            ExtraSections::default(),
        )
    }

    /// Escribe el blob zero-copy `assets.bin` completo (`BlobHeader` v3 con texto y audio N64).
    #[allow(clippy::too_many_arguments)]
    pub fn write_archive_v3(
        path: &Path,
        vertices: &[Vertex],
        indices: &[u16],
        meshes: &[MeshHeader],
        models: &[ModelHeader],
        parts: &[ModelPart],
        areas: &[AreaHeader],
        spawns: &[Spawn],
        lights: &[LightDef],
        textures: &[u8],
        tex_defs: &[TextureDef],
        vertex_tex: &[u16],
        skyboxes: &[u16],
        extra: ExtraSections<'_>,
    ) -> Result<()> {
        let mut file = File::create(path)?;

        let header_size = std::mem::size_of::<BlobHeader>() as u32;
        let vertex_bytes_size = std::mem::size_of_val(vertices) as u32;
        let index_bytes_size = std::mem::size_of_val(indices) as u32;
        let mesh_bytes_size = std::mem::size_of_val(meshes) as u32;
        let model_bytes_size = std::mem::size_of_val(models) as u32;
        let part_bytes_size = std::mem::size_of_val(parts) as u32;
        let area_bytes_size = std::mem::size_of_val(areas) as u32;
        let spawn_bytes_size = std::mem::size_of_val(spawns) as u32;
        let light_bytes_size = std::mem::size_of_val(lights) as u32;
        let texture_bytes_size = std::mem::size_of_val(textures) as u32;
        let tex_def_bytes_size = std::mem::size_of_val(tex_defs) as u32;
        let vertex_tex_bytes_size = std::mem::size_of_val(vertex_tex) as u32;

        // ---------------------------------------------------------------------------------
        // CADA SECCIÓN ARRANCA EN UN MÚLTIPLO DE CUATRO, Y NO ES COSMÉTICO
        //
        // El blob se lee sin copiarlo: `try_cast_slice` convierte un trozo de bytes en un slice
        // de `MeshHeader`, y eso **falla en tiempo de ejecución** si el trozo no está alineado
        // a lo que pide el tipo.
        //
        // Los índices son `u16`, así que un número impar de índices deja la siguiente sección
        // en una dirección impar-por-dos y las mallas dejan de poder leerse — en silencio, con
        // un `None` que parece «no hay geometría». Pasó: la primera versión de esto generaba un
        // blob de 1,7 MiB del que no se podía leer ni una malla.
        // ---------------------------------------------------------------------------------
        let alinea = |x: u32| x.div_ceil(4) * 4;

        let vertices_offset = header_size;
        let indices_offset = alinea(vertices_offset + vertex_bytes_size);
        let meshes_offset = alinea(indices_offset + index_bytes_size);
        let collision_offset = alinea(meshes_offset + mesh_bytes_size);
        // La sección de colisión está vacía: `models` empieza donde ella empezaría.
        let models_offset = collision_offset;
        let model_parts_offset = alinea(models_offset + model_bytes_size);
        let areas_offset = alinea(model_parts_offset + part_bytes_size);
        let spawns_offset = alinea(areas_offset + area_bytes_size);
        let lights_offset = alinea(spawns_offset + spawn_bytes_size);
        let textures_offset = alinea(lights_offset + light_bytes_size);
        let tex_defs_offset = alinea(textures_offset + texture_bytes_size);
        let vertex_tex_offset = alinea(tex_defs_offset + tex_def_bytes_size);
        let skyboxes_offset = alinea(vertex_tex_offset + vertex_tex_bytes_size);
        let skybox_count = (skyboxes.len() / rm64_assets::SKYBOX_PIXELS) as u32;
        let skybox_bytes_size = std::mem::size_of_val(skyboxes) as u32;

        let dialogs_bytes_size = std::mem::size_of_val(extra.dialogs) as u32;
        let course_names_bytes_size = std::mem::size_of_val(extra.course_names) as u32;
        let text_pool_bytes_size = extra.text_pool.len() as u32;
        let audio_insts_bytes_size = std::mem::size_of_val(extra.audio_insts) as u32;
        let audio_seqs_bytes_size = std::mem::size_of_val(extra.audio_seqs) as u32;
        let audio_seq_data_bytes_size = extra.audio_seq_data.len() as u32;
        let audio_tbl_bytes_size = extra.audio_tbl.len() as u32;

        let dialogs_offset = alinea(skyboxes_offset + skybox_bytes_size);
        let course_names_offset = alinea(dialogs_offset + dialogs_bytes_size);
        let text_pool_offset = alinea(course_names_offset + course_names_bytes_size);
        let audio_insts_offset = alinea(text_pool_offset + text_pool_bytes_size);
        let audio_seqs_offset = alinea(audio_insts_offset + audio_insts_bytes_size);
        let audio_seq_data_offset = alinea(audio_seqs_offset + audio_seqs_bytes_size);
        let audio_tbl_offset = alinea(audio_seq_data_offset + audio_seq_data_bytes_size);

        let title_bg_bytes_size = std::mem::size_of_val(extra.title_bg_tiles) as u32;
        let cake_bytes_size = std::mem::size_of_val(extra.cake_rgb565) as u32;
        let demos_bytes_size = std::mem::size_of_val(extra.demos) as u32;
        let demo_records_bytes_size = std::mem::size_of_val(extra.demo_records) as u32;
        let goddard_verts_bytes_size = std::mem::size_of_val(extra.goddard_verts) as u32;
        let goddard_indices_bytes_size = std::mem::size_of_val(extra.goddard_indices) as u32;
        let goddard_joints_bytes_size = std::mem::size_of_val(extra.goddard_joints) as u32;
        let goddard_weights_bytes_size = std::mem::size_of_val(extra.goddard_weights) as u32;
        let skel_models_bytes_size = std::mem::size_of_val(extra.skel_models) as u32;
        let skel_nodes_bytes_size = std::mem::size_of_val(extra.skel_nodes) as u32;
        let anim_clips_bytes_size = std::mem::size_of_val(extra.anim_clips) as u32;
        let anim_indices_bytes_size = std::mem::size_of_val(extra.anim_indices) as u32;

        let title_bg_offset = alinea(audio_tbl_offset + audio_tbl_bytes_size);
        let cake_offset = alinea(title_bg_offset + title_bg_bytes_size);
        let demos_offset = alinea(cake_offset + cake_bytes_size);
        let demo_records_offset = alinea(demos_offset + demos_bytes_size);
        let goddard_verts_offset = alinea(demo_records_offset + demo_records_bytes_size);
        let goddard_indices_offset = alinea(goddard_verts_offset + goddard_verts_bytes_size);
        let goddard_joints_offset = alinea(goddard_indices_offset + goddard_indices_bytes_size);
        let goddard_weights_offset = alinea(goddard_joints_offset + goddard_joints_bytes_size);
        let skel_models_offset = alinea(goddard_weights_offset + goddard_weights_bytes_size);
        let skel_nodes_offset = alinea(skel_models_offset + skel_models_bytes_size);
        let anim_clips_offset = alinea(skel_nodes_offset + skel_nodes_bytes_size);
        let anim_indices_offset = alinea(anim_clips_offset + anim_clips_bytes_size);
        let anim_values_offset = alinea(anim_indices_offset + anim_indices_bytes_size);

        let header = BlobHeader {
            magic: BLOB_MAGIC,
            // Versión 4: intro/menús/cake/demos + Goddard 3D elástico + banco esquelético completo.
            version: 4,
            vertices_offset,
            vertices_count: vertices.len() as u32,
            indices_offset,
            indices_count: indices.len() as u32,
            meshes_offset,
            meshes_count: meshes.len() as u32,
            collision_offset,
            collision_count: 0,
            textures_offset,
            textures_size: texture_bytes_size,
            models_offset,
            models_count: models.len() as u32,
            model_parts_offset,
            model_parts_count: parts.len() as u32,
            areas_offset,
            areas_count: areas.len() as u32,
            spawns_offset,
            spawns_count: spawns.len() as u32,
            lights_offset,
            lights_count: lights.len() as u32,
            tex_defs_offset,
            tex_defs_count: tex_defs.len() as u32,
            vertex_tex_offset,
            vertex_tex_count: vertex_tex.len() as u32,
            skyboxes_offset,
            skyboxes_count: skybox_count,
            dialogs_offset,
            dialogs_count: extra.dialogs.len() as u32,
            course_names_offset,
            course_names_count: extra.course_names.len() as u32,
            text_pool_offset,
            text_pool_size: text_pool_bytes_size,
            audio_insts_offset,
            audio_insts_count: extra.audio_insts.len() as u32,
            audio_seqs_offset,
            audio_seqs_count: extra.audio_seqs.len() as u32,
            audio_seq_data_offset,
            audio_seq_data_size: audio_seq_data_bytes_size,
            audio_tbl_offset,
            audio_tbl_size: audio_tbl_bytes_size,
            title_bg_offset,
            title_bg_size: title_bg_bytes_size,
            cake_offset,
            cake_size: cake_bytes_size,
            demos_offset,
            demos_count: extra.demos.len() as u32,
            demo_records_offset,
            demo_records_count: extra.demo_records.len() as u32,
            goddard_verts_offset,
            goddard_verts_count: extra.goddard_verts.len() as u32,
            goddard_indices_offset,
            goddard_indices_count: extra.goddard_indices.len() as u32,
            goddard_joints_offset,
            goddard_joints_count: extra.goddard_joints.len() as u32,
            goddard_weights_offset,
            goddard_weights_count: extra.goddard_weights.len() as u32,
            skel_models_offset,
            skel_models_count: extra.skel_models.len() as u32,
            skel_nodes_offset,
            skel_nodes_count: extra.skel_nodes.len() as u32,
            anim_clips_offset,
            anim_clips_count: extra.anim_clips.len() as u32,
            anim_indices_offset,
            anim_indices_count: extra.anim_indices.len() as u32,
            anim_values_offset,
            anim_values_count: extra.anim_values.len() as u32,
        };

        // Cuántos bytes hay que rellenar para llegar al siguiente offset declarado.
        let mut escrito = 0_u32;
        let hasta = |file: &mut File, destino: u32, escrito: &mut u32| -> Result<()> {
            while *escrito < destino {
                file.write_all(&[0_u8])?;
                *escrito += 1;
            }
            Ok(())
        };

        // 1. Cabecera
        file.write_all(bytes_of(&header))?;
        escrito += header_size;

        // 2. Vértices
        hasta(&mut file, vertices_offset, &mut escrito)?;
        for v in vertices {
            file.write_all(bytes_of(v))?;
            escrito += std::mem::size_of::<Vertex>() as u32;
        }

        // 3. Índices
        hasta(&mut file, indices_offset, &mut escrito)?;
        for i in indices {
            file.write_all(&i.to_le_bytes())?;
            escrito += 2;
        }

        // 4. Mallas
        hasta(&mut file, meshes_offset, &mut escrito)?;
        for m in meshes {
            file.write_all(bytes_of(m))?;
            escrito += std::mem::size_of::<MeshHeader>() as u32;
        }

        // 6. Tabla de modelos, ordenada por (nivel, modelo) para poder buscarla en binario.
        hasta(&mut file, models_offset, &mut escrito)?;
        for m in models {
            file.write_all(bytes_of(m))?;
            escrito += std::mem::size_of::<ModelHeader>() as u32;
        }

        // 7. Y sus piezas, que comparten el array con las de las áreas.
        hasta(&mut file, model_parts_offset, &mut escrito)?;
        for p in parts {
            file.write_all(bytes_of(p))?;
            escrito += std::mem::size_of::<ModelPart>() as u32;
        }

        // 8. El terreno de cada área.
        hasta(&mut file, areas_offset, &mut escrito)?;
        for a in areas {
            file.write_all(bytes_of(a))?;
            escrito += std::mem::size_of::<AreaHeader>() as u32;
        }

        // 9. Y qué objetos aparecen en cada una. Es la última sección: su contador ya no lo lee
        // nadie, pero se mantiene para que añadir una décima no obligue a reactivarlo.
        hasta(&mut file, spawns_offset, &mut escrito)?;
        for s in spawns {
            file.write_all(bytes_of(s))?;
            escrito += std::mem::size_of::<Spawn>() as u32;
        }

        // 10. Las luces.
        hasta(&mut file, lights_offset, &mut escrito)?;
        for l in lights {
            file.write_all(bytes_of(l))?;
            escrito += std::mem::size_of::<LightDef>() as u32;
        }

        // 11. Atlas de texturas RGB565 little-endian (XIP zero-copy).
        if !textures.is_empty() {
            hasta(&mut file, textures_offset, &mut escrito)?;
            file.write_all(textures)?;
            escrito += texture_bytes_size;
        }

        // 12. Descriptores `TextureDef`.
        if !tex_defs.is_empty() {
            hasta(&mut file, tex_defs_offset, &mut escrito)?;
            for td in tex_defs {
                file.write_all(bytes_of(td))?;
                escrito += std::mem::size_of::<TextureDef>() as u32;
            }
        }

        // 13. Vínculo `vertex_tex` (`u16` paralelo a `vertices`).
        if !vertex_tex.is_empty() {
            hasta(&mut file, vertex_tex_offset, &mut escrito)?;
            for vt in vertex_tex {
                file.write_all(&vt.to_le_bytes())?;
                escrito += 2;
            }
        }

        // 14. Skyboxes panorámicos `128×128` RGB565.
        if !skyboxes.is_empty() {
            hasta(&mut file, skyboxes_offset, &mut escrito)?;
            for px in skyboxes {
                file.write_all(&px.to_le_bytes())?;
                escrito += 2;
            }
        }

        // 15. Diálogos US (`TextSpan`).
        if !extra.dialogs.is_empty() {
            hasta(&mut file, dialogs_offset, &mut escrito)?;
            for d in extra.dialogs {
                file.write_all(bytes_of(d))?;
                escrito += std::mem::size_of::<TextSpan>() as u32;
            }
        }

        // 16. Nombres de cursos y estrellas (`TextSpan`).
        if !extra.course_names.is_empty() {
            hasta(&mut file, course_names_offset, &mut escrito)?;
            for c in extra.course_names {
                file.write_all(bytes_of(c))?;
                escrito += std::mem::size_of::<TextSpan>() as u32;
            }
        }

        // 17. Pool de texto ASCII compartido.
        if !extra.text_pool.is_empty() {
            hasta(&mut file, text_pool_offset, &mut escrito)?;
            file.write_all(extra.text_pool)?;
            escrito += text_pool_bytes_size;
        }

        // 18. Tabla de instrumentos y efectos VADPCM (`VadpcmInstrument`).
        if !extra.audio_insts.is_empty() {
            hasta(&mut file, audio_insts_offset, &mut escrito)?;
            for inst in extra.audio_insts {
                file.write_all(bytes_of(inst))?;
                escrito += std::mem::size_of::<VadpcmInstrument>() as u32;
            }
        }

        // 19. Tabla de secuencias musicales `.m64` (`SeqEntry`).
        if !extra.audio_seqs.is_empty() {
            hasta(&mut file, audio_seqs_offset, &mut escrito)?;
            for seq in extra.audio_seqs {
                file.write_all(bytes_of(seq))?;
                escrito += std::mem::size_of::<SeqEntry>() as u32;
            }
        }

        // 20. Bytecodes `.m64` concatenados.
        if !extra.audio_seq_data.is_empty() {
            hasta(&mut file, audio_seq_data_offset, &mut escrito)?;
            file.write_all(extra.audio_seq_data)?;
            escrito += audio_seq_data_bytes_size;
        }

        // 21. Banco deduplicado de tramas VADPCM de 9 bytes (`@sound tbl us`).
        if !extra.audio_tbl.is_empty() {
            hasta(&mut file, audio_tbl_offset, &mut escrito)?;
            file.write_all(extra.audio_tbl)?;
            escrito += audio_tbl_bytes_size;
        }

        // 22. Mosaicos RGB565 `80×80` de portada (`"SUPER MARIO 64"` y `"GAME OVER"`).
        if !extra.title_bg_tiles.is_empty() {
            hasta(&mut file, title_bg_offset, &mut escrito)?;
            for px in extra.title_bg_tiles {
                file.write_all(&px.to_le_bytes())?;
                escrito += 2;
            }
        }

        // 23. Imagen final `cake.png` `240×160` RGB565.
        if !extra.cake_rgb565.is_empty() {
            hasta(&mut file, cake_offset, &mut escrito)?;
            for px in extra.cake_rgb565 {
                file.write_all(&px.to_le_bytes())?;
                escrito += 2;
            }
        }

        // 24. Descriptores de las 7 demos oficiales de N64.
        if !extra.demos.is_empty() {
            hasta(&mut file, demos_offset, &mut escrito)?;
            for d in extra.demos {
                file.write_all(bytes_of(d))?;
                escrito += std::mem::size_of::<DemoDescriptor>() as u32;
            }
        }

        // 25. Registros `DemoInputRecord` concatenados.
        if !extra.demo_records.is_empty() {
            hasta(&mut file, demo_records_offset, &mut escrito)?;
            for r in extra.demo_records {
                file.write_all(bytes_of(r))?;
                escrito += std::mem::size_of::<DemoInputRecord>() as u32;
            }
        }

        // 26. Cabeza 3D elástica de Mario (Goddard): vértices, índices, articulaciones y pesos.
        if !extra.goddard_verts.is_empty() {
            hasta(&mut file, goddard_verts_offset, &mut escrito)?;
            for v in extra.goddard_verts {
                file.write_all(bytes_of(v))?;
                escrito += std::mem::size_of::<GoddardBaseVertex>() as u32;
            }
        }
        if !extra.goddard_indices.is_empty() {
            hasta(&mut file, goddard_indices_offset, &mut escrito)?;
            for idx in extra.goddard_indices {
                file.write_all(&idx.to_le_bytes())?;
                escrito += 2;
            }
        }
        if !extra.goddard_joints.is_empty() {
            hasta(&mut file, goddard_joints_offset, &mut escrito)?;
            for j in extra.goddard_joints {
                file.write_all(bytes_of(j))?;
                escrito += std::mem::size_of::<GoddardJointDef>() as u32;
            }
        }
        if !extra.goddard_weights.is_empty() {
            hasta(&mut file, goddard_weights_offset, &mut escrito)?;
            for w in extra.goddard_weights {
                file.write_all(bytes_of(w))?;
                escrito += std::mem::size_of::<GoddardSkinWeight>() as u32;
            }
        }

        // 27. Banco esquelético en tiempo real (`SkeletonModel`, `SkeletonNode`, `AnimClipDef`, `indices`, `values`).
        if !extra.skel_models.is_empty() {
            hasta(&mut file, skel_models_offset, &mut escrito)?;
            for sm in extra.skel_models {
                file.write_all(bytes_of(sm))?;
                escrito += std::mem::size_of::<SkeletonModel>() as u32;
            }
        }
        if !extra.skel_nodes.is_empty() {
            hasta(&mut file, skel_nodes_offset, &mut escrito)?;
            for sn in extra.skel_nodes {
                file.write_all(bytes_of(sn))?;
                escrito += std::mem::size_of::<SkeletonNode>() as u32;
            }
        }
        if !extra.anim_clips.is_empty() {
            hasta(&mut file, anim_clips_offset, &mut escrito)?;
            for ac in extra.anim_clips {
                file.write_all(bytes_of(ac))?;
                escrito += std::mem::size_of::<AnimClipDef>() as u32;
            }
        }
        if !extra.anim_indices.is_empty() {
            hasta(&mut file, anim_indices_offset, &mut escrito)?;
            for ai in extra.anim_indices {
                file.write_all(&ai.to_le_bytes())?;
                escrito += 2;
            }
        }
        if !extra.anim_values.is_empty() {
            hasta(&mut file, anim_values_offset, &mut escrito)?;
            for av in extra.anim_values {
                file.write_all(&av.to_le_bytes())?;
                escrito += 2;
            }
        }

        // Alinear la longitud total del fichero a 4 bytes para `include_bytes!` en `#[repr(align(4))]`.
        hasta(&mut file, alinea(escrito), &mut escrito)?;

        file.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rm64_assets::AssetArchive;

    #[test]
    fn test_blob_writer_genera_binario_valido() {
        let temp_dir = std::env::temp_dir();
        let bin_path = temp_dir.join("test_assets.bin");

        let vertices = vec![Vertex {
            pos: [0, 0, 0],
            uv: [0, 0],
            color: [255, 255, 255, 255],
            light: Vertex::SIN_LUZ,
        }];

        let meshes = vec![MeshHeader {
            mesh_id: 1,
            flags: 0,
            light: MeshHeader::SIN_LUZ,
            _pad: 0,
            vertex_start: 0,
            vertex_count: 1,
            index_start: 0,
            index_count: 3,
        }];

        BlobWriter::write_archive(
            &bin_path,
            &vertices,
            &[0, 1, 2],
            &meshes,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        let archive = AssetArchive::parse(&bytes).unwrap();

        assert_eq!(archive.vertices().unwrap().len(), 1);

        let _ = std::fs::remove_file(bin_path);
    }

    /// **Una malla escrita se vuelve a leer con sus triángulos, sin copiar nada.**
    ///
    /// Es la prueba que el formato anterior no podía pasar: con solo `vertex_start` y
    /// `vertex_count` era imposible saber qué caras formaban los vértices.
    #[test]
    fn una_malla_se_lee_con_sus_triangulos() {
        let bin_path = std::env::temp_dir().join("rm64_malla_ida_y_vuelta.bin");

        let v = |x: i16| Vertex {
            pos: [x, 0, 0],
            uv: [0, 0],
            color: [1, 2, 3, 255],
            light: Vertex::SIN_LUZ,
        };

        // Dos mallas seguidas, para que la segunda no empiece en cero y se compruebe el rebase.
        let vertices = vec![v(0), v(1), v(2), v(10), v(11), v(12), v(13)];
        let indices: Vec<u16> = vec![0, 1, 2, 0, 1, 2, 0, 2, 3];
        let meshes = vec![
            MeshHeader {
                mesh_id: 0,
                flags: 0,
                light: MeshHeader::SIN_LUZ,
                _pad: 0,
                vertex_start: 0,
                vertex_count: 3,
                index_start: 0,
                index_count: 3,
            },
            MeshHeader {
                mesh_id: 1,
                flags: 0,
                light: MeshHeader::SIN_LUZ,
                _pad: 0,
                vertex_start: 3,
                vertex_count: 4,
                index_start: 3,
                index_count: 6,
            },
        ];

        BlobWriter::write_archive(
            &bin_path,
            &vertices,
            &indices,
            &meshes,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        let archive = AssetArchive::parse(&bytes).expect("el blob valida");

        let (v0, i0) = archive.mesh(rm64_assets::MeshRef(0)).expect("malla 0");
        assert_eq!(v0.len(), 3);
        assert_eq!(i0, &[0, 1, 2]);

        let (v1, i1) = archive.mesh(rm64_assets::MeshRef(1)).expect("malla 1");
        assert_eq!(v1.len(), 4);
        assert_eq!(v1[0].pos, [10, 0, 0], "la segunda malla empieza donde toca");
        assert_eq!(i1, &[0, 1, 2, 0, 2, 3]);

        // Y los índices sirven tal cual: valen dentro de SU malla, no del slice global.
        for &i in i1 {
            assert!((i as usize) < v1.len(), "indice {i} fuera de la malla");
        }

        let _ = std::fs::remove_file(&bin_path);
    }

    /// **Una referencia a una malla que no existe devuelve `None`, no un pánico.**
    #[test]
    fn una_malla_inexistente_no_revienta() {
        let bin_path = std::env::temp_dir().join("rm64_malla_inexistente.bin");
        BlobWriter::write_archive(
            &bin_path,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        let archive = AssetArchive::parse(&bytes).expect("valida");

        assert!(archive.mesh(rm64_assets::MeshRef(7)).is_none());
        let _ = std::fs::remove_file(&bin_path);
    }

    /// **Un modelo escrito se recupera por (nivel, modelo), y el nivel gana al global.**
    ///
    /// Es la prueba del camino entero: `MODEL_*` de un nivel → piezas → malla. Y fija la regla
    /// que hace falta porque los identificadores se reutilizan entre niveles.
    #[test]
    fn un_modelo_se_busca_por_nivel_y_cae_al_global() {
        use rm64_assets::{ModelPart, MODEL_LEVEL_GLOBAL};

        let bin_path = std::env::temp_dir().join("rm64_modelos.bin");

        let parte = |mesh: u16, off: i16| ModelPart {
            mesh,
            scale_q8: 256,
            layer: 1,
            branch: ModelPart::SIN_RAMA,
            offset: [off, 0, 0],
            ..ModelPart::default()
        };
        let parts = vec![parte(10, 0), parte(11, 5), parte(20, 0)];

        // Ordenada por (nivel, modelo), que es lo que exige la búsqueda binaria.
        let models = vec![
            ModelHeader {
                level: 9,
                model: 0x17,
                part_start: 0,
                part_count: 2,
                _pad: 0,
            },
            ModelHeader {
                level: MODEL_LEVEL_GLOBAL,
                model: 0x17,
                part_start: 2,
                part_count: 1,
                _pad: 0,
            },
        ];

        BlobWriter::write_archive(
            &bin_path,
            &[],
            &[],
            &[],
            &models,
            &parts,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        let archive = AssetArchive::parse(&bytes).expect("valida");

        // El nivel 9 tiene el suyo.
        let p = archive.model(9, 0x17).expect("modelo del nivel");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].mesh, 10);
        assert_eq!(p[1].offset, [5, 0, 0]);

        // Otro nivel que no lo define cae al común.
        let g = archive.model(3, 0x17).expect("modelo global");
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].mesh, 20);

        // Y un modelo que no existe en ningún sitio no revienta.
        assert!(archive.model(9, 0x99).is_none());

        let _ = std::fs::remove_file(&bin_path);
    }

    #[test]
    fn blob_v4_persiste_goddard_demos_portada_tarta_y_esqueletos_zero_copy() {
        use rm64_assets::{
            AnimClipDef, DemoDescriptor, DemoInputRecord, GoddardBaseVertex, GoddardJointDef,
            GoddardSkinWeight, SkeletonModel, SkeletonNode, ENDING_CAKE_PIXELS, MODEL_LEVEL_GLOBAL,
            TITLE_BG_TILE_PIXELS,
        };

        let bin_path = std::env::temp_dir().join("rm64_blob_v4_roundtrip.bin");
        let title_tiles = vec![0x1234_u16; TITLE_BG_TILE_PIXELS * 2];
        let cake = vec![0x5678_u16; ENDING_CAKE_PIXELS];
        let demos = [DemoDescriptor {
            level_id: 9,
            _pad: [0; 3],
            start_record: 0,
            record_count: 2,
        }];
        let demo_recs = [
            DemoInputRecord {
                timer: 15,
                stick_x: 40,
                stick_y: 60,
                buttons: 0x80,
            },
            DemoInputRecord {
                timer: 0,
                stick_x: 0,
                stick_y: 0,
                buttons: 0,
            },
        ];
        let gd_verts = [GoddardBaseVertex {
            pos: [0, 1, 662],
            part: 0,
            mat_id: 1,
            normal: [0, 0, 127, 127],
            color: [225, 154, 104, 255],
        }];
        let gd_idx = [0_u16, 0, 0];
        let gd_joints = [GoddardJointDef {
            init_pos: [0, 1, 662],
            part: 0,
            kind: 0,
            weight_start: 0,
            weight_count: 1,
            grab_radius: 175,
            _pad: 0,
        }];
        let gd_weights = [GoddardSkinWeight {
            vtx_idx: 0,
            weight_q8: 256,
        }];
        let skel_models = [SkeletonModel {
            level: MODEL_LEVEL_GLOBAL,
            model: 1,
            flags: 1,
            node_start: 0,
            node_count: 1,
            anim_start: 0,
            anim_count: 1,
        }];
        let skel_nodes = [SkeletonNode::default()];
        let anim_clips = [AnimClipDef {
            flags: 0,
            y_trans_divisor: 189,
            start_frame: 0,
            loop_start: 0,
            loop_end: 10,
            bone_count: 1,
            index_offset: 0,
            values_offset: 0,
        }];
        let anim_idx = [1_u16, 0, 1, 0, 1, 0];
        let anim_vals = [120_i16];

        BlobWriter::write_archive_v3(
            &bin_path,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            ExtraSections {
                title_bg_tiles: &title_tiles,
                cake_rgb565: &cake,
                demos: &demos,
                demo_records: &demo_recs,
                goddard_verts: &gd_verts,
                goddard_indices: &gd_idx,
                goddard_joints: &gd_joints,
                goddard_weights: &gd_weights,
                skel_models: &skel_models,
                skel_nodes: &skel_nodes,
                anim_clips: &anim_clips,
                anim_indices: &anim_idx,
                anim_values: &anim_vals,
                ..ExtraSections::default()
            },
        )
        .unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        assert_eq!(bytes.len() % 4, 0, "alineación de 4 bytes");
        let archive = AssetArchive::parse(&bytes).expect("parsea v4");
        assert_eq!(archive.header().version, 4);
        assert_eq!(archive.title_backdrop_tile(0).unwrap()[0], 0x1234);
        assert_eq!(archive.ending_cake_rgb565().unwrap()[0], 0x5678);
        let (lvl, recs) = archive.demo_sequence(0).unwrap();
        assert_eq!(lvl, 9);
        assert_eq!(recs[0].stick_x, 40);
        assert_eq!(archive.goddard_vertices().unwrap()[0].pos[2], 662);
        assert_eq!(archive.goddard_joints().unwrap()[0].grab_radius, 175);
        assert_eq!(archive.goddard_weights().unwrap()[0].weight_q8, 256);
        let skel = archive.skeleton_model(9, 1).unwrap();
        assert_eq!(archive.skeleton_nodes(skel).unwrap().len(), 1);
        assert_eq!(archive.mario_anim_clip(0).unwrap().loop_end, 10);
        assert_eq!(archive.anim_values().unwrap()[0], 120);

        let _ = std::fs::remove_file(&bin_path);
    }
}
