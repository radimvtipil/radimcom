use crate::audio::{AudioEngine, SfxKind};
use crate::camera::{cursor_to_terrain, StrategicCamera};
use crate::economy_ui::BuildPlacementState;
use crate::lobby::LobbyState;
use crate::minimap::MinimapState;
use crate::pause_menu::PauseMenuState;
use crate::render::SimRunner;
use bevy::prelude::*;
use sim_core::{EntityId, IntelState, UnitKind, DEFAULT_MAP_SIZE_M, SIM_HZ};
use std::collections::HashSet;

const DRAG_THRESHOLD_PX: f32 = 6.0;
const RMB_FORMATION_DRAG_PX: f32 = 18.0;
const DOUBLE_CLICK_SECS: f32 = 0.35;

/// Active targeted SupCom tactical command mode (click LMB in world to execute, RMB/Esc to cancel).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum CommandMode {
    #[default]
    None,
    AttackMove,
    Patrol,
    Guard,
    LoadTransport,
    UnloadTransport,
    FerryTransport,
    Overcharge,
    LaunchNuke,
}

impl CommandMode {
    pub fn prompt(self) -> &'static str {
        match self {
            Self::None => "",
            Self::AttackMove => "ATTACK-MOVE [LMB target, Shift=Chain, RMB=Cancel]",
            Self::Patrol => "PATROL [LMB waypoint, Shift=Loop, RMB=Cancel]",
            Self::Guard => "GUARD / ESCORT [LMB friendly unit/structure, RMB=Cancel]",
            Self::LoadTransport => "LOAD TRANSPORT [LMB friendly Courier or land unit, RMB=Cancel]",
            Self::UnloadTransport => "UNLOAD DROP-ZONE [LMB dry landing zone, RMB=Cancel]",
            Self::FerryTransport => "AUTO-FERRY AIR-BRIDGE [LMB drop zone (starts at transport pos), RMB=Cancel]",
            Self::Overcharge => "ACU OVERCHARGE (1500E • 800 DMG SPLASH) [LMB target/ground, RMB=Cancel]",
            Self::LaunchNuke => "STRATEGIC NUCLEAR LAUNCH (420m BLAST!) [LMB anywhere on map, RMB=Cancel]",
        }
    }
}

/// Tracks selected Team 0 units, box-drag, right-drag line formations, command modes & control groups.
#[derive(Resource, Default)]
pub struct SelectionState {
    pub selected: HashSet<EntityId>,
    pub command_mode: CommandMode,
    pub drag_start: Option<Vec2>,
    pub drag_current: Option<Vec2>,
    pub is_box_dragging: bool,
    pub last_click_time: f32,
    pub last_click_kind: Option<UnitKind>,
    pub waypoint_cache: Vec<([f32; 3], Vec<([f32; 3], u8)>)>,

    // Right-click drag line formation state.
    pub rmb_drag_screen: Option<Vec2>,
    pub rmb_drag_start_world: Option<Vec3>,
    pub rmb_drag_cur_world: Option<Vec3>,
    pub is_rmb_formation_drag: bool,

    // Control groups 1..=9, double-tap camera jump, idle engineer & idle factory cycling.
    pub control_groups: [Vec<EntityId>; 9],
    pub last_group_tap: (usize, f32),
    pub idle_eng_cursor: usize,
    pub idle_fac_cursor: usize,
    pub last_acu_tap: f32,
    /// Live ground cursor coordinate while aiming a Strategic Nuclear Missile (`[N]`).
    pub nuke_cursor_world: Option<Vec3>,
    /// Live ground cursor coordinate while aiming an Air Transport Auto-Ferry route (`[Y]`).
    pub ferry_cursor_world: Option<Vec3>,
}

#[derive(Component)]
pub struct SelectionBoxNode;

pub fn setup_selection_ui(mut commands: Commands) {
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Px(0.0),
            height: Val::Px(0.0),
            border: UiRect::all(Val::Px(1.5)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.18, 0.78, 1.0, 0.14)),
        BorderColor(Color::srgba(0.35, 0.92, 1.0, 0.92)),
        Visibility::Hidden,
        SelectionBoxNode,
    ));
}

/// Handle selection, SupCom QoL hotkeys (Idle Engineer, ACU, Control Groups, Center), and orders.
pub fn handle_selection_and_orders(
    time: Res<Time>,
    lobby: Res<LobbyState>,
    pause: Res<PauseMenuState>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window>,
    mut cam_q: Query<(&mut StrategicCamera, &Camera, &GlobalTransform)>,
    build_state: Res<BuildPlacementState>,
    minimap: Res<MinimapState>,
    mut audio: ResMut<AudioEngine>,
    mut runner: ResMut<SimRunner>,
    mut sel: ResMut<SelectionState>,
) {
    if lobby.in_lobby || pause.open || runner.spectator || runner.is_replay_mode() {
        if !pause.open {
            sel.selected.clear();
        }
        sel.command_mode = CommandMode::None;
        sel.drag_start = None;
        sel.is_box_dragging = false;
        sel.rmb_drag_screen = None;
        sel.is_rmb_formation_drag = false;
        return;
    }
    let (Ok(window), Ok((mut rig, camera, global_tf))) =
        (windows.get_single(), cam_q.get_single_mut())
    else {
        return;
    };

    // Prune destroyed units from the selection set.
    let live: HashSet<EntityId> = runner.snapshot.iter().map(|u| u.id).collect();
    sel.selected.retain(|id| live.contains(id));

    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    // --- SupCom Veteran QoL Hotkeys ---
    // 1. Tab or Period (`.`): Select & cycle Idle Engineers (T1/T2/T3 Engineers & SACUs, highest tier first; Shift = all!).
    if keys.just_pressed(KeyCode::Tab) || keys.just_pressed(KeyCode::Period) {
        let mut idle_engs: Vec<(u8, EntityId, Vec2)> = Vec::new();
        for i in 0..runner.world.ids.len() {
            let k = runner.world.kinds[i];
            if runner.world.teams[i] == 0
                && matches!(
                    k,
                    UnitKind::Engineer
                        | UnitKind::T2Engineer
                        | UnitKind::T3Engineer
                        | UnitKind::Sacu
                )
                && runner.world.orders[i].is_empty()
            {
                let p = runner.world.pos[i];
                idle_engs.push((
                    k.tech_level(),
                    runner.world.ids[i],
                    Vec2::new(p.x.to_f32(), p.z.to_f32()),
                ));
            }
        }
        idle_engs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        if !idle_engs.is_empty() {
            sel.selected.clear();
            if shift {
                for &(_, id, _) in &idle_engs {
                    sel.selected.insert(id);
                }
                rig.focus = idle_engs[0].2;
            } else {
                let pick = sel.idle_eng_cursor % idle_engs.len();
                sel.idle_eng_cursor = sel.idle_eng_cursor.wrapping_add(1);
                sel.selected.insert(idle_engs[pick].1);
                rig.focus = idle_engs[pick].2;
            }
        }
    }

    // 2. Comma (`,`): Select ACU (double-tap jumps camera straight to ACU!).
    if keys.just_pressed(KeyCode::Comma) {
        if let Some(acu) = runner
            .snapshot
            .iter()
            .find(|u| u.team == 0 && u.kind == UnitKind::Acu)
        {
            sel.selected.clear();
            sel.selected.insert(acu.id);
            let now = time.elapsed_secs();
            if now - sel.last_acu_tap <= 0.45 {
                rig.focus = Vec2::new(acu.pos[0], acu.pos[2]);
            }
            sel.last_acu_tap = now;
        }
    }

    // 3. `C`: Center camera on current selection.
    if keys.just_pressed(KeyCode::KeyC) && !sel.selected.is_empty() {
        let mut sum = Vec2::ZERO;
        let mut count = 0.0f32;
        for u in &runner.snapshot {
            if sel.selected.contains(&u.id) {
                sum += Vec2::new(u.pos[0], u.pos[2]);
                count += 1.0;
            }
        }
        if count > 0.0 {
            rig.focus = sum / count;
        }
    }

    // 4. F4: Select & cycle Idle Completed Factories (Shift+F4 = all idle factories!).
    if keys.just_pressed(KeyCode::F4) {
        let mut idle_facs: Vec<(EntityId, Vec2)> = Vec::new();
        for i in 0..runner.world.ids.len() {
            if runner.world.teams[i] == 0
                && runner.world.kinds[i].is_factory()
                && runner.world.build_progress[i] >= sim_core::Fx::ONE
                && runner.world.factory_queue[i].is_empty()
            {
                let p = runner.world.pos[i];
                idle_facs.push((runner.world.ids[i], Vec2::new(p.x.to_f32(), p.z.to_f32())));
            }
        }
        if !idle_facs.is_empty() {
            sel.selected.clear();
            sel.command_mode = CommandMode::None;
            if shift {
                for &(id, _) in &idle_facs {
                    sel.selected.insert(id);
                }
                rig.focus = idle_facs[0].1;
            } else {
                let pick = sel.idle_fac_cursor % idle_facs.len();
                sel.idle_fac_cursor = sel.idle_fac_cursor.wrapping_add(1);
                sel.selected.insert(idle_facs[pick].0);
                rig.focus = idle_facs[pick].1;
            }
        }
    }

    // 5. Camera Bookmarks (`Shift+Alt+1..4` saves; `Alt+1..4` jumps) & Control Groups (`Ctrl+1..9` saves; `1..9` recalls).
    let bm_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
    ];
    for (slot, &key) in bm_keys.iter().enumerate() {
        if alt && keys.just_pressed(key) {
            if shift {
                rig.bookmarks[slot] = Some((rig.focus, rig.target_distance, rig.yaw));
                runner.replay_saved_msg = Some(format!(
                    "Camera Bookmark #{} saved (Alt+{} to jump)",
                    slot + 1,
                    slot + 1
                ));
                audio.play_order_confirm(runner.world.factions[0]);
            } else if let Some((bm_focus, bm_dist, bm_yaw)) = rig.bookmarks[slot] {
                rig.focus = bm_focus;
                rig.target_distance = bm_dist;
                rig.distance = bm_dist;
                rig.zoom_focus_pull = Vec2::ZERO;
                rig.yaw = bm_yaw;
                audio.play_ui(SfxKind::UiClick, 0.26);
            }
        }
    }

    let has_builder_or_factory = runner.snapshot.iter().any(|u| {
        u.team == 0
            && sel.selected.contains(&u.id)
            && (u.kind.is_builder() || u.kind.is_factory())
    });
    let cg_keys = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];
    for (slot, &key) in cg_keys.iter().enumerate() {
        if alt {
            continue;
        }
        if ctrl && keys.just_pressed(key) {
            sel.control_groups[slot] = sel.selected.iter().copied().collect();
        } else if !ctrl && !has_builder_or_factory && keys.just_pressed(key) {
            let group: Vec<EntityId> = sel.control_groups[slot]
                .iter()
                .copied()
                .filter(|id| live.contains(id))
                .collect();
            if !group.is_empty() {
                sel.selected.clear();
                sel.command_mode = CommandMode::None;
                for id in &group {
                    sel.selected.insert(*id);
                }
                let now = time.elapsed_secs();
                if sel.last_group_tap.0 == slot && (now - sel.last_group_tap.1) <= 0.45 {
                    let mut sum = Vec2::ZERO;
                    let mut cnt = 0.0f32;
                    for u in &runner.snapshot {
                        if sel.selected.contains(&u.id) {
                            sum += Vec2::new(u.pos[0], u.pos[2]);
                            cnt += 1.0;
                        }
                    }
                    if cnt > 0.0 {
                        rig.focus = sum / cnt;
                    }
                }
                sel.last_group_tap = (slot, now);
            }
        }
    }

    // 6. Domain & Role Quick Selectors (Ctrl+A=All Mobile, Ctrl+L=Land, Ctrl+K=Air, Ctrl+N=Naval, Ctrl+B=Factories).
    if ctrl && keys.just_pressed(KeyCode::KeyA) {
        sel.selected.clear();
        sel.command_mode = CommandMode::None;
        for u in &runner.snapshot {
            if u.team == 0 && !u.kind.blueprint().is_structure {
                sel.selected.insert(u.id);
            }
        }
    } else if ctrl && keys.just_pressed(KeyCode::KeyL) {
        sel.selected.clear();
        sel.command_mode = CommandMode::None;
        for u in &runner.snapshot {
            if u.team == 0 && !u.kind.blueprint().is_structure && !u.kind.is_air() && !u.kind.is_naval() && !u.kind.is_builder() {
                sel.selected.insert(u.id);
            }
        }
    } else if ctrl && keys.just_pressed(KeyCode::KeyK) {
        sel.selected.clear();
        sel.command_mode = CommandMode::None;
        for u in &runner.snapshot {
            if u.team == 0 && u.kind.is_air() {
                sel.selected.insert(u.id);
            }
        }
    } else if ctrl && keys.just_pressed(KeyCode::KeyN) {
        sel.selected.clear();
        sel.command_mode = CommandMode::None;
        for u in &runner.snapshot {
            if u.team == 0 && u.kind.is_naval() && !u.kind.blueprint().is_structure {
                sel.selected.insert(u.id);
            }
        }
    } else if ctrl && keys.just_pressed(KeyCode::KeyB) {
        sel.selected.clear();
        sel.command_mode = CommandMode::None;
        for u in &runner.snapshot {
            if u.team == 0 && u.kind.is_factory() {
                sel.selected.insert(u.id);
            }
        }
    }

    // 7. Tactical Command Mode Hotkeys: F=Attack-Move, P=Patrol, G=Guard, L=Load, U=Unload, Y=Auto-Ferry, X=Stop.
    if sel.selected.is_empty()
        || build_state.placing_kind.is_some()
        || build_state.placing_template.is_some()
        || keys.just_pressed(KeyCode::Escape)
    {
        sel.command_mode = CommandMode::None;
    } else if !ctrl {
        let has_mobile = runner
            .snapshot
            .iter()
            .any(|u| u.team == 0 && sel.selected.contains(&u.id) && !u.kind.blueprint().is_structure);
        let has_transport = runner
            .snapshot
            .iter()
            .any(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transport());
        let has_transportable = runner
            .snapshot
            .iter()
            .any(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transportable());
        let has_acu = runner
            .snapshot
            .iter()
            .any(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Acu);
        let has_nuke_silo = runner.snapshot.iter().any(|u| {
            u.team == 0
                && sel.selected.contains(&u.id)
                && matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss)
                && u.build_progress >= 0.999
                && u.nuke_stock > 0
        });

        if has_nuke_silo && keys.just_pressed(KeyCode::KeyN) {
            sel.command_mode = CommandMode::LaunchNuke;
        } else if has_acu && keys.just_pressed(KeyCode::KeyO) {
            sel.command_mode = CommandMode::Overcharge;
        } else if has_mobile && keys.just_pressed(KeyCode::KeyF) {
            sel.command_mode = CommandMode::AttackMove;
        } else if has_mobile && keys.just_pressed(KeyCode::KeyP) {
            sel.command_mode = CommandMode::Patrol;
        } else if has_mobile && keys.just_pressed(KeyCode::KeyG) {
            sel.command_mode = CommandMode::Guard;
        } else if (has_transport || has_transportable) && keys.just_pressed(KeyCode::KeyL) {
            sel.command_mode = CommandMode::LoadTransport;
        } else if has_transport && keys.just_pressed(KeyCode::KeyU) {
            sel.command_mode = CommandMode::UnloadTransport;
        } else if has_transport && keys.just_pressed(KeyCode::KeyY) {
            sel.command_mode = CommandMode::FerryTransport;
        }
    }

    // X or Backspace: halt/stop selected units.
    if (keys.just_pressed(KeyCode::KeyX) || keys.just_pressed(KeyCode::Backspace))
        && !sel.selected.is_empty()
    {
        let units: Vec<EntityId> = sel.selected.iter().copied().collect();
        runner.issue_stop(units);
        sel.command_mode = CommandMode::None;
    }

    // While placing a building/template ghost or clicking UI/minimap, don't hijack world selection or RMB orders.
    if build_state.placing_kind.is_some()
        || build_state.placing_template.is_some()
        || build_state.pointer_over_hud
        || minimap.is_hovered
    {
        sel.drag_start = None;
        sel.is_box_dragging = false;
        sel.rmb_drag_screen = None;
        sel.is_rmb_formation_drag = false;
        return;
    }

    // Track ground cursor coordinate for live Strategic Nuke & Auto-Ferry route previews!
    if sel.command_mode == CommandMode::LaunchNuke {
        sel.nuke_cursor_world = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain);
    } else {
        sel.nuke_cursor_world = None;
    }
    if sel.command_mode == CommandMode::FerryTransport {
        sel.ferry_cursor_world = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain);
    } else {
        sel.ferry_cursor_world = None;
    }

    // --- Active Command Mode Click Execution (LMB executes mode, RMB cancels!) ---
    if sel.command_mode != CommandMode::None {
        if mouse_buttons.just_pressed(MouseButton::Right) {
            sel.command_mode = CommandMode::None;
            return;
        }
        if mouse_buttons.just_pressed(MouseButton::Left) {
            let mode = sel.command_mode;
            let cursor = window.cursor_position();
            let mobile: Vec<EntityId> = runner
                .snapshot
                .iter()
                .filter(|u| u.team == 0 && sel.selected.contains(&u.id) && !u.kind.blueprint().is_structure)
                .map(|u| u.id)
                .collect();
            let transports: Vec<EntityId> = runner
                .snapshot
                .iter()
                .filter(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transport())
                .map(|u| u.id)
                .collect();
            let transportables: Vec<EntityId> = runner
                .snapshot
                .iter()
                .filter(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transportable())
                .map(|u| u.id)
                .collect();

            match mode {
                CommandMode::AttackMove => {
                    if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                        let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                        let dest = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                        if !mobile.is_empty() {
                            runner.issue_attack_move(mobile, dest, shift);
                            audio.play_order_confirm(runner.world.factions[0]);
                        }
                    }
                }
                CommandMode::Patrol => {
                    if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                        let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                        let dest = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                        if !mobile.is_empty() {
                            runner.issue_patrol(mobile, dest, shift);
                            audio.play_order_confirm(runner.world.factions[0]);
                        }
                    }
                }
                CommandMode::Guard => {
                    if let Some(cpos) = cursor {
                        let mut best_ally: Option<(EntityId, f32)> = None;
                        for u in &runner.snapshot {
                            if !runner.world.are_allies(0, u.team) || sel.selected.contains(&u.id) {
                                continue;
                            }
                            let wp = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
                            if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                                let d = vp.distance(cpos);
                                if d <= 32.0 && best_ally.map_or(true, |b| d < b.1) {
                                    best_ally = Some((u.id, d));
                                }
                            }
                        }
                        if let Some((target_id, _)) = best_ally {
                            if !mobile.is_empty() {
                                runner.issue_guard(mobile, target_id, shift);
                                audio.play_order_confirm(runner.world.factions[0]);
                            }
                        }
                    }
                }
                CommandMode::LoadTransport => {
                    if let Some(cpos) = cursor {
                        if !transportables.is_empty() {
                            let mut best_tr: Option<(EntityId, f32)> = None;
                            for u in &runner.snapshot {
                                if u.team != 0 || !u.kind.is_transport() {
                                    continue;
                                }
                                let wp = Vec3::new(u.pos[0], u.pos[1] + 4.0, u.pos[2]);
                                if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                                    let d = vp.distance(cpos);
                                    if d <= 36.0 && best_tr.map_or(true, |b| d < b.1) {
                                        best_tr = Some((u.id, d));
                                    }
                                }
                            }
                            if let Some((tr_id, _)) = best_tr {
                                runner.issue_load_transport(tr_id, transportables, shift);
                                audio.play_ui(SfxKind::UiClick, 0.34);
                            }
                        } else if let Some(&tr_id) = transports.first() {
                            let mut best_pass: Option<(EntityId, f32)> = None;
                            for u in &runner.snapshot {
                                if u.team != 0 || !u.kind.is_transportable() {
                                    continue;
                                }
                                let wp = Vec3::new(u.pos[0], u.pos[1] + 4.0, u.pos[2]);
                                if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                                    let d = vp.distance(cpos);
                                    if d <= 34.0 && best_pass.map_or(true, |b| d < b.1) {
                                        best_pass = Some((u.id, d));
                                    }
                                }
                            }
                            if let Some((pass_id, _)) = best_pass {
                                runner.issue_load_transport(tr_id, vec![pass_id], shift);
                                audio.play_ui(SfxKind::UiClick, 0.34);
                            }
                        }
                    }
                }
                CommandMode::UnloadTransport => {
                    if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                        let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                        let dest = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                        if !transports.is_empty() {
                            runner.issue_unload_transports(transports, dest, shift);
                            audio.play_ui(SfxKind::UiClick, 0.34);
                        }
                    }
                }
                CommandMode::FerryTransport => {
                    if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                        let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                        let drop = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                        if !transports.is_empty() {
                            let mut sum = Vec2::ZERO;
                            let mut cnt = 0.0f32;
                            for u in &runner.snapshot {
                                if transports.contains(&u.id) {
                                    sum += Vec2::new(u.pos[0], u.pos[2]);
                                    cnt += 1.0;
                                }
                            }
                            let pickup = if cnt > 0.0 {
                                Vec2::new((sum.x / cnt).clamp(20.0, max_c), (sum.y / cnt).clamp(20.0, max_c))
                            } else {
                                drop
                            };
                            runner.issue_ferry_transports(transports, pickup, drop);
                            audio.play_ui(SfxKind::UiClick, 0.40);
                        }
                    }
                }
                CommandMode::Overcharge => {
                    if let Some(acu_id) = runner
                        .snapshot
                        .iter()
                        .find(|u| u.team == 0 && sel.selected.contains(&u.id) && u.kind == UnitKind::Acu)
                        .map(|u| u.id)
                    {
                        let mut target_ent: Option<(EntityId, Vec2)> = None;
                        if let Some(cpos) = cursor {
                            let mut best_d = 32.0f32;
                            for u in &runner.snapshot {
                                if runner.world.are_allies(0, u.team) || u.kind.is_air() || u.kind.is_submerged() {
                                    continue;
                                }
                                if runner.fog_enabled && u.intel == IntelState::Hidden {
                                    continue;
                                }
                                let wp = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
                                if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                                    let d = vp.distance(cpos);
                                    if d < best_d {
                                        best_d = d;
                                        target_ent = Some((u.id, Vec2::new(u.pos[0], u.pos[2])));
                                    }
                                }
                            }
                        }
                        if let Some((tid, tpos)) = target_ent {
                            runner.issue_overcharge(acu_id, tpos, Some(tid));
                            audio.play_ui(SfxKind::UiClick, 0.42);
                        } else if let Some(hit) =
                            cursor_to_terrain(window, camera, global_tf, &runner.world.terrain)
                        {
                            let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                            let dest = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                            runner.issue_overcharge(acu_id, dest, None);
                            audio.play_ui(SfxKind::UiClick, 0.42);
                        }
                    }
                }
                CommandMode::LaunchNuke => {
                    if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                        let silos: Vec<EntityId> = runner
                            .snapshot
                            .iter()
                            .filter(|u| {
                                u.team == 0
                                    && sel.selected.contains(&u.id)
                                    && matches!(u.kind, UnitKind::NukeSilo | UnitKind::YolonaOss)
                                    && u.build_progress >= 0.999
                                    && u.nuke_stock > 0
                            })
                            .map(|u| u.id)
                            .collect();
                        if !silos.is_empty() {
                            let max_c = DEFAULT_MAP_SIZE_M as f32 - 40.0;
                            let dest = Vec2::new(hit.x.clamp(40.0, max_c), hit.z.clamp(40.0, max_c));
                            // Launch 1 missile per click unless Shift is held (Shift launches salvo from all selected silos!).
                            let launch_list = if shift { silos } else { vec![silos[0]] };
                            runner.issue_launch_nuke(launch_list, dest);
                            audio.play_ui(SfxKind::UiClick, 0.55);
                        }
                    }
                }
                CommandMode::None => {}
            }
            if !shift {
                sel.command_mode = CommandMode::None;
            }
            return;
        }
        return;
    }

    // --- Left-mouse selection lifecycle (click vs box-drag) ---
    if mouse_buttons.just_pressed(MouseButton::Left) {
        if let Some(cursor) = window.cursor_position() {
            sel.drag_start = Some(cursor);
            sel.drag_current = Some(cursor);
            sel.is_box_dragging = false;
        }
    }

    if mouse_buttons.pressed(MouseButton::Left) {
        if let (Some(start), Some(cursor)) = (sel.drag_start, window.cursor_position()) {
            sel.drag_current = Some(cursor);
            if start.distance(cursor) > DRAG_THRESHOLD_PX {
                sel.is_box_dragging = true;
            }
        }
    }

    if mouse_buttons.just_released(MouseButton::Left) {
        if let Some(start) = sel.drag_start.take() {
            let end = window.cursor_position().or(sel.drag_current).unwrap_or(start);
            let step_dt = 1.0 / SIM_HZ as f32;
            let alpha = (runner.accumulator / step_dt).clamp(0.0, 1.0);

            if !shift {
                sel.selected.clear();
            }

            if sel.is_box_dragging {
                let min_x = start.x.min(end.x);
                let max_x = start.x.max(end.x);
                let min_y = start.y.min(end.y);
                let max_y = start.y.max(end.y);

                let mut found_mobile = false;
                for u in &runner.snapshot {
                    if u.team != 0 || u.kind.blueprint().is_structure {
                        continue;
                    }
                    let world_pos = Vec3::new(
                        u.prev_pos[0] + (u.pos[0] - u.prev_pos[0]) * alpha,
                        u.prev_pos[1] + (u.pos[1] - u.prev_pos[1]) * alpha + 3.0,
                        u.prev_pos[2] + (u.pos[2] - u.prev_pos[2]) * alpha,
                    );
                    if let Ok(vp) = camera.world_to_viewport(global_tf, world_pos) {
                        if vp.x >= min_x && vp.x <= max_x && vp.y >= min_y && vp.y <= max_y {
                            sel.selected.insert(u.id);
                            found_mobile = true;
                        }
                    }
                }
                if !found_mobile {
                    for u in &runner.snapshot {
                        if u.team != 0 || !u.kind.blueprint().is_structure {
                            continue;
                        }
                        let world_pos = Vec3::new(u.pos[0], u.pos[1] + 4.0, u.pos[2]);
                        if let Ok(vp) = camera.world_to_viewport(global_tf, world_pos) {
                            if vp.x >= min_x && vp.x <= max_x && vp.y >= min_y && vp.y <= max_y {
                                sel.selected.insert(u.id);
                            }
                        }
                    }
                }
            } else {
                let mut best: Option<(EntityId, UnitKind, f32)> = None;
                for u in &runner.snapshot {
                    if u.team != 0 {
                        continue;
                    }
                    let world_pos = Vec3::new(
                        u.prev_pos[0] + (u.pos[0] - u.prev_pos[0]) * alpha,
                        u.prev_pos[1] + (u.pos[1] - u.prev_pos[1]) * alpha + 3.0,
                        u.prev_pos[2] + (u.pos[2] - u.prev_pos[2]) * alpha,
                    );
                    if let Ok(vp) = camera.world_to_viewport(global_tf, world_pos) {
                        let d = vp.distance(end);
                        if d <= 26.0 && best.map_or(true, |b| d < b.2) {
                            best = Some((u.id, u.kind, d));
                        }
                    }
                }

                let now = time.elapsed_secs();
                if let Some((uid, kind, _)) = best {
                    let is_double = sel.last_click_kind == Some(kind)
                        && (now - sel.last_click_time) <= DOUBLE_CLICK_SECS;
                    if is_double {
                        // Double-click selects all friendly units of the same type currently on screen
                        // (hold Ctrl + double-click to select EVERY unit of that type across the whole map!).
                        let win_w = window.width();
                        let win_h = window.height();
                        for u in &runner.snapshot {
                            if u.team == 0 && u.kind == kind {
                                if ctrl {
                                    sel.selected.insert(u.id);
                                } else {
                                    let wp = Vec3::new(u.pos[0], u.pos[1] + 3.0, u.pos[2]);
                                    if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                                        if vp.x >= 0.0
                                            && vp.x <= win_w
                                            && vp.y >= 0.0
                                            && vp.y <= win_h
                                        {
                                            sel.selected.insert(u.id);
                                        }
                                    }
                                }
                            }
                        }
                        sel.selected.insert(uid);
                    } else {
                        sel.selected.insert(uid);
                    }
                    sel.last_click_time = now;
                    sel.last_click_kind = Some(kind);
                } else {
                    sel.last_click_kind = None;
                }
            }
        }
        sel.drag_current = None;
        sel.is_box_dragging = false;
    }

    // --- Right-mouse lifecycle: Click = Context Order, Drag = SupCom Line Formation! ---
    if mouse_buttons.just_pressed(MouseButton::Right) && !sel.selected.is_empty() {
        sel.rmb_drag_screen = window.cursor_position();
        sel.rmb_drag_start_world = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain);
        sel.rmb_drag_cur_world = sel.rmb_drag_start_world;
        sel.is_rmb_formation_drag = false;
    }

    if mouse_buttons.pressed(MouseButton::Right) {
        if let (Some(start_scr), Some(cur_scr)) = (sel.rmb_drag_screen, window.cursor_position()) {
            if start_scr.distance(cur_scr) > RMB_FORMATION_DRAG_PX {
                sel.is_rmb_formation_drag = true;
                sel.rmb_drag_cur_world =
                    cursor_to_terrain(window, camera, global_tf, &runner.world.terrain);
            }
        }
    }

    if mouse_buttons.just_released(MouseButton::Right) && sel.rmb_drag_screen.is_some() {
        let was_formation = sel.is_rmb_formation_drag;
        let start_w = sel.rmb_drag_start_world.take();
        let end_w = sel.rmb_drag_cur_world.take();
        sel.rmb_drag_screen = None;
        sel.is_rmb_formation_drag = false;

        if sel.selected.is_empty() {
            return;
        }

        let mut builders = Vec::new();
        let mut factories = Vec::new();
        let mut mobile = Vec::new();
        for u in &runner.snapshot {
            if u.team == 0 && sel.selected.contains(&u.id) {
                if u.kind.is_builder() {
                    builders.push(u.id);
                }
                if u.kind.is_factory() && u.kind.blueprint().is_structure {
                    factories.push(u.id);
                }
                if !u.kind.blueprint().is_structure {
                    mobile.push(u.id);
                }
            }
        }

        // Case A: SupCom Right-Click + Drag Line Formation!
        if was_formation && !mobile.is_empty() {
            if let (Some(a), Some(b)) = (start_w, end_w) {
                let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                let la = Vec2::new(a.x.clamp(20.0, max_c), a.z.clamp(20.0, max_c));
                let lb = Vec2::new(b.x.clamp(20.0, max_c), b.z.clamp(20.0, max_c));
                runner.issue_move_formation(mobile, la, lb, shift, alt);
                audio.play_order_confirm(runner.world.factions[0]);
                return;
            }
        }

        // Case B: Context Right-Click (Focus-Fire Attack / Assist / Reclaim / Rally / Move).
        let cursor = window.cursor_position();
        let mut handled_context = false;

        if let Some(cpos) = cursor {
            let armed: Vec<EntityId> = runner
                .snapshot
                .iter()
                .filter(|u| u.team == 0 && u.kind.is_armed() && sel.selected.contains(&u.id))
                .map(|u| u.id)
                .collect();
            if !armed.is_empty() {
                let mut best_enemy: Option<(EntityId, f32)> = None;
                for u in &runner.snapshot {
                    if runner.world.are_allies(0, u.team) {
                        continue;
                    }
                    if runner.fog_enabled && u.intel == IntelState::Hidden {
                        continue;
                    }
                    let wp = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
                    if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                        let d = vp.distance(cpos);
                        if d <= 28.0 && best_enemy.map_or(true, |b| d < b.1) {
                            best_enemy = Some((u.id, d));
                        }
                    }
                }
                if let Some((enemy_id, _)) = best_enemy {
                    runner.issue_attack_unit(armed, enemy_id, shift);
                    audio.play_order_confirm(runner.world.factions[0]);
                    handled_context = true;
                }
            }
        }

        // Context RMB onto a friendly Air Transport with selected land units -> board immediately!
        if !handled_context {
            if let Some(cpos) = cursor {
                let transportables: Vec<EntityId> = runner
                    .snapshot
                    .iter()
                    .filter(|u| u.team == 0 && u.kind.is_transportable() && sel.selected.contains(&u.id))
                    .map(|u| u.id)
                    .collect();
                if !transportables.is_empty() {
                    let mut best_tr: Option<(EntityId, f32)> = None;
                    for u in &runner.snapshot {
                        if u.team != 0 || !u.kind.is_transport() || sel.selected.contains(&u.id) {
                            continue;
                        }
                        let wp = Vec3::new(u.pos[0], u.pos[1] + 4.0, u.pos[2]);
                        if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                            let d = vp.distance(cpos);
                            if d <= 34.0 && best_tr.map_or(true, |b| d < b.1) {
                                best_tr = Some((u.id, d));
                            }
                        }
                    }
                    if let Some((tr_id, _)) = best_tr {
                        runner.issue_load_transport(tr_id, transportables, shift);
                        audio.play_ui(SfxKind::UiClick, 0.35);
                        handled_context = true;
                    }
                }
            }
        }

        if !handled_context && !builders.is_empty() {
            if let Some(cpos) = cursor {
                let mut best_assist: Option<(EntityId, f32)> = None;
                for u in &runner.snapshot {
                    if !runner.world.are_allies(0, u.team) || sel.selected.contains(&u.id) {
                        continue;
                    }
                    let assistable = u.build_progress < 0.999
                        || u.upgrade_progress > 0.001
                        || u.hp < u.max_hp - 0.5
                        || u.kind.is_factory()
                        || u.kind.is_builder()
                        || u.kind.silo_ammo_spec().is_some();
                    if !assistable {
                        continue;
                    }
                    let wp = Vec3::new(u.pos[0], u.pos[1] + 5.0, u.pos[2]);
                    if let Ok(vp) = camera.world_to_viewport(global_tf, wp) {
                        let d = vp.distance(cpos);
                        if d <= 28.0 && best_assist.map_or(true, |b| d < b.1) {
                            best_assist = Some((u.id, d));
                        }
                    }
                }

                if let Some((target_id, _)) = best_assist {
                    runner.issue_assist(builders, target_id, shift);
                    audio.play_ui(SfxKind::UiClick, 0.35);
                    handled_context = true;
                } else {
                    let terrain = &runner.world.terrain;
                    let mut best_prop: Option<(u32, f32)> = None;
                    for prop in &runner.world.props {
                        let px = prop.pos.x.to_f32();
                        let pz = prop.pos.z.to_f32();
                        let py = terrain.sample_height_f32(px, pz) + 3.0;
                        if let Ok(vp) = camera.world_to_viewport(global_tf, Vec3::new(px, py, pz)) {
                            let d = vp.distance(cpos);
                            if d <= 24.0 && best_prop.map_or(true, |b| d < b.1) {
                                best_prop = Some((prop.id, d));
                            }
                        }
                    }
                    if let Some((prop_id, _)) = best_prop {
                        runner.issue_reclaim(builders, prop_id, shift);
                        audio.play_ui(SfxKind::UiClick, 0.35);
                        handled_context = true;
                    }
                }
            }
        }

        if !handled_context {
            if let Some(hit) = cursor_to_terrain(window, camera, global_tf, &runner.world.terrain) {
                let max_c = DEFAULT_MAP_SIZE_M as f32 - 20.0;
                let dest = Vec2::new(hit.x.clamp(20.0, max_c), hit.z.clamp(20.0, max_c));
                if !factories.is_empty() {
                    runner.issue_set_factory_rally(factories, dest);
                    audio.play_order_confirm(runner.world.factions[0]);
                }
                if !mobile.is_empty() {
                    if alt {
                        runner.issue_attack_move(mobile, dest, shift);
                    } else {
                        runner.issue_move_units(mobile, dest, shift);
                    }
                    audio.play_order_confirm(runner.world.factions[0]);
                }
            }
        }
    }
}

/// Update the 2D screen-space drag-selection box overlay.
pub fn update_selection_box_ui(
    sel: Res<SelectionState>,
    mut box_q: Query<(&mut Node, &mut Visibility), With<SelectionBoxNode>>,
) {
    let Ok((mut node, mut vis)) = box_q.get_single_mut() else {
        return;
    };
    if let (true, Some(start), Some(cur)) = (sel.is_box_dragging, sel.drag_start, sel.drag_current) {
        let min_x = start.x.min(cur.x);
        let min_y = start.y.min(cur.y);
        let w = (cur.x - start.x).abs();
        let h = (cur.y - start.y).abs();
        node.left = Val::Px(min_x);
        node.top = Val::Px(min_y);
        node.width = Val::Px(w);
        node.height = Val::Px(h);
        *vis = Visibility::Visible;
    } else {
        *vis = Visibility::Hidden;
    }
}

/// Draw selection brackets, click-drag line formation preview, ferry routes, waypoints, and factory rally lines.
pub fn draw_selection_and_waypoints(
    mut gizmos: Gizmos,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    runner: Res<SimRunner>,
    mut sel: ResMut<SelectionState>,
    cam_q: Query<&StrategicCamera>,
) {
    let Ok(cam) = cam_q.get_single() else {
        return;
    };

    // Draw SupCom Right-Drag Line Formation preview slots on terrain!
    if sel.is_rmb_formation_drag {
        if let (Some(a), Some(b)) = (sel.rmb_drag_start_world, sel.rmb_drag_cur_world) {
            let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
            let col = if alt {
                Color::srgb(1.0, 0.30, 0.25)
            } else {
                Color::srgb(0.25, 0.98, 0.48)
            };
            let terrain = &runner.world.terrain;
            gizmos.line(a + Vec3::new(0.0, 3.0, 0.0), b + Vec3::new(0.0, 3.0, 0.0), col);

            let mobile_count = runner
                .snapshot
                .iter()
                .filter(|u| {
                    u.team == 0
                        && sel.selected.contains(&u.id)
                        && !u.kind.blueprint().is_structure
                })
                .count();
            let slots = mobile_count.clamp(2, 48);
            let dot_r = (cam.distance * 0.0055).clamp(4.0, 26.0);
            for s in 0..slots {
                let t = s as f32 / (slots - 1).max(1) as f32;
                let px = a.x + (b.x - a.x) * t;
                let pz = a.z + (b.z - a.z) * t;
                let py = terrain.sample_height_f32(px, pz) + 3.5;
                let p = Vec3::new(px, py, pz);
                gizmos.line(p + Vec3::new(-dot_r, 0.0, 0.0), p + Vec3::new(dot_r, 0.0, 0.0), col);
                gizmos.line(p + Vec3::new(0.0, 0.0, -dot_r), p + Vec3::new(0.0, 0.0, dot_r), col);
            }
        }
    }

    // Draw giant 420 m crimson Strategic Nuke Target Blast Ring while aiming `[N]` Launch Nuke!
    if sel.command_mode == CommandMode::LaunchNuke {
        if let Some(hit) = sel.nuke_cursor_world {
            let terrain = &runner.world.terrain;
            let nuke_col = Color::linear_rgb(6.5, 1.2, 0.45);
            let inner_col = Color::linear_rgb(8.0, 5.4, 1.0);
            crate::render::draw_terrain_ring(&mut gizmos, terrain, hit.x, hit.z, 420.0, 72, nuke_col);
            crate::render::draw_terrain_ring(&mut gizmos, terrain, hit.x, hit.z, 180.0, 44, inner_col);
            let p = Vec3::new(hit.x, hit.y + 6.0, hit.z);
            gizmos.line(p + Vec3::new(-210.0, 0.0, 0.0), p + Vec3::new(210.0, 0.0, 0.0), nuke_col);
            gizmos.line(p + Vec3::new(0.0, 0.0, -210.0), p + Vec3::new(0.0, 0.0, 210.0), nuke_col);
        }
    }

    // Draw all active Air Transport Auto-Ferry air-bridges + live preview while aiming `[Y]`!
    if !runner.spectator {
        let terrain = &runner.world.terrain;
        let t_anim = (time.elapsed_secs() * 0.45).fract();
        let draw_ferry_corridor = |g: &mut Gizmos, p_xz: Vec3, d_xz: Vec3, preview: bool| {
            let line_col = if preview {
                Color::srgba(0.24, 1.0, 0.88, 0.85)
            } else {
                Color::srgba(0.20, 0.92, 1.0, 0.72)
            };
            let p_ring = Color::srgb(0.22, 1.0, 0.68);
            let d_ring = Color::srgb(0.26, 0.88, 1.0);
            crate::render::draw_terrain_ring(g, terrain, p_xz.x, p_xz.z, 68.0, 28, p_ring);
            crate::render::draw_terrain_ring(g, terrain, d_xz.x, d_xz.z, 54.0, 28, d_ring);
            let a = Vec3::new(p_xz.x, p_xz.y + 18.0, p_xz.z);
            let b = Vec3::new(d_xz.x, d_xz.y + 18.0, d_xz.z);
            g.line(a, b, line_col);
            // Animated moving chevron arrows showing air-bridge direction (pickup -> drop)!
            let dir = (b - a).normalize_or_zero();
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            let chev_sz = (cam.distance * 0.012).clamp(12.0, 48.0);
            for k in 0..3 {
                let frac = (t_anim + k as f32 / 3.0).fract();
                let tip = a.lerp(b, frac);
                let wing1 = tip - dir * chev_sz + side * (chev_sz * 0.55);
                let wing2 = tip - dir * chev_sz - side * (chev_sz * 0.55);
                g.line(tip, wing1, d_ring);
                g.line(tip, wing2, d_ring);
            }
        };
        for (p_arr, d_arr, _) in runner.world.collect_ferry_routes(0) {
            draw_ferry_corridor(&mut gizmos, Vec3::from_array(p_arr), Vec3::from_array(d_arr), false);
        }
        if sel.command_mode == CommandMode::FerryTransport {
            if let Some(hit) = sel.ferry_cursor_world {
                let mut sum = Vec2::ZERO;
                let mut cnt = 0.0f32;
                for u in &runner.snapshot {
                    if u.team == 0 && sel.selected.contains(&u.id) && u.kind.is_transport() {
                        sum += Vec2::new(u.pos[0], u.pos[2]);
                        cnt += 1.0;
                    }
                }
                if cnt > 0.0 {
                    let px = sum.x / cnt;
                    let pz = sum.y / cnt;
                    let py = terrain.sample_height_f32(px, pz);
                    draw_ferry_corridor(&mut gizmos, Vec3::new(px, py, pz), hit, true);
                }
            }
        }
    }

    if sel.selected.is_empty() {
        return;
    }

    let step_dt = 1.0 / SIM_HZ as f32;
    let alpha = (runner.accumulator / step_dt).clamp(0.0, 1.0);
    let ring_scale = if cam.distance >= StrategicCamera::ICON_LOD_DISTANCE {
        (cam.distance * 0.0085).clamp(10.0, 56.0)
    } else {
        0.0
    };
    let cyan = Color::srgb(0.28, 0.96, 1.0);
    let rally_col = Color::srgb(0.32, 0.85, 1.0);

    for u in &runner.snapshot {
        if !sel.selected.contains(&u.id) {
            continue;
        }
        let x = u.prev_pos[0] + (u.pos[0] - u.prev_pos[0]) * alpha;
        let y = u.prev_pos[1] + (u.pos[1] - u.prev_pos[1]) * alpha + 2.2;
        let z = u.prev_pos[2] + (u.pos[2] - u.prev_pos[2]) * alpha;
        let r = if ring_scale > 0.0 {
            if u.kind == UnitKind::Acu || u.kind.is_factory() {
                ring_scale * 2.0
            } else {
                ring_scale
            }
        } else {
            u.radius + 3.0
        };
        let p = Vec3::new(x, y, z);
        let cyan_hdr = Color::linear_rgb(0.45, 2.8, 3.6);
        let cyan_dim = Color::srgba(0.24, 0.85, 1.0, 0.72);
        if u.kind.blueprint().is_structure || ring_scale > 0.0 {
            // Crisp UEF tactical corner brackets + inner square for structures & strategic zoom.
            let k = r * 0.42;
            let corners = [
                (Vec3::new(-r, 0.0, -r), Vec3::new(k, 0.0, 0.0), Vec3::new(0.0, 0.0, k)),
                (Vec3::new(r, 0.0, -r), Vec3::new(-k, 0.0, 0.0), Vec3::new(0.0, 0.0, k)),
                (Vec3::new(r, 0.0, r), Vec3::new(-k, 0.0, 0.0), Vec3::new(0.0, 0.0, -k)),
                (Vec3::new(-r, 0.0, r), Vec3::new(k, 0.0, 0.0), Vec3::new(0.0, 0.0, -k)),
            ];
            for (c, dx, dz) in corners {
                gizmos.line(p + c, p + c + dx, cyan_hdr);
                gizmos.line(p + c, p + c + dz, cyan_hdr);
            }
            let ir = r * 0.88;
            let a = p + Vec3::new(-ir, 0.0, -ir);
            let b = p + Vec3::new(ir, 0.0, -ir);
            let c = p + Vec3::new(ir, 0.0, ir);
            let d = p + Vec3::new(-ir, 0.0, ir);
            gizmos.line(a, b, cyan_dim);
            gizmos.line(b, c, cyan_dim);
            gizmos.line(c, d, cyan_dim);
            gizmos.line(d, a, cyan_dim);
        } else {
            // Smooth glowing 16-segment SupCom selection ring + 4 cardinal ticks for mobile units!
            let segs = 16usize;
            let step = std::f32::consts::TAU / segs as f32;
            let mut prev = p + Vec3::new(r, 0.0, 0.0);
            for i in 1..=segs {
                let ang = i as f32 * step;
                let next = p + Vec3::new(ang.cos() * r, 0.0, ang.sin() * r);
                gizmos.line(prev, next, cyan_hdr);
                prev = next;
            }
            let tick = r * 0.25;
            for dir in [Vec3::X, -Vec3::X, Vec3::Z, -Vec3::Z] {
                gizmos.line(p + dir * r, p + dir * (r + tick), cyan);
            }
        }

        if let Some(rally) = u.factory_rally {
            let rp = Vec3::new(rally[0], rally[1] + 3.0, rally[2]);
            gizmos.line(p + Vec3::new(0.0, 3.0, 0.0), rp, rally_col);
            let f = (cam.distance * 0.009).clamp(6.0, 38.0);
            gizmos.line(rp, rp + Vec3::new(0.0, f * 1.4, 0.0), rally_col);
            gizmos.line(
                rp + Vec3::new(0.0, f * 1.4, 0.0),
                rp + Vec3::new(f, f * 1.0, 0.0),
                rally_col,
            );
            gizmos.line(
                rp + Vec3::new(f, f * 1.0, 0.0),
                rp + Vec3::new(0.0, f * 0.7, 0.0),
                rally_col,
            );
        }
    }

    let mut ids: Vec<EntityId> = sel.selected.iter().copied().collect();
    ids.sort_unstable();
    let stride = (ids.len() / 48).max(1);
    let sampled: Vec<EntityId> = ids.into_iter().step_by(stride).collect();

    runner
        .world
        .collect_waypoints(&sampled, &mut sel.waypoint_cache);

    let wp_r = (cam.distance * 0.006).clamp(4.0, 32.0);

    for (start, pts) in &sel.waypoint_cache {
        let mut prev = Vec3::new(start[0], start[1] + 3.0, start[2]);
        for &(pt, tag) in pts {
            let next = Vec3::new(pt[0], pt[1] + 3.0, pt[2]);
            let col = match tag {
                1 => Color::srgb(0.28, 0.92, 1.0), // Build / Assist (cyan)
                2 => Color::srgb(1.0, 0.80, 0.24), // Reclaim (gold)
                3 => Color::srgb(1.0, 0.28, 0.24), // Attack / Attack-Move (red)
                4 => Color::srgb(0.26, 0.68, 1.0), // Patrol loop (SupCom patrol blue)
                5 => Color::srgb(0.32, 1.0, 0.72), // Guard / Escort (mint-emerald)
                6 => Color::srgb(0.96, 0.55, 1.0), // Air Transport Load/Unload (violet)
                7 => Color::srgb(0.18, 0.96, 1.0), // Air Transport Auto-Ferry (bright cyan)
                _ => Color::srgb(0.25, 0.96, 0.48), // Move (green)
            };
            gizmos.line(prev, next, col);
            gizmos.line(
                next + Vec3::new(0.0, 0.0, -wp_r),
                next + Vec3::new(wp_r, 0.0, 0.0),
                col,
            );
            gizmos.line(
                next + Vec3::new(wp_r, 0.0, 0.0),
                next + Vec3::new(0.0, 0.0, wp_r),
                col,
            );
            gizmos.line(
                next + Vec3::new(0.0, 0.0, wp_r),
                next + Vec3::new(-wp_r, 0.0, 0.0),
                col,
            );
            gizmos.line(
                next + Vec3::new(-wp_r, 0.0, 0.0),
                next + Vec3::new(0.0, 0.0, -wp_r),
                col,
            );
            prev = next;
        }
    }
}
