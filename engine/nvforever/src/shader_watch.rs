//! [documented] Development-only source refresh. No socket or Studio session required.
use bevy::prelude::*;
use bevy::shader::{Shader, Source};
use nvf_shader_watch::Watch;
use std::path::Path;

pub(crate) struct ShaderWatchPlugin;

#[derive(Resource)]
struct ShaderFiles(Watch);

impl Plugin for ShaderWatchPlugin {
    fn build(&self, app: &mut App) {
        let Some(root) = std::env::var_os("NVF_WATCH_SHADERS").filter(|s| !s.is_empty()) else {
            return;
        };
        let root = Path::new(&root);
        if !root.join("nvforever/src").is_dir() {
            warn!(
                "shader watch: expected the engine directory at {}",
                root.display()
            );
            return;
        }
        match Watch::new(root) {
            Ok(watch) => {
                info!("shader watch: {}", root.display());
                app.insert_resource(ShaderFiles(watch))
                    .add_systems(Update, refresh);
            }
            Err(e) => warn!("shader watch: {e}"),
        }
    }
}

fn refresh(
    files: Res<ShaderFiles>,
    mut shaders: ResMut<Assets<Shader>>,
    mut events: MessageReader<AssetEvent<Shader>>,
) {
    for event in events.read() {
        if let AssetEvent::Added { id } = event {
            if let Some(shader) = shaders.get(*id) {
                files.0.track(&shader.path);
            }
        }
    }
    while let Some((path, text)) = files.0.next_change() {
        let ids: Vec<_> = shaders
            .iter()
            .filter_map(|(id, shader)| {
                (shader.path == path
                    && !matches!(shader.source, Source::SpirV(_))
                    && shader.source.as_str() != text)
                    .then_some(id)
            })
            .collect();
        for id in ids {
            let Some(shader) = shaders.get(id) else {
                continue;
            };
            match replacement(shader, &text) {
                Ok(source) => {
                    // Keep import/dependency handles, validation, defs and asset identity.
                    shaders.get_mut(id).unwrap().source = source;
                    info!("shader watch: refreshed {path}");
                }
                Err(e) => warn!("shader watch: kept previous {path}: {e}"),
            }
        }
    }
}

fn replacement(shader: &Shader, text: &str) -> Result<Source, String> {
    match &shader.source {
        Source::Wesl(_) => {
            text.parse::<wesl::syntax::TranslationUnit>()
                .map_err(|e| e.to_string())?;
            let new = Shader::from_wesl(text.to_owned(), shader.path.clone());
            if new.imports != shader.imports {
                return Err("imports changed, rebuild the preview".into());
            }
            Ok(new.source)
        }
        Source::Wgsl(_) => {
            wgpu::naga::front::wgsl::parse_str(text).map_err(|e| e.emit_to_string(text))?;
            Ok(Source::Wgsl(text.to_owned().into()))
        }
        Source::SpirV(_) => Err("binary shader".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_bad_edits_and_import_changes() {
        let old = "fn old() {}";
        let shader = Shader::from_wesl(old, "embedded://nvforever/test.wesl");
        assert!(replacement(&shader, "fn broken(").is_err());
        assert!(replacement(&shader, "import nvforever::other::value; fn old() {}").is_err());
        assert!(replacement(&shader, "fn changed() {}").is_ok());
        let shader = Shader::from_wgsl(old, "nvforever/src/test.wgsl");
        assert!(replacement(&shader, "fn broken(").is_err());
        assert!(replacement(&shader, "fn changed() {}").is_ok());
    }
}
