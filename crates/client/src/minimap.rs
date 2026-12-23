use crate::audio::{AudioEngine, SfxKind};
use crate::camera::StrategicCamera;
use crate::lobby::LobbyState;
use crate::pause_menu::PauseMenuState;
use crate::render::SimRunner;
use crate::selection::SelectionState;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use sim_core::{
    BiomeTheme, DepositKind, EntityId, IntelState, TerrainMap, UnitKind, DEFAULT_MAP_SIZE_M,
    INTEL_GRID_SIZE,
};

pub const MINIMAP_UI_SIZE_PX: f32 = 212.0;
pub const MINIMAP_MARGIN_PX: f32 = 12.0;

#[derive(Clone, Debug)]
pub struct MinimapPing {
    pub world_xz: Vec2,
    pub color: [u8; 3],
    pub age: f32,
    pub lifetime: f32,
    pub urgent: bool,
}

#[derive(Resource)]
pub struct MinimapState {
    pub image_handle: Handle<Image>,
    /// Precomputed 128×128 terrain albedo (RGB) so per-tick minimap redraw is ultra-fast.
    pub base_terrain_rgb: Vec<[u8; 3]>,
    pub is_hovered: bool,
    pub pings: Vec<MinimapPing>,
    pub last_alert_pos: Option<Vec2>,
    pub alert_banner: Option<(String, [u8; 3], f32)>,
    pub last_attack_ping_secs: f32,
    pub last_acu_ping_secs: f32,
    last_render_tick: u64,
    last_cam_hash: u64,
    last_upload_secs: f32,
}

impl MinimapState {
    pub fn rebuild_for_terrain(&mut self, terrain: &TerrainMap, biome: BiomeTheme) {
        self.base_terrain_rgb = precompute_minimap_terrain(terrain, biome);
        self.pings.clear();
        self.last_alert_pos = None;
        self.alert_banner = None;
        self.last_render_tick = u64::MAX;
    }

    pub fn push_ping(
        &mut self,
        world_xz: Vec2,
        color: [u8; 3],
        label: String,
        lifetime: f32,
        urgent: bool,
    ) {
        self.last_alert_pos = Some(world_xz);
        self.alert_banner = Some((label, color, lifetime.min(8.5)));
        if self.pings.len() >= 12 {
            self.pings.remove(0);
        }
        self.pings.push(MinimapPing {
            world_xz,
            color,
            age: 0.0,
            lifetime,
            urgent,
        });
    }
}

#[derive(Component)]
pub struct MinimapImageNode;

#[derive(Component)]
pub struct AlertBannerRoot;

#[derive(Component)]
pub struct AlertBannerText;

pub fn setup_minimap(
    mut commands: Commands,
    runner: Res<SimRunner>,
    mut images: ResMut<Assets<Image>>,
) {
    let base_terrain_rgb = precompute_minimap_terrain(&runner.world.terrain, runner.biome);
    let mut img = Image::new_fill(
        Extent3d {
            width: INTEL_GRID_SIZE as u32,
            height: INTEL_GRID_SIZE as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[20, 26, 32, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    let image_handle = images.add(img);

    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(MINIMAP_MARGIN_PX),
                bottom: Val::Px(MINIMAP_MARGIN_PX),
                width: Val::Px(MINIMAP_UI_SIZE_PX + 4.0),
                height: Val::Px(MINIMAP_UI_SIZE_PX + 4.0),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.95)),
            BorderColor(Color::srgba(0.28, 0.62, 0.85, 0.85)),
        ))
        .with_children(|parent| {
            parent.spawn((
                Node {
                    width: Val::Px(MINIMAP_UI_SIZE_PX),
                    height: Val::Px(MINIMAP_UI_SIZE_PX),
                    ..default()
                },
                ImageNode::new(image_handle.clone()),
                MinimapImageNode,
            ));
        });

    // Tactical Alert Banner floating directly above the Minimap (auto-hides when quiet).
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(MINIMAP_MARGIN_PX),
                bottom: Val::Px(MINIMAP_MARGIN_PX + MINIMAP_UI_SIZE_PX + 10.0),
                max_width: Val::Px(360.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                border: UiRect::all(Val::Px(1.8)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.06, 0.04, 0.07, 0.92)),
            BorderColor(Color::srgba(1.0, 0.35, 0.32, 0.92)),
            Visibility::Hidden,
            AlertBannerRoot,
        ))
        .with_children(|banner| {
            banner.spawn((
                Text::new(""),
                TextFont {
                    font_size: 12.5,
                    ..default()
                },
                TextColor(Color::srgb(1.0, 0.92, 0.88)),
                AlertBannerText,
            ));
        });

    commands.insert_resource(MinimapState {
        image_handle,
        base_terrain_rgb,
        is_hovered: false,
        pings: Vec::with_capacity(12),
        last_alert_pos: None,
        alert_banner: None,
        last_attack_ping_secs: -100.0,
        last_acu_ping_secs: -100.0,
        last_render_tick: u64::MAX,
        last_cam_hash: 0,
        last_upload_secs: -10.0,
    });
}

fn precompute_minimap_terrain(terrain: &TerrainMap, biome: BiomeTheme) -> Vec<[u8; 3]> {
    let n = INTEL_GRID_SIZE;
    let mut rgb = vec![[30u8, 42, 34]; n * n];
    let step = DEFAULT_MAP_SIZE_M as f32 / n as f32;

    for mz in 0..n {
        for mx in 0..n {
            let wx = (mx as f32 + 0.5) * step;
            let wz = (mz as f32 + 0.5) * step;
            let h = terrain.sample_height_f32(wx, wz);
            let passable = terrain.is_cell_passable(
                ((wx / terrain.cell_size_m as f32) as usize).min(terrain.width_cells - 1),
                ((wz / terrain.cell_size_m as f32) as usize).min(terrain.height_cells - 1),
            );
            rgb[mz * n + mx] = match biome {
                BiomeTheme::Temperate => {
                    if h < 19.2 {
                        let shallow = ((h - 10.0) / 9.2).clamp(0.0, 1.0);
                        [
                            (16.0 + shallow * 22.0) as u8,
                            (46.0 + shallow * 52.0) as u8,
                            (78.0 + shallow * 46.0) as u8,
                        ]
                    } else if !passable {
                        [76, 74, 82]
                    } else if h < 22.8 {
                        [112, 102, 78]
                    } else if h > 90.0 {
                        [108, 104, 96]
                    } else {
                        let t = ((h - 22.0) / 55.0).clamp(0.0, 1.0);
                        [
                            (48.0 + t * 26.0) as u8,
                            (78.0 + t * 24.0) as u8,
                            (52.0 + t * 18.0) as u8,
                        ]
                    }
                }
                BiomeTheme::Volcanic => {
                    if h < 19.2 {
                        let shallow = ((h - 10.0) / 9.2).clamp(0.0, 1.0);
                        [
                            (128.0 + shallow * 95.0) as u8,
                            (34.0 + shallow * 64.0) as u8,
                            (10.0 + shallow * 18.0) as u8,
                        ]
                    } else if !passable {
                        [54, 46, 50]
                    } else if h < 22.8 {
                        [96, 56, 36]
                    } else if h > 90.0 {
                        [84, 68, 64]
                    } else {
                        let t = ((h - 22.0) / 55.0).clamp(0.0, 1.0);
                        [
                            (46.0 + t * 26.0) as u8,
                            (40.0 + t * 20.0) as u8,
                            (42.0 + t * 18.0) as u8,
                        ]
                    }
                }
                BiomeTheme::Tundra => {
                    if h < 19.2 {
                        let shallow = ((h - 10.0) / 9.2).clamp(0.0, 1.0);
                        [
                            (22.0 + shallow * 48.0) as u8,
                            (50.0 + shallow * 68.0) as u8,
                            (96.0 + shallow * 62.0) as u8,
                        ]
                    } else if !passable {
                        [86, 104, 128]
                    } else if h < 22.8 {
                        [134, 152, 168]
                    } else if h > 90.0 {
                        [204, 214, 224]
                    } else {
                        let t = ((h - 22.0) / 55.0).clamp(0.0, 1.0);
                        [
                            (138.0 + t * 44.0) as u8,
                            (154.0 + t * 42.0) as u8,
                            (172.0 + t * 40.0) as u8,
                        ]
                    }
                }
                BiomeTheme::Desert => {
                    if h < 19.2 {
                        let shallow = ((h - 10.0) / 9.2).clamp(0.0, 1.0);
                        [
                            (18.0 + shallow * 30.0) as u8,
                            (74.0 + shallow * 66.0) as u8,
                            (98.0 + shallow * 52.0) as u8,
                        ]
                    } else if !passable {
                        [126, 72, 48]
                    } else if h < 22.8 {
                        [164, 138, 92]
                    } else if h > 90.0 {
                        [156, 114, 78]
                    } else {
                        let t = ((h - 22.0) / 55.0).clamp(0.0, 1.0);
                        [
                            (132.0 + t * 34.0) as u8,
                            (104.0 + t * 24.0) as u8,
                            (66.0 + t * 18.0) as u8,
                        ]
                    }
                }
            };
        }
    }
    rgb
}

/// Handle left-click/drag camera jump, right-click cross-map move orders, and `[Backspace]` jump-to-alert!
pub fn handle_minimap_input(
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    windows: Query<&Window>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    mut audio: ResMut<AudioEngine>,
    mut minimap: ResMut<MinimapState>,
    mut cam_q: Query<&mut StrategicCamera>,
    mut runner: ResMut<SimRunner>,
    sel: Res<SelectionState>,
) {
    if lobby.in_lobby || pause.open {
        minimap.is_hovered = false;
        return;
    }

    // Jump-to-Alert hotkey (`[Backspace]`): snap camera right onto the latest tactical alert ping!
    if keys.just_pressed(KeyCode::Backspace) {
        if let Some(alert_xz) = minimap.last_alert_pos {
            if let Ok(mut cam) = cam_q.get_single_mut() {
                cam.focus = alert_xz;
                if cam.target_distance > 1400.0 {
                    cam.target_distance = 1100.0;
                }
            }
            audio.play_ui(SfxKind::UiClick, 0.35);
        }
    }
    let Ok(window) = windows.get_single() else {
        minimap.is_hovered = false;
        return;
    };
    let touch_pos = touches.first_pressed_position();
    let Some(cursor) = touch_pos.or_else(|| window.cursor_position()) else {
        minimap.is_hovered = false;
        return;
    };

    let x_max = window.width() - MINIMAP_MARGIN_PX - 2.0;
    let x_min = x_max - MINIMAP_UI_SIZE_PX;
    let y_max = window.height() - MINIMAP_MARGIN_PX - 2.0;
    let y_min = y_max - MINIMAP_UI_SIZE_PX;

    let inside = cursor.x >= x_min && cursor.x <= x_max && cursor.y >= y_min && cursor.y <= y_max;
    minimap.is_hovered = inside;
    if !inside {
        return;
    }

    let u = ((cursor.x - x_min) / MINIMAP_UI_SIZE_PX).clamp(0.0, 1.0);
    let v = ((cursor.y - y_min) / MINIMAP_UI_SIZE_PX).clamp(0.0, 1.0);
    let map_size = DEFAULT_MAP_SIZE_M as f32;
    let world_dest = Vec2::new(
        (u * map_size).clamp(20.0, map_size - 20.0),
        (v * map_size).clamp(20.0, map_size - 20.0),
    );

    // LMB click/drag or touchscreen tap/drag jumps Strategic Camera directly to that map spot.
    if mouse_buttons.pressed(MouseButton::Left) || touch_pos.is_some() {
        if let Ok(mut cam) = cam_q.get_single_mut() {
            cam.focus = world_dest;
        }
    }

    // RMB on Minimap orders selected units / factory rallies directly across the map!
    if !runner.spectator && mouse_buttons.just_pressed(MouseButton::Right) && !sel.selected.is_empty() {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

        let mut mobile: Vec<EntityId> = Vec::new();
        let mut factories: Vec<EntityId> = Vec::new();
        for u_snap in &runner.snapshot {
            if u_snap.team == 0 && sel.selected.contains(&u_snap.id) {
                if u_snap.kind.is_factory() {
                    factories.push(u_snap.id);
                } else if !u_snap.kind.blueprint().is_structure {
                    mobile.push(u_snap.id);
                }
            }
        }
        if !factories.is_empty() {
            runner.issue_set_factory_rally(factories, world_dest);
        }
        if !mobile.is_empty() {
            if alt {
                runner.issue_attack_move(mobile, world_dest, shift);
            } else {
                runner.issue_move_units(mobile, world_dest, shift);
            }
        }
    }
}

/// Redraw the live 128×128 tactical minimap texture (terrain + fog + deposits + units + flashing alert pings + camera box).
pub fn update_minimap_texture(
    time: Res<Time>,
    lobby: Res<LobbyState>,
    runner: Res<SimRunner>,
    cam_q: Query<&StrategicCamera>,
    mut minimap: ResMut<MinimapState>,
    mut images: ResMut<Assets<Image>>,
    mut banner_root_q: Query<(&mut Visibility, &mut BorderColor), With<AlertBannerRoot>>,
    mut banner_text_q: Query<(&mut Text, &mut TextColor), With<AlertBannerText>>,
) {
    let dt = time.delta_secs();
    // Advance active tactical pings and alert banner lifetime
    minimap.pings.retain_mut(|p| {
        p.age += dt;
        p.age < p.lifetime
    });
    if let Some((_, _, ref mut rem)) = minimap.alert_banner {
        *rem -= dt;
        if *rem <= 0.0 {
            minimap.alert_banner = None;
        }
    }
    if let (Ok((mut b_vis, mut b_border)), Ok((mut b_txt, mut b_col))) = (
        banner_root_q.get_single_mut(),
        banner_text_q.get_single_mut(),
    ) {
        if !lobby.in_lobby {
            if let Some((ref label, rgb, _)) = minimap.alert_banner {
                *b_vis = Visibility::Visible;
                let pulse = 0.72 + 0.28 * (time.elapsed_secs() * 7.5).sin().abs();
                *b_border = BorderColor(Color::srgba(
                    (rgb[0] as f32 / 255.0) * pulse,
                    (rgb[1] as f32 / 255.0) * pulse,
                    (rgb[2] as f32 / 255.0) * pulse,
                    0.96,
                ));
                b_col.0 = Color::srgb_u8(
                    rgb[0].saturating_add(40),
                    rgb[1].saturating_add(40),
                    rgb[2].saturating_add(40),
                );
                **b_txt = format!("{}  [Bksp]", label);
            } else {
                *b_vis = Visibility::Hidden;
            }
        } else {
            *b_vis = Visibility::Hidden;
        }
    }

    let Ok(cam) = cam_q.get_single() else {
        return;
    };
    let cam_hash = ((cam.focus.x as i64) as u64).wrapping_mul(73856093)
        ^ ((cam.focus.y as i64) as u64).wrapping_mul(19349663)
        ^ ((cam.distance as i64) as u64).wrapping_mul(83492791)
        ^ (runner.fog_enabled as u64)
        ^ ((runner.pov_team.map(|t| t as u64 + 1).unwrap_or(0)) << 3);

    let now_secs = time.elapsed_secs();
    let cam_moved = minimap.last_cam_hash != cam_hash;
    let has_pings = !minimap.pings.is_empty();
    if minimap.last_render_tick == runner.world.tick && !cam_moved && !has_pings {
        return;
    }
    // Throttle routine minimap GPU texture re-uploads to 10–12 Hz (immediate on camera pan)
    // so 8.00x speed doesn't allocate 60 GPU textures/sec while pings animate crisply!
    let min_interval = if has_pings { 0.08 } else { 0.10 };
    if !cam_moved && now_secs - minimap.last_upload_secs < min_interval {
        return;
    }
    let Some(img) = images.get_mut(&minimap.image_handle) else {
        return;
    };
    minimap.last_render_tick = runner.world.tick;
    minimap.last_cam_hash = cam_hash;
    minimap.last_upload_secs = now_secs;

    let n = INTEL_GRID_SIZE;
    let viewer = runner.viewer_team();
    let intel = &runner.world.intels[viewer as usize];
    let fog_on = runner.fog_enabled;

    // 1. Base terrain tinted by Fog of War.
    for i in 0..(n * n) {
        let base = minimap.base_terrain_rgb[i];
        let (r, g, b) = if !fog_on || intel.vision[i] != 0 {
            (base[0], base[1], base[2])
        } else if intel.radar[i] != 0 && intel.explored[i] != 0 {
            (
                (base[0] as u16 * 58 / 100) as u8,
                (base[1] as u16 * 72 / 100) as u8,
                (base[2] as u16 * 88 / 100) as u8,
            )
        } else if intel.radar[i] != 0 {
            (
                (base[0] as u16 * 36 / 100) as u8,
                (base[1] as u16 * 50 / 100) as u8,
                (base[2] as u16 * 64 / 100) as u8,
            )
        } else if intel.explored[i] != 0 {
            (
                (base[0] as u16 * 50 / 100) as u8,
                (base[1] as u16 * 54 / 100) as u8,
                (base[2] as u16 * 60 / 100) as u8,
            )
        } else {
            (
                (base[0] as u16 * 24 / 100) as u8,
                (base[1] as u16 * 28 / 100) as u8,
                (base[2] as u16 * 34 / 100) as u8,
            )
        };
        let off = i * 4;
        img.data[off] = r;
        img.data[off + 1] = g;
        img.data[off + 2] = b;
        img.data[off + 3] = 255;
    }

    let map_f = DEFAULT_MAP_SIZE_M as f32;
    let to_px = |wx: f32, wz: f32| -> (i32, i32) {
        (
            ((wx / map_f) * n as f32).clamp(0.0, (n - 1) as f32) as i32,
            ((wz / map_f) * n as f32).clamp(0.0, (n - 1) as f32) as i32,
        )
    };

    let put_px = |data: &mut [u8], x: i32, z: i32, rgba: [u8; 4]| {
        if x >= 0 && z >= 0 && (x as usize) < n && (z as usize) < n {
            let off = ((z as usize) * n + (x as usize)) * 4;
            data[off..off + 4].copy_from_slice(&rgba);
        }
    };

    // 2. Resource deposits (emerald green Mass, warm amber Hydro).
    for dep in &runner.world.terrain.deposits {
        let (px, pz) = to_px(dep.pos.x.to_f32(), dep.pos.z.to_f32());
        let col = match dep.kind {
            DepositKind::Mass => [45, 225, 115, 255],
            DepositKind::Hydro => [250, 190, 45, 255],
        };
        put_px(&mut img.data, px, pz, col);
        put_px(&mut img.data, px + 1, pz, col);
        put_px(&mut img.data, px, pz + 1, col);
    }

    // 3. Friendly units, visible enemies, and pulsing radar blips.
    let blip_bright = if ((time.elapsed_secs() * 4.0) as i32) % 2 == 0 {
        [255, 105, 55, 255]
    } else {
        [220, 45, 38, 255]
    };

    for u in &runner.snapshot {
        let is_ally = runner.world.are_allies(viewer, u.team);
        if fog_on && !is_ally && u.intel == IntelState::Hidden {
            continue;
        }
        let (px, pz) = to_px(u.pos[0], u.pos[2]);
        let col = if !is_ally && u.intel == IntelState::RadarBlip && fog_on {
            blip_bright
        } else {
            match (u.team, u.kind == UnitKind::Acu) {
                (0, true) => [160, 245, 255, 255],
                (0, false) => [55, 165, 255, 255],
                (1, true) => [255, 165, 105, 255],
                (1, false) => [255, 68, 62, 255],
                (2, true) => [130, 255, 180, 255],
                (2, false) => [52, 224, 118, 255],
                (3, true) => [255, 238, 130, 255],
                (3, false) => [248, 196, 58, 255],
                (4, true) => [218, 155, 255, 255],
                (4, false) => [166, 84, 248, 255],
                (5, true) => [255, 198, 128, 255],
                (5, false) => [250, 136, 46, 255],
                (6, true) => [155, 252, 255, 255],
                (6, false) => [44, 218, 232, 255],
                (_, true) => [255, 165, 224, 255],
                (_, false) => [238, 76, 178, 255],
            }
        };

        put_px(&mut img.data, px, pz, col);
        if u.kind == UnitKind::Acu || u.kind.is_factory() {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    if u.kind == UnitKind::Acu || dx == 0 || dz == 0 {
                        put_px(&mut img.data, px + dx, pz + dz, col);
                    }
                }
            }
        } else {
            put_px(&mut img.data, px + 1, pz, col);
        }
    }

    // 4. Flashing expanding tactical alert ping rings (Nuke Launch, Base/ACU Under Attack, T4 Exp, SMD).
    for ping in &minimap.pings {
        let (px, pz) = to_px(ping.world_xz.x, ping.world_xz.y);
        let max_r = if ping.urgent { 20.0f32 } else { 14.0f32 };
        let col = [ping.color[0], ping.color[1], ping.color[2], 255];
        let bright = [
            ping.color[0].saturating_add(65),
            ping.color[1].saturating_add(65),
            ping.color[2].saturating_add(65),
            255,
        ];
        // Two staggered expanding pulse rings
        for wave in 0..2 {
            let phase = (ping.age * 1.45 + wave as f32 * 0.5).fract();
            let rad = (3.0 + phase * max_r).round() as i32;
            let steps = (rad * 6).max(16);
            for s in 0..steps {
                let ang = (s as f32 / steps as f32) * std::f32::consts::TAU;
                let rx = px + (ang.cos() * rad as f32).round() as i32;
                let rz = pz + (ang.sin() * rad as f32).round() as i32;
                put_px(&mut img.data, rx, rz, if wave == 0 { bright } else { col });
            }
        }
        // Flashing center crosshair
        if ((ping.age * 8.0) as i32) % 2 == 0 {
            for d in -3..=3 {
                put_px(&mut img.data, px + d, pz, bright);
                put_px(&mut img.data, px, pz + d, bright);
            }
        }
    }

    // 5. White tactical camera viewport rectangle on the minimap.
    let (cx, cz) = to_px(cam.focus.x, cam.focus.y);
    let half_w = ((cam.distance / map_f) * n as f32 * 0.55).clamp(3.0, (n / 2) as f32) as i32;
    let half_h = (half_w * 2 / 3).max(2);
    let white = [235, 245, 255, 255];
    for x in (cx - half_w)..=(cx + half_w) {
        put_px(&mut img.data, x, cz - half_h, white);
        put_px(&mut img.data, x, cz + half_h, white);
    }
    for z in (cz - half_h)..=(cz + half_h) {
        put_px(&mut img.data, cx - half_w, z, white);
        put_px(&mut img.data, cx + half_w, z, white);
    }
}
