# Code Mods 0.4 (proposal): the character motion tier

Status: **accepted as a public mod API (maintainer decision, 2026-12-13); built in three
pull requests.** #7968 builds the core tier: M1, parts of M2 and M3 and the
`motion-kernels` search (what exists and its limits: §14, the M2 measurement and the
kernels: §15), with the events, weapon types, `read-game-clip`, passing through and the
first-person view (§22, §23, §25, §27, §31). Physical rigs on living actors (§6.5,
§16) and stunned players and impacts (§24) are #7969's; record and replay,
`motion-debug` and the motion workers (§6.8, §17–§19) are #7970's. Sections marked **Not in the upstream tier** were built
on HazelHS's fork and kept here as design only.
The mod this tier exists to host, the motion overhaul, is kept outside this repository
(github.com/HazelHS/nvforever-motion-overhaul). Its smoke scenarios
(`codemod-motion-overhaul-*`, cited below) ran on the fork on the dates given and are
kept with the mod (its `docs/smoke-tests.md`), not in `tools/smoke/`. Batched raycasts
come from 0.3.1's `spatial-query-ext` (#7510; §6.4).

Tags follow the charter: **[observed]** and **[documented]** cite their source,
**[hypothesis]** needs measuring, **[design]** is a choice this proposal makes.

## 1. Purpose

Let a code mod replace how actors (the player in third person, NPCs and, since M6,
creatures, §21) move and are posed: its own clips retargeted from other skeletons, its own blending, motion
matching, procedural IK and physics-driven hit reactions. The mod holds all the animation
logic and data. The engine adds only **generic primitives**: owning an actor's pose and
movement, moving pose data in bulk, live physical bodies with engine-run motors, batched
world queries, coupling events, and a budgeted place in the frame to run. [design]

Out of scope for this proposal: AI decisions (combat tactics), facial
animation, first-person arms (the
mod can leave them to vanilla, §6.3).

## 2. Why 0.1–0.3 cannot host it

| Today | Source | Blocks |
|---|---|---|
| Visual tick target 1 ms per mod, 2 ms for all mods per frame | [code-mods.md §6.2](code-mods.md#L190) | One pose pass over 20 actors does not fit [hypothesis] |
| Gameplay work 20 M fuel per frame per mod (~3 ms in the calibration loop) | [code-mods.md §6.2](code-mods.md#L188), [§6.2 measurements](code-mods.md#L231) | Movement would share it with all the mod's other gameplay work |
| Bones read and written one per host call (`visual-bones.world-transform`, `set-local-override`) | [wit/world.wit](../../schemas/codemod/wit/world.wit) `visual-bones` | 20 actors × ~60 bones × read and write is thousands of host calls a frame |
| Visual host-call transfer 16,384 fuel per canonical lift | [code-mods.md §6.2](code-mods.md#L200) | A packed pose per actor does not fit one lift |
| Bones only from the visual tier, movement (`physics-movement.set-velocity`) only from gameplay | [code-mods.md §7](code-mods.md#L274), [wit-v02](../../schemas/codemod/wit-v02/world.wit) | Motion matching picks pose and root motion together, between AI and physics; no stage runs there |
| `animations.play-anim` adds a layer on top of the engine's own clip choice | [codemod_anim.rs](../../engine/nvforever/src/codemod_anim.rs) | A mod cannot take an actor's pose over |
| `physics-movement.set-ragdoll` is on or off; the 0.3 "active ragdoll" is a display-only spring | [wit-v02](../../schemas/codemod/wit-v02/world.wit), [codemod_anim_ik.rs](../../engine/nvforever/src/codemod_anim_ik.rs) | No powered bodies on a living actor |
| A mod cannot read its own package files; 1–256 MiB of memory across both stores; no threads, no shared memory | [code-mods.md §6.1–6.2](code-mods.md#L165) | Clip banks and motion databases have nowhere to load from and no room to scale |
| `world-query.raycast` hits static geometry only; `sweep-capsule` and `raycast` are one call each | [wit/world.wit](../../schemas/codemod/wit/world.wit), [wit-v02](../../schemas/codemod/wit-v02/world.wit) | Trajectory prediction, foot placement and traversal need many queries per actor |

## 3. Principles [design]

1. **Logic and data in the mod, primitives in the engine.** Nothing in the engine knows
   what motion matching, a retarget profile or a balance controller is. The engine moves
   numbers in and out, runs the capsule and the physics, and keeps game rules.
2. **Nothing changes without a claim.** With no mod holding a claim, every actor animates
   and moves exactly as today (same check as the 0.3.1 audio plan: bit-identical when no
   mod uses the tier).
3. **Failing safe, per actor.** A mod that overruns, traps or returns bad data loses that
   actor for that frame (vanilla animation fills in), not the session.
4. **Game rules stay with the engine.** Damage, fall damage, detection noise, weapon
   timings, saves and AI decisions are computed by the engine from what actually happened
   (the capsule's real motion, the engine's own reload time). The mod adapts its animation
   to them, not the other way round.
5. **Batch everything.** One crossing per stage per frame for all of a mod's actors.
6. **Kernels are generic.** Native helpers (§7) take matrices, poses and skeletons, never
   animation concepts, so other mods can use them and the engine does not grow a hidden
   animation system.

## 4. The frame

```
input, AI decide (vanilla)
  → engine: build actor-frame-in for every claimed actor
  → MOD  on-motion-prepare(dt, frames-in)  → motion-out    // trajectory, MM search, root motion,
                                                           //   pose targets, motor targets
  → engine: character controller (capsule, steps, slopes, gravity, water)
  → engine: physics step, runs the joint motors at the substep rate
  → engine: build actor-post for every claimed actor        // actual displacement, bodies, contacts
  → MOD  on-pose-finalize(dt, posts)       → poses-out     // IK, foot placement, physical blend
  → engine: write poses, attach nodes (Weapon), hit boxes, skinning
```

The two mod stages run in a new **motion tier** (§5). The engine stages are the existing
ones; the change is where the mod's results enter them. [design]

## 5. The motion tier

### 5.1 World and exports [design]

```wit
// nvforever:api@0.4.0 (proposed)
world code-mod-motion {
    include code-mod-v03;                    // everything 0.3 offers, unchanged
    import motion-types; import pose-control; import movement-control;
    import physical-rig; import anim-assets;
    import anim-events; import motion-kernels; import motion-debug;

    export on-motion-prepare: func(dt: f32, frames: list<actor-frame-in>) -> list<motion-out>;
    export on-pose-finalize: func(dt: f32, posts: list<actor-post>) -> list<pose-out>;
    export on-actor-attached: func(actor: u32, info: actor-attach-info);   // claim took effect
    export on-actor-detached: func(actor: u32, reason: detach-reason);     // 3D unloaded, released, died
}
```

### 5.2 Budget and failure [design; values hypothesis]

| Item | Proposed start | Note |
|---|---|---|
| Motion tier time per frame, all mods | 4 ms, Settings › Code Mods › Motion budget › Frame time (`codemod-motion-frame-ms`, 2 to 8) | Measured like the visual tier: epoch interruption, not fuel, unless §5.5 picks determinism |
| What a mod sees of it | `motion-types.motion-load()`: the share of the budget its prepare and finalize took the last frame (0 before one is measured); recorded in captures as an answer | A mod cannot time itself (its clock is the frame count), and past the budget its instance stops: it sheds work as the load nears 1. Built 2026-12-12 |
| An instance's first motion call | 1 s once (`FIRST_MOTION_CALL_BUDGET_MS`), a restart's first call too | A mod loads its clip bank there; the motion-overhaul's 52 MB bank took 126 to 140 ms alone and ran past 250 ms with three games loading at once [observed 2026-12-12, smoke]. Built 2026-12-12 |
| Per-actor fallback | Trap or invalid output → that actor gets vanilla pose and movement this frame | The mod stays loaded; a counter shows in F9 |
| Soft and hard limits | A call past the frame's budget finishes and counts as an overrun (logged the first time and every hundredth; the mod sees it in `motion-load`, over 1); only one past the hard limit, 25 ms (`MOTION_HARD_LIMIT_MS`, or the budget if longer), is stopped | A 0.4 ms call ran past 4 ms once when the system put the game's thread aside mid-call, and the instance was stopped and started again [observed 2026-12-13, a contributor's play]; the hard limit still stops a mod caught in a loop within a frame or two [design: HazelHS 2026-12-13, "add the soft and hard limits"] |
| Mod stopped | The motion instance stops on its first trap or a call past the hard limit (the visual tier keeps its first overrun); the gameplay instance and its claims stay | A component instance that trapped cannot be entered again [observed: wasmtime refuses the next call with "cannot enter component instance", `phase4a_tests.rs`]. As built, the next call starts a new instance from the prepared component (its init runs again), at most 3 times per generation; the engine resends skeletons and starts per-actor state anew, in case the state caused the trap |
| Memory | Up to 512 MiB for a mod declaring `motion` (raised from 256 MiB) | Clip banks; §7 lets most of it live host-side instead |
| Canonical lift per call | 4 MiB | A packed pose is ~1.7 KB per actor (60 bones × 7 f32) |

### 5.3 LOD [design]

`actor-frame-in.lod` is 0 (near, every frame), 1 (every 2nd frame), 2 (every 4th), 3
(not sent; engine plays vanilla). The engine picks LOD from distance and on-screen size;
the mod can lower but not raise it. Actors skipped in a frame keep their last pose,
advanced by the engine's playback of the mod's last clip choice when the mod returns one
(§6.2 `clip-hint`).

### 5.4 Parallel workers (built in M5, §19) [design]

The host may instantiate a motion mod K times on a thread pool and split actors between
them. Per-actor state lives in a host-held blob (`actor-frame-in.state`, returned in
`motion-out.state`), so instances hold no per-actor state and nothing is shared between
them. Large read-only data (clip banks, motion databases) lives in host kernels (§7), so K
instances do not multiply it.

### 5.5 Determinism and co-op [design]

Root motion moves actors, which is game state. Two options:

- **A: fuel-metered, deterministic.** Same input → same output on every machine; co-op
  could run the mod everywhere. Costs the fuel overhead and rules out time-based LOD.
- **B (proposed): host-authoritative.** The tier is time-budgeted. In co-op, the host's
  results are the truth for movement; clients run the mod for poses of their own copies
  and receive compact motion state (§10). Saves never contain motion-tier state.

The co-op channel is not part of the upstream tier yet: it lands later as a negotiated
feature on the co-op protocol work (#7719). Until then a motion mod runs on each peer for
its own game only.

## 6. Interfaces

### 6.1 `motion-types`: per-actor batches

```wit
interface motion-types {
    use nvforever:api/types@0.1.0.{vec3, transform};
    use nvforever:api/vehicles@0.2.0.{quat};

    record bone-pose { rot: quat, pos: vec3 }               // local, game axes (Z up)

    record intent {
        desired-velocity: vec3,      // player: from input; NPC: from AI path following
        desired-facing: f32,         // yaw
        path-corners: list<vec3>,    // NPC only, next few navmesh corners
        stance: stance,              // stand, sneak, swim, sit, …
        speed-class: speed-class,    // walk, jog, run, sprint
        aim-target: option<vec3>,
        look-target: option<vec3>,
        weapon-type: string,         // vanilla prefix: "1hp", "2hr", "h2h", … (animation.md §9.1)
        weapon-drawn: bool,
        actions: list<action-flag>,  // fire, reload, jump, equip, melee, … this frame
        analog: option<analog-push>, // player with a stick: { push 0–1, walk-speed,
                                     // full-speed } (units/s, this direction); none with keys
    }

    record actor-frame-in {
        actor: u32, lod: u8, state: list<u8>,               // §5.4
        root: transform, velocity: vec3,
        ground: ground-state,                               // as physics-movement.ground-info
        intent: intent,
        speed-mult: f32,                                    // SpeedMult AV, encumbrance, cripples
        vanilla-pose: option<list<bone-pose>>,              // when the claim asked for it (§6.2)
        flags: frame-flags,                                 // in-combat, ragdolled, in-water, …
    }

    record motion-out {
        actor: u32, state: list<u8>,
        displacement: vec3,            // wanted root motion this frame (game units)
        facing: f32,
        pose-targets: option<list<bone-pose>>,   // pre-physics pose (drives kinematic and powered bodies)
        motor-targets: option<list<motor-target>>,
        clip-hint: option<clip-hint>,  // what the engine plays when the actor is skipped (§5.3)
    }

    record actor-post {
        actor: u32,
        actual-displacement: vec3,     // what the capsule really did (collisions, steps)
        root: transform,
        bodies: option<list<body-state>>,
        contacts: list<contact>,
    }

    record pose-out { actor: u32, pose: list<bone-pose>, mask: list<u64> }  // bitset over bones
}
```

### 6.2 `pose-control` (capability `anim.pose`)

```wit
interface pose-control {
    record claim-spec {
        bones: claim-bones,            // all, lower-body, upper-body, or an explicit list
        priority: u8,                  // against other mods' claims
        vanilla-as-input: bool,        // engine still samples its clips and sends vanilla-pose
        first-person: bool,            // also claim the 1st-person arms rig (default false)
    }
    claim-pose: func(actor: u32, spec: claim-spec) -> result<owned-handle, error>;
    release-pose: func(handle: owned-handle, blend-out: f32) -> result<_, error>;

    record skeleton-info {
        skeleton-path: string,         // e.g. characters\_male\skeleton.nif: retarget profiles key on it
        names: list<string>, parents: list<s32>,
        rest: list<bone-pose>,         // bind/rest pose, not the animated one
        accum-root: option<u32>,       // Bip01
        non-accum-root: option<u32>,   // Bip01 NonAccum
    }
    skeleton-info: func(actor: u32) -> result<skeleton-info, error>;

    // Nodes of the equipped weapon model (grip and foregrip for hand IK), world space.
    weapon-nodes: func(actor: u32) -> result<list<tuple<string, transform>>, error>;
}
```

- **Suspension.** The engine sends `anim-events` `pose-suspended(actor, reason)` and
  `pose-resumed` around scripted idles (IDLE records, `PlayIdle`), dialogue, furniture,
  VATS and kill-cams, swimming transitions it does not hand over, and death. While
  suspended the engine owns the pose; the mod's output for that actor is ignored. The mod
  blends back in on resume. [design]
- **Skeleton facts used:** the third-person and first-person rigs both root at `Bip01` →
  `Bip01 NonAccum`; the first-person rig adds `Bip01 Looking/Translate/Rotate`, a `Bip`
  node and finger roots `Bip01 L/R Hand01`–`04`; `Weapon` hangs from `Bip01 R Hand` in
  both [observed: animation.md §9.5]. Movement clips drive the accumulation root `Bip01`
  [observed: animation.md §9.2].
- **Priorities.** Vanilla clips carry per-bone priorities (e.g. legs 25–30, arms up to
  55 in equip clips) [observed: animation.md §9.3]. With `vanilla-as-input`, the mod
  receives the already-blended vanilla pose and decides itself what to keep. [design]

### 6.3 `movement-control` (capability `anim.movement`)

```wit
interface movement-control {
    record movement-claim-spec { root-motion: root-motion-mode }
    enum root-motion-mode {
        mod-displacement,   // the capsule tries to move by motion-out.displacement
        engine-velocity,    // vanilla speed model; the mod only poses (adapts clips to speed)
    }
    claim-movement: func(actor: u32, spec: movement-claim-spec) -> result<owned-handle, error>;
    release-movement: func(handle: owned-handle) -> result<_, error>;
}
```

- The engine still runs the capsule: collision, step-up, slopes, gravity, water. The
  difference between wanted and actual displacement comes back in `actor-post` so the
  mod can correct its trajectory and pose (warping, §5 of the mod doc). [design]
- Vanilla derives standing movement speed from the movement clips' root motion (within
  3 %) [observed: animation.md §9.2]. Under `mod-displacement` that derivation is off for
  the claimed actor. Game rules that read speed (detection noise, fall damage) use the
  capsule's actual motion. [design]
- **NPC intent** (`intent.desired-velocity`, `path-corners`, `desired-facing`) is what
  vanilla AI and path following already compute; exposing it is what lets a mod animate
  NPCs without owning their AI. [design]
- **Player intent** carries the velocity the engine itself moves by: a sprint's included
  (`speed-class` `sprint` from half a sprint on), and the walk a stick pushed less than
  `pad::STICK_WALK_BELOW` gets. With a stick, `analog` also gives the push and the speeds
  of a walk and of a full push in that direction (a walk when the Run key asks for one),
  so a mod that moves the capsule can shape the pace itself (the motion overhaul's curve
  is the mod's own setting, not the engine's). Keys and NPCs send none. [design]
- **Look and aim points.** For the player, `look-target` is a point far along the view
  (the camera's heading, the detached camera's too, and pitch, from the eye) and
  `aim-target` the same point while aiming with the weapon out (none otherwise), so a
  mod can tell aiming from holding and turn the body and the aim to the camera. [design]
- **The engine's lean stands aside.** While a mod poses the player's body (a pose claim on
  the player), the Detached camera's lean into starts, stops and turns is off: the mod
  leans the body itself. The settings row shows "Off (set by a code mod)"
  (`codemod_p4a::PlayerPosedByMod`). [design]
- **Left out after review.** Camera, turn, sprint-toggle and holster setters on the
  movement claim (`set-turn`, `set-camera`, `set-sprint`, `set-holster`) were dropped from
  the upstream tier (jojokengly/NVForever#1 review, 2026-12-13): they overlap native
  settings (#6634, #6510, #5902) and belong there or in generic primitives (a camera
  offset, a weapon attachment bone override), as later work. §28–§30 keep the history.

### 6.4 Batched spatial queries (left to 0.3.1)

**Not in the upstream tier.** Batched rays come from 0.3.1's `spatial-query-ext.raycast-batch`
(#7510) once it lands, with capsule sweeps proposed there as a `sweep-batch` extension; the
motion world then includes 0.3.1 rather than adding its own interface. Until then each
`actor-frame-in` carries the engine's own ground sample (`ground`: grounded, normal,
height), which is what the examples here read. The first draft's interface (≤ 1024 rays
and ≤ 256 capsule sweeps per call, for trajectory prediction, foot placement and
traversal) stays as the requirement for that extension. [design]

### 6.5 `physical-rig` (capability `physics.rig`)

```wit
interface physical-rig {
    enum body-mode { kinematic, powered, limp }
    record motor-target { body: u16, rot: quat, stiffness: f32, damping: f32, max-torque: f32 }
    record body-state { body: u16, pos: vec3, rot: quat, lin-vel: vec3, ang-vel: vec3 }
    record contact { body: u16, point: vec3, normal: vec3, impulse: f32, other: option<u32> }

    create-rig: func(actor: u32, profile: option<list<u8>>) -> result<owned-handle, error>;
    set-modes: func(rig: owned-handle, modes: list<tuple<u16, body-mode>>) -> result<_, error>;
    impulse-at: func(rig: owned-handle, body: u16, point: vec3, impulse: vec3) -> result<_, error>;
    center-of-mass: func(rig: owned-handle) -> result<tuple<vec3, vec3>, error>;   // position, velocity
    pose-from-bodies: func(rig: owned-handle) -> result<list<bone-pose>, error>;   // for get-up
    destroy-rig: func(rig: owned-handle) -> result<_, error>;
}
```

- **Bodies.** Default rig: the skeleton's own ragdoll bodies. The human skeleton has 18
  capsule bodies and 17 constraints forming a tree from the pelvis [observed:
  ragdoll.md §1]. A mod profile can replace limits, masses and motor strengths. [design]
- **Motors run in the engine** at the physics substep (the 0.3 spring code already
  steps at 1/120 s [observed: codemod_anim_ik.rs `RAGDOLL_MAX_SUBSTEP`]). The mod sends
  targets once per frame; Wasm never runs at substep rate. [design]
- **Rules while bodies are not kinematic:** AI paused for that actor ("stunned"), cannot
  fire or use items; hit boxes follow the bodies; impacts above a threshold damage the
  actor (engine-side, from contact impulses); death hands over to the engine's death
  ragdoll ([ragdoll.rs](../../engine/nvforever/src/ragdoll.rs), [deaths.rs](../../engine/nvforever/src/deaths.rs));
  a save made during it reloads the actor standing. [design]
- **Getting up.** `pose-from-bodies` then a get-up clip chosen by the mod; the engine
  moves the capsule to the pelvis's ground point when the rig returns to kinematic. [design]

The interface as built differs from this sketch: §16.

### 6.6 `anim-assets` (capability `anim.assets`)

```wit
interface anim-assets {
    read-package-file: func(path: string) -> result<list<u8>, error>;    // ≤ 64 MiB each, package-confined
    read-cache-file: func(name: string) -> result<option<list<u8>>, error>;
    write-cache-file: func(name: string, bytes: list<u8>) -> result<_, error>; // <home>\codemods-cache\<id>\, ≤ the player's cache cap (512 MiB by default)
    read-game-clip: func(path: string) -> result<clip-data, error>;      // a .kf from the player's install, decoded
}
```

- Package paths use the existing package confinement (`AnchoredDir`, as 0.2 audio and
  0.3 glTF loading do). The cache folder is under the NVForever home, never the game
  folder (charter). [design]
- `read-game-clip` returns decoded tracks of a vanilla `.kf` through the virtual file
  system; nothing of the game is shipped with the mod. [design]

### 6.7 `anim-events` (capability `anim.pose`, api 0.4)

Mod → engine, replacing what vanilla reads from clip text keys (attach/detach, hits,
sounds [observed: animation.md §9.3, §9.10]):

```wit
emit: func(actor: u32, key: anim-key) -> result<_, error>;
variant anim-key { weapon-attach, weapon-detach, melee-hit-window(bool), throw-release,
                   reload-stage(u8), footstep(foot), land, sound(string) }
```

Engine → mod, as built: each actor's `actor-frame-in.events` lists what happened to it
since its last frame (an actor held by LOD gets the ones it missed): equip, unequip,
fire, reload-start (with the engine's reload time), melee-start, jump, land, sneak-on/off,
hit-taken (with body part, point, direction, force, weapon type, crippled),
limb-crippled, death, pose-suspended/resumed. They are in the frame, not new
`on-event-v03` kinds as first proposed: the 0.3 package is frozen, and the motion
instance, which needs them, has no game events. actor-3d-loaded/unloaded, cell-changed
and time-scale-changed are not events: a changed `skeleton-id` and the frame's `dt`
carry them. `emit` runs only in the motion stages, for an actor sent in that call; the
keys come back with the call's result. The token is `anim.pose`, not `events`: the
interface is only of use to a mod that poses actors.

**Timing rule** [design]: the engine keeps its own timings (reload length, equip time,
attack windows). The mod stretches or picks clips to fit, and the engine accepts
`emit` keys only inside a tolerance window around its own timing. Game balance and other
mods stay consistent.

**Hit-reaction hook** [design]: `hooks` gains `hit-reaction` (gameplay tier): given the
hit, return `vanilla`, `suppress` (the mod reacts physically) or `replace(knockdown-secs)`.

### 6.8 `motion-debug` (capability `debug.draw`, only with `--codemod-dev`)

Lines, spheres, arrows and text in the world per frame; a mod-registered tab in the F9
DevTools panel (built on the existing [codemod_devtools.rs](../../engine/nvforever/src/codemod_devtools.rs));
**record and replay**: the engine records the `actor-frame-in`/`actor-post` batches for N
seconds to a file in the cache, and `--codemod-replay <file>` feeds them back to the mod
without a game, so a database or weight change can be compared on the same input.

**As built (2026-12-12): lines and labels.**

```wit
interface motion-debug {
    record rgba { r: f32, g: f32, b: f32, a: f32 }
    shown: func() -> bool;
    line: func(start: vec3, end: vec3, color: rgba);
    label: func(at: vec3, text: string, color: rgba);
}
```

- Motion tier, from `on-motion-prepare` or `on-pose-finalize`; capability `debug.draw`.
  World space, game units; colour components clamped to 0 to 1. A shape lasts the frame
  it is drawn in: nothing is kept.
- Drawn only in development mode (`--codemod-dev` or `NVF_CODEMOD_DEV=1`) while "Mod
  drawings" is ticked on the F9 DevTools Gizmos tab (ticked at the start in development
  mode). Otherwise `shown` is false and the host drops every shape as it arrives, so a mod
  that asks `shown` first builds nothing, and one that does not costs a call a shape.
- Limits a call (each worker's share, §5.4): 4096 lines and 128 labels; a label's text at
  most 160 bytes, cut at a character. Past them, or with a value not finite, a shape is
  dropped without an error: a drawing aid never stops a mod
  (`fnv_codemod::phase4a::CallBuffer::push_debug`).
- Engine (`engine/nvforever/src/codemod_motion_debug.rs`): after the finalize call, lines
  are gizmos; labels are projected through the world camera and shown as Bevy UI text
  from a pool of nodes (not egui: its context exists only while a tool panel is open), at
  most 256 on screen. Spheres and arrows are lines a mod
  draws itself. A record of `shown`'s answer goes into captures (`Answer::DebugShown`)
  so a replay draws as the run did. [design]

## 7. `motion-kernels`: generic native helpers

The research behind this section: open-source motion-matching implementations
(§12) spend their frame time in three loops: weighted nearest-neighbour search over a
normalised feature matrix, sampling and blending clips, and forward kinematics. A motion
database's feature matrix is small (e.g. 30,000 frames × 27 dimensions × 4 B ≈ 3.2 MB);
the clip poses behind it are not (30,000 frames × 60 bones × 28 B ≈ 50 MB before
compression) [hypothesis: arithmetic on assumed sizes]. Holding the pose data host-side
removes it from every worker's memory (§5.4).

```wit
interface motion-kernels {
    // Feature matrices and search
    upload-matrix: func(rows: u32, cols: u32, data: list<f32>) -> result<owned-handle, error>;
    build-index: func(m: owned-handle, kind: index-kind) -> result<_, error>;   // kd-tree, aabb-tree, none
    nearest: func(m: owned-handle, query: list<f32>, weights: list<f32>,
                  exclude: list<range>, k: u8) -> result<list<tuple<u32, f32>>, error>;

    // Clip banks: pose data stays host-side
    upload-clip-bank: func(skeleton-bones: u16, bank: list<u8>) -> result<owned-handle, error>;
    sample-blend: func(bank: owned-handle, samples: list<clip-sample>) -> result<list<bone-pose>, error>;

    // Kinematics
    forward-kinematics: func(parents: list<s32>, local: list<bone-pose>) -> list<transform>;
}
```

The mod decides everything (features, weights, when to search, what to blend); the
kernels only run loops. A mod can ignore them and do the work in Wasm (SIMD is on
[documented: code-mods.md §6.1]); the kernels exist so the budget holds with many NPCs.
Whether they are needed at all is the first measurement of phase M2 (§11). [design]

## 8. Capabilities

| Token | Unlocks | Approval label (draft) |
|---|---|---|
| `anim.pose` | `pose-control` | Animate characters in place of the game |
| `anim.movement` | `movement-control` | Move characters in place of the game |
| `physics.rig` | `physical-rig` | Drive physical bodies on living characters |
| `anim.assets` | `anim-assets` | Read its own animation data and keep a cache folder |
| `debug.draw` | `motion-debug` | Draw debug shapes over the world (development mode only) |

All need `api = "0.4"`. `motion-kernels` follows `anim.pose`. [design]

## 9. Engine work this needs

| Area | Files today | Change |
|---|---|---|
| Animation player | [anim_play.rs](../../engine/nvf-assets/src/anim_play.rs), [codemod_anim.rs](../../engine/nvforever/src/codemod_anim.rs) | Per-actor claim: skip clip selection for claimed bones, accept a written pose, keep sampling when `vanilla-as-input` |
| Locomotion | [locomotion.rs](../../engine/nvforever/src/locomotion.rs) | Per-actor switch from clip-derived speed to mod displacement; report actual displacement |
| AI movement | AI path following | Publish intent (desired velocity, corners, facing, stance) for claimed actors |
| Foot IK, head look | [foot_ik.rs](../../engine/nvforever/src/foot_ik.rs), [head_look.rs](../../engine/nvforever/src/head_look.rs) | Off for bones a mod claims |
| Physics | [ragdoll.rs](../../engine/nvforever/src/ragdoll.rs), `crates/fnv-phys` | Living-actor rigs, per-body modes, PD motors at substep, contact impulses, hand-off to death ragdoll |
| Combat | hit handling, text-key consumers | Hit-reaction hook; accept `anim-events` keys within timing windows |
| Code-mod runtime | `crates/fnv-codemod` (runtime, owned handles), the WIT, both script hosts | Motion tier, budgets, lifts, new interfaces, handle kinds with cleanup on retire |
| DevTools | [codemod_devtools.rs](../../engine/nvforever/src/codemod_devtools.rs) | Mod tab, debug draw, record and replay |
| Co-op | `engine/nvf-coop` | Motion-state channel (§10; later, on #7719) |

## 10. Co-op [design]

Not in the upstream tier yet (§5.5): this is the plan for the negotiated feature on #7719.

The host sends, per claimed actor at 10–20 Hz: root transform, velocity, the mod's
compact state (current clip id and time, or database frame), ragdoll mode and, while
physical, pelvis and a few key bodies. Clients rebuild poses with the same mod (package
digests already match through `coop-net`'s handshake). The 0.3 `coop-net` limits
(64 messages/s, 64 KiB/s per mod [documented: api-0.3.md]) are too small for 20 actors
at 20 Hz; the tier gets its own batched channel with its own budget.

## 11. Phases

Each phase is usable on its own and ends with an example mod, smoke scenarios and tests.

| Phase | Adds | Done when |
|---|---|---|
| **M1 Player slice** | Motion tier (single instance, player only), `motion-types`, `pose-control` (third person), `movement-control`, `anim-assets.read-package-file` | An example mod walks the player in third person with its own retargeted glTF clips and root motion; vanilla unchanged with the mod off (smoke) |
| **M2 Measure** | Profiling in F9; motion-kernels only if M1 numbers call for them | Report: cost per actor per frame for sampling, blending, FK and a 30k-frame search, in Wasm vs native |
| **M3 NPCs** | Intent for NPCs, LOD, suspension events, `anim-events` | 20 NPCs in Goodsprings animated by the example mod within budget; scripted idles and dialogue still play |
| **M4 Physical** | `physical-rig`, hit-reaction hook, get-up | An NPC hit in the leg staggers physically and recovers; death hands over cleanly |
| **M5 Scale** | Workers, cache files, record/replay (co-op channel later, #7719) | Replay reproduces a capture |
| **M6 Creatures** | Creatures served as NPCs are: claims, skeletons, poses, rigs; the `motion-creatures` example | A mod poses a gecko's head and gets a rig from its ragdoll (smoke `codemod-motion-creatures`) |

## 12. Research notes: motion matching references

Read 2026-12-09 for this proposal and for the mod design. Both are MIT licensed, so the
mod (or the engine, GPL-3.0) may port code from them with the licence notice kept.
**Their animation data is not covered by the code licence** and is not used.

- **Daniel Holden, "Code vs Data Driven Displacement" and the `orangeduck/Motion-Matching`
  example (MIT, C++)** [documented: theorangeduck.com; github.com/orangeduck/Motion-Matching].
  The common source of the method: features (future trajectory positions and directions,
  foot positions and velocities, hip velocity), per-feature normalisation, spring-damper
  trajectory prediction, inertialization for transitions, search acceleration.
- **`GuilhermeGSousa/godot-motion-matching` (MIT, C++, Godot 4.4 GDExtension, ~150 KB of
  source)** [documented: its README and `src/`]. Follows Holden's article. Useful for
  this design: bakes features per clip at a sampling rate and normalises each dimension by
  mean and standard deviation; a **schema hash** marks the database stale when feature
  settings change; queries run at a set frequency and are **forced when the wanted
  velocity or facing changes faster than a threshold**; a KD-tree over the weighted
  features; trajectory history in a ring buffer and prediction by spring-damper with
  **collision-tested movement**; three **root-motion "synchronizers"** (follow root
  motion, clamp to the controller, mix) — the same reconciliation problem as §6.3. Its
  transitions are a spring-weighted crossfade queue, not inertialization, and it has no
  mirroring, database partitioning, LOD or warping.
- **`voxell-tech/bevy_motion_matching` (MIT OR Apache-2.0, Rust, Bevy 0.17)**
  [documented: its README and source tree]. A BVH-driven prototype application with
  KD-tree and k-means matching. Useful as a Rust reference for data layout; it is an app,
  not a library yet, and its loader is BVH, not glTF.

What this changed in the proposal: capsule sweeps are needed from the first slice
(collision-tested trajectory prediction), now asked of 0.3.1's batched queries (§6.4); `motion-kernels` gained the
`weights` and `exclude` arguments (per-dimension weights and excluding frames near the
current one are what every reference does); `root-motion-mode` names both directions of
reconciliation; the debug tab and record/replay are in the API because all three
references lean on visualising features and costs to tune.

## 13. Open questions

1. Is a new tier acceptable, or should the motion stages run inside the gameplay tier with
   a larger fuel budget (determinism option A, §5.5)?
2. May the tier raise the memory cap to 512 MiB for mods that declare it?
3. Should `motion-kernels` exist from the start, or only if M2's measurement shows Wasm
   cannot hold 20 actors?
4. Licence exception for code mods ([code-mods.md §17 item 1](code-mods.md#L938)) is
   still open; an animation mod porting MIT code is unaffected, but its own licence choice
   depends on it.

## 14. M1 and an M3 start as built (2026-12-09)

What exists on the branch, and where it stops short of §6 and §11. [observed: the code
and its tests named here]

**Runtime (`crates/fnv-codemod`).**
- `schemas/codemod/wit-v04/world.wit`: `motion-types`, `pose-control`, `movement-control`,
  `anim-assets` (`read-package-file` only), the two motion exports. The
  0.1–0.3 packages are frozen copies under `deps/`; a test keeps them and the SDK mirror
  byte-identical.
- `motion-types` gained `in-motion-tier() -> bool`: a motion mod's `init` runs in both
  instances, and claims can only be made from the gameplay one.
- Manifest `api = "0.4"`, compiled components only (the script hosts stop at 0.3).
  Tokens `anim.pose`, `anim.movement`, `anim.assets`.
- Claims are owned handles (`pose-claim`, `movement-claim`, backend = actor ref), at most
  one of each per mod and actor, 64 per mod, made in the gameplay transaction and
  delivered to `Phase4aHost` on commit; retire drops them.
- A third store per mod (`TierKind::Motion`) exists when the mod has `anim.pose` and
  exports the motion stages: epoch-budgeted, no game access, shares the mod's memory
  budget. `Host::motion_prepare` / `Host::pose_finalize` take one mod's actors, a budget,
  and return validated outputs; bad output is refused per actor
  (`phase4a::validate_motion_outputs`, `validate_pose_outputs`).
- `anim-assets` runs on the gameplay and motion instances, never the visual one.

**SDK.** `nvforever_codemod::v04`: `CodeModV04`, `export_codemod_v04!`, `PoseOut::full` /
`PoseOut::masked`. Test guest: `crates/fnv-codemod/tests/fixtures/rust-sdk-v04-m1`.

**Engine.**
- `engine/nvf-play/src/codemod_p4a.rs`: the bridge (claims, package reads anchored in the
  mod's folder, batch rays and sweeps through the live queries lent for code-mod calls),
  `motion_prepare` before `PlaySet::Physics` (one call per mod with all its claimed
  actors: the player and the actors another system walks, within 4096 units of the
  player), and `RootMotionOverride`, which replaces the ground velocity in `player::step`:
  the keys' for the player, the walking system's (`NpcBody::velocity`) for others. An
  actor's root motion comes from its best pose owner that also holds a
  `mod-displacement` movement claim on it.
- `engine/nvforever/src/codemod_motion.rs`: tracks each claimed actor's skeleton (the
  player's third-person body, NPCs by `ActorRig::reference`), publishes its names,
  parents, rest pose and skeleton path (sent with the next prepare whenever the skeleton
  changes), runs `on-pose-finalize` once per mod in `BoneOverrideSystems::Visual` with the
  recorded vanilla pose, and writes the returned bones under the key `<mod>#motion`;
  per actor, higher claim priority takes a bone first.

**M1 limits (each is later work).**
- LOD by distance only (no on-screen size): within 1024 units every frame, within 2048
  every 2nd, within 4096 every 4th, staggered by reference; farther, not sent. A held
  actor keeps its last root motion and its last written pose; no `clip-hint` playback.
- Suspension is the `suspended` frame flag only (with `dead`, `ragdolled`), set for dead
  and out-cold actors and for the player and speaker in a conversation; their root
  motion and pose are ignored. Scripted idles, furniture, VATS and kill-cams are not
  detected, and there are no `pose-suspended`/`pose-resumed` events yet.
- NPC intent is only the walking system's velocity; their facing is taken from it, and
  their stance from the physics body and the companion crouch (no aim or path corners).
- `anim-events`: the engine derives events from what changed between an actor's frames
  (rising action flags, weapon drawn, stance, grounded, the suspension flags): jump,
  land, sneak-on/off, death and pose-suspended/resumed for every actor; for the player
  also equip/unequip (`PlayerControl::weapon_out`) and fire, melee-start and
  reload-start from the counts combat raises when an attack or reload starts
  (`WeaponAnim`), the reload with its clip's length at its rate. Every actor's hits
  that do not kill it give `hit-taken` (the body part by `GetHitLocation`'s number, as
  the data's part types name it; the point, direction and speed change of the hit's
  shove when it has one; whether the part is crippled) and `limb-crippled` when the hit
  crippled it. Weapon types are not sent (empty). NPCs' attacks and reloads: §22.
  Emitted keys are checked, dropped
  for suspended actors, counted (F9) and kept in `MotionFrame::keys`; nothing in the
  engine consumes them yet (no footstep sounds, no weapon attach), so the timing windows
  are not built.
- The player's `facing` is not applied (the heading stays the camera's); root motion
  applies on the ground only, and only its horizontal part.
- `lower-body` / `upper-body` split the skeleton by `Bip01` bone names [hypothesis:
  naming of the human skeleton; a skeleton-independent split needs the skeleton's own
  data].
- Masks are honoured for actors only: rays and sweeps always hit statics and terrain and
  skip actors' hit volumes; a ray hits actors' capsules only with the `actors` bit, and
  neither ever hits `ignore-actor`'s own capsule (a foot ray from above an NPC's ankle
  starts inside it: before this it hit there and lifted the foot 24 units [observed:
  2026-12-11, Easy Pete in Goodsprings]). Sweeps hit other actors' capsules whatever the
  mask.
- Intent: velocity, facing, stance, walk/run and jump only; no aim, look, weapon or
  path corners yet. Ground normal is always up.
- The budget is the player's Settings › Code Mods › Motion budget › Frame time (default
  4 ms; `[CodeMods] MotionBudgetMs` on the fork), shared by both stages and all mods; a
  change applies from the next frame. The F9 profiler tab shows the frame's spend against
  it, held and suspended actors, fallbacks and, per mod, actors, each stage's time, a
  running average, the peak and the average per actor (`MotionStats`). The M2 cost
  measurement is §15.
- The example mod of §11's M1 row (retargeted glTF clips) is mod work, not engine work;
  `examples/codemods/motion-lean` exercises the whole path with the vanilla pose instead.

## 15. M2 measurement: Wasm vs native (2026-12-09)

What a motion mod's own work costs in the motion tier, against the same code built
natively. The guest `crates/fnv-codemod/tests/fixtures/motion-bench` (Rust SDK,
`wasm32-wasip2`, `opt-level = 3`, Wasm SIMD on) and the native side compile the same file,
`kernels.rs`; the data is synthetic (seeded), nothing of the game is read. A test checks the
two builds give the same results (`guest_and_native_kernels_agree`); the measurement is
`cargo test --release -p fnv-codemod --lib motion_bench -- --ignored --nocapture`.
The Wasm side is a real `on-motion-prepare` call through `Host::motion_prepare` (epoch
interruption, the batch lifted and lowered), so it includes the call. Median of 41 calls,
microseconds per actor [observed 2026-12-09: AMD Ryzen 9 5900X, Windows 10, rustc 1.100,
wasmtime 51.0.1, release build]:

| Workload | 1 actor, Wasm | 64 actors, Wasm | Native | Ratio at 64 |
|---|---|---|---|---|
| Call only (no work) | 13.6 | 1.0 | 0.1 | — |
| Sample a clip, 60 bones | 15.0 | 1.7 | 0.4 | 4.0 |
| Blend two poses, 60 bones | 14.9 | 1.7 | 0.4 | 4.2 |
| Forward kinematics, 60 bones | 16.5 | 2.7 | 0.6 | 4.6 |
| Brute-force search, 30,000 frames × 27 features | 1078 | 1041 | 254 | 4.1 |

Without Wasm SIMD the guest was 20–40% slower (sample 2.9, FK 2.8, search 1360 per actor
at 64) [observed, same run].

Reading [hypothesis, from these numbers]:

- **A call costs ~14 µs**, then ~1 µs per actor to lift and lower. Two stages per mod per
  frame are ~30 µs, small against the 4 ms budget. Batching actors into one call (as
  built) matters; one call per actor would not scale.
- **Pose work fits easily.** Two samples, a blend and FK for one actor are ~8 µs in Wasm;
  20 NPCs ~160 µs plus the calls, about 5% of the budget.
- **A brute-force search does not.** ~1 ms per search in Wasm: a mod re-planning 20
  actors every 0.2 s (every 12th frame at 60 fps) spends ~1.7 ms a frame on average, with
  spikes when searches fall on one frame. Native is ~4× faster, but still ~0.25 ms per
  search; acceleration structures (the bounding-box tree and clustering
  motion-matching implementations use [design]) cut more than native code does.
- So for open question 3 (§13): `motion-kernels` is not needed for sampling, blending or
  FK. Its search kernel is worth having, and it should be an accelerated search over a
  host-held database, not a native copy of the brute-force loop.

**Built from this** (`crates/fnv-codemod/src/motion_kernels.rs`, WIT `motion-kernels`,
gated by `anim.pose`, gameplay and motion tiers): `upload-matrix`, `build-index`
(`none` or `aabb-tree`), `nearest` (weighted, `k` ≤ 32, up to 64 excluded row ranges),
`release-matrix`. The index groups rows in blocks of 16 inside blocks of 128, each with
per-column bounds, and skips a block whose closest possible point is farther than the
`k`-th best so far; its results equal the brute-force ones (tested), ties going to the
lower row. Matrices belong to the instance that uploaded them; caps: 256 columns, 16 Mi
values a matrix, 32 Mi values and 64 matrices an instance. Clip banks
(`upload-clip-bank`, `sample-blend`) and `forward-kinematics` are not built: the
measurement does not call for them.

The motion tier's canonical transfer limit is now the 4 MiB of §5.2 (it had the visual
tier's 16 KiB, too small for a pose batch of 64 actors or a matrix upload).

Measured as above with a database shaped like a real one (clips of 300 frames whose
features change a little per frame) and queries near a database frame, one search per
actor [observed 2026-12-09, same machine]:

| Search | 1 actor | 64 actors | Native |
|---|---|---|---|
| Brute force in Wasm | 1043 | 1060 | 260 |
| `motion-kernels.nearest`, `aabb-tree`, from Wasm | 84 | 56 | 52 |

With the kernel, 20 actors re-planning every 0.2 s cost ~0.1 ms a frame on average.
How much the index prunes depends on the data; uniformly random features would prune
far less [hypothesis].

## 16. M4 as built (2026-12-09)

**Interface** (`physical-rig`, capability `physics.rig`, label "Drive physical bodies on
living characters"). `create-rig(actor)` and `destroy-rig` run in the gameplay tier and
make an owned handle (`physical-rig`; at most 24 per mod: 16 until 2026-12-12, raised so 20 people and the player each hold one), released with the mod's other
handles. From the motion tier, for an actor sent in the current call: `set-modes`,
`set-targets` (a body's bone rotation relative to its joint parent's bone, with
stiffness, damping and a torque cap) and `impulse-at` travel with the call's keys and
are applied by the engine after the call; `layout` (bone names, joint parents) and
`body-states` (position, rotation, linear and angular velocity after the last step) are
read back. `set-hit-reactions(actor, engine)` turns the engine's own staggers on the
actor off (the mod reacts) or on again: the hit-reaction hook of §6.7, as a switch
rather than a call per hit, since the 0.1 `hooks` enum is frozen.
`set-death-hold(actor, seconds)` (0 to 3, `MAX_DEATH_HOLD`; 0 at the start) asks the
engine to hold a killed actor's corpse that long, the rig staying the mod's: the death
event's actor is sent flagged dead but not suspended (its rig commands kept), its killing
hit sent as a `hit-taken` too (the way it went), and when the hold ends, the mod lets go
(its hold set to 0, its rig destroyed) or a dismemberment, VATS or a kill camera takes the
body, the corpse's ragdoll starts from the bones as the rig left them, at the rig bodies'
mean velocity (`nvforever/src/deaths.rs` `DeathHeld`). None for a body a script throws
(`PushActorAway`), for one killed in VATS or a kill camera, or killed where its ragdoll
cannot start (unloaded ground). Log: "death hold: ID: killed, its code mod's rig plays the
death for S s" and "… the corpse's ragdoll takes it (why)". [design, 2026-12-12]
`layout` gives each body's mass as physics built it (`masses`, the weights of the
centre of mass, for a mod to find where an animated pose would put it).
`center-of-mass(actor)` (position, velocity, mass, over every built body, kinematic ones
too) and `contacts(actor)` (per body and thing touched, its hardest contact: point, the
normal from the thing into the body, the last step's impulse, the actor or reference
touched, none for the terrain; its own bodies left out) are read per actor, published with
the body states after each frame's physics (`fnv-phys` `ragdoll_mass_center`,
`ragdoll_touches`). Impulses come from the solver's manifolds (its contact clusters where
it made them; the plain manifolds hold none [observed: 2026-12-12, fnv-phys test
`a_living_rig_reports_its_mass_centre_and_what_it_stands_on`]); a body asleep keeps its
last ones. Kinematic bodies touch nothing fixed (rapier leaves kinematic–fixed pairs out),
so contacts with the ground are a powered or limp body's. [design, 2026-12-12] No profile
(limits and masses from the mod) and no `pose-from-bodies` yet: `body-states` gives the
bodies' poses. [design]

**Engine** (`engine/nvforever/src/codemod_rig.rs`, `fnv-phys` `ragdoll/motors.rs`):
- The rig is the skeleton's own ragdoll with the worn armour's Ragdoll Templates, as the
  actor's corpse would have, built with every body kinematic and its colliders on the
  living hit layer (BIPED): rays find the actor alive there; ragdoll bodies do not touch
  characters or hit volumes, so the actor's own capsule does not fight it. While the
  rig exists it is the actor's hit volume (the capsule volume is dropped for actors with
  a ragdoll, `hitvol.rs`), its bodies reporting their limb's body part. [design]
- Each frame after the transforms are propagated: the frame's commands in order, then
  each kinematic body to its bone (the animated pose with the mods' poses on it). They
  take effect at the next physics step, a frame late. Motors run at every physics step
  (rapier's joint motors; a target's per-axis angle is `2·asin(q_i)` of the joint-frame
  rotation, rapier 0.36.1 measuring `sin(angle/2)` [documented: `motor_angular_generic`]).
- A body set kinematic again after being powered or limp eases back: for 0.2 s its bone
  is blended, smoothly, from where physics last drew it to the animated pose, rather than
  jumping there; the pose motors reach can be some way off the one they are sent (joint
  limits; 10 to 35 degrees at the forearms, hands and neck in the motion overhaul's
  hit reactions) [design, 2026-12-11; observed 2026-12-11 in the mod's smoke `codemod-motion-overhaul-flinch`, on the fork].
  The first time an actor's motor targets are not all set (a body not powered, a joint
  with no frames to turn), it is logged once.
- Bones of bodies that are not kinematic are written where the bodies are drawn, after
  the bone overrides and before propagation: physics wins over a mod's pose for them.
- **Stunned** while the root body (the pelvis, else the first body without a joint parent)
  is not kinematic: mods see the actor `ragdolled` (not `suspended`: their output still
  applies), its root motion is held at zero (`RootMotionOverride`) and an NPC does not
  attack (`npc_combat.rs`). Powering only an arm leaves the actor on its feet. Setting
  the root body kinematic again moves the character under the pelvis (the ground below
  it, checked as `npc_spot` checks a spot; for the player `place_player`); the get-up
  clip is the mod's to play.
- Death and knock-outs: an actor that gets a corpse leaves its rig to the engine's
  ragdoll, built again from the bones' pose then (the bodies' velocity is not carried
  over). After a knock-out the rig is built again while the mod holds it. Nothing of a
  rig is saved: a game saved during it loads the actor standing.

**M4 limits (each is later work).** The player was not stopped from firing while
stunned and impacts did not damage the actor: both built since (§24); there is no
hit-reaction hook (a mod reacts to `hit-taken` events, §14, alongside the engine's own
stagger); the
velocity is not handed over to a corpse; rigs are not replicated in co-op.


## 17. M5 record and replay as built (2026-12-09)

- **Recording.** The F9 profiler's motion section has a Record button (10 s); the test aid
  `NVF_PLAY_TEST_MOTION_CAPTURE=<seconds>` starts one at the first motion call. While it
  runs, every `on-motion-prepare` and `on-pose-finalize` call of every mod is kept with
  its input, the answers the engine gave the mod's host calls during it (ray and sweep
  batches, rig layout and body states) and a digest of its checked result (keys and rig
  commands included). Skeletons are sent again when it starts, so the capture holds them.
  At most 20,000 calls are kept. It is written to
  `<cache>\codemods\motion\capture-<unix time>.nvfmotion` (postcard; format version 1).
  [design]
- **Replay.** `fnvtool codemod motion-replay <mod folder> <capture> [--budget-ms N]` loads
  the mod without a game (its settings from the engine home's `codemods.ini`; package
  files read from its folder), feeds the calls back in order, each with its taped
  answers, and compares each result's digest. It reports the calls that matched, the
  first 32 that differed, calls for other mods (skipped), host calls with no taped
  answer and the time spent in the mod. A mod whose results depend only on their input
  (its per-actor state travels in the input) reproduces the capture exactly
  (`a_capture_replays_on_a_fresh_instance_without_a_game`). [design]
- **Limits.** The digest is of the results' printed form, equal within one build, not
  across builds. Not taped: what the mod's gameplay tier does (a replay runs only its
  load), memory its motion instance built up before the capture began (a fresh instance
  replays it), and game reads outside the motion host's calls. Replay compares; it does
  not yet show the poses.

## 18. M5 cache files as built (2026-12-09)

`anim-assets` gains `read-cache-file(name)` (`none` when it is not there) and
`write-cache-file(name, bytes)`, on the gameplay and motion tiers with `anim.assets`. A
mod's files are kept in `<cache>\codemods\mods\<mod id>\` under the engine's cache
(`EngineHome::cache_root`, never the game folder): plain names of 1 to 64 of
`A-Z a-z 0-9 . _ -` not starting with a dot, at most 64 MiB a file and, by default, 512 MiB a mod (the player's Code Mods › Motion
budget › Cache per mod, 128 MiB to 2 GiB);
every open is anchored to the folder and a write replaces its file whole
(`fnv_codemod::mod_cache`). A motion replay reads and writes the same folder, so it finds
what the game built. `read-game-clip`: §25. [design]

## 19. M5 motion workers as built (2026-12-09)

- **Asking.** A mod that keeps no per-actor state in its instance (§5.4) declares
  `[limits] motion-workers = K` (1 by default, at most 4). The engine runs
  `min(K, N)` motion instances of it, N the player's Code Mods › Motion budget › Motion
  instances (`codemod-motion-instances`, default 2, 1 to 4, for mods loaded after a change); the extra ones start after the main one at load,
  and one that fails to start is left out with a warning. [design]
- **A call.** A motion-prepare or pose-finalize call with two actors or more is split in
  contiguous runs of nearly equal size, one per instance, each on its own thread at once
  (`runtime::motion_workers`). Results, keys and rig commands come back in actor order,
  so the engine sees the same thing as from one instance
  (`motion_workers_split_a_call_and_match_one_instance`). All instances share the one
  epoch budget: the call stops when the frame's budget runs out, whichever instance is
  running. [design]
- **Owners.** Each instance is its own owner (`OwnerScope::worker`, shown `+w1` …): an
  instance that traps or runs out of time is rolled back and dropped alone, its actors
  get no result that frame, and the others go on. A stopped main instance is started
  again as before (§14); workers are not. [design]
- **Spatial queries.** On the fork a worker's ray and sweep batches went to the calling
  thread, which answered them while it waited; with batched queries left to 0.3.1 (§6.4)
  that broker is not in the upstream tier. Rig reads take a lock and are read from any
  thread. [design]
- **Limits.** While a capture records (§17) calls are not split: the tape keeps one
  call's answers in order. Memory: each instance has its own linear memory, charged
  against the mod's one memory budget, so K instances share `memory-mb`; large data
  belongs in kernels (§7). Not yet measured in game: whether the split pays for its
  threads at the actor counts the game has (a few dozen in a busy cell). [hypothesis]

## 20. M5 co-op motion channel as built (2026-12-09)

**Not in the upstream tier:** built on the fork and taken out for review; it returns on
#7719 (§5.5). Kept as the design.

- **Wire.** Co-op protocol 213 adds `Msg::Motion` (kind 46, `nvf_coop::motion_net`), from
  the host only (a guest's is dropped and counted against it, as the world's messages
  are). One message is one motion mod's id and up to 64 entries in about 1,000 bytes;
  each entry is an NPC's reference, root position and facing, velocity, the rig's mode
  (animated or physical), the mod's state when it is at most 512 bytes (a larger state
  goes without it and the guest's copy keeps its own), and, while physical, its root
  body and up to three of the root's children. Every count is bounded and every float
  finite on read. [design]
- **Budget.** Its own, not the 0.3 `coop-net` limits: a token bucket per guest of
  96 KiB/s with a 32 KiB burst; a round goes whole or not at all. Rounds go at 15 Hz;
  each mod's newest round wins on the guest. [design; values hypothesis: about 45 KB/s
  for 20 actors at 20 Hz with 64-byte states]
- **Host.** After each motion-prepare, the host keeps each mod's NPC results
  (`MotionFrame::coop`); `nvforever::coop::motion_sync` sends them to every guest. The
  player's own motion is not sent: the players' states carry it. [design]
- **Guest.** For an NPC the host's round named in the last 0.5 s, the guest's copy of
  the mod gets the host's state in place of its own and the `ragdolled` flag when the
  host's rig is physical; its root motion is not used, as the host's actor stream
  (`Msg::Actors`) moves the NPC. The pose stage runs as before on the guest's own copy.
  [design]
- **Limits.** Guests' rigs from the bodies sent and thinning by distance: §26. Run once
  in a two-game session on one machine (2026-12-12, the motion overhaul): the guest's copy
  took the host's state and followed its clips, and mirrored the host's fallen rig 35 ms
  after the fall, back to the animation with the host's (log `codemod rig: actor X mirrors
  the host's physical rig`). [observed 2026-12-12: a two-game session on one machine,
  the fork's build with the motion overhaul]
- **NPCs with no body on a guest** (2026-12-12). The host's NPCs have no walking body on a
  guest. Two engine paths needed one: code mods' spatial queries (`actors_in_radius`) now
  also list `PhysState::host_drawn` (the NPCs the host's poses place in the player's space,
  refilled by the residents each frame), and the pose stage takes an actor with no body
  where it is drawn (`MotionFrame::npc_feet`, as the prepare stage does). Before, a guest's
  copy never claimed such an NPC found only by search, and the pose of one it did claim was
  never shown (the game's own clips played). [observed 2026-12-12: two-game sessions on
  one machine, the fork's build with the motion overhaul]

## 21. M6 creatures as built (2026-12-09)

- **Nothing in the engine was humanoid-only.** Creatures are built by the same
  `spawn_actor` as people, sit in the same physics table of walked actors and can be
  claimed by reference like any NPC, so they get the same frames, skeleton info, pose
  stage and root motion. The engine knows no creature's anatomy: a mod finds bones by
  name in the skeleton it is sent, and tells a gecko from a person by
  `skeleton-info.skeleton-path` (`meshes\creatures\nvgecko\skeleton.nif`, 88 bones,
  `Bip01 Head` [observed 2026-12-09, smoke `codemod-motion-creatures`]). [design]
- **Rigs.** A creature's physical rig is built from its skeleton's ragdoll as a person's
  is (a gecko's: 25 bodies, 24 joints [observed, same run]); its root body is the
  pelvis when there is one, else the first body with no parent. A creature with no
  ragdoll (turrets, some robots) gets no rig: it is logged once and `rig-info` stays
  empty. Hit events name a creature's body parts by the same hit locations as a person's.
  [design]
- **Fliers.** No vertical root motion was added: in this engine fliers (cazadors,
  bloatflies, eyebots) walk on the same character capsule as everyone else and their
  height in the air is their animation's, which a mod sets through the bones it writes
  (`creature_pace.rs`). [design]
- **Creature states.** The engine has no creature-only states (burrowing, asleep) to
  mark as the engine's own; dead, out cold and in conversation apply to creatures as to
  people (§6.2). [design]
- **Fixed on the way (M4).** The corpse system's sweep set aside every ragdoll whose
  actor was no corpse of its own, so a living rig was taken out of the physics world
  and built again every frame (about 60 times a second per rig) and its pose was kept as
  a corpse's rest pose. Living rigs (`codemod_rig::PoweredRigs::holds`) are left out of
  the sweep now; the smoke scenario forbids the drop. [observed 2026-12-09]
- **Example.** `examples/codemods/motion-creatures` claims the pose of every actor within
  2,000 units of the player, asks for its rig and nods the first bone named `Head` on top
  of the game's pose. [design]
- **Limits.** Creature attack events come with the NPCs' (§22). Not yet checked in game: a creature without a ragdoll, a flier, and a
  creature stunned by its powered rig. [hypothesis]

## 22. NPC and creature attack and reload events (2026-12-09)

- **Source.** The engine's own combat already tells its animation every NPC's and
  creature's attack and reload (`attack_anims::PlayAttack`, from `npc_combat` and, on a
  co-op guest, from the host's puppets). `codemod_motion::npc_combat_events` turns each
  into a motion event for the actor's next frame, as hits are (§16): a shot or thrown
  grenade is `fire`, a blow (a person's or a creature's bite, claw or sting) is
  `melee-start`, a reload is `reload-start` with the length of the reload clip in the
  actor's own rig for the weapon it holds (`AttackTimes::reloads`; 0 when its rig has
  none yet). A round-by-round reload (the .357 revolver) sends one for its opening clip
  (that clip's length) and one for each round (the reload clip's whole length: the next
  round cuts it short, the last plays on through the close), so a mod timing the reload
  by them holds it to the end; with one event an NPC's revolver reload let go of the gun
  after the first round [observed in NVForever: HazelHS's play of 2026-12-13]. A
  block's reactions send nothing; the player keeps its own source (§14), which sends
  its round-by-round reloads the same way (`codemod_p4a::combat_events`). [design]
- **Seen.** At the gecko spot a gecko's bite reached the motion tier as `melee-start`
  [observed 2026-12-09, smoke `codemod-motion-creatures`]; the mapping has a unit test
  (`npc_attacks_and_reloads_become_motion_events`). [design]
- **Limits.** An NPC's reload time is its clip's length, not scaled by its reload speed
  (the player's divides by its weapon's reload rate). An NPC reload was not seen in game
  in this run. [hypothesis]

## 23. Weapon types in the intent (2026-12-09)

- **What is sent.** `intent.weapon-type` is the animation prefix of the weapon in the
  actor's hands, the one that names its clips: `h2h`, `1hm`, `2hm`, `1hp`, `2hr`, `2ha`,
  `2hh`, `2hl`, `1gt`, `1lm`, `1md` (WEAP Animation Type, `fnv_actor::weapon::AnimType::
  prefix`, animation.md §9.1). `equip` carries the same string (§6.7). [design]
- **The player.** From the combat state's weapon in use (`Combat::player_weapon`; none
  or a type the table does not know: `h2h`), drawn as `PlayerControl::weapon_out` says
  (`codemod_p4a::weapon_prefix`). [design]
- **NPCs.** From the stance of the weapon the engine holds on the rig
  (`weapons::WeaponHold::stance.prefix`, whether it should be drawn:
  `WeaponHold::drawn`), published each frame by `codemod_motion::npc_weapons` while a mod
  holds a claim (`MotionFrame::npc_weapons`). An NPC with no weapon held, and creatures
  (whose attacks are their body's), send an empty type, not drawn. [design]
- **Checked.** Unit tests `weapon_types_are_the_animation_prefixes` and
  `events_follow_changes_between_frames`. [design]

**NPC headings and the engine's own animation** (2026-12-11). An NPC's root yaw and
`desired-facing` are its body's heading, as the engine turns it (`nav.rs`; collected with
the weapons, `MotionFrame::npc_headings`): before, a standing NPC was sent 0, and a mod's
foot rays and look points faced north. An NPC the engine animates itself for now, on
furniture (getting on, on it, getting off) or playing a special idle (`ActorIdle`), is sent
suspended, its `pose-suspended` reason `scripted` (`MotionFrame::npc_busy`,
`derive_events_scripted`), so a locomotion mod leaves sitting and package idles to the game.
Unit test `an_npc_busy_with_the_engines_own_animation_is_suspended_as_scripted`. [design]

**NPCs standing without a walking body** (2026-12-12). The residents keep a character (a
walking body, `PhysState::npcs`) only while they walk an NPC, and the motion tier sent only
NPCs with one: a claimed NPC that stopped (to shoot, to face the player) left the tier
without a word, the game's pose showing, a mod's state for it (a get-up under way) stranded
[observed 2026-12-12: the mod's smoke `codemod-motion-overhaul-fall`, on the fork]. Such an NPC is now sent standing
where it is drawn (its transform's feet, `MotionFrame::npc_feet`, collected with the
headings): grounded, `stand`, `idle`, wishing no move (`npc_standing_frame`). When a mod's
root motion moves such an NPC (10 units/s or more: a get-up, a stumble), the residents give
it a character for it and move it there, as an attack clip's travel carries an actor
(`RootMotionOverride::carried`, merged into `residents` `Core::carry`): walls, the player and
others stop it, its walker and its place in the game follow, and its walk waits; it stays
carried while the motion moves it and 0.3 s after it last did (`MotionFrame::mod_carried`,
`carry_step`: its new character is not taken for a walk's, and a carry that slows for a frame,
the new character held back on its first step, is not ended and begun again each frame), and
its character goes when the motion stops, as a standing actor's does. The mod must hold a
`mod-displacement` movement claim on the NPC, as for any root motion: the overhaul takes one
on each person it poses (config `npc_root_motion`, default on), so their walks too move by
its displacement. Logs "a mod's root motion carries actor X, standing: it gets a character" and the
residents' "a code mod's root motion carried it N units of M". A stunned NPC is not
carried. Unit test `a_mods_root_motion_carries_only_an_npc_the_residents_do_not_walk`. [design] A claimed actor that is still not sent (no body
and not drawn, or out of the motion range) is logged when the reason changes ("codemod
motion: claimed actor X is not sent: …", "… is sent again"), and so is a claim's end
("actor X is no longer claimed"). Unit test
`an_npc_standing_without_a_walking_body_is_sent_still_where_it_stands`. [design]

**NPC look points and the engine's own foot and head work** (2026-12-11). Where a mod's
pose claim covers an NPC's head, the engine's head tracking (`head_look.rs`) still chooses
whom it looks at, but writes no bones: it puts that point (the target's eyes, game space)
in `MotionFrame::npc_looks`, sent as the intent's `look-target`. Where a claim covers the
legs, the engine's foot placement (`foot_ik.rs`) stays off that actor
(`codemod_motion::mod_posed`). The mod's smoke `codemod-motion-overhaul-flinch` (on the
fork, 2026-12-11) checks that Easy Pete's head turns. [design]

## 24. Stunned players and impacts (2026-12-09)

- **The player cannot fire while stunned.** While the player's rig has its root body out
  of the animation's hands (§16), `codemod_p4a::hold_stunned` takes back the trigger,
  the reload and ammo swap asks, and the block/aim, before combat reads them (as a held
  object takes the trigger, `grab.rs`). The weapon stays drawn. The design's "cannot use
  items" is not built: the Pip-Boy and hotkeys still use aid items. [design]
- **Impacts hurt a stunned actor.** Each frame a rig is stunned, the root body's velocity
  is compared with the last frame's: the velocity it lost beyond what gravity gave it is
  an impact of that speed (`codemod_rig::impact_speed`; none when it kept or gained
  speed, as from a push or while falling). It is charged as the landing of a fall that
  reaches that speed, `h = v²/2g` with the physics' gravity, through the engine's fall
  damage (`nvf_play::falls::Fell`): `fJumpFallHeightMin` (600 units, about 907 units/s)
  and the rest of that rule, its leg damage, god mode, the worldspace's no-NPC-fall-damage
  flag and the `FallDamage` hook. The frame a mod's impulse moved the rig counts none.
  Impacts above 400 units/s are logged. Contact impulses are not read: the root body's
  change stands for them, so a blow to a limb that does not slow the pelvis does no
  damage. [design; hypothesis: that the original charges ragdoll impacts at all is
  not checked]
- **The player's hits reach mods** (2026-12-11). A hit on the player is sent to the
  player's frame as `hit-taken` (and `limb-crippled` when it crippled the part), as an
  NPC's is: combat keeps each (`HitFeedback::player_hits_for_mods`, at most 16 waiting,
  the oldest dropped) with where it struck and the way it travelled, the shot's own
  (`GetHit3DData`) when it has them, else from the attacker toward the player; the
  frame sends them (`codemod_p4a::player_hit_events`). There is no shove (force 0) and
  no weapon type. Unit test `the_players_hits_become_events_with_their_way`; the mod's smoke
  `codemod-motion-overhaul-flinch` (on the fork, 2026-12-11). [design]
- **Checked.** Unit tests `a_stunned_player_cannot_fire_or_reload` and
  `impacts_are_the_speed_lost_beyond_gravity`. Not yet seen in game. [design]

## 25. `read-game-clip` as built (2026-12-09)

- **The call.** `anim-assets.read-game-clip(path)` (capability `anim.assets`, gameplay and
  motion tiers) returns a vanilla `.kf` clip from the player's install. `path` is relative
  to the game's Data, under `meshes\`, ending in `.kf`, with either slash, at most 260
  bytes and never a drive or `..` (`phase4a::validate_game_clip_path`). The engine reads it
  through the game's virtual file system (archives and loose files, the load order's
  winner), so nothing of the game ships with a mod. A file the game does not have is a
  `not-found` error. [design]
- **What comes back** (`game-clip`): the first controller sequence's name, its length
  (stop minus start, at most 60 s), the sample rate (30 a second), whether it loops (cycle
  type loop), its text keys (seconds from the start) and up to 256 bone tracks. Each
  track is sampled at the rate from the start to the stop, both ends, by the engine's own
  playback (`TransformTrack::rotation_at`, `Channel::sample`): local rotations `[x, y, z,
  w]` and positions in the parent's space, as the engine sets the bone when it plays the
  clip, so they match the skeleton's rest pose the mod is sent (§6.1). A part the track
  does not key is an empty list. Scale and the visibility, emitter and material tracks
  are not returned. [design]
- **Cost.** Decoding is done in the guest's call (on the motion tier, inside its budget):
  read clips in `init` or once on the gameplay tier and keep them. The engine keeps the
  last 64 clips it sampled, shared by every mod, and forgets them when the game's files
  are mounted again (`codemod_motion::lend_game_files`). [design]
- **Replay.** A motion capture does not tape it: a replay without a game has no clips
  (§17). [design]
- **Checked.** Unit test `game_clips_are_sampled_from_their_start`; the
  `motion-creatures` example reads `meshes/creatures/nvgecko/mtidle.kf` once
  and the smoke scenario `codemod-motion-creatures` expects its line: 13.33 s, 84 tracks (78 turning), 402 samples, 2 text keys [observed 2026-12-09].

## 26. Co-op: thinning by distance and guests' rigs (2026-12-09)

**Not in the upstream tier:** built on the fork and taken out for review; it returns on
#7719 (§5.5). Kept as the design.

- **Thinning.** The host sends each guest an NPC's motion as often as the NPC's distance
  from that guest's feet (its newest player state) asks, in the motion tier's own bands
  (§5.3): every round (15 Hz) within 1,024 units, every 2nd within 2,048, every 4th within
  4,096, never farther (`coop::motion_sync::rounds_between`). Rounds are staggered by
  reference, so far NPCs do not all go in the same round. Every 4th round is 3.75 Hz, a
  round every 0.27 s, inside the guest's 0.5 s hold (§20). A guest not heard from yet
  gets every NPC every round. [design]
- **Guests mirror physical rigs.** For an NPC whose host round says its rig is physical,
  the guest builds the same rig from the NPC's skeleton and armour (§16) and holds the
  bodies the host sent (its root and up to three children) kinematic where the host has
  them; the other bodies go limp under the guest's physics, so the limbs fall from the
  host's pelvis and chest. The guest's mods' rig commands for it are not applied (the
  host decides). The NPC is flagged `ragdolled` and its bones follow every body. When
  the host's rounds say animated, or stop for 0.5 s, the rig goes back to kinematic and is
  dropped unless the guest's own mod holds it (`codemod_rig::mirrored_rigs`). A mirror
  takes no impact damage: the host's game deals it. [design]
- **Checked.** Unit tests `far_npcs_go_to_a_guest_less_often` and
  `a_guest_mirrors_the_host_s_physical_rigs`. Not run in a two-game session. [hypothesis:
  that four bodies hold the rest of the body close enough to the host's]

## 27. Passing through: vaults and mantles (2026-12-10)

- **`motion-out.pass-through`.** A mod whose `mod-displacement` claim moves the player
  sets it for a frame to move the capsule by that frame's `displacement`, `z` included,
  through whatever it meets, kept on the ground with no gravity and no jump (the jump
  intent is dropped that frame). It is for a move the clip carries over or onto
  something: a vault, a hurdle, a mantle; the mod checks there is room where it ends (with
  batched rays once §6.4's queries land). When the mod stops setting it, the capsule's usual
  movement, gravity included, takes over from where it was left. Other actors and a
  stunned player ignore it (`RootMotionOverride::player_pass`, `player::step`). [design]
- **Checked.** Unit test `a_pass_through_lifts_the_player_as_given_and_holds_them_up`
  (a 40-unit rise over 20 ticks, held up, then falls once it stops). The motion
  overhaul's vaults and mantles use it. [observed 2026-12-10: tests]

## 28. A controller sprint toggle (2026-12-10)

**Not in the upstream tier** (§6.3, left out after review): built on the fork for the motion
overhaul; kept here as the design for the native or generic replacement.

- **`movement-control.set-sprint`.** A mod holding the player's movement claim sets
  `sprint-mode` `pad-toggle`: a press of the controller's Sprint button (once Sprint is
  bound to one and the Sprint switch is on) starts a sprint that lasts, the button let go,
  until it is pressed again or anything interrupts it: whatever stops a sprint
  (`nvf-play::sprint::Blocked`: an action, aiming, crouching, a reload, no AP, water), leaving
  the ground, walking (the walk key, or the stick pushed less than a run), the stick let go
  or pulled back. Then a new press is needed. Keys still hold it. `settings` (and the claim's
  release) gives back the held button (`control::SprintByMod`, `sprint::update`). [design:
  HazelHS 2026-12-10]
- **Checked.** Unit tests `a_sprint_mode_holds_only_on_a_held_player_movement_claim` and
  `a_toggled_sprint_lasts_until_the_stick_or_a_press_ends_it`; the motion overhaul asks for
  it (config `pad_sprint_toggle`). Not yet played with a controller.

## 29. The third-person camera: shoulder and lag (2026-12-10)

**Not in the upstream tier** (§6.3, left out after review): built on the fork for the motion
overhaul; kept here as the design for the native or generic replacement.

- **`movement-control.set-camera`.** A mod holding the player's movement claim gives a
  `camera-spec`: `shoulder-switch` puts the camera behind the other shoulder on the Camera
  Switch Shoulder control (Controls › Actions, greyed without it; no key by default). On the
  controller, unless the player binds it elsewhere, a press of `shoulder-button` (D-pad
  left, right, up or down; the motion overhaul's default D-pad left) works it, and the
  control pressed on the same button (D-pad left's Hotkey 4) acts on a hold of it instead,
  through the controller's own hold kind (`Bindings::shoulder_button`,
  `Bindings::pad_binding`) [design: HazelHS 2026-12-13, "only be one button used to toggle
  switching sides (one press, to switch the side) and it should defualt to the left D-pad
  button and the mapping should for this should also be changable in the mod's menu";
  until then two controls, Camera Left Shoulder and Camera Right Shoulder, on a tap of
  D-pad left and right]. The camera's spots, drawn, holstered
  and aiming, are mirrored behind the left shoulder and eased there as any change of spot.
  `follow-lag` and `turn-lag` (seconds, 0 to 1) are a spring arm's lags: the camera's pivot
  and its turn reach 95 % of the player's in that time; while a gun is aimed the turn's lag
  is `aim-turn-lag` (0: none, the crosshair where the shots go; added 2026-12-12 for the
  motion overhaul's "Rotation lag while aiming", HazelHS's choice), and a jump of 300 units or more (a teleport) is not lagged
  (`control::CameraByMod`, `place_camera`). `aim-zoom` (game units, 0 to 50) places the
  aiming spot that much nearer than the wheel's distance, in place of the player's Aiming
  camera distance, which the settings page then shows as set by a code mod
  (`control::wanted_spot`) [design: HazelHS 2026-12-12, "Aim zoom ... should be returned to
  its original functionality", the zoom moving to the mod's own settings]. `crosshair-dot`
  (HUD units, 0 or 1 to 8) makes the plain third-person crosshair a single dot that wide
  whatever the player's crosshair style, except through a scope (`reticle::look::shown`,
  `Situation::mod_dot`) [design: HazelHS 2026-12-12]. [design: HazelHS 2026-12-10]
- **Checked.** Unit tests `a_camera_spec_holds_only_on_a_held_player_movement_claim_and_is_clamped`,
  `the_shoulder_switch_takes_the_mods_button_and_holds_the_old_control` and
  `the_camera_mirrors_its_shoulder_and_lags_as_a_mod_asks`. Not yet played.

## 30. The holster: a sling (2026-12-10)

**Not in the upstream tier** (§6.3, left out after review): built on the fork for the motion
overhaul; kept here as the design for the native or generic replacement.

- **`movement-control.set-holster`.** A mod holding the player's movement claim gives a
  `holster-spec`. With `sling` on, a weapon the game carries on the back in third person
  (its holster clip's `prn:` names a `Bip01 Spine` bone [observed: `Bip01 Spine2` for rifles,
  `player_body.rs`]) hangs from the `anchor` bone instead: `hip` is `Bip01 Pelvis`, `chest`
  `Bip01 Spine2` (else `Bip01 Spine1`); weapons the game carries elsewhere (pistols on the
  hip) stay. `place` is where the weapon's middle hangs from the anchor bone (the centre
  of the bounds of its model's shown shapes on the `Weapon` node, from their meshes'
  vertices, `measure_weapon`, three frames after the model is put in, so every shape has
  its place; the grip until then, never another weapon's middle) [design: HazelHS
  2026-12-11, "the pivot point should be set in the exact middle of all long guns"]. The
  first measure read the renderer's bounds and the shapes' inherited visibility, which
  come late for a new model: some weapons were measured minutes late or partway (a 2hl
  24 units long), and hung by the grip or another weapon's middle meanwhile [observed:
  HazelHS's pictures and log, 2026-12-11]. `pivot` moves that point along the barrel by a
  share of the model's measured length, -0.5 to 0.5 (below 0 toward the stock), so a mod
  can hang every weapon a little toward its stock [design: HazelHS 2026-12-11, "10% more
  towards the stock/handle"]. `barrel` and
  `top` the weapon's axes, all in the actor's frame of the bind pose (x right, y forward, z
  up), so the weapon rides the bone's moves; the `Weapon` node's +X is the barrel (the axis
  shots leave along) and its top is the model's up (`WEAPON_UP`, +Y [observed], read from a rifle aimed
  in third person: the log line `the weapon's up is its local`), so a `top` of straight
  up turns the trigger to the floor [design: HazelHS 2026-12-11]. The host keeps the place
  within 60 units and makes the axes unit and square (`HolsterSpec::clamped`).
- **The swing.** The slung weapon is a body hanging from one pivot, its place (the grip),
  free to turn any way about it: its weight, 18 units along the barrel, lags the pivot's
  acceleration (a torque of the reach crossed with it), and its turn keeps its spin as
  the body turns under it; a pendulum's pull back to its resting turn (gravity over the
  reach) and a seventh of critical damping settle it after a few swings. It turns at most
  0.8 rad from rest any way, and 0.25 rad toward the body; stepped at 240 Hz, still again
  after a jump of 60 units in a frame (`player_body::swing_sling`) [design: HazelHS
  2026-12-10, "giggle partially with the characters movement"; 2026-12-11, "completely
  free in all directions (within some limits) and move as a physics object that has
  intertia", about "a single pivot point where it is attached"]. `sway` (0 to 1) is how
  much of that swing is shown.
- **Drawing it and putting it away.** The draw and unequip clips, which reach over the
  shoulder to the back, do not play for a slung weapon: the weapon goes between the hand
  and the sling as the hands time it (in the hand from the draw's hand-over, in the sling
  from the put-away's) [design: HazelHS 2026-12-11, "disable the grab and put away
  animations while the new holstering / sling is enabled"]. The log gives the anchor's and the grip's
  places in the bind pose the first time a weapon hangs in the sling.
- **Every NPC too** (2026-12-13). While the player's movement claim holds a sling, the
  weapon each NPC carries on the back hangs in the same sling: `weapons::reparent` hangs
  its `Weapon` node from the anchor bone (the stance's bind places, `Stance::sling_anchors`),
  and `weapons::npc_sling`, after every pose of the frame (the clips', a code mod's bone
  writes and its rigs) and before the transforms propagate, sets the node at the spec's
  place by its model's measured middle and swings it as the player's (the player's
  `Sling` state per actor, `NpcSling`). An NPC's draw and unequip clips still play: its
  weapon goes between the hand and the sling at their `prn:` keys. The log names each NPC
  the first time its weapon hangs in the sling ("npc weapon: … carries its weapon in a
  code mod's sling from the chest") [design: HazelHS 2026-12-13, "when the sling options is
  enabled, it should be enabled for all character and NPCs as well as the player"].
- **The motion overhaul** hangs it from the chest, the weapon's middle 11 units left of,
  8 in front of and 15 below `Bip01 Spine2`, at the lower ribs: a rough rifle sling (1 in
  front was a hand's width too far back [observed: HazelHS, 2026-12-11]), each weapon a
  tenth of its length behind its middle (`holster_pivot` 10). The hip, tried first, looked
  wrong [observed: HazelHS, 2026-12-10, "just bellow the left shoulder on the lower part of
  where the ribs are"]; 8 below was a hand's width too high [observed: HazelHS,
  2026-12-11]. The mod's smoke `codemod-motion-overhaul-sling` (on the fork, 2026-12-11).
- **Checked.** Unit tests `a_holster_spec_is_kept_within_bounds_and_its_axes_made_square`,
  `a_holster_spec_holds_only_on_a_held_player_movement_claim`,
  `the_slung_weapon_hangs_at_its_place_with_its_barrel_along_the_spec` and
  `the_sling_swings_back_as_the_body_speeds_forward_and_settles`. Not yet played.


## 31. The first-person view: a dip and a roll (2026-12-12)

- **`motion-out.view`.** A mod whose `mod-displacement` claim moves the player may give,
  each frame, an offset of the first-person view: `drop` game units lower (0 to 60) and
  `roll` radians about the line of sight (within ±0.5, positive to the right). The mod
  eases it itself; none (or a frame without it) is the view as the game places it. Out
  of range values are clamped, a value that is not a number drops the offset
  (`MotionOut::view_offset`). Other actors, a stunned player and the third-person view
  ignore it. [design]
- **Where it acts.** The drop moves the whole first-person arms rig (camera node, arms
  and weapon) lower, as the head bob does, so the arms stay in the view; the roll joins
  Sprint's side sway on the view's rotation (nvforever `player_body`). An idle that drives
  the view, the Pip-Boy and a conversation's close-up have the view to themselves. The
  engine logs "player view: a code mod dips the first-person view" when one starts and
  "the code mod's dip is over" when it ends (`RootMotionOverride::player_view`). [design]
- **Used by** the motion overhaul's first-person slide. Checked: unit tests
  `view_offsets_stay_in_range` and `stunned_actors_are_held_still`; the mod's smoke
  `codemod-motion-overhaul-slide-first-person` [observed 2026-12-12, on the fork].
