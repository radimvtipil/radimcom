use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::pause_menu::position_camera_for_runner;
use crate::render::{SimRunner, QUICKSAVE_PATH, REPLAY_PATH};
use crate::selection::SelectionState;
use crate::weather::{LightingPreset, PrimarySunLight, WeatherState};
use bevy::app::AppExit;
use bevy::core_pipeline::bloom::Bloom;
use bevy::pbr::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, ScreenSpaceAmbientOcclusion,
    ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, WindowMode};
use sim_core::{
    AiDifficulty, AiPersonality, BiomeTheme, Faction, GameMode, GameMods, MapPreset, ReplayLog,
    ResourceMod, DEFAULT_MAP_SIZE_M, MAX_PLAYERS, SIM_HZ,
};
use std::time::{Duration, Instant};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum GraphicsQuality {
    Ultra,
    #[default]
    High,
    Performance,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FpsCap {
    #[default]
    Fps60,
    Fps120,
    Fps144,
    /// Pure hardware FIFO VSync with software pacer off — automatically matches monitor refresh (60 / 120 / 144 Hz).
    MonitorVsync,
}

impl FpsCap {
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "60" => Some(Self::Fps60),
            "120" => Some(Self::Fps120),
            "144" => Some(Self::Fps144),
            "vsync" | "monitor" | "auto" => Some(Self::MonitorVsync),
            _ => None,
        }
    }

    pub fn target_duration(self) -> Option<Duration> {
        match self {
            // Leave tiny sub-ms headroom so hardware FIFO VSync never misses a vblank on matching panels!
            Self::Fps60 => Some(Duration::from_micros(16_550)),
            Self::Fps120 => Some(Duration::from_micros(8_240)),
            Self::Fps144 => Some(Duration::from_micros(6_860)),
            Self::MonitorVsync => None,
        }
    }
}

/// Software frame pacer pairing with `PresentMode::Fifo` VSync.
///
/// - When set to `Fps60` / `Fps120` / `Fps144`, caps framerate cleanly even on higher-Hz displays.
/// - When set to `MonitorVsync`, steps aside completely so hardware `PresentMode::Fifo` locks to
///   your display's native refresh rate (e.g. 60 Hz on laptop, 144 Hz on a 4K 144 Hz desktop!).
#[derive(Resource)]
pub struct FramePacer {
    pub cap: FpsCap,
    pub uncapped_cli: bool,
    next_deadline: Instant,
}

impl FramePacer {
    pub fn new(cap: FpsCap, uncapped_cli: bool) -> Self {
        let initial = cap.target_duration().unwrap_or(Duration::ZERO);
        Self {
            cap,
            uncapped_cli,
            next_deadline: Instant::now() + initial,
        }
    }

    pub fn set_cap(&mut self, cap: FpsCap) {
        self.cap = cap;
        self.uncapped_cli = false;
        let dur = cap.target_duration().unwrap_or(Duration::ZERO);
        self.next_deadline = Instant::now() + dur;
    }
}

pub fn pace_frame_rate(mut pacer: ResMut<FramePacer>) {
    if pacer.uncapped_cli {
        return;
    }
    let Some(target) = pacer.cap.target_duration() else {
        return;
    };
    let deadline = pacer.next_deadline;
    let now = Instant::now();
    if now < deadline {
        let remaining = deadline - now;
        let spin_margin = Duration::from_micros(1_200);
        if remaining > spin_margin {
            std::thread::sleep(remaining - spin_margin);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
        pacer.next_deadline = deadline + target;
    } else {
        pacer.next_deadline = now + target;
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AiFactionMode {
    #[default]
    Mixed,
    AllUef,
    AllCybran,
    AllAeon,
    AllSeraphim,
}

impl AiFactionMode {
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "mixed" | "mix" => Some(Self::Mixed),
            "uef" => Some(Self::AllUef),
            "cybran" | "cyb" => Some(Self::AllCybran),
            "aeon" | "illuminate" => Some(Self::AllAeon),
            "seraphim" | "sera" => Some(Self::AllSeraphim),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum AiPersonalityMode {
    #[default]
    Mixed,
    Balanced,
    Rush,
    Turtle,
    AirSupremacy,
    ExpRush,
}

impl AiPersonalityMode {
    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "mixed" | "mix" => Some(Self::Mixed),
            "balanced" | "bal" => Some(Self::Balanced),
            "rush" | "aggro" => Some(Self::Rush),
            "turtle" | "siege" => Some(Self::Turtle),
            "air" | "airsupremacy" => Some(Self::AirSupremacy),
            "exp" | "exprush" | "tech" => Some(Self::ExpRush),
            _ => None,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    Saves,
    Replays,
}

impl ArchiveKind {
    pub fn dir(self) -> &'static str {
        match self {
            Self::Saves => "saves",
            Self::Replays => "replays",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Saves => "SAVED SKIRMISHES (saves/)",
            Self::Replays => "MATCH REPLAY ARCHIVE (replays/)",
        }
    }
}

#[derive(Resource)]
pub struct LobbyState {
    pub in_lobby: bool,
    pub map_preset: MapPreset,
    pub map_seed: u64,
    pub biome: BiomeTheme,
    pub mode: GameMode,
    pub player_faction: Faction,
    pub ai_faction_mode: AiFactionMode,
    pub spectator: bool,
    pub unit_cap: usize,
    pub mods: GameMods,
    pub ai_difficulty: Option<AiDifficulty>,
    pub ai_personality_mode: AiPersonalityMode,
    pub weather_preset: LightingPreset,
    pub fog_enabled: bool,
    pub graphics_quality: GraphicsQuality,
    pub applied_quality: GraphicsQuality,
    pub fps_cap: FpsCap,
    pub ui_scale: f32,
    pub orbit_angle: f32,
    pub status_msg: Option<String>,
    pub browser_open: Option<ArchiveKind>,
}

const PRESET_PATH: &str = "radimcom_preset.ini";

impl LobbyState {
    pub fn save_preset_file(&self) -> Result<String, String> {
        let ai_str = match self.ai_difficulty {
            Some(AiDifficulty::Easy) => "easy",
            Some(AiDifficulty::Normal) => "normal",
            Some(AiDifficulty::Hard) => "hard",
            None => "none",
        };
        let map_str = match self.map_preset {
            MapPreset::QuadIsland => "quad",
            MapPreset::NavalStraits => "straits",
            MapPreset::HighlandGap => "gap",
            MapPreset::TwinArchipelago => "archipelago",
            MapPreset::CraterRing => "crater",
            MapPreset::ProcContinents => "proc_continents",
            MapPreset::ProcArchipelago => "proc_islands",
            MapPreset::ProcCanyons => "proc_canyons",
            MapPreset::ProcCrater => "proc_crater",
        };
        let biome_str = match self.biome {
            BiomeTheme::Temperate => "temperate",
            BiomeTheme::Volcanic => "volcanic",
            BiomeTheme::Tundra => "tundra",
            BiomeTheme::Desert => "desert",
        };
        let mode_str = match self.mode {
            GameMode::Skirmish1v1 => "1v1",
            GameMode::Skirmish2v2 => "2v2",
            GameMode::FreeForAll4P => "ffa4",
            GameMode::Skirmish4v4 => "4v4",
            GameMode::FreeForAll8P => "ffa8",
            GameMode::Survival => "survival",
            GameMode::BattleShowcase => "battle",
        };
        let fac_str = match self.player_faction {
            Faction::Uef => "uef",
            Faction::Cybran => "cybran",
            Faction::Aeon => "aeon",
            Faction::Seraphim => "seraphim",
        };
        let content = format!(
            "map={}\nseed={}\nbiome={}\nmode={}\nfaction={}\nai={}\nunit_cap={}\nres={}\nnbt={}\nbp2x={}\nweather={}\nfog={}\nquality={}\nfps={}\nui_scale={:.2}\n",
            map_str,
            self.map_seed,
            biome_str,
            mode_str,
            fac_str,
            ai_str,
            self.unit_cap,
            self.mods.resource_mult.income_mult(),
            self.mods.nothing_but_time,
            self.mods.build_power_2x,
            self.weather_preset.label(),
            self.fog_enabled,
            match self.graphics_quality {
                GraphicsQuality::Performance => "perf",
                GraphicsQuality::High => "high",
                GraphicsQuality::Ultra => "ultra",
            },
            match self.fps_cap {
                FpsCap::Fps60 => "60",
                FpsCap::Fps120 => "120",
                FpsCap::Fps144 => "144",
                FpsCap::MonitorVsync => "vsync",
            },
            self.ui_scale,
        );
        std::fs::write(PRESET_PATH, content).map_err(|e| e.to_string())?;
        Ok(format!("Preset saved to {}.", PRESET_PATH))
    }

    pub fn load_preset_file(&mut self) -> Result<String, String> {
        let raw = std::fs::read_to_string(PRESET_PATH).map_err(|e| e.to_string())?;
        for line in raw.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "map" => {
                    if let Some(m) = MapPreset::from_str_opt(v) {
                        self.map_preset = m;
                    }
                }
                "seed" => {
                    if let Ok(s) = v.parse::<u64>() {
                        self.map_seed = s;
                    }
                }
                "biome" => {
                    if let Some(b) = BiomeTheme::from_str_opt(v) {
                        self.biome = b;
                    }
                }
                "mode" => {
                    self.mode = match v {
                        "1v1" => GameMode::Skirmish1v1,
                        "2v2" => GameMode::Skirmish2v2,
                        "ffa4" => GameMode::FreeForAll4P,
                        "4v4" => GameMode::Skirmish4v4,
                        "ffa8" => GameMode::FreeForAll8P,
                        "survival" => GameMode::Survival,
                        "battle" => GameMode::BattleShowcase,
                        _ => self.mode,
                    };
                }
                "faction" => {
                    if let Some(f) = Faction::from_str_opt(v) {
                        self.player_faction = f;
                    }
                }
                "ai" => {
                    self.ai_difficulty = if v == "none" {
                        None
                    } else {
                        AiDifficulty::from_str_opt(v)
                    };
                }
                "unit_cap" => {
                    if let Ok(c) = v.parse::<usize>() {
                        if matches!(c, 250 | 500 | 1000 | 2000) {
                            self.unit_cap = c;
                        }
                    }
                }
                "res" => {
                    if let Some(r) = ResourceMod::from_str_opt(v) {
                        self.mods.resource_mult = r;
                    }
                }
                "nbt" => self.mods.nothing_but_time = v == "true",
                "bp2x" => self.mods.build_power_2x = v == "true",
                "fog" => self.fog_enabled = v == "true",
                "weather" => {
                    let vl = v.to_ascii_lowercase();
                    if vl.contains("night") {
                        self.weather_preset = LightingPreset::Midnight;
                    } else if vl.contains("storm") || vl.contains("dusk") {
                        self.weather_preset = LightingPreset::StormyDusk;
                    } else if vl.contains("sunset") || vl.contains("gold") {
                        self.weather_preset = LightingPreset::GoldenHour;
                    } else {
                        self.weather_preset = LightingPreset::Noon;
                    }
                }
                "quality" => {
                    self.graphics_quality = match v {
                        "perf" => GraphicsQuality::Performance,
                        "ultra" => GraphicsQuality::Ultra,
                        _ => GraphicsQuality::High,
                    };
                }
                "fps" => {
                    if let Some(f) = FpsCap::from_str_opt(v) {
                        self.fps_cap = f;
                    }
                }
                "ui_scale" => {
                    if let Ok(s) = v.parse::<f32>() {
                        self.ui_scale = s.clamp(0.85, 2.0);
                    }
                }
                _ => {}
            }
        }
        Ok(format!("Preset loaded from {}.", PRESET_PATH))
    }
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        start_in_lobby: bool,
        map_preset: MapPreset,
        map_seed: u64,
        biome: BiomeTheme,
        mode: GameMode,
        player_faction: Faction,
        ai_faction_mode: AiFactionMode,
        ai_difficulty: Option<AiDifficulty>,
        ai_personality_mode: AiPersonalityMode,
        spectator: bool,
        unit_cap: usize,
        mods: GameMods,
        graphics_quality: GraphicsQuality,
        fps_cap: FpsCap,
    ) -> Self {
        Self {
            in_lobby: start_in_lobby,
            map_preset,
            map_seed,
            biome,
            mode,
            player_faction,
            ai_faction_mode,
            spectator,
            unit_cap,
            mods,
            ai_difficulty,
            ai_personality_mode,
            weather_preset: LightingPreset::Noon,
            fog_enabled: mode != GameMode::BattleShowcase && !spectator,
            graphics_quality,
            // Start marked as High (matching `spawn_camera` defaults) so `--perf` applies on frame 1!
            applied_quality: GraphicsQuality::High,
            fps_cap,
            ui_scale: 1.0,
            orbit_angle: 0.45,
            status_msg: None,
            browser_open: None,
        }
    }

    pub fn resolve_personalities(&self) -> [AiPersonality; MAX_PLAYERS] {
        let mut arr = [AiPersonality::Balanced; MAX_PLAYERS];
        const MIX_ROT: [AiPersonality; 5] = [
            AiPersonality::Balanced,
            AiPersonality::Rush,
            AiPersonality::Turtle,
            AiPersonality::AirSupremacy,
            AiPersonality::ExpRush,
        ];
        for slot in 0..MAX_PLAYERS {
            arr[slot] = match self.ai_personality_mode {
                AiPersonalityMode::Mixed => MIX_ROT[slot % MIX_ROT.len()],
                AiPersonalityMode::Balanced => AiPersonality::Balanced,
                AiPersonalityMode::Rush => AiPersonality::Rush,
                AiPersonalityMode::Turtle => AiPersonality::Turtle,
                AiPersonalityMode::AirSupremacy => AiPersonality::AirSupremacy,
                AiPersonalityMode::ExpRush => AiPersonality::ExpRush,
            };
        }
        arr
    }

    pub fn resolve_factions(&self) -> [Faction; MAX_PLAYERS] {
        let mut arr = [Faction::Uef; MAX_PLAYERS];
        arr[0] = self.player_faction;
        let base_idx = self.player_faction as usize;
        for slot in 1..MAX_PLAYERS {
            arr[slot] = match self.ai_faction_mode {
                AiFactionMode::AllUef => Faction::Uef,
                AiFactionMode::AllCybran => Faction::Cybran,
                AiFactionMode::AllAeon => Faction::Aeon,
                AiFactionMode::AllSeraphim => Faction::Seraphim,
                AiFactionMode::Mixed => {
                    // Rotate cleanly through all 4 Forged Alliance factions (UEF -> Cybran -> Aeon -> Seraphim)!
                    Faction::ALL[(base_idx + slot) % Faction::ALL.len()]
                }
            };
        }
        arr
    }
}

#[derive(Component)]
pub struct LobbyRoot;

#[derive(Component)]
pub struct LobbyRosterText;

#[derive(Component)]
pub struct LobbyMapSubtitle;

#[derive(Component, Copy, Clone)]
pub enum LobbyButtonAction {
    SetMap(MapPreset),
    RollMapSeed,
    SetBiome(BiomeTheme),
    SetMode(GameMode),
    SetPlayerFaction(Faction),
    SetAiFactionMode(AiFactionMode),
    SetSpectator(bool),
    SetUnitCap(usize),
    SetResourceMod(ResourceMod),
    ToggleNothingButTime,
    ToggleBuildPower2x,
    SetAi(Option<AiDifficulty>),
    SetAiPersonality(AiPersonalityMode),
    SetWeather(LightingPreset),
    SetFog(bool),
    SetFullscreen(bool),
    SetQuality(GraphicsQuality),
    SetFpsCap(FpsCap),
    SetUiScale(u8),
    SavePreset,
    LoadPreset,
    OpenBrowser(ArchiveKind),
    LoadQuickSave,
    LaunchMatch,
    ExitGame,
}

pub fn setup_lobby_ui(mut commands: Commands, lobby: Res<LobbyState>) {
    let initial_vis = if lobby.in_lobby {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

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
            BackgroundColor(Color::srgba(0.02, 0.04, 0.07, 0.52)),
            ZIndex(60),
            initial_vis,
            LobbyRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(1120.0),
                    max_width: Val::Percent(96.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(7.0),
                    padding: UiRect::axes(Val::Px(22.0), Val::Px(13.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.06, 0.11, 0.92)),
                BorderColor(Color::srgba(0.28, 0.82, 1.0, 0.82)),
            ))
            .with_children(|card| {
                // Header
                card.spawn((
                    Text::new("RADIM COMMANDER - SKIRMISH LOBBY"),
                    TextFont {
                        font_size: 20.0,
                        ..default()
                    },
                    TextColor(Color::srgb(0.45, 0.92, 1.0)),
                ));
                card.spawn((
                    Text::new(format!(
                        "Map: {} - {}  |  All 4 Factions (UEF / Cybran / Aeon / Seraphim)",
                        lobby.map_preset.label(),
                        lobby.map_preset.subtitle()
                    )),
                    TextFont {
                        font_size: 12.5,
                        ..default()
                    },
                    TextColor(Color::srgb(0.72, 0.84, 0.94)),
                    LobbyMapSubtitle,
                ));

                // Row 0: Battlefield Map Picker + Biome Theme (live 3D backdrop preview!)
                spawn_section_label(
                    card,
                    "BATTLEFIELD MAP, PROCEDURAL SEED & BIOME THEME (LIVE 3D PREVIEW)",
                );
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(6.0),
                    row_gap: Val::Px(5.0),
                    ..default()
                })
                .with_children(|row| {
                    for preset in MapPreset::ALL {
                        spawn_option_btn(row, preset.label(), LobbyButtonAction::SetMap(preset));
                    }
                    row.spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                            border: UiRect::all(Val::Px(1.6)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.09, 0.36, 0.30, 0.95)),
                        BorderColor(Color::srgba(0.36, 0.94, 0.72, 0.92)),
                        LobbyButtonAction::RollMapSeed,
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new("NEW SEED"),
                            TextFont {
                                font_size: 12.5,
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
                    for biome in BiomeTheme::ALL {
                        spawn_option_btn(
                            row,
                            biome.label(),
                            LobbyButtonAction::SetBiome(biome),
                        );
                    }
                });

                // Row 1: Match Mode & Unit Cap
                spawn_section_label(card, "MATCH MODE & UNIT CAP (PER PLAYER)");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    for (mode, label) in [
                        (GameMode::Skirmish1v1, "1v1 Duel"),
                        (GameMode::Skirmish2v2, "2v2 Team"),
                        (GameMode::FreeForAll4P, "4P FFA"),
                        (GameMode::Skirmish4v4, "4v4 (8P)"),
                        (GameMode::FreeForAll8P, "8P FFA"),
                        (GameMode::Survival, "Survival (12W)"),
                        (GameMode::BattleShowcase, "400 Battle"),
                    ] {
                        spawn_option_btn(row, label, LobbyButtonAction::SetMode(mode));
                    }
                    for (cap, label) in [
                        (250usize, "Cap: 250"),
                        (500, "Cap: 500"),
                        (1000, "Cap: 1000"),
                        (2000, "Cap: 2000"),
                    ] {
                        spawn_option_btn(row, label, LobbyButtonAction::SetUnitCap(cap));
                    }
                });

                // Row 2: Factions (Player & AI)
                spawn_section_label(card, "FACTIONS (UEF / CYBRAN / AEON / SERAPHIM - FORGED ALLIANCE T1-T4)");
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
                        "You: UEF",
                        LobbyButtonAction::SetPlayerFaction(Faction::Uef),
                    );
                    spawn_option_btn(
                        row,
                        "You: Cybran",
                        LobbyButtonAction::SetPlayerFaction(Faction::Cybran),
                    );
                    spawn_option_btn(
                        row,
                        "You: Aeon",
                        LobbyButtonAction::SetPlayerFaction(Faction::Aeon),
                    );
                    spawn_option_btn(
                        row,
                        "You: Seraphim",
                        LobbyButtonAction::SetPlayerFaction(Faction::Seraphim),
                    );
                    spawn_option_btn(
                        row,
                        "AI: Mixed (All 4)",
                        LobbyButtonAction::SetAiFactionMode(AiFactionMode::Mixed),
                    );
                    spawn_option_btn(
                        row,
                        "AI: UEF",
                        LobbyButtonAction::SetAiFactionMode(AiFactionMode::AllUef),
                    );
                    spawn_option_btn(
                        row,
                        "AI: Cybran",
                        LobbyButtonAction::SetAiFactionMode(AiFactionMode::AllCybran),
                    );
                    spawn_option_btn(
                        row,
                        "AI: Aeon",
                        LobbyButtonAction::SetAiFactionMode(AiFactionMode::AllAeon),
                    );
                    spawn_option_btn(
                        row,
                        "AI: Seraphim",
                        LobbyButtonAction::SetAiFactionMode(AiFactionMode::AllSeraphim),
                    );
                });

                // Row 2b: Player Role, AI Difficulty & AI Personality Doctrine
                spawn_section_label(card, "PLAYER ROLE, AI DIFFICULTY & AI DOCTRINE (PERSONALITIES)");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    spawn_option_btn(row, "Play (Blue)", LobbyButtonAction::SetSpectator(false));
                    spawn_option_btn(
                        row,
                        "Spectate (All AI)",
                        LobbyButtonAction::SetSpectator(true),
                    );
                    for (diff, label) in [
                        (Some(AiDifficulty::Easy), "Easy AI"),
                        (Some(AiDifficulty::Normal), "Normal AI"),
                        (Some(AiDifficulty::Hard), "Hard AI"),
                        (None, "Sandbox"),
                    ] {
                        spawn_option_btn(row, label, LobbyButtonAction::SetAi(diff));
                    }
                    for (pm, label) in [
                        (AiPersonalityMode::Mixed, "Doc: Mixed"),
                        (AiPersonalityMode::Balanced, "Balanced"),
                        (AiPersonalityMode::Rush, "Rush"),
                        (AiPersonalityMode::Turtle, "Turtle"),
                        (AiPersonalityMode::AirSupremacy, "Air"),
                        (AiPersonalityMode::ExpRush, "Exp Rush"),
                    ] {
                        spawn_option_btn(row, label, LobbyButtonAction::SetAiPersonality(pm));
                    }
                });

                // Row 3: Weather, Fog of War & Display Mode
                spawn_section_label(card, "ATMOSPHERE, INTEL & DISPLAY");
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    for (preset, label) in [
                        (LightingPreset::Noon, "Bright Noon"),
                        (LightingPreset::GoldenHour, "Golden Sunset"),
                        (LightingPreset::StormyDusk, "Stormy Dusk"),
                        (LightingPreset::Midnight, "Starry Night"),
                    ] {
                        spawn_option_btn(row, label, LobbyButtonAction::SetWeather(preset));
                    }
                    spawn_option_btn(row, "Fog: ON", LobbyButtonAction::SetFog(true));
                    spawn_option_btn(row, "Fog: OFF", LobbyButtonAction::SetFog(false));
                    spawn_option_btn(row, "Fullscreen", LobbyButtonAction::SetFullscreen(true));
                    spawn_option_btn(row, "Windowed", LobbyButtonAction::SetFullscreen(false));
                });

                // Row 4: Graphics Quality (High vs Performance for iGPUs) & VSync / FPS Cap
                spawn_section_label(card, "GRAPHICS QUALITY & VSYNC / FPS CAP");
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
                        LobbyButtonAction::SetQuality(GraphicsQuality::Ultra),
                    );
                    spawn_option_btn(
                        row,
                        "Quality: High",
                        LobbyButtonAction::SetQuality(GraphicsQuality::High),
                    );
                    spawn_option_btn(
                        row,
                        "Quality: Perf",
                        LobbyButtonAction::SetQuality(GraphicsQuality::Performance),
                    );
                    spawn_option_btn(row, "60 FPS", LobbyButtonAction::SetFpsCap(FpsCap::Fps60));
                    spawn_option_btn(row, "120 FPS", LobbyButtonAction::SetFpsCap(FpsCap::Fps120));
                    spawn_option_btn(row, "144 FPS", LobbyButtonAction::SetFpsCap(FpsCap::Fps144));
                    spawn_option_btn(
                        row,
                        "Monitor VSync",
                        LobbyButtonAction::SetFpsCap(FpsCap::MonitorVsync),
                    );
                    spawn_option_btn(row, "UI 1.0x", LobbyButtonAction::SetUiScale(100));
                    spawn_option_btn(row, "UI 1.25x", LobbyButtonAction::SetUiScale(125));
                    spawn_option_btn(row, "UI 1.5x", LobbyButtonAction::SetUiScale(150));
                    spawn_option_btn(row, "UI 1.75x", LobbyButtonAction::SetUiScale(175));
                });

                // Row 5: Gameplay Mods (2x / 10x Resources, Nothing But Time, 2x Build Power!)
                spawn_section_label(card, "GAME MODS (ECONOMY MULTIPLIERS & BUILD SPEED)");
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
                        "Resources: 1x",
                        LobbyButtonAction::SetResourceMod(ResourceMod::Standard1x),
                    );
                    spawn_option_btn(
                        row,
                        "2x Resources",
                        LobbyButtonAction::SetResourceMod(ResourceMod::Resources2x),
                    );
                    spawn_option_btn(
                        row,
                        "10x Resources",
                        LobbyButtonAction::SetResourceMod(ResourceMod::Resources10x),
                    );
                    spawn_option_btn(
                        row,
                        "Nothing But Time (Free Eco)",
                        LobbyButtonAction::ToggleNothingButTime,
                    );
                    spawn_option_btn(
                        row,
                        "2x Build Power",
                        LobbyButtonAction::ToggleBuildPower2x,
                    );
                });

                // Live 4-Slot Player Roster Box
                card.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.05, 0.09, 0.15, 0.88)),
                    BorderColor(Color::srgba(0.24, 0.55, 0.78, 0.55)),
                ))
                .with_children(|box_node| {
                    box_node.spawn((
                        Text::new(""),
                        TextFont {
                            font_size: 12.5,
                            ..default()
                        },
                        TextColor(Color::srgb(0.88, 0.94, 1.0)),
                        LobbyRosterText,
                    ));
                });

                // Two-tier Lobby Footer: Save/Replay Archive + QuickLoad on Left, Exit/Launch on Right + Hotkey Strip
                card.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(6.0),
                    margin: UiRect::top(Val::Px(4.0)),
                    ..default()
                })
                .with_children(|footer_col| {
                    footer_col
                        .spawn(Node {
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            flex_wrap: FlexWrap::Wrap,
                            row_gap: Val::Px(8.0),
                            ..default()
                        })
                        .with_children(|footer| {
                            footer
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    column_gap: Val::Px(8.0),
                                    ..default()
                                })
                                .with_children(|left_actions| {
                                    left_actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(13.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(1.8)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.11, 0.30, 0.42, 0.94)),
                                            BorderColor(Color::srgba(0.38, 0.78, 0.95, 0.88)),
                                            LobbyButtonAction::OpenBrowser(ArchiveKind::Saves),
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("SAVES"),
                                                TextFont {
                                                    font_size: 13.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                    left_actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(13.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(1.8)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.28, 0.20, 0.46, 0.94)),
                                            BorderColor(Color::srgba(0.72, 0.56, 1.0, 0.88)),
                                            LobbyButtonAction::OpenBrowser(ArchiveKind::Replays),
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("REPLAYS"),
                                                TextFont {
                                                    font_size: 13.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                    left_actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(13.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(1.8)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.11, 0.34, 0.24, 0.94)),
                                            BorderColor(Color::srgba(0.35, 0.88, 0.58, 0.88)),
                                            LobbyButtonAction::LoadQuickSave,
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("QUICKLOAD"),
                                                TextFont {
                                                    font_size: 13.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                    left_actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(11.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(1.8)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.18, 0.24, 0.36, 0.94)),
                                            BorderColor(Color::srgba(0.55, 0.72, 0.96, 0.85)),
                                            LobbyButtonAction::SavePreset,
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("SAVE PRESET"),
                                                TextFont {
                                                    font_size: 12.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                    left_actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(11.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(1.8)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.18, 0.24, 0.36, 0.94)),
                                            BorderColor(Color::srgba(0.55, 0.72, 0.96, 0.85)),
                                            LobbyButtonAction::LoadPreset,
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("LOAD PRESET"),
                                                TextFont {
                                                    font_size: 12.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                });
                            footer
                                .spawn(Node {
                                    flex_direction: FlexDirection::Row,
                                    column_gap: Val::Px(10.0),
                                    ..default()
                                })
                                .with_children(|actions| {
                                    actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(16.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(2.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.46, 0.11, 0.13, 0.94)),
                                            BorderColor(Color::srgba(0.96, 0.34, 0.32, 0.90)),
                                            LobbyButtonAction::ExitGame,
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("EXIT GAME"),
                                                TextFont {
                                                    font_size: 14.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                    actions
                                        .spawn((
                                            Button,
                                            Node {
                                                padding: UiRect::axes(Val::Px(24.0), Val::Px(9.0)),
                                                border: UiRect::all(Val::Px(2.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.10, 0.44, 0.66, 0.96)),
                                            BorderColor(Color::srgba(0.42, 0.94, 1.0, 0.95)),
                                            LobbyButtonAction::LaunchMatch,
                                        ))
                                        .with_children(|btn| {
                                            btn.spawn((
                                                Text::new("LAUNCH SKIRMISH"),
                                                TextFont {
                                                    font_size: 15.5,
                                                    ..default()
                                                },
                                                TextColor(Color::WHITE),
                                            ));
                                        });
                                });
                        });

                    footer_col.spawn((
                        Text::new("[Enter] Launch  |  [Esc] Pause Menu  |  [F9] QuickSave  |  [F5] Save Replay  |  [F10] Lobby  |  [F11] Fullscreen"),
                        TextFont {
                            font_size: 11.5,
                            ..default()
                        },
                        TextColor(Color::srgb(0.60, 0.76, 0.88)),
                    ));
                });
            });
        });
}

fn spawn_section_label(parent: &mut ChildBuilder, text: &str) {
    parent.spawn((
        Text::new(text),
        TextFont {
            font_size: 11.0,
            ..default()
        },
        TextColor(Color::srgb(0.45, 0.78, 0.96)),
    ));
}

fn spawn_option_btn(parent: &mut ChildBuilder, label: &str, action: LobbyButtonAction) {
    parent
        .spawn((
            Button,
            Node {
                padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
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
                    font_size: 12.5,
                    ..default()
                },
                TextColor(Color::srgb(0.90, 0.96, 1.0)),
            ));
        });
}

fn roll_next_seed(prev: u64) -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let mut z = prev
        .wrapping_add(nanos)
        .wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let next = 100_000 + (z % 900_000);
    if next == prev {
        100_000 + ((next + 17) % 900_000)
    } else {
        next
    }
}

/// Handle Skirmish Lobby button clicks, live 3D island backdrop orbit, and `F10` lobby toggle!
pub fn update_lobby_ui(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mut lobby: ResMut<LobbyState>,
    mut pacer: ResMut<FramePacer>,
    mut ui_scale: ResMut<UiScale>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    mut weather: ResMut<WeatherState>,
    mut audio: ResMut<AudioEngine>,
    mut exit_ev: EventWriter<AppExit>,
    mut windows: Query<&mut Window>,
    mut root_q: Query<&mut Visibility, With<LobbyRoot>>,
    mut roster_q: Query<&mut Text, (With<LobbyRosterText>, Without<LobbyMapSubtitle>)>,
    mut map_sub_q: Query<&mut Text, (With<LobbyMapSubtitle>, Without<LobbyRosterText>)>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform)>,
    mut btn_q: Query<
        (
            Ref<Interaction>,
            &LobbyButtonAction,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<Button>,
    >,
) {
    // Allow toggling Borderless Fullscreen <-> Windowed anytime with F11 or Alt+Enter!
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if keys.just_pressed(KeyCode::F11) || (alt && keys.just_pressed(KeyCode::Enter)) {
        if let Ok(mut win) = windows.get_single_mut() {
            win.mode = match win.mode {
                WindowMode::Windowed => WindowMode::BorderlessFullscreen(MonitorSelection::Current),
                _ => WindowMode::Windowed,
            };
        }
    }

    // Allow toggling back to the Skirmish Lobby anytime with F10!
    if keys.just_pressed(KeyCode::F10) {
        lobby.in_lobby = !lobby.in_lobby;
        audio.play_ui(SfxKind::UiClick, 0.35);
    }

    if let Ok(mut vis) = root_q.get_single_mut() {
        *vis = if lobby.in_lobby {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    if !lobby.in_lobby {
        lobby.browser_open = None;
        return;
    }

    // Smoothly orbit the camera over the live 10.24 km Quad Island in the background!
    let dt = time.delta_secs();
    lobby.orbit_angle = (lobby.orbit_angle + dt * 0.055) % std::f32::consts::TAU;
    if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
        let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;
        cam.focus = Vec2::new(half, half);
        cam.focus_y = 40.0;
        cam.distance = 6800.0;
        cam.target_distance = 6800.0;
        cam.yaw = lobby.orbit_angle;
        *tf = cam.compute_transform();
    }

    // While the Save / Replay Archive Browser modal is open, defer input to the modal!
    if lobby.browser_open.is_some() {
        return;
    }

    let mut launch_now = !alt && keys.just_pressed(KeyCode::Enter);
    let is_fullscreen = windows
        .get_single()
        .map(|w| !matches!(w.mode, WindowMode::Windowed))
        .unwrap_or(true);

    for (interaction, action, mut bg, mut border) in btn_q.iter_mut() {
        let is_selected = match *action {
            LobbyButtonAction::SetMap(p) => lobby.map_preset == p,
            LobbyButtonAction::SetBiome(b) => lobby.biome == b,
            LobbyButtonAction::SetMode(m) => lobby.mode == m,
            LobbyButtonAction::SetPlayerFaction(f) => lobby.player_faction == f,
            LobbyButtonAction::SetAiFactionMode(m) => lobby.ai_faction_mode == m,
            LobbyButtonAction::SetSpectator(s) => lobby.spectator == s,
            LobbyButtonAction::SetUnitCap(c) => lobby.unit_cap == c,
            LobbyButtonAction::SetResourceMod(r) => lobby.mods.resource_mult == r,
            LobbyButtonAction::ToggleNothingButTime => lobby.mods.nothing_but_time,
            LobbyButtonAction::ToggleBuildPower2x => lobby.mods.build_power_2x,
            LobbyButtonAction::SetAi(d) => lobby.ai_difficulty == d,
            LobbyButtonAction::SetAiPersonality(pm) => lobby.ai_personality_mode == pm,
            LobbyButtonAction::SetWeather(w) => lobby.weather_preset == w,
            LobbyButtonAction::SetFog(f) => lobby.fog_enabled == f,
            LobbyButtonAction::SetFullscreen(fs) => is_fullscreen == fs,
            LobbyButtonAction::SetQuality(q) => lobby.graphics_quality == q,
            LobbyButtonAction::SetFpsCap(c) => lobby.fps_cap == c && !pacer.uncapped_cli,
            LobbyButtonAction::SetUiScale(pct) => {
                (lobby.ui_scale * 100.0).round() as u8 == pct
            }
            LobbyButtonAction::RollMapSeed
            | LobbyButtonAction::SavePreset
            | LobbyButtonAction::LoadPreset
            | LobbyButtonAction::OpenBrowser(_)
            | LobbyButtonAction::LoadQuickSave
            | LobbyButtonAction::LaunchMatch
            | LobbyButtonAction::ExitGame => false,
        };

        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.38);
            match *action {
                LobbyButtonAction::SetMap(p) => {
                    if lobby.map_preset != p {
                        lobby.map_preset = p;
                        // Instantly morph the live 3D terrain backdrop behind the Lobby!
                        let mut preview = SimRunner::skirmish_on_map_with_config(
                            p,
                            lobby.map_seed,
                            lobby.biome,
                            lobby.mode,
                            lobby.ai_difficulty,
                            lobby.resolve_personalities(),
                            false,
                            lobby.spectator,
                            lobby.unit_cap,
                            lobby.mods,
                            lobby.resolve_factions(),
                        );
                        preview.needs_map_rebuild = true;
                        *runner = preview;
                        sel.selected.clear();
                    }
                }
                LobbyButtonAction::RollMapSeed => {
                    if !lobby.map_preset.is_procedural() {
                        lobby.map_preset = MapPreset::ProcContinents;
                    }
                    lobby.map_seed = roll_next_seed(lobby.map_seed);
                    let mut preview = SimRunner::skirmish_on_map_with_config(
                        lobby.map_preset,
                        lobby.map_seed,
                        lobby.biome,
                        lobby.mode,
                        lobby.ai_difficulty,
                        lobby.resolve_personalities(),
                        false,
                        lobby.spectator,
                        lobby.unit_cap,
                        lobby.mods,
                        lobby.resolve_factions(),
                    );
                    preview.needs_map_rebuild = true;
                    *runner = preview;
                    sel.selected.clear();
                }
                LobbyButtonAction::SetBiome(b) => {
                    if lobby.biome != b {
                        lobby.biome = b;
                        runner.biome = b;
                        runner.replay.biome = b;
                        runner.needs_map_rebuild = true;
                    }
                }
                LobbyButtonAction::SetMode(m) => {
                    lobby.mode = m;
                    lobby.fog_enabled = m != GameMode::BattleShowcase && !lobby.spectator;
                }
                LobbyButtonAction::SetPlayerFaction(f) => lobby.player_faction = f,
                LobbyButtonAction::SetAiFactionMode(m) => lobby.ai_faction_mode = m,
                LobbyButtonAction::SetSpectator(s) => {
                    lobby.spectator = s;
                    if s {
                        lobby.fog_enabled = false;
                        if lobby.ai_difficulty.is_none() {
                            lobby.ai_difficulty = Some(AiDifficulty::Normal);
                        }
                    } else {
                        lobby.fog_enabled = lobby.mode != GameMode::BattleShowcase;
                    }
                }
                LobbyButtonAction::SetUnitCap(c) => lobby.unit_cap = c,
                LobbyButtonAction::SetResourceMod(r) => lobby.mods.resource_mult = r,
                LobbyButtonAction::ToggleNothingButTime => {
                    lobby.mods.nothing_but_time = !lobby.mods.nothing_but_time;
                }
                LobbyButtonAction::ToggleBuildPower2x => {
                    lobby.mods.build_power_2x = !lobby.mods.build_power_2x;
                }
                LobbyButtonAction::SetAi(d) => {
                    lobby.ai_difficulty = d;
                    if d.is_none() {
                        lobby.spectator = false;
                    }
                }
                LobbyButtonAction::SetAiPersonality(pm) => {
                    lobby.ai_personality_mode = pm;
                }
                LobbyButtonAction::SetWeather(w) => {
                    lobby.weather_preset = w;
                    weather.preset = w;
                    weather.dirty = true;
                }
                LobbyButtonAction::SetFog(f) => lobby.fog_enabled = f,
                LobbyButtonAction::SetFullscreen(fs) => {
                    if let Ok(mut win) = windows.get_single_mut() {
                        win.mode = if fs {
                            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
                        } else {
                            WindowMode::Windowed
                        };
                    }
                }
                LobbyButtonAction::SetQuality(q) => {
                    lobby.graphics_quality = q;
                }
                LobbyButtonAction::SetFpsCap(cap) => {
                    lobby.fps_cap = cap;
                    pacer.set_cap(cap);
                    if let Ok(mut win) = windows.get_single_mut() {
                        win.present_mode = PresentMode::Fifo;
                    }
                }
                LobbyButtonAction::SetUiScale(pct) => {
                    let s = pct as f32 / 100.0;
                    lobby.ui_scale = s;
                    ui_scale.0 = s;
                    audio.play_ui(SfxKind::UiToggle, 0.42);
                }
                LobbyButtonAction::SavePreset => match lobby.save_preset_file() {
                    Ok(msg) => {
                        lobby.status_msg = Some(msg);
                        audio.play_ui(SfxKind::UiToggle, 0.45);
                    }
                    Err(e) => {
                        lobby.status_msg = Some(format!("Save preset failed: {}", e));
                    }
                },
                LobbyButtonAction::LoadPreset => match lobby.load_preset_file() {
                    Ok(msg) => {
                        weather.preset = lobby.weather_preset;
                        weather.biome = lobby.biome;
                        weather.dirty = true;
                        pacer.set_cap(lobby.fps_cap);
                        ui_scale.0 = lobby.ui_scale;
                        lobby.status_msg = Some(msg);
                        audio.play_ui(SfxKind::UiToggle, 0.45);
                    }
                    Err(e) => {
                        lobby.status_msg = Some(format!("Load preset failed: {}", e));
                    }
                },
                LobbyButtonAction::OpenBrowser(kind) => {
                    lobby.browser_open = Some(kind);
                    lobby.status_msg = None;
                }
                LobbyButtonAction::LoadQuickSave => {
                    match SimRunner::load_save_from_file(QUICKSAVE_PATH) {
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
                            lobby.status_msg = None;
                            *runner = loaded;
                            sel.selected.clear();
                            weather.preset = lobby.weather_preset;
                            weather.dirty = true;
                            lobby.in_lobby = false;
                            if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                                position_camera_for_runner(&runner, &mut cam, &mut tf);
                            }
                        }
                        Err(e) => {
                            lobby.status_msg = Some(format!(
                                "QuickSave: {} (Press [F9] or [Esc] in-game to save)",
                                e
                            ));
                        }
                    }
                }
                LobbyButtonAction::LaunchMatch => launch_now = true,
                LobbyButtonAction::ExitGame => {
                    exit_ev.send(AppExit::Success);
                }
            }
        }

        if matches!(*action, LobbyButtonAction::LaunchMatch) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.16, 0.58, 0.84, 0.98)),
                _ => BackgroundColor(Color::srgba(0.10, 0.44, 0.66, 0.96)),
            };
        } else if matches!(*action, LobbyButtonAction::RollMapSeed) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.14, 0.50, 0.42, 0.98)),
                _ => BackgroundColor(Color::srgba(0.09, 0.36, 0.30, 0.95)),
            };
            *border = BorderColor(Color::srgba(0.36, 0.94, 0.72, 0.92));
        } else if matches!(*action, LobbyButtonAction::OpenBrowser(ArchiveKind::Saves)) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.16, 0.42, 0.58, 0.98)),
                _ => BackgroundColor(Color::srgba(0.11, 0.30, 0.42, 0.94)),
            };
        } else if matches!(*action, LobbyButtonAction::OpenBrowser(ArchiveKind::Replays)) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.38, 0.28, 0.60, 0.98)),
                _ => BackgroundColor(Color::srgba(0.28, 0.20, 0.46, 0.94)),
            };
        } else if matches!(*action, LobbyButtonAction::LoadQuickSave) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.16, 0.46, 0.32, 0.98)),
                _ => BackgroundColor(Color::srgba(0.11, 0.34, 0.24, 0.94)),
            };
        } else if matches!(*action, LobbyButtonAction::ExitGame) {
            *bg = match *interaction {
                Interaction::Hovered => BackgroundColor(Color::srgba(0.66, 0.16, 0.18, 0.98)),
                _ => BackgroundColor(Color::srgba(0.46, 0.11, 0.13, 0.94)),
            };
        } else if is_selected {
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

    if let Ok(mut sub) = map_sub_q.get_single_mut() {
        if lobby.map_preset.is_procedural() {
            **sub = format!(
                "Map: {} (Seed #{} | {}) - {}",
                lobby.map_preset.label(),
                lobby.map_seed,
                lobby.biome.label(),
                lobby.map_preset.subtitle()
            );
        } else {
            **sub = format!(
                "Map: {} ({}) - {}",
                lobby.map_preset.label(),
                lobby.biome.label(),
                lobby.map_preset.subtitle()
            );
        }
    }

    // Update live roster description including each slot's Faction (`UEF` / `CYB`).
    if let Ok(mut text) = roster_q.get_single_mut() {
        let factions = lobby.resolve_factions();
        let pers = lobby.resolve_personalities();
        let ai_name = match lobby.ai_difficulty {
            Some(AiDifficulty::Easy) => "Easy AI",
            Some(AiDifficulty::Normal) => "Normal AI",
            Some(AiDifficulty::Hard) => "Hard AI",
            None => "Sandbox",
        };
        let slot1_str = if lobby.spectator {
            format!("{} [{} / {}]", ai_name, factions[0].short_tag(), pers[0].label())
        } else {
            format!("YOU [{}]", factions[0].short_tag())
        };
        let spec_note = if lobby.spectator {
            " (SPECTATING)"
        } else {
            ""
        };
        let roster = match lobby.mode {
            GameMode::Skirmish1v1 => format!(
                "SLOT 1 [NW | BLUE]    :  {:<26}-  TEAM 1{}\n\
                 SLOT 2 [SE | RED]     :  {} [{} / {}]  -  TEAM 2\n\
                 SLOT 3 [SW | EMERALD] :  (Empty - Expansion Base)\n\
                 SLOT 4 [NE | GOLD]    :  (Empty - Expansion Base)",
                slot1_str,
                spec_note,
                ai_name,
                factions[1].short_tag(),
                pers[1].label()
            ),
            GameMode::Skirmish2v2 => format!(
                "SLOT 1 [NW | BLUE]    :  {:<26}-  TEAM 1 (Shared Intel){}\n\
                 SLOT 3 [SW | EMERALD] :  {} [{} / {}]  -  TEAM 1 (Allied AI!)\n\
                 SLOT 2 [SE | RED]     :  {} [{} / {}]  -  TEAM 2\n\
                 SLOT 4 [NE | GOLD]    :  {} [{} / {}]  -  TEAM 2",
                slot1_str,
                spec_note,
                ai_name,
                factions[2].short_tag(),
                pers[2].label(),
                ai_name,
                factions[1].short_tag(),
                pers[1].label(),
                ai_name,
                factions[3].short_tag(),
                pers[3].label()
            ),
            GameMode::FreeForAll4P => format!(
                "SLOT 1 [NW | BLUE]    :  {:<26}-  FFA{}\n\
                 SLOT 2 [SE | RED]     :  {} [{} / {}]  -  FFA\n\
                 SLOT 3 [SW | EMERALD] :  {} [{} / {}]  -  FFA\n\
                 SLOT 4 [NE | GOLD]    :  {} [{} / {}]  -  FFA",
                slot1_str,
                spec_note,
                ai_name,
                factions[1].short_tag(),
                pers[1].label(),
                ai_name,
                factions[2].short_tag(),
                pers[2].label(),
                ai_name,
                factions[3].short_tag(),
                pers[3].label()
            ),
            GameMode::Skirmish4v4 => format!(
                "TEAM 1 (WEST | Shared Intel): Blue ({}) + Emerald [{}/{}] + Violet [{}/{}] + Teal [{}/{}]{}\n\
                 TEAM 2 (EAST | Shared Intel): Red [{}/{}] + Gold [{}/{}] + Orange [{}/{}] + Pink [{}/{}] ({})\n\
                 8-Player Massive Team War - Coordinated Multi-Silo AI Nukes & Wreck Cap: 400",
                slot1_str,
                factions[2].short_tag(),
                pers[2].label(),
                factions[4].short_tag(),
                pers[4].label(),
                factions[6].short_tag(),
                pers[6].label(),
                spec_note,
                factions[1].short_tag(),
                pers[1].label(),
                factions[3].short_tag(),
                pers[3].label(),
                factions[5].short_tag(),
                pers[5].label(),
                factions[7].short_tag(),
                pers[7].label(),
                ai_name
            ),
            GameMode::FreeForAll8P => format!(
                "8-WAY FREE-FOR-ALL: Blue ({}) vs Red [{}/{}] vs Emerald [{}/{}] vs Gold [{}/{}] + 4 More{}\n\
                 Every Commander for themselves ({}) - Wreck Cap: 400 (50/player)",
                slot1_str,
                factions[1].short_tag(),
                pers[1].label(),
                factions[2].short_tag(),
                pers[2].label(),
                factions[3].short_tag(),
                pers[3].label(),
                spec_note,
                ai_name
            ),
            GameMode::Survival => format!(
                "SURVIVAL WAVE DEFENSE (12 ESCALATING WAVES - T1 -> T2 -> T3 -> T4 4-FACTION APOCALYPSE)\n\
                 DEFENDER [NW | BLUE]:  {:<24} (60s Prep Timer + 3 Starting Engineers){}\n\
                 INVADERS [3 FLANKS] :  [{} / {} / {}] Multi-Faction Assault | Wave Scale: {} ({})",
                slot1_str,
                spec_note,
                factions[1].short_tag(),
                factions[2].short_tag(),
                factions[3].short_tag(),
                match lobby.ai_difficulty {
                    Some(AiDifficulty::Easy) => "75%",
                    Some(AiDifficulty::Hard) => "135%",
                    _ => "100%",
                },
                ai_name
            ),
            GameMode::BattleShowcase => {
                "SHOWCASE [CENTER ARENA]:  200 Blue [UEF] vs 200 Red [CYBRAN] Combined-Arms Battle!\n\
                 Includes ACUs, Strikers vs Mantis, Air Wings, Naval Task Forces & Crimson Lasers."
                    .to_string()
            }
        };
        let extra_note = if let Some(ref msg) = lobby.status_msg {
            format!("\nSTATUS: {}", msg)
        } else {
            let save_cnt = count_json_files("saves");
            let replay_cnt = count_json_files("replays");
            let qs_ready = if std::path::Path::new(QUICKSAVE_PATH).exists() {
                "Ready"
            } else {
                "None"
            };
            let rp_ready = if std::path::Path::new(REPLAY_PATH).exists() {
                "Ready"
            } else {
                "None"
            };
            format!(
                "\nARCHIVE: {} Saved Games (QuickSave: {})  |  {} Replays (Latest: {})",
                save_cnt, qs_ready, replay_cnt, rp_ready
            )
        };
        **text = format!(
            "{}\nACTIVE MODS: {}{}",
            roster,
            lobby.mods.lobby_summary(),
            extra_note
        );
    }

    if launch_now {
        let prev_map = runner.map_preset;
        let prev_seed = runner.map_seed;
        let prev_biome = runner.biome;
        let factions = lobby.resolve_factions();
        let personalities = lobby.resolve_personalities();
        let mut fresh = match lobby.mode {
            GameMode::BattleShowcase => {
                SimRunner::battle_on_map(lobby.map_preset, lobby.map_seed, lobby.biome, 200)
            }
            mode => SimRunner::skirmish_on_map_with_config(
                lobby.map_preset,
                lobby.map_seed,
                lobby.biome,
                mode,
                lobby.ai_difficulty,
                personalities,
                lobby.fog_enabled,
                lobby.spectator,
                lobby.unit_cap,
                lobby.mods,
                factions,
            ),
        };
        fresh.needs_map_rebuild = prev_map != lobby.map_preset
            || prev_biome != lobby.biome
            || (lobby.map_preset.is_procedural() && prev_seed != lobby.map_seed);
        *runner = fresh;
        sel.selected.clear();
        weather.preset = lobby.weather_preset;
        weather.dirty = true;
        lobby.status_msg = None;
        lobby.in_lobby = false;

        // Snap camera right onto Player 1's NW base (or tactical overview for Spectator / Battle Showcase)!
        if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
            position_camera_for_runner(&runner, &mut cam, &mut tf);
        }
    }
}

/// Apply live Graphics Quality changes (`Ultra` / `High` / `Performance`) to the 3D camera,
/// directional shadow map resolution, shadow cascades, and IBL reflection intensity!
///
/// - `Ultra`: 4096×4096 shadows, 3.6 km 4-cascade range, Ultra SSAO, vivid Bloom, crisp IBL (for RX 6800 4K/144Hz).
/// - `High`: 2048×2048 shadows, 2.4 km 4-cascade range, High SSAO, balanced Bloom.
/// - `Performance`: 2048×2048 shadows, 2 cascades, no SSAO/Bloom (best for integrated GPUs).
pub fn apply_graphics_quality(
    mut commands: Commands,
    mut lobby: ResMut<LobbyState>,
    mut shadow_map: ResMut<bevy::pbr::DirectionalLightShadowMap>,
    cam_q: Query<Entity, With<StrategicCamera>>,
    mut ibl_q: Query<&mut EnvironmentMapLight, With<StrategicCamera>>,
    mut sun_q: Query<&mut CascadeShadowConfig, With<PrimarySunLight>>,
) {
    if lobby.applied_quality == lobby.graphics_quality {
        return;
    }
    let quality = lobby.graphics_quality;
    shadow_map.size = match quality {
        GraphicsQuality::Ultra => 4096,
        GraphicsQuality::High | GraphicsQuality::Performance => 2048,
    };
    if let Ok(mut ibl) = ibl_q.get_single_mut() {
        ibl.intensity = match quality {
            GraphicsQuality::Ultra => 1420.0,
            GraphicsQuality::High => 950.0,
            GraphicsQuality::Performance => 620.0,
        };
    }
    if let Ok(cam_ent) = cam_q.get_single() {
        match quality {
            GraphicsQuality::Ultra => {
                commands.entity(cam_ent).insert((
                    ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Ultra,
                        constant_object_thickness: 1.5,
                    },
                    Bloom {
                        intensity: 0.30,
                        low_frequency_boost: 0.64,
                        low_frequency_boost_curvature: 0.88,
                        high_pass_frequency: 0.86,
                        ..Bloom::NATURAL
                    },
                ));
            }
            GraphicsQuality::High => {
                commands.entity(cam_ent).insert((
                    ScreenSpaceAmbientOcclusion {
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::High,
                        constant_object_thickness: 1.8,
                    },
                    Bloom {
                        intensity: 0.26,
                        low_frequency_boost: 0.58,
                        low_frequency_boost_curvature: 0.85,
                        high_pass_frequency: 0.88,
                        ..Bloom::NATURAL
                    },
                ));
            }
            GraphicsQuality::Performance => {
                commands
                    .entity(cam_ent)
                    .remove::<ScreenSpaceAmbientOcclusion>()
                    .remove::<Bloom>();
            }
        }
    }
    if let Ok(mut cascades) = sun_q.get_single_mut() {
        *cascades = match quality {
            GraphicsQuality::Ultra => CascadeShadowConfigBuilder {
                num_cascades: 4,
                minimum_distance: 2.0,
                first_cascade_far_bound: 300.0,
                maximum_distance: 3600.0,
                ..default()
            }
            .build(),
            GraphicsQuality::High => CascadeShadowConfigBuilder {
                num_cascades: 4,
                minimum_distance: 2.0,
                first_cascade_far_bound: 220.0,
                maximum_distance: 2400.0,
                ..default()
            }
            .build(),
            GraphicsQuality::Performance => CascadeShadowConfigBuilder {
                num_cascades: 2,
                minimum_distance: 2.0,
                first_cascade_far_bound: 180.0,
                maximum_distance: 1100.0,
                ..default()
            }
            .build(),
        };
    }
    lobby.applied_quality = quality;
}

// =================================================================================================
// Save & Replay Archive Browser Modal (opened from Lobby Footer: `SAVES` / `REPLAYS`)
// =================================================================================================

const MAX_ARCHIVE_ROWS: usize = 8;

#[derive(Clone, Debug)]
pub struct ArchiveEntry {
    pub path: String,
    pub filename: String,
    pub summary: String,
}

#[derive(Resource, Default)]
pub struct ArchiveBrowserState {
    pub loaded_kind: Option<ArchiveKind>,
    pub dirty: bool,
    pub entries: Vec<ArchiveEntry>,
    pub feedback: Option<String>,
}

#[derive(Component)]
pub struct ArchiveBrowserRoot;

#[derive(Component)]
pub struct ArchiveHeaderText;

#[derive(Component)]
pub struct ArchiveEmptyText;

#[derive(Component)]
pub struct ArchiveRowNode(pub usize);

#[derive(Component)]
pub struct ArchiveRowLabel(pub usize);

#[derive(Component)]
pub struct ArchiveOpenBtnText;

#[derive(Component, Copy, Clone)]
pub enum ArchiveBrowserAction {
    SwitchTab(ArchiveKind),
    Refresh,
    Close,
    OpenRow(usize),
    DeleteRow(usize),
}

fn count_json_files(dir: &str) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
        .count()
}

fn scan_archive_dir(kind: ArchiveKind) -> Vec<ArchiveEntry> {
    let Ok(rd) = std::fs::read_dir(kind.dir()) else {
        return Vec::new();
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            let mtime = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((mtime, p))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));

    let mut out = Vec::new();
    for (_, path) in files.into_iter().take(MAX_ARCHIVE_ROWS) {
        let filename = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "unknown.json".into());
        let path_str = path.to_string_lossy().into_owned();
        let summary = match std::fs::read_to_string(&path).ok().and_then(|s| ReplayLog::from_json(&s).ok()) {
            Some(log) => {
                let secs = log.final_tick / SIM_HZ as u64;
                let n_players = match log.mode {
                    GameMode::Skirmish1v1 | GameMode::BattleShowcase => 2,
                    GameMode::Skirmish2v2 | GameMode::FreeForAll4P | GameMode::Survival => 4,
                    GameMode::Skirmish4v4 | GameMode::FreeForAll8P => 8,
                };
                let fac_tags: String = (0..n_players.min(4))
                    .map(|i| log.factions[i].short_tag())
                    .collect::<Vec<_>>()
                    .join("/");
                let spec_s = if log.spectator { " | SPEC" } else { "" };
                let biome_s = if log.biome != BiomeTheme::Temperate {
                    format!(" [{}]", log.biome.short_tag())
                } else {
                    String::new()
                };
                let map_s = if log.map_preset.is_procedural() {
                    format!("{} (#{}){}", log.map_preset.label(), log.map_seed, biome_s)
                } else {
                    format!("{}{}", log.map_preset.label(), biome_s)
                };
                format!(
                    "{}  |  {}  |  {:02}:{:02}  |  [{}]{}  |  {} cmds",
                    map_s,
                    log.mode.label(),
                    secs / 60,
                    secs % 60,
                    fac_tags,
                    spec_s,
                    log.entries.len(),
                )
            }
            None => "Unreadable or legacy JSON file".to_string(),
        };
        out.push(ArchiveEntry {
            path: path_str,
            filename,
            summary,
        });
    }
    out
}

pub fn setup_archive_browser_ui(mut commands: Commands) {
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
            BackgroundColor(Color::srgba(0.01, 0.02, 0.05, 0.78)),
            ZIndex(65),
            Visibility::Hidden,
            ArchiveBrowserRoot,
        ))
        .with_children(|root| {
            root.spawn((
                Node {
                    width: Val::Px(780.0),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.06, 0.11, 0.97)),
                BorderColor(Color::srgba(0.35, 0.86, 1.0, 0.90)),
            ))
            .with_children(|card| {
                // Top bar: Title + Tab Switchers + Refresh + Close
                card.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new("SAVED SKIRMISHES (saves/)"),
                        TextFont {
                            font_size: 18.0,
                            ..default()
                        },
                        TextColor(Color::srgb(0.48, 0.94, 1.0)),
                        ArchiveHeaderText,
                    ));
                    hdr.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(8.0),
                        ..default()
                    })
                    .with_children(|btns| {
                        spawn_archive_btn(
                            btns,
                            "SAVES",
                            ArchiveBrowserAction::SwitchTab(ArchiveKind::Saves),
                            Color::srgba(0.11, 0.30, 0.42, 0.94),
                            Color::srgba(0.38, 0.78, 0.95, 0.88),
                        );
                        spawn_archive_btn(
                            btns,
                            "REPLAYS",
                            ArchiveBrowserAction::SwitchTab(ArchiveKind::Replays),
                            Color::srgba(0.28, 0.20, 0.46, 0.94),
                            Color::srgba(0.72, 0.56, 1.0, 0.88),
                        );
                        spawn_archive_btn(
                            btns,
                            "REFRESH",
                            ArchiveBrowserAction::Refresh,
                            Color::srgba(0.12, 0.20, 0.30, 0.94),
                            Color::srgba(0.36, 0.62, 0.82, 0.80),
                        );
                        spawn_archive_btn(
                            btns,
                            "CLOSE [Esc]",
                            ArchiveBrowserAction::Close,
                            Color::srgba(0.42, 0.14, 0.16, 0.94),
                            Color::srgba(0.92, 0.38, 0.38, 0.88),
                        );
                    });
                });

                // Empty / Status Banner
                card.spawn((
                    Text::new(""),
                    TextFont {
                        font_size: 13.0,
                        ..default()
                    },
                    TextColor(Color::srgb(0.72, 0.86, 0.96)),
                    ArchiveEmptyText,
                ));

                // 8 Pre-spawned File Rows
                card.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|list| {
                    for slot in 0..MAX_ARCHIVE_ROWS {
                        list.spawn((
                            Node {
                                display: Display::None,
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.05, 0.10, 0.17, 0.92)),
                            BorderColor(Color::srgba(0.24, 0.50, 0.72, 0.62)),
                            ArchiveRowNode(slot),
                        ))
                        .with_children(|row| {
                            row.spawn((
                                Text::new(""),
                                TextFont {
                                    font_size: 12.5,
                                    ..default()
                                },
                                TextColor(Color::srgb(0.90, 0.96, 1.0)),
                                ArchiveRowLabel(slot),
                            ));
                            row.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                column_gap: Val::Px(8.0),
                                ..default()
                            })
                            .with_children(|actions| {
                                actions
                                    .spawn((
                                        Button,
                                        Node {
                                            padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                                            border: UiRect::all(Val::Px(1.5)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.10, 0.42, 0.60, 0.95)),
                                        BorderColor(Color::srgba(0.42, 0.92, 1.0, 0.92)),
                                        ArchiveBrowserAction::OpenRow(slot),
                                    ))
                                    .with_children(|b| {
                                        b.spawn((
                                            Text::new("LOAD"),
                                            TextFont {
                                                font_size: 12.5,
                                                ..default()
                                            },
                                            TextColor(Color::WHITE),
                                            ArchiveOpenBtnText,
                                        ));
                                    });
                                actions
                                    .spawn((
                                        Button,
                                        Node {
                                            padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                            border: UiRect::all(Val::Px(1.5)),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.44, 0.12, 0.14, 0.92)),
                                        BorderColor(Color::srgba(0.92, 0.36, 0.36, 0.85)),
                                        ArchiveBrowserAction::DeleteRow(slot),
                                    ))
                                    .with_children(|b| {
                                        b.spawn((
                                            Text::new("DEL"),
                                            TextFont {
                                                font_size: 12.0,
                                                ..default()
                                            },
                                            TextColor(Color::WHITE),
                                        ));
                                    });
                            });
                        });
                    }
                });
            });
        });
}

fn spawn_archive_btn(
    parent: &mut ChildBuilder,
    label: &str,
    action: ArchiveBrowserAction,
    bg: Color,
    border: Color,
) {
    parent
        .spawn((
            Button,
            Node {
                padding: UiRect::axes(Val::Px(11.0), Val::Px(6.0)),
                border: UiRect::all(Val::Px(1.5)),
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
                    font_size: 12.5,
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
        });
}

#[allow(clippy::too_many_arguments)]
pub fn update_archive_browser_ui(
    keys: Res<ButtonInput<KeyCode>>,
    mut lobby: ResMut<LobbyState>,
    mut browser: ResMut<ArchiveBrowserState>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
    mut weather: ResMut<WeatherState>,
    mut audio: ResMut<AudioEngine>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform)>,
    mut root_q: Query<&mut Visibility, With<ArchiveBrowserRoot>>,
    mut hdr_q: Query<
        &mut Text,
        (
            With<ArchiveHeaderText>,
            Without<ArchiveEmptyText>,
            Without<ArchiveRowLabel>,
            Without<ArchiveOpenBtnText>,
        ),
    >,
    mut empty_q: Query<
        &mut Text,
        (
            With<ArchiveEmptyText>,
            Without<ArchiveHeaderText>,
            Without<ArchiveRowLabel>,
            Without<ArchiveOpenBtnText>,
        ),
    >,
    mut row_node_q: Query<(&ArchiveRowNode, &mut Node)>,
    mut row_lbl_q: Query<
        (&ArchiveRowLabel, &mut Text),
        (
            Without<ArchiveHeaderText>,
            Without<ArchiveEmptyText>,
            Without<ArchiveOpenBtnText>,
        ),
    >,
    mut open_lbl_q: Query<
        &mut Text,
        (
            With<ArchiveOpenBtnText>,
            Without<ArchiveHeaderText>,
            Without<ArchiveEmptyText>,
            Without<ArchiveRowLabel>,
        ),
    >,
    btn_q: Query<(Ref<Interaction>, &ArchiveBrowserAction), With<Button>>,
) {
    let active_kind = if lobby.in_lobby {
        lobby.browser_open
    } else {
        None
    };

    if let Ok(mut vis) = root_q.get_single_mut() {
        *vis = if active_kind.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }

    let Some(kind) = active_kind else {
        browser.loaded_kind = None;
        browser.feedback = None;
        return;
    };

    if keys.just_pressed(KeyCode::Escape) {
        lobby.browser_open = None;
        audio.play_ui(SfxKind::UiClick, 0.35);
        return;
    }

    if browser.loaded_kind != Some(kind) || browser.dirty {
        browser.entries = scan_archive_dir(kind);
        browser.loaded_kind = Some(kind);
        browser.dirty = false;
    }

    for (interaction, action) in btn_q.iter() {
        if interaction.is_changed() && *interaction == Interaction::Pressed {
            audio.play_ui(SfxKind::UiClick, 0.38);
            match *action {
                ArchiveBrowserAction::SwitchTab(next) => {
                    lobby.browser_open = Some(next);
                    browser.feedback = None;
                    browser.dirty = true;
                }
                ArchiveBrowserAction::Refresh => {
                    browser.feedback = Some("Refreshed folder listing.".into());
                    browser.dirty = true;
                }
                ArchiveBrowserAction::Close => {
                    lobby.browser_open = None;
                }
                ArchiveBrowserAction::OpenRow(slot) => {
                    if let Some(entry) = browser.entries.get(slot).cloned() {
                        let res = match kind {
                            ArchiveKind::Saves => SimRunner::load_save_from_file(&entry.path),
                            ArchiveKind::Replays => SimRunner::start_replay_from_file(&entry.path),
                        };
                        match res {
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
                                lobby.status_msg = None;
                                lobby.browser_open = None;
                                *runner = loaded;
                                sel.selected.clear();
                                weather.preset = lobby.weather_preset;
                                weather.dirty = true;
                                lobby.in_lobby = false;
                                if let Ok((mut cam, mut tf)) = cam_q.get_single_mut() {
                                    position_camera_for_runner(&runner, &mut cam, &mut tf);
                                }
                            }
                            Err(e) => {
                                browser.feedback = Some(format!("Failed: {}", e));
                            }
                        }
                    }
                }
                ArchiveBrowserAction::DeleteRow(slot) => {
                    if let Some(entry) = browser.entries.get(slot).cloned() {
                        match std::fs::remove_file(&entry.path) {
                            Ok(()) => {
                                browser.feedback = Some(format!("Deleted {}", entry.filename));
                                browser.dirty = true;
                            }
                            Err(e) => {
                                browser.feedback = Some(format!("Delete error: {}", e));
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(mut htxt) = hdr_q.get_single_mut() {
        **htxt = kind.title().to_string();
    }

    if let Ok(mut etxt) = empty_q.get_single_mut() {
        if let Some(ref fb) = browser.feedback {
            **etxt = fb.clone();
        } else if browser.entries.is_empty() {
            **etxt = match kind {
                ArchiveKind::Saves => {
                    "No saved games found in saves/ - press [F9] or open [Esc] Pause Menu during a match to save!".into()
                }
                ArchiveKind::Replays => {
                    "No saved replays found in replays/ - press [F5] or click Save Replay after a match!".into()
                }
            };
        } else {
            **etxt = format!(
                "Showing {} newest files in {}/ (newest first). Click {} to launch immediately.",
                browser.entries.len(),
                kind.dir(),
                if kind == ArchiveKind::Saves { "LOAD" } else { "WATCH" }
            );
        }
    }

    for (rnode, mut node) in row_node_q.iter_mut() {
        node.display = if rnode.0 < browser.entries.len() {
            Display::Flex
        } else {
            Display::None
        };
    }

    for (rlbl, mut txt) in row_lbl_q.iter_mut() {
        if let Some(entry) = browser.entries.get(rlbl.0) {
            **txt = format!("{}\n{}", entry.filename, entry.summary);
        }
    }

    let action_word = if kind == ArchiveKind::Saves {
        "LOAD"
    } else {
        "WATCH"
    };
    for mut txt in open_lbl_q.iter_mut() {
        **txt = action_word.to_string();
    }
}
