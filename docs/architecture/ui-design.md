# `cantera-gui` UI Design Guide

Visual identity guide for the desktop app (`egui 0.38` + `wgpu`): palette, typography, components, layout, and rules to follow when adding new UI.

The implementation lives in two core modules:

- `crates/cantera-gui/src/theme.rs` — palettes, fonts, and egui styling.
- `crates/cantera-gui/src/ui_kit.rs` — stateless reusable widgets.

## Brand

The logo (`cantera-art/logo.svg`) is an isometric "C" made of blocks with five loose blocks. It uses two colors:

| Part | Color |
|---|---|
| The "C" | cream `#eae5dc` (dark UI) or charcoal (light UI) |
| Loose blocks | orange `#d97742` |

Logo polygons live in `logo.rs` and are used everywhere: top bar (18 px), empty state (120 px), welcome window (64 px), and window icon. They are rendered as triangulated meshes once, with no bitmap assets.

### Application Icon

The icon uses the logo in **near-black `#16130f` with orange blocks** on a transparent background.

- The window icon is rasterized at startup with `logo::rasterize` (256 px, 4x4 antialiasing) in `main.rs`.
- `cantera.exe`, `cantera-gui.exe`, and the Windows installer embed `crates/cantera-gui/assets/cantera.ico` (16, 24, 32, 48, 64, 128, and 256 px) via `winresource` in `build.rs` (Windows only) and `SetupIconFile` in the installer.
- If the logo or its colors change, regenerate the `.ico` with `logo::rasterize` at those sizes.

## Palette

Two modes are available: **Dark** (default) and **Light**, selectable in Settings → Appearance and persisted with user settings. Both share the orange accent; backgrounds and text change. Dark tones are warm charcoal — never neutral gray.

| Role | Usage | Dark | Light |
|---|---|---|---|
| `bg` | deepest background, text inputs | `#16130f` | `#eae5dc` |
| `panel` | panels, windows, floating cards | `#1e1a16` | `#f3efe8` |
| `widget` | buttons and resting controls | `#2a251f` | `#e2dcd2` |
| `widget_hover` | hovered controls | `#342e27` | `#d8d0c4` |
| `border` | panel and control borders | `#3a332b` | `#cfc6b8` |
| `text` | primary text | `#eae5dc` | `#1e1a16` |
| `text_weak` | secondary text, counters, hints | `#9c948a` | `#6b6259` |
| `accent` | primary action, selection, active tool | `#d97742` | `#d97742` |
| `accent_hover` | hovered accent | `#e8895a` | `#c4662f` |
| `accent_text` | text on orange accent | `#16130f` | `#16130f` |
| `viewport_top` | viewport gradient top | `#2a241e` | `#f3efe8` |
| `viewport_bottom` | viewport gradient bottom | `#121010` | `#d9d1c4` |
| `hover_outline` | hovered block outline | `#eae5dc` | `#1e1a16` |
| `selection` | selection outline | `#d97742` | `#d97742` |
| `danger` | errors, error banner | `#c4553f` | `#b3412c` |
| `warning` | warnings, limited view | `#d9a441` | `#a8731a` |

In the 3D scene, material highlighting blends the block color 50% with the brand orange (`vec3(0.851, 0.467, 0.259)` in `view/render.rs`).

### Contrast

`theme::tests::palettes_meet_contrast` verifies WCAG contrast in both modes:

- `text` on `bg` and `panel`: at least `4.5:1`.
- `accent_text` on `accent`: at least `4.5:1` (orange buttons use dark charcoal text, not white).
- `text_weak` on `panel`: at least `3:1`.

Any new or modified color must keep this test green.

### Color Rules

- **One orange button per screen:** the primary action (`Export` in the top bar, `Open` in the empty state, `Use selected` in the welcome dialog). Use `ui_kit::primary_button`; do not color other buttons orange.
- Orange also indicates active state: selected tool, selected row, pressed toggles, and viewport selection.
- Red (`danger`) and yellow (`warning`) are reserved strictly for errors and warnings.
- Never hardcode colors in `app.rs` — always read them from `self.pal()`.

## Typography

- **Inter** Regular for body text and Inter SemiBold for section titles and `Heading` (panel/window titles, family `SEMIBOLD`). Embedded from `assets/fonts/`.
- **Phosphor** (Regular) for icons in family `ICONS` (Phosphor precedes Inter because Inter defines private-use glyphs that would otherwise shadow Phosphor glyphs). Always emit icons with `ui_kit::icon(glyph)`.

| Style | Size |
|---|---|
| Heading | 16 (SemiBold) |
| Body | 13.5 |
| Button | 13.5 |
| Small | 11.5 |
| Monospace | 12.5 |

## Shape and Spacing

| Element | Value |
|---|---|
| Control and menu corner radius | 6 px |
| Window and floating card radius | 8 px |
| Chip radius | 10 px |
| `item_spacing` | 8 x 6 |
| `button_padding` | 10 x 5 |
| Icon button | 32 x 32 px |
| Materials row | 30 px tall, 20 px bordered swatch |
| Side panel margin | 12 x 10 (min width 210) |
| Floating card shadow | 2 px offset, 8 px blur, 24% black |

## Components (`ui_kit.rs`)

| Function | Description |
|---|---|
| `section` | Collapsible section with SemiBold title |
| `floating` | Floating card over the viewport, clamped within bounds |
| `primary_button` | Orange primary action button with optional icon |
| `icon_button` | 32 px square icon button with tooltip; orange when active |
| `chip` | Small rounded label (e.g. warning count) |
| `icon` | Text using a Phosphor glyph in the `ICONS` font family |
| `paint_logo` / `logo_mesh` | Logo scaled to a target rect |
| `gradient_mesh` | Vertical two-color gradient as a 4-vertex mesh |

## Layout

- **Top bar:** logo and name, `File` / `Edit` / `View` menus with icons, and the orange **Export** button on the right.
- **Left panel (Conversion):** collapsible sections for Model, Size & orientation, Fill, Blocks, and Minecraft version.
- **Right panel (Materials):** copy button, search input with icon, selected material card, and virtualized list (`show_rows`). Each row is clickable and shows swatch + name + right-aligned count + thin orange usage bar. Long names truncate with an ellipsis; full IDs show on hover.
- **Viewport:** vertical background gradient with floating cards:
  - Vertical toolbar at top-left (Orbit, Place, Remove, Paint, Eyedropper, Select, active block swatch).
  - Options pill at top-center, shown only when the active tool uses it. Brush and selection options stack vertically, never crammed onto one row.
  - Error and limited-view banners at bottom-center.
- **Empty state:** 120 px logo, "Drop a model or script here", accepted formats, and orange **Open** button.
- **Status bar:** dimensions and block count, orange progress bar, warnings chip, and textures status link.

### Floating Card Rules

- Floating cards live in `Order::Middle` so windows opened later render on top.
- Clicks on floating cards never pass through to the 3D scene (`viewport_accepts_pointer`).
- `floating` positions cards using the previous frame's size and clamps them to bounds (left-aligned instead of overflowing when narrow).
- The options pill uses `pill_span`: the viewport area to the right of the toolbar with a 12 px margin, so it never overlaps the tools.

## Performance

Style, fonts, and window icon are configured once (at startup and on theme switch). Per frame, only a 4-vertex gradient mesh, visible logo geometry, and floating cards are added.

Setting `CANTERA_FPS=1` disables vsync and logs frame times. Measured in release with `DamagedHelmet.glb` at size 64 on an integrated GPU: **3.63 ms** with the redesigned UI vs 4.06 ms before. See [../reference/benchmarks.md](../reference/benchmarks.md).

## UI Enhancements (Phases 0–4, v1.1.0)

- **Visual system & micro-animations (`ui_kit.rs`):** typography tokens (`text_secondary`, `text_mono`, `text_heading`), `animate_tab_x`, `animate_fraction`, `animate_hover_lift`, and `job_pulse` for active indicators without continuous idle repaints.
- **New panels and tools:**
  - `ui/top_bar.rs`: collapsible undo history strip (`UndoStrip`), command palette trigger (`Ctrl+K`), and activity pulse.
  - `ui/materials.rs`: material search, family grouping, animated percentage bar, block/stack/shulker formatting, and GPU **X-ray solo block** (`xray_solo_block`).
  - `ui/photo_studio.rs`: capture studio with live 320 px preview, aspect-ratio presets, GPU/CPU alpha transparency, and clipboard copy (`arboard`).
  - `ui/terrain_map.rs` and `ui/blueprint.rs`: 160x160 topographic map and 2D blueprint/layer viewer with live Y-slice.
- **3D CAD overlays & direct editing (`view/render.rs`, `ui/overlays.rs`):**
  - Depth-tested 3D outlines, corner brackets, dashed hidden edges, infinite chunked grid, 3D rulers, and Before/After curtain/opacity.
  - Volumetric brush with single-undo strokes, 3D line/flood-fill, cursor HUD, live 3D ghosts (Paste/Shapes/Road), draggable curve nodes, 3D selection handles, quick rotation (`R`), and entity popovers (`Alt+Click`).
- **Productivity & live AI integration:**
  - Command palette (`Ctrl+K`, `goto x y z`), radial pie menu (`Q`), toast notification queue (`ToastQueue`), live hover link, radial pulse on AI-modified cells (`live_flash`), and split Drag & Drop (left to open project / right to load template).
