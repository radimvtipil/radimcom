use crate::camera::StrategicCamera;
use bevy::image::ImageSampler;
use bevy::pbr::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{ProjectileKind, TeamId, UnitKind};
use std::collections::HashMap;

const MAX_BILLBOARDS: usize = 220;
const MAX_EXPLOSION_LIGHTS: usize = 8;

/// Dynamic short-lived 3D PointLight emitted by explosions, artillery impacts & ACU nukes.
#[derive(Component)]
pub struct ExplosionLight {
    pub age: f32,
    pub lifetime: f32,
    pub peak_intensity: f32,
}

#[derive(Resource)]
pub struct VfxAssets {
    pub quad_mesh: Handle<Mesh>,
    pub spark_mesh: Handle<Mesh>,
    pub proj_mesh: Handle<Mesh>,
    pub nuke_sphere_mesh: Handle<Mesh>,
    pub nuke_torus_mesh: Handle<Mesh>,
    pub nuke_stem_mesh: Handle<Mesh>,
    pub ground_quad_mesh: Handle<Mesh>,
    pub shockwave_ring_mesh: Handle<Mesh>,
    pub beam_cyl_mesh: Handle<Mesh>,
    pub debris_mesh: Handle<Mesh>,
    pub mat_contact_shadow: Handle<StandardMaterial>,
    pub mat_air_shadow: Handle<StandardMaterial>,
    pub mat_shock_orange: Handle<StandardMaterial>,
    pub mat_shock_cyan: Handle<StandardMaterial>,
    pub mat_shock_gold: Handle<StandardMaterial>,
    pub mat_shock_nuke: Handle<StandardMaterial>,
    pub mat_beam_microwave_core: Handle<StandardMaterial>,
    pub mat_beam_microwave_halo: Handle<StandardMaterial>,
    pub mat_beam_phason_core: Handle<StandardMaterial>,
    pub mat_beam_phason_halo: Handle<StandardMaterial>,
    pub mat_beam_storm_core: Handle<StandardMaterial>,
    pub mat_beam_tmd: Handle<StandardMaterial>,
    pub mat_debris_dark: Handle<StandardMaterial>,
    pub mat_blast_orange: Handle<StandardMaterial>,
    pub mat_blast_yellow: Handle<StandardMaterial>,
    pub mat_blast_cyan: Handle<StandardMaterial>,
    pub mat_blast_crimson: Handle<StandardMaterial>,
    pub mat_blast_emerald: Handle<StandardMaterial>,
    pub mat_blast_gold: Handle<StandardMaterial>,
    pub mat_blast_nuke: Handle<StandardMaterial>,
    pub mat_nuke_core: Handle<StandardMaterial>,
    pub mat_nuke_fireball: Handle<StandardMaterial>,
    pub mat_nuke_condensation: Handle<StandardMaterial>,
    pub mat_nuke_ash: Handle<StandardMaterial>,
    pub mat_smoke_dark: Handle<StandardMaterial>,
    pub mat_smoke_trail: Handle<StandardMaterial>,
    pub mat_dust: Handle<StandardMaterial>,
    pub mat_water_spray: Handle<StandardMaterial>,
    pub mat_spark: Handle<StandardMaterial>,
    pub mat_proj_blue: Handle<StandardMaterial>,
    pub mat_proj_red: Handle<StandardMaterial>,
    pub mat_proj_green: Handle<StandardMaterial>,
    pub mat_proj_gold: Handle<StandardMaterial>,
    pub mat_proj_shell: Handle<StandardMaterial>,
    pub mat_proj_artillery: Handle<StandardMaterial>,
    pub mat_proj_acu: Handle<StandardMaterial>,
    pub mat_proj_cybran_laser: Handle<StandardMaterial>,
    pub mat_proj_aeon_plasma: Handle<StandardMaterial>,
    pub mat_proj_seraphim_plasma: Handle<StandardMaterial>,
    pub icon_materials: HashMap<(UnitKind, TeamId), Handle<StandardMaterial>>,
}

#[derive(Component)]
pub struct ExplosionFlash {
    pub age: f32,
    pub lifetime: f32,
    pub start_scale: f32,
    pub end_scale: f32,
    pub velocity: Vec3,
    pub gravity: f32,
    pub is_billboard: bool,
    pub roll: f32,
    pub spin: f32,
}

/// Animated 3D volumetric component of a towering Strategic Nuclear Mushroom Cloud!
#[derive(Component)]
pub struct NukeMushroomPart {
    pub age: f32,
    pub delay: f32,
    pub lifetime: f32,
    pub base_pos: Vec3,
    pub start_y: f32,
    pub end_y: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_y: f32,
}

/// Animated 3D expanding volumetric shockwave ring mesh replacing flat 1px wireframe circles!
#[derive(Component)]
pub struct ShockwaveRing {
    pub age: f32,
    pub lifetime: f32,
    pub start_radius: f32,
    pub end_radius: f32,
    pub thickness: f32,
}

/// Tumbling 3D armor debris chunk with gravity and ground bounce on heavy unit destruction!
#[derive(Component)]
pub struct DebrisChunk {
    pub age: f32,
    pub lifetime: f32,
    pub velocity: Vec3,
    pub ang_vel: Vec3,
    pub ground_y: f32,
    pub scale: f32,
}

/// Generate a soft feathered radial ambient-occlusion contact shadow texture for grounding units & buildings.
fn build_contact_shadow_texture() -> Image {
    let size = 64usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let r = (u * u + v * v).sqrt();
            let a = (1.0 - r).clamp(0.0, 1.0).powf(1.85) * 0.62;
            let off = (y * size + x) * 4;
            rgba[off] = 6;
            rgba[off + 1] = 10;
            rgba[off + 2] = 16;
            rgba[off + 3] = (a * 255.0) as u8;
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
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

/// Generate a soft turbulent radial smoke cloud sprite (RGBA8, smooth alpha falloff to 0 at edges).
fn build_smoke_sprite_texture() -> Image {
    let size = 128usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let r = (u * u + v * v).sqrt();
            let ang = v.atan2(u);
            // Layered soft puffy billow lobes so clouds look organic, never circular discs!
            let lobes = 0.14 * (ang * 3.0 + r * 4.0).sin()
                + 0.09 * (ang * 5.0 - r * 6.0).cos()
                + 0.05 * (u * 7.0).sin() * (v * 7.0).cos();
            let rad = (r + lobes).clamp(0.0, 1.5);
            let alpha = (1.0 - rad).clamp(0.0, 1.0).powf(1.85) * 0.78;
            let shade = (0.72 + (1.0 - rad).clamp(0.0, 1.0) * 0.28 + lobes * 0.4).clamp(0.45, 1.0);
            let c = (shade * 255.0) as u8;
            let off = (y * size + x) * 4;
            rgba[off] = c;
            rgba[off + 1] = c;
            rgba[off + 2] = c;
            rgba[off + 3] = (alpha * 255.0) as u8;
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
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

/// Generate a blazing additive fiery explosion & plasma starburst billboard sprite!
fn build_blast_sprite_texture() -> Image {
    let size = 128usize;
    let mut rgba = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let r = (u * u + v * v).sqrt();
            let ang = v.atan2(u);
            let rays = (ang * 6.0).sin().abs() * 0.16 + (ang * 11.0 + 1.2).cos().abs() * 0.10;
            let core = (1.0 - r * 1.15).clamp(0.0, 1.0).powf(2.4);
            let corona = (1.0 - (r - rays)).clamp(0.0, 1.0).powf(2.2) * 0.72;
            let intensity = (core + corona).clamp(0.0, 1.0);
            let hot = core.powf(1.5);
            let off = (y * size + x) * 4;
            rgba[off] = (intensity * 255.0) as u8;
            rgba[off + 1] = ((intensity * 0.85 + hot * 0.15).min(1.0) * 255.0) as u8;
            rgba[off + 2] = ((intensity * 0.55 + hot * 0.45).min(1.0) * 255.0) as u8;
            rgba[off + 3] = (intensity * 255.0) as u8;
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
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

pub fn setup_vfx_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let quad_mesh = meshes.add(Rectangle::new(2.0, 2.0));
    let spark_mesh = meshes.add(Cuboid::new(0.42, 0.42, 2.4));
    let proj_mesh = meshes.add(Sphere::new(1.0).mesh().ico(1).unwrap());
    let nuke_sphere_mesh = meshes.add(Sphere::new(1.0).mesh().ico(3).unwrap());
    let nuke_torus_mesh = meshes.add(Torus::new(0.45, 1.0));
    let nuke_stem_mesh = meshes.add(Cylinder::new(1.0, 1.0));
    let ground_quad_mesh = meshes.add(Plane3d::default().mesh().size(2.0, 2.0));
    let shockwave_ring_mesh = meshes.add(Torus::new(0.91, 1.0));
    let beam_cyl_mesh = meshes.add(Cylinder::new(1.0, 1.0));
    let debris_mesh = meshes.add(Cuboid::new(1.3, 0.42, 0.88));

    let shadow_tex = images.add(build_contact_shadow_texture());
    let mat_contact_shadow = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, 0.85),
        base_color_texture: Some(shadow_tex.clone()),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        depth_bias: 2.0,
        ..default()
    });
    let mat_air_shadow = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, 0.48),
        base_color_texture: Some(shadow_tex),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        depth_bias: 2.0,
        ..default()
    });

    let mat_shock_orange = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(4.6, 1.75, 0.25),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_shock_cyan = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.95, 3.8, 5.2),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_shock_gold = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(4.4, 3.2, 0.65),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_shock_nuke = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(5.8, 6.8, 8.8),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });

    let mat_beam_microwave_core = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(10.0, 3.6, 4.2),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_beam_microwave_halo = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(5.8, 0.22, 0.55),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_beam_phason_core = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(4.8, 10.0, 8.2),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_beam_phason_halo = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.35, 6.4, 3.4),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_beam_storm_core = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(6.2, 8.8, 10.0),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_beam_tmd = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(2.4, 6.6, 8.6),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let mat_debris_dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.17, 0.18),
        metallic: 0.65,
        perceptual_roughness: 0.58,
        ..default()
    });

    let mat_nuke_core = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(9.5, 8.6, 6.4),
        unlit: true,
        alpha_mode: AlphaMode::Add,
        ..default()
    });
    let mat_nuke_fireball = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(5.8, 1.85, 0.28),
        emissive: LinearRgba::new(4.2, 1.25, 0.16, 1.0),
        perceptual_roughness: 0.85,
        ..default()
    });
    let mat_nuke_condensation = materials.add(StandardMaterial {
        base_color: Color::srgba(0.95, 0.97, 1.0, 0.42),
        emissive: LinearRgba::new(1.6, 1.75, 2.0, 1.0),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_nuke_ash = materials.add(StandardMaterial {
        base_color: Color::srgba(0.28, 0.15, 0.09, 0.90),
        emissive: LinearRgba::new(1.35, 0.36, 0.06, 1.0),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 0.95,
        ..default()
    });

    let smoke_tex = images.add(build_smoke_sprite_texture());
    let blast_tex = images.add(build_blast_sprite_texture());

    let mat_blast_orange = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(5.5, 2.2, 0.35),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_yellow = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(4.8, 3.8, 1.0),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_cyan = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(1.4, 4.6, 6.2),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_crimson = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(7.2, 0.65, 1.35),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_emerald = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.55, 7.6, 3.8),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_gold = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(8.6, 5.8, 0.95),
        base_color_texture: Some(blast_tex.clone()),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_blast_nuke = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(7.5, 9.2, 11.5),
        base_color_texture: Some(blast_tex),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_smoke_dark = materials.add(StandardMaterial {
        base_color: Color::srgba(0.18, 0.17, 0.19, 0.72),
        base_color_texture: Some(smoke_tex.clone()),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_smoke_trail = materials.add(StandardMaterial {
        base_color: Color::srgba(0.65, 0.63, 0.60, 0.42),
        base_color_texture: Some(smoke_tex.clone()),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_dust = materials.add(StandardMaterial {
        base_color: Color::srgba(0.46, 0.41, 0.33, 0.44),
        base_color_texture: Some(smoke_tex.clone()),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_water_spray = materials.add(StandardMaterial {
        base_color: Color::srgba(0.84, 0.94, 0.98, 0.72),
        base_color_texture: Some(smoke_tex),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let mat_spark = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.92, 0.55),
        emissive: LinearRgba::rgb(6.0, 4.5, 1.0),
        unlit: true,
        ..default()
    });
    let mat_proj_blue = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.9, 3.8, 6.2),
        unlit: true,
        ..default()
    });
    let mat_proj_red = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(6.2, 1.4, 0.5),
        unlit: true,
        ..default()
    });
    let mat_proj_green = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.8, 5.8, 2.2),
        unlit: true,
        ..default()
    });
    let mat_proj_gold = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(6.2, 4.8, 0.8),
        unlit: true,
        ..default()
    });
    let mat_proj_shell = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(5.8, 4.6, 1.4),
        unlit: true,
        ..default()
    });
    let mat_proj_artillery = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(6.8, 2.6, 0.35),
        unlit: true,
        ..default()
    });
    let mat_proj_acu = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(2.0, 6.4, 8.2),
        unlit: true,
        ..default()
    });
    let mat_proj_cybran_laser = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(8.8, 0.72, 1.45),
        unlit: true,
        ..default()
    });
    let mat_proj_aeon_plasma = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(0.65, 8.4, 4.4),
        unlit: true,
        ..default()
    });
    let mat_proj_seraphim_plasma = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(9.4, 6.2, 0.95),
        unlit: true,
        ..default()
    });

    // Generate authentic filled SupCom-style strategic icon materials for all UEF unit kinds × 8 teams!
    let mut icon_materials = HashMap::new();
    for &kind in &UnitKind::ALL_KINDS {
        let tex = images.add(build_strategic_icon_texture(kind));
        for team in 0..sim_core::MAX_PLAYERS as u8 {
            let tint = match (team, kind == UnitKind::Acu || kind.is_experimental()) {
                (0, true) => Color::linear_rgb(0.45, 2.2, 3.2),
                (0, false) => Color::srgba(0.24, 0.76, 1.0, 0.96),
                (1, true) => Color::linear_rgb(3.2, 0.55, 0.35),
                (1, false) => Color::srgba(1.0, 0.28, 0.24, 0.96),
                (2, true) => Color::linear_rgb(0.45, 3.0, 1.4),
                (2, false) => Color::srgba(0.24, 0.92, 0.48, 0.96),
                (3, true) => Color::linear_rgb(3.2, 2.4, 0.45),
                (3, false) => Color::srgba(1.0, 0.80, 0.24, 0.96),
                (4, true) => Color::linear_rgb(2.2, 0.85, 3.4),
                (4, false) => Color::srgba(0.72, 0.42, 1.0, 0.96),
                (5, true) => Color::linear_rgb(3.4, 1.5, 0.35),
                (5, false) => Color::srgba(1.0, 0.56, 0.20, 0.96),
                (6, true) => Color::linear_rgb(0.35, 3.0, 3.2),
                (6, false) => Color::srgba(0.22, 0.90, 0.96, 0.96),
                (_, true) => Color::linear_rgb(3.4, 0.75, 2.2),
                (_, false) => Color::srgba(0.96, 0.36, 0.74, 0.96),
            };
            let mat = materials.add(StandardMaterial {
                base_color: tint,
                base_color_texture: Some(tex.clone()),
                alpha_mode: AlphaMode::Blend,
                unlit: true,
                cull_mode: None,
                ..default()
            });
            icon_materials.insert((kind, team), mat);
        }
    }

    commands.insert_resource(VfxAssets {
        quad_mesh,
        spark_mesh,
        proj_mesh,
        nuke_sphere_mesh,
        nuke_torus_mesh,
        nuke_stem_mesh,
        ground_quad_mesh,
        shockwave_ring_mesh,
        beam_cyl_mesh,
        debris_mesh,
        mat_contact_shadow,
        mat_air_shadow,
        mat_shock_orange,
        mat_shock_cyan,
        mat_shock_gold,
        mat_shock_nuke,
        mat_beam_microwave_core,
        mat_beam_microwave_halo,
        mat_beam_phason_core,
        mat_beam_phason_halo,
        mat_beam_storm_core,
        mat_beam_tmd,
        mat_debris_dark,
        mat_blast_orange,
        mat_blast_yellow,
        mat_blast_cyan,
        mat_blast_crimson,
        mat_blast_emerald,
        mat_blast_gold,
        mat_blast_nuke,
        mat_nuke_core,
        mat_nuke_fireball,
        mat_nuke_condensation,
        mat_nuke_ash,
        mat_smoke_dark,
        mat_smoke_trail,
        mat_dust,
        mat_water_spray,
        mat_spark,
        mat_proj_blue,
        mat_proj_red,
        mat_proj_green,
        mat_proj_gold,
        mat_proj_shell,
        mat_proj_artillery,
        mat_proj_acu,
        mat_proj_cybran_laser,
        mat_proj_aeon_plasma,
        mat_proj_seraphim_plasma,
        icon_materials,
    });
}

/// Spawn soft additive fiery blast billboards, swirling dark smoke clouds, flying sparks & dynamic 3D PointLights!
pub fn spawn_3d_flash(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    active_lights: &mut usize,
    pos: Vec3,
    radius: f32,
    kind: ProjectileKind,
    is_acu_nuke: bool,
    is_muzzle: bool,
) {
    if !is_acu_nuke && *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;

    let mat = if is_acu_nuke {
        assets.mat_blast_nuke.clone()
    } else {
        match kind {
            ProjectileKind::Artillery | ProjectileKind::Bomb | ProjectileKind::Missile => {
                assets.mat_blast_orange.clone()
            }
            ProjectileKind::StrategicNuke => assets.mat_blast_nuke.clone(),
            ProjectileKind::CybranLaser => assets.mat_blast_crimson.clone(),
            ProjectileKind::AeonPlasma => assets.mat_blast_emerald.clone(),
            ProjectileKind::SeraphimPlasma => assets.mat_blast_gold.clone(),
            ProjectileKind::AcuBlast | ProjectileKind::Plasma | ProjectileKind::Torpedo => {
                assets.mat_blast_cyan.clone()
            }
            ProjectileKind::Shell | ProjectileKind::Flak => assets.mat_blast_yellow.clone(),
        }
    };

    let (start_scale, end_scale, lifetime, rise_speed) = if is_acu_nuke {
        (12.0, radius * 1.35, 2.0, 18.0)
    } else if is_muzzle {
        (radius * 0.9, radius * 0.25, 0.08, 0.0)
    } else {
        (radius * 0.45, radius * 1.25, 0.32, 8.0)
    };

    let seed = ((pos.x * 17.0 + pos.z * 31.0) as i32).unsigned_abs();
    let roll = (seed % 360) as f32 * 0.01745;

    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(mat),
        Transform::from_translation(pos + Vec3::new(0.0, radius * 0.15, 0.0))
            .with_scale(Vec3::splat(start_scale)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime,
            start_scale,
            end_scale,
            velocity: Vec3::new(0.0, rise_speed, 0.0),
            gravity: 0.0,
            is_billboard: true,
            roll,
            spin: if is_muzzle { 0.0 } else { 1.4 },
        },
    ));

    // Dynamic 3D PointLight illuminates nearby armor, pine trees & terrain craters (including heavy muzzle flashes!).
    let heavy_muzzle = is_muzzle && radius >= 4.0;
    if ((!is_muzzle && (radius >= 7.5 || is_acu_nuke)) || heavy_muzzle)
        && (*active_lights < MAX_EXPLOSION_LIGHTS || is_acu_nuke)
    {
        *active_lights += 1;
        let (light_col, peak_intensity, range, light_life) = if is_acu_nuke {
            (Color::srgb(0.60, 0.90, 1.0), 85_000_000.0, 520.0, 2.2)
        } else if heavy_muzzle {
            let col = match kind {
                ProjectileKind::AcuBlast => Color::srgb(0.32, 0.88, 1.0),
                ProjectileKind::CybranLaser => Color::srgb(1.0, 0.28, 0.34),
                ProjectileKind::AeonPlasma => Color::srgb(0.30, 1.0, 0.70),
                _ => Color::srgb(1.0, 0.72, 0.32),
            };
            let power = (radius * 1_100_000.0).clamp(4_500_000.0, 18_000_000.0);
            (col, power, 95.0 + radius * 4.5, 0.14)
        } else if kind == ProjectileKind::AcuBlast {
            (Color::srgb(0.32, 0.86, 1.0), 9_000_000.0, 110.0, 0.35)
        } else {
            (Color::srgb(1.0, 0.56, 0.18), 11_000_000.0, 130.0, 0.42)
        };
        commands.spawn((
            PointLight {
                color: light_col,
                intensity: peak_intensity,
                range,
                shadows_enabled: false,
                ..default()
            },
            Transform::from_translation(pos + Vec3::new(0.0, radius * 0.45 + 4.0, 0.0)),
            ExplosionLight {
                age: 0.0,
                lifetime: light_life,
                peak_intensity,
            },
        ));
    }

    // Swirling alpha-blended dark smoke clouds rising from artillery impacts, deaths, and ACU nukes!
    if !is_muzzle && (radius >= 7.5 || is_acu_nuke) && *active_count + 2 < MAX_BILLBOARDS {
        let puffs = if is_acu_nuke { 4 } else { 2 };
        for p in 0..puffs {
            *active_count += 1;
            let ang = ((seed + p * 113) as f32) * 0.618 * std::f32::consts::TAU;
            let off = Vec3::new(ang.cos() * radius * 0.22, radius * 0.25, ang.sin() * radius * 0.22);
            commands.spawn((
                Mesh3d(assets.quad_mesh.clone()),
                MeshMaterial3d(assets.mat_smoke_dark.clone()),
                Transform::from_translation(pos + off).with_scale(Vec3::splat(radius * 0.5)),
                NotShadowCaster,
                ExplosionFlash {
                    age: 0.0,
                    lifetime: if is_acu_nuke { 3.5 } else { 1.1 + p as f32 * 0.25 },
                    start_scale: radius * 0.48,
                    end_scale: radius * (1.35 + p as f32 * 0.25),
                    velocity: Vec3::new(
                        ang.cos() * 4.5,
                        if is_acu_nuke { 24.0 } else { 10.0 + p as f32 * 3.0 },
                        ang.sin() * 4.5,
                    ),
                    gravity: 0.0,
                    is_billboard: true,
                    roll: roll + p as f32 * 1.1,
                    spin: if p % 2 == 0 { 0.7 } else { -0.7 },
                },
            ));
        }
    }

    // Arcing glowing metallic spark shards on shell & artillery impacts!
    if !is_muzzle && radius >= 6.0 && *active_count + 3 < MAX_BILLBOARDS {
        let spark_count = if is_acu_nuke { 8 } else { 3 };
        for s in 0..spark_count {
            *active_count += 1;
            let ang = ((seed.wrapping_add(s * 97)) as f32 * 0.618) * std::f32::consts::TAU;
            let spd = if is_acu_nuke { 95.0 } else { 26.0 + (s as f32) * 8.0 };
            let vel = Vec3::new(ang.cos() * spd, spd * 0.85, ang.sin() * spd);
            let rot = Quat::from_rotation_arc(Vec3::Z, vel.normalize_or_zero());
            commands.spawn((
                Mesh3d(assets.spark_mesh.clone()),
                MeshMaterial3d(assets.mat_spark.clone()),
                Transform::from_translation(pos + Vec3::new(0.0, 1.5, 0.0))
                    .with_rotation(rot)
                    .with_scale(Vec3::splat(if is_acu_nuke { 2.4 } else { 1.0 })),
                NotShadowCaster,
                ExplosionFlash {
                    age: 0.0,
                    lifetime: if is_acu_nuke { 1.4 } else { 0.42 },
                    start_scale: 1.0,
                    end_scale: 0.2,
                    velocity: vel,
                    gravity: 58.0,
                    is_billboard: false,
                    roll: 0.0,
                    spin: 0.0,
                },
            ));
        }
    }
}

/// Spawn a soft tan dust puff behind moving tanks/vehicles.
pub fn spawn_dust_puff(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_dust.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 1.6, 0.0)).with_scale(Vec3::splat(2.0)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 0.70,
            start_scale: 1.8,
            end_scale: 5.5,
            velocity: Vec3::new(0.0, 3.2, 0.0),
            gravity: 0.0,
            is_billboard: true,
            roll: (pos.x + pos.z) * 0.1,
            spin: 0.55,
        },
    ));
}

/// Spawn a lingering pale smoke wisp trailing behind an arcing Lobo artillery shell!
pub fn spawn_artillery_smoke_wisp(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_smoke_trail.clone()),
        Transform::from_translation(pos).with_scale(Vec3::splat(1.8)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 0.85,
            start_scale: 1.6,
            end_scale: 5.2,
            velocity: Vec3::new(0.0, 2.4, 0.0),
            gravity: 0.0,
            is_billboard: true,
            roll: pos.y * 0.2,
            spin: -0.6,
        },
    ));
}

/// Spawn a dense curling exhaust smoke & ember ribbon puff behind live missiles & strategic nukes!
pub fn spawn_missile_trail_puff(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    is_nuke: bool,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    let seed = ((pos.x * 11.3 + pos.z * 23.7 + pos.y * 5.1) as i32).unsigned_abs();
    let roll = (seed % 360) as f32 * 0.01745;
    let (start_s, end_s, life) = if is_nuke {
        (5.8, 22.0, 2.4)
    } else {
        (2.4, 8.8, 1.05)
    };
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_smoke_trail.clone()),
        Transform::from_translation(pos).with_scale(Vec3::splat(start_s)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: life,
            start_scale: start_s,
            end_scale: end_s,
            velocity: Vec3::new(((seed % 7) as f32 - 3.0) * 0.9, 2.8, ((seed % 5) as f32 - 2.0) * 0.9),
            gravity: 0.0,
            is_billboard: true,
            roll,
            spin: if is_nuke { 0.45 } else { 0.95 },
        },
    ));
    if *active_count < MAX_BILLBOARDS {
        *active_count += 1;
        commands.spawn((
            Mesh3d(assets.quad_mesh.clone()),
            MeshMaterial3d(if is_nuke {
                assets.mat_blast_nuke.clone()
            } else {
                assets.mat_blast_orange.clone()
            }),
            Transform::from_translation(pos).with_scale(Vec3::splat(start_s * 0.72)),
            NotShadowCaster,
            ExplosionFlash {
                age: 0.0,
                lifetime: if is_nuke { 0.24 } else { 0.14 },
                start_scale: start_s * 0.72,
                end_scale: start_s * 0.25,
                velocity: Vec3::ZERO,
                gravity: 0.0,
                is_billboard: true,
                roll,
                spin: 1.6,
            },
        ));
    }
}

/// Spawn glowing nanolathe weld/reclaim sparks right where a construction or reclaim beam touches its target!
pub fn spawn_nano_spark_puff(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    is_reclaim: bool,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    let seed = ((pos.x * 19.7 + pos.z * 37.3 + pos.y * 13.1) as i32).unsigned_abs();
    let ang = ((seed % 360) as f32) * 0.01745;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(if is_reclaim {
            assets.mat_blast_emerald.clone()
        } else {
            assets.mat_blast_cyan.clone()
        }),
        Transform::from_translation(pos + Vec3::Y * 2.2).with_scale(Vec3::splat(2.1)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 0.28,
            start_scale: 2.1,
            end_scale: 0.35,
            velocity: Vec3::new(ang.cos() * 14.0, 12.0 + (seed % 9) as f32, ang.sin() * 14.0),
            gravity: 34.0,
            is_billboard: true,
            roll: ang,
            spin: 2.8,
        },
    ));
}

/// Spawn a bright white-cyan water spray mist plume for units wading in lakes or water shell impacts!
pub fn spawn_water_splash(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    scale: f32,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_water_spray.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, scale * 0.6, 0.0))
            .with_scale(Vec3::splat(scale)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 0.65,
            start_scale: scale * 0.85,
            end_scale: scale * 2.6,
            velocity: Vec3::new(0.0, 6.5 + scale * 1.4, 0.0),
            gravity: 12.0,
            is_billboard: true,
            roll: (pos.x * 0.21 + pos.z * 0.17),
            spin: 0.75,
        },
    ));
}

/// Generate a crisp 64×64 antialiased SupCom-style filled strategic icon (dark border + bright fill + cutout emblem).
fn build_strategic_icon_texture(kind: UnitKind) -> Image {
    let size = 64usize;
    let mut rgba = vec![0u8; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let x = (px as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let y = -((py as f32 + 0.5) / size as f32 * 2.0 - 1.0); // +y is UP
            let ax = x.abs();
            let ay = y.abs();
            let r = (x * x + y * y).sqrt();

            // Outer badge signed distance (< 0 inside badge).
            let badge_d = match kind {
                UnitKind::Acu
                | UnitKind::Sacu
                | UnitKind::Fatboy
                | UnitKind::Mavor
                | UnitKind::Atlantis
                | UnitKind::NovaxCenter
                | UnitKind::NovaxSatellite
                | UnitKind::Monkeylord
                | UnitKind::Megalith
                | UnitKind::SoulRipper
                | UnitKind::Scathis
                | UnitKind::GalacticColossus
                | UnitKind::Czar
                | UnitKind::Tempest
                | UnitKind::Paragon
                | UnitKind::Ythotha
                | UnitKind::Ahwassa
                | UnitKind::YolonaOss
                | UnitKind::Hovatham
                | UnitKind::YthothaStorm => {
                    // Iconic SupCom Commander / T4 Experimental Star-Shield badge!
                    let ang = y.atan2(x);
                    let star_r = 0.72 + 0.22 * (ang * 4.0).cos().abs();
                    r - star_r
                }
                UnitKind::Engineer | UnitKind::T2Engineer | UnitKind::T3Engineer => (ax + ay) - 0.82,
                UnitKind::MechMarine
                | UnitKind::Mongoose
                | UnitKind::Titan
                | UnitKind::Percival
                | UnitKind::Interceptor
                | UnitKind::AirSuperiorityFighter
                | UnitKind::Bomber
                | UnitKind::Stinger
                | UnitKind::HeavyGunship
                | UnitKind::SpyPlane
                | UnitKind::StrategicBomber
                | UnitKind::AirScout => {
                    // Sharp aircraft / bot chevron silhouette!
                    let d_bot = -y - 0.68;
                    let d_sides = ax * 1.15 + y * 0.62 - 0.52;
                    d_bot.max(d_sides)
                }
                UnitKind::AirTransport => {
                    // Broad SupCom Air Transport twin-wing diamond-box badge!
                    (ax * 0.85 + ay * 0.85) - 0.86
                }
                UnitKind::Striker
                | UnitKind::Pillar
                | UnitKind::MobileAa
                | UnitKind::T2MobileFlak
                | UnitKind::MobileMissileLauncher
                | UnitKind::MobileShield => {
                    // Heavy armored tank/AA/mobile-shield pentagon.
                    let d_box = ax.max(ay) - 0.76;
                    let d_top = (ax * 0.72 + y * 0.85) - 0.78;
                    d_box.max(d_top)
                }
                UnitKind::Lobo
                | UnitKind::MobileHeavyArtillery
                | UnitKind::T2Artillery
                | UnitKind::T3HeavyArtillery
                | UnitKind::Radar
                | UnitKind::Sonar
                | UnitKind::OmniSensor
                | UnitKind::ShieldGenerator
                | UnitKind::T3HeavyShield
                | UnitKind::TacticalMissileDefense
                | UnitKind::NukeSilo
                | UnitKind::AntiNuke => r - 0.82,
                UnitKind::Snoop => (ax * 1.25 + ay * 0.85) - 0.80,
                UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Cruiser | UnitKind::Battleship => {
                    // Iconic SupCom Naval Surface Ship hull diamond-shield!
                    let d_hull = (ax * 1.15 + ay * 0.65) - 0.82;
                    let d_top = ay - 0.72;
                    d_hull.max(d_top)
                }
                UnitKind::Submarine => {
                    // Sleek SupCom Submarine horizontal torpedo-pill silhouette!
                    (ax * 0.72 + ay * 1.55) - 0.78
                }
                UnitKind::MassExtractor
                | UnitKind::T2MassExtractor
                | UnitKind::T3MassExtractor
                | UnitKind::T2MassFabricator
                | UnitKind::T3MassFabricator
                | UnitKind::HydroPlant => {
                    // Bold resource octagon.
                    ax.max(ay).max((ax + ay) * 0.707) - 0.78
                }
                UnitKind::LandFactory
                | UnitKind::AirFactory
                | UnitKind::NavalFactory
                | UnitKind::T2LandFactory
                | UnitKind::T2AirFactory
                | UnitKind::T2NavalFactory
                | UnitKind::T3LandFactory
                | UnitKind::T3AirFactory
                | UnitKind::T3NavalFactory
                | UnitKind::QuantumGateway => ax.max(ay) - 0.86,
                _ => ax.max(ay) - 0.76,
            };

            // Inner white/dark emblem detail so every unit class reads instantaneously from orbit!
            let inner_emblem = match kind {
                UnitKind::Acu => r < 0.26,
                UnitKind::Sacu => r < 0.34 && r > 0.14,
                UnitKind::Fatboy => (r < 0.44 && r > 0.22) || (ax < 0.14 && ay < 0.56),
                UnitKind::Mavor => {
                    (ax < 0.12 && ay < 0.62) || (ay < 0.12 && ax < 0.62) || (r < 0.34 && r > 0.20)
                }
                UnitKind::Atlantis => {
                    (ay < 0.16 && ax < 0.56) || (ax < 0.14 && y > -0.10 && y < 0.48)
                }
                UnitKind::NovaxCenter | UnitKind::NovaxSatellite => {
                    (r - 0.44).abs() < 0.10 || (ax < 0.12 && ay < 0.52) || (ay < 0.12 && ax < 0.52)
                }
                UnitKind::Monkeylord => {
                    // Spiderbot X-legs + glowing central laser core!
                    (ax - ay).abs() < 0.14 && r < 0.62 || r < 0.24
                }
                UnitKind::Megalith => {
                    // Heavy crab pincer arc + factory ring!
                    (r < 0.46 && r > 0.24) || (ay < 0.14 && ax < 0.58)
                }
                UnitKind::SoulRipper => {
                    // Twin-hull gunship wings!
                    (ax > 0.18 && ax < 0.48 && ay < 0.44) || (ay < 0.12 && ax < 0.52)
                }
                UnitKind::Scathis => {
                    // Rapid-fire triple-barrel cross + drum ring!
                    (ax < 0.14 && ay < 0.58) || (r < 0.36 && r > 0.20)
                }
                UnitKind::GalacticColossus => {
                    // Towering Colossus eye-beam diamond + vertical torso!
                    (ax < 0.16 && ay < 0.62) || (r < 0.28)
                }
                UnitKind::Czar => {
                    // Flying saucer concentric double ring!
                    (r - 0.50).abs() < 0.11 || r < 0.22
                }
                UnitKind::Tempest => {
                    // Crescent naval saucer arc!
                    ((r - 0.42).abs() < 0.12 && y > -0.15) || r < 0.18
                }
                UnitKind::Paragon => {
                    // Infinite resource diamond crystal!
                    (ax + ay - 0.52).abs() < 0.12 || r < 0.20
                }
                UnitKind::Ythotha => {
                    // Swept golden angel wings + central core!
                    (ay < 0.14 && ax < 0.62) || (ax < 0.14 && ay < 0.54)
                }
                UnitKind::Ahwassa => {
                    // Wide flying-wing chevron!
                    (y - (0.30 - ax * 0.72)).abs() < 0.14 && ax < 0.64
                }
                UnitKind::YolonaOss => {
                    // Experimental radiation tri-ring!
                    (r - 0.46).abs() < 0.11 || (r - 0.22).abs() < 0.08
                }
                UnitKind::Hovatham => {
                    // Shielded mobile fortress ring + cross!
                    (r - 0.46).abs() < 0.10 || (ay < 0.14 && ax < 0.46)
                }
                UnitKind::YthothaStorm => {
                    // Crackling lightning Z!
                    (ax - ay).abs() < 0.14 && r < 0.58
                }
                UnitKind::QuantumGateway => (r - 0.48).abs() < 0.12 || (r - 0.22).abs() < 0.08,
                UnitKind::Engineer => ay < 0.14 && ax < 0.44,
                UnitKind::T2Engineer => {
                    (ay < 0.13 && ax < 0.48) || ((y - 0.30).abs() < 0.09 && ax < 0.34)
                }
                UnitKind::T3Engineer => {
                    (ay < 0.12 && ax < 0.52)
                        || ((y - 0.28).abs() < 0.08 && ax < 0.38)
                        || ((y + 0.28).abs() < 0.08 && ax < 0.38)
                }
                UnitKind::Striker => (y + 0.08).abs() < 0.14 && ax < 0.44,
                UnitKind::Pillar => {
                    ((y - 0.14).abs() < 0.12 && ax < 0.46)
                        || ((y + 0.20).abs() < 0.12 && ax < 0.46)
                }
                UnitKind::MobileAa
                | UnitKind::T2MobileFlak
                | UnitKind::AaTurret
                | UnitKind::T2AaFlak
                | UnitKind::T3SamLauncher => {
                    ((y - (0.28 - ax * 0.85)).abs() < 0.12 && ax < 0.46)
                        || ((y - (-0.08 - ax * 0.85)).abs() < 0.12 && ax < 0.46)
                }
                UnitKind::AirScout | UnitKind::SpyPlane => r < 0.24,
                UnitKind::Interceptor => ax < 0.12 && ay < 0.44,
                UnitKind::AirSuperiorityFighter => {
                    (ax < 0.11 && ay < 0.50) || ((y + 0.10).abs() < 0.11 && ax < 0.46)
                }
                UnitKind::Bomber => (y + 0.08).abs() < 0.14 && ax < 0.48,
                UnitKind::Stinger | UnitKind::HeavyGunship => {
                    (ax < 0.44 && (y + 0.16).abs() < 0.12) || (ax < 0.14 && y > -0.10 && y < 0.36)
                }
                UnitKind::StrategicBomber => {
                    ((y + 0.22).abs() < 0.12 && ax < 0.52)
                        || ((y - 0.12).abs() < 0.12 && ax < 0.34)
                        || (ax < 0.12 && ay < 0.46)
                }
                UnitKind::AirTransport => {
                    (ax < 0.38 && ay < 0.12) || (ay < 0.38 && ax < 0.12)
                }
                UnitKind::Lobo
                | UnitKind::MobileHeavyArtillery
                | UnitKind::T2Artillery
                | UnitKind::T3HeavyArtillery => {
                    (ax < 0.09 && ay < 0.48) || (ay < 0.09 && ax < 0.48)
                }
                UnitKind::MechMarine => (y + 0.18).abs() < 0.12 && ax < 0.26,
                UnitKind::Mongoose => {
                    ((y + 0.22).abs() < 0.11 && ax < 0.36) || ((y - 0.06).abs() < 0.11 && ax < 0.24)
                }
                UnitKind::Titan => {
                    ((y + 0.24).abs() < 0.11 && ax < 0.40) || (r < 0.24 && y > -0.05)
                }
                UnitKind::Percival => {
                    ((y + 0.24).abs() < 0.12 && ax < 0.44)
                        || ((y - 0.04).abs() < 0.12 && ax < 0.34)
                        || ((y - 0.30).abs() < 0.10 && ax < 0.22)
                }
                UnitKind::Snoop => r < 0.22,
                UnitKind::MassExtractor => ax < 0.16 && ay < 0.46,
                UnitKind::T2MassExtractor | UnitKind::T2MassFabricator => {
                    ((x - 0.18).abs() < 0.11 && ay < 0.48) || ((x + 0.18).abs() < 0.11 && ay < 0.48)
                }
                UnitKind::T3MassExtractor | UnitKind::T3MassFabricator => {
                    (ax < 0.10 && ay < 0.50)
                        || ((x - 0.28).abs() < 0.09 && ay < 0.46)
                        || ((x + 0.28).abs() < 0.09 && ay < 0.46)
                }
                UnitKind::PowerGenerator | UnitKind::HydroPlant => {
                    (y > 0.05 && (x - y * 0.6).abs() < 0.14 && ay < 0.48)
                        || (y <= 0.05 && (x - y * 0.6 + 0.12).abs() < 0.14 && ay < 0.48)
                }
                UnitKind::T2PowerGenerator | UnitKind::T3PowerGenerator => {
                    (ax < 0.44 && ay < 0.44 && (x - y * 0.5).abs() < 0.14)
                        || (r > 0.36 && r < 0.52)
                }
                UnitKind::ShieldGenerator | UnitKind::MobileShield => {
                    (r - 0.44).abs() < 0.12 || r < 0.18
                }
                UnitKind::T3HeavyShield => {
                    (r - 0.50).abs() < 0.10 || (r - 0.26).abs() < 0.09 || r < 0.10
                }
                UnitKind::TacticalMissileDefense => {
                    ((y - (0.30 - ax * 0.9)).abs() < 0.12 && ax < 0.48)
                        || (r < 0.18 && y < 0.0)
                }
                UnitKind::TacticalMissileLauncher | UnitKind::MobileMissileLauncher => {
                    (ax < 0.14 && ay < 0.50) || (y > 0.15 && (ax + (y - 0.50).abs() * 0.8) < 0.36)
                }
                UnitKind::NukeSilo => {
                    // Iconic radiation trefoil emblem!
                    let ang = y.atan2(x);
                    r < 0.16 || (r > 0.24 && r < 0.56 && (ang * 3.0).cos() > 0.25)
                }
                UnitKind::AntiNuke => {
                    // Concentric anti-nuke shield + X!
                    (r - 0.48).abs() < 0.10 || ((x - y).abs() < 0.12 && r < 0.42) || ((x + y).abs() < 0.12 && r < 0.42)
                }
                UnitKind::LandFactory => (ax < 0.46 && ay < 0.46) && !(ax < 0.26 && ay < 0.26),
                UnitKind::T2LandFactory | UnitKind::T3LandFactory => {
                    ((ax < 0.56 && ay < 0.56) && !(ax < 0.36 && ay < 0.36)) || (ax < 0.20 && ay < 0.20)
                }
                UnitKind::AirFactory => (ax < 0.46 && ay < 0.46) && ((y - (0.22 - ax * 0.7)).abs() < 0.14),
                UnitKind::T2AirFactory | UnitKind::T3AirFactory => {
                    (ax < 0.54 && ay < 0.54)
                        && (((y - (0.30 - ax * 0.7)).abs() < 0.12)
                            || ((y - (-0.02 - ax * 0.7)).abs() < 0.12))
                }
                UnitKind::NavalFactory => {
                    (ax < 0.48 && ay < 0.48) && ((y + 0.14).abs() < 0.13 || (ax < 0.16 && y > -0.14 && y < 0.36))
                }
                UnitKind::T2NavalFactory | UnitKind::T3NavalFactory => {
                    (ax < 0.54 && ay < 0.54)
                        && ((y + 0.18).abs() < 0.12
                            || (y - 0.14).abs() < 0.12
                            || (ax < 0.14 && ay < 0.44))
                }
                UnitKind::Frigate => (y.abs() < 0.13 && ax < 0.42) || (ax < 0.12 && y > 0.0 && y < 0.44),
                UnitKind::Destroyer | UnitKind::Cruiser | UnitKind::Battleship => {
                    ((y + 0.16).abs() < 0.12 && ax < 0.48)
                        || ((y - 0.16).abs() < 0.12 && ax < 0.38)
                        || (ax < 0.12 && ay < 0.48)
                }
                UnitKind::Submarine => ay < 0.12 && ax < 0.46,
                UnitKind::PointDefense => r < 0.30 || (ax < 0.10 && y > 0.0 && y < 0.56),
                UnitKind::T2PointDefense => {
                    r < 0.34
                        || ((x - 0.16).abs() < 0.09 && y > 0.0 && y < 0.58)
                        || ((x + 0.16).abs() < 0.09 && y > 0.0 && y < 0.58)
                }
                UnitKind::T3PointDefense => {
                    r < 0.36
                        || (ax < 0.08 && y > 0.0 && y < 0.62)
                        || ((x - 0.24).abs() < 0.08 && y > 0.0 && y < 0.58)
                        || ((x + 0.24).abs() < 0.08 && y > 0.0 && y < 0.58)
                }
                UnitKind::TorpedoLauncher => {
                    (ax < 0.42 && ay < 0.11) || (ax < 0.11 && y < 0.0 && y > -0.44)
                }
                UnitKind::Radar => (r - 0.40).abs() < 0.09 && y > -0.1,
                UnitKind::OmniSensor => (r - 0.48).abs() < 0.09 || (r - 0.24).abs() < 0.08 || r < 0.09,
                UnitKind::Sonar => (r - 0.42).abs() < 0.09 || r < 0.16,
                UnitKind::MassStorage | UnitKind::EnergyStorage => ax < 0.30 && ay < 0.30,
                UnitKind::Wall => ax < 0.46 && ay < 0.18,
            };

            let off = (py * size + px) * 4;
            if badge_d < 0.08 {
                let edge_alpha = ((0.08 - badge_d) / 0.10).clamp(0.0, 1.0);
                let is_border = badge_d > -0.12;
                let (c_r, c_g, c_b) = if is_border {
                    (24u8, 32, 42)
                } else if inner_emblem {
                    (255, 255, 255)
                } else {
                    (218, 224, 232)
                };
                rgba[off] = c_r;
                rgba[off + 1] = c_g;
                rgba[off + 2] = c_b;
                rgba[off + 3] = (edge_alpha * 255.0) as u8;
            }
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
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    img
}

/// Spawn a slow, dark smoldering smoke plume rising lazily from a charred battlefield wreck!
pub fn spawn_wreck_smoke_puff(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_smoke_dark.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 2.2, 0.0)).with_scale(Vec3::splat(2.4)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 2.4,
            start_scale: 2.2,
            end_scale: 8.5,
            velocity: Vec3::new(1.8, 5.2, -1.1),
            gravity: 0.0,
            is_billboard: true,
            roll: (pos.x * 0.13 + pos.z * 0.29),
            spin: 0.42,
        },
    ));
}

/// Spawn a rising dark smoke + glowing spark plume from a heavily damaged T4 Experimental, ACU, or Battleship!
pub fn spawn_damaged_unit_smoke(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    scale: f32,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(assets.mat_smoke_dark.clone()),
        Transform::from_translation(pos).with_scale(Vec3::splat(scale)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 2.0,
            start_scale: scale * 0.85,
            end_scale: scale * 3.1,
            velocity: Vec3::new(2.2, 7.6, -1.4),
            gravity: 0.0,
            is_billboard: true,
            roll: pos.x * 0.21 + pos.z * 0.17,
            spin: 0.55,
        },
    ));
    if *active_count < MAX_BILLBOARDS {
        *active_count += 1;
        commands.spawn((
            Mesh3d(assets.quad_mesh.clone()),
            MeshMaterial3d(assets.mat_blast_orange.clone()),
            Transform::from_translation(pos + Vec3::Y * 0.6).with_scale(Vec3::splat(scale * 0.55)),
            NotShadowCaster,
            ExplosionFlash {
                age: 0.0,
                lifetime: 0.42,
                start_scale: scale * 0.52,
                end_scale: scale * 0.15,
                velocity: Vec3::new(0.8, 4.2, 0.4),
                gravity: 0.0,
                is_billboard: true,
                roll: pos.z * 0.31,
                spin: 1.6,
            },
        ));
    }
}

/// Spawn a crisp faction-colored jet afterburner glow behind flying aircraft!
pub fn spawn_jet_afterburner_puff(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    faction: sim_core::Faction,
) {
    if *active_count >= MAX_BILLBOARDS {
        return;
    }
    *active_count += 1;
    let mat = match faction {
        sim_core::Faction::Uef => assets.mat_blast_cyan.clone(),
        sim_core::Faction::Cybran => assets.mat_blast_crimson.clone(),
        sim_core::Faction::Aeon => assets.mat_blast_emerald.clone(),
        sim_core::Faction::Seraphim => assets.mat_blast_gold.clone(),
    };
    commands.spawn((
        Mesh3d(assets.quad_mesh.clone()),
        MeshMaterial3d(mat),
        Transform::from_translation(pos).with_scale(Vec3::splat(1.25)),
        NotShadowCaster,
        ExplosionFlash {
            age: 0.0,
            lifetime: 0.22,
            start_scale: 1.25,
            end_scale: 0.28,
            velocity: Vec3::ZERO,
            gravity: 0.0,
            is_billboard: true,
            roll: pos.x * 0.19,
            spin: 0.0,
        },
    ));
}

/// Spawn a twin-flank white-water bow wake behind a moving naval warship!
pub fn spawn_naval_bow_wake(
    commands: &mut Commands,
    assets: &VfxAssets,
    active_count: &mut usize,
    pos: Vec3,
    facing: Vec2,
    width: f32,
) {
    let side = Vec2::new(-facing.y, facing.x);
    for sign in [-1.0f32, 1.0] {
        if *active_count >= MAX_BILLBOARDS {
            return;
        }
        *active_count += 1;
        let wp = pos + Vec3::new(side.x * width * sign, 0.2, side.y * width * sign);
        commands.spawn((
            Mesh3d(assets.quad_mesh.clone()),
            MeshMaterial3d(assets.mat_water_spray.clone()),
            Transform::from_translation(wp).with_scale(Vec3::splat(1.9)),
            NotShadowCaster,
            ExplosionFlash {
                age: 0.0,
                lifetime: 0.85,
                start_scale: 1.8,
                end_scale: 5.4,
                velocity: Vec3::new(side.x * 4.0 * sign, 0.8, side.y * 4.0 * sign),
                gravity: 0.0,
                is_billboard: true,
                roll: wp.x * 0.11,
                spin: 0.35 * sign,
            },
        ));
    }
}

/// Spawn a colossal 7.5-second 3D Thermonuclear Mushroom Cloud (blinding flash, rising fireball stem,
/// billowing toroidal cap, supersonic Wilson condensation rings, fallout plumes & 1.8 km HDR PointLight)!
pub fn spawn_strategic_nuke_detonation(
    commands: &mut Commands,
    assets: &VfxAssets,
    pos: Vec3,
    radius: f32,
) {
    // 1. Blinding thermonuclear initial white-gold flash dome (0..1.95 s)
    commands.spawn((
        Mesh3d(assets.nuke_sphere_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_core.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 24.0, 0.0)).with_scale(Vec3::splat(36.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.0,
            lifetime: 1.95,
            base_pos: pos,
            start_y: 16.0,
            end_y: 120.0,
            start_scale: Vec3::splat(40.0),
            end_scale: Vec3::new(255.0, 195.0, 255.0),
            spin_y: 0.4,
        },
    ));

    // 2. Massive blinding HDR PointLight illuminating 2.6 km of terrain & armies!
    commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.86, 0.62),
            intensity: 420_000_000.0,
            range: 2600.0,
            shadows_enabled: false,
            ..default()
        },
        Transform::from_translation(pos + Vec3::new(0.0, 135.0, 0.0)),
        ExplosionLight {
            age: 0.0,
            lifetime: 6.5,
            peak_intensity: 420_000_000.0,
        },
    ));

    // 3. Towering 3D nuclear fireball stem column surging 380 m skyward!
    commands.spawn((
        Mesh3d(assets.nuke_stem_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_ash.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 14.0, 0.0)).with_scale(Vec3::new(26.0, 30.0, 26.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.0,
            lifetime: 9.2,
            base_pos: pos,
            start_y: 16.0,
            end_y: 190.0,
            start_scale: Vec3::new(30.0, 32.0, 30.0),
            end_scale: Vec3::new(58.0, 380.0, 58.0),
            spin_y: 0.22,
        },
    ));
    // Inner glowing plasma throat inside the stem!
    commands.spawn((
        Mesh3d(assets.nuke_stem_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_fireball.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 14.0, 0.0)).with_scale(Vec3::new(20.0, 24.0, 20.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.0,
            lifetime: 6.4,
            base_pos: pos,
            start_y: 16.0,
            end_y: 168.0,
            start_scale: Vec3::new(22.0, 24.0, 22.0),
            end_scale: Vec3::new(40.0, 320.0, 40.0),
            spin_y: -0.32,
        },
    ));

    // 4. Boiling incandescent Toroidal Mushroom Cap + Rounded Thermal Crown rising to 425 m!
    commands.spawn((
        Mesh3d(assets.nuke_torus_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_fireball.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 35.0, 0.0)).with_scale(Vec3::splat(38.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.08,
            lifetime: 9.0,
            base_pos: pos,
            start_y: 38.0,
            end_y: 370.0,
            start_scale: Vec3::new(44.0, 32.0, 44.0),
            end_scale: Vec3::new(210.0, 122.0, 210.0),
            spin_y: 0.28,
        },
    ));
    commands.spawn((
        Mesh3d(assets.nuke_sphere_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_ash.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 46.0, 0.0)).with_scale(Vec3::splat(36.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.12,
            lifetime: 9.5,
            base_pos: pos,
            start_y: 56.0,
            end_y: 425.0,
            start_scale: Vec3::new(50.0, 34.0, 50.0),
            end_scale: Vec3::new(245.0, 128.0, 245.0),
            spin_y: -0.20,
        },
    ));

    // 5. Iconic Supersonic White Wilson Condensation Collar Ring halfway up the stem!
    commands.spawn((
        Mesh3d(assets.nuke_torus_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_condensation.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 160.0, 0.0)).with_scale(Vec3::splat(1.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.35,
            lifetime: 5.4,
            base_pos: pos,
            start_y: 162.0,
            end_y: 230.0,
            start_scale: Vec3::new(62.0, 18.0, 62.0),
            end_scale: Vec3::new(265.0, 34.0, 265.0),
            spin_y: 0.16,
        },
    ));

    // 6. Ground-Zero Mach Blast Wave Skirt Ring sweeping across the entire 420 m+ blast zone!
    commands.spawn((
        Mesh3d(assets.nuke_torus_mesh.clone()),
        MeshMaterial3d(assets.mat_nuke_condensation.clone()),
        Transform::from_translation(pos + Vec3::new(0.0, 18.0, 0.0)).with_scale(Vec3::splat(42.0)),
        NotShadowCaster,
        NukeMushroomPart {
            age: 0.0,
            delay: 0.0,
            lifetime: 4.5,
            base_pos: pos,
            start_y: 18.0,
            end_y: 46.0,
            start_scale: Vec3::new(48.0, 26.0, 48.0),
            end_scale: Vec3::new(radius * 1.25, 48.0, radius * 1.25),
            spin_y: -0.22,
        },
    ));

    // 7. Billowing fiery & dark fallout smoke plumes + molten debris arcs!
    let seed = ((pos.x * 17.0 + pos.z * 31.0) as i32).unsigned_abs();
    for p in 0..16u32 {
        let ang = (p as f32 / 16.0) * std::f32::consts::TAU;
        let ring_r = if p % 2 == 0 { 82.0 } else { 28.0 };
        let mat = if p % 3 == 0 {
            assets.mat_blast_orange.clone()
        } else {
            assets.mat_smoke_dark.clone()
        };
        commands.spawn((
            Mesh3d(assets.quad_mesh.clone()),
            MeshMaterial3d(mat),
            Transform::from_translation(pos + Vec3::new(ang.cos() * ring_r, 32.0, ang.sin() * ring_r))
                .with_scale(Vec3::splat(68.0)),
            NotShadowCaster,
            ExplosionFlash {
                age: 0.0,
                lifetime: 6.8 + (p % 4) as f32 * 0.7,
                start_scale: 64.0,
                end_scale: 240.0 + (p % 3) as f32 * 48.0,
                velocity: Vec3::new(
                    ang.cos() * (34.0 + (p % 3) as f32 * 12.0),
                    58.0 + (p % 4) as f32 * 14.0,
                    ang.sin() * (34.0 + (p % 3) as f32 * 12.0),
                ),
                gravity: 4.5,
                is_billboard: true,
                roll: (seed + p * 73) as f32 * 0.1,
                spin: if p % 2 == 0 { 0.42 } else { -0.42 },
            },
        ));
    }
    for s in 0..22u32 {
        let ang = ((seed.wrapping_add(s * 97)) as f32 * 0.618) * std::f32::consts::TAU;
        let spd = 165.0 + (s % 5) as f32 * 34.0;
        let vel = Vec3::new(ang.cos() * spd, spd * 0.92, ang.sin() * spd);
        let rot = Quat::from_rotation_arc(Vec3::Z, vel.normalize_or_zero());
        commands.spawn((
            Mesh3d(assets.spark_mesh.clone()),
            MeshMaterial3d(assets.mat_spark.clone()),
            Transform::from_translation(pos + Vec3::new(0.0, 8.0, 0.0))
                .with_rotation(rot)
                .with_scale(Vec3::splat(5.8)),
            NotShadowCaster,
            ExplosionFlash {
                age: 0.0,
                lifetime: 2.8 + (s % 3) as f32 * 0.4,
                start_scale: 5.8,
                end_scale: 0.6,
                velocity: vel,
                gravity: 56.0,
                is_billboard: false,
                roll: 0.0,
                spin: 0.0,
            },
        ));
    }
}

/// Spawn a real 3D translucent volumetric expanding shockwave ring mesh (replaces 1px wireframe circles!).
pub fn spawn_3d_shockwave_ring(
    commands: &mut Commands,
    assets: &VfxAssets,
    pos: Vec3,
    max_radius: f32,
    kind: ProjectileKind,
    is_acu_nuke: bool,
) {
    let mat = if is_acu_nuke || kind == ProjectileKind::StrategicNuke {
        assets.mat_shock_nuke.clone()
    } else if kind == ProjectileKind::AcuBlast {
        assets.mat_shock_cyan.clone()
    } else if matches!(kind, ProjectileKind::Artillery | ProjectileKind::Bomb | ProjectileKind::Missile) {
        assets.mat_shock_orange.clone()
    } else {
        assets.mat_shock_gold.clone()
    };
    let lifetime = if kind == ProjectileKind::StrategicNuke {
        4.2
    } else if is_acu_nuke {
        1.8
    } else {
        0.38
    };
    let thickness = if kind == ProjectileKind::StrategicNuke {
        0.24
    } else if is_acu_nuke {
        0.18
    } else {
        0.14
    };
    commands.spawn((
        Mesh3d(assets.shockwave_ring_mesh.clone()),
        MeshMaterial3d(mat),
        Transform::from_translation(pos + Vec3::Y * 0.85)
            .with_scale(Vec3::new(max_radius * 0.16, 1.0, max_radius * 0.16)),
        NotShadowCaster,
        ShockwaveRing {
            age: 0.0,
            lifetime,
            start_radius: (max_radius * 0.16).max(0.8),
            end_radius: (max_radius * 1.08).max(2.5),
            thickness,
        },
    ));
}

/// Spawn tumbling 3D metal debris slabs that blast skyward and bounce across the ground!
pub fn spawn_debris_chunks(
    commands: &mut Commands,
    assets: &VfxAssets,
    pos: Vec3,
    radius: f32,
    count: usize,
) {
    let seed = ((pos.x * 13.7 + pos.z * 29.3) as i32).unsigned_abs();
    for i in 0..count {
        let ang = ((seed.wrapping_add(i as u32 * 97)) as f32 * 0.618_034) * std::f32::consts::TAU;
        let elev_spd = 26.0 + ((i * 37) % 100) as f32 * 0.34 + radius * 1.2;
        let out_spd = 14.0 + ((i * 53) % 100) as f32 * 0.28 + radius * 0.9;
        let chunk_s = (0.7 + (radius * 0.045)).clamp(0.75, 2.4);
        commands.spawn((
            Mesh3d(assets.debris_mesh.clone()),
            MeshMaterial3d(assets.mat_debris_dark.clone()),
            Transform::from_translation(pos + Vec3::Y * 2.2)
                .with_scale(Vec3::splat(chunk_s)),
            NotShadowCaster,
            DebrisChunk {
                age: 0.0,
                lifetime: 1.1 + (i % 3) as f32 * 0.25,
                velocity: Vec3::new(ang.cos() * out_spd, elev_spd, ang.sin() * out_spd),
                ang_vel: Vec3::new(4.2 + (i % 3) as f32 * 1.8, 3.1, -5.0 + (i % 4) as f32),
                ground_y: pos.y + 0.35,
                scale: chunk_s,
            },
        ));
    }
}

/// Animate, camera-billboard, swirl & despawn all soft smoke, blast, dust, spark, shockwave ring, debris, PointLight & 3D Nuke Mushroom VFX!
#[allow(clippy::type_complexity)]
pub fn update_vfx_flashes(
    mut commands: Commands,
    time: Res<Time>,
    cam_q: Query<&GlobalTransform, With<StrategicCamera>>,
    mut q: Query<(Entity, &mut Transform, &mut ExplosionFlash), (Without<NukeMushroomPart>, Without<ShockwaveRing>, Without<DebrisChunk>)>,
    mut ring_q: Query<(Entity, &mut Transform, &mut ShockwaveRing), (Without<ExplosionFlash>, Without<NukeMushroomPart>, Without<DebrisChunk>)>,
    mut debris_q: Query<(Entity, &mut Transform, &mut DebrisChunk), (Without<ExplosionFlash>, Without<NukeMushroomPart>, Without<ShockwaveRing>)>,
    mut nuke_q: Query<(Entity, &mut Transform, &mut Visibility, &mut NukeMushroomPart), (Without<ExplosionFlash>, Without<ShockwaveRing>, Without<DebrisChunk>)>,
    mut light_q: Query<(Entity, &mut PointLight, &mut ExplosionLight)>,
) {
    let dt = time.delta_secs();
    for (ent, mut tf, mut ring) in ring_q.iter_mut() {
        ring.age += dt;
        if ring.age >= ring.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        let t = (ring.age / ring.lifetime).clamp(0.0, 1.0);
        let r = ring.start_radius + (ring.end_radius - ring.start_radius) * t.sqrt();
        let fade = (1.0 - t) * (1.0 - t);
        let ry = (r * ring.thickness * fade).max(0.08);
        tf.scale = Vec3::new(r, ry, r);
    }
    for (ent, mut tf, mut d) in debris_q.iter_mut() {
        d.age += dt;
        if d.age >= d.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        d.velocity.y -= 58.0 * dt;
        tf.translation += d.velocity * dt;
        if tf.translation.y < d.ground_y {
            tf.translation.y = d.ground_y;
            d.velocity.y = d.velocity.y.abs() * 0.34;
            d.velocity.x *= 0.62;
            d.velocity.z *= 0.62;
            d.ang_vel *= 0.65;
        }
        tf.rotation = tf.rotation * Quat::from_euler(
            EulerRot::XYZ,
            d.ang_vel.x * dt,
            d.ang_vel.y * dt,
            d.ang_vel.z * dt,
        );
        let t = d.age / d.lifetime;
        let s = if t > 0.72 { d.scale * (1.0 - (t - 0.72) / 0.28) } else { d.scale };
        tf.scale = Vec3::splat(s.max(0.05));
    }
    for (ent, mut light, mut ex_l) in light_q.iter_mut() {
        ex_l.age += dt;
        if ex_l.age >= ex_l.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        let t = (ex_l.age / ex_l.lifetime).clamp(0.0, 1.0);
        let fade = (1.0 - t) * (1.0 - t);
        light.intensity = ex_l.peak_intensity * fade;
    }
    for (ent, mut tf, mut vis, mut part) in nuke_q.iter_mut() {
        part.age += dt;
        let local_age = part.age - part.delay;
        if local_age < 0.0 {
            *vis = Visibility::Hidden;
            continue;
        }
        if local_age >= part.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        *vis = Visibility::Visible;
        let t = (local_age / part.lifetime).clamp(0.0, 1.0);
        let rise_k = 1.0 - (1.0 - t).powf(2.6);
        let y = part.start_y + (part.end_y - part.start_y) * rise_k;
        tf.translation = Vec3::new(part.base_pos.x, part.base_pos.y + y, part.base_pos.z);
        let shrink = if t > 0.72 {
            let k = (t - 0.72) / 0.28;
            (1.0 - k * 0.92).max(0.05)
        } else {
            1.0
        };
        let s = part.start_scale.lerp(part.end_scale, t.sqrt()) * shrink;
        tf.scale = s.max(Vec3::splat(0.1));
        tf.rotation = Quat::from_rotation_y(local_age * part.spin_y);
    }
    let cam_rot = cam_q
        .get_single()
        .map(|g| g.compute_transform().rotation)
        .unwrap_or(Quat::IDENTITY);

    for (ent, mut tf, mut flash) in q.iter_mut() {
        flash.age += dt;
        if flash.age >= flash.lifetime {
            commands.entity(ent).despawn();
            continue;
        }
        let t = (flash.age / flash.lifetime).clamp(0.0, 1.0);
        let envelope = if t < 0.65 {
            let k = t / 0.65;
            flash.start_scale + (flash.end_scale - flash.start_scale) * k.sqrt()
        } else {
            let k = (t - 0.65) / 0.35;
            flash.end_scale * (1.0 - k * 0.82)
        };
        tf.scale = Vec3::splat(envelope.max(0.1));
        flash.velocity.y -= flash.gravity * dt;
        tf.translation += flash.velocity * dt;

        if flash.is_billboard {
            flash.roll += flash.spin * dt;
            tf.rotation = cam_rot * Quat::from_rotation_z(flash.roll);
        }
    }
}
