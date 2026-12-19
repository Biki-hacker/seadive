use std::collections::HashMap;
use std::time::{Duration, Instant};

// Motion duration targets (`docs/design/MOTION_SPEC.md`).
pub const DUR_POPOVER_OUT_S: f32 = 0.105;
pub const DUR_NAV_S: f32 = 0.180;
pub const DUR_PANEL_S: f32 = 0.210;
pub const DUR_MODAL_IN_S: f32 = 0.190;
pub const DUR_MODAL_OUT_S: f32 = 0.130;
pub const DUR_THEME_S: f32 = 0.200;

/// Evaluates `cubic-bezier(x1, y1, x2, y2)` via bounded Newton-Raphson iterations.
#[must_use]
pub fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    let mut u = x;
    for _ in 0..6 {
        let bx = sample_bezier(x1, x2, u) - x;
        let dx = sample_bezier_deriv(x1, x2, u);
        if bx.abs() < 1e-4 || dx.abs() < 1e-5 {
            break;
        }
        u = (u - bx / dx).clamp(0.0, 1.0);
    }
    sample_bezier(y1, y2, u).clamp(0.0, 1.0)
}

fn sample_bezier(p1: f32, p2: f32, t: f32) -> f32 {
    let inv = 1.0 - t;
    3.0 * inv * inv * t * p1 + 3.0 * inv * t * t * p2 + t * t * t
}

fn sample_bezier_deriv(p1: f32, p2: f32, t: f32) -> f32 {
    let inv = 1.0 - t;
    3.0 * inv * inv * p1 + 6.0 * inv * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
}

/// Standard in-place easing (`cubic-bezier(0.20, 0.00, 0.00, 1.00)`).
#[must_use]
pub fn ease_standard(t: f32) -> f32 {
    cubic_bezier(0.20, 0.00, 0.00, 1.00, t)
}

/// Entering elements: snappy start, calm settle (`cubic-bezier(0.05, 0.70, 0.10, 1.00)`).
#[must_use]
pub fn ease_enter(t: f32) -> f32 {
    cubic_bezier(0.05, 0.70, 0.10, 1.00, t)
}

/// Exiting elements: quick departure (`cubic-bezier(0.30, 0.00, 0.80, 0.15)`).
#[must_use]
pub fn ease_exit(t: f32) -> f32 {
    cubic_bezier(0.30, 0.00, 0.80, 0.15, t)
}

/// Emphasized state-change curve (`cubic-bezier(0.16, 1.00, 0.30, 1.00)`).
#[must_use]
pub fn ease_emphasized(t: f32) -> f32 {
    cubic_bezier(0.16, 1.00, 0.30, 1.00, t)
}

/// Interruptible linear-to-eased scalar tween that settles completely at its target.
#[derive(Debug, Clone, Copy)]
pub struct ScalarTween {
    value: f32,
    start: f32,
    target: f32,
    progress: f32,
    duration_s: f32,
    active: bool,
}

impl ScalarTween {
    #[must_use]
    pub const fn settled(value: f32) -> Self {
        Self {
            value,
            start: value,
            target: value,
            progress: 1.0,
            duration_s: 0.0,
            active: false,
        }
    }

    pub fn set_target(&mut self, target: f32, duration_s: f32, reduced: bool) {
        if (self.target - target).abs() < 1e-4 {
            return;
        }
        if reduced || duration_s <= 0.001 {
            self.value = target;
            self.start = target;
            self.target = target;
            self.progress = 1.0;
            self.duration_s = 0.0;
            self.active = false;
            return;
        }
        self.start = self.value;
        self.target = target;
        self.progress = 0.0;
        self.duration_s = duration_s;
        self.active = true;
    }

    pub fn advance(&mut self, dt_s: f32, ease: fn(f32) -> f32) -> bool {
        if !self.active {
            return false;
        }
        self.progress = (self.progress + dt_s / self.duration_s).min(1.0);
        let k = ease(self.progress);
        self.value = self.start + (self.target - self.start) * k;
        if self.progress >= 1.0 {
            self.value = self.target;
            self.active = false;
            return false;
        }
        true
    }

    #[must_use]
    pub const fn value(&self) -> f32 {
        self.value
    }

    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }
}

/// Centralized settling motion engine (Rive-inspired: zero repaints once settled).
pub struct MotionEngine {
    last_frame: Instant,
    clock_s: f32,
    pub reduced: bool,
    pub theme_dark: ScalarTween,
    pub nav_pill_index: ScalarTween,
    pub view_transition: ScalarTween,
    pub sidebar_width: ScalarTween,
    pub approval_modal: ScalarTween,
    pub palette_modal: ScalarTween,
    pub raw_log_panel: ScalarTween,
    expands: HashMap<u64, ScalarTween>,
}

impl MotionEngine {
    #[must_use]
    pub fn new(initial_dark: bool, initial_sidebar_w: f32, reduced: bool) -> Self {
        Self {
            last_frame: Instant::now(),
            clock_s: 0.0,
            reduced,
            theme_dark: ScalarTween::settled(if initial_dark { 1.0 } else { 0.0 }),
            nav_pill_index: ScalarTween::settled(0.0),
            view_transition: ScalarTween::settled(1.0),
            sidebar_width: ScalarTween::settled(initial_sidebar_w),
            approval_modal: ScalarTween::settled(0.0),
            palette_modal: ScalarTween::settled(0.0),
            raw_log_panel: ScalarTween::settled(0.0),
            expands: HashMap::new(),
        }
    }

    /// Triggers a crisp content enter fade/settle when changing navigation views.
    pub fn trigger_view_enter(&mut self, nav_index: usize) {
        self.nav_pill_index
            .set_target(nav_index as f32, DUR_NAV_S, self.reduced);
        if self.reduced {
            self.view_transition = ScalarTween::settled(1.0);
        } else {
            self.view_transition = ScalarTween {
                value: 0.0,
                start: 0.0,
                target: 1.0,
                progress: 0.0,
                duration_s: DUR_NAV_S,
                active: true,
            };
        }
    }

    /// Evaluates/updates an expandable disclosure row's smooth progress (`0.0..=1.0`).
    pub fn expand_progress(&mut self, key: u64, expanded: bool) -> f32 {
        let target = if expanded { 1.0 } else { 0.0 };
        let tween = self
            .expands
            .entry(key)
            .or_insert_with(|| ScalarTween::settled(target));
        tween.set_target(
            target,
            if expanded {
                DUR_PANEL_S
            } else {
                DUR_POPOVER_OUT_S
            },
            self.reduced,
        );
        tween.value()
    }

    /// Advances all active transitions. Returns `true` if another animation frame is needed.
    pub fn step(&mut self, active_pulse_needed: bool) -> bool {
        let now = Instant::now();
        let dt_s = now
            .duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame = now;
        if active_pulse_needed && !self.reduced {
            self.clock_s += dt_s;
        }

        let mut busy = false;
        busy |= self.theme_dark.advance(dt_s, ease_standard);
        busy |= self.nav_pill_index.advance(dt_s, ease_emphasized);
        busy |= self.view_transition.advance(dt_s, ease_enter);
        busy |= self.sidebar_width.advance(dt_s, ease_standard);
        let approval_ease = if self.approval_modal.target > self.approval_modal.start {
            ease_enter
        } else {
            ease_exit
        };
        busy |= self.approval_modal.advance(dt_s, approval_ease);
        let palette_ease = if self.palette_modal.target > self.palette_modal.start {
            ease_enter
        } else {
            ease_exit
        };
        busy |= self.palette_modal.advance(dt_s, palette_ease);
        busy |= self.raw_log_panel.advance(dt_s, ease_enter);

        for tween in self.expands.values_mut() {
            let ease = if tween.target > tween.start {
                ease_enter
            } else {
                ease_exit
            };
            busy |= tween.advance(dt_s, ease);
        }
        // Keep map bounded for long sessions once rows finish collapsing.
        if self.expands.len() > 256 {
            self.expands.retain(|_, t| t.is_active() || t.value() > 0.0);
        }

        busy || (active_pulse_needed && !self.reduced)
    }

    /// Continuous time (seconds) advanced solely during active pulses.
    #[must_use]
    pub const fn pulse_clock_s(&self) -> f32 {
        self.clock_s
    }

    /// Recommended frame wakeup interval when animations are active (~60 FPS).
    #[must_use]
    pub const fn frame_interval() -> Duration {
        Duration::from_millis(16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_curves_hit_endpoints_monotonically() {
        assert_eq!(ease_standard(0.0), 0.0);
        assert_eq!(ease_standard(1.0), 1.0);
        assert!(ease_enter(0.25) > ease_exit(0.25));
        assert!(ease_emphasized(0.5) > 0.5);
    }

    #[test]
    fn scalar_tween_settles_and_respects_reduced_motion() {
        let mut t = ScalarTween::settled(0.0);
        t.set_target(1.0, 0.1, false);
        assert!(t.is_active());
        assert!(t.advance(0.04, ease_standard));
        assert!(t.value() > 0.0 && t.value() < 1.0);
        assert!(!t.advance(0.2, ease_standard));
        assert_eq!(t.value(), 1.0);
        assert!(!t.is_active());

        t.set_target(0.0, 0.2, true);
        assert!(!t.is_active());
        assert_eq!(t.value(), 0.0);
    }
}
