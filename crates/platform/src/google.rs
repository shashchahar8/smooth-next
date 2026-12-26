//! Official Google Calendar v3 & Google Tasks v1 HTTPS client with PKCE OAuth 2.0 loopback flow
//! and DPAPI encrypted token storage. Zero hardcoded secrets, zero plaintext token storage.
use crate::{creds, util, web};
use smooth_core::google::{self, GoogleCache, GoogleConfig, TokenSet};
use smooth_core::search::encode;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn token_path() -> PathBuf {
    util::data_dir().join("google_tokens.dpapi")
}
fn cache_path() -> PathBuf {
    util::data_dir().join("google_cache.json")
}

pub fn load_cache() -> GoogleCache {
    std::fs::read_to_string(cache_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn save_cache(cache: &GoogleCache) {
    if let Ok(json) = serde_json::to_string(cache) {
        let _ = smooth_core::store::write_atomic(&cache_path(), json.as_bytes());
    }
}
pub fn connected() -> bool {
    token_path().exists()
}
pub fn disconnect() {
    creds::clear_secret(&token_path());
    let _ = std::fs::remove_file(cache_path());
}

fn load_tokens() -> Option<TokenSet> {
    let raw = creds::load_secret(&token_path())?;
    serde_json::from_str(&raw).ok()
}
fn save_tokens(tokens: &TokenSet) -> windows::core::Result<()> {
    let json = serde_json::to_string(tokens).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
    creds::save_secret(&token_path(), "Smooth Next Google OAuth", &json)
}

/// Performs interactive OAuth 2.0 Desktop App PKCE authorization using a short-lived loopback server.
/// Opens the system browser to Google's consent screen; times out after `timeout`.
pub fn authorize(cfg: &GoogleConfig, open_browser: impl FnOnce(&str), timeout: Duration) -> std::result::Result<TokenSet, String> {
    if cfg.client_id.trim().is_empty() {
        return Err("Missing Google OAuth Client ID".into());
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Loopback bind failed: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let verifier = random_token(32)?;
    let state = random_token(16)?;
    let challenge = google::pkce_challenge(&verifier);
    let url = google::auth_url(&cfg.client_id, &redirect, &cfg.scopes(), &state, &challenge);
    open_browser(&url);

    let deadline = Instant::now() + timeout;
    let code = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let mut total = 0usize;
                loop {
                    match stream.read(&mut buf[total..]) {
                        Ok(0) => break,
                        Ok(n) => {
                            total += n;
                            if buf[..total].windows(2).any(|w| w == b"\r\n") || total == buf.len() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let req = String::from_utf8_lossy(&buf[..total]);
                let first = req.lines().next().unwrap_or("");
                if !first.starts_with("GET /callback?") && !first.starts_with("GET /callback ") {
                    let resp = "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes());
                    continue;
                }
                let result = google::parse_callback(first, &state);
                let msg = if result.is_ok() { "Connected to Smooth Next. You may close this tab." } else { "Authorization failed. You may close this tab." };
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{msg}", msg.len());
                let _ = stream.write_all(resp.as_bytes());
                break result.map_err(|e| e.to_string())?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("Authorization timed out".into());
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Err(e) => return Err(format!("Callback error: {e}")),
        }
    };
    let body = google::token_exchange_body(&cfg.client_id, &code, &redirect, &verifier);
    let resp = web::post_form(google::TOKEN_URL, &body).map_err(|e| format!("Token exchange failed: {e}"))?;
    let tokens = google::parse_token_response(&resp, util::now(), "").ok_or("Invalid token response")?;
    save_tokens(&tokens).map_err(|e| format!("Credential storage failed: {e}"))?;
    Ok(tokens)
}

fn ensure_access_token(cfg: &GoogleConfig) -> std::result::Result<String, String> {
    let tokens = load_tokens().ok_or("Not connected")?;
    let now = util::now();
    if tokens.expires_at > now.saturating_add(60) {
        return Ok(tokens.access_token);
    }
    if tokens.refresh_token.is_empty() {
        return Err("Session expired".into());
    }
    let body = google::token_refresh_body(&cfg.client_id, &tokens.refresh_token);
    let resp = web::post_form(google::TOKEN_URL, &body).map_err(|e| format!("Token refresh failed: {e}"))?;
    let fresh = google::parse_token_response(&resp, now, &tokens.refresh_token).ok_or("Invalid refresh response")?;
    save_tokens(&fresh).map_err(|e| format!("Credential storage failed: {e}"))?;
    Ok(fresh.access_token)
}

/// Syncs Google Calendar (incremental via `syncToken`, auto-recovering from HTTP 410) and Google Tasks.
/// On network failure or per-calendar errors, preserves the existing offline local cache.
pub fn sync(cfg: &GoogleConfig) -> std::result::Result<GoogleCache, String> {
    let token = ensure_access_token(cfg)?;
    let mut cache = load_cache();
    let now = util::local_now();
    if cfg.sync_calendar {
        let list_url = format!("{}/users/me/calendarList", google::CALENDAR_BASE);
        if let Ok(json) = web::get_bearer(&list_url, &token, &[]) {
            cache.calendars = google::parse_calendar_list(&json);
        }
        for cal in &cache.calendars {
            if cfg.hidden_calendars.contains(&cal.id) || !cal.selected {
                continue;
            }
            let enc_id = encode(&cal.id);
            let sync_url = match cache.sync_tokens.get(&cal.id) {
                Some(tok) => format!("{}/calendars/{enc_id}/events?singleEvents=true&syncToken={}", google::CALENDAR_BASE, encode(tok)),
                None => format!("{}/calendars/{enc_id}/events?singleEvents=true&maxResults=250", google::CALENDAR_BASE),
            };
            let body = match web::get_bearer(&sync_url, &token, &[]) {
                Ok(b) => b,
                Err(e) if web::http_status(&e) == Some(410) => {
                    // Sync token expired: fall back to full sync; keep old cache if recovery fails.
                    cache.sync_tokens.remove(&cal.id);
                    let full_url = format!("{}/calendars/{enc_id}/events?singleEvents=true&maxResults=250", google::CALENDAR_BASE);
                    match web::get_bearer(&full_url, &token, &[]) {
                        Ok(b) => b,
                        Err(_) => continue,
                    }
                }
                Err(_) => continue,
            };
            let (events, cancelled, next) = google::parse_events(&body, &cal.id, &util::to_local);
            if let Some(tok) = next {
                cache.sync_tokens.insert(cal.id.clone(), tok);
            }
            cache.events.retain(|e| e.calendar_id != cal.id || !cancelled.contains(&e.id));
            for n in events {
                if let Some(slot) = cache.events.iter_mut().find(|e| e.id == n.id && e.calendar_id == n.calendar_id) {
                    *slot = n;
                } else {
                    cache.events.push(n);
                }
            }
        }
        cache.events.sort_by_key(|e| e.start);
    }
    if cfg.sync_tasks {
        let lists_url = format!("{}/users/@me/lists", google::TASKS_BASE);
        if let Ok(json) = web::get_bearer(&lists_url, &token, &[]) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json) {
                let mut all_tasks = vec![];
                for item in v.get("items").and_then(|x| x.as_array()).into_iter().flatten() {
                    let Some(lid) = item.get("id").and_then(|x| x.as_str()) else { continue };
                    let ltitle = item.get("title").and_then(|x| x.as_str()).unwrap_or("Tasks");
                    let turl = format!("{}/lists/{}/tasks?showCompleted=true&maxResults=100", google::TASKS_BASE, encode(lid));
                    if let Ok(tj) = web::get_bearer(&turl, &token, &[]) {
                        all_tasks.extend(google::parse_tasks(&tj, lid, ltitle));
                    }
                }
                cache.tasks = all_tasks;
            }
        }
    }
    cache.synced_at = now;
    save_cache(&cache);
    Ok(cache)
}

fn random_token(bytes: usize) -> std::result::Result<String, String> {
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
    let mut buf = vec![0u8; bytes.max(16)];
    let status = unsafe { BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status.is_err() {
        return Err("OS cryptographic RNG unavailable".into());
    }
    let mut out = String::with_capacity(buf.len() * 2);
    for b in &buf {
        out.push_str(&format!("{b:02x}"));
    }
    for b in &mut buf {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    Ok(out)
}
