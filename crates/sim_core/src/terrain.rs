use crate::fixed::{Fx, Vec2Fx};
use serde::{Deserialize, Serialize};

/// Heightmap grid resolution: 256 × 256 cells × 40 m = 10,240 m × 10,240 m (10 km × 10 km!).
pub const TERRAIN_CELLS: usize = 256;
pub const TERRAIN_CELL_SIZE_M: i64 = 40;
pub const MAP_SIZE_M: i64 = (TERRAIN_CELLS as i64) * TERRAIN_CELL_SIZE_M; // 10,240 m

/// Maximum elevation delta (in meters) across a 40 m cell before a slope becomes impassable.
pub const MAX_PASSABLE_SLOPE_M: i64 = 28;

/// Global ocean surface elevation in meters (shared between `sim_core` and `client` water shader).
pub const WATER_LEVEL_FX: Fx = Fx::from_ratio(192, 10); // 19.2 m
pub const WATER_LEVEL_M_F32: f32 = 19.2;

/// Navigation domain for dual-layer Land vs Naval flow fields and movement.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NavDomain {
    Land,
    Naval,
}

/// Handcrafted & Procedurally Generated 10.24 km × 10.24 km 8-player symmetric skirmish maps!
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MapPreset {
    /// Classic 4/8-way symmetric dry island ringed by open ocean & beaches.
    #[default]
    QuadIsland,
    /// Seton's-inspired twin continents split by wide deep-sea naval bays + central land bridge!
    NavalStraits,
    /// Pure highland plateau carved by towering volcanic ranges into 3 tactical mountain corridors!
    HighlandGap,
    /// 8-player island ring encircling a rich central fortress atoll across open naval lanes!
    TwinArchipelago,
    /// 8-player volcanic caldera rim encircling a sunken resource-rich central crater arena!
    CraterRing,
    /// Seeded Procedural Continents: random FBM coastlines, bays, mountain ranges & fair 4-way symmetry!
    ProcContinents,
    /// Seeded Procedural Archipelago: random island chains, central atoll, ford causeways & open sea!
    ProcArchipelago,
    /// Seeded Procedural Canyons: pure dry alpine/volcanic plateau with random mountain corridors!
    ProcCanyons,
    /// Seeded Procedural Volcanic Crater: random caldera rim, carved breach canyons & sunken arena!
    ProcCrater,
}

impl MapPreset {
    pub const ALL: [MapPreset; 9] = [
        MapPreset::QuadIsland,
        MapPreset::NavalStraits,
        MapPreset::HighlandGap,
        MapPreset::TwinArchipelago,
        MapPreset::CraterRing,
        MapPreset::ProcContinents,
        MapPreset::ProcArchipelago,
        MapPreset::ProcCanyons,
        MapPreset::ProcCrater,
    ];

    pub fn is_procedural(self) -> bool {
        matches!(
            self,
            Self::ProcContinents | Self::ProcArchipelago | Self::ProcCanyons | Self::ProcCrater
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::QuadIsland => "Quad Island",
            Self::NavalStraits => "Naval Straits",
            Self::HighlandGap => "Highland Gap",
            Self::TwinArchipelago => "Archipelago",
            Self::CraterRing => "Crater Ring",
            Self::ProcContinents => "Gen: Continents",
            Self::ProcArchipelago => "Gen: Islands",
            Self::ProcCanyons => "Gen: Canyons",
            Self::ProcCrater => "Gen: Crater",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::QuadIsland => "10.24 km Island (2–8P) • 64 Mass + 8 Hydro • Land + Air + Coastal Sea",
            Self::NavalStraits => "10.24 km Twin Continents (2–8P) • 64 Mass + 8 Hydro • Wide Naval Lanes & Bridge",
            Self::HighlandGap => "10.24 km Canyon Plateau (2–8P) • 64 Mass + 8 Hydro • 3 Choke Corridors",
            Self::TwinArchipelago => "10.24 km Island Chain (2–8P) • 64 Mass + 8 Hydro • Naval, Transports & Atoll",
            Self::CraterRing => "10.24 km Volcanic Caldera (2–8P) • 64 Mass + 8 Hydro • 8 Rim Bases & Center Bowl",
            Self::ProcContinents => "Procedural 10.24 km Symmetric Continents • Seeded Coastlines, Mountains & Naval Bays",
            Self::ProcArchipelago => "Procedural 10.24 km Symmetric Islands • Seeded Atolls, Causeways & Open Ocean",
            Self::ProcCanyons => "Procedural 10.24 km Symmetric Canyons • Seeded Dry Highland Ridges & Choke Passes",
            Self::ProcCrater => "Procedural 10.24 km Symmetric Caldera • Seeded Volcanic Rim, Breaches & Sunken Basin",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "quad" | "island" | "quad_island" => Some(Self::QuadIsland),
            "straits" | "naval" | "naval_straits" | "setons" => Some(Self::NavalStraits),
            "gap" | "highland" | "highland_gap" | "land" => Some(Self::HighlandGap),
            "archipelago" | "arch" | "islands" | "twin_archipelago" => Some(Self::TwinArchipelago),
            "crater" | "ring" | "caldera" | "crater_ring" => Some(Self::CraterRing),
            "proc" | "random" | "gen" | "continents" | "proc_continents" => {
                Some(Self::ProcContinents)
            }
            "proc_islands" | "gen_islands" | "proc_archipelago" => Some(Self::ProcArchipelago),
            "proc_canyons" | "gen_canyons" | "canyons" => Some(Self::ProcCanyons),
            "proc_crater" | "gen_crater" => Some(Self::ProcCrater),
            _ => None,
        }
    }
}

/// Visual biome palette applied to any handcrafted or procedural 10.24 km map!
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BiomeTheme {
    /// Lush sunlit emerald highland meadows, basalt cliffs & turquoise ocean.
    #[default]
    Temperate,
    /// Charred volcanic obsidian plains, glowing magma sea, ash & ember haze.
    Volcanic,
    /// Snow-blanketed arctic tundra, glacial blue cliffs, icy sea & drifting snowfall.
    Tundra,
    /// Sun-baked red sandstone mesas, golden sand dunes & desert oasis water.
    Desert,
}

impl BiomeTheme {
    pub const ALL: [BiomeTheme; 4] = [
        BiomeTheme::Temperate,
        BiomeTheme::Volcanic,
        BiomeTheme::Tundra,
        BiomeTheme::Desert,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Temperate => "Temperate",
            Self::Volcanic => "Volcanic Lava",
            Self::Tundra => "Arctic Tundra",
            Self::Desert => "Desert Mesa",
        }
    }

    pub fn short_tag(self) -> &'static str {
        match self {
            Self::Temperate => "Temperate",
            Self::Volcanic => "Volcanic",
            Self::Tundra => "Tundra",
            Self::Desert => "Desert",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "temperate" | "grass" | "green" | "highland" | "default" => Some(Self::Temperate),
            "volcanic" | "lava" | "magma" | "obsidian" | "fire" => Some(Self::Volcanic),
            "tundra" | "arctic" | "snow" | "ice" | "frozen" => Some(Self::Tundra),
            "desert" | "sand" | "mesa" | "arid" | "canyon" => Some(Self::Desert),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DepositKind {
    Mass,
    Hydro,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct ResourceDeposit {
    pub id: u16,
    pub kind: DepositKind,
    pub pos: Vec2Fx,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropKind {
    Rock,
    Tree,
    Wreck,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct ReclaimProp {
    pub id: u32,
    pub kind: PropKind,
    pub pos: Vec2Fx,
    pub mass_left: Fx,
    pub energy_left: Fx,
}

/// Deterministic heightmap terrain, slope passability grid, and resource nodes.
#[derive(Clone, Debug)]
pub struct TerrainMap {
    pub preset: MapPreset,
    pub map_seed: u64,
    pub width_cells: usize,
    pub height_cells: usize,
    pub cell_size_m: i64,
    /// Elevation at each vertex `(width_cells + 1) * (height_cells + 1)` in fixed-point meters.
    pub heights: Vec<Fx>,
    /// Per-cell dry-land passability (`width_cells * height_cells`) derived from terrain slope & elevation.
    pub passable: Vec<bool>,
    /// Per-cell deep-water naval passability (`width_cells * height_cells`) for ships & submarines.
    pub water_passable: Vec<bool>,
    /// Symmetric Mass and Hydrocarbon resource nodes.
    pub deposits: Vec<ResourceDeposit>,
    /// Initial symmetric reclaimable rocks & trees on the map.
    pub initial_props: Vec<ReclaimProp>,
    /// Eight symmetric starting base positions (even = West/Team 1, odd = East/Team 2) for 1v1..8P matches.
    pub spawns: [Vec2Fx; 8],
}

impl TerrainMap {
    /// Generate a deterministic 10.24 km × 10.24 km 8-player symmetric map for the given `MapPreset`.
    pub fn from_preset(preset: MapPreset) -> Self {
        Self::from_preset_seeded(preset, 1337)
    }

    /// Generate a deterministic 10.24 km × 10.24 km 8-player symmetric map for any `MapPreset` + `map_seed`!
    pub fn from_preset_seeded(preset: MapPreset, map_seed: u64) -> Self {
        match preset {
            MapPreset::QuadIsland => Self::twin_pass(),
            MapPreset::NavalStraits => Self::naval_straits(),
            MapPreset::HighlandGap => Self::highland_gap(),
            MapPreset::TwinArchipelago => Self::twin_archipelago(),
            MapPreset::CraterRing => Self::crater_ring(),
            MapPreset::ProcContinents
            | MapPreset::ProcArchipelago
            | MapPreset::ProcCanyons
            | MapPreset::ProcCrater => Self::procedural_symmetric(preset, map_seed),
        }
    }

    /// Generate the 4-way symmetric 10.24 km × 10.24 km **Quad Island** 4-player map:
    /// - Sculpted 4-way symmetric island surrounded by open ocean & sandy beaches (zero interior water!)
    /// - 4 flat concrete-padded corner starting bases (`NW`, `SE`, `SW`, `NE`)
    /// - 4 towering volcanic mountain massifs carving wide passes into the contested central basin
    /// - 48 Mass deposits + 8 Hydrocarbon vents + symmetric reclaimable rock & pine clusters
    pub fn twin_pass() -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5; // 5,120 m

        // 8 symmetric spawns on the dry island plateau (even = West/Team 1, odd = East/Team 2):
        // [0]=NW, [1]=SE, [2]=SW, [3]=NE, [4]=W-Mid-N, [5]=E-Mid-S, [6]=W-Mid-S, [7]=E-Mid-N.
        let spawn_pts: [(i64, i64); 8] = [
            (1720, 1720),
            (MAP_SIZE_M - 1720, MAP_SIZE_M - 1720),
            (1720, MAP_SIZE_M - 1720),
            (MAP_SIZE_M - 1720, 1720),
            (1560, 4040),
            (MAP_SIZE_M - 1560, MAP_SIZE_M - 4040),
            (1560, MAP_SIZE_M - 4040),
            (MAP_SIZE_M - 1560, 4040),
        ];

        // Deterministic integer-rounded height field (exact same values stored as Fx).
        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;

                // Exact 4-way mirror symmetry around map center (5120, 5120).
                let adx = (x - half).abs();
                let adz = (z - half).abs();

                // Gentle rolling highland plains (~30 m base, strictly dry inside the island!).
                let mut elev = 30.0
                    + 4.2 * ((adx * 0.00095).cos() * (adz * 0.00095).cos())
                    + 2.0 * ((adx * 0.0021).cos() * (adz * 0.0021).cos());

                // 4 towering volcanic massifs guarding the 4 cardinal approaches around the central arena!
                let m_n = gaussian_2d(x, z, half, 3160.0, 560.0, 480.0);
                let m_s = gaussian_2d(x, z, half, map_f - 3160.0, 560.0, 480.0);
                let m_w = gaussian_2d(x, z, 3160.0, half, 480.0, 560.0);
                let m_e = gaussian_2d(x, z, map_f - 3160.0, half, 480.0, 560.0);
                elev += (m_n + m_s + m_w + m_e) * 185.0;

                // 4 outer mid-quadrant tactical mesas framing each base's natural expansions.
                let mesa_nw = gaussian_2d(x, z, 3360.0, 2240.0, 380.0, 330.0);
                let mesa_se = gaussian_2d(x, z, map_f - 3360.0, map_f - 2240.0, 380.0, 330.0);
                let mesa_sw = gaussian_2d(x, z, 3360.0, map_f - 2240.0, 380.0, 330.0);
                let mesa_ne = gaussian_2d(x, z, map_f - 3360.0, 2240.0, 380.0, 330.0);
                elev += (mesa_nw + mesa_se + mesa_sw + mesa_ne) * 142.0;

                // 4 outer flank outcrops framing the coastal avenues.
                let edge_nw = gaussian_2d(x, z, 2240.0, 3360.0, 330.0, 380.0);
                let edge_se = gaussian_2d(x, z, map_f - 2240.0, map_f - 3360.0, 330.0, 380.0);
                let edge_sw = gaussian_2d(x, z, 2240.0, map_f - 3360.0, 330.0, 380.0);
                let edge_ne = gaussian_2d(x, z, map_f - 2240.0, 3360.0, 330.0, 380.0);
                elev += (edge_nw + edge_se + edge_sw + edge_ne) * 132.0;

                // Flatten the central contested crossroads arena around (5120, 5120) so battles flow smoothly.
                let center_flat = gaussian_2d(x, z, half, half, 1050.0, 1050.0).min(1.0);
                elev = elev * (1.0 - center_flat) + 30.0 * center_flat;

                // Flatten all 4 symmetric corner starting base plateaus to 32 m!
                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 680.0, 680.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 32.0 * base_flat;

                // Sculpt a natural 4-way symmetric Island coastline surrounded by deep ocean (no interior water!).
                // Superellipse radius `r_island` stays <= 0.85 across the entire dry island & all 4 bases,
                // then slopes smoothly down across sandy beaches (19.2 m waterline around r ~ 0.905) to seafloor (5 m).
                let nx = adx / half;
                let nz = adz / half;
                let r_super = (nx.powi(4) + nz.powi(4)).powf(0.25);
                let ang = adz.atan2(adx);
                let coast_wave = 0.024 * (ang * 4.0).cos() - 0.012 * (ang * 8.0).cos();
                let r_coast = r_super + coast_wave;
                let ocean_t = ((r_coast - 0.855) / 0.125).clamp(0.0, 1.0);
                let ocean_smooth = ocean_t * ocean_t * (3.0 - 2.0 * ocean_t);
                elev = elev * (1.0 - ocean_smooth) + 4.5 * ocean_smooth;

                // Store cleanly quantized to 1/16 m in deterministic Fx.
                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        // Compute per-cell dry-land passability and deep-water naval passability!
        let mut passable = vec![true; w * h];
        let mut water_passable = vec![false; w * h];
        let max_slope = Fx::from_int(MAX_PASSABLE_SLOPE_M);
        let min_land_h = Fx::from_ratio(185, 10); // 18.5 m (dry land + shallow beach edge)
        let max_naval_floor_h = Fx::from_ratio(172, 10); // <= 17.2 m (>= 2.0 m water depth for ships/subs)
        for cz in 0..h {
            for cx in 0..w {
                let h00 = heights[cz * stride + cx];
                let h10 = heights[cz * stride + (cx + 1)];
                let h01 = heights[(cz + 1) * stride + cx];
                let h11 = heights[(cz + 1) * stride + (cx + 1)];
                let min_h = h00.min(h10).min(h01).min(h11);
                let max_h = h00.max(h10).max(h01).max(h11);
                let is_border = cx == 0 || cz == 0 || cx == w - 1 || cz == h - 1;
                passable[cz * w + cx] =
                    !is_border && min_h >= min_land_h && (max_h - min_h) <= max_slope;
                water_passable[cz * w + cx] = !is_border && max_h <= max_naval_floor_h;
            }
        }

        // 4-way symmetric resource layout (NW quadrant mirrored cleanly into SE, SW, NE — all dry on island!).
        // 16 Mass deposits per quadrant = 64 Mass total; 2 Hydro per quadrant = 8 Hydro total.
        let quad_mass: &[(i64, i64)] = &[
            // 4 tight starting base Mexes around corner spawn (1720, 1720)
            (1440, 1480),
            (1480, 2000),
            (2000, 1440),
            (2040, 1960),
            // 4 tight starting Mexes around side-flank 8P spawn (1560, 4040)
            (1260, 3800),
            (1260, 4320),
            (1840, 3840),
            (1840, 4360),
            // 4 natural coastal wing expansions (North & West bluffs overlooking the ocean!)
            (2800, 1180),
            (3520, 1260),
            (1180, 2800),
            (1260, 3440),
            // 2 forward lane Mexes along the diagonal highway
            (3040, 3040),
            (3800, 3760),
            // 2 contested center-arena Mexes
            (4520, 4480),
            (4680, 4920),
        ];

        let quad_hydro: &[(i64, i64)] = &[
            (1380, 2240), // Starting base Hydrocarbon vent
            (4200, 1460), // Coastal ridge Hydrocarbon vent
        ];

        let mut deposits = Vec::new();
        let mut next_id = 1u16;
        for &(x, z) in quad_mass {
            for (px, pz) in [
                (x, z),
                (MAP_SIZE_M - x, MAP_SIZE_M - z),
                (x, MAP_SIZE_M - z),
                (MAP_SIZE_M - x, z),
            ] {
                deposits.push(ResourceDeposit {
                    id: next_id,
                    kind: DepositKind::Mass,
                    pos: Vec2Fx::from_ints(px, pz),
                });
                next_id += 1;
            }
        }
        for &(x, z) in quad_hydro {
            for (px, pz) in [
                (x, z),
                (MAP_SIZE_M - x, MAP_SIZE_M - z),
                (x, MAP_SIZE_M - z),
                (MAP_SIZE_M - x, z),
            ] {
                deposits.push(ResourceDeposit {
                    id: next_id,
                    kind: DepositKind::Hydro,
                    pos: Vec2Fx::from_ints(px, pz),
                });
                next_id += 1;
            }
        }

        // 4-way symmetric reclaimable rock clusters (mass) & tree groves (energy).
        let quad_rocks: &[(i64, i64, i64)] = &[
            (2200, 1760, 70),
            (2280, 1820, 65),
            (1800, 2240, 75),
            (1860, 2320, 60),
            (2640, 2640, 90),
            (2720, 2700, 85),
            (3480, 3400, 110),
            (4240, 4160, 125),
            (4400, 4640, 100),
            (3960, 1240, 85),
        ];
        let quad_trees: &[(i64, i64)] = &[
            (1200, 1720),
            (1260, 1800),
            (1720, 1200),
            (1800, 1260),
            (2360, 1360),
            (2420, 1420),
            (1360, 2360),
            (1420, 2420),
            (2760, 2000),
            (2000, 2760),
        ];

        let mut initial_props = Vec::new();
        let mut prop_id = 1u32;
        for &(x, z, mass) in quad_rocks {
            for (px, pz) in [
                (x, z),
                (MAP_SIZE_M - x, MAP_SIZE_M - z),
                (x, MAP_SIZE_M - z),
                (MAP_SIZE_M - x, z),
            ] {
                let pos = Vec2Fx::from_ints(px, pz);
                if passable[(pz as usize / TERRAIN_CELL_SIZE_M as usize).min(h - 1) * w
                    + (px as usize / TERRAIN_CELL_SIZE_M as usize).min(w - 1)]
                {
                    initial_props.push(ReclaimProp {
                        id: prop_id,
                        kind: PropKind::Rock,
                        pos,
                        mass_left: Fx::from_int(mass),
                        energy_left: Fx::ZERO,
                    });
                    prop_id += 1;
                }
            }
        }
        for &(x, z) in quad_trees {
            for (px, pz) in [
                (x, z),
                (MAP_SIZE_M - x, MAP_SIZE_M - z),
                (x, MAP_SIZE_M - z),
                (MAP_SIZE_M - x, z),
            ] {
                let pos = Vec2Fx::from_ints(px, pz);
                if passable[(pz as usize / TERRAIN_CELL_SIZE_M as usize).min(h - 1) * w
                    + (px as usize / TERRAIN_CELL_SIZE_M as usize).min(w - 1)]
                {
                    initial_props.push(ReclaimProp {
                        id: prop_id,
                        kind: PropKind::Tree,
                        pos,
                        mass_left: Fx::from_int(6),
                        energy_left: Fx::from_int(50),
                    });
                    prop_id += 1;
                }
            }
        }

        Self {
            preset: MapPreset::QuadIsland,
            map_seed: 1337,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    /// Generate **Naval Straits** (Seton's-inspired 10.24 km × 10.24 km 4-player Naval/Combined-Arms map):
    /// - West Continent (NW Blue + SW Emerald) vs East Continent (SE Red + NE Gold)
    /// - Wide 3.2 km deep-sea North & South Naval Bays connecting full ocean lanes
    /// - Contested central armored Land Bridge (`z ≈ 5120`) + 2 strategic Naval Resource Islands (N & S)
    /// - 48 Mass deposits + 8 Hydro vents (4-way symmetric)
    pub fn naval_straits() -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5; // 5,120 m

        // 8 symmetric coastal continent bases: West (Team 1) = [0,2,4,6], East (Team 2) = [1,3,5,7].
        let spawn_pts: [(i64, i64); 8] = [
            (1520, 1760),
            (MAP_SIZE_M - 1520, MAP_SIZE_M - 1760),
            (1520, MAP_SIZE_M - 1760),
            (MAP_SIZE_M - 1520, 1760),
            (1240, 3960),
            (MAP_SIZE_M - 1240, MAP_SIZE_M - 3960),
            (1240, MAP_SIZE_M - 3960),
            (MAP_SIZE_M - 1240, 3960),
        ];

        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let adx = (x - half).abs(); // 0 at center strait, 5120 at West/East edge
                let adz = (z - half).abs(); // 0 at center land bridge, 5120 at N/S edge

                // 1. Base deep-sea floor (4.5 m) everywhere.
                let mut land_mask = 0.0f64;

                // 2. Twin West & East Continents: broad dry landmass where `adx >= 1950 m`,
                // curving gently into coastal bays near the North/South oceans.
                let coast_x = 1860.0 + 380.0 * ((adz / half) * 1.45).sin() - 160.0 * ((adz / half) * 3.1).cos();
                let cont_t = ((adx - coast_x) / 560.0).clamp(0.0, 1.0);
                let cont_s = cont_t * cont_t * (3.0 - 2.0 * cont_t);
                land_mask = land_mask.max(cont_s);

                // 3. Contested central armored Land Bridge connecting West & East continents across `z = 5120`!
                let bridge_half_w = 560.0 + 180.0 * (adx / 2400.0).min(1.0);
                let br_t = 1.0 - ((adz - bridge_half_w) / 340.0).clamp(0.0, 1.0);
                let br_s = br_t * br_t * (3.0 - 2.0 * br_t);
                land_mask = land_mask.max(br_s);

                // 4. Two strategic North & South Naval Resource Islands in the center of the deep-sea bays!
                let isl_n = gaussian_2d(x, z, half, 1720.0, 560.0, 520.0);
                let isl_s = gaussian_2d(x, z, half, map_f - 1720.0, 560.0, 520.0);
                let isl_m = ((isl_n.max(isl_s) - 0.18) / 0.42).clamp(0.0, 1.0);
                let isl_s_smooth = isl_m * isl_m * (3.0 - 2.0 * isl_m);
                land_mask = land_mask.max(isl_s_smooth);

                // Outer North & South ocean rims stay open deep sea so fleets can also flank around!
                let ns_rim = ((adz - 4420.0) / 540.0).clamp(0.0, 1.0);
                let ns_cut = 1.0 - ns_rim * ns_rim * (3.0 - 2.0 * ns_rim);
                land_mask *= ns_cut;

                // Blend ocean floor (4.5 m) to lush rolling highland continents (~31 m).
                let rolling = 30.5
                    + 3.5 * ((adx * 0.0011).cos() * (adz * 0.0011).cos())
                    + 1.8 * ((adx * 0.0023).sin() * (adz * 0.0023).cos());
                let mut elev = 4.5 * (1.0 - land_mask) + rolling * land_mask;

                // Scenic coastal mountain spines framing each continent's interior highway.
                let ridge_w = gaussian_2d(x, z, 2520.0, 3440.0, 420.0, 360.0)
                    + gaussian_2d(x, z, 2520.0, map_f - 3440.0, 420.0, 360.0)
                    + gaussian_2d(x, z, map_f - 2520.0, 3440.0, 420.0, 360.0)
                    + gaussian_2d(x, z, map_f - 2520.0, map_f - 3440.0, 420.0, 360.0);
                elev += ridge_w * 155.0 * land_mask;

                // Flatten all 4 base plateaus to 32 m and flatten the central land bridge cleanly to 29 m!
                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 640.0, 640.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 32.0 * base_flat;

                let center_flat = gaussian_2d(x, z, half, half, 900.0, 480.0).min(1.0);
                elev = elev * (1.0 - center_flat) + 29.0 * center_flat;

                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        let (passable, water_passable) = compute_passability_grids(w, h, &heights);

        // 16 symmetric quadrant Mass deposits (64 total) + 2 Hydro (8 total):
        // includes starting continent Mexes for all 8 bases, coastal bluff Mexes, central Land Bridge, & Naval Islands!
        let quad_mass: &[(i64, i64)] = &[
            // 4 tight starting base Mexes around corner spawn (1520, 1760)
            (1240, 1520),
            (1240, 2040),
            (1800, 1480),
            (1840, 2000),
            // 4 tight starting Mexes around mid-continent 8P spawn (1240, 3960)
            (920, 3720),
            (920, 4240),
            (1520, 3720),
            (1560, 4240),
            // 3 continent inland/flank expansions
            (840, 2920),
            (1280, 3360),
            (2280, 2240),
            // 2 coastal bridge-head Mexes overlooking the naval strait
            (2040, 4640),
            (3120, 4880),
            // 1 contested center Land Bridge Mex
            (4480, 5040),
            // 2 strategic Naval Resource Island Mexes (North & South islands!)
            (4920, 1680),
            (4960, 1960),
        ];
        let quad_hydro: &[(i64, i64)] = &[
            (1080, 2320), // Starting continent Hydro vent
            (1560, 4240), // Forward bridge-approach Hydro vent
        ];
        let quad_rocks: &[(i64, i64, i64)] = &[
            (1920, 1720, 75),
            (2040, 1800, 70),
            (1600, 2600, 80),
            (1680, 2680, 75),
            (2800, 4960, 100),
            (3840, 5000, 120),
            (4640, 5000, 110),
            (4880, 1820, 95),
        ];
        let quad_trees: &[(i64, i64)] = &[
            (960, 1760),
            (1020, 1840),
            (1520, 1160),
            (1600, 1220),
            (1120, 3200),
            (1200, 3280),
            (1840, 3840),
            (1920, 3920),
        ];

        let (deposits, initial_props) = build_symmetric_resources_and_props(
            w,
            h,
            &passable,
            quad_mass,
            quad_hydro,
            quad_rocks,
            quad_trees,
        );

        Self {
            preset: MapPreset::NavalStraits,
            map_seed: 1337,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    /// Generate **Highland Gap** (10.24 km × 10.24 km pure dry continental plateau carved by dramatic
    /// volcanic mountain barriers into 3 tactical choke-point corridors: Central Canyon + North/South Gaps!).
    pub fn highland_gap() -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5;

        let spawn_pts: [(i64, i64); 8] = [
            (1520, 1520),
            (MAP_SIZE_M - 1520, MAP_SIZE_M - 1520),
            (1520, MAP_SIZE_M - 1520),
            (MAP_SIZE_M - 1520, 1520),
            (1160, 3920),
            (MAP_SIZE_M - 1160, MAP_SIZE_M - 3920),
            (1160, MAP_SIZE_M - 3920),
            (MAP_SIZE_M - 1160, 3920),
        ];

        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let adx = (x - half).abs();
                let adz = (z - half).abs();

                // Dry elevated alpine highland plateau (36..44 m base — strictly above water everywhere!).
                let mut elev = 38.0
                    + 5.2 * ((adx * 0.00085).cos() * (adz * 0.00085).cos())
                    + 2.4 * ((adx * 0.0019).sin() * (adz * 0.0019).sin());

                // Twin massive North-South mountain walls flanking the Central Canyon & outer passes!
                let wall_n = gaussian_2d(x, z, half, 2600.0, 520.0, 960.0);
                let wall_s = gaussian_2d(x, z, half, map_f - 2600.0, 520.0, 960.0);
                elev += (wall_n + wall_s) * 195.0;

                // Twin East-West flanking barrier ridges separating NW/SW and NE/SE with a contested side pass!
                let spur_w = gaussian_2d(x, z, 2800.0, half, 860.0, 440.0);
                let spur_e = gaussian_2d(x, z, map_f - 2800.0, half, 860.0, 440.0);
                elev += (spur_w + spur_e) * 175.0;

                // Four elevated corner-flank artillery plateaus overlooking the main approaches.
                let overlook = gaussian_2d(x, z, 3240.0, 1760.0, 420.0, 380.0)
                    + gaussian_2d(x, z, map_f - 3240.0, map_f - 1760.0, 420.0, 380.0)
                    + gaussian_2d(x, z, 3240.0, map_f - 1760.0, 420.0, 380.0)
                    + gaussian_2d(x, z, map_f - 3240.0, 1760.0, 420.0, 380.0);
                elev += overlook * 52.0;

                // Carve clean wide passable roads through the Central Canyon and outer North/South Gaps!
                let center_arena = gaussian_2d(x, z, half, half, 1100.0, 980.0).min(1.0);
                elev = elev * (1.0 - center_arena) + 34.0 * center_arena;

                let gap_n = gaussian_2d(x, z, half, 920.0, 920.0, 560.0).min(1.0);
                let gap_s = gaussian_2d(x, z, half, map_f - 920.0, 920.0, 560.0).min(1.0);
                let gap_w = gaussian_2d(x, z, 960.0, half, 560.0, 920.0).min(1.0);
                let gap_e = gaussian_2d(x, z, map_f - 960.0, half, 560.0, 920.0).min(1.0);
                let gap_flat = (gap_n + gap_s + gap_w + gap_e).min(1.0);
                elev = elev * (1.0 - gap_flat) + 36.0 * gap_flat;

                // Flatten all 4 symmetric base plateaus cleanly to 38 m!
                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 720.0, 720.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 38.0 * base_flat;

                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        let (passable, water_passable) = compute_passability_grids(w, h, &heights);

        let quad_mass: &[(i64, i64)] = &[
            // 4 starting base Mexes around corner spawn (1520, 1520)
            (1240, 1280),
            (1280, 1800),
            (1800, 1240),
            (1840, 1760),
            // 4 starting Mexes around mid-west 8P spawn (1160, 3920)
            (840, 3680),
            (840, 4180),
            (1440, 3680),
            (1440, 4200),
            // 3 outer pass Mexes (North Gap & West Gap)
            (2960, 880),
            (4360, 960),
            (920, 2960),
            // 3 highland expansion & overlook Mexes
            (960, 4640),
            (2680, 2640),
            (3600, 3600),
            // 2 contested Central Canyon Mexes
            (4520, 4560),
            (4720, 4960),
        ];
        let quad_hydro: &[(i64, i64)] = &[
            (1160, 2120), // Home plateau Hydro vent
            (3840, 960),  // Northern pass Hydro vent
        ];
        let quad_rocks: &[(i64, i64, i64)] = &[
            (2120, 1520, 75),
            (2200, 1600, 70),
            (1600, 2240, 75),
            (2960, 2960, 100),
            (3920, 3960, 115),
            (4400, 4720, 110),
            (4480, 1040, 95),
            (1040, 4200, 95),
        ];
        let quad_trees: &[(i64, i64)] = &[
            (960, 1520),
            (1020, 1600),
            (1520, 960),
            (1600, 1020),
            (2280, 1120),
            (2360, 1180),
            (1120, 2400),
            (1180, 2480),
        ];

        let (deposits, initial_props) = build_symmetric_resources_and_props(
            w,
            h,
            &passable,
            quad_mass,
            quad_hydro,
            quad_rocks,
            quad_trees,
        );

        Self {
            preset: MapPreset::HighlandGap,
            map_seed: 1337,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    /// Generate **Twin Archipelago** (10.24 km × 10.24 km 8-Player Island Chain & Central Atoll):
    /// - 8 lush base islands arranged around a grand ocean ring (4 West Team vs 4 East Team)
    /// - Sandy shallow causeways link adjacent islands & cardinal approaches into the rich Central Fortress Atoll
    /// - Wide deep-sea naval lanes for Frigates, Submarines, Air Transports, and amphibious assaults
    /// - 64 Mass deposits + 8 Hydro vents (4-way mirror symmetric)
    pub fn twin_archipelago() -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5;

        // 8 symmetric island spawns: even (0,2,4,6) on West arc, odd (1,3,5,7) on East arc!
        let spawn_pts: [(i64, i64); 8] = [
            (2240, 2240),
            (MAP_SIZE_M - 2240, MAP_SIZE_M - 2240),
            (2240, MAP_SIZE_M - 2240),
            (MAP_SIZE_M - 2240, 2240),
            (1480, 4080),
            (MAP_SIZE_M - 1480, MAP_SIZE_M - 4080),
            (1480, MAP_SIZE_M - 4080),
            (MAP_SIZE_M - 1480, 4080),
        ];

        // 2 extra North/South naval fortress islands for flanking & resource expansion!
        let ns_islands: [(f64, f64); 2] = [(half, 1480.0), (half, map_f - 1480.0)];

        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let adx = (x - half).abs();
                let adz = (z - half).abs();

                let mut land_mask = 0.0f64;

                // 1. All 8 main player base islands (broad ~1050 m dry plateaus).
                for &(sx, sz) in &spawn_pts {
                    let g = gaussian_2d(x, z, sx as f64, sz as f64, 980.0, 980.0);
                    let m = ((g - 0.16) / 0.34).clamp(0.0, 1.0);
                    land_mask = land_mask.max(m * m * (3.0 - 2.0 * m));
                }

                // 2. North & South strategic resource islands.
                for &(ix, iz) in &ns_islands {
                    let g = gaussian_2d(x, z, ix, iz, 780.0, 620.0);
                    let m = ((g - 0.18) / 0.34).clamp(0.0, 1.0);
                    land_mask = land_mask.max(m * m * (3.0 - 2.0 * m));
                }

                // 3. Rich Central Fortress Atoll around (5120, 5120)!
                let g_mid = gaussian_2d(x, z, half, half, 1380.0, 1380.0);
                let m_mid = ((g_mid - 0.18) / 0.34).clamp(0.0, 1.0);
                land_mask = land_mask.max(m_mid * m_mid * (3.0 - 2.0 * m_mid));

                // 4. Four diagonal sandy causeway bridges linking corner islands (0..3) directly into the Center Atoll,
                // plus West/East coastal land necks linking each team's 4 islands for land reinforcement!
                let d_diag = (adx - adz).abs() * 0.7071;
                let r_ctr = (adx * adx + adz * adz).sqrt();
                if r_ctr < 4300.0 {
                    let br_t = 1.0 - ((d_diag - 240.0) / 200.0).clamp(0.0, 1.0);
                    land_mask = land_mask.max(br_t * br_t * (3.0 - 2.0 * br_t));
                }
                // West/East side land bridge connecting (4 <-> 6) and (5 <-> 7) along the outer flanks.
                if adz < 1200.0 && (adx - 3640.0).abs() < 460.0 {
                    let s_t = 1.0 - (((adx - 3640.0).abs() - 220.0) / 220.0).clamp(0.0, 1.0);
                    land_mask = land_mask.max(s_t * s_t * (3.0 - 2.0 * s_t));
                }

                let rolling = 29.5
                    + 3.0 * ((adx * 0.0012).cos() * (adz * 0.0012).cos())
                    + 1.6 * ((adx * 0.0024).sin() * (adz * 0.0024).cos());
                let mut elev = 4.2 * (1.0 - land_mask) + rolling * land_mask;

                // Scenic central volcanic spirelets framing the Central Atoll crossroads.
                let atoll_spires = gaussian_2d(x, z, half - 760.0, half, 260.0, 260.0)
                    + gaussian_2d(x, z, half + 760.0, half, 260.0, 260.0)
                    + gaussian_2d(x, z, half, half - 760.0, 260.0, 260.0)
                    + gaussian_2d(x, z, half, half + 760.0, 260.0, 260.0);
                elev += atoll_spires * 95.0 * land_mask;

                // Flatten all 8 starting island plateaus cleanly to 31 m and center arena to 29 m!
                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 580.0, 580.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 31.0 * base_flat;

                let center_flat = gaussian_2d(x, z, half, half, 540.0, 540.0).min(1.0);
                elev = elev * (1.0 - center_flat) + 29.0 * center_flat;

                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        let (passable, water_passable) = compute_passability_grids(w, h, &heights);

        let quad_mass: &[(i64, i64)] = &[
            // 4 starting Mexes around corner island spawn (2240, 2240)
            (1960, 2000),
            (1960, 2480),
            (2520, 2000),
            (2520, 2480),
            // 4 starting Mexes around side island spawn (1480, 4080)
            (1200, 3840),
            (1200, 4320),
            (1760, 3840),
            (1760, 4320),
            // 2 island flank & causeway Mexes
            (1640, 3160),
            (3240, 3240),
            // 2 North/South naval fortress island Mexes
            (4760, 1400),
            (4960, 1680),
            // 4 contested Central Fortress Atoll Mexes!
            (4200, 4200),
            (4520, 4560),
            (4640, 4920),
            (4920, 4640),
        ];
        let quad_hydro: &[(i64, i64)] = &[
            (1840, 2680), // Home island Hydro vent
            (4360, 4880), // Central Atoll Hydro vent
        ];
        let quad_rocks: &[(i64, i64, i64)] = &[
            (2680, 2240, 75),
            (2240, 2680, 75),
            (1880, 4080, 80),
            (3600, 3600, 95),
            (4720, 4720, 115),
            (4960, 1520, 90),
        ];
        let quad_trees: &[(i64, i64)] = &[
            (1760, 2240),
            (2240, 1760),
            (1080, 4080),
            (1480, 3640),
            (4640, 1520),
            (4400, 4400),
        ];

        let (deposits, initial_props) = build_symmetric_resources_and_props(
            w,
            h,
            &passable,
            quad_mass,
            quad_hydro,
            quad_rocks,
            quad_trees,
        );

        Self {
            preset: MapPreset::TwinArchipelago,
            map_seed: 1337,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    /// Generate **Crater Ring** (10.24 km × 10.24 km 8-Player Volcanic Caldera Arena):
    /// - 8 elevated outer rim plateaus encircling a huge sunken ancient meteor caldera
    /// - Dramatic volcanic crater rim mountain barrier carved open by 8 wide symmetrical canyon ramps
    /// - Outer ring highway linking adjacent bases + massively rich central cauldron battlefield
    /// - 64 Mass deposits + 8 Hydro vents (pure dry high-speed land & air warfare)
    pub fn crater_ring() -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5;

        // 8 rim bases around the crater perimeter: even (0,2,4,6) West half, odd (1,3,5,7) East half!
        let spawn_pts: [(i64, i64); 8] = [
            (1840, 1840),
            (MAP_SIZE_M - 1840, MAP_SIZE_M - 1840),
            (1840, MAP_SIZE_M - 1840),
            (MAP_SIZE_M - 1840, 1840),
            (1200, 3960),
            (MAP_SIZE_M - 1200, MAP_SIZE_M - 3960),
            (1200, MAP_SIZE_M - 3960),
            (MAP_SIZE_M - 1200, 3960),
        ];

        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let dx = x - half;
                let dz = z - half;
                let adx = dx.abs();
                let adz = dz.abs();
                let r = (dx * dx + dz * dz).sqrt();
                let ang = dz.atan2(dx);

                // Elevated outer rim plateau (~44 m) sloping cleanly down into the central caldera bowl (~28 m).
                let rim_t = ((r - 1900.0) / 1400.0).clamp(0.0, 1.0);
                let rim_s = rim_t * rim_t * (3.0 - 2.0 * rim_t);
                let mut elev = 28.0 * (1.0 - rim_s) + 44.0 * rim_s
                    + 3.2 * ((adx * 0.00095).cos() * (adz * 0.00095).cos())
                    + 1.6 * ((adx * 0.0020).sin() * (adz * 0.0020).sin());

                // Circular volcanic mountain crater wall at r ≈ 2550 m, carved cleanly open by 8 wide radial passes!
                let ring_wall = (-((r - 2550.0) / 420.0).powi(2)).exp();
                // 8 symmetric radial valleys aligned with the 4 diagonals & 4 cardinals!
                let pass_mask = (0.5 - 0.5 * (ang * 8.0).cos()).powf(1.6);
                elev += ring_wall * pass_mask * 175.0;

                // Low rocky spires ringing the very outer map boundary for cinematic framing.
                let outer_r = (adx / half).max(adz / half);
                if outer_r > 0.89 {
                    let ot = ((outer_r - 0.89) / 0.11).clamp(0.0, 1.0);
                    elev += ot * ot * 82.0;
                }

                // Flatten the central caldera battle floor to 28 m and all 8 base plateaus cleanly to 42 m!
                let center_flat = gaussian_2d(x, z, half, half, 1300.0, 1300.0).min(1.0);
                elev = elev * (1.0 - center_flat) + 28.0 * center_flat;

                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 660.0, 660.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 42.0 * base_flat;

                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        let (passable, water_passable) = compute_passability_grids(w, h, &heights);

        let quad_mass: &[(i64, i64)] = &[
            // 4 starting Mexes around corner rim spawn (1840, 1840)
            (1560, 1600),
            (1600, 2120),
            (2120, 1560),
            (2160, 2080),
            // 4 starting Mexes around west rim 8P spawn (1200, 3960)
            (920, 3720),
            (920, 4240),
            (1480, 3720),
            (1520, 4240),
            // 3 outer rim highway expansions
            (3240, 1120),
            (4480, 1160),
            (1160, 2960),
            // 2 canyon ramp mouth Mexes
            (3160, 3160),
            (2880, 4880),
            // 3 massively rich central caldera bowl Mexes!
            (4160, 4160),
            (4560, 4640),
            (4840, 4960),
        ];
        let quad_hydro: &[(i64, i64)] = &[
            (1440, 2400), // Outer rim Hydro vent
            (4280, 4880), // Contested central caldera Hydro vent
        ];
        let quad_rocks: &[(i64, i64, i64)] = &[
            (2360, 1840, 80),
            (1840, 2360, 80),
            (1680, 3960, 85),
            (3520, 3520, 110),
            (4480, 4480, 125),
            (4880, 4440, 120),
        ];
        let quad_trees: &[(i64, i64)] = &[
            (1320, 1840),
            (1840, 1320),
            (840, 3960),
            (2760, 1160),
            (1160, 2760),
            (3960, 1160),
        ];

        let (deposits, initial_props) = build_symmetric_resources_and_props(
            w,
            h,
            &passable,
            quad_mass,
            quad_hydro,
            quad_rocks,
            quad_trees,
        );

        Self {
            preset: MapPreset::CraterRing,
            map_seed: 1337,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    /// Deterministic 4-way mirror-symmetric Procedural 10.24 km Map Generator (`ProcContinents`,
    /// `ProcArchipelago`, `ProcCanyons`, `ProcCrater`)!
    ///
    /// Guarantees for ANY `u64` seed:
    /// - Exact 4-way mirror symmetry across NW, SE, SW, NE quadrants (100% fair for 1v1, 2v2, 4P, 4v4, 8P, Survival)
    /// - Flat, dry passable starting plateaus under all 8 spawn points + passable land corridors to center
    /// - Exact 64 dry passable Mass deposits + 8 dry passable Hydrocarbon vents + symmetric Rock & Pine clusters
    pub fn procedural_symmetric(preset: MapPreset, map_seed: u64) -> Self {
        let w = TERRAIN_CELLS;
        let h = TERRAIN_CELLS;
        let stride = w + 1;
        let mut heights = vec![Fx::ZERO; stride * (h + 1)];

        let map_f = MAP_SIZE_M as f64;
        let half = map_f * 0.5;
        let mut rng = MapPrng::new(map_seed ^ ((preset as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)));

        // 1. Seeded symmetrical 8-player spawns (snapped to 40 m terrain grid)
        let (c_sx, c_sz, f_sx, f_sz) = match preset {
            MapPreset::ProcArchipelago => {
                let csx = rng.range_step(1920, 2400, 40);
                let csz = rng.range_step(1920, 2400, 40);
                let fsx = rng.range_step(1320, 1680, 40);
                let fsz = rng.range_step(3840, 4240, 40);
                (csx, csz, fsx, fsz)
            }
            MapPreset::ProcCrater => {
                let csx = rng.range_step(1480, 1880, 40);
                let csz = rng.range_step(1480, 1880, 40);
                let fsx = rng.range_step(1160, 1480, 40);
                let fsz = rng.range_step(3880, 4280, 40);
                (csx, csz, fsx, fsz)
            }
            _ => {
                let csx = rng.range_step(1440, 2000, 40);
                let csz = rng.range_step(1440, 2000, 40);
                let fsx = rng.range_step(1240, 1680, 40);
                let fsz = rng.range_step(3760, 4200, 40);
                (csx, csz, fsx, fsz)
            }
        };
        let spawn_pts: [(i64, i64); 8] = [
            (c_sx, c_sz),
            (MAP_SIZE_M - c_sx, MAP_SIZE_M - c_sz),
            (c_sx, MAP_SIZE_M - c_sz),
            (MAP_SIZE_M - c_sx, c_sz),
            (f_sx, f_sz),
            (MAP_SIZE_M - f_sx, MAP_SIZE_M - f_sz),
            (f_sx, MAP_SIZE_M - f_sz),
            (MAP_SIZE_M - f_sx, f_sz),
        ];

        // 2. Seeded mountain massifs / ridge walls inside the NW quadrant (mirrored 4-way!)
        struct Peak {
            ax: f64, // distance from center (0..half)
            az: f64,
            rx: f64,
            rz: f64,
            height: f64,
        }
        let peak_count = match preset {
            MapPreset::ProcCanyons => rng.range_usize(6, 9),
            MapPreset::ProcArchipelago => rng.range_usize(2, 4),
            _ => rng.range_usize(4, 7),
        };
        let mut peaks: Vec<Peak> = Vec::with_capacity(peak_count);
        for _ in 0..(peak_count * 4) {
            if peaks.len() >= peak_count {
                break;
            }
            let ax = rng.range_f64(700.0, 3400.0);
            let az = rng.range_f64(700.0, 3400.0);
            let px = half - ax;
            let pz = half - az;
            // Keep peaks clear of corner & flank spawns + central arena!
            let d_corner = ((px - c_sx as f64).powi(2) + (pz - c_sz as f64).powi(2)).sqrt();
            let d_flank = ((px - f_sx as f64).powi(2) + (pz - f_sz as f64).powi(2)).sqrt();
            let d_center = (ax * ax + az * az).sqrt();
            if d_corner < 950.0 || d_flank < 880.0 || d_center < 1150.0 {
                continue;
            }
            let rx = rng.range_f64(340.0, 680.0);
            let rz = rng.range_f64(340.0, 680.0);
            let height = match preset {
                MapPreset::ProcCanyons => rng.range_f64(140.0, 215.0),
                MapPreset::ProcArchipelago => rng.range_f64(70.0, 125.0),
                _ => rng.range_f64(110.0, 185.0),
            };
            peaks.push(Peak { ax, az, rx, rz, height });
        }

        // Seeded coastal harmonics & caldera parameters
        let coast_amp1 = rng.range_f64(0.025, 0.065);
        let coast_amp2 = rng.range_f64(0.015, 0.040);
        let coast_phase = rng.range_f64(0.0, std::f64::consts::TAU);
        let coast_base_r = rng.range_f64(0.82, 0.88);
        let bay_depth = rng.range_f64(0.0, 1.0); // >0.42 carves deeper N/S naval bays on ProcContinents!
        let atoll_r = rng.range_f64(1150.0, 1520.0);
        let ns_isle_z = rng.range_f64(1320.0, 1720.0);
        let caldera_r = rng.range_f64(2350.0, 2850.0);
        let caldera_w = rng.range_f64(420.0, 620.0);
        let noise_seed = map_seed.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x94D0_49BB_1331_11EB;

        // 3. Sculpt exact 4-way mirror-symmetric heightfield!
        for vz in 0..=h {
            for vx in 0..=w {
                let x = (vx as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let z = (vz as i64 * TERRAIN_CELL_SIZE_M) as f64;
                let adx = (x - half).abs();
                let adz = (z - half).abs();

                let fbm_broad = sym_fbm(adx / 1800.0, adz / 1800.0, noise_seed);
                let fbm_detail = sym_fbm(adx / 680.0, adz / 680.0, noise_seed ^ 0x55AA_33CC);

                let mut elev = match preset {
                    MapPreset::ProcContinents => {
                        let mut e = 31.0 + fbm_broad * 14.0 + fbm_detail * 5.0;
                        for pk in &peaks {
                            e += gaussian_2d(adx, adz, pk.ax, pk.az, pk.rx, pk.rz) * pk.height;
                        }
                        // Carve seeded ocean coastline & optional North/South naval bays!
                        let nx = adx / half;
                        let nz = adz / half;
                        let r_super = (nx.powi(4) + nz.powi(4)).powf(0.25);
                        let ang = adz.atan2(adx);
                        let wave = coast_amp1 * (ang * 4.0 + coast_phase).cos()
                            + coast_amp2 * (ang * 8.0).sin()
                            + fbm_broad * 0.045;
                        let ocean_t = ((r_super + wave - coast_base_r) / 0.13).clamp(0.0, 1.0);
                        let ocean_s = ocean_t * ocean_t * (3.0 - 2.0 * ocean_t);
                        e = e * (1.0 - ocean_s) + 4.5 * ocean_s;

                        if bay_depth > 0.42 {
                            // Deep North & South naval bays reaching toward the central bridge!
                            let bay = gaussian_2d(adx, adz, 0.0, 3450.0, 980.0, 1180.0);
                            let bay_t = ((bay - 0.14) / 0.36).clamp(0.0, 1.0);
                            let bay_s = bay_t * bay_t * (3.0 - 2.0 * bay_t);
                            e = e * (1.0 - bay_s) + 5.5 * bay_s;
                        }
                        e
                    }
                    MapPreset::ProcArchipelago => {
                        let mut land_mask = 0.0f64;
                        // Base islands under all 8 spawns
                        for &(sx, sz) in &spawn_pts {
                            let g = gaussian_2d(x, z, sx as f64, sz as f64, 960.0, 960.0);
                            let m = ((g + fbm_detail * 0.08 - 0.16) / 0.32).clamp(0.0, 1.0);
                            land_mask = land_mask.max(m * m * (3.0 - 2.0 * m));
                        }
                        // Seeded North/South strategic islands
                        let g_ns = gaussian_2d(adx, adz, 0.0, half - ns_isle_z, 840.0, 680.0);
                        let m_ns = ((g_ns + fbm_detail * 0.06 - 0.16) / 0.32).clamp(0.0, 1.0);
                        land_mask = land_mask.max(m_ns * m_ns * (3.0 - 2.0 * m_ns));
                        // Seeded central fortress atoll
                        let g_mid = gaussian_2d(adx, adz, 0.0, 0.0, atoll_r, atoll_r);
                        let m_mid = ((g_mid + fbm_detail * 0.07 - 0.16) / 0.32).clamp(0.0, 1.0);
                        land_mask = land_mask.max(m_mid * m_mid * (3.0 - 2.0 * m_mid));

                        // Shallow dry sandy causeways linking corner spawns -> center & corner -> flank
                        let cw_sym = dist_to_segment(
                            half - adx,
                            half - adz,
                            c_sx as f64,
                            c_sz as f64,
                            half,
                            half,
                        );
                        let cw_sym2 = dist_to_segment(
                            half - adx,
                            half - adz,
                            c_sx as f64,
                            c_sz as f64,
                            f_sx as f64,
                            f_sz as f64,
                        );
                        let cws1 = (1.0 - ((cw_sym - 220.0) / 160.0).clamp(0.0, 1.0)) * 0.72;
                        let cws2 = (1.0 - ((cw_sym2 - 200.0) / 140.0).clamp(0.0, 1.0)) * 0.72;
                        land_mask = land_mask.max(cws1).max(cws2);

                        let mut e = 5.0 + land_mask * (27.5 + fbm_broad * 6.5 + fbm_detail * 3.0);
                        for pk in &peaks {
                            if land_mask > 0.78 {
                                e += gaussian_2d(adx, adz, pk.ax, pk.az, pk.rx * 0.75, pk.rz * 0.75)
                                    * pk.height
                                    * land_mask;
                            }
                        }
                        e
                    }
                    MapPreset::ProcCanyons => {
                        let mut e = 36.0 + fbm_broad * 14.0 + fbm_detail * 6.0;
                        for pk in &peaks {
                            e += gaussian_2d(adx, adz, pk.ax, pk.az, pk.rx, pk.rz) * pk.height;
                        }
                        e
                    }
                    MapPreset::ProcCrater => {
                        let r = (adx * adx + adz * adz).sqrt();
                        let rim_d = (r - caldera_r) / caldera_w;
                        let rim = (-rim_d * rim_d).exp();
                        let ang = adz.atan2(adx);
                        // Carve diagonal & cardinal passable breach canyons through the volcanic rim!
                        let breach_diag = ((ang - std::f64::consts::FRAC_PI_4).abs() / 0.24).clamp(0.0, 1.0);
                        let breach_card = (ang.min(std::f64::consts::FRAC_PI_2 - ang) / 0.20).clamp(0.0, 1.0);
                        let rim_cut = breach_diag.min(breach_card);
                        let mut e = 30.0
                            + fbm_broad * 10.0
                            + fbm_detail * 4.5
                            + rim * (125.0 + fbm_broad * 35.0) * rim_cut;
                        for pk in &peaks {
                            e += gaussian_2d(adx, adz, pk.ax, pk.az, pk.rx * 0.8, pk.rz * 0.8)
                                * (pk.height * 0.65);
                        }
                        e
                    }
                    _ => 30.0,
                };

                // Carve guaranteed smooth passable roads from NW corner spawn -> center & NW corner -> flank spawn!
                let sx_m = half - adx;
                let sz_m = half - adz;
                let d_road_mid = dist_to_segment(sx_m, sz_m, c_sx as f64, c_sz as f64, half, half);
                let road_mid_t = (1.0 - ((d_road_mid - 230.0) / 220.0).clamp(0.0, 1.0)).powi(2);
                let d_road_flk =
                    dist_to_segment(sx_m, sz_m, c_sx as f64, c_sz as f64, f_sx as f64, f_sz as f64);
                let road_flk_t = (1.0 - ((d_road_flk - 200.0) / 180.0).clamp(0.0, 1.0)).powi(2);
                let road_flat = road_mid_t.max(road_flk_t);
                if preset != MapPreset::ProcArchipelago {
                    let road_h = 31.0;
                    elev = elev * (1.0 - road_flat * 0.88) + road_h * (road_flat * 0.88);
                }

                // Flatten contested central arena around (5120, 5120)
                let center_flat = gaussian_2d(x, z, half, half, 920.0, 920.0).min(1.0);
                elev = elev * (1.0 - center_flat) + 30.0 * center_flat;

                // Flatten all 8 symmetric starting base plateaus cleanly to 33 m!
                let mut base_flat = 0.0f64;
                for &(sx, sz) in &spawn_pts {
                    base_flat += gaussian_2d(x, z, sx as f64, sz as f64, 680.0, 680.0);
                }
                let base_flat = base_flat.min(1.0);
                elev = elev * (1.0 - base_flat) + 33.0 * base_flat;

                let quantized = (elev * 16.0).round() as i64;
                heights[vz * stride + vx] = Fx::from_ratio(quantized, 16);
            }
        }

        let (passable, water_passable) = compute_passability_grids(w, h, &heights);

        let is_dry_flat = |px: i64, pz: i64| -> bool {
            if px < 320 || pz < 320 || px > (MAP_SIZE_M / 2 - 120) || pz > (MAP_SIZE_M / 2 - 120) {
                return false;
            }
            let cx = (px as usize / TERRAIN_CELL_SIZE_M as usize).min(w - 1);
            let cz = (pz as usize / TERRAIN_CELL_SIZE_M as usize).min(h - 1);
            if !passable[cz * w + cx] {
                return false;
            }
            for dz in -1i32..=1 {
                for dx in -1i32..=1 {
                    let nx = (cx as i32 + dx).clamp(0, w as i32 - 1) as usize;
                    let nz = (cz as i32 + dz).clamp(0, h as i32 - 1) as usize;
                    if !passable[nz * w + nx] {
                        return false;
                    }
                }
            }
            heights[cz * stride + cx] >= Fx::from_int(22)
        };

        // 4. Guaranteed fair 16 Mass + 2 Hydro per quadrant (64 Mass + 8 Hydro total!)
        let mut quad_mass: Vec<(i64, i64)> = Vec::with_capacity(16);
        let mut quad_hydro: Vec<(i64, i64)> = Vec::with_capacity(2);

        // 4 tight home Mexes around corner spawn + 4 tight home Mexes around flank spawn
        for &(ox, oz) in &[(-280i64, -240i64), (-240, 280), (280, -240), (280, 240)] {
            quad_mass.push(((c_sx + ox).clamp(400, 4800), (c_sz + oz).clamp(400, 4800)));
        }
        for &(ox, oz) in &[(-280i64, -240i64), (-280, 240), (280, -220), (280, 260)] {
            quad_mass.push(((f_sx + ox).clamp(400, 4800), (f_sz + oz).clamp(400, 4800)));
        }
        // Home Hydrocarbon vent beside corner spawn
        quad_hydro.push(((c_sx - 320).clamp(440, 4600), (c_sz + 440).clamp(440, 4600)));

        // Sample 8 expansion/mid/center Mexes on guaranteed dry flat passable cells!
        let min_sep_sq = 320i64 * 320;
        let try_add_spot = |list: &mut Vec<(i64, i64)>, px: i64, pz: i64| -> bool {
            if !is_dry_flat(px, pz) {
                return false;
            }
            for &(ex, ez) in list.iter().chain(quad_hydro.iter()) {
                let d2 = (px - ex) * (px - ex) + (pz - ez) * (pz - ez);
                if d2 < min_sep_sq {
                    return false;
                }
            }
            for &(sx, sz) in &[spawn_pts[0], spawn_pts[4]] {
                let d2 = (px - sx) * (px - sx) + (pz - sz) * (pz - sz);
                if d2 < 240 * 240 {
                    return false;
                }
            }
            list.push((px, pz));
            true
        };

        // 2 contested center-arena Mexes first
        for _ in 0..80 {
            if quad_mass.len() >= 10 {
                break;
            }
            let px = rng.range_step(4160, 4880, 40);
            let pz = rng.range_step(4160, 4880, 40);
            try_add_spot(&mut quad_mass, px, pz);
        }
        // 6 seeded mid-map / wing expansion Mexes
        for _ in 0..400 {
            if quad_mass.len() >= 16 {
                break;
            }
            let px = rng.range_step(720, 4840, 40);
            let pz = rng.range_step(720, 4840, 40);
            try_add_spot(&mut quad_mass, px, pz);
        }
        // Deterministic fallback along the guaranteed dry highway -> center if any slot remains
        let mut fb_step = 0i64;
        while quad_mass.len() < 16 {
            let t = ((fb_step % 12) + 1) as f64 / 13.0;
            let px = (((c_sx as f64 * (1.0 - t) + half * t) / 40.0).round() as i64 * 40)
                .clamp(400, 4920);
            let pz = (((c_sz as f64 * (1.0 - t) + half * t) / 40.0).round() as i64 * 40
                + ((fb_step / 12) % 3 - 1) * 120)
                .clamp(400, 4920);
            if is_dry_flat(px, pz) {
                quad_mass.push((px, pz));
            } else {
                quad_mass.push((4680 - (fb_step * 40) % 600, 4680 - (fb_step * 80) % 600));
            }
            fb_step += 1;
        }

        // 2nd expansion Hydrocarbon vent in NW quadrant
        for _ in 0..240 {
            if quad_hydro.len() >= 2 {
                break;
            }
            let px = rng.range_step(1800, 4600, 40);
            let pz = rng.range_step(1000, 4600, 40);
            if is_dry_flat(px, pz)
                && quad_mass
                    .iter()
                    .all(|&(mx, mz)| (px - mx).pow(2) + (pz - mz).pow(2) >= 240 * 240)
            {
                quad_hydro.push((px, pz));
            }
        }
        if quad_hydro.len() < 2 {
            quad_hydro.push((4520, 4520));
        }

        // 5. Seeded symmetric Rocks & Pine groves on dry passable land
        let mut quad_rocks: Vec<(i64, i64, i64)> = Vec::with_capacity(12);
        for _ in 0..140 {
            if quad_rocks.len() >= 12 {
                break;
            }
            let px = rng.range_step(800, 4880, 40);
            let pz = rng.range_step(800, 4880, 40);
            if is_dry_flat(px, pz)
                && (px - c_sx).pow(2) + (pz - c_sz).pow(2) > 360 * 360
                && (px - f_sx).pow(2) + (pz - f_sz).pow(2) > 360 * 360
            {
                let mass = rng.range_step(70, 130, 5);
                quad_rocks.push((px, pz, mass));
            }
        }
        let mut quad_trees: Vec<(i64, i64)> = Vec::with_capacity(20);
        for _ in 0..180 {
            if quad_trees.len() >= 20 {
                break;
            }
            let px = rng.range_step(760, 4840, 40);
            let pz = rng.range_step(760, 4840, 40);
            if is_dry_flat(px, pz)
                && (px - c_sx).pow(2) + (pz - c_sz).pow(2) > 420 * 420
                && (px - f_sx).pow(2) + (pz - f_sz).pow(2) > 420 * 420
            {
                quad_trees.push((px, pz));
            }
        }

        let (deposits, initial_props) = build_symmetric_resources_and_props(
            w,
            h,
            &passable,
            &quad_mass,
            &quad_hydro,
            &quad_rocks,
            &quad_trees,
        );

        Self {
            preset,
            map_seed,
            width_cells: w,
            height_cells: h,
            cell_size_m: TERRAIN_CELL_SIZE_M,
            heights,
            passable,
            water_passable,
            deposits,
            initial_props,
            spawns: std::array::from_fn(|k| Vec2Fx::from_ints(spawn_pts[k].0, spawn_pts[k].1)),
        }
    }

    pub fn has_navigable_water(&self) -> bool {
        self.water_passable.iter().any(|&w| w)
    }

    #[inline]
    pub fn map_width_m(&self) -> i64 {
        self.width_cells as i64 * self.cell_size_m
    }

    #[inline]
    pub fn map_height_m(&self) -> i64 {
        self.height_cells as i64 * self.cell_size_m
    }

    #[inline]
    pub fn vertex_height(&self, vx: usize, vz: usize) -> Fx {
        let stride = self.width_cells + 1;
        self.heights[vz.min(self.height_cells) * stride + vx.min(self.width_cells)]
    }

    #[inline]
    pub fn pos_to_cell(&self, pos: Vec2Fx) -> (usize, usize) {
        let cx = (pos.x.floor_int() / self.cell_size_m).clamp(0, (self.width_cells - 1) as i64) as usize;
        let cz = (pos.z.floor_int() / self.cell_size_m).clamp(0, (self.height_cells - 1) as i64) as usize;
        (cx, cz)
    }

    #[inline]
    pub fn cell_center(&self, cx: usize, cz: usize) -> Vec2Fx {
        let half = self.cell_size_m / 2;
        Vec2Fx::from_ints(
            cx as i64 * self.cell_size_m + half,
            cz as i64 * self.cell_size_m + half,
        )
    }

    #[inline]
    pub fn is_cell_passable(&self, cx: usize, cz: usize) -> bool {
        cx < self.width_cells && cz < self.height_cells && self.passable[cz * self.width_cells + cx]
    }

    #[inline]
    pub fn is_cell_water_passable(&self, cx: usize, cz: usize) -> bool {
        cx < self.width_cells
            && cz < self.height_cells
            && self.water_passable[cz * self.width_cells + cx]
    }

    #[inline]
    pub fn is_cell_navigable(&self, domain: NavDomain, cx: usize, cz: usize) -> bool {
        match domain {
            NavDomain::Land => self.is_cell_passable(cx, cz),
            NavDomain::Naval => self.is_cell_water_passable(cx, cz),
        }
    }

    #[inline]
    pub fn is_pos_passable(&self, pos: Vec2Fx) -> bool {
        let (cx, cz) = self.pos_to_cell(pos);
        self.is_cell_passable(cx, cz)
    }

    #[inline]
    pub fn is_pos_water_passable(&self, pos: Vec2Fx) -> bool {
        let (cx, cz) = self.pos_to_cell(pos);
        self.is_cell_water_passable(cx, cz)
    }

    #[inline]
    pub fn is_pos_navigable(&self, domain: NavDomain, pos: Vec2Fx) -> bool {
        let (cx, cz) = self.pos_to_cell(pos);
        self.is_cell_navigable(domain, cx, cz)
    }

    /// Find the closest deposit of `kind` within `max_dist` meters of `pos`.
    pub fn find_deposit_near(&self, kind: DepositKind, pos: Vec2Fx, max_dist: Fx) -> Option<ResourceDeposit> {
        let max_sq = (max_dist.0 as u128) * (max_dist.0 as u128);
        let mut best: Option<(u128, ResourceDeposit)> = None;
        for &dep in &self.deposits {
            if dep.kind != kind {
                continue;
            }
            let d_sq = (dep.pos - pos).length_sq_raw();
            if d_sq <= max_sq && best.map_or(true, |b| d_sq < b.0) {
                best = Some((d_sq, dep));
            }
        }
        best.map(|b| b.1)
    }

    /// Deterministic bilinear height interpolation in fixed-point meters.
    pub fn sample_height(&self, pos: Vec2Fx) -> Fx {
        let cs = Fx::from_int(self.cell_size_m);
        let max_x = Fx::from_int(self.map_width_m()) - Fx::ONE;
        let max_z = Fx::from_int(self.map_height_m()) - Fx::ONE;
        let px = pos.x.clamp(Fx::ZERO, max_x);
        let pz = pos.z.clamp(Fx::ZERO, max_z);

        let gx = (px.floor_int() / self.cell_size_m).clamp(0, (self.width_cells - 1) as i64) as usize;
        let gz = (pz.floor_int() / self.cell_size_m).clamp(0, (self.height_cells - 1) as i64) as usize;

        let tx = (px - Fx::from_int(gx as i64 * self.cell_size_m)) / cs;
        let tz = (pz - Fx::from_int(gz as i64 * self.cell_size_m)) / cs;

        let h00 = self.vertex_height(gx, gz);
        let h10 = self.vertex_height(gx + 1, gz);
        let h01 = self.vertex_height(gx, gz + 1);
        let h11 = self.vertex_height(gx + 1, gz + 1);

        let h0 = h00 + (h10 - h00) * tx;
        let h1 = h01 + (h11 - h01) * tx;
        h0 + (h1 - h0) * tz
    }

    /// Fast floating-point height lookup for rendering and camera raycasting only.
    pub fn sample_height_f32(&self, x: f32, z: f32) -> f32 {
        let cs = self.cell_size_m as f32;
        let max_x = self.map_width_m() as f32 - 0.01;
        let max_z = self.map_height_m() as f32 - 0.01;
        let px = x.clamp(0.0, max_x);
        let pz = z.clamp(0.0, max_z);

        let gx = ((px / cs).floor() as usize).min(self.width_cells - 1);
        let gz = ((pz / cs).floor() as usize).min(self.height_cells - 1);
        let tx = (px / cs) - gx as f32;
        let tz = (pz / cs) - gz as f32;

        let h00 = self.vertex_height(gx, gz).to_f32();
        let h10 = self.vertex_height(gx + 1, gz).to_f32();
        let h01 = self.vertex_height(gx, gz + 1).to_f32();
        let h11 = self.vertex_height(gx + 1, gz + 1).to_f32();

        let h0 = h00 + (h10 - h00) * tx;
        let h1 = h01 + (h11 - h01) * tx;
        h0 + (h1 - h0) * tz
    }

    /// Find the nearest passable land cell to `(start_x, start_z)` via deterministic spiral search.
    pub fn nearest_passable_cell(&self, start_x: usize, start_z: usize) -> (usize, usize) {
        self.nearest_navigable_cell(NavDomain::Land, start_x, start_z)
    }

    /// Find the nearest navigable cell for `domain` (`Land` or `Naval`) via deterministic spiral search.
    pub fn nearest_navigable_cell(
        &self,
        domain: NavDomain,
        start_x: usize,
        start_z: usize,
    ) -> (usize, usize) {
        if self.is_cell_navigable(domain, start_x, start_z) {
            return (start_x, start_z);
        }
        let max_r = self.width_cells.max(self.height_cells) as i32;
        for r in 1..max_r {
            for dz in -r..=r {
                for dx in -r..=r {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let nx = start_x as i32 + dx;
                    let nz = start_z as i32 + dz;
                    if nx >= 0
                        && nz >= 0
                        && (nx as usize) < self.width_cells
                        && (nz as usize) < self.height_cells
                        && self.is_cell_navigable(domain, nx as usize, nz as usize)
                    {
                        return (nx as usize, nz as usize);
                    }
                }
            }
        }
        (self.width_cells / 2, self.height_cells / 2)
    }
}

#[inline]
fn gaussian_2d(x: f64, z: f64, cx: f64, cz: f64, rx: f64, rz: f64) -> f64 {
    let dx = (x - cx) / rx;
    let dz = (z - cz) / rz;
    (-(dx * dx + dz * dz)).exp()
}

/// Deterministic SplitMix64 PRNG for repeatable cross-platform procedural map generation.
struct MapPrng(u64);
impl MapPrng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / ((1u64 << 53) as f64)
    }

    fn range_f64(&mut self, lo: f64, hi: f64) -> f64 {
        lo + self.next_f64() * (hi - lo)
    }

    fn range_usize(&mut self, lo: usize, hi_inclusive: usize) -> usize {
        if hi_inclusive <= lo {
            return lo;
        }
        lo + (self.next_u64() as usize) % (hi_inclusive - lo + 1)
    }

    fn range_step(&mut self, lo: i64, hi: i64, step: i64) -> i64 {
        let count = ((hi - lo) / step).max(0) as u64 + 1;
        lo + ((self.next_u64() % count) as i64) * step
    }
}

#[inline]
fn hash_grid_2d(ix: i64, iz: i64, seed: u64) -> f64 {
    let mut h = (ix as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (iz as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ seed;
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^= h >> 31;
    (((h >> 11) as f64) / ((1u64 << 53) as f64)) * 2.0 - 1.0
}

fn value_noise_2d(x: f64, z: f64, seed: u64) -> f64 {
    let ix = x.floor() as i64;
    let iz = z.floor() as i64;
    let fx = x - ix as f64;
    let fz = z - iz as f64;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let n00 = hash_grid_2d(ix, iz, seed);
    let n10 = hash_grid_2d(ix + 1, iz, seed);
    let n01 = hash_grid_2d(ix, iz + 1, seed);
    let n11 = hash_grid_2d(ix + 1, iz + 1, seed);
    let nx0 = n00 + (n10 - n00) * ux;
    let nx1 = n01 + (n11 - n01) * ux;
    nx0 + (nx1 - nx0) * uz
}

/// 3-octave smooth FBM evaluated on mirror-symmetric coordinates `(adx, adz)`.
fn sym_fbm(x: f64, z: f64, seed: u64) -> f64 {
    value_noise_2d(x, z, seed) * 0.58
        + value_noise_2d(x * 2.05, z * 2.05, seed.wrapping_add(17)) * 0.28
        + value_noise_2d(x * 4.1, z * 4.1, seed.wrapping_add(53)) * 0.14
}

fn dist_to_segment(px: f64, pz: f64, ax: f64, az: f64, bx: f64, bz: f64) -> f64 {
    let abx = bx - ax;
    let abz = bz - az;
    let len_sq = abx * abx + abz * abz;
    if len_sq <= 1e-6 {
        return ((px - ax).powi(2) + (pz - az).powi(2)).sqrt();
    }
    let t = (((px - ax) * abx + (pz - az) * abz) / len_sq).clamp(0.0, 1.0);
    let cx = ax + abx * t;
    let cz = az + abz * t;
    ((px - cx).powi(2) + (pz - cz).powi(2)).sqrt()
}

fn compute_passability_grids(w: usize, h: usize, heights: &[Fx]) -> (Vec<bool>, Vec<bool>) {
    let stride = w + 1;
    let mut passable = vec![true; w * h];
    let mut water_passable = vec![false; w * h];
    let max_slope = Fx::from_int(MAX_PASSABLE_SLOPE_M);
    let min_land_h = Fx::from_ratio(185, 10);
    let max_naval_floor_h = Fx::from_ratio(172, 10);
    for cz in 0..h {
        for cx in 0..w {
            let h00 = heights[cz * stride + cx];
            let h10 = heights[cz * stride + (cx + 1)];
            let h01 = heights[(cz + 1) * stride + cx];
            let h11 = heights[(cz + 1) * stride + (cx + 1)];
            let min_h = h00.min(h10).min(h01).min(h11);
            let max_h = h00.max(h10).max(h01).max(h11);
            let is_border = cx == 0 || cz == 0 || cx == w - 1 || cz == h - 1;
            passable[cz * w + cx] =
                !is_border && min_h >= min_land_h && (max_h - min_h) <= max_slope;
            water_passable[cz * w + cx] = !is_border && max_h <= max_naval_floor_h;
        }
    }
    (passable, water_passable)
}

fn build_symmetric_resources_and_props(
    w: usize,
    h: usize,
    passable: &[bool],
    quad_mass: &[(i64, i64)],
    quad_hydro: &[(i64, i64)],
    quad_rocks: &[(i64, i64, i64)],
    quad_trees: &[(i64, i64)],
) -> (Vec<ResourceDeposit>, Vec<ReclaimProp>) {
    let mut deposits = Vec::new();
    let mut next_id = 1u16;
    for &(x, z) in quad_mass {
        for (px, pz) in [
            (x, z),
            (MAP_SIZE_M - x, MAP_SIZE_M - z),
            (x, MAP_SIZE_M - z),
            (MAP_SIZE_M - x, z),
        ] {
            deposits.push(ResourceDeposit {
                id: next_id,
                kind: DepositKind::Mass,
                pos: Vec2Fx::from_ints(px, pz),
            });
            next_id += 1;
        }
    }
    for &(x, z) in quad_hydro {
        for (px, pz) in [
            (x, z),
            (MAP_SIZE_M - x, MAP_SIZE_M - z),
            (x, MAP_SIZE_M - z),
            (MAP_SIZE_M - x, z),
        ] {
            deposits.push(ResourceDeposit {
                id: next_id,
                kind: DepositKind::Hydro,
                pos: Vec2Fx::from_ints(px, pz),
            });
            next_id += 1;
        }
    }

    let mut initial_props = Vec::new();
    let mut prop_id = 1u32;
    for &(x, z, mass) in quad_rocks {
        for (px, pz) in [
            (x, z),
            (MAP_SIZE_M - x, MAP_SIZE_M - z),
            (x, MAP_SIZE_M - z),
            (MAP_SIZE_M - x, z),
        ] {
            let pos = Vec2Fx::from_ints(px, pz);
            if passable[(pz as usize / TERRAIN_CELL_SIZE_M as usize).min(h - 1) * w
                + (px as usize / TERRAIN_CELL_SIZE_M as usize).min(w - 1)]
            {
                initial_props.push(ReclaimProp {
                    id: prop_id,
                    kind: PropKind::Rock,
                    pos,
                    mass_left: Fx::from_int(mass),
                    energy_left: Fx::ZERO,
                });
                prop_id += 1;
            }
        }
    }
    for &(x, z) in quad_trees {
        for (px, pz) in [
            (x, z),
            (MAP_SIZE_M - x, MAP_SIZE_M - z),
            (x, MAP_SIZE_M - z),
            (MAP_SIZE_M - x, z),
        ] {
            let pos = Vec2Fx::from_ints(px, pz);
            if passable[(pz as usize / TERRAIN_CELL_SIZE_M as usize).min(h - 1) * w
                + (px as usize / TERRAIN_CELL_SIZE_M as usize).min(w - 1)]
            {
                initial_props.push(ReclaimProp {
                    id: prop_id,
                    kind: PropKind::Tree,
                    pos,
                    mass_left: Fx::from_int(6),
                    energy_left: Fx::from_int(50),
                });
                prop_id += 1;
            }
        }
    }
    (deposits, initial_props)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twin_pass_is_symmetric_and_has_cliffs_and_passes() {
        let map = TerrainMap::twin_pass();
        assert_eq!(map.map_width_m(), 10_240);
        assert_eq!(map.deposits.len(), 72); // 64 Mass + 8 Hydro across 4 symmetric quadrants
        // All 8 player spawns and all 72 deposits must be dry (> 21 m) and passable!
        for s in map.spawns {
            assert!(map.is_pos_passable(s));
            assert!(map.sample_height(s) > Fx::from_int(21));
        }
        for dep in &map.deposits {
            assert!(
                map.sample_height(dep.pos) > Fx::from_int(21),
                "Deposit {:?} at {:?} should be dry on the island",
                dep.kind,
                dep.pos
            );
            assert!(map.is_pos_passable(dep.pos));
        }
        // Outer ocean corners must be submerged below water level (19.2 m) and impassable!
        let ocean_corner = Vec2Fx::from_ints(120, 120);
        assert!(map.sample_height(ocean_corner) < Fx::from_int(16));
        assert!(!map.is_pos_passable(ocean_corner));
        // Center crossroads arena must be dry & passable, while massif peaks must be impassable cliffs.
        let center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);
        assert!(map.is_pos_passable(center));
        assert!(map.sample_height(center) > Fx::from_int(25));
        let impassable_count = map.passable.iter().filter(|&&p| !p).count();
        assert!(impassable_count > 500, "Expected impassable ocean & mountain cliffs on Quad Pass Island");
    }

    #[test]
    fn all_five_map_presets_are_symmetric_and_valid() {
        for preset in MapPreset::ALL {
            let map = TerrainMap::from_preset(preset);
            assert_eq!(map.preset, preset);
            assert_eq!(map.map_width_m(), 10_240);
            assert_eq!(map.deposits.len(), 72, "Map {:?} must have 64 Mass + 8 Hydro", preset);
            for s in map.spawns {
                assert!(map.is_pos_passable(s), "Spawn {:?} on {:?} must be passable", s, preset);
                assert!(map.sample_height(s) > Fx::from_int(22));
            }
            for dep in &map.deposits {
                assert!(
                    map.is_pos_passable(dep.pos),
                    "Deposit {:?} at {:?} on {:?} must be dry & passable (h={:?})",
                    dep.kind,
                    dep.pos,
                    preset,
                    map.sample_height(dep.pos)
                );
            }
            let center = Vec2Fx::from_ints(MAP_SIZE_M / 2, MAP_SIZE_M / 2);
            assert!(map.is_pos_passable(center), "Center on {:?} must be passable", preset);
            match preset {
                MapPreset::QuadIsland
                | MapPreset::NavalStraits
                | MapPreset::TwinArchipelago
                | MapPreset::ProcContinents
                | MapPreset::ProcArchipelago => {
                    assert!(map.has_navigable_water(), "{:?} must have navigable ocean", preset);
                    let water_cells = map.water_passable.iter().filter(|&&w| w).count();
                    assert!(water_cells > 4_000, "{:?} should have expansive navigable ocean ({})", preset, water_cells);
                }
                MapPreset::HighlandGap
                | MapPreset::CraterRing
                | MapPreset::ProcCanyons
                | MapPreset::ProcCrater => {
                    assert!(!map.has_navigable_water(), "{:?} is a pure dry highland/caldera map", preset);
                }
            }
        }
    }

    #[test]
    fn procedural_maps_are_deterministic_symmetric_and_varied_across_seeds() {
        for preset in [
            MapPreset::ProcContinents,
            MapPreset::ProcArchipelago,
            MapPreset::ProcCanyons,
            MapPreset::ProcCrater,
        ] {
            let m1a = TerrainMap::from_preset_seeded(preset, 1001);
            let m1b = TerrainMap::from_preset_seeded(preset, 1001);
            let m2 = TerrainMap::from_preset_seeded(preset, 987654);

            // Bit-identical determinism for same seed
            assert_eq!(m1a.heights, m1b.heights);
            assert_eq!(m1a.spawns, m1b.spawns);
            // Distinct terrain for different seeds
            assert_ne!(m1a.heights, m2.heights, "Different seeds must generate different terrain for {:?}", preset);

            // Exact 4-way mirror symmetry on every vertex!
            let stride = TERRAIN_CELLS + 1;
            for vz in 0..=TERRAIN_CELLS {
                for vx in 0..=TERRAIN_CELLS {
                    let h_nw = m2.heights[vz * stride + vx];
                    let h_se = m2.heights[(TERRAIN_CELLS - vz) * stride + (TERRAIN_CELLS - vx)];
                    let h_sw = m2.heights[(TERRAIN_CELLS - vz) * stride + vx];
                    let h_ne = m2.heights[vz * stride + (TERRAIN_CELLS - vx)];
                    assert_eq!(h_nw, h_se);
                    assert_eq!(h_nw, h_sw);
                    assert_eq!(h_nw, h_ne);
                }
            }
            assert_eq!(m2.deposits.len(), 72);
            for s in m2.spawns {
                assert!(m2.is_pos_passable(s));
            }
            for d in &m2.deposits {
                assert!(m2.is_pos_passable(d.pos));
            }
        }
    }
}
