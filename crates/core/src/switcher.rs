//! Pure-Rust window switcher model: layouts (Grid, Carousel, Compact), app grouping,
//! directional navigation, filtering, and keyboard/touchpad gesture parity.
use crate::search;
use crate::{rect, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SwitcherLayout {
    #[default]
    Grid,
    Carousel,
    Compact,
}

impl SwitcherLayout {
    pub const ALL: &'static [SwitcherLayout] = &[SwitcherLayout::Grid, SwitcherLayout::Carousel, SwitcherLayout::Compact];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SwitcherConfig {
    pub layout: SwitcherLayout,
    pub group_by_app: bool,
    pub current_monitor_only: bool,
    pub show_numbers: bool,
    /// Open delay in milliseconds so ultra-fast Alt+Tab flicks switch without flashing the overlay.
    pub delay_ms: u32,
}

impl Default for SwitcherConfig {
    fn default() -> Self {
        Self { layout: SwitcherLayout::Grid, group_by_app: false, current_monitor_only: false, show_numbers: true, delay_ms: 90 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WinEntry {
    pub hwnd: isize,
    pub app_id: String,
    pub app_name: String,
    pub title: String,
    pub monitor: isize,
    pub minimized: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AppGroup {
    pub app_id: String,
    pub app_name: String,
    pub hwnds: Vec<isize>,
}

/// Groups windows by `app_id` while preserving most-recently-used ordering of groups and windows.
pub fn group_windows(entries: &[WinEntry]) -> Vec<AppGroup> {
    let mut groups: Vec<AppGroup> = vec![];
    for e in entries {
        if let Some(g) = groups.iter_mut().find(|g| g.app_id == e.app_id) {
            g.hwnds.push(e.hwnd);
        } else {
            groups.push(AppGroup { app_id: e.app_id.clone(), app_name: e.app_name.clone(), hwnds: vec![e.hwnd] });
        }
    }
    groups
}

/// Filters windows using Smooth's accent-blind fuzzy scorer against app name and window title.
pub fn filter_entries(entries: &[WinEntry], query: &str, current_monitor: Option<isize>) -> Vec<isize> {
    let q = query.trim();
    entries
        .iter()
        .filter(|e| current_monitor.is_none_or(|m| e.monitor == m))
        .filter(|e| q.is_empty() || search::score(q, &e.app_name).max(search::score(q, &e.title)).is_some())
        .map(|e| e.hwnd)
        .collect()
}

/// Reorders a flat list of HWNDs so windows belonging to the same app sit adjacent (MRU group order).
pub fn order_grouped(entries: &[WinEntry]) -> Vec<isize> {
    group_windows(entries).into_iter().flat_map(|g| g.hwnds).collect()
}

/// Computes the target selection index when a touchpad swipe gesture finishes.
/// `progress` is normalized horizontal swipe distance (positive moves right/next).
/// `velocity` is normalized units per second.
pub fn gesture_target(start: usize, count: usize, progress: f32, velocity: f32) -> usize {
    if count == 0 || !progress.is_finite() || !velocity.is_finite() {
        return start.min(count.saturating_sub(1));
    }
    let projected = (progress + velocity * 0.16).clamp(-100.0, 100.0);
    let delta = if projected.abs() < 0.25 {
        0isize
    } else if projected > 0.0 {
        projected.round().max(1.0) as isize
    } else {
        projected.round().min(-1.0) as isize
    };
    let n = count as isize;
    let base = (start % count) as isize;
    (base + delta.rem_euclid(n)).rem_euclid(n) as usize
}

/// Computes tile placement for Grid, Carousel, and Compact layouts inside viewport `(vw, vh)`.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitcherPlacement {
    pub panel_w: f32,
    pub panel_h: f32,
    pub cols: usize,
    pub tiles: Vec<Rect>,
    /// Scale emphasis factor per tile (1.0 normal, >1.0 active in Carousel).
    pub emphasis: Vec<f32>,
}

pub fn place_grid(n: usize, vw: f32, vh: f32, filter_bar: f32, pad: f32, head: f32) -> SwitcherPlacement {
    let n = n.max(1);
    let room = ((vw * 0.86 - 2.0 * pad).max(160.0), (vh * 0.74 - 2.0 * pad).max(120.0));
    let tile = |cols: usize| (room.0 / cols as f32).min(330.0).min((room.1 / n.div_ceil(cols) as f32 - head) * 1.6);
    let most = (1..=n.min(9)).map(tile).fold(0.0, f32::max);
    let shape = |cols: usize| {
        let rows = n.div_ceil(cols);
        let wide = cols as f32 * most / (rows as f32 * (most / 1.6 + head));
        (wide / 2.2).ln().abs() + 0.3 * (cols * rows - n) as f32
    };
    let cols = (1..=n.min(9)).filter(|c| tile(*c) > most - 0.5).min_by(|a, b| shape(*a).total_cmp(&shape(*b))).unwrap_or(1);
    let (w, h) = (most, most / 1.6 + head);
    let rows = n.div_ceil(cols);
    let panel_w = (cols as f32 * w + 2.0 * pad).max(260.0);
    let panel_h = rows as f32 * h + 2.0 * pad + filter_bar;
    let mut tiles = Vec::with_capacity(n);
    for i in 0..n {
        let r = rect(pad + (i % cols) as f32 * w, pad + filter_bar + (i / cols) as f32 * h, w, h).inset(4.0, 4.0);
        tiles.push(r);
    }
    SwitcherPlacement { panel_w, panel_h, cols, tiles, emphasis: vec![1.0; n] }
}

pub fn place_carousel(n: usize, selected: usize, vw: f32, vh: f32, filter_bar: f32, pad: f32, head: f32) -> SwitcherPlacement {
    let n = n.max(1);
    let sel = selected.min(n - 1);
    let max_w = (vw * 0.90 - 2.0 * pad).max(280.0);
    let base_w = (max_w / 3.4).clamp(180.0, 320.0);
    let base_h = (base_w / 1.6 + head).min((vh * 0.52).max(150.0));
    let gap = 12.0;
    let visible = n.min(5);
    let panel_w = (visible as f32 * base_w + (visible.saturating_sub(1)) as f32 * gap + 2.0 * pad).min(vw * 0.94);
    let panel_h = base_h * 1.08 + 2.0 * pad + filter_bar;
    let center_x = panel_w / 2.0;
    let cy = pad + filter_bar + (base_h * 1.08) / 2.0;
    let mut tiles = Vec::with_capacity(n);
    let mut emphasis = Vec::with_capacity(n);
    for i in 0..n {
        let dist = i as f32 - sel as f32;
        let emp = if i == sel { 1.06 } else { (1.0 - dist.abs() * 0.08).clamp(0.78, 0.96) };
        let w = base_w * emp;
        let h = base_h * emp;
        let x = center_x + dist * (base_w + gap) - w / 2.0;
        let y = cy - h / 2.0;
        tiles.push(rect(x, y, w, h));
        emphasis.push(emp);
    }
    SwitcherPlacement { panel_w, panel_h, cols: n, tiles, emphasis }
}

pub fn place_compact(n: usize, vw: f32, vh: f32, filter_bar: f32, pad: f32) -> SwitcherPlacement {
    let n = n.max(1);
    let row_h = 44.0;
    let panel_w = 460.0f32.min(vw * 0.88);
    let visible = n.min(((vh * 0.68 - 2.0 * pad - filter_bar) / row_h).floor().max(3.0) as usize);
    let panel_h = visible as f32 * row_h + 2.0 * pad + filter_bar;
    let mut tiles = Vec::with_capacity(n);
    for i in 0..n {
        tiles.push(rect(pad, pad + filter_bar + i as f32 * row_h, panel_w - 2.0 * pad, row_h).inset(0.0, 2.0));
    }
    SwitcherPlacement { panel_w, panel_h, cols: 1, tiles, emphasis: vec![1.0; n] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_wins() -> Vec<WinEntry> {
        vec![
            WinEntry { hwnd: 1, app_id: "code".into(), app_name: "VS Code".into(), title: "main.rs".into(), monitor: 1, minimized: false },
            WinEntry { hwnd: 2, app_id: "edge".into(), app_name: "Edge".into(), title: "Docs".into(), monitor: 2, minimized: false },
            WinEntry { hwnd: 3, app_id: "code".into(), app_name: "VS Code".into(), title: "Cargo.toml".into(), monitor: 1, minimized: true },
        ]
    }

    #[test]
    fn groups_by_app_preserving_mru_order() {
        let g = group_windows(&sample_wins());
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].app_id, "code");
        assert_eq!(g[0].hwnds, [1, 3]);
        assert_eq!(g[1].hwnds, [2]);
        assert_eq!(order_grouped(&sample_wins()), [1, 3, 2]);
    }

    #[test]
    fn filters_by_query_and_monitor() {
        let w = sample_wins();
        assert_eq!(filter_entries(&w, "cargo", None), [3]);
        assert_eq!(filter_entries(&w, "", Some(1)), [1, 3]);
        assert_eq!(filter_entries(&w, "edge", Some(1)), Vec::<isize>::new());
    }

    #[test]
    fn gesture_target_respects_velocity_and_cancels_small_drags() {
        assert_eq!(gesture_target(1, 5, 0.1, 0.0), 1);
        assert_eq!(gesture_target(1, 5, 0.6, 0.0), 2);
        assert_eq!(gesture_target(0, 5, -0.4, -1.0), 4);
        assert_eq!(gesture_target(2, 5, 0.1, 3.0), 3);
        assert_eq!(gesture_target(0, 0, 1.0, 2.0), 0);
    }

    #[test]
    fn all_layouts_produce_valid_geometry() {
        for n in [1, 2, 5, 12, 30] {
            let g = place_grid(n, 1920.0, 1080.0, 0.0, 16.0, 32.0);
            assert_eq!(g.tiles.len(), n);
            assert!(g.panel_w <= 1920.0 && g.panel_h <= 1080.0);

            let c = place_carousel(n, n / 2, 1920.0, 1080.0, 40.0, 16.0, 32.0);
            assert_eq!(c.tiles.len(), n);
            assert!(c.emphasis[n / 2] > 1.0);

            let k = place_compact(n, 1920.0, 1080.0, 0.0, 16.0);
            assert_eq!(k.tiles.len(), n);
            assert!(k.panel_h <= 1080.0);
        }
    }
}
