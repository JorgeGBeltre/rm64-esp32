//! Módulo de colisiones espaciales y detección de superficies.
//!
//! Reimplementación determinista en `no_std` del sistema de colisión triangular de SM64.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use rm64_math::Vec3f;

/// Tipo de superficie (suelo, pared, techo, tipo de terreno).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SurfaceType {
    /// Suelo estándar.
    #[default]
    Default,
    /// Suelo resbaladizo (hielo).
    Slippery,
    /// Suelo muy resbaladizo.
    VerySlippery,
    /// Pared inaccesible.
    Wall,
    /// Lava / daño.
    Lava,
    /// Arena movediza.
    Quicksand,
}

/// Una superficie triangular del mundo de SM64.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    /// Tipo de terreno/superficie.
    pub surface_type: SurfaceType,
    /// Vértices del triángulo (en coordenadas de mundo).
    pub vertex1: Vec3f,
    /// Segundo vértice.
    pub vertex2: Vec3f,
    /// Tercer vértice.
    pub vertex3: Vec3f,
    /// Vector normal unitario.
    pub normal: Vec3f,
    /// Distancia al origen (offset 'd' del plano ax + by + cz + d = 0).
    pub origin_offset: f32,
    /// Y mínima del triángulo.
    pub min_y: f32,
    /// Y máxima del triángulo.
    pub max_y: f32,
}

impl Surface {
    /// Crea una nueva superficie triangular calculando su normal y offset.
    #[must_use]
    pub fn new(v1: Vec3f, v2: Vec3f, v3: Vec3f, surface_type: SurfaceType) -> Self {
        let v12 = v2 - v1;
        let v13 = v3 - v1;
        let normal = v12.cross(v13).normalize();
        let origin_offset = -normal.dot(v1);

        let min_y = v1.y.min(v2.y).min(v3.y);
        let max_y = v1.y.max(v2.y).max(v3.y);

        Self {
            surface_type,
            vertex1: v1,
            vertex2: v2,
            vertex3: v3,
            normal,
            origin_offset,
            min_y,
            max_y,
        }
    }

    /// Calcula la altura Y del triángulo en una coordenada de mundo (x, z).
    /// Devuelve `None` si la proyección (x, z) cae fuera del triángulo o la normal es casi horizontal.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        if self.normal.y.abs() < 0.0001 {
            return None;
        }

        // Verificación del área baricéntrica / producto cruzado en 2D (XZ)
        let v1 = self.vertex1;
        let v2 = self.vertex2;
        let v3 = self.vertex3;

        let d1 = (x - v2.x) * (v1.z - v2.z) - (v1.x - v2.x) * (z - v2.z);
        let d2 = (x - v3.x) * (v2.z - v3.z) - (v2.x - v3.x) * (z - v3.z);
        let d3 = (x - v1.x) * (v3.z - v1.z) - (v3.x - v1.x) * (z - v1.z);

        let has_neg = (d1 < 0.0) || (d2 < 0.0) || (d3 < 0.0);
        let has_pos = (d1 > 0.0) || (d2 > 0.0) || (d3 > 0.0);

        if has_neg && has_pos {
            return None;
        }

        // y = (-d - ax - cz) / b
        let y = (-self.origin_offset - self.normal.x * x - self.normal.z * z) / self.normal.y;
        Some(y)
    }
}

/// Resultado de una consulta de suelo.
#[derive(Clone, Debug, PartialEq)]
pub struct FloorHit {
    /// Altura Y del suelo.
    pub height: f32,
    /// Inclinación o normal del suelo.
    pub normal: Vec3f,
    /// Tipo de superficie encontrada.
    pub surface_type: SurfaceType,
}

/// Buscador estático de colisiones (sin asignación dinámica).
pub struct SpatialCollisionGrid<'a> {
    surfaces: &'a [Surface],
}

impl<'a> SpatialCollisionGrid<'a> {
    /// Crea un nuevo buscador sobre un slice de superficies.
    #[must_use]
    pub const fn new(surfaces: &'a [Surface]) -> Self {
        Self { surfaces }
    }

    /// Encuentra la altura del suelo más alto por debajo o igual a `pos.y + 100.0`.
    #[must_use]
    pub fn find_floor(&self, pos: Vec3f) -> Option<FloorHit> {
        let mut highest_y = -10_000.0f32;
        let mut hit: Option<FloorHit> = None;

        for surf in self.surfaces {
            // Solo considerar superficies orientadas hacia arriba (suelos)
            if surf.normal.y > 0.01 {
                if let Some(height) = surf.height_at(pos.x, pos.z) {
                    if height <= pos.y + 100.0 && height > highest_y {
                        highest_y = height;
                        hit = Some(FloorHit {
                            height,
                            normal: surf.normal,
                            surface_type: surf.surface_type,
                        });
                    }
                }
            }
        }

        hit
    }

    /// Encuentra el techo más bajo por encima de `pos.y`.
    #[must_use]
    pub fn find_ceiling(&self, pos: Vec3f) -> Option<f32> {
        let mut lowest_y = 20_000.0f32;
        let mut found = false;

        for surf in self.surfaces {
            // Techos tienen normal orientada hacia abajo (y < -0.01)
            if surf.normal.y < -0.01 {
                if let Some(height) = surf.height_at(pos.x, pos.z) {
                    if height > pos.y && height < lowest_y {
                        lowest_y = height;
                        found = true;
                    }
                }
            }
        }

        if found {
            Some(lowest_y)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_suelo_plano_encuentra_altura_correcta() {
        let v1 = Vec3f::new(-1000.0, 0.0, -1000.0);
        let v2 = Vec3f::new(0.0, 0.0, 1000.0);
        let v3 = Vec3f::new(1000.0, 0.0, -1000.0);

        let surf = Surface::new(v1, v2, v3, SurfaceType::Default);
        let surfaces = [surf];
        let grid = SpatialCollisionGrid::new(&surfaces);

        let hit = grid.find_floor(Vec3f::new(0.0, 50.0, 0.0)).unwrap();
        assert_eq!(hit.height, 0.0);
        assert_eq!(hit.normal, Vec3f::new(0.0, 1.0, 0.0));
    }
}
