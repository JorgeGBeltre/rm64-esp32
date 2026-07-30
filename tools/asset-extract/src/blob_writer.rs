//! Generador y serializador del binario zero-copy `assets.bin` (ADR-009 / M11).
//!
//! Emite la estructura `BlobHeader`, `MeshHeader`, `Vertex` y `ExtractedSurface`
//! con alineación a 4 bytes directa para Flash XIP / `mmap` en ESP32-S3.

#![allow(dead_code)]

use bytemuck::bytes_of;
use rm64_assets::{BlobHeader, MeshHeader, Vertex, BLOB_MAGIC};
use std::fs::File;
use std::io::{Result, Write};
use std::path::Path;

use crate::col_compiler::ExtractedSurface;

/// Serializador del blob de assets zero-copy.
pub struct BlobWriter;

impl BlobWriter {
    /// Escribe los datos extraídos a un archivo binario `assets.bin`.
    pub fn write_archive(
        path: &Path,
        vertices: &[Vertex],
        meshes: &[MeshHeader],
        surfaces: &[ExtractedSurface],
    ) -> Result<()> {
        let mut file = File::create(path)?;

        let header_size = std::mem::size_of::<BlobHeader>() as u32;
        let vertex_bytes_size = (vertices.len() * std::mem::size_of::<Vertex>()) as u32;
        let mesh_bytes_size = (meshes.len() * std::mem::size_of::<MeshHeader>()) as u32;
        let surface_bytes_size = (surfaces.len() * std::mem::size_of::<ExtractedSurface>()) as u32;

        let vertices_offset = header_size;
        let meshes_offset = vertices_offset + vertex_bytes_size;
        let collision_offset = meshes_offset + mesh_bytes_size;

        let header = BlobHeader {
            magic: BLOB_MAGIC,
            version: 1,
            vertices_offset,
            vertices_count: vertices.len() as u32,
            meshes_offset,
            meshes_count: meshes.len() as u32,
            collision_offset,
            collision_count: surfaces.len() as u32,
            textures_offset: collision_offset + surface_bytes_size,
            textures_size: 0,
        };

        // 1. Escribir BlobHeader
        file.write_all(bytes_of(&header))?;

        // 2. Escribir Vértices
        for v in vertices {
            file.write_all(bytes_of(v))?;
        }

        // 3. Escribir Mallas
        for m in meshes {
            file.write_all(bytes_of(m))?;
        }

        // 4. Escribir Colisiones
        for s in surfaces {
            file.write_all(bytemuck::bytes_of(s))?;
        }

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
            _pad: [0, 0],
        }];

        let meshes = vec![MeshHeader {
            mesh_id: 1,
            _pad: 0,
            vertex_start: 0,
            vertex_count: 1,
        }];

        let surfaces = vec![ExtractedSurface {
            v0: [0.0, 0.0, 0.0],
            v1: [10.0, 0.0, 0.0],
            v2: [0.0, 0.0, 10.0],
            surface_type: 0,
            _pad: [0, 0, 0],
        }];

        BlobWriter::write_archive(&bin_path, &vertices, &meshes, &surfaces).unwrap();

        let bytes = std::fs::read(&bin_path).unwrap();
        let archive = AssetArchive::parse(&bytes).unwrap();

        assert_eq!(archive.vertices().unwrap().len(), 1);

        let _ = std::fs::remove_file(bin_path);
    }
}
