//! Test aid `NVF_PLAY_TEST_PRESET_EDITOR="<seconds>:<action>,..."` (on the world aids'
//! clock, as `NVF_PLAY_TEST_KEYS`): `open`, `close`, `tab=<tone|grading|bloom|post>`,
//! `pick=<name>`, `set=<key>=<value>` (a preset file's key path, `exposure`,
//! `grade.shadows.lift`, `post.vignette`; `curve` takes a curve's name), `save`, `revert`,
//! `name` (Duplicate's name dialog, as the Duplicate button), `duplicate=<name>`, `discard`,
//! `back`, `hour=<0..24|reset>` (temporary outdoor time-of-day preview override). Each
//! asks what the panel's control asks ([`Intent`]); `open` and `close` are judged as the
//! binding's are.

use super::{draft, Intent, PresetEditor, TABS};
use crate::tone_presets::{PresetCurve, TonePreset};
use bevy::prelude::*;

const VAR: &str = "NVF_PLAY_TEST_PRESET_EDITOR";

/// The actions still to come, by time.
#[derive(Resource, Debug, Default, PartialEq)]
struct EditorAid(Vec<(f32, Intent)>);

/// The aid's actions, and the items it could not read with why.
fn parse(v: &str) -> (EditorAid, Vec<String>) {
    let mut aid = EditorAid::default();
    let mut bad = Vec::new();
    for item in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match timed(item) {
            Ok(x) => aid.0.push(x),
            Err(why) => bad.push(format!("{item:?}: {why}")),
        }
    }
    (aid, bad)
}

fn timed(item: &str) -> Result<(f32, Intent), String> {
    let (t, a) = item.split_once(':').ok_or("want <seconds>:<action>")?;
    let parsed = t
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|seconds| seconds.is_finite())
        .ok_or_else(|| format!("bad seconds {t:?}"))?;
    Ok((parsed, action(a.trim())?))
}

fn action(a: &str) -> Result<Intent, String> {
    let (verb, arg) = a.split_once('=').map_or((a, None), |(v, x)| (v, Some(x)));
    let named = |x: Option<&str>| x.map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).ok_or_else(|| format!("{verb} wants =<name>"));
    Ok(match verb {
        "open" => Intent::Open,
        "close" => Intent::Close,
        "save" => Intent::Save,
        "revert" => Intent::Revert,
        "discard" => Intent::Discard,
        "back" => Intent::Back,
        "name" => Intent::AskName,
        "pick" => Intent::Pick(named(arg)?),
        "duplicate" => Intent::Duplicate(named(arg)?),
        "tab" => {
            let want = named(arg)?;
            Intent::Tab(TABS.into_iter().find(|t| t.key() == want).ok_or_else(|| format!("no tab {want:?}"))?)
        }
        "set" => {
            let (key, value) = arg.and_then(|x| x.split_once('=')).ok_or("set wants =<key>=<value>")?;
            let (key, value) = (key.trim(), value.trim());
            let fits = if key == "curve" {
                PresetCurve::parse(value).is_ok()
            } else {
                draft::field_mut(&mut TonePreset::default_preset(), key).is_some() && value.parse::<f32>().is_ok_and(f32::is_finite)
            };
            if !fits {
                return Err(format!("no value {key}={value} in the editor"));
            }
            Intent::Set(key.into(), value.into())
        }
        "hour" => {
            let value = named(arg)?;
            if value.eq_ignore_ascii_case("reset") {
                Intent::ResetPreviewHour
            } else {
                let h = value
                    .parse::<f32>()
                    .ok()
                    .filter(|h| h.is_finite() && (0.0..=24.0).contains(h))
                    .ok_or_else(|| format!("bad hour {value:?} (expected 0..=24 or reset)"))?;
                Intent::PreviewHour { hour: h, log: true }
            }
        }
        other => return Err(format!("unknown action {other:?}")),
    })
}

pub(super) fn add(app: &mut App) {
    let Ok(v) = std::env::var(VAR) else { return };
    let (aid, bad) = parse(&v);
    for why in bad {
        warn!("{VAR}: {why}; ignored");
    }
    app.insert_resource(aid).add_systems(Update, run.before(super::toggle));
}

/// Hands the actions due to the editor.
fn run(time: nvf_play::pause::AidTime, mut aid: ResMut<EditorAid>, mut editor: ResMut<PresetEditor>) {
    let Some(now) = time.world_secs() else { return };
    if !aid.0.iter().any(|(t, _)| *t <= now) {
        return;
    }
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut aid.0).into_iter().partition(|(t, _)| *t <= now);
    aid.0 = rest;
    for (_, intent) in due {
        info!("test aid {VAR}: {intent:?}");
        editor.intents.push(intent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset_editor::Tab;
    use crate::tone_presets::TonePresets;
    use crate::tool_panel::ToolPanel;
    use nvf_play::bindings::Bindings;
    use nvf_play::live_tool::LiveTool;
    use nvf_play::PlayState;
    use std::time::Duration;

    /// The editor's frame with the aid's `run` before it, as `add` and the plugin lay them,
    /// on a clock the test moves ([`at`]). No env var: the actions come from `items`.
    fn aid_app(items: &str) -> App {
        let (aid, bad) = parse(items);
        assert!(bad.is_empty(), "{bad:?}");
        let mut app = App::new();
        app.insert_resource(Bindings::game_defaults())
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<PresetEditor>()
            .init_resource::<LiveTool>()
            .init_resource::<ToolPanel>()
            .init_resource::<Time>()
            .init_resource::<nvf_play::pause::PlayClock>()
            .insert_resource(TonePresets::default())
            .insert_resource(State::new(PlayState::Playing))
            .insert_resource(aid)
            .add_systems(PreUpdate, nvf_play::live_tool::settle)
            .add_systems(Update, (super::super::toggle, super::super::apply_intents.run_if(super::super::has_intents)).chain())
            .add_systems(Update, run.before(super::super::toggle));
        assert!(app.world_mut().resource_mut::<TonePresets>().pick(crate::tone_presets::MOJAVE_FILMIC_NAME));
        app
    }

    /// One frame with the aids' clock at `secs`.
    fn at(app: &mut App, secs: f32) {
        let now = app.world().resource::<Time>().elapsed();
        let to = Duration::from_secs_f32(secs);
        app.world_mut().resource_mut::<Time>().advance_by(to.saturating_sub(now));
        app.update();
    }

    /// Open flag, draft exposure (none without a draft), applied exposure, actions left.
    fn seen(app: &App) -> (bool, Option<f32>, f32, usize) {
        let p = app.world().resource::<TonePresets>();
        let left = app.world().resource::<EditorAid>().0.len() + app.world().resource::<PresetEditor>().intents.len();
        (app.world().resource::<PresetEditor>().open, p.draft.as_ref().map(|d| d.exposure), p.active_preset_ref().exposure, left)
    }

    fn saved_exposure(app: &App) -> f32 {
        let p = app.world().resource::<TonePresets>();
        p.base_preset_ref().exposure
    }

    // #7554 (BUG-0240 as reported: a Set queued behind Discard in one batch restores the
    // discarded draft). `apply_intents` takes the batch off the editor, and Discard's close
    // clears only the editor's queue; the loop stops at the first intent that finds the
    // editor closed, so the Set behind it is never applied.
    #[test]
    fn discard_then_set_at_one_timestamp_stays_discarded() {
        let mut app = aid_app("1:open, 2:set=exposure=1.5, 3:discard, 3:set=exposure=0.25");
        let base = saved_exposure(&app);
        at(&mut app, 1.0);
        at(&mut app, 2.0);
        assert_eq!(seen(&app), (true, Some(1.5), 1.5, 2), "open with a draft before the batch");
        at(&mut app, 3.0);
        assert_eq!(seen(&app), (false, None, base, 0), "right after the batch");
        assert!(!app.world().resource::<TonePresets>().is_dirty());
        at(&mut app, 3.1);
        assert_eq!(seen(&app), (false, None, base, 0), "the next tick");
        // A fresh session in the same game opens on the saved look.
        app.world_mut().resource_mut::<EditorAid>().0.extend([(4.0, Intent::Open)]);
        at(&mut app, 4.0);
        assert_eq!(seen(&app), (true, None, base, 0), "reopened: nothing came back");
    }

    /// The control: the same two actions the other way round, as the panel orders them (an
    /// edit, then Discard from the close's ask).
    #[test]
    fn set_then_discard_at_one_timestamp_is_discarded() {
        let mut app = aid_app("1:open, 3:set=exposure=0.25, 3:discard");
        let base = saved_exposure(&app);
        at(&mut app, 1.0);
        at(&mut app, 3.0);
        assert_eq!(seen(&app), (false, None, base, 0), "right after the batch");
        at(&mut app, 3.1);
        assert_eq!(seen(&app), (false, None, base, 0), "the next tick");
    }

    /// A separate fresh editor session: the same Set alone is applied, so the two tests
    /// above see the Set dropped, not a Set that never works.
    #[test]
    fn set_alone_in_a_fresh_session_lays_a_draft() {
        let mut app = aid_app("1:open, 3:set=exposure=0.25");
        at(&mut app, 1.0);
        at(&mut app, 3.0);
        assert_eq!(seen(&app), (true, Some(0.25), 0.25, 0), "right after the batch");
        at(&mut app, 3.1);
        assert_eq!(seen(&app), (true, Some(0.25), 0.25, 0), "the next tick");
    }

    #[test]
    fn aid_reads_actions() {
        let (aid, bad) = parse("10:open, 11:pick=Smoke Dusk,12:set=exposure=0.25,12.5:set=curve=agx,13:tab=grading,14:duplicate=My Look,14.5:name,15:save,15.2:hour=18.5,15.5:hour=reset,x:open,16:fly,17:set=nope=1,18:tab=sky,19:pick=,20:hour=25");
        assert_eq!(
            aid.0,
            vec![
                (10.0, Intent::Open),
                (11.0, Intent::Pick("Smoke Dusk".into())),
                (12.0, Intent::Set("exposure".into(), "0.25".into())),
                (12.5, Intent::Set("curve".into(), "agx".into())),
                (13.0, Intent::Tab(Tab::Grading)),
                (14.0, Intent::Duplicate("My Look".into())),
                (14.5, Intent::AskName),
                (15.0, Intent::Save),
                (15.2, Intent::PreviewHour { hour: 18.5, log: true }),
                (15.5, Intent::ResetPreviewHour),
            ]
        );
        assert_eq!(bad.len(), 6, "{bad:?}");
        for (b, named) in bad.iter().zip(["x:open", "16:fly", "17:set=nope=1", "18:tab=sky", "19:pick=", "20:hour=25"]) {
            assert!(b.contains(named), "{b}");
        }
    }

    #[test]
    fn parse_rejects_nonfinite_times_and_queues_only_finite_actions() {
        let (aid, bad) = parse("NaN:open, inf:save, -inf:revert, nope:close, 1.5:open");
        assert_eq!(aid.0, vec![(1.5, Intent::Open)]);
        assert_eq!(bad.len(), 4, "{bad:?}");
        for (diag, entry) in bad.iter().zip(["NaN:open", "inf:save", "-inf:revert", "nope:close"]) {
            assert!(diag.contains(entry) && diag.contains("bad seconds"), "{diag}");
        }

        // Verify runtime behavior: nothing fires at t=0 (-inf was rejected), and only 1.5:open fires once.
        let mut app = aid_app("");
        *app.world_mut().resource_mut::<EditorAid>() = aid;
        at(&mut app, 0.0);
        assert!(!app.world().resource::<PresetEditor>().open);
        assert_eq!(app.world().resource::<EditorAid>().0.len(), 1);

        at(&mut app, 1.5);
        assert!(app.world().resource::<PresetEditor>().open);
        assert!(app.world().resource::<EditorAid>().0.is_empty());
    }
}
