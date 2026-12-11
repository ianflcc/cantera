# cantera GUI — Pendientes

> Fecha: 2026-12-10. Lista de lo que le falta a `cantera-gui` después de implementar y aceptar `2026-12-10-cantera-gui-design.md` (todas las tareas del plan hechas). Sirve de punto de partida para la próxima spec.

## 1. Defectos encontrados al probarla (arreglos pequeños)

1. **Versión de exportación por defecto.** Se exporta para la versión más nueva de la tabla (26.2) aunque el juego sea otro; Litematica en 1.21.11 avisa "Schematic is from a future version of Minecraft". Debería tomar por defecto la versión del `.jar` configurado.
2. **Ajustes que se pierden.** Solo se guardan al cerrar normalmente o con el autoguardado de eframe (cada 30 s). Si la app se cierra de golpe, el primer arranque vuelve a preguntar por las texturas. Guardar en cuanto cambien.
3. **Bloqueos breves en modelos grandes.** Exportar (`materialize` + escritura), Replace y el remallado tras una edición se hacen en el hilo de la interfaz; con rejillas de 256³ o más la ventana puede congelarse uno o dos segundos. Pasarlos a segundo plano.
4. **Moiré en las texturas de lejos.** El atlas no tiene mipmaps; a distancia las texturas se ven con ruido.
5. **Contorno de Place.** El contorno marca el bloque apuntado, no la celda donde se colocará el nuevo.
6. **Tabla de colores propia con bloques nuevos.** Las texturas se piden con los ids de la tabla al arrancar o al cambiar de `.jar`; si se elige después una tabla con bloques que la incluida no tiene, esos bloques salen en color plano hasta recargar.
7. **Materials sin buscador.** Con paletas grandes la lista se hace muy larga.

## 2. Sin probar

- **CI.** Nunca se ha ejecutado (no se ha hecho push): no se sabe si la GUI compila en Linux y macOS con los paquetes de sistema añadidos al workflow.
- **Error sin GPU.** El mensaje de `main.rs` (`run_native` falla → `stderr` + diálogo nativo) existe pero no se ha visto: la máquina de desarrollo tiene GPU.
- **Traducción.** La spec decía "preparada para traducir" (G8), pero los textos están escritos directamente en el código. Hay que reunirlos antes de poder traducir.

## 3. Fuera de alcance según la spec (funciones nuevas)

- Abrir `.schem` / `.litematic` existentes para editarlos.
- Guardar un proyecto (modelo, parámetros y ediciones) para seguir otro día.
- Bloques no cúbicos (escaleras, losas, plantas) y texturas con tinte (hierba, hojas).
- Edición por regiones: selección, pinceles de varios bloques, simetría, rellenos.
- Superponer el modelo original a la vista previa.
- Instaladores y binarios publicados (hoy hay que compilar con `cargo install`).
- Versión web / WASM.

## Prioridad recomendada

1. Para que la use alguien que no programa: punto 1.1 (versión por defecto), 1.3 (sin bloqueos) y la CI; después, instaladores, porque sin ellos solo pueden usarla quienes tienen Rust instalado.
2. La función nueva con más impacto: **guardar el proyecto**. Hoy, cerrar sin exportar pierde las ediciones.

## Estado (2026-12-11)

Hecho todo lo de la lista salvo la **traducción** (2.3) y la **versión web** (3, último punto), que se dejaron fuera a propósito.

- **1.3 Bloqueos.** La exportación y el guardado de proyectos son trabajos en segundo plano (carriles 3 y 4 de `jobs.rs`); la exportación guarda una instantánea de la rejilla y solo limpia «sin guardar» si no hubo ediciones después. El recuento de materiales se cachea por revisión (`Project::refresh_counts`). Una edición de más de 20 000 celdas (Replace, relleno de región, deshacer) remalla toda la rejilla en un hilo; las pequeñas siguen remallando solo los chunks tocados.
- **2. Sin probar.**
  - Error sin GPU: visto de verdad con `WGPU_BACKEND=metal` en Windows (mensaje en `stderr` y diálogo nativo); el texto vive en `startup::error_text`, con test.
  - CI: el trabajo de Linux se reprodujo en un contenedor `rust:latest` con los mismos paquetes del workflow (fmt, clippy, tests). Windows se prueba a diario en local. macOS sigue sin probarse, y el workflow nunca se ha ejecutado en GitHub (no se ha hecho push).
- **3. Funciones nuevas.**
  - Abrir `.schem` (Sponge v2 y v3) y `.litematic` (varias regiones, tamaños negativos): `cantera_core::import`. Los estados de bloque se conservan en el id (`minecraft:oak_stairs[facing=east,half=bottom]`) y los exportadores los escriben de vuelta. Las entidades de bloque (cofres, carteles) no se conservan y se avisa.
  - Guardar proyecto: `.cantera` (JSON comprimido: ruta del modelo, ajustes y ediciones). Ctrl+S, File → Open… y arrastrar un `.cantera`.
  - Bloques no cúbicos en la vista previa: losas, escaleras (según `facing` y `half`), plantas, vallas, paneles, muros, alfombras, nieve y antorchas; las esquinas de escalera y las conexiones de vallas se dibujan simplificadas. Hierba y hojas con el tinte del bioma por defecto. Los bloques sin textura propia usan la del bloque completo (`oak_stairs` → `oak_planks`).
  - Edición por regiones: herramienta Select (dos esquinas o coordenadas), relleno, vaciado, hueco y reemplazo dentro de la región; pinceles cúbicos y esféricos de hasta 17×17×17 y simetría en X, Y, Z.
  - Superponer el modelo original (View → Show original model; hasta 1 millón de triángulos, el resto se salta uniformemente).
  - Binarios publicados: `release.yml` (al empujar una etiqueta `v*`) y `installer/cantera.iss` para el instalador de Windows. Sin probar en GitHub; la compilación `--release --locked` sí se probó en local.

Pendiente de verdad: traducción, versión web, y ver el flujo de publicación ejecutarse una vez en GitHub.
