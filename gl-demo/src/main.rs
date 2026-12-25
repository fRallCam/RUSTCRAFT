mod app;
mod args;
mod bench;
mod inventory;
mod player;
mod renderer;
mod settings;
mod survival;
mod terrain;
mod textures;
mod ui;
mod world;

use std::error::Error;

use winit::event_loop::EventLoop;

use crate::app::App;
use crate::args::{parse_args, random_seed};
use crate::terrain::{print_biome_stats, set_world_seed};
fn main() -> Result<(), Box<dyn Error>> {
    let args = parse_args();
    if let Some(seconds) = args.bench_seconds {
        println!(
            "=== Terminal benchmark mode: {:.0}s, frustum culling {} ===",
            seconds,
            if args.cull { "on" } else { "off" }
        );
    }
    let seed = args.seed.unwrap_or_else(random_seed);
    set_world_seed(seed);
    println!(
        "World seed: {seed}  (set one with --seed <number>; press R in game for a new random seed)"
    );
    println!(
        "Controls: mouse look / WASD move / Space jump or swim / Shift sprint or dive / F fly (Creative) / 1-9 slots / E inventory / hold LMB mine / RMB place or eat apple / MMB pick / F3 debug / F1 HUD / Tab help / F11 fullscreen / Esc pause"
    );
    print_biome_stats();
    let event_loop = EventLoop::new()?;
    let mut app = App::new(args.cull, args.bench_seconds);
    event_loop.run_app(&mut app)?;
    Ok(())
}
