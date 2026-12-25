use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::economy_ui::BuildPlacementState;
use crate::lobby::{FpsCap, FramePacer, GraphicsQuality, LobbyState};
use crate::render::{SimRunner, QUICKSAVE_PATH, REPLAY_PATH};
use crate::selection::{CommandMode, SelectionState};
use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, WindowMode};
use sim_core::{GameMode, DEFAULT_MAP_SIZE_M, MAX_PLAYERS, SIM_HZ};

#[derive(Resource, Default)]
pub struct PauseMenuState {
    pub open: bool,
    pub status_msg: Option<String>,
}

#[derive(Component)]
pub struct PauseMenuRoot;

#[derive(Component)]
pub struct PauseStatsText;

#[derive(Component)]
pub struct PauseStatusText;

#[derive(Component, Copy, Clone)]
pub enum PauseButtonAction {
    Resume,
    SetVolume(u8),
    SetMusicVolume(u8),
    SetQuality(GraphicsQuality),
    SetFpsCap(FpsCap),
    SetUiScale(u8),
    SetFullscreen(bool),
    SaveQuickSave,
    LoadQuickSave,
    SaveReplay,
    WatchReplay,
    RestartMatch,
    ReturnToLobby,
    ExitGame,
}

/// Snap the strategic camera to the natural starting viewpoint for any newly launched/loaded match.
pub fn position_camera_for_runner(
    runner: &SimRunner,
    cam: &mut StrategicCamera,
    tf: &mut Transform,
) {
    let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;
    if runner.is_battle_mode {
        cam.focus = Vec2::new(half, half);
        cam.distance = 1200.0;
        cam.target_distance = 1200.0;
    } else if runner.spectator || runner.is_replay_mode() {
        cam.focus = Vec2::new(half, half);
        cam.distance = 4400.0;
        cam.target_distance = 4400.0;
    } else {
        let sp = runner.world.terrain.spawns[0];
        cam.focus = Vec2::new(sp.x.to_f32(), sp.z.to_f32());
        cam.distance = 620.0;
        cam.target_distance = 620.0;
    }
    cam.yaw = 0.0;
    *tf = cam.compute_transform();
}

/// Format large resource totals compactly (e.g. `12.4k`, `1.8M`).
pub fn fmt_compact_res(val: f32) -> String {
    if val >= 1_000_000.0 {
        format!("{:.1}M", val / 1_000_000.0)
    } else if val >= 10_000.0 {
        format!("{:.1}k", val / 1_000.0)
    } else if val >= 1_000.0 {
        format!("{:.2}k", val / 1_000.0)
    } else {
        format!("{:.0}", val)
    }
}

/// Format a rich multi-player scoreboard table for the Post-Match Score Screen or Pause Menu.
pub fn format_player_stats_table(runner: &SimRunner) -> String {
    const NAMES: [&str; 8] = [
        "Blue", "Red", "Emerald", "Gold", "Violet", "Orange", "Teal", "Pink",
    ];
    let mut lines = Vec::new();
    lines.push(
        "PLAYER            STATUS  LIVE  BUILT  KILLS  LOST  T4  NUKE    MASS    ENERGY"
            .to_string(),
    );
    lines.push(
        "------------------------------------------------------------------------------"
            .to_string(),
    );
    for t in 0..MAX_PLAYERS {
        if !runner.world.active_players[t] {
            continue;
        }
        let st = runner.world.stats[t];
        let fac = runner.world.factions[t].short_tag();
        let live_units = runner
            .world
            .teams
            .iter()
            .filter(|&&team| team == t as u8)
            .count();
        let status = if let Some(win_al) = runner.world.winner_alliance {
            if runner.world.alliances[t] == win_al && !runner.world.eliminated[t] {
                "WIN "
            } else if runner.world.eliminated[t] {
                "DEAD"
            } else {
                "LOSS"
            }
        } else if runner.world.eliminated[t] {
            "DEAD"
        } else {
            "LIVE"
        };
        let label = format!("{} [{}]", NAMES[t], fac);
        let total_built = st.units_built.saturating_add(st.structures_built);
        lines.push(format!(
            "{:<17} {:<6} {:>5} {:>6} {:>6} {:>5} {:>3} {:>5} {:>7} {:>9}",
            label,
            status,
            live_units,
            total_built,
            st.kills,
            st.units_lost,
            st.experimentals_built,
            st.nukes_launched,
            fmt_compact_res(st.mass_produced.to_f32()),
            fmt_compact_res(st.energy_produced.to_f32()),
        ));
    }
    lines.join("\n")
}

pub fn setup_pause_menu_ui(mut commands: Commands) {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.01, 0.03, 0.06, 0.68)),
            ZIndex(55),
            Visibility::Hidden,
            PauseMenuRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(740.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::axes(Val::Px(24.0), Val::Px(18.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.06, 0.11, 0.96)),
                BorderColor(Color::srgba(0.32, 0.85, 1.0, 0.88)),
            ))
            .with_children(|card| {
                // Header + Resume button
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new("TACTICAL PAUSE & SETTINGS MENU"),
                        TextFont {
                            font_size: 20.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.48, 0.94, 1.0)),
                    ));
                    spawn_action_btn(
                        hdr,
                        "RESUME [Esc]",
                        PauseButtonAction::Resume,
                        Color::srgba(0.10, 0.44, 0.66, 0.96),
                        Color::srgba(0.45, 0.95, 1.0, 0.95),
                    );
                });

                // Live Match Overview & Stats Box
                card.spawn((
                    Node {
                        padding: UiRect::all(Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.09, 0.15, 0.90)),
                    BorderColor(Color::srgba(0.24, 0.55, 0.78, 0.55)),
                ))
                .with_children(|box_node| {
                    box_node.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: 12.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.88, 0.95, 1.0)),
                        PauseStatsText,
                    ));
                });

                // Audio Volume Row
                spawn_section_label(card, "MASTER AUDIO VOLUME (LIVE PROCEDURAL STEREO SFX)");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    for (pct, label) in [
                        (0u8, "Mute"),
                        (25, "25%"),
                        (50, "50%"),
                        (75, "75%"),
                        (100, "100%"),
                    ] {
                        spawn_option_btn(row, label, PauseButtonAction::SetVolume(pct));
                    }
                });

                // Adaptive Soundtrack Music Volume Row
                spawn_section_label(card, "ADAPTIVE BATTLE SOUNDTRACK VOLUME [F7]");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    for (pct, label) in [
                        (0u8, "Off"),
                        (25, "25%"),
                        (50, "50%"),
                        (75, "75%"),
                        (100, "100%"),
                    ] {
                        spawn_option_btn(row, label, PauseButtonAction::SetMusicVolume(pct));
                    }
                });

                // Graphics & Display Row
                spawn_section_label(card, "GRAPHICS QUALITY, VSYNC / FPS CAP & DISPLAY");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    spawn_option_btn(
                        row,
                        "Quality: Ultra",
                        PauseButtonAction::SetQuality(GraphicsQuality::Ultra),
                    );
                    spawn_option_btn(
                        row,
                        "Quality: High",
                        PauseButtonAction::SetQuality(GraphicsQuality::High),
                    );
                    spawn_option_btn(
                        row,
                        "Quality: Perf",
                        PauseButtonAction::SetQuality(GraphicsQuality::Performance),
                    );
                    spawn_option_btn(row, "60 FPS", PauseButtonAction::SetFpsCap(FpsCap::Fps60));
                    spawn_option_btn(row, "120 FPS", PauseButtonAction::SetFpsCap(FpsCap::Fps120));
                    spawn_option_btn(row, "144 FPS", PauseButtonAction::SetFpsCap(FpsCap::Fps144));
                    spawn_option_btn(
                        row,
                        "Monitor VSync",
                        PauseButtonAction::SetFpsCap(FpsCap::MonitorVsync),
                    );
                    spawn_option_btn(row, "Fullscreen", PauseButtonAction::SetFullscreen(true));
                    spawn_option_btn(row, "Windowed", PauseButtonAction::SetFullscreen(false));
                    spawn_option_btn(row, "UI 1.0x", PauseButtonAction::SetUiScale(100));
                    spawn_option_btn(row, "UI 1.25x", PauseButtonAction::SetUiScale(125));
                    spawn_option_btn(row, "UI 1.5x", PauseButtonAction::SetUiScale(150));
                    spawn_option_btn(row, "UI 1.75x", PauseButtonAction::SetUiScale(175));
                });

                // Save / Load & Replay Controls Row
                spawn_section_label(card, "SAVE / LOAD MATCH & IN-CLIENT REPLAY VIEWER");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    spawn_action_btn(
                        row,
                        "Save QuickSave [F9]",
                        PauseButtonAction::SaveQuickSave,
                        Color::srgba(0.11, 0.34, 0.24, 0.94),
                        Color::srgba(0.35, 0.88, 0.58, 0.86),
                    );
                    spawn_action_btn(
                        row,
                        "Load QuickSave",
                        PauseButtonAction::LoadQuickSave,
                        Color::srgba(0.12, 0.28, 0.42, 0.94),
                        Color::srgba(0.42, 0.78, 0.96, 0.86),
                    );
                    spawn_action_btn(
                        row,
                        "Save Replay [F5]",
                        PauseButtonAction::SaveReplay,
                        Color::srgba(0.11, 0.34, 0.24, 0.94),
                        Color::srgba(0.35, 0.88, 0.58, 0.86),
                    );
                    spawn_action_btn(
                        row,
                        "Watch Saved Replay",
                        PauseButtonAction::WatchReplay,
                        Color::srgba(0.28, 0.20, 0.46, 0.94),
                        Color::srgba(0.72, 0.56, 1.0, 0.86),
                    );
                });

                // Feedback / Status line
                card.spawn((
                    Text::new(""),
                    TextFont {
                        font_size: 12.5,
                        ..default()
                    },
                    TextColor(Color::srgb(0.68, 0.92, 0.78)),
                    PauseStatusText,
                ));

                // Footer Match Navigation Actions
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::top(Val::Px(4.0)),
                    ..default()
                })
                .with_children(|footer| {
                    footer
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|left| {
                            spawn_action_btn(
                                left,
                                "Restart Match",
                                PauseButtonAction::RestartMatch,
                                Color::srgba(0.18, 0.26, 0.36, 0.94),
                                Color::srgba(0.45, 0.70, 0.88, 0.82),
                            );
                            spawn_action_btn(
                                left,
                                "Return to Lobby [F10]",
                                PauseButtonAction::ReturnToLobby,
                                Color::srgba(0.18, 0.26, 0.36, 0.94),
                                Color::srgba(0.45, 0.70, 0.88, 0.82),
                            );
                        });
                    spawn_action_btn(
                        footer,
                        "EXIT GAME",
                        PauseButtonAction::ExitGame,
                        Color::srgba(0.46, 0.11, 0.13, 0.94),
                        Color::srgba(0.96, 0.34, 0.32, 0.90),
                    );
                });
            });
        });
}

fn spawn_section_label(parent: &mut ChildBuilder, text: &str) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: 11.5,
            ..default()
        },
        TextColor(Color::srgb(0.45, 0.78, 0.96)),
    ));
}

fn spawn_option_btn(parent: &mut ChildBuilder, label: &str, action: PauseButtonAction) {
    parent
        .spawn((
            Button,
            Node {
                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.92)),
            BorderColor(Color::srgba(0.28, 0.52, 0.72, 0.75)),
            action,
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: 13.0,
                    ..default()
                },
                TextColor(Color::srgb(0.90, 0.96, 1.0)),
            ));
        });
}

fn spawn_action_btn(
    parent: &mut ChildBuilder,
    label: &str,
    action: PauseButtonAction,
    bg: Color,
    border: Color,
) {
    parent
        .spawn((
            Button,
            Node {
                padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.8)),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor(border),
            action,
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: 13.5,
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
        });
}

#[allow(clippy::too_many_arguments)]
pub fn update_pause_menu_ui(
    keys: Res<ButtonInput<KeyCode>>,
    mut pause: ResMut<PauseMenuState>,
    mut lobby: ResMut<LobbyState>,
    mut pacer: ResMut<FramePacer>,
    mut ui_scale: ResMut<UiScale>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    build_state: Res<BuildPlacementState>,
    mut audio: ResMut<AudioEngine>,
    mut exit_ev: EventWriter<AppExit>,
    mut windows: Query<&mut Window>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform)>,
    mut root_q: Query<&mut Visibility, With<PauseMenuRoot>>,
    mut stats_q: Query<&mut Text, (With<PauseStatsText>, Without<PauseStatusText>)>,
    mut status_q: Query<&mut Text, (With<PauseStatusText>, Without<PauseStatsText>)>,
    mut btn_q: Query<
        (
            Ref<Interaction>,
            &PauseButtonAction,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<Button>,
    >,
) {
    if lobby.in_lobby {
        pause.open = false;
        if let Ok(mut vis) = root_q.get_single_mut() {
            *vis = Visibility::Hidden;
        }
        return;
    }

    if keys.just_pressed(KeyCode::Escape) {
        if pause.open {
            pause.open = false;
            audio.play_ui(SfxKind::UiClick, 0.35);
        } else if build_state.placing_kind.is_none()
            && build_state.placing_template.is_none()
            && sel.command_mode == CommandMode::None
        {
            pause.open = true;
            pause.status_msg = None;
            audio.play_ui(SfxKind::UiClick, 0.35);
        }
    }

    if let Ok(mut vis) = root_q.get_single_mut() {
        *vis = if pause.open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    if !pause.open {
        return;
    }

    let is_fullscreen = windows
        .get_single()
        .map(|w| !matches!(w.mode, WindowMode::Windowed))
        .unwrap_or(true);
    let cur_vol_pct: u8 = if audio.is_muted() {
        0
    } else {
        let v = (audio.volume() * 100.0).round() as i32;
        if v <= 12 {
            0
        } else if v <= 37 {
            25
        } else if v <= 62 {
            50
        } else if v <= 87 {
            75
        } else {
            100
        }
    };

    let cur_music_pct: u8 = if audio.is_music_muted() {
        0
    } else {
        let v = (audio.music_volume() * 100.0).round() as i32;
        if v <= 12 {
            0
        } else if v <= 37 {
            25
        } else if v <= 62 {
            50
        } else if v <= 87 {
            75
        } else {
            100
        }
    };

    for (interaction, action, mut bg, mut border) in btn_q.iter_mut() {
        let is_toggle_selected = match *action {
            PauseButtonAction::SetVolume(pct) => cur_vol_pct == pct,
            PauseButtonAction::SetMusicVolume(pct) => cur_music_pct == pct,
            PauseButtonAction::SetQuality(q) => lobby.graphics_quality == q,
            PauseButtonAction::SetFpsCap(c) => lobby.fps_cap == c && !pacer.uncapped_cli,
            PauseButtonAction::SetUiScale(pct) => {
                (lobby.ui_scale * 100.0).round() as u8 == pct
            }
            PauseButtonAction::SetFullscreen(fs) => is_fullscreen == fs,
            _ => false,
        };

        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.38);
            match *action {
                PauseButtonAction::Resume => {
                    pause.open = false;
                }
                PauseButtonAction::SetVolume(pct) => {
                    audio.set_volume(pct as f32 / 100.0);
                    pause.status_msg = Some(if pct == 0 {
                        "Audio muted.".to_string()
                    } else {
                        format!("Master volume set to {}%.", pct)
                    });
                }
                PauseButtonAction::SetMusicVolume(pct) => {
                    audio.set_music_volume(pct as f32 / 100.0);
                    pause.status_msg = Some(if pct == 0 {
                        "Adaptive music turned off.".to_string()
                    } else {
                        format!("Adaptive soundtrack volume set to {}%.", pct)
                    });
                }
                PauseButtonAction::SetQuality(q) => {
                    lobby.graphics_quality = q;
                    pause.status_msg = Some(format!(
                        "Graphics quality switched to {:?}.",
                        q
                    ));
                }
                PauseButtonAction::SetFpsCap(cap) => {
                    lobby.fps_cap = cap;
                    pacer.set_cap(cap);
                    if let Ok(mut win) = windows.get_single_mut() {
                        win.present_mode = PresentMode::Fifo;
                    }
                    pause.status_msg = Some(format!("Frame pacing updated ({:?}).", cap));
                }
                PauseButtonAction::SetUiScale(pct) => {
                    let s = pct as f32 / 100.0;
                    lobby.ui_scale = s;
                    ui_scale.0 = s;
                    audio.play_ui(SfxKind::UiToggle, 0.42);
                    pause.status_msg = Some(format!("UI scale set to {:.2}x.", s));
                }
                PauseButtonAction::SetFullscreen(fs) => {
                    if let Ok(mut win) = windows.get_single_mut() {
                        win.mode = if fs {
                            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
                        } else {
                            WindowMode::Windowed
                        };
                    }
                }
                PauseButtonAction::SaveQuickSave => match runner.save_archive_quicksave() {
                    Ok(msg) => {
                        runner.replay_saved_msg = Some(msg.clone());
                        pause.status_msg = Some(msg);
                    }
                    Err(e) => {
                        pause.status_msg = Some(format!("Save failed: {}", e));
                    }
                },
                PauseButtonAction::LoadQuickSave => match SimRunner::load_save_from_file(QUICKSAVE_PATH) {
                    Ok(mut loaded) => {
                        loaded.needs_map_rebuild = loaded.map_preset != runner.map_preset
                            || loaded.biome != runner.biome
                            || (loaded.map_preset.is_procedural()
                                && loaded.map_seed != runner.map_seed);
                        lobby.map_preset = loaded.map_preset;
                        lobby.map_seed = loaded.map_seed;
                        lobby.biome = loaded.biome;
                        lobby.mode = loaded.world.game_mode;
                        lobby.spectator = loaded.spectator;
                        lobby.unit_cap = loaded.unit_cap;
                        lobby.mods = loaded.mods;
                        lobby.ai_difficulty = loaded.ai_difficulty;
                        lobby.fog_enabled = loaded.fog_enabled;
                        *runner = loaded;
                        sel.selected.clear();
                        if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                            position_camera_for_runner(&runner, &mut cam, &mut tf);
                        }
                        pause.open = false;
                    }
                    Err(e) => {
                        pause.status_msg = Some(format!("Load QuickSave failed: {}", e));
                    }
                },
                PauseButtonAction::SaveReplay => match runner.save_archive_replay() {
                    Ok(msg) => {
                        runner.replay_saved_msg = Some(msg.clone());
                        pause.status_msg = Some(msg);
                    }
                    Err(e) => {
                        pause.status_msg = Some(format!("Save Replay failed: {}", e));
                    }
                },
                PauseButtonAction::WatchReplay => match SimRunner::start_replay_from_file(REPLAY_PATH) {
                    Ok(mut loaded) => {
                        loaded.needs_map_rebuild = loaded.map_preset != runner.map_preset
                            || loaded.biome != runner.biome
                            || (loaded.map_preset.is_procedural()
                                && loaded.map_seed != runner.map_seed);
                        lobby.map_preset = loaded.map_preset;
                        lobby.map_seed = loaded.map_seed;
                        lobby.biome = loaded.biome;
                        lobby.mode = loaded.world.game_mode;
                        lobby.spectator = true;
                        lobby.unit_cap = loaded.unit_cap;
                        lobby.mods = loaded.mods;
                        lobby.ai_difficulty = loaded.ai_difficulty;
                        lobby.fog_enabled = false;
                        *runner = loaded;
                        sel.selected.clear();
                        if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                            position_camera_for_runner(&runner, &mut cam, &mut tf);
                        }
                        pause.open = false;
                    }
                    Err(e) => {
                        pause.status_msg = Some(format!("Watch Replay failed: {}", e));
                    }
                },
                PauseButtonAction::RestartMatch => {
                    runner.restart();
                    sel.selected.clear();
                    if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                        position_camera_for_runner(&runner, &mut cam, &mut tf);
                    }
                    pause.open = false;
                }
                PauseButtonAction::ReturnToLobby => {
                    pause.open = false;
                    lobby.in_lobby = true;
                }
                PauseButtonAction::ExitGame => {
                    exit_ev.send(AppExit::Success);
                }
            }
        }

        // Visual button highlight for option toggles
        if matches!(
            *action,
            PauseButtonAction::SetVolume(_)
                | PauseButtonAction::SetQuality(_)
                | PauseButtonAction::SetFpsCap(_)
                | PauseButtonAction::SetUiScale(_)
                | PauseButtonAction::SetFullscreen(_)
        ) {
            if is_toggle_selected {
                *bg = BackgroundColor(Color::srgba(0.14, 0.42, 0.62, 0.96));
                *border = BorderColor(Color::srgba(0.45, 0.94, 1.0, 0.96));
            } else if *interaction == Interaction::Hovered {
                *bg = BackgroundColor(Color::srgba(0.12, 0.22, 0.34, 0.94));
                *border = BorderColor(Color::srgba(0.36, 0.72, 0.92, 0.85));
            } else {
                *bg = BackgroundColor(Color::srgba(0.07, 0.12, 0.20, 0.90));
                *border = BorderColor(Color::srgba(0.24, 0.44, 0.62, 0.68));
            }
        }
    }

    if let Ok(mut st) = stats_q.get_single_mut() {
        let secs = runner.world.tick / SIM_HZ as u64;
        let mode_badge = if let Some(ref pb) = runner.replay_playback {
            let tot = pb.log.final_tick / SIM_HZ as u64;
            format!(
                "REPLAY PLAYBACK ({:02}:{:02} / {:02}:{:02})",
                secs / 60,
                secs % 60,
                tot / 60,
                tot % 60
            )
        } else if runner.spectator && runner.world.game_mode != GameMode::BattleShowcase {
            format!("{} — SPECTATOR", runner.world.game_mode.label())
        } else {
            runner.world.game_mode.label().to_string()
        };
        let map_s = if runner.world.terrain.preset.is_procedural() {
            format!(
                "{} (#{} • {})",
                runner.world.terrain.preset.label(),
                runner.map_seed,
                runner.biome.short_tag()
            )
        } else {
            format!(
                "{} ({})",
                runner.world.terrain.preset.label(),
                runner.biome.short_tag()
            )
        };
        **st = format!(
            "Map: {}  |  {}  |  Time: {:02}:{:02}  |  Tick: {}\n\n{}",
            map_s,
            mode_badge,
            secs / 60,
            secs % 60,
            runner.world.tick,
            format_player_stats_table(&runner),
        );
    }

    if let Ok(mut msg_txt) = status_q.get_single_mut() {
        if let Some(ref m) = pause.status_msg {
            **msg_txt = m.clone();
        } else {
            let qs_exists = std::path::Path::new(QUICKSAVE_PATH).exists();
            let rp_exists = std::path::Path::new(REPLAY_PATH).exists();
            **msg_txt = format!(
                "QuickSave: {}   •   Saved Replay: {}   •   [Esc] Resume",
                if qs_exists { "Ready" } else { "None yet" },
                if rp_exists { "Ready" } else { "None yet" },
            );
        }
    }
}
