//! Player-owned per-import limits [design, #7445]. No guest setters or process globals.
use super::*;
use nvf_play::settings::{
    add_choice_list, add_setting, choice_index, choice_part, ChoiceList, Setting, Slider,
};

const MIB: usize = 1024 * 1024;
const PRESETS: [&str; 4] = ["Standard", "High", "Total Conversion", "Custom"];
const SIDES: [&str; 5] = ["512", "1024", "2048", "4096", "8192"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub file_bytes: usize,
    pub buffers: usize,
    pub texture_bytes: usize,
    pub textures: usize,
    pub side: u32,
    pub nodes: usize,
    pub vertices: usize,
    pub keyframes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file_bytes: MAX_GLTF_FILE_BYTES,
            buffers: MAX_GLTF_BUFFERS,
            texture_bytes: MAX_GLTF_TOTAL_TEXTURE_BYTES,
            textures: MAX_GLTF_TEXTURES,
            side: MAX_GLTF_TEXTURE_DIM,
            nodes: MAX_GLTF_NODES,
            vertices: MAX_GLTF_VERTICES,
            keyframes: MAX_GLTF_KEYFRAMES,
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct AssetBudget {
    legacy: bool,
    preset: usize,
    custom: Limits,
}

impl AssetBudget {
    pub(crate) fn effective(&self) -> CodeModAssetBudget {
        let limits = self.limits();
        let mut out = match self.preset {
            1 => CodeModAssetBudget::high(),
            2 | 3 => CodeModAssetBudget::total_conversion(),
            _ => CodeModAssetBudget::standard(),
        };
        out.preset = CodeModAssetBudgetPreset::from_index(self.preset);
        out.legacy_gltf_import = self.legacy;
        out.max_file_bytes = limits.file_bytes;
        out.max_total_buffer_bytes = limits.file_bytes;
        out.max_buffers = limits.buffers;
        out.max_total_texture_bytes = limits.texture_bytes;
        out.max_textures = limits.textures;
        out.max_texture_dim = limits.side;
        out.max_nodes = limits.nodes;
        out.max_primitives = limits.nodes;
        out.max_vertices = limits.vertices;
        out.max_indices = limits.vertices * 3;
        out.max_keyframes = limits.keyframes;
        out
    }

    pub(super) fn limits(&self) -> Limits {
        match self.preset {
            1 => Limits {
                file_bytes: 64 * MIB,
                buffers: 256,
                texture_bytes: 256 * MIB,
                textures: 128,
                side: 4096,
                nodes: 1024,
                vertices: 1_000_000,
                keyframes: 65_536,
            },
            2 => Limits {
                file_bytes: 256 * MIB,
                buffers: 512,
                texture_bytes: 1024 * MIB,
                textures: 512,
                side: 4096,
                nodes: 4096,
                vertices: 4_000_000,
                keyframes: 262_144,
            },
            3 => Limits {
                buffers: 512,
                ..self.custom
            },
            _ => Limits::default(),
        }
    }
}

fn preset(w: &World) -> String {
    PRESETS[w.resource::<AssetBudget>().preset].into()
}
fn set_preset(w: &mut World, s: &str) -> bool {
    let Some(i) = PRESETS
        .iter()
        .position(|p| p.eq_ignore_ascii_case(s.trim()))
    else {
        return false;
    };
    w.resource_mut::<AssetBudget>().preset = i;
    true
}
fn side(w: &World) -> String {
    w.resource::<AssetBudget>().custom.side.to_string()
}
fn set_side(w: &mut World, s: &str) -> bool {
    let Some(value) = SIDES.iter().find(|&&v| v == s.trim()) else {
        return false;
    };
    w.resource_mut::<AssetBudget>().custom.side = value.parse().unwrap();
    true
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<AssetBudget>();
    const GROUP: &str = "Code Mods";
    add_setting(app, Setting {
        key: "codemod-legacy-gltf-import", group: GROUP, label: "Legacy glTF import",
        note: "Use base colour only and skip mipmaps for newly imported Code Mod models.",
        switches: "", get: |w| w.resource::<AssetBudget>().legacy,
        set: |w, value| w.resource_mut::<AssetBudget>().legacy = value, slider: None,
    });
    add_choice_list(app, Setting { key:"codemod-asset-budget",group:GROUP,label:"Preset",note:"Limits each new model import. Larger budgets can increase memory use and loading time. Changes do not reload existing models.",switches:"",get:|_|false,set:|_,_|{},slider:None },ChoiceList {names:|_|PRESETS.into_iter().map(String::from).collect(),chosen:preset,save:preset,pick:set_preset,load:set_preset,ask_keep:false});
    add_choice_list(
        app,
        Setting {
            key: "codemod-gltf-max-texture-dim",
            group: GROUP,
            label: "Texture side",
            note: "Maximum width or height of a texture in pixels.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList {
            names: |_| SIDES.into_iter().map(String::from).collect(),
            chosen: side,
            save: side,
            pick: set_side,
            load: set_side,
            ask_keep: false,
        },
    );
    // The registry stores a normalized slider; both menus use the same discrete steps.
    macro_rules! limit {
        ($field:ident,$step:expr,$count:expr,$unit:expr,$key:literal,$label:literal,$note:literal,$show:expr) => {{
            const STEP: usize = $step;
            const COUNT: usize = $count;
            let slider = Slider::choice(
                COUNT,
                |w| choice_part(w.resource::<AssetBudget>().custom.$field / STEP - 1, COUNT),
                |w, v| {
                    w.resource_mut::<AssetBudget>().custom.$field =
                        (choice_index(v, COUNT) + 1) * STEP
                },
                |v| format!("{}{}", (choice_index(v, COUNT) + 1) * STEP / $unit, $show),
            );
            add_setting(app, Setting::slider($key, GROUP, $label, $note, slider));
        }};
    }
    limit!(
        file_bytes,
        16 * MIB,
        32,
        MIB,
        "codemod-gltf-max-file-mb",
        "File and buffer size",
        "Maximum size of each file and of all geometry buffers together, from 16 to 512 MiB.",
        " MiB"
    );
    limit!(
        texture_bytes,
        64 * MIB,
        32,
        MIB,
        "codemod-gltf-max-texture-mb",
        "Decoded textures",
        "Maximum total size of unique decoded images per model, from 64 to 2048 MiB.",
        " MiB"
    );
    limit!(
        textures,
        32,
        32,
        1,
        "codemod-gltf-max-textures",
        "Texture count",
        "Maximum number of textures and images per model, from 32 to 1024 each.",
        ""
    );
    limit!(
        nodes,
        256,
        32,
        1,
        "codemod-gltf-max-nodes",
        "Nodes and primitives",
        "Maximum nodes and maximum triangle primitives per model, from 256 to 8192 each.",
        ""
    );
    limit!(vertices,200_000,40,1,"codemod-gltf-max-vertices","Vertices","Maximum vertices per model, from 200,000 to 8 million. The index limit is three times this value.","");
    limit!(
        keyframes, 16_384, 32, 1, "codemod-gltf-max-keyframes", "Animation keyframes",
        "Maximum total keyframes across all clips and channels of a model, from 16,384 to 524,288.", ""
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::settings::{apply_stored, pick, set_slider, Settings, SettingsFile};
    #[test]
    fn custom_limits_survive_preset_changes_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("NVForever.ini");
        std::fs::write(&path,"[Settings]\ncodemod-asset-budget=invalid\ncodemod-gltf-max-texture-dim=99999\ncodemod-gltf-max-file-mb=NaN\n").unwrap();
        let start = || {
            let mut app = App::new();
            register(&mut app);
            app.insert_resource(SettingsFile(Some(path.clone())));
            apply_stored(app.world_mut());
            app
        };
        let mut app = start();
        let w = app.world_mut();
        let row = |k: &str| {
            w.resource::<Settings>()
                .list()
                .iter()
                .position(|r| r.key == k)
                .unwrap()
        };
        let preset = row("codemod-asset-budget");
        let side = row("codemod-gltf-max-texture-dim");
        let vertices = row("codemod-gltf-max-vertices");
        let keyframes = row("codemod-gltf-max-keyframes");
        assert_eq!(w.resource::<AssetBudget>().limits(), Limits::default());
        assert!(!pick(w, side, "8192"));
        assert!(pick(w, preset, "Custom"));
        assert!(pick(w, side, "8192"));
        assert_eq!(set_slider(w, vertices, 1.0), Some(1.0));
        assert_eq!(set_slider(w, keyframes, 1.0), Some(1.0));
        assert!(pick(w, preset, "Total Conversion"));
        let mut restarted = start();
        let w = restarted.world_mut();
        assert_eq!(w.resource::<AssetBudget>().limits().vertices, 4_000_000);
        assert_eq!(w.resource::<AssetBudget>().limits().keyframes, 262_144);
        assert!(pick(w, preset, "Custom"));
        assert_eq!(w.resource::<AssetBudget>().effective().max_keyframes, 524_288);
        let limits = w.resource::<AssetBudget>().limits();
        assert_eq!(limits.keyframes, 524_288);
        assert_eq!(
            (limits.side, limits.vertices, limits.file_bytes),
            (8192, 8_000_000, 16 * MIB)
        );
    }
}
