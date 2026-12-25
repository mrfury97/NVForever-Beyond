//! Independently authored portable records for a hit that comes from another game
//! (`RemoteHit`): a flamer whose object effect burns, a melee weapon that takes a poison, a
//! plain gun, the burn and poison magic effects, an ENCH and an ALCH poison, one actor to
//! be hit and one to hit it. Portable records, no native or scene evidence.
use fnv_esm::raw::{Subrecord, write_subrecords};
use fnv_sim::FormId;

pub(super) const GUN: FormId = FormId(0xb40);
pub(super) const CLUB: FormId = FormId(0xb41);
pub(super) const FLAMER: FormId = FormId(0xb42);
pub(super) const ACTOR: FormId = FormId(0xb44);
pub(super) const SHOOTER: FormId = FormId(0xb45);
pub(super) const TARGET: FormId = FormId(0xb46);
pub(super) const CELL: FormId = FormId(0xb47);
const POISON_FX: FormId = FormId(0xb50);
const BURN_FX: FormId = FormId(0xb51);
pub(super) const BURNING: FormId = FormId(0xb52);
pub(super) const POISON: FormId = FormId(0xb53);
/// An ingestible that is not a poison (its effect heals).
pub(super) const STIMPAK: FormId = FormId(0xb54);
const HEAL_FX: FormId = FormId(0xb55);

/// Melee Weapons, the actor value a weapon that takes a poison is skilled in.
const MELEE_SKILL: i32 = 38;
const HEALTH: i32 = 16;

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}
fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}
fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|n| n.to_le_bytes()).collect()
}
fn record(sig: &[u8; 4], id: FormId, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &0u32.to_le_bytes(), &id.0.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
}
/// A weapon record: `melee` picks the animation type and the skill; `enchantment` is its
/// object effect (EITM).
fn weapon(id: FormId, name: &str, melee: bool, enchantment: Option<FormId>) -> Vec<u8> {
    // WeaponDNAM: animation type at 0 (1 melee one hand, 3 pistol), multiplier 4, reach 8,
    // projectile count 42, skill 104.
    let mut dn = vec![0; 204];
    dn[..4].copy_from_slice(&(if melee { 1u32 } else { 3 }).to_le_bytes());
    dn[4..8].copy_from_slice(&1f32.to_le_bytes());
    dn[8..12].copy_from_slice(&1f32.to_le_bytes());
    dn[42] = 1;
    dn[104..108].copy_from_slice(&(if melee { MELEE_SKILL } else { 34 }).to_le_bytes());
    let data = [0i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 1f32.to_le_bytes().to_vec(), 20i16.to_le_bytes().to_vec(), vec![1]].concat();
    let mut subs = vec![sub(b"EDID", z(name)), sub(b"DNAM", dn), sub(b"DATA", data)];
    if let Some(e) = enchantment {
        subs.push(sub(b"EITM", e.0.to_le_bytes().to_vec()));
    }
    record(b"WEAP", id, &subs)
}
/// MGEF DATA (72 bytes): flags, archetype 0 (Value Modifier), Health.
fn mgef(id: FormId, name: &str, flags: u32) -> Vec<u8> {
    let data = [u32s(&[flags]), 0f32.to_le_bytes().to_vec(), u32s(&[0]), (-1i32).to_le_bytes().to_vec(), (-1i32).to_le_bytes().to_vec(), vec![0; 8], 1f32.to_le_bytes().to_vec(), vec![0; 32], u32s(&[0]), HEALTH.to_le_bytes().to_vec()].concat();
    assert_eq!(data.len(), 72);
    record(b"MGEF", id, &[sub(b"EDID", z(name)), sub(b"DATA", data)])
}
/// EFID + EFIT: magnitude, area, duration (seconds), type Touch, Health.
fn effect(base: FormId, magnitude: u32, duration: u32) -> Vec<Subrecord> {
    vec![sub(b"EFID", base.0.to_le_bytes().to_vec()), sub(b"EFIT", [u32s(&[magnitude, 0, duration, 1]), HEALTH.to_le_bytes().to_vec()].concat())]
}
fn placed(id: FormId, y: f32) -> Vec<u8> {
    let pose = [0f32, y, 0.0, 0.0, 0.0, 0.0].into_iter().flat_map(f32::to_le_bytes).collect();
    record(b"ACHR", id, &[sub(b"NAME", ACTOR.0.to_le_bytes().to_vec()), sub(b"DATA", pose)])
}
pub(super) fn plugin() -> fnv_esm::Plugin {
    let header = record(b"TES4", FormId(0), &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0xb00u32.to_le_bytes()].concat())]);
    let npc = |id, name| record(b"NPC_", id, &[sub(b"EDID", z(name)), sub(b"DATA", [1000i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let npcs = [npc(FormId::PLAYER_BASE, "Player"), npc(ACTOR, "RemoteHitActor")].concat();
    let weapons = [weapon(GUN, "RemoteHitGun", false, None), weapon(CLUB, "RemoteHitClub", true, None), weapon(FLAMER, "RemoteHitFlamer", false, Some(BURNING))].concat();
    // Flags: 1 Hostile, 4 Detrimental; the heal is neither.
    let mgefs = [mgef(POISON_FX, "RemoteHitPoisonFx", 1 | 4), mgef(BURN_FX, "RemoteHitBurnFx", 1 | 4), mgef(HEAL_FX, "RemoteHitHealFx", 0)].concat();
    let mut ench = vec![sub(b"EDID", z("RemoteHitBurning")), sub(b"ENIT", [u32s(&[2, 0, 0]), vec![0; 4]].concat())];
    ench.extend(effect(BURN_FX, 2, 5));
    let alch = |id, name, fx| {
        let enit = [u32s(&[1]), vec![0, 0, 0, 0], u32s(&[0]), 0f32.to_le_bytes().to_vec(), u32s(&[0])].concat();
        let mut subs = vec![sub(b"EDID", z(name)), sub(b"ETYP", 10i32.to_le_bytes().to_vec()), sub(b"DATA", 0f32.to_le_bytes().to_vec()), sub(b"ENIT", enit)];
        subs.extend(effect(fx, 3, 5));
        record(b"ALCH", id, &subs)
    };
    let alchs = [alch(POISON, "RemoteHitPoison", POISON_FX), alch(STIMPAK, "RemoteHitStimpak", HEAL_FX)].concat();
    let cell = record(b"CELL", CELL, &[sub(b"EDID", z("RemoteHitCell")), sub(b"DATA", vec![1])]);
    let refs = [placed(SHOOTER, -100.0), placed(TARGET, 80.0)].concat();
    let children = group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &refs));
    let cells = group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()));
    fnv_esm::Plugin::parse(
        &[
            header,
            group(*b"NPC_", 0, &npcs),
            group(*b"MGEF", 0, &mgefs),
            group(*b"ENCH", 0, &record(b"ENCH", BURNING, &ench)),
            group(*b"ALCH", 0, &alchs),
            group(*b"WEAP", 0, &weapons),
            group(*b"CELL", 0, &cells),
        ]
        .concat(),
        "RemoteHitConsumer.esm".into(),
    )
    .unwrap()
}
