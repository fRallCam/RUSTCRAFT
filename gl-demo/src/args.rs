use std::time::{SystemTime, UNIX_EPOCH};

/// Command-line arguments.
pub(crate) struct Args {
    /// World seed; falls back to a time-based random seed when unspecified.
    pub seed: Option<u32>,
    /// Terminal benchmark mode: how many seconds to measure from a fixed view (None = don't run benchmark).
    pub bench_seconds: Option<f32>,
    /// Whether frustum culling is enabled (--no-cull turns it off for a performance comparison).
    pub cull: bool,
}

fn print_usage() {
    println!("Usage: gl-demo [seed] [--seed <number>] [--bench [seconds]] [--no-cull]");
    println!("  Example: gl-demo --seed 12345   fixed world seed");
    println!("      gl-demo --bench        terminal benchmark, 10 s by default, exits when done");
    println!(
        "      gl-demo --bench 20 --no-cull   run for 20 s with frustum culling off for comparison"
    );
}

/// Parse the command line. Accepts: gl-demo 12345 / --seed 12345 / --seed=12345 / -s 12345 /
/// --bench [seconds] / --bench=<seconds> / --no-cull.
pub(crate) fn parse_args() -> Args {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut parsed = Args {
        seed: None,
        bench_seconds: None,
        cull: true,
    };
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--seed" | "-s" => {
                if let Some(value) = args.get(i + 1).and_then(|v| v.parse::<u32>().ok()) {
                    parsed.seed = Some(value);
                    i += 1;
                }
            }
            "--bench" | "-b" => {
                let seconds = args.get(i + 1).and_then(|v| v.parse::<f32>().ok());
                if seconds.is_some() {
                    i += 1;
                }
                parsed.bench_seconds = Some(seconds.unwrap_or(10.0));
            }
            "--no-cull" => parsed.cull = false,
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            _ => {
                if let Some(value) = arg.strip_prefix("--seed=") {
                    parsed.seed = value.parse().ok();
                } else if let Some(value) = arg.strip_prefix("--bench=") {
                    parsed.bench_seconds = Some(value.parse().unwrap_or(10.0));
                } else if let Ok(value) = arg.parse::<u32>() {
                    parsed.seed = Some(value);
                }
            }
        }
        i += 1;
    }
    parsed
}

/// Without an explicit seed, derive a random seed from the current time.
pub(crate) fn random_seed() -> u32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678);
    ((nanos ^ (nanos >> 32)) & 0xFFFF_FFFF) as u32
}
