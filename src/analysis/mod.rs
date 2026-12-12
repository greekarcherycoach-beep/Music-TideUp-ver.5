//! Song analysis: genre (MAEST), key (OpenKeyScan), tempo (DeepRhythm) + energy / danceability.
pub mod basic;
pub mod deeprhythm;
pub mod dsp;
pub mod maest;
pub mod models;
pub mod openkey;

use crate::audio;
use crate::journal::Op;
use crate::tags::{self, EditSpec};
use crate::util::{self, Cancel};
use anyhow::{anyhow, Result};
use lofty::tag::ItemKey;
use maest::{TagFormat, Top};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyFormat {
    Standard,
    Camelot,
    OpenKey,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenreMode {
    /// Replace the existing genre
    Replace,
    /// Only files whose genre is empty
    OnlyEmpty,
    /// Add to the existing genres
    Append,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AnalysisOptions {
    pub use_maest: bool,
    pub use_key: bool,
    pub use_tempo: bool,
    /// 1 = middle 30 s, 3 = three windows
    pub windows: u8,
    pub maest_full: bool,
    pub tag_format: TagFormat,
    pub top_n: usize,
    /// percent: extra genres only if their probability is above this
    pub threshold: f32,
    pub write_genre: bool,
    pub genre_mode: GenreMode,
    pub write_bpm: bool,
    pub write_key: bool,
    pub key_format: KeyFormat,
    pub write_energy: bool,
    pub write_dance: bool,
    pub keep_bak: bool,
    pub threads: usize,
    /// Skip files already analysed (cache)
    pub use_cache: bool,
}

impl Default for AnalysisOptions {
    fn default() -> Self {
        Self {
            use_maest: true,
            use_key: true,
            use_tempo: true,
            windows: 3,
            maest_full: false,
            tag_format: TagFormat::Style,
            top_n: 2,
            threshold: 15.0,
            write_genre: true,
            genre_mode: GenreMode::OnlyEmpty,
            write_bpm: true,
            write_key: true,
            key_format: KeyFormat::Camelot,
            write_energy: false,
            write_dance: false,
            keep_bak: false,
            threads: 2,
            use_cache: true,
        }
    }
}

impl AnalysisOptions {
    pub fn needed_models(&self) -> Vec<models::Model> {
        models::needed(self.use_maest, self.maest_full, self.use_key, self.use_tempo)
    }
    fn signature(&self) -> String {
        format!("m{}k{}t{}w{}f{}", self.use_maest as u8, self.use_key as u8, self.use_tempo as u8, self.windows, self.maest_full as u8)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Analysis {
    pub top: Vec<Top>,
    pub bpm: Option<f64>,
    pub bpm_conf: f64,
    pub key_cls: Option<usize>,
    pub key_conf: f64,
    pub basic: basic::Basic,
    pub damaged: bool,
}

impl Analysis {
    pub fn genres(&self, o: &AnalysisOptions) -> Vec<String> {
        maest::build_tag(&self.top, o.top_n.max(1), o.threshold / 100.0, o.tag_format)
    }
    /// Best BPM estimate: DeepRhythm when available, else the quick estimator.
    pub fn bpm_value(&self) -> Option<f64> {
        self.bpm.or(if self.basic.bpm > 0.0 { Some(self.basic.bpm) } else { None })
    }
    pub fn key_text(&self, f: KeyFormat) -> Option<String> {
        if let Some(c) = self.key_cls {
            let (s, cam, ok, _, _) = openkey::names(c);
            return Some(match f {
                KeyFormat::Standard => s,
                KeyFormat::Camelot => cam,
                KeyFormat::OpenKey => ok,
            });
        }
        if self.basic.cam.is_empty() {
            return None;
        }
        Some(match f {
            KeyFormat::Standard => basic::short_key(&self.basic),
            KeyFormat::Camelot => self.basic.cam.clone(),
            KeyFormat::OpenKey => {
                let c: usize = self.basic.cam.trim_end_matches(|c: char| c.is_alphabetic()).parse().unwrap_or(1);
                format!("{}{}", (c + 4) % 12 + 1, if self.basic.minor { "m" } else { "d" })
            }
        })
    }
}

fn env() -> Result<&'static ort::environment::Environment> {
    static ENV: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();
    if let Some(e) = ENV.get() {
        return Ok(e);
    }
    let e = ort::init().with_name("tideup").build().map_err(|e| anyhow!("ONNX Runtime: {e}"))?;
    Ok(ENV.get_or_init(|| e))
}

/// Builds an ONNX Runtime session for `model` (errors are converted to plain strings: ort errors are not `Send`).
pub fn make_session(model: &Path, threads: usize, what: &str) -> Result<ort::session::Session> {
    let env = env()?;
    let m = |e: String| anyhow!("{what}: {e}");
    let b = ort::session::Session::builder(env).map_err(|e| m(e.to_string()))?;
    let mut b = b.with_intra_threads(threads.max(1)).map_err(|e| m(e.to_string()))?;
    b.commit_from_file(model).map_err(|e| m(e.to_string()))
}

pub struct Engines {
    pub maest: Option<maest::Maest>,
    pub key: Option<openkey::KeyNet>,
    pub tempo: Option<deeprhythm::DeepRhythm>,
}

impl Engines {
    pub fn load(o: &AnalysisOptions) -> Result<Self> {
        let th = o.threads.clamp(1, 8);
        let maest = if o.use_maest {
            let m = if o.maest_full { models::Model::MaestFull } else { models::Model::MaestQuant };
            Some(maest::Maest::load(&m.path(), &models::Model::MaestConfig.path(), th)?)
        } else {
            None
        };
        let key = if o.use_key { Some(openkey::KeyNet::load(&models::Model::KeyNet.path(), th)?) } else { None };
        let tempo = if o.use_tempo { Some(deeprhythm::DeepRhythm::load(&models::Model::DeepRhythm.path(), th)?) } else { None };
        Ok(Engines { maest, key, tempo })
    }
}

pub fn analyze_file(eng: &Engines, path: &Path, o: &AnalysisOptions, cancel: &Cancel) -> Result<Analysis> {
    let d = audio::decode_file(path, Some(1800.0), Some(cancel))?;
    if cancel.is_cancelled() {
        return Err(anyhow!("ακυρώθηκε"));
    }
    if d.frames() < d.sample_rate as usize * 3 {
        return Err(anyhow!("πολύ σύντομο αρχείο (<3 s)"));
    }
    let mono = d.mono();
    let y16 = audio::resample(&mono, d.sample_rate, 16000);
    let mut a = Analysis { damaged: d.damaged, basic: basic::analyze(&y16, 16000.0), ..Default::default() };
    if let Some(m) = &eng.maest {
        a.top = m.classify(&y16, o.windows as usize, 10)?;
    }
    if eng.key.is_some() || eng.tempo.is_some() {
        let mut y44 = audio::resample(&mono, d.sample_rate, 44100);
        let pk = y44.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if pk > 0.0 {
            let g = 0.95 / pk;
            y44.iter_mut().for_each(|v| *v *= g);
        }
        drop(mono);
        if let Some(k) = &eng.key {
            match k.key(&y44) {
                Ok(r) => {
                    a.key_cls = Some(r.cls);
                    a.key_conf = r.conf;
                }
                Err(e) => eprintln!("key {}: {e}", path.display()),
            }
        }
        if cancel.is_cancelled() {
            return Err(anyhow!("ακυρώθηκε"));
        }
        if let Some(t) = &eng.tempo {
            match t.tempo(&y44) {
                Ok(r) => {
                    a.bpm = Some(r.bpm);
                    a.bpm_conf = r.conf;
                }
                Err(e) => eprintln!("tempo {}: {e}", path.display()),
            }
        }
    }
    Ok(a)
}

/// What gets written for one file.
pub fn write_tags(path: &Path, a: &Analysis, o: &AnalysisOptions) -> Result<Option<Op>> {
    let mut sets: Vec<(ItemKey, String)> = vec![];
    let mut genres: Option<Vec<String>> = None;
    let mut keys: Vec<ItemKey> = vec![];
    if o.write_genre {
        let g = a.genres(o);
        if !g.is_empty() {
            keys.push(ItemKey::Genre);
            genres = Some(g);
        }
    }
    if o.write_bpm {
        if let Some(b) = a.bpm_value() {
            keys.push(ItemKey::IntegerBpm);
            sets.push((ItemKey::IntegerBpm, format!("{}", b.round() as i64)));
        }
    }
    if o.write_key {
        if let Some(k) = a.key_text(o.key_format) {
            keys.push(ItemKey::InitialKey);
            sets.push((ItemKey::InitialKey, k));
        }
    }
    if o.write_energy {
        let k = ItemKey::Unknown("ENERGY".into());
        keys.push(k.clone());
        sets.push((k, a.basic.energy.to_string()));
    }
    if o.write_dance {
        let k = ItemKey::Unknown("DANCEABILITY".into());
        keys.push(k.clone());
        sets.push((k, a.basic.dance.to_string()));
    }
    if keys.is_empty() {
        return Ok(None);
    }
    let old = tags::read_values(path, &keys)?;
    if let Some(g) = &genres {
        let cur = old.get("Genre").cloned().unwrap_or_default();
        let cur: Vec<String> = cur.iter().flat_map(|s| tags::split_multi(s)).collect();
        let new: Option<Vec<String>> = match o.genre_mode {
            GenreMode::Replace => Some(g.clone()),
            GenreMode::OnlyEmpty => {
                if cur.is_empty() {
                    Some(g.clone())
                } else {
                    None
                }
            }
            GenreMode::Append => {
                let mut v = cur.clone();
                for x in g {
                    if !v.iter().any(|y| y.eq_ignore_ascii_case(x)) {
                        v.push(x.clone());
                    }
                }
                if v == cur {
                    None
                } else {
                    Some(v)
                }
            }
        };
        let spec = EditSpec { allow: keys.clone(), allow_pictures: false, keep_bak: o.keep_bak };
        tags::safe_edit(path, &spec, |tf| {
            if let Some(n) = &new {
                tags::set_genres(tf, n);
            }
            for (k, v) in &sets {
                tags::set_text(tf, k.clone(), v);
            }
            Ok(())
        })?;
    } else {
        let spec = EditSpec { allow: keys.clone(), allow_pictures: false, keep_bak: o.keep_bak };
        tags::safe_edit(path, &spec, |tf| {
            for (k, v) in &sets {
                tags::set_text(tf, k.clone(), v);
            }
            Ok(())
        })?;
    }
    Ok(Some(Op::Tags { path: path.to_path_buf(), old }))
}

/// Results cache: path|size|mtime|engines -> analysis.
#[derive(Default, Serialize, Deserialize)]
pub struct Cache {
    pub map: HashMap<String, Analysis>,
}

impl Cache {
    fn file() -> std::path::PathBuf {
        util::app_dir().join("analysis-cache.json")
    }
    pub fn load() -> Self {
        std::fs::read_to_string(Self::file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string(self) {
            let tmp = Self::file().with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, Self::file());
            }
        }
    }
    pub fn key(t: &crate::model::Track, o: &AnalysisOptions) -> String {
        format!("{}|{}|{}|{}", t.path.display(), t.size, t.mtime, o.signature())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_on_click_track() {
        // 120 BPM clicks over a tone, 16 kHz
        let sr = 16000usize;
        let y: Vec<f32> = (0..sr * 20)
            .map(|i| {
                let beat = sr / 2;
                let p = i % beat;
                let env = if p < 800 { (1.0 - p as f32 / 800.0) * 0.8 } else { 0.0 };
                env * (2.0 * std::f32::consts::PI * 200.0 * i as f32 / sr as f32).sin() + 0.02 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin()
            })
            .collect();
        let b = basic::analyze(&y, sr as f64);
        assert!(b.dur > 19.0);
        assert!(b.energy <= 100 && b.dance <= 100);
        assert!(b.bpm > 40.0 && b.bpm < 220.0);
    }

    #[test]
    fn key_formats() {
        let mut a = Analysis::default();
        a.key_cls = Some(7);
        assert_eq!(a.key_text(KeyFormat::Standard).unwrap(), "Am");
        assert_eq!(a.key_text(KeyFormat::Camelot).unwrap(), "8A");
        assert_eq!(a.key_text(KeyFormat::OpenKey).unwrap(), "1m");
    }

    /// Needs real models: TIDEUP_TEST_MODELS=<dir with keynet.onnx, deeprhythm.onnx> and ORT_DYLIB_PATH.
    #[test]
    #[ignore]
    fn real_models_smoke() {
        let dir = std::path::PathBuf::from(std::env::var("TIDEUP_TEST_MODELS").unwrap());
        let sr = 44100usize;
        // 120 BPM kick pattern + A minor chord, 40 s
        let y: Vec<f32> = (0..sr * 40)
            .map(|i| {
                let t = i as f32 / sr as f32;
                let p = i % (sr / 2);
                let kick = if p < 4000 { (1.0 - p as f32 / 4000.0) * (2.0 * std::f32::consts::PI * 60.0 * t).sin() } else { 0.0 };
                let chord: f32 = [220.0f32, 261.63, 329.63].iter().map(|f| (2.0 * std::f32::consts::PI * f * t).sin()).sum::<f32>() * 0.1;
                (kick * 0.8 + chord).clamp(-1.0, 1.0)
            })
            .collect();
        let k = openkey::KeyNet::load(&dir.join("keynet.onnx"), 2).unwrap().key(&y).unwrap();
        println!("key {} conf {:.2}", openkey::NAMES[k.cls], k.conf);
        let t = deeprhythm::DeepRhythm::load(&dir.join("deeprhythm.onnx"), 2).unwrap().tempo(&y).unwrap();
        println!("tempo {} (coarse {}) conf {:.2}", t.bpm, t.coarse, t.conf);
        assert!((t.bpm - 120.0).abs() < 3.0 || (t.bpm - 60.0).abs() < 2.0 || (t.bpm - 240.0).abs() < 4.0);
    }
}
