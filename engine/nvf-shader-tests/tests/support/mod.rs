//! Shared by the shader compile checks: production WESL composed through Bevy's shader
//! cache, then parsed and validated with the Naga version the renderer uses. No render
//! device is created.

// Each test crate uses its own part of this module.
#![allow(dead_code)]

use bevy_asset::{AssetId, Assets};
use bevy_shader::{Shader, ShaderCache, ShaderCacheSource, ShaderDefVal};
use std::{collections::HashMap, fs, path::Path, sync::Arc};

#[path = "../../../nvforever/src/lights/display_shader.rs"]
pub mod production_display_shader;

#[path = "../../../nvforever/src/ssao_lighting/hook.rs"]
pub mod production_ambient_occlusion_hook;

#[path = "../../../nvforever/src/bend_shadows/hook.rs"]
pub mod production_bend_shadows_hook;

#[path = "../../../nvforever/src/gi/hook.rs"]
pub mod production_gi_hook;

#[path = "../../../nvforever/src/sss/hook.rs"]
pub mod production_sss_hook;

#[path = "../../../nvforever/src/lights/reflection_gate.rs"]
pub mod production_reflection_gate;

#[path = "../../../nvforever/src/rtgi_volume/hook.rs"]
pub mod production_rtgi_hook;

#[path = "../../../nvforever/src/rt_shadows/hook.rs"]
pub mod production_rt_shadows_hook;
#[path = "../../../nvforever/src/physical_aerial_hook.rs"]
pub mod production_physical_aerial_hook;

pub struct Compiled {
    pub module: naga::Module,
    pub info: naga::valid::ModuleInfo,
    /// The WGSL that WESL composed (what Naga parsed).
    pub wgsl: String,
}

pub struct Compiler {
    cache: ShaderCache<Compiled, naga::valid::Capabilities>,
    shaders: HashMap<String, AssetId<Shader>>,
    assets: Assets<Shader>,
    /// `pbr_functions` also takes the ambient occlusion's hook (nvforever ssao_lighting.rs),
    /// as lights.rs makes it in the game after the display-value patch.
    ambient_occlusion_hook: bool,
    /// `pbr_functions` also takes the reflection gate (nvforever lights/reflection_gate.rs)
    /// after the ambient occlusion's hook, as lights.rs makes it in the game; with the
    /// physical patches, the reflection pairing in its place.
    reflection_gate: bool,
    /// `pbr_functions` also takes the RT lamp shadows' hook (nvforever rt_shadows/hook.rs) after
    /// the ambient occlusion's and before the gate, as lights.rs makes it in a run with their
    /// aid's hard arm.
    rt_shadows_hook: bool,
    /// `pbr_lighting` and `pbr_functions` take the physical PBR patches (the Physical lighting row).
    physical_pbr: bool,
    /// Install subsurface scattering before the physical bounce hook, as in lights.rs.
    sss: bool,
    /// `pbr_functions` also takes the Bend screen-space shadows hook (nvforever bend_shadows.rs).
    bend_shadows: bool,
    /// `pbr_functions` also takes the Two-Level GI-1.0 hook (nvforever gi.rs).
    gi: bool,
}

impl Compiler {
    /// `remove_invariance` restores the unannotated producer in memory. This runs
    /// through WESL and Naga too; it is not a source-text assertion.
    pub fn new(remove_invariance: &[&str]) -> Self {
        Self::build(remove_invariance, false, false, false, false, false, false)
    }

    /// The production sources with the ambient occlusion's hook in `pbr_functions` as well,
    /// and nvf_assets' shaders (the NIF material) registered.
    pub fn with_ambient_occlusion_hook() -> Self {
        Self::build(&[], true, false, false, false, false, false)
    }

    /// As [`Self::with_ambient_occlusion_hook`], with the reflection gate after the hook.
    pub fn with_reflection_gate() -> Self {
        Self::build(&[], true, true, false, false, false, false)
    }

    /// The production sources with the physical PBR patches (`Fd_OrenNayar`, full
    /// Cook-Torrance Fresnel, linear diffuse/ambient), the ambient occlusion's hook for them
    /// (#3828's split part 2) and the bounce light's physical hook after them, as nvforever
    /// lights.rs makes it in every Physical lighting run (its lines act only under
    /// `NVF_RTGI_VOLUME`).
    pub fn with_physical_pbr() -> Self {
        Self::build(&[], true, false, true, false, false, false)
    }

    /// The physical PBR patches with the bounce light's physical hook and the reflection pairing
    /// after them (Physical lighting in a run whose world camera gets the reflection cube,
    /// nvforever lights.rs `pairing`; #5367).
    pub fn with_physical_pbr_and_pairing() -> Self {
        Self::build(&[], true, true, true, false, false, false)
    }

    /// [`Self::with_physical_pbr`]: the physical hook is in every Physical lighting run.
    pub fn with_physical_pbr_and_rtgi() -> Self {
        Self::with_physical_pbr()
    }

    /// [`Self::with_physical_pbr_and_pairing`]: the physical hook is in every Physical lighting
    /// run with the pairing too (no gate goes into the physical loop, #5367).
    pub fn with_physical_pbr_pairing_and_rtgi() -> Self {
        Self::with_physical_pbr_and_pairing()
    }

    /// As [`Self::with_reflection_gate`], with the RT lamp shadows' hook before the gate (not
    /// under Physical lighting, where lights.rs installs neither the display-value RTGI hook nor the RT hook).
    pub fn with_rt_shadows_hook() -> Self {
        Self::build_with(&[], true, true, false, true, false)
    }

    /// The production sources with the subsurface scattering hook (nvforever sss.rs), on
    /// the display-value or the physical light loop.
    pub fn with_sss(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, true, false, false)
    }

    /// The production sources with the Bend screen-space shadows hook (nvforever
    /// bend_shadows.rs), on either the display-value or the physical light loop.
    pub fn with_bend_shadows(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, false, true, false)
    }

    /// The production sources with both Bend SSS and Two-Level GI-1.0 hooks in `pbr_functions`.
    pub fn with_gi(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, false, true, true)
    }

    /// The full production hook stack: AO + Bend SSS + Two-Level GI-1.0 + SSS.
    pub fn with_all_hooks(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, true, true, true)
    }

    /// The full production hook stack with bindless texture array capabilities enabled
    /// (for shaders using `enable wgpu_binding_array;` and non-uniform indexing).
    pub fn with_all_hooks_bindless(physical_pbr: bool, reflection_gate: bool) -> Self {
        Self::build_with_caps(
            &[],
            true,
            reflection_gate,
            physical_pbr,
            true,
            true,
            true,
            naga::valid::Capabilities::default()
                | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        )
    }

    fn build(
        remove_invariance: &[&str],
        ambient_occlusion_hook: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        sss: bool,
        bend_shadows: bool,
        gi: bool,
    ) -> Self {
        Self::build_with_caps(
            remove_invariance,
            ambient_occlusion_hook,
            reflection_gate,
            physical_pbr,
            sss,
            bend_shadows,
            gi,
            naga::valid::Capabilities::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_with_caps(
        remove_invariance: &[&str],
        ambient_occlusion_hook: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        sss: bool,
        bend_shadows: bool,
        gi: bool,
        caps: naga::valid::Capabilities,
    ) -> Self {
        Self::build_full(remove_invariance, ambient_occlusion_hook, reflection_gate, physical_pbr, false, sss, bend_shadows, gi, caps)
    }

    fn build_with(
        remove_invariance: &[&str],
        ambient_occlusion_hook: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        rt_shadows_hook: bool,
        sss: bool,
    ) -> Self {
        Self::build_full(
            remove_invariance,
            ambient_occlusion_hook,
            reflection_gate,
            physical_pbr,
            rt_shadows_hook,
            sss,
            false,
            false,
            naga::valid::Capabilities::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_full(
        remove_invariance: &[&str],
        ambient_occlusion_hook: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        rt_shadows_hook: bool,
        sss: bool,
        bend_shadows: bool,
        gi: bool,
        caps: naga::valid::Capabilities,
    ) -> Self {
        let mut compiler = Self {
            cache: ShaderCache::new(caps, |&caps, source, _| {
                let ShaderCacheSource::Wgsl(wgsl) = source else {
                    panic!("WESL must compose to WGSL");
                };
                let module = naga::front::wgsl::parse_str(&wgsl)
                    .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&wgsl)));
                // A shader that enables ray queries (nvforever's RT effects) is validated as on
                // a device that has them as well: the caller's capabilities with RAY_QUERY added.
                let capabilities = if wgsl.contains("enable wgpu_ray_query") {
                    caps | naga::valid::Capabilities::RAY_QUERY
                } else {
                    caps
                };
                let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
                    .validate(&module)
                    .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&wgsl)));
                Ok(Compiled { module, info, wgsl: wgsl.to_string() })
            }),
            shaders: HashMap::new(),
            assets: Assets::default(),
            ambient_occlusion_hook,
            reflection_gate,
            rt_shadows_hook,
            physical_pbr,
            sss,
            bend_shadows,
            gi,
        };
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut packages = vec![
            ("bevy_pbr", "vendor/bevy_pbr/src"),
            ("bevy_render", "vendor/bevy_render/src"),
            ("nvforever", "nvforever/src"),
        ];
        if ambient_occlusion_hook || physical_pbr {
            packages.push(("nvf_assets", "nvf-assets/src"));
        }
        let all_assets = packages.iter().any(|(package, _)| *package == "nvf_assets");
        for (package, directory) in packages {
            let root = engine.join(directory);
            compiler.register_directory(package, &root, &root, remove_invariance);
        }
        // The shared tonemapper input, which nvforever's sky and clouds import whatever else
        // of nvf_assets a test leaves out.
        if !all_assets {
            let path = engine.join("nvf-assets/src/tone_input.wesl");
            compiler.register("nvf_assets/tone_input.wesl", fs::read_to_string(path).expect("tone_input.wesl"));
        }
        compiler
    }

    fn register_directory(
        &mut self,
        package: &str,
        root: &Path,
        directory: &Path,
        remove: &[&str],
    ) {
        let mut paths: Vec<_> = fs::read_dir(directory)
            .expect("production shader directory")
            .map(|entry| entry.expect("shader directory entry").path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                self.register_directory(package, root, &path, remove);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "wesl")
            {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                let name = format!("{package}/{relative}");
                let mut source = fs::read_to_string(&path).expect("production WESL source");
                // LightsPlugin patches pbr_lighting for either look (lights.rs `patch_attenuation`):
                // the display sum's pbr_functions calls into it (`nvf_flashlight_near`, #5647).
                if name == "bevy_pbr/render/pbr_lighting.wesl" {
                    source = production_display_shader::lighting_patched(&source, self.physical_pbr)
                        .expect("production lighting patch anchors match the selected shader");
                }
                if name == "bevy_pbr/render/pbr_functions.wesl" {
                    if self.physical_pbr {
                        source = production_display_shader::physical_patched(
                            &production_display_shader::unix_lines(&source),
                        )
                        .expect("production physical PBR patch anchors match the selected shader");
                        if self.ambient_occlusion_hook {
                            source = production_ambient_occlusion_hook::physical_hook_patched(&source)
                                .expect("the physical ambient occlusion hook's anchors match the selected shader");
                        }
                        source = production_physical_aerial_hook::aerial_lut_patched_standalone(&source)
                            .expect("the physical aerial LUT hook's anchors match the selected shader");
                    } else {
                        // LightsPlugin prepares this actual module before grass uses it.
                        source = production_display_shader::display_patched(
                            &production_display_shader::unix_lines(&source),
                        )
                        .expect("production display-lighting patch anchors match the selected shader");
                        if self.ambient_occlusion_hook {
                            source = production_ambient_occlusion_hook::hook_patched(&source)
                                .expect("the ambient occlusion hook's anchors match the selected shader");
                        }
                    }
                    if self.bend_shadows {
                        source = production_bend_shadows_hook::hook_patched(&source, self.physical_pbr)
                            .expect("the Bend screen-space shadows hook's anchors match the selected shader");
                    }
                    if self.gi {
                        source = production_gi_hook::hook_patched(&source, self.physical_pbr)
                            .expect("the Two-Level GI-1.0 hook's anchors match the selected shader");
                    }
                    if self.sss {
                        source = production_sss_hook::hook_patched(&source, self.physical_pbr)
                            .expect("the subsurface scattering hook's anchors match the selected shader");
                    }
                    if self.physical_pbr {
                        source = production_rtgi_hook::physical_hook_patched(&source)
                            .expect("the physical RTGI volume hook's anchors match the selected shader");
                    } else if self.rt_shadows_hook {
                        source = production_rtgi_hook::hook_patched(&source)
                            .expect("the RTGI volume hook precedes RT shadows in the game");
                        source = production_rt_shadows_hook::hook_patched(&source)
                            .expect("the RT lamp shadows hook's anchors match the selected shader");
                    }
                    if self.reflection_gate && self.physical_pbr {
                        source = production_reflection_gate::physical_pair_patched(&source)
                            .expect("the reflection pairing's anchor matches the selected shader");
                    } else if self.reflection_gate {
                        source = production_reflection_gate::gate_patched(&source)
                            .expect("the reflection gate's anchors match the selected shader");
                    }
                }
                if remove.contains(&name.as_str()) {
                    source = source.replace("@invariant ", "");
                }
                self.register(&name, source);
            }
        }
    }

    pub fn register(&mut self, name: &str, source: String) {
        let shader = Shader::from_wesl(source, format!("embedded://{name}"));
        let id = self.assets.add(shader.clone()).id();
        self.cache.set_shader(id, shader);
        self.shaders.insert(name.to_owned(), id);
    }

    pub fn compile(&mut self, name: &str, extra: &[&'static str]) -> Arc<Compiled> {
        self.compile_with_vals(name, extra, &[])
    }

    #[allow(dead_code)]
    pub fn compile_with_vals(&mut self, name: &str, extra: &[&'static str], vals: &[ShaderDefVal]) -> Arc<Compiled> {
        // Representative storage-buffer mesh view; constants are the renderer's
        // specialization inputs, not substitute shader declarations.
        let prepass =
            name == "bevy_pbr/prepass/prepass.wesl" || extra.contains(&"PREPASS_PIPELINE");
        let normal_attributes = !prepass || extra.contains(&"NORMAL_PREPASS_OR_DEFERRED_PREPASS");
        let mut definitions: Vec<ShaderDefVal> = [
            "VERTEX_POSITIONS",
            "VERTEX_UVS",
            "VERTEX_UVS_A",
            "VERTEX_UVS_B",
            "VERTEX_COLORS",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
            "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_3",
            "AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_6",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        if prepass && !extra.contains(&"PREPASS_PIPELINE") {
            definitions.push("PREPASS_PIPELINE".into());
        }
        if normal_attributes {
            definitions.extend(
                ["VERTEX_NORMALS", "VERTEX_TANGENTS"]
                    .into_iter()
                    .map(ShaderDefVal::from),
            );
        }
        definitions.extend(
            extra
                .iter()
                .copied()
                .filter(|feature| {
                    normal_attributes
                        || !matches!(
                            *feature,
                            "VERTEX_NORMALS_COMPRESSED" | "VERTEX_TANGENTS_COMPRESSED"
                        )
                })
                .map(ShaderDefVal::from),
        );
        definitions.extend([
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 3),
            ShaderDefVal::UInt("MAX_CASCADES_PER_LIGHT".into(), 4),
            ShaderDefVal::UInt("MAX_DIRECTIONAL_LIGHTS".into(), 10),
            ShaderDefVal::UInt("MAX_RECT_LIGHTS".into(), 1),
        ]);
        definitions.extend(vals.iter().cloned());
        self.cache
            .get(0, *self.shaders.get(name).unwrap_or_else(|| panic!("{name}: no such shader registered")), &definitions)
            .unwrap_or_else(|error| panic!("{name}, {extra:?}: {error}"))
    }
}

