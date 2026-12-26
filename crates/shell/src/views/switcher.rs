//! Alt+Tab: live pictures of every window in Grid, Carousel, or Compact layout, numbered,
//! optionally grouped by app or monitor, filtered by typing, and driven seamlessly by keyboard
//! or Precision Touchpad gestures.
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::rect;
use smooth_core::switcher::{self, SwitcherLayout};

const PAD: f32 = 16.0;
const HEAD: f32 = 32.0;

fn placement(st: &State, ctx: Ctx) -> switcher::SwitcherPlacement {
    let n = st.switch.len();
    let filter = if st.draft(Field::Filter).is_empty() { 0.0 } else { 40.0 };
    match st.cfg.switcher.layout {
        SwitcherLayout::Grid => switcher::place_grid(n, ctx.w, ctx.h, filter, PAD, HEAD),
        SwitcherLayout::Carousel => switcher::place_carousel(n, st.selected, ctx.w, ctx.h, filter, PAD, HEAD),
        SwitcherLayout::Compact => switcher::place_compact(n, ctx.w, ctx.h, filter, PAD),
    }
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let n = st.switch.len();
    let filter = if st.draft(Field::Filter).is_empty() { 0.0 } else { 40.0 };
    if n == 0 {
        return (380.0, 130.0 + filter);
    }
    let p = placement(st, ctx);
    (p.panel_w, p.panel_h)
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    if !st.draft(Field::Filter).is_empty() {
        let mut f = a.cut_top(34.0);
        a.cut_top(6.0);
        ui.p.icon(g::SEARCH, f.cut_left(28.0), 14.0, c.dim);
        ui.edit(f, Field::Filter, "", 14.0);
    }
    if st.switch.is_empty() {
        return ui.empty(a, g::WINDOW, tr("No windows"), if st.draft(Field::Filter).is_empty() { "" } else { tr("Nothing matches") });
    }
    let layout = st.cfg.switcher.layout;
    let p = placement(st, ui.ctx);
    let show_num = st.cfg.switcher.show_numbers;

    for (i, hwnd) in st.switch.iter().enumerate() {
        let Some(win) = st.wins.iter().find(|x| x.hwnd == *hwnd) else { continue };
        let Some(&r) = p.tiles.get(i) else { continue };
        // Skip off-screen carousel cards cleanly without emitting hidden thumbnails.
        if layout == SwitcherLayout::Carousel && (r.right() < 0.0 || r.x > p.panel_w) {
            continue;
        }
        let id = st.owner.get(hwnd).cloned().unwrap_or_default();
        let on = i == st.selected;
        if on {
            ui.out.ring = Some((r, if layout == SwitcherLayout::Compact { 10.0 } else { 16.0 }));
        }
        let s = ui.spot(r, &win.title, if layout == SwitcherLayout::Compact { 10.0 } else { 16.0 }, Act::Window(*hwnd));
        s.role = Role::Radio(on);
        s.glow = None;

        if layout == SwitcherLayout::Compact {
            let mut row = r.inset(10.0, 0.0);
            ui.picture(&IconRef::App(id.clone()), row.cut_left(22.0).center(20.0, 20.0));
            row.cut_left(10.0);
            if show_num && i < 9 {
                ui.center(&(i + 1).to_string(), row.cut_right(22.0), 11.0, 600, c.faint);
            }
            let app = st.app_name(&id);
            if !app.is_empty() {
                ui.right(&app, row.cut_right(120.0), 11.5, 400, c.faint);
                row.cut_right(10.0);
            }
            ui.text(&win.title, row, 13.0, if on { 600 } else { 400 }, if on { c.text } else { c.dim });
            continue;
        }

        let mut t = rect(r.x + 10.0, r.y + 5.0, r.w - 14.0, 22.0);
        ui.picture(&IconRef::App(id.clone()), t.cut_left(18.0).center(17.0, 17.0));
        t.cut_left(7.0);
        if show_num && i < 9 {
            ui.center(&(i + 1).to_string(), t.cut_right(18.0), 11.0, 600, c.faint);
        }
        ui.text(&win.title, t, 12.0, if on { 600 } else { 400 }, if on { c.text } else { c.dim });
        let shot = rect(r.x + 7.0, r.y + 30.0, r.w - 14.0, r.h - 37.0);
        ui.p.fill(shot, 11.0, c.card);
        if win.minimized {
            ui.picture(&IconRef::App(id), shot.center(48.0, 48.0));
        } else {
            ui.out.thumbs.push((*hwnd, shot));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn any_number_of_windows_fits_the_screen() {
        for (w, h) in [(1920.0, 1080.0), (1366.0, 768.0), (1080.0, 1920.0), (2560.0, 1440.0)] {
            for n in 1..60 {
                let p = switcher::place_grid(n, w, h, 0.0, PAD, HEAD);
                assert!(p.panel_w <= w && p.panel_h <= h * 0.8 + 40.0, "{n} on {w}x{h}");
                assert!(p.tiles[0].w > 30.0, "{n} on {w}x{h}: {}", p.tiles[0].w);
            }
        }
    }

    #[test]
    fn wide_rather_than_tall() {
        let cols = |n| switcher::place_grid(n, 1920.0, 1080.0, 0.0, PAD, HEAD).cols;
        assert_eq!((cols(1), cols(2), cols(3), cols(4)), (1, 2, 3, 2));
        assert_eq!((cols(5), cols(6), cols(7), cols(8), cols(9)), (3, 3, 4, 4, 3));
    }
}
