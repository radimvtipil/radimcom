use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::lobby::LobbyState;
use crate::pause_menu::{fmt_compact_res, position_camera_for_runner, PauseMenuState};
use crate::render::{SimRunner, REPLAY_PATH};
use crate::selection::SelectionState;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{AiDifficulty, GameMode, MAX_PLAYERS, SIM_HZ};

const GRAPH_W: u32 = 640;
const GRAPH_H: u32 = 160;

pub const PLAYER_NAMES: [&str; MAX_PLAYERS] = [
    "Blue", "Red", "Emerald", "Gold", "Violet", "Orange", "Teal", "Pink",
];

pub const PLAYER_RGB: [[u8; 3]; MAX_PLAYERS] = [
    [76, 178, 255],  // Blue
    [255, 86, 86],   // Red
    [68, 232, 138],  // Emerald
    [255, 208, 72],  // Gold
    [192, 118, 255], // Violet
    [255, 148, 66],  // Orange
    [64, 224, 224],  // Teal
    [255, 122, 198], // Pink
];

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum GraphMetric {
    #[default]
    Score,
    Units,
    MassIncome,
    TotalMass,
    Kills,
}

impl GraphMetric {
    pub const ALL: [GraphMetric; 5] = [
        GraphMetric::Score,
        GraphMetric::Units,
        GraphMetric::MassIncome,
        GraphMetric::TotalMass,
        GraphMetric::Kills,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Score => "Score",
            Self::Units => "Live Units",
            Self::MassIncome => "Mass/s",
            Self::TotalMass => "Total Mass",
            Self::Kills => "Kills",
        }
    }
}

#[derive(Resource)]
pub struct ScoreScreenState {
    pub metric: GraphMetric,
    pub graph_image: Handle<Image>,
    pub last_rendered_tick: u64,
    pub last_rendered_metric: GraphMetric,
}

#[derive(Component)]
pub struct ScoreScreenRoot;

#[derive(Component)]
pub struct ScoreHeadlineText;

#[derive(Component)]
pub struct ScoreSubtitleText;

#[derive(Component)]
pub struct ScoreGraphMetaText;

#[derive(Component)]
pub struct ScoreNoticeText;

#[derive(Component)]
pub struct ScorePlayerRow(pub usize);

#[derive(Component)]
pub struct ScoreCell {
    pub slot: usize,
    pub col: usize,
}

#[derive(Component, Copy, Clone)]
pub enum ScoreGraphTabButton {
    Select(GraphMetric),
}

#[derive(Component, Copy, Clone)]
pub enum ScoreFooterAction {
    PlayAgain,
    SaveReplay,
    WatchReplay,
    ReturnToLobby,
}

const COL_WIDTHS: [f32; 12] = [
    158.0, // 0: Player + Faction
    64.0,  // 1: Status
    48.0,  // 2: Live
    54.0,  // 3: Units
    52.0,  // 4: Bldgs
    36.0,  // 5: T4
    52.0,  // 6: Kills
    50.0,  // 7: Lost
    44.0,  // 8: Nukes
    68.0,  // 9: Mass
    74.0,  // 10: Energy
    70.0,  // 11: Score
];

const COL_HEADERS: [&str; 12] = [
    "COMMANDER",
    "STATUS",
    "LIVE",
    "UNITS",
    "BLDG",
    "T4",
    "KILLS",
    "LOST",
    "NUKE",
    "MASS",
    "ENERGY",
    "SCORE",
];

pub fn setup_score_screen_ui(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut img = Image::new_fill(
        Extent3d {
            width: GRAPH_W,
            height: GRAPH_H,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[8, 16, 26, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::linear();
    let graph_image = images.add(img);

    commands.insert_resource(ScoreScreenState {
        metric: GraphMetric::Score,
        graph_image: graph_image.clone(),
        last_rendered_tick: u64::MAX,
        last_rendered_metric: GraphMetric::Score,
    });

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
            BackgroundColor(Color::srgba(0.01, 0.03, 0.06, 0.72)),
            ZIndex(50),
            Visibility::Hidden,
            ScoreScreenRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(838.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::axes(Val::Px(24.0), Val::Px(18.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.06, 0.11, 0.96)),
                BorderColor(Color::srgba(0.32, 0.85, 1.0, 0.90)),
            ))
            .with_children(|card| {
                // 1. Headline & Match Metadata
                card.spawn((
                    Text::new("MATCH COMPLETE"),
                    TextFont {
                        font_size: 22.0,
                        ..default()
                    },
                    TextColor(Color::srgb(0.48, 0.94, 1.0)),
                    ScoreHeadlineText,
                ));
                card.spawn((
                    Text::new(""),
                    TextFont {
                        font_size: 13.0,
                        ..default()
                    },
                    TextColor(Color::srgb(0.74, 0.86, 0.95)),
                    ScoreSubtitleText,
                ));

                // 2. Aligned Per-Player Scoreboard Table
                card.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        border: UiRect::all(Val::Px(1.0)),
                        padding: UiRect::all(Val::Px(6.0)),
                        row_gap: Val::Px(3.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.04, 0.08, 0.14, 0.92)),
                    BorderColor(Color::srgba(0.24, 0.56, 0.78, 0.60)),
                ))
                .with_children(|table| {
                    // Header row
                    table
                        .spawn((
                            Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.16, 0.26, 0.95)),
                        ))
                        .with_children(|hdr| {
                            for (col_idx, &title) in COL_HEADERS.iter().enumerate() {
                                hdr.spawn(Node {
                                    width: Val::Px(COL_WIDTHS[col_idx]),
                                    justify_content: if col_idx <= 1 {
                                        JustifyContent::FlexStart
                                    } else {
                                        JustifyContent::FlexEnd
                                    },
                                    ..default()
                                })
                                .with_children(|cell| {
                                    cell.spawn((
                                        Text::new(title),
                                        TextFont {
                                            font_size: 11.5,
                                            ..default()
                                        },
                                        TextColor(Color::srgb(0.54, 0.84, 1.0)),
                                    ));
                                });
                            }
                        });

                    // Pre-spawn 8 player rows (hidden dynamically for inactive slots)
                    for slot in 0..MAX_PLAYERS {
                        let [r, g, b] = PLAYER_RGB[slot];
                        let row_bg = if slot % 2 == 0 {
                            Color::srgba(0.05, 0.09, 0.15, 0.88)
                        } else {
                            Color::srgba(0.06, 0.11, 0.18, 0.88)
                        };
                        table
                            .spawn((
                                Node {
                                    display: Display::None,
                                    flex_direction: FlexDirection::Row,
                                    align_items: AlignItems::Center,
                                    padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                                    ..default()
                                },
                                BackgroundColor(row_bg),
                                ScorePlayerRow(slot),
                            ))
                            .with_children(|row| {
                                for col_idx in 0..COL_WIDTHS.len() {
                                    row.spawn(Node {
                                        width: Val::Px(COL_WIDTHS[col_idx]),
                                        flex_direction: FlexDirection::Row,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(6.0),
                                        justify_content: if col_idx <= 1 {
                                            JustifyContent::FlexStart
                                        } else {
                                            JustifyContent::FlexEnd
                                        },
                                        ..default()
                                    })
                                    .with_children(|cell| {
                                        if col_idx == 0 {
                                            cell.spawn((
                                                Node {
                                                    width: Val::Px(10.0),
                                                    height: Val::Px(12.0),
                                                    ..default()
                                                },
                                                BackgroundColor(Color::srgb_u8(r, g, b)),
                                            ));
                                        }
                                        cell.spawn((
                                            Text::new("-"),
                                            TextFont {
                                                font_size: if col_idx == 11 { 13.0 } else { 12.5 },
                                                ..default()
                                            },
                                            TextColor(if col_idx == 11 {
                                                Color::srgb(1.0, 0.88, 0.48)
                                            } else {
                                                Color::srgb(0.90, 0.96, 1.0)
                                            }),
                                            ScoreCell { slot, col: col_idx },
                                        ));
                                    });
                                }
                            });
                    }
                });

                // 3. Forged Alliance Post-Match Timeline Graph Panel
                card.spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(6.0),
                        padding: UiRect::all(Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.04, 0.08, 0.14, 0.92)),
                    BorderColor(Color::srgba(0.24, 0.56, 0.78, 0.60)),
                ))
                .with_children(|panel| {
                    panel
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|bar| {
                            bar.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                column_gap: Val::Px(6.0),
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|tabs| {
                                tabs.spawn((
                                    Text::new("TIMELINE GRAPH:"),
                                    TextFont {
                                        font_size: 11.5,
                                        ..default()
                                    },
                                    TextColor(Color::srgb(0.50, 0.82, 0.98)),
                                ));
                                for metric in GraphMetric::ALL {
                                    tabs.spawn((
                                        Button,
                                        Node {
                                            padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                                            border: UiRect::all(Val::Px(1.2)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.92)),
                                        BorderColor(Color::srgba(0.26, 0.50, 0.70, 0.72)),
                                        ScoreGraphTabButton::Select(metric),
                                    ))
                                    .with_children(|btn| {
                                        btn.spawn((
                                            Text::new(metric.label()),
                                            TextFont {
                                                font_size: 12.0,
                                                ..default()
                                            },
                                            TextColor(Color::srgb(0.92, 0.97, 1.0)),
                                        ));
                                    });
                                }
                            });

                            bar.spawn((
                                Text::new(""),
                                TextFont {
                                    font_size: 11.5,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.72, 0.88, 0.96)),
                                ScoreGraphMetaText,
                            ));
                        });

                    panel.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(160.0),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BorderColor(Color::srgba(0.22, 0.46, 0.66, 0.70)),
                        ImageNode::new(graph_image),
                    ));
                });

                // 4. Live Feedback Notice + Action Footer
                card.spawn((
                    Text::new(""),
                    TextFont {
                        font_size: 12.0,
                        ..default()
                    },
                    TextColor(Color::srgb(0.66, 0.92, 0.76)),
                    ScoreNoticeText,
                ));

                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::top(Val::Px(2.0)),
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
                            spawn_footer_btn(
                                left,
                                "SAVE ARCHIVE REPLAY [F5]",
                                ScoreFooterAction::SaveReplay,
                                Color::srgba(0.11, 0.34, 0.24, 0.94),
                                Color::srgba(0.35, 0.88, 0.58, 0.88),
                            );
                            spawn_footer_btn(
                                left,
                                "WATCH REPLAY",
                                ScoreFooterAction::WatchReplay,
                                Color::srgba(0.28, 0.20, 0.46, 0.94),
                                Color::srgba(0.72, 0.56, 1.0, 0.88),
                            );
                        });
                    footer
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|right| {
                            spawn_footer_btn(
                                right,
                                "SKIRMISH LOBBY [F10]",
                                ScoreFooterAction::ReturnToLobby,
                                Color::srgba(0.18, 0.26, 0.36, 0.94),
                                Color::srgba(0.45, 0.70, 0.88, 0.85),
                            );
                            spawn_footer_btn(
                                right,
                                "PLAY AGAIN [Enter]",
                                ScoreFooterAction::PlayAgain,
                                Color::srgba(0.10, 0.44, 0.66, 0.96),
                                Color::srgba(0.42, 0.94, 1.0, 0.95),
                            );
                        });
                });
            });
        });
}

fn spawn_footer_btn(
    parent: &mut ChildBuilder,
    label: &str,
    action: ScoreFooterAction,
    bg: Color,
    border: Color,
) {
    parent
        .spawn((
            Button,
            Node {
                padding: UiRect::axes(Val::Px(15.0), Val::Px(9.0)),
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

/// Update visibility, aligned table cells, and live timeline graph for the Post-Match Score Screen.
#[allow(clippy::too_many_arguments)]
pub fn update_score_screen_ui(
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    runner: Res<SimRunner>,
    mut score_state: ResMut<ScoreScreenState>,
    mut images: ResMut<Assets<Image>>,
    mut root_q: Query<&mut Visibility, With<ScoreScreenRoot>>,
    mut headline_q: Query<
        (&mut Text, &mut TextColor),
        (
            With<ScoreHeadlineText>,
            Without<ScoreSubtitleText>,
            Without<ScoreGraphMetaText>,
            Without<ScoreNoticeText>,
            Without<ScoreCell>,
        ),
    >,
    mut subtitle_q: Query<
        &mut Text,
        (
            With<ScoreSubtitleText>,
            Without<ScoreHeadlineText>,
            Without<ScoreGraphMetaText>,
            Without<ScoreNoticeText>,
            Without<ScoreCell>,
        ),
    >,
    mut graph_meta_q: Query<
        &mut Text,
        (
            With<ScoreGraphMetaText>,
            Without<ScoreHeadlineText>,
            Without<ScoreSubtitleText>,
            Without<ScoreNoticeText>,
            Without<ScoreCell>,
        ),
    >,
    mut notice_q: Query<
        &mut Text,
        (
            With<ScoreNoticeText>,
            Without<ScoreHeadlineText>,
            Without<ScoreSubtitleText>,
            Without<ScoreGraphMetaText>,
            Without<ScoreCell>,
        ),
    >,
    mut row_q: Query<(&ScorePlayerRow, &mut Node, &mut BackgroundColor)>,
    mut cell_q: Query<
        (&ScoreCell, &mut Text, &mut TextColor),
        (
            Without<ScoreHeadlineText>,
            Without<ScoreSubtitleText>,
            Without<ScoreGraphMetaText>,
            Without<ScoreNoticeText>,
        ),
    >,
) {
    let show = !lobby.in_lobby && !pause.open && runner.world.winner_alliance.is_some();
    if let Ok(mut vis) = root_q.get_single_mut() {
        *vis = if show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    if !show {
        return;
    }

    let win_alliance = runner.world.winner_alliance.unwrap_or(0);
    let secs = runner.world.tick / SIM_HZ as u64;
    let mins = secs / 60;
    let rem_secs = secs % 60;
    let ai_tag = match runner.ai_difficulty {
        Some(AiDifficulty::Easy) => "Easy",
        Some(AiDifficulty::Normal) => "Normal",
        Some(AiDifficulty::Hard) => "Hard",
        None => "Sandbox",
    };

    if let Ok((mut htxt, mut hcol)) = headline_q.get_single_mut() {
        let (title, col) = if runner.is_replay_mode() {
            (
                "REPLAY COMPLETE — POST-MATCH BATTLE REPORT".to_string(),
                Color::srgb(0.76, 0.62, 1.0),
            )
        } else if runner.world.game_mode == GameMode::Survival {
            if win_alliance == 0 {
                (
                    format!(
                        "SURVIVAL VICTORY — ALL {} WAVES REPELLED!",
                        runner.world.survival.max_waves
                    ),
                    Color::srgb(1.0, 0.86, 0.36),
                )
            } else {
                (
                    format!(
                        "SURVIVAL OVERRUN — DEFENDER FELL ON WAVE {}/{}",
                        runner.world.survival.wave, runner.world.survival.max_waves
                    ),
                    Color::srgb(1.0, 0.42, 0.42),
                )
            }
        } else if runner.spectator {
            let msg = match runner.world.game_mode {
                GameMode::Skirmish2v2 => {
                    if win_alliance == 0 {
                        "AI MATCH COMPLETE — TEAM 1 (BLUE + EMERALD) WINS!".to_string()
                    } else {
                        "AI MATCH COMPLETE — TEAM 2 (RED + GOLD) WINS!".to_string()
                    }
                }
                GameMode::Skirmish4v4 => {
                    if win_alliance == 0 {
                        "AI MATCH COMPLETE — WEST TEAM 1 (4v4) WINS!".to_string()
                    } else {
                        "AI MATCH COMPLETE — EAST TEAM 2 (4v4) WINS!".to_string()
                    }
                }
                _ => {
                    let w = (runner.world.winner.unwrap_or(0) as usize).min(MAX_PLAYERS - 1);
                    format!(
                        "AI MATCH COMPLETE — {} [{}] WINS!",
                        PLAYER_NAMES[w].to_ascii_uppercase(),
                        runner.world.factions[w].short_tag()
                    )
                }
            };
            (msg, Color::srgb(0.45, 0.94, 1.0))
        } else if win_alliance == runner.world.alliances[0] {
            (
                "VICTORY — ENEMY COMMANDERS DESTROYED!".to_string(),
                Color::srgb(1.0, 0.86, 0.36),
            )
        } else {
            (
                "DEFEAT — YOUR COMMANDER WAS ELIMINATED".to_string(),
                Color::srgb(1.0, 0.42, 0.42),
            )
        };
        **htxt = title;
        hcol.0 = col;
    }

    if let Ok(mut stxt) = subtitle_q.get_single_mut() {
        let mods_s = runner.world.mods.lobby_summary();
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
        **stxt = format!(
            "Map: {}   •   Mode: {}   •   Duration: {:02}:{:02}   •   AI: {}   •   Mods: {}   •   Commands: {}",
            map_s,
            runner.world.game_mode.label(),
            mins,
            rem_secs,
            ai_tag,
            mods_s,
            runner.replay.entries.len(),
        );
    }

    if let Ok(mut ntxt) = notice_q.get_single_mut() {
        if let Some(ref m) = runner.replay_saved_msg {
            **ntxt = m.clone();
        } else {
            **ntxt = "Click graph tabs above to compare Score, Army Size, Economy, and Kills over time.".into();
        }
    }

    // Update row visibility & winner row accent
    for (row_tag, mut node, mut bg) in row_q.iter_mut() {
        let slot = row_tag.0;
        let active = runner.world.active_players[slot];
        node.display = if active { Display::Flex } else { Display::None };
        if active {
            let is_win = runner.world.alliances[slot] == win_alliance && !runner.world.eliminated[slot];
            *bg = if is_win {
                BackgroundColor(Color::srgba(0.10, 0.22, 0.28, 0.94))
            } else if slot % 2 == 0 {
                BackgroundColor(Color::srgba(0.05, 0.09, 0.15, 0.88))
            } else {
                BackgroundColor(Color::srgba(0.06, 0.11, 0.18, 0.88))
            };
        }
    }

    // Precompute live unit counts
    let mut live_counts = [0usize; MAX_PLAYERS];
    for &t in &runner.world.teams {
        let idx = t as usize;
        if idx < MAX_PLAYERS {
            live_counts[idx] += 1;
        }
    }

    for (cell, mut txt, mut col) in cell_q.iter_mut() {
        let slot = cell.slot;
        if !runner.world.active_players[slot] {
            continue;
        }
        let st = runner.world.stats[slot];
        let is_win = runner.world.alliances[slot] == win_alliance && !runner.world.eliminated[slot];
        match cell.col {
            0 => {
                let role = if slot == 0 && !runner.spectator && !runner.is_replay_mode() {
                    "YOU"
                } else {
                    PLAYER_NAMES[slot]
                };
                **txt = format!("{} [{}]", role, runner.world.factions[slot].short_tag());
            }
            1 => {
                if is_win {
                    **txt = "WIN".into();
                    col.0 = Color::srgb(1.0, 0.88, 0.36);
                } else if runner.world.eliminated[slot] {
                    **txt = "DEAD".into();
                    col.0 = Color::srgb(0.98, 0.42, 0.42);
                } else {
                    **txt = "LOSS".into();
                    col.0 = Color::srgb(0.70, 0.78, 0.86);
                }
            }
            2 => **txt = format!("{}", live_counts[slot]),
            3 => **txt = format!("{}", st.units_built),
            4 => **txt = format!("{}", st.structures_built),
            5 => **txt = format!("{}", st.experimentals_built),
            6 => **txt = format!("{}", st.kills),
            7 => **txt = format!("{}", st.units_lost),
            8 => **txt = format!("{}", st.nukes_launched),
            9 => **txt = fmt_compact_res(st.mass_produced.to_f32()),
            10 => **txt = fmt_compact_res(st.energy_produced.to_f32()),
            11 => **txt = format!("{}", runner.world.player_score(slot)),
            _ => {}
        }
    }

    // Re-render the timeline chart only when tick or selected metric changes!
    if score_state.last_rendered_tick != runner.world.tick
        || score_state.last_rendered_metric != score_state.metric
    {
        let peak = render_timeline_graph(
            &runner,
            score_state.metric,
            &score_state.graph_image,
            &mut images,
        );
        score_state.last_rendered_tick = runner.world.tick;
        score_state.last_rendered_metric = score_state.metric;
        if let Ok(mut gmeta) = graph_meta_q.get_single_mut() {
            **gmeta = format!(
                "{}  •  Peak: {}  •  00:00 -> {:02}:{:02} ({} samples)",
                score_state.metric.label(),
                fmt_compact_res(peak as f32),
                mins,
                rem_secs,
                runner.world.timeline.len()
            );
        }
    }
}

/// Handle clickable graph tabs and Post-Match Score Screen action buttons (touch-safe via `Ref<Interaction>`).
#[allow(clippy::too_many_arguments)]
pub fn handle_score_screen_interactions(
    pause: Res<PauseMenuState>,
    mut lobby: ResMut<LobbyState>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    mut audio: ResMut<AudioEngine>,
    mut score_state: ResMut<ScoreScreenState>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform)>,
    mut tab_q: Query<
        (
            Ref<Interaction>,
            &ScoreGraphTabButton,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        (With<Button>, Without<ScoreFooterAction>),
    >,
    footer_q: Query<
        (Ref<Interaction>, &ScoreFooterAction),
        (With<Button>, Without<ScoreGraphTabButton>),
    >,
) {
    if lobby.in_lobby || pause.open || runner.world.winner_alliance.is_none() {
        return;
    }

    for (interaction, tab_btn, mut bg, mut border) in tab_q.iter_mut() {
        let ScoreGraphTabButton::Select(metric) = *tab_btn;
        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.35);
            score_state.metric = metric;
        }
        let selected = score_state.metric == metric;
        if selected {
            *bg = BackgroundColor(Color::srgba(0.14, 0.42, 0.62, 0.96));
            *border = BorderColor(Color::srgba(0.45, 0.94, 1.0, 0.96));
        } else if *interaction == Interaction::Hovered {
            *bg = BackgroundColor(Color::srgba(0.12, 0.22, 0.34, 0.94));
            *border = BorderColor(Color::srgba(0.36, 0.72, 0.92, 0.85));
        } else {
            *bg = BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.90));
            *border = BorderColor(Color::srgba(0.24, 0.44, 0.62, 0.68));
        }
    }

    for (interaction, action) in footer_q.iter() {
        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.40);
            match *action {
                ScoreFooterAction::PlayAgain => {
                    runner.restart();
                    sel.selected.clear();
                    if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                        position_camera_for_runner(&runner, &mut cam, &mut tf);
                    }
                }
                ScoreFooterAction::SaveReplay => match runner.save_archive_replay() {
                    Ok(msg) => runner.replay_saved_msg = Some(msg),
                    Err(e) => runner.replay_saved_msg = Some(format!("Save Replay failed: {}", e)),
                },
                ScoreFooterAction::WatchReplay => {
                    let _ = runner.save_to_file(REPLAY_PATH);
                    if let Ok(mut loaded) = SimRunner::start_replay_from_file(REPLAY_PATH) {
                        loaded.needs_map_rebuild = loaded.map_preset != runner.map_preset
                            || loaded.biome != runner.biome
                            || (loaded.map_preset.is_procedural()
                                && loaded.map_seed != runner.map_seed);
                        lobby.map_preset = loaded.map_preset;
                        lobby.map_seed = loaded.map_seed;
                        lobby.biome = loaded.biome;
                        lobby.spectator = true;
                        lobby.fog_enabled = false;
                        *runner = loaded;
                        sel.selected.clear();
                        if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                            position_camera_for_runner(&runner, &mut cam, &mut tf);
                        }
                    }
                }
                ScoreFooterAction::ReturnToLobby => {
                    lobby.in_lobby = true;
                }
            }
        }
    }
}

fn sample_metric(sample: &sim_core::TimelineSample, metric: GraphMetric, slot: usize) -> u32 {
    match metric {
        GraphMetric::Score => sample.score[slot],
        GraphMetric::Units => sample.live_units[slot] as u32,
        GraphMetric::MassIncome => sample.mass_income[slot],
        GraphMetric::TotalMass => sample.mass_produced[slot],
        GraphMetric::Kills => sample.kills[slot],
    }
}

fn render_timeline_graph(
    runner: &SimRunner,
    metric: GraphMetric,
    handle: &Handle<Image>,
    images: &mut Assets<Image>,
) -> u32 {
    let Some(img) = images.get_mut(handle) else {
        return 0;
    };
    let w = GRAPH_W as usize;
    let h = GRAPH_H as usize;
    let data = &mut img.data;
    if data.len() != w * h * 4 {
        return 0;
    }

    // 1. Dark tactical background gradient
    for y in 0..h {
        let t = y as f32 / h as f32;
        let bg_r = (8.0 + t * 4.0) as u8;
        let bg_g = (15.0 + t * 8.0) as u8;
        let bg_b = (25.0 + t * 11.0) as u8;
        for x in 0..w {
            let idx = (y * w + x) * 4;
            data[idx] = bg_r;
            data[idx + 1] = bg_g;
            data[idx + 2] = bg_b;
            data[idx + 3] = 255;
        }
    }

    let pad_l = 14usize;
    let pad_r = 14usize;
    let pad_t = 12usize;
    let pad_b = 14usize;
    let plot_w = w - pad_l - pad_r;
    let plot_h = h - pad_t - pad_b;

    // 2. Subtle grid lines (4 horizontal quartiles + 4 vertical quarters)
    for q in 0..=4 {
        let gy = pad_t + (plot_h * q) / 4;
        for x in pad_l..=(w - pad_r) {
            if q == 4 || x % 4 != 0 {
                blend_px(data, w, h, x as i32, gy as i32, [48, 92, 128], 0.30);
            }
        }
        let gx = pad_l + (plot_w * q) / 4;
        for y in pad_t..=(h - pad_b) {
            if q == 0 || y % 4 != 0 {
                blend_px(data, w, h, gx as i32, y as i32, [48, 92, 128], 0.24);
            }
        }
    }

    let samples = &runner.world.timeline;
    if samples.is_empty() {
        return 0;
    }

    let mut max_val = 1u32;
    for s in samples {
        for slot in 0..MAX_PLAYERS {
            if runner.world.active_players[slot] {
                max_val = max_val.max(sample_metric(s, metric, slot));
            }
        }
    }
    let max_tick = samples.last().map(|s| s.tick).unwrap_or(1).max(1);

    // 3. Draw thick team-colored polylines for every active player!
    for slot in 0..MAX_PLAYERS {
        if !runner.world.active_players[slot] {
            continue;
        }
        let rgb = PLAYER_RGB[slot];
        let mut prev_pt: Option<(f32, f32)> = None;
        for s in samples {
            let val = sample_metric(s, metric, slot);
            let fx = pad_l as f32 + (s.tick as f32 / max_tick as f32) * plot_w as f32;
            let fy = (pad_t + plot_h) as f32
                - (val as f32 / max_val as f32).clamp(0.0, 1.0) * plot_h as f32;
            if let Some((px, py)) = prev_pt {
                draw_thick_line(data, w, h, px, py, fx, fy, rgb);
            }
            prev_pt = Some((fx, fy));
        }
        if let Some((lx, ly)) = prev_pt {
            // Crisp endpoint marker dot
            for dy in -3..=3i32 {
                for dx in -3..=3i32 {
                    if dx * dx + dy * dy <= 9 {
                        blend_px(data, w, h, lx as i32 + dx, ly as i32 + dy, rgb, 0.95);
                    }
                }
            }
        }
    }

    max_val
}

fn draw_thick_line(
    data: &mut [u8],
    w: usize,
    h: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    rgb: [u8; 3],
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = dx.abs().max(dy.abs()).ceil().max(1.0) as i32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let cx = (x0 + dx * t).round() as i32;
        let cy = (y0 + dy * t).round() as i32;
        blend_px(data, w, h, cx, cy, rgb, 1.0);
        blend_px(data, w, h, cx, cy - 1, rgb, 0.65);
        blend_px(data, w, h, cx, cy + 1, rgb, 0.65);
        blend_px(data, w, h, cx - 1, cy, rgb, 0.45);
        blend_px(data, w, h, cx + 1, cy, rgb, 0.45);
    }
}

#[inline]
fn blend_px(data: &mut [u8], w: usize, h: usize, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
        return;
    }
    let idx = (y as usize * w + x as usize) * 4;
    let inv = 1.0 - alpha;
    data[idx] = (data[idx] as f32 * inv + rgb[0] as f32 * alpha) as u8;
    data[idx + 1] = (data[idx + 1] as f32 * inv + rgb[1] as f32 * alpha) as u8;
    data[idx + 2] = (data[idx + 2] as f32 * inv + rgb[2] as f32 * alpha) as u8;
    data[idx + 3] = 255;
}
