# RUSTCRAFT Launcher (Electron + HTML)

A launcher that lives outside the game itself: configure options in an HTML UI, then let Node.js (the Electron main process) spawn `gl-demo.exe`.

## Usage

Double-click `start-launcher.cmd` (it clears the environment variable that could make Electron run in Node mode).
You can also run it from the command line:

    cd D:/RUSTCRAFT/launcher
    npm start

The UI lets you set:

- World seed: random, or fixed to a number
- Frustum culling: on / off (same as `--no-cull`)
- Mode: Play / Benchmark (with a duration in seconds, same as `--bench N`)

In game, press Esc to open the pause menu: Resume, Game Mode, Settings, or Quit Game. Game Mode cycles between Survival and Creative. Press E for the inventory screen (Survival backpack and hotbar counts, Creative block palette, or click the tabs to switch mode). The Settings screen has clickable gray block buttons for field of view, render distance, mouse sensitivity, fullscreen, fly mode, frustum culling and reset defaults.

Survival has 20 health and 20 hunger. Hold left click to mine (time depends on block hardness); drops go into the inventory, and leaves sometimes drop apples. Click an apple stack in the backpack to swap it into the selected hotbar slot, then right-click to eat. Falling, drowning, starvation and natural regeneration are included. Death shows a death screen; RESPAWN (or Enter) returns to spawn with an empty inventory. Flying with F is Creative only.

After clicking "Launch Game":
- Play mode: the game runs independently; closing the launcher does not stop it, and the game log is not shown here.
- Benchmark mode: game output is streamed live into the log box at the bottom of the page; the game exits automatically and prints the results.

## Prerequisites

Build the game first (release):

    cd D:/RUSTCRAFT/gl-demo
    cargo build --release

The launcher looks for `../gl-demo/target/release/gl-demo.exe` and falls back to the debug build if it is missing.

## Files

- `main.js`: Electron main process that handles the window, IPC, and spawning the game
- `index.html`: UI and interaction logic (inline CSS/JS, no framework)
- `start-launcher.cmd`: double-click entry point
- `package.json`: the only dependency is electron (devDependency)
