//! La maquinaria de Tick Tock Clock y las agujas del cuadro que la gobiernan.
//!
//! Equivalente a los nueve `src/game/behaviors/ttc_*.inc.c` y a `clock_arm.inc.c`. Las cuatro
//! velocidades (`gTTCSpeedSetting`) están en las tablas de cada pieza, en el orden del C: lenta,
//! rápida, al azar y parada.
//!
//! # Dónde se guarda el estado
//!
//! [`ObjectState`] no puede crecer (12 bytes por objeto en la SRAM de la placa). Ninguna de estas
//! piezas usa su velocidad de avance ni su rozamiento, así que `forward_vel` y `friction` guardan
//! los dos números con decimales que pide el C; los enteros van en [`EstadoScript`].

#![allow(clippy::float_arithmetic)] // Coma flotante deliberada (CODING_GUIDELINES §12)

use rm64_math::{coss, sins, Vec3f};

use super::ejecutores::EstadoScript;
use super::quests_120::TtcClockSpeed;
use super::random::Rng;
use super::{GameObject, ObjectPool, ObjectState};

/// Lo que comparten todas las piezas: la velocidad del nivel y la cinta maestra.
#[derive(Clone, Copy, Debug)]
pub struct Reloj {
    /// `gTTCSpeedSetting`, fijada por el minutero al entrar en el cuadro.
    pub velocidad: TtcClockSpeed,
    /// `oTTCTreadmillSpeed` de la cinta maestra (`sMasterTreadmill`): todas van a la vez.
    cinta: f32,
    cinta_meta: f32,
    cinta_espera: i16,
    cinta_cuadros: i16,
    cinta_avanzada: bool,
}

impl Reloj {
    /// Un reloj recién cargado a esa velocidad.
    #[must_use]
    pub const fn nuevo(velocidad: TtcClockSpeed) -> Self {
        Self {
            velocidad,
            cinta: match velocidad {
                TtcClockSpeed::Slow => 50.0,
                TtcClockSpeed::Fast => 100.0,
                TtcClockSpeed::Random | TtcClockSpeed::Stopped => 0.0,
            },
            cinta_meta: 0.0,
            cinta_espera: 0,
            cinta_cuadros: 0,
            cinta_avanzada: false,
        }
    }

    /// Se llama una vez por cuadro, antes de mover ningún objeto.
    pub fn nuevo_cuadro(&mut self) {
        self.cinta_avanzada = false;
    }

    /// Columna de las tablas `sTTC…[]` (`TTC_SPEED_SLOW` = 0 … `TTC_SPEED_STOPPED` = 3).
    const fn columna(&self) -> usize {
        match self.velocidad {
            TtcClockSpeed::Slow => 0,
            TtcClockSpeed::Fast => 1,
            TtcClockSpeed::Random => 2,
            TtcClockSpeed::Stopped => 3,
        }
    }

    /// La parte de `bhv_ttc_treadmill_update` que solo hace la cinta maestra.
    fn avanza_cinta(&mut self, rng: &mut Rng) {
        if self.cinta_avanzada {
            return;
        }
        self.cinta_avanzada = true;
        if self.velocidad == TtcClockSpeed::Random {
            if self.cinta_cuadros > self.cinta_espera {
                if acerca_f32(&mut self.cinta, 0.0, 10.0) {
                    self.cinta_espera = al_azar_por_pasos(rng, 10, 20, 7);
                    self.cinta_meta = rng.next_sign() as f32 * 50.0;
                    self.cinta_cuadros = 0;
                }
            } else if self.cinta_cuadros > 5 {
                acerca_f32(&mut self.cinta, self.cinta_meta, 10.0);
            }
        }
        self.cinta_cuadros = self.cinta_cuadros.saturating_add(1);
    }
}

/// `random_mod_offset` (`obj_behaviors_2.c:475`).
fn al_azar_por_pasos(rng: &mut Rng, base: i16, paso: i16, cuantos: u16) -> i16 {
    base + paso * (rng.next_u16() % cuantos) as i16
}

/// `approach_f32_ptr`: devuelve si ya ha llegado.
fn acerca_f32(valor: &mut f32, meta: f32, paso: f32) -> bool {
    let paso = if *valor > meta { -paso } else { paso };
    *valor += paso;
    if (*valor - meta) * paso >= 0.0 {
        *valor = meta;
        return true;
    }
    false
}

/// `approach_s16_symmetric`.
fn acerca_angulo(valor: i16, meta: i16, paso: i16) -> i16 {
    let falta = meta.wrapping_sub(valor);
    if falta > paso {
        valor.wrapping_add(paso)
    } else if falta < -paso {
        valor.wrapping_sub(paso)
    } else {
        meta
    }
}

/// `clamp_f32`: devuelve si ha tocado un extremo (estar justo en él también cuenta).
fn acota(valor: &mut f32, minimo: f32, maximo: f32) -> bool {
    if *valor <= minimo {
        *valor = minimo;
    } else if *valor >= maximo {
        *valor = maximo;
    } else {
        return false;
    }
    true
}

/// Un cuadro de una pieza del reloj. Devuelve `false`, sin tocar nada, si el objeto no lo es.
pub fn paso(obj: &mut GameObject, reloj: &mut Reloj, rng: &mut Rng) -> bool {
    let Some(nombre) = obj.nombre_comportamiento() else {
        return false;
    };
    // Las dos agujas del cuadro: el guion solo las gira (`oAngleVelRoll`) y nada más.
    match nombre {
        "bhvClockMinuteHand" => {
            obj.face_angle.z = obj.face_angle.z.wrapping_sub(0x180);
            return true;
        }
        "bhvClockHourHand" => {
            obj.face_angle.z = obj.face_angle.z.wrapping_sub(0x20);
            return true;
        }
        _ if !nombre.starts_with("bhvTTC") => return false,
        _ => {}
    }

    let (mut sc, nueva) = match obj.state {
        ObjectState::Script(sc) => (sc, false),
        _ => (EstadoScript::default(), true),
    };
    let antes = obj.pos;
    let v = reloj.columna();
    match nombre {
        "bhvTTCElevator" => ascensor(obj, &mut sc, v, rng, nueva),
        "bhvTTCRotatingSolid" => solido_giratorio(obj, &mut sc, v, rng, nueva),
        "bhvTTCPendulum" => pendulo(obj, &mut sc, v, rng, nueva),
        "bhvTTCMovingBar" => barra(obj, &mut sc, v, rng, nueva),
        "bhvTTC2DRotator" => aguja_o_engranaje_plano(obj, &mut sc, v, rng, nueva),
        "bhvTTCCog" => engranaje(obj, v, rng),
        "bhvTTCSpinner" => molinete(obj, &mut sc, v, rng),
        "bhvTTCPitBlock" => bloque_del_foso(obj, &mut sc, v, rng, nueva),
        "bhvTTCTreadmill" => {
            reloj.avanza_cinta(rng);
            obj.forward_vel = 0.084 * reloj.cinta;
        }
        _ => return false,
    }
    // Lo que arrastra a Mario: lo que se ha movido la pieza o, en la cinta, lo que corre.
    obj.vel = if nombre == "bhvTTCTreadmill" {
        Vec3f::new(
            obj.forward_vel * sins(obj.move_yaw),
            0.0,
            obj.forward_vel * coss(obj.move_yaw),
        )
    } else {
        obj.pos - antes
    };

    sc.timer = sc.timer.saturating_add(1);
    if sc.action != sc.prev_action {
        sc.timer = 0;
        sc.prev_action = sc.action;
    }
    obj.state = ObjectState::Script(sc);
    true
}

const AL_AZAR: usize = 2;
const PARADO: usize = 3;

/// `ttc_elevator.inc.c`. `sub_timer`: sentido. `anim_state`: cuadros hasta el siguiente cambio.
fn ascensor(obj: &mut GameObject, sc: &mut EstadoScript, v: usize, rng: &mut Rng, nueva: bool) {
    const VELOCIDAD: [f32; 4] = [6.0, 10.0, 6.0, 0.0];
    if nueva {
        sc.sub_timer = 1;
    }
    let centenas = (u16::from(obj.bparam1()) << 8) | u16::from(obj.bparam2());
    let recorrido = if centenas == 0 {
        500.0
    } else {
        100.0 * f32::from(centenas)
    };
    let mut vel_y = VELOCIDAD[v] * f32::from(sc.sub_timer);
    if v == AL_AZAR {
        if sc.timer > sc.anim_state {
            sc.sub_timer = rng.next_sign() as i16;
            sc.anim_state = al_azar_por_pasos(rng, 30, 30, 6) as u16;
            sc.timer = 0;
        } else if sc.timer < 5 {
            vel_y = 0.0;
        }
    }
    obj.pos.y += vel_y;
    if acota(&mut obj.pos.y, obj.home.y, obj.home.y + recorrido) {
        sc.sub_timer = -sc.sub_timer;
    }
}

/// `ttc_rotating_solid.inc.c`: cubos y prismas que se hunden, vuelven y giran una cara.
/// `forward_vel`: velocidad vertical. `anim_state`: vueltas. `move_pitch`: espera del aviso.
/// `sub_timer`: cuadros quieto.
fn solido_giratorio(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    v: usize,
    rng: &mut Rng,
    nueva: bool,
) {
    const ESPERA: [i16; 4] = [120, 40, 0, 0];
    let caras: u16 = if obj.bparam2() == 0 { 4 } else { 3 };
    if nueva {
        sc.anim_state = 1;
        sc.sub_timer = ESPERA[v];
    }
    if v == PARADO || i32::from(sc.timer) <= i32::from(sc.sub_timer) {
        obj.forward_vel = -5.0;
    } else if sc.move_pitch != 0 {
        sc.move_pitch -= 1;
    } else if obj.forward_vel > 0.0 && obj.pos.y >= obj.home.y {
        let meta = (f32::from(sc.anim_state) / f32::from(caras) * 65_536.0) as i32 as i16;
        let antes = obj.face_angle.z;
        obj.face_angle.z = acerca_angulo(antes, meta, 1_200);
        obj.angle_vel.z = obj.face_angle.z.wrapping_sub(antes);
        if obj.angle_vel.z == 0 {
            sc.anim_state = (sc.anim_state + 1) % caras;
            sc.timer = 0;
            if v == AL_AZAR {
                sc.sub_timer = al_azar_por_pasos(rng, 5, 20, 7);
            }
        }
    } else {
        obj.forward_vel += 0.5;
        obj.pos.y += obj.forward_vel;
        if obj.pos.y >= obj.home.y {
            obj.pos.y = obj.home.y;
            sc.move_pitch = 6;
        }
    }
}

/// `ttc_pendulum.inc.c`. `sub_timer`: ángulo. `move_pitch`: velocidad. `anim_state`: pausa.
/// `forward_vel`: aceleración. No arrastra a Mario: el C no escribe `oAngleVelRoll`.
fn pendulo(obj: &mut GameObject, sc: &mut EstadoScript, v: usize, rng: &mut Rng, nueva: bool) {
    const ACELERACION: [f32; 4] = [13.0, 22.0, 13.0, 0.0];
    if nueva {
        obj.forward_vel = ACELERACION[v];
        sc.sub_timer = if v == PARADO { 6_371 } else { 6_500 };
    }
    if v != PARADO {
        if sc.anim_state != 0 {
            sc.anim_state -= 1;
        } else {
            // Siempre acelera hacia el centro; justo en él conserva el sentido que llevaba.
            let sentido = if sc.sub_timer == 0 {
                sc.move_pitch.signum()
            } else {
                -sc.sub_timer.signum()
            };
            sc.move_pitch = sc
                .move_pitch
                .saturating_add(obj.forward_vel as i16 * sentido);
            if sc.move_pitch == 0 && v == AL_AZAR {
                obj.forward_vel = if !rng.next_u16().is_multiple_of(3) {
                    13.0
                } else {
                    42.0
                };
                if rng.next_u16().is_multiple_of(2) {
                    sc.anim_state = rng.next_linear_offset(5, 30) as u16;
                }
            }
            sc.sub_timer = sc.sub_timer.saturating_add(sc.move_pitch);
        }
    }
    obj.face_angle.z = sc.sub_timer;
}

/// `ttc_moving_bar.inc.c`. `friction`: cuánto asoma. `forward_vel`: velocidad. `anim_state`:
/// espera entre salidas. `sub_timer`: retraso propio de cada barra, para que no salgan a la vez.
fn barra(obj: &mut GameObject, sc: &mut EstadoScript, v: usize, rng: &mut Rng, nueva: bool) {
    const ESPERA: [u16; 4] = [55, 30, 55, 0];
    const ESPERA_AL_AZAR: [u16; 4] = [1, 12, 55, 100];
    if nueva {
        sc.anim_state = ESPERA[v];
        obj.friction = if v == PARADO { 250.0 } else { 0.0 };
        obj.forward_vel = 0.0;
        sc.sub_timer = 10 * i16::from(obj.bparam2());
    }
    let inicio = obj.friction;
    obj.friction += obj.forward_vel;
    let esconder = |obj: &mut GameObject, sc: &mut EstadoScript| {
        obj.friction = 0.0;
        obj.forward_vel = 0.0;
        sc.action = 0;
    };
    match sc.action {
        // Quieta dentro de la pared.
        0 => {
            if sc.anim_state != 0 && sc.timer > sc.anim_state {
                if sc.sub_timer != 0 {
                    sc.sub_timer -= 1;
                } else {
                    if v == AL_AZAR {
                        sc.anim_state = ESPERA_AL_AZAR[usize::from(rng.next_u16() & 3)];
                        if rng.next_u16().is_multiple_of(2) {
                            sc.sub_timer = rng.next_linear_offset(20, 100);
                        }
                    }
                    sc.action = 1;
                    obj.forward_vel = -8.0;
                }
            }
        }
        // Coge carrera hacia dentro.
        1 => {
            obj.forward_vel += 0.73;
            if obj.forward_vel > 0.0 {
                if sc.sub_timer != 0 {
                    sc.sub_timer -= 1;
                    obj.forward_vel = 0.0;
                } else {
                    sc.action = 2;
                    obj.forward_vel = 29.0;
                }
            }
        }
        // Sale y se frena alrededor de 250.
        2 => {
            let pasa_de_250 =
                obj.friction == 250.0 || (250.0 - obj.friction) * (250.0 - inicio) < 0.0;
            if pasa_de_250 && obj.forward_vel > -8.0 && obj.forward_vel < 8.0 {
                sc.action = 3;
                obj.forward_vel = 0.0;
            } else {
                let mut acel = if obj.friction < 250.0 { 6.4 } else { -6.4 };
                if obj.forward_vel * acel < 0.0 {
                    acel *= 2.35;
                }
                obj.forward_vel += acel;
                if v == AL_AZAR && obj.friction * inicio < 0.0 && rng.next_u16().is_multiple_of(4) {
                    esconder(obj, sc);
                }
            }
        }
        // Un segundo fuera y vuelve.
        _ => {
            if sc.timer > 30 {
                obj.forward_vel = -5.0;
                if obj.friction < 0.0 {
                    esconder(obj, sc);
                }
            }
        }
    }
    obj.pos.x = obj.home.x + obj.friction * sins(obj.move_yaw);
    obj.pos.z = obj.home.z + obj.friction * coss(obj.move_yaw);
}

/// `ttc_2d_rotator.inc.c`: la aguja grande (sólida) y los engranajes planos del fondo.
/// `sub_timer`: rumbo que busca. `move_pitch`: giro de cada salto. `anim_state`: cuadros hasta
/// poder cambiar de sentido. `forward_vel`: cuadros mínimos entre saltos.
fn aguja_o_engranaje_plano(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    v: usize,
    rng: &mut Rng,
    nueva: bool,
) {
    const GIRO: [i16; 2] = [-0x444, -0xCCC];
    const ESPERA: [[f32; 4]; 2] = [[40.0, 10.0, 10.0, 0.0], [20.0, 5.0, 5.0, 0.0]];
    let cual = usize::from(obj.bparam2() & 1);
    if nueva {
        sc.move_pitch = GIRO[cual];
        obj.forward_vel = ESPERA[cual][v];
    }
    let antes = obj.face_angle.y;
    if sc.anim_state != 0 {
        sc.anim_state -= 1;
    }
    if obj.forward_vel != 0.0 {
        obj.face_angle.y = acerca_angulo(antes, sc.sub_timer, 0xC8);
        if obj.face_angle.y == sc.sub_timer && f32::from(sc.timer) > obj.forward_vel {
            sc.sub_timer = sc.sub_timer.wrapping_add(sc.move_pitch);
            sc.timer = 0;
            if v == AL_AZAR {
                if sc.anim_state == 0 {
                    if rng.next_u16() & 3 != 0 {
                        sc.move_pitch = GIRO[cual];
                        sc.anim_state = al_azar_por_pasos(rng, 90, 60, 4) as u16;
                    } else {
                        sc.move_pitch = -GIRO[cual];
                        sc.anim_state = al_azar_por_pasos(rng, 30, 30, 3) as u16;
                    }
                }
                obj.forward_vel = f32::from(al_azar_por_pasos(rng, 10, 20, 3));
            }
        }
    }
    obj.angle_vel.y = obj.face_angle.y.wrapping_sub(antes);
}

/// `ttc_cog.inc.c`. `forward_vel`: velocidad. `friction`: velocidad que busca al azar.
fn engranaje(obj: &mut GameObject, v: usize, rng: &mut Rng) {
    match v {
        0 => obj.forward_vel = 200.0,
        1 => obj.forward_vel = 400.0,
        AL_AZAR => {
            let meta = obj.friction;
            if acerca_f32(&mut obj.forward_vel, meta, 50.0) {
                obj.friction = 200.0 * f32::from(rng.next_u16() % 7) * rng.next_sign() as f32;
            }
        }
        _ => {}
    }
    let sentido = if obj.bparam2() & 1 == 0 { 1.0 } else { -1.0 };
    obj.angle_vel.y = (obj.forward_vel * sentido) as i16;
    obj.face_angle.y = obj.face_angle.y.wrapping_add(obj.angle_vel.y);
}

/// `ttc_spinner.inc.c`. `sub_timer`: sentido. `anim_state`: cuadros hasta cambiarlo.
fn molinete(obj: &mut GameObject, sc: &mut EstadoScript, v: usize, rng: &mut Rng) {
    const GIRO: [i16; 4] = [200, 600, 200, 0];
    obj.angle_vel.x = GIRO[v];
    if v == AL_AZAR {
        if sc.timer > sc.anim_state {
            sc.sub_timer = rng.next_sign() as i16;
            sc.anim_state = al_azar_por_pasos(rng, 30, 30, 4) as u16;
            sc.timer = 0;
        } else if sc.timer > 5 {
            obj.angle_vel.x *= sc.sub_timer;
        } else {
            obj.angle_vel.x = 0;
        }
    }
    obj.face_angle.x = obj.face_angle.x.wrapping_add(obj.angle_vel.x);
}

/// `ttc_pit_block.inc.c`. `forward_vel`: velocidad vertical. `anim_state`: espera. `sub_timer`:
/// si toca bajar.
fn bloque_del_foso(
    obj: &mut GameObject,
    sc: &mut EstadoScript,
    v: usize,
    rng: &mut Rng,
    nueva: bool,
) {
    /// (velocidad, espera) subiendo y bajando.
    const TABLA: [[(f32, i16); 2]; 4] = [
        [(11.0, 20), (-9.0, 30)],
        [(18.0, 15), (-11.0, 15)],
        [(11.0, 20), (-9.0, -1)],
        [(0.0, 0), (0.0, 0)],
    ];
    if nueva && v == PARADO {
        obj.pos.y += 330.0;
    }
    if sc.timer > sc.anim_state {
        obj.pos.y += obj.forward_vel;
        if acota(&mut obj.pos.y, obj.home.y, obj.home.y + 330.0) {
            sc.sub_timer ^= 1;
            let (vel, espera) = TABLA[v][usize::from(sc.sub_timer != 0)];
            obj.forward_vel = vel;
            sc.anim_state = if espera < 0 {
                al_azar_por_pasos(rng, 10, 20, 6) as u16
            } else {
                espera as u16
            };
            sc.timer = 0;
        }
    }
}

impl ObjectPool {
    /// La velocidad que marca ahora el minutero del cuadro (`clock_arm.inc.c:33-45`).
    ///
    /// El ángulo va hacia atrás: las 11 es un número pequeño y la 1, uno grande.
    #[must_use]
    pub fn velocidad_del_minutero(&self) -> Option<TtcClockSpeed> {
        let minutero = self
            .active_objects()
            .find(|o| o.nombre_comportamiento() == Some("bhvClockMinuteHand"))?;
        Some(match minutero.face_angle.z as u16 {
            0..=0x0AA9 | 0xF546..=0xFFFF => TtcClockSpeed::Stopped,
            0x0AAA..=0x6AA3 => TtcClockSpeed::Fast,
            0x6AA4..=0x954B => TtcClockSpeed::Random,
            0x954C..=0xF545 => TtcClockSpeed::Slow,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::BehaviorType;

    fn pieza(nombre: &str, param: u8) -> Option<GameObject> {
        let bhv = rm64_assets::behaviors::BEHAVIORS
            .binary_search_by_key(&nombre, |(n, _)| n)
            .ok()? as u16;
        let mut pool = ObjectPool::new();
        let id =
            pool.spawn_del_nivel_con_param(Vec3f::ZERO, BehaviorType::Static, 1, 0, bhv, param)?;
        let mut obj = core::mem::take(pool.get_mut(id)?);
        obj.bhv_params = u32::from(param) << 16;
        Some(obj)
    }

    /// El ascensor sube 100 unidades por cada punto de su parámetro y vuelve a su sitio.
    #[test]
    fn el_ascensor_sube_desde_su_sitio_y_nunca_baja_de_el() {
        let Some(mut obj) = pieza("bhvTTCElevator", 6) else {
            return;
        };
        let (mut reloj, mut rng) = (Reloj::nuevo(TtcClockSpeed::Slow), Rng::new(0));
        let (mut min, mut max) = (0.0_f32, 0.0_f32);
        for _ in 0..400 {
            assert!(paso(&mut obj, &mut reloj, &mut rng));
            min = min.min(obj.pos.y);
            max = max.max(obj.pos.y);
        }
        assert_eq!((min, max), (0.0, 600.0));
    }

    /// Con la aguja en las 12 no se mueve nada y las barras quedan fuera.
    #[test]
    fn con_el_reloj_parado_no_se_mueve_nada() {
        for nombre in [
            "bhvTTCElevator",
            "bhvTTCRotatingSolid",
            "bhvTTCPendulum",
            "bhvTTCMovingBar",
            "bhvTTC2DRotator",
            "bhvTTCCog",
            "bhvTTCSpinner",
            "bhvTTCPitBlock",
            "bhvTTCTreadmill",
        ] {
            let Some(mut obj) = pieza(nombre, 0) else {
                return;
            };
            let (mut reloj, mut rng) = (Reloj::nuevo(TtcClockSpeed::Stopped), Rng::new(0));
            paso(&mut obj, &mut reloj, &mut rng);
            let (pos, cara) = (obj.pos, obj.face_angle);
            for _ in 0..300 {
                paso(&mut obj, &mut reloj, &mut rng);
            }
            assert_eq!((obj.pos, obj.face_angle), (pos, cara), "{nombre}");
            assert_eq!(obj.vel, Vec3f::ZERO, "{nombre}");
        }
    }
}
