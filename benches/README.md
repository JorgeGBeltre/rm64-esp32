# Histórico de rendimiento

Dos ficheros, y la diferencia entre ellos es la única cosa importante de este directorio.

## `history.csv` — la tabla de PERFORMANCE_GUIDE §7.3

```
commit, fecha, escena, ciclos_px_mediana, ciclos_px_p99, frame_ms_mediana, frame_ms_p99, sram_pico
```

**Solo se llena con mediciones tomadas en la placa.** Hoy tiene la cabecera y ninguna fila,
porque nadie ha medido todavía en un ESP32-S3.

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
