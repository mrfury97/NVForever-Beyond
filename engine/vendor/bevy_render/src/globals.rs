use crate::{
    extract_resource::ExtractResource,
    render_resource::{ShaderType, UniformBuffer},
    renderer::{RenderDevice, RenderQueue},
    Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems,
};
use bevy_app::{App, Plugin};
use bevy_diagnostic::FrameCount;
use bevy_ecs::prelude::*;
use bevy_reflect::prelude::*;
use bevy_shader::load_shader_library;
use bevy_time::Time;
use bevy_math::{UVec4, Vec4};

pub struct GlobalsPlugin;

impl Plugin for GlobalsPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "globals.wesl");
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app
                .init_gpu_resource::<GlobalsBuffer>()
                .init_resource::<Time>()
                .add_systems(ExtractSchedule, (extract_frame_count, extract_time))
                .add_systems(
                    Render,
                    prepare_globals_buffer.in_set(RenderSystems::PrepareResources),
                );
        }
    }
}

fn extract_frame_count(mut commands: Commands, frame_count: Extract<Res<FrameCount>>) {
    commands.insert_resource(**frame_count);
}

fn extract_time(mut commands: Commands, time: Extract<Res<Time>>, weather: Extract<Option<Res<SurfaceWeather>>>, field: Extract<Option<Res<SurfaceField>>>) {
    if let Some(active) = field.as_deref().filter(|f| f.params.w > 0.) {
        commands.insert_resource(*active);
    } else {
        commands.remove_resource::<SurfaceField>();
    }
    commands.insert_resource(weather.as_deref().copied().unwrap_or_default());
    commands.insert_resource(**time);
}

/// Contains global values useful when writing shaders.
/// NVForever uses the fourth word for per-frame surface weather.
#[derive(Default, Clone, Resource, ExtractResource, Reflect, ShaderType)]
#[reflect(Resource, Default, Clone)]
#[extract_app(RenderApp)]
pub struct GlobalsUniform {
    /// The time since startup in seconds.
    /// Wraps to 0 after 1 hour.
    time: f32,
    /// The delta time since the previous frame in seconds
    delta_time: f32,
    /// Frame count since the start of the app.
    /// It wraps to zero when it reaches `u32::MAX`.
    frame_count: u32,
    surface_weather: u32,
    weather_params: Vec4,
    weather_grid: Vec4,
    weather_cells: [[UVec4; 16]; 16],
    weather_impulses: [Vec4; 8],
    weather_radii: [Vec4; 2],
}

/// [design] Wetness and rainfall packed as two UNORM16 values. Zero for dry views.
#[derive(Resource, Clone, Copy, Default)]
pub struct SurfaceWeather(pub u32);

/// [design] A camera-local, world-anchored window. Rows of 16 have the same
/// uniform layout as 256 consecutive vec4<u32>s. All-zero disables the field.
#[derive(Resource, Clone, Copy, Default)]
pub struct SurfaceField {
    pub params: Vec4,
    pub grid: Vec4,
    pub cells: [[UVec4; 16]; 16],
    pub impulses: [Vec4; 8],
    pub radii: [Vec4; 2],
}

/// The buffer containing the [`GlobalsUniform`]
#[derive(Resource, Default)]
pub struct GlobalsBuffer {
    pub buffer: UniformBuffer<GlobalsUniform>,
}

fn prepare_globals_buffer(
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
    mut globals_buffer: ResMut<GlobalsBuffer>,
    time: Res<Time>,
    frame_count: Res<FrameCount>,
    weather: Res<SurfaceWeather>,
    field: Option<Res<SurfaceField>>,
) {
    let buffer = globals_buffer.buffer.get_mut();
    buffer.time = time.elapsed_secs_wrapped();
    buffer.delta_time = time.delta_secs();
    buffer.frame_count = frame_count.0;
    buffer.surface_weather = weather.0;
    // [design] On dry frames only the original four words change. Allocate
    // once through encase, and clear the full tail once after deactivation.
    if field.is_none() && buffer.weather_params.w == 0. {
        let header = [buffer.time.to_bits(), buffer.delta_time.to_bits(),
            buffer.frame_count, buffer.surface_weather];
        if let Some(gpu) = globals_buffer.buffer.buffer() {
            render_queue.write_buffer(gpu, 0, bytemuck::cast_slice(&header));
            return;
        }
    }
    let buffer = globals_buffer.buffer.get_mut();
    let field = field.as_deref().copied().unwrap_or_default();
    buffer.weather_params = field.params;
    buffer.weather_grid = field.grid;
    buffer.weather_cells = field.cells;
    buffer.weather_impulses = field.impulses;
    buffer.weather_radii = field.radii;

    globals_buffer
        .buffer
        .write_buffer(&render_device, &render_queue);
}
