mod audio;
mod camera;
mod economy_ui;
mod gltf_loader;
mod lobby;
mod minimap;
mod models;
mod music;
mod pause_menu;
mod render;
mod replay_bar;
mod score_screen;
mod selection;
mod terrain_material;
mod terrain_mesh;
mod vfx;
mod weather;

use audio::AudioEngine;
use bevy::app::AppExit;
use bevy::input::InputSystem;
use bevy::prelude::*;
use bevy::render::view::screenshot::{save_to_disk, Screenshot, ScreenshotCaptured};
use bevy::ui::UiSystem;
use bevy::window::{MonitorSelection, PresentMode, PrimaryWindow, WindowMode};
use camera::{spawn_camera, update_strategic_camera};
use economy_ui::{
    draw_build_ghost, handle_build_and_factory_input, setup_economy_hud,
    update_economy_and_context_hud, update_inspector_and_acu_upgrade_hud, BuildGhostPool,
    BuildPlacementState,
};
use gltf_loader::{apply_gltf_team_tints, load_gltf_overrides};
use lobby::{
    apply_graphics_quality, pace_frame_rate, setup_archive_browser_ui, setup_lobby_ui,
    update_archive_browser_ui, update_lobby_ui, AiFactionMode, AiPersonalityMode,
    ArchiveBrowserState, FpsCap, FramePacer, GraphicsQuality, LobbyState,
};
use minimap::{handle_minimap_input, setup_minimap, update_minimap_texture};
use pause_menu::{setup_pause_menu_ui, update_pause_menu_ui, PauseMenuState};
use render::{
    draw_tactical_overlays, handle_sim_input, rebuild_map_visuals_if_needed, setup_scene,
    step_simulation, sync_unit_visuals, update_adaptive_music, update_hud,
    update_reclaim_popups_ui, SimRunner,
};
use replay_bar::{setup_replay_bar_ui, update_replay_bar_ui};
use score_screen::{
    handle_score_screen_interactions, setup_score_screen_ui, update_score_screen_ui,
};
use selection::{
    draw_selection_and_waypoints, handle_selection_and_orders, setup_selection_ui,
    update_selection_box_ui, SelectionState,
};
use sim_core::{AiDifficulty, BiomeTheme, Faction, GameMode, GameMods, MapPreset, ResourceMod};
use terrain_material::TerrainSplatPlugin;
use vfx::{setup_vfx_assets, update_vfx_flashes};
use weather::update_weather_and_tree_sway;

fn main() {
    // CLI options:
    //   cargo run --release                    -> Opens 3D-backdrop Skirmish Lobby (1v1 / 2v2 / 4P FFA / Survival)
    //   cargo run --release -- --2v2           -> Instant 2v2 Skirmish vs Normal AI
    //   cargo run --release -- --ffa           -> Instant 4-Player FFA vs 3 Normal AIs
    //   cargo run --release -- --ai hard       -> Instant 1v1 Skirmish vs Easy/Normal/Hard AI
    //   cargo run --release -- --no-ai         -> Solo sandbox (no AI opponent)
    //   cargo run --release -- --battle 400    -> Instant 200 vs 200 battle showcase
    let args: Vec<String> = std::env::args().collect();
    // Parse optional `--map <quad|straits|gap>` and `--spectate` flags anywhere on CLI.
    let map_preset = args
        .windows(2)
        .find(|w| w[0] == "--map")
        .and_then(|w| MapPreset::from_str_opt(&w[1]))
        .unwrap_or(MapPreset::QuadIsland);
    let map_seed = args
        .windows(2)
        .find(|w| w[0] == "--map-seed" || w[0] == "--seed")
        .and_then(|w| w[1].parse::<u64>().ok())
        .unwrap_or(1337);
    let biome = args
        .windows(2)
        .find(|w| w[0] == "--biome" || w[0] == "--theme")
        .and_then(|w| BiomeTheme::from_str_opt(&w[1]))
        .unwrap_or(BiomeTheme::Temperate);
    let spectate = args.iter().any(|a| a == "--spectate" || a == "--spectator");
    let player_faction = args
        .windows(2)
        .find(|w| w[0] == "--faction")
        .and_then(|w| Faction::from_str_opt(&w[1]))
        .unwrap_or(Faction::Uef);
    let ai_faction_mode = args
        .windows(2)
        .find(|w| w[0] == "--ai-faction")
        .and_then(|w| AiFactionMode::from_str_opt(&w[1]))
        .unwrap_or(AiFactionMode::Mixed);
    let ai_personality_mode = args
        .windows(2)
        .find(|w| w[0] == "--ai-style" || w[0] == "--ai-personality")
        .and_then(|w| AiPersonalityMode::from_str_opt(&w[1]))
        .unwrap_or(AiPersonalityMode::Mixed);
    let unit_cap = args
        .windows(2)
        .find(|w| w[0] == "--cap")
        .and_then(|w| w[1].parse::<usize>().ok())
        .filter(|&c| matches!(c, 250 | 500 | 1000 | 2000))
        .unwrap_or(500);
    let resource_mult = args
        .windows(2)
        .find(|w| w[0] == "--res" || w[0] == "--resources")
        .and_then(|w| ResourceMod::from_str_opt(&w[1]))
        .unwrap_or(ResourceMod::Standard1x);
    let mods = GameMods {
        resource_mult,
        nothing_but_time: args
            .iter()
            .any(|a| a == "--nbt" || a == "--nothing-but-time" || a == "--free-eco"),
        build_power_2x: args.iter().any(|a| a == "--bp2x" || a == "--fast-build"),
    };
    let windowed = args.iter().any(|a| a == "--windowed");
    let screenshot_path = args
        .windows(2)
        .find(|w| w[0] == "--screenshot")
        .map(|w| w[1].clone());
    let screenshot_ticks = args
        .windows(2)
        .find(|w| w[0] == "--screenshot-ticks")
        .and_then(|w| w[1].parse::<u64>().ok())
        .unwrap_or(0);
    let screenshot_frames = args
        .windows(2)
        .find(|w| w[0] == "--screenshot-frames")
        .and_then(|w| w[1].parse::<u32>().ok())
        .unwrap_or(24);
    let cam_dist_override = args
        .windows(2)
        .find(|w| w[0] == "--cam-dist")
        .and_then(|w| w[1].parse::<f32>().ok());
    let cam_yaw_override = args
        .windows(2)
        .find(|w| w[0] == "--cam-yaw")
        .and_then(|w| w[1].parse::<f32>().ok())
        .map(f32::to_radians);
    let uncapped = args.iter().any(|a| a == "--uncapped");
    let graphics_quality = if args.iter().any(|a| a == "--ultra") {
        GraphicsQuality::Ultra
    } else if args.iter().any(|a| a == "--perf" || a == "--performance") {
        GraphicsQuality::Performance
    } else {
        GraphicsQuality::High
    };
    let fps_cap = args
        .windows(2)
        .find(|w| w[0] == "--fps")
        .and_then(|w| FpsCap::from_str_opt(&w[1]))
        .unwrap_or(FpsCap::Fps60);
    let ui_scale_val = args
        .windows(2)
        .find(|w| w[0] == "--ui-scale")
        .and_then(|w| w[1].parse::<f32>().ok())
        .map(|s| s.clamp(0.85, 2.0))
        .unwrap_or(1.0);
    let weather_override = args
        .windows(2)
        .find(|w| w[0] == "--weather" || w[0] == "--sky")
        .and_then(|w| weather::LightingPreset::from_str_opt(&w[1]));
    let window_mode = if windowed || screenshot_path.is_some() {
        WindowMode::Windowed
    } else {
        WindowMode::BorderlessFullscreen(MonitorSelection::Current)
    };
    let window_res = if screenshot_path.is_some() {
        (1440.0_f32, 810.0_f32)
    } else {
        (1280.0_f32, 800.0_f32)
    };
    let present_mode = if uncapped {
        PresentMode::AutoNoVsync
    } else {
        // Strict FIFO VSync (never Mailbox uncapped spinning on Wayland/Vulkan).
        PresentMode::Fifo
    };

    let (mut runner, lobby_state) = match args.get(1).map(String::as_str) {
        Some("--battle") | Some("--stress") => {
            let total = args
                .get(2)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(400);
            (
                SimRunner::battle_on_map(map_preset, map_seed, biome, total / 2),
                LobbyState::new(
                    false,
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::BattleShowcase,
                    player_faction,
                    ai_faction_mode,
                    None,
                    ai_personality_mode,
                    true,
                    unit_cap,
                    mods,
                    graphics_quality,
                    fps_cap,
                ),
            )
        }
        Some("--survival") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::Survival,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Survival,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--2v2") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::Skirmish2v2,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Skirmish2v2,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--ffa") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::FreeForAll4P,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::FreeForAll4P,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--4v4") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::Skirmish4v4,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Skirmish4v4,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--8p") | Some("--ffa8") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::FreeForAll8P,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::FreeForAll8P,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--no-ai") => {
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::Skirmish1v1,
                player_faction,
                ai_faction_mode,
                None,
                ai_personality_mode,
                false,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Skirmish1v1,
                    None,
                    personalities,
                    true,
                    false,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        Some("--ai") => {
            let diff = args
                .get(2)
                .and_then(|s| AiDifficulty::from_str_opt(s))
                .unwrap_or(AiDifficulty::Normal);
            let ls = LobbyState::new(
                false,
                map_preset,
                map_seed,
                biome,
                GameMode::Skirmish1v1,
                player_faction,
                ai_faction_mode,
                Some(diff),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Skirmish1v1,
                    Some(diff),
                    personalities,
                    !spectate,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
        _ => {
            let ls = LobbyState::new(
                true,
                map_preset,
                map_seed,
                biome,
                GameMode::Skirmish2v2,
                player_faction,
                ai_faction_mode,
                Some(AiDifficulty::Normal),
                ai_personality_mode,
                spectate,
                unit_cap,
                mods,
                graphics_quality,
                fps_cap,
            );
            let factions = ls.resolve_factions();
            let personalities = ls.resolve_personalities();
            (
                // Fog OFF while browsing the live 3D map backdrop in the Lobby!
                SimRunner::skirmish_on_map_with_config(
                    map_preset,
                    map_seed,
                    biome,
                    GameMode::Skirmish2v2,
                    Some(AiDifficulty::Normal),
                    personalities,
                    false,
                    spectate,
                    unit_cap,
                    mods,
                    factions,
                ),
                ls,
            )
        }
    };

    let asset_root = if std::path::Path::new("assets").exists() {
        std::fs::canonicalize("assets")
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "assets".into())
    } else {
        "assets".into()
    };

    if screenshot_ticks > 0 {
        for _ in 0..screenshot_ticks {
            let mut cmds = Vec::new();
            for ai in &mut runner.ais {
                cmds.extend(ai.think(&runner.world));
            }
            for cmd in cmds {
                runner.world.enqueue_command(cmd);
            }
            runner.world.step();
        }
        let viewer = runner.viewer_team();
        runner.world.fill_render_snapshot_for_team(viewer, &mut runner.snapshot);
        runner.world.fill_projectile_snapshot(&mut runner.projectiles);
    }

    let screenshot_state = ScreenshotCaptureState {
        auto_path: screenshot_path,
        wait_frames: screenshot_frames,
        cam_dist: cam_dist_override,
        cam_yaw: cam_yaw_override,
        ..default()
    };
    let mut lobby_state = lobby_state;
    lobby_state.ui_scale = ui_scale_val;
    if let Some(w) = weather_override {
        lobby_state.weather_preset = w;
    }

    App::new()
        .add_plugins((
            DefaultPlugins
                .set(AssetPlugin {
                    file_path: asset_root,
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Radim Commander (radimcom) — 10 km Combined Arms (UEF • Cybran • Aeon • Seraphim)".into(),
                        resolution: window_res.into(),
                        mode: window_mode,
                        present_mode,
                        ..default()
                    }),
                    ..default()
                }),
            TerrainSplatPlugin,
        ))
        .insert_resource(ClearColor(Color::srgb(0.08, 0.13, 0.19)))
        .insert_resource(runner)
        .insert_resource(lobby_state)
        .insert_resource(screenshot_state)
        .insert_resource(AudioEngine::start())
        .insert_resource(FramePacer::new(fps_cap, uncapped))
        .insert_resource(UiScale(ui_scale_val))
        .insert_resource(InitialWeatherOverride(weather_override))
        .init_resource::<SelectionState>()
        .init_resource::<BuildPlacementState>()
        .init_resource::<BuildGhostPool>()
        .init_resource::<PauseMenuState>()
        .init_resource::<ArchiveBrowserState>()
        .add_systems(
            PreUpdate,
            clear_stale_cursor_on_touch
                .after(InputSystem)
                .before(UiSystem::Focus),
        )
        .add_systems(
            Startup,
            (
                spawn_camera,
                load_gltf_overrides,
                setup_scene,
                setup_vfx_assets,
                setup_selection_ui,
                setup_economy_hud,
                setup_minimap,
                setup_lobby_ui,
                setup_archive_browser_ui,
                setup_pause_menu_ui,
                setup_replay_bar_ui,
                setup_score_screen_ui,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                (
                    update_archive_browser_ui,
                    update_lobby_ui,
                    update_pause_menu_ui,
                    update_replay_bar_ui,
                    handle_score_screen_interactions,
                    apply_graphics_quality,
                    update_strategic_camera,
                    handle_sim_input,
                    handle_minimap_input,
                    handle_build_and_factory_input,
                    handle_selection_and_orders,
                    step_simulation,
                )
                    .chain(),
                (
                    rebuild_map_visuals_if_needed,
                    sync_unit_visuals,
                    apply_gltf_team_tints,
                    update_vfx_flashes,
                    update_weather_and_tree_sway,
                    update_minimap_texture,
                    update_selection_box_ui,
                    draw_tactical_overlays,
                    draw_build_ghost,
                    draw_selection_and_waypoints,
                    update_adaptive_music,
                    update_reclaim_popups_ui,
                    update_hud,
                    update_score_screen_ui,
                    update_economy_and_context_hud,
                    update_inspector_and_acu_upgrade_hud,
                    handle_screenshots,
                )
                    .chain(),
            )
                .chain(),
        )
        .add_systems(Last, pace_frame_rate)
        .run();
}

/// Workaround for Bevy 0.15 + Wayland touchscreen focus bug:
/// `bevy_ui::ui_focus_system` evaluates `window.physical_cursor_position().or_else(|| touches.first_pressed_position())`,
/// so whenever the mouse cursor previously entered the window (e.g. parked over `Exit Game`), Wayland keeps
/// `physical_cursor_position` as `Some(old_mouse_pos)` and EVERY touchscreen tap clicks the stale mouse position!
/// Clearing `window.set_cursor_position(None)` during active touch forces `ui_focus_system` to hit-test the
/// real finger coordinates (and avoids calling `winit_window.set_cursor_position`, which is unsupported on Wayland).
fn clear_stale_cursor_on_touch(
    touches: Res<Touches>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    if touches.first_pressed_position().is_some()
        || touches.any_just_pressed()
        || touches.any_just_released()
    {
        if let Ok(mut window) = windows.get_single_mut() {
            if window.cursor_position().is_some() {
                window.set_cursor_position(None);
            }
        }
    }
}

#[derive(Resource)]
struct InitialWeatherOverride(Option<weather::LightingPreset>);

#[derive(Resource, Default)]
struct ScreenshotCaptureState {
    auto_path: Option<String>,
    wait_frames: u32,
    frames_seen: u32,
    triggered: bool,
    cam_applied: bool,
    cam_dist: Option<f32>,
    cam_yaw: Option<f32>,
}

/// `[F12]` in-game screenshot hotkey + optional `--screenshot <path>` automated capture.
fn handle_screenshots(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut init_w: ResMut<InitialWeatherOverride>,
    mut weather: ResMut<weather::WeatherState>,
    mut state: ResMut<ScreenshotCaptureState>,
    mut cam_q: Query<&mut camera::StrategicCamera>,
) {
    if let Some(w) = init_w.0.take() {
        weather.preset = w;
        weather.dirty = true;
    }
    if keys.just_pressed(KeyCode::F12) {
        let _ = std::fs::create_dir_all("screenshots");
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = format!("screenshots/radimcom_{}.png", ts);
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path));
    }

    if let Some(path) = state.auto_path.clone() {
        if !state.cam_applied {
            state.cam_applied = true;
            if let Ok(mut cam) = cam_q.get_single_mut() {
                if let Some(d) = state.cam_dist {
                    cam.distance = d;
                    cam.target_distance = d;
                    if d > 5000.0 {
                        let c = sim_core::DEFAULT_MAP_SIZE_M as f32 * 0.5;
                        cam.focus = Vec2::new(c, c);
                    }
                }
                if let Some(y) = state.cam_yaw {
                    cam.yaw = y;
                }
            }
        }
        state.frames_seen += 1;
        if !state.triggered && state.frames_seen >= state.wait_frames {
            state.triggered = true;
            if let Some(parent) = std::path::Path::new(&path).parent() {
                if !parent.as_os_str().is_empty() {
                    let _ = std::fs::create_dir_all(parent);
                }
            }
            commands
                .spawn(Screenshot::primary_window())
                .observe(save_to_disk(path))
                .observe(|_: Trigger<ScreenshotCaptured>, mut exit: EventWriter<AppExit>| {
                    exit.send(AppExit::Success);
                });
        }
    }
}
