//! Shared data model: one `Track` per audio file in the library.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub path: PathBuf,
    pub size: u64,
    /// Unix seconds
    pub mtime: i64,
    /// lower-case extension without the dot
    pub ext: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub albumartist: String,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub year: Option<u32>,
    pub genres: Vec<String>,
    pub bpm: Option<f32>,
    /// Initial key as stored in the tag (free text)
    pub key: String,
    pub has_cover: bool,
    pub duration: f64,
    /// kbps (0 = unknown)
    pub bitrate: u32,
    pub sample_rate: u32,
    pub channels: u8,
    pub bit_depth: Option<u8>,
    /// Set when the file could not be parsed (tags are then empty)
    pub error: Option<String>,
}

impl Track {
    pub fn file_name(&self) -> String {
        self.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn stem(&self) -> String {
        self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or_else(|| Path::new(""))
    }
    pub fn genre_string(&self) -> String {
        self.genres.join("; ")
    }
}

#[derive(Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub roots: Vec<PathBuf>,
    index: HashMap<PathBuf, usize>,
}

impl Library {
    pub fn new(roots: Vec<PathBuf>, tracks: Vec<Track>) -> Self {
        let mut l = Library { tracks, roots, index: HashMap::new() };
        l.reindex();
        l
    }
    fn reindex(&mut self) {
        self.index = self.tracks.iter().enumerate().map(|(i, t)| (t.path.clone(), i)).collect();
    }
    pub fn get(&self, p: &Path) -> Option<&Track> {
        self.index.get(p).map(|&i| &self.tracks[i])
    }
    pub fn len(&self) -> usize {
        self.tracks.len()
    }
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }
    /// Remove `removed` paths and insert/replace the given tracks.
    pub fn apply_refresh(&mut self, removed: &[PathBuf], changed: Vec<Track>) {
        if !removed.is_empty() {
            let rm: std::collections::HashSet<&PathBuf> = removed.iter().collect();
            self.tracks.retain(|t| !rm.contains(&t.path));
            self.reindex();
        }
        for t in changed {
            match self.index.get(&t.path) {
                Some(&i) => self.tracks[i] = t,
                None => {
                    self.index.insert(t.path.clone(), self.tracks.len());
                    self.tracks.push(t);
                }
            }
        }
        self.tracks.sort_by(|a, b| a.path.to_string_lossy().to_lowercase().cmp(&b.path.to_string_lossy().to_lowercase()));
        self.reindex();
    }
}
