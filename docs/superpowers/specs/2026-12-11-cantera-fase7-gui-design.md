# Fase 7: la GUI abre scripts, recarga en vivo y usa `World`

Diseño de la fase 7 de la hoja de ruta (`2026-12-11-cantera-python-roadmap.md`).
Las decisiones numeradas (W22–W33) están también en
`2026-12-11-cantera-world-arquitectura-y-decisiones.md`.

| Sección | Estado |
|---|---|
| 1. Arquitectura y piezas | reescrita para el diseño optimizado (2026-12-11); falta que Ian revise el texto |
| 2. Migración de la GUI a `EditedWorld` | reescrita, falta revisarla |
| 3. Render de mundos grandes en la GUI | nueva, falta revisarla |
| 4. Errores y casos raros | reescrita, falta revisarla |
| 5. Pruebas y criterio de cierre | reescrita, falta revisarla |
| 6. Orden por hitos | reescrita, falta revisarla |

**Historia del documento.** La primera versión (commit `b70081d`) tenía la
sección 1 aprobada con un subproceso en frío por recarga, un volcado `.cworld`
completo y sondeo de `mtime` cada 250 ms. Al medirlo salía ~850 ms de
sobrecarga por recarga para ~30 ms de trabajo real del script. Ian pidió el
diseño más rápido posible "sin importar el trabajo", aprobó el diseño
optimizado y pidió reescribir todo en función de él. W24 y W26 quedan
revisadas por W28–W31.

## Objetivo y uso esperado

Tú o un agente escriben un script de cantera en un editor externo y la GUI
queda abierta al lado como visor en vivo: cada vez que se guarda el script, la
GUI lo vuelve a ejecutar y actualiza lo que cambió, sin que se note la espera.
De vez en cuando se retoca algo a mano en la GUI, y ese retoque no se pierde al
recargar.

Lo que pide la hoja de ruta:
- Abrir un `.py` en la GUI y verlo renderizado.
- Recarga en vivo al guardar, actualizando solo las secciones que cambiaron.
- Ediciones a mano guardadas como capa encima del resultado del script.
- Panel con la salida y los errores del script y los avisos de `check()`.
- La GUI usa `World` en lugar de `BlockGrid` para modelos grandes.

**Terminado cuando** (W27, sustituye al "< 1 s" de la hoja de ruta):
- con `pueblo` abierto, la mediana desde el guardado hasta el cuadro
  actualizado es **< 150 ms** (estimado < 100 ms);
- con `ciudad` y con un terreno grande (2000×2000), la sobrecarga (tiempo
  total menos el tiempo del script que reporta el worker) es **< 150 ms**;
- la ventana nunca se congela;
- las ediciones a mano sobreviven la recarga, y `apply_edits` en Python da la
  misma huella que exportar desde la GUI;
- un modelo convertido sigue funcionando como antes.

La sección 5 define cómo se mide.

## De dónde sale el tiempo (medido en esta máquina, `pueblo`)

| Paso | Diseño anterior | Diseño optimizado |
|---|---|---|
| Detectar el guardado | sondeo 250 ms → ~125 ms de media | evento del sistema + 20 ms de debounce |
| Arrancar Python | ~70 ms | 0 (worker ya arrancado) |
| `import numpy` | 129 ms | 0 (precargado) |
| `import cantera` | 10–40 ms | 0 (precargado) |
| Script | 11 ms | 11 ms |
| Pasar el mundo | volcado completo a disco + lectura | solo secciones cambiadas por tubería |
| Aplicar y re-mallar | todo lo distinto | solo lo distinto y sus vecinas, en paralelo |
| **Total** | ~720 ms + sondeo ≈ 850 ms | estimado < 100 ms |

El resto del mundo (1.060.625 bloques, 21 tipos, 381 secciones, 360 KB en
memoria) cabe sobrado; el problema nunca fue el tamaño, sino arrancar cosas.

## Lo que había antes de empezar

- **La GUI no usa `cantera-render`.** `cantera-gui/Cargo.toml` no depende de él,
  aunque el `CHANGELOG` (fase 3) y W5 decían lo contrario. La GUI tiene su
  propio mallador, con texturas y formas (escaleras, losas, plantas), mejor
  que los cubos de un color de `cantera-render`.
- **La GUI está construida entera sobre `EditedGrid`**, una rejilla densa de
  tamaño fijo con coordenadas `UVec3`: herramientas, selección, deshacer,
  archivo de proyecto, pick y mallador. Una ciudad de 2000×384×2000 en denso
  ocuparía ~6 GB.
- **El render de la GUI dibuja una cara por bloque** (sin fusión de caras), sin
  LOD y sin descartar chunks fuera de la cámara; cada chunk crea buffers
  nuevos en cada cambio.
- `EditedGrid` ya funciona como "base + capa de ediciones + `rebase`", que es el
  modelo que la fase necesita. Los chunks del mallador miden 16³, igual que
  las secciones de `World`, y `World::take_dirty()` ya existe.
- `cantera run` ya sabe encontrar un Python que tenga `cantera` y ejecutar un
  script en un subproceso (`cantera._run`).

## Decisiones de partida (tomadas con Ian)

- **Migración completa** (W23): un solo documento, `EditedWorld`, para todo. Los
  modelos convertidos también pasan a `World`. No quedan dos caminos paralelos.
- **Python fuera de la GUI** (W24, revisada por W28 y W29): el script corre en
  un proceso Python aparte, ahora un worker caliente, y el mundo llega como
  delta por tubería en lugar de un volcado completo.
- **Ediciones en un archivo junto al script** (W25): `casa.py` →
  `casa.edits.json`, y Python gana `w.apply_edits(...)` para que `cantera run`,
  el MCP y los agentes obtengan lo mismo que la GUI.
- **Lo más rápido posible** (W27): se acepta más trabajo de implementación a
  cambio de latencia mínima en cada paso.

---

## 1. Arquitectura y piezas

### 1.1 Worker Python caliente de un solo uso (W28)

- La GUI arranca `python -m cantera._worker` antes de que haga falta. El worker
  importa `cantera`, `numpy` y los módulos no locales que usó la ejecución
  anterior (variable `CANTERA_PRELOAD`, nombres separados por comas), avisa
  "listo" y espera una orden en su stdin.
- Cada worker ejecuta **un solo script** y termina. En cuanto empieza a
  ejecutar, la GUI arranca otro de reserva en segundo plano. Como mucho hay
  2 procesos: 1 de reserva y 1 ejecutando.
- Un guardado nuevo mientras otro script corre **mata** al que corre; el de
  reserva toma la orden y se arranca otro de reserva.
- Un proceso nuevo por ejecución garantiza estado limpio: los módulos locales
  del usuario (`from casas import casa`) se importan de nuevo cada vez, y un
  script que rompe algo global no contamina al siguiente. Solo se precargan
  módulos cuyo archivo está fuera de la carpeta del script.
- Se descartó: reutilizar un intérprete entre ejecuciones (estado sucio,
  `importlib.reload` no es fiable), `fork` (no existe en Windows) y Python
  embebido en la GUI (ata la GUI a una versión de Python, y un script colgado
  o una extensión que revienta tumban la ventana). El worker caliente da casi
  la misma latencia que el embebido y es más robusto.

### 1.2 Protocolo por tubería (W29)

- **Canales.** Al arrancar, el worker duplica su descriptor 1 para el
  protocolo binario y redirige el stdout del script al stderr (`os.dup2(2, 1)`
  y `sys.stdout` nuevo). Así los `print` del script y los avisos llegan como un
  solo flujo de texto ordenado por stderr, y nada que escriba el script (ni
  código nativo) puede corromper el protocolo. Los tracebacks y los resultados
  son mensajes del protocolo, no texto suelto.
- **Marco:** `u32` longitud (little endian) + `u8` etiqueta + carga.
- **GUI → worker** (stdin): `Run { script, args, mc_version, known: [(clave,
  hash)] }`. Los hashes conocidos viajan con la orden (y no al arrancar el
  worker) porque la base puede cambiar mientras el worker de reserva espera;
  para una ciudad son ~2 MB, unos milisegundos. El worker no aplica las
  ediciones: la capa vive en la GUI (`apply_edits` es para `cantera run`).
- **Worker → GUI** (fd duplicado): `Ready`, `Imports { archivos locales,
  módulos no locales }`, `Delta { versión de Minecraft, secciones cambiadas o
  nuevas, claves quitadas, ms del script }` o `ScriptError { tipo, texto del
  traceback sin marcos del runner, archivo y línea }`. Después de `Delta` o
  `ScriptError` el worker termina; el fin de la tubería marca el final.
- **Sección en el delta:** clave `IVec3` + hash + paleta por **nombre** (los ids
  son locales a cada proceso, W6) + `bits` + palabras de datos `u64` tal cual.
  Una sección uniforme manda un solo nombre.
- **Por qué tubería y no memoria compartida.** En la conversación propuse
  "memoria compartida"; al diseñarlo elegí la tubería. Los deltas normales son
  pequeños (pocas secciones), la tubería da GB/s y se ahorra la limpieza de
  archivos temporales y mapeos (procesos matados a mitad, Windows sin
  `/dev/shm`). El único caso grande es la primera carga de un mundo enorme; se
  mide en el cierre y, si pasara del objetivo, se cambia el transporte de
  esa primera carga sin tocar el resto.

### 1.3 Hash por sección (W30)

- El worker calcula en Rust, en paralelo, un hash xxh3 de la
  **representación** de cada sección: nombres de la paleta en orden + `bits` +
  palabras de datos. Manda solo las secciones cuyo hash no está en `known` o
  difiere, y las claves de `known` que ya no existen.
- La GUI guarda los hashes que recibe y nunca los recalcula, así que no hay
  que mantener dos implementaciones iguales.
- Un falso "cambió" (misma forma con otra representación, p. ej. paleta en
  otro orden) solo cuesta re-mallar una sección de más. Un falso "igual" solo
  puede venir de una colisión de 64 bits.
- Se descartó un hash canónico del contenido (normalizar la paleta cuesta
  recorrer las 4096 celdas de cada sección) y la huella de W15 (por bloque, más
  lenta y pensada para otra cosa).
- Dependencia nueva: crate `xxhash-rust` (feature `xxh3`) en `cantera-world`.

### 1.4 Vigilancia de archivos (W31, revisa W26)

- Crate `notify`: se vigilan las **carpetas** del script y de sus módulos
  locales, y se filtra por nombre de archivo. Así funciona aunque el editor
  guarde escribiendo un temporal y renombrándolo.
- Debounce de ~20 ms tras el último evento.
- Red de seguridad: cada ~1 s se comparan los `mtime` de los archivos vigilados
  (por si se pierde un evento, o en unidades de red donde `notify` no avisa).
- Antes de lanzar, se comparan los bytes del script y de sus módulos locales
  con los de la última ejecución; si no cambió nada (un "guardar" sin cambios),
  no se recarga.

### 1.5 La GUI aplica el delta en O(cambiado)

- Se traduce cada paleta de nombres a ids locales: trabajo por entrada de
  paleta, no por celda (`World::insert_raw_section` / `Section::from_raw`, que
  valida `bits` y longitud).
- `Arc::make_mut` sobre la base del `EditedWorld` (solo copia si un trabajo de
  fondo, p. ej. una exportación, todavía la tiene) y se actualiza el mapa de
  hashes.
- `rebase`: la capa de ediciones se queda tal cual.
- Se re-mallan con rayon solo las secciones cambiadas y sus 6 vecinas, se suben
  solo esos buffers a la GPU y se pide repintar en el acto.

### 1.6 `check()` incremental (W32)

- `check()` corre en Rust dentro de la GUI, sin Python, sobre la vista base +
  ediciones (`materialize()`, que es copy-on-write y cuesta lo editado).
- Las reglas por bloque (soporte, puertas, camas, plantas altas, fluidos) solo
  miran vecinos a 1 bloque en los ejes, así que basta con recalcular las
  secciones cambiadas y sus 6 vecinas. La GUI guarda un caché de avisos por
  sección. `too_new` se recalcula con los conteos (barato).
- La regla global de bloques flotantes corre **después** de pintar el cuadro, en
  un hilo de fondo, y se cancela si llega otra recarga.

### 1.7 Piezas nuevas o cambiadas

| Pieza | Dónde | Qué hace |
|---|---|---|
| `EditedWorld` + `WorldEditStack` | `cantera-world/src/edited.rs` | Base `Arc<World>` + capa de ediciones dispersa por secciones (secciones paletizadas con un id centinela interno `NO_EDIT` para "sin edición"; el aire sí es una edición). `get`, `set`, `rebase`, deshacer y rehacer, `materialize()` y conteos. |
| Delta de secciones | `cantera-world/src/delta.rs` | `section_hashes()`, `encode_delta(known)`, `decode_delta(bytes)`, `apply_delta(...)`, `Section::from_raw`, `World::insert_raw_section`. Lo usan el worker (codifica) y la GUI (decodifica). |
| `check_sections` | `cantera-world/src/check.rs` | Las reglas por bloque sobre un conjunto de secciones, devolviendo avisos por sección. `check()` pasa a usarlo por dentro. |
| Formato `*.edits.json` | `cantera-world/src/edits_file.rs` | `{format, mc_version, edits: [[x, y, z, "minecraft:..."] o [x0, y0, z0, x1, y1, z1, "minecraft:..."], ...]}`. Lo leen la GUI y Python. |
| `World.apply_edits(path)`, `_delta`, `_shown` | `cantera-py` | Aplicar ediciones para `cantera run`, el MCP y los agentes; codificar el delta en el worker; registrar el mundo de un `w.save()` sin ruta en modo GUI. |
| Worker | `cantera/_worker.py` | Precarga, espera la orden, ejecuta, elige el mundo mostrado (el del último `w.save()` sin argumentos; si no, el único `World` en los globales; si no, error claro), manda delta, imports y errores. |
| Buscador de Python compartido | `cantera-core/src/python.rs` (sale de `cantera-cli/src/run.rs`) | Lo usan la CLI y la GUI. |
| GUI migrada | `cantera-gui` | `Project` usa `EditedWorld`; herramientas, selección, pick y mallador pasan a `IVec3`, con chunks = secciones. Modelos convertidos vía `World::from_grid`. Proyectos viejos se siguen leyendo. |
| Render de la GUI | `cantera-gui/src/view/` | Fusión de caras con textura repetida, LOD lejano, descarte por cámara, reutilización de buffers (sección 3). |
| Modo script | `cantera-gui/src/script/` (`pool.rs`, `watch.rs`, `protocol.rs`, `mod.rs`) + panel | Pool de workers, vigilancia, aplicar deltas, panel de salida, errores y avisos. |

### 1.8 Flujo de una recarga

1. El editor guarda → `notify` avisa → 20 ms de debounce → los bytes cambiaron.
2. Si hay un script corriendo, se mata. El worker de reserva recibe `Run` con
   los hashes conocidos; se arranca otro de reserva.
3. El script corre (sus `print` llegan al panel en vivo por stderr).
4. El worker hashea las secciones en paralelo y manda el `Delta`.
5. La GUI, en un hilo, traduce paletas, aplica el delta a la base (`rebase`) y
   re-malla las secciones cambiadas y sus vecinas con rayon.
6. En el hilo de la interfaz: se suben solo esos buffers y se pinta el cuadro.
7. Después del cuadro: `check()` de esas secciones (rápido) y la regla de
   flotantes en segundo plano, cancelable.

Si el script falla, **lo último bueno se queda en pantalla**, marcado como
desactualizado, y el error sale en el panel.

---

## 2. Migración de la GUI a `EditedWorld`

**Coordenadas.** Todo pasa de `UVec3` a `IVec3` (coordenadas de mundo con
signo). Un modelo convertido se coloca con su esquina mínima en `(0, 0, 0)`,
así que sus coordenadas no cambian respecto a hoy.

**Límites al editar.** `World` no tiene límites, pero la GUI sí los necesita
para el pick y los pinceles:
- En `y`, el rango de Minecraft Java 1.18+ (todas las versiones soportadas son
  ≥ 1.20): de −64 a 319. Colocar fuera de ese rango no hace nada, igual que
  hoy "colocar fuera de la rejilla".
- En `x` y `z` no hay límite. El rayo del pick se recorta a la caja de lo
  construido, ampliada 1 bloque, para poder colocar pegado al borde.

**Mallador.** El trait `Voxels` deja de exponer `size()` y pasa a recorrer
claves de sección (`IVec3`). Cada sección se lee una vez con
`World::read_section` y la capa de ediciones se superpone encima; los bordes de
las 6 vecinas se leen igual. `dirty_chunks` devuelve claves de sección (la de
la celda y la vecina, si la celda toca un borde).

**Herramientas y selección.** `brush_cells`, `mirror_cells`, `Selection` y
`fill/replace/hollow_selection` pasan a `IVec3`. La simetría se refleja
respecto al centro de la caja de lo construido (hoy: respecto al centro de la
rejilla). `plan_replace` sobre todo el mundo recorre las secciones en paralelo,
no las celdas una por una.

**Deshacer.** `WorldEdit` guarda `(IVec3, antes, después)` como hoy
`CellChange`. Un relleno de selección grande guarda cajas en lugar de celdas
cuando el "antes" es uniforme, para no gastar memoria (el límite de bytes de
`EditStack` se mantiene).

**Conteos y lista de materiales.** Conteos de la base (se recalculan por
sección solo para las secciones del delta) más un delta calculado desde la
capa de ediciones, en lugar de recorrer todo en cada cambio.

**Archivo de proyecto.** `FORMAT` sube a 2: coordenadas `IVec3` y un campo
`source` que es un modelo (como hoy) o un script. Al leer un formato 1, sus
celdas `UVec3` se convierten a `IVec3` con origen 0. En modo script, las
ediciones viven en `*.edits.json` (W25); el `.cantera` solo guarda la ruta del
script y los ajustes de la vista.

**Exportar.** `materialize()` aplica la capa sobre un clon copy-on-write de la
base y exporta en streaming con lo que ya existe (W2). No se arma ninguna
rejilla densa.

---

## 3. Render de mundos grandes en la GUI (W33)

Hoy cada cara visible es un quad y se dibujan todos los chunks siempre. Para
un terreno de 2000×2000 eso no escala. Cambios, conservando texturas y formas:

- **Fusión de caras (greedy) con textura repetida.** Las caras de cubo
  completo con el mismo bloque y la misma orientación se fusionan en
  rectángulos, por capa, como hace `cantera-render`. El vértice lleva la
  posición del tile en el atlas y una UV local en bloques (0..ancho,
  0..alto); el fragment shader hace `slot.xy + fract(uv) * slot.zw` y muestrea
  con `textureSampleGrad` usando las derivadas de la UV sin envolver, para que
  las mips no hagan costuras en los bordes de cada repetición (el atlas ya
  tiene márgenes que repiten la textura). Formas no cúbicas (losas,
  escaleras, plantas) se quedan como hoy.
- **LOD lejano.** Las secciones lejanas se mallan a 2× y 4× con el bloque
  representativo (el visible más común, como `cantera-render`) y se pintan con
  el color medio de su textura (la mip de 1 px del tile). Distancias de cambio
  con histéresis para que no parpadee.
- **Descarte por cámara.** Cada chunk guarda su caja; se comprueba contra el
  frustum antes de dibujar.
- **Buffers reutilizados.** Si el buffer de un chunk tiene capacidad, se
  escribe con `queue.write_buffer` en lugar de crear uno nuevo; solo los chunks
  cambiados se suben.
- El pick sigue haciendo el recorrido de rayo por bloques, no por quads, así
  que no le afecta la fusión.

---

## 4. Errores y casos raros

| Caso | Qué pasa |
|---|---|
| No hay Python con `cantera` | Mismo mensaje que `cantera run` (intérpretes probados y cómo arreglarlo) en el panel; la GUI sigue usable. Ajuste persistente "Intérprete de Python". |
| El worker de reserva no llega a "listo" (import roto, Python viejo) | Se muestra su stderr en el panel; no se reintenta en bucle: se vuelve a intentar al siguiente guardado. |
| El script lanza una excepción o tiene un error de sintaxis | `ScriptError` con el traceback sin marcos del runner, en el panel. Lo último bueno sigue en pantalla, marcado como "desactualizado". |
| El script tarda mucho o se cuelga | Indicador "ejecutando… 12 s" y botón Cancelar (mata el proceso). Un guardado nuevo también lo mata y empieza otro. |
| El worker muere a mitad (crash nativo, lo matan) o manda un mensaje mal formado | Se descarta todo lo recibido de esa ejecución; nunca se aplica un delta a medias (el `Delta` se decodifica y valida entero antes de tocar la base). Panel: "el proceso de Python terminó sin resultado (código N)" + su stderr. |
| Delta con una sección inválida (`bits` imposible, longitud mal) | Igual: se rechaza el delta entero con un mensaje. |
| El script no crea ningún `World` o crea varios sin `w.save()` | Error claro: "termina el script con `w.save()` para elegir qué mundo mostrar". |
| El script escribe archivos (`w.save("x.litematic")`) | Se respetan: es lo que pide el script. En modo GUI, un `w.save()` sin argumentos solo marca el mundo mostrado y no escribe nada. |
| El script imprime muchísimo | El panel guarda las últimas ~10.000 líneas; la tubería se lee en su propio hilo, así que el worker nunca se bloquea por un buffer lleno. |
| Guardados muy seguidos | El debounce agrupa ráfagas; si llega otro guardado mientras corre, se mata y se relanza con la última versión. |
| Se pierde un evento de `notify` (o unidad de red) | La comprobación de `mtime` cada ~1 s lo recoge. |
| Ediciones que caen dentro de lo que el script quitó | Se mantienen (la capa manda) y se avisa: "N ediciones están sobre aire del script". |
| `*.edits.json` de otra versión de Minecraft | Se cargan; los bloques que no existen en la versión elegida se reportan como en `check()` (`too_new`). |
| El script se borra o se renombra | Panel: "no se encuentra el script"; se sigue vigilando la carpeta hasta que vuelva. |
| Ediciones sin guardar al cerrar | El `*.edits.json` se guarda automáticamente tras cada edición (escritura atómica), así que no hay nada que perder. |
| Se cierra la GUI | Se matan los workers (también si la GUI muere: se crean con su stdin conectado a la GUI y terminan al ver EOF). |

---

## 5. Pruebas y criterio de cierre

**Tests de Rust (`cantera-world`):**
- `EditedWorld`: aplicar, deshacer y rehacer contra una referencia celda por
  celda; `rebase` mantiene la capa; `materialize` coincide con aplicar las
  ediciones a mano; editar a aire funciona (el centinela no se confunde con
  aire); un relleno de 10⁷ celdas no dispara la memoria.
- Delta: ida y vuelta conserva `fingerprint` (W15); con `known` igual a los
  hashes actuales el delta está vacío; cambiar un bloque manda solo su
  sección; quitar una sección la manda en "quitadas"; un delta truncado o con
  `bits` inválido da error y no toca el mundo; las paletas se traducen sin
  depender de los ids del otro proceso.
- `check_sections` sobre las secciones cambiadas + vecinas da los mismos
  avisos que `check()` completo (propiedad sobre mundos aleatorios).
- `*.edits.json`: ida y vuelta; las cajas se expanden igual.

**Tests de Python:** `apply_edits` da la misma huella que la GUI; el worker en
un subproceso de prueba elige el `World` correcto, reporta los imports
locales, manda solo lo cambiado en una segunda ejecución con `known`, y los
`print` del script no corrompen el protocolo.

**Tests de la GUI (sin ventana, como hoy en `test_support.rs`):** todos los
tests actuales de herramientas, proyecto y mallado siguen pasando tras la
migración; leer un proyecto de formato 1; aplicar un delta re-malla solo las
secciones cambiadas y sus vecinas (se cuentan); la fusión de caras produce la
misma superficie que sin fusión (mismas celdas cubiertas, menos quads); el
descarte por cámara no quita chunks visibles; el pool mata al que corre y
promueve al de reserva (con un worker falso).

**Criterio de cierre medido** (marca de tiempo en el log de la GUI: `mtime` del
archivo guardado → cuadro presentado; 5 repeticiones, se apunta la mediana):
1. `pueblo`: cambiar una línea que mueve una casa y guardar: **< 150 ms**.
2. `ciudad` y un ejemplo nuevo de terreno de 2000×2000 (`terreno.py`):
   sobrecarga (total − ms del script) **< 150 ms**; se apunta también la
   primera carga completa.
3. Durante todo lo anterior, la ventana responde (ningún cuadro tarda más de
   50 ms en el hilo de la interfaz).
4. Retocar 3 bloques a mano, cambiar el script, recargar: los 3 retoques
   siguen ahí; `cantera run` del mismo script con `w.apply_edits(...)` da la
   misma huella que exportar desde la GUI.
5. Un modelo convertido (aceptación de la GUI v1) se sigue viendo, editando y
   exportando igual que antes.

---

## 6. Orden por hitos

1. **Motor:** `EditedWorld`, `WorldEditStack`, delta (hash, codificar,
   decodificar, aplicar), `check_sections`, `*.edits.json` en `cantera-world`,
   con sus tests. Sin tocar la GUI.
2. **Python:** `World.apply_edits`, `_delta`, `_shown`, `cantera/_worker.py`,
   buscador de Python compartido, stubs y guía (`AGENTS.md` menciona
   `apply_edits`).
3. **Migración de la GUI:** `Project`, mallador, pick, herramientas,
   selección, proyecto formato 2, exportación. Se cierra con todos los tests
   actuales en verde y la aceptación manual de un modelo.
4. **Render de mundos grandes:** fusión de caras con textura repetida,
   descarte por cámara, buffers reutilizados, LOD.
5. **Modo script:** pool de workers, protocolo, vigilancia, aplicar deltas,
   `check()` incremental, panel de salida, errores y avisos.
6. **Cierre:** ejemplo `terreno.py`, mediciones del criterio, corrección de W5
   y del `CHANGELOG`, decisiones nuevas en el registro, estado de la fase en
   la hoja de ruta.

Cada hito se puede revisar y hacer commit por separado; el 3 es el más grande
y el que más riesgo tiene, por eso va antes del render y del modo script.
