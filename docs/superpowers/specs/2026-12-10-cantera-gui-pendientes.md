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

## Estado (2026-12-10, sesión en curso)

Hecho: 1.1 (versión por defecto = la del primer `.jar`; la detección pone primero el `.jar` del último perfil jugado), 1.2 (ajustes guardados al cambiar), 1.4 (atlas con mipmaps), 1.5 (contorno de Place en la celda nueva), 1.6 (texturas de bloques nuevos de la tabla o la rejilla; las tablas de colores tienen su propio carril), 1.7 (buscador en Materials). De 1.3, solo la parte del núcleo: instantáneas baratas de `EditedGrid` (superposición copy-on-write), Replace rápido, `push_applied`, guardar/restaurar la superposición.

Falta: 1.3 en la GUI (trabajos de edición y exportación en segundo plano, remallado asíncrono por chunk, caché de recuentos), toda la sección 2 (CI, error sin GPU, traducción) y la sección 3 salvo la web.
