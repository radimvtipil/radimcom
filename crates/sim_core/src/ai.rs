use crate::blueprint::{AcuUpgrade, Faction, SacuPreset, UnitKind};
use crate::command::{CommandKind, EntityId, PlayerCommand, TeamId};
use crate::fixed::{Fx, Vec2Fx};
use crate::intel::IntelState;
use crate::terrain::{DepositKind, NavDomain, PropKind, MAP_SIZE_M};
use crate::world::{SimWorld, MAX_PLAYERS};
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiDifficulty {
    Easy,
    Normal,
    Hard,
}

impl AiDifficulty {
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "easy" => Some(Self::Easy),
            "normal" => Some(Self::Normal),
            "hard" => Some(Self::Hard),
            _ => None,
        }
    }

    fn decision_interval_ticks(self) -> u64 {
        match self {
            Self::Easy => 25,   // 2.5 s
            Self::Normal => 12, // 1.2 s
            Self::Hard => 8,    // 0.8 s
        }
    }

    fn max_factories(self) -> usize {
        match self {
            Self::Easy => 2,
            Self::Normal => 4,
            Self::Hard => 6,
        }
    }

    fn max_engineers(self) -> usize {
        match self {
            Self::Easy => 3,
            Self::Normal => 5,
            Self::Hard => 7,
        }
    }

    fn wave_size(self, wave_num: u32) -> usize {
        let base = match self {
            Self::Easy => 6,
            Self::Normal => 8,
            Self::Hard => 10,
        };
        (base + (wave_num as usize * 2)).min(24)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AiPersonality {
    #[default]
    Balanced,
    Rush,
    Turtle,
    AirSupremacy,
    ExpRush,
}

impl AiPersonality {
    pub const ALL: [AiPersonality; 5] = [
        AiPersonality::Balanced,
        AiPersonality::Rush,
        AiPersonality::Turtle,
        AiPersonality::AirSupremacy,
        AiPersonality::ExpRush,
    ];

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "balanced" | "bal" => Some(Self::Balanced),
            "rush" | "aggro" => Some(Self::Rush),
            "turtle" | "defend" | "siege" => Some(Self::Turtle),
            "air" | "airsupremacy" | "air_supremacy" => Some(Self::AirSupremacy),
            "exp" | "exprush" | "exp_rush" | "tech" => Some(Self::ExpRush),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Rush => "Rush",
            Self::Turtle => "Turtle",
            Self::AirSupremacy => "Air",
            Self::ExpRush => "Exp Rush",
        }
    }
}

/// Deterministic Skirmish AI that plays strictly through the public `PlayerCommand` API
/// and only observes enemies visible through its own `TeamIntel` (no map-hack cheating).
#[derive(Clone, Debug)]
pub struct SkirmishAi {
    pub team: TeamId,
    pub difficulty: AiDifficulty,
    pub personality: AiPersonality,
    next_seq: u32,
    wave_counter: u32,
    prod_cycle: usize,
    scout_waypoint_idx: usize,
    last_nuke_tick: u64,
}

impl SkirmishAi {
    pub fn new(team: TeamId, difficulty: AiDifficulty) -> Self {
        Self::with_personality(team, difficulty, AiPersonality::Balanced)
    }

    pub fn with_personality(
        team: TeamId,
        difficulty: AiDifficulty,
        personality: AiPersonality,
    ) -> Self {
        Self {
            team,
            difficulty,
            personality,
            next_seq: 1,
            wave_counter: 0,
            prod_cycle: 0,
            scout_waypoint_idx: 0,
            last_nuke_tick: 0,
        }
    }

    fn make_cmd(&mut self, kind: CommandKind) -> PlayerCommand {
        let seq = self.next_seq;
        self.next_seq += 1;
        PlayerCommand {
            player_id: self.team,
            seq,
            kind,
        }
    }

    /// Inspect `world` and emit zero or more deterministic `PlayerCommand`s for this tick.
    pub fn think(&mut self, world: &SimWorld) -> Vec<PlayerCommand> {
        let my_team = self.team;
        if world.winner.is_some()
            || !world.active_players[my_team as usize]
            || world.eliminated[my_team as usize]
        {
            return Vec::new();
        }
        let interval = self.difficulty.decision_interval_ticks();
        if world.tick == 0 || world.tick % interval != 0 {
            return Vec::new();
        }

        let mut cmds = Vec::new();
        let my_spawn = world.terrain.spawns[my_team as usize];
        let map_center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);

        // Pick closest living hostile player's spawn dynamically (supports 1v1, 2v2, and 4P FFA!).
        let mut enemy_spawns: Vec<Vec2Fx> = Vec::new();
        for p in 0..MAX_PLAYERS {
            if world.active_players[p]
                && !world.eliminated[p]
                && world.are_enemies(my_team, p as TeamId)
            {
                enemy_spawns.push(world.terrain.spawns[p]);
            }
        }
        enemy_spawns.sort_by_key(|s| (*s - my_spawn).length_sq_raw());
        let enemy_spawn = enemy_spawns.first().copied().unwrap_or(map_center);

        let dir_to_mid = (map_center - my_spawn).normalize_or_zero();
        let eco = &world.economies[my_team as usize];
        let my_faction = world.team_faction(my_team);

        // Inventory own units & structures.
        let mut acu: Option<(EntityId, usize)> = None;
        let mut idle_builders: Vec<(EntityId, usize)> = Vec::new();
        let mut completed_factories: Vec<(EntityId, usize)> = Vec::new();
        let mut completed_air_factories: Vec<(EntityId, usize)> = Vec::new();
        let mut completed_naval_factories: Vec<(EntityId, usize)> = Vec::new();
        let mut all_factories_count = 0usize;
        let mut air_factories_count = 0usize;
        let mut naval_factories_count = 0usize;
        let mut t2_land_fac_count = 0usize;
        let mut t2_air_fac_count = 0usize;
        let mut t2_naval_fac_count = 0usize;
        let mut t3_land_fac_count = 0usize;
        let mut t3_air_fac_count = 0usize;
        let mut t3_naval_fac_count = 0usize;
        let mut engineer_count = 0usize;
        let mut t2_engineer_count = 0usize;
        let mut t3_engineer_count = 0usize;
        let mut pgen_count = 0usize;
        let mut t2_pgen_count = 0usize;
        let mut t3_pgen_count = 0usize;
        let mut mex_count = 0usize;
        let mut radar_count = 0usize;
        let mut sonar_count = 0usize;
        let mut pd_count = 0usize;
        let mut t2_pd_count = 0usize;
        let mut t3_pd_count = 0usize;
        let mut shield_count = 0usize;
        let mut t3_shield_count = 0usize;
        let mut omni_count = 0usize;
        let mut nuke_silo_count = 0usize;
        let mut anti_nuke_count = 0usize;
        let mut fatboy_count = 0usize;
        let mut mavor_count = 0usize;
        let mut atlantis_count = 0usize;
        let mut novax_count = 0usize;
        let mut quantum_gate_count = 0usize;
        let mut sacu_count = 0usize;
        let mut t2_fab_count = 0usize;
        let mut t3_fab_count = 0usize;
        let mut tmd_count = 0usize;
        let mut tml_count = 0usize;
        let mut aa_turret_count = 0usize;
        let mut t2_flak_count = 0usize;
        let mut t3_sam_count = 0usize;
        let mut t2_arty_count = 0usize;
        let mut t3_arty_count = 0usize;
        let mut torp_count = 0usize;
        let mut snoop_count = 0usize;
        let mut air_scout_count = 0usize;
        let mut idle_snoops: Vec<EntityId> = Vec::new();
        let mut idle_raiders: Vec<EntityId> = Vec::new();
        let mut idle_combat: Vec<EntityId> = Vec::new();
        let mut idle_bombers: Vec<EntityId> = Vec::new();
        let mut idle_interceptors: Vec<EntityId> = Vec::new();
        let mut idle_ships: Vec<EntityId> = Vec::new();
        let mut under_construction: Vec<(EntityId, Vec2Fx)> = Vec::new();
        let mut upgrading_ids: Vec<EntityId> = Vec::new();
        let mut t1_land_fac_ids: Vec<EntityId> = Vec::new();
        let mut t1_air_fac_ids: Vec<EntityId> = Vec::new();
        let mut t1_naval_fac_ids: Vec<EntityId> = Vec::new();
        let mut t1_mex_ids: Vec<EntityId> = Vec::new();
        let mut t2_land_fac_ids: Vec<EntityId> = Vec::new();
        let mut t2_air_fac_ids: Vec<EntityId> = Vec::new();
        let mut t2_naval_fac_ids: Vec<EntityId> = Vec::new();
        let mut t2_mex_ids: Vec<EntityId> = Vec::new();
        let mut loaded_nuke_silos: Vec<EntityId> = Vec::new();
        let mut fatboy_factories: Vec<(EntityId, usize)> = Vec::new();
        let mut quantum_gates: Vec<(EntityId, usize)> = Vec::new();
        let mut atlantis_carriers: Vec<(EntityId, usize)> = Vec::new();

        for i in 0..world.ids.len() {
            if world.teams[i] != my_team {
                continue;
            }
            let id = world.ids[i];
            let kind = world.kinds[i];
            let complete = world.build_progress[i] >= Fx::ONE;

            if !complete {
                under_construction.push((id, world.pos[i]));
            }
            if world.upgrading_to[i].is_some() || world.acu_upgrading[i].is_some() {
                upgrading_ids.push(id);
            }

            match kind {
                UnitKind::Acu => {
                    acu = Some((id, i));
                    if world.orders[i].is_empty() && world.acu_upgrading[i].is_none() {
                        idle_builders.push((id, i));
                    }
                }
                UnitKind::Engineer => {
                    engineer_count += 1;
                    if world.orders[i].is_empty() {
                        idle_builders.push((id, i));
                    }
                }
                UnitKind::T2Engineer => {
                    t2_engineer_count += 1;
                    if world.orders[i].is_empty() {
                        idle_builders.push((id, i));
                    }
                }
                UnitKind::T3Engineer => {
                    t3_engineer_count += 1;
                    if world.orders[i].is_empty() {
                        idle_builders.push((id, i));
                    }
                }
                UnitKind::Sacu => {
                    sacu_count += 1;
                    if world.orders[i].is_empty() {
                        idle_builders.push((id, i));
                    }
                }
                UnitKind::QuantumGateway => {
                    quantum_gate_count += 1;
                    if complete {
                        quantum_gates.push((id, i));
                    }
                }
                UnitKind::LandFactory => {
                    all_factories_count += 1;
                    if complete {
                        completed_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t1_land_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T2LandFactory => {
                    all_factories_count += 1;
                    t2_land_fac_count += 1;
                    if complete {
                        completed_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t2_land_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T3LandFactory => {
                    all_factories_count += 1;
                    t2_land_fac_count += 1;
                    t3_land_fac_count += 1;
                    if complete {
                        completed_factories.push((id, i));
                    }
                }
                UnitKind::AirFactory => {
                    air_factories_count += 1;
                    if complete {
                        completed_air_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t1_air_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T2AirFactory => {
                    air_factories_count += 1;
                    t2_air_fac_count += 1;
                    if complete {
                        completed_air_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t2_air_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T3AirFactory => {
                    air_factories_count += 1;
                    t2_air_fac_count += 1;
                    t3_air_fac_count += 1;
                    if complete {
                        completed_air_factories.push((id, i));
                    }
                }
                UnitKind::NavalFactory => {
                    naval_factories_count += 1;
                    if complete {
                        completed_naval_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t1_naval_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T2NavalFactory => {
                    naval_factories_count += 1;
                    t2_naval_fac_count += 1;
                    if complete {
                        completed_naval_factories.push((id, i));
                        if world.upgrading_to[i].is_none() {
                            t2_naval_fac_ids.push(id);
                        }
                    }
                }
                UnitKind::T3NavalFactory => {
                    naval_factories_count += 1;
                    t2_naval_fac_count += 1;
                    t3_naval_fac_count += 1;
                    if complete {
                        completed_naval_factories.push((id, i));
                    }
                }
                UnitKind::PowerGenerator => pgen_count += 1,
                UnitKind::T2PowerGenerator => {
                    pgen_count += 10;
                    t2_pgen_count += 1;
                }
                UnitKind::T3PowerGenerator => {
                    pgen_count += 40;
                    t2_pgen_count += 1;
                    t3_pgen_count += 1;
                }
                UnitKind::MassExtractor => {
                    mex_count += 1;
                    if complete && world.upgrading_to[i].is_none() {
                        t1_mex_ids.push(id);
                    }
                }
                UnitKind::T2MassExtractor => {
                    mex_count += 1;
                    if complete && world.upgrading_to[i].is_none() {
                        t2_mex_ids.push(id);
                    }
                }
                UnitKind::T3MassExtractor => mex_count += 1,
                UnitKind::Radar => radar_count += 1,
                UnitKind::OmniSensor => {
                    radar_count += 1;
                    omni_count += 1;
                }
                UnitKind::Sonar => sonar_count += 1,
                UnitKind::PointDefense => pd_count += 1,
                UnitKind::T2PointDefense => {
                    pd_count += 1;
                    t2_pd_count += 1;
                }
                UnitKind::T3PointDefense => {
                    pd_count += 1;
                    t3_pd_count += 1;
                }
                UnitKind::ShieldGenerator => shield_count += 1,
                UnitKind::T3HeavyShield => {
                    shield_count += 1;
                    t3_shield_count += 1;
                }
                UnitKind::TacticalMissileDefense => tmd_count += 1,
                UnitKind::TacticalMissileLauncher => tml_count += 1,
                UnitKind::NukeSilo | UnitKind::YolonaOss => {
                    nuke_silo_count += 1;
                    if world.kinds[i] == UnitKind::YolonaOss {
                        mavor_count += 1;
                    }
                    if complete && world.nuke_stock[i] > 0 {
                        loaded_nuke_silos.push(id);
                    }
                }
                UnitKind::AntiNuke => anti_nuke_count += 1,
                UnitKind::Fatboy | UnitKind::Megalith | UnitKind::Hovatham => {
                    fatboy_count += 1;
                    if complete {
                        fatboy_factories.push((id, i));
                        if world.orders[i].is_empty() {
                            idle_combat.push(id);
                        }
                    }
                }
                UnitKind::Monkeylord | UnitKind::GalacticColossus | UnitKind::Ythotha => {
                    fatboy_count += 1;
                    if complete && world.orders[i].is_empty() {
                        idle_combat.push(id);
                    }
                }
                UnitKind::YthothaStorm => {
                    if world.orders[i].is_empty() {
                        idle_bombers.push(id);
                    }
                }
                UnitKind::Mavor | UnitKind::Scathis | UnitKind::Paragon => mavor_count += 1,
                UnitKind::Atlantis | UnitKind::Tempest => {
                    atlantis_count += 1;
                    if complete {
                        if world.kinds[i] == UnitKind::Atlantis {
                            atlantis_carriers.push((id, i));
                        } else {
                            completed_naval_factories.push((id, i));
                        }
                        if world.orders[i].is_empty() {
                            idle_ships.push(id);
                        }
                    }
                }
                UnitKind::NovaxCenter => novax_count += 1,
                UnitKind::NovaxSatellite | UnitKind::SoulRipper | UnitKind::Czar | UnitKind::Ahwassa => {
                    if matches!(
                        world.kinds[i],
                        UnitKind::SoulRipper | UnitKind::Czar | UnitKind::Ahwassa
                    ) {
                        novax_count += 1;
                    }
                    if complete {
                        if world.kinds[i] == UnitKind::Czar {
                            atlantis_carriers.push((id, i));
                        }
                        if world.orders[i].is_empty() {
                            idle_bombers.push(id);
                        }
                    }
                }
                UnitKind::T2MassFabricator => t2_fab_count += 1,
                UnitKind::T3MassFabricator => t3_fab_count += 1,
                UnitKind::AaTurret => aa_turret_count += 1,
                UnitKind::T2AaFlak => {
                    aa_turret_count += 1;
                    t2_flak_count += 1;
                }
                UnitKind::T3SamLauncher => {
                    aa_turret_count += 1;
                    t3_sam_count += 1;
                }
                UnitKind::T2Artillery => t2_arty_count += 1,
                UnitKind::T3HeavyArtillery => t3_arty_count += 1,
                UnitKind::TorpedoLauncher => torp_count += 1,
                UnitKind::Snoop => {
                    snoop_count += 1;
                    if world.orders[i].is_empty() {
                        idle_snoops.push(id);
                    }
                }
                UnitKind::AirScout | UnitKind::SpyPlane => {
                    air_scout_count += 1;
                    if world.orders[i].is_empty() {
                        idle_snoops.push(id);
                    }
                }
                UnitKind::Interceptor | UnitKind::AirSuperiorityFighter => {
                    if world.orders[i].is_empty() {
                        idle_interceptors.push(id);
                    }
                }
                UnitKind::Bomber
                | UnitKind::Stinger
                | UnitKind::HeavyGunship
                | UnitKind::StrategicBomber => {
                    if world.orders[i].is_empty() {
                        idle_bombers.push(id);
                    }
                }
                UnitKind::MechMarine => {
                    if world.orders[i].is_empty() {
                        idle_raiders.push(id);
                        idle_combat.push(id);
                    }
                }
                UnitKind::Striker
                | UnitKind::Lobo
                | UnitKind::MobileAa
                | UnitKind::Pillar
                | UnitKind::Mongoose
                | UnitKind::T2MobileFlak
                | UnitKind::MobileMissileLauncher
                | UnitKind::MobileShield
                | UnitKind::Titan
                | UnitKind::Percival
                | UnitKind::MobileHeavyArtillery => {
                    if world.orders[i].is_empty() {
                        idle_combat.push(id);
                    }
                }
                UnitKind::Frigate
                | UnitKind::Submarine
                | UnitKind::Destroyer
                | UnitKind::Cruiser
                | UnitKind::Battleship => {
                    if world.orders[i].is_empty() {
                        idle_ships.push(id);
                    }
                }
                _ => {}
            }
        }

        // Gather enemies detected through our own Vision / Radar (no cheating!).
        let mut base_threat: Option<Vec2Fx> = None;
        let mut nearest_threat_sq = u128::MAX;
        let threat_r_sq = (Fx::from_int(720).0 as u128).pow(2);
        let mut spotted_enemy_pos: Option<Vec2Fx> = None;
        let mut spotted_enemy_naval: Option<Vec2Fx> = None;
        let mut strategic_nuke_target: Option<(i32, Vec2Fx)> = None;
        let own_acu_pos = acu.map(|(_, idx)| world.pos[idx]);
        let nuke_safe_base_sq = (Fx::from_int(560).0 as u128).pow(2);
        let nuke_safe_acu_sq = (Fx::from_int(520).0 as u128).pow(2);

        for i in 0..world.ids.len() {
            if world.are_allies(my_team, world.teams[i]) {
                continue;
            }
            if world.classify_unit_for_team(my_team, i) == IntelState::Hidden {
                continue;
            }
            if world.kinds[i].is_naval() && spotted_enemy_naval.is_none() {
                spotted_enemy_naval = Some(world.pos[i]);
            }
            if !world.kinds[i].is_submerged() && spotted_enemy_pos.is_none() {
                spotted_enemy_pos = Some(world.pos[i]);
            }
            // Score high-value strategic targets for ICBM strikes (never waste nukes on lone frontline units or too close to home!).
            let p = world.pos[i];
            let safe_from_home = (p - my_spawn).length_sq_raw() >= nuke_safe_base_sq
                && own_acu_pos.map_or(true, |ap| (p - ap).length_sq_raw() >= nuke_safe_acu_sq);
            if safe_from_home {
                let nuke_val = match world.kinds[i] {
                    UnitKind::Acu
                    | UnitKind::Fatboy
                    | UnitKind::Mavor
                    | UnitKind::Atlantis
                    | UnitKind::NovaxCenter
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
                    | UnitKind::NukeSilo => 100,
                    UnitKind::T3LandFactory
                    | UnitKind::T3AirFactory
                    | UnitKind::T3NavalFactory
                    | UnitKind::QuantumGateway
                    | UnitKind::T3PowerGenerator
                    | UnitKind::T3HeavyArtillery
                    | UnitKind::T3HeavyShield
                    | UnitKind::T3MassFabricator
                    | UnitKind::AntiNuke
                    | UnitKind::T3MassExtractor => 75,
                    UnitKind::T2LandFactory
                    | UnitKind::T2AirFactory
                    | UnitKind::T2NavalFactory
                    | UnitKind::T2PowerGenerator
                    | UnitKind::ShieldGenerator
                    | UnitKind::T2Artillery
                    | UnitKind::T2MassFabricator
                    | UnitKind::TacticalMissileLauncher => 45,
                    _ => 0,
                };
                if nuke_val > 0
                    && strategic_nuke_target.map_or(true, |(best_v, _)| nuke_val > best_v)
                {
                    strategic_nuke_target = Some((nuke_val, p));
                }
            }
            let d_sq = (p - my_spawn).length_sq_raw();
            if d_sq < threat_r_sq && d_sq < nearest_threat_sq {
                nearest_threat_sq = d_sq;
                base_threat = Some(p);
            }
        }

        // 1. ACU Safety Retreat & Defensive Overcharge!
        if let Some((acu_id, acu_idx)) = acu {
            // Fire defensive Overcharge if an enemy enters ACU range and we have spare Energy!
            if self.difficulty != AiDifficulty::Easy
                && world.overcharge_cooldown[acu_idx] == 0
                && eco.energy_stored >= Fx::from_int(crate::world::OVERCHARGE_ENERGY_COST + 700)
            {
                let oc_r_sq = (Fx::from_int(crate::world::OVERCHARGE_RANGE_M - 5).0 as u128).pow(2);
                let mut best_oc: Option<(u128, EntityId, Vec2Fx)> = None;
                for j in 0..world.ids.len() {
                    if world.are_allies(my_team, world.teams[j])
                        || world.hp[j] <= Fx::ZERO
                        || world.kinds[j].is_air()
                        || world.kinds[j].is_submerged()
                    {
                        continue;
                    }
                    let d_sq = (world.pos[j] - world.pos[acu_idx]).length_sq_raw();
                    if d_sq <= oc_r_sq && best_oc.map_or(true, |b| d_sq < b.0) {
                        best_oc = Some((d_sq, world.ids[j], world.pos[j]));
                    }
                }
                if let Some((_, tgt_id, tgt_pos)) = best_oc {
                    cmds.push(self.make_cmd(CommandKind::Overcharge {
                        acu: acu_id,
                        target_pos: tgt_pos,
                        target_entity: Some(tgt_id),
                    }));
                }
            }

            let hp_ratio = world.hp[acu_idx] / world.max_hp[acu_idx].max(Fx::ONE);
            if hp_ratio < Fx::from_ratio(55, 100) {
                let retreat = Vec2Fx::new(
                    my_spawn.x - dir_to_mid.x * Fx::from_int(140),
                    my_spawn.z,
                );
                if (world.pos[acu_idx] - retreat).length() > Fx::from_int(40) {
                    cmds.push(self.make_cmd(CommandKind::MoveUnits {
                        units: vec![acu_id],
                        destination: retreat,
                        append: false,
                    }));
                    idle_builders.retain(|&(id, _)| id != acu_id);
                }
            }
        }

        // 1b. T2/T3 Tech Progression (In-place Factory, Mex, and ACU Enhancements!).
        let free_eco = world.mods.nothing_but_time;
        let rich_eco = free_eco || world.mods.resource_mult != crate::world::ResourceMod::Standard1x;
        let any_upgrading = !upgrading_ids.is_empty();
        // Upgrade ACU with Personal Shield & Heavy Plasma Cannon once T2 Power is online (or Free Eco) and base is calm!
        if self.difficulty != AiDifficulty::Easy
            && base_threat.is_none()
            && (t2_pgen_count >= 1 || free_eco)
        {
            if let Some((acu_id, acu_idx)) = acu {
                if world.acu_upgrading[acu_idx].is_none()
                    && (free_eco
                        || (eco.mass_stored >= Fx::from_int(320)
                            && eco.energy_income >= Fx::from_int(420)))
                {
                    let next_acu_up = if !world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::PersonalShield)
                    {
                        Some(AcuUpgrade::PersonalShield)
                    } else if !world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::HeavyGun) {
                        Some(AcuUpgrade::HeavyGun)
                    } else if !world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::T2Engineering) {
                        Some(AcuUpgrade::T2Engineering)
                    } else if (t3_pgen_count >= 1 || free_eco)
                        && !world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::T3Engineering)
                    {
                        Some(AcuUpgrade::T3Engineering)
                    } else if !world.unit_has_acu_upgrade(acu_idx, AcuUpgrade::TacticalMissile) {
                        Some(AcuUpgrade::TacticalMissile)
                    } else {
                        None
                    };
                    if let Some(up) = next_acu_up {
                        cmds.push(self.make_cmd(CommandKind::UpgradeAcu {
                            acu: acu_id,
                            upgrade: up,
                        }));
                        idle_builders.retain(|&(id, _)| id != acu_id);
                    }
                }
            }
        }

        // Specialize idle late-game SACUs with SupCom Presets (RAS Eco / Combat+Shield / Rapid Engineer)!
        if self.difficulty != AiDifficulty::Easy
            && (free_eco || (eco.mass_stored >= Fx::from_int(750) && eco.energy_income >= Fx::from_int(1400)))
        {
            let mut sacus_to_upgrade: Vec<EntityId> = Vec::new();
            for &(bid, bidx) in &idle_builders {
                if world.kinds[bidx] == UnitKind::Sacu
                    && world.sacu_upgrading[bidx].is_none()
                    && world.unit_sacu_preset(bidx).is_none()
                {
                    sacus_to_upgrade.push(bid);
                    if sacus_to_upgrade.len() >= 2 {
                        break;
                    }
                }
            }
            if !sacus_to_upgrade.is_empty() {
                let preset = match self.personality {
                    AiPersonality::ExpRush => SacuPreset::RapidEngineer,
                    AiPersonality::Turtle | AiPersonality::AirSupremacy => SacuPreset::RasEconomy,
                    AiPersonality::Rush => SacuPreset::CombatShield,
                    AiPersonality::Balanced => {
                        if eco.mass_income < Fx::from_int(65) {
                            SacuPreset::RasEconomy
                        } else {
                            SacuPreset::CombatShield
                        }
                    }
                };
                cmds.push(self.make_cmd(CommandKind::UpgradeSacu {
                    sacus: sacus_to_upgrade.clone(),
                    preset,
                }));
                idle_builders.retain(|&(id, _)| !sacus_to_upgrade.contains(&id));
            }
        }
        let base_mex_for_t2: usize = if free_eco {
            0
        } else if world.mods.resource_mult == crate::world::ResourceMod::Resources10x {
            2
        } else {
            match self.difficulty {
                AiDifficulty::Easy => 6,
                AiDifficulty::Normal => 5,
                AiDifficulty::Hard => 4,
            }
        };
        let min_mex_for_t2 = match self.personality {
            AiPersonality::ExpRush => base_mex_for_t2.saturating_sub(2).max(if free_eco { 0 } else { 2 }),
            AiPersonality::Rush => base_mex_for_t2 + 1,
            _ => base_mex_for_t2,
        };
        let t3_mass_req = match self.personality {
            AiPersonality::ExpRush => Fx::from_int(18),
            AiPersonality::Turtle => Fx::from_int(22),
            _ => Fx::from_int(26),
        };
        if !any_upgrading && eco.energy_efficiency >= Fx::from_ratio(85, 100) {
            // Air Supremacy doctrine prioritizes upgrading Air Factory to T2/T3 first!
            if self.personality == AiPersonality::AirSupremacy
                && t2_air_fac_count == 0
                && !t1_air_fac_ids.is_empty()
                && mex_count >= min_mex_for_t2.saturating_sub(1)
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(10)
                        && eco.energy_income >= Fx::from_int(120)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t1_air_fac_ids[0]],
                }));
            } else if self.personality == AiPersonality::AirSupremacy
                && t2_air_fac_count >= 1
                && t3_air_fac_count == 0
                && !t2_air_fac_ids.is_empty()
                && (t2_pgen_count >= 1 || free_eco)
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(24)
                        && eco.energy_income >= Fx::from_int(420)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t2_air_fac_ids[0]],
                }));
            } else if t2_land_fac_count == 0
                && !t1_land_fac_ids.is_empty()
                && mex_count >= min_mex_for_t2
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(10)
                        && eco.energy_income >= Fx::from_int(110)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t1_land_fac_ids[0]],
                }));
            } else if t2_land_fac_count >= 1
                && t2_air_fac_count == 0
                && !t1_air_fac_ids.is_empty()
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(16)
                        && eco.energy_income >= Fx::from_int(220)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t1_air_fac_ids[0]],
                }));
            } else if t2_land_fac_count >= 1
                && t2_naval_fac_count == 0
                && !t1_naval_fac_ids.is_empty()
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(16)
                        && eco.energy_income >= Fx::from_int(220)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t1_naval_fac_ids[0]],
                }));
            } else if !free_eco
                && t2_land_fac_count >= 1
                && !t1_mex_ids.is_empty()
                && eco.mass_stored >= Fx::from_int(220)
                && eco.energy_income >= Fx::from_int(150)
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t1_mex_ids[0]],
                }));
            } else if t3_land_fac_count == 0
                && !t2_land_fac_ids.is_empty()
                && (t2_pgen_count >= 1 || free_eco)
                && (free_eco
                    || (eco.mass_income >= t3_mass_req
                        && eco.energy_income >= Fx::from_int(400)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t2_land_fac_ids[0]],
                }));
            } else if t3_land_fac_count >= 1
                && t3_air_fac_count == 0
                && !t2_air_fac_ids.is_empty()
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(38)
                        && eco.energy_income >= Fx::from_int(700)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t2_air_fac_ids[0]],
                }));
            } else if t3_land_fac_count >= 1
                && t3_naval_fac_count == 0
                && !t2_naval_fac_ids.is_empty()
                && (free_eco
                    || (eco.mass_income >= Fx::from_int(42)
                        && eco.energy_income >= Fx::from_int(750)))
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t2_naval_fac_ids[0]],
                }));
            } else if !free_eco
                && t3_land_fac_count >= 1
                && !t2_mex_ids.is_empty()
                && eco.mass_stored >= Fx::from_int(450)
                && eco.energy_income >= Fx::from_int(600)
            {
                cmds.push(self.make_cmd(CommandKind::UpgradeStructures {
                    structures: vec![t2_mex_ids[0]],
                }));
            }
        }

        // 1c. Strategic Nuclear Strike & Coordinated Multi-Silo Salvos!
        // If enemy Anti-Nuke (SMD) is spotted covering the target AND we own 2+ silos, hold fire until
        // at least 2 silos are armed and launch ALL simultaneously to overwhelm the 5 s SMD cooldown!
        if !loaded_nuke_silos.is_empty() && world.tick.saturating_sub(self.last_nuke_tick) >= 450 {
            let fallback_spawn = ((enemy_spawn - my_spawn).length_sq_raw() >= nuke_safe_base_sq)
                .then_some(enemy_spawn);
            if let Some(nuke_target) = strategic_nuke_target.map(|(_, pos)| pos).or(fallback_spawn) {
                let smd_cover_sq = (Fx::from_int(700).0 as u128).pow(2);
                let target_has_spotted_smd = (0..world.ids.len()).any(|idx| {
                    world.kinds[idx] == UnitKind::AntiNuke
                        && world.hp[idx] > Fx::ZERO
                        && world.are_enemies(my_team, world.teams[idx])
                        && world.classify_unit_for_team(my_team, idx) != IntelState::Hidden
                        && (world.pos[idx] - nuke_target).length_sq_raw() <= smd_cover_sq
                });
                let wait_for_salvo =
                    target_has_spotted_smd && nuke_silo_count >= 2 && loaded_nuke_silos.len() < 2;
                if !wait_for_salvo {
                    self.last_nuke_tick = world.tick;
                    let salvo_silos = if target_has_spotted_smd && loaded_nuke_silos.len() >= 2 {
                        loaded_nuke_silos.clone()
                    } else {
                        vec![loaded_nuke_silos[0]]
                    };
                    cmds.push(self.make_cmd(CommandKind::LaunchNuke {
                        silos: salvo_silos,
                        target: nuke_target,
                    }));
                }
            }
        }

        // 2. Economy & Base Expansion for Idle Builders (ACU + T1/T2 Engineers).
        let urgent_energy = !free_eco
            && (eco.energy_efficiency < Fx::from_ratio(88, 100)
                || (eco.energy_stored < Fx::from_int(1600)
                    && eco.energy_income < eco.energy_drain + Fx::from_int(20))
                || pgen_count == 0);
        let want_comfort_energy = !free_eco
            && eco.energy_income < eco.energy_drain + Fx::from_int(30)
            && eco.energy_stored < eco.energy_capacity * Fx::from_ratio(75, 100);
        let personality_fac_delta: isize = match self.personality {
            AiPersonality::Rush => 2,
            AiPersonality::AirSupremacy => -1,
            _ => 0,
        };
        let max_fac_target = ((self.difficulty.max_factories() as isize + personality_fac_delta)
            .max(2) as usize)
            + if rich_eco { 2 } else { 0 };
        let want_more_factories = all_factories_count == 0
            || (all_factories_count < max_fac_target
                && (free_eco || eco.mass_income >= Fx::from_int((all_factories_count as i64) * 4 + 3))
                && eco.mass_efficiency >= Fx::from_ratio(80, 100));

        // Track deposits & spots already occupied or ordered by friendly builders.
        let mut claimed_positions: Vec<Vec2Fx> = Vec::new();
        let mut queued_pgens = 0usize;
        let mut queued_mexes = 0usize;
        let mut queued_factories = 0usize;
        let mut queued_radars = 0usize;
        let mut queued_pds = 0usize;
        let mut queued_naval_facs = 0usize;
        let mut queued_sonars = 0usize;
        let mut queued_torps = 0usize;
        let mut queued_shields = 0usize;
        let mut queued_t2_pds = 0usize;
        let mut queued_t3_pds = 0usize;
        let mut queued_tmds = 0usize;
        let mut queued_tmls = 0usize;
        let mut queued_t2_flak = 0usize;
        let mut queued_t3_sams = 0usize;
        let mut queued_t2_arty = 0usize;
        let mut queued_t3_arty = 0usize;
        let mut queued_t2_pgens = 0usize;
        let mut queued_t3_pgens = 0usize;
        let mut queued_t3_shields = 0usize;
        let mut queued_omnis = 0usize;
        let mut queued_nukes = 0usize;
        let mut queued_anti_nukes = 0usize;
        let mut queued_fatboys = 0usize;
        let mut queued_mavors = 0usize;
        let mut queued_atlantis = 0usize;
        let mut queued_novax = 0usize;
        let mut queued_gates = 0usize;
        let mut queued_t2_fabs = 0usize;
        let mut queued_t3_fabs = 0usize;
        let mut upgraded_mex_positions: Vec<Vec2Fx> = Vec::new();
        let mut mass_storage_positions: Vec<Vec2Fx> = Vec::new();
        for i in 0..world.ids.len() {
            if world.teams[i] == my_team {
                if matches!(
                    world.kinds[i],
                    UnitKind::T2MassExtractor | UnitKind::T3MassExtractor
                ) && world.build_progress[i] >= Fx::ONE
                {
                    upgraded_mex_positions.push(world.pos[i]);
                } else if world.kinds[i] == UnitKind::MassStorage {
                    mass_storage_positions.push(world.pos[i]);
                }
            }
            if world.teams[i] == my_team
                && (world.kinds[i].blueprint().is_structure || world.kinds[i].is_experimental())
            {
                claimed_positions.push(world.pos[i]);
            }
            if world.teams[i] == my_team {
                for ord in &world.orders[i] {
                    if let crate::command::UnitOrder::BuildStructure { kind, pos, .. } = *ord {
                        claimed_positions.push(pos);
                        if kind == UnitKind::MassStorage {
                            mass_storage_positions.push(pos);
                        }
                        match kind {
                            UnitKind::PowerGenerator | UnitKind::HydroPlant => queued_pgens += 1,
                            UnitKind::T2PowerGenerator => {
                                queued_pgens += 10;
                                queued_t2_pgens += 1;
                            }
                            UnitKind::T3PowerGenerator => {
                                queued_pgens += 40;
                                queued_t3_pgens += 1;
                            }
                            UnitKind::MassExtractor
                            | UnitKind::T2MassExtractor
                            | UnitKind::T3MassExtractor => queued_mexes += 1,
                            UnitKind::LandFactory
                            | UnitKind::T2LandFactory
                            | UnitKind::T3LandFactory => queued_factories += 1,
                            UnitKind::Radar => queued_radars += 1,
                            UnitKind::OmniSensor => {
                                queued_radars += 1;
                                queued_omnis += 1;
                            }
                            UnitKind::PointDefense => queued_pds += 1,
                            UnitKind::T2PointDefense => {
                                queued_pds += 1;
                                queued_t2_pds += 1;
                            }
                            UnitKind::T3PointDefense => {
                                queued_pds += 1;
                                queued_t3_pds += 1;
                            }
                            UnitKind::ShieldGenerator => queued_shields += 1,
                            UnitKind::T3HeavyShield => {
                                queued_shields += 1;
                                queued_t3_shields += 1;
                            }
                            UnitKind::TacticalMissileDefense => queued_tmds += 1,
                            UnitKind::TacticalMissileLauncher => queued_tmls += 1,
                            UnitKind::T2AaFlak => queued_t2_flak += 1,
                            UnitKind::T3SamLauncher => queued_t3_sams += 1,
                            UnitKind::T2Artillery => queued_t2_arty += 1,
                            UnitKind::T3HeavyArtillery => queued_t3_arty += 1,
                            UnitKind::NukeSilo => queued_nukes += 1,
                            UnitKind::AntiNuke => queued_anti_nukes += 1,
                            UnitKind::Fatboy
                            | UnitKind::Monkeylord
                            | UnitKind::Megalith
                            | UnitKind::GalacticColossus
                            | UnitKind::Ythotha
                            | UnitKind::Hovatham => {
                                queued_fatboys += 1;
                            }
                            UnitKind::Mavor
                            | UnitKind::Scathis
                            | UnitKind::Paragon
                            | UnitKind::YolonaOss => {
                                queued_mavors += 1;
                            }
                            UnitKind::Atlantis | UnitKind::Tempest => queued_atlantis += 1,
                            UnitKind::NovaxCenter
                            | UnitKind::SoulRipper
                            | UnitKind::Czar
                            | UnitKind::Ahwassa => {
                                queued_novax += 1;
                            }
                            UnitKind::QuantumGateway => queued_gates += 1,
                            UnitKind::T2MassFabricator => queued_t2_fabs += 1,
                            UnitKind::T3MassFabricator => queued_t3_fabs += 1,
                            UnitKind::NavalFactory
                            | UnitKind::T2NavalFactory
                            | UnitKind::T3NavalFactory => {
                                queued_naval_facs += 1;
                            }
                            UnitKind::Sonar => queued_sonars += 1,
                            UnitKind::TorpedoLauncher => queued_torps += 1,
                            _ => {}
                        }
                    }
                }
            }
        }

        let mut planned_factories = all_factories_count + queued_factories;
        let mut planned_pgens = pgen_count + queued_pgens;
        let mut planned_mexes = mex_count + queued_mexes;
        let mut planned_radars = radar_count + queued_radars;
        let mut planned_pds = pd_count + queued_pds;
        let mut planned_naval_facs = naval_factories_count + queued_naval_facs;
        let mut planned_sonars = sonar_count + queued_sonars;
        let mut planned_torps = torp_count + queued_torps;
        let mut planned_shields = shield_count + queued_shields;
        let mut planned_t2_pds = t2_pd_count + queued_t2_pds;
        let mut planned_t3_pds = t3_pd_count + queued_t3_pds;
        let mut planned_tmds = tmd_count + queued_tmds;
        let mut planned_tmls = tml_count + queued_tmls;
        let mut planned_t2_flak = t2_flak_count + queued_t2_flak;
        let mut planned_t3_sams = t3_sam_count + queued_t3_sams;
        let mut planned_t2_arty = t2_arty_count + queued_t2_arty;
        let mut planned_t3_arty = t3_arty_count + queued_t3_arty;
        let mut planned_t2_pgens = t2_pgen_count + queued_t2_pgens;
        let mut planned_t3_pgens = t3_pgen_count + queued_t3_pgens;
        let mut planned_t3_shields = t3_shield_count + queued_t3_shields;
        let mut planned_omnis = omni_count + queued_omnis;
        let mut planned_nukes = nuke_silo_count + queued_nukes;
        let mut planned_anti_nukes = anti_nuke_count + queued_anti_nukes;
        let mut planned_fatboys = fatboy_count + queued_fatboys;
        let mut planned_mavors = mavor_count + queued_mavors;
        let mut planned_atlantis = atlantis_count + queued_atlantis;
        let mut planned_novax = novax_count + queued_novax;
        let mut planned_gates = quantum_gate_count + queued_gates;
        let mut planned_t2_fabs = t2_fab_count + queued_t2_fabs;
        let mut planned_t3_fabs = t3_fab_count + queued_t3_fabs;
        let mut ordered_energy_this_tick = false;

        for (b_id, b_idx) in idle_builders {
            let b_pos = world.pos[b_idx];
            let is_acu = world.kinds[b_idx] == UnitKind::Acu;
            let is_t2_eng = world.unit_can_build_t2(b_idx);
            let is_t3_eng = world.unit_can_build_t3(b_idx);

            // T3 Engineer Endgame Infrastructure: T3 PGen, SMD Anti-Nuke, T3 Heavy Shield, Omni, Nuke Silo & T4 Fatboy!
            if is_t3_eng {
                if !free_eco
                    && (planned_t3_pgens == 0 || urgent_energy || want_comfort_energy)
                    && !ordered_energy_this_tick
                    && queued_t3_pgens == 0
                    && eco.mass_stored >= Fx::from_int(320)
                {
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::T3PowerGenerator,
                        my_spawn - dir_to_mid.scale(Fx::from_int(145)),
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_t3_pgens += 1;
                        planned_pgens += 40;
                        ordered_energy_this_tick = true;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3PowerGenerator,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if planned_anti_nukes == 0
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco || eco.mass_stored >= Fx::from_int(380))
                {
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::AntiNuke,
                        my_spawn + dir_to_mid.scale(Fx::from_int(60)),
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_anti_nukes += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::AntiNuke,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                let t3_shield_cap = if self.personality == AiPersonality::Turtle { 4 } else { 2 };
                if planned_t3_shields < t3_shield_cap
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco
                        || (eco.energy_income >= Fx::from_int(1200)
                            && eco.mass_stored >= Fx::from_int(320)))
                {
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(115 + (planned_t3_shields as i64) * 90));
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T3HeavyShield, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t3_shields += 1;
                        planned_shields += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3HeavyShield,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if planned_omnis == 0
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco || eco.energy_income >= Fx::from_int(1400))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn + flank.scale(Fx::from_int(140));
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::OmniSensor, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_omnis += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::OmniSensor,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Turtle & Hard/Rich AIs build 2 Nuke Silos so they can fire coordinated 2-silo salvos through enemy SMDs!
                let desired_nukes = if self.personality == AiPersonality::Turtle
                    || self.difficulty == AiDifficulty::Hard
                    || rich_eco
                {
                    2
                } else {
                    1
                };
                let nuke_wait_for_exp = planned_nukes >= 1
                    && planned_fatboys == 0
                    && self.personality != AiPersonality::Turtle;
                if planned_nukes < desired_nukes
                    && !nuke_wait_for_exp
                    && planned_anti_nukes >= 1
                    && (free_eco
                        || (eco.mass_income >= Fx::from_int(42 + (planned_nukes as i64) * 16)
                            && eco.energy_income >= Fx::from_int(1800)))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(60))
                        + flank.scale(Fx::from_int((planned_nukes as i64) * 90));
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::NukeSilo, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_nukes += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::NukeSilo,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                let t3_pd_cap = match self.personality {
                    AiPersonality::Turtle => 4,
                    AiPersonality::ExpRush => 1,
                    _ => 2,
                };
                if planned_t3_pds < t3_pd_cap
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco || eco.mass_stored >= Fx::from_int(380))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let side = if planned_t3_pds % 2 == 0 {
                        Fx::from_int(85)
                    } else {
                        Fx::from_int(-85)
                    };
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(265)) + flank.scale(side);
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T3PointDefense, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t3_pds += 1;
                        planned_pds += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3PointDefense,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                let t3_sam_cap = if self.personality == AiPersonality::Turtle { 4 } else { 2 };
                if planned_t3_sams < t3_sam_cap
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco || eco.mass_stored >= Fx::from_int(320))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let side = if planned_t3_sams % 2 == 0 {
                        Fx::from_int(120)
                    } else {
                        Fx::from_int(-120)
                    };
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(140)) + flank.scale(side);
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T3SamLauncher, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t3_sams += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3SamLauncher,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                let t3_arty_cap = if self.personality == AiPersonality::Turtle { 2 } else { 1 };
                if planned_t3_arty < t3_arty_cap
                    && planned_anti_nukes >= 1
                    && (free_eco
                        || (eco.mass_income >= Fx::from_int(44)
                            && eco.energy_income >= Fx::from_int(1900)))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(40))
                        + flank.scale(Fx::from_int(110 + (planned_t3_arty as i64) * 70));
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::T3HeavyArtillery,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_t3_arty += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3HeavyArtillery,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if !free_eco
                    && planned_t3_fabs < 3
                    && planned_t3_pgens >= 1
                    && eco.energy_income > eco.energy_drain + Fx::from_int(1750)
                    && eco.mass_stored >= Fx::from_int(420)
                {
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(180));
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::T3MassFabricator,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_t3_fabs += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T3MassFabricator,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Air Supremacy doctrine rushes its signature Air/Orbital Experimental first!
                if self.personality == AiPersonality::AirSupremacy
                    && planned_novax < 2
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco
                        || (eco.mass_income >= Fx::from_int(46)
                            && eco.energy_income >= Fx::from_int(2000)))
                {
                    let air_exp = match my_faction {
                        Faction::Uef => UnitKind::NovaxCenter,
                        Faction::Cybran => UnitKind::SoulRipper,
                        Faction::Aeon => UnitKind::Czar,
                        Faction::Seraphim => UnitKind::Ahwassa,
                    };
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(110))
                        + flank.scale(Fx::from_int(125 + (planned_novax as i64) * 70));
                    if let Some(spot) =
                        find_build_spot(world, air_exp, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_novax += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: air_exp,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                let fatboy_cap = match self.personality {
                    AiPersonality::ExpRush => if rich_eco { 4 } else { 3 },
                    _ => if rich_eco { 2 } else { 1 },
                };
                let exp_mass_req = if self.personality == AiPersonality::ExpRush {
                    Fx::from_int(28)
                } else {
                    Fx::from_int(38)
                };
                if planned_fatboys < fatboy_cap
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco
                        || (eco.mass_income >= exp_mass_req
                            && eco.energy_income >= Fx::from_int(1400)))
                {
                    let exp_kind = match my_faction {
                        Faction::Uef => UnitKind::Fatboy,
                        // Cybran rushes fast Monkeylord Spiderbot first, then 110k HP Megalith Crab!
                        Faction::Cybran => {
                            if planned_fatboys == 0 {
                                UnitKind::Monkeylord
                            } else {
                                UnitKind::Megalith
                            }
                        }
                        // Aeon leads the ground crusade with towering 125k HP Galactic Colossus!
                        Faction::Aeon => UnitKind::GalacticColossus,
                        // Seraphim opens with Ythotha War-Strider, then 26k-shield Hovatham Mobile Factory!
                        Faction::Seraphim => {
                            if planned_fatboys == 0 {
                                UnitKind::Ythotha
                            } else {
                                UnitKind::Hovatham
                            }
                        }
                    };
                    let anchor = my_spawn
                        + dir_to_mid.scale(Fx::from_int(210 + (planned_fatboys as i64) * 70));
                    if let Some(spot) =
                        find_build_spot(world, exp_kind, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_fatboys += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: exp_kind,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if planned_gates == 0
                    && (planned_t3_pgens >= 1 || free_eco)
                    && (free_eco || eco.mass_income >= Fx::from_int(42))
                {
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(155));
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::QuantumGateway,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_gates += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::QuantumGateway,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if planned_mavors == 0
                    && planned_fatboys >= 1
                    && planned_anti_nukes >= 1
                    && (free_eco
                        || (eco.mass_income >= Fx::from_int(72)
                            && eco.energy_income >= Fx::from_int(3200)))
                {
                    let arty_exp = match my_faction {
                        Faction::Uef => UnitKind::Mavor,
                        Faction::Cybran => UnitKind::Scathis,
                        Faction::Aeon => UnitKind::Paragon,
                        Faction::Seraphim => UnitKind::YolonaOss,
                    };
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(95)) - flank.scale(Fx::from_int(120));
                    if let Some(spot) =
                        find_build_spot(world, arty_exp, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_mavors += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: arty_exp,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if planned_novax == 0
                    && planned_fatboys >= 1
                    && planned_anti_nukes >= 1
                    && (free_eco
                        || (eco.mass_income >= Fx::from_int(76)
                            && eco.energy_income >= Fx::from_int(3400)))
                {
                    let air_exp = match my_faction {
                        Faction::Uef => UnitKind::NovaxCenter,
                        Faction::Cybran => UnitKind::SoulRipper,
                        Faction::Aeon => UnitKind::Czar,
                        Faction::Seraphim => UnitKind::Ahwassa,
                    };
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(110)) + flank.scale(Fx::from_int(125));
                    if let Some(spot) =
                        find_build_spot(world, air_exp, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_novax += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: air_exp,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                if matches!(my_faction, Faction::Uef | Faction::Aeon)
                    && planned_atlantis == 0
                    && planned_naval_facs >= 1
                    && (free_eco || eco.mass_income >= Fx::from_int(56))
                {
                    let naval_exp = if my_faction == Faction::Aeon {
                        UnitKind::Tempest
                    } else {
                        UnitKind::Atlantis
                    };
                    if let Some(spot) = find_coastal_water_spot(
                        world,
                        naval_exp,
                        my_spawn,
                        Vec2Fx::new(-dir_to_mid.x, -dir_to_mid.z),
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_atlantis += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: naval_exp,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
            }

            // T2 Engineer High-Value Infrastructure: T2 PGen, Energy Shield Domes, Triad T2 PD & TML!
            if is_t2_eng {
                // First T2 Power Generator transforms energy economy (+500 E/s!).
                if (planned_t2_pgens == 0 || urgent_energy || want_comfort_energy)
                    && !ordered_energy_this_tick
                    && queued_t2_pgens == 0
                    && eco.mass_stored >= Fx::from_int(140)
                {
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::T2PowerGenerator,
                        my_spawn - dir_to_mid.scale(Fx::from_int(110)),
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_t2_pgens += 1;
                        planned_pgens += 10;
                        ordered_energy_this_tick = true;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T2PowerGenerator,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // SD-Pulse T2 Shield Dome over the main base / factory line!
                let desired_shields = if self.difficulty == AiDifficulty::Easy { 1 } else { 2 };
                if planned_shields < desired_shields
                    && eco.energy_income >= Fx::from_int(260)
                    && eco.mass_stored >= Fx::from_int(140)
                {
                    let anchor = if planned_shields == 0 {
                        my_spawn + dir_to_mid.scale(Fx::from_int(90))
                    } else {
                        my_spawn + dir_to_mid.scale(Fx::from_int(195))
                    };
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::ShieldGenerator,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_shields += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::ShieldGenerator,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Triad T2 Heavy Point Defense guarding the base approach!
                if planned_t2_pds < 2 && eco.mass_stored >= Fx::from_int(180) {
                    let z_shift = if planned_t2_pds % 2 == 0 {
                        Fx::from_int(-85)
                    } else {
                        Fx::from_int(85)
                    };
                    let anchor = Vec2Fx::new(
                        my_spawn.x + dir_to_mid.x * Fx::from_int(235),
                        my_spawn.z + z_shift,
                    );
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T2PointDefense, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t2_pds += 1;
                        planned_pds += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T2PointDefense,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Buzzkill T2 Tactical Missile Defense (TMD) defending base against enemy TMLs!
                let desired_tmds = if self.difficulty == AiDifficulty::Easy { 1 } else { 2 };
                if planned_tmds < desired_tmds
                    && planned_shields >= 1
                    && eco.mass_stored >= Fx::from_int(160)
                {
                    let side = if planned_tmds % 2 == 0 {
                        Fx::from_int(75)
                    } else {
                        Fx::from_int(-75)
                    };
                    let anchor = my_spawn
                        + dir_to_mid.scale(Fx::from_int(120))
                        + Vec2Fx::new(-dir_to_mid.z * side, dir_to_mid.x * side);
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::TacticalMissileDefense,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_tmds += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::TacticalMissileDefense,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Air Cleaner T2 Flak AA defending base from T2/T3 air raids!
                if planned_t2_flak < 2
                    && (planned_shields >= 1 || free_eco)
                    && (free_eco || eco.mass_stored >= Fx::from_int(160))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let side = if planned_t2_flak % 2 == 0 {
                        Fx::from_int(95)
                    } else {
                        Fx::from_int(-95)
                    };
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(135)) + flank.scale(side);
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T2AaFlak, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t2_flak += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T2AaFlak,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Klink Hammer T2 Static Artillery shelling forward approaches!
                if planned_t2_arty == 0
                    && (planned_shields >= 1 || free_eco)
                    && (free_eco || eco.mass_stored >= Fx::from_int(260))
                {
                    let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(80)) - flank.scale(Fx::from_int(85));
                    if let Some(spot) =
                        find_build_spot(world, UnitKind::T2Artillery, anchor, &claimed_positions)
                    {
                        claimed_positions.push(spot);
                        planned_t2_arty += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T2Artillery,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // T2 Mass Fabricator when surplus Energy is abundant!
                if !free_eco
                    && planned_t2_fabs < 3
                    && planned_t2_pgens >= 1
                    && eco.energy_income > eco.energy_drain + Fx::from_int(260)
                    && eco.mass_stored >= Fx::from_int(140)
                {
                    let anchor = my_spawn - dir_to_mid.scale(Fx::from_int(150));
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::T2MassFabricator,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_t2_fabs += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::T2MassFabricator,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
                // Aloha T2 Tactical Missile Launcher for long-range bombardment!
                if planned_tmls == 0
                    && planned_shields >= 1
                    && eco.mass_stored >= Fx::from_int(240)
                {
                    let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(45));
                    if let Some(spot) = find_build_spot(
                        world,
                        UnitKind::TacticalMissileLauncher,
                        anchor,
                        &claimed_positions,
                    ) {
                        claimed_positions.push(spot);
                        planned_tmls += 1;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::TacticalMissileLauncher,
                            pos: spot,
                            append: false,
                        }));
                        continue;
                    }
                }
            }

            // Priority A: Build first Land Factory immediately (prefer ACU).
            if planned_factories == 0 {
                if let Some(spot) = find_build_spot(
                    world,
                    UnitKind::LandFactory,
                    my_spawn + dir_to_mid.scale(Fx::from_int(95)),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_factories += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::LandFactory,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority B: Urgent Energy (at most 1 builder per tick so Mex expansion never stalls).
            if urgent_energy && !ordered_energy_this_tick && queued_pgens < 2 {
                if planned_mexes >= 2 {
                    if let Some(hydro_pos) = find_unclaimed_deposit(
                        world,
                        DepositKind::Hydro,
                        my_spawn,
                        Fx::from_int(750),
                        &claimed_positions,
                    ) {
                        claimed_positions.push(hydro_pos);
                        planned_pgens += 3;
                        ordered_energy_this_tick = true;
                        cmds.push(self.make_cmd(CommandKind::BuildStructure {
                            builders: vec![b_id],
                            kind: UnitKind::HydroPlant,
                            pos: hydro_pos,
                            append: false,
                        }));
                        continue;
                    }
                }
                if let Some(spot) = find_build_spot(
                    world,
                    UnitKind::PowerGenerator,
                    my_spawn - dir_to_mid.scale(Fx::from_int(80)),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_pgens += 1;
                    ordered_energy_this_tick = true;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::PowerGenerator,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority C: Expand onto nearest unclaimed Mass Extractors!
            let max_mex_dist = if is_acu {
                Fx::from_int(550)
            } else {
                Fx::from_int(2200)
            };
            if let Some(mex_pos) =
                find_unclaimed_deposit(world, DepositKind::Mass, b_pos, max_mex_dist, &claimed_positions)
            {
                if (mex_pos - my_spawn).length()
                    <= (mex_pos - enemy_spawn).length() + Fx::from_int(400)
                {
                    claimed_positions.push(mex_pos);
                    planned_mexes += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::MassExtractor,
                        pos: mex_pos,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority C2: SupCom Adjacency — ring completed T2/T3 Mexes with 4 Mass Storages (+50% Mass!)
            if !is_acu
                && !free_eco
                && !urgent_energy
                && !upgraded_mex_positions.is_empty()
                && eco.mass_stored >= Fx::from_int(210)
            {
                const RING_OFFS: [(i64, i64); 4] = [(17, 0), (-17, 0), (0, 17), (0, -17)];
                let adj_r = Fx::from_int(30);
                let mut ring_spot: Option<Vec2Fx> = None;
                'mex_ring: for &mpos in &upgraded_mex_positions {
                    if (mpos - b_pos).length() > Fx::from_int(1400) {
                        continue;
                    }
                    let adj_cnt = mass_storage_positions
                        .iter()
                        .filter(|&&sp| (sp - mpos).length() <= adj_r)
                        .count();
                    if adj_cnt >= 4 {
                        continue;
                    }
                    for &(ox, oz) in &RING_OFFS {
                        let cand = Vec2Fx::new(mpos.x + Fx::from_int(ox), mpos.z + Fx::from_int(oz));
                        let (snapped, ok) = world.validate_placement(UnitKind::MassStorage, cand);
                        if !ok {
                            continue;
                        }
                        if claimed_positions
                            .iter()
                            .any(|&cp| (cp - snapped).length() < Fx::from_int(13))
                        {
                            continue;
                        }
                        ring_spot = Some(snapped);
                        break 'mex_ring;
                    }
                }
                if let Some(spot) = ring_spot {
                    claimed_positions.push(spot);
                    mass_storage_positions.push(spot);
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::MassStorage,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority D: Comfort Energy / Hydro once home Mexes are claimed.
            if want_comfort_energy && !ordered_energy_this_tick && queued_pgens < 2 {
                if let Some(hydro_pos) = find_unclaimed_deposit(
                    world,
                    DepositKind::Hydro,
                    my_spawn,
                    Fx::from_int(900),
                    &claimed_positions,
                ) {
                    claimed_positions.push(hydro_pos);
                    planned_pgens += 3;
                    ordered_energy_this_tick = true;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::HydroPlant,
                        pos: hydro_pos,
                        append: false,
                    }));
                    continue;
                }
                if let Some(spot) = find_build_spot(
                    world,
                    UnitKind::PowerGenerator,
                    my_spawn - dir_to_mid.scale(Fx::from_int(80)),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_pgens += 1;
                    ordered_energy_this_tick = true;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::PowerGenerator,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority E: Build T1 Radar on the base flank (kept clear of Land Factory exit lanes!).
            if planned_radars == 0 && planned_factories >= 1 && planned_pgens >= 2 {
                let flank = Vec2Fx::new(-dir_to_mid.z, dir_to_mid.x);
                let radar_anchor =
                    my_spawn + dir_to_mid.scale(Fx::from_int(85)) - flank.scale(Fx::from_int(105));
                if let Some(spot) = find_build_spot(
                    world,
                    UnitKind::Radar,
                    radar_anchor,
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_radars += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::Radar,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority E: Scale Land Factories as mass income grows.
            if want_more_factories && planned_factories < max_fac_target {
                if let Some(spot) = find_build_spot(
                    world,
                    UnitKind::LandFactory,
                    my_spawn + dir_to_mid.scale(Fx::from_int(105)),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_factories += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::LandFactory,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority F: Forward Point Defense turrets guarding the base approach.
            let desired_pds = match (self.personality, base_threat.is_some()) {
                (AiPersonality::Turtle, _) => 4,
                (AiPersonality::Rush, false) => 1,
                (_, true) => 3,
                (_, false) => 2,
            };
            if planned_pds < desired_pds && planned_factories >= 1 && mex_count >= 3 {
                let z_shift = if planned_pds % 2 == 0 {
                    Fx::from_int(-65)
                } else {
                    Fx::from_int(65)
                };
                let anchor = Vec2Fx::new(
                    my_spawn.x + dir_to_mid.x * Fx::from_int(210),
                    my_spawn.z + z_shift,
                );
                if let Some(spot) = find_build_spot(world, UnitKind::PointDefense, anchor, &claimed_positions) {
                    claimed_positions.push(spot);
                    planned_pds += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::PointDefense,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority F2: T1 Air Factory (Air Supremacy builds up to 3 Air Factories right away!).
            let desired_air_facs = if self.personality == AiPersonality::AirSupremacy {
                3
            } else {
                1
            };
            let air_mex_req = if self.personality == AiPersonality::AirSupremacy {
                1
            } else {
                3
            };
            if air_factories_count < desired_air_facs
                && all_factories_count >= 1
                && mex_count >= air_mex_req
                && pgen_count >= 2
                && (free_eco || eco.mass_stored > Fx::from_int(65))
            {
                let anchor = my_spawn
                    + Vec2Fx::new(
                        -dir_to_mid.z * Fx::from_int(140 + (air_factories_count as i64) * 55),
                        dir_to_mid.x * Fx::from_int(140 + (air_factories_count as i64) * 55),
                    );
                if let Some(spot) = find_build_spot(world, UnitKind::AirFactory, anchor, &claimed_positions) {
                    claimed_positions.push(spot);
                    air_factories_count += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::AirFactory,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority F3: T1 Anti-Air Turret defending the base against enemy bombers!
            if aa_turret_count < 2
                && all_factories_count >= 1
                && mex_count >= 4
                && eco.mass_stored > Fx::from_int(80)
            {
                let side = if aa_turret_count % 2 == 0 { Fx::from_int(110) } else { Fx::from_int(-110) };
                let anchor = my_spawn + dir_to_mid.scale(Fx::from_int(150)) + Vec2Fx::new(-dir_to_mid.z * side, dir_to_mid.x * side);
                if let Some(spot) = find_build_spot(world, UnitKind::AaTurret, anchor, &claimed_positions) {
                    claimed_positions.push(spot);
                    aa_turret_count += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::AaTurret,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority F4: Coastal T1 Naval Factory, Sonar & Torpedo Defense along our shoreline!
            if !is_acu
                && planned_naval_facs == 0
                && all_factories_count >= 1
                && mex_count >= 4
                && pgen_count >= 3
                && eco.mass_stored > Fx::from_int(100)
            {
                if let Some(spot) = find_coastal_water_spot(
                    world,
                    UnitKind::NavalFactory,
                    my_spawn,
                    Vec2Fx::new(-dir_to_mid.x, -dir_to_mid.z),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_naval_facs += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::NavalFactory,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }
            if !is_acu
                && planned_naval_facs >= 1
                && planned_sonars == 0
                && eco.mass_stored > Fx::from_int(90)
            {
                if let Some(spot) = find_coastal_water_spot(
                    world,
                    UnitKind::Sonar,
                    my_spawn,
                    Vec2Fx::new(-dir_to_mid.x, -dir_to_mid.z),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_sonars += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::Sonar,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }
            if !is_acu
                && planned_naval_facs >= 1
                && planned_torps == 0
                && eco.mass_stored > Fx::from_int(120)
            {
                if let Some(spot) = find_coastal_water_spot(
                    world,
                    UnitKind::TorpedoLauncher,
                    my_spawn,
                    Vec2Fx::new(-dir_to_mid.x, -dir_to_mid.z),
                    &claimed_positions,
                ) {
                    claimed_positions.push(spot);
                    planned_torps += 1;
                    cmds.push(self.make_cmd(CommandKind::BuildStructure {
                        builders: vec![b_id],
                        kind: UnitKind::TorpedoLauncher,
                        pos: spot,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority G: Reclaim nearby rocks or wrecks when mass storage isn't full.
            if !is_acu && eco.mass_stored < eco.mass_capacity * Fx::from_ratio(7, 10) {
                if let Some(prop_id) = find_nearby_mass_prop(world, b_pos, Fx::from_int(750)) {
                    cmds.push(self.make_cmd(CommandKind::ReclaimProp {
                        builders: vec![b_id],
                        prop_id,
                        append: false,
                    }));
                    continue;
                }
            }

            // Priority H: Assist any under-construction / upgrading structure or active Land Factory!
            if let Some(&up_id) = upgrading_ids.first() {
                cmds.push(self.make_cmd(CommandKind::AssistEntity {
                    builders: vec![b_id],
                    target: up_id,
                    append: false,
                }));
            } else if let Some(&(uc_id, _)) = under_construction.first() {
                cmds.push(self.make_cmd(CommandKind::AssistEntity {
                    builders: vec![b_id],
                    target: uc_id,
                    append: false,
                }));
            } else if let Some(&(fac_id, _)) = completed_factories.first() {
                cmds.push(self.make_cmd(CommandKind::AssistEntity {
                    builders: vec![b_id],
                    target: fac_id,
                    append: false,
                }));
            }
        }

        // 3. Factory Production & Rally Points.
        let staging_point = my_spawn + dir_to_mid.scale(Fx::from_int(320));
        let mut queued_engineers = 0usize;
        let mut queued_t2_engineers = 0usize;
        let mut queued_t3_engineers = 0usize;
        for &(_, f_idx) in &completed_factories {
            for &k in &world.factory_queue[f_idx] {
                if k == UnitKind::Engineer {
                    queued_engineers += 1;
                } else if k == UnitKind::T2Engineer {
                    queued_t2_engineers += 1;
                } else if k == UnitKind::T3Engineer {
                    queued_t3_engineers += 1;
                }
            }
        }

        for &(fac_id, f_idx) in &completed_factories {
            // Point rally out toward staging ground.
            if (world.factory_rally[f_idx] - staging_point).length() > Fx::from_int(80) {
                cmds.push(self.make_cmd(CommandKind::SetFactoryRally {
                    factories: vec![fac_id],
                    rally: staging_point,
                }));
            }

            if world.factory_queue[f_idx].len() < 2 {
                let is_t3_fac = world.kinds[f_idx] == UnitKind::T3LandFactory;
                let is_t2_fac = world.kinds[f_idx] == UnitKind::T2LandFactory;
                let next_unit = if is_t3_fac && t3_engineer_count + queued_t3_engineers < 2 {
                    queued_t3_engineers += 1;
                    UnitKind::T3Engineer
                } else if is_t2_fac && t2_engineer_count + queued_t2_engineers < 2 {
                    queued_t2_engineers += 1;
                    UnitKind::T2Engineer
                } else if !is_t2_fac
                    && !is_t3_fac
                    && engineer_count + queued_engineers < self.difficulty.max_engineers()
                {
                    queued_engineers += 1;
                    UnitKind::Engineer
                } else if is_t3_fac {
                    // Endgame UEF T3 Land army: Titans, Percivals, Demolisher Arty, Parashields & Sky Slammers!
                    const T3_MIX: [UnitKind; 8] = [
                        UnitKind::Titan,
                        UnitKind::Percival,
                        UnitKind::Titan,
                        UnitKind::MobileHeavyArtillery,
                        UnitKind::MobileShield,
                        UnitKind::Percival,
                        UnitKind::Titan,
                        UnitKind::T2MobileFlak,
                    ];
                    let k = T3_MIX[self.prod_cycle % T3_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else if is_t2_fac {
                    // Heavy UEF T2 Land army: Pillars, Mongooses, Flapjack MMLs, Sky Slammers & Parashields!
                    const T2_MIX: [UnitKind; 10] = [
                        UnitKind::Pillar,
                        UnitKind::Mongoose,
                        UnitKind::Pillar,
                        UnitKind::MobileMissileLauncher,
                        UnitKind::MobileShield,
                        UnitKind::Pillar,
                        UnitKind::Mongoose,
                        UnitKind::T2MobileFlak,
                        UnitKind::Pillar,
                        UnitKind::Mongoose,
                    ];
                    let k = T2_MIX[self.prod_cycle % T2_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else if snoop_count < 2 && self.prod_cycle % 5 == 0 {
                    snoop_count += 1;
                    UnitKind::Snoop
                } else {
                    // Balanced UEF T1 army: Strikers, Mech Marines, Lobos, and Archer Mobile AA.
                    const MIX: [UnitKind; 8] = [
                        UnitKind::Striker,
                        UnitKind::MechMarine,
                        UnitKind::Striker,
                        UnitKind::Lobo,
                        UnitKind::Striker,
                        UnitKind::MobileAa,
                        UnitKind::Striker,
                        UnitKind::Lobo,
                    ];
                    let k = MIX[self.prod_cycle % MIX.len()];
                    self.prod_cycle += 1;
                    k
                };
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![fac_id],
                    kind: next_unit,
                    count: 1,
                }));
            }
        }

        // 3b. Air Factory Production (Hummingbird, Conservator, Scorcher & T2 Stinger Gunships!).
        for &(afac_id, af_idx) in &completed_air_factories {
            if (world.factory_rally[af_idx] - staging_point).length() > Fx::from_int(80) {
                cmds.push(self.make_cmd(CommandKind::SetFactoryRally {
                    factories: vec![afac_id],
                    rally: staging_point,
                }));
            }
            if world.factory_queue[af_idx].len() < 2 {
                let is_t3_air = world.kinds[af_idx] == UnitKind::T3AirFactory;
                let is_t2_air = world.kinds[af_idx] == UnitKind::T2AirFactory;
                let next_air = if air_scout_count < 1 {
                    air_scout_count += 1;
                    UnitKind::AirScout
                } else if is_t3_air {
                    const T3_AIR_MIX: [UnitKind; 5] = [
                        UnitKind::StrategicBomber,
                        UnitKind::AirSuperiorityFighter,
                        UnitKind::HeavyGunship,
                        UnitKind::AirSuperiorityFighter,
                        UnitKind::SpyPlane,
                    ];
                    let k = T3_AIR_MIX[self.prod_cycle % T3_AIR_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else if is_t2_air {
                    const T2_AIR_MIX: [UnitKind; 4] = [
                        UnitKind::Stinger,
                        UnitKind::Interceptor,
                        UnitKind::Stinger,
                        UnitKind::Bomber,
                    ];
                    let k = T2_AIR_MIX[self.prod_cycle % T2_AIR_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else {
                    const AIR_MIX: [UnitKind; 4] = [
                        UnitKind::Interceptor,
                        UnitKind::Bomber,
                        UnitKind::Interceptor,
                        UnitKind::Bomber,
                    ];
                    let k = AIR_MIX[self.prod_cycle % AIR_MIX.len()];
                    self.prod_cycle += 1;
                    k
                };
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![afac_id],
                    kind: next_air,
                    count: 1,
                }));
            }
        }

        // 3c. Naval Factory Production (Frigates, Submarines, T2 Destroyers & T3 Summit Battleships!).
        for &(nfac_id, nf_idx) in &completed_naval_factories {
            if world.factory_queue[nf_idx].len() < 2 {
                let is_t3_naval = world.kinds[nf_idx] == UnitKind::T3NavalFactory;
                let is_t2_naval = world.kinds[nf_idx] == UnitKind::T2NavalFactory;
                let next_ship = if is_t3_naval {
                    const T3_NAVAL_MIX: [UnitKind; 4] = [
                        UnitKind::Battleship,
                        UnitKind::Cruiser,
                        UnitKind::Destroyer,
                        UnitKind::Submarine,
                    ];
                    let k = T3_NAVAL_MIX[self.prod_cycle % T3_NAVAL_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else if is_t2_naval {
                    const T2_NAVAL_MIX: [UnitKind; 4] = [
                        UnitKind::Destroyer,
                        UnitKind::Cruiser,
                        UnitKind::Destroyer,
                        UnitKind::Submarine,
                    ];
                    let k = T2_NAVAL_MIX[self.prod_cycle % T2_NAVAL_MIX.len()];
                    self.prod_cycle += 1;
                    k
                } else {
                    const NAVAL_MIX: [UnitKind; 3] = [
                        UnitKind::Frigate,
                        UnitKind::Submarine,
                        UnitKind::Frigate,
                    ];
                    let k = NAVAL_MIX[self.prod_cycle % NAVAL_MIX.len()];
                    self.prod_cycle += 1;
                    k
                };
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![nfac_id],
                    kind: next_ship,
                    count: 1,
                }));
            }
        }

        // 3d. Fatboy Mobile Factory, Quantum Gateway (SACUs) & Atlantis Carrier Air Production!
        for &(fb_id, fb_idx) in &fatboy_factories {
            if world.factory_queue[fb_idx].len() < 2 {
                const FB_MIX: [UnitKind; 3] = [
                    UnitKind::Titan,
                    UnitKind::Pillar,
                    UnitKind::Mongoose,
                ];
                let k = FB_MIX[self.prod_cycle % FB_MIX.len()];
                self.prod_cycle += 1;
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![fb_id],
                    kind: k,
                    count: 1,
                }));
            }
        }
        for &(qg_id, qg_idx) in &quantum_gates {
            if sacu_count < 3 && world.factory_queue[qg_idx].is_empty() {
                sacu_count += 1;
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![qg_id],
                    kind: UnitKind::Sacu,
                    count: 1,
                }));
            }
        }
        for &(at_id, at_idx) in &atlantis_carriers {
            if world.factory_queue[at_idx].is_empty() {
                let k = if self.prod_cycle % 2 == 0 {
                    UnitKind::AirSuperiorityFighter
                } else {
                    UnitKind::HeavyGunship
                };
                self.prod_cycle += 1;
                cmds.push(self.make_cmd(CommandKind::QueueFactoryUnit {
                    factories: vec![at_id],
                    kind: k,
                    count: 1,
                }));
            }
        }

        // 4. Scouting (send idle Snoops across the central arena & living enemy bases).
        if !idle_snoops.is_empty() {
            let mut scout_points = Vec::with_capacity(5);
            scout_points.push(map_center);
            scout_points.extend_from_slice(&enemy_spawns);
            if scout_points.len() < 3 {
                scout_points.push(world.terrain.spawns[2]);
                scout_points.push(world.terrain.spawns[3]);
            }
            for snoop_id in idle_snoops {
                let dest = scout_points[self.scout_waypoint_idx % scout_points.len()];
                self.scout_waypoint_idx += 1;
                cmds.push(self.make_cmd(CommandKind::MoveUnits {
                    units: vec![snoop_id],
                    destination: dest,
                    append: false,
                }));
            }
        }

        // 4b. Air Operations (send Scorcher Bombers on raids & Interceptors for air superiority!).
        if !idle_bombers.is_empty() && (idle_bombers.len() >= 2 || spotted_enemy_pos.is_some()) {
            let bomb_target = spotted_enemy_pos.unwrap_or(enemy_spawn);
            cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                units: idle_bombers,
                destination: bomb_target,
                append: false,
            }));
        }
        if !idle_interceptors.is_empty() {
            let air_patrol = base_threat.unwrap_or(map_center);
            cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                units: idle_interceptors,
                destination: air_patrol,
                append: false,
            }));
        }

        // 4c. Naval Fleet Operations (raid enemy coastline & hunt detected enemy ships/subs!).
        if !idle_ships.is_empty() && (idle_ships.len() >= 2 || spotted_enemy_naval.is_some()) {
            let naval_dest = if let Some(en_ship) = spotted_enemy_naval {
                en_ship
            } else {
                // Aim for the ocean bay right off the enemy's coastal flank!
                let out_dir = (enemy_spawn - map_center).normalize_or_zero();
                let coast_target = enemy_spawn + out_dir.scale(Fx::from_int(1350));
                let raw_c = world.terrain.pos_to_cell(coast_target);
                let nc = world
                    .terrain
                    .nearest_navigable_cell(NavDomain::Naval, raw_c.0, raw_c.1);
                world.terrain.cell_center(nc.0, nc.1)
            };
            cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                units: idle_ships,
                destination: naval_dest,
                append: false,
            }));
        }

        // 5. Base Defense & Coordinated Attack Waves!
        if let Some(threat_pos) = base_threat {
            if !idle_combat.is_empty() {
                cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                    units: idle_combat,
                    destination: threat_pos,
                    append: false,
                }));
            }
        } else {
            let base_wave = self.difficulty.wave_size(self.wave_counter);
            let wave_needed = match self.personality {
                AiPersonality::Rush => (base_wave / 2).max(4),
                AiPersonality::Turtle => (base_wave + 6).min(30),
                AiPersonality::ExpRush => (base_wave + 2).min(26),
                _ => base_wave,
            };
            if idle_combat.len() >= wave_needed {
                let chosen_enemy = if !enemy_spawns.is_empty() {
                    enemy_spawns[(self.wave_counter as usize) % enemy_spawns.len()]
                } else {
                    enemy_spawn
                };
                // Alternate direct center-arena push vs coastal flank push!
                let mid_waypoint = if self.wave_counter % 2 == 0 {
                    map_center
                } else {
                    Vec2Fx::new(
                        (my_spawn.x + chosen_enemy.x) / Fx::from_int(2),
                        (my_spawn.z + chosen_enemy.z) / Fx::from_int(2),
                    )
                };
                let final_target = spotted_enemy_pos.unwrap_or(chosen_enemy);

                self.wave_counter += 1;

                // Queue 2-step Attack-Move: push through the chosen pass, then into enemy base!
                cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                    units: idle_combat.clone(),
                    destination: mid_waypoint,
                    append: false,
                }));
                cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                    units: idle_combat,
                    destination: final_target,
                    append: true,
                }));
            } else if (self.personality == AiPersonality::Rush && idle_raiders.len() >= 2)
                || (idle_raiders.len() >= 4 && self.wave_counter >= 1)
            {
                let raid_target = if !enemy_spawns.is_empty() {
                    enemy_spawns[((self.wave_counter + 1) as usize) % enemy_spawns.len()]
                } else {
                    enemy_spawn
                };
                cmds.push(self.make_cmd(CommandKind::AttackMoveUnits {
                    units: idle_raiders,
                    destination: raid_target,
                    append: false,
                }));
            }
        }

        cmds
    }
}

fn is_position_claimed(pos: Vec2Fx, claimed: &[Vec2Fx], min_sep: Fx) -> bool {
    let min_sq = (min_sep.0 as u128).pow(2);
    claimed
        .iter()
        .any(|&c| (c - pos).length_sq_raw() < min_sq)
}

fn find_unclaimed_deposit(
    world: &SimWorld,
    kind: DepositKind,
    near: Vec2Fx,
    max_dist: Fx,
    claimed: &[Vec2Fx],
) -> Option<Vec2Fx> {
    let max_sq = (max_dist.0 as u128).pow(2);
    let mut best: Option<(u128, Vec2Fx)> = None;
    for dep in &world.terrain.deposits {
        if dep.kind != kind {
            continue;
        }
        if is_position_claimed(dep.pos, claimed, Fx::from_int(18)) {
            continue;
        }
        let d_sq = (dep.pos - near).length_sq_raw();
        if d_sq <= max_sq && best.map_or(true, |b| d_sq < b.0) {
            best = Some((d_sq, dep.pos));
        }
    }
    best.map(|b| b.1)
}

fn find_coastal_water_spot(
    world: &SimWorld,
    kind: UnitKind,
    from_spawn: Vec2Fx,
    seaward_dir: Vec2Fx,
    claimed: &[Vec2Fx],
) -> Option<Vec2Fx> {
    if !world.terrain.has_navigable_water() {
        return None;
    }
    // Probe seaward AND inward/cardinal directions to find the nearest ocean bay on any map geometry!
    let dirs = [
        seaward_dir,
        Vec2Fx::new(-seaward_dir.x, -seaward_dir.z),
        Vec2Fx::new(Fx::ONE, Fx::ZERO),
        Vec2Fx::new(Fx::NEG_ONE, Fx::ZERO),
        Vec2Fx::new(Fx::ZERO, Fx::ONE),
        Vec2Fx::new(Fx::ZERO, Fx::NEG_ONE),
    ];
    let mut best_shore: Option<(u128, Vec2Fx)> = None;
    for dir in dirs {
        for step_idx in 1..=55i64 {
            let probe = from_spawn + dir.scale(Fx::from_int(step_idx * 40));
            if probe.x < Fx::from_int(80)
                || probe.z < Fx::from_int(80)
                || probe.x > Fx::from_int(world.map_width - 80)
                || probe.z > Fx::from_int(world.map_height - 80)
            {
                break;
            }
            if world.terrain.is_pos_water_passable(probe) {
                let d_sq = (probe - from_spawn).length_sq_raw();
                if best_shore.map_or(true, |b| d_sq < b.0) {
                    best_shore = Some((d_sq, probe));
                }
                break;
            }
        }
    }
    let anchor = best_shore?.1;
    find_build_spot(world, kind, anchor, claimed)
}

fn find_build_spot(
    world: &SimWorld,
    kind: UnitKind,
    anchor: Vec2Fx,
    claimed: &[Vec2Fx],
) -> Option<Vec2Fx> {
    let bp = kind.blueprint();
    let step = (bp.radius.floor_int() * 2 + 12).max(20);
    let min_sep = bp.radius * Fx::from_int(2) + Fx::from_int(6);

    // Deterministic spiral search around `anchor`.
    for ring in 0i64..=6 {
        for dz in -ring..=ring {
            for dx in -ring..=ring {
                if ring > 0 && dx.abs() != ring && dz.abs() != ring {
                    continue;
                }
                let raw = Vec2Fx::new(
                    anchor.x + Fx::from_int(dx * step),
                    anchor.z + Fx::from_int(dz * step),
                );
                let (snapped, valid) = world.validate_placement(kind, raw);
                if valid && !is_position_claimed(snapped, claimed, min_sep) {
                    return Some(snapped);
                }
            }
        }
    }
    None
}

fn find_nearby_mass_prop(world: &SimWorld, near: Vec2Fx, max_dist: Fx) -> Option<u32> {
    let max_sq = (max_dist.0 as u128).pow(2);
    let mut best: Option<(u128, u32)> = None;
    for prop in &world.props {
        if prop.mass_left <= Fx::from_int(10) && prop.kind != PropKind::Wreck {
            continue;
        }
        let d_sq = (prop.pos - near).length_sq_raw();
        if d_sq <= max_sq && best.map_or(true, |b| d_sq < b.0) {
            best = Some((d_sq, prop.id));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::ReplayLog;

    #[test]
    fn ai_vs_ai_expands_builds_army_and_replays_bit_identically() {
        let seed = 2026;
        let mut world = SimWorld::new(seed);
        world.spawn_skirmish_start();
        let mut ai0 = SkirmishAi::new(0, AiDifficulty::Normal);
        let mut ai1 = SkirmishAi::new(1, AiDifficulty::Normal);
        let mut replay = ReplayLog::new(seed);

        // Simulate 4 minutes (2,400 ticks @ 10 Hz) of AI vs AI skirmish.
        let ticks = 2_400;
        for _ in 0..ticks {
            let t = world.tick;
            for cmd in ai0.think(&world) {
                replay.record(t, cmd.clone());
                world.enqueue_command(cmd);
            }
            for cmd in ai1.think(&world) {
                replay.record(t, cmd.clone());
                world.enqueue_command(cmd);
            }
            world.step();
        }
        replay.final_tick = world.tick;

        // Verify Team 1 AI built Mexes, PGens, Land Factory, and combat units!
        let ai1_mex = (0..world.ids.len())
            .filter(|&i| {
                world.teams[i] == 1
                    && matches!(
                        world.kinds[i],
                        UnitKind::MassExtractor | UnitKind::T2MassExtractor
                    )
            })
            .count();
        let ai1_fac = (0..world.ids.len())
            .filter(|&i| {
                world.teams[i] == 1
                    && matches!(
                        world.kinds[i],
                        UnitKind::LandFactory | UnitKind::T2LandFactory
                    )
            })
            .count();
        let ai1_combat = (0..world.ids.len())
            .filter(|&i| {
                world.teams[i] == 1
                    && matches!(
                        world.kinds[i],
                        UnitKind::Striker
                            | UnitKind::MechMarine
                            | UnitKind::Lobo
                            | UnitKind::Pillar
                            | UnitKind::Mongoose
                    )
            })
            .count();

        assert!(ai1_mex >= 2, "AI should expand onto Mass Extractors, got {}", ai1_mex);
        assert!(ai1_fac >= 1, "AI should build Land Factories, got {}", ai1_fac);
        assert!(
            ai1_combat >= 4,
            "AI should produce a combined-arms T1 army, got {}",
            ai1_combat
        );

        // Verify deterministic Replay playback produces a bit-exact final checksum!
        let live_checksum = world.state_checksum();
        let replayed = replay.replay_skirmish();
        assert_eq!(
            live_checksum,
            replayed.state_checksum(),
            "Replaying recorded AI vs AI skirmish must match live checksum bit-for-bit!"
        );
    }

    #[test]
    fn four_player_2v2_shares_ally_vision_and_expands_all_four_bases() {
        use crate::world::GameMode;

        let mut world = SimWorld::new(777);
        world.spawn_skirmish_mode(GameMode::Skirmish2v2);

        // In 2v2, Team 0 (NW) and Team 2 (SW) are allies and must immediately share vision!
        assert!(world.are_allies(0, 2));
        assert!(world.are_enemies(0, 1));
        assert!(world.are_enemies(0, 3));
        assert_eq!(
            world.intels[0].classify_pos(world.terrain.spawns[2]),
            IntelState::Visible,
            "Player 0 must see allied Player 2's starting base through shared 2v2 vision!"
        );
        assert_eq!(
            world.intels[0].classify_pos(world.terrain.spawns[1]),
            IntelState::Hidden,
            "Enemy Player 1's base must stay hidden in Fog of War!"
        );

        let mut ais = [
            SkirmishAi::new(0, AiDifficulty::Normal),
            SkirmishAi::new(1, AiDifficulty::Normal),
            SkirmishAi::new(2, AiDifficulty::Normal),
            SkirmishAi::new(3, AiDifficulty::Normal),
        ];
        for _ in 0..900 {
            for ai in &mut ais {
                for cmd in ai.think(&world) {
                    world.enqueue_command(cmd);
                }
            }
            world.step();
        }
        // All 4 corner players should have expanded with structures!
        for team in 0..4u8 {
            let structs = (0..world.ids.len())
                .filter(|&i| world.teams[i] == team && world.kinds[i].blueprint().is_structure)
                .count();
            assert!(
                structs >= 3,
                "4P 2v2 Team {} should have built at least 3 structures, got {}",
                team,
                structs
            );
        }
    }
}
