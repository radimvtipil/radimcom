use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::lobby::LobbyState;
use crate::pause_menu::{position_camera_for_runner, PauseMenuState};
use crate::render::SimRunner;
use bevy::prelude::*;
use sim_core::{TeamId, MAX_PLAYERS, SIM_HZ};

#[derive(Component)]
pub struct ReplayBarRoot;

#[derive(Component)]
pub struct ReplayHeaderText;

#[derive(Component)]
pub struct ReplayProgressFill;

#[derive(Component)]
pub struct ReplayProgressTrack;

#[derive(Component, Copy, Clone, PartialEq)]
pub enum ReplayBarAction {
    TogglePause,
    SetSpeed(f32),
    Skip30s,
    Restart,
    SetPov(Option<TeamId>),
}

#[derive(Component)]
pub struct ReplayPauseBtnLabel;

#[derive(Component)]
pub struct ReplayOnlyControl;

#[derive(Component)]
pub struct ReplayPovButton(pub Option<TeamId>);

#[derive(Component)]
pub struct ReplayPovBtnLabel(pub Option<TeamId>);

const TEAM_NAMES: [&str; MAX_PLAYERS] = [
    "Blue", "Red", "Emerald", "Gold", "Violet", "Orange", "Teal", "Pink",
];

const TEAM_ACCENTS: [(f32, f32, f32); MAX_PLAYERS] = [
    (0.32, 0.72, 1.00),
    (1.00, 0.34, 0.32),
    (0.24, 0.92, 0.56),
    (1.00, 0.80, 0.24),
    (0.76, 0.44, 1.00),
    (1.00, 0.56, 0.18),
    (0.22, 0.88, 0.88),
    (1.00, 0.44, 0.78),
];

/// Spawn the bottom-left Replay Playback & Spectator POV Control Bar (auto-shown in Replay / Spectator modes).
pub fn setup_replay_bar_ui(mut commands: Commands) {
    commands
        .spawn((
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                bottom: Val::Px(14.0),
                left: Val::Px(12.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.2)),
                max_width: Val::Px(760.0),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.90)),
            BorderColor(Color::srgba(0.32, 0.78, 1.0, 0.68)),
            ReplayBarRoot,
        ))
        .with_children(|panel| {
            // Row 1: Header (Mode, Time / Duration, Speed, Active POV)
            panel.spawn((
                Text::new("REPLAY PLAYBACK"),
                TextFont {
                    font_size: 13.0,
                    ..default()
                },
                TextColor(Color::srgb(0.88, 0.96, 1.0)),
                ReplayHeaderText,
            ));

            // Timeline progress bar (shown in Replay Playback mode)
            panel
                .spawn((
                    Node {
                        display: Display::Flex,
                        width: Val::Percent(100.0),
                        height: Val::Px(7.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.12, 0.18, 0.28, 0.95)),
                    ReplayProgressTrack,
                ))
                .with_children(|track| {
                    track.spawn((
                        Node {
                            width: Val::Percent(0.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.34, 0.86, 1.0)),
                        ReplayProgressFill,
                    ));
                });

            // Row 2: Transport & Speed buttons
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(6.0),
                    row_gap: Val::Px(5.0),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    // Play / Pause button
                    row.spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                            border: UiRect::all(Val::Px(1.2)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.10, 0.24, 0.38, 0.94)),
                        BorderColor(Color::srgba(0.38, 0.84, 1.0, 0.85)),
                        ReplayBarAction::TogglePause,
                    ))
                    .with_children(|b| {
                        b.spawn((
                            Text::new("Pause [Space]"),
                            TextFont {
                                font_size: 12.0,
                                ..default()
                            },
                            TextColor(Color::srgb(0.92, 0.97, 1.0)),
                            ReplayPauseBtnLabel,
                        ));
                    });

                    // Speed buttons
                    for &(spd, label, replay_only) in &[
                        (0.5f32, "0.5x", false),
                        (1.0, "1x", false),
                        (2.0, "2x", false),
                        (4.0, "4x", false),
                        (8.0, "8x", false),
                        (16.0, "16x", true),
                    ] {
                        let mut ec = row.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.2)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.92)),
                            BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.72)),
                            ReplayBarAction::SetSpeed(spd),
                        ));
                        if replay_only {
                            ec.insert(ReplayOnlyControl);
                        }
                        ec.with_children(|b| {
                            b.spawn((
                                Text::new(label),
                                TextFont {
                                    font_size: 12.0,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.88, 0.95, 1.0)),
                            ));
                        });
                    }

                    // +30s Quick Skip & Restart (Replay only)
                    for (label, action) in [
                        ("+30s >>", ReplayBarAction::Skip30s),
                        ("Restart", ReplayBarAction::Restart),
                    ] {
                        row.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.2)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.16, 0.14, 0.30, 0.92)),
                            BorderColor(Color::srgba(0.62, 0.50, 0.96, 0.80)),
                            action,
                            ReplayOnlyControl,
                        ))
                        .with_children(|b| {
                            b.spawn((
                                Text::new(label),
                                TextFont {
                                    font_size: 12.0,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.92, 0.88, 1.0)),
                            ));
                        });
                    }
                });

            // Row 3: Fog-of-War POV Switcher (Observer + Active Player Slots 0..8)
            panel
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(6.0),
                    row_gap: Val::Px(5.0),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        Text::new("POV:"),
                        TextFont {
                            font_size: 12.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.66, 0.82, 0.96)),
                    ));
                    // Observer (All-Vision)
                    row.spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(8.0), Val::Px(3.5)),
                            border: UiRect::all(Val::Px(1.2)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.10, 0.24, 0.34, 0.94)),
                        BorderColor(Color::srgba(0.35, 0.92, 1.0, 0.85)),
                        ReplayBarAction::SetPov(None),
                        ReplayPovButton(None),
                    ))
                    .with_children(|b| {
                        b.spawn((
                            Text::new("Observer (All)"),
                            TextFont {
                                font_size: 11.5,
                                ..default()
                            },
                            TextColor(Color::srgb(0.90, 0.97, 1.0)),
                            ReplayPovBtnLabel(None),
                        ));
                    });

                    // Per-player Fog-of-War POV buttons (auto-shown only for active players in match!)
                    for t in 0..MAX_PLAYERS as u8 {
                        let (r, g, b_c) = TEAM_ACCENTS[t as usize];
                        row.spawn((
                            Button,
                            Node {
                                display: Display::None,
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.5)),
                                border: UiRect::all(Val::Px(1.2)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.12, 0.18, 0.92)),
                            BorderColor(Color::srgba(r, g, b_c, 0.65)),
                            ReplayBarAction::SetPov(Some(t)),
                            ReplayPovButton(Some(t)),
                        ))
                        .with_children(|b| {
                            b.spawn((
                                Text::new(TEAM_NAMES[t as usize]),
                                TextFont {
                                    font_size: 11.5,
                                    ..default()
                                },
                                TextColor(Color::srgb(
                                    (r * 0.55 + 0.45).min(1.0),
                                    (g * 0.55 + 0.45).min(1.0),
                                    (b_c * 0.55 + 0.45).min(1.0),
                                )),
                                ReplayPovBtnLabel(Some(t)),
                            ));
                        });
                    }
                });
        });
}

/// Update visibility, live timeline progress, POV switcher highlights, and button clicks for the Replay & Spectator bar.
#[allow(clippy::too_many_arguments)]
pub fn update_replay_bar_ui(
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    mut runner: ResMut<SimRunner>,
    mut audio: ResMut<AudioEngine>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform)>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<ReplayBarRoot>>,
        Query<&mut Node, With<ReplayProgressTrack>>,
        Query<&mut Node, With<ReplayProgressFill>>,
        Query<&mut Node, With<ReplayOnlyControl>>,
        Query<(&ReplayPovButton, &mut Node)>,
    )>,
    mut texts: ParamSet<(
        Query<&mut Text, With<ReplayHeaderText>>,
        Query<&mut Text, With<ReplayPauseBtnLabel>>,
        Query<(&ReplayPovBtnLabel, &mut Text)>,
    )>,
    mut btn_q: Query<
        (
            Ref<Interaction>,
            &ReplayBarAction,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<Button>,
    >,
) {
    let show = !lobby.in_lobby && !pause.open && (runner.is_replay_mode() || runner.spectator);
    if let Ok(mut root) = nodes.p0().get_single_mut() {
        root.display = if show { Display::Flex } else { Display::None };
    }
    if !show {
        return;
    }

    let is_replay = runner.is_replay_mode();

    // Show/hide replay-only controls (timeline track, 16x, +30s, Restart).
    if let Ok(mut track) = nodes.p1().get_single_mut() {
        track.display = if is_replay { Display::Flex } else { Display::None };
    }
    for mut n in nodes.p3().iter_mut() {
        n.display = if is_replay { Display::Flex } else { Display::None };
    }

    // Show active player POV buttons and label with their faction tag!
    for (pov, mut n) in nodes.p4().iter_mut() {
        if let Some(t) = pov.0 {
            n.display = if runner.world.active_players[t as usize] {
                Display::Flex
            } else {
                Display::None
            };
        }
    }
    for (lbl, mut text) in texts.p2().iter_mut() {
        if let Some(t) = lbl.0 {
            if runner.world.active_players[t as usize] {
                let fac = runner.world.factions[t as usize].short_tag();
                let elim = if runner.world.eliminated[t as usize] {
                    " [X]"
                } else {
                    ""
                };
                **text = format!("{} [{}]{}", TEAM_NAMES[t as usize], fac, elim);
            }
        }
    }

    // Handle clicks & highlight active speed / pause / POV states (Wayland touchscreen-safe!).
    let mut trigger_restart = false;
    let mut trigger_skip = false;
    let mut new_pov: Option<Option<TeamId>> = None;
    let mut new_speed: Option<f32> = None;
    let mut toggle_pause = false;

    for (interaction, action, mut bg, mut border) in btn_q.iter_mut() {
        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.30);
            match *action {
                ReplayBarAction::TogglePause => toggle_pause = true,
                ReplayBarAction::SetSpeed(s) => new_speed = Some(s),
                ReplayBarAction::Skip30s => trigger_skip = true,
                ReplayBarAction::Restart => trigger_restart = true,
                ReplayBarAction::SetPov(p) => new_pov = Some(p),
            }
        }

        let is_selected = match *action {
            ReplayBarAction::TogglePause => runner.paused,
            ReplayBarAction::SetSpeed(s) => (runner.speed_mult - s).abs() < 0.05,
            ReplayBarAction::SetPov(p) => runner.pov_team == p,
            _ => false,
        };
        let hovered = matches!(*interaction, Interaction::Hovered | Interaction::Pressed);
        match *action {
            ReplayBarAction::SetPov(Some(t)) => {
                let (r, g, b_c) = TEAM_ACCENTS[t as usize];
                *bg = if is_selected {
                    BackgroundColor(Color::srgba(r * 0.36, g * 0.36, b_c * 0.36, 0.96))
                } else if hovered {
                    BackgroundColor(Color::srgba(r * 0.22, g * 0.22, b_c * 0.22, 0.94))
                } else {
                    BackgroundColor(Color::srgba(0.07, 0.11, 0.17, 0.92))
                };
                *border = if is_selected {
                    BorderColor(Color::srgb(
                        (r + 0.20).min(1.0),
                        (g + 0.20).min(1.0),
                        (b_c + 0.20).min(1.0),
                    ))
                } else {
                    BorderColor(Color::srgba(r, g, b_c, 0.55))
                };
            }
            ReplayBarAction::Skip30s | ReplayBarAction::Restart => {
                *bg = if hovered {
                    BackgroundColor(Color::srgba(0.28, 0.22, 0.48, 0.96))
                } else {
                    BackgroundColor(Color::srgba(0.16, 0.14, 0.30, 0.92))
                };
            }
            _ => {
                *bg = if is_selected {
                    BackgroundColor(Color::srgba(0.16, 0.42, 0.62, 0.96))
                } else if hovered {
                    BackgroundColor(Color::srgba(0.13, 0.26, 0.40, 0.94))
                } else {
                    BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.92))
                };
                *border = if is_selected {
                    BorderColor(Color::srgb(0.36, 0.96, 1.0))
                } else {
                    BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.72))
                };
            }
        }
    }

    if toggle_pause {
        runner.paused = !runner.paused;
    }
    if let Some(s) = new_speed {
        let max_s = if runner.is_replay_mode() { 16.0 } else { 8.0 };
        runner.speed_mult = s.min(max_s);
        runner.paused = false;
    }
    if let Some(pov) = new_pov {
        runner.set_pov_team(pov);
    }
    if trigger_skip {
        runner.skip_replay_ticks(30 * SIM_HZ as u64);
    }
    if trigger_restart {
        let saved_pov = runner.pov_team;
        runner.restart();
        runner.set_pov_team(saved_pov);
        if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
            position_camera_for_runner(&runner, &mut cam, &mut tf);
        }
    }

    // Refresh header text, play/pause label & replay progress fill bar.
    let cur_secs = runner.world.tick / SIM_HZ as u64;
    let pov_str = match runner.pov_team {
        None => "OBSERVER (All Vision)".to_string(),
        Some(t) => format!(
            "{} [{}] Fog-of-War",
            TEAM_NAMES[t as usize],
            runner.world.factions[t as usize].short_tag()
        ),
    };
    if let Ok(mut hdr) = texts.p0().get_single_mut() {
        if let Some(ref pb) = runner.replay_playback {
            let tot = pb.log.final_tick.max(1);
            let tot_secs = tot / SIM_HZ as u64;
            let pct = ((runner.world.tick as f32 / tot as f32) * 100.0).clamp(0.0, 100.0);
            **hdr = format!(
                "REPLAY  {:02}:{:02} / {:02}:{:02} ({:.0}%)  |  Speed: {:.2}x{}  |  POV: {}",
                cur_secs / 60,
                cur_secs % 60,
                tot_secs / 60,
                tot_secs % 60,
                pct,
                runner.speed_mult,
                if runner.paused { " [PAUSED]" } else { "" },
                pov_str
            );
            if let Ok(mut fill) = nodes.p2().get_single_mut() {
                fill.width = Val::Percent(pct);
            }
        } else {
            **hdr = format!(
                "SPECTATOR  {:02}:{:02}  |  Speed: {:.2}x{}  |  POV: {}",
                cur_secs / 60,
                cur_secs % 60,
                runner.speed_mult,
                if runner.paused { " [PAUSED]" } else { "" },
                pov_str
            );
        }
    }
    if let Ok(mut plbl) = texts.p1().get_single_mut() {
        **plbl = if runner.paused {
            "Play [Space]".into()
        } else {
            "Pause [Space]".into()
        };
    }
}
