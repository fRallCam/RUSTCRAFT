use std::time::Instant;

use winit::event_loop::ActiveEventLoop;

use crate::renderer::DrawStats;

/// Terminal benchmark: fixed view for a while, collecting frame-time distribution and frustum-culling effect.
pub(crate) struct Bench {
    start: Instant,
    pub(crate) seconds: f32,
    cull: bool,
    measured_start: Option<Instant>,
    frame_times: Vec<f32>,
    visible_sum: u64,
    total_meshes: usize,
    last_progress: Instant,
    last_total: usize,
    last_change: Instant,
    screen: (u32, u32),
}

impl Bench {
    pub(crate) fn new(seconds: f32, cull: bool) -> Self {
        let now = Instant::now();
        Self {
            start: now,
            seconds,
            cull,
            measured_start: None,
            frame_times: Vec::new(),
            visible_sum: 0,
            total_meshes: 0,
            last_progress: now,
            last_total: 0,
            last_change: now,
            screen: (0, 0),
        }
    }

    pub(crate) fn measured_elapsed(&self) -> Option<f32> {
        self.measured_start
            .map(|start| Instant::now().duration_since(start).as_secs_f32())
    }

    /// Called once per frame. Returns true when the benchmark has ended (results printed).
    pub(crate) fn tick(
        &mut self,
        now: Instant,
        dt: f32,
        stats: DrawStats,
        event_loop: &ActiveEventLoop,
        screen: (u32, u32),
    ) -> bool {
        if stats.total != self.last_total {
            self.last_total = stats.total;
            self.last_change = now;
        }
        match self.measured_start {
            None => {
                // Wait for chunk loading to settle (mesh count unchanged for 1.5 s) before measuring, so world generation time is excluded.
                let elapsed = now.duration_since(self.start).as_secs_f32();
                let settled = now.duration_since(self.last_change).as_secs_f32() > 1.5;
                if elapsed > 3.0 && settled && stats.total >= 200 {
                    self.measured_start = Some(now);
                    self.total_meshes = stats.total;
                    self.screen = screen;
                    self.last_progress = now;
                    println!(
                        "bench: warmup done at {:.1}s, measuring for {:.1}s (chunks drawn: {}, frustum culling {})",
                        elapsed,
                        self.seconds,
                        stats.total,
                        if self.cull { "on" } else { "off" }
                    );
                }
                false
            }
            Some(measured_start) => {
                self.frame_times.push(dt.max(1e-4));
                self.visible_sum += stats.visible as u64;
                let measured = now.duration_since(measured_start).as_secs_f32();
                if now.duration_since(self.last_progress).as_secs_f32() >= 1.0 {
                    self.last_progress = now;
                    let frames = self.frame_times.len() as f32;
                    println!(
                        "bench {:.1}/{:.1}s  {:.0} FPS  visible chunks {:.0}/{}",
                        measured,
                        self.seconds,
                        frames / measured,
                        self.visible_sum as f32 / frames,
                        self.total_meshes
                    );
                }
                if measured >= self.seconds {
                    self.report(measured);
                    event_loop.exit();
                    true
                } else {
                    false
                }
            }
        }
    }

    fn report(&self, measured: f32) {
        let mut times = self.frame_times.clone();
        times.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        if times.is_empty() {
            println!("bench: no frames captured");
            return;
        }
        let frames = times.len();
        let avg_ms = 1000.0 * measured / frames as f32;
        let percentile = |p: f32| times[(((frames - 1) as f32) * p).round() as usize] * 1000.0;
        let min_ms = times[0] * 1000.0;
        let max_ms = times[frames - 1] * 1000.0;
        let avg_visible = self.visible_sum as f32 / frames as f32;
        let saved = if self.total_meshes > 0 {
            (1.0 - avg_visible / self.total_meshes as f32) * 100.0
        } else {
            0.0
        };
        println!();
        println!("=== Terminal benchmark results ===");
        println!(
            "Resolution {}x{}, frustum culling: {}",
            self.screen.0,
            self.screen.1,
            if self.cull { "on" } else { "off" }
        );
        println!("Measured {:.2}s, frames {}", measured, frames);
        println!(
            "FPS: avg {:.1}, min {:.1}, max {:.1}",
            frames as f32 / measured,
            1000.0 / max_ms,
            1000.0 / min_ms
        );
        println!(
            "Frame time: avg {:.2}ms, p50 {:.2}ms, p95 {:.2}ms, p99 {:.2}ms, max {:.2}ms",
            avg_ms,
            percentile(0.50),
            percentile(0.95),
            percentile(0.99),
            max_ms
        );
        println!(
            "Chunks drawn: avg {:.1}/{} -> culling saved {:.1}% of draw calls",
            avg_visible, self.total_meshes, saved
        );
        println!();
    }
}
