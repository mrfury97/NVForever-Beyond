//! [design] See docs/design/coop-net-core.md. Required rules describe a
//! lobby-wide contract. Optional lanes are selected independently per link.
use super::Reader;

pub(super) const VOICE: u32 = 32;
pub(super) const ITEM_USE: u32 = 7758;
const LIMIT: usize = 128;
const LOCAL: &[Feature] = include!(concat!(env!("OUT_DIR"), "/features.rs"));
const _: () = assert!(LOCAL.len() <= LIMIT);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Feature {
    id: u32,
    revision: u16,
    required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    // One implemented core today. A lobby pins one bit for all its guests.
    cores: u32,
    features: Vec<Feature>,
}

impl Default for Offer {
    fn default() -> Self {
        Self { cores: 1, features: LOCAL.to_vec() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    Core,
    Required(u32),
}

impl Offer {
    pub(super) fn select(&self, guest: &Self) -> Result<Self, Mismatch> {
        if !self.cores.is_power_of_two() || self.cores & guest.cores == 0 {
            return Err(Mismatch::Core);
        }
        for (a, b) in [(self, guest), (guest, self)] {
            for f in &a.features {
                if f.required && !b.features.contains(f) {
                    return Err(Mismatch::Required(f.id));
                }
            }
        }
        let features = self.features.iter().copied().filter(|f| guest.features.contains(f)).collect();
        Ok(Self { cores: self.cores, features })
    }

    pub(super) fn has(&self, id: u32) -> bool {
        self.features.iter().any(|f| f.id == id)
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.cores.to_le_bytes());
        out.push(self.features.len() as u8);
        for f in &self.features {
            out.extend_from_slice(&f.id.to_le_bytes());
            out.extend_from_slice(&f.revision.to_le_bytes());
            out.push(u8::from(f.required));
        }
    }

    pub(super) fn read(r: &mut Reader<'_>) -> Option<Self> {
        let cores = r.u32()?;
        let count = usize::from(r.u8()?);
        if cores == 0 || count > LIMIT {
            return None;
        }
        let mut features = Vec::with_capacity(count);
        let mut last = 0;
        for _ in 0..count {
            let id = r.u32()?;
            let revision = r.u16()?;
            let mode = r.u8()?;
            if id <= last || revision == 0 || mode > 1 {
                return None;
            }
            last = id;
            features.push(Feature { id, revision, required: mode == 1 });
        }
        Some(Self { cores, features })
    }
}

#[cfg(test)]
impl Offer {
    pub(crate) fn without_voice(&mut self) {
        self.features.retain(|f| f.id != VOICE);
    }

    pub(crate) fn without_item_use(&mut self) {
        self.features.retain(|f| f.id != ITEM_USE);
    }

    pub(crate) fn bump_revision(&mut self, id: u32) {
        if let Some(f) = self.features.iter_mut().find(|f| f.id == id) {
            f.revision = f.revision.saturating_add(1);
        }
    }

    pub(crate) fn require(&mut self, id: u32) {
        self.features.push(Feature { id, revision: 1, required: true });
        self.features.sort_by_key(|f| f.id);
    }

    pub(crate) fn other_core(&mut self) {
        self.cores = 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codemod_sync_requires_both_peers() {
        let current = Offer::default();
        let mut older = current.clone();
        older.features.retain(|f| f.id != 6661);
        assert_eq!(current.select(&older), Err(Mismatch::Required(6661)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(6661)));
    }

    #[test]
    fn independent_rules_compose_in_either_order() {
        let mut a = Offer::default();
        let mut b = a.clone();
        for id in [100001, 100002] {
            a.require(id);
        }
        for id in [100002, 100001] {
            b.require(id);
        }
        assert_eq!(a.select(&b), Ok(a.clone()));
        b.features.iter_mut().find(|f| f.id == VOICE).unwrap().revision += 1;
        assert!(!a.select(&b).unwrap().has(VOICE));
        b.features.iter_mut().find(|f| f.id == 100001).unwrap().revision += 1;
        assert_eq!(a.select(&b), Err(Mismatch::Required(100001)));
    }

    #[test]
    fn bounded_canonical_offer() {
        let offer = Offer { cores: 1, features: (1..=LIMIT as u32).map(|id| Feature { id, revision: 1, required: false }).collect() };
        let mut bytes = Vec::new();
        offer.write(&mut bytes);
        assert_eq!(Offer::read(&mut Reader(&bytes)), Some(offer));
        for end in 0..bytes.len() {
            assert!(Offer::read(&mut Reader(&bytes[..end])).is_none());
        }
        for (at, value) in [(0, 0), (4, 129), (5, 0), (9, 0), (11, 2), (12, 1)] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(Offer::read(&mut Reader(&bad)).is_none(), "at {at}");
        }
    }
}
