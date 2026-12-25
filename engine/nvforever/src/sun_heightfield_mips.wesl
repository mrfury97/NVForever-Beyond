// GPU Tevs 2008 maximum-height mipmap step (#8226, slice 3; sun_heightfield.rs): reduces a
// 2x2 block of mip `m - 1` (`src_mip`, R = height, G = 1 valid / 0 invalid) into one texel of
// mip `m` (`dst_mip`, write-only Rg32Float storage): the maximum valid height across the four
// children, or (INVALID_HEIGHT, 0.0) when none are valid. Plain WGSL (WebGPU core, no imports,
// no shader defs), mirroring `sun_heightfield::downsample_mip_step` line for line.

const INVALID_HEIGHT: f32 = -1.0e30;

@group(0) @binding(0) var src_mip: texture_2d<f32>;
@group(0) @binding(1) var dst_mip: texture_storage_2d<rg32float, write>;

@compute @workgroup_size(8, 8, 1)
fn downsample(@builtin(global_invocation_id) id: vec3<u32>) {
    let dst_size = textureDimensions(dst_mip);
    if id.x >= dst_size.x || id.y >= dst_size.y {
        return;
    }
    let s = vec2<i32>(id.xy) * 2;
    let a = textureLoad(src_mip, s + vec2<i32>(0, 0), 0);
    let b = textureLoad(src_mip, s + vec2<i32>(1, 0), 0);
    let c = textureLoad(src_mip, s + vec2<i32>(0, 1), 0);
    let d = textureLoad(src_mip, s + vec2<i32>(1, 1), 0);
    var best = INVALID_HEIGHT;
    var any = 0.0;
    if a.g > 0.5 {
        best = a.r;
        any = 1.0;
    }
    if b.g > 0.5 {
        if any < 0.5 || b.r > best {
            best = b.r;
        }
        any = 1.0;
    }
    if c.g > 0.5 {
        if any < 0.5 || c.r > best {
            best = c.r;
        }
        any = 1.0;
    }
    if d.g > 0.5 {
        if any < 0.5 || d.r > best {
            best = d.r;
        }
        any = 1.0;
    }
    textureStore(dst_mip, vec2<i32>(id.xy), vec4<f32>(best, any, 0.0, 0.0));
}
