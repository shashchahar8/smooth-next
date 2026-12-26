//! Google sign-in is initiated only by the user. Network and credential work stay off the UI thread.
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::views::topic;
use smooth_core::google::GoogleCache;
use smooth_platform::{google, util};
use std::time::Duration;

impl App {
    pub fn google_start(&mut self) {
        if self.run.trial || self.run.hands_off || !self.st.cfg.google.enabled {
            return;
        }
        if google::connected() {
            self.st.google = google::load_cache();
            self.st.rebuild_events();
            self.later(Tick::Google, 0);
        } else {
            self.st.google_error = true;
        }
    }

    pub fn google_sync(&mut self, connect: bool) {
        if self.run.trial || self.run.hands_off || self.st.google_busy {
            return;
        }
        let mut cfg = self.st.cfg.google.clone();
        if !connect && !cfg.enabled {
            return;
        }
        let valid_id = cfg.client_id.ends_with(".apps.googleusercontent.com") && cfg.client_id.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b));
        if !valid_id || (!cfg.sync_calendar && !cfg.sync_tasks) {
            self.st.google_error = true;
            self.dirty |= topic::VIEW;
            return;
        }
        cfg.allow_write = false;
        self.cancel(Tick::Google);
        self.st.google_busy = true;
        self.st.google_error = false;
        self.dirty |= topic::VIEW;
        let link = self.link.clone();
        util::thread("google", move || {
            let result = (|| {
                if connect {
                    google::authorize(
                        &cfg,
                        |url| {
                            util::open(url);
                        },
                        Duration::from_secs(180),
                    )?;
                }
                google::sync(&cfg)
            })();
            link.send(Msg::Google(Box::new(result)));
        });
    }

    pub fn google_done(&mut self, result: Result<GoogleCache, String>) {
        self.st.google_busy = false;
        self.st.google_error = result.is_err();
        if let Ok(cache) = result {
            self.st.google = cache;
            self.st.rebuild_events();
        }
        if google::connected() {
            self.set(|c| {
                c.google.enabled = true;
                c.google.allow_write = false;
            });
            self.later(Tick::Google, u64::from(self.st.cfg.google.sync_minutes) * 60_000);
        }
        self.dirty |= topic::VIEW | topic::AGENDA;
    }

    pub fn google_disconnect(&mut self) {
        if self.run.trial || self.run.hands_off || self.st.google_busy {
            return;
        }
        self.cancel(Tick::Google);
        google::disconnect();
        self.st.google = GoogleCache::default();
        self.st.google_error = google::connected();
        self.set(|c| c.google.enabled = false);
        self.st.rebuild_events();
        self.dirty |= topic::VIEW | topic::AGENDA;
    }
}
