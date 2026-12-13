# Etapa 2 — Mejoras para el bucle del Agente (`check`, `slice_text`, `connect`, `render`)

> **Contexto:** Una vez cerrada la Fase 7 (`cantera-gui` + `EditedWorld` + scripts en vivo), esta etapa agrupa las mejoras de menor riesgo y mayor retorno para el bucle autónomo de construcción (**Construir → Ver → Validar → Corregir**).
>
> Todas respetan los principios del proyecto: *"Python da órdenes, Rust hace el trabajo"*, ejecución en paralelo con `rayon` sin el GIL, memoria dispersa `O(construido)` y validación determinista.

---

## Orden de implementación dentro de la Etapa 2

Los 4 bloques están ordenados de menor a mayor complejidad y para que cada paso facilite probar el siguiente:

```text
Paso 1: falling_block en w.check() ──┐
                                     ├──► Paso 3: w.connect() ──► Paso 4: formas + highlight_issues en cantera-render
Paso 2: planos ASCII w.slice_text() ─┘
```

---

## Paso 1 — Bloques con gravedad y validaciones extra en `w.check()`

### Objetivo
Detectar bloques afectados por gravedad que quedaron con aire (o fluidos reemplazables) debajo, evitando derrumbes al abrir la construcción en Minecraft.

### Alcance técnico
- **`crates/cantera-world/src/check.rs`**:
  - Añadir la regla `falling_block` (o integrarla dentro de las reglas por bloque en `rule_of`) para `sand`, `red_sand`, `gravel`, `*_concrete_powder`, `anvil` (`chipped_anvil`, `damaged_anvil`), `dragon_egg` y `scaffolding` (cuando supere su límite lateral sin apoyo).
  - Mantener compatibilidad con la validación incremental por secciones (`check_sections`) introducida en la Fase 7, ya que solo consulta el vecino inmediato `(x, y - 1, z)`.
  - *(Opcional en el mismo pase)* Reglas opcionales de escala/accesibilidad (`check(..., gameplay=True)`): puertas obstruidas o tramos de escalera sin 2 bloques libres encima.
- **`crates/cantera-py/src/check.rs` y stubs `.pyi` / `AGENTS.md`**:
  - Exponer el nuevo `Issue.kind` (`"falling_block"`), documentarlo en los stubs con docstring y mencionarlo en `AGENTS.md`.

### Criterio de cierre
- Tests unitarios en Rust y Python verificando que arena, grava, polvo de hormigón y yunques flotantes se reportan con coordenadas exactas, y que `check_sections` incremental en la GUI actualiza el aviso al poner o quitar soporte debajo.

---

## Paso 2 — Planos de corte 2D en texto (`w.slice_text(...)`)

### Objetivo
Permitir que un LLM inspeccione la alineación exacta de muros, puertas, columnas y pasillos en planta o alzado usando poquísimos tokens, sin depender únicamente de imágenes PNG.

### Alcance técnico
- **`crates/cantera-world/src/inspect.rs`**:
  - Implementar `slice_text` sobre una cota fija (`y`, corte horizontal / planta) o eje (`x` / `z`, alzado) acotado opcionalmente a una `region`.
  - Asignar caracteres ASCII/Unicode legibles de forma determinista (`.` o espacio para aire, símbolos consistentes para los bloques presentes y marcadores direccionales simples como `^ v < >` cuando el bloque tiene `facing`, p. ej. escaleras o puertas).
  - Generar automáticamente al pie la **leyenda** (`símbolo = minecraft:bloque[estado]`) y las coordenadas de los bordes para que el agente sepa exactamente qué celda corregir.
  - Limitar o resumir automáticamente si la región solicitada excede un tamaño razonable para texto (p. ej. `> 128×128`), sugiriendo acotar `region=`.
- **`crates/cantera-py/src/world.rs`, `.pyi` y `AGENTS.md`**:
  - Exponer `w.slice_text(y=..., *, x=None, z=None, region=None) -> str` liberando el GIL.
  - Añadir docstring completo en `.pyi` (verificado por el test de cobertura de stubs) y ejemplo corto en `AGENTS.md`.

### Criterio de cierre
- Un corte de `examples/casa.py` cabe en pocas decenas de líneas, es 100 % determinista entre ejecuciones y muestra claramente muros, huecos de puertas y leyenda de bloques.

---

## Paso 3 — Auto-conexión de estados de bloque en Rust (`w.connect()`)

### Objetivo
Eliminar cálculos manuales de vecindad en Python ajustando en una sola llamada paralela en Rust las propiedades de bloques que dependen de sus vecinos horizontales.

### Alcance técnico
- **`crates/cantera-world/src/connect.rs` (nuevo módulo)**:
  - Pasada paralela por secciones con `rayon` (leyendo de una instantánea inmutable de las secciones para evitar condiciones de carrera en bordes de sección y escribiendo solo secciones donde algún estado cambie, preservando el copy-on-write de `Arc<Section>` donde no haya cambios).
  - **Conexiones cardinales (`north`, `east`, `south`, `west`):**
    - Vallas (`*_fence`, excepto `nether_brick_fence` con vallas de madera y viceversa, igual que Minecraft).
    - Muros (`*_wall`, incluyendo `up=true/false` según vecinos y techo).
    - Paneles de cristal (`*glass_pane`) y barrotes (`iron_bars`).
  - **Esquinas de escaleras (`shape`):**
    - Calcular `straight`, `inner_left`, `inner_right`, `outer_left`, `outer_right` para `*_stairs` inspeccionando las escaleras delante y detrás según su `facing` y `half`.
  - Soportar parámetro opcional `region` para reconectar únicamente una zona recién editada sin recorrer todo el mundo.
- **`crates/cantera-py/src/world.rs`, `.pyi` y `AGENTS.md`**:
  - Exponer `w.connect(region=None)` liberando el GIL (`py.detach`).
  - Documentar en `.pyi` y recomendar `w.connect()` en `AGENTS.md` tras colocar recintos de vallas, murallas, ventanales o tejados con escaleras en esquina.

### Criterio de cierre
- Tests en Rust y Python para: recinto cerrado de vallas/muros/paneles, intersección en `T` y en `+`, tejado a cuatro aguas con escaleras (`inner_*` y `outer_*` en las 4 orientaciones y `half=top/bottom`), e invarianza bajo `paste(..., rotate=90/180/270)`.
- Benchmark en mundos grandes confirmando ejecución en milisegundos sin duplicar secciones que no contienen bloques conectables.

---

## Paso 4 — Geometría no cúbica y marcadores de errores en `cantera-render`

### Objetivo
Que las imágenes PNG generadas por `w.render(...)` para el agente muestren de verdad si una escalera, losa, puerta o valla quedó bien orientada, y permitan resaltar visualmente dónde están los fallos de `w.check()`.

### Alcance técnico
- **`crates/cantera-render/src/mesh.rs` (y respaldo CPU en `raster.rs`)**:
  - Sustituir el cubo completo uniforme en bloques no cúbicos comunes por siluetas geométricas ligeras de sub-cajas (AABB por bloque/estado, manteniendo *greedy meshing* intacto para cubos completos):
    - **Losas (`*_slab`)**: mitad inferior (`type=bottom`), superior (`type=top`) o cubo completo (`type=double`).
    - **Escaleras (`*_stairs`)**: base de media altura + peldaño según `facing`, `half` y `shape` (`straight`, `inner_*`, `outer_*`).
    - **Puertas y trampillas (`*_door`, `*_trapdoor`)**: placa fina pegada al borde según `facing` / `open` / `half`.
    - **Vallas, muros y paneles (`*_fence`, `*_wall`, `*glass_pane`, `iron_bars`)**: poste central + brazos activos según `north/east/south/west`.
- **`crates/cantera-render/src/overlay.rs` y `crates/cantera-py/src/render.rs`**:
  - Añadir opción `highlight_issues: bool = False` (o lista explícita de `Issue`s) en `w.render(...)`.
  - Superponer marcadores de alto contraste (cajas/bordes rojos o iconos por tipo de error visibles incluso con ligera oclusión) sobre las coordenadas reportadas por `w.check()`.
- **Stubs `.pyi` y `AGENTS.md`**:
  - Documentar `highlight_issues=True` en el flujo de depuración visual de `AGENTS.md`.

### Criterio de cierre
- Un render de tejado con una escalera invertida se distingue claramente a simple vista en el PNG respecto a la escalera bien orientada (tanto en ruta GPU `wgpu` como en el rasterizador CPU de respaldo).
- `w.render("debug.png", highlight_issues=True)` marca con precisión las coordenadas con errores y mantiene el objetivo de rendimiento (`< 3 s` para una ciudad completa con GPU).
