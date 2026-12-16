//! Materials follow a texture reloaded in place ([`super::TextureCache::reload_at`]).
//!
//! A reload replaces the `Image` under the same handle, so the render world makes the image a
//! new texture and view (its size and levels differ). Bevy's bindless material slabs keep
//! their own clone of every texture view a material bound when it was prepared, and nothing
//! makes them take the new one: the materials would go on drawing the old texture (and keep
//! it alive) until each is prepared again. So the render world watches each reloaded image
//! and, once its `GpuImage` shows another view, puts the new view into every slab slot that
//! held the old one (`MaterialBindGroupAllocators::replace_texture_view`, a vendored change,
//! engine/vendor/README.md), before the slabs' bind groups are made that frame.
//!
//! The main world tells the render world through [`TextureViewSwaps`], one shared value in
//! both worlds (as bc5_field.rs shares its frame count): the cache asks to watch an image the
//! moment its reload is asked for, and the render world's extraction notes the view the
//! image's `GpuImage` has then, before the new image can be extracted (a reload is read on
//! another thread and put in at the earliest in the next frame's `PreUpdate`, whose
//! extraction comes after this one). Each watch counts one reload whose view is still to be
//! seen; a watched image is followed at every view change and dropped once every reload asked
//! for it has been seen (or failed), or when it leaves the render world. An image whose first
//! upload still waits (no `GpuImage` yet) stays watched: its first view is noted without a
//! swap, and the reload's view after it is followed. Non-bindless materials are not followed
//! (their bind groups are made whole when they are prepared), so streaming stays off without
//! bindless (nvforever `texture_streaming.rs`).
//!
//! Nothing happens unless a reload is asked for: the two render-world systems return at once
//! while nothing is watched.

use bevy::prelude::*;
use bevy::render::material_bind_groups::{prepare_material_bind_groups, MaterialBindGroupAllocators};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::TextureViewId;
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderSystems};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// What the main world asks of the render world's follower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Note the image's view now and follow it when it changes.
    Watch(AssetId<Image>),
    /// Stop following the image (its reload failed).
    Unwatch(AssetId<Image>),
}

#[derive(Default)]
struct Shared {
    asks: Mutex<Vec<Ask>>,
    /// Material slots that took a new view since the last [`TextureViewSwaps::take_slots_changed`].
    slots_changed: AtomicUsize,
}

/// The link between the texture cache and the render world's follower: one value shared by
/// both worlds (the cache holds it; [`TextureViewSwapPlugin`] puts a clone in the render
/// world).
#[derive(Resource, Clone, Default)]
pub struct TextureViewSwaps(Arc<Shared>);

impl TextureViewSwaps {
    /// Follow the image's view from now on (the cache, as a reload is asked for).
    pub fn watch(&self, id: AssetId<Image>) {
        self.asks().push(Ask::Watch(id));
    }

    /// Stop following the image (the cache, as a reload fails).
    pub fn unwatch(&self, id: AssetId<Image>) {
        self.asks().push(Ask::Unwatch(id));
    }

    /// The material slots that took a new view since the last call.
    pub fn take_slots_changed(&self) -> usize {
        self.0.slots_changed.swap(0, Ordering::Relaxed)
    }

    fn asks(&self) -> std::sync::MutexGuard<'_, Vec<Ask>> {
        self.0.asks.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The asks since the last call, in order.
    pub(super) fn take_asks(&self) -> Vec<Ask> {
        std::mem::take(&mut *self.asks())
    }
}

/// One watched image: the view its `GpuImage` had when last seen (none while its first upload
/// waits), and the reloads asked for it whose new view has not been seen yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Watch {
    seen: Option<TextureViewId>,
    pending: u32,
}

/// The render world's watched images.
#[derive(Resource, Default, Debug)]
struct Watched(HashMap<AssetId<Image>, Watch>);

impl Watched {
    /// Take the main world's asks. A first watch notes the image's view from `view_of` (its
    /// `GpuImage` now), or none while its first upload waits (the byte limiter may defer it):
    /// the image stays watched either way. Each watch counts one reload to see; an unwatch
    /// (a failed reload) takes one back, and the image is dropped when none is left.
    fn take(&mut self, asks: Vec<Ask>, view_of: impl Fn(AssetId<Image>) -> Option<TextureViewId>) {
        for ask in asks {
            match ask {
                Ask::Watch(id) => {
                    let watch = self.0.entry(id).or_insert_with(|| Watch { seen: view_of(id), pending: 0 });
                    watch.pending += 1;
                }
                Ask::Unwatch(id) => {
                    if let Some(watch) = self.0.get_mut(&id) {
                        watch.pending = watch.pending.saturating_sub(1);
                        if watch.pending == 0 {
                            self.0.remove(&id);
                        }
                    }
                }
            }
        }
    }

    /// The watched images whose view changed, each with the view materials may still hold.
    /// A change counts one asked reload as seen, and the image is dropped once every asked
    /// reload has been seen; a second reload asked while the first one's upload waits keeps
    /// it watched for the second view. An image's first view (none before) is noted without
    /// a swap: no material could hold a view of it before. An image that had a view and has
    /// none now is gone from the render world and is dropped.
    fn changed(&mut self, view_of: impl Fn(AssetId<Image>) -> Option<TextureViewId>) -> Vec<(AssetId<Image>, TextureViewId)> {
        let mut changed = Vec::new();
        self.0.retain(|&id, watch| match (view_of(id), watch.seen) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some(view), Some(old)) if view == old => true,
            (Some(view), None) => {
                watch.seen = Some(view);
                true
            }
            (Some(view), Some(old)) => {
                changed.push((id, old));
                watch.seen = Some(view);
                watch.pending = watch.pending.saturating_sub(1);
                watch.pending > 0
            }
        });
        changed
    }
}

/// Adds the follower (module notes). The texture cache must be in the app first (it holds the
/// link: `ArchivePlugin` adds both).
pub struct TextureViewSwapPlugin;

impl Plugin for TextureViewSwapPlugin {
    fn build(&self, app: &mut App) {
        let link = app.world().get_resource::<super::TextureCache>().map(|c| c.view_swaps.clone()).unwrap_or_default();
        app.add_systems(PreUpdate, finish_reloads);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .insert_resource(link)
                .init_resource::<Watched>()
                .add_systems(ExtractSchedule, take_asks)
                .add_systems(Render, follow_views.in_set(RenderSystems::PrepareBindGroups).before(prepare_material_bind_groups));
        }
    }
}

/// Main world: put in the reloaded images once they are read
/// ([`super::TextureCache::finish_reloads`]). Touches nothing while no reload is pending.
fn finish_reloads(cache: Option<ResMut<super::TextureCache>>, images: Option<ResMut<Assets<Image>>>) {
    let (Some(mut cache), Some(mut images)) = (cache, images) else { return };
    if !cache.reloading() {
        return;
    }
    cache.finish_reloads(&mut images);
}

/// Render world, at extraction: take the asks and note each watched image's view as its
/// `GpuImage` has it now, before this extraction's images are prepared.
fn take_asks(link: Res<TextureViewSwaps>, mut watched: ResMut<Watched>, gpu: Option<Res<RenderAssets<GpuImage>>>) {
    let asks = link.take_asks();
    if asks.is_empty() {
        return;
    }
    watched.take(asks, |id| gpu.as_deref().and_then(|g| g.get(id)).map(|g| g.texture_view.id()));
}

/// Render world, before the material slabs' bind groups are made: point every bindless
/// material at a watched image's new view.
fn follow_views(
    link: Res<TextureViewSwaps>,
    mut watched: ResMut<Watched>,
    gpu: Option<Res<RenderAssets<GpuImage>>>,
    allocators: Option<ResMut<MaterialBindGroupAllocators>>,
) {
    if watched.0.is_empty() {
        return;
    }
    let Some(gpu) = gpu.as_deref() else { return };
    let changed = watched.changed(|id| gpu.get(id).map(|g| g.texture_view.id()));
    let Some(mut allocators) = allocators else { return };
    for (id, old) in changed {
        let Some(new) = gpu.get(id) else { continue };
        let slots = allocators.replace_texture_view(old, &new.texture_view);
        debug!("texture view swap: {slots} material slots took the new view of {id:?}");
        link.0.slots_changed.fetch_add(slots, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (AssetId<Image>, AssetId<Image>) {
        let images = Assets::<Image>::default();
        (images.reserve_handle().id(), images.reserve_handle().id())
    }

    /// A watched image is noted with its view then, followed when the view changes, and
    /// dropped once its one asked reload is seen; unwatched or gone is not followed.
    #[test]
    fn a_watched_image_is_followed_once_when_its_view_changes() {
        let a = ids().0;
        let (old, new, other) = (TextureViewId::new(), TextureViewId::new(), TextureViewId::new());
        let link = TextureViewSwaps::default();
        link.watch(a);
        let mut watched = Watched::default();
        watched.take(link.take_asks(), |_| Some(old));
        assert_eq!(watched.0.len(), 1);
        assert!(link.take_asks().is_empty(), "the asks are taken once");

        // Unchanged: still watched.
        assert!(watched.changed(|_| Some(old)).is_empty());
        assert_eq!(watched.0.len(), 1);
        // Changed: followed with the old view, then dropped.
        assert_eq!(watched.changed(|_| Some(new)), vec![(a, old)]);
        assert!(watched.0.is_empty());

        // Watched again (the way back), then unwatched (a failed reload): nothing follows.
        link.watch(a);
        link.unwatch(a);
        watched.take(link.take_asks(), |_| Some(new));
        assert!(watched.changed(|_| Some(other)).is_empty());

        // Gone from the render world: dropped without following.
        link.watch(a);
        watched.take(link.take_asks(), |_| Some(new));
        assert!(watched.changed(|_| None).is_empty());
        assert!(watched.0.is_empty());
    }

    /// A reload asked while the image's first upload still waits (no `GpuImage`): the image
    /// stays watched, its first view is noted without a swap, and the reload's view after it
    /// is followed.
    #[test]
    fn a_reload_asked_before_the_first_upload_is_followed() {
        let (a, b) = ids();
        let (first, reloaded) = (TextureViewId::new(), TextureViewId::new());
        let link = TextureViewSwaps::default();
        link.watch(a);
        let mut watched = Watched::default();
        watched.take(link.take_asks(), |_| None);
        assert_eq!(watched.0.len(), 1, "kept while the first upload waits");

        // Still waiting, then the first upload: noted, nothing to swap.
        assert!(watched.changed(|_| None).is_empty());
        assert!(watched.changed(|id| (id == a).then_some(first)).is_empty());
        assert_eq!(watched.0.len(), 1);
        // The reload's upload: followed from the first view, then dropped.
        assert_eq!(watched.changed(|id| (id == a).then_some(reloaded)), vec![(a, first)]);
        assert!(watched.0.is_empty());

        // An image never watched is never followed.
        assert!(watched.changed(|id| (id == b).then_some(first)).is_empty());
    }

    /// A second reload asked while the first one's upload still waits: the image is followed
    /// at the first reload's view and kept for the second's.
    #[test]
    fn a_second_reload_while_the_first_upload_waits_is_followed() {
        let a = ids().0;
        let (v2, v1, v0) = (TextureViewId::new(), TextureViewId::new(), TextureViewId::new());
        let link = TextureViewSwaps::default();
        let mut watched = Watched::default();
        link.watch(a);
        watched.take(link.take_asks(), |_| Some(v2));
        // The first upload waits; the second reload is asked.
        assert!(watched.changed(|_| Some(v2)).is_empty());
        link.watch(a);
        watched.take(link.take_asks(), |_| Some(v2));
        assert_eq!(watched.0[&a], Watch { seen: Some(v2), pending: 2 });

        assert_eq!(watched.changed(|_| Some(v1)), vec![(a, v2)]);
        assert_eq!(watched.0.len(), 1, "kept for the second reload");
        assert_eq!(watched.changed(|_| Some(v0)), vec![(a, v1)]);
        assert!(watched.0.is_empty());
    }

    /// A failed reload takes its watch back; another still asked keeps the image watched.
    #[test]
    fn a_failed_reload_takes_back_only_its_own_watch() {
        let a = ids().0;
        let (old, new) = (TextureViewId::new(), TextureViewId::new());
        let link = TextureViewSwaps::default();
        let mut watched = Watched::default();
        link.watch(a);
        link.watch(a);
        link.unwatch(a);
        watched.take(link.take_asks(), |_| Some(old));
        assert_eq!(watched.0[&a].pending, 1);
        assert_eq!(watched.changed(|_| Some(new)), vec![(a, old)]);
        assert!(watched.0.is_empty());
    }

    #[test]
    fn the_slot_count_is_taken_once() {
        let link = TextureViewSwaps::default();
        let render_side = link.clone();
        render_side.0.slots_changed.fetch_add(7, Ordering::Relaxed);
        assert_eq!(link.take_slots_changed(), 7);
        assert_eq!(link.take_slots_changed(), 0);
    }
}
