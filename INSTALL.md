# Smooth Next — Installation, Safe Trial & Rollback

> **Notice:** Smooth Next is a GPL-3.0-only derivative fork of [fursonek/smooth](https://github.com/fursonek/smooth) (upstream commit `54532c464760170e32c128003fa35e560bff170e`, v0.5.0).
> - `smooth-core`, `smooth-platform`, `smooth-shell`: **GPL-3.0-only** (full `LICENSE` included in this archive; source available in the repository).
> - `smooth-motion`, `smooth-shapes`, `smooth-compose`: **MIT OR Apache-2.0**.
> - Weather data by Open-Meteo (CC BY 4.0). Smooth is an independent project, not affiliated with Microsoft.

## Which Download to Use
- **Surface Laptop 7 / Windows 11 ARM64 (Snapdragon X):** `Smooth-Next-ARM64.zip` (native PE `0xAA64`)
- **Desktop / Windows 11 x64 (AMD/Intel):** `Smooth-Next-x64.zip` (native PE `0x8664`)

## Safe Side-by-Side Trial (Does NOT Modify Your Existing Smooth Install)

1. Extract the zip to a new folder (e.g. `C:\Tools\SmoothNext`). Do **not** overwrite your existing Smooth folder.
2. Open PowerShell in that folder and launch with an isolated data directory and `--try`:
   ```powershell
   $env:SMOOTH_HOME = "$env:TEMP\smooth-next-trial"
   .\smooth.exe --try
   ```
   `--try` runs alongside your existing taskbar, takes no global keyboard hooks, and makes zero persistent changes.

## Verify Integrity (SHA-256)

```powershell
Get-FileHash .\smooth.exe -Algorithm SHA256
# Compare with SHA256SUMS.txt in this archive / release
```

## Full Usage (Optional)

When you are ready to run Smooth Next as your bar:
```powershell
.\smooth.exe            # Runs with its own guard process
.\smooth.exe --quit     # Quits cleanly and restores Windows taskbar
.\smooth.exe --restore  # Emergency taskbar restoration command
```
To keep it separate from your original Smooth v0.5.0 config, continue setting `SMOOTH_HOME`.

## Rollback

1. Run `.\smooth.exe --quit` (or `.\smooth.exe --restore` if ever needed).
2. Delete the extracted `SmoothNext` folder (and `$env:TEMP\smooth-next-trial` if used).
3. Restart your original Smooth installation normally. All new `config.toml` keys use `#[serde(default)]` and remain backwards-compatible.

## Enabling Optional Features

- **Alt+Tab Layouts (Grid / Carousel / Compact):** *Settings → Shortcuts → Alt+Tab switcher*
- **Precision Touchpad Gestures:** *Settings → Shortcuts → Precision touchpad gestures*. Set Windows Settings → Bluetooth & devices → Touchpad → **Three-finger swipe** (and optionally Four-finger swipe) to **Nothing** so Windows does not compete with Smooth's Raw Input observer.
- **Workspaces Island:** *Settings → Bar → Islands → Workspaces*
- **Google Calendar & Tasks (OAuth 2.0 PKCE):** In a normal session (not `--try`), open *Settings → Weather and accounts → Google Calendar and Tasks*. Enable the Calendar and Tasks APIs in your Google Cloud project, create a Desktop app OAuth client, and enter its client ID. Press Enter, choose **Connect** and approve read-only access in your browser. Never paste a client secret or token. Events appear in the agenda and open tasks in To do. Disconnect clears local credentials and cached data, not the Google account grant. Tokens and the offline cache use Windows DPAPI.
- **Quick note:** Right-click the bar, click the pencil in Home, or type `note` in Start. This is a single local scratchpad (up to 65,536 characters). Enter adds a line, Ctrl+Z undoes, Ctrl+S saves, and Esc closes. Changes autosave in a normal session to `scratchpad.dpapi` under the Smooth profile, protected by Windows DPAPI. Trial notes are temporary. Copying text uses the regular Windows clipboard and may enter clipboard history.
- **Optional Drive copies:** Install Google Drive for desktop and sign in. In **Settings → Home → Quick note**, choose a private folder inside the correct account's My Drive. Turn on **Sync Quick notes** to copy the current and subsequent non-empty notes as readable Markdown. This is one-way, not a cloud backup of your entire profile. Wait for the folder status, then use **+** to start a fresh note. The previous Markdown file stays in the folder and an encrypted local archive stays in the profile. Verify the upload in Drive and check that your agent can read that folder. Turning sync off stops future copies; it does not delete existing ones. For automatic retry, leave Smooth running. Never point this at a shared folder unless you want all its members to read the notes.
- **Google Keep:** Click the globe beside the pencil in the pill's Home panel or type `keep` in Start. Both open Google Keep in the default browser. Smooth does not read, sync or store Keep notes. Hide both shortcuts under *Settings → Home → Google Keep*.
- **Hermes / Cael Connector:** Disabled by default; configure `[hermes]` in `config.toml` with HTTPS (or opt-in loopback).
