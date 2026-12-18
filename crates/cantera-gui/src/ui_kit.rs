//! Small stateless widgets and painters shared by the app's panels.

use crate::logo::{self, Part};
use crate::theme::{Palette, ICONS, SEMIBOLD};
use cantera_core::StateChip;
use eframe::egui::{self, Color32, FontFamily, Rect, Response, RichText, Ui};

/// Vertical two-color gradient covering `rect`: one quad, colors per vertex.
pub fn gradient_mesh(rect: Rect, top: Color32, bottom: Color32) -> egui::Mesh {
    let mut m = egui::Mesh::default();
    m.colored_vertex(rect.left_top(), top);
    m.colored_vertex(rect.right_top(), top);
    m.colored_vertex(rect.right_bottom(), bottom);
    m.colored_vertex(rect.left_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    m
}

/// Triangles of every logo polygon, computed once.
static LOGO_TRIANGLES: std::sync::LazyLock<Vec<Vec<[usize; 3]>>> = std::sync::LazyLock::new(|| {
    logo::POLYGONS
        .iter()
        .map(|(_, p)| logo::triangles(p))
        .collect()
});

/// The logo's polygons fitted into `rect`.
pub fn logo_mesh(rect: Rect, body: Color32, block: Color32) -> egui::Mesh {
    let f = logo::fit(
        glam::Vec2::new(rect.min.x, rect.min.y),
        glam::Vec2::new(rect.width(), rect.height()),
    );
    let mut m = egui::Mesh::default();
    for ((part, poly), tris) in logo::POLYGONS.iter().zip(LOGO_TRIANGLES.iter()) {
        let color = match part {
            Part::Body => body,
            Part::Block => block,
        };
        let base = m.vertices.len() as u32;
        for &p in *poly {
            let v = f(p);
            m.colored_vertex(egui::pos2(v.x, v.y), color);
        }
        for t in tris {
            m.add_triangle(base + t[0] as u32, base + t[1] as u32, base + t[2] as u32);
        }
    }
    m
}

pub fn paint_logo(painter: &egui::Painter, rect: Rect, body: Color32, block: Color32) {
    painter.add(logo_mesh(rect, body, block));
}

/// Collapsible panel section with a semibold title and optional Phosphor icon.
pub fn section<R>(
    ui: &mut Ui,
    id: &str,
    title: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui) -> R,
) {
    section_with_icon(ui, id, None, title, default_open, body);
}

/// Collapsible panel section with an optional leading Phosphor glyph.
pub fn section_with_icon<R>(
    ui: &mut Ui,
    id: &str,
    icon_glyph: Option<&str>,
    title: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui) -> R,
) {
    if icon_glyph.is_none() {
        egui::CollapsingHeader::new(RichText::new(title).family(FontFamily::Name(SEMIBOLD.into())))
            .id_salt(id)
            .default_open(default_open)
            .show(ui, body);
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    if let Some(g) = icon_glyph {
        job.append(
            &format!("{g} "),
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(14.0, FontFamily::Name(ICONS.into())),
                ..Default::default()
            },
        );
    }
    job.append(
        title,
        0.0,
        egui::TextFormat {
            font_id: egui::FontId::new(14.0, FontFamily::Name(SEMIBOLD.into())),
            ..Default::default()
        },
    );
    egui::CollapsingHeader::new(job)
        .id_salt(id)
        .default_open(default_open)
        .show(ui, body);
}

/// Monospaced tabular numbers for counters, coordinates and timings so digits
/// never jitter horizontally as values change.
pub fn num_text(s: impl Into<String>) -> RichText {
    RichText::new(s.into()).family(FontFamily::Monospace)
}

/// Filled scrubby slider with drag-to-scrub, numeric value, and optional quick chips.
pub fn scrubby_slider(
    ui: &mut Ui,
    pal: &Palette,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    quick_chips: &[u32],
) -> bool {
    let mut changed = false;
    let min = *range.start();
    let max = (*range.end()).max(min + 1);
    ui.horizontal(|ui| {
        if !label.is_empty() {
            ui.label(label);
        }
        let avail = ui.available_width().clamp(90.0, 180.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(avail, 22.0), egui::Sense::drag());
        let frac = ((*value).clamp(min, max) - min) as f32 / (max - min) as f32;
        ui.painter().rect_filled(rect, 4, pal.bg_sunken);
        let fill_rect =
            Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height()));
        ui.painter().rect_filled(fill_rect, 4, pal.accent_soft);
        ui.painter().rect_stroke(
            rect,
            4,
            (
                1.0,
                if resp.hovered() {
                    pal.accent
                } else {
                    pal.border
                },
            ),
            egui::StrokeKind::Inside,
        );
        if resp.dragged() {
            let delta = resp.drag_delta().x;
            let step = ((max - min) as f32 / rect.width().max(1.0)).max(0.25);
            let next = ((*value as f32 + delta * step).round() as i64).clamp(min as i64, max as i64)
                as u32;
            if next != *value {
                *value = next;
                changed = true;
            }
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            value.to_string(),
            egui::FontId::monospace(12.0),
            pal.text,
        );
    });
    if !quick_chips.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for &chip_val in quick_chips {
                if ui
                    .selectable_label(*value == chip_val, num_text(chip_val.to_string()).small())
                    .clicked()
                    && *value != chip_val
                {
                    *value = chip_val;
                    changed = true;
                }
            }
        });
    }
    changed
}

/// Illustrated empty-state block for panels or tabs without data yet.
pub fn empty_state(ui: &mut Ui, pal: &Palette, glyph: &str, title: &str, hint: &str) {
    let avail_h = ui.available_height();
    if avail_h < 48.0 {
        ui.centered_and_justified(|ui| {
            let resp = ui.horizontal(|ui| {
                ui.label(icon(glyph).size(15.0).color(pal.text_weak));
                ui.label(
                    RichText::new(title)
                        .small()
                        .family(FontFamily::Name(SEMIBOLD.into()))
                        .color(pal.text),
                );
            });
            if !hint.is_empty() {
                resp.response.on_hover_text(hint);
            }
        });
        return;
    }
    if avail_h < 110.0 {
        ui.vertical_centered(|ui| {
            ui.add_space(((avail_h - 46.0) * 0.5).max(2.0));
            ui.horizontal(|ui| {
                ui.label(icon(glyph).size(18.0).color(pal.text_weak));
                ui.label(
                    RichText::new(title)
                        .family(FontFamily::Name(SEMIBOLD.into()))
                        .color(pal.text),
                );
            });
            if !hint.is_empty() {
                ui.add(egui::Label::new(RichText::new(hint).small().color(pal.text_weak)).wrap());
            }
        });
        return;
    }
    ui.vertical_centered(|ui| {
        ui.add_space(16.0);
        ui.label(icon(glyph).size(28.0).color(pal.text_weak));
        ui.add_space(6.0);
        ui.label(
            RichText::new(title)
                .family(FontFamily::Name(SEMIBOLD.into()))
                .color(pal.text),
        );
        if !hint.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(hint).small().color(pal.text_weak));
        }
        ui.add_space(12.0);
    });
}

/// A dock heading with its actions aligned to the right of the title.
pub fn panel_header(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), panel_header_height(ui)),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            actions(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(title).heading()).truncate());
            });
        },
    );
}

pub fn panel_header_height(ui: &Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Heading)
        .max(ui.spacing().interact_size.y)
}

pub fn project_intro(
    ui: &mut Ui,
    pal: &Palette,
    title: &str,
    hint: &str,
    paint_mark: impl FnOnce(&egui::Painter, Rect),
) {
    ui.vertical_centered(|ui| {
        let (mark, _) = ui.allocate_exact_size(egui::Vec2::splat(88.0), egui::Sense::hover());
        paint_mark(ui.painter(), mark);
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(title).heading().color(pal.text)).truncate())
            .on_hover_text(title);
        ui.label(RichText::new(hint).small().color(pal.text_weak));
    });
}

/// A rounded card that floats over the viewport (tool rail, option pill,
/// banners). `pivot` says which corner of the card sits at `pos`; the card
/// never leaves `bounds`.
pub fn floating<R>(
    ctx: &egui::Context,
    id: &str,
    pos: egui::Pos2,
    pivot: egui::Align2,
    bounds: Rect,
    pal: &Palette,
    body: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let id = egui::Id::unique(id);
    // Place by last frame's size; a card wider than `bounds` starts at their
    // left edge (egui's own constrain would centre the overflow).
    let size = ctx
        .memory(|m| m.area_rect(id))
        .map_or(egui::Vec2::ZERO, |r| r.size());
    let want = pivot.anchor_size(pos, size).min;
    let left_top = egui::pos2(
        want.x.min(bounds.right() - size.x).max(bounds.left()),
        want.y.min(bounds.bottom() - size.y).max(bounds.top()),
    );
    let anim = ctx.animate_bool_with_time(id.with("appear"), true, 0.14);
    let alpha = (pal.card_opacity.clamp(0.88, 0.96) * 255.0 * anim).round() as u8;
    let fill = Color32::from_rgba_unmultiplied(
        pal.card_elevated.r(),
        pal.card_elevated.g(),
        pal.card_elevated.b(),
        alpha,
    );
    let bevel = if pal.is_light {
        Color32::from_white_alpha(90)
    } else {
        Color32::from_white_alpha(20)
    };
    egui::Area::new(id)
        // Middle, like windows: a window opened later stacks above the card.
        .order(egui::Order::Middle)
        .fixed_pos(left_top)
        .constrain_to(bounds.intersect(ctx.content_rect()))
        .constrain(false)
        .show(ctx, |ui| {
            let resp = egui::Frame::new()
                .fill(fill)
                .stroke((1.0, pal.border))
                .corner_radius(8)
                .inner_margin(6)
                .shadow(egui::Shadow {
                    offset: [0, 6],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha((70.0 * anim).round() as u8),
                })
                .show(ui, body);
            let r = resp.response.rect;
            ui.painter().line_segment(
                [
                    egui::pos2(r.left() + 8.0, r.top() + 1.0),
                    egui::pos2(r.right() - 8.0, r.top() + 1.0),
                ],
                (1.0, bevel),
            );
            resp.inner
        })
}

/// An icon glyph in the icon font family, so Inter's own private-use
/// glyphs never stand in for it.
pub fn icon(glyph: &str) -> RichText {
    RichText::new(glyph).family(FontFamily::Name(ICONS.into()))
}

/// The one orange call to action on a screen.
pub fn primary_button(ui: &mut Ui, pal: &Palette, glyph: Option<&str>, label: &str) -> Response {
    let text = RichText::new(label).color(pal.accent_text).strong();
    let button = match glyph {
        Some(g) => egui::Button::new((icon(g).color(pal.accent_text), text)),
        None => egui::Button::new(text),
    };
    ui.add(button.fill(pal.accent))
}

/// Square 32 px icon button; orange when `selected`.
pub fn icon_button(
    ui: &mut Ui,
    pal: &Palette,
    glyph: &str,
    selected: bool,
    tooltip: &str,
) -> Response {
    let mut text = self::icon(glyph).size(18.0);
    if selected {
        text = text.color(pal.accent_text);
    }
    let mut button = egui::Button::new(text).min_size(egui::vec2(32.0, 32.0));
    if selected {
        button = button.fill(pal.accent);
    }
    ui.add(button).on_hover_text(tooltip)
}

/// Small rounded label.
pub fn chip(
    ui: &mut Ui,
    glyph: Option<&str>,
    text: &str,
    fill: Color32,
    text_color: Color32,
) -> Response {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if let Some(g) = glyph {
                ui.label(icon(g).small().color(text_color));
            }
            ui.label(RichText::new(text).small().color(text_color));
        })
        .response
}

/// Human-readable block name followed by compact state property chips.
pub fn block_label_with_chips(
    ui: &mut Ui,
    pal: &Palette,
    name: &str,
    chips: &[StateChip],
) -> Response {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(name);
        for c in chips {
            chip(ui, None, &c.label, pal.widget, pal.text_weak)
                .on_hover_text(format!("{}={}", c.key, c.value));
        }
    })
    .response
}

/// Smoothly animates a sliding tab indicator X coordinate over ~150 ms.
pub fn animate_tab_x(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target_x: f32,
) -> f32 {
    ctx.animate_value_with_time(egui::Id::unique(id), target_x, 0.15)
}

/// Smoothly animates a 0..1 progress/percentage bar value over ~140 ms.
pub fn animate_fraction(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    target: f32,
) -> f32 {
    ctx.animate_value_with_time(egui::Id::unique(id), target.clamp(0.0, 1.0), 0.14)
}

/// Smoothly animates hover elevation (0.0..=1.0) over ~120 ms.
pub fn animate_hover_lift(
    ctx: &egui::Context,
    id: impl std::hash::Hash + std::fmt::Debug,
    hovered: bool,
) -> f32 {
    ctx.animate_bool_with_time(egui::Id::unique(id), hovered, 0.12)
}

/// Returns a gentle 0.45..=1.0 pulse factor when a background job is active,
/// requesting repaints only while `active` is true (zero idle cost).
pub fn job_pulse(ctx: &egui::Context, active: bool) -> f32 {
    if !active {
        return 1.0;
    }
    ctx.request_repaint();
    let t = ctx.input(|i| i.time) as f32;
    0.725 + 0.275 * (t * 4.0).sin()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Pos2};

    #[test]
    fn floating_cards_stay_below_windows() {
        // Windows live in Order::Middle; a card in Foreground would cover them.
        let ctx = egui::Context::default();
        let pal = crate::theme::ThemeMode::Dark.palette();
        let mut order = None;
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let r = floating(
                ui.ctx(),
                "card",
                Pos2::ZERO,
                egui::Align2::LEFT_TOP,
                Rect::EVERYTHING,
                &pal,
                |_| {},
            );
            order = Some(r.response.layer_id.order);
        });
        out.textures_delta.clear();
        assert_eq!(order, Some(egui::Order::Middle));
    }

    #[test]
    fn floating_card_stays_inside_bounds() {
        // A card wider than its bounds starts at their left edge instead of
        // spilling over whatever sits left of them (the tool rail).
        let ctx = egui::Context::default();
        let pal = crate::theme::ThemeMode::Dark.palette();
        let bounds = Rect::from_min_max(pos2(100.0, 0.0), pos2(300.0, 400.0));
        let mut rect = Rect::NOTHING;
        let mut clip = Rect::NOTHING;
        for _ in 0..3 {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let r = floating(
                    ui.ctx(),
                    "wide",
                    bounds.center_top(),
                    egui::Align2::CENTER_TOP,
                    bounds,
                    &pal,
                    |ui| {
                        clip = ui.clip_rect();
                        ui.allocate_exact_size(egui::vec2(400.0, 20.0), egui::Sense::hover());
                    },
                );
                rect = r.response.rect;
            });
            out.textures_delta.clear();
        }
        assert!(rect.left() >= bounds.left(), "{rect:?}");
        assert!(bounds.contains_rect(clip), "card clips to {clip:?}");
    }

    #[test]
    fn gradient_is_one_quad() {
        let (top, bottom) = (Color32::RED, Color32::BLUE);
        let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0));
        let m = gradient_mesh(rect, top, bottom);
        assert_eq!(m.vertices.len(), 4);
        assert_eq!(m.indices.len(), 6);
        for v in &m.vertices {
            let want = if v.pos.y == rect.top() { top } else { bottom };
            assert_eq!(v.color, want, "{:?}", v.pos);
        }
    }

    #[test]
    fn logo_mesh_stays_in_rect() {
        let (body, block) = (Color32::WHITE, Color32::RED);
        let rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(74.0, 60.0));
        let m = logo_mesh(rect, body, block);
        let inside = |p: Pos2| rect.expand(0.01).contains(p);
        assert!(m.vertices.iter().all(|v| inside(v.pos)));
        assert!(m
            .vertices
            .iter()
            .all(|v| v.color == body || v.color == block));
        assert!(m.vertices.iter().any(|v| v.color == body));
        assert!(m.vertices.iter().any(|v| v.color == block));
        assert!(!m.indices.is_empty());
    }

    #[test]
    fn tabular_numbers_keep_constant_advance_width() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut widths = [0.0_f32; 2];
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let r1 = ui.label(num_text("1 111"));
            let r2 = ui.label(num_text("8 888"));
            widths = [r1.rect.width(), r2.rect.width()];
        });
        out.textures_delta.clear();
        assert!(
            (widths[0] - widths[1]).abs() <= 0.1,
            "tabular widths differed: {widths:?}"
        );
    }
}
