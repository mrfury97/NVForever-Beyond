//! The known-crash rule of Blend meshes into ground (`mesh-terrain-blend`, #8607), a stopgap until
//! the pass that hangs is found: the game keeps the blend off on the cards and drivers it is known
//! to lose the graphics device on, and greys its row with the reason. Built as the ray-traced
//! rows' rule (#8069, rtgi_volume/admit.rs): the same answers, page words and player's key,
//! `rt-ignore-known-crash=1` in NVForever.ini. The cards, the driver versions and the evidence for
//! each are in nvf_settings_layout `known_crash::mesh_blend`, which the launcher's hint reads too.
//!
//! The adapter is asked once, as soon as the renderer is there ([`hear`]), before the row can turn
//! the blend on (mesh_terrain_blend.rs `follow_setting`). The test aid `NVF_PLAY_TEST_MESH_BLEND`
//! draws the blend whatever the rule says, as it does whatever the row says.
//!
//! **The crash report** [design]: a loss while the blend is on, on a card of the two generations,
//! says so in its message ([`LOSS_NOTE`]), whatever the driver: a loss on a version the rule does
//! not name yet is how it is learnt. That the blend was on is all it claims, not that it was the
//! cause.

use crate::rt_settings::{refused_note, refused_status, Answer};
use crate::rtgi_volume::{known_crash_key, DriverRule, Override, KNOWN_CRASH_KEY};
use bevy::prelude::*;
use bevy::render::renderer::RenderAdapterInfo;
use nvf_play::settings::{set_disabled_status, set_note_now};
use nvf_play::settings_layout::known_crash::mesh_blend::{self, ROW};
use std::sync::atomic::{AtomicBool, Ordering};

/// The rule's answer for the run's adapter.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlendRule {
    pub(crate) answer: DriverRule,
    /// The card is one of the two generations, whatever its driver.
    pub(crate) listed: bool,
}

impl BlendRule {
    pub(crate) fn refuses(&self) -> bool {
        self.answer == DriverRule::KnownCrash
    }
}

/// The rule for the adapter `info` describes: a Windows build (`windows`) not under Wine or Proton
/// (`wine`: the driver beneath is Linux's), a listed card and a driver the rule names; `key`: the
/// player's [`KNOWN_CRASH_KEY`] is on, which admits a named adapter and changes nothing for any other.
fn rule_of(info: &wgpu::AdapterInfo, windows: bool, wine: bool, key: bool) -> BlendRule {
    let listed = mesh_blend::listed(info.vendor, info.device);
    let named = windows && !wine && listed && mesh_blend::driver_named(&info.driver_info);
    let answer = match (named, key) {
        (false, _) => DriverRule::Clear,
        (true, true) => DriverRule::Overridden(Override::Key),
        (true, false) => DriverRule::KnownCrash,
    };
    BlendRule { answer, listed }
}

/// The line to log for the adapter, if the rule names it.
fn line_of(rule: &BlendRule, info: &wgpu::AdapterInfo) -> Option<String> {
    let adapter = format!("{}, driver {}", info.name, info.driver_info);
    match rule.answer {
        DriverRule::Clear => None,
        DriverRule::KnownCrash => Some(format!("mesh terrain blend: off on this graphics driver for a known crash ({adapter}, issue #8607); the row turns nothing on")),
        DriverRule::Overridden(_) => Some(format!(
            "mesh terrain blend: the known-crash rule (issue #8607) names this adapter ({adapter}), admitted anyway by the player's {KNOWN_CRASH_KEY}=1 in NVForever.ini, at their own risk (the device may be lost)"
        )),
    }
}

/// Ask the rule once the renderer is there; run until [`BlendRule`] is.
pub(crate) fn hear(mut commands: Commands, info: Option<Res<RenderAdapterInfo>>) {
    let Some(info) = info else { return };
    let windows = cfg!(windows);
    let rule = rule_of(&info, windows, windows && crate::wine::version().is_some(), known_crash_key());
    if let Some(line) = line_of(&rule, &info) {
        info!("{line}");
    }
    commands.insert_resource(rule);
}

/// Grey the row where the rule refuses it, as the ray-traced rows (rt_settings.rs): off, greyed with
/// the reason; stored on, still live so that it can be turned off; the note names the player's key.
pub(crate) fn grey_row(app: &mut App) {
    fn answer(w: &World) -> Answer {
        if w.get_resource::<BlendRule>().is_some_and(BlendRule::refuses) { Answer::KnownCrash } else { Answer::Unknown }
    }
    fn on(w: &World) -> bool {
        w.get_resource::<crate::graphics::Graphics>().is_some_and(|g| g.mesh_terrain_blend)
    }
    set_disabled_status(app, ROW, |w| refused_status(answer(w), on(w)));
    set_note_now(app, ROW, |w| refused_note(answer(w), on(w)));
}

/// What a crash report's message says after a loss while the blend is on, on a listed card.
pub(crate) const LOSS_NOTE: &str = "Blend meshes into ground was on, on a card with a known crash (issue #8607)";

/// Whether [`LOSS_NOTE`] holds now; read by the panic hook, so a plain atomic.
static LOSS_NOTED: AtomicBool = AtomicBool::new(false);

/// The blend turned on (`listed`: on a listed card) or off.
pub(crate) fn note_loss(listed: bool) {
    LOSS_NOTED.store(listed, Ordering::Relaxed);
}

pub(crate) fn loss_note() -> Option<&'static str> {
    LOSS_NOTED.load(Ordering::Relaxed).then_some(LOSS_NOTE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::{Graphics, Preset};
    use nvf_play::settings::Settings;

    fn adapter(vendor: u32, device: u32, driver_info: &str) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo { name: "a card".into(), vendor, device, driver_info: driver_info.into(), ..wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan) }
    }
    const AMD: u32 = crate::rtgi_volume::AMD;

    /// Each side of the rule: what the evidence names is refused, and each part of it changed
    /// alone is admitted.
    #[test]
    fn the_rule_refuses_the_adapters_of_the_evidence_alone() {
        let answer = |info: &wgpu::AdapterInfo, windows, wine| rule_of(info, windows, wine, false).answer;
        for (device, driver) in [(0x7550, "26.10.44 (LLPC)"), (0x7550, "26.11.2 (LLPC)"), (0x744c, "26.11.2 (LLPC)"), (0x7480, "26.12.1 (LLPC)"), (0x1900, "26.11.2 (LLPC)")] {
            assert_eq!(answer(&adapter(AMD, device, driver), true, false), DriverRule::KnownCrash, "{device:04x} {driver}");
        }
        let gre = adapter(AMD, 0x744c, "26.11.2 (LLPC)");
        assert_eq!(answer(&gre, true, true), DriverRule::Clear, "under Wine or Proton");
        assert_eq!(answer(&gre, false, false), DriverRule::Clear, "a Linux build");
        for (what, info) in [
            ("an RX 6600", adapter(AMD, 0x73ff, "26.11.2 (LLPC)")),
            ("another maker's", adapter(0x10de, 0x744c, "26.11.2 (LLPC)")),
            ("a later driver", adapter(AMD, 0x744c, "26.12.2 (LLPC)")),
            ("an earlier driver", adapter(AMD, 0x744c, "26.9.1 (LLPC)")),
            ("another compiler", adapter(AMD, 0x744c, "26.11.2")),
            ("Mesa's RADV", adapter(AMD, 0x744c, "Mesa 26.3.2")),
        ] {
            assert_eq!(answer(&info, true, false), DriverRule::Clear, "{what}");
            assert_eq!(line_of(&rule_of(&info, true, false, false), &info), None, "{what}: nothing said");
        }
        assert!(rule_of(&adapter(AMD, 0x744c, "26.12.2 (LLPC)"), true, false, false).listed, "a loss on a later driver is still named");
    }

    #[test]
    fn the_players_key_admits_a_named_adapter_and_changes_no_other() {
        let gre = adapter(AMD, 0x744c, "26.11.2 (LLPC)");
        let rule = rule_of(&gre, true, false, true);
        assert_eq!(rule.answer, DriverRule::Overridden(Override::Key));
        assert!(!rule.refuses());
        assert!(line_of(&rule, &gre).is_some_and(|l| l.contains("rt-ignore-known-crash=1") && l.contains("#8607")));
        assert_eq!(rule_of(&adapter(AMD, 0x73ff, "26.11.2 (LLPC)"), true, false, true).answer, DriverRule::Clear);
        let refused = line_of(&rule_of(&gre, true, false, false), &gre).expect("a line");
        assert!(refused.contains("known crash") && refused.contains("26.11.2 (LLPC)") && refused.contains("#8607"), "{refused}");
    }

    /// The page: greyed while off, live while stored on so that it can be turned off, the note
    /// naming the key; nothing changed on an adapter the rule admits, or before it is asked.
    #[test]
    fn the_row_is_greyed_with_the_reason_only_where_it_is_refused() {
        assert_eq!(ROW, crate::settings::MESH_BLEND_KEY);
        let mut app = App::new();
        app.insert_resource(Graphics::preset(Preset::Vanilla));
        crate::settings::register_graphics(&mut app);
        let shown = |app: &App| {
            let settings = app.world().resource::<Settings>();
            let i = settings.index(ROW).expect("the row");
            (settings.disabled_status(app.world(), i), settings.note_now(app.world(), i))
        };
        assert_eq!(shown(&app), (None, None), "not asked yet");
        for answer in [DriverRule::Clear, DriverRule::Overridden(Override::Key)] {
            app.insert_resource(BlendRule { answer, listed: true });
            assert_eq!(shown(&app), (None, None), "{answer:?}");
        }
        app.insert_resource(BlendRule { answer: DriverRule::KnownCrash, listed: true });
        let i = app.world().resource::<Settings>().index(ROW).unwrap();
        let (status, note) = shown(&app);
        assert_eq!(status, Some("Off on this graphics driver (known crash)"));
        assert!(note.is_some_and(|n| n.contains("rt-ignore-known-crash=1")));
        nvf_play::settings::flip(app.world_mut(), i);
        assert!(!app.world().resource::<Graphics>().mesh_terrain_blend, "a greyed row takes no edit");
        // Stored on: live, saying why it does nothing, and off for good once turned off.
        app.world_mut().resource_mut::<Graphics>().mesh_terrain_blend = true;
        let (status, note) = shown(&app);
        assert_eq!(status, None);
        assert!(note.is_some_and(|n| n.contains("does nothing") && n.contains("rt-ignore-known-crash=1")));
        assert_eq!(nvf_play::settings::flip(app.world_mut(), i), Some(false));
        assert!(shown(&app).0.is_some());
    }
}
