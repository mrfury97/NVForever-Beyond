//! #9145: a proximity trap's countdown, counted from 1 down by GetSecondsPassed ends. The
//! trap scripts (TrapBabyCarriageSCRIPT, TrapCorpseSCRIPT, TrapMailboxSCRIPT) test only
//! whether the countdown is above or below 0, so a countdown that lands on exactly 0 stalls for ever.
//! In the original the mailbox bomb went off in 4 of 4 tries [observed: capture jobs
//! o48c_mailbox_trap_try1_9145 … try4, observer check 9145].

use crate::common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::GameData;
use fnv_game::game::GameConfig;
use fnv_script::FunctionTable;
use fnv_script::compile::{Env, FormInfo, compile};
use fnv_script::unit::{RefSlot, VarDecl};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const QUEST: FormId = FormId(0x801);
const SCRIPT: u32 = 0x802;
const BEEPED: FormId = FormId(0x803);

/// The traps' countdown, with the beep as a global set to the frame it came in.
const SOURCE: &str = "scn CountdownTestScript
short armed
float fuse
Begin GameMode
  if armed == 0
    set fuse to 1
    set armed to 1
  elseif fuse > 0
    set fuse to fuse - GetSecondsPassed
  elseif fuse < 0
    if Beeped == 0
      set Beeped to 1
    endif
  endif
End
";

struct Names;

impl Env for Names {
    fn form(&self, name: &str) -> Option<FormInfo> {
        name.eq_ignore_ascii_case("Beeped").then_some(FormInfo { form: BEEPED.0, sig: *b"GLOB" })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        (form == BEEPED.0).then_some(FormInfo { form, sig: *b"GLOB" })
    }
    fn editor_id(&self, _: u32) -> Option<String> { None }
    fn local_form(&self, form: u32) -> Option<u32> { Some(form) }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> { None }
}

fn named(sig: &[u8; 4], id: u32, name: &str, fields: &[fnv_esm::raw::Subrecord]) -> Vec<u8> {
    record(sig, 0, id, &[&[sub(b"EDID", z(name))], fields].concat())
}

fn plugin(table: &FunctionTable) -> Vec<u8> {
    let compiled = compile(SOURCE, table, &Names, None);
    assert!(compiled.errors().next().is_none(), "{:?}", compiled.diags);
    let refs: Vec<_> = compiled.refs.iter().map(|r| match r {
        RefSlot::Form(id) => *id,
        other => panic!("unexpected reference {other:?}"),
    }).collect();
    let script = named(b"SCPT", SCRIPT, "TrapCountdownScript", &unit(1, &compiled.bytes, &[], &refs));
    let global = named(b"GLOB", BEEPED.0, "Beeped", &[sub(b"FNAM", vec![b's']), sub(b"FLTV", 0f32.to_le_bytes().to_vec())]);
    [
        tes4(),
        top(b"QUST", &named(b"QUST", QUEST.0, "TrapCountdownQuest", &[sub(b"SCRI", u32s(&[SCRIPT]))])),
        top(b"SCPT", &script),
        top(b"GLOB", &global),
    ]
    .concat()
}

/// Runs the countdown every frame at `fps` steady frames per second and returns the
/// frame (counted from the one that set the fuse) whose run saw it below 0.
fn frames_to_beep(fps: f64) -> Option<u32> {
    let schemas = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(schemas.join("fnv")).unwrap();
    let functions = schemas.join("script/functions.json");
    let catalogue = serde_json::from_slice(&std::fs::read(&functions).unwrap()).unwrap();
    let bytes = plugin(&FunctionTable::load(&functions).unwrap());
    let plugins = [Plugin::parse(&bytes, "TrapCountdown.esp".into()).unwrap()];
    let order = LoadOrder::new(&plugins).unwrap();
    let forms = FormStore::build(&order, &schema);
    let refs = RefTable::build(&order, &schema);
    let data = GameData::build(&order, &schema, FunctionTable::load(&functions).unwrap(), &catalogue, &refs);
    let mut game = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig { strict: true, frame_seconds: 1.0 / fps, ..Default::default() });
    game.quest(QUEST).running = true;
    // Shorter than a frame: the script runs every frame, as a reference's GameMode does.
    game.quest(QUEST).delay = Some(0.001);
    (0..(3.0 * fps) as u32).find(|_| {
        game.tick();
        game.world.global(BEEPED).unwrap() != 0.0
    })
}

#[test]
fn a_one_second_countdown_ends_under_steady_frames() {
    for fps in [30.0, 60.0, 75.0, 120.0, 144.0, 165.0] {
        let frame = frames_to_beep(fps).unwrap_or_else(|| panic!("at {fps} fps the countdown from 1 stalled (landed on 0?)"));
        // About a second after the fuse was set: the frame that took it below 0, or the
        // one after it (the run that saw it below 0).
        let seconds = f64::from(frame) / fps;
        assert!((1.0..=1.0 + 2.5 / fps).contains(&seconds), "at {fps} fps the beep came {seconds} s after the fuse was set");
    }
}
