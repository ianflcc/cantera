use crate::app::*;
use crate::panels::agent::{link_state, link_text, LinkState};
use crate::panels::inspect::{inspect_text, InspectPick, SliceAxisPick};
use crate::theme::{self, Palette};
use crate::ui_kit;
use cantera_world::{EditedWorld, IBox, Issue};
use eframe::egui::{self};
use glam::{IVec3, Vec3};
use std::time::SystemTime;

impl CanteraApp {
    /// The bottom panel: the script's output, errors and checks (with a
    /// script) and the *Check* tab for any build.
    pub(crate) fn bottom_panel(&mut self, ui: &mut egui::Ui) {
        let mut cancel_clicked = false;
        let mut reload_clicked = false;
        let mut run_check = false;
        let mut inspect: Option<InspectPick> = None;
        let mut focus_pos: Option<IVec3> = None;
        let mut blueprint_focus = None;
        let mut copy_ascii = false;
        let mut hovered_issue = None;
        let pal = self.pal();
        let s = self.locale.strings();
        if self.script_session.is_none() && self.bottom_tab.needs_script() {
            self.bottom_tab = BottomTab::Review;
        }
        let has_selection = self.selection.is_some();
        let outdated = self.check.report.is_some() && self.check.revision != self.project.revision;
        // The slice starts at the selection's center, else the cell last under
        // the cursor.
        let slice_default = self
            .selection
            .map(|sel| (sel.min() + sel.max()) / 2)
            .or(self.last_hover);

        let screen_h = ui.ctx().content_rect().height();
        let min_viewport_h = 340.0;
        let max_bottom = (screen_h - min_viewport_h).clamp(110.0, 520.0);
        let panel = if self.layout.bottom_open {
            egui::Panel::bottom("bottom_panel_open")
                .resizable(true)
                .min_size(110.0)
                .max_size(max_bottom)
                .default_size(self.layout.bottom_height.clamp(110.0, max_bottom))
        } else {
            egui::Panel::bottom("bottom_panel_collapsed")
                .resizable(false)
                .exact_size(32.0)
        };
        let bp_resp = panel.show(ui, |ui| {
            let sess = self.script_session.as_ref();
            let issues = sess.map(|s| s.all_issues()).unwrap_or_default();
            ui.horizontal(|ui| {
                let toggle = if self.layout.bottom_open {
                    egui_phosphor::regular::CARET_DOWN
                } else {
                    egui_phosphor::regular::CARET_RIGHT
                };
                if ui
                    .small_button(ui_kit::icon(toggle))
                    .on_hover_text(if self.layout.bottom_open {
                        s.collapse_panel
                    } else {
                        s.expand_panel
                    })
                    .clicked()
                {
                    self.layout.bottom_open = !self.layout.bottom_open;
                }
                let mut tab = |ui: &mut egui::Ui, t: BottomTab, label: String| {
                    if ui.selectable_label(self.bottom_tab == t, label).clicked() {
                        self.bottom_tab = t;
                        self.layout.bottom_open = true;
                    }
                };
                if let Some(sess) = sess {
                    ui.strong(file_name(&sess.script));
                    ui.separator();
                    tab(ui, BottomTab::Output, s.output_log.into());
                    let has_err = sess.last_error.is_some() || sess.status_error.is_some();
                    let err_label = if has_err {
                        s.errors_alert
                    } else {
                        s.errors_tab
                    };
                    tab(ui, BottomTab::Errors, err_label.into());
                }
                let diag_count =
                    issues.len() + self.check.report.as_ref().map_or(0, |r| r.issues.len());
                let review = if diag_count > 0 {
                    format!("{} ({diag_count})", s.review)
                } else {
                    s.review.to_string()
                };
                tab(ui, BottomTab::Review, review);
                tab(ui, BottomTab::Inspect, s.inspect.to_string());
                if self.docked_console {
                    tab(ui, BottomTab::Console, s.python_console_tab.to_string());
                }
                if let Some(sess) = sess {
                    ui.separator();
                    if let Some(started) = sess.run_started {
                        let secs = started.elapsed().as_secs();
                        ui.label(format!("{} {secs} s", s.running_secs));
                        if ui.small_button(s.cancel).clicked() {
                            cancel_clicked = true;
                        }
                    } else if ui.small_button(s.reload_btn).clicked() {
                        reload_clicked = true;
                    }
                    if sess.stale {
                        ui.colored_label(pal.warning, s.stale_last_good);
                    }
                    if let Some(notice) = &sess.air_edits_notice {
                        ui.colored_label(pal.warning, notice);
                    }
                }
            });

            if !self.layout.bottom_open {
                return;
            }
            ui.separator();
            if self.bottom_tab == BottomTab::Console && self.docked_console {
                self.python_console_body(ui);
                return;
            }
            if self.bottom_tab == BottomTab::Review {
                ui.horizontal_wrapped(|ui| {
                    let c = &mut self.check;
                    ui.checkbox(&mut c.floating, s.check_floating);
                    ui.checkbox(&mut c.gameplay, s.check_gameplay);
                    ui.label(s.check_limit);
                    ui.add(egui::DragValue::new(&mut c.limit).range(1..=1000));
                    ui.add_enabled(
                        has_selection,
                        egui::Checkbox::new(&mut c.only_selection, s.only_selection),
                    );
                    ui.checkbox(&mut c.show_marks, s.show_marks);
                    if self.checking {
                        ui.spinner();
                    } else if ui.button(s.run_check).clicked() {
                        run_check = true;
                    }
                });
                if let Some(r) = &self.check.report {
                    ui.horizontal_wrapped(|ui| {
                        for (kind, n) in &r.totals {
                            ui.colored_label(
                                theme::issue_color(*kind, &pal),
                                format!("{} {n}", kind.name()),
                            );
                        }
                        if outdated {
                            ui.weak(s.check_outdated);
                        }
                    });
                }
            }
            if self.bottom_tab == BottomTab::Inspect {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(s.summary).clicked() {
                        inspect = Some(InspectPick::Describe);
                        self.blueprint.open = false;
                    }
                    ui.separator();
                    let p = &mut self.inspect;
                    for (a, name) in [
                        (SliceAxisPick::Y, "y"),
                        (SliceAxisPick::X, "x"),
                        (SliceAxisPick::Z, "z"),
                    ] {
                        if ui.selectable_label(p.axis == a, name).clicked() && p.axis != a {
                            p.axis = a;
                            self.blueprint.open = false;
                            p.value = slice_default.map_or(0, |c| a.of(c));
                        }
                    }
                    ui.add(egui::DragValue::new(&mut p.value));
                    if ui
                        .selectable_label(
                            self.blueprint.open,
                            if p.axis == SliceAxisPick::Y {
                                s.blueprint
                            } else {
                                s.slice
                            },
                        )
                        .clicked()
                    {
                        self.blueprint.open = p.axis == SliceAxisPick::Y;
                        if !self.blueprint.open {
                            inspect = Some(InspectPick::Slice(p.axis.at(p.value)));
                        }
                    }
                    if self.blueprint.open {
                        copy_ascii = ui.button(s.copy_ascii).clicked();
                    } else if !p.text.is_empty() && ui.button(s.copy).clicked() {
                        ui.ctx().copy_text(p.text.clone());
                    }
                });
            }
            if self.bottom_tab == BottomTab::Inspect && self.blueprint.open {
                blueprint_focus = self.blueprint_view(ui);
                return;
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .stick_to_bottom(self.bottom_tab == BottomTab::Output)
                .show(ui, |ui| match (self.bottom_tab, sess) {
                    (BottomTab::Output, Some(sess)) => {
                        if sess.log.is_empty() {
                            ui.weak(s.no_output_yet);
                        }
                        for line in &sess.log {
                            if line.is_error {
                                ui.colored_label(
                                    pal.danger,
                                    egui::RichText::new(&line.text).monospace(),
                                );
                            } else {
                                ui.label(egui::RichText::new(&line.text).monospace());
                            }
                        }
                    }
                    (BottomTab::Errors, Some(sess)) => {
                        if let Some(err) = &sess.status_error {
                            ui.colored_label(pal.danger, egui::RichText::new(err).monospace());
                        }
                        if let Some(err) = &sess.last_error {
                            if let Some(file) = &err.file {
                                let loc = match err.line {
                                    Some(l) => format!("{}:{l}", file.display()),
                                    None => file.display().to_string(),
                                };
                                ui.strong(loc);
                            }
                            ui.colored_label(
                                pal.danger,
                                egui::RichText::new(&err.message).monospace(),
                            );
                            if !err.traceback.is_empty() {
                                ui.label(egui::RichText::new(&err.traceback).monospace());
                            }
                        }
                        if sess.status_error.is_none() && sess.last_error.is_none() {
                            ui.weak(s.no_errors);
                        }
                    }
                    (BottomTab::Review, sess_opt) => {
                        if let Some(sess) = sess_opt {
                            if let Some(note) = &sess.floating_note {
                                ui.weak(note);
                            }
                            if !issues.is_empty() {
                                ui.strong(s.script_checks);
                                focus_pos =
                                    issue_list(ui, &issues, &pal, &mut hovered_issue).or(focus_pos);
                            }
                        }
                        match &self.check.report {
                            None => {
                                if issues.is_empty() {
                                    ui_kit::empty_state(
                                        ui,
                                        &pal,
                                        egui_phosphor::regular::STETHOSCOPE,
                                        s.empty_diag_title,
                                        s.check_hint,
                                    );
                                }
                            }
                            Some(r) => {
                                for note in &r.notes {
                                    ui.weak(note);
                                }
                                if r.issues.is_empty() && issues.is_empty() {
                                    ui.weak(s.no_issues);
                                }
                                focus_pos = issue_list(ui, &r.issues, &pal, &mut hovered_issue)
                                    .or(focus_pos);
                            }
                        }
                    }
                    (BottomTab::Inspect, _) => {
                        let p = &self.inspect;
                        let text = egui::RichText::new(&p.text).monospace();
                        if p.text.is_empty() {
                            ui_kit::empty_state(
                                ui,
                                &pal,
                                egui_phosphor::regular::STACK,
                                s.empty_layers_title,
                                s.inspect_hint,
                            );
                        } else if p.is_error {
                            ui.colored_label(pal.warning, text);
                        } else {
                            ui.label(text);
                        }
                    }
                    _ => {}
                });
        });
        if self.layout.bottom_open {
            self.layout.bottom_height = bp_resp.response.rect.height().clamp(110.0, max_bottom);
        }

        self.diagnostic_hover = hovered_issue;
        if let Some(pos) = blueprint_focus {
            if self.camera != self.camera_rig.current {
                self.camera_rig.snap(self.camera);
            }
            self.camera_rig.goal.target = pos.as_vec3() + Vec3::splat(0.5);
        }
        if copy_ascii {
            inspect = Some(InspectPick::Slice(self.inspect.axis.at(self.inspect.value)));
        }
        if cancel_clicked {
            if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
                sess.cancel_run(pool);
            }
        }
        if reload_clicked {
            if let (Some(sess), Some(pool)) = (&mut self.script_session, &mut self.script_pool) {
                sess.start_run(pool, None, Some(SystemTime::now()));
            }
        }
        if run_check {
            self.start_check();
        }
        if let (Some(pick), Some(world)) = (inspect, &self.project.world) {
            let region = self.selection.map(|sel| IBox::new(sel.min(), sel.max()));
            let (text, is_error) = match inspect_text(&world.materialize(), pick, region) {
                Ok(t) => (t, false),
                Err(e) => (e, true),
            };
            if copy_ascii {
                ui.ctx().copy_text(text.clone());
                if is_error {
                    self.status_note = Some(text.clone());
                }
            }
            self.inspect.text = text;
            self.inspect.is_error = is_error;
        }
        if let Some(pos) = focus_pos {
            self.camera.target = pos.as_vec3() + Vec3::splat(0.5);
        }
    }

    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal();
        let st = self.locale.strings();
        ui.horizontal(|ui| {
            if let Some(b) = self.project.world.as_ref().and_then(EditedWorld::bounds) {
                let s = b.max - b.min + IVec3::ONE;
                ui.label(
                    ui_kit::num_text(format!(
                        "{}×{}×{} · {}{}",
                        s.x, s.y, s.z, self.project.total, st.blocks_unit
                    ))
                    .small()
                    .color(pal.text_weak),
                );
            }
            if self.busy || self.exporting {
                let (text, fraction) = match self.progress {
                    Some((stage, done, total)) if total > 0 => {
                        (stage_label(stage, st), done as f32 / total as f32)
                    }
                    Some((stage, _, _)) => (stage_label(stage, st), 0.0),
                    None => (st.starting, 0.0),
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(220.0)
                        .fill(pal.accent)
                        .text(text),
                );
            }
            if self.rendering {
                ui.spinner();
            } else if let Some(note) = &self.status_note {
                ui.label(egui::RichText::new(note).small().color(pal.text_weak));
            }
            if self.jars.is_empty() && ui.link(st.flat_colors_link).clicked() {
                self.show_settings = true;
            }
            let link = link_state(self.live.as_ref());
            let color = match link {
                LinkState::Connected => pal.accent,
                LinkState::Waiting | LinkState::Off => pal.text_weak,
            };
            let text = format!("{} {}", egui_phosphor::regular::ROBOT, link_text(link, st));
            if ui
                .add(
                    egui::Label::new(egui::RichText::new(text).small().color(color))
                        .sense(egui::Sense::click()),
                )
                .clicked()
            {
                self.agent.open = !self.agent.open;
            }
            let n = self.project.warnings.len() + self.project.notices.len();
            if n > 0 {
                let chip = ui_kit::chip(
                    ui,
                    Some(egui_phosphor::regular::WARNING),
                    &format!("{n} {}", st.warnings_count),
                    pal.warning,
                    pal.accent_text,
                );
                if chip.interact(egui::Sense::click()).clicked() {
                    self.show_warnings = !self.show_warnings;
                }
            }
        });
    }
}

/// Lists check issues as `[kind] (x, y, z) — message` in their color;
/// returns the position of the one clicked.
fn issue_list(
    ui: &mut egui::Ui,
    issues: &[Issue],
    pal: &Palette,
    hovered: &mut Option<IVec3>,
) -> Option<IVec3> {
    let mut clicked = None;
    for issue in issues {
        let pos_txt = match issue.pos {
            Some(p) => format!("({}, {}, {})", p.x, p.y, p.z),
            None => "—".to_string(),
        };
        let text = egui::RichText::new(format!(
            "[{}] {} — {}",
            issue.kind.name(),
            pos_txt,
            issue.message
        ))
        .color(theme::issue_color(issue.kind, pal));
        let row = ui.selectable_label(false, text);
        if row.hovered() {
            *hovered = issue.pos;
        }
        if row.clicked() {
            clicked = issue.pos.or(clicked);
        }
    }
    clicked
}
