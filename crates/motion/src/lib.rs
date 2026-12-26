//! Springs that can be interrupted at any moment without a jump, and the motion
//! tokens the shell is built from. No OS code.

use std::time::{Duration, Instant};

/// A mass-1 spring. `omega` is the undamped angular frequency in rad/s, `zeta` the damping ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub omega: f32,
    pub zeta: f32,
}

impl Spring {
    pub const fn new(omega: f32, zeta: f32) -> Self {
        Self { omega, zeta }
    }

    /// What Windows calls the period of a spring animation. Despite the name it is not the time of
    /// one oscillation but the inverse of the angular frequency (measured, not documented).
    pub fn period(&self) -> Duration {
        Duration::from_secs_f32(1.0 / self.omega)
    }

    /// Position and velocity `t` seconds after starting at `x0` with velocity `v0`.
    pub fn sample(&self, x0: f32, v0: f32, target: f32, t: f32) -> (f32, f32) {
        let (w, z, d) = (self.omega, self.zeta, x0 - target);
        if t <= 0.0 {
            return (x0, v0);
        }
        if (z - 1.0).abs() < 1e-3 {
            let c = v0 + w * d;
            let e = (-w * t).exp();
            return (target + (d + c * t) * e, (c - w * (d + c * t)) * e);
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * t).exp();
            let b = (v0 + z * w * d) / wd;
            let (s, c) = (wd * t).sin_cos();
            let x = e * (d * c + b * s);
            let v = -z * w * x + e * wd * (b * c - d * s);
            return (target + x, v);
        }
        let q = w * (z * z - 1.0).sqrt();
        let (r1, r2) = (-z * w + q, -z * w - q);
        let c2 = (v0 - r1 * d) / (r2 - r1);
        let c1 = d - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }

    /// Time until the envelope is within `eps` of the travelled distance.
    pub fn settle(&self, eps: f32) -> f32 {
        let decay = if self.zeta <= 1.0 { self.zeta * self.omega } else { self.omega * (self.zeta - (self.zeta * self.zeta - 1.0).sqrt()) };
        -eps.ln() / decay
    }

    pub fn overshoot(&self) -> f32 {
        if self.zeta >= 1.0 {
            0.0
        } else {
            (-self.zeta * std::f32::consts::PI / (1.0 - self.zeta * self.zeta).sqrt()).exp()
        }
    }
}

/// A value on a spring. Mirrors what the compositor runs, so a new target can start
/// from the exact position and velocity on screen.
#[derive(Clone, Copy, Debug)]
pub struct Animated {
    pub spring: Spring,
    from: f32,
    velocity: f32,
    target: f32,
    start: Instant,
    instant: bool,
}

impl Animated {
    pub fn new(value: f32) -> Self {
        Self { spring: Spring::new(15.0, 1.0), from: value, velocity: 0.0, target: value, start: Instant::now(), instant: true }
    }
    pub fn target(&self) -> f32 {
        self.target
    }
    pub fn at(&self, now: Instant) -> (f32, f32) {
        if self.instant {
            return (self.target, 0.0);
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32();
        if t > self.spring.settle(0.0005) {
            return (self.target, 0.0);
        }
        self.spring.sample(self.from, self.velocity, self.target, t)
    }
    pub fn value(&self, now: Instant) -> f32 {
        self.at(now).0
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.instant || now.saturating_duration_since(self.start).as_secs_f32() > self.spring.settle(0.0005)
    }
    pub fn set(&mut self, value: f32) {
        *self = Self { target: value, from: value, velocity: 0.0, instant: true, ..*self };
    }
    /// Head for `target`, keeping position and velocity. Returns the starting velocity.
    pub fn go(&mut self, now: Instant, target: f32, spring: Option<Spring>) -> f32 {
        let Some(spring) = spring else {
            self.set(target);
            return 0.0;
        };
        let (x, v) = self.at(now);
        *self = Self { spring, from: x, velocity: v, target, start: now, instant: (x - target).abs() < 1e-4 && v.abs() < 1e-3 };
        v
    }
    /// Head for `target` preserving current position while injecting an external release velocity
    /// (for example, from a Precision Touchpad swipe or scroll fling).
    pub fn go_with_velocity(&mut self, now: Instant, target: f32, velocity: f32, spring: Option<Spring>) -> f32 {
        let Some(spring) = spring else {
            self.set(target);
            return 0.0;
        };
        let (x, _) = self.at(now);
        let v = if velocity.is_finite() { velocity.clamp(-20_000.0, 20_000.0) } else { 0.0 };
        *self = Self { spring, from: x, velocity: v, target, start: now, instant: (x - target).abs() < 1e-4 && v.abs() < 1e-3 };
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Springy,
    Calm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Speed {
    Relaxed,
    #[default]
    Normal,
    Snappy,
}

/// Adaptive animation quality tier based on power state, display refresh rate, and accessibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Quality {
    #[default]
    Full,
    /// Battery saver or low-power mode: disables overshoot flourishes and parallax while keeping springs smooth.
    Balanced,
    /// Windows "Animation effects" disabled: instant transitions with minimal short fades.
    Reduced,
}

impl Quality {
    pub fn choose(reduced_motion: bool, battery_saver: bool, refresh_hz: u32) -> Self {
        if reduced_motion {
            Self::Reduced
        } else if battery_saver || refresh_hz < 50 {
            Self::Balanced
        } else {
            Self::Full
        }
    }
}

/// Nominal display frame budget in milliseconds (clamped for 24–360 Hz displays).
pub fn frame_budget_ms(refresh_hz: u32) -> f32 {
    let hz = refresh_hz.clamp(24, 360) as f32;
    1000.0 / hz
}

/// Asymptotic rubber-band resistance for overscrolling past a swipe or carousel boundary.
/// Matches tactile physical feel without hard clamping.
pub fn rubber_band(offset: f32, dimension: f32, coeff: f32) -> f32 {
    if dimension <= 0.0 || coeff <= 0.0 || !offset.is_finite() {
        return 0.0;
    }
    let sign = offset.signum();
    let d = offset.abs();
    let c = coeff.clamp(0.05, 1.0);
    sign * (1.0 - 1.0 / ((d * c / dimension) + 1.0)) * dimension
}

/// Projects a resting position after exponential deceleration (e.g. `deceleration_rate = 0.998` per ms).
pub fn snap_projection(pos: f32, velocity_per_sec: f32, deceleration_rate: f32) -> f32 {
    if !pos.is_finite() || !velocity_per_sec.is_finite() {
        return pos;
    }
    let rate = deceleration_rate.clamp(0.8, 0.9995);
    let travel = (velocity_per_sec / 1000.0) * rate / (1.0 - rate);
    pos + travel
}

/// Subtle bounded parallax offset in logical pixels; zero under Calm style or reduced motion.
pub fn parallax_offset(normalized: f32, max_px: f32, motion: Motion) -> f32 {
    if motion.reduced || motion.style == Style::Calm || !normalized.is_finite() || !max_px.is_finite() {
        return 0.0;
    }
    normalized.clamp(-1.0, 1.0) * max_px.abs().min(24.0)
}

/// Every duration and spring in the shell comes from here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Motion {
    pub style: Style,
    pub speed: Speed,
    /// Windows' "Animation effects" is off: everything arrives at once.
    pub reduced: bool,
}

impl Motion {
    /// Returns a motion profile adjusted for battery saver without mutating user style preferences.
    pub fn with_quality(self, q: Quality) -> Self {
        match q {
            Quality::Full => self,
            Quality::Balanced => Self { style: Style::Calm, ..self },
            Quality::Reduced => Self { reduced: true, ..self },
        }
    }
    fn k(&self) -> f32 {
        match self.speed {
            Speed::Relaxed => 0.72,
            Speed::Normal => 1.0,
            Speed::Snappy => 1.4,
        }
    }
    fn spring(&self, omega: f32, zeta: f32) -> Option<Spring> {
        if self.reduced {
            return None;
        }
        let zeta = if self.style == Style::Calm { 1.0 } else { zeta };
        Some(Spring::new(omega * self.k(), zeta))
    }
    fn time(&self, ms: f32) -> Duration {
        if self.reduced {
            Duration::ZERO
        } else {
            Duration::from_secs_f32(ms / 1000.0 / self.k())
        }
    }
    /// The pill growing into a panel, an island opening.
    pub fn panel(&self) -> Option<Spring> {
        self.spring(15.0, 0.78)
    }
    /// Shrinking back never overshoots: a bounce on the way out reads as a glitch.
    pub fn retreat(&self) -> Option<Spring> {
        self.spring(19.0, 1.0)
    }
    /// Selection rings, dragged things finding their place, icon magnification.
    pub fn follow(&self) -> Option<Spring> {
        self.spring(22.0, 0.82)
    }
    /// Alt+Tab switcher entering with immediate response and subtle settling.
    pub fn switcher_in(&self) -> Option<Spring> {
        self.spring(24.0, 0.86)
    }
    /// Alt+Tab switcher dismissing crisply with zero overshoot.
    pub fn switcher_out(&self) -> Option<Spring> {
        self.spring(28.0, 1.0)
    }
    /// Selection highlight gliding between window previews during rapid Tab or gesture navigation.
    pub fn switcher_select(&self) -> Option<Spring> {
        self.spring(27.0, 0.84)
    }
    /// Horizontal transition between virtual desktops / workspaces.
    pub fn workspace_slide(&self) -> Option<Spring> {
        self.spring(18.0, 0.88)
    }
    /// Settle spring tuned slightly faster when releasing a fast swipe gesture.
    pub fn gesture_settle(&self, speed_normalized: f32) -> Option<Spring> {
        let boost = 1.0 + speed_normalized.abs().clamp(0.0, 1.5) * 0.25;
        self.spring(20.0 * boost, 0.88)
    }
    pub fn content_in(&self) -> Duration {
        self.time(150.0)
    }
    pub fn content_out(&self) -> Duration {
        self.time(80.0)
    }
    pub fn popover(&self) -> Duration {
        self.time(140.0)
    }
    /// Coming over the edge of the screen. `near` is 1 at the pointer and falls to 0 far from it:
    /// what is close swings the most, so the bar looks fullest where the pointer is.
    pub fn emerge(&self, near: f32) -> Option<Spring> {
        self.spring(23.0 + 4.0 * near, 0.78 - 0.24 * near)
    }
    /// Going back over it.
    pub fn sink(&self) -> Option<Spring> {
        self.spring(24.0, 1.0)
    }
    /// When the wave that starts at the pointer gets `far` away from it.
    pub fn wave(&self, far: f32) -> Duration {
        self.time((far / 8.0).clamp(0.0, 120.0))
    }
    /// Something small that was let go, or has just appeared.
    pub fn bounce(&self) -> Option<Spring> {
        self.spring(25.0, 0.42)
    }
    /// What hangs on the pointer swings back.
    pub fn swing(&self) -> Option<Spring> {
        self.spring(13.0, 0.5)
    }
    /// One hop of an icon, from the ground to the ground.
    pub fn hop(&self) -> Duration {
        if self.style == Style::Calm {
            Duration::ZERO
        } else {
            self.time(520.0)
        }
    }
    /// Light spreading from a click.
    pub fn bloom(&self) -> Duration {
        self.time(420.0)
    }
    /// A picture on its way across the screen; not at all for those who like it calm.
    pub fn flight(&self) -> Duration {
        if self.style == Style::Calm {
            Duration::ZERO
        } else {
            self.time(560.0)
        }
    }
    /// Hover and press feedback drawn by the app itself.
    pub fn feedback(&self) -> Option<Spring> {
        self.spring(32.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrives_and_overshoots_as_configured() {
        let s = Spring::new(15.0, 0.7);
        let peak = (0..2000).map(|i| s.sample(0.0, 0.0, 1.0, i as f32 / 1000.0).0).fold(0.0, f32::max);
        assert!((peak - 1.0 - s.overshoot()).abs() < 1e-3);
        assert!((s.sample(0.0, 0.0, 1.0, 3.0).0 - 1.0).abs() < 1e-4);
    }

    #[test]
    fn velocity_is_the_derivative() {
        for z in [0.5, 0.8, 1.0, 1.6] {
            let s = Spring::new(12.0, z);
            let h = 1e-3;
            for t in [0.05f32, 0.2, 0.5] {
                let d = (s.sample(3.0, -4.0, 8.0, t + h).0 - s.sample(3.0, -4.0, 8.0, t - h).0) / (2.0 * h);
                assert!((d - s.sample(3.0, -4.0, 8.0, t).1).abs() < 0.05, "zeta {z} t {t}");
            }
        }
    }

    #[test]
    fn interrupting_does_not_jump() {
        let t0 = Instant::now();
        let mut a = Animated::new(0.0);
        a.go(t0, 100.0, Some(Spring::new(15.0, 0.75)));
        let mid = t0 + Duration::from_millis(90);
        let (x, v) = a.at(mid);
        a.go(mid, 20.0, Some(Spring::new(19.0, 1.0)));
        let (x2, v2) = a.at(mid);
        assert!((x - x2).abs() < 1e-3 && (v - v2).abs() < 1e-2 && v > 0.0);
    }

    #[test]
    fn velocity_handoff_preserves_position_and_uses_release_velocity() {
        let t0 = Instant::now();
        let mut a = Animated::new(10.0);
        a.go_with_velocity(t0, 100.0, 650.0, Motion::default().gesture_settle(1.0));
        let (x, v) = a.at(t0);
        assert!((x - 10.0).abs() < 1e-3);
        assert!((v - 650.0).abs() < 1e-2);
        assert!((a.value(t0 + Duration::from_secs(2)) - 100.0).abs() < 1e-2);
    }

    #[test]
    fn rubber_band_is_monotonic_and_bounded() {
        let dim = 200.0;
        let r1 = rubber_band(50.0, dim, 0.55);
        let r2 = rubber_band(500.0, dim, 0.55);
        assert!(r1 > 0.0 && r2 > r1 && r2 < dim);
        assert_eq!(rubber_band(-50.0, dim, 0.55), -r1);
        assert_eq!(rubber_band(10.0, 0.0, 0.55), 0.0);
    }

    #[test]
    fn snap_projection_follows_momentum() {
        assert!(snap_projection(0.0, 1000.0, 0.998) > 0.0);
        assert!(snap_projection(0.0, -1000.0, 0.998) < 0.0);
        assert!((snap_projection(42.0, 0.0, 0.998) - 42.0).abs() < 1e-5);
    }

    #[test]
    fn adaptive_quality_and_refresh_budgets() {
        assert_eq!(Quality::choose(true, false, 120), Quality::Reduced);
        assert_eq!(Quality::choose(false, true, 120), Quality::Balanced);
        assert_eq!(Quality::choose(false, false, 120), Quality::Full);
        assert!((frame_budget_ms(120) - 8.3333).abs() < 0.01);
        assert!((frame_budget_ms(60) - 16.6667).abs() < 0.01);
        let m = Motion::default().with_quality(Quality::Balanced);
        assert_eq!(m.style, Style::Calm);
        assert_eq!(parallax_offset(1.0, 10.0, m), 0.0);
        assert_eq!(parallax_offset(0.5, 8.0, Motion::default()), 4.0);
    }

    #[test]
    fn reduced_motion_is_instant() {
        let m = Motion { reduced: true, ..Default::default() };
        assert!(m.panel().is_none() && m.content_in().is_zero());
        assert!(m.switcher_in().is_none() && m.switcher_out().is_none() && m.workspace_slide().is_none());
        let mut a = Animated::new(0.0);
        a.go(Instant::now(), 5.0, m.panel());
        assert_eq!(a.value(Instant::now()), 5.0);
    }

    #[test]
    fn the_wave_starts_at_the_pointer() {
        let m = Motion::default();
        assert!(m.wave(0.0).is_zero() && m.wave(-5.0).is_zero());
        assert!(m.wave(100.0) < m.wave(300.0) && m.wave(1e6) <= Duration::from_millis(121));
        assert!(m.emerge(1.0).unwrap().overshoot() > m.emerge(0.0).unwrap().overshoot());
    }

    #[test]
    fn calm_never_overshoots() {
        let m = Motion { style: Style::Calm, ..Default::default() };
        assert_eq!(m.panel().unwrap().overshoot(), 0.0);
        assert_eq!(m.emerge(1.0).unwrap().overshoot(), 0.0);
        assert_eq!(m.switcher_in().unwrap().overshoot(), 0.0);
        assert_eq!(m.switcher_out().unwrap().overshoot(), 0.0);
        assert_eq!(m.workspace_slide().unwrap().overshoot(), 0.0);
        assert!(m.hop().is_zero());
    }
}
