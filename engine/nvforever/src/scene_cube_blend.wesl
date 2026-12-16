// The fade of the captured scene's reflection cube (nvforever scene_cube.rs, #6035) [design]:
// one level of the shown cube written as mix(from, to, t) of the same level of the two
// filtered cubes, the six faces as the array layers. Dispatched once a level, 8 x 8 texels a
// group, z the face.

@group(0) @binding(0) var from_level: texture_2d_array<f32>;
@group(0) @binding(1) var to_level: texture_2d_array<f32>;
@group(0) @binding(2) var shown_level: texture_storage_2d_array<rgba16float, write>;
// x: t, from 0 (from) to 1 (to).
@group(0) @binding(3) var<uniform> fade: vec4<f32>;

@compute @workgroup_size(8, 8, 1)
fn blend(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(shown_level);
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let p = vec2<i32>(id.xy);
    let face = i32(id.z);
    let a = textureLoad(from_level, p, face, 0);
    let b = textureLoad(to_level, p, face, 0);
    textureStore(shown_level, p, face, mix(a, b, vec4<f32>(fade.x)));
}
