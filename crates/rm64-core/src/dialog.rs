//! El diálogo que suelta Peach al cruzar un hito de estrellas.
//!
//! Reimplementación de `get_star_collection_dialog` (`game/mario_actions_cutscene.c`). Ver
//! ADR-002.
//!
//! # Se dispara al cruzar el umbral, no al superarlo
//!
//! La condición mira **dos** números: cuántas estrellas había la última vez que se consultó y
//! cuántas hay ahora. Solo salta si el umbral queda entre medias. Por eso la carta de las
//! treinta estrellas aparece **una vez** y no cada vez que sales de un curso con treinta o más.
//!
//! Y por eso consultar tiene un efecto secundario obligatorio: la marca se adelanta al valor
//! actual **siempre**, se haya devuelto diálogo o no. Consultar dos veces nunca repite.

/// Cuántos hitos de estrellas hay.
pub const STAR_MILESTONES: usize = 6;

/// El primer identificador de diálogo de la serie.
///
/// Los seis van seguidos: `141 + índice`. La enumeración de diálogos de la referencia solo
/// declara un valor explícito —el «ninguno», que vale menos uno—, así que `DIALOG_NNN` vale
/// exactamente NNN.
pub const FIRST_STAR_DIALOG: u16 = 141;

/// Los umbrales, en el orden en que se comprueban.
///
/// **El orden importa**: se devuelve el primero que cumple y se corta. Con la marca muy
/// atrasada y muchas estrellas de golpe, sale el más bajo de los cruzados, no el más alto.
pub static STAR_THRESHOLDS: [u8; STAR_MILESTONES] = [1, 3, 8, 30, 50, 70];

/// No hay diálogo que mostrar.
///
/// **Cero, que es también un identificador de diálogo válido** en la referencia. El código
/// original lo trata como booleano y aquí se conserva la ambigüedad para no divergir: usar un
/// centinela propio obligaría a traducir en los dos sentidos y a acertar siempre.
pub const NO_DIALOG: u16 = 0;

/// Qué diálogo toca, y adelanta la marca.
///
/// Equivalente a `get_star_collection_dialog`. Devuelve [`NO_DIALOG`] si no se cruzó ningún
/// umbral.
///
/// La comparación es **estricta por la izquierda y no estricta por la derecha**: el umbral
/// tiene que quedar por encima de la marca y en el valor actual o por debajo. Igualar los dos
/// operadores cambiaría qué se dispara al llegar justo al umbral.
pub fn star_collection_dialog(prev_stars: &mut i16, num_stars: i16) -> u16 {
    let mut dialogo = NO_DIALOG;

    for (i, &umbral) in STAR_THRESHOLDS.iter().enumerate() {
        let req = i16::from(umbral);
        if *prev_stars < req && num_stars >= req {
            dialogo = FIRST_STAR_DIALOG + i as u16;
            break;
        }
    }

    // **Siempre**, se haya devuelto diálogo o no. Es lo que impide que se repita.
    *prev_stars = num_stars;

    dialogo
}

/// «No hay diálogo abierto». Valor de `DIALOG_NONE`.
///
/// **Menos uno, no cero.** El cero es un identificador de diálogo válido, así que la
/// comprobación de la referencia es «mayor o igual que cero», no «distinto de cero».
pub const DIALOG_NONE: i16 = -1;

/// Cuánto gira la cabeza de Mario por frame mientras lee.
///
/// Se le resta ocho veces al contador de la acción y luego se le suma otras ocho: Mario
/// levanta la vista, lee, y la baja. **El contador da la vuelta** —es de dieciséis bits sin
/// signo y se le resta desde cero— y el resultado se interpreta con signo. Esa vuelta es la
/// que produce el ángulo negativo; corregirla dejaría a Mario mirando al suelo.
pub const HEAD_TURN_STEP: u16 = 1024;

/// Los estados de la acción de leer.
///
/// # Es una cadena de condicionales, no un selector
///
/// No hay `switch` y por tanto no hay encadenamiento posible: cada frame entra por una sola
/// rama. Y el contador de estado **se incrementa antes de compararse**, así que en el primer
/// frame ya vale uno: el estado cero no existe.
pub mod reading_states {
    /// Aquí se para el tiempo.
    pub const TIME_STOP: u16 = 2;
    /// Hasta aquí Mario levanta la vista. Ocho frames: del uno al ocho.
    pub const LOOK_UP_END: u16 = 9;
    /// Aquí se abre el cuadro de texto.
    pub const OPEN_BOX: u16 = 9;
    /// Aquí se espera a que el jugador lo cierre.
    pub const WAIT: u16 = 10;
    /// Hasta aquí Mario baja la vista. Otros ocho frames: del once al dieciocho.
    pub const LOOK_DOWN_END: u16 = 19;
    /// Y aquí termina.
    ///
    /// **Entre el diecinueve y el veinticuatro no pasa nada**: seis frames en los que ninguna
    /// rama de la cadena casa. No es un descuido que convenga arreglar — son seis frames de
    /// pausa que se ven.
    pub const FINISH: u16 = 25;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los umbrales y los identificadores son los de la referencia.
    #[test]
    fn los_umbrales_son_los_de_la_referencia() {
        assert_eq!(STAR_THRESHOLDS, [1, 3, 8, 30, 50, 70]);
        assert_eq!(FIRST_STAR_DIALOG, 141);

        // Y los seis identificadores van seguidos.
        let mut prev = 0;
        assert_eq!(star_collection_dialog(&mut prev, 1), 141);
        let mut prev = 2;
        assert_eq!(star_collection_dialog(&mut prev, 3), 142);
        let mut prev = 69;
        assert_eq!(star_collection_dialog(&mut prev, 70), 146);
    }

    /// **El diálogo salta al cruzar el umbral, no por estar por encima.**
    #[test]
    fn el_dialogo_salta_al_cruzar_no_al_superar() {
        // Cruzando el ocho: salta.
        let mut prev = 7;
        assert_eq!(star_collection_dialog(&mut prev, 8), 143);

        // Ya por encima: no salta.
        let mut prev = 8;
        assert_eq!(star_collection_dialog(&mut prev, 12), NO_DIALOG);

        let mut prev = 40;
        assert_eq!(star_collection_dialog(&mut prev, 45), NO_DIALOG);
    }

    /// **Consultar adelanta la marca aunque no haya diálogo.**
    ///
    /// Es lo que impide que la misma carta salga dos veces seguidas.
    #[test]
    fn consultar_adelanta_la_marca_siempre() {
        let mut prev = 0;
        star_collection_dialog(&mut prev, 5);
        assert_eq!(prev, 5, "con diálogo, se adelanta");

        let mut prev = 10;
        star_collection_dialog(&mut prev, 12);
        assert_eq!(prev, 12, "y sin diálogo, también");

        // Y por eso el segundo intento con lo mismo no repite.
        let mut prev = 0;
        assert_eq!(star_collection_dialog(&mut prev, 30), 141, "cruza varios");
        assert_eq!(star_collection_dialog(&mut prev, 30), NO_DIALOG);
    }

    /// **Cruzando varios umbrales de golpe sale el más bajo, no el más alto.**
    ///
    /// El bucle devuelve el primero que cumple y corta. Recorrerlo al revés daría la carta de
    /// las setenta estrellas a quien acaba de coger la primera.
    #[test]
    fn cruzando_varios_sale_el_mas_bajo() {
        let mut prev = 0;
        assert_eq!(
            star_collection_dialog(&mut prev, 120),
            141,
            "de cero a ciento veinte sale el de una estrella"
        );
    }

    /// **La comparación es estricta por la izquierda y no por la derecha.**
    ///
    /// Con la marca justo en el umbral no salta; con las estrellas justo en el umbral, sí.
    #[test]
    fn la_asimetria_de_los_operadores_importa() {
        // Marca justo en el umbral: no cuenta como cruzarlo.
        let mut prev = 30;
        assert_eq!(star_collection_dialog(&mut prev, 30), NO_DIALOG);

        // Estrellas justo en el umbral: sí cuenta.
        let mut prev = 29;
        assert_eq!(star_collection_dialog(&mut prev, 30), 144);
    }

    /// Perder estrellas no dispara nada y deja la marca donde toca.
    #[test]
    fn retroceder_no_dispara_nada() {
        let mut prev = 50;
        assert_eq!(star_collection_dialog(&mut prev, 20), NO_DIALOG);
        assert_eq!(prev, 20, "la marca sigue al valor, aunque baje");
    }
}
