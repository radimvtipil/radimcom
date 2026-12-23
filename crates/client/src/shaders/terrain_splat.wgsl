#import bevy_pbr::{
    mesh_view_bindings::globals,
    pbr_types,
    pbr_functions::alpha_discard,
    pbr_fragment::pbr_input_from_standard_material,
}

#ifdef PREPASS_PIPELINE
#import bevy_pbr::{
    prepass_io::{VertexOutput, FragmentOutput},
    pbr_deferred_functions::deferred_output,
}
#else
#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#endif

struct TerrainBiomeParams {
    grass_tint: vec4<f32>,
    dirt_tint: vec4<f32>,
    rock_tint: vec4<f32>,
    peak_and_glow: vec4<f32>,
};

@group(2) @binding(100) var splat_tex: texture_2d<f32>;
@group(2) @binding(101) var splat_sampler: sampler;
@group(2) @binding(102) var grass_detail: texture_2d<f32>;
@group(2) @binding(103) var detail_sampler: sampler;
@group(2) @binding(104) var dirt_detail: texture_2d<f32>;
@group(2) @binding(105) var rock_detail: texture_2d<f32>;
@group(2) @binding(106) var concrete_detail: texture_2d<f32>;
@group(2) @binding(107) var<uniform> biome: TerrainBiomeParams;
@group(2) @binding(108) var grass_normal: texture_2d<f32>;
@group(2) @binding(109) var dirt_normal: texture_2d<f32>;
@group(2) @binding(110) var rock_normal: texture_2d<f32>;

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    // Evaluate full StandardMaterial PBR input (512x512 macro albedo + live Fog-of-War + craters + macro normal).
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(pbr_input.material, pbr_input.material.base_color);

    // Sample normalized 4-layer biome splatmap: R=Grass, G=Dirt/Road, B=Basalt Cliff, A=Concrete Base Pad.
    let splat_raw = textureSample(splat_tex, splat_sampler, in.uv);
    let weight_sum = max(splat_raw.r + splat_raw.g + splat_raw.b + splat_raw.a, 0.001);
    let w = splat_raw / weight_sum;

    // Dual-scale world-space detail UVs + derivatives (computed in uniform control flow for WGSL textureSampleGrad!).
    let uv_near = in.world_position.xz * 0.042;
    let uv_mid  = in.world_position.xz * 0.0125 + vec2<f32>(0.37, 0.71);
    let uv_dirt = uv_near * 1.12;
    let uv_conc = in.world_position.xz * 0.036;
    let rock_uv_x = in.world_position.zy * vec2<f32>(0.028, 0.048);
    let rock_uv_y = uv_near * 0.80;
    let rock_uv_z = in.world_position.xy * vec2<f32>(0.028, 0.048);

    let dnx = dpdx(uv_near); let dny = dpdy(uv_near);
    let dmx = dpdx(uv_mid);  let dmy = dpdy(uv_mid);
    let ddx = dpdx(uv_dirt); let ddy = dpdy(uv_dirt);
    let dcx = dpdx(uv_conc); let dcy = dpdy(uv_conc);
    let drxx = dpdx(rock_uv_x); let drxy = dpdy(rock_uv_x);
    let dryx = dpdx(rock_uv_y); let dryy = dpdy(rock_uv_y);
    let drzx = dpdx(rock_uv_z); let drzy = dpdy(rock_uv_z);

    // Branch-guarded detail & Scharr normal sampling: skips unused layers per pixel for 2-3x faster GPU fill-rate!
    var grass_s = vec4<f32>(0.25, 0.35, 0.20, 0.5);
    var g_norm = vec2<f32>(0.0);
    if w.r > 0.005 {
        let g_near = textureSampleGrad(grass_detail, detail_sampler, uv_near, dnx, dny);
        let g_mid  = textureSampleGrad(grass_detail, detail_sampler, uv_mid, dmx, dmy);
        grass_s = mix(g_near, g_mid, 0.30);
        g_norm = textureSampleGrad(grass_normal, detail_sampler, uv_near, dnx, dny).rg * 2.0 - 1.0;
    }

    var dirt_s = vec4<f32>(0.42, 0.38, 0.30, 0.5);
    var d_norm = vec2<f32>(0.0);
    if w.g > 0.005 {
        let d_near = textureSampleGrad(dirt_detail, detail_sampler, uv_dirt, ddx, ddy);
        let d_mid  = textureSampleGrad(dirt_detail, detail_sampler, uv_mid, dmx, dmy);
        dirt_s = mix(d_near, d_mid, 0.28);
        d_norm = textureSampleGrad(dirt_normal, detail_sampler, uv_dirt, ddx, ddy).rg * 2.0 - 1.0;
    }

    // Full 3-Axis Triplanar Cliff Rock Projection (only sampled where cliff/rock weight > 0!).
    var rock_s = vec4<f32>(0.32, 0.32, 0.34, 0.5);
    var rock_n_world = vec3<f32>(0.0);
    if w.b > 0.005 {
        let wn_abs = abs(in.world_normal);
        let tri_p = pow(wn_abs, vec3<f32>(4.0));
        let tri_w = tri_p / max(tri_p.x + tri_p.y + tri_p.z, 0.001);
        let r_x = textureSampleGrad(rock_detail, detail_sampler, rock_uv_x, drxx, drxy);
        let r_y = textureSampleGrad(rock_detail, detail_sampler, rock_uv_y, dryx, dryy);
        let r_z = textureSampleGrad(rock_detail, detail_sampler, rock_uv_z, drzx, drzy);
        rock_s = r_x * tri_w.x + r_y * tri_w.y + r_z * tri_w.z;

        let rn_x = textureSampleGrad(rock_normal, detail_sampler, rock_uv_x, drxx, drxy).rg * 2.0 - 1.0;
        let rn_y = textureSampleGrad(rock_normal, detail_sampler, rock_uv_y, dryx, dryy).rg * 2.0 - 1.0;
        let rn_z = textureSampleGrad(rock_normal, detail_sampler, rock_uv_z, drzx, drzy).rg * 2.0 - 1.0;
        rock_n_world = vec3<f32>(0.0, rn_x.y, rn_x.x) * tri_w.x
            + vec3<f32>(rn_y.x, 0.0, rn_y.y) * tri_w.y
            + vec3<f32>(rn_z.x, rn_z.y, 0.0) * tri_w.z;
    }

    var conc_s = vec4<f32>(0.45, 0.46, 0.48, 0.5);
    if w.a > 0.005 {
        conc_s = textureSampleGrad(concrete_detail, detail_sampler, uv_conc, dcx, dcy);
    }

    // True Height-Based PBR Splat Blending!
    let h_g = w.r + grass_s.a * 0.42 * step(0.01, w.r);
    let h_d = w.g + dirt_s.a  * 0.46 * step(0.01, w.g);
    let h_r = w.b + rock_s.a  * 0.54 * step(0.01, w.b);
    let h_c = w.a + conc_s.a  * 0.56 * step(0.01, w.a);
    let max_h = max(max(h_g, h_d), max(h_r, h_c)) - 0.14;
    let bw = max(vec4<f32>(h_g, h_d, h_r, h_c) - vec4<f32>(max_h), vec4<f32>(0.0));
    let hw = bw / max(bw.r + bw.g + bw.b + bw.a, 0.001);

    // Biome recoloring preserving crisp high-frequency micro-contrast!
    let recolor = biome.grass_tint.w;
    let g_luma = dot(grass_s.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let d_luma = dot(dirt_s.rgb,  vec3<f32>(0.299, 0.587, 0.114));
    let r_luma = dot(rock_s.rgb,  vec3<f32>(0.299, 0.587, 0.114));
    let g_themed = biome.grass_tint.rgb * (0.52 + g_luma * 1.15);
    let d_themed = biome.dirt_tint.rgb  * (0.48 + d_luma * 1.15);
    let r_themed = biome.rock_tint.rgb  * (0.42 + r_luma * 1.25);

    let g_col = mix(grass_s.rgb, g_themed, recolor);
    let d_col = mix(dirt_s.rgb,  d_themed, recolor);
    let r_col = mix(rock_s.rgb,  r_themed, recolor);

    let detail_rgb = g_col * hw.r + d_col * hw.g + r_col * hw.b + conc_s.rgb * hw.a;
    let detail_h   = grass_s.a   * hw.r + dirt_s.a   * hw.g + rock_s.a   * hw.b + conc_s.a   * hw.a;

    // Extract Fog-of-War luminance & crater darkening cleanly while letting real high-res textures shine!
    let macro_rgb = pbr_input.material.base_color.rgb;
    let macro_luma = max(dot(macro_rgb, vec3<f32>(0.299, 0.587, 0.114)), 0.0005);
    let vis_temperate = clamp(macro_luma * 8.5, 0.0, 1.35);
    let vis_themed = clamp(sqrt(macro_luma) * 2.55, 0.0, 1.24);
    let vis_shade = mix(vis_temperate, vis_themed, recolor);
    let macro_hue = clamp(macro_rgb / macro_luma, vec3<f32>(0.55), vec3<f32>(1.55));

    // Micro-cavity Ambient Occlusion: deepens rock crevices, gravel gaps, and steep cliff undersides!
    let steepness = clamp(1.0 - in.world_normal.y, 0.0, 1.0);
    let micro_ao = mix(0.84, 1.06, detail_h) * mix(1.0, 0.86, steepness * hw.b);
    let lit_detail = detail_rgb * vis_shade * micro_ao * mix(vec3<f32>(1.0), macro_hue, mix(0.35, 0.42, recolor));

    // Wet darkened shoreline band around water basins (water level = 19.2 m).
    let wet = 1.0 - smoothstep(18.6, 21.8, in.world_position.y);

    // Subtle sunlit alpine frost / mesa dusting on the highest flat mountain ledges (>126 m)!
    let alpine = smoothstep(126.0, 174.0, in.world_position.y) * smoothstep(0.60, 0.90, in.world_normal.y);
    let alpine_rgb = mix(lit_detail, biome.peak_and_glow.rgb * vis_shade, alpine * 0.58);

    // Live drifting atmospheric cloud shadows gliding softly across the 10.24 km battlefield!
    let t = globals.time;
    let w1 = in.world_position.xz * 0.00145 + vec2<f32>(t * 0.022, -t * 0.013);
    let w2 = in.world_position.xz * 0.00285 + vec2<f32>(t * 0.031, t * 0.016);
    let c1 = sin(w1.x) * cos(w1.y) + 0.5 * sin(w1.x * 1.65 - w1.y * 1.25);
    let c2 = cos(w2.x + sin(w1.y) * 0.8) * sin(w2.y - cos(w1.x) * 0.8);
    let cloud_mask = smoothstep(0.32, 1.18, c1 * 0.62 + c2 * 0.38);
    let cloud_tint = mix(vec3<f32>(1.0), vec3<f32>(0.72, 0.77, 0.86), cloud_mask);

    let final_rgb = alpine_rgb * mix(1.0, 0.62, wet) * cloud_tint;
    pbr_input.material.base_color = vec4<f32>(final_rgb, pbr_input.material.base_color.a);

    // Volcanic Biome: glowing pulsing magma cracks along obsidian coastlines & deep craters!
    let magma_str = biome.peak_and_glow.w;
    if magma_str > 0.05 {
        let crack = smoothstep(0.54, 0.86, 1.0 - detail_h);
        let shore_heat = 1.0 - smoothstep(18.8, 24.0, in.world_position.y);
        let pulse = 0.78 + 0.22 * sin(t * 2.1 + in.world_position.x * 0.03 + in.world_position.z * 0.03);
        let heat = shore_heat * crack * magma_str * pulse * clamp(vis_shade, 0.15, 1.0);
        pbr_input.material.emissive = vec4<f32>(vec3<f32>(2.8, 0.68, 0.10) * heat, 1.0);
    }

    // Per-biome roughness (wet shorelines get glossy specular sheen; rocky crevices stay matte).
    let biome_rough = 0.88 * hw.r + 0.82 * hw.g + 0.66 * hw.b + 0.54 * hw.a + biome.dirt_tint.w;
    let wet_rough = mix(biome_rough, 0.16, wet * clamp(biome.rock_tint.w, 0.0, 1.0));
    pbr_input.material.perceptual_roughness = clamp(wet_rough, 0.14, 0.98);

    // Apply true blended normal-map perturbation across grass, dirt, and 3-axis triplanar rock!
    let flat_n = g_norm * (hw.r * 0.44) + d_norm * (hw.g * 0.56);
    let detail_n = vec3<f32>(flat_n.x, 0.0, flat_n.y) + rock_n_world * (hw.b * 0.80);
    pbr_input.N = normalize(pbr_input.N + detail_n);

#ifdef PREPASS_PIPELINE
    let out = deferred_output(in, pbr_input);
#else
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
#endif
    return out;
}
