// Phase S2 World-Space Skylighting: ECS Mesh3d position-only top-down ortho depth shader.
// Covers LandMesh terrain and any non-offloaded static buildings/overhangs.

struct SkylightDrawUniform {
    origin_span: vec4<f32>,
    y_params: vec4<f32>,
    view_right: vec4<f32>,
    view_up: vec4<f32>,
}

struct EcsModel {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
}

@group(0) @binding(0) var<uniform> draw_u: SkylightDrawUniform;
@group(0) @binding(1) var<storage, read> ecs_models: array<EcsModel>;

@vertex
fn vs_ecs_opaque(
    @location(0) pos: vec3<f32>,
    @builtin(instance_index) instance_index: u32,
) -> @builtin(position) vec4<f32> {
    let m = ecs_models[instance_index];
    let p4 = vec4<f32>(pos, 1.0);
    let wp = vec3<f32>(
        dot(m.row0, p4),
        dot(m.row1, p4),
        dot(m.row2, p4),
    );
    let half_inv = 2.0 * draw_u.origin_span.z;
    let ndc_x = (wp.x - draw_u.origin_span.x) * half_inv;
    let ndc_y = -(wp.z - draw_u.origin_span.y) * half_inv;
    let ndc_z = min((wp.y - draw_u.y_params.x) * draw_u.y_params.y, 1.0);
    return vec4<f32>(ndc_x, ndc_y, ndc_z, 1.0);
}
