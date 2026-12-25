# Drop-In Per-Faction `.glb` / `.gltf` 3D Model Overrides

Drop any PBR-textured `.glb` or `.gltf` model (from Blender, Tripo3D, Meshy, Rodin, Sketchfab CC0, etc.) into this directory and Radim Commander will automatically load it instead of the built-in procedural mesh!

## Per-Faction Lookup Priority
For any unit `(faction, kind)` the loader checks:
1. **Faction-specific override:** `<faction>_<name>.glb` (or `.gltf`) — applies **only** to that faction!
   - `uef_acu.glb`, `cybran_acu.glb`, `aeon_acu.glb`, `seraphim_acu.glb`
   - `uef_fatboy.glb`, `cybran_monkeylord.glb`, `aeon_galactic_colossus.glb`, `seraphim_ythotha.glb`
   - `cybran_striker.glb`, `aeon_land_factory.glb`, `seraphim_battleship.glb`, etc.
2. **Optional generic fallback:** `<name>.glb` (e.g. `acu.glb`) — applies to any faction without its own file.
3. **Built-in procedural PBR mesh** if neither file exists.

Optional rotating turrets use `<stem>_turret.glb` (e.g. `uef_acu_turret.glb`, `uef_radar_turret.glb`, `uef_mex_turret.glb`).

## Automatic Team-Color Tinting
Name any mesh/node inside your `.glb` with:
- `team_color` / `teamcolor` / `team_paint` / `faction_color` / `accent_team` → automatically painted to the player's team color (Blue, Red, Emerald, Gold, Violet, Orange, Teal, Pink) while preserving embedded normal/metallic/roughness maps!
- `team_emissive` / `team_glow` → automatically given an HDR glowing team-colored emissive accent (great for visors, reactor cores & vents).

## Optional Sidecar Alignment (`<stem>.meta`)
To tweak scale, height, yaw rotation, or turret pivot height without re-exporting in Blender, place a matching `.meta` file next to the `.glb`:
```ini
scale = 1.25       # multiplies default class target_scale
y_offset = -0.15   # vertical offset in meters
yaw_deg = 180      # rotation fix around Y axis
turret_y = 7.5     # optional turret pivot height (for _turret.glb)
```

## Authoring Conventions
- **Origin:** Center bottom of the unit/structure at `(0, 0, 0)` resting on `Y = 0`.
- **Forward Axis:** Facing `+Z` (or adjust via `yaw_deg` in `.meta`).
- **Scale:** Authored around ~`1–2 m` normalized units (auto-scaled per unit class in `gltf_loader.rs`).
