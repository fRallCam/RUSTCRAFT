# RUSTCRAFT

A first-person voxel sandbox written in Rust with OpenGL 3.3, plus an Electron launcher for seed, culling and benchmark presets.

This is a Rust rewrite of Minecraft; not everything is implemented yet.

![RUSTCRAFT Settings screen](gl-demo/gui-settings.png)

## Features

- Infinite procedural voxel world streamed in 16 x 16 x 312 chunks around the player
- Seven biomes: Ocean, Beach, Plains, Forest, Desert, Snowy, Mountain; lakes, beaches, snow caps and blocky trees
- Textured terrain using the provided 16x16 block sprites: grass top/side, log top/side, alpha-cutout leaves and tinted water
- Seeded terrain: use a fixed seed for a repeatable world or roll a new one at any time
- First-person movement with gravity, jumping, sprinting, swimming and a fly mode
- Survival and Creative modes with an inventory screen: a 9-slot textured hotbar, a 3 x 9 backpack, item counts and unlimited Creative blocks
- Break, place and pick blocks; Survival collects broken blocks and consumes placed ones (no health or hunger yet)
- Frustum culling, distance fog, FPS counter and an F3 debug overlay
- In-game Settings screen: FOV, render distance, mouse sensitivity, fullscreen, fly mode, frustum culling and reset defaults
- Terminal benchmark mode with FPS, frame-time percentiles and culling savings

## Download

Download `RUSTCRAFT-v0.1.0-windows-x64.zip` from the [v0.1.0 release](../../releases/tag/v0.1.0), extract it and run `gl-demo.exe`.

Requirements: Windows 10/11 x64 and a GPU/driver with OpenGL 3.3 support. Tested on an Intel HD Graphics 620.

## Controls

| Input | Action |
| --- | --- |
| Mouse | Look around (click the window to lock the cursor) |
| W A S D | Walk (horizontally along the view direction) |
| Space | Jump / fly up while flying |
| Shift | Sprint / fly down while flying |
| F | Toggle walk / fly |
| E | Open / close the inventory (Survival / Creative tabs) |
| 1-9 / Wheel | Select hotbar block |
| Left click | Break block |
| Right click | Place block |
| Middle click | Pick block |
| F3 | Debug overlay |
| F1 | Hide / show HUD |
| Tab | Controls help panel |
| F11 | Toggle fullscreen |
| C | Toggle frustum culling |
| R | New random seed, regenerate world |
| Esc | Pause menu: Resume, Game Mode, Settings, Quit Game |

Press Esc and choose SETTINGS to change the field of view (50-110 degrees), render distance (4/6/8/10 chunks), mouse sensitivity (50-200 percent), fullscreen, fly mode or frustum culling. RESET DEFAULTS restores the original values. Changes take effect immediately; chunk meshes are loaded or unloaded when the render distance changes.

Press E to open the inventory. The SURVIVAL tab shows the 3 x 9 backpack and the hotbar with item counts; the CREATIVE tab shows an unlimited block palette. Switch modes from the tabs or from GAME MODE in the pause menu. In Survival, breaking a block adds it to the inventory and placing a block consumes one from the selected hotbar slot. Creative blocks are unlimited. Click a stack or palette block to select it in the hotbar.

## Build from source

Prerequisites: stable Rust with the MSVC toolchain on Windows, and Visual Studio Build Tools with the Windows SDK.

    cd gl-demo
    cargo build --release
    cargo run --release

The executable is written to `gl-demo/target/release/gl-demo.exe`.

### Command-line options

    gl-demo --seed 12345          fixed world seed
    gl-demo --bench 10            terminal benchmark for 10 seconds, then exit
    gl-demo --bench 10 --no-cull  compare with frustum culling off

The seed can also be passed as a bare number (`gl-demo 12345`), with `--seed=12345` or `-s 12345`. Without `--seed` a random seed is picked at startup and printed to the console.

## Electron launcher

The optional launcher in `launcher/` is a small Electron app. It can roll a random seed, set a fixed seed, choose frustum culling and launch either play mode or a benchmark; benchmark output is streamed live into the page.

    cd launcher
    npm install
    npm start

On Windows you can also double-click `launcher/start-launcher.cmd` after installing dependencies. The launcher expects the release executable at `gl-demo/target/release/gl-demo.exe`.

## Project structure

- `gl-demo/src/main.rs` - startup, window event loop wiring
- `gl-demo/src/app.rs` - application state, input handling, HUD, inventory screen, pause menu and Settings screen
- `gl-demo/src/world.rs` - chunks, block storage, terrain decoration and streaming
- `gl-demo/src/terrain.rs` - noise, biomes and terrain heights
- `gl-demo/src/player.rs` - first-person camera, collision and movement
- `gl-demo/src/renderer.rs` - OpenGL setup, world rendering and culling
- `gl-demo/src/ui.rs` - immediate-mode HUD, fonts, textured block icons and gray block buttons
- `gl-demo/src/inventory.rs` - inventory stacks, Survival / Creative mode state and embedded block-icon decoding
- `gl-demo/src/settings.rs` - Settings values, cycling and defaults
- `gl-demo/src/bench.rs` - terminal benchmark statistics
- `gl-demo/src/args.rs` - command-line argument parsing
- `launcher/` - Electron launcher UI and main process

## Screenshots

![Pause menu](gl-demo/gui-menu.png)
![In-game HUD](gl-demo/gui-play.png)
![Inventory screen](gl-demo/gui-inventory.png)

## Status

Version 0.1.0 - first public release.