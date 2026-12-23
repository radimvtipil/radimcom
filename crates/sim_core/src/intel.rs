use crate::blueprint::UnitKind;
use crate::command::TeamId;
use crate::fixed::{Fx, Vec2Fx};
use crate::terrain::{TerrainMap, MAP_SIZE_M};

/// Intel grid resolution: 128 × 128 cells × 40 m = 5,120 m × 5,120 m (16 KB per layer).
pub const INTEL_GRID_SIZE: usize = 128;
pub const INTEL_CELL_SIZE_M: i64 = MAP_SIZE_M / INTEL_GRID_SIZE as i64; // 40 m

/// Visibility classification of an enemy entity from a given team's perspective.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum IntelState {
    Hidden,
    RadarBlip,
    Visible,
}

/// Per-team fog-of-war, line-of-sight vision, and active radar coverage grids.
#[derive(Clone, Debug)]
pub struct TeamIntel {
    pub width: usize,
    pub height: usize,
    pub cell_size_m: i64,
    /// `1` if this cell has ever been seen by the team.
    pub explored: Vec<u8>,
    /// `1` if currently inside friendly vision LOS.
    pub vision: Vec<u8>,
    /// `1` if currently inside active friendly radar coverage.
    pub radar: Vec<u8>,
    /// `1` if currently inside active friendly sonar coverage (detects ships & submerged subs!).
    pub sonar: Vec<u8>,
    /// True if team has enough energy (>= 50% efficiency) to power Radar & Sonar systems.
    pub radar_online: bool,
}

impl TeamIntel {
    pub fn new() -> Self {
        let total = INTEL_GRID_SIZE * INTEL_GRID_SIZE;
        Self {
            width: INTEL_GRID_SIZE,
            height: INTEL_GRID_SIZE,
            cell_size_m: INTEL_CELL_SIZE_M,
            explored: vec![0; total],
            vision: vec![0; total],
            radar: vec![0; total],
            sonar: vec![0; total],
            radar_online: true,
        }
    }

    #[inline]
    pub fn pos_to_cell(&self, pos: Vec2Fx) -> (usize, usize) {
        let cx = (pos.x.floor_int() / self.cell_size_m).clamp(0, (self.width - 1) as i64) as usize;
        let cz = (pos.z.floor_int() / self.cell_size_m).clamp(0, (self.height - 1) as i64) as usize;
        (cx, cz)
    }

    #[inline]
    pub fn classify_pos(&self, pos: Vec2Fx) -> IntelState {
        let (cx, cz) = self.pos_to_cell(pos);
        let idx = cz * self.width + cx;
        if self.vision[idx] != 0 {
            IntelState::Visible
        } else if self.radar[idx] != 0 {
            IntelState::RadarBlip
        } else {
            IntelState::Hidden
        }
    }

    /// Classify visibility of a specific unit kind (submerged submarines require active Sonar!).
    #[inline]
    pub fn classify_unit(&self, pos: Vec2Fx, kind: UnitKind) -> IntelState {
        let bp = kind.blueprint();
        let (cx, cz) = self.pos_to_cell(pos);
        let idx = cz * self.width + cx;
        if bp.is_submerged {
            // Submerged submarines are invisible to air/land sight & radar unless detected by Sonar!
            if self.sonar[idx] != 0 {
                if self.vision[idx] != 0 {
                    IntelState::Visible
                } else {
                    IntelState::RadarBlip
                }
            } else {
                IntelState::Hidden
            }
        } else if bp.is_naval {
            if self.vision[idx] != 0 {
                IntelState::Visible
            } else if self.radar[idx] != 0 || self.sonar[idx] != 0 {
                IntelState::RadarBlip
            } else {
                IntelState::Hidden
            }
        } else {
            self.classify_pos(pos)
        }
    }

    /// Rebuild `vision`, `explored`, and `radar` grids for `team` in O(units * footprint).
    pub fn rebuild(
        &mut self,
        team: TeamId,
        radar_online: bool,
        terrain: &TerrainMap,
        teams: &[TeamId],
        kinds: &[UnitKind],
        pos: &[Vec2Fx],
        build_progress: &[Fx],
    ) {
        self.vision.fill(0);
        self.radar.fill(0);
        self.sonar.fill(0);
        self.radar_online = radar_online;

        let w = self.width as i32;
        let h = self.height as i32;
        let cs = self.cell_size_m;
        let half_cs = cs / 2;
        let ridge_block_delta = Fx::from_int(30);

        for i in 0..teams.len() {
            if teams[i] != team || build_progress[i] < Fx::ONE {
                continue;
            }
            let bp = kinds[i].blueprint();
            let u_pos = pos[i];
            let (ucx, ucz) = self.pos_to_cell(u_pos);
            let viewer_h = if bp.is_naval {
                crate::terrain::WATER_LEVEL_FX + bp.height
            } else {
                terrain.sample_height(u_pos) + bp.cruise_altitude + bp.height
            };
            let is_air = bp.is_air;

            // 1. Stamp line-of-sight vision circle with deterministic heightmap ridge occlusion.
            let vr_m = bp.vision_radius.floor_int();
            if vr_m > 0 {
                let vr_cells = ((vr_m + cs - 1) / cs) as i32;
                let vr_sq = vr_m * vr_m;
                let min_x = (ucx as i32 - vr_cells).max(0);
                let max_x = (ucx as i32 + vr_cells).min(w - 1);
                let min_z = (ucz as i32 - vr_cells).max(0);
                let max_z = (ucz as i32 + vr_cells).min(h - 1);

                let ux = u_pos.x.floor_int();
                let uz = u_pos.z.floor_int();

                for cz in min_z..=max_z {
                    let cell_z = cz as i64 * cs + half_cs;
                    let dz = cell_z - uz;
                    let dz_sq = dz * dz;
                    let row = (cz as usize) * self.width;
                    for cx in min_x..=max_x {
                        let idx = row + cx as usize;
                        if self.vision[idx] != 0 {
                            continue;
                        }
                        let cell_x = cx as i64 * cs + half_cs;
                        let dx = cell_x - ux;
                        if dx * dx + dz_sq > vr_sq {
                            continue;
                        }

                        // Heightmap occlusion check at 1/3 and 2/3 along the sightline:
                        // tall mountain cliffs block ground vision behind them (airborne units see over!).
                        if !is_air {
                            let target_pos = Vec2Fx::from_ints(cell_x, cell_z);
                            let target_h = terrain.sample_height(target_pos);
                            let max_end_h = viewer_h.max(target_h) + ridge_block_delta;

                            let mid1 = Vec2Fx::from_ints(ux + dx / 3, uz + dz / 3);
                            let mid2 = Vec2Fx::from_ints(ux + (dx * 2) / 3, uz + (dz * 2) / 3);
                            if terrain.sample_height(mid1) > max_end_h
                                || terrain.sample_height(mid2) > max_end_h
                            {
                                continue;
                            }
                        }

                        self.vision[idx] = 1;
                        self.explored[idx] = 1;
                    }
                }
            }

            // 2. Stamp radar circle (active when team energy is healthy; ACU/Snoop personal radar
            //    also respects power status like SupCom).
            let rr_m = bp.radar_radius.floor_int();
            if radar_online && rr_m > 0 {
                let rr_cells = ((rr_m + cs - 1) / cs) as i32;
                let rr_sq = rr_m * rr_m;
                let min_x = (ucx as i32 - rr_cells).max(0);
                let max_x = (ucx as i32 + rr_cells).min(w - 1);
                let min_z = (ucz as i32 - rr_cells).max(0);
                let max_z = (ucz as i32 + rr_cells).min(h - 1);

                let ux = u_pos.x.floor_int();
                let uz = u_pos.z.floor_int();

                for cz in min_z..=max_z {
                    let cell_z = cz as i64 * cs + half_cs;
                    let dz = cell_z - uz;
                    let dz_sq = dz * dz;
                    let row = (cz as usize) * self.width;
                    for cx in min_x..=max_x {
                        let idx = row + cx as usize;
                        if self.radar[idx] != 0 {
                            continue;
                        }
                        let cell_x = cx as i64 * cs + half_cs;
                        let dx = cell_x - ux;
                        if dx * dx + dz_sq <= rr_sq {
                            self.radar[idx] = 1;
                        }
                    }
                }
            }

            // 3. Stamp sonar circle (powered by team energy; reveals submerged subs & warships).
            let sr_m = bp.sonar_radius.floor_int();
            if radar_online && sr_m > 0 {
                let sr_cells = ((sr_m + cs - 1) / cs) as i32;
                let sr_sq = sr_m * sr_m;
                let min_x = (ucx as i32 - sr_cells).max(0);
                let max_x = (ucx as i32 + sr_cells).min(w - 1);
                let min_z = (ucz as i32 - sr_cells).max(0);
                let max_z = (ucz as i32 + sr_cells).min(h - 1);

                let ux = u_pos.x.floor_int();
                let uz = u_pos.z.floor_int();

                for cz in min_z..=max_z {
                    let cell_z = cz as i64 * cs + half_cs;
                    let dz = cell_z - uz;
                    let dz_sq = dz * dz;
                    let row = (cz as usize) * self.width;
                    for cx in min_x..=max_x {
                        let idx = row + cx as usize;
                        if self.sonar[idx] != 0 {
                            continue;
                        }
                        let cell_x = cx as i64 * cs + half_cs;
                        let dx = cell_x - ux;
                        if dx * dx + dz_sq <= sr_sq {
                            self.sonar[idx] = 1;
                        }
                    }
                }
            }
        }
    }

    /// Fill an `RGBA8` buffer (`128 * 128 * 4` bytes) for GPU fog-of-war terrain shading.
    pub fn write_fog_rgba(&self, fog_enabled: bool, out_rgba: &mut [u8]) {
        let n = self.width * self.height;
        debug_assert_eq!(out_rgba.len(), n * 4);
        if !fog_enabled {
            for px in out_rgba.chunks_exact_mut(4) {
                px[0] = 255;
                px[1] = 255;
                px[2] = 255;
                px[3] = 255;
            }
            return;
        }

        for i in 0..n {
            let base = i * 4;
            if self.vision[i] != 0 {
                // Full bright active line-of-sight.
                out_rgba[base] = 255;
                out_rgba[base + 1] = 255;
                out_rgba[base + 2] = 255;
                out_rgba[base + 3] = 255;
            } else if (self.radar[i] != 0 || self.sonar[i] != 0) && self.explored[i] != 0 {
                // Explored + covered by radar/sonar (subtle cool cyan-teal sheen).
                out_rgba[base] = if self.sonar[i] != 0 { 116 } else { 128 };
                out_rgba[base + 1] = if self.sonar[i] != 0 { 164 } else { 152 };
                out_rgba[base + 2] = if self.sonar[i] != 0 { 184 } else { 175 };
                out_rgba[base + 3] = 255;
            } else if self.radar[i] != 0 || self.sonar[i] != 0 {
                // Unexplored shroud with live radar/sonar sweep.
                out_rgba[base] = if self.sonar[i] != 0 { 66 } else { 74 };
                out_rgba[base + 1] = if self.sonar[i] != 0 { 108 } else { 96 };
                out_rgba[base + 2] = if self.sonar[i] != 0 { 126 } else { 118 };
                out_rgba[base + 3] = 255;
            } else if self.explored[i] != 0 {
                // Explored fog of war (dimmed tactical memory).
                out_rgba[base] = 112;
                out_rgba[base + 1] = 120;
                out_rgba[base + 2] = 136;
                out_rgba[base + 3] = 255;
            } else {
                // Unexplored shroud (faintly readable contours like SupCom).
                out_rgba[base] = 42;
                out_rgba[base + 1] = 48;
                out_rgba[base + 2] = 58;
                out_rgba[base + 3] = 255;
            }
        }
    }
}

impl Default for TeamIntel {
    fn default() -> Self {
        Self::new()
    }
}
