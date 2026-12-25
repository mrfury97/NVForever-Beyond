# The bounce light's live updates (#3009)

Slice 8a of [the solver's plan](rtgi-solver.md), after [the entry](rtgi-entry.md): once a room is
lit on its first frame, a lamp switched, moved or recoloured lights it again on the GPU, written
into the volume's texture in place. All of it is home-grown, an engineering choice, none of it a
claim about the original game, which has no bounce light. Doors and moved objects (8b) are not here
yet.

**Off unless asked for**: on with the entry's developer aid (`NVF_PLAY_DEBUG_RTGI_ENTRY=1`, a build
with the aids); `NVF_PLAY_DEBUG_RTGI_LIVE=0` leaves the entry's light alone, for comparison. With
the entry off nothing here exists; with `LIVE=0` nothing is kept, watched, made or written after the
entry, and its kernel is never made.

Code: nvforever `rtgi_volume/entry/live.rs` (the main world), `live/watch.rs` (what starts a round,
plain values), `live/rounds.rs`, `live/render.rs` (the render world), `live/check.rs` (the test
aid's check); the light read by rtgi_collect `capture.rs` `Lighting`, the same as the entry's;
`nvf_rtgi_live`'s `Kept`, `Live::texture`, `Live::update_light`, `Live::set_order`.

## The device

[design] Asked apart from stage one (entry/device.rs `live_writes`): the adapter's features of
`Rgba16Float` (a write-only storage texture, its usages) and a storage texture in a stage. A refusal
takes the live updates away alone, in one line; the entry's light is as before. Their kernel
(`solve_texture`) is made once a device, on a thread of its own, after the entry's two (a cold build
took 1.2-2.6 s [observed 2026-11-26]): live updates wait for it, an entry never does.

## The room, kept and handed on

With live updates admitted the entry keeps its room (`WgpuWaves::keeping`): the structures and
tables on the device, the primitives, the entry's light and the points with their nearby
triangles, laid out in the volume, with their reservations on the entry's 512 MiB budget. It is
handed to the render world alone and owned there; dropped (a result that came late, a fit that said
stock, a travel, a refusal, a normal exit) it is given up through `Kept::retire`, under the device's
gate, its reservations once the work submitted so far is done. The exit that hands the process over
(DLSS's, dlss/mod.rs) skips the render world's teardown: what it holds then goes with the process.
A travel lets the old room go in the frame its request goes, so the next room's entry is not refused
for it.

The request of a kept room is made with the usages the kernel needs (`TEXTURE_BINDING | COPY_DST |
STORAGE_BINDING | COPY_SRC`, one level), its bytes uploaded once; 5b's holder keeps the texture with
its view. The empty texture and a room not kept keep their usages. The points are made beside the
texture as soon as both and the kernel are there: the room goes to a worker of the entry's kind,
which makes their words outside the device's gate and the buffers and their bind group under it,
and comes back; the render thread takes them on (its time is in the `ready` line). The worker's view
of the texture carries the texture's allowance; a result the room was let go before taking retires
its own allowances once the work submitted so far is done, and gives the room up. Their bytes and
the upload's staging (written mapped at creation) are admitted on the budget first, the staging's
let go once the first submit after it is done, and all of it so on a failure. Another light's
buffers, and other batches', are admitted the same way, their staging let go once uploaded; so too
the writes the queue stages (a light written in place, a round's order, the check's seed), held to
their submit (an order the budget refuses keeps the last one).

## The light

[design] Read every frame in `Last` while rounds may be written (the visit lit, the screen down, F8
on), at most 4,096 lamps: the same lamps, directionals and ambient as the entry's capture, by the
same rules (the world camera's layers and exposure, inherited visibility, display values, a
flickering lamp at its mean, transient lights left out, a lamp under another cell left out), each
lamp with its entity. It is held against the last light accepted, the entry's at first, taken in
the frame of its capture; nothing reads a component's change mark (the lamps' intensity is written
every frame, emittance colours every game minute).

What starts a round:

- a lamp or directional that comes or goes (despawned, hidden, another layer), or goes dark or
  bright: at once; a lamp that keeps flipping dark and bright (a light its model's loop drives) is
  taken twice within half a second at the most, then waits out the half second (#8342, [design]: a
  switch off and back on is still both taken at once);
- a change of a lamp's colour, brightness, range, place or cone, or of the ambient or a directional,
  by more than a thousandth (of the brightest channel, of the range, of a unit direction) against
  the light accepted, once it has held three frames: what creeps counts once it has crept that far;
- a lamp that keeps moving is held at its accepted place until it has rested 0.4 s;
- the factor a region's weather puts on a lamp it drives (emittance.rs `weather_factor`, the one
  its last update actually put on the lamp; the entry's lamps as captured) is taken once a game hour and after a wait or a time jump (more than a
  quarter hour in a frame) [the user's decision A, assumed]; the lamp's own colour, power and
  visibility and the exposure count at once, so a switch or a recolour of such a lamp is seen. A
  lamp driven by a light-backed source (a light's colour times its fade) is taken as it is, every
  frame: a script's edit of that source is a change like any other;
- each lamp's (the ambient's, each directional's) same new numbers must hold three frames, and two
  lights accepted for their numbers are half a second apart at the least: a colour that keeps
  cycling is no light a frame, and holds back no other lamp's lasting change.

Not here: the windows. Emittance also sets the base colour of unlit window material copies, a
solver input; it is the room's geometry and its materials, which live updates do not read again
until 8b (doors, moved objects, materials). Until then a window keeps the light of the entry's
hour for the visit.

What never does: a flicker or pulse, the camera moving, a light that follows the player or lives a
moment (the Pip-Boy's, a shot's, photo mode's, the arms' shade, a script's on an actor), the clock's
minutes, F8.

An accepted light is packed off the frame (a task) and handed to the render world with its
revision, rising from 1 (0 is the entry's). A task at work is never dropped for a newer light: the
latest one accepted meanwhile is packed next.

## Rounds

[design] One system in the render graph's `Begin`, before the cameras, for the visit whose solved,
live texture is bound, still held and lit: between rounds the latest light goes into the light's
buffer (new buffers where it needs another batch size or more room, admitted on the budget first;
a light refused, by the budget or the device, is tried again every 60 frames, so a switch is not
left stale);
a round takes that one light and every point the entry reached, once, the nearest to the camera at
its start first (the order frozen to its last batch, made again only when the camera moved 64
units); a light accepted meanwhile waits for the next round, which takes the latest. A point is
replaced whole; the kernel's guard skips (and counts) one that is no number or past a half float.
The fit's constants, the spacing and the support stay the entry's for the visit, also when every
lamp is dark. A settled room records nothing and sends nothing.

The budget: 1 ms of the GPU a real frame, one batch at the least and eight at the most, each batch
within `nvf_rtgi_live`'s dispatch caps; a batch's time is the device's timestamps where it has
them (the first pass of a frame writes the beginning, the last the end), else estimated from its
rays and the most lamps a hit may reach. A workload that changes (a room, a light with another
most lamps a hit, another batch size) is measured again and runs a batch a frame until it is.
Where one batch alone takes more than half as much again as the budget (a slow device), the next
round's batches have half as many points as a batch has after the dispatch caps, down to 32; tried
before a round that is due, and after a refusal again only 60 frames on. Doc Mitchell's house takes
three frames a round; the large cave takes about a hundred, so a switch there waits up to that long
for its round [accepted, SLICE8-DESIGN review]. Generated frames (DLSS Frame Generation) do not run
the render graph and schedule no batches.

**F8** cycles the solved light, its bounce and k views, and the stock light on the same texture
(rtgi-entry.md). In the views the rounds go on; while it is off the rounds pause (nothing of the volume is shown) and the light is not read; on its return the
light is read again and a change starts the next round.

## The check (test aid)

`NVF_PLAY_DEBUG_RTGI_LIVE_CHECK=1`: after each round the texture is copied out (rows padded) with
the kernel's skip words and read back without waiting; a thread holds it against the entry's
volume: every point written whole (no skip, no stray texel, the fixed channels exact, all values
numbers), and a round in the entry's light gives the entry's volume within the half floats' gates
(1 % at the 95th percentile, 5 % at most, of the room's mean luminance). Before a checked round
the kernel's words are set to a mark it never writes, so a point the round left out shows. One
line a round, `PASS`, `FAIL` or `INCOMPLETE` (the room let go first, a copy not mapped, a readback
still on its way as the round began).

`NVF_PLAY_DEBUG_RTGI_LIVE_LAMP=<off>[:<on>]`: the lamp nearest the camera is put out of sight that
many seconds after the visit is shown lit, and back at the second time; once a run, in the first
visit shown lit. `NVF_PLAY_DEBUG_RTGI_LIVE_PACE=<seconds>`: a batch every that many seconds at the
most, a round made to last; `NVF_PLAY_DEBUG_RTGI_LIVE_TRAVEL=<cell>`: once, the console's `coc
<cell>` travel, sent as soon as a round has recorded its first batch and is unfinished (a travel in
a round).
`NVF_PLAY_DEBUG_RTGI_LIVE_LINES=1`: the lines of each batch and each light of the Pip-Boy light's
episodes (8L's transient lane: the batch lines, its first batch, ring and sweep done, a light
during the sweep, the main world's acceptance of a turned, moved, rested or re-powered Pip-Boy
light) said; without it they are not, and the window line counts what they stand for (a line
costs the render thread about half a millisecond [observed: VM 4080 SUPER, 2026-11-27]).

## The lines

`rtgi live: <cell> visit <n>: ready ...` (the points made), `... light <r> accepted in frame <f>:
<why>, <lamps> lamps`, one line a round (`round <k>: light <r>, <points> points in <batches>
batches over <frames> frames, <ms> from its first batch to its last, GPU <ms> a batch measured or
estimated; <frames> frames after the light was accepted`), with `round <k> begins` at its first
batch, `... the last 20 s: <n> batches, <k> rounds, <l> lights taken, <r> rings done, <s> sweeps done,
<p> frames paced` every 20 s, `... let go after <k> rounds`, and at
the exit `rtgi live: in this run ...; quiet for the last <s> s` (since the last batch, or since the
first room's points were made).

## Not yet

Doors and moved objects (8b), launchers and the play-build aids (8c), the settings row; measured
cost against entry-only on the 5070 Ti and slower ray-query hardware.
