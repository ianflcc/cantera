use crate::app::*;
use crate::settings::{MaterialViewMode, QuantityUnit};
use crate::state::{filter_counts_localized, materials_text};
use crate::theme::Palette;
use crate::ui::catalog::{toggle_favorite, BlockFamily, CatalogTarget};
use crate::ui::dialogs::adaptive_columns;
use crate::ui_kit;
use crate::view::render::NO_HIGHLIGHT;
use cantera_core::format_count;
use cantera_world::BlockId;
use eframe::egui::{self, Color32, Rect, Sense};
use std::collections::BTreeMap;

const MATERIAL_ACTIONS_HEIGHT: f32 = 26.0;

fn material_content_height(swatch_size: f32) -> f32 {
    (swatch_size + 8.0).max(MATERIAL_ROW)
}

pub fn stack_size_for_block(id: &str) -> u64 {
    let base = id
        .split('[')
        .next()
        .unwrap_or(id)
        .strip_prefix("minecraft:")
        .unwrap_or(id);
    if base.ends_with("_sign") || base.ends_with("_banner") {
        16
    } else {
        64
    }
}

pub fn format_compact_quantity(count: u64, id: &str, unit: QuantityUnit) -> String {
    let stack = stack_size_for_block(id);
    let short_num = |n: u64| {
        if n < 10_000 {
            n.to_string()
        } else if n < 100_000 {
            format!("{:.1}k", n as f64 / 1_000.0)
        } else if n < 1_000_000 {
            format!("{}k", n / 1_000)
        } else {
            format!("{:.1}M", n as f64 / 1_000_000.0)
        }
    };
    match unit {
        QuantityUnit::Blocks => short_num(count),
        QuantityUnit::Stacks64 => {
            let st = count / stack;
            if st == 0 {
                (count % stack).to_string()
            } else if st < 1_000 {
                format!("{st}st")
            } else {
                format!("{}st", short_num(st))
            }
        }
        QuantityUnit::Shulkers1728 => {
            let shulker = 27 * stack;
            let sh = count / shulker;
            let st = (count % shulker) / stack;
            if sh > 0 {
                format!("{sh}sh")
            } else if st > 0 {
                format!("{st}st")
            } else {
                (count % stack).to_string()
            }
        }
    }
}

pub fn format_quantity(count: u64, id: &str, unit: QuantityUnit) -> String {
    let stack = stack_size_for_block(id);
    match unit {
        QuantityUnit::Blocks => format_count(count),
        QuantityUnit::Stacks64 => {
            let st = count / stack;
            let rem = count % stack;
            if st == 0 {
                format_count(rem)
            } else if rem == 0 {
                format!("{st} st")
            } else {
                format!("{st} st + {rem}")
            }
        }
        QuantityUnit::Shulkers1728 => {
            let shulker = 27 * stack;
            let sh = count / shulker;
            let rem_after_sh = count % shulker;
            let st = rem_after_sh / stack;
            let rem = rem_after_sh % stack;
            let mut parts = Vec::new();
            if sh > 0 {
                parts.push(format!("{sh} sh"));
            }
            if st > 0 {
                parts.push(format!("{st} st"));
            }
            if rem > 0 || parts.is_empty() {
                parts.push(format_count(rem));
            }
            parts.join(" + ")
        }
    }
}

pub type FamilyGroup<'a> = (BlockFamily, u64, Vec<&'a (String, u64)>);

pub fn group_counts_by_family<'a>(rows: &[&'a (String, u64)]) -> Vec<FamilyGroup<'a>> {
    let catalog = cantera_core::catalog::active();
    let mut map: BTreeMap<usize, FamilyGroup<'a>> = BTreeMap::new();
    for &item in rows {
        let fam = catalog
            .get(&item.0)
            .map(BlockFamily::classify)
            .unwrap_or(BlockFamily::Other);
        let idx = BlockFamily::ALL
            .iter()
            .position(|f| *f == fam)
            .unwrap_or(BlockFamily::ALL.len() - 1);
        let entry = map.entry(idx).or_insert_with(|| (fam, 0, Vec::new()));
        entry.1 += item.1;
        entry.2.push(item);
    }
    map.into_values().collect()
}

impl CanteraApp {
    pub(crate) fn materials_panel(&mut self, ui: &mut egui::Ui, intro_top: f32) {
        let s = self.locale.strings();
        let lang = self.locale.ui_lang();
        let pal = self.pal();
        let counts = self.project.counts.clone();
        let has_world = self.project.world.is_some();
        let catalog = cantera_core::catalog::active();
        let names = catalog.names();

        ui_kit::panel_header(ui, s.materials, |ui| {
            if ui
                .small_button(ui_kit::icon(egui_phosphor::regular::CARET_RIGHT))
                .on_hover_text(s.collapse_panel)
                .clicked()
            {
                self.layout.right_open = false;
            }
            if has_world
                && ui
                    .small_button(ui_kit::icon(egui_phosphor::regular::COPY))
                    .on_hover_text(s.copy_list)
                    .clicked()
            {
                ui.ctx().copy_text(materials_text(&counts));
            }
        });
        if !has_world {
            ui.add_space((intro_top - ui.next_widget_position().y).max(0.0));
            ui_kit::project_intro(
                ui,
                &pal,
                s.nothing_converted,
                s.empty_materials_hint,
                |p, r| {
                    p.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        egui_phosphor::regular::STACK,
                        egui::FontId::new(34.0, egui::FontFamily::Name(crate::theme::ICONS.into())),
                        pal.text_weak,
                    );
                },
            );
            return;
        }
        let excluded = self.project.grid.exclude.len();
        if excluded > 0 {
            ui.horizontal(|ui| {
                ui.weak(format!("{}: {excluded}", s.excluded_palette));
                if ui.small_button(s.restore_btn).clicked() && self.project.include_all() {
                    self.request_convert(false);
                }
            });
        }

        ui.add(
            egui::TextEdit::singleline(&mut self.materials_query)
                .hint_text(s.search_hint)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            let is_list = self.material_view_mode == MaterialViewMode::List;
            if ui
                .selectable_label(is_list, ui_kit::icon(egui_phosphor::regular::LIST))
                .on_hover_text(s.view_list)
                .clicked()
            {
                self.material_view_mode = MaterialViewMode::List;
            }
            if ui
                .selectable_label(!is_list, ui_kit::icon(egui_phosphor::regular::GRID_FOUR))
                .on_hover_text(s.view_grid)
                .clicked()
            {
                self.material_view_mode = MaterialViewMode::Grid;
            }
            ui.spacing_mut().slider_width = 64.0;
            ui.add(egui::Slider::new(&mut self.swatch_size, 20.0..=72.0).show_value(false));
            egui::ComboBox::from_id_salt("qty_unit")
                .width(74.0)
                .selected_text(match self.quantity_unit {
                    QuantityUnit::Blocks => s.unit_blocks,
                    QuantityUnit::Stacks64 => s.unit_stacks,
                    QuantityUnit::Shulkers1728 => s.unit_shulkers,
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.quantity_unit,
                        QuantityUnit::Blocks,
                        s.unit_blocks,
                    );
                    ui.selectable_value(
                        &mut self.quantity_unit,
                        QuantityUnit::Stacks64,
                        s.unit_stacks,
                    );
                    ui.selectable_value(
                        &mut self.quantity_unit,
                        QuantityUnit::Shulkers1728,
                        s.unit_shulkers,
                    );
                });
            ui.toggle_value(
                &mut self.group_by_family,
                ui_kit::icon(egui_phosphor::regular::FOLDERS),
            )
            .on_hover_text(s.group_by_family);
            ui.toggle_value(
                &mut self.checklist_mode,
                ui_kit::icon(egui_phosphor::regular::CHECK_SQUARE),
            )
            .on_hover_text(s.checklist_mode);
        });

        if self.checklist_mode && self.project.total > 0 {
            let gathered: u64 = counts
                .iter()
                .filter(|(id, _)| self.project.checklist.contains(id))
                .map(|(_, n)| *n)
                .sum();
            let frac = gathered as f32 / self.project.total as f32;
            ui.add(egui::ProgressBar::new(frac).fill(pal.accent).text(format!(
                "{}: {} / {}",
                s.checklist_progress,
                format_count(gathered),
                format_count(self.project.total)
            )));
        }

        let rows = filter_counts_localized(&counts, &self.materials_query, names, lang);
        if rows.len() < counts.len() {
            ui.weak(format!(
                "{} {} {} {}",
                rows.len(),
                s.of_blocks_count,
                counts.len(),
                s.section_blocks.to_lowercase()
            ));
        }
        ui.separator();

        let most = counts.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1);
        let converted = !self.project.path.as_deref().is_some_and(is_schematic);
        let ctx = ui.ctx().clone();
        let mut clicked = None;
        let mut action_replace: Option<String> = None;
        let mut action_exclude: Option<String> = None;
        let mut action_highlight: Option<u32> = None;
        let mut hovered_block = None;
        let mut isolate = None;
        let mut action_use_brush: Option<String> = None;
        let mut action_toggle_fav: Option<String> = None;
        let mut action_copy_id: Option<String> = None;

        ui.spacing_mut().item_spacing.y = 2.0;

        if self.group_by_family {
            let groups = group_counts_by_family(&rows);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for (fam, subtotal, items) in groups {
                        let header = format!(
                            "{} {} ({})",
                            fam.icon(),
                            fam.label(s),
                            format_count(subtotal)
                        );
                        egui::CollapsingHeader::new(header)
                            .id_salt(("mat_fam", fam as u8))
                            .default_open(true)
                            .show(ui, |ui| {
                                for &(id, n) in &items {
                                    let display = names.display_block(id, lang);
                                    let qty = format_quantity(*n, id, self.quantity_unit);
                                    let selected = self.selected.as_deref() == Some(id.as_str());
                                    let share = *n as f32 / most as f32;
                                    let thumb = self.thumbs.get(&ctx, id);
                                    let mut checked = self.project.checklist.contains(id);
                                    if self.checklist_mode
                                        && ui.checkbox(&mut checked, "").changed()
                                    {
                                        if checked {
                                            self.project.checklist.insert(id.clone());
                                        } else {
                                            self.project.checklist.remove(id);
                                        }
                                    }
                                    let r = self.render_material_list_item(
                                        ui,
                                        &ctx,
                                        &pal,
                                        id,
                                        &display,
                                        &qty,
                                        share,
                                        selected,
                                        converted,
                                        thumb,
                                        &mut action_replace,
                                        &mut action_exclude,
                                        &mut action_highlight,
                                        &mut isolate,
                                        &mut action_use_brush,
                                        &mut action_toggle_fav,
                                        &mut action_copy_id,
                                    );
                                    if r.contains_pointer() {
                                        hovered_block = self.block_ref(id);
                                    }
                                    if r.clicked() {
                                        clicked = Some(id.clone());
                                    }
                                }
                            });
                    }
                });
        } else {
            match self.material_view_mode {
                MaterialViewMode::List => {
                    let row_h = material_content_height(self.swatch_size) + MATERIAL_ACTIONS_HEIGHT;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, rows.len(), |ui, range| {
                            for (id, n) in &rows[range] {
                                let display = names.display_block(id, lang);
                                let qty = format_quantity(*n, id, self.quantity_unit);
                                let selected = self.selected.as_deref() == Some(id.as_str());
                                let share = *n as f32 / most as f32;
                                let thumb = self.thumbs.get(&ctx, id);
                                ui.horizontal(|ui| {
                                    if self.checklist_mode {
                                        let mut checked = self.project.checklist.contains(id);
                                        if ui.checkbox(&mut checked, "").changed() {
                                            if checked {
                                                self.project.checklist.insert(id.clone());
                                            } else {
                                                self.project.checklist.remove(id);
                                            }
                                        }
                                    }
                                    let r = self.render_material_list_item(
                                        ui,
                                        &ctx,
                                        &pal,
                                        id,
                                        &display,
                                        &qty,
                                        share,
                                        selected,
                                        converted,
                                        thumb,
                                        &mut action_replace,
                                        &mut action_exclude,
                                        &mut action_highlight,
                                        &mut isolate,
                                        &mut action_use_brush,
                                        &mut action_toggle_fav,
                                        &mut action_copy_id,
                                    );
                                    if r.contains_pointer() {
                                        hovered_block = self.block_ref(id);
                                    }
                                    if r.clicked() {
                                        clicked = Some(id.clone());
                                    }
                                });
                            }
                        });
                }
                MaterialViewMode::Grid => {
                    let text_h = 14.0;
                    let cell_w = self.swatch_size.max(36.0) + 12.0;
                    let cell_h = self.swatch_size.max(28.0) + 8.0 + text_h;
                    let spacing = ui.spacing().item_spacing.x;
                    let cols = adaptive_columns(ui.available_width(), cell_w, spacing);
                    let row_count = rows.len().div_ceil(cols);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show_rows(ui, cell_h + 2.0, row_count, |ui, range| {
                            for r_idx in range {
                                ui.horizontal(|ui| {
                                    for (id, n) in rows.iter().skip(r_idx * cols).take(cols) {
                                        let selected =
                                            self.selected.as_deref() == Some(id.as_str());
                                        let (rect, resp) = ui.allocate_exact_size(
                                            egui::vec2(cell_w, cell_h),
                                            Sense::click(),
                                        );
                                        let bg = if selected {
                                            pal.accent_soft
                                        } else if resp.hovered() {
                                            pal.widget_hover
                                        } else {
                                            pal.card_elevated
                                        };
                                        ui.painter().rect_filled(rect, 5, bg);
                                        if selected {
                                            ui.painter().rect_stroke(
                                                rect,
                                                5,
                                                (1.5, pal.accent),
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                        let thumb_area_h = rect.height() - text_h;
                                        let thumb_rect = Rect::from_center_size(
                                            egui::pos2(
                                                rect.center().x,
                                                rect.top() + thumb_area_h * 0.5,
                                            ),
                                            egui::vec2(self.swatch_size, self.swatch_size),
                                        );
                                        if let Some(tex) = self.thumbs.get(&ctx, id) {
                                            ui.painter().image(
                                                tex.id(),
                                                thumb_rect,
                                                Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            self.paint_swatch(ui, thumb_rect, id);
                                        }
                                        let qty_short =
                                            format_compact_quantity(*n, id, self.quantity_unit);
                                        let qty_full = format_quantity(*n, id, self.quantity_unit);
                                        let text_clip = rect.shrink2(egui::vec2(2.0, 0.0));
                                        ui.painter().with_clip_rect(text_clip).text(
                                            egui::pos2(rect.center().x, rect.bottom() - 2.0),
                                            egui::Align2::CENTER_BOTTOM,
                                            qty_short,
                                            egui::FontId::monospace(10.0),
                                            pal.text_weak,
                                        );
                                        let block = self.block_ref(id);
                                        if resp.contains_pointer() {
                                            hovered_block = block;
                                        }
                                        if let Some(block) = block.filter(|&block| {
                                            resp.contains_pointer()
                                                || self.xray_solo_block == Some(block)
                                        }) {
                                            let button = Rect::from_min_size(
                                                rect.right_top() - egui::vec2(22.0, -2.0),
                                                egui::vec2(20.0, 18.0),
                                            );
                                            let mut btn_ui = ui
                                                .new_child(egui::UiBuilder::new().max_rect(button));
                                            if self.isolate_button(&mut btn_ui, block) {
                                                isolate = Some(block);
                                            }
                                        }
                                        let display = names.display_block(id, lang);
                                        resp.clone().on_hover_ui(|ui| {
                                            ui.strong(&display);
                                            ui.monospace(id);
                                            ui.label(qty_full);
                                        });
                                        resp.context_menu(|ui| {
                                            if ui.button(s.replace_btn).clicked() {
                                                action_replace = Some(id.clone());
                                                ui.close();
                                            }
                                            if ui.button(s.use_in_brush).clicked() {
                                                action_use_brush = Some(id.clone());
                                                ui.close();
                                            }
                                            if ui.button(s.copy_id).clicked() {
                                                action_copy_id = Some(id.clone());
                                                ui.close();
                                            }
                                        });
                                        if resp.clicked() {
                                            clicked = Some(id.clone());
                                        }
                                    }
                                });
                            }
                        });
                }
            }
        }

        if let Some(id) = clicked {
            self.select_material(id);
        }
        if let Some(id) = action_replace {
            self.catalog.open(
                CatalogTarget::ReplaceMaterial { from: id.clone() },
                Some(&id),
            );
        }
        if let Some(id) = action_exclude {
            if self.project.exclude(&id) {
                if self.selected.as_deref() == Some(id.as_str()) {
                    self.selected = None;
                }
                self.request_convert(false);
            }
        }
        self.hover_highlight_block = hovered_block;
        self.held_xray_block = ui
            .input(|i| i.modifiers.alt)
            .then_some(hovered_block)
            .flatten();
        if let Some(block) = isolate {
            self.xray_solo_block = (self.xray_solo_block != Some(block)).then_some(block);
        }
        if let Some(r_id) = action_highlight {
            self.highlight = if self.highlight == r_id {
                NO_HIGHLIGHT
            } else {
                r_id
            };
        }
        if let Some(id) = action_use_brush {
            self.active = Some(id);
        }
        if let Some(id) = action_toggle_fav {
            toggle_favorite(&mut self.favorite_blocks, &id);
        }
        if let Some(id) = action_copy_id {
            ui.ctx().copy_text(id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_material_list_item(
        &self,
        ui: &mut egui::Ui,
        _ctx: &egui::Context,
        pal: &Palette,
        id: &str,
        display: &str,
        qty: &str,
        share: f32,
        selected: bool,
        converted: bool,
        thumb: Option<egui::TextureHandle>,
        action_replace: &mut Option<String>,
        action_exclude: &mut Option<String>,
        action_highlight: &mut Option<u32>,
        isolate: &mut Option<u32>,
        action_use_brush: &mut Option<String>,
        action_toggle_fav: &mut Option<String>,
        action_copy_id: &mut Option<String>,
    ) -> egui::Response {
        let s = self.locale.strings();
        let row = material_row_sized(
            ui,
            pal,
            display,
            qty,
            share,
            selected,
            self.swatch_size,
            |ui, rect| {
                if let Some(tex) = &thumb {
                    ui.painter().image(
                        tex.id(),
                        rect,
                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                } else {
                    self.paint_swatch(ui, rect, id);
                }
            },
        );
        // The action strip has a fixed height so hovering does not move the list.
        if row.contains_pointer()
            || selected
            || self
                .xray_solo_block
                .is_some_and(|b| Some(b) == self.block_ref(id))
        {
            let b_ref = self.block_ref(id);
            let is_hi = b_ref.is_some() && b_ref == Some(self.highlight);
            let btn_rect = Rect::from_min_max(
                egui::pos2(row.rect.left(), row.rect.bottom() - MATERIAL_ACTIONS_HEIGHT),
                row.rect.right_bottom() - egui::vec2(4.0, 2.0),
            );
            let mut btn_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(btn_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            btn_ui.shrink_clip_rect(btn_rect);
            let spacing = btn_ui.spacing_mut();
            spacing.item_spacing.x = 4.0;
            spacing.interact_size = egui::vec2(22.0, 20.0);
            spacing.button_padding = egui::vec2(3.0, 2.0);
            let ui = &mut btn_ui;
            if converted
                && ui
                    .small_button(ui_kit::icon(egui_phosphor::regular::EYE_SLASH))
                    .on_hover_text(s.exclude_btn)
                    .clicked()
            {
                *action_exclude = Some(id.to_string());
            }
            if ui
                .small_button(ui_kit::icon(egui_phosphor::regular::ARROWS_LEFT_RIGHT))
                .on_hover_text(s.replace_btn)
                .clicked()
            {
                *action_replace = Some(id.to_string());
            }
            if let Some(r_id) = b_ref {
                if self.isolate_button(ui, r_id) {
                    *isolate = Some(r_id);
                }
                if ui
                    .selectable_label(is_hi, ui_kit::icon(egui_phosphor::regular::CROSSHAIR))
                    .on_hover_text(s.highlight_btn)
                    .clicked()
                {
                    *action_highlight = Some(r_id);
                }
            }
        }
        row.clone().on_hover_ui(|ui| {
            if let Some(tex) = &thumb {
                ui.image((tex.id(), egui::vec2(128.0, 128.0)));
            }
            ui.strong(display);
            ui.label(qty);
            ui.monospace(id);
        });
        row.context_menu(|ui| {
            if ui.button(s.copy_id).clicked() {
                *action_copy_id = Some(id.to_string());
                ui.close();
            }
            if ui.button(s.use_in_brush).clicked() {
                *action_use_brush = Some(id.to_string());
                ui.close();
            }
            if ui.button(s.toggle_favorite_tip).clicked() {
                *action_toggle_fav = Some(id.to_string());
                ui.close();
            }
        });
        row
    }

    fn isolate_button(&self, ui: &mut egui::Ui, block: u32) -> bool {
        ui.selectable_label(
            self.xray_solo_block == Some(block),
            ui_kit::icon(egui_phosphor::regular::EYE),
        )
        .on_hover_text(self.locale.strings().isolate_material)
        .clicked()
    }

    /// Top face of a block, from the atlas.
    pub(crate) fn paint_swatch(&self, ui: &egui::Ui, rect: Rect, id: &str) {
        let Some(tex) = &self.atlas_texture else {
            return;
        };
        let r = BlockId::intern(id).index() as usize;
        let Some(uv) = self.uvs.get(r).map(|f| f[2]) else {
            return;
        };
        let uv = Rect::from_min_max(egui::pos2(uv[0], uv[1]), egui::pos2(uv[2], uv[3]));
        ui.painter().image(tex.id(), rect, uv, Color32::WHITE);
    }
}

/// One Materials row across the panel: swatch, the name (cut short with
/// "…", never widening the panel), the count on the right and a thin bar
/// with the block's `share` of the most used one. The whole row clicks.
#[cfg(test)]
pub(crate) fn material_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    id: &str,
    count: u64,
    share: f32,
    selected: bool,
    paint_swatch: impl FnOnce(&egui::Ui, Rect),
) -> egui::Response {
    material_row_sized(
        ui,
        pal,
        short_id(id),
        &format_count(count),
        share,
        selected,
        22.0,
        paint_swatch,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn material_row_sized(
    ui: &mut egui::Ui,
    pal: &Palette,
    display_name: &str,
    count_text: &str,
    share: f32,
    selected: bool,
    swatch_size: f32,
    paint_swatch: impl FnOnce(&egui::Ui, Rect),
) -> egui::Response {
    let row_h = material_content_height(swatch_size);
    let size = egui::vec2(ui.available_width(), row_h + MATERIAL_ACTIONS_HEIGHT);
    let (row, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(row) {
        let p = ui.painter();
        if selected {
            p.rect_filled(row, 4, pal.accent_soft);
        } else if response.hovered() {
            p.rect_filled(row, 4, pal.widget_hover);
        }
        let rect = Rect::from_min_size(row.min, egui::vec2(row.width(), row_h));
        let sw = swatch_size.clamp(18.0, row_h - 6.0);
        let swatch = Rect::from_min_size(
            egui::pos2(rect.left() + 6.0, rect.center().y - sw * 0.5),
            egui::vec2(sw, sw),
        );
        paint_swatch(ui, swatch);
        p.rect_stroke(swatch, 3, (1.0, pal.border), egui::StrokeKind::Outside);

        let name_x = swatch.right() + 8.0;
        let text_right = rect.right() - 8.0;
        let mut count_job = egui::text::LayoutJob::single_section(
            count_text.to_string(),
            egui::TextFormat {
                font_id: egui::FontId::monospace(11.5),
                color: pal.text_weak,
                ..Default::default()
            },
        );
        count_job.wrap =
            egui::text::TextWrapping::truncate_at_width((text_right - name_x).max(0.0));
        let count_galley = p.layout_job(count_job);
        let count_w = count_galley.size().x;
        let count_x = text_right - count_w;
        let name_w = (count_x - 8.0 - name_x).max(0.0);
        let mut job = egui::text::LayoutJob::single_section(
            display_name.to_string(),
            egui::TextFormat {
                font_id: egui::FontId::proportional(13.0),
                color: pal.text,
                ..Default::default()
            },
        );
        job.wrap = egui::text::TextWrapping {
            max_width: name_w,
            max_rows: 1,
            break_anywhere: true,
            ..Default::default()
        };
        let name_galley = p.layout_job(job);
        let text_y = rect.center().y - name_galley.size().y * 0.5 - 1.0;
        if name_w > 0.0 {
            p.galley(egui::pos2(name_x, text_y), name_galley, pal.text);
        }
        if count_x >= name_x {
            p.galley(
                egui::pos2(count_x, rect.center().y - count_galley.size().y * 0.5 - 1.0),
                count_galley,
                pal.text_weak,
            );
        }

        let bar = Rect::from_min_max(
            egui::pos2(name_x, rect.bottom() - 3.5),
            egui::pos2(rect.right() - 8.0, rect.bottom() - 1.5),
        );
        if bar.width() > 2.0 {
            let anim_share =
                crate::ui_kit::animate_fraction(ui.ctx(), ("mat_bar", display_name), share);
            p.rect_filled(
                Rect::from_min_size(bar.min, egui::vec2(bar.width() * anim_share, 2.0)),
                1,
                if selected { pal.accent } else { pal.border },
            );
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_row_keeps_actions_clear_of_quantity() {
        use egui::{pos2, vec2, Event};
        use egui_phosphor::regular::{ARROWS_LEFT_RIGHT, CROSSHAIR, EYE, EYE_SLASH};

        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = CanteraApp::new(&cc);
        let world = std::sync::Arc::new(cantera_world::World::new());
        app.project.world = Some(cantera_world::EditedWorld::new(world));
        let pal = app.pal();
        for (width, swatch_size, quantity) in
            [(300.0, 22.0, "12 sh + 15 st + 23"), (150.0, 72.0, "529")]
        {
            app.swatch_size = swatch_size;
            let bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 160.0));
            let draw = |selected, events| {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(bounds),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let row = app.render_material_list_item(
                            ui,
                            &ctx,
                            &pal,
                            "minecraft:stone",
                            "Stone",
                            quantity,
                            0.5,
                            selected,
                            true,
                            None,
                            &mut None,
                            &mut None,
                            &mut None,
                            &mut None,
                            &mut None,
                            &mut None,
                            &mut None,
                        );
                        assert!(bounds.contains_rect(row.rect));
                    },
                );
                output.textures_delta.clear();
                output
            };
            draw(false, vec![]);
            for selected in [false, true] {
                let pointer = if selected {
                    pos2(-10.0, -10.0)
                } else {
                    pos2(12.0, 12.0)
                };
                let output = draw(selected, vec![Event::PointerMoved(pointer)]);
                let text_bounds = |label: &str| {
                    output
                        .shapes
                        .iter()
                        .find_map(|shape| match &shape.shape {
                            egui::Shape::Text(text) if text.galley.text() == label => {
                                let rect = text.visual_bounding_rect();
                                assert!(
                                    bounds.contains_rect(rect)
                                        && shape.clip_rect.contains_rect(rect),
                                    "{label} is clipped at panel width {width}: {rect:?}"
                                );
                                Some(rect)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {label} at panel width {width}"))
                };
                let count = text_bounds(quantity);
                let mut used = vec![count];
                for icon in [ARROWS_LEFT_RIGHT, CROSSHAIR, EYE, EYE_SLASH] {
                    let rect = text_bounds(icon);
                    assert!(
                        used.iter().all(|other| !rect.intersects(*other)),
                        "{icon} overlaps other row content at width {width}: {rect:?}, {used:?}"
                    );
                    used.push(rect);
                }
            }
        }
    }

    #[test]
    fn dock_content_stays_visible_after_resizing_materials() {
        use egui::{pos2, vec2, Event, Modifiers, PointerButton};

        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = CanteraApp::new(&cc);
        app.first_run = None;
        app.first_run_done = true;
        app.ui_scale = 1.25;
        let mut world = cantera_world::World::new();
        world.set(glam::IVec3::ZERO, BlockId::intern("minecraft:stone"));
        app.project.world = Some(cantera_world::EditedWorld::new(std::sync::Arc::new(world)));
        app.project.path = Some("ui-regression.litematic".into());
        app.project.error = None;

        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 800.0));
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |app: &mut CanteraApp, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| eframe::App::ui(app, ui, &mut frame),
            )
        };
        for _ in 0..16 {
            draw(&mut app, vec![]).textures_delta.clear();
        }
        let edge = pos2(screen.right() - app.layout.right_width + 2.0, 400.0);
        let target = pos2(screen.right() - 180.0, edge.y);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        draw(&mut app, vec![Event::PointerMoved(edge)])
            .textures_delta
            .clear();
        draw(&mut app, vec![button(edge, true)])
            .textures_delta
            .clear();
        draw(&mut app, vec![Event::PointerMoved(target)])
            .textures_delta
            .clear();
        draw(&mut app, vec![button(target, false)])
            .textures_delta
            .clear();
        for _ in 0..3 {
            draw(&mut app, vec![]).textures_delta.clear();
        }
        let mut output = draw(&mut app, vec![]);
        output.textures_delta.clear();
        let strings = app.locale.strings();
        fn collect_text(shape: &egui::Shape, clip: Rect, visible: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        collect_text(shape, clip, visible);
                    }
                }
                egui::Shape::Text(text) if clip.contains_rect(text.visual_bounding_rect()) => {
                    visible.push(text.galley.text().to_string());
                }
                _ => {}
            }
        }
        let mut visible = Vec::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, clipped.clip_rect, &mut visible);
        }
        for expected in [strings.volume_label, strings.search_hint] {
            assert!(
                visible.iter().any(|text| text.contains(expected)),
                "missing visible dock content: {expected}; rendered {visible:?}"
            );
        }
        assert!(
            (app.layout.right_width - 180.0).abs() <= 1.0,
            "width: {}",
            app.layout.right_width
        );
    }

    #[test]
    fn formats_quantities_in_blocks_stacks_and_shulkers() {
        assert_eq!(
            format_quantity(0, "minecraft:stone", QuantityUnit::Blocks),
            "0"
        );
        assert_eq!(
            format_quantity(3500, "minecraft:stone", QuantityUnit::Blocks),
            format_count(3500)
        );
        assert_eq!(
            format_quantity(64, "minecraft:stone", QuantityUnit::Stacks64),
            "1 st"
        );
        assert_eq!(
            format_quantity(100, "minecraft:stone", QuantityUnit::Stacks64),
            "1 st + 36"
        );
        assert_eq!(
            format_quantity(3500, "minecraft:stone", QuantityUnit::Stacks64),
            "54 st + 44"
        );
        assert_eq!(
            format_quantity(1728, "minecraft:stone", QuantityUnit::Shulkers1728),
            "1 sh"
        );
        assert_eq!(
            format_quantity(3500, "minecraft:stone", QuantityUnit::Shulkers1728),
            "2 sh + 44"
        );
        // Signs stack to 16
        assert_eq!(
            format_quantity(35, "minecraft:oak_sign", QuantityUnit::Stacks64),
            "2 st + 3"
        );
    }

    #[test]
    fn family_grouping_sums_match_total_blocks() {
        let a = ("minecraft:stone".to_string(), 120);
        let b = ("minecraft:oak_planks".to_string(), 80);
        let c = ("minecraft:cobblestone".to_string(), 40);
        let rows = vec![&a, &b, &c];
        let groups = group_counts_by_family(&rows);
        let sum: u64 = groups.iter().map(|(_, sub, _)| *sub).sum();
        assert_eq!(sum, 240);
    }

    #[test]
    fn checklist_progress_persists_in_project_roundtrip() {
        let mut proj = crate::state::Project::new(
            cantera_core::ModelParams::default(),
            cantera_core::GridParams::default(),
        );
        proj.path = Some(std::path::PathBuf::from("house.glb"));
        proj.world = Some(cantera_world::EditedWorld::new(std::sync::Arc::new(
            cantera_world::World::new(),
        )));
        proj.checklist.insert("minecraft:stone".to_string());
        proj.checklist.insert("minecraft:oak_planks".to_string());

        let file = proj.to_file(None).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.cantera");
        crate::project_file::write(&file, &path).unwrap();
        let loaded_file = crate::project_file::read(&path).unwrap();

        let mut proj2 = crate::state::Project::new(
            cantera_core::ModelParams::default(),
            cantera_core::GridParams::default(),
        );
        assert!(proj2.load_project(&loaded_file));
        assert!(proj2.checklist.contains("minecraft:stone"));
        assert!(proj2.checklist.contains("minecraft:oak_planks"));
        assert_eq!(proj2.checklist.len(), 2);
    }
}
