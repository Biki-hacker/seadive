use eframe::egui::{
    self, Align, Align2, CornerRadius, Key, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, pos2, vec2,
};
use seadive_core::{ActionKind, PermissionClass};
use seadive_session::PendingApproval;

use crate::components::{BtnVariant, badge, button, hairline, keycap, recessed_well};
use crate::icons::{Icon, paint_icon};
use crate::theme::{font_body, font_semibold, text_body, text_caption, text_mono, text_secondary};
use crate::tokens::{ColorPalette, RADIUS_MD, RADIUS_SM, RADIUS_XL, SPACE_2, SPACE_3, with_alpha};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCommand {
    NavConsole,
    NavHistory,
    NavWorkflows,
    NavProviders,
    NavSettings,
    ToggleTheme,
    ToggleReducedMotion,
    ToggleVision,
    CycleApprovalMode,
    TogglePtt,
    ToggleHandsFree,
    PrepareStt,
    ClearOverlay,
    RunBenchmark,
    OpenOnboarding,
}

struct PaletteEntry {
    cmd: PaletteCommand,
    icon: Icon,
    label: &'static str,
    shortcut: &'static str,
    group: &'static str,
}

const PALETTE_ENTRIES: &[PaletteEntry] = &[
    PaletteEntry {
        cmd: PaletteCommand::NavConsole,
        icon: Icon::Command,
        label: "Go to Command Center",
        shortcut: "Ctrl+1",
        group: "Navigate",
    },
    PaletteEntry {
        cmd: PaletteCommand::NavHistory,
        icon: Icon::Clock,
        label: "Go to Activity",
        shortcut: "Ctrl+2",
        group: "Navigate",
    },
    PaletteEntry {
        cmd: PaletteCommand::NavWorkflows,
        icon: Icon::Workflow,
        label: "Go to Workflows",
        shortcut: "Ctrl+3",
        group: "Navigate",
    },
    PaletteEntry {
        cmd: PaletteCommand::NavProviders,
        icon: Icon::Cpu,
        label: "Go to Providers & Models",
        shortcut: "F9",
        group: "Navigate",
    },
    PaletteEntry {
        cmd: PaletteCommand::NavSettings,
        icon: Icon::Settings,
        label: "Go to Settings",
        shortcut: "F3",
        group: "Navigate",
    },
    PaletteEntry {
        cmd: PaletteCommand::ToggleTheme,
        icon: Icon::Sun,
        label: "Toggle Light / Dark Theme",
        shortcut: "",
        group: "Appearance",
    },
    PaletteEntry {
        cmd: PaletteCommand::ToggleReducedMotion,
        icon: Icon::Sparkle,
        label: "Toggle Reduced Motion",
        shortcut: "",
        group: "Appearance",
    },
    PaletteEntry {
        cmd: PaletteCommand::ToggleVision,
        icon: Icon::Eye,
        label: "Toggle On-Demand Vision Capture",
        shortcut: "F4",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::CycleApprovalMode,
        icon: Icon::Shield,
        label: "Cycle Approval Mode",
        shortcut: "F6",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::TogglePtt,
        icon: Icon::Mic,
        label: "Start / Stop Push-to-Talk Voice",
        shortcut: "F2",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::ToggleHandsFree,
        icon: Icon::Radio,
        label: "Toggle Hands-Free Mode & Notch",
        shortcut: "F7",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::PrepareStt,
        icon: Icon::Download,
        label: "Prepare / Download Moonshine STT",
        shortcut: "",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::ClearOverlay,
        icon: Icon::Close,
        label: "Clear Screen Overlay",
        shortcut: "F8",
        group: "Agent",
    },
    PaletteEntry {
        cmd: PaletteCommand::RunBenchmark,
        icon: Icon::Gauge,
        label: "Run Native Runtime Benchmark",
        shortcut: "",
        group: "Diagnostics",
    },
    PaletteEntry {
        cmd: PaletteCommand::OpenOnboarding,
        icon: Icon::Sparkle,
        label: "Open Setup Wizard",
        shortcut: "",
        group: "Help",
    },
];

/// Renders the Smoke-scrim Safety Approval modal with clear risk hierarchy.
pub fn render_approval_modal(
    ctx: &egui::Context,
    p: &ColorPalette,
    pending: &PendingApproval,
    anim: f32,
    pulse_clock_s: f32,
    reduced: bool,
) -> Option<bool> {
    if anim <= 0.01 {
        return None;
    }
    let perm = pending.step.action.permission_class();
    let is_consequential = perm == PermissionClass::Consequential;
    let accent = if is_consequential { p.error } else { p.warning };
    let short_fp = &pending.fingerprint[..12.min(pending.fingerprint.len())];
    let friendly = pending.step.action.friendly_description();
    let target = pending.step.action.target_summary();
    let reason = if is_consequential {
        "This operation has lasting or external consequences and cannot be undone automatically."
    } else {
        "This operation modifies state on your computer and requires explicit approval under the current mode."
    };
    let consequence = match &pending.step.action {
        ActionKind::FsDelete { .. } => "Deletes only this specific file inside allowed roots.",
        ActionKind::FsWrite { .. }
        | ActionKind::FsMove { .. }
        | ActionKind::FsCopy { .. }
        | ActionKind::EditFile { .. } => {
            "Writes, patches, or replaces UTF-8 text inside an allowed directory."
        }
        ActionKind::RunProcess { .. } => {
            "Executes the binary directly without shell expansion (bounded to 30 s)."
        }
        _ => "Approval is cryptographically bound to these exact arguments via BLAKE3.",
    };

    // Smoke scrim overlay blocking accidental clicks behind the dialog.
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("approval_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            let scrim_col = with_alpha(p.bg_scrim, (p.bg_scrim.a() as f32 * anim) as u8);
            ui.painter().rect_filled(rect, 0.0, scrim_col);
        });

    let modal_w = (screen.width() - 48.0).clamp(320.0, 520.0);
    let offset_y = if reduced { 0.0 } else { (1.0 - anim) * 10.0 };
    let pulse = if reduced {
        1.0
    } else {
        0.65 + 0.35 * (0.5 + 0.5 * (pulse_clock_s * 3.2).sin())
    };
    let rim_col = with_alpha(
        accent,
        ((if p.is_dark { 170.0 } else { 150.0 }) * pulse * anim) as u8,
    );

    let mut decision = None;
    egui::Area::new(egui::Id::unique("approval_modal_card"))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, offset_y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(with_alpha(p.bg_modal, (anim * 255.0) as u8))
                .stroke(Stroke::new(1.2, rim_col))
                .corner_radius(CornerRadius::same(RADIUS_XL))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 14],
                    blur: 36,
                    spread: 0,
                    color: with_alpha(p.shadow_ambient, (p.shadow_ambient.a() as f32 * anim) as u8),
                })
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(modal_w);

                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                        ui.painter().circle_filled(
                            ir.center(),
                            11.0,
                            with_alpha(accent, if p.is_dark { 36 } else { 24 }),
                        );
                        paint_icon(
                            ui.painter(),
                            ir.shrink(4.5),
                            if is_consequential {
                                Icon::ShieldAlert
                            } else {
                                Icon::Shield
                            },
                            accent,
                            1.8,
                        );
                        ui.label(
                            RichText::new("Approval Required")
                                .font(font_semibold(15.0))
                                .color(p.text_primary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            badge(ui, p, &perm.to_string(), accent);
                        });
                    });

                    ui.add_space(SPACE_3);
                    ui.add(
                        egui::Label::new(
                            RichText::new(friendly)
                                .font(font_semibold(13.8))
                                .color(p.text_primary),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(text_secondary(reason, p.text_secondary)).wrap());

                    ui.add_space(SPACE_2);
                    recessed_well(ui, p, false, RADIUS_MD, Margin::symmetric(12, 9), |ui| {
                        ui.add(egui::Label::new(text_mono(target, p.text_primary)).wrap());
                        ui.add_space(4.0);
                        ui.label(text_mono(
                            format!("Step {}  ·  Fingerprint {short_fp}", pending.step.id),
                            p.text_muted,
                        ));
                    });

                    ui.add_space(SPACE_2);
                    ui.label(text_caption(consequence, p.text_muted));
                    ui.label(text_caption(
                        "You can deny safely at any time with N or Esc — no action will run.",
                        p.text_muted,
                    ));

                    ui.add_space(SPACE_3);
                    hairline(ui, p);
                    ui.add_space(SPACE_3);

                    ui.horizontal(|ui| {
                        if button(
                            ui,
                            p,
                            "Deny  [N / Esc]",
                            Some(Icon::Close),
                            BtnVariant::Secondary,
                            32.0,
                        )
                        .clicked()
                        {
                            decision = Some(false);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let approve_variant = if is_consequential {
                                BtnVariant::DangerSolid
                            } else {
                                BtnVariant::WarningSolid
                            };
                            let approve_label = if is_consequential {
                                "Approve Consequential  [Y]"
                            } else {
                                "Approve Action  [Y / Enter]"
                            };
                            if button(
                                ui,
                                p,
                                approve_label,
                                Some(Icon::Check),
                                approve_variant,
                                32.0,
                            )
                            .clicked()
                            {
                                decision = Some(true);
                            }
                        });
                    });
                });
        });
    decision
}

/// Renders the `Ctrl+K` keyboard-first Quick Jump command palette.
#[allow(clippy::too_many_arguments)]
pub fn render_command_palette(
    ctx: &egui::Context,
    p: &ColorPalette,
    open: bool,
    anim: f32,
    query: &mut String,
    selected_idx: &mut usize,
    focus_input: &mut bool,
    reduced: bool,
) -> (Option<PaletteCommand>, bool) {
    if !open && anim <= 0.01 {
        return (None, false);
    }
    let screen = ctx.content_rect();
    let mut close_req = false;
    let mut picked: Option<PaletteCommand> = None;

    egui::Area::new(egui::Id::unique("palette_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let scrim_col = with_alpha(p.bg_scrim, (p.bg_scrim.a() as f32 * anim * 0.85) as u8);
            ui.painter().rect_filled(rect, 0.0, scrim_col);
            if resp.clicked() {
                close_req = true;
            }
        });

    let q_lower = query.trim().to_ascii_lowercase();
    let filtered: Vec<&PaletteEntry> = PALETTE_ENTRIES
        .iter()
        .filter(|e| {
            q_lower.is_empty()
                || e.label.to_ascii_lowercase().contains(&q_lower)
                || e.group.to_ascii_lowercase().contains(&q_lower)
        })
        .collect();

    if !filtered.is_empty() {
        *selected_idx = (*selected_idx).min(filtered.len() - 1);
    } else {
        *selected_idx = 0;
    }

    if open {
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            close_req = true;
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) && !filtered.is_empty() {
            *selected_idx = (*selected_idx + 1) % filtered.len();
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) && !filtered.is_empty() {
            *selected_idx = if *selected_idx == 0 {
                filtered.len() - 1
            } else {
                *selected_idx - 1
            };
        }
        if ctx.input(|i| i.key_pressed(Key::Enter))
            && let Some(entry) = filtered.get(*selected_idx)
        {
            picked = Some(entry.cmd);
            close_req = true;
        }
    }

    let palette_w = (screen.width() - 48.0).clamp(300.0, 500.0);
    let offset_y = if reduced {
        -60.0
    } else {
        -60.0 + (1.0 - anim) * 8.0
    };

    egui::Area::new(egui::Id::unique("command_palette_card"))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, offset_y))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(with_alpha(p.bg_modal, (anim * 255.0) as u8))
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(RADIUS_XL))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 14],
                    blur: 36,
                    spread: 0,
                    color: with_alpha(p.shadow_ambient, (p.shadow_ambient.a() as f32 * anim) as u8),
                })
                .inner_margin(Margin::same(0))
                .show(ui, |ui| {
                    ui.set_width(palette_w);

                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ir, _) =
                                    ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                                paint_icon(ui.painter(), ir, Icon::Search, p.text_muted, 1.6);
                                let resp = ui.add_sized(
                                    [(palette_w - 92.0).max(160.0), 24.0],
                                    TextEdit::singleline(query)
                                        .frame(egui::Frame::new())
                                        .font(font_body(13.5))
                                        .hint_text("Jump to view or run action…"),
                                );
                                if *focus_input {
                                    resp.request_focus();
                                    *focus_input = false;
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    keycap(ui, p, "Esc");
                                });
                            });
                        });
                    hairline(ui, p);

                    ScrollArea::vertical()
                        .id_salt("palette_list_scroll")
                        .max_height(298.0)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(Margin::same(6))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    if filtered.is_empty() {
                                        ui.add_space(12.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(text_body(
                                                "No matching commands",
                                                p.text_muted,
                                            ));
                                        });
                                        ui.add_space(12.0);
                                    } else {
                                        for (i, entry) in filtered.iter().enumerate() {
                                            let selected = i == *selected_idx;
                                            let (rect, resp) = ui.allocate_exact_size(
                                                vec2(ui.available_width(), 34.0),
                                                Sense::click(),
                                            );
                                            if selected {
                                                ui.painter().rect_filled(
                                                    rect,
                                                    RADIUS_SM as f32,
                                                    p.accent_subtle,
                                                );
                                            } else if resp.hovered() {
                                                ui.painter().rect_filled(
                                                    rect,
                                                    RADIUS_SM as f32,
                                                    p.hover_overlay,
                                                );
                                            }
                                            paint_icon(
                                                ui.painter(),
                                                egui::Rect::from_center_size(
                                                    pos2(rect.left() + 18.0, rect.center().y),
                                                    vec2(14.0, 14.0),
                                                ),
                                                entry.icon,
                                                if selected { p.accent } else { p.text_muted },
                                                1.6,
                                            );
                                            ui.painter().text(
                                                pos2(rect.left() + 36.0, rect.center().y),
                                                Align2::LEFT_CENTER,
                                                entry.label,
                                                font_body(12.8),
                                                if selected {
                                                    p.text_primary
                                                } else {
                                                    p.text_secondary
                                                },
                                            );
                                            if !entry.shortcut.is_empty() {
                                                ui.painter().text(
                                                    pos2(rect.right() - 10.0, rect.center().y),
                                                    Align2::RIGHT_CENTER,
                                                    entry.shortcut,
                                                    egui::FontId::new(
                                                        10.5,
                                                        egui::FontFamily::Monospace,
                                                    ),
                                                    p.text_muted,
                                                );
                                            }
                                            if resp.hovered() {
                                                *selected_idx = i;
                                            }
                                            if resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .clicked()
                                            {
                                                picked = Some(entry.cmd);
                                                close_req = true;
                                            }
                                        }
                                    }
                                });
                        });
                });
        });

    (picked, close_req)
}
