use std::collections::HashSet;

use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, pos2, vec2,
};
use seadive_memory::{TaskDetail, TaskRecord};

use crate::components::{
    BtnVariant, badge, button, empty_state, format_duration_ms, format_timestamp_compact, hairline,
    recessed_well, segmented_control, surface_card,
};
use crate::icons::{Icon, paint_icon};
use crate::theme::{font_body, font_semibold, text_body, text_caption, text_mono, text_secondary};
use crate::tokens::{
    COMPACT_BREAKPOINT_W, ColorPalette, RADIUS_MD, RADIUS_SM, SPACE_2, SPACE_3, with_alpha,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryFilter {
    #[default]
    All,
    Completed,
    Failed,
    Cancelled,
}

impl HistoryFilter {
    fn matches(self, state: &str) -> bool {
        let up = state.to_ascii_uppercase();
        match self {
            Self::All => true,
            Self::Completed => up.contains("COMPLET"),
            Self::Failed => up.contains("FAIL") || up.contains("ERROR"),
            Self::Cancelled => up.contains("CANCEL"),
        }
    }
}

pub enum HistoryAction {
    Refresh,
    SelectTask(i64),
    ClearFilter,
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &mut Ui,
    p: &ColorPalette,
    tasks: &[TaskRecord],
    selected_detail: Option<&TaskDetail>,
    selected_id: Option<i64>,
    error: Option<&str>,
    query: &mut String,
    filter: &mut HistoryFilter,
    expanded_actions: &mut HashSet<i64>,
) -> Vec<HistoryAction> {
    let mut actions = Vec::new();
    let compact = ui.available_width() < COMPACT_BREAKPOINT_W - 140.0;

    // Toolbar: search well + status filter pills + refresh.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let search_id = egui::Id::unique("history_search_input");
        let focused = ui.memory(|m| m.has_focus(search_id));
        recessed_well(ui, p, focused, RADIUS_SM, Margin::symmetric(10, 5), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (ir, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                paint_icon(ui.painter(), ir, Icon::Search, p.text_muted, 1.55);
                ui.add_sized(
                    [if compact { 180.0 } else { 240.0 }, 20.0],
                    TextEdit::singleline(query)
                        .id(search_id)
                        .frame(egui::Frame::new())
                        .font(font_body(12.5))
                        .hint_text("Search tasks…"),
                );
                if !query.is_empty()
                    && button(ui, p, "", Some(Icon::Close), BtnVariant::Ghost, 20.0).clicked()
                {
                    query.clear();
                }
            });
        });

        let opts = [
            (HistoryFilter::All, "All"),
            (HistoryFilter::Completed, "Completed"),
            (HistoryFilter::Failed, "Failed"),
            (HistoryFilter::Cancelled, "Cancelled"),
        ];
        if let Some(next) = segmented_control(ui, p, &opts, *filter) {
            *filter = next;
        }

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
                actions.push(HistoryAction::Refresh);
            }
        });
    });

    if let Some(err) = error {
        ui.add_space(SPACE_2);
        ui.label(text_body(err, p.error));
    }

    ui.add_space(SPACE_3);

    let q_lower = query.trim().to_ascii_lowercase();
    let filtered: Vec<&TaskRecord> = tasks
        .iter()
        .filter(|t| filter.matches(&t.final_state))
        .filter(|t| {
            if q_lower.is_empty() {
                return true;
            }
            t.instruction.to_ascii_lowercase().contains(&q_lower)
                || t.summary
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&q_lower))
                || t.final_state.to_ascii_lowercase().contains(&q_lower)
                || t.error
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&q_lower))
        })
        .collect();

    let pane_h = ui.available_height().max(220.0);
    let left_w = (ui.available_width() * if compact { 0.44 } else { 0.40 }).clamp(240.0, 440.0);
    let right_w = (ui.available_width() - left_w - SPACE_3).max(260.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_3;

        // Left: Task list (row-virtualized height).
        surface_card(ui, p, Margin::same(0), |ui| {
            ui.set_width(left_w);
            ui.set_min_height(pane_h);
            ui.set_max_height(pane_h);
            egui::Frame::new()
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Tasks")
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
                if tasks.is_empty() {
                    empty_state(
                        ui,
                        p,
                        Icon::Clock,
                        "No tasks recorded yet",
                        "Tasks executed from Command Center are stored locally in SQLite.",
                        None,
                    );
                } else if empty_state(
                    ui,
                    p,
                    Icon::Search,
                    "No matching tasks",
                    "Adjust the search query or status filter to see more results.",
                    Some("Clear filters"),
                ) {
                    actions.push(HistoryAction::ClearFilter);
                }
            } else {
                let row_h = 56.0;
                ScrollArea::vertical()
                    .id_salt("history_list_virtual")
                    .max_height((pane_h - 40.0).max(120.0))
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, filtered.len(), |ui, range| {
                        for idx in range {
                            let task = filtered[idx];
                            let is_sel = selected_id == Some(task.id);
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), row_h),
                                Sense::click(),
                            );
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
                            let (icon, col) = task_status_visual(&task.final_state, p);
                            paint_icon(
                                ui.painter(),
                                egui::Rect::from_center_size(
                                    pos2(rect.left() + 20.0, rect.top() + 20.0),
                                    vec2(13.0, 13.0),
                                ),
                                icon,
                                col,
                                1.7,
                            );
                            let text_clip = egui::Rect::from_min_max(
                                pos2(rect.left() + 36.0, rect.top()),
                                pos2(rect.right() - 14.0, rect.bottom()),
                            );
                            let mut job = egui::text::LayoutJob::simple_singleline(
                                task.instruction.clone(),
                                font_body(12.6),
                                p.text_primary,
                            );
                            job.wrap.max_width = text_clip.width();
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            job.wrap.overflow_character = Some('…');
                            let galley = ui.painter().layout_job(job);
                            ui.painter().galley(
                                pos2(
                                    rect.left() + 36.0,
                                    rect.top() + 19.0 - galley.size().y * 0.5,
                                ),
                                galley,
                                p.text_primary,
                            );
                            let dur = task
                                .completed_at_ms
                                .filter(|&e| e > task.created_at_ms)
                                .map(|e| {
                                    format!("{} · ", format_duration_ms(e - task.created_at_ms))
                                })
                                .unwrap_or_default();
                            let tel = &task.telemetry;
                            let tel_brief = if tel.turns_executed > 0 {
                                format!(
                                    " · {}t · {:.0}ms/t · ${:.4}",
                                    tel.turns_executed,
                                    tel.ms_per_turn(),
                                    tel.estimated_cost_usd()
                                )
                            } else {
                                String::new()
                            };
                            let meta = format!(
                                "#{} · {} · {dur}{}{tel_brief}",
                                task.id,
                                task.final_state,
                                format_timestamp_compact(task.created_at_ms)
                            );
                            ui.painter().with_clip_rect(text_clip).text(
                                pos2(rect.left() + 36.0, rect.top() + 39.0),
                                Align2::LEFT_CENTER,
                                meta,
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
                                actions.push(HistoryAction::SelectTask(task.id));
                            }
                        }
                    });
            }
        });

        // Right: Selected task detail & expandable action timeline.
        surface_card(ui, p, Margin::same(0), |ui| {
            ui.set_width(right_w);
            ui.set_min_height(pane_h);
            ui.set_max_height(pane_h);
            if let Some(detail) = selected_detail {
                egui::Frame::new()
                    .inner_margin(Margin::same(16))
                    .show(ui, |ui| {
                        let (_, status_col) = task_status_visual(&detail.task.final_state, p);
                        ui.horizontal(|ui| {
                            badge(ui, p, &detail.task.final_state, status_col);
                            ui.label(text_mono(format!("Task #{}", detail.task.id), p.text_muted));
                            if let Some(end) = detail.task.completed_at_ms
                                && end > detail.task.created_at_ms
                            {
                                ui.label(text_mono(
                                    format_duration_ms(end - detail.task.created_at_ms),
                                    p.text_muted,
                                ));
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(text_caption(
                                    format_timestamp_compact(detail.task.created_at_ms),
                                    p.text_muted,
                                ));
                            });
                        });
                        ui.add_space(SPACE_2);
                        ui.add(
                            egui::Label::new(
                                RichText::new(&detail.task.instruction)
                                    .font(font_semibold(14.5))
                                    .color(p.text_primary),
                            )
                            .wrap(),
                        );
                        if let Some(summary) = &detail.task.summary
                            && !summary.trim().is_empty()
                        {
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(text_secondary(summary, p.text_secondary)).wrap(),
                            );
                        }
                        let tel = &detail.task.telemetry;
                        if tel.turns_executed > 0 || tel.prompt_tokens > 0 {
                            ui.add_space(6.0);
                            ui.label(text_mono(
                                format!(
                                    "{} · {} turns · {:.0} ms/turn · cache {:.0}% ({}/{} tok) · llm {}ms obs {}ms som {}ms enc {}ms · est ${:.4}",
                                    tel.model_name.as_deref().unwrap_or("model"),
                                    tel.turns_executed,
                                    tel.ms_per_turn(),
                                    tel.cache_hit_ratio() * 100.0,
                                    tel.cached_tokens,
                                    tel.prompt_tokens,
                                    tel.total_llm_ms,
                                    tel.total_observe_ms,
                                    tel.total_som_ms,
                                    tel.total_encode_ms,
                                    tel.estimated_cost_usd(),
                                ),
                                p.text_muted,
                            ));
                        }
                        if let Some(err) = &detail.task.error {
                            ui.add_space(SPACE_2);
                            egui::Frame::new()
                                .fill(with_alpha(p.error, if p.is_dark { 26 } else { 18 }))
                                .stroke(Stroke::new(1.0, with_alpha(p.error, 90)))
                                .corner_radius(CornerRadius::same(RADIUS_MD))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.add(egui::Label::new(text_secondary(err, p.error)).wrap());
                                });
                        }
                    });
                hairline(ui, p);

                ScrollArea::vertical()
                    .id_salt("history_detail_scroll")
                    .max_height((pane_h - 132.0).max(120.0))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::same(16))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Action Audit ({})",
                                        detail.actions.len()
                                    ))
                                    .font(font_semibold(12.0))
                                    .color(p.text_secondary),
                                );
                                ui.add_space(SPACE_2);
                                if detail.actions.is_empty() {
                                    ui.label(text_secondary(
                                        "No actions were recorded for this task.",
                                        p.text_muted,
                                    ));
                                }
                                for a in &detail.actions {
                                    let expanded = expanded_actions.contains(&a.id);
                                    let denied = a.authorization_result == "denied";
                                    let col = if denied {
                                        p.warning
                                    } else if a.verified {
                                        p.success
                                    } else {
                                        p.error
                                    };
                                    let resp = egui::Frame::new()
                                        .fill(p.bg_recessed)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(RADIUS_SM))
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(text_mono(
                                                    format!("#{}", a.step_order),
                                                    p.text_muted,
                                                ));
                                                let pc = match a
                                                    .permission_class
                                                    .to_ascii_uppercase()
                                                    .as_str()
                                                {
                                                    "CONSEQUENTIAL" => p.error,
                                                    "MODIFYING" => p.warning,
                                                    _ => p.text_muted,
                                                };
                                                badge(ui, p, &a.permission_class, pc);
                                                ui.label(text_caption(
                                                    if denied {
                                                        "DENIED"
                                                    } else if a.verified {
                                                        "VERIFIED"
                                                    } else {
                                                        "FAILED"
                                                    },
                                                    col,
                                                ));
                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let (cr, _) = ui.allocate_exact_size(
                                                            vec2(12.0, 12.0),
                                                            Sense::hover(),
                                                        );
                                                        paint_icon(
                                                            ui.painter(),
                                                            cr,
                                                            if expanded {
                                                                Icon::ChevronDown
                                                            } else {
                                                                Icon::ChevronRight
                                                            },
                                                            p.text_muted,
                                                            1.6,
                                                        );
                                                    },
                                                );
                                            });
                                            ui.add_space(3.0);
                                            ui.add(
                                                egui::Label::new(text_mono(
                                                    seadive_session::ellipsize(&a.target, 120),
                                                    p.text_primary,
                                                ))
                                                .wrap(),
                                            );
                                            if expanded {
                                                ui.add_space(4.0);
                                                ui.add(
                                                    egui::Label::new(text_secondary(
                                                        format!("Outcome: {}", a.outcome),
                                                        p.text_secondary,
                                                    ))
                                                    .wrap(),
                                                );
                                                ui.label(text_mono(
                                                    format!(
                                                        "Auth: {}  ·  FP: {}",
                                                        a.authorization_result,
                                                        &a.fingerprint
                                                            [..16.min(a.fingerprint.len())]
                                                    ),
                                                    p.text_muted,
                                                ));
                                            }
                                        })
                                        .response;
                                    if resp
                                        .interact(Sense::click())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        if expanded {
                                            expanded_actions.remove(&a.id);
                                        } else {
                                            expanded_actions.insert(a.id);
                                        }
                                    }
                                    ui.add_space(6.0);
                                }

                                if !detail.approvals.is_empty() {
                                    ui.add_space(SPACE_3);
                                    ui.label(
                                        RichText::new(format!(
                                            "Approvals ({})",
                                            detail.approvals.len()
                                        ))
                                        .font(font_semibold(12.0))
                                        .color(p.text_secondary),
                                    );
                                    ui.add_space(SPACE_2);
                                    for ap in &detail.approvals {
                                        ui.horizontal(|ui| {
                                            let dc = if ap
                                                .decision
                                                .to_ascii_lowercase()
                                                .starts_with("approv")
                                            {
                                                p.success
                                            } else {
                                                p.error
                                            };
                                            badge(ui, p, &ap.decision, dc);
                                            ui.label(text_mono(
                                                &ap.fingerprint[..12.min(ap.fingerprint.len())],
                                                p.text_muted,
                                            ));
                                            if let Some(r) = &ap.reason {
                                                ui.label(text_secondary(r, p.text_secondary));
                                            }
                                        });
                                        ui.add_space(3.0);
                                    }
                                }
                                ui.add_space(SPACE_3);
                            });
                    });
            } else {
                egui::Frame::new()
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        empty_state(
                            ui,
                            p,
                            Icon::Clock,
                            "Select a task",
                            "Inspect its verified actions, permissions, and outcome timeline.",
                            None,
                        );
                    });
            }
        });
    });

    actions
}

fn task_status_visual(state: &str, p: &ColorPalette) -> (Icon, egui::Color32) {
    let up = state.to_ascii_uppercase();
    if up.contains("COMPLET") {
        (Icon::Check, p.success)
    } else if up.contains("CANCEL") {
        (Icon::Stop, p.warning)
    } else if up.contains("FAIL") || up.contains("ERROR") {
        (Icon::Close, p.error)
    } else {
        (Icon::Clock, p.info)
    }
}
