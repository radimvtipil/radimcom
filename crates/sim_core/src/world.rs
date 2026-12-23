use crate::blueprint::{
    AcuUpgrade, Faction, ProjectileKind, SacuPreset, TargetLayer, UnitBlueprint, UnitKind,
    WeaponBlueprint,
};
use crate::combat::{
    spawn_ballistic_projectile, ExplosionEvent, Projectile, ReclaimPopupEvent, RenderProjectile,
    TacticalAlertEvent, TacticalAlertKind, WeaponFireEvent,
};
use crate::command::{BeamKind, CommandKind, EntityId, PlayerCommand, TeamId, UnitOrder};
use crate::economy::TeamEconomy;
use crate::fixed::{Fx, Vec2Fx};
use crate::intel::{IntelState, TeamIntel};
use crate::pathfinding::{cliff_avoidance_domain, FlowFieldCache};
use crate::rng::SimRng;
use crate::spatial::SpatialGrid;
use crate::terrain::{
    DepositKind, MapPreset, NavDomain, PropKind, ReclaimProp, TerrainMap, MAP_SIZE_M,
    WATER_LEVEL_FX, WATER_LEVEL_M_F32,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Simulation runs at a fixed 10 Hz (100 ms per tick), matching Supreme Commander's core cadence.
pub const SIM_HZ: u32 = 10;
pub const TICK_DT: Fx = Fx::from_ratio(1, SIM_HZ as i64);

/// Default map size: 10,240 m × 10,240 m (10.24 km × 10.24 km up to 8-Player maps!).
pub const DEFAULT_MAP_SIZE_M: i64 = MAP_SIZE_M;
pub const MAX_PLAYERS: usize = 8;
/// Maximum simultaneous reclaimable Wrecks per active player (e.g. 4P -> 200, 8P -> 400).
pub const WRECKS_PER_PLAYER_CAP: usize = 50;
/// SupCom-style per-player unit cap preventing runaway entity/draw-call bloat in long matches.
pub const MAX_UNITS_PER_PLAYER: usize = 500;
/// Classic SupCom ACU Overcharge parameters (Energy cost, range, cooldown @ 10 Hz).
pub const OVERCHARGE_ENERGY_COST: i64 = 1500;
pub const OVERCHARGE_RANGE_M: i64 = 160;
pub const OVERCHARGE_COOLDOWN_TICKS: u16 = 50;

/// Classic Supreme Commander structure adjacency bonus category.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AdjacencyKind {
    /// Mass Storage adjacent to Mex or Mass Fabricator (+12.5% Mass output per storage, up to +50%).
    MassOutput,
    /// Energy Storage adjacent to Power Generator or Hydro (+12.5% Energy output per storage, up to +50%).
    EnergyOutput,
    /// Power Generator or Hydro adjacent to Factory / Shield / Mass Fab / Radar / Artillery / Silo (up to -50% Energy cost).
    EnergyDiscount,
}

#[inline]
fn is_mex_kind(k: UnitKind) -> bool {
    matches!(
        k,
        UnitKind::MassExtractor | UnitKind::T2MassExtractor | UnitKind::T3MassExtractor
    )
}

#[inline]
fn is_pgen_or_hydro(k: UnitKind) -> bool {
    matches!(
        k,
        UnitKind::PowerGenerator
            | UnitKind::T2PowerGenerator
            | UnitKind::T3PowerGenerator
            | UnitKind::HydroPlant
    )
}

#[inline]
fn pgen_energy_discount_pct(k: UnitKind) -> i64 {
    match k {
        UnitKind::PowerGenerator => 10,
        UnitKind::T2PowerGenerator | UnitKind::HydroPlant => 18,
        UnitKind::T3PowerGenerator => 25,
        _ => 0,
    }
}

#[inline]
fn receives_energy_adjacency(k: UnitKind) -> bool {
    k.is_factory()
        || k.is_mass_fabricator()
        || matches!(
            k,
            UnitKind::ShieldGenerator
                | UnitKind::T3HeavyShield
                | UnitKind::Radar
                | UnitKind::Sonar
                | UnitKind::OmniSensor
                | UnitKind::T2Artillery
                | UnitKind::T3HeavyArtillery
                | UnitKind::Mavor
                | UnitKind::NukeSilo
                | UnitKind::AntiNuke
                | UnitKind::YolonaOss
                | UnitKind::NovaxCenter
                | UnitKind::QuantumGateway
        )
}

/// Returns the SupCom adjacency bonus type and maximum center-to-center distance (meters)
/// if structures `a` and `b` grant an adjacency bonus to one another.
pub fn adjacency_link_spec(a: UnitKind, b: UnitKind) -> Option<(AdjacencyKind, i64)> {
    let sum_r = a.blueprint().radius.floor_int() + b.blueprint().radius.floor_int();
    let max_dist = (sum_r + 16).clamp(30, 48);
    if (a == UnitKind::MassStorage && (is_mex_kind(b) || b.is_mass_fabricator()))
        || ((is_mex_kind(a) || a.is_mass_fabricator()) && b == UnitKind::MassStorage)
    {
        Some((AdjacencyKind::MassOutput, max_dist))
    } else if (a == UnitKind::EnergyStorage && is_pgen_or_hydro(b))
        || (is_pgen_or_hydro(a) && b == UnitKind::EnergyStorage)
    {
        Some((AdjacencyKind::EnergyOutput, max_dist))
    } else if (is_pgen_or_hydro(a) && receives_energy_adjacency(b))
        || (receives_energy_adjacency(a) && is_pgen_or_hydro(b))
    {
        Some((AdjacencyKind::EnergyDiscount, max_dist))
    } else {
        None
    }
}

/// Supported Skirmish & Showcase match configurations (up to 8 Players!).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GameMode {
    /// Classic 1v1 Duel (NW Blue vs SE Red).
    #[default]
    Skirmish1v1,
    /// 2v2 Team Battle (NW Blue + SW Emerald vs SE Red + NE Gold, with shared ally intel!).
    Skirmish2v2,
    /// 4-Way Free-For-All (Blue vs Red vs Emerald vs Gold).
    FreeForAll4P,
    /// Massive 4v4 Team Battle (West Team 0/2/4/6 vs East Team 1/3/5/7, shared ally intel!).
    Skirmish4v4,
    /// 8-Way Free-For-All across all 8 starting positions!
    FreeForAll8P,
    /// 12-Wave Escalating 4-Faction Survival Defense (defend your base from T1 -> T4 waves!).
    Survival,
    /// Instant 200 vs 200 center-arena battle showcase.
    BattleShowcase,
}

impl GameMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Skirmish1v1 => "1v1 Duel",
            Self::Skirmish2v2 => "2v2 Team Battle",
            Self::FreeForAll4P => "4-Player FFA",
            Self::Skirmish4v4 => "4v4 Team Battle",
            Self::FreeForAll8P => "8-Player FFA",
            Self::Survival => "Survival (12 Waves)",
            Self::BattleShowcase => "400-Unit Battle",
        }
    }
}

/// Classic SupCom / FAF Resource Multiplier Mod (`1x`, `2x`, or `10x` Mass & Energy income!).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ResourceMod {
    #[default]
    Standard1x,
    Resources2x,
    Resources10x,
}

impl ResourceMod {
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "1" | "1x" | "standard" | "normal" => Some(Self::Standard1x),
            "2" | "2x" => Some(Self::Resources2x),
            "10" | "10x" => Some(Self::Resources10x),
            _ => None,
        }
    }

    #[inline]
    pub fn income_mult(self) -> i64 {
        match self {
            Self::Standard1x => 1,
            Self::Resources2x => 2,
            Self::Resources10x => 10,
        }
    }

    /// Scales starting & structural storage capacity so 2x/10x income can actually be buffered.
    #[inline]
    pub fn storage_mult(self) -> i64 {
        match self {
            Self::Standard1x => 1,
            Self::Resources2x => 2,
            Self::Resources10x => 5,
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Standard1x => "1x",
            Self::Resources2x => "2x RES",
            Self::Resources10x => "10x RES",
        }
    }
}

/// Optional Lobby gameplay mods applied deterministically across all players and AIs.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GameMods {
    /// Multiplies Mass & Energy generation from ACUs, Mexes, Adjacency, Hydro, and Power Generators.
    pub resource_mult: ResourceMod,
    /// Classic "Nothing But Time" mod: all construction, production, upgrades, and nukes cost 0 Mass & 0 Energy!
    pub nothing_but_time: bool,
    /// Doubles Build Power of all Engineers, ACUs, Factories, Upgrades, and Silo Warhead loading.
    pub build_power_2x: bool,
}

impl GameMods {
    pub fn is_vanilla(&self) -> bool {
        self.resource_mult == ResourceMod::Standard1x && !self.nothing_but_time && !self.build_power_2x
    }

    /// Compact HUD tag (empty when playing vanilla 1x rules).
    pub fn hud_badge(&self) -> String {
        if self.is_vanilla() {
            return String::new();
        }
        let mut parts: Vec<&'static str> = Vec::new();
        if self.resource_mult != ResourceMod::Standard1x {
            parts.push(self.resource_mult.short_tag());
        }
        if self.nothing_but_time {
            parts.push("FREE ECO");
        }
        if self.build_power_2x {
            parts.push("2x BP");
        }
        format!(" | Mods: {}", parts.join(" + "))
    }

    /// Human-readable summary line for the Lobby roster box.
    pub fn lobby_summary(&self) -> String {
        if self.is_vanilla() {
            return "Standard 1x Economy".to_string();
        }
        let mut parts: Vec<&'static str> = Vec::new();
        match self.resource_mult {
            ResourceMod::Standard1x => {}
            ResourceMod::Resources2x => parts.push("2x Resources (2x Income & Storage)"),
            ResourceMod::Resources10x => parts.push("10x Resources (10x Income & 5x Storage)"),
        }
        if self.nothing_but_time {
            parts.push("Nothing But Time (0 Mass/Energy Cost)");
        }
        if self.build_power_2x {
            parts.push("2x Build Power");
        }
        parts.join("  •  ")
    }
}

/// Read-only snapshot of an entity for the renderer (interpolated between ticks).
#[derive(Copy, Clone, Debug)]
pub struct RenderUnit {
    pub id: EntityId,
    pub team: TeamId,
    pub faction: Faction,
    pub kind: UnitKind,
    pub prev_pos: [f32; 3],
    pub pos: [f32; 3],
    pub facing: [f32; 2],
    pub turret_dir: [f32; 2],
    /// Smooth aircraft banking roll angle in radians (`0.0` for ground units/structures).
    pub bank: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub build_progress: f32,
    /// Visibility from Team 0 (player) perspective.
    pub intel: IntelState,
    pub beam: Option<([f32; 3], BeamKind)>,
    pub factory_rally: Option<[f32; 3]>,
    pub factory_queue_len: u16,
    pub factory_repeat: bool,
    pub factory_paused: bool,
    pub factory_progress: f32,
    pub cargo_count: u8,
    pub cargo_capacity: u8,
    /// Classic SupCom Unit Veterancy rank (0..=5 stars) & total kills.
    pub vet_level: u8,
    pub kills: u16,
    /// True when this ACU has Energy >= 1500 and Overcharge cooldown is ready!
    pub overcharge_ready: bool,
    /// Energy Shield state (for T2 SD-Pulse Shield Generators).
    pub shield_hp: f32,
    pub shield_max_hp: f32,
    pub shield_radius: f32,
    pub shield_active: bool,
    /// `0.0..1.0` while upgrading in-place (T1 Mex/Factory -> T2, or ACU Enhancement).
    pub upgrade_progress: f32,
    /// Installed ACU Enhancement bitmask (`AcuUpgrade::bit()`).
    pub acu_upgrades: u8,
    /// Currently installing ACU Enhancement (if any).
    pub acu_upgrading: Option<AcuUpgrade>,
    /// Currently installing SACU Specialization Preset (if any).
    pub sacu_upgrading: Option<SacuPreset>,
    /// Loaded Strategic Nukes (NukeSilo) or Anti-Nuke Interceptors (AntiNuke).
    pub nuke_stock: u8,
    /// `0.0..1.0` build progress toward the next Strategic Nuke or SMD Interceptor.
    pub nuke_charge: f32,
    /// True if currently concealed from enemy Radar by a Cybran Stealth Field (Vision/Omni still reveals!).
    pub radar_stealthed: bool,
    /// Active Radar Stealth Field aura radius in meters (`> 0` for Cybran Deceiver / ED2 / ED5 Stealth-Shields).
    pub stealth_radius: f32,
}

#[derive(Copy, Clone, Debug)]
enum MoveTarget {
    None,
    Move { dest: Vec2Fx, flow_goal: (usize, usize) },
    Approach {
        dest: Vec2Fx,
        flow_goal: (usize, usize),
        stop_range: Fx,
    },
}

/// Cumulative per-player match statistics (for the Post-Match Score Screen & Pause Menu).
#[derive(Copy, Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlayerStats {
    pub units_built: u32,
    pub structures_built: u32,
    pub experimentals_built: u32,
    pub units_lost: u32,
    pub kills: u32,
    pub nukes_launched: u32,
    pub mass_produced: Fx,
    pub energy_produced: Fx,
}

/// Periodic per-player snapshot used to render SupCom-style Post-Match Timeline Graphs.
#[derive(Copy, Clone, Debug, Default, Serialize, Deserialize)]
pub struct TimelineSample {
    pub tick: u64,
    pub live_units: [u16; MAX_PLAYERS],
    pub kills: [u32; MAX_PLAYERS],
    pub mass_income: [u32; MAX_PLAYERS],
    pub mass_produced: [u32; MAX_PLAYERS],
    pub score: [u32; MAX_PLAYERS],
}

/// Maximum stored timeline samples before deterministic 2x decimation keeps RAM bounded.
pub const MAX_TIMELINE_SAMPLES: usize = 240;

/// Total escalating waves in Survival Defense mode (T1 -> T2 -> T3 -> T4 4-Faction Apocalypse).
pub const SURVIVAL_MAX_WAVES: u32 = 12;

/// Deterministic Survival Wave Defense progression state.
#[derive(Copy, Clone, Debug, Default, Serialize, Deserialize)]
pub struct SurvivalState {
    pub active: bool,
    pub wave: u32,
    pub max_waves: u32,
    pub next_wave_tick: u64,
    /// Wave size percentage driven by Lobby AI Difficulty (Easy=75, Normal=100, Hard=135).
    pub difficulty_pct: u32,
    pub total_spawned: u32,
}

impl SurvivalState {
    pub fn wave_title(wave: u32) -> &'static str {
        match wave {
            1 => "T1 Recon Skirmish",
            2 => "T1 Mechanized Push",
            3 => "T1 Combined Arms & Air Raid",
            4 => "T1 Heavy Siege Column",
            5 => "T2 Armored Vanguard",
            6 => "T2 Shielded Assault",
            7 => "T2 Air & Armor Blitz",
            8 => "T3 Siege Line",
            9 => "T3 Heavy Armada",
            10 => "T4 BOSS: Monkeylord & Fatboy",
            11 => "T4 DUAL TITAN: Colossus & Ythotha",
            _ => "FINAL APOCALYPSE: All 4 Factions",
        }
    }
}

/// Struct-of-Arrays (SoA) deterministic RTS simulation world.
pub struct SimWorld {
    pub tick: u64,
    pub map_width: i64,
    pub map_height: i64,
    pub terrain: TerrainMap,
    pub flow_cache: FlowFieldCache,
    pub economies: [TeamEconomy; MAX_PLAYERS],
    pub stats: [PlayerStats; MAX_PLAYERS],
    pub timeline: Vec<TimelineSample>,
    pub survival: SurvivalState,
    pub intels: [TeamIntel; MAX_PLAYERS],
    /// Which player slots (0..8) are participating in the current match.
    pub active_players: [bool; MAX_PLAYERS],
    /// Playable faction per player slot (UEF or Cybran Nation!).
    pub factions: [Faction; MAX_PLAYERS],
    /// Alliance group ID per player slot: two players are allies iff `alliances[a] == alliances[b]`.
    pub alliances: [u8; MAX_PLAYERS],
    /// True once a player's ACU has been destroyed (assassinated).
    pub eliminated: [bool; MAX_PLAYERS],
    pub game_mode: GameMode,
    /// Per-player unit + structure cap (configurable in Lobby: 250 / 500 / 1000 / 2000).
    pub unit_cap: usize,
    /// Active gameplay mods (2x/10x Resources, Nothing But Time, 2x Build Power).
    pub mods: GameMods,
    pub props: Vec<ReclaimProp>,
    pub projectiles: Vec<Projectile>,
    pub explosions: Vec<ExplosionEvent>,
    pub fire_events: Vec<WeaponFireEvent>,
    pub build_complete_events: Vec<[f32; 3]>,
    /// World coordinates of Strategic Nuclear Missile launches (for global alert siren!).
    pub nuke_launch_alerts: Vec<[f32; 3]>,
    /// High-priority tactical battlefield alerts (minimap pings, sirens & jump-to-alert feed).
    pub tactical_alerts: Vec<TacticalAlertEvent>,
    /// Floating `+Mass` / `+Energy` callouts emitted during active engineer reclaim.
    pub reclaim_popups: Vec<ReclaimPopupEvent>,
    /// Winning alliance ID (and representative winning player slot for backwards compatibility).
    pub winner_alliance: Option<u8>,
    pub winner: Option<TeamId>,
    next_entity_id: EntityId,
    next_prop_id: u32,
    next_projectile_id: u32,
    pub rng: SimRng,

    pending_commands: Vec<PlayerCommand>,

    // Flat SoA entity storage (strictly sorted by ascending `ids`).
    pub ids: Vec<EntityId>,
    pub teams: Vec<TeamId>,
    pub kinds: Vec<UnitKind>,
    pub pos: Vec<Vec2Fx>,
    pub prev_pos: Vec<Vec2Fx>,
    pub vel: Vec<Vec2Fx>,
    pub facing: Vec<Vec2Fx>,
    pub turret_dir: Vec<Vec2Fx>,
    pub orders: Vec<VecDeque<UnitOrder>>,
    pub radius: Vec<Fx>,
    pub max_speed: Vec<Fx>,
    pub hp: Vec<Fx>,
    pub max_hp: Vec<Fx>,
    pub build_progress: Vec<Fx>,
    pub active_beam: Vec<Option<(Vec2Fx, BeamKind)>>,
    pub weapon_cooldown: Vec<u16>,
    pub secondary_weapon_cooldown: Vec<u16>,
    pub overcharge_cooldown: Vec<u16>,
    pub kills: Vec<u16>,
    pub vet_level: Vec<u8>,
    pub shield_hp: Vec<Fx>,
    pub shield_max_hp: Vec<Fx>,
    pub shield_radius: Vec<Fx>,
    pub shield_down_ticks: Vec<u16>,
    pub upgrading_to: Vec<Option<UnitKind>>,
    pub upgrade_progress: Vec<Fx>,
    pub acu_upgrades: Vec<u8>,
    pub acu_upgrading: Vec<Option<AcuUpgrade>>,
    pub sacu_upgrading: Vec<Option<SacuPreset>>,
    pub nuke_stock: Vec<u8>,
    pub nuke_charge: Vec<Fx>,
    pub in_combat: Vec<bool>,
    /// True while this unit is cloaked from enemy Radar by Cybran Radar Stealth (pierced by Vision/Omni).
    pub radar_stealthed: Vec<bool>,
    /// `Some(transport_entity_id)` while this land unit is riding inside an Air Transport.
    pub transported_by: Vec<Option<EntityId>>,

    // Factory production state.
    pub factory_queue: Vec<VecDeque<UnitKind>>,
    pub factory_repeat: Vec<bool>,
    pub factory_paused: Vec<bool>,
    pub factory_progress: Vec<Fx>,
    pub factory_rally: Vec<Vec2Fx>,

    // Double-buffered scratch arrays for zero-allocation parallel updates.
    move_targets: Vec<MoveTarget>,
    acquired_targets: Vec<Option<usize>>,
    secondary_targets: Vec<Option<usize>>,
    next_pos: Vec<Vec2Fx>,
    next_vel: Vec<Vec2Fx>,
    next_facing: Vec<Vec2Fx>,
    reached_order: Vec<bool>,

    spatial: SpatialGrid,
}

impl SimWorld {
    /// Construct a new simulation on the default symmetric "Quad Island" 10.24 km map.
    pub fn new(seed: u64) -> Self {
        Self::with_map(MapPreset::QuadIsland, seed)
    }

    /// Construct a new simulation on any handcrafted `MapPreset` (`QuadIsland`, `NavalStraits`, `HighlandGap`).
    pub fn with_map(preset: MapPreset, seed: u64) -> Self {
        Self::with_map_seeded(preset, 1337, seed)
    }

    /// Construct a new simulation on any handcrafted or procedural `MapPreset` with an explicit `map_seed`!
    pub fn with_map_seeded(preset: MapPreset, map_seed: u64, sim_seed: u64) -> Self {
        Self::with_terrain(TerrainMap::from_preset_seeded(preset, map_seed), sim_seed)
    }

    pub fn with_terrain(terrain: TerrainMap, seed: u64) -> Self {
        let map_width = terrain.map_width_m();
        let map_height = terrain.map_height_m();
        let props = terrain.initial_props.clone();
        let next_prop_id = props.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        Self {
            tick: 0,
            map_width,
            map_height,
            terrain,
            flow_cache: FlowFieldCache::new(),
            economies: std::array::from_fn(|_| TeamEconomy::default()),
            stats: [PlayerStats::default(); MAX_PLAYERS],
            timeline: Vec::with_capacity(64),
            survival: SurvivalState::default(),
            intels: std::array::from_fn(|_| TeamIntel::new()),
            active_players: [true, true, false, false, false, false, false, false],
            factions: [Faction::Uef; MAX_PLAYERS],
            alliances: [0, 1, 2, 3, 4, 5, 6, 7],
            eliminated: [false; MAX_PLAYERS],
            game_mode: GameMode::Skirmish1v1,
            unit_cap: MAX_UNITS_PER_PLAYER,
            mods: GameMods::default(),
            props,
            projectiles: Vec::with_capacity(512),
            explosions: Vec::with_capacity(128),
            fire_events: Vec::with_capacity(128),
            build_complete_events: Vec::with_capacity(16),
            nuke_launch_alerts: Vec::with_capacity(8),
            tactical_alerts: Vec::with_capacity(16),
            reclaim_popups: Vec::with_capacity(24),
            winner_alliance: None,
            winner: None,
            next_entity_id: 1,
            next_prop_id,
            next_projectile_id: 1,
            rng: SimRng::new(seed),
            pending_commands: Vec::new(),
            ids: Vec::new(),
            teams: Vec::new(),
            kinds: Vec::new(),
            pos: Vec::new(),
            prev_pos: Vec::new(),
            vel: Vec::new(),
            facing: Vec::new(),
            turret_dir: Vec::new(),
            orders: Vec::new(),
            radius: Vec::new(),
            max_speed: Vec::new(),
            hp: Vec::new(),
            max_hp: Vec::new(),
            build_progress: Vec::new(),
            active_beam: Vec::new(),
            weapon_cooldown: Vec::new(),
            secondary_weapon_cooldown: Vec::new(),
            overcharge_cooldown: Vec::new(),
            kills: Vec::new(),
            vet_level: Vec::new(),
            shield_hp: Vec::new(),
            shield_max_hp: Vec::new(),
            shield_radius: Vec::new(),
            shield_down_ticks: Vec::new(),
            upgrading_to: Vec::new(),
            upgrade_progress: Vec::new(),
            acu_upgrades: Vec::new(),
            acu_upgrading: Vec::new(),
            sacu_upgrading: Vec::new(),
            nuke_stock: Vec::new(),
            nuke_charge: Vec::new(),
            in_combat: Vec::new(),
            radar_stealthed: Vec::new(),
            transported_by: Vec::new(),
            factory_queue: Vec::new(),
            factory_repeat: Vec::new(),
            factory_paused: Vec::new(),
            factory_progress: Vec::new(),
            factory_rally: Vec::new(),
            move_targets: Vec::new(),
            acquired_targets: Vec::new(),
            secondary_targets: Vec::new(),
            next_pos: Vec::new(),
            next_vel: Vec::new(),
            next_facing: Vec::new(),
            reached_order: Vec::new(),
            spatial: SpatialGrid::new(map_width, map_height, 16),
        }
    }

    #[inline]
    pub fn are_allies(&self, a: TeamId, b: TeamId) -> bool {
        self.alliances[a as usize] == self.alliances[b as usize]
    }

    #[inline]
    pub fn are_enemies(&self, a: TeamId, b: TeamId) -> bool {
        !self.are_allies(a, b)
    }

    #[inline]
    pub fn team_faction(&self, team: TeamId) -> Faction {
        self.factions[team as usize]
    }

    pub fn set_team_faction(&mut self, team: TeamId, faction: Faction) {
        self.factions[team as usize] = faction;
    }

    pub fn set_factions(&mut self, factions: [Faction; MAX_PLAYERS]) {
        self.factions = factions;
    }

    #[inline]
    pub fn unit_blueprint(&self, idx: usize) -> UnitBlueprint {
        self.kinds[idx].blueprint_for(self.factions[self.teams[idx] as usize])
    }

    /// Classify visibility of `target_idx` from `viewer_team`, applying Cybran Radar Stealth!
    /// Direct Vision LOS and T3 Omni Sensor vision pierce Radar Stealth; pure Radar does not.
    #[inline]
    pub fn classify_unit_for_team(&self, viewer_team: TeamId, target_idx: usize) -> IntelState {
        let raw = self.intels[viewer_team as usize]
            .classify_unit(self.pos[target_idx], self.kinds[target_idx]);
        if raw == IntelState::RadarBlip && self.radar_stealthed[target_idx] {
            IntelState::Hidden
        } else {
            raw
        }
    }

    pub fn unit_count(&self) -> usize {
        self.ids.len()
    }

    pub fn enqueue_command(&mut self, cmd: PlayerCommand) {
        self.pending_commands.push(cmd);
    }

    #[inline]
    pub fn find_index(&self, id: EntityId) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    #[inline]
    pub fn unit_has_acu_upgrade(&self, idx: usize, up: AcuUpgrade) -> bool {
        self.kinds[idx] == UnitKind::Acu && (self.acu_upgrades[idx] & up.bit()) != 0
    }

    #[inline]
    pub fn unit_has_sacu_preset(&self, idx: usize, preset: SacuPreset) -> bool {
        self.kinds[idx] == UnitKind::Sacu && (self.acu_upgrades[idx] & preset.bit()) != 0
    }

    #[inline]
    pub fn unit_sacu_preset(&self, idx: usize) -> Option<SacuPreset> {
        if self.kinds[idx] != UnitKind::Sacu {
            return None;
        }
        SacuPreset::ALL
            .into_iter()
            .find(|&p| (self.acu_upgrades[idx] & p.bit()) != 0)
    }

    #[inline]
    pub fn unit_can_build_t2(&self, idx: usize) -> bool {
        self.kinds[idx].can_build_t2()
            || self.unit_has_acu_upgrade(idx, AcuUpgrade::T2Engineering)
            || self.unit_has_acu_upgrade(idx, AcuUpgrade::T3Engineering)
    }

    #[inline]
    pub fn unit_can_build_t3(&self, idx: usize) -> bool {
        self.kinds[idx].can_build_t3() || self.unit_has_acu_upgrade(idx, AcuUpgrade::T3Engineering)
    }

    #[inline]
    pub fn unit_build_power(&self, idx: usize) -> Fx {
        let base = if self.unit_has_sacu_preset(idx, SacuPreset::RapidEngineer) {
            Fx::from_int(80)
        } else if self.unit_has_acu_upgrade(idx, AcuUpgrade::T3Engineering) {
            Fx::from_int(42)
        } else if self.unit_has_acu_upgrade(idx, AcuUpgrade::T2Engineering) {
            Fx::from_int(22)
        } else {
            self.kinds[idx].blueprint().build_power
        };
        if self.mods.build_power_2x {
            base * Fx::from_int(2)
        } else {
            base
        }
    }

    #[inline]
    pub fn unit_build_range(&self, idx: usize) -> Fx {
        if self.unit_has_sacu_preset(idx, SacuPreset::RapidEngineer) {
            Fx::from_int(120)
        } else if self.unit_has_acu_upgrade(idx, AcuUpgrade::T3Engineering) {
            Fx::from_int(96)
        } else if self.unit_has_acu_upgrade(idx, AcuUpgrade::T2Engineering) {
            Fx::from_int(72)
        } else {
            self.kinds[idx].blueprint().build_range
        }
    }

    #[inline]
    pub fn unit_shield_spec(&self, idx: usize) -> Option<(Fx, Fx, Fx)> {
        let faction = self.factions[self.teams[idx] as usize];
        if self.unit_has_sacu_preset(idx, SacuPreset::CombatShield) {
            match faction {
                Faction::Cybran => Some((Fx::from_int(7200), Fx::from_int(36), Fx::from_int(145))),
                Faction::Aeon => Some((Fx::from_int(11000), Fx::from_int(42), Fx::from_int(165))),
                Faction::Seraphim => Some((Fx::from_int(9600), Fx::from_int(40), Fx::from_int(150))),
                Faction::Uef => Some((Fx::from_int(9000), Fx::from_int(38), Fx::from_int(140))),
            }
        } else if self.unit_has_acu_upgrade(idx, AcuUpgrade::PersonalShield) {
            match faction {
                Faction::Cybran => Some((Fx::from_int(3800), Fx::from_int(30), Fx::from_int(95))),
                Faction::Aeon => Some((Fx::from_int(6500), Fx::from_int(38), Fx::from_int(105))),
                Faction::Seraphim => Some((Fx::from_int(5600), Fx::from_int(35), Fx::from_int(92))),
                Faction::Uef => Some((Fx::from_int(5000), Fx::from_int(34), Fx::from_int(75))),
            }
        } else {
            self.kinds[idx].shield_spec_for(faction)
        }
    }

    #[inline]
    pub fn unit_primary_weapon(&self, idx: usize) -> Option<WeaponBlueprint> {
        let mut wpn = self.unit_blueprint(idx).weapon?;
        if self.unit_has_acu_upgrade(idx, AcuUpgrade::HeavyGun) {
            wpn.range = Fx::from_int(215);
            wpn.damage = Fx::from_int(155);
            wpn.splash_radius = Fx::from_int(14);
            wpn.reload_ticks = 8;
        } else if self.unit_has_sacu_preset(idx, SacuPreset::CombatShield) {
            wpn.range = Fx::from_int(210);
            wpn.damage = (wpn.damage * Fx::from_ratio(165, 100)).max(Fx::from_int(180));
            wpn.splash_radius = Fx::from_int(12);
        }
        Some(wpn)
    }

    #[inline]
    pub fn unit_secondary_weapon(&self, idx: usize) -> Option<WeaponBlueprint> {
        if self.unit_has_acu_upgrade(idx, AcuUpgrade::TacticalMissile) {
            return Some(WeaponBlueprint {
                range: Fx::from_int(620),
                min_range: Fx::from_int(75),
                damage: Fx::from_int(650),
                splash_radius: Fx::from_int(24),
                reload_ticks: 48,
                projectile_speed: Fx::from_int(165),
                gravity: Fx::from_int(14),
                muzzle_height: Fx::from_int(14),
                inaccuracy: Fx::from_int(4),
                projectile_kind: ProjectileKind::Missile,
                target_layer: TargetLayer::Land,
            });
        }
        self.unit_blueprint(idx).secondary_weapon
    }

    fn push_tactical_alert(
        &mut self,
        kind: TacticalAlertKind,
        team: TeamId,
        unit_kind: UnitKind,
        pos_xz: Vec2Fx,
    ) {
        if self.tactical_alerts.len() >= 16 {
            return;
        }
        if self
            .tactical_alerts
            .iter()
            .any(|a| a.kind == kind && a.team == team)
        {
            return;
        }
        let y = self.terrain.sample_height(pos_xz).max(WATER_LEVEL_FX).to_f32();
        self.tactical_alerts.push(TacticalAlertEvent {
            kind,
            team,
            unit_kind,
            pos: [pos_xz.x.to_f32(), y, pos_xz.z.to_f32()],
        });
    }

    pub fn spawn_unit(&mut self, team: TeamId, kind: UnitKind, position: Vec2Fx) -> EntityId {
        self.spawn_unit_with_progress(team, kind, position, Fx::ONE)
    }

    pub fn spawn_unit_with_progress(
        &mut self,
        team: TeamId,
        kind: UnitKind,
        position: Vec2Fx,
        progress: Fx,
    ) -> EntityId {
        let faction = self.factions[team as usize];
        let bp = kind.blueprint_for(faction);
        let id = self.next_entity_id;
        self.next_entity_id += 1;

        let clamped = if bp.is_air {
            Vec2Fx::new(
                position.x.clamp(bp.radius, Fx::from_int(self.map_width) - bp.radius),
                position.z.clamp(bp.radius, Fx::from_int(self.map_height) - bp.radius),
            )
        } else if bp.is_naval {
            self.snap_to_domain(NavDomain::Naval, position, bp.radius)
        } else {
            self.snap_to_passable(position, bp.radius)
        };
        let center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);
        let raw_dir = if bp.is_naval && bp.is_structure {
            // Point Naval Factory slipways outward toward open sea!
            (clamped - center).normalize_or_zero()
        } else {
            (center - clamped).normalize_or_zero()
        };
        let initial_dir = if raw_dir.length_sq_raw() > 0 {
            raw_dir
        } else {
            Vec2Fx::new(Fx::ONE, Fx::ZERO)
        };
        let default_rally = if kind.is_naval_factory() {
            self.snap_to_domain(
                NavDomain::Naval,
                clamped + initial_dir.scale(Fx::from_int(110)),
                Fx::from_int(12),
            )
        } else {
            self.snap_to_passable(
                clamped + initial_dir.scale(Fx::from_int(65)),
                Fx::from_int(4),
            )
        };
        let initial_hp = (bp.max_hp * progress).max(Fx::ONE);

        self.ids.push(id);
        self.teams.push(team);
        self.kinds.push(kind);
        self.pos.push(clamped);
        self.prev_pos.push(clamped);
        self.vel.push(Vec2Fx::ZERO);
        self.facing.push(initial_dir);
        self.turret_dir.push(initial_dir);
        self.orders.push(VecDeque::new());
        self.radius.push(bp.radius);
        self.max_speed.push(bp.max_speed);
        self.hp.push(initial_hp);
        self.max_hp.push(bp.max_hp);
        self.build_progress.push(progress);
        self.active_beam.push(None);
        self.weapon_cooldown.push(0);
        self.secondary_weapon_cooldown.push(0);
        let (sh_max, sh_r) = kind
            .shield_spec_for(faction)
            .map(|(m, r, _)| (m, r))
            .unwrap_or((Fx::ZERO, Fx::ZERO));
        let sh_init = if progress >= Fx::ONE { sh_max } else { Fx::ZERO };
        self.overcharge_cooldown.push(0);
        self.kills.push(0);
        self.vet_level.push(0);
        self.shield_hp.push(sh_init);
        self.shield_max_hp.push(sh_max);
        self.shield_radius.push(sh_r);
        self.shield_down_ticks.push(0);
        self.upgrading_to.push(None);
        self.upgrade_progress.push(Fx::ZERO);
        self.acu_upgrades.push(0);
        self.acu_upgrading.push(None);
        self.sacu_upgrading.push(None);
        let init_nuke_stock = if kind == UnitKind::AntiNuke && progress >= Fx::ONE {
            1
        } else {
            0
        };
        self.nuke_stock.push(init_nuke_stock);
        self.nuke_charge.push(Fx::ZERO);
        self.in_combat.push(false);
        self.radar_stealthed.push(false);
        self.transported_by.push(None);

        self.factory_queue.push(VecDeque::new());
        self.factory_repeat.push(false);
        self.factory_paused.push(false);
        self.factory_progress.push(Fx::ZERO);
        self.factory_rally.push(default_rally);

        self.move_targets.push(MoveTarget::None);
        self.acquired_targets.push(None);
        self.secondary_targets.push(None);
        self.next_pos.push(clamped);
        self.next_vel.push(Vec2Fx::ZERO);
        self.next_facing.push(initial_dir);
        self.reached_order.push(false);
        if kind == UnitKind::NovaxCenter && progress >= Fx::ONE {
            // Spawning a completed Novax Center immediately places its Orbital Defense Satellite in orbit!
            self.spawn_unit_with_progress(team, UnitKind::NovaxSatellite, clamped, Fx::ONE);
        }
        id
    }

    /// Fair, 100% symmetric 1v1 Skirmish opening (backwards-compatible helper).
    pub fn spawn_skirmish_start(&mut self) {
        self.spawn_skirmish_mode(GameMode::Skirmish1v1);
    }

    /// Spawn a fair symmetric Skirmish opening for 1v1, 2v2, 4P FFA, 4v4, or 8-Player FFA!
    pub fn spawn_skirmish_mode(&mut self, mode: GameMode) {
        self.game_mode = mode;
        match mode {
            GameMode::Skirmish1v1 | GameMode::BattleShowcase => {
                self.active_players = [true, true, false, false, false, false, false, false];
                self.alliances = [0, 1, 2, 3, 4, 5, 6, 7];
            }
            GameMode::Skirmish2v2 => {
                // Alliance 0 = NW Blue (0) + SW Emerald (2); Alliance 1 = SE Red (1) + NE Gold (3).
                self.active_players = [true, true, true, true, false, false, false, false];
                self.alliances = [0, 1, 0, 1, 4, 5, 6, 7];
            }
            GameMode::FreeForAll4P => {
                self.active_players = [true, true, true, true, false, false, false, false];
                self.alliances = [0, 1, 2, 3, 4, 5, 6, 7];
            }
            GameMode::Skirmish4v4 => {
                // Alliance 0 = West Team (0, 2, 4, 6); Alliance 1 = East Team (1, 3, 5, 7)!
                self.active_players = [true; MAX_PLAYERS];
                self.alliances = [0, 1, 0, 1, 0, 1, 0, 1];
            }
            GameMode::FreeForAll8P => {
                self.active_players = [true; MAX_PLAYERS];
                self.alliances = [0, 1, 2, 3, 4, 5, 6, 7];
            }
            GameMode::Survival => {
                // Defender = Slot 0 (Alliance 0); Hostile 4-Faction Wave Invaders = Slots 1, 2, 3 (Alliance 1)!
                self.active_players = [true, true, true, true, false, false, false, false];
                self.alliances = [0, 1, 1, 1, 4, 5, 6, 7];
            }
        }
        self.eliminated = [false; MAX_PLAYERS];
        self.stats = [PlayerStats::default(); MAX_PLAYERS];
        self.timeline.clear();
        self.winner = None;
        self.winner_alliance = None;
        if mode == GameMode::Survival {
            let prev_pct = if self.survival.difficulty_pct >= 50 {
                self.survival.difficulty_pct
            } else {
                100
            };
            self.survival = SurvivalState {
                active: true,
                wave: 0,
                max_waves: SURVIVAL_MAX_WAVES,
                next_wave_tick: 600, // 60 s base-building prep before Wave 1!
                difficulty_pct: prev_pct,
                total_spawned: 0,
            };
        } else {
            self.survival = SurvivalState::default();
        }

        // Scale starting stored resources & capacity for 2x / 10x Resource mods!
        let st_mult = Fx::from_int(self.mods.resource_mult.storage_mult());
        for team in 0..MAX_PLAYERS {
            let mut eco = TeamEconomy::default();
            eco.mass_stored = eco.mass_stored * st_mult;
            eco.mass_capacity = eco.mass_capacity * st_mult;
            eco.energy_stored = eco.energy_stored * st_mult;
            eco.energy_capacity = eco.energy_capacity * st_mult;
            self.economies[team] = eco;
        }

        let center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);
        if mode == GameMode::Survival {
            // Defender gets ACU + 3 Engineers at Spawn 0; waves spawn deterministically from Spawns 1, 2, 3!
            let spawn = self.terrain.spawns[0];
            let to_mid = (center - spawn).normalize_or_zero();
            let perp = Vec2Fx::new(-to_mid.z, to_mid.x);
            let fwd = to_mid.scale(Fx::from_int(30));
            let side = perp.scale(Fx::from_int(22));
            self.spawn_unit(0, UnitKind::Acu, spawn);
            self.spawn_unit(0, UnitKind::Engineer, spawn + fwd + side);
            self.spawn_unit(0, UnitKind::Engineer, spawn + fwd - side);
            self.spawn_unit(0, UnitKind::Engineer, spawn + fwd.scale(Fx::from_ratio(16, 10)));
            self.rebuild_intel();
            return;
        }
        for team in 0..MAX_PLAYERS {
            if !self.active_players[team] {
                continue;
            }
            let spawn = self.terrain.spawns[team];
            let to_mid = (center - spawn).normalize_or_zero();
            let perp = Vec2Fx::new(-to_mid.z, to_mid.x);
            let fwd = to_mid.scale(Fx::from_int(30));
            let side = perp.scale(Fx::from_int(20));

            self.spawn_unit(team as TeamId, UnitKind::Acu, spawn);
            self.spawn_unit(team as TeamId, UnitKind::Engineer, spawn + fwd + side);
            self.spawn_unit(team as TeamId, UnitKind::Engineer, spawn + fwd - side);
        }
        self.rebuild_intel();
    }

    /// Symmetric two-army stress / battle scenario clashing across the central battlefield.
    pub fn spawn_battle_scenario(&mut self, units_per_team: usize) {
        let kinds = [
            UnitKind::MechMarine,
            UnitKind::Striker,
            UnitKind::Striker,
            UnitKind::Striker,
            UnitKind::Lobo,
            UnitKind::Snoop,
        ];
        let cols = (units_per_team as f64).sqrt().ceil().max(1.0) as usize;
        let spacing = Fx::from_int(13);
        let center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);

        for team in 0..2u8 {
            let dir_sign = if team == 0 { Fx::ONE } else { Fx::NEG_ONE };
            let front_x = if team == 0 {
                Fx::from_int(MAP_SIZE_M / 2 - 420)
            } else {
                Fx::from_int(MAP_SIZE_M / 2 + 420)
            };

            // ACU + 2 flanking Point Defenses + 2 Anti-Air Turrets + an active flight of Interceptors & Bombers!
            self.spawn_unit(
                team,
                UnitKind::Acu,
                Vec2Fx::new(front_x - dir_sign * Fx::from_int(160), center.z),
            );
            self.spawn_unit(
                team,
                UnitKind::PointDefense,
                Vec2Fx::new(
                    front_x - dir_sign * Fx::from_int(110),
                    center.z - Fx::from_int(110),
                ),
            );
            self.spawn_unit(
                team,
                UnitKind::PointDefense,
                Vec2Fx::new(
                    front_x - dir_sign * Fx::from_int(110),
                    center.z + Fx::from_int(110),
                ),
            );
            self.spawn_unit(
                team,
                UnitKind::AaTurret,
                Vec2Fx::new(
                    front_x - dir_sign * Fx::from_int(145),
                    center.z - Fx::from_int(75),
                ),
            );
            self.spawn_unit(
                team,
                UnitKind::AaTurret,
                Vec2Fx::new(
                    front_x - dir_sign * Fx::from_int(145),
                    center.z + Fx::from_int(75),
                ),
            );
            // Air wing: 6 Conservator Interceptors + 3 Scorcher Bombers + 1 Air Scout per side!
            let air_goal = self.terrain.pos_to_cell(center);
            for a in 0..10usize {
                let akind = if a == 0 {
                    UnitKind::AirScout
                } else if a <= 6 {
                    UnitKind::Interceptor
                } else {
                    UnitKind::Bomber
                };
                let apos = Vec2Fx::new(
                    front_x - dir_sign * Fx::from_int(260 + (a as i64 % 3) * 45),
                    center.z + Fx::from_int((a as i64 - 5) * 40),
                );
                let aid = self.spawn_unit(team, akind, apos);
                if let Some(aidx) = self.find_index(aid) {
                    self.orders[aidx].push_back(UnitOrder::AttackMove {
                        dest: center,
                        flow_goal: air_goal,
                    });
                }
            }

            let mut army_ids = Vec::with_capacity(units_per_team);
            for i in 0..units_per_team.saturating_sub(3) {
                let row = i / cols;
                let col = i % cols;
                let jitter_x = self.rng.range_fx(Fx::from_int(-2), Fx::from_int(3));
                let jitter_z = self.rng.range_fx(Fx::from_int(-2), Fx::from_int(3));

                let x = front_x - dir_sign * (Fx::from_int(row as i64) * spacing) + jitter_x;
                let half_cols = Fx::from_int(cols as i64) * Fx::HALF;
                let z = center.z + (Fx::from_int(col as i64) - half_cols) * spacing + jitter_z;

                let kind = kinds[i % kinds.len()];
                let id = self.spawn_unit(team, kind, Vec2Fx::new(x, z));
                army_ids.push(id);
            }

            let target = Vec2Fx::new(
                center.x + dir_sign * Fx::from_int(520),
                center.z,
            );
            self.enqueue_command(PlayerCommand {
                player_id: team,
                seq: 0,
                kind: CommandKind::AttackMoveUnits {
                    units: army_ids,
                    destination: target,
                    append: false,
                },
            });

            // Also spawn a live Naval task force (Frigates + Submarines + Torpedo Defense) when map has ocean!
            if self.terrain.has_navigable_water() {
                let sea_z = match self.terrain.preset {
                    MapPreset::NavalStraits => Fx::from_int(3200), // Wide North Naval Bay right beside central bridge!
                    _ => Fx::from_int(MAP_SIZE_M - 360),
                };
                let sea_x = center.x - dir_sign * Fx::from_int(420);
                let sea_goal_pos = Vec2Fx::new(center.x + dir_sign * Fx::from_int(160), sea_z);
                let sea_raw = self.terrain.pos_to_cell(sea_goal_pos);
                let sea_goal = self
                    .terrain
                    .nearest_navigable_cell(NavDomain::Naval, sea_raw.0, sea_raw.1);
                self.spawn_unit(
                    team,
                    UnitKind::TorpedoLauncher,
                    Vec2Fx::new(sea_x - dir_sign * Fx::from_int(90), sea_z - Fx::from_int(80)),
                );
                for n in 0..7usize {
                    let nkind = if n < 4 {
                        UnitKind::Frigate
                    } else {
                        UnitKind::Submarine
                    };
                    let npos = Vec2Fx::new(
                        sea_x - dir_sign * Fx::from_int((n as i64 % 2) * 48),
                        sea_z + Fx::from_int((n as i64 - 3) * 34),
                    );
                    let nid = self.spawn_unit(team, nkind, npos);
                    if let Some(nidx) = self.find_index(nid) {
                        self.orders[nidx].push_back(UnitOrder::AttackMove {
                            dest: sea_goal_pos,
                            flow_goal: sea_goal,
                        });
                    }
                }
            }
        }
        self.rebuild_intel();
    }

    /// Backwards-compatible alias for the large-scale stress scenario.
    pub fn spawn_stress_scenario(&mut self, units_per_team: usize) {
        self.spawn_battle_scenario(units_per_team);
    }

    /// Snap & validate structure placement (shared between `sim_core` and client Build Ghost).
    pub fn validate_placement(&self, kind: UnitKind, raw_pos: Vec2Fx) -> (Vec2Fx, bool) {
        let bp = kind.blueprint();
        if !bp.is_structure && !kind.is_experimental() {
            return (raw_pos, false);
        }

        let pos = if let Some(req) = bp.requires_deposit {
            let snap_r = match req {
                DepositKind::Mass => Fx::from_int(75),
                DepositKind::Hydro => Fx::from_int(90),
            };
            if let Some(dep) = self.terrain.find_deposit_near(req, raw_pos, snap_r) {
                dep.pos
            } else {
                return (raw_pos, false);
            }
        } else {
            let gx = ((raw_pos.x.floor_int() + 2) / 4) * 4;
            let gz = ((raw_pos.z.floor_int() + 2) / 4) * 4;
            Vec2Fx::from_ints(gx, gz)
        };

        let margin = bp.radius + Fx::from_int(4);
        if pos.x < margin
            || pos.x > Fx::from_int(self.map_width) - margin
            || pos.z < margin
            || pos.z > Fx::from_int(self.map_height) - margin
        {
            return (pos, false);
        }
        let domain_ok = if bp.is_naval {
            self.terrain.is_pos_water_passable(pos)
        } else {
            self.terrain.is_pos_passable(pos)
        };
        if !domain_ok {
            return (pos, false);
        }

        for i in 0..self.ids.len() {
            if !self.kinds[i].blueprint().is_structure {
                continue;
            }
            let min_dist = bp.radius + self.radius[i] - Fx::ONE;
            let min_sq = (min_dist.0 as u128) * (min_dist.0 as u128);
            if (self.pos[i] - pos).length_sq_raw() < min_sq {
                return (pos, false);
            }
        }

        (pos, true)
    }

    #[inline]
    fn snap_to_passable(&self, pos: Vec2Fx, margin: Fx) -> Vec2Fx {
        self.snap_to_domain(NavDomain::Land, pos, margin)
    }

    #[inline]
    fn snap_to_domain(&self, domain: NavDomain, pos: Vec2Fx, margin: Fx) -> Vec2Fx {
        let min_x = margin;
        let max_x = Fx::from_int(self.map_width) - margin;
        let min_z = margin;
        let max_z = Fx::from_int(self.map_height) - margin;
        let clamped = Vec2Fx::new(pos.x.clamp(min_x, max_x), pos.z.clamp(min_z, max_z));
        if self.terrain.is_pos_navigable(domain, clamped) {
            clamped
        } else {
            let (cx, cz) = self.terrain.pos_to_cell(clamped);
            let (px, pz) = self.terrain.nearest_navigable_cell(domain, cx, cz);
            self.terrain.cell_center(px, pz)
        }
    }

    /// Composite Supreme Commander-style player score combining military, economy, and production.
    pub fn player_score(&self, team: usize) -> u32 {
        if team >= MAX_PLAYERS {
            return 0;
        }
        let st = self.stats[team];
        let live_units = self.teams.iter().filter(|&&t| t == team as TeamId).count() as u32;
        let mass_pts = (st.mass_produced.floor_int().max(0) as u64 / 20) as u32;
        st.kills
            .saturating_mul(25)
            .saturating_add(st.units_built.saturating_mul(10))
            .saturating_add(st.structures_built.saturating_mul(15))
            .saturating_add(st.experimentals_built.saturating_mul(300))
            .saturating_add(st.nukes_launched.saturating_mul(120))
            .saturating_add(live_units.saturating_mul(5))
            .saturating_add(mass_pts)
    }

    pub fn record_timeline_sample(&mut self) {
        if self.timeline.last().is_some_and(|s| s.tick == self.tick) {
            return;
        }
        let mut live_units = [0u16; MAX_PLAYERS];
        for &t in &self.teams {
            let idx = t as usize;
            if idx < MAX_PLAYERS {
                live_units[idx] = live_units[idx].saturating_add(1);
            }
        }
        let mut kills = [0u32; MAX_PLAYERS];
        let mut mass_income = [0u32; MAX_PLAYERS];
        let mut mass_produced = [0u32; MAX_PLAYERS];
        let mut score = [0u32; MAX_PLAYERS];
        for t in 0..MAX_PLAYERS {
            if !self.active_players[t] {
                continue;
            }
            kills[t] = self.stats[t].kills;
            mass_income[t] = self.economies[t].mass_income.floor_int().max(0) as u32;
            mass_produced[t] = self.stats[t].mass_produced.floor_int().max(0) as u32;
            score[t] = self.player_score(t);
        }
        if self.timeline.len() >= MAX_TIMELINE_SAMPLES {
            // Deterministically thin older samples by 2x while preserving tick-0 anchor.
            let mut thinned = Vec::with_capacity(MAX_TIMELINE_SAMPLES);
            for (idx, sample) in self.timeline.iter().copied().enumerate() {
                if idx == 0 || idx % 2 == 0 {
                    thinned.push(sample);
                }
            }
            self.timeline = thinned;
        }
        self.timeline.push(TimelineSample {
            tick: self.tick,
            live_units,
            kills,
            mass_income,
            mass_produced,
            score,
        });
    }

    /// Advance the simulation by one deterministic tick (100 ms at 10 Hz).
    pub fn step(&mut self) {
        let had_winner = self.winner_alliance.is_some();
        self.tick += 1;

        // 1. Snapshot previous positions for smooth render interpolation.
        self.prev_pos.copy_from_slice(&self.pos);

        // 2. Apply queued player/AI commands in deterministic sorted order.
        self.apply_commands();

        // 3. Resolve streaming economy, construction, repair, assist, reclaim, and factory production.
        self.step_economy_and_production();

        // 3b. Resolve Air Transport cargo sync, boarding, and landing-zone drops.
        self.step_transports();

        // 4. Rebuild per-team Vision LOS & Radar intel grids in parallel.
        self.rebuild_intel();

        // 5. Rebuild flat spatial hash grid (reused by movement, targeting, and projectile hits).
        self.spatial.rebuild(&self.pos);

        // 6. Parallel target acquisition across all CPU cores (intel-aware, deterministic).
        self.acquire_targets_parallel();

        // 6. Deterministic turret rotation, weapon cooldowns, and ballistic projectile launches.
        self.step_weapons_and_fire();

        // 7. Step 3D projectiles (swept collision + terrain occlusion + splash damage).
        self.step_projectiles();

        // 8. Process unit deaths, reclaimable wrecks, and ACU nuclear detonation.
        self.process_deaths();

        // 8b. Advance Survival Wave Defense spawner, wave rallying, and clear-victory check.
        if self.survival.active {
            self.step_survival_waves();
        }

        // 9. Prepare per-unit move targets & ensure cached flow fields sequentially.
        self.prepare_move_targets();

        // 10. Rebuild spatial grid if deaths changed entity indices, then run parallel steering.
        self.spatial.rebuild(&self.pos);
        self.step_movement_parallel();

        // 11. Record periodic timeline snapshots for Post-Match Score Graphs (every 10s + match end).
        let just_finished = !had_winner && self.winner_alliance.is_some();
        if self.tick == 1 || self.tick % 100 == 0 || just_finished {
            self.record_timeline_sample();
        }
    }

    /// Rebuild Vision LOS and Radar grids for all active players in parallel, then merge shared ally intel!
    pub fn rebuild_intel(&mut self) {
        let terrain = &self.terrain;
        let teams = &self.teams;
        let kinds = &self.kinds;
        let pos = &self.pos;
        let build_progress = &self.build_progress;
        let active = self.active_players;
        let radar_online: [bool; MAX_PLAYERS] =
            std::array::from_fn(|i| self.economies[i].energy_efficiency >= Fx::HALF);

        self.intels
            .par_iter_mut()
            .enumerate()
            .for_each(|(team_idx, intel)| {
                if !active[team_idx] {
                    return;
                }
                intel.rebuild(
                    team_idx as TeamId,
                    radar_online[team_idx],
                    terrain,
                    teams,
                    kinds,
                    pos,
                    build_progress,
                );
            });

        // Share Vision, Explored fog, and Radar coverage between allied players (e.g. 2v2)!
        let mut any_allies = false;
        for a in 0..MAX_PLAYERS {
            for b in (a + 1)..MAX_PLAYERS {
                if active[a] && active[b] && self.alliances[a] == self.alliances[b] {
                    any_allies = true;
                }
            }
        }
        if any_allies {
            let len = self.intels[0].vision.len();
            for alliance_id in 0..MAX_PLAYERS as u8 {
                let members: Vec<usize> = (0..MAX_PLAYERS)
                    .filter(|&p| active[p] && self.alliances[p] == alliance_id)
                    .collect();
                if members.len() < 2 {
                    continue;
                }
                let mut shared_v = vec![0u8; len];
                let mut shared_e = vec![0u8; len];
                let mut shared_r = vec![0u8; len];
                let mut shared_s = vec![0u8; len];
                let mut any_radar_on = false;
                for &m in &members {
                    any_radar_on |= self.intels[m].radar_online;
                    let src = &self.intels[m];
                    for k in 0..len {
                        shared_v[k] |= src.vision[k];
                        shared_e[k] |= src.explored[k];
                        shared_r[k] |= src.radar[k];
                        shared_s[k] |= src.sonar[k];
                    }
                }
                for &m in &members {
                    let dst = &mut self.intels[m];
                    dst.vision.copy_from_slice(&shared_v);
                    dst.explored.copy_from_slice(&shared_e);
                    dst.radar.copy_from_slice(&shared_r);
                    dst.sonar.copy_from_slice(&shared_s);
                    dst.radar_online = any_radar_on;
                }
            }
        }

        // Compute Cybran Radar Stealth fields (Deceiver mobile stealth, ED2/ED5 Stealth-Shields,
        // Mole/Spook/Monkeylord personal stealth, and Cybran ACU Stealth Suite!).
        let n = self.ids.len();
        self.radar_stealthed.resize(n, false);
        self.radar_stealthed.fill(false);
        let mut field_emitters: Vec<(u8, Vec2Fx, u128)> = Vec::new();
        for i in 0..n {
            if self.build_progress[i] < Fx::ONE || self.hp[i] <= Fx::ZERO {
                continue;
            }
            let team = self.teams[i] as usize;
            if !radar_online[team] {
                continue;
            }
            let faction = self.factions[team];
            let aura_r = if let Some(r) = self.kinds[i].stealth_radius(faction) {
                Some(r)
            } else if faction == Faction::Cybran
                && self.unit_has_acu_upgrade(i, AcuUpgrade::PersonalShield)
            {
                Some(Fx::from_int(18))
            } else {
                None
            };
            if let Some(r) = aura_r {
                if r <= Fx::from_int(20) {
                    // Personal radar stealth (Mole, Spook, Monkeylord, Stealth ACU).
                    self.radar_stealthed[i] = true;
                } else {
                    // Area Stealth Field (Deceiver 130m, ED2 145m, ED5 220m)!
                    self.radar_stealthed[i] = true;
                    field_emitters.push((self.alliances[team], self.pos[i], (r.0 as u128).pow(2)));
                }
            }
        }
        if !field_emitters.is_empty() {
            for i in 0..n {
                if self.radar_stealthed[i] || self.hp[i] <= Fx::ZERO {
                    continue;
                }
                let my_alliance = self.alliances[self.teams[i] as usize];
                let p = self.pos[i];
                for &(e_alliance, e_pos, e_r_sq) in &field_emitters {
                    if e_alliance == my_alliance && (p - e_pos).length_sq_raw() <= e_r_sq {
                        self.radar_stealthed[i] = true;
                        break;
                    }
                }
            }
        }
    }

    fn acquire_targets_parallel(&mut self) {
        self.acquired_targets.resize(self.ids.len(), None);
        self.secondary_targets.resize(self.ids.len(), None);

        let ids = &self.ids;
        let teams = &self.teams;
        let kinds = &self.kinds;
        let pos = &self.pos;
        let hp = &self.hp;
        let build_progress = &self.build_progress;
        let orders = &self.orders;
        let transported_by = &self.transported_by;
        let acu_upgrades = &self.acu_upgrades;
        let radar_stealthed = &self.radar_stealthed;
        let factions = self.factions;
        let spatial = &self.spatial;
        let intels = &self.intels;
        let alliances = self.alliances;

        self.acquired_targets
            .par_iter_mut()
            .zip(self.secondary_targets.par_iter_mut())
            .enumerate()
            .for_each(|(i, (out_target, out_sec))| {
                *out_target = None;
                *out_sec = None;
                if build_progress[i] < Fx::ONE || hp[i] <= Fx::ZERO || transported_by[i].is_some() {
                    return;
                }
                let bp = kinds[i].blueprint_for(factions[teams[i] as usize]);
                if bp.weapon.is_none() && bp.secondary_weapon.is_none() {
                    return;
                }
                let my_team = teams[i];
                let my_alliance = alliances[my_team as usize];
                let my_intel = &intels[my_team as usize];
                let my_pos = pos[i];

                let find_target_for = |wpn: crate::blueprint::WeaponBlueprint, allow_focus: bool| -> Option<usize> {
                    let max_r_sq = (wpn.range.0 as u128).pow(2);
                    let min_r_sq = (wpn.min_range.0 as u128).pow(2);

                    if allow_focus {
                        if let Some(UnitOrder::AttackUnit { target_entity }) = orders[i].front().copied() {
                            if let Ok(t_idx) = ids.binary_search(&target_entity) {
                                let tgt_bp = kinds[t_idx].blueprint();
                                let raw_vis = my_intel.classify_unit(pos[t_idx], kinds[t_idx]);
                                let vis = if raw_vis == IntelState::RadarBlip && radar_stealthed[t_idx] {
                                    IntelState::Hidden
                                } else {
                                    raw_vis
                                };
                                if target_matches_layer(wpn.target_layer, &tgt_bp)
                                    && !kinds[t_idx].is_orbital()
                                    && transported_by[t_idx].is_none()
                                    && alliances[teams[t_idx] as usize] != my_alliance
                                    && hp[t_idx] > Fx::ZERO
                                    && vis != IntelState::Hidden
                                {
                                    let d_sq = (pos[t_idx] - my_pos).length_sq_raw();
                                    if d_sq <= max_r_sq && d_sq >= min_r_sq {
                                        return Some(t_idx);
                                    }
                                }
                            }
                        }
                    }

                    let range_m = wpn.range.floor_int() + 12;
                    let mut best: Option<(u8, u128, EntityId, usize)> = None;
                    spatial.query_neighbors(my_pos, range_m, |other| {
                        if alliances[teams[other] as usize] == my_alliance
                            || hp[other] <= Fx::ZERO
                            || kinds[other].is_orbital()
                            || transported_by[other].is_some()
                        {
                            return;
                        }
                        let tgt_bp = kinds[other].blueprint();
                        if !target_matches_layer(wpn.target_layer, &tgt_bp) {
                            return;
                        }
                        let raw_vis = my_intel.classify_unit(pos[other], kinds[other]);
                        let vis = if raw_vis == IntelState::RadarBlip && radar_stealthed[other] {
                            IntelState::Hidden
                        } else {
                            raw_vis
                        };
                        if vis == IntelState::Hidden {
                            return;
                        }
                        let d_sq = (pos[other] - my_pos).length_sq_raw();
                        if d_sq <= max_r_sq && d_sq >= min_r_sq {
                            let prio = if vis == IntelState::Visible { 0 } else { 1 };
                            let cand = (prio, d_sq, ids[other], other);
                            if best.map_or(true, |b| (cand.0, cand.1, cand.2) < (b.0, b.1, b.2)) {
                                best = Some(cand);
                            }
                        }
                    });
                    best.map(|b| b.3)
                };

                if let Some(mut wpn) = bp.weapon {
                    if kinds[i] == UnitKind::Acu
                        && (acu_upgrades[i] & AcuUpgrade::HeavyGun.bit()) != 0
                    {
                        wpn.range = Fx::from_int(215);
                    } else if kinds[i] == UnitKind::Sacu
                        && (acu_upgrades[i] & SacuPreset::CombatShield.bit()) != 0
                    {
                        wpn.range = Fx::from_int(210);
                    }
                    *out_target = find_target_for(wpn, true);
                }
                let sec_wpn = if kinds[i] == UnitKind::Acu
                    && (acu_upgrades[i] & AcuUpgrade::TacticalMissile.bit()) != 0
                {
                    Some(WeaponBlueprint {
                        range: Fx::from_int(620),
                        min_range: Fx::from_int(75),
                        damage: Fx::from_int(650),
                        splash_radius: Fx::from_int(24),
                        reload_ticks: 48,
                        projectile_speed: Fx::from_int(165),
                        gravity: Fx::from_int(14),
                        muzzle_height: Fx::from_int(14),
                        inaccuracy: Fx::from_int(4),
                        projectile_kind: ProjectileKind::Missile,
                        target_layer: TargetLayer::Land,
                    })
                } else {
                    bp.secondary_weapon
                };
                if let Some(swpn) = sec_wpn {
                    *out_sec = find_target_for(swpn, true);
                }
            });
    }

    fn credit_kill(&mut self, shooter_id: EntityId) {
        let Some(s_idx) = self.find_index(shooter_id) else {
            return;
        };
        if self.hp[s_idx] <= Fx::ZERO {
            return;
        }
        self.kills[s_idx] = self.kills[s_idx].saturating_add(1);
        let s_team = self.teams[s_idx] as usize;
        self.stats[s_team].kills = self.stats[s_team].kills.saturating_add(1);
        let new_vet = vet_level_for_kills(self.kinds[s_idx], self.kills[s_idx]);
        if new_vet > self.vet_level[s_idx] {
            let base_hp = self.unit_blueprint(s_idx).max_hp;
            let new_max = (base_hp * Fx::from_int(10 + new_vet as i64)) / Fx::from_int(10);
            let bonus = (new_max - self.max_hp[s_idx]).max(Fx::ZERO);
            self.max_hp[s_idx] = new_max;
            self.hp[s_idx] = (self.hp[s_idx] + bonus).min(new_max);
            self.vet_level[s_idx] = new_vet;
        }
    }

    fn step_weapons_and_fire(&mut self) {
        let len = self.ids.len();
        self.in_combat.resize(len, false);

        for i in 0..len {
            if self.weapon_cooldown[i] > 0 {
                self.weapon_cooldown[i] -= 1;
            }
            if self.secondary_weapon_cooldown[i] > 0 {
                self.secondary_weapon_cooldown[i] -= 1;
            }
            if self.overcharge_cooldown[i] > 0 {
                self.overcharge_cooldown[i] -= 1;
            }
            // Classic SupCom Veterancy passive HP regeneration (0.8% max_hp/sec per star, up to 4%/sec at Vet 5!).
            if self.vet_level[i] > 0
                && self.build_progress[i] >= Fx::ONE
                && self.hp[i] > Fx::ZERO
                && self.hp[i] < self.max_hp[i]
            {
                let regen = self.max_hp[i]
                    * Fx::from_ratio((self.vet_level[i] as i64) * 8, 1000)
                    * TICK_DT;
                self.hp[i] = (self.hp[i] + regen).min(self.max_hp[i]);
            }
            // Seraphim alien passive nano-regeneration (+0.6% max_hp/sec on all completed units/structures)!
            // Ythotha Energy Storm instead decays steadily over ~20 s as it burns through its rift energy!
            if self.kinds[i] == UnitKind::YthothaStorm && self.hp[i] > Fx::ZERO {
                self.hp[i] -= Fx::from_int(80);
            } else if self.factions[self.teams[i] as usize] == Faction::Seraphim
                && self.build_progress[i] >= Fx::ONE
                && self.hp[i] > Fx::ZERO
                && self.hp[i] < self.max_hp[i]
            {
                let regen = self.max_hp[i] * Fx::from_ratio(6, 1000) * TICK_DT;
                self.hp[i] = (self.hp[i] + regen).min(self.max_hp[i]);
            }

            let my_bp = self.kinds[i].blueprint();

            // Classic SupCom ACU Overcharge discharge (`O` ability): spend 1500 Energy for a 800-dmg splash cannon blast!
            if self.kinds[i] == UnitKind::Acu && self.hp[i] > Fx::ZERO {
                if let Some(UnitOrder::Overcharge {
                    target_pos,
                    target_entity,
                }) = self.orders[i].front().copied()
                {
                    let aim_pos = target_entity
                        .and_then(|tid| self.find_index(tid))
                        .map(|t_idx| self.pos[t_idx])
                        .unwrap_or(target_pos);
                    let my_pos = self.pos[i];
                    let dist = (aim_pos - my_pos).length();
                    let team = self.teams[i] as usize;
                    let cost = if self.mods.nothing_but_time {
                        Fx::ZERO
                    } else {
                        Fx::from_int(OVERCHARGE_ENERGY_COST)
                    };
                    if dist <= Fx::from_int(OVERCHARGE_RANGE_M)
                        && self.overcharge_cooldown[i] == 0
                        && self.economies[team].energy_stored >= cost
                    {
                        self.economies[team].energy_stored -= cost;
                        let aim_dir = (aim_pos - my_pos).normalize_or_zero();
                        if aim_dir.length_sq_raw() > 0 {
                            self.turret_dir[i] = aim_dir;
                        }
                        let oc_wpn = crate::blueprint::WeaponBlueprint {
                            range: Fx::from_int(OVERCHARGE_RANGE_M),
                            min_range: Fx::ZERO,
                            damage: Fx::from_int(800),
                            splash_radius: Fx::from_int(28),
                            reload_ticks: OVERCHARGE_COOLDOWN_TICKS,
                            projectile_speed: Fx::from_int(215),
                            gravity: Fx::ZERO,
                            muzzle_height: Fx::from_int(12),
                            inaccuracy: Fx::ZERO,
                            projectile_kind: ProjectileKind::AcuBlast,
                            target_layer: TargetLayer::Land,
                        };
                        let muzzle_y = unit_base_y(&self.terrain, my_pos, &my_bp) + oc_wpn.muzzle_height;
                        let tgt_y = self.terrain.sample_height(aim_pos).max(WATER_LEVEL_FX)
                            + Fx::from_int(3);
                        let tgt_vel = target_entity
                            .and_then(|tid| self.find_index(tid))
                            .map(|t_idx| self.vel[t_idx])
                            .unwrap_or(Vec2Fx::ZERO);
                        let pid = self.next_projectile_id;
                        self.next_projectile_id += 1;
                        let proj = spawn_ballistic_projectile(
                            pid,
                            self.ids[i],
                            self.teams[i],
                            &oc_wpn,
                            my_pos,
                            muzzle_y,
                            aim_pos,
                            tgt_y,
                            tgt_vel,
                            &mut self.rng,
                        );
                        self.projectiles.push(proj);
                        if self.fire_events.len() < 128 {
                            self.fire_events.push(WeaponFireEvent {
                                shooter: self.ids[i],
                                shooter_kind: self.kinds[i],
                                shooter_faction: self.factions[self.teams[i] as usize],
                                pos: [
                                    my_pos.x.to_f32(),
                                    muzzle_y.to_f32(),
                                    my_pos.z.to_f32(),
                                ],
                                kind: ProjectileKind::AcuBlast,
                            });
                        }
                        self.overcharge_cooldown[i] = OVERCHARGE_COOLDOWN_TICKS;
                        self.weapon_cooldown[i] = self.weapon_cooldown[i].max(8);
                        self.orders[i].pop_front();
                    }
                }
            }

            let Some(wpn) = self.unit_primary_weapon(i) else {
                self.in_combat[i] = false;
                continue;
            };

            if let Some(t_idx) = self.acquired_targets[i] {
                self.in_combat[i] = true;
                let my_pos = self.pos[i];
                let tgt_pos = self.pos[t_idx];
                let aim_dir = (tgt_pos - my_pos).normalize_or_zero();
                if aim_dir.length_sq_raw() > 0 {
                    // Smooth turret tracking.
                    let blend = Fx::from_ratio(45, 100);
                    let cur = self.turret_dir[i];
                    self.turret_dir[i] = Vec2Fx::new(
                        cur.x * (Fx::ONE - blend) + aim_dir.x * blend,
                        cur.z * (Fx::ONE - blend) + aim_dir.z * blend,
                    )
                    .normalize_or_zero();
                }

                if self.kinds[i] == UnitKind::Monkeylord {
                    // Iconic Cybran Monkeylord continuous Heavy Microwave Laser beam while engaging!
                    self.active_beam[i] = Some((tgt_pos, BeamKind::MicrowaveLaser));
                } else if matches!(self.kinds[i], UnitKind::GalacticColossus | UnitKind::Czar) {
                    // Iconic Aeon Galactic Colossus Phason Eye Laser & CZAR Quantum Beam!
                    self.active_beam[i] = Some((tgt_pos, BeamKind::PhasonLaser));
                } else if self.kinds[i] == UnitKind::YthothaStorm {
                    // Iconic Seraphim Ythotha Death Storm lightning arc!
                    self.active_beam[i] = Some((tgt_pos, BeamKind::LightningStorm));
                }
                if self.weapon_cooldown[i] == 0 {
                    let muzzle_y = if wpn.projectile_kind == ProjectileKind::Torpedo {
                        WATER_LEVEL_FX - Fx::from_ratio(22, 10)
                    } else {
                        unit_base_y(&self.terrain, my_pos, &my_bp) + wpn.muzzle_height
                    };
                    let tgt_bp = self.kinds[t_idx].blueprint();
                    let tgt_y = if wpn.projectile_kind == ProjectileKind::Torpedo {
                        WATER_LEVEL_FX - Fx::from_ratio(22, 10)
                    } else {
                        unit_base_y(&self.terrain, tgt_pos, &tgt_bp) + tgt_bp.height * Fx::HALF
                    };

                    let pid = self.next_projectile_id;
                    self.next_projectile_id += 1;
                    // Firing at un-scouted radar/sonar blips adds realistic scatter until visually confirmed!
                    let mut effective_wpn = wpn;
                    if self.intels[self.teams[i] as usize]
                        .classify_unit(tgt_pos, self.kinds[t_idx])
                        == IntelState::RadarBlip
                    {
                        effective_wpn.inaccuracy += Fx::from_int(10);
                    }
                    let proj = spawn_ballistic_projectile(
                        pid,
                        self.ids[i],
                        self.teams[i],
                        &effective_wpn,
                        my_pos,
                        muzzle_y,
                        tgt_pos,
                        tgt_y,
                        self.vel[t_idx],
                        &mut self.rng,
                    );
                    self.projectiles.push(proj);
                    if self.fire_events.len() < 128 {
                        self.fire_events.push(WeaponFireEvent {
                            shooter: self.ids[i],
                            shooter_kind: self.kinds[i],
                            shooter_faction: self.factions[self.teams[i] as usize],
                            pos: [
                                my_pos.x.to_f32(),
                                muzzle_y.to_f32(),
                                my_pos.z.to_f32(),
                            ],
                            kind: wpn.projectile_kind,
                        });
                    }
                    self.weapon_cooldown[i] = wpn.reload_ticks;
                }
            } else {
                self.in_combat[i] = false;
                // Relax turret smoothly back toward chassis facing when idle.
                let f = self.facing[i];
                let cur = self.turret_dir[i];
                let blend = Fx::from_ratio(20, 100);
                let next = Vec2Fx::new(
                    cur.x * (Fx::ONE - blend) + f.x * blend,
                    cur.z * (Fx::ONE - blend) + f.z * blend,
                )
                .normalize_or_zero();
                if next.length_sq_raw() > 0 {
                    self.turret_dir[i] = next;
                }
            }

            // Independent secondary weapon (e.g., Frigate/Cruiser AA, Atlantis Torpedoes, ACU Tactical Missile pod!).
            if let (Some(swpn), Some(st_idx)) =
                (self.unit_secondary_weapon(i), self.secondary_targets[i])
            {
                if self.secondary_weapon_cooldown[i] == 0 {
                    let my_pos = self.pos[i];
                    let tgt_pos = self.pos[st_idx];
                    let muzzle_y = unit_base_y(&self.terrain, my_pos, &my_bp) + swpn.muzzle_height;
                    let tgt_bp = self.kinds[st_idx].blueprint();
                    let tgt_y =
                        unit_base_y(&self.terrain, tgt_pos, &tgt_bp) + tgt_bp.height * Fx::HALF;
                    let pid = self.next_projectile_id;
                    self.next_projectile_id += 1;
                    let proj = spawn_ballistic_projectile(
                        pid,
                        self.ids[i],
                        self.teams[i],
                        &swpn,
                        my_pos,
                        muzzle_y,
                        tgt_pos,
                        tgt_y,
                        self.vel[st_idx],
                        &mut self.rng,
                    );
                    self.projectiles.push(proj);
                    if self.fire_events.len() < 128 {
                        self.fire_events.push(WeaponFireEvent {
                            shooter: self.ids[i],
                            shooter_kind: self.kinds[i],
                            shooter_faction: self.factions[self.teams[i] as usize],
                            pos: [
                                my_pos.x.to_f32(),
                                muzzle_y.to_f32(),
                                my_pos.z.to_f32(),
                            ],
                            kind: swpn.projectile_kind,
                        });
                    }
                    self.secondary_weapon_cooldown[i] = swpn.reload_ticks;
                }
            }
        }
    }

    fn step_projectiles(&mut self) {
        if self.projectiles.is_empty() {
            return;
        }

        let map_w = Fx::from_int(self.map_width);
        let map_h = Fx::from_int(self.map_height);

        struct Impact {
            x: Fx,
            y: Fx,
            z: Fx,
            shooter_id: EntityId,
            team: TeamId,
            kind: ProjectileKind,
            damage: Fx,
            splash: Fx,
            direct_victim: Option<usize>,
        }
        let mut impacts: Vec<Impact> = Vec::new();

        // Buzzkill T2 Tactical Missile Defense (TMD): zap incoming hostile TML missiles mid-air!
        let mut tmd_intercepted_ids: Vec<u32> = Vec::new();
        for i in 0..self.ids.len() {
            if self.build_progress[i] < Fx::ONE
                || self.hp[i] <= Fx::ZERO
                || self.weapon_cooldown[i] > 0
            {
                continue;
            }
            let Some((tmd_range, reload_ticks)) = self.kinds[i].tmd_spec() else {
                continue;
            };
            let tmd_pos = self.pos[i];
            let tmd_alliance = self.alliances[self.teams[i] as usize];
            let r_sq = (tmd_range.0 as u128).pow(2);
            let mut best_missile: Option<(u128, u32, Vec2Fx, Fx)> = None;
            for p in &self.projectiles {
                if p.kind != ProjectileKind::Missile
                    || self.alliances[p.team as usize] == tmd_alliance
                    || tmd_intercepted_ids.contains(&p.id)
                {
                    continue;
                }
                let p_xz = Vec2Fx::new(p.x, p.z);
                let d_sq = (p_xz - tmd_pos).length_sq_raw();
                if d_sq <= r_sq && best_missile.map_or(true, |b| d_sq < b.0) {
                    best_missile = Some((d_sq, p.id, p_xz, p.y));
                }
            }
            if let Some((_, pid, m_xz, m_y)) = best_missile {
                tmd_intercepted_ids.push(pid);
                self.weapon_cooldown[i] = reload_ticks;
                let aim = (m_xz - tmd_pos).normalize_or_zero();
                if aim.length_sq_raw() > 0 {
                    self.turret_dir[i] = aim;
                }
                self.active_beam[i] = Some((m_xz, BeamKind::TmdIntercept));
                if self.fire_events.len() < 128 {
                    let ty = self.terrain.sample_height(tmd_pos).to_f32() + 10.0;
                    self.fire_events.push(WeaponFireEvent {
                        shooter: self.ids[i],
                        shooter_kind: self.kinds[i],
                        shooter_faction: self.factions[self.teams[i] as usize],
                        pos: [tmd_pos.x.to_f32(), ty, tmd_pos.z.to_f32()],
                        kind: ProjectileKind::AcuBlast,
                    });
                }
                if self.explosions.len() < 512 {
                    self.explosions.push(ExplosionEvent {
                        pos: [m_xz.x.to_f32(), m_y.to_f32(), m_xz.z.to_f32()],
                        radius: 13.0,
                        kind: ProjectileKind::Flak,
                        is_acu_nuke: false,
                    });
                }
            }
        }
        if !tmd_intercepted_ids.is_empty() {
            self.projectiles
                .retain(|p| !tmd_intercepted_ids.contains(&p.id));
        }

        // T3 Strategic Missile Defense (SMD Anti-Nuke): intercepts hostile Strategic Nukes high in flight!
        let mut smd_intercepted_ids: Vec<u32> = Vec::new();
        for i in 0..self.ids.len() {
            if self.build_progress[i] < Fx::ONE
                || self.hp[i] <= Fx::ZERO
                || self.nuke_stock[i] == 0
                || self.weapon_cooldown[i] > 0
            {
                continue;
            }
            let Some(smd_r) = self.kinds[i].smd_range() else {
                continue;
            };
            let smd_pos = self.pos[i];
            let smd_alliance = self.alliances[self.teams[i] as usize];
            let r_sq = (smd_r.0 as u128).pow(2);
            let mut best_nuke: Option<(u128, u32, Vec2Fx, Fx)> = None;
            for p in &self.projectiles {
                if p.kind != ProjectileKind::StrategicNuke
                    || self.alliances[p.team as usize] == smd_alliance
                    || smd_intercepted_ids.contains(&p.id)
                {
                    continue;
                }
                let p_xz = Vec2Fx::new(p.x, p.z);
                let d_sq = (p_xz - smd_pos).length_sq_raw();
                if d_sq <= r_sq && best_nuke.map_or(true, |b| d_sq < b.0) {
                    best_nuke = Some((d_sq, p.id, p_xz, p.y));
                }
            }
            if let Some((_, pid, n_xz, n_y)) = best_nuke {
                smd_intercepted_ids.push(pid);
                self.nuke_stock[i] -= 1;
                // 5.0 s (50 ticks @ 10 Hz) interceptor launch cooldown — 1 SMD cleanly stops 1 nuke,
                // while a simultaneous multi-silo salvo overwhelms a single SMD!
                self.weapon_cooldown[i] = 50;
                self.active_beam[i] = Some((n_xz, BeamKind::SmdIntercept));
                if self.fire_events.len() < 128 {
                    let sy = self.terrain.sample_height(smd_pos).to_f32() + 14.0;
                    self.fire_events.push(WeaponFireEvent {
                        shooter: self.ids[i],
                        shooter_kind: self.kinds[i],
                        shooter_faction: self.factions[self.teams[i] as usize],
                        pos: [smd_pos.x.to_f32(), sy, smd_pos.z.to_f32()],
                        kind: ProjectileKind::AcuBlast,
                    });
                }
                self.push_tactical_alert(
                    TacticalAlertKind::NukeIntercepted,
                    self.teams[i],
                    UnitKind::AntiNuke,
                    n_xz,
                );
                if self.explosions.len() < 512 {
                    self.explosions.push(ExplosionEvent {
                        pos: [n_xz.x.to_f32(), n_y.to_f32().max(110.0), n_xz.z.to_f32()],
                        radius: 72.0,
                        kind: ProjectileKind::AcuBlast,
                        is_acu_nuke: false,
                    });
                }
            }
        }
        if !smd_intercepted_ids.is_empty() {
            self.projectiles
                .retain(|p| !smd_intercepted_ids.contains(&p.id));
        }

        // Pre-collect active T2/T3/Experimental Energy Shield Domes for ultra-fast projectile interception!
        struct ActiveShield {
            idx: usize,
            alliance: u8,
            pos: Vec2Fx,
            base_y: Fx,
            radius: Fx,
            radius_sq: u128,
            outer_margin_sq: u128,
        }
        let mut active_shields: Vec<ActiveShield> = Vec::new();
        for i in 0..self.ids.len() {
            if self.shield_max_hp[i] > Fx::ZERO
                && self.build_progress[i] >= Fx::ONE
                && self.hp[i] > Fx::ZERO
                && self.shield_down_ticks[i] == 0
                && self.shield_hp[i] > Fx::ZERO
                && self.economies[self.teams[i] as usize].energy_efficiency >= Fx::HALF
            {
                let r = self.shield_radius[i];
                let inner = (r - Fx::from_int(14)).max(Fx::ZERO);
                active_shields.push(ActiveShield {
                    idx: i,
                    alliance: self.alliances[self.teams[i] as usize],
                    pos: self.pos[i],
                    base_y: self.terrain.sample_height(self.pos[i]).max(WATER_LEVEL_FX),
                    radius: r,
                    radius_sq: (r.0 as u128).pow(2),
                    outer_margin_sq: (inner.0 as u128).pow(2),
                });
            }
        }
        let mut shield_hits: Vec<(usize, Fx, Fx, Fx, Fx, Fx)> = Vec::new();

        // Advance every projectile with 3-point swept collision so fast shells never tunnel.
        let terrain = &self.terrain;
        let spatial = &self.spatial;
        let teams = &self.teams;
        let kinds = &self.kinds;
        let pos = &self.pos;
        let radius = &self.radius;
        let hp = &self.hp;
        let transported_by = &self.transported_by;
        let alliances = self.alliances;

        self.projectiles.retain_mut(|p| {
            p.prev_x = p.x;
            p.prev_y = p.y;
            p.prev_z = p.z;

            let next_x = p.x + p.vx * TICK_DT;
            let next_y = p.y + p.vy * TICK_DT;
            let next_z = p.z + p.vz * TICK_DT;
            p.vy -= p.gravity * TICK_DT;

            if next_x < Fx::ZERO || next_x > map_w || next_z < Fx::ZERO || next_z > map_h {
                return false;
            }

            // 3 sub-steps along segment `(prev -> next)` for accurate shield, unit & hill hits.
            let fractions = [
                Fx::from_ratio(1, 3),
                Fx::from_ratio(2, 3),
                Fx::ONE,
            ];
            let p_alliance = alliances[p.team as usize];
            let prev_xz = Vec2Fx::new(p.prev_x, p.prev_z);
            for &f in &fractions {
                let sx = p.prev_x + (next_x - p.prev_x) * f;
                let sy = p.prev_y + (next_y - p.prev_y) * f;
                let sz = p.prev_z + (next_z - p.prev_z) * f;
                let s_xz = Vec2Fx::new(sx, sz);

                // Energy Shield Dome interception: blocks hostile incoming shells, artillery, bombs & TMLs
                // (Strategic Nukes punch through Shields — only T3 SMD Anti-Nuke stops a Strategic Nuke!).
                if !matches!(
                    p.kind,
                    ProjectileKind::Torpedo | ProjectileKind::StrategicNuke
                ) && !active_shields.is_empty()
                {
                    let mut absorbed_by: Option<usize> = None;
                    for sh in &active_shields {
                        if sh.alliance == p_alliance {
                            continue;
                        }
                        let d_sq = (s_xz - sh.pos).length_sq_raw();
                        let max_dome_y = sh.base_y + sh.radius * Fx::from_ratio(78, 100);
                        if d_sq <= sh.radius_sq && sy <= max_dome_y {
                            // Intercept shots entering from outside the dome (or arcing overhead),
                            // while allowing close-range units that physically walk inside to shoot underneath!
                            let prev_d_sq = (prev_xz - sh.pos).length_sq_raw();
                            let high_arc = p.gravity > Fx::ZERO && p.prev_y > sh.base_y + Fx::from_int(28);
                            if prev_d_sq >= sh.outer_margin_sq || high_arc {
                                absorbed_by = Some(sh.idx);
                                break;
                            }
                        }
                    }
                    if let Some(sh_idx) = absorbed_by {
                        shield_hits.push((sh_idx, p.damage, sx, sy, sz, p.splash_radius));
                        return false;
                    }
                }

                // Check hostile enemy unit collision matching target layer (3D air/surface/submerged hitboxes!).
                let mut hit_unit: Option<usize> = None;
                let p_layer = p.target_layer;
                let p_kind = p.kind;
                spatial.query_neighbors(s_xz, 24, |other| {
                    if hit_unit.is_some()
                        || alliances[teams[other] as usize] == p_alliance
                        || hp[other] <= Fx::ZERO
                        || kinds[other].is_orbital()
                        || transported_by[other].is_some()
                    {
                        return;
                    }
                    let other_bp = kinds[other].blueprint();
                    if !target_matches_layer(p_layer, &other_bp) {
                        return;
                    }
                    let extra_r = if other_bp.is_air {
                        Fx::from_int(7) // Proximity flak/AA fuse for fast jets
                    } else if p_kind == ProjectileKind::Torpedo {
                        Fx::from_int(4) // Magnetic hull fuse for underwater torpedoes
                    } else {
                        Fx::from_ratio(5, 2)
                    };
                    let hit_r = radius[other] + extra_r;
                    let hit_r_sq = (hit_r.0 as u128).pow(2);
                    if (pos[other] - s_xz).length_sq_raw() <= hit_r_sq {
                        let u_base = unit_base_y(terrain, pos[other], &other_bp);
                        let u_bot = if other_bp.is_air {
                            u_base - Fx::from_int(10)
                        } else if p_kind == ProjectileKind::Torpedo {
                            WATER_LEVEL_FX - Fx::from_int(7)
                        } else {
                            u_base - Fx::from_int(3)
                        };
                        let u_top = if p_kind == ProjectileKind::Torpedo {
                            WATER_LEVEL_FX + Fx::from_int(4)
                        } else {
                            u_base
                                + other_bp.height
                                + if other_bp.is_air {
                                    Fx::from_int(10)
                                } else {
                                    Fx::from_int(3)
                                }
                        };
                        if sy >= u_bot && sy <= u_top {
                            hit_unit = Some(other);
                        }
                    }
                });

                if let Some(victim) = hit_unit {
                    impacts.push(Impact {
                        x: sx,
                        y: if p_kind == ProjectileKind::Torpedo {
                            WATER_LEVEL_FX
                        } else {
                            sy
                        },
                        z: sz,
                        shooter_id: p.shooter_id,
                        team: p.team,
                        kind: p.kind,
                        damage: p.damage,
                        splash: p.splash_radius,
                        direct_victim: Some(victim),
                    });
                    return false;
                }

                // Terrain hill/ground or ocean surface hit.
                let ground_y = terrain.sample_height(s_xz);
                if p_kind == ProjectileKind::Torpedo {
                    // Underwater torpedoes detonate harmlessly if they run aground on a shallow beach.
                    if ground_y >= WATER_LEVEL_FX - Fx::ONE {
                        impacts.push(Impact {
                            x: sx,
                            y: WATER_LEVEL_FX,
                            z: sz,
                            shooter_id: p.shooter_id,
                            team: p.team,
                            kind: p.kind,
                            damage: p.damage,
                            splash: Fx::ZERO,
                            direct_victim: None,
                        });
                        return false;
                    }
                } else {
                    let surface_y = ground_y.max(WATER_LEVEL_FX);
                    if sy <= surface_y {
                        impacts.push(Impact {
                            x: sx,
                            y: surface_y,
                            z: sz,
                            shooter_id: p.shooter_id,
                            team: p.team,
                            kind: p.kind,
                            damage: p.damage,
                            splash: p.splash_radius,
                            direct_victim: None,
                        });
                        return false;
                    }
                }
            }

            p.x = next_x;
            p.y = next_y;
            p.z = next_z;
            if p.ttl_ticks <= 1 {
                if p.kind == ProjectileKind::Flak {
                    impacts.push(Impact {
                        x: p.x,
                        y: p.y,
                        z: p.z,
                        shooter_id: p.shooter_id,
                        team: p.team,
                        kind: p.kind,
                        damage: p.damage,
                        splash: p.splash_radius,
                        direct_victim: None,
                    });
                }
                return false;
            }
            p.ttl_ticks -= 1;
            true
        });

        // Apply Energy Shield absorption damage with Classic SupCom Overlapping Shield Sharing!
        // Adjacent overlapping allied dome shields (>= 45m radius) split incoming damage evenly so
        // fortified shield grids distribute artillery/experimental barrages before any single dome pops.
        let mut shared_domes: Vec<usize> = Vec::with_capacity(6);
        for (sh_idx, dmg, ix, iy, iz, splash_r) in shield_hits {
            if self.shield_hp[sh_idx] <= Fx::ZERO {
                continue;
            }
            if self.explosions.len() < 512 {
                self.explosions.push(ExplosionEvent {
                    pos: [ix.to_f32(), iy.to_f32() + 1.0, iz.to_f32()],
                    radius: (splash_r.to_f32() * 0.7).max(9.0),
                    kind: ProjectileKind::AcuBlast,
                    is_acu_nuke: false,
                });
            }

            shared_domes.clear();
            shared_domes.push(sh_idx);
            let min_dome_r = Fx::from_int(45);
            if self.shield_radius[sh_idx] >= min_dome_r {
                let sh_pos = self.pos[sh_idx];
                let sh_team = self.teams[sh_idx];
                let sh_r = self.shield_radius[sh_idx];
                for j in 0..self.ids.len() {
                    if j == sh_idx
                        || self.shield_hp[j] <= Fx::ZERO
                        || self.shield_down_ticks[j] > 0
                        || self.shield_radius[j] < min_dome_r
                        || !self.are_allies(self.teams[j], sh_team)
                    {
                        continue;
                    }
                    let sum_r = sh_r + self.shield_radius[j];
                    let sum_r_sq = (sum_r.0 as u128).pow(2);
                    if (self.pos[j] - sh_pos).length_sq_raw() <= sum_r_sq {
                        shared_domes.push(j);
                        if shared_domes.len() >= 6 {
                            break;
                        }
                    }
                }
            }

            let share = dmg / Fx::from_int(shared_domes.len() as i64);
            let mut overflow = Fx::ZERO;
            for &d_idx in &shared_domes {
                if self.shield_hp[d_idx] >= share {
                    self.shield_hp[d_idx] -= share;
                } else {
                    overflow += share - self.shield_hp[d_idx];
                    self.shield_hp[d_idx] = Fx::ZERO;
                }
            }
            if overflow > Fx::ZERO {
                // Absorb any overflow onto remaining standing domes in the cluster.
                for &d_idx in &shared_domes {
                    if overflow <= Fx::ZERO {
                        break;
                    }
                    if self.shield_hp[d_idx] > Fx::ZERO {
                        let take = self.shield_hp[d_idx].min(overflow);
                        self.shield_hp[d_idx] -= take;
                        overflow -= take;
                    }
                }
            }

            for &d_idx in &shared_domes {
                if self.shield_hp[d_idx] <= Fx::ZERO && self.shield_down_ticks[d_idx] == 0 {
                    self.shield_hp[d_idx] = Fx::ZERO;
                    self.shield_down_ticks[d_idx] = 120; // 12 s collapse before re-ignition!
                    if self.explosions.len() < 512 {
                        let sp = self.pos[d_idx];
                        let sy = self.terrain.sample_height(sp).to_f32();
                        self.explosions.push(ExplosionEvent {
                            pos: [sp.x.to_f32(), sy + 6.0, sp.z.to_f32()],
                            radius: self.shield_radius[d_idx].to_f32() * 0.45,
                            kind: ProjectileKind::AcuBlast,
                            is_acu_nuke: false,
                        });
                    }
                }
            }
        }

        // Apply direct and AoE splash damage deterministically.
        for imp in impacts {
            let imp_xz = Vec2Fx::new(imp.x, imp.z);
            let vis_r = if imp.splash > Fx::ZERO {
                imp.splash.to_f32()
            } else {
                match imp.kind {
                    ProjectileKind::Plasma => 4.5,
                    ProjectileKind::Shell => 6.5,
                    ProjectileKind::AcuBlast => 12.0,
                    ProjectileKind::Artillery => 18.0,
                    ProjectileKind::Flak => 9.5,
                    ProjectileKind::Bomb => 24.0,
                    ProjectileKind::Torpedo => 12.0,
                    ProjectileKind::Missile => 34.0,
                    ProjectileKind::StrategicNuke => 420.0,
                    ProjectileKind::CybranLaser => 6.0,
                    ProjectileKind::AeonPlasma => 6.5,
                    ProjectileKind::SeraphimPlasma => 7.2,
                }
            };
            let is_strat_nuke = imp.kind == ProjectileKind::StrategicNuke;
            if self.explosions.len() < 512 || is_strat_nuke {
                self.explosions.push(ExplosionEvent {
                    pos: [imp.x.to_f32(), imp.y.to_f32() + 1.0, imp.z.to_f32()],
                    radius: vis_r,
                    kind: imp.kind,
                    is_acu_nuke: is_strat_nuke,
                });
            }

            if imp.splash > Fx::ZERO {
                let splash_m = imp.splash.floor_int() + 14;
                if is_strat_nuke {
                    // Thermonuclear blast vaporizes all trees, rocks, and wrecks within 360 m of ground zero!
                    let vap_sq = (Fx::from_int(360).0 as u128).pow(2);
                    self.props
                        .retain(|pr| (pr.pos - imp_xz).length_sq_raw() > vap_sq);
                }
                let imp_alliance = self.alliances[imp.team as usize];
                let mut victims = Vec::new();
                self.spatial.query_neighbors(imp_xz, splash_m, |other| {
                    if (!is_strat_nuke && self.alliances[self.teams[other] as usize] == imp_alliance)
                        || self.hp[other] <= Fx::ZERO
                        || self.kinds[other].is_orbital()
                        || self.transported_by[other].is_some()
                    {
                        return;
                    }
                    let other_bp = self.kinds[other].blueprint();
                    let splash_layer = match imp.kind {
                        ProjectileKind::Flak => TargetLayer::Air,
                        ProjectileKind::Torpedo => TargetLayer::Naval,
                        _ => TargetLayer::Land,
                    };
                    if !target_matches_layer(splash_layer, &other_bp) {
                        return;
                    }
                    let dist = (self.pos[other] - imp_xz).length();
                    let eff_r = imp.splash + self.radius[other];
                    if dist <= eff_r {
                        // Linear falloff: 100% at center down to 40% at edge.
                        let ratio = if eff_r > Fx::ZERO {
                            (Fx::ONE - (dist / eff_r) * Fx::from_ratio(6, 10))
                                .clamp(Fx::from_ratio(4, 10), Fx::ONE)
                        } else {
                            Fx::ONE
                        };
                        victims.push((other, imp.damage * ratio));
                    }
                });
                for (v_idx, dmg) in victims {
                    let was_alive = self.hp[v_idx] > Fx::ZERO;
                    self.hp[v_idx] -= dmg;
                    if was_alive && dmg > Fx::ZERO {
                        let vk = self.kinds[v_idx];
                        if vk == UnitKind::Acu {
                            self.push_tactical_alert(
                                TacticalAlertKind::AcuUnderAttack,
                                self.teams[v_idx],
                                vk,
                                self.pos[v_idx],
                            );
                        } else if vk.blueprint().is_structure {
                            self.push_tactical_alert(
                                TacticalAlertKind::BaseUnderAttack,
                                self.teams[v_idx],
                                vk,
                                self.pos[v_idx],
                            );
                        }
                    }
                    if was_alive && self.hp[v_idx] <= Fx::ZERO {
                        self.credit_kill(imp.shooter_id);
                    }
                }
            } else if let Some(v_idx) = imp.direct_victim {
                let was_alive = self.hp[v_idx] > Fx::ZERO;
                self.hp[v_idx] -= imp.damage;
                if was_alive && imp.damage > Fx::ZERO {
                    let vk = self.kinds[v_idx];
                    if vk == UnitKind::Acu {
                        self.push_tactical_alert(
                            TacticalAlertKind::AcuUnderAttack,
                            self.teams[v_idx],
                            vk,
                            self.pos[v_idx],
                        );
                    } else if vk.blueprint().is_structure {
                        self.push_tactical_alert(
                            TacticalAlertKind::BaseUnderAttack,
                            self.teams[v_idx],
                            vk,
                            self.pos[v_idx],
                        );
                    }
                }
                if was_alive && self.hp[v_idx] <= Fx::ZERO {
                    self.credit_kill(imp.shooter_id);
                }
            }
        }
    }

    fn process_deaths(&mut self) {
        if !self.hp.iter().any(|&h| h <= Fx::ZERO) {
            return;
        }

        // Destroy any carried passengers whose Air Transport was shot down!
        let dead_transports: Vec<EntityId> = (0..self.ids.len())
            .filter(|&i| self.hp[i] <= Fx::ZERO && self.kinds[i].is_transport())
            .map(|i| self.ids[i])
            .collect();
        if !dead_transports.is_empty() {
            for j in 0..self.ids.len() {
                if let Some(tid) = self.transported_by[j] {
                    if dead_transports.contains(&tid) {
                        self.hp[j] = Fx::ZERO;
                        self.transported_by[j] = None;
                    }
                }
            }
        }

        // First check if any ACU, SACU, or T4 Experimental just died -> nuclear/experimental blast!
        let mut acu_blasts: Vec<(TeamId, Vec2Fx)> = Vec::new();
        let mut exp_blasts: Vec<Vec2Fx> = Vec::new();
        let mut paragon_blasts: Vec<Vec2Fx> = Vec::new();
        let mut ythotha_storms: Vec<(TeamId, Vec2Fx)> = Vec::new();
        let mut sacu_blasts: Vec<Vec2Fx> = Vec::new();
        let mut novax_center_died = false;
        for i in 0..self.ids.len() {
            if self.hp[i] <= Fx::ZERO {
                if self.kinds[i] == UnitKind::Acu {
                    acu_blasts.push((self.teams[i], self.pos[i]));
                } else if self.kinds[i] == UnitKind::Sacu {
                    sacu_blasts.push(self.pos[i]);
                } else if self.kinds[i] == UnitKind::Paragon && self.build_progress[i] >= Fx::ONE {
                    paragon_blasts.push(self.pos[i]);
                } else if self.kinds[i].is_experimental()
                    && !self.kinds[i].is_orbital()
                    && self.kinds[i] != UnitKind::YthothaStorm
                {
                    exp_blasts.push(self.pos[i]);
                    if self.kinds[i] == UnitKind::NovaxCenter {
                        novax_center_died = true;
                    }
                    if self.kinds[i] == UnitKind::Ythotha && self.build_progress[i] >= Fx::ONE {
                        ythotha_storms.push((self.teams[i], self.pos[i]));
                    }
                }
            }
        }
        for blast_pos in sacu_blasts {
            let by = self.terrain.sample_height(blast_pos).to_f32();
            self.explosions.push(ExplosionEvent {
                pos: [blast_pos.x.to_f32(), by + 3.0, blast_pos.z.to_f32()],
                radius: 45.0,
                kind: ProjectileKind::AcuBlast,
                is_acu_nuke: false,
            });
            let r = Fx::from_int(45);
            for j in 0..self.ids.len() {
                if self.hp[j] > Fx::ZERO
                    && !self.kinds[j].is_orbital()
                    && (self.pos[j] - blast_pos).length() <= r
                {
                    self.hp[j] -= Fx::from_int(2000);
                }
            }
        }
        for blast_pos in exp_blasts {
            let by = self.terrain.sample_height(blast_pos).to_f32();
            self.explosions.push(ExplosionEvent {
                pos: [blast_pos.x.to_f32(), by + 4.0, blast_pos.z.to_f32()],
                radius: 85.0,
                kind: ProjectileKind::Artillery,
                is_acu_nuke: true,
            });
            let exp_r = Fx::from_int(85);
            for j in 0..self.ids.len() {
                if self.hp[j] <= Fx::ZERO || self.kinds[j].is_orbital() {
                    continue;
                }
                let d = (self.pos[j] - blast_pos).length();
                if d <= exp_r {
                    self.hp[j] -= Fx::from_int(6000);
                }
            }
        }
        // Classic SupCom:FA volatile Aeon Paragon catastrophe: destroying a completed Paragon triggers a full nuclear detonation!
        for blast_pos in paragon_blasts {
            let by = self.terrain.sample_height(blast_pos).to_f32();
            self.explosions.push(ExplosionEvent {
                pos: [blast_pos.x.to_f32(), by + 4.0, blast_pos.z.to_f32()],
                radius: 280.0,
                kind: ProjectileKind::StrategicNuke,
                is_acu_nuke: true,
            });
            let p_r = Fx::from_int(280);
            for j in 0..self.ids.len() {
                if self.hp[j] <= Fx::ZERO || self.kinds[j].is_orbital() {
                    continue;
                }
                if (self.pos[j] - blast_pos).length() <= p_r {
                    self.hp[j] -= Fx::from_int(45000);
                }
            }
        }
        // Classic SupCom:FA Seraphim Ythotha death mechanic: unleashes a roaming Energy Lightning Storm!
        for (s_team, s_pos) in ythotha_storms {
            self.spawn_unit(s_team, UnitKind::YthothaStorm, s_pos);
        }
        // Classic SupCom:FA Novax link — if a Novax Center is destroyed, its linked Orbital Satellite crashes!
        if novax_center_died {
            for t in 0..MAX_PLAYERS as TeamId {
                let alive_centers = (0..self.ids.len())
                    .filter(|&i| {
                        self.teams[i] == t
                            && self.kinds[i] == UnitKind::NovaxCenter
                            && self.hp[i] > Fx::ZERO
                            && self.build_progress[i] >= Fx::ONE
                    })
                    .count();
                let mut kept_sats = 0usize;
                for i in 0..self.ids.len() {
                    if self.teams[i] == t
                        && self.kinds[i] == UnitKind::NovaxSatellite
                        && self.hp[i] > Fx::ZERO
                    {
                        if kept_sats < alive_centers {
                            kept_sats += 1;
                        } else {
                            self.hp[i] = Fx::ZERO;
                        }
                    }
                }
            }
        }
        for (dead_team, blast_pos) in acu_blasts {
            let by = self.terrain.sample_height(blast_pos).to_f32();
            self.explosions.push(ExplosionEvent {
                pos: [blast_pos.x.to_f32(), by + 4.0, blast_pos.z.to_f32()],
                radius: 95.0,
                kind: ProjectileKind::AcuBlast,
                is_acu_nuke: true,
            });
            // Massive Commander explosion damages all nearby units of all teams.
            let nuke_r = Fx::from_int(95);
            for j in 0..self.ids.len() {
                if self.hp[j] > Fx::ZERO && (self.pos[j] - blast_pos).length() <= nuke_r {
                    self.hp[j] -= Fx::from_int(2500);
                }
            }
            // Classic SupCom ACU Assassination: losing your Commander eliminates all your remaining units!
            self.eliminated[dead_team as usize] = true;
            for j in 0..self.ids.len() {
                if self.teams[j] == dead_team {
                    self.hp[j] = Fx::ZERO;
                }
            }
        }

        // Check alliance victory condition when at least one player was eliminated.
        if self.winner.is_none() && self.eliminated.iter().any(|&e| e) {
            let mut surviving_alliances: Vec<(u8, TeamId)> = Vec::new();
            for p in 0..MAX_PLAYERS {
                if self.active_players[p] && !self.eliminated[p] {
                    let al = self.alliances[p];
                    if !surviving_alliances.iter().any(|&(a, _)| a == al) {
                        surviving_alliances.push((al, p as TeamId));
                    }
                }
            }
            if surviving_alliances.len() == 1 {
                let (win_al, rep_team) = surviving_alliances[0];
                self.winner_alliance = Some(win_al);
                self.winner = Some(rep_team);
            } else if surviving_alliances.is_empty() {
                self.winner_alliance = Some(0);
                self.winner = Some(0);
            }
        }

        // Spawn death explosions and reclaimable wrecks (60% of unit mass cost).
        for i in 0..self.ids.len() {
            if self.hp[i] > Fx::ZERO {
                continue;
            }
            if self.kinds[i] != UnitKind::YthothaStorm {
                let d_team = self.teams[i] as usize;
                self.stats[d_team].units_lost = self.stats[d_team].units_lost.saturating_add(1);
            }
            let bp = self.kinds[i].blueprint();
            let p = self.pos[i];
            let py = unit_base_y(&self.terrain, p, &bp).to_f32();
            if self.explosions.len() < 512 && self.kinds[i] != UnitKind::Acu {
                self.explosions.push(ExplosionEvent {
                    pos: [p.x.to_f32(), py + 2.5, p.z.to_f32()],
                    radius: (bp.radius.to_f32() * 2.4).clamp(6.0, 28.0),
                    kind: ProjectileKind::Artillery,
                    is_acu_nuke: false,
                });
            }
            // Spawn reclaimable wreck on land for units/structures with mass cost.
            if bp.mass_cost > 0 && self.terrain.is_pos_passable(p) {
                let wreck_mass = ((bp.mass_cost * 6) / 10).max(5) as i64;
                let pid = self.next_prop_id;
                self.next_prop_id += 1;
                self.props.push(ReclaimProp {
                    id: pid,
                    kind: PropKind::Wreck,
                    pos: p,
                    mass_left: Fx::from_int(wreck_mass),
                    energy_left: Fx::ZERO,
                });
            }
        }

        // Enforce deterministic Wreck cap (50 wrecks per active player -> e.g. 2P=100, 4P=200, 8P=400),
        // evicting the oldest wrecks first while never touching natural Rocks or Trees!
        let active_players_n = self.active_players.iter().filter(|&&a| a).count().max(2);
        let max_wrecks = active_players_n * WRECKS_PER_PLAYER_CAP;
        let wreck_count = self
            .props
            .iter()
            .filter(|p| p.kind == PropKind::Wreck)
            .count();
        if wreck_count > max_wrecks {
            let mut to_remove = wreck_count - max_wrecks;
            self.props.retain(|p| {
                if to_remove > 0 && p.kind == PropKind::Wreck {
                    to_remove -= 1;
                    false
                } else {
                    true
                }
            });
        }

        // In-place compaction preserving strictly ascending `ids` order.
        let mut write = 0usize;
        let len = self.ids.len();
        for read in 0..len {
            if self.hp[read] > Fx::ZERO {
                if write != read {
                    self.ids[write] = self.ids[read];
                    self.teams[write] = self.teams[read];
                    self.kinds[write] = self.kinds[read];
                    self.pos[write] = self.pos[read];
                    self.prev_pos[write] = self.prev_pos[read];
                    self.vel[write] = self.vel[read];
                    self.facing[write] = self.facing[read];
                    self.next_facing[write] = self.next_facing[read];
                    self.turret_dir[write] = self.turret_dir[read];
                    self.orders.swap(write, read);
                    self.radius[write] = self.radius[read];
                    self.max_speed[write] = self.max_speed[read];
                    self.hp[write] = self.hp[read];
                    self.max_hp[write] = self.max_hp[read];
                    self.build_progress[write] = self.build_progress[read];
                    self.active_beam[write] = self.active_beam[read];
                    self.weapon_cooldown[write] = self.weapon_cooldown[read];
                    self.secondary_weapon_cooldown[write] = self.secondary_weapon_cooldown[read];
                    self.overcharge_cooldown[write] = self.overcharge_cooldown[read];
                    self.kills[write] = self.kills[read];
                    self.vet_level[write] = self.vet_level[read];
                    self.shield_hp[write] = self.shield_hp[read];
                    self.shield_max_hp[write] = self.shield_max_hp[read];
                    self.shield_radius[write] = self.shield_radius[read];
                    self.shield_down_ticks[write] = self.shield_down_ticks[read];
                    self.upgrading_to[write] = self.upgrading_to[read];
                    self.upgrade_progress[write] = self.upgrade_progress[read];
                    self.acu_upgrades[write] = self.acu_upgrades[read];
                    self.acu_upgrading[write] = self.acu_upgrading[read];
                    self.sacu_upgrading[write] = self.sacu_upgrading[read];
                    self.nuke_stock[write] = self.nuke_stock[read];
                    self.nuke_charge[write] = self.nuke_charge[read];
                    self.in_combat[write] = self.in_combat[read];
                    self.radar_stealthed[write] = self.radar_stealthed[read];
                    self.transported_by[write] = self.transported_by[read];
                    self.factory_queue.swap(write, read);
                    self.factory_repeat[write] = self.factory_repeat[read];
                    self.factory_paused[write] = self.factory_paused[read];
                    self.factory_progress[write] = self.factory_progress[read];
                    self.factory_rally[write] = self.factory_rally[read];
                }
                write += 1;
            }
        }
        self.ids.truncate(write);
        self.teams.truncate(write);
        self.kinds.truncate(write);
        self.pos.truncate(write);
        self.prev_pos.truncate(write);
        self.vel.truncate(write);
        self.facing.truncate(write);
        self.turret_dir.truncate(write);
        self.orders.truncate(write);
        self.radius.truncate(write);
        self.max_speed.truncate(write);
        self.hp.truncate(write);
        self.max_hp.truncate(write);
        self.build_progress.truncate(write);
        self.active_beam.truncate(write);
        self.weapon_cooldown.truncate(write);
        self.secondary_weapon_cooldown.truncate(write);
        self.overcharge_cooldown.truncate(write);
        self.kills.truncate(write);
        self.vet_level.truncate(write);
        self.shield_hp.truncate(write);
        self.shield_max_hp.truncate(write);
        self.shield_radius.truncate(write);
        self.shield_down_ticks.truncate(write);
        self.upgrading_to.truncate(write);
        self.upgrade_progress.truncate(write);
        self.acu_upgrades.truncate(write);
        self.acu_upgrading.truncate(write);
        self.sacu_upgrading.truncate(write);
        self.nuke_stock.truncate(write);
        self.nuke_charge.truncate(write);
        self.in_combat.truncate(write);
        self.radar_stealthed.truncate(write);
        self.transported_by.truncate(write);
        self.factory_queue.truncate(write);
        self.factory_repeat.truncate(write);
        self.factory_paused.truncate(write);
        self.factory_progress.truncate(write);
        self.factory_rally.truncate(write);

        self.move_targets.truncate(write);
        self.acquired_targets.truncate(write);
        self.secondary_targets.truncate(write);
        self.next_pos.truncate(write);
        self.next_vel.truncate(write);
        self.next_facing.truncate(write);
        self.reached_order.truncate(write);
    }

    fn step_movement_parallel(&mut self) {
        let len = self.ids.len();
        self.next_pos.resize(len, Vec2Fx::ZERO);
        self.next_vel.resize(len, Vec2Fx::ZERO);
        self.next_facing.resize(len, Vec2Fx::new(Fx::ONE, Fx::ZERO));
        self.reached_order.resize(len, false);

        let ids = &self.ids;
        let pos = &self.pos;
        let vel = &self.vel;
        let facing = &self.facing;
        let kinds = &self.kinds;
        let move_targets = &self.move_targets;
        let radius = &self.radius;
        let max_speed = &self.max_speed;
        let transported_by = &self.transported_by;
        let spatial = &self.spatial;
        let terrain = &self.terrain;
        let flow_cache = &self.flow_cache;
        let map_w = Fx::from_int(self.map_width);
        let map_h = Fx::from_int(self.map_height);

        let arrival_radius = Fx::from_int(14);
        let air_arrival_radius = Fx::from_int(48);
        let direct_steer_radius = Fx::from_int(90);
        let sep_strength = Fx::from_int(18);
        let cliff_strength = Fx::from_int(28);
        let blend_new = Fx::from_ratio(40, 100);
        let blend_old = Fx::ONE - blend_new;

        self.next_pos
            .par_iter_mut()
            .zip(self.next_vel.par_iter_mut())
            .zip(self.next_facing.par_iter_mut())
            .zip(self.reached_order.par_iter_mut())
            .enumerate()
            .for_each(|(i, (((out_pos, out_vel), out_facing), out_reached))| {
                let speed = max_speed[i];
                let my_pos = pos[i];
                let my_r = radius[i];

                if speed == Fx::ZERO || transported_by[i].is_some() {
                    *out_pos = my_pos;
                    *out_vel = Vec2Fx::ZERO;
                    *out_facing = facing[i];
                    *out_reached = false;
                    return;
                }

                // Authentic SupCom 3D Aircraft Flight Physics: continuous airspeed, smooth banking curves,
                // holding orbits when idle, and free flight over mountains & ocean!
                if kinds[i].is_air() {
                    let cur_dir = if facing[i].length_sq_raw() > 0 {
                        facing[i]
                    } else {
                        Vec2Fx::new(Fx::ONE, Fx::ZERO)
                    };
                    let mut reached = false;
                    let target_dir = match move_targets[i] {
                        MoveTarget::None => {
                            // Graceful counter-clockwise holding orbit instead of stopping dead in midair!
                            let left_perp = Vec2Fx::new(-cur_dir.z, cur_dir.x);
                            (cur_dir + left_perp.scale(Fx::from_ratio(22, 100))).normalize_or_zero()
                        }
                        MoveTarget::Move { dest, .. } => {
                            let to_dest = dest - my_pos;
                            if to_dest.length() <= air_arrival_radius {
                                reached = true;
                                cur_dir
                            } else {
                                to_dest.normalize_or_zero()
                            }
                        }
                        MoveTarget::Approach { dest, stop_range, .. } => {
                            let to_dest = dest - my_pos;
                            let dist = to_dest.length();
                            if dist <= stop_range.max(Fx::from_int(55)) {
                                // Bank smoothly around the target for continuous dogfight / bombing passes!
                                let tangent = Vec2Fx::new(-to_dest.z, to_dest.x).normalize_or_zero();
                                (to_dest.normalize_or_zero().scale(Fx::from_ratio(35, 100)) + tangent)
                                    .normalize_or_zero()
                            } else {
                                to_dest.normalize_or_zero()
                            }
                        }
                    };

                    // Gentle air-to-air wingtip separation (never collides with ground units!).
                    let mut air_sep = Vec2Fx::ZERO;
                    spatial.query_neighbors(my_pos, 26, |other| {
                        if other == i || !kinds[other].is_air() {
                            return;
                        }
                        let delta = my_pos - pos[other];
                        let min_d = my_r + radius[other] + Fx::from_int(8);
                        let min_raw = min_d.0 as u128;
                        let d_sq = delta.length_sq_raw();
                        if d_sq < min_raw * min_raw && d_sq > 0 {
                            let d = Fx(d_sq.isqrt() as i64);
                            air_sep += Vec2Fx::new(delta.x / d, delta.z / d)
                                .scale((min_d - d) / min_d);
                        }
                    });

                    // Smooth aircraft turn rate (keeps curved banking arcs & prevents 180-deg snaps).
                    let turn_rate = Fx::from_ratio(26, 100);
                    let keep_rate = Fx::ONE - turn_rate;
                    let steer = (target_dir + air_sep.scale(Fx::from_ratio(45, 100))).normalize_or_zero();
                    let next_dir = Vec2Fx::new(
                        cur_dir.x * keep_rate + steer.x * turn_rate,
                        cur_dir.z * keep_rate + steer.z * turn_rate,
                    )
                    .normalize_or_zero();
                    let final_dir = if next_dir.length_sq_raw() > 0 { next_dir } else { cur_dir };
                    let air_vel = final_dir.scale(speed);
                    let margin = Fx::from_int(80);
                    let next_p = Vec2Fx::new(
                        (my_pos.x + air_vel.x * TICK_DT).clamp(margin, map_w - margin),
                        (my_pos.z + air_vel.z * TICK_DT).clamp(margin, map_h - margin),
                    );
                    *out_pos = next_p;
                    *out_vel = air_vel;
                    *out_facing = final_dir;
                    *out_reached = reached;
                    return;
                }

                let is_naval = kinds[i].is_naval();
                let is_sub = kinds[i].is_submerged();
                let domain = if is_naval {
                    NavDomain::Naval
                } else {
                    NavDomain::Land
                };
                let eff_arrival = if is_naval {
                    Fx::from_int(22)
                } else {
                    arrival_radius
                };

                let mut desired = Vec2Fx::ZERO;
                let mut reached = false;
                let mut move_dest: Option<Vec2Fx> = None;
                match move_targets[i] {
                    MoveTarget::None => {}
                    MoveTarget::Move { dest, flow_goal } => {
                        move_dest = Some(dest);
                        let to_dest = dest - my_pos;
                        let dist = to_dest.length();
                        if dist <= eff_arrival {
                            reached = true;
                        } else if dist <= direct_steer_radius {
                            desired = to_dest.normalize_or_zero().scale(speed);
                        } else {
                            desired = flow_cache
                                .sample_dir_domain(domain, flow_goal, terrain, my_pos)
                                .scale(speed);
                        }
                    }
                    MoveTarget::Approach {
                        dest,
                        flow_goal,
                        stop_range,
                    } => {
                        let to_dest = dest - my_pos;
                        let dist = to_dest.length();
                        if dist > stop_range {
                            if dist <= direct_steer_radius {
                                desired = to_dest.normalize_or_zero().scale(speed);
                            } else {
                                desired = flow_cache
                                    .sample_dir_domain(domain, flow_goal, terrain, my_pos)
                                    .scale(speed);
                            }
                        }
                    }
                }

                let my_id = ids[i];
                let has_desired = desired.length_sq_raw() > 0;
                let desired_dir = if has_desired {
                    desired.normalize_or_zero()
                } else {
                    Vec2Fx::ZERO
                };
                let right_dir = Vec2Fx::new(-desired_dir.z, desired_dir.x);
                let left_dir = Vec2Fx::new(desired_dir.z, -desired_dir.x);
                let lat_vel = vel[i].x * right_dir.x + vel[i].z * right_dir.z;

                let mut sep = Vec2Fx::ZERO;
                let mut bldg_push = Vec2Fx::ZERO;
                let mut bldg_avoid = Vec2Fx::ZERO;
                let mut dest_blocked_arrived = false;

                // Wide search radius so units detect large Factories (r=16..18) well before contact.
                let search_r = my_r.floor_int() + if is_naval { 48 } else { 42 };
                spatial.query_neighbors(my_pos, search_r, |other| {
                    if other == i || kinds[other].is_air() || transported_by[other].is_some() {
                        return;
                    }
                    let is_struct = max_speed[other] == Fx::ZERO;
                    // Keep land units, surface ships, and submerged submarines in clean non-blocking layers!
                    if kinds[other].is_naval() != is_naval {
                        return;
                    }
                    if !is_struct && kinds[other].is_submerged() != is_sub {
                        return;
                    }

                    if is_struct {
                        let b_pos = pos[other];
                        let b_r = radius[other];
                        let b_margin = if is_naval { Fx::from_int(5) } else { Fx::from_int(2) };
                        let clear_r = my_r + b_r + b_margin;
                        let from_b = my_pos - b_pos;
                        let d_sq = from_b.length_sq_raw();
                        let dist = if d_sq > 0 {
                            Fx(d_sq.isqrt() as i64)
                        } else {
                            Fx::ZERO
                        };

                        // If our Move destination lies inside this building's footprint and we have
                        // walked right up to its edge, consider the move arrived instead of orbiting forever.
                        if let Some(dest) = move_dest {
                            if dist <= clear_r + Fx::from_int(6)
                                && (dest - b_pos).length() < b_r + my_r + Fx::from_int(4)
                            {
                                dest_blocked_arrived = true;
                            }
                        }

                        // A) Predictive lookahead steering: smoothly curve around static structures
                        // well before hitting them head-on.
                        if has_desired {
                            let to_b = b_pos - my_pos;
                            let ahead = to_b.x * desired_dir.x + to_b.z * desired_dir.z;
                            let cross = to_b.x * right_dir.x + to_b.z * right_dir.z;
                            let lookahead = clear_r + Fx::from_int(if is_naval { 24 } else { 20 });
                            let corridor = clear_r + Fx::from_int(4);
                            if ahead > -b_r && ahead < lookahead && cross.abs() < corridor {
                                let side_dir = if cross > Fx::from_ratio(1, 2) {
                                    left_dir
                                } else if cross < -Fx::from_ratio(1, 2) {
                                    right_dir
                                } else if lat_vel > Fx::from_int(2) {
                                    right_dir
                                } else if lat_vel < -Fx::from_int(2) {
                                    left_dir
                                } else if (my_id & 1) == 0 {
                                    left_dir
                                } else {
                                    right_dir
                                };
                                let fwd_t = ((lookahead - ahead.max(Fx::ZERO)) / lookahead)
                                    .clamp(Fx::ZERO, Fx::ONE);
                                let lat_t =
                                    ((corridor - cross.abs()) / corridor).clamp(Fx::ZERO, Fx::ONE);
                                let weight = (Fx::from_ratio(55, 100) + fwd_t * Fx::from_ratio(95, 100))
                                    * (Fx::from_ratio(35, 100) + lat_t * Fx::from_ratio(85, 100));
                                bldg_avoid += side_dir.scale(speed * weight);
                            }
                        }

                        // B) Close-range radial push-out + tangential wall-slide so head-on contact
                        // converts forward velocity cleanly into gliding around the perimeter.
                        if dist < clear_r + Fx::from_int(2) {
                            let n = if dist.0 > 0 {
                                Vec2Fx::new(from_b.x / dist, from_b.z / dist)
                            } else if (my_id & 1) == 0 {
                                Vec2Fx::new(Fx::ONE, Fx::ZERO)
                            } else {
                                Vec2Fx::new(Fx::ZERO, Fx::ONE)
                            };
                            if dist < clear_r {
                                bldg_push += n.scale((clear_r - dist) * Fx::from_int(28));
                            }
                            if has_desired {
                                let inward = -(desired.x * n.x + desired.z * n.z);
                                if inward > Fx::ZERO {
                                    // Cancel inward velocity component into the wall.
                                    bldg_push += n.scale(inward);
                                    // Redirect blocked speed cleanly along the building's tangent.
                                    let t_left = Vec2Fx::new(n.z, -n.x);
                                    let t_right = Vec2Fx::new(-n.z, n.x);
                                    let d_dot = desired.x * t_left.x + desired.z * t_left.z;
                                    let v_dot = vel[i].x * t_left.x + vel[i].z * t_left.z;
                                    let tangent = if d_dot > Fx::from_int(2) {
                                        t_left
                                    } else if d_dot < -Fx::from_int(2) {
                                        t_right
                                    } else if v_dot > Fx::from_int(2) {
                                        t_left
                                    } else if v_dot < -Fx::from_int(2) {
                                        t_right
                                    } else if (my_id & 1) == 0 {
                                        t_left
                                    } else {
                                        t_right
                                    };
                                    bldg_avoid += tangent
                                        .scale(inward.max(speed * Fx::from_ratio(75, 100)));
                                }
                            }
                        }
                        return;
                    }

                    // Mobile-to-mobile soft separation (+ gentle slip when blocked head-on).
                    let delta = my_pos - pos[other];
                    let min_dist = my_r + radius[other] + if is_naval { Fx::from_int(4) } else { Fx::ONE };
                    let min_dist_raw = min_dist.0 as u128;
                    let dist_sq_raw = delta.length_sq_raw();
                    if dist_sq_raw < min_dist_raw * min_dist_raw {
                        if dist_sq_raw == 0 {
                            let push = if i < other { Fx::ONE } else { Fx::NEG_ONE };
                            sep += Vec2Fx::new(push, Fx::ZERO);
                        } else {
                            let dist = Fx(dist_sq_raw.isqrt() as i64);
                            let overlap = min_dist - dist;
                            let dir = Vec2Fx::new(delta.x / dist, delta.z / dist);
                            sep += dir.scale(overlap);
                            if has_desired {
                                let inward = -(desired_dir.x * dir.x + desired_dir.z * dir.z);
                                if inward > Fx::from_ratio(65, 100) {
                                    let slip = if (my_id & 1) == 0 {
                                        Vec2Fx::new(dir.z, -dir.x)
                                    } else {
                                        Vec2Fx::new(-dir.z, dir.x)
                                    };
                                    sep += slip.scale(overlap * Fx::from_ratio(65, 100));
                                }
                            }
                        }
                    }
                });

                if dest_blocked_arrived {
                    reached = true;
                    desired = Vec2Fx::ZERO;
                    bldg_avoid = Vec2Fx::ZERO;
                }

                let cliff_push = cliff_avoidance_domain(terrain, domain, my_pos).scale(cliff_strength);

                let (b_new, b_old) = if is_naval {
                    (Fx::from_ratio(22, 100), Fx::from_ratio(78, 100))
                } else {
                    (blend_new, blend_old)
                };
                let combined = (desired + bldg_avoid + bldg_push + sep.scale(sep_strength) + cliff_push)
                    .clamp_length(speed);
                let smoothed_vel = Vec2Fx::new(
                    vel[i].x * b_old + combined.x * b_new,
                    vel[i].z * b_old + combined.z * b_new,
                )
                .clamp_length(speed);

                let candidate = Vec2Fx::new(
                    (my_pos.x + smoothed_vel.x * TICK_DT).clamp(my_r, map_w - my_r),
                    (my_pos.z + smoothed_vel.z * TICK_DT).clamp(my_r, map_h - my_r),
                );

                let mut final_pos = if terrain.is_pos_navigable(domain, candidate) {
                    candidate
                } else {
                    let slide_x = Vec2Fx::new(candidate.x, my_pos.z);
                    let slide_z = Vec2Fx::new(my_pos.x, candidate.z);
                    if terrain.is_pos_navigable(domain, slide_x) {
                        slide_x
                    } else if terrain.is_pos_navigable(domain, slide_z) {
                        slide_z
                    } else {
                        my_pos
                    }
                };

                // Hard non-penetration projection against static building footprints so even dense
                // armies can never squeeze a unit inside a Radar, Factory, or Wall.
                let clamp_r = my_r.floor_int() + 24;
                spatial.query_neighbors(final_pos, clamp_r, |other| {
                    if other == i
                        || max_speed[other] != Fx::ZERO
                        || kinds[other].is_air()
                        || kinds[other].is_naval() != is_naval
                    {
                        return;
                    }
                    let hard_r = my_r + radius[other] + Fx::HALF;
                    let from_b = final_pos - pos[other];
                    let d_sq = from_b.length_sq_raw();
                    let hr_raw = hard_r.0 as u128;
                    if d_sq < hr_raw * hr_raw {
                        let n = if d_sq > 0 {
                            let d = Fx(d_sq.isqrt() as i64);
                            Vec2Fx::new(from_b.x / d, from_b.z / d)
                        } else if (my_id & 1) == 0 {
                            Vec2Fx::new(Fx::ONE, Fx::ZERO)
                        } else {
                            Vec2Fx::new(Fx::ZERO, Fx::ONE)
                        };
                        let pushed = Vec2Fx::new(
                            (pos[other].x + n.x * hard_r).clamp(my_r, map_w - my_r),
                            (pos[other].z + n.z * hard_r).clamp(my_r, map_h - my_r),
                        );
                        if terrain.is_pos_navigable(domain, pushed) {
                            final_pos = pushed;
                        }
                    }
                });

                *out_pos = final_pos;
                *out_vel = smoothed_vel;
                *out_facing = if smoothed_vel.length_sq_raw() > 0 {
                    smoothed_vel.normalize_or_zero()
                } else {
                    facing[i]
                };
                *out_reached = reached;
            });

        std::mem::swap(&mut self.pos, &mut self.next_pos);
        std::mem::swap(&mut self.vel, &mut self.next_vel);
        std::mem::swap(&mut self.facing, &mut self.next_facing);
        for (i, &reached) in self.reached_order.iter().enumerate() {
            if reached {
                // Transports pop Load/Unload/Ferry orders inside `step_transports()` once boarding/drop executes!
                if matches!(
                    self.orders[i].front(),
                    Some(
                        UnitOrder::LoadTransport { .. }
                            | UnitOrder::UnloadTransport { .. }
                            | UnitOrder::Ferry { .. }
                    )
                ) {
                    continue;
                }
                if let Some(front) = self.orders[i].pop_front() {
                    // SupCom Patrol loops continuously back to the end of the order queue!
                    if matches!(front, UnitOrder::Patrol { .. }) {
                        self.orders[i].push_back(front);
                    }
                }
            }
        }
    }

    fn step_economy_and_production(&mut self) {
        self.active_beam.fill(None);

        let mut mass_cap = [Fx::ZERO; MAX_PLAYERS];
        let mut energy_cap = [Fx::ZERO; MAX_PLAYERS];
        let mut mass_inc = [Fx::ZERO; MAX_PLAYERS];
        let mut energy_inc = [Fx::ZERO; MAX_PLAYERS];
        let mut req_mass = [Fx::ZERO; MAX_PLAYERS];
        let mut req_energy = [Fx::ZERO; MAX_PLAYERS];

        let mut mass_storages: Vec<(TeamId, Vec2Fx, UnitKind)> = Vec::new();
        let mut energy_storages: Vec<(TeamId, Vec2Fx, UnitKind)> = Vec::new();
        let mut power_gens: Vec<(TeamId, Vec2Fx, UnitKind)> = Vec::new();

        let res_inc_mult = Fx::from_int(self.mods.resource_mult.income_mult());
        let res_cap_mult = Fx::from_int(self.mods.resource_mult.storage_mult());
        let bp_mult = if self.mods.build_power_2x {
            Fx::from_int(2)
        } else {
            Fx::ONE
        };

        // Pass 1: collect completed adjacency providers (Mass/Energy Storage & Power Generators/Hydro).
        for i in 0..self.ids.len() {
            if self.build_progress[i] < Fx::ONE {
                continue;
            }
            let k = self.kinds[i];
            if k == UnitKind::MassStorage {
                mass_storages.push((self.teams[i], self.pos[i], k));
            } else if k == UnitKind::EnergyStorage {
                energy_storages.push((self.teams[i], self.pos[i], k));
            } else if is_pgen_or_hydro(k) {
                power_gens.push((self.teams[i], self.pos[i], k));
            }
        }

        // Helper closure: compute PGen/Hydro energy discount multiplier (up to -50%) for a structure.
        let pgen_discount_for = |team: TeamId, pos: Vec2Fx, kind: UnitKind| -> Fx {
            if !receives_energy_adjacency(kind) {
                return Fx::ONE;
            }
            let mut pct = 0i64;
            for &(pg_team, pg_pos, pg_kind) in &power_gens {
                if pg_team != team {
                    continue;
                }
                if let Some((AdjacencyKind::EnergyDiscount, max_d)) =
                    adjacency_link_spec(kind, pg_kind)
                {
                    let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                    if (pg_pos - pos).length_sq_raw() <= lim_sq {
                        pct += pgen_energy_discount_pct(pg_kind);
                        if pct >= 50 {
                            pct = 50;
                            break;
                        }
                    }
                }
            }
            Fx::from_ratio(100 - pct, 100)
        };

        // Pass 2: sum base income, storage caps, and adjacency-adjusted upkeep & output!
        for i in 0..self.ids.len() {
            if self.build_progress[i] < Fx::ONE {
                continue;
            }
            let team_u8 = self.teams[i];
            let team = team_u8 as usize;
            let k = self.kinds[i];
            let bp = k.blueprint();
            mass_cap[team] += bp.mass_storage * res_cap_mult;
            energy_cap[team] += bp.energy_storage * res_cap_mult;
            let e_disc = pgen_discount_for(team_u8, self.pos[i], k);

            if k.is_mass_fabricator() {
                // Mass Fabricators automatically throttle off during Energy stalls (never crash shields/radar!).
                let fab_online = self.mods.nothing_but_time
                    || (self.economies[team].energy_stored >= Fx::from_int(500)
                        && self.economies[team].energy_efficiency >= Fx::from_ratio(80, 100));
                if fab_online {
                    let mut adj_ms = 0i64;
                    for &(st_team, st_pos, st_k) in &mass_storages {
                        if st_team == team_u8 {
                            if let Some((AdjacencyKind::MassOutput, max_d)) =
                                adjacency_link_spec(k, st_k)
                            {
                                let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                                if (st_pos - self.pos[i]).length_sq_raw() <= lim_sq {
                                    adj_ms += 1;
                                    if adj_ms >= 4 {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    let base_gen = bp.mass_gen * res_inc_mult;
                    mass_inc[team] += base_gen + (base_gen * Fx::from_int(adj_ms)) / Fx::from_int(8);
                    req_energy[team] += bp.energy_upkeep * e_disc;
                }
            } else {
                mass_inc[team] += bp.mass_gen * res_inc_mult;
                energy_inc[team] += bp.energy_gen * res_inc_mult;
                req_energy[team] += bp.energy_upkeep * e_disc;

                // Mex + Mass Storage (+12.5% per storage, up to +50%)
                if is_mex_kind(k) {
                    let mut adj = 0i64;
                    for &(st_team, st_pos, st_k) in &mass_storages {
                        if st_team == team_u8 {
                            if let Some((AdjacencyKind::MassOutput, max_d)) =
                                adjacency_link_spec(k, st_k)
                            {
                                let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                                if (st_pos - self.pos[i]).length_sq_raw() <= lim_sq {
                                    adj += 1;
                                    if adj >= 4 {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if adj > 0 {
                        let base_gen = bp.mass_gen * res_inc_mult;
                        mass_inc[team] += (base_gen * Fx::from_int(adj)) / Fx::from_int(8);
                    }
                }

                // PGen / Hydro + Energy Storage (+12.5% per storage, up to +50%)
                if is_pgen_or_hydro(k) {
                    let mut adj_es = 0i64;
                    for &(st_team, st_pos, st_k) in &energy_storages {
                        if st_team == team_u8 {
                            if let Some((AdjacencyKind::EnergyOutput, max_d)) =
                                adjacency_link_spec(k, st_k)
                            {
                                let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                                if (st_pos - self.pos[i]).length_sq_raw() <= lim_sq {
                                    adj_es += 1;
                                    if adj_es >= 4 {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if adj_es > 0 {
                        let base_e = bp.energy_gen * res_inc_mult;
                        energy_inc[team] += (base_e * Fx::from_int(adj_es)) / Fx::from_int(8);
                    }
                }
            }
            if self.unit_has_acu_upgrade(i, AcuUpgrade::PersonalShield) {
                req_energy[team] += Fx::from_int(80);
            }
            if self.unit_has_sacu_preset(i, SacuPreset::RasEconomy) {
                mass_inc[team] += Fx::from_int(12) * res_inc_mult;
                energy_inc[team] += Fx::from_int(1000) * res_inc_mult;
            } else if self.unit_has_sacu_preset(i, SacuPreset::CombatShield) {
                req_energy[team] += Fx::from_int(140);
            }
        }

        let mut depleted_props = Vec::new();
        for i in 0..self.ids.len() {
            // Units currently aboard an Air Transport are carried inside its hull.
            if self.transported_by[i].is_some() {
                continue;
            }
            let bp = self.kinds[i].blueprint();
            if bp.build_power <= Fx::ZERO {
                continue;
            }
            let Some(UnitOrder::Reclaim { prop_id, .. }) = self.orders[i].front().copied() else {
                continue;
            };
            let Some(p_idx) = self.props.iter().position(|p| p.id == prop_id) else {
                self.orders[i].pop_front();
                continue;
            };
            let prop_pos = self.props[p_idx].pos;
            let dist = (prop_pos - self.pos[i]).length();
            if dist <= bp.build_range + Fx::from_int(8) {
                let team = self.teams[i] as usize;
                let max_m = bp.build_power * Fx::from_ratio(3, 2) * TICK_DT;
                let max_e = bp.build_power * Fx::from_int(15) * TICK_DT;
                let harvested_m = self.props[p_idx].mass_left.min(max_m);
                let harvested_e = self.props[p_idx].energy_left.min(max_e);

                self.props[p_idx].mass_left -= harvested_m;
                self.props[p_idx].energy_left -= harvested_e;

                mass_inc[team] += harvested_m / TICK_DT;
                energy_inc[team] += harvested_e / TICK_DT;
                self.active_beam[i] = Some((prop_pos, BeamKind::Reclaim));

                let depleted = self.props[p_idx].mass_left <= Fx::ZERO
                    && self.props[p_idx].energy_left <= Fx::ZERO;
                if (depleted || self.tick % 10 == 0) && self.reclaim_popups.len() < 32 {
                    let m_pop = if depleted {
                        (harvested_m.to_f32().round() as u32)
                            .max(if harvested_m > Fx::ZERO { 5 } else { 0 })
                    } else {
                        (harvested_m / TICK_DT).to_f32().round() as u32
                    };
                    let e_pop = if depleted {
                        (harvested_e.to_f32().round() as u32)
                            .max(if harvested_e > Fx::ZERO { 5 } else { 0 })
                    } else {
                        (harvested_e / TICK_DT).to_f32().round() as u32
                    };
                    if m_pop > 0 || e_pop > 0 {
                        let py = self.terrain.sample_height(prop_pos).to_f32().max(WATER_LEVEL_M_F32) + 8.0;
                        self.reclaim_popups.push(ReclaimPopupEvent {
                            team: self.teams[i],
                            pos: [prop_pos.x.to_f32(), py, prop_pos.z.to_f32()],
                            mass: m_pop,
                            energy: e_pop,
                        });
                    }
                }

                if depleted {
                    depleted_props.push(prop_id);
                    self.orders[i].pop_front();
                }
            }
        }
        if !depleted_props.is_empty() {
            self.props.retain(|p| !depleted_props.contains(&p.id));
        }

        struct BuildWork {
            builder_idx: usize,
            target_idx: usize,
            team: usize,
            progress_delta: Fx,
        }
        struct RepairWork {
            builder_idx: usize,
            target_idx: usize,
            team: usize,
            hp_delta: Fx,
        }
        struct FactoryAssist {
            builder_idx: usize,
            factory_idx: usize,
            build_power: Fx,
        }

        let mut build_works: Vec<BuildWork> = Vec::new();
        let mut repair_works: Vec<RepairWork> = Vec::new();
        let mut factory_assists: Vec<FactoryAssist> = Vec::new();
        let mut patrol_depleted_props: Vec<u32> = Vec::new();
        let initial_len = self.ids.len();

        for i in 0..initial_len {
            let bp_val = self.unit_build_power(i);
            let build_range = self.unit_build_range(i);
            if bp_val <= Fx::ZERO
                || self.build_progress[i] < Fx::ONE
                || self.transported_by[i].is_some()
                || self.acu_upgrading[i].is_some()
            {
                continue;
            }
            let team = self.teams[i];
            let Some(front) = self.orders[i].front().copied() else {
                continue;
            };

            match front {
                UnitOrder::BuildStructure {
                    kind,
                    pos,
                    flow_goal,
                    target_entity,
                } => {
                    let s_bp = kind.blueprint();
                    let shore_bonus = if s_bp.is_naval {
                        Fx::from_int(72)
                    } else {
                        Fx::ZERO
                    };
                    let dist = (pos - self.pos[i]).length();
                    if dist > build_range + s_bp.radius + shore_bonus {
                        continue;
                    }

                    let target_id = if let Some(tid) = target_entity {
                        tid
                    } else {
                        let existing = (0..self.ids.len()).find(|&j| {
                            self.teams[j] == team
                                && self.kinds[j] == kind
                                && (self.pos[j] - pos).length() < Fx::from_int(10)
                        });
                        if let Some(ex_idx) = existing {
                            let tid = self.ids[ex_idx];
                            if let Some(front_mut) = self.orders[i].front_mut() {
                                *front_mut = UnitOrder::BuildStructure {
                                    kind,
                                    pos: self.pos[ex_idx],
                                    flow_goal,
                                    target_entity: Some(tid),
                                };
                            }
                            tid
                        } else {
                            let (snapped, valid) = self.validate_placement(kind, pos);
                            if !valid {
                                self.orders[i].pop_front();
                                continue;
                            }
                            let tid = self.spawn_unit_with_progress(
                                team,
                                kind,
                                snapped,
                                Fx::from_ratio(1, 100),
                            );
                            if let Some(front_mut) = self.orders[i].front_mut() {
                                *front_mut = UnitOrder::BuildStructure {
                                    kind,
                                    pos: snapped,
                                    flow_goal,
                                    target_entity: Some(tid),
                                };
                            }
                            tid
                        }
                    };

                    let Some(t_idx) = self.find_index(target_id) else {
                        self.orders[i].pop_front();
                        continue;
                    };
                    if self.build_progress[t_idx] >= Fx::ONE {
                        self.orders[i].pop_front();
                        continue;
                    }

                    let bt = Fx::from_int(s_bp.build_time.max(1) as i64);
                    let frac_per_sec = bp_val / bt;
                    req_mass[team as usize] += Fx::from_int(s_bp.mass_cost as i64) * frac_per_sec;
                    req_energy[team as usize] +=
                        Fx::from_int(s_bp.energy_cost as i64) * frac_per_sec;

                    build_works.push(BuildWork {
                        builder_idx: i,
                        target_idx: t_idx,
                        team: team as usize,
                        progress_delta: frac_per_sec * TICK_DT,
                    });
                }
                UnitOrder::Assist { target_entity } | UnitOrder::Guard { target_entity } => {
                    let is_guard = matches!(front, UnitOrder::Guard { .. });
                    let Some(t_idx) = self.find_index(target_entity) else {
                        self.orders[i].pop_front();
                        continue;
                    };
                    if !self.are_allies(self.teams[t_idx], team) {
                        self.orders[i].pop_front();
                        continue;
                    }

                    let resolved_idx = if self.kinds[t_idx].is_builder() {
                        match self.orders[t_idx].front().copied() {
                            Some(UnitOrder::BuildStructure {
                                target_entity: Some(sub_id),
                                ..
                            }) => self.find_index(sub_id).or(Some(t_idx)),
                            _ => Some(t_idx),
                        }
                    } else {
                        Some(t_idx)
                    };

                    let Some(work_idx) = resolved_idx else {
                        continue;
                    };

                    let work_bp = self.kinds[work_idx].blueprint();
                    let shore_bonus = if work_bp.is_naval {
                        Fx::from_int(72)
                    } else {
                        Fx::ZERO
                    };
                    let dist = (self.pos[work_idx] - self.pos[i]).length();
                    if dist > build_range + work_bp.radius + shore_bonus + Fx::from_int(8) {
                        continue;
                    }

                    if self.build_progress[work_idx] < Fx::ONE {
                        let bt = Fx::from_int(work_bp.build_time.max(1) as i64);
                        let frac_per_sec = bp_val / bt;
                        req_mass[team as usize] +=
                            Fx::from_int(work_bp.mass_cost as i64) * frac_per_sec;
                        req_energy[team as usize] +=
                            Fx::from_int(work_bp.energy_cost as i64) * frac_per_sec;
                        build_works.push(BuildWork {
                            builder_idx: i,
                            target_idx: work_idx,
                            team: team as usize,
                            progress_delta: frac_per_sec * TICK_DT,
                        });
                    } else if self.hp[work_idx] < self.max_hp[work_idx] {
                        // Stream affordable SupCom repair (25% build cost rate, fast HP restoration)!
                        let bt = Fx::from_int(work_bp.build_time.max(80) as i64);
                        let frac_per_sec = (bp_val * Fx::from_int(2)) / bt;
                        req_mass[team as usize] +=
                            Fx::from_int(work_bp.mass_cost.max(20) as i64) * frac_per_sec * Fx::from_ratio(1, 4);
                        req_energy[team as usize] +=
                            Fx::from_int(work_bp.energy_cost.max(100) as i64) * frac_per_sec * Fx::from_ratio(1, 4);
                        let hp_delta = (self.max_hp[work_idx] * frac_per_sec * TICK_DT)
                            .max(bp_val * Fx::from_int(6) * TICK_DT);
                        repair_works.push(RepairWork {
                            builder_idx: i,
                            target_idx: work_idx,
                            team: team as usize,
                            hp_delta,
                        });
                    } else if self.upgrading_to[work_idx].is_some()
                        || self.acu_upgrading[work_idx].is_some()
                        || self.sacu_upgrading[work_idx].is_some()
                        || self.kinds[work_idx]
                            .silo_ammo_spec()
                            .is_some_and(|(max_s, _, _, _)| self.nuke_stock[work_idx] < max_s)
                    {
                        // Engineers assisting an upgrading Mex/Factory/ACU or loading Nuke Silo/SMD contribute build power!
                        factory_assists.push(FactoryAssist {
                            builder_idx: i,
                            factory_idx: work_idx,
                            build_power: bp_val,
                        });
                    } else if self.kinds[work_idx].is_factory() {
                        if !self.factory_queue[work_idx].is_empty() && !self.factory_paused[work_idx] {
                            factory_assists.push(FactoryAssist {
                                builder_idx: i,
                                factory_idx: work_idx,
                                build_power: bp_val,
                            });
                        }
                    } else if work_idx == t_idx && !is_guard && !self.kinds[t_idx].is_builder() {
                        self.orders[i].pop_front();
                    }
                }
                UnitOrder::Patrol { .. } => {
                    // Iconic SupCom Engineer Patrol: automatically Repair damaged allies, Assist construction,
                    // or Reclaim nearby rocks/wrecks/trees along the patrol route!
                    let range = build_range + Fx::from_int(24);
                    let mut found_repair: Option<usize> = None;
                    let mut found_build: Option<usize> = None;
                    for j in 0..initial_len {
                        if j == i
                            || !self.are_allies(self.teams[j], team)
                            || self.transported_by[j].is_some()
                        {
                            continue;
                        }
                        let j_r = self.radius[j];
                        let d = (self.pos[j] - self.pos[i]).length();
                        if d <= range + j_r {
                            if self.build_progress[j] < Fx::ONE && found_build.is_none() {
                                found_build = Some(j);
                            } else if self.build_progress[j] >= Fx::ONE
                                && self.hp[j] < self.max_hp[j]
                                && found_repair.is_none()
                            {
                                found_repair = Some(j);
                            }
                        }
                    }
                    if let Some(r_idx) = found_repair {
                        let work_bp = self.kinds[r_idx].blueprint();
                        let bt = Fx::from_int(work_bp.build_time.max(80) as i64);
                        let frac_per_sec = (bp_val * Fx::from_int(2)) / bt;
                        req_mass[team as usize] +=
                            Fx::from_int(work_bp.mass_cost.max(20) as i64) * frac_per_sec * Fx::from_ratio(1, 4);
                        req_energy[team as usize] +=
                            Fx::from_int(work_bp.energy_cost.max(100) as i64) * frac_per_sec * Fx::from_ratio(1, 4);
                        let hp_delta = (self.max_hp[r_idx] * frac_per_sec * TICK_DT)
                            .max(bp_val * Fx::from_int(6) * TICK_DT);
                        repair_works.push(RepairWork {
                            builder_idx: i,
                            target_idx: r_idx,
                            team: team as usize,
                            hp_delta,
                        });
                    } else if let Some(b_idx) = found_build {
                        let work_bp = self.kinds[b_idx].blueprint();
                        let bt = Fx::from_int(work_bp.build_time.max(1) as i64);
                        let frac_per_sec = bp_val / bt;
                        req_mass[team as usize] +=
                            Fx::from_int(work_bp.mass_cost as i64) * frac_per_sec;
                        req_energy[team as usize] +=
                            Fx::from_int(work_bp.energy_cost as i64) * frac_per_sec;
                        build_works.push(BuildWork {
                            builder_idx: i,
                            target_idx: b_idx,
                            team: team as usize,
                            progress_delta: frac_per_sec * TICK_DT,
                        });
                    } else if let Some(p_idx) = self.props.iter().position(|p| {
                        !patrol_depleted_props.contains(&p.id)
                            && (p.pos - self.pos[i]).length() <= range
                    }) {
                        let max_m = bp_val * Fx::from_ratio(3, 2) * TICK_DT;
                        let max_e = bp_val * Fx::from_int(15) * TICK_DT;
                        let harvested_m = self.props[p_idx].mass_left.min(max_m);
                        let harvested_e = self.props[p_idx].energy_left.min(max_e);
                        self.props[p_idx].mass_left -= harvested_m;
                        self.props[p_idx].energy_left -= harvested_e;
                        mass_inc[team as usize] += harvested_m / TICK_DT;
                        energy_inc[team as usize] += harvested_e / TICK_DT;
                        self.active_beam[i] = Some((self.props[p_idx].pos, BeamKind::Reclaim));
                        let p_depleted = self.props[p_idx].mass_left <= Fx::ZERO
                            && self.props[p_idx].energy_left <= Fx::ZERO;
                        if (p_depleted || self.tick % 10 == 0) && self.reclaim_popups.len() < 32 {
                            let m_pop = if p_depleted {
                                (harvested_m.to_f32().round() as u32)
                                    .max(if harvested_m > Fx::ZERO { 5 } else { 0 })
                            } else {
                                (harvested_m / TICK_DT).to_f32().round() as u32
                            };
                            let e_pop = if p_depleted {
                                (harvested_e.to_f32().round() as u32)
                                    .max(if harvested_e > Fx::ZERO { 5 } else { 0 })
                            } else {
                                (harvested_e / TICK_DT).to_f32().round() as u32
                            };
                            if m_pop > 0 || e_pop > 0 {
                                let pp = self.props[p_idx].pos;
                                let py = self.terrain.sample_height(pp).to_f32().max(WATER_LEVEL_M_F32) + 8.0;
                                self.reclaim_popups.push(ReclaimPopupEvent {
                                    team,
                                    pos: [pp.x.to_f32(), py, pp.z.to_f32()],
                                    mass: m_pop,
                                    energy: e_pop,
                                });
                            }
                        }
                        if p_depleted {
                            patrol_depleted_props.push(self.props[p_idx].id);
                        }
                    }
                }
                _ => {}
            }
        }
        if !patrol_depleted_props.is_empty() {
            self.props.retain(|p| !patrol_depleted_props.contains(&p.id));
        }

        struct FactoryWork {
            factory_idx: usize,
            team: usize,
            progress_delta: Fx,
        }
        struct UpgradeWork {
            struct_idx: usize,
            team: usize,
            next_kind: UnitKind,
            progress_delta: Fx,
        }
        struct AcuUpgradeWork {
            acu_idx: usize,
            team: usize,
            upgrade: AcuUpgrade,
            progress_delta: Fx,
        }
        struct SacuUpgradeWork {
            sacu_idx: usize,
            team: usize,
            preset: SacuPreset,
            progress_delta: Fx,
        }
        struct SiloAmmoWork {
            silo_idx: usize,
            team: usize,
            max_stock: u8,
            progress_delta: Fx,
        }
        let mut factory_works: Vec<FactoryWork> = Vec::new();
        let mut upgrade_works: Vec<UpgradeWork> = Vec::new();
        let mut acu_upgrade_works: Vec<AcuUpgradeWork> = Vec::new();
        let mut sacu_upgrade_works: Vec<SacuUpgradeWork> = Vec::new();
        let mut silo_ammo_works: Vec<SiloAmmoWork> = Vec::new();

        let mut team_unit_counts = [0usize; MAX_PLAYERS];
        for i in 0..initial_len {
            let t = self.teams[i] as usize;
            if t < MAX_PLAYERS {
                team_unit_counts[t] += 1;
            }
        }

        // Stream in-place structure upgrades (T1 Mex -> T2 Mex, T1 Factories -> T2 HQs)!
        for u_idx in 0..initial_len {
            let Some(next_kind) = self.upgrading_to[u_idx] else {
                continue;
            };
            if self.build_progress[u_idx] < Fx::ONE || self.hp[u_idx] <= Fx::ZERO {
                continue;
            }
            let team = self.teams[u_idx] as usize;
            let next_bp = next_kind.blueprint();
            let mut total_bp = self.kinds[u_idx]
                .blueprint()
                .build_power
                .max(Fx::from_int(10))
                * bp_mult;
            for assist in &factory_assists {
                if assist.factory_idx == u_idx {
                    total_bp += assist.build_power;
                }
            }
            let bt = Fx::from_int(next_bp.build_time.max(1) as i64);
            let frac_per_sec = total_bp / bt;
            req_mass[team] += Fx::from_int(next_bp.mass_cost as i64) * frac_per_sec;
            req_energy[team] += Fx::from_int(next_bp.energy_cost as i64) * frac_per_sec;
            upgrade_works.push(UpgradeWork {
                struct_idx: u_idx,
                team,
                next_kind,
                progress_delta: frac_per_sec * TICK_DT,
            });
        }

        // Stream in-place ACU Commander Enhancements (Heavy Gun, Personal Shield, T2 Engineering Suite)!
        for a_idx in 0..initial_len {
            let Some(upgrade) = self.acu_upgrading[a_idx] else {
                continue;
            };
            if self.hp[a_idx] <= Fx::ZERO {
                continue;
            }
            let team = self.teams[a_idx] as usize;
            let mut total_bp = self.unit_build_power(a_idx).max(Fx::from_int(10));
            for assist in &factory_assists {
                if assist.factory_idx == a_idx {
                    total_bp += assist.build_power;
                }
            }
            let bt = Fx::from_int(upgrade.build_time().max(1) as i64);
            let frac_per_sec = total_bp / bt;
            req_mass[team] += Fx::from_int(upgrade.mass_cost() as i64) * frac_per_sec;
            req_energy[team] += Fx::from_int(upgrade.energy_cost() as i64) * frac_per_sec;
            acu_upgrade_works.push(AcuUpgradeWork {
                acu_idx: a_idx,
                team,
                upgrade,
                progress_delta: frac_per_sec * TICK_DT,
            });
        }

        // Stream in-place SACU Specialization Presets (RAS Eco / Combat+Shield / Rapid Engineer)!
        for s_idx in 0..initial_len {
            let Some(preset) = self.sacu_upgrading[s_idx] else {
                continue;
            };
            if self.hp[s_idx] <= Fx::ZERO {
                continue;
            }
            let team = self.teams[s_idx] as usize;
            let mut total_bp = self.unit_build_power(s_idx).max(Fx::from_int(25));
            for assist in &factory_assists {
                if assist.factory_idx == s_idx {
                    total_bp += assist.build_power;
                }
            }
            let bt = Fx::from_int(preset.build_time().max(1) as i64);
            let frac_per_sec = total_bp / bt;
            req_mass[team] += Fx::from_int(preset.mass_cost() as i64) * frac_per_sec;
            req_energy[team] += Fx::from_int(preset.energy_cost() as i64) * frac_per_sec;
            sacu_upgrade_works.push(SacuUpgradeWork {
                sacu_idx: s_idx,
                team,
                preset,
                progress_delta: frac_per_sec * TICK_DT,
            });
        }

        // Stream Strategic Nuclear Missiles (NukeSilo) & Anti-Nuke Interceptors (AntiNuke SMD)!
        for s_idx in 0..initial_len {
            if self.build_progress[s_idx] < Fx::ONE || self.hp[s_idx] <= Fx::ZERO {
                continue;
            }
            let Some((max_stock, m_cost, e_cost, bt_i)) = self.kinds[s_idx].silo_ammo_spec() else {
                continue;
            };
            if self.nuke_stock[s_idx] >= max_stock {
                continue;
            }
            let team = self.teams[s_idx] as usize;
            let mut total_bp =
                self.kinds[s_idx].blueprint().build_power.max(Fx::from_int(60)) * bp_mult;
            for assist in &factory_assists {
                if assist.factory_idx == s_idx {
                    total_bp += assist.build_power;
                }
            }
            let bt = Fx::from_int(bt_i.max(1) as i64);
            let frac_per_sec = total_bp / bt;
            let silo_e_disc = pgen_discount_for(self.teams[s_idx], self.pos[s_idx], self.kinds[s_idx]);
            req_mass[team] += Fx::from_int(m_cost as i64) * frac_per_sec;
            req_energy[team] += Fx::from_int(e_cost as i64) * frac_per_sec * silo_e_disc;
            silo_ammo_works.push(SiloAmmoWork {
                silo_idx: s_idx,
                team,
                max_stock,
                progress_delta: frac_per_sec * TICK_DT,
            });
        }

        for f_idx in 0..initial_len {
            if !self.kinds[f_idx].is_factory()
                || self.build_progress[f_idx] < Fx::ONE
                || self.upgrading_to[f_idx].is_some()
                || self.factory_paused[f_idx]
                || self.factory_queue[f_idx].is_empty()
                || team_unit_counts[self.teams[f_idx] as usize] >= self.unit_cap
            {
                continue;
            }
            let team = self.teams[f_idx];
            let unit_kind = *self.factory_queue[f_idx].front().unwrap();
            let u_bp = unit_kind.blueprint();
            let mut total_bp = self.kinds[f_idx].blueprint().build_power * bp_mult;
            for assist in &factory_assists {
                if assist.factory_idx == f_idx {
                    total_bp += assist.build_power;
                }
            }

            let energy_discount = pgen_discount_for(team, self.pos[f_idx], self.kinds[f_idx]);

            let bt = Fx::from_int(u_bp.build_time.max(1) as i64);
            let frac_per_sec = total_bp / bt;
            req_mass[team as usize] += Fx::from_int(u_bp.mass_cost as i64) * frac_per_sec;
            req_energy[team as usize] +=
                Fx::from_int(u_bp.energy_cost as i64) * frac_per_sec * energy_discount;

            factory_works.push(FactoryWork {
                factory_idx: f_idx,
                team: team as usize,
                progress_delta: frac_per_sec * TICK_DT,
            });
        }

        let mut team_eff = [Fx::ONE; MAX_PLAYERS];
        for t in 0..MAX_PLAYERS {
            if !self.active_players[t] {
                continue;
            }
            let (eff_req_m, eff_req_e) = if self.mods.nothing_but_time {
                (Fx::ZERO, Fx::ZERO)
            } else {
                (req_mass[t], req_energy[t])
            };
            team_eff[t] = self.economies[t].resolve_tick(
                TICK_DT,
                mass_cap[t],
                energy_cap[t],
                mass_inc[t],
                energy_inc[t],
                eff_req_m,
                eff_req_e,
            );
            self.stats[t].mass_produced += mass_inc[t] * TICK_DT;
            self.stats[t].energy_produced += energy_inc[t] * TICK_DT;
        }

        let mut completed_novax: Vec<(TeamId, Vec2Fx)> = Vec::new();
        for work in build_works {
            let eff = team_eff[work.team];
            if eff > Fx::ZERO {
                let prev_p = self.build_progress[work.target_idx];
                let next_p = (prev_p + work.progress_delta * eff).min(Fx::ONE);
                self.build_progress[work.target_idx] = next_p;
                let max_hp = self.max_hp[work.target_idx];
                self.hp[work.target_idx] = (max_hp * next_p).max(self.hp[work.target_idx]).min(max_hp);
                self.active_beam[work.builder_idx] =
                    Some((self.pos[work.target_idx], BeamKind::Build));
                if prev_p < Fx::ONE && next_p >= Fx::ONE {
                    let t_team = self.teams[work.target_idx] as usize;
                    let t_kind = self.kinds[work.target_idx];
                    if t_kind.is_experimental() {
                        self.stats[t_team].experimentals_built =
                            self.stats[t_team].experimentals_built.saturating_add(1);
                        self.push_tactical_alert(
                            TacticalAlertKind::ExperimentalBuilt,
                            self.teams[work.target_idx],
                            t_kind,
                            self.pos[work.target_idx],
                        );
                    }
                    if t_kind.blueprint().is_structure {
                        self.stats[t_team].structures_built =
                            self.stats[t_team].structures_built.saturating_add(1);
                    } else {
                        self.stats[t_team].units_built =
                            self.stats[t_team].units_built.saturating_add(1);
                    }
                    // Activate newly completed Shield Generators & Fatboys immediately at full charge!
                    if let Some((sh_max, sh_r, _)) = self.unit_shield_spec(work.target_idx) {
                        self.shield_max_hp[work.target_idx] = sh_max;
                        self.shield_hp[work.target_idx] = sh_max;
                        self.shield_radius[work.target_idx] = sh_r;
                        self.shield_down_ticks[work.target_idx] = 0;
                    }
                    // Newly completed SMD Anti-Nuke comes online with 1 interceptor ready!
                    if self.kinds[work.target_idx] == UnitKind::AntiNuke {
                        self.nuke_stock[work.target_idx] = 1;
                    }
                    // Newly completed T4 Novax Center immediately launches its Orbital Defense Satellite!
                    if self.kinds[work.target_idx] == UnitKind::NovaxCenter {
                        completed_novax.push((self.teams[work.target_idx], self.pos[work.target_idx]));
                    }
                    if self.teams[work.target_idx] == 0 {
                        let tp = self.pos[work.target_idx];
                        let ty = self.terrain.sample_height(tp).to_f32();
                        if self.build_complete_events.len() < 16 {
                            self.build_complete_events
                                .push([tp.x.to_f32(), ty, tp.z.to_f32()]);
                        }
                    }
                }
            }
        }
        for (n_team, n_pos) in completed_novax {
            self.spawn_unit(n_team, UnitKind::NovaxSatellite, n_pos);
        }

        for rw in repair_works {
            let eff = team_eff[rw.team].max(Fx::from_ratio(25, 100));
            let max_hp = self.max_hp[rw.target_idx];
            self.hp[rw.target_idx] = (self.hp[rw.target_idx] + rw.hp_delta * eff).min(max_hp);
            self.active_beam[rw.builder_idx] =
                Some((self.pos[rw.target_idx], BeamKind::Repair));
        }

        for assist in factory_assists {
            let team = self.teams[assist.builder_idx] as usize;
            if team_eff[team] > Fx::ZERO {
                self.active_beam[assist.builder_idx] =
                    Some((self.pos[assist.factory_idx], BeamKind::Build));
            }
        }

        // Advance in-place T1 -> T2 structure upgrades and morph completed structures cleanly!
        for uw in upgrade_works {
            let eff = team_eff[uw.team];
            if eff <= Fx::ZERO {
                continue;
            }
            let idx = uw.struct_idx;
            self.upgrade_progress[idx] += uw.progress_delta * eff;
            if self.upgrade_progress[idx] >= Fx::ONE {
                let next_bp = uw.next_kind.blueprint();
                let old_ratio = (self.hp[idx] / self.max_hp[idx].max(Fx::ONE)).clamp(Fx::from_ratio(1, 4), Fx::ONE);
                self.kinds[idx] = uw.next_kind;
                self.radius[idx] = next_bp.radius;
                self.max_hp[idx] = next_bp.max_hp;
                self.hp[idx] = (next_bp.max_hp * old_ratio).max(self.hp[idx]).min(next_bp.max_hp);
                self.upgrading_to[idx] = None;
                self.upgrade_progress[idx] = Fx::ZERO;
                let u_team = self.teams[idx] as usize;
                self.stats[u_team].structures_built =
                    self.stats[u_team].structures_built.saturating_add(1);
                if self.teams[idx] == 0 {
                    let tp = self.pos[idx];
                    let ty = self.terrain.sample_height(tp).to_f32();
                    if self.build_complete_events.len() < 16 {
                        self.build_complete_events
                            .push([tp.x.to_f32(), ty, tp.z.to_f32()]);
                    }
                }
            }
        }

        // Advance Strategic Nuke Warhead & SMD Interceptor loading!
        for sw in silo_ammo_works {
            let eff = team_eff[sw.team];
            if eff <= Fx::ZERO {
                continue;
            }
            let idx = sw.silo_idx;
            self.nuke_charge[idx] += sw.progress_delta * eff;
            if self.nuke_charge[idx] >= Fx::ONE {
                self.nuke_charge[idx] = Fx::ZERO;
                self.nuke_stock[idx] = (self.nuke_stock[idx] + 1).min(sw.max_stock);
            }
        }

        // Advance ACU Commander Enhancements and apply them upon completion!
        for aw in acu_upgrade_works {
            let eff = team_eff[aw.team];
            if eff <= Fx::ZERO {
                continue;
            }
            let idx = aw.acu_idx;
            self.upgrade_progress[idx] += aw.progress_delta * eff;
            if self.upgrade_progress[idx] >= Fx::ONE {
                self.acu_upgrades[idx] |= aw.upgrade.bit();
                self.acu_upgrading[idx] = None;
                self.upgrade_progress[idx] = Fx::ZERO;
                if aw.upgrade == AcuUpgrade::PersonalShield {
                    if let Some((sh_max, sh_r, _)) = self.unit_shield_spec(idx) {
                        self.shield_max_hp[idx] = sh_max;
                        self.shield_hp[idx] = sh_max;
                        self.shield_radius[idx] = sh_r;
                        self.shield_down_ticks[idx] = 0;
                    }
                }
                if self.teams[idx] == 0 {
                    let tp = self.pos[idx];
                    let ty = self.terrain.sample_height(tp).to_f32();
                    if self.build_complete_events.len() < 16 {
                        self.build_complete_events
                            .push([tp.x.to_f32(), ty, tp.z.to_f32()]);
                    }
                }
            }
        }

        // Advance SACU Specialization Preset upgrades and activate them upon completion!
        for sw in sacu_upgrade_works {
            let eff = team_eff[sw.team];
            if eff <= Fx::ZERO {
                continue;
            }
            let idx = sw.sacu_idx;
            self.upgrade_progress[idx] += sw.progress_delta * eff;
            if self.upgrade_progress[idx] >= Fx::ONE {
                self.acu_upgrades[idx] = sw.preset.bit();
                self.sacu_upgrading[idx] = None;
                self.upgrade_progress[idx] = Fx::ZERO;
                if sw.preset == SacuPreset::CombatShield {
                    if let Some((sh_max, sh_r, _)) = self.unit_shield_spec(idx) {
                        self.shield_max_hp[idx] = sh_max;
                        self.shield_hp[idx] = sh_max;
                        self.shield_radius[idx] = sh_r;
                        self.shield_down_ticks[idx] = 0;
                    }
                }
                if self.teams[idx] == 0 {
                    let tp = self.pos[idx];
                    let ty = self.terrain.sample_height(tp).to_f32();
                    if self.build_complete_events.len() < 16 {
                        self.build_complete_events
                            .push([tp.x.to_f32(), ty, tp.z.to_f32()]);
                    }
                }
            }
        }

        // Recharge & re-ignite completed Energy Shield Generators, Parashields, and ACU Personal Shields!
        for i in 0..initial_len {
            if self.build_progress[i] < Fx::ONE || self.hp[i] <= Fx::ZERO {
                continue;
            }
            let Some((sh_max, _, sh_regen)) = self.unit_shield_spec(i) else {
                continue;
            };
            let team = self.teams[i] as usize;
            let e_eff = self.economies[team].energy_efficiency;
            if self.shield_down_ticks[i] > 0 {
                self.shield_down_ticks[i] -= 1;
                if self.shield_down_ticks[i] == 0 && e_eff >= Fx::HALF {
                    // Re-ignite dome at 30% shield capacity!
                    self.shield_hp[i] = (sh_max * Fx::from_ratio(3, 10)).min(sh_max);
                }
            } else if e_eff >= Fx::HALF && self.shield_hp[i] < sh_max {
                self.shield_hp[i] = (self.shield_hp[i] + sh_regen * TICK_DT * e_eff).min(sh_max);
            }
        }

        let mut completed_rolloffs: Vec<(TeamId, UnitKind, Vec2Fx, Vec2Fx)> = Vec::new();
        for fw in factory_works {
            let eff = team_eff[fw.team];
            if eff <= Fx::ZERO {
                continue;
            }
            self.factory_progress[fw.factory_idx] += fw.progress_delta * eff;
            if self.factory_progress[fw.factory_idx] >= Fx::ONE {
                self.factory_progress[fw.factory_idx] = Fx::ZERO;
                if let Some(kind) = self.factory_queue[fw.factory_idx].pop_front() {
                    if self.factory_repeat[fw.factory_idx] {
                        self.factory_queue[fw.factory_idx].push_back(kind);
                    }
                    let fac_pos = self.pos[fw.factory_idx];
                    let is_mobile_land_fac = matches!(
                        self.kinds[fw.factory_idx],
                        UnitKind::Fatboy | UnitKind::Megalith | UnitKind::Hovatham
                    );
                    let is_mobile_carrier_fac = matches!(
                        self.kinds[fw.factory_idx],
                        UnitKind::Atlantis | UnitKind::Czar | UnitKind::Tempest
                    );
                    let rally = if is_mobile_land_fac {
                        // Mobile T4 Land Factories (Fatboy / Megalith / Hovatham) deploy fresh units right beside their moving flank!
                        let flank = Vec2Fx::new(-self.facing[fw.factory_idx].z, self.facing[fw.factory_idx].x);
                        self.snap_to_passable(
                            fac_pos + flank.scale(Fx::from_int(38)),
                            kind.blueprint().radius,
                        )
                    } else if is_mobile_carrier_fac {
                        // Mobile T4 Air/Naval Carriers (Atlantis / Czar / Tempest) launch craft straight ahead of their moving hull!
                        let min_b = Fx::from_int(32);
                        let max_b = Fx::from_int(DEFAULT_MAP_SIZE_M - 32);
                        let raw = fac_pos + self.facing[fw.factory_idx].scale(Fx::from_int(48));
                        Vec2Fx::new(raw.x.clamp(min_b, max_b), raw.z.clamp(min_b, max_b))
                    } else {
                        self.factory_rally[fw.factory_idx]
                    };
                    let exit_dir = (rally - fac_pos).normalize_or_zero();
                    let exit_dir = if exit_dir.length_sq_raw() > 0 {
                        exit_dir
                    } else {
                        Vec2Fx::new(Fx::ONE, Fx::ZERO)
                    };
                    let rolloff_dist = (self.radius[fw.factory_idx]
                        + kind.blueprint().radius
                        + Fx::from_int(4))
                    .max(Fx::from_int(22));
                    let spawn_pos = fac_pos + exit_dir.scale(rolloff_dist);
                    completed_rolloffs.push((self.teams[fw.factory_idx], kind, spawn_pos, rally));
                }
            }
        }

        for (team, kind, spawn_pos, rally) in completed_rolloffs {
            let uid = self.spawn_unit(team, kind, spawn_pos);
            let t_idx = team as usize;
            self.stats[t_idx].units_built = self.stats[t_idx].units_built.saturating_add(1);
            if kind.is_experimental() {
                self.stats[t_idx].experimentals_built =
                    self.stats[t_idx].experimentals_built.saturating_add(1);
            }
            let idx = self.ids.len() - 1;
            debug_assert_eq!(self.ids[idx], uid);
            // Classic SupCom Factory-to-Ferry Auto-Feed: if a Land Factory's rally point is placed near
            // an allied Air Transport's active Ferry pickup zone, newly built units march directly to the
            // pickup pad so transports automatically airlift them to the front line!
            let ferry_pickup = if kind.is_transportable() {
                let mut best_p: Option<(u128, Vec2Fx)> = None;
                let max_d_sq = (Fx::from_int(115).0 as u128).pow(2);
                for j in 0..self.ids.len() {
                    if !self.are_allies(self.teams[j], team) || !self.kinds[j].is_transport() {
                        continue;
                    }
                    if let Some(UnitOrder::Ferry { pickup, .. }) = self.orders[j].front().copied() {
                        let d_sq = (pickup - rally).length_sq_raw();
                        if d_sq <= max_d_sq && best_p.map_or(true, |b| d_sq < b.0) {
                            best_p = Some((d_sq, pickup));
                        }
                    }
                }
                best_p.map(|(_, p)| p)
            } else {
                None
            };
            let dest = ferry_pickup.unwrap_or(rally);
            let raw_cell = self.terrain.pos_to_cell(dest);
            let domain = if kind.is_naval() {
                NavDomain::Naval
            } else {
                NavDomain::Land
            };
            let flow_goal = self
                .terrain
                .nearest_navigable_cell(domain, raw_cell.0, raw_cell.1);
            if ferry_pickup.is_some() {
                self.orders[idx].push_back(UnitOrder::Move { dest, flow_goal });
            } else {
                self.orders[idx].push_back(UnitOrder::AttackMove { dest, flow_goal });
            }
        }
    }

    /// Deterministic 12-Wave 4-Faction Survival Spawner & Victory Evaluator.
    fn step_survival_waves(&mut self) {
        if self.winner.is_some() {
            return;
        }

        let target_pos = self
            .ids
            .iter()
            .enumerate()
            .find(|&(i, _)| self.teams[i] == 0 && self.kinds[i] == UnitKind::Acu && self.hp[i] > Fx::ZERO)
            .map(|(i, _)| self.pos[i])
            .unwrap_or(self.terrain.spawns[0]);

        // Spawn next scheduled wave!
        if self.survival.wave < self.survival.max_waves && self.tick >= self.survival.next_wave_tick {
            self.survival.wave += 1;
            let wave = self.survival.wave;
            let pct = self.survival.difficulty_pct.max(50);
            let scale = |base: usize| -> usize {
                ((base as u32 * pct + 50) / 100).max(1) as usize
            };

            let wave_plan: Vec<(TeamId, UnitKind, usize)> = match wave {
                1 => vec![
                    (1, UnitKind::MechMarine, scale(5)),
                    (1, UnitKind::Striker, scale(4)),
                    (2, UnitKind::Striker, scale(3)),
                ],
                2 => vec![
                    (2, UnitKind::Striker, scale(5)),
                    (3, UnitKind::Lobo, scale(4)),
                    (2, UnitKind::MobileAa, scale(2)),
                    (1, UnitKind::Bomber, scale(2)),
                ],
                3 => vec![
                    (1, UnitKind::Striker, scale(6)),
                    (2, UnitKind::Lobo, scale(4)),
                    (3, UnitKind::Striker, scale(5)),
                    (1, UnitKind::Interceptor, scale(3)),
                    (2, UnitKind::Bomber, scale(3)),
                ],
                4 => vec![
                    (1, UnitKind::Striker, scale(7)),
                    (2, UnitKind::Lobo, scale(6)),
                    (3, UnitKind::MobileAa, scale(3)),
                    (3, UnitKind::Bomber, scale(4)),
                    (1, UnitKind::Stinger, scale(2)),
                ],
                5 => vec![
                    (1, UnitKind::Pillar, scale(5)),
                    (1, UnitKind::Mongoose, scale(4)),
                    (2, UnitKind::MobileMissileLauncher, scale(3)),
                    (2, UnitKind::MobileShield, scale(2)),
                    (3, UnitKind::Stinger, scale(3)),
                ],
                6 => vec![
                    (2, UnitKind::Pillar, scale(6)),
                    (3, UnitKind::Pillar, scale(5)),
                    (2, UnitKind::T2MobileFlak, scale(3)),
                    (3, UnitKind::MobileMissileLauncher, scale(4)),
                    (1, UnitKind::Stinger, scale(4)),
                ],
                7 => vec![
                    (1, UnitKind::Pillar, scale(6)),
                    (2, UnitKind::Mongoose, scale(6)),
                    (3, UnitKind::MobileMissileLauncher, scale(4)),
                    (1, UnitKind::MobileShield, scale(2)),
                    (2, UnitKind::Stinger, scale(5)),
                    (3, UnitKind::Interceptor, scale(4)),
                ],
                8 => vec![
                    (1, UnitKind::Titan, scale(5)),
                    (1, UnitKind::Percival, scale(4)),
                    (2, UnitKind::MobileHeavyArtillery, scale(3)),
                    (3, UnitKind::HeavyGunship, scale(3)),
                    (1, UnitKind::StrategicBomber, scale(2)),
                ],
                9 => vec![
                    (2, UnitKind::Percival, scale(5)),
                    (3, UnitKind::Titan, scale(6)),
                    (3, UnitKind::MobileHeavyArtillery, scale(4)),
                    (2, UnitKind::AirSuperiorityFighter, scale(5)),
                    (2, UnitKind::HeavyGunship, scale(4)),
                    (3, UnitKind::StrategicBomber, scale(3)),
                ],
                10 => vec![
                    (1, UnitKind::Monkeylord, 1),
                    (3, UnitKind::Fatboy, 1),
                    (1, UnitKind::Titan, scale(5)),
                    (2, UnitKind::Percival, scale(4)),
                    (2, UnitKind::AirSuperiorityFighter, scale(5)),
                    (3, UnitKind::HeavyGunship, scale(3)),
                ],
                11 => vec![
                    (2, UnitKind::GalacticColossus, 1),
                    (3, UnitKind::Ythotha, 1),
                    (1, UnitKind::SoulRipper, 1),
                    (1, UnitKind::Percival, scale(5)),
                    (2, UnitKind::Titan, scale(5)),
                    (3, UnitKind::StrategicBomber, scale(3)),
                ],
                _ => vec![
                    (1, UnitKind::Megalith, 1),
                    (2, UnitKind::GalacticColossus, 1),
                    (3, UnitKind::Ythotha, 1),
                    (2, UnitKind::Czar, 1),
                    (3, UnitKind::Ahwassa, 1),
                    (1, UnitKind::Percival, scale(6)),
                    (2, UnitKind::Titan, scale(6)),
                    (3, UnitKind::HeavyGunship, scale(4)),
                ],
            };

            let mut primary_spawn = self.terrain.spawns[1];
            let raw_goal = self.terrain.pos_to_cell(target_pos);
            let land_goal = self
                .terrain
                .nearest_navigable_cell(NavDomain::Land, raw_goal.0, raw_goal.1);

            for (idx_g, (team, kind, count)) in wave_plan.into_iter().enumerate() {
                let spawn_slot = (team as usize).clamp(1, 3);
                let anchor = self.terrain.spawns[spawn_slot];
                if idx_g == 0 {
                    primary_spawn = anchor;
                }
                let cols = 4usize;
                for n in 0..count {
                    let row = (n / cols) as i64;
                    let col = (n % cols) as i64;
                    let offset = Vec2Fx::from_ints((col - 1) * 32, (row - 1) * 32);
                    let uid = self.spawn_unit(team, kind, anchor + offset);
                    self.survival.total_spawned = self.survival.total_spawned.saturating_add(1);
                    if let Some(u_idx) = self.find_index(uid) {
                        self.orders[u_idx].push_back(UnitOrder::AttackMove {
                            dest: target_pos,
                            flow_goal: land_goal,
                        });
                    }
                }
            }

            self.push_tactical_alert(
                TacticalAlertKind::SurvivalWave,
                wave as TeamId,
                UnitKind::Acu,
                primary_spawn,
            );

            // Next wave interval: 80s for T1 waves, 95s for T2–T4 waves!
            if self.survival.wave < self.survival.max_waves {
                let gap = if wave <= 4 { 800 } else { 950 };
                self.survival.next_wave_tick = self.tick + gap;
            } else {
                self.survival.next_wave_tick = 0;
            }
        }

        // Periodically keep any idle wave units marching relentlessly toward the defender!
        if self.tick % 40 == 0 {
            let raw_goal = self.terrain.pos_to_cell(target_pos);
            let land_goal = self
                .terrain
                .nearest_navigable_cell(NavDomain::Land, raw_goal.0, raw_goal.1);
            for i in 0..self.ids.len() {
                if self.teams[i] != 0
                    && self.hp[i] > Fx::ZERO
                    && self.orders[i].is_empty()
                    && !self.kinds[i].blueprint().is_structure
                {
                    self.orders[i].push_back(UnitOrder::AttackMove {
                        dest: target_pos,
                        flow_goal: land_goal,
                    });
                }
            }
        }

        // Victory check: all 12 waves spawned AND zero real hostile units remain alive!
        if self.survival.wave >= self.survival.max_waves {
            let any_hostile_alive = (0..self.ids.len()).any(|i| {
                self.teams[i] != 0
                    && self.hp[i] > Fx::ZERO
                    && self.kinds[i] != UnitKind::YthothaStorm
            });
            if !any_hostile_alive {
                self.winner_alliance = Some(0);
                self.winner = Some(0);
            }
        }
    }

    /// Resolve Air Transport cargo tracking, boarding, and landing-zone deployment.
    fn step_transports(&mut self) {
        let len = self.ids.len();
        // 1. Keep every carried passenger synced to its transport's live coordinates.
        for i in 0..len {
            if let Some(tid) = self.transported_by[i] {
                if let Some(t_idx) = self.find_index(tid) {
                    self.pos[i] = self.pos[t_idx];
                    self.prev_pos[i] = self.prev_pos[t_idx];
                    self.vel[i] = Vec2Fx::ZERO;
                } else {
                    self.transported_by[i] = None;
                }
            }
        }

        // Helper: count how many passengers are currently aboard `transport_id`.
        let count_cargo = |transported_by: &[Option<EntityId>], transport_id: EntityId| -> u8 {
            transported_by
                .iter()
                .filter(|&&tb| tb == Some(transport_id))
                .count() as u8
        };

        // 2. Process LoadTransport and UnloadTransport orders deterministically in ascending entity order.
        let pickup_r = Fx::from_int(64);
        let drop_r = Fx::from_int(58);
        for i in 0..len {
            if self.hp[i] <= Fx::ZERO || self.transported_by[i].is_some() {
                continue;
            }
            let my_id = self.ids[i];
            let my_team = self.teams[i];
            let my_kind = self.kinds[i];
            let Some(front) = self.orders[i].front().copied() else {
                continue;
            };
            match front {
                UnitOrder::LoadTransport { target_entity } => {
                    let Some(t_idx) = self.find_index(target_entity) else {
                        self.orders[i].pop_front();
                        continue;
                    };
                    if !self.are_allies(my_team, self.teams[t_idx]) || self.hp[t_idx] <= Fx::ZERO {
                        self.orders[i].pop_front();
                        continue;
                    }
                    if my_kind.is_transportable() && self.kinds[t_idx].is_transport() {
                        let cap = self.kinds[t_idx].blueprint().cargo_capacity;
                        if count_cargo(&self.transported_by, target_entity) >= cap {
                            self.orders[i].pop_front();
                            continue;
                        }
                        if (self.pos[t_idx] - self.pos[i]).length() <= pickup_r {
                            self.transported_by[i] = Some(target_entity);
                            self.pos[i] = self.pos[t_idx];
                            self.prev_pos[i] = self.pos[t_idx];
                            self.orders[i].clear();
                            if self.orders[t_idx].front()
                                == Some(&UnitOrder::LoadTransport {
                                    target_entity: my_id,
                                })
                            {
                                self.orders[t_idx].pop_front();
                            }
                        }
                    } else if my_kind.is_transport() && self.kinds[t_idx].is_transportable() {
                        let cap = my_kind.blueprint().cargo_capacity;
                        if self.transported_by[t_idx].is_some()
                            || count_cargo(&self.transported_by, my_id) >= cap
                        {
                            self.orders[i].pop_front();
                            continue;
                        }
                        if (self.pos[t_idx] - self.pos[i]).length() <= pickup_r {
                            self.transported_by[t_idx] = Some(my_id);
                            self.pos[t_idx] = self.pos[i];
                            self.prev_pos[t_idx] = self.pos[i];
                            self.orders[t_idx].clear();
                            self.orders[i].pop_front();
                        }
                    } else {
                        self.orders[i].pop_front();
                    }
                }
                UnitOrder::UnloadTransport { dest } => {
                    if !my_kind.is_transport() {
                        self.orders[i].pop_front();
                        continue;
                    }
                    let lz = self.snap_to_passable(dest, Fx::from_int(12));
                    if (self.pos[i] - lz).length() <= drop_r {
                        let passengers: Vec<usize> = (0..len)
                            .filter(|&j| self.transported_by[j] == Some(my_id))
                            .collect();
                        const DROP_OFFSETS: [(i64, i64); 8] = [
                            (0, 0),
                            (12, 0),
                            (-12, 0),
                            (0, 12),
                            (0, -12),
                            (10, 10),
                            (-10, 10),
                            (10, -10),
                        ];
                        for (slot, p_idx) in passengers.into_iter().enumerate() {
                            let (ox, oz) = DROP_OFFSETS[slot % DROP_OFFSETS.len()];
                            let raw_drop = Vec2Fx::new(
                                lz.x + Fx::from_int(ox),
                                lz.z + Fx::from_int(oz),
                            );
                            let safe_drop = self.snap_to_passable(raw_drop, self.radius[p_idx]);
                            self.transported_by[p_idx] = None;
                            self.pos[p_idx] = safe_drop;
                            self.prev_pos[p_idx] = safe_drop;
                            self.vel[p_idx] = Vec2Fx::ZERO;
                        }
                        self.orders[i].pop_front();
                    }
                }
                UnitOrder::Ferry {
                    pickup,
                    drop,
                    delivering,
                    wait_ticks,
                } => {
                    if !my_kind.is_transport() {
                        self.orders[i].pop_front();
                        continue;
                    }
                    let cap = my_kind.blueprint().cargo_capacity;
                    let cargo_now = count_cargo(&self.transported_by, my_id);
                    if delivering {
                        let lz = self.snap_to_passable(drop, Fx::from_int(12));
                        if (self.pos[i] - lz).length() <= drop_r {
                            let passengers: Vec<usize> = (0..len)
                                .filter(|&j| self.transported_by[j] == Some(my_id))
                                .collect();
                            const DROP_OFFSETS: [(i64, i64); 8] = [
                                (0, 0),
                                (12, 0),
                                (-12, 0),
                                (0, 12),
                                (0, -12),
                                (10, 10),
                                (-10, 10),
                                (10, -10),
                            ];
                            for (slot, p_idx) in passengers.into_iter().enumerate() {
                                let (ox, oz) = DROP_OFFSETS[slot % DROP_OFFSETS.len()];
                                let raw_drop = Vec2Fx::new(
                                    lz.x + Fx::from_int(ox),
                                    lz.z + Fx::from_int(oz),
                                );
                                let safe_drop = self.snap_to_passable(raw_drop, self.radius[p_idx]);
                                self.transported_by[p_idx] = None;
                                self.pos[p_idx] = safe_drop;
                                self.prev_pos[p_idx] = safe_drop;
                                self.vel[p_idx] = Vec2Fx::ZERO;
                            }
                            if let Some(front_mut) = self.orders[i].front_mut() {
                                *front_mut = UnitOrder::Ferry {
                                    pickup,
                                    drop,
                                    delivering: false,
                                    wait_ticks: 0,
                                };
                            }
                        }
                    } else {
                        // Heading to / hovering at `pickup`: scoop up idle friendly land units in the pickup zone!
                        let pz = self.snap_to_passable(pickup, Fx::from_int(12));
                        if (self.pos[i] - pz).length() <= Fx::from_int(76) {
                            let mut boarded = cargo_now;
                            let mut any_approaching = false;
                            let scoop_r = Fx::from_int(72);
                            let call_r = Fx::from_int(125);
                            for j in 0..len {
                                if boarded >= cap {
                                    break;
                                }
                                if self.teams[j] != my_team
                                    || self.hp[j] <= Fx::ZERO
                                    || self.transported_by[j].is_some()
                                    || !self.kinds[j].is_transportable()
                                {
                                    continue;
                                }
                                let eligible_order = match self.orders[j].front() {
                                    None => true,
                                    Some(UnitOrder::Move { dest, .. }) => {
                                        (*dest - pz).length() <= call_r
                                    }
                                    _ => false,
                                };
                                if !eligible_order {
                                    continue;
                                }
                                let d_tr = (self.pos[j] - self.pos[i]).length();
                                let d_pz = (self.pos[j] - pz).length();
                                if d_tr <= scoop_r {
                                    self.transported_by[j] = Some(my_id);
                                    self.pos[j] = self.pos[i];
                                    self.prev_pos[j] = self.pos[i];
                                    self.orders[j].clear();
                                    boarded += 1;
                                } else if d_pz <= call_r {
                                    if self.orders[j].is_empty() {
                                        let raw_c = self.terrain.pos_to_cell(pz);
                                        let fg = self.terrain.nearest_passable_cell(raw_c.0, raw_c.1);
                                        self.orders[j].push_back(UnitOrder::Move {
                                            dest: pz,
                                            flow_goal: fg,
                                        });
                                    }
                                    any_approaching = true;
                                }
                            }
                            let next_wait = if boarded > 0 {
                                wait_ticks.saturating_add(1)
                            } else {
                                0
                            };
                            let launch_now = boarded >= cap
                                || (boarded > 0 && (!any_approaching || next_wait >= 25));
                            if let Some(front_mut) = self.orders[i].front_mut() {
                                *front_mut = UnitOrder::Ferry {
                                    pickup,
                                    drop,
                                    delivering: launch_now,
                                    wait_ticks: if launch_now { 0 } else { next_wait },
                                };
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn prepare_move_targets(&mut self) {
        self.move_targets.resize(self.ids.len(), MoveTarget::None);
        // Must match `direct_steer_radius` in `step_movement_parallel` (90 m): units already
        // within 90 m steer directly to `dest` and never sample a flow field, so we skip
        // building/touching cached flow fields for them (eliminates mid-game LRU thrashing!).
        let direct_steer_sq = (Fx::from_int(90).0 as u128).pow(2);
        for i in 0..self.ids.len() {
            // Units currently aboard an Air Transport are carried inside its hull.
            if self.transported_by[i].is_some() {
                continue;
            }
            let bp = self.kinds[i].blueprint();
            if bp.max_speed == Fx::ZERO {
                self.move_targets[i] = MoveTarget::None;
                continue;
            }
            let domain = if bp.is_naval {
                NavDomain::Naval
            } else {
                NavDomain::Land
            };
            let my_pos = self.pos[i];
            let target = match self.orders[i].front().copied() {
                None => MoveTarget::None,
                Some(UnitOrder::Move { dest, flow_goal }) => {
                    let needs_flow = !bp.is_air && (dest - my_pos).length_sq_raw() > direct_steer_sq;
                    let g = if needs_flow {
                        self.flow_cache
                            .ensure_domain(&self.terrain, domain, flow_goal, self.tick)
                    } else {
                        flow_goal
                    };
                    MoveTarget::Move { dest, flow_goal: g }
                }
                Some(UnitOrder::AttackMove { dest, flow_goal }) => {
                    if self.in_combat[i] && !bp.is_air {
                        // Hold fire position while engaging enemies in range!
                        MoveTarget::None
                    } else {
                        let needs_flow = !bp.is_air && (dest - my_pos).length_sq_raw() > direct_steer_sq;
                        let g = if needs_flow {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, flow_goal, self.tick)
                        } else {
                            flow_goal
                        };
                        MoveTarget::Move { dest, flow_goal: g }
                    }
                }
                Some(UnitOrder::Patrol { dest, flow_goal }) => {
                    if (self.in_combat[i] && !bp.is_air) || self.active_beam[i].is_some() {
                        // Pause patrol while shooting enemies or repairing/reclaiming along the route!
                        MoveTarget::None
                    } else {
                        let needs_flow = !bp.is_air && (dest - my_pos).length_sq_raw() > direct_steer_sq;
                        let g = if needs_flow {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, flow_goal, self.tick)
                        } else {
                            flow_goal
                        };
                        MoveTarget::Move { dest, flow_goal: g }
                    }
                }
                Some(UnitOrder::Guard { target_entity }) => {
                    if let Some(t_idx) = self.find_index(target_entity) {
                        let dest = self.pos[t_idx];
                        let stop_range = if bp.build_power > Fx::ZERO {
                            let shore_bonus = if self.kinds[t_idx].is_naval() {
                                Fx::from_int(66)
                            } else {
                                Fx::ZERO
                            };
                            (bp.build_range + self.radius[t_idx] + shore_bonus - Fx::from_int(6))
                                .max(Fx::from_int(18))
                        } else if bp.is_air {
                            Fx::from_int(65)
                        } else {
                            (self.radius[t_idx] + Fx::from_int(32)).max(Fx::from_int(26))
                        };
                        let stop_sq = (stop_range.0 as u128).pow(2);
                        let dist_sq = (dest - my_pos).length_sq_raw();
                        let raw_cell = self.terrain.pos_to_cell(dest);
                        let g = if !bp.is_air && dist_sq > stop_sq && dist_sq > direct_steer_sq {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, raw_cell, self.tick)
                        } else {
                            raw_cell
                        };
                        MoveTarget::Approach {
                            dest,
                            flow_goal: g,
                            stop_range,
                        }
                    } else {
                        self.orders[i].pop_front();
                        MoveTarget::None
                    }
                }
                Some(UnitOrder::LoadTransport { target_entity }) => {
                    if let Some(t_idx) = self.find_index(target_entity) {
                        let dest = self.pos[t_idx];
                        let raw_cell = self.terrain.pos_to_cell(dest);
                        let dist_sq = (dest - my_pos).length_sq_raw();
                        let g = if !bp.is_air && dist_sq > direct_steer_sq {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, raw_cell, self.tick)
                        } else {
                            raw_cell
                        };
                        MoveTarget::Approach {
                            dest,
                            flow_goal: g,
                            stop_range: Fx::from_int(18),
                        }
                    } else {
                        self.orders[i].pop_front();
                        MoveTarget::None
                    }
                }
                Some(UnitOrder::UnloadTransport { dest }) => {
                    let lz = self.snap_to_passable(dest, Fx::from_int(12));
                    let raw_cell = self.terrain.pos_to_cell(lz);
                    MoveTarget::Move {
                        dest: lz,
                        flow_goal: raw_cell,
                    }
                }
                Some(UnitOrder::Ferry {
                    pickup,
                    drop,
                    delivering,
                    ..
                }) => {
                    let goal = if delivering { drop } else { pickup };
                    let lz = self.snap_to_passable(goal, Fx::from_int(12));
                    let raw_cell = self.terrain.pos_to_cell(lz);
                    MoveTarget::Move {
                        dest: lz,
                        flow_goal: raw_cell,
                    }
                }
                Some(UnitOrder::AttackUnit { target_entity }) => {
                    if let Some(t_idx) = self.find_index(target_entity) {
                        let dest = self.pos[t_idx];
                        let stop_range = bp
                            .weapon
                            .map(|w| w.range * Fx::from_ratio(85, 100))
                            .unwrap_or(Fx::from_int(30));
                        let stop_sq = (stop_range.0 as u128).pow(2);
                        let dist_sq = (dest - my_pos).length_sq_raw();
                        let raw_cell = self.terrain.pos_to_cell(dest);
                        let g = if !bp.is_air && dist_sq > stop_sq && dist_sq > direct_steer_sq {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, raw_cell, self.tick)
                        } else {
                            raw_cell
                        };
                        MoveTarget::Approach {
                            dest,
                            flow_goal: g,
                            stop_range,
                        }
                    } else {
                        self.orders[i].pop_front();
                        MoveTarget::None
                    }
                }
                Some(UnitOrder::Overcharge {
                    target_pos,
                    target_entity,
                }) => {
                    let dest = target_entity
                        .and_then(|tid| self.find_index(tid))
                        .map(|t_idx| self.pos[t_idx])
                        .unwrap_or(target_pos);
                    let stop_range = Fx::from_int(OVERCHARGE_RANGE_M - 10);
                    let stop_sq = (stop_range.0 as u128).pow(2);
                    let dist_sq = (dest - my_pos).length_sq_raw();
                    let raw_cell = self.terrain.pos_to_cell(dest);
                    let g = if dist_sq > stop_sq && dist_sq > direct_steer_sq {
                        self.flow_cache
                            .ensure_domain(&self.terrain, domain, raw_cell, self.tick)
                    } else {
                        raw_cell
                    };
                    MoveTarget::Approach {
                        dest,
                        flow_goal: g,
                        stop_range,
                    }
                }
                Some(UnitOrder::BuildStructure {
                    kind,
                    pos,
                    flow_goal,
                    ..
                }) => {
                    let s_bp = kind.blueprint();
                    let shore_bonus = if s_bp.is_naval {
                        Fx::from_int(66)
                    } else {
                        Fx::ZERO
                    };
                    let stop_range = (bp.build_range + s_bp.radius + shore_bonus - Fx::from_int(6))
                        .max(Fx::from_int(14));
                    let stop_sq = (stop_range.0 as u128).pow(2);
                    let dist_sq = (pos - my_pos).length_sq_raw();
                    let g = if dist_sq > stop_sq && dist_sq > direct_steer_sq {
                        self.flow_cache
                            .ensure_domain(&self.terrain, domain, flow_goal, self.tick)
                    } else {
                        flow_goal
                    };
                    MoveTarget::Approach {
                        dest: pos,
                        flow_goal: g,
                        stop_range,
                    }
                }
                Some(UnitOrder::Reclaim { pos, flow_goal, .. }) => {
                    let stop_range = (bp.build_range - Fx::from_int(4)).max(Fx::from_int(12));
                    let stop_sq = (stop_range.0 as u128).pow(2);
                    let dist_sq = (pos - my_pos).length_sq_raw();
                    let g = if dist_sq > stop_sq && dist_sq > direct_steer_sq {
                        self.flow_cache
                            .ensure_domain(&self.terrain, domain, flow_goal, self.tick)
                    } else {
                        flow_goal
                    };
                    MoveTarget::Approach {
                        dest: pos,
                        flow_goal: g,
                        stop_range,
                    }
                }
                Some(UnitOrder::Assist { target_entity }) => {
                    if let Some(t_idx) = self.find_index(target_entity) {
                        let dest = self.pos[t_idx];
                        let shore_bonus = if self.kinds[t_idx].is_naval() {
                            Fx::from_int(66)
                        } else {
                            Fx::ZERO
                        };
                        let stop_range =
                            (bp.build_range + self.radius[t_idx] + shore_bonus - Fx::from_int(6))
                                .max(Fx::from_int(16));
                        let stop_sq = (stop_range.0 as u128).pow(2);
                        let dist_sq = (dest - my_pos).length_sq_raw();
                        let raw_cell = self.terrain.pos_to_cell(dest);
                        let g = if dist_sq > stop_sq && dist_sq > direct_steer_sq {
                            self.flow_cache
                                .ensure_domain(&self.terrain, domain, raw_cell, self.tick)
                        } else {
                            raw_cell
                        };
                        MoveTarget::Approach {
                            dest,
                            flow_goal: g,
                            stop_range,
                        }
                    } else {
                        MoveTarget::None
                    }
                }
            };
            self.move_targets[i] = target;
        }
    }

    fn apply_commands(&mut self) {
        if self.pending_commands.is_empty() {
            return;
        }
        self.pending_commands.sort_by_key(|c| (c.player_id, c.seq));

        let commands = std::mem::take(&mut self.pending_commands);
        for cmd in commands {
            match cmd.kind {
                CommandKind::MoveAllTeam {
                    destination,
                    append,
                } => {
                    let indices: Vec<usize> = (0..self.ids.len())
                        .filter(|&i| self.teams[i] == cmd.player_id && self.max_speed[i] > Fx::ZERO)
                        .collect();
                    self.assign_formation_move(&indices, destination, append, false);
                }
                CommandKind::MoveUnits {
                    mut units,
                    destination,
                    append,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    let mut indices = Vec::with_capacity(units.len());
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.max_speed[idx] > Fx::ZERO {
                                indices.push(idx);
                            }
                        }
                    }
                    self.assign_formation_move(&indices, destination, append, false);
                }
                CommandKind::MoveFormation {
                    mut units,
                    line_start,
                    line_end,
                    append,
                    attack_move,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    let mut indices = Vec::with_capacity(units.len());
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.max_speed[idx] > Fx::ZERO {
                                indices.push(idx);
                            }
                        }
                    }
                    self.assign_line_formation(&indices, line_start, line_end, append, attack_move);
                }
                CommandKind::AttackMoveUnits {
                    mut units,
                    destination,
                    append,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    let mut indices = Vec::with_capacity(units.len());
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.max_speed[idx] > Fx::ZERO {
                                indices.push(idx);
                            }
                        }
                    }
                    self.assign_formation_move(&indices, destination, append, true);
                }
                CommandKind::AttackUnit {
                    mut units,
                    target,
                    append,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_armed() {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                self.orders[idx].push_back(UnitOrder::AttackUnit {
                                    target_entity: target,
                                });
                            }
                        }
                    }
                }
                CommandKind::PatrolUnits {
                    mut units,
                    destination,
                    append,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    let raw_dest = self.terrain.pos_to_cell(destination);
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] != cmd.player_id || self.max_speed[idx] <= Fx::ZERO {
                                continue;
                            }
                            let is_air = self.kinds[idx].is_air();
                            let is_naval = self.kinds[idx].is_naval();
                            let domain = if is_naval {
                                NavDomain::Naval
                            } else {
                                NavDomain::Land
                            };
                            let flow_goal = if is_air {
                                raw_dest
                            } else {
                                self.terrain
                                    .nearest_navigable_cell(domain, raw_dest.0, raw_dest.1)
                            };
                            let dest = if is_air || self.terrain.is_pos_navigable(domain, destination) {
                                destination
                            } else {
                                self.terrain.cell_center(flow_goal.0, flow_goal.1)
                            };
                            if !append {
                                self.orders[idx].clear();
                                // Seed a 2-point SupCom back-and-forth patrol loop starting from current pos!
                                let start_p = self.pos[idx];
                                let raw_start = self.terrain.pos_to_cell(start_p);
                                let start_goal = if is_air {
                                    raw_start
                                } else {
                                    self.terrain.nearest_navigable_cell(
                                        domain,
                                        raw_start.0,
                                        raw_start.1,
                                    )
                                };
                                self.orders[idx].push_back(UnitOrder::Patrol { dest, flow_goal });
                                self.orders[idx].push_back(UnitOrder::Patrol {
                                    dest: start_p,
                                    flow_goal: start_goal,
                                });
                            } else {
                                self.orders[idx].push_back(UnitOrder::Patrol { dest, flow_goal });
                            }
                        }
                    }
                }
                CommandKind::GuardUnits {
                    mut units,
                    target,
                    append,
                } => {
                    units.sort_unstable();
                    units.dedup();
                    for uid in units {
                        if uid == target {
                            continue;
                        }
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.max_speed[idx] > Fx::ZERO {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                self.orders[idx].push_back(UnitOrder::Guard {
                                    target_entity: target,
                                });
                            }
                        }
                    }
                }
                CommandKind::LoadTransport {
                    transport,
                    mut passengers,
                    append,
                } => {
                    passengers.sort_unstable();
                    passengers.dedup();
                    let Some(t_idx) = self.find_index(transport) else {
                        continue;
                    };
                    if self.teams[t_idx] != cmd.player_id || !self.kinds[t_idx].is_transport() {
                        continue;
                    }
                    if !append {
                        self.orders[t_idx].clear();
                    }
                    for pid in passengers {
                        if let Some(p_idx) = self.find_index(pid) {
                            if self.teams[p_idx] == cmd.player_id
                                && self.kinds[p_idx].is_transportable()
                                && self.transported_by[p_idx].is_none()
                            {
                                if !append {
                                    self.orders[p_idx].clear();
                                }
                                self.orders[p_idx].push_back(UnitOrder::LoadTransport {
                                    target_entity: transport,
                                });
                                self.orders[t_idx].push_back(UnitOrder::LoadTransport {
                                    target_entity: pid,
                                });
                            }
                        }
                    }
                }
                CommandKind::UnloadTransports {
                    mut transports,
                    destination,
                    append,
                } => {
                    transports.sort_unstable();
                    transports.dedup();
                    let lz = self.snap_to_passable(destination, Fx::from_int(12));
                    for tid in transports {
                        if let Some(t_idx) = self.find_index(tid) {
                            if self.teams[t_idx] == cmd.player_id && self.kinds[t_idx].is_transport()
                            {
                                if !append {
                                    self.orders[t_idx].clear();
                                }
                                self.orders[t_idx]
                                    .push_back(UnitOrder::UnloadTransport { dest: lz });
                            }
                        }
                    }
                }
                CommandKind::FerryTransports {
                    mut transports,
                    pickup,
                    drop,
                } => {
                    transports.sort_unstable();
                    transports.dedup();
                    let pz = self.snap_to_passable(pickup, Fx::from_int(12));
                    let dz = self.snap_to_passable(drop, Fx::from_int(12));
                    for tid in transports {
                        if let Some(t_idx) = self.find_index(tid) {
                            if self.teams[t_idx] == cmd.player_id && self.kinds[t_idx].is_transport()
                            {
                                let has_cargo = self
                                    .transported_by
                                    .iter()
                                    .any(|&c| c == Some(tid));
                                self.orders[t_idx].clear();
                                self.orders[t_idx].push_back(UnitOrder::Ferry {
                                    pickup: pz,
                                    drop: dz,
                                    delivering: has_cargo,
                                    wait_ticks: 0,
                                });
                            }
                        }
                    }
                }
                CommandKind::StopUnits { units } => {
                    for uid in units {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id {
                                self.orders[idx].clear();
                            }
                        }
                    }
                }
                CommandKind::BuildStructure {
                    mut builders,
                    kind,
                    pos,
                    append,
                } => {
                    let (snapped, valid) = self.validate_placement(kind, pos);
                    if !valid {
                        continue;
                    }
                    let raw_cell = self.terrain.pos_to_cell(snapped);
                    let flow_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
                    builders.sort_unstable();
                    builders.dedup();
                    for uid in builders {
                        if let Some(idx) = self.find_index(uid) {
                            let tech_ok = match kind.tech_level() {
                                1 => true,
                                2 => self.unit_can_build_t2(idx),
                                _ => self.unit_can_build_t3(idx),
                            };
                            if self.teams[idx] == cmd.player_id
                                && self.kinds[idx].is_builder()
                                && kind.belongs_to_faction(self.factions[cmd.player_id as usize])
                                && tech_ok
                            {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                self.orders[idx].push_back(UnitOrder::BuildStructure {
                                    kind,
                                    pos: snapped,
                                    flow_goal,
                                    target_entity: None,
                                });
                            }
                        }
                    }
                }
                CommandKind::BuildStructureLine {
                    mut builders,
                    kind,
                    positions,
                    append,
                } => {
                    let mut validated: Vec<(Vec2Fx, (usize, usize))> = Vec::new();
                    let my_r = kind.blueprint().radius;
                    for raw_pos in positions.into_iter().take(32) {
                        let (snapped, valid) = self.validate_placement(kind, raw_pos);
                        if !valid {
                            continue;
                        }
                        let min_d = my_r * Fx::from_int(2) - Fx::ONE;
                        let min_sq = (min_d.0 as u128).pow(2);
                        if validated
                            .iter()
                            .any(|&(prev, _)| (prev - snapped).length_sq_raw() < min_sq)
                        {
                            continue;
                        }
                        let raw_cell = self.terrain.pos_to_cell(snapped);
                        let flow_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
                        validated.push((snapped, flow_goal));
                    }
                    if validated.is_empty() {
                        continue;
                    }
                    builders.sort_unstable();
                    builders.dedup();
                    for uid in builders {
                        if let Some(idx) = self.find_index(uid) {
                            let tech_ok = match kind.tech_level() {
                                1 => true,
                                2 => self.unit_can_build_t2(idx),
                                _ => self.unit_can_build_t3(idx),
                            };
                            if self.teams[idx] == cmd.player_id
                                && self.kinds[idx].is_builder()
                                && kind.belongs_to_faction(self.factions[cmd.player_id as usize])
                                && tech_ok
                            {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                for &(snapped, flow_goal) in &validated {
                                    self.orders[idx].push_back(UnitOrder::BuildStructure {
                                        kind,
                                        pos: snapped,
                                        flow_goal,
                                        target_entity: None,
                                    });
                                }
                            }
                        }
                    }
                }
                CommandKind::BuildBatch {
                    mut builders,
                    items,
                    append,
                } => {
                    let mut validated: Vec<(UnitKind, Vec2Fx, (usize, usize))> = Vec::new();
                    for (kind, raw_pos) in items.into_iter().take(24) {
                        if !kind.belongs_to_faction(self.factions[cmd.player_id as usize]) {
                            continue;
                        }
                        let (snapped, valid) = self.validate_placement(kind, raw_pos);
                        if !valid {
                            continue;
                        }
                        let my_r = kind.blueprint().radius;
                        let overlaps = validated.iter().any(|&(pk, prev, _)| {
                            let min_d = my_r + pk.blueprint().radius - Fx::ONE;
                            let min_sq = (min_d.0 as u128).pow(2);
                            (prev - snapped).length_sq_raw() < min_sq
                        });
                        if overlaps {
                            continue;
                        }
                        let raw_cell = self.terrain.pos_to_cell(snapped);
                        let flow_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
                        validated.push((kind, snapped, flow_goal));
                    }
                    if validated.is_empty() {
                        continue;
                    }
                    builders.sort_unstable();
                    builders.dedup();
                    for uid in builders {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_builder() {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                for &(kind, snapped, flow_goal) in &validated {
                                    let tech_ok = match kind.tech_level() {
                                        1 => true,
                                        2 => self.unit_can_build_t2(idx),
                                        _ => self.unit_can_build_t3(idx),
                                    };
                                    if tech_ok {
                                        self.orders[idx].push_back(UnitOrder::BuildStructure {
                                            kind,
                                            pos: snapped,
                                            flow_goal,
                                            target_entity: None,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                CommandKind::Overcharge {
                    acu,
                    target_pos,
                    target_entity,
                } => {
                    if let Some(idx) = self.find_index(acu) {
                        if self.teams[idx] == cmd.player_id && self.kinds[idx] == UnitKind::Acu {
                            // Push Overcharge to the front so the ACU fires immediately then resumes its queue!
                            if matches!(self.orders[idx].front(), Some(UnitOrder::Overcharge { .. })) {
                                self.orders[idx].pop_front();
                            }
                            self.orders[idx].push_front(UnitOrder::Overcharge {
                                target_pos,
                                target_entity,
                            });
                        }
                    }
                }
                CommandKind::AssistEntity {
                    mut builders,
                    target,
                    append,
                } => {
                    builders.sort_unstable();
                    builders.dedup();
                    for uid in builders {
                        if uid == target {
                            continue;
                        }
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_builder() {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                self.orders[idx].push_back(UnitOrder::Assist {
                                    target_entity: target,
                                });
                            }
                        }
                    }
                }
                CommandKind::ReclaimProp {
                    mut builders,
                    prop_id,
                    append,
                } => {
                    let Some(prop) = self.props.iter().find(|p| p.id == prop_id).copied() else {
                        continue;
                    };
                    let raw_cell = self.terrain.pos_to_cell(prop.pos);
                    let flow_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
                    builders.sort_unstable();
                    builders.dedup();
                    for uid in builders {
                        if let Some(idx) = self.find_index(uid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_builder() {
                                if !append {
                                    self.orders[idx].clear();
                                }
                                self.orders[idx].push_back(UnitOrder::Reclaim {
                                    prop_id,
                                    pos: prop.pos,
                                    flow_goal,
                                });
                            }
                        }
                    }
                }
                CommandKind::QueueFactoryUnit {
                    factories,
                    kind,
                    count,
                } => {
                    if kind.blueprint().is_structure || kind == UnitKind::Acu {
                        continue;
                    }
                    for fid in factories {
                        if let Some(idx) = self.find_index(fid) {
                            if self.teams[idx] == cmd.player_id
                                && self.kinds[idx].can_produce(kind)
                                && self.build_progress[idx] >= Fx::ONE
                            {
                                for _ in 0..count {
                                    self.factory_queue[idx].push_back(kind);
                                }
                            }
                        }
                    }
                }
                CommandKind::SetFactoryRally { factories, rally } => {
                    let land_snapped = self.snap_to_passable(rally, Fx::from_int(4));
                    let naval_snapped = self.snap_to_domain(NavDomain::Naval, rally, Fx::from_int(10));
                    let air_clamped = Vec2Fx::new(
                        rally.x.clamp(Fx::from_int(40), Fx::from_int(self.map_width - 40)),
                        rally.z.clamp(Fx::from_int(40), Fx::from_int(self.map_height - 40)),
                    );
                    for fid in factories {
                        if let Some(idx) = self.find_index(fid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_factory() {
                                self.factory_rally[idx] = if self.kinds[idx].is_naval_factory() {
                                    naval_snapped
                                } else if self.kinds[idx].is_air_factory() {
                                    air_clamped
                                } else {
                                    land_snapped
                                };
                            }
                        }
                    }
                }
                CommandKind::ToggleFactoryRepeat { factories } => {
                    for fid in factories {
                        if let Some(idx) = self.find_index(fid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_factory() {
                                self.factory_repeat[idx] = !self.factory_repeat[idx];
                            }
                        }
                    }
                }
                CommandKind::ToggleFactoryPause { factories } => {
                    for fid in factories {
                        if let Some(idx) = self.find_index(fid) {
                            if self.teams[idx] == cmd.player_id && self.kinds[idx].is_factory() {
                                self.factory_paused[idx] = !self.factory_paused[idx];
                            }
                        }
                    }
                }
                CommandKind::UpgradeStructures { mut structures } => {
                    structures.sort_unstable();
                    structures.dedup();
                    for sid in structures {
                        if let Some(idx) = self.find_index(sid) {
                            if self.teams[idx] == cmd.player_id
                                && self.build_progress[idx] >= Fx::ONE
                                && self.upgrading_to[idx].is_none()
                            {
                                if let Some(next_kind) = self.kinds[idx].upgrade_target() {
                                    self.upgrading_to[idx] = Some(next_kind);
                                    self.upgrade_progress[idx] = Fx::ZERO;
                                }
                            }
                        }
                    }
                }
                CommandKind::UpgradeAcu { acu, upgrade } => {
                    if let Some(idx) = self.find_index(acu) {
                        let prereq_ok = upgrade
                            .prerequisite()
                            .map_or(true, |req| self.unit_has_acu_upgrade(idx, req));
                        if self.teams[idx] == cmd.player_id
                            && self.kinds[idx] == UnitKind::Acu
                            && self.hp[idx] > Fx::ZERO
                            && self.acu_upgrading[idx].is_none()
                            && prereq_ok
                            && !self.unit_has_acu_upgrade(idx, upgrade)
                        {
                            self.orders[idx].clear();
                            self.acu_upgrading[idx] = Some(upgrade);
                            self.upgrade_progress[idx] = Fx::ZERO;
                        }
                    }
                }
                CommandKind::UpgradeSacu { mut sacus, preset } => {
                    sacus.sort_unstable();
                    sacus.dedup();
                    for sid in sacus {
                        if let Some(idx) = self.find_index(sid) {
                            if self.teams[idx] == cmd.player_id
                                && self.kinds[idx] == UnitKind::Sacu
                                && self.hp[idx] > Fx::ZERO
                                && self.sacu_upgrading[idx].is_none()
                                && self.unit_sacu_preset(idx).is_none()
                            {
                                self.orders[idx].clear();
                                self.sacu_upgrading[idx] = Some(preset);
                                self.upgrade_progress[idx] = Fx::ZERO;
                            }
                        }
                    }
                }
                CommandKind::LaunchNuke { mut silos, target } => {
                    silos.sort_unstable();
                    silos.dedup();
                    let nuke_wpn = WeaponBlueprint {
                        range: Fx::from_int(15000),
                        min_range: Fx::ZERO,
                        damage: Fx::from_int(95000),
                        splash_radius: Fx::from_int(420),
                        reload_ticks: 10,
                        projectile_speed: Fx::from_int(230),
                        gravity: Fx::from_int(14),
                        muzzle_height: Fx::from_int(18),
                        inaccuracy: Fx::ZERO,
                        projectile_kind: ProjectileKind::StrategicNuke,
                        target_layer: TargetLayer::Land,
                    };
                    let clamped_t = Vec2Fx::new(
                        target.x.clamp(Fx::from_int(40), Fx::from_int(self.map_width - 40)),
                        target.z.clamp(Fx::from_int(40), Fx::from_int(self.map_height - 40)),
                    );
                    let tgt_y = self.terrain.sample_height(clamped_t).max(WATER_LEVEL_FX);
                    for sid in silos {
                        if let Some(idx) = self.find_index(sid) {
                            let is_yolona = self.kinds[idx] == UnitKind::YolonaOss;
                            if self.teams[idx] == cmd.player_id
                                && (self.kinds[idx] == UnitKind::NukeSilo || is_yolona)
                                && self.build_progress[idx] >= Fx::ONE
                                && self.hp[idx] > Fx::ZERO
                                && self.nuke_stock[idx] > 0
                            {
                                self.nuke_stock[idx] -= 1;
                                let n_team = self.teams[idx] as usize;
                                self.stats[n_team].nukes_launched =
                                    self.stats[n_team].nukes_launched.saturating_add(1);
                                let mut wpn = nuke_wpn;
                                if is_yolona {
                                    // Seraphim Yolona Oss Experimental Quantum Rift Super-Nuke (520m / 140k dmg!)
                                    wpn.damage = Fx::from_int(140000);
                                    wpn.splash_radius = Fx::from_int(520);
                                }
                                let sp = self.pos[idx];
                                let muzzle_y = self.terrain.sample_height(sp) + wpn.muzzle_height;
                                let pid = self.next_projectile_id;
                                self.next_projectile_id += 1;
                                let proj = spawn_ballistic_projectile(
                                    pid,
                                    self.ids[idx],
                                    self.teams[idx],
                                    &wpn,
                                    sp,
                                    muzzle_y,
                                    clamped_t,
                                    tgt_y,
                                    Vec2Fx::ZERO,
                                    &mut self.rng,
                                );
                                self.projectiles.push(proj);
                                if self.fire_events.len() < 128 {
                                    self.fire_events.push(WeaponFireEvent {
                                        shooter: self.ids[idx],
                                        shooter_kind: self.kinds[idx],
                                        shooter_faction: self.factions[self.teams[idx] as usize],
                                        pos: [sp.x.to_f32(), muzzle_y.to_f32(), sp.z.to_f32()],
                                        kind: ProjectileKind::StrategicNuke,
                                    });
                                }
                                if self.nuke_launch_alerts.len() < 8 {
                                    self.nuke_launch_alerts.push([
                                        clamped_t.x.to_f32(),
                                        tgt_y.to_f32(),
                                        clamped_t.z.to_f32(),
                                    ]);
                                }
                                self.push_tactical_alert(
                                    TacticalAlertKind::NukeLaunch,
                                    self.teams[idx],
                                    self.kinds[idx],
                                    clamped_t,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// Assign SupCom click-drag line formation slots (wrapping into clean ranks behind the front line).
    fn assign_line_formation(
        &mut self,
        indices: &[usize],
        line_start: Vec2Fx,
        line_end: Vec2Fx,
        append: bool,
        attack_move: bool,
    ) {
        if indices.is_empty() {
            return;
        }
        let midpoint = Vec2Fx::new(
            (line_start.x + line_end.x) * Fx::HALF,
            (line_start.z + line_end.z) * Fx::HALF,
        );
        let raw_cell = self.terrain.pos_to_cell(midpoint);
        let land_flow_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
        let land_fallback = if self.terrain.is_pos_passable(midpoint) {
            midpoint
        } else {
            self.terrain.cell_center(land_flow_goal.0, land_flow_goal.1)
        };
        let naval_flow_goal =
            self.terrain
                .nearest_navigable_cell(NavDomain::Naval, raw_cell.0, raw_cell.1);
        let naval_fallback = if self.terrain.is_pos_water_passable(midpoint) {
            midpoint
        } else {
            self.terrain.cell_center(naval_flow_goal.0, naval_flow_goal.1)
        };

        let delta = line_end - line_start;
        let line_len = delta.length();
        if line_len < Fx::from_int(14) || indices.len() == 1 {
            self.assign_formation_move(indices, midpoint, append, attack_move);
            return;
        }

        let tangent = delta.normalize_or_zero();
        // Rearward normal perpendicular to the dragged line (points away from the enemy / back toward army center).
        let mut avg_x = Fx::ZERO;
        let mut avg_z = Fx::ZERO;
        for &idx in indices {
            avg_x += self.pos[idx].x;
            avg_z += self.pos[idx].z;
        }
        let n_fx = Fx::from_int(indices.len() as i64);
        let army_center = Vec2Fx::new(avg_x / n_fx, avg_z / n_fx);
        let to_army = army_center - midpoint;
        let cand_normal = Vec2Fx::new(-tangent.z, tangent.x);
        let dot = cand_normal.x * to_army.x + cand_normal.z * to_army.z;
        let back_normal = if dot >= Fx::ZERO {
            cand_normal
        } else {
            Vec2Fx::new(-cand_normal.x, -cand_normal.z)
        };

        let unit_spacing = Fx::from_int(14);
        let max_per_rank = ((line_len / unit_spacing).floor_int() as usize + 1).max(2);
        let rank_spacing = Fx::from_int(16);

        for (slot, &idx) in indices.iter().enumerate() {
            let rank = slot / max_per_rank;
            let col = slot % max_per_rank;
            let in_this_rank = (indices.len() - rank * max_per_rank).min(max_per_rank);

            let t = if in_this_rank <= 1 {
                Fx::HALF
            } else {
                Fx::from_ratio(col as i64, (in_this_rank - 1) as i64)
            };
            let along = line_start + delta.scale(t);
            let candidate = along + back_normal.scale(rank_spacing * Fx::from_int(rank as i64));

            let margin = self.radius[idx];
            let clamped = Vec2Fx::new(
                candidate
                    .x
                    .clamp(margin, Fx::from_int(self.map_width) - margin),
                candidate
                    .z
                    .clamp(margin, Fx::from_int(self.map_height) - margin),
            );
            let is_air = self.kinds[idx].is_air();
            let is_naval = self.kinds[idx].is_naval();
            let domain = if is_naval {
                NavDomain::Naval
            } else {
                NavDomain::Land
            };
            let dest = if is_air || self.terrain.is_pos_navigable(domain, clamped) {
                clamped
            } else if is_naval {
                naval_fallback
            } else {
                land_fallback
            };

            // Bucket flow goals to 80 m (4-cell) centers along long lines so every slot is
            // guaranteed to fall inside `direct_steer_radius` (90 m) of its flow goal!
            let (dcx, dcz) = self.terrain.pos_to_cell(dest);
            let bucket_x = ((dcx / 4) * 4 + 2).min(self.terrain.width_cells - 1);
            let bucket_z = ((dcz / 4) * 4 + 2).min(self.terrain.height_cells - 1);
            let slot_flow_goal = if is_air {
                (dcx, dcz)
            } else {
                self.terrain
                    .nearest_navigable_cell(domain, bucket_x, bucket_z)
            };

            if !append {
                self.orders[idx].clear();
            }
            let order = if attack_move {
                UnitOrder::AttackMove {
                    dest,
                    flow_goal: slot_flow_goal,
                }
            } else {
                UnitOrder::Move {
                    dest,
                    flow_goal: slot_flow_goal,
                }
            };
            self.orders[idx].push_back(order);
        }
    }

    fn assign_formation_move(
        &mut self,
        indices: &[usize],
        destination: Vec2Fx,
        append: bool,
        attack_move: bool,
    ) {
        if indices.is_empty() {
            return;
        }
        let raw_cell = self.terrain.pos_to_cell(destination);
        let land_goal = self.terrain.nearest_passable_cell(raw_cell.0, raw_cell.1);
        let land_base = if self.terrain.is_pos_passable(destination) {
            destination
        } else {
            self.terrain.cell_center(land_goal.0, land_goal.1)
        };
        let naval_goal = self
            .terrain
            .nearest_navigable_cell(NavDomain::Naval, raw_cell.0, raw_cell.1);
        let naval_base = if self.terrain.is_pos_water_passable(destination) {
            destination
        } else {
            self.terrain.cell_center(naval_goal.0, naval_goal.1)
        };
        let air_base = Vec2Fx::new(
            destination
                .x
                .clamp(Fx::from_int(60), Fx::from_int(self.map_width - 60)),
            destination
                .z
                .clamp(Fx::from_int(60), Fx::from_int(self.map_height - 60)),
        );

        let count = indices.len();
        let cols = (count as f64).sqrt().ceil().max(1.0) as usize;
        let rows = (count + cols - 1) / cols;
        let spacing = Fx::from_int(14);
        let half_cols = Fx::from_int(cols.saturating_sub(1) as i64) * Fx::HALF;
        let half_rows = Fx::from_int(rows.saturating_sub(1) as i64) * Fx::HALF;

        for (slot, &idx) in indices.iter().enumerate() {
            let is_air = self.kinds[idx].is_air();
            let is_naval = self.kinds[idx].is_naval();
            let (base_dest, flow_goal) = if is_air {
                (air_base, raw_cell)
            } else if is_naval {
                (naval_base, naval_goal)
            } else {
                (land_base, land_goal)
            };
            let domain = if is_naval {
                NavDomain::Naval
            } else {
                NavDomain::Land
            };
            let dest = if count == 1 {
                base_dest
            } else {
                let col = slot % cols;
                let row = slot / cols;
                let mult = if is_naval { Fx::from_ratio(3, 2) } else { Fx::ONE };
                let ox = (Fx::from_int(col as i64) - half_cols) * spacing * mult;
                let oz = (Fx::from_int(row as i64) - half_rows) * spacing * mult;
                let candidate = Vec2Fx::new(base_dest.x + ox, base_dest.z + oz);
                let margin = self.radius[idx];
                let clamped = Vec2Fx::new(
                    candidate
                        .x
                        .clamp(margin, Fx::from_int(self.map_width) - margin),
                    candidate
                        .z
                        .clamp(margin, Fx::from_int(self.map_height) - margin),
                );
                if is_air || self.terrain.is_pos_navigable(domain, clamped) {
                    clamped
                } else {
                    base_dest
                }
            };

            if !append {
                self.orders[idx].clear();
            }
            let order = if attack_move {
                UnitOrder::AttackMove { dest, flow_goal }
            } else {
                UnitOrder::Move { dest, flow_goal }
            };
            self.orders[idx].push_back(order);
        }
    }

    /// Collect active queued waypoint paths for selected unit IDs (tags: 0=Move, 1=Build/Assist, 2=Reclaim, 3=Attack).
    pub fn collect_waypoints(
        &self,
        selected_ids: &[EntityId],
        out: &mut Vec<([f32; 3], Vec<([f32; 3], u8)>)>,
    ) {
        out.clear();
        for &uid in selected_ids {
            if let Some(idx) = self.find_index(uid) {
                if self.orders[idx].is_empty() {
                    continue;
                }
                let p = self.pos[idx];
                let py = self.terrain.sample_height(p).to_f32().max(WATER_LEVEL_M_F32);
                let mut pts = Vec::with_capacity(self.orders[idx].len());
                for order in &self.orders[idx] {
                    match *order {
                        UnitOrder::Move { dest, .. } => {
                            let dy = self.terrain.sample_height(dest).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([dest.x.to_f32(), dy, dest.z.to_f32()], 0));
                        }
                        UnitOrder::AttackMove { dest, .. } => {
                            let dy = self.terrain.sample_height(dest).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([dest.x.to_f32(), dy, dest.z.to_f32()], 3));
                        }
                        UnitOrder::Patrol { dest, .. } => {
                            let dy = self.terrain.sample_height(dest).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([dest.x.to_f32(), dy, dest.z.to_f32()], 4));
                        }
                        UnitOrder::Guard { target_entity } => {
                            if let Some(t_idx) = self.find_index(target_entity) {
                                let tp = self.pos[t_idx];
                                let dy = self.terrain.sample_height(tp).to_f32().max(WATER_LEVEL_M_F32);
                                pts.push(([tp.x.to_f32(), dy, tp.z.to_f32()], 5));
                            }
                        }
                        UnitOrder::LoadTransport { target_entity } => {
                            if let Some(t_idx) = self.find_index(target_entity) {
                                let tp = self.pos[t_idx];
                                let dy = self.terrain.sample_height(tp).to_f32().max(WATER_LEVEL_M_F32);
                                pts.push(([tp.x.to_f32(), dy, tp.z.to_f32()], 6));
                            }
                        }
                        UnitOrder::UnloadTransport { dest } => {
                            let dy = self.terrain.sample_height(dest).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([dest.x.to_f32(), dy, dest.z.to_f32()], 6));
                        }
                        UnitOrder::Ferry { pickup, drop, .. } => {
                            let py2 = self.terrain.sample_height(pickup).to_f32().max(WATER_LEVEL_M_F32);
                            let dy2 = self.terrain.sample_height(drop).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([pickup.x.to_f32(), py2, pickup.z.to_f32()], 7));
                            pts.push(([drop.x.to_f32(), dy2, drop.z.to_f32()], 7));
                        }
                        UnitOrder::AttackUnit { target_entity } => {
                            if let Some(t_idx) = self.find_index(target_entity) {
                                let tp = self.pos[t_idx];
                                let dy = self.terrain.sample_height(tp).to_f32().max(WATER_LEVEL_M_F32);
                                pts.push(([tp.x.to_f32(), dy, tp.z.to_f32()], 3));
                            }
                        }
                        UnitOrder::BuildStructure { pos, .. } => {
                            let dy = self.terrain.sample_height(pos).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([pos.x.to_f32(), dy, pos.z.to_f32()], 1));
                        }
                        UnitOrder::Reclaim { pos, .. } => {
                            let dy = self.terrain.sample_height(pos).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([pos.x.to_f32(), dy, pos.z.to_f32()], 2));
                        }
                        UnitOrder::Assist { target_entity } => {
                            if let Some(t_idx) = self.find_index(target_entity) {
                                let tp = self.pos[t_idx];
                                let dy = self.terrain.sample_height(tp).to_f32().max(WATER_LEVEL_M_F32);
                                pts.push(([tp.x.to_f32(), dy, tp.z.to_f32()], 1));
                            }
                        }
                        UnitOrder::Overcharge {
                            target_pos,
                            target_entity,
                        } => {
                            let tp = target_entity
                                .and_then(|tid| self.find_index(tid))
                                .map(|t_idx| self.pos[t_idx])
                                .unwrap_or(target_pos);
                            let dy = self.terrain.sample_height(tp).to_f32().max(WATER_LEVEL_M_F32);
                            pts.push(([tp.x.to_f32(), dy, tp.z.to_f32()], 3));
                        }
                    }
                }
                if !pts.is_empty() {
                    out.push(([p.x.to_f32(), py, p.z.to_f32()], pts));
                }
            }
        }
    }

    /// Collect all pending (not-yet-started) queued structure builds for `team`, deduplicated by spot.
    ///
    /// Includes both active `orders` and not-yet-stepped `pending_commands` so ghosts appear
    /// instantaneously (even while the game is paused!).
    pub fn collect_queued_builds(&self, team: TeamId, out: &mut Vec<(UnitKind, [f32; 3])>) {
        out.clear();
        let mut seen: Vec<(UnitKind, i64, i64)> = Vec::new();
        let mut cleared_builders: Vec<EntityId> = Vec::new();
        for cmd in &self.pending_commands {
            if cmd.player_id != team {
                continue;
            }
            match &cmd.kind {
                CommandKind::StopUnits { units } => cleared_builders.extend(units.iter().copied()),
                CommandKind::MoveUnits { units, append: false, .. }
                | CommandKind::AttackMoveUnits { units, append: false, .. }
                | CommandKind::PatrolUnits { units, append: false, .. }
                | CommandKind::GuardUnits { units, append: false, .. }
                | CommandKind::AttackUnit { units, append: false, .. }
                | CommandKind::MoveFormation { units, append: false, .. } => {
                    cleared_builders.extend(units.iter().copied());
                }
                CommandKind::BuildStructure { builders, append: false, .. }
                | CommandKind::BuildStructureLine { builders, append: false, .. }
                | CommandKind::BuildBatch { builders, append: false, .. }
                | CommandKind::AssistEntity { builders, append: false, .. }
                | CommandKind::ReclaimProp { builders, append: false, .. } => {
                    cleared_builders.extend(builders.iter().copied());
                }
                _ => {}
            }
        }

        let mut push_ghost = |kind: UnitKind, pos: Vec2Fx| {
            let key = (kind, pos.x.floor_int() / 2, pos.z.floor_int() / 2);
            if !seen.contains(&key) {
                seen.push(key);
                let bp = kind.blueprint();
                let py = unit_base_y(&self.terrain, pos, &bp).to_f32();
                out.push((kind, [pos.x.to_f32(), py, pos.z.to_f32()]));
            }
        };

        for i in 0..self.ids.len() {
            if self.teams[i] != team
                || self.hp[i] <= Fx::ZERO
                || cleared_builders.contains(&self.ids[i])
            {
                continue;
            }
            for order in &self.orders[i] {
                if let UnitOrder::BuildStructure {
                    kind,
                    pos,
                    target_entity: None,
                    ..
                } = *order
                {
                    push_ghost(kind, pos);
                }
            }
        }

        // Also surface freshly-clicked BuildStructure & BuildStructureLine commands waiting for the next tick!
        for cmd in &self.pending_commands {
            if cmd.player_id != team {
                continue;
            }
            match &cmd.kind {
                CommandKind::BuildStructure { kind, pos, .. } => {
                    let (snapped, _) = self.validate_placement(*kind, *pos);
                    push_ghost(*kind, snapped);
                }
                CommandKind::BuildStructureLine { kind, positions, .. } => {
                    for &pos in positions {
                        let (snapped, _) = self.validate_placement(*kind, pos);
                        push_ghost(*kind, snapped);
                    }
                }
                CommandKind::BuildBatch { items, .. } => {
                    for &(kind, pos) in items {
                        let (snapped, _) = self.validate_placement(kind, pos);
                        push_ghost(kind, snapped);
                    }
                }
                _ => {}
            }
        }
    }

    /// Collect all active Air Transport Auto-Ferry corridors `(pickup_xyz, drop_xyz, delivering)` for `team`.
    pub fn collect_ferry_routes(&self, team: TeamId) -> Vec<([f32; 3], [f32; 3], bool)> {
        let mut routes = Vec::new();
        for i in 0..self.ids.len() {
            if self.teams[i] != team || self.hp[i] <= Fx::ZERO || !self.kinds[i].is_transport() {
                continue;
            }
            if let Some(UnitOrder::Ferry {
                pickup,
                drop,
                delivering,
                ..
            }) = self.orders[i].front().copied()
            {
                let py = self.terrain.sample_height(pickup).to_f32().max(WATER_LEVEL_M_F32);
                let dy = self.terrain.sample_height(drop).to_f32().max(WATER_LEVEL_M_F32);
                routes.push((
                    [pickup.x.to_f32(), py, pickup.z.to_f32()],
                    [drop.x.to_f32(), dy, drop.z.to_f32()],
                    delivering,
                ));
            }
        }
        routes
    }

    /// Compute the active SupCom Adjacency bonus for a completed structure by `EntityId`:
    /// returns `(mass_output_bonus_pct, energy_output_bonus_pct, energy_discount_pct)`.
    pub fn structure_adjacency_bonus(&self, id: EntityId) -> (i32, i32, i32) {
        let Some(idx) = self.find_index(id) else {
            return (0, 0, 0);
        };
        if self.build_progress[idx] < Fx::ONE || !self.kinds[idx].blueprint().is_structure {
            return (0, 0, 0);
        }
        let team = self.teams[idx];
        let k = self.kinds[idx];
        let pos = self.pos[idx];
        let mut mass_stor = 0i32;
        let mut energy_stor = 0i32;
        let mut energy_disc = 0i32;
        for j in 0..self.ids.len() {
            if j == idx || self.teams[j] != team || self.build_progress[j] < Fx::ONE {
                continue;
            }
            let ok = self.kinds[j];
            if let Some((ak, max_d)) = adjacency_link_spec(k, ok) {
                let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                if (self.pos[j] - pos).length_sq_raw() <= lim_sq {
                    match ak {
                        AdjacencyKind::MassOutput if ok == UnitKind::MassStorage => {
                            mass_stor = (mass_stor + 1).min(4);
                        }
                        AdjacencyKind::EnergyOutput if ok == UnitKind::EnergyStorage => {
                            energy_stor = (energy_stor + 1).min(4);
                        }
                        AdjacencyKind::EnergyDiscount if is_pgen_or_hydro(ok) => {
                            energy_disc = (energy_disc + pgen_energy_discount_pct(ok) as i32).min(50);
                        }
                        _ => {}
                    }
                }
            }
        }
        (
            ((mass_stor * 25) / 2),
            ((energy_stor * 25) / 2),
            energy_disc,
        )
    }

    /// Collect all active completed Adjacency links `(pos_a, pos_b, kind)` for visual rendering!
    pub fn collect_adjacency_links(&self, team: TeamId) -> Vec<([f32; 3], [f32; 3], AdjacencyKind)> {
        let mut structs: Vec<(usize, UnitKind, Vec2Fx)> = Vec::new();
        for i in 0..self.ids.len() {
            if self.teams[i] == team
                && self.hp[i] > Fx::ZERO
                && self.build_progress[i] >= Fx::ONE
                && self.kinds[i].blueprint().is_structure
            {
                structs.push((i, self.kinds[i], self.pos[i]));
            }
        }
        let mut links = Vec::new();
        for a in 0..structs.len() {
            for b in (a + 1)..structs.len() {
                let (_, ka, pa) = structs[a];
                let (_, kb, pb) = structs[b];
                if let Some((ak, max_d)) = adjacency_link_spec(ka, kb) {
                    let lim_sq = (Fx::from_int(max_d).0 as u128).pow(2);
                    if (pb - pa).length_sq_raw() <= lim_sq {
                        let ya = self.terrain.sample_height(pa).to_f32().max(WATER_LEVEL_M_F32);
                        let yb = self.terrain.sample_height(pb).to_f32().max(WATER_LEVEL_M_F32);
                        links.push((
                            [pa.x.to_f32(), ya + 4.0, pa.z.to_f32()],
                            [pb.x.to_f32(), yb + 4.0, pb.z.to_f32()],
                            ak,
                        ));
                    }
                }
            }
        }
        links
    }

    pub fn drain_explosions(&mut self, out: &mut Vec<ExplosionEvent>) {
        out.append(&mut self.explosions);
    }

    pub fn drain_fire_events(&mut self, out: &mut Vec<WeaponFireEvent>) {
        out.append(&mut self.fire_events);
    }

    pub fn drain_build_completes(&mut self, out: &mut Vec<[f32; 3]>) {
        out.append(&mut self.build_complete_events);
    }

    pub fn drain_nuke_launch_alerts(&mut self, out: &mut Vec<[f32; 3]>) {
        out.append(&mut self.nuke_launch_alerts);
    }

    pub fn drain_tactical_alerts(&mut self, out: &mut Vec<TacticalAlertEvent>) {
        out.append(&mut self.tactical_alerts);
    }

    pub fn drain_reclaim_popups(&mut self, out: &mut Vec<ReclaimPopupEvent>) {
        out.append(&mut self.reclaim_popups);
    }

    pub fn fill_projectile_snapshot(&self, out: &mut Vec<RenderProjectile>) {
        out.clear();
        out.reserve(self.projectiles.len().saturating_sub(out.capacity()));
        for p in &self.projectiles {
            out.push(RenderProjectile {
                id: p.id,
                kind: p.kind,
                team: p.team,
                prev_pos: [p.prev_x.to_f32(), p.prev_y.to_f32(), p.prev_z.to_f32()],
                pos: [p.x.to_f32(), p.y.to_f32(), p.z.to_f32()],
            });
        }
    }

    /// Deterministic FNV-1a 64-bit checksum of full simulation state.
    pub fn state_checksum(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mix = |hash: &mut u64, val: u64| {
            *hash ^= val;
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mix(&mut h, self.tick);
        for &f in &self.factions {
            mix(&mut h, f as u64);
        }
        mix(&mut h, self.mods.resource_mult.income_mult() as u64);
        mix(
            &mut h,
            (self.mods.nothing_but_time as u64) | ((self.mods.build_power_2x as u64) << 1),
        );
        mix(&mut h, self.ids.len() as u64);
        mix(&mut h, self.props.len() as u64);
        mix(&mut h, self.projectiles.len() as u64);
        for eco in &self.economies {
            mix(&mut h, eco.mass_stored.0 as u64);
            mix(&mut h, eco.energy_stored.0 as u64);
        }
        for i in 0..self.ids.len() {
            mix(&mut h, self.ids[i] as u64);
            mix(&mut h, self.pos[i].x.0 as u64);
            mix(&mut h, self.pos[i].z.0 as u64);
            mix(&mut h, self.vel[i].x.0 as u64);
            mix(&mut h, self.vel[i].z.0 as u64);
            mix(&mut h, self.hp[i].0 as u64);
            mix(&mut h, self.build_progress[i].0 as u64);
            mix(&mut h, self.weapon_cooldown[i] as u64);
            mix(&mut h, self.kills[i] as u64);
            mix(&mut h, self.vet_level[i] as u64);
            mix(&mut h, self.overcharge_cooldown[i] as u64);
            mix(&mut h, self.shield_hp[i].0 as u64);
            mix(&mut h, self.upgrade_progress[i].0 as u64);
            mix(&mut h, self.acu_upgrades[i] as u64);
            mix(&mut h, self.nuke_stock[i] as u64);
            mix(&mut h, self.nuke_charge[i].0 as u64);
        }
        for p in &self.projectiles {
            mix(&mut h, p.id as u64);
            mix(&mut h, p.x.0 as u64);
            mix(&mut h, p.y.0 as u64);
            mix(&mut h, p.z.0 as u64);
        }
        h
    }

    /// Fill an output buffer with lightweight 3D render snapshots from Team 0's perspective.
    pub fn fill_render_snapshot(&self, out: &mut Vec<RenderUnit>) {
        self.fill_render_snapshot_for_team(0, out);
    }

    /// Fill an output buffer with lightweight 3D render snapshots from `viewer`'s Fog-of-War perspective!
    pub fn fill_render_snapshot_for_team(&self, viewer: TeamId, out: &mut Vec<RenderUnit>) {
        out.clear();
        out.reserve(self.ids.len().saturating_sub(out.capacity()));
        for i in 0..self.ids.len() {
            // Units currently aboard an Air Transport are carried inside its hull.
            if self.transported_by[i].is_some() {
                continue;
            }
            let bp = self.unit_blueprint(i);
            let px = self.prev_pos[i].x.to_f32();
            let pz = self.prev_pos[i].z.to_f32();
            let prog_f = self.build_progress[i].to_f32().clamp(0.0, 1.0);
            let air_alt = if self.build_progress[i] < Fx::ONE {
                // Experimental aircraft (e.g., Cybran Soul Ripper) sit on the ground while being built!
                0.0
            } else {
                bp.cruise_altitude.to_f32()
            };
            let py = if bp.is_air {
                self.terrain.sample_height_f32(px, pz).max(WATER_LEVEL_M_F32) + air_alt
            } else if bp.is_submerged {
                WATER_LEVEL_M_F32 - 2.2
            } else if bp.is_naval {
                WATER_LEVEL_M_F32
            } else {
                self.terrain.sample_height_f32(px, pz)
            };
            let x = self.pos[i].x.to_f32();
            let z = self.pos[i].z.to_f32();
            let y = if bp.is_air {
                self.terrain.sample_height_f32(x, z).max(WATER_LEVEL_M_F32) + air_alt
            } else if bp.is_submerged {
                WATER_LEVEL_M_F32 - 2.2
            } else if bp.is_naval {
                WATER_LEVEL_M_F32
            } else {
                self.terrain.sample_height_f32(x, z)
            };
            let bank = if bp.is_air && i < self.next_facing.len() {
                let pf = self.next_facing[i];
                let cf = self.facing[i];
                let cross = pf.x.to_f32() * cf.z.to_f32() - pf.z.to_f32() * cf.x.to_f32();
                (cross * 3.8).clamp(-0.78, 0.78)
            } else {
                0.0
            };

            let beam = self.active_beam[i].map(|(end, bkind)| {
                let bx = end.x.to_f32();
                let bz = end.z.to_f32();
                let extra_y = match bkind {
                    BeamKind::SmdIntercept => 125.0,
                    BeamKind::TmdIntercept => 26.0,
                    _ => 6.0,
                };
                let by = self.terrain.sample_height_f32(bx, bz).max(WATER_LEVEL_M_F32) + extra_y;
                ([bx, by, bz], bkind)
            });

            let factory_rally = if self.kinds[i].is_factory() && self.build_progress[i] >= Fx::ONE {
                let r = self.factory_rally[i];
                let rx = r.x.to_f32();
                let rz = r.z.to_f32();
                let ry = self.terrain.sample_height_f32(rx, rz).max(WATER_LEVEL_M_F32);
                Some([rx, ry, rz])
            } else {
                None
            };

            let intel = if self.are_allies(viewer, self.teams[i]) {
                IntelState::Visible
            } else {
                self.classify_unit_for_team(viewer, i)
            };

            let cargo_capacity = bp.cargo_capacity;
            let cargo_count = if cargo_capacity > 0 {
                let tid = self.ids[i];
                self.transported_by
                    .iter()
                    .filter(|&&tb| tb == Some(tid))
                    .count() as u8
            } else {
                0
            };

            let overcharge_ready = self.kinds[i] == UnitKind::Acu
                && self.overcharge_cooldown[i] == 0
                && (self.mods.nothing_but_time
                    || self.economies[self.teams[i] as usize].energy_stored
                        >= Fx::from_int(OVERCHARGE_ENERGY_COST));
            let shield_active = self.shield_max_hp[i] > Fx::ZERO
                && self.build_progress[i] >= Fx::ONE
                && self.shield_down_ticks[i] == 0
                && self.shield_hp[i] > Fx::ZERO
                && self.economies[self.teams[i] as usize].energy_efficiency >= Fx::HALF;

            let faction = self.factions[self.teams[i] as usize];
            let stealth_radius = if self.build_progress[i] >= Fx::ONE
                && self.economies[self.teams[i] as usize].energy_efficiency >= Fx::HALF
            {
                self.kinds[i]
                    .stealth_radius(faction)
                    .map(|r| if r > Fx::from_int(20) { r.to_f32() } else { 0.0 })
                    .unwrap_or(0.0)
            } else {
                0.0
            };

            out.push(RenderUnit {
                id: self.ids[i],
                team: self.teams[i],
                faction,
                kind: self.kinds[i],
                prev_pos: [px, py, pz],
                pos: [x, y, z],
                facing: [self.facing[i].x.to_f32(), self.facing[i].z.to_f32()],
                turret_dir: [
                    self.turret_dir[i].x.to_f32(),
                    self.turret_dir[i].z.to_f32(),
                ],
                bank,
                radius: self.radius[i].to_f32(),
                hp: self.hp[i].to_f32(),
                max_hp: self.max_hp[i].to_f32(),
                build_progress: prog_f,
                intel,
                beam,
                factory_rally,
                factory_queue_len: self.factory_queue[i].len() as u16,
                factory_repeat: self.factory_repeat[i],
                factory_paused: self.factory_paused[i],
                factory_progress: self.factory_progress[i].to_f32(),
                cargo_count,
                cargo_capacity,
                vet_level: self.vet_level[i],
                kills: self.kills[i],
                overcharge_ready,
                shield_hp: self.shield_hp[i].to_f32(),
                shield_max_hp: self.shield_max_hp[i].to_f32(),
                shield_radius: self.shield_radius[i].to_f32(),
                shield_active,
                upgrade_progress: self.upgrade_progress[i].to_f32(),
                acu_upgrades: self.acu_upgrades[i],
                acu_upgrading: self.acu_upgrading[i],
                sacu_upgrading: self.sacu_upgrading[i],
                nuke_stock: self.nuke_stock[i],
                nuke_charge: self.nuke_charge[i].to_f32(),
                radar_stealthed: self.radar_stealthed[i],
                stealth_radius,
            });
        }
    }
}

#[inline]
fn target_matches_layer(layer: TargetLayer, bp: &UnitBlueprint) -> bool {
    match layer {
        TargetLayer::Land => !bp.is_air && !bp.is_submerged,
        TargetLayer::Air => bp.is_air,
        TargetLayer::Naval => bp.is_naval,
    }
}

#[inline]
fn vet_level_for_kills(kind: UnitKind, kills: u16) -> u8 {
    let thresholds: [u16; 5] = if kind == UnitKind::Acu {
        [8, 18, 32, 50, 75]
    } else if kind.blueprint().mass_cost >= 100 {
        [5, 10, 16, 24, 35]
    } else {
        [3, 6, 10, 15, 22]
    };
    let mut lvl = 0u8;
    for &t in &thresholds {
        if kills >= t {
            lvl += 1;
        }
    }
    lvl
}

#[inline]
fn unit_base_y(terrain: &TerrainMap, pos: Vec2Fx, bp: &UnitBlueprint) -> Fx {
    let ground = terrain.sample_height(pos);
    if bp.is_air {
        ground.max(WATER_LEVEL_FX) + bp.cruise_altitude
    } else if bp.is_submerged {
        WATER_LEVEL_FX - Fx::from_ratio(22, 10)
    } else if bp.is_naval {
        WATER_LEVEL_FX
    } else {
        ground
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_across_thread_counts_in_live_battle() {
        let run_with_threads = |num_threads: usize| -> u64 {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(num_threads)
                .build()
                .unwrap();
            pool.install(|| {
                let mut world = SimWorld::new(42);
                world.spawn_battle_scenario(200); // 200 vs 200 live shooting battle!
                for _ in 0..100 {
                    world.step();
                }
                world.state_checksum()
            })
        };

        let single_thread = run_with_threads(1);
        let four_threads = run_with_threads(4);
        assert_eq!(
            single_thread, four_threads,
            "Live 200v200 ballistic battle must be bit-identical across thread counts"
        );
    }

    #[test]
    fn combat_destroys_units_and_spawns_reclaimable_wrecks() {
        let mut world = SimWorld::new(99);
        let c = MAP_SIZE_M / 2;
        // 5 Blue Strikers vs 1 Red Striker in direct weapon range in the central crossroads arena.
        for i in 0..5 {
            world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 160, c - 60 + i * 16));
        }
        let victim_id = world.spawn_unit(1, UnitKind::Striker, Vec2Fx::from_ints(c - 80, c - 28));
        let initial_wrecks = world
            .props
            .iter()
            .filter(|p| p.kind == PropKind::Wreck)
            .count();

        for _ in 0..50 {
            world.step();
        }

        assert!(
            world.find_index(victim_id).is_none(),
            "Red Striker should have been destroyed by 5 Blue Strikers"
        );
        let final_wrecks = world
            .props
            .iter()
            .filter(|p| p.kind == PropKind::Wreck)
            .count();
        assert!(
            final_wrecks > initial_wrecks,
            "Destroyed Striker must leave a reclaimable Wreck prop"
        );
    }

    #[test]
    fn lobo_artillery_fires_arcing_shells_and_deals_splash() {
        let mut world = SimWorld::new(123);
        let c = MAP_SIZE_M / 2;
        world.spawn_unit(0, UnitKind::Lobo, Vec2Fx::from_ints(c - 200, c));
        // Spotter Snoop gives vision at 220 m range so Lobo can fire at max artillery distance!
        world.spawn_unit(0, UnitKind::Snoop, Vec2Fx::from_ints(c - 140, c));
        let t1 = world.spawn_unit(1, UnitKind::PowerGenerator, Vec2Fx::from_ints(c + 20, c));
        let initial_hp = world.hp[world.find_index(t1).unwrap()];

        let mut saw_high_arc = false;
        for _ in 0..100 {
            world.step();
            for p in &world.projectiles {
                if p.kind == ProjectileKind::Artillery {
                    let ground = world.terrain.sample_height(Vec2Fx::new(p.x, p.z));
                    if p.y > ground + Fx::from_int(35) {
                        saw_high_arc = true;
                    }
                }
            }
        }
        assert!(saw_high_arc, "Lobo artillery shells must arc high above terrain");
        let after_hp = world.hp[world.find_index(t1).unwrap()];
        assert!(after_hp < initial_hp, "Lobo artillery should damage enemy PGen");
    }

    #[test]
    fn radar_reveals_blip_beyond_vision_and_snoop_confirms_visual() {
        let mut world = SimWorld::new(55);
        let sp = world.terrain.spawns[0];
        let sx = sp.x.floor_int();
        let sz = sp.z.floor_int();
        // Team 0 PGen + T1 Radar at base; enemy Striker 600 m away (outside vision, inside radar).
        world.spawn_unit(0, UnitKind::PowerGenerator, Vec2Fx::from_ints(sx - 40, sz));
        world.spawn_unit(0, UnitKind::PowerGenerator, Vec2Fx::from_ints(sx - 20, sz));
        world.spawn_unit(0, UnitKind::Radar, Vec2Fx::from_ints(sx, sz));
        let enemy_pos = Vec2Fx::from_ints(sx + 600, sz);
        world.spawn_unit(1, UnitKind::Striker, enemy_pos);
        world.step();

        assert_eq!(
            world.intels[0].classify_pos(enemy_pos),
            IntelState::RadarBlip,
            "Enemy at 600 m should appear as a Radar Blip, not full Vision"
        );

        // Spawn a Snoop scout 180 m from the enemy -> confirms full Vision!
        world.spawn_unit(0, UnitKind::Snoop, Vec2Fx::from_ints(sx + 420, sz));
        world.step();
        assert_eq!(
            world.intels[0].classify_pos(enemy_pos),
            IntelState::Visible,
            "Snoop scout should visually confirm the radar blip"
        );
    }

    #[test]
    fn line_formation_spreads_units_across_dragged_line() {
        let mut world = SimWorld::new(303);
        let sp = world.terrain.spawns[0];
        let sx = sp.x.floor_int();
        let sz = sp.z.floor_int();
        let mut units = Vec::new();
        for i in 0..6 {
            units.push(world.spawn_unit(
                0,
                UnitKind::Striker,
                Vec2Fx::from_ints(sx, sz - 60 + i * 15),
            ));
        }
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::MoveFormation {
                units,
                line_start: Vec2Fx::from_ints(sx + 260, sz - 160),
                line_end: Vec2Fx::from_ints(sx + 260, sz + 140),
                append: false,
                attack_move: false,
            },
        });
        for _ in 0..160 {
            world.step();
        }
        // Units should end spread vertically along the dragged 300 m line.
        let min_z = world.pos.iter().map(|p| p.z).min().unwrap();
        let max_z = world.pos.iter().map(|p| p.z).max().unwrap();
        assert!(
            max_z - min_z > Fx::from_int(220),
            "Line formation should fan units out across > 220 m; got span {:?}",
            max_z - min_z
        );
    }

    #[test]
    fn engineer_moving_reveals_new_fog_of_war_cells() {
        let mut world = SimWorld::new(88);
        world.spawn_skirmish_start();
        let eng_id = world.ids[1]; // First Team 0 T1 Engineer
        let sp = world.terrain.spawns[0];
        let target = Vec2Fx::from_ints(sp.x.floor_int() + 560, sp.z.floor_int()); // Unexplored plains East of NW base
        assert_eq!(world.intels[0].classify_pos(target), IntelState::Hidden);

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::MoveUnits {
                units: vec![eng_id],
                destination: target,
                append: false,
            },
        });

        for _ in 0..320 {
            world.step();
        }
        assert_eq!(
            world.intels[0].classify_pos(target),
            IntelState::Visible,
            "Engineer walking into unexplored terrain must reveal Vision & Explored fog"
        );
    }

    #[test]
    fn lobo_cannot_fire_into_unspotted_fog_of_war() {
        let mut world = SimWorld::new(77);
        let c = MAP_SIZE_M / 2;
        // Lobo (vision 180 m, range 275 m) with enemy PGen at 245 m and NO spotter or radar.
        world.spawn_unit(0, UnitKind::Lobo, Vec2Fx::from_ints(c - 200, c));
        let target = world.spawn_unit(1, UnitKind::PowerGenerator, Vec2Fx::from_ints(c + 45, c));
        let initial_hp = world.hp[world.find_index(target).unwrap()];

        for _ in 0..50 {
            world.step();
        }
        assert_eq!(
            world.hp[world.find_index(target).unwrap()],
            initial_hp,
            "Lobo must NOT fire at unspotted enemy in fog of war without Snoop or Radar"
        );
    }

    #[test]
    fn acu_builds_mex_and_factory_produces_striker() {
        let mut world = SimWorld::new(11);
        world.spawn_skirmish_start();
        let acu_id = world.ids[0];
        let mex_pos = world.terrain.deposits[0].pos;
        let sp = world.terrain.spawns[0];
        let fac_pos = Vec2Fx::from_ints(sp.x.floor_int() + 72, sp.z.floor_int());

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructure {
                builders: vec![acu_id],
                kind: UnitKind::MassExtractor,
                pos: mex_pos,
                append: false,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::BuildStructure {
                builders: vec![acu_id],
                kind: UnitKind::LandFactory,
                pos: fac_pos,
                append: true,
            },
        });

        for _ in 0..800 {
            world.step();
        }

        let fac_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::LandFactory)
            .expect("ACU should construct Land Factory");
        let fac_id = world.ids[fac_idx];
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fac_id],
                kind: UnitKind::Striker,
                count: 1,
            },
        });
        for _ in 0..200 {
            world.step();
        }
        assert!(world
            .ids
            .iter()
            .enumerate()
            .any(|(i, _)| world.teams[i] == 0 && world.kinds[i] == UnitKind::Striker));
    }

    #[test]
    fn engineer_reclaims_rock_into_mass_economy() {
        let mut world = SimWorld::new(19);
        let prop = world.props[0];
        let eng = world.spawn_unit(
            0,
            UnitKind::Engineer,
            Vec2Fx::new(prop.pos.x - Fx::from_int(15), prop.pos.z),
        );
        world.economies[0].mass_stored = Fx::from_int(10);
        let initial_mass = world.economies[0].mass_stored;

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::ReclaimProp {
                builders: vec![eng],
                prop_id: prop.id,
                append: false,
            },
        });

        for _ in 0..200 {
            world.step();
        }

        assert!(!world.props.iter().any(|p| p.id == prop.id));
        assert!(world.economies[0].mass_stored > initial_mass + Fx::from_int(40));
    }

    #[test]
    fn air_bomber_bombs_ground_and_aa_shoots_down_aircraft() {
        let mut world = SimWorld::new(2026);
        let c = MAP_SIZE_M / 2;
        // Team 0 Scorcher Bomber flying toward Team 1 Power Generator + Team 1 AA Turret + Interceptor!
        let bomber = world.spawn_unit(0, UnitKind::Bomber, Vec2Fx::from_ints(c - 120, c));
        let pgen = world.spawn_unit(1, UnitKind::PowerGenerator, Vec2Fx::from_ints(c, c));
        world.spawn_unit(1, UnitKind::AaTurret, Vec2Fx::from_ints(c + 40, c + 40));
        world.spawn_unit(1, UnitKind::AaTurret, Vec2Fx::from_ints(c + 40, c - 40));
        // Team 1 Striker must NOT be able to shoot down airborne Bomber!
        world.spawn_unit(1, UnitKind::Striker, Vec2Fx::from_ints(c - 40, c));

        let initial_pgen_hp = world.hp[world.find_index(pgen).unwrap()];
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![bomber],
                target: pgen,
                append: false,
            },
        });

        for _ in 0..200 {
            world.step();
        }

        let after_pgen_hp = world
            .find_index(pgen)
            .map(|idx| world.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            after_pgen_hp < initial_pgen_hp,
            "Scorcher Bomber should damage enemy Power Generator on bombing run"
        );
        assert!(
            world.find_index(bomber).is_none(),
            "Dual T1 Anti-Air Turrets should shoot down the raiding Scorcher Bomber"
        );
    }

    #[test]
    fn naval_frigate_bombards_shore_and_sonar_reveals_submerged_submarine() {
        let mut world = SimWorld::new(2027);
        // Southern open ocean around (5120, 9920) is guaranteed deep navigable water.
        let sub_pos = Vec2Fx::from_ints(5120, 9920);
        let sub = world.spawn_unit(1, UnitKind::Submarine, sub_pos);
        // Place a Team 0 Radar on dry shore nearby (~500 m north): radar must NOT detect submerged sub!
        let shore_pos = Vec2Fx::from_ints(5120, 9400);
        world.spawn_unit(0, UnitKind::Radar, shore_pos);
        world.rebuild_intel();
        assert_eq!(
            world.intels[0].classify_unit(world.pos[world.find_index(sub).unwrap()], UnitKind::Submarine),
            IntelState::Hidden,
            "Submerged enemy Submarine must stay hidden from land Radar without Sonar"
        );

        // Now place a Team 0 Sonar + Torpedo Launcher in coastal water -> must detect & sink the sub!
        world.spawn_unit(0, UnitKind::Sonar, Vec2Fx::from_ints(5040, 9820));
        world.spawn_unit(0, UnitKind::TorpedoLauncher, Vec2Fx::from_ints(5120, 9800));
        world.spawn_unit(0, UnitKind::TorpedoLauncher, Vec2Fx::from_ints(5200, 9820));
        world.rebuild_intel();
        assert_ne!(
            world.intels[0].classify_unit(world.pos[world.find_index(sub).unwrap()], UnitKind::Submarine),
            IntelState::Hidden,
            "Active Sonar must reveal submerged enemy Submarine"
        );

        // Also spawn a Team 0 Thunderhead Frigate off the western sea firing at a coastal enemy PGen!
        let frigate = world.spawn_unit(0, UnitKind::Frigate, Vec2Fx::from_ints(360, 5120));
        let target_pgen = world.spawn_unit(1, UnitKind::PowerGenerator, Vec2Fx::from_ints(580, 5120));
        let pgen_initial_hp = world.hp[world.find_index(target_pgen).unwrap()];
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![frigate],
                target: target_pgen,
                append: false,
            },
        });

        for _ in 0..140 {
            world.step();
        }

        assert!(
            world.find_index(sub).is_none(),
            "Dual T1 Torpedo Launchers guided by Sonar must sink the enemy Submarine"
        );
        let pgen_after_hp = world
            .find_index(target_pgen)
            .map(|idx| world.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            pgen_after_hp < pgen_initial_hp,
            "Thunderhead Frigate should bombard coastal enemy Power Generator from the ocean"
        );
        if let Some(fidx) = world.find_index(frigate) {
            assert!(
                world.terrain.is_pos_water_passable(world.pos[fidx]),
                "Frigate must remain strictly inside navigable ocean water"
            );
        }
    }

    #[test]
    fn engineer_patrol_loops_and_repairs_and_reclaims_automatically() {
        let mut world = SimWorld::new(2028);
        let c = MAP_SIZE_M / 2;
        let eng = world.spawn_unit(0, UnitKind::Engineer, Vec2Fx::from_ints(c - 60, c));
        let damaged_tank = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 20, c));
        let t_idx = world.find_index(damaged_tank).unwrap();
        world.hp[t_idx] = Fx::from_int(80); // Damaged!

        // Issue a Patrol route past the damaged Striker.
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::PatrolUnits {
                units: vec![eng],
                destination: Vec2Fx::from_ints(c + 40, c),
                append: false,
            },
        });
        for _ in 0..140 {
            world.step();
        }

        let e_idx = world.find_index(eng).unwrap();
        assert!(
            world.orders[e_idx].len() >= 2,
            "Patrol order must continuously loop waypoints instead of clearing"
        );
        let repaired_hp = world.hp[world.find_index(damaged_tank).unwrap()];
        assert!(
            repaired_hp > Fx::from_int(200),
            "Patrolling Engineer should automatically repair nearby damaged friendly Striker (got {:?})",
            repaired_hp
        );
    }

    #[test]
    fn air_transport_loads_flies_over_mountain_and_unloads_squad() {
        let mut world = SimWorld::new(2029);
        let start = Vec2Fx::from_ints(1720, 1720);
        let drop_lz = Vec2Fx::from_ints(5120, 5120);
        let transport = world.spawn_unit(0, UnitKind::AirTransport, start);
        let tank1 = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(1730, 1720));
        let tank2 = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(1710, 1730));

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::LoadTransport {
                transport,
                passengers: vec![tank1, tank2],
                append: false,
            },
        });
        // Queue Unload right after Load (Shift-chain!).
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::UnloadTransports {
                transports: vec![transport],
                destination: drop_lz,
                append: true,
            },
        });

        for _ in 0..500 {
            world.step();
        }

        for tid in [tank1, tank2] {
            let idx = world.find_index(tid).unwrap();
            assert!(
                world.transported_by[idx].is_none(),
                "Passenger should have been unloaded at LZ"
            );
            let dist_to_lz = (world.pos[idx] - drop_lz).length();
            assert!(
                dist_to_lz < Fx::from_int(80),
                "Airlifted Striker should be deployed right at the LZ (dist = {:?})",
                dist_to_lz
            );
        }
    }

    #[test]
    fn wreck_cap_enforces_50_wrecks_per_active_player() {
        let mut world = SimWorld::new(3030);
        world.spawn_skirmish_mode(GameMode::FreeForAll4P); // 4 active players -> cap = 200 wrecks
        let initial_non_wrecks = world
            .props
            .iter()
            .filter(|p| p.kind != PropKind::Wreck)
            .count();
        let c = MAP_SIZE_M / 2;
        for k in 0..260i64 {
            let uid = world.spawn_unit(
                (k % 4) as TeamId,
                UnitKind::Striker,
                Vec2Fx::from_ints(c + (k % 16) * 14, c + (k / 16) * 14),
            );
            let idx = world.find_index(uid).unwrap();
            world.hp[idx] = Fx::ZERO;
        }
        world.process_deaths();

        let wreck_count = world
            .props
            .iter()
            .filter(|p| p.kind == PropKind::Wreck)
            .count();
        let after_non_wrecks = world
            .props
            .iter()
            .filter(|p| p.kind != PropKind::Wreck)
            .count();
        assert_eq!(
            wreck_count,
            4 * WRECKS_PER_PLAYER_CAP,
            "4-player match must cap active Wrecks at 50 * 4 = 200"
        );
        assert_eq!(
            after_non_wrecks, initial_non_wrecks,
            "Wreck eviction must never delete natural map Rocks or Trees"
        );
    }

    #[test]
    fn units_steer_around_blocking_buildings_without_deadlock() {
        let mut world = SimWorld::new(4040);
        let c = MAP_SIZE_M / 2;

        // Place a Radar directly in front of a Land Factory, plus a second Factory along the line.
        let fac_pos = Vec2Fx::from_ints(c - 120, c);
        let radar_pos = Vec2Fx::from_ints(c - 65, c);
        let mid_fac_pos = Vec2Fx::from_ints(c + 10, c);
        world.spawn_unit(0, UnitKind::LandFactory, fac_pos);
        world.spawn_unit(0, UnitKind::Radar, radar_pos);
        world.spawn_unit(0, UnitKind::LandFactory, mid_fac_pos);

        // Spawn 6 Strikers lined up straight out of the first factory heading dead-center through both buildings.
        let mut tanks = Vec::new();
        for k in 0..6i64 {
            let tid = world.spawn_unit(
                0,
                UnitKind::Striker,
                Vec2Fx::from_ints(c - 96 - k * 2, c),
            );
            tanks.push(tid);
        }

        let goal = Vec2Fx::from_ints(c + 160, c);
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::MoveUnits {
                units: tanks.clone(),
                destination: goal,
                append: false,
            },
        });

        let obstacles = [
            (radar_pos, UnitKind::Radar.blueprint().radius),
            (mid_fac_pos, UnitKind::LandFactory.blueprint().radius),
        ];
        let tank_r = UnitKind::Striker.blueprint().radius;

        for _ in 0..180 {
            world.step();
            for &tid in &tanks {
                let idx = world.find_index(tid).unwrap();
                let p = world.pos[idx];
                for &(b_pos, b_r) in &obstacles {
                    let dist = (p - b_pos).length();
                    assert!(
                        dist >= tank_r + b_r,
                        "Tank {tid} clipped inside building at {:?} (dist={:?} < {:?})",
                        b_pos,
                        dist,
                        tank_r + b_r
                    );
                }
            }
        }

        for &tid in &tanks {
            let idx = world.find_index(tid).unwrap();
            let dist_to_goal = (world.pos[idx] - goal).length();
            assert!(
                dist_to_goal < Fx::from_int(75),
                "Tank {tid} got stuck on a building instead of reaching goal (pos={:?}, dist={:?})",
                world.pos[idx],
                dist_to_goal
            );
        }

        // Also verify clicking a Move order directly inside a building finishes cleanly at its edge.
        let probe = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c + 10, c + 85));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::MoveUnits {
                units: vec![probe],
                destination: mid_fac_pos,
                append: false,
            },
        });
        for _ in 0..90 {
            world.step();
        }
        let pidx = world.find_index(probe).unwrap();
        assert!(
            world.orders[pidx].is_empty(),
            "Move order targeting inside a building should complete cleanly at its perimeter"
        );
    }

    #[test]
    fn acu_overcharge_drains_energy_and_obliterates_enemy_cluster() {
        let mut world = SimWorld::new(5050);
        let c = MAP_SIZE_M / 2;
        let acu = world.spawn_unit(0, UnitKind::Acu, Vec2Fx::from_ints(c - 70, c));
        // Give Team 0 enough stored Energy for Overcharge.
        world.economies[0].energy_stored = Fx::from_int(3000);
        world.economies[0].energy_capacity = Fx::from_int(4000);

        let target_spot = Vec2Fx::from_ints(c + 20, c);
        let mut victims = Vec::new();
        for dz in [-8i64, 0, 8] {
            victims.push(world.spawn_unit(
                1,
                UnitKind::Striker,
                Vec2Fx::from_ints(c + 20, c + dz),
            ));
        }

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::Overcharge {
                acu,
                target_pos: target_spot,
                target_entity: Some(victims[1]),
            },
        });

        for _ in 0..25 {
            world.step();
        }

        let acu_idx = world.find_index(acu).unwrap();
        assert!(
            world.overcharge_cooldown[acu_idx] > 0,
            "ACU Overcharge should have fired and entered cooldown"
        );
        assert!(
            world.economies[0].energy_stored <= Fx::from_int(2000),
            "ACU Overcharge must deduct 1500 Energy (remaining = {:?})",
            world.economies[0].energy_stored
        );
        let survivors = victims
            .iter()
            .filter(|&&vid| world.find_index(vid).is_some())
            .count();
        assert_eq!(
            survivors, 0,
            "800-damage Overcharge splash should wipe all 3 clustered T1 Strikers"
        );
        assert!(
            world.kills[acu_idx] >= 3,
            "ACU should receive kill credit for Overcharge kills (kills={})",
            world.kills[acu_idx]
        );
    }

    #[test]
    fn unit_veterancy_grants_stars_bonus_hp_and_regen() {
        let mut world = SimWorld::new(6060);
        let c = MAP_SIZE_M / 2;
        let ace = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 50, c));
        let base_hp = UnitKind::Striker.blueprint().max_hp;

        // Spawn 4 crippled enemy Snoops in front of the Striker so it scores 4 kills -> Vet 1!
        for dz in [-15i64, -5, 5, 15] {
            let sid = world.spawn_unit(1, UnitKind::Snoop, Vec2Fx::from_ints(c + 10, c + dz));
            let s_idx = world.find_index(sid).unwrap();
            world.hp[s_idx] = Fx::from_int(10);
        }

        for _ in 0..80 {
            world.step();
        }

        let a_idx = world.find_index(ace).unwrap();
        assert!(world.kills[a_idx] >= 3, "Ace Striker should have >=3 kills");
        assert!(
            world.vet_level[a_idx] >= 1,
            "Ace Striker should reach Veterancy 1+ (vet={})",
            world.vet_level[a_idx]
        );
        assert!(
            world.max_hp[a_idx] > base_hp,
            "Veterancy should increase Max HP above base ({:?} > {:?})",
            world.max_hp[a_idx],
            base_hp
        );

        // Damage the veteran unit and verify passive Veterancy HP regeneration heals it!
        world.hp[a_idx] = Fx::from_int(120);
        let hp_before = world.hp[a_idx];
        for _ in 0..20 {
            world.step();
        }
        let a_idx = world.find_index(ace).unwrap();
        assert!(
            world.hp[a_idx] > hp_before,
            "Veteran unit must passively regenerate HP ({:?} -> {:?})",
            hp_before,
            world.hp[a_idx]
        );
    }

    #[test]
    fn eight_player_4v4_and_build_structure_line_work_cleanly() {
        let mut world = SimWorld::with_map(MapPreset::TwinArchipelago, 7070);
        world.spawn_skirmish_mode(GameMode::Skirmish4v4);

        // Verify all 8 players spawned and West Team (0,2,4,6) shares ally intel!
        for slot in 0..MAX_PLAYERS {
            assert!(world.active_players[slot], "Slot {slot} must be active in 4v4");
            let expected_alliance = (slot % 2) as u8;
            assert_eq!(world.alliances[slot], expected_alliance);
        }
        assert_eq!(
            world.intels[0].classify_pos(world.terrain.spawns[4]),
            IntelState::Visible,
            "4v4 Team 1 allies (0 & 4) must share live vision"
        );
        assert_eq!(
            world.intels[0].classify_pos(world.terrain.spawns[5]),
            IntelState::Hidden,
            "Enemy Team 2 base (5) must remain hidden in fog"
        );

        // Verify BuildStructureLine queues an entire row of 4 Power Generators cleanly!
        let acu0 = world.ids[0];
        let sp0 = world.terrain.spawns[0];
        let row: Vec<Vec2Fx> = (0..4i64)
            .map(|k| Vec2Fx::new(sp0.x + Fx::from_int(40 + k * 20), sp0.z))
            .collect();
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructureLine {
                builders: vec![acu0],
                kind: UnitKind::PowerGenerator,
                positions: row,
                append: false,
            },
        });
        world.step();
        assert_eq!(
            world.orders[0].len(),
            4,
            "BuildStructureLine should queue all 4 Power Generators in one atomic command"
        );

        // Verify 8-player wreck cap equals 50 * 8 = 400 wrecks!
        let c = MAP_SIZE_M / 2;
        for k in 0..450i64 {
            let uid = world.spawn_unit(
                (k % 8) as TeamId,
                UnitKind::Striker,
                Vec2Fx::from_ints(c + (k % 20) * 10 - 100, c + (k / 20) * 10 - 100),
            );
            let idx = world.find_index(uid).unwrap();
            world.hp[idx] = Fx::ZERO;
        }
        world.process_deaths();
        let wrecks = world
            .props
            .iter()
            .filter(|p| p.kind == PropKind::Wreck)
            .count();
        assert_eq!(
            wrecks,
            8 * WRECKS_PER_PLAYER_CAP,
            "8-player match must cap active Wrecks at 50 * 8 = 400"
        );
    }

    #[test]
    fn t2_shield_dome_intercepts_enemy_shells_and_recharges() {
        let mut world = SimWorld::new(8181);
        world.economies[0].energy_stored = Fx::from_int(50_000);
        world.economies[0].energy_capacity = Fx::from_int(50_000);

        let c = MAP_SIZE_M / 2;
        // Team 0 base: T2 Power Generator + Shield Generator protecting a Land Factory inside its 145m dome.
        let _pgen = world.spawn_unit(0, UnitKind::T2PowerGenerator, Vec2Fx::from_ints(c - 40, c));
        let shield_id = world.spawn_unit(0, UnitKind::ShieldGenerator, Vec2Fx::from_ints(c, c));
        let protected_id = world.spawn_unit(0, UnitKind::LandFactory, Vec2Fx::from_ints(c + 45, c));

        // Team 1 attacker: Tactical Missile Launcher + Radar outside the dome (600 m away).
        let tml_id = world.spawn_unit(
            1,
            UnitKind::TacticalMissileLauncher,
            Vec2Fx::from_ints(c + 600, c),
        );
        let _radar1 = world.spawn_unit(1, UnitKind::Radar, Vec2Fx::from_ints(c + 560, c));

        // Force TML to target the protected Land Factory inside the shield dome.
        world.enqueue_command(PlayerCommand {
            player_id: 1,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![tml_id],
                target: protected_id,
                append: false,
            },
        });

        let sh_idx = world.find_index(shield_id).unwrap();
        let initial_sh_hp = world.shield_hp[sh_idx];
        assert_eq!(initial_sh_hp, Fx::from_int(5500));

        // Step 120 ticks (12 s): TML fires at least 1 heavy missile (1200 dmg) into the dome!
        let mut saw_shield_hit = false;
        for _ in 0..120 {
            world.step();
            let s_i = world.find_index(shield_id).unwrap();
            if world.shield_hp[s_i] < initial_sh_hp {
                saw_shield_hit = true;
            }
        }
        let f_idx = world.find_index(protected_id).unwrap();
        assert!(
            saw_shield_hit,
            "SD-Pulse T2 Shield Dome must intercept incoming enemy Tactical Missile!"
        );
        assert_eq!(
            world.hp[f_idx], world.max_hp[f_idx],
            "Protected Land Factory inside the active Shield Dome must take ZERO hull damage!"
        );

        // Collapse the shield and verify it stays offline for cooldown then re-ignites cleanly!
        let s_i = world.find_index(shield_id).unwrap();
        world.shield_hp[s_i] = Fx::ZERO;
        world.shield_down_ticks[s_i] = 15;
        for _ in 0..25 {
            world.step();
        }
        let s_i = world.find_index(shield_id).unwrap();
        assert!(
            world.shield_down_ticks[s_i] == 0 && world.shield_hp[s_i] > Fx::ZERO,
            "Shield Generator must re-ignite and recharge once cooldown expires!"
        );
    }

    #[test]
    fn t1_structures_upgrade_in_place_to_t2_and_produce_t2_units() {
        let mut world = SimWorld::new(8282);
        let c = MAP_SIZE_M / 2;
        // Provide real Mass Storage & T2 Energy so both upgrades run at 100% economy efficiency.
        let _pgen = world.spawn_unit(0, UnitKind::T2PowerGenerator, Vec2Fx::from_ints(c - 80, c));
        for k in 0..4i64 {
            world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c - 120, c - 60 + k * 30));
        }
        world.economies[0].mass_stored = Fx::from_int(2_600);
        world.economies[0].energy_stored = Fx::from_int(12_000);
        let mex_id = world.spawn_unit(0, UnitKind::MassExtractor, Vec2Fx::from_ints(c, c - 40));
        let fac_id = world.spawn_unit(0, UnitKind::LandFactory, Vec2Fx::from_ints(c, c + 40));
        let acu_id = world.spawn_unit(0, UnitKind::Acu, Vec2Fx::from_ints(c - 20, c + 40));

        // Issue in-place Upgrade commands to both T1 Mex and T1 Land Factory, and have ACU assist the Factory!
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::UpgradeStructures {
                structures: vec![mex_id, fac_id],
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::AssistEntity {
                builders: vec![acu_id],
                target: fac_id,
                append: false,
            },
        });

        // Simulate 1000 ticks (100 s) — ACU-assisted Factory upgrades rapidly & solo Mex completes its 90s upgrade!
        for _ in 0..1000 {
            world.step();
        }
        let m_idx = world.find_index(mex_id).expect("upgraded Mex keeps EntityId");
        let f_idx = world.find_index(fac_id).expect("upgraded Factory keeps EntityId");
        assert_eq!(
            world.kinds[m_idx],
            UnitKind::T2MassExtractor,
            "MassExtractor must upgrade in-place to T2MassExtractor"
        );
        assert_eq!(
            world.kinds[f_idx],
            UnitKind::T2LandFactory,
            "LandFactory must upgrade in-place to T2LandFactory"
        );

        // Queue a T2 Engineer + Pillar Heavy Tank from the newly upgraded T2 Land Factory!
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fac_id],
                kind: UnitKind::T2Engineer,
                count: 1,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 4,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fac_id],
                kind: UnitKind::Pillar,
                count: 1,
            },
        });
        for _ in 0..320 {
            world.step();
        }
        let has_t2_eng = world
            .kinds
            .iter()
            .any(|&k| k == UnitKind::T2Engineer);
        let has_pillar = world.kinds.iter().any(|&k| k == UnitKind::Pillar);
        assert!(has_t2_eng, "T2LandFactory must produce T2Engineer");
        assert!(has_pillar, "T2LandFactory must produce Pillar T2 Heavy Tank");
    }

    #[test]
    fn t2_tmd_intercepts_incoming_tml_missile_mid_air() {
        let mut world = SimWorld::new(8383);
        let c = MAP_SIZE_M / 2;
        let tmd_id = world.spawn_unit(0, UnitKind::TacticalMissileDefense, Vec2Fx::from_ints(c, c));
        let factory_id = world.spawn_unit(0, UnitKind::LandFactory, Vec2Fx::from_ints(c + 30, c));
        let tml_id = world.spawn_unit(
            1,
            UnitKind::TacticalMissileLauncher,
            Vec2Fx::from_ints(c + 620, c),
        );
        let _radar1 = world.spawn_unit(1, UnitKind::Radar, Vec2Fx::from_ints(c + 580, c));

        world.enqueue_command(PlayerCommand {
            player_id: 1,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![tml_id],
                target: factory_id,
                append: false,
            },
        });

        let mut saw_tmd_beam = false;
        for _ in 0..140 {
            world.step();
            if let Some(t_idx) = world.find_index(tmd_id) {
                if matches!(world.active_beam[t_idx], Some((_, BeamKind::TmdIntercept))) {
                    saw_tmd_beam = true;
                }
            }
        }
        let f_idx = world.find_index(factory_id).unwrap();
        assert!(
            saw_tmd_beam,
            "Buzzkill T2 TMD must fire TmdIntercept laser at incoming enemy TML missile!"
        );
        assert_eq!(
            world.hp[f_idx], world.max_hp[f_idx],
            "Protected LandFactory must take ZERO damage when TMD intercepts the incoming missile!"
        );
    }

    #[test]
    fn acu_enhancements_and_parashield_mobile_dome_work_cleanly() {
        let mut world = SimWorld::new(8484);
        let c = MAP_SIZE_M / 2;
        let _pgen = world.spawn_unit(0, UnitKind::T2PowerGenerator, Vec2Fx::from_ints(c - 80, c));
        for k in 0..4i64 {
            world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c - 120, c - 60 + k * 30));
        }
        world.economies[0].mass_stored = Fx::from_int(2_600);
        world.economies[0].energy_stored = Fx::from_int(20_000);

        let acu_id = world.spawn_unit(0, UnitKind::Acu, Vec2Fx::from_ints(c, c));
        let eng_id = world.spawn_unit(0, UnitKind::T2Engineer, Vec2Fx::from_ints(c - 18, c));

        // Have T2 Engineer assist the ACU while installing all 3 Commander Enhancements!
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::AssistEntity {
                builders: vec![eng_id],
                target: acu_id,
                append: false,
            },
        });

        for (seq, up) in [
            (2, AcuUpgrade::T2Engineering),
            (3, AcuUpgrade::PersonalShield),
            (4, AcuUpgrade::HeavyGun),
        ] {
            world.enqueue_command(PlayerCommand {
                player_id: 0,
                seq,
                kind: CommandKind::UpgradeAcu {
                    acu: acu_id,
                    upgrade: up,
                },
            });
            for _ in 0..320 {
                world.step();
            }
        }

        let a_idx = world.find_index(acu_id).unwrap();
        assert!(world.unit_can_build_t2(a_idx), "T2Engineering must unlock T2 building on ACU");
        assert_eq!(world.unit_build_power(a_idx), Fx::from_int(22));
        assert_eq!(world.shield_max_hp[a_idx], Fx::from_int(5000));
        assert_eq!(world.shield_radius[a_idx], Fx::from_int(34));
        let wpn = world.unit_primary_weapon(a_idx).unwrap();
        assert_eq!(wpn.range, Fx::from_int(215));
        assert_eq!(wpn.damage, Fx::from_int(155));

        // Verify T2 Land HQ can produce a Parashield Mobile Shield with an active 78m 2400 HP dome!
        let fac_id = world.spawn_unit(0, UnitKind::T2LandFactory, Vec2Fx::from_ints(c + 55, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 5,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fac_id],
                kind: UnitKind::MobileShield,
                count: 1,
            },
        });
        for _ in 0..260 {
            world.step();
        }
        let ps_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::MobileShield)
            .expect("T2LandFactory must produce Parashield MobileShield");
        assert_eq!(world.shield_max_hp[ps_idx], Fx::from_int(2400));
        assert_eq!(world.shield_radius[ps_idx], Fx::from_int(78));
    }

    #[test]
    fn t3_strategic_nuke_obliterates_unprotected_base_and_smd_intercepts_it() {
        // Part A: Undefended enemy base is obliterated by a 3,200 m cross-map Strategic Nuke!
        let mut world = SimWorld::new(9191);
        let c = MAP_SIZE_M / 2;
        let silo_id = world.spawn_unit(0, UnitKind::NukeSilo, Vec2Fx::from_ints(c - 1600, c));
        let s_idx = world.find_index(silo_id).unwrap();
        world.nuke_stock[s_idx] = 2;

        let target_pos = Vec2Fx::from_ints(c + 1600, c);
        let enemy_fac = world.spawn_unit(1, UnitKind::T3LandFactory, target_pos);

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::LaunchNuke {
                silos: vec![silo_id],
                target: target_pos,
            },
        });

        // 3,200 m / 230 m/s ~= 14 s = 140 ticks -> step 200 ticks to guarantee detonation!
        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.find_index(enemy_fac).is_none(),
            "Undefended T3 Land HQ must be vaporized by a 95,000 dmg Strategic Nuke!"
        );

        // Part B: Armed T3 AntiNuke (SMD) intercepts the second Strategic Nuke mid-air!
        let protected_fac = world.spawn_unit(1, UnitKind::T3LandFactory, target_pos);
        let smd_id = world.spawn_unit(1, UnitKind::AntiNuke, Vec2Fx::from_ints(c + 1500, c));
        let smd_idx = world.find_index(smd_id).unwrap();
        assert_eq!(world.nuke_stock[smd_idx], 1, "Completed SMD must start with 1 interceptor");

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::LaunchNuke {
                silos: vec![silo_id],
                target: target_pos,
            },
        });

        let mut saw_smd = false;
        for _ in 0..200 {
            world.step();
            if let Some(i) = world.find_index(smd_id) {
                if matches!(world.active_beam[i], Some((_, BeamKind::SmdIntercept))) {
                    saw_smd = true;
                }
            }
        }
        assert!(saw_smd, "T3 SMD Anti-Nuke must fire SmdIntercept beam at incoming Strategic Nuke!");
        let f_idx = world
            .find_index(protected_fac)
            .expect("SMD-protected T3 Land HQ must survive!");
        assert_eq!(
            world.hp[f_idx], world.max_hp[f_idx],
            "SMD-protected T3 Land HQ must take ZERO damage!"
        );
        let smd_idx = world.find_index(smd_id).unwrap();
        assert_eq!(world.nuke_stock[smd_idx], 0, "SMD must consume 1 interceptor missile");

        // Part C: A simultaneous 2-silo Strategic Nuke salvo overwhelms a single stocked SMD
        // because the SMD has a 5.0 s interceptor launch cooldown!
        let silo2_id = world.spawn_unit(0, UnitKind::NukeSilo, Vec2Fx::from_ints(c - 1600, c + 60));
        let s1_idx = world.find_index(silo_id).unwrap();
        let s2_idx = world.find_index(silo2_id).unwrap();
        world.nuke_stock[s1_idx] = 1;
        world.nuke_stock[s2_idx] = 1;
        let smd_idx = world.find_index(smd_id).unwrap();
        world.nuke_stock[smd_idx] = 3;
        world.weapon_cooldown[smd_idx] = 0;

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::LaunchNuke {
                silos: vec![silo_id, silo2_id],
                target: target_pos,
            },
        });
        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.find_index(protected_fac).is_none(),
            "A simultaneous 2-silo nuke salvo must overwhelm 1 SMD's 5.0 s launch cooldown!"
        );
    }

    #[test]
    fn t3_engineer_builds_t4_fatboy_which_shields_fires_and_produces_tanks() {
        let mut world = SimWorld::new(9292);
        let c = MAP_SIZE_M / 2;
        for k in 0..4i64 {
            world.spawn_unit(0, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c - 220, c - 90 + k * 60));
        }
        for k in 0..8i64 {
            world.spawn_unit(0, UnitKind::T3MassExtractor, Vec2Fx::from_ints(c - 150, c - 140 + k * 40));
            world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c - 180, c - 140 + k * 40));
        }
        world.economies[0].mass_stored = Fx::from_int(4_000);
        world.economies[0].energy_stored = Fx::from_int(40_000);

        // Spawn 4 T3 Engineers to construct a T4 Fatboy Experimental in the field!
        let mut engs = Vec::new();
        for k in 0..4i64 {
            engs.push(world.spawn_unit(
                0,
                UnitKind::T3Engineer,
                Vec2Fx::from_ints(c - 30, c - 30 + k * 20),
            ));
        }
        let fb_pos = Vec2Fx::from_ints(c + 20, c);
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructure {
                builders: engs,
                kind: UnitKind::Fatboy,
                pos: fb_pos,
                append: false,
            },
        });
        for _ in 0..1400 {
            world.step();
            if world
                .kinds
                .iter()
                .enumerate()
                .any(|(i, &k)| k == UnitKind::Fatboy && world.build_progress[i] >= Fx::ONE)
            {
                break;
            }
        }
        let fb_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::Fatboy)
            .expect("T3 Engineers must build T4 Fatboy Experimental");
        assert!(
            world.build_progress[fb_idx] >= Fx::ONE,
            "Fatboy should finish construction cleanly"
        );
        assert_eq!(world.shield_max_hp[fb_idx], Fx::from_int(20000));
        assert_eq!(world.shield_radius[fb_idx], Fx::from_int(120));

        // Queue a Pillar T2 Tank straight from the Fatboy's onboard mobile factory!
        let fb_id = world.ids[fb_idx];
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fb_id],
                kind: UnitKind::Pillar,
                count: 1,
            },
        });
        for _ in 0..540 {
            world.step();
        }
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::Pillar),
            "Fatboy onboard Mobile Factory must produce a Pillar tank!"
        );
    }

    #[test]
    fn game_mods_resource_multipliers_nothing_but_time_and_2x_bp_work() {
        let measure_income = |res_mod: ResourceMod| -> (Fx, Fx, Fx) {
            let mut w = SimWorld::new(777);
            w.mods.resource_mult = res_mod;
            w.spawn_skirmish_mode(GameMode::Skirmish1v1);
            let c = DEFAULT_MAP_SIZE_M / 2;
            w.spawn_unit(0, UnitKind::T2MassExtractor, Vec2Fx::from_ints(c, c));
            w.spawn_unit(0, UnitKind::PowerGenerator, Vec2Fx::from_ints(c + 40, c));
            w.step();
            let eco = w.economies[0];
            (eco.mass_income, eco.energy_income, eco.mass_capacity)
        };
        let (m1, e1, cap1) = measure_income(ResourceMod::Standard1x);
        let (m2, e2, cap2) = measure_income(ResourceMod::Resources2x);
        let (m10, e10, cap10) = measure_income(ResourceMod::Resources10x);

        assert_eq!(m2, m1 * Fx::from_int(2), "2x Resources must double Mass income");
        assert_eq!(e2, e1 * Fx::from_int(2), "2x Resources must double Energy income");
        assert_eq!(cap2, cap1 * Fx::from_int(2), "2x Resources must double storage cap");
        assert_eq!(m10, m1 * Fx::from_int(10), "10x Resources must 10x Mass income");
        assert_eq!(e10, e1 * Fx::from_int(10), "10x Resources must 10x Energy income");
        assert_eq!(cap10, cap1 * Fx::from_int(5), "10x Resources must 5x storage cap");

        // Nothing But Time + 2x Build Power: build a Fatboy with ZERO stored resources at 2x speed!
        let mut nbt = SimWorld::new(778);
        nbt.mods = GameMods {
            resource_mult: ResourceMod::Standard1x,
            nothing_but_time: true,
            build_power_2x: true,
        };
        nbt.spawn_skirmish_mode(GameMode::Skirmish1v1);
        nbt.economies[0].mass_stored = Fx::ZERO;
        nbt.economies[0].energy_stored = Fx::ZERO;
        let c = DEFAULT_MAP_SIZE_M / 2;
        let mut engs = Vec::new();
        for k in 0..4i64 {
            engs.push(nbt.spawn_unit(
                0,
                UnitKind::T3Engineer,
                Vec2Fx::from_ints(c - 25, c - 30 + k * 20),
            ));
        }
        nbt.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructure {
                builders: engs,
                kind: UnitKind::Fatboy,
                pos: Vec2Fx::from_ints(c + 20, c),
                append: false,
            },
        });
        // With 4 T3 Engineers @ 2x BP (208 BP total), 11,000 BT finishes in ~530 ticks (< 650)!
        for _ in 0..650 {
            nbt.step();
        }
        assert!(
            nbt.kinds
                .iter()
                .enumerate()
                .any(|(i, &k)| k == UnitKind::Fatboy && nbt.build_progress[i] >= Fx::ONE),
            "Nothing But Time + 2x BP must finish Fatboy at full 2x speed with zero stored eco!"
        );
        assert_eq!(nbt.economies[0].mass_efficiency, Fx::ONE);
        assert_eq!(nbt.economies[0].energy_efficiency, Fx::ONE);
    }

    #[test]
    fn acu_t3_engineering_prerequisite_and_t3_sam_flak_artillery_work() {
        let mut world = SimWorld::new(888);
        world.mods.nothing_but_time = true;
        world.spawn_skirmish_mode(GameMode::Skirmish1v1);
        let c = DEFAULT_MAP_SIZE_M / 2;
        let acu_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::Acu && world.teams[0] == 0)
            .unwrap();
        let acu_id = world.ids[acu_idx];
        let base_pos = Vec2Fx::from_ints(c, c);
        world.pos[acu_idx] = base_pos;
        world.prev_pos[acu_idx] = base_pos;

        // 1. Prerequisite check: T3 Engineering MUST be rejected before T2 Engineering is installed!
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::UpgradeAcu {
                acu: acu_id,
                upgrade: AcuUpgrade::T3Engineering,
            },
        });
        world.step();
        assert_eq!(
            world.acu_upgrading[acu_idx], None,
            "ACU must not start T3 Engineering without T2 Engineering first"
        );

        // 2. Install T2 Engineering -> then T3 Engineering!
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::UpgradeAcu {
                acu: acu_id,
                upgrade: AcuUpgrade::T2Engineering,
            },
        });
        for _ in 0..560 {
            world.step();
        }
        assert!(world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::T2Engineering));

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::UpgradeAcu {
                acu: acu_id,
                upgrade: AcuUpgrade::T3Engineering,
            },
        });
        for _ in 0..460 {
            world.step();
        }
        assert!(
            world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::T3Engineering),
            "ACU must finish T3 Engineering upgrade"
        );
        assert_eq!(world.unit_build_power(acu_idx), Fx::from_int(42));
        assert!(world.unit_can_build_t3(acu_idx));

        // 3. T3-upgraded ACU builds a Flayer T3 SAM directly in the field!
        let sam_pos = Vec2Fx::from_ints(c + 45, c);
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 4,
            kind: CommandKind::BuildStructure {
                builders: vec![acu_id],
                kind: UnitKind::T3SamLauncher,
                pos: sam_pos,
                append: false,
            },
        });
        for _ in 0..540 {
            world.step();
        }
        let sam_built = world
            .kinds
            .iter()
            .enumerate()
            .any(|(i, &k)| k == UnitKind::T3SamLauncher && world.build_progress[i] >= Fx::ONE);
        assert!(sam_built, "T3-upgraded ACU must construct a Flayer T3 SAM!");

        // 4. Spawn an enemy Strategic Bomber attacking our ACU over T3 SAM + T2 Flak -> must be shot down!
        world.spawn_unit(0, UnitKind::T2AaFlak, Vec2Fx::from_ints(c + 20, c + 30));
        let bomber_id = world.spawn_unit(
            1,
            UnitKind::StrategicBomber,
            Vec2Fx::from_ints(c + 340, c),
        );
        world.enqueue_command(PlayerCommand {
            player_id: 1,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![bomber_id],
                target: acu_id,
                append: false,
            },
        });
        for _ in 0..240 {
            world.step();
            if world.find_index(bomber_id).is_none() {
                break;
            }
        }
        assert!(
            world.find_index(bomber_id).is_none(),
            "Flayer T3 SAM + Air Cleaner T2 Flak must shoot down raiding Strategic Bomber!"
        );

        // 5. Verify Duke T3 Heavy Artillery shells a spotted enemy structure 1,400 m away!
        world.spawn_unit(0, UnitKind::T3HeavyArtillery, Vec2Fx::from_ints(c - 60, c));
        let enemy_target = world.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 1340, c));
        world.spawn_unit(0, UnitKind::OmniSensor, Vec2Fx::from_ints(c + 900, c));
        world.rebuild_intel();
        let initial_hp = world.hp[world.find_index(enemy_target).unwrap()];
        for _ in 0..160 {
            world.step();
        }
        let after_hp = world
            .find_index(enemy_target)
            .map(|idx| world.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            after_hp < initial_hp,
            "Duke T3 Heavy Artillery must bombard enemy base 1,400 m away!"
        );
    }

    #[test]
    fn mass_fabricators_convert_energy_and_mavor_shells_across_5km_map() {
        // 1. Mass Fabricator generates +16 M/s when Energy is healthy, and auto-pauses when Energy stalls!
        let mut world = SimWorld::new(909);
        world.spawn_skirmish_mode(GameMode::Skirmish1v1);
        let c = DEFAULT_MAP_SIZE_M / 2;
        world.spawn_unit(0, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c - 80, c));
        world.spawn_unit(0, UnitKind::T3MassFabricator, Vec2Fx::from_ints(c - 40, c));
        world.step();
        assert_eq!(
            world.economies[0].mass_income,
            Fx::from_int(17),
            "ACU (+1) + T3 Mass Fab (+16) must yield +17 M/s when powered!"
        );

        // Simulate empty Energy stall -> Mass Fab pauses cleanly on the next tick!
        let pgen_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::T3PowerGenerator)
            .unwrap();
        world.hp[pgen_idx] = Fx::ZERO;
        world.economies[0].energy_stored = Fx::ZERO;
        world.economies[0].energy_efficiency = Fx::ZERO;
        world.step();
        world.step();
        assert_eq!(
            world.economies[0].mass_income,
            Fx::from_int(1),
            "T3 Mass Fab must auto-pause during Energy stall to protect shields/radar!"
        );

        // 2. Mavor T4 Experimental Strategic Artillery shells an enemy base 5,000 m across the map!
        let mut mw = SimWorld::new(910);
        mw.mods.nothing_but_time = true;
        mw.spawn_skirmish_mode(GameMode::Skirmish1v1);
        mw.spawn_unit(0, UnitKind::Mavor, Vec2Fx::from_ints(1800, 1800));
        let target = mw.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(6800, 6800));
        mw.spawn_unit(0, UnitKind::SpyPlane, Vec2Fx::from_ints(6600, 6600));
        mw.rebuild_intel();
        let start_hp = mw.hp[mw.find_index(target).unwrap()];
        for _ in 0..280 {
            mw.step();
            if mw.find_index(target).is_none() {
                break;
            }
        }
        let end_hp = mw
            .find_index(target)
            .map(|idx| mw.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            end_hp < start_hp,
            "Mavor T4 Experimental must bombard spotted enemy base >7 km away across the map!"
        );
    }

    #[test]
    fn uef_endgame_quantum_gate_sacu_atlantis_novax_and_acu_tml_work() {
        let mut world = SimWorld::new(999);
        world.mods.nothing_but_time = true;
        world.mods.build_power_2x = true;
        world.spawn_skirmish_mode(GameMode::Skirmish1v1);
        let c = DEFAULT_MAP_SIZE_M / 2;

        // 1. Quantum Gateway summons a T3 Support ACU (SACU) with 6,500 HP shield & T4 build capability!
        let gate_id = world.spawn_unit(0, UnitKind::QuantumGateway, Vec2Fx::from_ints(c - 120, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![gate_id],
                kind: UnitKind::Sacu,
                count: 1,
            },
        });
        for _ in 0..240 {
            world.step();
            if world.kinds.iter().any(|&k| k == UnitKind::Sacu) {
                break;
            }
        }
        let sacu_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::Sacu)
            .expect("Quantum Gateway must summon a UEF SACU!");
        assert_eq!(world.shield_max_hp[sacu_idx], Fx::from_int(6500));
        assert!(world.unit_can_build_t3(sacu_idx));

        // 2. Spawning a Novax Center launches an untargetable Orbital Defense Satellite!
        let novax_center_id = world.spawn_unit(0, UnitKind::NovaxCenter, Vec2Fx::from_ints(c - 60, c));
        let sat_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::NovaxSatellite)
            .expect("Novax Center must launch its Novax Defense Satellite!");
        let sat_id = world.ids[sat_idx];
        assert!(world.kinds[sat_idx].is_orbital());

        // Enemy T3 SAM cannot target or damage the orbiting Novax Satellite, while Novax lasers the SAM!
        let enemy_sam = world.spawn_unit(1, UnitKind::T3SamLauncher, Vec2Fx::from_ints(c + 40, c));
        world.rebuild_intel();
        for _ in 0..160 {
            world.step();
            if world.find_index(enemy_sam).is_none() {
                break;
            }
        }
        assert!(
            world.find_index(enemy_sam).is_none(),
            "Novax Orbital Satellite must destroy enemy T3 SAM below!"
        );
        let sat_after = world.find_index(sat_id).expect("Novax Satellite must remain untargetable in orbit!");
        assert_eq!(world.hp[sat_after], world.max_hp[sat_after]);

        // Destroying the Novax Center must crash its linked Orbital Defense Satellite!
        let nc_idx = world.find_index(novax_center_id).unwrap();
        world.hp[nc_idx] = Fx::ZERO;
        world.step();
        assert!(
            world.find_index(sat_id).is_none(),
            "Destroying Novax Center must destroy its linked Novax Satellite!"
        );

        // 3. Atlantis T4 Submersible Carrier produces a Wasp T3 ASF right from the ocean!
        let atlantis_id = world.spawn_unit(0, UnitKind::Atlantis, Vec2Fx::from_ints(360, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![atlantis_id],
                kind: UnitKind::AirSuperiorityFighter,
                count: 1,
            },
        });
        for _ in 0..60 {
            world.step();
        }
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::AirSuperiorityFighter),
            "Atlantis T4 Carrier must launch Wasp T3 ASF from the ocean!"
        );

        // 4. ACU Tactical Missile enhancement fires 620 m secondary cruise missiles!
        let acu_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::Acu && world.teams[0] == 0)
            .unwrap();
        world.pos[acu_idx] = Vec2Fx::from_ints(c, c + 120);
        world.prev_pos[acu_idx] = world.pos[acu_idx];
        world.acu_upgrades[acu_idx] |= AcuUpgrade::TacticalMissile.bit();
        let enemy_pgen = world.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 480, c + 120));
        world.spawn_unit(0, UnitKind::Radar, Vec2Fx::from_ints(c + 200, c + 120));
        world.rebuild_intel();
        let pgen_start = world.hp[world.find_index(enemy_pgen).unwrap()];
        for _ in 0..200 {
            world.step();
        }
        let pgen_end = world
            .find_index(enemy_pgen)
            .map(|idx| world.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            pgen_end < pgen_start,
            "ACU with Tactical Missile enhancement must hit enemy structure 480 m away!"
        );
    }

    #[test]
    fn cybran_nation_stealth_microwave_monkeylord_megalith_soulripper_scathis_work() {
        let mut world = SimWorld::new(9797);
        world.set_team_faction(0, Faction::Cybran);
        world.set_team_faction(1, Faction::Uef);
        world.mods.nothing_but_time = true;
        let c = MAP_SIZE_M / 2;

        // 1. Asymmetric Cybran blueprints: Mantis is faster than UEF Striker & fires crimson CybranLaser!
        let uef_striker = UnitKind::Striker.blueprint_for(Faction::Uef);
        let cyb_mantis = UnitKind::Striker.blueprint_for(Faction::Cybran);
        assert_eq!(cyb_mantis.name, "Mantis T1 Assault Bot");
        assert!(cyb_mantis.max_speed > uef_striker.max_speed);
        assert_eq!(
            cyb_mantis.weapon.unwrap().projectile_kind,
            ProjectileKind::CybranLaser
        );

        // 2. Real Cybran Radar Stealth: Deceiver hides nearby Cybran Rhino from enemy UEF Radar!
        let _uef_radar = world.spawn_unit(1, UnitKind::Radar, Vec2Fx::from_ints(c - 420, c));
        let _deceiver = world.spawn_unit(0, UnitKind::MobileShield, Vec2Fx::from_ints(c + 80, c));
        let rhino_id = world.spawn_unit(0, UnitKind::Pillar, Vec2Fx::from_ints(c + 120, c));
        world.rebuild_intel();
        let rhino_idx = world.find_index(rhino_id).unwrap();
        assert!(
            world.radar_stealthed[rhino_idx],
            "Cybran Deceiver must stealth allied units within 130 m!"
        );
        assert_eq!(
            world.classify_unit_for_team(1, rhino_idx),
            IntelState::Hidden,
            "Enemy Radar alone must NOT detect a Radar-Stealthed Cybran unit!"
        );
        // A UEF T3 Omni Sensor pierces Cybran Radar Stealth via its 750 m Vision ring!
        let _uef_omni = world.spawn_unit(1, UnitKind::OmniSensor, Vec2Fx::from_ints(c - 300, c));
        world.rebuild_intel();
        assert_eq!(
            world.classify_unit_for_team(1, rhino_idx),
            IntelState::Visible,
            "T3 Omni Sensor must pierce Cybran Radar Stealth!"
        );

        // 3. Faction gating: Cybran T3 Engineer cannot build UEF Fatboy, but CAN build Monkeylord!
        let cyb_eng = world.spawn_unit(0, UnitKind::T3Engineer, Vec2Fx::from_ints(c, c - 120));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructure {
                builders: vec![cyb_eng],
                kind: UnitKind::Fatboy,
                pos: Vec2Fx::from_ints(c + 40, c - 120),
                append: false,
            },
        });
        world.step();
        let eng_idx = world.find_index(cyb_eng).unwrap();
        assert!(
            world.orders[eng_idx].is_empty(),
            "Cybran builder must NOT be allowed to build UEF-exclusive Fatboy!"
        );

        // 4. Monkeylord Spiderbot projects continuous MicrowaveLaser beam & melts enemy structure!
        let ml_id = world.spawn_unit(0, UnitKind::Monkeylord, Vec2Fx::from_ints(c, c + 240));
        let enemy_fac = world.spawn_unit(1, UnitKind::T3LandFactory, Vec2Fx::from_ints(c + 220, c + 240));
        let mut saw_microwave = false;
        for _ in 0..130 {
            world.step();
            if let Some(i) = world.find_index(ml_id) {
                if matches!(world.active_beam[i], Some((_, BeamKind::MicrowaveLaser))) {
                    saw_microwave = true;
                }
            }
        }
        assert!(
            saw_microwave,
            "Cybran Monkeylord must emit BeamKind::MicrowaveLaser while firing!"
        );
        assert!(
            world.find_index(enemy_fac).is_none(),
            "Monkeylord Heavy Microwave Laser must melt enemy T3 Land Factory!"
        );

        // 5. Megalith T4 Crab Bot acts as a mobile T1-T3 Land Factory & spawns a Loyalist (Titan)!
        let mega_id = world.spawn_unit(0, UnitKind::Megalith, Vec2Fx::from_ints(c - 120, c + 360));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![mega_id],
                kind: UnitKind::Titan,
                count: 1,
            },
        });
        // 6. Soul Ripper Gunship & Scathis Rapid-Fire Artillery spawn and fire cleanly!
        let _sr = world.spawn_unit(0, UnitKind::SoulRipper, Vec2Fx::from_ints(c, c - 260));
        let _sc = world.spawn_unit(0, UnitKind::Scathis, Vec2Fx::from_ints(c - 900, c - 260));
        let far_target = world.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 400, c - 260));
        let _cyb_omni = world.spawn_unit(0, UnitKind::OmniSensor, Vec2Fx::from_ints(c + 100, c - 260));
        world.rebuild_intel();
        let far_start = world.hp[world.find_index(far_target).unwrap()];
        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::Titan),
            "Megalith T4 Crab Bot must produce Loyalist (Titan) from its onboard mobile factory!"
        );
        let far_end = world
            .find_index(far_target)
            .map(|idx| world.hp[idx])
            .unwrap_or(Fx::ZERO);
        assert!(
            far_end < far_start,
            "Soul Ripper & Scathis rapid-fire artillery must hammer enemy base!"
        );
    }

    #[test]
    fn aeon_illuminate_shields_phason_colossus_czar_tempest_paragon_work() {
        let mut world = SimWorld::new(9898);
        world.set_team_faction(0, Faction::Aeon);
        world.set_team_faction(1, Faction::Uef);
        let c = MAP_SIZE_M / 2;

        // 1. Asymmetric Aeon blueprints: Aurora outranges UEF Striker & fires AeonPlasma; Obsidian has a personal shield!
        let uef_striker = UnitKind::Striker.blueprint_for(Faction::Uef);
        let aeon_aurora = UnitKind::Striker.blueprint_for(Faction::Aeon);
        assert_eq!(aeon_aurora.name, "Aurora T1 Hover Tank");
        assert!(aeon_aurora.weapon.unwrap().range > uef_striker.weapon.unwrap().range);
        assert_eq!(
            aeon_aurora.weapon.unwrap().projectile_kind,
            ProjectileKind::AeonPlasma
        );
        let obs_id = world.spawn_unit(0, UnitKind::Pillar, Vec2Fx::from_ints(c - 100, c));
        let obs_idx = world.find_index(obs_id).unwrap();
        assert!(
            world.shield_max_hp[obs_idx] > Fx::ZERO,
            "Aeon Obsidian T2 Tank must spawn with its personal energy shield!"
        );

        // 2. Paragon Infinite Resource Generator produces +1,000 M/s and +100,000 E/s!
        let paragon_id = world.spawn_unit(0, UnitKind::Paragon, Vec2Fx::from_ints(c - 220, c - 220));
        world.step();
        assert!(
            world.economies[0].mass_income >= Fx::from_int(1000)
                && world.economies[0].energy_income >= Fx::from_int(100000),
            "Aeon Paragon must generate >= +1000 M/s & +100,000 E/s!"
        );
        let _ = paragon_id;

        // 3. Faction gating: Aeon builder cannot build Monkeylord or Fatboy!
        let aeon_eng = world.spawn_unit(0, UnitKind::T3Engineer, Vec2Fx::from_ints(c, c - 140));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildStructure {
                builders: vec![aeon_eng],
                kind: UnitKind::Monkeylord,
                pos: Vec2Fx::from_ints(c + 40, c - 140),
                append: false,
            },
        });
        world.step();
        assert!(
            world.orders[world.find_index(aeon_eng).unwrap()].is_empty(),
            "Aeon builder must NOT be allowed to build Cybran-exclusive Monkeylord!"
        );

        // 4. Galactic Colossus emits BeamKind::PhasonLaser and melts an enemy T3 Land HQ!
        let gc_id = world.spawn_unit(0, UnitKind::GalacticColossus, Vec2Fx::from_ints(c, c + 200));
        let enemy_fac = world.spawn_unit(1, UnitKind::T3LandFactory, Vec2Fx::from_ints(c + 240, c + 200));
        let mut saw_phason = false;
        for _ in 0..120 {
            world.step();
            if let Some(i) = world.find_index(gc_id) {
                if matches!(world.active_beam[i], Some((_, BeamKind::PhasonLaser))) {
                    saw_phason = true;
                }
            }
        }
        assert!(
            saw_phason,
            "Aeon Galactic Colossus must emit BeamKind::PhasonLaser while firing!"
        );
        assert!(
            world.find_index(enemy_fac).is_none(),
            "Galactic Colossus Phason Eye Laser must melt enemy T3 Land HQ!"
        );

        // 5. CZAR Flying Saucer produces Corona T3 ASF mid-air & Tempest produces Omen T3 Battleship at sea!
        let czar_id = world.spawn_unit(0, UnitKind::Czar, Vec2Fx::from_ints(c - 120, c + 300));
        let tempest_id = world.spawn_unit(0, UnitKind::Tempest, Vec2Fx::from_ints(360, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![czar_id],
                kind: UnitKind::AirSuperiorityFighter,
                count: 1,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![tempest_id],
                kind: UnitKind::Destroyer,
                count: 1,
            },
        });
        for _ in 0..340 {
            world.step();
        }
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::AirSuperiorityFighter),
            "Aeon CZAR Flying Fortress must launch Corona T3 ASF from its airborne factory!"
        );
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::Destroyer),
            "Aeon Tempest T4 Dreadnought must build Exodus T2 Destroyer from its mobile naval factory!"
        );
    }

    #[test]
    fn seraphim_regen_ythotha_storm_ahwassa_yolona_oss_hovatham_work() {
        let mut world = SimWorld::new(9999);
        world.set_team_faction(0, Faction::Seraphim);
        world.set_team_faction(1, Faction::Uef);
        world.mods.nothing_but_time = true;
        let c = MAP_SIZE_M / 2;

        // 1. Asymmetric Seraphim blueprints & passive alien nano-regeneration!
        let uef_striker = UnitKind::Striker.blueprint_for(Faction::Uef);
        let sera_thaam = UnitKind::Striker.blueprint_for(Faction::Seraphim);
        assert_eq!(sera_thaam.name, "Thaam T1 Medium Tank");
        assert!(sera_thaam.max_hp > uef_striker.max_hp);
        assert_eq!(
            sera_thaam.weapon.unwrap().projectile_kind,
            ProjectileKind::SeraphimPlasma
        );
        let thaam_id = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 400, c));
        let t_idx = world.find_index(thaam_id).unwrap();
        world.hp[t_idx] = world.max_hp[t_idx] * Fx::HALF;
        let hp_before = world.hp[t_idx];
        for _ in 0..30 {
            world.step();
        }
        assert!(
            world.hp[world.find_index(thaam_id).unwrap()] > hp_before,
            "Seraphim units must passively regenerate HP via alien nano-regen!"
        );

        // 2. Ythotha death unleashes a roaming Ythotha Energy Storm that zaps nearby enemies with LightningStorm!
        let yth_id = world.spawn_unit(0, UnitKind::Ythotha, Vec2Fx::from_ints(c, c));
        let victim = world.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 120, c));
        let yth_idx = world.find_index(yth_id).unwrap();
        world.hp[yth_idx] = Fx::ZERO;
        world.step();
        let storm_idx = world
            .kinds
            .iter()
            .position(|&k| k == UnitKind::YthothaStorm)
            .expect("Destroying a completed Seraphim Ythotha must spawn a Ythotha Energy Storm!");
        let storm_id = world.ids[storm_idx];
        let v_hp0 = world.hp[world.find_index(victim).unwrap()];
        let mut saw_lightning = false;
        for _ in 0..40 {
            world.step();
            if let Some(si) = world.find_index(storm_id) {
                if matches!(world.active_beam[si], Some((_, BeamKind::LightningStorm))) {
                    saw_lightning = true;
                }
            }
        }
        assert!(
            saw_lightning,
            "Ythotha Energy Storm must fire BeamKind::LightningStorm at nearby enemies!"
        );
        let v_hp1 = world
            .find_index(victim)
            .map(|i| world.hp[i])
            .unwrap_or(Fx::ZERO);
        assert!(v_hp1 < v_hp0, "Ythotha Energy Storm must damage nearby enemy structures!");

        // 3. Yolona Oss Experimental Super-Nuke Launcher fires via LaunchNuke & vaporizes distant enemy HQ!
        let yo_id = world.spawn_unit(0, UnitKind::YolonaOss, Vec2Fx::from_ints(c - 1500, c));
        let yo_idx = world.find_index(yo_id).unwrap();
        world.nuke_stock[yo_idx] = 1;
        let far_hq = world.spawn_unit(1, UnitKind::T3LandFactory, Vec2Fx::from_ints(c + 1500, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::LaunchNuke {
                silos: vec![yo_id],
                target: Vec2Fx::from_ints(c + 1500, c),
            },
        });

        // 4. Hovatham T4 Fortress has 26,000 HP shield & builds Othuum (Titan) from its mobile factory!
        let hov_id = world.spawn_unit(0, UnitKind::Hovatham, Vec2Fx::from_ints(c - 200, c + 300));
        assert_eq!(
            world.shield_max_hp[world.find_index(hov_id).unwrap()],
            Fx::from_int(26000)
        );
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![hov_id],
                kind: UnitKind::Titan,
                count: 1,
            },
        });
        // 5. Ahwassa T4 Experimental Bomber drops its 11,000-dmg mini-nuke bomb!
        let _ahw = world.spawn_unit(0, UnitKind::Ahwassa, Vec2Fx::from_ints(c, c - 260));
        let bomb_tgt = world.spawn_unit(1, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 160, c - 260));
        let _omni = world.spawn_unit(0, UnitKind::OmniSensor, Vec2Fx::from_ints(c, c - 260));
        world.rebuild_intel();
        for _ in 0..200 {
            world.step();
        }
        assert!(
            world.find_index(far_hq).is_none(),
            "Yolona Oss Experimental Super-Nuke must obliterate distant enemy T3 Land HQ!"
        );
        assert!(
            world.kinds.iter().any(|&k| k == UnitKind::Titan),
            "Hovatham T4 Fortress must build Othuum (Titan) from its onboard factory!"
        );
        assert!(
            world.find_index(bomb_tgt).is_none(),
            "Ahwassa T4 Experimental Bomber's 11,000-dmg Quantum Bomb must obliterate enemy structure!"
        );
    }

    #[test]
    fn replay_save_load_preserves_full_config_stats_and_checksum() {
        use crate::ai::{AiDifficulty, SkirmishAi};
        use crate::replay::ReplayLog;

        let seed = 4242;
        let factions = [
            Faction::Uef,
            Faction::Cybran,
            Faction::Aeon,
            Faction::Seraphim,
            Faction::Uef,
            Faction::Cybran,
            Faction::Aeon,
            Faction::Seraphim,
        ];
        let mods = GameMods {
            resource_mult: ResourceMod::Resources2x,
            nothing_but_time: false,
            build_power_2x: true,
        };
        let mut replay = ReplayLog::with_config(
            seed,
            MapPreset::HighlandGap,
            GameMode::FreeForAll4P,
            factions,
            1000,
            mods,
            Some(AiDifficulty::Normal),
            true,
        );
        let mut live = replay.build_initial_world();
        let mut ais: Vec<SkirmishAi> = (0..4)
            .map(|slot| SkirmishAi::new(slot as TeamId, AiDifficulty::Normal))
            .collect();

        for tick in 0..180u64 {
            for ai in &mut ais {
                for cmd in ai.think(&live) {
                    replay.record(tick, cmd.clone());
                    live.enqueue_command(cmd);
                }
            }
            live.step();
        }
        replay.final_tick = live.tick;

        // JSON serialize + deserialize round-trip (as used by Save QuickSave / Watch Replay)
        let json = replay.to_json_pretty().expect("serialize replay");
        let loaded_log = ReplayLog::from_json(&json).expect("deserialize replay");
        let loaded_world = loaded_log.replay_skirmish();

        assert_eq!(loaded_world.tick, live.tick);
        assert_eq!(loaded_world.terrain.preset, MapPreset::HighlandGap);
        assert_eq!(loaded_world.game_mode, GameMode::FreeForAll4P);
        assert_eq!(loaded_world.factions, factions);
        assert_eq!(loaded_world.unit_cap, 1000);
        assert_eq!(loaded_world.mods, mods);
        assert_eq!(
            loaded_world.state_checksum(),
            live.state_checksum(),
            "Loaded save/replay world must match live simulation bit-for-bit!"
        );
        assert!(
            loaded_world.stats[0].mass_produced > Fx::ZERO
                && loaded_world.stats[0].energy_produced > Fx::ZERO,
            "PlayerStats must track cumulative mass and energy production!"
        );
        assert_eq!(loaded_world.stats[0].structures_built, live.stats[0].structures_built);
        assert_eq!(loaded_world.stats[0].units_built, live.stats[0].units_built);
        assert!(
            loaded_world.timeline.len() >= 2,
            "Timeline samples must be deterministically reconstructed on load!"
        );
        assert_eq!(loaded_world.timeline.len(), live.timeline.len());
        assert_eq!(loaded_world.player_score(0), live.player_score(0));
    }

    #[test]
    fn tactical_alerts_emit_for_nuke_smd_acu_and_experimental() {
        let mut world = SimWorld::new(909);
        world.spawn_skirmish_start();
        let c = MAP_SIZE_M / 2;

        // 1. Nuke launch + SMD interception emit NukeLaunch and NukeIntercepted alerts
        let silo = world.spawn_unit(0, UnitKind::NukeSilo, Vec2Fx::from_ints(c - 1200, c));
        let s_idx = world.find_index(silo).unwrap();
        world.nuke_stock[s_idx] = 1;
        let smd = world.spawn_unit(1, UnitKind::AntiNuke, Vec2Fx::from_ints(c + 1200, c));
        let smd_idx = world.find_index(smd).unwrap();
        world.nuke_stock[smd_idx] = 2;

        // 2. Enemy heavy bot shooting player 0's ACU emits AcuUnderAttack alert
        let acu0_pos = world.pos[0];
        let _raider = world.spawn_unit(1, UnitKind::Percival, acu0_pos - Vec2Fx::from_ints(90, 0));

        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::LaunchNuke {
                silos: vec![silo],
                target: Vec2Fx::from_ints(c + 1200, c),
            },
        });

        let mut saw_nuke_launch = false;
        let mut saw_nuke_intercept = false;
        let mut saw_acu_attack = false;
        let mut buf = Vec::new();
        for _ in 0..160 {
            world.step();
            world.drain_tactical_alerts(&mut buf);
            for al in buf.drain(..) {
                match al.kind {
                    TacticalAlertKind::NukeLaunch => saw_nuke_launch = true,
                    TacticalAlertKind::NukeIntercepted => saw_nuke_intercept = true,
                    TacticalAlertKind::AcuUnderAttack if al.team == 0 => saw_acu_attack = true,
                    _ => {}
                }
            }
        }
        assert!(saw_nuke_launch, "Expected NukeLaunch tactical alert!");
        assert!(saw_nuke_intercept, "Expected NukeIntercepted tactical alert!");
        assert!(saw_acu_attack, "Expected AcuUnderAttack tactical alert for Player 0!");
    }

    #[test]
    fn survival_wave_defense_spawns_waves_marches_and_declares_victory_when_cleared() {
        let mut world = SimWorld::new(777);
        world.set_factions([
            Faction::Uef,
            Faction::Cybran,
            Faction::Aeon,
            Faction::Seraphim,
            Faction::Uef,
            Faction::Cybran,
            Faction::Aeon,
            Faction::Seraphim,
        ]);
        world.spawn_skirmish_mode(GameMode::Survival);
        assert!(world.survival.active);
        assert_eq!(world.survival.wave, 0);
        assert_eq!(world.unit_count(), 4); // ACU + 3 Engineers

        // Jump right to Wave 1 spawn tick (tick 600)
        world.tick = 599;
        world.step();
        assert_eq!(world.survival.wave, 1, "Wave 1 must spawn at tick 600!");
        let hostiles_w1: usize = world.teams.iter().filter(|&&t| t != 0).count();
        assert!(hostiles_w1 >= 10, "Wave 1 must spawn hostile units, got {}", hostiles_w1);
        let mut alerts = Vec::new();
        world.drain_tactical_alerts(&mut alerts);
        assert!(
            alerts.iter().any(|a| a.kind == TacticalAlertKind::SurvivalWave && a.team == 1),
            "Expected SurvivalWave alert for Wave 1!"
        );

        // Trigger Final Apocalypse Wave 12 and verify multi-faction T4 Experimentals spawn!
        world.survival.wave = SURVIVAL_MAX_WAVES - 1;
        world.survival.next_wave_tick = world.tick + 1;
        world.step();
        assert_eq!(world.survival.wave, SURVIVAL_MAX_WAVES);
        assert!(world.kinds.iter().any(|&k| k == UnitKind::Megalith));
        assert!(world.kinds.iter().any(|&k| k == UnitKind::GalacticColossus));
        assert!(world.kinds.iter().any(|&k| k == UnitKind::Ythotha));
        assert!(world.winner.is_none());

        // Clear all hostile wave units -> Defender wins Survival Victory!
        for i in 0..world.ids.len() {
            if world.teams[i] != 0 {
                world.hp[i] = Fx::ZERO;
            }
        }
        world.step();
        assert_eq!(
            world.winner_alliance,
            Some(0),
            "Clearing Wave 12 hostiles must award Survival Victory to Defender!"
        );
    }

    #[test]
    fn ai_personalities_and_coordinated_multi_silo_nuke_salvo() {
        use crate::ai::{AiDifficulty, AiPersonality, SkirmishAi};

        let mut world = SimWorld::new(555);
        world.spawn_skirmish_start();
        let p0 = world.terrain.spawns[0];
        let p1 = world.terrain.spawns[1];

        // Enemy (team 0) has an SMD covering its base; AI (team 1, Turtle) has Omni vision & 2 Nuke Silos
        let smd = world.spawn_unit(0, UnitKind::AntiNuke, p0 + Vec2Fx::from_ints(50, 0));
        let smd_i = world.find_index(smd).unwrap();
        world.nuke_stock[smd_i] = 1;
        let _omni = world.spawn_unit(1, UnitKind::OmniSensor, p0 + Vec2Fx::from_ints(120, 0));
        let s1 = world.spawn_unit(1, UnitKind::NukeSilo, p1 + Vec2Fx::from_ints(60, 0));
        let s2 = world.spawn_unit(1, UnitKind::NukeSilo, p1 + Vec2Fx::from_ints(140, 0));
        let s1_i = world.find_index(s1).unwrap();
        world.nuke_stock[s1_i] = 1;
        world.rebuild_intel();

        let mut ai = SkirmishAi::with_personality(1, AiDifficulty::Hard, AiPersonality::Turtle);
        // Tick 480 (multiple of 8, >= 450 cooldown): only 1 of 2 silos loaded vs spotted SMD -> MUST HOLD FIRE!
        world.tick = 480;
        let cmds_hold = ai.think(&world);
        assert!(
            !cmds_hold
                .iter()
                .any(|c| matches!(c.kind, CommandKind::LaunchNuke { .. })),
            "Turtle AI with 2 silos must hold fire with 1 warhead against spotted SMD!"
        );

        // Arm the 2nd silo -> AI MUST fire BOTH silos simultaneously in a coordinated 2-nuke salvo!
        let s2_i = world.find_index(s2).unwrap();
        world.nuke_stock[s2_i] = 1;
        world.tick = 488;
        let cmds_salvo = ai.think(&world);
        let salvo_count = cmds_salvo.iter().find_map(|c| match &c.kind {
            CommandKind::LaunchNuke { silos, .. } => Some(silos.len()),
            _ => None,
        });
        assert_eq!(
            salvo_count,
            Some(2),
            "AI must launch BOTH loaded silos together in a coordinated 2-silo salvo to break enemy SMD!"
        );
    }

    #[test]
    fn adjacency_bonuses_build_batch_and_air_transport_ferry_work() {
        let mut world = SimWorld::new(777);
        let c = MAP_SIZE_M / 2;

        // 1. Adjacency: T3 PGen + 2 Energy Storages (+25% E output) + T3 MassFab (-25% E drain) + 2 Mass Storages (+25% M output)
        let pgen_pos = Vec2Fx::from_ints(c, c);
        let pgen_id = world.spawn_unit(0, UnitKind::T3PowerGenerator, pgen_pos);
        world.spawn_unit(0, UnitKind::EnergyStorage, Vec2Fx::from_ints(c + 24, c));
        world.spawn_unit(0, UnitKind::EnergyStorage, Vec2Fx::from_ints(c - 24, c));
        let fab_id = world.spawn_unit(0, UnitKind::T3MassFabricator, Vec2Fx::from_ints(c, c + 28));
        world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c + 22, c + 28));
        world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c - 22, c + 28));
        world.economies[0].energy_stored = Fx::from_int(5000);
        world.economies[0].energy_efficiency = Fx::ONE;
        world.step();

        let (_, e_out_bonus, _) = world.structure_adjacency_bonus(pgen_id);
        let (m_out_bonus, _, e_disc) = world.structure_adjacency_bonus(fab_id);
        assert_eq!(e_out_bonus, 25, "2 Energy Storages adjacent to T3 PGen must grant +25% energy output");
        assert_eq!(m_out_bonus, 25, "2 Mass Storages adjacent to T3 MassFab must grant +25% mass output");
        assert_eq!(e_disc, 25, "T3 PGen adjacent to T3 MassFab must grant -25% energy upkeep discount");
        assert!(
            world.collect_adjacency_links(0).len() >= 5,
            "Adjacency links must be collected for visual rendering"
        );

        // 2. BuildBatch template: engineer queues 2 T1 PGens + 1 T1 PD in one atomic command!
        let eng_id = world.spawn_unit(0, UnitKind::Engineer, Vec2Fx::from_ints(c + 200, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::BuildBatch {
                builders: vec![eng_id],
                items: vec![
                    (UnitKind::PowerGenerator, Vec2Fx::from_ints(c + 210, c + 10)),
                    (UnitKind::PowerGenerator, Vec2Fx::from_ints(c + 230, c + 10)),
                    (UnitKind::PointDefense, Vec2Fx::from_ints(c + 220, c + 30)),
                ],
                append: false,
            },
        });
        world.step();
        let eng_idx = world.find_index(eng_id).unwrap();
        assert_eq!(
            world.orders[eng_idx].len(),
            3,
            "BuildBatch must atomically queue all 3 template structures on the builder!"
        );

        // 3. Air Transport Auto-Ferry: Courier automatically picks up 2 idle Strikers at pickup,
        //    flies across the map to drop, unloads them, and automatically flies back to pickup!
        let pickup = Vec2Fx::from_ints(c - 400, c);
        let drop = Vec2Fx::from_ints(c - 100, c + 350);
        let tr_id = world.spawn_unit(0, UnitKind::AirTransport, pickup);
        let s1 = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 415, c));
        let s2 = world.spawn_unit(0, UnitKind::Striker, Vec2Fx::from_ints(c - 385, c));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::FerryTransports {
                transports: vec![tr_id],
                pickup,
                drop,
            },
        });
        let mut saw_delivered = false;
        for _ in 0..220 {
            world.step();
            let p1 = world.pos[world.find_index(s1).unwrap()];
            let p2 = world.pos[world.find_index(s2).unwrap()];
            let t1 = world.transported_by[world.find_index(s1).unwrap()];
            let t2 = world.transported_by[world.find_index(s2).unwrap()];
            if t1.is_none()
                && t2.is_none()
                && (p1 - drop).length() < Fx::from_int(60)
                && (p2 - drop).length() < Fx::from_int(60)
            {
                saw_delivered = true;
                break;
            }
        }
        assert!(
            saw_delivered,
            "Auto-Ferry Air Transport must automatically load idle Strikers at pickup and drop them at drop zone!"
        );
        let tr_idx = world.find_index(tr_id).unwrap();
        assert!(
            matches!(
                world.orders[tr_idx].front(),
                Some(UnitOrder::Ferry { delivering: false, .. })
            ),
            "Auto-Ferry order must loop back to pickup after unloading!"
        );
    }

    #[test]
    fn factory_pause_ferry_autofeed_and_reclaim_popups_work() {
        let mut world = SimWorld::new(77);
        let sp = world.terrain.spawns[0];
        let fac_id = world.spawn_unit(0, UnitKind::LandFactory, sp);
        world.economies[0].mass_stored = Fx::from_int(5000);
        world.economies[0].energy_stored = Fx::from_int(25000);

        // 1. Queue a Striker, pause the factory, step 30 ticks -> progress must stay at 0 and queue intact.
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::QueueFactoryUnit {
                factories: vec![fac_id],
                kind: UnitKind::Striker,
                count: 1,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::ToggleFactoryPause {
                factories: vec![fac_id],
            },
        });
        for _ in 0..30 {
            world.step();
        }
        let fi = world.find_index(fac_id).unwrap();
        assert!(world.factory_paused[fi], "Factory should be paused");
        assert_eq!(world.factory_queue[fi].len(), 1, "Paused factory must preserve queue");
        assert_eq!(
            world.factory_progress[fi],
            Fx::ZERO,
            "Paused factory must not advance build progress"
        );

        // 2. Set an active Air Transport Ferry near the factory's rally point, unpause factory ->
        //    freshly built Striker must auto-feed straight to pickup and get airlifted to drop!
        let rally = sp + Vec2Fx::from_ints(75, 0);
        let pickup = sp + Vec2Fx::from_ints(90, 10);
        let drop = sp + Vec2Fx::from_ints(480, 0);
        let tr_id = world.spawn_unit(0, UnitKind::AirTransport, pickup);
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::SetFactoryRally {
                factories: vec![fac_id],
                rally,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 4,
            kind: CommandKind::FerryTransports {
                transports: vec![tr_id],
                pickup,
                drop,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 5,
            kind: CommandKind::ToggleFactoryPause {
                factories: vec![fac_id],
            },
        });

        let mut delivered = false;
        for _ in 0..360 {
            world.step();
            if let Some(si) = world.kinds.iter().position(|&k| k == UnitKind::Striker) {
                if world.transported_by[si].is_none()
                    && (world.pos[si] - drop).length() < Fx::from_int(70)
                {
                    delivered = true;
                    break;
                }
            }
        }
        assert!(
            delivered,
            "Unpaused Land Factory rallied near an Air Ferry pickup must auto-feed new units onto the airlift!"
        );

        // 3. Engineer reclaiming a rock must emit floating ReclaimPopupEvent(s).
        let eng_pos = sp + Vec2Fx::from_ints(-70, 0);
        let rock_pos = eng_pos + Vec2Fx::from_ints(16, 0);
        let eng_id = world.spawn_unit(0, UnitKind::Engineer, eng_pos);
        let pid = world.next_prop_id;
        world.next_prop_id += 1;
        world.props.push(ReclaimProp {
            id: pid,
            kind: PropKind::Rock,
            pos: rock_pos,
            mass_left: Fx::from_int(30),
            energy_left: Fx::ZERO,
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 6,
            kind: CommandKind::ReclaimProp {
                builders: vec![eng_id],
                prop_id: pid,
                append: false,
            },
        });
        let mut popups = Vec::new();
        for _ in 0..80 {
            world.step();
            world.drain_reclaim_popups(&mut popups);
        }
        assert!(
            popups.iter().any(|p| p.team == 0 && p.mass > 0),
            "Engineer reclaiming a rock must emit floating +Mass ReclaimPopupEvent!"
        );
    }

    #[test]
    fn overlapping_shield_sharing_and_sacu_presets_work() {
        let mut world = SimWorld::new(2026);
        let c = DEFAULT_MAP_SIZE_M / 2;
        world.spawn_unit(0, UnitKind::T3PowerGenerator, Vec2Fx::from_ints(c + 260, c - 120));
        for k in 0..8 {
            world.spawn_unit(0, UnitKind::MassStorage, Vec2Fx::from_ints(c + 260 + k * 20, c + 120));
            world.spawn_unit(0, UnitKind::EnergyStorage, Vec2Fx::from_ints(c + 260 + k * 20, c + 150));
        }
        world.economies[0].mass_stored = Fx::from_int(4500);
        world.economies[0].energy_stored = Fx::from_int(80000);

        // 1. Overlapping Shield Sharing: two adjacent allied T2 Shield Generators share incoming shell damage!
        let sh1 = world.spawn_unit(0, UnitKind::ShieldGenerator, Vec2Fx::from_ints(c, c));
        let sh2 = world.spawn_unit(0, UnitKind::ShieldGenerator, Vec2Fx::from_ints(c + 60, c));
        // Spawn hostile T2 Artillery outside the shield domes firing directly at sh1.
        let art = world.spawn_unit(1, UnitKind::T2Artillery, Vec2Fx::from_ints(c - 420, c));
        world.economies[1].energy_stored = Fx::from_int(50000);
        world.spawn_unit(1, UnitKind::T2PowerGenerator, Vec2Fx::from_ints(c - 460, c));
        world.spawn_unit(1, UnitKind::AirScout, Vec2Fx::from_ints(c - 160, c));
        world.enqueue_command(PlayerCommand {
            player_id: 1,
            seq: 1,
            kind: CommandKind::AttackUnit {
                units: vec![art],
                target: sh1,
                append: false,
            },
        });

        let i1 = world.find_index(sh1).unwrap();
        let i2 = world.find_index(sh2).unwrap();
        let init_hp1 = world.shield_hp[i1];
        let init_hp2 = world.shield_hp[i2];
        assert!(init_hp1 > Fx::ZERO && init_hp2 > Fx::ZERO);

        let mut both_shared = false;
        for _ in 0..160 {
            world.step();
            let a1 = world.find_index(sh1).unwrap();
            let a2 = world.find_index(sh2).unwrap();
            if world.shield_hp[a1] < init_hp1 && world.shield_hp[a2] < init_hp2 {
                both_shared = true;
                break;
            }
        }
        let _ = art;
        assert!(
            both_shared,
            "Two overlapping allied Shield Generators must share incoming shield damage!"
        );

        // 2. SACU Specialization Presets: RAS Eco (+12M/+1000E), Combat+Shield (9000 HP shield + 210m gun), RapidEng (80 BP)!
        let s_ras = world.spawn_unit(0, UnitKind::Sacu, Vec2Fx::from_ints(c - 140, c + 120));
        let s_cmb = world.spawn_unit(0, UnitKind::Sacu, Vec2Fx::from_ints(c - 100, c + 120));
        let s_eng = world.spawn_unit(0, UnitKind::Sacu, Vec2Fx::from_ints(c - 60, c + 120));
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 1,
            kind: CommandKind::UpgradeSacu {
                sacus: vec![s_ras],
                preset: SacuPreset::RasEconomy,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 2,
            kind: CommandKind::UpgradeSacu {
                sacus: vec![s_cmb],
                preset: SacuPreset::CombatShield,
            },
        });
        world.enqueue_command(PlayerCommand {
            player_id: 0,
            seq: 3,
            kind: CommandKind::UpgradeSacu {
                sacus: vec![s_eng],
                preset: SacuPreset::RapidEngineer,
            },
        });
        let base_m_inc = world.economies[0].mass_income;
        for _ in 0..450 {
            world.step();
        }
        let r_idx = world.find_index(s_ras).unwrap();
        let c_idx = world.find_index(s_cmb).unwrap();
        let e_idx = world.find_index(s_eng).unwrap();
        assert!(world.unit_has_sacu_preset(r_idx, SacuPreset::RasEconomy));
        assert!(world.unit_has_sacu_preset(c_idx, SacuPreset::CombatShield));
        assert!(world.unit_has_sacu_preset(e_idx, SacuPreset::RapidEngineer));
        assert!(
            world.economies[0].mass_income >= base_m_inc + Fx::from_int(10),
            "RAS Economy SACU must boost team Mass income by +12 M/s!"
        );
        assert!(
            world.shield_max_hp[c_idx] >= Fx::from_int(7000) && world.shield_hp[c_idx] > Fx::ZERO,
            "Combat+Shield SACU must activate its heavy personal Shield Dome!"
        );
        assert_eq!(
            world.unit_build_power(e_idx),
            Fx::from_int(80),
            "Rapid Engineer SACU must double build power to 80 BP!"
        );
    }

    #[test]
    fn render_snapshot_for_team_respects_per_player_fog_pov() {
        let mut world = SimWorld::new(1337);
        world.spawn_unit(0, UnitKind::Acu, Vec2Fx::from_ints(1200, 1200));
        world.spawn_unit(1, UnitKind::Acu, Vec2Fx::from_ints(8800, 8800));
        // Step a few ticks so initial vision grids populate for both Team 0 and Team 1.
        for _ in 0..5 {
            world.step();
        }
        let mut snap0 = Vec::new();
        let mut snap1 = Vec::new();
        world.fill_render_snapshot_for_team(0, &mut snap0);
        world.fill_render_snapshot_for_team(1, &mut snap1);

        let t0_acu_from_t0 = snap0
            .iter()
            .find(|u| u.team == 0 && u.kind == UnitKind::Acu)
            .unwrap();
        let t1_acu_from_t0 = snap0
            .iter()
            .find(|u| u.team == 1 && u.kind == UnitKind::Acu)
            .unwrap();
        assert_eq!(t0_acu_from_t0.intel, IntelState::Visible);
        assert_eq!(
            t1_acu_from_t0.intel,
            IntelState::Hidden,
            "Team 1 ACU across the map must be Hidden from Team 0 POV"
        );

        let t0_acu_from_t1 = snap1
            .iter()
            .find(|u| u.team == 0 && u.kind == UnitKind::Acu)
            .unwrap();
        let t1_acu_from_t1 = snap1
            .iter()
            .find(|u| u.team == 1 && u.kind == UnitKind::Acu)
            .unwrap();
        assert_eq!(t1_acu_from_t1.intel, IntelState::Visible);
        assert_eq!(
            t0_acu_from_t1.intel,
            IntelState::Hidden,
            "Team 0 ACU across the map must be Hidden from Team 1 POV"
        );
    }
}
