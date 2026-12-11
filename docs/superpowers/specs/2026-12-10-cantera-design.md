# cantera — Diseño (v1)

> Estado: **diseño aprobado** (secciones 1–5). Siguiente paso: plan de implementación.
> Fecha de inicio: 2026-12-10.

## Objetivo

Herramienta de código abierto en Rust que convierte cualquier modelo 3D descargado
(Sketchfab, etc.) en una construcción de Minecraft Java lista para pegar con
WorldEdit o construir con Litematica. Público: constructores de Minecraft, no
programadores. La v1 es una CLI; una GUI (egui o WASM) llegará después reutilizando
la misma librería.

**Criterio de éxito de la v1:** un `.glb`/`.obj`/`.stl` típico descargado de internet
se convierte con un solo comando en un `.schem` o `.litematic` que carga sin errores
en WorldEdit y Litematica, con colores reconocibles respecto al modelo original.

## Registro de decisiones

| # | Decisión | Elegido | Alternativas descartadas | Motivo |
|---|---|---|---|---|
| D1 | Lenguaje / forma | Rust, librería + CLI; GUI después | Addon de Blender (Python), app web | Binario único multiplataforma, rápido, sin depender de Blender; el core se reutiliza en GUI/WASM |
| D2 | Edición y formatos de salida | Java: `.schem` (Sponge) + `.litematic` | Bedrock `.mcstructure`, `.nbt` vanilla | Estándar de los constructores Java; `.nbt` limitado a 48³ |
| D3 | Versiones de Minecraft | 1.20 en adelante, elegible con `--mc-version` | 1.13+, solo la última | Una sola tabla moderna; bloques nuevos se filtran por versión |
| D4 | Origen de colores de bloques | Tabla incluida (solo números) + regenerable desde `.jar`/resource pack | Solo desde `.jar` del usuario; solo tabla | Funciona sin el juego instalado y soporta resource packs; no se redistribuyen texturas |
| D5 | Alcance v1 | Básico + hueco/macizo + paletas | Dithering, escaleras/losas | Dithering y bloques parciales quedan para v2 |
| D6 | Nombre | `cantera` | `cubar`, `blockify` | Corto, distintivo, poco usado |
| D7 | Licencia | `MIT OR Apache-2.0` | GPL-3.0, MIT | Estándar del ecosistema Rust |
| D8 | Idioma de CLI, código y README | Inglés | Español, bilingüe | Alcance global; docs de diseño internas en español |
| D9 | Algoritmo de voxelización | Muestreo denso de superficie + flood fill desde fuera | SAT triángulo-caja + paridad; ray casting por columnas | Robusto ante mallas sucias (no cerradas), color promediado sin ruido, paralelizable; base para escaleras/losas en v2 |
| D10 | Búsqueda de color | Fuerza bruta en OKLab + caché por color sRGB de 8 bits (el color medio se redondea a sRGB8 antes de emparejar) | KD-tree (`kiddo`) | Paletas ≤ ~400 bloques; menos dependencias |
| D11 | Formato de paletas propias | `.txt`, un id por línea, `#` comentarios | JSON, TOML | Editable por cualquiera sin saber formatos |
| D12 | Rejilla final | Densa `Vec<u16>`, límite 2²⁸ celdas | Sparse `HashMap` | Simple; 300³ ≈ 54 MB |
| D13 | Versión de `.schem` | Sponge v2 | Sponge v3 | Máxima compatibilidad (WE/FAWE antiguos, Amulet, Litematica); v3 no aporta sin entidades/biomas |
| D14 | Estados de bloque en v1 | Solo id, estado por defecto | Exportar propiedades | No hacen falta hasta escaleras/losas (v2) |
| D15 | Resumen de materiales | Conteos en core, formato (stacks) en CLI | Sin resumen; archivo CSV | Muy útil para survival, casi gratis |
| D16 | Sobrescritura de salida | Error si el archivo existe, salvo `--force` | Sobrescribir siempre | Evita perder schematics por accidente |
| D17 | Comunicación core → interfaz | Trait `Report` (`progress`, `warn`); errores con `thiserror` en core, `anyhow` en CLI | `println!`/`log` dentro del core | El core queda reutilizable en GUI/WASM |
| D18 | Metodología | TDD; CI con fmt + clippy `-D warnings` + tests en Windows/macOS/Linux | Tests al final | Formatos binarios fáciles de romper en silencio |
| D19 | Toolchain de desarrollo en Windows | `stable-x86_64-pc-windows-gnu` (MinGW vía winget/msys64) | MSVC Build Tools | El instalador de Build Tools exige UAC y se canceló (1602) en la sesión sin supervisión; CI sigue probando `windows-latest` con MSVC |
| D20 | glTF con `alphaMode` OPAQUE | Se ignora el alfa (factor base y textura) | Respetar siempre el alfa de la textura | La spec glTF lo manda; exportadores que dejan alfa basura harían descartar superficies enteras (corte alfa < 0.5) |
| D21 | Entradas degeneradas en `normalize` | Vértices no finitos no entran en el bounding box; error `Parse{options}` para `Size/Height` 0, `Scale` ≤ 0/NaN/inf, modelo de tamaño cero y `--height` en modelo plano | Dejar que NaN contamine las dimensiones | Una malla sucia no debe romper ni colgar la conversión (foco de revisión 3); `--height` en un plano no tiene sentido |
| D22 | Paletas: nombres e ids | Preset desconocido → `Parse{palette}` con la lista; presets y `.txt` comparten la misma búsqueda (id desconocido → aviso, duplicados colapsan) | Ignorar en silencio | Un error tipográfico debe verse; un solo camino de código |
| D23 | `VERSIONS` y `litematic_version` | Valores del plan, **provisionales** hasta la Tarea 17 | Dejarlos sin marcar | Hay que verificarlos contra `world_version` de `.jar` reales y el código de Litematica; no se pueden comprobar sin esos archivos |
| D24 | Verificación de D23 (Tarea 17) | `litematic_version` confirmada sin cambios (Version 6 hasta 1.20.4, 7 desde 1.20.5/1.20.6, SubVersion 1); `world_version` de 1.20 (3463), 1.21.11 (4671) y 26.2 (4903) leídos de los `.jar` y fijados con un test; añadidas 1.21.11 y 26.2 a `VERSIONS` | Dejar `VERSIONS` en 1.21.8 | Es lo que hay instalado en el launcher; Litematica rechaza archivos con `Version` mayor que la suya, así que escribir 7 para ≤1.20.4 sería un fallo real |
| D25 | Campo `added` con pocos `.jar` | Se genera con 1.20, 1.21.11 y 26.2: los bloques de 1.21–1.21.10 quedan con `added` = "1.21.11" (conservador: nunca se emite un bloque que no exista en la versión destino, pero `--mc-version 1.21.4` omite bloques como `tuff_bricks` que sí existen) | Descargar más `.jar` sin permiso | Mejora trivial al regenerar la tabla con más `.jar` (`cantera colors build --jar … --jar …`) |
| D26 | Dependencia `zip` | Solo `deflate` (`default-features = false`) | Features por defecto | Los `.jar` y resource packs usan deflate; evita compilar C (bzip2/zstd) |
| D27 | Salida de `convert` | Se escribe el archivo al final, desde memoria | Escribir en streaming | Un error a mitad de camino nunca deja un archivo truncado ni borra uno previo |
| D28 | Denylist ampliada | `test_instance_block` (bloque técnico de pruebas del juego, 1.21.11) | Dejarlo | No es un bloque de construcción |

## 1. Estructura y CLI

### Workspace

```
cantera/
├── Cargo.toml              # workspace, licencia MIT OR Apache-2.0
├── crates/
│   ├── cantera-core/       # librería: toda la lógica, sin nada de terminal
│   │   └── src/
│   │       ├── mesh.rs       # tipo Mesh común (triángulos, UV, materiales)
│   │       ├── load/         # obj.rs, gltf.rs, stl.rs → Mesh
│   │       ├── transform.rs  # eje vertical, escala al tamaño pedido
│   │       ├── sample.rs     # muestreo de superficie → color medio por celda
│   │       ├── fill.rs       # flood fill exterior (modo macizo)
│   │       ├── color.rs      # sRGB ↔ lineal ↔ OKLab
│   │       ├── blocks.rs     # tabla de colores + paletas
│       ├── matching.rs   # color → bloque más cercano (OKLab + caché)
│       ├── colorgen.rs   # `colors build`: .jar/resource packs → tabla
│   │       ├── grid.rs       # BlockGrid: rejilla final de bloques
│   │       ├── version.rs    # versión MC → DataVersion
│   │       └── export/       # schem.rs, litematic.rs
│   └── cantera-cli/        # binario `cantera`: clap + barra de progreso
├── data/
│   ├── blocks.json         # tabla de colores incluida (solo números RGB)
│   ├── denylist.txt        # bloques excluidos al generar la tabla
│   └── palettes/*.txt      # presets: all, survival, wool, concrete, terracotta
└── tests/fixtures/         # modelos pequeños para tests
```

Regla: **`cantera-core` no sabe nada de terminal** (ni `clap`, ni `indicatif`, ni
`println!`). Informa progreso y avisos mediante un trait/callback que la CLI implementa.

### Comandos

```sh
cantera convert casa.glb -o casa.litematic --height 120
cantera convert estatua.stl -o estatua.schem --size 200 --fill solid --palette concrete
cantera palettes                    # lista presets
cantera palette show survival       # bloques de un preset
cantera colors build --jar 1.21.4.jar --resource-pack mipack.zip -o mis-colores.json
cantera convert x.obj -o x.schem --colors mis-colores.json
```

Flags de `convert`:

| Flag | Qué hace | Por defecto |
|---|---|---|
| `-o <archivo>` | Formato según extensión: `.schem` / `.litematic` | obligatorio |
| `--size N` / `--height N` / `--scale F` | Lado mayor en bloques / altura en bloques / bloques por unidad (mutuamente excluyentes) | `--size 64` |
| `--up y\|z` | Eje "arriba" del modelo | `y` (STL: `z`) |
| `--fill hollow\|solid` | Solo cáscara o relleno | `hollow` |
| `--interior <bloque>` | Bloque del relleno interior | el más usado en la superficie |
| `--palette <preset\|archivo.txt>` | Bloques permitidos | `all` |
| `--block <id>` | Fuerza un solo bloque, ignora color | — |
| `--mc-version 1.21.4` | Versión destino | la más reciente de la tabla |
| `--colors <json>` | Tabla de colores alternativa | la incluida |
| `--force` | Sobrescribe la salida si ya existe | desactivado (error si existe) |

Paletas propias: `.txt` con un id de bloque por línea; líneas que empiezan por `#`
son comentarios.

## 2. Pipeline de conversión

```
archivo ──load──▶ Mesh ──transform──▶ Mesh (unidades = bloques)
        ──sample──▶ celdas de superficie con color medio
        ──fill──▶ (opcional) celdas interiores
        ──match──▶ BlockGrid (celda → bloque de la paleta)
        ──export──▶ .schem / .litematic
```

**1. Cargar (`load/`)** → `Mesh` común: posiciones, UV opcionales, color de vértice
opcional, índice de material por triángulo; material = color base + textura RGBA
decodificada opcional.
- glTF/GLB: aplica transformaciones de todos los nodos de la escena;
  `baseColorFactor` × `baseColorTexture` × `COLOR_0`.
- OBJ: `.mtl` con `Kd` + `map_Kd`; si la textura no existe → aviso y se usa `Kd`.
- STL: sin color → material gris (pensado para combinar con `--block`/`--palette`).

**2. Transformar** → rota Z-up→Y-up si aplica, escala según `--size`/`--height`/`--scale`,
traslada la esquina mínima a (0,0,0). Desde aquí 1 unidad = 1 bloque.

**3. Muestrear (`sample.rs`)** — por triángulo, en paralelo (`rayon`):
- `n = ceil(arista_más_larga / 0.5)`; puntos baricéntricos `(i/n, j/n)` con `i+j ≤ n`
  (ningún punto a más de ½ bloque del siguiente).
- Cada punto interpola UV → muestreo bilineal de la textura (wrap/repeat) ×
  color base × color de vértice.
- Alfa < 0.5 → el punto se descarta (follaje recortado no genera bloques).
- Se acumula **en espacio lineal** en la celda `floor(punto)`.
- Cada hilo acumula en su `HashMap<celda, (suma_rgb, n)>`; al final se fusionan.

**4. Rellenar (`fill.rs`, solo `--fill solid`)** — bitset denso del bounding box + 1 de
margen; BFS 6-vecinos desde una esquina exterior; todo lo no alcanzado y no
superficie = interior. Si no aparece ningún interior → aviso "la malla tiene agujeros"
y se exporta hueco.

**5. Emparejar** — color medio → OKLab → bloque de la paleta con menor distancia
euclídea (fuerza bruta). El color medio se redondea a sRGB de 8 bits y esa clave se cachea (exacta: la caché no altera el resultado). El interior
usa `--interior` o el bloque más frecuente de la superficie.
Precedencia: con `--block`, toda la superficie usa ese bloque y se omite el
emparejamiento; el interior usa `--interior` si se da, y si no el mismo `--block`.
En modo `hollow`, `--interior` se ignora con un aviso.

**6. `BlockGrid`** — `size: UVec3`, `palette: Vec<BlockId>` (índice 0 = aire),
`cells: Vec<u16>` densa con índice `x + z·W + y·W·L` (orden de ambos formatos).
Límite 2²⁸ celdas (~512 MB) → error claro sugiriendo bajar `--size`. Altura > 384
→ solo aviso.

## 3. Datos de bloques

### `cantera colors build`
1. Abre cada `.jar` (crate `zip`); los resource packs se superponen encima, igual
   que en el juego. La versión sale de `version.json` (`id`, `world_version`).
2. Por cada `assets/minecraft/blockstates/<nombre>.json`: solo variante única `""`
   o solo variantes `axis=` (se usa `axis=y`). Se sigue la cadena `parent` del modelo
   hasta un padre cubo conocido: `cube_all`, `cube_column`, `cube_bottom_top`, `cube`,
   `cube_mirrored_all`. Se resuelven las variables de textura (`#all`, `#side`, …).
   Así quedan fuera escaleras, puertas, plantas, hierba con overlay y bloques orientados.
3. Color = media lineal de las 6 caras con igual peso (texturas animadas: primer
   frame). **Si algún píxel no es opaco, el bloque se descarta** (vidrio, hojas, recortes).
4. Se aplica `data/denylist.txt`: gravedad (arena, grava, concrete powder), TNT,
   bloques infestados, técnicos (barrier, structure_block, jigsaw, command blocks…).
5. Con varios `.jar`, `added` = la versión más antigua en la que aparece el bloque.

### `data/blocks.json` (embebido con `include_str!`)

```json
{ "format": 1,
  "generated_from": ["1.20", "1.21.4"],
  "blocks": [ { "id": "minecraft:stone", "rgb": [125,125,125], "added": "1.20" } ] }
```

Solo ids y números. Los `.jar` y las texturas **no** se suben al repo (`.gitignore`).

### Paletas
Presets `.txt` embebidos: `all` (toda la tabla), `survival` (`all` menos lo no
obtenible: bedrock, reinforced deepslate, budding amethyst…), `wool`, `concrete`,
`terracotta` (16 + la normal). Al cargar: se filtran bloques con `added` posterior a
`--mc-version`; ids desconocidos → aviso y se ignoran; paleta vacía → error.

### Versiones (`version.rs`)
Tabla estática `nombre → DataVersion` desde 1.20 hasta la última conocida, con
valores comprobados durante la implementación contra el `world_version` de los
`.jar` reales. `--mc-version` desconocida → error que lista las disponibles. Nueva
versión de Minecraft = añadir una línea + regenerar `blocks.json`.

## 4. Exportación

Ambos formatos son NBT comprimido con gzip, escritos con `fastnbt` (serde) + `flate2`.
Comparten `BlockGrid` y el mismo orden de celdas, así que ningún exportador reordena.

### `.schem` — Sponge Schematic v2

```
Schematic (raíz)
├── Version: 2
├── DataVersion: <según --mc-version>
├── Width / Height / Length: short (máx. 65535 por eje)
├── Offset: [0,0,0]
├── PaletteMax: int
├── Palette: { "minecraft:air": 0, "minecraft:stone": 1, … }
├── BlockData: byte[]   ← índices en varint, orden x + z·W + y·W·L
└── BlockEntities: []
```

Se elige v2 (no v3) porque WorldEdit 7.3 lee ambas pero WorldEdit/FAWE antiguos, Amulet
y el importador de Litematica solo leen v2 con seguridad; v3 no aporta nada sin
entidades ni biomas.

### `.litematic`

```
(raíz)
├── MinecraftDataVersion, Version, SubVersion
├── Metadata: Name (nombre del archivo), Author "cantera", Description,
│             RegionCount 1, TotalBlocks, TotalVolume, EnclosingSize{x,y,z},
│             TimeCreated, TimeModified
└── Regions
    └── "<nombre>": Position{0,0,0}, Size{x,y,z},
                    BlockStatePalette: [ {Name:"minecraft:air"}, {Name:…}, … ],
                    BlockStates: long[]   ← bit-packing
                    Entities, TileEntities, PendingBlockTicks, PendingFluidTicks: []
```

- Bits por entrada = `max(2, ceil(log2(len(paleta))))`, valores empaquetados de forma
  contigua y **pudiendo cruzar el límite entre dos `long`** (como `LitematicaBitArray`).
  Índice 0 = aire.
- Los valores de `Version`/`SubVersion` por versión de Minecraft se toman del código
  fuente actual de Litematica durante la implementación y se registran en `version.rs`.

### Estados de bloque
Solo se exporta el id, sin propiedades (`minecraft:oak_log`): el juego usa el estado por
defecto (en troncos, `axis=y`). Las propiedades llegan en v2 con escaleras/losas.

### Resumen de materiales
`cantera-core` devuelve los conteos por bloque; la CLI imprime al terminar:

```
✔ casa.litematic  — 87×120×64, 41 203 bloques
  Materiales: white_concrete 12 840 (200 stacks + 40)
              oak_planks      8 211 (128 stacks + 19) …
```

## 5. Errores y pruebas

### Errores (`cantera-core`, `thiserror`)

| Variante | Cuándo |
|---|---|
| `UnsupportedFormat(ext)` | Extensión de entrada o salida no soportada |
| `Parse { format, msg }` | Archivo de modelo, `blocks.json` o paleta mal formados |
| `EmptyMesh` | El modelo no tiene triángulos |
| `TooLarge { cells, limit }` | La rejilla supera 2²⁸ celdas; el mensaje sugiere bajar `--size` |
| `UnknownVersion { given, known }` | `--mc-version` no está en la tabla |
| `EmptyPalette` | La paleta queda vacía tras filtrar |
| `UnknownBlock(id)` | `--block` o `--interior` no existe en la tabla |
| `ColorTable(..)` | Fallo al generar la tabla con `colors build` |
| `Io` | Errores de lectura/escritura |

### Avisos (no detienen la conversión)
`Warning`: `MissingTexture`, `NoUvs`, `MeshLeaks` (relleno se cuela → se exporta
hueco), `UnknownPaletteBlock`, `ExceedsWorldHeight`, `BlockFilteredByVersion`,
`InteriorIgnored` (`--interior` en modo `hollow`).

### Comunicación core → interfaz
El core nunca imprime. Recibe un `&dyn Report` con `progress(stage, done, total)` y
`warn(Warning)`. La CLI lo implementa con `indicatif` y mensajes en inglés; la futura
GUI lo implementará con su propia UI.

### CLI
`anyhow` para mensajes. Códigos de salida: 0 ok, 1 error, 2 uso incorrecto (clap).
No sobrescribe la salida si existe, salvo `--force`.

### Pruebas (TDD)

| Módulo | Qué se prueba |
|---|---|
| `color` | sRGB↔lineal y OKLab contra valores de referencia |
| `sample` | Un cubo unitario escalado a 10 produce **toda** la cáscara de 10³ sin huecos; alfa < 0.5 se descarta; un triángulo enorme no deja agujeros |
| `fill` | Cubo cerrado → 8³ celdas interiores; cubo con agujero → `MeshLeaks` |
| matching | Un color exacto de la paleta da su bloque; la caché no cambia el resultado |
| `schem` | Varint de 0, 127, 128, 300; round-trip escribir → leer con `fastnbt` → comparar |
| `litematic` | Bit-packing con vectores conocidos, incluido un caso de 5 bits que cruza el límite entre dos `long`; round-trip |
| `blocks` | Parseo de `blocks.json`, filtro por versión, paletas `.txt` con comentarios |
| `colors build` | Un "jar" falso **generado dentro del test** con 3 bloques sintéticos (ningún dato de Mojang en el repo) |
| Integración | Fixtures pequeños (`cube.obj` + `.mtl` + textura 2×2, `cube.glb`, `tri.stl`) → convertir → comprobar dimensiones, paleta y conteos |
| CLI | `assert_cmd`: flags incompatibles, versión desconocida, `--force` |

### Aceptación manual (criterio de éxito de la v1)
1. `.schem` cargado con WorldEdit (`//schem load` + `//paste`) en 1.20.1 y en la
   última versión de la tabla.
2. `.litematic` cargado en Litematica en las mismas dos versiones.
3. Lo anterior con 2–3 modelos reales de Sketchfab (no se suben al repo), comprobando
   que los colores son reconocibles.

### CI
GitHub Actions: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` en
Windows, macOS y Linux.

## Aceptación v1

Estado a 2026-12-10: **verificación automática hecha; aceptación manual pendiente del usuario** (necesita Minecraft con WorldEdit y Litematica, que no se pueden ejecutar sin supervisión).

### Verificación automática (hecha)

- `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace` en verde (core 107 + 11 de integración, CLI 2 + 15).
- Tabla `data/blocks.json`: 292 bloques generados con `cantera colors build` desde los `.jar` de 1.20, 1.21.11 y 26.2; tiene `white_wool`, 16 lana/concreto/terracota coloreados, y no tiene vidrio, arena, TNT, hojas ni escaleras. Un test (`bundled_table_is_sane`) lo vigila.
- `world_version`: 1.20 = 3463 (coincide con el plan), 1.21.11 = 4671, 26.2 = 4903. Las demás entradas de `VERSIONS` (1.20.1 – 1.21.8) siguen siendo las del plan y **no están comprobadas contra un `.jar`**.
- Código fuente de Litematica (`sakura-ryoko/litematica`, ramas `LTS/1.20.1`, `LTS/1.20.4`, `LTS/1.20.6`, `LTS/1.21`, `LTS/1.21.4`, `LTS/1.21.11`, `LTS/26.2`, `26.4`): `SCHEMATIC_VERSION` = 6 hasta 1.20.4 y 7 desde 1.20.6; `SCHEMATIC_VERSION_SUB` = 1 en todas; el cargador acepta `Version <= SCHEMATIC_VERSION`. Coincide con `litematic_version`.
- Lector NBT **independiente** (Python, no `fastnbt`) sobre la casita de prueba (`local/demo/house.*`, no versionada): estructura de tags, paleta, varints (cuenta == volumen), desempaquetado de `BlockStates` con bits cruzando `long`, `TotalBlocks`/`TotalVolume` — todo coincide, tanto en `.schem` (DataVersion 3465 y 4903) como en `.litematic` (4671, Version 7.1).

### Aceptación manual (pendiente)

| # | Caso | Resultado |
|---|---|---|
| 1 | `.schem` con WorldEdit (`//schem load` + `//paste`) en 1.20.1 | pendiente |
| 2 | `.schem` con WorldEdit en la última versión de la tabla (26.2) | pendiente |
| 3 | `.litematic` con Litematica en 1.20.1 | pendiente |
| 4 | `.litematic` con Litematica en la última versión de la tabla (26.2) | pendiente |
| 5 | 2–3 modelos reales (Sketchfab), colores reconocibles | pendiente |

Archivos listos para probar: `local/demo/house.schem` (1.20.1, macizo), `local/demo/house.litematic` (1.21.11) y `local/demo/house_wool.schem` (solo lana, 26.2); se regeneran con `cantera convert local/demo/house.obj …`.

## Fuera de alcance de la v1

Dithering, escaleras/losas, propiedades de bloque, GUI (egui/WASM), Bedrock
`.mcstructure`, binarios publicados en GitHub Releases (cargo-dist o similar).

## Requisitos de entorno

Rust estable vía rustup (no estaba instalado en la máquina de desarrollo al iniciar
el diseño). Para regenerar `data/blocks.json` hacen falta los `.jar` cliente de las
versiones soportadas (no se versionan).
