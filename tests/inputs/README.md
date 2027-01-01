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
| `idle` | 600 | `bob` | 432 u | aterrizaje de aparición + reposo sobre el suelo de Bob (4 acciones) |
| `walk` | 600 | `bob` | 9 718 u | dos alturas de suelo, marcha continua a `v_máx=34,5` (6 acciones) |
| `jumps` | 690 | `bob` | 7 774 u | saltos variables, aterrizajes con inercia y 14 acciones distintas |
| `edge` | 700 | `bob` | 6 924 u | baja de `y=1200` a `y=0` cayéndose por el borde (10 acciones) |
| `slide` | 750 | `tobogan` | 45 360 u | deslizamiento por *Princess's Secret Slide* (`v_máx=100,2`, 7 acciones; Mario se sale de la rampa y cae en el frame 666) |
| `wallkick` | 696 | `castillo` | 1 877 u | impacto, retroceso y patadas contra pared en el castillo (9 acciones) |
| `water` | 728 | `agua` | 1 681 u | **728 frames sumergidos con brazadas encadenadas N64 de 13 frames (`v_máx=14,5`) y partículas** |
| `enemies` | 722 | `enemigos` | 5 844 u | pisoteo y daño con 30 frames de invulnerabilidad N64 (12 acciones; no llega a recoger monedas, `monedas=0`) |

### `water` sí ejercita el agua, desde que existe la transición

Mario aparece en el fondo de Jolly Roger Bay, a `y=-5221`, con la superficie del agua a
`y=1024`. Antes **caminaba** por el lecho: en los 728 frames no había ni uno del grupo de
acciones sumergidas. Ahora son los 728, con 621 de braza.

Faltaban tres cosas y ninguna era la que parecía:

1. **El nivel del agua no se recalculaba.** Se fijaba solo al aparecer, así que Mario arrastraba
   el valor del punto por donde entró al área durante el resto de la partida. La referencia lo
   recalcula cada frame en `update_mario_geometry_inputs` (`game/mario.c:1334`), y ahí está ahora.

2. **La transición no estaba, y no está donde el nombre sugiere.** `INPUT_IN_WATER` no la hace:
   sus cuatro únicos lectores son líneas de `particleFlags` al final de los despachadores de
   grupo. Lo que zambulle es la **primera comprobación de las cancelaciones comunes de cada
   grupo** — `if (m->pos[1] < m->waterLevel - 100) return set_water_plunge_action(m);` —, idéntica
   en `check_common_stationary_cancels`, `_moving_`, `_airborne_`, `_object_` y `_automatic_`.
   El grupo de escena **no** la tiene: sus dos acciones de aparición miran el agua por su cuenta.

3. **La zambullida no terminaba nunca.** `ACT_WATER_PLUNGE` estaba definida como constante y no
   la resolvía nadie, así que una vez implementada la transición Mario se quedaba en ella los 728
   frames, quieto. `act_water_plunge` sale por tres caminos —tocar fondo, dejar de bajar rápido, o
   agotar veinte frames— y a tres destinos según se entre de cabeza, con gorra metálica o de
   ninguna de las dos formas.

Los dos umbrales son distintos y a propósito: la bandera de «mojado» se enciende a **diez**
unidades bajo la superficie y la zambullida se dispara a **cien**. Entre las dos hay una franja
de noventa unidades donde Mario está dentro del agua y todavía no nada.

Un detalle que parece un fallo y no lo es: Mario se teletransporta del lecho (`y=-5221`) a justo
bajo la superficie (`y=924`) en el primer frame. Es el original: `set_water_plunge_action` asigna
`pos[1] = waterLevel - 100` sin condiciones, y el punto de aparición de JRB entra en `ACT_IDLE`
—lo elige `set_mario_initial_action` por el tipo de aparición— así que la cancelación del grupo
estacionario lo zambulle en el frame cero.

### Las partículas van en el trace

El CSV lleva una columna `particle_flags` desde que la simulación las pide. No es decoración: los
bits salen de trece condiciones sobre la posición, el nivel del agua y el cabeceo, y sin guardarlos
un cambio en cualquiera de ellas pasaría desapercibido.

Lo que pide la secuencia de agua, medido sobre el trace:

| Bandera | Frames | Por qué |
|---|---|---|
| `WAVE_TRAIL` | 399 | nadando a menos de 130 de la superficie |
| `BUBBLE` | 355 | respirando a más de 160 de hondo, o mirando hacia abajo |
| `IDLE_WATER_WAVE` | 106 | quieto en la superficie |
| `WATER_SPLASH` | **1** | el primer frame de la zambullida, y solo ese |
| `PLUNGE_BUBBLE` | 1 | cada frame que dura la zambullida, que aquí duró uno |

Las otras siete secuencias piden **cero**, que es lo correcto: no hay agua en Bob-omb Battlefield,
la Rampa Secreta ni el castillo.

De paso, la columna `action_state` dejó de ser cero fijo. Lo era porque nada la producía; la
zambullida la usa para saber si es su primer frame.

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
