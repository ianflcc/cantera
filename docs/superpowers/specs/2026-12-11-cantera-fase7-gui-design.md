# Fase 7: la GUI abre scripts, recarga en vivo y usa `World`

Diseño de la fase 7 de la hoja de ruta (`2026-12-11-cantera-python-roadmap.md`).
Las decisiones numeradas (W22–W26) están también en
`2026-12-11-cantera-world-arquitectura-y-decisiones.md`.

| Sección | Estado |
|---|---|
| 1. Arquitectura y piezas | aprobada (2026-12-11) |
| 2. Migración de la GUI a `EditedWorld` | borrador, falta revisarla |
| 3. Errores y casos raros | borrador, falta revisarla |
| 4. Pruebas y criterio de cierre | borrador, falta revisarla |
| 5. Orden por hitos | borrador, falta revisarla |

## Objetivo y uso esperado

Tú o un agente escriben un script de cantera en un editor externo y la GUI
queda abierta al lado como visor en vivo: cada vez que se guarda el script, la
GUI lo vuelve a ejecutar y actualiza lo que cambió. De vez en cuando se retoca
algo a mano en la GUI, y ese retoque no se pierde al recargar.

Lo que pide la hoja de ruta:
- Abrir un `.py` en la GUI y verlo renderizado.
- Recarga en vivo al guardar, actualizando solo las secciones que cambiaron.
- Ediciones a mano guardadas como capa encima del resultado del script.
- Panel con la salida y los errores del script y los avisos de `check()`.
- La GUI usa `World` en lugar de `BlockGrid` para modelos grandes.

**Terminado cuando:** se edita un script en un editor externo, la GUI se
actualiza en menos de 1 s para cambios locales y las ediciones a mano
sobreviven la recarga. La sección 4 define cómo se mide.

## Lo que había antes de empezar

- **La GUI no usa `cantera-render`.** `cantera-gui/Cargo.toml` no depende de él,
  aunque el `CHANGELOG` (fase 3) y W5 decían lo contrario. La GUI tiene su
  propio mallador, con texturas y formas (escaleras, losas, plantas), mejor
  que los cubos de un color de `cantera-render`.
- **La GUI está construida entera sobre `EditedGrid`**, una rejilla densa de
  tamaño fijo con coordenadas `UVec3`: herramientas, selección, deshacer,
  archivo de proyecto, pick y mallador. Una ciudad de 2000×384×2000 en denso
  ocuparía ~6 GB.
- `EditedGrid` ya funciona como "base + capa de ediciones + `rebase`", que es el
  modelo que la fase necesita. Los chunks del mallador miden 16³, igual que
  las secciones de `World`, y `World::take_dirty()` ya existe.
- `cantera run` ya sabe encontrar un Python que tenga `cantera` y ejecutar un
  script en un subproceso (`cantera._run`).

## Decisiones de partida (tomadas con Ian)

- **Migración completa** (W23): un solo documento, `EditedWorld`, para todo. Los
  modelos convertidos también pasan a `World`. No quedan dos caminos paralelos.
- **Subproceso + volcado binario** (W24): el script corre en un Python aparte y
  su `World` llega a la GUI en un archivo `.cworld` propio, sin gzip.
- **Ediciones en un archivo junto al script** (W25): `casa.py` →
  `casa.edits.json`, y Python gana `w.apply_edits(...)` para que `cantera run`,
  el MCP y los agentes obtengan lo mismo que la GUI.

---

## 1. Arquitectura y piezas (aprobada)

**Decisiones técnicas:**
- **La GUI se queda con su renderer** (texturas y formas); solo cambia de dónde
  lee. Se corrigen W5, el mapa de crates y el `CHANGELOG` (W22).
- **Vigilancia de archivos por sondeo de `mtime`** cada ~250 ms con debounce,
  sin el crate `notify` (W26). Los editores en Windows guardan renombrando
  archivos, cosa que confunde a los watchers, y el conjunto de archivos es
  pequeño.
- **`check()` corre en Rust dentro de la GUI**, en un hilo de fondo sobre el
  `World` cargado. No necesita Python.

**Piezas nuevas o cambiadas:**

| Pieza | Dónde | Qué hace |
|---|---|---|
| `EditedWorld` + `WorldEdit` + `WorldEditStack` | `cantera-world/src/edited.rs` | Base `Arc<World>` + capa de ediciones dispersa por secciones (reutiliza el almacenamiento paletizado, con un id centinela para "sin edición"), así que rellenar una selección enorme sale barato. Incluye `rebase`, deshacer y rehacer, `materialize()` para exportar (copy-on-write, barato) y conteos. |
| Formato de ediciones `*.edits.json` | `cantera-world/src/edits_file.rs` | `{format, mc_version, edits: [[x, y, z, "minecraft:..."], ...]}`, con cajas agrupadas cuando se puede. Lo leen la GUI y Python. |
| Volcado binario `.cworld` | `cantera-world/src/dump.rs` | Secciones crudas: clave + paleta por nombre + índices + hash de contenido por sección. Sin gzip; se escribe y se lee en paralelo. Usa nombres y no ids, porque los ids son locales al proceso (W6). |
| `World._dump(path)`, `World.apply_edits(path)` | `cantera-py` | Volcado para la GUI; aplicar ediciones para `cantera run`, el MCP y los agentes. |
| Modo GUI del runner | `cantera/_run.py` | Con `CANTERA_GUI_DUMP=...`: elige el `World` que se muestra (el del último `w.save()` sin argumentos; si no hay, el único `World` en los globales del script; si no, un error claro) y reporta los `.py` locales que se importaron (incluidos los de `c.template(...)`) para vigilarlos. |
| Buscador de Python compartido | sale de `cantera-cli/src/run.rs` | Va a un módulo que usan la CLI y la GUI. |
| GUI migrada | `cantera-gui` | `Project` usa `EditedWorld`. Herramientas, selección, pick y mallador pasan a `IVec3`, con chunks = secciones. Los modelos convertidos entran con `World::from_grid`. Los proyectos viejos (`UVec3`) se siguen cargando. |
| Modo script | `cantera-gui/src/script.rs` + panel | Abrir `.py`, trabajo de ejecución cancelable, vigilancia, recarga con diff por hash de sección (solo se re-mallan las secciones distintas y sus vecinas) y panel de salida, errores y avisos de `check()`. |

**Flujo de una recarga:** se guarda el script → el sondeo detecta el cambio →
se lanza el subproceso (si había uno corriendo, se cancela) → `.cworld` → la
GUI lo lee en un hilo → compara hashes por sección → `rebase` del
`EditedWorld` (la capa de ediciones se mantiene) → re-malla solo lo distinto →
`check()` en segundo plano → panel. Si el script falla, **lo último bueno se
queda en pantalla** y el error sale en el panel, igual que hoy con una
conversión fallida.

---

## 2. Migración de la GUI a `EditedWorld` (borrador)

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
`World::read_section` y la capa de ediciones se superpone encima, de modo que
el coste por chunk es el mismo que hoy. `dirty_chunks` devuelve claves de
sección (la de la celda y la vecina, si la celda toca un borde).

**Herramientas y selección.** `brush_cells`, `mirror_cells`, `Selection` y
`fill/replace/hollow_selection` pasan a `IVec3`. La simetría se refleja
respecto al centro de la caja de lo construido (hoy: respecto al centro de la
rejilla). `plan_replace` sobre todo el mundo recorre las secciones en paralelo,
no las celdas una por una.

**Deshacer.** `WorldEdit` guarda `(IVec3, antes, después)` como hoy
`CellChange`. Un relleno de selección grande guarda cajas en lugar de celdas
cuando el "antes" es uniforme, para no gastar memoria (el límite de bytes de
`EditStack` se mantiene).

**Conteos y lista de materiales.** `World::stats` sobre la base más un delta
calculado desde la capa de ediciones, en lugar de recorrer todo en cada
cambio.

**Archivo de proyecto.** `FORMAT` sube a 2: coordenadas `IVec3` y un campo
`source` que es un modelo (como hoy) o un script. Al leer un formato 1, sus
celdas `UVec3` se convierten a `IVec3` con origen 0. En modo script, las
ediciones viven en `*.edits.json` (W25); el `.cantera` solo guarda la ruta del
script y los ajustes de la vista.

**Exportar.** `materialize()` aplica la capa sobre un clon copy-on-write de la
base y exporta en streaming con lo que ya existe (W2). No se arma ninguna
rejilla densa.

---

## 3. Errores y casos raros (borrador)

| Caso | Qué pasa |
|---|---|
| No hay Python con `cantera` | Mismo mensaje que `cantera run` (lista de intérpretes probados y cómo arreglarlo) en el panel; la GUI sigue usable. Ajuste persistente "Intérprete de Python". |
| El script lanza una excepción | Traceback sin los marcos del runner en el panel, con la línea clicable si el editor lo permite (fuera de alcance: solo texto). Lo último bueno sigue en pantalla, marcado como "desactualizado". |
| Error de sintaxis | Igual que una excepción. |
| El script tarda mucho o se cuelga | Indicador "ejecutando… 12 s" y botón Cancelar (mata el subproceso). Un guardado nuevo cancela la ejecución anterior y empieza otra. |
| El script no crea ningún `World` o crea varios sin `w.save()` | Error claro: "termina el script con `w.save()` para elegir qué mundo mostrar". |
| El script escribe archivos (`w.save("x.litematic")`) | Se respetan: es lo que pide el script. En modo GUI, un `w.save()` sin argumentos solo vuelca a la GUI y no escribe ningún `.litematic`. |
| `.cworld` truncado o de otra versión | Se rechaza con un mensaje; nunca se aplica a medias. Se escribe a un temporal y se renombra al terminar. |
| Ediciones que caen dentro de lo que el script quitó | Se mantienen (la capa manda) y se avisa: "N ediciones están sobre aire del script". |
| `*.edits.json` de otra versión de Minecraft | Se cargan; los bloques que no existen en la versión elegida se reportan como en `check()` (`too_new`). |
| El script se borra o se renombra | Panel: "no se encuentra el script"; se deja de vigilar hasta que vuelva. |
| Ediciones sin guardar al cerrar | El `*.edits.json` se guarda automáticamente tras cada edición (escritura atómica), así que no hay nada que perder. |

---

## 4. Pruebas y criterio de cierre (borrador)

**Tests de Rust (`cantera-world`):**
- `EditedWorld`: aplicar, deshacer y rehacer contra una referencia celda por
  celda; `rebase` mantiene la capa; `materialize` coincide con aplicar las
  ediciones a mano; un relleno de 10⁷ celdas no dispara la memoria.
- `.cworld`: ida y vuelta conserva `fingerprint` (W15); un archivo truncado da
  error; el hash por sección no depende de uniforme frente a paletizada.
- `*.edits.json`: ida y vuelta; cajas agrupadas se expanden igual.

**Tests de Python:** `apply_edits` da la misma huella que la GUI;
`_run.py` en modo GUI elige el `World` correcto y reporta los imports locales.

**Tests de la GUI (sin ventana, como hoy en `test_support.rs`):** todos los
tests actuales de herramientas, proyecto y mallado siguen pasando tras la
migración; leer un proyecto de formato 1; recargar un script cambiado
re-malla solo las secciones que difieren (se cuentan).

**Criterio de cierre medido:**
1. Con el ejemplo `pueblo` abierto, cambiar una línea que mueve una casa y
   guardar: desde el guardado hasta el cuadro actualizado, **< 1 s** en esta
   máquina. Se mide con una marca de tiempo en el log de la GUI, en 5
   repeticiones, y se apunta la mediana.
2. Con `ciudad` abierto: se mide y se apunta el tiempo de recarga. Sin
   objetivo duro, pero la ventana no se congela (todo corre en hilos).
3. Retocar 3 bloques a mano, cambiar el script, recargar: los 3 retoques
   siguen ahí; `cantera run` del mismo script con `w.apply_edits(...)` da la
   misma huella que exportar desde la GUI.
4. Un modelo convertido (aceptación de la GUI v1) se sigue viendo, editando y
   exportando igual que antes.

---

## 5. Orden por hitos (borrador)

1. **Motor:** `EditedWorld`, `WorldEditStack`, `.cworld`, `*.edits.json` en
   `cantera-world`, con sus tests. Sin tocar la GUI.
2. **Python:** `World._dump`, `World.apply_edits`, modo GUI de `_run.py`,
   stubs y guía (`AGENTS.md` menciona `apply_edits`).
3. **Migración de la GUI:** `Project`, mallador, pick, herramientas,
   selección, proyecto formato 2, exportación. Se cierra con todos los tests
   actuales en verde y la aceptación manual de un modelo.
4. **Modo script:** buscador de Python compartido, abrir `.py`, ejecución
   cancelable, vigilancia, recarga con diff, panel de salida/errores/`check()`.
5. **Cierre:** mediciones del criterio, corrección de W5 y del `CHANGELOG`,
   decisiones nuevas en el registro, estado de la fase en la hoja de ruta.

Cada hito se puede revisar y hacer commit por separado; el 3 es el más grande
y el que más riesgo tiene, por eso va antes del modo script y no después.
