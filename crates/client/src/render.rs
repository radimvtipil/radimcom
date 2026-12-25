use crate::audio::{AudioEngine, SfxKind};
use crate::music::{music_intensity_label, MusicMood};
use crate::camera::StrategicCamera;
use crate::gltf_loader::{GltfModelOverrides, GltfTeamTint};
use crate::lobby::{GraphicsQuality, LobbyState};
use crate::minimap::MinimapState;
use crate::models::{
    build_faction_armor_pbr_textures, build_mech_leg_mesh, build_rock_mesh, build_tree_mesh,
    build_turret_mesh, build_unit_mesh, build_wreck_mesh, turret_pivot_y, unit_leg_mounts,
};
use crate::pause_menu::PauseMenuState;
use crate::selection::{CommandMode, SelectionState};
use crate::terrain_material::{
    build_seamless_detail_textures, build_sky_ibl_cubemaps, build_terrain_detail_normal_map,
    build_terrain_splat_map, build_water_depth_map, stamp_concrete_apron, ShieldExtension,
    ShieldMaterial, ShieldParams, TerrainBiomeParams, TerrainMaterial, TerrainSplatExtension,
    UnitArmorExtension, UnitArmorMaterial, UnitArmorParams, WaterBiomeParams, WaterMaterial,
};
use crate::terrain_mesh::{
    apply_biome_prop_materials, build_terrain_base_albedo, build_terrain_mesh,
    build_terrain_normal_map, composite_terrain_with_fog, deform_terrain_crater,
    restore_terrain_mesh, spawn_deposit_meshes, spawn_environment_scenery, spawn_sky_and_horizon,
    stamp_scorch_crater, stamp_tread_track, MapSceneryEntity, WindSwayTree, TERRAIN_TEX_SIZE,
    WATER_LEVEL_M,
};
use crate::vfx::{
    spawn_3d_flash, spawn_3d_shockwave_ring, spawn_artillery_smoke_wisp, spawn_damaged_unit_smoke,
    spawn_debris_chunks, spawn_dust_puff, spawn_jet_afterburner_puff, spawn_missile_trail_puff,
    spawn_nano_spark_puff, spawn_naval_bow_wake, spawn_strategic_nuke_detonation,
    spawn_water_splash, spawn_wreck_smoke_puff, ExplosionFlash, ExplosionLight, VfxAssets,
};
use crate::weather::{LightingPreset, PrimarySunLight, RimFillLight, WeatherState};
use bevy::image::ImageSampler;
use bevy::pbr::{CascadeShadowConfigBuilder, ExtendedMaterial, NotShadowCaster};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{
    AcuUpgrade, AdjacencyKind, AiDifficulty, AiPersonality, BeamKind, BiomeTheme, CommandKind,
    DepositKind, EntityId, ExplosionEvent, Faction, GameMode, GameMods, IntelState, MapPreset,
    PlayerCommand, ProjectileKind, PropKind, ReclaimPopupEvent, RenderProjectile, RenderUnit,
    ReplayLog, SacuPreset, SimWorld, SkirmishAi, SurvivalState, TacticalAlertEvent,
    TacticalAlertKind, TeamId, UnitKind, Vec2Fx, WeaponFireEvent, DEFAULT_MAP_SIZE_M, MAX_PLAYERS,
    SIM_HZ,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

pub struct ActiveExplosion {
    pub pos: Vec3,
    pub max_radius: f32,
    pub kind: ProjectileKind,
    pub is_acu_nuke: bool,
    pub age: f32,
    pub lifetime: f32,
}

pub struct ActiveWaterRipple {
    pub pos_xz: Vec2,
    pub max_radius: f32,
    pub age: f32,
    pub lifetime: f32,
}

pub const QUICKSAVE_PATH: &str = "saves/quicksave.json";
pub const REPLAY_PATH: &str = "replays/last_match.json";

pub struct ActiveReclaimPopup {
    pub pos: Vec3,
    pub mass: u32,
    pub energy: u32,
    pub age: f32,
    pub lifetime: f32,
}

#[derive(Component)]
pub struct ReclaimPopupLabel(pub usize);

pub const MAX_RECLAIM_POPUPS: usize = 20;

pub struct ReplayPlayback {
    pub log: ReplayLog,
    pub cursor: usize,
}

/// Holds the decoupled deterministic simulation and interpolation state.
#[derive(Resource)]
pub struct SimRunner {
    pub world: SimWorld,
    pub accumulator: f32,
    pub paused: bool,
    pub speed_mult: f32,
    pub last_tick_ms: f32,
    pub snapshot: Vec<RenderUnit>,
    pub projectiles: Vec<RenderProjectile>,
    pub active_explosions: Vec<ActiveExplosion>,
    pub active_ripples: Vec<ActiveWaterRipple>,
    pub active_reclaim_popups: Vec<ActiveReclaimPopup>,
    pub rally_marker: Option<Vec3>,
    pub is_battle_mode: bool,
    /// When true, Slot 0 (Blue) is also controlled by `SkirmishAi` for full AI-vs-AI spectating!
    pub spectator: bool,
    /// Optional Fog-of-War POV team in Replay / Spectator mode (`None` = Observer all-vision).
    pub pov_team: Option<TeamId>,
    pub fog_enabled: bool,
    pub show_all_intel_rings: bool,
    pub ais: Vec<SkirmishAi>,
    pub ai_difficulty: Option<AiDifficulty>,
    pub ai_personalities: [AiPersonality; MAX_PLAYERS],
    pub replay: ReplayLog,
    pub replay_playback: Option<ReplayPlayback>,
    pub replay_saved_msg: Option<String>,
    pub needs_visual_reset: bool,
    pub needs_map_rebuild: bool,
    pub map_preset: MapPreset,
    pub map_seed: u64,
    pub biome: BiomeTheme,
    pub unit_cap: usize,
    pub mods: GameMods,
    cmd_seq: u32,
    raw_explosions: Vec<ExplosionEvent>,
    raw_fire_events: Vec<WeaponFireEvent>,
    raw_build_completes: Vec<[f32; 3]>,
    raw_nuke_alerts: Vec<[f32; 3]>,
    raw_tactical_alerts: Vec<TacticalAlertEvent>,
    raw_reclaim_popups: Vec<ReclaimPopupEvent>,
    /// Remaining seconds to display the global "NUCLEAR LAUNCH DETECTED" warning banner.
    pub nuke_alert_timer: f32,
    pub recoil_triggers: Vec<EntityId>,
}

#[derive(Resource)]
pub struct FogOfWarTexture {
    pub handle: Handle<Image>,
    pub terrain_normal: Handle<Image>,
    pub splat_map: Handle<Image>,
    pub water_depth_map: Handle<Image>,
    pub terrain_material: Handle<TerrainMaterial>,
    pub water_material: Handle<WaterMaterial>,
    pub terrain_mesh: Handle<Mesh>,
    /// 512×512 procedural terrain albedo + persistent explosion scorch craters.
    pub base_albedo: Vec<[u8; 3]>,
    pub clean_albedo: Vec<[u8; 3]>,
    pub splat_data: Vec<u8>,
    pub splat_dirty: bool,
    pub last_splat_upload_secs: f32,
    pub stamped_aprons: HashSet<EntityId>,
    pub craters_dirty: bool,
    pub water_depth_dirty: bool,
    pub last_tick: u64,
    pub last_fog_enabled: bool,
    pub last_pov_team: Option<TeamId>,
    pub last_tex_upload_secs: f32,
    pub last_mesh_deform_secs: f32,
    pub pending_mesh_craters: Vec<(f32, f32, f32, f32)>,
}

impl SimRunner {
    #[allow(clippy::too_many_arguments)]
    pub fn skirmish_on_map_with_config(
        map_preset: MapPreset,
        map_seed: u64,
        biome: BiomeTheme,
        mode: GameMode,
        ai_difficulty: Option<AiDifficulty>,
        ai_personalities: [AiPersonality; MAX_PLAYERS],
        fog_enabled: bool,
        spectator: bool,
        unit_cap: usize,
        mods: GameMods,
        factions: [Faction; MAX_PLAYERS],
    ) -> Self {
        let seed = 1337;
        let mut world = SimWorld::with_map_seeded(map_preset, map_seed, seed);
        world.unit_cap = unit_cap;
        world.mods = mods;
        world.set_factions(factions);
        let eff_diff = if spectator || mode == GameMode::Survival {
            ai_difficulty.or(Some(AiDifficulty::Normal))
        } else {
            ai_difficulty
        };
        if mode == GameMode::Survival {
            world.survival.difficulty_pct = match eff_diff {
                Some(AiDifficulty::Easy) => 75,
                Some(AiDifficulty::Hard) => 135,
                _ => 100,
            };
        }
        world.spawn_skirmish_mode(mode);
        let mut ais = Vec::new();
        if let Some(diff) = eff_diff {
            if mode == GameMode::Survival {
                // In Survival, slots 1..3 are deterministic wave invaders; only attach AI to slot 0 if spectating!
                if spectator {
                    ais.push(SkirmishAi::with_personality(0, diff, ai_personalities[0]));
                }
            } else {
                let start_slot = if spectator { 0 } else { 1 };
                for slot in start_slot..MAX_PLAYERS {
                    if world.active_players[slot] {
                        ais.push(SkirmishAi::with_personality(
                            slot as TeamId,
                            diff,
                            ai_personalities[slot],
                        ));
                    }
                }
            }
        }
        let mut runner = Self::from_world(
            world,
            seed,
            biome,
            false,
            spectator,
            ais,
            eff_diff,
            ai_personalities,
        );
        runner.fog_enabled = fog_enabled;
        runner
    }

    pub fn battle_on_map(
        map_preset: MapPreset,
        map_seed: u64,
        biome: BiomeTheme,
        units_per_team: usize,
    ) -> Self {
        let seed = 1337;
        let mut world = SimWorld::with_map_seeded(map_preset, map_seed, seed);
        world.game_mode = GameMode::BattleShowcase;
        world.set_team_faction(0, Faction::Uef);
        world.set_team_faction(1, Faction::Cybran);
        world.spawn_battle_scenario(units_per_team);
        Self::from_world(
            world,
            seed,
            biome,
            true,
            true,
            Vec::new(),
            None,
            [AiPersonality::Balanced; MAX_PLAYERS],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_world(
        world: SimWorld,
        seed: u64,
        biome: BiomeTheme,
        is_battle_mode: bool,
        spectator: bool,
        ais: Vec<SkirmishAi>,
        ai_difficulty: Option<AiDifficulty>,
        ai_personalities: [AiPersonality; MAX_PLAYERS],
    ) -> Self {
        let map_preset = world.terrain.preset;
        let map_seed = world.terrain.map_seed;
        let unit_cap = world.unit_cap;
        let mods = world.mods;
        let mut replay = ReplayLog::with_config(
            seed,
            map_preset,
            world.game_mode,
            world.factions,
            unit_cap,
            mods,
            ai_difficulty,
            spectator,
        );
        replay.map_seed = map_seed;
        replay.biome = biome;
        replay.ai_personalities = ai_personalities;
        let mut snapshot = Vec::with_capacity(world.unit_count());
        world.fill_render_snapshot(&mut snapshot);
        Self {
            world,
            accumulator: 0.0,
            paused: false,
            speed_mult: 1.0,
            last_tick_ms: 0.0,
            snapshot,
            projectiles: Vec::with_capacity(512),
            active_explosions: Vec::with_capacity(256),
            active_ripples: Vec::with_capacity(128),
            active_reclaim_popups: Vec::with_capacity(MAX_RECLAIM_POPUPS),
            rally_marker: None,
            is_battle_mode,
            spectator,
            pov_team: None,
            // Fog of war ON in Skirmish gameplay; OFF by default in Battle Showcase & Spectator mode.
            fog_enabled: !is_battle_mode && !spectator,
            show_all_intel_rings: false,
            ais,
            ai_difficulty,
            ai_personalities,
            replay,
            replay_playback: None,
            replay_saved_msg: None,
            needs_visual_reset: true,
            needs_map_rebuild: false,
            map_preset,
            map_seed,
            biome,
            unit_cap,
            mods,
            cmd_seq: 0,
            raw_explosions: Vec::with_capacity(128),
            raw_fire_events: Vec::with_capacity(128),
            raw_build_completes: Vec::with_capacity(16),
            raw_nuke_alerts: Vec::with_capacity(8),
            raw_tactical_alerts: Vec::with_capacity(16),
            raw_reclaim_popups: Vec::with_capacity(24),
            nuke_alert_timer: 0.0,
            recoil_triggers: Vec::with_capacity(128),
        }
    }

    pub fn is_replay_mode(&self) -> bool {
        self.replay_playback.is_some()
    }

    /// Active Fog-of-War viewer team (`pov_team` in Replay/Spectator, or `0` in normal play).
    pub fn viewer_team(&self) -> TeamId {
        self.pov_team.unwrap_or(0)
    }

    /// Switch Fog-of-War POV in Replay or Spectator mode (`None` = Observer all-vision, `Some(t)` = Team `t`'s exact vision!).
    pub fn set_pov_team(&mut self, team: Option<TeamId>) {
        self.pov_team = team;
        self.fog_enabled = team.is_some();
        let viewer = self.viewer_team();
        self.world.fill_render_snapshot_for_team(viewer, &mut self.snapshot);
    }

    /// Fast-forward a running replay deterministically by up to `ticks` (e.g. +30s = 300 ticks).
    pub fn skip_replay_ticks(&mut self, ticks: u64) {
        let Some(ref mut pb) = self.replay_playback else {
            return;
        };
        let target_tick = (self.world.tick + ticks).min(pb.log.final_tick);
        let mut discard_exp = Vec::new();
        let mut discard_fire = Vec::new();
        let mut discard_bc = Vec::new();
        let mut discard_nuke = Vec::new();
        let mut discard_alert = Vec::new();
        let mut discard_rec = Vec::new();
        while self.world.tick < target_tick {
            while pb.cursor < pb.log.entries.len()
                && pb.log.entries[pb.cursor].tick <= self.world.tick
            {
                self.world
                    .enqueue_command(pb.log.entries[pb.cursor].command.clone());
                pb.cursor += 1;
            }
            self.world.step();
            self.world.drain_explosions(&mut discard_exp);
            self.world.drain_fire_events(&mut discard_fire);
            self.world.drain_build_completes(&mut discard_bc);
            self.world.drain_nuke_launch_alerts(&mut discard_nuke);
            self.world.drain_tactical_alerts(&mut discard_alert);
            self.world.drain_reclaim_popups(&mut discard_rec);
            discard_exp.clear();
            discard_fire.clear();
            discard_bc.clear();
            discard_nuke.clear();
            discard_alert.clear();
            discard_rec.clear();
            if self.world.tick >= pb.log.final_tick {
                self.paused = true;
                break;
            }
        }
        let viewer = self.viewer_team();
        self.world.fill_render_snapshot_for_team(viewer, &mut self.snapshot);
        self.world.fill_projectile_snapshot(&mut self.projectiles);
        self.active_explosions.clear();
        self.active_ripples.clear();
        self.active_reclaim_popups.clear();
    }

    pub fn save_to_file(&self, path: &str) -> Result<String, String> {
        let log = self
            .replay_playback
            .as_ref()
            .map(|pb| &pb.log)
            .unwrap_or(&self.replay);
        let json = log
            .to_json_pretty()
            .map_err(|e| format!("JSON encode error: {}", e))?;
        if let Some(parent) = std::path::Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed creating dir {:?}: {}", parent, e))?;
            }
        }
        std::fs::write(path, json).map_err(|e| format!("Write error: {}", e))?;
        let secs = log.final_tick / SIM_HZ as u64;
        let msg = format!(
            "Saved ({:02}:{:02}, {} cmds) -> {}",
            secs / 60,
            secs % 60,
            log.entries.len(),
            path
        );
        println!("[Save/Replay] {}", msg);
        Ok(msg)
    }

    fn slug_filename(&self, dir: &str) -> String {
        let log = self
            .replay_playback
            .as_ref()
            .map(|pb| &pb.log)
            .unwrap_or(&self.replay);
        let map_slug: String = log
            .map_preset
            .label()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let mode_slug = match log.mode {
            GameMode::Skirmish1v1 => "1v1",
            GameMode::Skirmish2v2 => "2v2",
            GameMode::FreeForAll4P => "4p_ffa",
            GameMode::Skirmish4v4 => "4v4",
            GameMode::FreeForAll8P => "8p_ffa",
            GameMode::Survival => "survival",
            GameMode::BattleShowcase => "battle",
        };
        let secs = log.final_tick / SIM_HZ as u64;
        if log.map_preset.is_procedural() {
            format!(
                "{}/{}_s{}_{}_{:02}m{:02}s.json",
                dir,
                map_slug,
                log.map_seed,
                mode_slug,
                secs / 60,
                secs % 60
            )
        } else {
            format!(
                "{}/{}_{}_{:02}m{:02}s.json",
                dir,
                map_slug,
                mode_slug,
                secs / 60,
                secs % 60
            )
        }
    }

    /// Save both `replays/last_match.json` and a named archive copy in `replays/` for the Replay Browser!
    pub fn save_archive_replay(&self) -> Result<String, String> {
        let _ = self.save_to_file(REPLAY_PATH)?;
        let archive_path = self.slug_filename("replays");
        self.save_to_file(&archive_path)
    }

    /// Save both `saves/quicksave.json` and a named archive copy in `saves/` for the Save Browser!
    pub fn save_archive_quicksave(&self) -> Result<String, String> {
        let _ = self.save_to_file(QUICKSAVE_PATH)?;
        let archive_path = self.slug_filename("saves");
        self.save_to_file(&archive_path)
    }

    /// Deterministically fast-forward a saved `ReplayLog` JSON back to `final_tick` and resume live play!
    pub fn load_save_from_file(path: &str) -> Result<Self, String> {
        let json = std::fs::read_to_string(path)
            .map_err(|_| format!("No save file found at {}", path))?;
        let log = ReplayLog::from_json(&json).map_err(|e| format!("Invalid save JSON: {}", e))?;
        let world = log.replay_skirmish();
        let is_battle = log.mode == GameMode::BattleShowcase;
        let mut ais = Vec::new();
        let eff_diff = if log.spectator && !is_battle {
            log.ai_difficulty.or(Some(AiDifficulty::Normal))
        } else {
            log.ai_difficulty
        };
        if !is_battle {
            if let Some(diff) = eff_diff {
                if log.mode == GameMode::Survival {
                    if log.spectator {
                        ais.push(SkirmishAi::with_personality(
                            0,
                            diff,
                            log.ai_personalities[0],
                        ));
                    }
                } else {
                    let start_slot = if log.spectator { 0 } else { 1 };
                    for slot in start_slot..MAX_PLAYERS {
                        if world.active_players[slot] {
                            ais.push(SkirmishAi::with_personality(
                                slot as TeamId,
                                diff,
                                log.ai_personalities[slot],
                            ));
                        }
                    }
                }
            }
        }
        let max_p0_seq = log
            .entries
            .iter()
            .filter(|e| e.command.player_id == 0)
            .map(|e| e.command.seq)
            .max()
            .unwrap_or(0);
        let secs = world.tick / SIM_HZ as u64;
        let unit_n = world.unit_count();
        let pers = log.ai_personalities;
        let mut runner = Self::from_world(
            world,
            log.seed,
            log.biome,
            is_battle,
            log.spectator,
            ais,
            eff_diff,
            pers,
        );
        runner.cmd_seq = max_p0_seq;
        runner.replay = log;
        runner.needs_map_rebuild = true;
        runner.needs_visual_reset = true;
        runner.replay_saved_msg = Some(format!(
            "Loaded QuickSave ({:02}:{:02}, {} units)",
            secs / 60,
            secs % 60,
            unit_n
        ));
        Ok(runner)
    }

    /// Launch the In-Client 3D Replay Viewer from a saved `ReplayLog` JSON (tick 0 -> `final_tick`).
    pub fn start_replay_from_file(path: &str) -> Result<Self, String> {
        let json = std::fs::read_to_string(path)
            .map_err(|_| format!("No replay file found at {}", path))?;
        let log =
            ReplayLog::from_json(&json).map_err(|e| format!("Invalid replay JSON: {}", e))?;
        let world = log.build_initial_world();
        let is_battle = log.mode == GameMode::BattleShowcase;
        let tot_secs = log.final_tick / SIM_HZ as u64;
        let pers = log.ai_personalities;
        let mut runner = Self::from_world(
            world,
            log.seed,
            log.biome,
            is_battle,
            true,
            Vec::new(),
            log.ai_difficulty,
            pers,
        );
        runner.fog_enabled = false;
        runner.replay = log.clone();
        runner.replay_playback = Some(ReplayPlayback { log, cursor: 0 });
        runner.needs_map_rebuild = true;
        runner.needs_visual_reset = true;
        runner.replay_saved_msg = Some(format!(
            "Watching Replay (Duration {:02}:{:02} - [+/-] up to 16x, [Space] Pause)",
            tot_secs / 60,
            tot_secs % 60
        ));
        Ok(runner)
    }

    pub fn restart(&mut self) {
        if let Some(pb) = self.replay_playback.take() {
            let world = pb.log.build_initial_world();
            let is_battle = pb.log.mode == GameMode::BattleShowcase;
            let mut fresh = Self::from_world(
                world,
                pb.log.seed,
                pb.log.biome,
                is_battle,
                true,
                Vec::new(),
                pb.log.ai_difficulty,
                pb.log.ai_personalities,
            );
            fresh.fog_enabled = false;
            fresh.replay = pb.log.clone();
            fresh.replay_playback = Some(ReplayPlayback {
                log: pb.log,
                cursor: 0,
            });
            *self = fresh;
            return;
        }
        let map = self.map_preset;
        let map_seed = self.map_seed;
        let biome = self.biome;
        let fresh = if self.is_battle_mode {
            Self::battle_on_map(map, map_seed, biome, 200)
        } else {
            Self::skirmish_on_map_with_config(
                map,
                map_seed,
                biome,
                self.world.game_mode,
                self.ai_difficulty,
                self.ai_personalities,
                self.fog_enabled,
                self.spectator,
                self.unit_cap,
                self.mods,
                self.world.factions,
            )
        };
        *self = fresh;
    }

    fn enqueue_player_cmd(&mut self, kind: CommandKind) {
        self.cmd_seq += 1;
        let cmd = PlayerCommand {
            player_id: 0,
            seq: self.cmd_seq,
            kind,
        };
        self.replay.record(self.world.tick, cmd.clone());
        self.world.enqueue_command(cmd);
    }

    pub fn issue_move_units(&mut self, units: Vec<EntityId>, dest: Vec2, append: bool) {
        let y = self.world.terrain.sample_height_f32(dest.x, dest.y);
        self.rally_marker = Some(Vec3::new(dest.x, y, dest.y));
        self.enqueue_player_cmd(CommandKind::MoveUnits {
            units,
            destination: Vec2Fx::from_f32(dest.x, dest.y),
            append,
        });
    }

    pub fn issue_move_formation(
        &mut self,
        units: Vec<EntityId>,
        line_start: Vec2,
        line_end: Vec2,
        append: bool,
        attack_move: bool,
    ) {
        let mid = (line_start + line_end) * 0.5;
        let y = self.world.terrain.sample_height_f32(mid.x, mid.y);
        self.rally_marker = Some(Vec3::new(mid.x, y, mid.y));
        self.enqueue_player_cmd(CommandKind::MoveFormation {
            units,
            line_start: Vec2Fx::from_f32(line_start.x, line_start.y),
            line_end: Vec2Fx::from_f32(line_end.x, line_end.y),
            append,
            attack_move,
        });
    }

    pub fn issue_attack_move(&mut self, units: Vec<EntityId>, dest: Vec2, append: bool) {
        let y = self.world.terrain.sample_height_f32(dest.x, dest.y);
        self.rally_marker = Some(Vec3::new(dest.x, y, dest.y));
        self.enqueue_player_cmd(CommandKind::AttackMoveUnits {
            units,
            destination: Vec2Fx::from_f32(dest.x, dest.y),
            append,
        });
    }

    pub fn issue_attack_unit(&mut self, units: Vec<EntityId>, target: EntityId, append: bool) {
        self.enqueue_player_cmd(CommandKind::AttackUnit {
            units,
            target,
            append,
        });
    }

    pub fn issue_patrol(&mut self, units: Vec<EntityId>, dest: Vec2, append: bool) {
        self.enqueue_player_cmd(CommandKind::PatrolUnits {
            units,
            destination: Vec2Fx::from_f32(dest.x, dest.y),
            append,
        });
    }

    pub fn issue_guard(&mut self, units: Vec<EntityId>, target: EntityId, append: bool) {
        self.enqueue_player_cmd(CommandKind::GuardUnits {
            units,
            target,
            append,
        });
    }

    pub fn issue_load_transport(
        &mut self,
        transport: EntityId,
        passengers: Vec<EntityId>,
        append: bool,
    ) {
        self.enqueue_player_cmd(CommandKind::LoadTransport {
            transport,
            passengers,
            append,
        });
    }

    pub fn issue_unload_transports(
        &mut self,
        transports: Vec<EntityId>,
        dest: Vec2,
        append: bool,
    ) {
        self.enqueue_player_cmd(CommandKind::UnloadTransports {
            transports,
            destination: Vec2Fx::from_f32(dest.x, dest.y),
            append,
        });
    }

    pub fn issue_ferry_transports(
        &mut self,
        transports: Vec<EntityId>,
        pickup: Vec2,
        drop: Vec2,
    ) {
        self.enqueue_player_cmd(CommandKind::FerryTransports {
            transports,
            pickup: Vec2Fx::from_f32(pickup.x, pickup.y),
            drop: Vec2Fx::from_f32(drop.x, drop.y),
        });
    }

    pub fn issue_stop(&mut self, units: Vec<EntityId>) {
        self.enqueue_player_cmd(CommandKind::StopUnits { units });
    }

    pub fn issue_build_structure(
        &mut self,
        builders: Vec<EntityId>,
        kind: UnitKind,
        pos: Vec2,
        append: bool,
    ) {
        self.enqueue_player_cmd(CommandKind::BuildStructure {
            builders,
            kind,
            pos: Vec2Fx::from_f32(pos.x, pos.y),
            append,
        });
    }

    pub fn issue_build_structure_line(
        &mut self,
        builders: Vec<EntityId>,
        kind: UnitKind,
        positions: Vec<Vec2>,
        append: bool,
    ) {
        self.enqueue_player_cmd(CommandKind::BuildStructureLine {
            builders,
            kind,
            positions: positions
                .into_iter()
                .map(|p| Vec2Fx::from_f32(p.x, p.y))
                .collect(),
            append,
        });
    }

    pub fn issue_build_batch(
        &mut self,
        builders: Vec<EntityId>,
        items: Vec<(UnitKind, Vec2)>,
        append: bool,
    ) {
        self.enqueue_player_cmd(CommandKind::BuildBatch {
            builders,
            items: items
                .into_iter()
                .map(|(k, p)| (k, Vec2Fx::from_f32(p.x, p.y)))
                .collect(),
            append,
        });
    }

    pub fn issue_overcharge(
        &mut self,
        acu: EntityId,
        target_pos: Vec2,
        target_entity: Option<EntityId>,
    ) {
        self.enqueue_player_cmd(CommandKind::Overcharge {
            acu,
            target_pos: Vec2Fx::from_f32(target_pos.x, target_pos.y),
            target_entity,
        });
    }

    pub fn issue_assist(&mut self, builders: Vec<EntityId>, target: EntityId, append: bool) {
        self.enqueue_player_cmd(CommandKind::AssistEntity {
            builders,
            target,
            append,
        });
    }

    pub fn issue_reclaim(&mut self, builders: Vec<EntityId>, prop_id: u32, append: bool) {
        self.enqueue_player_cmd(CommandKind::ReclaimProp {
            builders,
            prop_id,
            append,
        });
    }

    pub fn issue_queue_factory(&mut self, factories: Vec<EntityId>, kind: UnitKind, count: u8) {
        self.enqueue_player_cmd(CommandKind::QueueFactoryUnit {
            factories,
            kind,
            count,
        });
    }

    pub fn issue_set_factory_rally(&mut self, factories: Vec<EntityId>, rally: Vec2) {
        self.enqueue_player_cmd(CommandKind::SetFactoryRally {
            factories,
            rally: Vec2Fx::from_f32(rally.x, rally.y),
        });
    }

    pub fn issue_toggle_factory_repeat(&mut self, factories: Vec<EntityId>) {
        self.enqueue_player_cmd(CommandKind::ToggleFactoryRepeat { factories });
    }

    pub fn issue_toggle_factory_pause(&mut self, factories: Vec<EntityId>) {
        self.enqueue_player_cmd(CommandKind::ToggleFactoryPause { factories });
    }

    pub fn issue_upgrade_structures(&mut self, structures: Vec<EntityId>) {
        self.enqueue_player_cmd(CommandKind::UpgradeStructures { structures });
    }

    pub fn issue_upgrade_acu(&mut self, acu: EntityId, upgrade: AcuUpgrade) {
        self.enqueue_player_cmd(CommandKind::UpgradeAcu { acu, upgrade });
    }

    pub fn issue_upgrade_sacu(&mut self, sacus: Vec<EntityId>, preset: SacuPreset) {
        self.enqueue_player_cmd(CommandKind::UpgradeSacu { sacus, preset });
    }

    pub fn issue_launch_nuke(&mut self, silos: Vec<EntityId>, target: Vec2) {
        self.enqueue_player_cmd(CommandKind::LaunchNuke {
            silos,
            target: Vec2Fx::from_f32(target.x, target.y),
        });
    }
}

#[derive(Component)]
pub struct UnitVisual;

#[derive(Component)]
pub struct TurretVisual;

#[derive(Component)]
pub struct PropVisual;

#[derive(Component)]
pub struct ProjectileVisual;

#[derive(Component)]
pub struct MechLegVisual;

#[derive(Component)]
pub struct ShieldDomeVisual;

#[derive(Component)]
pub struct ContactShadowVisual;

#[derive(Component)]
pub struct BeamVisual;

#[derive(Component)]
pub struct StrategicIconVisual;

#[derive(Component)]
pub struct HudText;

#[derive(Resource)]
pub struct UnitAssetCache {
    pub unit_index: HashMap<EntityId, Entity>,
    pub unit_kind_index: HashMap<EntityId, UnitKind>,
    pub turret_index: HashMap<EntityId, Entity>,
    pub leg_index: HashMap<EntityId, Vec<Entity>>,
    pub icon_index: HashMap<EntityId, Entity>,
    pub shield_dome_index: HashMap<EntityId, Entity>,
    pub shadow_index: HashMap<EntityId, Entity>,
    pub beam_core_index: HashMap<EntityId, Entity>,
    pub beam_halo_index: HashMap<EntityId, Entity>,
    pub shield_last_hp: HashMap<EntityId, f32>,
    pub shield_hit_pulse: HashMap<EntityId, f32>,
    pub turret_recoil: HashMap<EntityId, f32>,
    pub prop_index: HashMap<u32, Entity>,
    pub proj_index: HashMap<u32, Entity>,
    pub body_meshes: HashMap<(Faction, UnitKind, TeamId), Handle<Mesh>>,
    pub turret_meshes: HashMap<(Faction, UnitKind, TeamId), Handle<Mesh>>,
    pub leg_meshes: HashMap<(Faction, UnitKind, TeamId), Handle<Mesh>>,
    pub mat_units: [Handle<UnitArmorMaterial>; 4],
    pub mat_ghost_queued: Handle<StandardMaterial>,
    pub mat_ghost_valid: Handle<StandardMaterial>,
    pub mat_ghost_invalid: Handle<StandardMaterial>,
    pub mesh_shield_dome: Handle<Mesh>,
    pub mat_shield_dome: HashMap<EntityId, Handle<ShieldMaterial>>,
    pub mat_tree: Handle<StandardMaterial>,
    pub mat_rock: Handle<StandardMaterial>,
    pub mesh_rock: Handle<Mesh>,
    pub mesh_tree: Handle<Mesh>,
    pub mesh_wreck: Handle<Mesh>,
}

impl UnitAssetCache {
    #[inline]
    pub fn mat_for_faction(&self, faction: Faction) -> Handle<UnitArmorMaterial> {
        let idx = match faction {
            Faction::Uef => 0,
            Faction::Cybran => 1,
            Faction::Aeon => 2,
            Faction::Seraphim => 3,
        };
        self.mat_units[idx].clone()
    }
}

pub fn unit_mesh_height(kind: UnitKind) -> f32 {
    match kind {
        UnitKind::Acu => 16.0,
        UnitKind::Engineer => 4.2,
        UnitKind::T2Engineer => 5.4,
        UnitKind::MechMarine | UnitKind::Snoop => 5.2,
        UnitKind::Mongoose => 8.4,
        UnitKind::Striker | UnitKind::MobileAa => 3.8,
        UnitKind::Pillar => 5.8,
        UnitKind::Lobo => 4.6,
        UnitKind::AirScout | UnitKind::Interceptor => 3.0,
        UnitKind::Bomber => 4.0,
        UnitKind::Stinger => 5.2,
        UnitKind::AirTransport => 6.0,
        UnitKind::Frigate => 9.5,
        UnitKind::Destroyer => 15.0,
        UnitKind::Submarine => 4.5,
        UnitKind::MassExtractor => 11.0,
        UnitKind::T2MassExtractor => 15.8,
        UnitKind::PowerGenerator => 8.0,
        UnitKind::T2PowerGenerator => 16.8,
        UnitKind::HydroPlant => 12.0,
        UnitKind::MassStorage | UnitKind::EnergyStorage => 8.5,
        UnitKind::LandFactory | UnitKind::AirFactory | UnitKind::NavalFactory => 14.0,
        UnitKind::T2LandFactory | UnitKind::T2AirFactory | UnitKind::T2NavalFactory => 20.0,
        UnitKind::PointDefense | UnitKind::AaTurret | UnitKind::TorpedoLauncher => 10.0,
        UnitKind::T2PointDefense => 12.8,
        UnitKind::TacticalMissileDefense => 10.5,
        UnitKind::ShieldGenerator => 19.5,
        UnitKind::MobileShield => 7.2,
        UnitKind::TacticalMissileLauncher => 14.0,
        UnitKind::Radar => 22.0,
        UnitKind::Sonar => 12.0,
        UnitKind::Wall => 6.0,
        UnitKind::T3Engineer => 6.5,
        UnitKind::Titan => 11.5,
        UnitKind::Percival => 14.5,
        UnitKind::StrategicBomber => 6.0,
        UnitKind::Battleship => 21.0,
        UnitKind::T3MassExtractor => 20.5,
        UnitKind::T3PowerGenerator => 23.0,
        UnitKind::T3HeavyShield => 25.0,
        UnitKind::OmniSensor => 28.0,
        UnitKind::NukeSilo => 21.0,
        UnitKind::AntiNuke => 19.0,
        UnitKind::T3LandFactory | UnitKind::T3AirFactory | UnitKind::T3NavalFactory => 24.0,
        UnitKind::Fatboy => 20.5,
        UnitKind::T2AaFlak => 13.5,
        UnitKind::T3SamLauncher => 16.5,
        UnitKind::T2MobileFlak => 8.5,
        UnitKind::AirSuperiorityFighter => 4.2,
        UnitKind::T2Artillery => 16.0,
        UnitKind::T3HeavyArtillery => 26.0,
        UnitKind::T3PointDefense => 15.0,
        UnitKind::T2MassFabricator => 11.5,
        UnitKind::T3MassFabricator => 18.5,
        UnitKind::MobileMissileLauncher => 8.0,
        UnitKind::MobileHeavyArtillery => 11.0,
        UnitKind::HeavyGunship => 6.0,
        UnitKind::SpyPlane => 3.5,
        UnitKind::Cruiser => 14.5,
        UnitKind::Mavor => 38.0,
        UnitKind::QuantumGateway => 26.5,
        UnitKind::Sacu => 15.0,
        UnitKind::Atlantis => 16.5,
        UnitKind::NovaxCenter => 28.0,
        UnitKind::NovaxSatellite => 8.0,
        UnitKind::Monkeylord => 22.0,
        UnitKind::Megalith => 24.0,
        UnitKind::SoulRipper => 16.0,
        UnitKind::Scathis => 22.0,
        UnitKind::GalacticColossus => 36.0,
        UnitKind::Czar => 16.0,
        UnitKind::Tempest => 18.0,
        UnitKind::Paragon => 32.0,
        UnitKind::Ythotha => 34.0,
        UnitKind::Ahwassa => 12.0,
        UnitKind::YolonaOss => 34.0,
        UnitKind::Hovatham => 20.0,
        UnitKind::YthothaStorm => 24.0,
    }
}

pub fn setup_scene(
    mut commands: Commands,
    runner: Res<SimRunner>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut terrain_materials: ResMut<Assets<TerrainMaterial>>,
    mut water_materials: ResMut<Assets<WaterMaterial>>,
    mut unit_armor_materials: ResMut<Assets<UnitArmorMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut cam_q: Query<(Entity, &mut StrategicCamera)>,
) {
    let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;

    // Attach procedural HDR Sky/Ground IBL reflections to the Camera3d so metallic UEF steel gleams!
    let (ibl_diff, ibl_spec) = build_sky_ibl_cubemaps();
    let ibl_diff_h = images.add(ibl_diff);
    let ibl_spec_h = images.add(ibl_spec);

    if let Ok((cam_ent, mut cam)) = cam_q.get_single_mut() {
        commands.entity(cam_ent).insert(EnvironmentMapLight {
            diffuse_map: ibl_diff_h,
            specular_map: ibl_spec_h,
            intensity: 620.0,
            ..default()
        });
        if runner.is_battle_mode {
            cam.focus = Vec2::new(half, half);
            cam.distance = 1150.0;
            cam.target_distance = 1150.0;
        }
    }

    // 512x512 high-res procedural terrain albedo + live bilinear Fog-of-War + battle craters,
    // extended by our custom WGSL 4-layer seamlessly-tiled PBR detail splatting shader!
    let clean_albedo = build_terrain_base_albedo(&runner.world.terrain, runner.biome);
    let base_albedo = clean_albedo.clone();
    let mut fog_img = Image::new_fill(
        Extent3d {
            width: TERRAIN_TEX_SIZE as u32,
            height: TERRAIN_TEX_SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    fog_img.sampler = ImageSampler::linear();
    composite_terrain_with_fog(
        &base_albedo,
        &runner.world.intels[0],
        runner.fog_enabled,
        &mut fog_img.data,
    );
    let fog_handle = images.add(fog_img);
    let terrain_normal_handle = images.add(build_terrain_normal_map(&runner.world.terrain));
    let (splat_img, splat_data) = build_terrain_splat_map(&runner.world.terrain);
    let splat_handle = images.add(splat_img);
    let (grass_img, dirt_img, rock_img, concrete_img) = build_seamless_detail_textures();
    let grass_norm_handle = images.add(build_terrain_detail_normal_map(&grass_img, 1.95));
    let dirt_norm_handle = images.add(build_terrain_detail_normal_map(&dirt_img, 2.35));
    let rock_norm_handle = images.add(build_terrain_detail_normal_map(&rock_img, 3.25));
    let grass_handle = images.add(grass_img);
    let dirt_handle = images.add(dirt_img);
    let rock_handle = images.add(rock_img);
    let concrete_handle = images.add(concrete_img);
    let water_depth_handle = images.add(build_water_depth_map(&runner.world.terrain));

    let terrain_mat_handle = terrain_materials.add(ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(fog_handle.clone()),
            normal_map_texture: Some(terrain_normal_handle.clone()),
            perceptual_roughness: 0.88,
            metallic: 0.04,
            ..default()
        },
        extension: TerrainSplatExtension {
            splat_map: splat_handle.clone(),
            grass_detail: grass_handle,
            dirt_detail: dirt_handle,
            rock_detail: rock_handle,
            concrete_detail: concrete_handle,
            biome: TerrainBiomeParams::from_biome(runner.biome),
            grass_normal: grass_norm_handle,
            dirt_normal: dirt_norm_handle,
            rock_normal: rock_norm_handle,
        },
    });
    // Animated height-aware reflective water/lava/ice surface & atmospheric sky dome.
    let (sky_mat, water_mat_handle) = spawn_sky_and_horizon(
        &mut commands,
        &mut meshes,
        &mut materials,
        &mut water_materials,
        runner.biome,
        water_depth_handle.clone(),
    );
    // `NotShadowCaster` prevents self-shadow acne while STILL receiving crisp shadows from all units/trees!
    let terrain_mesh_handle = meshes.add(build_terrain_mesh(&runner.world.terrain));
    commands.insert_resource(FogOfWarTexture {
        handle: fog_handle,
        terrain_normal: terrain_normal_handle,
        splat_map: splat_handle,
        water_depth_map: water_depth_handle,
        terrain_material: terrain_mat_handle.clone(),
        water_material: water_mat_handle,
        terrain_mesh: terrain_mesh_handle.clone(),
        base_albedo,
        clean_albedo,
        splat_data,
        splat_dirty: false,
        last_splat_upload_secs: -10.0,
        stamped_aprons: HashSet::new(),
        craters_dirty: false,
        water_depth_dirty: false,
        last_tick: u64::MAX,
        last_fog_enabled: runner.fog_enabled,
        last_pov_team: runner.pov_team,
        last_tex_upload_secs: -10.0,
        last_mesh_deform_secs: -10.0,
        pending_mesh_craters: Vec::new(),
    });
    commands.spawn((
        Mesh3d(terrain_mesh_handle),
        MeshMaterial3d(terrain_mat_handle),
        Transform::IDENTITY,
        NotShadowCaster,
    ));

    commands.insert_resource(WeatherState {
        preset: LightingPreset::Noon,
        biome: runner.biome,
        dirty: runner.biome != BiomeTheme::Temperate,
        sky_mat,
        lightning_flash: 0.0,
        lightning_cooldown: 5.0,
        thunder_delay: 0.0,
        bolt_seed: 0.0,
        auto_cycle: false,
        cycle_phase: 0.0,
    });

    spawn_deposit_meshes(
        &mut commands,
        &mut meshes,
        &mut materials,
        &runner.world.terrain,
    );

    // Primary warm directional sun with crisp 4-cascade real-time shadows + clean shadow bias.
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.96, 0.90),
            illuminance: 24_000.0,
            shadows_enabled: true,
            shadow_depth_bias: 0.06,
            shadow_normal_bias: 1.4,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 4,
            minimum_distance: 2.0,
            first_cascade_far_bound: 220.0,
            maximum_distance: 2400.0,
            ..default()
        }
        .build(),
        Transform::from_xyz(half - 3400.0, 3800.0, half + 3000.0)
            .looking_at(Vec3::new(half, 0.0, half), Vec3::Y),
        PrimarySunLight,
    ));

    // Cool sky rim/fill light (no shadows) so metallic armor edges catch crisp blue highlights.
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.68, 0.84, 1.0),
            illuminance: 5_500.0,
            shadows_enabled: false,
            ..default()
        },
        Transform::from_xyz(half + 1800.0, 1500.0, half - 1800.0)
            .looking_at(Vec3::new(half, 0.0, half), Vec3::Y),
        RimFillLight,
    ));

    commands.insert_resource(AmbientLight {
        color: Color::srgb(0.78, 0.88, 1.0),
        brightness: 480.0,
    });

    // Build multi-part vertex-colored 3D UEF & Cybran Nation models, rotating turrets & articulated legs!
    let mut body_meshes = HashMap::new();
    let mut turret_meshes = HashMap::new();
    let mut leg_meshes = HashMap::new();
    for faction in Faction::ALL {
        for team in 0..MAX_PLAYERS as u8 {
            for &kind in &UnitKind::ALL_KINDS {
                if !kind.belongs_to_faction(faction) {
                    continue;
                }
                body_meshes.insert(
                    (faction, kind, team),
                    meshes.add(build_unit_mesh(kind, team, faction)),
                );
                if let Some(t_mesh) = build_turret_mesh(kind, team, faction) {
                    turret_meshes.insert((faction, kind, team), meshes.add(t_mesh));
                }
                if let Some(l_mesh) = build_mech_leg_mesh(kind, team, faction) {
                    leg_meshes.insert((faction, kind, team), meshes.add(l_mesh));
                }
            }
        }
    }

    // Repeating 256×256 per-faction PBR armor material sets (Albedo + Scharr Normal + glTF Metallic/Roughness)!
    let mat_units: [Handle<UnitArmorMaterial>; 4] = [
        Faction::Uef,
        Faction::Cybran,
        Faction::Aeon,
        Faction::Seraphim,
    ]
    .map(|fac| {
        let (albedo_img, normal_img, mr_img) = build_faction_armor_pbr_textures(fac);
        let albedo_h = images.add(albedo_img);
        let normal_h = images.add(normal_img);
        let mr_h = images.add(mr_img);
        unit_armor_materials.add(ExtendedMaterial {
            base: StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(albedo_h),
                normal_map_texture: Some(normal_h),
                metallic_roughness_texture: Some(mr_h),
                metallic: 1.0,
                perceptual_roughness: 1.0,
                ..default()
            },
            extension: UnitArmorExtension {
                params: UnitArmorParams::from_faction(fac),
            },
        })
    });

    let mesh_rock_h = meshes.add(build_rock_mesh());
    let mesh_tree_h = meshes.add(build_tree_mesh());
    let mat_tree_h = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        metallic: 0.06,
        perceptual_roughness: 0.88,
        ..default()
    });
    let mat_rock_h = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        metallic: 0.12,
        perceptual_roughness: 0.82,
        ..default()
    });
    apply_biome_prop_materials(runner.biome, &mut materials, &mat_tree_h, &mat_rock_h);

    // Scatter dense biome-matched forest groves & cliff boulders themed to the active biome!
    spawn_environment_scenery(
        &mut commands,
        &mut meshes,
        &runner.world.terrain,
        runner.biome,
        mesh_tree_h.clone(),
        mesh_rock_h.clone(),
        mat_tree_h.clone(),
        mat_rock_h.clone(),
    );

    let mat_ghost_queued = materials.add(StandardMaterial {
        base_color: Color::srgba(0.30, 0.90, 1.0, 0.38),
        emissive: LinearRgba::new(0.14, 0.65, 0.92, 1.0),
        alpha_mode: AlphaMode::Blend,
        metallic: 0.18,
        perceptual_roughness: 0.42,
        ..default()
    });
    let mat_ghost_valid = materials.add(StandardMaterial {
        base_color: Color::srgba(0.24, 1.0, 0.56, 0.44),
        emissive: LinearRgba::new(0.10, 0.72, 0.36, 1.0),
        alpha_mode: AlphaMode::Blend,
        metallic: 0.18,
        perceptual_roughness: 0.42,
        ..default()
    });
    let mat_ghost_invalid = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 0.28, 0.24, 0.46),
        emissive: LinearRgba::new(0.78, 0.14, 0.12, 1.0),
        alpha_mode: AlphaMode::Blend,
        metallic: 0.18,
        perceptual_roughness: 0.42,
        ..default()
    });

    let mesh_shield_dome = meshes.add(Sphere::new(1.0).mesh().ico(4).unwrap());

    let cache = UnitAssetCache {
        unit_index: HashMap::new(),
        unit_kind_index: HashMap::new(),
        turret_index: HashMap::new(),
        leg_index: HashMap::new(),
        icon_index: HashMap::new(),
        shield_dome_index: HashMap::new(),
        shadow_index: HashMap::new(),
        beam_core_index: HashMap::new(),
        beam_halo_index: HashMap::new(),
        shield_last_hp: HashMap::new(),
        shield_hit_pulse: HashMap::new(),
        turret_recoil: HashMap::new(),
        prop_index: HashMap::new(),
        proj_index: HashMap::new(),
        body_meshes,
        turret_meshes,
        leg_meshes,
        mat_units,
        mat_ghost_queued,
        mat_ghost_valid,
        mat_ghost_invalid,
        mesh_shield_dome,
        mat_shield_dome: HashMap::new(),
        mat_tree: mat_tree_h,
        mat_rock: mat_rock_h,
        mesh_rock: mesh_rock_h,
        mesh_tree: mesh_tree_h,
        mesh_wreck: meshes.add(build_wreck_mesh()),
    };
    commands.insert_resource(cache);

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(10.0),
                left: Val::Px(12.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.86)),
            BorderColor(Color::srgba(0.28, 0.78, 1.0, 0.50)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Initializing..."),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(Color::srgb(0.88, 0.95, 1.0)),
                HudText,
            ));
        });

    // Pooled floating 2D screen-projected `+Mass` / `+Energy` reclaim callouts (zero spawn/despawn churn!).
    for idx in 0..MAX_RECLAIM_POPUPS {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(-200.0),
                top: Val::Px(-200.0),
                ..default()
            },
            Text::new(""),
            TextFont {
                font_size: 13.0,
                ..default()
            },
            TextColor(Color::srgba(0.32, 1.0, 0.56, 0.0)),
            Visibility::Hidden,
            ReclaimPopupLabel(idx),
        ));
    }
}

pub fn handle_sim_input(
    keys: Res<ButtonInput<KeyCode>>,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    audio: Res<AudioEngine>,
) {
    if lobby.in_lobby || pause.open {
        return;
    }
    if keys.just_pressed(KeyCode::Space) {
        runner.paused = !runner.paused;
    }
    if keys.just_pressed(KeyCode::KeyM) {
        audio.toggle_mute();
    }
    if keys.just_pressed(KeyCode::F7) {
        audio.toggle_music_mute();
    }
    let max_speed = if runner.is_replay_mode() { 16.0 } else { 8.0 };
    if keys.just_pressed(KeyCode::Equal) || keys.just_pressed(KeyCode::NumpadAdd) {
        runner.speed_mult = (runner.speed_mult * 2.0).min(max_speed);
    }
    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
        runner.speed_mult = (runner.speed_mult * 0.5).max(0.25);
    }
    if keys.just_pressed(KeyCode::F2) {
        runner.fog_enabled = !runner.fog_enabled;
    }
    if keys.just_pressed(KeyCode::F3) {
        runner.show_all_intel_rings = !runner.show_all_intel_rings;
    }
    if keys.just_pressed(KeyCode::F5) {
        match runner.save_archive_replay() {
            Ok(msg) => runner.replay_saved_msg = Some(msg),
            Err(e) => runner.replay_saved_msg = Some(format!("Replay save error: {}", e)),
        }
    }
    if keys.just_pressed(KeyCode::F9) {
        match runner.save_archive_quicksave() {
            Ok(msg) => runner.replay_saved_msg = Some(msg),
            Err(e) => runner.replay_saved_msg = Some(format!("QuickSave error: {}", e)),
        }
    }
    if runner.world.winner.is_some() && keys.just_pressed(KeyCode::Enter) {
        runner.restart();
        sel.selected.clear();
    }
    if keys.just_pressed(KeyCode::F1) {
        println!(
            "[Sim] tick={} units={} proj={} props={} checksum=0x{:016x} last_tick={:.3}ms",
            runner.world.tick,
            runner.world.unit_count(),
            runner.world.projectiles.len(),
            runner.world.props.len(),
            runner.world.state_checksum(),
            runner.last_tick_ms
        );
    }
}

pub fn step_simulation(
    mut commands: Commands,
    time: Res<Time>,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    mut runner: ResMut<SimRunner>,
    mut minimap: ResMut<MinimapState>,
    mut fog_tex: ResMut<FogOfWarTexture>,
    mut meshes: ResMut<Assets<Mesh>>,
    vfx: Res<VfxAssets>,
    mut audio: ResMut<AudioEngine>,
    mut cam_q: Query<&mut StrategicCamera>,
    flash_q: Query<&ExplosionFlash>,
    light_q: Query<&ExplosionLight>,
    sway_tree_q: Query<(Entity, &Transform), With<WindSwayTree>>,
) {
    if lobby.in_lobby || pause.open {
        return;
    }
    let dt = time.delta_secs();
    runner.nuke_alert_timer = (runner.nuke_alert_timer - dt).max(0.0);
    runner.active_explosions.retain_mut(|ex| {
        ex.age += dt;
        ex.age < ex.lifetime
    });
    runner.active_ripples.retain_mut(|rp| {
        rp.age += dt;
        rp.age < rp.lifetime
    });
    runner.active_reclaim_popups.retain_mut(|pop| {
        pop.age += dt;
        pop.pos.y += dt * 11.5;
        pop.age < pop.lifetime
    });

    if runner.paused {
        return;
    }

    let step_dt = 1.0 / SIM_HZ as f32;
    let max_accum = if runner.is_replay_mode() {
        step_dt * 8.0
    } else {
        step_dt * 4.0
    };
    runner.accumulator = (runner.accumulator + dt * runner.speed_mult).min(max_accum);

    let frame_sim_start = Instant::now();
    let mut stepped = false;
    while runner.accumulator >= step_dt {
        // After executing at least 1 tick this frame, stop burning extra catch-up ticks if we've
        // already spent 12 ms so camera & UI stay silky-smooth at 60 FPS even at 8.00x–16.00x speed!
        if stepped && frame_sim_start.elapsed().as_secs_f32() >= 0.012 {
            break;
        }
        let t0 = Instant::now();
        let SimRunner {
            ref mut world,
            ref mut ais,
            ref mut replay,
            ref mut replay_playback,
            ref mut paused,
            ..
        } = *runner;
        if let Some(ref mut pb) = replay_playback {
            if world.tick >= pb.log.final_tick {
                *paused = true;
                runner.accumulator = 0.0;
                runner.replay_saved_msg = Some("Replay complete - press [Esc] or [Enter] to restart.".into());
                break;
            }
            let tick_now = world.tick;
            while pb.cursor < pb.log.entries.len() && pb.log.entries[pb.cursor].tick <= tick_now {
                world.enqueue_command(pb.log.entries[pb.cursor].command.clone());
                pb.cursor += 1;
            }
            world.step();
        } else {
            for ai in ais.iter_mut() {
                let tick_before = world.tick;
                for cmd in ai.think(world) {
                    replay.record(tick_before, cmd.clone());
                    world.enqueue_command(cmd);
                }
            }
            world.step();
            replay.final_tick = world.tick;
        }
        runner.last_tick_ms = t0.elapsed().as_secs_f32() * 1000.0;
        runner.accumulator -= step_dt;
        stepped = true;
    }

    if stepped {
        let (cam_focus, cam_dist) = cam_q
            .get_single()
            .map(|c| (c.focus, c.distance))
            .unwrap_or((Vec2::splat(DEFAULT_MAP_SIZE_M as f32 * 0.5), 1000.0));
        // Scale VFX particle & PointLight budgets cleanly across Performance / High / Ultra!
        let (flash_offset, light_offset) = match lobby.graphics_quality {
            GraphicsQuality::Performance => (140, 5),
            GraphicsQuality::High | GraphicsQuality::Ultra => (0, 0),
        };
        let mut active_flashes = flash_q.iter().count() + flash_offset;
        let mut active_lights = light_q.iter().count() + light_offset;
        let vfx_mult: usize = if lobby.graphics_quality == GraphicsQuality::Ultra {
            2
        } else {
            1
        };
        let fog_on = runner.fog_enabled;
        let is_spectator = runner.spectator;
        let is_replay = runner.is_replay_mode();
        let pov_team = runner.pov_team;
        let viewer = runner.viewer_team();
        let viewer_usize = viewer as usize;

        let SimRunner {
            ref mut world,
            ref mut snapshot,
            ref mut projectiles,
            ref mut raw_explosions,
            ref mut raw_fire_events,
            ref mut raw_build_completes,
            ref mut raw_nuke_alerts,
            ref mut raw_tactical_alerts,
            ref mut raw_reclaim_popups,
            ref mut nuke_alert_timer,
            ref mut active_explosions,
            ref mut active_ripples,
            ref mut active_reclaim_popups,
            ref mut recoil_triggers,
            ..
        } = *runner;
        world.fill_render_snapshot_for_team(viewer, snapshot);
        world.fill_projectile_snapshot(projectiles);

        raw_explosions.clear();
        world.drain_explosions(raw_explosions);
        raw_fire_events.clear();
        world.drain_fire_events(raw_fire_events);
        raw_build_completes.clear();
        world.drain_build_completes(raw_build_completes);
        raw_nuke_alerts.clear();
        world.drain_nuke_launch_alerts(raw_nuke_alerts);
        raw_tactical_alerts.clear();
        world.drain_tactical_alerts(raw_tactical_alerts);
        raw_reclaim_popups.clear();
        world.drain_reclaim_popups(raw_reclaim_popups);

        for rp in raw_reclaim_popups.drain(..) {
            let show_rp = if is_spectator || is_replay {
                pov_team.map_or(true, |t| rp.team == t)
            } else {
                rp.team == 0
            };
            if !show_rp {
                continue;
            }
            if active_reclaim_popups.len() >= MAX_RECLAIM_POPUPS {
                active_reclaim_popups.remove(0);
            }
            active_reclaim_popups.push(ActiveReclaimPopup {
                pos: Vec3::from_array(rp.pos),
                mass: rp.mass,
                energy: rp.energy,
                age: 0.0,
                lifetime: 1.35,
            });
        }

        let now_secs = time.elapsed_secs();
        if !raw_nuke_alerts.is_empty() {
            *nuke_alert_timer = 9.0;
            raw_nuke_alerts.clear();
        }

        // Dispatch high-priority Tactical Alerts -> Flashing Minimap Pings + Signature Sirens!
        for al in raw_tactical_alerts.drain(..) {
            let xz = Vec2::new(al.pos[0], al.pos[2]);
            let pos3 = Vec3::from_array(al.pos);
            match al.kind {
                TacticalAlertKind::NukeLaunch => {
                    *nuke_alert_timer = 9.5;
                    audio.play_ui(SfxKind::NukeLaunchSiren, 0.88);
                    minimap.push_ping(
                        xz,
                        [255, 52, 48],
                        "[!] STRATEGIC NUKE LAUNCH DETECTED!".into(),
                        11.0,
                        true,
                    );
                }
                TacticalAlertKind::NukeIntercepted => {
                    audio.play_spatial(SfxKind::SmdIntercept, pos3, cam_focus, cam_dist, 0.90);
                    let visible = !fog_on
                        || world.are_allies(viewer, al.team)
                        || world.intels[viewer_usize]
                            .classify_pos(Vec2Fx::from_f32(al.pos[0], al.pos[2]))
                            != IntelState::Hidden;
                    if visible {
                        minimap.push_ping(
                            xz,
                            [64, 232, 255],
                            "SMD INTERCEPTED INCOMING NUKE!".into(),
                            6.5,
                            false,
                        );
                    }
                }
                TacticalAlertKind::ExperimentalBuilt => {
                    let visible = !fog_on
                        || world.are_allies(viewer, al.team)
                        || world.intels[viewer_usize]
                            .classify_pos(Vec2Fx::from_f32(al.pos[0], al.pos[2]))
                            != IntelState::Hidden;
                    if visible {
                        let fac = world.factions[al.team as usize];
                        let unit_name = al.unit_kind.blueprint_for(fac).name;
                        let is_friendly = !is_spectator && world.are_allies(viewer, al.team);
                        if is_friendly || is_spectator {
                            audio.play_ui(SfxKind::AlertExperimental, 0.72);
                        } else {
                            audio.play_spatial(
                                SfxKind::AlertExperimental,
                                pos3,
                                cam_focus,
                                cam_dist,
                                0.82,
                            );
                        }
                        let prefix = if is_friendly {
                            "T4 ONLINE"
                        } else if is_spectator {
                            "T4 DEPLOYED"
                        } else {
                            "[!] ENEMY T4"
                        };
                        minimap.push_ping(
                            xz,
                            [255, 206, 62],
                            format!("{}: {} [{}]", prefix, unit_name, fac.short_tag()),
                            8.0,
                            true,
                        );
                    }
                }
                TacticalAlertKind::AcuUnderAttack => {
                    if !is_spectator && al.team == 0 && now_secs - minimap.last_acu_ping_secs >= 6.0
                    {
                        minimap.last_acu_ping_secs = now_secs;
                        audio.play_ui(SfxKind::AlertAttack, 0.85);
                        minimap.push_ping(
                            xz,
                            [255, 64, 58],
                            "[!] COMMANDER UNDER ATTACK!".into(),
                            6.5,
                            true,
                        );
                    }
                }
                TacticalAlertKind::BaseUnderAttack => {
                    if !is_spectator
                        && al.team == 0
                        && now_secs - minimap.last_attack_ping_secs >= 8.0
                    {
                        minimap.last_attack_ping_secs = now_secs;
                        audio.play_ui(SfxKind::AlertAttack, 0.56);
                        minimap.push_ping(
                            xz,
                            [255, 168, 52],
                            "[!] BASE UNDER ATTACK!".into(),
                            5.5,
                            false,
                        );
                    }
                }
                TacticalAlertKind::SurvivalWave => {
                    let wave = al.team as u32;
                    let title = SurvivalState::wave_title(wave);
                    audio.play_ui(SfxKind::WaveHorn, 0.92);
                    minimap.push_ping(
                        xz,
                        [255, 138, 48],
                        format!("[WAVE {}/{}] {}", wave, world.survival.max_waves, title),
                        9.0,
                        wave >= 10,
                    );
                }
            }
        }

        // Signature continuous Experimental Beam SFX (Monkeylord Microwave, Colossus/CZAR Phason, Ythotha Lightning)!
        for u in snapshot.iter() {
            let Some((_, bkind)) = u.beam else {
                continue;
            };
            let sfx = match bkind {
                BeamKind::MicrowaveLaser => SfxKind::BeamMicrowave,
                BeamKind::PhasonLaser => SfxKind::BeamPhason,
                BeamKind::LightningStorm => SfxKind::LightningCrackle,
                _ => continue,
            };
            let is_ally = world.are_allies(viewer, u.team);
            if fog_on && !is_ally && u.intel == IntelState::Hidden {
                continue;
            }
            audio.play_spatial(sfx, Vec3::from_array(u.pos), cam_focus, cam_dist, 0.58);
        }

        // Emit muzzle flashes, turret recoil kicks + signature spatial weapon firing SFX.
        for fe in raw_fire_events.drain(..) {
            recoil_triggers.push(fe.shooter);
            let visible = !fog_on
                || world.intels[viewer_usize].classify_pos(Vec2Fx::from_f32(fe.pos[0], fe.pos[2]))
                    != IntelState::Hidden;
            if !visible {
                continue;
            }
            let pos = Vec3::from_array(fe.pos);
            let flash_r = match fe.kind {
                ProjectileKind::StrategicNuke => 14.0,
                ProjectileKind::Missile => 5.4,
                ProjectileKind::AcuBlast => 4.2,
                ProjectileKind::Artillery | ProjectileKind::Bomb => {
                    if matches!(fe.shooter_kind, UnitKind::Mavor | UnitKind::Scathis) {
                        9.5
                    } else {
                        3.6
                    }
                }
                ProjectileKind::Shell | ProjectileKind::Flak | ProjectileKind::Torpedo => 2.6,
                ProjectileKind::Plasma
                | ProjectileKind::CybranLaser
                | ProjectileKind::AeonPlasma
                | ProjectileKind::SeraphimPlasma => 2.4,
            };
            if cam_dist < StrategicCamera::ICON_LOD_DISTANCE {
                spawn_3d_flash(
                    &mut commands,
                    &vfx,
                    &mut active_flashes,
                    &mut active_lights,
                    pos,
                    flash_r,
                    fe.kind,
                    false,
                    true,
                );
            }
            let (sfx, gain) = if matches!(fe.shooter_kind, UnitKind::Mavor | UnitKind::Scathis) {
                (SfxKind::MavorBoom, 0.96)
            } else if fe.shooter_kind == UnitKind::AntiNuke {
                (SfxKind::SmdIntercept, 0.85)
            } else {
                match fe.kind {
                    ProjectileKind::CybranLaser => (SfxKind::CybranPulse, 0.26),
                    ProjectileKind::AeonPlasma => (SfxKind::AeonPulse, 0.25),
                    ProjectileKind::SeraphimPlasma => (SfxKind::SeraphimBolter, 0.26),
                    ProjectileKind::Plasma => match fe.shooter_faction {
                        Faction::Cybran => (SfxKind::CybranPulse, 0.25),
                        Faction::Aeon => (SfxKind::AeonPulse, 0.24),
                        Faction::Seraphim => (SfxKind::SeraphimBolter, 0.25),
                        Faction::Uef => (SfxKind::Plasma, 0.24),
                    },
                    ProjectileKind::Flak => (SfxKind::FlakPop, 0.44),
                    ProjectileKind::Shell | ProjectileKind::Torpedo => match fe.shooter_faction {
                        Faction::Cybran => (SfxKind::CybranHeavyLaser, 0.34),
                        Faction::Aeon => (SfxKind::AeonOblivion, 0.34),
                        Faction::Seraphim => (SfxKind::SeraphimHeavy, 0.34),
                        Faction::Uef => (SfxKind::Shell, 0.32),
                    },
                    ProjectileKind::Artillery | ProjectileKind::Bomb => match fe.shooter_faction {
                        Faction::Cybran => (SfxKind::CybranArtillery, 0.50),
                        Faction::Aeon => (SfxKind::AeonArtillery, 0.50),
                        Faction::Seraphim => (SfxKind::SeraphimArtillery, 0.52),
                        Faction::Uef => (SfxKind::Artillery, 0.50),
                    },
                    ProjectileKind::Missile => (SfxKind::MissileWhoosh, 0.58),
                    ProjectileKind::StrategicNuke => (SfxKind::MissileWhoosh, 0.86),
                    ProjectileKind::AcuBlast => match fe.shooter_faction {
                        Faction::Cybran => (SfxKind::CybranHeavyLaser, 0.52),
                        Faction::Aeon => (SfxKind::AeonOblivion, 0.52),
                        Faction::Seraphim => (SfxKind::SeraphimHeavy, 0.54),
                        Faction::Uef => (SfxKind::AcuBlast, 0.50),
                    },
                }
            };
            audio.play_spatial(sfx, pos, cam_focus, cam_dist, gain);
        }

        // Emit 3D glowing fireballs, batched 3D crater deformation, camera shake, water geysers & spatial SFX.
        let mut nuke_crater_now = false;
        for ev in raw_explosions.drain(..) {
            let is_strat_nuke = ev.kind == ProjectileKind::StrategicNuke;
            // Stamp persistent charred scorch marks on the 512x512 terrain map!
            if ev.radius >= 7.5 || ev.is_acu_nuke {
                let crater_r = if is_strat_nuke {
                    ev.radius * 1.20
                } else if ev.is_acu_nuke {
                    ev.radius * 1.15
                } else {
                    ev.radius * 0.9
                };
                stamp_scorch_crater(&mut fog_tex.base_albedo, ev.pos[0], ev.pos[2], crater_r);
                fog_tex.craters_dirty = true;
            }
            // Queue 3D terrain vertex craters so we batch them into ONE GPU mesh upload at most
            // every 2.0 s (avoiding 60 Hz 10 MB GPU vertex-buffer reallocations on integrated GPUs!).
            if (ev.radius >= 11.0 && fog_tex.pending_mesh_craters.len() < 16) || ev.is_acu_nuke {
                let (deform_r, deform_d) = if is_strat_nuke {
                    nuke_crater_now = true;
                    // Thermonuclear ground-zero caldera: blasts a 260m-wide, 28m-deep permanent crater!
                    (260.0, 28.0)
                } else if ev.is_acu_nuke {
                    nuke_crater_now = true;
                    (88.0, 8.2)
                } else {
                    ((ev.radius * 1.6).clamp(24.0, 44.0), (ev.radius * 0.14).clamp(1.6, 3.2))
                };
                fog_tex
                    .pending_mesh_craters
                    .push((ev.pos[0], ev.pos[2], deform_r, deform_d));
            }

            let visible = ev.is_acu_nuke
                || is_strat_nuke
                || !fog_on
                || world.intels[viewer_usize].classify_pos(Vec2Fx::from_f32(ev.pos[0], ev.pos[2]))
                    != IntelState::Hidden;
            if !visible {
                continue;
            }
            let pos = Vec3::from_array(ev.pos);
            // Distance-attenuated explosion rumble — subtle on regular hits, seismic on Strategic Nukes!
            if is_strat_nuke || ev.is_acu_nuke || ev.radius >= 12.0 {
                if let Ok(mut cam) = cam_q.get_single_mut() {
                    let shake = if is_strat_nuke {
                        1.65
                    } else if ev.is_acu_nuke {
                        0.55
                    } else {
                        0.10
                    };
                    cam.add_shake(pos, shake);
                }
            }
            // Water geyser spray + expanding ripples when shells or torpedoes detonate on the ocean!
            if pos.y <= WATER_LEVEL_M + 1.5 || ev.kind == ProjectileKind::Torpedo {
                let splash_s = if is_strat_nuke {
                    32.0
                } else if ev.is_acu_nuke {
                    16.0
                } else if ev.kind == ProjectileKind::Torpedo {
                    6.2
                } else {
                    (ev.radius * 0.34).clamp(2.8, 7.8)
                };
                spawn_water_splash(
                    &mut commands,
                    &vfx,
                    &mut active_flashes,
                    Vec3::new(pos.x, WATER_LEVEL_M, pos.z),
                    splash_s,
                );
                if active_ripples.len() < 96 {
                    active_ripples.push(ActiveWaterRipple {
                        pos_xz: Vec2::new(pos.x, pos.z),
                        max_radius: if is_strat_nuke {
                            520.0
                        } else {
                            (ev.radius * 2.4).clamp(18.0, 92.0)
                        },
                        age: 0.0,
                        lifetime: if is_strat_nuke { 5.2 } else { 1.45 },
                    });
                }
            }
            if is_strat_nuke {
                spawn_strategic_nuke_detonation(&mut commands, &vfx, pos, ev.radius);
                // Strategic nuclear thunder is heard map-wide!
                audio.play_ui(SfxKind::StrategicNukeBlast, 1.0);
            }
            // Flatten & clear foreground swaying trees caught inside nuclear / heavy blast radii!
            if is_strat_nuke || ev.is_acu_nuke || ev.radius >= 24.0 {
                let clear_r_sq = (ev.radius * 0.92).powi(2);
                for (t_ent, t_tf) in sway_tree_q.iter() {
                    let dx = t_tf.translation.x - pos.x;
                    let dz = t_tf.translation.z - pos.z;
                    if dx * dx + dz * dz <= clear_r_sq {
                        commands.entity(t_ent).despawn_recursive();
                    }
                }
            }
            if !is_strat_nuke {
                spawn_3d_flash(
                    &mut commands,
                    &vfx,
                    &mut active_flashes,
                    &mut active_lights,
                    pos,
                    ev.radius,
                    ev.kind,
                    ev.is_acu_nuke,
                    false,
                );
                let (sfx, gain) = if ev.is_acu_nuke {
                    (SfxKind::AcuNuke, 1.0)
                } else if ev.radius >= 12.0 {
                    (SfxKind::ExplosionBig, 0.58)
                } else {
                    (SfxKind::ExplosionSmall, 0.32)
                };
                audio.play_spatial(sfx, pos, cam_focus, cam_dist, gain);
            }
            // Spawn real 3D volumetric expanding shockwave ring meshes & tumbling armor debris chunks!
            if ev.kind != ProjectileKind::Flak
                && cam_dist < StrategicCamera::ICON_LOD_DISTANCE * 1.35
                && (is_strat_nuke || ev.is_acu_nuke || ev.radius >= 5.5)
            {
                spawn_3d_shockwave_ring(
                    &mut commands,
                    &vfx,
                    pos,
                    ev.radius,
                    ev.kind,
                    ev.is_acu_nuke,
                );
                if is_strat_nuke || ev.is_acu_nuke || ev.radius >= 9.0 {
                    let debris_n = if is_strat_nuke {
                        14
                    } else if ev.is_acu_nuke {
                        10
                    } else if vfx_mult >= 2 {
                        4
                    } else {
                        2
                    };
                    spawn_debris_chunks(&mut commands, &vfx, pos, ev.radius, debris_n);
                }
            }

            if active_explosions.len() < 300 || ev.is_acu_nuke || is_strat_nuke {
                active_explosions.push(ActiveExplosion {
                    pos,
                    max_radius: ev.radius,
                    kind: ev.kind,
                    is_acu_nuke: ev.is_acu_nuke,
                    age: 0.0,
                    lifetime: if is_strat_nuke {
                        8.5
                    } else if ev.is_acu_nuke {
                        2.2
                    } else {
                        0.35
                    },
                });
            }
        }

        // Flush batched 3D terrain craters at most once every 2.0 s (or immediately on ACU nuke)
        // so Bevy/wgpu does not churn multi-MB terrain vertex buffers every frame on 8x battles!
        let now_secs = time.elapsed_secs();
        if !fog_tex.pending_mesh_craters.is_empty()
            && (nuke_crater_now || now_secs - fog_tex.last_mesh_deform_secs >= 2.0)
        {
            if let Some(t_mesh) = meshes.get_mut(&fog_tex.terrain_mesh) {
                for (wx, wz, r, d) in fog_tex.pending_mesh_craters.drain(..) {
                    deform_terrain_crater(t_mesh, &world.terrain, wx, wz, r, d);
                }
                fog_tex.last_mesh_deform_secs = now_secs;
            }
            if nuke_crater_now {
                fog_tex.water_depth_dirty = true;
            }
        }

        // Emit lingering pale smoke wisps trailing behind arcing Lobo artillery shells!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 2 == 0 {
            let mut trails = 0usize;
            for p in projectiles.iter() {
                if trails >= 6 {
                    break;
                }
                if matches!(p.kind, ProjectileKind::Missile | ProjectileKind::StrategicNuke) {
                    let visible = !fog_on
                        || p.team == viewer
                        || p.kind == ProjectileKind::StrategicNuke
                        || world.intels[viewer_usize].classify_pos(Vec2Fx::from_f32(p.pos[0], p.pos[2]))
                            != IntelState::Hidden;
                    if visible {
                        spawn_missile_trail_puff(
                            &mut commands,
                            &vfx,
                            &mut active_flashes,
                            Vec3::from_array(p.pos),
                            p.kind == ProjectileKind::StrategicNuke,
                        );
                        trails += 1;
                    }
                } else if p.kind == ProjectileKind::Artillery {
                    let visible = !fog_on
                        || p.team == viewer
                        || world.intels[viewer_usize].classify_pos(Vec2Fx::from_f32(p.pos[0], p.pos[2]))
                            != IntelState::Hidden;
                    if visible {
                        spawn_artillery_smoke_wisp(
                            &mut commands,
                            &vfx,
                            &mut active_flashes,
                            Vec3::from_array(p.pos),
                        );
                        trails += 1;
                    }
                } else if p.kind == ProjectileKind::Torpedo {
                    let visible = !fog_on
                        || world.are_allies(viewer, p.team)
                        || world.intels[viewer_usize].classify_unit(
                            Vec2Fx::from_f32(p.pos[0], p.pos[2]),
                            UnitKind::Submarine,
                        ) != IntelState::Hidden;
                    if visible {
                        spawn_water_splash(
                            &mut commands,
                            &vfx,
                            &mut active_flashes,
                            Vec3::new(p.pos[0], WATER_LEVEL_M, p.pos[2]),
                            1.55,
                        );
                        trails += 1;
                    }
                }
            }
        }

        // Emit subtle nanolathe weld/reclaim spark bursts at active build & reclaim beam contact points!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 4 == 0 {
            let mut nano_sparks = 0usize;
            for u in snapshot.iter() {
                if nano_sparks >= 6 * vfx_mult {
                    break;
                }
                if let Some((target_pos, bkind)) = u.beam {
                    if matches!(bkind, BeamKind::Build | BeamKind::Reclaim | BeamKind::Repair)
                        && (!fog_on || world.are_allies(viewer, u.team) || u.intel == IntelState::Visible)
                    {
                        let d_cam = Vec2::new(target_pos[0] - cam_focus.x, target_pos[2] - cam_focus.y).length();
                        if d_cam < 950.0 {
                            spawn_nano_spark_puff(
                                &mut commands,
                                &vfx,
                                &mut active_flashes,
                                Vec3::from_array(target_pos),
                                bkind == BeamKind::Reclaim,
                            );
                            nano_sparks += 1;
                        }
                    }
                }
            }
        }

        // Emit crisp pale jet contrails & faction-colored afterburners behind flying aircraft!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 2 == 0 {
            let mut contrails = 0usize;
            for u in snapshot.iter() {
                if contrails >= 10 * vfx_mult {
                    break;
                }
                if u.kind.is_air() && (!fog_on || world.are_allies(viewer, u.team) || u.intel == IntelState::Visible) {
                    let d_cam = Vec2::new(u.pos[0] - cam_focus.x, u.pos[2] - cam_focus.y).length();
                    if d_cam < 1350.0 {
                        let tail = Vec3::new(
                            u.pos[0] - u.facing[0] * 4.5,
                            u.pos[1],
                            u.pos[2] - u.facing[1] * 4.5,
                        );
                        spawn_artillery_smoke_wisp(&mut commands, &vfx, &mut active_flashes, tail);
                        if d_cam < 950.0 {
                            spawn_jet_afterburner_puff(
                                &mut commands,
                                &vfx,
                                &mut active_flashes,
                                tail,
                                u.faction,
                            );
                        }
                        contrails += 1;
                    }
                }
            }
        }

        // Emit crisp twin-flank white-water bow wakes behind moving naval warships!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 3 == 0 {
            let mut wakes = 0usize;
            for u in snapshot.iter() {
                if wakes >= 8 * vfx_mult {
                    break;
                }
                if u.kind.is_naval() && u.kind != UnitKind::Submarine {
                    let moved_sq = (u.pos[0] - u.prev_pos[0]).powi(2) + (u.pos[2] - u.prev_pos[2]).powi(2);
                    if moved_sq > 0.20
                        && (!fog_on || world.are_allies(viewer, u.team) || u.intel == IntelState::Visible)
                    {
                        let d_cam = Vec2::new(u.pos[0] - cam_focus.x, u.pos[2] - cam_focus.y).length();
                        if d_cam < 1250.0 {
                            let facing = Vec2::new(u.facing[0], u.facing[1]);
                            let bow = Vec3::new(
                                u.pos[0] + facing.x * (u.radius * 0.65),
                                WATER_LEVEL_M,
                                u.pos[2] + facing.y * (u.radius * 0.65),
                            );
                            spawn_naval_bow_wake(
                                &mut commands,
                                &vfx,
                                &mut active_flashes,
                                bow,
                                facing,
                                (u.radius * 0.42).clamp(3.0, 12.0),
                            );
                            if active_ripples.len() < 96 {
                                active_ripples.push(ActiveWaterRipple {
                                    pos_xz: Vec2::new(bow.x, bow.z),
                                    max_radius: (u.radius * 2.2).clamp(14.0, 42.0),
                                    age: 0.0,
                                    lifetime: 1.45,
                                });
                            }
                            wakes += 1;
                        }
                    }
                }
            }
        }

        // Emit rising dark smoke plumes & glowing embers from heavily damaged T4 Experimentals, ACUs & Battleships (<55% HP)!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 4 == 0 {
            let mut dmg_smoke = 0usize;
            for u in snapshot.iter() {
                if dmg_smoke >= 6 * vfx_mult {
                    break;
                }
                let is_heavy = u.kind.is_experimental()
                    || matches!(u.kind, UnitKind::Acu | UnitKind::Sacu | UnitKind::Battleship | UnitKind::Cruiser);
                if is_heavy
                    && u.build_progress >= 0.999
                    && u.max_hp > 1.0
                    && u.hp / u.max_hp < 0.55
                    && (!fog_on || world.are_allies(viewer, u.team) || u.intel == IntelState::Visible)
                {
                    let d_cam = Vec2::new(u.pos[0] - cam_focus.x, u.pos[2] - cam_focus.y).length();
                    if d_cam < 1300.0 {
                        let s = if u.kind.is_experimental() { 5.4 } else { 3.4 };
                        let p = Vec3::new(
                            u.pos[0],
                            u.pos[1] + unit_mesh_height(u.kind) * 0.55,
                            u.pos[2],
                        );
                        spawn_damaged_unit_smoke(&mut commands, &vfx, &mut active_flashes, p, s);
                        dmg_smoke += 1;
                    }
                }
            }
        }

        // Kick up tan tread dust on land OR white water spray + ripples when wading through flank lakes!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 3 == 0 {
            let mut dust_spawned = 0usize;
            for u in snapshot.iter() {
                if dust_spawned >= 8 {
                    break;
                }
                if !u.kind.blueprint().is_structure {
                    let moved_sq = (u.pos[0] - u.prev_pos[0]).powi(2) + (u.pos[2] - u.prev_pos[2]).powi(2);
                    if moved_sq > 0.65 && ((u.id as u64 + world.tick) % 5 == 0) {
                        let d_cam = Vec2::new(u.pos[0] - cam_focus.x, u.pos[2] - cam_focus.y).length();
                        if d_cam < 820.0 && (!fog_on || u.team == 0 || u.intel == IntelState::Visible) {
                            if u.pos[1] <= WATER_LEVEL_M + 0.35 {
                                spawn_water_splash(
                                    &mut commands,
                                    &vfx,
                                    &mut active_flashes,
                                    Vec3::new(u.pos[0], WATER_LEVEL_M, u.pos[2]),
                                    2.2,
                                );
                                if active_ripples.len() < 96 {
                                    active_ripples.push(ActiveWaterRipple {
                                        pos_xz: Vec2::new(u.pos[0], u.pos[2]),
                                        max_radius: (u.radius * 2.4).clamp(11.0, 26.0),
                                        age: 0.0,
                                        lifetime: 1.05,
                                    });
                                }
                                dust_spawned += 1;
                            } else if matches!(
                                u.kind,
                                UnitKind::Striker
                                    | UnitKind::Pillar
                                    | UnitKind::Percival
                                    | UnitKind::MobileShield
                                    | UnitKind::MobileAa
                                    | UnitKind::MobileMissileLauncher
                                    | UnitKind::MobileHeavyArtillery
                                    | UnitKind::Fatboy
                                    | UnitKind::Scathis
                                    | UnitKind::Hovatham
                                    | UnitKind::Lobo
                                    | UnitKind::Snoop
                                    | UnitKind::Engineer
                                    | UnitKind::T2Engineer
                                    | UnitKind::T3Engineer
                            ) {
                                let rear = Vec3::new(
                                    u.pos[0] - u.facing[0] * 3.5,
                                    u.pos[1],
                                    u.pos[2] - u.facing[1] * 3.5,
                                );
                                spawn_dust_puff(&mut commands, &vfx, &mut active_flashes, rear);
                                stamp_tread_track(&mut fog_tex.base_albedo, u.pos[0], u.pos[2], 0.055);
                                fog_tex.craters_dirty = true;
                                dust_spawned += 1;
                            }
                        }
                    }
                }
            }
        }

        // Emit slow smoldering battle smoke plumes from charred tank/unit wrecks!
        if cam_dist < StrategicCamera::ICON_LOD_DISTANCE && world.tick % 5 == 0 {
            let mut wreck_smoke = 0usize;
            for prop in &world.props {
                if wreck_smoke >= 4 {
                    break;
                }
                if prop.kind == PropKind::Wreck && ((prop.id as u64 + world.tick / 5) % 4 == 0) {
                    let px = prop.pos.x.to_f32();
                    let pz = prop.pos.z.to_f32();
                    let d_cam = Vec2::new(px - cam_focus.x, pz - cam_focus.y).length();
                    if d_cam < 900.0
                        && (!fog_on
                            || world.intels[viewer_usize].classify_pos(prop.pos) == IntelState::Visible)
                    {
                        let py = world.terrain.sample_height_f32(px, pz);
                        spawn_wreck_smoke_puff(
                            &mut commands,
                            &vfx,
                            &mut active_flashes,
                            Vec3::new(px, py, pz),
                        );
                        wreck_smoke += 1;
                    }
                }
            }
        }

        // Play faction-specific chime when a human player structure finishes constructing (silent in Spectator mode).
        if !raw_build_completes.is_empty() {
            if !is_spectator {
                let chime = match world.factions[0] {
                    Faction::Uef => SfxKind::BuildComplete,
                    Faction::Cybran => SfxKind::BuildCompleteCybran,
                    Faction::Aeon => SfxKind::BuildCompleteAeon,
                    Faction::Seraphim => SfxKind::BuildCompleteSeraphim,
                };
                audio.play_ui(chime, 0.38);
            }
            raw_build_completes.clear();
        }
    }
}

/// Hot-swap the 3D terrain mesh, PBR splat/normal/albedo maps, biome water/lava shader, deposit pads, scenery & minimap!
#[allow(clippy::too_many_arguments)]
pub fn rebuild_map_visuals_if_needed(
    mut commands: Commands,
    mut runner: ResMut<SimRunner>,
    mut fog_tex: ResMut<FogOfWarTexture>,
    mut minimap: ResMut<MinimapState>,
    mut weather: ResMut<WeatherState>,
    cache: Res<UnitAssetCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut terrain_materials: ResMut<Assets<TerrainMaterial>>,
    mut water_materials: ResMut<Assets<WaterMaterial>>,
    scenery_q: Query<Entity, With<MapSceneryEntity>>,
) {
    if !runner.needs_map_rebuild {
        return;
    }
    runner.needs_map_rebuild = false;
    runner.needs_visual_reset = true;

    let biome = runner.biome;
    let terrain = &runner.world.terrain;
    // 1. Rebuild 3D heightmap mesh in-place.
    if let Some(m) = meshes.get_mut(&fog_tex.terrain_mesh) {
        *m = build_terrain_mesh(terrain);
    }
    // 2. Rebuild 512×512 clean/base albedo, normal map, and 4-layer splat map textures in-place!
    let clean_albedo = build_terrain_base_albedo(terrain, biome);
    fog_tex.base_albedo = clean_albedo.clone();
    fog_tex.clean_albedo = clean_albedo;
    fog_tex.craters_dirty = true;
    fog_tex.last_tick = u64::MAX;

    if let Some(norm_img) = images.get_mut(&fog_tex.terrain_normal) {
        *norm_img = build_terrain_normal_map(terrain);
    }
    if let Some(splat_img) = images.get_mut(&fog_tex.splat_map) {
        let (img, data) = build_terrain_splat_map(terrain);
        *splat_img = img;
        fog_tex.splat_data = data;
        fog_tex.splat_dirty = false;
        fog_tex.stamped_aprons.clear();
    }
    if let Some(depth_img) = images.get_mut(&fog_tex.water_depth_map) {
        *depth_img = build_water_depth_map(terrain);
    }
    if let Some(tmat) = terrain_materials.get_mut(&fog_tex.terrain_material) {
        tmat.extension.biome = TerrainBiomeParams::from_biome(biome);
    }
    if let Some(wmat) = water_materials.get_mut(&fog_tex.water_material) {
        wmat.extension.params = WaterBiomeParams::from_biome(biome);
    }
    apply_biome_prop_materials(biome, &mut materials, &cache.mat_tree, &cache.mat_rock);
    weather.biome = biome;
    weather.dirty = true;

    // 3. Replace all deposit pads and cosmetic pine/rock scenery for the new map geometry.
    for ent in scenery_q.iter() {
        commands.entity(ent).despawn_recursive();
    }
    spawn_deposit_meshes(&mut commands, &mut meshes, &mut materials, terrain);
    spawn_environment_scenery(
        &mut commands,
        &mut meshes,
        terrain,
        biome,
        cache.mesh_tree.clone(),
        cache.mesh_rock.clone(),
        cache.mat_tree.clone(),
        cache.mat_rock.clone(),
    );

    // 4. Refresh the 128×128 tactical minimap base terrain.
    minimap.rebuild_for_terrain(terrain, biome);
}

/// Sync 3D multi-part unit/structure meshes, articulated mech legs, terrain slope alignment,
/// turret recoil, filled SupCom strategic icons, 3D glowing projectiles, Fog-of-War, and props.
pub fn sync_unit_visuals(
    mut commands: Commands,
    time: Res<Time>,
    mut runner: ResMut<SimRunner>,
    mut cache: ResMut<UnitAssetCache>,
    gltf_overrides: Res<GltfModelOverrides>,
    vfx: Res<VfxAssets>,
    mut fog_tex: ResMut<FogOfWarTexture>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut terrain_materials: ResMut<Assets<TerrainMaterial>>,
    mut shield_materials: ResMut<Assets<ShieldMaterial>>,
    cam_q: Query<(&StrategicCamera, &GlobalTransform)>,
    mut queries: ParamSet<(
        Query<(&mut Transform, &mut Visibility), With<UnitVisual>>,
        Query<(&mut Transform, &mut Visibility), With<TurretVisual>>,
        Query<(&mut Transform, &mut Visibility), With<MechLegVisual>>,
        Query<(&mut Transform, &mut Visibility), With<StrategicIconVisual>>,
        Query<&mut Visibility, With<PropVisual>>,
        Query<(&mut Transform, &mut Visibility), With<ProjectileVisual>>,
        Query<(&mut Transform, &mut Visibility), With<ShieldDomeVisual>>,
    )>,
    mut fx_queries: ParamSet<(
        Query<(&mut Transform, &mut Visibility), (With<ContactShadowVisual>, Without<UnitVisual>, Without<TurretVisual>, Without<MechLegVisual>, Without<StrategicIconVisual>, Without<PropVisual>, Without<ProjectileVisual>, Without<ShieldDomeVisual>, Without<BeamVisual>)>,
        Query<(&mut Transform, &mut Visibility), (With<BeamVisual>, Without<UnitVisual>, Without<TurretVisual>, Without<MechLegVisual>, Without<StrategicIconVisual>, Without<PropVisual>, Without<ProjectileVisual>, Without<ShieldDomeVisual>, Without<ContactShadowVisual>)>,
    )>,
) {
    let Ok((cam, cam_gtf)) = cam_q.get_single() else {
        return;
    };
    let cam_rot = cam_gtf.compute_transform().rotation;

    // Ingest new weapon fire recoil kicks and decay active recoil smoothly back to 0.
    let dt = time.delta_secs();
    for shooter in runner.recoil_triggers.drain(..) {
        cache.turret_recoil.insert(shooter, 1.0);
    }
    cache.turret_recoil.retain(|_, val| {
        *val = (*val - dt * 4.4).max(0.0);
        *val > 0.005
    });

    if fog_tex.water_depth_dirty {
        fog_tex.water_depth_dirty = false;
        if let Some(depth_img) = images.get_mut(&fog_tex.water_depth_map) {
            *depth_img = build_water_depth_map(&runner.world.terrain);
        }
    }

    // Flush all cached unit/prop/projectile entities & restore terrain craters whenever a new match starts!
    if runner.needs_visual_reset {
        runner.needs_visual_reset = false;
        for (_, ent) in cache.unit_index.drain() {
            commands.entity(ent).despawn_recursive();
        }
        cache.unit_kind_index.clear();
        for (_, ent) in cache.turret_index.drain() {
            commands.entity(ent).despawn_recursive();
        }
        for (_, legs) in cache.leg_index.drain() {
            for ent in legs {
                commands.entity(ent).despawn();
            }
        }
        for (_, ent) in cache.icon_index.drain() {
            commands.entity(ent).despawn();
        }
        for (_, ent) in cache.shield_dome_index.drain() {
            commands.entity(ent).despawn();
        }
        for (_, ent) in cache.shadow_index.drain() {
            commands.entity(ent).despawn();
        }
        for (_, ent) in cache.beam_core_index.drain() {
            commands.entity(ent).despawn();
        }
        for (_, ent) in cache.beam_halo_index.drain() {
            commands.entity(ent).despawn();
        }
        cache.shield_last_hp.clear();
        cache.shield_hit_pulse.clear();
        cache.mat_shield_dome.clear();
        for (_, ent) in cache.prop_index.drain() {
            commands.entity(ent).despawn();
        }
        for (_, ent) in cache.proj_index.drain() {
            commands.entity(ent).despawn();
        }
        cache.turret_recoil.clear();
        let ft = &mut *fog_tex;
        ft.base_albedo.copy_from_slice(&ft.clean_albedo);
        ft.craters_dirty = true;
        ft.last_tick = u64::MAX;
        ft.last_tex_upload_secs = -10.0;
        ft.last_mesh_deform_secs = -10.0;
        ft.pending_mesh_craters.clear();
        if let Some(splat_img) = images.get_mut(&ft.splat_map) {
            let (img, data) = build_terrain_splat_map(&runner.world.terrain);
            *splat_img = img;
            ft.splat_data = data;
            ft.splat_dirty = false;
            ft.stamped_aprons.clear();
        }
        if let Some(t_mesh) = meshes.get_mut(&ft.terrain_mesh) {
            restore_terrain_mesh(t_mesh, &runner.world.terrain);
        }
    }

    // Re-upload the 1 MB 512×512 terrain albedo/fog texture immediately on Fog toggle,
    // and throttle routine fog/crater updates to 4 Hz (0.25 s) to eliminate 60 Hz VRAM churn!
    let now_secs = time.elapsed_secs();
    let viewer = runner.viewer_team();
    let viewer_usize = viewer as usize;
    let fog_toggled =
        fog_tex.last_fog_enabled != runner.fog_enabled || fog_tex.last_pov_team != runner.pov_team;
    let routine_dirty = fog_tex.craters_dirty || (runner.fog_enabled && fog_tex.last_tick != runner.world.tick);
    let need_fog_upload = fog_toggled || (routine_dirty && now_secs - fog_tex.last_tex_upload_secs >= 0.25);
    if need_fog_upload {
        if let Some(img) = images.get_mut(&fog_tex.handle) {
            composite_terrain_with_fog(
                &fog_tex.base_albedo,
                &runner.world.intels[viewer_usize],
                runner.fog_enabled,
                &mut img.data,
            );
            let _ = terrain_materials.get_mut(&fog_tex.terrain_material);
            fog_tex.last_tick = runner.world.tick;
            fog_tex.last_fog_enabled = runner.fog_enabled;
            fog_tex.last_pov_team = runner.pov_team;
            fog_tex.craters_dirty = false;
            fog_tex.last_tex_upload_secs = now_secs;
        }
    }

    let use_icons = cam.distance >= StrategicCamera::ICON_LOD_DISTANCE;
    let step_dt = 1.0 / SIM_HZ as f32;
    let alpha = (runner.accumulator / step_dt).clamp(0.0, 1.0);

    // Despawn destroyed units, turrets, articulated mech legs & strategic icons cleanly.
    let live_ids: HashSet<EntityId> = runner.snapshot.iter().map(|u| u.id).collect();
    let dead_ids: Vec<EntityId> = cache
        .unit_index
        .keys()
        .copied()
        .filter(|id| !live_ids.contains(id))
        .collect();
    for id in dead_ids {
        cache.unit_kind_index.remove(&id);
        if let Some(ent) = cache.unit_index.remove(&id) {
            commands.entity(ent).despawn_recursive();
        }
        if let Some(t_ent) = cache.turret_index.remove(&id) {
            commands.entity(t_ent).despawn_recursive();
        }
        if let Some(legs) = cache.leg_index.remove(&id) {
            for ent in legs {
                commands.entity(ent).despawn();
            }
        }
        if let Some(i_ent) = cache.icon_index.remove(&id) {
            commands.entity(i_ent).despawn();
        }
        if let Some(s_ent) = cache.shield_dome_index.remove(&id) {
            commands.entity(s_ent).despawn();
        }
        if let Some(sh_ent) = cache.shadow_index.remove(&id) {
            commands.entity(sh_ent).despawn();
        }
        if let Some(bc_ent) = cache.beam_core_index.remove(&id) {
            commands.entity(bc_ent).despawn();
        }
        if let Some(bh_ent) = cache.beam_halo_index.remove(&id) {
            commands.entity(bh_ent).despawn();
        }
        cache.shield_last_hp.remove(&id);
        cache.shield_hit_pulse.remove(&id);
        cache.mat_shield_dome.remove(&id);
    }

    let terrain = &runner.world.terrain;
    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let sample_ground_rot = |wx: f32, wz: f32| -> Quat {
        let s = 3.5f32;
        let hl = terrain.sample_height_f32((wx - s).clamp(0.0, map_f - 1.0), wz);
        let hr = terrain.sample_height_f32((wx + s).clamp(0.0, map_f - 1.0), wz);
        let hd = terrain.sample_height_f32(wx, (wz - s).clamp(0.0, map_f - 1.0));
        let hu = terrain.sample_height_f32(wx, (wz + s).clamp(0.0, map_f - 1.0));
        let n = Vec3::new(hl - hr, 2.0 * s, hd - hu).normalize_or_zero();
        Quat::from_rotation_arc(Vec3::Y, n)
    };

    let mut stomp_puffs = 0usize;
    for u in &runner.snapshot {
        // When a structure upgrades in-place (e.g. T1 Mex/Factory -> T2), swap its 3D model, turret & icon cleanly!
        if cache
            .unit_kind_index
            .get(&u.id)
            .is_some_and(|&cached_kind| cached_kind != u.kind)
        {
            if let Some(ent) = cache.unit_index.remove(&u.id) {
                commands.entity(ent).despawn_recursive();
            }
            if let Some(t_ent) = cache.turret_index.remove(&u.id) {
                commands.entity(t_ent).despawn_recursive();
            }
            if let Some(legs) = cache.leg_index.remove(&u.id) {
                for ent in legs {
                    commands.entity(ent).despawn();
                }
            }
            if let Some(i_ent) = cache.icon_index.remove(&u.id) {
                commands.entity(i_ent).despawn();
            }
        }
        cache.unit_kind_index.insert(u.id, u.kind);

        let visually_seen =
            !runner.fog_enabled || runner.world.are_allies(viewer, u.team) || u.intel == IntelState::Visible;
        let show_mesh = !use_icons && visually_seen;
        let x = u.prev_pos[0] + (u.pos[0] - u.prev_pos[0]) * alpha;
        let y_base = u.prev_pos[1] + (u.pos[1] - u.prev_pos[1]) * alpha;
        let z = u.prev_pos[2] + (u.pos[2] - u.prev_pos[2]) * alpha;
        // Articulated mechanical walk stride (swinging hip roll + vertical stride bob for ACU, MechMarine & Mongoose).
        let moved_sq = (u.pos[0] - u.prev_pos[0]).powi(2) + (u.pos[2] - u.prev_pos[2]).powi(2);
        let is_walking_mech = matches!(
            u.kind,
            UnitKind::Acu
                | UnitKind::Sacu
                | UnitKind::MechMarine
                | UnitKind::Mongoose
                | UnitKind::Titan
                | UnitKind::Percival
                | UnitKind::GalacticColossus
                | UnitKind::Ythotha
        ) && moved_sq > 0.03;
        let is_walking_spider = (matches!(
            u.kind,
            UnitKind::Monkeylord | UnitKind::Megalith | UnitKind::Scathis
        ) || (u.faction == Faction::Cybran
            && matches!(u.kind, UnitKind::Striker | UnitKind::MobileShield)))
            && moved_sq > 0.02;
        let stride_speed = match u.kind {
            UnitKind::GalacticColossus | UnitKind::Ythotha => 4.8,
            UnitKind::Megalith | UnitKind::Scathis => 5.6,
            UnitKind::Monkeylord => 6.8,
            UnitKind::Acu | UnitKind::Sacu | UnitKind::Percival => 7.0,
            UnitKind::Mongoose | UnitKind::Titan => 9.2,
            UnitKind::Striker | UnitKind::MobileShield => 13.5,
            _ => 11.5,
        };
        let stride_phase = time.elapsed_secs() * stride_speed + (u.id as f32 * 1.37);
        let walk_bob = if is_walking_mech {
            (stride_phase.sin().abs())
                * match u.kind {
                    UnitKind::GalacticColossus | UnitKind::Ythotha => 1.35,
                    UnitKind::Acu | UnitKind::Sacu | UnitKind::Percival => 0.72,
                    UnitKind::Mongoose | UnitKind::Titan => 0.56,
                    _ => 0.42,
                }
        } else if is_walking_spider {
            (stride_phase * 2.0).sin().abs()
                * match u.kind {
                    UnitKind::Monkeylord | UnitKind::Megalith | UnitKind::Scathis => 0.55,
                    _ => 0.22,
                }
        } else if u.kind.is_naval() && !u.kind.is_submerged() {
            // Subtle ocean wave swell bobbing for floating UEF warships & coastal structures!
            (time.elapsed_secs() * 2.1 + u.id as f32 * 0.83).sin()
                * if matches!(
                    u.kind,
                    UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship
                ) {
                    0.42
                } else {
                    0.22
                }
        } else {
            0.0
        };
        let torso_roll = if is_walking_mech {
            stride_phase.sin() * 0.055
        } else if matches!(
            u.kind,
            UnitKind::Frigate | UnitKind::Destroyer | UnitKind::Battleship
        ) {
            (time.elapsed_secs() * 1.7 + u.id as f32 * 1.1).cos() * 0.045
        } else {
            0.0
        };
        let y = y_base + walk_bob;
        let h_scale = u.build_progress.clamp(0.12, 1.0);
        let yaw = u.facing[0].atan2(u.facing[1]);
        // Tracked & wheeled vehicles pitch & roll to hug 3D hills; aircraft bank smoothly into turns!
        let slope_rot = if matches!(
            u.kind,
            UnitKind::Striker
                | UnitKind::Pillar
                | UnitKind::Percival
                | UnitKind::MobileShield
                | UnitKind::MobileMissileLauncher
                | UnitKind::MobileHeavyArtillery
                | UnitKind::Fatboy
                | UnitKind::Monkeylord
                | UnitKind::Megalith
                | UnitKind::Scathis
                | UnitKind::Hovatham
                | UnitKind::Lobo
                | UnitKind::Snoop
                | UnitKind::Engineer
                | UnitKind::T2Engineer
                | UnitKind::T3Engineer
                | UnitKind::MobileAa
        ) {
            sample_ground_rot(x, z)
        } else {
            Quat::IDENTITY
        };
        let roll_angle = if u.kind.is_air() { -u.bank } else { torso_roll };
        let body_rot = slope_rot * Quat::from_rotation_y(yaw) * Quat::from_rotation_z(roll_angle);

        let body_override = gltf_overrides.get_body(u.faction, u.kind);
        let (body_s, body_y_off, body_yaw_off) = if let Some(ov) = body_override {
            (
                GltfModelOverrides::target_scale(u.kind) * ov.meta.scale_mul,
                ov.meta.y_offset,
                ov.meta.yaw_rad,
            )
        } else {
            (1.0, 0.0, 0.0)
        };
        let final_body_rot = if body_yaw_off.abs() > 0.0001 {
            body_rot * Quat::from_rotation_y(body_yaw_off)
        } else {
            body_rot
        };

        if let Some(&entity) = cache.unit_index.get(&u.id) {
            if let Ok((mut tf, mut vis)) = queries.p0().get_mut(entity) {
                if !show_mesh {
                    *vis = Visibility::Hidden;
                } else {
                    *vis = Visibility::Visible;
                    tf.translation = Vec3::new(x, y + body_y_off, z);
                    tf.rotation = final_body_rot;
                    tf.scale = Vec3::new(body_s, body_s * h_scale, body_s);
                }
            }
        } else {
            let vis = if show_mesh {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            let tf = Transform::from_translation(Vec3::new(x, y + body_y_off, z))
                .with_rotation(final_body_rot)
                .with_scale(Vec3::new(body_s, body_s * h_scale, body_s));
            let ent = if let Some(ov) = body_override {
                commands
                    .spawn((
                        SceneRoot(ov.scene.clone()),
                        GltfTeamTint(u.team),
                        tf,
                        vis,
                        UnitVisual,
                    ))
                    .id()
            } else {
                let mesh = cache.body_meshes[&(u.faction, u.kind, u.team)].clone();
                commands
                    .spawn((
                        Mesh3d(mesh),
                        MeshMaterial3d(cache.mat_for_faction(u.faction)),
                        tf,
                        vis,
                        UnitVisual,
                    ))
                    .id()
            };
            cache.unit_index.insert(u.id, ent);
        }

        // Sync articulated swinging bipedal mech legs AND 4-leg / 6-leg Cybran spider strides!
        if body_override.is_none() {
            let mounts = unit_leg_mounts(u.kind, u.faction);
            if !mounts.is_empty() {
                let yaw_rot = Quat::from_rotation_y(yaw);
                let mut leg_tfs = Vec::with_capacity(mounts.len());
                for m in &mounts {
                    let leg_tf = if m.spider {
                        let phase = stride_phase + m.phase_offset;
                        let (yaw_swing, lift) = if is_walking_spider {
                            (
                                phase.sin() * 0.24 * m.swing_sign,
                                phase.cos().max(0.0) * 0.22,
                            )
                        } else {
                            (0.0, 0.0)
                        };
                        let local_off = Vec3::new(m.offset.x, m.offset.y * h_scale, m.offset.z);
                        Transform::from_translation(Vec3::new(x, y, z) + body_rot * local_off)
                            .with_rotation(
                                body_rot
                                    * Quat::from_rotation_y(m.base_yaw + yaw_swing)
                                    * Quat::from_rotation_z(lift),
                            )
                            .with_scale(Vec3::new(1.0, h_scale, 1.0))
                    } else {
                        let swing = if is_walking_mech {
                            (stride_phase + m.phase_offset).sin()
                                * if matches!(
                                    u.kind,
                                    UnitKind::Acu
                                        | UnitKind::Sacu
                                        | UnitKind::GalacticColossus
                                        | UnitKind::Ythotha
                                ) {
                                    0.42
                                } else {
                                    0.56
                                }
                        } else {
                            0.0
                        };
                        Transform::from_translation(
                            Vec3::new(x, y, z)
                                + yaw_rot * Vec3::new(m.offset.x, m.offset.y * h_scale, m.offset.z),
                        )
                        .with_rotation(yaw_rot * Quat::from_rotation_x(swing))
                        .with_scale(Vec3::new(1.0, h_scale, 1.0))
                    };
                    leg_tfs.push(leg_tf);
                }

                // Giant Experimental footstep dust puffs as Colossus / Ythotha / Monkeylord / Megalith / Scathis stomp!
                if show_mesh
                    && (is_walking_mech || is_walking_spider)
                    && matches!(
                        u.kind,
                        UnitKind::GalacticColossus
                            | UnitKind::Ythotha
                            | UnitKind::Monkeylord
                            | UnitKind::Megalith
                            | UnitKind::Scathis
                    )
                {
                    let prev_beat = ((stride_phase - dt * stride_speed) / std::f32::consts::PI).floor();
                    let cur_beat = (stride_phase / std::f32::consts::PI).floor();
                    if cur_beat > prev_beat && stomp_puffs < 12 {
                        let foot_side = if (cur_beat as i32) % 2 == 0 { -1.0f32 } else { 1.0 };
                        let stomp_pos = Vec3::new(x, y_base + 0.8, z)
                            + yaw_rot * Vec3::new(foot_side * 9.0, 0.0, 0.0);
                        spawn_dust_puff(&mut commands, &vfx, &mut stomp_puffs, stomp_pos);
                    }
                }

                if let Some(leg_ents) = cache.leg_index.get(&u.id) {
                    let mut leg_q = queries.p2();
                    for (&ent, target_tf) in leg_ents.iter().zip(leg_tfs.into_iter()) {
                        if let Ok((mut tf, mut vis)) = leg_q.get_mut(ent) {
                            if !show_mesh {
                                *vis = Visibility::Hidden;
                            } else {
                                *vis = Visibility::Visible;
                                *tf = target_tf;
                            }
                        }
                    }
                } else if let Some(l_mesh) =
                    cache.leg_meshes.get(&(u.faction, u.kind, u.team)).cloned()
                {
                    let vis = if show_mesh {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    };
                    let mut spawned = Vec::with_capacity(leg_tfs.len());
                    for target_tf in leg_tfs {
                        let ent = commands
                            .spawn((
                                Mesh3d(l_mesh.clone()),
                                MeshMaterial3d(cache.mat_for_faction(u.faction)),
                                target_tf,
                                vis,
                                MechLegVisual,
                            ))
                            .id();
                        spawned.push(ent);
                    }
                    cache.leg_index.insert(u.id, spawned);
                }
            }
        }

        // Sync independently rotating 3D turrets (with weapon recoil kickback!), spinning Radar/Sonar, Shield & Mex drills!
        if let Some(pivot_y) = turret_pivot_y(u.kind) {
            let (t_yaw, y_pump) = if matches!(
                u.kind,
                UnitKind::Radar
                    | UnitKind::Sonar
                    | UnitKind::OmniSensor
                    | UnitKind::NovaxCenter
                    | UnitKind::Paragon
                    | UnitKind::YolonaOss
                    | UnitKind::ShieldGenerator
                    | UnitKind::T3HeavyShield
                    | UnitKind::MobileShield
            ) && u.build_progress >= 0.999
            {
                (time.elapsed_secs() * 1.15 + (u.id as f32 * 0.7), 0.0)
            } else if matches!(
                u.kind,
                UnitKind::MassExtractor | UnitKind::T2MassExtractor | UnitKind::T3MassExtractor
            ) && u.build_progress >= 0.999
            {
                let phase = time.elapsed_secs() * 2.8 + u.id as f32 * 0.9;
                (phase * 0.32, (phase.sin() * 0.5 + 0.5) * 2.3)
            } else {
                (u.turret_dir[0].atan2(u.turret_dir[1]), 0.0)
            };
            let recoil = cache.turret_recoil.get(&u.id).copied().unwrap_or(0.0);
            let recoil_dist = match u.kind {
                UnitKind::Mavor => 3.6,
                UnitKind::Scathis => 3.2,
                UnitKind::T3HeavyArtillery => 2.6,
                UnitKind::Megalith | UnitKind::Hovatham | UnitKind::Tempest => 2.2,
                UnitKind::Percival | UnitKind::Battleship | UnitKind::Fatboy | UnitKind::T3PointDefense => 2.0,
                UnitKind::Lobo | UnitKind::Destroyer | UnitKind::T2Artillery | UnitKind::MobileHeavyArtillery => 1.55,
                UnitKind::T2PointDefense => 1.45,
                UnitKind::PointDefense | UnitKind::Frigate | UnitKind::Pillar => 1.25,
                UnitKind::Striker | UnitKind::Titan => 1.05,
                UnitKind::Acu | UnitKind::Sacu | UnitKind::Mongoose => 0.75,
                _ => 0.45,
            };
            let turret_rot = slope_rot * Quat::from_rotation_y(t_yaw);
            let recoil_kick = if recoil > 0.0 {
                turret_rot * Vec3::new(0.0, 0.0, -recoil * recoil * recoil_dist)
            } else {
                Vec3::ZERO
            };
            let forward_mount = if u.kind == UnitKind::Frigate {
                Quat::from_rotation_y(yaw) * Vec3::new(0.0, 0.0, 5.2)
            } else if u.kind == UnitKind::Destroyer {
                Quat::from_rotation_y(yaw) * Vec3::new(0.0, 0.0, 6.2)
            } else {
                Vec3::ZERO
            };
            let t_pos = Vec3::new(x, y, z)
                + forward_mount
                + slope_rot * Vec3::new(0.0, pivot_y * h_scale + y_pump, 0.0)
                + recoil_kick;
            let turret_override = gltf_overrides.get_turret(u.faction, u.kind);
            let (turret_s, turret_y_ov, turret_yaw_off) = if let Some(ov) = turret_override {
                (
                    GltfModelOverrides::target_scale(u.kind) * ov.meta.scale_mul,
                    ov.meta.turret_y.unwrap_or(pivot_y),
                    ov.meta.yaw_rad,
                )
            } else {
                (1.0, pivot_y, 0.0)
            };
            let final_turret_rot = if turret_yaw_off.abs() > 0.0001 {
                turret_rot * Quat::from_rotation_y(turret_yaw_off)
            } else {
                turret_rot
            };
            let final_t_pos = Vec3::new(x, y, z)
                + forward_mount
                + slope_rot * Vec3::new(0.0, turret_y_ov * h_scale + y_pump, 0.0)
                + recoil_kick;
            if let Some(&t_ent) = cache.turret_index.get(&u.id) {
                if let Ok((mut tf, mut vis)) = queries.p1().get_mut(t_ent) {
                    if !show_mesh {
                        *vis = Visibility::Hidden;
                    } else {
                        *vis = Visibility::Visible;
                        tf.translation = final_t_pos;
                        tf.rotation = final_turret_rot;
                        tf.scale = Vec3::new(turret_s, turret_s * h_scale, turret_s);
                    }
                }
            } else if let Some(ov) = turret_override {
                let t_ent = commands
                    .spawn((
                        SceneRoot(ov.scene.clone()),
                        GltfTeamTint(u.team),
                        Transform::from_translation(final_t_pos)
                            .with_rotation(final_turret_rot)
                            .with_scale(Vec3::new(turret_s, turret_s * h_scale, turret_s)),
                        if show_mesh {
                            Visibility::Visible
                        } else {
                            Visibility::Hidden
                        },
                        TurretVisual,
                    ))
                    .id();
                cache.turret_index.insert(u.id, t_ent);
            } else if body_override.is_none() {
                if let Some(t_mesh) =
                    cache.turret_meshes.get(&(u.faction, u.kind, u.team)).cloned()
                {
                    let t_ent = commands
                        .spawn((
                            Mesh3d(t_mesh),
                            MeshMaterial3d(cache.mat_for_faction(u.faction)),
                            Transform::from_translation(t_pos)
                                .with_rotation(turret_rot)
                                .with_scale(Vec3::new(1.0, h_scale, 1.0)),
                            if show_mesh {
                                Visibility::Visible
                            } else {
                                Visibility::Hidden
                            },
                            TurretVisual,
                        ))
                        .id();
                    cache.turret_index.insert(u.id, t_ent);
                }
            }
        }

        // Sync crisp filled SupCom Strategic Icon billboard when zoomed out to orbital view!
        let show_icon = use_icons && visually_seen;
        let base_icon_s = (cam.distance * 0.0095).clamp(13.0, 74.0);
        let icon_s = if u.kind.is_experimental() {
            base_icon_s * 2.25
        } else if u.kind == UnitKind::Acu {
            base_icon_s * 1.9
        } else if u.kind.is_factory()
            || matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss | UnitKind::AntiNuke)
        {
            base_icon_s * 1.65
        } else if u.kind.blueprint().is_structure {
            base_icon_s * 1.25
        } else {
            base_icon_s
        };
        let icon_pos = Vec3::new(x, y_base + 14.0, z);
        if let Some(&i_ent) = cache.icon_index.get(&u.id) {
            if let Ok((mut tf, mut vis)) = queries.p3().get_mut(i_ent) {
                if !show_icon {
                    *vis = Visibility::Hidden;
                } else {
                    *vis = Visibility::Visible;
                    tf.translation = icon_pos;
                    tf.rotation = cam_rot;
                    tf.scale = Vec3::splat(icon_s);
                }
            }
        } else if let Some(i_mat) = vfx.icon_materials.get(&(u.kind, u.team)).cloned() {
            let i_ent = commands
                .spawn((
                    Mesh3d(vfx.quad_mesh.clone()),
                    MeshMaterial3d(i_mat),
                    Transform::from_translation(icon_pos)
                        .with_rotation(cam_rot)
                        .with_scale(Vec3::splat(icon_s)),
                    if show_icon {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    },
                    NotShadowCaster,
                    StrategicIconVisual,
                ))
                .id();
            cache.icon_index.insert(u.id, i_ent);
        }

        // Stamp grounded industrial Concrete Base Aprons directly into the splatmap under completed structures!
        if u.kind.blueprint().is_structure
            && u.build_progress >= 0.999
            && u.kind != UnitKind::Wall
            && !fog_tex.stamped_aprons.contains(&u.id)
        {
            fog_tex.stamped_aprons.insert(u.id);
            stamp_concrete_apron(
                &mut fog_tex.splat_data,
                u.pos[0],
                u.pos[2],
                u.radius.max(10.0),
            );
            fog_tex.splat_dirty = true;
        }

        // Sync iconic translucent 3D hexagonal Fresnel Energy Shield Dome with live impact ripple waves!
        if u.shield_max_hp > 0.0 {
            const SHIELD_TINTS: [(f32, f32, f32); MAX_PLAYERS] = [
                (0.18, 0.78, 1.00), // Blue: Electric Cyan
                (1.00, 0.36, 0.30), // Red: Crimson Plasma
                (0.22, 0.96, 0.56), // Emerald: Mint Barrier
                (1.00, 0.80, 0.24), // Gold: Solar Barrier
                (0.76, 0.42, 1.00), // Violet: Amethyst Barrier
                (1.00, 0.56, 0.22), // Orange: Amber Barrier
                (0.20, 0.94, 0.96), // Teal: Ice Barrier
                (1.00, 0.40, 0.76), // Pink: Rose Barrier
            ];
            let show_dome = show_mesh && u.shield_active && u.shield_radius > 1.0;
            let hp_frac = (u.shield_hp / u.shield_max_hp).clamp(0.0, 1.0);
            let prev_hp = cache.shield_last_hp.insert(u.id, u.shield_hp).unwrap_or(u.shield_hp);
            let pulse_entry = cache.shield_hit_pulse.entry(u.id).or_insert(0.0);
            if u.shield_hp + 1.0 < prev_hp {
                *pulse_entry = 1.0;
            } else {
                *pulse_entry = (*pulse_entry - dt * 2.6).max(0.0);
            }
            let hit_pulse = *pulse_entry;
            let (r, g, b) = SHIELD_TINTS[(u.team as usize).min(MAX_PLAYERS - 1)];
            let mat_handle = if let Some(h) = cache.mat_shield_dome.get(&u.id).cloned() {
                if let Some(smat) = shield_materials.get_mut(&h) {
                    smat.extension.params.state_and_hit =
                        Vec4::new(hp_frac, hit_pulse, u.id as f32 * 1.37, 1.0);
                }
                h
            } else {
                let h = shield_materials.add(ExtendedMaterial {
                    base: StandardMaterial {
                        base_color: Color::WHITE,
                        alpha_mode: AlphaMode::Blend,
                        unlit: true,
                        cull_mode: None,
                        ..default()
                    },
                    extension: ShieldExtension {
                        params: ShieldParams {
                            color_and_alpha: Vec4::new(r, g, b, 1.0),
                            state_and_hit: Vec4::new(hp_frac, hit_pulse, u.id as f32 * 1.37, 1.0),
                        },
                    },
                });
                cache.mat_shield_dome.insert(u.id, h.clone());
                h
            };

            let dome_tf = Transform::from_translation(Vec3::new(x, y_base + 4.0, z))
                .with_rotation(Quat::from_rotation_y(time.elapsed_secs() * 0.12 + u.id as f32))
                .with_scale(Vec3::new(u.shield_radius, u.shield_radius * 0.74, u.shield_radius));
            if let Some(&s_ent) = cache.shield_dome_index.get(&u.id) {
                if let Ok((mut tf, mut vis)) = queries.p6().get_mut(s_ent) {
                    if !show_dome {
                        *vis = Visibility::Hidden;
                    } else {
                        *vis = Visibility::Visible;
                        *tf = dome_tf;
                    }
                }
            } else {
                let s_ent = commands
                    .spawn((
                        Mesh3d(cache.mesh_shield_dome.clone()),
                        MeshMaterial3d(mat_handle),
                        dome_tf,
                        if show_dome {
                            Visibility::Visible
                        } else {
                            Visibility::Hidden
                        },
                        NotShadowCaster,
                        ShieldDomeVisual,
                    ))
                    .id();
                cache.shield_dome_index.insert(u.id, s_ent);
            }
        }

        // Sync soft feathered ground Contact Shadow quad beneath every visible unit, building & aircraft!
        let show_shadow = show_mesh && !u.kind.is_naval();
        let shadow_y = terrain.sample_height_f32(x, z).max(WATER_LEVEL_M) + 0.18;
        let shadow_r = if u.kind.is_air() {
            let alt = (y_base - shadow_y).max(0.0);
            (u.radius * 1.15 + alt * 0.08).clamp(4.0, 26.0)
        } else if u.kind.blueprint().is_structure {
            (u.radius * 1.32).clamp(6.0, 48.0)
        } else {
            (u.radius * 1.24).clamp(3.2, 32.0)
        };
        let shadow_tf = Transform::from_translation(Vec3::new(x, shadow_y, z))
            .with_scale(Vec3::new(shadow_r, 1.0, shadow_r));
        if let Some(&sh_ent) = cache.shadow_index.get(&u.id) {
            if let Ok((mut tf, mut vis)) = fx_queries.p0().get_mut(sh_ent) {
                if !show_shadow {
                    *vis = Visibility::Hidden;
                } else {
                    *vis = Visibility::Visible;
                    *tf = shadow_tf;
                }
            }
        } else {
            let sh_mat = if u.kind.is_air() {
                vfx.mat_air_shadow.clone()
            } else {
                vfx.mat_contact_shadow.clone()
            };
            let sh_ent = commands
                .spawn((
                    Mesh3d(vfx.ground_quad_mesh.clone()),
                    MeshMaterial3d(sh_mat),
                    shadow_tf,
                    if show_shadow {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    },
                    NotShadowCaster,
                    ContactShadowVisual,
                ))
                .id();
            cache.shadow_index.insert(u.id, sh_ent);
        }

        // Sync thick glowing 3D HDR beam cylinders for Microwave/Phason/Storm/TMD/SMD weapons!
        let beam_spec = u.beam.and_then(|(end, bkind)| {
            let (core_mat, halo_mat, core_r, halo_r, y_off) = match bkind {
                BeamKind::MicrowaveLaser => (
                    vfx.mat_beam_microwave_core.clone(),
                    Some(vfx.mat_beam_microwave_halo.clone()),
                    1.15,
                    2.65,
                    unit_mesh_height(u.kind) * 0.62,
                ),
                BeamKind::PhasonLaser => (
                    vfx.mat_beam_phason_core.clone(),
                    Some(vfx.mat_beam_phason_halo.clone()),
                    1.55,
                    3.45,
                    if u.kind == UnitKind::GalacticColossus {
                        31.0
                    } else {
                        -4.0
                    },
                ),
                BeamKind::LightningStorm => (
                    vfx.mat_beam_storm_core.clone(),
                    None,
                    1.05,
                    0.0,
                    unit_mesh_height(u.kind) * 0.65,
                ),
                BeamKind::TmdIntercept | BeamKind::SmdIntercept => (
                    vfx.mat_beam_tmd.clone(),
                    None,
                    0.48,
                    0.0,
                    unit_mesh_height(u.kind) * 0.65,
                ),
                _ => return None,
            };
            let start = Vec3::new(x, y_base + y_off, z);
            let target = Vec3::new(end[0], end[1], end[2]);
            let delta = target - start;
            let len = delta.length();
            if len < 0.5 {
                return None;
            }
            let mid = (start + target) * 0.5;
            let rot = Quat::from_rotation_arc(Vec3::Y, delta / len);
            Some((mid, rot, len, core_mat, halo_mat, core_r, halo_r))
        });

        if show_mesh {
            if let Some((mid, rot, len, core_mat, halo_mat, core_r, halo_r)) = beam_spec {
                let core_tf = Transform::from_translation(mid)
                    .with_rotation(rot)
                    .with_scale(Vec3::new(core_r, len, core_r));
                if let Some(&bc_ent) = cache.beam_core_index.get(&u.id) {
                    if let Ok((mut tf, mut vis)) = fx_queries.p1().get_mut(bc_ent) {
                        *vis = Visibility::Visible;
                        *tf = core_tf;
                    }
                } else {
                    let bc_ent = commands
                        .spawn((
                            Mesh3d(vfx.beam_cyl_mesh.clone()),
                            MeshMaterial3d(core_mat),
                            core_tf,
                            Visibility::Visible,
                            NotShadowCaster,
                            BeamVisual,
                        ))
                        .id();
                    cache.beam_core_index.insert(u.id, bc_ent);
                }

                if let Some(h_mat) = halo_mat {
                    let halo_tf = Transform::from_translation(mid)
                        .with_rotation(rot)
                        .with_scale(Vec3::new(halo_r, len, halo_r));
                    if let Some(&bh_ent) = cache.beam_halo_index.get(&u.id) {
                        if let Ok((mut tf, mut vis)) = fx_queries.p1().get_mut(bh_ent) {
                            *vis = Visibility::Visible;
                            *tf = halo_tf;
                        }
                    } else {
                        let bh_ent = commands
                            .spawn((
                                Mesh3d(vfx.beam_cyl_mesh.clone()),
                                MeshMaterial3d(h_mat),
                                halo_tf,
                                Visibility::Visible,
                                NotShadowCaster,
                                BeamVisual,
                            ))
                            .id();
                        cache.beam_halo_index.insert(u.id, bh_ent);
                    }
                } else if let Some(&bh_ent) = cache.beam_halo_index.get(&u.id) {
                    if let Ok((_, mut vis)) = fx_queries.p1().get_mut(bh_ent) {
                        *vis = Visibility::Hidden;
                    }
                }
            } else {
                if let Some(&bc_ent) = cache.beam_core_index.get(&u.id) {
                    if let Ok((_, mut vis)) = fx_queries.p1().get_mut(bc_ent) {
                        *vis = Visibility::Hidden;
                    }
                }
                if let Some(&bh_ent) = cache.beam_halo_index.get(&u.id) {
                    if let Ok((_, mut vis)) = fx_queries.p1().get_mut(bh_ent) {
                        *vis = Visibility::Hidden;
                    }
                }
            }
        } else {
            if let Some(&bc_ent) = cache.beam_core_index.get(&u.id) {
                if let Ok((_, mut vis)) = fx_queries.p1().get_mut(bc_ent) {
                    *vis = Visibility::Hidden;
                }
            }
            if let Some(&bh_ent) = cache.beam_halo_index.get(&u.id) {
                if let Ok((_, mut vis)) = fx_queries.p1().get_mut(bh_ent) {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }

    // Flush batched Concrete Base Apron splatmap updates at most once every 0.8 s!
    let now_s = time.elapsed_secs();
    if fog_tex.splat_dirty && now_s - fog_tex.last_splat_upload_secs >= 0.8 {
        fog_tex.splat_dirty = false;
        fog_tex.last_splat_upload_secs = now_s;
        if let Some(splat_img) = images.get_mut(&fog_tex.splat_map) {
            splat_img.data.copy_from_slice(&fog_tex.splat_data);
        }
    }

    // Sync rocks, trees, and glowing charred battlefield wrecks.
    let live_prop_ids: HashSet<u32> = runner.world.props.iter().map(|p| p.id).collect();
    let stale: Vec<u32> = cache
        .prop_index
        .keys()
        .copied()
        .filter(|id| !live_prop_ids.contains(id))
        .collect();
    for id in stale {
        if let Some(ent) = cache.prop_index.remove(&id) {
            commands.entity(ent).despawn();
        }
    }

    for prop in &runner.world.props {
        if let Some(&ent) = cache.prop_index.get(&prop.id) {
            if let Ok(mut vis) = queries.p4().get_mut(ent) {
                *vis = if use_icons {
                    Visibility::Hidden
                } else {
                    Visibility::Visible
                };
            }
        } else {
            let px = prop.pos.x.to_f32();
            let pz = prop.pos.z.to_f32();
            let py = terrain.sample_height_f32(px, pz);
            let vis = if use_icons {
                Visibility::Hidden
            } else {
                Visibility::Visible
            };
            let ent = if prop.kind == PropKind::Wreck {
                // Scale charred wrecks organically from reclaimed mass value (tiny bots -> colossal T4 husks!).
                let wreck_s = (0.68 + (prop.mass_left.to_f32().sqrt() * 0.032)).clamp(0.68, 2.55);
                let rot = sample_ground_rot(px, pz)
                    * Quat::from_rotation_y((prop.id as f32 * 1.618) % std::f32::consts::TAU);
                commands
                    .spawn((
                        Mesh3d(cache.mesh_wreck.clone()),
                        MeshMaterial3d(cache.mat_for_faction(Faction::Uef)),
                        Transform::from_xyz(px, py, pz)
                            .with_rotation(rot)
                            .with_scale(Vec3::splat(wreck_s)),
                        vis,
                        NotShadowCaster,
                        PropVisual,
                    ))
                    .id()
            } else {
                let (mesh, mat_prop) = match prop.kind {
                    PropKind::Rock => (cache.mesh_rock.clone(), cache.mat_rock.clone()),
                    _ => (cache.mesh_tree.clone(), cache.mat_tree.clone()),
                };
                commands
                    .spawn((
                        Mesh3d(mesh),
                        MeshMaterial3d(mat_prop),
                        Transform::from_xyz(px, py, pz),
                        vis,
                        PropVisual,
                    ))
                    .id()
            };
            cache.prop_index.insert(prop.id, ent);
        }
    }

    // Sync real 3D glowing HDR projectile bolts, heavy artillery rounds & ACU energy orbs!
    let live_proj_ids: HashSet<u32> = runner
        .projectiles
        .iter()
        .take(180)
        .map(|p| p.id)
        .collect();
    let dead_projs: Vec<u32> = cache
        .proj_index
        .keys()
        .copied()
        .filter(|id| !live_proj_ids.contains(id))
        .collect();
    for id in dead_projs {
        if let Some(ent) = cache.proj_index.remove(&id) {
            commands.entity(ent).despawn();
        }
    }

    let intel0 = &runner.world.intels[viewer_usize];
    for p in runner.projectiles.iter().take(180) {
        let visible = !use_icons
            && (!runner.fog_enabled
                || runner.world.are_allies(viewer, p.team)
                || intel0.classify_pos(Vec2Fx::from_f32(p.pos[0], p.pos[2])) != IntelState::Hidden);
        let head = Vec3::new(
            p.prev_pos[0] + (p.pos[0] - p.prev_pos[0]) * alpha,
            p.prev_pos[1] + (p.pos[1] - p.prev_pos[1]) * alpha,
            p.prev_pos[2] + (p.pos[2] - p.prev_pos[2]) * alpha,
        );
        let vel = Vec3::new(
            p.pos[0] - p.prev_pos[0],
            p.pos[1] - p.prev_pos[1],
            p.pos[2] - p.prev_pos[2],
        );
        let dir = vel.normalize_or_zero();
        let rot = if dir.length_squared() > 0.01 {
            Quat::from_rotation_arc(Vec3::Z, dir)
        } else {
            Quat::IDENTITY
        };
        let scale = match p.kind {
            ProjectileKind::StrategicNuke => Vec3::new(2.8, 2.8, 14.5),
            ProjectileKind::Missile => Vec3::new(1.35, 1.35, 6.2),
            ProjectileKind::AcuBlast => Vec3::new(1.5, 1.5, 3.8),
            ProjectileKind::Artillery | ProjectileKind::Bomb => Vec3::new(1.25, 1.25, 3.6),
            ProjectileKind::Torpedo => Vec3::new(0.75, 0.75, 4.8),
            ProjectileKind::Shell | ProjectileKind::Flak => Vec3::new(0.68, 0.68, 3.8),
            ProjectileKind::CybranLaser => Vec3::new(0.62, 0.62, 5.4),
            ProjectileKind::AeonPlasma => Vec3::new(0.85, 0.85, 3.6),
            ProjectileKind::SeraphimPlasma => Vec3::new(0.95, 0.95, 4.0),
            ProjectileKind::Plasma => Vec3::new(0.45, 0.45, 2.8),
        };
        if let Some(&ent) = cache.proj_index.get(&p.id) {
            if let Ok((mut tf, mut vis)) = queries.p5().get_mut(ent) {
                if !visible {
                    *vis = Visibility::Hidden;
                } else {
                    *vis = Visibility::Visible;
                    tf.translation = head;
                    tf.rotation = rot;
                    tf.scale = scale;
                }
            }
        } else {
            let mat = match p.kind {
                ProjectileKind::AcuBlast | ProjectileKind::Torpedo => vfx.mat_proj_acu.clone(),
                ProjectileKind::Artillery
                | ProjectileKind::Bomb
                | ProjectileKind::Missile
                | ProjectileKind::StrategicNuke => vfx.mat_proj_artillery.clone(),
                ProjectileKind::Shell | ProjectileKind::Flak => vfx.mat_proj_shell.clone(),
                ProjectileKind::CybranLaser => vfx.mat_proj_cybran_laser.clone(),
                ProjectileKind::AeonPlasma => vfx.mat_proj_aeon_plasma.clone(),
                ProjectileKind::SeraphimPlasma => vfx.mat_proj_seraphim_plasma.clone(),
                ProjectileKind::Plasma => match p.team % 4 {
                    0 => vfx.mat_proj_blue.clone(),
                    1 => vfx.mat_proj_red.clone(),
                    2 => vfx.mat_proj_green.clone(),
                    _ => vfx.mat_proj_gold.clone(),
                },
            };
            let ent = commands
                .spawn((
                    Mesh3d(vfx.proj_mesh.clone()),
                    MeshMaterial3d(mat),
                    Transform::from_translation(head)
                        .with_rotation(rot)
                        .with_scale(scale),
                    if visible {
                        Visibility::Visible
                    } else {
                        Visibility::Hidden
                    },
                    NotShadowCaster,
                    ProjectileVisual,
                ))
                .id();
            cache.proj_index.insert(p.id, ent);
        }
    }
}

/// Draw map border, deposits, turrets, projectiles, explosions, health bars, radar blips & rings.
pub fn draw_tactical_overlays(
    mut gizmos: Gizmos,
    time: Res<Time>,
    runner: Res<SimRunner>,
    sel: Res<SelectionState>,
    weather: Res<WeatherState>,
    cam_q: Query<&StrategicCamera>,
) {
    let Ok(cam) = cam_q.get_single() else {
        return;
    };
    let terrain = &runner.world.terrain;
    let use_icons = cam.distance >= StrategicCamera::ICON_LOD_DISTANCE;
    let viewer = runner.viewer_team();
    let intel0 = &runner.world.intels[viewer as usize];
    let night_boost = match weather.preset {
        LightingPreset::Midnight => 2.15f32,
        LightingPreset::StormyDusk => 1.48f32,
        LightingPreset::GoldenHour => 1.15f32,
        LightingPreset::Noon => 1.0f32,
    };
    let pulse = 0.78 + 0.22 * (time.elapsed_secs() * 5.0).sin();

    // Map border frame.
    let max_m = DEFAULT_MAP_SIZE_M as f32;
    let border_col = Color::srgba(0.45, 0.78, 0.58, 0.85);
    let bh = 35.0;
    gizmos.line(Vec3::new(0.0, bh, 0.0), Vec3::new(max_m, bh, 0.0), border_col);
    gizmos.line(Vec3::new(max_m, bh, 0.0), Vec3::new(max_m, bh, max_m), border_col);
    gizmos.line(Vec3::new(max_m, bh, max_m), Vec3::new(0.0, bh, max_m), border_col);
    gizmos.line(Vec3::new(0.0, bh, max_m), Vec3::new(0.0, bh, 0.0), border_col);

    // Strategic resource deposit markers.
    let dep_r = (cam.distance * 0.008).clamp(12.0, 52.0);
    for dep in &terrain.deposits {
        let x = dep.pos.x.to_f32();
        let z = dep.pos.z.to_f32();
        let y = terrain.sample_height_f32(x, z) + 4.0;
        let p = Vec3::new(x, y, z);
        match dep.kind {
            DepositKind::Mass => {
                let col = Color::srgb(0.25, 0.96, 0.52);
                let r = dep_r;
                gizmos.line(p + Vec3::new(0.0, 0.0, -r), p + Vec3::new(r, 0.0, 0.0), col);
                gizmos.line(p + Vec3::new(r, 0.0, 0.0), p + Vec3::new(0.0, 0.0, r), col);
                gizmos.line(p + Vec3::new(0.0, 0.0, r), p + Vec3::new(-r, 0.0, 0.0), col);
                gizmos.line(p + Vec3::new(-r, 0.0, 0.0), p + Vec3::new(0.0, 0.0, -r), col);
            }
            DepositKind::Hydro => {
                let col = Color::srgb(1.0, 0.78, 0.22);
                let r = dep_r * 1.45;
                let a = p + Vec3::new(-r, 0.0, -r * 0.6);
                let b = p + Vec3::new(0.0, 0.0, -r);
                let c = p + Vec3::new(r, 0.0, -r * 0.6);
                let d = p + Vec3::new(r, 0.0, r * 0.6);
                let e = p + Vec3::new(0.0, 0.0, r);
                let f = p + Vec3::new(-r, 0.0, r * 0.6);
                gizmos.line(a, b, col);
                gizmos.line(b, c, col);
                gizmos.line(c, d, col);
                gizmos.line(d, e, col);
                gizmos.line(e, f, col);
                gizmos.line(f, a, col);
            }
        }
    }

    let step_dt = 1.0 / SIM_HZ as f32;
    let alpha = (runner.accumulator / step_dt).clamp(0.0, 1.0);

    // Flying 3D ballistic projectiles & tracers (hide enemy shots originating deep inside unexplored fog).
    for p in &runner.projectiles {
        if runner.fog_enabled
            && !runner.world.are_allies(viewer, p.team)
            && intel0.classify_pos(Vec2Fx::from_f32(p.pos[0], p.pos[2])) == IntelState::Hidden
        {
            continue;
        }
        let head = Vec3::new(
            p.prev_pos[0] + (p.pos[0] - p.prev_pos[0]) * alpha,
            p.prev_pos[1] + (p.pos[1] - p.prev_pos[1]) * alpha,
            p.prev_pos[2] + (p.pos[2] - p.prev_pos[2]) * alpha,
        );
        let dir = Vec3::new(
            p.pos[0] - p.prev_pos[0],
            p.pos[1] - p.prev_pos[1],
            p.pos[2] - p.prev_pos[2],
        );
        let tail_len = match p.kind {
            ProjectileKind::StrategicNuke => 4.2,
            ProjectileKind::Missile => 2.1,
            ProjectileKind::Artillery | ProjectileKind::Bomb => 1.35,
            ProjectileKind::Torpedo => 1.65,
            ProjectileKind::AcuBlast => 1.1,
            ProjectileKind::Shell | ProjectileKind::Flak => 0.9,
            ProjectileKind::CybranLaser => 1.45,
            ProjectileKind::AeonPlasma => 1.15,
            ProjectileKind::SeraphimPlasma => 1.25,
            ProjectileKind::Plasma => 0.65,
        };
        let tail = head - dir * (tail_len * if night_boost > 1.1 { 1.25 } else { 1.0 });
        let base_col = match p.kind {
            ProjectileKind::StrategicNuke => (8.0, 5.2, 1.4),
            ProjectileKind::Artillery | ProjectileKind::Bomb | ProjectileKind::Missile => {
                (4.6, 1.9, 0.28)
            }
            ProjectileKind::AcuBlast => (1.4, 4.2, 5.5),
            ProjectileKind::Torpedo => (0.45, 4.4, 4.2),
            ProjectileKind::Shell | ProjectileKind::Flak => (3.6, 3.0, 0.95),
            ProjectileKind::CybranLaser => (8.8, 0.72, 1.55),
            ProjectileKind::AeonPlasma => (0.65, 8.6, 4.4),
            ProjectileKind::SeraphimPlasma => (9.4, 6.4, 0.95),
            ProjectileKind::Plasma => match p.team {
                0 => (0.85, 2.8, 4.8),
                1 => (4.6, 1.0, 0.45),
                2 => (0.65, 4.4, 1.6),
                3 => (4.8, 3.6, 0.55),
                4 => (3.2, 1.4, 5.2),
                5 => (5.0, 2.4, 0.45),
                6 => (0.65, 4.6, 4.8),
                _ => (4.8, 1.2, 3.6),
            },
        };
        let col = Color::linear_rgb(
            base_col.0 * night_boost,
            base_col.1 * night_boost,
            base_col.2 * night_boost,
        );
        gizmos.line(tail, head, col);
        // Bright hot inner tracer tip for HDR bloom punch (extra vivid in Stormy Dusk night battles!).
        gizmos.line(
            head - dir * (tail_len * 0.35),
            head,
            Color::linear_rgb(4.5 * night_boost, 4.5 * night_boost, 4.2 * night_boost),
        );
    }

    // Expanding 24-segment terrain-hugging HDR shockwave rings (including ACU nuclear detonation!).
    for ex in &runner.active_explosions {
        let t = (ex.age / ex.lifetime).clamp(0.0, 1.0);
        let r = ex.max_radius * (0.22 + 0.88 * t.sqrt());
        let fade = (1.0 - t) * (1.0 - t);
        let col = if ex.is_acu_nuke {
            Color::linear_rgb(3.5 * fade, 6.2 * fade, 7.8 * fade)
        } else {
            match ex.kind {
                ProjectileKind::StrategicNuke => {
                    Color::linear_rgb(4.8 * fade, 7.2 * fade, 9.2 * fade)
                }
                ProjectileKind::Artillery | ProjectileKind::Bomb | ProjectileKind::Missile => {
                    Color::linear_rgb(4.6 * fade, 1.8 * fade, 0.25 * fade)
                }
                ProjectileKind::AcuBlast => Color::linear_rgb(1.4 * fade, 4.4 * fade, 5.6 * fade),
                _ => Color::linear_rgb(4.2 * fade, 3.0 * fade, 0.7 * fade),
            }
        };
        if ex.kind == ProjectileKind::Flak {
            // Crisp 3D mid-air AA flak burst starburst!
            let p = ex.pos;
            gizmos.line(p + Vec3::new(-r, 0.0, 0.0), p + Vec3::new(r, 0.0, 0.0), col);
            gizmos.line(p + Vec3::new(0.0, -r, 0.0), p + Vec3::new(0.0, r, 0.0), col);
            gizmos.line(p + Vec3::new(0.0, 0.0, -r), p + Vec3::new(0.0, 0.0, r), col);
        } else if ex.kind == ProjectileKind::StrategicNuke {
            // Incandescent ground-zero ionization spire + far-visible outer Mach wave (inner rings are 3D meshes!).
            let mach_r = ex.max_radius * (0.18 + 1.38 * t.powf(0.55));
            let mach_col = Color::linear_rgb(6.5 * fade, 7.6 * fade, 9.2 * fade);
            let core_col = Color::linear_rgb(9.5 * fade, 8.2 * fade, 4.0 * fade);
            draw_terrain_ring(&mut gizmos, terrain, ex.pos.x, ex.pos.z, mach_r, 64, mach_col);
            gizmos.line(
                ex.pos,
                ex.pos + Vec3::new(0.0, 460.0 * t.sqrt().min(1.0), 0.0),
                core_col,
            );
        } else if ex.is_acu_nuke {
            gizmos.line(ex.pos, ex.pos + Vec3::new(0.0, r * 1.15, 0.0), col);
        }
    }

    // Beams, turret barrels, construction wireframes, radar blips, intel rings, and 3D health bars.
    let blip_r = (cam.distance * 0.0085).clamp(7.0, 52.0);
    for u in &runner.snapshot {
        let x = u.prev_pos[0] + (u.pos[0] - u.prev_pos[0]) * alpha;
        let y = u.prev_pos[1] + (u.pos[1] - u.prev_pos[1]) * alpha;
        let z = u.prev_pos[2] + (u.pos[2] - u.prev_pos[2]) * alpha;
        let h = unit_mesh_height(u.kind);

        // Enemy fog-of-war handling:
        // - Hidden: render nothing.
        // - RadarBlip: render pulsing crimson radar contact (works at all zoom levels!).
        if runner.fog_enabled && !runner.world.are_allies(viewer, u.team) {
            match u.intel {
                IntelState::Hidden => continue,
                IntelState::RadarBlip => {
                    let p = Vec3::new(x, y + 7.0, z);
                    let r = blip_r * pulse;
                    let outer = Color::srgba(1.0, 0.26, 0.22, 0.90);
                    let inner = Color::srgba(1.0, 0.65, 0.25, 0.95);
                    // Outer pulsing radar diamond + inner contact cross.
                    gizmos.line(p + Vec3::new(0.0, 0.0, -r), p + Vec3::new(r, 0.0, 0.0), outer);
                    gizmos.line(p + Vec3::new(r, 0.0, 0.0), p + Vec3::new(0.0, 0.0, r), outer);
                    gizmos.line(p + Vec3::new(0.0, 0.0, r), p + Vec3::new(-r, 0.0, 0.0), outer);
                    gizmos.line(p + Vec3::new(-r, 0.0, 0.0), p + Vec3::new(0.0, 0.0, -r), outer);
                    let ir = r * 0.45;
                    gizmos.line(p + Vec3::new(-ir, 0.0, 0.0), p + Vec3::new(ir, 0.0, 0.0), inner);
                    gizmos.line(p + Vec3::new(0.0, 0.0, -ir), p + Vec3::new(0.0, 0.0, ir), inner);
                    continue;
                }
                IntelState::Visible => {}
            }
        }

        // Draw Radar, Vision, Weapon & ACU Overcharge range rings for selected friendly units (or all radar rings on F3).
        if u.team == viewer && u.build_progress >= 0.999 {
            if u.kind == UnitKind::Acu
                && sel.command_mode == CommandMode::Overcharge
                && sel.selected.contains(&u.id)
            {
                let oc_col = if u.overcharge_ready {
                    Color::linear_rgb(0.45, 3.6, 4.8)
                } else {
                    Color::srgba(1.0, 0.45, 0.25, 0.72)
                };
                draw_terrain_ring(
                    &mut gizmos,
                    terrain,
                    x,
                    z,
                    sim_core::OVERCHARGE_RANGE_M as f32,
                    48,
                    oc_col,
                );
            }
            let is_selected = sel.selected.contains(&u.id);
            let show_ring = runner.show_all_intel_rings || is_selected;
            if show_ring {
                let bp = u.kind.blueprint();
                let rr = bp.radar_radius.to_f32();
                if rr > 0.0 && intel0.radar_online {
                    draw_terrain_ring(
                        &mut gizmos,
                        terrain,
                        x,
                        z,
                        rr,
                        48,
                        Color::srgba(0.20, 0.85, 1.0, 0.55),
                    );
                }
                let sr = bp.sonar_radius.to_f32();
                if sr > 0.0 && intel0.radar_online {
                    draw_terrain_ring(
                        &mut gizmos,
                        terrain,
                        x,
                        z,
                        sr,
                        48,
                        Color::srgba(0.14, 0.96, 0.82, 0.55),
                    );
                }
                if is_selected
                    && matches!(
                        u.kind,
                        UnitKind::Snoop
                            | UnitKind::AirScout
                            | UnitKind::Radar
                            | UnitKind::Sonar
                            | UnitKind::Acu
                    )
                {
                    let vr = bp.vision_radius.to_f32();
                    draw_terrain_ring(
                        &mut gizmos,
                        terrain,
                        x,
                        z,
                        vr,
                        36,
                        Color::srgba(0.28, 0.96, 0.52, 0.42),
                    );
                }
                // Weapon range ring for selected PDs, AA Turrets, Torp Launchers, Ships, Lobos, TML, ACU.
                if is_selected
                    && (sel.selected.len() <= 12
                        || u.kind.is_experimental()
                        || matches!(
                            u.kind,
                            UnitKind::Acu
                                | UnitKind::Sacu
                                | UnitKind::NovaxSatellite
                                | UnitKind::AntiNuke
                                | UnitKind::PointDefense
                                | UnitKind::T2PointDefense
                                | UnitKind::T3PointDefense
                                | UnitKind::T2AaFlak
                                | UnitKind::T3SamLauncher
                                | UnitKind::T2Artillery
                                | UnitKind::T3HeavyArtillery
                                | UnitKind::TacticalMissileDefense
                                | UnitKind::TacticalMissileLauncher
                                | UnitKind::MobileMissileLauncher
                                | UnitKind::MobileHeavyArtillery
                                | UnitKind::AaTurret
                                | UnitKind::TorpedoLauncher
                                | UnitKind::Frigate
                                | UnitKind::Destroyer
                                | UnitKind::Cruiser
                                | UnitKind::Battleship
                                | UnitKind::Lobo
                        ))
                {
                    if let Some(wpn) = bp.weapon {
                        let ring_col = if u.kind == UnitKind::AaTurret || u.kind == UnitKind::MobileAa {
                            Color::srgba(0.38, 0.86, 1.0, 0.48)
                        } else if u.kind == UnitKind::TorpedoLauncher || u.kind == UnitKind::Submarine {
                            Color::srgba(0.18, 0.94, 0.86, 0.52)
                        } else {
                            Color::srgba(1.0, 0.34, 0.28, 0.45)
                        };
                        draw_terrain_ring(
                            &mut gizmos,
                            terrain,
                            x,
                            z,
                            if u.kind == UnitKind::Acu
                                && (u.acu_upgrades & AcuUpgrade::HeavyGun.bit()) != 0
                            {
                                215.0
                            } else {
                                wpn.range.to_f32()
                            },
                            40,
                            ring_col,
                        );
                    }
                    if let Some((tmd_r, _)) = u.kind.tmd_spec() {
                        draw_terrain_ring(
                            &mut gizmos,
                            terrain,
                            x,
                            z,
                            tmd_r.to_f32(),
                            40,
                            Color::srgba(0.30, 0.92, 1.0, 0.62),
                        );
                    }
                    if let Some(smd_r) = u.kind.smd_range() {
                        draw_terrain_ring(
                            &mut gizmos,
                            terrain,
                            x,
                            z,
                            smd_r.to_f32(),
                            56,
                            Color::srgba(1.0, 0.82, 0.24, 0.72),
                        );
                    }
                }
                // Cybran Radar-Stealth Field aura ring (Deceiver 130m, ED2/ED5 Stealth-Shields)!
                if u.stealth_radius > 0.0
                    && (runner.show_all_intel_rings || sel.selected.contains(&u.id))
                {
                    draw_terrain_ring(
                        &mut gizmos,
                        terrain,
                        x,
                        z,
                        u.stealth_radius,
                        44,
                        Color::srgba(0.74, 0.24, 1.0, 0.68),
                    );
                }
            }
        }

        // Iconic SupCom multi-ray shimmering nano-lathe construction/reclaim/repair spray, TMD/SMD & Monkeylord Microwave Laser!
        if let Some((end, bkind)) = u.beam {
            let start = Vec3::new(x, y + h * 0.65, z);
            let target = Vec3::new(end[0], end[1], end[2]);
            if bkind == BeamKind::LightningStorm {
                // Crackling jagged cyan-gold Seraphim Ythotha Death Storm lightning arc!
                let core = Color::linear_rgb(4.8, 9.6, 10.0);
                let gold = Color::linear_rgb(9.6, 7.2, 1.4);
                let t_j = time.elapsed_secs() * 28.0 + u.id as f32;
                let mut prev_p = start;
                for seg in 1..=5 {
                    let frac = seg as f32 / 5.0;
                    let mut p = start.lerp(target, frac);
                    if seg < 5 {
                        let jitter = ((t_j + seg as f32 * 3.7).sin()) * 9.5;
                        let jitter_z = ((t_j * 1.3 + seg as f32 * 5.1).cos()) * 9.5;
                        p += Vec3::new(jitter, (seg as f32 * 2.1).sin() * 4.0, jitter_z);
                    }
                    gizmos.line(prev_p, p, if seg % 2 == 0 { gold } else { core });
                    prev_p = p;
                }
                draw_terrain_ring(&mut gizmos, terrain, target.x, target.z, 26.0, 20, core);
            } else if bkind == BeamKind::PhasonLaser {
                // Iconic Aeon Galactic Colossus Phason Eye Laser & CZAR Quantum Beam: blinding white-emerald beam!
                let core = Color::linear_rgb(4.2, 10.0, 7.6);
                let halo = Color::linear_rgb(0.45, 9.2, 4.8);
                let beam_start = if u.kind == UnitKind::GalacticColossus {
                    Vec3::new(x, y + 31.0, z)
                } else {
                    Vec3::new(x, y - 4.0, z)
                };
                let perp = Vec3::new(-(target.z - beam_start.z), 0.0, target.x - beam_start.x)
                    .normalize_or_zero();
                gizmos.line(beam_start, target, core);
                for off in [-1.8f32, -0.9, 0.9, 1.8] {
                    gizmos.line(beam_start + perp * off, target + perp * (off * 0.55), halo);
                    gizmos.line(beam_start + Vec3::Y * off, target + Vec3::Y * (off * 0.55), halo);
                }
                draw_terrain_ring(&mut gizmos, terrain, target.x, target.z, 24.0, 24, halo);
            } else if bkind == BeamKind::MicrowaveLaser {
                // Iconic Cybran Monkeylord Heavy Microwave Laser: searing white-crimson plasma beam!
                let core = Color::linear_rgb(10.0, 2.2, 2.8);
                let halo = Color::linear_rgb(8.5, 0.35, 0.85);
                let perp = Vec3::new(-(target.z - start.z), 0.0, target.x - start.x)
                    .normalize_or_zero();
                gizmos.line(start, target, core);
                for off in [-1.4f32, -0.7, 0.7, 1.4] {
                    gizmos.line(start + perp * off, target + perp * (off * 0.5), halo);
                    gizmos.line(start + Vec3::Y * off, target + Vec3::Y * (off * 0.5), halo);
                }
                draw_terrain_ring(&mut gizmos, terrain, target.x, target.z, 18.0, 20, halo);
            } else if matches!(bkind, BeamKind::TmdIntercept | BeamKind::SmdIntercept) {
                let laser_core = if bkind == BeamKind::SmdIntercept {
                    Color::linear_rgb(8.0, 6.2, 2.0)
                } else {
                    Color::linear_rgb(2.2, 6.2, 8.0)
                };
                let laser_halo = Color::linear_rgb(0.45, 3.6, 5.2);
                gizmos.line(start, target, laser_core);
                gizmos.line(start + Vec3::Y * 0.8, target, laser_halo);
                gizmos.line(start - Vec3::Y * 0.8, target, laser_halo);
            } else {
                // Faction-themed Forged Alliance nano-beams:
                // UEF = electric cyan, Cybran = blazing crimson, Aeon = radiant emerald, Seraphim = sun-gold!
                let col = match bkind {
                    BeamKind::Build => match u.faction {
                        Faction::Uef => Color::linear_rgb(0.45, 3.8 * night_boost, 4.4 * night_boost),
                        Faction::Cybran => Color::linear_rgb(4.6 * night_boost, 0.48, 0.85),
                        Faction::Aeon => Color::linear_rgb(0.42, 4.6 * night_boost, 1.85 * night_boost),
                        Faction::Seraphim => Color::linear_rgb(4.8 * night_boost, 3.5 * night_boost, 0.48),
                    },
                    BeamKind::Reclaim => Color::linear_rgb(4.0 * night_boost, 2.4 * night_boost, 0.35),
                    BeamKind::Repair => match u.faction {
                        Faction::Cybran => Color::linear_rgb(4.2, 1.4, 1.8),
                        Faction::Seraphim => Color::linear_rgb(4.4, 4.2, 0.9),
                        _ => Color::linear_rgb(0.42, 4.4, 1.45),
                    },
                    BeamKind::TmdIntercept
                    | BeamKind::SmdIntercept
                    | BeamKind::MicrowaveLaser
                    | BeamKind::PhasonLaser
                    | BeamKind::LightningStorm => {
                        Color::linear_rgb(2.2, 6.2, 8.0)
                    }
                };
                let t_anim = time.elapsed_secs() * 9.0 + u.id as f32;
                gizmos.line(start, target, col);
                for k in -2..=2 {
                    if k == 0 {
                        continue;
                    }
                    let spread = k as f32 * 2.6;
                    let jitter = (t_anim + k as f32 * 1.7).sin() * 1.6;
                    let fan_pt = target + Vec3::new(spread, jitter, (t_anim + k as f32).cos() * 2.4);
                    gizmos.line(start, fan_pt, col);
                }
            }
        }

        // Live SupCom glowing faction-themed holographic fabrication bay inside active Factories!
        if !use_icons && u.kind.is_factory() && u.build_progress >= 0.999 && u.factory_progress > 0.01 {
            let holo_col = match u.faction {
                Faction::Uef => Color::linear_rgb(0.35, 3.2 * night_boost, 4.4 * night_boost),
                Faction::Cybran => Color::linear_rgb(4.4 * night_boost, 0.45, 0.78),
                Faction::Aeon => Color::linear_rgb(0.38, 4.2 * night_boost, 1.8 * night_boost),
                Faction::Seraphim => Color::linear_rgb(4.6 * night_boost, 3.4 * night_boost, 0.48),
            };
            let prog = u.factory_progress.clamp(0.05, 1.0);
            let hr = 3.8;
            let hh = 4.8 * prog;
            let bay = Vec3::new(x, y + 2.4, z);
            // Twin overhead gantry crane nano-lathe emitters projecting down onto the hologram!
            let t_scan = (time.elapsed_secs() * 5.0).sin() * hr;
            let scan_pt = bay + Vec3::new(t_scan, hh, (time.elapsed_secs() * 3.7).cos() * hr);
            gizmos.line(Vec3::new(x - 4.5, y + 10.2, z), scan_pt, holo_col);
            gizmos.line(Vec3::new(x + 4.5, y + 10.2, z), scan_pt, holo_col);
            // Rising glowing wireframe box representing the unit being fabricated.
            let b0 = bay + Vec3::new(-hr, 0.0, -hr);
            let b1 = bay + Vec3::new(hr, 0.0, -hr);
            let b2 = bay + Vec3::new(hr, 0.0, hr);
            let b3 = bay + Vec3::new(-hr, 0.0, hr);
            let t0 = b0 + Vec3::new(0.0, hh, 0.0);
            let t1 = b1 + Vec3::new(0.0, hh, 0.0);
            let t2 = b2 + Vec3::new(0.0, hh, 0.0);
            let t3 = b3 + Vec3::new(0.0, hh, 0.0);
            for (a, b) in [
                (b0, b1), (b1, b2), (b2, b3), (b3, b0),
                (t0, t1), (t1, t2), (t2, t3), (t3, t0),
                (b0, t0), (b1, t1), (b2, t2), (b3, t3),
            ] {
                gizmos.line(a, b, holo_col);
            }
        }

        // Glowing terrain perimeter ring for all visible active Energy Shield Domes (readable even from orbit!).
        if u.shield_active && u.shield_radius > 1.0 {
            let sh_ratio = (u.shield_hp / u.shield_max_hp.max(1.0)).clamp(0.0, 1.0);
            let ring_col = if sh_ratio > 0.35 {
                Color::srgba(0.24, 0.88, 1.0, if use_icons { 0.85 } else { 0.62 })
            } else {
                Color::srgba(1.0, 0.52, 0.22, 0.82)
            };
            draw_terrain_ring(&mut gizmos, terrain, x, z, u.shield_radius, 48, ring_col);
        }

        if !use_icons {
            // Health bar above damaged or selected units (rotating 3D turret meshes now replace line barrels!).
            let hp_ratio = (u.hp / u.max_hp.max(1.0)).clamp(0.0, 1.0);
            if hp_ratio < 0.995 || sel.selected.contains(&u.id) {
                let bar_w = (u.radius * 2.2).clamp(6.0, 26.0);
                let bar_y = y + h + 3.5;
                let left = Vec3::new(x - bar_w * 0.5, bar_y, z);
                let right = Vec3::new(x + bar_w * 0.5, bar_y, z);
                let fill_end = left.lerp(right, hp_ratio);
                let hp_col = if hp_ratio > 0.6 {
                    Color::srgb(0.22, 0.95, 0.42)
                } else if hp_ratio > 0.3 {
                    Color::srgb(0.98, 0.82, 0.18)
                } else {
                    Color::srgb(0.98, 0.22, 0.20)
                };
                gizmos.line(left, fill_end, hp_col);
                if hp_ratio < 0.999 {
                    gizmos.line(fill_end, right, Color::srgba(0.15, 0.15, 0.18, 0.8));
                }
            }

            // Cyan Energy Shield HP bar above Shield Generators!
            if u.shield_max_hp > 0.0 && u.build_progress >= 0.999 {
                let sh_ratio = (u.shield_hp / u.shield_max_hp.max(1.0)).clamp(0.0, 1.0);
                if sh_ratio < 0.995 || !u.shield_active || sel.selected.contains(&u.id) {
                    let bar_w = (u.radius * 2.4).clamp(12.0, 28.0);
                    let bar_y = y + h + 5.2;
                    let left = Vec3::new(x - bar_w * 0.5, bar_y, z);
                    let right = Vec3::new(x + bar_w * 0.5, bar_y, z);
                    let fill_end = left.lerp(right, sh_ratio);
                    let sh_col = if u.shield_active {
                        Color::linear_rgb(0.45, 3.2, 4.4)
                    } else {
                        Color::srgba(1.0, 0.45, 0.20, 0.92)
                    };
                    if sh_ratio > 0.01 {
                        gizmos.line(left, fill_end, sh_col);
                    }
                    if sh_ratio < 0.999 {
                        gizmos.line(fill_end, right, Color::srgba(0.12, 0.18, 0.24, 0.85));
                    }
                }
            }

            // Strategic Nuke warhead / SMD Interceptor stock pips + charge progress bar!
            if let Some((max_s, _, _, _)) = u.kind.silo_ammo_spec() {
                if u.build_progress >= 0.999 {
                    let pip_y = y + h + 5.8;
                    let step_w = 3.8f32;
                    let total_w = (max_s.saturating_sub(1)) as f32 * step_w;
                    let fill_col = if matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss) {
                        Color::linear_rgb(6.2, 2.2, 0.45)
                    } else {
                        Color::linear_rgb(0.65, 4.2, 5.6)
                    };
                    for s in 0..max_s {
                        let px = x - total_w * 0.5 + s as f32 * step_w;
                        let c = if s < u.nuke_stock {
                            fill_col
                        } else {
                            Color::srgba(0.22, 0.24, 0.28, 0.75)
                        };
                        gizmos.line(Vec3::new(px - 1.2, pip_y, z), Vec3::new(px + 1.2, pip_y, z), c);
                    }
                    if u.nuke_stock < max_s && u.nuke_charge > 0.01 {
                        let bar_w = 18.0f32;
                        let left = Vec3::new(x - bar_w * 0.5, pip_y + 1.8, z);
                        let right = Vec3::new(x + bar_w * 0.5, pip_y + 1.8, z);
                        gizmos.line(left, left.lerp(right, u.nuke_charge.clamp(0.0, 1.0)), fill_col);
                    }
                }
            }

            // Golden amber Upgrade progress bar + shimmer ring on structures upgrading to T2/T3!
            if u.upgrade_progress > 0.001 {
                let prog = u.upgrade_progress.clamp(0.0, 1.0);
                let bar_w = (u.radius * 2.4).clamp(14.0, 32.0);
                let bar_y = y + h + 6.2;
                let left = Vec3::new(x - bar_w * 0.5, bar_y, z);
                let right = Vec3::new(x + bar_w * 0.5, bar_y, z);
                let fill_end = left.lerp(right, prog);
                gizmos.line(left, fill_end, Color::linear_rgb(4.5, 3.1, 0.45));
                gizmos.line(fill_end, right, Color::srgba(0.20, 0.16, 0.10, 0.85));
                draw_terrain_ring(
                    &mut gizmos,
                    terrain,
                    x,
                    z,
                    u.radius + 3.0 + 1.5 * pulse,
                    24,
                    Color::linear_rgb(4.2, 2.8, 0.35),
                );
            }

            // Cargo occupancy pips above loaded C-6 Courier Air Transports!
            if u.cargo_capacity > 0 && (u.cargo_count > 0 || sel.selected.contains(&u.id)) {
                let cap = u.cargo_capacity as usize;
                let step_w = 2.4f32;
                let total_w = (cap.saturating_sub(1)) as f32 * step_w;
                let pip_y = y + h + 5.6;
                for slot in 0..cap {
                    let px = x - total_w * 0.5 + slot as f32 * step_w;
                    let col = if (slot as u8) < u.cargo_count {
                        Color::linear_rgb(0.85, 3.4, 4.4)
                    } else {
                        Color::srgba(0.22, 0.28, 0.34, 0.7)
                    };
                    gizmos.line(Vec3::new(px - 0.7, pip_y, z), Vec3::new(px + 0.7, pip_y, z), col);
                }
            }

            // Shield strength bar floating cleanly above HP bar for active/selected shielded units!
            if u.shield_max_hp > 1.0 && (u.shield_hp < u.shield_max_hp * 0.999 || sel.selected.contains(&u.id)) {
                let sh_ratio = (u.shield_hp / u.shield_max_hp).clamp(0.0, 1.0);
                let bar_w = (u.radius * 2.2).clamp(11.0, 30.0);
                let bar_y = y + h + 5.1;
                let right_dir = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin());
                let left = Vec3::new(x, bar_y, z) - right_dir * (bar_w * 0.5);
                let right = Vec3::new(x, bar_y, z) + right_dir * (bar_w * 0.5);
                let fill_end = left.lerp(right, sh_ratio);
                let sh_col = if u.shield_active {
                    Color::linear_rgb(0.45, 3.2, 5.2)
                } else {
                    Color::srgba(0.42, 0.24, 0.30, 0.85)
                };
                gizmos.line(left, fill_end, sh_col);
                gizmos.line(fill_end, right, Color::srgba(0.10, 0.16, 0.24, 0.80));
            }

            // Amber dashed ring & pause bars above paused factories so economy pauses read at a glance!
            if u.factory_paused && u.team == 0 {
                let p_y = y + h + 6.8;
                let right_dir = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin());
                let amber = Color::linear_rgb(4.6, 2.2, 0.35);
                for side in [-1.0f32, 1.0] {
                    let c = Vec3::new(x, p_y, z) + right_dir * (side * 1.6);
                    gizmos.line(c - Vec3::Y * 1.4, c + Vec3::Y * 1.4, amber);
                }
            }

            // Classic SupCom golden Veterancy 4-point stars (1–5 stars, camera-aligned) floating above veteran units!
            if u.vet_level > 0 {
                let stars = u.vet_level.min(5) as usize;
                let star_y = y + h + 6.4;
                let step_w = 2.8f32;
                let total_w = (stars.saturating_sub(1) as f32) * step_w;
                let right_dir = Vec3::new(cam.yaw.cos(), 0.0, -cam.yaw.sin());
                let gold = Color::linear_rgb(4.8, 3.6, 0.55);
                for s in 0..stars {
                    let c = Vec3::new(x, star_y, z) + right_dir * (-total_w * 0.5 + s as f32 * step_w);
                    let r_h = right_dir * 1.05;
                    let r_v = Vec3::Y * 1.15;
                    gizmos.line(c - r_v, c + r_v, gold);
                    gizmos.line(c - r_h, c + r_h, gold);
                    gizmos.line(c - r_h * 0.55 - r_v * 0.55, c + r_h * 0.55 + r_v * 0.55, gold);
                    gizmos.line(c - r_h * 0.55 + r_v * 0.55, c + r_h * 0.55 - r_v * 0.55, gold);
                }
            }

            // Iconic SupCom HDR glowing cyan build hologram cage + rising laser scan plane!
            if u.build_progress < 0.999 {
                let r = u.radius;
                let col = Color::linear_rgb(0.28, 2.2, 3.2);
                let scan_col = Color::linear_rgb(0.75, 4.5, 5.2);
                let p = Vec3::new(x, y + 0.5, z);
                let b0 = p + Vec3::new(-r, 0.0, -r);
                let b1 = p + Vec3::new(r, 0.0, -r);
                let b2 = p + Vec3::new(r, 0.0, r);
                let b3 = p + Vec3::new(-r, 0.0, r);
                let t0 = b0 + Vec3::new(0.0, h, 0.0);
                let t1 = b1 + Vec3::new(0.0, h, 0.0);
                let t2 = b2 + Vec3::new(0.0, h, 0.0);
                let t3 = b3 + Vec3::new(0.0, h, 0.0);
                for (a, b) in [
                    (b0, b1),
                    (b1, b2),
                    (b2, b3),
                    (b3, b0),
                    (t0, t1),
                    (t1, t2),
                    (t2, t3),
                    (t3, t0),
                    (b0, t0),
                    (b1, t1),
                    (b2, t2),
                    (b3, t3),
                ] {
                    gizmos.line(a, b, col);
                }
                let scan_h = ((time.elapsed_secs() * 1.4 + u.id as f32 * 0.37).fract()) * h;
                let s0 = b0 + Vec3::new(0.0, scan_h, 0.0);
                let s1 = b1 + Vec3::new(0.0, scan_h, 0.0);
                let s2 = b2 + Vec3::new(0.0, scan_h, 0.0);
                let s3 = b3 + Vec3::new(0.0, scan_h, 0.0);
                for (a, b) in [(s0, s1), (s1, s2), (s2, s3), (s3, s0)] {
                    gizmos.line(a, b, scan_col);
                }
            }
        }
    }

    // Subtle SupCom glowing Adjacency Link beams connecting completed adjacent structures on Player 0's base!
    if cam.distance < StrategicCamera::ICON_LOD_DISTANCE && !runner.spectator {
        for (a, b, ak) in runner.world.collect_adjacency_links(0) {
            let pa = Vec3::from_array(a);
            let pb = Vec3::from_array(b);
            let col = match ak {
                AdjacencyKind::MassOutput => Color::srgba(0.24, 0.98, 0.56, 0.62),
                AdjacencyKind::EnergyOutput => Color::srgba(1.00, 0.84, 0.24, 0.62),
                AdjacencyKind::EnergyDiscount => Color::srgba(0.24, 0.88, 1.00, 0.56),
            };
            gizmos.line(pa, pb, col);
        }
    }

    // Expanding concentric white-cyan water ripples on lake splashes & wading units!
    for rp in &runner.active_ripples {
        let t = (rp.age / rp.lifetime).clamp(0.0, 1.0);
        let fade = (1.0 - t) * (1.0 - t);
        let col = Color::srgba(0.76, 0.92, 1.0, fade * 0.78);
        let r_outer = rp.max_radius * (0.18 + 0.82 * t.sqrt());
        let segs = 20usize;
        let step = std::f32::consts::TAU / segs as f32;
        let wy = WATER_LEVEL_M + 0.22;
        for mult in [1.0f32, 0.62] {
            let r = r_outer * mult;
            let mut prev = Vec3::new(rp.pos_xz.x + r, wy, rp.pos_xz.y);
            for s in 1..=segs {
                let ang = s as f32 * step;
                let next = Vec3::new(
                    rp.pos_xz.x + ang.cos() * r,
                    wy,
                    rp.pos_xz.y + ang.sin() * r,
                );
                gizmos.line(prev, next, col);
                prev = next;
            }
        }
    }
}

#[inline]
pub fn draw_terrain_ring(
    gizmos: &mut Gizmos,
    terrain: &sim_core::TerrainMap,
    cx: f32,
    cz: f32,
    radius: f32,
    segments: usize,
    color: Color,
) {
    let step = std::f32::consts::TAU / segments as f32;
    let mut prev: Option<Vec3> = None;
    for s in 0..=segments {
        let ang = s as f32 * step;
        let px = (cx + ang.cos() * radius).clamp(0.0, DEFAULT_MAP_SIZE_M as f32 - 1.0);
        let pz = (cz + ang.sin() * radius).clamp(0.0, DEFAULT_MAP_SIZE_M as f32 - 1.0);
        let py = terrain.sample_height_f32(px, pz).max(WATER_LEVEL_M) + 4.5;
        let cur = Vec3::new(px, py, pz);
        if let Some(p) = prev {
            gizmos.line(p, cur, color);
        }
        prev = Some(cur);
    }
}

/// Continuously drives the procedural adaptive soundtrack's faction theme, mood & combat intensity!
pub fn update_adaptive_music(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    runner: Res<SimRunner>,
    audio: Res<AudioEngine>,
    mut smooth_intensity: Local<f32>,
) {
    // Allow toggling music with [F7] even while sitting in the Lobby or Pause Menu!
    if (lobby.in_lobby || pause.open) && keys.just_pressed(KeyCode::F7) {
        audio.toggle_music_mute();
    }

    let dt = time.delta_secs().clamp(0.001, 0.1);
    let faction = if lobby.in_lobby {
        lobby.player_faction
    } else {
        runner.world.factions[runner.viewer_team() as usize]
    };

    if lobby.in_lobby {
        *smooth_intensity += (0.16 - *smooth_intensity) * (dt * 1.5).min(1.0);
        audio.set_music_state(faction, MusicMood::Lobby, *smooth_intensity, false);
        audio.set_ambience(0.0, 0.0);
        return;
    }

    if let Some(winner) = runner.world.winner {
        let mood = if runner.spectator || runner.world.are_allies(0, winner) {
            MusicMood::Victory
        } else {
            MusicMood::Defeat
        };
        let tgt = if mood == MusicMood::Victory { 0.34 } else { 0.04 };
        *smooth_intensity += (tgt - *smooth_intensity) * (dt * 1.2).min(1.0);
        audio.set_music_state(faction, mood, *smooth_intensity, pause.open);
        audio.set_ambience(0.0, 0.0);
        return;
    }

    // Measure live combat action across the battlefield to drive seamless 5-layer soundtrack dynamics!
    let mut in_combat_units = 0usize;
    let mut live_experimentals = 0usize;
    for i in 0..runner.world.ids.len() {
        if runner.world.in_combat[i] {
            in_combat_units += 1;
        }
        if runner.world.kinds[i].is_experimental()
            && runner.world.build_progress[i] >= sim_core::Fx::ONE
        {
            live_experimentals += 1;
        }
    }
    let proj_count = runner.world.projectiles.len();
    let exp_flashes = runner.active_explosions.len();

    let mut raw = (in_combat_units as f32 / 26.0) * 0.56
        + (proj_count as f32 / 28.0) * 0.28
        + (exp_flashes as f32 / 14.0) * 0.26;
    if live_experimentals > 0 {
        raw = raw.max(0.28) + (live_experimentals.min(3) as f32) * 0.10;
    }
    if runner.world.survival.active && runner.world.survival.wave >= 8 {
        raw = raw.max(0.55);
    }
    if runner.nuke_alert_timer > 0.0 {
        raw = 1.0;
    }
    let target = raw.clamp(0.0, 1.0);
    // Responsive rise into battle, gentle lingering cool-down after clashes subside.
    let rate = if target > *smooth_intensity { 0.95 } else { 0.24 };
    *smooth_intensity += (target - *smooth_intensity) * (dt * rate).min(1.0);
    let paused_any = pause.open || runner.paused;
    audio.set_music_state(faction, MusicMood::Match, *smooth_intensity, paused_any);
    // Live spatial ambient soundscape: distant artillery rumble scales with live battle intensity;
    // subtle industrial hum rises when structures/shields are online!
    let active_structures = runner
        .snapshot
        .iter()
        .filter(|u| u.kind.is_factory() || u.shield_active)
        .count();
    let base_hum = if paused_any {
        0.0
    } else {
        (active_structures as f32 / 8.0).clamp(0.0, 1.0)
    };
    let combat_rumble = if paused_any {
        0.0
    } else {
        (*smooth_intensity * 0.85).clamp(0.0, 1.0)
    };
    audio.set_ambience(combat_rumble, base_hum);
}

/// Project active floating `+Mass` / `+Energy` reclaim callouts to crisp fading screen-space labels!
pub fn update_reclaim_popups_ui(
    lobby: Res<LobbyState>,
    runner: Res<SimRunner>,
    cam_q: Query<(&StrategicCamera, &Camera, &GlobalTransform)>,
    mut labels_q: Query<(
        &ReclaimPopupLabel,
        &mut Node,
        &mut Text,
        &mut TextColor,
        &mut Visibility,
    )>,
) {
    let Ok((rig, camera, global_tf)) = cam_q.get_single() else {
        return;
    };
    let show_any = !lobby.in_lobby && rig.distance < StrategicCamera::ICON_LOD_DISTANCE;
    for (slot, mut node, mut text, mut color, mut vis) in labels_q.iter_mut() {
        if !show_any {
            *vis = Visibility::Hidden;
            continue;
        }
        if let Some(pop) = runner.active_reclaim_popups.get(slot.0) {
            if let Ok(vp) = camera.world_to_viewport(global_tf, pop.pos) {
                let alpha = (1.0 - pop.age / pop.lifetime).clamp(0.0, 1.0);
                node.left = Val::Px(vp.x - 22.0);
                node.top = Val::Px(vp.y - 10.0);
                if pop.mass > 0 && pop.energy > 0 {
                    **text = format!("+{}M +{}E", pop.mass, pop.energy);
                    *color = TextColor(Color::srgba(0.38, 1.0, 0.62, alpha));
                } else if pop.mass > 0 {
                    **text = format!("+{}M", pop.mass);
                    *color = TextColor(Color::srgba(0.28, 1.0, 0.56, alpha));
                } else {
                    **text = format!("+{}E", pop.energy);
                    *color = TextColor(Color::srgba(1.0, 0.86, 0.28, alpha));
                }
                *vis = Visibility::Visible;
                continue;
            }
        }
        *vis = Visibility::Hidden;
    }
}

pub fn update_hud(
    time: Res<Time>,
    runner: Res<SimRunner>,
    sel: Res<SelectionState>,
    audio: Res<AudioEngine>,
    weather: Res<WeatherState>,
    cam_q: Query<&StrategicCamera>,
    mut hud_q: Query<&mut Text, With<HudText>>,
    mut smoothed_fps: Local<f32>,
) {
    let (Ok(cam), Ok(mut text)) = (cam_q.get_single(), hud_q.get_single_mut()) else {
        return;
    };
    let dt = time.delta_secs().max(0.0001);
    let inst_fps = (1.0 / dt).clamp(0.0, 999.9);
    if *smoothed_fps <= 0.1 {
        *smoothed_fps = inst_fps;
    } else {
        let alpha = (dt * 6.0).clamp(0.02, 0.35);
        *smoothed_fps += (inst_fps - *smoothed_fps) * alpha;
    }
    let fps = *smoothed_fps;
    let lod = if cam.distance >= StrategicCamera::ICON_LOD_DISTANCE {
        "Strategic Icons"
    } else {
        "3D Meshes"
    };
    let status = if runner.paused {
        "PAUSED".to_string()
    } else if runner.last_tick_ms < 100.0 {
        format!("{:.2}x (+0 simspeed)", runner.speed_mult)
    } else {
        format!("{:.2}x (LAG)", runner.speed_mult)
    };
    let fog_tag = if runner.fog_enabled {
        let v = runner.viewer_team() as usize;
        if runner.world.intels[v].radar_online {
            "ON"
        } else {
            "ON (NO RADAR)"
        }
    } else {
        "OFF"
    };
    let ai_tag = match runner.ai_difficulty {
        Some(AiDifficulty::Easy) => "Easy",
        Some(AiDifficulty::Normal) => "Normal",
        Some(AiDifficulty::Hard) => "Hard",
        None => "OFF",
    };
    let secs = runner.world.tick / SIM_HZ as u64;
    let mins = secs / 60;
    let rem_secs = secs % 60;
    let replay_note = runner
        .replay_saved_msg
        .as_deref()
        .map(|m| format!("\n{}", m))
        .unwrap_or_default();

    let audio_tag = if !audio.is_available() {
        "N/A".to_string()
    } else if audio.is_muted() {
        "MUTED".to_string()
    } else {
        format!("{}%", (audio.volume() * 100.0).round() as i32)
    };
    let music_tag = if !audio.is_available() {
        "N/A".to_string()
    } else if audio.is_muted() || audio.is_music_muted() {
        "OFF".to_string()
    } else {
        format!(
            "{}% {}",
            (audio.music_volume() * 100.0).round() as i32,
            music_intensity_label(audio.music_mood(), audio.music_intensity())
        )
    };

    let spec_tag = if let Some(ref pb) = runner.replay_playback {
        let tot = pb.log.final_tick / SIM_HZ as u64;
        format!(" | REPLAY ({:02}:{:02})", tot / 60, tot % 60)
    } else if runner.spectator && !runner.is_battle_mode {
        " | SPECTATOR".to_string()
    } else {
        String::new()
    };
    let mods_tag = runner.world.mods.hud_badge();

    let nuke_note = if runner.nuke_alert_timer > 0.0 {
        "\n!!! STRATEGIC NUCLEAR LAUNCH DETECTED !!!"
    } else {
        ""
    };

    let survival_note = if runner.world.survival.active {
        let surv = runner.world.survival;
        let hostiles = runner.world.teams.iter().filter(|&&t| t != 0).count();
        if surv.wave == 0 {
            let rem = surv.next_wave_tick.saturating_sub(runner.world.tick) / SIM_HZ as u64;
            format!(
                "\nSURVIVAL PREP - Wave 1/{} in {:02}:{:02} (Build your defenses!)",
                surv.max_waves,
                rem / 60,
                rem % 60
            )
        } else if surv.wave < surv.max_waves {
            let rem = surv.next_wave_tick.saturating_sub(runner.world.tick) / SIM_HZ as u64;
            format!(
                "\nSURVIVAL WAVE {}/{}: {} | Hostiles: {} | Next Wave: {:02}:{:02}",
                surv.wave,
                surv.max_waves,
                SurvivalState::wave_title(surv.wave),
                hostiles,
                rem / 60,
                rem % 60
            )
        } else {
            format!(
                "\nFINAL WAVE {}/{}: {} | Remaining Hostiles: {} - CLEAR TO WIN!",
                surv.wave,
                surv.max_waves,
                SurvivalState::wave_title(surv.wave),
                hostiles
            )
        }
    } else {
        String::new()
    };

    let biome_suffix = if runner.biome != BiomeTheme::Temperate {
        format!(" [{}]", runner.biome.short_tag())
    } else {
        String::new()
    };
    let map_label = if runner.world.terrain.preset.is_procedural() {
        format!(
            "{} (#{}){}",
            runner.world.terrain.preset.label(),
            runner.map_seed,
            biome_suffix
        )
    } else {
        format!("{}{}", runner.world.terrain.preset.label(), biome_suffix)
    };

    **text = format!(
        "[{:02}:{:02}] {} - {}{}{} | Cap {} | AI {}{}\n\
         FPS: {:>5.1} | Units: {} | Proj: {} | Sel: {} | LOD: {} | Sky[F6]: {}\n\
         Tick: {:>6} | Sim: {:>5.2}ms | Speed: {} | Fog[F2]: {} | Sfx[M]: {} | Music[F7]: {}\n\
         Esc=Menu | Bksp=Alert | F9=Save | F5=Replay | F10=Lobby | F12=Shot | Tab=Eng | ,=ACU{}{}{}",
        mins,
        rem_secs,
        map_label,
        runner.world.game_mode.label(),
        spec_tag,
        mods_tag,
        runner.world.unit_cap,
        ai_tag,
        if runner.paused { " [PAUSED]" } else { "" },
        fps,
        runner.world.unit_count(),
        runner.projectiles.len(),
        sel.selected.len(),
        lod,
        weather.preset.label(),
        runner.world.tick,
        runner.last_tick_ms,
        status,
        fog_tag,
        audio_tag,
        music_tag,
        survival_note,
        replay_note,
        nuke_note,
    );
}
