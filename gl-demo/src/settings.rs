//! Runtime-adjustable game settings that can be changed from the in-game Settings screen.

/// Options offered for the vertical field of view, in degrees.
pub(crate) const FOV_OPTIONS: [f32; 7] = [50.0, 60.0, 70.0, 80.0, 90.0, 100.0, 110.0];
/// Options for the chunk render radius.
pub(crate) const RENDER_DISTANCE_OPTIONS: [i32; 4] = [4, 6, 8, 10];
/// Multipliers applied to the base mouse sensitivity.
pub(crate) const SENSITIVITY_OPTIONS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// The player-facing settings changed from the Settings screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Settings {
    fov: usize,
    render_distance: usize,
    sensitivity: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fov: 2,             // 70 degrees
            render_distance: 2, // 8 chunks
            sensitivity: 2,     // 100%
        }
    }
}

impl Settings {
    pub(crate) fn fov_degrees(&self) -> f32 {
        FOV_OPTIONS[self.fov]
    }

    pub(crate) fn render_distance(&self) -> i32 {
        RENDER_DISTANCE_OPTIONS[self.render_distance]
    }

    pub(crate) fn sensitivity(&self) -> f32 {
        SENSITIVITY_OPTIONS[self.sensitivity]
    }

    pub(crate) fn cycle_fov(&mut self) {
        self.fov = (self.fov + 1) % FOV_OPTIONS.len();
    }

    pub(crate) fn cycle_render_distance(&mut self) {
        self.render_distance = (self.render_distance + 1) % RENDER_DISTANCE_OPTIONS.len();
    }

    pub(crate) fn cycle_sensitivity(&mut self) {
        self.sensitivity = (self.sensitivity + 1) % SENSITIVITY_OPTIONS.len();
    }

    /// Put field of view, render distance and mouse sensitivity back to their defaults.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_original_values() {
        let s = Settings::default();
        assert_eq!(s.fov_degrees(), 70.0);
        assert_eq!(s.render_distance(), 8);
        assert_eq!(s.sensitivity(), 1.0);
    }

    #[test]
    fn cycling_wraps_around_and_reset_restores_defaults() {
        let mut s = Settings::default();
        for _ in 0..FOV_OPTIONS.len() {
            s.cycle_fov();
        }
        assert_eq!(s.fov_degrees(), 70.0);
        s.cycle_fov();
        assert_eq!(s.fov_degrees(), 80.0);
        s.cycle_render_distance();
        assert_eq!(s.render_distance(), 10);
        s.cycle_sensitivity();
        assert_eq!(s.sensitivity(), 1.25);
        s.reset();
        assert_eq!(s, Settings::default());
    }
}
