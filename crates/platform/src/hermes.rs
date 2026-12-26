//! Configurable Hermes / Cael connector client.
//! Never connects unless explicitly enabled and configured with a valid HTTPS (or opted-in loopback) endpoint.
use crate::{creds, util, web};
use smooth_core::hermes::{HermesConfig, HermesSnapshot};
use std::path::PathBuf;

fn token_path() -> PathBuf {
    util::data_dir().join("hermes_token.dpapi")
}

pub fn save_token(token: &str) -> windows::core::Result<()> {
    creds::save_secret(&token_path(), "Smooth Next Hermes Token", token)
}

pub fn clear_token() {
    creds::clear_secret(&token_path());
}

/// Fetches the current agent status snapshot. Returns `Ok(None)` when disabled or unconfigured.
pub fn fetch_status(cfg: &HermesConfig) -> std::result::Result<Option<HermesSnapshot>, String> {
    if !cfg.enabled || !cfg.endpoint_valid() {
        return Ok(None);
    }
    let bearer = creds::load_secret(&token_path());
    let raw = web::json_request("GET", cfg.endpoint.trim(), bearer.as_deref(), None, cfg.allow_loopback).map_err(|e| format!("Hermes request failed: {e}"))?;
    Ok(HermesSnapshot::parse(&raw, util::now()))
}

/// Submits a command only when both `enabled` and `allow_commands` are explicitly opted in.
pub fn send_command(cfg: &HermesConfig, command: &str) -> std::result::Result<(), String> {
    if !cfg.enabled || !cfg.allow_commands || !cfg.endpoint_valid() {
        return Err("Hermes commands are disabled".into());
    }
    let bearer = creds::load_secret(&token_path());
    let url = format!("{}/commands", cfg.endpoint.trim_end_matches('/'));
    let payload = serde_json::json!({ "command": command }).to_string();
    web::json_request("POST", &url, bearer.as_deref(), Some(&payload), cfg.allow_loopback).map_err(|e| format!("Command failed: {e}"))?;
    Ok(())
}
