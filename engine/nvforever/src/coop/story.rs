//! The host's story on a guest (design):
//! the host sends its quests' states, quest script variables, the placed references'
//! variables other scripts read (`SomeREF.var`) and the deaths GetDeadCount is asked of
//! (`nvf_coop::story`; `fnv_game::coop::StoryReads`), and
//! a guest's game keeps them where the world's scripts read them
//! (`fnv_game::coop::HostStory`). So a door or activator whose script asks the story (a
//! gate that opens once a quest variable is set by talking to a guard, which the host
//! did) does on a guest what it does on the host: the gate's
//! own Activate and MoveTo take the guest through, as any door of the guest's own does.
//!
//! - **The host**, every [`SEND_EVERY`]: its story now (`Game::story_view`) to its views
//!   (`nvf_coop::progress::HostViews`), which send a page every
//!   `nvf_coop::progress::STORY_EVERY`.
//! - **A guest**: each page heard goes into its game's `coop_host_story`. One log line
//!   when the first comes, and one when it grows by a tenth.
//! - Leaving the lobby clears it (nvforever `coop`, where the guest's game becomes its
//!   own again).
//! - **Texture swaps.** The textures the host's scripts swapped on references' shapes
//!   (SetSecuritronExpression, SwapTexture; `TextureSwaps`) go with the story
//!   ([`swap_entries`]), and a guest draws each the host has (`TextureSwaps::follow_host`):
//!   a guest runs none of the host's dialogue and quest scripts that make them, and the
//!   scene's swaps (`super::scene`) go only while a scene holds the view (design:
//!   the guest saw a Securitron's stock face where the host saw Victor's).
//! - Test aid `NVF_COOP_NO_HOST_STORY=1` (a guest's): the pages heard are dropped, as
//!   before the fix, to show what a guest's world does on its own story.

use super::*;
use fnv_game::coop::{HostQuestState, HostStory};
use fnv_script::vm::Value;
use nvf_coop::story::{StoryEntry, StoryValue};
use nvf_play::script_events::{Objective, QuestNotice};

/// The host makes its story's entries again this often (seconds).
const SEND_EVERY: f32 = 0.2;

/// Checking every open quest's target conditions can take a host frame over budget.
/// Keep the full list in each story snapshot so the pager can still retry lost
/// markers and clears. Conditions and moving targets can change without a stage change.
#[derive(Default)]
struct TargetCache {
    checked_at: Option<f32>,
    entries: Vec<StoryEntry>,
}

impl TargetCache {
    fn snapshot(&mut self, now: f32, check: impl FnOnce() -> Vec<StoryEntry>) -> &[StoryEntry] {
        const CHECK_EVERY: f32 = 1.0;
        if self.checked_at.is_none_or(|t| now - t >= CHECK_EVERY) {
            self.entries = check();
            self.checked_at = Some(now);
        }
        &self.entries
    }
}

/// The story's state on this side.
#[derive(Default)]
pub(super) struct Shared {
    /// A guest's: pages heard, not yet in its game.
    pub(super) heard: Vec<StoryEntry>,
    /// The host's: when its story last went to the link.
    sent_at: Option<f32>,
    /// A guest's: entries kept when the last log line was written.
    logged: usize,
    /// The host's: every quest its story has sent ([`keep_stopped`]).
    sent_quests: std::collections::BTreeSet<FormId>,
    targets: TargetCache,
    /// The most slots published per quest, for repeated clears.
    target_slots: std::collections::BTreeMap<FormId, u32>,
    /// A guest's: the story's first quest entry heard (and the first entry of any kind, for a
    /// host with no quest), kept at its latest value, and how often a page has brought it back
    /// unchanged: the host's pages go round its whole story, and from its first return to its
    /// second is one full round, so every quest it has is known and a new one is the host's
    /// news ([`Shared::hear`]).
    quest_anchor: Option<Anchor>,
    any_anchor: Option<Anchor>,
    settled: bool,
    /// A guest's: the quest lines shown for the host's quests ([`Told`]), so the story's and
    /// the active quest's lines never say the same twice.
    pub(super) told: std::collections::BTreeSet<Told>,
}

/// A quest line a guest showed: a quest added (no text), or an objective's text shown
/// (`done` false) or done.
pub(super) type Told = (u32, String, bool);

/// An entry of the story watched for coming round again.
struct Anchor {
    entry: StoryEntry,
    /// Pages that brought it back unchanged.
    returns: u8,
}

impl Anchor {
    /// A page heard: the anchor taken from its first entry that `pick` takes, or counted when
    /// the page has it again (unchanged: a return; changed: the new value, counted afresh).
    /// Whether it has come back twice, a full round after its first return.
    fn watch(slot: &mut Option<Anchor>, page: &[StoryEntry], pick: impl Fn(&StoryEntry) -> bool) -> bool {
        let Some(a) = slot else {
            *slot = page.iter().find(|e| pick(e)).map(|e| Anchor { entry: e.clone(), returns: 0 });
            return false;
        };
        if let Some(now) = page.iter().find(|e| e.key() == a.entry.key()) {
            if *now == a.entry {
                a.returns = a.returns.saturating_add(1);
            } else {
                *a = Anchor { entry: now.clone(), returns: 0 };
            }
        }
        a.returns >= 2
    }
}

impl Shared {
    /// A page's entries heard: the baseline is in once the first quest entry heard has come
    /// back unchanged twice (one full round of the host's pages, however long it is; the first
    /// may be a changed entry, which the host sends ahead of its round) [design]. A host with
    /// no quest in a whole round (its first entry of any kind coming back twice) is settled too.
    /// The quests heard before are the host's old log: no news.
    fn hear(&mut self, page: &[StoryEntry]) {
        if self.settled {
            return;
        }
        let quests = Anchor::watch(&mut self.quest_anchor, page, |e| matches!(e, StoryEntry::Quest { .. }));
        let any = Anchor::watch(&mut self.any_anchor, page, |_| true);
        self.settled = quests || (any && self.quest_anchor.is_none());
    }
}

/// The host's: a quest sent before and gone from its story now (stopped with no stage
/// done, so `Game::story_view` leaves it out) goes on being sent, not running. A guest
/// only adds and updates what it hears, so it kept such a quest running for good: the
/// co-op pilot saw quests the host ran for half a second stay running on the guest
/// (2026-12-01 [observed]), where a script reading GetQuestRunning would be wrong.
fn keep_stopped(view: &mut HostStory, sent: &mut std::collections::BTreeSet<FormId>) {
    for q in sent.iter() {
        view.quests.entry(*q).or_insert_with(|| HostQuestState { running: false, ..Default::default() });
    }
    sent.extend(view.quests.keys().copied());
}

/// The host's story as entries for the link.
pub(super) fn entries(s: &HostStory) -> Vec<StoryEntry> {
    let quests = s.quests.iter().map(|(q, st)| StoryEntry::Quest {
        quest: q.0,
        stage: st.stage.clamp(i16::MIN.into(), i16::MAX.into()) as i16,
        running: st.running,
        ended: st.ended,
        done: st.done.iter().map(|d| (*d).clamp(i16::MIN.into(), i16::MAX.into()) as i16).collect(),
        failed: st.failed,
        objectives: st.objectives.iter().map(|(i, done)| ((*i).clamp(i16::MIN.into(), i16::MAX.into()) as i16, *done)).collect(),
        seen: st.seen.min(u32::MAX.into()) as u32,
    });
    let vars = s.vars.iter().map(|((q, index), v)| StoryEntry::Var {
        quest: q.0,
        index: *index,
        value: match v {
            Value::Num(n) => StoryValue::Num(*n),
            Value::Ref(r) => StoryValue::Ref(*r),
        },
    });
    let dead = s.dead.iter().map(|(b, n)| StoryEntry::Dead { base: b.0, count: *n });
    quests.chain(vars).chain(dead).collect()
}

/// The host's texture swaps as entries for the link: every reference's last swap per shape.
pub(super) fn swap_entries(swaps: &fnv_game::functions::misc::TextureSwaps) -> Vec<StoryEntry> {
    swaps.by_ref.iter().flat_map(|(r, l)| l.iter().map(move |(shape, texture)| StoryEntry::Swap { reference: r.0, shape: shape.clone(), texture: texture.clone() })).collect()
}

/// A guest takes entries heard into its game's story, and the host's texture swaps into
/// `swaps`. Returns the swaps that were new here (reference, texture).
pub(super) fn take(story: &mut HostStory, swaps: &mut fnv_game::functions::misc::TextureSwaps, heard: impl IntoIterator<Item = StoryEntry>, changed: &mut Vec<(FormId, Option<HostQuestState>)>) -> Vec<(u32, String)> {
    let mut new = Vec::new();
    for e in heard {
        match e {
            StoryEntry::Quest { quest, stage, running, ended, done, failed, objectives, seen } => {
                let objectives = objectives.into_iter().map(|(i, done)| (i32::from(i), done)).collect();
                let state = HostQuestState { stage: stage.into(), running, ended, done: done.into_iter().map(i32::from).collect(), failed, objectives, seen: seen.into() };
                if story.quests.get(&FormId(quest)) != Some(&state) {
                    changed.push((FormId(quest), story.quests.insert(FormId(quest), state)));
                }
            }
            StoryEntry::Target { quest, slot, objective, target, ignores_locks, at } => {
                let quest = FormId(quest);
                let key = (quest, slot);
                if let Some((cell, pos)) = at {
                    story.targets.insert(key, fnv_game::quest_targets::TargetCheck {
                        quest, objective, index: slot as usize, target: FormId(target), ignores_locks, shown: true, at: Some((FormId(cell), pos)),
                    });
                } else {
                    story.targets.remove(&key);
                }
            }
            StoryEntry::Var { quest, index, value } => {
                let v = match value {
                    StoryValue::Num(n) => Value::Num(n),
                    StoryValue::Ref(r) => Value::Ref(r),
                };
                story.vars.insert((FormId(quest), index), v);
            }
            StoryEntry::Dead { base, count } => {
                story.dead.insert(FormId(base), count);
            }
            StoryEntry::Swap { reference, shape, texture } => {
                if swaps.follow_host(FormId(reference), shape, texture.clone()) {
                    new.push((reference, texture));
                }
            }
        }
    }
    new
}

/// The quest lines a guest shows for a quest of the host's story that changed from `old`
/// (`None`: not heard before) to `new`, as the host's own game showed them
/// (`nvf_play::script_events`): "Quest added" when its first objective is shown, then each
/// objective shown or done. An ended quest's lines come with `Progress::QuestEnded`.
/// `settled`: the story's baseline is in ([`Shared::hear`]); a quest first heard before it is
/// not news. Whatever the host's story has, not only its active quest [design].
fn story_notices(def: &fnv_game::quest::QuestDef, quest: FormId, old: Option<&HostQuestState>, new: &HostQuestState, settled: bool) -> Vec<QuestNotice> {
    let name = def.name.as_deref().map(str::trim).unwrap_or("");
    if name.is_empty() || new.ended || (old.is_none() && !settled) {
        return Vec::new();
    }
    let known = old.is_some_and(|o| !o.objectives.is_empty());
    let mut out = Vec::new();
    if !known && !new.objectives.is_empty() {
        out.push(QuestNotice::Added(name.to_string()));
    }
    let mut objectives = Vec::new();
    for (i, &done) in &new.objectives {
        let tell = match old.and_then(|o| o.objectives.get(i)) {
            None => known || !done,
            Some(&was) => done && !was,
        };
        let text = def.objectives.get(i).and_then(|o| o.text.as_deref()).map(str::trim).unwrap_or("");
        if tell && !text.is_empty() {
            objectives.push(Objective { quest: quest.0, index: *i, text: text.to_string(), completed: done });
        }
    }
    if !objectives.is_empty() {
        out.push(QuestNotice::Objectives(objectives));
    }
    out
}

/// `notices` without what was told already, remembered now (`told`).
pub(super) fn untold(told: &mut std::collections::BTreeSet<Told>, quest: u32, notices: Vec<QuestNotice>) -> Vec<QuestNotice> {
    let mut out = Vec::new();
    for n in notices {
        match n {
            QuestNotice::Added(name) => {
                if told.insert((quest, String::new(), false)) {
                    out.push(QuestNotice::Added(name));
                }
            }
            QuestNotice::Objectives(list) => {
                let list: Vec<Objective> = list.into_iter().filter(|o| told.insert((o.quest, o.text.clone(), o.completed))).collect();
                if !list.is_empty() {
                    out.push(QuestNotice::Objectives(list));
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// A page of the host's story heard on a guest: kept, and the quest lines of every quest that
/// changed, not only the host's active one. Returns the new texture swaps and the lines.
#[cfg(test)]
fn hear_page<'a>(
    shared: &mut Shared,
    story: &mut HostStory,
    swaps: &mut fnv_game::functions::misc::TextureSwaps,
    page: Vec<StoryEntry>,
    def: impl Fn(FormId) -> Option<&'a fnv_game::quest::QuestDef>,
) -> (Vec<(u32, String)>, Vec<QuestNotice>) {
    hear_page_into(shared, story, swaps, None, page, def)
}

fn hear_page_into<'a>(
    shared: &mut Shared,
    story: &mut HostStory,
    swaps: &mut fnv_game::functions::misc::TextureSwaps,
    mut taken_rewards: Option<&mut fnv_game::coop_rewards::TakenRewards>,
    page: Vec<StoryEntry>,
    def: impl Fn(FormId) -> Option<&'a fnv_game::quest::QuestDef>,
) -> (Vec<(u32, String)>, Vec<QuestNotice>) {
    shared.hear(&page);
    let mut changed = Vec::new();
    let swapped = take(story, swaps, page, &mut changed);
    let mut lines = Vec::new();
    for (q, old) in changed {
        let Some(new) = story.quests.get(&q) else { continue };
        if let Some(taken) = taken_rewards.as_deref_mut() {
            taken.note_host_quest_change(q, old.as_ref(), new);
        }
        let Some(def) = def(q) else { continue };
        // Ended, or started over (earlier stage, objectives gone, or ended before): the lines
        // told of it are told again if it comes again.
        let again = old.as_ref().is_some_and(|o| o.ended || new.stage < o.stage || o.objectives.keys().any(|i| !new.objectives.contains_key(i)));
        if new.ended || again {
            shared.told.retain(|(t, _, _)| *t != q.0);
        }
        let old = old.filter(|_| !again);
        lines.extend(untold(&mut shared.told, q.0, story_notices(def, q, old.as_ref(), new, shared.settled)));
    }
    (swapped, lines)
}

/// Evaluate open targets in the host's live world.
fn target_entries(
    game: &mut fnv_game::Game,
    tracked: &mut std::collections::BTreeMap<FormId, u32>,
    phys: Option<&nvf_play::phys::PhysState>,
) -> Vec<StoryEntry> {
    let quests: Vec<_> = game.quests.iter().filter(|(q, s)| {
        !s.completed && !s.failed && s.objectives.values().any(|o| o.displayed && !o.completed)
            && game.data.quests.get(*q).and_then(|d| d.name.as_deref()).is_some_and(|n| !n.trim().is_empty())
    }).map(|(&q, _)| q).collect();
    let mut all = Vec::new();
    let mut live = std::collections::BTreeMap::new();
    for quest in quests {
        let targets = game.check_quest_targets(quest).into_iter().filter(|c| c.shown).filter_map(|c| {
            let (cell, pos) = match game.world.peek(c.target) {
                Some(s) => (s.cell?, s.pos),
                None => {
                    let p = game.world.placed.get(c.target)?;
                    (p.cell?, p.pos)
                }
            };
            let pos = phys.and_then(|p| p.npc_drawn_feet(c.target.0)).unwrap_or(pos);
            pos.iter().all(|v| v.is_finite()).then_some((c, (cell.0, pos)))
        });
        for (slot, (c, at)) in targets.take(nvf_coop::story::TARGET_SLOTS as usize).enumerate() {
            let slot = slot as u32;
            live.insert(quest, slot + 1);
            all.push(StoryEntry::Target { quest: quest.0, slot, objective: c.objective, target: c.target.0, ignores_locks: c.ignores_locks, at: Some(at) });
        }
    }
    clear_target_slots(tracked, &live, &mut all);
    all
}

fn clear_target_slots(
    tracked: &mut std::collections::BTreeMap<FormId, u32>,
    live: &std::collections::BTreeMap<FormId, u32>,
    all: &mut Vec<StoryEntry>,
) {
    for (&q, &count) in live {
        let sent = tracked.entry(q).or_default();
        *sent = (*sent).max(count);
    }
    for (&q, &count) in tracked.iter() {
        for slot in live.get(&q).copied().unwrap_or(0)..count {
            all.push(StoryEntry::Target { quest: q.0, slot, objective: 0, target: 0, ignores_locks: false, at: None });
        }
    }
}

/// Each frame: the host sends its story, a guest keeps what came (module notes).
pub(super) fn share_story(time: Res<Time>, mut coop: ResMut<Coop>, mut script: Option<ResMut<nvf_play::script::ScriptState>>, data: Option<Res<nvf_play::pipboy::data::DataState>>, mut quest_lines: Option<ResMut<nvf_play::quest_messages::QuestMessages>>, mut sim: Option<ResMut<nvf_play::sim::SimState>>, phys: Option<Res<nvf_play::phys::PhysState>>) {
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let Some(link) = coop.link.as_ref() else {
        coop.story = Shared::default();
        return;
    };
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let g = &mut rt.game;
    if link.is_host() {
        if coop.story.sent_at.is_none_or(|t| now - t >= SEND_EVERY) {
            coop.story.sent_at = Some(now);
            let mut view = g.story_view();
            keep_stopped(&mut view, &mut coop.story.sent_quests);
            // The host's quest list's order, for the guests'.
            if let Some(st) = data.as_deref() {
                for (q, s) in view.quests.iter_mut() {
                    s.seen = nvf_play::pipboy::data::quest_seen(st, q.0);
                }
            }
            let mut all = entries(&view);
            all.extend(swap_entries(&g.texture_swaps));
            if let Some(sim) = sim.as_deref_mut() {
                let story = &mut coop.story;
                all.extend_from_slice(story.targets.snapshot(now, || {
                    nvf_play::script::with_world(rt, sim, |rt| {
                        target_entries(&mut rt.game, &mut story.target_slots, phys.as_deref())
                    })
                }));
            }
            coop.progress.views.set_story(all);
        }
        return;
    }
    if coop.story.heard.is_empty() || !g.coop_guest {
        return;
    }
    if std::env::var_os("NVF_COOP_NO_HOST_STORY").is_some_and(|v| v != "0") {
        coop.story.heard.clear();
        return;
    }
    let heard = std::mem::take(&mut coop.story.heard);
    let (swapped, lines) = hear_page_into(&mut coop.story, &mut g.coop_host_story, &mut g.texture_swaps, Some(&mut g.coop_rewards_taken), heard, |q| g.data.quests.get(&q));
    for (on, texture) in swapped {
        info!("co-op: the host's texture swap: {texture} on {on:#010X}");
    }
    for n in lines {
        info!("co-op: the host's quest: {}", nvf_play::quest_messages::describe(&n));
        if let Some(l) = quest_lines.as_deref_mut() {
            l.push(n);
        }
    }
    let n = g.coop_host_story.quests.len() + g.coop_host_story.vars.len() + g.coop_host_story.dead.len();
    if coop.story.logged == 0 || n > coop.story.logged + coop.story.logged / 10 {
        let shown = g.coop_host_story.quests.values().filter(|q| !q.objectives.is_empty()).count();
        info!(
            "co-op: the host's story: {} quests ({shown} with objectives shown, for the quest list), {} quest and reference variables, {} death counts (the world's scripts here read them)",
            g.coop_host_story.quests.len(),
            g.coop_host_story.vars.len(),
            g.coop_host_story.dead.len()
        );
        coop.story.logged = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn target_snapshot_reuses_entries_until_the_next_check() {
        let mut cache = TargetCache::default();
        let clear = StoryEntry::Target { quest: 1, slot: 0, objective: 0, target: 0, ignores_locks: false, at: None };
        assert_eq!(cache.snapshot(2.0, || vec![clear.clone()]), std::slice::from_ref(&clear));
        for now in [2.2, 2.4, 2.6, 2.8] {
            assert_eq!(cache.snapshot(now, || panic!("early check")), std::slice::from_ref(&clear));
        }
        assert!(cache.snapshot(3.0, Vec::new).is_empty());
        assert!(cache.snapshot(3.2, || panic!("empty snapshot checked again")).is_empty());
    }

    #[test]
    fn removed_target_slots_keep_clearing_on_later_pages() {
        let (q, mut guest) = (FormId(1), HostStory::default());
        let at = (4, [1.0, 2.0, 3.0]);
        let marker = StoryEntry::Target { quest: q.0, slot: 0, objective: 10, target: 3, ignores_locks: true, at: Some(at) };
        let mut swaps = Default::default();
        let mut changed = Vec::new();
        take(&mut guest, &mut swaps, [marker], &mut changed);
        assert_eq!(guest.targets[&(q, 0)].at, Some((FormId(at.0), at.1)));
        assert!(changed.is_empty());

        let mut slots = BTreeMap::new();
        clear_target_slots(&mut slots, &[(q, 1)].into(), &mut Vec::new());
        for _ in 0..2 {
            let mut page = Vec::new();
            clear_target_slots(&mut slots, &BTreeMap::new(), &mut page);
            assert!(matches!(&page[..], [StoryEntry::Target { slot: 0, at: None, .. }]));
            take(&mut guest, &mut swaps, page, &mut changed);
            assert!(guest.targets.is_empty());
        }
    }

    #[test]
    fn the_hosts_story_comes_through_as_it_went() {
        let mut s = HostStory::default();
        s.quests.insert(FormId(0x1E00_2B11), HostQuestState { stage: 20, running: true, ended: false, done: vec![10, 20], failed: false, objectives: [(10, true), (20, false)].into(), seen: 4 });
        s.quests.insert(FormId(0x0010_4C1D), HostQuestState { stage: 80, running: false, ended: true, done: vec![70, 80], failed: true, objectives: [(10, true)].into(), seen: 2 });
        s.vars.insert((FormId(0x1E00_2B11), 1), Value::Num(1.0));
        s.vars.insert((FormId(0x1E00_2B11), 2), Value::Ref(0x0010_C0DE));
        // A placed reference's variable another script reads, and a death count (#5178).
        s.vars.insert((FormId(0x0011_85D4), 1), Value::Num(1.0));
        s.dead.insert(FormId(0x0011_8374), 0);
        s.dead.insert(FormId(0x0011_8375), 3);
        let mut back = HostStory::default();
        let mut swaps = Default::default();
        assert!(take(&mut back, &mut swaps, entries(&s), &mut Vec::new()).is_empty());
        assert_eq!(back, s);
    }

    #[test]
    fn the_hosts_texture_swaps_are_drawn_here_once() {
        use fnv_game::functions::misc::TextureSwaps;
        let mut host = TextureSwaps::default();
        host.set_securitron(FormId(0x0010_3DFE), r"textures\creatures\securitron\victor_alert.dds".into());
        let sent = swap_entries(&host);
        let (mut story, mut here) = (HostStory::default(), TextureSwaps::default());
        assert_eq!(take(&mut story, &mut here, sent.clone(), &mut Vec::new()).len(), 1);
        assert_eq!(here.by_ref, host.by_ref);
        let generation = here.generation;
        assert!(take(&mut story, &mut here, sent, &mut Vec::new()).is_empty(), "the same swap again is not drawn again");
        assert_eq!(here.generation, generation);
        assert!(story.quests.is_empty() && story.vars.is_empty());
    }

    #[test]
    fn a_quest_the_host_stopped_goes_out_not_running() {
        let mut sent = std::collections::BTreeSet::new();
        let mut first = HostStory::default();
        first.quests.insert(FormId(0x0016_72BC), HostQuestState { stage: 0, running: true, ..Default::default() });
        keep_stopped(&mut first, &mut sent);
        let mut guest = HostStory::default();
        let mut swaps = Default::default();
        take(&mut guest, &mut swaps, entries(&first), &mut Vec::new());
        assert!(guest.quests[&FormId(0x0016_72BC)].running);
        // Stopped with no stage done: the host's story_view leaves it out.
        let mut later = HostStory::default();
        keep_stopped(&mut later, &mut sent);
        take(&mut guest, &mut swaps, entries(&later), &mut Vec::new());
        assert!(!guest.quests[&FormId(0x0016_72BC)].running, "the guest hears it stopped");
    }

    #[test]
    fn a_stage_out_of_range_is_held_at_the_edge() {
        let mut s = HostStory::default();
        s.quests.insert(FormId(1), HostQuestState { stage: 100_000, running: false, ended: true, done: vec![], ..Default::default() });
        assert!(matches!(entries(&s)[0], StoryEntry::Quest { stage: i16::MAX, ended: true, .. }));
    }

    /// A quest record with a name and objectives 10 and 20 (texts).
    fn def() -> fnv_game::quest::QuestDef {
        let mut def = fnv_game::quest::QuestDef { name: Some("Quest A".into()), ..Default::default() };
        for (i, t) in [(10, "Objective ten"), (20, "Objective twenty")] {
            def.objectives.insert(i, fnv_game::quest::Objective { index: i, text: Some(t.into()), ..Default::default() });
        }
        def
    }

    fn state(objectives: &[(i32, bool)]) -> HostQuestState {
        HostQuestState { stage: 10, running: true, objectives: objectives.iter().copied().collect(), ..Default::default() }
    }

    #[test]
    fn a_quest_the_host_starts_is_added_on_the_guest_whichever_quest_is_active() {
        let q = FormId(0x0010_4C1D);
        let lines = story_notices(&def(), q, Some(&state(&[])), &state(&[(10, false)]), true);
        assert!(matches!(&lines[0], QuestNotice::Added(n) if n == "Quest A"));
        assert!(matches!(&lines[1], QuestNotice::Objectives(o) if o.len() == 1 && !o[0].completed && o[0].text == "Objective ten"));
        // A quest the story had no entry for is as new once the baseline is in.
        assert_eq!(story_notices(&def(), q, None, &state(&[(10, false)]), true).len(), 2);
    }

    #[test]
    fn the_hosts_steps_move_the_guests_lines_along() {
        let q = FormId(0x0010_4C1D);
        let done = story_notices(&def(), q, Some(&state(&[(10, false)])), &state(&[(10, true), (20, false)]), true);
        let [QuestNotice::Objectives(o)] = &done[..] else { panic!("one list of objectives, not a new quest: {done:?}") };
        assert_eq!(o.iter().map(|o| (o.text.as_str(), o.completed)).collect::<Vec<_>>(), [("Objective ten", true), ("Objective twenty", false)]);
        assert!(story_notices(&def(), q, Some(&state(&[(10, true)])), &state(&[(10, true)]), true).is_empty());
    }

    #[test]
    fn the_baseline_and_an_ended_quest_say_nothing() {
        let q = FormId(0x0010_4C1D);
        // A guest that just joined hears the host's whole log: no news.
        assert!(story_notices(&def(), q, None, &state(&[(10, true), (20, false)]), false).is_empty());
        // The ending's lines come with its own message (`Progress::QuestEnded`).
        let ended = HostQuestState { ended: true, ..state(&[(10, true)]) };
        assert!(story_notices(&def(), q, Some(&state(&[(10, false)])), &ended, true).is_empty());
        // A quest with no shown name has no line, as in the host's game.
        let mut nameless = def();
        nameless.name = None;
        assert!(story_notices(&nameless, q, Some(&state(&[])), &state(&[(10, false)]), true).is_empty());
    }

    #[test]
    fn the_story_and_the_active_quest_never_tell_a_line_twice() {
        let q = FormId(0x0010_4C1D);
        let mut told = Default::default();
        let first = story_notices(&def(), q, Some(&state(&[])), &state(&[(10, false)]), true);
        assert_eq!(untold(&mut told, q.0, first.clone()).len(), 2);
        // The active quest's view says the same a moment later.
        assert!(untold(&mut told, q.0, first).is_empty());
        // The objective done is a new line.
        let done = story_notices(&def(), q, Some(&state(&[(10, false)])), &state(&[(10, true)]), true);
        assert_eq!(untold(&mut told, q.0, done).len(), 1);
    }

    #[test]
    fn take_notes_the_quests_that_changed() {
        let mut story = HostStory::default();
        let mut swaps = Default::default();
        let entry = |objectives: Vec<(i16, bool)>| StoryEntry::Quest { quest: 5, stage: 10, running: true, ended: false, done: vec![10], failed: false, objectives, seen: 1 };
        let mut changed = Vec::new();
        take(&mut story, &mut swaps, [entry(vec![])], &mut changed);
        assert_eq!(changed.len(), 1);
        assert!(changed[0].1.is_none());
        changed.clear();
        take(&mut story, &mut swaps, [entry(vec![]), entry(vec![(10, false)])], &mut changed);
        assert_eq!(changed.len(), 1, "the same page again is no change");
        assert!(changed[0].1.as_ref().is_some_and(|o| o.objectives.is_empty()));
    }

    fn entry(quest: u32, stage: i16, ended: bool, objectives: &[(i16, bool)]) -> StoryEntry {
        StoryEntry::Quest { quest, stage, running: !ended, ended, done: vec![], failed: false, objectives: objectives.to_vec(), seen: 1 }
    }

    #[test]
    fn a_joining_guest_is_silent_for_a_whole_round_however_long_then_tells_news() {
        let defs: BTreeMap<FormId, fnv_game::quest::QuestDef> = (1..=40).map(|q| (FormId(q), def())).collect();
        let (mut shared, mut story, mut swaps) = (Shared::default(), HostStory::default(), Default::default());
        let mut hear = |shared: &mut Shared, story: &mut HostStory, page: Vec<StoryEntry>| hear_page(shared, story, &mut swaps, page, |q| defs.get(&q)).1;
        // The round, in pages of ten quests, takes as long as it likes: nothing is news.
        for page in 0..4 {
            let lines = hear(&mut shared, &mut story, (1..=10).map(|k| entry(page * 10 + k, 10, false, &[(10, false)])).collect());
            assert!(lines.is_empty(), "page {page} is the host's old log: {lines:?}");
            assert!(!shared.settled);
        }
        // The first quest back unchanged once is not a round yet, twice is.
        assert!(hear(&mut shared, &mut story, vec![entry(1, 10, false, &[(10, false)])]).is_empty());
        assert!(!shared.settled);
        assert!(hear(&mut shared, &mut story, vec![entry(1, 10, false, &[(10, false)])]).is_empty());
        assert!(shared.settled);
        // A quest the host starts now, and a step of a known one, are told.
        let lines = hear(&mut shared, &mut story, vec![entry(7, 10, false, &[(10, true), (20, false)])]);
        assert!(matches!(&lines[..], [QuestNotice::Objectives(o)] if o.len() == 2));
        let mut fresh = def();
        fresh.name = Some("Quest B".into());
        let defs2: BTreeMap<FormId, fnv_game::quest::QuestDef> = [(FormId(99), fresh)].into();
        let lines = hear_page(&mut shared, &mut story, &mut swaps, vec![entry(99, 10, false, &[(10, false)])], |q| defs2.get(&q)).1;
        assert!(matches!(&lines[0], QuestNotice::Added(n) if n == "Quest B"));
    }

    #[test]
    fn a_changed_quest_sent_ahead_of_the_round_is_not_the_round_coming_round() {
        let defs: BTreeMap<FormId, fnv_game::quest::QuestDef> = (1..=600).map(|q| (FormId(q), def())).collect();
        let (mut shared, mut story, mut swaps) = (Shared::default(), HostStory::default(), Default::default());
        let mut hear = |shared: &mut Shared, story: &mut HostStory, page: Vec<StoryEntry>| hear_page(shared, story, &mut swaps, page, |q| defs.get(&q)).1;
        let quest = |k: u32| entry(k, 10, false, &[(10, false)]);
        // The first page: a changed high-key quest, then the low keys of the round.
        let mut first = vec![quest(500)];
        first.extend((1..=5).map(quest));
        assert!(hear(&mut shared, &mut story, first).is_empty());
        assert!(hear(&mut shared, &mut story, (6..=10).map(quest).collect()).is_empty());
        // The round reaches the high key unchanged (its first return), then the keys it had
        // not heard yet: old quests, no news.
        assert!(hear(&mut shared, &mut story, vec![quest(500)]).is_empty());
        assert!(!shared.settled);
        for page in 0..3 {
            let lines = hear(&mut shared, &mut story, (11 + page * 10..21 + page * 10).map(quest).collect());
            assert!(lines.is_empty(), "the host's old log, not news: {lines:?}");
        }
        // Its second return closes the round.
        assert!(hear(&mut shared, &mut story, vec![quest(500)]).is_empty());
        assert!(shared.settled);
        assert_eq!(hear(&mut shared, &mut story, vec![quest(600)]).len(), 2, "a new quest is news now");
    }

    #[test]
    fn a_host_with_no_quest_settles_on_its_pages_coming_round() {
        let (mut shared, mut story, mut swaps) = (Shared::default(), HostStory::default(), Default::default());
        let d = def();
        let var = |i: u16| StoryEntry::Var { quest: 7, index: i, value: StoryValue::Num(1.0) };
        for _ in 0..2 {
            assert!(hear_page(&mut shared, &mut story, &mut swaps, vec![var(1), var(2)], |_| Some(&d)).1.is_empty());
        }
        assert!(!shared.settled);
        hear_page(&mut shared, &mut story, &mut swaps, vec![var(1), var(2)], |_| Some(&d));
        assert!(shared.settled);
        // The host's first quest is news, not the anchor.
        let lines = hear_page(&mut shared, &mut story, &mut swaps, vec![entry(9, 10, false, &[(10, false)])], |_| Some(&d)).1;
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn a_change_of_the_first_quest_is_not_the_round_coming_round() {
        let (mut shared, mut story, mut swaps) = (Shared::default(), HostStory::default(), Default::default());
        let d = def();
        hear_page(&mut shared, &mut story, &mut swaps, vec![entry(1, 10, false, &[(10, false)])], |_| Some(&d));
        hear_page(&mut shared, &mut story, &mut swaps, vec![entry(1, 20, false, &[(10, true)])], |_| Some(&d));
        assert!(!shared.settled);
    }

    #[test]
    fn a_quest_that_ends_and_starts_again_or_repeats_an_objective_is_told_again() {
        let (mut shared, mut story, mut swaps) = (Shared::default(), HostStory::default(), Default::default());
        shared.settled = true;
        let d = def();
        let mut hear = |shared: &mut Shared, page: Vec<StoryEntry>| hear_page(shared, &mut story, &mut swaps, page, |_| Some(&d)).1;
        assert_eq!(hear(&mut shared, vec![entry(5, 10, false, &[(10, false)])]).len(), 2);
        assert!(hear(&mut shared, vec![entry(5, 90, true, &[(10, true)])]).is_empty());
        // The host resets it and shows the same objective again.
        let again = hear(&mut shared, vec![entry(5, 10, false, &[(10, false)])]);
        assert!(matches!(&again[0], QuestNotice::Added(_)), "{again:?}");
        assert_eq!(again.len(), 2);
    }
}
