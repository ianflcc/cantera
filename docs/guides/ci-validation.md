# CI, Releases, Wheels, and Installer Validation

Record of the validation run performed on 2026-12-13 on branch `ci-validacion` (`origin = ianflcc/cantera`).

## Results

| Check | Result |
| --- | --- |
| `ci.yml` on Ubuntu, Windows, and macOS | Green after one fix (below) |
| `wheels.yml` (`workflow_dispatch`) | 4 wheels (`windows-x64`, `linux-x64`, `macos-x64`, `macos-arm64`) + sdist |
| Windows wheel in a clean venv | `import cantera` reports `1.0.0` and `w.materials("csv")` works |
| `release.yml` with tag `v0.0.0-rc.test` | Attached zip/tar.gz for all 3 platforms, installer, and wheels |
| Windows installer | `cantera --version` works from a new PATH; uninstall removes the folder and, after the fix, the PATH entry |

No `PUBLISH_TO_PYPI` variable is configured on the repository, so test tags do not publish to PyPI. Test tags and releases (`v0.0.0-rc.test`, `v0.0.0-rc.test2`) were deleted after verification.

## Fixes

1. **CI (Python):** `test_stub_covers_every_public_name_with_a_docstring` failed because `World.materials` had two `@overload` definitions without a docstring in the stub. Replaced with a single documented signature.
2. **Windows installer:** Uninstalling left the install folder in the user's `PATH`. `installer/cantera.iss` now removes it in `CurUninstallStepChanged`; verified by installing and uninstalling the CI-built installer.

## Pending

- The installer was tested manually only on Windows; Linux and macOS binaries were built by CI but not executed manually.
- `test_city_render_with_highlight_issues_stays_under_budget` is CPU-sensitive: it can fail on a slow local machine even though it passes in CI.
