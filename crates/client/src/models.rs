use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{Faction, TeamId, UnitKind};

/// High-detail procedural UEF mesh composer: builds beveled armor hulls, sloped glacis plates,
/// cylindrical barrels, parabolic radar dishes, and auto-generated box-projected UVs + tangents
/// for crisp PBR riveted panel-line normal mapping in a single draw call.
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            tangents: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
        }
    }

    #[inline]
    fn box_uv_and_tangent(p: Vec3, normal: Vec3) -> ([f32; 2], [f32; 4]) {
        let scale = 0.22;
        let ax = normal.x.abs();
        let ay = normal.y.abs();
        let az = normal.z.abs();
        if ay >= ax && ay >= az {
            let t = Vec3::X;
            ([p.x * scale, p.z * scale], [t.x, t.y, t.z, 1.0])
        } else if ax >= az {
            let t = Vec3::Z;
            ([p.z * scale, p.y * scale], [t.x, t.y, t.z, 1.0])
        } else {
            let t = Vec3::X;
            ([p.x * scale, p.y * scale], [t.x, t.y, t.z, 1.0])
        }
    }

    fn push_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: [f32; 4]) {
        let normal_v = (b - a).cross(c - a).normalize_or_zero();
        let normal = normal_v.to_array();
        let base = self.positions.len() as u32;
        for p in [a, b, c, d] {
            let (uv, tan) = Self::box_uv_and_tangent(p, normal_v);
            self.positions.push(p.to_array());
            self.normals.push(normal);
            self.tangents.push(tan);
            self.uvs.push(uv);
            self.colors.push(color);
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn push_tri(&mut self, a: Vec3, b: Vec3, c: Vec3, color: [f32; 4]) {
        let normal_v = (b - a).cross(c - a).normalize_or_zero();
        let normal = normal_v.to_array();
        let base = self.positions.len() as u32;
        for p in [a, b, c] {
            let (uv, tan) = Self::box_uv_and_tangent(p, normal_v);
            self.positions.push(p.to_array());
            self.normals.push(normal);
            self.tangents.push(tan);
            self.uvs.push(uv);
            self.colors.push(color);
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    fn add_box(&mut self, center: Vec3, size: Vec3, color: [f32; 4]) {
        self.add_rotated_box(center, size, Quat::IDENTITY, color);
    }

    fn add_rotated_box(&mut self, center: Vec3, size: Vec3, rot: Quat, color: [f32; 4]) {
        let h = size * 0.5;
        let v = |sx: f32, sy: f32, sz: f32| center + rot * Vec3::new(sx * h.x, sy * h.y, sz * h.z);
        let p000 = v(-1.0, -1.0, -1.0);
        let p100 = v(1.0, -1.0, -1.0);
        let p110 = v(1.0, 1.0, -1.0);
        let p010 = v(-1.0, 1.0, -1.0);
        let p001 = v(-1.0, -1.0, 1.0);
        let p101 = v(1.0, -1.0, 1.0);
        let p111 = v(1.0, 1.0, 1.0);
        let p011 = v(-1.0, 1.0, 1.0);

        self.push_quad(p001, p101, p111, p011, color);
        self.push_quad(p100, p000, p010, p110, color);
        self.push_quad(p101, p100, p110, p111, color);
        self.push_quad(p000, p001, p011, p010, color);
        self.push_quad(p011, p111, p110, p010, color);
        self.push_quad(p000, p100, p101, p001, color);
    }

    /// Add a beveled trapezoidal armor hull/turret (`bottom_xz` tapers smoothly to `top_xz` over `height`).
    fn add_tapered_box(
        &mut self,
        base_center: Vec3,
        bottom_xz: Vec2,
        top_xz: Vec2,
        height: f32,
        top_offset_xz: Vec2,
        color: [f32; 4],
    ) {
        let hb = bottom_xz * 0.5;
        let ht = top_xz * 0.5;
        let tc = base_center + Vec3::new(top_offset_xz.x, height, top_offset_xz.y);

        let b00 = base_center + Vec3::new(-hb.x, 0.0, -hb.y);
        let b10 = base_center + Vec3::new(hb.x, 0.0, -hb.y);
        let b11 = base_center + Vec3::new(hb.x, 0.0, hb.y);
        let b01 = base_center + Vec3::new(-hb.x, 0.0, hb.y);

        let t00 = tc + Vec3::new(-ht.x, 0.0, -ht.y);
        let t10 = tc + Vec3::new(ht.x, 0.0, -ht.y);
        let t11 = tc + Vec3::new(ht.x, 0.0, ht.y);
        let t01 = tc + Vec3::new(-ht.x, 0.0, ht.y);

        self.push_quad(b01, b11, t11, t01, color); // +Z front glacis
        self.push_quad(b10, b00, t00, t10, color); // -Z rear
        self.push_quad(b11, b10, t10, t11, color); // +X right
        self.push_quad(b00, b01, t01, t00, color); // -X left
        self.push_quad(t01, t11, t10, t00, color); // +Y top
        self.push_quad(b00, b10, b11, b01, color); // -Y bottom
    }

    /// Add a vertical cylinder/cone/octagonal ring centered at `base_center` rising by `height`.
    fn add_cylinder(
        &mut self,
        base_center: Vec3,
        bottom_r: f32,
        top_r: f32,
        height: f32,
        sides: usize,
        color: [f32; 4],
    ) {
        let step = std::f32::consts::TAU / sides as f32;
        let top_c = base_center + Vec3::new(0.0, height, 0.0);

        for i in 0..sides {
            let a0 = i as f32 * step;
            let a1 = (i + 1) as f32 * step;
            let b0 = base_center + Vec3::new(a0.cos() * bottom_r, 0.0, a0.sin() * bottom_r);
            let b1 = base_center + Vec3::new(a1.cos() * bottom_r, 0.0, a1.sin() * bottom_r);
            let t0 = top_c + Vec3::new(a0.cos() * top_r, 0.0, a0.sin() * top_r);
            let t1 = top_c + Vec3::new(a1.cos() * top_r, 0.0, a1.sin() * top_r);

            self.push_quad(b1, b0, t0, t1, color);

            if top_r > 0.01 {
                self.push_tri(top_c, t1, t0, color);
            }
            if bottom_r > 0.01 {
                self.push_tri(base_center, b0, b1, color);
            }
        }
    }

    /// Add an arbitrarily oriented cylindrical cannon barrel / hydraulic piston from `start` to `end`.
    fn add_tube(&mut self, start: Vec3, end: Vec3, r_start: f32, r_end: f32, sides: usize, color: [f32; 4]) {
        let axis = end - start;
        let len = axis.length();
        if len < 1e-4 {
            return;
        }
        let dir = axis / len;
        let up = if dir.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
        let u = dir.cross(up).normalize();
        let v = dir.cross(u).normalize();

        let step = std::f32::consts::TAU / sides as f32;
        for i in 0..sides {
            let a0 = i as f32 * step;
            let a1 = (i + 1) as f32 * step;
            let n0 = u * a0.cos() + v * a0.sin();
            let n1 = u * a1.cos() + v * a1.sin();

            let s0 = start + n0 * r_start;
            let s1 = start + n1 * r_start;
            let e0 = end + n0 * r_end;
            let e1 = end + n1 * r_end;

            self.push_quad(s0, s1, e1, e0, color);
            if r_end > 0.01 {
                self.push_tri(end, e0, e1, color);
            }
        }
    }

    /// Add a realistic concave parabolic radar dish facing `+Z` (tilted slightly upward).
    fn add_parabolic_dish(
        &mut self,
        center: Vec3,
        radius: f32,
        depth: f32,
        tilt_x: f32,
        back_col: [f32; 4],
        face_col: [f32; 4],
    ) {
        let rot = Quat::from_rotation_x(tilt_x);
        let segs = 12usize;
        let step = std::f32::consts::TAU / segs as f32;
        let apex = center;
        for i in 0..segs {
            let a0 = i as f32 * step;
            let a1 = (i + 1) as f32 * step;
            let m0 = center + rot * Vec3::new(a0.cos() * radius * 0.55, a0.sin() * radius * 0.55, depth * 0.35);
            let m1 = center + rot * Vec3::new(a1.cos() * radius * 0.55, a1.sin() * radius * 0.55, depth * 0.35);
            let o0 = center + rot * Vec3::new(a0.cos() * radius, a0.sin() * radius, depth);
            let o1 = center + rot * Vec3::new(a1.cos() * radius, a1.sin() * radius, depth);

            // Inner shiny reflector face (+Z).
            self.push_tri(apex, m0, m1, face_col);
            self.push_quad(m0, o0, o1, m1, face_col);
            // Outer armored dish backing (-Z).
            self.push_tri(apex, m1, m0, back_col);
            self.push_quad(m1, o1, o0, m0, back_col);
        }
    }

    fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, self.tangents);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// Generate a crisp repeating 256×256 per-faction PBR texture triplet:
/// `(albedo_detail, tangent_normal_map, metallic_roughness_map)` (glTF convention: G=roughness, B=metallic).
///
/// - **UEF**: Riveted heavy naval steel plates, recessed weld seams, corner bolts & brushed metal grain.
/// - **Cybran**: Dark carbon-titanium hexagonal stealth cells, diagonal ribs & crimson circuit seams.
/// - **Aeon**: Smooth pearlescent porcelain-alloy curves, concentric rings & fine energy channels.
/// - **Seraphim**: Hammered ceremonial bronze-ivory armor scales & curved luminous glyph channels.
pub fn build_faction_armor_pbr_textures(faction: Faction) -> (Image, Image, Image) {
    let size = 256usize;
    let mut height = vec![0.5f32; size * size];
    let mut albedo = vec![0u8; size * size * 4];
    let mut mr_rgba = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let grain = ((((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) & 255) as f32)
                / 255.0
                - 0.5)
                * 0.055;
            let brush = ((((y.wrapping_mul(83492791) ^ (x / 8)) & 255) as f32) / 255.0 - 0.5)
                * 0.04;

            let (h, rgb_mul, rough, metal): (f32, [f32; 3], f32, f32) = match faction {
                Faction::Uef => {
                    // Heavy riveted industrial steel armor plates with chamfered bevels & corner bolts.
                    let mx = x % 64;
                    let my = y % 64;
                    let on_major_seam = mx <= 1 || mx >= 63 || my <= 1 || my >= 63;
                    let on_bevel = !on_major_seam && (mx == 2 || mx == 62 || my == 2 || my == 62);
                    let on_sub_seam = (x % 32 == 0) && (my > 10 && my < 54);
                    let rx = mx.min(64 - mx);
                    let ry = my.min(64 - my);
                    let is_rivet = (rx == 6 || rx == 7) && (ry == 6 || ry == 7);
                    // Subtle recessed ventilation louvers on alternate plates.
                    let panel_id = ((x / 64) * 7 + (y / 64) * 13) & 3;
                    let is_vent = panel_id == 2 && (mx > 16 && mx < 48) && (my > 22 && my < 42) && (my % 4 == 0);
                    let panel_shade = match panel_id {
                        0 => 0.96,
                        1 => 1.01,
                        2 => 0.91,
                        _ => 1.04,
                    };

                    if on_major_seam {
                        (0.10, [0.50, 0.52, 0.56], 0.68, 0.40)
                    } else if is_vent {
                        (0.16, [0.42, 0.45, 0.50], 0.62, 0.55)
                    } else if on_sub_seam {
                        (0.26, [0.70, 0.72, 0.75], 0.54, 0.58)
                    } else if is_rivet {
                        (0.88, [1.08, 1.09, 1.10], 0.22, 0.90)
                    } else if on_bevel {
                        (0.68, [1.06, 1.07, 1.08], 0.24, 0.86)
                    } else {
                        let s = (panel_shade + grain + brush).clamp(0.76, 1.08);
                        (0.50 + grain * 0.45, [s * 0.99, s, s * 1.02], (0.34 + grain * 1.1).clamp(0.22, 0.50), 0.72)
                    }
                }
                Faction::Cybran => {
                    // Hexagonal stealth carbon-titanium cells + sharp diagonal ribs + dark recessed circuit channels.
                    let fx = x as f32 / 32.0;
                    let fy = y as f32 / 27.7128; // sqrt(3)/2 * 32 for crisp seamless hex pitch
                    let row = fy.floor() as i32;
                    let sx = fx + if (row & 1) != 0 { 0.5 } else { 0.0 };
                    let lx = sx.fract() - 0.5;
                    let ly = fy.fract() - 0.5;
                    let hex_d = lx.abs().max(lx.abs() * 0.5 + ly.abs() * 0.866);
                    let on_hex_groove = hex_d > 0.445;
                    let on_hex_ridge = !on_hex_groove && hex_d > 0.395;
                    let diag = ((x + y) % 64) as i32;
                    let on_rib = diag <= 2 || diag >= 62;
                    let cell_hash = (((sx.floor() as i32).wrapping_mul(17) ^ row.wrapping_mul(31)) & 3) as usize;
                    let cell_shade = [0.90, 0.97, 0.85, 1.02][cell_hash];

                    if on_rib {
                        (0.84, [1.04, 0.94, 0.95], 0.22, 0.88)
                    } else if on_hex_groove {
                        // Recessed crimson-tinted seam channel
                        (0.10, [0.58, 0.38, 0.40], 0.55, 0.45)
                    } else if on_hex_ridge {
                        (0.66, [1.05, 1.00, 1.02], 0.25, 0.84)
                    } else {
                        let weave = if ((x / 2 + y / 2) & 1) == 0 { 0.025 } else { -0.025 };
                        let s = (cell_shade + grain * 0.8 + weave).clamp(0.72, 1.06);
                        (0.50 + weave * 1.4, [s, s * 0.98, s * 1.01], (0.30 + weave).clamp(0.20, 0.42), 0.78)
                    }
                }
                Faction::Aeon => {
                    // Sculpted smooth pearlescent porcelain-alloy curves with concentric energy filigree rings.
                    let u = (x as f32 / size as f32) * std::f32::consts::TAU;
                    let v = (y as f32 / size as f32) * std::f32::consts::TAU;
                    // Smooth flowing sinusoidal panel contours (100% periodic!).
                    let flow = (u * 2.0 + (v * 2.0).sin() * 0.8).sin() * 0.5 + 0.5;
                    let ring_wave = ((u * 4.0).cos() * (v * 4.0).cos()).abs();
                    let on_filigree = (flow - 0.5).abs() < 0.042;
                    let on_gold_trim = !on_filigree && (flow - 0.5).abs() < 0.075;
                    let on_node = ring_wave > 0.93;

                    if on_filigree {
                        (0.18, [0.76, 1.04, 0.94], 0.18, 0.65)
                    } else if on_gold_trim {
                        (0.74, [1.08, 1.05, 0.94], 0.16, 0.82)
                    } else if on_node {
                        (0.82, [1.06, 1.08, 1.05], 0.14, 0.75)
                    } else {
                        let pearl = 0.96 + (flow - 0.5) * 0.08 + grain * 0.35;
                        (0.52 + (flow - 0.5) * 0.16, [pearl * 0.99, pearl * 1.02, pearl * 1.01], 0.20, 0.42)
                    }
                }
                Faction::Seraphim => {
                    // Hammered bronze-ivory organic overlapping armor scales & glowing solar glyph grooves.
                    let u = (x as f32 / size as f32) * std::f32::consts::TAU;
                    let v = (y as f32 / size as f32) * std::f32::consts::TAU;
                    let scale_x = (x as f32 / 32.0) + ((y / 32) & 1) as f32 * 0.5;
                    let scale_y = y as f32 / 32.0;
                    let lx = scale_x.fract() - 0.5;
                    let ly = scale_y.fract() - 0.5;
                    let rad = (lx * lx + ly * ly * 1.25).sqrt();
                    let on_scale_edge = (rad - 0.46).abs() < 0.055;
                    let glyph = ((u * 3.0 + v * 3.0).sin() * (u * 3.0 - v * 3.0).cos()).abs();
                    let on_glyph = glyph < 0.045 && rad < 0.36;
                    let hammer = ((u * 12.0).sin() * (v * 12.0).cos()) * 0.04;

                    if on_glyph {
                        (0.20, [1.10, 0.98, 0.72], 0.18, 0.92)
                    } else if on_scale_edge {
                        (0.16, [0.64, 0.58, 0.48], 0.46, 0.62)
                    } else {
                        let dome = (0.48 - rad).max(0.0) * 0.85;
                        let s = (0.94 + dome * 0.22 + hammer + grain * 0.5).clamp(0.78, 1.09);
                        (0.42 + dome * 0.55 + hammer, [s * 1.04, s * 1.00, s * 0.92], (0.26 - dome * 0.10).clamp(0.16, 0.36), 0.82)
                    }
                }
            };

            height[y * size + x] = h;
            let off = (y * size + x) * 4;
            albedo[off] = (rgb_mul[0] * 238.0).clamp(48.0, 255.0) as u8;
            albedo[off + 1] = (rgb_mul[1] * 238.0).clamp(48.0, 255.0) as u8;
            albedo[off + 2] = (rgb_mul[2] * 238.0).clamp(48.0, 255.0) as u8;
            albedo[off + 3] = 255;

            // glTF Metallic-Roughness packing: G = perceptual roughness, B = metallic!
            mr_rgba[off] = 255;
            mr_rgba[off + 1] = (rough.clamp(0.08, 0.96) * 255.0) as u8;
            mr_rgba[off + 2] = (metal.clamp(0.0, 1.0) * 255.0) as u8;
            mr_rgba[off + 3] = 255;
        }
    }

    // Derive crisp 3×3 Scharr tangent-space normal map from armor plate heights!
    let mut normal_rgba = vec![0u8; size * size * 4];
    let strength = match faction {
        Faction::Uef => 2.9f32,
        Faction::Cybran => 3.2,
        Faction::Aeon => 2.1,
        Faction::Seraphim => 2.7,
    };
    for y in 0..size {
        let ym = (y + size - 1) % size;
        let yp = (y + 1) % size;
        for x in 0..size {
            let xm = (x + size - 1) % size;
            let xp = (x + 1) % size;
            let gx = (3.0 * height[ym * size + xp] + 10.0 * height[y * size + xp] + 3.0 * height[yp * size + xp])
                - (3.0 * height[ym * size + xm] + 10.0 * height[y * size + xm] + 3.0 * height[yp * size + xm]);
            let gy = (3.0 * height[yp * size + xm] + 10.0 * height[yp * size + x] + 3.0 * height[yp * size + xp])
                - (3.0 * height[ym * size + xm] + 10.0 * height[ym * size + x] + 3.0 * height[ym * size + xp]);
            let n = Vec3::new((-gx / 16.0) * strength, (-gy / 16.0) * strength, 1.0).normalize();
            let off = (y * size + x) * 4;
            normal_rgba[off] = ((n.x * 0.5 + 0.5) * 255.0) as u8;
            normal_rgba[off + 1] = ((n.y * 0.5 + 0.5) * 255.0) as u8;
            normal_rgba[off + 2] = ((n.z * 0.5 + 0.5) * 255.0) as u8;
            normal_rgba[off + 3] = 255;
        }
    }

    let make_repeating = |data: Vec<u8>, format: TextureFormat| {
        let mut img = Image::new(
            Extent3d {
                width: size as u32,
                height: size as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            format,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        img.sampler = ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            address_mode_u: bevy::image::ImageAddressMode::Repeat,
            address_mode_v: bevy::image::ImageAddressMode::Repeat,
            mag_filter: bevy::image::ImageFilterMode::Linear,
            min_filter: bevy::image::ImageFilterMode::Linear,
            ..default()
        });
        img
    };

    (
        make_repeating(albedo, TextureFormat::Rgba8UnormSrgb),
        make_repeating(normal_rgba, TextureFormat::Rgba8Unorm),
        make_repeating(mr_rgba, TextureFormat::Rgba8Unorm),
    )
}

struct Palette {
    primary: [f32; 4],
    secondary: [f32; 4],
    trim: [f32; 4],
    dark: [f32; 4],
    steel: [f32; 4],
    barrel: [f32; 4],
    /// HDR-boosted vertex colors (>1.0) trigger soft HDR Bloom on visors, reactors & cores!
    glow: [f32; 4],
}

fn team_palette(team: TeamId) -> Palette {
    match team {
        0 => Palette {
            // Player 1 (NW): UEF Steel Blue + Electric Cyan HDR glow
            primary: [0.16, 0.44, 0.78, 1.0],
            secondary: [0.28, 0.56, 0.88, 1.0],
            trim: [0.46, 0.54, 0.62, 1.0],
            dark: [0.12, 0.14, 0.18, 1.0],
            steel: [0.54, 0.60, 0.66, 1.0],
            barrel: [0.26, 0.29, 0.34, 1.0],
            glow: [0.24, 0.86, 1.0, 0.14],
        },
        1 => Palette {
            // Player 2 (SE): Crimson Red + Fiery Orange-Red HDR glow
            primary: [0.74, 0.16, 0.15, 1.0],
            secondary: [0.88, 0.30, 0.24, 1.0],
            trim: [0.56, 0.48, 0.48, 1.0],
            dark: [0.15, 0.12, 0.13, 1.0],
            steel: [0.56, 0.52, 0.52, 1.0],
            barrel: [0.28, 0.24, 0.24, 1.0],
            glow: [1.0, 0.44, 0.14, 0.14],
        },
        2 => Palette {
            // Player 3 (SW): Tactical Emerald Green + Mint HDR glow
            primary: [0.14, 0.62, 0.34, 1.0],
            secondary: [0.24, 0.78, 0.46, 1.0],
            trim: [0.46, 0.58, 0.50, 1.0],
            dark: [0.11, 0.16, 0.13, 1.0],
            steel: [0.52, 0.60, 0.55, 1.0],
            barrel: [0.24, 0.30, 0.26, 1.0],
            glow: [0.24, 1.0, 0.54, 0.14],
        },
        3 => Palette {
            // Player 4 (NE): Imperial Gold / Ochre + Solar-Amber HDR glow
            primary: [0.78, 0.58, 0.14, 1.0],
            secondary: [0.92, 0.74, 0.24, 1.0],
            trim: [0.60, 0.55, 0.44, 1.0],
            dark: [0.16, 0.14, 0.10, 1.0],
            steel: [0.60, 0.57, 0.50, 1.0],
            barrel: [0.30, 0.27, 0.22, 1.0],
            glow: [1.0, 0.84, 0.22, 0.14],
        },
        4 => Palette {
            // Player 5 (W-Mid-N): Royal Violet + Amethyst HDR glow
            primary: [0.50, 0.24, 0.76, 1.0],
            secondary: [0.66, 0.38, 0.90, 1.0],
            trim: [0.54, 0.48, 0.62, 1.0],
            dark: [0.14, 0.11, 0.18, 1.0],
            steel: [0.56, 0.52, 0.62, 1.0],
            barrel: [0.26, 0.23, 0.32, 1.0],
            glow: [0.78, 0.42, 1.0, 0.14],
        },
        5 => Palette {
            // Player 6 (E-Mid-S): Burnt Orange + Amber HDR glow
            primary: [0.84, 0.40, 0.10, 1.0],
            secondary: [0.96, 0.54, 0.20, 1.0],
            trim: [0.60, 0.52, 0.44, 1.0],
            dark: [0.17, 0.12, 0.09, 1.0],
            steel: [0.58, 0.54, 0.48, 1.0],
            barrel: [0.30, 0.24, 0.20, 1.0],
            glow: [1.0, 0.62, 0.18, 0.14],
        },
        6 => Palette {
            // Player 7 (W-Mid-S): Arctic Teal / Cyan + Ice HDR glow
            primary: [0.12, 0.64, 0.70, 1.0],
            secondary: [0.24, 0.80, 0.86, 1.0],
            trim: [0.46, 0.58, 0.60, 1.0],
            dark: [0.10, 0.16, 0.17, 1.0],
            steel: [0.52, 0.60, 0.62, 1.0],
            barrel: [0.24, 0.30, 0.32, 1.0],
            glow: [0.26, 0.96, 1.0, 0.14],
        },
        _ => Palette {
            // Player 8 (E-Mid-N): Magenta / Rose + Neon Pink HDR glow
            primary: [0.76, 0.22, 0.54, 1.0],
            secondary: [0.90, 0.38, 0.68, 1.0],
            trim: [0.58, 0.48, 0.54, 1.0],
            dark: [0.16, 0.11, 0.14, 1.0],
            steel: [0.58, 0.52, 0.56, 1.0],
            barrel: [0.28, 0.23, 0.26, 1.0],
            glow: [1.0, 0.38, 0.78, 0.14],
        },
    }
}

/// Hip pivot `(x_offset, y_height)` for bipedal mechs with articulated swinging legs!
pub fn mech_leg_hip(kind: UnitKind) -> Option<(f32, f32)> {
    match kind {
        UnitKind::Acu => Some((3.1, 7.6)),
        UnitKind::MechMarine => Some((1.1, 3.1)),
        UnitKind::Mongoose => Some((1.8, 4.6)),
        UnitKind::Titan => Some((2.2, 5.6)),
        UnitKind::Percival => Some((3.2, 7.0)),
        UnitKind::Sacu => Some((2.8, 7.0)),
        UnitKind::GalacticColossus => Some((6.2, 16.5)),
        UnitKind::Ythotha => Some((5.8, 15.5)),
        _ => None,
    }
}

/// Articulated leg attachment point & gait parameters for both bipedal walkers and 4/6-leg Cybran spiders!
#[derive(Copy, Clone, Debug)]
pub struct LegMount {
    pub offset: Vec3,
    pub base_yaw: f32,
    pub phase_offset: f32,
    pub swing_sign: f32,
    pub spider: bool,
}

pub fn unit_leg_mounts(kind: UnitKind, faction: Faction) -> Vec<LegMount> {
    use std::f32::consts::PI;
    if let Some((hx, hy)) = mech_leg_hip(kind) {
        return vec![
            LegMount {
                offset: Vec3::new(-hx, hy, 0.0),
                base_yaw: 0.0,
                phase_offset: 0.0,
                swing_sign: 1.0,
                spider: false,
            },
            LegMount {
                offset: Vec3::new(hx, hy, 0.0),
                base_yaw: 0.0,
                phase_offset: PI,
                swing_sign: 1.0,
                spider: false,
            },
        ];
    }
    match (faction, kind) {
        // Cybran Mantis (4-legged fast spider bot)
        (Faction::Cybran, UnitKind::Striker) => vec![
            LegMount { offset: Vec3::new(-2.0, 1.9, 1.7), base_yaw: PI + 0.65, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(2.0, 1.9, 1.7), base_yaw: -0.65, phase_offset: PI, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(-2.0, 1.9, -1.7), base_yaw: PI - 0.65, phase_offset: PI, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(2.0, 1.9, -1.7), base_yaw: 0.65, phase_offset: 0.0, swing_sign: -1.0, spider: true },
        ],
        // Cybran Deceiver (4-legged stealth spider)
        (Faction::Cybran, UnitKind::MobileShield) => vec![
            LegMount { offset: Vec3::new(-2.3, 2.2, 2.1), base_yaw: PI + 0.65, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(2.3, 2.2, 2.1), base_yaw: -0.65, phase_offset: PI, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(-2.3, 2.2, -2.1), base_yaw: PI - 0.65, phase_offset: PI, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(2.3, 2.2, -2.1), base_yaw: 0.65, phase_offset: 0.0, swing_sign: -1.0, spider: true },
        ],
        // Cybran Monkeylord (6-legged colossal spiderbot — classic alternating tripod gait!)
        (_, UnitKind::Monkeylord) => vec![
            LegMount { offset: Vec3::new(-9.4, 8.2, 7.2), base_yaw: PI + 0.46, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-9.8, 8.2, 0.0), base_yaw: PI, phase_offset: PI, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-9.4, 8.2, -7.2), base_yaw: PI - 0.46, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(9.4, 8.2, 7.2), base_yaw: -0.46, phase_offset: PI, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(9.8, 8.2, 0.0), base_yaw: 0.0, phase_offset: 0.0, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(9.4, 8.2, -7.2), base_yaw: 0.46, phase_offset: PI, swing_sign: -1.0, spider: true },
        ],
        // Cybran Megalith (6-legged heavy crab dreadnought)
        (_, UnitKind::Megalith) => vec![
            LegMount { offset: Vec3::new(-12.2, 8.8, 8.2), base_yaw: PI + 0.42, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-12.6, 8.8, 0.0), base_yaw: PI, phase_offset: PI, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-12.2, 8.8, -8.2), base_yaw: PI - 0.42, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(12.2, 8.8, 8.2), base_yaw: -0.42, phase_offset: PI, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(12.6, 8.8, 0.0), base_yaw: 0.0, phase_offset: 0.0, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(12.2, 8.8, -8.2), base_yaw: 0.42, phase_offset: PI, swing_sign: -1.0, spider: true },
        ],
        // Cybran Scathis (6-legged rapid-fire artillery spider)
        (_, UnitKind::Scathis) => vec![
            LegMount { offset: Vec3::new(-10.0, 7.6, 8.0), base_yaw: PI + 0.46, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-10.4, 7.6, 0.0), base_yaw: PI, phase_offset: PI, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(-10.0, 7.6, -8.0), base_yaw: PI - 0.46, phase_offset: 0.0, swing_sign: 1.0, spider: true },
            LegMount { offset: Vec3::new(10.0, 7.6, 8.0), base_yaw: -0.46, phase_offset: PI, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(10.4, 7.6, 0.0), base_yaw: 0.0, phase_offset: 0.0, swing_sign: -1.0, spider: true },
            LegMount { offset: Vec3::new(10.0, 7.6, -8.0), base_yaw: 0.46, phase_offset: PI, swing_sign: -1.0, spider: true },
        ],
        _ => Vec::new(),
    }
}

fn faction_palette(team: TeamId, faction: Faction) -> Palette {
    let mut p = team_palette(team);
    match faction {
        Faction::Uef => {}
        Faction::Cybran => {
            // Cybran Nation: sleek obsidian-carbon armor, crimson-tinted dark gunmetal trim & blazing scarlet eyes!
            p.primary = [p.primary[0] * 0.72 + 0.06, p.primary[1] * 0.62, p.primary[2] * 0.66, 1.0];
            p.secondary = [p.secondary[0] * 0.78 + 0.08, p.secondary[1] * 0.65, p.secondary[2] * 0.68, 1.0];
            p.trim = [0.36, 0.20, 0.24, 1.0];
            p.dark = [0.06, 0.05, 0.08, 1.0];
            p.steel = [0.30, 0.27, 0.33, 1.0];
            p.barrel = [0.16, 0.13, 0.17, 1.0];
            p.glow = [1.0, 0.14, 0.24, 0.14];
        }
        Faction::Aeon => {
            // Aeon Illuminate: gleaming pearl-ivory armor, burnished champagne-gold trim & radiant emerald cores!
            p.primary = [
                (p.primary[0] * 0.78 + 0.16).min(0.96),
                (p.primary[1] * 0.78 + 0.16).min(0.96),
                (p.primary[2] * 0.78 + 0.16).min(0.96),
                1.0,
            ];
            p.secondary = [0.86, 0.88, 0.84, 1.0];
            p.trim = [0.84, 0.72, 0.34, 1.0];
            p.dark = [0.16, 0.18, 0.20, 1.0];
            p.steel = [0.78, 0.82, 0.80, 1.0];
            p.barrel = [0.68, 0.60, 0.34, 1.0];
            p.glow = [0.16, 1.0, 0.56, 0.14];
        }
        Faction::Seraphim => {
            // Seraphim: ornate alien sun-gold & temple-bronze armor with blazing golden-amber quantum cores!
            p.primary = [
                (p.primary[0] * 0.72 + 0.24).min(0.98),
                (p.primary[1] * 0.68 + 0.18).min(0.92),
                (p.primary[2] * 0.52 + 0.06).min(0.84),
                1.0,
            ];
            p.secondary = [0.88, 0.72, 0.30, 1.0];
            p.trim = [0.98, 0.84, 0.42, 1.0];
            p.dark = [0.22, 0.15, 0.08, 1.0];
            p.steel = [0.82, 0.68, 0.38, 1.0];
            p.barrel = [0.58, 0.44, 0.18, 1.0];
            p.glow = [1.0, 0.78, 0.16, 0.14];
        }
    }
    p
}

/// Build an articulated mech leg mesh hanging cleanly from its hip pivot at `(0, 0, 0)` down to `-hip_y`.
pub fn build_mech_leg_mesh(kind: UnitKind, team: TeamId, faction: Faction) -> Option<Mesh> {
    let p = faction_palette(team, faction);
    let mut b = MeshBuilder::new();
    match kind {
        UnitKind::Acu => {
            let hy = 7.6f32;
            // Heavy armored thigh + hip joint cylinder.
            b.add_cylinder(Vec3::new(0.0, -0.4, 0.0), 1.0, 1.0, 0.8, 8, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 4.8 - hy, 0.0), Vec2::new(2.5, 2.9), Vec2::new(2.2, 2.5), 2.8, Vec2::ZERO, p.secondary);
            // Armored lower shin + hydraulic piston + knee guard.
            b.add_tapered_box(Vec3::new(0.0, 1.6 - hy, -0.1), Vec2::new(2.4, 2.8), Vec2::new(2.8, 3.2), 3.2, Vec2::new(0.0, 0.3), p.primary);
            b.add_box(Vec3::new(0.0, 4.6 - hy, 1.6), Vec3::new(2.2, 1.4, 0.9), p.trim);
            b.add_tube(Vec3::new(0.0, 1.8 - hy, -1.4), Vec3::new(0.0, 5.2 - hy, -1.0), 0.35, 0.35, 6, p.steel);
            // Wide armored UEF mech foot with toe claw.
            b.add_tapered_box(Vec3::new(0.0, -hy, 0.3), Vec2::new(3.4, 5.8), Vec2::new(2.6, 4.4), 1.6, Vec2::ZERO, p.dark);
            b.add_box(Vec3::new(0.0, 0.55 - hy, 3.3), Vec3::new(1.8, 1.1, 1.2), p.steel);
            Some(b.build())
        }
        UnitKind::MechMarine => {
            let hy = 3.1f32;
            // Agile reverse-jointed bipedal walker leg with knee armor plate.
            b.add_box(Vec3::new(0.0, 0.25 - hy, 0.3), Vec3::new(1.0, 0.5, 1.8), p.dark);
            b.add_tube(Vec3::new(0.0, 0.5 - hy, 0.0), Vec3::new(0.0, 1.9 - hy, -0.45), 0.36, 0.32, 6, p.steel);
            b.add_tube(Vec3::new(0.0, 1.9 - hy, -0.45), Vec3::new(0.0, 3.1 - hy, 0.1), 0.36, 0.40, 6, p.primary);
            b.add_box(Vec3::new(0.0, 1.9 - hy, -0.1), Vec3::new(0.75, 0.65, 0.65), p.trim);
            Some(b.build())
        }
        UnitKind::Mongoose => {
            let hy = 4.6f32;
            // Heavy armored UEF T2 Gatling Bot chicken-walker leg with hydraulic stabilizer!
            b.add_tapered_box(Vec3::new(0.0, -hy, 0.4), Vec2::new(1.8, 3.2), Vec2::new(1.3, 2.2), 0.85, Vec2::ZERO, p.dark);
            b.add_tube(Vec3::new(0.0, 0.85 - hy, -0.1), Vec3::new(0.0, 2.7 - hy, -0.8), 0.52, 0.48, 8, p.steel);
            b.add_tube(Vec3::new(0.0, 2.7 - hy, -0.8), Vec3::new(0.0, 4.6 - hy, 0.15), 0.55, 0.62, 8, p.primary);
            b.add_box(Vec3::new(0.0, 2.8 - hy, -0.25), Vec2::new(1.2, 1.1).extend(1.1), p.trim);
            Some(b.build())
        }
        UnitKind::Titan => {
            let hy = 5.6f32;
            // T3 Titan sleek armored biped assault leg with knee shield!
            b.add_tapered_box(Vec3::new(0.0, -hy, 0.4), Vec2::new(2.2, 3.8), Vec2::new(1.6, 2.8), 1.0, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 1.0 - hy, -0.2), Vec2::new(1.5, 1.8), Vec2::new(1.9, 2.2), 2.4, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 3.4 - hy, 0.0), Vec2::new(1.7, 2.0), Vec2::new(1.5, 1.8), 2.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 3.3 - hy, 1.1), Vec3::new(1.5, 1.0, 0.7), p.trim);
            Some(b.build())
        }
        UnitKind::Percival => {
            let hy = 7.0f32;
            // T3 Percival massive siege juggernaut hydraulic leg with heavy blast-plate shin!
            b.add_tapered_box(Vec3::new(0.0, -hy, 0.5), Vec2::new(3.6, 5.8), Vec2::new(2.8, 4.4), 1.6, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 1.6 - hy, -0.1), Vec2::new(2.8, 3.2), Vec2::new(3.2, 3.6), 3.0, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 4.6 - hy, 0.0), Vec2::new(2.6, 3.0), Vec2::new(2.4, 2.6), 2.4, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 4.4 - hy, 1.9), Vec3::new(2.6, 1.6, 0.9), p.trim);
            Some(b.build())
        }
        UnitKind::GalacticColossus => {
            let hy = 16.5f32;
            // Galactic Colossus colossal sculpted white-gold & emerald titan leg!
            b.add_tapered_box(Vec3::new(0.0, -hy, 1.4), Vec2::new(6.8, 11.2), Vec2::new(4.8, 7.6), 3.0, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 3.0 - hy, 0.2), Vec2::new(4.8, 5.8), Vec2::new(6.4, 7.4), 7.2, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 10.2 - hy, 0.0), Vec2::new(5.4, 6.2), Vec2::new(4.6, 5.4), 6.3, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 9.8 - hy, 3.8), Vec3::new(4.2, 3.2, 1.4), p.trim);
            b.add_box(Vec3::new(0.0, 6.5 - hy, 3.6), Vec3::new(1.8, 4.4, 0.9), p.glow);
            Some(b.build())
        }
        UnitKind::Ythotha => {
            let hy = 15.5f32;
            // Seraphim Ythotha ornate reverse-jointed alien war-strider leg!
            b.add_tapered_box(Vec3::new(0.0, -hy, 1.2), Vec2::new(6.2, 10.6), Vec2::new(4.2, 6.8), 2.8, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 2.8 - hy, -0.4), Vec2::new(4.2, 5.2), Vec2::new(5.8, 6.8), 6.8, Vec2::new(0.0, 0.6), p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 9.6 - hy, 0.2), Vec2::new(5.2, 5.8), Vec2::new(4.2, 4.8), 5.9, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 9.2 - hy, 3.4), Vec3::new(3.8, 3.6, 1.4), p.trim);
            b.add_box(Vec3::new(0.0, 5.8 - hy, 3.0), Vec3::new(1.6, 4.2, 0.9), p.glow);
            Some(b.build())
        }
        UnitKind::Sacu => {
            let hy = 7.0f32;
            // Support ACU armored command mech leg!
            b.add_tapered_box(Vec3::new(0.0, -hy, 0.4), Vec2::new(3.0, 5.0), Vec2::new(2.3, 3.8), 1.4, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 1.4 - hy, -0.1), Vec2::new(2.2, 2.6), Vec2::new(2.5, 2.9), 2.9, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 4.3 - hy, 0.0), Vec2::new(2.2, 2.5), Vec2::new(2.0, 2.2), 2.7, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 4.1 - hy, 1.4), Vec3::new(2.0, 1.3, 0.8), p.trim);
            Some(b.build())
        }
        UnitKind::Striker if faction == Faction::Cybran => {
            // Cybran Mantis articulated spider leg extending along +X from hip (0,0,0) to ground (-1.9)
            let knee = Vec3::new(2.2, 0.75, 0.0);
            let foot = Vec3::new(3.1, -1.9, 0.0);
            b.add_tube(Vec3::ZERO, knee, 0.42, 0.36, 6, p.dark);
            b.add_tube(knee, foot, 0.36, 0.20, 6, p.steel);
            b.add_box(knee, Vec3::splat(0.65), p.trim);
            Some(b.build())
        }
        UnitKind::MobileShield if faction == Faction::Cybran => {
            // Cybran Deceiver articulated spider leg extending along +X to ground (-2.2)
            let knee = Vec3::new(2.6, 0.90, 0.0);
            let foot = Vec3::new(3.6, -2.2, 0.0);
            b.add_tube(Vec3::ZERO, knee, 0.48, 0.40, 6, p.dark);
            b.add_tube(knee, foot, 0.40, 0.24, 6, p.steel);
            b.add_box(knee, Vec3::splat(0.75), p.trim);
            Some(b.build())
        }
        UnitKind::Monkeylord => {
            // Monkeylord colossal articulated spider leg extending along +X from hip (0,0,0) to ground (-8.2)
            let knee = Vec3::new(10.6, 5.6, 0.0);
            let ankle = Vec3::new(14.8, -3.0, 0.0);
            let foot = Vec3::new(13.8, -8.2, 0.0);
            b.add_tube(Vec3::ZERO, knee, 1.85, 1.45, 8, p.dark);
            b.add_tube(knee, ankle, 1.40, 1.05, 8, p.primary);
            b.add_tube(ankle, foot, 1.05, 0.52, 8, p.steel);
            b.add_tapered_box(knee + Vec3::new(0.0, -1.0, 0.0), Vec2::new(3.2, 3.2), Vec2::new(1.6, 1.6), 3.4, Vec2::ZERO, p.trim);
            b.add_box(knee + Vec3::new(1.2, 1.2, 0.0), Vec3::new(1.2, 1.2, 1.2), p.glow);
            Some(b.build())
        }
        UnitKind::Megalith => {
            // Megalith heavy armored crab leg extending along +X from hip (0,0,0) to ground (-8.8)
            let knee = Vec3::new(10.8, 6.4, 0.0);
            let foot = Vec3::new(14.0, -8.8, 0.0);
            b.add_tube(Vec3::ZERO, knee, 2.6, 2.2, 8, p.dark);
            b.add_tube(knee, foot, 2.2, 1.1, 8, p.primary);
            b.add_tapered_box(knee + Vec3::new(0.0, -1.6, 0.0), Vec2::new(4.8, 4.8), Vec2::new(2.8, 2.8), 4.6, Vec2::ZERO, p.secondary);
            Some(b.build())
        }
        UnitKind::Scathis => {
            // Scathis siege artillery spider leg extending along +X from hip (0,0,0) to ground (-7.6)
            let knee = Vec3::new(9.6, 4.2, 0.0);
            let foot = Vec3::new(12.6, -7.6, 0.0);
            b.add_tube(Vec3::ZERO, knee, 2.0, 1.6, 8, p.dark);
            b.add_tube(knee, foot, 1.6, 0.75, 8, p.primary);
            b.add_box(knee, Vec3::new(2.8, 2.4, 2.8), p.trim);
            Some(b.build())
        }
        _ => None,
    }
}

/// Vertical turret/spinner pivot offset (`y` above terrain) for armed units & animated structures.
pub fn turret_pivot_y(kind: UnitKind) -> Option<f32> {
    match kind {
        UnitKind::Acu => Some(10.8),
        UnitKind::Striker => Some(2.7),
        UnitKind::Pillar => Some(3.6),
        UnitKind::Lobo => Some(2.9),
        UnitKind::MobileAa => Some(2.7),
        UnitKind::MechMarine => Some(3.4),
        UnitKind::Mongoose => Some(5.0),
        UnitKind::PointDefense => Some(6.4),
        UnitKind::T2PointDefense => Some(8.2),
        UnitKind::AaTurret => Some(6.6),
        UnitKind::Frigate => Some(3.2),
        UnitKind::Destroyer => Some(4.4),
        UnitKind::TorpedoLauncher => Some(4.3),
        UnitKind::Sonar => Some(5.2),
        UnitKind::Radar => Some(18.6),
        UnitKind::MassExtractor => Some(8.2),
        UnitKind::T2MassExtractor => Some(11.4),
        UnitKind::T3MassExtractor => Some(15.2),
        UnitKind::ShieldGenerator => Some(16.8),
        UnitKind::T3HeavyShield => Some(22.0),
        UnitKind::OmniSensor => Some(24.5),
        UnitKind::MobileShield => Some(4.8),
        UnitKind::TacticalMissileDefense => Some(6.4),
        UnitKind::TacticalMissileLauncher => Some(6.4),
        UnitKind::Titan => Some(6.2),
        UnitKind::Percival => Some(7.8),
        UnitKind::Battleship => Some(6.2),
        UnitKind::Fatboy => Some(9.6),
        UnitKind::T2AaFlak => Some(7.6),
        UnitKind::T3SamLauncher => Some(8.4),
        UnitKind::T2MobileFlak => Some(3.6),
        UnitKind::T2Artillery => Some(8.2),
        UnitKind::T3HeavyArtillery => Some(12.2),
        UnitKind::T3PointDefense => Some(8.6),
        UnitKind::MobileMissileLauncher => Some(3.4),
        UnitKind::MobileHeavyArtillery => Some(4.2),
        UnitKind::Cruiser => Some(4.6),
        UnitKind::Mavor => Some(14.8),
        UnitKind::Sacu => Some(9.8),
        UnitKind::Atlantis => Some(6.2),
        UnitKind::NovaxCenter => Some(21.5),
        UnitKind::Monkeylord => Some(11.2),
        UnitKind::Megalith => Some(12.6),
        UnitKind::Scathis => Some(10.8),
        UnitKind::GalacticColossus => Some(28.5),
        UnitKind::Tempest => Some(10.4),
        UnitKind::Paragon => Some(16.0),
        UnitKind::Ythotha => Some(26.5),
        UnitKind::YolonaOss => Some(18.0),
        UnitKind::Hovatham => Some(10.8),
        _ => None,
    }
}

/// Build the high-detail chassis/structure mesh (resting cleanly on `y = 0`) for any UEF or Cybran unit/building.
pub fn build_unit_mesh(kind: UnitKind, team: TeamId, faction: Faction) -> Mesh {
    let p = faction_palette(team, faction);
    let emerald_glow = [0.20, 0.96, 0.46, 0.18];
    let amber_glow = [1.0, 0.72, 0.16, 0.16];
    let violet_glow = [0.76, 0.24, 1.0, 0.14];
    let hazard = [0.85, 0.68, 0.14, 1.0];
    let concrete = match faction {
        Faction::Cybran => [0.14, 0.13, 0.16, 1.0],
        Faction::Aeon => [0.58, 0.60, 0.56, 1.0],
        Faction::Seraphim => [0.46, 0.38, 0.22, 1.0],
        Faction::Uef => [0.32, 0.34, 0.36, 1.0],
    };
    let cyan_glow = [0.24, 0.92, 1.0, 0.14];
    let mut b = MeshBuilder::new();

    // Signature Seraphim ornate golden-alien silhouettes!
    if faction == Faction::Seraphim {
        match kind {
            UnitKind::Acu => {
                // Seraphim ACU: sweeping golden alien angel-wings, ornate curved breastplate & glowing cyan-gold heart!
                b.add_tapered_box(Vec3::new(0.0, 7.2, 0.0), Vec2::new(6.2, 4.2), Vec2::new(5.0, 3.6), 1.8, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.8, 0.2), Vec2::new(5.8, 4.4), Vec2::new(8.6, 5.8), 5.2, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 11.4, 3.3), Vec3::new(2.0, 2.2, 0.6), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    // Ornate swept golden Seraphim dorsal wing-blades!
                    b.add_rotated_box(
                        Vec3::new(side * 5.6, 13.6, -1.6),
                        Vec3::new(6.2, 1.6, 4.2),
                        Quat::from_rotation_z(side * 0.48) * Quat::from_rotation_y(-side * 0.25),
                        p.trim,
                    );
                    b.add_box(Vec3::new(side * 5.8, 14.2, -1.2), Vec3::new(3.4, 0.6, 1.0), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 14.0, 0.6), Vec2::new(3.0, 3.4), Vec2::new(1.8, 2.4), 2.8, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 15.6, 2.1), Vec3::new(1.4, 0.9, 0.4), cyan_glow);
                return b.build();
            }
            UnitKind::Striker => {
                // Seraphim Thaam T1 Medium Tank: curved ornate golden alien hover-chassis!
                b.add_cylinder(Vec3::new(0.0, 0.35, 0.0), 3.6, 3.2, 0.5, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 0.85, 0.0), Vec2::new(5.8, 8.0), Vec2::new(4.2, 6.2), 1.6, Vec2::new(0.0, 0.5), p.secondary);
                b.add_tapered_box(Vec3::new(0.0, 1.4, 3.6), Vec2::new(3.4, 2.8), Vec2::new(1.6, 1.6), 1.0, Vec2::new(0.0, 1.0), p.trim);
                b.add_box(Vec3::new(0.0, 1.8, 4.6), Vec3::new(1.4, 0.5, 0.5), cyan_glow);
                return b.build();
            }
            UnitKind::Pillar => {
                // Seraphim Ilshavoh T2 Assault Bot: heavy ornate bronze-gold armored hull!
                b.add_cylinder(Vec3::new(0.0, 0.4, 0.0), 4.8, 4.2, 0.6, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 1.0, 0.0), Vec2::new(7.2, 9.6), Vec2::new(5.2, 7.6), 2.3, Vec2::ZERO, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 4.0, 2.2, 0.4),
                        Vec3::new(2.2, 1.8, 7.8),
                        Quat::from_rotation_z(-side * 0.25),
                        p.primary,
                    );
                }
                b.add_box(Vec3::new(0.0, 2.6, 4.4), Vec3::new(2.2, 0.9, 0.6), cyan_glow);
                return b.build();
            }
            UnitKind::MobileShield => {
                // Seraphim Athanah T2 Mobile Shield: ornate golden hovering wing-platform with cyan crystal core!
                b.add_cylinder(Vec3::new(0.0, 0.35, 0.0), 4.8, 4.0, 0.55, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 0.9, 0.0), Vec2::new(7.0, 8.2), Vec2::new(4.8, 6.0), 2.0, Vec2::ZERO, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.0, 2.2, -0.4), Vec3::new(1.8, 1.4, 5.6), Quat::from_rotation_z(side * 0.32), p.trim);
                }
                b.add_cylinder(Vec3::new(0.0, 2.9, 0.0), 1.8, 0.7, 1.9, 8, cyan_glow);
                return b.build();
            }
            UnitKind::Sacu => {
                // Seraphim SACU: ornate golden-bronze torso with swept dorsal angel-wings & cyan quantum heart!
                b.add_tapered_box(Vec3::new(0.0, 6.6, 0.0), Vec2::new(5.2, 3.6), Vec2::new(4.4, 3.2), 1.6, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.0, 0.2), Vec2::new(5.0, 3.8), Vec2::new(7.4, 5.0), 4.6, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 10.4, 2.9), Vec3::new(1.7, 1.9, 0.55), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 4.8, 12.2, -1.4),
                        Vec3::new(5.2, 1.4, 3.6),
                        Quat::from_rotation_z(side * 0.48) * Quat::from_rotation_y(-side * 0.25),
                        p.trim,
                    );
                    b.add_box(Vec3::new(side * 4.9, 12.7, -1.0), Vec3::new(2.8, 0.5, 0.85), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 12.6, 0.5), Vec2::new(2.6, 3.0), Vec2::new(1.5, 2.1), 2.4, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 14.0, 1.8), Vec3::new(1.2, 0.75, 0.35), cyan_glow);
                return b.build();
            }
            UnitKind::Engineer | UnitKind::T2Engineer | UnitKind::T3Engineer => {
                // Seraphim Hover-Chevron Engineer: gliding ornate bronze-gold arrowhead with cyan-gold emitter!
                let s = match kind {
                    UnitKind::T3Engineer => 1.38,
                    UnitKind::T2Engineer => 1.18,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::new(0.0, 0.3 * s, 0.0), 2.5 * s, 2.1 * s, 0.45 * s, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 0.75 * s, 0.0), Vec2::new(4.2 * s, 5.6 * s), Vec2::new(2.4 * s, 3.8 * s), 1.45 * s, Vec2::new(0.0, 0.5 * s), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 2.1 * s, 1.5 * s, -0.4 * s), Vec3::new(1.6 * s, 0.65 * s, 3.4 * s), Quat::from_rotation_z(side * 0.35), p.trim);
                }
                b.add_box(Vec3::new(0.0, 1.8 * s, 2.9 * s), Vec3::new(1.1 * s, 0.6 * s, 0.6 * s), cyan_glow);
                return b.build();
            }
            UnitKind::Lobo => {
                // Seraphim Zthuee T1 Mobile Artillery: curved bronze-gold hover-barge with swept temple wings!
                b.add_cylinder(Vec3::new(0.0, 0.35, 0.0), 3.6, 3.0, 0.5, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 0.85, 0.0), Vec2::new(5.6, 7.6), Vec2::new(4.0, 5.8), 1.8, Vec2::new(0.0, 0.4), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 3.4, 1.6, -0.2), Vec3::new(1.8, 0.9, 5.4), Quat::from_rotation_z(side * 0.28), p.trim);
                }
                b.add_box(Vec3::new(0.0, 1.9, 3.8), Vec3::new(1.4, 0.5, 0.5), cyan_glow);
                return b.build();
            }
            UnitKind::Interceptor | UnitKind::AirSuperiorityFighter => {
                // Seraphim Ia-atha / Iazyne: swept organic triple-fin golden-bronze avian fighter!
                let s = if kind == UnitKind::AirSuperiorityFighter { 1.24 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.5 * s, 0.6 * s), Vec2::new(2.2 * s, 9.4 * s), Vec2::new(1.2 * s, 6.2 * s), 1.4 * s, Vec2::new(0.0, 0.5 * s), p.secondary);
                b.add_box(Vec3::new(0.0, 0.7 * s, 1.6 * s), Vec3::new(1.1 * s, 0.55 * s, 2.4 * s), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 3.8 * s, 0.1 * s, -0.4 * s), Vec3::new(6.8 * s, 0.38 * s, 2.8 * s), Quat::from_rotation_y(side * 0.42) * Quat::from_rotation_z(side * 0.12), p.trim);
                    b.add_rotated_box(Vec3::new(side * 2.2 * s, 0.7 * s, -2.6 * s), Vec3::new(3.4 * s, 0.32 * s, 1.6 * s), Quat::from_rotation_z(side * 0.44), p.primary);
                }
                b.add_cylinder(Vec3::new(0.0, -0.1 * s, -3.8 * s), 0.85 * s, 0.45 * s, 1.0 * s, 8, p.glow);
                return b.build();
            }
            UnitKind::Bomber | UnitKind::StrategicBomber => {
                // Seraphim Sinnve / Sinntha: ornate curved golden chevron flying-wing bomber with cyan-amber core!
                let s = if kind == UnitKind::StrategicBomber { 1.48 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.7 * s, 1.2 * s), Vec2::new(4.4 * s, 10.2 * s), Vec2::new(2.4 * s, 7.0 * s), 1.8 * s, Vec2::new(0.0, 0.8 * s), p.secondary);
                b.add_cylinder(Vec3::new(0.0, 0.8 * s, 0.8 * s), 2.2 * s, 1.2 * s, 0.9 * s, 10, cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 6.0 * s, 0.1 * s, -0.6 * s), Vec3::new(10.8 * s, 0.55 * s, 4.0 * s), Quat::from_rotation_y(side * 0.48) * Quat::from_rotation_z(side * 0.10), p.trim);
                    b.add_box(Vec3::new(side * 4.4 * s, -0.1 * s, -3.2 * s), Vec3::new(2.2 * s, 0.65 * s, 0.9 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::Stinger | UnitKind::HeavyGunship => {
                // Seraphim Vulthoo: ornate bronze-gold swept-wing alien hover-gunship with blazing cyan-gold core!
                let s = if kind == UnitKind::HeavyGunship { 1.32 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.8 * s, 0.8 * s), Vec2::new(3.6 * s, 11.4 * s), Vec2::new(2.2 * s, 8.2 * s), 2.2 * s, Vec2::new(0.0, 0.6 * s), p.secondary);
                b.add_box(Vec3::new(0.0, 1.0 * s, 3.6 * s), Vec3::new(1.6 * s, 0.85 * s, 2.4 * s), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.8 * s, 0.5 * s, -0.4 * s), Vec3::new(7.4 * s, 0.75 * s, 3.2 * s), Quat::from_rotation_z(side * 0.28) * Quat::from_rotation_y(side * 0.26), p.trim);
                    b.add_cylinder(Vec3::new(side * 6.0 * s, -0.3 * s, -0.8 * s), 1.5 * s, 1.1 * s, 1.2 * s, 8, p.glow);
                }
                return b.build();
            }
            UnitKind::AirTransport => {
                // Seraphim Vishala: ornate golden-bronze alien sky-barge with swept curved wing-fins & cyan hover rings!
                b.add_tapered_box(Vec3::new(0.0, 0.2, 0.4), Vec2::new(4.4, 14.4), Vec2::new(2.8, 11.2), 2.2, Vec2::new(0.0, 0.6), p.secondary);
                b.add_box(Vec3::new(0.0, 1.5, 5.4), Vec3::new(2.0, 0.85, 2.4), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 5.0, 1.2, -0.2), Vec3::new(3.2, 0.8, 10.8), Quat::from_rotation_z(side * 0.24), p.trim);
                    for z in [2.6f32, -3.2] {
                        b.add_cylinder(Vec3::new(side * 5.8, 0.2, z), 2.0, 1.6, 1.4, 10, p.primary);
                        b.add_cylinder(Vec3::new(side * 5.8, 0.0, z), 1.35, 1.35, 0.45, 8, p.glow);
                    }
                }
                return b.build();
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Seraphim Hau-esel / Uashavoh / Hauthuum: ornate curved bronze-gold temple chevron warships!
                let (s, len, w) = match kind {
                    UnitKind::Battleship => (1.55, 42.0, 14.4),
                    UnitKind::Destroyer => (1.18, 28.0, 9.8),
                    _ => (0.92, 18.0, 7.2),
                };
                b.add_tapered_box(Vec3::new(0.0, -1.2 * s, 0.0), Vec2::new(w * 0.78, len * 0.88), Vec2::new(w * 0.56, len * 0.72), 3.4 * s, Vec2::new(0.0, len * 0.08), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * w * 0.44, 1.4 * s, -len * 0.04), Vec3::new(w * 0.24, 1.6 * s, len * 0.66), Quat::from_rotation_z(side * 0.26), p.trim);
                    b.add_box(Vec3::new(side * w * 0.32, 2.2 * s, len * 0.36), Vec3::new(0.8 * s, 0.55 * s, 2.2 * s), p.glow);
                }
                // Elevated ornate temple fin bridge + glowing cyan-gold heart!
                b.add_tapered_box(Vec3::new(0.0, 2.2 * s, -len * 0.12), Vec2::new(w * 0.44, len * 0.30), Vec2::new(w * 0.24, len * 0.18), 5.0 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 5.4 * s, len * 0.0), Vec3::new(w * 0.30, 1.2 * s, 0.9 * s), cyan_glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * w * 0.24, 7.4 * s, -len * 0.14), Vec3::new(w * 0.24, 3.2 * s, 1.6 * s), Quat::from_rotation_z(side * 0.45), p.trim);
                }
                return b.build();
            }
            UnitKind::LandFactory | UnitKind::T2LandFactory | UnitKind::T3LandFactory => {
                // Seraphim Gilded Temple Chevron Land Factory: ornate bronze-gold wing arches & cyan-gold hearth!
                let (s, arches) = match kind {
                    UnitKind::T3LandFactory => (1.34, 3),
                    UnitKind::T2LandFactory => (1.18, 2),
                    _ => (1.0, 2),
                };
                b.add_cylinder(Vec3::ZERO, 17.6 * s, 16.4 * s, 2.0 * s, 8, concrete);
                b.add_box(Vec3::new(0.0, 2.15 * s, 0.6 * s), Vec3::new(16.5 * s, 0.35 * s, 24.5 * s), p.dark);
                b.add_box(Vec3::new(0.0, 2.4 * s, 0.6 * s), Vec3::new(2.2 * s, 0.25 * s, 21.0 * s), p.glow);
                for a in 0..arches {
                    let t = if arches == 1 { 0.0 } else { (a as f32 / (arches - 1) as f32) * 2.0 - 1.0 };
                    let z = t * 7.2 * s;
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 12.4 * s, 7.6 * s, z), Vec3::new(3.2 * s, 11.4 * s, 3.2 * s), Quat::from_rotation_z(side * 0.34), p.secondary);
                        b.add_rotated_box(Vec3::new(side * 6.8 * s, 13.8 * s, z), Vec3::new(10.6 * s, 2.2 * s, 2.6 * s), Quat::from_rotation_z(-side * 0.28), p.trim);
                    }
                    b.add_box(Vec3::new(0.0, 15.0 * s, z), Vec3::new(3.0 * s, 1.6 * s, 2.2 * s), cyan_glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 2.0 * s, -11.6 * s), Vec2::new(19.0 * s, 6.4 * s), Vec2::new(13.0 * s, 4.4 * s), 11.0 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 8.2 * s, -8.8 * s), Vec3::new(10.5 * s, 2.6 * s, 0.9 * s), cyan_glow);
                return b.build();
            }
            UnitKind::AirFactory | UnitKind::T2AirFactory | UnitKind::T3AirFactory => {
                // Seraphim Gilded Wing-Pylon Air Factory: octagonal bronze pad & swept golden avian launch fins!
                let s = match kind {
                    UnitKind::T3AirFactory => 1.28,
                    UnitKind::T2AirFactory => 1.15,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::ZERO, 19.6 * s, 18.4 * s, 2.0 * s, 8, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.0 * s, 0.8 * s), 13.8 * s, 13.2 * s, 0.45 * s, 8, p.dark);
                b.add_cylinder(Vec3::new(0.0, 2.45 * s, 0.8 * s), 9.6 * s, 9.6 * s, 0.35 * s, 8, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 2.0 * s, -11.2 * s), Vec2::new(22.0 * s, 8.6 * s), Vec2::new(15.0 * s, 5.6 * s), 11.2 * s, Vec2::ZERO, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 13.6 * s, 8.6 * s, -2.2 * s), Vec3::new(3.2 * s, 12.2 * s, 11.2 * s), Quat::from_rotation_z(side * 0.36), p.trim);
                    b.add_box(Vec3::new(side * 12.0 * s, 14.2 * s, -2.2 * s), Vec3::new(1.4 * s, 1.2 * s, 9.2 * s), cyan_glow);
                }
                b.add_cylinder(Vec3::new(0.0, 13.2 * s, -11.2 * s), 3.6 * s, 1.0 * s, 4.2 * s, 8, cyan_glow);
                return b.build();
            }
            UnitKind::NavalFactory | UnitKind::T2NavalFactory | UnitKind::T3NavalFactory => {
                // Seraphim Gilded Temple Drydock: twin ornate bronze-gold arms & swept chevron arches!
                let s = match kind {
                    UnitKind::T3NavalFactory => 1.30,
                    UnitKind::T2NavalFactory => 1.16,
                    _ => 1.0,
                };
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 13.0 * s, -1.2 * s, 0.0), Vec2::new(7.0 * s, 33.0 * s), Vec2::new(5.2 * s, 28.0 * s), 5.6 * s, Vec2::new(0.0, 1.4 * s), p.secondary);
                    b.add_box(Vec3::new(side * 9.8 * s, 3.2 * s, 0.0), Vec3::new(0.95 * s, 1.2 * s, 24.0 * s), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, -1.0 * s, -14.4 * s), Vec2::new(32.0 * s, 7.6 * s), Vec2::new(24.0 * s, 5.4 * s), 8.6 * s, Vec2::ZERO, p.primary);
                for z in [-5.5f32, 5.5] {
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 11.4 * s, 10.6 * s, z * s), Vec3::new(2.8 * s, 12.0 * s, 2.6 * s), Quat::from_rotation_z(side * 0.30), p.trim);
                    }
                    b.add_box(Vec3::new(0.0, 16.0 * s, z * s), Vec3::new(22.0 * s, 1.9 * s, 2.2 * s), p.secondary);
                    b.add_box(Vec3::new(0.0, 16.2 * s, z * s), Vec3::new(4.8 * s, 1.6 * s, 2.4 * s), cyan_glow);
                }
                return b.build();
            }
            UnitKind::PowerGenerator | UnitKind::T2PowerGenerator | UnitKind::T3PowerGenerator => {
                // Seraphim Tiered Golden Temple Pagoda Reactor with 3 curving chevron wings & cyan-gold core!
                let (s, h, r): (f32, f32, f32) = match kind {
                    UnitKind::T3PowerGenerator => (1.95, 19.2, 14.2),
                    UnitKind::T2PowerGenerator => (1.55, 14.2, 11.4),
                    _ => (1.0, 8.2, 6.4),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.88, 2.0 * s.min(1.4), 8, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.0, 0.0), r * 0.60, r * 0.42, h * 0.35, 8, p.secondary);
                b.add_cylinder(Vec3::new(0.0, h * 0.36, 0.0), r * 0.38, r * 0.28, h * 0.46, 8, cyan_glow);
                b.add_cylinder(Vec3::new(0.0, h * 0.56, 0.0), r * 0.44, r * 0.44, h * 0.12, 8, p.glow);
                for k in 0..3 {
                    let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                    b.add_tube(
                        Vec3::new(ang.cos() * r * 0.84, 2.2, ang.sin() * r * 0.84),
                        Vec3::new(ang.cos() * r * 0.36, h * 1.0, ang.sin() * r * 0.36),
                        1.25 * s,
                        0.50 * s,
                        6,
                        p.trim,
                    );
                }
                return b.build();
            }
            UnitKind::MassExtractor | UnitKind::T2MassExtractor | UnitKind::T3MassExtractor => {
                // Seraphim Gilded Chevron Mass Extractor: 3 sweeping temple fins around a pulsing emerald-gold core!
                let (s, h, r) = match kind {
                    UnitKind::T3MassExtractor => (1.42, 14.8, 10.8),
                    UnitKind::T2MassExtractor => (1.18, 11.2, 9.0),
                    _ => (1.0, 8.0, 7.4),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.88, 2.2 * s, 8, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), r * 0.58, r * 0.42, h * 0.56, 8, p.secondary);
                b.add_cylinder(Vec3::new(0.0, h * 0.44, 0.0), r * 0.48, r * 0.48, 1.7 * s, 8, emerald_glow);
                for k in 0..3 {
                    let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                    b.add_tube(
                        Vec3::new(ang.cos() * r * 0.84, 2.2 * s, ang.sin() * r * 0.84),
                        Vec3::new(ang.cos() * r * 0.32, h * 0.96, ang.sin() * r * 0.32),
                        1.0 * s,
                        0.45 * s,
                        6,
                        p.trim,
                    );
                }
                return b.build();
            }
            UnitKind::ShieldGenerator | UnitKind::T3HeavyShield => {
                // Seraphim Athaam Ornate Golden Temple Shield Spire with 4 swept bronze wing-petals & cyan orb!
                let s = if kind == UnitKind::T3HeavyShield { 1.26 } else { 1.0 };
                b.add_cylinder(Vec3::ZERO, 13.0 * s, 11.6 * s, 2.4 * s, 8, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.4 * s, 0.0), 8.6 * s, 5.8 * s, 5.4 * s, 8, p.secondary);
                for k in 0..4 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_2;
                    b.add_tube(
                        Vec3::new(ang.cos() * 9.8 * s, 2.6 * s, ang.sin() * 9.8 * s),
                        Vec3::new(ang.cos() * 4.2 * s, 16.4 * s, ang.sin() * 4.2 * s),
                        1.4 * s,
                        0.65 * s,
                        6,
                        p.trim,
                    );
                }
                b.add_cylinder(Vec3::new(0.0, 11.8 * s, 0.0), 3.6 * s, 2.8 * s, 4.4 * s, 8, cyan_glow);
                b.add_cylinder(Vec3::new(0.0, 13.2 * s, 0.0), 4.0 * s, 4.0 * s, 1.2 * s, 8, p.glow);
                return b.build();
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Seraphim Ornate Gilded Temple Turret Pedestal with swept wing buttresses & cyan collar!
                let (s, h) = match kind {
                    UnitKind::T3PointDefense => (1.28, 8.4),
                    UnitKind::T2PointDefense => (1.16, 8.0),
                    _ => (1.0, 6.2),
                };
                b.add_cylinder(Vec3::ZERO, 6.8 * s, 5.8 * s, 2.2 * s, 8, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), 4.8 * s, 3.6 * s, h - 2.2 * s, 8, p.secondary);
                for k in 0..4 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                    b.add_tube(
                        Vec3::new(ang.cos() * 6.2 * s, 2.0 * s, ang.sin() * 6.2 * s),
                        Vec3::new(ang.cos() * 3.6 * s, h * 0.88, ang.sin() * 3.6 * s),
                        0.85 * s,
                        0.45 * s,
                        6,
                        p.trim,
                    );
                }
                b.add_cylinder(Vec3::new(0.0, h - 0.8, 0.0), 3.8 * s, 3.6 * s, 0.9, 8, cyan_glow);
                return b.build();
            }
            _ => {}
        }
    }

    // Signature Aeon Illuminate custom white-gold curved & hover silhouettes!
    if faction == Faction::Aeon {
        match kind {
            UnitKind::Acu => {
                // Aeon ACU: graceful sculpted white-gold armor, crescent halo behind head & glowing emerald chest jewel!
                b.add_tapered_box(Vec3::new(0.0, 7.2, 0.0), Vec2::new(6.0, 4.0), Vec2::new(5.0, 3.6), 1.8, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.8, 0.2), Vec2::new(5.6, 4.2), Vec2::new(8.2, 5.6), 5.2, Vec2::ZERO, p.secondary);
                b.add_tapered_box(Vec3::new(0.0, 9.8, 2.8), Vec2::new(3.6, 1.2), Vec2::new(1.8, 0.8), 3.4, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 11.4, 3.4), Vec3::new(1.6, 1.8, 0.5), p.glow);
                // Sweeping curved gold shoulder mantles + iconic Aeon crescent halo crest!
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 5.2, 13.0, 0.0),
                        Vec3::new(3.8, 1.8, 5.4),
                        Quat::from_rotation_z(side * 0.28),
                        p.trim,
                    );
                    b.add_rotated_box(
                        Vec3::new(side * 3.0, 16.4, -1.8),
                        Vec3::new(1.2, 5.2, 1.0),
                        Quat::from_rotation_z(-side * 0.42),
                        p.trim,
                    );
                }
                b.add_box(Vec3::new(0.0, 18.6, -1.8), Vec3::new(4.8, 0.9, 0.9), p.glow);
                b.add_tapered_box(Vec3::new(0.0, 14.0, 0.6), Vec2::new(2.8, 3.2), Vec2::new(2.0, 2.4), 2.4, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 15.3, 2.0), Vec3::new(1.2, 0.7, 0.4), p.glow);
                return b.build();
            }
            UnitKind::Striker => {
                // Aeon Aurora T1 Hover Tank: graceful floating crescent hover-hull with emerald cushion!
                b.add_cylinder(Vec3::new(0.0, 0.35, 0.0), 3.8, 3.2, 0.55, 10, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 0.9, 0.0), Vec2::new(5.6, 8.2), Vec2::new(4.0, 6.4), 1.4, Vec2::new(0.0, 0.6), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 2.5, 1.0, 2.6), Vec2::new(1.6, 4.4), Vec2::new(0.9, 2.6), 1.0, Vec2::new(0.0, 1.2), p.primary);
                    b.add_box(Vec3::new(side * 2.5, 1.5, 4.6), Vec3::new(0.8, 0.4, 0.8), p.trim);
                }
                return b.build();
            }
            UnitKind::Pillar => {
                // Aeon Obsidian T2 Shielded Hover Tank: heavy sculpted pearl-gold winged hover-hull!
                b.add_cylinder(Vec3::new(0.0, 0.4, 0.0), 5.0, 4.4, 0.65, 12, p.glow);
                b.add_tapered_box(Vec3::new(0.0, 1.0, 0.0), Vec2::new(7.4, 9.8), Vec2::new(5.4, 7.8), 2.1, Vec2::new(0.0, 0.5), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 3.8, 1.8, 0.8),
                        Vec3::new(2.2, 1.4, 8.4),
                        Quat::from_rotation_z(-side * 0.22),
                        p.primary,
                    );
                    b.add_box(Vec3::new(side * 3.8, 2.3, 4.6), Vec3::new(1.2, 0.6, 1.4), p.trim);
                }
                b.add_box(Vec3::new(0.0, 2.8, 4.2), Vec3::new(2.2, 0.6, 0.6), p.glow);
                return b.build();
            }
            UnitKind::MobileShield => {
                // Aeon Asylum T2 Heavy Mobile Shield: sleek floating saucer hover-platform!
                b.add_cylinder(Vec3::new(0.0, 0.4, 0.0), 4.8, 4.2, 0.6, 12, p.glow);
                b.add_cylinder(Vec3::new(0.0, 1.0, 0.0), 5.2, 3.8, 1.8, 12, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 3.6, 2.6, 1.2, 10, p.trim);
                return b.build();
            }
            UnitKind::Sacu => {
                // Aeon SACU: graceful sculpted pearl-ivory torso, golden mantle & radiant emerald jewel!
                b.add_tapered_box(Vec3::new(0.0, 6.6, 0.0), Vec2::new(5.2, 3.6), Vec2::new(4.4, 3.2), 1.6, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.0, 0.2), Vec2::new(4.8, 3.6), Vec2::new(7.0, 4.8), 4.6, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 10.4, 2.9), Vec3::new(1.4, 1.6, 0.45), p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.4, 11.8, 0.0), Vec3::new(3.2, 1.5, 4.6), Quat::from_rotation_z(side * 0.28), p.trim);
                    b.add_rotated_box(Vec3::new(side * 2.4, 14.6, -1.5), Vec3::new(1.0, 4.2, 0.85), Quat::from_rotation_z(-side * 0.42), p.trim);
                }
                b.add_box(Vec3::new(0.0, 16.4, -1.5), Vec3::new(4.0, 0.75, 0.75), p.glow);
                b.add_tapered_box(Vec3::new(0.0, 12.6, 0.5), Vec2::new(2.4, 2.8), Vec2::new(1.7, 2.0), 2.1, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 13.7, 1.7), Vec3::new(1.0, 0.6, 0.35), p.glow);
                return b.build();
            }
            UnitKind::Engineer | UnitKind::T2Engineer | UnitKind::T3Engineer => {
                // Aeon Hover-Crescent Engineer: floating pearl-gold crescent pod gliding on an emerald cushion!
                let s = match kind {
                    UnitKind::T3Engineer => 1.38,
                    UnitKind::T2Engineer => 1.18,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::new(0.0, 0.3 * s, 0.0), 2.6 * s, 2.2 * s, 0.45 * s, 12, p.glow);
                b.add_cylinder(Vec3::new(0.0, 0.75 * s, -0.2 * s), 2.8 * s, 1.9 * s, 1.55 * s, 12, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(
                        Vec3::new(side * 1.7 * s, 0.9 * s, 1.5 * s),
                        Vec2::new(1.1 * s, 2.8 * s),
                        Vec2::new(0.6 * s, 1.6 * s),
                        0.8 * s,
                        Vec2::new(-side * 0.3 * s, 0.9 * s),
                        p.trim,
                    );
                }
                b.add_cylinder(Vec3::new(0.0, 2.3 * s, 0.0), 1.2 * s, 0.6 * s, 0.9 * s, 10, p.primary);
                b.add_box(Vec3::new(0.0, 1.8 * s, 2.9 * s), Vec3::new(0.95 * s, 0.55 * s, 0.55 * s), p.glow);
                return b.build();
            }
            UnitKind::Lobo => {
                // Aeon Fervor T1 Mobile Artillery: sleek floating pearl-gold hover platform with crescent fins!
                b.add_cylinder(Vec3::new(0.0, 0.35, 0.0), 3.6, 3.0, 0.5, 12, p.glow);
                b.add_cylinder(Vec3::new(0.0, 0.85, 0.0), 3.9, 2.9, 1.8, 12, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 3.1, 1.4, 0.8), Vec3::new(1.4, 0.7, 5.2), Quat::from_rotation_y(side * 0.20), p.trim);
                }
                return b.build();
            }
            UnitKind::Interceptor | UnitKind::AirSuperiorityFighter => {
                // Aeon Conservator / Corona: iconic curved crescent-wing white-gold fighter with glowing emerald core!
                let s = if kind == UnitKind::AirSuperiorityFighter { 1.24 } else { 1.0 };
                b.add_cylinder(Vec3::new(0.0, -0.3 * s, 0.4 * s), 2.1 * s, 1.6 * s, 1.2 * s, 12, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 0.5 * s, 0.6 * s), 1.1 * s, 0.6 * s, 0.7 * s, 10, p.glow);
                // Swept graceful white-gold crescent wing arcs!
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 3.2 * s, 0.0, 0.8 * s), Vec3::new(5.8 * s, 0.36 * s, 2.4 * s), Quat::from_rotation_y(-side * 0.52), p.primary);
                    b.add_rotated_box(Vec3::new(side * 5.2 * s, 0.1 * s, 3.0 * s), Vec3::new(1.1 * s, 0.42 * s, 3.4 * s), Quat::from_rotation_y(-side * 0.18), p.trim);
                }
                b.add_cylinder(Vec3::new(0.0, -0.1 * s, -2.4 * s), 0.9 * s, 0.5 * s, 1.1 * s, 10, p.glow);
                return b.build();
            }
            UnitKind::Bomber | UnitKind::StrategicBomber => {
                // Aeon Shimmer / Shocker: luminous white-gold crescent flying-saucer bomber with emerald ring!
                let s = if kind == UnitKind::StrategicBomber { 1.48 } else { 1.0 };
                b.add_cylinder(Vec3::new(0.0, -0.5 * s, 0.0), 5.6 * s, 4.2 * s, 1.5 * s, 16, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 0.9 * s, 0.2 * s), 3.4 * s, 2.0 * s, 1.1 * s, 14, p.trim);
                b.add_cylinder(Vec3::new(0.0, -0.75 * s, 0.0), 4.6 * s, 4.6 * s, 0.35 * s, 16, p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 6.8 * s, 0.1 * s, 1.6 * s), Vec3::new(5.4 * s, 0.55 * s, 3.0 * s), Quat::from_rotation_y(-side * 0.45), p.primary);
                    b.add_box(Vec3::new(side * 8.4 * s, 0.2 * s, 3.8 * s), Vec3::new(1.1 * s, 0.5 * s, 2.6 * s), p.trim);
                }
                return b.build();
            }
            UnitKind::Stinger | UnitKind::HeavyGunship => {
                // Aeon Specter / Restorer: sleek floating pearl-gold twin-crescent hover-gunship!
                let s = if kind == UnitKind::HeavyGunship { 1.32 } else { 1.0 };
                b.add_cylinder(Vec3::new(0.0, -0.5 * s, 0.4 * s), 3.6 * s, 2.8 * s, 1.8 * s, 14, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 1.1 * s, 1.2 * s), 1.8 * s, 1.0 * s, 0.9 * s, 10, p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.8 * s, 0.2 * s, 1.2 * s), Vec3::new(4.4 * s, 0.7 * s, 5.6 * s), Quat::from_rotation_y(-side * 0.28), p.primary);
                    b.add_cylinder(Vec3::new(side * 5.8 * s, -0.4 * s, -0.6 * s), 1.6 * s, 1.3 * s, 1.2 * s, 10, p.trim);
                    b.add_cylinder(Vec3::new(side * 5.8 * s, -0.55 * s, -0.6 * s), 1.05 * s, 1.05 * s, 0.4 * s, 8, p.glow);
                }
                return b.build();
            }
            UnitKind::AirTransport => {
                // Aeon Chariot: graceful pearl-gold twin-crescent floating carrier dropship with emerald lift rings!
                b.add_tapered_box(Vec3::new(0.0, 0.3, 0.4), Vec2::new(4.2, 14.0), Vec2::new(2.8, 11.0), 2.0, Vec2::ZERO, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 1.6, 4.8), 1.8, 1.0, 1.1, 10, p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.8, 1.1, 0.0), Vec3::new(2.4, 0.9, 11.4), Quat::from_rotation_z(side * 0.14), p.primary);
                    for z in [2.6f32, -3.0] {
                        b.add_cylinder(Vec3::new(side * 5.6, 0.2, z), 2.0, 1.8, 1.3, 12, p.trim);
                        b.add_cylinder(Vec3::new(side * 5.6, 0.0, z), 1.4, 1.4, 0.45, 10, p.glow);
                    }
                }
                return b.build();
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Aeon Beacon / Exodus / Omen: sculpted pearl-gold catamaran crescent warships with emerald halo bridge!
                let (s, len, w) = match kind {
                    UnitKind::Battleship => (1.55, 42.0, 14.2),
                    UnitKind::Destroyer => (1.18, 28.0, 9.6),
                    _ => (0.92, 18.0, 7.0),
                };
                // Smooth curving twin-crescent pearl catamaran hulls!
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(
                        Vec3::new(side * w * 0.34, -1.2 * s, len * 0.06),
                        Vec2::new(w * 0.34, len * 0.88),
                        Vec2::new(w * 0.22, len * 0.72),
                        3.4 * s,
                        Vec2::new(-side * w * 0.05, len * 0.08),
                        p.secondary,
                    );
                    b.add_box(Vec3::new(side * w * 0.34, 2.3 * s, len * 0.08), Vec3::new(0.7 * s, 0.45 * s, len * 0.56), p.trim);
                }
                b.add_cylinder(Vec3::new(0.0, 0.6 * s, -len * 0.06), w * 0.42, w * 0.34, 2.4 * s, 14, p.primary);
                b.add_cylinder(Vec3::new(0.0, 3.0 * s, -len * 0.08), w * 0.28, w * 0.16, 4.6 * s, 12, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 6.2 * s, -len * 0.08), w * 0.24, w * 0.24, 1.0 * s, 12, p.glow);
                b.add_cylinder(Vec3::new(0.0, 7.6 * s, -len * 0.08), w * 0.14, 0.3 * s, 2.6 * s, 10, p.trim);
                return b.build();
            }
            UnitKind::LandFactory | UnitKind::T2LandFactory | UnitKind::T3LandFactory => {
                // Aeon Temple Crescent Portal Land Factory: circular ivory pad, sweeping pearl-gold arches & emerald ring!
                let (s, rings) = match kind {
                    UnitKind::T3LandFactory => (1.34, 3),
                    UnitKind::T2LandFactory => (1.18, 2),
                    _ => (1.0, 1),
                };
                b.add_cylinder(Vec3::ZERO, 17.5 * s, 16.5 * s, 2.0 * s, 16, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.0 * s, 0.0), 13.8 * s, 13.0 * s, 0.45 * s, 16, p.dark);
                b.add_cylinder(Vec3::new(0.0, 2.45 * s, 0.0), 10.6 * s, 10.6 * s, 0.35 * s, 16, p.glow);
                // Sweeping curved pearl-white & gold temple portal arches!
                for r in 0..rings {
                    let z = if rings == 1 { -2.0 * s } else { ((r as f32 / (rings - 1) as f32) * 2.0 - 1.0) * 6.5 * s - 1.5 * s };
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 12.2 * s, 7.0 * s, z), Vec3::new(3.2 * s, 10.8 * s, 3.0 * s), Quat::from_rotation_z(side * 0.24), p.secondary);
                        b.add_rotated_box(Vec3::new(side * 6.8 * s, 13.2 * s, z), Vec3::new(10.8 * s, 2.4 * s, 2.6 * s), Quat::from_rotation_z(-side * 0.22), p.trim);
                    }
                    b.add_cylinder(Vec3::new(0.0, 14.0 * s, z), 2.4 * s, 1.8 * s, 1.4 * s, 12, p.glow);
                }
                b.add_cylinder(Vec3::new(0.0, 2.0 * s, -11.8 * s), 7.8 * s, 5.4 * s, 10.4 * s, 12, p.primary);
                b.add_cylinder(Vec3::new(0.0, 12.4 * s, -11.8 * s), 3.6 * s, 1.2 * s, 3.8 * s, 12, p.glow);
                return b.build();
            }
            UnitKind::AirFactory | UnitKind::T2AirFactory | UnitKind::T3AirFactory => {
                // Aeon Circular Luminous Saucer Air Factory with sweeping twin golden crescent launch pylons!
                let s = match kind {
                    UnitKind::T3AirFactory => 1.28,
                    UnitKind::T2AirFactory => 1.15,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::ZERO, 19.6 * s, 18.4 * s, 2.0 * s, 18, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.0 * s, 0.8 * s), 14.2 * s, 13.6 * s, 0.45 * s, 16, p.dark);
                b.add_cylinder(Vec3::new(0.0, 2.45 * s, 0.8 * s), 11.4 * s, 11.4 * s, 0.35 * s, 16, p.glow);
                b.add_cylinder(Vec3::new(0.0, 2.0 * s, -11.2 * s), 8.6 * s, 6.0 * s, 10.6 * s, 14, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 13.8 * s, 7.6 * s, -2.0 * s), Vec3::new(3.0 * s, 11.4 * s, 11.0 * s), Quat::from_rotation_z(side * 0.28), p.primary);
                    b.add_box(Vec3::new(side * 13.2 * s, 13.2 * s, -2.0 * s), Vec3::new(1.6 * s, 1.1 * s, 9.6 * s), p.trim);
                }
                b.add_cylinder(Vec3::new(0.0, 12.6 * s, -11.2 * s), 4.0 * s, 1.4 * s, 4.0 * s, 12, p.glow);
                return b.build();
            }
            UnitKind::NavalFactory | UnitKind::T2NavalFactory | UnitKind::T3NavalFactory => {
                // Aeon Crescent Pearl Drydock: graceful curved twin pearl arms & glowing emerald archway rings!
                let s = match kind {
                    UnitKind::T3NavalFactory => 1.30,
                    UnitKind::T2NavalFactory => 1.16,
                    _ => 1.0,
                };
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 13.0 * s, -1.2 * s, 0.0), Vec2::new(6.8 * s, 33.0 * s), Vec2::new(5.0 * s, 28.0 * s), 5.6 * s, Vec2::new(-side * 0.8 * s, 1.2 * s), p.secondary);
                    b.add_box(Vec3::new(side * 10.2 * s, 3.2 * s, 0.0), Vec3::new(0.9 * s, 1.2 * s, 24.0 * s), p.glow);
                }
                b.add_cylinder(Vec3::new(0.0, -1.0 * s, -14.2 * s), 13.0 * s, 10.0 * s, 8.8 * s, 14, p.primary);
                for z in [-5.5f32, 5.5] {
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 11.6 * s, 10.4 * s, z * s), Vec3::new(2.8 * s, 11.8 * s, 2.4 * s), Quat::from_rotation_z(side * 0.25), p.secondary);
                    }
                    b.add_box(Vec3::new(0.0, 15.8 * s, z * s), Vec3::new(22.5 * s, 1.8 * s, 2.2 * s), p.trim);
                    b.add_cylinder(Vec3::new(0.0, 15.2 * s, z * s), 2.4 * s, 2.4 * s, 1.8 * s, 12, p.glow);
                }
                return b.build();
            }
            UnitKind::PowerGenerator | UnitKind::T2PowerGenerator | UnitKind::T3PowerGenerator => {
                // Aeon Lotus-Petal Energy Sphere: curved white-gold petals cradling a floating emerald/amber core!
                let (s, h, r): (f32, f32, f32) = match kind {
                    UnitKind::T3PowerGenerator => (1.95, 19.0, 14.2),
                    UnitKind::T2PowerGenerator => (1.55, 14.0, 11.4),
                    _ => (1.0, 8.2, 6.4),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.88, 2.0 * s.min(1.4), 16, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.0, 0.0), r * 0.62, r * 0.42, h * 0.42, 14, p.secondary);
                // Floating luminous energy orb suspended inside the lotus petals!
                b.add_cylinder(Vec3::new(0.0, h * 0.48, 0.0), r * 0.36, r * 0.36, h * 0.34, 14, p.glow);
                b.add_cylinder(Vec3::new(0.0, h * 0.56, 0.0), r * 0.40, r * 0.40, h * 0.14, 14, amber_glow);
                for k in 0..4 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_2;
                    let base = Vec3::new(ang.cos() * r * 0.78, 2.2, ang.sin() * r * 0.78);
                    let tip = Vec3::new(ang.cos() * r * 0.44, h * 0.96, ang.sin() * r * 0.44);
                    b.add_tube(base, tip, 1.2 * s, 0.55 * s, 8, p.trim);
                }
                return b.build();
            }
            UnitKind::MassExtractor | UnitKind::T2MassExtractor | UnitKind::T3MassExtractor => {
                // Aeon Lotus-Arch Mass Extractor: smooth circular ivory base + 4 curving gold petals around emerald core!
                let (s, h, r) = match kind {
                    UnitKind::T3MassExtractor => (1.42, 14.8, 10.8),
                    UnitKind::T2MassExtractor => (1.18, 11.2, 9.0),
                    _ => (1.0, 8.0, 7.4),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.88, 2.2 * s, 16, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), r * 0.58, r * 0.44, h * 0.55, 14, p.secondary);
                b.add_cylinder(Vec3::new(0.0, h * 0.42, 0.0), r * 0.46, r * 0.46, 1.8 * s, 14, emerald_glow);
                for k in 0..4 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_2;
                    b.add_tube(
                        Vec3::new(ang.cos() * r * 0.80, 2.2 * s, ang.sin() * r * 0.80),
                        Vec3::new(ang.cos() * r * 0.34, h * 0.95, ang.sin() * r * 0.34),
                        0.95 * s,
                        0.45 * s,
                        8,
                        p.trim,
                    );
                }
                return b.build();
            }
            UnitKind::ShieldGenerator | UnitKind::T3HeavyShield => {
                // Aeon Luminary Crescent Obelisk Shield: sculpted white-gold curved prongs cradling a floating emerald orb!
                let s = if kind == UnitKind::T3HeavyShield { 1.26 } else { 1.0 };
                b.add_cylinder(Vec3::ZERO, 13.0 * s, 11.6 * s, 2.4 * s, 16, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.4 * s, 0.0), 8.6 * s, 6.0 * s, 5.4 * s, 14, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 6.8 * s, 10.8 * s, 0.0), Vec3::new(2.6 * s, 11.0 * s, 4.0 * s), Quat::from_rotation_z(-side * 0.24), p.primary);
                    b.add_rotated_box(Vec3::new(side * 4.8 * s, 17.6 * s, 0.0), Vec3::new(2.2 * s, 6.2 * s, 3.0 * s), Quat::from_rotation_z(side * 0.36), p.trim);
                }
                b.add_cylinder(Vec3::new(0.0, 12.2 * s, 0.0), 3.6 * s, 3.6 * s, 3.6 * s, 14, p.glow);
                return b.build();
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Aeon Eruption / Oblivion Fluted Ivory-Gold Pedestal Tower with glowing emerald ring!
                let (s, h) = match kind {
                    UnitKind::T3PointDefense => (1.28, 8.4),
                    UnitKind::T2PointDefense => (1.16, 8.0),
                    _ => (1.0, 6.2),
                };
                b.add_cylinder(Vec3::ZERO, 6.8 * s, 5.8 * s, 2.2 * s, 14, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), 4.6 * s, 3.6 * s, h - 2.2 * s, 14, p.secondary);
                b.add_cylinder(Vec3::new(0.0, h * 0.60, 0.0), 4.2 * s, 4.2 * s, 0.9, 14, p.glow);
                b.add_cylinder(Vec3::new(0.0, h - 0.8, 0.0), 3.8 * s, 3.6 * s, 0.9, 14, p.trim);
                return b.build();
            }
            _ => {}
        }
    }

    // Signature Cybran Nation custom silhouettes for iconic core units!
    if faction == Faction::Cybran {
        match kind {
            UnitKind::Acu => {
                // Cybran ACU: hunched cybernetic obsidian torso, spiked shoulder blades, crimson cyclops eye & dorsal fins!
                b.add_tapered_box(Vec3::new(0.0, 7.2, 0.0), Vec2::new(6.2, 4.0), Vec2::new(5.2, 3.6), 1.8, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.8, 0.4), Vec2::new(5.8, 4.4), Vec2::new(8.8, 6.2), 5.2, Vec2::new(0.0, 0.8), p.primary);
                b.add_tapered_box(Vec3::new(0.0, 10.6, 3.2), Vec2::new(3.6, 1.4), Vec2::new(2.2, 0.8), 2.8, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(0.0, 11.8, 3.8), Vec3::new(1.8, 1.0, 0.5), p.glow);
                // Swept cybernetic dorsal blade fins!
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 5.4, 13.4, -0.4),
                        Vec3::new(3.6, 2.0, 6.4),
                        Quat::from_rotation_z(-side * 0.35) * Quat::from_rotation_x(-0.18),
                        p.secondary,
                    );
                    b.add_rotated_box(
                        Vec3::new(side * 2.2, 15.6, -3.2),
                        Vec3::new(0.65, 5.2, 2.8),
                        Quat::from_rotation_x(-0.42),
                        p.trim,
                    );
                    b.add_box(Vec3::new(side * 2.2, 14.0, -3.6), Vec3::new(0.9, 1.8, 1.0), p.glow);
                }
                // Angular cyclops head with iconic glowing crimson eye slit!
                b.add_tapered_box(Vec3::new(0.0, 14.0, 1.0), Vec2::new(3.2, 3.8), Vec2::new(1.8, 2.6), 2.4, Vec2::new(0.0, 0.5), p.dark);
                b.add_box(Vec3::new(0.0, 15.2, 2.7), Vec3::new(1.5, 0.55, 0.4), p.glow);
                return b.build();
            }
            UnitKind::Striker => {
                // Cybran Mantis T1 Assault Bot: agile 4-legged spider carapace (animated legs mounted dynamically!)
                b.add_tapered_box(Vec3::new(0.0, 1.3, 0.0), Vec2::new(4.4, 5.6), Vec2::new(3.2, 4.2), 1.4, Vec2::new(0.0, 0.4), p.primary);
                b.add_box(Vec3::new(0.0, 2.1, 2.4), Vec3::new(1.6, 0.45, 0.4), p.glow);
                return b.build();
            }
            UnitKind::Pillar => {
                // Cybran Rhino T2 Heavy Tank: sleek angular double-prow hull with crimson intake glow!
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 3.2, 0.0, 0.4), Vec2::new(2.2, 9.6), Vec2::new(1.6, 8.2), 2.1, Vec2::new(0.0, 0.6), p.dark);
                    b.add_tapered_box(Vec3::new(side * 3.2, 2.1, 0.6), Vec2::new(1.8, 8.2), Vec2::new(1.1, 6.4), 1.1, Vec2::new(0.0, 0.6), p.secondary);
                    b.add_box(Vec3::new(side * 3.2, 1.8, 4.9), Vec3::new(1.0, 0.55, 0.5), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 1.2, -0.2), Vec2::new(5.6, 8.2), Vec2::new(4.4, 6.4), 2.2, Vec2::ZERO, p.primary);
                return b.build();
            }
            UnitKind::MobileShield => {
                // Cybran Deceiver T2 Mobile Radar Stealth Generator: 4-legged spider carapace (animated legs mounted dynamically!)
                b.add_tapered_box(Vec3::new(0.0, 1.6, 0.0), Vec2::new(5.2, 6.4), Vec2::new(3.8, 4.8), 2.2, Vec2::ZERO, p.primary);
                b.add_cylinder(Vec3::new(0.0, 3.8, 0.0), 1.6, 0.9, 1.2, 8, violet_glow);
                return b.build();
            }
            UnitKind::Sacu => {
                // Cybran SACU: angular obsidian cybernetic torso, swept twin shoulder blades & scarlet eye!
                b.add_tapered_box(Vec3::new(0.0, 6.6, 0.0), Vec2::new(5.4, 3.6), Vec2::new(4.4, 3.2), 1.6, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(0.0, 8.0, 0.3), Vec2::new(5.0, 3.8), Vec2::new(7.4, 5.2), 4.6, Vec2::new(0.0, 0.6), p.primary);
                b.add_box(Vec3::new(0.0, 10.6, 3.2), Vec3::new(1.5, 0.85, 0.5), p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 4.6, 12.2, -0.3),
                        Vec3::new(3.0, 1.6, 5.2),
                        Quat::from_rotation_z(-side * 0.36) * Quat::from_rotation_x(-0.16),
                        p.secondary,
                    );
                    b.add_rotated_box(
                        Vec3::new(side * 1.9, 14.2, -2.6),
                        Vec3::new(0.55, 4.2, 2.2),
                        Quat::from_rotation_x(-0.42),
                        p.trim,
                    );
                }
                b.add_tapered_box(Vec3::new(0.0, 12.6, 0.8), Vec2::new(2.8, 3.2), Vec2::new(1.6, 2.2), 2.0, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(0.0, 13.6, 2.3), Vec3::new(1.3, 0.45, 0.35), p.glow);
                return b.build();
            }
            UnitKind::Engineer | UnitKind::T2Engineer | UnitKind::T3Engineer => {
                // Cybran Spider-Claw Field Engineer: dark angular chassis, crimson optic & twin forward pincers!
                let s = match kind {
                    UnitKind::T3Engineer => 1.38,
                    UnitKind::T2Engineer => 1.18,
                    _ => 1.0,
                };
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(
                        Vec3::new(side * 1.85 * s, 0.85 * s, 0.0),
                        Vec3::new(0.95 * s, 1.1 * s, 4.6 * s),
                        Quat::from_rotation_z(-side * 0.18),
                        p.dark,
                    );
                    b.add_tube(
                        Vec3::new(side * 1.2 * s, 1.9 * s, 1.2 * s),
                        Vec3::new(side * 0.85 * s, 2.6 * s, 3.3 * s),
                        0.26 * s,
                        0.16 * s,
                        6,
                        p.trim,
                    );
                }
                b.add_tapered_box(
                    Vec3::new(0.0, 0.8 * s, -0.2 * s),
                    Vec2::new(3.2 * s, 4.4 * s),
                    Vec2::new(2.0 * s, 3.0 * s),
                    1.9 * s,
                    Vec2::new(0.0, 0.3 * s),
                    p.primary,
                );
                b.add_box(Vec3::new(0.0, 2.6 * s, 3.2 * s), Vec3::new(1.1 * s, 0.5 * s, 0.5 * s), p.glow);
                b.add_box(Vec3::new(0.0, 2.1 * s, 1.6 * s), Vec3::new(1.3 * s, 0.38 * s, 0.3 * s), p.glow);
                return b.build();
            }
            UnitKind::Lobo => {
                // Cybran Medusa T1 Mobile Artillery: angular obsidian split-skid carriage with crimson recoil spikes!
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 2.4, 0.0, 0.0), Vec2::new(1.4, 6.8), Vec2::new(1.0, 5.6), 1.8, Vec2::new(0.0, 0.4), p.dark);
                    b.add_rotated_box(Vec3::new(side * 2.1, 1.0, -3.6), Vec3::new(1.0, 1.8, 0.45), Quat::from_rotation_x(-0.55), p.trim);
                    b.add_box(Vec3::new(side * 2.4, 1.6, 3.1), Vec3::new(0.55, 0.38, 0.35), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 0.9, -0.2), Vec2::new(3.8, 5.8), Vec2::new(2.8, 4.4), 1.9, Vec2::ZERO, p.primary);
                return b.build();
            }
            UnitKind::Interceptor | UnitKind::AirSuperiorityFighter => {
                // Cybran Jester / Gemini: forward-swept razor-blade obsidian fighter with twin crimson afterburners!
                let s = if kind == UnitKind::AirSuperiorityFighter { 1.24 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.6 * s, 0.4 * s), Vec2::new(2.0 * s, 9.6 * s), Vec2::new(1.2 * s, 6.8 * s), 1.4 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 0.75 * s, 2.2 * s), Vec3::new(0.95 * s, 0.55 * s, 2.2 * s), p.glow);
                // Iconic Cybran forward-swept scissor wings!
                b.add_rotated_box(Vec3::new(-3.8 * s, 0.0, 0.4 * s), Vec3::new(7.4 * s, 0.32 * s, 2.2 * s), Quat::from_rotation_y(0.46), p.secondary);
                b.add_rotated_box(Vec3::new(3.8 * s, 0.0, 0.4 * s), Vec3::new(7.4 * s, 0.32 * s, 2.2 * s), Quat::from_rotation_y(-0.46), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 2.2 * s, 0.8 * s, -2.6 * s), Vec3::new(0.3 * s, 2.2 * s, 2.4 * s), Quat::from_rotation_z(-side * 0.40), p.trim);
                    b.add_box(Vec3::new(side * 1.1 * s, -0.1 * s, -4.4 * s), Vec3::new(0.75 * s, 0.65 * s, 0.9 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::Bomber | UnitKind::StrategicBomber => {
                // Cybran Zeus / Revenant: razor-winged dark obsidian bat/stealth delta bomber with scarlet core!
                let s = if kind == UnitKind::StrategicBomber { 1.48 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.9 * s, 0.6 * s), Vec2::new(3.4 * s, 11.4 * s), Vec2::new(2.0 * s, 8.2 * s), 1.9 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 0.95 * s, 3.2 * s), Vec3::new(1.5 * s, 0.6 * s, 2.6 * s), p.glow);
                // Sharp serrated bat-wings angled sharply backward!
                b.add_rotated_box(Vec3::new(-5.8 * s, 0.0, -0.8 * s), Vec3::new(10.8 * s, 0.45 * s, 3.4 * s), Quat::from_rotation_y(-0.42), p.secondary);
                b.add_rotated_box(Vec3::new(5.8 * s, 0.0, -0.8 * s), Vec3::new(10.8 * s, 0.45 * s, 3.4 * s), Quat::from_rotation_y(0.42), p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 9.8 * s, 0.2 * s, 0.8 * s), Vec3::new(0.55 * s, 0.7 * s, 4.8 * s), Quat::from_rotation_y(side * 0.16), p.trim);
                    b.add_box(Vec3::new(side * 2.4 * s, -0.2 * s, -4.6 * s), Vec3::new(1.1 * s, 0.85 * s, 1.0 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::Stinger | UnitKind::HeavyGunship => {
                // Cybran Renegade / Wailer: insectoid twin-blade obsidian gunship with crimson laser pods!
                let s = if kind == UnitKind::HeavyGunship { 1.32 } else { 1.0 };
                b.add_tapered_box(Vec3::new(0.0, -0.9 * s, 0.8 * s), Vec2::new(3.0 * s, 12.2 * s), Vec2::new(2.0 * s, 9.2 * s), 2.4 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 0.8 * s, 5.0 * s), Vec3::new(1.6 * s, 0.9 * s, 2.2 * s), p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 4.4 * s, 0.7 * s, 0.2 * s), Vec3::new(6.8 * s, 0.65 * s, 2.4 * s), Quat::from_rotation_z(-side * 0.24), p.secondary);
                    b.add_tube(Vec3::new(side * 6.8 * s, 0.0, -1.8 * s), Vec3::new(side * 6.8 * s, 0.0, 3.2 * s), 1.15 * s, 0.95 * s, 8, p.dark);
                    b.add_box(Vec3::new(side * 6.8 * s, 0.0, -2.0 * s), Vec3::new(1.1 * s, 1.0 * s, 0.7 * s), p.glow);
                    b.add_tube(Vec3::new(side * 2.2 * s, -0.8 * s, 2.4 * s), Vec3::new(side * 2.2 * s, -1.0 * s, 7.6 * s), 0.26 * s, 0.20 * s, 6, p.barrel);
                }
                b.add_rotated_box(Vec3::new(0.0, 1.4 * s, -6.2 * s), Vec3::new(0.55 * s, 3.0 * s, 4.4 * s), Quat::from_rotation_x(-0.25), p.trim);
                return b.build();
            }
            UnitKind::AirTransport => {
                // Cybran Dragon Fly: skeletal obsidian insectoid dropship with 4 angled blade thruster pods!
                b.add_tapered_box(Vec3::new(0.0, 0.3, 0.4), Vec2::new(3.4, 14.6), Vec2::new(2.2, 11.4), 2.1, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 1.4, 6.2), Vec3::new(1.8, 0.8, 2.2), p.glow);
                for side in [-1.0f32, 1.0] {
                    for z in [2.6f32, -3.4] {
                        b.add_rotated_box(Vec3::new(side * 4.6, 1.3, z), Vec3::new(5.4, 0.55, 1.8), Quat::from_rotation_z(-side * 0.16), p.secondary);
                        b.add_cylinder(Vec3::new(side * 6.8, 0.2, z), 1.8, 1.4, 1.8, 6, p.dark);
                        b.add_cylinder(Vec3::new(side * 6.8, 0.0, z), 1.2, 1.2, 0.45, 6, p.glow);
                    }
                    b.add_rotated_box(Vec3::new(side * 2.2, 2.2, -6.2), Vec3::new(0.45, 2.8, 3.2), Quat::from_rotation_z(-side * 0.34), p.trim);
                }
                return b.build();
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Cybran Trident / Salem / Galaxy: razor-sharp stealth obsidian split-prow trimaran warship!
                let (s, len, w) = match kind {
                    UnitKind::Battleship => (1.55, 42.0, 13.8),
                    UnitKind::Destroyer => (1.18, 28.0, 9.4),
                    _ => (0.92, 18.0, 6.8),
                };
                b.add_tapered_box(Vec3::new(0.0, -1.4 * s, -0.8 * s), Vec2::new(w * 0.72, len * 0.84), Vec2::new(w * 0.54, len * 0.76), 3.4 * s, Vec2::ZERO, p.dark);
                // Twin razor-sharp outrigger sponson blades framing a split prow!
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(
                        Vec3::new(side * w * 0.42, -1.0 * s, len * 0.14),
                        Vec2::new(w * 0.22, len * 0.78),
                        Vec2::new(w * 0.12, len * 0.62),
                        3.2 * s,
                        Vec2::new(0.0, len * 0.12),
                        p.primary,
                    );
                    b.add_box(Vec3::new(side * w * 0.42, 1.6 * s, len * 0.48), Vec3::new(0.85 * s, 0.6 * s, 1.8 * s), p.glow);
                }
                // Swept shark-fin obsidian stealth bridge!
                b.add_tapered_box(Vec3::new(0.0, 2.2 * s, -len * 0.10), Vec2::new(w * 0.46, len * 0.34), Vec2::new(w * 0.26, len * 0.20), 4.6 * s, Vec2::new(0.0, -len * 0.04), p.secondary);
                b.add_box(Vec3::new(0.0, 5.2 * s, len * 0.02), Vec3::new(w * 0.32, 0.9 * s, 0.8 * s), p.glow);
                b.add_rotated_box(Vec3::new(0.0, 8.0 * s, -len * 0.16), Vec3::new(0.7 * s, 4.8 * s, 3.2 * s), Quat::from_rotation_x(-0.36), p.trim);
                return b.build();
            }
            UnitKind::LandFactory | UnitKind::T2LandFactory | UnitKind::T3LandFactory => {
                // Cybran Skeletal Spider-Rib Land Factory: curved obsidian blade ribs & glowing crimson spine!
                let (s, ribs) = match kind {
                    UnitKind::T3LandFactory => (1.34, 4),
                    UnitKind::T2LandFactory => (1.18, 3),
                    _ => (1.0, 2),
                };
                b.add_tapered_box(Vec3::ZERO, Vec2::new(30.0 * s, 30.0 * s), Vec2::new(28.0 * s, 28.0 * s), 2.0 * s, Vec2::ZERO, concrete);
                b.add_box(Vec3::new(0.0, 2.15 * s, 0.6 * s), Vec3::new(16.5 * s, 0.35 * s, 25.0 * s), p.dark);
                // Arched obsidian spider-rib claws curving over the fabrication deck!
                for r in 0..ribs {
                    let t = if ribs == 1 { 0.0 } else { (r as f32 / (ribs - 1) as f32) * 2.0 - 1.0 };
                    let z = t * 8.5 * s;
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(
                            Vec3::new(side * 11.8 * s, 7.6 * s, z),
                            Vec3::new(2.8 * s, 12.0 * s, 2.8 * s),
                            Quat::from_rotation_z(side * 0.28),
                            p.primary,
                        );
                        b.add_rotated_box(
                            Vec3::new(side * 6.8 * s, 13.4 * s, z),
                            Vec3::new(11.0 * s, 2.2 * s, 2.4 * s),
                            Quat::from_rotation_z(-side * 0.18),
                            p.secondary,
                        );
                        b.add_box(Vec3::new(side * 12.6 * s, 8.2 * s, z), Vec3::new(0.7 * s, 6.4 * s, 0.8 * s), p.glow);
                    }
                    b.add_box(Vec3::new(0.0, 14.4 * s, z), Vec3::new(3.2 * s, 1.1 * s, 2.2 * s), p.glow);
                }
                // Rear angular obsidian neural core + crimson fabrication bay!
                b.add_tapered_box(Vec3::new(0.0, 2.0 * s, -11.4 * s), Vec2::new(20.0 * s, 6.2 * s), Vec2::new(14.0 * s, 4.2 * s), 10.6 * s, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(0.0, 7.6 * s, -8.8 * s), Vec3::new(11.0 * s, 2.4 * s, 0.9 * s), p.glow);
                if kind != UnitKind::LandFactory {
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 9.8 * s, 16.0 * s, -10.4 * s), Vec3::new(1.4 * s, 8.4 * s, 3.2 * s), Quat::from_rotation_x(-0.28), p.trim);
                    }
                }
                return b.build();
            }
            UnitKind::AirFactory | UnitKind::T2AirFactory | UnitKind::T3AirFactory => {
                // Cybran Razor-Blade Air Factory: angular obsidian flight deck, crimson chevrons & swept claw hangar!
                let s = match kind {
                    UnitKind::T3AirFactory => 1.28,
                    UnitKind::T2AirFactory => 1.15,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::ZERO, 19.5 * s, 18.2 * s, 2.0 * s, 6, concrete);
                b.add_box(Vec3::new(0.0, 2.15 * s, 2.4 * s), Vec3::new(22.0 * s, 0.32 * s, 24.0 * s), p.dark);
                for z in [-4.0f32, 3.0, 10.0] {
                    b.add_box(Vec3::new(-9.5 * s, 2.45 * s, z * s), Vec3::new(1.2 * s, 0.4 * s, 2.8 * s), p.glow);
                    b.add_box(Vec3::new(9.5 * s, 2.45 * s, z * s), Vec3::new(1.2 * s, 0.4 * s, 2.8 * s), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, 2.0 * s, -10.8 * s), Vec2::new(26.0 * s, 9.2 * s), Vec2::new(18.0 * s, 6.0 * s), 11.4 * s, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(0.0, 8.4 * s, -6.5 * s), Vec3::new(15.0 * s, 2.2 * s, 0.9 * s), p.glow);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 13.8 * s, 8.2 * s, -4.0 * s), Vec3::new(2.6 * s, 11.8 * s, 12.0 * s), Quat::from_rotation_z(side * 0.34), p.secondary);
                    b.add_box(Vec3::new(side * 14.0 * s, 11.4 * s, -4.0 * s), Vec3::new(0.9 * s, 1.0 * s, 10.0 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::NavalFactory | UnitKind::T2NavalFactory | UnitKind::T3NavalFactory => {
                // Cybran Skeletal Claw Drydock: razor obsidian pontoons bridged by curved red-lit rib claws!
                let (s, ribs) = match kind {
                    UnitKind::T3NavalFactory => (1.30, 3),
                    UnitKind::T2NavalFactory => (1.16, 3),
                    _ => (1.0, 2),
                };
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 13.0 * s, -1.2 * s, 0.0), Vec2::new(6.8 * s, 34.0 * s), Vec2::new(4.8 * s, 29.0 * s), 5.6 * s, Vec2::new(0.0, 1.6 * s), p.primary);
                    b.add_box(Vec3::new(side * 9.8 * s, 3.0 * s, 0.0), Vec3::new(0.9 * s, 1.2 * s, 24.0 * s), p.glow);
                }
                b.add_tapered_box(Vec3::new(0.0, -1.0 * s, -14.5 * s), Vec2::new(32.0 * s, 7.2 * s), Vec2::new(24.0 * s, 5.2 * s), 7.8 * s, Vec2::ZERO, p.dark);
                for r in 0..ribs {
                    let t = if ribs == 1 { 0.0 } else { (r as f32 / (ribs - 1) as f32) * 2.0 - 1.0 };
                    let z = t * 8.0 * s;
                    for side in [-1.0f32, 1.0] {
                        b.add_rotated_box(Vec3::new(side * 12.2 * s, 10.0 * s, z), Vec3::new(2.4 * s, 12.2 * s, 2.4 * s), Quat::from_rotation_z(side * 0.28), p.secondary);
                    }
                    b.add_box(Vec3::new(0.0, 15.6 * s, z), Vec3::new(24.5 * s, 1.8 * s, 2.2 * s), p.trim);
                    b.add_box(Vec3::new(0.0, 14.6 * s, z), Vec3::new(15.0 * s, 0.55 * s, 0.9 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::PowerGenerator | UnitKind::T2PowerGenerator | UnitKind::T3PowerGenerator => {
                // Cybran Spiked Obsidian Tripod Reactor cradling a blazing crimson-amber vertical plasma rod!
                let (s, h, r): (f32, f32, f32) = match kind {
                    UnitKind::T3PowerGenerator => (1.95, 19.5, 14.0),
                    UnitKind::T2PowerGenerator => (1.55, 14.2, 11.2),
                    _ => (1.0, 8.0, 6.2),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.88, 2.0 * s.min(1.4), 6, concrete);
                b.add_cylinder(Vec3::new(0.0, 1.8, 0.0), r * 0.36, r * 0.24, h * 0.85, 8, p.dark);
                b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), r * 0.30, r * 0.28, h * 0.68, 8, amber_glow);
                b.add_cylinder(Vec3::new(0.0, h * 0.82, 0.0), r * 0.26, r * 0.10, h * 0.22, 8, p.glow);
                for k in 0..3 {
                    let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                    let outer = Vec3::new(ang.cos() * r * 0.82, 2.0, ang.sin() * r * 0.82);
                    let tip = Vec3::new(ang.cos() * r * 0.38, h * 1.02, ang.sin() * r * 0.38);
                    b.add_tube(outer, tip, 1.05 * s, 0.45 * s, 6, p.primary);
                    b.add_box(Vec3::new(ang.cos() * r * 0.66, h * 0.45, ang.sin() * r * 0.66), Vec3::new(1.1 * s, 2.4 * s, 1.1 * s), p.trim);
                }
                return b.build();
            }
            UnitKind::MassExtractor | UnitKind::T2MassExtractor | UnitKind::T3MassExtractor => {
                // Cybran 3-Claw Arachnid Drill Rig with jagged obsidian buttresses & glowing emerald bore!
                let (s, h, r) = match kind {
                    UnitKind::T3MassExtractor => (1.42, 14.8, 10.8),
                    UnitKind::T2MassExtractor => (1.18, 11.2, 9.0),
                    _ => (1.0, 8.0, 7.4),
                };
                b.add_cylinder(Vec3::ZERO, r, r * 0.86, 2.2 * s, 6, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), r * 0.56, r * 0.38, h * 0.65, 6, p.primary);
                b.add_cylinder(Vec3::new(0.0, h * 0.45, 0.0), r * 0.48, r * 0.48, 1.5 * s, 6, emerald_glow);
                for k in 0..3 {
                    let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                    let knee = Vec3::new(ang.cos() * r * 0.92, h * 0.62, ang.sin() * r * 0.92);
                    let foot = Vec3::new(ang.cos() * r * 0.88, 1.4, ang.sin() * r * 0.88);
                    let top = Vec3::new(ang.cos() * r * 0.30, h * 0.95, ang.sin() * r * 0.30);
                    b.add_tube(foot, knee, 0.85 * s, 0.68 * s, 6, p.dark);
                    b.add_tube(knee, top, 0.68 * s, 0.45 * s, 6, p.trim);
                    b.add_box(knee, Vec3::new(1.2 * s, 1.2 * s, 1.2 * s), p.glow);
                }
                return b.build();
            }
            UnitKind::ShieldGenerator | UnitKind::T3HeavyShield => {
                // Cybran ED4/ED5 Spider-Crown Shield Projector: 4 spiked obsidian blades curving around a crimson-violet emitter!
                let s = if kind == UnitKind::T3HeavyShield { 1.26 } else { 1.0 };
                b.add_cylinder(Vec3::ZERO, 13.0 * s, 11.4 * s, 2.4 * s, 6, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.4 * s, 0.0), 8.2 * s, 5.2 * s, 6.2 * s, 6, p.dark);
                for k in 0..4 {
                    let ang = k as f32 * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                    let base = Vec3::new(ang.cos() * 10.6 * s, 2.4 * s, ang.sin() * 10.6 * s);
                    let crown = Vec3::new(ang.cos() * 4.6 * s, 15.8 * s, ang.sin() * 4.6 * s);
                    b.add_tube(base, crown, 1.3 * s, 0.6 * s, 6, p.primary);
                    b.add_box(crown, Vec3::new(1.5 * s, 1.5 * s, 1.5 * s), p.glow);
                }
                b.add_cylinder(Vec3::new(0.0, 8.6 * s, 0.0), 3.6 * s, 2.4 * s, 8.2 * s, 8, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 12.2 * s, 0.0), 4.2 * s, 4.2 * s, 1.5 * s, 8, violet_glow);
                return b.build();
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Cybran Hexagonal Spiked Obsidian Turret Plinth with angled crimson armor fins!
                let (s, h) = match kind {
                    UnitKind::T3PointDefense => (1.28, 8.4),
                    UnitKind::T2PointDefense => (1.16, 8.0),
                    _ => (1.0, 6.2),
                };
                b.add_cylinder(Vec3::ZERO, 6.8 * s, 5.6 * s, 2.2 * s, 6, concrete);
                b.add_cylinder(Vec3::new(0.0, 2.2 * s, 0.0), 4.8 * s, 3.4 * s, h - 2.2 * s, 6, p.primary);
                for k in 0..3 {
                    let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                    b.add_tube(
                        Vec3::new(ang.cos() * 6.4 * s, 1.8 * s, ang.sin() * 6.4 * s),
                        Vec3::new(ang.cos() * 3.4 * s, h * 0.92, ang.sin() * 3.4 * s),
                        0.9 * s,
                        0.5 * s,
                        6,
                        p.trim,
                    );
                }
                b.add_cylinder(Vec3::new(0.0, h - 0.8, 0.0), 3.8 * s, 3.6 * s, 0.9, 6, p.dark);
                return b.build();
            }
            _ => {}
        }
    }

    match kind {
        UnitKind::Acu => {
            // Armored waist & hip block (articulated legs animate separately from hip pivots!).
            b.add_tapered_box(Vec3::new(0.0, 7.2, 0.0), Vec2::new(6.8, 4.4), Vec2::new(5.6, 4.0), 1.8, Vec2::ZERO, p.dark);
            // Sloped trapezoidal UEF heavy chest chassis!
            b.add_tapered_box(Vec3::new(0.0, 8.8, 0.2), Vec2::new(6.2, 4.6), Vec2::new(8.6, 5.8), 5.0, Vec2::new(0.0, 0.3), p.primary);
            b.add_tapered_box(Vec3::new(0.0, 9.6, 2.7), Vec2::new(4.2, 1.2), Vec2::new(5.2, 0.8), 3.4, Vec2::ZERO, p.secondary);
            // Glowing HDR fusion core + chest intake vents.
            b.add_cylinder(Vec3::new(0.0, 11.4, 3.0), 1.45, 1.45, 0.6, 8, p.dark);
            b.add_box(Vec3::new(0.0, 11.4, 3.35), Vec3::new(2.2, 1.6, 0.45), p.glow);
            // Twin rear fusion reactor backpack pods + glowing exhaust slits.
            b.add_tapered_box(Vec3::new(-2.1, 9.2, -3.2), Vec2::new(2.6, 2.4), Vec2::new(2.2, 2.0), 5.2, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(2.1, 9.2, -3.2), Vec2::new(2.6, 2.4), Vec2::new(2.2, 2.0), 5.2, Vec2::ZERO, p.dark);
            b.add_box(Vec3::new(-2.1, 13.8, -3.2), Vec3::new(1.6, 0.6, 1.4), p.glow);
            b.add_box(Vec3::new(2.1, 13.8, -3.2), Vec3::new(1.6, 0.6, 1.4), p.glow);
            // Iconic wide UEF armored shoulder pauldrons with beveled tops.
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 5.6, 12.2, 0.0), Vec2::new(3.8, 5.4), Vec2::new(2.6, 4.0), 2.8, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(side * 5.6, 13.8, 2.2), Vec3::new(2.2, 0.7, 0.5), p.trim);
            }
            // Armored commander head with recessed glowing visor & dual comms antennas.
            b.add_tapered_box(Vec3::new(0.0, 13.8, 0.5), Vec2::new(3.4, 3.4), Vec2::new(2.6, 2.8), 2.4, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 15.1, 2.0), Vec3::new(2.3, 0.65, 0.35), p.glow);
            b.add_tube(Vec3::new(-1.3, 16.0, -0.3), Vec3::new(-1.8, 19.2, -0.8), 0.18, 0.08, 6, p.steel);
            b.add_tube(Vec3::new(1.3, 16.0, -0.3), Vec3::new(1.6, 18.2, -0.6), 0.14, 0.07, 6, p.steel);
        }
        UnitKind::Striker => {
            // Detailed dual track pods with beveled armored skirts & drive sprockets.
            for side in [-1.0f32, 1.0] {
                let x = side * 2.55;
                b.add_tapered_box(Vec3::new(x, 0.0, 0.0), Vec2::new(1.5, 6.8), Vec2::new(1.5, 8.0), 1.1, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(x, 1.1, 0.0), Vec2::new(1.5, 8.0), Vec2::new(1.3, 6.8), 0.95, Vec2::ZERO, p.dark);
                // Side armored skirt plate over upper treads + 4 steel road-wheel hubs!
                b.add_box(Vec3::new(x + side * 0.25, 1.55, 0.0), Vec3::new(0.45, 0.9, 6.6), p.trim);
                for rz in [-2.4f32, -0.8, 0.8, 2.4] {
                    b.add_tube(
                        Vec3::new(x + side * 0.55, 0.65, rz),
                        Vec3::new(x + side * 0.82, 0.65, rz),
                        0.46,
                        0.42,
                        8,
                        p.steel,
                    );
                }
            }
            // Sloped trapezoidal main hull + angled front glacis + headlights.
            b.add_tapered_box(Vec3::new(0.0, 0.85, -0.1), Vec2::new(4.2, 6.8), Vec2::new(3.8, 5.4), 1.9, Vec2::new(0.0, -0.3), p.primary);
            b.add_rotated_box(Vec3::new(0.0, 1.7, 3.1), Vec3::new(3.8, 0.9, 2.0), Quat::from_rotation_x(0.42), p.secondary);
            b.add_box(Vec3::new(-1.5, 2.0, 3.5), Vec3::new(0.5, 0.35, 0.35), p.glow);
            b.add_box(Vec3::new(1.5, 2.0, 3.5), Vec3::new(0.5, 0.35, 0.35), p.glow);
            // Rear engine grille, twin exhaust pipes & subtle warm thruster heat vent.
            b.add_box(Vec3::new(0.0, 2.65, -2.2), Vec3::new(3.0, 0.4, 1.6), p.dark);
            b.add_box(Vec3::new(0.0, 1.65, -3.55), Vec3::new(2.0, 0.32, 0.25), amber_glow);
            b.add_tube(Vec3::new(-1.1, 2.2, -3.1), Vec3::new(-1.1, 2.8, -3.8), 0.25, 0.22, 6, p.steel);
            b.add_tube(Vec3::new(1.1, 2.2, -3.1), Vec3::new(1.1, 2.8, -3.8), 0.25, 0.22, 6, p.steel);
        }
        UnitKind::Lobo => {
            // Heavy wide artillery chassis + dual hydraulic rear recoil spades.
            for side in [-1.0f32, 1.0] {
                let x = side * 2.35;
                b.add_tapered_box(Vec3::new(x, 0.0, 0.0), Vec2::new(1.4, 5.8), Vec2::new(1.4, 6.8), 1.0, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(x, 1.0, 0.0), Vec2::new(1.4, 6.8), Vec2::new(1.2, 5.8), 0.85, Vec2::ZERO, p.dark);
                // Rear stabilizer spade dug into ground.
                b.add_rotated_box(Vec3::new(x * 0.75, 0.9, -3.6), Vec3::new(1.4, 1.8, 0.5), Quat::from_rotation_x(-0.55), p.steel);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.8, -0.1), Vec2::new(3.8, 6.0), Vec2::new(3.5, 5.0), 1.9, Vec2::ZERO, p.primary);
            // Forward armored driver cab with glowing viewport slit.
            b.add_tapered_box(Vec3::new(0.0, 2.4, 1.6), Vec2::new(2.8, 2.2), Vec2::new(2.2, 1.5), 1.1, Vec2::new(0.0, -0.2), p.secondary);
            b.add_box(Vec3::new(0.0, 3.05, 2.45), Vec3::new(1.8, 0.35, 0.25), p.glow);
        }
        UnitKind::MechMarine => {
            // Pelvis chassis (articulated reverse-jointed legs animate separately from hip pivots!).
            b.add_tapered_box(Vec3::new(0.0, 2.7, 0.0), Vec2::new(2.4, 1.8), Vec2::new(2.0, 1.5), 0.9, Vec2::ZERO, p.dark);
        }
        UnitKind::Snoop => {
            // Sleek 4-wheel armored recon scout APC with sloped canopy & parabolic recon dish.
            for (sx, sz) in [(-1.6, 1.7), (1.6, 1.7), (-1.6, -1.7), (1.6, -1.7)] {
                b.add_tube(Vec3::new(sx - 0.35, 0.75, sz), Vec3::new(sx + 0.35, 0.75, sz), 0.75, 0.75, 8, p.dark);
                b.add_tube(Vec3::new(sx - 0.4, 0.75, sz), Vec3::new(sx + 0.4, 0.75, sz), 0.35, 0.35, 6, p.steel);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.7, 0.0), Vec2::new(2.8, 5.2), Vec2::new(2.2, 3.8), 1.5, Vec2::new(0.0, -0.2), p.primary);
            b.add_tapered_box(Vec3::new(0.0, 2.1, 0.4), Vec2::new(2.0, 2.0), Vec2::new(1.5, 1.2), 0.75, Vec2::new(0.0, -0.2), p.secondary);
            b.add_box(Vec3::new(0.0, 2.45, 1.25), Vec3::new(1.5, 0.4, 0.3), p.glow);
            // Sensor mast + curved dish + whip antenna.
            b.add_cylinder(Vec3::new(0.0, 2.2, -1.0), 0.3, 0.22, 2.8, 6, p.steel);
            b.add_parabolic_dish(Vec3::new(0.0, 5.2, -1.0), 1.6, 0.55, -0.25, p.secondary, p.trim);
            b.add_tube(Vec3::new(-1.0, 2.2, -1.8), Vec3::new(-1.2, 5.4, -2.3), 0.08, 0.04, 5, p.steel);
        }
        UnitKind::Engineer => {
            // Industrial tracked engineering vehicle with twin crane booms & bright nano-lathe core.
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 1.75, 0.0, 0.0), Vec2::new(0.9, 4.2), Vec2::new(0.9, 4.9), 1.25, Vec2::ZERO, p.dark);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.7, -0.2), Vec2::new(3.0, 4.2), Vec2::new(2.6, 3.2), 1.8, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 2.4, -0.5), Vec2::new(2.2, 2.2), Vec2::new(1.7, 1.5), 1.1, Vec2::ZERO, p.secondary);
            // Twin articulated crane arms + glowing nano-emitter tip!
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.1, 2.2, 1.2), Vec3::new(side * 0.9, 2.9, 3.0), 0.25, 0.20, 6, p.steel);
            }
            b.add_box(Vec3::new(0.0, 2.9, 3.1), Vec3::new(1.5, 0.7, 0.7), p.dark);
            b.add_box(Vec3::new(0.0, 2.9, 3.45), Vec3::new(0.9, 0.5, 0.4), p.glow);
            // Rear golden power pack.
            b.add_box(Vec3::new(0.0, 2.0, -2.2), Vec3::new(1.8, 0.9, 0.7), amber_glow);
        }
        UnitKind::LandFactory => {
            // Iconic massive UEF open-bay Land Factory gantry with ribbed buttresses & caution deck!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(30.0, 30.0), Vec2::new(28.0, 28.0), 2.0, Vec2::ZERO, concrete);
            // Recessed metallic roll-off deck + yellow caution hazard strips!
            b.add_box(Vec3::new(0.0, 2.15, 0.5), Vec3::new(16.0, 0.3, 25.0), p.dark);
            for z in [-8.0f32, -2.0, 4.0, 10.0] {
                b.add_box(Vec3::new(-7.4, 2.32, z), Vec3::new(1.0, 0.15, 3.2), hazard);
                b.add_box(Vec3::new(7.4, 2.32, z), Vec3::new(1.0, 0.15, 3.2), hazard);
            }
            // Left & Right heavy armored gantry walls with sloped exterior buttresses!
            for side in [-1.0f32, 1.0] {
                let x = side * 11.4;
                b.add_tapered_box(Vec3::new(x, 2.0, 0.0), Vec2::new(5.6, 25.0), Vec2::new(4.2, 23.0), 10.2, Vec2::ZERO, p.primary);
                for z in [-8.5f32, 0.0, 8.5] {
                    b.add_tapered_box(Vec3::new(x + side * 2.6, 2.0, z), Vec2::new(2.2, 3.4), Vec2::new(0.8, 2.4), 8.2, Vec2::new(-side * 0.5, 0.0), p.trim);
                }
                // Glowing neon faction roof strip.
                b.add_box(Vec3::new(x, 12.4, 0.0), Vec3::new(1.1, 0.55, 21.0), p.glow);
            }
            // Rear armored fabrication core + glowing build projector bay.
            b.add_tapered_box(Vec3::new(0.0, 2.0, -11.0), Vec2::new(19.0, 5.8), Vec2::new(17.0, 4.4), 9.4, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 7.2, -8.4), Vec3::new(11.0, 2.2, 0.8), p.glow);
            // Twin overhead traveling gantry crane bridges + hanging nano-lathe emitters + bay floodlights!
            for z in [-4.5f32, 5.2] {
                b.add_tapered_box(Vec3::new(0.0, 11.4, z), Vec2::new(27.0, 3.6), Vec2::new(25.0, 2.8), 2.4, Vec2::ZERO, p.secondary);
                b.add_cylinder(Vec3::new(-4.5, 9.6, z), 0.7, 1.1, 1.9, 6, p.steel);
                b.add_cylinder(Vec3::new(4.5, 9.6, z), 0.7, 1.1, 1.9, 6, p.steel);
                b.add_box(Vec3::new(-4.5, 9.5, z), Vec3::new(0.9, 0.35, 0.9), p.glow);
                b.add_box(Vec3::new(4.5, 9.5, z), Vec3::new(0.9, 0.35, 0.9), p.glow);
            }
            // Diagonal structural cross-bracing between overhead gantry bridges.
            b.add_tube(Vec3::new(-8.2, 12.6, -4.5), Vec3::new(8.2, 12.6, 5.2), 0.42, 0.42, 6, p.trim);
            b.add_tube(Vec3::new(8.2, 12.6, -4.5), Vec3::new(-8.2, 12.6, 5.2), 0.42, 0.42, 6, p.trim);
            // Rooftop comms tower.
            b.add_cylinder(Vec3::new(-11.4, 12.2, -9.5), 1.4, 0.8, 5.5, 6, p.steel);
            b.add_box(Vec3::new(-11.4, 17.8, -9.5), Vec3::new(0.8, 0.8, 0.8), p.glow);
        }
        UnitKind::MassExtractor => {
            // Stepped octagonal armored extractor base + 4 diagonal hydraulic legs + glowing emerald core.
            b.add_cylinder(Vec3::ZERO, 7.8, 6.8, 2.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.2, 0.0), 5.2, 4.2, 3.4, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 5.6, 0.0), 3.0, 2.4, 3.0, 8, p.dark);
            b.add_cylinder(Vec3::new(0.0, 6.2, 0.0), 3.3, 3.3, 1.4, 8, emerald_glow);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let outer = Vec3::new(ang.cos() * 6.5, 1.8, ang.sin() * 6.5);
                let inner = Vec3::new(ang.cos() * 2.4, 9.6, ang.sin() * 2.4);
                b.add_tube(outer, inner, 0.65, 0.5, 6, p.trim);
            }
        }
        UnitKind::PowerGenerator => {
            // Heavy industrial twin-turbine UEF power plant with glowing amber plasma rings.
            b.add_tapered_box(Vec3::ZERO, Vec2::new(13.6, 13.6), Vec2::new(12.6, 12.6), 1.8, Vec2::ZERO, concrete);
            for side in [-1.0f32, 1.0] {
                let x = side * 3.4;
                b.add_tapered_box(Vec3::new(x, 1.8, 0.0), Vec2::new(4.4, 10.2), Vec2::new(3.8, 9.2), 5.6, Vec2::ZERO, p.primary);
                // Cooling fins.
                for z in [-3.2f32, 0.0, 3.2] {
                    b.add_box(Vec3::new(x + side * 2.1, 4.8, z), Vec3::new(0.7, 4.2, 1.2), p.trim);
                }
            }
            // Central glowing reactor turbine drum.
            b.add_cylinder(Vec3::new(0.0, 1.8, 0.0), 2.8, 2.8, 6.4, 10, p.dark);
            b.add_cylinder(Vec3::new(0.0, 3.0, 0.0), 3.05, 3.05, 1.2, 10, amber_glow);
            b.add_cylinder(Vec3::new(0.0, 5.4, 0.0), 3.05, 3.05, 1.2, 10, amber_glow);
            b.add_box(Vec3::new(0.0, 8.2, 0.0), Vec3::new(11.4, 1.1, 2.6), p.steel);
        }
        UnitKind::HydroPlant => {
            // Massive geothermal refinery with 3 tapered smokestacks, coolant pipes & golden core.
            b.add_cylinder(Vec3::ZERO, 12.8, 11.8, 2.4, 8, concrete);
            b.add_tapered_box(Vec3::new(0.0, 2.4, 0.0), Vec2::new(16.0, 13.0), Vec2::new(14.0, 11.0), 5.4, Vec2::ZERO, p.primary);
            for (sx, sz, h) in [(-5.4, -4.4, 12.0), (5.4, -4.4, 12.0), (0.0, 5.2, 14.0)] {
                b.add_cylinder(Vec3::new(sx, 2.4, sz), 2.6, 1.8, h, 8, p.steel);
                b.add_cylinder(Vec3::new(sx, 2.4 + h, sz), 2.0, 2.0, 0.9, 8, p.dark);
            }
            b.add_cylinder(Vec3::new(0.0, 7.6, 0.0), 4.2, 3.6, 2.6, 8, amber_glow);
            b.add_tube(Vec3::new(-6.0, 6.2, 0.0), Vec3::new(6.0, 6.2, 0.0), 0.9, 0.9, 6, p.trim);
        }
        UnitKind::MassStorage => {
            b.add_tapered_box(Vec3::ZERO, Vec2::new(12.8, 12.8), Vec2::new(11.8, 11.8), 1.8, Vec2::ZERO, concrete);
            b.add_cylinder(Vec3::new(0.0, 1.8, 0.0), 5.4, 4.8, 7.4, 12, p.primary);
            b.add_cylinder(Vec3::new(0.0, 3.6, 0.0), 5.6, 5.6, 1.2, 12, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 6.2, 0.0), 5.4, 5.4, 1.2, 12, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 9.2, 0.0), 3.4, 2.8, 1.2, 8, p.steel);
        }
        UnitKind::EnergyStorage => {
            b.add_tapered_box(Vec3::ZERO, Vec2::new(12.8, 12.8), Vec2::new(11.8, 11.8), 1.8, Vec2::ZERO, concrete);
            for (ox, oz) in [(-2.9, -2.9), (2.9, -2.9), (-2.9, 2.9), (2.9, 2.9)] {
                b.add_cylinder(Vec3::new(ox, 1.8, oz), 2.2, 2.0, 7.2, 8, p.primary);
                b.add_cylinder(Vec3::new(ox, 4.4, oz), 2.38, 2.38, 1.8, 8, amber_glow);
                b.add_cylinder(Vec3::new(ox, 9.0, oz), 1.4, 1.1, 0.8, 8, p.steel);
            }
        }
        UnitKind::PointDefense => {
            // Sloped octagonal reinforced bunker pedestal (heavy twin-barrel turret mounts on top!).
            b.add_cylinder(Vec3::ZERO, 6.8, 5.8, 2.4, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.4, 0.0), 5.0, 3.8, 4.2, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 5.8, 0.0), 4.1, 3.9, 0.8, 8, p.dark);
        }
        UnitKind::Radar => {
            // Reinforced base + 4-leg tapered steel lattice tower (curved dish spins smoothly on top!).
            b.add_cylinder(Vec3::ZERO, 6.4, 5.0, 2.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.2, 0.0), 3.4, 2.4, 3.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let bot = Vec3::new(ang.cos() * 3.0, 4.8, ang.sin() * 3.0);
                let top = Vec3::new(ang.cos() * 1.0, 18.4, ang.sin() * 1.0);
                b.add_tube(bot, top, 0.42, 0.28, 6, p.steel);
            }
            b.add_cylinder(Vec3::new(0.0, 17.6, 0.0), 1.8, 1.6, 1.2, 8, p.dark);
        }
        UnitKind::Wall => {
            // Heavy beveled armored dragon's-teeth fortification block.
            b.add_tapered_box(Vec3::ZERO, Vec2::new(8.0, 8.0), Vec2::new(7.4, 7.4), 2.2, Vec2::ZERO, concrete);
            b.add_tapered_box(Vec3::new(0.0, 2.2, 0.0), Vec2::new(6.8, 6.8), Vec2::new(4.2, 4.2), 3.8, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 6.1, 0.0), Vec3::new(3.2, 0.45, 3.2), p.primary);
        }
        UnitKind::MobileAa => {
            // Archer T1 Mobile Anti-Air tracked hull with elevated armor deck & headlights.
            for side in [-1.0f32, 1.0] {
                let x = side * 2.35;
                b.add_tapered_box(Vec3::new(x, 0.0, 0.0), Vec2::new(1.3, 6.2), Vec2::new(1.3, 7.2), 1.0, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(x, 1.0, 0.0), Vec2::new(1.3, 7.2), Vec2::new(1.1, 6.2), 0.85, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(x + side * 0.22, 1.45, 0.0), Vec3::new(0.4, 0.75, 6.0), p.trim);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.8, 0.0), Vec2::new(3.8, 6.4), Vec2::new(3.4, 5.2), 1.9, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(-1.3, 1.9, 3.1), Vec3::new(0.45, 0.35, 0.3), p.glow);
            b.add_box(Vec3::new(1.3, 1.9, 3.1), Vec3::new(0.45, 0.35, 0.3), p.glow);
        }
        UnitKind::AaTurret => {
            // Armored octagonal UEF AA Flak pedestal bunker with radar collar.
            b.add_cylinder(Vec3::ZERO, 6.6, 5.6, 2.4, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.4, 0.0), 4.6, 3.4, 4.4, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 6.0, 0.0), 3.8, 3.6, 0.8, 8, p.trim);
        }
        UnitKind::AirFactory => {
            // Iconic wide UEF Air Factory runway deck, glowing guide beacons, rear hangar & ATC tower!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(34.0, 34.0), Vec2::new(32.0, 32.0), 2.0, Vec2::ZERO, concrete);
            // Wide launch tarmac deck + runway yellow chevrons + glowing landing beacons!
            b.add_box(Vec3::new(0.0, 2.15, 2.5), Vec3::new(22.0, 0.3, 25.0), p.dark);
            for z in [-4.0f32, 2.5, 9.0] {
                b.add_box(Vec3::new(0.0, 2.34, z), Vec3::new(5.5, 0.14, 1.4), hazard);
                b.add_box(Vec3::new(-9.6, 2.45, z), Vec3::new(1.1, 0.35, 2.2), p.glow);
                b.add_box(Vec3::new(9.6, 2.45, z), Vec3::new(1.1, 0.35, 2.2), p.glow);
            }
            // Curved-look armored rear aircraft assembly hangar + side blast shields!
            b.add_tapered_box(Vec3::new(0.0, 2.0, -10.5), Vec2::new(26.0, 9.0), Vec2::new(22.0, 6.5), 10.5, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 8.0, -6.2), Vec3::new(15.0, 2.2, 0.9), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 13.5, 2.0, 1.0), Vec2::new(4.2, 20.0), Vec2::new(2.8, 17.0), 6.2, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(side * 13.5, 8.3, 1.0), Vec3::new(0.9, 0.5, 15.0), p.glow);
            }
            // Air Traffic Control tower with glowing radar deck!
            b.add_tapered_box(Vec3::new(12.2, 8.0, -9.5), Vec2::new(5.2, 5.2), Vec2::new(4.0, 4.0), 7.8, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(12.2, 14.2, -7.6), Vec3::new(3.4, 1.4, 0.7), p.glow);
        }
        UnitKind::AirScout => {
            // Hummingbird T1 Air Scout: sleek needle fuselage, swept forward recon wings & bright sensor pod!
            b.add_tapered_box(Vec3::new(0.0, -0.5, 0.2), Vec2::new(1.5, 7.2), Vec2::new(1.0, 5.6), 1.1, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 0.2, 2.4), Vec3::new(1.0, 0.55, 1.8), p.glow);
            // Swept thin recon wings + twin wingtip sensor booms.
            b.add_rotated_box(Vec3::new(-3.2, 0.0, -0.4), Vec3::new(6.2, 0.28, 1.7), Quat::from_rotation_y(0.32), p.secondary);
            b.add_rotated_box(Vec3::new(3.2, 0.0, -0.4), Vec3::new(6.2, 0.28, 1.7), Quat::from_rotation_y(-0.32), p.secondary);
            b.add_box(Vec3::new(-5.8, 0.1, -0.9), Vec3::new(0.45, 0.45, 2.6), p.trim);
            b.add_box(Vec3::new(5.8, 0.1, -0.9), Vec3::new(0.45, 0.45, 2.6), p.trim);
            // Rear blue jet afterburner exhaust!
            b.add_cylinder(Vec3::new(0.0, -0.4, -3.6), 0.55, 0.42, 0.9, 8, p.glow);
        }
        UnitKind::Interceptor => {
            // Conservator T1 Interceptor: aggressive UEF delta-wing air-superiority fighter with twin engines!
            b.add_tapered_box(Vec3::new(0.0, -0.7, 0.4), Vec2::new(2.2, 9.2), Vec2::new(1.5, 6.8), 1.5, Vec2::ZERO, p.primary);
            // Glowing cockpit canopy!
            b.add_tapered_box(Vec3::new(0.0, 0.65, 1.8), Vec2::new(1.2, 2.8), Vec2::new(0.7, 1.6), 0.75, Vec2::ZERO, p.glow);
            // Swept heavy delta wings + forward canards + dual angled tail fins!
            b.add_rotated_box(Vec3::new(-3.8, -0.1, -0.6), Vec3::new(6.8, 0.36, 3.0), Quat::from_rotation_y(-0.38), p.secondary);
            b.add_rotated_box(Vec3::new(3.8, -0.1, -0.6), Vec3::new(6.8, 0.36, 3.0), Quat::from_rotation_y(0.38), p.secondary);
            b.add_rotated_box(Vec3::new(-1.5, 0.9, -3.2), Vec3::new(0.32, 2.2, 2.0), Quat::from_rotation_z(0.26), p.trim);
            b.add_rotated_box(Vec3::new(1.5, 0.9, -3.2), Vec3::new(0.32, 2.2, 2.0), Quat::from_rotation_z(-0.26), p.trim);
            // Wingtip twin AA autocannons + blazing twin jet afterburners!
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 4.8, -0.3, -0.2), Vec3::new(side * 4.8, -0.3, 3.4), 0.22, 0.18, 6, p.barrel);
                b.add_box(Vec3::new(side * 0.9, -0.2, -4.4), Vec3::new(0.75, 0.65, 0.8), p.glow);
            }
        }
        UnitKind::Bomber => {
            // Scorcher T1 Attack Bomber: heavy broad-winged twin-jet strike bomber with underwing bomb pods!
            b.add_tapered_box(Vec3::new(0.0, -0.9, 0.2), Vec2::new(3.4, 10.6), Vec2::new(2.5, 8.2), 2.1, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 1.0, 2.6), Vec2::new(2.2, 3.0), Vec2::new(1.5, 1.8), 0.9, Vec2::ZERO, p.glow);
            // Broad heavy armored bomber wings + dual engine nacelles + twin orange-glow afterburners!
            b.add_rotated_box(Vec3::new(-5.4, 0.0, -0.3), Vec3::new(9.2, 0.55, 3.8), Quat::from_rotation_y(-0.22), p.secondary);
            b.add_rotated_box(Vec3::new(5.4, 0.0, -0.3), Vec3::new(9.2, 0.55, 3.8), Quat::from_rotation_y(0.22), p.secondary);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 3.2, -0.7, -0.8), Vec2::new(1.7, 5.2), Vec2::new(1.4, 4.4), 1.5, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(side * 3.2, 0.0, -3.5), Vec3::new(1.1, 0.9, 0.8), amber_glow);
                // Underwing incendiary bomb pods!
                b.add_tube(Vec3::new(side * 5.8, -0.65, -1.2), Vec3::new(side * 5.8, -0.65, 1.4), 0.45, 0.42, 6, hazard);
                // Twin vertical tail stabilizers.
                b.add_box(Vec3::new(side * 2.2, 1.3, -4.0), Vec3::new(0.38, 2.4, 2.2), p.trim);
            }
            b.add_box(Vec3::new(0.0, 1.9, -4.0), Vec3::new(4.8, 0.32, 1.8), p.secondary);
        }
        UnitKind::AirTransport => {
            // C-6 Courier T1 Light Air Transport: heavy armored UEF VTOL dropship with 4 ducted thrusters & cargo clamps!
            // Long armored spine fuselage + forward cockpit canopy!
            b.add_tapered_box(
                Vec3::new(0.0, 0.2, 0.2),
                Vec2::new(4.0, 13.8),
                Vec2::new(3.2, 11.4),
                2.4,
                Vec2::ZERO,
                p.primary,
            );
            b.add_tapered_box(
                Vec3::new(0.0, 1.2, 5.6),
                Vec2::new(2.8, 2.8),
                Vec2::new(1.8, 1.8),
                1.2,
                Vec2::ZERO,
                p.glow,
            );
            // Underbelly cargo grapple bay with hazard stripes!
            b.add_box(Vec3::new(0.0, -0.5, -0.4), Vec3::new(3.4, 0.9, 9.2), p.dark);
            for z in [-3.4f32, -0.4, 2.6] {
                b.add_box(Vec3::new(0.0, -0.95, z), Vec3::new(3.6, 0.25, 0.9), hazard);
            }
            // Twin armored outrigger booms + 4 glowing cyan VTOL ducted lift thrusters!
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 4.4, 1.4, 2.2), Vec3::new(4.8, 0.65, 2.0), p.secondary);
                b.add_box(Vec3::new(side * 4.4, 1.4, -3.4), Vec3::new(4.8, 0.65, 2.0), p.secondary);
                for z in [2.2f32, -3.4] {
                    b.add_cylinder(Vec3::new(side * 6.4, 0.3, z), 2.1, 1.9, 1.9, 10, p.steel);
                    b.add_cylinder(Vec3::new(side * 6.4, 0.1, z), 1.4, 1.4, 0.45, 8, p.glow);
                }
                // Rear twin tail fins!
                b.add_box(Vec3::new(side * 2.1, 2.3, -5.8), Vec3::new(0.45, 2.5, 2.6), p.trim);
            }
            // Chin defensive light plasma cannon.
            b.add_tube(Vec3::new(0.0, -0.3, 5.2), Vec3::new(0.0, -0.5, 7.6), 0.28, 0.22, 6, p.barrel);
        }
        UnitKind::NavalFactory => {
            // Massive UEF floating drydock shipyard: twin floating pontoons, open water slipway & gantry arches!
            for side in [-1.0f32, 1.0] {
                // Heavy armored floating pontoon piers flanking the open slipway.
                b.add_tapered_box(
                    Vec3::new(side * 12.8, -1.2, 0.0),
                    Vec2::new(7.4, 34.0),
                    Vec2::new(6.2, 31.0),
                    5.4,
                    Vec2::ZERO,
                    p.primary,
                );
                b.add_box(Vec3::new(side * 12.8, 4.4, 0.0), Vec3::new(4.6, 0.5, 28.0), p.dark);
                // Glowing blue/team slipway guide beacons lining the inner dock walls.
                for z in [-9.0f32, 0.0, 9.0] {
                    b.add_box(Vec3::new(side * 9.5, 2.8, z), Vec3::new(0.8, 1.1, 2.8), p.glow);
                    b.add_box(Vec3::new(side * 12.8, 4.75, z), Vec3::new(3.2, 0.25, 1.2), hazard);
                }
            }
            // Rear submerged drydock keel crossbeam + naval command bridge!
            b.add_tapered_box(
                Vec3::new(0.0, -1.0, -14.2),
                Vec2::new(32.0, 7.0),
                Vec2::new(28.0, 5.5),
                6.2,
                Vec2::ZERO,
                p.secondary,
            );
            b.add_tapered_box(
                Vec3::new(0.0, 5.2, -14.0),
                Vec2::new(14.0, 4.6),
                Vec2::new(11.0, 3.6),
                5.0,
                Vec2::ZERO,
                p.steel,
            );
            b.add_box(Vec3::new(0.0, 8.6, -12.0), Vec3::new(8.2, 1.3, 0.7), p.glow);
            // Twin towering overhead shipyard gantry crane arches spanning the slipway!
            for z in [-5.5f32, 6.5] {
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(
                        Vec3::new(side * 12.5, 4.2, z),
                        Vec2::new(2.8, 3.0),
                        Vec2::new(2.2, 2.4),
                        9.6,
                        Vec2::ZERO,
                        p.secondary,
                    );
                }
                b.add_box(Vec3::new(0.0, 14.0, z), Vec3::new(27.5, 1.9, 2.2), p.trim);
                b.add_box(Vec3::new(0.0, 13.0, z), Vec3::new(16.0, 0.45, 0.9), p.glow);
            }
        }
        UnitKind::Frigate => {
            // Thunderhead Class T1 Frigate: sleek angular UEF warship hull, stepped bridge, mast & AA mount!
            // Lower armored waterline hull + pointed forward bow prow!
            b.add_tapered_box(
                Vec3::new(0.0, -1.2, -0.8),
                Vec2::new(6.8, 17.5),
                Vec2::new(6.0, 16.0),
                3.2,
                Vec2::ZERO,
                p.dark,
            );
            b.add_tapered_box(
                Vec3::new(0.0, -1.0, 9.8),
                Vec2::new(5.6, 5.6),
                Vec2::new(1.4, 4.2),
                3.4,
                Vec2::new(0.0, 1.4),
                p.primary,
            );
            // Upper main armored deck + side gunwales.
            b.add_tapered_box(
                Vec3::new(0.0, 2.0, -0.4),
                Vec2::new(5.8, 16.2),
                Vec2::new(5.2, 15.0),
                1.2,
                Vec2::ZERO,
                p.primary,
            );
            // Stepped naval bridge superstructure + glowing cyan bridge windows!
            b.add_tapered_box(
                Vec3::new(0.0, 3.2, -2.2),
                Vec2::new(4.4, 7.6),
                Vec2::new(3.5, 5.8),
                3.2,
                Vec2::ZERO,
                p.secondary,
            );
            b.add_box(Vec3::new(0.0, 5.2, 0.8), Vec3::new(3.2, 0.85, 0.6), p.glow);
            // Radar mast spire & communications crossbar!
            b.add_cylinder(Vec3::new(0.0, 6.4, -2.6), 0.55, 0.28, 3.8, 6, p.steel);
            b.add_box(Vec3::new(0.0, 9.2, -2.6), Vec3::new(3.2, 0.35, 0.45), p.trim);
            b.add_box(Vec3::new(0.0, 10.3, -2.6), Vec3::new(0.65, 0.65, 0.65), p.glow);
            // Rear anti-air autocannon turret housing + glowing stern exhaust strip!
            b.add_tapered_box(
                Vec3::new(0.0, 3.2, -7.2),
                Vec2::new(2.4, 2.6),
                Vec2::new(1.9, 2.0),
                1.4,
                Vec2::ZERO,
                p.trim,
            );
            b.add_tube(Vec3::new(-0.5, 4.3, -7.2), Vec3::new(-0.5, 5.9, -9.2), 0.22, 0.16, 6, p.barrel);
            b.add_tube(Vec3::new(0.5, 4.3, -7.2), Vec3::new(0.5, 5.9, -9.2), 0.22, 0.16, 6, p.barrel);
            b.add_box(Vec3::new(0.0, 1.8, -9.6), Vec3::new(3.4, 0.7, 0.5), p.glow);
        }
        UnitKind::Submarine => {
            // Tigershark T1 Attack Submarine: sleek dark hydrodynamic hull, conning sail & twin prop shrouds!
            b.add_tapered_box(
                Vec3::new(0.0, -0.8, 0.0),
                Vec2::new(4.2, 13.5),
                Vec2::new(3.2, 11.2),
                2.5,
                Vec2::ZERO,
                p.dark,
            );
            // Tapered torpedo nose cone + glowing cyan sonar array strip!
            b.add_tapered_box(
                Vec3::new(0.0, -0.5, 7.6),
                Vec2::new(3.4, 3.6),
                Vec2::new(1.2, 2.2),
                2.0,
                Vec2::new(0.0, 0.8),
                p.primary,
            );
            b.add_box(Vec3::new(0.0, 0.6, 8.8), Vec3::new(1.3, 0.45, 0.6), p.glow);
            // Conning tower sail + periscope + glowing dive beacon!
            b.add_tapered_box(
                Vec3::new(0.0, 1.6, 0.8),
                Vec2::new(1.8, 4.4),
                Vec2::new(1.2, 3.2),
                2.6,
                Vec2::ZERO,
                p.secondary,
            );
            b.add_box(Vec3::new(0.0, 3.6, 2.2), Vec3::new(0.95, 0.45, 0.7), p.glow);
            b.add_cylinder(Vec3::new(0.0, 4.1, 0.6), 0.22, 0.16, 1.8, 6, p.steel);
            // Forward hydroplanes & stern vertical rudder + twin prop pods.
            b.add_box(Vec3::new(0.0, 0.6, 4.2), Vec3::new(7.2, 0.35, 1.5), p.trim);
            b.add_box(Vec3::new(0.0, 1.2, -6.2), Vec3::new(0.38, 2.8, 2.0), p.trim);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.4, 0.3, -5.2), Vec3::new(side * 1.4, 0.3, -7.2), 0.62, 0.52, 8, p.steel);
            }
        }
        UnitKind::Sonar => {
            // T1 Sonar System: floating triple-pontoon hydro-buoy platform & underwater acoustic transducer spire!
            b.add_cylinder(Vec3::new(0.0, -1.4, 0.0), 4.6, 3.8, 2.6, 8, p.dark);
            for k in 0..3 {
                let ang = k as f32 * (std::f32::consts::TAU / 3.0);
                let px = ang.cos() * 5.2;
                let pz = ang.sin() * 5.2;
                b.add_cylinder(Vec3::new(px, -1.0, pz), 1.9, 1.4, 2.2, 8, p.primary);
                b.add_tube(Vec3::new(0.0, 0.6, 0.0), Vec3::new(px, 0.6, pz), 0.55, 0.45, 6, p.steel);
            }
            b.add_cylinder(Vec3::new(0.0, 1.2, 0.0), 2.2, 1.4, 6.2, 8, p.secondary);
            b.add_cylinder(Vec3::new(0.0, 7.4, 0.0), 1.6, 0.5, 2.4, 8, p.glow);
        }
        UnitKind::TorpedoLauncher => {
            // T1 Torpedo Launcher: floating octagonal armored coastal defense pontoon + blast ring!
            b.add_cylinder(Vec3::new(0.0, -1.4, 0.0), 6.8, 5.8, 2.8, 8, p.dark);
            b.add_cylinder(Vec3::new(0.0, 1.4, 0.0), 5.6, 4.6, 2.0, 8, p.primary);
            for k in 0..4 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_2 + 0.785;
                b.add_box(
                    Vec3::new(ang.cos() * 5.0, 1.8, ang.sin() * 5.0),
                    Vec3::new(1.8, 1.2, 1.8),
                    p.trim,
                );
            }
            b.add_cylinder(Vec3::new(0.0, 3.4, 0.0), 3.6, 3.2, 1.0, 8, p.steel);
        }
        // ==================== UEF TIER 2 UNITS & STRUCTURES ====================
        UnitKind::T2Engineer => {
            // Heavy armored 4-tread UEF T2 Field Engineer with dual elevated nano-cranes & gold stripe!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 2.35, 0.0, 0.0), Vec2::new(1.25, 5.8), Vec2::new(1.25, 6.6), 1.55, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(side * 2.55, 1.25, 0.0), Vec3::new(0.4, 0.65, 5.4), hazard);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.9, -0.2), Vec2::new(4.0, 5.6), Vec2::new(3.5, 4.4), 2.3, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 3.1, -0.6), Vec2::new(3.0, 3.0), Vec2::new(2.3, 2.2), 1.4, Vec2::ZERO, p.secondary);
            // Twin heavy hydraulic nano-lathe crane booms + glowing plasma emitter bridge!
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.45, 2.9, 1.6), Vec3::new(side * 1.15, 3.9, 4.2), 0.34, 0.26, 6, p.steel);
            }
            b.add_box(Vec3::new(0.0, 3.9, 4.3), Vec3::new(2.2, 0.9, 0.9), p.dark);
            b.add_box(Vec3::new(0.0, 3.9, 4.75), Vec3::new(1.5, 0.65, 0.45), p.glow);
            // Twin rear fusion cells + whip comms antenna.
            b.add_box(Vec3::new(0.0, 2.8, -2.9), Vec3::new(2.6, 1.3, 1.0), amber_glow);
            b.add_tube(Vec3::new(-1.3, 4.3, -1.5), Vec3::new(-1.5, 6.8, -2.0), 0.1, 0.05, 5, p.steel);
        }
        UnitKind::Pillar => {
            // Iconic UEF Pillar T2 Heavy Tank: broad twin-track armored hull, reactive side skirts & glowing grill!
            for side in [-1.0f32, 1.0] {
                let x = side * 3.55;
                b.add_tapered_box(Vec3::new(x, 0.0, 0.0), Vec2::new(2.0, 8.8), Vec2::new(2.0, 10.2), 1.45, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(x, 1.45, 0.0), Vec2::new(2.0, 10.2), Vec2::new(1.75, 8.8), 1.25, Vec2::ZERO, p.dark);
                // Heavy reactive armor side skirts + 5 steel roadwheels!
                b.add_box(Vec3::new(x + side * 0.35, 2.05, 0.0), Vec3::new(0.65, 1.3, 8.8), p.trim);
                b.add_box(Vec3::new(x + side * 0.68, 2.15, 1.8), Vec3::new(0.18, 0.55, 3.6), hazard);
                for rz in [-3.4f32, -1.7, 0.0, 1.7, 3.4] {
                    b.add_tube(
                        Vec3::new(x + side * 0.72, 0.85, rz),
                        Vec3::new(x + side * 1.05, 0.85, rz),
                        0.60,
                        0.55,
                        8,
                        p.steel,
                    );
                }
            }
            // Broad sloped heavy glacis hull + twin glowing sensor headlights + rear reactor deck!
            b.add_tapered_box(Vec3::new(0.0, 1.1, -0.2), Vec2::new(5.6, 8.8), Vec2::new(5.0, 7.0), 2.55, Vec2::new(0.0, -0.35), p.primary);
            b.add_rotated_box(Vec3::new(0.0, 2.2, 4.1), Vec3::new(5.2, 1.2, 2.6), Quat::from_rotation_x(0.40), p.secondary);
            b.add_box(Vec3::new(-2.1, 2.55, 4.6), Vec3::new(0.75, 0.45, 0.45), p.glow);
            b.add_box(Vec3::new(2.1, 2.55, 4.6), Vec3::new(0.75, 0.45, 0.45), p.glow);
            b.add_box(Vec3::new(0.0, 3.4, -3.0), Vec3::new(4.2, 0.55, 2.2), p.dark);
            b.add_box(Vec3::new(0.0, 2.2, -4.65), Vec3::new(3.0, 0.45, 0.35), amber_glow);
        }
        UnitKind::Mongoose => {
            // Heavy armored T2 Gatling Bot pelvis (articulated legs + gatling torso rotate separately!).
            b.add_tapered_box(Vec3::new(0.0, 4.1, 0.0), Vec2::new(3.8, 2.8), Vec2::new(3.1, 2.3), 1.3, Vec2::ZERO, p.dark);
            b.add_box(Vec3::new(0.0, 4.6, 1.3), Vec3::new(1.8, 0.6, 0.5), hazard);
        }
        UnitKind::Stinger => {
            // UEF Stinger T2 Heavy Gunship: armored helicopter/VTOL assault fuselage, stub weapon wings & twin turbofans!
            b.add_tapered_box(Vec3::new(0.0, -1.0, 0.6), Vec2::new(3.4, 12.2), Vec2::new(2.6, 9.8), 2.8, Vec2::ZERO, p.primary);
            // Forward armored gunship cockpit canopy + under-nose twin heavy autocannons!
            b.add_tapered_box(Vec3::new(0.0, 1.1, 4.4), Vec2::new(2.3, 3.8), Vec2::new(1.5, 2.2), 1.3, Vec2::ZERO, p.glow);
            for side in [-0.75f32, 0.75] {
                b.add_tube(Vec3::new(side, -0.7, 4.8), Vec3::new(side, -1.1, 8.2), 0.30, 0.24, 6, p.barrel);
            }
            // Heavy stub assault wings with twin ducted tilt-rotor VTOL engine pods + rocket pods!
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 4.4, 0.6, 0.2), Vec3::new(6.2, 0.85, 2.8), p.secondary);
                // Ducted VTOL turbine nacelles + glowing cyan thrust cores!
                b.add_cylinder(Vec3::new(side * 6.8, -0.2, 0.2), 2.2, 2.0, 2.1, 10, p.steel);
                b.add_cylinder(Vec3::new(side * 6.8, -0.4, 0.2), 1.45, 1.45, 0.55, 8, p.glow);
                // Underwing missile pods!
                b.add_box(Vec3::new(side * 4.2, -0.45, 0.8), Vec3::new(1.4, 1.1, 3.2), p.dark);
                b.add_box(Vec3::new(side * 4.2, -0.45, 2.45), Vec3::new(1.0, 0.75, 0.25), hazard);
            }
            // Twin armored tail boom + elevated horizontal stabilizer + amber jet exhaust!
            b.add_tapered_box(Vec3::new(0.0, 0.4, -6.6), Vec2::new(1.8, 5.2), Vec2::new(1.1, 4.2), 1.5, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 2.0, -8.4), Vec3::new(5.4, 0.4, 1.8), p.secondary);
            b.add_box(Vec3::new(0.0, 0.3, -9.2), Vec3::new(1.2, 0.9, 0.6), amber_glow);
        }
        UnitKind::Destroyer => {
            // Valiant Class UEF T2 Destroyer: imposing long armored warship, twin funnel bridge, rear turret & VLS deck!
            b.add_tapered_box(Vec3::new(0.0, -1.6, -1.2), Vec2::new(9.6, 28.0), Vec2::new(8.6, 25.5), 4.2, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, -1.4, 14.8), Vec2::new(8.2, 8.2), Vec2::new(2.0, 6.0), 4.4, Vec2::new(0.0, 2.2), p.primary);
            b.add_tapered_box(Vec3::new(0.0, 2.6, -0.6), Vec2::new(8.2, 25.5), Vec2::new(7.4, 23.5), 1.8, Vec2::ZERO, p.primary);
            // Multi-tier naval armored citadel superstructure + glowing cyan bridge windows!
            b.add_tapered_box(Vec3::new(0.0, 4.4, -2.5), Vec2::new(6.2, 11.8), Vec2::new(4.8, 9.0), 4.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 7.2, 2.2), Vec3::new(4.4, 1.1, 0.8), p.glow);
            // Tall naval phased-array radar tower + twin armored funnels!
            b.add_tapered_box(Vec3::new(0.0, 9.0, -1.8), Vec2::new(2.8, 2.8), Vec2::new(1.5, 1.5), 5.8, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(0.0, 13.4, -1.8), Vec3::new(5.0, 0.55, 0.75), p.trim);
            b.add_box(Vec3::new(0.0, 15.0, -1.8), Vec3::new(0.95, 0.95, 0.95), p.glow);
            // Secondary stern twin-barrel gun deck + torp tubes!
            b.add_tapered_box(Vec3::new(0.0, 4.4, -10.8), Vec2::new(4.0, 4.4), Vec2::new(3.1, 3.4), 2.1, Vec2::ZERO, p.trim);
            for side in [-0.9f32, 0.9] {
                b.add_tube(Vec3::new(side, 5.6, -10.8), Vec3::new(side, 6.2, -16.8), 0.42, 0.32, 8, p.barrel);
            }
            b.add_box(Vec3::new(0.0, 2.6, -15.2), Vec3::new(5.2, 0.9, 0.6), p.glow);
        }
        UnitKind::T2MassExtractor => {
            // Heavy armored T2 Mass Extractor derrick with reinforced buttresses & bright dual emerald plasma rings!
            b.add_cylinder(Vec3::ZERO, 9.4, 8.2, 2.8, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 6.8, 5.6, 4.6, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 7.4, 0.0), 4.4, 3.4, 4.2, 8, p.dark);
            b.add_cylinder(Vec3::new(0.0, 5.0, 0.0), 6.2, 6.2, 1.3, 8, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 8.6, 0.0), 4.6, 4.6, 1.5, 8, emerald_glow);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let outer = Vec3::new(ang.cos() * 8.2, 2.2, ang.sin() * 8.2);
                let inner = Vec3::new(ang.cos() * 3.0, 12.6, ang.sin() * 3.0);
                b.add_tube(outer, inner, 0.95, 0.72, 6, p.trim);
                b.add_box(Vec3::new(ang.cos() * 7.2, 3.2, ang.sin() * 7.2), Vec3::new(1.8, 2.4, 1.8), hazard);
            }
        }
        UnitKind::T2PowerGenerator => {
            // Massive UEF T2 Fusion Power Plant: 4 radial armored capacitor pylons + giant blazing amber/cyan fusion core!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(26.0, 26.0), Vec2::new(24.0, 24.0), 2.4, Vec2::ZERO, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.4, 0.0), 9.6, 8.6, 3.2, 12, p.dark);
            // Giant central glowing fusion containment vessel!
            b.add_cylinder(Vec3::new(0.0, 5.6, 0.0), 6.8, 5.8, 8.8, 12, p.primary);
            b.add_cylinder(Vec3::new(0.0, 7.4, 0.0), 7.2, 7.2, 1.8, 12, amber_glow);
            b.add_cylinder(Vec3::new(0.0, 10.6, 0.0), 6.9, 6.9, 1.8, 12, amber_glow);
            b.add_cylinder(Vec3::new(0.0, 14.4, 0.0), 5.2, 2.8, 2.6, 12, p.glow);
            // 4 massive armored corner turbine pylons braced into the fusion dome!
            for (sx, sz) in [(-1.0f32, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let px = sx * 9.0;
                let pz = sz * 9.0;
                b.add_tapered_box(Vec3::new(px, 2.4, pz), Vec2::new(6.2, 6.2), Vec2::new(4.6, 4.6), 10.4, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(px, 13.0, pz), Vec3::new(3.4, 0.9, 3.4), p.glow);
                b.add_tube(Vec3::new(px * 0.72, 10.6, pz * 0.72), Vec3::new(sx * 3.8, 13.4, sz * 3.8), 0.9, 0.75, 6, p.steel);
            }
        }
        UnitKind::ShieldGenerator => {
            // Iconic UEF SD-Pulse T2 Shield Generator: armored hexagonal bunker + tall emitter spire & glowing cyan coils!
            b.add_cylinder(Vec3::ZERO, 13.4, 12.0, 2.6, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.6, 0.0), 10.2, 8.4, 5.0, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 9.2;
                let z = ang.sin() * 9.2;
                b.add_tapered_box(Vec3::new(x, 2.6, z), Vec2::new(3.8, 3.8), Vec2::new(2.4, 2.4), 7.8, Vec2::ZERO, p.secondary);
                b.add_tube(Vec3::new(x, 9.8, z), Vec3::new(ang.cos() * 3.2, 16.2, ang.sin() * 3.2), 0.65, 0.45, 6, p.steel);
            }
            // Central projector column + stacked electric-cyan plasma capacitor rings!
            b.add_cylinder(Vec3::new(0.0, 7.6, 0.0), 4.6, 3.4, 9.2, 10, p.dark);
            b.add_cylinder(Vec3::new(0.0, 9.2, 0.0), 5.0, 5.0, 1.4, 10, p.glow);
            b.add_cylinder(Vec3::new(0.0, 12.6, 0.0), 4.4, 4.4, 1.4, 10, p.glow);
            b.add_cylinder(Vec3::new(0.0, 15.6, 0.0), 3.8, 3.8, 1.2, 10, p.glow);
        }
        UnitKind::T2PointDefense => {
            // Triad UEF T2 Heavy Point Defense: thick armored octagonal fortress pedestal with glowing capacitor collar!
            b.add_cylinder(Vec3::ZERO, 9.4, 8.2, 3.0, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.0, 0.0), 7.2, 5.6, 5.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2;
                b.add_tapered_box(
                    Vec3::new(ang.cos() * 6.8, 3.0, ang.sin() * 6.8),
                    Vec2::new(2.8, 2.8),
                    Vec2::new(1.8, 1.8),
                    4.4,
                    Vec2::ZERO,
                    p.trim,
                );
            }
            b.add_cylinder(Vec3::new(0.0, 7.4, 0.0), 5.8, 5.5, 1.0, 8, p.dark);
        }
        UnitKind::TacticalMissileLauncher => {
            // Aloha UEF T2 Tactical Missile Launcher: reinforced armored missile silo pad with hazard deck!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(20.0, 20.0), Vec2::new(18.2, 18.2), 2.6, Vec2::ZERO, concrete);
            b.add_tapered_box(Vec3::new(0.0, 2.6, 0.0), Vec2::new(15.6, 15.6), Vec2::new(13.6, 13.6), 4.0, Vec2::ZERO, p.primary);
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 6.6, 6.7, 0.0), Vec3::new(1.4, 0.35, 11.8), hazard);
            }
            b.add_cylinder(Vec3::new(0.0, 6.2, 0.0), 5.4, 5.0, 0.9, 10, p.dark);
        }
        UnitKind::T2LandFactory => {
            // Massive UEF T2 Land Factory HQ: reinforced wider gantry, dual armored overhead cranes, gold T2 stripes & HQ command tower!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(36.0, 36.0), Vec2::new(34.0, 34.0), 2.4, Vec2::ZERO, concrete);
            b.add_box(Vec3::new(0.0, 2.55, 0.5), Vec3::new(19.0, 0.35, 30.0), p.dark);
            for z in [-10.0f32, -3.5, 3.0, 9.5] {
                b.add_box(Vec3::new(-8.8, 2.75, z), Vec3::new(1.2, 0.18, 3.6), hazard);
                b.add_box(Vec3::new(8.8, 2.75, z), Vec3::new(1.2, 0.18, 3.6), hazard);
            }
            for side in [-1.0f32, 1.0] {
                let x = side * 13.4;
                b.add_tapered_box(Vec3::new(x, 2.4, 0.0), Vec2::new(6.8, 30.0), Vec2::new(5.0, 27.5), 12.6, Vec2::ZERO, p.primary);
                for z in [-10.0f32, 0.0, 10.0] {
                    b.add_tapered_box(Vec3::new(x + side * 3.1, 2.4, z), Vec2::new(2.8, 4.0), Vec2::new(1.1, 2.8), 10.4, Vec2::new(-side * 0.6, 0.0), p.trim);
                }
                b.add_box(Vec3::new(x, 15.2, 0.0), Vec3::new(1.5, 0.7, 25.0), p.glow);
                b.add_box(Vec3::new(x + side * 2.4, 13.6, 0.0), Vec3::new(0.5, 1.2, 22.0), hazard);
            }
            b.add_tapered_box(Vec3::new(0.0, 2.4, -13.2), Vec2::new(23.0, 7.0), Vec2::new(20.0, 5.4), 11.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 8.8, -9.8), Vec3::new(14.0, 2.8, 0.9), p.glow);
            for z in [-6.0f32, 0.8, 7.4] {
                b.add_tapered_box(Vec3::new(0.0, 14.0, z), Vec2::new(32.0, 3.6), Vec2::new(29.5, 2.8), 2.6, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(-5.2, 12.4, z), Vec3::new(1.2, 0.45, 1.2), p.glow);
                b.add_box(Vec3::new(5.2, 12.4, z), Vec3::new(1.2, 0.45, 1.2), p.glow);
            }
            // Prominent T2 HQ Command Bridge & Twin Comms Spire!
            b.add_tapered_box(Vec3::new(-12.5, 15.0, -11.5), Vec2::new(6.4, 6.4), Vec2::new(4.8, 4.8), 8.2, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(-12.5, 21.4, -9.0), Vec3::new(4.0, 1.4, 0.8), p.glow);
            b.add_cylinder(Vec3::new(12.5, 15.0, -11.5), 1.6, 0.8, 9.0, 8, p.steel);
            b.add_box(Vec3::new(12.5, 24.2, -11.5), Vec3::new(1.3, 1.3, 1.3), amber_glow);
        }
        UnitKind::T2AirFactory => {
            // Massive UEF T2 Air Factory HQ: extended carrier-grade runway deck, dual control towers & armored hangar!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(40.0, 40.0), Vec2::new(38.0, 38.0), 2.4, Vec2::ZERO, concrete);
            b.add_box(Vec3::new(0.0, 2.55, 2.8), Vec3::new(26.0, 0.35, 30.0), p.dark);
            for z in [-6.0f32, 1.5, 9.0, 15.0] {
                b.add_box(Vec3::new(0.0, 2.75, z), Vec3::new(7.2, 0.16, 1.6), hazard);
                b.add_box(Vec3::new(-11.4, 2.85, z), Vec3::new(1.3, 0.45, 2.6), p.glow);
                b.add_box(Vec3::new(11.4, 2.85, z), Vec3::new(1.3, 0.45, 2.6), p.glow);
            }
            b.add_tapered_box(Vec3::new(0.0, 2.4, -12.8), Vec2::new(31.0, 10.6), Vec2::new(26.5, 7.6), 13.0, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 9.8, -7.4), Vec3::new(18.5, 2.8, 1.0), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 15.8, 2.4, 1.0), Vec2::new(5.0, 24.0), Vec2::new(3.4, 20.5), 8.0, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(side * 15.8, 10.6, 1.0), Vec3::new(1.2, 0.6, 18.5), p.glow);
                b.add_tapered_box(Vec3::new(side * 14.2, 10.4, -11.5), Vec2::new(6.0, 6.0), Vec2::new(4.4, 4.4), 9.6, Vec2::ZERO, p.steel);
                b.add_box(Vec3::new(side * 14.2, 18.2, -9.2), Vec3::new(3.8, 1.6, 0.8), p.glow);
            }
        }
        UnitKind::T2NavalFactory => {
            // Massive UEF T2 Naval Shipyard HQ: triple gantry crane arches, wider battleship drydock & HQ bridge!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 15.2, -1.5, 0.0), Vec2::new(8.6, 40.0), Vec2::new(7.2, 36.5), 6.4, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(side * 15.2, 5.1, 0.0), Vec3::new(5.4, 0.6, 33.0), p.dark);
                for z in [-11.5f32, -3.5, 4.5, 12.5] {
                    b.add_box(Vec3::new(side * 11.2, 3.4, z), Vec3::new(0.95, 1.4, 3.2), p.glow);
                    b.add_box(Vec3::new(side * 15.2, 5.5, z), Vec3::new(3.8, 0.3, 1.4), hazard);
                }
            }
            b.add_tapered_box(Vec3::new(0.0, -1.2, -17.0), Vec2::new(38.0, 8.2), Vec2::new(34.0, 6.4), 7.6, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 6.4, -16.8), Vec2::new(18.0, 5.6), Vec2::new(14.0, 4.4), 7.4, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(0.0, 11.6, -14.4), Vec3::new(11.0, 1.7, 0.8), p.glow);
            for z in [-8.5f32, 0.5, 9.5] {
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 14.8, 5.0, z), Vec2::new(3.2, 3.4), Vec2::new(2.5, 2.7), 11.8, Vec2::ZERO, p.secondary);
                }
                b.add_box(Vec3::new(0.0, 17.0, z), Vec3::new(32.5, 2.3, 2.6), p.trim);
                b.add_box(Vec3::new(0.0, 15.8, z), Vec3::new(20.0, 0.55, 1.1), p.glow);
            }
        }
        UnitKind::TacticalMissileDefense => {
            // Buzzkill UEF T2 TMD: compact reinforced octagonal anti-missile laser pedestal!
            b.add_cylinder(Vec3::ZERO, 6.6, 5.6, 2.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.2, 0.0), 4.8, 3.8, 3.6, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                b.add_box(
                    Vec3::new(ang.cos() * 4.4, 3.8, ang.sin() * 4.4),
                    Vec3::new(1.5, 2.2, 1.5),
                    hazard,
                );
            }
            b.add_cylinder(Vec3::new(0.0, 5.8, 0.0), 3.6, 3.3, 0.8, 8, p.dark);
        }
        UnitKind::MobileShield => {
            // Parashield UEF T2 Mobile Shield Generator: armored tracked chassis + glowing cyan emitter cradle!
            for side in [-1.0f32, 1.0] {
                let x = side * 2.85;
                b.add_tapered_box(Vec3::new(x, 0.0, 0.0), Vec2::new(1.5, 7.2), Vec2::new(1.5, 8.2), 1.2, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(x, 1.2, 0.0), Vec2::new(1.5, 8.2), Vec2::new(1.3, 7.2), 0.95, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(x + side * 0.25, 1.65, 0.0), Vec3::new(0.45, 0.95, 7.0), p.trim);
            }
            b.add_tapered_box(Vec3::new(0.0, 0.9, 0.0), Vec2::new(4.6, 7.2), Vec2::new(4.0, 5.8), 2.2, Vec2::ZERO, p.primary);
            // Forward armored cab + cyan emitter power capacitors!
            b.add_tapered_box(Vec3::new(0.0, 2.9, 2.1), Vec2::new(3.2, 2.2), Vec2::new(2.4, 1.5), 1.1, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 3.55, 3.0), Vec3::new(2.0, 0.42, 0.3), p.glow);
            // Rear vertical shield projector column!
            b.add_cylinder(Vec3::new(0.0, 3.1, -0.8), 1.9, 1.5, 1.8, 10, p.dark);
            b.add_cylinder(Vec3::new(0.0, 3.8, -0.8), 2.1, 2.1, 0.7, 10, p.glow);
        }
        // ==================== UEF TIER 3 & T4 EXPERIMENTAL ====================
        UnitKind::T3Engineer => {
            // Heavy 6-wheel/track UEF T3 Command Engineer with elevated dual glowing nano-booms!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 2.9, 0.0, 0.0), Vec2::new(1.5, 7.0), Vec2::new(1.5, 8.0), 1.8, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(side * 3.1, 1.5, 0.0), Vec3::new(0.45, 0.75, 6.6), hazard);
            }
            b.add_tapered_box(Vec3::new(0.0, 1.0, -0.2), Vec2::new(4.8, 6.8), Vec2::new(4.2, 5.4), 2.8, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 3.7, -0.7), Vec2::new(3.6, 3.6), Vec2::new(2.8, 2.6), 1.7, Vec2::ZERO, p.secondary);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.8, 3.6, 2.0), Vec3::new(side * 1.4, 4.9, 5.2), 0.42, 0.32, 6, p.steel);
            }
            b.add_box(Vec3::new(0.0, 4.9, 5.3), Vec3::new(2.9, 1.1, 1.0), p.dark);
            b.add_box(Vec3::new(0.0, 4.9, 5.85), Vec3::new(2.0, 0.75, 0.45), p.glow);
            b.add_box(Vec3::new(0.0, 3.4, -3.5), Vec3::new(3.2, 1.6, 1.2), amber_glow);
        }
        UnitKind::Titan => {
            // T3 Titan Armored Assault Bot pelvis (legs & glowing shielded chest rotate separately!).
            b.add_tapered_box(Vec3::new(0.0, 5.0, 0.0), Vec2::new(4.6, 3.4), Vec2::new(3.8, 2.8), 1.5, Vec2::ZERO, p.dark);
            b.add_box(Vec3::new(0.0, 5.7, 1.6), Vec3::new(2.2, 0.7, 0.5), p.glow);
        }
        UnitKind::Percival => {
            // T3 Percival Heavy Siege Juggernaut armored hip pedestal!
            b.add_tapered_box(Vec3::new(0.0, 6.2, 0.0), Vec2::new(6.8, 5.0), Vec2::new(5.8, 4.2), 2.0, Vec2::ZERO, p.dark);
            b.add_box(Vec3::new(0.0, 7.1, 2.4), Vec3::new(3.2, 0.9, 0.6), hazard);
        }
        UnitKind::StrategicBomber => {
            // Ambassador T3 Strategic Bomber: massive swept flying-wing B-2/UEF heavy carpet bomber!
            b.add_tapered_box(Vec3::new(0.0, -1.2, 0.8), Vec2::new(5.6, 16.5), Vec2::new(4.0, 12.8), 3.0, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 1.4, 5.4), Vec2::new(3.4, 4.2), Vec2::new(2.2, 2.4), 1.2, Vec2::ZERO, p.glow);
            // Colossal wide swept armored wings + 4 blazing afterburner nacelles!
            b.add_rotated_box(Vec3::new(-9.5, 0.0, -0.8), Vec3::new(16.8, 0.85, 5.8), Quat::from_rotation_y(-0.30), p.secondary);
            b.add_rotated_box(Vec3::new(9.5, 0.0, -0.8), Vec3::new(16.8, 0.85, 5.8), Quat::from_rotation_y(0.30), p.secondary);
            for side in [-1.0f32, 1.0] {
                for off in [4.2f32, 8.6] {
                    b.add_tapered_box(Vec3::new(side * off, -0.9, -1.8), Vec2::new(2.1, 6.4), Vec2::new(1.7, 5.4), 1.8, Vec2::ZERO, p.dark);
                    b.add_box(Vec3::new(side * off, 0.0, -5.2), Vec3::new(1.4, 1.1, 0.9), amber_glow);
                }
                b.add_box(Vec3::new(side * 16.6, 0.6, -3.4), Vec3::new(0.55, 2.8, 3.6), p.trim);
            }
            b.add_box(Vec3::new(0.0, -1.35, -0.8), Vec3::new(4.2, 0.55, 8.0), hazard);
        }
        UnitKind::Battleship => {
            // Summit Class UEF T3 Battleship: colossal 46m armored dreadnought warship!
            b.add_tapered_box(Vec3::new(0.0, -2.2, -1.8), Vec2::new(14.5, 42.0), Vec2::new(13.0, 38.5), 5.6, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, -2.0, 22.0), Vec2::new(12.4, 11.6), Vec2::new(2.8, 8.4), 5.8, Vec2::new(0.0, 3.0), p.primary);
            b.add_tapered_box(Vec3::new(0.0, 3.4, -1.0), Vec2::new(12.6, 38.5), Vec2::new(11.4, 35.5), 2.6, Vec2::ZERO, p.primary);
            // Towering multi-deck armored citadel superstructure + glowing cyan fleet bridge!
            b.add_tapered_box(Vec3::new(0.0, 6.0, -3.5), Vec2::new(9.2, 16.5), Vec2::new(7.2, 12.6), 6.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 10.2, 3.0), Vec3::new(6.4, 1.5, 1.0), p.glow);
            b.add_tapered_box(Vec3::new(0.0, 12.2, -2.8), Vec2::new(4.6, 5.2), Vec2::new(2.4, 3.0), 7.8, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(0.0, 18.2, -2.8), Vec3::new(7.4, 0.7, 0.9), p.trim);
            b.add_box(Vec3::new(0.0, 20.4, -2.8), Vec3::new(1.4, 1.4, 1.4), p.glow);
            // Rear heavy triple-barrel stern turret!
            b.add_tapered_box(Vec3::new(0.0, 6.0, -15.5), Vec2::new(6.4, 6.8), Vec2::new(5.0, 5.2), 3.0, Vec2::ZERO, p.trim);
            for side in [-1.5f32, 0.0, 1.5] {
                b.add_tube(Vec3::new(side, 7.6, -15.5), Vec3::new(side, 8.6, -24.5), 0.56, 0.44, 8, p.barrel);
            }
            b.add_box(Vec3::new(0.0, 3.8, -22.5), Vec3::new(8.2, 1.2, 0.8), p.glow);
        }
        UnitKind::T3MassExtractor => {
            // Colossal armored T3 Mass Extractor fortress derrick with triple emerald plasma rings!
            b.add_cylinder(Vec3::ZERO, 11.4, 10.0, 3.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.2, 0.0), 8.6, 7.0, 5.8, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 9.0, 0.0), 5.6, 4.4, 6.2, 8, p.dark);
            b.add_cylinder(Vec3::new(0.0, 5.4, 0.0), 8.0, 8.0, 1.6, 8, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 9.6, 0.0), 6.0, 6.0, 1.6, 8, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 13.0, 0.0), 5.0, 5.0, 1.6, 8, emerald_glow);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                b.add_tube(
                    Vec3::new(ang.cos() * 10.0, 2.6, ang.sin() * 10.0),
                    Vec3::new(ang.cos() * 3.8, 16.4, ang.sin() * 3.8),
                    1.2,
                    0.9,
                    6,
                    p.trim,
                );
            }
        }
        UnitKind::T3PowerGenerator => {
            // Iconic massive UEF T3 Fusion Power Complex: 4 giant cooling stacks + blazing amber/cyan core!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(32.0, 32.0), Vec2::new(30.0, 30.0), 2.8, Vec2::ZERO, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 11.6, 10.2, 4.4, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 7.2, 0.0), 8.6, 7.4, 12.2, 12, p.primary);
            for y in [9.2f32, 12.8, 16.4] {
                b.add_cylinder(Vec3::new(0.0, y, 0.0), 9.0, 9.0, 2.0, 12, amber_glow);
            }
            b.add_cylinder(Vec3::new(0.0, 19.4, 0.0), 6.6, 3.2, 3.8, 12, p.glow);
            for (sx, sz) in [(-1.0f32, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let px = sx * 11.2;
                let pz = sz * 11.2;
                b.add_tapered_box(Vec3::new(px, 2.8, pz), Vec2::new(7.4, 7.4), Vec2::new(5.4, 5.4), 15.2, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(px, 18.2, pz), Vec3::new(4.2, 1.2, 4.2), p.glow);
                b.add_tube(Vec3::new(px * 0.72, 15.6, pz * 0.72), Vec3::new(sx * 4.5, 19.2, sz * 4.5), 1.15, 0.9, 6, p.steel);
            }
        }
        UnitKind::T3HeavyShield => {
            // HSD Pulse T3 Heavy Shield Fortress: towering dual-tier plasma projector spire!
            b.add_cylinder(Vec3::ZERO, 16.0, 14.4, 3.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.2, 0.0), 12.6, 10.2, 6.4, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 11.2;
                let z = ang.sin() * 11.2;
                b.add_tapered_box(Vec3::new(x, 3.2, z), Vec2::new(4.8, 4.8), Vec2::new(3.0, 3.0), 11.0, Vec2::ZERO, p.secondary);
                b.add_tube(Vec3::new(x, 13.4, z), Vec3::new(ang.cos() * 3.8, 21.2, ang.sin() * 3.8), 0.85, 0.55, 6, p.steel);
            }
            b.add_cylinder(Vec3::new(0.0, 9.6, 0.0), 5.8, 4.2, 12.4, 12, p.dark);
            for y in [11.6f32, 15.2, 18.8, 21.0] {
                b.add_cylinder(Vec3::new(0.0, y, 0.0), 6.2 - (y - 11.0) * 0.16, 6.2 - (y - 11.0) * 0.16, 1.5, 12, p.glow);
            }
        }
        UnitKind::OmniSensor => {
            // Towering UEF T3 Omni Sensor lattice spire with glowing holographic sensor halo!
            b.add_cylinder(Vec3::ZERO, 10.4, 8.6, 2.8, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 6.2, 4.4, 5.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                b.add_tube(
                    Vec3::new(ang.cos() * 5.2, 7.0, ang.sin() * 5.2),
                    Vec3::new(ang.cos() * 1.6, 24.0, ang.sin() * 1.6),
                    0.65,
                    0.42,
                    6,
                    p.steel,
                );
            }
            b.add_cylinder(Vec3::new(0.0, 23.2, 0.0), 3.0, 2.6, 1.8, 10, p.dark);
        }
        UnitKind::NukeSilo => {
            // Stonemason T3 Strategic Nuclear Silo: hardened blast bunker, yellow hazard perimeter & towering ICBM!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(30.0, 30.0), Vec2::new(27.5, 27.5), 3.2, Vec2::ZERO, concrete);
            b.add_tapered_box(Vec3::new(0.0, 3.2, 0.0), Vec2::new(23.0, 23.0), Vec2::new(19.5, 19.5), 5.8, Vec2::ZERO, p.primary);
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 9.8, 9.2, 0.0), Vec3::new(2.0, 0.45, 17.5), hazard);
                b.add_box(Vec3::new(0.0, 9.2, side * 9.8), Vec3::new(17.5, 0.45, 2.0), hazard);
            }
            // Recessed open armored blast pit + giant vertical ICBM warhead nose gleaming inside!
            b.add_cylinder(Vec3::new(0.0, 8.6, 0.0), 7.4, 7.0, 1.4, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 6.0, 0.0), 2.8, 2.4, 11.2, 12, p.steel);
            b.add_cylinder(Vec3::new(0.0, 17.2, 0.0), 2.4, 0.35, 4.4, 12, amber_glow);
            // Twin armored open blast doors flanking the silo!
            b.add_rotated_box(Vec3::new(-8.2, 12.2, 0.0), Vec3::new(1.4, 7.4, 11.0), Quat::from_rotation_z(0.32), p.secondary);
            b.add_rotated_box(Vec3::new(8.2, 12.2, 0.0), Vec3::new(1.4, 7.4, 11.0), Quat::from_rotation_z(-0.32), p.secondary);
        }
        UnitKind::AntiNuke => {
            // UEF T3 Nuke Defense (SMD): reinforced dome-bunker + angled twin anti-nuke interceptor tubes!
            b.add_cylinder(Vec3::ZERO, 15.2, 13.6, 3.0, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.0, 0.0), 11.4, 9.2, 6.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2;
                b.add_box(
                    Vec3::new(ang.cos() * 10.0, 6.2, ang.sin() * 10.0),
                    Vec3::new(3.2, 4.8, 3.2),
                    p.secondary,
                );
            }
            // Twin gleaming cyan-tipped interceptor missile silos angled skyward!
            for side in [-2.8f32, 2.8] {
                b.add_cylinder(Vec3::new(side, 9.2, 0.0), 2.0, 1.7, 6.8, 10, p.steel);
                b.add_cylinder(Vec3::new(side, 16.0, 0.0), 1.6, 0.3, 2.8, 10, p.glow);
            }
            b.add_cylinder(Vec3::new(0.0, 9.2, 0.0), 6.2, 5.8, 1.2, 10, p.dark);
        }
        UnitKind::T3LandFactory => {
            // Colossal UEF T3 Land Factory HQ: reinforced triple-gantry super-bay + dual glowing command spires!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(40.0, 40.0), Vec2::new(38.0, 38.0), 2.8, Vec2::ZERO, concrete);
            b.add_box(Vec3::new(0.0, 3.0, 0.5), Vec3::new(22.0, 0.4, 34.0), p.dark);
            for side in [-1.0f32, 1.0] {
                let x = side * 15.2;
                b.add_tapered_box(Vec3::new(x, 2.8, 0.0), Vec2::new(7.6, 34.0), Vec2::new(5.6, 31.0), 15.0, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(x, 18.0, 0.0), Vec3::new(1.8, 0.85, 29.0), p.glow);
                b.add_box(Vec3::new(x + side * 2.8, 15.6, 0.0), Vec3::new(0.6, 1.6, 26.0), hazard);
                b.add_tapered_box(Vec3::new(x * 0.92, 17.8, -13.0), Vec2::new(6.8, 6.8), Vec2::new(5.0, 5.0), 8.6, Vec2::ZERO, p.steel);
                b.add_box(Vec3::new(x * 0.92, 24.4, -10.2), Vec3::new(4.4, 1.6, 0.9), amber_glow);
            }
            b.add_tapered_box(Vec3::new(0.0, 2.8, -15.0), Vec2::new(26.0, 8.0), Vec2::new(22.5, 6.2), 14.0, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 10.4, -11.2), Vec3::new(16.0, 3.2, 1.0), p.glow);
            for z in [-7.5f32, 0.5, 8.5] {
                b.add_tapered_box(Vec3::new(0.0, 16.8, z), Vec2::new(36.0, 4.0), Vec2::new(33.5, 3.2), 3.0, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 15.2, z), Vec3::new(20.0, 0.55, 1.0), p.glow);
            }
        }
        UnitKind::T3AirFactory => {
            // Colossal UEF T3 Air Factory HQ: strategic bomber carrier tarmac & twin glowing ATC towers!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(44.0, 44.0), Vec2::new(42.0, 42.0), 2.8, Vec2::ZERO, concrete);
            b.add_box(Vec3::new(0.0, 3.0, 3.0), Vec3::new(30.0, 0.4, 34.0), p.dark);
            for z in [-7.0f32, 1.0, 9.0, 17.0] {
                b.add_box(Vec3::new(0.0, 3.2, z), Vec3::new(8.6, 0.2, 1.8), hazard);
                b.add_box(Vec3::new(-13.2, 3.3, z), Vec3::new(1.5, 0.5, 2.8), amber_glow);
                b.add_box(Vec3::new(13.2, 3.3, z), Vec3::new(1.5, 0.5, 2.8), amber_glow);
            }
            b.add_tapered_box(Vec3::new(0.0, 2.8, -14.2), Vec2::new(36.0, 12.0), Vec2::new(31.0, 8.8), 15.2, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 11.4, -8.2), Vec3::new(22.0, 3.2, 1.1), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 17.8, 2.8, 1.0), Vec2::new(5.6, 28.0), Vec2::new(3.8, 24.0), 9.6, Vec2::ZERO, p.secondary);
                b.add_tapered_box(Vec3::new(side * 16.0, 12.2, -13.0), Vec2::new(6.8, 6.8), Vec2::new(5.0, 5.0), 11.4, Vec2::ZERO, p.steel);
                b.add_box(Vec3::new(side * 16.0, 21.4, -10.4), Vec3::new(4.4, 1.8, 0.9), p.glow);
            }
        }
        UnitKind::T3NavalFactory => {
            // Colossal UEF T3 Battleship Drydock HQ!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 17.4, -1.8, 0.0), Vec2::new(9.6, 44.0), Vec2::new(8.0, 40.5), 7.6, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(side * 17.4, 6.0, 0.0), Vec3::new(6.2, 0.7, 37.0), p.dark);
                for z in [-13.0f32, -4.5, 4.5, 13.0] {
                    b.add_box(Vec3::new(side * 12.8, 4.0, z), Vec3::new(1.1, 1.6, 3.6), amber_glow);
                    b.add_box(Vec3::new(side * 17.4, 6.4, z), Vec3::new(4.2, 0.35, 1.6), hazard);
                }
            }
            b.add_tapered_box(Vec3::new(0.0, -1.5, -19.2), Vec2::new(44.0, 9.2), Vec2::new(39.0, 7.2), 9.0, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 7.5, -19.0), Vec2::new(22.0, 6.4), Vec2::new(17.0, 5.0), 9.0, Vec2::ZERO, p.steel);
            b.add_box(Vec3::new(0.0, 14.0, -16.2), Vec3::new(13.5, 2.0, 0.9), p.glow);
            for z in [-10.0f32, 0.0, 10.0] {
                for side in [-1.0f32, 1.0] {
                    b.add_tapered_box(Vec3::new(side * 17.0, 5.8, z), Vec2::new(3.8, 3.8), Vec2::new(2.9, 3.0), 14.0, Vec2::ZERO, p.secondary);
                }
                b.add_box(Vec3::new(0.0, 20.0, z), Vec3::new(37.5, 2.6, 3.0), p.trim);
                b.add_box(Vec3::new(0.0, 18.6, z), Vec3::new(24.0, 0.65, 1.3), p.glow);
            }
        }
        UnitKind::Fatboy => {
            // ICONIC T4 EXPERIMENTAL UEF FATBOY MOBILE FACTORY!
            // 4 colossal corner armored caterpillar track pods!
            for (sx, sz) in [(-1.0f32, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let tx = sx * 16.5;
                let tz = sz * 12.5;
                b.add_tapered_box(Vec3::new(tx, 0.0, tz), Vec2::new(6.8, 13.5), Vec2::new(6.8, 15.8), 2.8, Vec2::ZERO, p.dark);
                b.add_tapered_box(Vec3::new(tx, 2.8, tz), Vec2::new(6.8, 15.8), Vec2::new(6.0, 13.5), 2.4, Vec2::ZERO, p.dark);
                b.add_box(Vec3::new(tx + sx * 1.2, 3.8, tz), Vec3::new(1.2, 2.2, 12.4), p.trim);
                b.add_box(Vec3::new(tx + sx * 1.85, 4.1, tz), Vec3::new(0.3, 0.85, 10.2), hazard);
            }
            // Giant broad armored hull deck + sloped forward roll-off ramp + rear factory hangar bay!
            b.add_tapered_box(Vec3::new(0.0, 2.6, 0.0), Vec2::new(29.0, 32.0), Vec2::new(26.5, 29.0), 5.6, Vec2::ZERO, p.primary);
            b.add_rotated_box(Vec3::new(0.0, 3.8, 17.5), Vec3::new(14.0, 1.4, 7.6), Quat::from_rotation_x(0.45), p.dark);
            b.add_box(Vec3::new(0.0, 8.3, 3.0), Vec3::new(13.0, 0.45, 22.0), p.dark);
            for z in [-4.0f32, 3.0, 10.0] {
                b.add_box(Vec3::new(-5.8, 8.6, z), Vec3::new(1.0, 0.2, 3.6), hazard);
                b.add_box(Vec3::new(5.8, 8.6, z), Vec3::new(1.0, 0.2, 3.6), hazard);
            }
            // Rear armored mobile factory fabrication arch & glowing command bridge + shield emitter!
            b.add_tapered_box(Vec3::new(0.0, 8.2, -10.5), Vec2::new(24.0, 9.6), Vec2::new(20.0, 7.2), 7.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 12.6, -6.2), Vec3::new(14.0, 2.2, 0.9), p.glow);
            b.add_cylinder(Vec3::new(0.0, 16.0, -10.5), 3.6, 2.2, 4.2, 10, p.glow);
            // Extra armored glacis plate, twin rear exhaust heat-sinks & flanking shield capacitor pylons!
            b.add_tapered_box(Vec3::new(0.0, 4.4, 15.8), Vec2::new(16.0, 4.2), Vec2::new(12.2, 2.8), 3.8, Vec2::new(0.0, -1.0), p.trim);
            b.add_box(Vec3::new(0.0, 6.8, 17.6), Vec3::new(8.2, 0.85, 0.7), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 10.8, 11.4, -14.2), Vec3::new(3.2, 6.4, 3.2), p.dark);
                b.add_box(Vec3::new(side * 10.8, 14.8, -14.2), Vec3::new(2.0, 1.2, 2.0), amber_glow);
                b.add_cylinder(Vec3::new(side * 7.6, 15.2, -9.8), 1.5, 1.0, 3.2, 8, p.steel);
                b.add_cylinder(Vec3::new(side * 7.6, 18.4, -9.8), 1.1, 1.1, 0.9, 8, p.glow);
                b.add_rotated_box(
                    Vec3::new(side * 14.8, 5.2, 0.0),
                    Vec2::new(1.8, 22.0).extend(2.4).xzy(),
                    Quat::from_rotation_z(-side * 0.35),
                    p.trim,
                );
            }
            // 4 raised armored turret sponsons on the outer deck!
            for (sx, sz) in [(-1.0f32, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                b.add_cylinder(Vec3::new(sx * 10.6, 8.0, sz * 8.4), 3.8, 3.4, 1.8, 8, p.steel);
            }
        }
        UnitKind::T2AaFlak => {
            // Air Cleaner T2 Flak AA: heavy octagonal concrete & armored AA turret bunker!
            b.add_cylinder(Vec3::ZERO, 8.6, 7.6, 2.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.2, 0.0), 6.4, 5.0, 5.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                b.add_box(Vec3::new(ang.cos() * 5.6, 3.6, ang.sin() * 5.6), Vec3::new(2.2, 3.4, 2.2), p.secondary);
            }
            b.add_cylinder(Vec3::new(0.0, 7.2, 0.0), 3.4, 3.2, 0.8, 8, p.dark);
        }
        UnitKind::T3SamLauncher => {
            // Flayer T3 Heavy SAM Battery: reinforced hexagonal pedestal + radar pylon + rotary base!
            b.add_cylinder(Vec3::ZERO, 10.6, 9.4, 2.6, 6, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.6, 0.0), 8.0, 6.2, 5.6, 6, p.primary);
            for i in 0..6 {
                let ang = (i as f32) * std::f32::consts::TAU / 6.0;
                b.add_box(Vec3::new(ang.cos() * 7.2, 4.2, ang.sin() * 7.2), Vec3::new(2.0, 3.6, 2.0), p.trim);
            }
            b.add_cylinder(Vec3::new(0.0, 8.0, 0.0), 4.2, 3.8, 0.9, 10, p.dark);
        }
        UnitKind::T2MobileFlak => {
            // Sky Slammer T2 Mobile Flak: broad armored twin-track chassis with wide stabilizer sponsons!
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 3.4, 1.1, 0.0), Vec3::new(1.8, 2.0, 9.2), p.dark);
                b.add_box(Vec3::new(side * 3.8, 1.9, 0.0), Vec3::new(1.4, 0.65, 8.6), p.trim);
            }
            b.add_tapered_box(Vec3::new(0.0, 1.4, 0.0), Vec2::new(6.0, 8.4), Vec2::new(5.0, 7.2), 2.2, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 2.5, 4.1), Vec3::new(3.2, 0.7, 0.4), p.glow);
        }
        UnitKind::AirSuperiorityFighter => {
            // Wasp T3 Air Superiority Fighter: razor-sharp forward-swept twin-engine delta jet!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.4), Vec2::new(2.2, 10.6), Vec2::new(1.4, 8.6), 1.3, Vec2::new(0.0, 0.8), p.primary);
            b.add_box(Vec3::new(0.0, 1.1, 2.6), Vec3::new(1.1, 0.75, 2.8), p.glow);
            for side in [-1.0f32, 1.0] {
                // Sleek swept main wings + twin canted vertical stabilizers + glowing afterburners!
                b.add_rotated_box(
                    Vec3::new(side * 4.4, 0.3, -0.4),
                    Vec3::new(6.4, 0.35, 3.0),
                    Quat::from_rotation_y(-side * 0.42),
                    p.secondary,
                );
                b.add_rotated_box(
                    Vec3::new(side * 1.4, 1.5, -3.6),
                    Vec3::new(0.32, 2.0, 2.2),
                    Quat::from_rotation_z(side * 0.28),
                    p.trim,
                );
                b.add_cylinder(Vec3::new(side * 0.9, 0.4, -5.2), 0.55, 0.42, 1.2, 8, amber_glow);
            }
        }
        UnitKind::T2Artillery => {
            // Klink Hammer T2 Heavy Static Artillery: armored octagonal siege emplacement!
            b.add_cylinder(Vec3::ZERO, 11.4, 10.2, 2.6, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.6, 0.0), 8.8, 7.0, 5.4, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2;
                b.add_tapered_box(
                    Vec3::new(ang.cos() * 7.8, 2.6, ang.sin() * 7.8),
                    Vec2::new(3.6, 3.6),
                    Vec2::new(2.4, 2.4),
                    4.6,
                    Vec2::ZERO,
                    p.secondary,
                );
            }
            b.add_cylinder(Vec3::new(0.0, 7.8, 0.0), 5.0, 4.6, 0.9, 10, p.dark);
        }
        UnitKind::T3HeavyArtillery => {
            // Duke T3 Heavy Strategic Artillery: colossal UEF fortress gun base & capacitor ring!
            b.add_cylinder(Vec3::ZERO, 16.5, 14.8, 3.6, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.6, 0.0), 13.0, 10.6, 8.2, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 12.2;
                let z = ang.sin() * 12.2;
                b.add_tapered_box(Vec3::new(x, 3.6, z), Vec2::new(5.2, 5.2), Vec2::new(3.2, 3.2), 8.6, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(x, 12.4, z), Vec3::new(2.2, 0.8, 2.2), amber_glow);
            }
            b.add_cylinder(Vec3::new(0.0, 11.4, 0.0), 7.6, 7.0, 1.4, 12, p.dark);
        }
        UnitKind::T3PointDefense => {
            // Ravager T3 Heavy Point Defense: heavy armored octagonal Gauss fortress bunker!
            b.add_cylinder(Vec3::ZERO, 10.6, 9.6, 2.8, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 8.2, 6.6, 5.6, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 7.4;
                let z = ang.sin() * 7.4;
                b.add_tapered_box(Vec3::new(x, 2.8, z), Vec2::new(3.6, 3.6), Vec2::new(2.4, 2.4), 5.2, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(x, 8.2, z), Vec3::new(1.6, 0.55, 1.6), hazard);
            }
            b.add_cylinder(Vec3::new(0.0, 8.2, 0.0), 4.8, 4.4, 0.8, 10, p.dark);
        }
        UnitKind::T2MassFabricator => {
            // T2 Mass Fabricator: armored converter pad + glowing emerald matter-synthesis core!
            b.add_cylinder(Vec3::ZERO, 8.4, 7.6, 2.0, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.0, 0.0), 6.2, 5.2, 3.2, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 5.2, 0.0), 3.6, 3.6, 4.2, 10, emerald_glow);
            b.add_cylinder(Vec3::new(0.0, 9.4, 0.0), 4.2, 2.4, 1.8, 8, p.secondary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                b.add_tube(
                    Vec3::new(ang.cos() * 6.4, 2.4, ang.sin() * 6.4),
                    Vec3::new(ang.cos() * 3.8, 9.8, ang.sin() * 3.8),
                    0.75,
                    0.55,
                    6,
                    p.steel,
                );
            }
        }
        UnitKind::T3MassFabricator => {
            // T3 Mass Fabricator: massive glowing emerald synthesis tower with 4 heavy containment arches!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(26.0, 26.0), Vec2::new(24.0, 24.0), 2.6, Vec2::ZERO, concrete);
            b.add_cylinder(Vec3::new(0.0, 2.6, 0.0), 9.6, 8.2, 4.0, 10, p.primary);
            b.add_cylinder(Vec3::new(0.0, 6.6, 0.0), 6.2, 5.8, 9.2, 12, p.dark);
            for y in [7.8f32, 10.8, 13.8] {
                b.add_cylinder(Vec3::new(0.0, y, 0.0), 6.8, 6.8, 1.6, 12, emerald_glow);
            }
            b.add_cylinder(Vec3::new(0.0, 15.8, 0.0), 5.4, 2.6, 2.8, 10, p.secondary);
            for (sx, sz) in [(-1.0f32, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                b.add_tapered_box(Vec3::new(sx * 9.2, 2.6, sz * 9.2), Vec2::new(5.4, 5.4), Vec2::new(3.8, 3.8), 11.4, Vec2::ZERO, p.secondary);
                b.add_tube(Vec3::new(sx * 8.2, 13.6, sz * 8.2), Vec3::new(sx * 4.0, 16.8, sz * 4.0), 1.0, 0.75, 6, p.steel);
            }
        }
        UnitKind::MobileMissileLauncher => {
            // Flapjack T2 Mobile Missile Launcher: armored twin-track tactical missile carrier!
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 3.2, 1.0, 0.0), Vec3::new(1.7, 1.9, 9.4), p.dark);
                b.add_box(Vec3::new(side * 3.6, 1.8, 0.0), Vec3::new(1.2, 0.6, 8.6), p.trim);
            }
            b.add_tapered_box(Vec3::new(0.0, 1.2, 0.2), Vec2::new(5.6, 8.6), Vec2::new(4.8, 7.6), 2.2, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 2.3, 4.3), Vec3::new(3.0, 0.7, 0.4), p.glow);
        }
        UnitKind::MobileHeavyArtillery => {
            // Demolisher T3 Mobile Heavy Artillery: massive wide quad-track siege gun carrier!
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 4.6, 1.4, 0.0), Vec3::new(2.4, 2.6, 12.6), p.dark);
                b.add_box(Vec3::new(side * 5.2, 2.4, 0.0), Vec3::new(1.5, 0.8, 11.6), hazard);
            }
            b.add_tapered_box(Vec3::new(0.0, 1.6, 0.0), Vec2::new(7.8, 11.4), Vec2::new(6.8, 10.0), 2.6, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 3.0, 5.5), Vec3::new(4.2, 0.85, 0.5), p.glow);
        }
        UnitKind::HeavyGunship => {
            // BroadSword T3 Heavy Armored Gunship: hulking twin-rotor VTOL armored assault platform!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.6), Vec2::new(4.4, 13.6), Vec2::new(3.4, 11.4), 2.8, Vec2::new(0.0, 0.8), p.primary);
            b.add_box(Vec3::new(0.0, 1.6, 5.8), Vec3::new(2.6, 1.1, 2.4), p.glow);
            // Twin chin heavy plasma cannons!
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.2, -0.4, 4.6), Vec3::new(side * 1.2, -0.4, 9.2), 0.36, 0.28, 6, p.barrel);
                // Wide armored VTOL ducted turbine nacelles + weapon wings!
                b.add_box(Vec3::new(side * 5.6, 1.2, 0.4), Vec3::new(6.6, 0.9, 3.4), p.secondary);
                b.add_cylinder(Vec3::new(side * 7.8, 0.6, 0.4), 2.1, 2.1, 1.8, 10, p.dark);
                b.add_cylinder(Vec3::new(side * 7.8, 1.5, 0.4), 1.5, 1.5, 0.5, 10, p.glow);
                b.add_box(Vec3::new(side * 4.4, 0.4, 2.6), Vec3::new(1.2, 1.2, 3.2), p.trim);
            }
            // Heavy twin tail booms.
            b.add_box(Vec3::new(0.0, 2.2, -6.4), Vec3::new(5.8, 0.5, 1.8), p.secondary);
        }
        UnitKind::SpyPlane => {
            // SR90 Blackbird T3 Spy Plane: razor-sleek Mach-3 black-ops delta recon jet!
            b.add_tapered_box(Vec3::new(0.0, 0.2, 0.8), Vec2::new(1.5, 13.2), Vec2::new(0.9, 11.2), 0.9, Vec2::new(0.0, 1.2), p.dark);
            b.add_box(Vec3::new(0.0, 0.9, 4.6), Vec3::new(0.9, 0.45, 2.8), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 4.6, 0.3, -1.0),
                    Vec3::new(7.4, 0.22, 3.4),
                    Quat::from_rotation_y(-side * 0.55),
                    p.primary,
                );
                b.add_cylinder(Vec3::new(side * 2.2, 0.3, -4.6), 0.65, 0.48, 3.2, 8, p.steel);
                b.add_box(Vec3::new(side * 2.2, 0.3, -6.2), Vec3::new(0.7, 0.5, 0.8), p.glow);
            }
        }
        UnitKind::Cruiser => {
            // Governor T2 Missile & AA Cruiser: sleek long naval hull + VLS missile deck + tall sensor bridge!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.0), Vec2::new(9.2, 30.0), Vec2::new(7.4, 27.0), 3.4, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 0.2, 15.6), Vec2::new(7.2, 6.2), Vec2::new(1.6, 2.0), 3.0, Vec2::new(0.0, 2.2), p.primary);
            b.add_box(Vec3::new(0.0, 3.5, 1.0), Vec3::new(6.2, 0.5, 22.0), p.dark);
            // Midship bridge tower & radar mast.
            b.add_tapered_box(Vec3::new(0.0, 3.6, -2.5), Vec2::new(5.6, 8.2), Vec2::new(4.2, 6.2), 5.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 8.2, 0.8), Vec3::new(3.6, 1.1, 0.8), p.glow);
            b.add_cylinder(Vec3::new(0.0, 9.2, -3.5), 0.65, 0.4, 5.2, 6, p.steel);
            // Fore VLS cruise missile hatches!
            for z in [6.0f32, 9.2, 12.2] {
                b.add_box(Vec3::new(0.0, 3.85, z), Vec3::new(4.2, 0.45, 2.0), hazard);
            }
        }
        UnitKind::Mavor => {
            // Mavor T4 Experimental Strategic Artillery: colossal stepped fortress citadel + 4 capacitor buttresses!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(44.0, 44.0), Vec2::new(40.0, 40.0), 4.6, Vec2::ZERO, concrete);
            b.add_cylinder(Vec3::new(0.0, 4.6, 0.0), 18.2, 15.4, 9.6, 12, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 17.6;
                let z = ang.sin() * 17.6;
                b.add_tapered_box(Vec3::new(x, 4.6, z), Vec2::new(7.4, 7.4), Vec2::new(4.8, 4.8), 11.4, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(x, 16.2, z), Vec3::new(3.6, 1.2, 3.6), amber_glow);
                b.add_box(Vec3::new(x * 0.92, 10.0, z * 0.92), Vec3::new(2.2, 1.4, 2.2), hazard);
            }
            // Glowing electromagnetic ring deck beneath the giant rotating breach!
            b.add_cylinder(Vec3::new(0.0, 14.0, 0.0), 11.2, 10.6, 1.8, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 14.8, 0.0), 11.8, 11.8, 0.9, 12, p.glow);
        }
        UnitKind::QuantumGateway => {
            // Iconic UEF T3 Quantum Gateway: stepped portal deck + towering glowing quantum arch!
            b.add_tapered_box(Vec3::ZERO, Vec2::new(38.0, 36.0), Vec2::new(35.0, 33.0), 3.0, Vec2::ZERO, concrete);
            b.add_box(Vec3::new(0.0, 3.2, 1.0), Vec3::new(20.0, 0.5, 28.0), p.dark);
            for side in [-1.0f32, 1.0] {
                let x = side * 13.8;
                b.add_tapered_box(Vec3::new(x, 3.0, -3.0), Vec2::new(7.4, 14.0), Vec2::new(5.4, 10.0), 21.0, Vec2::ZERO, p.primary);
                b.add_box(Vec3::new(x, 14.0, -3.0), Vec3::new(1.8, 17.0, 2.2), p.glow);
                b.add_box(Vec3::new(side * 9.5, 3.5, 6.0), Vec3::new(1.2, 0.3, 14.0), hazard);
            }
            // Top spanning quantum portal crown + central glowing teleportation vortex!
            b.add_tapered_box(Vec3::new(0.0, 22.5, -3.0), Vec2::new(31.0, 8.6), Vec2::new(26.0, 6.4), 4.4, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 13.0, -3.0), Vec3::new(17.5, 16.0, 1.2), p.glow);
        }
        UnitKind::Sacu => {
            // UEF Support ACU: armored command torso, broad beveled shoulder pauldrons, visor & fusion pack!
            b.add_tapered_box(Vec3::new(0.0, 6.6, 0.0), Vec2::new(6.6, 5.2), Vec2::new(7.8, 6.2), 5.0, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 11.6, 0.2), Vec2::new(4.2, 4.0), Vec2::new(3.2, 3.2), 2.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 12.9, 2.0), Vec3::new(2.8, 0.9, 0.5), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 4.9, 9.6, 0.0), Vec2::new(3.0, 5.0), Vec2::new(2.2, 4.0), 3.4, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(side * 4.9, 13.1, 0.0), Vec3::new(1.6, 0.6, 3.0), hazard);
            }
            b.add_tapered_box(Vec3::new(0.0, 7.6, -3.6), Vec2::new(5.4, 3.0), Vec2::new(4.6, 2.4), 4.6, Vec2::ZERO, p.dark);
            b.add_cylinder(Vec3::new(0.0, 9.8, -5.0), 1.4, 1.4, 2.2, 8, p.glow);
        }
        UnitKind::Atlantis => {
            // Atlantis T4 Submersible Aircraft Carrier: colossal 52m flat flight deck + offset island bridge!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.0), Vec2::new(22.0, 52.0), Vec2::new(20.0, 48.0), 5.6, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 0.4, 26.5), Vec2::new(19.0, 9.0), Vec2::new(6.0, 3.0), 4.8, Vec2::new(0.0, 2.8), p.primary);
            // Armored runway flight deck with glowing launch guide rails & yellow hazard stripes!
            b.add_box(Vec3::new(0.0, 5.8, 1.0), Vec3::new(14.5, 0.5, 44.0), p.dark);
            for z in [-14.0f32, -4.0, 6.0, 16.0] {
                b.add_box(Vec3::new(-5.8, 6.1, z), Vec3::new(1.1, 0.2, 4.4), hazard);
                b.add_box(Vec3::new(5.8, 6.1, z), Vec3::new(1.1, 0.2, 4.4), hazard);
            }
            b.add_box(Vec3::new(0.0, 6.1, 2.0), Vec3::new(1.0, 0.2, 38.0), p.glow);
            // Offset starboard carrier command island tower!
            b.add_tapered_box(Vec3::new(9.2, 5.6, -6.0), Vec2::new(5.8, 15.0), Vec2::new(4.2, 11.5), 9.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(9.2, 13.6, -0.2), Vec3::new(3.8, 1.4, 1.0), p.glow);
            b.add_cylinder(Vec3::new(9.2, 15.2, -7.0), 0.9, 0.5, 6.0, 6, p.steel);
        }
        UnitKind::NovaxCenter => {
            // Novax T4 Orbital Defense Control Center: armored satellite launch cradle & glowing uplink beam tower!
            b.add_cylinder(Vec3::ZERO, 17.5, 15.6, 3.6, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.6, 0.0), 13.4, 10.6, 6.8, 8, p.primary);
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let x = ang.cos() * 12.2;
                let z = ang.sin() * 12.2;
                b.add_tapered_box(Vec3::new(x, 3.6, z), Vec2::new(5.4, 5.4), Vec2::new(3.4, 3.4), 10.8, Vec2::ZERO, p.secondary);
                b.add_tube(Vec3::new(x, 14.0, z), Vec3::new(ang.cos() * 3.8, 22.0, ang.sin() * 3.8), 0.9, 0.6, 6, p.steel);
            }
            b.add_cylinder(Vec3::new(0.0, 10.4, 0.0), 5.6, 4.2, 11.2, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 14.5, 0.0), 6.2, 6.2, 2.2, 12, p.glow);
        }
        UnitKind::NovaxSatellite => {
            // Gleaming High-Orbit Novax Defense Satellite: wide gold-amber solar wings + earthward laser cannon pod!
            b.add_cylinder(Vec3::new(0.0, 0.0, 0.0), 3.6, 2.4, 4.4, 10, p.primary);
            b.add_cylinder(Vec3::new(0.0, -3.4, 0.0), 2.2, 0.8, 3.4, 10, p.glow);
            b.add_cylinder(Vec3::new(0.0, 4.4, 0.0), 2.4, 1.4, 2.0, 10, p.secondary);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 3.0, 2.0, 0.0), Vec3::new(side * 12.5, 2.0, 0.0), 0.5, 0.4, 6, p.steel);
                b.add_box(Vec3::new(side * 8.6, 2.0, 0.0), Vec3::new(9.6, 0.45, 5.4), amber_glow);
                b.add_box(Vec3::new(side * 8.6, 2.25, 0.0), Vec3::new(9.8, 0.25, 0.8), p.dark);
            }
        }
        UnitKind::Monkeylord => {
            // Iconic Cybran Monkeylord T4 Experimental Spiderbot: wide hexagonal spider carapace (6 animated legs mounted dynamically!)
            b.add_cylinder(Vec3::new(0.0, 4.8, 0.0), 13.5, 11.2, 5.4, 6, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 6.2, 1.5), Vec2::new(14.0, 21.0), Vec2::new(9.5, 15.0), 5.0, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 9.5, -5.5), Vec2::new(8.4, 11.0), Vec2::new(5.2, 7.5), 4.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 11.2, -5.8), Vec3::new(2.6, 2.2, 8.8), p.glow);
            // Forward mandibles flanking the Microwave Laser emitter!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 6.5, 6.8, 12.2), Vec2::new(3.4, 8.2), Vec2::new(1.4, 4.0), 2.8, Vec2::new(-side * 1.2, 2.5), p.trim);
                // Faceted crimson heat-sink vents & lateral flank armor skirts!
                b.add_box(Vec3::new(side * 8.6, 8.4, -2.0), Vec3::new(1.6, 2.2, 11.4), p.dark);
                b.add_box(Vec3::new(side * 9.4, 8.5, -2.0), Vec3::new(0.45, 0.75, 9.6), p.glow);
                b.add_cylinder(Vec3::new(side * 11.2, 5.4, 0.0), 2.8, 2.4, 2.8, 6, p.steel);
                b.add_cylinder(Vec3::new(side * 10.2, 5.4, 6.8), 2.6, 2.2, 2.6, 6, p.steel);
                b.add_cylinder(Vec3::new(side * 10.2, 5.4, -6.8), 2.6, 2.2, 2.6, 6, p.steel);
            }
            // Armored dorsal spine ridge + forward optic crown!
            b.add_tapered_box(Vec3::new(0.0, 10.8, 3.0), Vec2::new(4.2, 13.5), Vec2::new(2.2, 9.5), 1.8, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 9.6, 10.2), Vec3::new(5.6, 1.1, 1.2), p.glow);
        }
        UnitKind::Megalith => {
            // Cybran Megalith T4 Experimental Armored Crab Dreadnought: colossal mobile factory hull (6 animated crab legs mounted dynamically!)
            b.add_tapered_box(Vec3::new(0.0, 5.2, 0.0), Vec2::new(26.0, 28.0), Vec2::new(21.0, 23.0), 7.4, Vec2::ZERO, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 4.2, 14.2), Vec2::new(18.0, 7.0), Vec2::new(13.0, 4.2), 5.6, Vec2::new(0.0, 1.5), p.secondary);
            b.add_box(Vec3::new(0.0, 6.2, 16.4), Vec3::new(10.0, 3.8, 1.4), p.glow);
            // Swept heavy crab shoulder plates!
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 13.8, 11.2, 2.0),
                    Vec3::new(5.6, 4.2, 20.0),
                    Quat::from_rotation_z(-side * 0.25),
                    p.trim,
                );
            }
        }
        UnitKind::SoulRipper => {
            // Cybran Soul Ripper T4 Experimental Twin-Hull Gunship: terrifying crimson flying fortress!
            // Central armored spine + bridge + dorsal crimson reactor strip!
            b.add_tapered_box(Vec3::new(0.0, 1.2, 0.0), Vec2::new(9.5, 34.0), Vec2::new(6.8, 28.0), 6.2, Vec2::new(0.0, 2.0), p.primary);
            b.add_box(Vec3::new(0.0, 5.4, 14.5), Vec3::new(4.4, 1.8, 3.2), p.glow);
            b.add_box(Vec3::new(0.0, 7.6, -2.0), Vec3::new(2.2, 1.2, 18.0), p.glow);
            // Massive twin forward-swept weapon booms & crimson fangs!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 11.2, 0.0, 2.0), Vec2::new(7.4, 30.0), Vec2::new(5.4, 24.0), 5.4, Vec2::new(0.0, 2.5), p.secondary);
                b.add_rotated_box(
                    Vec3::new(side * 16.5, 2.4, -2.0),
                    Vec3::new(11.5, 1.2, 12.0),
                    Quat::from_rotation_y(-side * 0.36) * Quat::from_rotation_z(-side * 0.14),
                    p.dark,
                );
                // Forward mandible pincers & heavy laser cannons!
                b.add_tube(Vec3::new(side * 11.2, 1.8, 14.0), Vec3::new(side * 9.2, 1.2, 23.5), 1.4, 0.65, 8, p.barrel);
                b.add_box(Vec3::new(side * 11.2, 2.8, 16.5), Vec3::new(2.4, 1.4, 1.2), p.glow);
                // Twin colossal glowing crimson rear hover-thruster rings!
                b.add_cylinder(Vec3::new(side * 11.2, 1.4, -14.2), 3.6, 2.8, 4.6, 10, p.dark);
                b.add_cylinder(Vec3::new(side * 11.2, 1.4, -16.2), 2.8, 2.4, 1.6, 10, p.glow);
            }
            // Cross-wing armored spar linking twin hulls!
            b.add_box(Vec3::new(0.0, 3.2, -1.0), Vec3::new(24.0, 2.8, 8.6), p.trim);
        }
        UnitKind::Scathis => {
            // Cybran Scathis T4 Experimental Mobile Rapid-Fire Artillery: recoil-ring deck (6 animated spider legs mounted dynamically!)
            b.add_cylinder(Vec3::new(0.0, 4.6, 0.0), 14.5, 12.6, 5.8, 8, p.primary);
            b.add_cylinder(Vec3::new(0.0, 10.2, 0.0), 10.5, 9.6, 1.2, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 7.2, 0.0), 14.8, 14.8, 1.0, 12, p.glow);
        }
        UnitKind::GalacticColossus => {
            // Iconic Aeon Galactic Colossus T4 Experimental Assault Bot: 36m towering pearl-gold titan!
            // Pelvis & armored waist (giant articulated legs animate separately from hip pivots!)
            b.add_tapered_box(Vec3::new(0.0, 15.2, 0.0), Vec2::new(13.5, 9.0), Vec2::new(10.8, 8.2), 3.8, Vec2::ZERO, p.dark);
            // Massive sculpted pearlescent-white upper torso + glowing emerald triangular core!
            b.add_tapered_box(Vec3::new(0.0, 18.8, 0.4), Vec2::new(12.2, 9.2), Vec2::new(18.5, 11.8), 10.0, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 20.6, 5.6), Vec2::new(8.2, 2.4), Vec2::new(4.2, 1.4), 6.8, Vec2::ZERO, p.primary);
            b.add_box(Vec3::new(0.0, 23.6, 6.8), Vec3::new(3.8, 4.2, 1.2), p.glow);
            // Sweeping burnished-gold shoulder pauldrons + colossal tractor-claw arms!
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 12.2, 26.8, 0.0),
                    Vec3::new(8.4, 4.4, 11.2),
                    Quat::from_rotation_z(side * 0.25),
                    p.trim,
                );
                // Recessed emerald pauldron jewel + upper armored arch crest!
                b.add_box(Vec3::new(side * 13.6, 27.6, 2.8), Vec3::new(2.4, 1.4, 3.4), p.glow);
                b.add_rotated_box(
                    Vec3::new(side * 9.8, 29.8, -1.2),
                    Vec3::new(5.2, 2.2, 7.6),
                    Quat::from_rotation_z(side * 0.42),
                    p.secondary,
                );
                // Upper arm + armored forearm + glowing emerald tractor claw!
                b.add_tapered_box(Vec3::new(side * 12.6, 18.0, 0.8), Vec2::new(4.4, 4.8), Vec2::new(5.2, 5.4), 7.6, Vec2::ZERO, p.primary);
                b.add_tapered_box(Vec3::new(side * 12.8, 12.6, 4.2), Vec2::new(4.2, 8.4), Vec2::new(3.6, 7.0), 5.2, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(side * 12.8, 14.6, 8.8), Vec3::new(2.8, 2.8, 2.2), p.glow);
                // Armored hip skirt tassets framing waist silhouette!
                b.add_rotated_box(
                    Vec3::new(side * 7.4, 14.6, 1.4),
                    Vec3::new(2.8, 5.6, 7.4),
                    Quat::from_rotation_z(-side * 0.16),
                    p.trim,
                );
            }
            // Sculpted emerald collar crest + golden back reactor ring!
            b.add_cylinder(Vec3::new(0.0, 27.8, -1.2), 7.8, 6.2, 2.2, 10, p.primary);
            b.add_tapered_box(Vec3::new(0.0, 28.0, -5.2), Vec2::new(15.0, 3.0), Vec2::new(9.0, 2.0), 7.2, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 32.2, -4.6), Vec3::new(8.4, 1.6, 1.2), p.glow);
        }
        UnitKind::Czar => {
            // Iconic Aeon CZAR T4 Experimental Flying Fortress: colossal 56m pearl-gold saucer carrier!
            b.add_cylinder(Vec3::new(0.0, 0.0, 0.0), 28.0, 22.0, 5.8, 20, p.secondary);
            b.add_cylinder(Vec3::new(0.0, -3.4, 0.0), 19.0, 27.5, 3.4, 20, p.primary);
            b.add_cylinder(Vec3::new(0.0, 5.8, 0.0), 16.5, 10.5, 4.4, 16, p.primary);
            // Blazing concentric emerald quantum ring & ventral Quantum Beam emitter spire!
            b.add_cylinder(Vec3::new(0.0, 2.8, 0.0), 28.6, 28.6, 1.4, 20, p.glow);
            b.add_cylinder(Vec3::new(0.0, 10.0, 0.0), 8.2, 4.6, 2.4, 14, p.glow);
            b.add_cylinder(Vec3::new(0.0, -8.2, 0.0), 3.6, 7.2, 4.8, 12, p.glow);
            // 8 sculpted burnished-gold radial armor ribs crowning the saucer!
            for i in 0..8 {
                let ang = i as f32 * (std::f32::consts::TAU / 8.0);
                b.add_rotated_box(
                    Vec3::new(ang.cos() * 17.0, 5.4, ang.sin() * 17.0),
                    Vec3::new(16.0, 1.8, 2.4),
                    Quat::from_rotation_y(-ang),
                    p.trim,
                );
            }
        }
        UnitKind::Tempest => {
            // Aeon Tempest T4 Experimental Naval Dreadnought: sleek curved saucer-crescent battleship!
            b.add_cylinder(Vec3::new(0.0, 0.0, -2.0), 25.0, 21.5, 6.2, 16, p.secondary);
            b.add_cylinder(Vec3::new(0.0, 6.2, -2.0), 16.0, 12.5, 4.2, 14, p.primary);
            b.add_cylinder(Vec3::new(0.0, 3.0, -2.0), 25.6, 25.6, 1.2, 16, p.glow);
            // Twin sweeping curved golden forward horn prows framing the central glowing bay!
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(
                    Vec3::new(side * 12.5, 0.4, 18.0),
                    Vec2::new(8.2, 22.0),
                    Vec2::new(4.0, 14.0),
                    5.4,
                    Vec2::new(-side * 3.5, 5.0),
                    p.trim,
                );
                b.add_box(Vec3::new(side * 10.5, 3.8, 21.0), Vec3::new(1.8, 1.2, 14.0), p.glow);
            }
        }
        UnitKind::Paragon => {
            // Aeon Paragon T4 Infinite Resource Generator: octagonal pearl-gold temple + floating quantum crystal!
            b.add_cylinder(Vec3::ZERO, 21.0, 18.5, 3.6, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 3.6, 0.0), 17.5, 14.2, 4.6, 8, p.secondary);
            // 4 graceful arched golden pylons cradling the floating emerald core!
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                let bx = ang.cos() * 14.5;
                let bz = ang.sin() * 14.5;
                let tx = ang.cos() * 7.2;
                let tz = ang.sin() * 7.2;
                b.add_tube(Vec3::new(bx, 7.6, bz), Vec3::new(tx, 25.0, tz), 2.4, 1.2, 8, p.trim);
                b.add_box(Vec3::new(bx, 9.2, bz), Vec3::new(2.8, 2.8, 2.8), p.glow);
            }
            // Central glowing suspended quantum emerald crystal octahedron!
            b.add_cylinder(Vec3::new(0.0, 9.0, 0.0), 0.4, 6.2, 7.0, 8, p.glow);
            b.add_cylinder(Vec3::new(0.0, 16.0, 0.0), 6.2, 0.4, 7.0, 8, p.glow);
        }
        UnitKind::Ythotha => {
            // Iconic Seraphim Ythotha T4 Assault Bot: 34m ornate golden-bronze alien giant with sweeping wing-blades!
            b.add_tapered_box(Vec3::new(0.0, 14.4, 0.0), Vec2::new(12.8, 8.8), Vec2::new(10.2, 7.8), 3.6, Vec2::ZERO, p.dark);
            b.add_tapered_box(Vec3::new(0.0, 18.0, 0.4), Vec2::new(11.6, 8.8), Vec2::new(17.8, 11.4), 9.4, Vec2::ZERO, p.secondary);
            // Blazing cyan-gold quantum energy heart on chest!
            b.add_box(Vec3::new(0.0, 22.8, 6.2), Vec3::new(4.4, 5.2, 1.4), cyan_glow);
            // Colossal sweeping golden alien angel-wings & twin arm Thau cannons!
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 12.8, 28.0, -3.5),
                    Vec3::new(14.5, 3.2, 8.2),
                    Quat::from_rotation_z(side * 0.46) * Quat::from_rotation_y(-side * 0.24),
                    p.trim,
                );
                // Secondary lower alien wing-blades + glowing cyan shoulder node orbs!
                b.add_rotated_box(
                    Vec3::new(side * 11.4, 23.0, -5.2),
                    Vec3::new(11.0, 2.2, 5.4),
                    Quat::from_rotation_z(side * 0.28) * Quat::from_rotation_y(-side * 0.30),
                    p.primary,
                );
                b.add_cylinder(Vec3::new(side * 9.8, 26.8, 2.8), 1.9, 1.5, 1.8, 8, cyan_glow);
                b.add_box(Vec3::new(side * 13.5, 29.0, -2.5), Vec3::new(8.5, 1.2, 1.8), p.glow);
                b.add_tapered_box(Vec3::new(side * 12.2, 16.5, 1.0), Vec2::new(4.2, 4.6), Vec2::new(5.0, 5.2), 7.8, Vec2::ZERO, p.primary);
                b.add_tube(Vec3::new(side * 12.4, 16.2, 3.6), Vec3::new(side * 12.4, 15.8, 16.8), 1.65, 1.15, 8, p.barrel);
                b.add_cylinder(Vec3::new(side * 12.4, 15.8, 17.2), 1.4, 1.4, 1.4, 8, p.glow);
                // Ornate waist tasset plates grounding the giant silhouette!
                b.add_rotated_box(
                    Vec3::new(side * 7.0, 14.0, 1.2),
                    Vec3::new(2.6, 5.8, 7.0),
                    Quat::from_rotation_z(-side * 0.20),
                    p.trim,
                );
            }
        }
        UnitKind::Ahwassa => {
            // Iconic Seraphim Ahwassa T4 Experimental Strategic Bomber: colossal 52m golden crescent flying-wing!
            b.add_tapered_box(Vec3::new(0.0, 0.8, 2.0), Vec2::new(16.0, 24.0), Vec2::new(11.0, 18.0), 4.8, Vec2::new(0.0, 2.5), p.secondary);
            b.add_box(Vec3::new(0.0, 4.2, 11.5), Vec3::new(5.2, 1.8, 3.6), cyan_glow);
            // Ventral glowing Quantum Bomb core bay!
            b.add_cylinder(Vec3::new(0.0, -1.6, 1.0), 4.8, 3.2, 2.4, 12, p.glow);
            // Sweeping 52m ornate crescent wings with trailing golden-cyan emitters!
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 15.8, 1.8, -1.5),
                    Vec3::new(22.0, 1.8, 11.5),
                    Quat::from_rotation_y(-side * 0.42) * Quat::from_rotation_z(-side * 0.08),
                    p.primary,
                );
                b.add_rotated_box(
                    Vec3::new(side * 24.0, 2.2, -7.5),
                    Vec3::new(10.5, 1.2, 5.2),
                    Quat::from_rotation_y(-side * 0.62),
                    p.trim,
                );
                b.add_box(Vec3::new(side * 16.5, 2.8, -1.0), Vec3::new(14.0, 0.7, 1.6), p.glow);
                b.add_cylinder(Vec3::new(side * 9.5, 1.4, -10.5), 2.4, 1.8, 3.2, 10, cyan_glow);
            }
        }
        UnitKind::YolonaOss => {
            // Iconic Seraphim Yolona Oss T4 Super-Nuke Launcher: monumental golden ziggurat-cathedral & quantum vortex!
            b.add_cylinder(Vec3::ZERO, 21.5, 18.8, 4.2, 8, concrete);
            b.add_cylinder(Vec3::new(0.0, 4.2, 0.0), 17.6, 13.8, 6.4, 8, p.secondary);
            // 4 towering curved golden cathedral arches cradling the Quantum Rift Nuke core!
            for i in 0..4 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_2;
                let bx = ang.cos() * 15.2;
                let bz = ang.sin() * 15.2;
                let mx = ang.cos() * 11.2;
                let mz = ang.sin() * 11.2;
                let tx = ang.cos() * 6.2;
                let tz = ang.sin() * 6.2;
                b.add_tube(Vec3::new(bx, 8.0, bz), Vec3::new(mx, 22.0, mz), 2.8, 2.0, 8, p.trim);
                b.add_tube(Vec3::new(mx, 22.0, mz), Vec3::new(tx, 34.0, tz), 2.0, 1.0, 8, p.primary);
                b.add_box(Vec3::new(mx, 22.0, mz), Vec3::new(2.2, 4.2, 2.2), cyan_glow);
            }
            // Central blazing vertical quantum rift missile tube!
            b.add_cylinder(Vec3::new(0.0, 10.6, 0.0), 6.2, 4.8, 16.5, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 12.0, 0.0), 3.6, 3.6, 18.0, 12, p.glow);
        }
        UnitKind::Hovatham => {
            // Seraphim Hovatham T4 Armored Mobile Shield & Siege Fortress: floating ornate golden dreadnought!
            b.add_cylinder(Vec3::new(0.0, 0.8, 0.0), 23.0, 20.5, 1.4, 14, cyan_glow);
            b.add_cylinder(Vec3::new(0.0, 2.2, 0.0), 24.5, 20.8, 6.2, 12, p.secondary);
            b.add_cylinder(Vec3::new(0.0, 8.4, 0.0), 15.5, 12.2, 2.6, 12, p.primary);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(
                    Vec3::new(side * 12.5, 2.6, 14.5),
                    Vec2::new(7.4, 16.0),
                    Vec2::new(4.2, 10.5),
                    5.2,
                    Vec2::new(-side * 2.5, 3.5),
                    p.trim,
                );
                b.add_box(Vec3::new(side * 11.2, 5.4, 16.5), Vec3::new(1.8, 1.4, 10.0), p.glow);
            }
            b.add_box(Vec3::new(0.0, 5.2, 19.5), Vec3::new(10.5, 4.2, 1.6), cyan_glow);
        }
        UnitKind::YthothaStorm => {
            // Crackling Seraphim Ythotha Death Energy Storm: suspended cyan-gold alien vortex!
            b.add_cylinder(Vec3::new(0.0, -5.0, 0.0), 0.6, 6.2, 6.5, 10, cyan_glow);
            b.add_cylinder(Vec3::new(0.0, 1.5, 0.0), 6.2, 0.6, 6.5, 10, p.glow);
            for i in 0..8 {
                let ang = i as f32 * (std::f32::consts::TAU / 8.0);
                b.add_tube(
                    Vec3::new(ang.cos() * 4.0, 0.0, ang.sin() * 4.0),
                    Vec3::new(ang.cos() * 11.5, ((i % 2) as f32 * 6.0) - 3.0, ang.sin() * 11.5),
                    0.55,
                    0.22,
                    6,
                    if i % 2 == 0 { cyan_glow } else { p.glow },
                );
            }
        }
    }

    b.build()
}

/// Build an independently rotating 3D turret (pointing `+Z`) or animated spinner head!
pub fn build_turret_mesh(kind: UnitKind, team: TeamId, faction: Faction) -> Option<Mesh> {
    let p = faction_palette(team, faction);
    let emerald_glow = [0.20, 0.96, 0.46, 0.18];
    let violet_glow = [0.76, 0.24, 1.0, 0.14];
    let cyan_glow = [0.24, 0.92, 1.0, 0.14];
    let mut b = MeshBuilder::new();

    if faction == Faction::Cybran {
        match kind {
            UnitKind::Striker => {
                // Mantis sleek angular twin crimson pulse-laser turret!
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(3.0, 4.0), Vec2::new(2.0, 2.8), 1.4, Vec2::ZERO, p.secondary);
                for side in [-0.75f32, 0.75] {
                    b.add_tube(Vec3::new(side, 0.7, 1.2), Vec3::new(side, 0.7, 5.4), 0.26, 0.20, 6, p.barrel);
                    b.add_box(Vec3::new(side, 0.7, 5.5), Vec3::splat(0.32), p.glow);
                }
                return Some(b.build());
            }
            UnitKind::Pillar => {
                // Cybran Rhino T2 angular twin heavy particle-laser turret!
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.3), Vec2::new(4.2, 5.4), Vec2::new(2.8, 3.8), 2.0, Vec2::new(0.0, 0.3), p.secondary);
                b.add_box(Vec3::new(0.0, 1.85, 0.6), Vec3::new(1.8, 0.45, 1.6), p.glow);
                for side in [-1.05f32, 1.05] {
                    b.add_tube(Vec3::new(side, 1.0, 1.4), Vec3::new(side, 1.0, 7.6), 0.38, 0.28, 6, p.barrel);
                    b.add_box(Vec3::new(side, 1.0, 7.7), Vec3::new(0.45, 0.45, 0.6), p.glow);
                }
                return Some(b.build());
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Cybran Angular Obsidian Twin/Triple Crimson Laser Defense Turret!
                let (s, barrels) = match kind {
                    UnitKind::T3PointDefense => (1.32, 3),
                    UnitKind::T2PointDefense => (1.16, 2),
                    _ => (1.0, 2),
                };
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.3 * s), Vec2::new(5.2 * s, 5.8 * s), Vec2::new(3.2 * s, 3.8 * s), 2.7 * s, Vec2::new(0.0, 0.4 * s), p.secondary);
                b.add_box(Vec3::new(0.0, 2.6 * s, -0.2 * s), Vec3::new(1.8 * s, 0.6 * s, 2.4 * s), p.glow);
                let offs: &[f32] = if barrels == 3 { &[-1.35, 0.0, 1.35] } else { &[-1.15, 1.15] };
                for &ox in offs {
                    b.add_tube(Vec3::new(ox * s, 1.35 * s, 1.8 * s), Vec3::new(ox * s, 1.35 * s, 8.8 * s), 0.44 * s, 0.30 * s, 6, p.barrel);
                    b.add_box(Vec3::new(ox * s, 1.35 * s, 8.9 * s), Vec3::splat(0.48 * s), p.glow);
                }
                return Some(b.build());
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Cybran Razor-Hooded Obsidian Naval Laser Battery!
                let (s, barrels) = match kind {
                    UnitKind::Battleship => (1.65, 3),
                    UnitKind::Destroyer => (1.22, 2),
                    _ => (1.0, 2),
                };
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2 * s), Vec2::new(3.6 * s, 4.2 * s), Vec2::new(2.2 * s, 2.8 * s), 1.9 * s, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 1.85 * s, -0.2 * s), Vec3::new(1.4 * s, 0.45 * s, 1.6 * s), p.glow);
                let offs: &[f32] = if barrels == 3 { &[-1.0, 0.0, 1.0] } else { &[-0.75, 0.75] };
                for &ox in offs {
                    b.add_tube(Vec3::new(ox * s, 1.0 * s, 1.2 * s), Vec3::new(ox * s, 1.2 * s, 6.8 * s), 0.34 * s, 0.24 * s, 6, p.barrel);
                    b.add_box(Vec3::new(ox * s, 1.2 * s, 6.9 * s), Vec3::splat(0.38 * s), p.glow);
                }
                return Some(b.build());
            }
            UnitKind::MobileShield => {
                // Deceiver spinning dark-violet stealth jammer tripod spire!
                b.add_cylinder(Vec3::new(0.0, 0.0, 0.0), 1.4, 0.7, 4.4, 6, p.dark);
                for i in 0..3 {
                    let ang = i as f32 * (std::f32::consts::TAU / 3.0);
                    b.add_tube(
                        Vec3::new(0.0, 1.4, 0.0),
                        Vec3::new(ang.cos() * 3.2, 4.8, ang.sin() * 3.2),
                        0.32,
                        0.18,
                        6,
                        p.trim,
                    );
                }
                b.add_cylinder(Vec3::new(0.0, 4.6, 0.0), 1.2, 1.2, 1.4, 8, violet_glow);
                return Some(b.build());
            }
            _ => {}
        }
    }

    if faction == Faction::Aeon {
        match kind {
            UnitKind::Striker => {
                // Aeon Aurora sculpted pearl-gold cryo-plasma dome turret with emerald barrel!
                b.add_cylinder(Vec3::new(0.0, 0.0, -0.1), 1.8, 1.3, 1.45, 12, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 1.4, -0.1), 0.85, 0.55, 0.45, 10, p.glow);
                b.add_tube(Vec3::new(0.0, 0.85, 1.2), Vec3::new(0.0, 0.85, 6.6), 0.34, 0.22, 8, p.trim);
                b.add_box(Vec3::new(0.0, 0.85, 6.7), Vec3::new(0.45, 0.45, 0.65), p.glow);
                return Some(b.build());
            }
            UnitKind::Pillar => {
                // Aeon Obsidian sculpted pearl-gold heavy emerald Oblivion cannon turret!
                b.add_cylinder(Vec3::new(0.0, 0.0, -0.2), 2.5, 1.9, 1.9, 14, p.secondary);
                b.add_cylinder(Vec3::new(0.0, 1.85, -0.2), 1.3, 0.85, 0.65, 12, p.glow);
                b.add_tube(Vec3::new(0.0, 1.05, 1.6), Vec3::new(0.0, 1.05, 8.2), 0.56, 0.36, 10, p.trim);
                b.add_box(Vec3::new(0.0, 1.05, 8.3), Vec3::new(0.68, 0.68, 0.85), p.glow);
                return Some(b.build());
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Aeon Eruption / Oblivion Crescent-Cradle Crystal Emitter Turret!
                let s = match kind {
                    UnitKind::T3PointDefense => 1.32,
                    UnitKind::T2PointDefense => 1.16,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::new(0.0, 0.0, -0.2 * s), 2.8 * s, 2.2 * s, 2.4 * s, 14, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 1.45 * s, 1.4 * s, 3.6 * s), Vec3::new(0.75 * s, 1.2 * s, 6.4 * s), Quat::from_rotation_y(-side * 0.08), p.trim);
                }
                b.add_tube(Vec3::new(0.0, 1.4 * s, 0.6 * s), Vec3::new(0.0, 1.4 * s, 8.6 * s), 0.62 * s, 0.36 * s, 10, p.glow);
                return Some(b.build());
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Aeon Sculpted Pearl-Gold Emerald Oblivion Naval Turret!
                let s = match kind {
                    UnitKind::Battleship => 1.65,
                    UnitKind::Destroyer => 1.22,
                    _ => 1.0,
                };
                b.add_cylinder(Vec3::new(0.0, 0.0, -0.2 * s), 2.1 * s, 1.6 * s, 1.8 * s, 12, p.secondary);
                for side in [-0.72f32, 0.72] {
                    b.add_tube(Vec3::new(side * s, 1.0 * s, 1.2 * s), Vec3::new(side * s, 1.2 * s, 6.8 * s), 0.34 * s, 0.24 * s, 8, p.trim);
                    b.add_box(Vec3::new(side * s, 1.2 * s, 6.9 * s), Vec3::splat(0.38 * s), p.glow);
                }
                b.add_cylinder(Vec3::new(0.0, 1.8 * s, -0.2 * s), 1.0 * s, 0.6 * s, 0.55 * s, 10, p.glow);
                return Some(b.build());
            }
            _ => {}
        }
    }

    if faction == Faction::Seraphim {
        match kind {
            UnitKind::Striker => {
                // Seraphim Thaam ornate golden-bronze twin-prong resonant Tau cannon turret!
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.1), Vec2::new(3.2, 4.0), Vec2::new(2.0, 2.8), 1.45, Vec2::new(0.0, 0.3), p.secondary);
                b.add_box(Vec3::new(0.0, 1.45, 0.4), Vec3::new(1.1, 0.45, 1.4), cyan_glow);
                b.add_tube(Vec3::new(0.0, 0.85, 1.2), Vec3::new(0.0, 0.85, 6.4), 0.38, 0.24, 8, p.trim);
                b.add_box(Vec3::new(0.0, 0.85, 6.5), Vec3::new(0.45, 0.45, 0.6), p.glow);
                return Some(b.build());
            }
            UnitKind::Pillar => {
                // Seraphim Ilshavoh gilded twin-crest heavy resonant energy turret!
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(4.4, 5.2), Vec2::new(2.8, 3.6), 2.0, Vec2::new(0.0, 0.3), p.secondary);
                b.add_box(Vec3::new(0.0, 2.0, 0.2), Vec3::new(1.6, 0.55, 1.8), cyan_glow);
                for side in [-1.05f32, 1.05] {
                    b.add_tube(Vec3::new(side, 1.05, 1.4), Vec3::new(side, 1.05, 7.6), 0.40, 0.28, 8, p.trim);
                    b.add_box(Vec3::new(side, 1.05, 7.7), Vec3::new(0.48, 0.48, 0.65), p.glow);
                }
                return Some(b.build());
            }
            UnitKind::PointDefense | UnitKind::T2PointDefense | UnitKind::T3PointDefense => {
                // Seraphim Gilded Swept-Wing Temple Resonant Cannon Turret!
                let s = match kind {
                    UnitKind::T3PointDefense => 1.32,
                    UnitKind::T2PointDefense => 1.16,
                    _ => 1.0,
                };
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2 * s), Vec2::new(5.2 * s, 5.4 * s), Vec2::new(3.2 * s, 3.6 * s), 2.6 * s, Vec2::ZERO, p.secondary);
                for side in [-1.0f32, 1.0] {
                    b.add_rotated_box(Vec3::new(side * 2.4 * s, 1.6 * s, 1.0 * s), Vec3::new(1.2 * s, 0.9 * s, 5.4 * s), Quat::from_rotation_z(side * 0.30), p.trim);
                }
                b.add_tube(Vec3::new(0.0, 1.45 * s, 1.0 * s), Vec3::new(0.0, 1.45 * s, 8.8 * s), 0.62 * s, 0.38 * s, 8, cyan_glow);
                b.add_box(Vec3::new(0.0, 2.75 * s, 0.0), Vec3::new(1.6 * s, 0.7 * s, 2.0 * s), p.glow);
                return Some(b.build());
            }
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship => {
                // Seraphim Gilded Temple Resonant Naval Battery!
                let s = match kind {
                    UnitKind::Battleship => 1.65,
                    UnitKind::Destroyer => 1.22,
                    _ => 1.0,
                };
                b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2 * s), Vec2::new(3.8 * s, 4.2 * s), Vec2::new(2.4 * s, 2.8 * s), 1.9 * s, Vec2::ZERO, p.secondary);
                b.add_box(Vec3::new(0.0, 1.9 * s, 0.0), Vec3::new(1.3 * s, 0.5 * s, 1.5 * s), cyan_glow);
                for side in [-0.78f32, 0.78] {
                    b.add_tube(Vec3::new(side * s, 1.05 * s, 1.2 * s), Vec3::new(side * s, 1.25 * s, 6.8 * s), 0.36 * s, 0.25 * s, 8, p.trim);
                    b.add_box(Vec3::new(side * s, 1.25 * s, 6.9 * s), Vec3::splat(0.40 * s), p.glow);
                }
                return Some(b.build());
            }
            _ => {}
        }
    }

    match kind {
        UnitKind::Acu => {
            // Right heavy twin-coil Zephyr plasma cannon arm + left nano-lathe construction claw.
            b.add_tapered_box(Vec3::new(5.6, -1.2, 1.6), Vec2::new(2.4, 5.6), Vec2::new(2.0, 4.8), 2.4, Vec2::ZERO, p.dark);
            b.add_tube(Vec3::new(5.6, 0.1, 4.2), Vec3::new(5.6, 0.1, 10.6), 0.72, 0.56, 8, p.barrel);
            b.add_cylinder(Vec3::new(5.6, -0.3, 9.8), 0.95, 0.95, 0.9, 8, p.glow);
            // Left build arm with glowing claw emitter.
            b.add_tapered_box(Vec3::new(-5.6, -1.0, 1.4), Vec2::new(2.1, 4.8), Vec2::new(1.8, 4.2), 2.0, Vec2::ZERO, p.secondary);
            b.add_tube(Vec3::new(-5.6, 0.0, 3.6), Vec3::new(-5.6, 0.0, 7.2), 0.55, 0.42, 6, p.steel);
            b.add_box(Vec3::new(-5.6, 0.0, 7.6), Vec3::new(1.1, 1.1, 0.8), p.glow);
        }
        UnitKind::Striker => {
            // Beveled UEF tank turret + commander hatch + optic sensor + whip antenna + gauss cannon!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(3.6, 4.2), Vec2::new(2.7, 3.2), 1.65, Vec2::new(0.0, -0.2), p.secondary);
            b.add_cylinder(Vec3::new(-0.5, 1.65, -0.5), 0.7, 0.6, 0.45, 8, p.trim);
            b.add_box(Vec3::new(0.85, 1.55, 0.9), Vec3::new(0.55, 0.42, 0.6), p.glow);
            b.add_tube(Vec3::new(-1.1, 1.5, -1.6), Vec3::new(-1.35, 4.2, -2.1), 0.07, 0.03, 5, p.steel);
            b.add_tube(Vec3::new(0.0, 0.85, 1.6), Vec3::new(0.0, 0.85, 6.8), 0.36, 0.28, 8, p.barrel);
            b.add_tube(Vec3::new(0.0, 0.85, 6.4), Vec3::new(0.0, 0.85, 7.3), 0.44, 0.44, 8, p.steel);
        }
        UnitKind::Lobo => {
            // Sloped artillery trunnion + rear ammo bustle + long elevated cylindrical howitzer barrel!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.3), Vec2::new(3.2, 3.6), Vec2::new(2.5, 2.8), 1.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 0.9, -2.3), Vec3::new(2.6, 1.2, 1.2), p.trim);
            b.add_tube(Vec3::new(1.1, 1.4, -2.4), Vec3::new(1.3, 4.4, -2.9), 0.07, 0.03, 5, p.steel);
            let start = Vec3::new(0.0, 1.2, 0.4);
            let end = Vec3::new(0.0, 4.6, 5.8);
            let brake = Vec3::new(0.0, 5.2, 6.7);
            b.add_tube(start, end, 0.58, 0.44, 8, p.barrel);
            b.add_tube(end, brake, 0.68, 0.62, 8, p.dark);
            // Recoil cylinder below main tube.
            b.add_tube(start + Vec3::new(0.0, -0.5, 0.4), start.lerp(end, 0.55) + Vec3::new(0.0, -0.5, 0.2), 0.32, 0.28, 6, p.steel);
        }
        UnitKind::MechMarine => {
            // Sleek trapezoidal mech cockpit + glowing visor + twin cylindrical forearm gatlings!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.0), Vec2::new(2.3, 2.2), Vec2::new(1.8, 1.6), 2.1, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 1.25, 1.02), Vec3::new(1.4, 0.48, 0.25), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 1.45, 0.9, 0.2), Vec3::new(0.8, 0.9, 1.2), p.primary);
                b.add_tube(Vec3::new(side * 1.45, 0.75, 0.8), Vec3::new(side * 1.45, 0.75, 3.4), 0.26, 0.22, 6, p.barrel);
            }
        }
        UnitKind::PointDefense => {
            // Heavy armored DM1 plasma turret head + twin cylindrical cannons + glowing cooling fins!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.3), Vec2::new(5.4, 5.8), Vec2::new(4.2, 4.4), 2.8, Vec2::ZERO, p.secondary);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.15, 1.45, 2.0), Vec3::new(side * 1.15, 1.45, 8.8), 0.48, 0.38, 8, p.barrel);
                b.add_tube(Vec3::new(side * 1.15, 1.45, 8.2), Vec3::new(side * 1.15, 1.45, 9.3), 0.58, 0.54, 8, p.steel);
            }
            b.add_box(Vec3::new(0.0, 2.95, -0.6), Vec3::new(2.4, 0.65, 2.4), p.glow);
        }
        UnitKind::MobileAa => {
            // Archer elevated skyward quad-flak turret with glowing tracking optic!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(3.2, 3.4), Vec2::new(2.4, 2.6), 1.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 1.7, 0.4), Vec3::new(1.1, 0.45, 0.6), p.glow);
            for side in [-0.75f32, 0.75] {
                b.add_tube(Vec3::new(side, 1.1, 0.6), Vec3::new(side, 4.2, 4.4), 0.24, 0.20, 6, p.barrel);
                b.add_tube(Vec3::new(side * 1.35, 0.85, 0.4), Vec3::new(side * 1.35, 3.6, 3.8), 0.22, 0.18, 6, p.steel);
            }
        }
        UnitKind::AaTurret => {
            // T1 Static Anti-Air twin skyward flak autocannon turret + glowing target-lock dome!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(4.8, 5.0), Vec2::new(3.8, 4.0), 2.5, Vec2::ZERO, p.secondary);
            b.add_cylinder(Vec3::new(0.0, 2.5, -0.6), 1.3, 1.0, 0.9, 8, p.glow);
            for side in [-1.15f32, 1.15] {
                b.add_tube(Vec3::new(side, 1.6, 0.8), Vec3::new(side, 6.2, 6.0), 0.42, 0.32, 8, p.barrel);
                b.add_tube(Vec3::new(side, 5.7, 5.4), Vec3::new(side, 6.6, 6.5), 0.52, 0.48, 8, p.steel);
            }
        }
        UnitKind::Radar => {
            // Rotating curved parabolic radar dish + glowing receiver horn!
            b.add_box(Vec3::new(0.0, 0.8, -0.6), Vec3::new(2.4, 2.0, 2.0), p.primary);
            b.add_parabolic_dish(Vec3::new(0.0, 1.6, 0.4), 5.6, 1.8, -0.18, p.secondary, p.steel);
            b.add_tube(Vec3::new(0.0, 1.6, 0.4), Vec3::new(0.0, 2.3, 4.2), 0.25, 0.18, 6, p.dark);
            b.add_box(Vec3::new(0.0, 2.3, 4.3), Vec3::new(0.9, 0.9, 0.9), p.glow);
        }
        UnitKind::MassExtractor => {
            // Slowly spinning top industrial extractor derrick crown!
            b.add_cylinder(Vec3::ZERO, 1.8, 1.4, 3.6, 8, p.steel);
            b.add_box(Vec3::new(0.0, 3.2, 0.0), Vec3::new(8.0, 1.0, 1.4), p.secondary);
            b.add_box(Vec3::new(0.0, 3.2, 0.0), Vec3::new(1.4, 1.0, 8.0), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 3.7, 0.0), 1.3, 0.8, 1.1, 8, emerald_glow);
        }
        UnitKind::Frigate => {
            // Thunderhead forward twin-barrel armored naval deck cannon turret!
            b.add_tapered_box(
                Vec3::new(0.0, 0.0, -0.2),
                Vec2::new(3.4, 3.8),
                Vec2::new(2.5, 2.9),
                1.8,
                Vec2::ZERO,
                p.secondary,
            );
            b.add_box(Vec3::new(0.0, 1.85, -0.4), Vec3::new(1.5, 0.45, 1.2), p.glow);
            for side in [-0.72f32, 0.72] {
                b.add_tube(
                    Vec3::new(side, 1.05, 1.2),
                    Vec3::new(side, 1.25, 6.4),
                    0.34,
                    0.26,
                    8,
                    p.barrel,
                );
                b.add_tube(
                    Vec3::new(side, 1.24, 5.9),
                    Vec3::new(side, 1.26, 6.8),
                    0.42,
                    0.38,
                    8,
                    p.steel,
                );
            }
        }
        UnitKind::TorpedoLauncher => {
            // Rotating coastal quad-tube torpedo rack with glowing sonar targeting dome!
            b.add_tapered_box(
                Vec3::new(0.0, 0.0, -0.2),
                Vec2::new(4.8, 4.8),
                Vec2::new(3.8, 3.8),
                2.2,
                Vec2::ZERO,
                p.secondary,
            );
            b.add_cylinder(Vec3::new(0.0, 2.2, -0.4), 1.4, 1.0, 1.1, 8, p.glow);
            for side in [-1.55f32, -0.55, 0.55, 1.55] {
                b.add_tube(
                    Vec3::new(side, 1.2, -1.4),
                    Vec3::new(side, 1.2, 4.6),
                    0.38,
                    0.36,
                    8,
                    p.barrel,
                );
            }
        }
        UnitKind::Sonar => {
            // Rotating hydrophone & glowing teal sonar transmitter ring!
            b.add_box(Vec3::new(0.0, 0.4, 0.0), Vec3::new(7.4, 0.6, 0.9), p.secondary);
            b.add_box(Vec3::new(-3.6, 0.8, 0.0), Vec3::new(0.9, 1.6, 0.9), p.glow);
            b.add_box(Vec3::new(3.6, 0.8, 0.0), Vec3::new(0.9, 1.6, 0.9), p.glow);
        }
        UnitKind::Pillar => {
            // Pillar T2 Heavy Tank twin-barrel armored gauss turret with commander cupola & rear ammo bustle!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.4), Vec2::new(5.0, 5.8), Vec2::new(3.8, 4.4), 2.25, Vec2::new(0.0, -0.2), p.secondary);
            b.add_box(Vec3::new(0.0, 1.1, -3.2), Vec3::new(3.6, 1.4, 1.5), p.trim);
            b.add_cylinder(Vec3::new(-0.9, 2.25, -0.6), 0.95, 0.8, 0.6, 8, p.trim);
            b.add_box(Vec3::new(1.1, 2.1, 1.2), Vec3::new(0.75, 0.55, 0.75), p.glow);
            for side in [-0.85f32, 0.85] {
                b.add_tube(Vec3::new(side, 1.15, 2.2), Vec3::new(side, 1.15, 9.2), 0.46, 0.36, 8, p.barrel);
                b.add_tube(Vec3::new(side, 1.15, 8.6), Vec3::new(side, 1.15, 9.8), 0.56, 0.52, 8, p.steel);
            }
        }
        UnitKind::Mongoose => {
            // Mongoose T2 Gatling Bot armored cockpit, right multi-barrel Gatling rotary gun & left grenade launcher!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.0), Vec2::new(3.6, 3.4), Vec2::new(2.8, 2.5), 3.1, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 1.9, 1.55), Vec3::new(2.1, 0.65, 0.35), p.glow);
            // Right arm: heavy rotary tri-barrel Gatling cannon!
            b.add_box(Vec3::new(2.35, 1.35, 0.4), Vec3::new(1.2, 1.4, 2.0), p.primary);
            for (ox, oy) in [(0.0f32, 0.30), (-0.26, -0.18), (0.26, -0.18)] {
                b.add_tube(Vec3::new(2.35 + ox, 1.2 + oy, 1.4), Vec3::new(2.35 + ox, 1.2 + oy, 6.2), 0.18, 0.16, 6, p.barrel);
            }
            b.add_cylinder(Vec3::new(2.35, 0.9, 4.8), 0.55, 0.55, 0.5, 8, p.steel);
            // Left arm: armored fragmentation grenade pod!
            b.add_box(Vec3::new(-2.35, 1.5, 0.4), Vec3::new(1.3, 1.6, 2.4), p.trim);
            b.add_tube(Vec3::new(-2.35, 1.5, 1.6), Vec3::new(-2.35, 1.8, 4.4), 0.48, 0.44, 8, p.barrel);
        }
        UnitKind::Destroyer => {
            // Valiant T2 Destroyer heavy forward dual-barrel naval battleship turret!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 3.2), Vec2::new(5.2, 5.8), Vec2::new(4.0, 4.4), 2.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 2.7, 2.8), Vec3::new(2.2, 0.6, 1.6), p.glow);
            for side in [-1.15f32, 1.15] {
                b.add_tube(Vec3::new(side, 1.45, 5.6), Vec3::new(side, 1.85, 13.8), 0.52, 0.40, 8, p.barrel);
                b.add_tube(Vec3::new(side, 1.82, 13.0), Vec3::new(side, 1.90, 14.5), 0.62, 0.58, 8, p.steel);
            }
        }
        UnitKind::T2PointDefense => {
            // Triad T2 Heavy Point Defense tri-barrel high-velocity Gauss fortress turret!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.5), Vec2::new(7.4, 8.0), Vec2::new(5.8, 6.2), 3.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 4.0, -0.8), Vec3::new(3.4, 0.85, 3.4), p.glow);
            for side in [-1.75f32, 0.0, 1.75] {
                b.add_tube(Vec3::new(side, 1.95, 2.8), Vec3::new(side, 1.95, 12.6), 0.56, 0.44, 8, p.barrel);
                b.add_tube(Vec3::new(side, 1.95, 11.8), Vec3::new(side, 1.95, 13.4), 0.68, 0.64, 8, p.steel);
            }
        }
        UnitKind::TacticalMissileLauncher => {
            // Aloha T2 TML elevated tactical cruise missile launch rail + visible white/red-nose warhead!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.4), Vec2::new(6.2, 7.6), Vec2::new(4.8, 6.0), 2.4, Vec2::ZERO, p.secondary);
            let tail = Vec3::new(0.0, 2.0, -2.4);
            let nose = Vec3::new(0.0, 7.8, 4.2);
            b.add_tube(tail, nose, 1.05, 0.92, 10, p.steel);
            b.add_tube(nose, Vec3::new(0.0, 9.4, 6.0), 0.92, 0.15, 10, p.glow);
            // Side launch guide rails.
            for side in [-1.45f32, 1.45] {
                b.add_tube(Vec3::new(side, 1.8, -2.6), Vec3::new(side, 6.8, 3.2), 0.28, 0.24, 6, p.trim);
            }
        }
        UnitKind::T2MassExtractor => {
            // Spinning heavy T2 four-blade extractor crown + glowing emerald core spire!
            b.add_cylinder(Vec3::ZERO, 2.4, 1.9, 4.8, 8, p.steel);
            b.add_box(Vec3::new(0.0, 4.2, 0.0), Vec3::new(11.0, 1.4, 1.9), p.secondary);
            b.add_box(Vec3::new(0.0, 4.2, 0.0), Vec3::new(1.9, 1.4, 11.0), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 5.0, 0.0), 1.9, 1.1, 1.8, 8, emerald_glow);
        }
        UnitKind::ShieldGenerator => {
            // Slowly rotating glowing cyan emitter gyro rings at the spire crown!
            b.add_box(Vec3::new(0.0, 1.0, 0.0), Vec3::new(9.6, 0.85, 1.1), p.secondary);
            b.add_box(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.1, 0.85, 9.6), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 0.4, 0.0), 2.4, 1.6, 2.8, 10, p.glow);
        }
        UnitKind::MobileShield => {
            // Compact spinning cyan Parashield projector ring!
            b.add_box(Vec3::new(0.0, 0.7, -0.8), Vec3::new(5.2, 0.55, 0.75), p.secondary);
            b.add_box(Vec3::new(0.0, 0.7, -0.8), Vec3::new(0.75, 0.55, 5.2), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 0.3, -0.8), 1.3, 0.9, 1.9, 10, p.glow);
        }
        UnitKind::TacticalMissileDefense => {
            // Buzzkill rotating high-elevation anti-missile laser emitter & tracking lens!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(4.8, 5.2), Vec2::new(3.8, 4.0), 2.5, Vec2::ZERO, p.secondary);
            b.add_parabolic_dish(Vec3::new(0.0, 2.6, 0.8), 2.8, 0.9, -0.45, p.primary, p.steel);
            b.add_tube(Vec3::new(0.0, 2.4, 0.8), Vec3::new(0.0, 4.4, 4.0), 0.45, 0.28, 8, p.glow);
        }
        UnitKind::Titan => {
            // T3 Titan heavy armored assault mech torso, twin arm plasma cannons & glowing shield core!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.0), Vec2::new(4.8, 4.2), Vec2::new(5.6, 4.6), 4.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 2.6, 2.2), Vec3::new(2.8, 0.9, 0.45), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 3.6, 2.2, 0.0), Vec2::new(2.4, 3.6), Vec2::new(1.8, 2.8), 2.2, Vec2::ZERO, p.primary);
                b.add_tube(Vec3::new(side * 3.6, 1.5, 1.6), Vec3::new(side * 3.6, 1.5, 7.6), 0.44, 0.34, 8, p.barrel);
                b.add_box(Vec3::new(side * 3.6, 1.5, 7.4), Vec3::new(0.75, 0.75, 0.65), p.glow);
            }
        }
        UnitKind::Percival => {
            // T3 Percival hulking juggernaut fortress torso + colossal twin rail-cannon arms!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.4), Vec2::new(7.4, 6.8), Vec2::new(6.4, 5.6), 5.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 3.4, 3.0), Vec3::new(3.8, 1.1, 0.55), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tapered_box(Vec3::new(side * 5.2, 2.4, -0.2), Vec2::new(3.2, 5.4), Vec2::new(2.6, 4.6), 3.4, Vec2::ZERO, p.primary);
                b.add_tube(Vec3::new(side * 5.2, 2.0, 2.4), Vec3::new(side * 5.2, 2.0, 12.2), 0.72, 0.58, 8, p.barrel);
                b.add_tube(Vec3::new(side * 5.2, 2.0, 11.4), Vec3::new(side * 5.2, 2.0, 13.0), 0.88, 0.84, 8, p.steel);
            }
        }
        UnitKind::Battleship => {
            // Summit Class T3 Battleship twin forward triple-barrel 16-inch naval siege turrets!
            for (z_off, y_off) in [(11.5f32, 0.0f32), (3.8, 1.6)] {
                b.add_tapered_box(Vec3::new(0.0, y_off, z_off), Vec2::new(7.2, 7.8), Vec2::new(5.6, 6.0), 3.2, Vec2::ZERO, p.secondary);
                for side in [-1.65f32, 0.0, 1.65] {
                    b.add_tube(
                        Vec3::new(side, y_off + 1.8, z_off + 3.0),
                        Vec3::new(side, y_off + 2.6, z_off + 14.2),
                        0.58,
                        0.44,
                        8,
                        p.barrel,
                    );
                }
            }
        }
        UnitKind::T3MassExtractor => {
            b.add_cylinder(Vec3::ZERO, 3.0, 2.4, 5.8, 8, p.steel);
            b.add_box(Vec3::new(0.0, 5.0, 0.0), Vec3::new(14.2, 1.8, 2.4), p.secondary);
            b.add_box(Vec3::new(0.0, 5.0, 0.0), Vec3::new(2.4, 1.8, 14.2), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 6.0, 0.0), 2.4, 1.4, 2.4, 8, emerald_glow);
        }
        UnitKind::T3HeavyShield => {
            b.add_box(Vec3::new(0.0, 1.4, 0.0), Vec3::new(13.8, 1.1, 1.5), p.secondary);
            b.add_box(Vec3::new(0.0, 1.4, 0.0), Vec3::new(1.5, 1.1, 13.8), p.secondary);
            b.add_cylinder(Vec3::new(0.0, 0.5, 0.0), 3.4, 2.2, 3.8, 12, p.glow);
        }
        UnitKind::OmniSensor => {
            // Giant glowing rotating T3 Omni Sensor parabolic array!
            b.add_box(Vec3::new(0.0, 1.2, 0.0), Vec3::new(14.5, 1.0, 1.4), p.secondary);
            b.add_parabolic_dish(Vec3::new(-7.0, 2.2, 0.0), 4.6, 1.4, -0.2, p.primary, p.steel);
            b.add_parabolic_dish(Vec3::new(7.0, 2.2, 0.0), 4.6, 1.4, -0.2, p.primary, p.steel);
            b.add_cylinder(Vec3::new(0.0, 1.6, 0.0), 2.2, 1.0, 3.8, 10, p.glow);
        }
        UnitKind::Fatboy => {
            // 4 massive triple-barrel heavy artillery turrets mounted simultaneously on Fatboy's broad deck!
            for (sx, sz) in [(-10.6f32, -8.4), (10.6, -8.4), (-10.6, 8.4), (10.6, 8.4)] {
                b.add_tapered_box(Vec3::new(sx, 0.0, sz), Vec2::new(6.2, 6.8), Vec2::new(4.8, 5.2), 2.8, Vec2::ZERO, p.secondary);
                for barrel_x in [-1.35f32, 0.0, 1.35] {
                    b.add_tube(
                        Vec3::new(sx + barrel_x, 1.6, sz + 2.4),
                        Vec3::new(sx + barrel_x, 2.6, sz + 11.4),
                        0.48,
                        0.38,
                        8,
                        p.barrel,
                    );
                }
            }
        }
        UnitKind::T2AaFlak => {
            // Air Cleaner quad-barrel elevated heavy flak AA turret!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.4), Vec2::new(5.6, 5.8), Vec2::new(4.4, 4.6), 2.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 2.9, -0.4), Vec3::new(2.4, 0.7, 1.8), p.glow);
            for (sx, sy) in [(-1.45f32, 1.3), (1.45, 1.3), (-0.75, 2.2), (0.75, 2.2)] {
                b.add_tube(Vec3::new(sx, sy, 1.4), Vec3::new(sx, sy + 4.2, 6.8), 0.38, 0.28, 6, p.barrel);
            }
        }
        UnitKind::T3SamLauncher => {
            // Flayer T3 Heavy SAM turret: twin armored quad-missile launch pods + tracking dish!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.4), Vec2::new(6.2, 6.4), Vec2::new(4.8, 5.0), 3.0, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 3.4, 0.2), Vec3::new(2.2, 1.0, 1.6), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_rotated_box(
                    Vec3::new(side * 3.6, 3.2, 0.8),
                    Vec3::new(2.4, 2.4, 6.6),
                    Quat::from_rotation_x(-0.55),
                    p.primary,
                );
                b.add_rotated_box(
                    Vec3::new(side * 3.6, 4.9, 3.5),
                    Vec3::new(2.0, 2.0, 0.6),
                    Quat::from_rotation_x(-0.55),
                    p.glow,
                );
            }
        }
        UnitKind::T2MobileFlak => {
            // Sky Slammer dual heavy flak cannon turret!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.2), Vec2::new(4.4, 4.6), Vec2::new(3.4, 3.6), 2.0, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 2.1, 0.2), Vec3::new(1.5, 0.5, 1.0), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.1, 1.2, 1.2), Vec3::new(side * 1.1, 4.2, 5.8), 0.36, 0.28, 6, p.barrel);
                b.add_tube(Vec3::new(side * 1.1, 4.0, 5.4), Vec3::new(side * 1.1, 4.6, 6.4), 0.48, 0.44, 6, p.steel);
            }
        }
        UnitKind::T2Artillery => {
            // Klink Hammer heavy sloped siege turret + long elevated 14m howitzer barrel!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -1.0), Vec2::new(7.4, 8.6), Vec2::new(5.8, 6.8), 3.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 3.7, -2.0), Vec3::new(3.4, 0.8, 2.2), p.glow);
            let s = Vec3::new(0.0, 2.4, 1.4);
            let e = Vec3::new(0.0, 9.2, 12.6);
            b.add_tube(s, e, 0.92, 0.72, 10, p.barrel);
            b.add_tube(e, Vec3::new(0.0, 10.2, 14.4), 1.12, 1.02, 10, p.steel);
        }
        UnitKind::T3HeavyArtillery => {
            // Duke colossal strategic artillery turret + twin recoil dampeners + 24m rail-cannon!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -1.6), Vec2::new(11.0, 13.6), Vec2::new(8.8, 10.6), 5.6, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 5.8, -3.4), Vec3::new(5.0, 1.1, 3.4), p.glow);
            let s = Vec3::new(0.0, 3.6, 2.2);
            let e = Vec3::new(0.0, 14.5, 20.6);
            b.add_tube(s, e, 1.45, 1.10, 12, p.barrel);
            b.add_tube(e, Vec3::new(0.0, 16.0, 23.2), 1.72, 1.56, 12, p.steel);
            for side in [-1.8f32, 1.8] {
                b.add_tube(
                    Vec3::new(side, 2.4, 2.6),
                    Vec3::new(side, 8.2, 12.0),
                    0.55,
                    0.48,
                    8,
                    p.steel,
                );
            }
        }
        UnitKind::T3PointDefense => {
            // Ravager heavy wide armored turret house + twin massive Gauss rail-cannons!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.8), Vec2::new(8.2, 9.2), Vec2::new(6.4, 7.4), 4.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 4.3, -1.6), Vec3::new(3.8, 0.9, 2.6), p.glow);
            for side in [-1.0f32, 1.0] {
                b.add_box(Vec3::new(side * 2.2, 2.1, 3.6), Vec3::new(1.5, 1.7, 3.4), p.primary);
                b.add_tube(Vec3::new(side * 2.2, 2.1, 4.6), Vec3::new(side * 2.2, 2.1, 13.8), 0.72, 0.56, 10, p.barrel);
                b.add_tube(Vec3::new(side * 2.2, 2.1, 12.8), Vec3::new(side * 2.2, 2.1, 14.6), 0.92, 0.86, 10, p.steel);
                b.add_box(Vec3::new(side * 2.2, 2.8, 9.2), Vec3::new(0.55, 0.4, 4.2), p.glow);
            }
        }
        UnitKind::MobileMissileLauncher => {
            // Flapjack elevated 6-cell tactical missile pod!
            b.add_rotated_box(
                Vec3::new(0.0, 2.4, 0.0),
                Vec3::new(3.8, 2.6, 6.2),
                Quat::from_rotation_x(-0.42),
                p.secondary,
            );
            b.add_rotated_box(
                Vec3::new(0.0, 3.6, 2.9),
                Vec3::new(3.2, 2.0, 0.5),
                Quat::from_rotation_x(-0.42),
                p.glow,
            );
        }
        UnitKind::MobileHeavyArtillery => {
            // Demolisher armored heavy siege breech + elevated 12m artillery cannon!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -0.8), Vec2::new(5.8, 6.8), Vec2::new(4.6, 5.4), 2.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 2.9, -1.6), Vec3::new(2.6, 0.65, 1.8), p.glow);
            let s = Vec3::new(0.0, 1.8, 1.0);
            let e = Vec3::new(0.0, 7.6, 10.6);
            b.add_tube(s, e, 0.78, 0.60, 10, p.barrel);
            b.add_tube(e, Vec3::new(0.0, 8.4, 12.2), 0.96, 0.88, 10, p.steel);
        }
        UnitKind::Cruiser => {
            // Governor aft heavy SAM & defense turret!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -8.8), Vec2::new(4.4, 5.0), Vec2::new(3.4, 3.8), 2.2, Vec2::ZERO, p.secondary);
            for side in [-1.0f32, 1.0] {
                b.add_tube(Vec3::new(side * 1.1, 1.4, -7.8), Vec3::new(side * 1.1, 4.2, -3.6), 0.38, 0.30, 6, p.barrel);
            }
            b.add_box(Vec3::new(0.0, 2.3, -8.8), Vec3::new(1.8, 0.6, 1.6), p.glow);
        }
        UnitKind::Mavor => {
            // Mavor colossal rotating armored citadel gun-house + 36m sky-piercing electromagnetic megacannon!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -3.0), Vec2::new(15.6, 20.0), Vec2::new(12.2, 15.6), 8.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 8.6, -5.0), Vec3::new(7.4, 1.6, 5.2), p.glow);
            let s = Vec3::new(0.0, 5.6, 3.0);
            let e = Vec3::new(0.0, 22.8, 32.0);
            b.add_tube(s, e, 2.25, 1.68, 14, p.barrel);
            b.add_tube(e, Vec3::new(0.0, 25.0, 35.8), 2.65, 2.40, 14, p.steel);
            // Glowing twin electromagnetic rail accelerators flanking the megacannon!
            for side in [-2.8f32, 2.8] {
                b.add_tube(
                    Vec3::new(side, 4.2, 3.4),
                    Vec3::new(side, 16.4, 23.6),
                    0.78,
                    0.66,
                    8,
                    p.steel,
                );
                b.add_tube(
                    Vec3::new(side, 5.4, 4.2),
                    Vec3::new(side, 14.8, 19.6),
                    0.35,
                    0.35,
                    6,
                    p.glow,
                );
            }
        }
        UnitKind::Sacu => {
            // Support ACU right heavy plasma cannon arm + left nano-lathe build arm!
            b.add_tapered_box(Vec3::new(5.0, -1.0, 1.4), Vec2::new(2.2, 5.0), Vec2::new(1.8, 4.2), 2.2, Vec2::ZERO, p.dark);
            b.add_tube(Vec3::new(5.0, 0.1, 3.6), Vec3::new(5.0, 0.1, 9.6), 0.65, 0.50, 8, p.barrel);
            b.add_cylinder(Vec3::new(5.0, -0.2, 8.8), 0.85, 0.85, 0.8, 8, p.glow);
            b.add_tapered_box(Vec3::new(-5.0, -0.8, 1.2), Vec2::new(1.9, 4.4), Vec2::new(1.6, 3.8), 1.9, Vec2::ZERO, p.secondary);
            b.add_tube(Vec3::new(-5.0, 0.0, 3.2), Vec3::new(-5.0, 0.0, 6.6), 0.50, 0.40, 6, p.steel);
            b.add_box(Vec3::new(-5.0, 0.0, 7.0), Vec3::new(1.0, 1.0, 0.7), p.glow);
        }
        UnitKind::Atlantis => {
            // Atlantis carrier quad deck AA SAM batteries flanking the flight deck!
            for (sx, sz) in [(-8.6f32, 10.0), (-8.6, -12.0)] {
                b.add_tapered_box(Vec3::new(sx, 0.0, sz), Vec2::new(3.6, 4.2), Vec2::new(2.8, 3.2), 2.0, Vec2::ZERO, p.secondary);
                for bx in [-0.75f32, 0.75] {
                    b.add_tube(Vec3::new(sx + bx, 1.3, sz + 0.8), Vec3::new(sx + bx, 3.8, sz + 4.8), 0.32, 0.25, 6, p.barrel);
                }
            }
        }
        UnitKind::NovaxCenter => {
            // Rotating orbital telemetry dish crowning the Novax Center!
            b.add_cylinder(Vec3::new(0.0, 0.0, 0.0), 4.6, 3.2, 1.8, 10, p.secondary);
            b.add_rotated_box(Vec3::new(0.0, 3.2, 0.8), Vec3::new(9.2, 5.4, 0.8), Quat::from_rotation_x(-0.48), p.primary);
            b.add_cylinder(Vec3::new(0.0, 4.0, 2.2), 1.2, 0.4, 2.8, 8, p.glow);
        }
        UnitKind::Monkeylord => {
            // Monkeylord armored dorsal turret housing + colossal Heavy Microwave Laser focal lens + twin AA pods!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -1.0), Vec2::new(11.0, 14.5), Vec2::new(8.2, 10.5), 5.6, Vec2::new(0.0, 1.2), p.secondary);
            // Giant glowing crimson Microwave Laser emitter barrel!
            b.add_tube(Vec3::new(0.0, 2.2, 4.0), Vec3::new(0.0, 2.2, 13.5), 2.4, 1.8, 12, p.dark);
            b.add_cylinder(Vec3::new(0.0, 1.6, 13.5), 2.1, 2.1, 1.4, 12, p.glow);
            // Twin dorsal anti-air electron autocannons!
            for side in [-4.6f32, 4.6] {
                b.add_tapered_box(Vec3::new(side, 4.4, -2.5), Vec2::new(2.6, 4.2), Vec2::new(2.0, 3.2), 2.2, Vec2::ZERO, p.trim);
                b.add_tube(Vec3::new(side, 5.6, -1.0), Vec3::new(side, 7.6, 5.5), 0.45, 0.34, 6, p.barrel);
            }
        }
        UnitKind::Megalith => {
            // Megalith heavy armored dreadnought turret + twin colossal Proton Cannons!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -1.8), Vec2::new(15.2, 18.0), Vec2::new(11.4, 13.5), 6.8, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 7.0, -2.0), Vec3::new(6.8, 1.4, 6.2), p.glow);
            for side in [-4.4f32, 4.4] {
                b.add_tube(Vec3::new(side, 3.2, 4.0), Vec3::new(side, 4.4, 21.5), 1.65, 1.25, 10, p.barrel);
                b.add_tube(Vec3::new(side, 4.2, 20.0), Vec3::new(side, 4.6, 22.8), 1.95, 1.80, 10, p.trim);
                b.add_box(Vec3::new(side, 4.8, 12.0), Vec3::new(1.2, 0.9, 10.5), p.glow);
            }
        }
        UnitKind::Scathis => {
            // Scathis colossal rotating rapid-fire triple-barrel Gatling artillery drum!
            b.add_tapered_box(Vec3::new(0.0, 0.0, -2.5), Vec2::new(13.8, 17.5), Vec2::new(10.8, 13.5), 7.2, Vec2::ZERO, p.secondary);
            b.add_box(Vec3::new(0.0, 7.4, -3.5), Vec3::new(6.6, 1.6, 4.8), p.glow);
            // Triple clustered skyward rapid-fire siege barrels!
            for (bx, by) in [(-2.4f32, 0.0), (2.4, 0.0), (0.0, 2.2)] {
                let s = Vec3::new(bx, 4.2 + by, 2.8);
                let e = Vec3::new(bx, 18.2 + by, 23.5);
                b.add_tube(s, e, 1.25, 0.96, 10, p.barrel);
                b.add_tube(e, Vec3::new(bx, 19.6 + by, 25.8), 1.50, 1.38, 10, p.trim);
            }
            // Glowing crimson drum-loader bands!
            b.add_tube(Vec3::new(0.0, 8.8, 9.6), Vec3::new(0.0, 10.8, 12.6), 4.0, 3.8, 12, p.glow);
        }
        UnitKind::GalacticColossus => {
            // Galactic Colossus rotating sculpted white-gold cyclops head + blinding emerald Phason Eye lens!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.4), Vec2::new(7.4, 7.8), Vec2::new(5.2, 6.0), 5.6, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 5.6, 0.0), Vec2::new(5.6, 5.2), Vec2::new(2.4, 3.2), 2.8, Vec2::ZERO, p.trim);
            b.add_cylinder(Vec3::new(0.0, 2.8, 4.0), 2.1, 2.1, 1.4, 12, p.glow);
        }
        UnitKind::Tempest => {
            // Tempest colossal central Oblivion Plasma Cannon dome!
            b.add_cylinder(Vec3::new(0.0, 0.0, -2.0), 10.8, 8.2, 4.6, 12, p.primary);
            b.add_tube(Vec3::new(0.0, 2.8, 3.0), Vec3::new(0.0, 6.4, 18.5), 2.8, 1.9, 12, p.trim);
            b.add_cylinder(Vec3::new(0.0, 6.4, 18.8), 2.1, 2.1, 1.8, 12, p.glow);
        }
        UnitKind::Paragon => {
            // Paragon continuously spinning twin golden quantum gyroscope rings!
            for i in 0..12 {
                let ang = i as f32 * (std::f32::consts::TAU / 12.0);
                let next = (i + 1) as f32 * (std::f32::consts::TAU / 12.0);
                let r = 10.5f32;
                b.add_tube(
                    Vec3::new(ang.cos() * r, 0.0, ang.sin() * r),
                    Vec3::new(next.cos() * r, 0.0, next.sin() * r),
                    0.75,
                    0.75,
                    6,
                    p.trim,
                );
                let r2 = 8.4f32;
                b.add_tube(
                    Vec3::new(ang.cos() * r2, ang.sin() * r2 * 0.65, ang.sin() * r2 * 0.75),
                    Vec3::new(next.cos() * r2, next.sin() * r2 * 0.65, next.sin() * r2 * 0.75),
                    0.55,
                    0.55,
                    6,
                    p.glow,
                );
            }
        }
        UnitKind::Ythotha => {
            // Ythotha rotating alien horned head crest + glowing golden-cyan optical prism!
            b.add_tapered_box(Vec3::new(0.0, 0.0, 0.4), Vec2::new(6.8, 7.2), Vec2::new(4.4, 5.4), 5.8, Vec2::ZERO, p.secondary);
            b.add_tapered_box(Vec3::new(0.0, 5.8, -0.4), Vec2::new(4.8, 4.4), Vec2::new(1.8, 2.2), 3.6, Vec2::ZERO, p.trim);
            b.add_box(Vec3::new(0.0, 2.8, 3.8), Vec3::new(2.8, 1.8, 1.2), p.glow);
        }
        UnitKind::YolonaOss => {
            // Yolona Oss continuously spinning golden Quantum Rift crown ring!
            for i in 0..12 {
                let ang = i as f32 * (std::f32::consts::TAU / 12.0);
                let next = (i + 1) as f32 * (std::f32::consts::TAU / 12.0);
                let r = 9.2f32;
                b.add_tube(
                    Vec3::new(ang.cos() * r, 0.0, ang.sin() * r),
                    Vec3::new(next.cos() * r, 0.0, next.sin() * r),
                    0.95,
                    0.95,
                    6,
                    p.glow,
                );
            }
        }
        UnitKind::Hovatham => {
            // Hovatham rotating twin heavy golden Seraphim plasma siege turret!
            b.add_cylinder(Vec3::new(0.0, 0.0, -1.0), 10.2, 7.8, 4.8, 12, p.secondary);
            b.add_box(Vec3::new(0.0, 5.0, -1.5), Vec3::new(5.4, 1.2, 4.8), p.glow);
            for side in [-3.4f32, 3.4] {
                b.add_tube(Vec3::new(side, 2.8, 3.0), Vec3::new(side, 5.4, 19.5), 1.6, 1.15, 10, p.trim);
                b.add_cylinder(Vec3::new(side, 5.4, 20.0), 1.4, 1.4, 1.4, 10, p.glow);
            }
        }
        _ => return None,
    }

    Some(b.build())
}

/// Layered fractured basalt boulder formation with moss caps & glowing emerald mass-ore veins.
pub fn build_rock_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let stone = [0.38, 0.40, 0.44, 1.0];
    let dark_stone = [0.24, 0.26, 0.30, 1.0];
    let moss_stone = [0.28, 0.36, 0.25, 1.0];
    let ore = [0.22, 0.95, 0.50, 1.0];
    b.add_cylinder(Vec3::ZERO, 5.4, 2.6, 4.6, 7, stone);
    b.add_cylinder(Vec3::new(0.2, 3.8, -0.1), 2.7, 1.3, 1.3, 7, moss_stone);
    b.add_rotated_box(
        Vec3::new(2.3, 1.7, 1.3),
        Vec3::new(4.6, 3.4, 3.9),
        Quat::from_rotation_y(0.55) * Quat::from_rotation_z(0.14),
        dark_stone,
    );
    b.add_rotated_box(
        Vec3::new(-2.1, 1.3, -1.6),
        Vec3::new(3.6, 2.6, 3.4),
        Quat::from_rotation_y(-0.42) * Quat::from_rotation_x(0.10),
        dark_stone,
    );
    b.add_rotated_box(
        Vec3::new(-1.5, 0.9, 2.4),
        Vec3::new(2.8, 1.8, 2.4),
        Quat::from_rotation_y(1.1),
        stone,
    );
    b.add_box(Vec3::new(-0.6, 4.1, 0.5), Vec3::new(1.7, 1.1, 1.4), ore);
    b.build()
}

/// Five-tier asymmetric highland conifer tree with weathered trunk & sunlit needle crown.
pub fn build_tree_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let trunk = [0.28, 0.20, 0.13, 1.0];
    let pine_deep = [0.08, 0.22, 0.11, 1.0];
    let pine_low = [0.11, 0.28, 0.13, 1.0];
    let pine_mid = [0.15, 0.34, 0.16, 1.0];
    let pine_high = [0.19, 0.40, 0.18, 1.0];
    let pine_tip = [0.23, 0.45, 0.20, 1.0];
    b.add_cylinder(Vec3::ZERO, 1.15, 0.58, 4.4, 6, trunk);
    b.add_cylinder(Vec3::new(0.15, 2.6, -0.10), 5.4, 1.3, 3.4, 9, pine_deep);
    b.add_cylinder(Vec3::new(-0.18, 4.6, 0.15), 4.6, 1.0, 3.3, 9, pine_low);
    b.add_cylinder(Vec3::new(0.12, 6.7, 0.08), 3.7, 0.8, 3.2, 8, pine_mid);
    b.add_cylinder(Vec3::new(-0.08, 8.7, -0.10), 2.7, 0.45, 2.9, 8, pine_high);
    b.add_cylinder(Vec3::new(0.0, 10.6, 0.0), 1.6, 0.08, 2.5, 7, pine_tip);
    b.build()
}

/// Detailed charred battlefield tank/bot wreck with broken hull & pulsing glowing HDR ember core.
pub fn build_wreck_mesh() -> Mesh {
    let mut b = MeshBuilder::new();
    let char_dark = [0.13, 0.12, 0.12, 1.0];
    let rust = [0.28, 0.20, 0.15, 1.0];
    // Alpha = 0.18 drives pulsing molten orange HDR ember bloom via `UnitArmorMaterial`!
    let ember = [1.0, 0.36, 0.06, 0.18];
    b.add_rotated_box(
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(5.4, 1.9, 6.6),
        Quat::from_rotation_z(0.16) * Quat::from_rotation_y(0.35),
        char_dark,
    );
    b.add_rotated_box(
        Vec3::new(0.9, 2.1, -0.5),
        Vec3::new(2.8, 1.3, 3.2),
        Quat::from_rotation_x(-0.24) * Quat::from_rotation_y(0.85),
        rust,
    );
    // Bent snapped gun barrel protruding from shattered turret.
    b.add_tube(Vec3::new(1.1, 2.2, 0.8), Vec3::new(2.6, 1.4, 3.8), 0.32, 0.26, 6, char_dark);
    b.add_box(Vec3::new(-0.6, 1.9, 0.4), Vec3::new(1.3, 0.55, 1.3), ember);
    b.build()
}
