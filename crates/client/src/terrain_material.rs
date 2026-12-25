use bevy::asset::load_internal_asset;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderRef, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use sim_core::{TerrainMap, DEFAULT_MAP_SIZE_M, WATER_LEVEL_M_F32};
use std::path::Path;

pub const TERRAIN_SPLAT_SHADER_HANDLE: Handle<Shader> =
    Handle::weak_from_u128(0x9f4a_8c32_7b1e_4d9a_a2f5_3c8e_91b6_d402);

pub const WATER_SHADER_HANDLE: Handle<Shader> =
    Handle::weak_from_u128(0x7c1d_4e98_2a6b_48f3_b109_5e2a_84d7_c913);

pub const UNIT_ARMOR_SHADER_HANDLE: Handle<Shader> =
    Handle::weak_from_u128(0x4b8f_19e2_c63a_4f01_9d42_7e1c_a508_33f7);

pub const SHIELD_SHADER_HANDLE: Handle<Shader> =
    Handle::weak_from_u128(0x6d3e_92a4_f581_4c7b_b21e_8f4c_22a9_77c1);

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainSplatExtension>;
pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterExtension>;
pub type UnitArmorMaterial = ExtendedMaterial<StandardMaterial, UnitArmorExtension>;
pub type ShieldMaterial = ExtendedMaterial<StandardMaterial, ShieldExtension>;

/// Registers the embedded WGSL terrain height-splat, animated water, HDR unit armor & hex shield shaders.
pub struct TerrainSplatPlugin;

impl Plugin for TerrainSplatPlugin {
    fn build(&self, app: &mut App) {
        load_internal_asset!(
            app,
            TERRAIN_SPLAT_SHADER_HANDLE,
            "shaders/terrain_splat.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            WATER_SHADER_HANDLE,
            "shaders/water.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            UNIT_ARMOR_SHADER_HANDLE,
            "shaders/unit_armor.wgsl",
            Shader::from_wgsl
        );
        load_internal_asset!(
            app,
            SHIELD_SHADER_HANDLE,
            "shaders/shield.wgsl",
            Shader::from_wgsl
        );
        app.add_plugins((
            MaterialPlugin::<TerrainMaterial>::default(),
            MaterialPlugin::<WaterMaterial>::default(),
            MaterialPlugin::<UnitArmorMaterial>::default(),
            MaterialPlugin::<ShieldMaterial>::default(),
        ));
    }
}

#[allow(dead_code)]
mod biome_uniforms {
    use bevy::prelude::*;
    use bevy::render::render_resource::ShaderType;
    use sim_core::{BiomeTheme, Faction};

    /// Per-faction PBR armor shader uniforms for `shaders/unit_armor.wgsl`.
    #[derive(ShaderType, Reflect, Debug, Clone, Copy)]
    pub struct UnitArmorParams {
        /// xyz = faction Fresnel rim tint, w = rim intensity
        pub rim_and_power: Vec4,
        /// xyz = micro-panel energy vein emissive color, w = vein intensity
        pub vein_and_strength: Vec4,
        /// x = clearcoat specular boost, y = top-lit curvature contrast, z = faction mode (0..3), w = unused
        pub clearcoat_and_mode: Vec4,
    }

    impl UnitArmorParams {
        pub fn from_faction(faction: Faction) -> Self {
            match faction {
                Faction::Uef => Self {
                    rim_and_power: Vec4::new(0.42, 0.72, 1.00, 0.22),
                    vein_and_strength: Vec4::new(0.28, 0.82, 1.00, 0.10),
                    clearcoat_and_mode: Vec4::new(0.28, 0.22, 0.0, 0.0),
                },
                Faction::Cybran => Self {
                    rim_and_power: Vec4::new(1.00, 0.26, 0.34, 0.28),
                    vein_and_strength: Vec4::new(1.00, 0.14, 0.20, 0.42),
                    clearcoat_and_mode: Vec4::new(0.36, 0.26, 1.0, 0.0),
                },
                Faction::Aeon => Self {
                    rim_and_power: Vec4::new(0.36, 1.00, 0.74, 0.30),
                    vein_and_strength: Vec4::new(0.24, 1.00, 0.68, 0.34),
                    clearcoat_and_mode: Vec4::new(0.65, 0.20, 2.0, 0.0),
                },
                Faction::Seraphim => Self {
                    rim_and_power: Vec4::new(1.00, 0.80, 0.32, 0.32),
                    vein_and_strength: Vec4::new(1.00, 0.76, 0.22, 0.38),
                    clearcoat_and_mode: Vec4::new(0.55, 0.24, 3.0, 0.0),
                },
            }
        }
    }

    impl Default for UnitArmorParams {
        fn default() -> Self {
            Self::from_faction(Faction::Uef)
        }
    }

    /// Per-shield hexagonal Fresnel energy dome uniforms for `shaders/shield.wgsl`.
    #[derive(ShaderType, Reflect, Debug, Clone, Copy)]
    pub struct ShieldParams {
        /// xyz = linear RGB tint, w = base opacity multiplier
        pub color_and_alpha: Vec4,
        /// x = hp_frac (0..1), y = hit_pulse (0..1), z = phase, w = radius_scale
        pub state_and_hit: Vec4,
    }

    impl Default for ShieldParams {
        fn default() -> Self {
            Self {
                color_and_alpha: Vec4::new(0.18, 0.78, 1.0, 1.0),
                state_and_hit: Vec4::new(1.0, 0.0, 0.0, 1.0),
            }
        }
    }

    /// Per-biome uniform parameters driving `shaders/water.wgsl` (Ocean, Volcanic Magma, Arctic Sea, Desert Oasis).
    #[derive(ShaderType, Reflect, Debug, Clone, Copy)]
    pub struct WaterBiomeParams {
        /// xyz = deep water/crust color, w = mode (0=Ocean, 1=Volcanic Lava, 2=Arctic Ice Sea, 3=Desert Oasis)
        pub deep_and_mode: Vec4,
        /// xyz = shallow water / molten lava core color, w = base roughness
        pub shallow_and_rough: Vec4,
        /// xyz = shoreline foam / bright magma vein color, w = emissive strength
        pub foam_and_glow: Vec4,
        /// xyz = sky Fresnel reflection tint, w = wave animation speed multiplier
        pub sky_and_speed: Vec4,
    }

    impl WaterBiomeParams {
        pub fn from_biome(biome: BiomeTheme) -> Self {
            match biome {
                BiomeTheme::Temperate => Self {
                    deep_and_mode: Vec4::new(0.02, 0.08, 0.15, 0.0),
                    shallow_and_rough: Vec4::new(0.07, 0.28, 0.34, 0.06),
                    foam_and_glow: Vec4::new(0.80, 0.89, 0.93, 0.0),
                    sky_and_speed: Vec4::new(0.34, 0.48, 0.64, 1.0),
                },
                BiomeTheme::Volcanic => Self {
                    deep_and_mode: Vec4::new(0.07, 0.03, 0.03, 1.0),
                    shallow_and_rough: Vec4::new(1.00, 0.26, 0.03, 0.44),
                    foam_and_glow: Vec4::new(1.00, 0.72, 0.18, 2.35),
                    sky_and_speed: Vec4::new(0.36, 0.12, 0.06, 0.34),
                },
                BiomeTheme::Tundra => Self {
                    deep_and_mode: Vec4::new(0.02, 0.07, 0.16, 2.0),
                    shallow_and_rough: Vec4::new(0.24, 0.44, 0.58, 0.12),
                    foam_and_glow: Vec4::new(0.90, 0.96, 1.00, 0.0),
                    sky_and_speed: Vec4::new(0.62, 0.78, 0.94, 0.58),
                },
                BiomeTheme::Desert => Self {
                    deep_and_mode: Vec4::new(0.02, 0.14, 0.22, 3.0),
                    shallow_and_rough: Vec4::new(0.10, 0.44, 0.46, 0.05),
                    foam_and_glow: Vec4::new(0.92, 0.90, 0.80, 0.0),
                    sky_and_speed: Vec4::new(0.56, 0.62, 0.68, 0.88),
                },
            }
        }
    }

    impl Default for WaterBiomeParams {
        fn default() -> Self {
            Self::from_biome(BiomeTheme::Temperate)
        }
    }

    /// Per-biome uniform tinting & surface response for `shaders/terrain_splat.wgsl`.
    #[derive(ShaderType, Reflect, Debug, Clone, Copy)]
    pub struct TerrainBiomeParams {
        /// xyz = primary ground tint (grass/obsidian/snow/sand), w = biome recolor blend (0=photo temperate, ~0.92=recolored)
        pub grass_tint: Vec4,
        /// xyz = road/dirt/foothill tint, w = base roughness offset
        pub dirt_tint: Vec4,
        /// xyz = steep cliff rock tint, w = shoreline wet-glossiness multiplier
        pub rock_tint: Vec4,
        /// xyz = high-altitude peak dusting color, w = volcanic shoreline magma emissive intensity
        pub peak_and_glow: Vec4,
    }

    impl TerrainBiomeParams {
        pub fn from_biome(biome: BiomeTheme) -> Self {
            match biome {
                BiomeTheme::Temperate => Self {
                    grass_tint: Vec4::new(1.0, 1.0, 1.0, 0.0),
                    dirt_tint: Vec4::new(1.0, 1.0, 1.0, 0.0),
                    rock_tint: Vec4::new(1.0, 1.0, 1.0, 1.0),
                    peak_and_glow: Vec4::new(0.48, 0.52, 0.58, 0.0),
                },
                BiomeTheme::Volcanic => Self {
                    grass_tint: Vec4::new(0.28, 0.23, 0.24, 0.94),
                    dirt_tint: Vec4::new(0.40, 0.28, 0.22, -0.05),
                    rock_tint: Vec4::new(0.22, 0.19, 0.22, 0.45),
                    peak_and_glow: Vec4::new(0.46, 0.34, 0.28, 1.0),
                },
                BiomeTheme::Tundra => Self {
                    grass_tint: Vec4::new(0.76, 0.82, 0.90, 0.95),
                    dirt_tint: Vec4::new(0.52, 0.62, 0.74, -0.14),
                    rock_tint: Vec4::new(0.34, 0.44, 0.58, 1.15),
                    peak_and_glow: Vec4::new(0.88, 0.94, 0.99, 0.0),
                },
                BiomeTheme::Desert => Self {
                    grass_tint: Vec4::new(0.68, 0.52, 0.31, 0.92),
                    dirt_tint: Vec4::new(0.58, 0.36, 0.20, 0.06),
                    rock_tint: Vec4::new(0.52, 0.26, 0.16, 0.72),
                    peak_and_glow: Vec4::new(0.76, 0.60, 0.42, 0.0),
                },
            }
        }
    }

    impl Default for TerrainBiomeParams {
        fn default() -> Self {
            Self::from_biome(BiomeTheme::Temperate)
        }
    }
}

pub use biome_uniforms::{ShieldParams, TerrainBiomeParams, UnitArmorParams, WaterBiomeParams};

/// Hexagonal Fresnel energy shield shader extension driven by `globals.time` in `shaders/shield.wgsl`.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct ShieldExtension {
    #[uniform(100)]
    pub params: ShieldParams,
}

impl MaterialExtension for ShieldExtension {
    fn fragment_shader() -> ShaderRef {
        SHIELD_SHADER_HANDLE.into()
    }
}

/// Animated height-aware reflective water/lava/ice surface extension driven by `globals.time` in `shaders/water.wgsl`.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct WaterExtension {
    #[uniform(100)]
    pub params: WaterBiomeParams,
    #[texture(101)]
    #[sampler(102)]
    pub depth_map: Handle<Image>,
}

impl MaterialExtension for WaterExtension {
    fn fragment_shader() -> ShaderRef {
        WATER_SHADER_HANDLE.into()
    }
}

/// Per-faction PBR armor shader adding HDR glowing visors/reactors, faction Fresnel rim,
/// subtle animated energy seams, and clearcoat specular highlights.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct UnitArmorExtension {
    #[uniform(100)]
    pub params: UnitArmorParams,
}

impl MaterialExtension for UnitArmorExtension {
    fn fragment_shader() -> ShaderRef {
        UNIT_ARMOR_SHADER_HANDLE.into()
    }
}

/// Custom Bevy `MaterialExtension` blending 4 seamlessly-tiled high-res PBR terrain detail maps
/// + 3 derived Scharr normal maps over our live 512×512 Macro Albedo + Fog-of-War + Battle Crater texture.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct TerrainSplatExtension {
    #[texture(100)]
    #[sampler(101)]
    pub splat_map: Handle<Image>,
    #[texture(102)]
    #[sampler(103)]
    pub grass_detail: Handle<Image>,
    #[texture(104)]
    pub dirt_detail: Handle<Image>,
    #[texture(105)]
    pub rock_detail: Handle<Image>,
    #[texture(106)]
    pub concrete_detail: Handle<Image>,
    #[uniform(107)]
    pub biome: TerrainBiomeParams,
    #[texture(108)]
    pub grass_normal: Handle<Image>,
    #[texture(109)]
    pub dirt_normal: Handle<Image>,
    #[texture(110)]
    pub rock_normal: Handle<Image>,
}

impl MaterialExtension for TerrainSplatExtension {
    fn fragment_shader() -> ShaderRef {
        TERRAIN_SPLAT_SHADER_HANDLE.into()
    }
}

/// Build the 512×512 normalized RGBA biome splatmap (`R=Grass`, `G=Dirt/Road`, `B=Cliff`, `A=Concrete`)
/// and return `(gpu_image, raw_cpu_buffer)` so live concrete base aprons can be stamped under structures.
pub fn build_terrain_splat_map(terrain: &TerrainMap) -> (Image, Vec<u8>) {
    let size = 512usize;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let half = map_f * 0.5;
    let mut rgba = vec![0u8; size * size * 4];

    for tz in 0..size {
        for tx in 0..size {
            let wx = (tx as f32 + 0.5) / size as f32 * map_f;
            let wz = (tz as f32 + 0.5) / size as f32 * map_f;

            let hl = terrain.sample_height_f32((wx - 12.0).max(0.0), wz);
            let hr = terrain.sample_height_f32((wx + 12.0).min(map_f - 1.0), wz);
            let hd = terrain.sample_height_f32(wx, (wz - 12.0).max(0.0));
            let hu = terrain.sample_height_f32(wx, (wz + 12.0).min(map_f - 1.0));
            let normal = Vec3::new(hl - hr, 24.0, hd - hu).normalize();
            let steep = 1.0 - normal.y;
            let elev = terrain.sample_height_f32(wx, wz);

            let rock_w = ((steep - 0.07) / 0.11).clamp(0.0, 1.0).max(((elev - 82.0) / 35.0).clamp(0.0, 0.85));
            let scree_w = ((steep - 0.03) / 0.07).clamp(0.0, 1.0) * (1.0 - rock_w);

            // Worn diagonal dirt battle highways linking all 4 corner bases + pebble beaches around lakes!
            let d_diag1 = ((wx - half) - (wz - half)).abs() * 0.7071;
            let d_diag2 = ((wx - half) + (wz - half)).abs() * 0.7071;
            let d_road = d_diag1.min(d_diag2);
            let road_w = (1.0 - d_road / 95.0).clamp(0.0, 1.0).powi(2) * (1.0 - rock_w) * 0.85;
            let beach_w = ((25.2 - elev) / 5.6).clamp(0.0, 1.0) * (1.0 - rock_w);

            // Subtle worn dirt clearing right at each starting base blending naturally into grass & roads!
            let mut d_spawn = f32::MAX;
            for sp in &terrain.spawns {
                let d = Vec2::new(wx - sp.x.to_f32(), wz - sp.z.to_f32()).length();
                if d < d_spawn {
                    d_spawn = d;
                }
            }
            let spawn_clearing_w =
                (1.0 - d_spawn / 110.0).clamp(0.0, 1.0).powi(2) * (1.0 - rock_w) * 0.55;
            let concrete_w = 0.0f32;

            let dirt_w = (scree_w + road_w + beach_w + spawn_clearing_w).clamp(0.0, 1.0);
            let grass_w = (1.0 - rock_w - dirt_w).max(0.0);

            let sum = (grass_w + dirt_w + rock_w + concrete_w).max(0.001);
            let off = (tz * size + tx) * 4;
            rgba[off] = ((grass_w / sum) * 255.0) as u8;
            rgba[off + 1] = ((dirt_w / sum) * 255.0) as u8;
            rgba[off + 2] = ((rock_w / sum) * 255.0) as u8;
            rgba[off + 3] = ((concrete_w / sum) * 255.0) as u8;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba.clone(),
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    (img, rgba)
}

/// Stamp a soft-beveled industrial **Concrete Base Apron** directly into the 512×512 splatmap's
/// Alpha channel (`A=Concrete`) beneath a completed building so bases feel grounded in the terrain!
pub fn stamp_concrete_apron(splat_rgba: &mut [u8], wx: f32, wz: f32, radius_m: f32) {
    let size = 512usize;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let scale = size as f32 / map_f;
    let cx = wx * scale;
    let cz = wz * scale;
    let r_px = (radius_m * scale * 1.18).max(1.5);
    let r_pad = r_px.ceil() as i32 + 1;

    let min_x = (cx.floor() as i32 - r_pad).max(0) as usize;
    let max_x = (cx.ceil() as i32 + r_pad).min(size as i32 - 1) as usize;
    let min_z = (cz.floor() as i32 - r_pad).max(0) as usize;
    let max_z = (cz.ceil() as i32 + r_pad).min(size as i32 - 1) as usize;

    for tz in min_z..=max_z {
        for tx in min_x..=max_x {
            let dx = (tx as f32 + 0.5 - cx).abs();
            let dz = (tz as f32 + 0.5 - cz).abs();
            // Rounded chamfered square apron matching SupCom base foundations!
            let sq = dx.max(dz);
            let diag = (dx + dz) * 0.7071;
            let d = sq.max(diag * 0.90) / r_px;
            if d >= 1.12 {
                continue;
            }
            let mask = (1.0 - ((d - 0.62) / 0.50).clamp(0.0, 1.0)).powi(2);
            let target_a = (mask * 225.0) as u8;
            let off = (tz * size + tx) * 4;
            if target_a > splat_rgba[off + 3] {
                let keep = (255u16 - target_a as u16) as u32;
                let old_sum = (splat_rgba[off] as u32
                    + splat_rgba[off + 1] as u32
                    + splat_rgba[off + 2] as u32)
                    .max(1);
                splat_rgba[off] = ((splat_rgba[off] as u32 * keep) / old_sum).min(255) as u8;
                splat_rgba[off + 1] =
                    ((splat_rgba[off + 1] as u32 * keep) / old_sum).min(255) as u8;
                splat_rgba[off + 2] =
                    ((splat_rgba[off + 2] as u32 * keep) / old_sum).min(255) as u8;
                splat_rgba[off + 3] = target_a;
            }
        }
    }
}

/// Build a 512×512 linear water-depth & coastline proximity texture directly from `TerrainMap`
/// so `shaders/water.wgsl` renders true turquoise shallows, lapping white surf foam, and
/// glowing volcanic magma shorelines on EVERY preset, procedural map, and flooded nuke crater!
///
/// Channels:
/// - `R`: normalized underwater depth (`0.0` = land/shoreline, `1.0` = deep ocean >= 22 m below water)
/// - `G`: signed shoreline band (`0.5` = exact water level, `<0.5` = underwater, `>0.5` = land)
/// - `B`: local seafloor slope (`0.0` = flat beach, `1.0` = steep cliff)
/// - `A`: `255`
pub fn build_water_depth_map(terrain: &TerrainMap) -> Image {
    let size = 512usize;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let mut rgba = vec![0u8; size * size * 4];

    for tz in 0..size {
        for tx in 0..size {
            let wx = (tx as f32 + 0.5) / size as f32 * map_f;
            let wz = (tz as f32 + 0.5) / size as f32 * map_f;
            let elev = terrain.sample_height_f32(wx, wz);

            let hl = terrain.sample_height_f32((wx - 16.0).max(0.0), wz);
            let hr = terrain.sample_height_f32((wx + 16.0).min(map_f - 1.0), wz);
            let hd = terrain.sample_height_f32(wx, (wz - 16.0).max(0.0));
            let hu = terrain.sample_height_f32(wx, (wz + 16.0).min(map_f - 1.0));
            let ny = Vec3::new(hl - hr, 32.0, hd - hu).normalize().y;

            let depth_norm = ((WATER_LEVEL_M_F32 - elev) / 22.0).clamp(0.0, 1.0);
            let shore_signed = ((elev - WATER_LEVEL_M_F32 + 12.0) / 24.0).clamp(0.0, 1.0);
            let slope = ((1.0 - ny) * 2.5).clamp(0.0, 1.0);

            let off = (tz * size + tx) * 4;
            rgba[off] = (depth_norm * 255.0) as u8;
            rgba[off + 1] = (shore_signed * 255.0) as u8;
            rgba[off + 2] = (slope * 255.0) as u8;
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
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    img
}

/// Derive a crisp seamless linear tangent-space Normal Map (`Rgba8Unorm`) via 3×3 Scharr
/// gradient filtering over the micro-height channel (`.a`) of a terrain detail tile!
pub fn build_terrain_detail_normal_map(detail: &Image, strength: f32) -> Image {
    let w = detail.texture_descriptor.size.width as usize;
    let h = detail.texture_descriptor.size.height as usize;
    let src = &detail.data;
    let mut out = vec![0u8; w * h * 4];

    let sample_h = |x: usize, y: usize| -> f32 {
        src[(y * w + x) * 4 + 3] as f32 / 255.0
    };

    for y in 0..h {
        let ym = (y + h - 1) % h;
        let yp = (y + 1) % h;
        for x in 0..w {
            let xm = (x + w - 1) % w;
            let xp = (x + 1) % w;
            let gx = (3.0 * sample_h(xp, ym) + 10.0 * sample_h(xp, y) + 3.0 * sample_h(xp, yp))
                - (3.0 * sample_h(xm, ym) + 10.0 * sample_h(xm, y) + 3.0 * sample_h(xm, yp));
            let gy = (3.0 * sample_h(xm, yp) + 10.0 * sample_h(x, yp) + 3.0 * sample_h(xp, yp))
                - (3.0 * sample_h(xm, ym) + 10.0 * sample_h(x, ym) + 3.0 * sample_h(xp, ym));
            let n = Vec3::new((-gx / 16.0) * strength, (-gy / 16.0) * strength, 1.0).normalize();
            let off = (y * w + x) * 4;
            out[off] = ((n.x * 0.5 + 0.5) * 255.0) as u8;
            out[off + 1] = ((n.y * 0.5 + 0.5) * 255.0) as u8;
            out[off + 2] = ((n.z * 0.5 + 0.5) * 255.0) as u8;
            out[off + 3] = 255;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        out,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    img
}

/// Load photorealistic seamless 512×512 PBR terrain textures from `assets/textures/terrain_*.{png,jpg}`
/// (deriving micro-height into `.a` for height-based splat blending & crevice bump), falling back
/// cleanly to our toroidally-wrapped procedural detail tiles if disk files are absent.
pub fn build_seamless_detail_textures() -> (Image, Image, Image, Image) {
    let (proc_grass, proc_dirt, proc_rock, proc_concrete) = build_procedural_detail_textures();
    let grass = load_detail_tile_from_disk("terrain_grass").unwrap_or(proc_grass);
    let dirt = load_detail_tile_from_disk("terrain_dirt").unwrap_or(proc_dirt);
    let rock = load_detail_tile_from_disk("terrain_rock").unwrap_or(proc_rock);
    let concrete = load_detail_tile_from_disk("terrain_concrete").unwrap_or(proc_concrete);
    (grass, dirt, rock, concrete)
}

fn make_repeating_detail_image(size: u32, data: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    img
}

/// Load a terrain detail texture from `assets/textures/<stem>.{png,jpg}`, resize to 512×512,
/// gently smooth tile edges so there are zero tiling seams, and pack normalized micro-height into `.a`.
fn load_detail_tile_from_disk(stem: &str) -> Option<Image> {
    let candidates = [
        format!("assets/textures/{}.png", stem),
        format!("assets/textures/{}.jpg", stem),
        format!("assets/textures/{}.jpeg", stem),
    ];
    let path = candidates.iter().find(|p| Path::new(p).exists())?;
    let dyn_img = image::open(path).ok()?;
    let size = 512u32;
    let resized = dyn_img
        .resize_exact(size, size, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let s = size as usize;
    let src = resized.as_raw();
    let mut rgba = src.to_vec();

    // Subtle 18-pixel toroidal border cross-fade guarantees 100% invisible tile boundaries!
    let margin = 18usize;
    for y in 0..s {
        for x in 0..margin {
            let t = x as f32 / margin as f32;
            let w = 0.5 * (1.0 - t) * (1.0 - t);
            let opp_x = s - 1 - x;
            let i0 = (y * s + x) * 4;
            let i1 = (y * s + opp_x) * 4;
            for c in 0..3 {
                let a = src[i0 + c] as f32;
                let b = src[i1 + c] as f32;
                rgba[i0 + c] = (a * (1.0 - w) + b * w) as u8;
                rgba[i1 + c] = (b * (1.0 - w) + a * w) as u8;
            }
        }
    }
    let horiz = rgba.clone();
    for y in 0..margin {
        let t = y as f32 / margin as f32;
        let w = 0.5 * (1.0 - t) * (1.0 - t);
        let opp_y = s - 1 - y;
        for x in 0..s {
            let i0 = (y * s + x) * 4;
            let i1 = (opp_y * s + x) * 4;
            for c in 0..3 {
                let a = horiz[i0 + c] as f32;
                let b = horiz[i1 + c] as f32;
                rgba[i0 + c] = (a * (1.0 - w) + b * w) as u8;
                rgba[i1 + c] = (b * (1.0 - w) + a * w) as u8;
            }
        }
    }

    // Derive crisp normalized surface micro-height into the alpha channel for Height-Based PBR Splat Blending!
    let mut sum = 0.0f64;
    let mut lumas = vec![0.0f32; s * s];
    for i in 0..(s * s) {
        let off = i * 4;
        let l = (0.299 * rgba[off] as f32 + 0.587 * rgba[off + 1] as f32 + 0.114 * rgba[off + 2] as f32) / 255.0;
        lumas[i] = l;
        sum += l as f64;
    }
    let mean = (sum / (s * s) as f64) as f32;
    let mut var = 0.0f64;
    for &l in &lumas {
        let d = (l - mean) as f64;
        var += d * d;
    }
    let std = (var / (s * s) as f64).sqrt().max(0.04) as f32;
    for i in 0..(s * s) {
        let norm_h = ((lumas[i] - mean) / (std * 2.2) * 0.42 + 0.52).clamp(0.08, 0.96);
        rgba[i * 4 + 3] = (norm_h * 255.0) as u8;
    }

    println!("[Terrain] Loaded photorealistic detail texture: {}", path);
    Some(make_repeating_detail_image(size, rgba))
}

/// Fallback procedural generator: 4 genuinely seamless 256×256 PBR terrain detail textures
/// with micro-height packed into `.a`.
fn build_procedural_detail_textures() -> (Image, Image, Image, Image) {
    let size = 256usize;
    let mut grass = vec![0u8; size * size * 4];
    let mut dirt = vec![0u8; size * size * 4];
    let mut rock = vec![0u8; size * size * 4];
    let mut concrete = vec![0u8; size * size * 4];

    for y in 0..size {
        for x in 0..size {
            let off = (y * size + x) * 4;

            // Periodic multi-octave noise (guaranteed 100% seamless across tile edges!).
            let f1 = periodic_fbm(x, y, size, 16, 11);
            let f2 = periodic_fbm(x, y, size, 32, 37);
            let f3 = periodic_fbm(x, y, size, 64, 73);
            let micro = periodic_hash(x, y, size, 101);

            // 1. Grass: dappled meadow blades, subtle clover tufts & mossy grain.
            let blade = (f3 * 0.45 + f2 * 0.35 + micro * 0.20).clamp(0.0, 1.0);
            let g_r = 0.26 + blade * 0.16;
            let g_g = 0.36 + blade * 0.20 + f1 * 0.06;
            let g_b = 0.20 + blade * 0.12;
            grass[off] = (g_r.clamp(0.0, 1.0) * 255.0) as u8;
            grass[off + 1] = (g_g.clamp(0.0, 1.0) * 255.0) as u8;
            grass[off + 2] = (g_b.clamp(0.0, 1.0) * 255.0) as u8;
            grass[off + 3] = ((0.20 + blade * 0.65).clamp(0.0, 1.0) * 255.0) as u8;

            // 2. Dirt / Gravel road: crisp pebbles & granular dusty earth.
            let pebble = if micro > 0.86 { 0.16 } else if micro < 0.12 { -0.14 } else { 0.0 };
            let d_v = (0.38 + f2 * 0.18 + f3 * 0.14 + pebble).clamp(0.14, 0.90);
            dirt[off] = ((d_v * 1.10).min(1.0) * 255.0) as u8;
            dirt[off + 1] = ((d_v * 0.98).min(1.0) * 255.0) as u8;
            dirt[off + 2] = ((d_v * 0.80).min(1.0) * 255.0) as u8;
            dirt[off + 3] = ((0.22 + f2 * 0.40 + pebble * 1.6).clamp(0.05, 0.96) * 255.0) as u8;

            // 3. Stratified Volcanic Cliff Rock: sharp horizontal strata + fractured crack lines.
            let warp = (f1 - 0.5) * 26.0;
            let strata_band = ((y as f32 + warp) * std::f32::consts::TAU / 32.0).sin() * 0.5 + 0.5;
            let crack = if (f3 - 0.5).abs() < 0.035 { -0.22 } else { 0.0 };
            let r_v = (0.30 + strata_band * 0.22 + f2 * 0.16 + micro * 0.06 + crack).clamp(0.10, 0.90);
            rock[off] = ((r_v * 0.98) * 255.0) as u8;
            rock[off + 1] = ((r_v * 0.97) * 255.0) as u8;
            rock[off + 2] = ((r_v * 1.04).min(1.0) * 255.0) as u8;
            rock[off + 3] = ((0.18 + strata_band * 0.55 + crack * 1.2).clamp(0.05, 0.96) * 255.0) as u8;

            // 4. Industrial UEF Concrete Base Pad: expansion tile seams, corner bolts & subtle wear.
            let mx = x % 64;
            let my = y % 64;
            let seam = mx <= 1 || mx >= 63 || my <= 1 || my >= 63;
            let bevel = !seam && (mx == 2 || my == 2);
            let bolt = (mx.min(64 - mx) == 6) && (my.min(64 - my) == 6);
            let (c_v, c_h) = if seam {
                (0.22, 0.12)
            } else if bolt {
                (0.32, 0.35)
            } else if bevel {
                (0.56, 0.85)
            } else {
                (0.42 + f2 * 0.10 + micro * 0.05, 0.68 + f2 * 0.12)
            };
            concrete[off] = ((c_v * 0.96) * 255.0) as u8;
            concrete[off + 1] = ((c_v * 1.00) * 255.0) as u8;
            concrete[off + 2] = ((c_v * 1.05).min(1.0) * 255.0) as u8;
            concrete[off + 3] = (c_h.clamp(0.05, 0.96) * 255.0) as u8;
        }
    }

    (
        make_repeating_detail_image(size as u32, grass),
        make_repeating_detail_image(size as u32, dirt),
        make_repeating_detail_image(size as u32, rock),
        make_repeating_detail_image(size as u32, concrete),
    )
}

/// Generate procedural 6-face HDR-tinted Sky/Ground Reflection Cubemaps (`diffuse`, `specular`)
/// for Bevy's `EnvironmentMapLight` IBL so metallic UEF steel & barrels catch real sky reflections!
pub fn build_sky_ibl_cubemaps() -> (Image, Image) {
    let make_cube = |size: usize, sun_sharpness: f32, sun_boost: f32| -> Image {
        let mut data = vec![0u8; size * size * 6 * 4];
        let sun_dir = Vec3::new(-0.58, 0.58, 0.56).normalize();

        for face in 0..6usize {
            for py in 0..size {
                for px in 0..size {
                    let u = ((px as f32 + 0.5) / size as f32) * 2.0 - 1.0;
                    let v = ((py as f32 + 0.5) / size as f32) * 2.0 - 1.0;
                    let dir = match face {
                        0 => Vec3::new(1.0, -v, -u),  // +X
                        1 => Vec3::new(-1.0, -v, u),  // -X
                        2 => Vec3::new(u, 1.0, v),    // +Y (sky zenith)
                        3 => Vec3::new(u, -1.0, -v),  // -Y (ground bounce)
                        4 => Vec3::new(u, -v, 1.0),   // +Z
                        _ => Vec3::new(-u, -v, -1.0), // -Z
                    }
                    .normalize();

                    let col = if dir.y >= 0.0 {
                        let t = dir.y.powf(0.65);
                        let horizon = Vec3::new(0.62, 0.72, 0.84);
                        let zenith = Vec3::new(0.18, 0.34, 0.58);
                        let sky = horizon.lerp(zenith, t);
                        let sun = dir.dot(sun_dir).max(0.0).powf(sun_sharpness) * sun_boost;
                        sky + Vec3::new(1.0, 0.90, 0.72) * sun
                    } else {
                        let g = (-dir.y).powf(0.5);
                        Vec3::new(0.42, 0.48, 0.44).lerp(Vec3::new(0.18, 0.24, 0.18), g)
                    };

                    let idx = ((face * size + py) * size + px) * 4;
                    data[idx] = (col.x.clamp(0.0, 1.0) * 255.0) as u8;
                    data[idx + 1] = (col.y.clamp(0.0, 1.0) * 255.0) as u8;
                    data[idx + 2] = (col.z.clamp(0.0, 1.0) * 255.0) as u8;
                    data[idx + 3] = 255;
                }
            }
        }

        let mut img = Image::new(
            Extent3d {
                width: size as u32,
                height: size as u32,
                depth_or_array_layers: 6,
            },
            TextureDimension::D2,
            data,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        img.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::Cube),
            ..default()
        });
        img.sampler = ImageSampler::linear();
        img
    };

    (make_cube(32, 4.0, 0.45), make_cube(64, 24.0, 1.25))
}

#[inline]
fn periodic_hash(x: usize, y: usize, period: usize, seed: u32) -> f32 {
    let wx = (x % period) as u32;
    let wy = (y % period) as u32;
    let mut h = wx
        .wrapping_mul(374_761_393)
        .wrapping_add(wy.wrapping_mul(668_265_263))
        .wrapping_add(seed.wrapping_mul(1_442_695_041));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h & 0xFFFF) as f32 / 65535.0
}

#[inline]
fn periodic_fbm(x: usize, y: usize, size: usize, freq: usize, seed: u32) -> f32 {
    let fx = (x as f32 / size as f32) * freq as f32;
    let fy = (y as f32 / size as f32) * freq as f32;
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let u = fx - x0 as f32;
    let v = fy - y0 as f32;
    let su = u * u * (3.0 - 2.0 * u);
    let sv = v * v * (3.0 - 2.0 * v);

    let n00 = periodic_hash(x0, y0, freq, seed);
    let n10 = periodic_hash(x0 + 1, y0, freq, seed);
    let n01 = periodic_hash(x0, y0 + 1, freq, seed);
    let n11 = periodic_hash(x0 + 1, y0 + 1, freq, seed);
    (n00 * (1.0 - su) + n10 * su) * (1.0 - sv) + (n01 * (1.0 - su) + n11 * su) * sv
}
