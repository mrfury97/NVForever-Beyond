// SPDX-License-Identifier: MIT OR Apache-2.0
//! Hook payloads for API 0.1. Values are little-endian and begin with a version byte.

use crate::{FormId, Hook};

pub const HOOK_PAYLOAD_VERSION: u8 = 1;
pub const HOOK_OUTPUT_BYTES: usize = 9;

trait Wire: Sized {
    fn read(bytes: &mut &[u8]) -> Option<Self>;
    fn write(self, bytes: &mut Vec<u8>);
}

macro_rules! number {
    ($($ty:ty),+) => {
        $(impl Wire for $ty {
            fn read(bytes: &mut &[u8]) -> Option<Self> {
                let (value, rest) = bytes.split_first_chunk()?;
                *bytes = rest;
                Some(Self::from_le_bytes(*value))
            }

            fn write(self, bytes: &mut Vec<u8>) {
                bytes.extend(self.to_le_bytes());
            }
        })+
    };
}

number!(f64, u32);

impl Wire for bool {
    fn read(bytes: &mut &[u8]) -> Option<Self> {
        let (&value, rest) = bytes.split_first()?;
        *bytes = rest;
        match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn write(self, bytes: &mut Vec<u8>) {
        bytes.push(u8::from(self));
    }
}

impl Wire for FormId {
    fn read(bytes: &mut &[u8]) -> Option<Self> {
        u32::read(bytes).map(Self::from_raw)
    }

    fn write(self, bytes: &mut Vec<u8>) {
        self.raw().write(bytes);
    }
}

impl Wire for Option<FormId> {
    fn read(bytes: &mut &[u8]) -> Option<Self> {
        let id = FormId::read(bytes)?;
        Some((id.raw() != 0).then_some(id))
    }

    fn write(self, bytes: &mut Vec<u8>) {
        self.map_or(0, FormId::raw).write(bytes);
    }
}

macro_rules! payloads {
    ($($kind:ident, $input:ident, $output:ident, $result:ident, $len:literal,
       $valid:expr, { $($field:ident: $ty:ty),+ $(,)? });+ $(;)?) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq)]
            pub struct $input {
                pub base: f64,
                $(pub $field: $ty,)+
            }

            impl $input {
                pub const ENCODED_BYTES: usize = $len;

                pub fn decode(bytes: &[u8]) -> Option<Self> {
                    let (&HOOK_PAYLOAD_VERSION, mut bytes) = bytes.split_first()? else {
                        return None;
                    };
                    let payload = Self {
                        base: f64::read(&mut bytes)?,
                        $($field: <$ty>::read(&mut bytes)?,)+
                    };
                    bytes.is_empty().then_some(payload)
                }

                pub fn encode(self) -> Vec<u8> {
                    let mut bytes = Vec::with_capacity(Self::ENCODED_BYTES);
                    bytes.push(HOOK_PAYLOAD_VERSION);
                    self.base.write(&mut bytes);
                    $(self.$field.write(&mut bytes);)+
                    bytes
                }
            }

            #[derive(Clone, Copy, Debug, PartialEq)]
            pub struct $output {
                pub $result: f64,
            }

            impl $output {
                pub fn decode(bytes: &[u8]) -> Option<Self> {
                    let (&HOOK_PAYLOAD_VERSION, bytes) = bytes.split_first()? else {
                        return None;
                    };
                    let value = f64::from_le_bytes(bytes.try_into().ok()?);
                    let output = Self { $result: value };
                    output.encode().map(|_| output)
                }

                /// Returns `None` when the host would reject the value.
                pub fn encode(self) -> Option<[u8; HOOK_OUTPUT_BYTES]> {
                    let value = self.$result;
                    if !value.is_finite() || value < 0.0 || !($valid)(value) {
                        return None;
                    }
                    let mut bytes = [HOOK_PAYLOAD_VERSION; HOOK_OUTPUT_BYTES];
                    bytes[1..].copy_from_slice(&value.to_le_bytes());
                    Some(bytes)
                }
            }
        )+

        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum HookInput {
            $($kind($input),)+
        }

        impl HookInput {
            pub fn decode(kind: Hook, bytes: &[u8]) -> Option<Self> {
                match kind {
                    $(Hook::$kind => $input::decode(bytes).map(Self::$kind),)+
                }
            }
        }

        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum HookOutput {
            $($kind($output),)+
        }

        impl HookOutput {
            pub fn encode_for(self, hook: Hook) -> Option<[u8; HOOK_OUTPUT_BYTES]> {
                match (self, hook) {
                    $((Self::$kind(output), Hook::$kind) => output.encode(),)+
                    _ => None,
                }
            }

            pub fn with_value(hook: Hook, value: f64) -> Self {
                match hook {
                    $(Hook::$kind => Self::$kind($output { $result: value }),)+
                }
            }
        }
    };
}

payloads! {
    Damage, DamageInput, DamageOutput, damage, 21, |v| v <= f64::from(f32::MAX),
        { target: FormId, attacker: Option<FormId>, weapon: Option<FormId> };
    HitChance, HitChanceInput, HitChanceOutput, percent, 17, |v| v <= 100.0,
        { target: FormId, weapon: FormId };
    BarterPrice, BarterPriceInput, BarterPriceOutput, caps, 18, |v| v <= f64::from(u32::MAX),
        { vendor: FormId, item: FormId, buying: bool };
    XpReward, XpRewardInput, XpRewardOutput, xp, 13, |v| v <= f64::from(u32::MAX),
        { source: u32 };
    LootRoll, LootRollInput, LootRollOutput, rolls, 17, |v: f64| v <= 16.0 && v.fract() == 0.0,
        { holder: FormId, list: FormId };
    FallDamage, FallDamageInput, FallDamageOutput, damage, 13, |v| v <= f64::from(f32::MAX),
        { actor: FormId };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_wire_samples() {
        let first = FormId::from_raw(0x12345678);
        let second = FormId::from_raw(0x90abcdef);
        let a = first.raw().to_le_bytes();
        let b = second.raw().to_le_bytes();
        let prefix = [1, 0, 0, 0, 0, 0, 0, 4, 64];

        macro_rules! verify {
            ($kind:ident, $value:expr, $($tail:expr),+) => {{
                let input = $value;
                let wire = [&prefix[..], $(&$tail[..]),+].concat();
                assert_eq!(input.encode(), wire);
                assert_eq!(HookInput::decode(Hook::$kind, &wire), Some(HookInput::$kind(input)));
                assert!(HookInput::decode(Hook::$kind, &wire[..wire.len() - 1]).is_none());
            }};
        }

        verify!(
            Damage,
            DamageInput {
                base: 2.5,
                target: first,
                attacker: None,
                weapon: Some(second)
            },
            a,
            [0; 4],
            b
        );
        verify!(
            HitChance,
            HitChanceInput {
                base: 2.5,
                target: first,
                weapon: second
            },
            a,
            b
        );
        verify!(
            BarterPrice,
            BarterPriceInput {
                base: 2.5,
                vendor: first,
                item: second,
                buying: true
            },
            a,
            b,
            [1]
        );
        verify!(
            XpReward,
            XpRewardInput {
                base: 2.5,
                source: first.raw()
            },
            a
        );
        verify!(
            LootRoll,
            LootRollInput {
                base: 2.5,
                holder: first,
                list: second
            },
            a,
            b
        );
        verify!(
            FallDamage,
            FallDamageInput {
                base: 2.5,
                actor: first
            },
            a
        );
        assert_eq!(FallDamageOutput { damage: 2.5 }.encode(), Some(prefix));
        assert_eq!(
            FallDamageOutput::decode(&prefix),
            Some(FallDamageOutput { damage: 2.5 })
        );
        assert!(LootRollOutput { rolls: 2.5 }.encode().is_none());
        assert!(HitChanceOutput { percent: 100.01 }.encode().is_none());
        assert!(DamageOutput { damage: f64::NAN }.encode().is_none());
        assert!(HookOutput::Damage(DamageOutput { damage: 2.5 })
            .encode_for(Hook::FallDamage)
            .is_none());
    }
}
