//! Tocar una puerta: si se abre, cómo se cruza, y qué dice si no.
//!
//! Reimplementación de `interact_door`, `interact_warp_door`, `should_push_or_pull_door` y
//! `get_door_save_file_flag` (`game/interaction.c`). Ver ADR-002.
//!
//! # Todo sale de un solo byte
//!
//! El requisito de estrellas **no está en ninguna tabla**: es el byte alto de los parámetros
//! del propio objeto. Y ese mismo byte, en una puerta de aviso, es el número de la llave que
//! pide. Un objeto puerta no sabe cuál de las dos cosas es; lo decide quién lo toca.
//!
//! # El argumento que arrastra el aviso empieza aquí
//!
//! La comprobación geométrica de este módulo produce dos bits, y esos dos bits viajan
//! intactos hasta el otro lado del aviso: el `0x1` decide si la puerta se abre tirando o
//! empujando, y el `0x2` es lo que hace que Mario **aparezca del otro lado**. Un tercer bit,
//! el `0x4`, lo añade solo la puerta de aviso, y es lo que distingue una puerta que lleva a
//! otro sitio de una que solo se abre.

use crate::save::SaveFile;
use rm64_math::atan2s;

use super::door::flags as door_flags;

/// Bits del argumento con el que Mario cruza una puerta.
pub mod arg {
    /// Se abre tirando. Mario está del lado hacia el que mira la puerta.
    pub const PULL: u32 = 0x0000_0001;
    /// Se abre empujando, y Mario **aparecerá del otro lado**.
    pub const PUSH: u32 = 0x0000_0002;
    /// La puerta lleva a otro sitio. Solo lo añade la puerta de aviso.
    pub const WARP: u32 = 0x0000_0004;
}

/// Banderas de partida relacionadas con puertas. Valores de `game/save_file.h`.
pub mod save_flags {
    /// Tiene la llave del sótano.
    pub const HAVE_KEY_1: u32 = 1 << 4;
    /// Tiene la llave de arriba.
    pub const HAVE_KEY_2: u32 = 1 << 5;
    /// Puerta del sótano abierta.
    pub const UNLOCKED_BASEMENT_DOOR: u32 = 1 << 6;
    /// Puerta de arriba abierta.
    pub const UNLOCKED_UPSTAIRS_DOOR: u32 = 1 << 7;
    /// Puerta de la Rampa Secreta abierta.
    pub const UNLOCKED_PSS_DOOR: u32 = 1 << 10;
    /// Puerta de Whomp's Fortress abierta.
    pub const UNLOCKED_WF_DOOR: u32 = 1 << 11;
    /// Puerta de Cool, Cool Mountain abierta.
    pub const UNLOCKED_CCM_DOOR: u32 = 1 << 12;
    /// Puerta de Jolly Roger Bay abierta.
    pub const UNLOCKED_JRB_DOOR: u32 = 1 << 13;
    /// Puerta de Bowser in the Dark World abierta.
    pub const UNLOCKED_BITDW_DOOR: u32 = 1 << 14;
    /// Puerta de Bowser in the Fire Sea abierta.
    pub const UNLOCKED_BITFS_DOOR: u32 = 1 << 15;
    /// Puerta de las cincuenta estrellas abierta.
    pub const UNLOCKED_50_STAR_DOOR: u32 = 1 << 20;
}

/// Los diálogos que salen cuando faltan estrellas.
pub mod dialogs {
    /// El genérico: «hace falta abrir esta puerta con estrellas».
    pub const NEED_STARS: u16 = 22;
    /// Falta una llave, teniendo la otra.
    pub const NEED_OTHER_KEY: u16 = 23;
    /// Falta una estrella.
    pub const NEED_1_STAR: u16 = 24;
    /// Faltan tres.
    pub const NEED_3_STARS: u16 = 25;
    /// Faltan ocho.
    pub const NEED_8_STARS: u16 = 26;
    /// Faltan treinta.
    pub const NEED_30_STARS: u16 = 27;
    /// Faltan cincuenta.
    pub const NEED_50_STARS: u16 = 28;
    /// Faltan setenta.
    pub const NEED_70_STARS: u16 = 29;
}

/// Si Mario tira o empuja la puerta.
///
/// Equivalente a `should_push_or_pull_door`.
///
/// # El vector va de Mario a la puerta, y el arco tangente lleva la Z primero
///
/// Los dos detalles se compensarían si se equivocaran los dos a la vez, y por separado dan la
/// respuesta contraria: Mario tiraría de las puertas que debería empujar y aparecería del lado
/// equivocado al cruzarlas.
///
/// El arco es de media vuelta entera —de menos noventa a más noventa grados, **con los dos
/// extremos incluidos**—, así que estar exactamente de lado cuenta como tirar.
#[must_use]
pub fn should_push_or_pull(
    mario_x: f32,
    mario_z: f32,
    door_x: f32,
    door_z: f32,
    door_yaw: i16,
) -> u32 {
    let dx = door_x - mario_x;
    let dz = door_z - mario_z;

    let d_yaw = door_yaw.wrapping_sub(atan2s(dz, dx));

    if (-0x4000..=0x4000).contains(&d_yaw) {
        arg::PULL
    } else {
        arg::PUSH
    }
}

/// Qué bandera de partida marca esta puerta al abrirse.
///
/// Equivalente a `get_door_save_file_flag`. Cero si no marca ninguna.
///
/// # Dos puertas se distinguen por dónde están
///
/// Las de una y tres estrellas van por parejas con el **mismo** requisito, y la referencia las
/// separa por coordenada absoluta: la de la Rampa Secreta está alta, la de Cool, Cool Mountain
/// está en la mitad negativa de X. No hay nada en el objeto que las distinga.
///
/// La de setenta estrellas **no tiene bandera**, y esa es la razón de que nunca ejecute la
/// escena de desbloqueo: la comprobación que la elige exige bandera distinta de cero.
#[must_use]
pub fn door_save_flag(required_stars: u8, door_x: f32, door_y: f32) -> u32 {
    match required_stars {
        1 => {
            if door_y > 500.0 {
                save_flags::UNLOCKED_PSS_DOOR
            } else {
                save_flags::UNLOCKED_WF_DOOR
            }
        }
        3 => {
            if door_x < 0.0 {
                save_flags::UNLOCKED_CCM_DOOR
            } else {
                save_flags::UNLOCKED_JRB_DOOR
            }
        }
        8 => save_flags::UNLOCKED_BITDW_DOOR,
        30 => save_flags::UNLOCKED_BITFS_DOOR,
        50 => save_flags::UNLOCKED_50_STAR_DOOR,
        _ => 0,
    }
}

/// Qué diálogo sale cuando faltan estrellas para esta puerta.
#[must_use]
pub const fn missing_stars_dialog(required_stars: u8) -> u16 {
    match required_stars {
        1 => dialogs::NEED_1_STAR,
        3 => dialogs::NEED_3_STARS,
        8 => dialogs::NEED_8_STARS,
        30 => dialogs::NEED_30_STARS,
        50 => dialogs::NEED_50_STARS,
        70 => dialogs::NEED_70_STARS,
        // Incluida la de cero estrellas, que usa el genérico.
        _ => dialogs::NEED_STARS,
    }
}

/// Cómo se empaqueta el diálogo de estrellas que faltan.
///
/// **Los dieciséis bits altos son el identificador y los bajos cuántas faltan.** Es el único
/// diálogo de toda la cadena de puertas que va empaquetado; los demás pasan el identificador
/// desnudo. La acción de leer lo desempaqueta y saca el número en el cuadro de texto.
#[must_use]
pub const fn pack_star_dialog(dialog: u16, missing: u16) -> u32 {
    ((dialog as u32) << 16) + missing as u32
}

/// Qué hacer al tocar una puerta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorOutcome {
    /// Cruzarla, con la acción y el argumento que toca.
    Enter {
        /// A qué acción pasa Mario.
        action: u32,
        /// Con qué argumento.
        arg: u32,
    },
    /// Quedarse leyendo por qué no se abre.
    Blocked {
        /// Argumento de la acción de leer, ya empaquetado si toca.
        dialog_arg: u32,
    },
    /// No pasa nada: ni se abre ni dice nada.
    Nothing,
}

/// Datos de la puerta que la interacción necesita.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoorInfo {
    /// Posición del objeto.
    pub pos: (f32, f32, f32),
    /// Rumbo del objeto.
    pub yaw: i16,
    /// El byte alto de sus parámetros: estrellas que pide, o número de llave.
    pub param: u8,
    /// Si es una puerta de estrella.
    pub star_door: bool,
    /// Si lleva a otro sitio.
    pub warp: bool,
}

/// Resuelve tocar una puerta.
///
/// Equivalente a `interact_door` e `interact_warp_door`.
///
/// # El orden de las sobrescrituras es la semántica
///
/// Con estrellas de sobra, la acción se decide en cascada y **cada paso pisa al anterior**:
/// primero tirar o empujar, luego «entrar por puerta de estrella» si lo es, y por último
/// «desbloquear» si la puerta tiene bandera y aún no está puesta. La última gana, y por eso
/// desbloquear manda sobre entrar.
///
/// # Y solo pasa andando
///
/// La referencia exige que Mario esté andando o desacelerando. Parado no abre nada — salvo el
/// caso de la puerta de setenta estrellas, que sí entra desde reposo mientras su texto siga en
/// pantalla. Es la puerta final y tiene su propia vía.
#[must_use]
pub fn interact_door(
    door: &DoorInfo,
    save: &SaveFile,
    mario_pos: (f32, f32, f32),
    mario_walking: bool,
    mario_idle: bool,
    showing_door_text: bool,
    actions: &DoorActions,
) -> DoorOutcome {
    let empuje = should_push_or_pull(mario_pos.0, mario_pos.2, door.pos.0, door.pos.2, door.yaw);

    if door.warp {
        return interact_warp_door(door, save, empuje, mario_walking, actions);
    }

    let estrellas = i16::from(save.total_stars());
    let requeridas = i16::from(door.param);

    if mario_walking {
        if estrellas >= requeridas {
            // Cascada: cada paso puede pisar al anterior.
            let mut accion = if empuje & arg::PULL != 0 {
                actions.pulling
            } else {
                actions.pushing
            };

            if door.star_door {
                accion = actions.entering_star_door;
            }

            let bandera = door_save_flag(door.param, door.pos.0, door.pos.1);
            if bandera != 0 && save.flags & bandera == 0 {
                accion = actions.unlocking_star_door;
            }

            return DoorOutcome::Enter {
                action: accion,
                arg: empuje,
            };
        }

        if !showing_door_text {
            let faltan = (requeridas - estrellas).max(0) as u16;
            return DoorOutcome::Blocked {
                dialog_arg: pack_star_dialog(missing_stars_dialog(door.param), faltan),
            };
        }

        return DoorOutcome::Nothing;
    }

    // La vía propia de la puerta final: desde reposo y con su texto todavía en pantalla.
    if mario_idle && showing_door_text && door.param == 70 {
        return DoorOutcome::Enter {
            action: actions.entering_star_door,
            arg: empuje,
        };
    }

    DoorOutcome::Nothing
}

/// Tocar una puerta de aviso.
///
/// # Las dos comprobaciones de llave son independientes
///
/// No son un `if`/`else`: son dos `if` seguidos. Da lo mismo porque una puerta solo lleva un
/// número, pero escribirlas como alternativas perdería que la referencia las evalúa las dos.
///
/// El argumento lleva siempre el bit de aviso, **también cuando la puerta pide una llave que
/// Mario no tiene**: en ese caso la acción no llega a fijarse, pero el argumento ya estaba
/// calculado.
fn interact_warp_door(
    door: &DoorInfo,
    save: &SaveFile,
    empuje: u32,
    mario_walking: bool,
    actions: &DoorActions,
) -> DoorOutcome {
    let argumento = empuje + arg::WARP;

    if !mario_walking {
        return DoorOutcome::Nothing;
    }

    let mut necesita_escena_llave = false;

    // Puerta de arriba (`doorType == 1`, `interaction.c:903-926`): una vez abierta con
    // `UNLOCKED_UPSTAIRS_DOOR`, se cruza directamente sin repetir escena ni volver a pedir llave.
    if door.param == 1 && (save.flags & save_flags::UNLOCKED_UPSTAIRS_DOOR) == 0 {
        if (save.flags & save_flags::HAVE_KEY_2) == 0 {
            return DoorOutcome::Blocked {
                dialog_arg: u32::from(if (save.flags & save_flags::HAVE_KEY_1) != 0 {
                    dialogs::NEED_OTHER_KEY
                } else {
                    dialogs::NEED_STARS
                }),
            };
        }
        necesita_escena_llave = true;
    }

    // Puerta del sótano (`doorType == 2`): pide `HAVE_KEY_1` solo mientras falte `UNLOCKED_BASEMENT_DOOR`.
    if door.param == 2 && (save.flags & save_flags::UNLOCKED_BASEMENT_DOOR) == 0 {
        if (save.flags & save_flags::HAVE_KEY_1) == 0 {
            return DoorOutcome::Blocked {
                dialog_arg: u32::from(if (save.flags & save_flags::HAVE_KEY_2) != 0 {
                    dialogs::NEED_OTHER_KEY
                } else {
                    dialogs::NEED_STARS
                }),
            };
        }
        necesita_escena_llave = true;
    }

    let accion = if necesita_escena_llave {
        actions.unlocking_key_door
    } else if empuje & arg::PULL != 0 {
        actions.pulling
    } else {
        actions.pushing
    };

    DoorOutcome::Enter {
        action: accion,
        arg: argumento,
    }
}

/// Las acciones a las que puede llevar tocar una puerta.
///
/// Van como parámetro y no como constantes de este módulo para que la capa de objetos no
/// tenga que conocer los identificadores de acción de Mario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DoorActions {
    /// Cruzar tirando.
    pub pulling: u32,
    /// Cruzar empujando.
    pub pushing: u32,
    /// Entrar por una puerta de estrella.
    pub entering_star_door: u32,
    /// Abrir una puerta de estrella por primera vez.
    pub unlocking_star_door: u32,
    /// Abrir una puerta con llave.
    pub unlocking_key_door: u32,
}

/// Cuál de las dos banderas de puerta pide el objeto, según cómo se cruce.
///
/// Es lo que Mario le escribe al objeto para que se abra: apertura entera al cruzarla, media
/// al aparecer del otro lado de un aviso.
#[must_use]
pub const fn open_flag(arg: u32, warp: bool) -> u32 {
    match (arg & arg::PULL != 0, warp) {
        (true, false) => door_flags::OPEN_PULL,
        (false, false) => door_flags::OPEN_PUSH,
        (true, true) => door_flags::WARP_PULL,
        (false, true) => door_flags::WARP_PUSH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acciones() -> DoorActions {
        DoorActions {
            pulling: 0x0000_1320,
            pushing: 0x0000_1321,
            entering_star_door: 0x0000_1331,
            unlocking_star_door: 0x0000_132F,
            unlocking_key_door: 0x0000_132E,
        }
    }

    /// Una partida con las estrellas que se pidan.
    fn con_estrellas(n: u8) -> SaveFile {
        let mut save = SaveFile::new();
        let mut quedan = n;
        let mut curso = 0;
        while quedan > 0 && curso < crate::save::COURSE_COUNT {
            let en_este = quedan.min(7);
            save.course_stars[curso] = (1u16 << en_este).wrapping_sub(1) as u8;
            quedan -= en_este;
            curso += 1;
        }
        assert_eq!(
            save.total_stars(),
            n,
            "la partida de prueba debería tener {n}"
        );
        save
    }

    fn puerta(param: u8) -> DoorInfo {
        DoorInfo {
            pos: (0.0, 0.0, 0.0),
            yaw: 0,
            param,
            star_door: false,
            warp: false,
        }
    }

    /// Las banderas de partida son las de la referencia.
    #[test]
    fn las_banderas_son_las_de_la_referencia() {
        assert_eq!(save_flags::HAVE_KEY_1, 0x0000_0010);
        assert_eq!(save_flags::HAVE_KEY_2, 0x0000_0020);
        assert_eq!(save_flags::UNLOCKED_BASEMENT_DOOR, 0x0000_0040);
        assert_eq!(save_flags::UNLOCKED_UPSTAIRS_DOOR, 0x0000_0080);
        assert_eq!(save_flags::UNLOCKED_PSS_DOOR, 0x0000_0400);
        assert_eq!(save_flags::UNLOCKED_WF_DOOR, 0x0000_0800);
        assert_eq!(save_flags::UNLOCKED_CCM_DOOR, 0x0000_1000);
        assert_eq!(save_flags::UNLOCKED_JRB_DOOR, 0x0000_2000);
        assert_eq!(save_flags::UNLOCKED_BITDW_DOOR, 0x0000_4000);
        assert_eq!(save_flags::UNLOCKED_BITFS_DOOR, 0x0000_8000);
        assert_eq!(save_flags::UNLOCKED_50_STAR_DOOR, 0x0010_0000);
    }

    /// **Estar delante de la puerta es tirar; estar detrás, empujar.**
    ///
    /// El vector va de Mario a la puerta y el arco tangente lleva la Z primero. Equivocar solo
    /// uno de los dos da la respuesta contraria en todos los casos.
    #[test]
    fn delante_se_tira_y_detras_se_empuja() {
        // Puerta en el origen mirando a +Z. Mario en -Z: el vector hacia la puerta apunta a
        // +Z, que coincide con su rumbo → tirar.
        assert_eq!(
            should_push_or_pull(0.0, -200.0, 0.0, 0.0, 0),
            arg::PULL,
            "delante se tira"
        );

        // Mario al otro lado.
        assert_eq!(
            should_push_or_pull(0.0, 200.0, 0.0, 0.0, 0),
            arg::PUSH,
            "detrás se empuja"
        );
    }

    /// **Justo de lado cuenta como tirar: el arco incluye sus dos extremos.**
    #[test]
    fn justo_de_lado_cuenta_como_tirar() {
        // Mario a un lado exacto: la diferencia de rumbo es un cuarto de vuelta justo.
        assert_eq!(should_push_or_pull(-200.0, 0.0, 0.0, 0.0, 0), arg::PULL);
        assert_eq!(should_push_or_pull(200.0, 0.0, 0.0, 0.0, 0), arg::PULL);
    }

    /// **Las puertas de una y tres estrellas se separan por dónde están.**
    ///
    /// No hay nada en el objeto que las distinga: la referencia mira la coordenada absoluta.
    #[test]
    fn las_puertas_gemelas_se_separan_por_su_sitio() {
        // Una estrella: arriba es la Rampa Secreta, abajo Whomp's Fortress.
        assert_eq!(door_save_flag(1, 0.0, 614.0), save_flags::UNLOCKED_PSS_DOOR);
        assert_eq!(door_save_flag(1, 0.0, 0.0), save_flags::UNLOCKED_WF_DOOR);

        // Tres: X negativa es Cool, Cool Mountain.
        assert_eq!(
            door_save_flag(3, -2303.0, 0.0),
            save_flags::UNLOCKED_CCM_DOOR
        );
        assert_eq!(
            door_save_flag(3, 1075.0, 0.0),
            save_flags::UNLOCKED_JRB_DOOR
        );
    }

    /// **La puerta de setenta estrellas no tiene bandera.**
    ///
    /// Y esa es la razón de que nunca ejecute la escena de desbloqueo: la comprobación que la
    /// elige exige bandera distinta de cero.
    #[test]
    fn la_puerta_de_setenta_no_tiene_bandera() {
        assert_eq!(door_save_flag(70, 0.0, 0.0), 0);
        assert_eq!(door_save_flag(0, 0.0, 0.0), 0);

        // Y las otras sí.
        for r in [1, 3, 8, 30, 50] {
            assert_ne!(door_save_flag(r, 0.0, 0.0), 0, "{r} estrellas");
        }
    }

    /// **Con estrellas de sobra, desbloquear manda sobre entrar.**
    ///
    /// Son sobrescrituras en cascada y la de desbloquear va la última.
    #[test]
    fn desbloquear_manda_sobre_entrar() {
        let mut p = puerta(8);
        p.star_door = true;
        let save = con_estrellas(8);

        // Sin la bandera puesta: desbloquear.
        let r = interact_door(
            &p,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );
        assert_eq!(
            r,
            DoorOutcome::Enter {
                action: acciones().unlocking_star_door,
                arg: arg::PULL
            }
        );

        // Con la bandera ya puesta: entrar sin más.
        let mut abierta = con_estrellas(8);
        abierta.flags |= save_flags::UNLOCKED_BITDW_DOOR;
        let r = interact_door(
            &p,
            &abierta,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );
        assert_eq!(
            r,
            DoorOutcome::Enter {
                action: acciones().entering_star_door,
                arg: arg::PULL
            }
        );
    }

    /// **Sin estrellas suficientes, sale el diálogo con cuántas faltan.**
    ///
    /// Empaquetado: identificador arriba, número abajo. Es el único de la cadena que va así.
    #[test]
    fn sin_estrellas_dice_cuantas_faltan() {
        let p = puerta(8);
        let save = SaveFile::new();

        let r = interact_door(
            &p,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );

        assert_eq!(
            r,
            DoorOutcome::Blocked {
                dialog_arg: pack_star_dialog(dialogs::NEED_8_STARS, 8)
            }
        );

        // Y desempaquetado da las dos mitades.
        let DoorOutcome::Blocked { dialog_arg } = r else {
            panic!("debería estar bloqueada");
        };
        assert_eq!(dialog_arg >> 16, u32::from(dialogs::NEED_8_STARS));
        assert_eq!(dialog_arg & 0xFFFF, 8, "faltan las ocho");
    }

    /// Con el texto ya en pantalla no se repite.
    #[test]
    fn con_el_texto_ya_en_pantalla_no_se_repite() {
        let p = puerta(8);
        let save = SaveFile::new();

        let r = interact_door(
            &p,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            true,
            &acciones(),
        );
        assert_eq!(r, DoorOutcome::Nothing);
    }

    /// **Parado no se abre ninguna puerta, salvo la de setenta estrellas.**
    #[test]
    fn parado_solo_se_abre_la_de_setenta() {
        // Estrellas de sobra para todas.
        let save = con_estrellas(120);

        let normal = puerta(8);
        assert_eq!(
            interact_door(
                &normal,
                &save,
                (0.0, 0.0, -200.0),
                false,
                true,
                true,
                &acciones()
            ),
            DoorOutcome::Nothing,
            "una puerta normal no se abre desde reposo"
        );

        let mut final_ = puerta(70);
        final_.star_door = true;
        let r = interact_door(
            &final_,
            &save,
            (0.0, 0.0, -200.0),
            false,
            true,
            true,
            &acciones(),
        );
        assert_eq!(
            r,
            DoorOutcome::Enter {
                action: acciones().entering_star_door,
                arg: arg::PULL
            },
            "la final sí, con su texto en pantalla"
        );
    }

    /// **Una puerta de aviso añade el bit que la distingue; una normal no.**
    ///
    /// Es lo único que hace que una lleve a otro sitio y la otra solo se abra.
    #[test]
    fn solo_la_puerta_de_aviso_lleva_el_bit_de_aviso() {
        let save = SaveFile::new();

        let normal = puerta(0);
        let r = interact_door(
            &normal,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );
        let DoorOutcome::Enter { arg: a, .. } = r else {
            panic!("debería abrirse");
        };
        assert_eq!(
            a & arg::WARP,
            0,
            "una puerta normal no lleva a ningún sitio"
        );

        let mut aviso = puerta(0);
        aviso.warp = true;
        let r = interact_door(
            &aviso,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );
        let DoorOutcome::Enter { arg: a, .. } = r else {
            panic!("debería abrirse");
        };
        assert_ne!(a & arg::WARP, 0, "la de aviso sí");
    }

    /// **Sin la llave, la puerta con llave dice cuál falta.**
    ///
    /// Y el diálogo cambia según si tiene la otra: es la pista de que hay dos.
    #[test]
    fn sin_llave_la_puerta_dice_cual_falta() {
        let mut arriba = puerta(1);
        arriba.warp = true;

        // Sin ninguna llave: el genérico.
        let vacia = SaveFile::new();
        assert_eq!(
            interact_door(
                &arriba,
                &vacia,
                (0.0, 0.0, -200.0),
                true,
                false,
                false,
                &acciones()
            ),
            DoorOutcome::Blocked {
                dialog_arg: u32::from(dialogs::NEED_STARS)
            }
        );

        // Con la otra llave: el que dice que falta esta.
        let mut con_otra = SaveFile::new();
        con_otra.flags |= save_flags::HAVE_KEY_1;
        assert_eq!(
            interact_door(
                &arriba,
                &con_otra,
                (0.0, 0.0, -200.0),
                true,
                false,
                false,
                &acciones()
            ),
            DoorOutcome::Blocked {
                dialog_arg: u32::from(dialogs::NEED_OTHER_KEY)
            }
        );
    }

    /// **Con la llave, la escena de abrirla pisa la elección de empujar o tirar.**
    #[test]
    fn con_la_llave_la_escena_pisa_el_empuje() {
        let mut arriba = puerta(1);
        arriba.warp = true;

        let mut save = SaveFile::new();
        save.flags |= save_flags::HAVE_KEY_2;

        let r = interact_door(
            &arriba,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );

        assert_eq!(
            r,
            DoorOutcome::Enter {
                action: acciones().unlocking_key_door,
                arg: arg::PULL + arg::WARP
            },
            "la acción es la de abrir, pero el argumento conserva el empuje"
        );
    }

    /// La bandera que se le pide al objeto depende de cómo se cruce.
    #[test]
    fn la_bandera_que_se_pide_depende_de_como_se_cruce() {
        assert_eq!(open_flag(arg::PULL, false), door_flags::OPEN_PULL);
        assert_eq!(open_flag(arg::PUSH, false), door_flags::OPEN_PUSH);
        assert_eq!(open_flag(arg::PULL, true), door_flags::WARP_PULL);
        assert_eq!(open_flag(arg::PUSH, true), door_flags::WARP_PUSH);
    }

    #[test]
    fn puerta_con_llave_ya_desbloqueada_pasa_sin_escena_ni_llave() {
        let mut sotano = puerta(2);
        sotano.warp = true;
        let mut save = SaveFile::new();
        save.flags |= save_flags::UNLOCKED_BASEMENT_DOOR;

        let r = interact_door(
            &sotano,
            &save,
            (0.0, 0.0, -200.0),
            true,
            false,
            false,
            &acciones(),
        );
        assert_eq!(
            r,
            DoorOutcome::Enter {
                action: acciones().pulling,
                arg: arg::PULL + arg::WARP
            }
        );
    }
}
