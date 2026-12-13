# cantera para agentes: hoja de ruta (Python + núcleo en Rust)

## Estado (2026-12-11)

| Fase | Estado |
|---|---|
| 1. Núcleo de mundo | completada |
| 2. Bindings de Python | completada |
| 3. Render sin ventana | completada |
| 4. Plantillas y transformaciones | completada |
| 5. Generación procedural y numpy | completada |
| 6. Herramientas para el agente | completada, criterio de cierre verificado con una sesión headless de Claude Code |
| 7. Integración con la GUI | completada (2026-12-12) |
| 8. Exportar directo a un mundo | completada (2026-12-12) |

Cómo está hecho y por qué: `2026-12-11-cantera-world-arquitectura-y-decisiones.md`.
Qué añadió cada fase: `CHANGELOG.md`. Guía de uso: `crates/cantera-py/README.md`.

## Objetivo final

Que un agente (Claude Code u otro) pueda **construir estructuras enormes de
Minecraft escribiendo Python**: desde una casa con escaleras y puertas bien
orientadas hasta una ciudad entera con terreno, murallas y cientos de
edificios. Además, que pueda **ver lo que construyó**, corregirlo y exportarlo
a `.litematic` / `.schem` (y, más adelante, directo a un mundo), todo con un
consumo de memoria y CPU mínimo.

Cómo se ve al final:

```python
import cantera as c

w = c.World()
w.terrain(c.noise.heightmap(2000, 2000, seed=7), top="grass_block", fill="dirt")
casa = c.template("casas/casa_roble.py")
for lote in c.layout.grid((0, 0), (2000, 2000), spacing=40):
    w.paste(casa, w.surface(lote), rotate=c.random.choice([0, 90, 180, 270]))
w.check()                                  # avisos: bloques flotando, puertas rotas…
w.render("vista.png", angle="iso")         # el agente mira y corrige
w.save("ciudad.litematic")
```

### Principios que se respetan en todas las fases

1. **Python da órdenes, Rust hace el trabajo.** Ninguna API obliga a iterar
   bloque por bloque en Python; cada operación grande es una sola llamada.
2. **El espacio vacío no cuesta.** La memoria crece con lo construido, no con
   el tamaño de la caja que lo contiene.
3. **Todo en paralelo y sin el GIL.** Las operaciones pesadas usan `rayon` y
   liberan el GIL.
4. **Copiar no cuesta.** Repetir una estructura comparte memoria (copy-on-write).
5. **El agente siempre puede verse.** Cada fase deja algo que el agente puede
   inspeccionar (estadísticas, cortes, imágenes, avisos).
6. **Medido, no supuesto.** Cada fase tiene benchmarks con números objetivo y
   corren en CI.

### Objetivos de rendimiento globales

| Caso | Objetivo |
|---|---|
| Mundo de 2000×384×2000 con terreno + 500 edificios | < 500 MB de RAM |
| `fill` de 100 millones de bloques | < 1 s |
| `paste` de una plantilla de 50k bloques, 500 veces | < 2 s, memoria casi constante |
| `import cantera` | < 100 ms |
| Render iso de una ciudad completa | < 3 s con GPU |
| Exportar 100 millones de bloques a `.litematic` | < 10 s |

---

## Fase 1: núcleo de mundo (`cantera-world`)

**Meta:** una estructura de datos en Rust capaz de guardar mundos enormes,
con primitivas rápidas y exportación, sin Python todavía.

**Se logra:**
- Crate nuevo `cantera-world`.
- **Almacenamiento por secciones de 16³** con paleta local e índices
  empaquetados en bits (1, 2, 4, 8 o 16 bits según la cantidad de bloques
  distintos), al estilo de Minecraft.
- **Secciones uniformes:** una sección de un solo bloque se guarda en O(1).
- **Mapa de chunks disperso:** las secciones que nunca se tocaron no existen.
- **Registro global de bloques:** cada id con estado
  (`minecraft:oak_stairs[facing=north,half=bottom]`) se interna una vez a un
  `u32`; se valida contra la tabla de bloques de la versión de Minecraft.
- **Primitivas** paralelas por sección: `set`, `get`, `fill` (caja, hueca o
  sólida), `replace`, `sphere`, `ellipsoid`, `cylinder` (cualquier eje),
  `line` (Bresenham 3D), `polygon` extruido, `clear`.
- **Patrones** evaluados en Rust: bloque único, mezcla con pesos
  (`mix`), con semilla determinista.
- **Fast paths:** un `fill` que cubre secciones completas las marca como
  uniformes sin escribir celdas.
- **Exportación en streaming** a `.schem` y `.litematic` directamente desde
  las secciones, sin armar el arreglo denso.
- Conversión `World ↔ BlockGrid` para que `cantera convert` y la GUI sigan
  funcionando sin cambios.
- Estadísticas: bounding box, conteo por bloque (la lista de materiales que ya
  existe), memoria usada.
- **Benchmarks** (`criterion`) para `fill`, `sphere`, `set` masivo y export.

**Terminado cuando:** un test de Rust construye un mundo de 2000×384×2000 con
un `fill` de suelo y 10 000 esferas, lo exporta a `.litematic`, Litematica lo
carga bien y los benchmarks cumplen los objetivos de la tabla.

---

## Fase 2: bindings de Python (`cantera-py`)

**Meta:** que `pip install cantera` funcione en Windows, Linux y macOS, y que
un agente ya pueda construir y guardar desde Python.

**Se logra:**
- Crate `cantera-py` con **PyO3** y wheels **abi3** (uno por plataforma, para
  cualquier Python ≥ 3.9) con **maturin**.
- API de Python: `World`, `Block`, `mix`, todas las primitivas de la fase 1,
  `save`, `stats`, `materials`.
- **El GIL se libera** en todas las operaciones pesadas.
- Coordenadas como tuplas, rangos y objetos `Vec3`/`Box`, con mensajes de
  error claros (qué bloque no existe, sugerencias del nombre más parecido).
- **Errores con contexto:** las excepciones de Python indican qué llamada
  falló y por qué, para que el agente se corrija solo.
- **Stubs `.pyi` con docstrings completos**: el agente lee la API sin abrir el
  código.
- `cantera run script.py -o salida.litematic` en la CLI, que ejecuta un
  script con el intérprete del usuario.
- CI que compila y publica los wheels en cada release.

**Terminado cuando:** desde un venv limpio, `pip install` del wheel e
`import cantera` tardan menos de 100 ms, un script de ejemplo (castillo
simple) genera un `.litematic` válido y la sobrecarga de una llamada Python →
Rust está medida.

---

## Fase 3: render sin ventana (`cantera-render`)

**Meta:** que el agente pueda **ver** lo que construyó, rápido y barato.

**Se logra:**
- Separar el renderer de `cantera-gui` en `cantera-render`; la GUI pasa a
  usarlo, así que no hay dos renderers.
- **Render offscreen con wgpu** a PNG, sin ventana.
- **Greedy meshing** por sección: solo caras visibles, fusionadas.
- **Mallado incremental:** solo se vuelven a mallar las secciones modificadas
  (contador de versión por sección).
- **LOD** automático para vistas lejanas (2³, 4³, 8³ bloques por celda).
- Vistas: `iso` (4 ángulos), cámara libre (`eye`, `target`), `top` (mapa),
  `side`, `slice(y=…)`, y zoom a una región.
- Texturas y transparencia que ya existen en el preview de la GUI.
- **Respaldo sin GPU:** si no hay adaptador, usar el adaptador de software de
  wgpu, y para `top`/`slice` un render CPU puro que no necesita GPU.
- Opcional: rejilla de coordenadas y ejes en la imagen, para que el agente
  sepa dónde corregir.

**Terminado cuando:** `w.render("x.png")` de la ciudad de prueba tarda menos
de 3 s con GPU, funciona en una máquina sin GPU (más lento) y la GUI sigue
mostrando lo mismo que antes.

---

## Fase 4: plantillas y transformaciones

**Meta:** construir con piezas reutilizables, como hace una persona.

**Se logra:**
- `Template`: una región de bloques con un punto de anclaje.
- **Copy-on-write por sección:** pegar la misma plantilla N veces comparte
  memoria; solo se copia la sección que se edita después.
- `paste` con `rotate` (90/180/270) y `mirror` (x/z), **rotando también los
  estados de bloque** (escaleras, puertas, troncos, camas, vallas, etc.).
- Modos de pegado: reemplazar todo, ignorar aire, solo donde hay aire.
- `copy(región)` para sacar una plantilla de un mundo.
- Cargar `.schem`, `.litematic` y `.nbt` (estructuras vanilla) como plantillas.
- Usar un modelo 3D convertido con el pipeline actual como plantilla
  (`c.from_model("estatua.glb", height=60)`).
- `c.template("archivo.py")`: un script de Python que devuelve una plantilla,
  con caché para no recalcularla.

**Terminado cuando:** pegar una plantilla de 50k bloques 500 veces con
rotaciones aleatorias tarda menos de 2 s, la memoria apenas sube, y las
escaleras y puertas rotadas se ven correctas en Minecraft.

**Estado: completada (2026-12-11).** Medido en esta máquina: 500 pastes de una
plantilla de 50 653 bloques mezclados, con rotación y espejo al azar, tardan
0.29 s y la memoria sube ~28 MB (objetivo: < 2 s). Cubierta por tests de Rust
(paste contra una referencia celda por celda en todos los modos y
orientaciones) y de Python (`tests/test_templates.py`). Las escaleras y puertas
rotadas se comprueban por estado de bloque; la comprobación visual dentro del
juego queda para la aceptación manual.

---

## Fase 5: generación procedural y numpy

**Meta:** terreno, paisajes y patrones a gran escala sin bucles en Python.

**Se logra:**
- **Vistas numpy sin copia** de una región (buffer protocol): lectura y
  escritura de ids como arreglo `uint32`. numpy es dependencia opcional.
- `w.terrain(heightmap, top=…, fill=…, depth=…)`: un heightmap 2D a terreno.
- `w.from_array(arr, origin)` / `w.to_array(region)` para volúmenes 3D.
- **Ruido en Rust** (Perlin, Simplex, fractal/FBM, Worley) para no depender de
  librerías externas lentas.
- **Máscaras y consultas:** `surface(x, z)`, `highest(x, z)`,
  `where(block)`, `count(region, block)`, superficie expuesta, etc.
- **Pinceles:** `smooth`, `erode`, `overlay` (poner pasto encima),
  `scatter` (árboles/rocas distribuidos con Poisson disk).
- Utilidades de layout: rejillas, calles, distribución de lotes, caminos entre
  puntos.

**Terminado cuando:** un script genera 2000×2000 de terreno con biomas
simples, ríos y 1000 árboles en pocos segundos, y ningún paso necesita un
bucle Python sobre bloques.

**Estado: completada (2026-12-11).** Hecho: `World.terrain` (heightmap o mapa de
biomas por columna), `to_array` / `from_array`, ruido en Rust (`c.noise`:
Perlin, simplex, Worley, FBM, `heightmap`, `rivers`), `heightmap`, `highest`,
`surface`, `where`, `count(region=)`, `exposed`, `smooth`, `erode`, `overlay`,
`scatter` (Poisson disk), `road`, `fill_air`, `paste_many` y `c.layout`
(`grid`, `lots`). Medido en esta máquina: el script de aceptación (2000×2000
con tres biomas, ríos, agua y 1000 árboles con rotación aleatoria) tarda
~0.7 s y el mundo ocupa mucho menos de 500 MB (`tests/test_terrain.py`).

**Decisión (vistas numpy):** la hoja de ruta hablaba de vistas sin copia por
buffer protocol. Las secciones se guardan con paleta e índices empaquetados en
bits, así que no existe un buffer `uint32` contiguo que mostrar; además
PyO3 con `abi3-py39` no ofrece el buffer protocol. `to_array` y `from_array`
copian, en paralelo y sin el GIL; el cuello de botella real es el almacenamiento,
no esa copia. `spacing` de `scatter` se garantiza **entre bloques** (se muestrea
con un margen de √2 porque las posiciones se redondean).

---

## Fase 6: herramientas para el agente

**Meta:** que el agente construya bien a la primera y se corrija solo.

**Se logra:**
- `w.check()`: validaciones con coordenadas exactas, por ejemplo bloques que
  necesitan soporte (antorchas, puertas, camas, plantas), puertas y camas
  incompletas, agua o lava sin contener, estructuras flotantes y bloques
  inexistentes en la versión elegida.
- `w.describe(región)`: resumen en texto (dimensiones, bloques principales,
  capas) para que el agente razone sin imagen.
- **Guía para agentes** (`AGENTS.md` en el paquete) y una **skill de Claude
  Code** con el flujo construir → render → check → corregir.
- **Biblioteca de ejemplos** de distinto tamaño (casa, torre, castillo,
  pueblo, ciudad) que sirven de referencia y de test.
- **Servidor MCP** opcional sobre la misma API (`build`, `render`, `check`,
  `save`) para agentes que no ejecutan Python directamente.
- Determinismo: misma semilla, mismo resultado, para poder iterar sin que todo
  cambie.

**Estado: completada (2026-12-11).** Hecho: `World.check` (reglas por bloque
y estado en `cantera-world/src/check.rs`: soporte de antorchas, plantas,
alfombras, rieles, carteles, escaleras de mano, botones y linternas; puertas,
camas y plantas altas incompletas; agua y lava que fluyen; estructuras
flotantes por relleno 26-conexo desde la capa del suelo; bloques inexistentes
en la versión), `World.describe` y `World.fingerprint` (hash independiente del
proceso, del orden de ids y de la representación interna), `cantera.guide()` y
`AGENTS.md` dentro del paquete, `python -m cantera`, la skill
`skills/cantera-build`, los ejemplos `casa`, `torre`, `castillo`, `pueblo` y
`ciudad` (los cinco pasan `check()`; el pueblo se escribió usando solo la API de
la guía) y el servidor MCP `cantera.mcp` (JSON-RPC por stdio, sin dependencias).
Decisiones: (1) `check()` encontró errores reales en los propios ejemplos (una
aspillera detrás de una escalera de mano, farolas flotando por usar la altura
de otra columna), que es el uso que se busca; (2) el MCP ejecuta el código que
recibe con `exec`, igual que un prompt de Python, y lo avisa en su docstring;
(3) `fingerprint` hashea nombres y posiciones, no los bytes del archivo, porque
los `.litematic` llevan marcas de tiempo. Criterio de cierre verificado (2026-12-11): una sesión headless de Claude Code
(`claude -p`, v2.1.314) en una carpeta vacía con solo la skill `cantera-build`
instalada, sin los ejemplos, leyó la guía, construyó una aldea de 6 casas con
calles, 16 farolas y 7 árboles (3844 bloques, sin bucles sobre bloques), miró
los renders, corrigió dos detalles y terminó con `check()` limpio; al volver a
ejecutar su script por separado `check()` también salió limpio. Es una sola
corrida, no una estadística.

**Terminado cuando:** un agente, partiendo solo de la guía, construye un
pueblo completo sin errores de `check()` y el flujo con la skill funciona en
Claude Code.

---

## Fase 7: integración con la GUI

**Meta:** ver y retocar a mano lo que generó el código.

**Se logra:**
- Abrir un script `.py` en la GUI y verlo renderizado.
- **Recarga en vivo:** al guardar el script, la GUI vuelve a ejecutarlo y
  actualiza solo las secciones que cambiaron.
- Las ediciones a mano se guardan como capa encima del resultado del script
  (no se pierden al recargar).
- Panel con la salida y los errores del script y los avisos de `check()`.
- La GUI usa `World` en lugar de `BlockGrid` para modelos grandes.

**Terminado cuando:** se edita un script en un editor externo, la GUI se
actualiza en menos de 1 s para cambios locales y las ediciones a mano
sobreviven la recarga.

---

## Fase 8: exportar directo a un mundo (opcional)

**Meta:** construcciones demasiado grandes para Litematica.

**Se logra:**
- Escribir directamente archivos de región `.mca` (Anvil) de Minecraft Java,
  en una carpeta de mundo nueva o existente (con copia de seguridad).
- Iluminación recalculada o marcada para que el juego la recalcule.
- Exportar por partes a varios `.litematic` si hace falta.

**Terminado cuando:** una ciudad de 2000×2000 se abre en Minecraft como mundo
y se puede recorrer sin errores.

**Estado: completada (2026-12-12).** Hecho: escritura directa de regiones
Anvil `.mca` (Minecraft Java 1.18+) en paralelo con `isLightOn = 0`,
heightmaps `MOTION_BLOCKING` / `WORLD_SURFACE`, `y_offset` arbitrario,
preservación de chunks intactos, copias de seguridad automáticas
(`region.backup-<timestamp>`), generación de `level.dat` para carpetas nuevas
y exportación particionada a múltiples `.litematic` (`World::save_parts`).
Expuesto en Python (`World.save_world`, `World.save_parts`), CLI (`cantera
convert` / `cantera run` con `--world` y `--split`) y GUI (`Export to
Minecraft world…` y `Export split .litematic…`). Verificado con tests de Rust
y Python, incluyendo la exportación de un mundo de 2000×2000 (16 regiones,
15 625 chunks, `level.dat`) en menos de 3 s.

---

## Orden y dependencias

```
Fase 1 ──► Fase 2 ──► Fase 3 ──► Fase 6
              │          │
              ├──► Fase 4 ┤
              └──► Fase 5 ┘──► Fase 7 ──► Fase 8
```

- Desde la fase 2 un agente ya puede construir con Python.
- Desde la fase 3 puede verse y corregirse; ese es el primer punto
  realmente útil para cosas grandes.
- Las fases 4 y 5 pueden ir en paralelo.
