//! Player-owned registration limits [design, #7469]. An absent mod host stays absent.
use super::*;
use nvf_play::codemod_p2a::fnv_codemod::phase3c::{ShaderBudget, ShaderLimit};
use nvf_play::codemod_p3c::Phase3cBridge;

#[derive(Resource, Default)]
struct PlayerBudget(ShaderBudget);

pub(super) fn register(app: &mut App) {
    app.init_resource::<PlayerBudget>();
    macro_rules! row {
        ($kind:ident, $key:literal, $label:literal, $note:literal) => {{
            const LIMIT: ShaderLimit = ShaderLimit::$kind;
            fn chosen(w: &World) -> String {
                w.resource::<PlayerBudget>().0.value(LIMIT).to_string()
            }
            fn pick(w: &mut World, text: &str) -> bool {
                let Ok(value) = text.trim().parse::<usize>() else {
                    return false;
                };
                let mut budget = w.resource::<PlayerBudget>().0;
                if !budget.set(LIMIT, value) {
                    return false;
                }
                w.resource_mut::<PlayerBudget>().0 = budget;
                if let Some(bridge) = w.get_resource::<Phase3cBridge>() {
                    bridge.set_shader_budget(budget);
                }
                true
            }
            add_choice_list(
                app,
                Setting {
                    key: $key,
                    group: "Code Mods",
                    label: $label,
                    note: $note,
                    switches: "",
                    get: |_| false,
                    set: |_, _| {},
                    slider: None,
                },
                ChoiceList {
                    names: |_| LIMIT.choices().into_iter().map(|n| n.to_string()).collect(),
                    chosen,
                    pick,
                    save: chosen,
                    load: pick,
                    ask_keep: false,
                },
            );
        }};
    }
    row!(Trips, "codemod-shader-max-loops", "Loop iterations", "Maximum iterations of a proven bounded loop. Unbounded loops remain unavailable. Applies to new shaders. Higher limits can lower frame rates.");
    row!(Textures, "codemod-shader-max-textures", "Texture operations", "Maximum texture operations per fragment, including calls and repeated samples. Applies to new shaders. Higher limits can lower frame rates.");
    row!(Statements, "codemod-shader-max-statements", "Dynamic statements", "Maximum statements per fragment, including repeated work in loops and calls. Applies to new shaders. Higher limits can lower frame rates.");
    row!(Expressions, "codemod-shader-max-expressions", "Dynamic expressions", "Maximum expressions per fragment, including repeated work in loops and calls. Applies to new shaders. Higher limits can lower frame rates.");
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::phase3c::Phase3cHost;
    use nvf_play::settings::{apply_stored, pick, Settings, SettingsFile};
    #[test]
    fn shader_controls_round_trip_without_granting_or_changing_asset_presets() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("NVForever.ini");
        let start = || {
            let mut app = App::new();
            app.init_resource::<Phase3cBridge>()
                .insert_resource(SettingsFile(Some(path.clone())));
            crate::codemod_gltf::budget::register(&mut app);
            register(&mut app);
            apply_stored(app.world_mut());
            app
        };
        let mut app = start();
        let w = app.world_mut();
        let bridge = w.resource::<Phase3cBridge>().clone();
        let values = |b: ShaderBudget| {
            [
                ShaderLimit::Trips,
                ShaderLimit::Textures,
                ShaderLimit::Statements,
                ShaderLimit::Expressions,
            ]
            .map(|l| b.value(l))
        };
        assert_eq!(values(bridge.shader_budget()), [64, 64, 1024, 2048]);
        let mut set = |key: &str, value: &str| {
            let row = w
                .resource::<Settings>()
                .list()
                .iter()
                .position(|s| s.key == key)
                .unwrap();
            pick(w, row, value)
        };
        assert!(!set("codemod-shader-max-loops", "257"));
        assert!(set("codemod-shader-max-loops", "16"));
        assert!(set("codemod-shader-max-textures", "256"));
        assert!(set("codemod-shader-max-statements", "512"));
        assert!(set("codemod-shader-max-expressions", "8192"));
        assert!(set("codemod-asset-budget", "Total Conversion"));
        let expected = [16, 256, 512, 8192];
        assert_eq!(values(bridge.shader_budget()), expected);
        let restarted = start();
        assert_eq!(
            values(
                restarted
                    .world()
                    .resource::<Phase3cBridge>()
                    .shader_budget()
            ),
            expected
        );
    }
}
