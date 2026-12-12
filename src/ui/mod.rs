//! Tabs and the context object they receive.
use crate::config::Settings;
use crate::model::Library;
use eframe::egui;
use std::path::PathBuf;

pub mod analysis_tab;
pub mod convert_tab;
pub mod covers_tab;
pub mod dupes_tab;
pub mod genres_tab;
pub mod rename_tab;
pub mod widgets;

/// Things a tab can ask the application shell to do.
pub enum AppAction {
    /// Files were removed / renamed away (`removed`) or created / modified (`changed`):
    /// the shell re-reads their tags and updates the library.
    Refresh { removed: Vec<PathBuf>, changed: Vec<PathBuf> },
    /// Show a short message at the bottom of the window.
    Toast(String),
    /// Re-scan all folders from scratch.
    RescanAll,
}

pub struct TabCtx<'a> {
    pub lib: &'a Library,
    pub settings: &'a mut Settings,
    pub egui: &'a egui::Context,
    pub actions: &'a mut Vec<AppAction>,
}

impl TabCtx<'_> {
    pub fn toast(&mut self, s: impl Into<String>) {
        self.actions.push(AppAction::Toast(s.into()));
    }
    pub fn refresh(&mut self, removed: Vec<PathBuf>, changed: Vec<PathBuf>) {
        self.actions.push(AppAction::Refresh { removed, changed });
    }
}
