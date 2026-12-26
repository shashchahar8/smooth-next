//! A single, local, auto-saving note. No clipboard or cloud access until explicitly requested.
use crate::state::{Act, Field, NoteStatus};
use crate::ui::{g, Role, Ui};
use smooth_core::i18n::tr;

pub fn draw(ui: &mut Ui) {
    let mut a = ui.p.area().inset(16.0, 14.0);
    let mut head = a.cut_top(34.0);
    ui.icon_button(head.cut_right(34.0), g::CLOSE, tr("Close"), Act::Close);
    ui.text(tr("Quick note"), head, 18.0, 600, ui.c.text);
    a.cut_top(8.0);
    let st = ui.st;
    if st.note_status == NoteStatus::Locked {
        ui.para(tr("This note could not be opened. The saved file has not been changed."), a, 14.0, ui.c.bad);
        return;
    }
    let status = match st.note_status {
        NoteStatus::Temporary => tr("Temporary note. Changes will not be saved."),
        NoteStatus::Failed => tr("Not saved. Press Ctrl+S to retry."),
        _ if st.note_limit => tr("Note limit reached. Text was not added."),
        NoteStatus::Pending => tr("Saving…"),
        _ => tr("Saved on this device"),
    };
    let footer = a.cut_bottom(24.0);
    let color = if st.note_status == NoteStatus::Failed || st.note_limit { ui.c.bad } else { ui.c.dim };
    ui.text(status, footer, 12.0, 400, color);
    a.cut_bottom(6.0);
    ui.p.fill(a, 14.0, ui.c.well);
    let s = ui.spot(a, tr("Quick note"), 14.0, Act::Field(Field::Scratchpad));
    s.role = Role::Field;
    s.glow = None;
    let box_area = a.inset(12.0, 10.0);
    let size = 15.0;
    let t = st.drafts.get(&Field::Scratchpad);
    let text = st.draft(Field::Scratchpad);
    let (caret, anchor) = t.map_or((0, 0), |t| (t.caret, t.anchor));
    if text.is_empty() {
        ui.para(tr("Write a note…"), box_area, size, ui.c.faint);
    }
    let (origin, cursor) = ui.p.note(text, box_area, size, (ui.c.text, ui.c.accent.alpha(0.32)), caret, anchor);
    ui.out.edits.push((Field::Scratchpad, origin, size));
    if st.field == Some(Field::Scratchpad) {
        ui.out.caret = Some(cursor);
    }
}
