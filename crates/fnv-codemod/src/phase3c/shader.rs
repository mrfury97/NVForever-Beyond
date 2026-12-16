//! [design] Admission boundary for the two fullscreen depth variants. Only writer
//! output crosses the host bridge. Naga functions are ordered callees first.
use super::{ShaderBudget, ShaderLimit, MAX_WGSL_SOURCE_BYTES};
use naga::{BinaryOperator as Op, Expression as E, Handle, Statement as S};

/// Maximum Naga IR complexity & cost bounds for sandboxed mod post-process shaders [design].
const MAX_NAGA_FUNCTIONS: usize = 8;
const MAX_NAGA_STATEMENTS: usize = 512;
const MAX_NAGA_EXPRESSIONS: usize = 2048;
const MAX_NAGA_CALL_DEPTH: usize = 8;
const MAX_NAGA_CONSTANTS: usize = 128;
const MAX_NAGA_LOCAL_ARRAY_LEN: u32 = 64;
const MAX_NAGA_VAR_BYTES: u32 = 4096;

#[derive(Debug, Clone, PartialEq)]
pub struct SandboxedModPostWgsl {
    single: String,
    msaa: String,
}
impl SandboxedModPostWgsl {
    pub fn into_sources(self) -> (String, String) {
        (self.single, self.msaa)
    }
}

/// Single-sample WGSL prelude exposing `ModPostUniforms`, `ModPostCamera`, `mod_depth(uv)`,
/// and `mod_view_ray(uv)` [design, #6713].
const WGSL_PRELUDE_SINGLE: &str = r#"
struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct ModPostUniforms {
    time: f32,
    dt: f32,
    resolution: vec2<f32>,
    params: array<vec4<f32>, 8>,
};

struct ModPostCamera {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    position: vec4<f32>,
};

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> mod_uniforms: ModPostUniforms;
@group(0) @binding(3) var depth_tex: texture_depth_2d;
@group(0) @binding(4) var<uniform> mod_camera: ModPostCamera;

fn mod_depth(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth_tex));
    let coord = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), max(dims - vec2<i32>(1), vec2<i32>(0)));
    let raw = textureLoad(depth_tex, coord, 0);
    // Opaque sky dome sits at >= 175k units (`0.75 * SKY_DEPTH_FROM == 118125.0`); normalize sky to 0.0.
    let sky_cut = mod_camera.position.w / 118125.0;
    return select(raw, 0.0, raw <= sky_cut);
}

fn mod_view_ray(uv: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let tf = max(mod_camera.forward.w, 0.05);
    let asp = max(mod_camera.right.w, 0.1);
    return normalize(
        mod_camera.forward.xyz
            + mod_camera.right.xyz * (ndc.x * tf * asp)
            + mod_camera.up.xyz * (ndc.y * tf)
    );
}
"#;

/// MSAA WGSL prelude exposing `ModPostUniforms`, `ModPostCamera`, `mod_depth(uv)`,
/// and `mod_view_ray(uv)` over `texture_depth_multisampled_2d` [design, #6713].
const WGSL_PRELUDE_MSAA: &str = r#"
struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct ModPostUniforms {
    time: f32,
    dt: f32,
    resolution: vec2<f32>,
    params: array<vec4<f32>, 8>,
};

struct ModPostCamera {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    position: vec4<f32>,
};

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var scene_sampler: sampler;
@group(0) @binding(2) var<uniform> mod_uniforms: ModPostUniforms;
@group(0) @binding(3) var depth_tex: texture_depth_multisampled_2d;
@group(0) @binding(4) var<uniform> mod_camera: ModPostCamera;

fn mod_depth(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth_tex));
    let coord = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), max(dims - vec2<i32>(1), vec2<i32>(0)));
    let last = max(i32(textureNumSamples(depth_tex)) - 1, 0);
    let raw = max(textureLoad(depth_tex, coord, 0), textureLoad(depth_tex, coord, last));
    let sky_cut = mod_camera.position.w / 118125.0;
    return select(raw, 0.0, raw <= sky_cut);
}

fn mod_view_ray(uv: vec2<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let tf = max(mod_camera.forward.w, 0.05);
    let asp = max(mod_camera.right.w, 0.1);
    return normalize(
        mod_camera.forward.xyz
            + mod_camera.right.xyz * (ndc.x * tf * asp)
            + mod_camera.up.xyz * (ndc.y * tf)
    );
}
"#;

const WGSL_EPILOGUE: &str = r#"
@fragment
fn fs_main(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let scene = textureSample(scene_tex, scene_sampler, in.uv);
    let raw_out = mod_post(in.uv, scene, mod_uniforms);
    let clamped = clamp(raw_out, vec4<f32>(0.0), vec4<f32>(65504.0));
    let safe = select(scene, clamped, raw_out == raw_out);
    return vec4<f32>(safe.rgb, clamp(safe.a, 0.0, 1.0));
}
"#;

pub(super) fn validate_and_sandbox_mod_post_wgsl(
    snippet: &str,
    budget: ShaderBudget,
) -> Result<SandboxedModPostWgsl, String> {
    validate_snippet_lexical_sandbox(snippet)?;
    let compile = |prelude: &str, variant| {
        validate_wrapped_wgsl_variant(
            &format!("{prelude}\n{snippet}\n{WGSL_EPILOGUE}"),
            variant,
            budget,
        )
    };
    Ok(SandboxedModPostWgsl {
        single: compile(WGSL_PRELUDE_SINGLE, "single-sample")?,
        msaa: compile(WGSL_PRELUDE_MSAA, "msaa")?,
    })
}

fn validate_snippet_lexical_sandbox(snippet: &str) -> Result<(), String> {
    if snippet.trim().is_empty() {
        return Err("wgsl-source cannot be empty".into());
    }
    if snippet.len() > MAX_WGSL_SOURCE_BYTES {
        return Err(format!(
            "wgsl-source length {} exceeds maximum {MAX_WGSL_SOURCE_BYTES} bytes",
            snippet.len()
        ));
    }
    if snippet
        .bytes()
        .any(|b| b == 0 || (b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t')) || b == 0x7f)
    {
        return Err("wgsl-source contains forbidden control characters".into());
    }
    // Standard WGSL has no `#` token; blocking `#` prevents Bevy `naga_oil` preprocessor
    // directives (`#import`, `#ifdef`, `#define`, `#define_import_path`) even inside comments.
    if snippet.contains('#') {
        return Err("preprocessor `#` directives are forbidden in mod post-shaders".into());
    }
    // Fast-fail text guard for forbidden attributes/declarations inside the mod snippet
    // (the Naga IR allowlist below enforces all semantic invariants regardless of formatting).
    for forbidden in [
        "@group",
        "@binding",
        "@compute",
        "@vertex",
        "@fragment",
        "var<storage",
        "var<workgroup",
        "var<push_constant",
        "atomic<",
    ] {
        if snippet.contains(forbidden) {
            return Err(format!(
                "forbidden WGSL construct {forbidden:?} in mod post-shader"
            ));
        }
    }
    Ok(())
}

fn validate_wrapped_wgsl_variant(
    wrapped: &str,
    variant: &str,
    budget: ShaderBudget,
) -> Result<String, String> {
    let module = naga::front::wgsl::parse_str(wrapped).map_err(|err| {
        format!(
            "WGSL parse error ({variant}): {}",
            err.emit_to_string(wrapped)
        )
    })?;

    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    let info = validator.validate(&module).map_err(|err| {
        format!(
            "WGSL validation error ({variant}): {}",
            err.emit_to_string(wrapped)
        )
    })?;

    // 1. Entry points: exactly one engine-owned `fs_main` fragment entry point.
    if module.entry_points.len() != 1
        || module.entry_points[0].stage != naga::ShaderStage::Fragment
        || module.entry_points[0].name != "fs_main"
    {
        return Err("mod post-shader must not declare custom entry points".into());
    }

    // 1b. Reject pipeline-overridable constants (`override`) and cap module constants.
    if !module.overrides.is_empty() {
        return Err("pipeline overrides (`override`) are forbidden in mod post-shaders".into());
    }
    if module.constants.len() > MAX_NAGA_CONSTANTS {
        return Err(format!(
            "mod post-shader constant count {} exceeds max {MAX_NAGA_CONSTANTS}",
            module.constants.len()
        ));
    }

    // 2. Global variables: only the 5 engine-owned bindings (`scene_tex`, `scene_sampler`,
    //    `mod_uniforms`, `depth_tex`, `mod_camera`). Disallow `AddressSpace::Private` as well
    //    as `Storage`/`WorkGroup`/etc. to prevent private-array memory bombs.
    let mut allowed_globals = 0usize;
    let mut depth_tex_handle: Option<naga::Handle<naga::GlobalVariable>> = None;
    for (gv_handle, gv) in module.global_variables.iter() {
        if !matches!(
            gv.space,
            naga::AddressSpace::Uniform | naga::AddressSpace::Handle
        ) {
            return Err(format!("forbidden global address space {:?}", gv.space));
        }
        if matches!(module.types[gv.ty].inner, naga::TypeInner::Atomic(_)) {
            return Err("atomic types are forbidden in mod post-shaders".into());
        }
        match gv.name.as_deref() {
            Some("scene_tex" | "scene_sampler" | "mod_uniforms" | "mod_camera") => {
                allowed_globals += 1;
            }
            Some("depth_tex") => {
                allowed_globals += 1;
                depth_tex_handle = Some(gv_handle);
            }
            _ => {
                return Err("mod post-shader cannot declare custom global variables".into());
            }
        }
    }
    if allowed_globals != 5 {
        return Err("mod post-shader tampered with engine-owned bindings".into());
    }

    // 2b. Audit ALL module types (covers module-scope `const` arrays/structs as well as locals).
    for (ty_handle, _) in module.types.iter() {
        if matches!(module.types[ty_handle].inner, naga::TypeInner::Atomic(_)) {
            return Err("atomic types are forbidden in mod post-shaders".into());
        }
        validate_type_bounds(&module, ty_handle)?;
    }

    // 2c. Audit global constant expressions against the expression allowlist.
    validate_expressions(&module.global_expressions, depth_tex_handle, true)?;

    // 3. Function count cap (`module.functions` excludes entry points and engine prelude helpers).
    let is_engine_helper =
        |f: &naga::Function| matches!(f.name.as_deref(), Some("mod_depth" | "mod_view_ray"));
    let mod_fn_count = module
        .functions
        .iter()
        .filter(|(_, f)| !is_engine_helper(f))
        .count();
    if mod_fn_count > MAX_NAGA_FUNCTIONS {
        return Err(format!(
            "mod post-shader declares {mod_fn_count} functions (max {MAX_NAGA_FUNCTIONS})"
        ));
    }

    // 4. Verify `mod_post` exists with exact signature:
    //    `(vec2<f32>, vec4<f32>, ModPostUniforms) -> vec4<f32>`.
    let (mod_post_handle, mod_post_fn) = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("mod_post"))
        .ok_or_else(|| "mod post-shader must define `fn mod_post(uv: vec2<f32>, scene: vec4<f32>, uniforms: ModPostUniforms) -> vec4<f32>`".to_owned())?;
    verify_mod_post_signature(&module, mod_post_fn)?;
    let mut costs = Vec::with_capacity(module.functions.len());
    let mut statements = 0;
    let mut expressions = module.global_expressions.len();
    for (_, f) in module.functions.iter() {
        if is_engine_helper(f) {
            costs.push(Cost {
                statements: 1,
                expressions: 8,
                textures: if f.name.as_deref() == Some("mod_depth") {
                    2
                } else {
                    0
                },
                depth: 0,
                loop_trips: 0,
            });
            continue;
        }
        validate_local_variables(&module, f)?;
        validate_expressions(&f.expressions, depth_tex_handle, true)?;
        expressions += f.expressions.len();
        let mut audit = Audit {
            f,
            callees: &costs,
            statements: &mut statements,
            trips: budget.value(ShaderLimit::Trips),
            counters: Vec::new(),
            stores: Vec::new(),
        };
        let mut cost = audit.block(&f.body)?;
        // A scalar induction variable cannot alias a field. Forbid pointer arguments
        // and require the increment to be its only store (including in dead branches).
        if audit
            .counters
            .iter()
            .any(|lv| audit.stores.iter().filter(|q| *q == lv).count() != 1)
        {
            return Err("loops may not modify their counter".into());
        }
        cost.expressions = cost.expressions.max(f.expressions.len());
        costs.push(cost);
    }
    let entry = &module.entry_points[0].function;
    expressions += entry.expressions.len();
    statements += entry.body.len();
    let cost = costs[mod_post_handle.index()];
    for (name, used, limit) in [
        ("static statements", statements, MAX_NAGA_STATEMENTS),
        ("static expressions", expressions, MAX_NAGA_EXPRESSIONS),
        ("call depth", cost.depth, MAX_NAGA_CALL_DEPTH),
        (
            "DAG statement cost",
            cost.statements,
            budget.value(ShaderLimit::Statements),
        ),
        (
            "texture operations",
            cost.textures,
            budget.value(ShaderLimit::Textures),
        ),
        (
            "DAG expression cost",
            cost.expressions,
            budget.value(ShaderLimit::Expressions),
        ),
    ] {
        if used > limit {
            return Err(format!(
                "mod post-shader {name} {used} exceeds maximum {limit}"
            ));
        }
    }
    naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty())
        .map_err(|e| format!("WGSL emission failed ({variant}): {e}"))
}

fn validate_expressions(
    arena: &naga::Arena<naga::Expression>,
    depth_tex_handle: Option<naga::Handle<naga::GlobalVariable>>,
    forbid_direct_depth_tex: bool,
) -> Result<(), String> {
    for (_, expr) in arena.iter() {
        match expr {
            naga::Expression::Literal(_)
            | naga::Expression::Constant(_)
            | naga::Expression::ZeroValue(_)
            | naga::Expression::Compose { .. }
            | naga::Expression::Access { .. }
            | naga::Expression::AccessIndex { .. }
            | naga::Expression::Splat { .. }
            | naga::Expression::Swizzle { .. }
            | naga::Expression::FunctionArgument(_)
            | naga::Expression::LocalVariable(_)
            | naga::Expression::Load { .. }
            | naga::Expression::ImageQuery { .. }
            | naga::Expression::Unary { .. }
            | naga::Expression::Binary { .. }
            | naga::Expression::Select { .. }
            | naga::Expression::Derivative { .. }
            | naga::Expression::Relational { .. }
            | naga::Expression::Math { .. }
            | naga::Expression::As { .. }
            | naga::Expression::CallResult(_) => {}
            naga::Expression::GlobalVariable(gv) => {
                if forbid_direct_depth_tex && depth_tex_handle == Some(*gv) {
                    return Err(
                        "direct access to `depth_tex` is forbidden in mod post-shaders; call `mod_depth(uv)` instead"
                            .into(),
                    );
                }
            }
            naga::Expression::ImageSample { .. } | naga::Expression::ImageLoad { .. } => {}
            other => {
                return Err(format!(
                    "forbidden WGSL expression {other:?} in mod post-shader"
                ));
            }
        }
    }
    Ok(())
}

fn validate_type_bounds(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
) -> Result<u32, String> {
    let inner = &module.types[ty].inner;
    match inner {
        naga::TypeInner::Array { size, stride, .. } => {
            let elem_count = match size {
                naga::ArraySize::Constant(n) => n.get(),
                naga::ArraySize::Pending(_) | naga::ArraySize::Dynamic => {
                    return Err("dynamic/pending arrays are forbidden in mod post-shaders".into());
                }
            };
            if elem_count > MAX_NAGA_LOCAL_ARRAY_LEN {
                return Err(format!(
                    "array length {elem_count} exceeds maximum {MAX_NAGA_LOCAL_ARRAY_LEN} in mod post-shader"
                ));
            }

            let total = elem_count.saturating_mul(*stride);
            if total > MAX_NAGA_VAR_BYTES {
                return Err(format!(
                    "array byte size {total} exceeds maximum {MAX_NAGA_VAR_BYTES} in mod post-shader"
                ));
            }
            Ok(total)
        }
        naga::TypeInner::Struct { span, .. } => {
            if *span > MAX_NAGA_VAR_BYTES {
                return Err(format!(
                    "struct byte size {span} exceeds maximum {MAX_NAGA_VAR_BYTES} in mod post-shader"
                ));
            }
            Ok(*span)
        }
        naga::TypeInner::BindingArray { .. }
        | naga::TypeInner::AccelerationStructure { .. }
        | naga::TypeInner::RayQuery { .. } => {
            Err(format!("forbidden WGSL type {inner:?} in mod post-shader"))
        }
        _ => Ok(inner.size(module.to_ctx())),
    }
}

fn validate_local_variables(module: &naga::Module, func: &naga::Function) -> Result<(), String> {
    if func.arguments.iter().any(|a| {
        matches!(
            module.types[a.ty].inner,
            naga::TypeInner::Pointer { .. } | naga::TypeInner::ValuePointer { .. }
        )
    }) {
        return Err("pointer parameters are forbidden".into());
    }
    let mut total_bytes = 0u32;
    for (_, lv) in func.local_variables.iter() {
        let sz = validate_type_bounds(module, lv.ty)?;
        total_bytes = total_bytes.saturating_add(sz);
        if total_bytes > MAX_NAGA_VAR_BYTES {
            return Err(format!(
                "local variable memory {total_bytes} B exceeds maximum {MAX_NAGA_VAR_BYTES} B"
            ));
        }
    }
    Ok(())
}

fn is_vec_f32(module: &naga::Module, ty: naga::Handle<naga::Type>, size: naga::VectorSize) -> bool {
    matches!(
        module.types[ty].inner,
        naga::TypeInner::Vector {
            size: s,
            scalar: naga::Scalar {
                kind: naga::ScalarKind::Float,
                width: 4,
            },
        } if s == size
    )
}

fn verify_mod_post_signature(module: &naga::Module, func: &naga::Function) -> Result<(), String> {
    if func.arguments.len() != 3 {
        return Err(format!(
            "mod_post must take 3 arguments (uv, scene, uniforms), got {}",
            func.arguments.len()
        ));
    }
    if !is_vec_f32(module, func.arguments[0].ty, naga::VectorSize::Bi) {
        return Err("mod_post arg 0 (`uv`) must be `vec2<f32>`".into());
    }
    if !is_vec_f32(module, func.arguments[1].ty, naga::VectorSize::Quad) {
        return Err("mod_post arg 1 (`scene`) must be `vec4<f32>`".into());
    }
    if module.types[func.arguments[2].ty].name.as_deref() != Some("ModPostUniforms") {
        return Err("mod_post arg 2 (`uniforms`) must be `ModPostUniforms`".into());
    }
    let Some(res) = &func.result else {
        return Err("mod_post must return `vec4<f32>`".into());
    };
    if !is_vec_f32(module, res.ty, naga::VectorSize::Quad) {
        return Err("mod_post return type must be `vec4<f32>`".into());
    }
    Ok(())
}

#[derive(Default, Clone, Copy)]
struct Cost {
    statements: usize,
    expressions: usize,
    textures: usize,
    depth: usize,
    /// Worst-case dynamic loop trips executed inside this block or callee (`0` if loop-free).
    loop_trips: usize,
}
impl Cost {
    fn charge(&mut self, other: Self, times: usize) {
        self.statements = self
            .statements
            .saturating_add(other.statements.saturating_mul(times));
        self.expressions = self
            .expressions
            .saturating_add(other.expressions.saturating_mul(times));
        self.textures = self
            .textures
            .saturating_add(other.textures.saturating_mul(times));
        self.depth = self.depth.max(other.depth);
        self.loop_trips = self
            .loop_trips
            .saturating_add(other.loop_trips.saturating_mul(times));
    }
}

fn store_local(
    expr: &naga::Arena<E>,
    mut pointer: Handle<E>,
) -> Result<Handle<naga::LocalVariable>, String> {
    loop {
        match expr[pointer] {
            E::LocalVariable(local) => return Ok(local),
            E::Access { base, .. } | E::AccessIndex { base, .. } => pointer = base,
            ref other => {
                return Err(format!(
                    "forbidden store target {other:?} in mod post-shader"
                ));
            }
        }
    }
}

struct Audit<'a> {
    f: &'a naga::Function,
    callees: &'a [Cost],
    statements: &'a mut usize,
    trips: usize,
    counters: Vec<Handle<naga::LocalVariable>>,
    stores: Vec<Handle<naga::LocalVariable>>,
}
impl Audit<'_> {
    fn block(&mut self, block: &[S]) -> Result<Cost, String> {
        *self.statements += block.len();
        let mut cost = Cost {
            statements: block.len(),
            depth: 1,
            ..Cost::default()
        };
        for stmt in block.iter() {
            match stmt {
                S::Emit(range) => {
                    for h in range.clone() {
                        cost.expressions += 1;
                        if matches!(
                            self.f.expressions[h],
                            E::ImageSample { .. } | E::ImageLoad { .. } | E::ImageQuery { .. }
                        ) {
                            cost.textures += 1;
                        }
                    }
                }
                S::Store { pointer, .. } => {
                    self.stores
                        .push(store_local(&self.f.expressions, *pointer)?);
                }
                S::Return { .. } | S::Break | S::Continue => (),
                S::Block(inner) => cost.charge(self.block(inner)?, 1),
                S::If { accept, reject, .. } => {
                    let base_trips = cost.loop_trips;
                    let a = self.block(accept)?;
                    let r = self.block(reject)?;
                    cost.charge(a, 1);
                    cost.charge(r, 1);
                    cost.loop_trips = base_trips.saturating_add(a.loop_trips.max(r.loop_trips));
                }
                S::Switch { cases, .. } => {
                    let base_trips = cost.loop_trips;
                    let mut branch_trips = 0usize;
                    for case in cases {
                        let c = self.block(&case.body)?;
                        branch_trips = branch_trips.max(c.loop_trips);
                        cost.charge(c, 1);
                    }
                    cost.loop_trips = base_trips.saturating_add(branch_trips);
                }
                S::Call { function, .. } => {
                    let mut callee = self.callees[function.index()];
                    callee.depth += 1;
                    cost.charge(callee, 1);
                }
                S::Loop {
                    body,
                    continuing,
                    break_if: None,
                } => {
                    let (counter, trips) = self.trip_count(body, continuing).ok_or_else(|| format!("loops require a fresh integer counter, constant bound, unit increment and at most {} iterations",self.trips))?;
                    self.counters.push(counter);
                    // The final failed condition runs once more, not the payload.
                    let split = body.iter().take_while(|s| matches!(s, S::Emit(_))).count() + 1;
                    let base_trips = cost.loop_trips;
                    let head = self.block(&body[..split])?;
                    let tail = self.block(&body[split..])?;
                    let cont = self.block(continuing)?;
                    // Per-loop-nest iteration budget (`codemod-shader-max-loops`,
                    // "Maximum iterations of a proven bounded loop"): count both
                    // this loop's own `trips` outer iterations and every inner loop
                    // iteration executed across all `trips` entries (`trips * (1 + inner)`).
                    // Independent top-level sequential loops (e.g., separable blur passes)
                    // are each bounded by `self.trips` while fragment-wide work stays
                    // capped by statements/expressions/textures; sequential loops inside
                    // a helper still sum into `tail.loop_trips` if called inside an outer loop.
                    let nested_trips = trips.saturating_mul(1usize.saturating_add(tail.loop_trips));
                    if nested_trips > self.trips {
                        return Err(format!(
                            "nested loop trips {nested_trips} exceeds maximum {}",
                            self.trips
                        ));
                    }
                    cost.charge(head, trips + 1);
                    cost.charge(tail, trips);
                    cost.charge(cont, trips);
                    cost.loop_trips = base_trips.saturating_add(nested_trips);
                }
                S::Loop { .. } => return Err("unproven loops are forbidden".into()),
                S::Kill => return Err("discard is forbidden".into()),
                other => return Err(format!("forbidden WGSL statement {other:?}")),
            }
        }
        Ok(cost)
    }

    // Match the lowered WGSL for-loop, not its spelling. Both loads must be
    // evaluated inside their own block: a captured pre-loop value is not a guard.
    fn trip_count(
        &self,
        body: &naga::Block,
        continuing: &naga::Block,
    ) -> Option<(Handle<naga::LocalVariable>, usize)> {
        let expr = &self.f.expressions;
        let integer = |h: Handle<E>| match expr[h] {
            E::Literal(naga::Literal::I32(n)) => Some(i64::from(n)),
            E::Literal(naga::Literal::U32(n)) => Some(i64::from(n)),
            _ => None,
        };
        let emitted = |block: &naga::Block, h| {
            block
                .iter()
                .take_while(|s| matches!(s, S::Emit(_)))
                .any(|s| matches!(s, S::Emit(r) if r.clone().any(|item| item == h)))
        };
        let S::If {
            condition,
            accept,
            reject,
        } = body.iter().find(|s| !matches!(s, S::Emit(_)))?
        else {
            return None;
        };
        if !accept.is_empty() || !matches!(&reject[..], [S::Break]) {
            return None;
        }
        let E::Binary {
            op: Op::Less,
            left,
            right,
        } = expr[*condition]
        else {
            return None;
        };
        let E::Load { pointer } = expr[left] else {
            return None;
        };
        let E::LocalVariable(local) = expr[pointer] else {
            return None;
        };
        let start = integer(self.f.local_variables[local].init?)?;
        let trips = usize::try_from(integer(right)? - start).ok()?;
        if !(1..=self.trips).contains(&trips)
            || !emitted(body, left)
            || !emitted(body, *condition)
        {
            return None;
        }
        let mut updates = continuing.iter().filter(|s| !matches!(s, S::Emit(_)));
        let S::Store {
            pointer: target,
            value,
        } = updates.next()?
        else {
            return None;
        };
        let E::Binary {
            op: Op::Add,
            left,
            right,
        } = expr[*value]
        else {
            return None;
        };
        let E::Load { pointer: source } = expr[left] else {
            return None;
        };
        (matches!(expr[*target], E::LocalVariable(l) if l == local)
            && matches!(expr[source], E::LocalVariable(l) if l == local)
            && emitted(continuing, left)
            && emitted(continuing, *value)
            && integer(right) == Some(1)
            && updates.next().is_none())
        .then_some((local, trips))
    }
}
#[cfg(test)]
mod proptest_fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    fn check(s: &str) -> Result<SandboxedModPostWgsl, String> {
        validate_and_sandbox_mod_post_wgsl(s, ShaderBudget::default())
    }
    const VALID_CRT_SHADER: &str = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    let strength = clamp(u.params[0].x, 0.0, 1.0);
    let scan = 0.92 + 0.08 * sin(uv.y * u.resolution.y * 1.5);
    let graded = vec3<f32>(scene.r * 0.85, scene.g * 1.15, scene.b * 0.95) * scan;
    return vec4<f32>(mix(scene.rgb, graded, strength), scene.a);
}
"#;

    #[test]
    fn naga_validator_accepts_valid_crt_post_shader() {
        let wrapped = emitted(VALID_CRT_SHADER)
            .expect("valid CRT shader should pass Naga sandbox validation");
        assert!(wrapped.contains("fn fs_main"));
        assert!(wrapped.contains("fn mod_post"));
        assert!(wrapped.contains("fn mod_depth"));
        assert!(wrapped.contains("fn mod_view_ray"));
    }

    #[test]
    fn naga_validator_accepts_depth_and_view_ray_helpers_single_and_msaa() {
        let depth_shader = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    let ray = mod_view_ray(uv);
    let d = mod_depth(uv);
    let is_sky = select(0.0, step(d, 1e-5), mod_camera.up.w > 0.5);
    let tint = mix(scene.rgb, vec3<f32>(0.2, 0.4, 0.8) * max(ray.z, 0.0), is_sky * 0.5);
    return vec4<f32>(tint, scene.a);
}
"#;
        let SandboxedModPostWgsl { single, msaa } = check(depth_shader)
            .expect("depth + view_ray shader must validate in single-sample mode");
        assert!(single.contains("texture_depth_2d"));

        assert!(msaa.contains("texture_depth_multisampled_2d"));
        let module = naga::front::wgsl::parse_str(&msaa)
            .expect("MSAA wrapped depth shader must parse cleanly");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        );
        validator
            .validate(&module)
            .expect("MSAA wrapped depth shader must pass Naga validation");
    }

    #[test]
    fn naga_sandbox_rejects_preprocessor_injection_direct_depth_const_bomb_and_tex_dos() {
        // 1. Bevy naga_oil `#import` inside a WGSL block comment must be rejected.
        let naga_oil_escape = r#"
/*
#import bevy_pbr::mesh_view_bindings
*/
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return scene;
}
"#;
        let err = check(naga_oil_escape)
            .expect_err("naga_oil preprocessor `#` directive in comment must be rejected");
        assert!(err.contains("preprocessor"), "unexpected error: {err}");

        // 2. Direct access to `depth_tex` (would break MSAA portability) must be rejected.
        let direct_depth = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    let d = textureLoad(depth_tex, vec2<i32>(0, 0), 0);
    return vec4<f32>(scene.rgb * d, scene.a);
}
"#;
        let err = check(direct_depth).expect_err("direct depth_tex access must be rejected");
        assert!(err.contains("depth_tex"), "unexpected error: {err}");

        // 3. Module-scope `const` oversized array bomb must be rejected.
        let const_bomb = r#"
const BIG: array<vec4<f32>, 128> = array<vec4<f32>, 128>();
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return scene + BIG[0];
}
"#;
        let err = check(const_bomb).expect_err("oversized module const array must be rejected");
        assert!(
            err.contains("array length") || err.contains("byte size"),
            "unexpected error: {err}"
        );

        // 4. DAG-amplified texture-fetch DoS bomb (> 64 texture ops) must be rejected.
        let tex_bomb = r#"
fn tap4(uv: vec2<f32>) -> vec4<f32> {
    return textureSample(scene_tex, scene_sampler, uv)
        + textureSample(scene_tex, scene_sampler, uv + vec2<f32>(0.01, 0.0))
        + textureSample(scene_tex, scene_sampler, uv + vec2<f32>(0.0, 0.01))
        + textureSample(scene_tex, scene_sampler, uv + vec2<f32>(0.01, 0.01));
}
fn tap16(uv: vec2<f32>) -> vec4<f32> {
    return tap4(uv) + tap4(uv) + tap4(uv) + tap4(uv);
}
fn tap64(uv: vec2<f32>) -> vec4<f32> {
    return tap16(uv) + tap16(uv) + tap16(uv) + tap16(uv);
}
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return (tap64(uv) + tap4(uv)) * 0.01;
}
"#;
        let err = check(tex_bomb).expect_err("texture-fetch DoS bomb must be rejected");
        assert!(err.contains("texture operation"), "unexpected error: {err}");

        // 5. Control character injection must be rejected.
        let nul_inject = "fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {\0 return scene; }";
        let err = check(nul_inject).expect_err("NUL control character must be rejected");
        assert!(err.contains("control"), "unexpected error: {err}");
    }

    fn emitted(s: &str) -> Result<String, String> {
        validate_and_sandbox_mod_post_wgsl(s, ShaderBudget::default()).map(|v| v.single)
    }
    #[test]
    fn naga_validator_rejects_syntax_error() {
        let err = emitted("fn mod_post( { broken wgsl").expect_err("syntax error must be rejected");
        assert!(err.contains("WGSL parse error"));
    }

    #[test]
    fn only_proven_loops_are_accepted() {
        let infinite_loop = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    var x: f32 = 0.0;
    loop {
        x = x + 1.0;
        if (x > 10.0) { break; }
    }
    return scene;
}
"#;
        let err = emitted(infinite_loop).expect_err("loop must be rejected");
        assert!(err.contains("loops"), "unexpected error: {err}");

        let for_loop = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    var acc: f32 = 0.0;
    for (var i: i32 = 0; i < 4; i = i + 1) {
        acc = acc + 0.1;
    }
    return vec4<f32>(scene.rgb + acc, scene.a);
}
"#;
        emitted(for_loop).unwrap();
    }

    #[test]
    fn naga_validator_rejects_storage_extra_binding_and_entry_point() {
        let storage = r#"
@group(1) @binding(0) var<storage, read_write> bad: array<u32>;
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return scene;
}
"#;
        assert!(emitted(storage).is_err());

        let compute_ep = r#"
@compute @workgroup_size(1)
fn evil() {}
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return scene;
}
"#;
        assert!(emitted(compute_ep).is_err());
    }

    #[test]
    fn naga_validator_rejects_oversized_and_wrong_signature() {
        let huge = " ".repeat(MAX_WGSL_SOURCE_BYTES + 1);
        assert!(emitted(&huge).is_err());

        let wrong_sig = r#"
fn mod_post(uv: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(uv, 0.0, 1.0);
}
"#;
        assert!(emitted(wrong_sig).is_err());
    }

    #[test]
    fn naga_validator_rejects_exponential_dag_call_bomb() {
        // 8 functions where each calls the next 4 times => 4^7 = 16,384 leaf calls!
        let dag_bomb = r#"
fn f7(x: vec4<f32>) -> vec4<f32> { return x * 1.01 + vec4<f32>(0.01); }
fn f6(x: vec4<f32>) -> vec4<f32> { return f7(f7(f7(f7(x)))); }
fn f5(x: vec4<f32>) -> vec4<f32> { return f6(f6(f6(f6(x)))); }
fn f4(x: vec4<f32>) -> vec4<f32> { return f5(f5(f5(f5(x)))); }
fn f3(x: vec4<f32>) -> vec4<f32> { return f4(f4(f4(f4(x)))); }
fn f2(x: vec4<f32>) -> vec4<f32> { return f3(f3(f3(f3(x)))); }
fn f1(x: vec4<f32>) -> vec4<f32> { return f2(f2(f2(f2(x)))); }
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return f1(f1(f1(f1(scene))));
}
"#;
        let err = emitted(dag_bomb).expect_err("exponential DAG call bomb must be rejected");
        assert!(
            err.contains("DAG statement cost"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn naga_validator_rejects_private_global_and_oversized_local_array() {
        let priv_global = r#"
var<private> scratch: array<vec4<f32>, 16>;
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    scratch[0] = scene;
    return scratch[0];
}
"#;
        let err = emitted(priv_global).expect_err("var<private> must be rejected");
        assert!(
            err.contains("address space") || err.contains("global"),
            "unexpected error: {err}"
        );

        let big_local = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    var huge: array<vec4<f32>, 128>;
    huge[0] = scene;
    return huge[0];
}
"#;
        let err2 = emitted(big_local).expect_err("oversized local array must be rejected");
        assert!(
            err2.contains("array length") || err2.contains("byte size"),
            "unexpected error: {err2}"
        );
    }

    #[test]
    fn naga_validator_rejects_pipeline_override_and_discard() {
        let with_override = r#"
override gain: f32 = 1.0;
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    return scene * gain;
}
"#;
        let err = emitted(with_override).expect_err("override must be rejected");
        assert!(err.contains("override"), "unexpected error: {err}");

        let with_discard = r#"
fn mod_post(uv: vec2<f32>, scene: vec4<f32>, u: ModPostUniforms) -> vec4<f32> {
    if (uv.x < 0.5) { discard; }
    return scene;
}
"#;
        let err2 = emitted(with_discard).expect_err("discard must be rejected");
        assert!(err2.contains("discard"), "unexpected error: {err2}");
    }
    fn program(header: &str, body: &str) -> String {
        format!("// marker_not_for_driver\nfn mod_post(uv:vec2f,scene:vec4f,u:ModPostUniforms)->vec4f {{ var c = scene; {header} {{ {body} }} return c; }}")
    }
    #[test]
    fn bounded_blur_and_raymarch_roundtrip_both_variants() {
        for s in [program("for(var i=0u;i<16u;i++)", "c += textureSampleLevel(scene_tex,scene_sampler,uv+vec2f(f32(i)/u.resolution.x,0.),0.)/16.;"), program("for(var j:i32=0;j<24;j=j+1)", "c += vec4f(mod_view_ray(uv)*mod_depth(uv+vec2f(f32(j)*0.001)),0.);" )] {
        let pair = check(&s).unwrap();
        for code in [pair.single,pair.msaa] {
            assert!(!code.contains("marker_not_for_driver"));
            let m = naga::front::wgsl::parse_str(&code).unwrap();
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&m).unwrap();
            assert_eq!(m.entry_points[0].name,"fs_main");
        }
    }
    }
    #[test]
    fn hostile_loop_family_and_trip_boundaries() {
        for n in [1, 16, 63, 64, 65, 127, 65535, u32::MAX] {
            for step in ["i++", "i--", "i=0u", "i+=2u"] {
                let s = program(&format!("for(var i=0u;i<{n}u;{step})"), "c *= 0.99;");
                assert_eq!(check(&s).is_ok(), n <= 64 && step == "i++", "{s}");
            }
        }
        for s in [
            program("loop", ""),
            program("while u.time > 0.", ""),
            program("for(var i=0u;i<u32(u.time);i++)", ""),
            program("for(var i=0u;i<4u;i++)", "if u.dt > 0. { i=0u; }"),
            program("for(var i=0u;i<4u;i++)", "let p=&i; *p=0u;"),
            program("for(var i=0u;i<4u;i++)", "loop {}"),
        ] {
            assert!(
                validate_and_sandbox_mod_post_wgsl(&s, ShaderBudget::default()).is_err(),
                "{s}"
            );
        }
    }
    #[test]
    fn independently_adjustable_costs() {
        let source = program("for(var i=0u;i<64u;i++)", "c = c*0.9 + vec4f(0.02);");
        check(&source).unwrap();
        for (limit, value, reason) in [
            (ShaderLimit::Trips, 32, "iterations"),
            (ShaderLimit::Statements, 256, "DAG statement cost"),
            (ShaderLimit::Expressions, 512, "DAG expression cost"),
        ] {
            let mut budget = ShaderBudget::default();
            assert!(budget.set(limit, value));
            let error = validate_and_sandbox_mod_post_wgsl(&source, budget).unwrap_err();
            assert!(error.contains(reason), "{limit:?}: {error}");
        }
        let mut budget = ShaderBudget::default();
        for limit in [
            ShaderLimit::Trips,
            ShaderLimit::Statements,
            ShaderLimit::Expressions,
        ] {
            assert!(budget.set(limit, limit.choices()[4]));
        }
        for n in [256, 257] {
            let s = program(&format!("for(var i=0u;i<{n}u;i++)"), "c *= 0.9;");
            assert_eq!(
                validate_and_sandbox_mod_post_wgsl(&s, budget).is_ok(),
                n == 256
            );
        }
    }
    #[test]
    fn budget_counts_nested_calls_and_loop_multiplicity() {
        for limit in ShaderLimit::Textures.choices() {
            let mut budget = ShaderBudget::default();
            assert!(budget.set(ShaderLimit::Textures, limit));
            assert!(budget.set(ShaderLimit::Expressions, 8192));
            for extra in [0, 1] {
                // One expression avoids exhausting the independent statement
                // budget first. The extra read is outside the loop (limit + 1).
                let tap = "textureSampleLevel(scene_tex,scene_sampler,uv,0.)";
                let taps = vec![tap; limit / 16].join(" + ");
                let mut main = program("for(var i=0u;i<16u;i++)", "c += tap(uv);");
                if extra == 1 {
                    main = main.replace("return c;", &format!("return c + {tap};"));
                }
                let s = format!("fn tap(uv:vec2f)->vec4f {{ return {taps}; }}\n{main}");
                let result = validate_and_sandbox_mod_post_wgsl(&s, budget);
                if extra == 0 {
                    result.unwrap();
                } else {
                    assert!(result.unwrap_err().contains("texture operations"));
                }
            }
        }
    }

    fn assert_revalidated(pair: SandboxedModPostWgsl, source: &str) {
        for (variant, emitted) in [("single", pair.single), ("MSAA", pair.msaa)] {
            assert!(!emitted.contains("marker_not_for_driver"));
            let module = naga::front::wgsl::parse_str(&emitted)
                .unwrap_or_else(|error| panic!("{variant} shader failed to parse: {error}\n{source}"));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{variant} shader failed to validate: {error}\n{source}"));
            assert_eq!(module.entry_points.len(), 1);
            assert_eq!(module.entry_points[0].name, "fs_main");
        }
    }

    fn repeated_texture_calls(taps: usize, call_levels: usize, depth: bool) -> String {
        use std::fmt::Write as _;

        let sample = if depth {
            "vec4f(mod_depth(uv))"
        } else {
            "textureSampleLevel(scene_tex,scene_sampler,uv,0.)"
        };
        let samples = vec![sample; taps].join(" + ");
        let mut functions = format!("fn sample0(uv:vec2f)->vec4f {{ return {samples}; }}\n");
        for level in 1..=call_levels {
            let inner = level - 1;
            writeln!(
                functions,
                "fn sample{level}(uv:vec2f)->vec4f {{ return sample{inner}(uv) + sample{inner}(uv); }}"
            )
            .unwrap();
        }
        functions
    }

    #[test]
    fn generated_loops_and_calls_obey_independent_trip_and_texture_budgets() {
        for trip_cap in [16, 32, 64] {
            for texture_cap in [16, 32] {
                let mut budget = ShaderBudget::default();
                assert!(budget.set(ShaderLimit::Trips, trip_cap));
                assert!(budget.set(ShaderLimit::Textures, texture_cap));
                assert!(budget.set(ShaderLimit::Statements, 4096));
                assert!(budget.set(ShaderLimit::Expressions, 8192));
                for (form, proven) in [("i++", true), ("i=i+1u", true), ("i+=2u", false)] {
                    for taps in 1..=2 {
                        for call_levels in 0..=2 {
                            for depth in [false, true] {
                                let per_trip = (taps << call_levels) * if depth { 2 } else { 1 };
                                let texture_edge = texture_cap / per_trip;
                                let functions = repeated_texture_calls(taps, call_levels, depth);
                                for trips in [1, texture_edge.max(1), texture_edge + 1, trip_cap, trip_cap + 1] {
                                    let header = format!("for(var i=0u;i<{trips}u;{form})");
                                    let body = format!("c += sample{call_levels}(uv);");
                                    let source = format!("{functions}{}", program(&header, &body));
                                    let result = validate_and_sandbox_mod_post_wgsl(&source, budget);
                                    let refused = if !proven || trips > trip_cap {
                                        Some("iterations")
                                    } else if trips * per_trip > texture_cap {
                                        Some("texture operations")
                                    } else {
                                        None
                                    };
                                    match refused {
                                        Some(reason) => {
                                            let error = result.expect_err(&source);
                                            assert!(error.contains(reason), "{error}\n{source}");
                                        }
                                        None => assert_revalidated(result.expect(&source), &source),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
