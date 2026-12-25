use crate::terrain_material::{WaterBiomeParams, WaterExtension, WaterMaterial};
use bevy::image::ImageSampler;
use bevy::pbr::{ExtendedMaterial, NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{
    BiomeTheme, DepositKind, TeamIntel, TerrainMap, DEFAULT_MAP_SIZE_M, INTEL_GRID_SIZE,
};

/// High-resolution procedural terrain albedo + live fog-of-war + battle crater texture (10 m/pixel).
pub const TERRAIN_TEX_SIZE: usize = 512;

/// Water surface elevation (meters) filling map oceans, rivers, and crater basins.
pub const WATER_LEVEL_M: f32 = 19.2;

/// Marker on the atmospheric Sky Dome so lighting/weather presets can tint it cleanly.
#[derive(Component)]
pub struct SkyDome;

/// Marker on cosmetic pine trees for lightweight gentle wind sway near the tactical camera!
#[derive(Component)]
pub struct WindSwayTree {
    pub base_yaw: f32,
    pub phase: f32,
}

/// Marker on map-specific spawned entities (deposit pads & cosmetic scenery) for instant map switching!
#[derive(Component)]
pub struct MapSceneryEntity;

/// Build a smooth-shaded 3D heightmap terrain mesh with explicit tangents for PBR normal mapping.
///
/// Vertex color is pure white so the full 512×512 detailed albedo + live Fog-of-War texture
/// drives crisp 10 m-per-texel ground visuals without double-darkening.
pub fn build_terrain_mesh(terrain: &TerrainMap) -> Mesh {
    let w = terrain.width_cells;
    let h = terrain.height_cells;
    let stride = w + 1;
    let cs = terrain.cell_size_m as f32;

    let vert_count = stride * (h + 1);
    let mut positions = Vec::with_capacity(vert_count);
    let mut normals = Vec::with_capacity(vert_count);
    let mut tangents = Vec::with_capacity(vert_count);
    let mut uvs = Vec::with_capacity(vert_count);

    for vz in 0..=h {
        for vx in 0..=w {
            let x = vx as f32 * cs;
            let z = vz as f32 * cs;
            let y = terrain.vertex_height(vx, vz).to_f32();
            positions.push([x, y, z]);
            uvs.push([vx as f32 / w as f32, vz as f32 / h as f32]);

            let h_l = terrain.vertex_height(vx.saturating_sub(1), vz).to_f32();
            let h_r = terrain.vertex_height((vx + 1).min(w), vz).to_f32();
            let h_d = terrain.vertex_height(vx, vz.saturating_sub(1)).to_f32();
            let h_u = terrain.vertex_height(vx, (vz + 1).min(h)).to_f32();
            let normal = Vec3::new(h_l - h_r, 2.0 * cs, h_d - h_u).normalize();
            normals.push(normal.to_array());

            let t_vec = (Vec3::X - normal * normal.x).normalize_or_zero();
            tangents.push([t_vec.x, t_vec.y, t_vec.z, 1.0]);
        }
    }

    let mut indices = Vec::with_capacity(w * h * 6);
    for cz in 0..h {
        for cx in 0..w {
            let i00 = (cz * stride + cx) as u32;
            let i10 = i00 + 1;
            let i01 = ((cz + 1) * stride + cx) as u32;
            let i11 = i01 + 1;
            indices.push(i00);
            indices.push(i01);
            indices.push(i10);
            indices.push(i10);
            indices.push(i01);
            indices.push(i11);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Physically deform the 3D terrain mesh vertices into a real recessed impact crater with a raised
/// rim lip and recomputed smooth normals (purely visual — never touches deterministic `sim_core`!).
pub fn deform_terrain_crater(
    mesh: &mut Mesh,
    terrain: &TerrainMap,
    wx: f32,
    wz: f32,
    radius_m: f32,
    depth_m: f32,
) {
    let w = terrain.width_cells;
    let h = terrain.height_cells;
    let stride = w + 1;
    let cs = terrain.cell_size_m as f32;
    let outer_r = radius_m * 1.38;

    let vx0 = (((wx - outer_r) / cs).floor() as isize).clamp(1, (w - 1) as isize) as usize;
    let vx1 = (((wx + outer_r) / cs).ceil() as isize).clamp(1, (w - 1) as isize) as usize;
    let vz0 = (((wz - outer_r) / cs).floor() as isize).clamp(1, (h - 1) as isize) as usize;
    let vz1 = (((wz + outer_r) / cs).ceil() as isize).clamp(1, (h - 1) as isize) as usize;

    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    else {
        return;
    };

    for vz in vz0..=vz1 {
        for vx in vx0..=vx1 {
            let px = vx as f32 * cs;
            let pz = vz as f32 * cs;
            let d = ((px - wx).powi(2) + (pz - wz).powi(2)).sqrt();
            if d >= outer_r {
                continue;
            }
            let idx = vz * stride + vx;
            let orig_y = terrain.vertex_height(vx, vz).to_f32();
            let delta = if d < radius_m {
                let t = (d / radius_m).clamp(0.0, 1.0);
                let bowl = (t * std::f32::consts::FRAC_PI_2).cos().powi(2);
                -depth_m * bowl
            } else {
                let t = ((d - radius_m) / (outer_r - radius_m)).clamp(0.0, 1.0);
                let rim = (t * std::f32::consts::PI).sin();
                depth_m * 0.22 * rim
            };
            // Keep craters natural and prevent dry-land battles from digging below the global ocean plane!
            let min_y = if orig_y > WATER_LEVEL_M + 0.5 {
                (orig_y - 4.5).max(WATER_LEVEL_M + 1.2)
            } else {
                orig_y - 4.5
            };
            let max_y = orig_y + 1.8;
            positions[idx][1] = (positions[idx][1] + delta).clamp(min_y, max_y);
        }
    }

    // Snapshot updated heights in affected neighborhood + 1-ring border to recompute smooth normals.
    let nx0 = vx0.saturating_sub(1);
    let nx1 = (vx1 + 1).min(w);
    let nz0 = vz0.saturating_sub(1);
    let nz1 = (vz1 + 1).min(h);
    let mut updated_normals: Vec<(usize, [f32; 3])> =
        Vec::with_capacity((nx1 - nx0 + 1) * (nz1 - nz0 + 1));

    for vz in nz0..=nz1 {
        for vx in nx0..=nx1 {
            let h_l = positions[vz * stride + vx.saturating_sub(1)][1];
            let h_r = positions[vz * stride + (vx + 1).min(w)][1];
            let h_d = positions[vz.saturating_sub(1) * stride + vx][1];
            let h_u = positions[(vz + 1).min(h) * stride + vx][1];
            let n = Vec3::new(h_l - h_r, 2.0 * cs, h_d - h_u).normalize();
            updated_normals.push((vz * stride + vx, n.to_array()));
        }
    }

    if let Some(VertexAttributeValues::Float32x3(normals)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL)
    {
        for (idx, n) in updated_normals {
            normals[idx] = n;
        }
    }
}

/// Restore all terrain mesh vertices & normals cleanly back to pristine heights on match restart.
pub fn restore_terrain_mesh(mesh: &mut Mesh, terrain: &TerrainMap) {
    *mesh = build_terrain_mesh(terrain);
}

/// Pre-bake a rich 512×512 Supreme Commander terrain albedo map themed to the selected `BiomeTheme`
/// (Temperate Highland, Volcanic Obsidian & Lava, Arctic Tundra & Ice, or Desert Mesa).
pub fn build_terrain_base_albedo(terrain: &TerrainMap, biome: BiomeTheme) -> Vec<[u8; 3]> {
    let size = TERRAIN_TEX_SIZE;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let half = map_f * 0.5;
    let mut rgb = vec![[50u8, 66, 48]; size * size];

    for tz in 0..size {
        for tx in 0..size {
            let wx = (tx as f32 + 0.5) / size as f32 * map_f;
            let wz = (tz as f32 + 0.5) / size as f32 * map_f;

            let y = terrain.sample_height_f32(wx, wz);
            let hl = terrain.sample_height_f32((wx - 12.0).max(0.0), wz);
            let hr = terrain.sample_height_f32((wx + 12.0).min(map_f - 1.0), wz);
            let hd = terrain.sample_height_f32(wx, (wz - 12.0).max(0.0));
            let hu = terrain.sample_height_f32(wx, (wz + 12.0).min(map_f - 1.0));
            let normal = Vec3::new(hl - hr, 24.0, hd - hu).normalize();
            let steep = 1.0 - normal.y;

            // Multi-octave deterministic procedural terrain noise.
            let n_fine = smooth_noise(wx * 0.035, wz * 0.035);
            let n_mid = smooth_noise(wx * 0.011, wz * 0.011);
            let n_macro = smooth_noise(wx * 0.0032, wz * 0.0032);
            let strata = ((y * 0.22 + n_mid * 2.5).sin() * 0.5 + 0.5) * 0.14;

            // Base biome color by slope & elevation (calibrated for HDR + TonyMcMapface tonemapping).
            let mut col = match biome {
                BiomeTheme::Temperate => {
                    if steep > 0.16 {
                        let v = 0.30 + strata + (n_fine - 0.5) * 0.07;
                        Vec3::new(v * 0.98, v * 0.96, v * 1.03)
                    } else if steep > 0.065 {
                        let v = 0.40 + strata * 0.45 + (n_fine - 0.5) * 0.07;
                        Vec3::new(v * 1.10, v * 1.00, v * 0.86)
                    } else if y > 88.0 {
                        let v = 0.46 + (n_mid - 0.5) * 0.07 + (n_fine - 0.5) * 0.05;
                        Vec3::new(v * 1.04, v * 1.00, v * 0.92)
                    } else {
                        let dry = (n_macro * 0.6 + n_mid * 0.4).clamp(0.0, 1.0);
                        let grass = Vec3::new(0.24, 0.38, 0.21);
                        let moss = Vec3::new(0.34, 0.39, 0.23);
                        let soil = Vec3::new(0.38, 0.34, 0.26);
                        let base = grass
                            .lerp(moss, dry)
                            .lerp(soil, ((n_fine - 0.55) * 1.3).clamp(0.0, 0.42));
                        base + Vec3::splat((n_fine - 0.5) * 0.04)
                    }
                }
                BiomeTheme::Volcanic => {
                    if steep > 0.16 {
                        let v = 0.16 + strata * 0.70 + (n_fine - 0.5) * 0.05;
                        Vec3::new(v * 1.06, v * 0.92, v * 0.95)
                    } else if steep > 0.065 {
                        let v = 0.24 + strata * 0.45 + (n_fine - 0.5) * 0.05;
                        Vec3::new(v * 1.24, v * 0.88, v * 0.74)
                    } else if y > 88.0 {
                        let v = 0.26 + (n_mid - 0.5) * 0.06;
                        Vec3::new(v * 1.15, v * 0.95, v * 0.88)
                    } else {
                        let ash = Vec3::new(0.20, 0.18, 0.19);
                        let basalt = Vec3::new(0.26, 0.21, 0.19);
                        let ember = Vec3::new(0.34, 0.22, 0.16);
                        let dry = (n_macro * 0.6 + n_mid * 0.4).clamp(0.0, 1.0);
                        ash.lerp(basalt, dry)
                            .lerp(ember, ((n_fine - 0.58) * 1.4).clamp(0.0, 0.45))
                    }
                }
                BiomeTheme::Tundra => {
                    if steep > 0.16 {
                        let v = 0.32 + strata * 0.85 + (n_fine - 0.5) * 0.06;
                        Vec3::new(v * 0.84, v * 0.96, v * 1.15)
                    } else if steep > 0.065 {
                        let v = 0.48 + strata * 0.45 + (n_fine - 0.5) * 0.05;
                        Vec3::new(v * 0.88, v * 0.96, v * 1.08)
                    } else if y > 88.0 {
                        let v = 0.72 + (n_mid - 0.5) * 0.06;
                        Vec3::new(v * 0.95, v * 0.98, v * 1.04)
                    } else {
                        let snow = Vec3::new(0.64, 0.71, 0.78);
                        let drift = Vec3::new(0.54, 0.62, 0.72);
                        let frost = Vec3::new(0.46, 0.55, 0.65);
                        let dry = (n_macro * 0.6 + n_mid * 0.4).clamp(0.0, 1.0);
                        snow.lerp(drift, dry)
                            .lerp(frost, ((n_fine - 0.55) * 1.3).clamp(0.0, 0.40))
                    }
                }
                BiomeTheme::Desert => {
                    if steep > 0.16 {
                        let v = 0.44 + strata * 1.05 + (n_fine - 0.5) * 0.07;
                        Vec3::new(v * 1.18, v * 0.68, v * 0.46)
                    } else if steep > 0.065 {
                        let v = 0.52 + strata * 0.55 + (n_fine - 0.5) * 0.06;
                        Vec3::new(v * 1.15, v * 0.78, v * 0.52)
                    } else if y > 88.0 {
                        let v = 0.58 + (n_mid - 0.5) * 0.07;
                        Vec3::new(v * 1.10, v * 0.88, v * 0.64)
                    } else {
                        let sand = Vec3::new(0.58, 0.47, 0.30);
                        let dune = Vec3::new(0.64, 0.52, 0.34);
                        let ochre = Vec3::new(0.52, 0.35, 0.22);
                        let dry = (n_macro * 0.6 + n_mid * 0.4).clamp(0.0, 1.0);
                        sand.lerp(dune, dry)
                            .lerp(ochre, ((n_fine - 0.55) * 1.3).clamp(0.0, 0.40))
                    }
                }
            };

            let road_col = match biome {
                BiomeTheme::Temperate => Vec3::new(0.44, 0.39, 0.31),
                BiomeTheme::Volcanic => Vec3::new(0.30, 0.22, 0.18),
                BiomeTheme::Tundra => Vec3::new(0.46, 0.54, 0.64),
                BiomeTheme::Desert => Vec3::new(0.50, 0.34, 0.21),
            };

            // Subtle worn diagonal battle highways linking corner bases through the central arena.
            if steep < 0.055 {
                let d_diag1 = ((wx - half) - (wz - half)).abs() * 0.7071;
                let d_diag2 = ((wx - half) + (wz - half)).abs() * 0.7071;
                let d_road = d_diag1.min(d_diag2);
                let road_w = 88.0 + (n_mid - 0.5) * 38.0;
                if d_road < road_w {
                    let t = (1.0 - d_road / road_w).powi(2) * 0.42;
                    let dirt = road_col + Vec3::splat((n_fine - 0.5) * 0.04);
                    col = col.lerp(dirt, t);
                }
            }

            // Subtle worn drop-zone clearing around spawns.
            let mut d_spawn = f32::MAX;
            for sp in &terrain.spawns {
                let d = Vec2::new(wx - sp.x.to_f32(), wz - sp.z.to_f32()).length();
                if d < d_spawn {
                    d_spawn = d;
                }
            }
            if d_spawn < 110.0 && steep < 0.05 {
                let blend = (1.0 - d_spawn / 110.0).clamp(0.0, 1.0).powi(2) * 0.42;
                let worn_dirt = road_col * 0.94 + Vec3::splat((n_fine - 0.5) * 0.04);
                col = col.lerp(worn_dirt, blend);
            }

            // Dark industrial scorched gravel apron beneath each Mass & Hydro deposit.
            for dep in &terrain.deposits {
                let d = Vec2::new(wx - dep.pos.x.to_f32(), wz - dep.pos.z.to_f32()).length();
                let r = match dep.kind {
                    DepositKind::Mass => 28.0,
                    DepositKind::Hydro => 44.0,
                };
                if d < r {
                    let t = (1.0 - d / r).powi(2) * 0.65;
                    col = col.lerp(Vec3::new(0.14, 0.15, 0.16), t);
                }
            }

            // Analytical raymarched mountain sun shadows (zero-acne soft penumbras matching primary sun!)
            // + valley crevice ambient occlusion so ridges & passes pop with monumental depth.
            let sun_dx = -0.818f32;
            let sun_dz = 0.727f32;
            let mut max_occ = 0.0f32;
            const RAY_STEPS: [f32; 12] = [
                24.0, 52.0, 88.0, 132.0, 185.0, 250.0, 325.0, 415.0, 520.0, 645.0, 790.0, 960.0,
            ];
            for &dist in &RAY_STEPS {
                let sx = wx + sun_dx * dist;
                let sz = wz + sun_dz * dist;
                if sx < 0.0 || sx >= map_f || sz < 0.0 || sz >= map_f {
                    break;
                }
                let ray_y = y + dist * 0.92;
                let sh = terrain.sample_height_f32(sx, sz);
                if sh > ray_y {
                    let occ = ((sh - ray_y) / (dist * 0.14 + 7.0)).clamp(0.0, 1.0);
                    if occ > max_occ {
                        max_occ = occ;
                    }
                    if max_occ > 0.98 {
                        break;
                    }
                }
            }
            let avg_neigh = (hl + hr + hd + hu) * 0.25;
            let crevice_ao = (1.0 - (avg_neigh - y) * 0.025).clamp(0.84, 1.07);
            let sun_shadow_tint = Vec3::new(0.56, 0.63, 0.74).lerp(Vec3::ONE, 1.0 - max_occ * 0.84);
            col = col * sun_shadow_tint * crevice_ao;

            rgb[tz * size + tx] = [
                (col.x.clamp(0.03, 0.95) * 255.0) as u8,
                (col.y.clamp(0.03, 0.95) * 255.0) as u8,
                (col.z.clamp(0.03, 0.95) * 255.0) as u8,
            ];
        }
    }
    rgb
}

/// Stamp a persistent battlefield scorch crater into the 512×512 terrain albedo map!
pub fn stamp_scorch_crater(base_albedo: &mut [[u8; 3]], wx: f32, wz: f32, radius_m: f32) {
    let size = TERRAIN_TEX_SIZE as i32;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let cx = ((wx / map_f) * size as f32) as i32;
    let cz = ((wz / map_f) * size as f32) as i32;
    let r_px = ((radius_m / map_f) * size as f32).ceil().clamp(1.0, 14.0) as i32;
    let r_f = (radius_m / map_f) * size as f32;

    for dz in -r_px..=r_px {
        let pz = cz + dz;
        if pz < 0 || pz >= size {
            continue;
        }
        for dx in -r_px..=r_px {
            let px = cx + dx;
            if px < 0 || px >= size {
                continue;
            }
            let dist = ((dx * dx + dz * dz) as f32).sqrt();
            if dist <= r_f {
                let falloff = (1.0 - dist / r_f.max(0.5)).powi(2);
                let darken = 1.0 - falloff * 0.58;
                let idx = (pz as usize) * TERRAIN_TEX_SIZE + (px as usize);
                base_albedo[idx][0] = (base_albedo[idx][0] as f32 * darken) as u8;
                base_albedo[idx][1] = (base_albedo[idx][1] as f32 * darken * 0.96) as u8;
                base_albedo[idx][2] = (base_albedo[idx][2] as f32 * darken * 0.94) as u8;
            }
        }
    }
}

/// Stamp subtle worn tank/Experimental tread ruts into the 512×512 terrain albedo map so active
/// battle lanes organically accumulate dusty tracks and scarred earth over a match!
pub fn stamp_tread_track(base_albedo: &mut [[u8; 3]], wx: f32, wz: f32, strength: f32) {
    let size = TERRAIN_TEX_SIZE as i32;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let px = ((wx / map_f) * size as f32) as i32;
    let pz = ((wz / map_f) * size as f32) as i32;
    if px < 0 || pz < 0 || px >= size || pz >= size {
        return;
    }
    let idx = (pz as usize) * TERRAIN_TEX_SIZE + (px as usize);
    let mul = (1.0 - strength.clamp(0.0, 0.14)).clamp(0.84, 1.0);
    // Keep tracks subtle and warm-tinted (never jet black) so grass turns into worn dirt lanes.
    base_albedo[idx][0] = ((base_albedo[idx][0] as f32 * (mul + 0.015)).min(255.0)) as u8;
    base_albedo[idx][1] = (base_albedo[idx][1] as f32 * mul) as u8;
    base_albedo[idx][2] = (base_albedo[idx][2] as f32 * (mul - 0.012)) as u8;
}

/// Composite 512×512 detailed terrain albedo with live bilinearly-smoothed 128×128 Fog of War!
pub fn composite_terrain_with_fog(
    base_albedo: &[[u8; 3]],
    intel: &TeamIntel,
    fog_enabled: bool,
    out_rgba: &mut [u8],
) {
    let size = TERRAIN_TEX_SIZE;
    debug_assert_eq!(base_albedo.len(), size * size);
    debug_assert_eq!(out_rgba.len(), size * size * 4);

    if !fog_enabled {
        for i in 0..(size * size) {
            let off = i * 4;
            out_rgba[off] = base_albedo[i][0];
            out_rgba[off + 1] = base_albedo[i][1];
            out_rgba[off + 2] = base_albedo[i][2];
            out_rgba[off + 3] = 255;
        }
        return;
    }

    let g = INTEL_GRID_SIZE;
    let scale = g as f32 / size as f32;
    let sample_fog = |ix: usize, iz: usize| -> [f32; 3] {
        let idx = iz * g + ix;
        if intel.vision[idx] != 0 {
            [1.0, 1.0, 1.0]
        } else if intel.radar[idx] != 0 && intel.explored[idx] != 0 {
            [0.48, 0.58, 0.68]
        } else if intel.radar[idx] != 0 {
            [0.28, 0.37, 0.46]
        } else if intel.explored[idx] != 0 {
            [0.44, 0.47, 0.53]
        } else {
            [0.16, 0.19, 0.23]
        }
    };

    for tz in 0..size {
        let fz = (tz as f32 + 0.5) * scale - 0.5;
        let z0 = (fz.floor().max(0.0) as usize).min(g - 1);
        let z1 = (z0 + 1).min(g - 1);
        let wz = (fz - z0 as f32).clamp(0.0, 1.0);

        let row = tz * size;
        for tx in 0..size {
            let fx = (tx as f32 + 0.5) * scale - 0.5;
            let x0 = (fx.floor().max(0.0) as usize).min(g - 1);
            let x1 = (x0 + 1).min(g - 1);
            let wx = (fx - x0 as f32).clamp(0.0, 1.0);

            let c00 = sample_fog(x0, z0);
            let c10 = sample_fog(x1, z0);
            let c01 = sample_fog(x0, z1);
            let c11 = sample_fog(x1, z1);

            let fr = (c00[0] * (1.0 - wx) + c10[0] * wx) * (1.0 - wz)
                + (c01[0] * (1.0 - wx) + c11[0] * wx) * wz;
            let fg = (c00[1] * (1.0 - wx) + c10[1] * wx) * (1.0 - wz)
                + (c01[1] * (1.0 - wx) + c11[1] * wx) * wz;
            let fb = (c00[2] * (1.0 - wx) + c10[2] * wx) * (1.0 - wz)
                + (c01[2] * (1.0 - wx) + c11[2] * wx) * wz;

            let i = row + tx;
            let off = i * 4;
            out_rgba[off] = (base_albedo[i][0] as f32 * fr) as u8;
            out_rgba[off + 1] = (base_albedo[i][1] as f32 * fg) as u8;
            out_rgba[off + 2] = (base_albedo[i][2] as f32 * fb) as u8;
            out_rgba[off + 3] = 255;
        }
    }
}

/// Generate a smooth, artifact-free 512×512 tangent-space PBR Normal Map using filtered
/// multi-octave smooth noise (never raw pixelated static) for clean close-up ground relief.
pub fn build_terrain_normal_map(terrain: &TerrainMap) -> Image {
    let size = 512usize;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let mut heights = vec![0.0f32; size * size];

    for z in 0..size {
        for x in 0..size {
            let wx = (x as f32 + 0.5) / size as f32 * map_f;
            let wz = (z as f32 + 0.5) / size as f32 * map_f;

            // Smooth interpolated multi-octave relief (clean up close without jagged static!).
            let n1 = smooth_noise(x as f32 * 0.25, z as f32 * 0.25) * 0.45;
            let n2 = smooth_noise(x as f32 * 0.10, z as f32 * 0.10) * 0.35;
            let n3 = smooth_noise(x as f32 * 0.04, z as f32 * 0.04) * 0.20;

            let elev = terrain.sample_height_f32(wx, wz);
            let cliff_boost = if elev > 55.0 { 1.65 } else { 0.65 };

            heights[z * size + x] = (n1 + n2 + n3) * cliff_boost;
        }
    }

    let mut rgba = vec![0u8; size * size * 4];
    let strength = 0.55f32;
    for z in 0..size {
        for x in 0..size {
            let hl = heights[z * size + x.saturating_sub(1)];
            let hr = heights[z * size + (x + 1).min(size - 1)];
            let hd = heights[z.saturating_sub(1) * size + x];
            let hu = heights[(z + 1).min(size - 1) * size + x];

            let n = Vec3::new((hl - hr) * strength, (hd - hu) * strength, 1.0).normalize();
            let off = (z * size + x) * 4;
            rgba[off] = ((n.x * 0.5 + 0.5) * 255.0) as u8;
            rgba[off + 1] = ((n.y * 0.5 + 0.5) * 255.0) as u8;
            rgba[off + 2] = ((n.z * 0.5 + 0.5) * 255.0) as u8;
            rgba[off + 3] = 255;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

/// Spawn an animated height-aware reflective water/lava/ice surface and atmospheric gradient Sky Dome.
pub fn spawn_sky_and_horizon(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    water_materials: &mut Assets<WaterMaterial>,
    biome: BiomeTheme,
    water_depth_map: Handle<Image>,
) -> (Handle<StandardMaterial>, Handle<WaterMaterial>) {
    let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;

    // Animated WGSL reflective wave-rippled water / volcanic magma plane at WATER_LEVEL_M (19.2 m).
    let water_mat = water_materials.add(ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::srgba(0.05, 0.14, 0.21, 0.84),
            metallic: 0.28,
            perceptual_roughness: 0.08,
            alpha_mode: AlphaMode::Blend,
            ..default()
        },
        extension: WaterExtension {
            params: WaterBiomeParams::from_biome(biome),
            depth_map: water_depth_map,
        },
    });
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::default().mesh().size(54_000.0, 54_000.0))),
        MeshMaterial3d(water_mat.clone()),
        Transform::from_xyz(half, WATER_LEVEL_M, half),
        NotShadowCaster,
    ));

    // Procedural atmospheric gradient Sky Dome (`NotShadowCaster` so it never blocks the sun!).
    let dome = build_sky_dome_mesh(26_500.0);
    let sky_mat = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    commands.spawn((
        Mesh3d(meshes.add(dome)),
        MeshMaterial3d(sky_mat.clone()),
        Transform::from_xyz(half, 0.0, half),
        NotShadowCaster,
        NotShadowReceiver,
        SkyDome,
    ));
    (sky_mat, water_mat)
}

fn build_sky_dome_mesh(radius: f32) -> Mesh {
    let rings = 20usize;
    let segs = 48usize;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();

    let sun_dir3 = Vec3::new(-0.55, 0.67, 0.49).normalize();

    for r in 0..=rings {
        let v = r as f32 / rings as f32; // 0 = horizon, 1 = zenith
        let elev = v * std::f32::consts::FRAC_PI_2;
        let y = elev.sin() * radius;
        let ring_r = elev.cos() * radius;

        // Warm misty horizon fading smoothly into deep SupCom cobalt zenith.
        let horizon = Vec3::new(0.42, 0.50, 0.60);
        let mid = Vec3::new(0.16, 0.28, 0.44);
        let zenith = Vec3::new(0.05, 0.11, 0.21);
        let base_c = if v < 0.34 {
            horizon.lerp(mid, v / 0.34)
        } else {
            mid.lerp(zenith, (v - 0.34) / 0.66)
        };

        for s in 0..=segs {
            let ang = (s as f32 / segs as f32) * std::f32::consts::TAU;
            let x = ang.cos() * ring_r;
            let z = ang.sin() * ring_r;
            positions.push([x, y - 400.0, z]);
            normals.push([0.0, -1.0, 0.0]);

            let dir3 = Vec3::new(x, y, z).normalize();
            let sun_dot = dir3.dot(sun_dir3).max(0.0);
            // Warm atmospheric solar scattering + bright sun corona.
            let sun_halo = sun_dot.powf(7.0) * 0.42 + sun_dot.powf(64.0) * 1.45;
            // High-altitude sunlit wispy cirrus/cumulus cloud bands painted cleanly onto the dome.
            let cloud_u = dir3.x / (dir3.y + 0.22);
            let cloud_v = dir3.z / (dir3.y + 0.22);
            let cn = smooth_noise(cloud_u * 2.1 + 1.4, cloud_v * 2.1 - 0.8) * 0.65
                + smooth_noise(cloud_u * 5.2 - 3.1, cloud_v * 5.2 + 2.3) * 0.35;
            let cloud_band = ((cn - 0.52) * 3.0).clamp(0.0, 1.0)
                * (1.0 - (v - 0.32).abs() * 2.1).clamp(0.0, 1.0)
                * 0.52;
            let cloud_col = Vec3::new(0.84, 0.87, 0.92)
                + Vec3::new(0.28, 0.20, 0.10) * sun_dot.powf(3.0);

            let c = base_c.lerp(cloud_col, cloud_band)
                + Vec3::new(1.0, 0.88, 0.66) * sun_halo;
            colors.push([c.x.min(1.8), c.y.min(1.8), c.z.min(1.8), 1.0]);
        }
    }

    let stride = segs + 1;
    for r in 0..rings {
        for s in 0..segs {
            let a = (r * stride + s) as u32;
            let b = a + 1;
            let c = ((r + 1) * stride + s) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

#[inline]
fn hash_noise(x: i32, z: i32) -> f32 {
    let mut h = (x.wrapping_mul(374_761_393))
        .wrapping_add(z.wrapping_mul(668_265_263)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

#[inline]
fn smooth_noise(x: f32, z: f32) -> f32 {
    let xi = x.floor() as i32;
    let zi = z.floor() as i32;
    let xf = x - xi as f32;
    let zf = z - zi as f32;
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = zf * zf * (3.0 - 2.0 * zf);
    let n00 = hash_noise(xi, zi);
    let n10 = hash_noise(xi + 1, zi);
    let n01 = hash_noise(xi, zi + 1);
    let n11 = hash_noise(xi + 1, zi + 1);
    (n00 * (1.0 - u) + n10 * u) * (1.0 - v) + (n01 * (1.0 - u) + n11 * u) * v
}

/// Spawn glowing HDR multi-layer Mass & Hydrocarbon resource deposit pads.
pub fn spawn_deposit_meshes(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    terrain: &TerrainMap,
) {
    let mass_outer = meshes.add(Cylinder::new(11.5, 1.6));
    let mass_core = meshes.add(Cylinder::new(5.8, 2.2));
    let hydro_outer = meshes.add(Cylinder::new(20.5, 2.0));
    let hydro_core = meshes.add(Cylinder::new(10.5, 2.8));

    let ring_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.19, 0.22),
        metallic: 0.65,
        perceptual_roughness: 0.35,
        ..default()
    });
    let mass_glow = materials.add(StandardMaterial {
        base_color: Color::srgb(0.22, 0.96, 0.52),
        emissive: LinearRgba::rgb(0.35, 2.6, 1.1),
        perceptual_roughness: 0.3,
        ..default()
    });
    let hydro_glow = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.74, 0.18),
        emissive: LinearRgba::rgb(2.8, 1.5, 0.25),
        perceptual_roughness: 0.3,
        ..default()
    });

    for dep in &terrain.deposits {
        let x = dep.pos.x.to_f32();
        let z = dep.pos.z.to_f32();
        let y = terrain.sample_height_f32(x, z);
        let (outer_m, core_m, glow_mat) = match dep.kind {
            DepositKind::Mass => (mass_outer.clone(), mass_core.clone(), mass_glow.clone()),
            DepositKind::Hydro => (hydro_outer.clone(), hydro_core.clone(), hydro_glow.clone()),
        };
        commands.spawn((
            Mesh3d(outer_m),
            MeshMaterial3d(ring_mat.clone()),
            Transform::from_xyz(x, y + 0.6, z),
            MapSceneryEntity,
        ));
        commands.spawn((
            Mesh3d(core_m),
            MeshMaterial3d(glow_mat),
            Transform::from_xyz(x, y + 1.0, z),
            MapSceneryEntity,
        ));
    }
}

/// Update the shared cosmetic & reclaimable tree/rock PBR material tints for the active `BiomeTheme`.
pub fn apply_biome_prop_materials(
    biome: BiomeTheme,
    materials: &mut Assets<StandardMaterial>,
    mat_tree: &Handle<StandardMaterial>,
    mat_rock: &Handle<StandardMaterial>,
) {
    let (tree_col, tree_emissive, rock_col, rock_emissive) = match biome {
        BiomeTheme::Temperate => (
            Color::WHITE,
            LinearRgba::BLACK,
            Color::WHITE,
            LinearRgba::BLACK,
        ),
        BiomeTheme::Volcanic => (
            Color::WHITE,
            LinearRgba::rgb(0.08, 0.02, 0.005),
            Color::srgb(0.44, 0.39, 0.42),
            LinearRgba::rgb(0.11, 0.028, 0.006),
        ),
        BiomeTheme::Tundra => (
            Color::WHITE,
            LinearRgba::BLACK,
            Color::srgb(0.78, 0.88, 1.00),
            LinearRgba::BLACK,
        ),
        BiomeTheme::Desert => (
            Color::WHITE,
            LinearRgba::BLACK,
            Color::srgb(1.00, 0.66, 0.44),
            LinearRgba::BLACK,
        ),
    };
    if let Some(m) = materials.get_mut(mat_tree) {
        m.base_color = tree_col;
        m.emissive = tree_emissive;
    }
    if let Some(m) = materials.get_mut(mat_rock) {
        m.base_color = rock_col;
        m.emissive = rock_emissive;
    }
}

/// Scatter lush multi-species forest groves (highland conifers, broadleaf oaks & understory shrubs
/// merged into 4 ultra-fast batched quadrant GPU meshes), foreground wind-swaying hero pines, and
/// rugged cliffside boulder formations symmetrically across every preset & procedural map!
pub fn spawn_environment_scenery(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    terrain: &TerrainMap,
    biome: BiomeTheme,
    mesh_tree: Handle<Mesh>,
    mesh_rock: Handle<Mesh>,
    mat_tree: Handle<StandardMaterial>,
    mat_rock: Handle<StandardMaterial>,
) {
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let half = map_f * 0.5;

    let mut seed: u32 = 0xA1B2_C3D4;
    let mut next_f = || -> f32 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / 16_777_216.0
    };

    let is_clear_for_foliage = |wx: f32, wz: f32| -> Option<(f32, bool)> {
        if wx < 170.0 || wz < 170.0 || wx > map_f - 170.0 || wz > map_f - 170.0 {
            return None;
        }
        // Keep starting plateaus, central arena crossroads, diagonal battle highways & resource deposits clear.
        let near_spawn = terrain
            .spawns
            .iter()
            .any(|sp| Vec2::new(wx - sp.x.to_f32(), wz - sp.z.to_f32()).length() < 280.0);
        if near_spawn {
            return None;
        }
        if Vec2::new(wx - half, wz - half).length() < 185.0 {
            return None;
        }
        let d_diag1 = ((wx - half) - (wz - half)).abs() * 0.7071;
        let d_diag2 = ((wx - half) + (wz - half)).abs() * 0.7071;
        if d_diag1.min(d_diag2) < 54.0 {
            return None;
        }
        let near_dep = terrain
            .deposits
            .iter()
            .any(|d| Vec2::new(wx - d.pos.x.to_f32(), wz - d.pos.z.to_f32()).length() < 74.0);
        if near_dep {
            return None;
        }
        let elev = terrain.sample_height_f32(wx, wz);
        if elev < WATER_LEVEL_M + 3.0 {
            return None;
        }
        let passable = terrain.is_cell_passable(
            ((wx / terrain.cell_size_m as f32) as usize).min(terrain.width_cells - 1),
            ((wz / terrain.cell_size_m as f32) as usize).min(terrain.height_cells - 1),
        );
        Some((elev, passable))
    };

    // 1. Batched Quadrant Forest Groves using a 15×15 stratified organic grid per quadrant
    //    (~6,500–8,500 rich conifers, broadleaf oaks & shrubs blanketing valleys, roadsides & coasts in 4 GPU draw calls!).
    let mut quad_batches: [ForestMeshBatch; 4] = std::array::from_fn(|_| ForestMeshBatch::default());
    let mut hero_sway_spawned = 0usize;

    let grid_n = 15usize;
    let cell_span = (half - 180.0) / grid_n as f32;
    for gz_i in 0..grid_n {
        for gx_i in 0..grid_n {
            // Leave ~14% of cells as sunlit meadow clearings so woodlands look natural & organic!
            if next_f() < 0.14 {
                continue;
            }
            let gx = 175.0 + (gx_i as f32 + 0.12 + next_f() * 0.76) * cell_span;
            let gz = 175.0 + (gz_i as f32 + 0.12 + next_f() * 0.76) * cell_span;
            let Some((center_elev, center_passable)) = is_clear_for_foliage(gx, gz) else {
                continue;
            };
            if !center_passable || center_elev > 68.0 {
                continue;
            }

            // Grove size: 12–21 clustered trees + perimeter saplings/shrubs per grove!
            let count = 12 + (next_f() * 10.0) as usize;
            let grove_radius = 70.0 + next_f() * 105.0;
            let grove_tint = 0.84 + next_f() * 0.34;

            for k in 0..count {
                let ang = next_f() * std::f32::consts::TAU;
                let r_frac = next_f().sqrt();
                let r = r_frac * grove_radius;
                let wx = (gx + ang.cos() * r).clamp(172.0, half - 48.0);
                let wz = (gz + ang.sin() * r).clamp(172.0, half - 48.0);
                let Some((elev, passable)) = is_clear_for_foliage(wx, wz) else {
                    continue;
                };
                if !passable || elev > 68.0 {
                    continue;
                }

                let yaw = next_f() * std::f32::consts::TAU;
                let scale = (1.30 + next_f() * 1.15) * (1.20 - r_frac * 0.28);
                let species_roll = next_f();
                let shade = (grove_tint + (next_f() - 0.5) * 0.28).clamp(0.68, 1.30);
                let is_hero = biome == BiomeTheme::Temperate && k == 0 && hero_sway_spawned < 36;
                if is_hero {
                    hero_sway_spawned += 1;
                }

                let mirrors = [
                    (wx, wz, yaw),
                    (map_f - wx, map_f - wz, yaw + std::f32::consts::PI),
                    (wx, map_f - wz, -yaw),
                    (map_f - wx, wz, std::f32::consts::PI - yaw),
                ];
                for (qi, &(px, pz, rot_y)) in mirrors.iter().enumerate() {
                    let py = terrain.sample_height_f32(px, pz);
                    if py < WATER_LEVEL_M + 2.8 {
                        continue;
                    }
                    if is_hero {
                        commands.spawn((
                            Mesh3d(mesh_tree.clone()),
                            MeshMaterial3d(mat_tree.clone()),
                            Transform::from_xyz(px, py - 0.3, pz)
                                .with_rotation(Quat::from_rotation_y(rot_y))
                                .with_scale(Vec3::splat(scale * 1.32)),
                            WindSwayTree {
                                base_yaw: rot_y,
                                phase: (px * 0.037 + pz * 0.053) % std::f32::consts::TAU,
                            },
                            MapSceneryEntity,
                        ));
                    } else {
                        let pos = Vec3::new(px, py - 0.32, pz);
                        match biome {
                            BiomeTheme::Temperate => {
                                if r_frac > 0.78 && species_roll > 0.45 {
                                    quad_batches[qi].push_shrub(pos, rot_y, scale * 1.28, shade);
                                } else if species_roll < 0.58 {
                                    quad_batches[qi].push_conifer(pos, rot_y, scale * 1.44, shade);
                                } else {
                                    quad_batches[qi].push_broadleaf(pos, rot_y, scale * 1.38, shade);
                                }
                            }
                            BiomeTheme::Volcanic => {
                                if r_frac > 0.74 && species_roll > 0.40 {
                                    quad_batches[qi].push_volcanic_slag_shrub(pos, rot_y, scale * 1.22, shade);
                                } else {
                                    quad_batches[qi].push_charred_snag(pos, rot_y, scale * 1.38, shade);
                                }
                            }
                            BiomeTheme::Tundra => {
                                if r_frac > 0.78 && species_roll > 0.45 {
                                    quad_batches[qi].push_snow_shrub(pos, rot_y, scale * 1.25, shade);
                                } else {
                                    quad_batches[qi].push_snow_conifer(pos, rot_y, scale * 1.46, shade);
                                }
                            }
                            BiomeTheme::Desert => {
                                if r_frac > 0.72 && species_roll > 0.45 {
                                    quad_batches[qi].push_desert_scrub(pos, rot_y, scale * 1.20, shade);
                                } else if species_roll < 0.55 {
                                    quad_batches[qi].push_saguaro(pos, rot_y, scale * 1.42, shade);
                                } else {
                                    quad_batches[qi].push_desert_acacia(pos, rot_y, scale * 1.34, shade);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for batch in quad_batches {
        if let Some(forest_mesh) = batch.build() {
            commands.spawn((
                Mesh3d(meshes.add(forest_mesh)),
                MeshMaterial3d(mat_tree.clone()),
                Transform::IDENTITY,
                // Batched forest groves stay silky-smooth at 60+ FPS on integrated GPUs while hero trees cast dynamic shadows!
                NotShadowCaster,
                MapSceneryEntity,
            ));
        }
    }

    // 2. Scatter rugged cliffside boulders & lone foothill rocks symmetrically across highlands.
    for _ in 0..85 {
        let wx = 260.0 + next_f() * (half - 380.0);
        let wz = 260.0 + next_f() * (half - 380.0);
        let Some((elev, passable)) = is_clear_for_foliage(wx, wz) else {
            continue;
        };
        if passable && elev <= 56.0 {
            continue;
        }
        let yaw = next_f() * std::f32::consts::TAU;
        let final_scale = (0.90 + next_f() * 0.85) * 1.55;

        for (px, pz, rot_y) in [
            (wx, wz, yaw),
            (map_f - wx, map_f - wz, yaw + std::f32::consts::PI),
            (wx, map_f - wz, -yaw),
            (map_f - wx, wz, std::f32::consts::PI - yaw),
        ] {
            let py = terrain.sample_height_f32(px, pz);
            commands.spawn((
                Mesh3d(mesh_rock.clone()),
                MeshMaterial3d(mat_rock.clone()),
                Transform::from_xyz(px, py - 0.3, pz)
                    .with_rotation(Quat::from_rotation_y(rot_y))
                    .with_scale(Vec3::splat(final_scale)),
                MapSceneryEntity,
            ));
        }
    }
}

/// Lightweight batched static mesh builder merging hundreds of conifers, broadleaf oaks & shrubs
/// into a single GPU vertex/index buffer per map quadrant (1 draw call per quadrant!).
#[derive(Default)]
struct ForestMeshBatch {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl ForestMeshBatch {
    fn add_tapered_ring(
        &mut self,
        origin: Vec3,
        rot_y: f32,
        local_base: Vec3,
        r_bot: f32,
        r_top: f32,
        height: f32,
        segs: usize,
        col_bot: [f32; 4],
        col_top: [f32; 4],
    ) {
        let base_idx = self.positions.len() as u32;
        let (sy, cy) = rot_y.sin_cos();
        let xform = |p: Vec3| -> Vec3 {
            let lx = p.x + local_base.x;
            let lz = p.z + local_base.z;
            Vec3::new(
                origin.x + lx * cy + lz * sy,
                origin.y + local_base.y + p.y,
                origin.z - lx * sy + lz * cy,
            )
        };
        let slope_y = (r_bot - r_top).max(0.05) / height.max(0.1);

        for i in 0..segs {
            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
            let (sa, ca) = a.sin_cos();
            let pb = xform(Vec3::new(ca * r_bot, 0.0, sa * r_bot));
            let pt = xform(Vec3::new(ca * r_top, height, sa * r_top));
            let nx = ca * cy + sa * sy;
            let nz = -ca * sy + sa * cy;
            let n = Vec3::new(nx, slope_y, nz).normalize();
            self.positions.push(pb.to_array());
            self.normals.push(n.to_array());
            self.colors.push(col_bot);
            self.positions.push(pt.to_array());
            self.normals.push(n.to_array());
            self.colors.push(col_top);
        }

        // Outward-facing CCW winding in right-handed Y-up space!
        for i in 0..segs {
            let i0 = base_idx + (i * 2) as u32;
            let i1 = i0 + 1;
            let n0 = base_idx + (((i + 1) % segs) * 2) as u32;
            let n1 = n0 + 1;
            self.indices.extend_from_slice(&[i0, n1, n0, i0, i1, n1]);
        }

        // Top cap for broadleaf domes/shrubs (skipped when pointed conifer tip r_top < 0.25).
        if r_top > 0.25 {
            let center_idx = self.positions.len() as u32;
            let pc = xform(Vec3::new(0.0, height + r_top * 0.28, 0.0));
            self.positions.push(pc.to_array());
            self.normals.push([0.0, 1.0, 0.0]);
            self.colors.push(col_top);
            for i in 0..segs {
                let t0 = base_idx + (i * 2 + 1) as u32;
                let t1 = base_idx + (((i + 1) % segs) * 2 + 1) as u32;
                self.indices.extend_from_slice(&[t0, center_idx, t1]);
            }
        }
    }

    fn push_conifer(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        // Rich linear-RGB forest spruce/pine palette (deep shaded base -> sunlit emerald needles!).
        let trunk = [0.065 * shade, 0.038 * shade, 0.018 * shade, 1.0];
        let low = [0.022 * shade, 0.072 * shade, 0.028 * shade, 1.0];
        let mid = [0.038 * shade, 0.118 * shade, 0.042 * shade, 1.0];
        let high = [0.062 * shade, 0.168 * shade, 0.054 * shade, 1.0];
        let tip = [0.095 * shade, 0.215 * shade, 0.068 * shade, 1.0];

        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.05 * s, 0.50 * s, 3.8 * s, 4, trunk, trunk);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 2.4 * s, 0.0), 5.2 * s, 1.2 * s, 5.2 * s, 5, low, mid);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.08 * s, 6.2 * s, -0.08 * s), 3.7 * s, 0.12 * s, 5.4 * s, 5, high, tip);
    }

    fn push_broadleaf(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        // Rich linear-RGB woodland oak / meadow birch palette!
        let trunk = [0.078 * shade, 0.046 * shade, 0.022 * shade, 1.0];
        let leaf_dark = [0.034 * shade, 0.095 * shade, 0.024 * shade, 1.0];
        let leaf_mid = [0.072 * shade, 0.165 * shade, 0.042 * shade, 1.0];
        let leaf_sun = [0.125 * shade, 0.235 * shade, 0.058 * shade, 1.0];

        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.10 * s, 0.65 * s, 4.4 * s, 4, trunk, trunk);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 3.8 * s, 0.0), 4.2 * s, 5.4 * s, 2.7 * s, 5, leaf_dark, leaf_mid);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 6.5 * s, 0.0), 5.4 * s, 2.5 * s, 2.9 * s, 5, leaf_mid, leaf_sun);
    }

    fn push_shrub(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let base = [0.028 * shade, 0.082 * shade, 0.024 * shade, 1.0];
        let top = [0.085 * shade, 0.175 * shade, 0.048 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 3.0 * s, 1.9 * s, 2.3 * s, 5, base, top);
    }

    // --- Volcanic Biome: Charred obsidian deadwood snags with glowing ember roots & basalt ash scrub ---
    fn push_charred_snag(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let ash = [0.055 * shade, 0.042 * shade, 0.038 * shade, 1.0];
        let char_top = [0.095 * shade, 0.070 * shade, 0.060 * shade, 1.0];
        let ember = [0.42 * shade, 0.11 * shade, 0.015 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.35 * s, 0.85 * s, 1.6 * s, 4, ember, ash);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 1.5 * s, 0.0), 0.90 * s, 0.32 * s, 8.2 * s, 4, ash, char_top);
        self.add_tapered_ring(pos, rot_y, Vec3::new(1.1 * s, 5.0 * s, 0.2 * s), 0.48 * s, 0.16 * s, 3.2 * s, 4, ash, char_top);
        self.add_tapered_ring(pos, rot_y, Vec3::new(-0.9 * s, 6.2 * s, -0.3 * s), 0.42 * s, 0.14 * s, 2.8 * s, 4, ash, char_top);
    }

    fn push_volcanic_slag_shrub(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let base = [0.065 * shade, 0.045 * shade, 0.042 * shade, 1.0];
        let rim = [0.24 * shade, 0.08 * shade, 0.025 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 2.7 * s, 1.5 * s, 2.1 * s, 5, rim, base);
    }

    // --- Arctic Tundra Biome: Frost-dusted snow-capped evergreen pines & pale snow mounds ---
    fn push_snow_conifer(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let trunk = [0.072 * shade, 0.052 * shade, 0.042 * shade, 1.0];
        let pine_dark = [0.025 * shade, 0.068 * shade, 0.062 * shade, 1.0];
        let pine_mid = [0.048 * shade, 0.115 * shade, 0.105 * shade, 1.0];
        let snow = [0.58 * shade, 0.68 * shade, 0.78 * shade, 1.0];
        let snow_hi = [0.76 * shade, 0.84 * shade, 0.92 * shade, 1.0];

        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.05 * s, 0.50 * s, 3.8 * s, 4, trunk, trunk);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 2.4 * s, 0.0), 5.2 * s, 1.3 * s, 5.2 * s, 5, pine_dark, snow);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.06 * s, 6.1 * s, -0.06 * s), 3.7 * s, 0.14 * s, 5.5 * s, 5, pine_mid, snow_hi);
    }

    fn push_snow_shrub(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let base = [0.045 * shade, 0.095 * shade, 0.095 * shade, 1.0];
        let snow = [0.64 * shade, 0.74 * shade, 0.84 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 2.8 * s, 1.9 * s, 2.2 * s, 5, base, snow);
    }

    // --- Desert Mesa Biome: Iconic Saguaro cacti, golden dry acacias & arid sagebrush ---
    fn push_saguaro(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let stem = [0.065 * shade, 0.145 * shade, 0.052 * shade, 1.0];
        let tip = [0.115 * shade, 0.210 * shade, 0.072 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.15 * s, 0.95 * s, 9.2 * s, 5, stem, tip);
        self.add_tapered_ring(pos, rot_y, Vec3::new(1.55 * s, 4.2 * s, 0.0), 0.72 * s, 0.58 * s, 3.8 * s, 4, stem, tip);
        self.add_tapered_ring(pos, rot_y, Vec3::new(-1.45 * s, 5.0 * s, 0.2 * s), 0.68 * s, 0.54 * s, 3.2 * s, 4, stem, tip);
    }

    fn push_desert_acacia(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let bark = [0.145 * shade, 0.095 * shade, 0.055 * shade, 1.0];
        let olive = [0.165 * shade, 0.160 * shade, 0.055 * shade, 1.0];
        let sun = [0.275 * shade, 0.240 * shade, 0.088 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 1.05 * s, 0.55 * s, 5.6 * s, 4, bark, bark);
        self.add_tapered_ring(pos, rot_y, Vec3::new(0.0, 5.2 * s, 0.0), 5.8 * s, 6.2 * s, 1.45 * s, 6, olive, sun);
    }

    fn push_desert_scrub(&mut self, pos: Vec3, rot_y: f32, s: f32, shade: f32) {
        let base = [0.135 * shade, 0.105 * shade, 0.048 * shade, 1.0];
        let top = [0.245 * shade, 0.195 * shade, 0.085 * shade, 1.0];
        self.add_tapered_ring(pos, rot_y, Vec3::ZERO, 2.8 * s, 1.6 * s, 1.9 * s, 5, base, top);
    }

    fn build(self) -> Option<Mesh> {
        if self.indices.is_empty() {
            return None;
        }
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(Indices::U32(self.indices));
        Some(mesh)
    }
}
