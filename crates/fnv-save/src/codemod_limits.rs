use super::CodeModSaveState;
use serde::de::{DeserializeSeed, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserializer;
use std::{collections::BTreeMap, fmt};

pub const MAX_CODE_MODS: usize = 256;
pub const MAX_CODE_MOD_KEY_BYTES: usize = 4096;
pub const MAX_CODE_MOD_STORAGE_KEYS: usize = 4096;
pub const MAX_CODE_MOD_STORAGE_BYTES: usize = 1_000_000;
pub const MAX_CODE_MOD_VERSION_BYTES: usize = 1024;
const MAX_ID_BYTES: usize = 40;
const MAX_HEADER_ID_BYTES: usize = 1024;
const MAX_RNG_WORD_POS: u128 = 1_u128 << 68;

// [design] The engine writes one place record in the mod map and removes
// it before handing guest state to the host. It is never a package ID.
const WORLD_PLACE: &str = "__nvf_world_v04__";

fn valid_id(id: &str) -> bool {
    (3..=MAX_ID_BYTES).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn validate_metadata(id: &str, state: &CodeModSaveState) -> Result<(), &'static str> {
    let place = id == WORLD_PLACE && state.version == "1"
        && state.storage.len() == 1 && state.storage.contains_key("place_v1")
        && state.rng.seed == [0;32] && state.rng.stream == 0 && state.rng.word_pos == 0;
    if !place && !valid_id(id) {
        return Err("invalid code-mod save ID");
    }
    if state.version.is_empty() || state.version.len() > MAX_CODE_MOD_VERSION_BYTES {
        return Err("invalid code-mod save version length");
    }
    if state.rng.word_pos >= MAX_RNG_WORD_POS {
        return Err("invalid code-mod RNG word position");
    }
    Ok(())
}

/// Also check records arriving as an in-memory map before any live state is restored.
pub fn validate_code_mods(
    records: &BTreeMap<String, CodeModSaveState>,
) -> Result<(), &'static str> {
    if records.len() > MAX_CODE_MODS + usize::from(records.contains_key(WORLD_PLACE)) {
        return Err("too many code-mod save records");
    }
    for (id, state) in records {
        validate_metadata(id, state)?;
        if state.storage.len() > MAX_CODE_MOD_STORAGE_KEYS {
            return Err("too many code-mod storage keys");
        }
        let mut remaining = MAX_CODE_MOD_STORAGE_BYTES;
        for (key, value) in &state.storage {
            if key.len() > MAX_CODE_MOD_KEY_BYTES {
                return Err("code-mod storage key is too long");
            }
            remaining = remaining
                .checked_sub(key.len())
                .and_then(|n| n.checked_sub(value.len()))
                .ok_or("code-mod save storage exceeds the byte limit")?;
        }
    }
    Ok(())
}

struct Text(usize);

impl<'de> DeserializeSeed<'de> for Text {
    type Value = String;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<String, D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for Text {
    type Value = String;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a string of at most {} bytes", self.0)
    }

    fn visit_str<E: Error>(self, s: &str) -> Result<String, E> {
        if s.len() > self.0 {
            return Err(E::invalid_length(s.len(), &self));
        }
        Ok(s.to_owned())
    }
}

pub(super) fn version<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Text(MAX_CODE_MOD_VERSION_BYTES).deserialize(d)
}

struct Bytes(usize);

impl<'de> DeserializeSeed<'de> for Bytes {
    type Value = Vec<u8>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Vec<u8>, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Bytes {
    type Value = Vec<u8>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at most {} storage bytes", self.0)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<u8>, A::Error> {
        let mut bytes = Vec::new();
        while bytes.len() < self.0 {
            let Some(byte) = seq.next_element()? else {
                return Ok(bytes);
            };
            bytes.push(byte);
        }
        if seq.next_element::<IgnoredAny>()?.is_some() {
            return Err(Error::custom(
                "code-mod save storage exceeds the byte limit",
            ));
        }
        Ok(bytes)
    }
}

pub(super) fn storage<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, Vec<u8>>, D::Error> {
    struct Storage;

    impl<'de> Visitor<'de> for Storage {
        type Value = BTreeMap<String, Vec<u8>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bounded code-mod storage")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut storage = BTreeMap::new();
            let mut remaining = MAX_CODE_MOD_STORAGE_BYTES;
            while let Some(key) = map.next_key_seed(Text(MAX_CODE_MOD_KEY_BYTES.min(remaining)))? {
                if storage.len() >= MAX_CODE_MOD_STORAGE_KEYS {
                    return Err(Error::custom("too many code-mod storage keys"));
                }
                if storage.contains_key(&key) {
                    return Err(Error::custom("duplicate code-mod storage key"));
                }
                remaining -= key.len();
                let value = map.next_value_seed(Bytes(remaining))?;
                remaining -= value.len();
                storage.insert(key, value);
            }
            Ok(storage)
        }
    }

    d.deserialize_map(Storage)
}

pub(super) fn records<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, CodeModSaveState>, D::Error> {
    struct Records;

    impl<'de> Visitor<'de> for Records {
        type Value = BTreeMap<String, CodeModSaveState>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bounded code-mod save records")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut records = BTreeMap::new();
            while let Some(id) = map.next_key_seed(Text(MAX_ID_BYTES))? {
                if records.len() >= MAX_CODE_MODS + usize::from(id == WORLD_PLACE || records.contains_key(WORLD_PLACE)) {
                    return Err(Error::custom("too many code-mod save records"));
                }
                if records.contains_key(&id) {
                    return Err(Error::custom("duplicate code-mod save ID"));
                }
                let state = map.next_value()?;
                validate_metadata(&id, &state).map_err(Error::custom)?;
                records.insert(id, state);
            }
            Ok(records)
        }
    }

    d.deserialize_map(Records)
}

pub(super) fn header_records<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<(String, String)>, D::Error> {
    struct HeaderRecords;
    struct Entry;

    impl<'de> DeserializeSeed<'de> for Entry {
        type Value = (String, String);

        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_tuple(2, self)
        }
    }

    impl<'de> Visitor<'de> for Entry {
        type Value = (String, String);

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a code-mod ID and version")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut pair: A) -> Result<Self::Value, A::Error> {
            let id = pair
                .next_element_seed(Text(MAX_HEADER_ID_BYTES))?
                .ok_or_else(|| Error::invalid_length(0, &self))?;
            let version = pair
                .next_element_seed(Text(MAX_CODE_MOD_VERSION_BYTES))?
                .ok_or_else(|| Error::invalid_length(1, &self))?;
            Ok((id, version))
        }
    }

    impl<'de> Visitor<'de> for HeaderRecords {
        type Value = Vec<(String, String)>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "at most {MAX_CODE_MODS} code-mod header entries")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while entries.len() < MAX_CODE_MODS {
                let Some(entry) = seq.next_element_seed(Entry)? else {
                    return Ok(entries);
                };
                entries.push(entry);
            }
            if seq.next_element::<IgnoredAny>()?.is_some() {
                return Err(Error::custom("too many code-mod header entries"));
            }
            Ok(entries)
        }
    }

    d.deserialize_seq(HeaderRecords)
}
