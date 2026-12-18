//! Interactive Y-layer cutaway and builder guide controls for the viewport.

use crate::app::CanteraApp;
use crate::theme::Palette;
use crate::ui_kit;
use cantera_world::{BlockId, IBox};
use eframe::egui::{self, Rect, Sense};

/// Interactive Y range, expressed as inclusive block layer indices.
#[derive(Default)]
pub(crate) struct Cutaway {
    enabled: bool,
    guide: bool,
    range: Option<[i32; 2]>,
    dragging: Option<usize>,
    counts: Option<LayerCounts>,
}

struct LayerCounts {
    revision: u64,
    y: i32,
    blocks: std::collections::BTreeMap<BlockId, u64>,
}

impl Cutaway {
    pub fn active(&self) -> bool {
        self.enabled || self.guide
    }

    pub(crate) fn layers(&self) -> Option<[i32; 2]> {
        self.active().then_some(self.range).flatten()
    }

    pub(crate) fn guide_enabled(&self) -> bool {
        self.guide
    }
}

impl CanteraApp {
    pub(crate) fn cutaway_controls(
        &mut self,
        ctx: &egui::Context,
        rect: Rect,
        pal: &Palette,
        bounds: IBox,
        gizmo: Rect,
        atmo: Rect,
    ) {
        let s = self.locale.strings();
        let lo = bounds.min.y;
        let hi = bounds.max.y;
        let cut = &mut self.cutaway;
        let reset = !cut.active();
        let mut range = cut.range.unwrap_or([lo, hi]).map(|y| y.clamp(lo, hi));
        if reset {
            range = [lo, hi];
        }
        let cutaway_h = ctx
            .memory(|m| m.area_rect(egui::Id::unique("y_cutaway")))
            .map_or(68.0, |r| r.height());
        let top_limit = atmo.bottom() + 8.0;
        let bottom_limit = rect.bottom() - 12.0;
        let (anchor_pos, pivot) = if bottom_limit - top_limit >= cutaway_h {
            (
                egui::pos2(rect.right() - 12.0, top_limit),
                egui::Align2::RIGHT_TOP,
            )
        } else {
            (
                egui::pos2(gizmo.left() - 8.0, gizmo.top()),
                egui::Align2::RIGHT_TOP,
            )
        };
        ui_kit::floating(ctx, "y_cutaway", anchor_pos, pivot, rect, pal, |ui| {
            ui.checkbox(&mut cut.enabled, s.cutaway);
            ui.checkbox(&mut cut.guide, s.builder_guide);
            if self.xray_solo_block.is_some() && ui.button(s.clear_isolation).clicked() {
                self.xray_solo_block = None;
            }
            if !cut.active() {
                return;
            }
            ui.horizontal(|ui| {
                let (track, response) =
                    ui.allocate_exact_size(egui::vec2(24.0, 104.0), Sense::click_and_drag());
                let track = track.shrink2(egui::vec2(0.0, 6.0));
                let span = (f64::from(hi) - f64::from(lo)).max(1.0);
                let y_at = |layer| {
                    track.bottom()
                        - ((f64::from(layer) - f64::from(lo)) / span) as f32 * track.height()
                };
                if let Some(pointer) = response.interact_pointer_pos() {
                    let fraction = ((track.bottom() - pointer.y) / track.height()).clamp(0.0, 1.0);
                    let y = (f64::from(lo) + f64::from(fraction) * span).round() as i32;
                    if response.drag_started() || response.clicked() {
                        let upper = (pointer.y - y_at(range[1])).abs();
                        let lower = (pointer.y - y_at(range[0])).abs();
                        cut.dragging = Some(usize::from(
                            upper < lower || (upper == lower && y >= range[1]),
                        ));
                    }
                    if let Some(handle) = cut.dragging {
                        if response.dragged() || response.clicked() {
                            range[handle] = if handle == 0 {
                                y.clamp(lo, range[1])
                            } else {
                                y.clamp(range[0], hi)
                            };
                        }
                    }
                }
                if response.drag_stopped() || response.clicked() {
                    cut.dragging = None;
                }
                let x = track.center().x;
                ui.painter().line_segment(
                    [egui::pos2(x, track.top()), egui::pos2(x, track.bottom())],
                    (2.0, pal.border),
                );
                ui.painter().line_segment(
                    [egui::pos2(x, y_at(range[0])), egui::pos2(x, y_at(range[1]))],
                    (3.0, pal.accent),
                );
                for y in range {
                    ui.painter()
                        .circle_filled(egui::pos2(x, y_at(y)), 5.0, pal.accent);
                }
                ui.vertical(|ui| {
                    ui.label(s.cutaway_max);
                    let min = range[0];
                    ui.add(egui::DragValue::new(&mut range[1]).range(min..=hi));
                    ui.label(s.cutaway_min);
                    let max = range[1];
                    ui.add(egui::DragValue::new(&mut range[0]).range(lo..=max));
                });
            });
            if cut.guide {
                let (up, down) = if ctx.egui_wants_keyboard_input() {
                    (false, false)
                } else {
                    ctx.input(|i| {
                        (
                            i.key_pressed(egui::Key::PageUp),
                            i.key_pressed(egui::Key::PageDown),
                        )
                    })
                };
                let up = ui
                    .add_enabled(range[1] < hi, egui::Button::new(s.layer_up))
                    .clicked()
                    || up;
                let down = ui
                    .add_enabled(range[1] > lo, egui::Button::new(s.layer_down))
                    .clicked()
                    || down;
                range[1] = range[1]
                    .saturating_add(i32::from(up) - i32::from(down))
                    .clamp(lo, hi);
                range[0] = range[0].min(range[1]);
            }
        });
        cut.range = Some(range);
        if cut.guide {
            let y = range[1];
            if cut
                .counts
                .as_ref()
                .is_none_or(|counts| counts.revision != self.project.revision || counts.y != y)
            {
                cut.counts = Some(LayerCounts {
                    revision: self.project.revision,
                    y,
                    blocks: self
                        .project
                        .world
                        .as_ref()
                        .map_or_else(Default::default, |world| {
                            cantera_render::layer_material_counts(world, y)
                        }),
                });
            }
            if let Some(counts) = &cut.counts {
                let catalog = cantera_core::catalog::active();
                ui_kit::floating(
                    ctx,
                    "builder_materials",
                    rect.left_bottom() + egui::vec2(64.0, -12.0),
                    egui::Align2::LEFT_BOTTOM,
                    rect,
                    pal,
                    |ui| {
                        ui.strong(format!("{} · Y {y}", s.layer_materials));
                        egui::ScrollArea::vertical()
                            .max_height((rect.height() * 0.25).max(48.0))
                            .show(ui, |ui| {
                                if counts.blocks.is_empty() {
                                    ui.weak(s.empty_layers_title);
                                }
                                for (block, count) in &counts.blocks {
                                    let block = catalog
                                        .names()
                                        .display_block(&block.name(), self.locale.ui_lang());
                                    ui.label(format!("{count} × {block}"));
                                }
                            });
                    },
                );
            }
        }
    }
}
