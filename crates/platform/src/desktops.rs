//! Safe Windows Virtual Desktop integration.
//!
//! Uses only the **documented public** `IVirtualDesktopManager` COM interface for window queries
//! and moves, paired with documented `Win+Ctrl+Left/Right/D` / `Win+Tab` shortcuts for switching
//! and creation so Smooth never crashes on unknown Windows 11 builds (24H2 / 25H2 / 26H2 / ARM64)
//! due to undocumented internal vtable/GUID drift.
use crate::util::hwnd;
use windows::core::{Result, GUID};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_D, VK_LEFT, VK_LWIN, VK_RIGHT, VK_TAB};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

pub struct Desktops {
    mgr: Option<IVirtualDesktopManager>,
}

impl Default for Desktops {
    fn default() -> Self {
        Self::new()
    }
}

impl Desktops {
    /// Creates a handle to the public `IVirtualDesktopManager` service (falls back gracefully if unavailable).
    pub fn new() -> Self {
        let mgr = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
        Self { mgr }
    }

    pub fn supported(&self) -> bool {
        self.mgr.is_some()
    }

    /// Returns `true` if `h` belongs to the currently visible virtual desktop.
    pub fn is_on_current(&self, h: isize) -> bool {
        match &self.mgr {
            Some(m) => unsafe { m.IsWindowOnCurrentVirtualDesktop(hwnd(h)).map(|b| b.as_bool()).unwrap_or(true) },
            None => true,
        }
    }

    /// Returns the lowercase hyphenated GUID string of the virtual desktop owning `h`, if known.
    pub fn window_desktop_id(&self, h: isize) -> Option<String> {
        let m = self.mgr.as_ref()?;
        let g: GUID = unsafe { m.GetWindowDesktopId(hwnd(h)).ok()? };
        if g == GUID::zeroed() {
            return None;
        }
        Some(format!("{g:?}").to_ascii_lowercase())
    }

    /// Moves window `h` to the virtual desktop identified by `guid_str`.
    pub fn move_window_to(&self, h: isize, guid_str: &str) -> Result<()> {
        let Some(m) = &self.mgr else {
            return Ok(());
        };
        if let Some(g) = parse_guid(guid_str) {
            unsafe { m.MoveWindowToDesktop(hwnd(h), &g)? };
        }
        Ok(())
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    let ki = KEYBDINPUT { dwExtraInfo: crate::keys::OURS, wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

/// Switches to the adjacent virtual desktop (`delta < 0` left, `delta > 0` right) via documented OS shortcut.
pub fn switch_adjacent(delta: i32) {
    if delta == 0 {
        return;
    }
    let arrow = if delta > 0 { VK_RIGHT } else { VK_LEFT };
    let seq = [key(VK_LWIN, false), key(VK_CONTROL, false), key(arrow, false), key(arrow, true), key(VK_CONTROL, true), key(VK_LWIN, true)];
    unsafe {
        SendInput(&seq, size_of::<INPUT>() as i32);
    }
}

/// Creates a new Windows virtual desktop using `Win+Ctrl+D`.
pub fn create_desktop() {
    let seq = [key(VK_LWIN, false), key(VK_CONTROL, false), key(VK_D, false), key(VK_D, true), key(VK_CONTROL, true), key(VK_LWIN, true)];
    unsafe {
        SendInput(&seq, size_of::<INPUT>() as i32);
    }
}

/// Toggle the Windows desktop with Win+D without triggering our own Win-key hook.
pub fn show_desktop() {
    let seq = [key(VK_LWIN, false), key(VK_D, false), key(VK_D, true), key(VK_LWIN, true)];
    unsafe {
        SendInput(&seq, size_of::<INPUT>() as i32);
    }
}

/// Opens Windows Task View (`Win+Tab`) as a fallback overview.
pub fn open_task_view() {
    let seq = [key(VK_LWIN, false), key(VK_TAB, false), key(VK_TAB, true), key(VK_LWIN, true)];
    unsafe {
        SendInput(&seq, size_of::<INPUT>() as i32);
    }
}

fn parse_guid(s: &str) -> Option<GUID> {
    let clean = s.trim().trim_matches(['{', '}']);
    if !clean.is_ascii() {
        return None;
    }
    let parts: Vec<&str> = clean.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let is_hex = |p: &str, len: usize| p.len() == len && p.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_hex(parts[0], 8) || !is_hex(parts[1], 4) || !is_hex(parts[2], 4) || !is_hex(parts[3], 4) || !is_hex(parts[4], 12) {
        return None;
    }
    let d1 = u32::from_str_radix(parts[0], 16).ok()?;
    let d2 = u16::from_str_radix(parts[1], 16).ok()?;
    let d3 = u16::from_str_radix(parts[2], 16).ok()?;
    let mut d4 = [0u8; 8];
    d4[0] = u8::from_str_radix(&parts[3][0..2], 16).ok()?;
    d4[1] = u8::from_str_radix(&parts[3][2..4], 16).ok()?;
    for i in 0..6 {
        d4[2 + i] = u8::from_str_radix(&parts[4][i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(GUID { data1: d1, data2: d2, data3: d3, data4: d4 })
}
