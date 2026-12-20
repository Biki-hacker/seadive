use std::collections::HashSet;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Key, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, TextEdit, Ui, pos2, vec2,
};
use seadive_memory::TaskRecord;
use seadive_safety::ApprovalMode;
use seadive_session::{approval_mode_description, recall_history_next, recall_history_prev};

use crate::components::{
    BeaconKind, BtnVariant, agent_state_pill, badge, button, centered_column, classify_stage,
    format_duration_ms, format_timestamp_compact, hairline, icon_button, keycap, paint_top_lip,
    recessed_well, surface_card,
};
use crate::icons::{Icon, paint_icon};
use crate::motion::MotionEngine;
use crate::theme::{
    font_body, font_mono, font_semibold, text_body, text_caption, text_mono, text_secondary,
};
use crate::timeline::{ExecutionTimeline, TimelineEntry, TimelineKind};
use crate::tokens::{
    ColorPalette, MAX_READING_WIDTH, RADIUS_MD, RADIUS_SM, RADIUS_XL, SPACE_2, SPACE_3, SPACE_4,
    with_alpha,
};

pub enum ConsoleAction {
    SubmitCommand,
    CycleApprovalMode,
    ToggleVision,
    ToggleSom(bool),
    TogglePtt,
    ToggleHandsFree,
    PrepareStt,
    ClearOverlay,
    TogglePause,
    StopTask,
    OpenProviders,
    OpenHistoryTask(i64),
    ClearTimeline,
    ToggleRawLogs,
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &mut Ui,
    p: &ColorPalette,
    session: &mut seadive_session::SessionState,
    timeline: &ExecutionTimeline,
    expanded_entries: &mut HashSet<u64>,
    recent_tasks: &[TaskRecord],
    input_focus_requested: &mut bool,
    steering_paused: &mut bool,
    show_raw_logs: bool,
    pulse_clock_s: f32,
    reduced: bool,
    motion: &mut MotionEngine,
) -> Vec<ConsoleAction> {
    let mut actions = Vec::new();

    centered_column(ui, MAX_READING_WIDTH, |ui| {
        // Missing API key guidance banner (real state only).
        if !session.credential_present && !session.auth_optional {
            egui::Frame::new()
                    .fill(with_alpha(p.warning, if p.is_dark { 26 } else { 18 }))
                    .stroke(Stroke::new(1.0, with_alpha(p.warning, 95)))
                    .corner_radius(CornerRadius::same(RADIUS_MD))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                            paint_icon(ui.painter(), ir, Icon::AlertTriangle, p.warning, 1.7);
                            ui.add(
                                egui::Label::new(text_body(
                                    "No API key configured for the active provider. Connect a provider to run tasks.",
                                    p.text_primary,
                                ))
                                .wrap(),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(
                                    ui,
                                    p,
                                    "Configure Provider",
                                    Some(Icon::Key),
                                    BtnVariant::Secondary,
                                    26.0,
                                )
                                .clicked()
                                {
                                    actions.push(ConsoleAction::OpenProviders);
                                }
                            });
                        });
                    });
            ui.add_space(SPACE_3);
        }

        // Prominent recessed Command Composer hero anchor.
        let recording = session.recording.is_some();
        let running = session.running_control.is_some();
        let stage_label = if let Some(started) = session.recording_started {
            format!("LISTENING ({:.1}s)", started.elapsed().as_secs_f32())
        } else {
            session.stage.clone()
        };
        let beacon_kind = classify_stage(&stage_label, recording);

        surface_card(ui, p, Margin::same(14), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if recording {
                        "Voice Input Active"
                    } else if running {
                        "Steer Active Task"
                    } else {
                        "Command"
                    })
                    .font(font_semibold(12.5))
                    .color(p.text_secondary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    agent_state_pill(ui, p, &stage_label, beacon_kind, pulse_clock_s, reduced);
                    if running && let Some(ctrl) = &session.running_control {
                        let paused = ctrl.is_paused();
                        if button(
                            ui,
                            p,
                            if paused { "Resume" } else { "Pause" },
                            Some(if paused { Icon::Play } else { Icon::Pause }),
                            BtnVariant::Secondary,
                            24.0,
                        )
                        .clicked()
                        {
                            actions.push(ConsoleAction::TogglePause);
                        }
                        if session.running_cancel.is_some()
                            && button(ui, p, "Stop", Some(Icon::Stop), BtnVariant::Danger, 24.0)
                                .on_hover_text("Cancel active task (F5)")
                                .clicked()
                        {
                            actions.push(ConsoleAction::StopTask);
                        }
                    }
                });
            });
            ui.add_space(SPACE_2);

            let hint = if recording {
                "Recording voice — press Enter or F2 to transcribe and run..."
            } else if running {
                "Steer the running task (typing pauses execution safely; empty Enter resumes)..."
            } else {
                "Describe what Seadive should do on Windows or in your browser..."
            };

            let input_id = egui::Id::unique("seadive_command_input");
            let is_focused = ui.memory(|m| m.has_focus(input_id));
            recessed_well(
                ui,
                p,
                is_focused,
                RADIUS_MD,
                Margin::symmetric(12, 8),
                |ui| {
                    ui.horizontal(|ui| {
                        let edit_w = (ui.available_width() - 108.0).max(160.0);
                        let resp = ui.add_sized(
                            [edit_w, 28.0],
                            TextEdit::singleline(&mut session.input)
                                .id(input_id)
                                .frame(egui::Frame::new())
                                .font(font_body(13.5))
                                .text_color(p.text_primary)
                                .hint_text(
                                    RichText::new(hint)
                                        .font(font_body(13.0))
                                        .color(p.text_muted),
                                ),
                        );
                        if *input_focus_requested {
                            resp.request_focus();
                            *input_focus_requested = false;
                        }
                        if resp.has_focus() {
                            if !session.is_busy() && ui.input(|i| i.key_pressed(Key::ArrowUp)) {
                                recall_history_prev(session);
                            } else if !session.is_busy()
                                && ui.input(|i| i.key_pressed(Key::ArrowDown))
                            {
                                recall_history_next(session);
                            }
                            if resp.changed()
                                && !session.input.is_empty()
                                && let Some(ctrl) = &session.running_control
                                && session.recording.is_none()
                            {
                                if !ctrl.is_paused() {
                                    ctrl.pause();
                                    *steering_paused = true;
                                    session.stage = "PAUSED (STEERING)".to_string();
                                } else if session.voice_auto_paused {
                                    *steering_paused = true;
                                }
                            }
                        }

                        let enter_pressed = resp.lost_focus()
                            && ui.input(|i| i.key_pressed(Key::Enter))
                            && session.pending_approval.is_none();

                        let (btn_label, btn_icon, btn_variant) = if recording {
                            ("Send", Icon::Mic, BtnVariant::Primary)
                        } else if running {
                            if session.input.trim().is_empty() {
                                ("Resume", Icon::Play, BtnVariant::SubtleAccent)
                            } else {
                                ("Steer", Icon::ArrowUp, BtnVariant::Primary)
                            }
                        } else {
                            ("Run", Icon::ArrowUp, BtnVariant::Primary)
                        };

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, p, btn_label, Some(btn_icon), btn_variant, 28.0).clicked()
                                || enter_pressed
                            {
                                actions.push(ConsoleAction::SubmitCommand);
                                *input_focus_requested = true;
                            }
                        });
                    });
                },
            );

            ui.add_space(SPACE_2);
            // Compact runtime controls strip.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);

                let mode_color = match session.approval_mode {
                    ApprovalMode::Confirm => p.success,
                    ApprovalMode::AutoUi => p.warning,
                    ApprovalMode::FullAuto => p.error,
                    ApprovalMode::Guide => p.info,
                };
                if pill_control(
                    ui,
                    p,
                    Icon::Shield,
                    session.approval_mode.label(),
                    mode_color,
                    false,
                    approval_mode_description(session.approval_mode),
                )
                .clicked()
                {
                    actions.push(ConsoleAction::CycleApprovalMode);
                }

                if pill_control(
                    ui,
                    p,
                    if session.vision_enabled {
                        Icon::Eye
                    } else {
                        Icon::EyeOff
                    },
                    if session.vision_enabled {
                        "Vision On"
                    } else {
                        "Vision Off"
                    },
                    if session.vision_enabled {
                        p.accent
                    } else {
                        p.text_muted
                    },
                    session.vision_enabled,
                    "Toggle on-demand WGC screenshot capture (F4)",
                )
                .clicked()
                {
                    actions.push(ConsoleAction::ToggleVision);
                }

                if pill_control(
                    ui,
                    p,
                    Icon::Crosshair,
                    if session.som_enabled {
                        "SoM On"
                    } else {
                        "SoM Off"
                    },
                    if session.som_enabled {
                        p.accent
                    } else {
                        p.text_muted
                    },
                    session.som_enabled,
                    "Toggle OCR & icon Set-of-Marks visual grounding",
                )
                .clicked()
                {
                    actions.push(ConsoleAction::ToggleSom(!session.som_enabled));
                }

                if pill_control(
                    ui,
                    p,
                    if recording { Icon::MicOff } else { Icon::Mic },
                    if recording { "Stop Mic" } else { "Speak" },
                    if recording { p.error } else { p.text_secondary },
                    recording,
                    "Push-to-talk local Moonshine STT (F2)",
                )
                .clicked()
                {
                    actions.push(ConsoleAction::TogglePtt);
                }

                if pill_control(
                    ui,
                    p,
                    Icon::Radio,
                    if session.hands_free_enabled {
                        "Hands-Free On"
                    } else {
                        "Hands-Free"
                    },
                    if session.hands_free_enabled {
                        p.accent
                    } else {
                        p.text_secondary
                    },
                    session.hands_free_enabled,
                    "Toggle continuous Hands-Free mode + floating notch (F7)",
                )
                .clicked()
                {
                    actions.push(ConsoleAction::ToggleHandsFree);
                }

                if !session.stt_ready
                    && pill_control(
                        ui,
                        p,
                        Icon::Download,
                        "Download STT",
                        p.warning,
                        false,
                        "Download on-device Moonshine Medium CPU STT (Settings)",
                    )
                    .clicked()
                {
                    actions.push(ConsoleAction::PrepareStt);
                }

                if session.sticky_overlay_active
                    && pill_control(
                        ui,
                        p,
                        Icon::Close,
                        "Clear Overlay",
                        p.warning,
                        false,
                        "Clear active screen overlay (F8 / Esc)",
                    )
                    .clicked()
                {
                    actions.push(ConsoleAction::ClearOverlay);
                }
            });
        });

        ui.add_space(SPACE_2);
        // Quiet operational context strip (active window, browser, turn, latency).
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            context_chip(ui, p, Icon::AppWindow, &session.active_window_label);
            if session.browser_url != "<none>" {
                context_chip(ui, p, Icon::Globe, &session.browser_url);
            }
            ui.label(text_mono(
                format!("Session: {}", session.turn_label),
                p.text_muted,
            ));
            if let Some(ms) = session.model_latency_ms {
                ui.label(text_mono(format!("{ms} ms"), p.text_muted));
            }
        });

        ui.add_space(SPACE_3);

        // Central workspace: calm Home view when fresh & idle, else Execution Timeline.
        let raw_drawer_h = if show_raw_logs { 148.0 } else { 0.0 };
        let footer_h = 38.0 + raw_drawer_h;
        let main_h = (ui.available_height() - footer_h).max(150.0);

        if timeline.entries.is_empty() && beacon_kind == BeaconKind::Idle {
            ScrollArea::vertical()
                .id_salt("home_ready_scroll")
                .max_height(main_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    render_home_idle(ui, p, recent_tasks, &mut actions);
                });
        } else {
            surface_card(ui, p, Margin::same(0), |ui| {
                ui.set_min_height(main_h);
                ui.set_max_height(main_h);
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Execution Timeline")
                                    .font(font_semibold(12.5))
                                    .color(p.text_primary),
                            );
                            ui.label(text_caption(
                                format!("{} events", timeline.entries.len()),
                                p.text_muted,
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if !session.is_busy()
                                    && icon_button(
                                        ui,
                                        p,
                                        Icon::Trash,
                                        false,
                                        "Clear current timeline view",
                                    )
                                    .clicked()
                                {
                                    actions.push(ConsoleAction::ClearTimeline);
                                }
                            });
                        });
                    });
                hairline(ui, p);
                ScrollArea::vertical()
                    .id_salt("execution_timeline_scroll")
                    .max_height((main_h - 44.0).max(100.0))
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(16, 12))
                            .show(ui, |ui| {
                                for (idx, entry) in timeline.entries.iter().enumerate() {
                                    let is_last = idx + 1 == timeline.entries.len();
                                    let expanded = expanded_entries.contains(&entry.id);
                                    let expand_t = motion.expand_progress(entry.id, expanded);
                                    if render_timeline_row(
                                        ui, p, entry, is_last, expanded, expand_t,
                                    ) {
                                        if expanded {
                                            expanded_entries.remove(&entry.id);
                                        } else {
                                            expanded_entries.insert(entry.id);
                                        }
                                    }
                                }
                            });
                    });
            });
        }

        ui.add_space(SPACE_2);
        // Progressive-disclosure Raw Activity Log toggle bar.
        ui.horizontal(|ui| {
            if button(
                ui,
                p,
                if show_raw_logs {
                    "Hide raw log"
                } else {
                    "Raw log"
                },
                Some(Icon::Terminal),
                BtnVariant::Ghost,
                24.0,
            )
            .clicked()
            {
                actions.push(ConsoleAction::ToggleRawLogs);
            }
            ui.label(text_caption(
                format!("{} lines", session.logs.len()),
                p.text_muted,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                keycap(ui, p, "Ctrl+K");
                ui.label(text_caption("Quick jump", p.text_muted));
                ui.add_space(SPACE_2);
                keycap(ui, p, "F2");
                ui.label(text_caption("Voice", p.text_muted));
            });
        });

        if show_raw_logs {
            ui.add_space(4.0);
            recessed_well(ui, p, false, RADIUS_MD, Margin::same(10), |ui| {
                ScrollArea::vertical()
                    .id_salt("raw_activity_log_scroll")
                    .max_height(124.0)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &session.logs {
                            let col = classify_raw_log_color(line, p);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(line).font(font_mono(11.0)).color(col),
                                )
                                .wrap(),
                            );
                        }
                    });
            });
        }
    });

    actions
}

fn render_home_idle(
    ui: &mut Ui,
    p: &ColorPalette,
    recent_tasks: &[TaskRecord],
    actions: &mut Vec<ConsoleAction>,
) {
    if !recent_tasks.is_empty() {
        surface_card(ui, p, Margin::same(0), |ui| {
            egui::Frame::new()
                .inner_margin(Margin::symmetric(16, 11))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Recent Activity")
                                .font(font_semibold(12.5))
                                .color(p.text_primary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(text_caption(
                                format!("{} recent", recent_tasks.len()),
                                p.text_muted,
                            ));
                        });
                    });
                });
            hairline(ui, p);
            for (idx, task) in recent_tasks.iter().enumerate() {
                if idx > 0 {
                    hairline(ui, p);
                }
                let row_resp = render_recent_task_row(ui, p, task);
                if row_resp.clicked() {
                    actions.push(ConsoleAction::OpenHistoryTask(task.id));
                }
            }
        });
        ui.add_space(SPACE_3);
    } else {
        surface_card(ui, p, Margin::symmetric(20, 26), |ui| {
            ui.vertical_centered(|ui| {
                let (mark, _) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::hover());
                ui.painter().rect_filled(mark, RADIUS_XL as f32, p.accent_subtle);
                ui.painter().rect_stroke(
                    mark,
                    RADIUS_XL as f32,
                    Stroke::new(1.0, with_alpha(p.accent, 90)),
                    egui::StrokeKind::Inside,
                );
                paint_icon(ui.painter(), mark.shrink(9.0), Icon::Command, p.accent, 1.9);
                ui.add_space(SPACE_3);
                ui.label(
                    RichText::new("Ready when you are.")
                        .font(font_semibold(15.5))
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(text_secondary(
                        "Enter a task above or press F2 to speak. Every step executes with explicit observation, safety checks, and verification.",
                        p.text_muted,
                    ))
                    .wrap(),
                );
            });
        });
        ui.add_space(SPACE_4);
    }

    // Concise keyboard workflow reference row (Swiss alignment, no duplication).
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 6.0);
        shortcut_hint(ui, p, "Enter", "Run task");
        shortcut_hint(ui, p, "F2", "Push-to-talk");
        shortcut_hint(ui, p, "F6", "Approval mode");
        shortcut_hint(ui, p, "F7", "Hands-Free");
        shortcut_hint(ui, p, "F9", "Providers");
    });
}

fn render_recent_task_row(ui: &mut Ui, p: &ColorPalette, task: &TaskRecord) -> egui::Response {
    let desired = vec2(ui.available_width(), 40.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 0.0, p.hover_overlay);
    }
    let state_up = task.final_state.to_ascii_uppercase();
    let (icon, color) = if state_up.contains("COMPLET") {
        (Icon::Check, p.success)
    } else if state_up.contains("CANCEL") {
        (Icon::Stop, p.warning)
    } else if state_up.contains("FAIL") || state_up.contains("ERROR") {
        (Icon::Close, p.error)
    } else {
        (Icon::Clock, p.text_muted)
    };
    let ic_rect = Rect_center(rect.left() + 24.0, rect.center().y, 14.0);
    paint_icon(ui.painter(), ic_rect, icon, color, 1.75);

    let max_title_w = (rect.width() - 210.0).max(120.0);
    let title = seadive_session::ellipsize(&task.instruction, 84);
    ui.painter()
        .with_clip_rect(egui::Rect::from_min_max(
            pos2(rect.left() + 42.0, rect.top()),
            pos2(rect.left() + 42.0 + max_title_w, rect.bottom()),
        ))
        .text(
            pos2(rect.left() + 42.0, rect.center().y),
            Align2::LEFT_CENTER,
            title,
            font_body(12.8),
            p.text_primary,
        );

    let dur_text = task
        .completed_at_ms
        .filter(|&end| end > task.created_at_ms)
        .map(|end| format_duration_ms(end - task.created_at_ms))
        .unwrap_or_default();
    let ts_text = format_timestamp_compact(task.created_at_ms);

    if !dur_text.is_empty() {
        ui.painter().text(
            pos2(rect.right() - 96.0, rect.center().y),
            Align2::RIGHT_CENTER,
            dur_text,
            font_mono(11.0),
            p.text_muted,
        );
    }
    ui.painter().text(
        pos2(rect.right() - 16.0, rect.center().y),
        Align2::RIGHT_CENTER,
        ts_text,
        font_body(11.2),
        p.text_muted,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(non_snake_case)]
fn Rect_center(cx: f32, cy: f32, size: f32) -> egui::Rect {
    egui::Rect::from_center_size(pos2(cx, cy), vec2(size, size))
}

fn render_timeline_row(
    ui: &mut Ui,
    p: &ColorPalette,
    entry: &TimelineEntry,
    is_last: bool,
    expanded: bool,
    expand_t: f32,
) -> bool {
    let mut toggled = false;
    let (icon, color) = match entry.kind {
        TimelineKind::Command => (Icon::Terminal, p.text_primary),
        TimelineKind::Observation => (Icon::Eye, p.info),
        TimelineKind::Planning => (Icon::Sparkle, p.accent),
        TimelineKind::Verification => (Icon::Check, p.success),
        TimelineKind::Approval => (Icon::ShieldAlert, p.warning),
        TimelineKind::Steered => (Icon::ArrowUp, p.accent),
        TimelineKind::Retry => (Icon::Refresh, p.warning),
        TimelineKind::Question => (Icon::Info, p.warning),
        TimelineKind::Completed => (Icon::ShieldCheck, p.success),
        TimelineKind::Warning => (Icon::AlertTriangle, p.warning),
        TimelineKind::Failure => (Icon::Close, p.error),
    };

    let expandable = entry.has_expandable_details();
    let row_resp = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;

        // Vertical timeline rail + semantic icon node.
        let rail_w = 22.0;
        let (rail_rect, _) = ui.allocate_exact_size(vec2(rail_w, 26.0), Sense::hover());
        let node_center = pos2(rail_rect.center().x, rail_rect.top() + 11.0);
        if !is_last {
            ui.painter().line_segment(
                [
                    pos2(node_center.x, node_center.y + 11.0),
                    pos2(node_center.x, rail_rect.bottom() + 18.0),
                ],
                Stroke::new(1.0, p.border_subtle),
            );
        }
        ui.painter().circle_filled(
            node_center,
            10.0,
            with_alpha(color, if p.is_dark { 30 } else { 20 }),
        );
        ui.painter().circle_stroke(
            node_center,
            10.0,
            Stroke::new(1.0, with_alpha(color, if p.is_dark { 95 } else { 75 })),
        );
        paint_icon(
            ui.painter(),
            egui::Rect::from_center_size(node_center, vec2(11.0, 11.0)),
            icon,
            color,
            1.7,
        );

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let header = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(text_caption(entry.kind.label().to_uppercase(), color));
                if let Some(turn) = entry.meta.turn {
                    ui.label(text_mono(format!("T{turn}"), p.text_muted));
                }
                if let Some(ms) = entry.meta.latency_ms {
                    ui.label(text_mono(format!("{ms} ms"), p.text_muted));
                }
                if entry.meta.has_screenshot {
                    badge(ui, p, "Screenshot", p.info);
                }
                if let Some(perm) = &entry.meta.permission_class {
                    let pc = match perm.to_ascii_uppercase().as_str() {
                        "CONSEQUENTIAL" => p.error,
                        "MODIFYING" => p.warning,
                        _ => p.text_muted,
                    };
                    badge(ui, p, perm, pc);
                }
                if expandable {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (cr, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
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
                    });
                }
            });
            ui.add(
                egui::Label::new(
                    RichText::new(&entry.title)
                        .font(if entry.kind == TimelineKind::Command {
                            font_semibold(13.2)
                        } else {
                            font_body(12.8)
                        })
                        .color(p.text_primary),
                )
                .wrap(),
            );
            if !expanded
                && let Some(detail) = &entry.detail
                && matches!(
                    entry.kind,
                    TimelineKind::Completed | TimelineKind::Failure | TimelineKind::Question
                )
            {
                ui.add(egui::Label::new(text_secondary(detail, p.text_secondary)).wrap());
            }
            if expand_t > 0.02 {
                ui.set_opacity(expand_t);
                egui::Frame::new()
                    .fill(p.bg_recessed)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(RADIUS_SM))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        if let Some(t) = &entry.meta.target {
                            ui.add(
                                egui::Label::new(text_mono(
                                    format!("Target: {t}"),
                                    p.text_secondary,
                                ))
                                .wrap(),
                            );
                        }
                        if let Some(auth) = &entry.meta.authorization {
                            ui.label(text_mono(format!("Auth:   {auth}"), p.text_muted));
                        }
                        if let Some(detail) = &entry.detail {
                            ui.add(egui::Label::new(text_secondary(detail, p.text_primary)).wrap());
                        }
                    });
                ui.set_opacity(1.0);
            }
            if header.response.interact(Sense::click()).clicked() && expandable {
                toggled = true;
            }
            ui.add_space(if is_last { 2.0 } else { 12.0 });
        });
    });

    if expandable && row_resp.response.interact(Sense::click()).clicked() {
        toggled = true;
    }
    toggled
}

fn pill_control(
    ui: &mut Ui,
    p: &ColorPalette,
    icon: Icon,
    label: &str,
    accent: Color32,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let font = font_semibold(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), p.text_primary);
    let desired = vec2(26.0 + galley.size().x + 10.0, 26.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let bg = if active {
        with_alpha(accent, if p.is_dark { 36 } else { 22 })
    } else if resp.hovered() {
        p.bg_surface_elevated
    } else {
        p.bg_recessed
    };
    let border = if active {
        with_alpha(accent, if p.is_dark { 130 } else { 105 })
    } else if resp.hovered() {
        p.border_strong
    } else {
        p.border_subtle
    };
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, RADIUS_SM as f32, bg);
        ui.painter().rect_stroke(
            rect,
            RADIUS_SM as f32,
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        if active {
            paint_top_lip(ui.painter(), rect, RADIUS_SM as f32, p.highlight_top);
        }
        paint_icon(
            ui.painter(),
            egui::Rect::from_center_size(
                pos2(rect.left() + 13.0, rect.center().y),
                vec2(13.0, 13.0),
            ),
            icon,
            accent,
            1.6,
        );
        ui.painter().text(
            pos2(rect.left() + 24.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            if active { accent } else { p.text_primary },
        );
    }
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn context_chip(ui: &mut Ui, p: &ColorPalette, icon: Icon, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (ir, _) = ui.allocate_exact_size(vec2(12.5, 12.5), Sense::hover());
        paint_icon(ui.painter(), ir, icon, p.text_muted, 1.5);
        ui.label(text_caption(
            seadive_session::ellipsize(text, 56),
            p.text_muted,
        ));
    });
}

fn shortcut_hint(ui: &mut Ui, p: &ColorPalette, key: &str, label: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        keycap(ui, p, key);
        ui.label(text_caption(label, p.text_muted));
    });
}

fn classify_raw_log_color(line: &str, p: &ColorPalette) -> Color32 {
    let trimmed = line.trim_start();
    if trimmed.starts_with("Error:")
        || trimmed.starts_with("Voice error:")
        || trimmed.starts_with("Task FAILED")
        || trimmed.starts_with("x ")
        || trimmed.contains("Error:")
    {
        return p.error;
    }
    if trimmed.starts_with("Task COMPLETED") || trimmed.starts_with("Voice (Moonshine") {
        return p.success;
    }
    if trimmed.starts_with("Mode switched") || trimmed.starts_with("ok:") {
        return p.warning;
    }
    if trimmed.starts_with("[Turn ")
        || trimmed.starts_with("Ready:")
        || trimmed.starts_with("Voice STT:")
    {
        return p.accent;
    }
    p.text_secondary
}
