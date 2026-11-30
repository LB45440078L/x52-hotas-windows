// SPDX-License-Identifier: BSD-3-Clause
//!
//! Health checks and drift measurement.
//!
//! The X52 Pro's potentiometers age: a stick at rest rarely reports exactly 512,
//! and the rest position wanders. `DriftMonitor` collects raw reports so the
//! panel can show the actual rest value and the profile can trim it out.

use crate::input::InputState;
use crate::protocol::{Axis, AXIS_COUNT};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisStats {
    pub samples: usize,
    pub minimum: f64,
    pub maximum: f64,
    pub mean: f64,
    pub stddev: f64,
}

impl AxisStats {
    pub fn span(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.maximum - self.minimum
        }
    }

    /// How far the rest position is from the ideal centre of a centred axis.
    pub fn offset_from_centre(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.mean - 0.5
        }
    }

    /// Peak-to-peak movement while the control is untouched.
    pub fn jitter(&self) -> f64 {
        self.span()
    }
}

#[derive(Debug, Clone)]
pub struct DriftMonitor {
    active: bool,
    samples: usize,
    sum: [f64; AXIS_COUNT],
    sum_sq: [f64; AXIS_COUNT],
    min: [f64; AXIS_COUNT],
    max: [f64; AXIS_COUNT],
}

impl Default for DriftMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl DriftMonitor {
    pub fn new() -> Self {
        let mut d = Self {
            active: false,
            samples: 0,
            sum: [0.0; AXIS_COUNT],
            sum_sq: [0.0; AXIS_COUNT],
            min: [1.0; AXIS_COUNT],
            max: [0.0; AXIS_COUNT],
        };
        d.reset();
        d
    }

    pub fn start(&mut self) {
        self.reset();
        self.active = true;
    }

    pub fn stop(&mut self) {
        self.active = false;
    }

    pub fn reset(&mut self) {
        self.samples = 0;
        self.sum = [0.0; AXIS_COUNT];
        self.sum_sq = [0.0; AXIS_COUNT];
        self.min = [1.0; AXIS_COUNT];
        self.max = [0.0; AXIS_COUNT];
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn samples(&self) -> usize {
        self.samples
    }

    pub fn add(&mut self, state: &InputState) {
        if !self.active {
            return;
        }
        for axis in Axis::ALL {
            let i = axis.index();
            let v = state.normalized(axis);
            self.sum[i] += v;
            self.sum_sq[i] += v * v;
            self.min[i] = self.min[i].min(v);
            self.max[i] = self.max[i].max(v);
        }
        self.samples += 1;
    }

    pub fn axis(&self, a: Axis) -> AxisStats {
        let i = a.index();
        if self.samples == 0 {
            return AxisStats::default();
        }
        let n = self.samples as f64;
        let mean = self.sum[i] / n;
        let variance = (self.sum_sq[i] / n - mean * mean).max(0.0);
        AxisStats {
            samples: self.samples,
            minimum: self.min[i],
            maximum: self.max[i],
            mean,
            stddev: variance.sqrt(),
        }
    }

    /// Largest absolute rest offset of the three centred axes, normalised.
    pub fn worst_centre_offset(&self) -> f64 {
        if self.samples == 0 {
            return 0.0;
        }
        let mut worst: f64 = 0.0;
        for axis in [Axis::X, Axis::Y, Axis::Twist] {
            worst = worst.max(self.axis(axis).offset_from_centre().abs());
        }
        worst
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckLevel {
    Ok,
    Warn,
    Fail,
}

impl CheckLevel {
    pub fn name(self) -> &'static str {
        match self {
            CheckLevel::Ok => "ok",
            CheckLevel::Warn => "warn",
            CheckLevel::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    pub name: String,
    pub level: CheckLevel,
    pub detail: String,
}

impl Check {
    pub fn ok(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            level: CheckLevel::Ok,
            detail: detail.into(),
        }
    }
    pub fn warn(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            level: CheckLevel::Warn,
            detail: detail.into(),
        }
    }
    pub fn fail(name: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            level: CheckLevel::Fail,
            detail: detail.into(),
        }
    }
}

/// Classifies the rest position of a centred axis. 3% is roughly the mechanical
/// tolerance of a healthy potentiometer; above 8% the stick visibly pulls to one
/// side in game.
pub fn classify_centre(axis: Axis, stats: &AxisStats) -> Check {
    let name = format!("{} axis", axis.name());
    if stats.samples == 0 {
        return Check::warn(name, "no samples yet");
    }
    let offset = stats.offset_from_centre();
    let detail = format!(
        "rest {:+.1}% from centre, jitter {:.1}%",
        offset * 100.0,
        stats.jitter() * 100.0
    );
    if offset.abs() > 0.08 {
        Check::fail(name, detail)
    } else if offset.abs() > 0.03 || stats.jitter() > 0.04 {
        Check::warn(name, detail)
    } else {
        Check::ok(name, detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with(x: i32, y: i32) -> InputState {
        let mut s = InputState::default();
        s.axis[Axis::X.index()] = x;
        s.axis[Axis::Y.index()] = y;
        s
    }

    #[test]
    fn statistics_are_correct() {
        let mut d = DriftMonitor::new();
        d.start();
        for _ in 0..10 {
            d.add(&state_with(512, 512));
        }
        let stats = d.axis(Axis::X);
        assert_eq!(stats.samples, 10);
        assert!((stats.mean - 0.5005).abs() < 0.01);
        assert!(stats.jitter() < 1e-9);
        assert!((stats.offset_from_centre()).abs() < 0.01);
    }

    #[test]
    fn inactive_monitor_ignores_samples() {
        let mut d = DriftMonitor::new();
        d.add(&state_with(100, 100));
        assert_eq!(d.samples(), 0);
    }

    #[test]
    fn classify_thresholds() {
        let ok = AxisStats {
            samples: 100,
            minimum: 0.49,
            maximum: 0.51,
            mean: 0.50,
            stddev: 0.001,
        };
        assert_eq!(classify_centre(Axis::X, &ok).level, CheckLevel::Ok);

        let warn = AxisStats { mean: 0.54, ..ok };
        assert_eq!(classify_centre(Axis::X, &warn).level, CheckLevel::Warn);

        let fail = AxisStats { mean: 0.62, ..ok };
        assert_eq!(classify_centre(Axis::X, &fail).level, CheckLevel::Fail);

        let jittery = AxisStats {
            minimum: 0.40,
            maximum: 0.60,
            ..ok
        };
        assert_eq!(classify_centre(Axis::Y, &jittery).level, CheckLevel::Warn);
    }

    #[test]
    fn worst_offset_covers_centred_axes_only() {
        let mut d = DriftMonitor::new();
        d.start();
        for _ in 0..4 {
            d.add(&state_with(600, 512));
        }
        assert!(d.worst_centre_offset() > 0.05);
    }
}
