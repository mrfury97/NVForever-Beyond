use super::{
    validate_and_sandbox_mod_post_wgsl, SandboxedModPostWgsl, ShaderBudget, ShaderLimit,
    WGSL_EPILOGUE, WGSL_PRELUDE_SINGLE,
};
use naga::{BinaryOperator as Op, Expression as E, Handle, LocalVariable, Statement as S};
use proptest::prelude::*;
use std::collections::HashMap;
use std::fmt::Write as _;

fn deterministic_config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

// ---------------------------------------------------------------------------
// Independent bounded stepping interpreter for accepted SandboxedModPostWgsl
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy, Debug)]
struct StepMetrics {
    /// Total loop iterations executed across the invocation (outer + inner).
    loop_iters: usize,
    /// Worst-case total iterations (outer + inner) executed within any single loop nest.
    max_nest_iters: usize,
    /// Worst-case dynamic texture operations along a single runtime path.
    runtime_textures: usize,
    /// Worst-case dynamic non-`Emit` statements along a single runtime path.
    runtime_non_emit_stmts: usize,
    /// Worst-case dynamic emitted expressions along a single runtime path.
    runtime_exprs: usize,
    /// Total dynamic Naga statements INCLUDING `S::Emit` (and conservative branch sums),
    /// matching production's exact DAG statement budget accounting.
    dag_all_stmts: usize,
    /// Total dynamic Naga expressions (including conservative branch sums and per-function
    /// `f.expressions.len()` floor), matching production's exact DAG expression budget accounting.
    dag_exprs: usize,
}

impl StepMetrics {
    fn add_seq(&mut self, other: Self) {
        self.loop_iters = self.loop_iters.saturating_add(other.loop_iters);
        self.max_nest_iters = self.max_nest_iters.max(other.max_nest_iters);
        self.runtime_textures = self.runtime_textures.saturating_add(other.runtime_textures);
        self.runtime_non_emit_stmts = self
            .runtime_non_emit_stmts
            .saturating_add(other.runtime_non_emit_stmts);
        self.runtime_exprs = self.runtime_exprs.saturating_add(other.runtime_exprs);
        self.dag_all_stmts = self.dag_all_stmts.saturating_add(other.dag_all_stmts);
        self.dag_exprs = self.dag_exprs.saturating_add(other.dag_exprs);
    }

    fn merge_branch(a: Self, b: Self) -> Self {
        Self {
            loop_iters: a.loop_iters.max(b.loop_iters),
            max_nest_iters: a.max_nest_iters.max(b.max_nest_iters),
            runtime_textures: a.runtime_textures.max(b.runtime_textures),
            runtime_non_emit_stmts: a.runtime_non_emit_stmts.max(b.runtime_non_emit_stmts),
            runtime_exprs: a.runtime_exprs.max(b.runtime_exprs),
            dag_all_stmts: a.dag_all_stmts.saturating_add(b.dag_all_stmts),
            dag_exprs: a.dag_exprs.saturating_add(b.dag_exprs),
        }
    }
}

fn oracle_root_local(
    exprs: &naga::Arena<E>,
    mut ptr: Handle<E>,
) -> Result<Handle<LocalVariable>, String> {
    loop {
        match exprs[ptr] {
            E::LocalVariable(lv) => return Ok(lv),
            E::Access { base, .. } | E::AccessIndex { base, .. } => ptr = base,
            ref other => return Err(format!("non-local store target in emitted IR: {other:?}")),
        }
    }
}

fn oracle_lit_i64(exprs: &naga::Arena<E>, h: Handle<E>) -> Option<(i64, bool)> {
    match exprs[h] {
        E::Literal(naga::Literal::I32(n)) => Some((i64::from(n), false)),
        E::Literal(naga::Literal::U32(n)) => Some((i64::from(n), true)),
        _ => None,
    }
}

fn scalar_domain(unsigned: bool) -> std::ops::RangeInclusive<i64> {
    if unsigned {
        0..=i64::from(u32::MAX)
    } else {
        i64::from(i32::MIN)..=i64::from(i32::MAX)
    }
}

/// Independently simulates a candidate loop counter `(start, end, op, step)` in
/// exact `i64` arithmetic while checking every intermediate value against the
/// `i32`/`u32` domain. Returns `Some(trips)` iff the loop terminates cleanly
/// within `0..=cap` trips without integer overflow/underflow.
fn simulate_counter_loop(
    start: i64,
    end: i64,
    op: CompareOp,
    step: i64,
    unsigned: bool,
    cap: usize,
) -> Option<usize> {
    let domain = scalar_domain(unsigned);
    if !domain.contains(&start) || !domain.contains(&end) {
        return None;
    }
    let mut cur = start;
    for trips in 0..=cap {
        if !op.holds(cur, end) {
            return Some(trips);
        }
        let next = cur.checked_add(step)?;
        if !domain.contains(&next) {
            return None;
        }
        cur = next;
    }
    None
}

fn oracle_emitted_before_first_stmt(block: &naga::Block, target: Handle<E>) -> bool {
    block
        .iter()
        .take_while(|s| matches!(s, S::Emit(_)))
        .any(|s| matches!(s, S::Emit(r) if r.clone().any(|h| h == target)))
}

struct ParsedLoopHeader {
    counter: Handle<LocalVariable>,
    bound: i64,
    unsigned: bool,
    step: i64,
    split: usize,
}

fn parse_emitted_loop_header(
    f: &naga::Function,
    body: &naga::Block,
    continuing: &naga::Block,
) -> Result<ParsedLoopHeader, String> {
    let exprs = &f.expressions;
    let first = body
        .iter()
        .find(|s| !matches!(s, S::Emit(_)))
        .ok_or_else(|| "loop body has no guard statement".to_owned())?;
    let S::If {
        condition,
        accept,
        reject,
    } = first
    else {
        return Err(format!("loop body does not start with guard If: {first:?}"));
    };
    if !accept.is_empty() || !matches!(&reject[..], [S::Break]) {
        return Err("loop guard is not `if (cond) {} else { break; }`".into());
    }
    let E::Binary {
        op: Op::Less,
        left: guard_load,
        right: guard_bound,
    } = exprs[*condition]
    else {
        return Err(format!("loop guard is not `<`: {:?}", exprs[*condition]));
    };
    if !oracle_emitted_before_first_stmt(body, guard_load)
        || !oracle_emitted_before_first_stmt(body, *condition)
    {
        return Err("loop guard load/condition was not freshly evaluated in loop body".into());
    }
    let E::Load { pointer: guard_ptr } = exprs[guard_load] else {
        return Err("loop guard LHS is not a Load".into());
    };
    let E::LocalVariable(local) = exprs[guard_ptr] else {
        return Err("loop guard pointer is not a LocalVariable".into());
    };
    let init_h = f.local_variables[local]
        .init
        .ok_or_else(|| "loop counter lacks constant LocalVariable init".to_owned())?;
    let (_, start_u) = oracle_lit_i64(exprs, init_h)
        .ok_or_else(|| "loop counter init is not an integer literal".to_owned())?;
    let (end, end_u) = oracle_lit_i64(exprs, guard_bound)
        .ok_or_else(|| "loop bound is not an integer literal".to_owned())?;
    if start_u != end_u {
        return Err("mismatched signedness between counter init and bound".into());
    }

    let mut cont_stmts = continuing.iter().filter(|s| !matches!(s, S::Emit(_)));
    let Some(S::Store {
        pointer: target,
        value,
    }) = cont_stmts.next()
    else {
        return Err("continuing block does not contain counter Store".into());
    };
    if cont_stmts.next().is_some() {
        return Err("continuing block contains unexpected extra statements".into());
    }
    if oracle_root_local(exprs, *target)? != local {
        return Err("continuing Store targets a different local variable".into());
    }
    let E::Binary {
        op: Op::Add,
        left: upd_load,
        right: upd_step,
    } = exprs[*value]
    else {
        return Err("continuing Store value is not Add".into());
    };
    if !oracle_emitted_before_first_stmt(continuing, upd_load)
        || !oracle_emitted_before_first_stmt(continuing, *value)
    {
        return Err("continuing update load/add was not freshly evaluated".into());
    }
    let E::Load { pointer: upd_ptr } = exprs[upd_load] else {
        return Err("continuing Add LHS is not a Load".into());
    };
    if oracle_root_local(exprs, upd_ptr)? != local {
        return Err("continuing Add loads a different local variable".into());
    }
    let (step, step_u) = oracle_lit_i64(exprs, upd_step)
        .ok_or_else(|| "continuing step is not an integer literal".to_owned())?;
    if step != 1 || step_u != start_u {
        return Err(format!("continuing step is not +1: step={step}"));
    }

    let split = body.iter().take_while(|s| matches!(s, S::Emit(_))).count() + 1;
    Ok(ParsedLoopHeader {
        counter: local,
        bound: end,
        unsigned: start_u,
        step,
        split,
    })
}

/// Static pass over a function's full statement tree (including dead branches)
/// proving every loop counter has strictly one `S::Store` in the entire function.
fn audit_static_counter_exclusivity(f: &naga::Function) -> Result<(), String> {
    fn collect(
        f: &naga::Function,
        block: &[S],
        counters: &mut Vec<Handle<LocalVariable>>,
        stores: &mut Vec<Handle<LocalVariable>>,
    ) -> Result<(), String> {
        for stmt in block {
            match stmt {
                S::Emit(_) | S::Return { .. } | S::Break | S::Continue => {}
                S::Store { pointer, .. } => {
                    stores.push(oracle_root_local(&f.expressions, *pointer)?);
                }
                S::Block(inner) => collect(f, inner, counters, stores)?,
                S::If { accept, reject, .. } => {
                    collect(f, accept, counters, stores)?;
                    collect(f, reject, counters, stores)?;
                }
                S::Switch { cases, .. } => {
                    for case in cases {
                        collect(f, &case.body, counters, stores)?;
                    }
                }
                S::Call { .. } => {}
                S::Loop {
                    body,
                    continuing,
                    break_if: None,
                } => {
                    let hdr = parse_emitted_loop_header(f, body, continuing)?;
                    counters.push(hdr.counter);
                    collect(f, body, counters, stores)?;
                    collect(f, continuing, counters, stores)?;
                }
                S::Loop {
                    break_if: Some(_), ..
                } => return Err("accepted shader contains break_if loop".into()),
                S::Kill => return Err("accepted shader contains discard/Kill".into()),
                other => return Err(format!("accepted shader contains forbidden stmt {other:?}")),
            }
        }
        Ok(())
    }

    let mut counters = Vec::new();
    let mut stores = Vec::new();
    collect(f, &f.body, &mut counters, &mut stores)?;
    for lv in counters {
        let count = stores.iter().filter(|q| **q == lv).count();
        if count != 1 {
            return Err(format!(
                "loop counter {lv:?} has {count} static stores instead of 1"
            ));
        }
    }
    Ok(())
}

/// Concrete bounded stepping interpreter over a re-parsed Naga `Module`.
/// Rather than multiplying closed-form trip counts, this interpreter initializes
/// every scalar counter variable and literally executes each loop step-by-step,
/// counting every outer and inner loop entry while checking integer domain bounds.
struct NagaStepper<'a> {
    module: &'a naga::Module,
    cap_trips: usize,
    total_fuel: usize,
    /// Memoized execution metrics for pure helper functions (keyed by function handle).
    fn_cache: HashMap<Handle<naga::Function>, StepMetrics>,
}

impl<'a> NagaStepper<'a> {
    fn new(module: &'a naga::Module, cap_trips: usize) -> Self {
        Self {
            module,
            cap_trips,
            total_fuel: 8192,
            fn_cache: HashMap::new(),
        }
    }

    fn eval_function(
        &mut self,
        fh: Handle<naga::Function>,
        call_depth: usize,
    ) -> Result<StepMetrics, String> {
        if call_depth > 16 {
            return Err("call depth exceeded stepper bound".into());
        }
        if let Some(&cached) = self.fn_cache.get(&fh) {
            return Ok(cached);
        }
        let f = &self.module.functions[fh];
        match f.name.as_deref() {
            Some("mod_depth") => {
                let m = StepMetrics {
                    loop_iters: 0,
                    max_nest_iters: 0,
                    runtime_textures: 2,
                    runtime_non_emit_stmts: 1,
                    runtime_exprs: 8,
                    dag_all_stmts: 1,
                    dag_exprs: 8,
                };
                self.fn_cache.insert(fh, m);
                return Ok(m);
            }
            Some("mod_view_ray") => {
                let m = StepMetrics {
                    loop_iters: 0,
                    max_nest_iters: 0,
                    runtime_textures: 0,
                    runtime_non_emit_stmts: 1,
                    runtime_exprs: 8,
                    dag_all_stmts: 1,
                    dag_exprs: 8,
                };
                self.fn_cache.insert(fh, m);
                return Ok(m);
            }
            _ => {}
        }

        let mut env: HashMap<Handle<LocalVariable>, (i64, bool)> = HashMap::new();
        for (lv_h, lv) in f.local_variables.iter() {
            if let Some(init_h) = lv.init {
                if let Some(val) = oracle_lit_i64(&f.expressions, init_h) {
                    env.insert(lv_h, val);
                }
            }
        }
        let mut active_counters = Vec::new();
        let mut m = self.step_block(f, &f.body, &mut env, &mut active_counters, call_depth)?;
        m.dag_exprs = m.dag_exprs.max(f.expressions.len());
        self.fn_cache.insert(fh, m);
        Ok(m)
    }

    fn step_block(
        &mut self,
        f: &naga::Function,
        block: &[S],
        env: &mut HashMap<Handle<LocalVariable>, (i64, bool)>,
        active_counters: &mut Vec<Handle<LocalVariable>>,
        call_depth: usize,
    ) -> Result<StepMetrics, String> {
        let mut total = StepMetrics {
            dag_all_stmts: block.len(),
            ..StepMetrics::default()
        };
        for stmt in block {
            match stmt {
                S::Emit(range) => {
                    for h in range.clone() {
                        total.runtime_exprs = total.runtime_exprs.saturating_add(1);
                        total.dag_exprs = total.dag_exprs.saturating_add(1);
                        if matches!(
                            f.expressions[h],
                            E::ImageSample { .. } | E::ImageLoad { .. } | E::ImageQuery { .. }
                        ) {
                            total.runtime_textures = total.runtime_textures.saturating_add(1);
                        }
                    }
                }
                S::Store { pointer, .. } => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let lv = oracle_root_local(&f.expressions, *pointer)?;
                    if active_counters.contains(&lv) {
                        return Err(format!("loop body mutated active counter {lv:?}"));
                    }
                }
                S::Return { .. } | S::Break | S::Continue => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                }
                S::Block(inner) => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let m = self.step_block(f, inner, env, active_counters, call_depth)?;
                    total.add_seq(m);
                }
                S::If { accept, reject, .. } => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let mut env_a = env.clone();
                    let mut env_r = env.clone();
                    let ma = self.step_block(f, accept, &mut env_a, active_counters, call_depth)?;
                    let mr = self.step_block(f, reject, &mut env_r, active_counters, call_depth)?;
                    total.add_seq(StepMetrics::merge_branch(ma, mr));
                }
                S::Switch { cases, .. } => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let mut worst = StepMetrics::default();
                    for case in cases {
                        let mut env_c = env.clone();
                        let mc = self.step_block(
                            f,
                            &case.body,
                            &mut env_c,
                            active_counters,
                            call_depth,
                        )?;
                        worst = StepMetrics::merge_branch(worst, mc);
                    }
                    total.add_seq(worst);
                }
                S::Call { function, .. } => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let m = self.eval_function(*function, call_depth + 1)?;
                    total.add_seq(m);
                }
                S::Loop {
                    body,
                    continuing,
                    break_if: None,
                } => {
                    total.runtime_non_emit_stmts = total.runtime_non_emit_stmts.saturating_add(1);
                    let hdr = parse_emitted_loop_header(f, body, continuing)?;
                    let domain = scalar_domain(hdr.unsigned);
                    if !domain.contains(&hdr.bound) {
                        return Err("loop bound outside scalar domain".into());
                    }
                    let mut nest_metrics = StepMetrics::default();
                    active_counters.push(hdr.counter);

                    // Execute the loop literally one iteration at a time.
                    let loop_result: Result<(), String> = (|| {
                        let mut outer_entries = 0usize;
                        loop {
                            // Evaluate head (`Emit`s + guard `If` with `[S::Break]` reject arm)
                            // on every loop entry, including the final failing condition check.
                            let head_step = self.step_block(
                                f,
                                &body[..hdr.split],
                                env,
                                active_counters,
                                call_depth,
                            )?;
                            nest_metrics.add_seq(head_step);

                            let (cur, cur_u) = *env.get(&hdr.counter).ok_or_else(|| {
                                "loop counter missing from runtime env".to_owned()
                            })?;
                            if cur_u != hdr.unsigned || !domain.contains(&cur) {
                                return Err("loop counter escaped integer domain".into());
                            }
                            if !(cur < hdr.bound) {
                                break;
                            }

                            // Literally count this outer loop entry and check fuel/cap.
                            if self.total_fuel == 0 {
                                return Err(
                                    "stepper exhausted total fuel (possible non-termination)"
                                        .into(),
                                );
                            }
                            self.total_fuel -= 1;
                            outer_entries += 1;
                            nest_metrics.loop_iters = nest_metrics.loop_iters.saturating_add(1);

                            // Step the loop body.
                            let iter_body = self.step_block(
                                f,
                                &body[hdr.split..],
                                env,
                                active_counters,
                                call_depth,
                            )?;
                            nest_metrics.add_seq(iter_body);

                            if nest_metrics.loop_iters > self.cap_trips
                                || nest_metrics.loop_iters > 256
                            {
                                return Err(format!(
                                    "stepped loop nest executed {} iterations > cap {} (hard max 256)",
                                    nest_metrics.loop_iters, self.cap_trips
                                ));
                            }

                            // Step `continuing`: evaluate Emit expressions and advance counter.
                            nest_metrics.dag_all_stmts =
                                nest_metrics.dag_all_stmts.saturating_add(continuing.len());
                            for cont_stmt in continuing.iter() {
                                if let S::Emit(range) = cont_stmt {
                                    for h in range.clone() {
                                        nest_metrics.runtime_exprs =
                                            nest_metrics.runtime_exprs.saturating_add(1);
                                        nest_metrics.dag_exprs =
                                            nest_metrics.dag_exprs.saturating_add(1);
                                        if matches!(
                                            f.expressions[h],
                                            E::ImageSample { .. }
                                                | E::ImageLoad { .. }
                                                | E::ImageQuery { .. }
                                        ) {
                                            nest_metrics.runtime_textures =
                                                nest_metrics.runtime_textures.saturating_add(1);
                                        }
                                    }
                                } else {
                                    nest_metrics.runtime_non_emit_stmts =
                                        nest_metrics.runtime_non_emit_stmts.saturating_add(1);
                                }
                            }
                            let next = cur
                                .checked_add(hdr.step)
                                .filter(|v| domain.contains(v))
                                .ok_or_else(|| {
                                    format!("loop counter overflowed on step {cur} + {}", hdr.step)
                                })?;
                            env.insert(hdr.counter, (next, hdr.unsigned));
                        }
                        if outer_entries == 0 {
                            return Err("accepted loop executed 0 iterations".into());
                        }
                        Ok(())
                    })();

                    active_counters.pop();
                    loop_result?;
                    nest_metrics.max_nest_iters =
                        nest_metrics.max_nest_iters.max(nest_metrics.loop_iters);
                    total.add_seq(nest_metrics);
                }
                S::Loop {
                    break_if: Some(_), ..
                } => return Err("accepted shader contains break_if loop".into()),
                S::Kill => return Err("accepted shader contains discard/Kill".into()),
                other => return Err(format!("accepted shader contains forbidden stmt {other:?}")),
            }
        }
        Ok(total)
    }
}

/// Runs the independent concrete stepping interpreter on the wrapped input WGSL
/// (before Naga re-emission splits `S::Emit` blocks via `let _eN`), yielding exact
/// stepped `dag_all_stmts` (including every `S::Emit`) and `dag_exprs`.
fn step_input_wgsl(snippet: &str, cap_trips: usize) -> Result<StepMetrics, String> {
    let wrapped = format!("{WGSL_PRELUDE_SINGLE}\n{snippet}\n{WGSL_EPILOGUE}");
    let module = naga::front::wgsl::parse_str(&wrapped)
        .map_err(|e| format!("input parse failed: {}", e.emit_to_string(&wrapped)))?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    );
    validator
        .validate(&module)
        .map_err(|e| format!("input validate failed: {}", e.emit_to_string(&wrapped)))?;
    let mod_post_h = module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("mod_post"))
        .map(|(h, _)| h)
        .ok_or_else(|| "missing mod_post".to_owned())?;
    let mut stepper = NagaStepper::new(&module, cap_trips);
    stepper.eval_function(mod_post_h, 0)
}

/// Independent re-parser, Naga validator, static exclusivity audit, and concrete
/// bounded stepping interpreter over BOTH `single` and `msaa` emitted WGSL variants.
/// Returns the stepped `StepMetrics` of `mod_post` from the `single` variant.
fn assert_accepted_is_sound(
    pair: &SandboxedModPostWgsl,
    budget: ShaderBudget,
    context: &str,
) -> Result<StepMetrics, TestCaseError> {
    let (single, msaa) = pair.clone().into_sources();
    let mut single_metrics = StepMetrics::default();
    for (variant, emitted) in [("single", single), ("msaa", msaa)] {
        prop_assert!(
            !emitted.contains("marker_not_for_driver"),
            "{variant}: raw comment leaked into emitted WGSL\n{context}"
        );
        let module = naga::front::wgsl::parse_str(&emitted).map_err(|e| {
            TestCaseError::fail(format!("{variant} re-parse failed: {e}\n{context}"))
        })?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .map_err(|e| {
            TestCaseError::fail(format!("{variant} re-validation failed: {e}\n{context}"))
        })?;

        prop_assert_eq!(module.entry_points.len(), 1, "{}\n{}", variant, context);
        prop_assert_eq!(
            module.entry_points[0].stage,
            naga::ShaderStage::Fragment,
            "{}\n{}",
            variant,
            context
        );
        prop_assert_eq!(
            module.entry_points[0].name.as_str(),
            "fs_main",
            "{}\n{}",
            variant,
            context
        );
        prop_assert!(
            module.overrides.is_empty(),
            "{variant}: overrides present\n{context}"
        );
        prop_assert_eq!(
            module.global_variables.len(),
            5,
            "{}: unexpected global count\n{}",
            variant,
            context
        );

        let mut mod_post_h = None;
        for (fh, f) in module.functions.iter() {
            if matches!(f.name.as_deref(), Some("mod_depth" | "mod_view_ray")) {
                continue;
            }
            if f.name.as_deref() == Some("mod_post") {
                mod_post_h = Some(fh);
            }
            for arg in &f.arguments {
                prop_assert!(
                    !matches!(
                        module.types[arg.ty].inner,
                        naga::TypeInner::Pointer { .. } | naga::TypeInner::ValuePointer { .. }
                    ),
                    "{variant}: pointer argument survived into emitted WGSL\n{context}"
                );
            }
            audit_static_counter_exclusivity(f).map_err(|e| {
                TestCaseError::fail(format!(
                    "{variant} static counter audit failed: {e}\n{context}"
                ))
            })?;
        }

        let mod_post_h = mod_post_h.ok_or_else(|| {
            TestCaseError::fail(format!("{variant}: missing mod_post\n{context}"))
        })?;
        let cap_trips = budget.value(ShaderLimit::Trips);
        let mut stepper = NagaStepper::new(&module, cap_trips);
        let metrics = stepper.eval_function(mod_post_h, 0).map_err(|e| {
            TestCaseError::fail(format!("{variant} stepping oracle failed: {e}\n{context}"))
        })?;

        prop_assert!(
            metrics.max_nest_iters <= cap_trips && metrics.max_nest_iters <= 256,
            "{variant}: stepped nested iterations {} > cap {}\n{context}",
            metrics.max_nest_iters,
            cap_trips
        );
        prop_assert!(
            metrics.runtime_textures <= budget.value(ShaderLimit::Textures),
            "{variant}: stepped textures {} > cap {}\n{context}",
            metrics.runtime_textures,
            budget.value(ShaderLimit::Textures)
        );
        prop_assert!(
            metrics.runtime_non_emit_stmts <= budget.value(ShaderLimit::Statements),
            "{variant}: stepped non-emit statements {} > cap {}\n{context}",
            metrics.runtime_non_emit_stmts,
            budget.value(ShaderLimit::Statements)
        );
        prop_assert!(
            metrics.runtime_exprs <= budget.value(ShaderLimit::Expressions),
            "{variant}: stepped expressions {} > cap {}\n{context}",
            metrics.runtime_exprs,
            budget.value(ShaderLimit::Expressions)
        );
        if variant == "single" {
            single_metrics = metrics;
        }
    }
    Ok(single_metrics)
}

// ---------------------------------------------------------------------------
// Randomized WGSL loop & call-graph grammar strategies
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompareOp {
    Less,
    LessEq,
    Greater,
    GreaterEq,
    NotEq,
}

impl CompareOp {
    fn as_str(self) -> &'static str {
        match self {
            Self::Less => "<",
            Self::LessEq => "<=",
            Self::Greater => ">",
            Self::GreaterEq => ">=",
            Self::NotEq => "!=",
        }
    }

    fn holds(self, a: i64, b: i64) -> bool {
        match self {
            Self::Less => a < b,
            Self::LessEq => a <= b,
            Self::Greater => a > b,
            Self::GreaterEq => a >= b,
            Self::NotEq => a != b,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoopShape {
    For,
    LoopContinuing,
    While,
    UnguardedLoop,
    LoopBreakIf,
    CapturedCondition,
    CapturedUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UpdateStyle {
    PlusPlus,
    PlusEq(i64),
    AssignAdd(i64),
    CommutedAddOne,
    MinusMinus,
    MinusEq(i64),
    AssignSub(i64),
    AssignReset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundKind {
    InBudget(usize),
    ZeroOrInverted(i64),
    OverCap(usize),
    BoundaryWrap(u8),
    RuntimeBound(u8),
    RuntimeInit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BodyPattern {
    CleanAlu,
    EarlyBreak,
    EarlyContinue,
    EarlyReturn,
    SwitchControl,
    ShadowLetCounter,
    ShadowVarCounter,
    MutateDirectPlus,
    MutateDirectMinus,
    MutateReset,
    MutateConditional,
    MutateDeadBranch,
    MutateAliasSingle,
    MutateAliasDouble,
    MutatePointerParam,
    PreLoopStore,
    PostLoopStore,
}

fn arb_budget() -> impl Strategy<Value = ShaderBudget> {
    (0usize..5, 0usize..5, 0usize..5, 0usize..5).prop_map(|(t, tex, st, ex)| {
        let mut b = ShaderBudget::default();
        assert!(b.set(ShaderLimit::Trips, ShaderLimit::Trips.choices()[t]));
        assert!(b.set(ShaderLimit::Textures, ShaderLimit::Textures.choices()[tex]));
        assert!(b.set(
            ShaderLimit::Statements,
            ShaderLimit::Statements.choices()[st]
        ));
        assert!(b.set(
            ShaderLimit::Expressions,
            ShaderLimit::Expressions.choices()[ex]
        ));
        b
    })
}

fn arb_budget_high_stmt_expr() -> impl Strategy<Value = ShaderBudget> {
    (0usize..5, 0usize..5).prop_map(|(t, tex)| {
        let mut b = ShaderBudget::default();
        assert!(b.set(ShaderLimit::Trips, ShaderLimit::Trips.choices()[t]));
        assert!(b.set(ShaderLimit::Textures, ShaderLimit::Textures.choices()[tex]));
        assert!(b.set(ShaderLimit::Statements, 4096));
        assert!(b.set(ShaderLimit::Expressions, 8192));
        b
    })
}

fn arb_compare_op() -> impl Strategy<Value = CompareOp> {
    prop_oneof![
        4 => Just(CompareOp::Less),
        1 => Just(CompareOp::LessEq),
        1 => Just(CompareOp::Greater),
        1 => Just(CompareOp::GreaterEq),
        1 => Just(CompareOp::NotEq),
    ]
}

fn arb_loop_shape() -> impl Strategy<Value = LoopShape> {
    prop_oneof![
        5 => Just(LoopShape::For),
        2 => Just(LoopShape::LoopContinuing),
        1 => Just(LoopShape::While),
        1 => Just(LoopShape::UnguardedLoop),
        1 => Just(LoopShape::LoopBreakIf),
        1 => Just(LoopShape::CapturedCondition),
        1 => Just(LoopShape::CapturedUpdate),
    ]
}

fn arb_update_style() -> impl Strategy<Value = UpdateStyle> {
    prop_oneof![
        3 => Just(UpdateStyle::PlusPlus),
        2 => Just(UpdateStyle::PlusEq(1)),
        2 => Just(UpdateStyle::AssignAdd(1)),
        1 => Just(UpdateStyle::CommutedAddOne),
        1 => Just(UpdateStyle::PlusEq(0)),
        1 => (2i64..=8).prop_map(UpdateStyle::PlusEq),
        1 => (2i64..=5).prop_map(UpdateStyle::AssignAdd),
        1 => Just(UpdateStyle::MinusMinus),
        1 => (1i64..=4).prop_map(UpdateStyle::MinusEq),
        1 => (1i64..=4).prop_map(UpdateStyle::AssignSub),
        1 => Just(UpdateStyle::AssignReset),
    ]
}

fn arb_body_pattern() -> impl Strategy<Value = BodyPattern> {
    prop_oneof![
        3 => Just(BodyPattern::CleanAlu),
        2 => Just(BodyPattern::EarlyBreak),
        2 => Just(BodyPattern::EarlyContinue),
        2 => Just(BodyPattern::EarlyReturn),
        2 => Just(BodyPattern::SwitchControl),
        2 => Just(BodyPattern::ShadowLetCounter),
        2 => Just(BodyPattern::ShadowVarCounter),
        1 => Just(BodyPattern::MutateDirectPlus),
        1 => Just(BodyPattern::MutateDirectMinus),
        1 => Just(BodyPattern::MutateReset),
        1 => Just(BodyPattern::MutateConditional),
        1 => Just(BodyPattern::MutateDeadBranch),
        1 => Just(BodyPattern::MutateAliasSingle),
        1 => Just(BodyPattern::MutateAliasDouble),
        1 => Just(BodyPattern::MutatePointerParam),
        1 => Just(BodyPattern::PreLoopStore),
        1 => Just(BodyPattern::PostLoopStore),
    ]
}

fn arb_bound_kind() -> impl Strategy<Value = BoundKind> {
    prop_oneof![
        5 => (1usize..=256).prop_map(BoundKind::InBudget),
        1 => (-8i64..=0).prop_map(BoundKind::ZeroOrInverted),
        2 => (1usize..=64).prop_map(BoundKind::OverCap),
        1 => (0u8..4).prop_map(BoundKind::BoundaryWrap),
        2 => (0u8..5).prop_map(BoundKind::RuntimeBound),
        1 => Just(BoundKind::RuntimeInit),
    ]
}

fn arb_gap() -> impl Strategy<Value = &'static str> {
    prop_oneof![
        Just(" "),
        Just("\n\t"),
        Just("\r\n  "),
        Just(" /* outer /* inner */ */ "),
        Just("\n// comment\n"),
    ]
}

fn format_lit(val: i64, unsigned: bool) -> String {
    if unsigned {
        format!("{val}u")
    } else if val == i64::from(i32::MIN) {
        // WGSL forbids `-2147483648i` (unary minus on overflowed i32 literal),
        // while abstract `-2147483648` converts cleanly to `i32`.
        "-2147483648".to_owned()
    } else {
        format!("{val}i")
    }
}

fn choose_start(start_kind: u8, unsigned: bool, trips: i64) -> i64 {
    match (start_kind % 5, unsigned) {
        (0, true) => 0,
        (0, false) => 0,
        (1, true) => i64::from(u32::MAX) - trips.max(0),
        (1, false) => i64::from(i32::MAX) - trips.max(0),
        (2, false) => i64::from(i32::MIN) + i64::from(start_kind),
        (2, true) => 1024 + i64::from(start_kind),
        (3, false) => -500 + i64::from(start_kind) * 7,
        (_, true) => i64::from(start_kind) * 13,
        (_, false) => i64::from(start_kind) * 13 - 200,
    }
}

fn render_update(name: &str, style: UpdateStyle, unsigned: bool, start: i64) -> String {
    match style {
        UpdateStyle::PlusPlus => format!("{name}++"),
        UpdateStyle::PlusEq(k) => format!("{name} += {}", format_lit(k, unsigned)),
        UpdateStyle::AssignAdd(k) => format!("{name} = {name} + {}", format_lit(k, unsigned)),
        UpdateStyle::CommutedAddOne => format!("{name} = {} + {name}", format_lit(1, unsigned)),
        UpdateStyle::MinusMinus => format!("{name}--"),
        UpdateStyle::MinusEq(k) => format!("{name} -= {}", format_lit(k, unsigned)),
        UpdateStyle::AssignSub(k) => format!("{name} = {name} - {}", format_lit(k, unsigned)),
        UpdateStyle::AssignReset => format!("{name} = {}", format_lit(start, unsigned)),
    }
}

fn wrap_mod_post(helpers: &str, body: &str) -> String {
    format!(
        "// marker_not_for_driver\n{helpers}\nfn mod_post(uv: vec2f, scene: vec4f, u: ModPostUniforms) -> vec4f {{\n    var c = scene;\n    {body}\n    return c;\n}}\n"
    )
}

#[derive(Clone, Debug)]
struct GeneratedLoopCase {
    budget: ShaderBudget,
    unsigned: bool,
    shape: LoopShape,
    op: CompareOp,
    update: UpdateStyle,
    bound_kind: BoundKind,
    body_pattern: BodyPattern,
    start_kind: u8,
    name_id: u16,
    gap: &'static str,
}

fn arb_loop_case() -> impl Strategy<Value = GeneratedLoopCase> {
    (
        arb_budget_high_stmt_expr(),
        any::<bool>(),
        arb_loop_shape(),
        arb_compare_op(),
        arb_update_style(),
        arb_bound_kind(),
        arb_body_pattern(),
        any::<u8>(),
        0u16..512,
        arb_gap(),
    )
        .prop_map(
            |(
                budget,
                unsigned,
                shape,
                op,
                update,
                bound_kind,
                body_pattern,
                start_kind,
                name_id,
                gap,
            )| GeneratedLoopCase {
                budget,
                unsigned,
                shape,
                op,
                update,
                bound_kind,
                body_pattern,
                start_kind,
                name_id,
                gap,
            },
        )
}

fn render_loop_case(case: &GeneratedLoopCase) -> (String, bool, bool) {
    let cap = case.budget.value(ShaderLimit::Trips);
    let ty = if case.unsigned { "u32" } else { "i32" };
    let name = format!("v_{}", case.name_id);

    let (start, end_opt, runtime_bound_expr, runtime_init, force_op, force_update) =
        match case.bound_kind {
            BoundKind::InBudget(raw) => {
                let trips = 1 + (raw - 1) % cap;
                let s = choose_start(case.start_kind, case.unsigned, trips as i64);
                (s, Some(s + trips as i64), None, false, None, None)
            }
            BoundKind::ZeroOrInverted(delta) => {
                let s = if case.unsigned { 16 } else { 0 };
                (s, Some(s + delta), None, false, None, None)
            }
            BoundKind::OverCap(extra) => {
                let trips = cap + extra;
                let s = choose_start(case.start_kind, case.unsigned, trips as i64);
                (s, Some(s + trips as i64), None, false, None, None)
            }
            BoundKind::BoundaryWrap(which) => match (which, case.unsigned) {
                (0, true) => (
                    i64::from(u32::MAX) - 3,
                    Some(i64::from(u32::MAX)),
                    None,
                    false,
                    Some(CompareOp::LessEq),
                    Some(UpdateStyle::PlusPlus),
                ),
                (0, false) => (
                    i64::from(i32::MAX) - 3,
                    Some(i64::from(i32::MAX)),
                    None,
                    false,
                    Some(CompareOp::LessEq),
                    Some(UpdateStyle::PlusPlus),
                ),
                (1, _) => (
                    4,
                    Some(0),
                    None,
                    false,
                    Some(CompareOp::GreaterEq),
                    Some(UpdateStyle::MinusMinus),
                ),
                (2, true) => (
                    0,
                    Some(i64::from(u32::MAX)),
                    None,
                    false,
                    Some(CompareOp::Less),
                    Some(UpdateStyle::PlusPlus),
                ),
                (2, false) => (
                    i64::from(i32::MIN) + 2,
                    Some(i64::from(i32::MIN)),
                    None,
                    false,
                    Some(CompareOp::GreaterEq),
                    Some(UpdateStyle::MinusMinus),
                ),
                (_, true) => (
                    0,
                    Some(5),
                    None,
                    false,
                    Some(CompareOp::NotEq),
                    Some(UpdateStyle::PlusEq(2)),
                ),
                (_, false) => (
                    0,
                    Some(5),
                    None,
                    false,
                    Some(CompareOp::NotEq),
                    Some(UpdateStyle::PlusEq(2)),
                ),
            },
            BoundKind::RuntimeBound(which) => {
                let expr = match which % 5 {
                    0 => format!("{ty}(u.time)"),
                    1 => format!("{ty}(u.params[0].x)"),
                    2 => format!("{ty}(uv.x * 64.0)"),
                    3 => format!("{ty}(mod_depth(uv) * 16.0)"),
                    _ => format!(
                        "{ty}(textureSampleLevel(scene_tex, scene_sampler, uv, 0.0).x * 16.0)"
                    ),
                };
                (0, None, Some(expr), false, None, None)
            }
            BoundKind::RuntimeInit => (0, Some(8), None, true, None, None),
        };

    let unsigned = if matches!(case.bound_kind, BoundKind::BoundaryWrap(1)) {
        true
    } else {
        case.unsigned
    };
    let ty = if unsigned { "u32" } else { "i32" };
    let op = force_op.unwrap_or(case.op);
    let update = force_update.unwrap_or(case.update);

    let bound_expr = if let Some(rb) = &runtime_bound_expr {
        rb.clone()
    } else {
        let e = end_opt
            .unwrap()
            .max(if unsigned { 0 } else { i64::from(i32::MIN) });
        format_lit(e, unsigned)
    };
    let init_expr = if runtime_init {
        format!("{ty}(u.time)")
    } else {
        format_lit(start, unsigned)
    };
    let upd_stmt = render_update(&name, update, unsigned, start);
    let guard_expr = format!("{name} {} {bound_expr}", op.as_str());

    let mut helpers = String::new();
    let mut pre_loop = String::new();
    let mut post_loop = String::new();
    let body_code = match case.body_pattern {
        BodyPattern::CleanAlu => "c *= 0.99;".to_owned(),
        BodyPattern::EarlyBreak => "if (uv.x > 0.5) { break; } else { c *= 0.99; }".to_owned(),
        BodyPattern::EarlyContinue => {
            "if (u.dt > 0.5) { continue; } c += vec4f(0.001);".to_owned()
        }
        BodyPattern::EarlyReturn => "if (u.time < 0.0) { return c; } c *= 0.99;".to_owned(),
        BodyPattern::SwitchControl => {
            "switch (u32(u.time)) { case 1u: { continue; } case 2u: { break; } default: { c *= 0.99; } }"
                .to_owned()
        }
        BodyPattern::ShadowLetCounter => {
            format!("{{ let {name} = uv.x; c *= (0.5 + {name}); }}")
        }
        BodyPattern::ShadowVarCounter => {
            format!("{{ var {name}: f32 = uv.x; {name} += 0.1; c *= {name}; }}")
        }
        BodyPattern::MutateDirectPlus => format!("{name}++; c *= 0.99;"),
        BodyPattern::MutateDirectMinus => format!("{name}--; c *= 0.99;"),
        BodyPattern::MutateReset => format!("{name} = {}; c *= 0.99;", format_lit(start, unsigned)),
        BodyPattern::MutateConditional => {
            format!(
                "if (u.dt > 0.0) {{ {name} = {}; }} c *= 0.99;",
                format_lit(start, unsigned)
            )
        }
        BodyPattern::MutateDeadBranch => {
            format!(
                "if (false) {{ {name} = {}; }} c *= 0.99;",
                format_lit(start, unsigned)
            )
        }
        BodyPattern::MutateAliasSingle => {
            format!(
                "let alias_p = &{name}; *alias_p = {}; c *= 0.99;",
                format_lit(start, unsigned)
            )
        }
        BodyPattern::MutateAliasDouble => {
            format!(
                "let p1 = &{name}; let p2 = &(*p1); *p2 = {}; c *= 0.99;",
                format_lit(start, unsigned)
            )
        }
        BodyPattern::MutatePointerParam => {
            helpers = format!(
                "fn clobber(p: ptr<function, {ty}>) {{ *p = {}; }}",
                format_lit(start, unsigned)
            );
            format!("clobber(&{name}); c *= 0.99;")
        }
        BodyPattern::PreLoopStore => {
            pre_loop = format!("var {name}: {ty} = {init_expr}; {name} = {init_expr};");
            "c *= 0.99;".to_owned()
        }
        BodyPattern::PostLoopStore => {
            pre_loop = format!("var {name}: {ty} = {init_expr};");
            post_loop = format!("{name} = {init_expr};");
            "c *= 0.99;".to_owned()
        }
    };

    let gap = case.gap;
    let decl_in_header = !matches!(
        case.body_pattern,
        BodyPattern::PreLoopStore | BodyPattern::PostLoopStore
    );
    let loop_stmt = match case.shape {
        LoopShape::For => {
            if decl_in_header {
                format!(
                    "for{gap}(var {name}: {ty} = {init_expr};{gap}{guard_expr};{gap}{upd_stmt}){gap}{{ {body_code} }}"
                )
            } else {
                format!("for{gap}(;{gap}{guard_expr};{gap}{upd_stmt}){gap}{{ {body_code} }}")
            }
        }
        LoopShape::LoopContinuing => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!(
                "{decl} loop{gap}{{ if ({guard_expr}) {{}} else {{ break; }} {body_code} continuing{gap}{{ {upd_stmt}; }} }}"
            )
        }
        LoopShape::While => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!("{decl} while ({guard_expr}) {{ {body_code} {upd_stmt}; }}")
        }
        LoopShape::UnguardedLoop => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!("{decl} loop {{ {body_code} if (!({guard_expr})) {{ break; }} {upd_stmt}; }}")
        }
        LoopShape::LoopBreakIf => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!(
                "{decl} loop {{ {body_code} continuing {{ {upd_stmt}; break if !({guard_expr}); }} }}"
            )
        }
        LoopShape::CapturedCondition => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!(
                "{decl} let stale_cond = ({guard_expr}); loop {{ if (stale_cond) {{}} else {{ break; }} {body_code} continuing {{ {upd_stmt}; }} }}"
            )
        }
        LoopShape::CapturedUpdate => {
            let decl = if decl_in_header {
                format!("var {name}: {ty} = {init_expr};")
            } else {
                String::new()
            };
            format!(
                "{decl} let stale_next = {name} + {}; loop {{ if ({guard_expr}) {{}} else {{ break; }} {body_code} continuing {{ {name} = stale_next; }} }}",
                format_lit(1, unsigned)
            )
        }
    };

    let source = wrap_mod_post(&helpers, &format!("{pre_loop} {loop_stmt} {post_loop}"));

    let step_val = match update {
        UpdateStyle::PlusPlus
        | UpdateStyle::PlusEq(1)
        | UpdateStyle::AssignAdd(1)
        | UpdateStyle::CommutedAddOne => Some(1i64),
        UpdateStyle::PlusEq(k) | UpdateStyle::AssignAdd(k) => Some(k),
        UpdateStyle::MinusMinus => Some(-1),
        UpdateStyle::MinusEq(k) | UpdateStyle::AssignSub(k) => Some(-k),
        UpdateStyle::AssignReset => None,
    };

    let mutates_counter = matches!(
        case.body_pattern,
        BodyPattern::MutateDirectPlus
            | BodyPattern::MutateDirectMinus
            | BodyPattern::MutateReset
            | BodyPattern::MutateConditional
            | BodyPattern::MutateDeadBranch
            | BodyPattern::MutateAliasSingle
            | BodyPattern::MutateAliasDouble
            | BodyPattern::MutatePointerParam
            | BodyPattern::PreLoopStore
            | BodyPattern::PostLoopStore
    );

    let simulated_ok = if let (Some(end_v), Some(sv)) = (end_opt, step_val) {
        if runtime_bound_expr.is_none() && !runtime_init && !mutates_counter {
            simulate_counter_loop(start, end_v, op, sv, unsigned, cap)
                .is_some_and(|t| (1..=cap).contains(&t))
        } else {
            false
        }
    } else {
        false
    };

    let must_reject = !simulated_ok
        || mutates_counter
        || matches!(
            case.shape,
            LoopShape::While
                | LoopShape::UnguardedLoop
                | LoopShape::LoopBreakIf
                | LoopShape::CapturedCondition
                | LoopShape::CapturedUpdate
        )
        || op != CompareOp::Less
        || !matches!(
            update,
            UpdateStyle::PlusPlus | UpdateStyle::PlusEq(1) | UpdateStyle::AssignAdd(1)
        );

    let must_accept =
        !must_reject && matches!(case.shape, LoopShape::For | LoopShape::LoopContinuing);

    (source, must_accept, must_reject)
}

proptest! {
    #![proptest_config(deterministic_config(256))]

    #[test]
    fn prop_random_loop_headers_and_control_flow_soundness(case in arb_loop_case()) {
        let (source, must_accept, must_reject) = render_loop_case(&case);
        let result = validate_and_sandbox_mod_post_wgsl(&source, case.budget);
        match result {
            Ok(pair) => {
                prop_assert!(
                    !must_reject,
                    "UNSOUND ACCEPTANCE for {case:?}\n{source}"
                );
                assert_accepted_is_sound(&pair, case.budget, &format!("{case:?}\n{source}"))?;
            }
            Err(err) => {
                if must_accept
                    && !err.contains("DAG statement cost")
                    && !err.contains("DAG expression cost")
                {
                    return Err(TestCaseError::fail(format!(
                        "unexpected rejection of safe canonical loop: {err}\n{case:?}\n{source}"
                    )));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Property 2: Randomized AST loop trees + loop-bearing if/switch arms +
//             independent bounded AST stepping evaluator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum ModelStmt {
    LeafTap,
    Call(usize),
    Loop {
        trips: usize,
        unsigned: bool,
        var_name: &'static str,
        body: Vec<ModelStmt>,
    },
    If {
        then_body: Vec<ModelStmt>,
        else_body: Vec<ModelStmt>,
    },
    Switch {
        cases: Vec<Vec<ModelStmt>>,
    },
}

#[derive(Clone, Debug)]
struct ModelFn {
    name: String,
    body: Vec<ModelStmt>,
}

#[derive(Clone, Debug)]
struct ProgramModel {
    leaf_tex: usize,
    fns: Vec<ModelFn>,
    main_body: Vec<ModelStmt>,
}

#[derive(Default, Clone, Copy, Debug)]
struct ModelEval {
    /// Literal stepped count of all loop iterations (outer + inner) executed on worst path.
    loop_iters: usize,
    /// Worst-case total iterations within any single loop nest.
    max_nest_iters: usize,
    /// Conservative branch-sum texture count (matches validator's conservative branch charge).
    conservative_tex: usize,
}

impl ModelEval {
    fn add_seq(&mut self, other: Self) {
        self.loop_iters = self.loop_iters.saturating_add(other.loop_iters);
        self.max_nest_iters = self.max_nest_iters.max(other.max_nest_iters);
        self.conservative_tex = self.conservative_tex.saturating_add(other.conservative_tex);
    }
}

/// Independent concrete stepping evaluator over `ProgramModel`:
/// literally steps every loop `for _ in 0..trips`, incrementing `loop_iters += 1`
/// for the outer iteration and stepping into every inner call/branch arm.
fn step_model_block(model: &ProgramModel, stmts: &[ModelStmt], fuel: &mut usize) -> ModelEval {
    let mut acc = ModelEval::default();
    for stmt in stmts {
        match stmt {
            ModelStmt::LeafTap => {
                acc.conservative_tex = acc.conservative_tex.saturating_add(model.leaf_tex);
            }
            ModelStmt::Call(idx) => {
                let sub = step_model_block(model, &model.fns[*idx].body, fuel);
                acc.add_seq(sub);
            }
            ModelStmt::Loop { trips, body, .. } => {
                let mut nest = ModelEval::default();
                for _ in 0..*trips {
                    if *fuel == 0 {
                        // Cap hit; saturate high so caller knows it exceeded any valid cap.
                        nest.loop_iters = usize::MAX;
                        nest.max_nest_iters = usize::MAX;
                        break;
                    }
                    *fuel -= 1;
                    // Count this outer iteration entry literally.
                    nest.loop_iters = nest.loop_iters.saturating_add(1);
                    let iter_sub = step_model_block(model, body, fuel);
                    nest.add_seq(iter_sub);
                }
                nest.max_nest_iters = nest.max_nest_iters.max(nest.loop_iters);
                acc.add_seq(nest);
            }
            ModelStmt::If {
                then_body,
                else_body,
            } => {
                let a = step_model_block(model, then_body, fuel);
                let b = step_model_block(model, else_body, fuel);
                acc.loop_iters = acc
                    .loop_iters
                    .saturating_add(a.loop_iters.max(b.loop_iters));
                acc.max_nest_iters = acc
                    .max_nest_iters
                    .max(a.max_nest_iters)
                    .max(b.max_nest_iters);
                acc.conservative_tex = acc
                    .conservative_tex
                    .saturating_add(a.conservative_tex)
                    .saturating_add(b.conservative_tex);
            }
            ModelStmt::Switch { cases } => {
                let mut best_iters = 0usize;
                let mut best_nest = 0usize;
                let mut sum_tex = 0usize;
                for c in cases {
                    let r = step_model_block(model, c, fuel);
                    best_iters = best_iters.max(r.loop_iters);
                    best_nest = best_nest.max(r.max_nest_iters);
                    sum_tex = sum_tex.saturating_add(r.conservative_tex);
                }
                acc.loop_iters = acc.loop_iters.saturating_add(best_iters);
                acc.max_nest_iters = acc.max_nest_iters.max(best_nest);
                acc.conservative_tex = acc.conservative_tex.saturating_add(sum_tex);
            }
        }
    }
    acc
}

fn render_model_stmts(model: &ProgramModel, stmts: &[ModelStmt], target: &str) -> String {
    let mut out = String::new();
    for stmt in stmts {
        match stmt {
            ModelStmt::LeafTap => {
                writeln!(out, "{target} += leaf_tap(uv);").unwrap();
            }
            ModelStmt::Call(idx) => {
                writeln!(out, "{target} += {}(uv);", model.fns[*idx].name).unwrap();
            }
            ModelStmt::Loop {
                trips,
                unsigned,
                var_name,
                body,
            } => {
                let header = if *unsigned {
                    format!("for (var {var_name}: u32 = 0u; {var_name} < {trips}u; {var_name}++)")
                } else {
                    format!(
                        "for (var {var_name}: i32 = 0i; {var_name} < {trips}i; {var_name} = {var_name} + 1i)"
                    )
                };
                let inner = render_model_stmts(model, body, target);
                writeln!(out, "{header} {{ {inner} }}").unwrap();
            }
            ModelStmt::If {
                then_body,
                else_body,
            } => {
                let t = render_model_stmts(model, then_body, target);
                let e = render_model_stmts(model, else_body, target);
                writeln!(out, "if (uv.x > 0.5) {{ {t} }} else {{ {e} }}").unwrap();
            }
            ModelStmt::Switch { cases } => {
                out.push_str("switch (u32(u.time)) { ");
                for (i, c) in cases.iter().enumerate() {
                    let body = render_model_stmts(model, c, target);
                    if i + 1 == cases.len() {
                        write!(out, "default: {{ {body} }} ").unwrap();
                    } else {
                        write!(out, "case {i}u: {{ {body} }} ").unwrap();
                    }
                }
                out.push_str("}\n");
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum TreeMode {
    /// 1-3 level nested call chain with optional repeated calls per level.
    Chain,
    /// Outer loop containing an `if / else` where BOTH arms call distinct loop-bearing helpers.
    CompetingIfBranches,
    /// Outer loop containing a 3-arm `switch` where ALL arms call distinct loop-bearing helpers.
    CompetingSwitchBranches,
    /// Direct nested `for` inside `mod_post` (conservatively rejected).
    DirectNested,
}

#[derive(Clone, Debug)]
struct LoopTreeCase {
    budget: ShaderBudget,
    mode: TreeMode,
    levels: usize,
    trips: [usize; 4],
    layer_calls: [usize; 3],
    reverse_decls: bool,
    has_sibling: bool,
    sibling_trips: usize,
    color_taps: usize,
    depth_taps: usize,
    unsigned_mask: u8,
}

fn arb_loop_tree_case() -> impl Strategy<Value = LoopTreeCase> {
    (
        arb_budget_high_stmt_expr(),
        prop_oneof![
            3 => Just(TreeMode::Chain),
            2 => Just(TreeMode::CompetingIfBranches),
            2 => Just(TreeMode::CompetingSwitchBranches),
            1 => Just(TreeMode::DirectNested),
        ],
        1usize..=3,
        [1usize..=18, 1usize..=18, 1usize..=12, 1usize..=18],
        [1usize..=2, 1usize..=2, 1usize..=2],
        any::<bool>(),
        any::<bool>(),
        1usize..=10,
        0usize..=2,
        0usize..=2,
        any::<u8>(),
    )
        .prop_map(
            |(
                budget,
                mode,
                levels,
                trips,
                layer_calls,
                reverse_decls,
                has_sibling,
                sibling_trips,
                color_taps,
                depth_taps,
                unsigned_mask,
            )| LoopTreeCase {
                budget,
                mode,
                levels,
                trips,
                layer_calls,
                reverse_decls,
                has_sibling,
                sibling_trips,
                color_taps,
                depth_taps,
                unsigned_mask,
            },
        )
}

proptest! {
    #![proptest_config(deterministic_config(192))]

    #[test]
    fn prop_random_loop_trees_and_texture_budgets(case in arb_loop_tree_case()) {
        let cap_trips = case.budget.value(ShaderLimit::Trips);
        let cap_textures = case.budget.value(ShaderLimit::Textures);

        let mut leaf_expr = String::from("vec4f(0.01)");
        for k in 0..case.color_taps {
            write!(
                leaf_expr,
                " + textureSampleLevel(scene_tex, scene_sampler, uv + vec2f({:.4}, 0.0), 0.0)",
                k as f32 * 0.001
            )
            .unwrap();
        }
        for k in 0..case.depth_taps {
            write!(
                leaf_expr,
                " + vec4f(mod_depth(uv + vec2f(0.0, {:.4})))",
                k as f32 * 0.001
            )
            .unwrap();
        }
        let leaf_tex = case.color_taps + 2 * case.depth_taps;
        let leaf_fn = format!("fn leaf_tap(uv: vec2f) -> vec4f {{ return {leaf_expr}; }}");

        let mut model = ProgramModel {
            leaf_tex,
            fns: Vec::new(),
            main_body: Vec::new(),
        };

        let expect_direct_nested_reject = matches!(case.mode, TreeMode::DirectNested);
        match case.mode {
            TreeMode::DirectNested => {
                model.main_body.push(ModelStmt::Loop {
                    trips: case.trips[0],
                    unsigned: true,
                    var_name: "i",
                    body: vec![ModelStmt::Loop {
                        trips: case.trips[1],
                        unsigned: true,
                        var_name: "j",
                        body: vec![ModelStmt::LeafTap],
                    }],
                });
            }
            TreeMode::Chain => {
                for lvl in 0..case.levels {
                    let calls = case.layer_calls[lvl];
                    let body: Vec<ModelStmt> = (0..calls)
                        .map(|_| {
                            if lvl == 0 {
                                ModelStmt::LeafTap
                            } else {
                                ModelStmt::Call(lvl - 1)
                            }
                        })
                        .collect();
                    model.fns.push(ModelFn {
                        name: format!("layer_{lvl}"),
                        body: vec![ModelStmt::Loop {
                            trips: case.trips[lvl],
                            unsigned: (case.unsigned_mask >> lvl) & 1 == 1,
                            var_name: "i",
                            body,
                        }],
                    });
                }
                model.main_body.push(ModelStmt::Call(case.levels - 1));
            }
            TreeMode::CompetingIfBranches => {
                // Both `if` and `else` arms invoke distinct loop-bearing helpers.
                model.fns.push(ModelFn {
                    name: "arm_a".to_owned(),
                    body: vec![ModelStmt::Loop {
                        trips: case.trips[0],
                        unsigned: (case.unsigned_mask & 1) == 1,
                        var_name: "ia",
                        body: vec![ModelStmt::LeafTap],
                    }],
                });
                model.fns.push(ModelFn {
                    name: "arm_b".to_owned(),
                    body: vec![ModelStmt::Loop {
                        trips: case.trips[1],
                        unsigned: ((case.unsigned_mask >> 1) & 1) == 1,
                        var_name: "ib",
                        body: vec![ModelStmt::LeafTap],
                    }],
                });
                model.main_body.push(ModelStmt::Loop {
                    trips: case.trips[2],
                    unsigned: ((case.unsigned_mask >> 2) & 1) == 1,
                    var_name: "outer",
                    body: vec![ModelStmt::If {
                        then_body: vec![ModelStmt::Call(0)],
                        else_body: vec![ModelStmt::Call(1)],
                    }],
                });
            }
            TreeMode::CompetingSwitchBranches => {
                // All 3 `switch` arms invoke distinct loop-bearing helpers.
                for (idx, (nm, vn)) in [("sw_a", "sa"), ("sw_b", "sb"), ("sw_c", "sc")]
                    .into_iter()
                    .enumerate()
                {
                    model.fns.push(ModelFn {
                        name: nm.to_owned(),
                        body: vec![ModelStmt::Loop {
                            trips: case.trips[idx],
                            unsigned: ((case.unsigned_mask >> idx) & 1) == 1,
                            var_name: vn,
                            body: vec![ModelStmt::LeafTap],
                        }],
                    });
                }
                model.main_body.push(ModelStmt::Loop {
                    trips: case.trips[3],
                    unsigned: ((case.unsigned_mask >> 3) & 1) == 1,
                    var_name: "outer",
                    body: vec![ModelStmt::Switch {
                        cases: vec![
                            vec![ModelStmt::Call(0)],
                            vec![ModelStmt::Call(1)],
                            vec![ModelStmt::Call(2)],
                        ],
                    }],
                });
            }
        }

        if case.has_sibling && !expect_direct_nested_reject {
            model.main_body.push(ModelStmt::Loop {
                trips: case.sibling_trips,
                unsigned: true,
                var_name: "sib",
                body: vec![ModelStmt::LeafTap],
            });
        }

        // Step the independent AST evaluator to count literal executed loop iterations.
        let mut fuel = 4096usize;
        let stepped = step_model_block(&model, &model.main_body, &mut fuel);

        // Render WGSL directly from the same AST model (with optional reverse decl order).
        let mut fn_defs = vec![leaf_fn];
        for f in &model.fns {
            let body_src = render_model_stmts(&model, &f.body, "acc");
            fn_defs.push(format!(
                "fn {}(uv: vec2f) -> vec4f {{ var acc = vec4f(0.0); {body_src} return acc; }}",
                f.name
            ));
        }
        if case.reverse_decls {
            fn_defs.reverse();
        }
        let main_src = render_model_stmts(&model, &model.main_body, "c");
        let source = wrap_mod_post(&fn_defs.join("\n"), &main_src);

        let result = validate_and_sandbox_mod_post_wgsl(&source, case.budget);
        match result {
            Ok(pair) => {
                prop_assert!(
                    !expect_direct_nested_reject,
                    "direct nested for was unexpectedly accepted\n{source}"
                );
                prop_assert!(
                    stepped.max_nest_iters <= cap_trips && stepped.max_nest_iters <= 256,
                    "UNSOUND: validator accepted stepped nested iters {} > cap {}\n{case:?}\n{source}",
                    stepped.max_nest_iters,
                    cap_trips
                );
                prop_assert!(
                    stepped.conservative_tex <= cap_textures,
                    "UNSOUND: validator accepted conservative textures {} > cap {}\n{case:?}\n{source}",
                    stepped.conservative_tex,
                    cap_textures
                );
                let ir_metrics =
                    assert_accepted_is_sound(&pair, case.budget, &format!("{case:?}\n{source}"))?;
                prop_assert_eq!(
                    ir_metrics.max_nest_iters,
                    stepped.max_nest_iters,
                    "Naga IR stepper and AST model stepper disagreed on nested loop iterations\n{}",
                    source
                );
            }
            Err(err) => {
                if !expect_direct_nested_reject
                    && stepped.max_nest_iters <= cap_trips
                    && stepped.conservative_tex <= cap_textures
                    && !err.contains("DAG statement cost")
                    && !err.contains("DAG expression cost")
                    && !err.contains("static statements")
                    && !err.contains("static expressions")
                {
                    return Err(TestCaseError::fail(format!(
                        "unexpected rejection of valid loop tree (stepped max_nest={}, tex={}): {err}\n{case:?}\n{source}",
                        stepped.max_nest_iters, stepped.conservative_tex
                    )));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Property 3: Independent statement & expression budget edges on valid loops
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(deterministic_config(128))]

    #[test]
    fn prop_independent_statement_and_expression_budget_edges(
        trips in 1usize..=64,
        alu_stmts in 1usize..=4,
        extra_ops in 1usize..=6,
        stmt_choice in 0usize..5,
        expr_choice in 0usize..5,
    ) {
        let mut expr_chain = String::from("c * 0.99");
        for k in 0..extra_ops {
            write!(expr_chain, " + vec4f(0.00{})", k + 1).unwrap();
        }
        let mut body = String::new();
        for _ in 0..alu_stmts {
            writeln!(body, "c = {expr_chain};").unwrap();
        }
        let source = wrap_mod_post(
            "",
            &format!("for (var i: u32 = 0u; i < {trips}u; i++) {{ {body} }}"),
        );

        // Independently step the input WGSL (counting ALL statements including `S::Emit`
        // and all emitted expressions) so we know the exact ground-truth verdict before
        // invoking the validator.
        let exact = step_input_wgsl(&source, 256).map_err(TestCaseError::fail)?;
        prop_assert_eq!(exact.max_nest_iters, trips);

        let mut max_budget = ShaderBudget::default();
        assert!(max_budget.set(ShaderLimit::Trips, 256));
        assert!(max_budget.set(ShaderLimit::Textures, 256));
        assert!(max_budget.set(ShaderLimit::Statements, 4096));
        assert!(max_budget.set(ShaderLimit::Expressions, 8192));

        // All shaders in this generator stay well below 4096 statements / 8192 expressions,
        // so maximum settings MUST unconditionally accept every generated case.
        prop_assert!(
            exact.dag_all_stmts <= 4096 && exact.dag_exprs <= 8192,
            "generator exceeded max budget unexpectedly: stmts={}, exprs={}\n{}",
            exact.dag_all_stmts,
            exact.dag_exprs,
            source
        );
        let max_pair = validate_and_sandbox_mod_post_wgsl(&source, max_budget).map_err(|e| {
            TestCaseError::fail(format!(
                "in-budget ALU loop rejected at max settings (stmts={}, exprs={}): {e}\n{source}",
                exact.dag_all_stmts, exact.dag_exprs
            ))
        })?;
        let max_metrics = assert_accepted_is_sound(&max_pair, max_budget, &source)?;
        prop_assert_eq!(max_metrics.max_nest_iters, trips);

        let stmt_cap = ShaderLimit::Statements.choices()[stmt_choice];
        let expr_cap = ShaderLimit::Expressions.choices()[expr_choice];
        let mut test_budget = max_budget;
        assert!(test_budget.set(ShaderLimit::Statements, stmt_cap));
        assert!(test_budget.set(ShaderLimit::Expressions, expr_cap));

        let result = validate_and_sandbox_mod_post_wgsl(&source, test_budget);
        if exact.dag_all_stmts > stmt_cap {
            let err = result.expect_err(&format!(
                "expected DAG statement rejection: stmts {} > cap {stmt_cap}\n{source}",
                exact.dag_all_stmts
            ));
            prop_assert!(
                err.contains("DAG statement cost"),
                "expected DAG statement cost error (stmts {} > {stmt_cap}), got: {err}\n{source}",
                exact.dag_all_stmts
            );
        } else if exact.dag_exprs > expr_cap {
            let err = result.expect_err(&format!(
                "expected DAG expression rejection: exprs {} > cap {expr_cap}\n{source}",
                exact.dag_exprs
            ));
            prop_assert!(
                err.contains("DAG expression cost"),
                "expected DAG expression cost error (exprs {} > {expr_cap}), got: {err}\n{source}",
                exact.dag_exprs
            );
        } else {
            let pair = result.map_err(|e| {
                TestCaseError::fail(format!(
                    "in-budget shader rejected (stmts {} <= {stmt_cap}, exprs {} <= {expr_cap}): {e}\n{source}",
                    exact.dag_all_stmts, exact.dag_exprs
                ))
            })?;
            let metrics = assert_accepted_is_sound(&pair, test_budget, &source)?;
            prop_assert_eq!(metrics.max_nest_iters, trips);
        }
    }
}

// ---------------------------------------------------------------------------
// Property 4: Lexical bypass attempts, forbidden constructs & shared counters
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(deterministic_config(128))]

    #[test]
    fn prop_forbidden_constructs_and_lexical_bypasses_always_rejected(
        kind in 0u8..12,
        gap in arb_gap(),
        budget in arb_budget(),
    ) {
        let source = match kind {
            0 => format!(
                "@{gap}group(1) @{gap}binding(0) var{gap}<{gap}storage, read_write{gap}> bad: array<u32>;\n{}",
                wrap_mod_post("", "")
            ),
            1 => format!(
                "@{gap}compute @{gap}workgroup_size(1) fn evil() {{}}\n{}",
                wrap_mod_post("", "")
            ),
            2 => format!(
                "@{gap}vertex fn evil() -> @{gap}builtin(position) vec4f {{ return vec4f(0.0); }}\n{}",
                wrap_mod_post("", "")
            ),
            3 => format!(
                "var{gap}<{gap}private{gap}> scratch: array<vec4f, 4>;\n{}",
                wrap_mod_post("", "scratch[0] = c; c = scratch[0];")
            ),
            4 => format!("override{gap}k: f32 = 1.0;\n{}", wrap_mod_post("", "c *= k;")),
            5 => wrap_mod_post("", &format!("if (uv.x < 0.5) {{ discard{gap}; }}")),
            6 => wrap_mod_post(
                "",
                &format!("let d = textureLoad(depth_tex,{gap}vec2i(0, 0), 0); c *= d;"),
            ),
            7 => wrap_mod_post(
                "",
                &format!("var big: array<vec4f,{gap}65>; big[0] = c; c = big[0];"),
            ),
            8 => format!(
                "/*{gap}#import bevy_pbr::mesh_view_bindings{gap}*/\n{}",
                wrap_mod_post("", "")
            ),
            9 => wrap_mod_post(
                "fn rec(x: vec4f) -> vec4f { return rec(x * 0.5); }",
                "c = rec(c);",
            ),
            10 => wrap_mod_post(
                "",
                "var i: u32 = 0u; for (; i < 4u; i++) { c *= 0.99; } for (; i < 8u; i++) { c *= 0.99; }",
            ),
            _ => "fn mod_post(uv: vec2f, scene: vec4f, u: ModPostUniforms) -> vec4f {\x07 return scene; }"
                .to_owned(),
        };
        let res = validate_and_sandbox_mod_post_wgsl(&source, budget);
        prop_assert!(
            res.is_err(),
            "forbidden construct kind={kind} was unexpectedly accepted\n{source}"
        );
    }
}

// ---------------------------------------------------------------------------
// Property 5: Malformed, mutated, truncated & arbitrary WGSL fuzzing
// ---------------------------------------------------------------------------

const FUZZ_TOKENS: &[&str] = &[
    "for",
    "loop",
    "while",
    "continuing",
    "break if",
    "break",
    "continue",
    "return",
    "discard",
    "override",
    "var",
    "let",
    "const",
    "fn",
    "if",
    "else",
    "switch",
    "case",
    "default",
    "i++",
    "i--",
    "i += 2u",
    "i = 0u",
    "<=",
    ">=",
    "!=",
    "<",
    "u32(u.time)",
    "depth_tex",
    "mod_depth(uv)",
    "textureSampleLevel(scene_tex, scene_sampler, uv, 0.0)",
    "&i",
    "*p",
    "/*",
    "*/",
    "//",
    "#",
    "{",
    "}",
    "(",
    ")",
    ";",
    "\0",
    "\x1b",
    "4294967295u",
    "-2147483648",
    "0u - 1u",
];

fn arb_fuzz_wgsl() -> impl Strategy<Value = String> {
    let base_valid = wrap_mod_post(
        "fn h(uv: vec2f) -> vec4f { var a = vec4f(0.0); for (var k = 0u; k < 4u; k++) { a += textureSampleLevel(scene_tex, scene_sampler, uv, 0.0); } return a; }",
        "for (var i = 0u; i < 4u; i++) { c += h(uv) * 0.1; }",
    );
    let base_for_mut = base_valid.clone();
    let base_for_trunc = base_valid;

    prop_oneof![
        3 => (
            proptest::collection::vec((0usize..512, 0usize..FUZZ_TOKENS.len(), any::<bool>()), 1..=4),
        ).prop_map(move |(edits,)| {
            let mut s = base_for_mut.clone();
            for (pos, tok_idx, replace_slice) in edits {
                if s.is_empty() {
                    break;
                }
                let mut idx = pos % s.len();
                while idx > 0 && !s.is_char_boundary(idx) {
                    idx -= 1;
                }
                let tok = FUZZ_TOKENS[tok_idx];
                if replace_slice && idx + 4 <= s.len() {
                    let mut end = idx + 4;
                    while end < s.len() && !s.is_char_boundary(end) {
                        end += 1;
                    }
                    s.replace_range(idx..end, tok);
                } else {
                    s.insert_str(idx, tok);
                }
            }
            s
        }),
        2 => (0usize..512).prop_map(move |cut| {
            let mut end = cut % (base_for_trunc.len() + 1);
            while end > 0 && !base_for_trunc.is_char_boundary(end) {
                end -= 1;
            }
            base_for_trunc[..end].to_owned()
        }),
        2 => proptest::collection::vec(0usize..FUZZ_TOKENS.len(), 1..=24).prop_map(|idxs| {
            let body = idxs
                .into_iter()
                .map(|i| FUZZ_TOKENS[i])
                .collect::<Vec<_>>()
                .join(" ");
            wrap_mod_post("", &body)
        }),
        2 => "\\PC{0,256}",
    ]
}

proptest! {
    #![proptest_config(deterministic_config(320))]

    #[test]
    fn prop_arbitrary_and_mutated_wgsl_never_panics_and_if_accepted_is_sound(
        source in arb_fuzz_wgsl(),
        budget in arb_budget(),
    ) {
        if let Ok(pair) = validate_and_sandbox_mod_post_wgsl(&source, budget) {
            assert_accepted_is_sound(&pair, budget, &format!("budget={budget:?}\n{source}"))?;
        }
    }
}

// ---------------------------------------------------------------------------
// Dedicated regression tests: exact-cap & cap+1 for nested, sequential,
// and competing loop-bearing branches
// ---------------------------------------------------------------------------

#[test]
fn regression_nested_loop_trip_budget_counts_outer_and_inner_iterations() {
    let mut max_budget = ShaderBudget::default();
    assert!(max_budget.set(ShaderLimit::Trips, 256));
    assert!(max_budget.set(ShaderLimit::Textures, 256));
    assert!(max_budget.set(ShaderLimit::Statements, 4096));
    assert!(max_budget.set(ShaderLimit::Expressions, 8192));

    let helper_15 = r#"
fn inner15(x: vec4f) -> vec4f {
    var c = x;
    for (var i = 0u; i < 15u; i++) { c *= 0.99; }
    return c;
}
"#;
    let helper_16 = r#"
fn inner16(x: vec4f) -> vec4f {
    var c = x;
    for (var i = 0u; i < 16u; i++) { c *= 0.99; }
    return c;
}
"#;

    // 2-level exact cap: 16 outer + 16 * 15 inner = 256 <= 256 -> accepted at 256, rejected at 128.
    let at_256 = wrap_mod_post(
        helper_15,
        "for (var j = 0u; j < 16u; j++) { c = inner15(c); }",
    );
    let pair = validate_and_sandbox_mod_post_wgsl(&at_256, max_budget)
        .expect("16 * (1 + 15) = 256 total iterations should fit Trips=256");
    let metrics = assert_accepted_is_sound(&pair, max_budget, &at_256).unwrap();
    assert_eq!(metrics.max_nest_iters, 256);

    let mut cap_128 = max_budget;
    assert!(cap_128.set(ShaderLimit::Trips, 128));
    let err_128 = validate_and_sandbox_mod_post_wgsl(&at_256, cap_128)
        .expect_err("256 total iterations must be rejected under Trips=128");
    assert!(
        err_128.contains("nested loop trips"),
        "unexpected: {err_128}"
    );

    // 2-level cap+1: 16 outer + 16 * 16 inner = 272 > 256 -> MUST be rejected!
    let over_256 = wrap_mod_post(
        helper_16,
        "for (var j = 0u; j < 16u; j++) { c = inner16(c); }",
    );
    let err_272 = validate_and_sandbox_mod_post_wgsl(&over_256, max_budget)
        .expect_err("16 * (1 + 16) = 272 total iterations must be rejected under Trips=256");
    assert!(
        err_272.contains("nested loop trips"),
        "unexpected: {err_272}"
    );

    // 3-level exact cap: 4 * (1 + 7 * (1 + 8)) = 4 * (1 + 63) = 256 (accepted)
    // vs 4 * (1 + 7 * (1 + 9)) = 284 (rejected).
    let three_level_exact = r#"
fn lvl0(x: vec4f) -> vec4f {
    var c = x;
    for (var k = 0u; k < 8u; k++) { c *= 0.99; }
    return c;
}
fn lvl1(x: vec4f) -> vec4f {
    var c = x;
    for (var j = 0u; j < 7u; j++) { c = lvl0(c); }
    return c;
}
"#;
    let at_3lvl = wrap_mod_post(
        three_level_exact,
        "for (var i = 0u; i < 4u; i++) { c = lvl1(c); }",
    );
    let pair3 = validate_and_sandbox_mod_post_wgsl(&at_3lvl, max_budget)
        .expect("4 * (1 + 7 * (1 + 8)) = 256 total iterations should fit Trips=256");
    let m3 = assert_accepted_is_sound(&pair3, max_budget, &at_3lvl).unwrap();
    assert_eq!(m3.max_nest_iters, 256);

    let three_level_over = three_level_exact.replace("k < 8u", "k < 9u");
    let over_3lvl = wrap_mod_post(
        &three_level_over,
        "for (var i = 0u; i < 4u; i++) { c = lvl1(c); }",
    );
    let err_284 = validate_and_sandbox_mod_post_wgsl(&over_3lvl, max_budget)
        .expect_err("4 * (1 + 7 * (1 + 9)) = 284 total iterations must be rejected");
    assert!(
        err_284.contains("nested loop trips"),
        "unexpected: {err_284}"
    );

    // Sequential helper called inside an outer loop: helper executes 8 + 8 = 16 inner trips.
    // Outer 15 -> 15 * (1 + 16) = 255 <= 256 (accepted); outer 16 -> 16 * (1 + 16) = 272 (rejected).
    let seq_helper = r#"
fn pair_loops(x: vec4f) -> vec4f {
    var c = x;
    for (var a = 0u; a < 8u; a++) { c *= 0.99; }
    for (var b = 0u; b < 8u; b++) { c *= 0.99; }
    return c;
}
"#;
    let seq_in_outer_ok = wrap_mod_post(
        seq_helper,
        "for (var j = 0u; j < 15u; j++) { c = pair_loops(c); }",
    );
    let pair_seq = validate_and_sandbox_mod_post_wgsl(&seq_in_outer_ok, max_budget)
        .expect("15 * (1 + 16) = 255 total iterations should fit Trips=256");
    assert_eq!(
        assert_accepted_is_sound(&pair_seq, max_budget, &seq_in_outer_ok)
            .unwrap()
            .max_nest_iters,
        255
    );

    let seq_in_outer_over = wrap_mod_post(
        seq_helper,
        "for (var j = 0u; j < 16u; j++) { c = pair_loops(c); }",
    );
    let err_seq_over = validate_and_sandbox_mod_post_wgsl(&seq_in_outer_over, max_budget)
        .expect_err("16 * (1 + 16) = 272 total iterations must be rejected");
    assert!(
        err_seq_over.contains("nested loop trips"),
        "unexpected: {err_seq_over}"
    );

    // Top-level sequential loops (e.g., separable horizontal + vertical passes) are each
    // bounded independently by `Trips` (matching `"Maximum iterations of a proven bounded loop"`).
    let mut cap_16 = max_budget;
    assert!(cap_16.set(ShaderLimit::Trips, 16));
    let separable_ok = wrap_mod_post(
        "",
        "for (var x = 0u; x < 16u; x++) { c *= 0.99; } for (var y = 0u; y < 16u; y++) { c *= 0.99; }",
    );
    let pair_sep = validate_and_sandbox_mod_post_wgsl(&separable_ok, cap_16)
        .expect("two sequential 16-trip top-level loops should pass under Trips=16");
    assert_eq!(
        assert_accepted_is_sound(&pair_sep, cap_16, &separable_ok)
            .unwrap()
            .max_nest_iters,
        16
    );
    let separable_over = wrap_mod_post(
        "",
        "for (var x = 0u; x < 16u; x++) { c *= 0.99; } for (var y = 0u; y < 17u; y++) { c *= 0.99; }",
    );
    assert!(
        validate_and_sandbox_mod_post_wgsl(&separable_over, cap_16).is_err(),
        "second top-level loop with 17 trips must be rejected under Trips=16"
    );

    // Mutually exclusive competing loop-bearing arms in `if/else` and `switch` (tested at
    // default `Trips=64` with high statement/expression caps so the conservative branch-sum
    // statement cost stays well under 4096 while isolating the exact `Trips` edge):
    // max(6, 7) = 7 -> 8 * (1 + 7) = 64 (accepted);
    // max(6, 8) = 8 -> 8 * (1 + 8) = 72 (rejected even when earlier arms are smaller).
    let mut cap_64 = max_budget;
    assert!(cap_64.set(ShaderLimit::Trips, 64));
    let branch_helpers = r#"
fn inner6(x: vec4f) -> vec4f { var c = x; for (var i = 0u; i < 6u; i++) { c *= 0.99; } return c; }
fn inner7(x: vec4f) -> vec4f { var c = x; for (var i = 0u; i < 7u; i++) { c *= 0.99; } return c; }
fn inner8(x: vec4f) -> vec4f { var c = x; for (var i = 0u; i < 8u; i++) { c *= 0.99; } return c; }
"#;
    let if_ok = wrap_mod_post(
        branch_helpers,
        "for (var j = 0u; j < 8u; j++) { if (uv.x > 0.5) { c = inner6(c); } else { c = inner7(c); } }",
    );
    let pair_if = validate_and_sandbox_mod_post_wgsl(&if_ok, cap_64)
        .expect("if/else competing arms max(6, 7) => 64 should fit Trips=64");
    assert_eq!(
        assert_accepted_is_sound(&pair_if, cap_64, &if_ok)
            .unwrap()
            .max_nest_iters,
        64
    );
    let if_over = wrap_mod_post(
        branch_helpers,
        "for (var j = 0u; j < 8u; j++) { if (uv.x > 0.5) { c = inner6(c); } else { c = inner8(c); } }",
    );
    let err_if = validate_and_sandbox_mod_post_wgsl(&if_over, cap_64)
        .expect_err("if/else competing arms max(6, 8) => 72 must be rejected");
    assert!(err_if.contains("nested loop trips"), "unexpected: {err_if}");

    let sw_ok = wrap_mod_post(
        branch_helpers,
        "for (var j = 0u; j < 8u; j++) { switch (u32(u.time)) { case 0u: { c = inner6(c); } case 1u: { c = inner7(c); } default: { c = inner6(c); } } }",
    );
    let pair_sw = validate_and_sandbox_mod_post_wgsl(&sw_ok, cap_64)
        .expect("switch competing arms max(6, 7, 6) => 64 should fit Trips=64");
    assert_eq!(
        assert_accepted_is_sound(&pair_sw, cap_64, &sw_ok)
            .unwrap()
            .max_nest_iters,
        64
    );
    let sw_over = wrap_mod_post(
        branch_helpers,
        "for (var j = 0u; j < 8u; j++) { switch (u32(u.time)) { case 0u: { c = inner6(c); } case 1u: { c = inner7(c); } default: { c = inner8(c); } } }",
    );
    let err_sw = validate_and_sandbox_mod_post_wgsl(&sw_over, cap_64)
        .expect_err("switch competing arms max(6, 7, 8) => 72 must be rejected");
    assert!(err_sw.contains("nested loop trips"), "unexpected: {err_sw}");
}

#[test]
fn regression_counter_double_alias_and_stale_captures_rejected() {
    let budget = ShaderBudget::default();
    for hostile in [
        wrap_mod_post(
            "",
            "for (var i = 0u; i < 4u; i++) { let p1 = &i; let p2 = &(*p1); *p2 = 0u; }",
        ),
        wrap_mod_post(
            "",
            "var i = 0u; let cond = i < 4u; loop { if (cond) {} else { break; } c *= 0.99; continuing { i = i + 1u; } }",
        ),
        wrap_mod_post(
            "",
            "var i = 0u; let next = i + 1u; loop { if (i < 4u) {} else { break; } c *= 0.99; continuing { i = next; } }",
        ),
        wrap_mod_post("", "for (var i = 0u; i < (0u - 1u); i++) { c *= 0.99; }"),
        // Direct nested `for` in the same function resets the inner counter via Store on each outer trip,
        // which is conservatively rejected (helper-function nesting handles bounded 2D/3D loops cleanly).
        wrap_mod_post(
            "",
            "for (var i = 0u; i < 4u; i++) { for (var j = 0u; j < 4u; j++) { c *= 0.99; } }",
        ),
    ] {
        assert!(
            validate_and_sandbox_mod_post_wgsl(&hostile, budget).is_err(),
            "hostile/unproven loop was unexpectedly accepted:\n{hostile}"
        );
    }

    // Two sequential loops using the same lexical counter name `i` get distinct
    // LocalVariables in Naga IR and must both pass under default budget.
    let seq_same_name = wrap_mod_post(
        "",
        "for (var i = 0u; i < 16u; i++) { c *= 0.99; } for (var i = 0u; i < 16u; i++) { c *= 0.99; }",
    );
    let pair = validate_and_sandbox_mod_post_wgsl(&seq_same_name, budget)
        .expect("two sequential loops with fresh lexical `var i` should be accepted");
    assert_eq!(
        assert_accepted_is_sound(&pair, budget, &seq_same_name)
            .unwrap()
            .max_nest_iters,
        16
    );
}

#[test]
fn regression_exact_statement_and_expression_budget_boundaries() {
    let mut max_budget = ShaderBudget::default();
    assert!(max_budget.set(ShaderLimit::Trips, 256));
    assert!(max_budget.set(ShaderLimit::Textures, 256));
    assert!(max_budget.set(ShaderLimit::Statements, 4096));
    assert!(max_budget.set(ShaderLimit::Expressions, 8192));

    // 1. Exact pass/fail boundary for EVERY supported `ShaderLimit::Statements` choice
    //    (`[256, 512, 1024, 2048, 4096]`), keeping `Expressions = 8192` so only
    //    `Statements` trips.
    let stmt_shader = |trips: usize, reps: usize| {
        let body = "c = c * 0.99; ".repeat(reps);
        wrap_mod_post(
            "",
            &format!("for (var i: u32 = 0u; i < {trips}u; i++) {{ {body} }}"),
        )
    };
    for stmt_cap in ShaderLimit::Statements.choices() {
        // Choose enough simple stores per iteration so we cross `stmt_cap` within <= 256 trips
        // while keeping `dag_exprs` comfortably below 8192.
        let reps = if stmt_cap <= 1024 { 2 } else { 7 };
        // Binary-search the exact largest `trips` whose `dag_all_stmts <= stmt_cap`.
        let (mut lo, mut hi) = (1usize, 256usize);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            let m = step_input_wgsl(&stmt_shader(mid, reps), 256).unwrap();
            if m.dag_all_stmts <= stmt_cap {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let ok_trips = lo;
        assert!(
            (1..256).contains(&ok_trips),
            "failed to bracket Statements={stmt_cap}"
        );
        let ok_src = stmt_shader(ok_trips, reps);
        let over_src = stmt_shader(ok_trips + 1, reps);
        let ok_m = step_input_wgsl(&ok_src, 256).unwrap();
        let over_m = step_input_wgsl(&over_src, 256).unwrap();
        assert!(ok_m.dag_all_stmts <= stmt_cap && ok_m.dag_exprs <= 8192);
        assert!(
            over_m.dag_all_stmts > stmt_cap && over_m.dag_exprs <= 8192,
            "Statements={stmt_cap} over_src must only exceed statements: {over_m:?}"
        );

        let mut cap_budget = max_budget;
        assert!(cap_budget.set(ShaderLimit::Statements, stmt_cap));

        let pair = validate_and_sandbox_mod_post_wgsl(&ok_src, cap_budget).unwrap_or_else(|e| {
            panic!(
                "Statements={stmt_cap}: ok shader (stmts={}) unexpectedly rejected: {e}",
                ok_m.dag_all_stmts
            )
        });
        assert_eq!(
            assert_accepted_is_sound(&pair, cap_budget, &ok_src)
                .unwrap()
                .max_nest_iters,
            ok_trips
        );

        let err = validate_and_sandbox_mod_post_wgsl(&over_src, cap_budget).expect_err(&format!(
            "Statements={stmt_cap}: over shader (stmts={}) must be rejected",
            over_m.dag_all_stmts
        ));
        assert!(
            err.contains("DAG statement cost"),
            "Statements={stmt_cap}: expected DAG statement cost error, got: {err}"
        );

        // Known in-budget control at maximum settings (`4096` / `8192`):
        if stmt_cap < 4096 {
            assert!(over_m.dag_all_stmts <= 4096);
            let max_pair = validate_and_sandbox_mod_post_wgsl(&over_src, max_budget)
                .expect("over-lower-cap shader must pass at max Statements=4096");
            assert_accepted_is_sound(&max_pair, max_budget, &over_src).unwrap();
        }
    }

    // 2. Exact pass/fail boundary for EVERY supported `ShaderLimit::Expressions` choice
    //    (`[512, 1024, 2048, 4096, 8192]`), keeping `Statements = 4096` so only
    //    `Expressions` trips.
    let expr_shader = |trips: usize| {
        let mut chain = String::from("c * 0.99");
        for k in 0..20 {
            write!(chain, " + u.params[{}]", k % 8).unwrap();
        }
        wrap_mod_post(
            "",
            &format!("for (var i: u32 = 0u; i < {trips}u; i++) {{ c = {chain}; }}"),
        )
    };
    for expr_cap in ShaderLimit::Expressions.choices() {
        // Binary-search the exact largest `trips` whose `dag_exprs <= expr_cap`.
        let (mut lo, mut hi) = (1usize, 256usize);
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            let m = step_input_wgsl(&expr_shader(mid), 256).unwrap();
            if m.dag_exprs <= expr_cap {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let ok_trips = lo;
        assert!(
            (1..256).contains(&ok_trips),
            "failed to bracket Expressions={expr_cap} (ok_trips={ok_trips})"
        );
        let ok_src = expr_shader(ok_trips);
        let over_src = expr_shader(ok_trips + 1);
        let ok_m = step_input_wgsl(&ok_src, 256).unwrap();
        let over_m = step_input_wgsl(&over_src, 256).unwrap();
        assert!(
            ok_m.dag_exprs <= expr_cap && ok_m.dag_all_stmts <= 4096,
            "Expressions={expr_cap} ok_src out of budget (ok_trips={ok_trips}): {ok_m:?}"
        );
        assert!(
            over_m.dag_exprs > expr_cap && over_m.dag_all_stmts <= 4096,
            "Expressions={expr_cap} over_src must only exceed expressions (ok_trips={ok_trips}): {over_m:?}"
        );

        let mut cap_budget = max_budget;
        assert!(cap_budget.set(ShaderLimit::Expressions, expr_cap));

        let pair = validate_and_sandbox_mod_post_wgsl(&ok_src, cap_budget).unwrap_or_else(|e| {
            panic!(
                "Expressions={expr_cap}: ok shader (exprs={}) unexpectedly rejected: {e}",
                ok_m.dag_exprs
            )
        });
        assert_eq!(
            assert_accepted_is_sound(&pair, cap_budget, &ok_src)
                .unwrap()
                .max_nest_iters,
            ok_trips
        );

        let err = validate_and_sandbox_mod_post_wgsl(&over_src, cap_budget).expect_err(&format!(
            "Expressions={expr_cap}: over shader (exprs={}) must be rejected",
            over_m.dag_exprs
        ));
        assert!(
            err.contains("DAG expression cost"),
            "Expressions={expr_cap}: expected DAG expression cost error, got: {err}"
        );

        // Known in-budget control at maximum settings (`4096` / `8192`):
        if expr_cap < 8192 {
            assert!(over_m.dag_exprs <= 8192);
            let max_pair = validate_and_sandbox_mod_post_wgsl(&over_src, max_budget)
                .expect("over-lower-cap shader must pass at max Expressions=8192");
            assert_accepted_is_sound(&max_pair, max_budget, &over_src).unwrap();
        }
    }
}
