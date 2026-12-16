//! The voice chat rows of the settings page (Gameplay > Co-op, `settings_layout::SECTIONS`)
//! and the microphone list. The pause menu's Lobby page works the same settings
//! (`crate::lobby`).

use bevy::prelude::*;
use fnv_util::words::{tr, trf};

use super::talk::TalkMode;
use super::{VoiceChat, VoiceStatus};
use crate::settings::{add_choice_list, add_setting, set_note_now, ChoiceList, Setting, Slider};

pub const GROUP: &str = crate::pause::GROUP_MENUS;

/// How often the list of microphones is read again (seconds) while the game runs [design].
const REFRESH_SECS: f32 = 10.0;

/// The words of the choice list for a missing microphone.
const NONE: &str = "No microphone found";

fn names_of(devices: &[String]) -> Vec<String> {
    if devices.is_empty() {
        vec![NONE.to_string()]
    } else {
        devices.to_vec()
    }
}

/// The choice a saved microphone name stands for among `devices`: the name if listed, else
/// the first (the default).
pub fn chosen(device: &str, devices: &[String]) -> String {
    names_of(devices).into_iter().nth(super::capture::pick_index(device, devices)).unwrap_or_default()
}

fn take_device(w: &mut World, name: &str) -> bool {
    let mut chat = w.resource_mut::<VoiceChat>();
    let Some(i) = chat.devices.iter().position(|d| d == name) else { return false };
    // The first listed is the system's default: kept as "the default", so a new default
    // follows.
    chat.device = if i == 0 { String::new() } else { name.to_string() };
    info!("co-op voice: input device {}", if i == 0 { "the default".to_string() } else { name.to_string() });
    true
}

fn take_mode(w: &mut World, name: &str) -> bool {
    let Some(m) = TalkMode::ALL.iter().find(|m| m.name() == name) else { return false };
    info!("co-op voice: talk mode {}", m.name());
    w.resource_mut::<VoiceChat>().mode = *m;
    true
}

fn percent(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

/// The note of the Input Device row while a microphone is open: the level meter.
fn level_note(w: &World) -> Option<String> {
    let status = w.get_resource::<VoiceStatus>()?;
    let chat = w.get_resource::<VoiceChat>()?;
    if !chat.enabled {
        return None;
    }
    if let Some(e) = &status.error {
        return Some(trf("No microphone: {why}", &[("why", e)]));
    }
    status.device.as_ref()?;
    let n = (status.meter.clamp(0.0, 1.0) * 20.0).round() as usize;
    let bar = format!("{}{}", "|".repeat(n), ".".repeat(20 - n));
    let sending = if status.sending { format!(" {}", tr("Sending")) } else { String::new() };
    Some(format!("{} [{}]{}", tr("Level"), bar, sending))
}

pub fn register(app: &mut App) {
    add_setting(
        app,
        Setting {
            key: "coop-voice",
            group: GROUP,
            label: "Voice chat",
            note: "Talk to the other players by microphone, heard from your character and fading with distance. Off until you choose.",
            switches: "",
            get: |w| w.resource::<VoiceChat>().enabled,
            set: |w, on| {
                info!("co-op voice: {}", if on { "on" } else { "off" });
                w.resource_mut::<VoiceChat>().enabled = on;
                if on {
                    w.resource_mut::<VoiceChat>().devices = super::capture::input_devices();
                }
            },
            slider: None,
        },
    );
    add_choice_list(
        app,
        Setting {
            key: "coop-voice-input",
            group: GROUP,
            label: "Input device",
            note: "The microphone voice chat uses. The meter shows what it hears while voice chat is on in a co-op game.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList {
            names: |w| names_of(&w.resource::<VoiceChat>().devices),
            chosen: |w| {
                let c = w.resource::<VoiceChat>();
                chosen(&c.device, &c.devices)
            },
            pick: take_device,
            save: |w| w.resource::<VoiceChat>().device.clone(),
            // A saved name no longer listed is kept, and falls back to the default when opened.
            load: |w, text| {
                w.resource_mut::<VoiceChat>().device = text.to_string();
                true
            },
            ask_keep: false,
        },
    );
    set_note_now(app, "coop-voice-input", level_note);
    add_choice_list(
        app,
        Setting {
            key: "coop-voice-mode",
            group: GROUP,
            label: "Talk mode",
            note: "Push to Talk sends while its control is held (B at first; rebind Voice: Push to Talk in Controls). Open Mic sends while you speak.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList {
            names: |_| TalkMode::ALL.iter().map(|m| m.name().to_string()).collect(),
            chosen: |w| w.resource::<VoiceChat>().mode.name().to_string(),
            pick: take_mode,
            save: |w| w.resource::<VoiceChat>().mode.name().to_string(),
            load: take_mode,
            ask_keep: false,
        },
    );
    let slider = |get: fn(&World) -> f32, set: fn(&mut World, f32), shown: Option<fn(f32) -> String>| Slider { get, set, min: 0.0, step: 0.05, shown };
    add_setting(
        app,
        Setting::slider(
            "coop-voice-threshold",
            GROUP,
            "Open mic threshold",
            "How loud you must be for Open Mic to send, on the level meter's scale. Sending carries on a moment after you stop.",
            slider(|w| w.resource::<VoiceChat>().threshold, |w, v| w.resource_mut::<VoiceChat>().threshold = v, None),
        ),
    );
    add_setting(
        app,
        Setting::slider(
            "coop-voice-mic",
            GROUP,
            "Mic volume",
            "How loud your voice is sent: half is the microphone as it is, full is twice that.",
            slider(|w| w.resource::<VoiceChat>().mic_volume, |w, v| w.resource_mut::<VoiceChat>().mic_volume = v, Some(percent)),
        ),
    );
    add_setting(
        app,
        Setting::slider(
            "coop-voice-volume",
            GROUP,
            "Voice volume",
            "How loud the other players' voices are, before their distance. Dialogue has its own Voice volume in Sound.",
            slider(|w| w.resource::<VoiceChat>().voice_volume, |w, v| w.resource_mut::<VoiceChat>().voice_volume = v, None),
        ),
    );
    app.add_systems(Update, refresh_devices);
}

/// Reads the list of microphones at the start and every [`REFRESH_SECS`].
fn refresh_devices(time: Res<Time<Real>>, mut chat: ResMut<VoiceChat>, mut next: Local<f32>) {
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + REFRESH_SECS;
    // Only while voice chat is on or its list has never been read: listing the devices
    // for nothing is not done [design].
    if !chat.enabled && !chat.devices.is_empty() {
        return;
    }
    let listed = super::capture::input_devices();
    if chat.devices != listed {
        chat.devices = listed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_microphone_is_the_saved_one_else_the_default() {
        let devices = vec!["Default".to_string(), "Headset".to_string()];
        assert_eq!(chosen("Headset", &devices), "Headset");
        assert_eq!(chosen("", &devices), "Default");
        assert_eq!(chosen("Gone", &devices), "Default");
        assert_eq!(chosen("x", &[]), NONE);
    }

    #[test]
    fn picking_the_first_microphone_keeps_the_default() {
        let mut w = World::new();
        w.insert_resource(VoiceChat { devices: vec!["Default".into(), "Headset".into()], device: "Headset".into(), ..default() });
        assert!(take_device(&mut w, "Default"));
        assert_eq!(w.resource::<VoiceChat>().device, "");
        assert!(take_device(&mut w, "Headset"));
        assert_eq!(w.resource::<VoiceChat>().device, "Headset");
        assert!(!take_device(&mut w, "Unknown"));
    }

    #[test]
    fn modes_are_taken_by_name_only() {
        let mut w = World::new();
        w.insert_resource(VoiceChat::default());
        assert!(take_mode(&mut w, "Open Mic"));
        assert_eq!(w.resource::<VoiceChat>().mode, TalkMode::OpenMic);
        assert!(!take_mode(&mut w, "Shout"));
    }

    #[test]
    fn the_level_note_says_nothing_while_voice_chat_is_off() {
        let mut w = World::new();
        w.insert_resource(VoiceChat::default());
        w.insert_resource(VoiceStatus { device: Some("Mic".into()), meter: 0.5, ..default() });
        assert_eq!(level_note(&w), None);
        w.resource_mut::<VoiceChat>().enabled = true;
        let note = level_note(&w).expect("a meter");
        assert!(note.contains("||||||||||"), "{note}");
        w.resource_mut::<VoiceStatus>().error = Some("none".into());
        assert!(level_note(&w).unwrap().contains("none"));
    }
}
