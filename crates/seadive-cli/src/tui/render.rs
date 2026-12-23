use std::io::Stdout;

use anyhow::Context;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use seadive_core::ActionKind;
use seadive_runtime::TaskControl;
use seadive_safety::ApprovalMode;

use super::TuiState;
use super::modal::draw_provider_modal;

pub(crate) fn draw_frame(
    terminal: &mut Terminal<CrosstermBackend<Stdout>>,
    state: &TuiState,
) -> anyhow::Result<()> {
    terminal
        .draw(|f| {
            let area = f.area();
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Length(5),
                    Constraint::Min(6),
                    Constraint::Length(3),
                    Constraint::Length(1),
                ])
                .split(area);

            let header = Paragraph::new(Line::from(vec![
                Span::styled(
                    format!(" Seadive v{} ", state.version),
                    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!(
                    "| Provider: {} ({}) | Key: {} | STT: {} | {}",
                    state.provider_label,
                    state.model,
                    if state.credential_present {
                        "OK"
                    } else if state.auth_optional {
                        "LOCAL/OPT"
                    } else {
                        "MISSING [F9]"
                    },
                    if state.local_stt.is_some() {
                        "Moonshine-CPU (LOADED)"
                    } else if state.stt_ready {
                        "Moonshine-CPU (READY)"
                    } else {
                        "Moonshine Missing [F3 Settings]"
                    },
                    state.memory_label
                )),
            ]))
            .block(Block::default().borders(Borders::ALL).title("Runtime Status"));
            f.render_widget(header, chunks[0]);

            let latency = state
                .model_latency_ms
                .map_or_else(|| "-".to_string(), |ms| format!("{ms}ms"));
            let mic_banner = if let Some(started) = state.recording_started {
                format!("LISTENING ({:.1}s)", started.elapsed().as_secs_f32())
            } else {
                state.stage.clone()
            };
            let mode_color = match state.approval_mode {
                ApprovalMode::Confirm => Color::Green,
                ApprovalMode::AutoUi => Color::Yellow,
                ApprovalMode::FullAuto => Color::LightRed,
                ApprovalMode::Guide => Color::Cyan,
            };
            let status_lines = vec![
                Line::from(vec![
                    Span::raw(format!(
                        "Stage: {mic_banner}   Turn: {}   Latency: {latency}   Vision: {}   Hands-Free: {}   CDP: {}   Mode: ",
                        state.turn_label,
                        if !state.vision_enabled {
                            "OFF"
                        } else if state.som_enabled {
                            "ON (SoM)"
                        } else {
                            "ON (Raw)"
                        },
                        if !state.hands_free_enabled {
                            "OFF"
                        } else if state.hands_free_muted {
                            "ON (MUTED)"
                        } else if state.hands_free_paused {
                            "ON (PAUSED)"
                        } else {
                            "ON (EN)"
                        },
                        state.cdp_port,
                    )),
                    Span::styled(
                        state.approval_mode.label(),
                        Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(format!("Active Window: {}", state.active_window_label)),
                Line::from(format!("Browser Tab:   {}", state.browser_url)),
            ];
            let status = Paragraph::new(status_lines)
                .block(Block::default().borders(Borders::ALL).title("Observation & Execution"));
            f.render_widget(status, chunks[1]);

            let visible_logs = chunks[2].height.saturating_sub(2) as usize;
            let content_width = (chunks[2].width.saturating_sub(2) as usize).max(20);
            let mut rev_items: Vec<(String, Color)> = Vec::with_capacity(visible_logs);
            'log_loop: for raw in state.logs.iter().rev() {
                let color = classify_log_color(raw);
                for line in wrap_text(raw, content_width).into_iter().rev() {
                    rev_items.push((line, color));
                    if rev_items.len() >= visible_logs {
                        break 'log_loop;
                    }
                }
            }
            let items: Vec<ListItem<'_>> = rev_items
                .iter()
                .rev()
                .map(|(line, color)| {
                    ListItem::new(Line::from(Span::styled(
                        line.as_str(),
                        Style::default().fg(*color),
                    )))
                })
                .collect();
            let log_widget =
                List::new(items).block(Block::default().borders(Borders::ALL).title("Live Activity"));
            f.render_widget(log_widget, chunks[2]);

            let prompt_title = if state.recording.is_some() && state.running_control.is_some() {
                "Steering Input [PAUSED RECORDING — press Enter or F2 to steer]"
            } else if state.recording.is_some() {
                "Command Input [RECORDING VOICE — press F2 or Enter to execute]"
            } else if state
                .running_control
                .as_ref()
                .is_some_and(TaskControl::is_paused)
            {
                "Steering Input [TASK PAUSED — type prompt + Enter to steer, or empty Enter to resume]"
            } else {
                "Command Input"
            };
            let inner_input_w = chunks[3].width.saturating_sub(2) as usize;
            let input_chars = state.input.chars().count();
            let scroll_x = u16::try_from(input_chars.saturating_sub(inner_input_w.saturating_sub(1)))
                .unwrap_or(u16::MAX);
            let input_widget = Paragraph::new(state.input.as_str())
                .scroll((0, scroll_x))
                .block(Block::default().borders(Borders::ALL).title(prompt_title));
            f.render_widget(input_widget, chunks[3]);

            let help = Paragraph::new(
                " [F1] Setup | [Enter] Run/Steer | [F2] Voice | [F3] Settings | [F4] Vision | [F5] Stop | [F6] Mode | [F7] HF | [F8] Clear | [F9] Providers | [Ctrl+Q] Quit",
            )
            .style(Style::default().fg(Color::DarkGray));
            f.render_widget(help, chunks[4]);

            if let Some(modal) = &state.provider_modal {
                draw_provider_modal(f, area, state, modal);
            }

            if let Some(pending) = &state.pending_approval {
                let popup = centered_rect(78, 46, area);
                f.render_widget(Clear, popup);
                let short_fp = &pending.fingerprint[..12.min(pending.fingerprint.len())];
                let safety_note = match &pending.step.action {
                    ActionKind::FsDelete { .. } => {
                        "Deletes only this specific file inside allowed roots."
                    }
                    ActionKind::FsWrite { .. }
                    | ActionKind::FsMove { .. }
                    | ActionKind::FsCopy { .. }
                    | ActionKind::EditFile { .. } => {
                        "Writes or patches UTF-8 text inside an allowed directory."
                    }
                    ActionKind::RunProcess { .. } => {
                        "Runs directly without shell command expansion; bounded to 30s."
                    }
                    _ => "Bound to exact action parameters before execution.",
                };
                let body = Paragraph::new(vec![
                    Line::from(Span::styled(
                        format!(
                            "Action: {}",
                            pending.step.action.friendly_description()
                        ),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(""),
                    Line::from(format!(
                        "Level: {}   Step: {}",
                        pending.step.action.permission_class(),
                        pending.step.id
                    )),
                    Line::from(format!("Detail: {}", pending.step.action.target_summary())),
                    Line::from(format!("Safety: {safety_note} (id {short_fp})")),
                    Line::from(""),
                    Line::from(Span::styled(
                        "[Y / Enter] Approve    [N / Esc] Deny",
                        Style::default().fg(Color::Green),
                    )),
                ])
                .wrap(Wrap { trim: true })
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Yellow))
                        .title("Safety Approval Required"),
                );
                f.render_widget(body, popup);
            }
        })
        .context("failed to draw interactive frame")?;
    Ok(())
}

fn classify_log_color(line: &str) -> Color {
    let trimmed = line.trim_start();
    if trimmed.starts_with("Error:")
        || trimmed.starts_with("Voice error:")
        || trimmed.starts_with("Task FAILED")
        || trimmed.starts_with("x ")
        || trimmed.contains("Error:")
    {
        return Color::LightRed;
    }
    if trimmed.starts_with("Task COMPLETED") || trimmed.starts_with("Voice (Moonshine") {
        return Color::Green;
    }
    if trimmed.starts_with("Mode switched") || trimmed.starts_with("ok:") {
        return Color::Yellow;
    }
    if trimmed.starts_with("[Turn ")
        || trimmed.starts_with("Ready:")
        || trimmed.starts_with("Voice STT:")
    {
        return Color::Cyan;
    }
    Color::White
}

pub(crate) fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 || text.chars().count() <= max_width {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for word in text.split_inclusive(' ') {
        let word_len = word.chars().count();
        if current_len + word_len <= max_width {
            current.push_str(word);
            current_len += word_len;
        } else if word_len > max_width {
            if !current.trim_end().is_empty() {
                lines.push(current.trim_end().to_string());
                current.clear();
                current_len = 0;
            }
            for ch in word.chars() {
                let limit = max_width.max(4);
                if current_len >= limit {
                    lines.push(current.trim_end().to_string());
                    current = "  ".to_string();
                    current_len = 2;
                }
                current.push(ch);
                current_len += 1;
            }
        } else {
            lines.push(current.trim_end().to_string());
            current = format!("  {word}");
            current_len = 2 + word_len;
        }
    }
    if !current.is_empty() {
        lines.push(current.trim_end().to_string());
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

pub(crate) fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
