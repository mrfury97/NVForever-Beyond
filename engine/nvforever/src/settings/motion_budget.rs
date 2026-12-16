//! Player-owned limits of the code-mod motion tier (API 0.4) [design, after #7468]: its
//! time per frame, the instances a mod may split its calls over and the size of a mod's
//! cache folder. No guest setter; an absent mod host stays absent.
use super::*;
use nvf_play::codemod_p4a::{Phase4aBridge, DEFAULT_MOTION_WORKERS};

/// Frame time choices, milliseconds (both motion stages and all motion mods together).
const FRAME_MS: [u64; 5] = [2, 3, 4, 6, 8];
/// Motion instance choices (`fnv_codemod::MAX_MOTION_WORKERS` at most).
const WORKERS: [usize; 4] = [1, 2, 3, 4];
/// Cache per mod choices, MiB.
const CACHE_MIB: [u64; 5] = [128, 256, 512, 1024, 2048];
const MIB: u64 = 1024 * 1024;

#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
struct PlayerMotionBudget {
    frame_ms: u64,
    workers: usize,
    cache_mib: u64,
}

impl Default for PlayerMotionBudget {
    fn default() -> Self {
        Self {
            frame_ms: nvf_play::codemod_p2a::fnv_codemod::phase4a::DEFAULT_MOTION_BUDGET_MS,
            workers: DEFAULT_MOTION_WORKERS,
            cache_mib: nvf_play::codemod_p2a::fnv_codemod::mod_cache::MAX_CACHE_TOTAL_BYTES / MIB,
        }
    }
}

/// Gives the bridge the player's limits, when there is one.
fn apply(w: &World) {
    let b = *w.resource::<PlayerMotionBudget>();
    if let Some(bridge) = w.get_resource::<Phase4aBridge>() {
        bridge.set_budget(std::time::Duration::from_millis(b.frame_ms));
        bridge.set_motion_workers(b.workers);
        bridge.set_cache_most(b.cache_mib * MIB);
    }
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<PlayerMotionBudget>();
    macro_rules! row {
        ($field:ident, $choices:expr, $key:literal, $label:literal, $note:literal) => {{
            fn chosen(w: &World) -> String {
                w.resource::<PlayerMotionBudget>().$field.to_string()
            }
            fn pick(w: &mut World, text: &str) -> bool {
                let Some(&value) = $choices.iter().find(|v| v.to_string() == text.trim()) else {
                    return false;
                };
                w.resource_mut::<PlayerMotionBudget>().$field = value;
                apply(w);
                true
            }
            add_choice_list(
                app,
                Setting { key: $key, group: "Code Mods", label: $label, note: $note, switches: "", get: |_| false, set: |_, _| {}, slider: None },
                ChoiceList { names: |_| $choices.iter().map(|v| v.to_string()).collect(), chosen, pick, save: chosen, load: pick, ask_keep: false },
            );
        }};
    }
    row!(frame_ms, FRAME_MS, "codemod-motion-frame-ms", "Frame time (ms)", "Most time per frame for all motion mods together. Past it, actors fall back to the game's own animation that frame. Higher can lower frame rates.");
    row!(workers, WORKERS, "codemod-motion-instances", "Motion instances", "Most copies a motion mod that asks for them runs, to pose many actors at once on more cores. Applies to mods loaded after the change.");
    row!(cache_mib, CACHE_MIB, "codemod-motion-cache-mb", "Cache per mod (MiB)", "Most disk space each motion mod's cache folder may use for data it builds once and keeps. Applies to new cache writes.");
    apply(app.world());
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::settings::{apply_stored, pick, Settings, SettingsFile};

    #[test]
    fn motion_limits_reach_the_bridge_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("NVForever.ini");
        let start = || {
            let mut app = App::new();
            app.init_resource::<Phase4aBridge>().insert_resource(SettingsFile(Some(path.clone())));
            register(&mut app);
            apply_stored(app.world_mut());
            app
        };
        let mut app = start();
        let w = app.world_mut();
        let bridge = w.resource::<Phase4aBridge>().clone();
        assert_eq!(bridge.budget(), std::time::Duration::from_millis(4));
        assert_eq!(bridge.motion_workers(), DEFAULT_MOTION_WORKERS);
        let mut set = |key: &str, value: &str| {
            let row = w.resource::<Settings>().list().iter().position(|s| s.key == key).unwrap();
            pick(w, row, value)
        };
        assert!(!set("codemod-motion-frame-ms", "5"), "not a choice");
        assert!(!set("codemod-motion-instances", "9"));
        assert!(set("codemod-motion-frame-ms", "8"));
        assert!(set("codemod-motion-instances", "1"));
        assert!(set("codemod-motion-cache-mb", "128"));
        assert_eq!(bridge.budget(), std::time::Duration::from_millis(8));
        assert_eq!(bridge.motion_workers(), 1);
        assert_eq!(bridge.cache_most(), 128 * MIB);
        let restarted = start();
        let bridge = restarted.world().resource::<Phase4aBridge>();
        assert_eq!((bridge.budget(), bridge.motion_workers()), (std::time::Duration::from_millis(8), 1));
        assert_eq!(bridge.cache_most(), 128 * MIB);
    }
}
