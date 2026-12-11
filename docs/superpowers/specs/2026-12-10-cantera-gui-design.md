# cantera GUI — Diseño

> Estado: **implementado y aceptado** (tareas 1–17 del plan; aceptación automática y dentro del juego hecha el 2026-12-10). (`docs/superpowers/plans/2026-12-10-cantera-gui.md`). G9–G18 se decidieron al escribir el plan.
> Fecha: 2026-12-10. Continúa el diseño de la v1 (`2026-12-10-cantera-design.md`), que dejó la GUI "para después reutilizando la misma librería".
> Origen: la petición de "iniciar la interfaz gráfica" llegó por otra sesión de Claude; Ian la confirmó y respondió las preguntas de diseño de abajo.

## Objetivo

Una aplicación de escritorio, `cantera-gui`, para **previsualizar el resultado en 3D, ajustarlo y editarlo antes de exportar**. Lo que la CLI no puede hacer: ver cómo queda el modelo en bloques (con las texturas reales del juego), mover un control y ver el cambio, cambiar bloques concretos y exportar el resultado final como `.schem` o `.litematic`.

Público: constructores de Minecraft que no usan terminal (el mismo de la v1).

**Criterio de éxito:** abrir un `.glb`/`.obj`/`.stl`, ver en pocos segundos una vista previa 3D con texturas del juego, cambiar tamaño/paleta/relleno y verla actualizarse sin congelar la ventana, sustituir y editar bloques con deshacer/rehacer, y exportar un archivo que carga en WorldEdit y Litematica **exactamente igual a lo que se veía**.

## Qué decidió Ian (resumen de la conversación)

| Pregunta | Respuesta |
|---|---|
| Propósito principal | Previsualizar e iterar |
| Plataforma | Escritorio nativo (egui), no web |
| Fidelidad de la vista previa | Texturas reales del juego, leídas del `.jar`/resource pack del usuario en tiempo de ejecución |
| Edición | Parámetros **+** sustituir bloques **+** edición bloque a bloque (las tres) |
| Alcance del spec | Las tres capas en **un solo spec** (en vez de tres specs por fases) |

## Registro de decisiones

| # | Decisión | Elegido | Alternativas descartadas | Motivo |
|---|---|---|---|---|
| G1 | Tecnología | Crate nuevo `cantera-gui` (binario `cantera-gui`): `eframe`/`egui` con backend `wgpu`; el visor 3D es un `egui_wgpu` paint callback propio | Web/WASM; Tauri/webview; Bevy | Reutiliza `cantera-core` tal cual (rayon, memoria, archivos) sin portar nada; un solo lenguaje; egui da paneles y widgets inmediatos |
| G2 | Texturas del juego | Se leen en ejecución de los `.jar` y resource packs que el usuario configura; nunca se incluyen en el repo ni se redistribuyen | Incluir texturas; solo colores planos | Respeta D4 de la v1 (ningún dato de Mojang en el repo) y da fidelidad real |
| G3 | Sin `.jar` configurado | La vista previa usa cubos de **color plano** (el RGB de la tabla incluida) y la app sigue funcionando entera | Exigir el `.jar` para abrir la app | La app no debe quedar inservible en una máquina sin Minecraft; es el mismo dato que ya empareja los colores. *(Suposición mía, no preguntada: corrígela si no te gusta.)* |
| G4 | Alcance | Parámetros + sustitución de bloques + edición bloque a bloque en un solo spec; el **orden de implementación** son hitos (ver "Hitos") | Tres specs separados | Decisión de Ian. Los hitos conservan la posibilidad de entregar en capas |
| G5 | Lógica fuera de la UI | Todo lo que no es dibujar vive en funciones sin egui y con tests: pipeline por etapas, texturas, ediciones/deshacer en `cantera-core`; mallado, picking y orquestación de trabajos en módulos puros de `cantera-gui` | Meter la lógica en los callbacks de egui | Se puede probar sin GPU (D18 TDD) y otra interfaz futura la reutiliza |
| G6 | Una sola ruta de conversión | `convert()` pasa a construirse sobre el nuevo `Pipeline` por etapas; la CLI no cambia de comportamiento | Duplicar el pipeline para la GUI | Un único camino de código; los tests actuales de CLI y de integración protegen el refactor |
| G7 | Ediciones sobre el resultado | Capa de ediciones **sobre** una rejilla base inmutable; deshacer/rehacer por pila de ediciones | Mutar la rejilla en sitio sin historial | Cambiar un parámetro recalcula la base sin perder las ediciones que siguen siendo válidas |
| G8 | Idioma | Interfaz en inglés (como la CLI, D8); preparada para traducir después | Español | Coherencia con el resto del proyecto |
| G9 | Cómo se expresa "Exclude" | Campo nuevo `GridParams.exclude: BTreeSet<String>` (ids completos) que se resta de la paleta construida; si queda vacía → `EmptyPalette` | Meterlo en `PaletteSource` | `PaletteSource` solo dice de dónde sale la paleta (preset o `.txt`); excluir es independiente del origen. *(Decidido al escribir el plan.)* |
| G10 | Validar antes de cargar | `GridParams::resolve(report) -> Resolved` (versión, tabla, paleta) + `match_grid(&Sampled, &Resolved, report)`; `Pipeline::grid` = ambos. `convert()` llama a `resolve` antes de `Pipeline::open`. Escribir el archivo pasa a `export::write_file(grid, mc, path)`, compartido con la GUI | `grid()` que resuelve por dentro siempre | La CLI hoy rechaza una versión desconocida **antes** de cargar el modelo (hay un test); resolver dos veces duplicaría los avisos de filtrado por versión |
| G11 | Muestreo cancelable sin romper llamadas | `sample_surface_with(mesh, dims, report) -> Result<SurfaceMap>` (rayon `try_fold`, consulta cada 4096 triángulos); `sample_surface` queda como envoltorio. `Mesh` pasa a ser `Clone` (la caché guarda la malla original y normaliza una copia). `Sampled` guarda sus avisos (`ExceedsWorldHeight`) | Cambiar la firma de `sample_surface` en ~10 tests | Menos cambios; con la caché, un cambio solo de rejilla seguiría mostrando los avisos del muestreo |
| G12 | Identidad de los bloques editados | `EditedGrid` lleva su propia tabla de nombres solo-añadir (`BlockRef = u32`, 0 = aire) y la superposición guarda `pos → BlockRef`; `CellChange.before: Option<BlockRef>` con `None` = "se veía la base" | Guardar índices `u16` de la paleta de la base; guardar `String` por celda | Los índices de la base cambian al reemparejar; deshacer una edición tras cambiar la paleta debe mostrar la **nueva** base. Los `BlockRef` estables también sirven de índice para el visor |
| G13 | Qué texturas se cargan y con qué prioridad | Un trabajo en segundo plano carga las caras de **todos** los bloques de la tabla una vez por configuración de jars/packs; prioridad: packs (el último gana), luego jars del más nuevo (`world_version`) al más viejo | Cargar bajo demanda por bloque; orden de la lista de jars | ~1000 texturas de 16² son pocos MB y el atlas no se rehace al colocar bloques nuevos; "el más nuevo gana" es lo que usa `colors build` para los colores |
| G14 | Superar el tope de caras | Al llegar a 12 M caras se dejan de subir chunks y una franja dice "Preview limited…; lower the size to see everything. Export is unaffected." | Color plano en chunks lejanos | Mucho más simple y el caso es raro; el tope se calibrará con los modelos reales (riesgo 2) |
| G15 | Confirmar sobrescritura al exportar | La hace el diálogo nativo de guardado (`rfd`), que ya pregunta en Windows, macOS y Linux | Diálogo propio además del nativo | Evita preguntar dos veces |
| G16 | Textos compartidos CLI/GUI | `impl Display for Warning` (los textos actuales de la CLI, idénticos) y `format_count` pasan a `cantera-core::report` | Copiarlos en la GUI | Un solo texto por aviso; los tests de la CLI prueban que no cambia |
| G17 | Sombreado y resaltado | Factor por cara: +Y 1.0, −Y 0.5, ±X 0.8, ±Z 0.6; resaltar un bloque = uniforme `highlight` que mezcla 50 % con amarillo; el contorno de la celda bajo el cursor se dibuja con el `Painter` de egui | Iluminación por normal con luz direccional; contorno en el shader | Parecido al juego, sin texturas de normales ni más pases |
| G18 | Packs de alta resolución | Casilla del atlas = ancho de textura más común; se divide entre 2 hasta que el atlas quepa en 8192 px | Casilla fija de 16 | Respeta packs de 32/64 px cuando caben y nunca supera el límite de textura de wgpu (riesgo 3) |
| G19 | Versiones y API de la GUI (hito 0) | `eframe` 0.38 (`wgpu`, `persistence`, sin `glow`), usando `eframe::egui_wgpu`/`eframe::wgpu` re-exportados en vez de depender de `egui-wgpu` aparte; `rfd` 0.18 (Linux por `xdg-portal`, sin GTK). En 0.38 `App::ui(&mut Ui, ..)` sustituye a `update(ctx)` y los paneles reciben `&mut Ui`. Compila y abre la ventana con `stable-x86_64-pc-windows-gnu` (comprobado con captura) | MSVC; `egui-wgpu` como dependencia propia | El riesgo 1 queda descartado; una sola versión de wgpu evita desajustes. Los ajustes se guardan con el almacenamiento de eframe (RON, no JSON) |
| G20 | Estructura del crate | `cantera-gui` es librería (`cantera_gui`) + binario fino; los módulos puros son públicos | Todo en el binario | `clippy -D warnings` marcaría como muertos los módulos que la app aún no usaba; además los tests corren sobre la librería |
| G21 | Acciones de Materials | Al pulsar una fila se selecciona el bloque (y pasa a ser el bloque activo de Place/Paint); Replace…/Exclude/Highlight aparecen para la selección | Tres botones en cada fila | No cabían en el panel; un clic más a cambio de una lista legible |
| G22 | Ventana y argumentos | Arranca maximizada; `cantera-gui <modelo>` abre ese archivo al iniciar | Tamaño fijo 1280×800 | 1280×800 lógicos no caben en una pantalla de portátil al 150 %; el argumento permite "Abrir con…" |
| G23 | Símbolos de la interfaz | Texto ("Dismiss", "N warnings", nombres de herramientas) en vez de ✖ ⚠ 🖌 💧 | Iconos Unicode | Las fuentes por defecto de egui no los tienen (salían como cuadros) |
| G24 | `palette_ids` y `next_undo/next_redo` | `Converted` lleva los ids de la paleta resuelta; `EditStack` expone la próxima edición a deshacer/rehacer | Recalcular en la GUI | Hacen falta para el aviso "edited block … not in the current palette" y para remallar solo las celdas afectadas al deshacer |

## 1. Arquitectura

```
cantera/
├── crates/
│   ├── cantera-core/        # + pipeline.rs, textures.rs (+ assets.rs), edit.rs; trait Report con cancelación
│   ├── cantera-cli/         # sin cambios de comportamiento
│   └── cantera-gui/         # NUEVO
│       └── src/
│           ├── main.rs        # eframe::run_native, ventana, ajustes persistidos
│           ├── app.rs         # estado de la app + paneles egui (sin lógica de dominio)
│           ├── jobs.rs        # hilo(s) de trabajo, generaciones, cancelación, debounce
│           ├── state.rs       # Project: parámetros, rejilla base, ediciones, undo/redo
│           ├── settings.rs    # rutas de jar/packs/tabla, detección de .minecraft
│           ├── view/
│           │   ├── camera.rs  # órbita, encuadre
│           │   ├── mesher.rs  # rejilla → caras visibles por chunk (puro, testeable)
│           │   ├── atlas.rs   # texturas → atlas con relleno anti-sangrado
│           │   ├── pick.rs    # rayo → voxel y cara (DDA, puro)
│           │   └── render.rs  # wgpu: pipeline, buffers por chunk, callback
│           └── tools.rs       # herramientas de edición (colocar, quitar, reemplazar, cuentagotas)
```

Regla (continuación de la v1): `cantera-core` sigue sin saber nada de ventanas ni de terminal. La GUI implementa `Report`, igual que la CLI.

### Cambios en `cantera-core`

**a) Pipeline por etapas con caché (`pipeline.rs`).** Hoy `convert()` hace todo de una vez. Para que mover un control no repita el trabajo caro:

```rust
pub struct ModelParams { pub size: SizeSpec, pub up: Option<Up> }          // clave de muestreo
pub struct GridParams {                                                     // clave de emparejado
    pub fill: FillMode, pub interior: Option<String>, pub palette: PaletteSource,
    pub block: Option<String>, pub mc_version: Option<String>, pub colors: Option<PathBuf>,
}
pub struct Pipeline { /* malla cargada + última etapa de muestreo en caché */ }
impl Pipeline {
    pub fn open(path: &Path, report: &dyn Report) -> Result<Self>;                       // Load (una vez por archivo)
    pub fn sample(&mut self, p: &ModelParams, report: &dyn Report) -> Result<Arc<Sampled>>; // Normalize + Sample, en caché por `p`
    pub fn grid(&self, s: &Sampled, g: &GridParams, report: &dyn Report) -> Result<BlockGrid>; // Fill + Match
}
```

Qué se recalcula al mover cada control: `size/height/scale/up` → muestreo + rejilla; `fill/interior/paleta/bloque/versión/tabla` → solo la rejilla (barato); abrir otro archivo → todo. `convert()` se reescribe encima (G6).

**b) Cancelación.** `Report` gana `fn is_cancelled(&self) -> bool { false }` (método con implementación por defecto: la CLI no cambia). `sample_surface` y `build_grid` la consultan cada cierto número de triángulos/celdas y devuelven el nuevo `CanteraError::Cancelled`. Así una conversión obsoleta (el usuario ya movió el control otra vez) se corta en milisegundos.

**c) Texturas del juego (`textures.rs`, `assets.rs`).** Se extrae de `colorgen.rs` lo que ya resuelve capas (jar + packs), blockstates, cadena de modelos padre y variables de textura, y se comparte:

```rust
pub struct TextureLibrary { /* capas jar + resource packs, caché */ }
impl TextureLibrary {
    pub fn open(jars: &[PathBuf], packs: &[PathBuf]) -> Result<Self>;
    /// Seis caras en orden +X, -X, +Y, -Y, +Z, -Z, RGBA8 (primer fotograma si está animada).
    pub fn faces(&mut self, block_id: &str) -> Option<BlockFaces>;
}
```

`colors build` usa el mismo resolvedor (un solo código para "qué textura tiene cada cara"), de modo que **lo que se ve en la vista previa es lo que se usó para elegir el color**.

**d) Ediciones (`edit.rs`).** Tipos puros, sin UI:

```rust
pub enum Edit {
    Set(Vec<CellChange>),                     // colocar/quitar/pintar: (posición, antes, después)
    Replace { from: String, to: String },     // sustituir un bloque en todo el modelo (se guarda como cambios explícitos)
}
pub struct EditStack { /* deshacer/rehacer, límite de memoria */ }
pub struct EditedGrid { /* Arc<BlockGrid> base + superposición dispersa */ }
impl EditedGrid { pub fn apply(&mut self, e: Edit); pub fn materialize(&self) -> BlockGrid; /* para exportar y contar */ }
```

`write_schem`/`write_litematic` ya reciben un `BlockGrid`: exportar lo editado no necesita tocar los exportadores.

## 2. Estado y flujo de datos

```
abrir modelo ──▶ Pipeline::open ──▶ [cambia ModelParams] ──▶ sample (caché) ─┐
                                    [cambia GridParams]  ──────────────────────┴─▶ grid ──▶ base: Arc<BlockGrid>
                                                                                             │
                          ediciones del usuario (pila undo/redo) ──▶ EditedGrid = base + superposición
                                                                                             │
                                              ┌──────────────────────────────┬────────────────┤
                                              ▼                              ▼                ▼
                                   mallado por chunks → GPU       lista de materiales    exportar (.schem/.litematic)
```

**Reglas de las ediciones frente a los parámetros** (G7):

- Cambiar solo **paleta, relleno, versión, bloque forzado o tabla de colores** recalcula la base y **mantiene** las ediciones: están guardadas por posición y la rejilla conserva sus dimensiones. Los bloques editados que ya no existan en la paleta o en la versión se conservan tal cual, con aviso en la lista de avisos.
- Cambiar **tamaño, escala, eje o archivo** cambia la geometría: se pide confirmación ("Changing the size discards N edits") y, si se acepta, se descartan las ediciones y su historial.
- **Sustituir un bloque** (A → B) añade cambios explícitos para todas las celdas que hoy muestran A. Es deshacible y no depende de recálculos posteriores. **Excluir un bloque de la paleta** es otra cosa: cambia `GridParams.palette` y reempareja esa superficie con el siguiente bloque más cercano (no es una edición).
- La pila de deshacer se limita por memoria (por defecto 256 MB); al llegar al límite se descartan las ediciones más antiguas del historial (no del resultado) con aviso.

### Trabajos en segundo plano (`jobs.rs`)

- La UI nunca bloquea. Cada cambio de parámetro lanza un trabajo con un número de **generación**; solo se aplica el resultado de la última generación. Los trabajos obsoletos se cancelan con `Report::is_cancelled`.
- Los controles con deslizador esperan ~200 ms sin cambios antes de lanzar el trabajo (debounce); los desplegables y casillas lanzan al instante.
- La barra de progreso reutiliza `Report::progress` por etapa, igual que la CLI.
- Un trabajo que falla (modelo ilegible, `TooLarge`, bloque desconocido…) deja la última rejilla válida en pantalla y muestra el error en una franja; no se pierde el trabajo hecho.

## 3. Interfaz

```
┌ File  Edit  View  Help ───────────────────────────────────────────────────────┐
│ ┌─ Conversion ──────┐ ┌─ 3D viewport ───────────────────┐ ┌─ Materials ─────┐ │
│ │ Model: house.glb  │ │                                 │ │ [tex] cut_cop… 2015 │
│ │ Size/Height/Scale │ │   vista previa con texturas     │ │ [tex] white_w… 812  │
│ │ Up axis           │ │   órbita · zoom · encuadre      │ │  (stacks), buscar   │
│ │ Fill / Interior   │ │                                 │ │ acciones por bloque │
│ │ Palette           │ │  herramientas: ▢ ✚ ✖ 🖌 💧      │ │ Replace… Exclude    │
│ │ Block (forzar)    │ │                                 │ │ Copy list           │
│ │ MC version        │ └─────────────────────────────────┘ └─────────────────┘ │
│ └───────────────────┘                                                         │
│ status: 33x30x28 · 4912 blocks · [progress] · ⚠ 2 warnings · Export…          │
└───────────────────────────────────────────────────────────────────────────────┘
```

- **Panel izquierdo (Conversion):** los mismos controles que `cantera convert`, con los mismos nombres y valores por defecto: tamaño / altura / escala (excluyentes), eje, relleno, bloque interior, paleta (preset o archivo `.txt`), bloque forzado, versión de Minecraft, tabla de colores.
- **Visor central:** cámara orbital (arrastrar = girar, rueda = zoom, botón central/derecho = desplazar, tecla `F` = encuadrar). Cada cara se dibuja con su textura real, sombreado direccional simple por normal; sin transparencias (la tabla solo tiene cubos opacos).
- **Panel derecho (Materials):** bloque, miniatura con su textura, cantidad y stacks (mismo formato que la CLI). Acciones: **Replace…** (elegir bloque destino), **Exclude** (quitar de la paleta y reemparejar), **Highlight** (resalta en el visor dónde está), **Copy list** al portapapeles.
- **Herramientas de edición (barra del visor):** *Select/orbit* (por defecto), *Place* (coloca el bloque activo en la cara apuntada), *Remove*, *Paint* (cambia el bloque apuntado por el activo) y *Eyedropper* (toma el bloque apuntado como activo). Bloque activo elegible desde la lista de materiales o un buscador de bloques de la tabla.
- **Atajos:** `Ctrl+O` abrir, `Ctrl+E` exportar, `Ctrl+Z`/`Ctrl+Y` deshacer/rehacer, `F` encuadrar, `1`–`4` herramientas.
- **Barra inferior:** dimensiones, total de bloques, progreso, contador de avisos (despliega la lista con los mismos `Warning` de la CLI, en inglés) y botón **Export…**.
- **Abrir:** menú, `Ctrl+O` o arrastrar un archivo a la ventana.
- **Exportar:** diálogo nativo de guardado (`rfd`); el formato sale de la extensión (`.schem` / `.litematic`), con confirmación si el archivo existe (equivalente de `--force`). Exporta la rejilla **editada**.
- **Cerrar con ediciones sin exportar:** pide confirmación.

### Ajustes (`settings.rs`)

Se guardan con el almacenamiento de `eframe` (JSON en el directorio de datos del usuario). Contienen: `.jar` de texturas (uno o varios), resource packs (orden = prioridad), tabla de colores alternativa, última carpeta usada y el último conjunto de parámetros.

- **Autodetección:** al primer arranque busca la carpeta `.minecraft` (`%APPDATA%\.minecraft`, `~/Library/Application Support/minecraft`, `~/.minecraft`) y ofrece los `.jar` que encuentre en `versions/`. Si el `.jar` vanilla no existe (como pasa con los perfiles de Fabric, cuyo `.jar` fusionado también sirve), lo indica y deja elegir a mano.
- **Sin `.jar`:** se aplica G3 (cubos de color plano) y se muestra un aviso discreto con un botón para configurarlo.
- **Tabla de colores:** por defecto la incluida; un botón "Generate from my jars…" ejecuta `colors build` en segundo plano con los jars y packs configurados y guarda el JSON (mismo código que la CLI).

## 4. Vista previa 3D

- **Datos:** la rejilla (hasta 2²⁸ celdas) se divide en **chunks de 16³**. Por chunk se generan solo las caras visibles (celda no vacía con vecino de aire o borde). Las cuadrículas enormes son casi siempre huecas, así que el número de caras es del orden de la superficie, no del volumen.
- **Texturas:** un **atlas** con una casilla de 16×16 por textura única (deduplicada entre bloques); muestreo *nearest* y borde duplicado de 1 px para evitar sangrado. Las casillas de otros tamaños (packs de alta resolución) se reescalan al tamaño de la casilla más común. Si un bloque no tiene textura resoluble, se rellena con su color de la tabla.
- **Edición incremental:** una edición solo vuelve a mallar los chunks tocados y sus vecinos de borde; mover un control completo reconstruye todo en segundo plano y se intercambia al terminar (sin parpadeo).
- **Límite de seguridad:** si el número de caras visibles supera un tope (por defecto 12 millones), la vista previa avisa y reduce a color plano por chunk lejano o sugiere bajar el tamaño; la exportación no se ve afectada.
- **Picking:** rayo desde la cámara recorriendo la rejilla (DDA) en CPU, devolviendo celda y cara; también resalta la celda bajo el cursor.
- **Orientación de bloques:** los troncos se muestran con el estado por defecto (`axis=y`), igual que se exportan (D14 de la v1); lo que se ve es lo que se obtiene en el juego.
- **Rotaciones aleatorias de textura** de los blockstates (p. ej. piedra) se ignoran: no afectan al color y no se exportan.

## 5. Errores y límites

- Los errores de `CanteraError` se muestran en una franja no modal con el mensaje existente (ya está en inglés y sugiere la acción, p. ej. "lower --size" se adapta a "lower the size").
- `TooLarge`: la rejilla anterior se mantiene; la franja explica el límite.
- `Cancelled` no se muestra: es una conversión sustituida.
- Rutas de jar/packs inválidas: error en Ajustes con el mismo texto que `ColorTable(..)`; la app cae a color plano.
- Falta de GPU compatible con wgpu: pantalla de error clara con el motivo y la sugerencia de usar la CLI.

## 6. Pruebas (TDD, D18)

| Módulo | Qué se prueba |
|---|---|
| `pipeline` | `Pipeline::sample` con los mismos `ModelParams` reutiliza la caché (mismo `Arc`); cambiar `GridParams` no vuelve a muestrear; `convert()` produce exactamente el mismo archivo que antes del refactor (los tests de integración y de CLI existentes siguen pasando) |
| cancelación | `Report` que pide cancelar durante el muestreo y durante `build_grid` → `Err(Cancelled)` y devuelve rápido en una malla grande |
| `textures` | Jar falso generado en el test: `cube_all`, columna (extremos y laterales en las caras correctas), `cube_bottom_top`, animada (primer fotograma), resource pack que sobrescribe, bloque inexistente → `None`; **las mismas fixtures** que ya usa `colorgen`, para garantizar que el color medio coincide con `colors build` |
| `edit` | Colocar/quitar/pintar/sustituir; deshacer y rehacer devuelven exactamente la rejilla anterior; límite de memoria descarta lo más antiguo; `materialize()` es equivalente a aplicar las ediciones en orden; `Replace` solo toca celdas del bloque origen |
| `state` | Cambiar paleta conserva ediciones; cambiar tamaño pide confirmación y las descarta; una generación obsoleta no pisa a la última |
| `mesher` | Cubo 10³ → solo caras exteriores; sin caras entre bloques adyacentes; esquina y borde del chunk correctos; una edición solo marca los chunks afectados como sucios |
| `atlas` | Deduplicación de texturas; relleno de borde; tamaños mixtos |
| `pick` | Rayos que aciertan, fallan y rozan bordes; devuelve la cara correcta; origen dentro de la rejilla |
| `jobs` | Solo se aplica la última generación; el debounce agrupa cambios |
| GPU / render | No se prueba con tests automáticos de píxeles; se valida en la aceptación manual (abajo) |
| Export | Exportar una rejilla editada → releer con el lector de los tests existentes → coincide con `materialize()` |

CI: la GUI entra en el mismo `fmt` + `clippy -D warnings` + `test` en Windows, macOS y Linux. En Linux se instalan las bibliotecas de sistema que `winit`/`wgpu` necesitan para compilar.

## 7. Hitos (orden de implementación para el plan)

Cada hito deja algo utilizable y probado; el plan de implementación seguirá este orden.

0. **Prueba de viabilidad de compilación:** `eframe` + `wgpu` compilan y abren una ventana con el toolchain `x86_64-pc-windows-gnu` de esta máquina (D19) y en CI en los tres sistemas. Si falla en GNU, se documenta y se decide (instalar MSVC con permisos o compilar la GUI solo con MSVC).
1. **Núcleo:** `Pipeline`, cancelación, `TextureLibrary`/`assets.rs` (refactor de `colorgen`), `edit.rs`. Sin GUI; la CLI y todos los tests actuales siguen en verde.
2. **Visor + parámetros + exportar:** ventana, carga de archivos, panel de conversión, trabajos en segundo plano, mallado por chunks, atlas con texturas reales (o color plano), cámara, lista de materiales de solo lectura, avisos, exportar.
3. **Materiales y sustitución:** Replace, Exclude, Highlight, Copy list, con deshacer.
4. **Edición bloque a bloque:** picking, herramientas Place/Remove/Paint/Eyedropper, remallado incremental, deshacer/rehacer completo, confirmaciones al cambiar la geometría.
5. **Ajustes y pulido:** autodetección de `.minecraft`, "Generate from my jars…", atajos, confirmación al cerrar.

## Aceptación GUI

Estado a 2026-12-10: **hecha**, automática, en la app y dentro de Minecraft 1.21.11 (perfil Fabric de Ian, con su permiso; se instaló WorldEdit 7.4.2 para Fabric desde Modrinth, sha512 verificado, en `.minecraft/mods`).

### Verificación automática (hecha)

- `cargo fmt --check`, `clippy --workspace --all-targets -D warnings` y `cargo test --workspace` en verde: core 141 + 11 de integración, CLI 15 (sin tocar: `convert` no cambió), GUI 57.
- La app real, manejada con clics y teclas por script y comprobada con capturas (pantalla al 150 %), con `local/demo/house.obj`:
  - vista previa en unos segundos; arrastrar el tamaño (64 → 55) y cambiar la paleta a `wool` reconvierte sin congelar la ventana;
  - bloque forzado `nope` → franja roja "unknown block: minecraft:nope" y la vista anterior se mantiene;
  - Replace `chiseled_copper` → `gold_block` y `Ctrl+Z` lo deshace; Highlight tiñe el bloque;
  - Place/Remove con las teclas 1/2, contorno bajo el cursor; cambiar el tamaño con ediciones pide "Changing the size discards 2 edits";
  - primer arranque: detecta 3 `.jar` en `%APPDATA%\.minecraft` (incluidos los fusionados de Fabric) y con "Use selected" carga las texturas reales;
  - `Alt+F4` con ediciones sin exportar pide confirmación.
- **Exportar lo editado** (la parte comprobable sin el juego): en la GUI se quitan 2 bloques y se pone 1, y se exporta con `Ctrl+E` por el diálogo nativo a `.schem` y `.litematic` (`local/gui-accept/`, no versionado). Un lector NBT **independiente** (Python, sin `fastnbt`) compara con `cantera convert` del mismo modelo y mismos ajustes:
  - las únicas diferencias son las 3 celdas editadas a mano (2 `cut_sandstone` → aire, 1 aire → `cut_sandstone`); las otras 203 901 celdas son idénticas;
  - el `.litematic` decodificado es idéntico celda a celda al `.schem` (Version 7, SubVersion 1, TotalBlocks 19 330 = barra de estado);
  - los recuentos por bloque coinciden con el panel Materials.
- Rendimiento (riesgo 2): `local/stress/sphere.obj` (4,7 MB) a 256 de lado (256³ ≈ 16,7 M celdas, 271 152 bloques) se convierte y se dibuja en menos de 15 s sin bloquear la ventana; el tope de 12 M caras no se alcanza.

### Aceptación dentro del juego (hecha)

Mundo nuevo `cantera-test` (creativo, superflat, sin estructuras) en 1.21.11 con Fabric, WorldEdit 7.4.2 y Litematica 0.26.16, manejado por script (teclado y ratón) y comprobado con capturas y con el registro del juego.

| # | Caso | Resultado |
|---|---|---|
| 1 | Modelos reales con texturas: la vista previa se reconoce | **OK.** Como Sketchfab pide iniciar sesión, se usaron modelos glTF reales y públicos de Khronos (`Duck`, `Avocado`, `DamagedHelmet`, en `local/real/`, no versionados) con las texturas del `.jar` de Fabric 26.2: pato amarillo con pico naranja y ojo negro, aguacate partido con hueso, casco con visera verdiazulada (`deepslate_diamond_ore`). Lo que se ve es lo que se exporta (caso 2–3 y verificación independiente de arriba). |
| 2 | `house_edit.schem` (con ediciones a mano) en WorldEdit | **OK.** `//schem load house_edit.schem` + `//paste` → "203904 blocks affected" (= volumen). `/execute if block` en el mundo: las 2 celdas quitadas en la app son aire, la puesta es `cut_sandstone`, una vecina sigue siendo `cut_sandstone`; un control con el bloque equivocado da "Test failed". El hueco de la pared se ve en el juego. En WorldEdit 7.4 el nombre lleva la extensión (`house_edit.schem`). |
| 3 | `house_edit.litematic` en Litematica | **OK.** Metadatos: 19 330 bloques, volumen 203 904, 64×59×54, Litematic Version 7; "successfully loaded" y "Placement created". La **Material List** de Litematica coincide bloque a bloque con el panel Materials de la app (cut_sandstone 8 257, chiseled_copper 8 183, fletching_table 998, …, total 19 330). Aviso esperado "Schematic is from a future version of Minecraft: '4903' > '4671'" porque se exportó para 26.2 (la versión por defecto) y el juego es 1.21.11; eligiendo "Minecraft version: 1.21.11" en la app no aparece. |

## 8. Fuera de alcance

- Web/WASM y distribución con instaladores (cargo-dist o similar).
- **Abrir `.schem`/`.litematic` existentes** para editarlos (la GUI solo parte de un modelo 3D; las ediciones se guardan exportando).
- Guardar un "proyecto" propio de cantera con parámetros y ediciones.
- Superponer el modelo original sobre la vista previa.
- Iluminación avanzada, oclusión ambiental, animaciones, bloques no cúbicos (escaleras, losas, plantas), texturas con tinte (hierba, hojas).
- Selección por regiones, pinceles de varios bloques, simetría, rellenos 3D en el editor.
- Múltiples regiones o varios modelos a la vez.
- Traducción de la interfaz (queda preparada, no hecha).

## 9. Riesgos y cuestiones abiertas

1. **Compilar `wgpu`/`eframe` con el toolchain GNU** de esta máquina no está probado (hito 0). Mitigación: el hito 0 va primero y es barato.
2. **Rendimiento con modelos enormes** (cientos de bloques por lado, millones de caras): el límite de seguridad y el mallado por chunks lo acotan; el tope exacto se calibra con los modelos reales de Ian.
3. **Texturas de resource packs de alta resolución** exigen reescalar al atlas; si resulta lento o feo, se limita el tamaño de casilla configurable.
4. **La suposición G3** (color plano sin `.jar`) la di por buena sin preguntarla; es fácil de cambiar.
5. **El Replace deja un historial grande** si afecta a millones de celdas; el límite de memoria de la pila de deshacer lo cubre, pero hay que medir.
6. **Aceptación manual** (necesita a Ian): abrir los modelos reales, comprobar que la vista previa se parece a lo que luego se ve en el juego, exportar y cargar en WorldEdit/Litematica **tras** editar bloques a mano.
