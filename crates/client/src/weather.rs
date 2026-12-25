use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::lobby::{GraphicsQuality, LobbyState};
use crate::terrain_mesh::WindSwayTree;
use bevy::pbr::DistanceFog;
use bevy::prelude::*;
use sim_core::{BiomeTheme, DEFAULT_MAP_SIZE_M};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum LightingPreset {
    #[default]
    Noon,
    GoldenHour,
    StormyDusk,
    Midnight,
}

impl LightingPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Noon => Self::GoldenHour,
            Self::GoldenHour => Self::StormyDusk,
            Self::StormyDusk => Self::Midnight,
            Self::Midnight => Self::Noon,
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "noon" | "day" => Some(Self::Noon),
            "sunset" | "golden" | "gold" => Some(Self::GoldenHour),
            "storm" | "dusk" | "stormy" => Some(Self::StormyDusk),
            "night" | "midnight" => Some(Self::Midnight),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Noon => "Bright Noon",
            Self::GoldenHour => "Golden Sunset",
            Self::StormyDusk => "Stormy Dusk",
            Self::Midnight => "Starry Night",
        }
    }
}

#[derive(Component)]
pub struct PrimarySunLight;

#[derive(Component)]
pub struct RimFillLight;

#[derive(Resource)]
pub struct WeatherState {
    pub preset: LightingPreset,
    pub biome: BiomeTheme,
    pub dirty: bool,
    pub sky_mat: Handle<StandardMaterial>,
    pub lightning_flash: f32,
    pub lightning_cooldown: f32,
    pub thunder_delay: f32,
    pub bolt_seed: f32,
    /// Optional smooth orbiting Day-Night cycle (`[Shift+F6]` toggles!).
    pub auto_cycle: bool,
    pub cycle_phase: f32,
}

/// Press `F6` to cycle lighting/weather presets (Noon -> Golden Sunset -> Stormy Dusk),
/// animate forked sky lightning bolts, storm thunder, slanted 3D rain streaks & wind-swayed trees!
#[allow(clippy::too_many_arguments)]
pub fn update_weather_and_tree_sway(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    lobby: Res<LobbyState>,
    mut audio: ResMut<AudioEngine>,
    mut weather: ResMut<WeatherState>,
    mut ambient: ResMut<AmbientLight>,
    mut clear_col: ResMut<ClearColor>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut sun_q: Query<(&mut DirectionalLight, &mut Transform), (With<PrimarySunLight>, Without<RimFillLight>, Without<WindSwayTree>)>,
    mut rim_q: Query<&mut DirectionalLight, (With<RimFillLight>, Without<PrimarySunLight>)>,
    mut cam_q: Query<(&StrategicCamera, &mut DistanceFog)>,
    mut tree_q: Query<(&mut Transform, &WindSwayTree), (Without<PrimarySunLight>, Without<RimFillLight>)>,
    mut gizmos: Gizmos,
) {
    let dt = time.delta_secs();
    let t = time.elapsed_secs();

    if keys.just_pressed(KeyCode::F6) {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        if shift {
            weather.auto_cycle = !weather.auto_cycle;
            audio.play_ui(SfxKind::UiToggle, 0.45);
        } else {
            weather.auto_cycle = false;
            weather.preset = weather.preset.next();
            weather.dirty = true;
            weather.lightning_flash = 0.0;
            weather.lightning_cooldown = 4.5;
            weather.thunder_delay = 0.0;
            audio.play_ui(SfxKind::UiToggle, 0.45);
        }
    }
    if weather.auto_cycle && !lobby.in_lobby {
        // Full scenic Day -> Sunset -> Storm -> Night -> Dawn cycle every ~180 seconds.
        weather.cycle_phase = (weather.cycle_phase + dt / 180.0).fract();
        weather.preset = if weather.cycle_phase < 0.35 {
            LightingPreset::Noon
        } else if weather.cycle_phase < 0.56 {
            LightingPreset::GoldenHour
        } else if weather.cycle_phase < 0.72 {
            LightingPreset::StormyDusk
        } else {
            LightingPreset::Midnight
        };
        weather.dirty = true;
    }

    // Periodic dramatic forked lightning flashes + delayed rolling thunder during Stormy Dusk!
    if weather.preset == LightingPreset::StormyDusk {
        weather.lightning_cooldown -= dt;
        if weather.lightning_cooldown <= 0.0 {
            weather.lightning_flash = 1.0;
            weather.bolt_seed = t;
            weather.thunder_delay = 0.34;
            // Deterministic varied interval (~6..11s).
            weather.lightning_cooldown = 6.0 + ((t * 7.3).sin().abs()) * 5.0;
        }
        if weather.thunder_delay > 0.0 {
            weather.thunder_delay -= dt;
            if weather.thunder_delay <= 0.0 && !lobby.in_lobby {
                audio.play_ui(SfxKind::StormThunder, 0.44);
            }
        }
        if weather.lightning_flash > 0.0 {
            weather.lightning_flash = (weather.lightning_flash - dt * 4.5).max(0.0);
        }
    } else {
        weather.lightning_flash = 0.0;
        weather.thunder_delay = 0.0;
    }

    let flash = weather.lightning_flash * weather.lightning_flash;
    let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;

    if weather.dirty
        || flash > 0.001
        || weather.preset == LightingPreset::StormyDusk
        || weather.auto_cycle
    {
        let (
            mut sun_col,
            sun_lux,
            mut sun_pos,
            rim_col,
            rim_lux,
            mut amb_col,
            amb_lux,
            mut fog_col,
            mut sky_tint,
        ) = match weather.preset {
            LightingPreset::Noon => (
                Color::srgb(1.0, 0.96, 0.90),
                24_000.0,
                Vec3::new(half - 3400.0, 3800.0, half + 3000.0),
                Color::srgb(0.68, 0.84, 1.0),
                5_500.0,
                Color::srgb(0.78, 0.88, 1.0),
                480.0,
                Color::srgb(0.32, 0.40, 0.50),
                Color::WHITE,
            ),
            LightingPreset::GoldenHour => (
                Color::srgb(1.0, 0.64, 0.34),
                21_000.0,
                Vec3::new(half - 4400.0, 1750.0, half + 3600.0),
                Color::srgb(0.45, 0.56, 0.95),
                6_200.0,
                Color::srgb(0.55, 0.48, 0.62),
                270.0,
                Color::srgb(0.36, 0.24, 0.22),
                Color::srgb(1.0, 0.68, 0.46),
            ),
            LightingPreset::StormyDusk => (
                Color::srgb(0.66 + flash * 0.34, 0.78 + flash * 0.22, 0.98),
                10_500.0 + flash * 38_000.0,
                Vec3::new(half - 2800.0, 3100.0, half + 2600.0),
                Color::srgb(0.46, 0.62, 0.88),
                4_400.0 + flash * 12_000.0,
                Color::srgb(0.44, 0.56, 0.74),
                215.0 + flash * 580.0,
                Color::srgb(
                    0.14 + flash * 0.24,
                    0.19 + flash * 0.28,
                    0.27 + flash * 0.32,
                ),
                Color::srgb(
                    0.34 + flash * 0.66,
                    0.42 + flash * 0.58,
                    0.56 + flash * 0.44,
                ),
            ),
            LightingPreset::Midnight => (
                Color::srgb(0.56, 0.72, 1.0),
                7_400.0,
                Vec3::new(half + 2600.0, 3600.0, half - 2800.0),
                Color::srgb(0.26, 0.44, 0.78),
                3_800.0,
                Color::srgb(0.24, 0.34, 0.56),
                155.0,
                Color::srgb(0.04, 0.06, 0.12),
                Color::srgb(0.11, 0.16, 0.28),
            ),
        };
        if weather.auto_cycle {
            let ang = weather.cycle_phase * std::f32::consts::TAU;
            sun_pos = Vec3::new(
                half + ang.cos() * 4400.0,
                1600.0 + ang.sin().abs() * 2500.0,
                half + (ang * 0.5).sin() * 3400.0,
            );
        }

        // Harmonize sky dome, horizon fog & ambient light with the active Terrain Biome Theme!
        let (fog_mul, sky_mul, amb_mul, sun_mul) = match weather.biome {
            BiomeTheme::Temperate => (
                Vec3::ONE,
                Vec3::ONE,
                Vec3::ONE,
                Vec3::ONE,
            ),
            BiomeTheme::Volcanic => (
                Vec3::new(1.05, 0.52, 0.38),
                Vec3::new(0.88, 0.48, 0.38),
                Vec3::new(1.10, 0.68, 0.56),
                Vec3::new(1.05, 0.84, 0.72),
            ),
            BiomeTheme::Tundra => (
                Vec3::new(1.12, 1.24, 1.32),
                Vec3::new(0.92, 1.00, 1.12),
                Vec3::new(0.94, 1.02, 1.12),
                Vec3::new(0.94, 0.98, 1.05),
            ),
            BiomeTheme::Desert => (
                Vec3::new(1.36, 1.04, 0.72),
                Vec3::new(1.08, 0.94, 0.76),
                Vec3::new(1.10, 0.96, 0.80),
                Vec3::new(1.06, 0.96, 0.84),
            ),
        };
        let mul_srgb = |c: Color, m: Vec3| {
            let s = c.to_srgba();
            Color::srgb(
                (s.red * m.x).clamp(0.0, 1.0),
                (s.green * m.y).clamp(0.0, 1.0),
                (s.blue * m.z).clamp(0.0, 1.0),
            )
        };
        fog_col = mul_srgb(fog_col, fog_mul);
        sky_tint = mul_srgb(sky_tint, sky_mul);
        amb_col = mul_srgb(amb_col, amb_mul);
        sun_col = mul_srgb(sun_col, sun_mul);

        if let Ok((mut sun, mut sun_tf)) = sun_q.get_single_mut() {
            sun.color = sun_col;
            sun.illuminance = sun_lux;
            *sun_tf = Transform::from_translation(sun_pos)
                .looking_at(Vec3::new(half, 0.0, half), Vec3::Y);
        }
        if let Ok(mut rim) = rim_q.get_single_mut() {
            rim.color = rim_col;
            rim.illuminance = rim_lux;
        }
        ambient.color = amb_col;
        ambient.brightness = amb_lux;
        clear_col.0 = fog_col;
        if let Ok((_, mut fog)) = cam_q.get_single_mut() {
            fog.color = fog_col;
        }
        if let Some(mat) = materials.get_mut(&weather.sky_mat) {
            mat.base_color = sky_tint;
        }
        weather.dirty = false;
    }

    // Gentle breeze swaying pine trees near the tactical camera (stronger gusts during Stormy Dusk!).
    let (cam_focus, cam_dist, cam_focus_y) = cam_q
        .get_single()
        .map(|(c, _)| (c.focus, c.distance, c.focus_y))
        .unwrap_or((Vec2::splat(half), 1000.0, 32.0));

    let wind_amp = if weather.preset == LightingPreset::StormyDusk {
        0.075
    } else {
        0.032
    };
    let wind_freq = if weather.preset == LightingPreset::StormyDusk {
        3.4
    } else {
        1.75
    };
    if cam_dist < StrategicCamera::ICON_LOD_DISTANCE {
        for (mut tf, sway) in tree_q.iter_mut() {
            let dx = tf.translation.x - cam_focus.x;
            let dz = tf.translation.z - cam_focus.y;
            if dx * dx + dz * dz > 720.0 * 720.0 {
                continue;
            }
            let pitch = (t * wind_freq + sway.phase).sin() * wind_amp;
            let roll = (t * (wind_freq * 0.78) + sway.phase * 1.4).cos() * (wind_amp * 0.75);
            tf.rotation = Quat::from_rotation_y(sway.base_yaw)
                * Quat::from_rotation_x(pitch)
                * Quat::from_rotation_z(roll);
        }
    }

    // Visible forked sky lightning bolt tearing down from storm clouds during Stormy Dusk flashes!
    if weather.preset == LightingPreset::StormyDusk && weather.lightning_flash > 0.35 {
        let ang = (weather.bolt_seed * 1.9).sin() * 2.4;
        let dist = (cam_dist * 0.95).clamp(260.0, 1400.0);
        let strike_x = (cam_focus.x + ang.cos() * dist).clamp(120.0, DEFAULT_MAP_SIZE_M as f32 - 120.0);
        let strike_z = (cam_focus.y + ang.sin() * dist).clamp(120.0, DEFAULT_MAP_SIZE_M as f32 - 120.0);
        let top = Vec3::new(strike_x + 48.0, cam_focus_y + 520.0, strike_z - 32.0);
        let bot = Vec3::new(strike_x, cam_focus_y - 5.0, strike_z);
        let bolt_i = ((weather.lightning_flash - 0.35) / 0.65).clamp(0.0, 1.0);
        let core_col = Color::linear_rgb(8.0 * bolt_i, 9.5 * bolt_i, 12.0 * bolt_i);
        let branch_col = Color::linear_rgb(3.2 * bolt_i, 5.4 * bolt_i, 9.0 * bolt_i);
        let mut prev = top;
        let mut fork_pt = top;
        for seg in 1..=7 {
            let frac = seg as f32 / 7.0;
            let mut pt = top.lerp(bot, frac);
            if seg < 7 {
                let jx = ((weather.bolt_seed * 13.7 + seg as f32 * 4.3).sin()) * 36.0;
                let jz = ((weather.bolt_seed * 9.1 + seg as f32 * 6.1).cos()) * 36.0;
                pt.x += jx;
                pt.z += jz;
            }
            gizmos.line(prev, pt, core_col);
            gizmos.line(prev + Vec3::X * 2.2, pt + Vec3::X * 2.2, branch_col);
            if seg == 3 {
                fork_pt = pt;
            }
            prev = pt;
        }
        // Secondary diagonal fork branch off segment 3
        let mid_fork = fork_pt + Vec3::new(52.0, -110.0, 40.0);
        let end_fork = mid_fork + Vec3::new(38.0, -95.0, -25.0);
        gizmos.line(fork_pt, mid_fork, branch_col);
        gizmos.line(mid_fork, end_fork, branch_col);
    }

    // Subtle twinkling high-altitude stars during Midnight night battles!
    if weather.preset == LightingPreset::Midnight {
        let star_r = (cam_dist * 1.45).clamp(600.0, 2600.0);
        for i in 0..48u32 {
            let fi = i as f32;
            let a = fi * 2.399_96;
            let r = star_r * ((fi * 0.618).fract() * 0.85 + 0.15);
            let sy = cam_focus_y + 420.0 + ((fi * 17.3).sin().abs()) * 260.0;
            let sx = cam_focus.x + a.cos() * r;
            let sz = cam_focus.y + a.sin() * r;
            let tw = 0.55 + 0.45 * (t * (1.2 + (fi % 5.0) * 0.4) + fi).sin();
            let col = Color::linear_rgb(2.4 * tw, 2.7 * tw, 3.6 * tw);
            gizmos.line(Vec3::new(sx, sy, sz), Vec3::new(sx + 2.4, sy + 2.4, sz), col);
        }
    }

    // Biome-authentic ambient weather particles at tactical zoom!
    // - Temperate: slanted Stormy Dusk rain streaks
    // - Volcanic: rising glowing orange-gold magma ash embers (always active, denser in Storm!)
    // - Tundra: gently swirling snowflakes (heavy blizzard in Stormy Dusk!)
    // - Desert: sweeping windblown golden sand gusts!
    if cam_dist < 1300.0 {
        let perf = lobby.graphics_quality == GraphicsQuality::Performance;
        let ultra = lobby.graphics_quality == GraphicsQuality::Ultra;
        let spread = (cam_dist * 0.70).clamp(90.0, 480.0);
        match weather.biome {
            BiomeTheme::Temperate => {
                if weather.preset == LightingPreset::StormyDusk {
                    let rain_count = if perf {
                        60u32
                    } else if ultra {
                        240u32
                    } else {
                        155u32
                    };
                    let rain_col = Color::srgba(0.70, 0.84, 0.98, 0.40 + flash * 0.28);
                    for i in 0..rain_count {
                        let fi = i as f32;
                        let hx = ((fi * 12.9898).sin() * 43_758.545).fract().abs() * 2.0 - 1.0;
                        let hz = ((fi * 78.233).cos() * 29_143.17).fract().abs() * 2.0 - 1.0;
                        let fall = (t * 3.1 + fi * 0.137).fract();
                        let top_y = cam_focus_y + 195.0 * (1.0 - fall);
                        let rx = cam_focus.x + hx * spread + fall * 32.0;
                        let rz = cam_focus.y + hz * spread - fall * 16.0;
                        let p0 = Vec3::new(rx, top_y, rz);
                        let p1 = p0 + Vec3::new(3.6, -18.0, -1.8);
                        gizmos.line(p0, p1, rain_col);
                    }
                }
            }
            BiomeTheme::Volcanic => {
                let ember_count = if perf {
                    45u32
                } else if ultra {
                    190u32
                } else if weather.preset == LightingPreset::StormyDusk {
                    125u32
                } else {
                    85u32
                };
                for i in 0..ember_count {
                    let fi = i as f32;
                    let hx = ((fi * 17.13).sin() * 31_415.92).fract().abs() * 2.0 - 1.0;
                    let hz = ((fi * 63.71).cos() * 19_283.41).fract().abs() * 2.0 - 1.0;
                    let rise = (t * 0.42 + fi * 0.173).fract();
                    let ey = cam_focus_y + 4.0 + rise * 145.0;
                    let drift_x = (t * 1.4 + fi * 2.3).sin() * 12.0 + rise * 28.0;
                    let drift_z = (t * 1.1 + fi * 1.7).cos() * 10.0 - rise * 14.0;
                    let p0 = Vec3::new(cam_focus.x + hx * spread + drift_x, ey, cam_focus.y + hz * spread + drift_z);
                    let p1 = p0 + Vec3::new(1.8, 3.8, -0.9);
                    let glow = (1.0 - rise) * (0.7 + 0.3 * (t * 5.0 + fi).sin().abs());
                    let col = Color::linear_rgb(3.6 * glow, 1.25 * glow, 0.18 * glow);
                    gizmos.line(p0, p1, col);
                }
            }
            BiomeTheme::Tundra => {
                let snow_count = if perf {
                    55u32
                } else if ultra {
                    240u32
                } else if weather.preset == LightingPreset::StormyDusk {
                    160u32
                } else {
                    95u32
                };
                let speed = if weather.preset == LightingPreset::StormyDusk { 1.05 } else { 0.48 };
                let wind_x = if weather.preset == LightingPreset::StormyDusk { 54.0 } else { 18.0 };
                let snow_col = Color::srgba(0.92, 0.96, 1.0, 0.68);
                for i in 0..snow_count {
                    let fi = i as f32;
                    let hx = ((fi * 12.9898).sin() * 43_758.545).fract().abs() * 2.0 - 1.0;
                    let hz = ((fi * 78.233).cos() * 29_143.17).fract().abs() * 2.0 - 1.0;
                    let fall = (t * speed + fi * 0.191).fract();
                    let sy = cam_focus_y + 185.0 * (1.0 - fall);
                    let sway = (t * 2.2 + fi * 3.1).sin() * 9.0;
                    let p0 = Vec3::new(
                        cam_focus.x + hx * spread + fall * wind_x + sway,
                        sy,
                        cam_focus.y + hz * spread - fall * (wind_x * 0.35),
                    );
                    let p1 = p0 + Vec3::new(1.8, -2.4, -0.6);
                    gizmos.line(p0, p1, snow_col);
                }
            }
            BiomeTheme::Desert => {
                let sand_count = if perf {
                    40u32
                } else if ultra {
                    185u32
                } else if weather.preset == LightingPreset::StormyDusk {
                    120u32
                } else {
                    65u32
                };
                let sand_col = Color::srgba(0.90, 0.74, 0.48, if weather.preset == LightingPreset::StormyDusk { 0.46 } else { 0.28 });
                for i in 0..sand_count {
                    let fi = i as f32;
                    let hx = ((fi * 23.41).sin() * 38_123.7).fract().abs() * 2.0 - 1.0;
                    let hz = ((fi * 51.87).cos() * 24_719.3).fract().abs() * 2.0 - 1.0;
                    let gust = (t * 1.45 + fi * 0.163).fract();
                    let sy = cam_focus_y + 8.0 + ((fi * 7.7).sin().abs()) * 72.0;
                    let p0 = Vec3::new(
                        cam_focus.x + hx * spread + (gust - 0.5) * 95.0,
                        sy,
                        cam_focus.y + hz * spread + (gust - 0.5) * 32.0,
                    );
                    let p1 = p0 + Vec3::new(14.0, -1.2, 4.5);
                    gizmos.line(p0, p1, sand_col);
                }
            }
        }
    }
}
