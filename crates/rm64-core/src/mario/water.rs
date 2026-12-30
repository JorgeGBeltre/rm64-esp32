//! Acciones bajo el agua: nado, flotabilidad y paso acuático.
//!
//! Reimplementación del comportamiento de `game/mario_actions_submerged.c`. Ver ADR-002.
//!
//! # El agua no reutiliza nada de tierra ni de aire
//!
//! Tiene su propio paso —[`perform_water_step`]—, su propio modelo de velocidad y su propia
//! orientación. Y sobre todo: **aquí Mario tiene inclinación**. En tierra y en el aire solo
//! importa el rumbo; nadando, el cabeceo decide hacia dónde va, así que la velocidad se
//! descompone en tres ejes en vez de dos.
//!
//! # La flotabilidad no es una constante
//!
//! Vale `+1.25` cerca de la superficie, `-2` quieto en el fondo, y `-18` con la gorra
//! metálica. Es lo que hace que Mario emerja solo al acercarse arriba y se hunda al parar —
//! dos comportamientos opuestos del mismo número.

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use super::moving::approach_s32;
use rm64_math::{coss, sins};

/// Cuánto por debajo de la superficie se considera que Mario está sumergido.
///
/// Cien unidades, y **entero en la referencia**: se resta un literal `100` a un flotante. Es
/// el mismo número en tres sitios que comparan distinto —la zambullida con `<`, la aparición
/// con `<=`— y por eso vive aquí una sola vez.
pub const PLUNGE_DEPTH: f32 = 100.0;

/// A cuánto bajo la superficie se considera que Mario está **mojado**.
///
/// Diez unidades, contra las cien de [`PLUNGE_DEPTH`]. Los dos umbrales son distintos en la
/// referencia y a propósito: hay una franja de noventa unidades justo bajo la superficie donde
/// Mario está dentro del agua pero todavía no ha pasado a nadar.
pub const IN_WATER_DEPTH: f32 = 10.0;

/// A cuanto de la superficie Mario levanta ondas nadando.
///
/// Ciento treinta unidades. Es un **cuarto** umbral de agua, distinto de los diez de «mojado»,
/// los cien de «nadando» y los ciento sesenta de las burbujas. Ninguno se deduce de otro y los
/// cuatro salen de la referencia.
pub const SURFACE_PARTICLE_DEPTH: f32 = 130.0;

/// Identificadores de acción acuática, verificados contra `include/sm64.h`.
pub mod ids {
    /// Flotar quieto. `include/sm64.h:303`.
    pub const WATER_IDLE: u32 = 0x3800_22C0;
    /// Final de una acción acuática. `include/sm64.h:305`.
    pub const WATER_ACTION_END: u32 = 0x3000_22C2;
    /// Ahogándose. `include/sm64.h:307`.
    pub const DROWNING: u32 = 0x3000_32C4;
    /// Retroceso hacia atrás en el agua. `include/sm64.h:308`.
    pub const BACKWARD_WATER_KB: u32 = 0x3002_22C5;
    /// Retroceso hacia adelante en el agua. `include/sm64.h:309`.
    pub const FORWARD_WATER_KB: u32 = 0x3002_22C6;
    /// Muerte en el agua. `include/sm64.h:310`.
    pub const WATER_DEATH: u32 = 0x3000_32C7;
    /// Electrocutado en el agua. `include/sm64.h:311`.
    pub const WATER_SHOCKED: u32 = 0x3002_22C8;
    /// Brazada. `include/sm64.h:312`.
    pub const BREASTSTROKE: u32 = 0x3000_24D0;
    /// Final de la brazada. `include/sm64.h:313`.
    pub const SWIMMING_END: u32 = 0x3000_24D1;
    /// Pataleo. `include/sm64.h:314`.
    pub const FLUTTER_KICK: u32 = 0x3000_24D2;
    /// Puñetazo bajo el agua. `include/sm64.h:320`.
    pub const WATER_PUNCH: u32 = 0x3000_24E1;
    /// Zambullida desde fuera. `include/sm64.h:321`.
    pub const WATER_PLUNGE: u32 = 0x3000_22E2;
    /// Atrapado en un remolino. `include/sm64.h:322`.
    pub const CAUGHT_IN_WHIRLPOOL: u32 = 0x3002_22E3;
    /// Salir del agua de un salto. `include/sm64.h:264`.
    pub const WATER_JUMP: u32 = 0x0100_0889;
    /// Caer con la gorra metálica dentro del agua. `include/sm64.h:327`.
    pub const METAL_WATER_FALLING: u32 = 0x0000_42F4;
}

/// Banderas de acción que la lógica acuática consulta. `include/sm64.h:149-157`.
pub mod action_flags {
    /// La acción no mueve a Mario por sí sola.
    pub const STATIONARY: u32 = 1 << 9;
    /// La acción mueve a Mario.
    pub const MOVING: u32 = 1 << 10;
    /// La acción nada.
    pub const SWIMMING: u32 = 1 << 13;
    /// La acción es de gorra metálica en agua.
    pub const METAL_WATER: u32 = 1 << 14;
    /// Mario es invulnerable durante la acción.
    pub const INVULNERABLE: u32 = 1 << 17;
}

/// Cuánto por debajo del nivel del agua está el techo nadable.
///
/// Mario no puede subir más allá de esto: es la "superficie" desde dentro. Aparece en los
/// dos sitios que deciden si está cerca de arriba y en el recorte del paso.
pub const SURFACE_DEPTH: f32 = 80.0;
/// Distancia a la superficie por debajo de la cual Mario flota hacia arriba.
pub const NEAR_SURFACE_RANGE: f32 = 400.0;
/// Flotabilidad cerca de la superficie: empuja hacia arriba.
pub const BUOYANCY_NEAR_SURFACE: f32 = 1.25;
/// Flotabilidad quieto en el fondo: se hunde despacio.
pub const BUOYANCY_STATIONARY: f32 = -2.0;
/// Flotabilidad con la gorra metálica: se hunde como una piedra.
pub const BUOYANCY_METAL: f32 = -18.0;
/// Flotabilidad con la gorra metálica siendo invulnerable.
pub const BUOYANCY_METAL_INVULNERABLE: f32 = -2.0;
/// Velocidad máxima nadando.
pub const MAX_SWIM_SPEED: f32 = 28.0;
/// Velocidad mínima que se considera nadar de verdad.
pub const MIN_SWIM_SPEED: f32 = 16.0;
/// Fuerza mínima de brazada.
pub const MIN_SWIM_STRENGTH: i16 = 160;
/// Hueco vertical que Mario necesita para caber en el agua.
pub const WATER_CLEARANCE: f32 = 160.0;
/// Radio y altura de la sonda de paredes bajo el agua.
pub const WATER_WALL_OFFSET: f32 = 10.0;
/// Radio de la sonda de paredes bajo el agua.
pub const WATER_WALL_RADIUS: f32 = 110.0;
/// Velocidad vertical al salir del agua de un salto.
pub const WATER_JUMP_VEL_Y: f32 = 62.0;
/// Cabeceo mínimo para poder saltar fuera del agua.
pub const WATER_JUMP_MIN_STICK_Y: f32 = -60.0;

/// Fuerza máxima que puede alcanzar la brazada encadenando bien el ritmo.
pub const MAX_SWIM_STRENGTH: i16 = 280;
/// Cuánto sube la fuerza por cada brazada bien encadenada.
pub const SWIM_STRENGTH_GAIN: i16 = 10;
/// Frame de la brazada en el que termina y pasa a pataleo.
pub const BREASTSTROKE_END: u16 = 14;
/// Antes de este frame, la brazada acelera despacio.
pub const BREASTSTROKE_SLOW_UNTIL: u16 = 6;
/// A partir de este frame, la brazada acelera de golpe.
pub const BREASTSTROKE_KICK_AT: u16 = 9;
/// Primer frame en el que se admite encadenar la siguiente brazada.
pub const BREASTSTROKE_CHAIN_FROM: u16 = 2;
/// Frame en el que termina el final de la brazada.
pub const SWIMMING_END_FRAMES: u16 = 15;
/// Frame a partir del cual el final de la brazada admite encadenar.
pub const SWIMMING_END_CHAIN_AT: u16 = 7;
/// Aceleración lenta de la brazada.
pub const BREASTSTROKE_SLOW_ACCEL: f32 = 0.5;
/// Aceleración fuerte de la brazada.
pub const BREASTSTROKE_KICK_ACCEL: f32 = 1.5;
/// Frenado durante el final de la brazada.
pub const SWIMMING_END_DECEL: f32 = 0.25;
/// Velocidad de crucero del pataleo.
pub const FLUTTER_TARGET_SPEED: f32 = 12.0;
/// Frames que puede durar una zambullida antes de rendirse.
pub const PLUNGE_MAX_FRAMES: u16 = 20;

/// La fuerza de la brazada.
///
/// # Es estado que sobrevive a la acción
///
/// En la referencia es una variable estática que **persiste entre acciones**: la brazada, su
/// final y el pataleo se la van pasando. Encadenar bien el ritmo la sube de diez en diez
/// hasta 280; fallarlo la devuelve al mínimo.
///
/// Ese es el mecanismo de «nadar rápido» del juego, y no se deduce de ninguna acción por
/// separado — solo existe mirando las tres a la vez. Por eso vive aquí y no dentro de una.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwimStrength(pub i16);

impl Default for SwimStrength {
    fn default() -> Self {
        Self(MIN_SWIM_STRENGTH)
    }
}

impl SwimStrength {
    /// Sube la fuerza una muesca, sin pasar del tope.
    ///
    /// La comprobación es **estricta contra el tope**: desde 270 sube a 280, y desde 280 ya
    /// no sube. No se recorta después, se comprueba antes.
    pub fn reward(&mut self) {
        if self.0 < MAX_SWIM_STRENGTH {
            self.0 += SWIM_STRENGTH_GAIN;
        }
    }

    /// Devuelve la fuerza al mínimo.
    pub fn reset(&mut self) {
        self.0 = MIN_SWIM_STRENGTH;
    }

    /// Umbral de deceleración que esta fuerza impone al modelo de velocidad.
    ///
    /// Es la fuerza entre diez. Cuanto más fuerte la brazada, más velocidad puede sostener
    /// Mario antes de empezar a perderla.
    #[must_use]
    pub fn decel_threshold(self) -> f32 {
        f32::from(self.0) / 10.0
    }
}

/// Estado de Mario que la lógica acuática lee y escribe.
#[derive(Clone, Copy, Debug, Default)]
pub struct SwimState {
    /// Velocidad hacia adelante.
    pub forward_vel: f32,
    /// Velocidad en los tres ejes.
    pub vel: (f32, f32, f32),
    /// Cabeceo. **Aquí sí importa**: decide hacia dónde va Mario.
    pub pitch: i16,
    /// Rumbo.
    pub yaw: i16,
    /// Alabeo. Se deriva de la velocidad angular, no se controla.
    pub roll: i16,
    /// Velocidad angular de cabeceo.
    pub angle_vel_pitch: i16,
    /// Velocidad angular de rumbo.
    pub angle_vel_yaw: i16,
}

/// Si Mario nada lo bastante cerca de la superficie como para flotar hacia arriba.
///
/// Equivalente a `swimming_near_surface`. Con la gorra metálica es siempre falso: el metal
/// no flota por cerca que esté de arriba.
#[must_use]
pub fn swimming_near_surface(water_level: f32, pos_y: f32, metal_cap: bool) -> bool {
    if metal_cap {
        return false;
    }
    (water_level - SURFACE_DEPTH) - pos_y < NEAR_SURFACE_RANGE
}

/// Flotabilidad de Mario ahora mismo.
///
/// Equivalente a `get_buoyancy`. **Cambia de signo según dónde esté y qué haga**: sube cerca
/// de la superficie, se hunde quieto en el fondo, y con la gorra metálica se hunde nueve
/// veces más rápido salvo mientras es invulnerable.
///
/// El caso que queda en cero —nadando lejos de la superficie— es el que hace que una brazada
/// mantenga la profundidad en vez de subir o bajar sola.
#[must_use]
pub fn get_buoyancy(action: u32, water_level: f32, pos_y: f32, metal_cap: bool) -> f32 {
    if metal_cap {
        if action & action_flags::INVULNERABLE != 0 {
            BUOYANCY_METAL_INVULNERABLE
        } else {
            BUOYANCY_METAL
        }
    } else if swimming_near_surface(water_level, pos_y, metal_cap) {
        BUOYANCY_NEAR_SURFACE
    } else if action & action_flags::MOVING == 0 {
        BUOYANCY_STATIONARY
    } else {
        0.0
    }
}

/// Frena a Mario cuando no está nadando activamente.
///
/// Equivalente a `stationary_slow_down`.
///
/// La velocidad vertical se acerca a la flotabilidad **más rápido subiendo que bajando**
/// (2 contra 1). No es simétrico a propósito: emerger es más ágil que hundirse.
pub fn stationary_slow_down(st: &mut SwimState, buoyancy: f32) {
    st.angle_vel_pitch = 0;
    st.angle_vel_yaw = 0;

    st.forward_vel = super::airborne::approach_f32(st.forward_vel, 0.0, 1.0, 1.0);
    st.vel.1 = super::airborne::approach_f32(st.vel.1, buoyancy, 2.0, 1.0);

    st.pitch = approach_s32(i32::from(st.pitch), 0, 0x200, 0x200) as i16;
    st.roll = approach_s32(i32::from(st.roll), 0, 0x100, 0x100) as i16;

    st.vel.0 = st.forward_vel * coss(st.pitch) * sins(st.yaw);
    st.vel.2 = st.forward_vel * coss(st.pitch) * coss(st.yaw);
}

/// Modelo de velocidad nadando.
///
/// Equivalente a `update_swimming_speed`.
///
/// # La velocidad se reparte en tres ejes
///
/// A diferencia de tierra y aire, aquí el cabeceo entra en el reparto: `coss(pitch)` escala
/// las dos componentes horizontales y `sins(pitch)` alimenta la vertical. Nadar mirando
/// hacia arriba sube de verdad, no solo cambia la pose.
///
/// La flotabilidad se **suma** a la componente vertical, así que una brazada cerca de la
/// superficie sube más que la misma brazada en el fondo.
pub fn update_swimming_speed(st: &mut SwimState, action: u32, buoyancy: f32, decel_threshold: f32) {
    // Las acciones que no nadan pierden velocidad rápido.
    if action & action_flags::STATIONARY != 0 {
        st.forward_vel -= 2.0;
    }

    // Suelo en cero —bajo el agua no se nada hacia atrás— y tope en la velocidad máxima.
    st.forward_vel = st.forward_vel.clamp(0.0, MAX_SWIM_SPEED);
    // Por encima del umbral de la brazada, se pierde velocidad poco a poco: es lo que
    // obliga a seguir dando brazadas para mantener el ritmo.
    if st.forward_vel > decel_threshold {
        st.forward_vel -= 0.5;
    }

    st.vel.0 = st.forward_vel * coss(st.pitch) * sins(st.yaw);
    st.vel.1 = st.forward_vel * sins(st.pitch) + buoyancy;
    st.vel.2 = st.forward_vel * coss(st.pitch) * coss(st.yaw);
}

/// Actualiza el rumbo y el alabeo nadando.
///
/// Equivalente a `update_swimming_yaw`.
///
/// # Cambiar de sentido cuesta más que acelerar
///
/// Girando ya en un sentido y pidiendo el contrario, la velocidad angular se corrige de
/// golpe en pasos de `0x40` hasta cruzar el cero. Y cuando ya va en el sentido pedido, las
/// tasas de subida y bajada **están cruzadas** entre los dos lados: `0x10`/`0x20` a la
/// derecha y `0x20`/`0x10` a la izquierda. La asimetría es del original.
///
/// El alabeo no se controla: sale de la velocidad angular multiplicada por ocho, y por eso
/// Mario se escora al girar.
pub fn update_swimming_yaw(st: &mut SwimState, stick_x: f32) {
    let objetivo = -((10.0 * stick_x) as i16);

    if objetivo > 0 {
        if st.angle_vel_yaw < 0 {
            st.angle_vel_yaw += 0x40;
            if st.angle_vel_yaw > 0x10 {
                st.angle_vel_yaw = 0x10;
            }
        } else {
            st.angle_vel_yaw =
                approach_s32(i32::from(st.angle_vel_yaw), i32::from(objetivo), 0x10, 0x20) as i16;
        }
    } else if objetivo < 0 {
        if st.angle_vel_yaw > 0 {
            st.angle_vel_yaw -= 0x40;
            if st.angle_vel_yaw < -0x10 {
                st.angle_vel_yaw = -0x10;
            }
        } else {
            st.angle_vel_yaw =
                approach_s32(i32::from(st.angle_vel_yaw), i32::from(objetivo), 0x20, 0x10) as i16;
        }
    } else {
        st.angle_vel_yaw = approach_s32(i32::from(st.angle_vel_yaw), 0, 0x40, 0x40) as i16;
    }

    st.yaw = st.yaw.wrapping_add(st.angle_vel_yaw);
    st.roll = st.angle_vel_yaw.wrapping_mul(-8);
}

/// Actualiza el cabeceo nadando.
///
/// Equivalente a `update_swimming_pitch`.
///
/// **Enderezarse cuesta el doble que encorvarse**: mirando hacia abajo el cabeceo cambia a
/// `0x100` por frame, y mirando hacia arriba a `0x200`. Es lo que hace que salir de un
/// picado se sienta más lento que entrar en él.
pub fn update_swimming_pitch(st: &mut SwimState, stick_y: f32) {
    let objetivo = -((252.0 * stick_y) as i16);

    let velocidad: i16 = if st.pitch < 0 { 0x100 } else { 0x200 };

    if st.pitch < objetivo {
        st.pitch += velocidad;
        if st.pitch > objetivo {
            st.pitch = objetivo;
        }
    } else if st.pitch > objetivo {
        st.pitch -= velocidad;
        if st.pitch < objetivo {
            st.pitch = objetivo;
        }
    }
}

/// Resultado de un paso acuático.
///
/// **Los valores son los de la referencia y eso importa.** `act_metal_water_falling`
/// comprueba el resultado con un `AND` de bits contra el valor de «tocó el fondo», no con una
/// igualdad. Como «cancelado» vale 3 y «tocó el fondo» vale 1, el `AND` atrapa los dos —y la
/// propia referencia lo anota en un comentario, así que es deliberado.
///
/// Con un `enum` sin discriminantes fijos esa comprobación no se podría reproducir. Ver
/// [`WaterStep::lands_metal`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum WaterStep {
    /// Sin incidencias.
    None = 0,
    /// Tocó el fondo.
    HitFloor = 1,
    /// Tocó el techo.
    HitCeiling = 2,
    /// El paso no se pudo dar: no cabe o no hay suelo.
    Cancelled = 3,
    /// Chocó con una pared.
    HitWall = 4,
}

impl WaterStep {
    /// Si este resultado hace aterrizar a una caída con gorra metálica.
    ///
    /// Equivalente a `stepResult & WATER_STEP_HIT_FLOOR`. Es verdadero para «tocó el fondo»
    /// **y para «cancelado»**, porque el `AND` de bits no distingue el 1 del 3.
    ///
    /// El efecto: un paso que no cabe deja a Mario aterrizando igual que si hubiera tocado
    /// suelo. Escribirlo como igualdad lo dejaría atascado en el aire.
    #[must_use]
    pub const fn lands_metal(self) -> bool {
        (self as u32) & (WaterStep::HitFloor as u32) != 0
    }
}

/// Estado que el paso acuático lee y escribe.
#[derive(Clone, Copy, Debug, Default)]
pub struct WaterStepState {
    /// Posición.
    pub pos: rm64_math::Vec3f,
    /// Velocidad.
    pub vel: rm64_math::Vec3f,
    /// Suelo bajo Mario.
    pub floor: Option<crate::collision::SurfaceRef>,
    /// Altura del suelo.
    pub floor_height: f32,
}

/// Un paso bajo el agua.
///
/// Equivalente a `perform_water_step` más `perform_water_full_step`.
///
/// # No hay cuartos de paso
///
/// A diferencia de tierra y aire, el movimiento acuático se aplica **de una vez**. Mario se
/// mueve despacio bajo el agua, así que el original no se molesta en subdividir — y eso
/// significa que la protección contra atravesar geometría fina que dan los cuartos de paso
/// aquí no existe.
///
/// # El desplome contra el techo
///
/// Si el destino no tiene hueco suficiente pero el hueco entre suelo y techo sí lo tiene,
/// Mario es **teletransportado** a ras de techo en lugar de quedarse donde estaba. La
/// referencia lo marca como *water ceiling downwarp*. Se conserva.
pub fn perform_water_step(
    st: &mut WaterStepState,
    grid: &crate::collision::SpatialCollisionGrid,
    water_level: f32,
) -> WaterStep {
    let mut step = st.vel;
    // `apply_water_current` (`mario_actions_submerged.c:123-129`): cada triángulo
    // `SURFACE_FLOWING_WATER` codifica en `force` el rumbo (`force << 8`) y el índice de velocidad
    // (`sWaterCurrentSpeeds = { 28, 12, 8, 4 }` en `(force >> 8) & 3`), empujando incluso en cauces planos.
    if let Some(surf) = st.floor.and_then(|r| grid.surface(r)) {
        if surf.surface_type == crate::collision::SurfaceType::FLOWING_WATER {
            const WATER_CURRENT_SPEEDS: [f32; 4] = [28.0, 12.0, 8.0, 4.0];
            let current_angle = (surf.force << 8) as i16;
            let current_speed = WATER_CURRENT_SPEEDS[((surf.force >> 8) & 3) as usize];
            step.x += current_speed * sins(current_angle);
            step.z += current_speed * coss(current_angle);
        }
    }
    let mut next = st.pos + step;

    // Tope en la superficie: no se puede nadar por encima de ella.
    let (y, tope) = clamp_to_surface(next.y, water_level);
    next.y = y;
    if tope {
        st.vel.y = 0.0;
    }

    let paredes = grid.find_wall_collisions(next, WATER_WALL_OFFSET, WATER_WALL_RADIUS);
    let next = paredes.pos;
    let hay_pared = paredes.num_walls > 0;

    let Some(suelo) = grid.find_floor(next) else {
        // Sin suelo el paso no se da. Igual que fuera del agua, es la guarda que permite al
        // resto del código dar por hecho que hay suelo.
        return WaterStep::Cancelled;
    };
    let floor_height = suelo.height;

    let ceil_height = grid
        .find_ceil(next)
        .map_or(super::step::CELL_HEIGHT_LIMIT, |c| c.height);

    if next.y >= floor_height {
        if ceil_height - next.y >= WATER_CLEARANCE {
            st.pos = next;
            st.floor = Some(suelo.surface);
            st.floor_height = floor_height;
            return if hay_pared {
                WaterStep::HitWall
            } else {
                WaterStep::None
            };
        }

        if ceil_height - floor_height < WATER_CLEARANCE {
            return WaterStep::Cancelled;
        }

        // Desplome contra el techo: se coloca a ras en vez de quedarse donde estaba.
        st.pos = rm64_math::Vec3f::new(next.x, ceil_height - WATER_CLEARANCE, next.z);
        st.floor = Some(suelo.surface);
        st.floor_height = floor_height;
        WaterStep::HitCeiling
    } else {
        if ceil_height - floor_height < WATER_CLEARANCE {
            return WaterStep::Cancelled;
        }

        st.pos = rm64_math::Vec3f::new(next.x, floor_height, next.z);
        st.floor = Some(suelo.surface);
        st.floor_height = floor_height;
        WaterStep::HitFloor
    }
}

/// Equivalente exacto a `find_floor_slope` (`src/game/mario.c:689-711`).
#[must_use]
pub fn find_floor_slope(
    pos: rm64_math::Vec3f,
    face_yaw: i16,
    yaw_offset: i16,
    grid: &crate::collision::SpatialCollisionGrid,
) -> i16 {
    let yaw = face_yaw.wrapping_add(yaw_offset);
    let x = sins(yaw) * 5.0;
    let z = coss(yaw) * 5.0;
    let forward_y = grid
        .find_floor(rm64_math::Vec3f::new(pos.x + x, pos.y + 100.0, pos.z + z))
        .map_or(-11_000.0, |f| f.height);
    let backward_y = grid
        .find_floor(rm64_math::Vec3f::new(pos.x - x, pos.y + 100.0, pos.z - z))
        .map_or(-11_000.0, |f| f.height);
    let fwd_delta = forward_y - pos.y;
    let bwd_delta = pos.y - backward_y;
    if fwd_delta * fwd_delta < bwd_delta * bwd_delta {
        rm64_math::atan2s(5.0, fwd_delta)
    } else {
        rm64_math::atan2s(5.0, bwd_delta)
    }
}

/// Corrige el cabeceo según con qué chocó el paso.
///
/// Equivalente a la parte de `common_swimming_step` que reacciona al resultado.
///
/// Chocar con una pared **solo corrige si el stick está en reposo**: pidiendo cabeceo a
/// mano, Mario obedece al jugador y se queda contra la pared.
pub fn adjust_pitch_after_step(
    st: &mut SwimState,
    paso: WaterStep,
    floor_pitch: i16,
    stick_y: f32,
) {
    match paso {
        WaterStep::HitFloor => {
            // Tocar el fondo endereza a Mario hasta la inclinación del suelo, no más.
            if st.pitch < floor_pitch {
                st.pitch = floor_pitch;
            }
        }
        WaterStep::HitCeiling => {
            if st.pitch > -0x3000 {
                st.pitch -= 0x100;
            }
        }
        WaterStep::HitWall => {
            if stick_y == 0.0 {
                // Contra la pared, Mario se escurre hacia arriba o hacia abajo según hacia
                // dónde mirara ya. Nunca se queda de frente.
                if st.pitch > 0 {
                    st.pitch += 0x200;
                    if st.pitch > 0x3F00 {
                        st.pitch = 0x3F00;
                    }
                } else {
                    st.pitch -= 0x200;
                    if st.pitch < -0x3F00 {
                        st.pitch = -0x3F00;
                    }
                }
            }
        }
        WaterStep::None | WaterStep::Cancelled => {}
    }
}

/// Animaciones de las acciones acuáticas, verificadas contra la referencia.
pub mod anims {
    /// Ahogarse, primera parte. `0xA5`.
    pub const DROWNING_PART1: u16 = 0xA5;
    /// Ahogarse, segunda parte. `0xA6`.
    pub const DROWNING_PART2: u16 = 0xA6;
    /// Brazada, primera parte. `0xAA`.
    pub const SWIM_PART1: u16 = 0xAA;
    /// Brazada, segunda parte. `0xAB`.
    pub const SWIM_PART2: u16 = 0xAB;
    /// Pataleo. `0xAC`.
    pub const FLUTTERKICK: u16 = 0xAC;
    /// Final de acción acuática. `0xAD`.
    pub const WATER_ACTION_END: u16 = 0xAD;
    /// Flotar quieto. `0xB2`.
    pub const WATER_IDLE: u16 = 0xB2;
}

/// Qué hacer tras evaluar una acción acuática.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterOutcome {
    /// Sigue en la acción actual.
    Continue,
    /// Pasar a otra acción.
    To(u32),
    /// Pasar a la brazada **encadenada**, sin reiniciar la fuerza.
    ChainStroke,
}

/// Cancelaciones comunes a las acciones acuáticas de reposo.
///
/// Equivalente a la cabecera de `act_water_idle` y `act_water_action_end`, que es la misma.
/// El orden es el de la referencia: B antes que A, así que pulsando los dos gana el puñetazo.
#[must_use]
pub fn check_water_idle_cancels(input: u16, metal_cap: bool) -> WaterOutcome {
    use super::stationary::input_flags as f;

    if metal_cap {
        return WaterOutcome::To(ids::METAL_WATER_FALLING);
    }
    if input & f::B_PRESSED != 0 {
        return WaterOutcome::To(ids::WATER_PUNCH);
    }
    if input & f::A_PRESSED != 0 {
        return WaterOutcome::To(ids::BREASTSTROKE);
    }
    WaterOutcome::Continue
}

/// Estado del ritmo de la brazada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StrokeState {
    /// Frames que lleva la acción actual.
    pub timer: u16,
    /// Si se ha pedido encadenar la siguiente brazada.
    pub chain_requested: bool,
}

/// Un frame de brazada.
///
/// Equivalente a `act_breaststroke`.
///
/// # El ritmo del nado
///
/// Es lo que hace que nadar bien sea más rápido que aporrear el botón. La brazada dura
/// catorce frames, pero:
///
/// - **Entre el frame 2 y el 5**, pulsar A apunta el encadenado.
/// - **En el frame 9**, si estaba apuntado, la brazada **se reinicia desde el principio** en
///   vez de seguir. El temporizador vuelve a uno y la animación al frame cero.
///
/// Así que la ventana útil son cuatro frames, y acertarla da un ciclo de nueve frames en vez
/// de catorce. Fallarla devuelve la fuerza al mínimo.
///
/// La aceleración cambia a mitad: `0.5` por frame hasta el 5, y `1.5` desde el 9 — que es
/// justo cuando llega la patada de la animación.
pub fn breaststroke(
    st: &mut StrokeState,
    strength: &mut SwimStrength,
    forward_vel: &mut f32,
    input: u16,
    metal_cap: bool,
) -> WaterOutcome {
    use super::stationary::input_flags as f;

    if metal_cap {
        return WaterOutcome::To(ids::METAL_WATER_FALLING);
    }
    if input & f::B_PRESSED != 0 {
        return WaterOutcome::To(ids::WATER_PUNCH);
    }

    st.timer += 1;
    if st.timer >= BREASTSTROKE_END {
        return WaterOutcome::To(ids::FLUTTER_KICK);
    }

    if st.timer < BREASTSTROKE_SLOW_UNTIL {
        *forward_vel += BREASTSTROKE_SLOW_ACCEL;
    }
    if st.timer >= BREASTSTROKE_KICK_AT {
        *forward_vel += BREASTSTROKE_KICK_ACCEL;
    }

    if st.timer >= BREASTSTROKE_CHAIN_FROM {
        if st.timer < BREASTSTROKE_SLOW_UNTIL && input & f::A_PRESSED != 0 {
            st.chain_requested = true;
        }

        if st.timer == BREASTSTROKE_KICK_AT && st.chain_requested {
            // Reinicio en caliente: la brazada vuelve a empezar sin pasar por otra acción.
            st.chain_requested = false;
            st.timer = 1;
            strength.reset();
            return WaterOutcome::ChainStroke;
        }
    }

    WaterOutcome::Continue
}

/// Un frame del final de la brazada.
///
/// Equivalente a `act_swimming_end`.
///
/// **Aquí es donde se gana fuerza.** Manteniendo A a partir del frame 7, la siguiente brazada
/// sale con diez puntos más de fuerza — y ese es el único sitio del juego donde sube. Soltar
/// A la devuelve al mínimo.
pub fn swimming_end(
    st: &mut StrokeState,
    strength: &mut SwimStrength,
    forward_vel: &mut f32,
    input: u16,
    a_down: bool,
    metal_cap: bool,
) -> WaterOutcome {
    use super::stationary::input_flags as f;

    if metal_cap {
        return WaterOutcome::To(ids::METAL_WATER_FALLING);
    }
    if input & f::B_PRESSED != 0 {
        return WaterOutcome::To(ids::WATER_PUNCH);
    }

    if st.timer >= SWIMMING_END_FRAMES {
        return WaterOutcome::To(ids::WATER_ACTION_END);
    }

    if a_down && st.timer >= SWIMMING_END_CHAIN_AT {
        // La recompensa solo se cobra en el frame exacto, no en todos los siguientes.
        if st.timer == SWIMMING_END_CHAIN_AT {
            strength.reward();
        }
        return WaterOutcome::ChainStroke;
    }

    if st.timer >= SWIMMING_END_CHAIN_AT {
        strength.reset();
    }

    st.timer += 1;
    *forward_vel -= SWIMMING_END_DECEL;

    WaterOutcome::Continue
}

/// Un frame de pataleo.
///
/// Equivalente a `act_flutter_kick`.
///
/// El pataleo mantiene una velocidad de crucero y **no gana fuerza**: es lo que pasa cuando
/// se deja el botón pulsado sin ritmo. Soltar A da la última recompensa y pasa al final de
/// la brazada.
pub fn flutter_kick(
    st: &mut StrokeState,
    strength: &mut SwimStrength,
    forward_vel: &mut f32,
    input: u16,
    a_down: bool,
    metal_cap: bool,
) -> WaterOutcome {
    use super::stationary::input_flags as f;

    if metal_cap {
        return WaterOutcome::To(ids::METAL_WATER_FALLING);
    }
    if input & f::B_PRESSED != 0 {
        return WaterOutcome::To(ids::WATER_PUNCH);
    }

    if !a_down {
        // Solo el primer frame del pataleo cobra recompensa: entrar y salir de inmediato no
        // permite acumular.
        if st.timer == 0 {
            strength.reward();
        }
        return WaterOutcome::To(ids::SWIMMING_END);
    }

    *forward_vel = super::airborne::approach_f32(*forward_vel, FLUTTER_TARGET_SPEED, 0.1, 0.15);
    st.timer = 1;
    strength.reset();

    WaterOutcome::Continue
}

/// A dónde va una zambullida al terminar.
///
/// Equivalente al `switch` final de `act_water_plunge`. La referencia lo resuelve con una
/// máscara de bits construida a mano; aquí se expresan las dos preguntas que la componen.
#[must_use]
pub fn plunge_exit(holding: bool, diving_or_a_down: bool, metal_cap: bool) -> u32 {
    if metal_cap {
        return ids::METAL_WATER_FALLING;
    }
    if diving_or_a_down {
        // Entrando de cabeza o con A, Mario sigue nadando sin frenar.
        return ids::FLUTTER_KICK;
    }
    let _ = holding;
    ids::WATER_ACTION_END
}

/// Si la zambullida ha terminado.
///
/// Equivalente a la condición de salida de `act_water_plunge`. Cualquiera de tres: tocar
/// fondo, haber frenado lo suficiente, o agotar el tiempo.
///
/// La velocidad de corte **depende de la profundidad**: cerca de la superficie basta con
/// dejar de bajar; en el fondo hace falta seguir bajando a menos de cinco.
#[must_use]
pub fn plunge_finished(paso: WaterStep, vel_y: f32, timer: u16, near_surface: bool) -> bool {
    let corte = if near_surface { 0.0 } else { -5.0 };
    paso == WaterStep::HitFloor || vel_y >= corte || timer > PLUNGE_MAX_FRAMES
}

/// Andar por el fondo con la gorra metálica.
///
/// # Es agua, pero se camina
///
/// Con la gorra metálica Mario se hunde y anda por el lecho, así que estas acciones usan el
/// **paso de tierra**, no el acuático — salvo la de caer, que sí es acuática. Es el único
/// sitio del juego donde los dos mundos se mezclan.
pub mod metal {
    use super::{ids, WaterStep};
    use rm64_math::{coss, sins};

    /// Identificadores de acción metálica en agua, verificados contra `include/sm64.h`.
    pub mod act {
        /// De pie en el fondo. `include/sm64.h:323`.
        pub const STANDING: u32 = 0x0800_42F0;
        /// Andando por el fondo. `include/sm64.h:325`.
        pub const WALKING: u32 = 0x0000_44F2;
        /// Cayendo dentro del agua. `include/sm64.h:327`.
        pub const FALLING: u32 = 0x0000_42F4;
        /// Aterrizaje de caída. `include/sm64.h:329`.
        pub const FALL_LAND: u32 = 0x0000_42F6;
        /// Salto dentro del agua. `include/sm64.h:331`.
        pub const JUMP: u32 = 0x0000_44F8;
        /// Aterrizaje de salto. `include/sm64.h:333`.
        pub const JUMP_LAND: u32 = 0x0000_44FA;
    }

    /// Divisor de la magnitud del stick al andar con gorra metálica.
    ///
    /// El objetivo de velocidad es la magnitud entre uno y medio, así que andar bajo el agua
    /// es más lento que en tierra aunque la aceleración sea la misma.
    pub const WALK_TARGET_DIVISOR: f32 = 1.5;
    /// Tope de velocidad andando con gorra metálica.
    ///
    /// **32, no 48.** Bajo el agua no hay pendiente que regale velocidad por encima del
    /// objetivo, así que el tope de tierra sobra.
    pub const WALK_SPEED_CAP: f32 = 32.0;
    /// Cuánto por debajo del nivel del agua está la superficie a efectos del salto metálico.
    ///
    /// **Cien, no ochenta.** Es un umbral distinto del que usa el nado, y por eso salir del
    /// agua saltando con la gorra ocurre un poco antes de lo que uno esperaría.
    pub const JUMP_SURFACE_OFFSET: f32 = 100.0;
    /// Aceleración al dirigir el salto metálico.
    pub const JUMP_ACCEL: f32 = 0.8;
    /// Giro máximo al dirigir el salto metálico.
    pub const JUMP_TURN: f32 = 512.0;
    /// Frenado del salto metálico sin stick.
    pub const JUMP_DECEL: f32 = 0.25;
    /// Velocidad por encima de la cual el salto metálico frena.
    pub const JUMP_HIGH_SPEED: f32 = 16.0;
    /// Cuánto recupera por frame el salto metálico yendo hacia atrás.
    pub const JUMP_BACKWARD_GAIN: f32 = 2.0;
    /// Giro al caer con la gorra metálica. **Doble que el del salto.**
    pub const FALL_TURN: f32 = 1024.0;

    /// Modelo de velocidad andando por el fondo.
    ///
    /// Equivalente a `update_metal_water_walking_speed`. Tiene **la misma forma** que andar
    /// en tierra —aceleración que se apaga sola, giro con tope de `0x800`— pero con el
    /// objetivo dividido y el tope más bajo.
    ///
    /// Devuelve `(forward_vel, face_yaw)`.
    #[must_use]
    pub fn walking_speed(
        forward_vel: f32,
        face_yaw: i16,
        intended_mag: f32,
        intended_yaw: i16,
        floor_normal_y: f32,
    ) -> (f32, i16) {
        let objetivo = intended_mag / WALK_TARGET_DIVISOR;
        let mut v = forward_vel;

        if v <= 0.0 {
            v += super::super::moving::WALK_ACCEL;
        } else if v <= objetivo {
            v += super::super::moving::WALK_ACCEL - v / super::super::moving::WALK_ACCEL_FALLOFF;
        } else if floor_normal_y >= super::super::moving::WALK_DECEL_MIN_NORMAL_Y {
            v -= super::super::moving::WALK_OVERSPEED_DECEL;
        }

        if v > WALK_SPEED_CAP {
            v = WALK_SPEED_CAP;
        }

        let delta = intended_yaw.wrapping_sub(face_yaw);
        let restante = super::super::moving::approach_s32(
            i32::from(delta),
            0,
            super::super::moving::WALK_TURN_RATE,
            super::super::moving::WALK_TURN_RATE,
        );
        (v, intended_yaw.wrapping_sub(restante as i16))
    }

    /// Modelo de velocidad del salto metálico. Devuelve si Mario sale del agua.
    ///
    /// Equivalente a `update_metal_water_jump_speed`.
    ///
    /// # Se dirige por proyección, no girando
    ///
    /// Con el stick puesto, la velocidad gana `0.8·cos(desvío)` y el rumbo gira
    /// `0x200·sin(desvío)`. Pedir la dirección en la que ya se va acelera y no gira; pedir
    /// perpendicular gira y no acelera; pedir hacia atrás **frena**. Es un control mucho más
    /// suave que el de tierra, y no se parece a ningún otro del juego.
    #[must_use]
    pub fn jump_speed(
        forward_vel: &mut f32,
        face_yaw: &mut i16,
        pos_y: f32,
        vel_y: f32,
        water_level: f32,
        intended_yaw: i16,
        nonzero_analog: bool,
    ) -> bool {
        // Subiendo y por encima de la superficie: se sale del agua.
        if vel_y > 0.0 && pos_y > water_level - JUMP_SURFACE_OFFSET {
            return true;
        }

        if nonzero_analog {
            let desvio = intended_yaw.wrapping_sub(*face_yaw);
            *forward_vel += JUMP_ACCEL * coss(desvio);
            // El producto se trunca al sumarlo al ángulo, que es entero.
            *face_yaw = face_yaw.wrapping_add((JUMP_TURN * sins(desvio)) as i16);
        } else {
            *forward_vel =
                super::super::airborne::approach_f32(*forward_vel, 0.0, JUMP_DECEL, JUMP_DECEL);
        }

        if *forward_vel > JUMP_HIGH_SPEED {
            *forward_vel -= 1.0;
        }
        // Yendo hacia atrás se recupera el doble de rápido de lo que se frena.
        if *forward_vel < 0.0 {
            *forward_vel += JUMP_BACKWARD_GAIN;
        }

        false
    }

    /// Giro al caer con la gorra metálica.
    ///
    /// Equivalente a la corrección de rumbo de `act_metal_water_falling`. Es **el doble** de
    /// ágil que la del salto: cayendo hay más control que subiendo.
    #[must_use]
    pub fn falling_turn(face_yaw: i16, intended_yaw: i16) -> i16 {
        let desvio = intended_yaw.wrapping_sub(face_yaw);
        face_yaw.wrapping_add((FALL_TURN * sins(desvio)) as i16)
    }

    /// A dónde va una acción metálica si Mario pierde la gorra.
    ///
    /// **Todas caen a flotar quieto**, sea cual sea la que estuviera haciendo. Perder la
    /// gorra bajo el agua interrumpe cualquier cosa.
    #[must_use]
    pub const fn without_cap() -> u32 {
        ids::WATER_IDLE
    }

    /// Si una caída metálica ha aterrizado.
    ///
    /// Delega en [`WaterStep::lands_metal`], que atrapa también el paso cancelado.
    #[must_use]
    pub const fn has_landed(paso: WaterStep) -> bool {
        paso.lands_metal()
    }
}

/// Si Mario puede salir del agua de un salto.
///
/// Equivalente a `check_water_jump`. Pide tres cosas a la vez: estar arriba del todo, mirar
/// hacia arriba, y **empujar el stick hacia abajo**. Lo último es contraintuitivo y es lo
/// que impide salirse sin querer al nadar por la superficie.
#[must_use]
pub fn check_water_jump(pos_y: f32, water_level: f32, pitch: i16, stick_y: f32) -> bool {
    // La sonda suma 1.5 antes de truncar a entero, que es lo que da el margen justo en la
    // superficie.
    let sonda = (pos_y + 1.5) as i32;
    sonda >= (water_level - SURFACE_DEPTH) as i32 && pitch >= 0 && stick_y < WATER_JUMP_MIN_STICK_Y
}

/// Recorta la posición de destino para que no pase de la superficie.
///
/// Equivalente al recorte de `perform_water_step`. Devuelve la Y recortada y si hubo tope:
/// cuando lo hay, la velocidad vertical se anula.
#[must_use]
pub fn clamp_to_surface(next_y: f32, water_level: f32) -> (f32, bool) {
    let techo = water_level - SURFACE_DEPTH;
    if next_y > techo {
        (techo, true)
    } else {
        (next_y, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los identificadores son los de la referencia.
    ///
    /// Tres de estos estaban **fabricados** en el módulo de acciones —`WATER_IDLE`,
    /// `SWIMMING_END` y `FLUTTER_KICK`— y nadie lo notó porque el grupo de acción, que es lo
    /// único que se miraba, salía bien por casualidad.
    #[test]
    fn los_identificadores_son_los_de_la_referencia() {
        assert_eq!(ids::WATER_IDLE, 0x3800_22C0);
        assert_eq!(ids::WATER_ACTION_END, 0x3000_22C2);
        assert_eq!(ids::BREASTSTROKE, 0x3000_24D0);
        assert_eq!(ids::SWIMMING_END, 0x3000_24D1);
        assert_eq!(ids::FLUTTER_KICK, 0x3000_24D2);
        assert_eq!(ids::WATER_PLUNGE, 0x3000_22E2);
        assert_eq!(ids::DROWNING, 0x3000_32C4);
    }

    /// Todas las acciones acuáticas caen en el grupo sumergido.
    #[test]
    fn las_acciones_acuaticas_estan_en_su_grupo() {
        const MASCARA: u32 = 0x0000_01C0;
        const SUMERGIDO: u32 = 3 << 6;

        for id in [
            ids::WATER_IDLE,
            ids::WATER_ACTION_END,
            ids::BREASTSTROKE,
            ids::SWIMMING_END,
            ids::FLUTTER_KICK,
            ids::WATER_PUNCH,
            ids::WATER_PLUNGE,
            ids::DROWNING,
        ] {
            assert_eq!(id & MASCARA, SUMERGIDO, "{id:#010x} fuera de su grupo");
        }
    }

    /// **La flotabilidad cambia de signo según dónde esté Mario.**
    ///
    /// Cerca de la superficie sube; quieto en el fondo baja. Es el mismo número haciendo dos
    /// cosas opuestas, y de ahí sale que Mario emerja solo y se hunda al parar.
    #[test]
    fn la_flotabilidad_cambia_de_signo() {
        let nivel = 1000.0;

        // Cerca de arriba: sube.
        let arriba = get_buoyancy(action_flags::STATIONARY, nivel, 900.0, false);
        assert_eq!(arriba, BUOYANCY_NEAR_SURFACE);
        assert!(arriba > 0.0);

        // Hondo y quieto: baja.
        let hondo = get_buoyancy(action_flags::STATIONARY, nivel, 0.0, false);
        assert_eq!(hondo, BUOYANCY_STATIONARY);
        assert!(hondo < 0.0);
    }

    /// Nadando lejos de la superficie la flotabilidad es cero.
    ///
    /// Es lo que hace que una brazada mantenga la profundidad en vez de subir o bajar sola.
    #[test]
    fn nadando_hondo_la_flotabilidad_es_cero() {
        assert_eq!(get_buoyancy(action_flags::MOVING, 1000.0, 0.0, false), 0.0);
    }

    /// **El metal no flota por cerca que esté de la superficie.**
    #[test]
    fn el_metal_no_flota() {
        let nivel = 1000.0;

        assert!(!swimming_near_surface(nivel, 900.0, true));
        assert_eq!(get_buoyancy(0, nivel, 900.0, true), BUOYANCY_METAL);

        // Salvo mientras es invulnerable, que se hunde nueve veces más despacio.
        assert_eq!(
            get_buoyancy(action_flags::INVULNERABLE, nivel, 900.0, true),
            BUOYANCY_METAL_INVULNERABLE
        );
    }

    /// **La velocidad se reparte en tres ejes usando el cabeceo.**
    ///
    /// Nadar mirando hacia arriba sube de verdad. En tierra y en aire el cabeceo no entra en
    /// el reparto; aquí sí, y es la diferencia de fondo entre los tres medios.
    #[test]
    fn el_cabeceo_entra_en_el_reparto_de_velocidad() {
        let mut recto = SwimState {
            forward_vel: 20.0,
            pitch: 0,
            ..SwimState::default()
        };
        update_swimming_speed(&mut recto, action_flags::MOVING, 0.0, 100.0);

        let mut subiendo = SwimState {
            forward_vel: 20.0,
            pitch: 0x2000, // 45° hacia arriba.
            ..SwimState::default()
        };
        update_swimming_speed(&mut subiendo, action_flags::MOVING, 0.0, 100.0);

        assert_eq!(recto.vel.1, 0.0, "recto no sube");
        assert!(
            subiendo.vel.1 > 0.0,
            "inclinado sí, quedó {}",
            subiendo.vel.1
        );
        assert!(
            subiendo.vel.2 < recto.vel.2,
            "y avanza menos en horizontal a cambio"
        );
    }

    /// La flotabilidad se suma a la velocidad vertical del nado.
    #[test]
    fn la_flotabilidad_se_suma_al_nado() {
        let mut st = SwimState {
            forward_vel: 10.0,
            ..SwimState::default()
        };
        update_swimming_speed(&mut st, action_flags::MOVING, BUOYANCY_NEAR_SURFACE, 100.0);

        assert_eq!(st.vel.1, BUOYANCY_NEAR_SURFACE);
    }

    /// La velocidad nadando tiene tope y suelo.
    #[test]
    fn la_velocidad_nadando_tiene_tope_y_suelo() {
        let mut rapido = SwimState {
            forward_vel: 100.0,
            ..SwimState::default()
        };
        update_swimming_speed(&mut rapido, action_flags::MOVING, 0.0, 1000.0);
        assert_eq!(rapido.forward_vel, MAX_SWIM_SPEED);

        let mut atras = SwimState {
            forward_vel: -5.0,
            ..SwimState::default()
        };
        update_swimming_speed(&mut atras, action_flags::MOVING, 0.0, 1000.0);
        assert_eq!(atras.forward_vel, 0.0, "no se nada hacia atrás");
    }

    /// **Emerger es más ágil que hundirse.**
    ///
    /// La velocidad vertical se acerca a la flotabilidad al doble de ritmo subiendo que
    /// bajando. La asimetría es deliberada.
    #[test]
    fn emerger_es_mas_agil_que_hundirse() {
        // Desde parado hacia una flotabilidad positiva: sube a 2 por frame.
        let mut subiendo = SwimState::default();
        stationary_slow_down(&mut subiendo, 10.0);
        assert_eq!(subiendo.vel.1, 2.0);

        // Hacia una negativa: baja a 1 por frame.
        let mut bajando = SwimState::default();
        stationary_slow_down(&mut bajando, -10.0);
        assert_eq!(bajando.vel.1, -1.0);
    }

    /// **Enderezar el cabeceo cuesta el doble que encorvarlo.**
    #[test]
    fn enderezar_el_cabeceo_cuesta_el_doble() {
        // Mirando hacia abajo, corrige a 0x100.
        let mut abajo = SwimState {
            pitch: -0x1000,
            ..SwimState::default()
        };
        update_swimming_pitch(&mut abajo, 0.0);
        assert_eq!(abajo.pitch, -0x1000 + 0x100);

        // Mirando hacia arriba, a 0x200.
        let mut arriba = SwimState {
            pitch: 0x1000,
            ..SwimState::default()
        };
        update_swimming_pitch(&mut arriba, 0.0);
        assert_eq!(arriba.pitch, 0x1000 - 0x200);
    }

    /// El cabeceo no se pasa de lo que pide el stick.
    #[test]
    fn el_cabeceo_no_se_pasa_del_objetivo() {
        let mut st = SwimState {
            pitch: 0,
            ..SwimState::default()
        };
        // Objetivo minúsculo, más pequeño que un paso.
        update_swimming_pitch(&mut st, -0.5);

        let objetivo = -((252.0 * -0.5) as i16);
        assert_eq!(st.pitch, objetivo);
    }

    /// **Cambiar de sentido de giro cuesta más que acelerar.**
    ///
    /// Girando a un lado y pidiendo el contrario, la corrección va en pasos de `0x40` hasta
    /// cruzar el cero — más del doble que las tasas normales.
    #[test]
    fn cambiar_de_sentido_de_giro_cuesta_mas() {
        let mut st = SwimState {
            angle_vel_yaw: -0x100,
            ..SwimState::default()
        };
        // Stick a la izquierda: objetivo positivo, giro actual negativo.
        update_swimming_yaw(&mut st, -10.0);

        assert_eq!(st.angle_vel_yaw, -0x100 + 0x40, "corrección de golpe");
    }

    /// Sin stick, el giro se frena hacia cero.
    #[test]
    fn sin_stick_el_giro_se_frena() {
        let mut st = SwimState {
            angle_vel_yaw: 0x100,
            ..SwimState::default()
        };
        update_swimming_yaw(&mut st, 0.0);
        assert_eq!(st.angle_vel_yaw, 0x100 - 0x40);
    }

    /// **El alabeo no se controla: sale del giro.**
    ///
    /// Es lo que hace que Mario se escore al virar bajo el agua.
    #[test]
    fn el_alabeo_sale_del_giro() {
        let mut st = SwimState {
            angle_vel_yaw: 0,
            ..SwimState::default()
        };
        update_swimming_yaw(&mut st, -8.0);

        assert_ne!(st.angle_vel_yaw, 0, "debería estar girando");
        assert_eq!(st.roll, st.angle_vel_yaw.wrapping_mul(-8));
    }

    /// **Salir del agua de un salto pide empujar el stick hacia ABAJO.**
    ///
    /// Es contraintuitivo y es lo que impide salirse sin querer al nadar por la superficie.
    #[test]
    fn salir_del_agua_pide_el_stick_hacia_abajo() {
        let nivel = 1000.0;
        let arriba = nivel - SURFACE_DEPTH;

        assert!(
            check_water_jump(arriba, nivel, 0, -70.0),
            "en la superficie, mirando al frente y con el stick abajo"
        );
        assert!(
            !check_water_jump(arriba, nivel, 0, 70.0),
            "con el stick arriba, no"
        );
        assert!(
            !check_water_jump(arriba, nivel, -0x1000, -70.0),
            "mirando hacia abajo, tampoco"
        );
        assert!(
            !check_water_jump(0.0, nivel, 0, -70.0),
            "y desde el fondo, tampoco"
        );
    }

    /// **La fuerza de la brazada sube de diez en diez hasta 280.**
    ///
    /// Es el mecanismo de nadar rápido del juego, y solo se ve mirando las tres acciones de
    /// nado a la vez: ninguna lo contiene por sí sola.
    #[test]
    fn la_fuerza_de_brazada_sube_hasta_su_tope() {
        let mut s = SwimStrength::default();
        assert_eq!(s.0, MIN_SWIM_STRENGTH);

        for _ in 0..50 {
            s.reward();
        }
        assert_eq!(s.0, MAX_SWIM_STRENGTH, "no debería pasar del tope");

        s.reset();
        assert_eq!(s.0, MIN_SWIM_STRENGTH);
    }

    /// El tope se comprueba **antes** de sumar, no se recorta después.
    ///
    /// Desde 270 sube a 280 y ahí se queda. Si se recortara después, el valor intermedio
    /// sería el mismo pero el número de brazadas para llegar arriba cambiaría.
    #[test]
    fn el_tope_de_fuerza_se_comprueba_antes_de_sumar() {
        let mut s = SwimStrength(MAX_SWIM_STRENGTH - SWIM_STRENGTH_GAIN);
        s.reward();
        assert_eq!(s.0, MAX_SWIM_STRENGTH);

        s.reward();
        assert_eq!(s.0, MAX_SWIM_STRENGTH, "y ya no sube más");
    }

    /// Más fuerza permite sostener más velocidad antes de perderla.
    #[test]
    fn mas_fuerza_sostiene_mas_velocidad() {
        assert!(
            SwimStrength(MAX_SWIM_STRENGTH).decel_threshold()
                > SwimStrength(MIN_SWIM_STRENGTH).decel_threshold()
        );
        assert_eq!(SwimStrength(MIN_SWIM_STRENGTH).decel_threshold(), 16.0);
    }

    /// **La ventana de encadenado son cuatro frames y acorta el ciclo de 14 a 9.**
    ///
    /// Acertarla es la diferencia entre nadar bien y aporrear el botón.
    #[test]
    fn encadenar_la_brazada_acorta_el_ciclo() {
        use super::super::stationary::input_flags::A_PRESSED;

        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        // Frame 1: fuera de la ventana todavía.
        assert_eq!(
            breaststroke(&mut st, &mut s, &mut v, A_PRESSED, false),
            WaterOutcome::Continue
        );
        assert!(!st.chain_requested, "el frame 1 aún no apunta encadenado");

        // Frames 2..5: la ventana. Basta con pulsar en uno.
        breaststroke(&mut st, &mut s, &mut v, A_PRESSED, false);
        assert!(st.chain_requested, "el frame 2 sí apunta");

        // Hasta el 9 no pasa nada.
        let mut ciclo = 2;
        loop {
            let r = breaststroke(&mut st, &mut s, &mut v, 0, false);
            ciclo += 1;
            if r == WaterOutcome::ChainStroke {
                break;
            }
            assert!(ciclo < 14, "debería haber encadenado antes del final");
        }

        assert_eq!(ciclo, BREASTSTROKE_KICK_AT, "encadena en el frame 9");
        assert_eq!(st.timer, 1, "y el ciclo vuelve a empezar");
    }

    /// Sin encadenar, la brazada dura sus catorce frames y pasa a pataleo.
    #[test]
    fn sin_encadenar_la_brazada_pasa_a_pataleo() {
        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        let mut frames = 0;
        loop {
            let r = breaststroke(&mut st, &mut s, &mut v, 0, false);
            frames += 1;
            if let WaterOutcome::To(a) = r {
                assert_eq!(a, ids::FLUTTER_KICK);
                break;
            }
            assert!(frames < 30, "debería terminar sola");
        }
        assert_eq!(frames, i32::from(BREASTSTROKE_END));
    }

    /// **La aceleración de la brazada cambia a mitad.**
    ///
    /// Despacio hasta el frame 5 y de golpe desde el 9, que es cuando llega la patada.
    #[test]
    fn la_brazada_acelera_en_dos_tiempos() {
        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        // Frame 1: acelera despacio.
        breaststroke(&mut st, &mut s, &mut v, 0, false);
        assert_eq!(v, BREASTSTROKE_SLOW_ACCEL);

        // Llegar al 9 sin encadenar.
        while st.timer < BREASTSTROKE_KICK_AT - 1 {
            breaststroke(&mut st, &mut s, &mut v, 0, false);
        }
        let antes = v;
        breaststroke(&mut st, &mut s, &mut v, 0, false);

        assert_eq!(
            v - antes,
            BREASTSTROKE_KICK_ACCEL,
            "en el frame de la patada acelera tres veces más"
        );
    }

    /// **La fuerza solo se gana manteniendo A al final de la brazada.**
    ///
    /// Y solo en el frame exacto: mantenerlo más tiempo no acumula de más.
    #[test]
    fn la_fuerza_solo_se_gana_en_el_frame_exacto() {
        let mut st = StrokeState {
            timer: SWIMMING_END_CHAIN_AT,
            chain_requested: false,
        };
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        let r = swimming_end(&mut st, &mut s, &mut v, 0, true, false);
        assert_eq!(r, WaterOutcome::ChainStroke);
        assert_eq!(s.0, MIN_SWIM_STRENGTH + SWIM_STRENGTH_GAIN, "sube una vez");

        // Un frame después ya no cobra.
        let mut st2 = StrokeState {
            timer: SWIMMING_END_CHAIN_AT + 1,
            chain_requested: false,
        };
        let antes = s.0;
        swimming_end(&mut st2, &mut s, &mut v, 0, true, false);
        assert_eq!(s.0, antes, "pasado el frame no vuelve a cobrar");
    }

    /// Soltar A al final de la brazada devuelve la fuerza al mínimo.
    #[test]
    fn soltar_el_boton_devuelve_la_fuerza_al_minimo() {
        let mut st = StrokeState {
            timer: SWIMMING_END_CHAIN_AT,
            chain_requested: false,
        };
        let mut s = SwimStrength(MAX_SWIM_STRENGTH);
        let mut v = 0.0_f32;

        swimming_end(&mut st, &mut s, &mut v, 0, false, false);
        assert_eq!(s.0, MIN_SWIM_STRENGTH);
    }

    /// **El pataleo no gana fuerza: es lo que pasa al dejar el botón pulsado sin ritmo.**
    #[test]
    fn el_pataleo_no_gana_fuerza() {
        let mut st = StrokeState::default();
        let mut s = SwimStrength(MAX_SWIM_STRENGTH);
        let mut v = 0.0_f32;

        flutter_kick(&mut st, &mut s, &mut v, 0, true, false);
        assert_eq!(s.0, MIN_SWIM_STRENGTH, "pataleando se pierde la fuerza");
    }

    /// El pataleo mantiene una velocidad de crucero.
    #[test]
    fn el_pataleo_mantiene_velocidad_de_crucero() {
        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();

        // Desde parado sube hacia el objetivo.
        let mut lento = 0.0_f32;
        flutter_kick(&mut st, &mut s, &mut lento, 0, true, false);
        assert!(lento > 0.0 && lento < FLUTTER_TARGET_SPEED);

        // Desde muy rápido, baja.
        let mut rapido = 25.0_f32;
        flutter_kick(&mut st, &mut s, &mut rapido, 0, true, false);
        assert!(rapido < 25.0);
    }

    /// **La brazada y el final se turnan; el puñetazo corta los dos.**
    ///
    /// B gana a todo lo demás en las tres acciones de nado.
    #[test]
    fn el_punetazo_corta_cualquier_nado() {
        use super::super::stationary::input_flags::B_PRESSED;

        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        assert_eq!(
            breaststroke(&mut st, &mut s, &mut v, B_PRESSED, false),
            WaterOutcome::To(ids::WATER_PUNCH)
        );
        assert_eq!(
            swimming_end(&mut st, &mut s, &mut v, B_PRESSED, true, false),
            WaterOutcome::To(ids::WATER_PUNCH)
        );
        assert_eq!(
            flutter_kick(&mut st, &mut s, &mut v, B_PRESSED, true, false),
            WaterOutcome::To(ids::WATER_PUNCH)
        );
    }

    /// La gorra metálica saca a Mario de cualquier acción de nado.
    #[test]
    fn el_metal_saca_de_cualquier_nado() {
        let mut st = StrokeState::default();
        let mut s = SwimStrength::default();
        let mut v = 0.0_f32;

        for r in [
            breaststroke(&mut st, &mut s, &mut v, 0, true),
            swimming_end(&mut st, &mut s, &mut v, 0, true, true),
            flutter_kick(&mut st, &mut s, &mut v, 0, true, true),
            check_water_idle_cancels(0, true),
        ] {
            assert_eq!(r, WaterOutcome::To(ids::METAL_WATER_FALLING));
        }
    }

    /// Estando quieto, B gana a A.
    #[test]
    fn quieto_en_el_agua_b_gana_a_a() {
        use super::super::stationary::input_flags::{A_PRESSED, B_PRESSED};

        assert_eq!(
            check_water_idle_cancels(A_PRESSED | B_PRESSED, false),
            WaterOutcome::To(ids::WATER_PUNCH)
        );
        assert_eq!(
            check_water_idle_cancels(A_PRESSED, false),
            WaterOutcome::To(ids::BREASTSTROKE)
        );
    }

    /// **La zambullida termina antes cerca de la superficie.**
    ///
    /// El corte de velocidad depende de la profundidad: arriba basta con dejar de bajar; en
    /// el fondo hay que seguir bajando despacio.
    #[test]
    fn la_zambullida_termina_antes_cerca_de_la_superficie() {
        // Bajando a -3: cerca de arriba no basta, hondo sí.
        assert!(
            !plunge_finished(WaterStep::None, -3.0, 0, true),
            "arriba, bajando a -3, sigue"
        );
        assert!(
            plunge_finished(WaterStep::None, -3.0, 0, false),
            "hondo, bajando a -3, ya termina"
        );

        // Tocar fondo termina siempre.
        assert!(plunge_finished(WaterStep::HitFloor, -100.0, 0, false));
        // Y el tiempo también.
        assert!(plunge_finished(
            WaterStep::None,
            -100.0,
            PLUNGE_MAX_FRAMES + 1,
            false
        ));
    }

    /// Entrar de cabeza al agua deja a Mario nadando, no frenando.
    #[test]
    fn entrar_de_cabeza_deja_nadando() {
        assert_eq!(plunge_exit(false, true, false), ids::FLUTTER_KICK);
        assert_eq!(plunge_exit(false, false, false), ids::WATER_ACTION_END);
        assert_eq!(plunge_exit(false, true, true), ids::METAL_WATER_FALLING);
    }

    /// **Un paso cancelado hace aterrizar igual que tocar el fondo.**
    ///
    /// La referencia comprueba el resultado con un `AND` de bits, y como «cancelado» vale 3
    /// y «tocó el fondo» vale 1, el `AND` no los distingue. Está anotado en el original, así
    /// que es deliberado.
    ///
    /// El efecto práctico: un paso que no cabe deja a Mario aterrizando en vez de atascado
    /// en el aire. Escrito como igualdad, se quedaría flotando.
    #[test]
    fn un_paso_cancelado_aterriza_igual_que_el_fondo() {
        assert!(WaterStep::HitFloor.lands_metal());
        assert!(
            WaterStep::Cancelled.lands_metal(),
            "cancelado también, por el AND de bits"
        );

        assert!(!WaterStep::None.lands_metal());
        assert!(!WaterStep::HitCeiling.lands_metal());
        assert!(!WaterStep::HitWall.lands_metal());
    }

    /// Los valores del paso acuático son los de la referencia.
    ///
    /// No son etiquetas cualesquiera: el `AND` de bits de arriba depende de ellos.
    #[test]
    fn los_valores_del_paso_acuatico_son_los_de_la_referencia() {
        assert_eq!(WaterStep::None as u32, 0);
        assert_eq!(WaterStep::HitFloor as u32, 1);
        assert_eq!(WaterStep::HitCeiling as u32, 2);
        assert_eq!(WaterStep::Cancelled as u32, 3);
        assert_eq!(WaterStep::HitWall as u32, 4);
    }

    /// Los identificadores metálicos son los de la referencia.
    #[test]
    fn los_identificadores_metalicos_son_los_de_la_referencia() {
        assert_eq!(metal::act::STANDING, 0x0800_42F0);
        assert_eq!(metal::act::WALKING, 0x0000_44F2);
        assert_eq!(metal::act::FALLING, 0x0000_42F4);
        assert_eq!(metal::act::FALL_LAND, 0x0000_42F6);
        assert_eq!(metal::act::JUMP, 0x0000_44F8);
        assert_eq!(metal::act::JUMP_LAND, 0x0000_44FA);

        // Y la de caer coincide con la que usan las acciones de nado para salir.
        assert_eq!(metal::act::FALLING, ids::METAL_WATER_FALLING);
    }

    /// **Andar con la gorra metálica es más lento y tiene menos techo.**
    ///
    /// Misma forma que andar en tierra, pero el objetivo se divide entre uno y medio y el
    /// tope baja de 48 a 32.
    #[test]
    fn andar_con_gorra_metalica_es_mas_lento() {
        // Mismo stick, distinto medio: bajo el agua se llega a menos.
        let mut v_metal = 0.0_f32;
        let mut yaw = 0_i16;
        for _ in 0..200 {
            let (nv, ny) = metal::walking_speed(v_metal, yaw, 32.0, 0, 1.0);
            v_metal = nv;
            yaw = ny;
        }

        assert!(
            v_metal <= 32.0 / metal::WALK_TARGET_DIVISOR + 1.0,
            "debería estancarse cerca de 21, quedó {v_metal}"
        );
        assert!(v_metal < super::super::moving::WALK_MAX_TARGET_SPEED);
    }

    /// El tope metálico es 32, no el 48 de tierra.
    #[test]
    fn el_tope_metalico_es_treinta_y_dos() {
        let (v, _) = metal::walking_speed(40.0, 0, 200.0, 0, 1.0);
        assert!(v <= metal::WALK_SPEED_CAP);
        const { assert!(metal::WALK_SPEED_CAP < super::super::moving::WALK_SPEED_CAP) };
    }

    /// **El salto metálico se dirige por proyección, no girando.**
    ///
    /// Pedir la dirección en la que ya se va acelera y no gira. Pedir perpendicular gira y
    /// casi no acelera. Pedir hacia atrás frena. No se parece a ningún otro control del
    /// juego.
    #[test]
    fn el_salto_metalico_se_dirige_por_proyeccion() {
        let base = 10.0_f32;

        // Hacia adelante: acelera al máximo, no gira.
        let mut v = base;
        let mut yaw = 0_i16;
        let _ = metal::jump_speed(&mut v, &mut yaw, 0.0, -1.0, 10_000.0, 0, true);
        assert!(v > base, "de frente acelera");
        assert_eq!(yaw, 0, "y no gira");

        // Perpendicular: gira, casi no acelera.
        let mut v = base;
        let mut yaw = 0_i16;
        let _ = metal::jump_speed(&mut v, &mut yaw, 0.0, -1.0, 10_000.0, 0x4000, true);
        assert_ne!(yaw, 0, "de lado gira");
        assert!((v - base).abs() < 0.01, "y apenas acelera");

        // Hacia atrás: frena.
        let mut v = base;
        let mut yaw = 0_i16;
        let _ = metal::jump_speed(&mut v, &mut yaw, 0.0, -1.0, 10_000.0, i16::MIN, true);
        assert!(v < base, "de espaldas frena");
    }

    /// Subiendo por encima de la superficie, el salto metálico sale del agua.
    ///
    /// El umbral son **cien** unidades bajo el nivel, no las ochenta que usa el nado.
    #[test]
    fn el_salto_metalico_sale_del_agua_a_cien() {
        let nivel = 1000.0;
        let mut v = 5.0_f32;
        let mut yaw = 0_i16;

        let justo_debajo = nivel - metal::JUMP_SURFACE_OFFSET - 1.0;
        assert!(!metal::jump_speed(
            &mut v,
            &mut yaw,
            justo_debajo,
            5.0,
            nivel,
            0,
            false
        ));

        let justo_encima = nivel - metal::JUMP_SURFACE_OFFSET + 1.0;
        assert!(metal::jump_speed(
            &mut v,
            &mut yaw,
            justo_encima,
            5.0,
            nivel,
            0,
            false
        ));

        // Pero bajando no sale, por alto que esté.
        assert!(!metal::jump_speed(
            &mut v,
            &mut yaw,
            justo_encima,
            -5.0,
            nivel,
            0,
            false
        ));

        // Y el umbral no es el del nado.
        assert_ne!(metal::JUMP_SURFACE_OFFSET, SURFACE_DEPTH);
    }

    /// **Cayendo hay más control que subiendo.**
    ///
    /// El giro al caer es el doble de ágil que el del salto.
    #[test]
    fn cayendo_hay_mas_control_que_subiendo() {
        assert_eq!(metal::FALL_TURN, metal::JUMP_TURN * 2.0);

        // Y se nota: mismo desvío, más giro.
        let girado_cayendo = metal::falling_turn(0, 0x4000);

        let mut v = 0.0_f32;
        let mut yaw = 0_i16;
        let _ = metal::jump_speed(&mut v, &mut yaw, 0.0, -1.0, 10_000.0, 0x4000, true);

        assert!(
            girado_cayendo.abs() > yaw.abs(),
            "cayendo debería girar más: {girado_cayendo} vs {yaw}"
        );
    }

    /// Perder la gorra bajo el agua interrumpe cualquier acción metálica.
    #[test]
    fn perder_la_gorra_lleva_siempre_a_flotar() {
        assert_eq!(metal::without_cap(), ids::WATER_IDLE);
    }

    /// El recorte a la superficie anula la velocidad vertical.
    #[test]
    fn el_recorte_a_la_superficie_anula_la_subida() {
        let nivel = 1000.0;

        let (y, tope) = clamp_to_surface(2000.0, nivel);
        assert_eq!(y, nivel - SURFACE_DEPTH);
        assert!(tope);

        let (y, tope) = clamp_to_surface(500.0, nivel);
        assert_eq!(y, 500.0);
        assert!(!tope, "por debajo no hay tope");
    }

    #[test]
    fn dos_brazadas_seguidas_terminan_ambas_en_catorce_frames() {
        use crate::{collision::*, mario::MarioState, ControllerState};

        let piso = [Surface::new(
            [-4_000, -1_000, -4_000],
            [-4_000, -1_000, 4_000],
            [4_000, -1_000, 4_000],
            SurfaceType::DEFAULT,
        )
        .unwrap()];
        let grid = SpatialCollisionGrid::new(&piso);

        let mut mario = MarioState {
            pos: rm64_math::Vec3f::new(0.0, 0.0, 0.0),
            water_level: 1_000.0,
            ..MarioState::default()
        };
        mario.set_action(ids::WATER_IDLE);

        // 1ª brazada: pulsar A 1 frame y soltar -> BREASTSTROKE (13 frames) -> FLUTTER_KICK -> SWIMMING_END -> WATER_ACTION_END.
        let pulsar_a = ControllerState {
            buttons: crate::buttons::A,
            buttons_pressed: crate::buttons::A,
            ..ControllerState::NEUTRAL
        };
        mario.update_inputs(&pulsar_a, rm64_math::Angle(0));
        mario.step(&grid);
        assert_eq!(mario.action, ids::BREASTSTROKE);

        for _ in 0..40 {
            mario.update_inputs(&ControllerState::NEUTRAL, rm64_math::Angle(0));
            mario.step(&grid);
        }
        assert_ne!(
            mario.action,
            ids::BREASTSTROKE,
            "la primera brazada debe terminar"
        );

        // 2ª brazada desde WATER_IDLE / WATER_ACTION_END: `set_action` debe haber reiniciado `stroke.timer = 0`
        // y `swim_strength = MIN_SWIM_STRENGTH`, por lo que también dura 14 frames en vez de quedar infinita.
        mario.swim_strength = SwimStrength(MAX_SWIM_STRENGTH);
        mario.update_inputs(&pulsar_a, rm64_math::Angle(0));
        mario.step(&grid);
        assert_eq!(mario.action, ids::BREASTSTROKE);
        assert_eq!(
            mario.swim_strength.0, MIN_SWIM_STRENGTH,
            "una brazada nueva sin encadenar reinicia la fuerza a 160"
        );

        let mut frames_brazada_2 = 0;
        for _ in 0..25 {
            if mario.action == ids::BREASTSTROKE {
                frames_brazada_2 += 1;
            }
            mario.update_inputs(&ControllerState::NEUTRAL, rm64_math::Angle(0));
            mario.step(&grid);
        }
        assert!(
            frames_brazada_2 <= 14 && mario.action != ids::BREASTSTROKE,
            "la segunda brazada debe terminar en <=14 frames (duró {frames_brazada_2}, acción={:#x})",
            mario.action
        );
    }

    #[test]
    fn flotando_en_water_idle_responde_al_stick_sale_en_orilla_y_se_ahoga_sin_salud() {
        use crate::{collision::*, mario::MarioState, ControllerState};

        let orilla = [Surface::new(
            [-2_000, 960, -2_000],
            [-2_000, 960, 2_000],
            [2_000, 960, 2_000],
            SurfaceType::DEFAULT,
        )
        .unwrap()];
        let grid_hondo_piso = [Surface::new(
            [-2_000, -500, -2_000],
            [-2_000, -500, 2_000],
            [2_000, -500, 2_000],
            SurfaceType::DEFAULT,
        )
        .unwrap()];
        let grid_hondo = SpatialCollisionGrid::new(&grid_hondo_piso);

        let mut mario = MarioState {
            pos: rm64_math::Vec3f::new(0.0, 400.0, 0.0),
            water_level: 1_000.0,
            ..MarioState::default()
        };
        mario.set_action(ids::WATER_IDLE);
        let girar = ControllerState {
            stick_x: 60,
            stick_y: -60,
            ..ControllerState::NEUTRAL
        };
        for _ in 0..8 {
            mario.update_inputs(&girar, rm64_math::Angle(0));
            mario.step(&grid_hondo);
        }
        assert_ne!(
            mario.face_angle.0 .0, 0,
            "en WATER_IDLE el stick horizontal debe girar a Mario (common_idle_step)"
        );
        assert!(
            mario.face_angle.1 .0 > 0,
            "en WATER_IDLE tirar del stick hacia abajo debe elevar el cabeceo"
        );

        // Quedarse sin salud bajo el agua entra automáticamente en ACT_DROWNING.
        mario.health = 0x80;
        mario.update_inputs(&ControllerState::NEUTRAL, rm64_math::Angle(0));
        mario.step(&grid_hondo);
        assert_eq!(mario.action, ids::DROWNING);

        // En agua somera (`water_level - 80 <= floor_height` y `pos.y > water_level - 80`), pasa a ACT_WALKING.
        let grid_orilla = SpatialCollisionGrid::new(&orilla);
        let mut en_playa = MarioState {
            pos: rm64_math::Vec3f::new(0.0, 960.0, 0.0),
            floor_height: 960.0,
            water_level: 1_000.0,
            ..MarioState::default()
        };
        en_playa.set_action(ids::WATER_IDLE);
        let avanza = ControllerState {
            stick_y: 64,
            ..ControllerState::NEUTRAL
        };
        en_playa.update_inputs(&avanza, rm64_math::Angle(i16::MIN));
        en_playa.step(&grid_orilla);
        assert_eq!(
            en_playa.action,
            crate::mario::actions::ACT_WALKING,
            "en la orilla somera debe pasar de nadar a caminar"
        );
    }
}
