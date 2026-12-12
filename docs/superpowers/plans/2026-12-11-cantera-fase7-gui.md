# Fase 7 (GUI con scripts y recarga en vivo): plan de implementación

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** que la GUI abra un `.py` de cantera, lo recargue en < 150 ms al guardarlo, guarde las ediciones a mano como una capa que sobrevive la recarga y use `World` para todo.

**Architecture:** en el motor (`cantera-world`): un `EditedWorld` (base `Arc<World>` + capa dispersa), deltas de secciones con hash xxh3 y `check()` por secciones. Un worker Python caliente de un solo uso (`cantera._worker`) ejecuta el script y manda por tubería solo las secciones que cambiaron. La GUI vigila con `notify`, aplica el delta en O(cambiado), re-malla solo esas secciones y sus vecinas, y pinta con fusión de caras, LOD y descarte por cámara.

**Tech Stack:** Rust (workspace actual, eframe 0.38 + wgpu, rayon, glam 0.29), crates nuevos `xxhash-rust` (feature `xxh3`) y `notify`; PyO3 + maturin; Python ≥ 3.9 con numpy.

**Spec:** `docs/superpowers/specs/2026-12-11-cantera-fase7-gui-design.md` (decisiones W22–W33 en `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md`). Léanse los dos antes de empezar.

## Global Constraints

- Código, mensajes de error, CLI y README en inglés; documentos de diseño en español.
- En `main`, un commit por tarea (o por paso de commit), mensajes claros, terminados en `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. No hacer push.
- Cada decisión nueva que surja al implementar se apunta en el registro (siguiente número: W34) en el mismo commit.
- Entorno: en el Bash tool, `export PATH="$HOME/.cargo/bin:/c/msys64/ucrt64/bin:$PATH"`; toolchain `stable-x86_64-pc-windows-gnu`.
- Python: el venv con maturin, pytest y numpy; reconstruir con `maturin develop --release -m crates/cantera-py/Cargo.toml` tras tocar `cantera-py`. Los tests de Rust que necesitan Python leen `CANTERA_TEST_PYTHON` y, sin ella, dicen "skipped" y pasan (patrón de `crates/cantera-cli/tests/run.rs`).
- Rango de `y` editable en la GUI: −64..=319. En `x` y `z`, sin límite.
- Chunks de la GUI = secciones de `World` (16³, clave `IVec3` = coordenada de bloque `div_euclid` 16).
- Objetivo medido: `pueblo` < 150 ms del `mtime` del archivo al cuadro; `ciudad` y `terreno` sobrecarga < 150 ms; ningún cuadro > 50 ms en el hilo de la interfaz.
- Los ids de bloque (`BlockId`) son locales a cada proceso: entre procesos solo viajan nombres (W6).
- Nada de memoria compartida, Python embebido ni intérpretes reutilizados (W28, W29).

## Review Focus

1. **Mundos con coordenadas negativas o fuera de −64..319** (un script que construye en `x = -500` o `y = -100`): se ven y se re-mallan igual; solo editar fuera de `y` −64..319 no hace nada. Test en la Tarea 9.
2. **Rutas con caracteres no ASCII o espacios** (`C:\Users\Iñaki\mis casas\casa.py`, módulos locales en esa carpeta): el worker los ejecuta y los reporta, y la GUI los vigila. Test en la Tarea 6 y en la Tarea 14.
3. **Resultado de una ejecución vieja que llega tarde** (se guarda dos veces seguidas; el primer worker manda su delta justo antes de que lo maten): nunca se aplica encima del nuevo. Test en la Tarea 15.
4. **Marco con longitud absurda o tubería cortada a mitad** (worker que muere escribiendo, basura en el fd): error claro, sin reservar memoria por la longitud anunciada y sin tocar el mundo. Test en la Tarea 13.
5. **Editores que guardan con temporales** (`casa.py~`, `.casa.py.swp`, `casa.py___jb_tmp___`, escribir+renombrar+borrar) y otros archivos que cambian en la misma carpeta: una sola recarga por guardado real y ninguna por archivos ajenos. Test en la Tarea 14.

---

## Mapa de archivos

| Archivo | Responsabilidad |
|---|---|
| `crates/cantera-world/src/edited.rs` (nuevo) | `EditedWorld`, `WorldEdit`, `WorldChange`, `WorldEditStack` |
| `crates/cantera-world/src/delta.rs` (nuevo) | `RawSection`, `Delta`, hash xxh3, `delta_since`, `apply_delta`, codificar/decodificar `Delta` y la lista `known` |
| `crates/cantera-world/src/check.rs` | `check_sections`, `check_too_new`, `check_floating`; `check()` compuesto con ellos |
| `crates/cantera-world/src/edits_file.rs` (nuevo) | Formato `*.edits.json` (leer, escribir, aplicar) |
| `crates/cantera-py/src/world.rs`, `src/lib.rs`, `src/gui.rs` (nuevo) | `World.apply_edits`, `_delta`, `_take_shown`, `save()` en modo GUI |
| `crates/cantera-py/python/cantera/_worker.py` (nuevo) | Worker caliente |
| `crates/cantera-core/src/python.rs` (nuevo) | Buscador de Python compartido (sale de `cantera-cli/src/run.rs`) |
| `crates/cantera-gui/src/view/mesher.rs`, `pick.rs` | Mallado y pick sobre secciones `IVec3`; fusión de caras; LOD |
| `crates/cantera-gui/src/view/render.rs`, shader WGSL | UV repetida, descarte por frustum, buffers reutilizados |
| `crates/cantera-gui/src/tools.rs`, `state.rs`, `app.rs`, `jobs.rs`, `project_file.rs` | Migración a `EditedWorld` e `IVec3` |
| `crates/cantera-gui/src/script/{mod,protocol,pool,watch}.rs` (nuevos) | Modo script |
| `crates/cantera-py/examples/terreno.py` (nuevo) | Terreno 2000×2000 para medir |

---

## Hito 1: motor

### Task 1: `EditedWorld` y `WorldEditStack`

**Files:**
- Create: `crates/cantera-world/src/edited.rs`
- Modify: `crates/cantera-world/src/lib.rs` (`mod edited; pub use edited::{EditedWorld, WorldEdit, WorldChange, WorldEditStack};` y `pub use cantera_core::edit::EditKind;`)
- Modify: `crates/cantera-world/src/block.rs` (centinela)
- Test: `crates/cantera-world/tests/edited.rs`

**Interfaces:**
- Consumes: `World`, `Section` (`pub(crate)`), `BlockId`, `IBox`, `cantera_core::edit::EditKind`.
- Produces:
  - `pub(crate) const NO_EDIT: BlockId = BlockId(u32::MAX)` en `block.rs`: nunca se interna ni sale del crate.
  - `#[derive(Clone)] pub struct EditedWorld { base: Arc<World>, edits: Arc<FxHashMap<IVec3, Section>> }`: la capa son secciones paletizadas donde `NO_EDIT` es "sin edición" (el aire sí es una edición); una sección de la capa que queda `Uniform(NO_EDIT)` se quita del mapa.
  - `EditedWorld::new(base: Arc<World>) -> Self`, `base(&self) -> &Arc<World>`, `base_mut(&mut self) -> &mut World` (`Arc::make_mut`), `rebase(&mut self, base: Arc<World>)`.
  - `get(&self, p: IVec3) -> BlockId`, `edit_at(&self, p: IVec3) -> Option<BlockId>`, `edit_count(&self) -> u64`.
  - `section_keys(&self) -> Vec<IVec3>` (unión de base y capa), `read_section(&self, key: IVec3, out: &mut [BlockId; 4096]) -> bool` (`false` si la sección queda toda aire).
  - `plan_set(&self, kind: EditKind, cells: &[(IVec3, BlockId)]) -> WorldEdit` (quita no-ops y duplicados, el último gana), `plan_fill(&self, kind: EditKind, region: IBox, block: BlockId) -> WorldEdit`, `plan_replace(&self, region: Option<IBox>, from: BlockId, to: BlockId) -> WorldEdit` (recorre secciones en paralelo con rayon).
  - `apply(&mut self, e: &WorldEdit)`, `revert(&mut self, e: &WorldEdit)`.
  - `edits(&self) -> Vec<(IVec3, BlockId)>` ordenado por `(y, z, x)`, `materialize(&self) -> World` (clon copy-on-write de la base + capa), `counts(&self) -> Vec<(BlockId, u64)>`.
  - `pub struct WorldEdit { pub kind: EditKind, pub changes: Vec<WorldChange> }`, `pub enum WorldChange { Cell { pos: IVec3, before: Option<BlockId>, after: BlockId }, Box { region: IBox, before: Option<BlockId>, after: BlockId } }`. `before` es el estado de la **capa** (`None` = sin edición). `plan_fill` produce `Box` por cada trozo de la región cuya capa es uniforme dentro de una sección, y `Cell` para el resto. `WorldEdit::bytes(&self) -> usize` como `Edit::bytes`.
  - `pub struct WorldEditStack` con la misma API y semántica que `cantera_core::edit::EditStack` (`new(limit_bytes)`, `push(&mut self, w: &mut EditedWorld, e) -> bool`, `push_applied`, `undo`, `redo`, `next_undo`, `next_redo`, `len`, `is_empty`, `clear`).

- [ ] **Step 1: Write the failing tests** en `tests/edited.rs`:
  - `random_edits_match_reference`: base aleatoria (semilla fija) con 3 tipos de bloque en ±40 bloques; 500 `plan_set`/`plan_fill` aleatorios aplicados a un `EditedWorld` y a un `HashMap<IVec3, BlockId>` de referencia; tras cada uno, `get` coincide en todas las celdas tocadas y en 1000 celdas al azar; después, deshacer todo con `WorldEditStack` devuelve `edit_count() == 0` y `get == base.get` en todas.
  - `air_is_an_edit`: base con piedra en `(0,0,0)`; `plan_set` a aire → `get == AIR`, `edit_at == Some(AIR)`, `edit_count == 1`.
  - `rebase_keeps_layer`: editar `(1,2,3)` a vidrio, `rebase` con otra base → `get((1,2,3)) == vidrio`; las demás celdas son las de la base nueva.
  - `materialize_matches_get`: tras ediciones aleatorias, `materialize().get(p) == ew.get(p)` para todas las celdas de `bounds()` ampliado 1.
  - `big_fill_is_cheap`: `plan_fill` de 10⁷ celdas (caja 400×250×100) sobre capa vacía → `e.bytes() < 1 << 20`, y `materialize().counts()` cuenta 10⁷ del bloque.
  - `undo_limit_drops_oldest`: `WorldEditStack::new(limit)` con ediciones que suman más que `limit` → `len()` baja y la más vieja ya no se deshace.

- [ ] **Step 2: Run** `cargo test -p cantera-world --test edited` → FAIL (no compila: `EditedWorld` no existe).

- [ ] **Step 3: Implement** `edited.rs` según Interfaces. `Section` necesita `pub(crate) fn uniform(b)` y `set`; si `Section::compact` trata `AIR` especialmente, que `NO_EDIT` no pase por esa rama (la capa no usa `World`, solo `Section`). `counts()` = conteos de la base menos lo tapado por la capa más la capa, por sección.

- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS (incluidos los tests que ya existían).

- [ ] **Step 5: Commit** `feat(world): EditedWorld edit layer with box-aware undo`.

### Task 2: deltas de secciones con hash xxh3

**Files:**
- Create: `crates/cantera-world/src/delta.rs`
- Modify: `crates/cantera-world/Cargo.toml` (`xxhash-rust = { version = "0.8", features = ["xxh3"] }`), `src/lib.rs`, `src/section.rs`, `src/world.rs`, `src/edited.rs`
- Test: `crates/cantera-world/tests/delta.rs`

**Interfaces:**
- Consumes: `World`, `Section`, `BlockId::parse`, `BlockId::name`, `EditedWorld::base_mut` (Task 1), `World::fingerprint()` (`inspect.rs`, W15).
- Produces:
  - `pub struct RawSection { pub key: IVec3, pub hash: u64, pub palette: Vec<Arc<str>>, pub bits: u8, pub data: Vec<u64> }`: sección uniforme = un nombre, `bits = 0`, `data` vacío.
  - `#[derive(Default)] pub struct Delta { pub changed: Vec<RawSection>, pub removed: Vec<IVec3> }`.
  - `pub type Known = FxHashMap<IVec3, u64>`.
  - `World::section_hashes(&self) -> Known` (rayon), `World::delta_since(&self, known: &Known) -> Delta` (rayon; manda lo que falta en `known` o tiene otro hash, y en `removed` las claves de `known` que ya no están).
  - `World::apply_delta(&mut self, d: &Delta) -> Result<Vec<IVec3>>`: primero valida y traduce **todo** (paletas a `BlockId` con `BlockId::parse`, `bits ∈ {0,1,2,4,8,16}`, `bits == 0 ⇔ palette.len() == 1`, `palette.len() <= 1 << bits`, `data.len() == 4096 * bits / 64`, índices dentro de la paleta) y solo después modifica. Devuelve las claves tocadas. En error, el mundo queda igual.
  - `pub(crate) fn Section::from_raw(palette: Vec<BlockId>, bits: u8, data: Box<[u64]>) -> Result<Section>`, `World::insert_raw_section(&mut self, key, s: Section)` (marca la sección como sucia; quita las secciones todas de aire).
  - `EditedWorld::apply_base_delta(&mut self, d: &Delta) -> Result<Vec<IVec3>>` (`base_mut` + `apply_delta`).
  - Hash: `xxh3_64` sobre, en orden: `bits` (1 byte), número de entradas de paleta (u16 LE), cada nombre con su longitud (u16 LE) y sus bytes, y las palabras de datos en LE.
  - Bytes (todo LE): `encode_delta(d: &Delta, out: &mut Vec<u8>)` / `decode_delta(b: &[u8]) -> Result<Delta>` con formato `u32 n; n × [i32 x, i32 y, i32 z, u64 hash, u8 bits, u16 npal, npal × (u16 len, utf8), u32 nwords, nwords × u64]; u32 nremoved; nremoved × [i32 x, i32 y, i32 z]`. `encode_known(k: &Known, out)` / `decode_known(b) -> Result<Known>`: `u32 n; n × [i32, i32, i32, u64]`. `decode_*` rechaza bytes de sobra o que faltan, y nunca reserva más de lo que queda por leer.

- [ ] **Step 1: Write the failing tests** en `tests/delta.rs`:
  - `roundtrip_keeps_fingerprint`: `pueblo`-like (casas aleatorias con 20 tipos), `d = w.delta_since(&Known::default())`, bytes ida y vuelta, `apply_delta` sobre `World::new()` → `fingerprint` igual al original.
  - `known_equal_means_empty`: `w.delta_since(&w.section_hashes())` → `changed` y `removed` vacíos.
  - `one_block_one_section`: cambiar un bloque → `changed.len() == 1`, con la clave de su sección.
  - `removed_section_listed`: vaciar una sección (todo aire) → su clave en `removed`.
  - `bad_delta_leaves_world_untouched`: cada uno de: `bits = 3`; `data` corto; índice fuera de la paleta; nombre de bloque desconocido; bytes truncados a la mitad → `Err`, y `fingerprint` del destino igual que antes.
  - `palette_by_name_not_id`: mundo A interna los bloques en un orden y mundo B en otro; aplicar el delta de A sobre B da la misma huella que A.
  - `decode_huge_count_is_error`: `u32 n = u32::MAX` seguido de 10 bytes → `Err` sin pánico ni reserva gigante.

- [ ] **Step 2: Run** `cargo test -p cantera-world --test delta` → FAIL (no compila).

- [ ] **Step 3: Implement** según Interfaces.

- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS.

- [ ] **Step 5: Commit** `feat(world): section deltas with xxh3 representation hashes`.

### Task 3: `check()` por secciones

**Files:**
- Modify: `crates/cantera-world/src/check.rs`
- Test: `crates/cantera-world/tests/check_incremental.rs`

**Interfaces:**
- Consumes: `World::check` actual (`Ctx`, reglas, `FLOAT_LIMIT`).
- Produces:
  - `World::check_sections(&self, keys: &[IVec3], opts: &CheckOptions) -> Vec<(IVec3, Vec<Issue>)>`: solo reglas por bloque (soporte, puertas, camas, plantas, fluidos, `Unsupported`), con las reglas construidas desde las paletas de esas secciones y sus 6 vecinas; en paralelo.
  - `World::check_too_new(&self, opts: &CheckOptions) -> Vec<Issue>`.
  - `World::check_floating(&self, region: IBox, opts: &CheckOptions, cancel: &AtomicBool) -> Option<Result<Vec<Issue>, String>>`: `None` si se canceló; `Err(nota)` si pasa de `FLOAT_LIMIT` (el texto de la nota actual).
  - `check()` queda como composición de las tres (sin cambiar su salida ni `limit`/`totals`/`notes`).

- [ ] **Step 1: Write the failing tests**:
  - `sections_union_equals_full_check`: 50 mundos aleatorios (semillas fijas) con puertas, camas, plantas, agua, antorchas → multiconjunto de `check_sections(todas) ∪ check_too_new ∪ check_floating` == `check(bounds, opts).issues` (ordenados por `(kind, pos)`; con `limit` alto).
  - `incremental_matches_full`: caché de `check_sections(todas)`; 100 veces: cambiar celdas al azar, recalcular solo las secciones tocadas y sus 6 vecinas, reemplazarlas en el caché → igual a `check_sections(todas)` recién calculado.
  - `floating_cancels`: `cancel` puesto a `true` antes de llamar → `None`.

- [ ] **Step 2: Run** `cargo test -p cantera-world --test check_incremental` → FAIL.
- [ ] **Step 3: Implement** el refactor; los tests actuales de `check` no se tocan.
- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS.
- [ ] **Step 5: Commit** `refactor(world): split check into per-section, too-new and floating passes`.

### Task 4: formato `*.edits.json`

**Files:**
- Create: `crates/cantera-world/src/edits_file.rs`
- Modify: `crates/cantera-world/Cargo.toml` (mover `serde` a dependencias normales con `derive`; añadir `serde_json = "1"`), `src/lib.rs`
- Test: `crates/cantera-world/tests/edits_file.rs`

**Interfaces:**
- Consumes: `EditedWorld::edits`, `plan_set`, `apply` (Task 1).
- Produces:
  - `pub struct EditsFile { pub mc_version: String, pub edits: Vec<EditEntry> }`, `pub enum EditEntry { Cell(IVec3, String), Box(IBox, String) }`.
  - JSON: `{"format": 1, "mc_version": "1.21.4", "edits": [[x, y, z, "minecraft:stone"], [x0, y0, z0, x1, y1, z1, "minecraft:air"], ...]}` (cajas con extremos **inclusivos**).
  - `EditsFile::read(path: &Path) -> Result<EditsFile>`, `write_atomic(&self, path: &Path) -> Result<()>` (escribe `path.tmp` y renombra).
  - `EditsFile::from_world(w: &EditedWorld, mc_version: &str) -> EditsFile`: agrupa en cajas las tiradas en `x` del mismo bloque (cajas de 1 de alto y fondo; no hace falta más).
  - `EditsFile::apply_to(&self, w: &mut EditedWorld) -> Result<Vec<String>>`: devuelve los nombres de bloque desconocidos (se saltan esas entradas, no falla).
  - `EditsFile::apply_to_world(&self, w: &mut World) -> Result<Vec<String>>`, lo mismo sobre un `World` (para Python).

- [ ] **Step 1: Write the failing tests**: `roundtrip_same_layer` (ediciones aleatorias → archivo → `EditedWorld` nuevo con la misma base → `get` igual en todas las celdas); `boxes_expand_inclusive` (`[0,0,0,1,0,0,"minecraft:stone"]` → 2 celdas); `unknown_block_reported` (`"minecraft:nope"` → `Ok(vec!["minecraft:nope"])` y el resto aplicado); `format_2_rejected` (`"format": 2` → error que dice "newer cantera").
- [ ] **Step 2: Run** `cargo test -p cantera-world --test edits_file` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-world` → PASS.
- [ ] **Step 5: Commit** `feat(world): .edits.json hand-edit layer format`.

---

## Hito 2: Python

### Task 5: `apply_edits`, `_delta`, `_take_shown` y `save()` en modo GUI

**Files:**
- Create: `crates/cantera-py/src/gui.rs`
- Modify: `crates/cantera-py/src/world.rs` (`save`, `apply_edits`), `src/lib.rs` (registrar funciones), `python/cantera/__init__.pyi`, `python/cantera/AGENTS.md`
- Test: `crates/cantera-py/tests/test_gui.py`

**Interfaces:**
- Consumes: `EditsFile` (Task 4), `World::delta_since`, `encode_delta`, `decode_known` (Task 2).
- Produces:
  - `World.apply_edits(path) -> list[str]`: aplica un `*.edits.json`, devuelve los bloques desconocidos.
  - `_cantera._delta(world: World, known: bytes) -> bytes` (libera el GIL mientras hashea).
  - `_cantera._take_shown() -> Optional[World]`: devuelve y borra el mundo registrado. Un `static SHOWN: Mutex<Option<Py<PyWorld>>>` en `gui.rs`.
  - `World.save()` sin ruta y con la variable de entorno `CANTERA_GUI=1`: registra `self` en `SHOWN` y no escribe nada (gana el último). Con ruta, o sin `CANTERA_GUI`, igual que hoy.
  - `AGENTS.md`: una sección corta "Hand edits from the GUI" con `w.apply_edits("casa.edits.json")`.

- [ ] **Step 1: Write the failing tests** (`test_gui.py`):
  - `test_apply_edits_matches_gui_layer`: escribir un `.edits.json` a mano con 3 celdas y una caja → `w.apply_edits(p) == []` y los bloques quedan puestos.
  - `test_apply_edits_unknown_block`: devuelve `["minecraft:nope"]`.
  - `test_bare_save_in_gui_mode_registers`: con `monkeypatch.setenv("CANTERA_GUI", "1")`, dos mundos, `a.save()`, `b.save()` → `_take_shown()` es `b` (misma huella), una segunda llamada da `None`, y no se creó ningún archivo en `tmp_path` (el cwd del test).
  - `test_save_with_path_still_writes_in_gui_mode`: `w.save(tmp_path / "x.litematic")` escribe el archivo y `_take_shown()` es `None`.
  - `test_delta_bytes_roundtrip`: `_delta(w, b"\0\0\0\0")` empieza por el número de secciones de `w` (u32 LE).
- [ ] **Step 2: Run** `maturin develop --release -m crates/cantera-py/Cargo.toml && pytest crates/cantera-py/tests/test_gui.py -v` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pytest crates/cantera-py/tests -q` → todo PASS.
- [ ] **Step 5: Commit** `feat(py): apply_edits, GUI-mode save and delta encoding for the worker`.

### Task 6: worker `cantera._worker`

**Files:**
- Create: `crates/cantera-py/python/cantera/_worker.py`
- Modify: `crates/cantera-py/python/cantera/_run.py` (sacar a una función compartida el recorte de marcos del runner en el traceback, si no lo está ya)
- Test: `crates/cantera-py/tests/test_worker.py` (con un ayudante `WorkerClient` en el mismo archivo que lanza `sys.executable -m cantera._worker` y habla el protocolo)

**Interfaces:**
- Consumes: `_delta`, `_take_shown` (Task 5).
- Produces: el protocolo de la sección 1.2 de la spec. Marco = `u32 LE longitud de (etiqueta + carga)` + `u8 etiqueta` + carga.
  - Worker → GUI, por el fd duplicado del stdout original:
    - `b"R"` Ready, sin carga, tras los imports de precarga.
    - `b"I"` Imports: JSON utf-8 `{"local": [rutas absolutas], "modules": [nombres]}`. `local` = `__file__` de cada módulo de `sys.modules` dentro de la carpeta del script (resuelta), más las rutas pasadas a `cantera.template(...)` y `cantera.load(...)` (el worker envuelve esas dos antes de ejecutar). `modules` = nombres de primer nivel de los demás módulos importados por el script que no sean de la biblioteca estándar (`sys.stdlib_module_names`) ni ya precargados.
    - `b"D"` Delta: `u32 LE` longitud del JSON + JSON `{"mc_version": "...", "script_ms": float}` + bytes de `_delta`.
    - `b"E"` Error: JSON `{"kind": "exception" | "syntax" | "no_world" | "many_worlds", "message": str, "traceback": str, "file": str | null, "line": int | null}`. Mensaje de `no_world`/`many_worlds`: `"end the script with w.save() to choose which world to show"`.
  - GUI → worker, por stdin: un solo marco `b"X"` Run: `u32 LE` longitud del JSON + JSON `{"script": ruta, "args": [str], "mc_version": str | null}` + bytes de `encode_known`.
  - Arranque: `proto = os.fdopen(os.dup(1), "wb", buffering=0)`, `os.dup2(2, 1)`, `sys.stdout = io.TextIOWrapper(os.fdopen(1, "wb", 0), encoding="utf-8", line_buffering=True)`; pone `CANTERA_GUI=1`; importa `cantera`, `numpy` y cada nombre de `CANTERA_PRELOAD` (separados por comas; un import que falla se ignora); manda `R`.
  - Ejecución: `sys.argv = [script, *args]`, `sys.path[0] = carpeta del script`, `CANTERA_MC_VERSION` si viene, `runpy.run_path(script, run_name="__main__")`. Mundo mostrado: `_take_shown()`; si no hay, el único `cantera.World` entre los valores de los globales devueltos; si hay 0 o varios, `E`. Manda `I` siempre (también tras un error, para vigilar lo que se llegó a importar), después `D` o `E`, y sale con código 0. Si stdin llega a EOF antes de `X`, sale con 0 sin mandar nada.

- [ ] **Step 1: Write the failing tests**:
  - `test_ready_then_delta`: script que crea `w`, pone 10 bloques y hace `w.save()` → marcos `R`, `I`, `D`; el delta trae las secciones de esos bloques; el proceso termina con 0.
  - `test_second_run_with_known_sends_only_changes`: ejecutar, guardar los hashes del delta (decodificando el formato de la Tarea 2 en Python con `struct`), cambiar un bloque del script, ejecutar con un worker nuevo y esos `known` → 1 sección en `changed`.
  - `test_prints_do_not_corrupt_protocol`: script que hace `print("x" * 100000)`, `os.write(1, b"basura")` y `sys.stdout.buffer.write(b"\xff")` → los marcos se leen bien y el stderr contiene la `x` repetida y `basura`.
  - `test_exception_reports_traceback`: `raise ValueError("boom")` en la línea 3 → `E` con `kind == "exception"`, `line == 3`, `"boom"` en `message` y ningún marco de `_worker.py` ni `runpy` en `traceback`.
  - `test_syntax_error`: `kind == "syntax"` con su línea.
  - `test_shown_world_rules`: sin `save` y un único `World` en los globales → `D`; dos `World` sin `save` → `E` con `kind == "many_worlds"`; ninguno → `no_world`.
  - `test_local_imports_reported`: carpeta `tmp_path / "mis casas ñ"` con `casa.py` que hace `from piezas import techo` y `cantera.template("torre.py")` → `I.local` contiene las rutas absolutas de `piezas.py` y `torre.py`; `numpy` no está en `local`.
  - `test_preload_env`: `CANTERA_PRELOAD="json,modulo_que_no_existe"` → llega a `R` igual.
  - `test_eof_before_run_exits`: cerrar stdin tras `R` → código 0.
- [ ] **Step 2: Run** `pytest crates/cantera-py/tests/test_worker.py -v` → FAIL.
- [ ] **Step 3: Implement** `_worker.py`.
- [ ] **Step 4: Run** `pytest crates/cantera-py/tests -q` → PASS.
- [ ] **Step 5: Commit** `feat(py): hot single-use worker for the GUI (cantera._worker)`.

### Task 7: buscador de Python compartido

**Files:**
- Create: `crates/cantera-core/src/python.rs`
- Modify: `crates/cantera-core/src/lib.rs` (`pub mod python;`), `crates/cantera-cli/src/run.rs` (usar `cantera_core::python`)
- Test: tests unitarios en `python.rs`; `crates/cantera-cli/tests/run.rs` sigue pasando

**Interfaces:**
- Produces: `pub struct Interpreter { pub program: PathBuf, pub prefix: Vec<&'static str> }` con `command(&self) -> std::process::Command`, `shown(&self) -> String`, `problem(&self) -> Option<String>`; `pub fn candidates(explicit: Option<PathBuf>) -> (Vec<Interpreter>, bool)`; `pub fn find_python(explicit: Option<PathBuf>) -> Result<Interpreter, String>` con el mismo texto de error que hoy (incluido el consejo de `--python`/`CANTERA_PYTHON`). Es mover código, no reescribirlo.

- [ ] **Step 1: Write the failing test** `explicit_missing_interpreter_explains` en `python.rs`: `find_python(Some("no-existe-python-xyz".into()))` → `Err` que contiene `"no Python interpreter can \`import cantera\`"` y `"pip install cantera-mc"`.
- [ ] **Step 2: Run** `cargo test -p cantera-core python` → FAIL.
- [ ] **Step 3: Move** el código de `run.rs` a `python.rs`; `run.rs` hace `find_python(args.python).map_err(anyhow::Error::msg)?`.
- [ ] **Step 4: Run** `cargo test -p cantera-core -p cantera-cli` → PASS.
- [ ] **Step 5: Commit** `refactor: share the Python interpreter finder between the CLI and the GUI`.

---

## Hito 3: migración de la GUI a `EditedWorld`

### Task 8: mallador y pick sobre secciones `IVec3`

**Files:**
- Modify: `crates/cantera-gui/src/view/mesher.rs`, `pick.rs`, `render.rs` (`quad_vertices` con `IVec3`), `app.rs` (llamadas), `crates/cantera-gui/Cargo.toml` (`cantera-world = { path = "../cantera-world" }`)
- Test: tests de `mesher.rs` y `pick.rs` (los actuales, adaptados, más los nuevos)

**Interfaces:**
- Consumes: nada nuevo del motor todavía (solo `IVec3`).
- Produces:
  - `pub trait Voxels { fn section_keys(&self) -> Vec<IVec3>; fn read_section(&self, key: IVec3, out: &mut [u32; 4096]) -> bool; fn block(&self, p: IVec3) -> u32; fn shape(&self, block: u32) -> &Shape { &CUBE } }`. Índice de celda dentro de la sección: `x + z*16 + y*256` (el de `Section::index`). `0` es aire.
  - `Quad.cell: IVec3`.
  - `mesh_chunk(v: &impl Voxels, key: IVec3) -> Vec<Quad>`: lee la sección con `read_section` y solo las capas de borde de sus 6 vecinas (con `block`, o una lectura de vecina si es más rápido).
  - `mesh_all(v: &(impl Voxels + Sync)) -> HashMap<IVec3, Vec<Quad>>`, `mesh_keys(v, keys: &HashSet<IVec3>) -> HashMap<IVec3, Vec<Quad>>` (rayon).
  - `dirty_chunks(cells: impl IntoIterator<Item = IVec3>) -> HashSet<IVec3>` (la sección de la celda y la vecina si toca un borde) y `with_neighbors(keys: impl IntoIterator<Item = IVec3>) -> HashSet<IVec3>` (cada clave y sus 6 vecinas).
  - `pick(v: &impl Voxels, bounds: IBox, origin: Vec3, dir: Vec3) -> Option<Hit>` con `Hit.cell: IVec3`; el rayo se recorta a `bounds` ampliada 1 bloque. `neighbor(cell: IVec3, face: u8) -> IVec3` (sin `Option`: ya no hay borde de rejilla).
  - Mientras la Tarea 9 no se haga, `impl Voxels for` el adaptador actual sobre `EditedGrid` (coordenadas `UVec3` → `IVec3` con origen 0) para que la app compile y se comporte igual.

- [ ] **Step 1: Write the failing tests**: los tests actuales de mallado y pick pasados a `IVec3`; más `negative_coords_mesh` (un `Voxels` de prueba en un `HashMap` con un bloque en `(-17, -70, -1)` → `mesh_all` da 6 caras en la clave `(-2, -5, -1)`), `section_border_faces_hidden` (dos bloques a ambos lados del borde `x = 15/16` → 10 caras, no 12) y `with_neighbors_counts` (una clave → 7).
- [ ] **Step 2: Run** `cargo test -p cantera-gui` → FAIL (no compila).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-gui` → PASS; `cargo run -p cantera-gui -- <modelo de prueba>` se ve como antes (captura de pantalla).
- [ ] **Step 5: Commit** `refactor(gui): mesh and pick over signed section keys`.

### Task 9: `Project` sobre `EditedWorld`, herramientas, proyecto formato 2 y exportación

**Files:**
- Modify: `crates/cantera-gui/src/state.rs` (`Project`), `tools.rs`, `project_file.rs`, `jobs.rs`, `app.rs`, `test_support.rs`
- Test: tests actuales de `tools.rs`, `project_file.rs`, `jobs.rs`, `state.rs` adaptados, más los nuevos

**Interfaces:**
- Consumes: `EditedWorld`, `WorldEdit`, `WorldEditStack`, `EditKind` (Task 1); `World::from_grid`; `Voxels` (Task 8).
- Produces:
  - `Project.world: Option<EditedWorld>` en lugar de `edited`/`grid`; `Project.history: WorldEditStack`. Un modelo convertido se coloca con `World::from_grid(&grid, IVec3::ZERO)`.
  - `impl Voxels for EditedWorld` (en `cantera-gui`, con un mapa `BlockId → u32` de bloque de textura que ya mantiene la tabla de bloques; el adaptador de la Tarea 8 se borra).
  - `pub const Y_MIN: i32 = -64; pub const Y_MAX: i32 = 319;` en `tools.rs`; `brush_cells(center: IVec3, brush: Brush) -> Vec<IVec3>` y `mirror_cells(cells: &[IVec3], center: Vec3, sym: Symmetry) -> Vec<IVec3>` (reflejo respecto al centro de `bounds()`); `Selection { a: IVec3, b: IVec3 }` con `min`, `max`, `len`, `cells`, sin `clamped` por tamaño (recorta solo en `y`); `fill_selection`, `replace_in_selection`, `hollow_selection` devuelven `WorldEdit` y usan `plan_fill`/`plan_replace`. Cualquier celda con `y` fuera de `Y_MIN..=Y_MAX` se descarta al planear.
  - `project_file`: `FORMAT = 2`; `source: Source` con `enum Source { Model { path, ... campos actuales }, Script { path } }`; ediciones `[[x, y, z, "id"], ...]` con `i32`. Leer formato 1 convierte las celdas `UVec3` a `IVec3` sin cambiar valores.
  - Exportar: `Job::Export { world: World, ... }` con `EditedWorld::materialize()` y el exportador en streaming de `cantera-world` (`cantera_world::export::{write_litematic, write_schem}`, `export.rs:388`).
  - Conteos: `Project.counts` desde `EditedWorld::counts()` (la base se cuenta una vez al cargar; en ediciones se suma el cambio de la capa).

- [ ] **Step 1: Write the failing tests**:
  - Todos los tests actuales de herramientas, proyecto y trabajos, pasados a `IVec3` y `EditedWorld`.
  - `place_outside_y_range_is_noop`: colocar en `y = 320` y en `y = -65` → `WorldEdit` sin cambios.
  - `script_world_below_zero_editable`: `EditedWorld` con bloques en `x = -500, y = -60` → `pick` acierta, y colocar al lado funciona.
  - `reads_format_1_project`: un `.cantera` de formato 1 guardado como fichero de prueba (creado con el código actual antes de migrar, guardado en `src/testdata/v1.cantera`) → se abre con las mismas ediciones.
  - `export_matches_materialize`: exportar a `.litematic` y releerlo con `cantera-world` → misma huella que `materialize()`.
  - `mirror_about_build_center`: simetría en `x` con `bounds` `-10..=10` refleja `x = 3` en `x = -3`.
- [ ] **Step 2: Run** `cargo test -p cantera-gui` → FAIL.
- [ ] **Step 3: Implement.** Antes de tocar `project_file.rs`, generar `src/testdata/v1.cantera` con el código de formato 1.
- [ ] **Step 4: Run** `cargo test --workspace` → PASS. Aceptación manual de la GUI v1 con un modelo convertido: abrir, colocar, quitar, pintar, relleno de selección, reemplazo, deshacer y rehacer, guardar y reabrir el proyecto, exportar `.litematic`. Capturas de pantalla.
- [ ] **Step 5: Commit** `feat(gui): migrate the document to EditedWorld (signed coords, project format 2)`.

---

## Hito 4: render de mundos grandes

### Task 10: fusión de caras con textura repetida

**Files:**
- Modify: `crates/cantera-gui/src/view/mesher.rs`, `render.rs`, el shader WGSL de la escena (el que usa `Vertex`), `atlas.rs` (rectángulo del tile)
- Test: tests de `mesher.rs`

**Interfaces:**
- Consumes: `Atlas::uv(key)`.
- Produces:
  - `Quad` gana `span: [u16; 2]` (celdas a lo largo de los dos ejes de la cara; `[1, 1]` sin fusión) y `scale: u8` (1 aquí; 2 o 4 en la Tarea 12).
  - `mesh_chunk` fusiona por capa (barrido greedy de `cantera-render`) las caras de cubo completo con el mismo bloque, la misma cara y la misma `Shape::CUBE`. Las caras de formas no cúbicas y de planos cruzados no se fusionan.
  - `Vertex { pos: [f32; 3], uv: [f32; 2], slot: [f32; 4], shade: f32, block: u32 }`: `uv` en bloques (`0..span`), `slot` = `(u0, v0, ancho, alto)` del tile en el atlas.
  - Shader: `let local = fract(in.uv); let tex = in.slot.xy + local * in.slot.zw; textureSampleGrad(t, s, tex, dpdx(in.uv) * in.slot.zw, dpdy(in.uv) * in.slot.zw)`.

- [ ] **Step 1: Write the failing tests**: `greedy_same_surface` (100 mundos aleatorios de 1 sección: el conjunto de celdas-cara cubiertas por los quads fusionados es igual al de los quads sin fusionar); `flat_floor_is_one_quad` (losa 16×1×16 de piedra → 6 quads); `different_blocks_not_merged` (tablero de ajedrez 16×1×16 de dos bloques → la cara de arriba sigue en 256 quads); `shapes_not_merged` (fila de 4 escaleras → los quads de siempre).
- [ ] **Step 2: Run** `cargo test -p cantera-gui mesher` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-gui` → PASS; captura de `pueblo` (convertido a `.litematic` con `cantera run`) de cerca y de lejos: sin costuras en los bordes de las texturas repetidas.
- [ ] **Step 5: Commit** `perf(gui): greedy-merge full-cube faces with repeating atlas UVs`.

### Task 11: descarte por cámara y buffers reutilizados

**Files:**
- Modify: `crates/cantera-gui/src/view/render.rs`, `camera.rs`
- Test: tests de `render.rs` y `camera.rs`

**Interfaces:**
- Produces:
  - `pub fn aabb_visible(view_proj: Mat4, min: Vec3, max: Vec3) -> bool` en `camera.rs` (planos de Gribb–Hartmann, conservador: nunca descarta algo visible).
  - `ChunkBuffers` guarda `min`, `max` y `capacity` (bytes); `paint` salta los chunks no visibles.
  - `pub enum Upload { Reuse, Grow(u64) }`, `pub fn plan_upload(capacity: u64, needed: u64) -> Upload` (`Grow(needed.next_power_of_two())` si no cabe); `set_chunk` usa `queue.write_buffer` con `Reuse`.

- [ ] **Step 1: Write the failing tests**: `box_in_front_visible`, `box_behind_hidden`, `box_crossing_near_plane_visible`, `huge_box_around_camera_visible`; `plan_upload(1024, 1000) == Reuse`, `plan_upload(1024, 1025) == Grow(2048)`.
- [ ] **Step 2: Run** `cargo test -p cantera-gui` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-gui` → PASS.
- [ ] **Step 5: Commit** `perf(gui): frustum-cull chunks and reuse GPU buffers`.

### Task 12: LOD lejano

**Files:**
- Modify: `crates/cantera-gui/src/view/mesher.rs`, `render.rs`, `app.rs` (elegir nivel por chunk al pintar)
- Test: tests de `mesher.rs`

**Interfaces:**
- Produces:
  - `mesh_chunk_lod(v: &impl Voxels, key: IVec3, step: u32) -> Vec<Quad>` con `step ∈ {2, 4}`: celdas de `step³`, el bloque representativo (el mismo criterio que `representative` en `crates/cantera-render/src/mesh.rs:92`, que es privada: se copia), cubos completos fusionados, `scale = step`.
  - `pub const LOD_NEAR: f32 = 192.0; pub const LOD_FAR: f32 = 384.0; pub const LOD_HYSTERESIS: f32 = 16.0;` (bloques del ojo al centro de la sección): nivel 1 por debajo de `LOD_NEAR`, 2 hasta `LOD_FAR`, 4 después; para cambiar de nivel hay que pasar el umbral por más de `LOD_HYSTERESIS`. `pub fn lod_level(current: u32, dist: f32) -> u32`.
  - El shader pinta los quads con `scale > 1` con la mip de 1 px del tile (`textureSampleLevel` con el nivel más alto), así que salen del color medio.
  - Las mallas LOD se calculan bajo demanda en segundo plano cuando un chunk cambia de nivel, y se invalidan con las mismas claves que la malla normal.

- [ ] **Step 1: Write the failing tests**: `lod_full_section_one_cube` (sección llena de piedra, `step = 4` → 6 quads); `lod_keeps_silhouette` (torre de 1×16×1 con `step = 2` → algún quad a la altura de la torre); `lod_hysteresis` (`lod_level(1, 200.0) == 1`, `lod_level(1, 209.0) == 2`, `lod_level(2, 180.0) == 2`, `lod_level(2, 175.0) == 1`).
- [ ] **Step 2: Run** `cargo test -p cantera-gui` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-gui` → PASS; con `ciudad` abierta, la cámara a 1000 bloques mantiene la interfaz fluida (anotar ms por cuadro).
- [ ] **Step 5: Commit** `perf(gui): far-chunk LOD with average texture colour`.

---

## Hito 5: modo script

### Task 13: protocolo y pool de workers

**Files:**
- Create: `crates/cantera-gui/src/script/mod.rs`, `protocol.rs`, `pool.rs`
- Modify: `crates/cantera-gui/src/lib.rs` (`pub mod script;`)
- Test: tests unitarios en `protocol.rs` y `pool.rs`; `crates/cantera-gui/tests/worker.rs` (con `CANTERA_TEST_PYTHON`)

**Interfaces:**
- Consumes: `decode_delta`, `encode_known`, `Delta`, `Known` (Task 2); `cantera_core::python::find_python` (Task 7); el protocolo de la Tarea 6.
- Produces:
  - `protocol.rs`: `pub const MAX_FRAME: u32 = 1 << 31;` `pub enum Frame { Ready, Imports { local: Vec<PathBuf>, modules: Vec<String> }, Delta { mc_version: String, script_ms: f64, delta: Delta }, Error(ScriptError) }`, `pub struct ScriptError { pub kind: String, pub message: String, pub traceback: String, pub file: Option<PathBuf>, pub line: Option<u32> }`, `pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Frame>>` (`None` en EOF limpio entre marcos; error si la longitud pasa de `MAX_FRAME` o la tubería se corta a mitad de un marco; lee la carga a trozos de como mucho 16 MiB para no reservar por la longitud anunciada), `pub fn write_run(w: &mut impl Write, script: &Path, args: &[String], mc_version: Option<&str>, known: &Known) -> io::Result<()>`.
  - `pool.rs`: `pub trait Spawner: Send { fn spawn(&mut self, preload: &[String]) -> io::Result<Box<dyn WorkerProc>>; }`, `pub trait WorkerProc: Send { fn stdin(&mut self) -> &mut dyn Write; fn take_stdout(&mut self) -> Box<dyn Read + Send>; fn take_stderr(&mut self) -> Box<dyn Read + Send>; fn kill(&mut self); fn exit_code(&mut self) -> Option<i32>; }`. `PythonSpawner { interpreter: Interpreter }` lanza `-m cantera._worker` con `CANTERA_PRELOAD`, `PYTHONUNBUFFERED=1`, `PYTHONIOENCODING=utf-8`, y en Windows `CREATE_NO_WINDOW`.
  - `pub struct Pool` con `new(spawner: Box<dyn Spawner>) -> Pool`, `run(&mut self, req: RunRequest) -> u64` (devuelve el id de la ejecución; mata la que corre, usa la de reserva o lanza una, y lanza otra de reserva), `cancel(&mut self)`, `poll(&mut self) -> Vec<PoolEvent>`, `set_preload(&mut self, modules: Vec<String>)` (afecta a la próxima reserva). `pub enum PoolEvent { Output { run: u64, line: String }, Imports { run: u64, local: Vec<PathBuf>, modules: Vec<String> }, Result { run: u64, mc_version: String, script_ms: f64, delta: Delta }, Failed { run: u64, error: ScriptError }, Crashed { run: u64, code: Option<i32>, stderr_tail: String }, SpareFailed { stderr: String } }`. Cada worker tiene hilos lectores propios (protocolo y stderr) que mandan por un `crossbeam`/`std::sync::mpsc`; `Drop` mata todos los procesos.

- [ ] **Step 1: Write the failing tests**:
  - `protocol`: ida y vuelta de cada `Frame` (escribiendo los bytes como lo haría el worker); `frame_too_long_is_error` (`u32::MAX` → `Err` sin reservar); `truncated_frame_is_error` (longitud 100 y 10 bytes, luego EOF → `Err`); `clean_eof_is_none`; `bad_delta_inside_frame_is_error`.
  - `pool` con un `FakeSpawner` en memoria: `run_uses_spare_and_spawns_new_spare` (tras `run`, el spawner se llamó 2 veces); `second_run_kills_first` (el primer `WorkerProc` recibió `kill`); `crash_reported` (el proceso falso termina sin marcos con código 3 → `Crashed { code: Some(3), .. }`); `spare_failure_reported_once` (la reserva cierra sin `R` → un `SpareFailed`, y no se relanza hasta el próximo `run`).
  - `tests/worker.rs` (con Python real): `real_worker_roundtrip` (`pueblo.py` → `Result` con secciones y luego, con los hashes, una segunda ejecución da `changed` vacío).
- [ ] **Step 2: Run** `cargo test -p cantera-gui script` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `CANTERA_TEST_PYTHON=<venv>/Scripts/python.exe cargo test -p cantera-gui` → PASS.
- [ ] **Step 5: Commit** `feat(gui): worker pool and pipe protocol for scripts`.

### Task 14: vigilancia de archivos

**Files:**
- Create: `crates/cantera-gui/src/script/watch.rs`
- Modify: `crates/cantera-gui/Cargo.toml` (`notify = "8"`)
- Test: tests en `watch.rs` (con `tempfile`)

**Interfaces:**
- Produces: `pub struct Watcher` con `new() -> Result<Watcher>`, `set_files(&mut self, files: Vec<PathBuf>)` (vigila las carpetas que los contienen, no recursivo; guarda `mtime` y el hash xxh3 de los bytes de cada archivo en ese momento), `poll(&mut self, now: Instant) -> WatchEvent`. `pub enum WatchEvent { None, Changed { at: SystemTime }, Missing(PathBuf) }`. `pub const DEBOUNCE: Duration = Duration::from_millis(20); pub const MTIME_POLL: Duration = Duration::from_secs(1);`. `Changed` solo sale si, pasado el debounce, los bytes de algún archivo vigilado difieren de los guardados; `at` es el `mtime` más reciente (el `t0` de la medición). Eventos de nombres no vigilados se ignoran.

- [ ] **Step 1: Write the failing tests**:
  - `write_triggers_once`: escribir `casa.py` 3 veces en 5 ms → un solo `Changed` tras el debounce.
  - `same_bytes_no_reload`: reescribir el mismo contenido → `None`.
  - `atomic_rename_detected`: escribir `casa.py.tmp` y renombrarlo sobre `casa.py` → `Changed`.
  - `editor_temp_files_ignored`: crear y borrar `casa.py~`, `.casa.py.swp`, `casa.py___jb_tmp___` y `otro.py` en la carpeta → `None`.
  - `local_module_change_triggers`: cambiar `piezas.py` vigilado → `Changed`.
  - `non_ascii_folder`: todo lo anterior dentro de `tmp / "mis casas ñ"` funciona (un test que repite `write_triggers_once` allí).
  - `deleted_script_reports_missing`: borrar `casa.py` → `Missing`; volver a crearlo → `Changed`.
  - `mtime_fallback`: con el watcher de `notify` desactivado por una bandera de test, un cambio se detecta en el siguiente `MTIME_POLL`.
- [ ] **Step 2: Run** `cargo test -p cantera-gui watch` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p cantera-gui watch` → PASS.
- [ ] **Step 5: Commit** `feat(gui): debounced file watching with notify and an mtime fallback`.

### Task 15: sesión de script, `check()` incremental y panel

**Files:**
- Modify: `crates/cantera-gui/src/script/mod.rs`, `app.rs` (abrir `.py`, panel, indicador, Cancelar, ajuste "Python interpreter"), `state.rs`, `settings.rs`, `startup.rs` (`cantera-gui casa.py` abre en modo script)
- Test: tests en `script/mod.rs`

**Interfaces:**
- Consumes: `Pool`, `PoolEvent` (Task 13); `Watcher` (Task 14); `EditedWorld::apply_base_delta`, `rebase` (Tasks 1–2); `EditsFile` (Task 4); `check_sections`, `check_too_new`, `check_floating` (Task 3); `mesh_keys`, `with_neighbors` (Task 8).
- Produces:
  - `pub struct ScriptSession { script: PathBuf, hashes: Known, current_run: Option<u64>, issues: FxHashMap<IVec3, Vec<Issue>>, log: VecDeque<LogLine>, stale: bool, ... }` con `LOG_LINES: usize = 10_000`.
  - `ScriptSession::on_event(&mut self, ev: PoolEvent, world: &mut EditedWorld) -> Applied`: descarta todo evento cuyo `run` no sea `current_run`; en `Result`, aplica el delta a la base (`apply_base_delta`), actualiza `hashes` (inserta los de `changed`, quita los `removed`) y devuelve `Applied::Sections(with_neighbors(tocadas))`; en `Failed`/`Crashed`, `stale = true` y no toca el mundo.
  - `ScriptSession::recheck(&mut self, world: &World, keys: &HashSet<IVec3>)` sobre `materialize()`, y un trabajo en segundo plano para `check_floating` con un `Arc<AtomicBool>` que se pone a `true` al empezar otra recarga.
  - Las ediciones a mano en modo script guardan `casa.edits.json` con `EditsFile::write_atomic` tras cada edición; al abrir el script se cargan si existen. Aviso "N edits sit on air the script removed" cuando aplica.
  - Medición: con `CANTERA_GUI_TIMING=1`, la GUI escribe en stderr `reload: {total} ms (script {script} ms, overhead {total-script} ms)`, donde total va del `at` de `Changed` al comienzo del primer `update()` después de subir los buffers de esa recarga.
  - Panel inferior plegable con tres pestañas: "Output" (líneas de stderr del script), "Errors" (traceback; clic en la línea abre nada, solo la muestra), "Checks" (avisos de `check()` con su posición; clic centra la cámara en la posición).

- [ ] **Step 1: Write the failing tests** (sin ventana, con `Pool` sobre `FakeSpawner`):
  - `stale_run_result_ignored`: `run` 1, `run` 2, llega `Result` del 1 → el mundo no cambia; llega el del 2 → se aplica.
  - `delta_remeshes_only_changed_and_neighbors`: base de 100 secciones, delta con 1 cambiada → `Applied::Sections` con 7 claves.
  - `hand_edits_survive_reload`: editar 3 celdas, aplicar un delta que cambia esas secciones → las 3 celdas siguen con la edición, y `casa.edits.json` las tiene.
  - `failed_run_keeps_last_good`: tras un `Result` bueno, un `Failed` → mismo mundo, `stale == true`, el traceback está en el log.
  - `incremental_check_matches_full`: tras 3 deltas, el caché `issues` == `check_sections(todas)` sobre `materialize()`.
  - `log_capped`: 20.000 líneas → `log.len() == LOG_LINES` y las últimas se conservan.
  - `edits_json_roundtrip_matches_python`: escribir `casa.edits.json` desde la sesión y, con `CANTERA_TEST_PYTHON`, ejecutar `cantera run` del script con `w.apply_edits(...)` → misma huella que `materialize()` exportado (se salta sin Python).
- [ ] **Step 2: Run** `cargo test -p cantera-gui script` → FAIL.
- [ ] **Step 3: Implement** la sesión y el panel.
- [ ] **Step 4: Run** `cargo test --workspace` → PASS; a mano: `cantera-gui crates/cantera-py/examples/pueblo.py`, cambiar una línea en el editor y guardar → se actualiza; romper el script → error en el panel y lo último bueno en pantalla; arreglarlo → vuelve.
- [ ] **Step 5: Commit** `feat(gui): script mode with live reload, edit layer and incremental checks`.

---

## Hito 6: cierre

### Task 16: ejemplo de terreno, mediciones y documentación

**Files:**
- Create: `crates/cantera-py/examples/terreno.py`
- Modify: `crates/cantera-py/examples/README.md`, `crates/cantera-py/tests/test_examples.py` (que corra `terreno.py` con un tamaño pequeño por argumento), `docs/superpowers/specs/2026-12-11-cantera-world-arquitectura-y-decisiones.md` (W5, mapa de crates, "Verificación del criterio de la fase 7"), `CHANGELOG.md` (línea 43 y entrada de la fase 7), `docs/superpowers/specs/2026-12-11-cantera-python-roadmap.md` (fase 7 hecha), `docs/superpowers/specs/2026-12-11-cantera-fase7-gui-design.md` (tabla de estado)

- [ ] **Step 1:** `terreno.py`: alturas 2000×2000 con `cantera.noise` (mismo API que `test_terrain.py`), capas hierba/tierra/piedra y agua al nivel del mar; `sys.argv[1]` opcional = lado (2000 por defecto). Termina con `w.save()`.
- [ ] **Step 2: Run** `pytest crates/cantera-py/tests/test_examples.py -q` → PASS.
- [ ] **Step 3: Medir** con `CANTERA_GUI_TIMING=1 cargo run --release -p cantera-gui -- <script>`: para `pueblo`, `ciudad` y `terreno`, 5 guardados que cambian una línea; apuntar la mediana del total y de la sobrecarga, y la primera carga completa. Criterios: `pueblo` total < 150 ms; `ciudad` y `terreno` sobrecarga < 150 ms; ningún cuadro > 50 ms (con el contador de ms por cuadro de la GUI). Si alguno falla, parar aquí y reportarlo con los números (no ajustar el criterio).
- [ ] **Step 4:** Repetir a mano los criterios 4 y 5 de la spec (3 retoques que sobreviven; modelo convertido igual que antes).
- [ ] **Step 5: Documentar**: corregir W5 y la línea del `CHANGELOG` (la GUI tiene su mallador propio, W22); añadir "Verificación del criterio de la fase 7" con la tabla de mediciones; marcar la fase 7 como hecha en la hoja de ruta y la tabla de estado de la spec.
- [ ] **Step 6: Commit** `docs(fase 7): terrain example, measured reload times and phase close`.
