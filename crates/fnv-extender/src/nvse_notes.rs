//! The extender's note functions: JIP's GetNoteRead and JohnnyGuitar's note getters and
//! setters (#984) [documented: each page; docs/spec-notes/holotapes.md §5]. The setters
//! change the note for the session ([`Game::note_edits`], not saved); SetNoteRead with
//! `serialize` 1 changes the saved read flag.

use fnv_game::data::NoteDef;
use fnv_game::game::Game;
use fnv_script::vm::{ArrayKind, XKey, XVal};
use fnv_sim::FormId;

#[cfg(test)]
#[path = "w6d9_note_snam_type_gate_tests.rs"]
mod w6d9_note_snam_type_gate_tests;

fn form(args: &[XVal], k: usize) -> Option<FormId> {
    match args.get(k)? {
        XVal::Ref(0) => None,
        XVal::Ref(r) => Some(FormId(*r)),
        _ => None,
    }
}

fn num(args: &[XVal], k: usize) -> f64 {
    match args.get(k) {
        Some(XVal::Num(n)) => *n,
        _ => 0.0,
    }
}

fn text(args: &[XVal], k: usize) -> String {
    match args.get(k) {
        Some(XVal::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

fn reff(f: Option<FormId>) -> XVal {
    XVal::Ref(f.map_or(0, |f| f.0))
}

/// What this module adds to `Game`.
pub trait NvseNotesGame {
    fn note_read(&self, id: FormId) -> bool;
    fn mark_note_read(&mut self, id: FormId);
    fn mark_note_unread(&mut self, id: FormId);
}

impl NvseNotesGame for Game<'_> {
    /// Whether the player has read a note: SetNoteRead's session change, else the saved
    /// flag ([`Game::mark_note_read`]).
    fn note_read(&self, id: FormId) -> bool {
        self.note_read_session.get(&id).copied().unwrap_or_else(|| self.player.notes_read.contains(&id))
    }

    /// The player reads a note in the Pip-Boy: its page is shown (the engine's DATA page,
    /// Notes) [documented: GetNoteRead, "has been read in the Pip-Boy"; hypothesis: shown
    /// counts as read, as for a Sound or Voice note there is nothing else to do]. Saved.
    fn mark_note_read(&mut self, id: FormId) {
        self.note_read_session.remove(&id);
        self.player.notes_read.insert(id);
    }

    /// The player marks a note unread again (the Mark Notes Unread tweak [design: docs/design/tweaks.md]). Saved.
    fn mark_note_unread(&mut self, id: FormId) {
        self.note_read_session.remove(&id);
        self.player.notes_read.remove(&id);
    }
}

/// The `Game` methods of this module that only this crate uses.
pub(crate) trait NvseNotesOwn {
    fn edit_note(&mut self, id: FormId, f: impl FnOnce(&mut NoteDef)) -> bool;
}

impl NvseNotesOwn for Game<'_> {
    /// Change a note for the session, starting from what it is now; false for a form
    /// that is not a note.
    fn edit_note(&mut self, id: FormId, f: impl FnOnce(&mut NoteDef)) -> bool {
        let Some(mut n) = self.note(id).cloned() else { return false };
        f(&mut n);
        self.note_edits.insert(id, n);
        true
    }
}

fn yes(b: bool) -> XVal {
    XVal::Num(f64::from(u8::from(b)))
}

/// The functions of this file; `None` for any other name.
pub(crate) fn call(g: &mut Game, name: &str, _subject: Option<FormId>, args: &[XVal]) -> Option<Result<XVal, String>> {
    let note = form(args, 0);
    let def = note.and_then(|n| g.note(n));
    let v = match name {
        // [documented: GetNoteRead] 0 for a form that is not a note [hypothesis].
        "getnoteread" => yes(note.is_some_and(|n| def.is_some() && g.note_read(n))),
        // DATA [documented: GetNoteType, 0 Sound, 1 Text, 2 Image, 3 Voice].
        "getnotetype" => XVal::Num(def.map_or(0.0, |d| f64::from(d.kind))),
        // SNAM is gated by note type: GetNoteSound reads only Type 0 (Sound) notes and
        // GetNoteSpeaker reads only Type 3 (Voice) notes [observed: 2026-11-25, FNV
        // 1.4.0.525 + JG 528, w6d9p2_18_note_sound_speaker_types:
        // t0(r=1,snd=1,spk=0)|t3(r=1,spk=1,snd=0)|spkOnT1=0].
        "getnotesound" => reff(def.filter(|d| d.kind == 0).and_then(|d| d.snam)),
        "getnotespeaker" => reff(def.filter(|d| d.kind == 3).and_then(|d| d.snam)),
        // TNAM of a Voice note [documented: GetNoteTopic; a Text note's TNAM is its text].
        "getnotetopic" => reff(def.and_then(|d| d.topic)),
        // XNAM [documented: GetNoteImage]; "" without one.
        "getnoteimage" => XVal::Str(def.and_then(|d| d.texture.clone()).unwrap_or_default()),
        // ONAM, in record order [documented: GetNoteQuestList, "an array containing all
        // quests"].
        "getnotequestlist" => {
            let qs: Vec<(XKey, XVal)> = def.map(|d| d.quests.clone()).unwrap_or_default().into_iter().enumerate().map(|(i, q)| (XKey::Num(i as f64), XVal::Ref(q.0))).collect();
            XVal::Array(g.ext.new_array(ArrayKind::List, qs))
        }
        // The setters: 1 when the form is a note, 0 otherwise [hypothesis: "int" on each
        // page; not probed]. A type outside 0-3 is refused [hypothesis].
        "setnotetype" => {
            let k = num(args, 1);
            let ok = (0.0..=3.0).contains(&k) && note.is_some_and(|n| g.edit_note(n, |d| d.kind = k as u8));
            yes(ok)
        }
        // Type-gated SNAM setters: SetNoteSound succeeds only on Type 0 (Sound) notes
        // and SetNoteSpeaker only on Type 3 (Voice) notes; mismatched types return 0
        // without mutating SNAM [observed: w6d9_18_notes_add_remove_itemcount_read_and_fields,
        // w6d9p2_18_note_sound_speaker_types].
        "setnotesound" | "setnotespeaker" => {
            let want_kind = if name == "setnotesound" { 0 } else { 3 };
            let s = form(args, 1);
            let ok = def.is_some_and(|d| d.kind == want_kind)
                && note.is_some_and(|n| g.edit_note(n, |d| d.snam = s));
            yes(ok)
        }
        "setnotetopic" => {
            let t = form(args, 1);
            yes(note.is_some_and(|n| g.edit_note(n, |d| d.topic = t)))
        }
        "setnoteimage" => {
            let t = text(args, 1);
            yes(note.is_some_and(|n| g.edit_note(n, |d| d.texture = Some(t).filter(|t| !t.is_empty()))))
        }
        // [documented: AddNoteQuest, RemoveNoteQuest] validates that the 2nd argument is
        // a QUST; AddNoteQuest appends without deduplication, and RemoveNoteQuest removes
        // all matching entries and returns 1 for any valid (NOTE, QUST) pair even when
        // absent [observed: 2026-11-25, FNV 1.4.0.525 + JG 528,
        // w6d9_19_note_quest_list_add_remove_dedup: n0=0|add1(r=1,n=1)|add2(r=1,n=2)|abad=0|rm1(r=1,n=0)|rm2=1|rbad=0;
        // w6d9p3_19_note_quest_nonquest_check: n0=0|addStim(r=0,n=0)|rmStim(r=0,n=0)].
        "addnotequest" => {
            let q = form(args, 1).filter(|q| g.data.quests.contains_key(q));
            yes(match (note, q) {
                (Some(n), Some(q)) => g.edit_note(n, |d| d.quests.push(q)),
                _ => false,
            })
        }
        "removenotequest" => {
            let q = form(args, 1).filter(|q| g.data.quests.contains_key(q));
            yes(match (note, q) {
                (Some(n), Some(q)) => g.edit_note(n, |d| d.quests.retain(|x| *x != q)),
                _ => false,
            })
        }
        // [documented: SetNoteRead] `serialize` 1 keeps the change in the save; without
        // it the change lasts for the session. Returns nothing ("void").
        "setnoteread" => {
            if let Some(n) = note.filter(|_| def.is_some()) {
                let read = num(args, 1) != 0.0;
                if num(args, 2) != 0.0 {
                    g.note_read_session.remove(&n);
                    if read {
                        g.player.notes_read.insert(n);
                    } else {
                        g.player.notes_read.remove(&n);
                    }
                } else {
                    g.note_read_session.insert(n, read);
                }
            }
            XVal::Num(0.0)
        }
        _ => return None,
    };
    Some(Ok(v))
}

#[cfg(test)]
#[path = "w6d9_note_quests_tests.rs"]
mod w6d9_note_quests_tests;
