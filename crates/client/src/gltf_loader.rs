use bevy::prelude::*;
use sim_core::UnitKind;
use std::collections::HashMap;
use std::path::Path;

/// Optional drop-in `.glb` / `.gltf` model overrides loaded from `assets/models/<name>.glb`.
///
/// Any unit or structure with a matching `.glb` file automatically renders using that high-poly
/// artist/AI-generated 3D model; everything else falls back seamlessly to our procedural UEF meshes!
#[derive(Resource, Default)]
pub struct GltfModelOverrides {
    pub body_scenes: HashMap<UnitKind, Handle<Scene>>,
    pub turret_scenes: HashMap<UnitKind, Handle<Scene>>,
}

impl GltfModelOverrides {
    pub fn file_stem(kind: UnitKind) -> &'static str {
        match kind {
            UnitKind::Acu => "uef_acu",
            UnitKind::Engineer => "uef_engineer",
            UnitKind::MechMarine => "uef_mech_marine",
            UnitKind::Striker => "uef_striker",
            UnitKind::Lobo => "uef_lobo",
            UnitKind::Snoop => "uef_snoop",
            UnitKind::MobileAa => "uef_mobile_aa",
            UnitKind::AirScout => "uef_air_scout",
            UnitKind::Interceptor => "uef_interceptor",
            UnitKind::Bomber => "uef_bomber",
            UnitKind::AirTransport => "uef_air_transport",
            UnitKind::Frigate => "uef_frigate",
            UnitKind::Submarine => "uef_submarine",
            UnitKind::MassExtractor => "uef_mex",
            UnitKind::PowerGenerator => "uef_pgen",
            UnitKind::HydroPlant => "uef_hydro",
            UnitKind::MassStorage => "uef_mass_storage",
            UnitKind::EnergyStorage => "uef_energy_storage",
            UnitKind::LandFactory => "uef_land_factory",
            UnitKind::AirFactory => "uef_air_factory",
            UnitKind::NavalFactory => "uef_naval_factory",
            UnitKind::PointDefense => "uef_pd",
            UnitKind::AaTurret => "uef_aa_turret",
            UnitKind::TorpedoLauncher => "uef_torpedo_launcher",
            UnitKind::Radar => "uef_radar",
            UnitKind::Sonar => "uef_sonar",
            UnitKind::Wall => "uef_wall",
            UnitKind::T2Engineer => "uef_t2_engineer",
            UnitKind::Pillar => "uef_pillar",
            UnitKind::Mongoose => "uef_mongoose",
            UnitKind::Stinger => "uef_stinger",
            UnitKind::Destroyer => "uef_destroyer",
            UnitKind::T2MassExtractor => "uef_t2_mex",
            UnitKind::T2PowerGenerator => "uef_t2_pgen",
            UnitKind::ShieldGenerator => "uef_shield_generator",
            UnitKind::T2PointDefense => "uef_triad_pd",
            UnitKind::TacticalMissileDefense => "uef_tmd",
            UnitKind::MobileShield => "uef_parashield",
            UnitKind::TacticalMissileLauncher => "uef_tml",
            UnitKind::T2LandFactory => "uef_t2_land_factory",
            UnitKind::T2AirFactory => "uef_t2_air_factory",
            UnitKind::T2NavalFactory => "uef_t2_naval_factory",
            UnitKind::T3Engineer => "uef_t3_engineer",
            UnitKind::Titan => "uef_titan",
            UnitKind::Percival => "uef_percival",
            UnitKind::StrategicBomber => "uef_strategic_bomber",
            UnitKind::Battleship => "uef_battleship",
            UnitKind::T3MassExtractor => "uef_t3_mex",
            UnitKind::T3PowerGenerator => "uef_t3_pgen",
            UnitKind::T3HeavyShield => "uef_t3_shield",
            UnitKind::OmniSensor => "uef_omni_sensor",
            UnitKind::NukeSilo => "uef_nuke_silo",
            UnitKind::AntiNuke => "uef_anti_nuke",
            UnitKind::T3LandFactory => "uef_t3_land_factory",
            UnitKind::T3AirFactory => "uef_t3_air_factory",
            UnitKind::T3NavalFactory => "uef_t3_naval_factory",
            UnitKind::Fatboy => "uef_fatboy",
            UnitKind::T2AaFlak => "uef_t2_flak",
            UnitKind::T3SamLauncher => "uef_t3_sam",
            UnitKind::T2MobileFlak => "uef_t2_mobile_flak",
            UnitKind::AirSuperiorityFighter => "uef_wasp_asf",
            UnitKind::T2Artillery => "uef_t2_artillery",
            UnitKind::T3HeavyArtillery => "uef_duke_artillery",
            UnitKind::T3PointDefense => "uef_ravager_pd",
            UnitKind::T2MassFabricator => "uef_t2_mass_fab",
            UnitKind::T3MassFabricator => "uef_t3_mass_fab",
            UnitKind::MobileMissileLauncher => "uef_flapjack_mml",
            UnitKind::MobileHeavyArtillery => "uef_demolisher_arty",
            UnitKind::HeavyGunship => "uef_broadsword_gunship",
            UnitKind::SpyPlane => "uef_sr90_spy_plane",
            UnitKind::Cruiser => "uef_governor_cruiser",
            UnitKind::Mavor => "uef_mavor",
            UnitKind::QuantumGateway => "uef_quantum_gateway",
            UnitKind::Sacu => "uef_sacu",
            UnitKind::Atlantis => "uef_atlantis",
            UnitKind::NovaxCenter => "uef_novax_center",
            UnitKind::NovaxSatellite => "uef_novax_satellite",
            UnitKind::Monkeylord => "cybran_monkeylord",
            UnitKind::Megalith => "cybran_megalith",
            UnitKind::SoulRipper => "cybran_soul_ripper",
            UnitKind::Scathis => "cybran_scathis",
            UnitKind::GalacticColossus => "aeon_galactic_colossus",
            UnitKind::Czar => "aeon_czar",
            UnitKind::Tempest => "aeon_tempest",
            UnitKind::Paragon => "aeon_paragon",
            UnitKind::Ythotha => "seraphim_ythotha",
            UnitKind::Ahwassa => "seraphim_ahwassa",
            UnitKind::YolonaOss => "seraphim_yolona_oss",
            UnitKind::Hovatham => "seraphim_hovatham",
            UnitKind::YthothaStorm => "seraphim_ythotha_storm",
        }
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

/// Scan `assets/models/` at startup and load any present `.glb` overrides via Bevy's `AssetServer`.
pub fn load_gltf_overrides(mut commands: Commands, asset_server: Res<AssetServer>) {
    let mut overrides = GltfModelOverrides::default();
    let mut loaded_count = 0usize;

    for &kind in &UnitKind::ALL_KINDS {
        let stem = GltfModelOverrides::file_stem(kind);
        let body_rel = format!("models/{}.glb", stem);
        let body_fs = format!("assets/{}", body_rel);
        if Path::new(&body_fs).exists() {
            overrides.body_scenes.insert(
                kind,
                asset_server.load(GltfAssetLabel::Scene(0).from_asset(body_rel)),
            );
            loaded_count += 1;
        }

        let turret_rel = format!("models/{}_turret.glb", stem);
        let turret_fs = format!("assets/{}", turret_rel);
        if Path::new(&turret_fs).exists() {
            overrides.turret_scenes.insert(
                kind,
                asset_server.load(GltfAssetLabel::Scene(0).from_asset(turret_rel)),
            );
            loaded_count += 1;
        }
    }

    if loaded_count > 0 {
        println!("[Assets] Loaded {} custom .glb model override(s) from assets/models/", loaded_count);
    }
    commands.insert_resource(overrides);
}
