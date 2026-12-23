use crate::fixed::{Fx, Vec2Fx};
use crate::terrain::{NavDomain, TerrainMap};
use std::collections::HashMap;

const INF_COST: u32 = u32::MAX;
const MAX_CACHED_FIELDS: usize = 192;

#[inline]
fn pack_dir(v: Vec2Fx) -> [i16; 2] {
    // Convert Q48.16 [-1, 1] -> Q2.14 [-16384, 16384] (4x smaller memory & better CPU cache!).
    let x = (v.x.0 >> 2).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
    let z = (v.z.0 >> 2).clamp(i16::MIN as i64, i16::MAX as i64) as i16;
    [x, z]
}

#[inline]
fn unpack_dir(p: [i16; 2]) -> Vec2Fx {
    Vec2Fx::new(Fx((p[0] as i64) << 2), Fx((p[1] as i64) << 2))
}

/// 2D vector flow field for a single destination cell `(goal_x, goal_z)` in a navigation domain.
#[derive(Clone, Debug)]
pub struct FlowField {
    pub domain: NavDomain,
    pub goal: (usize, usize),
    pub width: usize,
    pub height: usize,
    pub dirs: Vec<[i16; 2]>,
    pub last_used_tick: u64,
}

impl FlowField {
    /// Compute an exact, deterministic 8-direction flow field via Dial's O(V+E) bucketed queue.
    pub fn build(terrain: &TerrainMap, raw_goal: (usize, usize), tick: u64) -> Self {
        Self::build_domain(terrain, NavDomain::Land, raw_goal, tick)
    }

    pub fn build_domain(
        terrain: &TerrainMap,
        domain: NavDomain,
        raw_goal: (usize, usize),
        tick: u64,
    ) -> Self {
        let w = terrain.width_cells;
        let h = terrain.height_cells;
        let total = w * h;
        let goal = terrain.nearest_navigable_cell(domain, raw_goal.0, raw_goal.1);

        let mut dist = vec![INF_COST; total];
        let goal_idx = goal.1 * w + goal.0;
        dist[goal_idx] = 0;

        // Ring of 16 buckets (max step weight is 14 < 16) for fast deterministic Dijkstra.
        let mut buckets: [Vec<u32>; 16] = std::array::from_fn(|_| Vec::new());
        buckets[0].push(goal_idx as u32);
        let mut remaining: usize = 1;
        let mut cur_cost: u32 = 0;

        // Deterministic neighbor order: 4 cardinal (cost 10) + 4 diagonal (cost 14).
        const DIRS: [(i32, i32, u32); 8] = [
            (1, 0, 10),
            (-1, 0, 10),
            (0, 1, 10),
            (0, -1, 10),
            (1, 1, 14),
            (1, -1, 14),
            (-1, 1, 14),
            (-1, -1, 14),
        ];

        while remaining > 0 {
            let b = (cur_cost as usize) & 15;
            while let Some(u) = buckets[b].pop() {
                remaining -= 1;
                let u_idx = u as usize;
                if cur_cost > dist[u_idx] {
                    continue;
                }
                let ux = (u_idx % w) as i32;
                let uz = (u_idx / w) as i32;

                for &(dx, dz, step_cost) in &DIRS {
                    let nx = ux + dx;
                    let nz = uz + dz;
                    if nx < 0 || nz < 0 || nx >= w as i32 || nz >= h as i32 {
                        continue;
                    }
                    let n_idx = (nz as usize) * w + (nx as usize);
                    if !terrain.is_cell_navigable(domain, nx as usize, nz as usize) {
                        continue;
                    }
                    // Prevent diagonal corner-cutting across impassable cliffs or shorelines.
                    if dx != 0 && dz != 0 {
                        if !terrain.is_cell_navigable(domain, nx as usize, uz as usize)
                            || !terrain.is_cell_navigable(domain, ux as usize, nz as usize)
                        {
                            continue;
                        }
                    }

                    let next_cost = cur_cost + step_cost;
                    if next_cost < dist[n_idx] {
                        dist[n_idx] = next_cost;
                        buckets[(next_cost as usize) & 15].push(n_idx as u32);
                        remaining += 1;
                    }
                }
            }
            cur_cost += 1;
        }

        // Convert integration field into compact, unit-length fixed-point flow vectors.
        let mut dirs = vec![[0i16; 2]; total];
        for cz in 0..h {
            for cx in 0..w {
                let idx = cz * w + cx;
                if idx == goal_idx
                    || !terrain.is_cell_navigable(domain, cx, cz)
                    || dist[idx] == INF_COST
                {
                    continue;
                }

                // If all 4 cardinal neighbors are passable & reachable, compute smooth gradient.
                let smooth_ok = cx > 0
                    && cx + 1 < w
                    && cz > 0
                    && cz + 1 < h
                    && dist[idx - 1] != INF_COST
                    && dist[idx + 1] != INF_COST
                    && dist[idx - w] != INF_COST
                    && dist[idx + w] != INF_COST;

                if smooth_ok {
                    let gx = dist[idx - 1] as i64 - dist[idx + 1] as i64;
                    let gz = dist[idx - w] as i64 - dist[idx + w] as i64;
                    let grad = Vec2Fx::from_ints(gx, gz);
                    if grad.length_sq_raw() > 0 {
                        dirs[idx] = pack_dir(grad.normalize_or_zero());
                        continue;
                    }
                }

                // Fallback near cliffs/shorelines: steer strictly toward lowest-cost valid neighbor.
                let mut best_cost = dist[idx];
                let mut best_dir = (0i64, 0i64);
                for &(dx, dz, _) in &DIRS {
                    let nx = cx as i32 + dx;
                    let nz = cz as i32 + dz;
                    if nx < 0 || nz < 0 || nx >= w as i32 || nz >= h as i32 {
                        continue;
                    }
                    if dx != 0 && dz != 0 {
                        if !terrain.is_cell_navigable(domain, nx as usize, cz)
                            || !terrain.is_cell_navigable(domain, cx, nz as usize)
                        {
                            continue;
                        }
                    }
                    let n_cost = dist[(nz as usize) * w + (nx as usize)];
                    if n_cost < best_cost {
                        best_cost = n_cost;
                        best_dir = (dx as i64, dz as i64);
                    }
                }
                if best_dir != (0, 0) {
                    dirs[idx] = pack_dir(Vec2Fx::from_ints(best_dir.0, best_dir.1).normalize_or_zero());
                }
            }
        }

        Self {
            domain,
            goal,
            width: w,
            height: h,
            dirs,
            last_used_tick: tick,
        }
    }

    #[inline]
    pub fn sample_cell(&self, cx: usize, cz: usize) -> Vec2Fx {
        unpack_dir(self.dirs[cz * self.width + cx])
    }
}

/// Deterministic LRU cache of computed flow fields across both Land and Naval domains.
///
/// Populated sequentially before the parallel steering phase so workers read it
/// lock-free (`&FlowFieldCache`) with guaranteed determinism across thread counts.
#[derive(Default, Clone, Debug)]
pub struct FlowFieldCache {
    fields: HashMap<(NavDomain, (usize, usize)), FlowField>,
    pub rebuild_count: u64,
}

impl FlowFieldCache {
    pub fn new() -> Self {
        Self {
            fields: HashMap::with_capacity(MAX_CACHED_FIELDS),
            rebuild_count: 0,
        }
    }

    /// Ensure a land flow field for `raw_goal` exists in the cache and mark it used on `tick`.
    pub fn ensure(&mut self, terrain: &TerrainMap, raw_goal: (usize, usize), tick: u64) -> (usize, usize) {
        self.ensure_domain(terrain, NavDomain::Land, raw_goal, tick)
    }

    /// Ensure a flow field for `(domain, raw_goal)` exists in the cache and mark it used on `tick`.
    ///
    /// Goals are bucketed to 2×2 terrain cells (80 m blocks — well inside the 90 m direct-steer radius)
    /// so nearby units share a single cached flow field instead of thrashing the LRU cache.
    pub fn ensure_domain(
        &mut self,
        terrain: &TerrainMap,
        domain: NavDomain,
        raw_goal: (usize, usize),
        tick: u64,
    ) -> (usize, usize) {
        let bucket = (raw_goal.0 & !1, raw_goal.1 & !1);
        let goal = terrain.nearest_navigable_cell(domain, bucket.0, bucket.1);
        let key = (domain, goal);
        if let Some(field) = self.fields.get_mut(&key) {
            field.last_used_tick = tick;
            return goal;
        }

        if self.fields.len() >= MAX_CACHED_FIELDS {
            // Deterministic LRU eviction (tie-break by domain & goal coordinate).
            if let Some(evict_key) = self
                .fields
                .iter()
                .min_by_key(|(&(d, k), v)| (v.last_used_tick, d as u8, k))
                .map(|(&k, _)| k)
            {
                self.fields.remove(&evict_key);
            }
        }

        let field = FlowField::build_domain(terrain, domain, goal, tick);
        self.fields.insert(key, field);
        self.rebuild_count += 1;
        goal
    }

    /// Lock-free direction lookup used inside parallel worker threads.
    #[inline]
    pub fn sample_dir(&self, goal: (usize, usize), terrain: &TerrainMap, pos: Vec2Fx) -> Vec2Fx {
        self.sample_dir_domain(NavDomain::Land, goal, terrain, pos)
    }

    #[inline]
    pub fn sample_dir_domain(
        &self,
        domain: NavDomain,
        goal: (usize, usize),
        terrain: &TerrainMap,
        pos: Vec2Fx,
    ) -> Vec2Fx {
        if let Some(field) = self.fields.get(&(domain, goal)) {
            let (cx, cz) = terrain.pos_to_cell(pos);
            let dir = field.sample_cell(cx, cz);
            if dir.length_sq_raw() > 0 {
                return dir;
            }
        }
        // Fallback if already at goal cell or uncached.
        (terrain.cell_center(goal.0, goal.1) - pos).normalize_or_zero()
    }

    pub fn cached_count(&self) -> usize {
        self.fields.len()
    }

    /// Invalidate all cached flow fields.
    pub fn clear(&mut self) {
        self.fields.clear();
    }
}

/// Push vector keeping units smoothly away from impassable cliff edges or shallow beaches.
#[inline]
pub fn cliff_avoidance(terrain: &TerrainMap, pos: Vec2Fx) -> Vec2Fx {
    cliff_avoidance_domain(terrain, NavDomain::Land, pos)
}

#[inline]
pub fn cliff_avoidance_domain(terrain: &TerrainMap, domain: NavDomain, pos: Vec2Fx) -> Vec2Fx {
    let (cx, cz) = terrain.pos_to_cell(pos);
    let mut push = Vec2Fx::ZERO;
    for dz in -1i32..=1 {
        for dx in -1i32..=1 {
            if dx == 0 && dz == 0 {
                continue;
            }
            let nx = cx as i32 + dx;
            let nz = cz as i32 + dz;
            let blocked = nx < 0
                || nz < 0
                || nx >= terrain.width_cells as i32
                || nz >= terrain.height_cells as i32
                || !terrain.is_cell_navigable(domain, nx as usize, nz as usize);
            if blocked {
                let cell_c = terrain.cell_center(
                    nx.clamp(0, (terrain.width_cells - 1) as i32) as usize,
                    nz.clamp(0, (terrain.height_cells - 1) as i32) as usize,
                );
                let delta = pos - cell_c;
                let dist = delta.length();
                let limit = Fx::from_int(terrain.cell_size_m);
                if dist < limit && dist.0 > 0 {
                    let weight = (limit - dist) / limit;
                    push += delta.normalize_or_zero().scale(weight);
                }
            }
        }
    }
    push
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flow_field_routes_around_central_ridge() {
        let terrain = TerrainMap::twin_pass();
        let mut cache = FlowFieldCache::new();
        let goal = cache.ensure(&terrain, terrain.pos_to_cell(terrain.spawns[1]), 1);

        // Simulate a single walker following the flow field diagonally across the 10.24 km map.
        let mut p = terrain.spawns[0];
        let dest = terrain.spawns[1];
        for _ in 0..900 {
            if (dest - p).length() < Fx::from_int(60) {
                break;
            }
            let dir = cache.sample_dir(goal, &terrain, p);
            assert!(dir.length_sq_raw() > 0, "Walker got stuck at {:?}", p);
            p += dir.scale(Fx::from_int(15));
            assert!(terrain.is_pos_passable(p), "Walker entered impassable cliff at {:?}", p);
        }
        assert!(
            (dest - p).length() < Fx::from_int(60),
            "Walker failed to reach East base via passes; ended at {:?}",
            p
        );
    }
}
