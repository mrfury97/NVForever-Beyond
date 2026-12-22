//! Standalone `F9` Performance Probe UI window and `Shift+F9` compact corner `LiveHud`.
//!
//! Completely independent of the `O` shader overlay (`shader_overlay`): renders its own
//! full-width floating dark window (`GlobalZIndex(620)`) with top action controls, an 11-tab
//! horizontal bar, scrollable multi-column tables, and an optional compact `LiveHud`
//! (`GlobalZIndex(610)`) when Live Mode runs with the window closed.

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::{FocusPolicy, ScrollPosition};
use bevy::window::PrimaryWindow;
use nvf_play::ui_pointer::{Button as UiButton, PointerState};

use super::stats::{ProbeSummary, SweepSummary};
use super::{DeepProbeState, LiveView, LiveWindow, ProbeAction, ProbeTab};
use crate::shader_overlay::ShaderOverlayFont;

/// Standalone window marker (completely separate from `shader_overlay`).
#[derive(Component)]
pub(super) struct ProbeWindowRoot;

/// Compact corner Live HUD marker (visible when Live Mode or Sweep runs with window closed).
#[derive(Component)]
pub(super) struct ProbeLiveHudRoot;

/// Scrollable content body inside the `F9` Performance Probe window.
#[derive(Component)]
pub(super) struct ProbeScrollBody;

/// Action buttons in the top bar.
#[derive(Component, Clone, Copy, Debug)]
pub(super) enum ProbeBtn {
    StartTimed,
    StopTimed,
    Duration(u32),
    ToggleAutoClose,
    StartOrStopLive,
    LiveWin(LiveWindow),
    ToggleLiveHud,
    StartOrStopSweep,
    CopyFullReport,
    CopySweepReport,
    ToggleSweepSort,
    CloseWindow,
    SelectTab(ProbeTab),
}

#[derive(Default)]
pub(super) struct ProbeUiCache {
    window_open: bool,
    hud_visible: bool,
    last_rev: u64,
    scroll_y: f32,
}

// High-contrast dark slate + amber/cyan palette tailored for telemetry tables.
const BG_WINDOW: Color = Color::srgba(0.060, 0.070, 0.090, 0.985);
const BG_HEADER: Color = Color::srgba(0.095, 0.110, 0.140, 1.0);
const BG_BAR: Color = Color::srgba(0.080, 0.092, 0.118, 1.0);
const BG_CARD: Color = Color::srgba(0.100, 0.115, 0.145, 0.94);
const BG_ROW_ALT: Color = Color::srgba(0.085, 0.098, 0.125, 0.70);
const BG_BTN: Color = Color::srgba(0.145, 0.168, 0.212, 1.0);
const BG_BTN_ACTIVE: Color = Color::srgba(0.76, 0.48, 0.14, 1.0);
const BG_BTN_LIVE: Color = Color::srgba(0.14, 0.56, 0.34, 1.0);
const BG_BTN_STOP: Color = Color::srgba(0.74, 0.20, 0.18, 1.0);
const BG_BTN_SWEEP: Color = Color::srgba(0.16, 0.45, 0.68, 1.0);
const BG_HUD: Color = Color::srgba(0.055, 0.065, 0.085, 0.88);
const BORDER_OUTER: Color = Color::srgba(0.84, 0.56, 0.20, 0.78);
const BORDER_SUBTLE: Color = Color::srgba(0.24, 0.28, 0.36, 0.85);
const TXT_MAIN: Color = Color::srgba(0.94, 0.95, 0.97, 1.0);
const TXT_MUTED: Color = Color::srgba(0.66, 0.71, 0.78, 1.0);
const TXT_ACCENT: Color = Color::srgba(0.98, 0.74, 0.32, 1.0);
const TXT_GOOD: Color = Color::srgba(0.42, 0.90, 0.56, 1.0);
const TXT_WARN: Color = Color::srgba(0.98, 0.56, 0.32, 1.0);
const TXT_CYAN: Color = Color::srgba(0.46, 0.84, 0.98, 1.0);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn update_probe_ui(
    mut commands: Commands,
    mut state: ResMut<DeepProbeState>,
    mut cache: Local<ProbeUiCache>,
    font_res: Option<Res<ShaderOverlayFont>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut wheel: MessageReader<MouseWheel>,
    window_roots: Query<Entity, With<ProbeWindowRoot>>,
    hud_roots: Query<Entity, With<ProbeLiveHudRoot>>,
    mut scroll_q: Query<(&mut ScrollPosition, Option<&PointerState>), With<ProbeScrollBody>>,
    btn_q: Query<(&PointerState, &ProbeBtn), Changed<PointerState>>,
) {
    // 1. Handle button clicks.
    for (ps, btn) in &btn_q {
        if *ps != PointerState::Pressed {
            continue;
        }
        match *btn {
            ProbeBtn::StartTimed => {
                let secs = state.duration_secs;
                state.pending_actions.push(ProbeAction::StartTimed(secs));
            }
            ProbeBtn::StopTimed => {
                state.pending_actions.push(ProbeAction::StopCapture);
            }
            ProbeBtn::Duration(secs) => {
                state.duration_secs = secs;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeBtn::ToggleAutoClose => {
                state.auto_close_menu = !state.auto_close_menu;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeBtn::StartOrStopLive => {
                if state.is_live() {
                    state.pending_actions.push(ProbeAction::StopCapture);
                } else {
                    state.pending_actions.push(ProbeAction::StartLive);
                }
            }
            ProbeBtn::LiveWin(w) => {
                state.pending_actions.push(ProbeAction::SetLiveWindow(w));
            }
            ProbeBtn::ToggleLiveHud => {
                state.live_hud_enabled = !state.live_hud_enabled;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeBtn::StartOrStopSweep => {
                if state.is_sweeping() {
                    state.pending_actions.push(ProbeAction::StopSweep);
                } else {
                    state.pending_actions.push(ProbeAction::StartSweep);
                }
            }
            ProbeBtn::CopyFullReport => {
                state.pending_actions.push(ProbeAction::CopyFullReport);
            }
            ProbeBtn::CopySweepReport => {
                state.pending_actions.push(ProbeAction::CopySweepReport);
            }
            ProbeBtn::ToggleSweepSort => {
                state.sweep_sort_by_gpu = !state.sweep_sort_by_gpu;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeBtn::CloseWindow => {
                state.open = false;
                state.closed_this_frame = true;
                state.ui_rev = state.ui_rev.wrapping_add(1);
            }
            ProbeBtn::SelectTab(tab) => {
                if state.active_tab != tab {
                    state.active_tab = tab;
                    cache.scroll_y = 0.0;
                    state.ui_rev = state.ui_rev.wrapping_add(1);
                }
            }
        }
    }

    // 2. Mouse-wheel scrolling on the active probe body.
    let mut scroll_delta = 0.0f32;
    for ev in wheel.read() {
        let px = match ev.unit {
            MouseScrollUnit::Line => ev.y * 36.0,
            MouseScrollUnit::Pixel => ev.y,
        };
        scroll_delta -= px;
    }
    if state.open && scroll_delta.abs() > 0.01 {
        for (mut sp, _) in &mut scroll_q {
            sp.y = (sp.y + scroll_delta).max(0.0);
            cache.scroll_y = sp.y;
        }
    }

    let want_hud = should_show_live_hud(&state);
    let need_rebuild = cache.window_open != state.open
        || cache.hud_visible != want_hud
        || cache.last_rev != state.ui_rev;

    if !need_rebuild {
        return;
    }

    let font = font_res.as_deref().and_then(|f| f.0.clone());
    let win_h = windows.single().ok().map_or(1080.0, |w| w.height());
    let scale = (win_h / 1080.0).clamp(0.8, 1.6);

    // 3. Rebuild standalone F9 window when open or changed.
    for e in &window_roots {
        commands.entity(e).despawn();
    }
    if state.open {
        spawn_probe_window(&mut commands, &state, scale, cache.scroll_y, font.as_ref());
    }

    // 4. Rebuild compact corner LiveHud when active and window is closed.
    for e in &hud_roots {
        commands.entity(e).despawn();
    }
    if want_hud {
        spawn_live_hud(&mut commands, &state, scale, font.as_ref());
    }

    cache.window_open = state.open;
    cache.hud_visible = want_hud;
    cache.last_rev = state.ui_rev;
}

fn txt(s: impl Into<String>, px: f32, col: Color, font: Option<&Handle<Font>>) -> (Text, TextFont, TextColor) {
    let mut tf = TextFont { font_size: FontSize::Px(px), ..default() };
    if let Some(h) = font {
        tf = tf.with_font(h.clone());
    }
    (Text::new(s), tf, TextColor(col))
}

#[allow(clippy::too_many_arguments)]
fn spawn_btn(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    btn: ProbeBtn,
    bg: Color,
    fg: Color,
    px: f32,
    pad_h: f32,
    font: Option<&Handle<Font>>,
) {
    parent
        .spawn((
            UiButton,
            btn,
            Node {
                padding: UiRect::axes(Val::Px(pad_h), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(bg),
            BorderColor::all(BORDER_SUBTLE),
        ))
        .with_children(|b| {
            b.spawn(txt(label, px, fg, font));
        });
}

fn spawn_probe_window(
    commands: &mut Commands,
    state: &DeepProbeState,
    scale: f32,
    scroll_y: f32,
    font: Option<&Handle<Font>>,
) {
    let fs = 13.0 * scale;
    let fs_sm = 11.8 * scale;
    let fs_title = 15.0 * scale;

    commands
        .spawn((
            ProbeWindowRoot,
            GlobalZIndex(620),
            FocusPolicy::Block,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(5.0),
                top: Val::Percent(5.0),
                width: Val::Percent(90.0),
                height: Val::Percent(88.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(BG_WINDOW),
            BorderColor::all(BORDER_OUTER),
        ))
        .with_children(|root| {
            // Title Bar
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(12.0 * scale), Val::Px(7.0 * scale)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(BG_HEADER),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|hdr| {
                hdr.spawn(txt(
                    "NVForever Performance Probe  [F9 Window | Shift+F9 Live HUD | Esc Close]",
                    fs_title,
                    TXT_ACCENT,
                    font,
                ));
                spawn_btn(hdr, " X ", ProbeBtn::CloseWindow, BG_BTN_STOP, TXT_MAIN, fs_sm, 8.0 * scale, font);
            });

            // Top Action Bar (Timed Probe / Live Mode / Effect Sweep / Copy)
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(12.0 * scale), Val::Px(6.0 * scale)),
                    column_gap: Val::Px(6.0 * scale),
                    row_gap: Val::Px(4.0 * scale),
                    flex_wrap: FlexWrap::Wrap,
                    align_items: AlignItems::Center,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(BG_BAR),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|bar| {
                if state.is_capturing() && !state.is_live() {
                    spawn_btn(bar, "Stop Probe", ProbeBtn::StopTimed, BG_BTN_STOP, TXT_MAIN, fs_sm, 10.0 * scale, font);
                } else {
                    spawn_btn(bar, "Start Probe", ProbeBtn::StartTimed, BG_BTN_ACTIVE, TXT_MAIN, fs_sm, 10.0 * scale, font);
                }
                for secs in [5u32, 10, 20] {
                    let bg = if state.duration_secs == secs { BG_BTN_ACTIVE } else { BG_BTN };
                    spawn_btn(bar, &format!("{secs}s"), ProbeBtn::Duration(secs), bg, TXT_MAIN, fs_sm, 7.0 * scale, font);
                }
                let ac_lbl = if state.auto_close_menu { "[x] Auto-close" } else { "[ ] Auto-close" };
                spawn_btn(bar, ac_lbl, ProbeBtn::ToggleAutoClose, BG_BTN, TXT_MAIN, fs_sm, 7.0 * scale, font);

                if state.is_live() {
                    spawn_btn(bar, "Stop Live", ProbeBtn::StartOrStopLive, BG_BTN_STOP, TXT_MAIN, fs_sm, 10.0 * scale, font);
                } else {
                    spawn_btn(bar, "Start Live", ProbeBtn::StartOrStopLive, BG_BTN_LIVE, TXT_MAIN, fs_sm, 10.0 * scale, font);
                }
                let hud_lbl = if state.live_hud_enabled { "[x] Live HUD" } else { "[ ] Live HUD" };
                spawn_btn(bar, hud_lbl, ProbeBtn::ToggleLiveHud, BG_BTN, TXT_MAIN, fs_sm, 7.0 * scale, font);

                if state.is_sweeping() {
                    spawn_btn(bar, "Stop Sweep", ProbeBtn::StartOrStopSweep, BG_BTN_STOP, TXT_MAIN, fs_sm, 10.0 * scale, font);
                } else {
                    spawn_btn(bar, "Effect Sweep", ProbeBtn::StartOrStopSweep, BG_BTN_SWEEP, TXT_MAIN, fs_sm, 10.0 * scale, font);
                }

                if state.summary.valid {
                    spawn_btn(bar, "Copy Full Report", ProbeBtn::CopyFullReport, BG_BTN, TXT_CYAN, fs_sm, 9.0 * scale, font);
                }
                if state.sweep_summary.valid {
                    spawn_btn(bar, "Copy Sweep Report", ProbeBtn::CopySweepReport, BG_BTN, TXT_CYAN, fs_sm, 9.0 * scale, font);
                }
            });

            // Status / Progress Strip
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(12.0 * scale), Val::Px(4.0 * scale)),
                    justify_content: JustifyContent::SpaceBetween,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(BG_WINDOW),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|st| {
                let status_col = if state.is_sweeping() {
                    TXT_CYAN
                } else if state.is_capturing() {
                    TXT_GOOD
                } else {
                    TXT_MUTED
                };
                st.spawn(txt(state.progress_label(), fs_sm, status_col, font));
                if let Some((ref msg, _)) = state.copied_notice {
                    st.spawn(txt(msg.clone(), fs_sm, TXT_GOOD, font));
                }
            });

            // Horizontal Tab Bar (11 standalone tabs)
            root.spawn((
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::axes(Val::Px(10.0 * scale), Val::Px(5.0 * scale)),
                    column_gap: Val::Px(4.0 * scale),
                    row_gap: Val::Px(4.0 * scale),
                    flex_wrap: FlexWrap::Wrap,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(BG_BAR),
                BorderColor::all(BORDER_SUBTLE),
            ))
            .with_children(|tabs| {
                for &tab in ProbeTab::ALL {
                    let active = state.active_tab == tab;
                    let bg = if active { BG_BTN_ACTIVE } else { BG_BTN };
                    let fg = if active { TXT_MAIN } else { TXT_MUTED };
                    let mut lbl = tab.label().to_string();
                    if tab == ProbeTab::Spikes && state.summary.spike_count > 0 {
                        lbl = format!("Spikes ({})", state.summary.spike_count);
                    } else if tab == ProbeTab::Sweep && state.sweep_summary.valid {
                        lbl = format!("Sweep ({})", state.sweep_summary.rows.len());
                    }
                    spawn_btn(tabs, &lbl, ProbeBtn::SelectTab(tab), bg, fg, fs_sm, 8.0 * scale, font);
                }
            });

            // Scrollable Content Area
            root.spawn((
                ProbeScrollBody,
                UiButton,
                ScrollPosition(Vec2::new(0.0, scroll_y)),
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(12.0 * scale)),
                    row_gap: Val::Px(6.0 * scale),
                    overflow: Overflow::scroll_y(),
                    ..default()
                },
            ))
            .with_children(|body| {
                render_active_tab(body, state, fs, fs_sm, scale, font);
            });
        });
}

fn spawn_live_hud(
    commands: &mut Commands,
    state: &DeepProbeState,
    scale: f32,
    font: Option<&Handle<Font>>,
) {
    let fs = 12.0 * scale;
    let fs_sm = 11.0 * scale;

    commands
        .spawn((
            ProbeLiveHudRoot,
            GlobalZIndex(610),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(14.0 * scale),
                top: Val::Px(14.0 * scale),
                width: Val::Px(370.0 * scale),
                padding: UiRect::all(Val::Px(9.0 * scale)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0 * scale),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(BG_HUD),
            BorderColor::all(BORDER_OUTER),
        ))
        .with_children(|hud| {
            if state.is_sweeping() {
                hud.spawn(txt("PERF PROBE - EFFECT SWEEP", fs, TXT_CYAN, font));
                hud.spawn(txt(state.progress_label(), fs_sm, TXT_MAIN, font));
                hud.spawn(txt("Keep camera still; F9 to view/cancel", fs_sm, TXT_MUTED, font));
                return;
            }
            if state.is_capturing() && !state.is_live() {
                hud.spawn(txt("PERF PROBE - TIMED CAPTURE", fs, TXT_ACCENT, font));
                hud.spawn(txt(state.progress_label(), fs_sm, TXT_MAIN, font));
                return;
            }
            let lv = &state.live_view;
            hud.spawn(txt(
                format!("PERF PROBE LIVE [{}]  {:.0}s  (Shift+F9 stop | F9 window)", lv.window_label, lv.elapsed_sec),
                fs,
                TXT_GOOD,
                font,
            ));
            hud.spawn(txt(
                format!(
                    "{:.1} FPS ({:.2} ms) | p50 {:.2} | 1%L {:.1} | Max {:.1}",
                    lv.fps, lv.avg_ms, lv.p50_ms, lv.low_1pct_ms, lv.max_ms
                ),
                fs_sm,
                TXT_MAIN,
                font,
            ));
            hud.spawn(txt(
                format!(
                    "Main {:.2} | Rend {:.2} | Wait {:.2} | GPU {:.2} | Scr {:.2} ms",
                    lv.main_ms, lv.render_ms, lv.wait_ms, lv.gpu_ms, lv.script_ms
                ),
                fs_sm,
                TXT_CYAN,
                font,
            ));
            hud.spawn(txt(
                format!("Bottleneck: {} | Spikes: {}", lv.bottleneck, lv.spikes),
                fs_sm,
                if lv.spikes > 0 { TXT_WARN } else { TXT_ACCENT },
                font,
            ));
            if let Some((name, ms)) = lv.top_stages.first() {
                hud.spawn(txt(format!("Top CPU : {name} ({ms:.2} ms)"), fs_sm, TXT_MUTED, font));
            }
            if let Some((name, ms)) = lv.top_passes.first() {
                hud.spawn(txt(format!("Top GPU : {name} ({ms:.2} ms)"), fs_sm, TXT_MUTED, font));
            }
            if let Some((name, ms)) = lv.top_script_mods.first() {
                hud.spawn(txt(format!("Top Mod : {name} ({ms:.3} ms)"), fs_sm, TXT_MUTED, font));
            }
        });
}

fn render_active_tab(
    body: &mut ChildSpawnerCommands,
    state: &DeepProbeState,
    fs: f32,
    fs_sm: f32,
    scale: f32,
    font: Option<&Handle<Font>>,
) {
    match state.active_tab {
        ProbeTab::Live => render_live_tab(body, state, fs, fs_sm, scale, font),
        ProbeTab::Overview => render_overview_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::Subsystems => render_subsystems_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::StagesGpu => render_stages_gpu_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::ScriptsMods => render_scripts_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::Pipelines => render_pipelines_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::SceneCensus => render_census_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::Forever => {
            let f = if state.summary.valid { &state.summary.forever } else { &state.latest_forever };
            render_forever_tab(body, f, fs, fs_sm, scale, font);
        }
        ProbeTab::Spikes => render_spikes_tab(body, &state.summary, fs, fs_sm, scale, font),
        ProbeTab::Sweep => render_sweep_tab(body, &state.sweep_summary, state.sweep_sort_by_gpu, fs, fs_sm, scale, font),
        ProbeTab::FullReport => render_full_report_tab(body, &state.summary, fs_sm, font),
    }
}

fn section_heading(body: &mut ChildSpawnerCommands, title: &str, fs: f32, font: Option<&Handle<Font>>) {
    body.spawn((
        Node {
            width: Val::Percent(100.0),
            padding: UiRect::new(Val::Px(4.0), Val::Px(4.0), Val::Px(6.0), Val::Px(2.0)),
            border: UiRect::bottom(Val::Px(1.0)),
            ..default()
        },
        BorderColor::all(BORDER_SUBTLE),
    ))
    .with_children(|h| {
        h.spawn(txt(title, fs, TXT_ACCENT, font));
    });
}

fn kv_card(body: &mut ChildSpawnerCommands, rows: &[(&str, String, Color)], fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    body.spawn((
        Node {
            width: Val::Percent(100.0),
            padding: UiRect::all(Val::Px(8.0 * scale)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(3.0 * scale),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(BG_CARD),
        BorderColor::all(BORDER_SUBTLE),
    ))
    .with_children(|card| {
        for (k, v, col) in rows {
            card.spawn(Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|r| {
                r.spawn(txt(*k, fs_sm, TXT_MUTED, font));
                r.spawn(txt(v.clone(), fs_sm, *col, font));
            });
        }
    });
}

fn table_row(
    body: &mut ChildSpawnerCommands,
    cols: &[(&str, f32, Color)],
    bg: Color,
    fs_sm: f32,
    scale: f32,
    font: Option<&Handle<Font>>,
) {
    body.spawn((
        Node {
            width: Val::Percent(100.0),
            padding: UiRect::axes(Val::Px(6.0 * scale), Val::Px(3.0 * scale)),
            column_gap: Val::Px(8.0 * scale),
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(bg),
    ))
    .with_children(|r| {
        for (text, pct, col) in cols {
            r.spawn(Node { width: Val::Percent(*pct), overflow: Overflow::clip(), ..default() })
                .with_children(|c| {
                    c.spawn(txt(*text, fs_sm, *col, font));
                });
        }
    });
}

fn empty_hint(body: &mut ChildSpawnerCommands, msg: &str, fs: f32, font: Option<&Handle<Font>>) {
    body.spawn(txt(msg, fs, TXT_MUTED, font));
}

fn render_live_tab(
    body: &mut ChildSpawnerCommands,
    state: &DeepProbeState,
    fs: f32,
    fs_sm: f32,
    scale: f32,
    font: Option<&Handle<Font>>,
) {
    body.spawn(Node {
        column_gap: Val::Px(6.0 * scale),
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|row| {
        row.spawn(txt("Rolling Window:", fs_sm, TXT_MUTED, font));
        for w in [LiveWindow::Sec1, LiveWindow::Sec10, LiveWindow::Session] {
            let bg = if state.live_window == w { BG_BTN_ACTIVE } else { BG_BTN };
            spawn_btn(row, w.label(), ProbeBtn::LiveWin(w), bg, TXT_MAIN, fs_sm, 8.0 * scale, font);
        }
    });

    let lv: &LiveView = &state.live_view;
    if !lv.active && lv.frames == 0 {
        empty_hint(body, "Click 'Start Live' or press Shift+F9 to start continuous rolling profiling & frames.csv logging.", fs, font);
        return;
    }

    kv_card(
        body,
        &[
            ("Window / Elapsed", format!("{} ({:.0}s, {} frames)", lv.window_label, lv.elapsed_sec, lv.frames), TXT_MAIN),
            ("Frame Time / FPS", format!("{:.2} ms ({:.1} FPS) | p50 {:.2} | 1% low {:.2} | max {:.2}", lv.avg_ms, lv.fps, lv.p50_ms, lv.low_1pct_ms, lv.max_ms), TXT_GOOD),
            ("CPU / GPU Split", format!("Main {:.2} ms | Render {:.2} ms | Wait {:.2} ms | GPU {:.2} ms | Scripts {:.3} ms", lv.main_ms, lv.render_ms, lv.wait_ms, lv.gpu_ms, lv.script_ms), TXT_CYAN),
            ("Bottleneck", lv.bottleneck.clone(), TXT_ACCENT),
            ("Spikes", format!("{} spike frames", lv.spikes), if lv.spikes > 0 { TXT_WARN } else { TXT_GOOD }),
            ("Autosave Folder", lv.folder_path.clone(), TXT_MUTED),
        ],
        fs_sm,
        scale,
        font,
    );

    section_heading(body, "Top CPU Stages (Live Window)", fs, font);
    for (i, (n, ms)) in lv.top_stages.iter().enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let ms_s = format!("{ms:.3} ms");
        table_row(body, &[(n.as_str(), 75.0, TXT_MAIN), (&ms_s, 25.0, TXT_CYAN)], bg, fs_sm, scale, font);
    }

    section_heading(body, "Top Vulkan GPU Passes (Live Window)", fs, font);
    for (i, (n, ms)) in lv.top_passes.iter().enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let ms_s = format!("{ms:.3} ms");
        table_row(body, &[(n.as_str(), 75.0, TXT_MAIN), (&ms_s, 25.0, TXT_ACCENT)], bg, fs_sm, scale, font);
    }

    if !lv.top_script_mods.is_empty() {
        section_heading(body, "Top Script Mods (Live Window)", fs, font);
        for (i, (n, ms)) in lv.top_script_mods.iter().enumerate() {
            let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
            let ms_s = format!("{ms:.4} ms");
            table_row(body, &[(n.as_str(), 75.0, TXT_MAIN), (&ms_s, 25.0, TXT_GOOD)], bg, fs_sm, scale, font);
        }
    }
    if !lv.recent_spikes.is_empty() {
        section_heading(body, "Recent Spike Frames", fs, font);
        for (i, sp) in lv.recent_spikes.iter().take(6).enumerate() {
            let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
            let fr = format!("#{}", sp.frame);
            let ms = format!("{:.1} ms", sp.ms);
            table_row(body, &[(&fr, 12.0, TXT_MUTED), (&ms, 16.0, TXT_WARN), (&sp.top_stages, 72.0, TXT_MAIN)], bg, fs_sm, scale, font);
        }
    }
}

fn render_overview_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    if !s.valid {
        empty_hint(body, "No probe capture yet. Click 'Start Probe' (5s / 10s / 20s), 'Start Live', or 'Effect Sweep'.", fs, font);
        return;
    }
    let fps = if s.avg_ms > 0.001 { 1000.0 / s.avg_ms } else { 0.0 };
    let low1_fps = if s.low_1pct_ms > 0.001 { 1000.0 / s.low_1pct_ms } else { 0.0 };
    kv_card(
        body,
        &[
            ("Runtime", s.runtime_desc.clone(), TXT_MAIN),
            ("Location", s.location.clone(), TXT_MAIN),
            ("Capture", format!("{:.2} s ({} frames) | Probe overhead {:.3} ms/f", s.duration_sec, s.frames, s.probe_ms), TXT_MUTED),
            ("Bottleneck Diagnosis", s.bottleneck.clone(), TXT_ACCENT),
            ("Framerate / Avg", format!("{:.1} FPS  ({:.2} ms avg)", fps, s.avg_ms), TXT_GOOD),
            ("Percentiles", format!("p50 {:.2} ms | p95 {:.2} ms | p99 {:.2} ms | Max {:.2} ms", s.p50_ms, s.p95_ms, s.p99_ms, s.max_ms), TXT_MAIN),
            ("Lows & Spikes", format!("1% Low {:.2} ms ({:.1} FPS) | 0.1% Low {:.2} ms | Spikes (>{:.1} ms): {}", s.low_1pct_ms, low1_fps, s.low_01pct_ms, s.spike_threshold_ms, s.spike_count), if s.spike_count > 0 { TXT_WARN } else { TXT_GOOD }),
            ("CPU / GPU Split", format!("Main CPU {:.2} ms | Render CPU {:.2} ms | Wait {:.2} ms | GPU {:.2} ms | Scripts {:.3} ms", s.main_ms, s.render_ms, s.wait_ms, s.gpu_ms, s.script_ms), TXT_CYAN),
            ("Process CPU Load", s.cores_busy.map_or_else(|| "--".into(), |c| format!("{c:.2} cores busy")), TXT_MAIN),
            ("Saved Report", s.report_path.clone(), TXT_MUTED),
        ],
        fs_sm,
        scale,
        font,
    );
}

fn render_subsystems_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    if !s.valid || s.subsystems.is_empty() {
        empty_hint(body, "Run a Timed or Live probe to populate the Engine Subsystems breakdown.", fs, font);
        return;
    }
    section_heading(body, "Engine Subsystems (Native Rust Crate / System Buckets)", fs, font);
    table_row(
        body,
        &[("Subsystem", 44.0, TXT_ACCENT), ("Avg ms", 14.0, TXT_ACCENT), ("Max ms", 14.0, TXT_ACCENT), ("Share", 14.0, TXT_ACCENT), ("Spans", 14.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.subsystems.iter().enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let a = format!("{:.3}", r.avg_ms);
        let m = format!("{:.3}", r.max_ms);
        let p = format!("{:.1}%", r.pct);
        let c = format!("{}", r.span_count);
        table_row(body, &[(&r.name, 44.0, TXT_MAIN), (&a, 14.0, TXT_CYAN), (&m, 14.0, TXT_WARN), (&p, 14.0, TXT_GOOD), (&c, 14.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }
}

fn render_stages_gpu_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    if !s.valid {
        empty_hint(body, "Run a Timed or Live probe to view CPU stages and Vulkan GPU passes.", fs, font);
        return;
    }
    section_heading(body, "Top CPU Engine Stages / Systems", fs, font);
    table_row(
        body,
        &[("Stage / System", 36.0, TXT_ACCENT), ("Subsystem", 22.0, TXT_ACCENT), ("Avg ms", 10.0, TXT_ACCENT), ("p95 ms", 10.0, TXT_ACCENT), ("Max ms", 11.0, TXT_ACCENT), ("Calls/f", 11.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.stages.iter().take(24).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let a = format!("{:.3}", r.avg_ms);
        let p95 = format!("{:.3}", r.p95_ms);
        let m = format!("{:.3}", r.max_ms);
        let c = format!("{:.1}", r.calls_per_frame);
        table_row(body, &[(&r.name, 36.0, TXT_MAIN), (&r.subsystem, 22.0, TXT_MUTED), (&a, 10.0, TXT_CYAN), (&p95, 10.0, TXT_MAIN), (&m, 11.0, TXT_WARN), (&c, 11.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }

    section_heading(body, "Vulkan GPU Render & Compute Passes", fs, font);
    table_row(
        body,
        &[("GPU Pass", 40.0, TXT_ACCENT), ("PerF ms", 12.0, TXT_ACCENT), ("AvgRun", 12.0, TXT_ACCENT), ("p50 ms", 12.0, TXT_ACCENT), ("p90 ms", 12.0, TXT_ACCENT), ("Max ms", 12.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.gpu_passes.iter().take(28).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let pf = format!("{:.3}", r.per_frame_ms);
        let ar = format!("{:.3}", r.avg_run_ms);
        let p50 = format!("{:.3}", r.p50_ms);
        let p90 = format!("{:.3}", r.p90_ms);
        let m = format!("{:.3}", r.max_ms);
        table_row(body, &[(&r.name, 40.0, TXT_MAIN), (&pf, 12.0, TXT_ACCENT), (&ar, 12.0, TXT_CYAN), (&p50, 12.0, TXT_MAIN), (&p90, 12.0, TXT_MAIN), (&m, 12.0, TXT_WARN)], bg, fs_sm, scale, font);
    }
}

fn render_scripts_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    if !s.valid {
        empty_hint(body, "Run a Timed or Live probe to view per-ESP/ESM mod and per-script timings.", fs, font);
        return;
    }
    section_heading(body, "Scripts Grouped by Owning ESP / ESM Mod", fs, font);
    if s.script_mods.is_empty() {
        empty_hint(body, "No scripts executed during the capture window.", fs_sm, font);
        return;
    }
    table_row(
        body,
        &[("ESP / ESM Mod", 38.0, TXT_ACCENT), ("Self ms", 13.0, TXT_ACCENT), ("Incl ms", 13.0, TXT_ACCENT), ("Calls/f", 12.0, TXT_ACCENT), ("Max ms", 12.0, TXT_ACCENT), ("Scripts", 12.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.script_mods.iter().take(20).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let sm = format!("{:.4}", r.self_ms);
        let im = format!("{:.4}", r.incl_ms);
        let cf = format!("{:.1}", r.calls_per_frame);
        let mx = format!("{:.3}", r.max_call_ms);
        let un = format!("{}", r.unique_scripts);
        table_row(body, &[(&r.mod_name, 38.0, TXT_MAIN), (&sm, 13.0, TXT_GOOD), (&im, 13.0, TXT_CYAN), (&cf, 12.0, TXT_MAIN), (&mx, 12.0, TXT_WARN), (&un, 12.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }

    section_heading(body, "Top Individual Scripts", fs, font);
    table_row(
        body,
        &[("Script", 30.0, TXT_ACCENT), ("Plugin", 24.0, TXT_ACCENT), ("FormID", 13.0, TXT_ACCENT), ("Self ms", 11.0, TXT_ACCENT), ("Calls/f", 11.0, TXT_ACCENT), ("Max ms", 11.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.scripts.iter().take(25).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let fid = format!("0x{:08X}", r.form_id);
        let sm = format!("{:.4}", r.self_ms);
        let cf = format!("{:.1}", r.calls_per_frame);
        let mx = format!("{:.3}", r.max_call_ms);
        table_row(body, &[(&r.label, 30.0, TXT_MAIN), (&r.mod_name, 24.0, TXT_MUTED), (&fid, 13.0, TXT_MUTED), (&sm, 11.0, TXT_GOOD), (&cf, 11.0, TXT_MAIN), (&mx, 11.0, TXT_WARN)], bg, fs_sm, scale, font);
    }
}

fn render_pipelines_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    let (ready, waiting) = if s.valid {
        (s.forever.pipelines_ready, s.forever.pipelines_waiting)
    } else {
        crate::profile::pipeline_snapshot()
    };
    let (ob, mb, sb, ti) = crate::profile::phase_bin_snapshot();
    kv_card(
        body,
        &[
            ("Vulkan PipelineCache", format!("{ready} ready | {waiting} compiling"), if waiting > 0 { TXT_WARN } else { TXT_GOOD }),
            ("Render Phase Bins", format!("Opaque: {ob} | Alpha-Mask: {mb} | Shadow: {sb} | Transparent items: {ti}"), TXT_CYAN),
        ],
        fs_sm,
        scale,
        font,
    );
    if !s.valid || s.gpu_passes.is_empty() {
        empty_hint(body, "Run a Timed or Live probe for per-pass GPU pipeline & sub-pass timings.", fs_sm, font);
        return;
    }
    section_heading(body, "All Timed Vulkan Graphics & Compute Passes", fs, font);
    table_row(
        body,
        &[("Pass / Shader Scope", 42.0, TXT_ACCENT), ("Kind", 12.0, TXT_ACCENT), ("PerF ms", 12.0, TXT_ACCENT), ("p50 ms", 11.0, TXT_ACCENT), ("Max ms", 11.0, TXT_ACCENT), ("Samples", 12.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, r) in s.gpu_passes.iter().enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let kind = if r.is_subpass { "Sub/Compute" } else { "RenderPass" };
        let pf = format!("{:.3}", r.per_frame_ms);
        let p50 = format!("{:.3}", r.p50_ms);
        let mx = format!("{:.3}", r.max_ms);
        let sm = format!("{}", r.samples);
        table_row(body, &[(&r.name, 42.0, TXT_MAIN), (kind, 12.0, TXT_MUTED), (&pf, 12.0, TXT_ACCENT), (&p50, 11.0, TXT_CYAN), (&mx, 11.0, TXT_WARN), (&sm, 12.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }
}

fn render_census_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    let c = &s.census;
    if !c.valid {
        empty_hint(body, "Run a Timed or Live probe to capture the 1-frame Scene / Draw / Light / Actor Census.", fs, font);
        return;
    }
    kv_card(
        body,
        &[
            ("Location", c.cell_desc.clone(), TXT_MAIN),
            ("Loaded World", format!("{} cells | {} refs ({} outer-ring) | {} actors | {} ECS entities", c.loaded_cells, c.loaded_refs, c.ring_refs, c.loaded_actors, c.total_entities), TXT_CYAN),
            ("Mesh Entities", format!("{} meshes | {} skinned | {} shadow casters", c.mesh_entities, c.skinned_meshes, c.shadow_casters), TXT_MAIN),
            ("Render Phase Bins", format!("Opaque {} | Alpha-Mask {} | Shadow {} | Transparent {}", c.opaque_bins, c.alpha_mask_bins, c.shadow_bins, c.transparent_items), TXT_ACCENT),
            ("Lights", format!("{} directional | {} point | {} spot | {} ALCS shadow-casting", c.dir_lights, c.point_lights, c.spot_lights, c.alcs_shadow_lights), TXT_GOOD),
        ],
        fs_sm,
        scale,
        font,
    );

    section_heading(body, "Spawned Meshes by Owning ESP / ESM Plugin", fs, font);
    table_row(
        body,
        &[("Plugin", 44.0, TXT_ACCENT), ("Refs", 14.0, TXT_ACCENT), ("Meshes", 14.0, TXT_ACCENT), ("Skinned", 14.0, TXT_ACCENT), ("Shadows", 14.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, m) in c.by_mod.iter().take(18).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let re = format!("{}", m.entities);
        let me = format!("{}", m.meshes);
        let sk = format!("{}", m.skinned);
        let sh = format!("{}", m.shadow_casters);
        table_row(body, &[(&m.mod_name, 44.0, TXT_MAIN), (&re, 14.0, TXT_MUTED), (&me, 14.0, TXT_CYAN), (&sk, 14.0, TXT_ACCENT), (&sh, 14.0, TXT_MAIN)], bg, fs_sm, scale, font);
    }

    if !c.top_meshes.is_empty() {
        section_heading(body, "Top Repeated Spawned Meshes", fs, font);
        table_row(
            body,
            &[("Mesh / Ref", 42.0, TXT_ACCENT), ("Plugin", 30.0, TXT_ACCENT), ("Count", 14.0, TXT_ACCENT), ("Skinned", 14.0, TXT_ACCENT)],
            BG_HEADER,
            fs_sm,
            scale,
            font,
        );
        for (i, m) in c.top_meshes.iter().take(16).enumerate() {
            let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
            let cnt = format!("{}", m.instances);
            let sk = if m.skinned { "yes" } else { "no" };
            table_row(body, &[(&m.label, 42.0, TXT_MAIN), (&m.mod_name, 30.0, TXT_MUTED), (&cnt, 14.0, TXT_CYAN), (sk, 14.0, TXT_ACCENT)], bg, fs_sm, scale, font);
        }
    }
}

fn render_forever_tab(body: &mut ChildSpawnerCommands, f: &super::stats::ForeverTelemetry, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    section_heading(body, "VRAM & Memory Pools", fs, font);
    let vram = match (f.vram_used_mb, f.vram_budget_mb) {
        (Some(u), Some(b)) => format!("{u} / {b} MB{}", if f.vram_pressed { "  [MEMORY PRESSURE]" } else { "" }),
        (Some(u), None) => format!("{u} MB"),
        _ => "--".into(),
    };
    let ram = match (f.ram_used_mb, f.ram_share_pct) {
        (Some(m), Some(p)) => format!("{m} MB ({p:.0}% system RAM)"),
        (Some(m), None) => format!("{m} MB"),
        (None, Some(p)) => format!("{p:.0}% system RAM"),
        _ => "--".into(),
    };
    kv_card(
        body,
        &[
            ("GPU VRAM", vram, if f.vram_pressed { TXT_WARN } else { TXT_GOOD }),
            ("Process RAM", ram, TXT_MAIN),
            ("Loaded GPU Assets", format!("{} Mesh assets | {} Image textures | ~{:.1} MB GPU Grass working set", f.loaded_mesh_assets, f.loaded_image_assets, f.est_grass_gpu_mb), TXT_CYAN),
            ("Vulkan PipelineCache", format!("{} ready | {} compiling", f.pipelines_ready, f.pipelines_waiting), if f.pipelines_waiting > 0 { TXT_WARN } else { TXT_GOOD }),
        ],
        fs_sm,
        scale,
        font,
    );

    section_heading(body, "GPU Grass Scatter & LOD Cards", fs, font);
    kv_card(
        body,
        &[
            ("Status", if f.grass_enabled { "ON (Compute Scatter + DrawIndexedIndirect)".into() } else { "OFF".into() }, if f.grass_enabled { TXT_GOOD } else { TXT_MUTED }),
            ("Active Cells / Buckets", format!("{}/{} cell slots | {} buckets | Pool cap {} plants", f.grass_active_cells, f.grass_max_cells, f.grass_bucket_count, f.grass_max_plants), TXT_CYAN),
            ("Density & LOD", format!("Density {:.0}% | Spacing {:.0} | LOD1 {} ({:.0}u) | Cascade-0 Shadows {}", f.grass_density_pct, f.grass_spacing, if f.grass_lod_enabled { "ON" } else { "OFF" }, f.grass_lod_dist, if f.grass_shadows { "ON" } else { "OFF" }), TXT_MAIN),
        ],
        fs_sm,
        scale,
        font,
    );

    section_heading(body, "Upscaler, Frame Gen & Physics / Actors", fs, font);
    let res = match (f.internal_res, f.output_res) {
        (Some((iw, ih)), Some((ow, oh))) => format!("{iw}x{ih} -> {ow}x{oh}"),
        (None, Some((ow, oh))) => format!("{ow}x{oh}"),
        _ => "--".into(),
    };
    kv_card(
        body,
        &[
            ("Upscaler / Resolution", format!("{} | {}", f.upscaler_desc, res), TXT_MAIN),
            ("AA & Frame Generation", format!("{} | Frame Gen: {}", f.anti_aliasing_desc, if f.frame_gen_active { "ON" } else { "OFF" }), TXT_CYAN),
            ("Physics (Rapier3D)", format!("Rate {} Hz | {} bodies | {} colliders", f.physics_rate_hz, f.phys_active_bodies, f.phys_colliders), TXT_MAIN),
            ("Active Actors", format!("{} loaded actors (LOD near/mid/far: {} / {} / {})", f.actor_count, f.actor_lod_near, f.actor_lod_mid, f.actor_lod_far), TXT_MAIN),
            ("Active Feature Flags", f.active_features_summary.clone(), TXT_ACCENT),
        ],
        fs_sm,
        scale,
        font,
    );
}

fn render_spikes_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs: f32, fs_sm: f32, scale: f32, font: Option<&Handle<Font>>) {
    if !s.valid || s.spikes.is_empty() {
        empty_hint(body, "No spike frames recorded in the latest capture.", fs, font);
        return;
    }
    section_heading(
        body,
        &format!("Spike Frames (showing {} of {}, threshold >{:.1} ms)", s.spikes.len(), s.spike_count, s.spike_threshold_ms),
        fs,
        font,
    );
    table_row(
        body,
        &[("Frame", 9.0, TXT_ACCENT), ("Total", 10.0, TXT_ACCENT), ("Main", 9.0, TXT_ACCENT), ("GPU", 9.0, TXT_ACCENT), ("Scr", 8.0, TXT_ACCENT), ("Top Stages", 30.0, TXT_ACCENT), ("Top Script / Note", 25.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    for (i, sp) in s.spikes.iter().take(32).enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let fr = format!("#{}", sp.frame);
        let tot = format!("{:.1}ms", sp.ms);
        let mn = format!("{:.1}", sp.main_ms);
        let gp = format!("{:.1}", sp.gpu_ms);
        let sc = format!("{:.2}", sp.script_ms);
        let note = if sp.extra.is_empty() {
            sp.top_script.clone()
        } else if sp.top_script.is_empty() {
            sp.extra.clone()
        } else {
            format!("{} | {}", sp.top_script, sp.extra)
        };
        table_row(body, &[(&fr, 9.0, TXT_MUTED), (&tot, 10.0, TXT_WARN), (&mn, 9.0, TXT_CYAN), (&gp, 9.0, TXT_ACCENT), (&sc, 8.0, TXT_GOOD), (&sp.top_stages, 30.0, TXT_MAIN), (&note, 25.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }
}

fn render_sweep_tab(
    body: &mut ChildSpawnerCommands,
    sw: &SweepSummary,
    sort_by_gpu: bool,
    fs: f32,
    fs_sm: f32,
    scale: f32,
    font: Option<&Handle<Font>>,
) {
    if !sw.valid {
        empty_hint(body, "Click 'Effect Sweep' to automatically benchmark every active live graphics/shader feature one-by-one (restores all settings cleanly, never modifies TOML/INI).", fs, font);
        return;
    }
    let base_fps = if sw.base_avg_ms > 0.001 { 1000.0 / sw.base_avg_ms } else { 0.0 };
    kv_card(
        body,
        &[
            ("Baseline", format!("{:.1} FPS ({:.2} ms avg | p50 {:.2} ms | GPU {:.2} | Main {:.2} | Render {:.2} ms, {} frames)", base_fps, sw.base_avg_ms, sw.base_p50_ms, sw.base_gpu_ms, sw.base_main_ms, sw.base_render_ms, sw.base_frames), TXT_GOOD),
            ("Report Path", sw.report_path.clone(), TXT_MUTED),
            ("Skipped (Restart-Only)", if sw.skipped_restart_only.is_empty() { "None".into() } else { sw.skipped_restart_only.join(", ") }, TXT_MUTED),
        ],
        fs_sm,
        scale,
        font,
    );

    body.spawn(Node {
        width: Val::Percent(100.0),
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        padding: UiRect::new(Val::Px(4.0), Val::Px(4.0), Val::Px(6.0), Val::Px(2.0)),
        border: UiRect::bottom(Val::Px(1.0)),
        ..default()
    })
    .insert(BorderColor::all(BORDER_SUBTLE))
    .with_children(|hdr| {
        let title = if sort_by_gpu {
            "Per-Effect Cost Sorted by dGPU ms (Positive = Faster GPU When Disabled)"
        } else {
            "Per-Effect Cost Sorted by dP50 ms (Positive = Faster Frame When Disabled)"
        };
        hdr.spawn(txt(title, fs, TXT_ACCENT, font));
        let btn_lbl = if sort_by_gpu { "Sort: dGPU ms" } else { "Sort: dP50 ms" };
        spawn_btn(hdr, btn_lbl, ProbeBtn::ToggleSweepSort, BG_BTN, TXT_CYAN, fs_sm, 8.0 * scale, font);
    });

    table_row(
        body,
        &[("Effect / Feature", 32.0, TXT_ACCENT), ("Cat", 10.0, TXT_ACCENT), ("dP50 ms", 10.0, TXT_ACCENT), ("dAvg ms", 10.0, TXT_ACCENT), ("dGPU ms", 10.0, TXT_ACCENT), ("dMain", 9.0, TXT_ACCENT), ("Off p50", 10.0, TXT_ACCENT), ("Off GPU", 9.0, TXT_ACCENT)],
        BG_HEADER,
        fs_sm,
        scale,
        font,
    );
    let mut rows = sw.rows.clone();
    if sort_by_gpu {
        rows.sort_by(|a, b| b.delta_gpu_ms.total_cmp(&a.delta_gpu_ms));
    }
    for (i, r) in rows.iter().enumerate() {
        let bg = if i % 2 == 0 { BG_CARD } else { BG_ROW_ALT };
        let dp50 = format!("{:+.3}", r.delta_p50_ms);
        let davg = format!("{:+.3}", r.delta_avg_ms);
        let dgpu = format!("{:+.3}", r.delta_gpu_ms);
        let dmn = format!("{:+.3}", r.delta_main_ms);
        let op50 = format!("{:.2}", r.off_p50_ms);
        let ogpu = format!("{:.2}", r.off_gpu_ms);
        let primary = if sort_by_gpu { r.delta_gpu_ms } else { r.delta_p50_ms };
        let col = if primary >= 0.5 { TXT_WARN } else if primary >= 0.15 { TXT_ACCENT } else { TXT_GOOD };
        let (p50_col, gpu_col) = if sort_by_gpu { (TXT_MAIN, col) } else { (col, TXT_CYAN) };
        table_row(body, &[(&r.name, 32.0, TXT_MAIN), (&r.category, 10.0, TXT_MUTED), (&dp50, 10.0, p50_col), (&davg, 10.0, TXT_MAIN), (&dgpu, 10.0, gpu_col), (&dmn, 9.0, TXT_MUTED), (&op50, 10.0, TXT_MAIN), (&ogpu, 9.0, TXT_MUTED)], bg, fs_sm, scale, font);
    }
}

fn render_full_report_tab(body: &mut ChildSpawnerCommands, s: &ProbeSummary, fs_sm: f32, font: Option<&Handle<Font>>) {
    if !s.valid || s.report_text.is_empty() {
        empty_hint(body, "Run a Timed or Live probe first to view the full plain-text report.", fs_sm, font);
        return;
    }
    body.spawn(txt(s.report_text.clone(), fs_sm * 0.92, TXT_MAIN, font));
}

pub(super) fn should_show_live_hud(state: &DeepProbeState) -> bool {
    if state.open {
        return false;
    }
    if state.is_sweeping() {
        return true;
    }
    if state.is_live() {
        return state.live_hud_enabled;
    }
    state.is_capturing()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn want_hud_respects_live_hud_toggle() {
        let mut st = DeepProbeState::default();
        assert!(!should_show_live_hud(&st));

        // Live mode with Live HUD enabled -> shown when window closed, hidden when open.
        st.start_live_for_test();
        st.open = false;
        st.live_hud_enabled = true;
        assert!(should_show_live_hud(&st));
        st.live_hud_enabled = false;
        assert!(!should_show_live_hud(&st), "unchecking Live HUD must hide HUD during Live Mode");
        st.live_hud_enabled = true;
        st.open = true;
        assert!(!should_show_live_hud(&st), "HUD hidden while F9 window is open");
    }
}
