//! Synthetic HUD and UIO fixtures for the Modern Minimap compatibility rule.

use super::fixture;
use fnv_game::{ui_loading, GameConfig};
use fnv_sim::{SimConfig, World};
use fnv_ui::{MemSource, Value};

const HUD: &str = r"menus\main\hud_main_menu.xml";

#[test]
fn skips_only_the_realtime_pip_boy_map_override_without_depth_resolve() {
    assert_eq!(fnv_script::vm::plugin_version("Depth Resolve"), None);

    let f = fixture();
    let mut game = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let files = MemSource::default()
        .with(HUD, r#"<menu name="HUDMainMenu"><include src="Stentorious\ModernMinimap\Main.xml"/></menu>"#)
        .with(
            r"menus\prefabs\stentorious\modernminimap\main.xml",
            r#"<rect name="ModernMinimap"><x>100</x><visible>1</visible></rect>"#,
        )
        .with(r"menus\prefabs\stentorious\realtimepipboymap\modernminimap.xml", "<x>-15000</x><visible>0</visible>")
        .with(r"menus\prefabs\other.xml", "<y>20</y>")
        .with(
            "uio/public/patches.txt",
            r"Stentorious\RealtimePipBoyMap\ModernMinimap.xml::@Prefabs\Stentorious\ModernMinimap\Main.xml::ModernMinimap
true
Other.xml::@Prefabs\Stentorious\ModernMinimap\Main.xml::ModernMinimap
true",
        );

    ui_loading::load(&mut game, Box::new(files), [HUD.into()]);

    let ui = &game.ui_tree;
    let [realtime, other] = ui.uio.decisions.as_slice() else {
        panic!("expected both UIO entries");
    };
    assert!(!realtime.enabled);
    assert_eq!(realtime.reason, "Depth Resolve unavailable for Realtime Pip-Boy Map");
    assert_eq!(realtime.applied, 0);
    assert!(other.enabled);
    assert_eq!(other.applied, 1);
    assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/x"), Some(100.0));
    assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/visible"), Some(1.0));
    assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/y"), Some(20.0));
}

#[test]
fn leaves_the_vanilla_hud_unchanged_without_uio() {
    let f = fixture();
    let mut game = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    let files = MemSource::default().with(
        HUD,
        r#"<menu name="HUDMainMenu"><rect name="Reticle"><x>50</x><visible>1</visible></rect></menu>"#,
    );

    let report = ui_loading::load(&mut game, Box::new(files), [HUD.into()]);

    let ui = &game.ui_tree;
    assert_eq!((report.menus, report.tiles), (1, 2));
    assert!(ui.uio.decisions.is_empty());
    assert!(ui.uio.warnings.is_empty());
    let hud = ui.tile(ui.menu("HUDMainMenu").unwrap());
    let [reticle] = hud.children.as_slice() else {
        panic!("expected the original HUD's only child");
    };
    let reticle = ui.tile(*reticle);
    assert_eq!((&*reticle.kind, &*reticle.name), ("rect", "Reticle"));
    assert!(reticle.children.is_empty());
    assert_eq!(reticle.get("x"), Some(&Value::Num(50.0)));
    assert_eq!(reticle.get("visible"), Some(&Value::Num(1.0)));
}
