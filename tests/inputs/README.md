# Secuencias de entrada base

Las 7 secuencias que el Definition of Done de M0 exige, y contra las que M6 valida la
física bit a bit durante 600+ frames.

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

## Estado por secuencia

Con `level_surfaces: [Surface; 1]` — un unico triangulo de suelo plano — solo tres de las
siete ejercitan lo que su nombre promete. Las otras cuatro **corren pero no significan
nada todavia**, y hay que regrabarlas cuando `AssetSource` traiga geometria real (M4).

| Secuencia | Frames | Estado |
|---|---|---|
| `idle` | 600 | significativa |
| `walk` | 600 | significativa |
| `jumps` | 690 | significativa |
| `slide` | 750 | **PENDIENTE DE REGRABACION** — no hay pendiente en el nivel de prueba |
| `edge` | 640 | **PENDIENTE DE REGRABACION** — no hay borde |
| `wallkick` | 696 | **PENDIENTE DE REGRABACION** — no hay pared |
| `water` | 728 | **PENDIENTE DE REGRABACION** — no hay volumen de agua |

Compararlas contra la referencia antes de tener geometria divergiria por falta de nivel,
no por infidelidad de la fisica. Empezar por las tres significativas.

## Estado

Las secuencias están escritas y son reproducibles. Lo que **falta** para cerrar M0 son los
**volcados de la referencia** contra los que compararlas: requieren compilar la
descompilación e instrumentarla para volcar estado por frame, que es trabajo sobre el árbol
de `sm64` y no sobre este.

Varias secuencias ejercitan mecánicas que la simulación todavía no tiene (wallkick, agua).
Se escriben ahora igualmente: el fichero de entrada es estable, y así el día que la
mecánica exista no hay que inventarse la secuencia además de implementarla.
