//! Constructor de comandos de dibujo (`DrawList`) para el renderizador.
//!
//! # `transform` es modelo→mundo, y solo eso
//!
//! La versión anterior metía aquí la matriz de la cámara. Con el renderizador de ahora —que
//! compone vista y proyección una vez por frame y las aplica él— eso significaba **aplicar la
//! cámara dos veces**: el mundo se alejaría con el cuadrado de la distancia y giraría al doble
//! de velocidad. No habría dado error: habría dado una imagen imposible.
//!
//! El reparto es el que dice el propio `DrawCmd`: aquí se coloca cada cosa en el mundo, y quien
//! dibuja se encarga de mirarla.
//!
//! # Un modelo son varias órdenes
//!
//! Un Goomba no es una malla: son ocho piezas con su desplazamiento, su escala y su capa, tal y
//! como las dejó el compilador de geo layouts en el blob. Así que un objeto produce **una orden
//! por pieza**, cada una con su transformada.
//!
//! Eso es también lo que permite que las piezas de un mismo objeto acaben en capas de render
//! distintas, que es como el original dibuja los ojos de un Goomba encima de su cara.

#![allow(clippy::float_arithmetic)] // Operaciones en coma flotante deliberadas (CODING_GUIDELINES §12)

use rm64_assets::{AssetArchive, DrawCmd, DrawList, Layer, MaterialRef, MeshRef, ModelPart};
use rm64_math::{Mat4, Vec3f};

use crate::mario::MarioState;
use crate::objects::ObjectPool;

/// El modelo de Mario, de `include/model_ids.h`.
pub const MODEL_MARIO: u8 = 0x01;

/// Generador de la lista de comandos de dibujo por frame.
pub struct FrameDrawListBuilder;

impl FrameDrawListBuilder {
    /// Construye la `DrawList` del frame a partir del estado del juego.
    ///
    /// `nivel` decide qué geometría toca: los identificadores de modelo se reutilizan entre
    /// niveles, así que el mismo número es un árbol distinto en cada mundo.
    ///
    /// Sin blob no se dibuja nada. **No se inventa un cubo de sustitución**: una escena vacía
    /// dice la verdad, y un cubo diría que el camino funciona cuando lo que funciona es el cubo.
    pub fn build(
        archive: Option<&AssetArchive<'_>>,
        nivel: u8,
        area: u8,
        mario: &MarioState,
        objects: &ObjectPool,
        target_list: &mut DrawList,
    ) {
        target_list.clear();

        let Some(archive) = archive else {
            return;
        };

        // El terreno primero. No es por rendimiento —el Z-buffer resuelve el orden— sino
        // porque dibujar de delante hacia atrás rechaza más píxeles en el test de profundidad,
        // y el terreno es lo que más superficie cubre.
        Self::push_area(archive, nivel, area, target_list);

        Self::push_model(
            archive,
            nivel,
            MODEL_MARIO,
            mario.pos,
            mario.face_angle.0 .0,
            target_list,
        );

        for obj in objects.active_objects() {
            // El comportamiento compilado sabe si su modelo mira siempre a la cámara (`BILLBOARD`
            // en `data/behavior_data.c`, 233 comportamientos del mundo y no solo los 7 de
            // `BehaviorType`) y la orientación visual/colisión sale de `face_angle.y`
            // (`obj_build_transform_from_pos_and_angle`), no de `move_yaw`.
            Self::push_model_con(
                archive,
                nivel,
                obj.model,
                obj.pos,
                obj.face_angle.y,
                obj.es_billboard(),
                target_list,
            );
        }
    }

    /// Mete en la lista el terreno de un área.
    ///
    /// El terreno no se mueve: sus piezas van colocadas en coordenadas del mundo desde el geo
    /// layout, sin posición ni giro de objeto que aplicarles.
    ///
    /// Devuelve cuántas órdenes metió. Cero significa que el área no tiene geometría en el
    /// blob, que para un nivel de verdad quiere decir que se verá el vacío.
    pub fn push_area(
        archive: &AssetArchive<'_>,
        nivel: u8,
        area: u8,
        lista: &mut DrawList,
    ) -> usize {
        let Some(piezas) = archive.area(nivel, area) else {
            return 0;
        };

        let mut n = 0;
        for pieza in piezas {
            // **Aquí NO se filtra por rama, y es lo contrario que en un modelo.**
            //
            // Un `GEO_SWITCH_CASE` significa dos cosas distintas según dónde esté. En un actor son
            // variantes del mismo sitio —el gorro puesto o quitado, los ojos abiertos o cerrados—
            // y dibujar dos a la vez da z-fighting. En un nivel el selector elige **habitación**, y
            // las habitaciones son geometría disjunta: quedarse solo con la rama cero deja el
            // nivel con una sala y el resto vacío.
            //
            // Se midió al revés: con el filtro puesto, Big Boo's Haunt bajaba de 2 135 triángulos
            // de terreno a 73, y el interior del castillo de 3 398 a 248. Casi todo el nivel.
            //
            // Lo correcto acabará siendo dibujar la habitación de Mario y sus vecinas —`DrawCmd`
            // ya tiene el campo `room`—, pero eso es selección, no descarte.
            lista.push(DrawCmd {
                transform: Self::transformada(pieza, &Mat4::IDENTITY, &Mat4::IDENTITY).0,
                mesh: MeshRef(pieza.mesh),
                material: MaterialRef(0),
                room: 0,
                layer: capa(pieza.layer),
                flags: 0,
            });
            n += 1;
        }

        n
    }

    /// Mete en la lista una orden por cada pieza de un modelo.
    ///
    /// Devuelve cuántas metió. Cero significa que el modelo no está en el blob, que es un dato
    /// —geometría que el juego dibujaría y nosotros no tenemos— y no un error del que haya que
    /// recuperarse en mitad de un frame.
    pub fn push_model(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        pos: Vec3f,
        yaw: i16,
        lista: &mut DrawList,
    ) -> usize {
        Self::push_model_con(archive, nivel, modelo, pos, yaw, false, lista)
    }

    /// Igual que [`FrameDrawListBuilder::push_model`], diciendo si el modelo es un billboard.
    ///
    /// El dato lo trae el comportamiento del objeto, que la referencia declara con `BILLBOARD` en
    /// su script (`data/behavior_data.c`) y que `rm64-assets` ya extrae. Sin él, una moneda —que
    /// es un cuadrado— se ve de canto en cuanto la cámara se pone de lado, o sea invisible.
    pub fn push_model_con(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        pos: Vec3f,
        yaw: i16,
        billboard: bool,
        lista: &mut DrawList,
    ) -> usize {
        let Some(piezas) = archive.model(nivel, modelo) else {
            return 0;
        };

        let rotacion = Mat4::from_rotation_y(yaw);
        let sitio = Mat4::from_translation(pos.x, pos.y, pos.z);

        let mut n = 0;
        for pieza in piezas {
            // **Solo la rama activa.** Las alternativas de un selector son excluyentes: el
            // original dibuja una. Hasta que alguien decida cuál toca, se dibuja la cero, que es
            // con la que el intérprete de la referencia arranca. Dibujarlas todas daría
            // z-fighting entre las caras de un mismo actor.
            if pieza.branch != ModelPart::SIN_RAMA && pieza.branch != 0 {
                continue;
            }

            lista.push(DrawCmd {
                transform: Self::transformada(pieza, &rotacion, &sitio).0,
                mesh: MeshRef(pieza.mesh),
                material: MaterialRef(0),
                room: 0,
                layer: capa(pieza.layer),
                flags: if billboard {
                    rm64_assets::draw_flags::BILLBOARD
                } else {
                    0
                },
            });
            n += 1;
        }

        n
    }

    /// La transformada modelo→mundo de una pieza.
    ///
    /// # El orden es escala, desplazamiento, giro y sitio
    ///
    /// Y no es intercambiable. El desplazamiento de la pieza va **antes** del giro, así que el
    /// pie de un Goomba gira con el Goomba en vez de quedarse apuntando al norte. Y la escala va
    /// la primera, porque encoge el modelo y no la distancia a la que está.
    fn transformada(pieza: &ModelPart, rotacion: &Mat4, sitio: &Mat4) -> Mat4 {
        // Q8.8: 256 es 1.0.
        let s = f32::from(pieza.scale_q8) / 256.0;

        let desplaza = Mat4::from_translation(
            f32::from(pieza.offset[0]),
            f32::from(pieza.offset[1]),
            f32::from(pieza.offset[2]),
        );

        // `scale_vec3f` escala las filas, que en la convención de vector-fila de la referencia
        // es aplicar la escala ANTES: exactamente lo que hace falta.
        desplaza
            .scale_vec3f(Vec3f::new(s, s, s))
            .mul_affine(rotacion)
            .mul_affine(sitio)
    }
}

/// La capa de render a partir de su número.
///
/// Los ocho valores y su orden son los de la referencia. Un número fuera de rango cae a opaca,
/// que es el caso mayoritario y el que menos daño hace si se acierta por defecto.
const fn capa(n: u8) -> Layer {
    match n {
        0 => Layer::Force,
        2 => Layer::OpaqueDecal,
        3 => Layer::OpaqueInter,
        4 => Layer::Alpha,
        5 => Layer::Transparent,
        6 => Layer::TransparentDecal,
        7 => Layer::TransparentInter,
        _ => Layer::Opaque,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Sin blob no se dibuja nada, y tampoco se inventa nada.**
    ///
    /// Un cubo de sustitución diría que el camino funciona cuando lo que funciona es el cubo.
    #[test]
    fn sin_blob_la_lista_queda_vacia() {
        let mut lista = DrawList::new();
        let mario = MarioState::new(Vec3f::ZERO);
        let objetos = ObjectPool::new();

        FrameDrawListBuilder::build(None, 0, 1, &mario, &objetos, &mut lista);

        assert_eq!(lista.cmds().len(), 0);
    }

    /// **La escala de la pieza encoge el modelo, no lo mueve de sitio.**
    #[test]
    fn la_escala_encoge_el_modelo_y_no_lo_desplaza() {
        let pieza = ModelPart {
            mesh: 0,
            scale_q8: 128, // media
            layer: 1,
            branch: ModelPart::SIN_RAMA,
            offset: [0, 0, 0],
        };
        let m = FrameDrawListBuilder::transformada(
            &pieza,
            &Mat4::IDENTITY,
            &Mat4::from_translation(1000.0, 0.0, 0.0),
        );

        assert!(
            (m.0[0][0] - 0.5).abs() < 1e-6,
            "la escala está en la parte lineal"
        );
        assert!((m.0[3][0] - 1000.0).abs() < 1e-4, "y el sitio no se escala");
    }

    /// **El desplazamiento de la pieza gira con el objeto.**
    ///
    /// Es la razón de que el giro vaya después: si fuera antes, el pie de un Goomba se quedaría
    /// apuntando siempre al norte mientras el cuerpo da la vuelta.
    #[test]
    fn el_desplazamiento_de_la_pieza_gira_con_el_objeto() {
        let pieza = ModelPart {
            mesh: 0,
            scale_q8: 256,
            layer: 1,
            branch: ModelPart::SIN_RAMA,
            offset: [100, 0, 0],
        };

        // Un cuarto de vuelta. Con la convención de la referencia —yaw 0 mira a +Z, ADR-014—
        // lo que estaba en +X acaba en −Z, no en +Z.
        let m = FrameDrawListBuilder::transformada(
            &pieza,
            &Mat4::from_rotation_y(0x4000),
            &Mat4::IDENTITY,
        );

        assert!(m.0[3][0].abs() < 1e-3, "ya no está en X: {}", m.0[3][0]);
        assert!(
            (m.0[3][2] + 100.0).abs() < 1e-3,
            "está en −Z: {}",
            m.0[3][2]
        );
    }

    /// **Las capas conservan la numeración de la referencia.**
    ///
    /// El orden **es** la semántica de dibujo: renumerarlas cambiaría qué geometría tapa a cuál.
    #[test]
    fn las_capas_conservan_su_numero() {
        assert_eq!(capa(0), Layer::Force);
        assert_eq!(capa(1), Layer::Opaque);
        assert_eq!(capa(4), Layer::Alpha);
        assert_eq!(capa(7), Layer::TransparentInter);
        assert_eq!(capa(99), Layer::Opaque, "lo desconocido cae a opaca");
    }

    /// **Un objeto estático cuyo script compilado declara `BILLBOARD` (p. ej. un árbol) recibe la
    /// bandera `BILLBOARD` aunque `BehaviorType::Static` no lo sepa.**
    #[test]
    fn el_billboard_sale_del_comportamiento_compilado_del_objeto() {
        let Ok(idx) =
            rm64_assets::behaviors::BEHAVIORS.binary_search_by_key(&"bhvTree", |(n, _)| n)
        else {
            return;
        };
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn_del_nivel(
                Vec3f::ZERO,
                crate::objects::BehaviorType::Static,
                0x17,
                0x2000,
                idx as u16,
            )
            .expect("cabe");
        let arbol = pool.get(id).expect("existe");

        assert!(
            !arbol.behavior.es_billboard(),
            "BehaviorType::Static diría que no"
        );
        assert!(
            arbol.es_billboard(),
            "pero el script compilado de bhvTree sí lo es"
        );
        assert_eq!(arbol.face_angle.y, 0x2000);
    }
}
