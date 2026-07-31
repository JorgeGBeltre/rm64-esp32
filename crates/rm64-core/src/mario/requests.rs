//! Lo que Mario le pide al mundo y no puede hacer él.
//!
//! # Por qué hay un relevo
//!
//! Mario no tiene los objetos, ni el fichero de partida, ni la geometría de los niveles. Sus
//! acciones **deciden** cosas que otras capas tienen que ejecutar: abrir una puerta, guardar
//! la partida, servir un aviso. La alternativa —darle a `MarioState` referencias a todo eso—
//! haría que cualquier acción pudiera tocar cualquier cosa, y en un motor sin asignación
//! dinámica también obligaría a arrastrar préstamos por todo el despacho.
//!
//! Así que las acciones **anotan** y otro **ejecuta**. Esto es la nota.
//!
//! # Un tipo y no seis campos sueltos
//!
//! Empezó siendo un campo por cosa, y a la sexta ya se notaba: el sitio que las consume tenía
//! seis comprobaciones repartidas, y añadir una séptima significaba acordarse de drenarla.
//! Juntas hay **un solo sitio donde se vacían**, y añadir una petición nueva es un campo aquí
//! y una línea allí.
//!
//! Al juntarlas se ganó algo que no era solo orden: las dos peticiones de banderas de partida
//! —marcar una puerta y gastar una llave— eran dos opciones excluyentes, y abrir una puerta
//! con llave hace **las dos a la vez**. Como máscaras de activar y borrar, eso se expresa
//! solo, y además se parece a las dos funciones que usa la referencia.
//!
//! # El aviso tiene otro tiempo, y por eso no se drena aquí
//!
//! Los cuatro primeros se atienden en el mismo frame. El aviso de nivel no: se sirve **al
//! principio del siguiente**, porque en la referencia armarlo es lo último de un frame y
//! servirlo lo primero del otro. Viaja en la misma nota, pero quien la vacía lo aparta para
//! después. Está en [`Requests::take`] y no en un campo suelto justamente para que esa
//! diferencia se lea, en vez de esconderse en el orden de las llamadas.

use crate::level::menu::SaveRequest;
use crate::level::warp::DelayedWarp;

/// Las peticiones que Mario deja pendientes en un frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Requests {
    /// El aviso de nivel que acaba de dispararse.
    ///
    /// **Se sirve al principio del frame siguiente**, no en este. Ver la nota del módulo.
    pub warp: Option<DelayedWarp>,

    /// Volcar la partida, y si además hay que volver a la pantalla de inicio.
    pub save: Option<SaveRequest>,

    /// Bandera de apertura para la puerta que Mario está usando.
    ///
    /// Cuál de las cuatro depende de si tira o empuja y de si la cruza o aparece por ella.
    pub door_open: Option<u32>,

    /// Banderas de partida que hay que activar.
    ///
    /// Máscara y no opción porque un solo frame puede activar varias: abrir una puerta con
    /// llave marca la puerta **y** gasta la llave.
    pub set_flags: u32,

    /// Banderas de partida que hay que borrar.
    pub clear_flags: u32,
}

impl Requests {
    /// Si no hay nada pendiente.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.warp.is_none()
            && self.save.is_none()
            && self.door_open.is_none()
            && self.set_flags == 0
            && self.clear_flags == 0
    }

    /// Vacía la nota y devuelve lo que había.
    ///
    /// **Un solo sitio la vacía, y lo vacía todo.** Es lo que impide que una petición nueva se
    /// quede sin atender por olvidarse de drenarla: si se añade un campo aquí, sale por aquí.
    pub fn take(&mut self) -> Self {
        core::mem::take(self)
    }

    /// Anota que hay que activar unas banderas de partida.
    pub fn set_save_flags(&mut self, flags: u32) {
        self.set_flags |= flags;
    }

    /// Anota que hay que borrar unas banderas de partida.
    pub fn clear_save_flags(&mut self, flags: u32) {
        self.clear_flags |= flags;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una nota vacía es vacía.
    #[test]
    fn una_nota_vacia_es_vacia() {
        let r = Requests::default();
        assert!(r.is_empty());
    }

    /// **Vaciar la devuelve entera y la deja limpia.**
    #[test]
    fn vaciar_la_devuelve_entera_y_la_deja_limpia() {
        let mut r = Requests {
            door_open: Some(0x1234),
            set_flags: 0xF0,
            ..Requests::default()
        };

        let sacado = r.take();

        assert_eq!(sacado.door_open, Some(0x1234));
        assert_eq!(sacado.set_flags, 0xF0);
        assert!(r.is_empty(), "y la original queda limpia");
    }

    /// **Las banderas se acumulan en vez de pisarse.**
    ///
    /// Es lo que permite que abrir una puerta con llave marque la puerta y gaste la llave en
    /// el mismo frame. Con dos opciones excluyentes, una de las dos se perdía.
    #[test]
    fn las_banderas_se_acumulan() {
        let mut r = Requests::default();

        r.set_save_flags(0x0000_0080);
        r.set_save_flags(0x0010_0000);
        r.clear_save_flags(0x0000_0020);

        assert_eq!(r.set_flags, 0x0010_0080, "las dos activadas");
        assert_eq!(r.clear_flags, 0x0000_0020);
        assert!(!r.is_empty());
    }

    /// Activar y borrar son independientes: un frame puede hacer las dos cosas.
    #[test]
    fn activar_y_borrar_conviven() {
        let mut r = Requests::default();
        r.set_save_flags(0x0000_0080);
        r.clear_save_flags(0x0000_0020);

        let sacado = r.take();
        assert_ne!(sacado.set_flags, 0);
        assert_ne!(sacado.clear_flags, 0);
    }
}
