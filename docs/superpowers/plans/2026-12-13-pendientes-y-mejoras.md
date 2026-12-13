# Pendientes y mejoras de `cantera` — Plan de implementación

> **Para agentes:** SUB-SKILL REQUERIDA: usa superpowers:subagent-driven-development (recomendado) o superpowers:executing-plans para ejecutar este plan tarea por tarea. Los pasos usan casillas `- [ ]`.

**Meta:** Cerrar todo lo que sigue sin marcar en `docs/proximos-pasos/pendientes-y-mejoras.md` (secciones 1.C y 2.B–2.D).

**Arquitectura:** Cada tarea es independiente y entrega software probado por sí sola; se pueden ejecutar como planes separados en cualquier orden salvo una dependencia blanda (T9 conserva entidades solo si T8 ya está hecha). Todo el trabajo pesado va en Rust (`cantera-world`, `cantera-core`), Python solo da órdenes (`cantera-py/src/*.rs` + `python/cantera/__init__.pyi`).

**Stack:** Rust (workspace de 6 crates), PyO3/maturin, egui (`cantera-gui`), GitHub Actions, Inno Setup.

**Spec:** `docs/proximos-pasos/pendientes-y-mejoras.md`; decisiones previas en `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (W*) y `2026-12-10-cantera-design.md` (D*).

## Global Constraints

- Principio rector: "Python da órdenes, Rust hace el trabajo"; sin bucles por bloque en Python.
- Memoria dispersa `O(construido)`: ninguna operación nueva puede asignar `O(volumen de la caja)`.
- Operaciones masivas en paralelo (rayon) y **deterministas**: misma semilla/entrada ⇒ mismo resultado, independiente del número de hilos.
- Nunca emitir un bloque que no exista en la versión destino (`--mc-version`).
- Cada API nueva de Python se documenta en `crates/cantera-py/python/cantera/__init__.pyi` y `AGENTS.md` del mismo paquete, y se prueba en `crates/cantera-py/tests/`.
- Antes de cada commit: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` (igual que `.github/workflows/ci.yml`).
- Commit tras cada tarea terminada (preferencia del usuario en `main`); no hacer push salvo petición.
- Mensajes de commit en inglés, estilo del historial (`feat:`, `docs:`, `chore:`).

## Review Focus

- Techo (`roof`) sobre planta no rectangular o de 1 bloque de ancho: debe degradar a losas/escaleras válidas, sin entrar en bucle ni dejar huecos.
- `road` con A\*: destino inalcanzable (acantilado vertical, océano sin bloques sólidos) debe devolver error claro, no colgarse ni trazar línea recta.
- `weather` sobre un mundo vacío o con una sola sección: no debe entrar en pánico ni crear secciones nuevas innecesarias.
- Block entities: `w.sign` sobre un bloque que no es cartel, o con más de 4 líneas / texto largo, debe fallar con mensaje accionable.
- Exportar `.mcstructure`/`.nbt` de un mundo vacío o con bloques cuya versión destino no los tiene: error limpio, no archivo corrupto.
- Voxelización con losas/escaleras en modelos de paredes de 1 voxel de espesor: sin dobles bloques ni huecos nuevos.
- Sincronización MCP↔GUI cuando la GUI se cierra a mitad de sesión: el MCP debe seguir funcionando en modo local.

---

### Tarea 1: Corregir estado del documento de pendientes

**Files:**
- Modify: `docs/proximos-pasos/pendientes-y-mejoras.md`

**Interfaces:**
- Produces: documento coherente con el código (las tareas siguientes lo van tachando).

La sección 2.D lista como pendientes dos cosas ya hechas según la sección 1.C: `--dither` (existe `Options.dither` en `cantera-core/src/grid.rs` y `Matcher::nearest_dithered`) y la *preservación* de block entities al importar/exportar schematics.

- [ ] **Step 1:** Marcar `[x]` y tachar "*Dithering* espacial 3D" en 2.D con referencia a `grid.rs`.
- [ ] **Step 2:** Reescribir el ítem "Soporte básico de Block Entities" para dejar solo lo pendiente: *crear* carteles/cofres/barriles/estandartes desde Python y guardarlos en `World` (cubierto por T8).
- [ ] **Step 3:** Commit `docs: mark dithering as done and narrow the block-entities item`.

---

### Tarea 2: Completar versiones intermedias en las tablas de datos (1.21 → 1.21.10)

**Files:**
- Modify: `crates/cantera-core/data/blocks.json`, `crates/cantera-core/data/block_states.json`
- Test: `crates/cantera-core/tests/pipeline.rs` (o test nuevo en `crates/cantera-core/src/version.rs`)
- Modify: `docs/superpowers/specs/2026-12-10-cantera-design.md` (fila D25)

**Interfaces:**
- Consumes: `cantera colors build --jar <jar>... -o <out> --force` (`cantera-cli/src/main.rs`, `ColorsCommand::Build`).
- Produces: campo `added` con la versión real de introducción de cada bloque.

**Decisiones tomadas (investigadas):**
- Hay **dos** tablas con dos comandos: `cantera colors build --jar … -o crates/cantera-core/data/blocks.json --force` (colores) y `cantera blocks build --jar … -o crates/cantera-core/data/block_states.json --force` (estados; `registry.rs`). No hace falta generador nuevo.
- Los `.jar` se descargan del manifiesto oficial `https://piston-meta.mojang.com/mc/game/version_manifest_v2.json` (campo `versions[].url` → `downloads.client.url`) a `local/` (ya ignorada por git; **no se commitean**). El usuario autorizó la descarga.
- `version.rs::VERSIONS` salta de `1.21.8` a `1.21.11`: añadir `1.21.9` y `1.21.10` con su `data_version` leído de `version.json → world_version` dentro de cada `.jar` (`unzip -p <jar> version.json`). `26.3`/`26.4` quedan fuera de alcance.

- [ ] **Step 1: Escribir los tests que fallan** en `crates/cantera-core/tests/pipeline.rs`: `blocks_added_in_intermediate_versions` (con `mc-version 1.21.4` el palette incluye `tuff_bricks`; con `1.20` no; con `1.21.11` sí) y `versions_table_has_1_21_9_and_1_21_10` (`version::find("1.21.10")` es `Ok`). Y `block_states_added_matches_blocks`: todo bloque comparte `added` en ambas tablas.
- [ ] **Step 2:** Ejecutar `cargo test -p cantera-core --test pipeline` → FALLA.
- [ ] **Step 3:** Descargar a `local/` los `.jar` de `1.21`, `1.21.1` … `1.21.10` con `curl` desde el manifiesto; añadir las dos líneas en `VERSIONS` (orden ascendente por `data_version`).
- [ ] **Step 4:** Regenerar ambas tablas con los dos comandos de arriba, pasando los jars en orden cronológico: `1.20, 1.21, 1.21.1, …, 1.21.10, 1.21.11, 26.2`. Ejecutar `cargo test --workspace` → PASA; el diff del JSON solo debe cambiar `added`/`generated_from`.
- [ ] **Step 5:** Actualizar fila D25 (ya no es limitación) y tachar el ítem en el documento de pendientes.
- [ ] **Step 6:** Commit `feat: record the exact introduction version of every block (1.21–1.21.10)`.

---

### Tarea 3: Validar CI, releases, wheels e instalador en GitHub Actions

**Files:**
- Modify (según fallos): `.github/workflows/ci.yml`, `release.yml`, `wheels.yml`, `installer/cantera.iss`
- Create: `docs/proximos-pasos/validacion-ci.md` (registro de ejecuciones y arreglos)

**Interfaces:**
- Produces: CI verde en `ubuntu-latest`, `windows-latest`, `macos-latest`; wheels descargables; instalador Windows que arranca.

Esta tarea es de ida y vuelta con GitHub (`origin = https://github.com/ianflcc/cantera.git`, `gh` ya autenticado como `ianflcc`). El usuario **autorizó push y ejecución de workflows** para esta tarea. Trabajar en la rama `ci-validacion`, no en `main`; el merge a `main` se hace con `gh pr merge` solo con CI verde.

- [ ] **Step 1:** Crear la rama y `git push -u origin ci-validacion`.
- [ ] **Step 2:** Observar `ci.yml`: `gh run watch` / `gh run view --log-failed`. Corregir cada fallo (candidatos probables: librerías GTK/X11 en Linux, rutas POSIX en Windows para `CANTERA_TEST_PYTHON`, clippy distinto en macOS) y repetir hasta verde en las 3 plataformas. Un commit por arreglo.
- [ ] **Step 3:** Disparar `wheels.yml` (`gh workflow run wheels.yml`) y comprobar que cada artefacto se instala en un venv limpio: `pip install <wheel>` y `python -c "import cantera; print(cantera.__version__)"`.
- [ ] **Step 4:** Probar `release.yml` con una etiqueta de prueba (`v0.0.0-rc.test`) en el fork/rama, verificar que adjunta binarios y el instalador, y borrar la etiqueta y la release de prueba.
- [ ] **Step 5:** Instalar `cantera-setup.exe` (de `installer/cantera.iss`) en Windows: comprobar que `cantera --version` funciona desde una consola nueva (PATH) y que la desinstalación limpia.
- [ ] **Step 6:** Registrar resultados en `validacion-ci.md`, tachar el ítem y abrir PR y fusionar a `main` con `gh pr create` / `gh pr merge --squash` cuando todo esté verde.

---

### Tarea 4: Verificación visual dentro de Minecraft

**Files:**
- Create: `docs/proximos-pasos/verificacion-minecraft.md` (checklist + capturas en `docs/media/verificacion/`)
- Create: `crates/cantera-py/examples/_generar_todos.py` (genera los 5 ejemplos en `local/verificacion/`)

**Interfaces:**
- Consumes: `cantera run <ejemplo>.py --world/--save` (CLI), ejemplos `casa`, `torre`, `castillo`, `pueblo`, `ciudad`.
- Produces: informe de qué ejemplos cargan sin avisos y qué defectos visuales hay (cada defecto → issue o tarea nueva).

Tarea **manual** (necesita Minecraft Java + Litematica + WorldEdit del usuario); no automatizable.

- [ ] **Step 1:** Escribir `_generar_todos.py` que ejecute cada ejemplo y guarde `.litematic` y `.schem` en `local/verificacion/` (`local/` no se versiona).
- [ ] **Step 2:** Ejecutarlo: `.venv/Scripts/python crates/cantera-py/examples/_generar_todos.py` → 10 archivos.
- [ ] **Step 3:** Escribir la checklist por ejemplo: carga sin aviso de bloque desconocido; escaleras con la orientación y mitad correctas; puertas rotadas abren por el lado correcto; vallas/muros conectados; nada flotando (comparar con `w.check()`); paleta de materiales coincide con el resumen.
- [ ] **Step 4 (usuario):** Pegar cada `.litematic` con Litematica y cada `.schem` con WorldEdit en un mundo creativo plano; marcar la checklist y tomar una captura por ejemplo.
- [ ] **Step 5:** Por cada defecto, añadir una regresión en el test del crate afectado (p. ej. `cantera-world/src/orient.rs`) y corregirlo; commit por defecto.
- [ ] **Step 6:** Tachar el ítem; commit `docs: record in-game verification of the bundled examples`.

---

### Tarea 5: Primitivas arquitectónicas compuestas (`roof`, `arch`, `dome`, `torus`, `spline`)

**Files:**
- Create: `crates/cantera-world/src/arch.rs` (techos/arcos que colocan bloques con estado) y registrar en `lib.rs`
- Modify: `crates/cantera-world/src/shape.rs` (añadir `Torus`; las formas puras implementan `Shape`)
- Create: `crates/cantera-world/src/curve.rs` (Bézier cúbica y Catmull-Rom, muestreo por longitud de arco)
- Modify: `crates/cantera-py/src/shapes.rs`, `crates/cantera-py/src/world.rs`, `python/cantera/__init__.pyi`
- Test: `crates/cantera-world/src/arch.rs` (módulo `tests`), `crates/cantera-py/tests/test_primitives.py`

**Interfaces:**
- Consumes: `trait Shape { bounds, contains, coverage }`, `Ellipsoid`, `World::fill(&dyn Shape, &Pattern)`, `World::connect(Option<IBox>)`, `Orient`.
- Produces:
  - `pub struct Torus { center: IVec3, major: f64, minor: f64, axis: Axis }` con `impl Shape`.
  - `pub fn dome(center: IVec3, radius: f64, hollow: bool) -> impl Shape` (semiesfera `y >= center.y`).
  - `pub enum RoofKind { Gable, Hip, Cone }`; `impl World { pub fn roof(&mut self, footprint: IBox, kind: RoofKind, stairs: &str, slab: &str, full: &str) -> Result<IBox> }` — escalonado hacia arriba, bordes con `stairs[facing=..,half=bottom]`, cumbrera con losa si el ancho es impar; devuelve la caja ocupada.
  - `impl World { pub fn arch(&mut self, a: IVec3, b: IVec3, rise: i32, thickness: i32, pat: &Pattern) }` — arco de medio punto/carpanel entre dos pilares.
  - `pub fn spline(points: &[DVec3], kind: CurveKind, spacing: f64) -> Vec<IVec3>` y `impl World { pub fn sweep(&mut self, path: &[IVec3], radius: f64, pat: &Pattern) }`.
  - Python: `w.roof(box, kind="gable", stairs=..., slab=..., full=...)`, `w.arch(a, b, rise, thickness, pattern)`, `w.dome(center, radius, pattern, hollow=False)`, `w.torus(center, major, minor, pattern, axis="y")`, `w.sweep(points, radius, pattern, curve="catmull_rom")`.

Entregar en este orden (cada uno es un commit con su ciclo de test):

- [ ] **Step 1: Test `torus_contains_ring_not_hole`** en `shape.rs`: `Torus{major:6,minor:2}` contiene `center+(6,0,0)` y no `center`. Ejecutar → FALLA. Implementar `Torus` con `contains` por distancia al círculo mayor; `coverage` conservador. Ejecutar → PASA. Commit.
- [ ] **Step 2: Test `dome_is_upper_half_only`** (nada bajo `center.y`; `hollow` deja interior vacío con grosor 1). Implementar con `Ellipsoid` recortado. Commit.
- [ ] **Step 3: Tests `gable_roof_stairs_face_outward`, `hip_roof_four_slopes`, `roof_odd_width_has_ridge_slab`, `roof_one_wide_footprint_uses_slabs`** (último = Review Focus). Aserciones concretas sobre `get(p)` en `facing` y `half`. Implementar `roof` por capas desde el alero, iterando hacia dentro; luego llamar internamente a `connect` solo sobre la caja resultante. Commit.
- [ ] **Step 4: Tests `arch_spans_both_pillars`, `arch_rise_zero_is_lintel`**; implementar con semicírculo/elipse discretizado, determinista. Commit.
- [ ] **Step 5: Tests `catmull_rom_passes_through_control_points`, `spline_is_deterministic`, `sweep_connected_26_neighbors`**; implementar `curve.rs` + `sweep` (esferas a lo largo del muestreo, sin huecos porque `spacing <= radius`). Commit.
- [ ] **Step 6:** Exponer todo en `cantera-py` y `.pyi`; test `test_primitives.py::test_roof_gable_checks_clean` (casa con `roof`, `w.check()` sin `Floating`) y el mismo para cada primitiva. `maturin develop` + `pytest`. Documentar en `AGENTS.md`; añadir un ejemplo `examples/` con tejado y cúpula. Commit.

---

### Tarea 6: Caminos inteligentes con A\* sobre el terreno

**Files:**
- Create: `crates/cantera-world/src/pathfind.rs`
- Modify: `crates/cantera-world/src/terrain.rs` (junto a `World::road`, línea ~543), `crates/cantera-py/src/terrain.rs` (`road`, línea ~461), `.pyi`
- Test: `crates/cantera-world/src/pathfind.rs`, `crates/cantera-py/tests/test_terrain.py`

**Interfaces:**
- Consumes: `World::column_tops(Columns, y_min, y_max, &skip) -> Vec<i32>`, `skip_set`, `World::road(points, width, pat, y, ignore)`.
- Produces:
  - `pub struct RoadRules { pub max_slope: f64, pub water: WaterMode, pub max_cut: i32 }` y `pub enum WaterMode { Avoid, Bridge }`.
  - `pub fn find_path(heights: &[i32], cols: Columns, from: IVec2, to: IVec2, rules: &RoadRules) -> Result<Vec<IVec2>, PathError>`; `PathError::{NoRoute, OutOfBounds}`.
  - `World::road_smart(&mut self, from: IVec2, to: IVec2, width: i32, pat: &Pattern, slab: &Pattern, rules: &RoadRules, ignore: &[BlockId]) -> Result<Vec<IVec3>>`: traza con A\*, pone el material en el suelo, `slab` en pasos de 1 bloque de subida y excava hasta `max_cut` bloques en desmontes.
  - Python: `w.road(points, width, pattern, ..., max_slope=None, bridge=False)`: sin `max_slope` el comportamiento actual no cambia.

- [ ] **Step 1: Tests** en `pathfind.rs`: `flat_terrain_gives_straight_path`, `avoids_steep_hill_when_detour_exists`, `no_route_over_cliff_returns_error` (Review Focus), `same_inputs_same_path` (determinismo ante empates: desempate por coordenadas).
- [ ] **Step 2:** Ejecutar `cargo test -p cantera-world pathfind` → FALLA.
- [ ] **Step 3:** Implementar `find_path` con A\* sobre rejilla 8-conexa, coste = distancia + penalización cuadrática por pendiente, heurística octil; `BinaryHeap` con desempate determinista. Memoria `O(columnas de la región)`, nunca `O(volumen)`.
- [ ] **Step 4:** Tests `road_smart_places_slab_on_one_block_rise`, `road_smart_bridges_water_when_enabled`, `road_smart_cuts_into_hill_up_to_max_cut`. Implementar `road_smart` reutilizando `road` para el trazado de cada tramo.
- [ ] **Step 5:** Enlazar a Python (`max_slope`, `bridge`), test `test_terrain.py::test_road_respects_max_slope`. `pytest` → PASA.
- [ ] **Step 6:** Commit `feat: A* roads with slope limits, slabs, cuts and bridges`.

---

### Tarea 7: Intemperie y máscaras ambientales (`w.weather()`)

**Files:**
- Create: `crates/cantera-world/src/weather.rs`
- Modify: `crates/cantera-world/src/lib.rs`, `crates/cantera-py/src/world.rs`, `.pyi`
- Test: `crates/cantera-world/src/weather.rs`, `crates/cantera-py/tests/test_weather.py`

**Interfaces:**
- Consumes: `World::exposed(region) -> Vec<IVec3>`, `World::top_of`, `World::set_many`, `noise.rs`.
- Produces:
  - `pub struct WeatherOpts { pub snow_above: Option<i32>, pub moss_near_water: Option<u32>, pub wear: f64, pub seed: u64 }`
  - `impl World { pub fn weather(&mut self, region: IBox, opts: &WeatherOpts) -> u64 }` devuelve bloques cambiados.
  - Reglas: `snow` (capa `snow` sobre caras superiores vistas desde el cielo por encima de la cota; solo si el bloque admite nieve), `moss` (`stone_bricks→mossy_stone_bricks`, `cobblestone→mossy_cobblestone` a ≤ N bloques de agua), `wear` (probabilidad determinista por posición+semilla: `stone_bricks→cracked_stone_bricks` en aristas expuestas).
  - Python: `w.weather(region, snow_above=None, moss_near_water=None, wear=0.0, seed=0) -> int`.

- [ ] **Step 1: Tests** `snow_only_on_sky_exposed_tops`, `snow_not_under_overhang`, `moss_within_radius_of_water`, `wear_same_seed_same_result_any_thread_count`, `empty_world_is_noop` (Review Focus; no debe crear secciones).
- [ ] **Step 2:** Ejecutar → FALLA.
- [ ] **Step 3:** Implementar por secciones en paralelo (rayon), calculando primero un mapa de altura de cielo por columna (`O(columnas)`), y recogiendo cambios en un `Vec` ordenado antes de `set_many` (determinismo).
- [ ] **Step 4:** Ejecutar tests → PASA. Enlazar a Python y probar `test_weather.py`.
- [ ] **Step 5:** Commit `feat: weather() paints snow, moss and wear by exposure`.

---

### Tarea 8: Soporte de block entities comunes (`w.sign`, `chest`, `barrel`, estandartes)

**Files:**
- Modify: `crates/cantera-world/src/world.rs` (mapa disperso `FxHashMap<IVec3, fastnbt::Value>` de entidades)
- Modify: `crates/cantera-world/src/template.rs` (copiar/pegar entidades con el bloque), `anvil.rs:330` (hoy escribe `block_entities` vacío), `export.rs`
- Modify: `crates/cantera-core/src/export/mod.rs` (ya acepta `&[fastnbt::Value]`)
- Create: `crates/cantera-world/src/entities.rs` (constructores NBT)
- Modify: `crates/cantera-py/src/world.rs`, `.pyi`
- Modify: `crates/cantera-gui/src/jobs.rs:248` (hoy emite aviso al importar entidades)
- Test: `crates/cantera-world/src/entities.rs`, `crates/cantera-py/tests/test_entities.py`

**Interfaces:**
- Produces:
  - `World::set_entity(&mut self, p: IVec3, nbt: fastnbt::Value)`, `World::entity(&self, p) -> Option<&Value>`; `World::set` de un bloque distinto **borra** la entidad en `p`.
  - `entities::sign(lines: [&str; 4], glow: bool, color: &str) -> Value`, `entities::container(items: &[(&str, u8, u8)]) -> Value` (id, cantidad, ranura), `entities::banner(patterns: &[(&str, &str)]) -> Value`.
  - Python: `w.sign(pos, lines, block="oak_sign[rotation=0]", glow=False)`, `w.chest(pos, items, facing="north")`, `w.barrel(pos, items)`, `w.banner(pos, color, patterns)`.

- [ ] **Step 1: Tests** `sign_on_non_sign_block_errors`, `more_than_four_lines_errors`, `line_longer_than_limit_errors` (Review Focus), `set_block_removes_entity`, `template_copy_paste_keeps_entities`, `litematic_roundtrip_keeps_sign_text`, `anvil_region_contains_block_entity`.
- [ ] **Step 2:** Ejecutar `cargo test -p cantera-world entities` → FALLA.
- [ ] **Step 3:** Implementar almacenamiento (solo cuando hay entidades; coste cero si no) y constructores. Escribir `x/y/z`, `id` y `front_text`/`messages` con formato 1.20+ (JSON text components).
- [ ] **Step 4:** Integrar en exportadores (`.litematic`/`.schem`/Anvil) y en `Template`; hacer que la GUI al importar conserve en vez de avisar.
- [ ] **Step 5:** Enlazar a Python; `pytest crates/cantera-py/tests/test_entities.py` → PASA.
- [ ] **Step 6:** Usar `w.sign` en `examples/pueblo.py` (carteles de tiendas). Commit `feat: signs, chests, barrels and banners as block entities`.

---

### Tarea 9: Guardar la selección de la GUI como `Template`

**Files:**
- Modify: `crates/cantera-gui/src/tools.rs` (junto a `Selection`, línea ~198) — función `selection_to_template`
- Modify: `crates/cantera-gui/src/app.rs`, `i18n.rs`, `jobs.rs` (acción, textos EN/ES y trabajo en segundo plano)
- Test: `crates/cantera-gui/src/tools.rs` (módulo `tests`)

**Interfaces:**
- Consumes: `Template::copy_region(&self, IBox, anchor) -> Template`, `EditedWorld::materialize() -> World`, exportadores `.litematic`/`.schem`, entidades de T8 (opcional: si T8 aún no está, se omiten con aviso).
- Produces: `pub fn selection_to_template(sel: Selection, world: &EditedWorld, anchor: Anchor) -> Option<Template>`, con `pub enum Anchor { MinCorner, BottomCenter, Cell(IVec3) }`; menú **Guardar selección como plantilla…** (`.litematic` / `.schem`) con selector de ancla.

- [ ] **Step 1: Tests** `selection_template_has_selection_bounds`, `anchor_bottom_center_is_inside_footprint`, `selection_outside_buildable_height_returns_none`, `template_roundtrip_through_litematic_equals_original_cells`.
- [ ] **Step 2:** Ejecutar `cargo test -p cantera-gui selection_template` → FALLA.
- [ ] **Step 3:** Implementar `selection_to_template` con `Selection::to_box`, `materialize` y `copy_region`; el guardado va por `jobs.rs` para no bloquear la UI; textos en `i18n.rs` (EN y ES).
- [ ] **Step 4:** Ejecutar → PASA; comprobar a mano con `cargo run -p cantera-gui`: seleccionar, guardar, `c.load("pieza.litematic")` y `paste_many` desde un script.
- [ ] **Step 5:** Commit `feat(gui): save the selection as a reusable template`.

---

### Tarea 10: Sincronización en vivo entre `cantera.mcp` y `cantera-gui`

**Files:**
- Create: `crates/cantera-gui/src/live.rs` (servidor local de sesión)
- Create: `crates/cantera-py/python/cantera/_live.py` (cliente)
- Modify: `crates/cantera-py/python/cantera/mcp.py` (`Session`, líneas ~139–180), `crates/cantera-py/src/gui.rs` (`_delta`), `crates/cantera-gui/src/app.rs`, `crates/cantera-gui/src/script/protocol.rs` (reutilizar el marco binario)
- Test: `crates/cantera-py/tests/test_mcp.py`, tests de `live.rs`

**Interfaces:**
- Consumes: protocolo binario de `script/protocol.rs` (`read_frame`, `write_run`), `Delta` de `cantera-world`, `EditedWorld::apply_base_delta`.
- Produces:
  - La GUI escucha en `127.0.0.1:<puerto efímero>` y escribe `~/.cantera/live.json` con `{port, token, pid}` (token aleatorio; solo bucle local).
  - Mensajes: `Hello{token}`, `Delta{...}` (agente→GUI), `UserEdits{...}` (GUI→agente, ediciones manuales como en `.edits.json`), `Bye`.
  - MCP: herramienta nueva `live_status` y `Session.build(...)` envía el `Delta` a la GUI si hay conexión; herramienta `user_edits` devuelve las ediciones manuales desde la última consulta para que el agente las respete.

- [ ] **Step 1: Tests** (`live.rs`): `rejects_connection_with_wrong_token`, `delta_from_agent_appears_in_edited_world`, `user_edit_is_reported_back_once`. (`test_mcp.py`): `test_build_without_gui_still_works` y `test_gui_closing_midsession_falls_back_to_local` (Review Focus).
- [ ] **Step 2:** Ejecutar → FALLA.
- [ ] **Step 3:** Implementar servidor en hilo propio que reenvía eventos a la UI con el `wakeup` que ya usa el pool de scripts; reutilizar `apply_base_delta`. Reconexión con tiempo de espera; ante error, el MCP sigue en modo local y lo dice en el resultado de la herramienta.
- [ ] **Step 4:** Implementar el cliente y las herramientas MCP; documentar en `AGENTS.md` el flujo Construir → Ver → Validar → Corregir con la GUI abierta.
- [ ] **Step 5:** Verificar a mano: abrir GUI, `python -m cantera.mcp`, construir desde un cliente MCP y ver la torre aparecer; pintar un bloque a mano y consultarlo con `user_edits`.
- [ ] **Step 6:** `cargo test --workspace` + `pytest` → PASA. Commit `feat: live link between the MCP server and the GUI`.

---

### Tarea 11: Voxelización con escaleras, losas, transparencias y huecos

**Files:**
- Modify: `crates/cantera-core/src/sample.rs` (guardar normal y fracción de ocupación por celda), `grid.rs`, `pipeline.rs`, `matching.rs`
- Create: `crates/cantera-core/src/slopes.rs` (decide losa/escalera por celda)
- Modify: `crates/cantera-cli/src/main.rs` (`--slopes`, `--glass-alpha <umbral>`)
- Test: `crates/cantera-core/src/slopes.rs`, `crates/cantera-core/tests/pipeline.rs`

**Interfaces:**
- Consumes: `sample_surface(mesh, dims) -> SurfaceMap`, `CellColor`, `Matcher`, texturas con alfa (hoy `alpha_cutout_discarded` en `sample.rs` solo descarta).
- Produces:
  - `CellColor` gana `pub normal: Vec3` y `pub fill: f32` (fracción 0–1 de ocupación en subceldas 2×2×2, D5/D9).
  - `pub fn choose_shape(cell: &CellColor, neighbors: &Neighbors) -> CellShape` con `CellShape::{Full, SlabBottom, SlabTop, Stairs{facing, half, shape}, Empty}`.
  - `Options.slopes: bool`, `Options.alpha_mode: AlphaMode::{Cutout, Glass}`; el cristal se elige de la paleta solo si existe un bloque translúcido del color más cercano (`stained_glass`, `glass_pane`).
  - CLI: `cantera convert modelo.glb -o m.litematic --slopes --alpha glass`.

- [ ] **Step 1: Tests** `fill_below_threshold_becomes_bottom_slab`, `diagonal_surface_becomes_stairs_facing_downhill`, `one_voxel_thick_wall_never_doubles_blocks` (Review Focus), `alpha_hole_stays_empty`, `translucent_texture_becomes_stained_glass_when_enabled`, `slopes_off_matches_current_output_byte_for_byte` (no regresión).
- [ ] **Step 2:** Ejecutar `cargo test -p cantera-core slopes` → FALLA.
- [ ] **Step 3:** Ampliar el muestreo para acumular normal media y ocupación por subcelda sin romper `merge` (asociativo/conmutativo → determinismo).
- [ ] **Step 4:** Implementar `choose_shape` (umbrales: `fill < 0.5` ⇒ losa, normal inclinada ⇒ escalera orientada al horizontal dominante) y emitir estados con `blockstate.rs`; respetar `--mc-version`.
- [ ] **Step 5:** Integrar en `pipeline.rs` y en la CLI; tests → PASA; revisión visual con `cantera-render` sobre una esfera y un tejado (`docs/media/`).
- [ ] **Step 6:** Commit `feat(convert): slabs, stairs and glass from model slopes and alpha`.

---

### Tarea 12: Más formatos y utilidades de Survival

**Files:**
- Modify: `crates/cantera-cli/src/summary.rs` y `crates/cantera-py/src/world.rs` (`materials`)
- Create: `crates/cantera-core/src/export/mcstructure.rs` y `crates/cantera-core/src/export/nbt_structure.rs`
- Modify: `crates/cantera-core/src/export/mod.rs`, `crates/cantera-cli/src/main.rs`, `crates/cantera-gui/src/jobs.rs`
- Test: `crates/cantera-core/src/export/*.rs`, `crates/cantera-py/tests/test_save.py`

**Interfaces:**
- Consumes: `World::counts() -> Vec<(BlockId, u64)>`, `write_with_entities(...)`, `World::save_parts(...)`.
- Produces:
  - `pub fn shulker_summary(counts: &[(String, u64)]) -> Vec<MaterialLine { id, count, stacks, shulkers }>` (pila = 64 o 16 o 1 según el bloque; 1 shulker = 27 pilas = 1728 bloques de pila 64); `w.materials(format="md"|"csv"|"text", stacks=True)` y `--materials <ruta.csv|.md>` en `cantera convert/run`.
  - `write_mcstructure(grid, bedrock_version, w) -> Result<()>` y `w.save("x.mcstructure")` (traduce bloques Java→Bedrock con una tabla; los que no tienen equivalente se sustituyen/avisan, nunca se escribe un ID inválido).
  - `World::save_nbt_parts(dir, tile = 48) -> Result<Vec<PathBuf>>` — estructuras `.nbt` vanilla (`structure block`) de ≤ 48×48×48, omitiendo mosaicos vacíos; nombres `nombre_x_y_z.nbt`.

- [ ] **Step 1: Tests** `shulker_summary_counts_1728_per_box`, `stack_sizes_16_for_ender_pearls_style_items_and_64_default`, `csv_has_header_and_one_line_per_block`, `markdown_table_is_valid`, `empty_world_materials_is_empty_not_error` (Review Focus), `nbt_parts_no_tile_exceeds_48`, `nbt_parts_skip_empty_tiles`, `mcstructure_unmapped_block_is_reported_not_written`.
- [ ] **Step 2:** Ejecutar → FALLA.
- [ ] **Step 3:** Implementar resumen/exportación de materiales (CSV/MD) y enlazar a CLI y Python. Commit.
- [ ] **Step 4:** Implementar `.nbt` vanilla particionado (formato `size`, `palette`, `blocks`, `DataVersion`) reutilizando la lógica de mosaicos de `save_parts`. Commit.
- [ ] **Step 5:** Implementar `.mcstructure` (NBT little-endian, `format_version`, `structure.block_indices`, paleta con `states`) con tabla de traducción en `crates/cantera-core/data/bedrock_blocks.json`. Commit.
- [ ] **Step 6:** Añadir las opciones a **Export…** en la GUI (i18n EN/ES) y tachar el ítem en el documento de pendientes.

---

## Método de ejecución (decidido)

- **T1–T4:** *native* (tareas cortas, manuales o de configuración).
- **T5–T12:** *subagent-driven* (un subagente `implementador` por tarea con revisión; `escalado` si se atora), porque cada una toca varios crates y los tests sirven de contrato.
- T4 paso 4 (pegar en Minecraft) es el único paso que solo puede hacer el usuario.

## Orden recomendado

1. **T1** (5 min) → **T2** (necesita permiso para `.jar`) → **T3 y T4** en paralelo (manuales).
2. **T5, T6, T7** (independientes entre sí; alto valor para agentes).
3. **T8** → **T9** → **T10**.
4. **T11** y **T12** al final (más grandes, menos urgentes).

## Auto-revisión

- **Cobertura:** cada `[ ]` de 1.C (3 ítems), 2.B (3), 2.C (2) y 2.D (4) tiene tarea: T3, T4, T2, T5, T6, T7, T10, T9, T11, T1 (dithering ya hecho), T8, T12.
- **Consistencia de tipos:** `Selection`/`Template`/`EditedWorld` son los existentes; `entities::*` (T8) lo consume T9; `RoofKind`/`WeatherOpts`/`RoadRules` se definen una sola vez.
- **Supuestos a confirmar antes de ejecutar:** (a) ~~generador de `block_states.json`~~ resuelto: `cantera blocks build`; (b) ~~permisos~~ concedidos por el usuario (descarga de `.jar`, push a `ci-validacion`); (c) **decidido**: `.mcstructure` apunta a Bedrock `1.21.x` estable más reciente cuyo `format_version` sea `1` y `version` `[1,21,0,0]` como mínimo; los bloques sin equivalente se reportan, no se inventan.
