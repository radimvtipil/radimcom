use sim_core::{
    AiDifficulty, AiPersonality, Faction, GameMode, MapPreset, SimWorld, SkirmishAi,
    DEFAULT_MAP_SIZE_M, MAX_PLAYERS, SIM_HZ,
};
use std::time::Instant;

fn run_balance_benchmark() {
    let ticks = 18_000usize; // 30 minutes @ 10 Hz per match
    let rotations: [[Faction; 4]; 4] = [
        [Faction::Uef, Faction::Cybran, Faction::Aeon, Faction::Seraphim],
        [Faction::Cybran, Faction::Aeon, Faction::Seraphim, Faction::Uef],
        [Faction::Aeon, Faction::Seraphim, Faction::Uef, Faction::Cybran],
        [Faction::Seraphim, Faction::Uef, Faction::Cybran, Faction::Aeon],
    ];
    let mut sum_score = [0u64; 4];
    let mut sum_mass = [0f64; 4];
    let mut sum_kills = [0u64; 4];
    let mut sum_exps = [0u64; 4];
    let mut wins = [0u32; 4];

    println!("=== Radim Commander 4-Faction Hard AI Balance Benchmark (4 rotated 30-min FFA matches) ===");
    for (m_idx, rot) in rotations.iter().enumerate() {
        let mut world = SimWorld::with_map_seeded(MapPreset::QuadIsland, 1337, 1000 + m_idx as u64);
        let mut facs = [Faction::Uef; MAX_PLAYERS];
        for s in 0..4 {
            facs[s] = rot[s];
        }
        world.set_factions(facs);
        world.spawn_skirmish_mode(GameMode::FreeForAll4P);
        let mut ais: Vec<SkirmishAi> = (0..4)
            .map(|t| SkirmishAi::with_personality(t, AiDifficulty::Hard, AiPersonality::Balanced))
            .collect();
        for _ in 0..ticks {
            for ai in &mut ais {
                for cmd in ai.think(&world) {
                    world.enqueue_command(cmd);
                }
            }
            world.step();
            world.explosions.clear();
            world.fire_events.clear();
            world.build_complete_events.clear();
            if world.winner.is_some() {
                break;
            }
        }
        let mut best_slot = 0usize;
        let mut best_sc = 0u32;
        for s in 0..4 {
            let sc = world.player_score(s);
            let f_idx = rot[s] as usize;
            sum_score[f_idx] += sc as u64;
            sum_mass[f_idx] += world.stats[s].mass_produced.to_f32() as f64;
            sum_kills[f_idx] += world.stats[s].kills as u64;
            sum_exps[f_idx] += world.stats[s].experimentals_built as u64;
            if sc > best_sc {
                best_sc = sc;
                best_slot = s;
            }
        }
        let win_slot = world.winner.map(|w| w as usize).unwrap_or(best_slot);
        wins[rot[win_slot] as usize] += 1;
        println!(
            "Match {} ({:02}:{:02}, winner={:?} [{}]): UEF={} CYB={} AEON={} SERA={}",
            m_idx + 1,
            world.tick / 600,
            (world.tick / 10) % 60,
            world.winner,
            rot[win_slot].short_tag(),
            world.player_score(rot.iter().position(|&f| f == Faction::Uef).unwrap()),
            world.player_score(rot.iter().position(|&f| f == Faction::Cybran).unwrap()),
            world.player_score(rot.iter().position(|&f| f == Faction::Aeon).unwrap()),
            world.player_score(rot.iter().position(|&f| f == Faction::Seraphim).unwrap()),
        );
    }
    println!("\n--- 4-Match Rotated Summary ---");
    for f in Faction::ALL {
        let i = f as usize;
        println!(
            "{:<9} | Wins/Leads: {} | AvgScore: {:>6} | AvgMass: {:>7.0} | TotalKills: {:>4} | T4s: {}",
            f.name(),
            wins[i],
            sum_score[i] / 4,
            sum_mass[i] / 4.0,
            sum_kills[i],
            sum_exps[i]
        );
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--balance") {
        run_balance_benchmark();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--soak") {
        let ticks: usize = std::env::args()
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(48_000); // 80 minutes @ 10 Hz
        let mut world = SimWorld::new(1337);
        world.spawn_skirmish_mode(GameMode::FreeForAll4P);
        let mut ais: Vec<SkirmishAi> = (0..4)
            .map(|t| SkirmishAi::new(t, AiDifficulty::Hard))
            .collect();
        let mut max_tick_us = 0u64;
        let mut sum_tick_us = 0u64;
        let mut prev_ff = 0u64;
        let report_every = 1200usize; // every 2 in-game minutes
        for t in 1..=ticks {
            let t0 = Instant::now();
            for ai in &mut ais {
                for cmd in ai.think(&world) {
                    world.enqueue_command(cmd);
                }
            }
            world.step();
            let us = t0.elapsed().as_micros() as u64;
            sum_tick_us += us;
            if us > max_tick_us {
                max_tick_us = us;
            }
            world.explosions.clear();
            world.fire_events.clear();
            world.build_complete_events.clear();
            if t % report_every == 0 || world.winner.is_some() {
                let ff_delta = world.flow_cache.rebuild_count - prev_ff;
                prev_ff = world.flow_cache.rebuild_count;
                let avg_ms = (sum_tick_us as f64 / report_every as f64) / 1000.0;
                println!(
                    "min={:>3} tick={:>6} | units={:>4} props={:>4} ff_rebuilds={:>5} (cached={:>3}) | avg={:>5.2}ms max={:>6.2}ms | winner={:?}",
                    t / 600,
                    t,
                    world.unit_count(),
                    world.props.len(),
                    ff_delta,
                    world.flow_cache.cached_count(),
                    avg_ms,
                    max_tick_us as f64 / 1000.0,
                    world.winner
                );
                max_tick_us = 0;
                sum_tick_us = 0;
                if world.winner.is_some() {
                    break;
                }
            }
        }
        return;
    }

    let total_units: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(400);
    let ticks: usize = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);

    let units_per_team = total_units / 2;
    let threads = rayon::current_num_threads();

    println!("=== Radim Commander (radimcom) Live Combat & Ballistics Benchmark ===");
    println!("Map:        Quad Island ({}m x {}m, 256x256 heightmap + cliffs)", DEFAULT_MAP_SIZE_M, DEFAULT_MAP_SIZE_M);
    println!("Units:      {} ({} vs {} armed UEF T1 armies)", units_per_team * 2, units_per_team, units_per_team);
    println!("Ticks:      {} ({}s game time @ {} Hz)", ticks, ticks / SIM_HZ as usize, SIM_HZ);
    println!("Threads:    {}", threads);
    println!("Budget:     100.00 ms/tick (M4 target: < 20.00 ms/tick)");
    println!();

    let mut world = SimWorld::new(1337);
    world.spawn_battle_scenario(units_per_team);

    let mut durations_us = Vec::with_capacity(ticks);
    let mut peak_projectiles = 0usize;
    let total_start = Instant::now();
    for _ in 0..ticks {
        let t0 = Instant::now();
        world.step();
        durations_us.push(t0.elapsed().as_micros() as u64);
        peak_projectiles = peak_projectiles.max(world.projectiles.len());
        world.explosions.clear();
        world.fire_events.clear();
        world.build_complete_events.clear();
    }
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;

    let first_tick_ms = durations_us[0] as f64 / 1000.0;
    durations_us.sort_unstable();
    let avg_ms = (durations_us.iter().sum::<u64>() as f64 / ticks as f64) / 1000.0;
    let p50_ms = durations_us[ticks / 2] as f64 / 1000.0;
    let p95_ms = durations_us[(ticks * 95) / 100] as f64 / 1000.0;
    let max_ms = *durations_us.last().unwrap_or(&0) as f64 / 1000.0;
    let max_simspeed = 100.0 / avg_ms.max(0.001);

    println!("Results ({} threads):", threads);
    println!("  Total time:       {:>7.2} ms", total_ms);
    println!("  Tick 1 (2 FF):    {:>7.3} ms", first_tick_ms);
    println!("  Avg / tick:       {:>7.3} ms", avg_ms);
    println!("  p50 / tick:       {:>7.3} ms", p50_ms);
    println!("  p95 / tick:       {:>7.3} ms", p95_ms);
    println!("  Max / tick:       {:>7.3} ms", max_ms);
    println!("  Max simspeed:     {:>7.1}x real-time", max_simspeed);
    println!("  Survivors:        {} units | Peak projectiles: {} | Props/Wrecks: {}", world.unit_count(), peak_projectiles, world.props.len());
    println!("  Checksum:         0x{:016x}", world.state_checksum());

    // Determinism cross-check against single-threaded execution.
    let check_ticks = 60;
    let check_per_team = units_per_team.min(250);
    let multi_hash = {
        let mut w = SimWorld::new(9999);
        w.spawn_battle_scenario(check_per_team);
        for _ in 0..check_ticks {
            w.step();
            w.explosions.clear();
        }
        w.state_checksum()
    };
    let single_hash = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(|| {
            let mut w = SimWorld::new(9999);
            w.spawn_battle_scenario(check_per_team);
            for _ in 0..check_ticks {
                w.step();
                w.explosions.clear();
            }
            w.state_checksum()
        });

    assert_eq!(multi_hash, single_hash, "DETERMINISM FAILURE!");
    println!(
        "  Determinism:      PASS (1-thread == {}-thread, 0x{:016x})",
        threads, multi_hash
    );

    if avg_ms < 20.0 {
        println!("\n[PASS] M4 combat gate achieved (< 20.0 ms/tick)!");
    } else {
        println!("\n[WARN] Avg {:.3} ms/tick exceeded 20.0 ms target.", avg_ms);
    }
}
