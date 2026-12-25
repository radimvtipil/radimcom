use bevy::prelude::*;
use sim_core::{Faction, TeamId, UnitKind, MAX_PLAYERS};
use std::collections::HashMap;
use std::path::Path;

/// Optional per-model placement tweaks loaded from `assets/models/<stem>.meta` (simple `key = value` lines).
///
/// Supported keys:
/// - `scale` (multiplies the class `target_scale`, default `1.0`)
/// - `y_offset` (meters added to vertical grounding, default `0.0`)
/// - `yaw_deg` (horizontal rotation offset in degrees to fix `-Z`/`+X` authored assets, default `0.0`)
/// - `turret_y` (override turret pivot height in meters when using `<stem>_turret.glb`)
#[derive(Clone, Copy, Debug)]
pub struct GltfModelMeta {
    pub scale_mul: f32,
    pub y_offset: f32,
    pub yaw_rad: f32,
    pub turret_y: Option<f32>,
}

impl Default for GltfModelMeta {
    fn default() -> Self {
        Self {
            scale_mul: 1.0,
            y_offset: 0.0,
            yaw_rad: 0.0,
            turret_y: None,
        }
    }
}

impl GltfModelMeta {
    pub fn parse_str(text: &str) -> Self {
        let mut meta = Self::default();
        for raw_line in text.lines() {
            let line = raw_line.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if let Ok(num) = val.parse::<f32>() {
                match key.as_str() {
                    "scale" | "scale_mul" => meta.scale_mul = num.max(0.01),
                    "y_offset" | "height_offset" => meta.y_offset = num,
                    "yaw_deg" | "yaw" => meta.yaw_rad = num.to_radians(),
                    "turret_y" => meta.turret_y = Some(num),
                    _ => {}
                }
            }
        }
        meta
    }

    fn load_for_stem(stem: &str) -> Self {
        let path = format!("assets/models/{}.meta", stem);
        std::fs::read_to_string(&path)
            .map(|s| Self::parse_str(&s))
            .unwrap_or_default()
    }
}

/// Loaded `.glb` / `.gltf` scene handle + optional sidecar transform metadata.
#[derive(Clone, Debug)]
pub struct GltfSceneOverride {
    pub scene: Handle<Scene>,
    pub meta: GltfModelMeta,
}

/// Marker attached to spawned `.glb` `SceneRoot` entities so descendants named `team_color*`
/// automatically receive the owning player's team paint (preserving PBR normal/roughness maps!).
#[derive(Component, Copy, Clone, Debug)]
pub struct GltfTeamTint(pub TeamId);

/// Marker inserted after `apply_gltf_team_tints` finishes tinting a spawned glTF scene hierarchy.
#[derive(Component)]
pub struct GltfTeamTintApplied;

/// Cached per-`(source_material_id, team_id)` tinted materials so identical units share GPU materials.
#[derive(Resource, Default)]
pub struct GltfTeamMaterialCache {
    pub cache: HashMap<(AssetId<StandardMaterial>, TeamId), Handle<StandardMaterial>>,
}

/// Optional drop-in per-faction `.glb` / `.gltf` model overrides loaded from `assets/models/`.
///
/// Lookup priority for `(faction, kind)`:
/// 1. Exact faction file: `models/<faction>_<base>.glb` (e.g. `cybran_acu.glb`, `aeon_striker.glb`).
///    Never leaks across factions!
/// 2. Optional generic fallback: `models/<base>.glb` (e.g. `acu.glb`), only if no faction-specific file exists.
/// 3. Seamless fallback to built-in procedural PBR faction meshes!
///
/// Optional `<stem>_turret.glb` overrides rotating turrets separately.
#[derive(Resource, Default)]
pub struct GltfModelOverrides {
    pub body_scenes: HashMap<(Faction, UnitKind), GltfSceneOverride>,
    pub turret_scenes: HashMap<(Faction, UnitKind), GltfSceneOverride>,
}

impl GltfModelOverrides {
    /// Faction prefix (`"uef"`, `"cybran"`, `"aeon"`, `"seraphim"`).
    pub const fn faction_prefix(faction: Faction) -> &'static str {
        match faction {
            Faction::Uef => "uef",
            Faction::Cybran => "cybran",
            Faction::Aeon => "aeon",
            Faction::Seraphim => "seraphim",
        }
    }

    /// Faction-neutral base filename stem (e.g. `"acu"`, `"striker"`, `"land_factory"`, `"monkeylord"`).
    pub const fn base_stem(kind: UnitKind) -> &'static str {
        match kind {
            UnitKind::Acu => "acu",
            UnitKind::Engineer => "engineer",
            UnitKind::MechMarine => "mech_marine",
            UnitKind::Striker => "striker",
            UnitKind::Lobo => "lobo",
            UnitKind::Snoop => "snoop",
            UnitKind::MobileAa => "mobile_aa",
            UnitKind::AirScout => "air_scout",
            UnitKind::Interceptor => "interceptor",
            UnitKind::Bomber => "bomber",
            UnitKind::AirTransport => "air_transport",
            UnitKind::Frigate => "frigate",
            UnitKind::Submarine => "submarine",
            UnitKind::MassExtractor => "mex",
            UnitKind::PowerGenerator => "pgen",
            UnitKind::HydroPlant => "hydro",
            UnitKind::MassStorage => "mass_storage",
            UnitKind::EnergyStorage => "energy_storage",
            UnitKind::LandFactory => "land_factory",
            UnitKind::AirFactory => "air_factory",
            UnitKind::NavalFactory => "naval_factory",
            UnitKind::PointDefense => "pd",
            UnitKind::AaTurret => "aa_turret",
            UnitKind::TorpedoLauncher => "torpedo_launcher",
            UnitKind::Radar => "radar",
            UnitKind::Sonar => "sonar",
            UnitKind::Wall => "wall",
            UnitKind::T2Engineer => "t2_engineer",
            UnitKind::Pillar => "pillar",
            UnitKind::Mongoose => "mongoose",
            UnitKind::Stinger => "stinger",
            UnitKind::Destroyer => "destroyer",
            UnitKind::T2MassExtractor => "t2_mex",
            UnitKind::T2PowerGenerator => "t2_pgen",
            UnitKind::ShieldGenerator => "shield_generator",
            UnitKind::T2PointDefense => "triad_pd",
            UnitKind::TacticalMissileDefense => "tmd",
            UnitKind::MobileShield => "parashield",
            UnitKind::TacticalMissileLauncher => "tml",
            UnitKind::T2LandFactory => "t2_land_factory",
            UnitKind::T2AirFactory => "t2_air_factory",
            UnitKind::T2NavalFactory => "t2_naval_factory",
            UnitKind::T3Engineer => "t3_engineer",
            UnitKind::Titan => "titan",
            UnitKind::Percival => "percival",
            UnitKind::StrategicBomber => "strategic_bomber",
            UnitKind::Battleship => "battleship",
            UnitKind::T3MassExtractor => "t3_mex",
            UnitKind::T3PowerGenerator => "t3_pgen",
            UnitKind::T3HeavyShield => "t3_shield",
            UnitKind::OmniSensor => "omni_sensor",
            UnitKind::NukeSilo => "nuke_silo",
            UnitKind::AntiNuke => "anti_nuke",
            UnitKind::T3LandFactory => "t3_land_factory",
            UnitKind::T3AirFactory => "t3_air_factory",
            UnitKind::T3NavalFactory => "t3_naval_factory",
            UnitKind::Fatboy => "fatboy",
            UnitKind::T2AaFlak => "t2_flak",
            UnitKind::T3SamLauncher => "t3_sam",
            UnitKind::T2MobileFlak => "t2_mobile_flak",
            UnitKind::AirSuperiorityFighter => "wasp_asf",
            UnitKind::T2Artillery => "t2_artillery",
            UnitKind::T3HeavyArtillery => "duke_artillery",
            UnitKind::T3PointDefense => "ravager_pd",
            UnitKind::T2MassFabricator => "t2_mass_fab",
            UnitKind::T3MassFabricator => "t3_mass_fab",
            UnitKind::MobileMissileLauncher => "flapjack_mml",
            UnitKind::MobileHeavyArtillery => "demolisher_arty",
            UnitKind::HeavyGunship => "broadsword_gunship",
            UnitKind::SpyPlane => "sr90_spy_plane",
            UnitKind::Cruiser => "governor_cruiser",
            UnitKind::Mavor => "mavor",
            UnitKind::QuantumGateway => "quantum_gateway",
            UnitKind::Sacu => "sacu",
            UnitKind::Atlantis => "atlantis",
            UnitKind::NovaxCenter => "novax_center",
            UnitKind::NovaxSatellite => "novax_satellite",
            UnitKind::Monkeylord => "monkeylord",
            UnitKind::Megalith => "megalith",
            UnitKind::SoulRipper => "soul_ripper",
            UnitKind::Scathis => "scathis",
            UnitKind::GalacticColossus => "galactic_colossus",
            UnitKind::Czar => "czar",
            UnitKind::Tempest => "tempest",
            UnitKind::Paragon => "paragon",
            UnitKind::Ythotha => "ythotha",
            UnitKind::Ahwassa => "ahwassa",
            UnitKind::YolonaOss => "yolona_oss",
            UnitKind::Hovatham => "hovatham",
            UnitKind::YthothaStorm => "ythotha_storm",
        }
    }

    /// Canonical faction-prefixed filename stem (`"uef_acu"`, `"cybran_acu"`, `"cybran_monkeylord"`, etc.).
    pub fn file_stem(faction: Faction, kind: UnitKind) -> String {
        format!("{}_{}", Self::faction_prefix(faction), Self::base_stem(kind))
    }

    /// Fetch the body override scene for `(faction, kind)`.
    pub fn get_body(&self, faction: Faction, kind: UnitKind) -> Option<&GltfSceneOverride> {
        self.body_scenes.get(&(faction, kind))
    }

    /// Fetch the turret override scene for `(faction, kind)`.
    pub fn get_turret(&self, faction: Faction, kind: UnitKind) -> Option<&GltfSceneOverride> {
        self.turret_scenes.get(&(faction, kind))
    }

    /// Approximate scale multiplier if external `.glb` models are authored in ~1 m normalized units.
    pub fn target_scale(kind: UnitKind) -> f32 {
        match kind {
            UnitKind::Acu => 8.0,
            UnitKind::Fatboy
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
            | UnitKind::YthothaStorm => 20.0,
            UnitKind::LandFactory
            | UnitKind::AirFactory
            | UnitKind::NavalFactory
            | UnitKind::T2LandFactory
            | UnitKind::T2AirFactory
            | UnitKind::T2NavalFactory
            | UnitKind::T3LandFactory
            | UnitKind::T3AirFactory
            | UnitKind::T3NavalFactory => 14.0,
            UnitKind::HydroPlant | UnitKind::T2PowerGenerator | UnitKind::ShieldGenerator => 10.0,
            UnitKind::MassExtractor
            | UnitKind::T2MassExtractor
            | UnitKind::PowerGenerator
            | UnitKind::MassStorage
            | UnitKind::EnergyStorage
            | UnitKind::TacticalMissileLauncher
            | UnitKind::Radar => 6.0,
            UnitKind::PointDefense
            | UnitKind::T2PointDefense
            | UnitKind::TacticalMissileDefense => 5.5,
            UnitKind::Wall => 4.0,
            UnitKind::Striker
            | UnitKind::Pillar
            | UnitKind::Mongoose
            | UnitKind::MobileShield
            | UnitKind::Lobo => 3.5,
            _ => 2.8,
        }
    }
}

/// Returns true when a glTF node name requests automatic team-color material tinting.
pub fn is_team_color_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("team_color")
        || lower.contains("teamcolor")
        || lower.contains("team_paint")
        || lower.contains("faction_color")
        || lower.contains("accent_team")
}

/// Returns true when a glTF node name requests glowing team-colored emissive accents.
pub fn is_team_emissive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("team_emissive") || lower.contains("team_glow")
}

/// Standard 8-player team paint colors for tinting `.glb` `team_color` meshes.
pub fn team_paint_color(team: TeamId) -> Color {
    const COLORS: [(f32, f32, f32); MAX_PLAYERS] = [
        (0.22, 0.62, 1.00), // Blue
        (1.00, 0.24, 0.22), // Red
        (0.18, 0.90, 0.48), // Emerald
        (1.00, 0.78, 0.18), // Gold
        (0.72, 0.38, 1.00), // Violet
        (1.00, 0.50, 0.14), // Orange
        (0.16, 0.88, 0.90), // Teal
        (1.00, 0.36, 0.72), // Pink
    ];
    let (r, g, b) = COLORS[(team as usize).min(MAX_PLAYERS - 1)];
    Color::srgb(r, g, b)
}

fn find_scene_file(asset_server: &AssetServer, stem: &str) -> Option<GltfSceneOverride> {
    for ext in ["glb", "gltf"] {
        let rel = format!("models/{}.{}", stem, ext);
        let fs = format!("assets/{}", rel);
        if Path::new(&fs).exists() {
            return Some(GltfSceneOverride {
                scene: asset_server.load(GltfAssetLabel::Scene(0).from_asset(rel)),
                meta: GltfModelMeta::load_for_stem(stem),
            });
        }
    }
    None
}

/// Scan `assets/models/` at startup and load per-faction (plus optional generic fallback) `.glb`/`.gltf` overrides.
pub fn load_gltf_overrides(mut commands: Commands, asset_server: Res<AssetServer>) {
    let mut overrides = GltfModelOverrides::default();
    let mut loaded_count = 0usize;
    let factions = [
        Faction::Uef,
        Faction::Cybran,
        Faction::Aeon,
        Faction::Seraphim,
    ];

    for &kind in &UnitKind::ALL_KINDS {
        let base = GltfModelOverrides::base_stem(kind);
        let generic_body = find_scene_file(&asset_server, base);
        let generic_turret = find_scene_file(&asset_server, &format!("{}_turret", base));
        let mut logged_generic_body = false;
        let mut logged_generic_turret = false;

        for fac in factions {
            let fac_stem = GltfModelOverrides::file_stem(fac, kind);
            if let Some(ov) = find_scene_file(&asset_server, &fac_stem) {
                overrides.body_scenes.insert((fac, kind), ov);
                loaded_count += 1;
            } else if let Some(ov) = generic_body.clone() {
                overrides.body_scenes.insert((fac, kind), ov);
                if !logged_generic_body {
                    loaded_count += 1;
                    logged_generic_body = true;
                }
            }

            let fac_turret_stem = format!("{}_turret", fac_stem);
            if let Some(ov) = find_scene_file(&asset_server, &fac_turret_stem) {
                overrides.turret_scenes.insert((fac, kind), ov);
                loaded_count += 1;
            } else if let Some(ov) = generic_turret.clone() {
                overrides.turret_scenes.insert((fac, kind), ov);
                if !logged_generic_turret {
                    loaded_count += 1;
                    logged_generic_turret = true;
                }
            }
        }
    }

    if loaded_count > 0 {
        println!(
            "[Assets] Loaded {} custom .glb/.gltf model override(s) from assets/models/",
            loaded_count
        );
    }
    commands.insert_resource(overrides);
    commands.init_resource::<GltfTeamMaterialCache>();
}

/// Apply automatic team-color & team-emissive tinting once a spawned `.glb` scene finishes instantiating.
///
/// Only runs on newly spawned untagged `GltfTeamTint` entities — zero per-frame overhead afterward!
pub fn apply_gltf_team_tints(
    mut commands: Commands,
    mut mat_cache: ResMut<GltfTeamMaterialCache>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    root_q: Query<(Entity, &GltfTeamTint, &Children), Without<GltfTeamTintApplied>>,
    children_q: Query<&Children>,
    mut mesh_q: Query<(Option<&Name>, &mut MeshMaterial3d<StandardMaterial>)>,
) {
    for (root_ent, tint, children) in root_q.iter() {
        let team = tint.0;
        let paint = team_paint_color(team);
        let paint_lin = LinearRgba::from(paint);

        // Iterative DFS across the spawned glTF scene hierarchy.
        let mut stack: Vec<Entity> = children.iter().copied().collect();
        let mut saw_any_mesh = false;

        while let Some(ent) = stack.pop() {
            if let Ok((name_opt, mut mat_h)) = mesh_q.get_mut(ent) {
                saw_any_mesh = true;
                if let Some(name) = name_opt {
                    let is_paint = is_team_color_name(name.as_str());
                    let is_glow = is_team_emissive_name(name.as_str());
                    if is_paint || is_glow {
                        let key = (mat_h.0.id(), team);
                        let tinted = if let Some(cached) = mat_cache.cache.get(&key) {
                            cached.clone()
                        } else if let Some(orig) = materials.get(&mat_h.0).cloned() {
                            let mut cloned = orig;
                            if is_paint {
                                cloned.base_color = paint;
                            }
                            if is_glow {
                                cloned.emissive = LinearRgba::new(
                                    paint_lin.red * 3.8,
                                    paint_lin.green * 3.8,
                                    paint_lin.blue * 3.8,
                                    1.0,
                                );
                            }
                            let handle = materials.add(cloned);
                            mat_cache.cache.insert(key, handle.clone());
                            handle
                        } else {
                            mat_h.0.clone()
                        };
                        mat_h.0 = tinted;
                    }
                }
            }
            if let Ok(sub) = children_q.get(ent) {
                stack.extend(sub.iter().copied());
            }
        }

        // Wait until the glTF asset actually instantiates at least one mesh child before marking done.
        if saw_any_mesh {
            commands.entity(root_ent).insert(GltfTeamTintApplied);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faction_file_stems_do_not_collide_across_factions() {
        assert_eq!(
            GltfModelOverrides::file_stem(Faction::Uef, UnitKind::Acu),
            "uef_acu"
        );
        assert_eq!(
            GltfModelOverrides::file_stem(Faction::Cybran, UnitKind::Acu),
            "cybran_acu"
        );
        assert_eq!(
            GltfModelOverrides::file_stem(Faction::Aeon, UnitKind::Acu),
            "aeon_acu"
        );
        assert_eq!(
            GltfModelOverrides::file_stem(Faction::Seraphim, UnitKind::Acu),
            "seraphim_acu"
        );
        assert_eq!(
            GltfModelOverrides::file_stem(Faction::Cybran, UnitKind::Monkeylord),
            "cybran_monkeylord"
        );
    }

    #[test]
    fn gltf_meta_sidecar_and_team_names_parse_cleanly() {
        let meta = GltfModelMeta::parse_str(
            "# Custom ACU model alignment\nscale = 1.35\ny_offset = -0.25\nyaw_deg = 180\nturret_y = 7.5\n",
        );
        assert!((meta.scale_mul - 1.35).abs() < 1e-4);
        assert!((meta.y_offset + 0.25).abs() < 1e-4);
        assert!((meta.yaw_rad - std::f32::consts::PI).abs() < 1e-4);
        assert_eq!(meta.turret_y, Some(7.5));

        assert!(is_team_color_name("Hull_Team_Color"));
        assert!(is_team_color_name("shoulder_teamcolor_01"));
        assert!(is_team_color_name("wing_team_paint"));
        assert!(!is_team_color_name("steel_chassis"));
        assert!(is_team_emissive_name("visor_team_glow"));
        assert!(is_team_emissive_name("core_team_emissive"));
    }
}
