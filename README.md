# Radim Commander (`radimcom`)

A modern, multi-threaded, deterministic large-scale RTS built in **Rust + Bevy 0.15**, inspired by *Supreme Commander: Forged Alliance*.

## Features
- **4 Complete Factions (T1–T4 Experimentals):** **UEF**, **Cybran Nation**, **Aeon Illuminate**, and **Seraphim** — each with distinct T1–T3 & T4 3D silhouettes, custom faction traits (Radar Stealth, Shields, Auto-Regen, Experimentals), and unique procedural weapon & UI audio signatures.
- **10.24 km Battlefields up to 8 Players:** Handcrafted presets + **Procedural Symmetrical Map Generator** (`Continents`, `Islands`, `Canyons`, `Crater`) with custom seeds and **4 Live-Swappable Biomes** (`Temperate`, `Volcanic Lava`, `Arctic Tundra`, `Desert Mesa`).
- **Classic Macro & Command QoL:** Adjacency economy bonuses (`MassStorage`, `EnergyStorage`, `PowerGenerator` / `HydroPlant`) with live color-coded link beams, 6 one-click **Base Build Templates (`[TMPL]`)**, **Air Transport Auto-Ferry Routes (`[Y]`)** with **Factory-to-Ferry Auto-Feed**, **Factory Pause (`[P]`)**, live **Build ETA / Drain Tooltips**, **T4 & Nuke Construction Tracker**, floating **`+Mass` Reclaim Popups**, drag-line formations, camera bookmarks (`Shift+Alt+1..4` / `Alt+1..4`), unit veterancy, and ACU upgrades & Overcharge.
- **AI Personalities & 12-Wave Survival Mode:** Balanced, Rush, Turtle, Air/Nuke, and Experimental Rush AI personalities, Spectator All-AI mode, plus a 12-wave escalating Survival Defense mode.
- **Dynamic Procedural Audio & Adaptive Soundtrack:** Zero-dependency stereo PipeWire/PulseAudio mixer featuring per-faction weapon SFX and a **5-layer adaptive battle soundtrack** (`Calm → Skirmish → Battle → Climax`) with faction musical themes and automatic SFX ducking.
- **Deterministic Engine & Match Archives:** Fixed-point (`Q48.16`) 10 Hz simulation (`sim_core`), Quick-Save / Quick-Load (`F9`), Replay Viewer (`F5`), and Post-Match Score Screen & Timeline Graphs.

## Workspace Layout
- `crates/sim_core` — Zero-rendering, deterministic, multi-threaded 10 Hz RTS simulation (`Q48.16` fixed-point math, SoA storage, spatial hash grid, cached Flow Fields, streaming Mass/Energy economy, 3D ballistics, shields, TMD/SMD, Strategic Nukes, AI, Survival, and Replay/Save serialization).
- `crates/client` (`radimcom`) — Bevy 0.15 3D renderer with cursor-anchored **Strategic Zoom**, WGSL biome terrain & water/lava/ice shaders, GPU Fog-of-War, Skirmish Lobby with live 3D map preview, `Esc` Pause/Settings Menu, Save & Replay Browser, Post-Match Graphs, Procedural Stereo SFX + Adaptive Soundtrack, and Wayland touchscreen support.

## Quick Start

```bash
cargo run --release                           # Launch Radim Commander Lobby (60+ FPS)
cargo run --release -- --ffa hard --spectate  # Instant 4-AI Hard FFA Spectator War
cargo run --release -- --survival normal      # Instant 12-Wave Survival Defense
cargo run --release -- --map crater --biome lava --seed 42
cargo test --workspace                        # Run all 46 deterministic & audio tests
```

## Key Controls
- **Scroll Wheel:** Smooth cursor-anchored Strategic Zoom (3D close-up ↔ Strategic Icons)
- **WASD / Arrows / Middle-Mouse Drag:** Pan camera | **Q / E:** Rotate | **Home:** Map overview | **`Shift+Alt+1..4` / `Alt+1..4`:** Save / Jump Camera Bookmarks
- **Double-Click Unit:** Select all of same type on screen (`Ctrl+Double-Click` for whole map)
- **`Esc`:** Cancel build/command mode, or open **Tactical Pause & Settings Menu**
- **`Tab`:** Cycle idle Engineers / SACUs | **`F4`:** Idle Factory | **`,`:** Select ACU | **`Y`:** Air Transport Auto-Ferry | **`P`:** Pause Factory / Patrol Mobile Units
- **`Backspace`:** Jump camera to latest Tactical Alert ping (Nuke Launch, Base/ACU Under Attack, T4 Experimental, Survival Wave)
- **`F9`:** QuickSave (`saves/quicksave.json`) | **`F5`:** Save Replay (`replays/last_match.json`)
- **`F2`:** Fog of War | **`F3`:** Radar Rings | **`F6`:** Weather/Sky | **`F7`:** Toggle Adaptive Music | **`F10`:** Lobby | **`F11`:** Fullscreen
- **`Space`:** Pause | **`+` / `-`:** Simspeed (up to 8x live, 16x in Replay Viewer) | **`M`:** Mute Master Audio
