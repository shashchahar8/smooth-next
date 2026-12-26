//! Pure-Rust Windows Precision Touchpad HID frame assembly and multi-finger gesture recognition.
//! Zero OS calls, zero kernel drivers, fully unit-tested.
//!
//! Because Windows 11 Raw Input (`RIDEV_INPUTSINK`) observes touchpad contacts without swallowing
//! the OS's built-in gesture actions, Smooth recommends setting Windows Settings → Touchpad →
//! Three-/Four-finger swipes to "Nothing" when enabling Smooth gestures directly.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchContact {
    pub id: u8,
    /// Normalized pad position `0.0..=1.0`.
    pub x: f32,
    pub y: f32,
    pub tip: bool,
    /// Firmware palm-rejection flag: `false` indicates an unintended palm/thumb contact.
    pub confidence: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TouchFrame {
    pub timestamp_ms: u64,
    pub contacts: Vec<TouchContact>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GestureConfig {
    /// Master opt-in switch (disabled by default so untouched installs keep zero Raw Input overhead).
    pub enabled: bool,
    pub three_finger_switch: bool,
    pub three_finger_vertical: bool,
    pub four_finger_desktop: bool,
    pub four_finger_overview: bool,
    /// Multiplier applied to normalized swipe travel (`0.5..=2.5`).
    pub sensitivity: f32,
    /// If true, swiping right moves selection forward (Windows default); false inverts direction.
    pub natural_direction: bool,
    /// Normalized travel threshold before locking onto a swipe direction (`0.02..=0.20`).
    pub deadzone: f32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            three_finger_switch: true,
            three_finger_vertical: true,
            four_finger_desktop: true,
            four_finger_overview: true,
            sensitivity: 1.0,
            natural_direction: true,
            deadzone: 0.055,
        }
    }
}

impl GestureConfig {
    pub fn clamped(mut self) -> Self {
        self.sensitivity = if self.sensitivity.is_finite() { self.sensitivity.clamp(0.5, 2.5) } else { 1.0 };
        self.deadzone = if self.deadzone.is_finite() { self.deadzone.clamp(0.02, 0.20) } else { 0.055 };
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureEvent {
    None,
    SwitchAppStart {
        progress: f32,
    },
    SwitchAppMove {
        progress: f32,
        delta_x: f32,
        velocity_x: f32,
    },
    SwitchAppEnd {
        commit: bool,
        velocity_x: f32,
    },
    SwitchAppCancel,
    SwitchDesktopStart,
    SwitchDesktopMove {
        progress: f32,
        delta_x: f32,
        velocity_x: f32,
    },
    /// `direction`: `-1` previous desktop, `0` cancelled/stay, `+1` next desktop.
    SwitchDesktopEnd {
        direction: i32,
        velocity_x: f32,
    },
    WorkspaceOverview,
    ShowDesktop,
    DismissPanel,
}

/// Assembles multi-report hybrid Precision Touchpad frames using the HID `Contact Count` field.
#[derive(Default)]
pub struct FrameAssembler {
    expected: usize,
    timestamp_ms: u64,
    pending: Vec<TouchContact>,
}

const MAX_CONTACTS: usize = 16;

impl FrameAssembler {
    pub fn push_report(&mut self, timestamp_ms: u64, reported_total: usize, contacts: &[TouchContact]) -> Option<TouchFrame> {
        if reported_total > 0 {
            self.pending.clear();
            self.expected = reported_total.min(MAX_CONTACTS);
            self.timestamp_ms = timestamp_ms;
        } else if self.expected == 0 {
            // A zero-count report ends a gesture unless it continues a split frame.
            return contacts.iter().all(|c| !c.tip).then_some(TouchFrame { timestamp_ms, contacts: vec![] });
        }
        let room = self.expected.saturating_sub(self.pending.len());
        self.pending.extend(contacts.iter().take(room).copied());
        if self.pending.len() >= self.expected {
            let mut done = std::mem::take(&mut self.pending);
            done.truncate(self.expected);
            self.expected = 0;
            Some(TouchFrame { timestamp_ms: self.timestamp_ms, contacts: done })
        } else {
            None
        }
    }
    pub fn reset(&mut self) {
        self.expected = 0;
        self.pending.clear();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Idle,
    Tracking { fingers: usize },
    AppSwitch,
    DesktopSwitch,
    VerticalFired,
}

/// Stateful multi-finger gesture recognizer with palm rejection, hysteresis, velocity tracking,
/// and safe cancellation when fingers lift unevenly.
pub struct GestureRecognizer {
    mode: Mode,
    origin: (f32, f32),
    last: (f32, f32),
    last_ms: u64,
    vel: (f32, f32),
    peak_fingers: usize,
    /// Minimum progress (`-1..=1` scale) for the current horizontal swipe.
    progress: f32,
}

impl Default for GestureRecognizer {
    fn default() -> Self {
        Self::new()
    }
}

impl GestureRecognizer {
    pub fn new() -> Self {
        Self { mode: Mode::Idle, origin: (0.0, 0.0), last: (0.0, 0.0), last_ms: 0, vel: (0.0, 0.0), peak_fingers: 0, progress: 0.0 }
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.mode, Mode::Idle)
    }

    pub fn reset(&mut self) -> GestureEvent {
        let cancel = if matches!(self.mode, Mode::AppSwitch) { GestureEvent::SwitchAppCancel } else { GestureEvent::None };
        self.mode = Mode::Idle;
        self.peak_fingers = 0;
        self.vel = (0.0, 0.0);
        self.progress = 0.0;
        cancel
    }

    pub fn feed(&mut self, frame: &TouchFrame, cfg: &GestureConfig) -> GestureEvent {
        if !cfg.enabled {
            return self.reset();
        }
        // Only count active, high-confidence (non-palm) contacts.
        let active: Vec<&TouchContact> = frame.contacts.iter().filter(|c| c.tip && c.confidence).collect();
        let n = active.len();
        if n == 0 {
            return self.finish(cfg);
        }
        let cx = active.iter().map(|c| c.x).sum::<f32>() / n as f32;
        let cy = active.iter().map(|c| c.y).sum::<f32>() / n as f32;

        match self.mode {
            Mode::Idle => {
                if n >= 3 {
                    self.mode = Mode::Tracking { fingers: n };
                    self.origin = (cx, cy);
                    self.last = (cx, cy);
                    self.last_ms = frame.timestamp_ms;
                    self.vel = (0.0, 0.0);
                    self.peak_fingers = n;
                    self.progress = 0.0;
                }
                GestureEvent::None
            }
            Mode::Tracking { fingers } => {
                if n > self.peak_fingers {
                    // Finger touchdown stagger (e.g. 3rd finger landed a frame before 4th).
                    self.peak_fingers = n;
                    self.mode = Mode::Tracking { fingers: n };
                    self.origin = (cx, cy);
                    self.last = (cx, cy);
                    self.last_ms = frame.timestamp_ms;
                    return GestureEvent::None;
                }
                if n < 3 {
                    return self.finish(cfg);
                }
                let dt = frame.timestamp_ms.saturating_sub(self.last_ms).max(1) as f32 / 1000.0;
                let dir_sign = if cfg.natural_direction { 1.0 } else { -1.0 };
                let vx = (cx - self.last.0) / dt * cfg.sensitivity * dir_sign;
                let vy = (cy - self.last.1) / dt * cfg.sensitivity;
                self.vel = (self.vel.0 * 0.45 + vx * 0.55, self.vel.1 * 0.45 + vy * 0.55);
                self.last = (cx, cy);
                self.last_ms = frame.timestamp_ms;

                let dx = (cx - self.origin.0) * cfg.sensitivity * dir_sign;
                let dy = (cy - self.origin.1) * cfg.sensitivity;
                if dx.abs() < cfg.deadzone && dy.abs() < cfg.deadzone {
                    return GestureEvent::None;
                }
                if dx.abs() >= dy.abs() * 1.15 {
                    if fingers == 3 && cfg.three_finger_switch {
                        self.mode = Mode::AppSwitch;
                        self.progress = dx * 2.5;
                        return GestureEvent::SwitchAppStart { progress: self.progress };
                    } else if fingers >= 4 && cfg.four_finger_desktop {
                        self.mode = Mode::DesktopSwitch;
                        self.progress = dx * 2.2;
                        return GestureEvent::SwitchDesktopStart;
                    }
                } else {
                    self.mode = Mode::VerticalFired;
                    if fingers >= 4 && cfg.four_finger_overview {
                        return if dy < 0.0 { GestureEvent::WorkspaceOverview } else { GestureEvent::ShowDesktop };
                    } else if fingers == 3 && cfg.three_finger_vertical {
                        return if dy < 0.0 { GestureEvent::WorkspaceOverview } else { GestureEvent::DismissPanel };
                    }
                }
                GestureEvent::None
            }
            Mode::AppSwitch | Mode::DesktopSwitch => {
                if n < 2 {
                    return self.finish(cfg);
                }
                let dt = frame.timestamp_ms.saturating_sub(self.last_ms).max(1) as f32 / 1000.0;
                let dir_sign = if cfg.natural_direction { 1.0 } else { -1.0 };
                let step = (cx - self.last.0) * cfg.sensitivity * dir_sign;
                let vx = step / dt;
                self.vel = (self.vel.0 * 0.35 + vx * 0.65, 0.0);
                self.last = (cx, cy);
                self.last_ms = frame.timestamp_ms;
                let scale = if self.mode == Mode::AppSwitch { 2.5 } else { 2.2 };
                self.progress = ((cx - self.origin.0) * cfg.sensitivity * dir_sign) * scale;
                if self.mode == Mode::AppSwitch {
                    GestureEvent::SwitchAppMove { progress: self.progress, delta_x: step * scale, velocity_x: self.vel.0 * scale }
                } else {
                    GestureEvent::SwitchDesktopMove { progress: self.progress, delta_x: step * scale, velocity_x: self.vel.0 * scale }
                }
            }
            Mode::VerticalFired => GestureEvent::None,
        }
    }

    fn finish(&mut self, _cfg: &GestureConfig) -> GestureEvent {
        let out = match self.mode {
            Mode::AppSwitch => {
                let commit = self.progress.abs() > 0.12 || self.vel.0.abs() > 0.6;
                GestureEvent::SwitchAppEnd { commit, velocity_x: self.vel.0 * 2.5 }
            }
            Mode::DesktopSwitch => {
                let score = self.progress + self.vel.0 * 0.35;
                let direction = if score > 0.32 {
                    1
                } else if score < -0.32 {
                    -1
                } else {
                    0
                };
                GestureEvent::SwitchDesktopEnd { direction, velocity_x: self.vel.0 * 2.2 }
            }
            _ => GestureEvent::None,
        };
        self.mode = Mode::Idle;
        self.peak_fingers = 0;
        self.vel = (0.0, 0.0);
        self.progress = 0.0;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fingers(t: u64, xs: &[f32], y: f32, conf: bool) -> TouchFrame {
        TouchFrame { timestamp_ms: t, contacts: xs.iter().enumerate().map(|(i, &x)| TouchContact { id: i as u8, x, y, tip: true, confidence: conf }).collect() }
    }

    #[test]
    fn hybrid_frame_assembler_combines_split_reports() {
        let mut a = FrameAssembler::default();
        let c1 = TouchContact { id: 0, x: 0.2, y: 0.5, tip: true, confidence: true };
        let c2 = TouchContact { id: 1, x: 0.4, y: 0.5, tip: true, confidence: true };
        let c3 = TouchContact { id: 2, x: 0.6, y: 0.5, tip: true, confidence: true };
        assert!(a.push_report(10, 3, &[c1, c2]).is_none());
        let f = a.push_report(10, 0, &[c3]).unwrap();
        assert!(a.push_report(20, 0, &[]).unwrap().contacts.is_empty());
        assert_eq!(f.contacts.len(), 3);
        assert_eq!(f.timestamp_ms, 10);
    }

    #[test]
    fn three_finger_horizontal_swipe_triggers_and_commits() {
        let cfg = GestureConfig { enabled: true, ..Default::default() };
        let mut r = GestureRecognizer::new();
        assert_eq!(r.feed(&fingers(0, &[0.2, 0.3, 0.4], 0.5, true), &cfg), GestureEvent::None);
        assert!(matches!(r.feed(&fingers(16, &[0.32, 0.42, 0.52], 0.5, true), &cfg), GestureEvent::SwitchAppStart { progress } if progress > 0.25));
        let ev = r.feed(&fingers(32, &[0.45, 0.55, 0.65], 0.5, true), &cfg);
        assert!(matches!(ev, GestureEvent::SwitchAppMove { progress, .. } if progress > 0.5));
        let end = r.feed(&TouchFrame { timestamp_ms: 48, contacts: vec![] }, &cfg);
        assert!(matches!(end, GestureEvent::SwitchAppEnd { commit: true, .. }));
    }

    #[test]
    fn palm_contacts_are_ignored() {
        let cfg = GestureConfig { enabled: true, ..Default::default() };
        let mut r = GestureRecognizer::new();
        assert_eq!(r.feed(&fingers(0, &[0.1, 0.2, 0.3], 0.5, false), &cfg), GestureEvent::None);
        assert_eq!(r.feed(&fingers(16, &[0.4, 0.5, 0.6], 0.5, false), &cfg), GestureEvent::None);
        assert!(!r.is_active());
    }

    #[test]
    fn four_finger_horizontal_and_vertical_gestures() {
        let cfg = GestureConfig { enabled: true, ..Default::default() };
        let mut r = GestureRecognizer::new();
        r.feed(&fingers(0, &[0.1, 0.2, 0.3, 0.4], 0.5, true), &cfg);
        assert_eq!(r.feed(&fingers(16, &[0.25, 0.35, 0.45, 0.55], 0.5, true), &cfg), GestureEvent::SwitchDesktopStart);
        r.feed(&fingers(32, &[0.45, 0.55, 0.65, 0.75], 0.5, true), &cfg);
        assert!(matches!(r.feed(&TouchFrame { timestamp_ms: 48, contacts: vec![] }, &cfg), GestureEvent::SwitchDesktopEnd { direction: 1, .. }));

        // Vertical swipe up -> WorkspaceOverview
        r.feed(&fingers(100, &[0.1, 0.2, 0.3, 0.4], 0.7, true), &cfg);
        assert_eq!(r.feed(&fingers(120, &[0.1, 0.2, 0.3, 0.4], 0.5, true), &cfg), GestureEvent::WorkspaceOverview);
    }

    #[test]
    fn disabled_config_resets_and_emits_cancel() {
        let on = GestureConfig { enabled: true, ..Default::default() };
        let off = GestureConfig { enabled: false, ..Default::default() };
        let mut r = GestureRecognizer::new();
        r.feed(&fingers(0, &[0.2, 0.3, 0.4], 0.5, true), &on);
        assert!(matches!(r.feed(&fingers(16, &[0.32, 0.42, 0.52], 0.5, true), &on), GestureEvent::SwitchAppStart { progress } if progress > 0.25));
        assert_eq!(r.feed(&fingers(32, &[0.4, 0.5, 0.6], 0.5, true), &off), GestureEvent::SwitchAppCancel);
    }
}
