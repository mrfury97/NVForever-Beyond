//! Space admitted for an entry, including work from a previous entry still on the queue.

use crate::entry::{Cause, Refusal};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// [design] The ceiling of a default budget: what the bounce light and the RT effects may hold together on the device
/// (their structures, tables, scratch, staging and waves), 512 MiB since S0: an eighth of a 4 GB card and a sixteenth
/// of an 8 GB one, the smallest cards with ray queries this targets [hypothesis: the share of video memory left to the
/// rest of the frame is not measured]. wgpu says nothing of the device's memory (no heap or budget in its adapter or
/// device), so it is not derived from the adapter here; the renderer may set another ([`set_default_ceiling`]: its
/// test aid).
pub const DEFAULT_CEILING: u64 = 512 << 20;

static CEILING: AtomicU64 = AtomicU64::new(DEFAULT_CEILING);

/// The ceiling every default budget takes from now on, also one made before (it is read at each reservation); a test
/// aid's, once at the start.
pub fn set_default_ceiling(bytes: u64) {
    CEILING.store(bytes, Ordering::Relaxed);
}

/// The ceiling a default budget takes now.
pub fn default_ceiling() -> u64 {
    CEILING.load(Ordering::Relaxed)
}

/// Current and greatest simultaneous reservations, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub held: u64,
    pub peak: u64,
}

impl Usage {
    fn set(&mut self, bytes: u64) {
        self.held = bytes;
        self.peak = self.peak.max(bytes);
    }
}

#[derive(Debug, Default)]
struct Book {
    total: Usage,
    by_use: BTreeMap<&'static str, Usage>,
    by_stage: BTreeMap<&'static str, Usage>,
}

/// Clones draw on the same ceiling. Callbacks can retire a reservation on the polling thread. The default takes the
/// default ceiling ([`default_ceiling`]) at each reservation.
#[derive(Clone, Debug, Default)]
pub struct Budget {
    /// None: the default ceiling as it is at each reservation ([`default_ceiling`]).
    ceiling: Option<u64>,
    book: Arc<Mutex<Book>>,
    entry_peak: Arc<AtomicU64>,
    stage: Option<&'static str>,
}

impl Budget {
    pub fn new(ceiling: u64) -> Self {
        Self { ceiling: Some(ceiling), book: Default::default(), entry_peak: Default::default(), stage: None }
    }

    pub fn ceiling(&self) -> u64 {
        self.ceiling.unwrap_or_else(default_ceiling)
    }

    pub fn usage(&self) -> Usage {
        self.book.lock().unwrap().total
    }

    /// Bytes attributed to the stage that reserved them. A submitted wave may still hold bytes
    /// after the stage returns. The peak remains available after the last reservation retires.
    pub fn stages(&self) -> BTreeMap<&'static str, Usage> {
        self.book.lock().unwrap().by_stage.clone()
    }

    /// The same accounting by allocation, such as tables, nearby triangles or readback staging.
    pub fn resources(&self) -> BTreeMap<&'static str, Usage> {
        self.book.lock().unwrap().by_use.clone()
    }

    pub(crate) fn set_stage(&mut self, stage: &'static str) {
        self.stage = Some(stage);
    }

    /// Start measuring this visit, including any retiring bytes it overlaps.
    pub(crate) fn visit(&self) -> Self {
        Self { entry_peak: Arc::new(AtomicU64::new(self.usage().held)), ..self.clone() }
    }

    pub(crate) fn peak(&self) -> u64 {
        self.entry_peak.load(Ordering::Relaxed)
    }

    /// Whether `bytes` more would be admitted now; nothing reserved. For a reservation that follows work which must not
    /// be spent where it would be refused (a build's scratch, after the upload it waits for).
    pub fn check(&self, what: &'static str, bytes: u64) -> Result<(), Refusal> {
        let book = self.book.lock().unwrap();
        let (held, ceiling) = (book.total.held, self.ceiling());
        match held.checked_add(bytes).filter(|n| *n <= ceiling) {
            Some(_) => Ok(()),
            None => Err(Refusal { stage: self.stage.unwrap_or(what), reason: Cause::Budget { what, held, bytes, ceiling } }),
        }
    }

    pub fn reserve(&self, what: &'static str, bytes: u64) -> Result<Reservation, Refusal> {
        let mut book = self.book.lock().unwrap();
        let held = book.total.held;
        let stage = self.stage.unwrap_or(what);
        let ceiling = self.ceiling();
        let Some(total) = held.checked_add(bytes).filter(|n| *n <= ceiling) else {
            return Err(Refusal { stage, reason: Cause::Budget { what, held, bytes, ceiling } });
        };
        let part = book.by_use.entry(what).or_default();
        // This part is included in the checked total above.
        part.set(part.held + bytes);
        let at = book.by_stage.entry(stage).or_default();
        at.set(at.held + bytes);
        book.total.set(total);
        self.entry_peak.fetch_max(total, Ordering::Relaxed);
        Ok(Reservation { book: self.book.clone(), stage, what, bytes })
    }
}

impl Budget {
    /// Several reservations made together under one lock, only where `free` bytes stay unreserved
    /// beside all of them (a later user's room kept); all or none. Nothing is charged for `free`, so
    /// the peak counts the reservations alone.
    pub fn reserve_leaving(&self, parts: &[(&'static str, u64)], free: u64) -> Result<Vec<Reservation>, Refusal> {
        let mut book = self.book.lock().unwrap();
        let held = book.total.held;
        let what = parts.first().map_or("nothing", |p| p.0);
        let stage = self.stage.unwrap_or(what);
        let wanted = parts.iter().try_fold(0u64, |a, p| a.checked_add(p.1));
        let ceiling = self.ceiling();
        let Some(total) = wanted.and_then(|w| held.checked_add(w)).filter(|n| n.checked_add(free).is_some_and(|n| n <= ceiling)) else {
            return Err(Refusal { stage, reason: Cause::Budget { what, held, bytes: wanted.unwrap_or(u64::MAX).saturating_add(free), ceiling } });
        };
        let mut out = Vec::with_capacity(parts.len());
        for (what, bytes) in parts {
            let stage = self.stage.unwrap_or(what);
            let part = book.by_use.entry(what).or_default();
            part.set(part.held + bytes);
            let at = book.by_stage.entry(stage).or_default();
            at.set(at.held + bytes);
            out.push(Reservation { book: self.book.clone(), stage, what, bytes: *bytes });
        }
        book.total.set(total);
        self.entry_peak.fetch_max(total, Ordering::Relaxed);
        Ok(out)
    }
}

/// Dropping the last owner releases the bytes. A submitted command can hold an Arc until it retires.
#[must_use]
#[derive(Debug)]
pub struct Reservation {
    book: Arc<Mutex<Book>>,
    stage: &'static str,
    what: &'static str,
    bytes: u64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut book = self.book.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        book.by_use.get_mut(self.what).unwrap().held -= self.bytes;
        book.by_stage.get_mut(self.stage).unwrap().held -= self.bytes;
        book.total.held -= self.bytes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reservation_retires_after_the_book_is_poisoned() {
        let b = Budget::new(32);
        let held = b.reserve("staging", 32).unwrap();
        let _ = std::panic::catch_unwind(|| {
            let _lock = b.book.lock().unwrap();
            panic!("poison the book");
        });
        drop(held);
        let book = b.book.lock().unwrap_err().into_inner();
        assert_eq!((book.total.held, book.by_use["staging"].held, book.by_stage["staging"].held), (0, 0, 0));
    }

    #[test]
    fn refuses_before_overflow_or_exceeding_the_ceiling() {
        for ceiling in [32, u64::MAX] {
            let b = Budget::new(ceiling);
            let full = b.reserve("tables", ceiling).unwrap();
            assert!(matches!(b.reserve("lights", 1).unwrap_err().reason, Cause::Budget { held, .. } if held == ceiling));
            assert_eq!(b.usage(), Usage { held: ceiling, peak: ceiling });
            assert!(!b.stages().contains_key("lights"));
            drop(full);
            assert_eq!(b.usage().held, 0);
        }
    }

    #[test]
    fn reservations_leaving_room_are_all_or_none_and_charge_no_room() {
        let b = Budget::new(100);
        let _other = b.reserve("live buffers", 20).unwrap();
        assert!(b.reserve_leaving(&[("structures", 30), ("scratch", 20)], 31).is_err(), "20 + 50 + 31 > 100");
        assert_eq!(b.usage(), Usage { held: 20, peak: 20 }, "nothing charged, the peak untouched");
        let got = b.reserve_leaving(&[("structures", 30), ("scratch", 20)], 30).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(b.usage(), Usage { held: 70, peak: 70 }, "the room left is not charged");
        assert_eq!(b.resources()["scratch"].held, 20);
        drop(got);
        assert_eq!(b.usage().held, 20);
        assert!(b.reserve_leaving(&[("a", u64::MAX), ("b", 1)], 0).is_err(), "no overflow");
    }

    /// A check admits what a reservation would and reserves nothing.
    #[test]
    fn a_check_reserves_nothing() {
        let b = Budget::new(100);
        let _held = b.reserve("tables", 60).unwrap();
        assert_eq!(b.check("build scratch", 40), Ok(()));
        assert!(matches!(b.check("build scratch", 41).unwrap_err().reason, Cause::Budget { held: 60, bytes: 41, ceiling: 100, .. }));
        assert_eq!(b.usage(), Usage { held: 60, peak: 60 }, "nothing charged, the peak untouched");
        assert!(b.check("x", u64::MAX).is_err(), "no overflow");
    }

    /// A default budget takes the default ceiling as it is at each reservation (512 MiB unless the renderer set
    /// another); a budget made with a ceiling keeps its own.
    #[test]
    fn the_default_ceiling() {
        assert_eq!(DEFAULT_CEILING, 512 << 20);
        assert_eq!(Budget::new(32).ceiling(), 32);
        // Never set in this crate (other tests' default budgets run beside this one).
        assert_eq!(Budget::default().ceiling(), DEFAULT_CEILING);
    }

    #[test]
    fn retiring_work_counts_against_the_next_visit() {
        let b = Budget::new(50);
        let old = Arc::new(b.reserve("tables", 32).unwrap());
        let submitted = old.clone();
        drop(old);
        let visit = b.visit();
        assert!(visit.reserve("staging", 19).is_err());
        let copy = visit.reserve("staging", 16).unwrap();
        drop(submitted);
        assert_eq!(visit.usage().held, 16);
        drop(copy);
        assert_eq!(visit.peak(), 48);
        assert_eq!(b.visit().peak(), 0);
    }
}
