//! Floating HUD pills, banners, drag-and-drop overlay and comparison controls.

use crate::app::{CanteraApp, ComparisonMode};
use crate::panels::shapes::ShapeDialog;
use crate::theme::Palette;
use crate::tools::{
    fill_selection, hollow_selection, replace_in_selection, Anchor, BrushShape, Selection, Tool,
    MAX_RADIUS,
};
use crate::ui_kit;
use crate::view::render::{AtmospherePreset, Comparison};
use cantera_world::{BlockId, Orient};
use eframe::egui::{self, Color32, Rect, Sense};
use glam::IVec3;

pub(super) fn selection_size(sel: Selection, s: &crate::i18n::Strings) -> String {
    let dim = sel.max().as_i64vec3() - sel.min().as_i64vec3() + 1;
    format!(
        "{} × {} × {} ({} {})",
        dim.x,
        dim.y,
        dim.z,
        sel.len(),
        s.cells_unit
    )
}

/// Where the options pill may sit: the viewport right of the tool rail,
/// minus a margin on each side.
pub(crate) fn pill_span(rect: Rect) -> Rect {
    let min = egui::pos2(rect.left() + 68.0, rect.top() + 12.0);
    let max = egui::pos2(rect.right() - 12.0, rect.bottom() - 12.0);
    Rect::from_min_max(min, max.max(min))
}

/// Phosphor glyph for a tool in the floating rail.
pub(crate) fn tool_icon(tool: Tool) -> &'static str {
    use egui_phosphor::regular as icon;
    match tool {
        Tool::Orbit => icon::ARROWS_CLOCKWISE,
        Tool::Place => icon::CUBE,
        Tool::Remove => icon::ERASER,
        Tool::Paint => icon::PAINT_BRUSH,
        Tool::Eyedropper => icon::EYEDROPPER,
        Tool::Select => icon::SELECTION,
        Tool::Path => icon::PATH,
        Tool::Paste => icon::STAMP,
        Tool::FloodFill => icon::PAINT_BUCKET,
    }
}

pub(crate) fn brush_label(radius: u32) -> String {
    let n = radius * 2 + 1;
    format!("{n}×{n}×{n}")
}

impl CanteraApp {
    pub(crate) fn banners(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        if self.project.error.is_none() && !self.preview_limited {
            return;
        }
        let s = self.locale.strings();
        let mut dismiss = false;
        let mut bounds = rect;
        if self.project.world.is_some()
            && self.toolbar.dock == crate::settings::ToolbarDock::BottomCenterDock
        {
            let toolbar_height = crate::ui::toolbar::toolbar_button_px(self.toolbar.size) + 26.0;
            bounds.max.y = (bounds.max.y - toolbar_height).max(bounds.min.y);
        }
        let pos = bounds.center_bottom() - egui::vec2(0.0, 12.0);
        ui_kit::floating(
            ctx,
            "banners",
            pos,
            egui::Align2::CENTER_BOTTOM,
            bounds,
            pal,
            |ui| {
                ui.set_max_width((rect.width() - 48.0).max(200.0));
                if let Some(msg) = &self.project.error {
                    egui::Frame::new()
                        .fill(pal.danger)
                        .corner_radius(6)
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.colored_label(pal.accent_text, msg);
                                dismiss = ui.small_button(s.dismiss).clicked();
                            });
                        });
                }
                if self.preview_limited {
                    ui.colored_label(pal.warning, s.preview_limited);
                }
            },
        );
        if dismiss {
            self.project.error = None;
        }
    }

    /// Brush and selection options floating as a single-row pill.
    pub(crate) fn options_pill(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        let brush = self.tool.uses_brush();
        let select = self.tool == Tool::Select || self.selection.is_some();
        if !brush && !select {
            return;
        }
        let mut span = pill_span(rect);
        if self.toolbar.dock == crate::settings::ToolbarDock::TopHorizontal {
            let offset = crate::ui::toolbar::toolbar_button_px(self.toolbar.size) + 20.0;
            span.min.y = (span.min.y + offset).min(span.max.y);
        }
        ui_kit::floating(
            ctx,
            "tool_options",
            span.center_top(),
            egui::Align2::CENTER_TOP,
            span,
            pal,
            |ui| {
                ui.set_max_width((span.width() - 14.0).max(0.0));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                ui.horizontal(|ui| {
                    if brush {
                        self.brush_row(ui);
                    }
                    if brush && select {
                        ui.separator();
                    }
                    if select {
                        self.selection_row(ui);
                    }
                });
            },
        );
    }

    pub(crate) fn brush_row(&mut self, ui: &mut egui::Ui) {
        let s = self.locale.strings();
        let opts = &mut self.tool_options;
        egui::ComboBox::from_label(s.brush_label)
            .selected_text(brush_label(opts.brush.radius))
            .show_ui(ui, |ui| {
                for r in 0..=MAX_RADIUS {
                    ui.selectable_value(&mut opts.brush.radius, r, brush_label(r));
                }
            });
        ui.add_enabled_ui(opts.brush.radius > 0, |ui| {
            ui.selectable_value(&mut opts.brush.shape, BrushShape::Cube, s.cube_label);
            ui.selectable_value(&mut opts.brush.shape, BrushShape::Sphere, s.sphere_label);
        });
        ui.separator();
        ui.label(s.mirror_label).on_hover_text(s.mirror_hint);
        ui.checkbox(&mut opts.symmetry.x, "X");
        ui.checkbox(&mut opts.symmetry.y, "Y");
        ui.checkbox(&mut opts.symmetry.z, "Z");
    }

    pub(crate) fn selection_row(&mut self, ui: &mut egui::Ui) {
        if self.project.world.is_none() {
            return;
        }
        let s = self.locale.strings();
        let Some(mut sel) = self.selection else {
            ui.weak(if self.selecting {
                s.select_opposite_corner
            } else {
                s.select_first_corner
            });
            return;
        };
        let mut edit = None;
        let mut clear = false;
        let mut save_template = false;
        let mut orient = None;
        ui.label(ui_kit::num_text(selection_size(sel, s)));
        let (active, grid) = (self.active.clone(), self.project.world.as_ref());
        let Some(grid) = grid else {
            return;
        };
        let block = active.as_deref().map(BlockId::intern);
        if ui
            .add_enabled(block.is_some(), egui::Button::new(s.fill_btn))
            .on_hover_text(s.fill_hint)
            .clicked()
        {
            edit = block.map(|b| fill_selection(sel, b, grid));
        }
        if ui.button(s.clear_btn).on_hover_text(s.clear_hint).clicked() {
            edit = Some(fill_selection(sel, BlockId::AIR, grid));
        }
        ui.menu_button("▾", |ui| {
            ui.checkbox(&mut self.transform_selection, s.selection_transform)
                .on_hover_text(s.selection_transform_hint);
            if self.transform_selection {
                if ui.button(s.selection_rotate).clicked() {
                    orient = Orient::turned(90);
                    ui.close();
                }
                if ui.button(s.selection_mirror).clicked() {
                    orient = Some(Orient {
                        mirror_x: true,
                        ..Orient::IDENTITY
                    });
                    ui.close();
                }
            }
            ui.separator();
            for (label, corner) in [(s.from_label, &mut sel.a), (s.to_label, &mut sel.b)] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    for (axis, name) in [(0, "x"), (1, "y"), (2, "z")] {
                        let mut v = corner[axis];
                        if ui.add(egui::DragValue::new(&mut v).prefix(name)).changed() {
                            corner[axis] = v;
                        }
                    }
                });
            }
            ui.weak(format!("{} {}", sel.len(), s.cells_unit));
            ui.separator();
            if ui.button(s.hollow).on_hover_text(s.hollow_hint).clicked() {
                edit = Some(hollow_selection(sel, grid));
                ui.close();
            }
            let from = self.selected.as_deref().map(BlockId::intern);
            if ui
                .add_enabled(
                    from.is_some() && block.is_some(),
                    egui::Button::new(s.replace_btn.trim_end_matches('…')),
                )
                .on_hover_text(s.replace_sel_hint)
                .clicked()
            {
                if let (Some(from), Some(to)) = (from, block) {
                    edit = Some(replace_in_selection(sel, from, to, grid));
                }
                ui.close();
            }
            if ui.button(s.shape).on_hover_text(s.shape_hint).clicked() && self.shape.is_none() {
                self.shape = Some(ShapeDialog::new(active.as_deref()));
                ui.close();
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(s.anchor);
                let name = |a: Anchor| match a {
                    Anchor::MinCorner => s.anchor_min,
                    _ => s.anchor_bottom_center,
                };
                egui::ComboBox::from_id_salt("template_anchor")
                    .selected_text(name(self.template_anchor))
                    .show_ui(ui, |ui| {
                        for a in [Anchor::BottomCenter, Anchor::MinCorner] {
                            ui.selectable_value(&mut self.template_anchor, a, name(a));
                        }
                    });
            });
            if ui
                .add_enabled(!self.exporting, egui::Button::new(s.save_template))
                .on_hover_text(s.save_template_hint)
                .clicked()
            {
                save_template = true;
                ui.close();
            }
            if ui.button(s.deselect_btn).clicked() {
                clear = true;
                ui.close();
            }
        });
        self.selection = Some(sel);
        if save_template {
            self.save_template_dialog(sel);
        }
        if clear {
            self.selection = None;
            self.selecting = false;
            self.transform_selection = false;
        }
        if let Some(e) = edit {
            self.apply_edit(e);
        }
        if let Some(orient) = orient {
            self.apply_selection_transform(sel, IVec3::ZERO, orient, false);
        }
    }

    pub(crate) fn drag_drop_overlay(&self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        let hovered = ctx.input(|i| i.raw.hovered_files.clone());
        if hovered.is_empty() {
            return;
        }
        let is_schem = hovered.iter().any(|f| {
            f.path
                .as_ref()
                .and_then(|p| p.extension())
                .and_then(|e| e.to_str())
                .is_some_and(|e| {
                    e.eq_ignore_ascii_case("schem") || e.eq_ignore_ascii_case("litematic")
                })
        });
        let s = self.locale.strings();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drag_drop_overlay"),
        ));
        painter.rect_filled(rect, 0, Color32::from_black_alpha(140));
        if is_schem && self.project.world.is_some() {
            let (left, right) = rect.split_left_right_at_fraction(0.5);
            for (zone, label) in [
                (left.shrink(16.0), s.drop_open_project),
                (right.shrink(16.0), s.drop_load_template),
            ] {
                painter.rect_filled(zone, 12, pal.card_elevated.gamma_multiply(0.92));
                painter.rect_stroke(zone, 12, (2.0, pal.accent), egui::StrokeKind::Inside);
                painter.text(
                    zone.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(16.0),
                    pal.text,
                );
            }
        } else {
            let box_rect = rect.shrink(24.0);
            painter.rect_stroke(box_rect, 12, (2.0, pal.accent), egui::StrokeKind::Inside);
            painter.text(
                box_rect.center(),
                egui::Align2::CENTER_CENTER,
                s.drop_here,
                egui::FontId::proportional(18.0),
                pal.text,
            );
        }
    }

    /// Compact atmosphere preset + Bloom toggle pill below the 3D gizmo.
    pub(crate) fn atmosphere_selector(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        pal: &Palette,
    ) -> Rect {
        let pos = rect.right_top() + egui::vec2(-12.0, 0.0);
        ui_kit::floating(
            ctx,
            "atmosphere_pill",
            pos,
            egui::Align2::RIGHT_TOP,
            rect,
            pal,
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for preset in AtmospherePreset::ALL {
                        let glyph = match preset {
                            AtmospherePreset::CanteraStudio => egui_phosphor::regular::APERTURE,
                            AtmospherePreset::ClearNoon => egui_phosphor::regular::SUN,
                            AtmospherePreset::GoldenSunset => egui_phosphor::regular::SUN_HORIZON,
                            AtmospherePreset::NightGlow => egui_phosphor::regular::MOON_STARS,
                            AtmospherePreset::ClayMaquette => egui_phosphor::regular::CUBE,
                        };
                        if ui_kit::icon_button(
                            ui,
                            pal,
                            glyph,
                            self.atmosphere == preset,
                            preset.label(),
                        )
                        .clicked()
                        {
                            self.set_atmosphere(preset);
                        }
                    }
                    if ui_kit::icon_button(
                        ui,
                        pal,
                        egui_phosphor::regular::SPARKLE,
                        self.bloom_enabled,
                        "Bloom",
                    )
                    .clicked()
                    {
                        self.bloom_enabled = !self.bloom_enabled;
                    }
                });
            },
        )
        .response
        .rect
    }

    pub(crate) fn frame_overlay(&mut self, ctx: &egui::Context) {
        let Some(stats) = &mut self.fps else { return };
        stats.push(ctx.input(|i| i.unstable_dt));
        // Continuous repaint so the mean reflects rendering cost, not idle time.
        ctx.request_repaint();
        if let Some(ms) = stats.mean_ms() {
            // Also to stderr, so a measurement run can be logged to a file.
            if ctx.cumulative_frame_nr().is_multiple_of(120) {
                stats.log_mean(ms);
            }
            let pos = ctx.content_rect().right_top() + egui::vec2(-8.0, 32.0);
            ctx.debug_painter().text(
                pos,
                egui::Align2::RIGHT_TOP,
                format!("{ms:.2} ms"),
                egui::FontId::monospace(12.0),
                Color32::WHITE,
            );
        }
    }

    fn comparison_controls(&mut self, ctx: &egui::Context, rect: Rect, pal: &Palette) {
        let s = self.locale.strings();
        ui_kit::floating(
            ctx,
            "viewport_compare",
            rect.left_bottom() + egui::vec2(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM,
            rect,
            pal,
            |ui| {
                ui.menu_button(s.compare, |ui| {
                    for (mode, label) in [
                        (ComparisonMode::Off, s.compare_off),
                        (ComparisonMode::Opacity, s.original_opacity),
                        (ComparisonMode::Split, s.split_curtain),
                    ] {
                        if ui
                            .selectable_value(&mut self.comparison_mode, mode, label)
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text(s.compare_original);
                if self.comparison_mode == ComparisonMode::Opacity {
                    ui.add(
                        egui::Slider::new(&mut self.original_opacity, 0.0..=100.0)
                            .max_decimals(1)
                            .suffix("%")
                            .text(s.original_opacity),
                    );
                }
            },
        );
    }

    pub(crate) fn comparison(
        &mut self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &Palette,
    ) -> Comparison {
        if !self.has_original() {
            return Comparison::Off;
        }
        self.comparison_controls(ui.ctx(), rect, pal);
        match self.comparison_mode {
            ComparisonMode::Off => Comparison::Off,
            ComparisonMode::Opacity => Comparison::Opacity(self.original_opacity / 100.0),
            ComparisonMode::Split => {
                let divider = egui::lerp(rect.x_range(), self.split_x);
                let grab = Rect::from_min_max(
                    egui::pos2(divider - 9.0, rect.top()),
                    egui::pos2(divider + 9.0, rect.bottom()),
                )
                .intersect(rect);
                let response = ui
                    .interact(grab, ui.scope_id().with("split_curtain"), Sense::drag())
                    .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
                if response.dragged_by(egui::PointerButton::Primary) && rect.width() > 0.0 {
                    if let Some(pointer) = response.interact_pointer_pos() {
                        self.split_x = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
                    }
                }
                Comparison::Split(self.split_x)
            }
        }
    }
}
