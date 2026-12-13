# Etapa 2 (Mejoras para el bucle del Agente): plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** cerrar los cuatro bloques de la Etapa 2 (`check` con bloques de gravedad y accesibilidad, planos 2D en texto `slice_text`, auto-conexión paralela `connect` y geometría no cúbica completa + `highlight_issues` en `cantera-render`) para que un agente autónomo pueda **Construir → Ver → Validar → Corregir** con precisión espacial, pocos tokens y sin bucles manuales en Python.

**Architecture:** toda la lógica pesada vive en Rust sobre secciones dispersas `16³` (`Arc<Section>` copy-on-write) paralelizada con `rayon` y ejecutada desde PyO3 liberando el GIL (`py.detach`).
- `cantera-world` concentra las reglas físicas/arquitectónicas (`check.rs`), la inspección textual determinista (`inspect.rs`) y un nuevo pase de vecindad horizontal sobre instantánea inmutable (`connect.rs`).
- `cantera-core::shape` amplía las cajas `Box16` con brazos conectados (`north/east/south/west`, `up`) y esquinas de escaleras (`inner_*`, `outer_*`), compartidas entre `cantera-render` (GPU `wgpu` y rasterizador CPU) y `cantera-gui`.
- `cantera-render::overlay` dibuja marcadores 2D proyectados de alto contraste sobre la imagen terminada para resaltar errores de `check()` sin invalidar el caché de mallas `Scene` ni depender de `wgpu`.
- `cantera-py` expone las nuevas APIs en `World`, actualiza `__init__.pyi`, `AGENTS.md`, `cantera.mcp` y la skill `cantera-build`.

**Tech Stack:** Rust workspace (`cantera-core`, `cantera-world`, `cantera-render`, `cantera-py`, `cantera-gui`), `rayon`, `glam 0.29`, `rustc-hash`, `wgpu`, `PyO3` + `maturin`, `pytest` + `numpy`.

**Spec base:** `docs/proximos-pasos/etapa-2-mejoras-agentes.md` y registro de decisiones `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (decisiones nuevas a partir de `W34`).

---

## Auditoría del estado actual en el árbol de trabajo

Antes de empezar cada tarea, tener en cuenta lo que **ya existe parcialmente** en el repositorio frente a lo que falta para cumplir los criterios de cierre:

1. **Paso 1 (`check.rs`):**
   - *Ya adelantado en árbol:* `crates/cantera-world/src/check.rs` define `IssueKind::FallingBlock` (`"falling_block"`), `Rule::Falling` (`sand`, `red_sand`, `gravel`, `suspicious_*`, `*_concrete_powder`, `anvil`, `chipped_anvil`, `damaged_anvil`, `dragon_egg`) y un esqueleto de `Rule::Scaffolding`.
   - *Brechas a cerrar:*
     - `Rule::Scaffolding` actual solo mira si hay otro `scaffolding` adyacente (`dx/dz = ±1`), lo que permite que dos andamios flotantes se sostengan mutuamente en el aire y no respeta el alcance máximo de **6 bloques laterales** desde un apoyo vertical sólido.
     - Faltan tests unitarios de `FallingBlock` y `Scaffolding` en `check.rs`, tests incrementales en `tests/check_incremental.rs` y tests Python en `crates/cantera-py/tests/test_check.py`.
     - Falta el modo opcional `gameplay=True` (puertas obstruidas y escaleras sin altura libre de paso).
     - Falta documentar `"falling_block"` (y `"blocked_access"`) en `crates/cantera-py/src/check.rs`, `__init__.pyi`, `AGENTS.md` y `mcp.py`.
2. **Paso 2 (`slice_text`):** no iniciado (`inspect.rs` solo tiene `fingerprint` y `describe`).
3. **Paso 3 (`connect`):** no iniciado (`connect.rs` no existe).
4. **Paso 4 (`shape.rs` + `cantera-render`):**
   - *Ya adelantado en árbol:* `crates/cantera-core/src/shape.rs` existe y `crates/cantera-render/src/mesh.rs` ya emite `Shape::Boxes` y `Shape::Cross` a `lod == 0` tanto para GPU como para CPU (`raster.rs` consume los mismos `Quad`s).
   - *Brechas a cerrar:*
     - `stairs()` en `cantera-core/src/shape.rs` ignora `shape=` (`inner_left`, `inner_right`, `outer_left`, `outer_right`) y dibuja todas las escaleras como `straight`.
     - `*_fence`, `*_wall`, `*glass_pane` e `iron_bars` en `cantera-core/src/shape.rs` dibujan **solo el poste central**, ignorando los brazos `north/east/south/west` y `up=false` en muros; `*_fence_gate` ignora `facing` y `open`.
     - `highlight_issues` no existe aún en `cantera-render` (`Options`, `overlay.rs`, `slice.rs`) ni en `cantera-py` (`render.rs`, `world.rs`, `__init__.pyi`, `mcp.py`, `AGENTS.md`).

---

## Global Constraints

- **Idioma:** código, nombres públicos, docstrings, stubs `.pyi`, `AGENTS.md`, `mcp.py` y mensajes de error en **inglés**; documentos de diseño/planes en **español**.
- **Principio rector:** *"Python da órdenes, Rust hace el trabajo"*. Toda operación de volumen/vecindad libera el GIL con `py.detach(|| ...)` y usa `rayon` sobre secciones.
- **Memoria dispersa y CoW:** nunca materializar matrices densas del tamaño de `bounds()` (salvo en cortes acotados a `≤ 128×128`). En `w.connect()`, no clonar ni marcar `dirty` secciones donde ningún bloque cambie de estado.
- **Determinismo e independencia de `BlockId`:** `BlockId` depende del orden de internado en cada proceso (W6). La asignación de símbolos en `slice_text` y el orden de salida de `check` deben depender **únicamente** de nombres canónicos y coordenadas, nunca del entero interno de `BlockId`.
- **Cobertura estricta de stubs:** `crates/cantera-py/tests/test_runtime.py` verifica mediante AST que todo método, atributo y argumento público tenga su firma y docstring en `crates/cantera-py/python/cantera/__init__.pyi` y en PyO3 (`help(...)`). Cualquier cambio en `cantera-py` requiere recompilar con `maturin develop --release -m crates/cantera-py/Cargo.toml` antes de correr `pytest`.
- **Registro de decisiones:** registrar las decisiones arquitectónicas nuevas (`W34`–`W37`) en `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md`.
- **Commits:** un commit atómico por tarea en `main`, mensajes convencionales en inglés (`feat(world): ...`, `feat(render): ...`, `feat(py): ...`), sin hacer `git push`.

## Review Focus

1. **Andamios (`scaffolding`) sin falsos negativos por ciclos:** dos o más `scaffolding` adyacentes flotando en el aire sin columna apoyada a ≤ 6 bloques horizontales deben reportarse todos como `falling_block`, y el chequeo debe seguir siendo local (radio ≤ 6 cabe siempre dentro de la sección actual y sus vecinas de `16³`, manteniendo exacto `check_sections`).
2. **Fronteras de sección y coordenadas negativas en `connect()` y `slice_text()`:** construcciones que cruzan `x = -1..0`, `z = 15..16` o `y < 0` deben conectar vallas/muros/escaleras sin artefactos de borde ni condiciones de carrera entre hilos de `rayon`.
3. **Invarianza bajo rotación y espejo (`Orient` vs `connect`):** construir un tejado o recinto, llamar `w.connect()` y luego `paste(..., rotate=90/180/270, mirror="x"/"z")` debe dar **exactamente el mismo `fingerprint()`** que pegar primero rotado/espejado y llamar `w.connect()` después.
4. **Paridad GPU / CPU en `cantera-render`:** tanto las sub-cajas nuevas (esquinas de escaleras y brazos de vallas/muros/paneles) como `highlight_issues=True` deben verse equivalentes con `backend="gpu"`, `backend="cpu"` y `view="slice"`.
5. **Presupuesto de rendimiento:** `w.connect()` sobre `ciudad.py` en pocos milisegundos sin duplicar secciones que solo contienen bloques no conectables; `w.render(..., highlight_issues=True)` mantiene `< 3 s` en `ciudad.py`.

---

## Orden y grafo de dependencias

```text
Task 1 (check: falling_block + scaffolding<=6 + gameplay) ──┐
                                                            ├──► Task 4 (connect.rs + bindings Python)
Task 2 (inspect: slice_text en Rust) ──► Task 3 (slice_text │
                                         en Py + MCP)       │
                                                            ▼
                                         Task 5 (cantera-core::shape: esquinas stairs + brazos fences/walls/panes)
                                                            │
                                                            ▼
                                         Task 6 (cantera-render + Py: highlight_issues + docs/AGENTS.md cierre)
```

---

## Mapa de archivos

| Archivo | Acción | Responsabilidad en Etapa 2 |
|---|---|---|
| `crates/cantera-world/src/check.rs` | Modificar | Regla `Scaffolding` con radio ≤ 6 a soporte real, opción `gameplay: bool` (`IssueKind::BlockedAccess` para puertas obstruidas y escaleras sin altura libre) y tests unitarios |
| `crates/cantera-world/tests/check_incremental.rs` | Modificar | Verificar que `check_sections` incremental actualiza `FallingBlock` y `BlockedAccess` al poner/quitar bloques en secciones vecinas |
| `crates/cantera-world/src/inspect.rs` | Modificar | `SliceAxis`, `MAX_SLICE_SIDE` (`128`), `World::slice_text` con símbolos deterministas, marcadores `facing` y leyenda al pie |
| `crates/cantera-world/src/connect.rs` | Crear | `World::connect(region: Option<IBox>) -> u64`: pasada paralela CoW para `*_fence`, `*_wall`, `*glass_pane`, `iron_bars` y `*_stairs` |
| `crates/cantera-world/src/lib.rs` | Modificar | Exportar `SliceAxis`, `MAX_SLICE_SIDE`, módulo `connect` y nuevas variantes de `IssueKind` |
| `crates/cantera-world/tests/connect.rs` | Crear | Tests de recintos, cruces `T`/`+`, `nether_brick_fence`, muros `up`/`tall`, tejados a 4 aguas e invarianza con `Orient` |
| `crates/cantera-world/benches/world.rs` | Modificar | Benchmark de `World::connect` sobre mundo grande verificando CoW y latencia en ms |
| `crates/cantera-core/src/shape.rs` | Modificar | Geometría `Box16` para `stairs` (`inner_*`, `outer_*`), brazos `north/east/south/west` en `fence`/`wall`/`pane`/`iron_bars` y orientación de `fence_gate` |
| `crates/cantera-render/src/overlay.rs` | Modificar | `IssueMarker`, `MarkerKind` y `overlay::markers(...)` (cajas 3D proyectadas de alto contraste con borde oscuro) |
| `crates/cantera-render/src/lib.rs` | Modificar | Campo `markers: Vec<IssueMarker>` en `Options` e invocación de `overlay::markers` tras GPU/CPU |
| `crates/cantera-render/src/slice.rs` | Modificar | Dibujar también `IssueMarker`s cuando `view="slice"` tenga `highlight_issues` activo |
| `crates/cantera-render/tests/cpu.rs`, `tests/gpu.rs` | Modificar | Tests visuales comparando escalera bien orientada vs invertida, vallas conectadas y `markers` en CPU y GPU |
| `crates/cantera-gui/src/state.rs` (o donde arme `CheckOptions`) | Modificar | Pasar `gameplay: false` al inicializar `CheckOptions` tras ampliar el struct |
| `crates/cantera-py/src/check.rs` | Modificar | Actualizar docstrings de `Issue.kind` (`"falling_block"`, `"blocked_access"`) |
| `crates/cantera-py/src/world.rs` | Modificar | `check(..., gameplay=False)`, `slice_text(y=None, *, x=None, z=None, region=None)`, `connect(region=None)`, `render(..., highlight_issues=False)` |
| `crates/cantera-py/src/render.rs` | Modificar | Aceptar `highlight_issues` (`bool`, `CheckReport` o secuencia de `Issue`), ejecutar/extraer posiciones y poblar `Options.markers` |
| `crates/cantera-py/python/cantera/__init__.pyi` | Modificar | Firmas tipadas y docstrings completos de `check`, `slice_text`, `connect`, `render` e `Issue.kind` |
| `crates/cantera-py/python/cantera/mcp.py` | Modificar | Nueva tool MCP `slice_text`, parámetro `gameplay` en `check` y `highlight_issues` en `render` |
| `crates/cantera-py/python/cantera/AGENTS.md` | Modificar | Actualizar bucle del agente con `slice_text`, `connect()`, `falling_block`, formas reales en `render` y `highlight_issues=True` |
| `skills/cantera-build/SKILL.md` | Modificar | Sincronizar guía rápida de la skill con `connect()`, `slice_text()` y `highlight_issues=True` |
| `crates/cantera-py/tests/test_check.py`, `test_render.py`, `test_connect.py` (nuevo) | Modificar / Crear | Cobertura end-to-end en Python de los 4 pasos |
| `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` | Modificar | Registrar decisiones `W34`–`W37` |

---

## Paso 1 — Bloques con gravedad y validaciones de accesibilidad en `w.check()`

### Task 1: Completar `FallingBlock` (`scaffolding` ≤ 6), añadir `gameplay` y exponer en Python

**Files:**
- Modify: `crates/cantera-world/src/check.rs`
- Modify: `crates/cantera-world/tests/check_incremental.rs`
- Modify: `crates/cantera-cli/src/run.rs` y `crates/cantera-gui/src/` (sitios que construyen `CheckOptions`)
- Modify: `crates/cantera-py/src/check.rs`, `crates/cantera-py/src/world.rs`
- Modify: `crates/cantera-py/python/cantera/__init__.pyi`
- Modify: `crates/cantera-py/tests/test_check.py`

**Interfaces & Rules:**
- `IssueKind`:
  - Confirmar `IssueKind::FallingBlock` (`name() -> "falling_block"`).
  - Añadir `IssueKind::BlockedAccess` (`name() -> "blocked_access"`), activado solo cuando `opts.gameplay == true`.
- `CheckOptions`:
  - Añadir `pub gameplay: bool` (por defecto `false`; implementar `Default` o actualizar constructores literales en CLI/GUI/tests).
- Regla `Falling` en `check.rs`:
  - Cubre `sand`, `red_sand`, `gravel`, `suspicious_sand`, `suspicious_gravel`, `*_concrete_powder`, `anvil`, `chipped_anvil`, `damaged_anvil`, `dragon_egg`.
  - Falla si `!self.holds(p - IVec3::Y)` (es decir, debajo hay aire, `water`, `lava`, plantas, antorchas, alfombras, etc.).
  - Una pila vertical de arena cuyos bloques descansan sobre piedra a `y = 0` es válida (`holds` acepta bloques `Rule::Falling` debajo); si toda la pila tiene aire en su base `y = 1`, solo el bloque inferior `y = 1` reporta `FallingBlock` (causa raíz exacta para que el agente la corrija).
- Regla `Scaffolding` en `check.rs`:
  - Un bloque `minecraft:scaffolding` en `p` es estable si:
    1. `self.holds(p - IVec3::Y)` (tiene bloque sólido o `scaffolding` debajo; nota: si el `scaffolding` inferior tampoco tiene soporte en su base, ese inferior reportará la causa raíz), **o**
    2. Existe un camino horizontal ortogonal (`±X`, `±Z` en la misma cota `y`) de bloques `minecraft:scaffolding` de longitud **≤ 6 pasos** hasta algún `scaffolding` en `q` que tenga `self.holds(q - IVec3::Y)`.
  - Si un tramo horizontal de andamios en voladizo supera 6 bloques desde la columna vertical (`distancia >= 7`) o si un grupo de andamios flota en el aire sin ninguna columna vertical debajo, se reporta `IssueKind::FallingBlock` con mensaje claro (`"will fall: more than 6 blocks horizontally from supported scaffolding"` / `"will fall: no supported scaffolding column within 6 blocks"`).
  - *Compatibilidad incremental (`check_sections`):* un cambio en `(x, y - 1, z)` o a ≤ 6 bloques horizontales cae siempre en la misma sección de `16³` o en una de sus vecinas inmediatas (`dx, dy, dz ∈ {-1, 0, 1}`). En `check_incremental.rs` (y en el caché de `cantera-gui` si solo invalida 6 vecinas ortogonales, verificar si una esquina diagonal horizontal a distancia ≤ 6 `(dx=1, dz=1)` necesita invalidar las vecinas en anillo `3×3×3` o `[-1..=1]³`, 26 vecinas baratas): actualizar el conjunto de invalidación incremental si hace falta para que `incremental_matches_full` sea 100 % exacto.
- Reglas opcionales `gameplay` (`opts.gameplay == true`):
  - **Puerta obstruida:** para `*_door[half=lower]` con `facing` (`north`/`south`/`east`/`west`), sean `front = p + dir(facing)` y `back = p - dir(facing)`. Si **alguno** de los dos lados del vano tiene un bloque sólido no transitable en `side` o `side + Y` (excluyendo puertas, carteles, botones, placas de presión, antorchas, alfombras, plantas y aire), reportar `IssueKind::BlockedAccess` indicando qué coordenada obstruye el paso de la puerta.
  - **Escalera sin cabezada libre (`headroom`):** para `*_stairs[half=bottom]`, si `p + Y` o `p + 2*Y` contiene un bloque que obstruye el paso (un bloque sólido/no transitable, salvo en `p + 2*Y` otra losa superior `*_slab[type=top]`? No: en Minecraft el jugador mide 1.8 bloques, así que en una escalera necesita libres `p + Y` y `p + 2*Y` encima del peldaño para subir sin golpearse), reportar `IssueKind::BlockedAccess` (`"has less than 2 blocks of headroom above it"`).
- Python:
  - `World.check(self, region=None, *, floating=True, ground=None, gameplay=False, limit=50) -> CheckReport`.

- [ ] **Step 1: Write the failing Rust tests** en `crates/cantera-world/src/check.rs` y `crates/cantera-world/tests/check_incremental.rs`:
  - `gravity_blocks_over_air_or_water_report_falling_block`: probar `sand`, `red_sand`, `gravel`, `white_concrete_powder`, `anvil`, `chipped_anvil`, `damaged_anvil`, `dragon_egg` sobre aire y sobre `water` (contenida en cuenco) → todos reportan `FallingBlock` con su coordenada exacta; los mismos bloques sobre `stone` (y una columna de 3 de `sand` sobre `stone`) dan 0 issues; una columna de 3 de `sand` sobre aire reporta la base de la columna.
  - `scaffolding_respects_six_block_cantilever_and_rejects_floating_loops`:
    - Columna de `scaffolding` desde suelo `y=1..5` + brazo horizontal en `y=5` para `dx = 1..=6` → limpio; añadir `dx = 7` → `FallingBlock` en `dx = 7`.
    - Dos bloques `scaffolding` adyacentes flotando en `y = 8` sin columna debajo → ambos reportan `FallingBlock` (sin sostenerse en ciclo).
  - `gameplay_flags_obstructed_doors_and_low_headroom_stairs`:
    - Puerta con `stone` justo delante (`z + 1`) → limpia con `gameplay: false`, `BlockedAccess` con `gameplay: true`.
    - Tramo de `oak_stairs[facing=north,half=bottom]` con techo de `stone` en `y + 2` → limpio con `gameplay: false`, `BlockedAccess` con `gameplay: true`; con techo en `y + 3` → limpio en ambos.
  - En `tests/check_incremental.rs`: ampliar la paleta aleatoria del fuzzer `sections_union_equals_full_check` e `incremental_matches_full` con `sand`, `gravel`, `anvil` y `scaffolding`, más un test explícito que quita y vuelve a poner el bloque `stone` bajo `sand` en frontera de sección (`y = 16`, soporte en `y = 15`).

- [ ] **Step 2: Run** `cargo test -p cantera-world` → verificar que fallan los tests nuevos (`scaffolding` a distancia > 6 / ciclos y `gameplay`).

- [ ] **Step 3: Implement** las mejoras en `crates/cantera-world/src/check.rs` (BFS horizontal acotado a 6 pasos para `Rule::Scaffolding`, pase `gameplay` en `Ctx::check`, actualización de `CheckOptions` en el workspace y vecindad de invalidación en GUI si aplica).

- [ ] **Step 4: Run** `cargo test --workspace` → PASS en todos los crates de Rust.

- [ ] **Step 5: Expose in `cantera-py` + stubs + Python tests**:
  - Añadir `gameplay=false` a `World::check` en `crates/cantera-py/src/world.rs`, actualizar docstrings en `crates/cantera-py/src/check.rs` y `crates/cantera-py/python/cantera/__init__.pyi`, y añadir `gameplay` al schema de `check` en `crates/cantera-py/python/cantera/mcp.py`.
  - Añadir tests en `crates/cantera-py/tests/test_check.py` para `falling_block` (arena, grava, hormigón en polvo, yunque, andamios > 6) y `gameplay=True`.
  - Recompilar extensión y correr suite Python:
    - `maturin develop --release -m crates/cantera-py/Cargo.toml`
    - `pytest crates/cantera-py/tests` → PASS (incluyendo `test_stub_covers_every_public_name_with_a_docstring`).

- [ ] **Step 6: Verify examples remain clean** corriendo `pytest crates/cantera-py/tests/test_examples.py` (confirmar que `casa`, `torre`, `castillo`, `pueblo`, `ciudad` siguen pasando `check()` sin falsos positivos).

- [ ] **Step 7: Commit** `feat(check): complete falling_block with scaffolding range and optional gameplay checks`.

---

## Paso 2 — Planos de corte 2D en texto (`w.slice_text(...)`)

### Task 2: Motor `World::slice_text` en `cantera-world`

**Files:**
- Modify: `crates/cantera-world/src/inspect.rs`
- Modify: `crates/cantera-world/src/lib.rs`
- Modify: `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (decisión `W34`: formato y determinismo de `slice_text`)

**Interfaces & Format Design (`W34`):**
- `pub const MAX_SLICE_SIDE: i32 = 128;`
- `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum SliceAxis { Y(i32), X(i32), Z(i32) }`
- `World::slice_text(&self, axis: SliceAxis, region: Option<IBox>) -> Result<String, String>`:
  - **Resolución del área:**
    - Toma `area = region.or_else(|| self.bounds())`. Si es `None` (mundo vacío y sin `region`), devuelve `Ok("empty: no blocks in this region".into())`.
    - Proyecta el rectángulo 2D según `axis`:
      - `SliceAxis::Y(y)` (planta): horizontal `x` de `area.min.x..=area.max.x` (oeste→este), vertical `z` de `area.min.z..=area.max.z` (norte arriba → sur abajo, idéntico a `View::Top` y `slice_image`).
      - `SliceAxis::Z(z)` (alzado norte-sur): horizontal `x` de `area.min.x..=area.max.x`, vertical `y` de `area.max.y` **bajando** hasta `area.min.y` (cielo arriba → suelo abajo).
      - `SliceAxis::X(x)` (alzado este-oeste): horizontal `z` de `area.min.z..=area.max.z`, vertical `y` de `area.max.y` **bajando** hasta `area.min.y`.
  - **Límite de tamaño:**
    - Si `width > MAX_SLICE_SIDE` o `height > MAX_SLICE_SIDE`, devuelve `Err` descriptivo:
      `"slice is {width}x{height} blocks (the text limit is 128x128); pass region=((x1, y1, z1), (x2, y2, z2)) to inspect a part"`.
  - **Asignación 100 % determinista de símbolos (independiente de `BlockId`):**
    - `.` representa siempre aire (`air`, `cave_air`, `void_air`) y no aparece en la leyenda salvo que todo el corte sea aire (en cuyo caso imprime `"Slice y={y} (...): all air"`).
    - Recolectar todos los nombres completos canónicos (`BlockId::name()`) presentes en el corte, ordenarlos lexicográficamente por nombre canónico y asignarles un carácter ASCII de 1 columna (evitando caracteres Unicode de ancho ambiguo que desalinean cuadrículas en terminales/tokenizadores):
      1. **Símbolo preferido semántico** (si aún no fue tomado por otro bloque distinto en el mismo corte):
         - Bloques con `facing` (`*_stairs`, `*_door`, `*_trapdoor` abierta, `ladder`, `*_wall_torch`, `*_wall_sign`, `*_bed`): `^` (`north`), `v` (`south`), `<` (`west`), `>` (`east`). (En alzados `X`/`Z`, si dos estados de escalera colisionan en `^`, el segundo cae limpiamente al pool de respaldo).
         - Familias estructurales comunes sin `facing`: `+` (`*_log`, `*_pillar`, `*_fence`, `*_wall`), `#` (`*stone*`, `*brick*`, `*cobble*`, `*deepslate*`), `=` (`*_planks`), `_` (`*_slab`), `:` (`*glass*`, `iron_bars`), `~` (`water`, `lava`), `*` (`torch`, `lantern`, `*lamp*`, `glowstone`, `shroomlight`).
      2. **Pool determinista de respaldo** (en orden fijo): `A..=Z`, `a..=u` / `w..=z` (excluyendo `v` si ya se usó o simplemente saltando cualquier carácter ya asignado), `0..=9`, `@`, `%`, `&`, `$`, `?`, `!`, `/`, `|`.
      3. Si en un corte exótico hubiera más estados únicos que símbolos ASCII imprimibles (> 85 tipos distintos en un mismo plano de 128×128), agrupar los menos frecuentes bajo `?` indicando `(+N more states)` en la leyenda.
  - **Maquetación compacta en tokens con coordenadas exactas:**
    - Línea 1 (cabecera): `Slice y=2 | x 0..8 (9), z 0..6 (7) | north (-z) up, east (+x) right` (ajustada al eje).
    - Regla superior de columnas: marcas cada 5 o 10 bloques (y extremos `min`/`max`) alineadas exactamente sobre la columna correspondiente.
    - Filas: etiqueta de coordenada alineada a la derecha (`z=  0 | +===:===+`) para que el LLM lea `(x, z)` sin contar decenas de líneas a ojo.
    - Pie `Legend:` ordenado por símbolo/frecuencia: `^ = oak_stairs[facing=north,half=bottom] (9)` (omitiendo el prefijo `minecraft:` cuando es vanilla, conservando namespaces de mods y las propiedades relevantes).

- [ ] **Step 1: Write the failing tests** en `crates/cantera-world/src/inspect.rs`:
  - `slice_text_plan_shows_walls_doors_stairs_and_legend`: habitación con esquinas `oak_log`, muros `oak_planks`, ventana `glass_pane`, puerta `oak_door[facing=south,half=lower]` y peldaño `stone_brick_stairs[facing=north]` → verificar cabecera, filas exactas, símbolos direccionales `v` / `^`, `.` en el interior vacío y entradas de `Legend:`.
  - `slice_text_elevation_puts_top_at_first_row`: corte `SliceAxis::Z(3)` y `SliceAxis::X(4)` con suelo en `y=0` y tejado en `y=5` → la primera fila de la cuadrícula es `y=5` y la última `y=0`.
  - `slice_text_is_independent_of_intern_order`: construir el mismo edificio en dos mundos internando los bloques en orden inverso → `a.slice_text(...) == b.slice_text(...)` byte a byte.
  - `slice_text_negative_coordinates_and_all_air`: corte en coordenadas `(-10..-2, -5..3)` muestra etiquetas negativas bien alineadas; corte en una cota `y=50` vacía dice `all air`.
  - `slice_text_rejects_oversized_region`: mundo con bloques en `(0,0,0)` y `(200,0,200)` sin `region` → `Err` mencionando `128x128` y `region=`; pasando `region` de `30×30` → `Ok`.

- [ ] **Step 2: Run** `cargo test -p cantera-world slice_text` → FAIL.

- [ ] **Step 3: Implement** `SliceAxis`, `MAX_SLICE_SIDE` y `World::slice_text` en `crates/cantera-world/src/inspect.rs`, re-exportando en `lib.rs`, y apuntar `W34` en el documento de decisiones.

- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS.

- [ ] **Step 5: Commit** `feat(world): 2D ASCII slice_text plans and elevations with legend`.

### Task 3: Exponer `w.slice_text(...)` en Python, stubs y MCP

**Files:**
- Modify: `crates/cantera-py/src/world.rs`
- Modify: `crates/cantera-py/python/cantera/__init__.pyi`
- Modify: `crates/cantera-py/python/cantera/mcp.py`
- Modify: `crates/cantera-py/tests/test_check.py` y `crates/cantera-py/tests/test_mcp.py`

**Interfaces:**
- Python:
  ```python
  def slice_text(
      self,
      y: Optional[int] = None,
      *,
      x: Optional[int] = None,
      z: Optional[int] = None,
      region: Optional[RegionLike] = None,
  ) -> str: ...
  ```
- Validación de argumentos en `World::slice_text` (`crates/cantera-py/src/world.rs`):
  - Exactamente uno de `y`, `x` o `z` debe ser `!= None`; si se pasan cero o más de uno → `PyValueError("World.slice_text: give exactly one plane coordinate: y=, x= or z=")`.
  - Permite tanto `w.slice_text(2)` (posicional para el caso más común: planta a altura `y=2`) como `w.slice_text(y=2)`, `w.slice_text(x=4)` o `w.slice_text(z=6, region=...)`.
  - Libera el GIL con `py.detach(|| self.inner.slice_text(axis, region))` y convierte `Err(msg)` en `PyValueError(format!("World.slice_text: {msg}"))`.
- MCP (`crates/cantera-py/python/cantera/mcp.py`):
  - Añadir tool `slice_text` en `TOOLS` y `call()` con propiedades opcionales `y`, `x`, `z`, `region`, devolviendo el plano ASCII como texto.

- [ ] **Step 1: Write the failing Python tests** en `test_check.py` y `test_mcp.py`:
  - `test_slice_text_of_casa_example_is_compact_and_deterministic`: importar `examples/casa.py`, ejecutar `w = casa.build()`, pedir `plan = w.slice_text(y=1)` y `elev = w.slice_text(z=3)`:
    - `len(plan.splitlines()) < 30`, contiene la puerta `oak_door`, muros `oak_planks`, postes `oak_log` y `Legend:`.
    - Dos ejecuciones producen exactamente el mismo string.
  - `test_slice_text_argument_errors`: `w.slice_text()` sin ejes, `w.slice_text(y=1, x=2)` con dos ejes, y región `200×200` → `ValueError` nombrando `World.slice_text`.
  - En `test_mcp.py`: llamada JSON-RPC `tools/call` a `slice_text` con `{"y": 1}` devuelve el plano ASCII sin error.

- [ ] **Step 2: Implement** el binding en `crates/cantera-py/src/world.rs`, docstring/firma en `__init__.pyi` y herramienta en `mcp.py`.

- [ ] **Step 3: Build & Run** `maturin develop --release -m crates/cantera-py/Cargo.toml` y `pytest crates/cantera-py/tests` → PASS.

- [ ] **Step 4: Commit** `feat(py): expose World.slice_text in Python, stubs and MCP`.

---

## Paso 3 — Auto-conexión paralela de estados en Rust (`w.connect()`)

### Task 4: Módulo `connect.rs` en `cantera-world` y `w.connect(region=None)` en Python

**Files:**
- Create: `crates/cantera-world/src/connect.rs`
- Modify: `crates/cantera-world/src/lib.rs`
- Create: `crates/cantera-world/tests/connect.rs`
- Modify: `crates/cantera-world/benches/world.rs`
- Modify: `crates/cantera-py/src/world.rs`, `crates/cantera-py/python/cantera/__init__.pyi`
- Create: `crates/cantera-py/tests/test_connect.py`
- Modify: `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (decisión `W35`: instantánea CoW y reglas de `World::connect`)

**Interfaces & Algorithms (`W35`):**
- Firma Rust: `pub fn connect(&mut self, region: Option<IBox>) -> u64` (devuelve el número de celdas cuyo `BlockId` cambió).
- **Ejecución paralela sin carreras y preservando CoW (`Arc<Section>`):**
  1. Si `self.sections.is_empty()`, devolver `0`.
  2. Clonar el mapa de punteros `let snapshot: FxHashMap<IVec3, Arc<Section>> = self.sections.clone();` (`O(n_secciones)`, sin copiar ninguna paleta ni `data`). Función auxiliar `snap_get(&snapshot, p: IVec3) -> BlockId`.
  3. Construir una tabla precalculada por `BlockId` para todos los bloques presentes en `self.counts()` (o cacheada por sección + 6 vecinas): `BlockRole` clasificando cada `BlockId` una sola vez (evita parsear strings `base_id`/`properties` 4096 veces por sección!):
     - `WoodFence`, `NetherFence`
     - `FenceGate { axis_ew: bool }` (`facing=north|south` corre de este a oeste, conecta al este y oeste; `facing=east|west` conecta al norte y sur)
     - `Wall` (`*_wall` excluyendo `*_wall_sign`, `*_wall_banner`, `*_wall_torch`, `*_wall_head`, `*_wall_skull`, `*_wall_fan`)
     - `Pane` (`*glass_pane`, `iron_bars`)
     - `Stairs { facing: Dir4, top: bool }`
     - `FullCube` (cubo sólido que ofrece cara completa de apoyo lateral: `shape_of` es `Shape::Cube` y no es aire, fluido, hojas ni planta/nieve parcial; nota: `glass`, `*_stained_glass` y `tinted_glass` conectan con `Pane`, mientras que las vallas y muros conectan con cubos sólidos opacos y con el respaldo lleno de `Stairs`)
     - `Other`
  4. Filtrar claves `keys = region.map_or_else(|| self.section_keys(), |r| self.keys_in(r))`:
     - **Fast-path por paleta:** si una sección no contiene en su paleta ningún `WoodFence | NetherFence | Wall | Pane | Stairs`, se descarta antes de iterar sus 4096 celdas → **0 copias de `Section`, `Arc::ptr_eq` intacto**.
  5. En paralelo con `rayon` (`keys.into_par_iter()`):
     - Recorrer las celdas de la sección (recortadas a `region` si es `Some(r)`).
     - Para cada celda conectable, calcular el nuevo `BlockId` (cacheando transiciones `(old_id, mask) -> BlockId` localmente para no formatear ni internar strings repetidos!).
     - Acumular `diffs: Vec<(usize, BlockId)>` solo cuando `new_id != old_id`.
     - Si `diffs.is_empty()`, devolver `None`.
  6. Aplicar los lotes no vacíos sobre `self.sections`: para cada `(key, diffs)`, marcar `self.dirty.insert(key)` y aplicar `Arc::make_mut(section).set(idx, new_id)`. Sumar `diffs.len() as u64`.
- **Reglas exactas de estado:**
  - **Vallas (`WoodFence` / `NetherFence`):**
    - `WoodFence` conecta en `dir` con `WoodFence`, `FenceGate` alineada (`dir` coincide con su eje), o cara sólida completa en `-dir` (cubo sólido opaco, o respaldo de `Stairs` cuyo `facing == -dir`). **No** conecta con `NetherFence`, `Wall` ni `Pane`.
    - `NetherFence` conecta con `NetherFence`, `FenceGate` alineada o cara sólida completa, **no** con `WoodFence`.
    - Conserva `waterlogged`.
  - **Paneles y barrotes (`Pane`):**
    - Conecta en `dir` con `Pane`, `Wall`, bloques de cristal cúbicos (`glass`, `*_stained_glass`, `tinted_glass`) o cara sólida completa. Conserva `waterlogged`.
  - **Muros (`Wall`):**
    - Para cada `dir ∈ {north, east, south, west}`: conecta si el vecino es `Wall`, `Pane`, `FenceGate` alineada o cara sólida completa.
    - Si conecta, el valor es `"tall"` cuando el bloque encima (`p + Y`) es un cubo sólido completo (o un `Wall` que también conecta en `dir`), y `"low"` en caso contrario; si no conecta, `"none"`.
    - `up`: `"false"` **únicamente** cuando `(north != none && south == north && east == none && west == none)` o `(east != none && west == east && north == none && south == none)` **y** el bloque en `p + Y` es aire (si encima hay un muro, farol, antorcha o techo que requiere pilar, `up="true"`). En cualquier esquina, extremo, `T`, `+` o poste suelto, `up="true"`. Conserva `waterlogged`.
  - **Escaleras (`Stairs`):**
    - Sea `f = dir(facing)` (vector hacia el lado alto/trasero de la escalera). Vista desde arriba mirando hacia `f`:
      - `left_of(north) = west`, `right_of(north) = east`
      - `left_of(east) = north`, `right_of(east) = south`
      - `left_of(south) = east`, `right_of(south) = west`
      - `left_of(west) = south`, `right_of(west) = north`
    - Función `is_same_stair(pos, facing, top)`: `true` si en `pos` hay `Stairs` con esos mismos `facing` y `top`.
    - **Esquina exterior (`outer_*`)** — inspeccionar `behind = p + f.vec()`:
      - Si en `behind` hay `Stairs { facing: bf, top }` con el mismo `top`:
        - Si `bf == left_of(f)` y `!is_same_stair(p + right_of(f).vec(), f, top)` → `"outer_left"`.
        - Si `bf == right_of(f)` y `!is_same_stair(p + left_of(f).vec(), f, top)` → `"outer_right"`.
    - **Esquina interior (`inner_*`)** — si no aplicó exterior, inspeccionar `front = p - f.vec()`:
      - Si en `front` hay `Stairs { facing: ff, top }` con el mismo `top`:
        - Si `ff == left_of(f)` y `!is_same_stair(p + left_of(f).vec(), f, top)` → `"inner_left"`.
        - Si `ff == right_of(f)` y `!is_same_stair(p + right_of(f).vec(), f, top)` → `"inner_right"`.
    - En otro caso → `"straight"`. Conserva `facing`, `half` y `waterlogged`.
- Python:
  - `World.connect(self, region: Optional[RegionLike] = None) -> int`: libera GIL (`py.detach`), devuelve cuántos bloques cambiaron de estado.

- [ ] **Step 1: Write the failing Rust tests** en `crates/cantera-world/tests/connect.rs`:
  - `fence_ring_t_cross_and_nether_isolation`: recinto cerrado `5×5` de `oak_fence` (esquinas con 2 lados `true`, tramos rectos con 2 opuestos), intersección en `T` (3 `true`), en `+` (4 `true`), conexión a `oak_fence_gate[facing=north]` por este/oeste pero no por norte/sur, y `nether_brick_fence` junto a `oak_fence` sin conectarse entre sí.
  - `wall_up_post_and_tall_arms`: muro recto `east-west` tiene `up=false,east=low,west=low`; en las esquinas, extremos, `T`, `+` o con una `torch`/`lantern` encima tiene `up=true`; bajo un techo de `stone_bricks` los brazos pasan a `tall`.
  - `panes_connect_to_glass_walls_and_iron_bars`: ventanal de `glass_pane` empotrado en muro de `oak_planks` y junto a `glass` activa los brazos correspondientes.
  - `hip_roof_stairs_all_orientations_and_halves`: tejado piramidal a cuatro aguas (`half=bottom`) y cornisa invertida (`half=top`) generan `outer_left`/`outer_right` en las 4 esquinas exteriores, `inner_left`/`inner_right` en encuentro en `L` cóncavo, y `straight` en los faldones rectos.
  - `connect_commutes_with_paste_orientations`: construir un patio asimétrico con tejado en `L`, vallas, muros y paneles; comprobar para las 8 orientaciones de `Orient` (`quarter_turns ∈ 0..4` × `mirror_x ∈ {false, true}`) que:
    `connect(A) -> paste(rotate/mirror)` tiene **exactamente el mismo `fingerprint()`** que `paste(A, rotate/mirror) -> connect()`, y que una segunda llamada `connect()` devuelve `0` (idempotencia).
  - `connect_ crosses_section_boundaries_and_preserves_untouched_arcs`: recinto que cruza `x = 15..16` y `z = -1..0` conecta igual que en `(2, 0, 2)`; una sección vecina llena de `stone` conserva exactamente el mismo puntero `Arc::as_ptr` antes y después de `w.connect(None)`.
  - `connect_region_leaves_outside_untouched`: `w.connect(Some(half_box))` solo actualiza los estados dentro de `half_box`.

- [ ] **Step 2: Run** `cargo test -p cantera-world --test connect` → FAIL (no compila).

- [ ] **Step 3: Implement** `crates/cantera-world/src/connect.rs`, exportar en `lib.rs`, añadir benchmark `bench_connect` en `crates/cantera-world/benches/world.rs` y documentar `W35`.

- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS. Verificar también tiempos en `--release` sobre un mundo de miles de secciones.

- [ ] **Step 5: Expose `w.connect(region=None)` in Python**:
  - Añadir método `connect` en `crates/cantera-py/src/world.rs` y docstring/firma en `crates/cantera-py/python/cantera/__init__.pyi`.
  - Crear `crates/cantera-py/tests/test_connect.py` probando recinto de vallas, tejado a 4 aguas, `region=`, idempotencia (`w.connect() == 0` en segunda llamada) e invarianza con `w.paste(..., rotate=90)` y `rotate=270, mirror="x"`.
  - Ejecutar `maturin develop --release -m crates/cantera-py/Cargo.toml` y `pytest crates/cantera-py/tests` → PASS.

- [ ] **Step 6: Commit** `feat(world,py): parallel World.connect() for fences, walls, panes and stair corners`.

---

## Paso 4 — Geometría no cúbica completa y `highlight_issues` en `cantera-render`

### Task 5: Esquinas de escaleras y brazos conectados en `cantera-core::shape`

**Files:**
- Modify: `crates/cantera-core/src/shape.rs`
- Modify: `crates/cantera-render/tests/cpu.rs`, `crates/cantera-render/tests/gpu.rs`

**Interfaces & Geometry:**
- Todas las sub-cajas siguen en unidades `Box16 = ([u8; 3], [u8; 3])` dentro de `0..=16` (automáticamente aprovechadas por `cantera-render/src/mesh.rs` en GPU/CPU y por `cantera-gui/src/view/mesher.rs`!):
  1. **`stairs(props)` en `crates/cantera-core/src/shape.rs`:**
     - Losa base: `bottom_half()` (`y: 0..8`) si `half != "top"`, o `top_half()` (`y: 8..16`) si `half == "top"`.
     - Rango vertical del peldaño: `(lo_y, hi_y) = (8, 16)` para `bottom`, `(0, 8)` para `top`.
     - Los 4 cuadrantes horizontales en `(x, z)`:
       - `NW = (0..8, 0..8)`, `NE = (8..16, 0..8)`, `SW = (0..8, 8..16)`, `SE = (8..16, 8..16)`.
     - Según `(facing, shape)`:
       - `shape = "straight"` (por defecto): media barra `16×8` en el lado `facing` (como hoy, 2 cajas en total).
       - `shape = "outer_left"`: solo el cuadrante `8×8` de la esquina trasera-izquierda respecto a `facing` (p. ej. `facing=north` → `NW`, `facing=east` → `NE`, `facing=south` → `SE`, `facing=west` → `SW`; 2 cajas en total, sin solapamiento).
       - `shape = "outer_right"`: solo el cuadrante `8×8` trasero-derecho (`north` → `NE`, `east` → `SE`, `south` → `SW`, `west` → `NW`; 2 cajas en total).
       - `shape = "inner_left"`: media barra `16×8` del lado `facing` + el cuadrante delantero-izquierdo (`north` → barra norte + `SW`, `east` → barra este + `NW`, `south` → barra sur + `NE`, `west` → barra oeste + `SE`; 3 cajas disjuntas en total).
       - `shape = "inner_right"`: media barra `16×8` del lado `facing` + el cuadrante delantero-derecho (`north` → barra norte + `SE`, `east` → barra este + `SW`, `south` → barra sur + `NW`, `west` → barra oeste + `NE`; 3 cajas disjuntas).
  2. **`fence(props)` (`*_fence`, no `_gate`):**
     - Poste central `([6, 0, 6], [10, 16, 10])`.
     - Por cada dirección cardinal con `props.get(dir) == Some("true")`, añadir los dos travesaños (`y: 6..9` y `y: 12..15`, ancho transversal `7..9`):
       - `north`: `z: 0..6`, `south`: `z: 10..16`, `west`: `x: 0..6`, `east`: `x: 10..16`.
  3. **`fence_gate(props)` (`*_fence_gate`):**
     - Cerrada (`open != "true"`): barra `([0, 5, 7], [16, 16, 9])` si `facing` es `north|south`, o `([7, 5, 0], [9, 16, 16])` si `facing` es `east|west`.
     - Abierta (`open == "true"`): dos postes laterales finos + dos batientes abiertos hacia `facing`.
  4. **`wall(props)` (`*_wall`):**
     - Brazos activos donde `props.get(dir)` es `Some("low")` (`y: 0..14`) o `Some("tall")` (`y: 0..16`), con grosor transversal `5..11`:
       - si `up == Some("false")` y hay dos brazos opuestos iguales (`north`+`south` o `east`+`west`), fusionarlos en una sola caja continua de `0..16` (1 sola caja limpia sin poste sobresaliente!).
       - en cualquier otro caso (`up != Some("false")` o sin brazos), emitir el poste central `([4, 0, 4], [12, 16, 12])` + cada brazo desde el borde del poste (`0..4` o `12..16`).
  5. **`pane(props)` (`*_pane`, `iron_bars`):**
     - Poste central `([7, 0, 7], [9, 16, 9])` + una aleta vertical por cada dirección con `=true` (`north`: `([7, 0, 0], [9, 16, 7])`, `south`: `([7, 0, 9], [9, 16, 16])`, `west`: `([0, 0, 7], [7, 16, 9])`, `east`: `([9, 0, 7], [16, 16, 9])`).

- [ ] **Step 1: Write the failing unit & render tests**:
  - En `crates/cantera-core/src/shape.rs`:
    - `stair_corners_cover_the_right_quadrants`: verificar volúmenes en dieciseisavos (`bottom` = 2048; `outer_*` = 2048 + 512 = 2560; `straight` = 2048 + 1024 = 3072; `inner_*` = 2048 + 1536 = 3584) sin solapamiento entre cajas para las 4 orientaciones y `half=bottom/top`.
    - `connected_fences_walls_and_panes_grow_arms`: verificar que `oak_fence[east=true,north=true]` añade brazos hacia `-Z` y `+X`, `cobblestone_wall[east=low,up=false,west=low]` no sobresale a `y=16`, y `glass_pane[north=true,south=true]` cubre `z: 0..16`.
  - En `crates/cantera-render/tests/cpu.rs` y `tests/gpu.rs`:
    - `inverted_stair_looks_clearly_different_from_right_stair`: renderizar un faldón de tejado limpio vs el mismo tejado con una escalera invertida (`facing` opuesto o `half=top`) → las imágenes difieren en una fracción significativa de píxeles de la celda afectada, tanto en `Backend::Cpu` como en `Backend::Gpu` (cuando hay adaptador disponible).
    - `connected_fence_ring_draws_arms_between_posts`: un recinto tras `w.connect()` tiene píxeles pintados en el punto medio entre dos postes consecutivos, mientras que sin `w.connect()` allí se ve el color de fondo/suelo.

- [ ] **Step 2: Run** `cargo test -p cantera-core -p cantera-render` → FAIL.

- [ ] **Step 3: Implement** las formas ampliadas en `crates/cantera-core/src/shape.rs`.

- [ ] **Step 4: Run** `cargo test --workspace` → PASS.

- [ ] **Step 5: Commit** `feat(core,render): stair corner shapes and connected arms for fences, walls and panes`.

### Task 6: Marcadores visuales `highlight_issues` en `cantera-render`, bindings Python y cierre documental

**Files:**
- Modify: `crates/cantera-render/src/overlay.rs`, `src/lib.rs`, `src/slice.rs`
- Modify: `crates/cantera-render/tests/cpu.rs`
- Modify: `crates/cantera-py/src/render.rs`, `src/world.rs`, `src/check.rs`
- Modify: `crates/cantera-py/python/cantera/__init__.pyi`, `python/cantera/mcp.py`, `python/cantera/AGENTS.md`
- Modify: `skills/cantera-build/SKILL.md`
- Modify: `crates/cantera-py/tests/test_render.py`
- Modify: `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (decisiones `W36` y `W37`)

**Interfaces & Visual Design (`W36`, `W37`):**
- En `cantera-render`:
  - `#[derive(Clone, Debug, PartialEq, Eq)] pub struct IssueMarker { pub region: IBox, pub kind: IssueKind }` (importando `IssueKind` de `cantera_world`).
    - Constructor de conveniencia `IssueMarker::from_issue(issue: &cantera_world::Issue) -> Option<Self>` (devuelve `Some` para todo `Issue` con `pos: Some(p)`, usando `IBox::new(p, p)`).
  - En `cantera_render::Options`: añadir `pub markers: Vec<IssueMarker>` (`Vec::new()` en `Default`).
  - En `crates/cantera-render/src/overlay.rs`:
    - `pub fn markers(img: &mut Image, cam: &Camera, markers: &[IssueMarker])`:
      - Paleta de alto contraste por tipo de fallo:
        - Estructurales / física (`Unsupported`, `BrokenDoor`, `BrokenBed`, `BrokenPlant`, `FallingBlock`): rojo vivo `[255, 56, 56, 255]`.
        - Fluidos (`LooseFluid`): cian brillante `[0, 220, 255, 255]`.
        - Globales / versión / escala (`Floating`, `TooNew`, `BlockedAccess`): ámbar vivo `[255, 190, 0, 255]`.
      - Para cada marcador:
        - Tomar el cubo `[min - 0.03, max + 1.03]` y proyectar sus 8 vértices con `cam.project(v)`.
        - Dibujar primero las 12 aristas con halo oscuro (`[10, 12, 18, 210]`, grosor `t + 2` px) y encima con el color del marcador (grosor `t = (img.width / 512).clamp(1, 3)` px), más una pequeña cruz/rombo en el centro proyectado del bloque.
        - Al dibujarse en el pase `overlay` en espacio de pantalla sobre la imagen final, **se ve nítido aunque el bloque erróneo esté ligeramente tapado por un alero o muro** (como una antorcha interior o puerta bajo porche), funciona igual en GPU, CPU y `slice_image` (filtrando en `slice_image` a marcadores cuya `region.min.y - 1 <= y <= region.max.y + 1`), y **no invalida el caché de mallas `Scene` ni los buffers de `wgpu`**.
- En `crates/cantera-py/src/render.rs` y `world.rs`:
  - Nuevo parámetro keyword en `World.render(..., highlight_issues=False)`:
    - Tipo aceptado en Python: `Union[bool, CheckReport, Iterable[Issue]] = False`.
    - `False` / `None`: `markers` vacío (cero coste extra).
    - `True`: ejecuta `world.check(region_or_bounds, &CheckOptions { floating: true, ground: None, gameplay: false, limit: 500, data_version })` dentro de `py.detach` y transforma `report.issues` en `Vec<IssueMarker>`.
    - `CheckReport` o `Iterable[Issue]`: extrae directamente las posiciones `(x, y, z)` y `kind` de los `PyIssue` entregados sin re-ejecutar `check()` (permite filtrar un tipo de error concreto o pasar `report = w.check(gameplay=True)`).
    - Si otro argumento tiene un tipo inválido, lanza `TypeError("World.render(highlight_issues): expected a bool, CheckReport or iterable of Issue, got ...")`.
- En `AGENTS.md`, `mcp.py` y `skills/cantera-build/SKILL.md`:
  - Actualizar la frase obsoleta *"The renderer paints each block as a flat colour cube: it shows shapes and layout, not stair direction or block states"* → explicar que `render` dibuja las siluetas reales de escaleras (incluidas esquinas), losas, puertas, trampillas, vallas/muros/paneles conectados y plantas, y que `w.render("debug.png", highlight_issues=True)` resalta en la imagen las coordenadas exactas reportadas por `w.check()`.
  - Añadir en el flujo recomendado:
    - Llamar `w.connect()` tras colocar tejados con esquinas de escaleras, recintos de vallas/muros o ventanales de paneles.
    - Usar `print(w.slice_text(y=...))` (o `x=`, `z=`) para verificar al milímetro la alineación de muros, puertas y pasillos en pocos tokens.
    - Mencionar `falling_block` y `gameplay=True` en la sección de `w.check()`.

- [ ] **Step 1: Write the failing Rust & Python tests**:
  - En `crates/cantera-render/tests/cpu.rs`:
    - `markers_highlight_the_exact_projected_cell_even_behind_a_wall`: escena con un muro de piedra y una antorcha sin soporte detrás (`IssueMarker` en la coordenada de la antorcha); renderizar sin `markers` y con `markers` → en el píxel proyectado `cam.project(torch_center)` aparece el rojo vivo `[255, 56, 56]` cuando `markers` está activo, y el caché `Renderer::scene().version()` no cambia entre ambas llamadas.
  - En `crates/cantera-py/tests/test_render.py`:
    - `test_render_highlight_issues_bool_and_explicit_list`: mundo con suelo de piedra y `sand` flotante en `(4, 4, 4)` + `torch` flotante en `(7, 4, 7)`:
      - `clean = w.render(size=(320, 240), backend="cpu")` vs `marked = w.render(size=(320, 240), backend="cpu", highlight_issues=True)` → `marked.rgba() != clean.rgba()` y contiene píxeles con `r > 230, g < 80, b < 80`.
      - Pasar `report = w.check()` en `w.render(..., highlight_issues=report)` y `highlight_issues=[report.issues[0]]` funciona y el segundo marca menos píxeles rojos que el primero.
      - Pasar `view="slice", y=4, highlight_issues=True` también resalta las celdas erróneas de esa planta.
      - Pasar `highlight_issues="bad"` lanza `TypeError` nombrando `World.render(highlight_issues)`.
    - `test_city_render_with_highlight_issues_stays_under_budget`: construir `examples/ciudad.py` y medir `w.render(size=(1024, 768), highlight_issues=True)` → `< 3.0 s` en `--release`.

- [ ] **Step 2: Run** `cargo test -p cantera-render` → FAIL.

- [ ] **Step 3: Implement** `IssueMarker` + `overlay::markers` en `cantera-render` (`overlay.rs`, `lib.rs`, `slice.rs`), el soporte de `highlight_issues` en `cantera-py` (`render.rs`, `world.rs`, `check.rs`), y actualizar `__init__.pyi`, `mcp.py`, `AGENTS.md`, `skills/cantera-build/SKILL.md` y decisiones `W36`–`W37`.

- [ ] **Step 4: Build & Run all verification suites**:
  - `cargo test --workspace`
  - `maturin develop --release -m crates/cantera-py/Cargo.toml`
  - `pytest crates/cantera-py/tests`

- [ ] **Step 5: Commit** `feat(render,py): highlight_issues visual markers and updated agent workflow docs`.

---

## Verificación final de cierre de la Etapa 2

Antes de dar por cerrada la Etapa 2, ejecutar y comprobar los cuatro criterios de aceptación de `docs/proximos-pasos/etapa-2-mejoras-agentes.md` y actualizar `docs/proximos-pasos/pendientes-y-mejoras.md`:

- [ ] **Criterio Paso 1 (`check`):** `cargo test -p cantera-world` y `pytest crates/cantera-py/tests/test_check.py` pasan verificando `sand`, `gravel`, `*_concrete_powder`, `anvil` y `scaffolding` (> 6 bloques / ciclos en el aire), `gameplay=True`, y actualización incremental exacta en `check_sections`.
- [ ] **Criterio Paso 2 (`slice_text`):** `python -c "import sys; sys.path.insert(0, 'crates/cantera-py/examples'); import casa; print(casa.build().slice_text(y=1))"` imprime la planta completa de `casa.py` en `< 30` líneas con muros, puerta orientada, cama y `Legend:` 100 % determinista.
- [ ] **Criterio Paso 3 (`connect`):** `cargo test -p cantera-world --test connect` y `cargo bench -p cantera-world --bench world` confirman conexión exacta de vallas, muros, paneles y tejados a 4 aguas, invarianza bajo `paste(..., rotate=90/180/270)` y preservación CoW de secciones sin bloques conectables en pocos milisegundos.
- [ ] **Criterio Paso 4 (`render`):** una escalera invertida en un tejado se distingue claramente en el PNG tanto con `backend="gpu"` como con `backend="cpu"`; `w.render("debug.png", highlight_issues=True)` marca las coordenadas con fallos y renderiza `ciudad.py` en `< 3 s` con GPU; `pytest crates/cantera-py/tests/test_runtime.py` confirma cobertura 100 % de stubs `.pyi` y docstrings.
