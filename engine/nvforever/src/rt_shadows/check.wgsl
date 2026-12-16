enable wgpu_ray_query;

// The RT effects' door check (rt_shadows/effects.rs, slice S2, a test aid's) [design]: rays through
// DOOR leaves (as captured, or where they are now) against the effects' structure under the shadow
// rays' own mask; each says whether its closest meeting is the instance it is to meet (custom data),
// another, and where.

const RAYS: u32 = 16u;

struct Ray {
    // xyz: the origin; w: how far.
    origin: vec4<f32>,
    // xyz: the direction (unit); w: the door's instance's custom data, as bits.
    dir: vec4<f32>,
}

struct Check {
    // x: the rays; y: the mask.
    head: vec4<u32>,
    rays: array<Ray, 16>,
}

@group(0) @binding(0) var scene: acceleration_structure;
@group(0) @binding(1) var<uniform> params: Check;
// Per ray: met its own door's instance (1), met another (1), the distance, 0.
@group(0) @binding(2) var<storage, read_write> out: array<vec4<u32>, 16>;

@compute @workgroup_size(16)
fn check(@builtin(local_invocation_index) k: u32) {
    if k >= params.head.x || k >= RAYS {
        if k < RAYS {
            out[k] = vec4<u32>(0u);
        }
        return;
    }
    let r = params.rays[k];
    var rq: ray_query;
    rayQueryInitialize(&rq, scene, RayDesc(0u, params.head.y, 0.0, r.origin.w, r.origin.xyz, r.dir.xyz));
    // Every candidate is taken: a door's alpha-tested parts count as there.
    while rayQueryProceed(&rq) {
        let c = rayQueryGetCandidateIntersection(&rq);
        if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            rayQueryConfirmIntersection(&rq);
        }
    }
    let hit = rayQueryGetCommittedIntersection(&rq);
    var res = vec4<u32>(0u);
    if hit.kind != RAY_QUERY_INTERSECTION_NONE {
        let own = hit.instance_custom_data == bitcast<u32>(r.dir.w);
        res = vec4<u32>(select(0u, 1u, own), select(1u, 0u, own), bitcast<u32>(hit.t), 0u);
    }
    out[k] = res;
}
