//! The prompt name's height follows its wrapped lines (#6229): a long container name the
//! name tile wraps is as tall as it is drawn, so what stands under it by that height (the
//! `[EMPTY]` line, a mod's weight row) is clear of its second line.

use super::*;
use bevy::ecs::system::SystemState;
use fnv_ui::MemSource;

const LONG: &str = "Sunset Sarsaparilla Crate";

/// Font 7 read (a picture), font 1 a stand-in when `stand_in` (no picture).
fn with_fonts(stand_in: bool, test: impl FnOnce(&mut FontKit<'_>)) {
    let mut world = World::new();
    let mut fonts = TileFonts::default();
    fonts.faces.insert(7, Face { font: plain_font(42.0, 10.0), image: (!stand_in).then(|| (Handle::default(), Vec2::ONE)), vector: None });
    world.insert_resource(fonts);
    world.init_resource::<Assets<Image>>();
    let mut state = SystemState::<FontKit>::new(&mut world);
    test(&mut state.get_mut(&mut world).unwrap());
}

/// A HUD with the prompt's `Info` and its code-made copies (`fnv_game::ui_hud::build`),
/// the centred text template's own traits `traits` (synthetic, not the game's file).
fn hud(traits: &str) -> Ui {
    let source = MemSource::default().with("hud.xml", &format!(r#"
        <menu name="HUDMainMenu">
            <template name="template_justify_center_text"><text name="justify_center_text">{traits}</text></template>
            <rect name="Info"><width>320</width><height>80</height></rect>
        </menu>
    "#));
    let mut ui = Ui::new();
    ui.load_menu(&source, "hud.xml").unwrap();
    fnv_game::ui_hud::build(&mut ui);
    ui.update();
    ui
}

fn lines(name: &str, wrap: f32) -> usize {
    plain_font(42.0, 10.0).lines(name, Some(wrap)).len()
}

#[test]
fn a_long_name_the_tile_wraps_is_as_tall_as_its_lines() {
    let ui = hud("<font>7</font><wrapwidth>200</wrapwidth>");
    assert!(fnv_game::ui_hud::prompt_name_tile(&ui).is_some(), "the name tile is the third centred copy");
    // Ten units an advance: "Sunset Sarsaparilla" fits in 200, "Crate" goes under it.
    assert_eq!((lines("Crate", 200.0), lines(LONG, 200.0)), (1, 2));
    with_fonts(false, |kit| {
        let font = plain_font(42.0, 10.0);
        let short = kit.prompt_name_height(&ui, "Crate").unwrap();
        let long = kit.prompt_name_height(&ui, LONG).unwrap();
        assert_eq!(short, f64::from(tallest_glyph(&font)));
        assert_eq!(long, short + f64::from(line_pitch(7, &font)), "one pitch more for the second line");
        assert_eq!(long, measure(&font, 7, LONG, Some(200.0)).1);
        // What the HUD used before: one line for any name without a line break.
        assert!(long > 42.0, "the wrapped name is taller than one line");
    });
}

#[test]
fn a_name_that_fits_or_a_tile_that_does_not_wrap_stays_one_line() {
    for traits in ["<font>7</font>", "<font>7</font><wrapwidth>0</wrapwidth>", "<font>7</font><wrapwidth>400</wrapwidth>"] {
        let ui = hud(traits);
        with_fonts(false, |kit| {
            let one = f64::from(tallest_glyph(&plain_font(42.0, 10.0)));
            assert_eq!(kit.prompt_name_height(&ui, LONG), Some(one), "{traits}");
            assert_eq!(kit.prompt_name_height(&ui, "Crate"), Some(one), "{traits}");
        });
    }
}

#[test]
fn a_name_tile_without_a_font_measures_in_the_prompts_font_7() {
    let ui = hud("<wrapwidth>200</wrapwidth>");
    with_fonts(false, |kit| {
        let font = plain_font(42.0, 10.0);
        assert_eq!(kit.prompt_name_height(&ui, LONG), Some(measure(&font, 7, LONG, Some(200.0)).1));
    });
}

#[test]
fn without_the_tile_or_the_games_font_the_caller_keeps_its_rule() {
    with_fonts(false, |kit| {
        let mut ui = Ui::new();
        let source = MemSource::default().with("hud.xml", r#"<menu name="HUDMainMenu"><rect name="Info"/></menu>"#);
        ui.load_menu(&source, "hud.xml").unwrap();
        assert_eq!(kit.prompt_name_height(&ui, LONG), None, "no name tile");
        assert_eq!(kit.prompt_name_height(&Ui::new(), LONG), None, "no HUD");
    });
    let ui = hud("<font>7</font><wrapwidth>200</wrapwidth>");
    with_fonts(true, |kit| assert_eq!(kit.prompt_name_height(&ui, LONG), None, "a stand-in font writes no height"));
}
