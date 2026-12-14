# Validación de CI, releases, wheels e instalador

Registro de la validación hecha el 2026-12-13 en la rama `ci-validacion`
(`origin = ianflcc/cantera`).

## Resultados

| Comprobación | Resultado |
| --- | --- |
| `ci.yml` en ubuntu, windows y macos | Verde tras un arreglo (abajo) |
| `wheels.yml` (`workflow_dispatch`) | 4 wheels (windows-x64, linux-x64, macos-x64, macos-arm64) + sdist |
| Wheel de Windows en un venv limpio | `import cantera` da `1.0.0` y `w.materials("csv")` funciona |
| `release.yml` con la etiqueta `v0.0.0-rc.test` | Adjunta zip/tar.gz de las 3 plataformas, el instalador y los wheels |
| Instalador de Windows | `cantera --version` funciona desde un PATH nuevo; la desinstalación borra la carpeta y, tras el arreglo, también la entrada de PATH |

No hay variable `PUBLISH_TO_PYPI` en el repositorio, así que las etiquetas de
prueba no publican nada en PyPI. Las etiquetas y releases de prueba
(`v0.0.0-rc.test`, `v0.0.0-rc.test2`) se borraron al terminar.

## Arreglos

1. **CI, Python**: `test_stub_covers_every_public_name_with_a_docstring` falló
   porque `World.materials` tenía dos `@overload` sin docstring en el stub.
   Ahora hay una sola firma documentada.
2. **Instalador**: al desinstalar, la carpeta de instalación se quedaba en el
   PATH del usuario. `installer/cantera.iss` la quita ahora en
   `CurUninstallStepChanged`; comprobado instalando y desinstalando el
   instalador construido por CI (el PATH queda igual que antes).

## Pendiente

- El instalador solo se probó en Windows; los binarios de Linux y macOS se
  construyeron pero no se ejecutaron a mano.
- `test_city_render_with_highlight_issues_stays_under_budget` depende de la
  CPU: falla en una máquina lenta aunque pasa en CI.
