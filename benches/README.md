# Histórico de rendimiento

Dos ficheros, y la diferencia entre ellos es la única cosa importante de este directorio.

## `history.csv` — la tabla de PERFORMANCE_GUIDE §7.3

```
commit, fecha, escena, ciclos_px_mediana, ciclos_px_p99, frame_ms_mediana, frame_ms_p99, sram_pico
```

**Solo se llena con mediciones tomadas en la placa.** Registra la serie histórica de `bench_placa`
medida directamente sobre silicio ESP32-S3 (`11` filas medidas en hardware real).

No se rellena desde el PC, y no es un descuido: §6 dice que ni siquiera los ciclos por píxel se
transfieren entre microarquitecturas tan distintas como un x86-64 y un Xtensa LX7. Una fila
aquí con números de anfitrión sería inventarse el dato que decide si el proyecto cierra.

## `trabajo.csv` — lo que sí se puede medir en cualquier sitio

```
commit, fecha, escena, frames,
tris_mediana, tris_p99,
px_cubiertos_mediana, px_cubiertos_p99,
px_escritos_mediana, px_escritos_p99,
overdraw_p99, peor_tile_p99,
ms_mediana, ms_p99
```

Cuentas de **trabajo**, no de tiempo: triángulos proyectados, píxeles que los triángulos
cubren, píxeles que sobreviven al test de profundidad, sobredibujado y el peor tile del frame.
Son operaciones, así que salen idénticas en el PC y en la placa, y una regresión en ellas es
una regresión en las dos.

Las dos últimas columnas son milisegundos de anfitrión. Se registran porque son gratis y porque
ayudan a ver si un cambio movió algo, pero **no son criterio de aceptación** de nada.

### Por qué estas cuentas y no otras

El presupuesto de cien ciclos por píxel de §2.1 sale de suponer un sobredibujado de 2,5×. Si el
sobredibujado se dispara, el presupuesto no se encarece un poco: deja de cerrar. Por eso hay un
test que **falla el build** al pasarse de 2,5× (§7.4), y no un informe que alguien tenga que
mirar.

Y el peor tile va aparte de la media a propósito: el caso peor de un rasterizador por tiles lo
marca el tile más cargado, no el promedio (§3.4).

## Cómo se toma una medición

```
cargo run --release -p rm64-platform-std --bin bench-render -- --escena muro_denso --anadir
```

Trescientos frames, descartando los treinta primeros, mediana y percentil 99 (§7.2). Las
escenas son sintéticas y deterministas: el camino de `DrawList` todavía no resuelve mallas
—falta el blob de assets— así que no hay geometría de verdad que medir. Sirven para cazar
regresiones, no para dar el número de aceptación.

---

## La medición de placa

```
cargo esp-flash bench_placa
```

Desde la raíz del workspace. El alias lleva el `--config` que activa el target Xtensa: sin él,
`--manifest-path` a secas no carga la configuración del crate y la compilación revienta con un
reguero de errores en dependencias que no dice cuál es el problema real.

Se llama `bench_placa` y no `bench_render` porque el arnés del anfitrión ya se llama
`bench-render`, y dos nombres que solo se distinguen por un guion son una trampa: desde la raíz,
`cargo run --bin bench_render` sugiere el otro y `cargo run --bin bench-render` corre el otro
sin avisar.

Para solo compilar, sin placa:

```
cargo esp
```

Corre **la misma escena** que el anfitrión —vive en `rm64-render/src/escena.rs` precisamente
para que no haya dos copias que diverjan— y por eso lo primero que imprime son las cuentas de
trabajo. **Si no coinciden dígito a dígito con `trabajo.csv`, los ciclos no son comparables con
nada** y hay que mirar eso antes que ninguna otra cosa.

### Contra qué número se compara, que el plan no lo dice claro

- §2.1 da **100 ciclos/píxel** disponibles a 240×160.
- §2.2 reparte por subsistema e implica unos **41,7**.
- §7.4 asierta **< 40**.

Difieren en 2,4×. **El estricto es 40**, y es contra ese que hay que leer el resultado.
Publicar «55 ciclos/px» sin decirlo permite leerlo como holgado o como suspenso según a quién
se pregunte.

### Cuatro razones por las que ese número será optimista

1. **El segundo núcleo está parado**, y aparcarlo en el S3 es un stall de hardware: no emite
   transacciones de bus. El juego real reparte entre los dos y comparten caché, así que la
   contención empeorará lo medido. Es un piso, no una predicción.
2. **La escena no tiene texturas.** Los 10-25 ciclos/píxel de §2.1 están escritos para «Z-test y
   textura perspectiva-correcta», y falta justo el coste dominante: un fallo disperso a PSRAM
   son 100-200 ciclos (§4.4).
3. **Los triángulos son gigantes.** Setenta y dos cuadrados frente a los 1200 triángulos del
   punto de diseño: el coste de preparación por triángulo se amortiza mucho mejor de lo que se
   amortizará.
4. **`sram_pico` es solo el tamaño estático** del renderizador (67 048 B, medido en el target).
   Falta la marca de agua de la pila, que nadie ha medido.

### Lo que el binario hace para no mentirse a sí mismo

- **Mide la frecuencia** en vez de suponerla. Olvidar `with_cpu_clock(max)` deja el chip a
  80 MHz y eso *mejora* los ciclos por píxel de todo lo que toque flash: un fallo silencioso y
  favorable. Se contrasta CCOUNT contra el temporizador del sistema, que cuelga del cristal y
  no del PLL de la CPU, y se aborta si no da 240 MHz.
- **Suma un checksum del búfer de color.** Con LTO, si nadie lee el resultado, el compilador
  puede borrar las escrituras y se mediría el bucle vacío.
- **Pone barreras de compilador** alrededor de cada par de lecturas. `ccount()` declara
  `nomem`, así que LLVM podría mover trabajo al otro lado del punto de medida.
- **Elige el peor tile por ciclos absolutos**, no por la razón: `render_tile` empieza limpiando
  12 800 bytes, un coste fijo que rankeando por ciclos/píxel elegiría un tile casi vacío.
- **Divide por píxeles cubiertos, no escritos.** Los 96 000 de §2.1 son 38 400 × 2,5, y ese 2,5
  es el sobredibujado. Con el matiz de que así la métrica es ciega al sobredibujado, y por eso
  nunca puede ser criterio sola: la fila lleva siempre los píxeles cubiertos al lado.

## Nota sobre el histórico

Las filas de `trabajo.csv` anteriores a `ddda6e2` se borraron. Medían la misma escena con un
paso angular que **no cerraba la órbita**: trescientos frames cubrían 150° y el percentil 99 era
el peor caso de un arco arbitrario, no el de la escena. Con el paso corregido, el p99 de
píxeles cubiertos pasó de 72 017 a 80 951 — o sea que el caso peor de verdad era un 12% peor de
lo que se estaba publicando. Conservarlas habría invitado a compararlas.

## `colision.csv` — cuántos triángulos mira una consulta

Lo genera `bench-colision`:

```
cargo run --release -p rm64-platform-std --bin bench-colision > benches/colision.csv
```

Es el mismo criterio que `trabajo.csv`: **un contador de trabajo, no un tiempo**. Cuántas
superficies recorre una consulta de suelo es el mismo número en el anfitrión y en el Xtensa, así
que se puede medir aquí y llevar a la placa sin mentir. Los milisegundos, no.

Mide la consulta de suelo, que es la más frecuente: Mario la hace en cada uno de sus cuatro
pasos y cada objeto activo una vez por frame.

### Por qué la columna de la mediana no está

Estuvo, y decía `321×`. Era mentira. La geometría de un área no cubre las 256 celdas del mundo,
así que la mediana de un muestreo uniforme es **cero** en la mayoría de los niveles y el factor
salía dividido por casi nada. Lo que decide si un frame cabe es el peor caso de la región por la
que se juega, así que la tabla lleva p99 y máximo (PERFORMANCE_GUIDE §7.2) y nada más.

### La medida de partida

Con la rejilla de 16×16 celdas de la referencia, sobre las 45 áreas del juego:

| | antes (área entera) | ahora (celda) |
|---|---|---|
| suma sobre todas las áreas | 38 558 | 1 742 (p99) |
| peor área — Big Boo's Haunt | 2 150 | 91 |
| peor celda de todo el juego | — | 154 (Lethal Lava Land, área 2) |

**22,1× menos trabajo en el p99.** Sin esto, un frame a 30 Hz con ~50 consultas sobre las 2 150
superficies de Big Boo's Haunt son cien mil pruebas de triángulo, que no caben en el presupuesto
de CPU del ESP32-S3.

## Nota: la mezcla alfa no cambió los contadores

Al añadir la mezcla alfa y el billboard, `muro_denso` volvió a dar **exactamente** los mismos
números: 53 150 / 80 951 píxeles cubiertos, 30 814 / 80 946 escritos, 72 triángulos. Es lo que
tenía que pasar y por eso se anota: la escena es toda opaca, así que ni un solo píxel entra por el
camino nuevo.

Lo que sí costaba de balde era la **segunda pasada** del rasterizado por tile. Se recorría el bin
de cada uno de los doce tiles para filtrar triángulos translúcidos que no existían. Ahora el frame
lleva una bandera —`hay_translucido`, que se pone al encolar un triángulo— y sin nada que mezclar
solo hay una pasada. Sin ella se pagaba doce recorridos de bin por frame para no dibujar nada.

Los milisegundos se movieron entre 0,337 y 0,431 de una ejecución a otra **sin tocar el código**,
que es justo por lo que la columna lleva escrito que no es criterio de aceptación.
