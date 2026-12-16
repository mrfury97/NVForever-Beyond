enable wgpu_ray_query;

// The RT effects' probe (rt_shadows/render.rs, slice S1a of the RT lamp shadows): one ray from the eye along the
// view, against the room the bounce light keeps, its tables bound as the effects' passes will bind them. Every
// candidate is taken as solid (the alpha test is S1b's): the answer is where the ray stopped, how many candidates it
// met, and how many words of the four tables are bound. Made on the device itself, by no cache and no list of
// pipelines (as nvf-rtgi-live's kernel).

struct Ray {
    origin: vec4<f32>,
    // .w: the farthest it goes.
    dir: vec4<f32>,
}

@group(0) @binding(0) var scene: acceleration_structure;
@group(0) @binding(1) var<storage, read> corners: array<f32>;
@group(0) @binding(2) var<storage, read> faces: array<u32>;
@group(0) @binding(3) var<storage, read> data: array<u32>;
@group(0) @binding(4) var<storage, read> texels: array<u32>;
@group(0) @binding(5) var<uniform> ray: Ray;
@group(0) @binding(6) var<storage, read_write> out: array<f32, 4>;

@compute @workgroup_size(1)
fn probe() {
    var rq: ray_query;
    rayQueryInitialize(&rq, scene, RayDesc(RAY_FLAG_NONE, 0xffu, 0.0, ray.dir.w, ray.origin.xyz, ray.dir.xyz));
    var candidates = 0u;
    while rayQueryProceed(&rq) {
        candidates += 1u;
        rayQueryConfirmIntersection(&rq);
    }
    let hit = rayQueryGetCommittedIntersection(&rq);
    out[0] = select(-1.0, hit.t, hit.kind != RAY_QUERY_INTERSECTION_NONE);
    out[1] = f32(candidates);
    out[2] = f32(arrayLength(&corners) + arrayLength(&faces) + arrayLength(&data) + arrayLength(&texels));
    out[3] = 0.0;
}
