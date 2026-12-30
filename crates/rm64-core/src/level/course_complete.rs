//! La pantalla de curso completado: cuenta las monedas y ofrece guardar.
//!
//! Reimplementación de `render_course_complete_screen` y `handle_menu_scrolling`
//! (`game/ingame_menu.c`). Ver ADR-002.
//!
//! # Es lógica, no dibujado
//!
//! Aquí está lo que decide: cuántas monedas se llevan contadas, cuándo se puede elegir, dónde
//! está el cursor y qué se eligió. El dibujado —el sombreado, el texto, la opacidad— es de
//! quien pinte; la opacidad se guarda porque es un contador y no una decisión de dibujo.
//!
//! # Nada se reinicia al abrir, solo al confirmar
//!
//! El temporizador, las monedas y la bandera de igualdad se ponen a cero **únicamente en el
//! frame de la confirmación**. Abrir la pantalla no reinicia nada: se cuenta con que la vez
//! anterior dejó todo limpio. Es una asimetría del original y se conserva.

use super::menu::MenuOption;

/// Frames que tienen que pasar antes de que se pueda abrir el submenú de guardar.
///
/// La comparación es **estricta**, así que hace falta pasar de cien: lo más pronto es el
/// frame ciento dos. Y además las monedas tienen que haber terminado de contarse.
pub const OPEN_TIMER: i32 = 100;

/// Frames que tienen que pasar antes de poder confirmar.
///
/// También estricta, y **el temporizador no se reinicia al abrir el submenú**: sigue
/// corriendo, así que son diez frames más, no ciento diez otra vez.
pub const CONFIRM_TIMER: i32 = 110;

/// Cuánto sube la opacidad del texto por frame, y su tope.
pub const TEXT_ALPHA_STEP: u8 = 25;
/// Tope de la opacidad. La comparación es estricta, así que se queda en doscientos setenta y
/// cinco… no: en el primer valor que llegue a doscientos cincuenta o lo pase.
pub const TEXT_ALPHA_MAX: u8 = 250;

/// A partir de cuántas monedas la cuenta va al doble de rápido.
///
/// **Estrictamente más de setenta.** Con menos, el contador sube una moneda cada dos frames;
/// con más, una por frame. Sin esa rampa, una partida de cien monedas tardaría doscientos
/// frames en dejar abrir el menú.
pub const FAST_TALLY_COINS: i32 = 70;

/// Las cuentas de monedas que regalan una vida.
pub static EXTRA_LIFE_COINS: [i32; 3] = [50, 100, 150];

/// Umbral de la palanca para mover el cursor.
///
/// Sobre el valor **crudo** del stick, no el procesado, y con comparación estricta en los dos
/// sentidos. El rango cerrado de menos sesenta a sesenta no mueve nada.
pub const SCROLL_DEADZONE: i16 = 60;

/// La primera opción del menú, y donde arranca el cursor.
pub const MENU_FIRST: u8 = 1;
/// La última.
pub const MENU_LAST: u8 = 3;

/// Valor al que se rebobina el temporizador de repetición.
pub const HOLD_REWIND: u8 = 8;
/// Valor en el que se rebobina. **Igualdad exacta**, no «mayor o igual».
pub const HOLD_TRIGGER: u8 = 10;

/// En qué fase está la pantalla.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScreenState {
    /// Contando monedas. El cursor **no se mueve** todavía.
    #[default]
    Opening,
    /// El submenú está abierto y se puede elegir.
    Open,
}

/// El cursor de un menú.
///
/// Equivalente a `handle_menu_scrolling`. Va en su propio tipo porque su estado —el flanco y
/// el temporizador de repetición— es **compartido por todos los menús** en la referencia, y
/// tenerlo suelto invitaría a reiniciarlo al abrir cada uno, que es justo lo que no hace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MenuScroll {
    /// Qué direcciones estaban pulsadas el frame anterior.
    pub hold_index: u8,
    /// Frames que se lleva manteniendo.
    pub hold_timer: u8,
}

impl MenuScroll {
    /// Mueve el cursor un frame. Devuelve si sonó el cambio de selección.
    ///
    /// # No envuelve, y en el tope no suena
    ///
    /// Al llegar al extremo el cursor se queda clavado y **el sonido no se emite**. El propio
    /// original comenta que el `==` de esa comprobación fue probablemente un `>=` alguna vez;
    /// se conserva tal cual porque el efecto —silencio al topar— es audible.
    ///
    /// # La repetición es de tres frames, no de dos
    ///
    /// El temporizador sube de ocho a diez y se rebobina a ocho borrando el flanco, pero el
    /// frame que lo borra **todavía ve el flanco viejo** y no mueve: mueve el siguiente. Con
    /// la palanca mantenida sale un movimiento, once frames de espera, y luego uno cada tres.
    pub fn step_vertical(&mut self, raw_stick_y: i16, line: &mut u8, min: u8, max: u8) -> bool {
        let mut index = 0_u8;
        if raw_stick_y > SCROLL_DEADZONE {
            index += 1;
        }
        if raw_stick_y < -SCROLL_DEADZONE {
            index += 2;
        }

        let mut sono = false;
        let flanco = (index ^ self.hold_index) & index;

        // Abajo baja por la lista: el bit dos incrementa.
        if flanco == 2 && *line != max {
            *line += 1;
            sono = true;
        }
        // Y arriba sube. En el mínimo el cuerpo de la referencia está vacío.
        if flanco == 1 && *line != min {
            *line -= 1;
            sono = true;
        }

        if self.hold_timer == HOLD_TRIGGER {
            self.hold_timer = HOLD_REWIND;
            self.hold_index = 0;
        } else {
            self.hold_timer += 1;
            self.hold_index = index;
        }

        if index & 3 == 0 {
            self.hold_timer = 0;
        }

        sono
    }
}

/// Lo que la pantalla devuelve en un frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ScreenOutcome {
    /// Qué se eligió. Ninguna en todos los frames menos el de la confirmación.
    pub chosen: MenuOption,
    /// Vidas ganadas por la cuenta de monedas este frame.
    pub lives_gained: u8,
    /// Si sonó el cambio de selección.
    pub select_sound: bool,
}

/// El estado de la pantalla de curso completado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct CourseCompleteScreen {
    /// En qué fase está.
    pub state: ScreenState,
    /// Frames desde que se abrió.
    pub timer: i32,
    /// Cuántas monedas lleva mostradas el contador.
    pub coins_shown: i32,
    /// Si el contador ya alcanzó las monedas de verdad.
    pub coins_equal: bool,
    /// Opacidad del texto.
    pub text_alpha: u8,
    /// Dónde está el cursor.
    pub line: u8,
    /// El estado del cursor.
    pub scroll: MenuScroll,
}

impl CourseCompleteScreen {
    /// Una pantalla recién abierta.
    #[must_use]
    pub fn new() -> Self {
        Self {
            line: MENU_FIRST,
            ..Self::default()
        }
    }

    /// Un frame de la pantalla.
    ///
    /// Equivalente a `render_course_complete_screen`. Devuelve [`MenuOption::None`] en todos
    /// los frames menos el de la confirmación.
    ///
    /// # La cuenta de monedas va primero
    ///
    /// Se hace como parte del dibujado, que corre en las dos fases y **antes** de mirar el
    /// estado. Por eso la pantalla puede pasar a abierta en el mismo frame en que el contador
    /// termina.
    pub fn step(&mut self, coins: i32, raw_stick_y: i16, confirm: bool) -> ScreenOutcome {
        // La cuenta va primero: forma parte del dibujado, que corre en las dos fases.
        let mut salida = ScreenOutcome {
            lives_gained: self.tally_coins(coins),
            ..ScreenOutcome::default()
        };

        match self.state {
            ScreenState::Opening => {
                if self.timer > OPEN_TIMER && self.coins_equal {
                    self.state = ScreenState::Open;
                    self.text_alpha = 0;
                    self.line = MENU_FIRST;
                }
            }
            ScreenState::Open => {
                // El cursor se mueve **antes** de mirar el botón: moverlo y confirmar en el
                // mismo frame cuenta el movimiento.
                salida.select_sound =
                    self.scroll
                        .step_vertical(raw_stick_y, &mut self.line, MENU_FIRST, MENU_LAST);

                if self.timer > CONFIRM_TIMER && confirm {
                    salida.chosen = match self.line {
                        1 => MenuOption::SaveAndContinue,
                        2 => MenuOption::SaveAndQuit,
                        _ => MenuOption::ContinueDontSave,
                    };

                    // Y aquí, solo aquí, se limpia todo. Y se sale **antes** de subir la
                    // opacidad y el temporizador.
                    self.state = ScreenState::Opening;
                    self.timer = 0;
                    self.coins_shown = 0;
                    self.coins_equal = false;
                    return salida;
                }
            }
        }

        if self.text_alpha < TEXT_ALPHA_MAX {
            self.text_alpha = self.text_alpha.saturating_add(TEXT_ALPHA_STEP);
        }

        self.timer += 1;

        salida
    }

    /// Emite en `Hud2DList` la tarjeta de curso completado (`COURSE CLEAR`, recuento de monedas y
    /// opciones `SAVE & CONTINUE / SAVE & QUIT / CONTINUE, DON'T SAVE`).
    pub fn emit_2d_elements(&self, list: &mut rm64_assets::Hud2DList) {
        use crate::menu::{escribir_texto, escribir_texto_compacto};
        use rm64_assets::DrawElement2D;

        list.push(DrawElement2D::Panel {
            x: 20,
            y: 28,
            w: 200,
            h: 104,
        });
        escribir_texto(list, 66, 36, b"COURSE CLEAR");

        escribir_texto(list, 72, 54, b"COINS *");
        let c = self.coins_shown.clamp(0, 999) as u16;
        let mut x = 140_i16;
        if c >= 100 {
            list.push(DrawElement2D::Text {
                x,
                y: 54,
                char_code: (c / 100) as u8,
                scale: 1,
            });
            x += 9;
        }
        if c >= 10 {
            list.push(DrawElement2D::Text {
                x,
                y: 54,
                char_code: ((c / 10) % 10) as u8,
                scale: 1,
            });
            x += 9;
        }
        list.push(DrawElement2D::Text {
            x,
            y: 54,
            char_code: (c % 10) as u8,
            scale: 1,
        });

        if self.state == ScreenState::Open {
            let opts: [(u8, i16, &[u8]); 3] = [
                (1, 76, b"SAVE & CONTINUE"),
                (2, 92, b"SAVE & QUIT"),
                (3, 108, b"CONTINUE NO SAVE"),
            ];
            for (idx, y, txt) in opts {
                if self.line == idx {
                    escribir_texto(list, 30, y, b">");
                }
                escribir_texto_compacto(list, 44, y, txt);
            }
        }
    }

    /// Sube el contador de monedas. Devuelve cuántas vidas regaló este frame.
    ///
    /// # La bandera se activa un frame después de llegar
    ///
    /// La comparación va **antes** del incremento, así que el frame en que el contador alcanza
    /// el total todavía no la activa: la activa el siguiente. Con setenta monedas o menos eso
    /// cae en el frame `2n`; con más, en el `n`.
    fn tally_coins(&mut self, coins: i32) -> u8 {
        if self.coins_shown >= coins {
            self.coins_equal = true;
            self.coins_shown = coins;
            return 0;
        }

        // Una moneda cada dos frames, salvo que haya muchas.
        if self.timer & 1 == 0 && coins <= FAST_TALLY_COINS {
            return 0;
        }

        self.coins_shown += 1;

        // La vida se mira sobre el valor **ya incrementado**.
        u8::from(EXTRA_LIFE_COINS.contains(&self.coins_shown))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una pantalla sin monedas que contar y con el stick quieto.
    fn correr(pantalla: &mut CourseCompleteScreen, coins: i32, frames: u32) {
        for _ in 0..frames {
            pantalla.step(coins, 0, false);
        }
    }

    /// Los umbrales son los de la referencia.
    #[test]
    fn los_umbrales_son_los_de_la_referencia() {
        assert_eq!(OPEN_TIMER, 100);
        assert_eq!(CONFIRM_TIMER, 110);
        assert_eq!(FAST_TALLY_COINS, 70);
        assert_eq!(SCROLL_DEADZONE, 60);
        assert_eq!(EXTRA_LIFE_COINS, [50, 100, 150]);
    }

    /// **El submenú no se abre hasta pasar de cien frames, y la comparación es estricta.**
    #[test]
    fn el_submenu_no_se_abre_hasta_pasar_de_cien() {
        let mut p = CourseCompleteScreen::new();

        correr(&mut p, 0, 101);
        assert_eq!(p.state, ScreenState::Opening, "en el ciento uno todavía no");

        p.step(0, 0, false);
        assert_eq!(p.state, ScreenState::Open, "y en el ciento dos, sí");
    }

    /// **Y tampoco se abre mientras queden monedas por contar.**
    ///
    /// Son dos condiciones, no una: con muchas monedas el menú tarda más que el temporizador.
    #[test]
    fn el_submenu_espera_a_que_acaben_las_monedas() {
        let mut p = CourseCompleteScreen::new();

        // Ciento cincuenta monedas: a una por frame tardan más que el temporizador.
        correr(&mut p, 150, 102);
        assert_eq!(
            p.state,
            ScreenState::Opening,
            "el temporizador ya pasó, pero las monedas no"
        );

        correr(&mut p, 150, 50);
        assert_eq!(p.state, ScreenState::Open, "y cuando acaban, se abre");

        // Con pocas monedas manda el temporizador: la cuenta acaba mucho antes.
        let mut rapida = CourseCompleteScreen::new();
        correr(&mut rapida, 10, 101);
        assert_eq!(
            rapida.state,
            ScreenState::Opening,
            "todavía no pasa de cien"
        );
        rapida.step(10, 0, false);
        assert_eq!(rapida.state, ScreenState::Open, "y en el ciento dos, sí");
    }

    /// **Con pocas monedas la cuenta va a la mitad de velocidad.**
    ///
    /// Una cada dos frames hasta setenta; a partir de ahí, una por frame. Sin esa rampa una
    /// partida de cien monedas tardaría el doble en dejar elegir.
    #[test]
    fn con_pocas_monedas_la_cuenta_va_a_la_mitad() {
        let mut lenta = CourseCompleteScreen::new();
        correr(&mut lenta, 20, 20);
        assert_eq!(lenta.coins_shown, 10, "veinte frames, diez monedas");

        let mut rapida = CourseCompleteScreen::new();
        correr(&mut rapida, 100, 20);
        assert_eq!(rapida.coins_shown, 20, "con más de setenta, una por frame");
    }

    /// **Las vidas se regalan al llegar a cincuenta, cien y ciento cincuenta.**
    #[test]
    fn las_monedas_regalan_vidas_en_sus_marcas() {
        let mut p = CourseCompleteScreen::new();
        let mut vidas = 0;

        for _ in 0..400 {
            vidas += p.step(120, 0, false).lives_gained;
        }

        assert_eq!(vidas, 2, "cincuenta y cien; ciento cincuenta no se alcanza");
        assert_eq!(p.coins_shown, 120);
    }

    /// **Confirmar devuelve la opción y lo limpia todo.**
    #[test]
    fn confirmar_devuelve_la_opcion_y_limpia() {
        let mut p = CourseCompleteScreen::new();
        correr(&mut p, 0, 112);
        assert_eq!(p.state, ScreenState::Open);

        let r = p.step(0, 0, true);

        assert_eq!(
            r.chosen,
            MenuOption::SaveAndContinue,
            "la primera por defecto"
        );
        assert_eq!(p.timer, 0, "y se limpia todo");
        assert_eq!(p.coins_shown, 0);
        assert!(!p.coins_equal);
        assert_eq!(p.state, ScreenState::Opening);
    }

    /// **Antes de los ciento diez, pulsar no hace nada.**
    #[test]
    fn antes_de_los_ciento_diez_pulsar_no_hace_nada() {
        let mut p = CourseCompleteScreen::new();
        correr(&mut p, 0, 102);
        assert_eq!(p.state, ScreenState::Open);

        // Del ciento dos al ciento once: abierto pero sin poder confirmar.
        for _ in 0..9 {
            assert_eq!(p.step(0, 0, true).chosen, MenuOption::None);
        }

        assert_eq!(
            p.step(0, 0, true).chosen,
            MenuOption::SaveAndContinue,
            "y en el ciento doce, sí"
        );
    }

    /// **El cursor no se mueve mientras cuentan las monedas.**
    #[test]
    fn el_cursor_no_se_mueve_mientras_cuentan() {
        let mut p = CourseCompleteScreen::new();

        for _ in 0..50 {
            p.step(0, -80, false);
        }

        assert_eq!(p.state, ScreenState::Opening);
        assert_eq!(p.line, MENU_FIRST, "el cursor sigue arriba");
    }

    /// **El cursor no envuelve: en el tope se queda clavado y no suena.**
    #[test]
    fn el_cursor_no_envuelve_ni_suena_en_el_tope() {
        let mut c = MenuScroll::default();
        let mut linea = MENU_LAST;

        let sono = c.step_vertical(-80, &mut linea, MENU_FIRST, MENU_LAST);

        assert_eq!(linea, MENU_LAST, "se queda clavado");
        assert!(!sono, "y no suena");

        // Y lo mismo por arriba.
        let mut c = MenuScroll::default();
        let mut linea = MENU_FIRST;
        let sono = c.step_vertical(80, &mut linea, MENU_FIRST, MENU_LAST);
        assert_eq!(linea, MENU_FIRST);
        assert!(!sono);
    }

    /// **La zona muerta es estricta: justo en sesenta no se mueve.**
    #[test]
    fn la_zona_muerta_es_estricta() {
        let mut c = MenuScroll::default();
        let mut linea = MENU_FIRST;

        c.step_vertical(-SCROLL_DEADZONE, &mut linea, MENU_FIRST, MENU_LAST);
        assert_eq!(linea, MENU_FIRST, "justo en el umbral, nada");

        let mut c = MenuScroll::default();
        c.step_vertical(-SCROLL_DEADZONE - 1, &mut linea, MENU_FIRST, MENU_LAST);
        assert_eq!(linea, 2, "y uno más allá, sí");
    }

    /// **Manteniendo la palanca: uno, once de espera, y luego uno cada tres.**
    ///
    /// El frame que rebobina el temporizador todavía ve el flanco viejo y no mueve: mueve el
    /// siguiente. Por eso el ciclo es de tres y no de dos.
    #[test]
    fn manteniendo_la_palanca_repite_cada_tres() {
        let mut c = MenuScroll::default();
        let mut linea = MENU_FIRST;
        // En qué frames se movió, sobre un array fijo: esto es `no_std` sin asignación.
        let mut movimientos = [0_u32; 16];
        let mut n = 0;
        for f in 1..=25_u32 {
            let antes = linea;
            c.step_vertical(-80, &mut linea, MENU_FIRST, 100);
            if linea != antes && n < movimientos.len() {
                movimientos[n] = f;
                n += 1;
            }
        }

        assert!(n >= 4, "debería moverse varias veces, se movió {n}");
        assert_eq!(movimientos[0], 1, "el primero, de inmediato");
        assert_eq!(movimientos[1], 12, "y el segundo, once después");

        // A partir de ahí, cada tres.
        for i in 2..n {
            assert_eq!(
                movimientos[i] - movimientos[i - 1],
                3,
                "el ciclo debería ser de tres"
            );
        }
    }
}
