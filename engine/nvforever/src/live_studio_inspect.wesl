// Live Studio 1-pixel G-buffer inspector compute pass (NVForever Live Engine Studio, Phase L2).
// Samples the three resolved G-buffer targets (`nvf_surface_0/1/2`) at a clamped screen pixel
// coordinate `(params.x, params.y)` and writes the raw float bit patterns, target dimensions,
// and monotonic sequence tag (`params.z`) into a 20-u32 (80-byte) storage buffer for
// asynchronous `ReadbackOnce::buffer` decoding on CPU.

@group(0) @binding(0) var surface_0: texture_2d<f32>;
@group(0) @binding(1) var surface_1: texture_2d<f32>;
@group(0) @binding(2) var surface_2: texture_2d<f32>;
// xy = requested (upscaler-scaled) pixel coordinates, z = sequence tag, w = reserved
@group(0) @binding(3) var<uniform> params: vec4<u32>;
// [0..3]:   t0.rgba bits (f32 bitcast to u32)
// [4..7]:   t1.rgba bits (f32 bitcast to u32)
// [8..11]:  t2.rgba bits (f32 bitcast to u32)
// [12]:     texture width
// [13]:     texture height
// [14]:     clamped px
// [15]:     clamped py
// [16]:     sequence tag (matches params.z when this dispatch actually ran)
// [17..19]: reserved
@group(0) @binding(4) var<storage, read_write> out_words: array<u32, 20>;

@compute @workgroup_size(1, 1, 1)
fn inspect_pixel() {
    let dims = textureDimensions(surface_0);
    if dims.x == 0u || dims.y == 0u {
        for (var i = 0u; i < 20u; i = i + 1u) {
            out_words[i] = 0u;
        }
        out_words[16] = params.z;
        return;
    }
    let px = min(params.x, dims.x - 1u);
    let py = min(params.y, dims.y - 1u);
    let coord = vec2<u32>(px, py);

    let t0 = textureLoad(surface_0, coord, 0);
    let t1 = textureLoad(surface_1, coord, 0);
    let t2 = textureLoad(surface_2, coord, 0);

    out_words[0] = bitcast<u32>(t0.x);
    out_words[1] = bitcast<u32>(t0.y);
    out_words[2] = bitcast<u32>(t0.z);
    out_words[3] = bitcast<u32>(t0.w);

    out_words[4] = bitcast<u32>(t1.x);
    out_words[5] = bitcast<u32>(t1.y);
    out_words[6] = bitcast<u32>(t1.z);
    out_words[7] = bitcast<u32>(t1.w);

    out_words[8] = bitcast<u32>(t2.x);
    out_words[9] = bitcast<u32>(t2.y);
    out_words[10] = bitcast<u32>(t2.z);
    out_words[11] = bitcast<u32>(t2.w);

    out_words[12] = dims.x;
    out_words[13] = dims.y;
    out_words[14] = px;
    out_words[15] = py;
    out_words[16] = params.z;
    out_words[17] = 0u;
    out_words[18] = 0u;
    out_words[19] = 0u;
}
