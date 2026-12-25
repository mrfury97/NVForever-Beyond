//! Script messages on screen. The subtitles are drawn in the interface's colour and the
//! HUD's font (docs/spec-notes/corner-messages.md §8); the message box is
//! drawn as the original's (`crate::message_menu`), and so are the short lines at the
//! top left (`crate::corner_messages`: messages without the message-box flag, objectives
//! shown or completed, quests completed, items a script gave or took).
//!
//! - **Message boxes**: the runtime's queue (`fnv_game::Game::boxes`, scripts.md §7.7),
//!   the first one in the middle of the view while the open menu is 1001, with the
//!   message's title and its buttons one under the other, the chosen one framed. A click
//!   picks a button; Up and Down (or the pointer) move the frame and Enter picks the
//!   framed one; number keys 1–9 pick a button by its place [design: the keys]. All end
//!   in `ScriptState` → `Runtime::answer`, which ends in `Game::close_menu` after the
//!   frame's MenuMode 1001 ran, so a `MenuMode 1001` block still reads
//!   `GetButtonPressed`. A box without buttons has an OK button, which Space also
//!   presses. The buttons are clickable as the original's are [observed by the
//!   coordinator playing the original, 2026-10-09]; the cursor is free while a box is
//!   open (`PlayState::Menu`). The next queued box then opens (the runtime's rule).
//! - **Menus scripts open** for character creation: the name, S.P.E.C.I.A.L., tag-skill
//!   and trait menus are drawn by `crate::chargen`, the race menu (1036) by
//!   `crate::creator` when the engine gave it its data; otherwise the race menu is a
//!   placeholder in the same box that names the menu, and Enter or a click on Done
//!   closes it as the player's Done would (`Game::close_menu`); nothing is chosen there.
//! - While a script's menu or box is open the player cannot move or look
//!   (`PlayState::Menu`, `script::hold_player`), and script time stops (the runtime's
//!   `Game::menu`).
//! - **Subtitles**: the dialogue lines being said (`Game::speech`), bottom centre, the
//!   text alone on screen and "Speaker: text" in the log, one response of the INFO at a time in stored order (#6461), each
//!   for as long as it lasts (`crate::voice::speech_response`: its voice file's length,
//!   or the length fitted to its text without one). The response being said in the
//!   conversation with the player (`Game::dialogue`, `crate::dialogue::subtitle`) is in
//!   the log's `subtitle:` lines too, but drawn by the dialogue menu
//!   (`crate::dialogue_menu`). A radio's talk lines have none (`crate::radio`). Every
//!   text is shown without its acting notes in
//!   braces (`crate::dialogue::shown_text`). A line said where the player does not hear
//!   it (another cell, or too faint to be heard: `crate::voice::SUBTITLE_MIN_GAIN`) has no
//!   subtitle.
//!   With Overheard subtitles off (on by default, #7527) a line outside the conversation is
//!   logged, not drawn, unless a script forces it; with Talk subtitles off the dialogue
//!   menu leaves its response out (`crate::voice`, the two switches, #7519).
//!   While the player is in a conversation no other line is drawn: the actors' lines to
//!   each other stay in the log only [owner's playtest list 5, item 74:
//!   Joe Cobb's line to Trudy over the player's conversation with her].

use crate::interface::{amber, bc_supported, plain_font, u, Face};
use crate::message_menu::{MessagePanel, PanelView};
use crate::script::{ScriptState, MENU_MESSAGE};
use crate::script_events::BoxMessage;
use crate::sim::SimState;
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use crate::ui_pointer::PointerState;
use fnv_font::{Font, Line};
use fnv_game::game::menus;
use fnv_game::trace::EventKind;
use fnv_sim::FormId;
use nvf_assets::GameData;
use std::collections::HashMap;

#[derive(Resource, Default)]
pub struct ScriptHud {
    /// The text and buttons each message was last shown with (the trace's
    /// `message_shown`), for the box queue, which holds only FormIDs.
    shown: HashMap<u32, BoxMessage>,
    /// The form-less boxes (MessageBox, MessageBoxEx: FormId 0) relayed, oldest first, the
    /// last [`FORMLESS_KEPT`]: the queue holds no text for them and they share one FormId,
    /// so each queued one is told by its place ([`formless_front`]).
    formless: Vec<BoxMessage>,
    /// The response texts (NAM1) of the dialogue lines said, by INFO.
    lines: HashMap<u32, Vec<String>>,
    /// The message box on screen (as last drawn).
    on_screen: Option<BoxMessage>,
    /// The response the companion wheel's companion says now, drawn by the wheel
    /// (`crate::companion_wheel`) instead of here.
    pub wheel_line: Option<String>,
}

impl ScriptHud {
    /// A message box was shown: remember its text for when it reaches the front.
    pub fn message_box(&mut self, b: BoxMessage) {
        // One log line: the text's CR LF line ends (MESG DESC) would split it. The record and
        // the buttons drawn (their indices in the record) close it, so that smoke matches
        // on those rather than on the game's words (#6546).
        let shown = b.shown();
        info!(
            "message box shown: {} {:?} [message {:08X}, buttons {:?}]",
            b.text.replace("\r\n", "\n").replace(['\r', '\n'], " / "),
            shown.iter().map(|(_, t)| *t).collect::<Vec<_>>(),
            b.message,
            shown.iter().map(|(i, _)| *i).collect::<Vec<_>>()
        );
        if b.message == 0 {
            self.formless.push(b);
            let extra = self.formless.len().saturating_sub(FORMLESS_KEPT);
            self.formless.drain(..extra);
        } else {
            self.shown.insert(b.message, b);
        }
    }

    /// The text of the front message box (`message` is `Game::boxes[0]`) as shown, else as
    /// the message record has it.
    pub fn box_view(&self, message: FormId, script: &ScriptState) -> BoxMessage {
        if let Some(b) = self.shown.get(&message.0) {
            return b.clone();
        }
        let rt = script.rt.as_ref();
        // A form-less box: its words from the relayed ones, or from the runtime's events
        // not relayed yet. Those reach this HUD in a script frame, and a box can open
        // before one: a Script Runner file's box under the main menu, where scripts run
        // no frame (#1548).
        if let (0, Some(rt)) = (message.0, rt) {
            let in_queue = rt.game.boxes.iter().filter(|m| m.0 == 0).count();
            let pending = rt.game.events.iter().filter_map(|e| match &e.kind {
                EventKind::MessageShown { message: FormId(0), text, buttons, hidden } if !buttons.is_empty() => {
                    Some(BoxMessage { message: 0, text: text.clone().unwrap_or_default(), buttons: buttons.clone(), hidden: hidden.clone() })
                }
                _ => None,
            });
            if let Some(b) = formless_front(&self.formless, pending, in_queue) {
                return b;
            }
        }
        let def = rt.and_then(|rt| rt.game.data.messages.get(&message));
        BoxMessage {
            message: message.0,
            text: def.and_then(|d| d.text.clone()).unwrap_or_else(|| format!("(message {message})")),
            buttons: def.map(|d| d.buttons.clone()).unwrap_or_default(),
            hidden: Vec::new(),
        }
    }

    /// The message box on screen, if any.
    pub fn front(&self) -> Option<&BoxMessage> {
        self.on_screen.as_ref()
    }

    pub fn knows_line(&self, info: FormId) -> bool {
        self.lines.contains_key(&info.0)
    }

    pub fn remember_line(&mut self, info: FormId, responses: Vec<String>) {
        self.lines.insert(info.0, responses);
    }
}

/// How many relayed form-less boxes [`ScriptHud`] keeps: more than ever wait at once.
const FORMLESS_KEPT: usize = 32;

/// The front one of the `in_queue` form-less boxes waiting in `Game::boxes`, from every
/// form-less box shown, oldest first (the relayed ones, then the events not relayed yet).
/// The queue is first in, first out, so the boxes waiting are the last `in_queue` shown and
/// the front one is the first of those [design]. `None` when fewer were seen than wait (a
/// save's boxes: their words are not saved).
fn formless_front(relayed: &[BoxMessage], pending: impl Iterator<Item = BoxMessage>, in_queue: usize) -> Option<BoxMessage> {
    let all: Vec<BoxMessage> = relayed.iter().cloned().chain(pending).collect();
    let i = all.len().checked_sub(in_queue.max(1))?;
    all.into_iter().nth(i)
}

/// A character-creation menu's name for the placeholder panel.
pub fn menu_name(code: u16) -> String {
    match code {
        menus::NAME => "Name".into(),
        menus::RACE => "Race and appearance".into(),
        menus::LOVE_TESTER => "S.P.E.C.I.A.L. (Vit-o-matic Vigor Tester)".into(),
        menus::TAG_SKILLS => "Tag skills".into(),
        menus::TRAITS => "Traits".into(),
        menus::BOOK => "BookMenu".into(),
        c => format!("Menu {c}"),
    }
}

/// The placeholder panel of a menu a script opened: its name, a text and its one button.
pub fn menu_panel(code: u16) -> PanelView {
    PanelView {
        title: Some(menu_name(code)),
        text: format!("Menu {code}.\n\nCharacter creation is not built yet (Layer 7); nothing is chosen here."),
        buttons: vec!["Done".into()],
        icon: None,
    }
}

pub struct ScriptHudPlugin;

impl Plugin for ScriptHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ScriptHud>()
            .add_plugins((crate::message_menu::MessageMenuPlugin, crate::corner_messages::CornerMessagesPlugin, crate::quest_messages::QuestMessagesPlugin))
            .add_systems(PostStartup, spawn.after(crate::settings::fix_ui_scale))
            .add_systems(Update, draw.in_set(crate::PlaySet::Ui).before(crate::message_menu::DrawBox));
    }
}

/// The subtitles' area, a column as wide as the text may be, centred in the view.
// The marker lives with the tile HUD's, which hides it while the HUD is drawn from tiles
// and the tile renderer draws something (not in a menu; `crate::tiles::vanilla::hide`).
use crate::tiles::vanilla::SubtitlesArea as SubtitleArea;

// ---- the subtitles (corner-messages.md §8) -----------------------------------------------

/// The text may be as wide as the HUD's Subtitles rect [documented:
/// menus\main\hud_main_menu.xml, `Subtitles` width 800].
pub(crate) const SUBTITLE_WIDTH: f32 = 800.0;
/// The first line's base under the view's top [observed: a playtest screenshot]. While the
/// Menu Font row says Sharp the Subtitle Position row places them instead
/// (`crate::interface::subtitle_top`); the game's font keeps this place.
const SUBTITLE_BASE: f32 = 633.0;
/// Lines are the font's size and this much apart [observed: 38 units on the screenshot].
const SUBTITLE_LEADING: f32 = 2.0;
/// Font 7, the HUD's text templates' [documented: menus\prefabs\hudtemplates.xml].
const SUBTITLE_FONT: &str = "textures\\fonts\\baked-in_monofonto_large.fnt";

/// The subtitles' lines, each centred in the area: the line, its start and its base, from
/// the area's top left. Every text starts a line of its own.
pub fn subtitle_layout(texts: &[String], font: &Font) -> Vec<(Line, f32, f32)> {
    let pitch = font.size + SUBTITLE_LEADING;
    let lines = texts.iter().flat_map(|t| font.lines(t.trim(), Some(SUBTITLE_WIDTH)));
    lines
        .enumerate()
        .map(|(i, l)| {
            let x = ((SUBTITLE_WIDTH - l.width) / 2.0).max(0.0);
            (l, x, pitch * i as f32)
        })
        .collect()
}

/// The first line's base in the area, for `lines` lines in `face`: upstream's
/// [`SUBTITLE_BASE`] for the game's font; while `sharp` (the Menu Font row says Sharp) the
/// lines' middle (the first line's capitals to the last line's foot) where the Subtitle
/// Position row says, in the area's frame kept at the view's middle (`spawn`).
fn subtitle_first_base(face: &Face, lines: usize, sharp: bool) -> f32 {
    if !sharp {
        return SUBTITLE_BASE;
    }
    let cap = crate::quick_loot::cap(face);
    let block = cap + (face.font.size + SUBTITLE_LEADING) * lines.saturating_sub(1) as f32;
    crate::interface::subtitle_top(block, 0.5, crate::interface::ui_scale()) + cap
}

/// A clickable button of the message box (0-based).
#[derive(Component, Clone, Copy, Debug)]
pub struct BoxButton(pub usize);

/// The area's frame keeps the subtitles' distance from the view's middle at any UI scale,
/// as the activation prompt's (`crate::reticle`) and the tile HUD's (`fnv_game::ui_hud`)
/// (`crate::interface::frame_top`; at 100% its top is the view's, as before) [design: #1631].
fn spawn(mut commands: Commands) {
    spawn_frame(&mut commands);
}

/// The subtitles' frame and area, at the HUD's scale ([`spawn`]; made again by [`draw`]
/// when the HUD's scale changes).
fn spawn_frame(commands: &mut Commands) {
    let _hud = crate::interface::hud_units();
    commands.spawn((
        SubtitleFrame,
        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), top: crate::interface::frame_top(0.5), justify_content: JustifyContent::Center, ..default() },
        children![(Node { width: u(SUBTITLE_WIDTH), ..default() }, SubtitleArea)],
    ));
}

/// The subtitles' frame ([`spawn_frame`]).
#[derive(Component)]
struct SubtitleFrame;

/// The box's buttons as drawn: its own whose conditions held, or OK for a box without
/// any.
pub fn box_buttons(b: &BoxMessage) -> Vec<String> {
    if b.buttons.is_empty() {
        vec!["OK".into()]
    } else {
        b.shown().into_iter().map(|(_, t)| t.to_string()).collect()
    }
}

/// The perks' choice list as a box: the target's name, the choices' labels, then the
/// default action (Search on a corpse, else Talk) or, on a target without one, Cancel (our
/// own word) [design: fnv_game::activate_choices].
pub fn activate_panel(g: &fnv_game::Game, sim: &SimState, m: &fnv_game::activate_choices::ActivateMenu) -> PanelView {
    let name = sim.ref_name(Some(g), m.target.0).map(std::borrow::Cow::into_owned).unwrap_or_else(|| g.data.name(m.target));
    let last = if m.no_default {
        "Cancel"
    } else if g.is_dead(m.target) {
        "Search"
    } else {
        "Talk"
    };
    let mut buttons: Vec<String> = m.choices.iter().map(|c| c.label.clone()).collect();
    buttons.push(last.into());
    PanelView { title: None, text: name, buttons, icon: None }
}

/// What the overlay shows this frame: the panel (a message box or a menu placeholder),
/// the box on screen, and the subtitles.
fn view(hud: &ScriptHud, script: &ScriptState, sim: &SimState, player: Option<&crate::player::Player>, creator: bool) -> (Option<PanelView>, Option<BoxMessage>, Subtitles) {
    let Some(rt) = script.rt.as_ref() else { return (None, None, Subtitles::default()) };
    let g = &rt.game;
    let front = match g.menu {
        Some(MENU_MESSAGE) => g.boxes.first().map(|&m| hud.box_view(m, script)),
        _ => None,
    };
    let panel = match g.menu {
        // The perks' choice list (`fnv_game::activate_choices`).
        Some(MENU_MESSAGE) if g.activate_menu.is_some() => g.activate_menu.as_ref().map(|m| activate_panel(g, sim, m)),
        // A reputation's box (`crate::reputation`).
        Some(MENU_MESSAGE) if g.boxes.first().is_some_and(|&m| crate::reputation::is_reputation(g, m)) => g.boxes.first().map(|&m| crate::reputation::panel(g, sim, m)),
        // The title is the message's own (MESG FULL).
        Some(MENU_MESSAGE) => front.as_ref().map(|b| PanelView {
            title: g.data.messages.get(&FormId(b.message)).and_then(|d| d.title.clone()),
            text: b.text.trim_end().to_string(),
            buttons: box_buttons(b),
            icon: None,
        }),
        // The name, S.P.E.C.I.A.L., tag-skill, trait and level-up menus draw themselves,
        // and the race menu with the creator's data (`crate::creator`).
        // The tutorial and book menus draw themselves (`crate::tutorial_menu`, `crate::book_menu`).
        Some(code) if crate::script::is_script_menu(code) && code != menus::TUTORIAL && code != menus::BOOK && !crate::chargen::has_own_menu(code) && !crate::levelup::draws(code) && !crate::script_quantity::draws(code) && !crate::creator::draws(code, creator) => {
            Some(menu_panel(code))
        }
        _ => None,
    };
    (panel, front, subtitles(hud, g, sim, player))
}

/// The adapter reads the drawing's subtitle selection before scripts [design].
pub(crate) fn hud_subtitles_shown(hud: &ScriptHud, game: &fnv_game::Game<'_>, sim: &SimState, player: Option<&crate::player::Player>) -> bool {
    crate::hud_probe::add(crate::hud_probe::K::SubFromTiles, 1);
    !hud_subtitle_texts(hud, game, sim, player).is_empty()
}

/// The subtitles drawn, one text each, for the tile-drawn HUD (`crate::tiles::notices`)
/// [design: the drawing's own selection].
pub(crate) fn hud_subtitle_texts(hud: &ScriptHud, game: &fnv_game::Game<'_>, sim: &SimState, player: Option<&crate::player::Player>) -> Vec<String> {
    crate::hud_probe::add(crate::hud_probe::K::SubFromTiles, 1);
    subtitles(hud, game, sim, player).on_screen
}

fn subtitles(hud: &ScriptHud, g: &fnv_game::Game<'_>, sim: &SimState, player: Option<&crate::player::Player>) -> Subtitles {
    let t0 = crate::hud_probe::start();
    crate::hud_probe::add(crate::hud_probe::K::SubCalls, 1);
    if g.speech.is_empty() && g.dialogue.is_none() {
        crate::hud_probe::time(crate::hud_probe::K::SubNs, t0);
        return Subtitles::default();
    }
    let mut subs = Vec::new();
    let mut on_screen = Vec::new();
    // In a conversation with the player only the dialogue menu's own line is on screen.
    let talking = g.dialogue.is_some();
    let mut wheel = None;
    let general = crate::voice::general_subtitles();
    for s in &g.speech {
        crate::hud_probe::add(crate::hud_probe::K::SubSpeech, 1);
        // A line the player does not hear has no subtitle (`crate::voice::audible`),
        // unless a script asked for the speaker's subtitles always
        // (AlwaysShowActorSubtitles), or for this line's (Say's ForceSubtitles), or said
        // it as a 2D sound heard anywhere (Say's is2D).
        // The player's tweak sets its own distance [design: docs/design/tweaks.md].
        let reach = g.tweaks.subtitle_distance;
        // Heard where it is said: through a talking activator, at the activator, with no
        // distance attenuation (`crate::voice::subtitle_in_reach`).
        let heard = crate::voice::audible_line(sim, player, s.place(), crate::voice::said_through_activator(g, s), (reach > 0.0).then_some(reach));
        let forced = g.always_subtitles(s.speaker) || s.force_subtitles;
        if !heard && !forced && !s.two_d {
            continue;
        }
        crate::hud_probe::add(crate::hud_probe::K::SubHeard, 1);
        let Some(texts) = hud.lines.get(&s.info.0) else { continue };
        let i = crate::voice::speech_response(g, sim, s);
        let Some(text) = texts.get(i).or_else(|| texts.last()) else { continue };
        let who = sim.ref_name(Some(g), s.speaker.0).map(std::borrow::Cow::into_owned).unwrap_or_else(|| g.data.name(s.speaker));
        let expanded = g.expand_codes(text);
        let text = crate::dialogue::shown_text(&expanded);
        // The speaker's name, the codes expanded and the text shown: three strings.
        crate::hud_probe::add(crate::hud_probe::K::SubStrings, 3);
        crate::hud_probe::add(crate::hud_probe::K::SubBytes, (who.len() + expanded.len() + text.len()) as u64);
        if text.is_empty() {
            continue;
        }
        // The companion wheel's companion: drawn in the wheel (`crate::companion_wheel`).
        if g.wheel_companion() == Some(s.speaker) {
            subs.push(format!("{who}: {text} (in the companion wheel)"));
            crate::hud_probe::add(crate::hud_probe::K::SubStrings, 1);
            crate::hud_probe::add(crate::hud_probe::K::SubBytes, subs.last().map_or(0, String::len) as u64);
            wheel = Some(text);
            continue;
        }
        // Overheard subtitles off: heard, logged, not drawn (#7519, `crate::voice::overheard_drawn`).
        let drawn = crate::voice::overheard_drawn(general, forced);
        let held = if talking {
            " (not drawn: in dialogue)"
        } else if !drawn {
            " (not drawn: overheard subtitles off)"
        } else {
            ""
        };
        subs.push(format!("{who}: {text}{held}"));
        crate::hud_probe::add(crate::hud_probe::K::SubStrings, 1);
        crate::hud_probe::add(crate::hud_probe::K::SubBytes, subs.last().map_or(0, String::len) as u64);
        if !talking && drawn {
            // The player's tweak names the speaker [design: docs/design/tweaks.md], by the
            // name the data or a script gives it, never its Editor ID: a nameless speaker
            // (TTW's `MQ05PipeSpeakerActivator`, a talking activator with no FULL, #9497)
            // is drawn without a name.
            let named = if g.tweaks.subtitle_names { sim.ref_shown_name(Some(g), s.speaker.0) } else { None };
            on_screen.push(match named {
                Some(name) => {
                    crate::hud_probe::add(crate::hud_probe::K::SubStrings, 1);
                    crate::hud_probe::add(crate::hud_probe::K::SubBytes, (name.len() + 2 + text.len()) as u64);
                    format!("{name}: {text}")
                }
                None => text,
            });
        }
    }
    // The response being said in the conversation with the player: drawn by the dialogue
    // menu (`crate::dialogue_menu`), logged with the others; with Talk subtitles off the
    // menu leaves it out (`crate::dialogue::view_named`, #7519).
    let talk = crate::voice::dialogue_subtitles();
    let before = subs.len();
    subs.extend(crate::dialogue::subtitle(g, sim).map(|line| if talk { line } else { format!("{line} (not drawn: talk subtitles off)") }));
    let logged = subs.join("\n");
    if crate::hud_probe::on() {
        // The dialogue menu's line and the joined log text.
        crate::hud_probe::add(crate::hud_probe::K::SubStrings, (subs.len() - before) as u64 + 1);
        crate::hud_probe::add(crate::hud_probe::K::SubBytes, (subs[before..].iter().map(String::len).sum::<usize>() + logged.len()) as u64);
    }
    crate::hud_probe::time(crate::hud_probe::K::SubNs, t0);
    Subtitles { logged, on_screen, wheel }
}

/// The subtitles: all of them for the log ("Speaker: text"), those drawn here for the
/// screen (the text alone).
#[derive(Default, PartialEq)]
struct Subtitles {
    logged: String,
    on_screen: Vec<String>,
    wheel: Option<String>,
}

impl Subtitles {
    // [design, #2714] Log clearing once as well as newly selected text, so smoke can
    // distinguish a finished subtitle from one left on screen.
    fn log_change(&self, shown: &Self) -> Option<String> {
        if self.logged == shown.logged {
            return None;
        }
        Some(if self.logged.is_empty() { "subtitle: cleared".into() } else { format!("subtitle: {}", self.logged.replace('\n', " / ")) })
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn draw(
    mut hud: ResMut<ScriptHud>,
    script: Res<ScriptState>,
    sim: Res<SimState>,
    mut panel: ResMut<MessagePanel>,
    (mut shown, mut font_revision): (Local<Subtitles>, Local<u32>),
    mut commands: Commands,
    areas: Query<Entity, With<SubtitleArea>>,
    player: Option<Res<crate::player::Player>>,
    (data, mut images, formats, mut font): (Option<Res<GameData>>, ResMut<Assets<Image>>, Option<Res<CompressedImageFormatSupport>>, Local<crate::interface::Kept<Face>>),
    (creator, creator_menu): (Option<Res<crate::creator::CreatorData>>, Option<Res<crate::creator::CreatorMenu>>),
    (frames, mut rebuild): (Query<Entity, With<SubtitleFrame>>, crate::interface::HudRebuild),
) {
    // The HUD's scale changed (split screen): the frame made again at it, the lines on
    // screen drawn into it from the next frame.
    let rebuilt = rebuild.stale();
    if rebuilt {
        for e in &frames {
            commands.entity(e).try_despawn();
        }
        spawn_frame(&mut commands);
    }
    crate::hud_probe::add(crate::hud_probe::K::SubFromView, 1);
    let (p, front, mut subs) = view(&hud, &script, &sim, player.as_deref(), creator.is_some());
    // No subtitles over the character creator; they are still logged [owner 2026-10-17].
    if creator_menu.is_some_and(|c| c.is_open()) {
        subs.on_screen.clear();
    }
    hud.on_screen = front;
    if hud.wheel_line != subs.wheel {
        hud.wheel_line = subs.wheel.clone();
    }
    // Which showing of a message box this is: a box replaced by one alike starts afresh.
    let showing = script.rt.as_ref().filter(|rt| rt.game.menu == Some(MENU_MESSAGE)).and_then(|rt| rt.game.front_box()).map(|b| b.serial);
    if panel.view != p || panel.showing != showing {
        panel.show(p, showing);
    }
    // A CJK letter's picture made, the Subtitle Position row moved (its value in the high
    // bits; it places them only while Sharp), or new letters
    // (`crate::vector_font::screen_face`).
    let revision = crate::cjk_font::revision().wrapping_add(((crate::interface::subtitle_place() * 1000.0).round() as u32) << 20);
    let font_changed = (std::mem::replace(&mut *font_revision, revision) != revision) | font.stale();
    if subs != *shown || font_changed {
        if subs != *shown {
            crate::hud_probe::add(crate::hud_probe::K::SubChanged, 1);
        }
        if let Some(line) = subs.log_change(&shown) {
            info!("{line}");
        }
        if (subs.on_screen != shown.on_screen || font_changed) && !rebuilt {
            let _hud = crate::interface::hud_units();
            let face = font.get_or_make(|| crate::interface::screen_face(SUBTITLE_FONT, plain_font(36.0, 17.0), data.as_deref(), &mut images, bc_supported(formats.as_deref())));
            let lines = subtitle_layout(&subs.on_screen, &face.font);
            // Centred by their ink (the sharp lines' start shift is for words set from their
            // start; 0 for the game's font). While Sharp, their middle (the first line's
            // capitals to the last line's foot) where the Subtitle Position row says, in the
            // area's frame kept at the view's middle (`spawn`); the game's font keeps
            // upstream's place, [`SUBTITLE_BASE`].
            let shift = face.vector.as_ref().map_or(0.0, |v| v.shift);
            let top = subtitle_first_base(face, lines.len(), crate::vector_font::sharp());
            for area in &areas {
                commands.entity(area).despawn_related::<Children>().with_children(|a| {
                    for (line, x, base) in &lines {
                        crate::interface::set_marked_with_fallback_halo(a, face, line, *x - shift, top + *base, amber(255.0), ());
                    }
                });
            }
        }
        *shown = subs;
    }
    if rebuilt {
        // Drawn into the new area next frame.
        shown.on_screen.clear();
    }
}

/// Keys and clicks for a script's open menu (before the frame's scripts run): a click
/// or a number key picks a button of the front message box, Up and Down move the frame
/// and Enter picks the framed button; Space also presses the OK of a box without
/// buttons; Enter or a click on Done closes a character-creation menu. All go through
/// `ScriptState::answer`.
#[allow(clippy::too_many_arguments)]
pub fn menu_keys(
    keys: crate::pad::ActionButtons<KeyCode>,
    clicks: Query<(&PointerState, &BoxButton), Changed<PointerState>>,
    hud: Res<ScriptHud>,
    mut panel: ResMut<MessagePanel>,
    mut script: ResMut<ScriptState>,
    (creator, form): (Option<Res<crate::creator::CreatorData>>, Option<Res<crate::pause::FormOver>>),
    taken: Option<ResMut<crate::pipboy::KeysTaken>>,
    (tile_click, tiles): (Option<ResMut<crate::tiles::input::MessageClick>>, Option<Res<crate::tiles::vanilla::TileMenus>>),
) {
    let keys = keys.snapshot();
    use KeyCode::*;
    // A click on the box drawn from its tiles (T15a, `crate::tiles::input`), taken.
    let tile_click = tile_click.and_then(|mut c| c.0.take());
    // A form over the menus has the keys: a box a script opens under it waits (#9500).
    if form.is_some_and(|f| f.0) {
        return;
    }
    let Some(game) = script.rt.as_ref().map(|rt| &rt.game) else { return };
    let Some(code) = game.menu else { return };
    if let Some(mut taken) = taken.filter(|_| game.pipboy_under_message().is_some()) {
        taken.hold_for_message();
    }
    if !crate::script::is_script_menu(code) {
        return;
    }
    let clicked = clicks.iter().find(|(i, _)| **i == PointerState::Pressed).map(|(_, b)| b.0).or(tile_click);
    let enter = keys.any_just_pressed([Enter, NumpadEnter]);
    if code == menus::TUTORIAL || code == menus::BOOK || crate::chargen::has_own_menu(code) || crate::levelup::draws(code) || crate::script_quantity::draws(code) || crate::creator::draws(code, creator.is_some()) {
        return;
    }
    if code != MENU_MESSAGE {
        if enter || clicked.is_some() {
            script.answer(None, if enter { "Enter" } else { "click" });
        }
        return;
    }
    // The box drawn from its tiles opens with no row chosen: the first Up or Down chooses
    // the first row (`MessagePanel::key`). Enter with none chosen answers the first button,
    // as the hand-built box, whose first row is chosen at open [design: what the original's
    // Enter does with no row chosen was not captured].
    let first_picks = tiles.as_ref().is_some_and(|m| m.message) && script.rt.as_ref().is_some_and(|rt| crate::tiles::menus::message_tiled(true, &rt.game));
    if keys.just_pressed(ArrowUp) {
        panel.key(-1, first_picks);
    }
    if keys.just_pressed(ArrowDown) {
        panel.key(1, first_picks);
    }
    let digits = [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    let pads = [Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9];
    let picked = (0..9).find(|&i| keys.just_pressed(digits[i]) || keys.just_pressed(pads[i])).or(clicked).or(enter.then_some(panel.selected));
    // The perks' choice list: the n-th button (`Runtime::pick_activate_choice`).
    if script.rt.as_ref().is_some_and(|rt| rt.game.activate_menu.is_some()) {
        if let Some(p) = picked {
            script.answer(Some(p as i32), "key");
        }
        return;
    }
    let Some(front) = script.rt.as_ref().and_then(|rt| rt.game.boxes.first().copied()) else { return };
    // The drawn buttons are those whose conditions held: the n-th drawn one answers with
    // its index in the record (GetButtonPressed).
    let view = hud.box_view(front, &script);
    if view.buttons.is_empty() {
        if picked == Some(0) || keys.just_pressed(Space) {
            script.answer(None, "OK");
        }
    } else if let Some((i, _)) = picked.and_then(|p| view.shown().get(p).copied()) {
        script.answer(Some(i as i32), "key");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitle_log_reports_clearing_once_after_the_line() {
        let empty = Subtitles::default();
        let speaking = Subtitles { logged: "Speaker: synthetic line".into(), on_screen: vec!["synthetic line".into()], wheel: None };
        assert_eq!(empty.log_change(&empty), None);
        assert_eq!(speaking.log_change(&empty).as_deref(), Some("subtitle: Speaker: synthetic line"));
        assert_eq!(speaking.log_change(&speaking), None);
        assert_eq!(empty.log_change(&speaking).as_deref(), Some("subtitle: cleared"));
        assert_eq!(empty.log_change(&empty), None);
        let multiple = Subtitles { logged: "A: first\nB: second".into(), ..Default::default() };
        assert_eq!(multiple.log_change(&speaking).as_deref(), Some("subtitle: A: first / B: second"));
    }

    #[test]
    fn subtitles_are_centred_lines_of_the_hud_rect() {
        // Every character 17 wide: 47 fit the rect's 800.
        let font = plain_font(36.0, 17.0);
        let long = "a".repeat(30) + " " + &"b".repeat(30);
        let l = subtitle_layout(&[long, "Hi.".into()], &font);
        assert_eq!(l.len(), 3);
        assert_eq!((l[0].0.width, l[0].1, l[0].2), (510.0, 145.0, 0.0));
        assert_eq!((l[1].1, l[1].2), (145.0, 38.0));
        // A second speaker's text starts a line of its own.
        assert_eq!((l[2].0.width, l[2].1, l[2].2), (51.0, 374.5, 76.0));
    }

    #[test]
    fn the_game_font_keeps_upstreams_subtitle_place() {
        // Menu Font Original: the first line's base 633 under the area's top for any number
        // of lines (the Subtitle Position row is not read); only Sharp moves them.
        let face = Face { font: plain_font(36.0, 17.0), image: None, vector: None };
        for lines in [1, 3] {
            assert_eq!(subtitle_first_base(&face, lines, false), SUBTITLE_BASE);
        }
        assert_eq!(SUBTITLE_BASE, 633.0);
        // While Sharp the block's middle is where the row says (`subtitle_top`).
        let cap = crate::quick_loot::cap(&face);
        let sharp = subtitle_first_base(&face, 1, true);
        let top = crate::interface::subtitle_top(cap, 0.5, crate::interface::ui_scale());
        assert!((sharp - (top + cap)).abs() < 1e-3, "{sharp}");
    }

    fn text_box(text: &str) -> BoxMessage {
        BoxMessage { message: 0, text: text.into(), buttons: vec!["OK".into()], hidden: Vec::new() }
    }

    #[test]
    fn a_formless_box_not_relayed_yet_shows_its_own_words() {
        // Two boxes of Script Runner files under the main menu: no script frame has
        // relayed either (#1548). The front is the first; once it is answered, the second.
        let pending = || [text_box("first"), text_box("second")].into_iter();
        assert_eq!(formless_front(&[], pending(), 2).unwrap().text, "first");
        assert_eq!(formless_front(&[], pending(), 1).unwrap().text, "second");
    }

    #[test]
    fn formless_boxes_relayed_in_one_frame_keep_their_order() {
        // Relayed boxes, an answered one first, then one still in the events.
        let relayed = [text_box("answered"), text_box("a"), text_box("b")];
        let pending = || std::iter::once(text_box("c"));
        assert_eq!(formless_front(&relayed, pending(), 3).unwrap().text, "a");
        assert_eq!(formless_front(&relayed, std::iter::empty(), 2).unwrap().text, "a");
        // More waiting than were seen (a save's boxes): not known.
        assert!(formless_front(&relayed, pending(), 5).is_none());
    }
}
