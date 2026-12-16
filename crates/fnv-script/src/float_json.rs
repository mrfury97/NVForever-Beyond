//! A script number in a save: NaN and the infinities kept through JSON.
//!
//! Script math can make NaN or an infinity (a mod's `sqrt`, `log` or `pow` of a bad value,
//! a number read from text). JSON has no way to write either, and `serde_json` writes
//! them as `null`, which then refuses to read back as a number: a save holding one could
//! not be loaded (#7649). Here a number that is not finite is written as the string
//! `"nan"`, `"inf"` or `"-inf"`, and reads back as itself; `null` (what saves made before
//! this wrote) reads as NaN, which is what it stood for. Formats that are not human
//! readable keep the plain `f64`, which holds every value.
//!
//! Use as `#[serde(with = "fnv_script::float_json")]` on an `f64`.

use serde::de::{self, Deserializer, Visitor};
use serde::Serializer;
use std::fmt;

pub fn serialize<S: Serializer>(x: &f64, s: S) -> Result<S::Ok, S::Error> {
    if x.is_finite() || !s.is_human_readable() {
        s.serialize_f64(*x)
    } else if x.is_nan() {
        s.serialize_str("nan")
    } else if *x > 0.0 {
        s.serialize_str("inf")
    } else {
        s.serialize_str("-inf")
    }
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    if d.is_human_readable() {
        d.deserialize_any(Num)
    } else {
        d.deserialize_f64(Num)
    }
}

struct Num;

impl Visitor<'_> for Num {
    type Value = f64;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a number, \"nan\", \"inf\", \"-inf\" or null")
    }
    fn visit_f64<E: de::Error>(self, x: f64) -> Result<f64, E> {
        Ok(x)
    }
    fn visit_i64<E: de::Error>(self, x: i64) -> Result<f64, E> {
        Ok(x as f64)
    }
    fn visit_u64<E: de::Error>(self, x: u64) -> Result<f64, E> {
        Ok(x as f64)
    }
    fn visit_unit<E: de::Error>(self) -> Result<f64, E> {
        Ok(f64::NAN)
    }
    fn visit_none<E: de::Error>(self) -> Result<f64, E> {
        Ok(f64::NAN)
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<f64, E> {
        match s {
            "nan" => Ok(f64::NAN),
            "inf" => Ok(f64::INFINITY),
            "-inf" => Ok(f64::NEG_INFINITY),
            _ => Err(E::invalid_value(de::Unexpected::Str(s), &self)),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::vm::{Value, XKey, XVal};

    fn same(a: f64, b: f64) -> bool {
        a == b || (a.is_nan() && b.is_nan())
    }

    #[test]
    fn values_that_are_not_finite_read_back_as_themselves() {
        for x in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.1, -3.0, 16_777_217.0] {
            let text = serde_json::to_string(&Value::Num(x)).unwrap();
            let Value::Num(back) = serde_json::from_str::<Value>(&text).unwrap() else { panic!("{text}") };
            assert!(same(x, back), "{x} -> {text} -> {back}");
            let XVal::Num(back) = serde_json::from_str::<XVal>(&serde_json::to_string(&XVal::Num(x)).unwrap()).unwrap() else { panic!("{x}") };
            assert!(same(x, back));
            let XKey::Num(back) = serde_json::from_str::<XKey>(&serde_json::to_string(&XKey::Num(x)).unwrap()).unwrap() else { panic!("{x}") };
            assert!(same(x, back));
        }
        assert_eq!(serde_json::to_string(&Value::Num(f64::NAN)).unwrap(), r#"{"num":"nan"}"#);
        assert_eq!(serde_json::to_string(&Value::Num(f64::NEG_INFINITY)).unwrap(), r#"{"num":"-inf"}"#);
        assert_eq!(serde_json::to_string(&Value::Num(2.5)).unwrap(), r#"{"num":2.5}"#);
    }

    #[test]
    fn a_null_from_an_older_save_reads_as_nan() {
        let Value::Num(x) = serde_json::from_str::<Value>(r#"{"num":null}"#).unwrap() else { panic!() };
        assert!(x.is_nan());
        let Value::Num(x) = serde_json::from_str::<Value>(r#"{"num":7}"#).unwrap() else { panic!() };
        assert_eq!(x, 7.0);
        assert!(serde_json::from_str::<Value>(r#"{"num":"many"}"#).is_err());
    }
}
