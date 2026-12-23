use crate::blueprint::{AcuUpgrade, SacuPreset, UnitKind};
use crate::fixed::Vec2Fx;
use serde::{Deserialize, Serialize};

pub type PlayerId = u8;
pub type TeamId = u8;
pub type EntityId = u32;

/// Visual engineering beam emitted by ACUs/Engineers during construction, reclaim, or repair.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BeamKind {
    Build,
    Reclaim,
    Repair,
    TmdIntercept,
    SmdIntercept,
    MicrowaveLaser,
    PhasonLaser,
    LightningStorm,
}

/// Individual queued order on a unit (Shift-clicking appends to the queue).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnitOrder {
    Move {
        /// Exact target world coordinate (including formation offset).
        dest: Vec2Fx,
        /// Shared flow-field goal cell `(cx, cz)` for macro navigation around cliffs.
        flow_goal: (usize, usize),
    },
    /// March toward `dest`, engaging enemies in range along the way.
    AttackMove {
        dest: Vec2Fx,
        flow_goal: (usize, usize),
    },
    /// Continuous looping patrol route (combat engages enemies; builders auto-repair/reclaim/assist!).
    Patrol {
        dest: Vec2Fx,
        flow_goal: (usize, usize),
    },
    /// Chase and focus-fire a specific enemy entity until it is destroyed.
    AttackUnit {
        target_entity: EntityId,
    },
    /// Escort & defend a friendly unit/structure (builders also auto-repair & assist it).
    Guard {
        target_entity: EntityId,
    },
    BuildStructure {
        kind: UnitKind,
        pos: Vec2Fx,
        flow_goal: (usize, usize),
        target_entity: Option<EntityId>,
    },
    Assist {
        target_entity: EntityId,
    },
    Reclaim {
        prop_id: u32,
        pos: Vec2Fx,
        flow_goal: (usize, usize),
    },
    /// Land unit approaches an Air Transport to board, OR Air Transport flies to pick up `target_entity`.
    LoadTransport {
        target_entity: EntityId,
    },
    /// Air Transport flies to dry landing zone `dest` and deploys all carried cargo units.
    UnloadTransport {
        dest: Vec2Fx,
    },
    /// Continuous SupCom Air Transport Auto-Ferry loop: picks up idle friendly land units near
    /// `pickup`, flies across water/cliffs to `drop`, unloads them, and repeats automatically!
    Ferry {
        pickup: Vec2Fx,
        drop: Vec2Fx,
        delivering: bool,
        wait_ticks: u16,
    },
    /// ACU Overcharge: walk into range and discharge a devastating Energy-powered splash blast!
    Overcharge {
        target_pos: Vec2Fx,
        target_entity: Option<EntityId>,
    },
}

/// Serialized player/AI command applied deterministically at the start of a simulation tick.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlayerCommand {
    pub player_id: PlayerId,
    pub seq: u32,
    pub kind: CommandKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum CommandKind {
    MoveUnits {
        units: Vec<EntityId>,
        destination: Vec2Fx,
        append: bool,
    },
    /// SupCom click-drag line formation move (spreads units cleanly across `line_start -> line_end`).
    MoveFormation {
        units: Vec<EntityId>,
        line_start: Vec2Fx,
        line_end: Vec2Fx,
        append: bool,
        attack_move: bool,
    },
    AttackMoveUnits {
        units: Vec<EntityId>,
        destination: Vec2Fx,
        append: bool,
    },
    AttackUnit {
        units: Vec<EntityId>,
        target: EntityId,
        append: bool,
    },
    PatrolUnits {
        units: Vec<EntityId>,
        destination: Vec2Fx,
        append: bool,
    },
    GuardUnits {
        units: Vec<EntityId>,
        target: EntityId,
        append: bool,
    },
    /// Load selected land units onto `transport`, or dispatch `transports` to pick up `passengers`.
    LoadTransport {
        transport: EntityId,
        passengers: Vec<EntityId>,
        append: bool,
    },
    /// Fly selected Air Transports to `destination` and unload all carried land units.
    UnloadTransports {
        transports: Vec<EntityId>,
        destination: Vec2Fx,
        append: bool,
    },
    /// Assign selected Air Transports to an endless Auto-Ferry route (`pickup` -> `drop`).
    FerryTransports {
        transports: Vec<EntityId>,
        pickup: Vec2Fx,
        drop: Vec2Fx,
    },
    MoveAllTeam {
        destination: Vec2Fx,
        append: bool,
    },
    StopUnits {
        units: Vec<EntityId>,
    },
    BuildStructure {
        builders: Vec<EntityId>,
        kind: UnitKind,
        pos: Vec2Fx,
        append: bool,
    },
    /// SupCom click-and-drag row building: queues an entire line of structures in one stroke!
    BuildStructureLine {
        builders: Vec<EntityId>,
        kind: UnitKind,
        positions: Vec<Vec2Fx>,
        append: bool,
    },
    /// SupCom one-click Base Build Template: atomically queues a multi-structure cluster!
    BuildBatch {
        builders: Vec<EntityId>,
        items: Vec<(UnitKind, Vec2Fx)>,
        append: bool,
    },
    /// ACU Overcharge ability (`O`): spend stored Energy to fire a high-damage splash blast!
    Overcharge {
        acu: EntityId,
        target_pos: Vec2Fx,
        target_entity: Option<EntityId>,
    },
    AssistEntity {
        builders: Vec<EntityId>,
        target: EntityId,
        append: bool,
    },
    ReclaimProp {
        builders: Vec<EntityId>,
        prop_id: u32,
        append: bool,
    },
    QueueFactoryUnit {
        factories: Vec<EntityId>,
        kind: UnitKind,
        count: u8,
    },
    SetFactoryRally {
        factories: Vec<EntityId>,
        rally: Vec2Fx,
    },
    ToggleFactoryRepeat {
        factories: Vec<EntityId>,
    },
    /// Pause/Resume factory production without losing queue or progress (consumes 0 M/E while paused).
    ToggleFactoryPause {
        factories: Vec<EntityId>,
    },
    /// Upgrade completed T1 structures (Mass Extractor, Land/Air/Naval Factory) in-place to Tier 2!
    UpgradeStructures {
        structures: Vec<EntityId>,
    },
    /// Install a Commander Enhancement on an ACU (Heavy Plasma Cannon, Personal Shield, or T2 Suite).
    UpgradeAcu {
        acu: EntityId,
        upgrade: AcuUpgrade,
    },
    /// Install a specialization preset on one or more T3 SACUs (RAS Eco, Combat+Shield, or Rapid Engineer).
    UpgradeSacu {
        sacus: Vec<EntityId>,
        preset: SacuPreset,
    },
    /// Launch a Strategic Nuclear Missile from loaded T3 Nuke Silos at any map coordinate!
    LaunchNuke {
        silos: Vec<EntityId>,
        target: Vec2Fx,
    },
}
