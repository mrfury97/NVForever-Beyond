//! #9054: with the HUD drawn from its tiles, the sneak word's colour follows the word, as
//! the hand-built HUD's does: `[CAUTION]` and `[DANGER]` in the HUD's alternative colour,
//! `[HIDDEN]` and `[DETECTED]` in its own [observed: hud.md §9].

use super::{pieces, Select};
use crate::hud::Sneak;
use crate::interface;
use fnv_game::ui_hud::{self, Shown, Texts};
use fnv_ui::{MemSource, Ui};

fn plain(_font: f64, s: &str, _wrap: Option<f64>) -> (f64, f64) {
    (s.len() as f64 * 12.0, 24.0)
}

/// [design] The sneak piece as the vanilla file shapes it: the piece in the HUD's colour,
/// the word's tile with no colour of its own.
fn sneak_hud() -> (Ui, fnv_ui::TileId) {
    let src = MemSource::default().with(
        "hud.xml",
        r#"<menu name="HUDMainMenu">
          <rect name="SneakMeter"><systemcolor>&hudmain;</systemcolor>
            <text name="sneak_nif"><string> </string><alpha>0</alpha></text>
          </rect>
        </menu>"#,
    );
    let mut ui = Ui::new();
    let menu = ui.load_menu(&src, "hud.xml").unwrap();
    ui.update();
    (ui, menu)
}

/// The tile path's texts for a sneak word, as `HudTiles::texts` builds them.
fn texts(sneak: Sneak) -> Texts {
    Texts {
        radiation_word: String::new(),
        radiation_value: String::new(),
        xp_label: String::new(),
        xp_level_up: String::new(),
        needs: std::array::from_fn(|_| String::new()),
        sneak: Some(sneak.word().to_string()),
        sneak_warning: sneak.warning(),
        prompt_key: None,
        prompt_verb: None,
        target_crime: false,
        frame: Default::default(),
    }
}

fn word_colour(ui: &mut Ui, menu: fnv_ui::TileId, sneak: Sneak) -> [f32; 3] {
    ui_hud::write(ui, Shown { root: true, sneak: true, ..Default::default() }, &texts(sneak));
    ui.update();
    let (drawn, _) = pieces(ui, menu, &plain, Select::Whole { kept: &[], strip: None }, false);
    let word = ui.find_tile("HUDMainMenu/SneakMeter/sneak_nif").unwrap();
    let piece = drawn.iter().find(|p| p.tile == word).expect("the sneak word draws");
    [piece.colour[0], piece.colour[1], piece.colour[2]]
}

#[test]
fn the_tile_huds_warning_sneak_words_draw_in_the_alternative_colour() {
    let hud = interface::hud_rgb().map(|c| f32::from(c) / 255.0);
    let alt = crate::reticle::crime_colour().to_srgba();
    let alt = [alt.red, alt.green, alt.blue];
    let (mut ui, menu) = sneak_hud();
    // Each word in turn, so a warning's colour does not stay on the calm word after it.
    for (sneak, colour) in [(Sneak::Hidden, hud), (Sneak::Caution, alt), (Sneak::Danger, alt), (Sneak::Detected, hud), (Sneak::Hidden, hud)] {
        assert_eq!(word_colour(&mut ui, menu, sneak), colour, "{sneak:?}");
    }
}
