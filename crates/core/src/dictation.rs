//! Optional push-to-talk voice dictation state machine (no OS code, no background recording).
//! Privacy invariants:
//! - Recording ONLY starts from an explicit user push-to-talk press.
//! - Audio is never retained on disk or sent to a remote endpoint without explicit consent.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DictationProvider {
    #[default]
    WindowsLocal,
    WhisperLocal,
    /// Opt-in cloud transcription endpoint (requires explicit consent flag).
    CloudApi,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfig {
    pub enabled: bool,
    pub provider: DictationProvider,
    pub allow_cloud_upload: bool,
    /// BCP-47 language tag (e.g. "en-AU", "en-US", "pl-PL").
    pub language: String,
    pub max_seconds: u32,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self { enabled: false, provider: DictationProvider::WindowsLocal, allow_cloud_upload: false, language: "en-US".into(), max_seconds: 60 }
    }
}

impl DictationConfig {
    pub fn can_transmit(&self) -> bool {
        self.enabled && self.provider == DictationProvider::CloudApi && self.allow_cloud_upload
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DictationState {
    #[default]
    Idle,
    Listening {
        started_ms: u64,
    },
    Transcribing,
    Ready(String),
    Error(String),
}

impl DictationState {
    pub fn mic_active(&self) -> bool {
        matches!(self, Self::Listening { .. })
    }
    pub fn press(&mut self, cfg: &DictationConfig, now_ms: u64) {
        if !cfg.enabled {
            *self = Self::Idle;
            return;
        }
        if self.mic_active() {
            return;
        }
        *self = Self::Listening { started_ms: now_ms };
    }
    pub fn release(&mut self) {
        if self.mic_active() {
            *self = Self::Transcribing;
        }
    }
    pub fn cancel(&mut self) {
        *self = Self::Idle;
    }
    pub fn finish(&mut self, text: String) {
        *self = if text.trim().is_empty() { Self::Idle } else { Self::Ready(text.trim().to_string()) };
    }
    pub fn fail(&mut self, err: String) {
        *self = Self::Error(err);
    }
    pub fn timed_out(&self, cfg: &DictationConfig, now_ms: u64) -> bool {
        match self {
            Self::Listening { started_ms } => now_ms.saturating_sub(*started_ms) >= cfg.max_seconds.clamp(5, 300) as u64 * 1000,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_dictation_never_records() {
        let cfg = DictationConfig::default();
        let mut s = DictationState::default();
        s.press(&cfg, 100);
        assert!(!s.mic_active());
        assert!(!cfg.can_transmit());
    }

    #[test]
    fn push_to_talk_lifecycle_and_timeout() {
        let cfg = DictationConfig { enabled: true, max_seconds: 10, ..Default::default() };
        let mut s = DictationState::default();
        s.press(&cfg, 1_000);
        assert!(s.mic_active());
        assert!(!s.timed_out(&cfg, 5_000));
        assert!(s.timed_out(&cfg, 11_000));
        s.release();
        assert_eq!(s, DictationState::Transcribing);
        s.finish("  Hello world  ".into());
        assert_eq!(s, DictationState::Ready("Hello world".into()));
    }
}
