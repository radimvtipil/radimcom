# Drop-In `.glb` 3D Model Overrides

Drop any PBR-textured `.glb` model (from Blender, Tripo3D, Meshy, Rodin, Sketchfab CC0, etc.) into this directory using the filenames below, and the game will automatically load it instead of the built-in procedural UEF mesh!

## Supported Filenames
- `uef_acu.glb` (+ optional `uef_acu_turret.glb`)
- `uef_engineer.glb`
- `uef_mech_marine.glb` (+ optional `uef_mech_marine_turret.glb`)
- `uef_striker.glb` (+ optional `uef_striker_turret.glb`)
- `uef_lobo.glb` (+ optional `uef_lobo_turret.glb`)
- `uef_snoop.glb`
- `uef_mex.glb` (+ optional `uef_mex_turret.glb` for spinning derrick)
- `uef_pgen.glb`
- `uef_hydro.glb`
- `uef_mass_storage.glb`
- `uef_energy_storage.glb`
- `uef_land_factory.glb`
- `uef_pd.glb` (+ optional `uef_pd_turret.glb`)
- `uef_radar.glb` (+ optional `uef_radar_turret.glb` for spinning dish)
- `uef_wall.glb`

## Conventions
- **Origin:** Center bottom of the unit/structure at `(0, 0, 0)` resting on `Y = 0`.
- **Forward Axis:** Facing `+Z`.
- **Scale:** Authored around ~`1–2 m` unit scale (auto-scaled per unit class in `gltf_loader.rs`).
