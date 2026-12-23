use crate::audio::{AudioEngine, SfxKind};
use crate::camera::{cursor_to_terrain, StrategicCamera};
use crate::lobby::LobbyState;
use crate::minimap::MinimapState;
use crate::models::turret_pivot_y;
use crate::pause_menu::PauseMenuState;
use crate::render::{draw_terrain_ring, SimRunner, UnitAssetCache};
use crate::selection::{CommandMode, SelectionState};
use bevy::pbr::NotShadowCaster;
use bevy::prelude::*;
use sim_core::{
    adjacency_link_spec, AcuUpgrade, AdjacencyKind, DepositKind, EntityId, Faction, SacuPreset,
    UnitKind, Vec2Fx, WATER_LEVEL_M_F32,
};

/// Classic SupCom one-click Base Build Templates (`[TMPL]` tab for ACUs & Engineers).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BuildTemplateKind {
    /// Mass Extractor snapped to deposit + 4 snug adjacent Mass Storages (+50% Mass!).
    MexRing,
    /// 4 snug Mass Storages snapping around an existing friendly Mex (+50% Mass!).
    StorageRing,
    /// Compact 2×2 grid of 4 T1 Power Generators.
    PgenQuad,
    /// T1 Defensive Firebase: Radar + 4 Point Defenses + 2 AA Turrets.
    T1Firebase,
    /// T2 Shielded Firebase: T2 Shield + 2 adjacent T2 PGens (-36% Energy!) + 4 Triad PD + 2 Flak.
    T2ShieldBase,
    /// T3 Eco Powerhouse: T3 Power Generator + 4 adjacent T3 Mass Fabricators (-25% Energy each!).
    T3EcoCluster,
}

impl BuildTemplateKind {
    pub const ALL: [BuildTemplateKind; 6] = [
        Self::MexRing,
        Self::StorageRing,
        Self::PgenQuad,
        Self::T1Firebase,
        Self::T2ShieldBase,
        Self::T3EcoCluster,
    ];

    pub const fn required_tier(self) -> u8 {
        match self {
            Self::MexRing | Self::StorageRing | Self::PgenQuad | Self::T1Firebase => 1,
            Self::T2ShieldBase => 2,
            Self::T3EcoCluster => 3,
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::MexRing => "Mex+4Stor",
            Self::StorageRing => "4x M.Stor",
            Self::PgenQuad => "4x PGen",
            Self::T1Firebase => "T1 FBase",
            Self::T2ShieldBase => "T2 ShldFB",
            Self::T3EcoCluster => "T3 PG+4Fab",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::MexRing => "Mex + 4 Mass Storage Ring (+50% Mass)",
            Self::StorageRing => "4x Mass Storage Ring (Snap to Existing Mex)",
            Self::PgenQuad => "4x T1 Power Generator Quad",
            Self::T1Firebase => "T1 Firebase (Radar + 4 PD + 2 AA)",
            Self::T2ShieldBase => "T2 Shield Firebase (Shield + 2 T2 PGen + 4 PD + 2 Flak)",
            Self::T3EcoCluster => "T3 Eco Quad (T3 PGen + 4 Adjacent T3 Mass Fabs)",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::MexRing => "Snaps to nearest Mass deposit and queues Mex + 4 adjacent Mass Storages for instant +50% Mass adjacency!",
            Self::StorageRing => "Snaps onto an existing friendly T1/T2/T3 Mex and rings it with 4 Mass Storages (+50% Mass output).",
            Self::PgenQuad => "Places a tight 2x2 block of 4 T1 Power Generators in a single click.",
            Self::T1Firebase => "Instant frontline bunker: 1 Radar, 4 T1 Point Defenses, and 2 T1 Anti-Air Turrets.",
            Self::T2ShieldBase => "Fortified T2 firebase: T2 Shield with 2 adjacent T2 PGens (-36% energy upkeep), 4 T2 PD & 2 T2 Flak!",
            Self::T3EcoCluster => "Late-game Mass farm: 1 T3 Power Generator surrounded by 4 adjacent T3 Mass Fabricators (-25% energy drain each!).",
        }
    }

    /// Relative `(UnitKind, dx_m, dz_m)` layout offsets around the snapped anchor point.
    pub fn layout(self) -> &'static [(UnitKind, f32, f32)] {
        match self {
            Self::MexRing => &[
                (UnitKind::MassExtractor, 0.0, 0.0),
                (UnitKind::MassStorage, 17.0, 0.0),
                (UnitKind::MassStorage, -17.0, 0.0),
                (UnitKind::MassStorage, 0.0, 17.0),
                (UnitKind::MassStorage, 0.0, -17.0),
            ],
            Self::StorageRing => &[
                (UnitKind::MassStorage, 17.0, 0.0),
                (UnitKind::MassStorage, -17.0, 0.0),
                (UnitKind::MassStorage, 0.0, 17.0),
                (UnitKind::MassStorage, 0.0, -17.0),
            ],
            Self::PgenQuad => &[
                (UnitKind::PowerGenerator, -9.0, -9.0),
                (UnitKind::PowerGenerator, 9.0, -9.0),
                (UnitKind::PowerGenerator, -9.0, 9.0),
                (UnitKind::PowerGenerator, 9.0, 9.0),
            ],
            Self::T1Firebase => &[
                (UnitKind::Radar, 0.0, 0.0),
                (UnitKind::PointDefense, 20.0, 0.0),
                (UnitKind::PointDefense, -20.0, 0.0),
                (UnitKind::PointDefense, 0.0, 20.0),
                (UnitKind::PointDefense, 0.0, -20.0),
                (UnitKind::AaTurret, 16.0, 16.0),
                (UnitKind::AaTurret, -16.0, -16.0),
            ],
            Self::T2ShieldBase => &[
                (UnitKind::ShieldGenerator, 0.0, 0.0),
                (UnitKind::T2PowerGenerator, 24.0, 0.0),
                (UnitKind::T2PowerGenerator, -24.0, 0.0),
                (UnitKind::T2PointDefense, 0.0, 22.0),
                (UnitKind::T2PointDefense, 0.0, -22.0),
                (UnitKind::T2PointDefense, 22.0, 22.0),
                (UnitKind::T2PointDefense, -22.0, -22.0),
                (UnitKind::T2AaFlak, -22.0, 22.0),
                (UnitKind::T2AaFlak, 22.0, -22.0),
            ],
            Self::T3EcoCluster => &[
                (UnitKind::T3PowerGenerator, 0.0, 0.0),
                (UnitKind::T3MassFabricator, 28.0, 0.0),
                (UnitKind::T3MassFabricator, -28.0, 0.0),
                (UnitKind::T3MassFabricator, 0.0, 28.0),
                (UnitKind::T3MassFabricator, 0.0, -28.0),
            ],
        }
    }

    pub fn total_mass_cost(self, faction: Faction) -> i32 {
        self.layout()
            .iter()
            .map(|&(k, _, _)| k.blueprint_for(faction).mass_cost)
            .sum()
    }
}

/// Active Tech Tier Tab on the bottom-left Build & Factory Command Panel.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum BuildTierTab {
    #[default]
    T1,
    T2,
    T3,
    Exp,
    Templates,
}

impl BuildTierTab {
    pub const ALL: [BuildTierTab; 5] = [
        BuildTierTab::T1,
        BuildTierTab::T2,
        BuildTierTab::T3,
        BuildTierTab::Exp,
        BuildTierTab::Templates,
    ];

    pub const fn tier_num(self) -> u8 {
        match self {
            Self::Templates => 0,
            Self::T1 => 1,
            Self::T2 => 2,
            Self::T3 => 3,
            Self::Exp => 4,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::T1 => "  T1  ",
            Self::T2 => "  T2  ",
            Self::T3 => "  T3  ",
            Self::Exp => "  EXP  ",
            Self::Templates => " TMPL ",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::Exp => "T4 EXP",
            Self::Templates => "TEMPLATES",
        }
    }

    pub const fn default_for_max(max_tier: u8) -> Self {
        match max_tier {
            0 | 1 => Self::T1,
            2 => Self::T2,
            _ => Self::T3,
        }
    }

    pub fn clamp_to_max(self, max_tier: u8, allow_templates: bool) -> Self {
        if self == Self::Templates {
            if allow_templates {
                return Self::Templates;
            }
            return Self::default_for_max(max_tier);
        }
        if self.tier_num() <= max_tier {
            self
        } else {
            Self::default_for_max(max_tier)
        }
    }

    pub fn cycle_next(self, max_tier: u8, allow_templates: bool) -> Self {
        if self == Self::Templates {
            return Self::T1;
        }
        let cur = self.tier_num();
        if cur >= max_tier {
            if allow_templates {
                Self::Templates
            } else {
                Self::T1
            }
        } else {
            match cur + 1 {
                2 => Self::T2,
                3 => Self::T3,
                _ => Self::Exp,
            }
        }
    }
}

/// Tracks active structure placement ("Build Ghost"), drag-row building, Base Templates, Tier Tabs, and HUD pointer capture.
#[derive(Resource, Default)]
pub struct BuildPlacementState {
    pub placing_kind: Option<UnitKind>,
    pub placing_template: Option<BuildTemplateKind>,
    pub template_slots: Vec<(UnitKind, Vec3, bool)>,
    pub snapped_pos: Option<Vec3>,
    pub valid: bool,
    /// Active Tier Tab (`[T1]` / `[T2]` / `[T3]` / `[EXP]`) in the Build / Factory panel.
    pub active_tab: BuildTierTab,
    /// Tracks `(context_mode, max_tier)` so switching to a new builder/factory tier auto-opens its tier tab.
    pub last_context_sig: (u8, u8),
    /// Anchor world position while LMB-dragging a straight row of structures (Walls, PGens, Turrets, etc.).
    pub drag_start_pos: Option<Vec3>,
    /// Live preview slots `(world_pos, is_valid)` for the currently dragged row.
    pub drag_row: Vec<(Vec3, bool)>,
    /// True while cursor hovers/clicks the command panel buttons so world clicks don't bleed through.
    pub pointer_over_hud: bool,
    /// Currently hovered command slot index for live Blueprint Hover Tooltip.
    pub hovered_slot: Option<usize>,
    /// Currently hovered ACU Upgrade button for live Enhancement Tooltip.
    pub hovered_acu_upgrade: Option<AcuUpgrade>,
    /// Currently hovered SACU Preset button for live Specialization Tooltip.
    pub hovered_sacu_preset: Option<SacuPreset>,
}

#[derive(Component)]
pub struct BuildGhostVisual;

/// Reusable pool of translucent 3D holographic ghost meshes for queued buildings & active placement preview.
#[derive(Resource, Default)]
pub struct BuildGhostPool {
    pub body_pool: Vec<Entity>,
    pub turret_pool: Vec<Entity>,
    pub queued_cache: Vec<(UnitKind, [f32; 3])>,
}

#[derive(Component)]
pub struct EconomyHudText;

#[derive(Component)]
pub struct MassBarFill;

#[derive(Component)]
pub struct EnergyBarFill;

#[derive(Component)]
pub struct ContextPanelRoot;

#[derive(Component)]
pub struct ContextPanelText;

#[derive(Component)]
pub struct CommandButtonSlot(pub usize);

#[derive(Component)]
pub struct CommandButtonLabel(pub usize);

#[derive(Component)]
pub struct CommandButtonRow;

#[derive(Component)]
pub struct AcuUpgradeRow;

#[derive(Component)]
pub struct AcuUpgradeButton(pub AcuUpgrade);

#[derive(Component)]
pub struct AcuUpgradeLabel(pub AcuUpgrade);

#[derive(Component)]
pub struct SacuPresetRow;

#[derive(Component)]
pub struct SacuPresetButton(pub SacuPreset);

#[derive(Component)]
pub struct SacuPresetLabel(pub SacuPreset);

#[derive(Component)]
pub struct BuildTierTabRow;

#[derive(Component, Copy, Clone)]
pub struct BuildTierTabButton(pub BuildTierTab);

#[derive(Component)]
pub struct InspectorPanelNode;

#[derive(Component)]
pub struct InspectorPanelText;

#[derive(Component)]
pub struct StrategicTrackerNode;

#[derive(Component)]
pub struct StrategicTrackerText;

pub fn setup_economy_hud(mut commands: Commands) {
    // Top-right SupCom-style streaming Mass & Energy bar.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(10.0),
                right: Val::Px(12.0),
                width: Val::Px(420.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.88)),
            BorderColor(Color::srgba(0.24, 0.48, 0.68, 0.65)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("MASS / ENERGY"),
                TextFont {
                    font_size: 14.0,
                    ..default()
                },
                TextColor(Color::srgb(0.90, 0.96, 1.0)),
                EconomyHudText,
            ));

            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(8.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.10, 0.20, 0.14, 0.95)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.24, 0.92, 0.48)),
                        MassBarFill,
                    ));
                });

            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(8.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.24, 0.20, 0.08, 0.95)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.98, 0.78, 0.20)),
                        EnergyBarFill,
                    ));
                });
        });

    // Bottom-left context-sensitive Build / Factory Command Panel with 2 explicit button rows
    // so Taffy computes exact height above `bottom: 12px` (never overflowing off-screen).
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(14.0),
                left: Val::Px(12.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.11, 0.88)),
            BorderColor(Color::srgba(0.24, 0.48, 0.68, 0.65)),
            ContextPanelRoot,
        ))
        .with_children(|parent| {
            parent.spawn((
                Text::new("Select ACU, Engineer, or Land Factory for build commands."),
                TextFont {
                    font_size: 13.5,
                    ..default()
                },
                TextColor(Color::srgb(0.86, 0.93, 1.0)),
                ContextPanelText,
            ));

            // Dedicated ACU Commander Enhancement strip (visible only when ACU is selected!).
            parent
                .spawn((
                    Node {
                        display: Display::None,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    AcuUpgradeRow,
                ))
                .with_children(|row| {
                    for upgrade in AcuUpgrade::ALL {
                        row.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.2)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.14, 0.12, 0.06, 0.94)),
                            BorderColor(Color::srgba(0.96, 0.76, 0.24, 0.85)),
                            AcuUpgradeButton(upgrade),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(upgrade.button_label()),
                                TextFont {
                                    font_size: 12.0,
                                    ..default()
                                },
                                TextColor(Color::srgb(1.0, 0.92, 0.68)),
                                AcuUpgradeLabel(upgrade),
                            ));
                        });
                    }
                });

            // Dedicated SACU Specialization Preset strip (visible when T3 SACUs are selected!).
            parent
                .spawn((
                    Node {
                        display: Display::None,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(6.0),
                        ..default()
                    },
                    SacuPresetRow,
                ))
                .with_children(|row| {
                    for preset in SacuPreset::ALL {
                        row.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                                border: UiRect::all(Val::Px(1.2)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.94)),
                            BorderColor(Color::srgba(0.36, 0.88, 1.0, 0.85)),
                            SacuPresetButton(preset),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(preset.button_label()),
                                TextFont {
                                    font_size: 12.0,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.82, 0.96, 1.0)),
                                SacuPresetLabel(preset),
                            ));
                        });
                    }
                });

            // Classic SupCom Tier Tab strip (`[T1]` | `[T2]` | `[T3]` | `[EXP]`, cycle with `[Z]`)!
            parent
                .spawn((
                    Node {
                        display: Display::None,
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(6.0),
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BuildTierTabRow,
                ))
                .with_children(|row| {
                    for tab in BuildTierTab::ALL {
                        row.spawn((
                            Button,
                            Node {
                                display: Display::None,
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(3.5)),
                                border: UiRect::all(Val::Px(1.5)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.06, 0.12, 0.20, 0.94)),
                            BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.75)),
                            BuildTierTabButton(tab),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(tab.label()),
                                TextFont {
                                    font_size: 12.0,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.92, 0.97, 1.0)),
                            ));
                        });
                    }
                    row.spawn((
                        Text::new("  [Z] Switch Tier"),
                        TextFont {
                            font_size: 11.5,
                            ..default()
                        },
                        TextColor(Color::srgb(0.58, 0.76, 0.90)),
                    ));
                });

            for range in [0..7usize, 7..14usize] {
                parent
                    .spawn((
                        Node {
                            display: Display::None,
                            flex_direction: FlexDirection::Row,
                            column_gap: Val::Px(5.0),
                            ..default()
                        },
                        CommandButtonRow,
                    ))
                    .with_children(|row| {
                        for slot in range {
                            row.spawn((
                                Button,
                                Node {
                                    display: Display::None,
                                    padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.09, 0.16, 0.24, 0.92)),
                                BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.75)),
                                CommandButtonSlot(slot),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new(""),
                                    TextFont {
                                        font_size: 12.5,
                                        ..default()
                                    },
                                    TextColor(Color::srgb(0.90, 0.96, 1.0)),
                                    CommandButtonLabel(slot),
                                ));
                            });
                        }
                    });
            }
        });

    // Live Hover Tooltip & Selected Unit Inspector Card (positioned cleanly beside the Minimap).
    commands
        .spawn((
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                bottom: Val::Px(14.0),
                right: Val::Px(238.0),
                width: Val::Px(340.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.07, 0.12, 0.92)),
            BorderColor(Color::srgba(0.30, 0.78, 1.0, 0.72)),
            InspectorPanelNode,
        ))
        .with_children(|card| {
            card.spawn((
                Text::new(""),
                TextFont {
                    font_size: 12.5,
                    ..default()
                },
                TextColor(Color::srgb(0.88, 0.95, 1.0)),
                InspectorPanelText,
            ));
        });

    // Live T4 Experimental & Strategic Nuke Construction Tracker (top-right, below economy/scoreboard).
    commands
        .spawn((
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                top: Val::Px(132.0),
                right: Val::Px(12.0),
                width: Val::Px(330.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.2)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.06, 0.11, 0.88)),
            BorderColor(Color::srgba(1.0, 0.72, 0.24, 0.78)),
            StrategicTrackerNode,
        ))
        .with_children(|card| {
            card.spawn((
                Text::new(""),
                TextFont {
                    font_size: 12.0,
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.92, 0.68)),
                StrategicTrackerText,
            ));
        });
}

fn selected_builders(runner: &SimRunner, sel: &SelectionState) -> Vec<EntityId> {
    runner
        .snapshot
        .iter()
        .filter(|u| u.team == 0 && u.kind.is_builder() && sel.selected.contains(&u.id))
        .map(|u| u.id)
        .collect()
}

fn selected_factories(runner: &SimRunner, sel: &SelectionState) -> Vec<EntityId> {
    runner
        .snapshot
        .iter()
        .filter(|u| {
            u.team == 0
                && u.kind.is_factory()
                && u.build_progress >= 0.999
                && sel.selected.contains(&u.id)
        })
        .map(|u| u.id)
        .collect()
}

fn selected_upgradeable(runner: &SimRunner, sel: &SelectionState) -> Vec<EntityId> {
    runner
        .snapshot
        .iter()
        .filter(|u| {
            u.team == 0
                && u.build_progress >= 0.999
                && u.upgrade_progress <= 0.001
                && u.kind.upgrade_target().is_some()
                && sel.selected.contains(&u.id)
        })
        .map(|u| u.id)
        .collect()
}

fn builder_max_tier(runner: &SimRunner, sel: &SelectionState) -> u8 {
    let mut max_t = 1u8;
    for u in &runner.snapshot {
        if u.team != 0 || !sel.selected.contains(&u.id) || !u.kind.is_builder() {
            continue;
        }
        let has_t3 = u.kind.can_build_t3()
            || (u.kind == UnitKind::Acu
                && (u.acu_upgrades & AcuUpgrade::T3Engineering.bit()) != 0);
        let has_t2 = u.kind.can_build_t2()
            || (u.kind == UnitKind::Acu
                && (u.acu_upgrades & AcuUpgrade::T2Engineering.bit()) != 0);
        if has_t3 {
            return 4;
        } else if has_t2 {
            max_t = max_t.max(2);
        }
    }
    max_t
}

fn factory_max_tier(kind: UnitKind) -> u8 {
    match kind {
        UnitKind::T3LandFactory
        | UnitKind::T3AirFactory
        | UnitKind::T3NavalFactory
        | UnitKind::Fatboy
        | UnitKind::Atlantis
        | UnitKind::Megalith
        | UnitKind::Czar
        | UnitKind::Tempest
        | UnitKind::Hovatham => 3,
        UnitKind::T2LandFactory | UnitKind::T2AirFactory | UnitKind::T2NavalFactory => 2,
        _ => 1,
    }
}

fn builder_tab_items(tab: BuildTierTab, faction: Faction) -> &'static [UnitKind] {
    match tab {
        BuildTierTab::T1 => &UnitKind::TAB_T1_STRUCTURES,
        BuildTierTab::T2 => &UnitKind::TAB_T2_STRUCTURES,
        BuildTierTab::T3 => &UnitKind::TAB_T3_STRUCTURES,
        BuildTierTab::Exp => faction.exp_structures(),
        BuildTierTab::Templates => &[],
    }
}

fn available_templates(max_tier: u8) -> Vec<BuildTemplateKind> {
    BuildTemplateKind::ALL
        .into_iter()
        .filter(|t| t.required_tier() <= max_tier)
        .collect()
}

fn factory_tab_items(first_kind: UnitKind, tab: BuildTierTab) -> &'static [UnitKind] {
    if first_kind == UnitKind::QuantumGateway {
        &UnitKind::TAB_QUANTUM_GATE
    } else if first_kind.is_air_factory() {
        match tab {
            BuildTierTab::T1 | BuildTierTab::Templates => &UnitKind::TAB_T1_AIR,
            BuildTierTab::T2 => &UnitKind::TAB_T2_AIR,
            BuildTierTab::T3 | BuildTierTab::Exp => &UnitKind::TAB_T3_AIR,
        }
    } else if first_kind.is_naval_factory() {
        match tab {
            BuildTierTab::T1 | BuildTierTab::Templates => &UnitKind::TAB_T1_NAVAL,
            BuildTierTab::T2 => &UnitKind::TAB_T2_NAVAL,
            BuildTierTab::T3 | BuildTierTab::Exp => &UnitKind::TAB_T3_NAVAL,
        }
    } else {
        match tab {
            BuildTierTab::T1 | BuildTierTab::Templates => &UnitKind::TAB_T1_LAND,
            BuildTierTab::T2 => &UnitKind::TAB_T2_LAND,
            BuildTierTab::T3 | BuildTierTab::Exp => &UnitKind::TAB_T3_LAND,
        }
    }
}

fn slot_key_prefix(slot: usize) -> &'static str {
    match slot {
        0 => "[1]",
        1 => "[2]",
        2 => "[3]",
        3 => "[4]",
        4 => "[5]",
        5 => "[6]",
        6 => "[7]",
        7 => "[8]",
        8 => "[9]",
        9 => "[0]",
        10 => "[-]",
        11 => "[=]",
        12 => "[[]",
        13 => "[]]",
        _ => "",
    }
}

fn format_mass_short(m: i32) -> String {
    if m >= 10000 {
        format!("{}kM", m / 1000)
    } else if m >= 1000 {
        format!("{:.1}kM", m as f32 / 1000.0)
    } else {
        format!("{}M", m)
    }
}

fn command_button_label(slot: usize, kind: UnitKind, faction: Faction) -> String {
    let short = if faction == Faction::Seraphim {
        match kind {
            UnitKind::MassExtractor => "Mex",
            UnitKind::PowerGenerator => "PGen",
            UnitKind::LandFactory => "Land Fac",
            UnitKind::AirFactory => "Air Fac",
            UnitKind::NavalFactory => "Naval Fac",
            UnitKind::MassStorage => "M.Stor",
            UnitKind::EnergyStorage => "E.Stor",
            UnitKind::HydroPlant => "Hydro",
            UnitKind::PointDefense => "Uttaus",
            UnitKind::AaTurret => "Iaa-is AA",
            UnitKind::TorpedoLauncher => "Sou-is",
            UnitKind::Radar => "Sele-esl",
            UnitKind::Sonar => "Sonar",
            UnitKind::Wall => "Wall",
            UnitKind::T2MassExtractor => "T2 Mex",
            UnitKind::T2PowerGenerator => "T2 PGen",
            UnitKind::T2MassFabricator => "T2 M.Fab",
            UnitKind::ShieldGenerator => "Atha Shld",
            UnitKind::T2PointDefense => "Uttaushl",
            UnitKind::T2AaFlak => "Sinn-Unt",
            UnitKind::T2Artillery => "Zthutham",
            UnitKind::TacticalMissileDefense => "Ythis TMD",
            UnitKind::TacticalMissileLauncher => "Ythisioz",
            UnitKind::T2LandFactory => "T2 Land",
            UnitKind::T2AirFactory => "T2 Air",
            UnitKind::T2NavalFactory => "T2 Naval",
            UnitKind::T3MassExtractor => "T3 Mex",
            UnitKind::T3PowerGenerator => "T3 PGen",
            UnitKind::T3MassFabricator => "T3 M.Fab",
            UnitKind::T3HeavyShield => "Athanah",
            UnitKind::T3PointDefense => "T3 PD",
            UnitKind::T3SamLauncher => "Ialla SAM",
            UnitKind::T3HeavyArtillery => "Hovatham",
            UnitKind::OmniSensor => "Aezesel",
            UnitKind::NukeSilo => "Hastue",
            UnitKind::AntiNuke => "Ythisah",
            UnitKind::QuantumGateway => "Q-Gate",
            UnitKind::T3LandFactory => "T3 Land",
            UnitKind::T3AirFactory => "T3 Air",
            UnitKind::T3NavalFactory => "T3 Naval",
            UnitKind::Ythotha => "YTHOTHA",
            UnitKind::Ahwassa => "AHWASSA",
            UnitKind::YolonaOss => "YOLONA",
            UnitKind::Hovatham => "HOVATHAM",
            UnitKind::YthothaStorm => "Storm",
            UnitKind::Sacu => "SERA SACU",
            UnitKind::Engineer => "T1 Eng",
            UnitKind::MechMarine => "Selen",
            UnitKind::Striker => "Thaam",
            UnitKind::Lobo => "Zthuee",
            UnitKind::Snoop => "Selen Rec",
            UnitKind::MobileAa => "Ia-istle",
            UnitKind::T2Engineer => "T2 Eng",
            UnitKind::Pillar => "Ilshavoh",
            UnitKind::Mongoose => "Yenzyne",
            UnitKind::MobileMissileLauncher => "Ythisah",
            UnitKind::T2MobileFlak => "Uyanah",
            UnitKind::MobileShield => "Atha Mob",
            UnitKind::T3Engineer => "T3 Eng",
            UnitKind::Titan => "Othuum",
            UnitKind::Percival => "Usha-Ah",
            UnitKind::MobileHeavyArtillery => "Suthanus",
            UnitKind::AirScout => "Sele-ioz",
            UnitKind::Interceptor => "Ia-atha",
            UnitKind::Bomber => "Sinnve",
            UnitKind::AirTransport => "Vishala",
            UnitKind::Stinger => "Vulthoo",
            UnitKind::SpyPlane => "Iaselen",
            UnitKind::AirSuperiorityFighter => "Iazyne",
            UnitKind::HeavyGunship => "Vulthoom",
            UnitKind::StrategicBomber => "Sinntha",
            UnitKind::Frigate => "Hau-esel",
            UnitKind::Submarine => "Sou-istl",
            UnitKind::Destroyer => "Uashavoh",
            UnitKind::Cruiser => "Ithalua",
            UnitKind::Battleship => "Hauthum",
            UnitKind::Acu => "SERA ACU",
            _ => kind.blueprint().name,
        }
    } else if faction == Faction::Aeon {
        match kind {
            UnitKind::MassExtractor => "Mex",
            UnitKind::PowerGenerator => "PGen",
            UnitKind::LandFactory => "Land Fac",
            UnitKind::AirFactory => "Air Fac",
            UnitKind::NavalFactory => "Naval Fac",
            UnitKind::MassStorage => "M.Stor",
            UnitKind::EnergyStorage => "E.Stor",
            UnitKind::HydroPlant => "Hydro",
            UnitKind::PointDefense => "Eruption",
            UnitKind::AaTurret => "Seeker AA",
            UnitKind::TorpedoLauncher => "Wavebreak",
            UnitKind::Radar => "Radar",
            UnitKind::Sonar => "Sonar",
            UnitKind::Wall => "Wall",
            UnitKind::T2MassExtractor => "T2 Mex",
            UnitKind::T2PowerGenerator => "T2 PGen",
            UnitKind::T2MassFabricator => "T2 M.Fab",
            UnitKind::ShieldGenerator => "ShldLight",
            UnitKind::T2PointDefense => "Oblivion",
            UnitKind::T2AaFlak => "Marr Flak",
            UnitKind::T2Artillery => "Miasma",
            UnitKind::TacticalMissileDefense => "Volcano",
            UnitKind::TacticalMissileLauncher => "Serpentn",
            UnitKind::T2LandFactory => "T2 Land",
            UnitKind::T2AirFactory => "T2 Air",
            UnitKind::T2NavalFactory => "T2 Naval",
            UnitKind::T3MassExtractor => "T3 Mex",
            UnitKind::T3PowerGenerator => "T3 PGen",
            UnitKind::T3MassFabricator => "T3 M.Fab",
            UnitKind::T3HeavyShield => "Radiance",
            UnitKind::T3PointDefense => "Salvation",
            UnitKind::T3SamLauncher => "Transcnd",
            UnitKind::T3HeavyArtillery => "Emissary",
            UnitKind::OmniSensor => "Rhianne",
            UnitKind::NukeSilo => "Q-Nuke",
            UnitKind::AntiNuke => "Patron",
            UnitKind::QuantumGateway => "Q-Gate",
            UnitKind::T3LandFactory => "T3 Land",
            UnitKind::T3AirFactory => "T3 Air",
            UnitKind::T3NavalFactory => "T3 Naval",
            UnitKind::GalacticColossus => "COLOSSUS",
            UnitKind::Czar => "CZAR T4",
            UnitKind::Tempest => "TEMPEST",
            UnitKind::Paragon => "PARAGON",
            UnitKind::Sacu => "AEON SACU",
            UnitKind::Engineer => "T1 Eng",
            UnitKind::MechMarine => "Flare",
            UnitKind::Striker => "Aurora",
            UnitKind::Lobo => "Fervor",
            UnitKind::Snoop => "Spirit",
            UnitKind::MobileAa => "Thistle",
            UnitKind::T2Engineer => "T2 Eng",
            UnitKind::Pillar => "Obsidian",
            UnitKind::Mongoose => "Blaze",
            UnitKind::MobileMissileLauncher => "Evensong",
            UnitKind::T2MobileFlak => "Ascendant",
            UnitKind::MobileShield => "Asylum",
            UnitKind::T3Engineer => "T3 Eng",
            UnitKind::Titan => "Harbinger",
            UnitKind::Percival => "SniperBot",
            UnitKind::MobileHeavyArtillery => "Serenity",
            UnitKind::AirScout => "Mirage",
            UnitKind::Interceptor => "SwiftWind",
            UnitKind::Bomber => "Shimmer",
            UnitKind::AirTransport => "Chariot",
            UnitKind::Stinger => "Specter",
            UnitKind::SpyPlane => "Seer Spy",
            UnitKind::AirSuperiorityFighter => "Corona",
            UnitKind::HeavyGunship => "Restorer",
            UnitKind::StrategicBomber => "Shocker",
            UnitKind::Frigate => "Beacon",
            UnitKind::Submarine => "Sylph",
            UnitKind::Destroyer => "Exodus",
            UnitKind::Cruiser => "Infinity",
            UnitKind::Battleship => "Omen",
            UnitKind::Acu => "AEON ACU",
            _ => kind.blueprint().name,
        }
    } else if faction == Faction::Cybran {
        match kind {
            UnitKind::MassExtractor => "Mex",
            UnitKind::PowerGenerator => "PGen",
            UnitKind::LandFactory => "Land Fac",
            UnitKind::AirFactory => "Air Fac",
            UnitKind::NavalFactory => "Naval Fac",
            UnitKind::MassStorage => "M.Stor",
            UnitKind::EnergyStorage => "E.Stor",
            UnitKind::HydroPlant => "Hydro",
            UnitKind::PointDefense => "Auto-Gun",
            UnitKind::AaTurret => "Tracer AA",
            UnitKind::TorpedoLauncher => "Scuttle",
            UnitKind::Radar => "Magician",
            UnitKind::Sonar => "Sonar",
            UnitKind::Wall => "Wall",
            UnitKind::T2MassExtractor => "T2 Mex",
            UnitKind::T2PowerGenerator => "T2 PGen",
            UnitKind::T2MassFabricator => "T2 M.Fab",
            UnitKind::ShieldGenerator => "ED2 Shld",
            UnitKind::T2PointDefense => "Cerberus",
            UnitKind::T2AaFlak => "Burst AA",
            UnitKind::T2Artillery => "Gunther",
            UnitKind::TacticalMissileDefense => "Zapper",
            UnitKind::TacticalMissileLauncher => "TML-4",
            UnitKind::T2LandFactory => "T2 Land",
            UnitKind::T2AirFactory => "T2 Air",
            UnitKind::T2NavalFactory => "T2 Naval",
            UnitKind::T3MassExtractor => "T3 Mex",
            UnitKind::T3PowerGenerator => "T3 PGen",
            UnitKind::T3MassFabricator => "T3 M.Fab",
            UnitKind::T3HeavyShield => "ED5 Shld",
            UnitKind::T3PointDefense => "Disruptr",
            UnitKind::T3SamLauncher => "Myrmidon",
            UnitKind::T3HeavyArtillery => "T3 Arty",
            UnitKind::OmniSensor => "Soothsay",
            UnitKind::NukeSilo => "Liberatr",
            UnitKind::AntiNuke => "Guardian",
            UnitKind::QuantumGateway => "Q-Gate",
            UnitKind::T3LandFactory => "T3 Land",
            UnitKind::T3AirFactory => "T3 Air",
            UnitKind::T3NavalFactory => "T3 Naval",
            UnitKind::Monkeylord => "MONKYLORD",
            UnitKind::Megalith => "MEGALITH",
            UnitKind::SoulRipper => "SOULRIPPR",
            UnitKind::Scathis => "SCATHIS",
            UnitKind::Sacu => "CYB SACU",
            UnitKind::Engineer => "T1 Eng",
            UnitKind::MechMarine => "Hunter",
            UnitKind::Striker => "Mantis",
            UnitKind::Lobo => "Medusa",
            UnitKind::Snoop => "Mole Stl",
            UnitKind::MobileAa => "Skyhook",
            UnitKind::T2Engineer => "T2 Eng",
            UnitKind::Pillar => "Rhino",
            UnitKind::Mongoose => "Wagner",
            UnitKind::MobileMissileLauncher => "Viper",
            UnitKind::T2MobileFlak => "Banger",
            UnitKind::MobileShield => "Deceiver",
            UnitKind::T3Engineer => "T3 Eng",
            UnitKind::Titan => "Loyalist",
            UnitKind::Percival => "Brick",
            UnitKind::MobileHeavyArtillery => "Trebuchet",
            UnitKind::AirScout => "Fly Eyes",
            UnitKind::Interceptor => "Prowler",
            UnitKind::Bomber => "Zeus",
            UnitKind::AirTransport => "DragonFly",
            UnitKind::Stinger => "Renegade",
            UnitKind::SpyPlane => "Spook",
            UnitKind::AirSuperiorityFighter => "Gemini",
            UnitKind::HeavyGunship => "Wailer",
            UnitKind::StrategicBomber => "Revenant",
            UnitKind::Frigate => "Trident",
            UnitKind::Submarine => "Sliver",
            UnitKind::Destroyer => "Salem",
            UnitKind::Cruiser => "Siren",
            UnitKind::Battleship => "Galaxy",
            UnitKind::Acu => "CYB ACU",
            _ => kind.blueprint().name,
        }
    } else {
        match kind {
            UnitKind::MassExtractor => "Mex",
            UnitKind::PowerGenerator => "PGen",
            UnitKind::LandFactory => "Land Fac",
            UnitKind::AirFactory => "Air Fac",
            UnitKind::NavalFactory => "Naval Fac",
            UnitKind::MassStorage => "M.Stor",
            UnitKind::EnergyStorage => "E.Stor",
            UnitKind::HydroPlant => "Hydro",
            UnitKind::PointDefense => "T1 PD",
            UnitKind::AaTurret => "T1 AA",
            UnitKind::TorpedoLauncher => "Torp",
            UnitKind::Radar => "Radar",
            UnitKind::Sonar => "Sonar",
            UnitKind::Wall => "Wall",
            UnitKind::T2MassExtractor => "T2 Mex",
            UnitKind::T2PowerGenerator => "T2 PGen",
            UnitKind::T2MassFabricator => "T2 M.Fab",
            UnitKind::ShieldGenerator => "T2 Shield",
            UnitKind::T2PointDefense => "Triad PD",
            UnitKind::T2AaFlak => "T2 Flak AA",
            UnitKind::T2Artillery => "T2 Arty",
            UnitKind::TacticalMissileDefense => "T2 TMD",
            UnitKind::TacticalMissileLauncher => "T2 TML",
            UnitKind::T2LandFactory => "T2 Land",
            UnitKind::T2AirFactory => "T2 Air",
            UnitKind::T2NavalFactory => "T2 Naval",
            UnitKind::T3MassExtractor => "T3 Mex",
            UnitKind::T3PowerGenerator => "T3 PGen",
            UnitKind::T3MassFabricator => "T3 M.Fab",
            UnitKind::T3HeavyShield => "T3 Shield",
            UnitKind::T3PointDefense => "Ravager PD",
            UnitKind::T3SamLauncher => "T3 SAM AA",
            UnitKind::T3HeavyArtillery => "Duke Arty",
            UnitKind::OmniSensor => "Omni",
            UnitKind::NukeSilo => "NUKE Silo",
            UnitKind::AntiNuke => "Anti-Nuke",
            UnitKind::QuantumGateway => "Q-Gate",
            UnitKind::T3LandFactory => "T3 Land",
            UnitKind::T3AirFactory => "T3 Air",
            UnitKind::T3NavalFactory => "T3 Naval",
            UnitKind::Fatboy => "FATBOY T4",
            UnitKind::Mavor => "MAVOR T4",
            UnitKind::Atlantis => "ATLANTIS",
            UnitKind::NovaxCenter => "NOVAX T4",
            UnitKind::NovaxSatellite => "Novax Sat",
            UnitKind::Monkeylord => "MONKYLORD",
            UnitKind::Megalith => "MEGALITH",
            UnitKind::SoulRipper => "SOULRIPPR",
            UnitKind::Scathis => "SCATHIS",
            UnitKind::GalacticColossus => "COLOSSUS",
            UnitKind::Czar => "CZAR T4",
            UnitKind::Tempest => "TEMPEST",
            UnitKind::Paragon => "PARAGON",
            UnitKind::Ythotha => "YTHOTHA",
            UnitKind::Ahwassa => "AHWASSA",
            UnitKind::YolonaOss => "YOLONA",
            UnitKind::Hovatham => "HOVATHAM",
            UnitKind::YthothaStorm => "Storm",
            UnitKind::Sacu => "UEF SACU",
            UnitKind::Engineer => "T1 Eng",
            UnitKind::MechMarine => "Marine",
            UnitKind::Striker => "Striker",
            UnitKind::Lobo => "Lobo",
            UnitKind::Snoop => "Snoop",
            UnitKind::MobileAa => "Mob AA",
            UnitKind::T2Engineer => "T2 Eng",
            UnitKind::Pillar => "Pillar",
            UnitKind::Mongoose => "Mongoose",
            UnitKind::MobileMissileLauncher => "Flapjack",
            UnitKind::T2MobileFlak => "T2 Flak",
            UnitKind::MobileShield => "Parashield",
            UnitKind::T3Engineer => "T3 Eng",
            UnitKind::Titan => "Titan",
            UnitKind::Percival => "Percival",
            UnitKind::MobileHeavyArtillery => "Demolishr",
            UnitKind::AirScout => "Scout",
            UnitKind::Interceptor => "Interc",
            UnitKind::Bomber => "Bomber",
            UnitKind::AirTransport => "Courier",
            UnitKind::Stinger => "Stinger",
            UnitKind::SpyPlane => "Spy Plane",
            UnitKind::AirSuperiorityFighter => "Wasp ASF",
            UnitKind::HeavyGunship => "BroadSword",
            UnitKind::StrategicBomber => "StratBmb",
            UnitKind::Frigate => "Frigate",
            UnitKind::Submarine => "Sub",
            UnitKind::Destroyer => "Destroyer",
            UnitKind::Cruiser => "Cruiser",
            UnitKind::Battleship => "Battleship",
            UnitKind::Acu => "ACU",
        }
    };
    let pref = slot_key_prefix(slot);
    let cost = format_mass_short(kind.blueprint_for(faction).mass_cost);
    if pref.is_empty() {
        format!("{} {}", short, cost)
    } else {
        format!("{} {} {}", pref, short, cost)
    }
}

/// Handle clickable HUD command buttons, Tier Tabs (`[Z]` / click), build hotkeys (1-0), factory hotkeys, and ghost placement.
#[allow(clippy::too_many_arguments)]
pub fn handle_build_and_factory_input(
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    cam_q: Query<(&Camera, &GlobalTransform), With<StrategicCamera>>,
    minimap: Res<MinimapState>,
    mut audio: ResMut<AudioEngine>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    mut build_state: ResMut<BuildPlacementState>,
    mut ghost_pool: ResMut<BuildGhostPool>,
    mut btn_q: Query<
        (&Interaction, &CommandButtonSlot, &mut BackgroundColor),
        (
            With<Button>,
            Without<AcuUpgradeButton>,
            Without<SacuPresetButton>,
            Without<BuildTierTabButton>,
        ),
    >,
    mut acu_btn_q: Query<
        (&Interaction, &AcuUpgradeButton, &mut BackgroundColor),
        (
            With<Button>,
            Without<CommandButtonSlot>,
            Without<SacuPresetButton>,
            Without<BuildTierTabButton>,
        ),
    >,
    mut sacu_btn_q: Query<
        (&Interaction, &SacuPresetButton, &mut BackgroundColor),
        (
            With<Button>,
            Without<CommandButtonSlot>,
            Without<AcuUpgradeButton>,
            Without<BuildTierTabButton>,
        ),
    >,
    mut tab_btn_q: Query<
        (&Interaction, &BuildTierTabButton, &mut BackgroundColor),
        (
            With<Button>,
            Without<CommandButtonSlot>,
            Without<AcuUpgradeButton>,
            Without<SacuPresetButton>,
        ),
    >,
) {
    if lobby.in_lobby || pause.open || runner.spectator || runner.is_replay_mode() {
        build_state.placing_kind = None;
        build_state.placing_template = None;
        build_state.template_slots.clear();
        build_state.snapped_pos = None;
        build_state.drag_start_pos = None;
        build_state.drag_row.clear();
        build_state.valid = false;
        build_state.pointer_over_hud = false;
        build_state.hovered_slot = None;
        build_state.hovered_acu_upgrade = None;
        build_state.hovered_sacu_preset = None;
        return;
    }
    let builders = selected_builders(&runner, &sel);
    let factories = selected_factories(&runner, &sel);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);

    // Process clickable HUD buttons, Tier Tabs, ACU Enhancement & SACU Preset buttons + track hovered tooltip target!
    let mut clicked_slot: Option<usize> = None;
    let mut clicked_acu_upgrade: Option<AcuUpgrade> = None;
    let mut clicked_sacu_preset: Option<SacuPreset> = None;
    let mut clicked_tab: Option<BuildTierTab> = None;
    let mut hovered_slot: Option<usize> = None;
    let mut hovered_acu_upgrade: Option<AcuUpgrade> = None;
    let mut hovered_sacu_preset: Option<SacuPreset> = None;
    let mut any_hovered = false;
    for (interaction, slot, mut bg) in btn_q.iter_mut() {
        match *interaction {
            Interaction::Pressed => {
                any_hovered = true;
                hovered_slot = Some(slot.0);
                *bg = BackgroundColor(Color::srgba(0.22, 0.50, 0.72, 0.98));
                if mouse_buttons.just_pressed(MouseButton::Left) {
                    clicked_slot = Some(slot.0);
                }
            }
            Interaction::Hovered => {
                any_hovered = true;
                hovered_slot = Some(slot.0);
                *bg = BackgroundColor(Color::srgba(0.16, 0.30, 0.44, 0.95));
            }
            Interaction::None => {
                *bg = BackgroundColor(Color::srgba(0.09, 0.16, 0.24, 0.92));
            }
        }
    }
    for (interaction, up_btn, mut bg) in acu_btn_q.iter_mut() {
        match *interaction {
            Interaction::Pressed => {
                any_hovered = true;
                hovered_acu_upgrade = Some(up_btn.0);
                *bg = BackgroundColor(Color::srgba(0.36, 0.28, 0.10, 0.98));
                if mouse_buttons.just_pressed(MouseButton::Left) {
                    clicked_acu_upgrade = Some(up_btn.0);
                }
            }
            Interaction::Hovered => {
                any_hovered = true;
                hovered_acu_upgrade = Some(up_btn.0);
                *bg = BackgroundColor(Color::srgba(0.24, 0.20, 0.08, 0.96));
            }
            Interaction::None => {
                *bg = BackgroundColor(Color::srgba(0.14, 0.12, 0.06, 0.94));
            }
        }
    }
    for (interaction, preset_btn, mut bg) in sacu_btn_q.iter_mut() {
        match *interaction {
            Interaction::Pressed => {
                any_hovered = true;
                hovered_sacu_preset = Some(preset_btn.0);
                *bg = BackgroundColor(Color::srgba(0.16, 0.42, 0.62, 0.98));
                if mouse_buttons.just_pressed(MouseButton::Left) {
                    clicked_sacu_preset = Some(preset_btn.0);
                }
            }
            Interaction::Hovered => {
                any_hovered = true;
                hovered_sacu_preset = Some(preset_btn.0);
                *bg = BackgroundColor(Color::srgba(0.12, 0.28, 0.44, 0.96));
            }
            Interaction::None => {
                *bg = BackgroundColor(Color::srgba(0.08, 0.14, 0.22, 0.94));
            }
        }
    }
    for (interaction, tab_btn, mut bg) in tab_btn_q.iter_mut() {
        let is_active = build_state.active_tab == tab_btn.0;
        match *interaction {
            Interaction::Pressed => {
                any_hovered = true;
                *bg = BackgroundColor(Color::srgba(0.20, 0.54, 0.78, 0.98));
                if mouse_buttons.just_pressed(MouseButton::Left) {
                    clicked_tab = Some(tab_btn.0);
                }
            }
            Interaction::Hovered => {
                any_hovered = true;
                *bg = BackgroundColor(Color::srgba(0.14, 0.34, 0.52, 0.96));
            }
            Interaction::None => {
                *bg = if is_active {
                    BackgroundColor(Color::srgba(0.14, 0.42, 0.64, 0.96))
                } else {
                    BackgroundColor(Color::srgba(0.06, 0.12, 0.20, 0.92))
                };
            }
        }
    }
    build_state.pointer_over_hud = any_hovered;
    build_state.hovered_slot = hovered_slot;
    build_state.hovered_acu_upgrade = hovered_acu_upgrade;
    build_state.hovered_sacu_preset = hovered_sacu_preset;

    // Synchronize active Tier Tab when selection context or unlocked max tier changes!
    let (ctx_kind, max_tier) = if !builders.is_empty() {
        (1u8, builder_max_tier(&runner, &sel))
    } else if !factories.is_empty() {
        let first_kind = runner
            .snapshot
            .iter()
            .find(|u| u.id == factories[0])
            .map(|u| u.kind)
            .unwrap_or(UnitKind::LandFactory);
        let domain_tag = if first_kind.is_air_factory() {
            3u8
        } else if first_kind.is_naval_factory() {
            4u8
        } else {
            2u8
        };
        (domain_tag, factory_max_tier(first_kind))
    } else {
        (0u8, 1u8)
    };
    let allow_templates = ctx_kind == 1;
    if (ctx_kind, max_tier) != build_state.last_context_sig {
        build_state.last_context_sig = (ctx_kind, max_tier);
        if ctx_kind != 0 {
            build_state.active_tab = BuildTierTab::default_for_max(max_tier);
        }
    } else if ctx_kind != 0 {
        build_state.active_tab = build_state.active_tab.clamp_to_max(max_tier, allow_templates);
    }
    if ctx_kind != 0 {
        if let Some(tab) = clicked_tab {
            if (tab == BuildTierTab::Templates && allow_templates)
                || (tab != BuildTierTab::Templates && tab.tier_num() <= max_tier)
            {
                build_state.active_tab = tab;
                build_state.placing_kind = None;
                build_state.placing_template = None;
                build_state.template_slots.clear();
                audio.play_ui(SfxKind::UiClick, 0.26);
            }
        } else if !ctrl && keys.just_pressed(KeyCode::KeyZ) && (max_tier > 1 || allow_templates) {
            build_state.active_tab = build_state.active_tab.cycle_next(max_tier, allow_templates);
            build_state.placing_kind = None;
            build_state.placing_template = None;
            build_state.template_slots.clear();
            audio.play_ui(SfxKind::UiClick, 0.26);
        }
    }

    // ACU Commander Enhancements: [H] Heavy Gun, [J] Personal Shield, [K] T2 Suite, [L] T3 Suite!
    let selected_acu_id = runner
        .snapshot
        .iter()
        .find(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Acu)
        .map(|u| u.id);
    if let Some(acu_id) = selected_acu_id {
        let hotkey_up = if !ctrl {
            if keys.just_pressed(KeyCode::KeyH) {
                Some(AcuUpgrade::HeavyGun)
            } else if keys.just_pressed(KeyCode::KeyJ) {
                Some(AcuUpgrade::PersonalShield)
            } else if keys.just_pressed(KeyCode::KeyK) {
                Some(AcuUpgrade::T2Engineering)
            } else if keys.just_pressed(KeyCode::KeyL) {
                Some(AcuUpgrade::T3Engineering)
            } else if keys.just_pressed(KeyCode::KeyV) {
                Some(AcuUpgrade::TacticalMissile)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(up) = clicked_acu_upgrade.or(hotkey_up) {
            runner.issue_upgrade_acu(acu_id, up);
            audio.play_ui(SfxKind::UiClick, 0.36);
        }
    }

    // SACU Specialization Presets: [H] RAS Eco, [J] Combat+Shield, [K] Rapid Engineer!
    let selected_sacus: Vec<EntityId> = runner
        .snapshot
        .iter()
        .filter(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Sacu)
        .map(|u| u.id)
        .collect();
    if !selected_sacus.is_empty() {
        let hotkey_preset = if selected_acu_id.is_none() && !ctrl {
            if keys.just_pressed(KeyCode::KeyH) {
                Some(SacuPreset::RasEconomy)
            } else if keys.just_pressed(KeyCode::KeyJ) {
                Some(SacuPreset::CombatShield)
            } else if keys.just_pressed(KeyCode::KeyK) {
                Some(SacuPreset::RapidEngineer)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(preset) = clicked_sacu_preset.or(hotkey_preset) {
            runner.issue_upgrade_sacu(selected_sacus, preset);
            audio.play_ui(SfxKind::UiClick, 0.36);
        }
    }

    // Cancel build/template placement if no builders selected or Escape / RMB pressed.
    if builders.is_empty()
        || keys.just_pressed(KeyCode::Escape)
        || ((build_state.placing_kind.is_some() || build_state.placing_template.is_some())
            && mouse_buttons.just_pressed(MouseButton::Right))
    {
        build_state.placing_kind = None;
        build_state.placing_template = None;
        build_state.template_slots.clear();
        build_state.snapped_pos = None;
        build_state.valid = false;
    }

    let build_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
        KeyCode::Minus,
        KeyCode::Equal,
        KeyCode::BracketLeft,
        KeyCode::BracketRight,
    ];

    if !builders.is_empty() {
        let active_tab = build_state.active_tab.clamp_to_max(max_tier, true);
        if active_tab == BuildTierTab::Templates {
            let tmpls = available_templates(max_tier);
            if !ctrl {
                for (idx, &key) in build_keys.iter().enumerate() {
                    if idx < tmpls.len() && keys.just_pressed(key) {
                        build_state.placing_template = Some(tmpls[idx]);
                        build_state.placing_kind = None;
                    }
                }
            }
            if let Some(slot) = clicked_slot {
                if slot < tmpls.len() {
                    build_state.placing_template = Some(tmpls[slot]);
                    build_state.placing_kind = None;
                    audio.play_ui(SfxKind::UiClick, 0.28);
                }
            }
        } else {
            let build_list: &[UnitKind] = builder_tab_items(active_tab, runner.world.team_faction(0));
            if !ctrl {
                for (idx, &key) in build_keys.iter().enumerate() {
                    if idx < build_list.len() && keys.just_pressed(key) {
                        build_state.placing_kind = Some(build_list[idx]);
                        build_state.placing_template = None;
                        build_state.template_slots.clear();
                    }
                }
            }
            if let Some(slot) = clicked_slot {
                if slot < build_list.len() {
                    build_state.placing_kind = Some(build_list[slot]);
                    build_state.placing_template = None;
                    build_state.template_slots.clear();
                }
            }
        }
    } else if !factories.is_empty() {
        let first_kind = runner
            .snapshot
            .iter()
            .find(|u| u.id == factories[0])
            .map(|u| u.kind)
            .unwrap_or(UnitKind::LandFactory);
        let active_tab = build_state.active_tab.clamp_to_max(max_tier, false);
        let roster: &[UnitKind] = factory_tab_items(first_kind, active_tab);
        let repeat_slot = roster.len();
        let pause_slot = repeat_slot + 1;
        let upgradeable = selected_upgradeable(&runner, &sel);
        let upgrade_slot = if !upgradeable.is_empty() {
            Some(pause_slot + 1)
        } else {
            None
        };

        if !ctrl {
            for (idx, &key) in build_keys.iter().take(roster.len()).enumerate() {
                if keys.just_pressed(key) {
                    let kind = roster[idx];
                    let count = if shift { 5 } else { 1 };
                    runner.issue_queue_factory(factories.clone(), kind, count);
                }
            }
        }
        if keys.just_pressed(KeyCode::KeyT) {
            runner.issue_toggle_factory_repeat(factories.clone());
        }
        let all_static_fac = factories.iter().all(|fid| {
            runner
                .snapshot
                .iter()
                .find(|u| u.id == *fid)
                .map(|u| u.kind.blueprint().is_structure)
                .unwrap_or(true)
        });
        if all_static_fac && !ctrl && keys.just_pressed(KeyCode::KeyP) {
            runner.issue_toggle_factory_pause(factories.clone());
            audio.play_ui(SfxKind::UiClick, 0.30);
        }
        if keys.just_pressed(KeyCode::KeyU) && !upgradeable.is_empty() {
            runner.issue_upgrade_structures(upgradeable.clone());
            audio.play_ui(SfxKind::UiClick, 0.34);
        }
        if let Some(slot) = clicked_slot {
            if slot < roster.len() {
                let kind = roster[slot];
                let count = if shift { 5 } else { 1 };
                runner.issue_queue_factory(factories.clone(), kind, count);
                audio.play_ui(SfxKind::UiClick, 0.30);
            } else if slot == repeat_slot {
                runner.issue_toggle_factory_repeat(factories.clone());
                audio.play_ui(SfxKind::UiClick, 0.30);
            } else if slot == pause_slot {
                runner.issue_toggle_factory_pause(factories.clone());
                audio.play_ui(SfxKind::UiClick, 0.30);
            } else if upgrade_slot == Some(slot) {
                runner.issue_upgrade_structures(upgradeable);
                audio.play_ui(SfxKind::UiClick, 0.34);
            }
        }
    } else if !sel.selected.is_empty() {
        let upgradeable = selected_upgradeable(&runner, &sel);
        let has_transport = runner
            .snapshot
            .iter()
            .any(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transport());
        if !ctrl && !has_transport && !upgradeable.is_empty() && keys.just_pressed(KeyCode::KeyU) {
            runner.issue_upgrade_structures(upgradeable.clone());
            audio.play_ui(SfxKind::UiClick, 0.34);
        }
        // Clickable Tactical / Upgrade Command Bar for selected combat units, transports, or T1 Mexes!
        if let Some(slot) = clicked_slot {
            let has_mobile = runner
                .snapshot
                .iter()
                .any(|u| u.team == 0 && sel.selected.contains(&u.id) && !u.kind.blueprint().is_structure);
            let has_transportable = runner
                .snapshot
                .iter()
                .any(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transportable());
            let has_nuke_silo = runner.snapshot.iter().any(|u| {
                u.team == 0
                    && sel.selected.contains(&u.id)
                    && matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss)
                    && u.build_progress >= 0.999
                    && u.nuke_stock > 0
            });
            if !has_mobile && has_nuke_silo && slot == 0 {
                sel.command_mode = CommandMode::LaunchNuke;
                audio.play_ui(SfxKind::UiClick, 0.36);
            } else if !has_mobile && !upgradeable.is_empty() && slot == 0 {
                runner.issue_upgrade_structures(upgradeable);
                audio.play_ui(SfxKind::UiClick, 0.34);
            } else {
                match slot {
                    0 => {
                        sel.command_mode = CommandMode::AttackMove;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    1 => {
                        sel.command_mode = CommandMode::Patrol;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    2 => {
                        sel.command_mode = CommandMode::Guard;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    3 => {
                        let units: Vec<EntityId> = sel.selected.iter().copied().collect();
                        runner.issue_stop(units);
                        sel.command_mode = CommandMode::None;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    4 if has_transport || has_transportable => {
                        sel.command_mode = CommandMode::LoadTransport;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    5 if has_transport => {
                        sel.command_mode = CommandMode::UnloadTransport;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    6 if has_transport => {
                        sel.command_mode = CommandMode::FerryTransport;
                        audio.play_ui(SfxKind::UiClick, 0.28);
                    }
                    _ => {}
                }
            }
        }
    }

    // Update ghost snapped position & support both single-click AND click-and-drag Row Building!
    if let Some(kind) = build_state.placing_kind {
        let bp = kind.blueprint();
        let is_deposit_struct = bp.requires_deposit.is_some();
        let my_r = bp.radius.to_f32();
        runner.world.collect_queued_builds(0, &mut ghost_pool.queued_cache);

        let validate_slot = |raw_x: f32, raw_z: f32, extra_slots: &[(Vec3, bool)]| -> (Vec3, bool) {
            let (snapped_fx, mut ok) = runner
                .world
                .validate_placement(kind, Vec2Fx::from_f32(raw_x, raw_z));
            let sx = snapped_fx.x.to_f32();
            let sz = snapped_fx.z.to_f32();
            if ok {
                for &(q_kind, q_pos) in &ghost_pool.queued_cache {
                    let min_d = my_r + q_kind.blueprint().radius.to_f32() - 1.0;
                    let dx = sx - q_pos[0];
                    let dz = sz - q_pos[2];
                    if dx * dx + dz * dz < min_d * min_d {
                        ok = false;
                        break;
                    }
                }
            }
            if ok {
                let min_d = my_r * 2.0 - 1.0;
                for &(prev_pos, prev_ok) in extra_slots {
                    if !prev_ok {
                        continue;
                    }
                    let dx = sx - prev_pos.x;
                    let dz = sz - prev_pos.z;
                    if dx * dx + dz * dz < min_d * min_d {
                        ok = false;
                        break;
                    }
                }
            }
            let sy = if kind.is_naval() {
                WATER_LEVEL_M_F32
            } else {
                runner.world.terrain.sample_height_f32(sx, sz)
            };
            (Vec3::new(sx, sy, sz), ok)
        };

        if let (Ok(window), Ok((camera, global_tf))) = (windows.get_single(), cam_q.get_single()) {
            if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                let (cur_pos, cur_valid) = validate_slot(hit.x, hit.z, &[]);
                build_state.snapped_pos = Some(cur_pos);
                build_state.valid = cur_valid;

                if is_deposit_struct {
                    build_state.drag_start_pos = None;
                    build_state.drag_row.clear();
                    if cur_valid
                        && !build_state.pointer_over_hud
                        && !minimap.is_hovered
                        && mouse_buttons.just_pressed(MouseButton::Left)
                    {
                        runner.issue_build_structure(builders, kind, Vec2::new(cur_pos.x, cur_pos.z), shift);
                        audio.play_ui(SfxKind::UiClick, 0.36);
                        if !shift {
                            build_state.placing_kind = None;
                            build_state.snapped_pos = None;
                        }
                    }
                } else {
                    if !build_state.pointer_over_hud
                        && !minimap.is_hovered
                        && mouse_buttons.just_pressed(MouseButton::Left)
                    {
                        build_state.drag_start_pos = Some(cur_pos);
                    }

                    if let Some(start) = build_state.drag_start_pos {
                        // Compute evenly spaced straight row of structures from `start -> cur_pos`.
                        build_state.drag_row.clear();
                        let delta = Vec2::new(cur_pos.x - start.x, cur_pos.z - start.z);
                        let len = delta.length();
                        let step = (my_r * 2.0 + if kind == UnitKind::Wall { 0.0 } else { 2.0 }).max(8.0);
                        let count = ((len / step).floor() as usize + 1).clamp(1, 24);
                        let dir = if len > 0.1 { delta / len } else { Vec2::X };
                        let mut preview: Vec<(Vec3, bool)> = Vec::with_capacity(count);
                        for k in 0..count {
                            let d = k as f32 * step;
                            let rx = start.x + dir.x * d;
                            let rz = start.z + dir.y * d;
                            let slot = validate_slot(rx, rz, &preview);
                            preview.push(slot);
                        }
                        build_state.drag_row = preview;

                        if mouse_buttons.just_released(MouseButton::Left) {
                            let valid_positions: Vec<Vec2> = build_state
                                .drag_row
                                .iter()
                                .filter(|&&(_, ok)| ok)
                                .map(|&(p, _)| Vec2::new(p.x, p.z))
                                .collect();
                            if valid_positions.len() == 1 {
                                runner.issue_build_structure(builders, kind, valid_positions[0], shift);
                                audio.play_ui(SfxKind::UiClick, 0.36);
                            } else if valid_positions.len() > 1 {
                                runner.issue_build_structure_line(builders, kind, valid_positions, shift);
                                audio.play_ui(SfxKind::UiClick, 0.42);
                            }
                            build_state.drag_start_pos = None;
                            build_state.drag_row.clear();
                            if !shift {
                                build_state.placing_kind = None;
                                build_state.snapped_pos = None;
                            }
                        }
                    } else {
                        build_state.drag_row.clear();
                    }
                }
            } else {
                build_state.snapped_pos = None;
                build_state.valid = false;
                if !mouse_buttons.pressed(MouseButton::Left) {
                    build_state.drag_start_pos = None;
                    build_state.drag_row.clear();
                }
            }
        }
    } else if let Some(tmpl) = build_state.placing_template {
        build_state.drag_start_pos = None;
        build_state.drag_row.clear();
        runner.world.collect_queued_builds(0, &mut ghost_pool.queued_cache);

        if let (Ok(window), Ok((camera, global_tf))) = (windows.get_single(), cam_q.get_single()) {
            if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                // Smart template anchor snapping:
                // - MexRing snaps to nearest Mass deposit within 140m!
                // - StorageRing snaps directly onto nearest existing friendly Mex within 140m!
                let mut anchor_x = hit.x;
                let mut anchor_z = hit.z;
                if tmpl == BuildTemplateKind::MexRing {
                    let mut best = (140.0f32, anchor_x, anchor_z);
                    for dep in &runner.world.terrain.deposits {
                        if dep.kind == DepositKind::Mass {
                            let dx = dep.pos.x.to_f32() - hit.x;
                            let dz = dep.pos.z.to_f32() - hit.z;
                            let d = (dx * dx + dz * dz).sqrt();
                            if d < best.0 {
                                best = (d, dep.pos.x.to_f32(), dep.pos.z.to_f32());
                            }
                        }
                    }
                    anchor_x = best.1;
                    anchor_z = best.2;
                } else if tmpl == BuildTemplateKind::StorageRing {
                    let mut best = (140.0f32, anchor_x, anchor_z);
                    for u in &runner.snapshot {
                        if u.team == 0
                            && matches!(
                                u.kind,
                                UnitKind::MassExtractor
                                    | UnitKind::T2MassExtractor
                                    | UnitKind::T3MassExtractor
                            )
                        {
                            let d = Vec2::new(u.pos[0] - hit.x, u.pos[2] - hit.z).length();
                            if d < best.0 {
                                best = (d, u.pos[0], u.pos[2]);
                            }
                        }
                    }
                    anchor_x = best.1;
                    anchor_z = best.2;
                }

                let mut slots: Vec<(UnitKind, Vec3, bool)> = Vec::new();
                for &(k, ox, oz) in tmpl.layout() {
                    let rx = anchor_x + ox;
                    let rz = anchor_z + oz;
                    let (snapped_fx, mut ok) =
                        runner.world.validate_placement(k, Vec2Fx::from_f32(rx, rz));
                    let sx = snapped_fx.x.to_f32();
                    let sz = snapped_fx.z.to_f32();
                    let my_r = k.blueprint().radius.to_f32();
                    if ok {
                        for &(q_kind, q_pos) in &ghost_pool.queued_cache {
                            let min_d = my_r + q_kind.blueprint().radius.to_f32() - 1.0;
                            let dx = sx - q_pos[0];
                            let dz = sz - q_pos[2];
                            if dx * dx + dz * dz < min_d * min_d {
                                ok = false;
                                break;
                            }
                        }
                    }
                    if ok {
                        for &(pk, prev_pos, prev_ok) in &slots {
                            if !prev_ok {
                                continue;
                            }
                            let min_d = my_r + pk.blueprint().radius.to_f32() - 1.0;
                            let dx = sx - prev_pos.x;
                            let dz = sz - prev_pos.z;
                            if dx * dx + dz * dz < min_d * min_d {
                                ok = false;
                                break;
                            }
                        }
                    }
                    let sy = runner.world.terrain.sample_height_f32(sx, sz);
                    slots.push((k, Vec3::new(sx, sy, sz), ok));
                }
                let any_ok = slots.iter().any(|&(_, _, ok)| ok);
                let anchor_y = runner.world.terrain.sample_height_f32(anchor_x, anchor_z);
                build_state.snapped_pos = Some(Vec3::new(anchor_x, anchor_y, anchor_z));
                build_state.valid = any_ok;
                build_state.template_slots = slots;

                if any_ok
                    && !build_state.pointer_over_hud
                    && !minimap.is_hovered
                    && mouse_buttons.just_pressed(MouseButton::Left)
                {
                    let items: Vec<(UnitKind, Vec2)> = build_state
                        .template_slots
                        .iter()
                        .filter(|&&(_, _, ok)| ok)
                        .map(|&(k, p, _)| (k, Vec2::new(p.x, p.z)))
                        .collect();
                    if !items.is_empty() {
                        runner.issue_build_batch(builders, items, shift);
                        audio.play_ui(SfxKind::UiClick, 0.44);
                    }
                    if !shift {
                        build_state.placing_template = None;
                        build_state.template_slots.clear();
                        build_state.snapped_pos = None;
                    }
                }
            } else {
                build_state.template_slots.clear();
                build_state.snapped_pos = None;
                build_state.valid = false;
            }
        }
    } else {
        build_state.drag_start_pos = None;
        build_state.drag_row.clear();
        build_state.template_slots.clear();
    }
}

fn structure_ghost_height(kind: UnitKind) -> f32 {
    match kind {
        UnitKind::LandFactory | UnitKind::AirFactory | UnitKind::NavalFactory => 14.0,
        UnitKind::T2LandFactory | UnitKind::T2AirFactory | UnitKind::T2NavalFactory => 20.0,
        UnitKind::T3LandFactory | UnitKind::T3AirFactory | UnitKind::T3NavalFactory => 24.0,
        UnitKind::Fatboy => 20.5,
        UnitKind::Mavor => 38.0,
        UnitKind::Atlantis => 16.5,
        UnitKind::NovaxCenter => 28.0,
        UnitKind::Monkeylord => 22.0,
        UnitKind::Megalith => 24.0,
        UnitKind::SoulRipper => 16.0,
        UnitKind::Scathis => 22.0,
        UnitKind::GalacticColossus => 36.0,
        UnitKind::Czar => 16.0,
        UnitKind::Tempest => 18.0,
        UnitKind::Paragon => 32.0,
        UnitKind::Ythotha => 34.0,
        UnitKind::Ahwassa => 12.0,
        UnitKind::YolonaOss => 34.0,
        UnitKind::Hovatham => 20.0,
        UnitKind::QuantumGateway => 26.5,
        UnitKind::OmniSensor => 28.0,
        UnitKind::T3HeavyShield => 25.0,
        UnitKind::T3PowerGenerator => 23.0,
        UnitKind::NukeSilo => 21.0,
        UnitKind::T3MassExtractor => 20.5,
        UnitKind::T3MassFabricator => 18.5,
        UnitKind::T2MassFabricator => 11.5,
        UnitKind::T3HeavyArtillery => 26.0,
        UnitKind::T3SamLauncher => 16.5,
        UnitKind::T3PointDefense => 15.0,
        UnitKind::T2Artillery => 16.0,
        UnitKind::T2AaFlak => 13.5,
        UnitKind::ShieldGenerator => 19.5,
        UnitKind::AntiNuke => 19.0,
        UnitKind::T2PowerGenerator => 16.8,
        UnitKind::T2MassExtractor => 15.8,
        UnitKind::TacticalMissileLauncher => 14.0,
        UnitKind::T2PointDefense => 12.8,
        UnitKind::TacticalMissileDefense => 10.5,
        UnitKind::Radar => 22.0,
        UnitKind::Sonar => 14.0,
        UnitKind::HydroPlant => 12.0,
        UnitKind::AaTurret => 11.0,
        UnitKind::TorpedoLauncher => 9.0,
        UnitKind::Wall => 6.0,
        _ => 9.0,
    }
}

/// Draw translucent 3D holographic ghost buildings + footprints for ALL queued structures,
/// plus the active cursor placement hologram, wireframe, adjacency connectors, and range rings!
pub fn draw_build_ghost(
    mut commands: Commands,
    mut gizmos: Gizmos,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    build_state: Res<BuildPlacementState>,
    runner: Res<SimRunner>,
    sel: Res<SelectionState>,
    cache: Res<UnitAssetCache>,
    mut ghost_pool: ResMut<BuildGhostPool>,
    cam_q: Query<&StrategicCamera>,
    mut ghost_q: Query<
        (
            &mut Mesh3d,
            &mut MeshMaterial3d<StandardMaterial>,
            &mut Transform,
            &mut Visibility,
        ),
        With<BuildGhostVisual>,
    >,
) {
    if lobby.in_lobby || pause.open || runner.spectator || runner.is_replay_mode() {
        for &ent in ghost_pool.body_pool.iter().chain(ghost_pool.turret_pool.iter()) {
            if let Ok((_, _, _, mut vis)) = ghost_q.get_mut(ent) {
                *vis = Visibility::Hidden;
            }
        }
        return;
    }

    let show_3d_meshes = cam_q
        .get_single()
        .map_or(true, |c| c.distance < StrategicCamera::ICON_LOD_DISTANCE);

    runner.world.collect_queued_builds(0, &mut ghost_pool.queued_cache);

    // Build list of 3D holographic ghosts: all pending queued builds + active cursor / dragged row / template preview.
    let mut entries: Vec<(UnitKind, Vec3, Handle<StandardMaterial>)> = Vec::with_capacity(
        ghost_pool.queued_cache.len()
            + build_state.drag_row.len().max(build_state.template_slots.len()).max(1),
    );
    for &(q_kind, q_pos) in &ghost_pool.queued_cache {
        entries.push((q_kind, Vec3::from_array(q_pos), cache.mat_ghost_queued.clone()));
    }
    if let Some(kind) = build_state.placing_kind {
        if !build_state.drag_row.is_empty() {
            for &(slot_pos, slot_valid) in &build_state.drag_row {
                let mat = if slot_valid {
                    cache.mat_ghost_valid.clone()
                } else {
                    cache.mat_ghost_invalid.clone()
                };
                entries.push((kind, slot_pos, mat));
            }
        } else if let Some(pos) = build_state.snapped_pos {
            let mat = if build_state.valid {
                cache.mat_ghost_valid.clone()
            } else {
                cache.mat_ghost_invalid.clone()
            };
            entries.push((kind, pos, mat));
        }
    } else if build_state.placing_template.is_some() {
        for &(k, slot_pos, slot_valid) in &build_state.template_slots {
            let mat = if slot_valid {
                cache.mat_ghost_valid.clone()
            } else {
                cache.mat_ghost_invalid.clone()
            };
            entries.push((k, slot_pos, mat));
        }
    }

    // Sync pooled 3D ghost body & turret meshes (zero spawn/despawn churn after warmup!).
    let mut body_used = 0usize;
    let mut turret_used = 0usize;
    let player_faction = runner.world.team_faction(0);
    if show_3d_meshes {
        for (g_kind, g_pos, g_mat) in &entries {
            if let Some(mesh_h) = cache.body_meshes.get(&(player_faction, *g_kind, 0)) {
                let tf = Transform::from_translation(*g_pos);
                if body_used < ghost_pool.body_pool.len() {
                    let ent = ghost_pool.body_pool[body_used];
                    if let Ok((mut m3d, mut mat3d, mut tr, mut vis)) = ghost_q.get_mut(ent) {
                        if m3d.0 != *mesh_h {
                            m3d.0 = mesh_h.clone();
                        }
                        if mat3d.0 != *g_mat {
                            mat3d.0 = g_mat.clone();
                        }
                        *tr = tf;
                        *vis = Visibility::Visible;
                    }
                } else {
                    let ent = commands
                        .spawn((
                            Mesh3d(mesh_h.clone()),
                            MeshMaterial3d(g_mat.clone()),
                            tf,
                            Visibility::Visible,
                            NotShadowCaster,
                            BuildGhostVisual,
                        ))
                        .id();
                    ghost_pool.body_pool.push(ent);
                }
                body_used += 1;
            }
            if let Some(t_mesh_h) = cache.turret_meshes.get(&(player_faction, *g_kind, 0)) {
                let pivot_y = turret_pivot_y(*g_kind).unwrap_or(0.0);
                let tf = Transform::from_translation(*g_pos + Vec3::Y * pivot_y);
                if turret_used < ghost_pool.turret_pool.len() {
                    let ent = ghost_pool.turret_pool[turret_used];
                    if let Ok((mut m3d, mut mat3d, mut tr, mut vis)) = ghost_q.get_mut(ent) {
                        if m3d.0 != *t_mesh_h {
                            m3d.0 = t_mesh_h.clone();
                        }
                        if mat3d.0 != *g_mat {
                            mat3d.0 = g_mat.clone();
                        }
                        *tr = tf;
                        *vis = Visibility::Visible;
                    }
                } else {
                    let ent = commands
                        .spawn((
                            Mesh3d(t_mesh_h.clone()),
                            MeshMaterial3d(g_mat.clone()),
                            tf,
                            Visibility::Visible,
                            NotShadowCaster,
                            BuildGhostVisual,
                        ))
                        .id();
                    ghost_pool.turret_pool.push(ent);
                }
                turret_used += 1;
            }
        }
    }
    for &ent in &ghost_pool.body_pool[body_used..] {
        if let Ok((_, _, _, mut vis)) = ghost_q.get_mut(ent) {
            *vis = Visibility::Hidden;
        }
    }
    for &ent in &ghost_pool.turret_pool[turret_used..] {
        if let Ok((_, _, _, mut vis)) = ghost_q.get_mut(ent) {
            *vis = Visibility::Hidden;
        }
    }

    // Draw crisp footprint outlines + vertical corner ticks for EVERY queued building on the map!
    let queue_edge = Color::srgba(0.28, 0.92, 1.0, 0.80);
    let queue_inner = Color::srgba(0.28, 0.92, 1.0, 0.36);
    for &(q_kind, q_arr) in &ghost_pool.queued_cache {
        let q_pos = Vec3::from_array(q_arr);
        let r = q_kind.blueprint().radius.to_f32();
        let h = structure_ghost_height(q_kind) * 0.45;
        let b0 = q_pos + Vec3::new(-r, 0.6, -r);
        let b1 = q_pos + Vec3::new(r, 0.6, -r);
        let b2 = q_pos + Vec3::new(r, 0.6, r);
        let b3 = q_pos + Vec3::new(-r, 0.6, r);
        for (a, b) in [(b0, b1), (b1, b2), (b2, b3), (b3, b0)] {
            gizmos.line(a, b, queue_edge);
        }
        // Subtle vertical corner brackets + inner grid cross so occupied footprint is unmistakable.
        for corner in [b0, b1, b2, b3] {
            gizmos.line(corner, corner + Vec3::new(0.0, h, 0.0), queue_inner);
        }
        let ir = r * 0.84;
        let i0 = q_pos + Vec3::new(-ir, 0.6, -ir);
        let i1 = q_pos + Vec3::new(ir, 0.6, -ir);
        let i2 = q_pos + Vec3::new(ir, 0.6, ir);
        let i3 = q_pos + Vec3::new(-ir, 0.6, ir);
        for (a, b) in [(i0, i1), (i1, i2), (i2, i3), (i3, i0)] {
            gizmos.line(a, b, queue_inner);
        }
    }

    // Active cursor / dragged-row / Base Build Template wireframes, range rings, adjacency beams & builder lines!
    let preview_items: Vec<(UnitKind, Vec3, bool)> = if let Some(kind) = build_state.placing_kind {
        if !build_state.drag_row.is_empty() {
            build_state
                .drag_row
                .iter()
                .map(|&(p, ok)| (kind, p, ok))
                .collect()
        } else if let Some(pos) = build_state.snapped_pos {
            vec![(kind, pos, build_state.valid)]
        } else {
            return;
        }
    } else if build_state.placing_template.is_some() && !build_state.template_slots.is_empty() {
        build_state.template_slots.clone()
    } else {
        return;
    };

    let terrain = &runner.world.terrain;
    for &(k, s_pos, s_valid) in &preview_items {
        let bp = k.blueprint();
        let r = bp.radius.to_f32();
        let h = structure_ghost_height(k);
        let col = if s_valid {
            Color::srgb(0.22, 0.98, 0.55)
        } else {
            Color::srgb(1.0, 0.25, 0.22)
        };

        let b0 = s_pos + Vec3::new(-r, 0.5, -r);
        let b1 = s_pos + Vec3::new(r, 0.5, -r);
        let b2 = s_pos + Vec3::new(r, 0.5, r);
        let b3 = s_pos + Vec3::new(-r, 0.5, r);
        let t0 = b0 + Vec3::new(0.0, h, 0.0);
        let t1 = b1 + Vec3::new(0.0, h, 0.0);
        let t2 = b2 + Vec3::new(0.0, h, 0.0);
        let t3 = b3 + Vec3::new(0.0, h, 0.0);

        for (a, b) in [
            (b0, b1),
            (b1, b2),
            (b2, b3),
            (b3, b0),
            (t0, t1),
            (t1, t2),
            (t2, t3),
            (t3, t0),
            (b0, t0),
            (b1, t1),
            (b2, t2),
            (b3, t3),
        ] {
            gizmos.line(a, b, col);
        }
    }

    // Preview Weapon/Radar/Shield/TMD/SMD Range Rings for single placement or anchor slot of a template!
    let anchor_pos = build_state.snapped_pos.unwrap_or(preview_items[0].1);
    for &(k, s_pos, _) in preview_items.iter().take(if build_state.placing_template.is_some() { 4 } else { 1 }) {
        let bp = k.blueprint();
        if let Some(wpn) = bp.weapon {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                wpn.range.to_f32(),
                40,
                Color::srgba(1.0, 0.34, 0.28, 0.65),
            );
        }
        if bp.radar_radius.to_f32() > 0.0 {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                bp.radar_radius.to_f32(),
                52,
                Color::srgba(0.22, 0.88, 1.0, 0.68),
            );
        }
        if bp.sonar_radius.to_f32() > 0.0 {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                bp.sonar_radius.to_f32(),
                52,
                Color::srgba(0.16, 0.96, 0.84, 0.68),
            );
        }
        if let Some((_, shield_r, _)) = k.shield_spec() {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                shield_r.to_f32(),
                52,
                Color::srgba(0.24, 0.90, 1.0, 0.82),
            );
        }
        if let Some((tmd_r, _)) = k.tmd_spec() {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                tmd_r.to_f32(),
                44,
                Color::srgba(0.32, 0.94, 1.0, 0.78),
            );
        }
        if let Some(smd_r) = k.smd_range() {
            draw_terrain_ring(
                &mut gizmos,
                terrain,
                s_pos.x,
                s_pos.z,
                smd_r.to_f32(),
                52,
                Color::srgba(1.0, 0.82, 0.24, 0.82),
            );
        }
    }

    // Live SupCom Adjacency Bonus Preview Connectors (MassOutput=Emerald, EnergyOutput=Gold, EnergyDiscount=Cyan)
    // drawn against existing structures, queued ghosts, AND sibling buildings inside an active Template!
    let adj_color = |ak: AdjacencyKind| match ak {
        AdjacencyKind::MassOutput => Color::srgb(0.24, 1.0, 0.56),
        AdjacencyKind::EnergyOutput => Color::srgb(1.0, 0.86, 0.24),
        AdjacencyKind::EnergyDiscount => Color::srgb(0.28, 0.92, 1.0),
    };
    for (idx_a, &(ka, pa, ok_a)) in preview_items.iter().enumerate() {
        if !ok_a {
            continue;
        }
        // 1. Sibling links inside the active Build Template / Drag Row!
        for &(kb, pb, ok_b) in &preview_items[(idx_a + 1)..] {
            if !ok_b {
                continue;
            }
            if let Some((ak, limit)) = adjacency_link_spec(ka, kb) {
                let d = Vec2::new(pa.x - pb.x, pa.z - pb.z).length();
                if d <= limit as f32 {
                    let c = adj_color(ak);
                    gizmos.line(pa + Vec3::new(0.0, 5.0, 0.0), pb + Vec3::new(0.0, 5.0, 0.0), c);
                    gizmos.line(pa + Vec3::new(0.0, 6.6, 0.0), pb + Vec3::new(0.0, 6.6, 0.0), c);
                }
            }
        }
        // 2. Links against existing completed/in-progress Team 0 structures!
        for u in &runner.snapshot {
            if u.team != 0 {
                continue;
            }
            if let Some((ak, limit)) = adjacency_link_spec(ka, u.kind) {
                let d = Vec2::new(pa.x - u.pos[0], pa.z - u.pos[2]).length();
                if d <= limit as f32 {
                    let u_pos = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
                    let c = adj_color(ak);
                    gizmos.line(pa + Vec3::new(0.0, 5.0, 0.0), u_pos, c);
                    gizmos.line(pa + Vec3::new(0.0, 6.6, 0.0), u_pos + Vec3::new(0.0, 1.6, 0.0), c);
                }
            }
        }
        // 3. Links against already-queued ghost buildings!
        for &(q_kind, q_arr) in &ghost_pool.queued_cache {
            if let Some((ak, limit)) = adjacency_link_spec(ka, q_kind) {
                let d = Vec2::new(pa.x - q_arr[0], pa.z - q_arr[2]).length();
                if d <= limit as f32 {
                    let q_pos = Vec3::new(q_arr[0], q_arr[1] + 5.0, q_arr[2]);
                    let c = adj_color(ak);
                    gizmos.line(pa + Vec3::new(0.0, 5.0, 0.0), q_pos, c);
                }
            }
        }
    }

    // Preview line from selected builders to the anchor.
    let line_col = Color::srgba(0.28, 0.92, 1.0, 0.45);
    for u in &runner.snapshot {
        if u.team == 0 && u.kind.is_builder() && sel.selected.contains(&u.id) {
            let start = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
            gizmos.line(start, anchor_pos + Vec3::new(0.0, 4.0, 0.0), line_col);
        }
    }
}

/// Update top-right Mass/Energy streaming HUD, context text, and clickable command buttons.
pub fn update_economy_and_context_hud(
    runner: Res<SimRunner>,
    sel: Res<SelectionState>,
    build_state: Res<BuildPlacementState>,
    mut eco_text_q: Query<
        &mut Text,
        (
            With<EconomyHudText>,
            Without<ContextPanelText>,
            Without<CommandButtonLabel>,
        ),
    >,
    mut ctx_text_q: Query<
        &mut Text,
        (
            With<ContextPanelText>,
            Without<EconomyHudText>,
            Without<CommandButtonLabel>,
        ),
    >,
    mut ctx_root_q: Query<
        &mut Node,
        (
            With<ContextPanelRoot>,
            Without<MassBarFill>,
            Without<EnergyBarFill>,
            Without<CommandButtonRow>,
            Without<CommandButtonSlot>,
            Without<BuildTierTabRow>,
            Without<BuildTierTabButton>,
        ),
    >,
    mut row_node_q: Query<
        &mut Node,
        (
            With<CommandButtonRow>,
            Without<ContextPanelRoot>,
            Without<CommandButtonSlot>,
            Without<BuildTierTabRow>,
            Without<BuildTierTabButton>,
            Without<MassBarFill>,
            Without<EnergyBarFill>,
        ),
    >,
    mut tab_row_q: Query<
        &mut Node,
        (
            With<BuildTierTabRow>,
            Without<ContextPanelRoot>,
            Without<CommandButtonRow>,
            Without<CommandButtonSlot>,
            Without<BuildTierTabButton>,
            Without<MassBarFill>,
            Without<EnergyBarFill>,
        ),
    >,
    mut tab_btn_q: Query<
        (&BuildTierTabButton, &mut Node, &mut BorderColor),
        (
            Without<ContextPanelRoot>,
            Without<BuildTierTabRow>,
            Without<CommandButtonRow>,
            Without<CommandButtonSlot>,
            Without<MassBarFill>,
            Without<EnergyBarFill>,
        ),
    >,
    mut btn_node_q: Query<
        (&CommandButtonSlot, &mut Node, &mut BorderColor),
        (
            Without<ContextPanelRoot>,
            Without<CommandButtonRow>,
            Without<BuildTierTabRow>,
            Without<BuildTierTabButton>,
            Without<MassBarFill>,
            Without<EnergyBarFill>,
        ),
    >,
    mut btn_lbl_q: Query<
        (&CommandButtonLabel, &mut Text),
        (Without<EconomyHudText>, Without<ContextPanelText>),
    >,
    mut mass_bar_q: Query<
        &mut Node,
        (
            With<MassBarFill>,
            Without<ContextPanelRoot>,
            Without<EnergyBarFill>,
            Without<CommandButtonRow>,
            Without<CommandButtonSlot>,
            Without<BuildTierTabRow>,
            Without<BuildTierTabButton>,
        ),
    >,
    mut energy_bar_q: Query<
        &mut Node,
        (
            With<EnergyBarFill>,
            Without<ContextPanelRoot>,
            Without<MassBarFill>,
            Without<CommandButtonRow>,
            Without<CommandButtonSlot>,
            Without<BuildTierTabRow>,
            Without<BuildTierTabButton>,
        ),
    >,
) {
    let observer_ui = runner.spectator || runner.is_replay_mode();
    if let Ok(mut root) = ctx_root_q.get_single_mut() {
        root.display = if observer_ui {
            Display::None
        } else {
            Display::Flex
        };
    }

    if observer_ui {
        // Live 2–8 Player Scoreboard in Spectator & Replay modes (highlights active Fog-of-War POV!).
        if let Ok(mut text) = eco_text_q.get_single_mut() {
            const NAMES: [&str; 8] = [
                "BLUE   ", "RED    ", "EMERALD", "GOLD   ", "VIOLET ", "ORANGE ", "TEAL   ",
                "PINK   ",
            ];
            let mut lines = Vec::with_capacity(9);
            lines.push(if runner.is_replay_mode() {
                "REPLAY SCOREBOARD".to_string()
            } else {
                "SPECTATOR SCOREBOARD (ALL AI)".to_string()
            });
            let is_team_mode = matches!(
                runner.world.game_mode,
                sim_core::GameMode::Skirmish2v2 | sim_core::GameMode::Skirmish4v4
            );
            for slot in 0..sim_core::MAX_PLAYERS {
                if !runner.world.active_players[slot] {
                    continue;
                }
                let pov_mark = if runner.pov_team == Some(slot as u8) {
                    ">"
                } else {
                    " "
                };
                let units = runner
                    .snapshot
                    .iter()
                    .filter(|u| u.team == slot as u8)
                    .count();
                let e = &runner.world.economies[slot];
                let fac_tag = runner.world.team_faction(slot as u8).short_tag();
                let team_tag = if is_team_mode {
                    format!("T{} {}", runner.world.alliances[slot] + 1, fac_tag)
                } else {
                    fac_tag.to_string()
                };
                if runner.world.eliminated[slot] {
                    lines.push(format!("{}{} [{}] :  ELIMINATED", pov_mark, NAMES[slot], team_tag));
                } else {
                    let m_inc = e.mass_income.to_f32();
                    let e_inc = e.energy_income.to_f32();
                    let m_str = if m_inc >= 1000.0 {
                        format!("+{:.1}kM", m_inc / 1000.0)
                    } else if m_inc >= 100.0 {
                        format!("+{:.0}M", m_inc)
                    } else {
                        format!("+{:.1}M", m_inc)
                    };
                    let e_str = if e_inc >= 10_000.0 {
                        format!("+{:.0}kE", e_inc / 1000.0)
                    } else if e_inc >= 1000.0 {
                        format!("+{:.1}kE", e_inc / 1000.0)
                    } else {
                        format!("+{:.0}E", e_inc)
                    };
                    lines.push(format!(
                        "{}{} [{}] : {:>3}u | {:>6} {:>6}",
                        pov_mark, NAMES[slot], team_tag, units, m_str, e_str
                    ));
                }
            }
            **text = lines.join("\n");
        }
        if let Ok(mut node) = mass_bar_q.get_single_mut() {
            node.width = Val::Percent(0.0);
        }
        if let Ok(mut node) = energy_bar_q.get_single_mut() {
            node.width = Val::Percent(0.0);
        }
        for mut row_node in row_node_q.iter_mut() {
            row_node.display = Display::None;
        }
        for mut tr in tab_row_q.iter_mut() {
            tr.display = Display::None;
        }
        for (_, mut btn_node, _) in btn_node_q.iter_mut() {
            btn_node.display = Display::None;
        }
        return;
    }

    let eco = &runner.world.economies[0];
    let m_stored = eco.mass_stored.to_f32();
    let m_cap = eco.mass_capacity.to_f32().max(1.0);
    let m_inc = eco.mass_income.to_f32();
    let m_drain = eco.mass_drain.to_f32();
    let m_net = m_inc - m_drain;
    let m_eff = (eco.mass_efficiency.to_f32() * 100.0).round() as i32;

    let e_stored = eco.energy_stored.to_f32();
    let e_cap = eco.energy_capacity.to_f32().max(1.0);
    let e_inc = eco.energy_income.to_f32();
    let e_drain = eco.energy_drain.to_f32();
    let e_net = e_inc - e_drain;
    let e_eff = (eco.energy_efficiency.to_f32() * 100.0).round() as i32;

    if let Ok(mut text) = eco_text_q.get_single_mut() {
        let stall_tag = if m_eff < 100 || e_eff < 100 {
            format!("  [STALL {}%]", m_eff.min(e_eff))
        } else {
            String::new()
        };
        let radar_tag = if !runner.world.intels[0].radar_online {
            "  [RADAR OFF]"
        } else {
            ""
        };
        **text = format!(
            "MASS:   {:>4.0} / {:<4.0}  (+{:.1} / -{:.1}  net {:+.1}){}\n\
             ENERGY: {:>4.0} / {:<4.0}  (+{:.0} / -{:.0}  net {:+.0}){}",
            m_stored,
            m_cap,
            m_inc,
            m_drain,
            m_net,
            stall_tag,
            e_stored,
            e_cap,
            e_inc,
            e_drain,
            e_net,
            radar_tag
        );
    }

    if let Ok(mut node) = mass_bar_q.get_single_mut() {
        node.width = Val::Percent((m_stored / m_cap * 100.0).clamp(0.0, 100.0));
    }
    if let Ok(mut node) = energy_bar_q.get_single_mut() {
        node.width = Val::Percent((e_stored / e_cap * 100.0).clamp(0.0, 100.0));
    }

    let builders = selected_builders(&runner, &sel);
    let factories = selected_factories(&runner, &sel);

    // Sync Tier Tab strip (`[T1]` | `[T2]` | `[T3]` | `[EXP]` | `[TMPL]`) visibility & active highlight!
    let allow_templates = !builders.is_empty();
    let tab_max_tier: Option<u8> = if !builders.is_empty() {
        Some(builder_max_tier(&runner, &sel))
    } else if !factories.is_empty() {
        let first_kind = runner
            .snapshot
            .iter()
            .find(|u| u.id == factories[0])
            .map(|u| u.kind)
            .unwrap_or(UnitKind::LandFactory);
        Some(factory_max_tier(first_kind))
    } else {
        None
    };
    let active_tab = tab_max_tier
        .map(|mt| build_state.active_tab.clamp_to_max(mt, allow_templates))
        .unwrap_or(BuildTierTab::T1);
    if let Ok(mut tr) = tab_row_q.get_single_mut() {
        tr.display = if tab_max_tier.is_some() {
            Display::Flex
        } else {
            Display::None
        };
    }
    for (tb, mut tnode, mut tborder) in tab_btn_q.iter_mut() {
        if let Some(mt) = tab_max_tier {
            let show_tab = if tb.0 == BuildTierTab::Templates {
                allow_templates
            } else {
                tb.0.tier_num() <= mt
            };
            if show_tab {
                tnode.display = Display::Flex;
                let is_active = tb.0 == active_tab;
                *tborder = if is_active {
                    match tb.0 {
                        BuildTierTab::Templates => BorderColor(Color::srgb(0.24, 1.0, 0.68)),
                        BuildTierTab::Exp => BorderColor(Color::srgb(1.0, 0.36, 0.24)),
                        BuildTierTab::T3 => BorderColor(Color::srgb(0.86, 0.52, 1.0)),
                        BuildTierTab::T2 => BorderColor(Color::srgb(1.0, 0.80, 0.24)),
                        BuildTierTab::T1 => BorderColor(Color::srgb(0.32, 0.96, 1.0)),
                    }
                } else {
                    BorderColor(Color::srgba(0.24, 0.44, 0.62, 0.65))
                };
            } else {
                tnode.display = Display::None;
            }
        } else {
            tnode.display = Display::None;
        }
    }

    const TACTICAL_LABELS: [&str; 7] = [
        "[F] Attack-Move",
        "[P] Patrol",
        "[G] Guard",
        "[X] Stop",
        "[L] Load",
        "[U] Unload",
        "[Y] Auto-Ferry",
    ];

    if !builders.is_empty() {
        let pf = runner.world.team_faction(0);
        let max_t = builder_max_tier(&runner, &sel);
        let is_tmpl_tab = active_tab == BuildTierTab::Templates;
        let tmpls = if is_tmpl_tab {
            available_templates(max_t)
        } else {
            Vec::new()
        };
        let build_list: &[UnitKind] = builder_tab_items(active_tab, pf);
        let item_count = if is_tmpl_tab {
            tmpls.len()
        } else {
            build_list.len()
        };
        let selected_acu = runner
            .snapshot
            .iter()
            .find(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Acu);
        if let Ok(mut ctx_text) = ctx_text_q.get_single_mut() {
            let mode_str = if let Some(t) = build_state.placing_template {
                format!(
                    "  >>> TEMPLATE: {} (LMB=Stamp, Shift=Chain, RMB=Cancel)",
                    t.name()
                )
            } else if let Some(k) = build_state.placing_kind {
                if k.blueprint_for(pf).requires_deposit.is_some() {
                    format!(
                        "  >>> {} (LMB=Build, Shift=Chain, RMB=Cancel)",
                        k.blueprint_for(pf).name
                    )
                } else {
                    format!(
                        "  >>> {} (LMB=Build, LMB-Drag=Row, Shift=Chain, RMB=Cancel)",
                        k.blueprint_for(pf).name
                    )
                }
            } else if sel.command_mode != CommandMode::None {
                format!("  >>> {}", sel.command_mode.prompt())
            } else if let Some(acu) = selected_acu {
                let oc_status = if acu.overcharge_ready {
                    "READY"
                } else {
                    "1500E"
                };
                format!(
                    "  |  [O] Overcharge ({})  |  [Z] Tabs/Templates  |  [P] Patrol  |  Vet: ★{}",
                    oc_status, acu.vet_level
                )
            } else {
                "  |  [Z] Tabs/Templates  |  [P] Patrol  |  [G] Guard  |  RMB=Assist/Repair".into()
            };
            **ctx_text = format!(
                "{} BUILD MENU ({} builder(s)){}",
                active_tab.title(),
                builders.len(),
                mode_str
            );
        }
        for (row_idx, mut row_node) in row_node_q.iter_mut().enumerate() {
            row_node.display = if row_idx == 0 || item_count > 7 {
                Display::Flex
            } else {
                Display::None
            };
        }
        for (slot, mut btn_node, mut border) in btn_node_q.iter_mut() {
            if slot.0 < item_count {
                btn_node.display = Display::Flex;
                if is_tmpl_tab {
                    let t = tmpls[slot.0];
                    let active = build_state.placing_template == Some(t);
                    *border = if active {
                        BorderColor(Color::srgb(0.28, 1.0, 0.62))
                    } else {
                        BorderColor(Color::srgba(0.26, 0.88, 0.66, 0.82))
                    };
                } else {
                    let active = build_state.placing_kind == Some(build_list[slot.0]);
                    *border = if active {
                        BorderColor(Color::srgb(0.28, 1.0, 0.62))
                    } else if build_list[slot.0].tech_level() >= 4 {
                        BorderColor(Color::srgb(1.0, 0.36, 0.24))
                    } else if build_list[slot.0].tech_level() == 3 {
                        BorderColor(Color::srgb(0.84, 0.48, 1.0))
                    } else if build_list[slot.0].tech_level() == 2 {
                        BorderColor(Color::srgba(0.95, 0.72, 0.24, 0.85))
                    } else {
                        BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.75))
                    };
                }
            } else {
                btn_node.display = Display::None;
            }
        }
        for (lbl, mut text) in btn_lbl_q.iter_mut() {
            if lbl.0 < item_count {
                if is_tmpl_tab {
                    let t = tmpls[lbl.0];
                    let cost = format_mass_short(t.total_mass_cost(pf));
                    **text = format!("{} {} {}", slot_key_prefix(lbl.0), t.short_label(), cost);
                } else {
                    **text = command_button_label(lbl.0, build_list[lbl.0], pf);
                }
            }
        }
    } else if !factories.is_empty() {
        let first = runner.snapshot.iter().find(|u| u.id == factories[0]);
        let first_kind = first.map(|f| f.kind).unwrap_or(UnitKind::LandFactory);
        let (q_len, rep, fac_paused, prog, up_prog) = first
            .map(|f| {
                (
                    f.factory_queue_len,
                    f.factory_repeat,
                    f.factory_paused,
                    (f.factory_progress * 100.0) as i32,
                    (f.upgrade_progress * 100.0) as i32,
                )
            })
            .unwrap_or((0, false, false, 0, 0));
        let roster: &[UnitKind] = factory_tab_items(first_kind, active_tab);
        let title = match first_kind {
            UnitKind::T2LandFactory => "T2 LAND FACTORY HQ",
            UnitKind::T3LandFactory => "T3 LAND FACTORY HQ",
            UnitKind::Fatboy => "UEF FATBOY T4 MOBILE FACTORY",
            UnitKind::Atlantis => "UEF ATLANTIS T4 SUBMERSIBLE CARRIER",
            UnitKind::Megalith => "CYBRAN MEGALITH T4 MOBILE FACTORY",
            UnitKind::Czar => "AEON CZAR T4 FLYING CARRIER",
            UnitKind::Tempest => "AEON TEMPEST T4 NAVAL FACTORY",
            UnitKind::Hovatham => "SERAPHIM HOVATHAM T4 MOBILE FACTORY",
            UnitKind::QuantumGateway => "T3 QUANTUM GATEWAY",
            UnitKind::AirFactory => "AIR FACTORY",
            UnitKind::T2AirFactory => "T2 AIR FACTORY HQ",
            UnitKind::T3AirFactory => "T3 AIR FACTORY HQ",
            UnitKind::NavalFactory => "NAVAL FACTORY",
            UnitKind::T2NavalFactory => "T2 NAVAL FACTORY HQ",
            UnitKind::T3NavalFactory => "T3 NAVAL FACTORY HQ",
            _ => "LAND FACTORY",
        };
        let repeat_slot = roster.len();
        let pause_slot = repeat_slot + 1;
        let upgradeable = selected_upgradeable(&runner, &sel);
        let upgrade_slot = if !upgradeable.is_empty() {
            Some(pause_slot + 1)
        } else {
            None
        };
        let upgrade_label = match first_kind.upgrade_target() {
            Some(target) => format!(
                "[U] -> T{} {}",
                target.tech_level(),
                format_mass_short(target.blueprint().mass_cost)
            ),
            None => String::new(),
        };

        if let Ok(mut ctx_text) = ctx_text_q.get_single_mut() {
            let up_tag = if up_prog > 0 {
                format!("  |  UPGRADING: {}%", up_prog)
            } else {
                String::new()
            };
            let pause_tag = if fac_paused { "  |  [PAUSED]" } else { "" };
            **ctx_text = format!(
                "{} [{}] ({})  |  Queue: {}  |  {}%{}{}  |  Shift=x5  |  RMB=Rally",
                title,
                active_tab.title(),
                factories.len(),
                q_len,
                prog,
                pause_tag,
                up_tag
            );
        }
        let max_vis = upgrade_slot.unwrap_or(pause_slot);
        for (row_idx, mut row_node) in row_node_q.iter_mut().enumerate() {
            row_node.display = if row_idx == 0 || max_vis >= 7 {
                Display::Flex
            } else {
                Display::None
            };
        }
        for (slot, mut btn_node, mut border) in btn_node_q.iter_mut() {
            if slot.0 <= max_vis {
                btn_node.display = Display::Flex;
                *border = if slot.0 == repeat_slot && rep {
                    BorderColor(Color::srgb(0.28, 1.0, 0.62))
                } else if slot.0 == pause_slot && fac_paused {
                    BorderColor(Color::srgb(1.0, 0.42, 0.24))
                } else if upgrade_slot == Some(slot.0) {
                    BorderColor(Color::srgb(1.0, 0.78, 0.24))
                } else {
                    BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.75))
                };
            } else {
                btn_node.display = Display::None;
            }
        }
        for (lbl, mut text) in btn_lbl_q.iter_mut() {
            if lbl.0 < roster.len() {
                **text = command_button_label(lbl.0, roster[lbl.0], runner.world.team_faction(0));
            } else if lbl.0 == repeat_slot {
                **text = if rep {
                    "[T] Repeat: ON".into()
                } else {
                    "[T] Repeat: OFF".into()
                };
            } else if lbl.0 == pause_slot {
                **text = if fac_paused {
                    "[P] RESUME".into()
                } else {
                    "[P] Pause".into()
                };
            } else if upgrade_slot == Some(lbl.0) {
                **text = upgrade_label.clone();
            }
        }
    } else if !sel.selected.is_empty() {
        let mut mobile_count = 0usize;
        let mut has_transport = false;
        let mut has_transportable = false;
        let mut cargo_cur = 0u32;
        let mut cargo_cap = 0u32;
        let mut shield_info: Option<(f32, f32, bool)> = None;
        let mut up_info: Option<i32> = None;
        let mut nuke_silo_info: Option<(u8, i32)> = None;
        let mut smd_info: Option<(u8, i32)> = None;
        for u in &runner.snapshot {
            if u.team == 0 && sel.selected.contains(&u.id) {
                if !u.kind.blueprint().is_structure {
                    mobile_count += 1;
                }
                if u.kind.is_transport() {
                    has_transport = true;
                    cargo_cur += u.cargo_count as u32;
                    cargo_cap += u.cargo_capacity as u32;
                }
                if u.kind.is_transportable() {
                    has_transportable = true;
                }
                if u.shield_max_hp > 0.0 && shield_info.is_none() {
                    shield_info = Some((u.shield_hp, u.shield_max_hp, u.shield_active));
                }
                if u.upgrade_progress > 0.001 && up_info.is_none() {
                    up_info = Some((u.upgrade_progress * 100.0) as i32);
                }
                if matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss)
                    && u.build_progress >= 0.999
                    && nuke_silo_info.is_none()
                {
                    nuke_silo_info = Some((u.nuke_stock, (u.nuke_charge * 100.0) as i32));
                }
                if u.kind == UnitKind::AntiNuke && u.build_progress >= 0.999 && smd_info.is_none() {
                    smd_info = Some((u.nuke_stock, (u.nuke_charge * 100.0) as i32));
                }
            }
        }
        let upgradeable = selected_upgradeable(&runner, &sel);
        let nuke_only = mobile_count == 0 && nuke_silo_info.is_some();
        let struct_upgrade_only = mobile_count == 0 && !nuke_only && !upgradeable.is_empty();
        let upgrade_target_lbl = if struct_upgrade_only {
            runner
                .snapshot
                .iter()
                .find(|u| u.id == upgradeable[0])
                .and_then(|u| u.kind.upgrade_target())
                .map(|t| format!("[U] Upgrade -> {} {}M", t.blueprint().name, t.blueprint().mass_cost))
                .unwrap_or_else(|| "[U] Upgrade".into())
        } else {
            String::new()
        };
        let max_slots = if nuke_only || struct_upgrade_only {
            1
        } else if has_transport {
            7
        } else if has_transportable {
            5
        } else if mobile_count > 0 {
            4
        } else {
            0
        };
        if let Ok(mut ctx_text) = ctx_text_q.get_single_mut() {
            let cargo_tag = if has_transport {
                format!("  |  Cargo: {}/{}", cargo_cur, cargo_cap)
            } else if let Some((stock, pct)) = nuke_silo_info {
                format!("  |  Nukes Ready: {}/3 (Loading: {}%)", stock, pct)
            } else if let Some((stock, pct)) = smd_info {
                format!("  |  SMD Interceptors: {}/4 (Loading: {}%)", stock, pct)
            } else if let Some((sh, smax, active)) = shield_info {
                format!(
                    "  |  Shield: {:.0}/{:.0} ({})",
                    sh,
                    smax,
                    if active { "ONLINE" } else { "RECHARGING" }
                )
            } else if let Some(up_pct) = up_info {
                format!("  |  UPGRADING: {}%", up_pct)
            } else {
                String::new()
            };
            let mode_tag = if sel.command_mode != CommandMode::None {
                format!("  >>> {}", sel.command_mode.prompt())
            } else if nuke_only {
                "  |  Press [N] to launch Strategic Nuclear Missile anywhere!".into()
            } else if struct_upgrade_only {
                "  |  [U] Upgrade (Engineers can assist!)".into()
            } else {
                "  |  RMB=Move/Attack/Board  |  RMB-Drag=Line Formation".into()
            };
            **ctx_text = format!("SELECTED ({}){}{}", sel.selected.len(), cargo_tag, mode_tag);
        }
        for mut row_node in row_node_q.iter_mut() {
            row_node.display = if max_slots > 0 {
                Display::Flex
            } else {
                Display::None
            };
        }
        for (slot, mut btn_node, mut border) in btn_node_q.iter_mut() {
            if slot.0 < max_slots {
                btn_node.display = Display::Flex;
                let active = !struct_upgrade_only
                    && !nuke_only
                    && matches!(
                        (slot.0, sel.command_mode),
                        (0, CommandMode::AttackMove)
                            | (1, CommandMode::Patrol)
                            | (2, CommandMode::Guard)
                            | (4, CommandMode::LoadTransport)
                            | (5, CommandMode::UnloadTransport)
                            | (6, CommandMode::FerryTransport)
                    );
                *border = if nuke_only {
                    BorderColor(Color::srgb(1.0, 0.30, 0.22))
                } else if struct_upgrade_only {
                    BorderColor(Color::srgb(1.0, 0.78, 0.24))
                } else if active {
                    BorderColor(Color::srgb(0.28, 1.0, 0.62))
                } else {
                    BorderColor(Color::srgba(0.28, 0.56, 0.78, 0.75))
                };
            } else {
                btn_node.display = Display::None;
            }
        }
        for (lbl, mut text) in btn_lbl_q.iter_mut() {
            if lbl.0 < max_slots {
                if nuke_only {
                    let st = nuke_silo_info.map(|x| x.0).unwrap_or(0);
                    **text = if st > 0 {
                        format!("[N] LAUNCH NUKE ({}/3)", st)
                    } else {
                        "LOADING NUKE...".into()
                    };
                } else if struct_upgrade_only {
                    **text = upgrade_target_lbl.clone();
                } else {
                    **text = TACTICAL_LABELS[lbl.0].into();
                }
            }
        }
    } else {
        if let Ok(mut ctx_text) = ctx_text_q.get_single_mut() {
            let fac_name = runner.world.team_faction(0).name().to_ascii_uppercase();
            **ctx_text = format!(
                "{} T1–T4 COMMAND  |  [Tab] Idle Eng  |  [F4] Idle Fac  |  [U] Upgrade  |  [N] Nuke  |  [,] ACU",
                fac_name
            );
        }
        for mut row_node in row_node_q.iter_mut() {
            row_node.display = Display::None;
        }
        for (_, mut btn_node, _) in btn_node_q.iter_mut() {
            btn_node.display = Display::None;
        }
    }
}

fn fmt_eta(secs: f32) -> String {
    let s = secs.ceil().max(1.0) as u32;
    if s >= 60 {
        format!("{}:{:02}", s / 60, s % 60)
    } else {
        format!("0:{:02}", s)
    }
}

fn format_blueprint_tooltip(kind: UnitKind, faction: Faction, active_bp: Option<f32>) -> String {
    let bp = kind.blueprint_for(faction);
    let tier = kind.tech_level();
    let mut lines = Vec::with_capacity(6);
    lines.push(format!("{}  [T{}]", bp.name, tier));
    if bp.mass_cost > 0 {
        lines.push(format!(
            "Cost: {} M  |  {} E  |  {} BT",
            bp.mass_cost, bp.energy_cost, bp.build_time
        ));
        if let Some(power) = active_bp.filter(|&v| v > 0.1) {
            let secs = (bp.build_time.max(1) as f32) / power;
            let m_drain = bp.mass_cost as f32 / secs.max(0.1);
            let e_drain = bp.energy_cost as f32 / secs.max(0.1);
            lines.push(format!(
                "ETA: {}  |  Drain: -{:.1} M/s, -{:.0} E/s  ({:.0} BP)",
                fmt_eta(secs),
                m_drain,
                e_drain,
                power
            ));
        }
    }
    let mut stats = format!("HP: {:.0}", bp.max_hp.to_f32());
    if let Some((sh_max, sh_r, sh_reg)) = kind.shield_spec() {
        stats.push_str(&format!(
            "  |  Shield: {:.0} ({:.0}m, +{:.0}/s)",
            sh_max.to_f32(),
            sh_r.to_f32(),
            sh_reg.to_f32()
        ));
    }
    if bp.max_speed.to_f32() > 0.0 {
        stats.push_str(&format!("  |  Spd: {:.0} m/s", bp.max_speed.to_f32()));
    }
    lines.push(stats);
    if let Some(wpn) = bp.weapon {
        let dps = wpn.damage.to_f32() * (sim_core::SIM_HZ as f32 / wpn.reload_ticks.max(1) as f32);
        let mut wline = format!(
            "Weapon: {:.0} DPS  |  Range: {:.0}m",
            dps,
            wpn.range.to_f32()
        );
        if wpn.splash_radius.to_f32() > 0.0 {
            wline.push_str(&format!("  |  AoE: {:.0}m", wpn.splash_radius.to_f32()));
        }
        lines.push(wline);
    } else if let Some((tmd_r, reload)) = kind.tmd_spec() {
        lines.push(format!(
            "TMD Laser: Intercepts missiles within {:.0}m ({:.1}s cd)",
            tmd_r.to_f32(),
            reload as f32 / sim_core::SIM_HZ as f32
        ));
    } else if bp.mass_gen.to_f32() > 0.0 || bp.energy_gen.to_f32() > 0.0 || bp.energy_upkeep.to_f32() > 0.0 {
        lines.push(format!(
            "Eco: +{:.0} M/s  |  +{:.0} E/s  |  Upkeep: -{:.0} E/s",
            bp.mass_gen.to_f32(),
            bp.energy_gen.to_f32(),
            bp.energy_upkeep.to_f32()
        ));
    }
    lines.push(kind.role_summary_for(faction).to_string());
    lines.join("\n")
}

/// Update the ACU Enhancement strip, SACU Preset strip, live Hover Tooltip, Unit Inspector, & T4/Nuke Tracker!
#[allow(clippy::too_many_arguments)]
pub fn update_inspector_and_acu_upgrade_hud(
    lobby: Res<LobbyState>,
    runner: Res<SimRunner>,
    sel: Res<SelectionState>,
    build_state: Res<BuildPlacementState>,
    mut row_nodes: ParamSet<(
        Query<&mut Node, With<AcuUpgradeRow>>,
        Query<&mut Node, With<SacuPresetRow>>,
        Query<&mut Node, With<InspectorPanelNode>>,
        Query<&mut Node, With<StrategicTrackerNode>>,
    )>,
    mut acu_btn_q: Query<(&AcuUpgradeButton, &mut BorderColor), Without<SacuPresetButton>>,
    mut sacu_btn_q: Query<(&SacuPresetButton, &mut BorderColor), Without<AcuUpgradeButton>>,
    mut texts: ParamSet<(
        Query<(&AcuUpgradeLabel, &mut Text)>,
        Query<(&SacuPresetLabel, &mut Text)>,
        Query<&mut Text, With<InspectorPanelText>>,
        Query<&mut Text, With<StrategicTrackerText>>,
    )>,
) {
    // 0. Sync Live T4 Experimental & Strategic Nuke Construction Tracker (also visible in Spectator mode!).
    {
        let mut tracker_show = false;
        let mut tracker_str = String::new();
        if !lobby.in_lobby {
            const TEAM_TAGS: [&str; 8] = ["BLU", "RED", "EMR", "GLD", "VLT", "ORG", "TEL", "PNK"];
            let mut entries: Vec<String> = Vec::new();
            let observer_mode = runner.spectator || runner.is_replay_mode();
            for u in &runner.snapshot {
                let show_unit = if observer_mode {
                    runner.pov_team.map_or(true, |t| u.team == t)
                } else {
                    u.team == 0
                };
                if !show_unit {
                    continue;
                }
                let prefix = if observer_mode && runner.pov_team.is_none() {
                    format!("[{}] ", TEAM_TAGS[u.team as usize % 8])
                } else {
                    String::new()
                };
                if u.kind.is_experimental() && u.build_progress < 0.999 {
                    let pct = (u.build_progress * 100.0).clamp(0.0, 99.0) as i32;
                    let filled = ((pct as usize) / 10).min(10);
                    let bar: String = (0..10).map(|k| if k < filled { '#' } else { '-' }).collect();
                    entries.push(format!(
                        "{}T4 {}: [{}] {:>2}%",
                        prefix,
                        u.kind.blueprint_for(u.faction).name,
                        bar,
                        pct
                    ));
                } else if matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss)
                    && u.build_progress >= 0.999
                {
                    let label = if u.kind == UnitKind::YolonaOss {
                        "Yolona Oss"
                    } else {
                        "Nuke Silo"
                    };
                    if u.nuke_stock > 0 && u.nuke_charge <= 0.01 {
                        entries.push(format!(
                            "{}{}: {}/3 ARMED [N]",
                            prefix, label, u.nuke_stock
                        ));
                    } else if u.nuke_charge > 0.005 {
                        let pct = (u.nuke_charge * 100.0).clamp(0.0, 99.0) as i32;
                        entries.push(format!(
                            "{}{} Loading: {}% ({}/3 ready)",
                            prefix, label, pct, u.nuke_stock
                        ));
                    }
                }
            }
            if !entries.is_empty() {
                entries.truncate(6);
                tracker_show = true;
                tracker_str = format!("STRATEGIC TRACKER\n{}", entries.join("\n"));
            }
        }
        if let Ok(mut t_node) = row_nodes.p3().get_single_mut() {
            t_node.display = if tracker_show { Display::Flex } else { Display::None };
        }
        if tracker_show {
            if let Ok(mut t_text) = texts.p3().get_single_mut() {
                **t_text = tracker_str;
            }
        }
    }

    let hide_all = lobby.in_lobby || runner.spectator || runner.is_replay_mode();

    // 1. Sync ACU Commander Enhancement strip when the player's ACU is selected!
    let selected_acu = if hide_all {
        None
    } else {
        runner
            .snapshot
            .iter()
            .find(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Acu)
    };
    if let Ok(mut row) = row_nodes.p0().get_single_mut() {
        row.display = if selected_acu.is_some() {
            Display::Flex
        } else {
            Display::None
        };
    }
    if let Some(acu) = selected_acu {
        for (btn, mut border) in acu_btn_q.iter_mut() {
            let installed = (acu.acu_upgrades & btn.0.bit()) != 0;
            let in_progress = acu.acu_upgrading == Some(btn.0);
            let prereq_met = btn
                .0
                .prerequisite()
                .map_or(true, |req| (acu.acu_upgrades & req.bit()) != 0);
            *border = if installed {
                BorderColor(Color::srgb(0.24, 0.96, 0.54))
            } else if in_progress {
                BorderColor(Color::srgb(1.0, 0.85, 0.20))
            } else if !prereq_met {
                BorderColor(Color::srgba(0.42, 0.42, 0.48, 0.55))
            } else {
                BorderColor(Color::srgba(0.96, 0.76, 0.24, 0.80))
            };
        }
        for (lbl, mut text) in texts.p0().iter_mut() {
            let installed = (acu.acu_upgrades & lbl.0.bit()) != 0;
            let in_progress = acu.acu_upgrading == Some(lbl.0);
            let prereq_met = lbl
                .0
                .prerequisite()
                .map_or(true, |req| (acu.acu_upgrades & req.bit()) != 0);
            let short = match lbl.0 {
                AcuUpgrade::HeavyGun => "Gun",
                AcuUpgrade::PersonalShield => "Shield",
                AcuUpgrade::T2Engineering => "T2 Suite",
                AcuUpgrade::T3Engineering => "T3 Suite",
                AcuUpgrade::TacticalMissile => "TML Pod",
            };
            if installed {
                **text = format!("{}: OK", short);
            } else if in_progress {
                **text = format!("{}: {}%", short, (acu.upgrade_progress * 100.0) as i32);
            } else if !prereq_met {
                **text = format!("{} (Req T2)", short);
            } else {
                **text = lbl.0.button_label().into();
            }
        }
    }

    // 1b. Sync SACU Specialization Preset strip when one or more T3 SACUs are selected!
    let selected_sacu = if hide_all || selected_acu.is_some() {
        None
    } else {
        runner
            .snapshot
            .iter()
            .find(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Sacu)
    };
    if let Ok(mut row) = row_nodes.p1().get_single_mut() {
        row.display = if selected_sacu.is_some() {
            Display::Flex
        } else {
            Display::None
        };
    }
    if let Some(sacu) = selected_sacu {
        let any_installed = SacuPreset::ALL
            .into_iter()
            .any(|p| (sacu.acu_upgrades & p.bit()) != 0);
        for (btn, mut border) in sacu_btn_q.iter_mut() {
            let installed = (sacu.acu_upgrades & btn.0.bit()) != 0;
            let in_progress = sacu.sacu_upgrading == Some(btn.0);
            *border = if installed {
                BorderColor(Color::srgb(0.24, 0.96, 0.54))
            } else if in_progress {
                BorderColor(Color::srgb(1.0, 0.85, 0.20))
            } else if any_installed {
                BorderColor(Color::srgba(0.36, 0.42, 0.48, 0.45))
            } else {
                BorderColor(Color::srgba(0.36, 0.88, 1.0, 0.85))
            };
        }
        for (lbl, mut text) in texts.p1().iter_mut() {
            let installed = (sacu.acu_upgrades & lbl.0.bit()) != 0;
            let in_progress = sacu.sacu_upgrading == Some(lbl.0);
            if installed {
                **text = format!("{}: ACTIVE", lbl.0.short_label());
            } else if in_progress {
                **text = format!(
                    "{}: {}%",
                    lbl.0.short_label(),
                    (sacu.upgrade_progress * 100.0) as i32
                );
            } else {
                **text = lbl.0.button_label().into();
            }
        }
    }

    // 2. Sync live Hover Blueprint Tooltip / Selected Unit Inspector Card!
    let mut set_card = |show: bool, body: Option<String>| {
        if let Ok(mut card_node) = row_nodes.p2().get_single_mut() {
            card_node.display = if show { Display::Flex } else { Display::None };
        }
        if let Some(s) = body {
            if let Ok(mut card_text) = texts.p2().get_single_mut() {
                **card_text = s;
            }
        }
    };
    if hide_all {
        set_card(false, None);
        return;
    }

    // Priority A: Hovered ACU Upgrade or SACU Preset button tooltip!
    if let Some(up) = build_state.hovered_acu_upgrade {
        set_card(
            true,
            Some(format!(
                "ACU ENHANCEMENT — {}\nCost: {} M  |  {} E  |  {} BT\n{}",
                up.name(),
                up.mass_cost(),
                up.energy_cost(),
                up.build_time(),
                up.description()
            )),
        );
        return;
    }
    if let Some(preset) = build_state.hovered_sacu_preset {
        let bp_mult = if runner.world.mods.build_power_2x { 2.0 } else { 1.0 };
        let eta = fmt_eta(preset.build_time() as f32 / (40.0 * bp_mult));
        set_card(
            true,
            Some(format!(
                "SACU PRESET — {}\nCost: {} M  |  {} E  |  ETA: {}\n{}",
                preset.name(),
                preset.mass_cost(),
                preset.energy_cost(),
                eta,
                preset.description()
            )),
        );
        return;
    }

    // Priority B: Hovered Build / Template / Factory Command Button blueprint tooltip!
    let builders = selected_builders(&runner, &sel);
    let factories = selected_factories(&runner, &sel);
    let bp_mult = if runner.world.mods.build_power_2x { 2.0 } else { 1.0 };
    let total_builder_bp: f32 = builders
        .iter()
        .filter_map(|bid| runner.world.find_index(*bid))
        .map(|idx| runner.world.unit_build_power(idx).to_f32())
        .sum();
    if let Some(slot) = build_state.hovered_slot {
        let pf = runner.world.team_faction(0);
        if !builders.is_empty() {
            let mt = builder_max_tier(&runner, &sel);
            let tab = build_state.active_tab.clamp_to_max(mt, true);
            if tab == BuildTierTab::Templates {
                let tmpls = available_templates(mt);
                if let Some(&t) = tmpls.get(slot) {
                    let total_bt: i32 = t
                        .layout()
                        .iter()
                        .map(|(k, _, _)| k.blueprint_for(pf).build_time)
                        .sum();
                    let eta_note = if total_builder_bp > 0.1 {
                        format!("  |  ETA: {}", fmt_eta(total_bt as f32 / total_builder_bp))
                    } else {
                        String::new()
                    };
                    set_card(
                        true,
                        Some(format!(
                            "BASE TEMPLATE — {}\nTotal Cost: {} M  |  {} Structures{}\n{}",
                            t.name(),
                            t.total_mass_cost(pf),
                            t.layout().len(),
                            eta_note,
                            t.description()
                        )),
                    );
                    return;
                }
            }
        }
        let mut active_bp: Option<f32> = None;
        let hovered_kind: Option<UnitKind> = if !builders.is_empty() {
            active_bp = Some(total_builder_bp);
            let mt = builder_max_tier(&runner, &sel);
            let tab = build_state.active_tab.clamp_to_max(mt, true);
            builder_tab_items(tab, pf).get(slot).copied()
        } else if !factories.is_empty() {
            let first_kind = runner
                .snapshot
                .iter()
                .find(|u| u.id == factories[0])
                .map(|u| u.kind)
                .unwrap_or(UnitKind::LandFactory);
            active_bp = Some(first_kind.blueprint().build_power.to_f32() * bp_mult);
            let mt = factory_max_tier(first_kind);
            let tab = build_state.active_tab.clamp_to_max(mt, false);
            let roster = factory_tab_items(first_kind, tab);
            if slot < roster.len() {
                Some(roster[slot])
            } else if slot == roster.len() + 2 {
                first_kind.upgrade_target()
            } else {
                None
            }
        } else {
            let upgradeable = selected_upgradeable(&runner, &sel);
            if slot == 0 && !upgradeable.is_empty() {
                let first_u = runner.snapshot.iter().find(|u| u.id == upgradeable[0]);
                active_bp = first_u.map(|u| {
                    u.kind.blueprint().build_power.to_f32().max(10.0) * bp_mult
                });
                first_u.and_then(|u| u.kind.upgrade_target())
            } else {
                None
            }
        };
        if let Some(kind) = hovered_kind {
            set_card(true, Some(format_blueprint_tooltip(kind, pf, active_bp)));
            return;
        }
    }

    // Priority C: Live Selected Unit / Structure Inspector Card!
    if let Some(lead) = runner
        .snapshot
        .iter()
        .find(|u| u.team == 0 && sel.selected.contains(&u.id))
    {
        let bp = lead.kind.blueprint_for(lead.faction);
        let mut lines = Vec::with_capacity(6);
        let vet_tag = if lead.vet_level > 0 {
            format!("  ★{} ({} kills)", lead.vet_level, lead.kills)
        } else if lead.kills > 0 {
            format!("  ({} kills)", lead.kills)
        } else {
            String::new()
        };
        let stealth_tag = if lead.radar_stealthed {
            "  [STEALTH]"
        } else {
            ""
        };
        lines.push(format!(
            "{}  [{} T{}]{}{}",
            bp.name,
            lead.faction.short_tag(),
            lead.kind.tech_level(),
            vet_tag,
            stealth_tag
        ));
        let mut vitals = format!("HP: {:.0} / {:.0}", lead.hp, lead.max_hp);
        if lead.shield_max_hp > 0.0 {
            vitals.push_str(&format!(
                "  |  Shield: {:.0}/{:.0}{}",
                lead.shield_hp,
                lead.shield_max_hp,
                if lead.shield_active { "" } else { " (OFF)" }
            ));
        }
        lines.push(vitals);
        if let Some(mut wpn) = bp.weapon {
            if lead.kind == UnitKind::Acu && (lead.acu_upgrades & AcuUpgrade::HeavyGun.bit()) != 0 {
                wpn.range = sim_core::Fx::from_int(215);
                wpn.damage = sim_core::Fx::from_int(155);
                wpn.reload_ticks = 8;
            } else if lead.kind == UnitKind::Sacu
                && (lead.acu_upgrades & SacuPreset::CombatShield.bit()) != 0
            {
                wpn.range = sim_core::Fx::from_int(210);
                wpn.damage = (wpn.damage * sim_core::Fx::from_ratio(165, 100))
                    .max(sim_core::Fx::from_int(180));
            }
            let dps =
                wpn.damage.to_f32() * (sim_core::SIM_HZ as f32 / wpn.reload_ticks.max(1) as f32);
            lines.push(format!(
                "Firepower: {:.0} DPS  |  Range: {:.0}m",
                dps,
                wpn.range.to_f32()
            ));
        } else if let Some((tmd_r, _)) = lead.kind.tmd_spec() {
            lines.push(format!(
                "TMD Anti-Missile Laser  |  Range: {:.0}m",
                tmd_r.to_f32()
            ));
        }
        if lead.kind == UnitKind::Acu {
            let mut ups: Vec<&str> = Vec::new();
            if (lead.acu_upgrades & AcuUpgrade::HeavyGun.bit()) != 0 {
                ups.push("Heavy Gun");
            }
            if (lead.acu_upgrades & AcuUpgrade::PersonalShield.bit()) != 0 {
                ups.push("Personal Shield");
            }
            if (lead.acu_upgrades & AcuUpgrade::T3Engineering.bit()) != 0 {
                ups.push("T3 Eng (42 BP)");
            } else if (lead.acu_upgrades & AcuUpgrade::T2Engineering.bit()) != 0 {
                ups.push("T2 Eng (22 BP)");
            }
            if (lead.acu_upgrades & AcuUpgrade::TacticalMissile.bit()) != 0 {
                ups.push("TML Pod (620m)");
            }
            if !ups.is_empty() {
                lines.push(format!("Upgrades: {}", ups.join(", ")));
            }
        } else if lead.kind == UnitKind::Sacu {
            if let Some(p) = SacuPreset::ALL
                .into_iter()
                .find(|&p| (lead.acu_upgrades & p.bit()) != 0)
            {
                lines.push(format!("SACU Preset: {}", p.name()));
            } else if let Some(p) = lead.sacu_upgrading {
                lines.push(format!(
                    "Installing {}: {}%",
                    p.short_label(),
                    (lead.upgrade_progress * 100.0) as i32
                ));
            }
        }
        if bp.is_structure && lead.build_progress >= 0.999 {
            let (m_out, e_out, e_disc) = runner.world.structure_adjacency_bonus(lead.id);
            let mut adj_parts = Vec::new();
            if m_out > 0 {
                adj_parts.push(format!("+{}% Mass Output", m_out));
            }
            if e_out > 0 {
                adj_parts.push(format!("+{}% Energy Output", e_out));
            }
            if e_disc > 0 {
                adj_parts.push(format!("-{}% Energy Drain", e_disc));
            }
            if !adj_parts.is_empty() {
                lines.push(format!("Adjacency Bonus: {}", adj_parts.join("  |  ")));
            }
        }
        lines.push(lead.kind.role_summary_for(lead.faction).to_string());
        set_card(true, Some(lines.join("\n")));
    } else {
        set_card(false, None);
    }
}
