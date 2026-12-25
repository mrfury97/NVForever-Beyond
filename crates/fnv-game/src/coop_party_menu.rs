//! Party mode: a guest's use of a story object whose answer the host's world reads
//! (`docs/design/coop-quest-sync.md` §8) [design: NVForever's own; the original has one player].
//!
//! A world object's script shows a message box when the player uses it and reads the
//! player's button in its own GameMode block (e.g. `HVRangerRadioScript`, SCPT `0x000ACD53`,
//! on REFR `0x000ACDA3`, showing MESG `0x000AF687` from `OnActivate` and reading
//! `GetButtonPressed` in `GameMode`). A co-op guest's game runs no world object's GameMode
//! (`Game::world_logic_off`), so the guest saw the box and its pick was lost.
//!
//! With Party mode on, such an object runs on the host's world for the guest, as the guest's
//! conversations do (`crate::coop_party`):
//!
//! - **The guest asks** ([`Request::Activate`]) instead of running the object's OnActivate
//!   itself ([`Game::party_routes_activation`]): an object, not an actor, whose script has an
//!   OnActivate block and reads a button (`GetButtonPressed`), and that is not one a guest's
//!   game already runs itself (`Game::guest_own_refs`).
//! - **The host uses it for the guest** ([`Game::party_activate`]): within reach of that guest,
//!   with the guest's items and character in the player's place (`Game::party_swap`), so the
//!   box's button conditions (a skill check, etc.) are the guest's. A box the script shows
//!   is not shown on the host's screen; it goes back to the guest ([`MenuThen::Shown`]).
//! - **The guest's game shows that box** and sends the button picked ([`Request::Button`]).
//! - **The host runs the pick** ([`Game::party_button`]): the button goes to the script that
//!   showed the box and that script's GameMode block runs at once, in the same swap. What it
//!   does acts on the host's world and reaches every player as the host's world does; a change
//!   to the guest's items comes back in the answer ([`MenuReply::items`]). A next box the
//!   script shows goes back the same way, a box with no choices too (e.g. MESG `0x000AF683`):
//!   the guest reads it and its OK goes back as button 0, which a script waiting on an OK box
//!   reads (`crate::functions::misc` ShowMessage: a box without buttons answers 0).
//!
//! Nothing here runs for a game alone or with Party mode off: single player is unchanged.

use crate::coop_party::{Notice, Refusal, Request, PICK_REACH, TALK_REACH, WAIT};
use crate::game::{event, ActMode, Game, MessageBox};
use crate::trace::EventKind;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// `GetButtonPressed`'s opcode (`crate::functions`): an object whose script calls it reads
/// the player's button.
const GET_BUTTON_PRESSED: u16 = 0x101F;
/// The owner a box the host sent carries on the guest's game: no local script reads its
/// button ([`MessageBox::owner`]); [`Game::party_menu_tick`] sends it to the host.
pub const HOST_BOX: &str = "party:host";
/// Buttons a message box has at most [design: more than any message of the game has].
pub const BUTTONS_MAX: usize = 16;

/// What follows a guest's use of an object or its button.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuThen {
    /// The script showed a message box: the guest picks one of its `buttons`; `hidden` are the
    /// ones whose conditions failed for the guest.
    Shown { message: FormId, buttons: u8, hidden: Vec<u8> },
    /// Nothing more to pick.
    Done,
    /// The request was not run.
    Refused(Refusal),
}

/// The host's answer to [`Request::Activate`] or [`Request::Button`].
#[derive(Debug, Clone, PartialEq)]
pub struct MenuReply {
    pub then: MenuThen,
    /// The change to the guest's items the script made: (item, net count).
    pub items: Vec<(FormId, i32)>,
}

impl MenuReply {
    pub fn refused(why: Refusal) -> MenuReply {
        MenuReply { then: MenuThen::Refused(why), items: Vec::new() }
    }
}

/// The host's record of a box shown for a guest, waiting for its button.
#[derive(Debug, Clone, PartialEq)]
pub struct HostBox {
    /// The object used.
    pub reference: FormId,
    pub state: MessageBox,
}

/// Party mode's state for objects, in one game.
#[derive(Debug, Default)]
pub struct MenuState {
    /// The host: each guest's box waiting for its button.
    pub boxes: BTreeMap<u8, HostBox>,
    /// A guest: a request is out, since this [`PartyState::clock`] time; nothing more is
    /// asked until the answer.
    pub waiting: Option<f64>,
    /// A guest: queue serial of the open host-owned [`HOST_BOX`] message box, if modal.
    pub box_serial: Option<u64>,
}

impl Game<'_> {
    // ---- the guest -----------------------------------------------------------------

    /// A guest with Party mode on leaves the use of `target` to the host (module notes): an
    /// object, not an actor, whose script has an OnActivate block and calls
    /// `GetButtonPressed`, and that this game does not run itself.
    pub fn party_routes_activation(&self, target: FormId) -> bool {
        self.coop_guest && self.party.remote && !self.guest_own_refs.contains_key(&target) && self.party_menu_object(target)
    }

    /// `target` is an object (not an actor) whose script has an OnActivate block and calls
    /// `GetButtonPressed`: the box its use shows is read by the script (module notes).
    /// Chosen from the script's program, never by name.
    pub fn party_menu_object(&self, target: FormId) -> bool {
        if self.world.placed.get(target).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE") {
            return false;
        }
        let Some(unit) = self.ref_script(target).and_then(|s| self.data.script(s)) else { return false };
        if !unit.has_block(event::ON_ACTIVATE) {
            return false;
        }
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        // A script that opens a menu on the screen (a campfire's or a workbench's recipe menu)
        // is the user's own to run: the menu is drawn on, and reads the items of, the game that
        // runs it ([`Game::party_own_menu_script`]).
        calls.contains_key(&GET_BUTTON_PRESSED) && !crate::coop_party::opens_screen_menu(&calls)
    }

    /// `script` shows a box, reads its button and opens a menu on the screen
    /// ([`Game::party_menu_object`] leaves it to the game of the player who used it): a
    /// campfire, a workbench, a reloading bench. A guest's own game runs its GameMode block
    /// for a while after the guest used it, so the guest's button is read and its menu opens
    /// on its own screen with its own items (`Game::guest_own_refs`).
    pub(crate) fn party_own_menu_script(&self, script: FormId) -> bool {
        let Some(unit) = self.data.script(script) else { return false };
        if !unit.has_block(event::ON_ACTIVATE) || !unit.has_block(event::GAME_MODE) {
            return false;
        }
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        calls.contains_key(&GET_BUTTON_PRESSED) && crate::coop_party::opens_screen_menu(&calls)
    }

    /// This game's player used `target` and the host runs it: the request goes out. A request
    /// already out (the host has not answered) is not repeated.
    pub(crate) fn party_ask_activate(&mut self, target: FormId) -> serde_json::Value {
        if self.party.menu.waiting.is_some() {
            return serde_json::json!({"result": "party: waiting for the host"});
        }
        tracing::info!("party mode: {} is the host's to run: asked", self.data.name(target));
        self.party.menu.waiting = Some(self.party.clock);
        self.party.out.push(Request::Activate { reference: target });
        serde_json::json!({"result": "party: asked the host"})
    }

    /// Clear guest-side host-box menu state when party mode stops, preserving unrelated boxes.
    pub fn party_menu_clear(&mut self) {
        self.party.menu.waiting = None;
        if self.message_box.as_ref().and_then(|b| b.owner.as_deref()) == Some(HOST_BOX) {
            self.message_box = None;
        }
        if let Some(serial) = self.party.menu.box_serial.take() {
            self.remove_queued_boxes(&[serial]);
        }
    }

    /// The host answered a use or a button: the items change, and a box shown for this player
    /// opens here; its button goes back to the host ([`Game::party_menu_tick`]).
    pub fn party_menu_reply(&mut self, reply: MenuReply) {
        self.party.menu.waiting = None;
        if !self.coop_guest || !self.party.remote {
            self.party_menu_reply_late(&reply);
            return;
        }
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
        match reply.then {
            MenuThen::Shown { message, buttons, hidden } => {
                self.party_menu_clear();
                let (buttons, hidden): (usize, Vec<usize>) = (usize::from(buttons), hidden.into_iter().map(usize::from).collect());
                let def = self.data.messages.get(&message);
                let text = def.and_then(|d| d.text.clone()).map(|t| self.expand_codes(&t));
                let names = def.map(|d| d.buttons.clone()).unwrap_or_default();
                self.message_box = Some(MessageBox { message, buttons, pressed: None, owner: Some(HOST_BOX.into()), hidden: hidden.clone() });
                self.emit(EventKind::MessageShown { message, text, buttons: names, hidden });
                self.show_box_buttons(message, buttons);
                self.party.menu.box_serial =
                    self.queued.last().filter(|_| self.cfg.modal_message_boxes && self.boxes.last() == Some(&message)).map(|q| q.serial);
            }
            MenuThen::Done => {}
            // Logged only: the conversation's refusal lines (`Game::party_reply`) speak of a talk.
            MenuThen::Refused(why) => tracing::info!("party mode: the host did not run the object: {why:?}"),
        }
    }

    /// An answer came after the guest gave up waiting for it (stale sequence): only its item
    /// changes apply so rewards or removals are not dropped, without reopening an old box.
    pub fn party_menu_reply_late(&mut self, reply: &MenuReply) {
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
    }

    /// A box the host sent was answered: its button goes to the host. The host not answering
    /// in [`WAIT`] real seconds frees the next request and raises [`Notice::NoAnswer`]. Called
    /// each frame after [`PartyState::clock`] is updated.
    pub fn party_menu_tick(&mut self) {
        if !self.coop_guest || !self.party.remote {
            self.party_menu_clear();
            return;
        }
        let now = self.party.clock;
        if self.party.menu.waiting.is_some_and(|at| (now - at).abs() > WAIT) {
            tracing::info!("party mode: the host did not answer the object's use in {WAIT} s");
            self.party.menu.waiting = None;
            self.party.notice = Some(Notice::NoAnswer);
        }
        let Some(b) = self.message_box.as_ref().filter(|b| b.owner.as_deref() == Some(HOST_BOX)) else { return };
        let Some(index) = b.pressed else { return };
        self.message_box = None;
        self.party.menu.box_serial = None;
        let Ok(index) = usize::try_from(index) else { return };
        self.party.menu.waiting = Some(now);
        self.party.out.push(Request::Button { index });
    }

    // ---- the host ------------------------------------------------------------------

    /// Run `f` for guest `guest` with its items and character in the player's place
    /// (`Game::party_swap`), the host's own message box put aside and no box shown on the
    /// host's screen. Returns `f`'s result, the box the script left waiting for the player (one
    /// shown in `f`: a choice, or a box with only OK), and the change to the guest's items.
    fn party_box_swap<R>(&mut self, guest: u8, items: &BTreeMap<FormId, i32>, mine: Option<MessageBox>, f: impl FnOnce(&mut Self) -> R) -> (R, Option<MessageBox>, Vec<(FormId, i32)>) {
        let host_box = std::mem::replace(&mut self.message_box, mine);
        let modal = std::mem::replace(&mut self.cfg.modal_message_boxes, false);
        let mark = self.events.len();
        let (r, _, changed) = self.party_swap(guest, items, None, f);
        self.cfg.modal_message_boxes = modal;
        let left = std::mem::replace(&mut self.message_box, host_box).filter(|b| b.owner.is_some() && b.waiting());
        // The box is the guest's to see.
        let mut at = 0;
        self.events.retain(|e| {
            at += 1;
            at <= mark || !matches!(e.kind, EventKind::MessageShown { .. })
        });
        (r, left, changed)
    }

    /// What goes back to guest `guest` after its use or pick: the box left waiting, kept for
    /// the guest's button, or nothing more.
    fn party_box_then(&mut self, guest: u8, reference: FormId, left: Option<MessageBox>) -> MenuThen {
        match left {
            Some(state) => {
                let then = MenuThen::Shown {
                    message: state.message,
                    buttons: state.buttons.min(BUTTONS_MAX) as u8,
                    hidden: state.hidden.iter().filter(|&&h| h < BUTTONS_MAX).map(|&h| h as u8).collect(),
                };
                self.party.menu.boxes.insert(guest, HostBox { reference, state });
                then
            }
            None => {
                self.party.menu.boxes.remove(&guest);
                MenuThen::Done
            }
        }
    }

    /// Guest `guest` (its actor here `at`, its items `items`) uses `reference`: the host checks
    /// the request (within [`TALK_REACH`] of the guest, an object the guest's game leaves to the
    /// host, not refused) and activates it as the player with the guest in the player's place.
    pub fn party_activate(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, reference: FormId) -> MenuReply {
        if let Err(why) = self.party_reach(guest, at, reference, TALK_REACH) {
            return MenuReply::refused(why);
        }
        if self.loading {
            return MenuReply::refused(Refusal::Busy);
        }
        if !self.party_menu_object(reference) || self.activation_refused(reference) {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        self.party.menu.boxes.remove(&guest);
        let (r, left, changed) = self.party_box_swap(guest, items, None, |g| g.activate(FormId::PLAYER_REF, reference, ActMode::Hand));
        tracing::info!("party mode: guest {guest} used {}: {r:?}, box {:?}", self.data.name(reference), left.as_ref().map(|b| b.message));
        let then = self.party_box_then(guest, reference, left);
        MenuReply { then, items: changed }
    }

    /// Guest `guest` picks button `index` of the box shown for it: the script that showed it
    /// gets the button and its GameMode block runs now, with the guest in the player's place.
    /// Refused without a box waiting, beyond [`PICK_REACH`], or for a button not on the box.
    pub fn party_button(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, index: usize) -> MenuReply {
        let Some(hb) = self.party.menu.boxes.get(&guest).cloned() else { return MenuReply::refused(Refusal::NoTalk) };
        if let Err(why) = self.party_reach(guest, at, hb.reference, PICK_REACH) {
            self.party.menu.boxes.remove(&guest);
            return MenuReply::refused(why);
        }
        if self.loading {
            return MenuReply::refused(Refusal::Busy);
        }
        let Ok(button) = i32::try_from(index) else { return MenuReply::refused(Refusal::NotAvailable) };
        // A box without buttons has OK, button 0.
        if hb.state.can_press(button).is_err() || index >= hb.state.buttons.max(1) {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        self.party.menu.boxes.remove(&guest);
        let pressed = MessageBox { pressed: Some(button), ..hb.state.clone() };
        let (ran, left, changed) = self.party_box_swap(guest, items, Some(pressed), |g| g.ref_blocks(hb.reference, event::GAME_MODE, None, None));
        tracing::info!("party mode: guest {guest} picked button {index} of {} on {}: GameMode ran {ran}, next box {:?}", self.data.name(hb.state.message), self.data.name(hb.reference), left.as_ref().map(|b| b.message));
        let then = self.party_box_then(guest, hb.reference, left);
        MenuReply { then, items: changed }
    }

    /// Guest `guest` left: its box is forgotten.
    pub fn party_menu_forget(&mut self, guest: u8) {
        self.party.menu.boxes.remove(&guest);
    }
}
