local source = [[
fn mod_post(uv: vec2f, scene: vec4f, u: ModPostUniforms) -> vec4f {
    var blurred = vec3f(0.0);
    for (var i = 0u; i < 16u; i++) {
        let offset = (f32(i) - 7.5) / max(u.resolution.x, 1.0);
        blurred += textureSampleLevel(scene_tex, scene_sampler, uv + vec2f(offset, 0.0), 0.0).rgb;
    }
    let luma = dot(blurred / 16.0, vec3f(0.21, 0.72, 0.07));
    let sky = vec3f(0.05, 0.48, 1.0) * (1.0 + max(mod_view_ray(uv).z, 0.0));
    let tint = select(vec3f(0.12, 1.0, 0.34), sky, mod_depth(uv) == 0.0);
    return vec4f(mix(scene.rgb, tint * (0.12 + luma), u.params[0].x), scene.a);
}
]]

function on_init()
    local visor, err = render_fx.register_post_shader({
        shader_key = "visor", priority = 10, wgsl_source = source, params = { 0.5 },
    })
    assert(visor, err and err.message or "visor registration failed")
    assert(render_fx.update_post_shader_uniforms(visor, { 0.93 }, true))
    log.info("Depth Visor: 16-tap filter active")
end
