# Radim Commander (`radimcom`)

[![CI](https://github.com/radimvtipil/radimcom/actions/workflows/ci.yml/badge.svg)](https://github.com/radimvtipil/radimcom/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Bevy%200.15-orange.svg)](https://bevyengine.org/)

A modern, multi-threaded, deterministic large-scale RTS built in **Rust + Bevy 0.15**, inspired by *Supreme Commander: Forged Alliance*.

![Radim Commander Combined-Arms 3D Battle](docs/screenshots/battle_temperate.jpg)

## Screenshots

| **Skirmish Lobby (Live 3D Backdrop, Presets & 4K UI Scale)** | **400-Unit Combined-Arms Clash (3D Shockwaves & Debris)** |
| :---: | :---: |
| ![Skirmish Lobby](docs/screenshots/lobby.jpg) | ![Combined-Arms Battle](docs/screenshots/battle_temperate.jpg) |

| **Starry Night Battle (`Midnight` + HDR Beams)** | **Volcanic Lava Battle & Ash Embers** |
| :---: | :---: |
| ![Starry Night Battle](docs/screenshots/battle_night.jpg) | ![Volcanic Lava Battle](docs/screenshots/battle_volcanic.jpg) |

| **Coastal Straits, Surf Foam & PBR Armor** | **Arctic Tundra (Snow Pines & Ice Floes)** |
| :---: | :---: |
| ![Coastal Straits & Surf Foam](docs/screenshots/coastal_straits.jpg) | ![Arctic Tundra Biome](docs/screenshots/biome_tundra.jpg) |

| **Desert Mesa (Saguaros, Acacias & Oasis)** | **4-AI Hard FFA Strategic Zoom & POV Bar** |
| :---: | :---: |
| ![Desert Mesa Biome](docs/screenshots/biome_desert.jpg) | ![Strategic Zoom & Spectator POV Bar](docs/screenshots/spectator_strategic.jpg) |

## Highlights
- **4 Complete Factions (T1–T4 Experimentals) with Custom PBR Armor:** **UEF**, **Cybran Nation**, **Aeon Illuminate**, and **Seraphim** — each with distinct T1–T4 3D silhouettes, procedural per-faction PBR armor textures (Albedo, Scharr Normal Maps, Metallic/Roughness & animated Fresnel/circuitry shaders), unique traits (Radar Stealth, Shields, Auto-Regen, 16 Experimentals), and per-faction weapon/UI audio signatures.
- **10.24 km Battlefields & Next-Gen Terrain/Water/Shield Shaders:** Handcrafted presets + **Procedural Symmetrical Map Generator** (`Continents`, `Islands`, `Canyons`, `Crater`) with custom seeds, **4 Live-Swappable Biomes** (`Temperate`, `Volcanic Lava`, `Arctic Tundra`, `Desert Mesa`) with biome-matched trees (conifers/oaks, charred volcanic snags, snow-capped pines, saguaros/acacias), **Concrete Base Aprons** beneath structures, Scharr normal-mapped **3-axis triplanar cliff rock**, **hexagonal Fresnel energy shields** with live impact ripples, **height-aware animated water/lava/ice**, and **`Ultra` / `High` / `Perf`** graphics tiers (up to 4096×4096 shadows & Ultra SSAO).
- **Deep Classic SupCom Macro & Late-Game Mechanics:**
  - Full **Adjacency Economy Bonuses** (`MassStorage`, `EnergyStorage`, `PowerGenerator`/`HydroPlant`) with live color-coded link beams.
  - **Overlapping Shield Sharing** across adjacent allied shield domes.
  - **Cinematic 3D Combat VFX & Grounding:** Volumetric 3D expanding shockwave rings, thick glowing 3D HDR beam cylinders (`Microwave`, `Phason`, `Death Storm`, `TMD`/`SMD`), tumbling armor debris chunks, curling **missile & strategic-nuke smoke trails**, **nanolathe contact spark bursts**, **heavy muzzle flash PointLights**, feathered ground contact shadows under every unit/building/aircraft, persistent tank tread tracks, and mass-scaled charred wrecks.
  - **Sky Presets & Day-Night Cycle:** `Bright Noon`, `Golden Sunset`, `Stormy Dusk` (with forked lightning & thunder), and **`Starry Night` (`Midnight`)** with twinkling zenith stars, boosted HDR night glow & optional **`[Shift+F6]` Auto Day-Night Cycle**.
  - **ACU Enhancements** (`[H]/[J]/[K]/[L]/[V]`) & **SACU Specialization Presets** (`RAS Eco`, `Combat+Shield`, `Rapid Engineer`).
  - **6 Base Build Templates (`[TMPL]`)**, **Air Transport Auto-Ferry (`[Y]`)** with **Factory-to-Ferry Auto-Feed**, **Factory Pause (`[P]`)**, live **Build ETA / Drain Tooltips**, **T4 & Nuke Construction Tracker**, and floating **`+Mass` Reclaim Popups**.
- **AI Personalities & 12-Wave Survival Defense:** Balanced, Rush, Turtle, Air Supremacy, and Experimental Rush AI personalities, Spectator All-AI mode, and 12-wave escalating Survival mode.
- **Zero-Dependency Procedural Stereo Audio & Adaptive Soundtrack:** Streams live through PipeWire/PulseAudio with per-faction weapon SFX, **spatial ambient battlefield soundscape** (distant artillery rumble & industrial/shield hum), Survival Wave brass war-horn, and a **5-layer adaptive battle soundtrack** (`Calm -> Skirmish -> Battle -> Climax`) with faction musical themes and automatic SFX ducking.
- **4K Desktop QoL & Saved Lobby Presets:** Live **`UI 1.0x / 1.25x / 1.5x / 1.75x` scaling**, FPS cap / Monitor VSync selector, and one-click **`SAVE PRESET` / `LOAD PRESET`** (`radimcom_preset.ini`) right in the Lobby.
- **Deterministic Engine, Replay Bar & Fog-of-War POV Switcher:** Fixed-point (`Q48.16`) 10 Hz simulation (`sim_core`), Quick-Save / Quick-Load (`F9`), Replay Viewer (`F5`) with live timeline progress, `0.5x–16x` speed presets, `+30s` skip, instant restart, per-player Fog-of-War POV switcher (available in both Replay & Spectator modes!), and Post-Match Score Screen & Timeline Graphs.

## Workspace Layout
| Crate | Description |
| :--- | :--- |
| `crates/sim_core` | Zero-rendering, deterministic, multi-threaded 10 Hz RTS simulation (`Q48.16` fixed-point math, SoA storage, spatial hash grid, cached Flow Fields, streaming economy, 3D ballistics, overlapping shields, TMD/SMD, Strategic Nukes, AI, Survival, Replay/Save serialization). |
| `crates/client` (`radimcom`) | Bevy 0.15 3D renderer with cursor-anchored **Strategic Zoom**, WGSL biome terrain & water/lava/ice shaders, GPU Fog-of-War, Skirmish Lobby with live 3D map preview, `Esc` Pause/Settings Menu, Save & Replay Browser, Post-Match Graphs, Procedural Stereo SFX + Adaptive Soundtrack, and Wayland touchscreen support. |

## Quick Start

```bash
cargo run --release                           # Launch Radim Commander Lobby (60+ FPS)
cargo run --release -- --ffa hard --spectate  # Instant 4-AI Hard FFA Spectator War
cargo run --release -- --survival normal      # Instant 12-Wave Survival Defense
cargo run --release -- --map crater --biome lava --seed 42
cargo run --release -- --weather night --ultra --ui-scale 1.25
cargo test --workspace                        # Run all 50 deterministic, glTF & audio tests
```

## Key Controls
| Input | Action |
| :--- | :--- |
| **Scroll Wheel** | Smooth cursor-anchored Strategic Zoom (3D close-up ↔ Strategic Icons) |
| **WASD / Arrows / MMB Drag** | Pan camera (`Q` / `E` rotate, `Home` map overview) |
| **`Shift+Alt+1..4` / `Alt+1..4`** | Save / Jump to Camera Bookmarks 1–4 |
| **Double-Click Unit** | Select all of same type on screen (`Ctrl+Double-Click` for whole map) |
| **RMB / RMB Drag** | Context Move/Attack/Assist/Reclaim/Rally / Drag Line Formation |
| **`Esc`** | Cancel build/command mode, or open **Tactical Pause & Settings Menu** |
| **`Tab` / `F4` / `,`** | Cycle idle Engineers & SACUs / Idle Factory / Select ACU |
| **`H` / `J` / `K` / `L` / `V`** | ACU Enhancements (`H/J/K` also install SACU Presets when SACUs selected) |
| **`Z` / `P` / `T` / `U` / `Y`** | Cycle Build Tier Tabs / Pause Factory (or Patrol) / Repeat / Upgrade / Auto-Ferry |
| **`Backspace`** | Jump camera to latest Tactical Alert ping (Nuke, Base/ACU Attack, T4, Wave) |
| **`F2` / `F3` / `F6` / `Shift+F6` / `F7` / `M`** | Fog of War / Radar Rings / Weather (`Noon`–`Night`) / Auto Day-Night Cycle / Music / Mute |
| **`F5` / `F9` / `F10` / `F11` / `F12`** | Save Replay / QuickSave / Lobby / Fullscreen / Save Screenshot |
| **`Space` / `+` / `-`** | Pause / Simspeed (up to 8x live, 16x in Replay Viewer) |

## License
Licensed under the [MIT License](LICENSE).
