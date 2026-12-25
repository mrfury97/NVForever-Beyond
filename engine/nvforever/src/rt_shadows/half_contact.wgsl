// Inserted only in the rg32float pass. Same swept directions and range as forward
// contact. Here the primitive map makes opaque housings and cutout tests available,
// and the effects TLAS follows doors and movables each frame.
var<workgroup> contact_here: atomic<u32>;
var<private> contact_rays: u32;

fn contact_block(origin: vec3<f32>, direction: vec3<f32>, reach: f32) -> f32 {
    let dir2 = dot(direction, direction);
    if !(dir2 > 1e-12 && dir2 < 1e30 && reach > 0.15 && reach < 1e6 && all(abs(origin) < vec3<f32>(1e15))) {
        return 0.0;
    }
    var ray: ray_query;
    // Contact has no target lamp: fixtures and the other slots' housings can occlude.
    rayQueryInitialize(&ray, scene, RayDesc(RAY_FLAG_NONE, 0xffu, 0.15, reach, origin, normalize(direction)));
    contact_rays++;
    while rayQueryProceed(&ray) {
        let c = rayQueryGetCandidateIntersection(&ray);
        if c.kind == RAY_QUERY_INTERSECTION_TRIANGLE {
            let seg = c.instance_custom_data & (HOUSING_BIT - 1u);
            var table = seg;
            if (c.instance_custom_data & HOUSING_BIT) != 0u {
                // Housings occupy the latter geometries of this static BLAS. The
                // first word precedes the primitive base indices (effects.rs Layout).
                table++;
            }
            let tri = firsts[table + c.geometry_index] + c.primitive_index;
            if tri < params.room.x || solid(tri, c.barycentrics) {
                rayQueryConfirmIntersection(&ray);
            }
        }
    }
    let hit = rayQueryGetCommittedIntersection(&ray);
    if hit.kind == RAY_QUERY_INTERSECTION_NONE { return 0.0; }
    return 1.0 - smoothstep(0.125 * reach, reach, hit.t);
}

fn half_contact(p: vec3<f32>, n: vec3<f32>, tune: u32) -> f32 {
    if !(dot(n, n) >= 1e-8 && dot(n, n) < 1e30 && abs(n.y) < 0.90) { return 0.0; }
    let up = normalize(vec3<f32>(0.0, 1.0, 0.0) - n * n.y);
    let side = cross(up, n);
    let origin = p + 0.4 * n;
    let reach = f32((tune >> 16u) & 255u);
    let slope = f32((tune >> 8u) & 255u) / 127.5;
    let central = up + 0.04 * n;
    var blocked = contact_block(origin, central, reach);
    if slope > 0.0 {
        let pairs = min(tune >> 24u, 4u);
        for (var i = 1u; i <= pairs; i++) {
            let lateral = slope * f32(i) / f32(pairs);
            let outward = central + 0.65625 * lateral * n;
            blocked += contact_block(origin, outward - lateral * side, reach);
            blocked += contact_block(origin, outward + lateral * side, reach);
        }
        blocked /= f32(1u + 2u * pairs);
    }
    // A traced miss must be distinguishable from an untraced horizontal surface (0)
    // and a direct-only depth texture (its missing G also reads as 0).
    return select(blocked, 2.0, blocked == 0.0);
}
