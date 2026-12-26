//! Pure-Rust Google Calendar v3, Google Tasks v1, and OAuth 2.0 Desktop App PKCE implementation.
//! Zero hardcoded secrets, zero OS calls, read-only scopes by default, offline-first sync state.
use crate::date::{Date, DAY};
use crate::ics::Event;
use crate::search::encode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Browser-only shortcut. Keep is separate from the Calendar and Tasks OAuth grant.
pub const KEEP_URL: &str = "https://keep.google.com/";
pub const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const CALENDAR_BASE: &str = "https://www.googleapis.com/calendar/v3";
pub const TASKS_BASE: &str = "https://tasks.googleapis.com/tasks/v1";

pub const SCOPE_CALENDAR_READ: &str = "https://www.googleapis.com/auth/calendar.readonly";
pub const SCOPE_CALENDAR_WRITE: &str = "https://www.googleapis.com/auth/calendar.events";
pub const SCOPE_TASKS_READ: &str = "https://www.googleapis.com/auth/tasks.readonly";
pub const SCOPE_TASKS_WRITE: &str = "https://www.googleapis.com/auth/tasks";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleConfig {
    pub enabled: bool,
    /// User-supplied Google Cloud Desktop OAuth 2.0 Client ID (never hardcoded in Smooth).
    pub client_id: String,
    pub sync_calendar: bool,
    pub sync_tasks: bool,
    /// Optional opt-in write consent for creating events/tasks from Smooth.
    pub allow_write: bool,
    /// Calendar IDs hidden by the user.
    pub hidden_calendars: Vec<String>,
    /// Minutes before a meeting to surface a reminder in the pill (0 disables).
    pub reminder_minutes: u32,
    /// Sync interval in minutes (clamped 5..=120).
    pub sync_minutes: u32,
}

impl Default for GoogleConfig {
    fn default() -> Self {
        Self { enabled: false, client_id: String::new(), sync_calendar: true, sync_tasks: true, allow_write: false, hidden_calendars: vec![], reminder_minutes: 10, sync_minutes: 15 }
    }
}

impl GoogleConfig {
    pub fn scopes(&self) -> Vec<&'static str> {
        let mut s = vec![];
        if self.sync_calendar {
            s.push(if self.allow_write { SCOPE_CALENDAR_WRITE } else { SCOPE_CALENDAR_READ });
            if self.allow_write {
                s.push(SCOPE_CALENDAR_READ);
            }
        }
        if self.sync_tasks {
            s.push(if self.allow_write { SCOPE_TASKS_WRITE } else { SCOPE_TASKS_READ });
        }
        s
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SyncStatus {
    #[default]
    Disconnected,
    Syncing,
    Synced {
        at: i64,
    },
    Offline {
        cached_at: i64,
    },
    AuthExpired,
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalendarMeta {
    pub id: String,
    pub summary: String,
    pub color: String,
    pub primary: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RichEvent {
    pub id: String,
    pub calendar_id: String,
    pub title: String,
    pub location: String,
    /// Meeting URL (Google Meet, Zoom, Teams, Webex) if present.
    pub join_url: String,
    /// Local seconds.
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub recurring: bool,
}

impl RichEvent {
    pub fn to_ics_event(&self) -> Event {
        Event {
            title: self.title.clone(),
            place: if !self.location.is_empty() {
                self.location.clone()
            } else if !self.join_url.is_empty() {
                "Online meeting".into()
            } else {
                String::new()
            },
            start: self.start,
            end: self.end,
            all_day: self.all_day,
        }
    }
    /// True if this meeting begins within `reminder_minutes` from `now`.
    pub fn upcoming_within(&self, now: i64, reminder_minutes: u32) -> bool {
        if self.all_day || reminder_minutes == 0 {
            return false;
        }
        let Some(delta) = self.start.checked_sub(now) else { return false };
        delta > 0 && delta <= reminder_minutes as i64 * 60
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GoogleTask {
    pub id: String,
    pub list_id: String,
    pub list_title: String,
    pub title: String,
    pub notes: String,
    pub due: Option<i64>,
    pub done: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoogleCache {
    pub calendars: Vec<CalendarMeta>,
    pub events: Vec<RichEvent>,
    pub tasks: Vec<GoogleTask>,
    /// Per-calendar incremental sync token from Google Calendar API v3.
    pub sync_tokens: std::collections::BTreeMap<String, String>,
    pub synced_at: i64,
}

/// Searches cached Google Calendar events by title or location.
pub fn search_events<'a>(events: &'a [RichEvent], query: &str) -> Vec<&'a RichEvent> {
    let q = query.trim();
    if q.is_empty() {
        return vec![];
    }
    let mut scored: Vec<(i32, &'a RichEvent)> = events
        .iter()
        .filter_map(|e| {
            let s = crate::search::score(q, &e.title).max(crate::search::score(q, &e.location).map(|x| x - 40))?;
            Some((s, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.start.cmp(&b.1.start)));
    scored.into_iter().map(|x| x.1).collect()
}

/// Builds the OAuth 2.0 PKCE authorization URL (RFC 7636 `S256`).
pub fn auth_url(client_id: &str, redirect_uri: &str, scopes: &[&str], state: &str, code_challenge: &str) -> String {
    format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        encode(client_id),
        encode(redirect_uri),
        encode(&scopes.join(" ")),
        encode(state),
        encode(code_challenge)
    )
}

/// Form body for exchanging an authorization code + PKCE verifier for tokens.
pub fn token_exchange_body(client_id: &str, code: &str, redirect_uri: &str, code_verifier: &str) -> String {
    format!("client_id={}&code={}&redirect_uri={}&code_verifier={}&grant_type=authorization_code", encode(client_id), encode(code), encode(redirect_uri), encode(code_verifier))
}

/// Form body for refreshing an access token.
pub fn token_refresh_body(client_id: &str, refresh_token: &str) -> String {
    format!("client_id={}&refresh_token={}&grant_type=refresh_token", encode(client_id), encode(refresh_token))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    pub expires_at: i64,
}

pub fn parse_token_response(json: &str, now: i64, fallback_refresh: &str) -> Option<TokenSet> {
    let v: Value = serde_json::from_str(json).ok()?;
    let access_token = v.get("access_token")?.as_str()?.to_string();
    let expires_in = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600).clamp(60, 86_400 * 30);
    let refresh_token = v.get("refresh_token").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(fallback_refresh).to_string();
    Some(TokenSet { access_token, refresh_token, expires_at: now.saturating_add(expires_in) })
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Extracts `code` and validates `state` from a `GET /callback?code=...&state=... HTTP/1.1` request line.
pub fn parse_callback(request_line: &str, expected_state: &str) -> Result<String, &'static str> {
    if expected_state.is_empty() {
        return Err("Missing expected state");
    }
    let mut parts = request_line.split_whitespace();
    if parts.next() != Some("GET") {
        return Err("Unsupported callback method");
    }
    let target = parts.next().ok_or("Malformed callback request")?;
    let (path, query) = target.split_once('?').ok_or("Missing query parameters")?;
    if path != "/callback" {
        return Err("Unexpected callback path");
    }
    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else { continue };
        match k {
            "error" => return Err("Authorization denied"),
            "code" => {
                if code.is_some() {
                    return Err("Duplicate code parameter");
                }
                code = Some(percent_decode(v));
            }
            "state" => {
                if state.is_some() {
                    return Err("Duplicate state parameter");
                }
                state = Some(percent_decode(v));
            }
            _ => {}
        }
    }
    let Some(state) = state else { return Err("OAuth state mismatch") };
    if !ct_eq(state.as_bytes(), expected_state.as_bytes()) {
        return Err("OAuth state mismatch");
    }
    code.filter(|c| !c.is_empty()).ok_or("Missing authorization code")
}

/// Parses RFC 3339 date-time or `YYYY-MM-DD` date into Unix seconds (UTC) and `all_day` flag.
pub fn parse_rfc3339(s: &str) -> Option<(i64, bool)> {
    let s = s.trim();
    if s.len() == 10 {
        let d = Date::parse(s)?;
        if !(1970..=2100).contains(&d.y) {
            return None;
        }
        return Some((d.days().checked_mul(DAY)?, true));
    }
    let d = Date::parse(s.get(..10)?)?;
    if !(1970..=2100).contains(&d.y) {
        return None;
    }
    let b = s.as_bytes();
    let sep = *b.get(10)?;
    if (sep != b'T' && sep != b' ') || b.get(13).copied() != Some(b':') {
        return None;
    }
    let hh = s.get(11..13)?.parse::<i64>().ok()?;
    let mm = s.get(14..16)?.parse::<i64>().ok()?;
    let ss = if b.get(16).copied() == Some(b':') { s.get(17..19).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0) } else { 0 };
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut t = d.days().checked_mul(DAY)?.checked_add(hh * 3600 + mm * 60 + ss)?;
    let rest = s.get(19..).unwrap_or("");
    if let Some(pos) = rest.find(['+', '-']) {
        let sign = if rest.as_bytes()[pos] == b'-' { -1 } else { 1 };
        let z = &rest[pos + 1..];
        let zh = z.get(..2).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
        let zm = z.get(3..5).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
        if zh <= 23 && zm <= 59 {
            t = t.checked_sub(sign * (zh * 3600 + zm * 60))?;
        }
    }
    Some((t, false))
}

fn is_meeting_url(raw: &str) -> bool {
    let t = raw.trim();
    if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some(rest) = t.strip_prefix("https://") else { return false };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    (host == "meet.google.com" && !path.is_empty())
        || ((host == "zoom.us" || host.ends_with(".zoom.us")) && path.starts_with("j/"))
        || host == "teams.microsoft.com"
        || (host == "webex.com" || host.ends_with(".webex.com"))
}

/// Extracts Google Meet, Zoom, Microsoft Teams, or Webex join URLs from event fields using strict host matching.
pub fn extract_meeting_url(hangout: &str, location: &str, description: &str) -> String {
    let h = hangout.trim();
    if is_meeting_url(h) {
        return h.to_string();
    }
    for hay in [location, description] {
        for token in hay.split_whitespace() {
            let t = token.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | ',' | ';' | '"' | '\''));
            if is_meeting_url(t) {
                return t.to_string();
            }
        }
    }
    String::new()
}

pub fn parse_calendar_list(json: &str) -> Vec<CalendarMeta> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    let Some(items) = v.get("items").and_then(Value::as_array) else { return vec![] };
    items
        .iter()
        .filter_map(|c| {
            Some(CalendarMeta {
                id: c.get("id")?.as_str()?.to_string(),
                summary: c.get("summaryOverride").or_else(|| c.get("summary")).and_then(Value::as_str).unwrap_or("Calendar").to_string(),
                color: c.get("backgroundColor").and_then(Value::as_str).unwrap_or("#7aa2f7").to_string(),
                primary: c.get("primary").and_then(Value::as_bool).unwrap_or(false),
                selected: c.get("selected").and_then(Value::as_bool).unwrap_or(true),
            })
        })
        .collect()
}

/// Parses Google Calendar `events.list` JSON, returning events, cancelled IDs, and optional `nextSyncToken`.
pub fn parse_events(json: &str, calendar_id: &str, to_local: &dyn Fn(i64) -> i64) -> (Vec<RichEvent>, Vec<String>, Option<String>) {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return (vec![], vec![], None) };
    let next_sync = v.get("nextSyncToken").and_then(Value::as_str).map(String::from);
    let mut events = vec![];
    let mut cancelled = vec![];
    for item in v.get("items").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = item.get("id").and_then(Value::as_str) else { continue };
        if item.get("status").and_then(Value::as_str) == Some("cancelled") {
            cancelled.push(id.to_string());
            continue;
        }
        let s_obj = item.get("start");
        let e_obj = item.get("end");
        let start_raw = s_obj.and_then(|s| s.get("dateTime").or_else(|| s.get("date"))).and_then(Value::as_str);
        let end_raw = e_obj.and_then(|e| e.get("dateTime").or_else(|| e.get("date"))).and_then(Value::as_str);
        let (Some(start_raw), Some(end_raw)) = (start_raw, end_raw) else { continue };
        let (Some((s_utc, all_day)), Some((e_utc, _))) = (parse_rfc3339(start_raw), parse_rfc3339(end_raw)) else { continue };
        let (start, end) = if all_day { (s_utc, e_utc) } else { (to_local(s_utc), to_local(e_utc)) };
        let title = item.get("summary").and_then(Value::as_str).unwrap_or("(No title)").to_string();
        let location = item.get("location").and_then(Value::as_str).unwrap_or_default().to_string();
        let desc = item.get("description").and_then(Value::as_str).unwrap_or_default();
        let hangout = item.get("hangoutLink").and_then(Value::as_str).unwrap_or_default();
        let join_url = extract_meeting_url(hangout, &location, desc);
        let recurring = item.get("recurringEventId").is_some() || item.get("recurrence").is_some();
        events.push(RichEvent { id: id.to_string(), calendar_id: calendar_id.to_string(), title, location, join_url, start, end, all_day, recurring });
    }
    (events, cancelled, next_sync)
}

pub fn parse_tasks(json: &str, list_id: &str, list_title: &str) -> Vec<GoogleTask> {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return vec![] };
    v.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let id = t.get("id")?.as_str()?.to_string();
            let title = t.get("title")?.as_str()?.trim().to_string();
            if title.is_empty() {
                return None;
            }
            Some(GoogleTask {
                id,
                list_id: list_id.to_string(),
                list_title: list_title.to_string(),
                title,
                notes: t.get("notes").and_then(Value::as_str).unwrap_or_default().to_string(),
                due: t.get("due").and_then(Value::as_str).and_then(parse_rfc3339).map(|x| x.0),
                done: t.get("status").and_then(Value::as_str) == Some("completed"),
            })
        })
        .collect()
}

/// Computes RFC 7636 `S256` PKCE code challenge (`BASE64URL(SHA256(verifier))`).
pub fn pkce_challenge(verifier: &str) -> String {
    base64url_nopad(&sha256(verifier.as_bytes()))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                    out.push((h << 4) | l);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

fn base64url_nopad(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        }
    }
    out
}

/// Compact pure-Rust SHA-256 (FIPS 180-4) so PKCE needs zero extra crate dependencies.
pub fn sha256(msg: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut buf = Vec::with_capacity((msg.len() + 9).next_multiple_of(64));
    buf.extend_from_slice(msg);
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&((msg.len() as u64) * 8).to_be_bytes());
    for chunk in buf.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h = [h[0].wrapping_add(a), h[1].wrapping_add(b), h[2].wrapping_add(c), h[3].wrapping_add(d), h[4].wrapping_add(e), h[5].wrapping_add(f), h[6].wrapping_add(g), h[7].wrapping_add(hh)];
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Deterministic mock fixture for offline UI/integration verification when live OAuth credentials are absent.
pub fn mock_fixture(now_local: i64) -> GoogleCache {
    GoogleCache {
        calendars: vec![
            CalendarMeta { id: "primary".into(), summary: "Personal".into(), color: "#7aa2f7".into(), primary: true, selected: true },
            CalendarMeta { id: "work".into(), summary: "Engineering".into(), color: "#4ade80".into(), primary: false, selected: true },
        ],
        events: vec![
            RichEvent {
                id: "evt-1".into(),
                calendar_id: "work".into(),
                title: "Smooth Next Architecture Review".into(),
                location: "Google Meet".into(),
                join_url: "https://meet.google.com/abc-defg-hij".into(),
                start: now_local + 300,
                end: now_local + 3900,
                all_day: false,
                recurring: true,
            },
            RichEvent {
                id: "evt-2".into(),
                calendar_id: "primary".into(),
                title: "Surface Laptop Battery Check".into(),
                location: String::new(),
                join_url: String::new(),
                start: now_local + 7200,
                end: now_local + 9000,
                all_day: false,
                recurring: false,
            },
        ],
        tasks: vec![
            GoogleTask {
                id: "t-1".into(),
                list_id: "default".into(),
                list_title: "My Tasks".into(),
                title: "Test ARM64 touchpad gestures".into(),
                notes: String::new(),
                due: Some(now_local + 86400),
                done: false,
            },
            GoogleTask { id: "t-2".into(), list_id: "default".into(), list_title: "My Tasks".into(), title: "Review GPLv3 notices".into(), notes: String::new(), due: None, done: true },
        ],
        sync_tokens: Default::default(),
        synced_at: now_local,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_rfc7636_test_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(pkce_challenge(verifier), expected);
    }

    #[test]
    fn oauth_callback_validates_state() {
        assert_eq!(parse_callback("GET /callback?code=4/abc%20def&state=xyz HTTP/1.1", "xyz"), Ok("4/abc def".into()));
        assert_eq!(parse_callback("GET /callback?code=4/abc&state=wrong HTTP/1.1", "xyz"), Err("OAuth state mismatch"));
        assert_eq!(parse_callback("GET /callback?code=4/abc&state=xyz&state=evil HTTP/1.1", "xyz"), Err("Duplicate state parameter"));
        assert_eq!(parse_callback("GET /callback?error=access_denied HTTP/1.1", "xyz"), Err("Authorization denied"));
        assert_eq!(extract_meeting_url("", "", "join https://evil.example/?next=meet.google.com/abc"), "");
        assert_eq!(extract_meeting_url("", "", "join https://meet.google.com/abc-defg-hij"), "https://meet.google.com/abc-defg-hij");
    }

    #[test]
    fn parses_calendar_events_meetings_and_sync_tokens() {
        let json = r#"{
            "nextSyncToken": "tok-123",
            "items": [
                {"id":"1","status":"confirmed","summary":"Standup","start":{"dateTime":"2026-12-26T09:00:00Z"},"end":{"dateTime":"2026-12-26T09:30:00Z"},"hangoutLink":"https://meet.google.com/aaa-bbbb-ccc","recurringEventId":"root"},
                {"id":"2","status":"confirmed","summary":"Holiday","start":{"date":"2026-12-27"},"end":{"date":"2026-12-28"}},
                {"id":"3","status":"cancelled"}
            ]
        }"#;
        let (events, cancelled, token) = parse_events(json, "primary", &|u| u + 3600);
        assert_eq!(token.as_deref(), Some("tok-123"));
        assert_eq!(cancelled, ["3"]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].join_url, "https://meet.google.com/aaa-bbbb-ccc");
        assert!(events[0].recurring && !events[0].all_day);
        assert!(events[1].all_day);
        assert!(events[0].upcoming_within(events[0].start - 300, 10));
        assert!(!events[0].upcoming_within(events[0].start - 900, 10));
    }

    #[test]
    fn default_scopes_are_readonly_and_write_is_opt_in() {
        let mut cfg = GoogleConfig::default();
        assert_eq!(cfg.scopes(), [SCOPE_CALENDAR_READ, SCOPE_TASKS_READ]);
        cfg.allow_write = true;
        assert!(cfg.scopes().contains(&SCOPE_CALENDAR_WRITE));
        assert!(cfg.scopes().contains(&SCOPE_TASKS_WRITE));
    }

    #[test]
    fn parses_tasks_and_mock_fixture() {
        let json = r#"{"items":[{"id":"1","title":"Ship Smooth Next","status":"needsAction","due":"2026-12-28T00:00:00Z"},{"id":"2","title":"Done","status":"completed"}]}"#;
        let tasks = parse_tasks(json, "list1", "Default");
        assert_eq!(tasks.len(), 2);
        assert!(!tasks[0].done && tasks[1].done);
        let fx = mock_fixture(1_000_000);
        assert_eq!(search_events(&fx.events, "architecture").len(), 1);
    }
}
