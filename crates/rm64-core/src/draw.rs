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

use rm64_assets::{
    draw_flags, mario_poses, AssetArchive, DrawCmd, DrawList, Layer, MaterialRef, MeshRef,
    ModelPart, ACTOR_GLOBAL_PHASE_1, ACTOR_GLOBAL_PHASE_2, ACTOR_GLOBAL_PHASE_3,
    LEVEL_POSE_PHASE1_BIT, LEVEL_POSE_PHASE2_BIT, MARIO_POSE_LEVEL, MODEL_LEVEL_GLOBAL,
};
use rm64_math::{Mat4, Vec3f};

use crate::mario::{actions, animation::ids as anim_ids, MarioState};
use crate::objects::ObjectPool;

/// Sin modelo visual (`include/model_ids.h`: `MODEL_NONE = 0x00`).
pub const MODEL_NONE: u8 = 0x00;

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
        Self::build_ext(archive, nivel, area, 0, 0, mario, objects, target_list);
    }

    /// Construye la `DrawList` completa con filtrado de portales de habitación (`current_room`),
    /// selección de nivel de detalle (`GEO_RENDER_RANGE`), poses multi-fotograma de Mario y
    /// animación esquelética cíclica de actores/jefes (`frame`).
    #[allow(clippy::too_many_arguments)]
    pub fn build_ext(
        archive: Option<&AssetArchive<'_>>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        objects: &ObjectPool,
        target_list: &mut DrawList,
    ) {
        Self::build_full(
            archive,
            nivel,
            area,
            current_room,
            frame,
            mario,
            None,
            objects,
            target_list,
        );
    }

    /// Construye la `DrawList` completa evaluando en tiempo real el banco de 526 animaciones
    /// (`BlobHeader v4`) con `mario_misc.c` (gorras Alada/Metálica/Invisible, parpadeo, manos e
    /// inclinación de torso), cayendo de forma transparente a las poses estáticas en blobs `v1..v3`.
    #[allow(clippy::too_many_arguments)]
    pub fn build_full(
        archive: Option<&AssetArchive<'_>>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        caps: Option<&crate::mario::caps::CapState>,
        objects: &ObjectPool,
        target_list: &mut DrawList,
    ) {
        Self::build_full_with_view(
            archive,
            nivel,
            area,
            current_room,
            frame,
            mario,
            caps,
            objects,
            None,
            target_list,
        );
    }

    /// Igual que [`Self::build_full`], descartando además por esfera envolvente en espacio de vista
    /// (`view`) los actores fuera del frustum antes de evaluar su jerarquía esquelética.
    #[allow(clippy::too_many_arguments)]
    pub fn build_full_with_view(
        archive: Option<&AssetArchive<'_>>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        caps: Option<&crate::mario::caps::CapState>,
        objects: &ObjectPool,
        view: Option<&Mat4>,
        target_list: &mut DrawList,
    ) {
        Self::build_full_with_view_and_overrides(
            archive,
            crate::skeleton::AnimOverrides::const_none(),
            nivel,
            area,
            current_room,
            frame,
            mario,
            caps,
            objects,
            view,
            target_list,
        );
    }

    /// Igual que [`Self::build_full_with_view`], empleando además espejos en PSRAM Octal del banco
    /// de animaciones y esqueletos cuando están disponibles.
    #[allow(clippy::too_many_arguments)]
    pub fn build_full_with_view_and_overrides(
        archive: Option<&AssetArchive<'_>>,
        anim_ov: crate::skeleton::AnimOverrides<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        caps: Option<&crate::mario::caps::CapState>,
        objects: &ObjectPool,
        view: Option<&Mat4>,
        target_list: &mut DrawList,
    ) {
        Self::build_full_with_view_and_env(
            archive,
            anim_ov,
            nivel,
            area,
            current_room,
            frame,
            mario,
            caps,
            objects,
            view,
            0.0,
            false,
            target_list,
        );
    }

    /// Igual que [`Self::build_full_with_view_and_overrides`], propagando además el desplazamiento
    /// vertical vivo de láminas de agua (`AGU-01`) y el retroceso del cuadro de `DDD` (`AGU-08`).
    #[allow(clippy::too_many_arguments)]
    pub fn build_full_with_view_and_env(
        archive: Option<&AssetArchive<'_>>,
        anim_ov: crate::skeleton::AnimOverrides<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        caps: Option<&crate::mario::caps::CapState>,
        objects: &ObjectPool,
        view: Option<&Mat4>,
        water_delta_y: f32,
        ddd_moved_back: bool,
        target_list: &mut DrawList,
    ) {
        let uniform = [water_delta_y; crate::level::MAX_AREA_WATER_BOXES];
        Self::build_full_with_view_and_water_boxes(
            archive,
            anim_ov,
            nivel,
            area,
            current_room,
            frame,
            mario,
            caps,
            objects,
            view,
            &uniform,
            ddd_moved_back,
            target_list,
        );
    }

    /// Igual que [`Self::build_full_with_view_and_env`], desplazando cada lámina de agua por su
    /// propio índice de caja `0..MAX_AREA_WATER_BOXES` (`AGU-20`).
    #[allow(clippy::too_many_arguments)]
    pub fn build_full_with_view_and_water_boxes(
        archive: Option<&AssetArchive<'_>>,
        anim_ov: crate::skeleton::AnimOverrides<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        frame: u32,
        mario: &MarioState,
        caps: Option<&crate::mario::caps::CapState>,
        objects: &ObjectPool,
        view: Option<&Mat4>,
        water_box_deltas: &[f32; crate::level::MAX_AREA_WATER_BOXES],
        ddd_moved_back: bool,
        target_list: &mut DrawList,
    ) {
        target_list.clear();

        let Some(archive) = archive else {
            return;
        };

        // El terreno primero, descartando LOD duplicados y filtrando por habitación activa.
        Self::push_area_room_with_water_boxes(
            archive,
            nivel,
            area,
            current_room,
            water_box_deltas,
            ddd_moved_back,
            target_list,
        );

        // `mario.c:1628`: con la protección activa Mario no se dibuja en los cuadros impares.
        let parpadeo = mario.invinc_timer >= 3 && (frame & 1) != 0;
        if mario.visible && !parpadeo {
            let visual = crate::skeleton::MarioVisualParams::from_mario_and_caps(mario, caps);
            if crate::skeleton::try_push_mario_realtime_ov(
                archive,
                anim_ov,
                mario,
                visual,
                frame,
                current_room,
                target_list,
            )
            .is_none()
            {
                Self::push_mario(archive, nivel, mario, target_list);
            }
            // Sombra circular proyectada sobre el suelo / fondo marino (`GEO_SHADOW_CIRCLE_PLAYER`,
            // `shadow.c`), atenuando su radio con la altura de Mario sobre `floor_height`.
            let dy_floor = mario.pos.y - mario.floor_height;
            if (-15.0..=950.0).contains(&dy_floor) {
                let shadow_scale = (1.0 - dy_floor.max(0.0) / 1_150.0).clamp(0.45, 1.0);
                let shadow_pos = Vec3f::new(mario.pos.x, mario.floor_height + 3.0, mario.pos.z);
                Self::push_model_con_rot_y_escala(
                    archive,
                    MODEL_LEVEL_GLOBAL,
                    rm64_assets::MODEL_MARIO_SHADOW,
                    shadow_pos,
                    rm64_math::Vec3s::new(0, 0, 0),
                    shadow_scale,
                    false,
                    target_list,
                );
            }
        }

        for (obj_ord, obj) in objects.active_objects().enumerate() {
            if obj.model == MODEL_NONE {
                continue;
            }
            let sala_mario = if current_room == 0 { 1 } else { current_room };
            if obj.room != 0 && obj.room < 15 && obj.room != sala_mario {
                continue;
            }

            let max_dist = Self::distancia_dibujo_objeto(nivel, obj);
            let dx = obj.pos.x - mario.pos.x;
            let dy = obj.pos.y - mario.pos.y;
            let dz = obj.pos.z - mario.pos.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq > max_dist * max_dist {
                continue;
            }

            if let Some(v_mat) = view {
                let es_pieza_arquitectonica = (0x03..=0x16).contains(&obj.model)
                    || ((0x35..=0x3F).contains(&obj.model) && obj.model != 0x37)
                    || obj.model == 0xC7;
                if !es_pieza_arquitectonica {
                    // Cono exacto FOV vertical 45° (`tan(22.5°) = 0.4142`, relación 4:3 -> `tan_x = 0.5523`)
                    // con esfera envolvente conservadora `R = 620 u` (`R / cos(fov_x/2) ≈ 708 u`,
                    // `R / cos(22.5°) ≈ 671 u`): cubre pinos de 1 200 u, Chain Chomp y King Bob-omb
                    // sin pop-in y evita evaluar esqueletos de 34 huesos muy fuera de pantalla.
                    const R: f32 = 620.0;
                    let v = &v_mat.0;
                    let px = obj.pos.x;
                    let py = obj.pos.y + 220.0;
                    let pz = obj.pos.z;
                    let vx = px * v[0][0] + py * v[1][0] + pz * v[2][0] + v[3][0];
                    let vy = px * v[0][1] + py * v[1][1] + pz * v[2][1] + v[3][1];
                    let vz = px * v[0][2] + py * v[1][2] + pz * v[2][2] + v[3][2];
                    let depth = -vz;
                    if depth + R < 100.0
                        || vx.abs() > depth * 0.57 + 715.0
                        || vy.abs() > depth * 0.43 + 685.0
                    {
                        continue;
                    }
                }
            }

            // A más de `2 200 u` de Mario (< 7 px de alto en `240×160`), los actores secundarios
            // usan sus poses cíclicas pre-horneadas en lugar de descomprimir 34 huesos por frame.
            let es_jefe = matches!(
                crate::level::LevelId::from_u8(nivel),
                Some(
                    crate::level::LevelId::Bowser1
                        | crate::level::LevelId::Bowser2
                        | crate::level::LevelId::Bowser3
                )
            );
            if (es_jefe || dist_sq <= 2_200.0 * 2_200.0)
                && crate::skeleton::try_push_actor_realtime_ov(
                    archive,
                    anim_ov,
                    nivel,
                    obj,
                    obj_ord,
                    frame,
                    current_room,
                    target_list,
                )
                .is_some()
            {
                continue;
            }

            let nivel_anim = Self::nivel_pose_actor(archive, nivel, obj.model, frame, obj_ord);
            let es_nivel_cofres = matches!(
                crate::level::LevelId::from_u8(nivel),
                Some(
                    crate::level::LevelId::Jrb
                        | crate::level::LevelId::Ddd
                        | crate::level::LevelId::Sa
                        | crate::level::LevelId::Wdw
                )
            );
            if es_nivel_cofres && obj.model == 0x65 {
                // `MODEL_TREASURE_CHEST_BASE` (`0x65`) + tapa hija articulada `MODEL_TREASURE_CHEST_LID`
                // (`0x66`, `treasure_chest.inc.c:35,61`: bisagra en `(0, 102, -77)` que rota hasta `-90°`).
                Self::push_model_con_rot(
                    archive,
                    nivel_anim,
                    0x65,
                    obj.pos,
                    obj.face_angle,
                    false,
                    target_list,
                );
                let yaw = obj.face_angle.y;
                let sy = rm64_math::sins(yaw);
                let cy = rm64_math::coss(yaw);
                let hinge_pos = Vec3f::new(
                    obj.pos.x - 77.0 * sy,
                    obj.pos.y + 102.0,
                    obj.pos.z - 77.0 * cy,
                );
                let lid_pitch: i16 = match obj.state {
                    crate::objects::ObjectState::Script(sc) if sc.action >= 1 => {
                        -((i32::from(sc.timer.min(32)) * 0x0200).min(0x4000) as i16)
                    }
                    _ => 0,
                };
                Self::push_model_con_rot(
                    archive,
                    nivel_anim,
                    0x66,
                    hinge_pos,
                    rm64_math::Vec3s::new(lid_pitch, yaw, 0),
                    false,
                    target_list,
                );
                continue;
            }
            if obj.model == 0x80 {
                // `MODEL_CANNON_BASE` (`0x80`) mantiene su cureña azul nivelada sobre el terreno y
                // acopla su hijo `MODEL_CANNON_BARREL` (`0x7F`, `bhvCannonBarrel` / `bhvCannonBarrelBubbles`)
                // inclinado en `pitch` entre los muñones laterales.
                let base_rot = rm64_math::Vec3s::new(0, obj.face_angle.y, 0);
                let barrel_pitch = if obj.face_angle.x != 0 {
                    obj.face_angle.x
                } else {
                    0x1C00
                };
                let barrel_rot = rm64_math::Vec3s::new(barrel_pitch, obj.face_angle.y, 0);
                Self::push_model_con_rot(
                    archive,
                    nivel_anim,
                    0x80,
                    obj.pos,
                    base_rot,
                    false,
                    target_list,
                );
                Self::push_model_con_rot(
                    archive,
                    nivel_anim,
                    0x7F,
                    obj.pos,
                    barrel_rot,
                    false,
                    target_list,
                );
                continue;
            }
            Self::push_model_con_rot_escala_3d_y_caso(
                archive,
                nivel_anim,
                obj.model,
                obj.pos,
                obj.face_angle,
                obj.escala_visual_3d(),
                obj.anim_state,
                obj.es_billboard(),
                target_list,
            );
        }
    }

    /// Devuelve `oDrawingDistance` fiel a `src/game/spawn_object.c:273-277` (`4 000 u` por defecto,
    /// `2 000 u` en `LEVEL_TTC`) más las excepciones explícitas de `data/behavior_data.c`.
    fn distancia_dibujo_objeto(nivel: u8, obj: &crate::objects::GameObject) -> f32 {
        use crate::level::LevelId;

        if matches!(
            obj.behavior,
            crate::objects::BehaviorType::Door | crate::objects::BehaviorType::Star
        ) || matches!(obj.model, 0x79 | 0x7A)
        {
            return 20_000.0;
        }
        // Tuberías (`bhvWarpPipe`: `SET_FLOAT(oDrawingDistance, 16000)` en `behavior_data.c:835`).
        if matches!(obj.model, 0x12 | 0x16 | 0x49) {
            return 16_000.0;
        }

        match LevelId::from_u8(nivel) {
            // Exterior del Castillo (`behavior_data.c` / `cannon_door.inc.c:55`): puertas `0x26/0x29`
            // y rejillas de foso/cañón `0x36/0x38` fijan `20 000`; árboles `bhvTree` y banderas
            // `bhvCastleFlagWaving` usan el defecto N64 `4 000` (`spawn_object.c:276`).
            Some(LevelId::CastleGrounds) if matches!(obj.model, 0x26 | 0x29 | 0x36 | 0x38) => {
                20_000.0
            }
            // Torre central de Whomp's Fortress (`bhvTower`), submarino de Bowser en DDD y arenas de Bowser 2/3.
            Some(LevelId::Wf) if (0x03..=0x11).contains(&obj.model) => 20_000.0,
            Some(LevelId::Ddd) if matches!(obj.model, 0x36 | 0x37) => 20_000.0,
            Some(LevelId::Bowser2 | LevelId::Bowser3) if (0x36..=0x3F).contains(&obj.model) => {
                20_000.0
            }
            Some(LevelId::Ssl) if matches!(obj.model, 0x3A | 0xC7) => 8_000.0,
            Some(LevelId::Lll) if obj.model == 0x3E => 8_000.0,
            // Barco hundido y Unagi en Jolly Roger Bay (`SET_FLOAT(oDrawingDistance, 6000)`).
            Some(LevelId::Jrb) if (0x35..=0x3A).contains(&obj.model) || obj.model == 0x55 => {
                6_000.0
            }
            // `spawn_object.c:274`: en Tick Tock Clock el defecto es `2000.0f`.
            Some(LevelId::Ttc) => 2_000.0,
            // `behavior_data.c:2444` (`bhvPiranhaPlant`: `2000`) y `koopa.inc.c` (`1500`).
            Some(LevelId::Thi | LevelId::Wf | LevelId::Bob) if matches!(obj.model, 0x64 | 0x68) => {
                2_000.0
            }
            // `spawn_object.c:276`: `obj->oDrawingDistance = 4000.0f`.
            _ => 4_000.0,
        }
    }

    /// Selecciona la fase esquelética activa en Flash XIP si el actor/jefe tiene ciclo horneado.
    fn nivel_pose_actor(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        frame: u32,
        desfase_obj: usize,
    ) -> u8 {
        if frame == 0 {
            return nivel;
        }
        let tick = (frame / 5).wrapping_add(desfase_obj as u32);
        // 1. Ciclo específico de nivel (`0`, `nivel | 0x40`, `nivel | 0x80`).
        if nivel < 0x40
            && archive
                .model_exact(nivel | LEVEL_POSE_PHASE1_BIT, modelo)
                .is_some()
        {
            return match tick % 3 {
                1 => nivel | LEVEL_POSE_PHASE1_BIT,
                2 if archive
                    .model_exact(nivel | LEVEL_POSE_PHASE2_BIT, modelo)
                    .is_some() =>
                {
                    nivel | LEVEL_POSE_PHASE2_BIT
                }
                _ => nivel,
            };
        }
        // 2. Ciclo global de 4 fases (`0xFF`, `0xFD`, `0xFC`, `0xFB`).
        if archive.model_exact(ACTOR_GLOBAL_PHASE_1, modelo).is_some() {
            return match tick % 4 {
                1 => ACTOR_GLOBAL_PHASE_1,
                2 if archive.model_exact(ACTOR_GLOBAL_PHASE_2, modelo).is_some() => {
                    ACTOR_GLOBAL_PHASE_2
                }
                3 if archive.model_exact(ACTOR_GLOBAL_PHASE_3, modelo).is_some() => {
                    ACTOR_GLOBAL_PHASE_3
                }
                _ => MODEL_LEVEL_GLOBAL,
            };
        }
        nivel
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
        Self::push_area_room(archive, nivel, area, 0, lista)
    }

    /// Mete en la lista el terreno de un área respetando portales de habitación (`geo_switch_area`)
    /// y descartando mallas LOD lejanas duplicadas (`GEO_RENDER_RANGE`).
    pub fn push_area_room(
        archive: &AssetArchive<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        lista: &mut DrawList,
    ) -> usize {
        Self::push_area_room_with_env(archive, nivel, area, current_room, 0.0, false, lista)
    }

    /// Igual que [`Self::push_area_room`], desplazando además en vivo las láminas de agua
    /// (`PART_UV_SCROLL`, `AGU-01`) y el cuadro móvil de `Dire, Dire Docks` (`AGU-08`).
    pub fn push_area_room_with_env(
        archive: &AssetArchive<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        water_delta_y: f32,
        ddd_moved_back: bool,
        lista: &mut DrawList,
    ) -> usize {
        let uniform = [water_delta_y; crate::level::MAX_AREA_WATER_BOXES];
        Self::push_area_room_with_water_boxes(
            archive,
            nivel,
            area,
            current_room,
            &uniform,
            ddd_moved_back,
            lista,
        )
    }

    /// Igual que [`Self::push_area_room_with_env`], desplazando únicamente las piezas marcadas con
    /// [`ModelPart::PART_WATER_BOX`] según el delta de su caja `branch` (`AGU-20`).
    pub fn push_area_room_with_water_boxes(
        archive: &AssetArchive<'_>,
        nivel: u8,
        area: u8,
        current_room: u8,
        water_box_deltas: &[f32; crate::level::MAX_AREA_WATER_BOXES],
        ddd_moved_back: bool,
        lista: &mut DrawList,
    ) -> usize {
        let Some(piezas) = archive.area(nivel, area) else {
            return 0;
        };

        let rama_activa = current_room.saturating_sub(1);

        let mut n = 0;
        for pieza in piezas {
            if pieza.part_flags & ModelPart::PART_LOD_FAR != 0 {
                continue;
            }
            if pieza.part_flags & ModelPart::PART_ROOM_SWITCH != 0
                && pieza.branch != ModelPart::SIN_RAMA
                && pieza.branch != rama_activa
            {
                continue;
            }

            let mut flags = 0;
            if pieza.part_flags & ModelPart::PART_BILLBOARD != 0 {
                flags |= draw_flags::BILLBOARD;
            }
            if pieza.part_flags & ModelPart::PART_UV_SCROLL != 0 {
                flags |= draw_flags::UV_SCROLL;
            }
            if pieza.part_flags & ModelPart::PART_SHADOW_DECAL != 0 {
                flags |= draw_flags::SHADOW_DECAL;
            }

            let mut tr = Self::transformada(pieza, &Mat4::IDENTITY, &Mat4::IDENTITY).0;
            if (pieza.part_flags & ModelPart::PART_WATER_BOX) != 0 {
                let dy = water_box_deltas
                    .get(usize::from(pieza.branch))
                    .copied()
                    .unwrap_or(0.0);
                if dy.abs() > 0.5 {
                    tr[3][1] += dy;
                }
            }
            if ddd_moved_back
                && nivel == crate::level::LevelId::CastleInside as u8
                && area == 3
                && (pieza.offset[0] - 3_456).abs() <= 4
            {
                // `move_ddd_painting` (`paintings.c:1110`, `AGU-08`): desplaza `ddd_painting` de
                // `frontPos = 3456.0` a `backPos = 5529.6` (`+2073.6 u`) tras vencer el submarino.
                tr[3][0] += 2_073.6;
            }

            lista.push(DrawCmd {
                transform: tr,
                mesh: MeshRef(pieza.mesh),
                material: MaterialRef(0),
                room: u16::from(current_room),
                layer: capa(pieza.layer),
                flags,
            });
            n += 1;
        }

        n
    }

    /// Emite las piezas de Mario seleccionando su pose esquelética 3D activa desde Flash XIP,
    /// con respaldo automático a `(nivel, MODEL_MARIO)` si el blob no incluye poses dedicadas.
    pub fn push_mario(
        archive: &AssetArchive<'_>,
        nivel: u8,
        mario: &MarioState,
        lista: &mut DrawList,
    ) -> usize {
        let pose = Self::pose_de_mario(mario);
        let yaw = mario.face_angle.0 .0;
        let mut gfx_pos = mario.pos;
        gfx_pos.y -= mario.quicksand_depth;
        if archive.model(MARIO_POSE_LEVEL, pose).is_some() {
            Self::push_model_con(archive, MARIO_POSE_LEVEL, pose, gfx_pos, yaw, false, lista)
        } else {
            Self::push_model_con(archive, nivel, MODEL_MARIO, gfx_pos, yaw, false, lista)
        }
    }

    /// Traduce el estado de animación y acción de Mario al índice de pose de [`mario_poses`].
    #[must_use]
    pub fn pose_de_mario(mario: &MarioState) -> u8 {
        let va = mario.active_visual_anim();
        let fase_ciclo = |base: u8, fases: u8| -> u8 {
            let total = va.meta.loop_end.max(1) as u32;
            let f = va.frame.max(0) as u32 % total;
            let idx = ((f * u32::from(fases)) / total).min(u32::from(fases - 1)) as u8;
            base + idx
        };

        if let Some(id) = va.id {
            match id {
                anim_ids::WALKING => {
                    return if mario.forward_vel > 28.0 {
                        fase_ciclo(mario_poses::RUN_BASE, mario_poses::RUN_PHASES)
                    } else {
                        fase_ciclo(mario_poses::WALK_BASE, mario_poses::WALK_PHASES)
                    };
                }
                0x72 => return fase_ciclo(mario_poses::RUN_BASE, mario_poses::RUN_PHASES),
                anim_ids::SINGLE_JUMP => return mario_poses::SINGLE_JUMP,
                0x4C | anim_ids::LAND_FROM_DOUBLE_JUMP => return mario_poses::DOUBLE_JUMP,
                0xC9 => return mario_poses::TRIPLE_JUMP,
                0xBF => return mario_poses::SIDE_FLIP,
                0x04 => return mario_poses::BACKFLIP,
                0x13 | 0x14 => return mario_poses::LONG_JUMP,
                0x67 => return mario_poses::PUNCH_1,
                0x68 => return mario_poses::PUNCH_2,
                0x66 | 0x4F => return mario_poses::KICK,
                0x3A..=0x3C => return mario_poses::GROUND_POUND,
                0x33 | 0x34 => return mario_poses::LEDGE_GRAB,
                0x05..=0x0A => {
                    return fase_ciclo(mario_poses::CLIMB_BASE, mario_poses::CLIMB_PHASES);
                }
                0xA6..=0xAF => {
                    return fase_ciclo(mario_poses::SWIM_BASE, mario_poses::SWIM_PHASES);
                }
                0x2A => return mario_poses::WING_FLY,
                0x30 => return mario_poses::HOLD_HEAVY,
                0x3E..=0x41 => {
                    return fase_ciclo(
                        mario_poses::BOWSER_SPIN_BASE,
                        mario_poses::BOWSER_SPIN_PHASES,
                    );
                }
                0x99 | 0x9A => {
                    return fase_ciclo(mario_poses::CRAWL_BASE, mario_poses::CRAWL_PHASES);
                }
                0x2E | 0x2F => return mario_poses::DYING,
                anim_ids::FORWARD_SPINNING => return mario_poses::FORWARD_SPIN,
                anim_ids::GENERAL_FALL => return mario_poses::GENERAL_FALL,
                anim_ids::START_CROUCHING | 0x98 => return mario_poses::CROUCH,
                anim_ids::DIVE | anim_ids::SLIDE_DIVE => return mario_poses::DIVE,
                anim_ids::SLIDE | anim_ids::SLIDE_KICK => return mario_poses::SLIDE,
                anim_ids::SKID_ON_GROUND
                | anim_ids::STOP_SKID
                | anim_ids::TURNING_PART1
                | anim_ids::TURNING_PART2 => return mario_poses::SKID,
                anim_ids::BACKWARD_KB
                | anim_ids::BACKWARD_AIR_KB
                | anim_ids::FALL_OVER_BACKWARDS
                | anim_ids::SOFT_BACK_KB => return mario_poses::BACKWARD_KB,
                anim_ids::WATER_IDLE => return mario_poses::WATER_IDLE,
                anim_ids::TAKE_CAP_OFF_THEN_ON | anim_ids::THROW_CATCH_KEY => {
                    return mario_poses::CELEBRATE;
                }
                anim_ids::IDLE_HEAD_LEFT => return mario_poses::IDLE,
                _ => {}
            }
        }

        // Respaldo por grupo/acción cuando el reloj aún no ha fijado una animación específica.
        if mario.action == crate::mario::caps::ids::FLYING {
            return mario_poses::WING_FLY;
        }
        if mario.health <= 0xFF {
            return mario_poses::DYING;
        }
        match mario.action & actions::ACT_GROUP_MASK {
            actions::ACT_GROUP_SUBMERGED => {
                if mario.forward_vel.abs() > 2.0 {
                    let paso =
                        ((mario.action_timer / 4) % u16::from(mario_poses::SWIM_PHASES)) as u8;
                    mario_poses::SWIM_BASE + paso
                } else {
                    mario_poses::WATER_IDLE
                }
            }
            actions::ACT_GROUP_AIRBORNE => {
                if mario.action == actions::ACT_TRIPLE_JUMP {
                    mario_poses::TRIPLE_JUMP
                } else if mario.action == actions::ACT_SIDE_FLIP {
                    mario_poses::SIDE_FLIP
                } else if mario.action == actions::ACT_BACKFLIP {
                    mario_poses::BACKFLIP
                } else if mario.action == actions::ACT_LONG_JUMP {
                    mario_poses::LONG_JUMP
                } else if mario.action == actions::ACT_GROUND_POUND {
                    mario_poses::GROUND_POUND
                } else if mario.action == crate::mario::jumps::ids::JUMP_KICK {
                    mario_poses::KICK
                } else if mario.action & actions::ACT_FLAG_DIVING != 0 {
                    mario_poses::DIVE
                } else if mario.vel.y > 4.0 {
                    mario_poses::SINGLE_JUMP
                } else {
                    mario_poses::GENERAL_FALL
                }
            }
            actions::ACT_GROUP_MOVING => {
                if mario.action == crate::mario::moving::ids::CRAWLING {
                    let paso =
                        ((mario.action_timer / 3) % u16::from(mario_poses::CRAWL_PHASES)) as u8;
                    mario_poses::CRAWL_BASE + paso
                } else if mario.action == actions::ACT_CROUCH_SLIDE {
                    mario_poses::SLIDE
                } else if mario.action == actions::ACT_BRAKING {
                    mario_poses::SKID
                } else if mario.forward_vel.abs() > 28.0 {
                    let paso =
                        ((mario.action_timer / 2) % u16::from(mario_poses::RUN_PHASES)) as u8;
                    mario_poses::RUN_BASE + paso
                } else if mario.forward_vel.abs() > 1.0 {
                    let paso =
                        ((mario.action_timer / 2) % u16::from(mario_poses::WALK_PHASES)) as u8;
                    mario_poses::WALK_BASE + paso
                } else {
                    mario_poses::IDLE
                }
            }
            _ => {
                if mario.action == crate::mario::stationary::ids::PUNCHING
                    || mario.action == actions::ACT_MOVE_PUNCHING
                {
                    mario_poses::PUNCH_1
                } else if mario.action == actions::ACT_CROUCHING
                    || mario.action == actions::ACT_START_CROUCHING
                {
                    mario_poses::CROUCH
                } else {
                    mario_poses::IDLE
                }
            }
        }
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
        Self::push_model_con_rot(
            archive,
            nivel,
            modelo,
            pos,
            rm64_math::Vec3s::new(0, yaw, 0),
            billboard,
            lista,
        )
    }

    /// Igual que [`FrameDrawListBuilder::push_model_con`], aplicando la rotación 3D completa
    /// `(pitch, yaw, roll)` de `GameObject::face_angle` (indispensable para plataformas balancín,
    /// péndulos, cubos giratorios y manecillas de Tick Tock Clock).
    pub fn push_model_con_rot(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        pos: Vec3f,
        face_angle: rm64_math::Vec3s,
        billboard: bool,
        lista: &mut DrawList,
    ) -> usize {
        Self::push_model_con_rot_y_escala(
            archive, nivel, modelo, pos, face_angle, 1.0, billboard, lista,
        )
    }

    /// Igual que [`FrameDrawListBuilder::push_model_con_rot`], aplicando además escala uniforme de objeto.
    #[allow(clippy::too_many_arguments)]
    pub fn push_model_con_rot_y_escala(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        pos: Vec3f,
        face_angle: rm64_math::Vec3s,
        escala_obj: f32,
        billboard: bool,
        lista: &mut DrawList,
    ) -> usize {
        Self::push_model_con_rot_escala_3d_y_caso(
            archive,
            nivel,
            modelo,
            pos,
            face_angle,
            [escala_obj, escala_obj, escala_obj],
            0,
            billboard,
            lista,
        )
    }

    /// Igual que [`FrameDrawListBuilder::push_model_con_rot_y_escala`], respetando escala
    /// tridimensional `[sx, sy, sz]` (`GEO-03`) y rama `GEO_SWITCH_CASE` (`oAnimState`, `GEO-05`).
    #[allow(clippy::too_many_arguments)]
    pub fn push_model_con_rot_escala_3d_y_caso(
        archive: &AssetArchive<'_>,
        nivel: u8,
        modelo: u8,
        pos: Vec3f,
        face_angle: rm64_math::Vec3s,
        escala_3d: [f32; 3],
        anim_state: u8,
        billboard: bool,
        lista: &mut DrawList,
    ) -> usize {
        if modelo == MODEL_NONE && nivel != MARIO_POSE_LEVEL {
            return 0;
        }
        let Some(piezas) = archive.model(nivel, modelo) else {
            return 0;
        };

        let mut rotacion = if face_angle.x == 0 && face_angle.z == 0 {
            Mat4::from_rotation_y(face_angle.y)
        } else {
            Mat4::rotate_zxy_and_translate(Vec3f::ZERO, face_angle)
        };
        let [sx, sy, sz] = escala_3d;
        if (sx - 1.0).abs() > 1e-4 || (sy - 1.0).abs() > 1e-4 || (sz - 1.0).abs() > 1e-4 {
            rotacion = rotacion.scale_vec3f(Vec3f::new(sx, sy, sz));
        }
        let sitio = Mat4::from_translation(pos.x, pos.y, pos.z);
        let has_matching_branch = anim_state != 0
            && anim_state != ModelPart::SIN_RAMA
            && piezas.iter().any(|p| p.branch == anim_state);
        let active_branch = if has_matching_branch { anim_state } else { 0 };

        let mut n = 0;
        for pieza in piezas {
            if pieza.part_flags & ModelPart::PART_LOD_FAR != 0 {
                continue;
            }
            if pieza.branch != ModelPart::SIN_RAMA && pieza.branch != active_branch {
                continue;
            }

            let es_billboard = billboard || (pieza.part_flags & ModelPart::PART_BILLBOARD != 0);
            let mut flags = if es_billboard {
                draw_flags::BILLBOARD
            } else {
                0
            };
            if pieza.part_flags & ModelPart::PART_SHADOW_DECAL != 0 {
                flags |= draw_flags::SHADOW_DECAL;
            }

            lista.push(DrawCmd {
                transform: Self::transformada(pieza, &rotacion, &sitio).0,
                mesh: MeshRef(pieza.mesh),
                material: MaterialRef(0),
                room: 0,
                layer: capa(pieza.layer),
                flags,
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
        // Q8.8 (`256 = 1.0`) combinado con Q2.14 (`16384 = 1.0`) en una sola constante de escala.
        let s = (f32::from(pieza.scale_q8) / 256.0) / f32::from(ModelPart::ROT_Q14_ONE);
        let mut local = Mat4::IDENTITY;
        for (fila_l, fila_r) in local.0.iter_mut().take(3).zip(pieza.rot_q14.iter()) {
            for (celda_l, &q) in fila_l.iter_mut().take(3).zip(fila_r.iter()) {
                *celda_l = f32::from(q) * s;
            }
        }
        local.0[3][0] = f32::from(pieza.offset[0]);
        local.0[3][1] = f32::from(pieza.offset[1]);
        local.0[3][2] = f32::from(pieza.offset[2]);

        local.mul_affine(rotacion).mul_affine(sitio)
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
            ..ModelPart::default()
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
            ..ModelPart::default()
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

    /// **`MODEL_NONE` (`0x00`) es un objeto invisible (warps, triggers, spawners) y nunca emite
    /// geometría en niveles de juego.**
    #[test]
    fn model_none_nunca_emite_geometria_de_objeto() {
        let bytes = [0_u8; 64];
        if let Some(ar) = AssetArchive::parse(&bytes) {
            let mut lista = DrawList::new();
            assert_eq!(
                FrameDrawListBuilder::push_model(&ar, 9, MODEL_NONE, Vec3f::ZERO, 0, &mut lista),
                0
            );
        }
        assert_eq!(MODEL_NONE, 0);
    }
}
