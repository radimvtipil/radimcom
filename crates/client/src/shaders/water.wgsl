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

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let spd = water_biome.sky_and_speed.w;
    let t = globals.time * spd;
    let wp = in.world_position.xz;

    // 5-octave animated capillary + swell wave ripples (slow viscous magma on Volcanic!).
    let w1 = sin(wp.x * 0.085 + t * 1.35 + cos(wp.y * 0.065 - t * 0.85)) * 0.50;
    let w2 = cos(wp.y * 0.115 - t * 1.15 + sin(wp.x * 0.075 + t * 0.78)) * 0.50;
    let w3 = sin((wp.x * 0.19 - wp.y * 0.16) + t * 2.25) * 0.28;
    let w4 = cos((wp.x * 0.34 + wp.y * 0.29) - t * 2.95) * 0.16;
    let w5 = sin((wp.x * 0.58 - wp.y * 0.48) + t * 3.80) * 0.09;

    let wave_nx = (w1 + w3 + w5) * 0.085;
    let wave_nz = (w2 - w3 + w4) * 0.085;
    pbr_input.N = normalize(vec3<f32>(wave_nx, 1.0, wave_nz));

    let mode = water_biome.deep_and_mode.w;
    let deep = water_biome.deep_and_mode.rgb;
    let shallow = water_biome.shallow_and_rough.rgb;
    let foam_col = water_biome.foam_and_glow.rgb;
    let sky_tint = water_biome.sky_and_speed.rgb;

    if mode > 0.5 && mode < 1.5 {
        // VOLCANIC MAGMA SEA: dark cooled basalt crust plates split by glowing HDR molten lava veins!
        let c1 = sin(wp.x * 0.018 + t * 0.55 + cos(wp.y * 0.015 - t * 0.40));
        let c2 = cos(wp.y * 0.024 - t * 0.48 + sin(wp.x * 0.021 + t * 0.36));
        let ridge = abs(c1 * 0.55 + c2 * 0.45 + w3 * 0.25);
        // Narrow incandescent fissures + broader molten orange pools
        let vein = 1.0 - smoothstep(0.05, 0.38, ridge);
        let core = 1.0 - smoothstep(0.01, 0.13, ridge);
        let pulse = 0.85 + 0.15 * sin(t * 2.8 + wp.x * 0.01 - wp.y * 0.01);
        let lava_rgb = mix(deep, shallow, vein) + foam_col * core * 0.45;
        let glow = (shallow * vein * 1.15 + foam_col * core * 1.75) * water_biome.foam_and_glow.w * pulse;

        pbr_input.material.base_color = vec4<f32>(lava_rgb, 0.98);
        pbr_input.material.emissive = vec4<f32>(glow, 1.0);
        pbr_input.material.perceptual_roughness = mix(0.78, 0.24, vein);
        pbr_input.material.metallic = 0.06;

        var out: FragmentOutput;
        out.color = apply_pbr_lighting(pbr_input);
        out.color = main_pass_post_lighting_processing(pbr_input, out.color);
        return out;
    }

    // Island coastline distance (4-way symmetric outer coastline shimmer).
    let half = 5120.0;
    let adx = abs(wp.x - half);
    let adz = abs(wp.y - half);
    let nx = adx / half;
    let nz = adz / half;
    let r_super = pow(pow(nx, 4.0) + pow(nz, 4.0), 0.25);
    let ang = atan2(adz, max(adx, 0.001));
    let coast_wave = 0.024 * cos(ang * 4.0) - 0.012 * cos(ang * 8.0);
    let r_coast = r_super + coast_wave;

    let shallow_mask = 1.0 - smoothstep(0.90, 1.06, r_coast);
    let ndotv = clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 3.0);
    let shimmer = (w1 * w2 + w3 * 0.4 + 0.30) * 0.16;
    var water_rgb = mix(
        mix(deep, shallow, clamp(shallow_mask * 0.85 + shimmer * 0.45, 0.0, 1.0)),
        sky_tint,
        fresnel * 0.56,
    );

    // Animated white surf foam (or drifting arctic pack-ice bands on Tundra mode == 2!).
    let surf_wave = sin(r_coast * 145.0 - t * 2.4 + w1 * 2.4) * 0.5 + 0.5;
    let shore_band = smoothstep(0.885, 0.912, r_coast) * (1.0 - smoothstep(0.922, 0.965, r_coast));
    var foam = clamp(shore_band * (0.40 + surf_wave * 0.72), 0.0, 0.88);
    if mode > 1.5 && mode < 2.5 {
        // Subtle floating glacial ice shelves across Arctic seas!
        let floe = smoothstep(0.54, 0.74, sin(wp.x * 0.008 + w1 * 0.6) * cos(wp.y * 0.008 - w2 * 0.6));
        foam = max(foam, floe * 0.52);
    }
    water_rgb = mix(water_rgb, foam_col, foam);

    // Crisp sun-path specular sparkles catching wave crests!
    let sun_dir = normalize(vec3<f32>(-0.55, 0.67, 0.49));
    let half_v = normalize(sun_dir + pbr_input.V);
    let glint = pow(max(dot(pbr_input.N, half_v), 0.0), 140.0) * 2.6;
    pbr_input.material.emissive = vec4<f32>(vec3<f32>(1.0, 0.92, 0.78) * glint, 1.0);

    let water_alpha = clamp(mix(0.68, 0.96, fresnel) + foam * 0.25, 0.0, 0.98);
    pbr_input.material.base_color = vec4<f32>(water_rgb, water_alpha);
    pbr_input.material.perceptual_roughness = mix(water_biome.shallow_and_rough.w, 0.55, foam);
    pbr_input.material.metallic = mix(0.32, 0.04, foam);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
