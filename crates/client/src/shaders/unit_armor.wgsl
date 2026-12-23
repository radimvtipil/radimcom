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
    let glow_mask = clamp((0.92 - raw_alpha) / 0.82, 0.0, 1.0);
    if glow_mask > 0.01 {
        let phase = globals.time * 3.6 + (in.world_position.x + in.world_position.z) * 0.09;
        let pulse = 0.85 + 0.15 * sin(phase);
        let boost = glow_mask * 6.2 * pulse;
        pbr_input.material.emissive = vec4<f32>(pbr_input.material.base_color.rgb * boost, 1.0);
        pbr_input.material.perceptual_roughness = 0.16;
        pbr_input.material.metallic = 0.10;
    } else {
        // Subtle SupCom sky-tinted Fresnel edge rim so beveled steel hulls pop sharply over terrain!
        let ndotv = clamp(dot(pbr_input.N, pbr_input.V), 0.0, 1.0);
        let rim = pow(1.0 - ndotv, 3.2) * 0.16;
        let sky_rim = vec3<f32>(0.42, 0.64, 0.92) * rim;
        pbr_input.material.emissive = vec4<f32>(sky_rim, 1.0);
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
