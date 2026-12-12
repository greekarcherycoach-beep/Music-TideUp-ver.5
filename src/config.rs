//! Persistent settings (JSON in the user's config folder).
use crate::util;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Discogs personal token supplied by the user (can be changed in the Settings window).
pub const DEFAULT_DISCOGS_TOKEN: &str = "qaNWYfuipngZMbwmLJmTqKfSALgWAGCSVBSNIFfp";

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// Not remembered between runs: the program always starts with an empty folder list.
    #[serde(skip)]
    pub folders: Vec<PathBuf>,
    pub recursive: bool,
    pub threads: usize,
    pub discogs_token: String,
    pub lastfm_key: String,
    /// Where "quarantined" files go (None = default app folder)
    pub quarantine_dir: Option<PathBuf>,
    /// Keep a `.bak` copy of every file whose tags are rewritten
    pub keep_bak: bool,
    pub rename: crate::rename::RenameOptions,
    pub dupes: crate::dupes::DupeOptions,
    pub covers: crate::covers::CoverOptions,
    pub analysis: crate::analysis::AnalysisOptions,
    pub convert: crate::convert::ConvertOptions,
    pub genres: crate::genres::GenreOptions,
}

impl Default for Settings {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        Settings {
            folders: vec![],
            recursive: true,
            threads: cores.clamp(2, 8),
            discogs_token: DEFAULT_DISCOGS_TOKEN.to_string(),
            lastfm_key: String::new(),
            quarantine_dir: None,
            keep_bak: false,
            rename: Default::default(),
            dupes: Default::default(),
            covers: Default::default(),
            analysis: Default::default(),
            convert: Default::default(),
            genres: Default::default(),
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        util::app_dir().join("settings.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let tmp = Self::path().with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, Self::path());
            }
        }
    }
    pub fn quarantine_root(&self) -> PathBuf {
        self.quarantine_dir.clone().unwrap_or_else(util::default_quarantine_dir)
    }
}
