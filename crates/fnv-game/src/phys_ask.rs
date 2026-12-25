//! JIP's physics questions about a reference no script asked about before
//! (`crate::nvse_jip13`): the engine, which holds the physics world, lends an answerer for
//! the length of a script tick ([`with_phys`]), as it lends its ray caster (`crate::ray`)
//! and its navmesh answerer (`crate::nav_ask`). The first question about a reference is
//! then answered from the physics as it is, where it used to read nothing and the real
//! value only from the next frame, a frame the reference's load could push back on a slow
//! machine (#7900). Without an answerer (headless) the view follows from the next frame
//! the engine tells it, as before.

use crate::ext_state::nvse_jip13::PhysView;
use fnv_sim::FormId;
use std::cell::Cell;

/// What the engine answers.
pub trait PhysAsk {
    /// `r`'s physics now, as the engine tells it each frame (`Game::set_phys_view`);
    /// `None` when it is not in the physics world.
    fn view(&self, r: FormId) -> Option<PhysView>;

    /// `r`'s character velocity now (game units per second, world axes, a pending
    /// `SetActorVelocity` override laid over it); `None` when `r` has no character in the
    /// physics world (#8370).
    fn velocity(&self, _r: FormId) -> Option<[f32; 3]> {
        None
    }
}

thread_local! {
    static PHYS: Cell<Option<*const (dyn PhysAsk + 'static)>> = const { Cell::new(None) };
}

/// Run `body` with `phys` answering on this thread.
pub fn with_phys<R>(phys: &dyn PhysAsk, body: impl FnOnce() -> R) -> R {
    // SAFETY: the pointer is only read by `ask` while `body` runs on this thread (or on a
    // thread a nested script run moved to while this one waits, `Game::nested`), and
    // `lend` takes it back out when `body` returns or unwinds, so it never outlives the
    // borrow of `phys`.
    let p = unsafe { std::mem::transmute::<*const (dyn PhysAsk + '_), *const (dyn PhysAsk + 'static)>(phys as *const dyn PhysAsk) };
    unsafe { lend(Some(p), body) }
}

/// The answerer lent on this thread now, to carry to the thread a nested script run
/// moves to (`Game::nested`).
pub(crate) fn lent() -> Option<*const (dyn PhysAsk + 'static)> {
    PHYS.with(|c| c.get())
}

/// Run `body` with `p` (from [`lent`] or [`with_phys`]) answering on this thread, the one
/// before put back when it returns or unwinds.
///
/// # Safety
/// The answerer `p` points to must stay alive, and be used by no other thread, while
/// `body` runs.
pub(crate) unsafe fn lend<R>(p: Option<*const (dyn PhysAsk + 'static)>, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<*const (dyn PhysAsk + 'static)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PHYS.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(PHYS.with(|c| c.replace(p)));
    body()
}

/// The lent answerer's view of `r`: `None` without an answerer, `Some(None)` when it
/// says `r` is not in the physics world.
pub fn view(r: FormId) -> Option<Option<PhysView>> {
    PHYS.with(|c| c.get()).map(|p| {
        // SAFETY: set by `with_phys`, whose borrow is live while the pointer is set.
        let a = unsafe { &*p };
        a.view(r)
    })
}

/// The lent answerer's character velocity of `r`: `None` without an answerer,
/// `Some(None)` when `r` has no character.
pub fn velocity(r: FormId) -> Option<Option<[f32; 3]>> {
    PHYS.with(|c| c.get()).map(|p| {
        // SAFETY: as in `view`.
        let a = unsafe { &*p };
        a.velocity(r)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One;
    impl PhysAsk for One {
        fn view(&self, r: FormId) -> Option<PhysView> {
            (r == FormId(0x10)).then(|| PhysView { grabbable: true, ..Default::default() })
        }
    }

    #[test]
    fn a_lent_answerer_answers_only_while_lent() {
        assert_eq!(view(FormId(0x10)), None);
        assert_eq!(with_phys(&One, || view(FormId(0x10))).flatten().map(|v| v.grabbable), Some(true));
        assert_eq!(with_phys(&One, || view(FormId(0x11))), Some(None));
        assert_eq!(view(FormId(0x10)), None);
    }
}
