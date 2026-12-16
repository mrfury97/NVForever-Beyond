//! Reading a save body whose numbers were written as `null` (#7649).
//!
//! JSON has no NaN or infinity, and `serde_json` writes either as `null` without an
//! error. A field that must hold a number then refuses the whole save ("invalid type:
//! null, expected f64"). Script numbers now keep these values (`fnv_script::float_json`);
//! any other number field that held one is read as 0 here, named in the load's output,
//! and the save loads. Every other error names the field it is about.

use serde::de::DeserializeOwned;
use serde_json::Value;

/// At most this many fields are repaired before the save is refused: each repair reads
/// the body again.
const MAX_REPAIRS: usize = 256;

/// Is this a number field that found `null`?
fn null_number(e: &serde_json::Error) -> bool {
    let text = e.to_string();
    text.starts_with("invalid type: null, expected f64") || text.starts_with("invalid type: null, expected f32")
}

fn path_text(path: &serde_path_to_error::Path) -> String {
    let p = path.to_string();
    if p == "." { "the body".into() } else { p }
}

/// The byte just past a `null` that `serde_json` stopped at, from its line and column
/// (the column of the token's last byte, counted from 1).
fn null_end(bytes: &[u8], line: usize, column: usize) -> Option<usize> {
    let mut start = 0;
    for _ in 1..line {
        start += bytes[start..].iter().position(|&b| b == b'\n')? + 1;
    }
    let end = start + column;
    (end >= 4 && bytes.get(end - 4..end) == Some(b"null")).then_some(end)
}

/// `serde_json::from_slice`, with every number field found holding `null` set to 0 in
/// `bytes` (`0` and three spaces: no offset moves) and its path added to `repaired`.
pub fn from_slice<T: DeserializeOwned>(bytes: &mut [u8], repaired: &mut Vec<String>) -> Result<T, String> {
    loop {
        let mut de = serde_json::Deserializer::from_slice(bytes);
        let e = match serde_path_to_error::deserialize::<_, T>(&mut de) {
            Ok(v) => return de.end().map(|()| v).map_err(|e| e.to_string()),
            Err(e) => e,
        };
        let at = path_text(e.path());
        let inner = e.into_inner();
        match null_number(&inner).then(|| null_end(bytes, inner.line(), inner.column())).flatten() {
            Some(end) if repaired.len() < MAX_REPAIRS => {
                bytes[end - 4..end].copy_from_slice(b"0   ");
                repaired.push(at);
            }
            _ => return Err(format!("{at}: {inner}")),
        }
    }
}

/// [`from_slice`] for a body already read into a [`Value`]: the field is found by its path.
pub fn from_value<T: DeserializeOwned>(v: &mut Value, repaired: &mut Vec<String>) -> Result<T, String> {
    loop {
        let e = match serde_path_to_error::deserialize::<_, T>(&*v) {
            Ok(t) => return Ok(t),
            Err(e) => e,
        };
        let at = path_text(e.path());
        let slot = if null_number(e.inner()) && repaired.len() < MAX_REPAIRS { field(v, e.path()) } else { None };
        match slot {
            Some(slot) if slot.is_null() => {
                *slot = Value::from(0);
                repaired.push(at);
            }
            _ => return Err(format!("{at}: {}", e.inner())),
        }
    }
}

fn field<'a>(mut v: &'a mut Value, path: &serde_path_to_error::Path) -> Option<&'a mut Value> {
    use serde_path_to_error::Segment;
    for s in path.iter() {
        v = match s {
            Segment::Seq { index } => v.get_mut(*index)?,
            Segment::Map { key } => v.get_mut(key.as_str())?,
            Segment::Enum { variant } => v.get_mut(variant.as_str())?,
            Segment::Unknown => return None,
        };
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize, Debug, PartialEq)]
    struct Body {
        name: String,
        pos: [f32; 3],
        hp: f64,
        spare: Option<f64>,
        inner: Inner,
    }
    #[derive(Deserialize, Debug, PartialEq)]
    struct Inner {
        list: Vec<f64>,
    }

    const OLD: &str = "{\"name\":\"null\",\"pos\":[1.0,null,3.0],\n\"hp\":null,\"spare\":null,\"inner\":{\"list\":[2.0,null]}}";

    #[test]
    fn nulls_in_number_fields_read_as_zero_and_are_named() {
        let mut bytes = OLD.as_bytes().to_vec();
        let mut repaired = Vec::new();
        let b: Body = from_slice(&mut bytes, &mut repaired).unwrap();
        assert_eq!(b, Body { name: "null".into(), pos: [1.0, 0.0, 3.0], hp: 0.0, spare: None, inner: Inner { list: vec![2.0, 0.0] } });
        assert_eq!(repaired, ["pos[1]", "hp", "inner.list[1]"]);

        let mut v: Value = serde_json::from_str(OLD).unwrap();
        let mut repaired = Vec::new();
        let b2: Body = from_value(&mut v, &mut repaired).unwrap();
        assert_eq!(b2, b);
        assert_eq!(repaired, ["pos[1]", "hp", "inner.list[1]"]);
    }

    #[test]
    fn other_errors_name_their_field() {
        let mut bytes = br#"{"name":"a","pos":[1,2,3],"hp":"x","spare":null,"inner":{"list":[]}}"#.to_vec();
        let e = from_slice::<Body>(&mut bytes, &mut Vec::new()).unwrap_err();
        assert!(e.starts_with("hp: invalid type: string"), "{e}");
        let mut v: Value = serde_json::from_slice(&bytes).unwrap();
        let e = from_value::<Body>(&mut v, &mut Vec::new()).unwrap_err();
        assert!(e.starts_with("hp: invalid type: string"), "{e}");
    }
}
