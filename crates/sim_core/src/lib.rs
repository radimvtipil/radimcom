pub mod ai;
pub mod blueprint;
pub mod combat;
pub mod command;
pub mod economy;
pub mod fixed;
pub mod intel;
pub mod pathfinding;
pub mod replay;
pub mod rng;
pub mod spatial;
pub mod terrain;
pub mod world;

pub use ai::{AiDifficulty, AiPersonality, SkirmishAi};
pub use blueprint::{
    AcuUpgrade, Faction, ProjectileKind, SacuPreset, TargetLayer, UnitBlueprint, UnitKind,
    WeaponBlueprint,
};
pub use combat::{
    ExplosionEvent, Projectile, ReclaimPopupEvent, RenderProjectile, TacticalAlertEvent,
    TacticalAlertKind, WeaponFireEvent,
};
pub use command::{BeamKind, CommandKind, EntityId, PlayerCommand, PlayerId, TeamId, UnitOrder};
pub use economy::TeamEconomy;
pub use fixed::{Fx, Vec2Fx};
pub use intel::{IntelState, TeamIntel, INTEL_CELL_SIZE_M, INTEL_GRID_SIZE};
pub use pathfinding::FlowFieldCache;
pub use replay::{ReplayEntry, ReplayLog};
pub use terrain::{
    BiomeTheme, DepositKind, MapPreset, NavDomain, PropKind, ReclaimProp, ResourceDeposit,
    TerrainMap, MAP_SIZE_M, TERRAIN_CELLS, TERRAIN_CELL_SIZE_M, WATER_LEVEL_FX, WATER_LEVEL_M_F32,
};
pub use world::{
    adjacency_link_spec, AdjacencyKind, GameMode, GameMods, PlayerStats, RenderUnit, ResourceMod,
    SimWorld, SurvivalState, TimelineSample, DEFAULT_MAP_SIZE_M, MAX_PLAYERS, MAX_TIMELINE_SAMPLES,
    MAX_UNITS_PER_PLAYER, OVERCHARGE_COOLDOWN_TICKS, OVERCHARGE_ENERGY_COST, OVERCHARGE_RANGE_M,
    SIM_HZ, SURVIVAL_MAX_WAVES, TICK_DT, WRECKS_PER_PLAYER_CAP,
};
