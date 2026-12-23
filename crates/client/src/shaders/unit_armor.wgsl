#import bevy_pbr::{
    mesh_view_bindings::globals,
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
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
}
#endif

struct UnitArmorParams {
    // xyz = faction Fresnel rim tint, w = rim intensity
    rim_and_power: vec4<f32>,
    // xyz = micro-panel energy vein emissive color, w = vein intensity
    vein_and_strength: vec4<f32>,
    // x = clearcoat specular boost, y = top-lit curvature contrast, z = faction mode (0..3)
    clearcoat_and_mode: vec4<f32>,
};

@group(2) @binding(100) var<uniform> armor: UnitArmorParams;

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // Vertex alpha encodes per-part HDR emissive intensity (1.0 = solid armor, <0.90 = glowing core/visor).
    let raw_alpha = pbr_input.material.base_color.a;
    pbr_input.material.base_color.a = 1.0;

#ifdef PREPASS_PIPELINE
    let out = deferred_output(in, pbr_input);
#else
    let t = globals.time;
    let glow_mask = clamp((0.92 - raw_alpha) / 0.82, 0.0, 1.0);
    if glow_mask > 0.01 {
        let phase = t * 3.6 + (in.world_position.x + in.world_position.z) * 0.09;
        let pulse = 0.85 + 0.15 * sin(phase);
        let boost = glow_mask * 6.5 * pulse;
        pbr_input.material.emissive = vec4<f32>(pbr_input.material.base_color.rgb * boost, 1.0);
        pbr_input.material.perceptual_roughness = 0.15;
        pbr_input.material.metallic = 0.12;
    } else {
        // Subtle top-vs-underside grounded occlusion so hulls & treads feel weighty on the battlefield!
        let up_factor = clamp(pbr_input.N.y * 0.5 + 0.5, 0.0, 1.0);
        let ground_ao = mix(1.0 - armor.clearcoat_and_mode.y, 1.06, up_factor);
        pbr_input.material.base_color = vec4<f32>(
            pbr_input.material.base_color.rgb * ground_ao,
            1.0,
        );

        // Per-faction Fresnel edge rim + crisp sun-glint clearcoat lobe!
        let ndotv = clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0);
        let rim = pow(1.0 - ndotv, 2.9) * armor.rim_and_power.w;
        var emissive_acc = armor.rim_and_power.rgb * rim;

        // Subtle faction micro-circuitry / energy-conduit shimmer along armor seams!
        let mode = armor.clearcoat_and_mode.z;
        let vein_str = armor.vein_and_strength.w;
        if vein_str > 0.01 {
            let p_uv = in.uv * 4.0;
            var vein_mask = 0.0;
            if mode > 0.5 && mode < 1.5 {
                // Cybran: crisp pulsing crimson hex-circuit seams
                let pulse = 0.65 + 0.35 * sin(t * 2.8 + in.world_position.x * 0.18 - in.world_position.z * 0.18);
                let luma = dot(pbr_input.material.base_color.rgb, vec3<f32>(0.299, 0.587, 0.114));
                let groove = smoothstep(0.24, 0.08, luma);
                vein_mask = groove * pulse * 0.72;
            } else if mode > 1.5 && mode < 2.5 {
                // Aeon: pearlescent emerald filigree shimmer gliding softly across curved hulls
                let wave = 0.5 + 0.5 * sin(p_uv.x * 3.14159 + t * 1.9 + sin(p_uv.y * 3.14159));
                let line_m = smoothstep(0.92, 0.99, wave);
                vein_mask = line_m * 0.55;
            } else if mode > 2.5 {
                // Seraphim: radiant golden glyph resonance
                let g = abs(sin(p_uv.x * 4.712 + t * 1.2) * cos(p_uv.y * 4.712 - t * 0.9));
                vein_mask = (1.0 - smoothstep(0.0, 0.09, g)) * 0.48;
            }
            emissive_acc += armor.vein_and_strength.rgb * vein_mask * vein_str;
        }

        // Crisp secondary sun-reflection specular glint for glossy Aeon porcelain / Seraphim gold / UEF bevels!
        let sun_dir = normalize(vec3<f32>(-0.55, 0.67, 0.49));
        let half_v = normalize(sun_dir + pbr_input.V);
        let coat_glint = pow(max(dot(pbr_input.N, half_v), 0.0), 42.0) * armor.clearcoat_and_mode.x * 0.24;
        emissive_acc += vec3<f32>(1.0, 0.96, 0.88) * coat_glint;

        pbr_input.material.emissive = vec4<f32>(emissive_acc, 1.0);
    }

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
