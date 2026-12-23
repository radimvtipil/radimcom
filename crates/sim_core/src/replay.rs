use crate::ai::{AiDifficulty, AiPersonality};
use crate::blueprint::Faction;
use crate::command::PlayerCommand;
use crate::terrain::{BiomeTheme, MapPreset};
use crate::world::{GameMode, GameMods, SimWorld, MAX_PLAYERS, MAX_UNITS_PER_PLAYER};
use serde::{Deserialize, Serialize};

fn default_unit_cap() -> usize {
    MAX_UNITS_PER_PLAYER
}

fn default_factions() -> [Faction; MAX_PLAYERS] {
    [Faction::Uef; MAX_PLAYERS]
}

fn default_personalities() -> [AiPersonality; MAX_PLAYERS] {
    [AiPersonality::Balanced; MAX_PLAYERS]
}

fn default_map_seed() -> u64 {
    1337
}

/// One timestamped command in a deterministic match replay.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReplayEntry {
    pub tick: u64,
    pub command: PlayerCommand,
}

/// Deterministic match replay & full skirmish savegame: records full match configuration,
/// seed, final tick, and every player + AI command.
///
/// Re-running a `ReplayLog` headlessly both powers deterministic **Save / Load Match**
/// and **In-Client Replay Playback**, and verifies bit-exact determinism.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReplayLog {
    pub seed: u64,
    #[serde(default)]
    pub map_preset: MapPreset,
    #[serde(default = "default_map_seed")]
    pub map_seed: u64,
    #[serde(default)]
    pub biome: BiomeTheme,
    #[serde(default)]
    pub mode: GameMode,
    #[serde(default = "default_factions")]
    pub factions: [Faction; MAX_PLAYERS],
    #[serde(default = "default_unit_cap")]
    pub unit_cap: usize,
    #[serde(default)]
    pub mods: GameMods,
    #[serde(default)]
    pub ai_difficulty: Option<AiDifficulty>,
    #[serde(default = "default_personalities")]
    pub ai_personalities: [AiPersonality; MAX_PLAYERS],
    #[serde(default)]
    pub spectator: bool,
    pub final_tick: u64,
    pub entries: Vec<ReplayEntry>,
}

/// Hard upper bound on in-memory replay commands so multi-hour 8x spectator runs never exhaust RAM.
pub const MAX_REPLAY_ENTRIES: usize = 120_000;

impl ReplayLog {
    pub fn new(seed: u64) -> Self {
        Self::with_config(
            seed,
            MapPreset::QuadIsland,
            GameMode::Skirmish1v1,
            default_factions(),
            MAX_UNITS_PER_PLAYER,
            GameMods::default(),
            Some(AiDifficulty::Normal),
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_config(
        seed: u64,
        map_preset: MapPreset,
        mode: GameMode,
        factions: [Faction; MAX_PLAYERS],
        unit_cap: usize,
        mods: GameMods,
        ai_difficulty: Option<AiDifficulty>,
        spectator: bool,
    ) -> Self {
        Self {
            seed,
            map_preset,
            map_seed: default_map_seed(),
            biome: BiomeTheme::Temperate,
            mode,
            factions,
            unit_cap,
            mods,
            ai_difficulty,
            ai_personalities: default_personalities(),
            spectator,
            final_tick: 0,
            entries: Vec::new(),
        }
    }

    pub fn record(&mut self, tick: u64, command: PlayerCommand) {
        if self.entries.len() < MAX_REPLAY_ENTRIES {
            self.entries.push(ReplayEntry { tick, command });
        }
    }

    /// Construct the exact tick-0 `SimWorld` matching this replay/savegame's configuration.
    pub fn build_initial_world(&self) -> SimWorld {
        let mut world = SimWorld::with_map_seeded(self.map_preset, self.map_seed, self.seed);
        world.unit_cap = self.unit_cap.max(50);
        world.mods = self.mods;
        world.set_factions(self.factions);
        if self.mode == GameMode::BattleShowcase {
            world.game_mode = GameMode::BattleShowcase;
            world.spawn_battle_scenario(200);
        } else {
            if self.mode == GameMode::Survival {
                world.survival.difficulty_pct = match self.ai_difficulty {
                    Some(AiDifficulty::Easy) => 75,
                    Some(AiDifficulty::Hard) => 135,
                    _ => 100,
                };
            }
            world.spawn_skirmish_mode(self.mode);
        }
        world
    }

    /// Re-simulate this replay headlessly from tick 0 to `final_tick`.
    pub fn replay_skirmish(&self) -> SimWorld {
        let mut world = self.build_initial_world();

        let mut cursor = 0usize;
        for tick in 0..self.final_tick {
            while cursor < self.entries.len() && self.entries[cursor].tick <= tick {
                world.enqueue_command(self.entries[cursor].command.clone());
                cursor += 1;
            }
            world.step();
        }
        world
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }
}
