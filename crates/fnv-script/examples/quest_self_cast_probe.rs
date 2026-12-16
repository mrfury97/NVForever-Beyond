//! Build the authored quest self-cast timing fixture for `quest_self_cast_timing.steps.json`.

use fnv_script::FunctionTable;
use fnv_script::compile::{Env, FormInfo, compile};
use fnv_script::unit::{RefSlot, VarDecl};
use std::{fs, path::Path};

const FORMS: &[(&str, u32, [u8; 4])] = &[
    ("PlayerRef", 0x14, *b"ACHR"),
    ("NVFTimingGameSpell", 0x01000806, *b"SPEL"),
    ("NVFTimingMenuSpell", 0x01000807, *b"SPEL"),
    ("NVFTimingMessage", 0x01000808, *b"MESG"),
    ("NVFTimingPhase", 0x01000810, *b"GLOB"),
    ("NVFTimingMarker", 0x01000811, *b"GLOB"),
    ("NVFTimingGameInline", 0x01000812, *b"GLOB"),
    ("NVFTimingGameSaw", 0x01000813, *b"GLOB"),
    ("NVFTimingGameCount", 0x01000814, *b"GLOB"),
    ("NVFTimingGameBlock", 0x01000815, *b"GLOB"),
    ("NVFTimingGameNext", 0x01000816, *b"GLOB"),
    ("NVFTimingMenuInline", 0x01000817, *b"GLOB"),
    ("NVFTimingMenuSaw", 0x01000818, *b"GLOB"),
    ("NVFTimingMenuCount", 0x01000819, *b"GLOB"),
];
struct Forms;
impl Env for Forms {
    fn form(&self, name: &str) -> Option<FormInfo> {
        FORMS
            .iter()
            .find(|(n, _, _)| n.eq_ignore_ascii_case(name))
            .map(|&(_, form, sig)| FormInfo { form, sig })
    }
    fn info(&self, form: u32) -> Option<FormInfo> {
        self.form(&self.editor_id(form)?)
    }
    fn editor_id(&self, form: u32) -> Option<String> {
        FORMS
            .iter()
            .find(|(_, id, _)| *id == form)
            .map(|&(n, _, _)| n.to_owned())
    }
    fn local_form(&self, id: u32) -> Option<u32> {
        Some(id)
    }
    fn script_vars(&self, _: u32) -> Option<Vec<VarDecl>> {
        None
    }
}
fn numbers(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}
fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}
fn sub(k: &[u8; 4], v: &[u8]) -> Vec<u8> {
    [
        k.as_slice(),
        &u16::try_from(v.len()).unwrap().to_le_bytes(),
        v,
    ]
    .concat()
}
fn rec(k: &[u8; 4], id: u32, v: Vec<Vec<u8>>) -> Vec<u8> {
    let body = v.concat();
    [
        k.as_slice(),
        &numbers(&[body.len() as u32, 0, id, 0, 15]),
        &body,
    ]
    .concat()
}
fn top(k: &[u8; 4], v: Vec<Vec<u8>>) -> Vec<u8> {
    let body = v.concat();
    [
        b"GRUP".as_slice(),
        &((24 + body.len()) as u32).to_le_bytes(),
        k,
        &[0; 12],
        &body,
    ]
    .concat()
}
fn named(k: &[u8; 4], id: u32, n: &str, mut fields: Vec<Vec<u8>>) -> Vec<u8> {
    fields.insert(0, sub(b"EDID", &z(n)));
    rec(k, id, fields)
}
fn scpt(id: u32, kind: u16, name: &str, path: &Path, t: &FunctionTable) -> Vec<u8> {
    let source = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let c = compile(&source, t, &Forms, None);
    assert!(c.errors().next().is_none(), "{:?}", c.diags);
    assert!(c.variables.is_empty());
    let mut fields = vec![
        sub(
            b"SCHR",
            &numbers(&[
                0,
                c.refs.len() as u32,
                c.bytes.len() as u32,
                0,
                kind as u32 | 0x10000,
            ]),
        ),
        sub(b"SCDA", &c.bytes),
        sub(b"SCTX", &z(&source)),
    ];
    for r in c.refs {
        let RefSlot::Form(id) = r else {
            panic!("unexpected {r:?}")
        };
        fields.push(sub(b"SCRO", &id.to_le_bytes()));
    }
    named(b"SCPT", id, name, fields)
}
fn effect(id: u32, script: u32, name: &str) -> Vec<u8> {
    let mut data = [0; 18];
    data[0] = 0x0b10;
    data[2] = script;
    data[3] = u32::MAX;
    data[4] = u32::MAX;
    data[16] = 1;
    data[17] = u32::MAX;
    named(
        b"MGEF",
        id,
        name,
        vec![sub(b"FULL", &z(name)), sub(b"DATA", &numbers(&data))],
    )
}
fn spell(id: u32, effect: u32, name: &str) -> Vec<u8> {
    named(
        b"SPEL",
        id,
        name,
        vec![
            sub(b"FULL", &z(name)),
            sub(b"SPIT", &numbers(&[0, 0, 0, 0x61])),
            sub(b"EFID", &numbers(&[effect])),
            sub(b"EFIT", &numbers(&[0, 0, 1, 0, u32::MAX])),
        ],
    )
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let [_, variant, output] = args.as_slice() else {
        eprintln!("Usage: quest_self_cast_probe <original|block-order> <output.esp>");
        std::process::exit(2);
    };
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = workspace.join("tools/capture/jobs/v11");
    let quest = match variant.to_str() {
        Some("original") => "quest_self_cast_timing.gek",
        Some("block-order") => "quest_game_mode_boundary.gek",
        _ => {
            eprintln!("Unknown observer variant. Use original or block-order.");
            std::process::exit(2);
        }
    };
    let t = FunctionTable::load(&workspace.join("schemas/script/functions.json")).unwrap();
    let globals: Vec<_> = FORMS
        .iter()
        .filter(|(_, _, s)| s == b"GLOB")
        .map(|&(n, id, _)| {
            named(
                b"GLOB",
                id,
                n,
                vec![sub(b"FNAM", b"f"), sub(b"FLTV", &0.0f32.to_le_bytes())],
            )
        })
        .collect();
    let out = [
        rec(
            b"TES4",
            0,
            vec![
                sub(b"HEDR", &numbers(&[1.34f32.to_bits(), 25, 0x81a])),
                sub(b"MAST", &z("FalloutNV.esm")),
                sub(b"DATA", &[0; 8]),
            ],
        ),
        top(b"GLOB", globals),
        top(
            b"MGEF",
            vec![
                effect(0x01000804, 0x01000802, "NVFTimingGameEffect"),
                effect(0x01000805, 0x01000803, "NVFTimingMenuEffect"),
            ],
        ),
        top(
            b"SCPT",
            vec![
                scpt(0x01000801, 1, "NVFTimingQuestScript", &root.join(quest), &t),
                scpt(
                    0x01000802,
                    0x100,
                    "NVFTimingGameScript",
                    &root.join("quest_game_effect.gek"),
                    &t,
                ),
                scpt(
                    0x01000803,
                    0x100,
                    "NVFTimingMenuScript",
                    &root.join("quest_menu_effect.gek"),
                    &t,
                ),
            ],
        ),
        top(
            b"SPEL",
            vec![
                spell(0x01000806, 0x01000804, "NVFTimingGameSpell"),
                spell(0x01000807, 0x01000805, "NVFTimingMenuSpell"),
            ],
        ),
        top(
            b"QUST",
            vec![named(
                b"QUST",
                0x01000800,
                "NVFTimingQuest",
                vec![
                    sub(b"SCRI", &numbers(&[0x01000801])),
                    sub(b"DATA", &[1, 50, 0, 0, 0xcd, 0xcc, 0xcc, 0x3d]),
                ],
            )],
        ),
        top(
            b"MESG",
            vec![named(
                b"MESG",
                0x01000808,
                "NVFTimingMessage",
                vec![
                    sub(b"DESC", &z("Quest timing probe")),
                    sub(b"INAM", &numbers(&[0])),
                    sub(b"DNAM", &numbers(&[1])),
                    sub(b"ITXT", &z("OK")),
                ],
            )],
        ),
    ]
    .concat();
    fs::write(output, out).expect("write observer ESP");
}
