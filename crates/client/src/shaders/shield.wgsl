#import bevy_pbr::{
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    forward_io::{VertexOutput, FragmentOutput},
}

struct ShieldParams {
    // xyz = team/faction energy tint (linear RGB), w = base opacity multiplier
    color_and_alpha: vec4<f32>,
    // xyz = health ratio (x = hp/max_hp), y = hit ripple timer (0..1 decaying), z = flicker phase, w = radius_scale
    state_and_hit: vec4<f32>,
};

@group(2) @binding(100) var<uniform> shield: ShieldParams;

// Crisp procedural hexagonal lattice distance (0.0 on hex border, >0 inside cell).
fn hex_edge_dist(p: vec2<f32>) -> f32 {
    let s = vec2<f32>(1.0, 1.7320508);
    let h = s * 0.5;
    let a = (p - s * floor(p / s)) - h;
    let b = ((p - h) - s * floor((p - h) / s)) - h;
    let gv = select(b, a, dot(a, a) < dot(b, b));
    let ap = abs(gv);
    let c = max(dot(ap, normalize(s)), ap.x);
    return 0.5 - c;
}

@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let pbr_input = pbr_input_from_standard_material(in, is_front);
    let t = globals.time;
    let hp_frac = clamp(shield.state_and_hit.x, 0.0, 1.0);
    let hit_pulse = clamp(shield.state_and_hit.y, 0.0, 1.0);
    let phase = shield.state_and_hit.z;

    let n = normalize(in.world_normal);
    let v = normalize(pbr_input.V);
    let ndotv = abs(dot(n, v));

    // Strong Fresnel rim glow so the dome reads as a razor-sharp hollow energy shell!
    let fresnel = pow(1.0 - ndotv, 2.35);
    let inner_rim = pow(1.0 - ndotv, 5.2);

    // Triplanar-style spherical hex coordinates so hexagonal cells stay uniform over the curved dome.
    let obj_p = in.world_position.xyz;
    let hex_scale = 0.082;
    let uv_a = obj_p.xz * hex_scale;
    let uv_b = vec2<f32>(obj_p.x * 0.707 + obj_p.z * 0.707, obj_p.y * 1.15) * hex_scale;
    let uv_c = vec2<f32>(obj_p.z * 0.707 - obj_p.x * 0.707, obj_p.y * 1.15) * hex_scale;

    let wa = pow(abs(n.y), 3.0);
    let wb = pow(abs(n.x + n.z) * 0.707, 3.0);
    let wc = pow(abs(n.x - n.z) * 0.707, 3.0);
    let wsum = max(wa + wb + wc, 0.001);

    let d_hex = (hex_edge_dist(uv_a) * wa + hex_edge_dist(uv_b) * wb + hex_edge_dist(uv_c) * wc) / wsum;
    let hex_line = 1.0 - smoothstep(0.015, 0.075, d_hex);
    let hex_cell_glow = (1.0 - smoothstep(0.0, 0.22, d_hex)) * 0.28;

    // Gentle rising plasma scanline sweeping upward across the shield bubble.
    let scan = pow(0.5 + 0.5 * sin(in.world_position.y * 0.24 - t * 2.2 + phase), 12.0) * 0.35;

    // Low-HP warning flicker shifts tint gently toward incandescent amber-white.
    let low_warn = 1.0 - smoothstep(0.15, 0.45, hp_frac);
    let flicker = 1.0 - low_warn * 0.28 * (0.5 + 0.5 * sin(t * 18.0 + phase));
    let base_col = mix(shield.color_and_alpha.rgb, vec3<f32>(1.0, 0.52, 0.20), low_warn * 0.48);

    // Expanding concentric impact ripple wave when hit by incoming enemy artillery or plasma!
    let hit_wave = sin(in.world_position.y * 0.38 - (1.0 - hit_pulse) * 14.0) * 0.5 + 0.5;
    let impact_glow = hit_pulse * (0.45 + hex_line * 1.45 + hit_wave * 0.55);

    let energy = (
        0.045
        + fresnel * 0.72
        + inner_rim * 0.95
        + hex_line * (0.16 + fresnel * 0.68)
        + hex_cell_glow * fresnel
        + scan * (0.25 + fresnel * 0.75)
        + impact_glow
    ) * flicker;

    let hot_col = mix(base_col, vec3<f32>(0.92, 0.98, 1.0), clamp(inner_rim * 0.55 + hit_pulse * 0.55, 0.0, 0.85));
    let out_rgb = hot_col * (1.25 + energy * 2.15);
    let out_alpha = clamp(
        (0.03 + fresnel * 0.42 + hex_line * (0.10 + fresnel * 0.34) + scan * 0.14 + hit_pulse * 0.38)
        * shield.color_and_alpha.w,
        0.0,
        0.82,
    );

    var out: FragmentOutput;
    out.color = vec4<f32>(out_rgb * out_alpha, out_alpha);
    return out;
}
