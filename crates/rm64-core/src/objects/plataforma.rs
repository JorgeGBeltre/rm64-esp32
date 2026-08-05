//! Viajar encima de algo que se mueve.
//!
//! Reimplementación de `game/platform_displacement.c`. Ver ADR-002.
//!
//! # Sin esto una plataforma sólida es un suelo que se escapa
//!
//! La colisión dinámica ya hace que Mario **se apoye** en una plataforma. Pero apoyarse no es
//! montarse: la plataforma se va y Mario se queda donde estaba, porque nada mueve a Mario con
//! ella. Es la mitad que faltaba, y son cuarenta líneas.
//!
//! # El desfase de un frame es del original, no un descuido
//!
//! `update_objects` hace, en este orden (`object_list_processor.c:643-670`):
//!
//! 1. `clear_dynamic_surfaces` — se rebobina la partición de objetos.
//! 2. `update_terrain_objects` — cada plataforma vuelve a registrar su colisión.
//! 3. **`apply_mario_platform_displacement`** — se mueve a Mario con la plataforma **que se
//!    detectó al final del frame anterior**.
//! 4. `detect_object_collisions`, `update_non_terrain_objects`, `unload_deactivated_objects`.
//! 5. **`update_mario_platform`** — se decide cuál es su plataforma **para el frame siguiente**.
//!
//! O sea que el desplazamiento y la detección están en los dos extremos del frame, con todo lo
//! demás en medio. Juntarlos «arreglaría» un frame de retraso y cambiaría el comportamiento en
//! cada plataforma del juego.
//!
//! El propio original anota el agujero que eso deja: si la plataforma se descarga y otro objeto
//! ocupa su ranura, el desplazamiento se aplica con la de otro.
//!
//! # La traslación es solo horizontal
//!
//! `x += platform->oVelX; z += platform->oVelZ`, y **la Y no**. Un ascensor no arrastra a Mario
//! hacia arriba por esta vía: lo hace subiendo su suelo, que es otra cosa y la resuelve el paso
//! de tierra. Sumar `oVelY` aquí haría que Mario despegara.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::{Mat4, Vec3f, Vec3s};

use super::{GameObject, ObjectId, ObjectPool};

/// A cuánto del suelo deja Mario de considerarse encima de él.
///
/// Cuatro unidades, del original. No es el búfer de `find_floor` —ese son 78— sino una segunda
/// comprobación mucho más estrecha: Mario puede tener un suelo debajo y no estar montado en él.
const PEGADO_AL_SUELO: f32 = 4.0;

/// Decide sobre qué plataforma está Mario. Equivalente a `update_mario_platform`.
///
/// Va **al final** del frame: lo que devuelve es la plataforma del frame **siguiente**. Ver la
/// nota del módulo.
///
/// # Por qué vuelve a preguntar el suelo en vez de usar `mario.floor`
///
/// La referencia llama a `find_floor` aquí otra vez, después de que todo se haya movido. El
/// suelo que Mario tiene guardado es el de su último paso, que fue antes de que los objetos
/// corrieran: usarlo daría la plataforma de donde Mario estaba, no de donde está.
#[must_use]
pub fn plataforma_de_mario(
    grid: &crate::collision::SpatialCollisionGrid,
    dinamica: &crate::collision::DynamicSurfaces,
    pos: Vec3f,
) -> Option<ObjectId> {
    let hit = grid.find_floor(pos)?;

    // Tener suelo debajo no es estar encima. Cuatro unidades.
    if libm::fabsf(pos.y - hit.height) >= PEGADO_AL_SUELO {
        return None;
    }

    // Solo las superficies de objeto tienen dueño; las del nivel no llevan a nadie.
    if !hit.surface.es_dinamica() {
        return None;
    }

    dinamica.dueño(hit.surface.indice()).map(ObjectId)
}

/// Lo que un frame de plataforma le hace a quien va encima.
///
/// Se devuelve en vez de escribirse porque quien va encima puede ser Mario o un objeto, y los
/// dos guardan su posición en sitios distintos. La referencia resuelve eso con un `if (isMario)`
/// repetido cuatro veces; esto lo resuelve devolviendo el resultado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrastre {
    /// La posición nueva.
    pub pos: Vec3f,
    /// Cuánto hay que girar el rumbo. Cero si la plataforma no gira.
    pub giro_yaw: i16,
}

/// Un frame de desplazamiento por plataforma. Equivalente a `apply_platform_displacement`.
///
/// # La rotación se deshace y se rehace, no se compone
///
/// El original no gira el desplazamiento por la velocidad angular. Hace algo distinto y más
/// exacto: coge el vector de Mario respecto al centro de la plataforma, lo pasa al sistema de la
/// plataforma **con la orientación que tenía el frame anterior** —de ahí el
/// `oFaceAngle - oAngleVel`— y lo devuelve al mundo con la de ahora.
///
/// El resultado es que Mario conserva su sitio *sobre la plataforma*, que es lo que se ve. Girar
/// el vector por el incremento daría casi lo mismo y no lo mismo: la diferencia se acumula, y
/// sobre una plataforma que gira sin parar Mario acabaría deslizándose hacia el borde.
///
/// Las dos matrices se usan **solo por su parte lineal**: `linear_mtxf_mul_vec3f` ignora la
/// traslación, aunque `mtxf_rotate_zxy_and_translate` la haya escrito.
#[must_use]
pub fn arrastre(plataforma: &GameObject, pos: Vec3f, cara_yaw: i16) -> Arrastre {
    let _ = cara_yaw;

    // Primero la traslación, y **solo en horizontal**. Ver la nota del módulo.
    let mut x = pos.x + plataforma.vel.x;
    let y = pos.y;
    let mut z = pos.z + plataforma.vel.z;

    let giro = plataforma.angle_vel;

    if giro.x == 0 && giro.y == 0 && giro.z == 0 {
        // Sin rotación no hay nada más que hacer, y la referencia se salta el bloque entero.
        return Arrastre {
            pos: Vec3f::new(x, y, z),
            giro_yaw: 0,
        };
    }

    let centro = plataforma.pos;
    let offset = Vec3f::new(x - centro.x, y - centro.y, z - centro.z);

    // La orientación que la plataforma tenía ANTES de girar este frame.
    let antes = Vec3s {
        x: plataforma.face_angle.x.wrapping_sub(giro.x),
        y: plataforma.face_angle.y.wrapping_sub(giro.y),
        z: plataforma.face_angle.z.wrapping_sub(giro.z),
    };

    // Mundo → sistema de la plataforma, con la orientación de antes.
    let m_antes = Mat4::rotate_zxy_and_translate(offset, antes);
    let relativo = lineal_traspuesta_por_vec(&m_antes, offset);

    // Sistema de la plataforma → mundo, con la de ahora.
    let m_ahora = Mat4::rotate_zxy_and_translate(offset, plataforma.face_angle);
    let nuevo = lineal_por_vec(&m_ahora, relativo);

    x = centro.x + nuevo.x;
    z = centro.z + nuevo.z;

    Arrastre {
        pos: Vec3f::new(x, centro.y + nuevo.y, z),
        // Mario gira con la plataforma. Solo el yaw: la referencia guarda el pitch y el roll en
        // variables que marca como no usadas.
        giro_yaw: giro.y,
    }
}

/// Aplica el arrastre a Mario si tiene plataforma. Equivalente a
/// `apply_mario_platform_displacement`.
///
/// Devuelve `false` si no había plataforma, para que quien llame pueda contarlo.
pub fn arrastra_a_mario(
    pool: &ObjectPool,
    plataforma: Option<ObjectId>,
    pos: &mut Vec3f,
    cara_yaw: &mut i16,
) -> bool {
    let Some(id) = plataforma else {
        return false;
    };
    let Some(obj) = pool.get(id) else {
        // La ranura se recicló entre frames. El original tiene el mismo agujero y lo anota; la
        // diferencia es que aquí el objeto nuevo no arrastra a nadie en vez de arrastrar mal.
        return false;
    };
    if !obj.active {
        return false;
    }

    let a = arrastre(obj, *pos, *cara_yaw);
    *pos = a.pos;
    *cara_yaw = cara_yaw.wrapping_add(a.giro_yaw);
    true
}

/// `M³ˣ³ · v`, ignorando la traslación. Equivalente a `linear_mtxf_mul_vec3f`.
fn lineal_por_vec(m: &Mat4, v: Vec3f) -> Vec3f {
    let f = &m.0;
    Vec3f::new(
        v.x * f[0][0] + v.y * f[1][0] + v.z * f[2][0],
        v.x * f[0][1] + v.y * f[1][1] + v.z * f[2][1],
        v.x * f[0][2] + v.y * f[1][2] + v.z * f[2][2],
    )
}

/// `(M³ˣ³)ᵀ · v`. Equivalente a `linear_mtxf_transpose_mul_vec3f`.
///
/// Para una matriz de rotación pura la traspuesta es la inversa, que es lo que se quiere: pasar
/// del mundo al sistema de la plataforma.
fn lineal_traspuesta_por_vec(m: &Mat4, v: Vec3f) -> Vec3f {
    let f = &m.0;
    Vec3f::new(
        v.x * f[0][0] + v.y * f[0][1] + v.z * f[0][2],
        v.x * f[1][0] + v.y * f[1][1] + v.z * f[1][2],
        v.x * f[2][0] + v.y * f[2][1] + v.z * f[2][2],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::BehaviorType;

    /// Una plataforma en el origen con la velocidad y el giro que se le pidan.
    fn plataforma(vel: Vec3f, angle_vel: Vec3s, face_angle: Vec3s) -> GameObject {
        GameObject {
            pos: Vec3f::ZERO,
            vel,
            angle_vel,
            face_angle,
            behavior: BehaviorType::MovingPlatform,
            active: true,
            ..GameObject::default()
        }
    }

    /// **Una plataforma que se traslada lleva a Mario con ella.**
    #[test]
    fn la_traslacion_arrastra() {
        let p = plataforma(
            Vec3f::new(10.0, 0.0, -5.0),
            Vec3s::default(),
            Vec3s::default(),
        );
        let a = arrastre(&p, Vec3f::new(100.0, 50.0, 100.0), 0);

        assert_eq!(a.pos, Vec3f::new(110.0, 50.0, 95.0));
        assert_eq!(a.giro_yaw, 0, "sin rotación no hay giro");
    }

    /// **La velocidad vertical de la plataforma NO arrastra.**
    ///
    /// `x += oVelX; z += oVelZ`, y la Y no aparece. Un ascensor sube a Mario subiendo su suelo,
    /// no empujándolo: sumar `oVelY` aquí lo haría despegar.
    #[test]
    fn la_velocidad_vertical_no_arrastra() {
        let p = plataforma(
            Vec3f::new(0.0, 100.0, 0.0),
            Vec3s::default(),
            Vec3s::default(),
        );
        let a = arrastre(&p, Vec3f::new(0.0, 50.0, 0.0), 0);

        assert_eq!(a.pos.y, 50.0, "la Y de Mario no la toca la plataforma");
    }

    /// **Una plataforma que gira lleva a Mario alrededor de su centro.**
    ///
    /// Un cuarto de vuelta —0x4000 en unidades de ADR-014— sobre un Mario a cien unidades en +X
    /// lo tiene que dejar en el eje Z.
    #[test]
    fn la_rotacion_arrastra_alrededor_del_centro() {
        let cuarto = 0x4000_i16;
        let p = plataforma(
            Vec3f::ZERO,
            Vec3s {
                x: 0,
                y: cuarto,
                z: 0,
            },
            Vec3s {
                x: 0,
                y: cuarto,
                z: 0,
            },
        );

        let a = arrastre(&p, Vec3f::new(100.0, 0.0, 0.0), 0);

        // A un cuarto de vuelta, cien unidades en un eje pasan a cien en el otro. Se compara con
        // holgura porque las tablas de seno de ADR-014 son de la referencia y no exactas.
        let r = libm::sqrtf(a.pos.x * a.pos.x + a.pos.z * a.pos.z);
        assert!(
            (r - 100.0).abs() < 0.1,
            "la distancia al centro se conserva: {r}"
        );
        assert!(
            a.pos.x.abs() < 0.1,
            "un cuarto de vuelta deja el punto fuera del eje X: {:?}",
            a.pos
        );
        assert_eq!(a.giro_yaw, cuarto, "y Mario gira con ella");
    }

    /// **Girar no cambia la distancia al centro, por muchas vueltas que dé.**
    ///
    /// Es la propiedad que justifica deshacer y rehacer la rotación en vez de componerla: con el
    /// giro incremental el error se acumula y Mario se va al borde.
    #[test]
    fn el_radio_no_deriva_con_las_vueltas() {
        let paso = 0x0200_i16;
        let mut pos = Vec3f::new(300.0, 0.0, 0.0);
        let mut cara = 0_i16;

        for n in 0..600 {
            let p = plataforma(
                Vec3f::ZERO,
                Vec3s {
                    x: 0,
                    y: paso,
                    z: 0,
                },
                Vec3s {
                    x: 0,
                    y: paso.wrapping_mul(n + 1),
                    z: 0,
                },
            );
            let a = arrastre(&p, pos, cara);
            pos = a.pos;
            cara = cara.wrapping_add(a.giro_yaw);
        }

        let r = libm::sqrtf(pos.x * pos.x + pos.z * pos.z);
        assert!(
            (r - 300.0).abs() < 1.0,
            "tras 600 frames girando el radio es {r} y salió de 300"
        );
    }

    /// **Sin plataforma no se toca a Mario.**
    #[test]
    fn sin_plataforma_mario_no_se_mueve() {
        let pool = ObjectPool::new();
        let mut pos = Vec3f::new(1.0, 2.0, 3.0);
        let mut cara = 7_i16;

        assert!(!arrastra_a_mario(&pool, None, &mut pos, &mut cara));
        assert_eq!(pos, Vec3f::new(1.0, 2.0, 3.0));
        assert_eq!(cara, 7);
    }

    /// **Una plataforma que ya no está activa tampoco arrastra.**
    ///
    /// El original tiene aquí un agujero que él mismo anota: si la ranura se recicló, aplica el
    /// desplazamiento del objeto equivocado. Esto no arrastra, que es degradar en vez de mentir.
    #[test]
    fn una_plataforma_descargada_no_arrastra() {
        let mut pool = ObjectPool::new();
        let id = pool
            .spawn(Vec3f::ZERO, BehaviorType::MovingPlatform)
            .expect("cabe");
        pool.despawn(id);

        let mut pos = Vec3f::new(1.0, 2.0, 3.0);
        let mut cara = 0_i16;

        assert!(!arrastra_a_mario(&pool, Some(id), &mut pos, &mut cara));
        assert_eq!(pos, Vec3f::new(1.0, 2.0, 3.0));
    }
}
