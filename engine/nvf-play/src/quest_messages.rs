//! The quest lines at the left of the view, drawn as the original draws them
//! (docs/spec-notes/quest-messages.md): "Quest added", "Quest completed" or "Quest failed"
//! over the quest's name in large capitals, and the objectives a script shows or
//! completes, each behind a box (filled when completed).
//!
//! - What comes here: [`QuestNotice`]s of `script_events::effects` (`ScriptEffect::Quest`).
//!   They no longer go to the corner messages at the top left (§1).
//! - One at a time, in the order they came; objectives that come before their list is
//!   on screen join that list [design, §5]. [`QuestMessages`] is the queue (pure, tested).
//! - [`layout`] places the text and the boxes (pure, tested); the numbers are measured on
//!   the owner's screenshots (§4) and the HUD menu file's (§2).
//! - While a message box, a script's menu or any other menu is open (`PlayState::Menu`,
//!   `PlayState::Loading`, unless `over_menus` applies) the area is hidden and its clock
//!   stands still, like the corner messages' (`crate::corner_messages::held`); during plain
//!   `PlayState::Dialogue`, quest lines stay visible
//!   [observed: docs/spec-notes/quest-messages.md §4] and advance on `Time<Real>`
//!   [design: docs/spec-notes/hud.md §10].

use fnv_extender::traits::*;
use crate::interface::{amber, at, bc_supported, plain_font, set_text, Face, Pictures, Set};
use crate::message_menu::MessagePanel;
use crate::script_events::{Objective, QuestNotice};
use crate::sfx::{PlaySound, Sfx};
use bevy::image::CompressedImageFormatSupport;
use bevy::prelude::*;
use fnv_font::{Font, Line, Placed};
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use nvf_assets::GameData;
use std::collections::{HashMap, VecDeque};

// ---- measured on the owner's screenshots [observed, §4] --------------------------------

/// Where the text starts in the original, from the view's left edge, in the interface's
/// units: `QuestReminder`'s x (hud.md §14), where the tile-drawn copies stand
/// (`crate::tiles::notices`).
pub(crate) const TEXT_X: f32 = 45.0;
/// Where the hand-built lines start in the sharp font ([`sharp_layout`]; the game's font keeps
/// [`TEXT_X`]): where the health piece's "HP" starts, so they start where it does and the
/// objectives' boxes stand where its bracket's upright does [design:
/// the quest lines stood nearer the view's edge than
/// the health piece; observed: at [`TEXT_X`] the boxes' squares stood 18 units left of the
/// upright and the letters level with it, on the playtest's screenshot].
pub(crate) const LINE_X: f32 = crate::hud::MARGIN_X + crate::hud::HP_LABEL_X;
/// The name's letters carry more glow before them: it starts this much further left.
pub(crate) const TITLE_X: f32 = -1.5;
/// The line "Quest added" stands on, and the quest's name.
pub(crate) const LABEL_BASE: f32 = 247.0;
pub(crate) const TITLE_BASE: f32 = 311.0;
/// The line the first objective stands on; the next lines are the font's size and
/// [`LEADING`] lower.
pub(crate) const LIST_BASE: f32 = 263.0;
pub(crate) const LEADING: f32 = 2.0;
/// An objective's text is broken at this width [hypothesis: the screenshots' lines break
/// between 556 and 590 units, §4].
pub(crate) const WRAP: f32 = 570.0;
/// The box before an objective, from where its first line starts and the line it stands
/// on: left, top, width, height. Both boxes are drawn 26 wide, the filled one's size in
/// the HUD file; the open one's 16 there would draw its square half as large as the
/// screenshots show it (§4).
pub(crate) const BOX: [f32; 4] = [-16.0, -21.0, 26.0, 26.0];

// ---- the HUD menu file's [documented: menus\main\hud_main_menu.xml, §2] -----------------

const OPEN_BOX_FILE: &str = "interface\\shared\\marker\\glow_square_small.dds";
const DONE_BOX_FILE: &str = "interface\\shared\\marker\\glow_square_filled_small.dds";

/// Font 7, as the HUD's text templates [documented: hudtemplates.xml; Fallout_default.ini
/// `sFontFile_7`], and font 8 for the quest's name [observed: only its capitals fit the
/// screenshots' name].
const LABEL_FONT: &str = "textures\\fonts\\baked-in_monofonto_large.fnt";
const TITLE_FONT: &str = "textures\\fonts\\glow_futura_caps_large.fnt";

// ---- NVForever's own [design, §5] -------------------------------------------------------

/// The seconds "Quest added" and the name stay.
const BANNER_SECONDS: f32 = 4.0;
/// The seconds a list of objectives stays: this for the first, and more for each other.
const LIST_SECONDS: f32 = 4.0;
const LIST_SECONDS_MORE: f32 = 1.5;
/// The seconds a line takes to come and, after its time, to go.
const FADE: f32 = 0.25;
/// The name comes in from left to right over this many seconds [hypothesis: the
/// screenshot of "Quest added" shows the name's right end fainter, §4].
const SWEEP: f32 = 0.6;
const MAX_WAITING: usize = 32;

/// The words over the name: "Quest added", "Quest completed" and "You have discovered" as
/// the original shows them [observed: docs/spec-notes/screen-strings-observed.md, #5566,
/// #7613]; "Quest failed" NVForever's own until the original's is seen on its screen
/// [design, #2984].
pub(crate) fn label(n: &QuestNotice) -> Option<&'static str> {
    match n {
        QuestNotice::Added(_) => Some(tr("Quest added")),
        QuestNotice::Completed(_) => Some(tr("Quest completed")),
        QuestNotice::Failed(_) => Some(tr("Quest failed")),
        // The same place and fonts as "Quest added".
        QuestNotice::Discovered(_) => Some(tr("You have discovered")),
        QuestNotice::Objectives(_) => None,
    }
}

/// The sound a line comes with [hypothesis: by the SOUN records' names, §3].
/// `SetUIUpdateSound` notification type code [documented: GECK wiki SetUIUpdateSound]:
/// 1 quest failed, 2 quest added, 3 quest completed, 4 location discovered.
fn update_sound_kind(n: &QuestNotice) -> Option<i64> {
    match n {
        QuestNotice::Failed(_) => Some(1),
        QuestNotice::Added(_) => Some(2),
        QuestNotice::Completed(_) => Some(3),
        QuestNotice::Discovered(_) => Some(4),
        QuestNotice::Objectives(_) => None,
    }
}

/// Resolve the `SOUN` FormID for notice `n`: `SetUIUpdateSound` override first, then
/// the player's `discovered_sound` tweak on location discovery, else the default EDID.
fn notice_sound(
    n: &QuestNotice,
    script_sound: Option<FormId>,
    discovered_tweak: Option<&str>,
    sfx: Option<&Sfx>,
    sound_forms: &mut HashMap<&'static str, Option<FormId>>,
) -> Option<FormId> {
    if let Some(sound) = script_sound {
        return Some(sound);
    }
    let own = discovered_tweak.filter(|s| !s.is_empty() && matches!(n, QuestNotice::Discovered(_)));
    match (own, sfx) {
        (Some(name), Some(sfx)) => sfx.forms.sounds.iter().find(|(_, s)| s.edid.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(name))).map(|(f, _)| *f),
        _ => sound(n).and_then(|name| {
            let sfx = sfx?;
            *sound_forms.entry(name).or_insert_with(|| sfx.forms.sounds.iter().find(|(_, s)| s.edid.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(name))).map(|(f, _)| *f))
        }),
    }
}

fn sound(n: &QuestNotice) -> Option<&'static str> {
    match n {
        QuestNotice::Added(_) => Some("UIPopUpQuestNew"),
        QuestNotice::Completed(_) => Some("UIPopUpQuestComplete"),
        QuestNotice::Failed(_) => None,
        QuestNotice::Discovered(_) => Some("UIPopUpMapMarkerAdded"),
        QuestNotice::Objectives(_) => Some("UIQuestUpdate"),
    }
}

pub(crate) fn objective_text(o: &Objective) -> String {
    if o.completed {
        trf("COMPLETED: {text}", &[("text", &o.text.trim())])
    } else {
        o.text.trim().to_string()
    }
}

/// A line for the log. Each objective is followed by its quest's FormID and its index
/// ("[quest 0010A214, objective 3]"), so a check can name the objective without its text.
pub fn describe(n: &QuestNotice) -> String {
    match n {
        QuestNotice::Added(name) | QuestNotice::Completed(name) | QuestNotice::Failed(name) | QuestNotice::Discovered(name) => format!("{}: {}", label(n).unwrap_or_default(), name.to_uppercase()),
        QuestNotice::Objectives(list) => list.iter().map(|o| format!("{} [quest {:08X}, objective {}]", objective_text(o), o.quest, o.index)).collect::<Vec<_>>().join(" | "),
    }
}

/// How long a line stays at full strength.
fn seconds(n: &QuestNotice) -> f32 {
    match n {
        QuestNotice::Objectives(list) => LIST_SECONDS + LIST_SECONDS_MORE * list.len().saturating_sub(1) as f32,
        _ => BANNER_SECONDS,
    }
}

/// The lines waiting and the one on screen.
#[derive(Resource, Default)]
pub struct QuestMessages {
    waiting: VecDeque<QuestNotice>,
    /// The line on screen and the seconds it has been there.
    showing: Option<(QuestNotice, f32)>,
    /// AutoDisplayObjectives is on (`fnv_game::game::PlayerState::auto_objectives`): a
    /// list of objectives on screen stays at full strength until another line waits
    /// [hypothesis: the switch keeps the objectives in view while the Pip-Boy cannot be
    /// used, the GECK wiki's reason for it].
    pub hold_objectives: bool,
    /// The game's KillQuestUpdates count last acted on (`fnv_game::functions::fo3`).
    updates_killed: u64,
    /// The kinds of line the player's tweaks leave out (`crate::tweaks`).
    pub hidden: Hidden,
}

/// The kinds of line the player's tweaks leave out [design: docs/design/tweaks.md].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Hidden {
    pub failed: bool,
    pub discovered: bool,
    pub objectives: bool,
}

impl Hidden {
    /// Whether `n` is left out.
    pub fn hides(&self, n: &QuestNotice) -> bool {
        match n {
            QuestNotice::Failed(_) => self.failed,
            QuestNotice::Discovered(_) => self.discovered,
            QuestNotice::Objectives(_) => self.objectives,
            QuestNotice::Added(_) | QuestNotice::Completed(_) => false,
        }
    }
}

impl QuestMessages {
    /// Whether this line waits or is on screen now.
    pub fn holds(&self, n: &QuestNotice) -> bool {
        self.showing.as_ref().is_some_and(|(s, _)| s == n) || self.waiting.contains(n)
    }

    /// Add a line behind those waiting. Objectives join a list of their own quest's that
    /// waits last; a line
    /// that says what the last one says is left out, and so is any when too many wait.
    pub fn push(&mut self, n: QuestNotice) {
        if self.hidden.hides(&n) {
            return;
        }
        let quest = |l: &[Objective]| l.first().map(|o| o.quest);
        if let (QuestNotice::Objectives(more), Some(QuestNotice::Objectives(list))) = (&n, self.waiting.back_mut()) {
            if quest(more) != quest(list) {
                return self.queue(n);
            }
            // One completed before its list was on screen is shown completed, once.
            for o in more {
                match list.iter_mut().find(|e| e.text == o.text) {
                    Some(e) => e.completed = o.completed,
                    None => list.push(o.clone()),
                }
            }
            return;
        }
        self.queue(n);
    }

    fn queue(&mut self, n: QuestNotice) {
        let last = self.waiting.back().or(self.showing.as_ref().map(|s| &s.0));
        if last != Some(&n) && self.waiting.len() < MAX_WAITING {
            self.waiting.push_back(n);
        }
    }

    /// Let `dt` seconds pass; `true` when another line (or none) is now on screen.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut changed = false;
        let hold = self.hold_objectives && self.waiting.is_empty();
        if let Some((n, age)) = &mut self.showing {
            *age += dt;
            if hold && matches!(n, QuestNotice::Objectives(_)) {
                *age = age.min(seconds(n));
            }
            if *age >= seconds(n) + FADE {
                self.showing = None;
                changed = true;
            }
        }
        if self.showing.is_none() {
            if let Some(next) = self.waiting.pop_front() {
                self.showing = Some((next, 0.0));
                changed = true;
            }
        }
        changed
    }

    pub fn showing(&self) -> Option<&QuestNotice> {
        self.showing.as_ref().map(|s| &s.0)
    }

    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Drop the lines waiting (KillQuestUpdates); the one on screen goes after its time.
    /// Returns how many were dropped.
    pub fn kill_waiting(&mut self) -> usize {
        let n = self.waiting.len();
        self.waiting.clear();
        n
    }

    /// How strongly a piece that starts to come `from` seconds after the line is drawn:
    /// it comes over [`FADE`] and goes, with the rest, after the line's time.
    pub fn strength(&self, from: f32) -> f32 {
        let Some((n, age)) = &self.showing else { return 0.0 };
        let left = seconds(n) + FADE - age;
        ((age - from) / FADE).min(left / FADE).clamp(0.0, 1.0)
    }
}

/// A piece of the area: a run of text, or the box before an objective. `from` is when it
/// starts to come (the name's letters, one after another).
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Text { set: Set, title: bool, from: f32 },
    /// The box's picture and where it lies: left, top, width, height.
    Box { completed: bool, rect: [f32; 4] },
}

/// The pieces of a line, from the view's top left corner: the game's font's places, from
/// [`TEXT_X`].
pub fn layout(n: &QuestNotice, label_font: &Font, title_font: &Font) -> Vec<Piece> {
    layout_from(n, label_font, title_font, TEXT_X)
}

/// The sharp font's places: from [`LINE_X`], where the health piece's "HP" starts (the game's
/// font keeps [`layout`]'s).
pub fn sharp_layout(n: &QuestNotice, label_font: &Font, title_font: &Font) -> Vec<Piece> {
    layout_from(n, label_font, title_font, LINE_X)
}

/// [`layout`] with the lines starting at `x0`.
fn layout_from(n: &QuestNotice, label_font: &Font, title_font: &Font, x0: f32) -> Vec<Piece> {
    let mut out = Vec::new();
    match n {
        QuestNotice::Added(name) | QuestNotice::Completed(name) | QuestNotice::Failed(name) | QuestNotice::Discovered(name) => {
            if let Some(line) = label_font.lines(label(n).unwrap_or_default(), None).into_iter().next() {
                out.push(Piece::Text { set: Set { line, x: x0, base: LABEL_BASE }, title: false, from: 0.0 });
            }
            // The name in capitals (the font has no small letters), set letter by letter
            // so that each can come at its own time.
            let line = title_font.lines(&name.trim().to_uppercase(), None).into_iter().next().unwrap_or_default();
            let width = line.width.max(1.0);
            for p in &line.glyphs {
                let one = Line { glyphs: vec![Placed { x: 0.0, ..*p }], width: title_font.bitmap_glyph(p).advance() };
                out.push(Piece::Text { set: Set { line: one, x: x0 + TITLE_X + p.x, base: TITLE_BASE }, title: true, from: SWEEP * p.x / width });
            }
        }
        QuestNotice::Objectives(list) => {
            let pitch = label_font.size + LEADING;
            let mut base = LIST_BASE;
            for o in list {
                let [x, y, w, h] = BOX;
                out.push(Piece::Box { completed: o.completed, rect: [x0 + x, base + y, w, h] });
                for line in label_font.lines(&objective_text(o), Some(WRAP)) {
                    out.push(Piece::Text { set: Set { line, x: x0, base }, title: false, from: 0.0 });
                    base += pitch;
                }
            }
        }
    }
    out
}

// ---- the game's files -------------------------------------------------------------------

/// What the area is drawn with, read when the first line comes.
struct Kit {
    label: Face,
    title: Face,
    pictures: Pictures,
}

impl Kit {
    fn load(data: Option<&GameData>, images: &mut Assets<Image>, bc: bool) -> Kit {
        Kit {
            label: crate::interface::screen_face(LABEL_FONT, plain_font(36.0, 14.0), data, images, bc),
            title: crate::interface::screen_face(TITLE_FONT, plain_font(52.0, 22.0), data, images, bc),
            pictures: Pictures::load(data),
        }
    }
}

// ---- drawing ----------------------------------------------------------------------------

pub struct QuestMessagesPlugin;

impl Plugin for QuestMessagesPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<QuestMessages>().add_systems(Update, draw.in_set(crate::PlaySet::Ui));
    }
}

// The area's root; the marker lives with the tile HUD's, which hides it while the HUD is
// drawn from tiles (`crate::tiles::vanilla::hide_hand_built`).
pub(crate) use crate::tiles::vanilla::QuestArea as AreaRoot;

/// A piece that comes and goes with the line, from `0` seconds after it appears.
#[derive(Component, Clone)]
struct Part(f32);

/// A plain box drawn when the game's picture cannot be read, and how strong it is.
#[derive(Component)]
struct Fill(f32);

/// The area's place among the drawn layers, and over the Pip-Boy's screen and the
/// terminal's (106) under the Quest Text in Menus tweak [design].
const AREA_Z: i32 = 50;
const OVER_MENUS_Z: i32 = 120;

/// Whether the quest lines are hidden with their clock stopped: during plain
/// `PlayState::Dialogue` they remain visible
/// [observed: docs/spec-notes/quest-messages.md §4], while a message box / script menu
/// (`panel_open`), other non-`Playing` states (`Menu`, `Loading`), an idle camera lock
/// (`driven`), or a kill cam / VATS playback still hold them unless `over` (`over_menus`)
/// keeps them over the Pip-Boy or a terminal.
pub(crate) fn held(
    panel_open: bool,
    state: Option<crate::PlayState>,
    driven: bool,
    kill_cam: bool,
    over: bool,
) -> bool {
    !over
        && (panel_open
            || state.is_some_and(|s| !matches!(s, crate::PlayState::Playing | crate::PlayState::Dialogue))
            || driven
            || kill_cam)
}

/// The Quest Text in Menus tweak: the area stays up over the Pip-Boy and a terminal (a menu
/// state that would hide it otherwise) [design: docs/design/tweaks.md].
pub fn over_menus(on: bool, state: Option<crate::PlayState>, pipboy_up: bool, terminal_open: bool) -> bool {
    on && state == Some(crate::PlayState::Menu) && (pipboy_up || terminal_open)
}

fn spawn_area(commands: &mut Commands, n: &QuestNotice, kit: &mut Kit, data: Option<&GameData>, images: &mut Assets<Image>, bc: bool, overlay: bool) {
    let fallback_halo = !overlay && !matches!(n, QuestNotice::Discovered(_));
    let clear = amber(255.0).with_alpha(0.0);
    // The game's font: upstream's places; the sharp letters start where "HP" does.
    let pieces = if kit.label.vector.is_some() { sharp_layout(n, &kit.label.font, &kit.title.font) } else { layout(n, &kit.label.font, &kit.title.font) };
    let root = Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: Val::Px(0.0), ..default() };
    commands.spawn((AreaRoot, root, GlobalZIndex(if overlay { OVER_MENUS_Z } else { AREA_Z }))).with_children(|a| {
        for piece in &pieces {
            match piece {
                Piece::Text { set, title, from } => {
                    let face = if *title { &kit.title } else { &kit.label };
                    if fallback_halo {
                        crate::interface::set_marked_with_fallback_halo(a, face, &set.line, set.x, set.base, clear, Part(*from));
                    } else {
                        set_text(a, face, set, Vec2::ZERO, clear, Part(*from));
                    }
                }
                Piece::Box { completed, rect: [x, y, w, h] } => {
                    let file = if *completed { DONE_BOX_FILE } else { OPEN_BOX_FILE };
                    match kit.pictures.picture(file, data, images, bc) {
                        Some((image, rect)) => {
                            // In vector while Sharp (`crate::vector_hud`).
                            let shape = if *completed { crate::vector_hud::Decoration::QuestBoxDone } else { crate::vector_hud::Decoration::QuestBoxOpen };
                            a.spawn((at(*x, *y, *w, *h), ImageNode { rect, color: clear, image_mode: NodeImageMode::Stretch, ..ImageNode::new(image) }, Part(0.0), crate::vector_hud::Decor::new(shape)));
                        }
                        // Without the game's picture: a small square where its square is,
                        // faint when open.
                        None => {
                            let strength = if *completed { 1.0 } else { 0.4 };
                            a.spawn((at(x + w * 0.125, y + h * 0.125, w * 0.47, h * 0.47), BackgroundColor(clear), Fill(strength)));
                        }
                    }
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    time: Res<Time>,
    mut quests: ResMut<QuestMessages>,
    panel: Res<MessagePanel>,
    data: Option<Res<GameData>>,
    sfx: Option<Res<Sfx>>,
    mut sounds: MessageWriter<PlaySound>,
    mut images: ResMut<Assets<Image>>,
    formats: Option<Res<CompressedImageFormatSupport>>,
    mut roots: Query<(Entity, &mut Visibility, &mut GlobalZIndex), With<AreaRoot>>,
    mut pictures: Query<(&mut ImageNode, &Part)>,
    mut texts: Query<(&mut TextColor, &Part)>,
    mut fills: Query<(&mut BackgroundColor, &Fill)>,
    mut kit: Local<crate::interface::Kept<Kit>>,
    (state, script, driven, kill_cam, vats, real, tweaks, pipboy, terminal, mut rebuild): (
        Option<Res<State<crate::PlayState>>>,
        Option<Res<crate::script::ScriptState>>,
        Option<Res<crate::player::ViewDriven>>,
        Option<Res<crate::kill_cam::KillCam>>,
        Option<Res<crate::vats_mode::VatsMode>>,
        Res<Time<Real>>,
        Option<Res<crate::tweaks::TweakSettings>>,
        Option<Res<crate::pipboy::PipBoy>>,
        Option<Res<crate::terminal::TerminalScreen>>,
        crate::interface::HudRebuild,
    ),
    (mut sound_forms, mut was_over): (Local<HashMap<&'static str, Option<FormId>>>, Local<bool>),
) {
    // The HUD's lengths at the UI scale (`crate::interface::hud_units`, #1631).
    let _hud = crate::interface::hud_units();
    let hold = script.as_ref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.player.auto_objectives);
    if quests.hold_objectives != hold {
        info!("quest messages: objectives {} (AutoDisplayObjectives)", if hold { "held on screen" } else { "go after their time" });
        quests.hold_objectives = hold;
    }
    // Fallout 3's KillQuestUpdates: the lines waiting are dropped.
    let killed = script.as_ref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.ui.quest_updates_killed);
    if let Some(k) = killed.filter(|&k| k != quests.updates_killed) {
        quests.updates_killed = k;
        let n = quests.kill_waiting();
        info!("quest messages: {n} waiting line(s) dropped (KillQuestUpdates)");
    }
    // Hidden with the clock stopped behind message boxes and menus, while remaining visible
    // during plain `PlayState::Dialogue` [observed: docs/spec-notes/quest-messages.md §4].
    // Under the Quest Text in Menus tweak it also stays over the Pip-Boy and a terminal,
    // above them, its clock on real time there (the game's stands still).
    let over = over_menus(
        tweaks.as_ref().is_some_and(|t| t.quest_text_in_menus),
        state.as_ref().map(|s| *s.get()),
        pipboy.as_ref().is_some_and(|p| p.phase != crate::pipboy::Phase::Down),
        terminal.as_ref().is_some_and(|t| t.0.is_some()),
    );
    let current_state = state.map(|s| *s.get());
    let held = held(
        panel.view.is_some(),
        current_state,
        driven.is_some_and(|d| d.0),
        kill_cam.is_some_and(|k| k.active()) || vats.is_some_and(|v| v.playing_back()),
        over,
    );
    for (_, mut v, mut z) in &mut roots {
        v.set_if_neq(if held { Visibility::Hidden } else { Visibility::Inherited });
        z.set_if_neq(GlobalZIndex(if over { OVER_MENUS_Z } else { AREA_Z }));
    }
    if held {
        return;
    }
    // [design] Advance on `Time<Real>` during plain `PlayState::Dialogue` (and under
    // `over_menus`; docs/spec-notes/hud.md §10): nothing observed yet establishes whether
    // the original's banner clock runs during dialogue.
    let dt = if over || current_state == Some(crate::PlayState::Dialogue) {
        real.delta_secs()
    } else {
        time.delta_secs()
    };
    // The HUD's scale changed (split screen): the line on screen is drawn again at it,
    // without its sound again.
    let rebuilt = rebuild.stale();
    // The Menu Font row changed the letters (`crate::interface::Kept`): the line on screen is
    // drawn again in the new ones, without its sound [design: a smoke tour,
    // a line shown before the switch stayed in the old letters].
    let relettered = kit.get().is_some() && kit.stale();
    let stepped = quests.bypass_change_detection().step(dt);
    let moved = *was_over != over;
    *was_over = over;
    if stepped || rebuilt || relettered || moved {
        for (e, _, _) in &roots {
            commands.entity(e).try_despawn();
        }
        if let Some(n) = quests.showing() {
            let bc = bc_supported(formats.as_deref());
            let kit = kit.get_or_make(|| Kit::load(data.as_deref(), &mut images, bc));
            if !stepped {
                spawn_area(&mut commands, n, kit, data.as_deref(), &mut images, bc, over);
                return;
            }
            info!("quest message on screen: {} ({} waiting)", describe(n), quests.waiting());
            spawn_area(&mut commands, n, kit, data.as_deref(), &mut images, bc, over);
            // Script override (`SetUIUpdateSound`), else the player's tweak for a discovered
            // place [design: docs/design/tweaks.md], else the default sound EDID.
            let script_sound = update_sound_kind(n).and_then(|k| script.as_ref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.ui_update_sound(k)));
            let found = notice_sound(n, script_sound, tweaks.as_ref().map(|t| t.discovered_sound.as_str()), sfx.as_deref(), &mut sound_forms);
            if let Some(sound) = found {
                sounds.write(PlaySound { sound, at: None });
            }
        }
        // Drawn from the next frame, when the pieces are there.
        return;
    }
    let color = |from: f32| amber(255.0).with_alpha(quests.strength(from));
    for (mut p, part) in &mut pictures {
        if p.color != color(part.0) {
            p.color = color(part.0);
        }
    }
    for (mut t, part) in &mut texts {
        t.set_if_neq(TextColor(color(part.0)));
    }
    for (mut f, fill) in &mut fills {
        f.set_if_neq(BackgroundColor(amber(255.0).with_alpha(quests.strength(0.0) * fill.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quest_text_stays_over_the_pipboy_and_terminals_only_under_the_tweak() {
        use crate::PlayState::*;
        assert!(over_menus(true, Some(Menu), true, false) && over_menus(true, Some(Menu), false, true));
        assert!(!over_menus(false, Some(Menu), true, true), "off");
        assert!(!over_menus(true, Some(Menu), false, false), "another menu");
        assert!(!over_menus(true, Some(Dialogue), true, false) && !over_menus(true, Some(Playing), true, false));
    }

    #[test]
    fn the_tweaks_leave_out_their_lines() {
        let mut q = QuestMessages { hidden: Hidden { failed: true, discovered: true, objectives: true }, ..Default::default() };
        q.push(QuestNotice::Failed("A".into()));
        q.push(QuestNotice::Discovered("B".into()));
        q.push(objectives(&[("C", false)]));
        assert_eq!(q.waiting(), 0);
        q.push(QuestNotice::Added("D".into()));
        assert_eq!(q.waiting(), 1, "added quests still show");
    }

    fn objectives(list: &[(&str, bool)]) -> QuestNotice {
        QuestNotice::Objectives(list.iter().enumerate().map(|(i, (t, c))| Objective { quest: 1, index: i as i32, text: t.to_string(), completed: *c }).collect())
    }

    /// Letters 14 wide and lines of 36, about font 7; capitals 22 wide, about font 8.
    fn fonts() -> (Font, Font) {
        (plain_font(36.0, 14.0), plain_font(52.0, 22.0))
    }

    #[test]
    fn auto_display_holds_the_objectives_until_another_line_waits() {
        let mut q = QuestMessages { hold_objectives: true, ..default() };
        q.push(objectives(&[("Follow the tinker", false)]));
        assert!(q.step(0.0));
        q.step(60.0);
        assert!(matches!(q.showing(), Some(QuestNotice::Objectives(_))));
        assert_eq!(q.strength(0.0), 1.0);
        // A banner waits: the list goes after its time.
        q.push(QuestNotice::Added("Dust on the Boots".into()));
        q.step(LIST_SECONDS + FADE);
        assert!(matches!(q.showing(), Some(QuestNotice::Added(_))));
        // Off: a list goes after its time as before.
        let mut q = QuestMessages::default();
        q.push(objectives(&[("Follow the tinker", false)]));
        q.step(0.0);
        q.step(60.0);
        assert!(q.showing().is_none());
    }

    #[test]
    fn a_banner_is_the_label_over_the_name_in_capitals() {
        let (l, t) = fonts();
        let p = layout(&QuestNotice::Added("Cold Soup On Ice".into()), &l, &t);
        let Piece::Text { set, title: false, from } = &p[0] else { panic!("{p:?}") };
        assert_eq!((set.line.glyphs.len(), set.x, set.base, *from), (10, TEXT_X, LABEL_BASE, 0.0));
        // One piece a letter, coming from left to right.
        assert_eq!(p.len(), 1 + 13);
        let letters: Vec<(u8, f32, f32)> = p[1..]
            .iter()
            .map(|q| match q {
                Piece::Text { set, title: true, from } => (set.line.glyphs[0].code, set.x, *from),
                _ => panic!("{q:?}"),
            })
            .collect();
        assert_eq!(letters[0], (b'C', TEXT_X + TITLE_X, 0.0));
        assert_eq!(letters[1].0, b'O');
        assert_eq!((letters[12].0, letters[12].1), (b'E', TEXT_X + TITLE_X + 15.0 * 22.0));
        assert!((letters[12].2 - SWEEP * 15.0 / 16.0).abs() < 1e-6);
    }

    #[test]
    fn objectives_are_listed_with_their_boxes() {
        let (l, t) = fonts();
        let p = layout(&objectives(&[("Take my Spare Wrench to the Blackwater Garage.", true), ("Meet Wanda.", false)]), &l, &t);
        // "COMPLETED: " and the text, broken at the wrap width: 40 letters fit a line.
        let pitch = 36.0 + LEADING;
        assert_eq!(p[0], Piece::Box { completed: true, rect: [TEXT_X - 16.0, LIST_BASE - 21.0, 26.0, 26.0] });
        // Each line as its letters (spaces are not set) and the line it stands on.
        let texts: Vec<(String, f32)> = p
            .iter()
            .filter_map(|q| match q {
                Piece::Text { set, .. } => Some((set.line.glyphs.iter().map(|g| g.code as char).collect(), set.base)),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("COMPLETED:TakemySpareWrenchtothe".to_string(), LIST_BASE),
                ("BlackwaterGarage.".to_string(), LIST_BASE + pitch),
                ("MeetWanda.".to_string(), LIST_BASE + 2.0 * pitch),
            ]
        );
        assert_eq!(p[3], Piece::Box { completed: false, rect: [TEXT_X - 16.0, LIST_BASE + 2.0 * pitch - 21.0, 26.0, 26.0] });
    }

    /// The sharp letters start where the health piece's "HP" does: the same pieces as the
    /// game font's, moved across by [`LINE_X`] - [`TEXT_X`].
    #[test]
    fn the_sharp_lines_start_where_hp_does() {
        let (l, t) = fonts();
        assert_eq!(LINE_X, 63.0);
        for n in [QuestNotice::Added("Come Fly With Me".into()), objectives(&[("Meet Sunny.", false)])] {
            let moved: Vec<Piece> = layout(&n, &l, &t)
                .into_iter()
                .map(|p| match p {
                    Piece::Text { mut set, title, from } => {
                        set.x += LINE_X - TEXT_X;
                        Piece::Text { set, title, from }
                    }
                    Piece::Box { completed, rect: [x, y, w, h] } => Piece::Box { completed, rect: [x + LINE_X - TEXT_X, y, w, h] },
                })
                .collect();
            assert_eq!(sharp_layout(&n, &l, &t), moved);
        }
    }

    #[test]
    fn kill_quest_updates_drops_the_lines_waiting() {
        let mut q = QuestMessages::default();
        q.push(QuestNotice::Added("Paper Kites".into()));
        q.step(0.0);
        q.push(QuestNotice::Completed("Paper Kites".into()));
        q.push(objectives(&[("Go to the picnic", false)]));
        assert_eq!(q.waiting(), 2);
        assert_eq!(q.kill_waiting(), 2);
        assert_eq!(q.waiting(), 0);
        // The line on screen stays for its time.
        assert!(matches!(q.showing(), Some(QuestNotice::Added(_))));
    }

    #[test]
    fn lines_come_one_at_a_time_and_objectives_join_a_waiting_list() {
        let mut q = QuestMessages::default();
        q.push(QuestNotice::Added("Dust on the Boots".into()));
        q.push(objectives(&[("Talk to Wanda.", false)]));
        q.push(objectives(&[("Talk to Wanda.", false), ("Follow Wanda.", false)]));
        q.push(objectives(&[("Talk to Wanda.", true)]));
        q.push(objectives(&[("Talk to Wanda.", false)]));
        q.push(QuestNotice::Completed("Dust on the Boots".into()));
        q.push(QuestNotice::Completed("Dust on the Boots".into()));
        assert_eq!(q.waiting(), 3);
        assert!(q.step(0.0));
        assert_eq!(q.showing(), Some(&QuestNotice::Added("Dust on the Boots".into())));
        assert_eq!(q.strength(0.0), 0.0);
        assert!(!q.step(0.125));
        assert_eq!((q.strength(0.0), q.strength(0.125)), (0.5, 0.0));
        assert!(!q.step(BANNER_SECONDS - 0.125));
        assert_eq!(q.strength(SWEEP), 1.0);
        assert!(q.step(FADE));
        // The two objectives in one list, which stays longer.
        assert_eq!(q.showing(), Some(&objectives(&[("Talk to Wanda.", false), ("Follow Wanda.", false)])));
        assert!(!q.step(LIST_SECONDS + LIST_SECONDS_MORE));
        assert!(q.step(FADE));
        assert_eq!(q.showing(), Some(&QuestNotice::Completed("Dust on the Boots".into())));
        // Another quest's objectives wait in a list of their own.
        let other = QuestNotice::Objectives(vec![Objective { quest: 2, index: 0, text: "Find the stable hand.".into(), completed: false }]);
        q.push(other.clone());
        q.push(objectives(&[("Go and meet Orrin.", false)]));
        assert_eq!(q.waiting(), 2);
        assert!(q.step(BANNER_SECONDS + FADE));
        assert_eq!(q.showing(), Some(&other));
        // An objective of the list on screen gets a list of its own.
        q.push(other.clone());
        assert_eq!(q.waiting(), 2);
        assert!(q.step(LIST_SECONDS + FADE));
        assert_eq!(q.showing(), Some(&objectives(&[("Go and meet Orrin.", false)])));
        assert!(q.step(LIST_SECONDS + FADE));
        assert_eq!(q.showing(), Some(&other));
        assert!(q.step(LIST_SECONDS + FADE));
        assert!(q.showing().is_none());
    }

    #[test]
    fn log_lines() {
        assert_eq!(describe(&QuestNotice::Added("Hop-Skip-Jump!".into())), "Quest added: HOP-SKIP-JUMP!");
        assert_eq!(describe(&objectives(&[("A.", true), ("B.", false)])), "COMPLETED: A. [quest 00000001, objective 0] | B. [quest 00000001, objective 1]");
    }

    #[test]
    fn set_ui_update_sound_overrides_notice_sounds_for_types_1_to_4() {
        assert_eq!(update_sound_kind(&QuestNotice::Failed("F".into())), Some(1));
        assert_eq!(update_sound_kind(&QuestNotice::Added("A".into())), Some(2));
        assert_eq!(update_sound_kind(&QuestNotice::Completed("C".into())), Some(3));
        assert_eq!(update_sound_kind(&QuestNotice::Discovered("D".into())), Some(4));
        assert_eq!(update_sound_kind(&objectives(&[("O", false)])), None);

        let custom = FormId(0x0000_0D70);
        let mut cache = HashMap::new();
        // Script override wins for QuestFailed (even though default sound(Failed) is None)
        // and for Discovered (even when the player tweak is also configured).
        assert_eq!(notice_sound(&QuestNotice::Failed("F".into()), Some(custom), None, None, &mut cache), Some(custom));
        assert_eq!(notice_sound(&QuestNotice::Discovered("D".into()), Some(custom), Some("CustomTweakSound"), None, &mut cache), Some(custom));
        // Without a script override or loaded Sfx, no sound is emitted.
        assert_eq!(notice_sound(&QuestNotice::Failed("F".into()), None, None, None, &mut cache), None);
    }

    #[test]
    fn held_allows_plain_dialogue_but_holds_blocking_panels_and_menus() {
        use crate::PlayState::*;
        assert!(!held(false, Some(Playing), false, false, false));
        assert!(!held(false, Some(Dialogue), false, false, false));
        assert!(!held(false, None, false, false, false));
        assert!(held(true, Some(Dialogue), false, false, false), "blocking panel during dialogue");
        assert!(held(false, Some(Menu), false, false, false), "blocking menu");
        assert!(held(false, Some(Loading), false, false, false), "loading screen");
        assert!(held(false, Some(Dialogue), true, false, false), "driven camera during dialogue");
        assert!(held(false, Some(Dialogue), false, true, false), "kill cam during dialogue");
        assert!(!held(false, Some(Menu), false, false, true), "over_menus keeps it visible");

        // Ordinary corner messages stay held in Dialogue and Menu.
        assert!(crate::corner_messages::held(false, Some(Dialogue), false, false));
        assert!(crate::corner_messages::held(false, Some(Menu), false, false));
        assert!(!crate::corner_messages::held(false, Some(Playing), false, false));
    }

    #[test]
    fn quest_messages_display_and_advance_in_plain_dialogue_while_corner_messages_stay_held() {
        use crate::message_menu::PanelView;
        use crate::PlayState;

        let mut app = App::new();
        app.add_plugins((
            bevy::state::app::StatesPlugin,
            QuestMessagesPlugin,
            crate::corner_messages::CornerMessagesPlugin,
        ))
        .init_state::<PlayState>()
        .init_resource::<Time>()
        .init_resource::<Time<Real>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<MessagePanel>()
        .add_message::<PlaySound>();

        let step = |app: &mut App, virtual_secs: f32, real_secs: f32| {
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(virtual_secs));
            app.world_mut()
                .resource_mut::<Time<Real>>()
                .advance_by(std::time::Duration::from_secs_f32(real_secs));
            app.update();
        };

        // 1. Playing: both quest and corner messages appear visible and advance.
        app.world_mut()
            .resource_mut::<QuestMessages>()
            .push(QuestNotice::Added("Playing Quest".into()));
        app.world_mut()
            .resource_mut::<crate::corner_messages::CornerMessages>()
            .push(crate::script_events::Note { text: "Playing corner".into(), seconds: Some(2.0), ..Default::default() });
        step(&mut app, 0.0, 0.0);
        assert!(app.world().resource::<QuestMessages>().showing().is_some());
        assert!(app.world().resource::<crate::corner_messages::CornerMessages>().showing().is_some());
        let q_vis = app
            .world_mut()
            .query_filtered::<&Visibility, With<AreaRoot>>()
            .single(app.world())
            .copied()
            .unwrap();
        let c_vis = app
            .world_mut()
            .query_filtered::<&Visibility, With<crate::corner_messages::AreaRoot>>()
            .single(app.world())
            .copied()
            .unwrap();
        assert_eq!(q_vis, Visibility::Inherited);
        assert_eq!(c_vis, Visibility::Inherited);

        // Advance past Playing quest banner & corner message lifetimes so queues clear.
        step(&mut app, BANNER_SECONDS + FADE + 0.1, BANNER_SECONDS + FADE + 0.1);
        assert!(app.world().resource::<QuestMessages>().showing().is_none());
        assert!(app.world().resource::<crate::corner_messages::CornerMessages>().showing().is_none());

        // 2. Plain Dialogue (virtual clock paused as under --menu-pause original; real clock runs):
        // quest messages appear, stay visible, and advance on real time; corner messages stay held.
        app.world_mut()
            .resource_mut::<NextState<PlayState>>()
            .set(PlayState::Dialogue);
        app.update();
        assert_eq!(*app.world().resource::<State<PlayState>>().get(), PlayState::Dialogue);

        app.world_mut()
            .resource_mut::<QuestMessages>()
            .push(QuestNotice::Added("Test Quest".into()));
        app.world_mut()
            .resource_mut::<crate::corner_messages::CornerMessages>()
            .push(crate::script_events::Note { text: "Dialogue corner".into(), seconds: Some(2.0), ..Default::default() });
        step(&mut app, 0.0, 0.0);
        assert_eq!(
            app.world().resource::<QuestMessages>().showing(),
            Some(&QuestNotice::Added("Test Quest".into()))
        );
        let q_vis = app
            .world_mut()
            .query_filtered::<&Visibility, With<AreaRoot>>()
            .single(app.world())
            .copied()
            .unwrap();
        assert_eq!(q_vis, Visibility::Inherited, "quest banner must be visible in plain dialogue");
        // Corner message never even steps onto screen while held in Dialogue.
        assert!(
            app.world().resource::<crate::corner_messages::CornerMessages>().showing().is_none(),
            "corner message queue must remain frozen during dialogue"
        );

        // Advance real clock past fade-in: quest banner strength rises; corner queue stays paused.
        step(&mut app, 0.0, FADE);
        assert!(app.world().resource::<QuestMessages>().strength(0.0) > 0.9);
        assert!(app.world().resource::<crate::corner_messages::CornerMessages>().showing().is_none());

        // 3. Blocking message box / panel during Dialogue: quest root hides and its clock pauses.
        app.world_mut()
            .resource_mut::<MessagePanel>()
            .show(Some(PanelView { title: None, text: "Confirm".into(), buttons: vec!["OK".into()], icon: None }), Some(1));
        step(&mut app, 0.0, BANNER_SECONDS + FADE + 1.0);
        let q_vis = app
            .world_mut()
            .query_filtered::<&Visibility, With<AreaRoot>>()
            .single(app.world())
            .copied()
            .unwrap();
        assert_eq!(q_vis, Visibility::Hidden, "blocking panel must hide quest banner");
        assert_eq!(
            app.world().resource::<QuestMessages>().showing(),
            Some(&QuestNotice::Added("Test Quest".into())),
            "blocking panel must pause quest banner clock"
        );

        // Close blocking panel -> back to plain Dialogue: visible again, then finishes remaining time.
        app.world_mut().resource_mut::<MessagePanel>().show(None, None);
        step(&mut app, 0.0, 0.0);
        let q_vis = app
            .world_mut()
            .query_filtered::<&Visibility, With<AreaRoot>>()
            .single(app.world())
            .copied()
            .unwrap();
        assert_eq!(q_vis, Visibility::Inherited);
        step(&mut app, 0.0, BANNER_SECONDS + FADE);
        assert!(
            app.world().resource::<QuestMessages>().showing().is_none(),
            "quest banner must finish advancing once back in plain dialogue"
        );

        // 4. Blocking menu state (`PlayState::Menu`): quest banner stays held and hidden.
        app.world_mut()
            .resource_mut::<NextState<PlayState>>()
            .set(PlayState::Menu);
        app.update();
        app.world_mut()
            .resource_mut::<QuestMessages>()
            .push(QuestNotice::Added("Menu Quest".into()));
        step(&mut app, 0.0, BANNER_SECONDS + FADE);
        assert!(
            app.world().resource::<QuestMessages>().showing().is_none(),
            "quest banner must not start or advance while in blocking PlayState::Menu"
        );
    }
}
