//! #9205: One111's session changes to ammunition effects and weapon mod effects reach
//! combat's figures and damage. Synthetic records only; no game data.
use super::*;
use fnv_esm::raw::{write_subrecords, Subrecord};
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;

const GUN: FormId = FormId(0x910);
/// The same gun with, in its record, the mod effect the script gives GUN.
const AUTHORED_GUN: FormId = FormId(0x911);
const AMMO: FormId = FormId(0x912);
const AMEF: FormId = FormId(0x913);
const AUTHORED_AMEF: FormId = FormId(0x914);

fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
    Subrecord { sig: *sig, data, extended: false }
}
fn z(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}
fn record(sig: &[u8; 4], flags: u32, id: u32, subs: &[Subrecord]) -> Vec<u8> {
    let body = write_subrecords(subs);
    [&sig[..], &(body.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &id.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
}
fn group(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &sig[..], &0i32.to_le_bytes(), &[0; 8], body].concat()
}
/// A pistol of base damage 20 whose mod slot 1 has `effect` with values `a` and `b`.
fn gun(id: FormId, name: &str, effect: u32, a: f32, b: f32) -> Vec<u8> {
    // Schema WeaponDNAM: animation type at 0, count at 42, effect_mod1 at 140,
    // value_a_mod1 at 152, value_b_mod1 at 184.
    let mut dnam = vec![0; 204];
    dnam[..4].copy_from_slice(&3u32.to_le_bytes());
    dnam[42] = 1;
    dnam[140..144].copy_from_slice(&effect.to_le_bytes());
    dnam[152..156].copy_from_slice(&a.to_le_bytes());
    dnam[184..188].copy_from_slice(&b.to_le_bytes());
    let data = [0i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 1f32.to_le_bytes().to_vec(), 20i16.to_le_bytes().to_vec(), vec![6]].concat();
    record(b"WEAP", 0, id.0, &[sub(b"EDID", z(name)), sub(b"DNAM", dnam), sub(b"DATA", data), sub(b"NAM0", AMMO.0.to_le_bytes().to_vec())])
}
fn amef(id: FormId, name: &str, kind: u32, op: u32, value: f32) -> Vec<u8> {
    record(b"AMEF", 0, id.0, &[sub(b"EDID", z(name)), sub(b"DATA", [kind.to_le_bytes(), op.to_le_bytes(), value.to_le_bytes()].concat())])
}
fn plugin() -> fnv_esm::Plugin {
    let header = record(b"TES4", 1, 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0u32.to_le_bytes(), 0x1000u32.to_le_bytes()].concat())]);
    // Slot 1: the record's Increase Clip Capacity +5 on GUN; Increase Weapon Damage +5
    // on AUTHORED_GUN.
    let weapons = [gun(GUN, "SessionGun", 2, 5.0, 0.0), gun(AUTHORED_GUN, "AuthoredGun", 1, 5.0, 0.0)].concat();
    let ammo = record(b"AMMO", 0, AMMO.0, &[sub(b"EDID", z("SessionAmmo")), sub(b"RCIL", AMEF.0.to_le_bytes().to_vec())]);
    // Damage Mod × 1.5 in the record; AUTHORED_AMEF is Damage Mod × 2.
    let effects = [amef(AMEF, "SessionEffect", 0, 1, 1.5), amef(AUTHORED_AMEF, "AuthoredEffect", 0, 1, 2.0)].concat();
    let body = [header, group(b"WEAP", &weapons), group(b"AMMO", &ammo), group(b"AMEF", &effects)].concat();
    fnv_esm::Plugin::parse(&body, "SessionEffects.esm".into()).unwrap()
}

struct Fixture {
    state: ScriptState,
    forms: CombatForms,
}

fn fixture() -> Fixture {
    let plugins = Box::leak(vec![plugin()].into_boxed_slice());
    let state = ScriptState::over_plugins(plugins);
    let lo = fnv_esm::LoadOrder::new(plugins).unwrap();
    let schema = fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap();
    Fixture { state, forms: CombatForms::build(&lo, &schema) }
}

impl Fixture {
    fn game(&self) -> &fnv_game::Game<'_> {
        &self.state.rt.as_ref().unwrap().game
    }
    fn run(&mut self, body: &str) -> XVal {
        let game = &mut self.state.rt.as_mut().unwrap().game;
        game.run_query(&format!("Begin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"))
    }
    fn num(&mut self, expr: &str) -> f32 {
        match self.run(&format!("SetFunctionValue ({expr})")) {
            XVal::Num(n) => n as f32,
            v => panic!("{expr}: {v:?}"),
        }
    }
    fn effects(&self) -> Vec<fnv_combat::data::AmmoEffect> {
        let ids = &self.forms.ammo[&AMMO].effects;
        assert_eq!(ids, &vec![AMEF], "the ammunition names its effect");
        session_effects::ammo_effects(&self.forms, ids, Some(self.game()))
    }
}

fn dealt(w: &WeaponStats, effects: &[&fnv_combat::data::AmmoEffect]) -> f32 {
    let h = HitInput { weapon: w, projectiles: 1, condition: 1.0, ammo_effects: effects, part: HitPart::default(), power: 1.0 };
    damage::hit(&Rules::defaults(), &CombatTuning::default(), &h, &Attacker::default(), &Target::default(), &NoPerks, &NoPerks, 1.0).dealt
}

#[test]
fn ammo_effect_changed_by_script_changes_the_effect_and_the_damage() {
    let mut f = fixture();
    let w = f.forms.weapons[&GUN].clone();
    // No script change: the record's effect, as before.
    let record = f.effects();
    assert_eq!((record[0].kind.as_deref(), record[0].operation.as_deref(), record[0].value), (Some("Damage Mod"), Some("Multiply"), 1.5));
    let record_damage = dealt(&w, &record.iter().collect::<Vec<_>>());

    // One111: trait 2 the value [documented: SetAmmoEffectTraitNumericAlt].
    assert_eq!(f.run("SetFunctionValue (SetAmmoEffectTraitNumericAlt SessionEffect 2 2)"), XVal::Num(1.0));
    let session = f.effects();
    assert_eq!((session[0].kind.as_deref(), session[0].operation.as_deref(), session[0].value), (Some("Damage Mod"), Some("Multiply"), 2.0));
    assert_eq!(session[0].edid.as_deref(), Some("SessionEffect"), "the record's name kept");
    let session_damage = dealt(&w, &session.iter().collect::<Vec<_>>());
    assert_ne!(session_damage, record_damage);
    // The damage is the one of an effect authored with those traits.
    let authored = &f.forms.ammo_effects[&AUTHORED_AMEF];
    assert_eq!(session_damage, dealt(&w, &[authored]));
    // And the effect applies as ApplyAmmoEffects says it does (the script's view).
    let script = f.num("ApplyAmmoEffects SessionAmmo 0 10");
    assert_eq!(damage::apply_effects(10.0, &session.iter().collect::<Vec<_>>(), "Damage Mod"), script);
    assert_eq!(script, 20.0);

    // Trait 1 the operation, 0 the type: Damage Mod + 2, then DT Mod (no damage change).
    f.run("SetAmmoEffectTraitNumericAlt SessionEffect 1 0");
    let add = f.effects();
    assert_eq!(add[0].operation.as_deref(), Some("Add"));
    assert_eq!(damage::apply_effects(10.0, &add.iter().collect::<Vec<_>>(), "Damage Mod"), 12.0);
    f.run("SetAmmoEffectTraitNumericAlt SessionEffect 0 2");
    let dt = f.effects();
    assert_eq!(dt[0].kind.as_deref(), Some("DT Mod"));
    // Add 2 to the target's DT: 2 less damage.
    assert_eq!(dealt(&w, &dt.iter().collect::<Vec<_>>()), dealt(&w, &[]) - 2.0, "the DT Mod applies, not the Damage Mod");
    // One111's extra types (6–9) have no combat kind: nothing applied.
    f.run("SetAmmoEffectTraitNumericAlt SessionEffect 0 7");
    assert_eq!(f.effects()[0].kind, None);
}

#[test]
fn weapon_mod_effect_changed_by_script_changes_the_figures_and_the_damage() {
    let mut f = fixture();
    // No script change: the record's mod (Increase Clip Capacity), damage untouched.
    let record = session_effects::modded(&f.forms, GUN, 1, Some(f.game())).unwrap();
    assert_eq!(record.base_damage, 20);
    assert_eq!(record.clip_size, f.forms.weapons[&GUN].clip_size + 5);
    assert_eq!(session_effects::modded(&f.forms, GUN, 1, None).unwrap().base_damage, record.base_damage, "no game, the record");

    // One111: slot 1 to Increase Weapon Damage (code 1) [documented: SetWeaponItemModEffectAlt].
    assert_eq!(f.run("SetFunctionValue (SetWeaponItemModEffectAlt SessionGun 1 1)"), XVal::Num(1.0));
    assert_eq!(f.num("GetWeaponItemModEffect 1 SessionGun"), 1.0, "the getter reads the change");
    let session = session_effects::modded(&f.forms, GUN, 1, Some(f.game())).unwrap();
    assert_eq!(session.base_damage, 25);
    assert_eq!(session.clip_size, f.forms.weapons[&GUN].clip_size, "the record's effect no longer applies");
    // The figures and damage of a gun authored with that mod.
    let authored = session_effects::modded(&f.forms, AUTHORED_GUN, 1, None).unwrap();
    assert_eq!(session.base_damage, authored.base_damage);
    assert_eq!(dealt(&session, &[]), dealt(&authored, &[]));
    assert!(dealt(&session, &[]) > dealt(&record, &[]));
    // The mod off (flags 0): the unmodded weapon, whatever the script set.
    assert_eq!(session_effects::modded(&f.forms, GUN, 0, Some(f.game())).unwrap().base_damage, 20);

    // SetWeaponItemModValue2: Split Beam (12) takes value B as its spread multiplier
    // [documented: GECK wiki Weapon Mod Effects; WeaponStats::modded].
    f.run("SetWeaponItemModEffectAlt SessionGun 1 12\nSetWeaponItemModValue2 SessionGun 1 0.5");
    assert_eq!(f.num("GetWeaponItemModValue2 1 SessionGun"), 0.5);
    let mut base = f.forms.weapons[&GUN].clone();
    base.min_spread = 2.0;
    f.forms.weapons.insert(GUN, base);
    let split = session_effects::modded(&f.forms, GUN, 1, Some(f.game())).unwrap();
    assert_eq!(split.min_spread, 1.0);
    assert_eq!(split.projectile_count, 6, "value A (5) more projectiles");
    assert_eq!(split.split_beam_mult, Some(1.3));
    assert!((dealt(&split, &[]) - 1.3 * dealt(&f.forms.weapons[&GUN], &[])).abs() < 1e-3, "Split Beam's damage multiplier");
}
