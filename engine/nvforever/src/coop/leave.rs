//! Ending a lobby [design].
//!
//! - **The host ends it** when it goes back to the main menu or quits the game, as well as
//!   with the lobby screen's Close ([`host_ends`]): it says goodbye to every guest
//!   (`nvf_coop::net`, the goodbye sent [`nvf_coop::net::BYE_COPIES`] times, as a hit is)
//!   and stops serving. The run that brings up the main menu does not host again, so the
//!   new-game world behind the menu never reaches a guest (the new run would take the
//!   lobby over and the guests would see a default Courier there).
//! - **A guest whose host ended the lobby** ([`guest_leaves`]), told so or after
//!   `nvf_coop::net::GRACE` without a word (the host's game stopped or the connection is
//!   gone): this game autosaves first. The save is the guest's own game with its
//!   character as it is now (`nvf_play::save::SoloBase`). Then it goes to the main menu,
//!   where a message box says [`ENDED_TEXT`] ([`tell_ended`]). Continue loads that save.
//!   The same words for a host that was lost [design: one line, to be worded
//!   separately later if wanted].
//! - **A guest that goes to the main menu itself** autosaves the same way before the
//!   hand-over to the menu's run ([`HoldLeave`], waited for by `crate::handoff`). A guest
//!   that quits the game is not saved [design: quitting does not save in the original
//!   either].
//! - **A guest that leaves the lobby from the lobby screen** (`LobbyRequest::Leave`) autosaves
//!   the same way and then loads that save: it is back in its own game, with the experience,
//!   level and perks it earned beside the host, and not in a copy of the host's world with
//!   no lobby [design].
//! - **A guest that quits the game, or loads another save**, autosaves the same way first
//!   ([`guest_exit_hold`] holds the quit, `guest_leaves` holds the load), then quits or loads
//!   that save [design]. A host's quit, and every game that is not a guest in the host's world,
//!   goes as before. A load is no leave for a guest the host let in by a lobby's code: the
//!   lobby goes on after its autosave, and the run the load starts goes straight back to the
//!   host (`hand_over_on_load`, [`ends_lobby`]) [design: #5974, a quickload returns to the
//!   host's session].
//!   A guest still on its main menu, as split screen's player 2 picking its character there,
//!   also keeps the join on a load (the new run joins again), with no game of its own to
//!   save yet [design].
//! - **The autosave is not held up** by a Pip-Boy or a message box left open, a conversation
//!   or a script that turned saving off ([`nvf_play::save::LeaveSave`]): those would hold a
//!   leaving guest's save for the whole of [`SAVE_WAIT`] and the experience it earned would
//!   be lost. A loading screen is waited out, and its time does not count towards
//!   [`SAVE_WAIT`] [design]. A dead player is still not saved (the original reloads).
//!
//! Log: `co-op: the host ends the lobby (<why>)`, `co-op: the host ended the lobby:
//! autosaving this player's own game`, `co-op: autosaved (<path>): to the main menu`,
//! `co-op: the main menu says "<text>"`.

use super::*;
use fnv_util::words::tr_str;

/// What a guest is told at the main menu after its host ended the lobby [design]: the
/// English key, shown through `tr` when the box is made (`tell_ended`).
pub const ENDED_TEXT: &str = "Host has ended the lobby.";
/// Carries [`ENDED_TEXT`] into the main menu's run (`crate::handoff` keeps the variables).
pub const ENDED_ENV: &str = "NVF_COOP_ENDED";
/// Set when a lobby ends, so the main menu's run neither hosts nor joins.
pub const NO_LOBBY_ENV: &str = "NVF_COOP_NO_LOBBY";
/// The longest a leaving guest waits for its autosave (seconds, real time) [design].
pub(crate) const SAVE_WAIT: f64 = 10.0;

/// A guest's way out, while it saves.
#[derive(Default)]
pub(super) enum Leaving {
    #[default]
    No,
    /// The host ended the lobby: autosave, then the main menu with a message.
    Ended { since: f64, asked: bool },
    /// The player chose the main menu: autosave, then let the hand-over go on.
    Quit { since: f64, asked: bool },
    /// The player left the lobby from the lobby screen: autosave, then load that save.
    Left { since: f64, asked: bool },
    /// The player quit the game: autosave, then quit.
    Exit { since: f64, asked: bool },
    /// The player loaded another save: autosave, then load that one.
    Load { since: f64, asked: bool, path: std::path::PathBuf },
}

/// Whether the hand-over to the main menu's run waits (`crate::handoff::leave`): while
/// this game is a guest in a host's world (`guest`), until its autosave is written or
/// given up (`saved`).
#[derive(Resource, Default)]
pub struct HoldLeave {
    pub guest: bool,
    pub saved: bool,
}

impl HoldLeave {
    pub fn holds(&self) -> bool {
        self.guest && !self.saved
    }
}

/// The host ends its lobby as it goes to the main menu or quits (module notes).
pub(super) fn host_ends(
    mut coop: ResMut<Coop>,
    (mut to_menu, mut exit): (MessageReader<nvf_play::pause::MainMenuRequest>, MessageReader<AppExit>),
) {
    let why = match (to_menu.read().last(), exit.read().last()) {
        (Some(_), _) => "back to the main menu",
        (_, Some(_)) => "the game quits",
        _ => return,
    };
    if coop.is_host() && coop.quiet_on_load {
        info!("co-op: this PC's lobby ends without a goodbye ({why}, for a load): player 2's game waits for the new run's");
        coop.stop_hosting();
    } else if coop.is_host() {
        info!("co-op: the host ends the lobby ({why}): the guests are told");
        coop.stop_hosting();
        std::env::set_var(NO_LOBBY_ENV, "1");
    }
}

/// The wait for a leaving guest's autosave (pure): where the wait began and whether it is
/// over. A loading screen starts it again, since a save is not made under one
/// ([`SAVE_WAIT`] counts from the screen's end) [design].
pub(super) fn wait(since: f64, now: f64, loading: bool) -> (f64, bool) {
    if loading {
        (now, false)
    } else {
        (since, now - since >= SAVE_WAIT)
    }
}

/// Whether a quit or a load of another save waits for the guest's autosave: only a guest
/// whose own game is kept (`SoloBase`) has one to save; a host, a game that is no guest and a
/// guest with nothing kept go as they always did. A guest on its main menu (`at_main_menu`)
/// is not in the host's world: split screen's player 2 picks its character there with a load
/// whose new run joins again (`crate::split`), so the load is no leave and goes as before.
pub(super) fn waits_for_autosave(is_guest: bool, own_game_kept: bool, at_main_menu: bool) -> bool {
    is_guest && own_game_kept && !at_main_menu
}

impl Leaving {
    /// The host ended the lobby while this guest was waiting to autosave for a load.
    /// Keep the autosave already in flight and use the normal lobby-ended transition.
    fn lobby_ended(&mut self, now: f64) -> bool {
        let (since, asked) = match self {
            Self::No => (now, false),
            Self::Load { since, asked, .. } => (*since, *asked),
            _ => return false,
        };
        *self = Self::Ended { since, asked };
        true
    }
}

/// Whether a leaving guest's lobby ends once its autosave is written (`leaving`, before it
/// is taken): every way out but a load by a guest that joined by a lobby's code (`joined`),
/// whose new run joins the same lobby again (`hand_over_on_load`), so the host does not see
/// it leave and it is not sent to a run with no lobby. A real leave still autosaves and
/// checks out [design: #5990].
pub(super) fn ends_lobby(leaving: &Leaving, joined: bool) -> bool {
    !(matches!(leaving, Leaving::Load { .. }) && joined)
}

/// A guest in the host's world that quits the game saves its own game first (module
/// notes): the quit is held back here and given again by [`guest_leaves`] once the autosave
/// is written. Every other quit, a host's included, goes as it did.
pub(super) fn guest_exit_hold(
    real: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    mut exit: ResMut<Messages<AppExit>>,
    solo: Option<Res<nvf_play::save::SoloBase>>,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
) {
    if exit.is_empty() || !waits_for_autosave(coop.is_guest(), solo.as_deref().is_some_and(|s| s.0.is_some()), super::at_main_menu(menu.as_deref())) {
        return;
    }
    let all: Vec<AppExit> = exit.drain().collect();
    // An exit for an error is not held.
    if all.iter().any(AppExit::is_error) {
        for e in all {
            exit.write(e);
        }
        return;
    }
    if matches!(coop.leaving, Leaving::No) {
        info!("co-op: quitting while a guest: autosaving this player's own game first");
        coop.leaving = Leaving::Exit { since: real.elapsed_secs_f64(), asked: false };
    }
}

/// A guest leaves (module notes): autosave, then the main menu.
#[allow(clippy::too_many_arguments)]
pub(super) fn guest_leaves(
    mut commands: Commands,
    real: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    (mut to_menu, mut hold): (MessageReader<nvf_play::pause::MainMenuRequest>, ResMut<HoldLeave>),
    (mut saves, mut done): (MessageWriter<nvf_play::save::SaveRequest>, MessageReader<nvf_play::save::SaveDone>),
    solo: Option<Res<nvf_play::save::SoloBase>>,
    (loading, mut loads, mut exit): (Option<Res<nvf_play::loading::Loading>>, ResMut<Messages<nvf_play::save::LoadRequest>>, MessageWriter<AppExit>),
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
) {
    let now = real.elapsed_secs_f64();
    let quit = to_menu.read().last().is_some();
    let saved = done.read().find(|d| d.result.is_ok()).map(|d| d.path.clone());
    // Only a guest that was in a host's world has a game of its own to keep.
    let in_world = solo.as_deref().is_some_and(|s| s.0.is_some());
    // A load of another save asked while a guest in the host's world: its own game is saved
    // first, then that save loads (module notes). Taken out of the queue until then.
    if waits_for_autosave(coop.is_guest(), in_world, super::at_main_menu(menu.as_deref())) {
        if let Some(r) = loads.drain().last() {
            if matches!(coop.leaving, Leaving::No) {
                info!("co-op: loading {} while a guest: autosaving this player's own game first", r.path.display());
                coop.leaving = Leaving::Load { since: now, asked: false, path: r.path };
            }
        }
    }
    if matches!(coop.leaving, Leaving::No) {
        hold.guest = coop.is_guest() && in_world;
        hold.saved = false;
        if !coop.ended && quit && coop.is_guest() && in_world {
            info!("co-op: leaving the host's lobby for the main menu: autosaving this player's own game first");
            coop.leaving = Leaving::Quit { since: now, asked: false };
        }
    }
    if coop.ended {
        if in_world && coop.leaving.lobby_ended(now) {
            coop.ended = false;
            info!("co-op: the host ended the lobby: autosaving this player's own game");
        } else if matches!(coop.leaving, Leaving::No) {
            coop.ended = false;
        }
    }
    let busy = loading.as_deref().is_some_and(|l| l.active());
    let (since, asked) = match &mut coop.leaving {
        Leaving::No => return,
        Leaving::Ended { since, asked } | Leaving::Quit { since, asked } | Leaving::Left { since, asked } | Leaving::Exit { since, asked } | Leaving::Load { since, asked, .. } => (since, asked),
    };
    // A loading screen is waited out: the wait for the save starts when it is over.
    let (kept, late) = wait(*since, now, busy);
    *since = kept;
    if busy {
        return;
    }
    if !*asked {
        *asked = true;
        // The save is not held up by a menu, a conversation or a script (module notes).
        commands.insert_resource(nvf_play::save::LeaveSave);
        saves.write(nvf_play::save::SaveRequest { name: String::new(), kind: fnv_save::SaveKind::Auto });
        return;
    }
    if saved.is_none() && !late {
        return;
    }
    match &saved {
        Some(p) => info!("co-op: autosaved ({}): to the main menu", p.display()),
        None => warn!("co-op: no autosave after {SAVE_WAIT} s: to the main menu without it"),
    }
    commands.remove_resource::<nvf_play::save::LeaveSave>();
    let ends = ends_lobby(&coop.leaving, coop.joined_code.is_some());
    // Still in the host's world until the main menu is up (`follow_npcs`).
    coop.parting = ends;
    match std::mem::take(&mut coop.leaving) {
        Leaving::Left { .. } => {
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
            match saved {
                // Its own game, where it left it, with what it earned (`SoloBase`).
                Some(path) => {
                    info!("co-op: left the lobby: loading the autosave ({})", path.display());
                    loads.write(nvf_play::save::LoadRequest { path });
                }
                None => {
                    coop.parting = false;
                    warn!("co-op: left the lobby without an autosave: staying in this game");
                }
            }
        }
        Leaving::Exit { .. } => {
            coop.stop_joining();
            info!("co-op: quitting after the guest's autosave");
            exit.write(AppExit::Success);
        }
        Leaving::Load { path, .. } => {
            if ends {
                std::env::set_var(NO_LOBBY_ENV, "1");
                coop.stop_joining();
            } else {
                info!("co-op: loading {} keeps the lobby: the new run goes back to the host", path.display());
            }
            loads.write(nvf_play::save::LoadRequest { path });
        }
        Leaving::Ended { .. } => {
            std::env::set_var(ENDED_ENV, ENDED_TEXT);
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
            // Through the commands: this system reads the same messages (one borrow).
            commands.write_message(nvf_play::pause::MainMenuRequest);
        }
        Leaving::Quit { .. } => {
            std::env::set_var(NO_LOBBY_ENV, "1");
            coop.stop_joining();
            hold.saved = true;
        }
        Leaving::No => {}
    }
}

/// The main menu's run after a host ended the lobby: the game's message box says so, once
/// the menu is up and the game's scripts run behind it (module notes).
pub(super) fn tell_ended(
    mut text: Local<Option<Option<String>>>,
    menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
) {
    let t = text.get_or_insert_with(|| {
        let t = std::env::var(ENDED_ENV).ok().filter(|t| !t.trim().is_empty());
        std::env::remove_var(ENDED_ENV);
        t
    });
    let Some(words) = t.clone() else { return };
    if !menu.is_some_and(|m| m.open) {
        return;
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    // The game's own box, as a script's MessageBoxEx shows it: its look and its OK.
    // In the language chosen now, not the one the text was made in.
    let shown = tr_str(&words).to_string();
    let line = format!("MessageBoxEx \"{}|{}\"", shown.replace('"', "'"), tr("OK").replace(['"', '|'], "'"));
    match rt.game.run_source(&line, Default::default()) {
        Ok(_) => info!("co-op: the main menu says \"{words}\""),
        Err(e) => warn!("co-op: the main menu cannot say \"{words}\": {e}"),
    }
    *t = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_guest_with_its_own_game_kept_saves_before_a_quit_or_a_load() {
        assert!(waits_for_autosave(true, true, false));
        assert!(!waits_for_autosave(true, false, false), "nothing of its own to save");
        assert!(!waits_for_autosave(false, true, false), "a host, or a game that is no guest, quits as before");
        assert!(!waits_for_autosave(false, false, false));
    }

    #[test]
    fn a_guest_in_the_hosts_world_loading_another_save_still_autosaves_first() {
        // #6688: a guest playing in the host's world (not on its main menu) that loads
        // another save is held for its own game's autosave, then loads it.
        assert!(waits_for_autosave(true, true, false));
    }

    #[test]
    fn split_screen_player_2_picking_its_character_on_the_main_menu_keeps_its_join() {
        // Player 2 joins from its main menu and picks a premade there (`crate::split`): the
        // load is not held as a leave (no autosave, no lobby ended), so the new run joins again.
        assert!(!waits_for_autosave(true, true, true));
    }

    #[test]
    fn a_guests_load_keeps_the_lobby_and_a_real_leave_ends_it() {
        let load = Leaving::Load { since: 0.0, asked: true, path: "quicksave.fos".into() };
        assert!(!ends_lobby(&load, true), "a guest let in by a code goes back to its host after a load (#5974)");
        assert!(ends_lobby(&load, false), "with no code to join again the load leaves the lobby");
        for real in [
            Leaving::Left { since: 0.0, asked: true },
            Leaving::Quit { since: 0.0, asked: true },
            Leaving::Exit { since: 0.0, asked: true },
            Leaving::Ended { since: 0.0, asked: true },
        ] {
            assert!(ends_lobby(&real, true), "a real leave autosaves and checks out (#5990)");
        }
    }

    #[test]
    fn a_kick_during_the_load_autosave_ends_the_lobby() {
        let mut leaving = Leaving::Load { since: 1.0, asked: true, path: "menu-save.fos".into() };
        assert!(leaving.lobby_ended(2.0));
        let Leaving::Ended { since, asked } = leaving else { panic!("the pending load should be replaced") };
        assert_eq!(since, 1.0);
        assert!(asked, "the autosave already in flight still counts");
    }

    #[test]
    fn a_loading_screen_does_not_use_up_the_wait_for_the_autosave() {
        // Without a loading screen the wait ends SAVE_WAIT seconds after it began.
        assert_eq!(wait(100.0, 100.0 + SAVE_WAIT - 0.1, false), (100.0, false));
        assert_eq!(wait(100.0, 100.0 + SAVE_WAIT, false), (100.0, true));
        // Under one it begins again at every frame, so a long fast-travel loading screen
        // does not send the guest to the menu without its experience.
        let mut since = 100.0;
        for now in [105.0, 130.0, 175.0] {
            let (s, late) = wait(since, now, true);
            assert!(!late);
            since = s;
        }
        assert_eq!(wait(since, 175.0 + SAVE_WAIT - 0.1, false), (175.0, false), "the 10 s count from the screen's end");
        assert!(wait(since, 175.0 + SAVE_WAIT, false).1);
    }
}
