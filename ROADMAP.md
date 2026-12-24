# Roadmap

Planned milestones for Inzemal beyond `v0.1.0`. The core design rule across every version is keeping the simulation layer zero-allocation and decoupled from rendering and plugins.

## v0.3 — Extended Number Tiers & Custom Plugins
- **Opt-In Upper-Limit Tiers:** Additional stack-allocated number types (`hypernum` / ordinal towers) alongside `bignum` for games scaling past `10^(9.22 × 10^18)` without paying extra overhead in early-game math.
- **Plugin System (`inzemal plugin`):** Drop-in crate plugins for custom number backends, custom formatters, and custom save/cloud storage adapters.

## v0.4 — Hardware-Accelerated 3D Rendering
- **Declarative 3D Scenes:** Built-in `scene`, `mesh`, `camera`, `light`, and `particle` blocks for 3D button simulators, prestige hubs, and spatial upgrade trees.
- **GPU-Instanced `wgpu` Backend:** Direct SoA-to-GPU instance buffer uploads so tens of thousands of 3D objects and floating gain indicators render in minimal draw calls while keeping the simulation loop decoupled.
