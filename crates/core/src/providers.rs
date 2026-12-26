//! Lightweight modular provider & event contract for Smooth Next.
//! No dynamic binary plugins, no untrusted code execution, zero overhead for disabled modules.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModuleKind {
    Switcher,
    Gestures,
    Workspaces,
    GoogleCalendar,
    GoogleTasks,
    HermesAgent,
    LocalOcr,
    VoiceDictation,
    AiLimits,
    Search,
    Clipboard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleStatus {
    pub kind: ModuleKind,
    pub name: &'static str,
    pub enabled: bool,
    pub requires_network: bool,
    pub experimental: bool,
}

/// Fault-isolated event envelope routed across shell subsystems.
#[derive(Clone, Debug, PartialEq)]
pub enum ShellEvent {
    WorkspaceChanged { index: usize, name: String },
    GoogleSynced { events: usize, tasks: usize },
    HermesUpdated { name: String, approvals: usize },
    GestureTriggered(&'static str),
    ModuleFailed { kind: ModuleKind, reason: String },
}

/// Returns the static inventory of Smooth Next modules reflecting current configuration flags.
pub fn registry(cfg: &crate::config::Config) -> Vec<ModuleStatus> {
    vec![
        ModuleStatus { kind: ModuleKind::Switcher, name: "Alt+Tab Switcher", enabled: cfg.general.alt_tab, requires_network: false, experimental: false },
        ModuleStatus { kind: ModuleKind::Gestures, name: "Precision Touchpad Gestures", enabled: cfg.gestures.enabled, requires_network: false, experimental: true },
        ModuleStatus { kind: ModuleKind::Workspaces, name: "Workspaces", enabled: cfg.workspaces.enabled, requires_network: false, experimental: false },
        ModuleStatus { kind: ModuleKind::GoogleCalendar, name: "Google Calendar", enabled: cfg.google.enabled && cfg.google.sync_calendar, requires_network: true, experimental: false },
        ModuleStatus { kind: ModuleKind::GoogleTasks, name: "Google Tasks", enabled: cfg.google.enabled && cfg.google.sync_tasks, requires_network: true, experimental: false },
        ModuleStatus { kind: ModuleKind::HermesAgent, name: "Hermes / Cael Connector", enabled: cfg.hermes.enabled, requires_network: true, experimental: true },
        ModuleStatus { kind: ModuleKind::LocalOcr, name: "Local Screenshot OCR", enabled: true, requires_network: false, experimental: false },
        ModuleStatus { kind: ModuleKind::VoiceDictation, name: "Voice Dictation", enabled: cfg.dictation.enabled, requires_network: cfg.dictation.can_transmit(), experimental: true },
        ModuleStatus { kind: ModuleKind::AiLimits, name: "AI Provider Limits", enabled: cfg.ai.t3 || cfg.ai.codex || !cfg.ai.sources.is_empty(), requires_network: false, experimental: false },
        ModuleStatus { kind: ModuleKind::Search, name: "Universal Search", enabled: true, requires_network: false, experimental: false },
        ModuleStatus { kind: ModuleKind::Clipboard, name: "Clipboard Manager", enabled: cfg.feeds.clipboard, requires_network: false, experimental: false },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_disables_optional_network_and_experimental_modules() {
        let cfg = crate::config::Config::default();
        let mods = registry(&cfg);
        let find = |k| mods.iter().find(|m| m.kind == k).unwrap();
        assert!(!find(ModuleKind::GoogleCalendar).enabled);
        assert!(!find(ModuleKind::HermesAgent).enabled);
        assert!(!find(ModuleKind::Gestures).enabled);
        assert!(!find(ModuleKind::VoiceDictation).enabled);
        assert!(find(ModuleKind::Switcher).enabled);
        assert!(find(ModuleKind::Workspaces).enabled);
    }
}
