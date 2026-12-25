use crate::files::read_bounded_handle;
use anyhow::{ensure, Context, Result};
use fnv_vfs::anchored::AnchoredDir;
use std::{collections::BTreeMap, ffi::OsStr, io::ErrorKind, path::Path};

pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
pub const MAX_INI_BYTES: usize = 256 * 1024;
pub const MAX_CONFIG_KEYS: usize = 128;
pub const MAX_CONFIG_KEY_BYTES: usize = 64;
pub const MAX_CONFIG_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigValue {
    Float(f64),
    Int(i64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigWidget {
    Toggle,
    Slider {
        step: f64,
        decimals: u8,
        suffix: Option<String>,
    },
    Choice(Vec<String>),
    Keybind,
    Text,
}

#[derive(Clone, Debug)]
pub struct ConfigKey {
    pub default: ConfigValue,
    pub min: Option<ConfigValue>,
    pub max: Option<ConfigValue>,
    pub description: Option<String>,
    /// Optional human-friendly label shown in Native MCM (defaults to the key name).
    pub label: Option<String>,
    /// Optional section/category heading inside the mod's Native MCM page.
    pub category: Option<String>,
    /// Optional widget hint for Native MCM (inferred from `type` + `min`/`max` when omitted).
    pub widget: Option<ConfigWidget>,
    /// Whether changing this setting requires reloading or restarting.
    pub restart_required: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ConfigSchema {
    pub keys: BTreeMap<String, ConfigKey>,
}

fn valid_value(value: &ConfigValue) -> bool {
    match value {
        ConfigValue::Float(v) => v.is_finite(),
        ConfigValue::Text(s) => s.len() <= MAX_CONFIG_TEXT_BYTES,
        _ => true,
    }
}

fn at_least(value: &ConfigValue, min: &ConfigValue) -> bool {
    match (value, min) {
        (ConfigValue::Float(v), ConfigValue::Float(m)) => v >= m,
        (ConfigValue::Int(v), ConfigValue::Int(m)) => v >= m,
        _ => false,
    }
}

impl ConfigKey {
    fn contains(&self, value: &ConfigValue) -> bool {
        valid_value(value)
            && self.min.as_ref().is_none_or(|min| at_least(value, min))
            && self.max.as_ref().is_none_or(|max| at_least(max, value))
    }

    fn parse_ini(&self, text: &str) -> Option<ConfigValue> {
        let value = match self.default {
            ConfigValue::Float(_) => ConfigValue::Float(text.parse().ok()?),
            ConfigValue::Int(_) => ConfigValue::Int(text.parse().ok()?),
            ConfigValue::Bool(_) => ConfigValue::Bool(match text {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return None,
            }),
            ConfigValue::Text(_) => ConfigValue::Text(text.to_owned()),
        };
        self.contains(&value).then_some(value)
    }
}

impl ConfigSchema {
    /// Each top-level table is a setting with type, default and optional metadata.
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.len() <= MAX_CONFIG_BYTES,
            "config.toml exceeds its byte limit"
        );
        let raw: toml::Table = toml::from_str(text)?;
        ensure!(raw.len() <= MAX_CONFIG_KEYS, "too many settings");
        let mut keys = BTreeMap::new();
        for (key, row) in raw {
            ensure!(
                !key.is_empty()
                    && key.len() <= MAX_CONFIG_KEY_BYTES
                    && key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
                "invalid config key {key:?}"
            );
            let row = row
                .as_table()
                .with_context(|| format!("{key}: expected a table"))?;
            let kind = row
                .get("type")
                .and_then(toml::Value::as_str)
                .context("missing config type")?;
            let typed = |value: &toml::Value| {
                let value = match kind {
                    "float" => ConfigValue::Float(
                        value
                            .as_float()
                            .or_else(|| value.as_integer().map(|i| i as f64))?,
                    ),
                    "int" => ConfigValue::Int(value.as_integer()?),
                    "bool" => ConfigValue::Bool(value.as_bool()?),
                    "text" => ConfigValue::Text(value.as_str()?.to_owned()),
                    _ => return None,
                };
                valid_value(&value).then_some(value)
            };
            let field = |name: &str| {
                row.get(name)
                    .map(|value| typed(value).with_context(|| format!("{key}: invalid {name}")))
                    .transpose()
            };
            let opt_str = |name: &str, max_bytes: usize| -> Result<Option<String>> {
                row.get(name)
                    .map(|v| {
                        v.as_str()
                            .filter(|s| s.len() <= max_bytes)
                            .map(str::to_owned)
                            .with_context(|| format!("{key}: invalid {name}"))
                    })
                    .transpose()
            };
            let description = opt_str("description", MAX_CONFIG_TEXT_BYTES)?;
            let label = opt_str("label", 128)?;
            let category = opt_str("category", 128)?;
            let restart_required = row
                .get("restart_required")
                .map(|v| v.as_bool().with_context(|| format!("{key}: invalid restart_required")))
                .transpose()?
                .unwrap_or(false);
            let widget = match row.get("widget").and_then(toml::Value::as_str) {
                None => None,
                Some("toggle") => Some(ConfigWidget::Toggle),
                Some("keybind") => Some(ConfigWidget::Keybind),
                Some("text") => Some(ConfigWidget::Text),
                Some("slider") => {
                    let step = row
                        .get("step")
                        .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                        .filter(|s| s.is_finite() && *s > 0.0)
                        .unwrap_or(if kind == "int" { 1.0 } else { 0.1 });
                    let decimals = row
                        .get("decimals")
                        .and_then(toml::Value::as_integer)
                        .map(|d| d.clamp(0, 4) as u8)
                        .unwrap_or(if kind == "int" { 0 } else { 2 });
                    let suffix = opt_str("suffix", 32)?;
                    Some(ConfigWidget::Slider { step, decimals, suffix })
                }
                Some("choice") => {
                    let choices = row
                        .get("choices")
                        .and_then(toml::Value::as_array)
                        .with_context(|| format!("{key}: choice widget requires choices array"))?
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| s.len() <= 128)
                                .map(str::to_owned)
                                .with_context(|| format!("{key}: invalid choice entry"))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    ensure!(!choices.is_empty(), "{key}: choices array cannot be empty");
                    Some(ConfigWidget::Choice(choices))
                }
                Some(other) => anyhow::bail!("{key}: unknown widget {other:?}"),
            };
            let setting = ConfigKey {
                default: field("default")?.with_context(|| format!("{key}: missing default"))?,
                min: field("min")?,
                max: field("max")?,
                description,
                label,
                category,
                widget,
                restart_required,
            };
            ensure!(
                setting.contains(&setting.default),
                "{key}: default violates bounds"
            );
            keys.insert(key, setting);
        }
        Ok(Self { keys })
    }

    pub(crate) fn read(anchor: &AnchoredDir) -> Result<Self> {
        let (file, meta) = match anchor.open_file(OsStr::new("config.toml"), true) {
            Ok(handle) => handle,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        Self::parse(std::str::from_utf8(&read_bounded_handle(
            file,
            meta,
            MAX_CONFIG_BYTES,
        )?)?)
    }

    pub(crate) fn values(&self, id: &str, ini: &str) -> BTreeMap<String, ConfigValue> {
        let mut values: BTreeMap<_, _> = self
            .keys
            .iter()
            .map(|(key, setting)| (key.clone(), setting.default.clone()))
            .collect();
        if ini.len() > MAX_INI_BYTES {
            return values;
        }
        let mut inside = false;
        for line in ini.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) == Some(id);
            } else if inside && !line.starts_with([';', '#']) {
                if let Some((key, text)) = line.split_once('=') {
                    let key = key.trim();
                    if let Some(setting) = self.keys.get(key) {
                        values.insert(
                            key.to_owned(),
                            setting
                                .parse_ini(text.trim())
                                .unwrap_or_else(|| setting.default.clone()),
                        );
                    }
                }
            }
        }
        values
    }
}

pub(crate) fn overrides(home: &Path) -> String {
    let bytes = AnchoredDir::open(home)
        .and_then(|dir| dir.open_file(OsStr::new("codemods.ini"), true))
        .and_then(|(file, meta)| read_bounded_handle(file, meta, MAX_INI_BYTES));
    match bytes {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => {
            tracing::warn!("code-mod settings unavailable: {e}");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn overrides_reject_linked_paths_and_enforce_the_handle_limit() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        fs::create_dir(&home).unwrap();
        let file = home.join("codemods.ini");
        assert!(overrides(&home).is_empty());

        let config = "[bounty]\ncap_threshold=4\n";
        fs::write(&file, config).unwrap();
        assert_eq!(overrides(&home), config);
        let linked_home = temp.path().join("linked-home");
        crate::files::link_dir(&home, &linked_home);
        assert!(overrides(&linked_home).is_empty());

        let outside = temp.path().join("outside.ini");
        fs::rename(&file, &outside).unwrap();
        fs::hard_link(&outside, &file).unwrap();
        assert!(overrides(&home).is_empty());
        fs::remove_file(&file).unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &file).unwrap();
            assert!(overrides(&home).is_empty());
            fs::remove_file(&file).unwrap();
        }

        fs::write(&file, vec![b'x'; MAX_INI_BYTES]).unwrap();
        assert_eq!(overrides(&home).len(), MAX_INI_BYTES);
        fs::write(&file, vec![b'x'; MAX_INI_BYTES + 1]).unwrap();
        assert!(overrides(&home).is_empty());
    }

    #[test]
    fn parses_optional_native_mcm_metadata_without_breaking_legacy_configs() {
        let legacy = r#"
[cap_threshold]
type = "int"
default = 4
min = 1
max = 10
"#;
        let schema = ConfigSchema::parse(legacy).unwrap();
        let k = &schema.keys["cap_threshold"];
        assert!(k.label.is_none());
        assert!(k.category.is_none());
        assert!(k.widget.is_none());
        assert!(!k.restart_required);

        let rich = r#"
[fov]
type = "float"
default = 85.0
min = 60.0
max = 120.0
label = "First-Person FOV"
category = "Camera"
widget = "slider"
step = 2.5
decimals = 1
suffix = " deg"
restart_required = true

[mode]
type = "text"
default = "Auto"
label = "HUD Mode"
widget = "choice"
choices = ["Off", "Auto", "Always"]
"#;
        let schema = ConfigSchema::parse(rich).unwrap();
        let fov = &schema.keys["fov"];
        assert_eq!(fov.label.as_deref(), Some("First-Person FOV"));
        assert_eq!(fov.category.as_deref(), Some("Camera"));
        assert!(fov.restart_required);
        assert_eq!(
            fov.widget,
            Some(ConfigWidget::Slider {
                step: 2.5,
                decimals: 1,
                suffix: Some(" deg".into()),
            })
        );
        let mode = &schema.keys["mode"];
        assert_eq!(
            mode.widget,
            Some(ConfigWidget::Choice(vec!["Off".into(), "Auto".into(), "Always".into()]))
        );
    }
}
