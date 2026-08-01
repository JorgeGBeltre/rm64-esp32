# Secuencias de entrada base

Las 7 secuencias que el Definition of Done de M0 exige, más `enemies`, y contra las que M6
valida la física bit a bit durante 600+ frames.

**Sí se commitean.** Son entradas propias del proyecto, no datos derivados de la ROM —
la distinción que `.gitignore` hace explícita. Sin ellas, un tercero no puede reproducir
la validación, y el DoD de M10 exige justamente eso.

## Formato

Una línea por frame: `stick_x stick_y buttons [xN]`

- **stick**: decimal con signo, rango N64 de **±80** (ADR-014). No normalizado. El parser
  rechaza cualquier valor fuera de rango en lugar de saturarlo, porque saturar en silencio
  dejaría pasar una secuencia generada normalizando a `f32` y reescalando — que se
  reproduciría "casi bien" y divergiría de forma acumulativa.
- **buttons**: hex de 16 bits. `A=0001 B=0002 Z=0004 START=0008 L=0010 R=0020`,
  `C_UP=0040 C_DOWN=0080 C_LEFT=0100 C_RIGHT=0200`.
- **xN**: repite la línea N veces. Sin esto `idle.inp` serían 600 líneas idénticas y un
  cambio de un frame quedaría enterrado en el diff.

`buttons_pressed` NO se escribe: es un flanco y lo deriva el parser de la secuencia
completa, para que un fichero escrito a mano no pueda declarar un flanco imposible.

## Dónde corre cada una

La escena va **junto al trace y no dentro del `.inp`**: una secuencia describe qué hace el
jugador, no qué hay en el mundo. La tabla vive en `crates/rm64-platform-std/src/escenas.rs`, en
la biblioteca y no en el generador, porque la consumen dos: el que graba y el que compara. Con
dos copias, un cambio en una escena dejaría la prueba comparando contra un escenario distinto
del que grabó — y pasando, porque los dos lados seguirían siendo consistentes por su cuenta.

Cada escena carga un área de la referencia y coloca a Mario en el punto de aparición que el
propio juego usa para entrar en ella. **El área no está centrada en el origen** —el suelo de
Jolly Roger Bay empieza a mil unidades de altura y el de la Rampa Secreta a seis mil—, así que
colocar a Mario es parte de montar la escena y no un detalle de presentación.

## Estado por secuencia

Antes, las siete se grababan sobre **un único triángulo plano** de 2.000 unidades a `y=0`, el que
trae `HostRunner::new` para poder simular sin assets. Cuatro de ellas no podían ejercitar lo que
su nombre promete: en un triángulo plano no hay pendiente, ni borde, ni pared, ni agua. Corrían
enteras, con sus seiscientos frames y sus números bien formados, y no probaban nada.

Los números de abajo están **medidos sobre los traces grabados**, no supuestos:

| Secuencia | Frames | Escena | Recorre | Ejercita |
|---|---|---|---|---|
| `idle` | 600 | `bob` | 0 u | 582 frames quieto sobre el suelo de Bob |
| `walk` | 600 | `bob` | 10 004 u | dos alturas de suelo, 553 frames moviéndose |
| `jumps` | 690 | `bob` | 6 678 u | 153 frames en el aire, 8 acciones distintas |
| `edge` | 700 | `bob` | 5 720 u | baja de `y=1200` a `y=0` cayéndose por el borde |
| `slide` | 750 | `tobogan` | 12 562 u | **222 alturas de suelo distintas, v=49,2** contra 33 andando |
| `wallkick` | 696 | `castillo` | 734 u | 696 frames contra pared: casi no avanza, y eso *es* la prueba |
| `water` | 728 | `agua` | 5 272 u | el fondo del mar de JRB — **pero no el nado**, ver abajo |
| `enemies` | 722 | `enemigos` | 3 996 u | lo mismo que `walk` con tres enemigos, 10 acciones |

### `water` todavía no ejercita el agua, y conviene decirlo

Mario aparece en el fondo de Jolly Roger Bay, a `y=-5221`, con la superficie del agua a
`y=1024`: seis mil unidades sumergido. Y **camina**. En los 728 frames no aparece ni uno solo del
grupo de acciones sumergidas.

La causa está localizada. La referencia marca `INPUT_IN_WATER` en `update_mario_geometry_inputs`
(`game/mario.c:1358`) y cada despachador de grupo lo consulta nada más entrar, para llamar a
`set_water_plunge_action`: `mario_actions_stationary.c:1158`, `_moving.c:2029`, `_object.c:484`,
`_cutscene.c:2749`. RM64 tiene el nado implementado y tiene `set_water_plunge_action`, pero solo
lo dispara desde dos acciones concretas; faltan el flag y la comprobación en los despachadores.

Lo que sí se arregló de paso es el prerrequisito: el nivel del agua **se recalcula cada frame**,
en `MarioState::refresh_floor`, que es donde la referencia lo hace. Antes se fijaba solo al
aparecer, así que Mario se quedaba con el nivel del agua del punto por donde entró al área
durante el resto de la partida.

El trace se graba igual, y no es inútil: describe la geometría real de JRB y **es el que cazará
el cambio** el día que la transición exista, porque entonces divergirá entero.

## Cómo se comparan

`crates/rm64-platform-std/tests/golden.rs` vuelve a correr las ocho y compara byte a byte,
diciendo el primer frame que difiere. Antes no existía: `tests/traces/` estaba en disco y **no lo
leía nadie**, así que un cambio en la física no rompía nada y había que acordarse de regenerar y
mirar el diff a mano.

Para regrabar a propósito:

```
cargo run --release -q -p rm64-platform-std --bin trace-gen -- \
    tests/inputs/slide.inp tests/traces/slide.csv --escena tobogan
```

## Lo que sigue faltando

Estos traces demuestran **estabilidad**: que el comportamiento no cambia sin querer. No
demuestran **fidelidad**, que es otra cosa y mucho más cara. Para eso hace falta el volcado del
otro lado, que exige compilar la descompilación con un toolchain de MIPS y una ROM base — trabajo
sobre el árbol de `sm64` y no sobre este. `tools/inp-to-c` convierte estas secuencias al formato
que la referencia consume, para el día que ese lado exista.
