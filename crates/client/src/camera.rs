use crate::lobby::LobbyState;
use crate::pause_menu::PauseMenuState;
use crate::render::SimRunner;
use bevy::core_pipeline::bloom::Bloom;
use bevy::core_pipeline::fxaa::Fxaa;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::mouse::{MouseMotion, MouseWheel};
use bevy::pbr::{
    DistanceFog, FogFalloff, ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::prelude::*;
use sim_core::{TerrainMap, DEFAULT_MAP_SIZE_M, WATER_LEVEL_M_F32};

/// SupCom-style smooth logarithmic Strategic Zoom camera.
#[derive(Component)]
pub struct StrategicCamera {
    /// Ground-plane focus point (X, Z) in meters.
    pub focus: Vec2,
    /// Smoothed ground elevation beneath `focus`.
    pub focus_y: f32,
    /// Current camera distance from `focus` in meters.
    pub distance: f32,
    /// Target camera distance for smooth exponential zoom damping.
    pub target_distance: f32,
    /// Remaining smooth pan offset queued by zooming toward the cursor (damped in lockstep with distance).
    pub zoom_focus_pull: Vec2,
    /// Orbit yaw around Y axis in radians.
    pub yaw: f32,
    /// Damped explosion screen-shake trauma (`0.0..=1.0`).
    pub shake_trauma: f32,
    /// Running oscillator clock for crisp explosion shake.
    pub shake_time: f32,
    /// Saved tactical camera bookmarks (`Shift+Alt+1..4` save, `Alt+1..4` jump).
    pub bookmarks: [Option<(Vec2, f32, f32)>; 4],
}

impl Default for StrategicCamera {
    fn default() -> Self {
        Self {
            // Focus right onto Player 1's NW corner base plateau on the 10.24 km 4-player island.
            focus: Vec2::new(1720.0, 1720.0),
            focus_y: 32.0,
            distance: 560.0,
            target_distance: 560.0,
            zoom_focus_pull: Vec2::ZERO,
            yaw: 0.0,
            shake_trauma: 0.0,
            shake_time: 0.0,
            bookmarks: [None; 4],
        }
    }
}

impl StrategicCamera {
    pub const MIN_DIST: f32 = 45.0;
    pub const MAX_DIST: f32 = 14_800.0;
    /// Altitude above which 3D unit meshes swap to crisp strategic icons.
    pub const ICON_LOD_DISTANCE: f32 = 1550.0;

    /// Compute pitch angle (radians from horizontal) that tilts naturally toward top-down in orbit.
    pub fn pitch(&self) -> f32 {
        let t = ((self.distance.ln() - Self::MIN_DIST.ln())
            / (Self::MAX_DIST.ln() - Self::MIN_DIST.ln()))
        .clamp(0.0, 1.0);
        let deg = 38.0 + t * 46.0;
        deg.to_radians()
    }

    /// Inject subtle distance-attenuated explosion rumble (`strength` ~ 0.10 for shells, 0.55 for ACU nuke).
    pub fn add_shake(&mut self, world_pos: Vec3, strength: f32) {
        let d = Vec2::new(world_pos.x - self.focus.x, world_pos.z - self.focus.y).length();
        let reach = (self.distance * 1.25).max(460.0);
        let atten = (1.0 - d / reach).clamp(0.0, 1.0);
        if atten > 0.04 {
            let cap = if strength >= 0.45 { 0.72 } else { 0.34 };
            self.shake_trauma = (self.shake_trauma + strength * atten * atten).min(cap);
        }
    }

    pub fn compute_transform(&self) -> Transform {
        let pitch = self.pitch();
        let horiz = self.distance * pitch.cos();
        let height = self.distance * pitch.sin();

        let shake = self.shake_trauma * self.shake_trauma;
        let amp = shake * (self.distance * 0.0032).clamp(0.28, 2.8);
        let jitter = Vec3::new(
            (self.shake_time * 1.13).sin() * amp,
            (self.shake_time * 1.71 + 1.2).cos() * amp * 0.55,
            (self.shake_time * 1.37 + 2.4).sin() * amp,
        );

        let offset = Vec3::new(self.yaw.sin() * horiz, height, self.yaw.cos() * horiz);
        let target = Vec3::new(self.focus.x, self.focus_y, self.focus.y) + jitter * 0.25;
        Transform::from_translation(target + offset + jitter).looking_at(target, Vec3::Y)
    }
}

/// Raycast the cursor onto the 3D heightmap terrain surface (raymarch + binary refinement).
pub fn cursor_to_terrain(
    window: &Window,
    camera: &Camera,
    cam_transform: &GlobalTransform,
    terrain: &TerrainMap,
) -> Option<Vec3> {
    let cursor = window.cursor_position()?;
    let ray = camera.viewport_to_world(cam_transform, cursor).ok()?;
    let dir = ray.direction.as_vec3();
    if dir.y >= -0.001 {
        return None;
    }

    // Estimate rough intersection range between max elevation (~240 m) and y = 0.
    let t_top = ((240.0 - ray.origin.y) / dir.y).max(0.0);
    let t_bot = ((0.0 - ray.origin.y) / dir.y).max(t_top + 1.0);

    let steps = 48;
    let dt = (t_bot - t_top) / steps as f32;
    let mut prev_t = t_top;
    for i in 1..=steps {
        let cur_t = t_top + dt * i as f32;
        let p = ray.get_point(cur_t);
        let h = terrain.sample_height_f32(p.x, p.z).max(WATER_LEVEL_M_F32);
        if p.y <= h {
            // Binary search refine between `prev_t` and `cur_t`.
            let mut lo = prev_t;
            let mut hi = cur_t;
            for _ in 0..8 {
                let mid = 0.5 * (lo + hi);
                let mp = ray.get_point(mid);
                if mp.y <= terrain.sample_height_f32(mp.x, mp.z).max(WATER_LEVEL_M_F32) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let hit = ray.get_point(0.5 * (lo + hi));
            let hit_y = terrain.sample_height_f32(hit.x, hit.z).max(WATER_LEVEL_M_F32);
            return Some(Vec3::new(hit.x, hit_y, hit.z));
        }
        prev_t = cur_t;
    }

    // Fallback to flat plane at base elevation.
    let t = ray.intersect_plane(Vec3::new(0.0, 30.0, 0.0), InfinitePlane3d::new(Vec3::Y))?;
    let p = ray.get_point(t);
    Some(Vec3::new(
        p.x,
        terrain.sample_height_f32(p.x, p.z).max(WATER_LEVEL_M_F32),
        p.z,
    ))
}

pub fn spawn_camera(mut commands: Commands) {
    let cam = StrategicCamera::default();
    let transform = cam.compute_transform();
    commands.spawn((
        Camera3d::default(),
        Camera {
            hdr: true,
            ..default()
        },
        // SSAO requires Msaa::Off; pair with FXAA for crisp anti-aliased edges + contact shadows!
        Msaa::Off,
        Fxaa::default(),
        ScreenSpaceAmbientOcclusion {
            quality_level: ScreenSpaceAmbientOcclusionQualityLevel::High,
            constant_object_thickness: 1.8,
        },
        Tonemapping::TonyMcMapface,
        Bloom {
            intensity: 0.26,
            low_frequency_boost: 0.58,
            low_frequency_boost_curvature: 0.85,
            high_pass_frequency: 0.88,
            ..Bloom::NATURAL
        },
        DistanceFog {
            color: Color::srgb(0.32, 0.40, 0.50),
            falloff: FogFalloff::Linear {
                start: 3800.0,
                end: 26_000.0,
            },
            ..default()
        },
        Projection::Perspective(PerspectiveProjection {
            fov: 45.0_f32.to_radians(),
            near: 2.5,
            far: 58_000.0,
            ..default()
        }),
        transform,
        cam,
    ));
}

pub fn update_strategic_camera(
    time: Res<Time>,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mut scroll_evr: EventReader<MouseWheel>,
    mut motion_evr: EventReader<MouseMotion>,
    windows: Query<&Window>,
    runner: Res<SimRunner>,
    mut cam_q: Query<(&mut StrategicCamera, &mut Transform, &Camera, &GlobalTransform)>,
) {
    if lobby.in_lobby || pause.open {
        scroll_evr.clear();
        motion_evr.clear();
        return;
    }
    let Ok((mut rig, mut transform, camera, global_tf)) = cam_q.get_single_mut() else {
        return;
    };
    let dt = time.delta_secs();
    let window = windows.get_single().ok();
    let terrain = &runner.world.terrain;

    let pre_cursor = window.and_then(|w| cursor_to_terrain(w, camera, global_tf, terrain));

    // Logarithmic scroll zoom with smooth cursor-targeted focus easing (zero jumping!).
    let mut scroll_delta = 0.0f32;
    for ev in scroll_evr.read() {
        scroll_delta += ev.y;
    }
    if scroll_delta.abs() > 0.0 {
        let old_target = rig.target_distance;
        let factor = 0.84_f32.powf(scroll_delta);
        rig.target_distance =
            (rig.target_distance * factor).clamp(StrategicCamera::MIN_DIST, StrategicCamera::MAX_DIST);
        let actual_factor = rig.target_distance / old_target.max(1.0);

        if scroll_delta > 0.0 && actual_factor < 0.999 {
            if let Some(hit) = pre_cursor {
                let pull = (1.0 - actual_factor).clamp(0.0, 0.35);
                let cursor_xz = Vec2::new(hit.x, hit.z);
                let cur_target = rig.focus + rig.zoom_focus_pull;
                let new_target = cur_target.lerp(cursor_xz, pull);
                rig.zoom_focus_pull = new_target - rig.focus;
            }
        } else if scroll_delta < 0.0 {
            rig.zoom_focus_pull = Vec2::ZERO;
        }
    }

    let lerp_rate = 1.0 - (-14.0 * dt).exp();
    rig.distance += (rig.target_distance - rig.distance) * lerp_rate;
    if rig.zoom_focus_pull.length_squared() > 0.001 {
        let step = rig.zoom_focus_pull * lerp_rate;
        rig.focus += step;
        rig.zoom_focus_pull -= step;
    } else {
        rig.zoom_focus_pull = Vec2::ZERO;
    }

    // Keyboard rotation (Q/E).
    let rot_speed = 1.6;
    if keys.pressed(KeyCode::KeyQ) {
        rig.yaw -= rot_speed * dt;
    }
    if keys.pressed(KeyCode::KeyE) {
        rig.yaw += rot_speed * dt;
    }

    // Reset camera to full 10.24 km map overview (Home).
    if keys.just_pressed(KeyCode::Home) {
        let half = DEFAULT_MAP_SIZE_M as f32 * 0.5;
        rig.focus = Vec2::new(half, half);
        rig.zoom_focus_pull = Vec2::ZERO;
        rig.target_distance = 10_600.0;
        rig.yaw = 0.0;
    }

    // Keyboard pan scaled by altitude (avoid panning while Ctrl+A is pressed).
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let mut move_dir = Vec2::ZERO;
    if !ctrl {
        if keys.pressed(KeyCode::KeyW) || keys.pressed(KeyCode::ArrowUp) {
            move_dir.y -= 1.0;
        }
        if keys.pressed(KeyCode::KeyS) || keys.pressed(KeyCode::ArrowDown) {
            move_dir.y += 1.0;
        }
        if keys.pressed(KeyCode::KeyA) || keys.pressed(KeyCode::ArrowLeft) {
            move_dir.x -= 1.0;
        }
        if keys.pressed(KeyCode::KeyD) || keys.pressed(KeyCode::ArrowRight) {
            move_dir.x += 1.0;
        }
    }

    let forward = Vec2::new(-rig.yaw.sin(), -rig.yaw.cos());
    let right = Vec2::new(rig.yaw.cos(), -rig.yaw.sin());

    if move_dir.length_squared() > 0.0 {
        let dir = move_dir.normalize();
        let pan_speed = rig.distance * 0.85;
        let world_delta = (right * dir.x - forward * dir.y) * pan_speed * dt;
        rig.focus += world_delta;
        rig.zoom_focus_pull = Vec2::ZERO;
    }

    // Middle-mouse drag panning.
    let mut drag = Vec2::ZERO;
    for ev in motion_evr.read() {
        drag += ev.delta;
    }
    if mouse_buttons.pressed(MouseButton::Middle) && drag.length_squared() > 0.0 {
        let drag_scale = rig.distance * 0.0014;
        rig.focus += (-right * drag.x - forward * drag.y) * drag_scale;
        rig.zoom_focus_pull = Vec2::ZERO;
    }

    let max_coord = DEFAULT_MAP_SIZE_M as f32;
    rig.focus.x = rig.focus.x.clamp(-200.0, max_coord + 200.0);
    rig.focus.y = rig.focus.y.clamp(-200.0, max_coord + 200.0);

    // Decay explosion camera shake smoothly and track terrain elevation under focus.
    rig.shake_trauma = (rig.shake_trauma - dt * 3.6).max(0.0);
    rig.shake_time += dt * 28.0;
    let target_y = terrain.sample_height_f32(rig.focus.x, rig.focus.y);
    rig.focus_y += (target_y - rig.focus_y) * (1.0 - (-10.0 * dt).exp());

    *transform = rig.compute_transform();
}
