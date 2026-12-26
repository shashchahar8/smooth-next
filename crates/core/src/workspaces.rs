//! Pure-Rust virtual desktop and persistent project workspace model.
//! Handles named workspaces, saved DPI-normalized window layouts, Mission Control-style overview
//! geometry, Stage Manager-style strip layout, and workspace search.
use crate::search;
use crate::{rect, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspaceMode {
    #[default]
    Overview,
    Stage,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWindow {
    /// Executable or AUMID hint for matching when restoring a workspace.
    pub app_id: String,
    pub title_hint: String,
    /// Monitor index (0 = primary) to remain portable across handles/reboots.
    pub monitor_index: usize,
    /// Normalized coordinates inside the target monitor work area (`0.0..=1.0`).
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub maximized: bool,
}

impl Default for SavedWindow {
    fn default() -> Self {
        Self { app_id: String::new(), title_hint: String::new(), monitor_index: 0, x: 0.05, y: 0.05, w: 0.9, h: 0.9, maximized: false }
    }
}

impl SavedWindow {
    /// Convert a physical/logical rectangle inside a monitor work area into normalized coordinates.
    pub fn from_rect(app_id: String, title_hint: String, monitor_index: usize, win: Rect, work: Rect, maximized: bool) -> Self {
        let mw = work.w.max(1.0);
        let mh = work.h.max(1.0);
        Self {
            app_id,
            title_hint,
            monitor_index,
            x: ((win.x - work.x) / mw).clamp(0.0, 0.95),
            y: ((win.y - work.y) / mh).clamp(0.0, 0.95),
            w: (win.w / mw).clamp(0.05, 1.0),
            h: (win.h / mh).clamp(0.05, 1.0),
            maximized,
        }
    }
    /// Restore normalized coordinates onto a target monitor work area (safe across DPI/resolution changes).
    pub fn to_rect(&self, work: Rect) -> Rect {
        if self.maximized {
            return work;
        }
        let x = self.x.clamp(0.0, 0.95);
        let y = self.y.clamp(0.0, 0.95);
        let w = self.w.clamp(0.05, 1.0 - x);
        let h = self.h.clamp(0.05, 1.0 - y);
        rect(work.x + x * work.w, work.y + y * work.h, w * work.w, h * work.h)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub id: String,
    pub name: String,
    /// Optional `#rrggbb` accent override when active.
    pub accent: String,
    /// Optional wallpaper path for this workspace.
    pub wallpaper: String,
    /// Optional Windows Virtual Desktop GUID string (lowercase hyphenated) when bound.
    pub desktop_guid: String,
    /// Pinned/associated app IDs for quick grouping.
    pub apps: Vec<String>,
    /// Last saved window layout snapshot.
    pub layout: Vec<SavedWindow>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self { id: "default".into(), name: "Desktop 1".into(), accent: String::new(), wallpaper: String::new(), desktop_guid: String::new(), apps: vec![], layout: vec![] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspacesConfig {
    pub enabled: bool,
    pub mode: WorkspaceMode,
    pub auto_restore: bool,
    pub workspaces: Vec<Workspace>,
    pub active_id: String,
}

impl Default for WorkspacesConfig {
    fn default() -> Self {
        Self { enabled: true, mode: WorkspaceMode::Overview, auto_restore: false, workspaces: vec![], active_id: String::new() }
    }
}

/// Manages workspace CRUD, reordering, and fuzzy search.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceStore {
    pub items: Vec<Workspace>,
    pub active_index: usize,
}

impl WorkspaceStore {
    pub fn ensure_default(&mut self) {
        if self.items.is_empty() {
            self.items.push(Workspace::default());
            self.active_index = 0;
        } else {
            self.active_index = self.active_index.min(self.items.len() - 1);
        }
    }

    pub fn active(&self) -> Option<&Workspace> {
        self.items.get(self.active_index)
    }

    pub fn create(&mut self, name: &str) -> usize {
        let trimmed = name.trim();
        let next_num = self.items.len() + 1;
        let id = format!("ws-{next_num}-{}", slug(trimmed));
        let final_name = if trimmed.is_empty() { format!("Desktop {next_num}") } else { trimmed.to_string() };
        self.items.push(Workspace { id, name: final_name, ..Default::default() });
        self.items.len() - 1
    }

    pub fn rename(&mut self, index: usize, name: &str) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(ws) = self.items.get_mut(index) {
            ws.name = trimmed.to_string();
            true
        } else {
            false
        }
    }

    /// Removes a workspace while keeping at least one active workspace.
    pub fn remove(&mut self, index: usize) -> Option<Workspace> {
        if self.items.len() <= 1 || index >= self.items.len() {
            return None;
        }
        let gone = self.items.remove(index);
        self.active_index = self.active_index.min(self.items.len() - 1);
        Some(gone)
    }

    pub fn step(&mut self, delta: isize) -> usize {
        let n = self.items.len();
        if n == 0 {
            return 0;
        }
        let m = n as isize;
        let base = (self.active_index % n) as isize;
        self.active_index = (base + delta.rem_euclid(m)).rem_euclid(m) as usize;
        self.active_index
    }

    pub fn set_snapshot(&mut self, index: usize, windows: Vec<SavedWindow>) -> bool {
        if let Some(ws) = self.items.get_mut(index) {
            ws.layout = windows;
            true
        } else {
            false
        }
    }

    /// Searches workspaces by name or associated app IDs.
    pub fn search(&self, query: &str) -> Vec<(usize, i32)> {
        let q = query.trim();
        if q.is_empty() {
            return self.items.iter().enumerate().map(|(i, _)| (i, 0)).collect();
        }
        let mut hits: Vec<(usize, i32)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, ws)| {
                let name_score = search::score(q, &ws.name);
                let app_score = ws.apps.iter().filter_map(|a| search::score(q, a)).max().map(|s| s - 80);
                name_score.max(app_score).map(|s| (i, s))
            })
            .collect();
        hits.sort_by_key(|a| std::cmp::Reverse(a.1));
        hits
    }
}

fn slug(s: &str) -> String {
    let out: String = s
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_lowercase())
            } else if c.is_whitespace() || c == '-' {
                Some('-')
            } else {
                None
            }
        })
        .collect();
    if out.is_empty() {
        "space".into()
    } else {
        out.chars().take(24).collect()
    }
}

/// Computes horizontal desktop card rectangles for a Mission Control-style overview strip.
pub fn overview_strip(count: usize, viewport_w: f32, pad: f32) -> (Vec<Rect>, Rect) {
    let n = count.max(1);
    let gap = 14.0;
    let max_card_w = 210.0;
    let add_w = 48.0;
    let avail = (viewport_w - 2.0 * pad - add_w - gap).max(160.0);
    let card_w = ((avail - gap * (n - 1) as f32) / n as f32).clamp(96.0, max_card_w);
    let card_h = (card_w / 1.65).clamp(58.0, 126.0);
    let total_w = card_w * n as f32 + gap * (n - 1) as f32 + gap + add_w;
    let start_x = ((viewport_w - total_w) / 2.0).max(pad);
    let cards: Vec<Rect> = (0..n).map(|i| rect(start_x + i as f32 * (card_w + gap), pad, card_w, card_h)).collect();
    let add_btn = rect(start_x + n as f32 * (card_w + gap), pad + (card_h - 44.0) / 2.0, add_w, 44.0);
    (cards, add_btn)
}

/// Stage Manager-style vertical left strip rects for inactive app groups.
pub fn stage_strip(groups: usize, viewport_h: f32, pad: f32) -> Vec<Rect> {
    let n = groups.min(6);
    if n == 0 {
        return vec![];
    }
    let gap = 12.0;
    let w = 132.0;
    let h = ((viewport_h - 2.0 * pad - gap * (n.saturating_sub(1)) as f32) / n as f32).clamp(64.0, 96.0);
    let total_h = h * n as f32 + gap * (n - 1) as f32;
    let y0 = ((viewport_h - total_h) / 2.0).max(pad);
    (0..n).map(|i| rect(pad, y0 + i as f32 * (h + gap), w, h)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_window_normalizes_and_restores_across_resolutions() {
        let src = rect(0.0, 0.0, 1920.0, 1080.0);
        let half = rect(0.0, 0.0, 960.0, 1080.0);
        let saved = SavedWindow::from_rect("code".into(), "Smooth".into(), 0, half, src, false);
        let dst = rect(1920.0, 0.0, 2560.0, 1440.0);
        let restored = saved.to_rect(dst);
        assert!((restored.x - 1920.0).abs() < 1.0);
        assert!((restored.w - 1280.0).abs() < 1.0);
        assert!((restored.h - 1440.0).abs() < 1.0);
    }

    #[test]
    fn workspace_crud_and_search() {
        let mut s = WorkspaceStore::default();
        s.ensure_default();
        assert_eq!(s.items.len(), 1);
        let i = s.create("Engineering");
        s.items[i].apps.push("vscode".into());
        s.create("Design");
        assert!(s.rename(2, "Visual Design"));
        assert_eq!(s.search("eng")[0].0, 1);
        assert_eq!(s.search("vsc")[0].0, 1);
        assert_eq!(s.step(-1), 2);
        assert_eq!(s.step(1), 0);
        assert!(s.remove(2).is_some());
        assert_eq!(s.items.len(), 2);
        assert!(s.remove(0).is_some());
        assert!(s.remove(0).is_none(), "cannot delete the final remaining workspace");
    }

    #[test]
    fn overview_and_stage_geometry_are_bounded() {
        let (cards, add) = overview_strip(4, 1920.0, 20.0);
        assert_eq!(cards.len(), 4);
        assert!(add.right() <= 1900.0);
        let strip = stage_strip(5, 1080.0, 24.0);
        assert_eq!(strip.len(), 5);
        assert!(strip.last().unwrap().bottom() <= 1056.0);
    }
}
