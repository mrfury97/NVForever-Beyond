//! Synthetic regression tests for `ui_hud` `code_copy` `<rect>` `NO_ORIGIN` marking
//! when a HUD template wraps its visual element in a `<rect>` omitting `<locus>` [design].

use fnv_game::ui_hud;
use fnv_ui::{MemSource, Ui, Value};

#[test]
fn non_locus_rect_template_meter_wrappers_mark_no_origin_while_vanilla_image_and_locus_rects_do_not() {
    // Synthetic non-locus `<rect name="meter">` wrapper whose inner `<image name="meter">`
    // copies `parent` x/y, alongside a `<rect>` template that explicitly sets `<locus>1</locus>`.
    let wrapped_xml = r#"<menu name="HUDMainMenu"><class>&hudmainmenu;</class>
      <template name="template_meter">
        <rect name="meter">
          <filename>Interface\HUD\test_tick.dds</filename>
          <tile>1</tile><width>8</width><height>20</height>
          <image name="meter">
            <filename><copy src="parent" trait="filename"/></filename>
            <tile><copy src="parent" trait="tile"/></tile>
            <width><copy src="parent" trait="width"/></width>
            <height><copy src="parent" trait="height"/></height>
            <x><copy src="parent" trait="x"/><sub>2</sub></x>
            <y><copy src="parent" trait="y"/><add>1</add></y>
          </image>
        </rect>
      </template>
      <template name="template_compass_window"><image name="compass_window"><locus>1</locus></image></template>
      <template name="template_compass_icon_group"><rect name="compass_icon_group"><locus>1</locus></rect></template>
      <rect name="HitPoints"/><rect name="ActionPoints"/><rect name="EnemyHealth"/>
    </menu>"#;
    let mut wrapped = Ui::new();
    wrapped.load_menu(&MemSource::default().with("menus/hud.xml", wrapped_xml), "menus/hud.xml").unwrap();
    ui_hud::build(&mut wrapped);
    wrapped.update();

    // (a) Omitted-`<locus>` `<rect>` wrappers receive NO_ORIGIN while child `<image name="meter">`
    // retains its own traits without receiving NO_ORIGIN.
    for path in [
        "HUDMainMenu/HitPoints/meter",
        "HUDMainMenu/ActionPoints/meter:0",
        "HUDMainMenu/ActionPoints/meter:1",
        "HUDMainMenu/EnemyHealth/meter",
    ] {
        let id = wrapped.find_tile(path).expect(path);
        assert_eq!(wrapped.tile(id).get(fnv_ui::input::NO_ORIGIN), Some(&Value::Num(1.0)), "{path}");

        let child_path = format!("{path}/meter");
        let child_id = wrapped.find_tile(&child_path).expect(&child_path);
        let child = wrapped.tile(child_id);
        assert!(child.get(fnv_ui::input::NO_ORIGIN).is_none(), "{child_path}");
        assert_eq!(child.get("tile"), Some(&Value::Num(1.0)), "{child_path}");
        assert_eq!(child.get("width"), Some(&Value::Num(8.0)), "{child_path}");
        assert_eq!(child.get("height"), Some(&Value::Num(20.0)), "{child_path}");
    }
    assert_eq!(wrapped.get_float("HUDMainMenu/HitPoints/meter/meter/x"), Some(20.0 - 2.0));
    assert_eq!(wrapped.get_float("HUDMainMenu/HitPoints/meter/meter/y"), Some(41.0 + 1.0));
    assert_eq!(
        wrapped.get_string("HUDMainMenu/HitPoints/meter/meter/filename").as_deref(),
        Some(r"Interface\HUD\test_tick.dds")
    );

    // (b) Explicit `<locus>1</locus>` `<rect>` templates and engine-owned top-level HUD containers
    // do not receive NO_ORIGIN.
    let group = wrapped.find_tile("HUDMainMenu/HitPoints/compass_window/compass_icon_group:0").unwrap();
    assert!(wrapped.tile(group).get(fnv_ui::input::NO_ORIGIN).is_none());
    for container in [
        "HUDMainMenu/HitPoints",
        "HUDMainMenu/ActionPoints",
        "HUDMainMenu/EnemyHealth",
    ] {
        let id = wrapped.find_tile(container).expect(container);
        assert!(wrapped.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{container}");
    }

    // (c) Unmodded vanilla `<image name="meter">` templates have zero NO_ORIGIN change.
    let vanilla_xml = r#"<menu name="HUDMainMenu"><class>&hudmainmenu;</class>
      <template name="template_meter"><image name="meter"><depth>17</depth><height>20</height></image></template>
      <template name="template_compass_window"><image name="compass_window"><depth>17</depth></image></template>
      <template name="template_compass_icon_group"><rect name="compass_icon_group"><depth>17</depth><y>17</y></rect></template>
      <rect name="HitPoints"/><rect name="ActionPoints"/><rect name="EnemyHealth"/>
    </menu>"#;
    let mut vanilla = Ui::new();
    vanilla.load_menu(&MemSource::default().with("menus/hud.xml", vanilla_xml), "menus/hud.xml").unwrap();
    ui_hud::build(&mut vanilla);
    vanilla.update();
    for path in [
        "HUDMainMenu/HitPoints/meter",
        "HUDMainMenu/ActionPoints/meter:0",
        "HUDMainMenu/ActionPoints/meter:1",
        "HUDMainMenu/EnemyHealth/meter",
    ] {
        let id = vanilla.find_tile(path).expect(path);
        assert!(vanilla.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{path}");
    }
}

#[test]
fn stock_compass_groups_keep_authored_locus_and_runtime_offsets() {
    // Stock-shaped [documented: installed Fallout - Misc.bsa
    // 61A2FDCFF07EDA5A19CEEA6BB9CF661B250D36A231818E33D3D23BE94F9299C2,
    // menus/prefabs/hudtemplates.xml via fnvtool]: `template_meter` root is an
    // `<image>`; both compass group rect templates set `<locus>1</locus>`
    // authored `y` 5. NVForever runtime copies set `y` 30 (icon groups) and
    // 10 (NPC group) [observed: hud.md §14.4].
    let stock_xml = r#"<menu name="HUDMainMenu"><class>&hudmainmenu;</class>
      <template name="template_meter"><image name="meter"><depth>17</depth><height>20</height></image></template>
      <template name="template_compass_window"><image name="compass_window"><locus>1</locus></image></template>
      <template name="template_compass_icon_group"><rect name="compass_icon_group"><locus>1</locus><y>5</y></rect></template>
      <template name="template_compass_npc_icon_group"><rect name="compass_npc_icon_group"><locus>1</locus><y>5</y></rect></template>
      <template name="compass_npc_icon"><image name="compass_npc_icon"><locus>1</locus></image></template>
      <template name="template_compass_icon_player"><image name="compass_icon"><locus>1</locus></image></template>
      <rect name="HitPoints"/><rect name="ActionPoints"/><rect name="EnemyHealth"/>
    </menu>"#;
    let mut stock = Ui::new();
    stock.load_menu(&MemSource::default().with("menus/hud.xml", stock_xml), "menus/hud.xml").unwrap();
    ui_hud::build(&mut stock);
    stock.update();

    // Both icon groups keep authored locus (no NO_ORIGIN) and take runtime y 30;
    // the NPC group keeps locus and takes runtime y 10.
    for (path, y) in [
        ("HUDMainMenu/HitPoints/compass_window/compass_icon_group:0", 30.0),
        ("HUDMainMenu/HitPoints/compass_window/compass_icon_group:1", 30.0),
        ("HUDMainMenu/HitPoints/compass_window/compass_npc_icon_group", 10.0),
    ] {
        let id = stock.find_tile(path).expect(path);
        assert!(stock.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{path}");
        assert_eq!(stock.get_float(&format!("{path}/y")), Some(y), "{path}");
        assert_eq!(stock.tile(id).get("locus"), Some(&Value::Num(1.0)), "{path}");
    }
    // Children of the stock groups are likewise unmarked.
    for path in [
        "HUDMainMenu/HitPoints/compass_window/compass_icon_group:0/compass_icon",
        "HUDMainMenu/HitPoints/compass_window/compass_npc_icon_group/compass_npc_icon:0",
        "HUDMainMenu/HitPoints/compass_window/compass_npc_icon_group/compass_npc_icon:9",
    ] {
        let id = stock.find_tile(path).expect(path);
        assert!(stock.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{path}");
    }
    // Stock `<image>` meters are unmarked too.
    for path in [
        "HUDMainMenu/HitPoints/meter",
        "HUDMainMenu/ActionPoints/meter:0",
        "HUDMainMenu/EnemyHealth/meter",
    ] {
        let id = stock.find_tile(path).expect(path);
        assert!(stock.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{path}");
    }
}

#[test]
fn omitted_locus_compass_rect_outside_meter_template_is_scope_control() {
    // Scope control [design, #7014]: an omitted-locus compass rect whose child
    // copies parent x/y would have matched the old every-locus-less-rect
    // selector, but it is NOT a `template_meter` subtree, so it must stay
    // unmarked under the narrow gate.
    let control_xml = r#"<menu name="HUDMainMenu"><class>&hudmainmenu;</class>
      <template name="template_meter"><image name="meter"><depth>17</depth><height>20</height></image></template>
      <template name="template_compass_window"><image name="compass_window"><locus>1</locus></image></template>
      <template name="template_compass_icon_group"><rect name="compass_icon_group"><y>5</y><image name="compass_icon"><x><copy src="parent" trait="x"/></x><y><copy src="parent" trait="y"/></y></image></rect></template>
      <template name="template_compass_npc_icon_group"><rect name="compass_npc_icon_group"><y>5</y></rect></template>
      <template name="compass_npc_icon"><image name="compass_npc_icon"><locus>1</locus></image></template>
      <template name="template_compass_icon_player"><image name="compass_icon"><locus>1</locus></image></template>
      <rect name="HitPoints"/><rect name="ActionPoints"/><rect name="EnemyHealth"/>
    </menu>"#;
    let mut control = Ui::new();
    control.load_menu(&MemSource::default().with("menus/hud.xml", control_xml), "menus/hud.xml").unwrap();
    ui_hud::build(&mut control);
    control.update();
    for path in [
        "HUDMainMenu/HitPoints/compass_window/compass_icon_group:0",
        "HUDMainMenu/HitPoints/compass_window/compass_icon_group:1",
        "HUDMainMenu/HitPoints/compass_window/compass_npc_icon_group",
    ] {
        let id = control.find_tile(path).expect(path);
        assert!(control.tile(id).get(fnv_ui::input::NO_ORIGIN).is_none(), "{path}");
    }
    assert_eq!(control.get_float("HUDMainMenu/HitPoints/compass_window/compass_icon_group:0/y"), Some(30.0));
    assert_eq!(control.get_float("HUDMainMenu/HitPoints/compass_window/compass_npc_icon_group/y"), Some(10.0));
}
