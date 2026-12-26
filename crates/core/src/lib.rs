//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod agents;
pub mod calc;
pub mod codes;
pub mod config;
pub mod date;
pub mod dictation;
pub mod edit;
pub mod feeds;
pub mod gestures;
pub mod google;
pub mod hermes;
pub mod i18n;
pub mod ics;
pub mod layout;
pub mod providers;
pub mod quickadd;
pub mod release;
pub mod removal;
pub mod search;
pub mod stash;
pub mod store;
pub mod switcher;
pub mod tasks;
pub mod toast;
pub mod tray_menu;
pub mod usage;
pub mod workspaces;

pub use smooth_shapes::{color, geom, rect, Rect};

/// The one place the product name lives.
pub const APP: &str = "Smooth";
