#import bevy_pbr::{
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    forward_io::{VertexOutput, FragmentOutput},
}

struct WaterBiomeParams {
    deep_and_mode: vec4<f32>,
    shallow_and_rough: vec4<f32>,
    foam_and_glow: vec4<f32>,
    sky_and_speed: vec4<f32>,
};

@group(2) @binding(100) var<uniform> water_biome: WaterBiomeParams;
@group(2) @binding(101) var depth_tex: texture_2d<f32>;
@group(2) @binding(102) var depth_sampler: sampler;

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let spd = water_biome.sky_and_speed.w;
    let t = globals.time * spd;
    let wp = in.world_position.xz;

    // Sample true terrain water-depth map in exact 10.24 km map coordinates (outside map = deep ocean!).
    let map_uv = wp / 10240.0;
    let in_bounds = step(0.0, map_uv.x) * step(map_uv.x, 1.0) * step(0.0, map_uv.y) * step(map_uv.y, 1.0);
    let d_sample = textureSample(depth_tex, depth_sampler, clamp(map_uv, vec2<f32>(0.0), vec2<f32>(1.0)));
    // R = normalized depth (0 = shore/land, 1 = >=22m deep abyss), B = seafloor steepness
    let depth = mix(1.0, d_sample.r, in_bounds);
    let shore_slope = mix(0.0, d_sample.b, in_bounds);

    // 5-octave animated capillary + swell wave ripples (slow viscous convection on Volcanic!).
    let w1 = sin(wp.x * 0.085 + t * 1.35 + cos(wp.y * 0.065 - t * 0.85)) * 0.50;
    let w2 = cos(wp.y * 0.115 - t * 1.15 + sin(wp.x * 0.075 + t * 0.78)) * 0.50;
    let w3 = sin((wp.x * 0.19 - wp.y * 0.16) + t * 2.25) * 0.28;
    let w4 = cos((wp.x * 0.34 + wp.y * 0.29) - t * 2.95) * 0.16;
    let w5 = sin((wp.x * 0.58 - wp.y * 0.48) + t * 3.80) * 0.09;

    let wave_amp = mix(0.055, 0.105, smoothstep(0.0, 0.25, depth));
    let wave_nx = (w1 + w3 + w5) * wave_amp;
    let wave_nz = (w2 - w3 + w4) * wave_amp;
    pbr_input.N = normalize(vec3<f32>(wave_nx, 1.0, wave_nz));

    let mode = water_biome.deep_and_mode.w;
    let deep = water_biome.deep_and_mode.rgb;
    let shallow = water_biome.shallow_and_rough.rgb;
    let foam_col = water_biome.foam_and_glow.rgb;
    let sky_tint = water_biome.sky_and_speed.rgb;

    if mode > 0.5 && mode < 1.5 {
        // VOLCANIC MAGMA SEA: dark cooled basalt crust plates split by HDR molten lava rivers
        // PLUS blazing incandescent magma glow hugging EVERY rocky coastline & archipelago island!
        let c1 = sin(wp.x * 0.016 + t * 0.55 + cos(wp.y * 0.014 - t * 0.40));
        let c2 = cos(wp.y * 0.022 - t * 0.48 + sin(wp.x * 0.019 + t * 0.36));
        let ridge = abs(c1 * 0.55 + c2 * 0.45 + w3 * 0.25);

        let shore_heat = 1.0 - smoothstep(0.0, 0.26, depth);
        let vein = clamp((1.0 - smoothstep(0.04, 0.38, ridge)) + shore_heat * 0.72, 0.0, 1.0);
        let core = clamp((1.0 - smoothstep(0.01, 0.13, ridge)) + shore_heat * 0.55 * (0.6 + 0.4 * sin(depth * 42.0 - t * 2.2)), 0.0, 1.0);
        let pulse = 0.84 + 0.16 * sin(t * 2.8 + wp.x * 0.01 - wp.y * 0.01);

        let lava_rgb = mix(deep, shallow, vein) + foam_col * core * 0.52;
        let glow = (shallow * vein * 1.20 + foam_col * core * 2.05) * water_biome.foam_and_glow.w * pulse;

        pbr_input.material.base_color = vec4<f32>(lava_rgb, 0.99);
        pbr_input.material.emissive = vec4<f32>(glow, 1.0);
        pbr_input.material.perceptual_roughness = mix(0.80, 0.20, vein);
        pbr_input.material.metallic = 0.08;

        var out: FragmentOutput;
        out.color = apply_pbr_lighting(pbr_input);
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    // Beer-Lambert exponential depth absorption: crystal turquoise shallows -> deep cobalt ocean abyss!
    let absorb = exp(-depth * 3.8);
    let ndotv = clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 3.2);

    // Subtle sunlit underwater caustics shimmering in shallow water (< 7 m depth)!
    let caustic_p = (w1 + w2) * (w3 - w4);
    let caustics = smoothstep(0.18, 0.62, abs(caustic_p)) * absorb * 0.32;

    let shimmer = (w1 * w2 + w3 * 0.4 + 0.30) * 0.16;
    var water_rgb = mix(
        mix(deep, shallow, clamp(absorb * 0.92 + shimmer * 0.38, 0.0, 1.0)) + vec3<f32>(0.22, 0.42, 0.46) * caustics,
        sky_tint,
        fresnel * 0.62,
    );

    // True height-aware animated multi-crest surf foam hugging EVERY island, beach, cliff, and flooded crater!
    let foam_reach = mix(0.22, 0.11, shore_slope);
    let shore_proximity = 1.0 - smoothstep(0.0, foam_reach, depth);
    // Double rolling surf crests marching gently onto shore!
    let surf_1 = sin(depth * 72.0 - t * 2.6 + (w1 + w2) * 2.2) * 0.5 + 0.5;
    let surf_2 = sin(depth * 135.0 - t * 3.8 + w3 * 3.0) * 0.5 + 0.5;
    let shore_lip = 1.0 - smoothstep(0.0, 0.045, depth);
    var foam = clamp(
        shore_lip * 0.92 + shore_proximity * (0.32 + surf_1 * 0.58 + surf_2 * 0.24) * smoothstep(0.32, 0.78, surf_1 + 0.25),
        0.0,
        0.94,
    );

    if mode > 1.5 && mode < 2.5 {
        // Arctic Tundra: crisp frozen shore-fast ice rim + drifting glacial pack-ice floes!
        let floe_n = sin(wp.x * 0.0085 + w1 * 0.55) * cos(wp.y * 0.0085 - w2 * 0.55)
            + 0.35 * sin(wp.x * 0.021 - wp.y * 0.019);
        let floe = smoothstep(0.46, 0.68, floe_n);
        let shore_ice = 1.0 - smoothstep(0.0, 0.24, depth);
        foam = max(foam, max(floe * 0.62, shore_ice * 0.78));
    }
    water_rgb = mix(water_rgb, foam_col, foam);

    // Crisp sun-path specular sparkles catching wave crests (suppressed over matte foam/ice).
    let sun_dir = normalize(vec3<f32>(-0.55, 0.67, 0.49));
    let half_v = normalize(sun_dir + pbr_input.V);
    let glint = pow(max(dot(pbr_input.N, half_v), 0.0), 140.0) * 2.8 * (1.0 - foam * 0.85);
    pbr_input.material.emissive = vec4<f32>(vec3<f32>(1.0, 0.93, 0.80) * glint, 1.0);

    // Clear shallow edges seamlessly blending into beaches while deep water stays rich & reflective!
    let base_alpha = mix(0.56, 0.95, smoothstep(0.0, 0.18, depth));
    let water_alpha = clamp(max(base_alpha, fresnel * 0.94) + foam * 0.30, 0.0, 0.98);
    pbr_input.material.base_color = vec4<f32>(water_rgb, water_alpha);
    pbr_input.material.perceptual_roughness = mix(water_biome.shallow_and_rough.w, 0.58, foam);
    pbr_input.material.metallic = mix(0.34, 0.04, foam);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
