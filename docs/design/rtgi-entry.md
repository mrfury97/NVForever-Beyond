# The bounce light on entering a room (#3009)

Slice 7b of [the solver's plan](rtgi-solver.md): a room's bounce light solved on the GPU under the
loading screen, so that the room is lit on its first frame; a room not solved in time is lit later,
faded in ([Late admission](#late-admission)). All of it is home-grown, an engineering
choice, none of it a claim about the original game, which has no bounce light. **Off unless asked
for**: the Graphics row Ray-traced bounce light (`rt-bounce-light`, off in every preset, read at
the start; with it live updates and the Pip-Boy light's full transient lane, and its look from the
Bounce light look row: `engine/nvforever/src/rt_settings.rs`) turns it on, or in a build with the
aids (`engine/nvforever/src/dev_aids.rs`) the developer aid `NVF_PLAY_DEBUG_RTGI_ENTRY=1`, which wins
where it is set; the developer keys (F7, F8) and the debug line exist only with the aids. A refusal
of the device's stage one greys the row for the run. With it off
nothing here runs: no capture, no worker, no thread, no request and no hold, and the loading screen
and the light are as before.

Code: nvforever `rtgi_volume/entry.rs` (the main world), `entry/visit.rs` (the visit's way, plain
values), `entry/device.rs` (the render world); the room from [rtgi-collect](rtgi-collect.md); the
solve from `engine/nvf-rtgi-live` (`enter_and_fit`, its budget); the binding from
[rtgi-volume](rtgi-volume.md).

## The visit

[design] A visit is the cell, the travel count and the game's instance (`Place`): a travel into the
same cell is another visit, and so is a load.

[design, #8339] New Game and seamless swaps have a separate admission path
(`entry::Arrival`). A room loaded behind the main menu waits until New Game. The
intro's opening and a seamless swap (from the swap until the place entered is drawn) can
admit just their destination without holding play for the solve. The opportunity follows
the opening room's first script token and expires `GIVE_UP` (20 s, or its test aid's) after
the last frame that granted it. A new trip or game cannot reuse it. No screen waits for an
arrival, so the hold does not end it while it waits for its room (a previous worker still
busy); the give-up limit from arming and the arrival's window do.
Interior geometry follows the current place slot. The exterior returns to slot A.
The normal device, budget, late-fade and lost-device checks still apply. The scenarios
`rtgi-new-game` and `rtgi-seamless-door` exercise the two routes.

1. **Armed.** On the ordinary path, a visit seen while a start's or a travel's screen is up (never
   a cover's, never the frames that still show the old place), from the first frame its destination
   is loaded (its root there, its streaming settled); under the start's screen (a start or a load)
   not before the scripts are made and a save put back either, so that its game is the one it
   keeps. A travel's screen does
   not wait for scripts, and neither does its visit. The hold and the give-up limit count from there. [observed
   2026-11-26, smoke on the 5070 Ti] Counted from the scripts alone, a start lost about 0.6-0.8 s to
   the screen's picture hold and the cell's load before there was a room to take, and Doc Mitchell's
   house ran out of the limit on some runs. A visit that begins with no such screen up keeps the
   stock light.
2. **The device.** The render world asks once, before anything of a room is read (stage one,
   `admit.rs` `stage_one`), once the lighting hook is known: a hook that failed, no ray queries on the
   device as it was made, the kernels' limits (`nvf_rtgi_live::supported`), the fullest view's layout
   or the texture format refuse it. Refused: nothing is taken, nothing held, one line for the run and
   one for each visit. The two kernels are begun as soon as the device has ray queries, before the
   rest of stage one: [observed 2026-11-26, smoke with three games loading] made cold they took
   2.6 s, and a first visit ran out of its limit waiting for them.

   **The known-crash rule (#8069).** [design: the pull request author's (spooknik's) decision, 14
   Dec 2026, a stopgap; the player's override, 15 Dec 2026; the maintainer's decision on pull
   request #8156, 15 Dec 2026: off by default on these GPUs, with a player's override] After the ray queries (the device's
   features, which make nothing; a device without them is refused as before and the rows say no ray
   tracing) and before the rest of stage one and the kernels, the adapter is asked whether it is
   AMD's (PCI vendor 0x1002), integrated, and driven by AMD's own Windows driver, recognised as a
   Windows build not running under Wine or Proton (`admit.rs` `driver_rule`; no driver name is
   matched). Such an adapter refuses the bounce light and everything that needs it: this entry, the
   exterior window (rtgi_window/render.rs) and the RT effects (rt_shadows/render.rs `prepare`: their
   pipeline, structures and textures are not made) ask the same rule. Nothing is made; one line each
   for the run, `rtgi entry: the device: refused, off on this graphics driver for a known crash (...
   issue #8069); stock light in every interior, nothing taken` (the window's and the RT effects' the
   same way).

   The settings page does not wait for a feature to start: once at the start, as soon as the
   renderer is there, the rule refuses all four ray-traced rows (rt_settings.rs
   `hear_known_crash`, one line), whether or not they are on, so they say `Off on this graphics
   driver (known crash)` from the first start and a row that is off cannot be turned on. A row a
   player stored on keeps its value and stays live with the reason in its note, so it can be
   turned off: the others first, or the bounce light first, which then settles the rows that need
   it (outdoors and lamp shadows off, the look Faithful; `set_bounce`, for any refusal of the
   bounce light), since a row greyed by the shared rule takes no edit. Every other refusal is
   still heard only when its feature starts.

   [observed, 14 Dec 2026, Radeon 780M, AMD Windows driver 26.11.2, three builds including main
   with #7985] With the rows on the device was lost about 20 to 28 s into the Prospector Saloon and
   about 55 s outdoors at Goodsprings; with them off the same runs completed. The run log's adapter
   line gave vendor 4098 (0x1002), `IntegratedGpu`, driver "AMD proprietary driver", Vulkan. The
   lost-room guard ([Refusals](#refusals), #7974) cannot prevent a room's first crash, and the
   outdoor window has no such mark. Linux (Mesa's RADV, the Steam Deck), discrete AMD cards and
   other vendors are admitted as before.

   **The player's override.** [design: the pull request author's (spooknik's) decision, 15 Dec 2026]
   The rule rests on one GPU and one driver, so a player may admit such an adapter anyway, at their
   own risk (the device may be lost, the game may crash): `rt-ignore-known-crash=1` (any switch
   word) under `[Settings]` of NVForever.ini, in every build. A key of the file alone, no row of the
   page: read once before the renderer starts (`rtgi_volume.rs` `known_crash_key_at_start`) and only
   by a run that reads the INI (a `--play` run, or a benchmark with stored settings), as the GPU
   row; never written, off when absent; a value that is no switch word is off, with one warning at
   the start, `ray-traced lighting: [Settings] rt-ignore-known-crash=<value> not understood (1 or
   0); off`. With it the rule answers `Overridden(Key)` and nothing is refused for it: the rows are
   not greyed, and each feature that is admitted says so, apart from the developer aid's line, `rtgi
   entry: the device: the known-crash rule (issue #8069) names this adapter, admitted anyway by the
   player's rt-ignore-known-crash=1 in NVForever.ini, at their own risk (the device may be lost)`
   (the window's and the RT effects' the same way, and once at the start `ray-traced lighting: ...;
   On any other adapter the key changes nothing here (Blend
   meshes into ground has a rule of its own with the same key, #8607, graphics-enhanced.md §3.14). it, the
   rule's rows name it in their note, in place of the row's own description: greyed (off), `Off for
   a known crash on this graphics driver. At your own risk (the game may crash),
   rt-ignore-known-crash=1 under [Settings] in NVForever.ini allows it from the next start.`
   (rt_settings.rs `KNOWN_CRASH_NOTE`); stored on, still live so it can be turned off, `Off on this
   graphics driver (known crash), so this does nothing. At your own risk, rt-ignore-known-crash=1
   under [Settings] in NVForever.ini allows it from the next start.` (`KNOWN_CRASH_ON_NOTE`).

   Developer aid: `NVF_PLAY_DEBUG_RTGI_ADMIT_KNOWN_CRASH=1` admits such an adapter anyway, to study
   the crash (a line says so once the device is then admitted, naming the aid; where both are set
   the aid is named, `Overridden(Aid)`); a build without the aids has only the player's key. The
   developer aids `NVF_PLAY_DEBUG_RTGI_MADE` and `NVF_PLAY_DEBUG_RTGI_FRAME_GPU` do not ask the
   rule: neither traces rays.
3. **Warm.** The empty texture is asked for at once (5b's `RtgiRequest::empty`, revision 1), so the
   pipelines that read a volume are made under the screen while the room is solved.
4. **Taken.** In the first `Last` frame with the destination's root there, its streaming settled and
   nothing of it spawning: one pass of rtgi_collect's capture (`InheritedVisibility`, never
   `ViewVisibility`; everything is drawn unculled under the screen).
5. **Solved.** One worker, of the latest visit only, never waited for in a frame: the navmeshes' floor
   and the files read again and put together (rtgi_collect), the ray scene prepared, then
   `nvf_rtgi_live::enter_and_fit` on clones of the render device and queue, each driver call under the
   read side of the gate pipeline creation holds, the game's poll thread polling, the visit's deadline
   (the give-up limit's, not the hold's: the worker is not stopped when the screen lifts) and the
   512 MiB budget. The two kernels are made once a device, on a thread of their own, in no list
   of pipelines.
6. **Published.** The volume and its fit (full sphere, frozen for the visit) together in one request
   at full share (revision 2), made on the worker: the fit read the volume whole with the reader the
   request would check it with, and only one it accepts comes to constants, so the main thread scans
   nothing; its texture made and filled there too (`RtgiRequest::premade`, under the gate), so the
   extraction binds it as it is and the render thread uploads nothing. Published only for the visit
   still at work, with the clock read just before: within the hold in time, after it late (share 0). The atlas's charge on the budget goes with the request to the render world's texture and
   is let go after the last submission that can use that texture.
7. **Drawn.** The word comes from a draw that was issued: bevy_pbr's `DrawMaterial` ends with a
   command (`NvfRtgiDrawn`, vendored) that runs only once the draw before it went out, and notes the
   volume texture the view bind group it drew with was made with (kept with the group where it is
   made), when the pipeline is one that reads the volume (watched, ready, while the solved request
   waits). A reader queued but skipped (no preprocessing, no mesh data), a view not drawn, or a group
   still made with the warm texture says nothing. The render world also says once a line
   `rtgi entry: <cell> visit <n>: its volume bound in the render world`. That word lets the screen go; its settle (0.25 s, three frames) and
   its other waits still follow.

On travel, a load, the exit or another game the worker is asked to stop, its result dropped and the
request taken away; 5b's extraction takes the old bindings off before the new place is drawn. Every
result and word is matched with the visit it is for: a late one never binds into a later visit and
never lets its screen go.

## The hold and its limit

[design: the user's decision 2026-11-26, as the main session reads it] So that no light changes after
the player has control where it can be helped, the screen waits for the bounce light in two parts:

- **The light, 1.5 s of real time** from arming to the publication (nvf_play `Loading::rtgi_busy`,
  "the bounce light" in its phases line), the hold (entry.rs `LIMIT`). Past it the screen lifts with
  the stock light and the room is admitted late ([Late admission](#late-admission)). The 1.5 s covers
  the bounce light's work only, up to the publication.
- **Its draw**, after the publication, waits as the screen's pipelines do (`Loading::rtgi_drawing`,
  counted as "pipelines"): under their one cap (15 s of pipelines alone), with no cap of its own after
  or beside it. The bounce light's own wait does not start that cap again, and frames that wait for
  the bounce light alone (its solve, between the pipelines' compile and its draw) hold the count: the
  time spent before them, a cap already passed too, stays spent.

When the screen comes down (that cap, its 120 s timeout) before the visit is done, the visit gets the
stock light in the same frame, before anything of a published volume is drawn uncovered; a room still
being solved then goes on late, as at the hold. [design] What the stock light does with the request
turns on whether the screen still covers the visit, not on the phase that got there (visit.rs
`Visit::stocked`, entry.rs `conclude`): while a start's or a travel's screen is up and the visit has
not let it go, the request is taken away (what the view is specialised for again is waited for
there); once the screen is down, having
lifted at the hold or come down first, the view keeps its bindings ([Why the empty texture is bound
first](#late-admission)): a volume published in time and not yet drawn as the screen came down gives
way to an empty texture (revision 3, visit.rs `GAVE_UP`), so its texture and its charge go with no
change of key bits; the warm empty texture stays where it was asked for (share 0, the stock light),
and nothing is added where none was. A removal decided with the screen up (a refusal, the hold
passing, the render world ending the light, in entry.rs `entry`, which runs before the screen looks in
the frame) waits for that look (entry.rs `Entry::removal`, run by the `uncovered` system after
`LoadingFinish`, its commands applied in `Last` before the render world extracts): the screen still
up, the request goes; come down in that very frame (its timeout, or a settle already counting:
after the pipelines' cap took the draw's wait off, the screen may settle while a volume is still
published and not drawn, and the render world may end the light in the frame the settle ends), the
view keeps its bindings as above. A removal is only for the visit it was left for,
and leaving the visit drops it. The request is shared with the exterior window, so the entry
takes away, or replaces with the empty texture, only a request of its own visit's place, looked at
as the command is applied (entry.rs `take_away`, `empty_again`; the window's rule, rtgi_window/driver.rs
`writes`); the window's is never taken away or replaced with the empty texture, while the
entry's own warm and solved requests still go in over it (the window gives way, and its `end`
then removes nothing). [hypothesis] Before this, that case took the request away with
the screen down, so the view lost its bindings in play and the room's pipelines were specialised
again in front of the player; not measured (a log of the pipelines asked after such a screen would
show it). A travel that
replaces one that was settling under the same screen opens 5b's first-bind latch again for its own
destination. Test aids: `NVF_PLAY_DEBUG_RTGI_ENTRY_LIMIT` (seconds) forces the hold,
`NVF_PLAY_DEBUG_RTGI_ENTRY_GIVE_UP` (seconds) the give-up limit,
`NVF_PLAY_DEBUG_RTGI_ENTRY_UNSUPPORTED=1` refuses stage one, and
`NVF_PLAY_DEBUG_RTGI_ENTRY_AGAIN=1` asks for the same travel again, once, as the worker starts on a
visit entered by a travel (a replacement travel mid-solve: the first visit is left, said in a line of
its own, and nothing of it is bound).

**F8** (a developer key with the switch on, free in this build) cycles the modes, at once, logging
`rtgi entry: F8: <mode>`: on (the solved light, the default), bounce only (the linear bounce the
volume adds, the Pip-Boy light's too where the transient lane wrote it, in place of the colour), k
(the part of the ambient taken away, as a grey), off (the stock light). The request's share goes from
1 to 0 for off and its view (the uniform's `light.w`) to 1 or 2 for the two views, with its key,
texture and fit kept, so nothing is solved or bound again and the visit's state is not touched; the
choice holds for the next visit's volume too. With the switch on, a debug line at the top left
(UI text, refreshed four times a second) says the mode, the live room (cell, points, batch size and
batches), live idle or the round on, and with the transient lane its switch (F7), state, lights
taken, batches in the last second and pace, and the gain aid where set. Without the switch the key
does nothing and there is no line.

## Late admission

[design] A room not published within the hold is lit later, faded in, rather than kept on the stock
light for its whole visit. [observed 2026-11-28, smoke on the 5070 Ti] The Lucky 38's casino floor
(0010D512) never made the hold (worker 1462 ms: assembly 591, scene 278, tables and build 180, reach
275, moments 74, then the publication), Vault 21 and a REPCONN room likewise, and with other compiles
on the machine Doc Mitchell's house ran out of it in two runs and the Prospector Saloon in one, of 37 visits.

- **The screen lifts at the hold.** The worker goes on (its deadline is the give-up limit's), the
  screen stops waiting for it in that frame (`Wait::Nothing`) and goes its own way (its settle, its
  pipelines). The warm empty texture (revision 1, asked for on arming) stays bound: share 0, the stock
  light's uniform exactly, so the room looks as without the switch. Line: `... visit <n>: the screen
  lifted at the limit of 1.5 s; the room is still being solved (given up 20 s after arming), the stock
  light meanwhile; <the worker's way so far>`.
- **Why the empty texture is bound first.** A view's first binding of a visit is made only under its
  screen (plan.rs `Latch`): the bindings component (`NvfRtgiVolumeBindings`) puts a bit in the view's
  layout key and in every mesh pipeline key it draws (`MeshPipelineKey::NVF_RTGI_VOLUME`), so giving a
  view the component specialises every pipeline it draws again; under the screen those pipelines are
  waited for, in play the meshes whose new pipeline is not ready yet would not be drawn until it is
  (a pop) and the compiles would land in front of the player. Another texture of the same visit
  changes no key, so it may come at any time. The warm empty texture is that first binding: the late
  volume replaces it (revision 2 after 1, plan.rs `Bind { new }`), as the exterior window's driver
  replaces its own empty texture (`RtgiRequest::window_empty`). Where the empty texture was not bound
  by the time the screen settled, the render world ends the visit's light (`Why::Late`) and the late
  volume is never bound: the stock light, said in a refusal line.
- **Admitted late.** The volume is published as in time, but at share 0 (`Phase::Arriving`); the render
  world binds it, and its first issued draw (the same word as in time, `NvfRtgiDrawn`) starts the fade:
  the request's share, the uniform's `light.z`, goes from 0 to 1 over 1.5 s (entry.rs `FADE`) on a
  smoothstep (`visit::ramp`, no jump as it starts or settles), set once a frame in the main world and
  written by the extraction (112 bytes; nothing made or bound again). Both hooks scale the whole change
  by it: the display hook `light = was + share (light - was)`, the physical hook `mix(stock, ..,
  support share)`; the exterior window's own read takes the share of its own request, outdoors, which
  never meets a room's. F8's modes multiply it (off stays 0). Lines: `... visit <n>: admitted late, N
  ms after the screen lifted; fading in over 1.50 s: <as the in-time line>`, and at the fade's end
  `... visit <n>: faded in after S s (F frames); the bounce light at full share`.
- **Its first draw, within the give-up limit's length of its publication** (visit.rs
  `draw_deadline`; 20 s, the same aid shortens it). In play nothing is made for that draw (the same
  visit's texture changes no key), so one that has not come by then is not coming: the visit is
  refused, `refused, its late volume was not drawn within 20 s of its publication; stock light for
  the visit`, and an empty texture replaces the volume (revision 3, below), so its texture and its
  charge go and the view keeps its bindings. Counted from the publication, not from arming, so that a
  volume published just before the give-up limit has as long as any other.
- **The give-up limit, 20 s from arming** (entry.rs `GIVE_UP`, the aid `NVF_PLAY_DEBUG_RTGI_ENTRY_GIVE_UP`,
  never less than the hold): past it the worker is stopped and the visit refused, `refused, the give-up
  limit of 20 s passed while the room was being solved, after the screen lifted; stock light for the
  visit`. A late refusal (the give-up limit, the fit, the budget, the render world) keeps an empty
  texture bound in play so that the view keeps its bindings (another one, revision 3, where a late
  volume was already published: its draw not come in time; where the render world ended the visit it
  takes the bindings away itself and revision 3 only stands in for the volume), never a removal in
  front of the player; so does any refusal once the screen is down ([The hold and its
  limit](#the-hold-and-its-limit)). The exterior window's solved revisions start at 4, past the
  entry's.
- **Leaving** (a travel, a load, the exit) while late cancels the worker and drops its result as in
  time: its reservations on the budget go as the worker returns, a kept room is given up by the render
  world, the request is taken away with the visit. Every result, word and texture is keyed by the
  visit (cell, travels, game) and the revision: a late volume is never bound into another visit.
- **The budget.** A late solve holds what it holds in time, only longer and with the player in the
  room. Nothing else of the visit draws on the budget before it is bound: live updates take their room
  after the binding (their kept room waits in the render world, `Handoffs`) and the RT effects take
  theirs from the live updates' (`RoomShare`), so the order is the in-time one, entry, then live
  updates, then the effects, and the peak is the entry's own. The exterior window's driver, the other
  user of the run's one budget, has let its scene go as its visit ended at the door.
- **Between the screen lifting and the late binding**, live updates do nothing for the visit (rounds
  are written only for a lit visit; its light was taken with the room and is held against play from
  the first lit frame, so a lamp switched meanwhile lights the room again then); the RT effects have no
  room (`the visibility pass waits`, its lamps lit as without it, ALC drawing their maps); the Pip-Boy
  light's lane likewise. Both start after the late binding as after an in-time one.
- **On the GPU in play.** The late solve's batches go on the render device's queue between frames,
  each its own submission, as live rounds do; the publication's texture is filled on the worker, so
  the render thread uploads nothing for it. [hypothesis] A large room's batches may lengthen some
  frames' GPU time while it is solved: not measured yet.

## Refusals

Each is the stock light for the whole visit and one line with its reason: stage one; the capture's
limits; the room (a file, a texture an alpha test needs, its limits); the scene; the entry's stage
two (the points past 65,536, the budget, a table, the atlas past 32 MiB, a device error); the fit
saying stock; the volume's texture (a side past the device's `max_texture_dimension_3d` or its bytes
past 32 MiB, asked on the worker against the device's limits before it is made, as the bind's
admission asks them, or an error its making and filling left in their error scope); the render
world (the hook, its admission of the texture, a pipeline that failed); the hold, where the room could
not be taken before it; the give-up limit; a late volume's first draw not coming within that limit's
length of its publication; the screen coming down before the room was taken, or before a volume
published in time was drawn under it (the view keeps its bindings, an empty texture in the volume's
place: [The hold and its limit](#the-hold-and-its-limit)). A device lost or out of memory goes the game's own way.

**A room whose bounce light lost the device** (#7974) [design]: a lost device cannot be given back,
and the run ends. While the entry's worker has a room's work on the queue (from the structures'
build until the queue has done the last of it), a loss adds the room's cell, with the build, to
`rtgi-lost-rooms.txt` in the cache folder (`entry/lost.rs`; only a run that keeps a cache folder,
never an unattended one without a home of its own). Each later start of the same build refuses the
entry there before anything is taken: the stock light in that room, one line, every other room as
before. An update reads none of the old lines and tries the room again. The developer aid
`NVF_PLAY_DEBUG_RTGI_LOST_ROOMS=<cells>` marks cells the same way (smoke `rtgi-entry-lost-room`).
The structures' build is also waited for before the first wave in every room, and said in a line
(`the room's structures built: … done … ms after their submission`), so that a loss after that line
was in the waves and one before it in the build.
The room stays noted past the worker's return, however it returns (#8069) [design]: a worker past
the give-up limit stops checking, but the waves it submitted stay on the queue, so the note is handed
to the queue (`on_submitted_work_done`, which wgpu-core runs once the last submission made before it
is done [documented: wgpu-core 30.0.1 `device/life.rs` `add_work_done_closure`]) and let go only
then; a loss in between still marks the room. A loss with a second room's work queued behind the
first marks both. On a Radeon 780M the device was lost about 4 s after the give-up with no
"lost with …'s bounce light on the queue" line [observed, #8069's log]; that the note had gone with the worker is read from the code, not
reproduced [hypothesis].
When a loss is found by a driver call, wgpu-core calls the device-lost callback at once on that
thread and runs no done notice; they run only in a poll of the device (after each submit, and on
gpu_poll.rs's thread every millisecond) for the submissions the fence reads as finished, with no
check for a loss [documented: wgpu-core 30.0.1 `device/resource.rs` `Device::lose`,
`Device::maintain`; `device/life.rs` `triage_submissions`], and Bevy's callback logs the line that
crash.rs turns into the read of the notes. But a removed DX12 device's fence reads `UINT64_MAX`
[documented: Microsoft Learn, `ID3D12Fence::GetCompletedValue`], which wgpu-hal passes on as
finished (`dx12/device.rs` `get_fence_value`), so there the notice can let the room go before the
loss is reported (on Vulkan that is the driver's [hypothesis]); a room let go by the notice
therefore stays noted for 5 s (`GRACE` in `entry/lost.rs`) [design, #8134 review, finding 3]. On a
Radeon 780M one of three starts lost the device with the room's work queued, and the room was
marked [observed, 14 Dec 2026, driver 26.11.2, before the grace].

An admitted room stays noted after its work too, until its volume has been drawn steadily for a
while (#8069) [design]: on a Radeon 780M (AMD driver 26.11.2, Prospector Saloon) the room's work
finished and the room was admitted, then the hang began with the finished volume's first draws:
frames of 5 to 8 s, then "Couldn't get swap chain texture: Timeout" each second, and the driver ended
the device about 20 s later, with no room noted [observed, 14 Dec 2026]. The worker arms a second
note as it hands on its result (while its own is still held, so there is no gap; not for a worker
stopped by then); the entry keeps it until the render world has drawn the visit's volume, each frame
handed to the surface, for 15 s with no two frames more than 2 s apart and at least 30 frames
(`lost::SHOWN_SECS`, `STALL`, `SHOWN`, `lost::Run`; the draws are watched as the first one is), then
lets it go with a line (`its volume drawn in … frames in a row; the lost-room guard let go (… s
steady, …)`). The first form of the rule, 30 frames in a row, was too short [observed, 14 Dec 2026
22:44 UTC, the same machine, Vulkan, default present]: admitted late at 13.02 s, let go at 13.29 s,
the fade-in done at 14.52 s, a slowest frame of 5128.6 ms in the 5 s ending at 20.90 s (the hang began
about 2 to 3 s after admission), the timeouts from 21.9 s, the device lost at 36.13 s, the room not
marked; that driver drew a few hundred good frames first. 15 s is five times that wait. A hang never
lets go: its frames come more than 2 s apart, and each such gap starts the stretch again. Real time,
measured between presented frames only: a slow machine lets go too (10 frames a second: at 15 s). A
pause neither lets go early nor holds for ever: frames that do not draw the room (the world hidden,
the window minimised: no swap chain texture) end the stretch, frames not coming at all leave a gap
over 2 s, and 15 s of steady frames after it let go; a loading screen in between is another visit,
which lets go at once. What ends the stretch besides: on a presenter thread's path (deferred present,
frame generation), where Bevy draws into a stand-in whatever the surface does, any take of an image
that gave none (a timeout, occluded, lost: bevy_render `SWAPCHAIN_WAITS.misses()`), and there a drawn
frame counts only once an image was presented since the last frame. Left, refused, its light ended by
the render world, or a result not published: the note goes at once, so a later loss elsewhere never
marks a room the player left. If the frames stop coming the note stays: that is the point. The
loss's line says which kind held the room (`… bounce light on the queue`, `… admitted and not yet
drawn steadily for 15 s`, or, for a room the queue's done notice let go within the grace above, `…
done on the queue within the last 5 s`). The admitted room's note has no grace: the steady frames are
the sign the room is fine, and a visit left or refused is not the room's any more. The watch's cost
while a room is followed (about 15 s a visit): each frame a few checks of the pipeline cache's size
and waiting list and of three counters, the clock read once, and each watched draw's note (bevy_pbr
`NvfRtgiDrawn`); no lock of the link but where the stretch becomes long enough or the word changes,
no scan of the pipelines but where the cache may have changed; nothing once it is let go or the
request is gone.

## What the player sees

Lit in time: the room as it will stay, from the first frame after the screen. Late: the stock light
after the screen, then the bounce light fading in over 1.5 s once solved (the one change in front of
the player, smoothed). Refused: the stock light, as without the switch, for the whole visit. Without
ray queries: the stock light everywhere. On AMD integrated graphics under Windows (the known-crash
rule, #8069): the stock light everywhere, indoors and out, and the rows say why.

## The line

One line a visit, `rtgi entry: <cell> visit <n>: admitted, bound before the screen lifts: ...`,
`... admitted late, N ms after the screen lifted; fading in over 1.50 s: ...` or
`... refused, <why>; stock light for the visit; ...` (a late visit also says when the screen lifted and
when its fade ended, on lines of their own), with when the room was taken after arming, the
capture's time, the worker's by stage (navmeshes, assembly, scene, kernels, then the entry's tables
and build, reach, moments, pack, fit; a stage still at work said as unfinished, with its time so far,
one that ended as the give-up limit passed said so),
the publication and the word after arming, and how long the screen was held for it.

## Afterwards

Lamps switched, moved or recoloured light the room again in play: [rtgi-live](rtgi-live.md), on
with this switch (`NVF_PLAY_DEBUG_RTGI_LIVE=0` for the entry alone).

## The hold, measured

[observed 2026-11-28, 37 visits in the smoke runs fork-notes/rtgi/integration/smoke2 and smoke3, the
5070 Ti, some with other compiles on the machine] Publication after arming, of the 31 admitted: 413 ms
at the least, 513 the median, 617 at three quarters, 803 at nine tenths, 1,463 the most (the Lake Mead
cave); 6 ran out (the casino floor, two of Doc Mitchell's house and one of the saloon under load, and
the forced hold twice). The screen's whole wait for the bounce light (the hold and the draw after it) was
0.44 s at the least, 0.94 the median, 3.8 the most: the draw after the publication, counted with the
pipelines, took 21 ms to 3.3 s and is no part of the hold. A hold of 1.0 s would have sent 2 of the 31
late for at most 0.5 s less screen in those two alone; the hold stays 1.5 s.

## Not yet

The settings row; doors and moved objects changing the light afterwards; the entry's time brought down (the
flood's segment tests on the GPU, one build of the scene and tables, starting while the cell loads),
measured on slower ray-query hardware and AMD.
