//! Dismissible Bevy UI modal popup for structured co-op join failures [design].
//!
//! Renders above both `LobbyRoot` (`GlobalZIndex(120)`) and the world/main menu at
//! `GlobalZIndex(nvf_play::pause::FORM_Z)` using [`FormOver`] so Enter/Esc/clicks never leak
//! through to underlying screens. Works cleanly in headless unit tests without window or
//! input plugins.

use super::{connect, Coop};
use bevy::image::CompressedImageFormatSupport;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use fnv_util::words::{tr, tr_str, trf};
use nvf_assets::GameData;
use nvf_build::Build;
use nvf_coop::join_error::{AuthOrCodeKind, JoinError, JoinErrorDetail, RejectKind, DIFF_CAP};
use nvf_play::interface::{amber, bc_supported, set_line, u, Face};
use nvf_play::pause::FormOver;
use nvf_play::start_menu::Faces;
use nvf_play::ui_pointer::{Button as UiButton, PointerState};

const PANEL_WIDTH: f32 = 1120.0;
const TEXT_WIDTH: f32 = PANEL_WIDTH - 48.0;
const BOX_INNER_WIDTH: f32 = TEXT_WIDTH - 24.0;
const VIEW_LINES: usize = 16;

#[derive(Component)]
struct DialogRoot;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Dismiss,
    PageUp,
    PageDown,
    Up,
    Down,
    Home,
    End,
}

const NAV_CODES: [(KeyCode, Nav); 9] = [
    (KeyCode::Escape, Nav::Dismiss),
    (KeyCode::Enter, Nav::Dismiss),
    (KeyCode::NumpadEnter, Nav::Dismiss),
    (KeyCode::PageUp, Nav::PageUp),
    (KeyCode::PageDown, Nav::PageDown),
    (KeyCode::ArrowUp, Nav::Up),
    (KeyCode::ArrowDown, Nav::Down),
    (KeyCode::Home, Nav::Home),
    (KeyCode::End, Nav::End),
];

/// Color weight for one formatted logical line inside the modal body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Bright,
    Dim,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SectionLine {
    text: String,
    tone: Tone,
}

#[derive(Clone)]
struct RenderedLine {
    line: fnv_font::Line,
    tone: Tone,
}

/// Resource driving the co-op join failure modal dialog.
#[derive(Resource, Default)]
pub(super) struct JoinErrorDialog {
    pub(super) open: bool,
    pub(super) title: String,
    logical_lines: Vec<SectionLine>,
    rendered_lines: Vec<RenderedLine>,
    scroll: usize,
    faces: Option<Faces>,
    dirty: bool,
    closing: bool,
    just_opened: bool,
}

impl JoinErrorDialog {
    fn max_scroll(&self) -> usize {
        self.rendered_lines.len().saturating_sub(VIEW_LINES)
    }

    fn scroll_by(&mut self, delta: isize) {
        let next = (self.scroll as isize + delta).clamp(0, self.max_scroll() as isize) as usize;
        if next != self.scroll {
            self.scroll = next;
            self.dirty = true;
        }
    }

    pub(super) fn show(&mut self, err: &JoinError) {
        let (title, lines) = format_error(err);
        self.open = true;
        self.title = title;
        self.logical_lines = lines;
        self.scroll = 0;
        self.closing = false;
        self.just_opened = true;
        self.dirty = true;
        self.rebuild_wrapped_lines();
    }

    fn rebuild_wrapped_lines(&mut self) {
        let Some(faces) = &self.faces else {
            self.rendered_lines.clear();
            return;
        };
        let mut out = Vec::new();
        for entry in &self.logical_lines {
            if entry.text.is_empty() {
                out.push(RenderedLine {
                    line: fnv_font::Line::default(),
                    tone: entry.tone,
                });
                continue;
            }
            for wrapped in faces.small.font.lines(&entry.text, Some(BOX_INNER_WIDTH)) {
                out.push(RenderedLine {
                    line: wrapped,
                    tone: entry.tone,
                });
            }
        }
        self.rendered_lines = out;
    }

    pub(super) fn dismiss(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.closing = true;
        self.just_opened = false;
        self.dirty = true;
    }
}

pub(super) fn add(app: &mut App) {
    app.init_resource::<JoinErrorDialog>()
        .add_systems(PreUpdate, clear_form_over)
        .add_systems(
            Update,
            (
                open.after(connect::poll).after(super::take_events),
                keys.run_if(resource_exists::<Messages<KeyboardInput>>)
                    .run_if(resource_exists::<ButtonInput<KeyCode>>),
                wheel.run_if(resource_exists::<Messages<MouseWheel>>),
                clicks,
                draw,
            )
                .chain(),
        );
}

fn clear_form_over(mut d: ResMut<JoinErrorDialog>, over: Option<ResMut<FormOver>>) {
    if d.closing {
        d.closing = false;
        if let Some(mut over) = over {
            over.set_if_neq(FormOver(false));
        }
    }
}

fn open(
    mut coop: ResMut<Coop>,
    mut d: ResMut<JoinErrorDialog>,
    over: Option<ResMut<FormOver>>,
    data: Option<Res<GameData>>,
    images: Option<ResMut<Assets<Image>>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
) {
    let Some(err) = coop.pending_error_popup.take() else {
        return;
    };
    if d.faces.is_none() {
        if let Some(mut images) = images {
            d.faces = Some(Faces::load(data.as_deref(), &mut images, bc_supported(formats.as_deref())));
        }
    }
    d.show(&err);
    if let Some(mut over) = over {
        over.set_if_neq(FormOver(true));
    }
}

fn nav_presses(typed: &[KeyboardInput], keys: &ButtonInput<KeyCode>) -> Vec<Nav> {
    let mut out: Vec<Nav> = typed
        .iter()
        .filter(|k| k.state.is_pressed())
        .filter_map(|k| match k.logical_key {
            Key::Escape | Key::Enter => Some(Nav::Dismiss),
            Key::PageUp => Some(Nav::PageUp),
            Key::PageDown => Some(Nav::PageDown),
            Key::ArrowUp => Some(Nav::Up),
            Key::ArrowDown => Some(Nav::Down),
            Key::Home => Some(Nav::Home),
            Key::End => Some(Nav::End),
            _ => None,
        })
        .collect();
    for (code, nav) in NAV_CODES {
        let typed_now = typed.iter().any(|k| k.state.is_pressed() && !k.repeat && k.key_code == code);
        if keys.just_pressed(code) && !typed_now {
            out.push(nav);
        }
    }
    out
}

fn keys(
    mut typed: MessageReader<KeyboardInput>,
    held: Res<ButtonInput<KeyCode>>,
    mut d: ResMut<JoinErrorDialog>,
    mut sounds: Option<ResMut<Messages<nvf_play::ui_sounds::UiSound>>>,
) {
    let events: Vec<KeyboardInput> = typed.read().cloned().collect();
    if !d.open {
        return;
    }
    if std::mem::take(&mut d.just_opened) {
        return;
    }
    let page = VIEW_LINES as isize - 1;
    let all = d.rendered_lines.len() as isize;
    for nav in nav_presses(&events, &held) {
        match nav {
            Nav::Dismiss => {
                if let Some(s) = sounds.as_mut() {
                    s.write(nvf_play::ui_sounds::UiSound {
                        menu: nvf_play::ui_sounds::UiMenu::Pause,
                        event: nvf_play::ui_sounds::UiEvent::Back,
                    });
                }
                d.dismiss();
                return;
            }
            Nav::PageDown => d.scroll_by(page),
            Nav::PageUp => d.scroll_by(-page),
            Nav::Down => d.scroll_by(1),
            Nav::Up => d.scroll_by(-1),
            Nav::Home => d.scroll_by(-all),
            Nav::End => d.scroll_by(all),
        }
    }
}

fn wheel(mut wheel: MessageReader<MouseWheel>, mut d: ResMut<JoinErrorDialog>) {
    let lines: f32 = wheel
        .read()
        .map(|w| match w.unit {
            MouseScrollUnit::Line => w.y * 3.0,
            MouseScrollUnit::Pixel => w.y / 20.0,
        })
        .sum();
    if d.open && lines.abs() >= 0.5 {
        d.scroll_by(-(lines.round() as isize));
    }
}

fn clicks(
    pressed: Query<(&PointerState, &Act), Changed<PointerState>>,
    mut d: ResMut<JoinErrorDialog>,
    mut sounds: Option<ResMut<Messages<nvf_play::ui_sounds::UiSound>>>,
) {
    if !d.open {
        return;
    }
    if pressed.iter().any(|(s, a)| *s == PointerState::Pressed && *a == Act::Ok) {
        if let Some(s) = sounds.as_mut() {
            s.write(nvf_play::ui_sounds::UiSound {
                menu: nvf_play::ui_sounds::UiMenu::Pause,
                event: nvf_play::ui_sounds::UiEvent::Back,
            });
        }
        d.dismiss();
    }
}

fn draw(mut commands: Commands, mut d: ResMut<JoinErrorDialog>, roots: Query<Entity, With<DialogRoot>>) {
    if !std::mem::take(&mut d.dirty) {
        return;
    }
    for e in &roots {
        commands.entity(e).despawn();
    }
    if !d.open {
        return;
    }
    let Some(faces) = &d.faces else {
        return;
    };
    let (bright, dim, faint) = (amber(255.0), amber(170.0), amber(90.0));
    let full = Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };
    commands
        .spawn((DialogRoot, full, nvf_play::pause::form_shade(), GlobalZIndex(nvf_play::pause::FORM_Z)))
        .with_children(|root| {
            let panel = Node {
                width: u(PANEL_WIDTH),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(u(24.0)),
                row_gap: u(12.0),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            };
            root.spawn((panel, nvf_play::pause::form_panel(), BorderColor::all(dim))).with_children(|p| {
                let (title, small) = (&faces.entry, &faces.small);
                block(p, title, &d.title, TEXT_WIDTH, bright);

                let total = d.rendered_lines.len();
                let visible_rows = total.clamp(3, VIEW_LINES);
                let step = small.font.size;
                let shown = &d.rendered_lines[d.scroll.min(total)..(d.scroll + VIEW_LINES).min(total)];
                p.spawn((
                    Node {
                        width: u(TEXT_WIDTH),
                        height: u(step * visible_rows as f32 + 12.0),
                        border: UiRect::all(Val::Px(1.0)),
                        overflow: Overflow::clip(),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    BorderColor::all(faint),
                ))
                .with_children(|b| {
                    for (i, entry) in shown.iter().enumerate() {
                        if entry.line.glyphs.is_empty() {
                            continue;
                        }
                        let color = match entry.tone {
                            Tone::Bright => bright,
                            Tone::Dim => dim,
                        };
                        set_line(b, small, &entry.line, 10.0, 6.0 + step * (i as f32 + 0.8), color);
                    }
                });

                if total > VIEW_LINES {
                    let first = (d.scroll + 1).min(total);
                    let last = (d.scroll + VIEW_LINES).min(total);
                    block(
                        p,
                        small,
                        &trf(
                            "Lines {first} to {last} of {total}. PgUp, PgDn, the arrow keys or the mouse wheel scroll.",
                            &[("first", &first), ("last", &last), ("total", &total)],
                        ),
                        TEXT_WIDTH,
                        dim,
                    );
                }

                let ok_label = format!("{}  Enter", tr("OK"));
                p.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    column_gap: u(16.0),
                    justify_content: JustifyContent::FlexEnd,
                    margin: UiRect::top(u(6.0)),
                    ..default()
                })
                .with_children(|r| {
                    ok_button(r, small, &ok_label);
                });
            });
        });
}

fn block(p: &mut ChildSpawnerCommands, face: &Face, text: &str, width: f32, color: Color) {
    let lines = face.font.lines(text, Some(width));
    let step = face.font.size;
    p.spawn(Node {
        width: u(width),
        height: u(step * lines.len().max(1) as f32),
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|b| {
        for (i, line) in lines.iter().enumerate() {
            set_line(b, face, line, 0.0, step * (i as f32 + 0.8), color);
        }
    });
}

fn ok_button(p: &mut ChildSpawnerCommands, face: &Face, label: &str) {
    let bright = amber(255.0);
    let line = face.font.lines(label, None).into_iter().next().unwrap_or_default();
    let h = face.font.size;
    p.spawn((
        Node {
            padding: UiRect::axes(u(14.0), u(4.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BorderColor::all(bright),
        BackgroundColor(amber(40.0)),
        UiButton,
        Act::Ok,
    ))
    .with_children(|b| {
        b.spawn(Node { width: u(line.width), height: u(h), ..default() })
            .with_children(|t| set_line(t, face, &line, 0.0, h * 0.8, bright));
    });
}

fn push_bright(out: &mut Vec<SectionLine>, text: impl Into<String>) {
    out.push(SectionLine { text: text.into(), tone: Tone::Bright });
}

fn push_dim(out: &mut Vec<SectionLine>, text: impl Into<String>) {
    out.push(SectionLine { text: text.into(), tone: Tone::Dim });
}

fn push_blank(out: &mut Vec<SectionLine>) {
    if !out.is_empty() && !out.last().is_some_and(|l| l.text.is_empty()) {
        out.push(SectionLine { text: String::new(), tone: Tone::Dim });
    }
}

fn push_plugin_cap_list(out: &mut Vec<SectionLine>, header: String, items: &[String], prefix: &str) {
    if items.is_empty() {
        return;
    }
    push_blank(out);
    push_bright(out, header);
    for name in items.iter().take(DIFF_CAP) {
        push_dim(out, format!("  {prefix} {name}"));
    }
    if items.len() > DIFF_CAP {
        push_dim(out, trf("  ... and {count} more.", &[("count", &(items.len() - DIFF_CAP))]).to_string());
    }
}

fn format_error(err: &JoinError) -> (String, Vec<SectionLine>) {
    let mut out = Vec::new();
    let title = match &err.detail {
        JoinErrorDetail::LoadOrderMismatch { diff, host_count, guest_count } => {
            push_bright(&mut out, tr("Your mod load order does not match the host's. Both games must load the same plugins in the exact same order."));
            if let (Some(h), Some(g)) = (host_count, guest_count) {
                push_dim(&mut out, trf("Host plugins: {host}   |   Your plugins: {guest}", &[("host", h), ("guest", g)]).to_string());
            }
            if let Some(diff) = diff {
                push_plugin_cap_list(
                    &mut out,
                    trf("Missing plugins ({count}):", &[("count", &diff.missing.len())]).to_string(),
                    &diff.missing,
                    "-",
                );
                push_plugin_cap_list(
                    &mut out,
                    trf("Extra plugins you have loaded ({count}):", &[("count", &diff.extra.len())]).to_string(),
                    &diff.extra,
                    "+",
                );
                if !diff.wrong_order.is_empty() {
                    push_blank(&mut out);
                    push_bright(&mut out, trf("Plugins in the wrong order ({count}):", &[("count", &diff.wrong_order.len())]).to_string());
                    for m in diff.wrong_order.iter().take(DIFF_CAP) {
                        push_dim(
                            &mut out,
                            trf("  #{guest} -> host #{host}  {plugin}", &[("guest", &m.guest_slot), ("host", &m.host_slot), ("plugin", &m.plugin)]).to_string(),
                        );
                    }
                    if diff.wrong_order.len() > DIFF_CAP {
                        push_dim(
                            &mut out,
                            trf("  ... and {count} more.", &[("count", &(diff.wrong_order.len() - DIFF_CAP))]).to_string(),
                        );
                    }
                }
            } else {
                push_blank(&mut out);
                push_dim(&mut out, tr("Compare your active load order with the host (check plugins.txt or your mod manager)."));
            }
            tr("Cannot Join Co-op Lobby").to_string()
        }
        JoinErrorDetail::BuildMismatch { host_build, guest_build } => {
            push_bright(&mut out, tr("Host and guest are running different NVForever builds."));
            push_blank(&mut out);
            push_dim(&mut out, trf("Host version: {version}", &[("version", &Build::parse(host_build).display())]).to_string());
            push_dim(&mut out, trf("Your version: {version}", &[("version", &Build::parse(guest_build).display())]).to_string());
            push_blank(&mut out);
            push_bright(&mut out, tr("Update both games to the same NVForever build."));
            tr("NVForever Version Mismatch").to_string()
        }
        JoinErrorDetail::ProtocolMismatch { host_build, guest_build, host_protocol, guest_protocol } => {
            push_bright(&mut out, tr("These builds use incompatible co-op network protocols."));
            push_blank(&mut out);
            match host_build {
                Some(hb) => push_dim(&mut out, trf("Host version: {version}", &[("version", &Build::parse(hb).display())]).to_string()),
                None => push_dim(&mut out, tr("Host version: unknown (older build)")),
            }
            push_dim(&mut out, trf("Your version: {version}", &[("version", &Build::parse(guest_build).display())]).to_string());
            if let Some(hp) = host_protocol {
                push_dim(&mut out, trf("Protocol: host #{host} vs yours #{guest}", &[("host", hp), ("guest", guest_protocol)]).to_string());
            }
            push_blank(&mut out);
            push_bright(&mut out, tr("Update both games to the same NVForever build."));
            tr("Co-op Protocol Mismatch").to_string()
        }
        JoinErrorDetail::RequiredFeatureMismatch { feature_id, feature_name, host_build, guest_build } => {
            match feature_name {
                Some(name) => push_bright(&mut out, trf("Host and guest disagree on required co-op feature {name} (#{id}).", &[("name", name), ("id", feature_id)]).to_string()),
                None => push_bright(&mut out, trf("Host and guest disagree on required co-op feature #{id}.", &[("id", feature_id)]).to_string()),
            }
            push_blank(&mut out);
            match host_build {
                Some(hb) => push_dim(&mut out, trf("Host version: {version}", &[("version", &Build::parse(hb).display())]).to_string()),
                None => push_dim(&mut out, tr("Host version: unknown (older build)")),
            }
            push_dim(&mut out, trf("Your version: {version}", &[("version", &Build::parse(guest_build).display())]).to_string());
            push_blank(&mut out);
            push_bright(&mut out, tr("Update both games to the same NVForever build."));
            tr("Co-op Feature Mismatch").to_string()
        }
        JoinErrorDetail::LobbyFull => {
            push_bright(&mut out, tr("The host's lobby has reached its maximum player limit."));
            push_blank(&mut out);
            push_dim(&mut out, tr("Wait for a slot to open or ask the host to start another lobby."));
            tr("Lobby Is Full").to_string()
        }
        JoinErrorDetail::AuthOrCode { kind } => {
            push_bright(&mut out, tr_str(&err.summary).to_string());
            push_blank(&mut out);
            let hint = match kind {
                AuthOrCodeKind::MissingPassword | AuthOrCodeKind::WrongPassword => {
                    tr("Check the lobby password with the host and enter it on the Join screen.")
                }
                AuthOrCodeKind::PasswordRateLimited => tr("Wait a minute before trying the password again."),
                AuthOrCodeKind::InvalidCode | AuthOrCodeKind::CodeNotFound => {
                    tr("Ask the host for their current lobby code and check for typos.")
                }
                AuthOrCodeKind::LanOnlyOnlineCode => {
                    tr("Change Co-op connection from LAN only in Settings to join online lobby codes.")
                }
            };
            push_dim(&mut out, hint);
            tr("Cannot Join Co-op Lobby").to_string()
        }
        JoinErrorDetail::Unreachable { reason, lan_port } => {
            push_bright(&mut out, tr_str(reason).to_string());
            if let Some(port) = lan_port {
                push_blank(&mut out);
                push_dim(
                    &mut out,
                    trf("Make sure the host's lobby is open, UDP port {port} is allowed through both firewalls, and both PCs can reach each other.", &[("port", port)]).to_string(),
                );
            }
            tr("Could Not Reach Host").to_string()
        }
        JoinErrorDetail::Rejected { kind } => {
            push_bright(&mut out, tr_str(&err.summary).to_string());
            if matches!(kind, RejectKind::NoAnswer) {
                push_blank(&mut out);
                push_dim(&mut out, tr("Ask the host to accept your request on their Co-op Lobby screen."));
            }
            tr("Join Request Declined").to_string()
        }
        JoinErrorDetail::ServiceRefusal { reason } | JoinErrorDetail::Other(reason) => {
            push_bright(&mut out, tr_str(reason).to_string());
            tr("Co-op Connection Failed").to_string()
        }
    };
    (title, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coop::{Config, CoopPlugin, Joining};
    use bevy::ecs::system::RunSystemOnce;
    use bevy::input::ButtonState;
    use nvf_coop::join_error::diff_load_order;

    #[test]
    fn dialog_opens_and_dismisses_cleanly_across_escape_enter_and_click() {
        let mut coop = Coop::new("Courier".into());
        coop.start_joining("not-a-code");

        let mut app = App::new();
        app.insert_resource(coop);
        app.insert_resource(FormOver(false));
        app.init_resource::<Messages<KeyboardInput>>();
        app.init_resource::<Messages<MouseWheel>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        add(&mut app);

        app.update();
        assert!(app.world().resource::<JoinErrorDialog>().open);
        assert!(app.world().resource::<FormOver>().0, "modal should claim FormOver");

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();
        assert!(!app.world().resource::<JoinErrorDialog>().open);
        assert!(app.world().resource::<JoinErrorDialog>().closing);
        assert!(app.world().resource::<FormOver>().0, "FormOver stays true through dismiss frame");

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::Escape);
        app.update();
        assert!(!app.world().resource::<FormOver>().0, "PreUpdate clears FormOver on the next frame");

        // Re-open and dismiss with Enter typed event on a subsequent frame.
        app.world_mut()
            .resource_mut::<JoinErrorDialog>()
            .show(&JoinError::lobby_full());
        app.world_mut().resource_mut::<FormOver>().0 = true;
        app.update();
        assert!(app.world().resource::<JoinErrorDialog>().open);
        app.world_mut()
            .resource_mut::<Messages<KeyboardInput>>()
            .write(KeyboardInput {
                key_code: KeyCode::Enter,
                logical_key: Key::Enter,
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        app.update();
        assert!(!app.world().resource::<JoinErrorDialog>().open);

        // Re-open and dismiss via OK button click (PointerState::Pressed + Act::Ok).
        app.world_mut()
            .resource_mut::<JoinErrorDialog>()
            .show(&JoinError::lobby_full());
        app.world_mut().spawn((PointerState::Pressed, Act::Ok));
        app.update();
        assert!(!app.world().resource::<JoinErrorDialog>().open);
    }

    #[test]
    fn same_frame_enter_does_not_dismiss_on_opening_frame() {
        let mut coop = Coop::new("Courier".into());
        coop.start_joining("not-a-code");

        let mut app = App::new();
        app.insert_resource(coop);
        app.insert_resource(FormOver(false));
        app.init_resource::<Messages<KeyboardInput>>();
        app.init_resource::<Messages<MouseWheel>>();
        app.init_resource::<ButtonInput<KeyCode>>();
        add(&mut app);

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Enter);
        app.update();
        assert!(
            app.world().resource::<JoinErrorDialog>().open,
            "Enter pressed on the opening frame must not dismiss before draw"
        );
        assert!(app.world().resource::<FormOver>().0);
        assert!(!app.world().resource::<JoinErrorDialog>().just_opened);

        {
            let mut held = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            held.release(KeyCode::Enter);
            held.clear_just_pressed(KeyCode::Enter);
            held.press(KeyCode::Enter);
        }
        app.update();
        assert!(
            !app.world().resource::<JoinErrorDialog>().open,
            "Enter on the next frame should dismiss cleanly"
        );
    }

    #[test]
    fn long_load_order_diff_caps_at_diff_cap_and_scrolls_within_bounds() {
        let host: Vec<String> = (0..30).map(|i| format!("HostMod_{i:02}.esp")).collect();
        let guest: Vec<String> = (0..30).map(|i| format!("GuestMod_{i:02}.esp")).collect();
        let diff = diff_load_order(&host, &guest);
        let err = JoinError::load_order_mismatch(Some(diff), Some(host.len()), Some(guest.len()));

        let mut d = JoinErrorDialog::default();
        d.show(&err);
        let texts: Vec<&str> = d.logical_lines.iter().map(|l| l.text.as_str()).collect();
        assert!(texts.iter().any(|t| t.contains("Host plugins: 30")));
        assert!(texts.iter().any(|t| t.contains(&format!("and {} more", 30 - DIFF_CAP))));
        assert_eq!(
            texts.iter().filter(|t| t.starts_with("  - ")).count(),
            DIFF_CAP,
            "missing section should cap at DIFF_CAP"
        );
        assert_eq!(
            texts.iter().filter(|t| t.starts_with("  + ")).count(),
            DIFF_CAP,
            "extra section should cap at DIFF_CAP"
        );

        // Populate synthetic wrapped lines to exercise scroll clamping cleanly.
        d.rendered_lines = (0..30)
            .map(|_| RenderedLine { line: fnv_font::Line::default(), tone: Tone::Dim })
            .collect();
        d.scroll_by(-5);
        assert_eq!(d.scroll, 0);
        d.scroll_by(5);
        assert_eq!(d.scroll, 5);
        d.scroll_by(500);
        assert_eq!(d.scroll, 30 - VIEW_LINES);
    }

    #[test]
    fn unreachable_hint_uses_the_join_port() {
        let (_, lines) = format_error(&JoinError::unreachable("Timeout", Some(27973)));
        assert!(lines.iter().any(|line| line.text.contains("27973")));
    }

    #[test]
    fn all_join_error_variants_format_cleanly_without_raw_placeholders() {
        let samples = [
            JoinError::load_order_mismatch(None, None, None),
            JoinError::build_mismatch("0.9.2", "0.9.2+nightly.20261210.1"),
            JoinError::protocol_mismatch(Some("0.9.1"), "0.9.2", Some(255), 256),
            JoinError::required_feature_mismatch(32, None, "0.9.2"),
            JoinError::required_feature_mismatch(99999, Some("0.9.3"), "0.9.2"),
            JoinError::lobby_full(),
            JoinError::auth_or_code(AuthOrCodeKind::WrongPassword, "Wrong password for this lobby."),
            JoinError::unreachable("No answer from the host.", Some(27973)),
            JoinError::rejected(RejectKind::NoAnswer, "Host did not answer."),
            JoinError::service_refusal("Maintenance window."),
        ];
        for err in &samples {
            let (title, lines) = format_error(err);
            assert!(!title.is_empty() && !title.contains('{'), "{title}");
            assert!(!lines.is_empty());
            for line in &lines {
                assert!(!line.text.contains('{'), "unsubstituted placeholder in {:?}", line.text);
            }
        }
    }

    #[test]
    fn coop_join_failure_preserves_joining_failed_and_populates_dialog() {
        let mut app = App::new();
        app.add_plugins(CoopPlugin(Config {
            host: None,
            join: Some("not-a-code".into()),
            name: "Courier".into(),
        }));
        {
            let coop = app.world().resource::<Coop>();
            assert_eq!(
                coop.joining,
                Joining::Failed("That is not a lobby code: check it with the host.".into())
            );
        }
        app.world_mut().run_system_once(open).unwrap();
        let d = app.world().resource::<JoinErrorDialog>();
        assert!(d.open);
        assert!(!d.logical_lines.is_empty());
    }
}
