use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, pos2, vec2,
};
use seadive_core::PermissionClass;
use seadive_memory::WorkflowRecord;

use crate::components::{
    BtnVariant, badge, button, empty_state, format_timestamp_compact, hairline, recessed_well,
    surface_card,
};
use crate::icons::{Icon, paint_icon};
use crate::theme::{font_body, font_semibold, text_caption, text_mono, text_secondary};
use crate::tokens::{COMPACT_BREAKPOINT_W, ColorPalette, RADIUS_SM, SPACE_2, SPACE_3};

pub enum WorkflowAction {
    Refresh,
    Select(String),
    Replay(String),
    Delete(String),
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &mut Ui,
    p: &ColorPalette,
    workflows: &[WorkflowRecord],
    selected: Option<&str>,
    error: Option<&str>,
    query: &mut String,
    confirm_delete: &mut Option<String>,
) -> Vec<WorkflowAction> {
    let mut actions = Vec::new();
    let compact = ui.available_width() < COMPACT_BREAKPOINT_W - 140.0;

    ui.horizontal(|ui| {
        let sid = egui::Id::unique("workflows_search_input");
        let focused = ui.memory(|m| m.has_focus(sid));
        recessed_well(ui, p, focused, RADIUS_SM, Margin::symmetric(10, 5), |ui| {
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                paint_icon(ui.painter(), ir, Icon::Search, p.text_muted, 1.55);
                ui.add_sized(
                    [230.0, 20.0],
                    TextEdit::singleline(query)
                        .id(sid)
                        .frame(egui::Frame::new())
                        .font(font_body(12.5))
                        .hint_text("Search saved workflows…"),
                );
            });
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(
                ui,
                p,
                "Refresh",
                Some(Icon::Refresh),
                BtnVariant::Secondary,
                28.0,
            )
            .clicked()
            {
                actions.push(WorkflowAction::Refresh);
            }
        });
    });

    if let Some(err) = error {
        ui.add_space(SPACE_2);
        ui.label(text_secondary(err, p.error));
    }

    ui.add_space(SPACE_3);

    let q_lower = query.trim().to_ascii_lowercase();
    let filtered: Vec<&WorkflowRecord> = workflows
        .iter()
        .filter(|w| {
            q_lower.is_empty()
                || w.name.to_ascii_lowercase().contains(&q_lower)
                || w.description.to_ascii_lowercase().contains(&q_lower)
        })
        .collect();

    let pane_h = ui.available_height().max(220.0);
    let left_w = (ui.available_width() * if compact { 0.42 } else { 0.36 }).clamp(220.0, 380.0);
    let right_w = (ui.available_width() - left_w - SPACE_3).max(260.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_3;

        surface_card(ui, p, Margin::same(0), |ui| {
            ui.set_width(left_w);
            ui.set_min_height(pane_h);
            ui.set_max_height(pane_h);
            egui::Frame::new()
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Saved Workflows")
                                .font(font_semibold(12.5))
                                .color(p.text_primary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(text_mono(format!("{}", filtered.len()), p.text_muted));
                        });
                    });
                });
            hairline(ui, p);

            if filtered.is_empty() {
                empty_state(
                    ui,
                    p,
                    Icon::Workflow,
                    if workflows.is_empty() {
                        "No saved workflows"
                    } else {
                        "No matching workflows"
                    },
                    if workflows.is_empty() {
                        "Recorded workflows stored in SQLite appear here for precondition-checked replay."
                    } else {
                        "Try clearing your search filter."
                    },
                    None,
                );
            } else {
                ScrollArea::vertical()
                    .id_salt("workflows_list_scroll")
                    .max_height((pane_h - 40.0).max(120.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for wf in &filtered {
                            let is_sel = selected == Some(wf.name.as_str());
                            let (rect, resp) =
                                ui.allocate_exact_size(vec2(ui.available_width(), 54.0), Sense::click());
                            if is_sel {
                                ui.painter().rect_filled(rect, 0.0, p.accent_subtle);
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(rect.min, vec2(2.5, rect.height())),
                                    0.0,
                                    p.accent,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(rect, 0.0, p.hover_overlay);
                            }
                            ui.painter().text(
                                pos2(rect.left() + 14.0, rect.top() + 19.0),
                                Align2::LEFT_CENTER,
                                seadive_session::ellipsize(&wf.name, 40),
                                font_semibold(12.8),
                                if is_sel { p.accent } else { p.text_primary },
                            );
                            let sub = format!(
                                "{} step(s) · updated {}",
                                wf.steps.len(),
                                format_timestamp_compact(wf.updated_at_ms)
                            );
                            ui.painter().text(
                                pos2(rect.left() + 14.0, rect.top() + 38.0),
                                Align2::LEFT_CENTER,
                                sub,
                                font_body(11.0),
                                p.text_muted,
                            );
                            ui.painter().line_segment(
                                [
                                    pos2(rect.left() + 12.0, rect.bottom() - 0.5),
                                    pos2(rect.right() - 12.0, rect.bottom() - 0.5),
                                ],
                                Stroke::new(1.0, p.border_subtle),
                            );
                            if resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(WorkflowAction::Select(wf.name.clone()));
                            }
                        }
                    });
            }
        });

        surface_card(ui, p, Margin::same(0), |ui| {
            ui.set_width(right_w);
            ui.set_min_height(pane_h);
            ui.set_max_height(pane_h);
            if let Some(wf) = selected.and_then(|n| workflows.iter().find(|w| w.name == n)) {
                let modifying_count = wf
                    .steps
                    .iter()
                    .filter(|s| {
                        matches!(
                            s.step.action.permission_class(),
                            PermissionClass::Modifying | PermissionClass::Consequential
                        )
                    })
                    .count();
                egui::Frame::new()
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&wf.name)
                                        .font(font_semibold(15.5))
                                        .color(p.text_primary),
                                );
                                if !wf.description.trim().is_empty() {
                                    ui.add(
                                        egui::Label::new(text_secondary(
                                            &wf.description,
                                            p.text_secondary,
                                        ))
                                        .wrap(),
                                    );
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if confirm_delete.as_deref() == Some(wf.name.as_str()) {
                                    if button(ui, p, "Cancel", None, BtnVariant::Ghost, 28.0)
                                        .clicked()
                                    {
                                        *confirm_delete = None;
                                    }
                                    if button(
                                        ui,
                                        p,
                                        "Confirm delete",
                                        Some(Icon::Trash),
                                        BtnVariant::DangerSolid,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(WorkflowAction::Delete(wf.name.clone()));
                                        *confirm_delete = None;
                                    }
                                } else {
                                    if button(
                                        ui,
                                        p,
                                        "Delete",
                                        Some(Icon::Trash),
                                        BtnVariant::Danger,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        *confirm_delete = Some(wf.name.clone());
                                    }
                                    if button(
                                        ui,
                                        p,
                                        "Replay",
                                        Some(Icon::Play),
                                        BtnVariant::Primary,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(WorkflowAction::Replay(wf.name.clone()));
                                    }
                                }
                            });
                        });
                        ui.add_space(SPACE_2);
                        ui.horizontal(|ui| {
                            badge(ui, p, &format!("{} steps", wf.steps.len()), p.info);
                            if modifying_count > 0 {
                                badge(
                                    ui,
                                    p,
                                    &format!("{modifying_count} modifying/consequential"),
                                    p.warning,
                                );
                            }
                            if let Some(last) = wf.last_run_at_ms {
                                ui.label(text_caption(
                                    format!("Last run {}", format_timestamp_compact(last)),
                                    p.text_muted,
                                ));
                            }
                        });
                    });
                hairline(ui, p);

                ScrollArea::vertical()
                    .id_salt("wf_steps_scroll")
                    .max_height((pane_h - 126.0).max(120.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new().inner_margin(Margin::same(16)).show(ui, |ui| {
                            for (i, s) in wf.steps.iter().enumerate() {
                                let perm = s.step.action.permission_class();
                                let pc = match perm {
                                    PermissionClass::Consequential => p.error,
                                    PermissionClass::Modifying => p.warning,
                                    _ => p.text_muted,
                                };
                                egui::Frame::new()
                                    .fill(p.bg_recessed)
                                    .stroke(Stroke::new(1.0, p.border_subtle))
                                    .corner_radius(CornerRadius::same(RADIUS_SM))
                                    .inner_margin(Margin::symmetric(10, 8))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(text_mono(format!("{:02}", i + 1), p.text_muted));
                                            badge(ui, p, &perm.to_string(), pc);
                                            ui.label(
                                                RichText::new(s.step.action.friendly_description())
                                                    .font(font_semibold(12.2))
                                                    .color(p.text_primary),
                                            );
                                        });
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(text_mono(
                                                s.step.action.target_summary(),
                                                p.text_secondary,
                                            ))
                                            .wrap(),
                                        );
                                        let mut pre = Vec::new();
                                        if let Some(w) = &s.expected_window_title {
                                            pre.push(format!("window: {w}"));
                                        }
                                        if let Some(pr) = &s.required_process {
                                            pre.push(format!("process: {pr}"));
                                        }
                                        if let Some(rp) = &s.required_path {
                                            pre.push(format!("path: {}", rp.display()));
                                        }
                                        if !pre.is_empty() {
                                            ui.label(text_caption(
                                                format!("Requires · {}", pre.join(" · ")),
                                                p.text_muted,
                                            ));
                                        }
                                    });
                                ui.add_space(6.0);
                            }
                        });
                    });
            } else {
                egui::Frame::new().inner_margin(Margin::same(24)).show(ui, |ui| {
                    empty_state(
                        ui,
                        p,
                        Icon::Workflow,
                        "Select a workflow",
                        "Review its steps, permissions, and preconditions before replaying.",
                        None,
                    );
                });
            }
        });
    });

    actions
}
