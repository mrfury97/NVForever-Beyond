//! What the window's two worlds and its worker share [design] (#3009 exterior S4): the device's
//! answer and handles, the kernel, the visit the main world drives, the current scene's room on the
//! device and the points the render world is to take on.

use super::schedule::Place as Point;
use crate::rtgi_volume::Place;
use bevy::prelude::*;
use bevy::render::render_resource::RENDER_DEVICE_API_GATE;
use nvf_rtgi::{Directional, V3};
use nvf_rtgi_live::{Kernel, PackedLight, Points, Reservation, Room};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLockReadGuard, Weak};

/// The read side of the gate that pipeline creation and the poll thread hold, around each driver
/// call off the render thread (as the entry's, entry/device.rs).
pub(super) fn gate() -> RwLockReadGuard<'static, ()> {
    RENDER_DEVICE_API_GATE.read().unwrap_or_else(PoisonError::into_inner)
}

/// The device's handles, for the worker.
#[derive(Clone)]
pub(super) struct Gpu {
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
}

/// A scene's room on the device, its light (the lamps of the window's cells, and the ambient and
/// the directionals as they were at the take: the render world takes those again as they move,
/// [`SkyLight`]) and its allowances (the structures and the tables), shared by whoever traces it.
/// The last holder lets it go: its driver objects under the gate, its allowances once the work
/// submitted so far is done.
pub(super) struct SceneRoom {
    pub(super) gen: u64,
    room: Option<Arc<Room>>,
    pub(super) light: Arc<LampLight>,
    held: Option<Arc<[Reservation; 2]>>,
    queue: wgpu::Queue,
}

impl SceneRoom {
    pub(super) fn new(room: Room, light: LampLight, held: Arc<[Reservation; 2]>, queue: wgpu::Queue) -> SceneRoom {
        SceneRoom { gen: light.gen, room: Some(Arc::new(room)), light: Arc::new(light), held: Some(held), queue }
    }

    pub(super) fn room(&self) -> &Arc<Room> {
        self.room.as_ref().expect("held up to its drop")
    }

    /// Alive until every allowance of the room is let go (the GPU done with it too).
    pub(super) fn released(&self) -> Weak<[Reservation; 2]> {
        Arc::downgrade(self.held.as_ref().expect("held up to its drop"))
    }
}

impl Drop for SceneRoom {
    fn drop(&mut self) {
        let _gate = gate();
        if let Some(held) = self.held.take() {
            self.queue.on_submitted_work_done(move || drop(held));
        }
        drop(self.room.take());
    }
}

pub(super) type SceneGpu = Arc<SceneRoom>;

/// A packed fixture grid for one scene's coordinate frame. Revision zero is the scene's capture.
pub(super) struct LampLight {
    pub(super) gen: u64,
    pub(super) revision: u64,
    pub(super) packed: PackedLight,
    pub(super) display_sum: f32,
}

impl LampLight {
    pub(super) fn matches(&self, gen: u64, revision: u64) -> bool {
        self.gen == gen && self.revision == revision
    }
}

/// The exterior's ambient and directionals as the main world last read them (`Lighting::sky`,
/// display values: what the display loop draws), numbered: a number the render world has not
/// lit the window's kernel with yet is taken (the exterior window's sun, #3009) [design].
#[derive(Clone, Debug)]
pub(super) struct SkyLight {
    pub(super) number: u64,
    pub(super) ambient: V3,
    pub(super) directionals: Vec<Directional>,
}

/// The points of a window from `low` in a scene, for the render world to take on once the texture of
/// `revision` is bound (the same texture as before, or a new one the main world just asked for).
pub(super) struct Install {
    pub(super) place: Place,
    pub(super) revision: u64,
    pub(super) low: Point,
    pub(super) points: Points,
    pub(super) scene: SceneGpu,
}

/// What the worlds share.
#[derive(Default)]
pub(super) struct Shared {
    /// The device's answer (render world): none until asked.
    pub(super) capability: Option<Result<(), String>>,
    pub(super) gpu: Option<Gpu>,
    /// The window's kernel (`Target::Texture`), made on a thread of its own; none meanwhile.
    pub(super) kernel: Option<Result<Arc<Kernel>, String>>,
    pub(super) kernel_asked: bool,
    /// The visit whose light the render world ended (plan.rs: the stock light to its end).
    pub(super) ended: Option<Place>,
    /// The exterior visit the main world drives; none: everything let go.
    pub(super) visit: Option<Place>,
    /// The camera, in Bevy's world, as the main world last saw it.
    pub(super) eye: Option<Vec3>,
    /// The current scene's room, for the points of each window of it.
    pub(super) scene: Option<SceneGpu>,
    /// Rooms of scenes older than this are let go by the render world (a new one is built).
    pub(super) retire_below: u64,
    /// The points the render world takes on next.
    pub(super) install: Option<Install>,
    /// The exterior's light as last read; none until it is.
    pub(super) sky: Option<SkyLight>,
    /// The latest packed fixture change. The render world checks the scene generation before use.
    pub(super) lamps: Option<Arc<LampLight>>,
    pub(super) emission: Option<(u64, Arc<nvf_rtgi_live::WindowEmission>)>,
}

#[derive(Resource, Clone, Default)]
pub(super) struct Link(pub(super) Arc<Mutex<Shared>>);

impl Link {
    pub(super) fn lock(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
