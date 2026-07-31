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
//!
//! # Por qué además hay un número de generación
//!
//! «El último válido» se dedujo primero del **orden de las ranuras**, y eso solo vale mientras
//! el sector esté entero borrado o escrito de principio a fin. El guardado que llena el
//! cuaderno rompe esa premisa: borra el sector —decenas de milisegundos, la ventana de corte
//! más larga de toda la operación, mucho más que programar sesenta y cuatro bytes— y escribe en
//! la ranura cero.
//!
//! Si la corriente se va en mitad de ese borrado, pueden quedar las ranuras bajas a unos y
//! alguna alta con su registro viejo todavía legible. Al arrancar, la ranura alta es «la
//! última» por índice, y el juego **resucitaría una partida de hasta sesenta y cuatro guardados
//! atrás** sin decir nada. Es el peor fallo posible de un sistema de guardado: silencioso y
//! plausible.
//!
//! Con un contador que sube en cada registro y no se reinicia al borrar, el más reciente es el
//! de generación mayor, esté en la ranura que esté.
//!
//! # El pie del registro no es parte de la partida
//!
//! Los seis últimos bytes son generación, magia y suma. Son **cómo se guardó**, no qué se
//! guardó, así que al cargar se ponen a cero: una partida cargada tiene que salir idéntica a la
//! que se guardó, y no «igual salvo tres detalles de almacenamiento».

use super::{SaveFile, SAVE_MAGIC};
use bytemuck::{Pod, Zeroable};

/// Cuántos bytes ocupa un registro.
///
/// **Es exactamente el tamaño de la partida**, no el tamaño más el pie: el pie se escribe
/// DENTRO, sobre los seis últimos bytes de la estructura, que hoy caen en su relleno. Sesenta
/// y cuatro entra sesenta y cuatro veces justas en un sector, que no es casualidad: se eligió
/// así.
pub const RECORD_SIZE: usize = core::mem::size_of::<SaveFile>();

/// Cuántos bytes del final del registro NO son partida.
///
/// Generación, magia y suma. Ver [`Footer`].
pub const FOOTER_SIZE: usize = core::mem::size_of::<Footer>();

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

/// El pie que cierra un registro.
///
/// Seis bytes al final. Los cuatro últimos son el esquema de la N64 —magia y luego suma—; la
/// generación va delante porque **tiene que entrar en la suma**: si quedara fuera, un contador
/// corrupto pasaría la validación y elegiría la partida equivocada, que es peor que no tenerlo.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Footer {
    /// Cuál de todos los registros del sector es el más reciente. Ver la nota del módulo.
    pub seq: u16,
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

/// Escribe el pie al final de un bloque: generación, magia y suma.
///
/// Devuelve si cupo.
pub fn sign(block: &mut [u8], seq: u16) -> bool {
    if block.len() < FOOTER_SIZE {
        return false;
    }

    let n = block.len();
    block[n - 6..n - 4].copy_from_slice(&seq.to_le_bytes());
    block[n - 4..n - 2].copy_from_slice(&RECORD_MAGIC.to_le_bytes());

    // La suma se calcula **con generación y magia ya puestas**: las dos entran en el total.
    let suma = checksum(block);
    block[n - 2..].copy_from_slice(&suma.to_le_bytes());

    true
}

/// La generación de un registro, sin comprobar que sea válido.
///
/// Quien la llame debe haber pasado antes por [`verify`]: en un bloque sin validar, estos dos
/// bytes son basura.
#[must_use]
pub fn seq_of(block: &[u8]) -> u16 {
    if block.len() < FOOTER_SIZE {
        return 0;
    }
    let n = block.len();
    u16::from_le_bytes([block[n - 6], block[n - 5]])
}

/// Si `a` es más reciente que `b`.
///
/// **Resta envolvente y no comparación directa.** El contador da la vuelta a los sesenta y
/// cinco mil guardados, y con `>` a secas la partida de la generación 0 parecería más vieja que
/// la 65535 justo después de la vuelta. Como en un sector caben sesenta y cuatro registros, la
/// distancia real entre dos generaciones vivas nunca pasa de sesenta y tres, así que el signo
/// de la resta es siempre concluyente.
#[must_use]
pub fn mas_reciente(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) > 0
}

/// Si un bloque tiene firma válida.
///
/// Equivalente a `verify_save_block_signature`. Comprueba magia **y** suma: una sola de las
/// dos dejaría pasar un sector recién borrado, que es todo unos y tiene una suma consistente
/// consigo mismo.
#[must_use]
pub fn verify(block: &[u8]) -> bool {
    if block.len() < FOOTER_SIZE {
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

/// La generación del registro más reciente que haya en el sector.
///
/// `None` si no hay ninguno válido, que es lo que pasa la primera vez.
#[must_use]
pub fn latest_seq(sector: &[u8]) -> Option<u16> {
    let mut mejor: Option<u16> = None;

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

        let s = seq_of(bloque);
        if mejor.is_none_or(|m| mas_reciente(s, m)) {
            mejor = Some(s);
        }
    }

    mejor
}

/// Qué generación le toca al próximo registro.
///
/// **No se reinicia al borrar el sector**, y ahí está toda la gracia: es lo que permite que el
/// registro escrito justo después de un borrado gane a los que hayan sobrevivido a un borrado
/// interrumpido.
#[must_use]
pub fn next_seq(sector: &[u8]) -> u16 {
    latest_seq(sector).map_or(0, |s| s.wrapping_add(1))
}

/// La partida más reciente que hay en el sector.
///
/// # El de generación mayor, no el de ranura mayor
///
/// Se recorre el sector entero y gana el registro válido con la generación más alta. Un
/// registro a medio escribir —porque se fue la corriente— no valida y **se salta**, así que la
/// partida buena de antes sigue siendo la que se carga.
///
/// Elegir por ranura sería más simple y estaría mal en el único caso que importa: ver la nota
/// del módulo sobre el borrado interrumpido.
#[must_use]
pub fn find_latest(sector: &[u8]) -> Option<SaveFile> {
    let mut mejor: Option<(u16, SaveFile)> = None;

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

        let s = seq_of(bloque);
        if mejor.is_some_and(|(m, _)| !mas_reciente(s, m)) {
            continue;
        }

        // **El pie se borra al cargar.** No es estado del juego: es cómo se guardó. Si se
        // dejara puesto, una partida cargada no sería igual a la misma partida antes de
        // guardarla, y cualquier comparación de partidas daría distinto por un detalle de
        // almacenamiento.
        let mut limpio = [0_u8; RECORD_SIZE];
        limpio.copy_from_slice(bloque);
        let n = limpio.len();
        limpio[n - FOOTER_SIZE..].fill(0);

        // `pod_read_unaligned` y no `from_bytes`: `SaveFile` pide alineación de cuatro y un
        // `[u8; 64]` de pila solo la tiene por casualidad. Con la versión alineada, el día que
        // el compilador decida otra cosa la partida no se cargaría —y el fallo sería devolver
        // «no hay partida», que es indistinguible de una consola nueva.
        mejor = Some((s, bytemuck::pod_read_unaligned::<SaveFile>(&limpio)));
    }

    mejor.map(|(_, f)| f)
}

/// Prepara una partida para escribirla: la serializa y le pone el pie.
///
/// La generación la decide quien escribe, no la partida: es un dato del cuaderno. Ver
/// [`next_seq`].
#[must_use]
pub fn encode(save: &SaveFile, seq: u16) -> [u8; RECORD_SIZE] {
    let mut bytes = [0_u8; RECORD_SIZE];
    bytes.copy_from_slice(bytemuck::bytes_of(save));
    sign(&mut bytes, seq);
    bytes
}

/// Que el pie quepa dentro del relleno de `SaveFile` y no pise ningún campo real.
///
/// **Esta es la guarda que falta si solo se comprueba el tamaño.** Alguien puede convertir
/// cuatro bytes del relleno en un campo de verdad —unas monedas, un curso— sin que el tamaño
/// cambie: compilaría, `sign` machacaría ese campo al guardar y `find_latest` lo devolvería a
/// cero al cargar, en silencio. Aquí se cae la compilación.
const _: () = {
    assert!(RECORD_SIZE == 64);
    assert!(FOOTER_SIZE == 6);
    assert!(
        SECTOR_SIZE.is_multiple_of(RECORD_SIZE),
        "el sector se aprovecha entero"
    );
    assert!(RECORDS_PER_SECTOR == 64);
    // El pie vive en los seis últimos bytes; el relleno de SaveFile tiene que llegar hasta ahí.
    assert!(
        core::mem::offset_of!(SaveFile, _pad) + 6 == RECORD_SIZE,
        "el pie del registro pisaría un campo de la partida"
    );
};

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
        let bytes = encode(&save, 0);

        assert!(verify(&bytes));
    }

    /// **Un byte cambiado invalida el registro.**
    #[test]
    fn un_byte_cambiado_invalida_el_registro() {
        let save = SaveFile::new();
        let mut bytes = encode(&save, 0);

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
            sector[offset..offset + RECORD_SIZE]
                .copy_from_slice(&encode(&save, u16::try_from(i).expect("cabe")));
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
            sector[o..o + RECORD_SIZE]
                .copy_from_slice(&encode(&save, u16::try_from(i).expect("cabe")));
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
        sector[..RECORD_SIZE].copy_from_slice(&encode(&buena, 0));

        // Y ahora un guardado que se corta a la mitad: se escribió media partida y el resto
        // se quedó sin escribir.
        let mut siguiente = buena;
        siguiente.collect_star(1, 0);
        let bytes = encode(&siguiente, 1);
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
        sector[..RECORD_SIZE].copy_from_slice(&encode(&save, 0));

        // El segundo, corrupto.
        save.collect_star(0, 1);
        let mut roto = encode(&save, 1);
        roto[5] ^= 0xFF;
        sector[RECORD_SIZE..2 * RECORD_SIZE].copy_from_slice(&roto);

        // Y el tercero, bueno.
        save.collect_star(0, 2);
        sector[2 * RECORD_SIZE..3 * RECORD_SIZE].copy_from_slice(&encode(&save, 2));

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

        sector[..RECORD_SIZE].copy_from_slice(&encode(&save, 0));

        let cargada = find_latest(&sector).expect("hay partida");
        assert_eq!(cargada.course_stars, save.course_stars);
        assert_eq!(cargada.flags, save.flags);
        assert_eq!(cargada.course_coin_scores, save.course_coin_scores);
    }

    /// **Entre dos registros válidos gana el de generación mayor, no el de ranura mayor.**
    ///
    /// Este es el borrado interrumpido: el registro nuevo quedó en la ranura cero y un registro
    /// viejo sobrevivió en la ranura cinco. Eligiendo por ranura se cargaría la partida vieja.
    #[test]
    fn entre_dos_validos_gana_la_generacion_mayor() {
        let mut sector = sector_vacio();

        // El superviviente del sector anterior: muchas estrellas pero viejo.
        let mut vieja = SaveFile::new();
        for i in 0..5 {
            vieja.collect_star(i, 0);
        }
        sector[5 * RECORD_SIZE..6 * RECORD_SIZE].copy_from_slice(&encode(&vieja, 9));

        // Y el recién escrito tras el borrado: una estrella más y generación siguiente.
        let mut nueva = vieja;
        nueva.collect_star(5, 0);
        sector[..RECORD_SIZE].copy_from_slice(&encode(&nueva, 10));

        let cargada = find_latest(&sector).expect("hay partida");
        assert_eq!(
            cargada.total_stars(),
            6,
            "la de generación 10, no la de la ranura 5"
        );
    }

    /// **La generación no se reinicia al borrar el sector.**
    ///
    /// Si se reiniciara, el registro escrito tras el borrado empataría con los supervivientes y
    /// volveríamos a decidir por ranura, que es justo lo que se quiere evitar.
    #[test]
    fn la_generacion_no_se_reinicia_al_borrar() {
        let mut sector = sector_vacio();
        assert_eq!(next_seq(&sector), 0, "la primera de todas");

        let save = SaveFile::new();
        sector[..RECORD_SIZE].copy_from_slice(&encode(&save, 40));
        assert_eq!(next_seq(&sector), 41);

        // Un borrado que solo llegó a limpiar la ranura cero.
        sector[..RECORD_SIZE].fill(ERASED);
        assert_eq!(latest_seq(&sector), None, "no queda ninguna válida");
    }

    /// **La comparación de generaciones aguanta la vuelta del contador.**
    ///
    /// A los sesenta y cinco mil guardados el contador vuelve a cero. Con una comparación
    /// normal, esa partida parecería la más vieja de todas y se cargaría una de hace un rato.
    #[test]
    fn la_comparacion_aguanta_la_vuelta_del_contador() {
        assert!(mas_reciente(1, 0));
        assert!(!mas_reciente(0, 1));
        assert!(mas_reciente(0, u16::MAX), "cero es posterior a 65535");
        assert!(!mas_reciente(u16::MAX, 0));
        assert!(
            !mas_reciente(7, 7),
            "una generación no es posterior a sí misma"
        );
    }

    /// **Un contador corrupto no cuela: entra en la suma.**
    ///
    /// Si la generación quedara fuera de la comprobación, un bit cambiado ahí elegiría la
    /// partida equivocada sin que nada lo notara.
    #[test]
    fn la_generacion_entra_en_la_suma() {
        let save = SaveFile::new();
        let mut bytes = encode(&save, 3);
        assert!(verify(&bytes));

        let n = bytes.len();
        bytes[n - 6] ^= 0x01;
        assert!(!verify(&bytes), "la suma debería cazarlo");
    }
}
