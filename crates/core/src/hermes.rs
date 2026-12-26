//! Configurable Hermes / Cael agent connector model.
//! Disabled by default; never connects without explicit endpoint configuration & consent.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HermesConfig {
    pub enabled: bool,
    pub display_name: String,
    /// Authenticated HTTPS endpoint (or loopback `http://127.0.0.1:...` when `allow_loopback` is true).
    pub endpoint: String,
    pub allow_loopback: bool,
    /// Explicitly opt in to sending commands from Smooth's command palette.
    pub allow_commands: bool,
    pub poll_seconds: u32,
}

impl Default for HermesConfig {
    fn default() -> Self {
        Self { enabled: false, display_name: "Cael".into(), endpoint: String::new(), allow_loopback: false, allow_commands: false, poll_seconds: 15 }
    }
}

impl HermesConfig {
    /// Rejects non-HTTPS remote URLs, userinfo (`@`), control chars, and deceptive loopback prefixes.
    pub fn endpoint_valid(&self) -> bool {
        let e = self.endpoint.trim();
        if e.is_empty() || e.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return false;
        }
        let (is_https, rest) = if let Some(r) = e.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = e.strip_prefix("http://") {
            (false, r)
        } else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return false;
        }
        let host = if let Some(inner) = authority.strip_prefix('[') {
            let Some((h, after)) = inner.split_once(']') else { return false };
            if !after.is_empty() && !after.starts_with(':') {
                return false;
            }
            h
        } else {
            authority.split(':').next().unwrap_or("")
        };
        if host.is_empty() {
            return false;
        }
        if is_https {
            true
        } else {
            self.allow_loopback && matches!(host, "127.0.0.1" | "localhost" | "::1")
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Availability {
    #[default]
    Offline,
    Idle,
    Working,
    WaitingApproval,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScheduledTask {
    pub id: String,
    pub name: String,
    pub next_run: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecentWork {
    pub id: String,
    pub summary: String,
    pub finished_at: i64,
    pub ok: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PendingApproval {
    pub id: String,
    pub action: String,
    pub reason: String,
    pub requested_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HermesSnapshot {
    pub name: String,
    pub availability: Availability,
    pub activity: String,
    pub scheduled: Vec<ScheduledTask>,
    pub recent: Vec<RecentWork>,
    pub approvals: Vec<PendingApproval>,
    pub last_error: String,
    pub updated_at: i64,
}

impl HermesSnapshot {
    pub fn parse(json: &str, now: i64) -> Option<Self> {
        let mut s: HermesSnapshot = serde_json::from_str(json).ok()?;
        if s.updated_at == 0 {
            s.updated_at = now;
        }
        Some(s)
    }

    pub fn mock(name: &str, now: i64) -> Self {
        Self {
            name: if name.is_empty() { "Cael".into() } else { name.to_string() },
            availability: Availability::Idle,
            activity: "Monitoring Discord and Google Drive sync".into(),
            scheduled: vec![ScheduledTask { id: "sch-1".into(), name: "Morning Briefing".into(), next_run: "08:00".into(), enabled: true }],
            recent: vec![RecentWork { id: "w-1".into(), summary: "Summarized Drive design notes".into(), finished_at: now - 1800, ok: true }],
            approvals: vec![],
            last_error: String::new(),
            updated_at: now,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_endpoint_transport_security() {
        let mut c = HermesConfig::default();
        assert!(!c.endpoint_valid());
        c.endpoint = "http://remote.example.com/api".into();
        assert!(!c.endpoint_valid());
        c.endpoint = "https://cael.example.com/api".into();
        assert!(c.endpoint_valid());
        c.endpoint = "http://127.0.0.1:8787/status".into();
        assert!(!c.endpoint_valid());
        c.allow_loopback = true;
        assert!(c.endpoint_valid());
        c.endpoint = "http://[::1]:8787/status".into();
        assert!(c.endpoint_valid());
        for bad in ["http://127.0.0.1.evil.example/", "http://localhost.evil.example/", "http://127.0.0.1@evil.example/", "https://user:pass@evil.example/"] {
            c.endpoint = bad.into();
            assert!(!c.endpoint_valid(), "must reject {bad}");
        }
    }

    #[test]
    fn parses_snapshot_and_mock() {
        let m = HermesSnapshot::mock("Cael", 1000);
        let raw = serde_json::to_string(&m).unwrap();
        let parsed = HermesSnapshot::parse(&raw, 1005).unwrap();
        assert_eq!(parsed.name, "Cael");
        assert_eq!(parsed.scheduled.len(), 1);
    }
}
