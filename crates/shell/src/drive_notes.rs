//! A one-way Markdown copy of Quick note. Drive for desktop, not Smooth, uploads it.
//! Only the chosen folder is touched. The private local note remains authoritative.
use crate::app::{file, App, Tick};
use crate::jobs::Msg;
use crate::state::{Field, NoteStatus};
use crate::views::topic;
use smooth_core::date;
use smooth_platform::{creds, util};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum CopyState {
    #[default]
    Idle,
    Picking,
    Waiting,
    Writing,
    Copied,
    Offline,
    Conflict,
}

impl CopyState {
    pub fn busy(self) -> bool {
        matches!(self, Self::Picking | Self::Writing)
    }
}

fn fresh_id() -> String {
    let stamp = date::stamp(util::local_now());
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("Smooth {stamp} {nanos}-{}", std::process::id())
}

fn receipt() -> PathBuf {
    file("scratchpad-copy.dpapi")
}

/// Never follow a filename in a receipt outside the selected directory.
fn target(dir: &Path, id: &str) -> io::Result<PathBuf> {
    if !dir.is_absolute() || !id.starts_with("Smooth ") || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b" -".contains(&b)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(dir.join(format!("{id}.md")))
}

/// Refuse to replace a file we didn't create or one changed by another editor.
/// A missing mount must never cause a local fallback directory to be created.
fn write_copy(path: &Path, previous: Option<&str>, text: &str) -> io::Result<()> {
    if let Some(previous) = previous {
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() > 4 * 65536 {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let data = std::fs::read(path)?;
        if data == text.as_bytes() {
            return Ok(());
        }
        if data != previous.as_bytes() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
    }
    if previous.is_none() {
        let mut dest = std::fs::File::create_new(path)?;
        dest.write_all(text.as_bytes())?;
        return dest.sync_all();
    }
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = std::fs::File::create_new(&temp)?;
    let result = f.write_all(text.as_bytes()).and_then(|()| f.sync_all());
    drop(f);
    let result = result.and_then(|()| std::fs::rename(&temp, path));
    let _ = std::fs::remove_file(temp);
    result
}

fn copy_to(folder: &str, text: &str) -> io::Result<()> {
    let dir = Path::new(folder);
    let record = receipt();
    let old = if record.try_exists()? {
        let raw = creds::load_secret(&record).ok_or(io::ErrorKind::InvalidData)?;
        let (saved_dir, id, last): (String, String, String) = serde_json::from_str(&raw).map_err(|_| io::ErrorKind::InvalidData)?;
        (saved_dir == folder).then_some((id, last))
    } else {
        None
    };
    let id = old.as_ref().map_or_else(fresh_id, |(id, _)| id.clone());
    let path = target(dir, &id)?;
    let last = old.as_ref().map(|(_, last)| last.as_str());
    write_copy(&path, last, text)?;
    if last != Some(text) {
        // The receipt also contains note text and must never be stored as plaintext.
        let raw = serde_json::to_string(&(folder, id, text)).map_err(|_| io::ErrorKind::InvalidData)?;
        creds::save_secret(&record, "Smooth Quick note copy", &raw).map_err(|_| io::ErrorKind::Other)?;
    }
    Ok(())
}

impl App {
    fn can_copy_notes(&self) -> bool {
        !self.run.trial && !self.run.hands_off && self.st.note_status != NoteStatus::Locked
    }

    pub fn pick_note_folder(&mut self) {
        if !self.can_copy_notes() || self.st.note_copy.busy() || self.st.cfg.home.sync_notes {
            return;
        }
        self.st.note_copy = CopyState::Picking;
        self.dirty |= topic::VIEW;
        let link = self.link.clone();
        util::thread("note folder", move || link.send(Msg::NoteFolder(crate::pick::folder())));
    }

    pub fn chosen_note_folder(&mut self, path: Option<String>) {
        if self.st.note_copy != CopyState::Picking {
            return;
        }
        self.st.note_copy = CopyState::Idle;
        self.dirty |= topic::VIEW;
        if let Some(path) = path.filter(|p| Path::new(p).is_absolute()) {
            self.set(|c| {
                c.home.note_folder = path;
                c.home.sync_notes = false;
            });
        }
    }

    pub fn toggle_note_sync(&mut self, on: bool) {
        if !self.can_copy_notes() || self.st.note_copy.busy() || self.st.cfg.home.note_folder.is_empty() {
            return;
        }
        self.set(|c| c.home.sync_notes = on);
        self.cancel(Tick::CopyNote);
        self.st.note_copy = CopyState::Idle;
        if on {
            self.schedule_note_copy();
        }
    }

    pub fn schedule_note_copy(&mut self) {
        if !self.can_copy_notes() || !self.st.cfg.home.sync_notes || self.st.note_copy.busy() || self.st.note_copy == CopyState::Conflict {
            return;
        }
        if self.st.draft(Field::Scratchpad).trim().is_empty() {
            self.st.note_copy = CopyState::Idle;
            self.cancel(Tick::CopyNote);
            return;
        }
        self.st.note_copy = CopyState::Waiting;
        self.later(Tick::CopyNote, 1500);
    }

    pub fn copy_note_to_folder(&mut self) {
        if !self.can_copy_notes() || !self.st.cfg.home.sync_notes || self.st.note_copy.busy() || self.st.note_status != NoteStatus::Ready {
            return;
        }
        let text = self.st.draft(Field::Scratchpad).to_owned();
        if text.trim().is_empty() {
            return;
        }
        self.cancel(Tick::CopyNote);
        self.st.note_copy = CopyState::Writing;
        self.dirty |= topic::VIEW;
        let link = self.link.clone();
        let folder = self.st.cfg.home.note_folder.clone();
        util::thread("note copy", move || {
            let state = match copy_to(&folder, &text) {
                Ok(()) => CopyState::Copied,
                Err(e) if matches!(e.kind(), io::ErrorKind::InvalidData | io::ErrorKind::AlreadyExists) => CopyState::Conflict,
                Err(_) => CopyState::Offline,
            };
            link.send(Msg::NoteCopied(text, state));
        });
    }

    pub fn note_copied(&mut self, text: String, result: CopyState) {
        self.st.note_copy = result;
        self.dirty |= topic::VIEW;
        if result == CopyState::Offline {
            self.after(Tick::CopyNote, 30_000);
        } else if result == CopyState::Copied && text != self.st.draft(Field::Scratchpad) {
            self.schedule_note_copy();
        }
    }

    pub fn new_note(&mut self) {
        // Only rotate after the current note was saved and its Markdown copy was written.
        if !self.can_copy_notes() || self.st.note_copy != CopyState::Copied || self.st.note_status != NoteStatus::Ready || !self.st.cfg.home.sync_notes {
            return;
        }
        let archive = file("note-archive").join(format!("{}.dpapi", fresh_id()));
        let text = self.st.draft(Field::Scratchpad);
        if creds::save_secret(&archive, "Smooth archived note", text).is_err() || std::fs::remove_file(receipt()).is_err() {
            self.st.note_copy = CopyState::Offline;
            self.dirty |= topic::VIEW;
            return;
        }
        self.st.note_copy = CopyState::Idle;
        self.st.note_limit = false;
        self.st.note_undo.clear();
        self.st.drafts.insert(Field::Scratchpad, Default::default());
        self.unsaved.scratchpad = true;
        self.save_note();
        self.set_field(Some(Field::Scratchpad));
        self.dirty |= topic::VIEW;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_is_idempotent_and_preserves_edits() {
        let dir = std::env::temp_dir().join(fresh_id());
        let path = target(&dir, "Smooth 1").unwrap();
        assert!(write_copy(&path, None, "offline").is_err());
        assert!(!dir.exists());
        std::fs::create_dir(&dir).unwrap();
        write_copy(&path, None, "first\n📝").unwrap();
        assert!(write_copy(&path, None, "collision").is_err());
        write_copy(&path, Some("first\n📝"), "second").unwrap();
        write_copy(&path, Some("first\n📝"), "second").unwrap();
        std::fs::write(&path, "edited elsewhere").unwrap();
        assert!(write_copy(&path, Some("second"), "third").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited elsewhere");
        assert!(target(&dir, "Smooth ../other").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
