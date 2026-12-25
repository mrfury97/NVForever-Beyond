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

#[path = "../../../nvforever/src/lights/hook_resolve.rs"]
pub mod production_hook_resolve;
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
    /// With the physical PBR patches: the reflection pairing (`NVF_LIGHTS_PAIRING`). The
    /// display-value sum has its reflection gate in every run.
    reflection_gate: bool,
    /// The RT lamp shadows' hook (`NVF_LIGHTS_RT_SHADOWS`), as in a run with their aid's hard
    /// arm (display-value lighting only).
    rt_shadows_hook: bool,
    /// `pbr_lighting` takes the physical PBR patches and `pbr_functions` the physical light
    /// loop (`NVF_LIGHTS_PHYSICAL`; the Physical lighting row), else the display-value sum
    /// (`NVF_LIGHTS_DISPLAY`).
    physical_pbr: bool,
    /// Subsurface scattering's hook (`NVF_LIGHTS_SSS`).
    sss: bool,
    /// Sources registered in place of a production file's (by its registered name), for a test
    /// that proves a composition never reads that file.
    overrides: HashMap<String, String>,
}

// The builders below are named for the hooks lights.rs once patched in one by one. The hooks
// are in the vendored `pbr_functions.wesl` now (#6219), each acting under its own defs: every
// display-value run has the ambient occlusion's hook and the reflection gate, so those
// builders differ only in also registering nvf_assets' shaders (`all_assets`).
impl Compiler {
    /// The display-value run. `remove_invariance` restores the unannotated producer in
    /// memory. This runs through WESL and Naga too; it is not a source-text assertion.
    pub fn new(remove_invariance: &[&str]) -> Self {
        Self::build(remove_invariance, false, false, false, false, false)
    }

    /// The display-value run with nvf_assets' shaders (the NIF material) registered.
    pub fn with_ambient_occlusion_hook() -> Self {
        Self::build(&[], true, false, false, false, false)
    }

    /// As [`Self::with_ambient_occlusion_hook`] (Display lighting), with `source` registered in
    /// place of the production file `name` (e.g. `nvforever/physical_aerial.wesl`).
    pub fn with_ambient_occlusion_hook_and_source(name: &str, source: &str) -> Self {
        Self::build_with_overrides(&[], true, false, false, false, false, &[(name, source)])
    }

    /// As [`Self::with_ambient_occlusion_hook`] (the reflection gate is in every display-value
    /// run).
    pub fn with_reflection_gate() -> Self {
        Self::build(&[], true, true, false, false, false)
    }

    /// The production sources with the physical PBR patches (`Fd_OrenNayar`, full
    /// Cook-Torrance Fresnel, linear diffuse/ambient), the ambient occlusion's hook for them
    /// (#3828's split part 2) and the bounce light's physical hook after them, as nvforever
    /// lights.rs makes it in every Physical lighting run (its lines act only under
    /// `NVF_RTGI_VOLUME`).
    pub fn with_physical_pbr() -> Self {
        Self::build(&[], true, false, true, false, false)
    }

    /// The physical PBR patches with the bounce light's physical hook and the reflection pairing
    /// after them (Physical lighting in a run whose world camera gets the reflection cube,
    /// nvforever lights.rs `pairing`; #5367).
    pub fn with_physical_pbr_and_pairing() -> Self {
        Self::build(&[], true, true, true, false, false)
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
        Self::build(&[], true, false, physical_pbr, true, false)
    }

    /// The production sources with the Bend screen-space shadows hook (nvforever
    /// bend_shadows.rs), on either the display-value or the physical light loop.
    pub fn with_bend_shadows(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, false, true)
    }

    /// The full production hook stack: AO + Bend SSS + SSS.
    pub fn with_all_hooks(physical_pbr: bool) -> Self {
        Self::build(&[], true, false, physical_pbr, true, true)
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
            naga::valid::Capabilities::default()
                | naga::valid::Capabilities::SHADER_FLOAT16_IN_FLOAT32
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        )
    }

    /// Any run lights.rs can make (#6219): Physical lighting or the display-value sum, with or
    /// without subsurface scattering, the RT lamp shadows' hard arm (display-value only) and the
    /// reflection pairing (physical only).
    pub fn for_run(physical_pbr: bool, sss: bool, rt_shadows_hook: bool, pairing: bool) -> Self {
        Self::build_with(&[], true, pairing, physical_pbr, rt_shadows_hook, sss)
    }

    fn build(
        remove_invariance: &[&str],
        all_assets: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        sss: bool,
        _bend_shadows: bool,
    ) -> Self {
        Self::build_with(remove_invariance, all_assets, reflection_gate, physical_pbr, false, sss)
    }

    #[allow(clippy::too_many_arguments)]
    fn build_with_caps(
        remove_invariance: &[&str],
        all_assets: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        sss: bool,
        _bend_shadows: bool,
        caps: naga::valid::Capabilities,
    ) -> Self {
        Self::build_full(remove_invariance, all_assets, reflection_gate, physical_pbr, false, sss, caps, &[])
    }

    fn build_with(
        remove_invariance: &[&str],
        all_assets: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        rt_shadows_hook: bool,
        sss: bool,
    ) -> Self {
        Self::build_with_overrides(remove_invariance, all_assets, reflection_gate, physical_pbr, rt_shadows_hook, sss, &[])
    }

    #[allow(clippy::too_many_arguments)]
    fn build_with_overrides(
        remove_invariance: &[&str],
        all_assets: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        rt_shadows_hook: bool,
        sss: bool,
        overrides: &[(&str, &str)],
    ) -> Self {
        Self::build_full(
            remove_invariance,
            all_assets,
            reflection_gate,
            physical_pbr,
            rt_shadows_hook,
            sss,
            naga::valid::Capabilities::default(),
            overrides,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_full(
        remove_invariance: &[&str],
        all_assets: bool,
        reflection_gate: bool,
        physical_pbr: bool,
        rt_shadows_hook: bool,
        sss: bool,
        caps: naga::valid::Capabilities,
        overrides: &[(&str, &str)],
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
                // Bindless devices also support non-uniform texture and sampler indexing.
                let mut capabilities = if wgsl.contains("enable wgpu_ray_query") {
                    caps | naga::valid::Capabilities::RAY_QUERY
                } else {
                    caps
                };
                if wgsl.contains("binding_array<") || wgsl.contains("enable wgpu_binding_array") {
                    capabilities |= naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                        | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING;
                }
                let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
                    .validate(&module)
                    .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&wgsl)));
                Ok(Compiled { module, info, wgsl: wgsl.to_string() })
            }),
            shaders: HashMap::new(),
            assets: Assets::default(),
            reflection_gate,
            rt_shadows_hook,
            physical_pbr,
            sss,
            overrides: overrides.iter().map(|(name, source)| ((*name).to_owned(), (*source).to_owned())).collect(),
        };
        let engine = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut packages = vec![
            ("bevy_pbr", "vendor/bevy_pbr/src"),
            ("bevy_render", "vendor/bevy_render/src"),
            ("nvforever", "nvforever/src"),
        ];
        if all_assets || physical_pbr {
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
        for name in compiler.overrides.keys() {
            assert!(compiler.shaders.contains_key(name), "{name}: no such production file to replace");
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
                if let Some(replaced) = self.overrides.get(&name) {
                    source = replaced.clone();
                }
                // LightsPlugin patches pbr_lighting for either look (lights.rs `patch_attenuation`):
                // the display sum's pbr_functions calls into it (`nvf_flashlight_near`, #5647).
                if name == "bevy_pbr/render/pbr_lighting.wesl" {
                    source = production_display_shader::lighting_patched(&source, self.physical_pbr)
                        .expect("production lighting patch anchors match the selected shader");
                }
                if name == "bevy_pbr/render/pbr_functions.wesl" {
                    // The run's hooks are in the vendored file (#6219); lights.rs turns them on
                    // with defs on this shader, which the cache gives every shader importing it.
                    // The physical aerial LUT's hook is still a text patch (physical_aerial_hook.rs).
                    if self.physical_pbr {
                        source = production_physical_aerial_hook::aerial_lut_patched_standalone(
                            &production_display_shader::unix_lines(&source),
                        )
                        .expect("the physical aerial LUT hook's anchors match the selected shader");
                    }
                    if remove.contains(&name.as_str()) {
                        source = source.replace("@invariant ", "");
                    }
                    let mut shader = Shader::from_wesl(source, format!("embedded://{name}"));
                    shader.shader_defs.extend(self.pbr_functions_defs().into_iter().map(|d| ShaderDefVal::Bool(d.into(), true)));
                    self.register_shader(&name, shader);
                    continue;
                }
                if remove.contains(&name.as_str()) {
                    source = source.replace("@invariant ", "");
                }
                self.register(&name, source);
            }
        }
    }

    /// The defs nvforever lights.rs `pbr_functions_defs` sets on `pbr_functions` for this run.
    pub fn pbr_functions_defs(&self) -> Vec<&'static str> {
        let mut defs = vec![if self.physical_pbr { "NVF_LIGHTS_PHYSICAL" } else { "NVF_LIGHTS_DISPLAY" }];
        if self.sss {
            defs.push("NVF_LIGHTS_SSS");
        }
        if self.rt_shadows_hook && !self.physical_pbr {
            defs.push("NVF_LIGHTS_RT_SHADOWS");
        }
        if self.reflection_gate && self.physical_pbr {
            defs.push("NVF_LIGHTS_PAIRING");
        }
        defs
    }

    pub fn register(&mut self, name: &str, source: String) {
        self.register_shader(name, Shader::from_wesl(source, format!("embedded://{name}")));
    }

    fn register_shader(&mut self, name: &str, shader: Shader) {
        let id = self.assets.add(shader.clone()).id();
        self.cache.set_shader(id, shader);
        self.shaders.insert(name.to_owned(), id);
    }

    pub fn compile(&mut self, name: &str, extra: &[&'static str]) -> Arc<Compiled> {
        self.compile_with_vals_and_uvs(name, extra, &[], true)
    }

    pub fn compile_with_uvs(&mut self, name: &str, extra: &[&'static str], uvs: bool) -> Arc<Compiled> {
        self.compile_with_vals_and_uvs(name, extra, &[], uvs)
    }

    #[allow(dead_code)]
    pub fn compile_with_vals(&mut self, name: &str, extra: &[&'static str], vals: &[ShaderDefVal]) -> Arc<Compiled> {
        self.compile_with_vals_and_uvs(name, extra, vals, true)
    }

    fn compile_with_vals_and_uvs(&mut self, name: &str, extra: &[&'static str], vals: &[ShaderDefVal], uvs: bool) -> Arc<Compiled> {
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
        .filter(|name| uvs || !name.starts_with("VERTEX_UVS"))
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

