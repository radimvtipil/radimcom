use crate::blueprint::{Faction, ProjectileKind, TargetLayer, UnitKind, WeaponBlueprint};
use crate::command::{EntityId, TeamId};
use crate::fixed::{Fx, Vec2Fx};
use crate::rng::SimRng;
use serde::{Deserialize, Serialize};

/// Active 3D ballistic projectile flying through the world.
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct Projectile {
    pub id: u32,
    pub shooter_id: EntityId,
    pub team: TeamId,
    pub kind: ProjectileKind,
    pub target_layer: TargetLayer,
    pub prev_x: Fx,
    pub prev_y: Fx,
    pub prev_z: Fx,
    pub x: Fx,
    pub y: Fx,
    pub z: Fx,
    pub vx: Fx,
    pub vy: Fx,
    pub vz: Fx,
    pub gravity: Fx,
    pub damage: Fx,
    pub splash_radius: Fx,
    pub ttl_ticks: u16,
}

/// Lightweight projectile snapshot for smooth frame-interpolated rendering.
#[derive(Copy, Clone, Debug)]
pub struct RenderProjectile {
    pub id: u32,
    pub kind: ProjectileKind,
    pub team: TeamId,
    pub prev_pos: [f32; 3],
    pub pos: [f32; 3],
}

/// Transient visual explosion emitted by the sim when a projectile or unit detonates.
#[derive(Copy, Clone, Debug)]
pub struct ExplosionEvent {
    pub pos: [f32; 3],
    pub radius: f32,
    pub kind: ProjectileKind,
    pub is_acu_nuke: bool,
}

/// Transient weapon firing event emitted for muzzle flash VFX, recoil kickback, and spatial audio.
#[derive(Copy, Clone, Debug)]
pub struct WeaponFireEvent {
    pub shooter: EntityId,
    pub shooter_kind: UnitKind,
    pub shooter_faction: Faction,
    pub pos: [f32; 3],
    pub kind: ProjectileKind,
}

/// High-priority tactical battlefield alert for flashing minimap pings, HUD banners & audio sirens.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TacticalAlertKind {
    NukeLaunch,
    NukeIntercepted,
    AcuUnderAttack,
    BaseUnderAttack,
    ExperimentalBuilt,
    SurvivalWave,
}

#[derive(Copy, Clone, Debug)]
pub struct TacticalAlertEvent {
    pub kind: TacticalAlertKind,
    pub team: TeamId,
    pub unit_kind: UnitKind,
    pub pos: [f32; 3],
}

/// Transient floating resource callout emitted when engineers reclaim rocks, trees, or wrecks.
#[derive(Copy, Clone, Debug)]
pub struct ReclaimPopupEvent {
    pub team: TeamId,
    pub pos: [f32; 3],
    pub mass: u32,
    pub energy: u32,
}

/// Deterministic 3D ballistic launch solver (supports both flat direct fire and arcing artillery).
pub fn spawn_ballistic_projectile(
    id: u32,
    shooter_id: EntityId,
    team: TeamId,
    wpn: &WeaponBlueprint,
    muzzle_xz: Vec2Fx,
    muzzle_y: Fx,
    target_xz: Vec2Fx,
    target_y: Fx,
    target_vel: Vec2Fx,
    rng: &mut SimRng,
) -> Projectile {
    let mut aim_xz = target_xz;

    // Slight target leading for direct-fire weapons (keeps combat snappy while fast bots can still jink).
    let rough_dist = (target_xz - muzzle_xz).length();
    let est_time = if wpn.projectile_speed > Fx::ZERO {
        (rough_dist / wpn.projectile_speed).max(Fx::from_ratio(1, 10))
    } else {
        Fx::ONE
    };
    if wpn.gravity == Fx::ZERO && target_vel.length_sq_raw() > 0 {
        let lead_frac = if wpn.target_layer == TargetLayer::Air {
            Fx::ONE
        } else {
            Fx::from_ratio(6, 10)
        };
        let lead = est_time * lead_frac;
        aim_xz += target_vel.scale(lead);
    }

    // Deterministic scatter (especially noticeable on Lobo artillery).
    if wpn.inaccuracy > Fx::ZERO {
        let sx = rng.range_fx(-wpn.inaccuracy, wpn.inaccuracy);
        let sz = rng.range_fx(-wpn.inaccuracy, wpn.inaccuracy);
        aim_xz += Vec2Fx::new(sx, sz);
    }

    let delta = aim_xz - muzzle_xz;
    let horiz_dist = delta.length().max(Fx::ONE);
    let dir = delta.normalize_or_zero();
    let flight_time = (horiz_dist / wpn.projectile_speed).max(Fx::from_ratio(1, 10));

    let vx = dir.x * wpn.projectile_speed;
    let vz = dir.z * wpn.projectile_speed;

    // Exact ballistic vertical launch velocity: vy = dy/t + 0.5 * g * t
    let dy = target_y - muzzle_y;
    let vy = (dy / flight_time) + (Fx::HALF * wpn.gravity * flight_time);

    // TTL covers flight time plus a small margin (Strategic ICBMs cross the full 10.24 km map!).
    // Proximity AA Flak/SAM shells fuse right at the predicted intercept altitude instead of flying into space!
    let max_ttl = if wpn.projectile_kind == ProjectileKind::StrategicNuke {
        900
    } else if wpn.projectile_kind == ProjectileKind::Artillery {
        450
    } else {
        220
    };
    let ttl_ticks = if wpn.projectile_kind == ProjectileKind::Flak {
        let exact_ticks = (flight_time * Fx::from_int(10)).floor_int();
        (exact_ticks + 2).clamp(2, max_ttl) as u16
    } else {
        ((flight_time.floor_int() * 10 + 22).clamp(15, max_ttl)) as u16
    };

    Projectile {
        id,
        shooter_id,
        team,
        kind: wpn.projectile_kind,
        target_layer: wpn.target_layer,
        prev_x: muzzle_xz.x,
        prev_y: muzzle_y,
        prev_z: muzzle_xz.z,
        x: muzzle_xz.x,
        y: muzzle_y,
        z: muzzle_xz.z,
        vx,
        vy,
        vz,
        gravity: wpn.gravity,
        damage: wpn.damage,
        splash_radius: wpn.splash_radius,
        ttl_ticks,
    }
}
