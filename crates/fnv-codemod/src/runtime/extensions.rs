use super::{
    bridge::GuestOutput,
    gameplay::{error, trap},
    nvforever::api::{config, events, hooks, ui},
    types, Data, ErrorCode, Game, GuestCall, Host,
};
use crate::{ConfigSchema, ConfigValue, Package};
use fnv_game::code_mod::{self as game_api, Event, Hook};
use fnv_sim::FormId;
use std::{collections::BTreeMap, path::Path};
use wasmtime::component::TypedFunc;

mod dispatch;

const MAX_FILTERS: usize = 256;
const MAX_TILE_PATH_BYTES: usize = 1024;
pub(super) type HookFunc = TypedFunc<(hooks::Hook, Vec<u8>), (Vec<u8>,)>;
type GuestResult<T> = Result<T, types::Error>;

#[derive(Default)]
pub(super) struct State {
    filters: Vec<events::Filter>,
    pub(super) events_v02_mask: u32,
    pub(super) events_v03_mask: u32,
    pub(super) events_v031_mask: u32,
    pub(super) events_v04_mask: u32,
    pub(super) pre_damage_subscribed: bool,
    pub(super) hooks: u8,
    schema: ConfigSchema,
    values: BTreeMap<String, ConfigValue>,
}

impl State {
    pub(super) fn visual_config(&self) -> Self {
        Self {
            values: self.values.clone(),
            ..Self::default()
        }
    }

    pub(super) fn from_package(package: &Package, ini: &str) -> anyhow::Result<Self> {
        if !package.manifest.permissions.contains("config") {
            return Ok(Self::default());
        }
        let schema = package.config_schema()?;
        let values = schema.values(&package.manifest.id, ini);
        Ok(Self {
            schema,
            values,
            ..Self::default()
        })
    }
}

fn equal_filter(a: &events::Filter, b: &events::Filter) -> bool {
    a.kind == b.kind && a.subject == b.subject && a.form == b.form
}

impl Data {
    pub(super) fn permit_mutation(&self, permission: &str) -> GuestResult<()> {
        self.permit(permission)?;
        if self.in_hook {
            return Err(error(
                ErrorCode::WrongStage,
                "mutation cannot run in a hook",
            ));
        }
        Ok(())
    }

    fn config_value(&self, key: &str) -> wasmtime::Result<Option<&ConfigValue>> {
        self.check_permission("config").map_err(trap)?;
        Ok(self.extensions.values.get(key))
    }
}

impl events::Host for Data {
    fn subscribe(&mut self, filter: events::Filter) -> GuestResult<()> {
        self.permit_mutation("events")?;
        if filter.kind == events::Kind::MessageBoxAnswer {
            return Err(error(
                ErrorCode::InvalidArg,
                "message box answers go only to the sender",
            ));
        }
        let filters = &mut self.extensions.filters;
        if !filters.iter().any(|f| equal_filter(f, &filter)) {
            if filters.len() >= MAX_FILTERS {
                return Err(error(
                    ErrorCode::InvalidArg,
                    "event subscription limit exceeded",
                ));
            }
            filters.push(filter);
        }
        Ok(())
    }

    fn unsubscribe(&mut self, filter: events::Filter) -> GuestResult<()> {
        self.permit_mutation("events")?;
        self.extensions
            .filters
            .retain(|f| !equal_filter(f, &filter));
        Ok(())
    }
}

impl hooks::Host for Data {
    fn register(&mut self, hook: hooks::Hook) -> GuestResult<()> {
        self.permit("hooks")?;
        if !self.init {
            return Err(error(
                ErrorCode::WrongStage,
                "hooks.register is available during init",
            ));
        }
        self.extensions.hooks |= 1 << hook as u8;
        Ok(())
    }
}

impl config::Host for Data {
    fn get_float(&mut self, key: String) -> wasmtime::Result<Option<f64>> {
        Ok(match self.config_value(&key)? {
            Some(ConfigValue::Float(v)) => Some(*v),
            _ => None,
        })
    }

    fn get_int(&mut self, key: String) -> wasmtime::Result<Option<i64>> {
        Ok(match self.config_value(&key)? {
            Some(ConfigValue::Int(v)) => Some(*v),
            _ => None,
        })
    }

    fn get_bool(&mut self, key: String) -> wasmtime::Result<Option<bool>> {
        Ok(match self.config_value(&key)? {
            Some(ConfigValue::Bool(v)) => Some(*v),
            _ => None,
        })
    }

    fn get_text(&mut self, key: String) -> wasmtime::Result<Option<String>> {
        Ok(match self.config_value(&key)? {
            Some(ConfigValue::Text(v)) => Some(v.clone()),
            _ => None,
        })
    }
}

fn tile_path(path: &str) -> GuestResult<()> {
    if path.len() > MAX_TILE_PATH_BYTES || path.is_empty() {
        return Err(error(ErrorCode::InvalidArg, "invalid tile path length"));
    }
    Ok(())
}

fn tile_missing() -> types::Error {
    error(ErrorCode::NotFound, "tile trait not found")
}

impl ui::Host for Data {
    async fn show_message(&mut self, text: String) -> wasmtime::Result<GuestResult<()>> {
        Ok(async {
            self.permit_mutation("ui")?;
            if text.len() > game_api::MAX_UI_TEXT_BYTES {
                return Err(error(ErrorCode::InvalidArg, "message is too long"));
            }
            self.game("ui", |game| {
                game.code_mod_show_message(text);
                Ok(())
            })
            .await
        }
        .await)
    }

    async fn show_message_box(
        &mut self,
        text: String,
        buttons: Vec<String>,
    ) -> wasmtime::Result<GuestResult<u32>> {
        Ok(async {
            self.permit_mutation("ui")?;
            if text.len() > game_api::MAX_UI_TEXT_BYTES
                || !(1..=game_api::MAX_UI_BUTTONS).contains(&buttons.len())
                || buttons
                    .iter()
                    .any(|b| b.len() > game_api::MAX_UI_BUTTON_BYTES)
            {
                return Err(error(ErrorCode::InvalidArg, "invalid message box size"));
            }
            let instance_id = self.instance_id;
            self.game("ui", move |game| {
                game.code_mod_show_box(instance_id, text, buttons)
                    .ok_or_else(|| error(ErrorCode::Failed, "message box limit reached"))
            })
            .await
        }
        .await)
    }

    async fn set_float(&mut self, path: String, value: f32) -> wasmtime::Result<GuestResult<()>> {
        Ok(async {
            self.permit_mutation("ui")?;
            tile_path(&path)?;
            if !value.is_finite() {
                return Err(error(ErrorCode::InvalidArg, "tile value must be finite"));
            }
            self.game("ui", move |game| {
                game.ui_tree
                    .set_float(&path, f64::from(value))
                    .then_some(())
                    .ok_or_else(tile_missing)
            })
            .await
        }
        .await)
    }

    async fn get_float(&mut self, path: String) -> wasmtime::Result<GuestResult<f32>> {
        Ok(async {
            self.permit("ui")?;
            tile_path(&path)?;
            self.game("ui", move |game| {
                let number = game.ui_tree.get_float(&path).ok_or_else(tile_missing)? as f32;
                if !number.is_finite() {
                    return Err(error(ErrorCode::WrongType, "tile has no finite f32 value"));
                }
                Ok(number)
            })
            .await
        }
        .await)
    }

    async fn set_text(&mut self, path: String, value: String) -> wasmtime::Result<GuestResult<()>> {
        Ok(async {
            self.permit_mutation("ui")?;
            tile_path(&path)?;
            if value.len() > game_api::MAX_UI_TEXT_BYTES {
                return Err(error(ErrorCode::InvalidArg, "tile text is too long"));
            }
            self.game("ui", move |game| {
                game.ui_tree
                    .set_string(&path, &value)
                    .then_some(())
                    .ok_or_else(tile_missing)
            })
            .await
        }
        .await)
    }
}

impl Host {
    /// [`Host::load_package_in_game`] without a game: a mod whose load reads
    /// game state fails to load (a motion replay, `motion_capture`).
    pub fn load_package(&mut self, package: &Package, home: &Path) -> anyhow::Result<()> {
        let ini = crate::config::overrides(home);
        let source = super::script_host::PackageSource::read(package, None)?;
        self.load_impl(
            &package.manifest,
            source.borrow(),
            None,
            State::from_package(package, &ini)?,
            false,
            |engine| super::TICKERS.acquire(engine),
        )?;
        self.config_home = Some(home.to_owned());
        Ok(())
    }

    pub fn load_package_in_game(
        &mut self,
        package: &Package,
        home: &Path,
        vfs: Option<&fnv_vfs::Vfs>,
        game: &mut Game<'_>,
    ) -> anyhow::Result<()> {
        self.purge_faulted_boxes(Some(game));
        let ini = crate::config::overrides(home);
        let source = super::script_host::PackageSource::read(package, vfs)?;
        self.load_impl(
            &package.manifest,
            source.borrow(),
            Some(game),
            State::from_package(package, &ini)?,
            false,
            |engine| super::TICKERS.acquire(engine),
        )?;
        self.config_home = Some(home.to_owned());
        Ok(())
    }

    /// Refreshes effective settings in load order and notifies guests in key order.
    pub fn reload_config(&mut self, home: &Path, mut game: Option<&mut Game<'_>>) {
        self.purge_faulted_boxes(game.as_deref_mut());
        let ini = crate::config::overrides(home);
        for index in 0..self.mods.len() {
            let module = &mut self.mods[index];
            let Some(tier) = module.gameplay.as_mut() else {
                continue;
            };
            let state = &mut tier.store.data_mut().extensions;
            let values = state.schema.values(&module.id, &ini);
            let mut changed = Vec::new();
            for (key, value) in &values {
                if state.values.get(key) != Some(value) {
                    changed.push(key.clone());
                }
            }
            state.values = values;
            if !changed.is_empty() {
                if let Some(visual) = module.visual.lock().unwrap().as_mut() {
                    visual
                        .store
                        .data_mut()
                        .extensions
                        .values
                        .clone_from(&state.values);
                }
                if let Some(motion) = module.motion.as_mut() {
                    motion
                        .store
                        .data_mut()
                        .extensions
                        .values
                        .clone_from(&state.values);
                }
            }
            if tier.on_config.is_some() {
                for key in changed {
                    if self
                        .run_gameplay(index, game.as_deref_mut(), GuestCall::Config(&key))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
}
