//! A cell's bounce light, solved on the GPU with ray queries as nvf-rtgi solves it on the CPU (#3009): the same
//! points, directions, surfaces, lamps and sums. This is NVForever's own solver, home-grown for this engine;
//! nvf-rtgi stays the reference that its results are held against. The device, the queue and the encoder come from
//! outside.
//!
//! ```text
//! let tables = Tables::new(&prepared, &nvf_rtgi::directions(512))?;       // any thread
//! let points = Points::of(&volume, &prepared, &tables)?;                  // any thread
//! let kernel = Arc::new(Kernel::new(&device, Target::Moments)?);          // once a device
//! let room = Arc::new(Room::new(&device, &tables)?);
//! let live = Live::new(&device, kernel, room.clone(), &points, &light, &Config::default())?;
//! room.record_build(&mut encoder);                                        // once
//! live.encode(&mut encoder, batch, None);                                 // batch of 0..live.batches()
//! let probes = probes_of(&read_back(&device, &queue, live.out())?);       // after the submit
//! ```
//!
//! [`Tables`] (the scene), [`PackedLight`] (a state of the light) and [`Points`] (where the light is gathered) are the
//! words the kernel reads, packed on the CPU. What a shader could not compute as the solver does is refused there,
//! with the reason, and stays the CPU solver's. A batch replaces its points whole; nothing is blended over frames.
//! Live updates write the volume's texture itself ([`Target::Texture`], [`Live::texture`]): an entry that keeps its
//! room ([`WgpuWaves::keeping`], [`Kept`]) gives the points, and rounds take them in an order of the caller's
//! ([`Live::set_order`]) in a light that may change between rounds ([`Live::update_light`]); [`live_writes`] says
//! whether a device can.
//! The exterior window ([design], #3009) takes the same path: [`Points::window`] gives points on a world grid in the
//! caller's order, and [`Config::window`] makes `solve_texture` write each point's sky moments (m S0, m S_up) into
//! the alphas of slabs 2 and 3 and judge its validity itself ([`inside_of`]).
//! The pipelines never go through Bevy's cache: they are in no list of pipelines that a later start makes ahead.
//! `examples/rtgi-live-check` holds the kernel against the CPU on scenes made in code.

#![forbid(unsafe_code)]

mod accel;
mod budget;
mod entry;
mod live;
mod tables;

pub use accel::{allowance, fits, live_writes, measure_with, room_charge, scoped, sized, sizes, supported, Asked, BuildSizes, Charge, Measure, Sizer, INSTANCE_BYTES, ROUND, TOP_BYTES, TRIANGLE_BYTES};
pub use budget::{default_ceiling, set_default_ceiling, Budget, Reservation, Usage, DEFAULT_CEILING};
pub use entry::{enter, enter_and_fit, Cause, CpuWaves, Entered, EntryConfig, EntryRoom, Kept, Rate, Refusal, Timings, Waves, WgpuWaves};
pub use live::{Poll, Until};
pub use live::{answers_of, inside_of, meetings_of, probes_of, reach_of, read_back, skipped_of, Answer, Config, Kernel, Live, Meeting, Relight, Room, RoomView, Target, WindowEmission, MOST_RAYS_A_DISPATCH, WGSL};
pub use tables::{PackedLight, Points, Tables, MATERIAL_WORDS};
