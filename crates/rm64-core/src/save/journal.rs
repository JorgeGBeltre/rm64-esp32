//! Cómo sobrevive una partida a un corte de corriente.
//!
//! # El problema que resuelve
//!
//! La flash NOR **no se puede reescribir**: un bit puede pasar de uno a cero, pero para
//! volver a uno hay que borrar un sector entero de cuatro kilobytes. Guardar la partida
//! sobrescribiendo el mismo sitio significa borrar y volver a escribir, y si la corriente se
//! va en medio no queda ni la vieja ni la nueva.
//!
//! # Cómo lo resuelve: escribir al lado, no encima
//!
//! El sector se trata como un cuaderno: cada guardado escribe un registro nuevo en el primer
//! hueco libre y el anterior se queda intacto. Al arrancar se lee **el último válido**. Solo
//! cuando el cuaderno se llena hay que borrar, y entonces se empieza de nuevo.
//!
//! Sesenta y cuatro registros por sector significa **un borrado cada sesenta y cuatro
//! partidas guardadas** en vez de uno por partida. En una flash que aguanta del orden de cien
//! mil borrados, eso es la diferencia entre gastarla y no notarla.
//!
//! # Y la validación es la de la referencia
//!
//! Cada registro lleva magia y suma de comprobación al final, con el mismo algoritmo que la
//! N64: **la suma cubre todo menos sus propios dos bytes**, magia incluida. Un registro a
//! medio escribir no valida y se salta; el anterior sigue ahí.

use super::{SaveFile, SAVE_MAGIC};
use bytemuck::{Pod, Zeroable};

/// Cuántos bytes ocupa un registro.
///
/// Es el tamaño de la partida más su firma. Sesenta y cuatro entra sesenta y cuatro veces
/// justas en un sector, que no es casualidad: se eligió así.
pub const RECORD_SIZE: usize = core::mem::size_of::<SaveFile>();

/// Tamaño del sector de borrado de la flash NOR.
///
/// Cuatro kilobytes. No es configurable: es lo que borra el hardware de una vez.
pub const SECTOR_SIZE: usize = 4096;

/// Cuántas partidas caben en un sector antes de tener que borrarlo.
pub const RECORDS_PER_SECTOR: usize = SECTOR_SIZE / RECORD_SIZE;

/// El valor de un byte de flash recién borrada.
///
/// Todo a unos. Es lo que permite distinguir un hueco libre de un registro escrito **sin
/// llevar la cuenta aparte**: la cuenta también habría que guardarla en algún sitio.
pub const ERASED: u8 = 0xFF;

/// La firma que cierra un registro.
///
/// Cuatro bytes al final: magia y suma. Mismo esquema que la N64, que pone la magia en los dos
/// bytes anteriores a la suma.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Signature {
    /// Marca de que esto es un registro de partida.
    pub magic: u16,
    /// Suma de comprobación de todo lo anterior.
    pub checksum: u16,
}

/// La magia de un registro de partida.
///
/// La de la referencia es `0x4441`, que son las letras «DA» leídas como entero grande. Aquí se
/// conservan los dos últimos bytes de la nuestra por lo mismo: que un sector con basura no se
/// confunda con una partida.
pub const RECORD_MAGIC: u16 = u16::from_le_bytes([SAVE_MAGIC[2], SAVE_MAGIC[3]]);

/// Suma de comprobación de un bloque.
///
/// Equivalente a `calc_checksum`. **Suma bytes sueltos y descarta el acarreo**, que es una
/// comprobación floja: detecta un byte cambiado pero no dos bytes intercambiados. Es la de la
/// referencia y se conserva; la flash ya trae su propia comprobación por debajo.
///
/// Cubre todo el bloque **menos sus dos últimos bytes**, que son donde vive la propia suma. La
/// magia sí entra.
#[must_use]
pub fn checksum(block: &[u8]) -> u16 {
    let hasta = block.len().saturating_sub(2);
    let mut suma = 0_u16;
    for &b in &block[..hasta] {
        suma = suma.wrapping_add(u16::from(b));
    }
    suma
}

/// Escribe la firma al final de un bloque.
///
/// Devuelve si cupo. La firma ocupa los últimos cuatro bytes.
pub fn sign(block: &mut [u8]) -> bool {
    if block.len() < 4 {
        return false;
    }

    let n = block.len();
    block[n - 4..n - 2].copy_from_slice(&RECORD_MAGIC.to_le_bytes());

    // La suma se calcula **con la magia ya puesta**: entra en el total.
    let suma = checksum(block);
    block[n - 2..].copy_from_slice(&suma.to_le_bytes());

    true
}

/// Si un bloque tiene firma válida.
///
/// Equivalente a `verify_save_block_signature`. Comprueba magia **y** suma: una sola de las
/// dos dejaría pasar un sector recién borrado, que es todo unos y tiene una suma consistente
/// consigo mismo.
#[must_use]
pub fn verify(block: &[u8]) -> bool {
    if block.len() < 4 {
        return false;
    }

    let n = block.len();
    let magia = u16::from_le_bytes([block[n - 4], block[n - 3]]);
    if magia != RECORD_MAGIC {
        return false;
    }

    let suma = u16::from_le_bytes([block[n - 2], block[n - 1]]);
    suma == checksum(block)
}

/// Si un trozo de sector está sin escribir.
#[must_use]
pub fn is_erased(block: &[u8]) -> bool {
    block.iter().all(|&b| b == ERASED)
}

/// Qué hay que hacer para guardar la partida siguiente.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WritePlan {
    /// Escribir en este desplazamiento del sector, sin borrar nada.
    Append {
        /// Byte del sector donde empieza el registro.
        offset: usize,
    },
    /// El cuaderno está lleno: hay que borrar el sector y empezar de cero.
    ///
    /// **Es el único momento en que una partida corre peligro**: entre el borrado y la
    /// escritura no hay nada válido en el sector. Sesenta y tres de cada sesenta y cuatro
    /// guardados no pasan por aquí.
    EraseFirst,
}

/// Dónde escribir el próximo registro.
///
/// Busca el primer hueco sin escribir. Si no hay ninguno, toca borrar.
#[must_use]
pub fn plan_write(sector: &[u8]) -> WritePlan {
    for i in 0..RECORDS_PER_SECTOR {
        let inicio = i * RECORD_SIZE;
        let fin = inicio + RECORD_SIZE;
        if fin > sector.len() {
            break;
        }
        if is_erased(&sector[inicio..fin]) {
            return WritePlan::Append { offset: inicio };
        }
    }

    WritePlan::EraseFirst
}

/// La partida más reciente que hay en el sector.
///
/// # El último válido, no el último escrito
///
/// Se recorre entero y se devuelve el último que valide. Un registro a medio escribir —porque
/// se fue la corriente— no valida y **se salta**, así que la partida buena de antes sigue
/// siendo la que se carga. Parar en el primer registro inválido perdería todo lo que hubiera
/// detrás.
#[must_use]
pub fn find_latest(sector: &[u8]) -> Option<SaveFile> {
    let mut ultima = None;

    for i in 0..RECORDS_PER_SECTOR {
        let inicio = i * RECORD_SIZE;
        let fin = inicio + RECORD_SIZE;
        if fin > sector.len() {
            break;
        }

        let bloque = &sector[inicio..fin];
        if !verify(bloque) {
            continue;
        }

        // **La firma se borra al cargar.** No es estado del juego: es cómo se guardó. Si se
        // dejara puesta, una partida cargada no sería igual a la misma partida antes de
        // guardarla, y cualquier comparación de partidas daría distinto por un detalle de
        // almacenamiento.
        let mut limpio = [0_u8; RECORD_SIZE];
        limpio.copy_from_slice(bloque);
        let n = limpio.len();
        limpio[n - 4..].fill(0);

        ultima = bytemuck::try_from_bytes::<SaveFile>(&limpio).ok().copied();
    }

    ultima
}

/// Prepara una partida para escribirla: la serializa y la firma.
#[must_use]
pub fn encode(save: &SaveFile) -> [u8; RECORD_SIZE] {
    let mut bytes = [0_u8; RECORD_SIZE];
    bytes.copy_from_slice(bytemuck::bytes_of(save));
    sign(&mut bytes);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un sector recién borrado.
    fn sector_vacio() -> [u8; SECTOR_SIZE] {
        [ERASED; SECTOR_SIZE]
    }

    /// **Sesenta y cuatro partidas por sector.**
    ///
    /// Es lo que convierte un borrado por guardado en uno por cada sesenta y cuatro.
    #[test]
    fn caben_sesenta_y_cuatro_partidas_por_sector() {
        assert_eq!(RECORD_SIZE, 64);
        assert_eq!(SECTOR_SIZE, 4096);
        assert_eq!(RECORDS_PER_SECTOR, 64);
        assert_eq!(RECORDS_PER_SECTOR * RECORD_SIZE, SECTOR_SIZE, "sin sobras");
    }

    /// **La suma cubre todo menos sus propios dos bytes, y la magia entra.**
    #[test]
    fn la_suma_cubre_todo_menos_a_si_misma() {
        let mut bloque = [0_u8; 8];
        bloque[0] = 1;
        bloque[1] = 2;

        // Con los dos últimos bytes a cero o a lo que sea, la suma no cambia.
        assert_eq!(checksum(&bloque), 3);
        bloque[6] = 0xFF;
        bloque[7] = 0xFF;
        assert_eq!(checksum(&bloque), 3, "los dos últimos no entran");

        // Pero el cuarto por el final —la magia— sí.
        bloque[4] = 10;
        assert_eq!(checksum(&bloque), 13);
    }

    /// Firmar y verificar se entienden.
    #[test]
    fn firmar_y_verificar_se_entienden() {
        let save = SaveFile::new();
        let bytes = encode(&save);

        assert!(verify(&bytes));
    }

    /// **Un byte cambiado invalida el registro.**
    #[test]
    fn un_byte_cambiado_invalida_el_registro() {
        let save = SaveFile::new();
        let mut bytes = encode(&save);

        bytes[10] ^= 0x01;

        assert!(!verify(&bytes), "la suma debería cazarlo");
    }

    /// **Un sector recién borrado no se confunde con una partida.**
    ///
    /// Es lo que obliga a comprobar la magia además de la suma: todo unos tiene una suma
    /// consistente consigo misma.
    #[test]
    fn un_sector_borrado_no_es_una_partida() {
        let borrado = [ERASED; RECORD_SIZE];
        assert!(!verify(&borrado));
        assert!(is_erased(&borrado));
    }

    /// **La primera partida va al principio del sector.**
    #[test]
    fn la_primera_partida_va_al_principio() {
        let sector = sector_vacio();
        assert_eq!(plan_write(&sector), WritePlan::Append { offset: 0 });
        assert_eq!(find_latest(&sector), None, "y no hay nada que cargar");
    }

    /// **Cada guardado va al hueco siguiente.**
    #[test]
    fn cada_guardado_va_al_hueco_siguiente() {
        let mut sector = sector_vacio();
        let mut save = SaveFile::new();

        for i in 0..5 {
            let WritePlan::Append { offset } = plan_write(&sector) else {
                panic!("debería caber");
            };
            assert_eq!(offset, i * RECORD_SIZE);

            save.collect_star(i, 0);
            sector[offset..offset + RECORD_SIZE].copy_from_slice(&encode(&save));
        }

        let cargada = find_latest(&sector).expect("hay partida");
        assert_eq!(cargada.total_stars(), 5, "se carga la última");
    }

    /// **Al llenarse el cuaderno toca borrar.**
    #[test]
    fn al_llenarse_toca_borrar() {
        let mut sector = sector_vacio();
        let save = SaveFile::new();

        for i in 0..RECORDS_PER_SECTOR {
            let o = i * RECORD_SIZE;
            sector[o..o + RECORD_SIZE].copy_from_slice(&encode(&save));
        }

        assert_eq!(plan_write(&sector), WritePlan::EraseFirst);
    }

    /// **Un guardado interrumpido no se lleva por delante el anterior.**
    ///
    /// Es la razón de ser de todo esto: el registro a medias no valida, se salta, y la partida
    /// buena de antes sigue siendo la que se carga.
    #[test]
    fn un_guardado_interrumpido_no_pierde_el_anterior() {
        let mut sector = sector_vacio();

        let mut buena = SaveFile::new();
        buena.collect_star(0, 0);
        buena.collect_star(0, 1);
        sector[..RECORD_SIZE].copy_from_slice(&encode(&buena));

        // Y ahora un guardado que se corta a la mitad: se escribió media partida y el resto
        // se quedó sin escribir.
        let mut siguiente = buena;
        siguiente.collect_star(1, 0);
        let bytes = encode(&siguiente);
        sector[RECORD_SIZE..RECORD_SIZE + 30].copy_from_slice(&bytes[..30]);

        let cargada = find_latest(&sector).expect("debería quedar la buena");
        assert_eq!(cargada.total_stars(), 2, "la de antes, entera");
    }

    /// **Un registro roto en medio no oculta los de detrás.**
    ///
    /// Parar en el primer inválido perdería todo lo posterior. Se recorre entero.
    #[test]
    fn un_registro_roto_en_medio_no_oculta_los_de_detras() {
        let mut sector = sector_vacio();
        let mut save = SaveFile::new();

        save.collect_star(0, 0);
        sector[..RECORD_SIZE].copy_from_slice(&encode(&save));

        // El segundo, corrupto.
        save.collect_star(0, 1);
        let mut roto = encode(&save);
        roto[5] ^= 0xFF;
        sector[RECORD_SIZE..2 * RECORD_SIZE].copy_from_slice(&roto);

        // Y el tercero, bueno.
        save.collect_star(0, 2);
        sector[2 * RECORD_SIZE..3 * RECORD_SIZE].copy_from_slice(&encode(&save));

        let cargada = find_latest(&sector).expect("hay partida");
        assert_eq!(
            cargada.total_stars(),
            3,
            "la tercera, que es la última válida"
        );
    }

    /// La partida cargada es exactamente la que se guardó.
    #[test]
    fn lo_que_se_guarda_es_lo_que_se_carga() {
        let mut sector = sector_vacio();

        let mut save = SaveFile::new();
        save.collect_star(3, 4);
        save.collect_star(7, 0);
        save.flags |= super::super::SAVE_FLAG_CAP_ON_KLEPTO;
        save.course_coin_scores[3] = 87;

        sector[..RECORD_SIZE].copy_from_slice(&encode(&save));

        let cargada = find_latest(&sector).expect("hay partida");
        assert_eq!(cargada.course_stars, save.course_stars);
        assert_eq!(cargada.flags, save.flags);
        assert_eq!(cargada.course_coin_scores, save.course_coin_scores);
    }
}
