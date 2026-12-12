//! Tag reading and *safe* tag writing (lofty).
//!
//! Every write goes through [`safe_edit`]:
//!   1. the original file is copied to a temporary file next to it,
//!   2. the change is written to the copy only,
//!   3. the copy is re-read and compared with the original (all tags except the ones we meant to
//!      change, plus duration / sample rate / channels),
//!   4. only if everything matches, the copy atomically replaces the original.
//! The original is therefore never left half-written, and a verification failure leaves it untouched.
use crate::model::Track;
use crate::util;
use anyhow::{anyhow, bail, Context, Result};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue, Tag, TagItem, TagType};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

pub fn read_tagged(path: &Path) -> Result<TaggedFile> {
    let probe = Probe::open(path).with_context(|| format!("άνοιγμα {}", path.display()))?;
    let probe = probe.options(ParseOptions::new());
    let tf = probe.guess_file_type()?.read().with_context(|| format!("ανάγνωση {}", path.display()))?;
    Ok(tf)
}

fn first_str(tag: &Tag, key: &ItemKey) -> Option<String> {
    tag.get_strings(key).map(|s| s.trim().to_string()).find(|s| !s.is_empty())
}

fn parse_num(s: &str) -> Option<u32> {
    let d: String = s.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    d.parse().ok()
}

/// Split a raw multi-value genre string ("Rock; Pop / Indie") into values.
pub fn split_multi(s: &str) -> Vec<String> {
    s.split(|c| c == ';' || c == '\0')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Reads everything the app needs from a file. Never fails: errors are recorded in `Track::error`.
pub fn read_track(path: &Path) -> Track {
    let mut t = Track { path: path.to_path_buf(), ext: util::ext_of(path), ..Default::default() };
    if let Ok(md) = std::fs::metadata(path) {
        t.size = md.len();
        t.mtime = util::mtime_secs(&md);
    }
    let tf = match read_tagged(path) {
        Ok(tf) => tf,
        Err(e) => {
            t.error = Some(format!("{e:#}"));
            t.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            return t;
        }
    };
    let props = tf.properties();
    t.duration = props.duration().as_secs_f64();
    t.bitrate = props.audio_bitrate().or(props.overall_bitrate()).unwrap_or(0);
    t.sample_rate = props.sample_rate().unwrap_or(0);
    t.channels = props.channels().unwrap_or(0);
    t.bit_depth = props.bit_depth();
    let mut tags: Vec<&Tag> = Vec::new();
    if let Some(p) = tf.primary_tag() {
        tags.push(p);
    }
    for x in tf.tags() {
        if !tags.iter().any(|y| y.tag_type() == x.tag_type()) {
            tags.push(x);
        }
    }
    for tag in &tags {
        t.has_cover |= !tag.pictures().is_empty();
        if t.title.is_empty() {
            t.title = first_str(tag, &ItemKey::TrackTitle).unwrap_or_default();
        }
        if t.artist.is_empty() {
            t.artist = first_str(tag, &ItemKey::TrackArtist).unwrap_or_default();
        }
        if t.album.is_empty() {
            t.album = first_str(tag, &ItemKey::AlbumTitle).unwrap_or_default();
        }
        if t.albumartist.is_empty() {
            t.albumartist = first_str(tag, &ItemKey::AlbumArtist).unwrap_or_default();
        }
        if t.track.is_none() {
            t.track = first_str(tag, &ItemKey::TrackNumber).and_then(|s| parse_num(&s));
        }
        if t.disc.is_none() {
            t.disc = first_str(tag, &ItemKey::DiscNumber).and_then(|s| parse_num(&s));
        }
        if t.year.is_none() {
            t.year = first_str(tag, &ItemKey::RecordingDate)
                .or_else(|| first_str(tag, &ItemKey::Year))
                .and_then(|s| parse_num(&s));
        }
        if t.genres.is_empty() {
            t.genres = tag.get_strings(&ItemKey::Genre).flat_map(split_multi).collect();
        }
        if t.bpm.is_none() {
            t.bpm = first_str(tag, &ItemKey::IntegerBpm)
                .or_else(|| first_str(tag, &ItemKey::Bpm))
                .and_then(|s| s.replace(',', ".").parse::<f32>().ok());
        }
        if t.key.is_empty() {
            t.key = first_str(tag, &ItemKey::InitialKey).unwrap_or_default();
        }
    }
    t
}

// ---------------------------------------------------------------------------
// Snapshots (used to prove that nothing but the intended fields changed)
// ---------------------------------------------------------------------------
pub type Snapshot = BTreeMap<String, Vec<String>>;

pub fn snapshot(tf: &TaggedFile, with_pictures: bool) -> Snapshot {
    let mut m: Snapshot = BTreeMap::new();
    for tag in tf.tags() {
        for item in tag.items() {
            let k = format!("{:?}|{:?}", tag.tag_type(), item.key());
            let v = match item.value() {
                ItemValue::Text(s) | ItemValue::Locator(s) => s.clone(),
                ItemValue::Binary(b) => format!("<bin {} bytes>", b.len()),
            };
            m.entry(k).or_default().push(v);
        }
        if with_pictures {
            for p in tag.pictures() {
                m.entry(format!("{:?}|PICTURE", tag.tag_type()))
                    .or_default()
                    .push(format!("{:?}:{}", p.pic_type(), p.data().len()));
            }
        }
    }
    for v in m.values_mut() {
        v.sort();
    }
    m
}

/// Compares two snapshots ignoring keys that contain one of `ignore` (Debug names of `ItemKey`).
fn diff_snapshots(before: &Snapshot, after: &Snapshot, ignore: &[String]) -> Option<String> {
    let skip = |k: &str| ignore.iter().any(|i| k.ends_with(&format!("|{}", i)));
    for (k, v) in before {
        if skip(k) {
            continue;
        }
        match after.get(k) {
            Some(a) if a == v => {}
            Some(a) => return Some(format!("{} άλλαξε: {:?} → {:?}", k, v, a)),
            None => return Some(format!("{} χάθηκε", k)),
        }
    }
    for k in after.keys() {
        if !skip(k) && !before.contains_key(k) {
            return Some(format!("{} προστέθηκε χωρίς λόγο", k));
        }
    }
    None
}

#[derive(Clone, Debug, Default)]
pub struct EditSpec {
    /// Items that are *allowed* to change (their values are not compared).
    pub allow: Vec<ItemKey>,
    /// Cover pictures are allowed to change.
    pub allow_pictures: bool,
    /// Keep the pre-edit file as `<name>.<ext>.bak`
    pub keep_bak: bool,
}

impl EditSpec {
    pub fn keys(keys: &[ItemKey]) -> Self {
        Self { allow: keys.to_vec(), ..Default::default() }
    }
    pub fn cover() -> Self {
        Self { allow_pictures: true, ..Default::default() }
    }
}

fn id3v2_major(path: &Path) -> Option<u8> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = [0u8; 10];
    f.read_exact(&mut h).ok()?;
    if &h[0..3] == b"ID3" {
        Some(h[3])
    } else {
        None
    }
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    path.with_file_name(format!(".{}.tideup-tmp", name))
}

/// Apply `edit` to a temporary copy of `path`, verify it, then atomically replace the original.
pub fn safe_edit(path: &Path, spec: &EditSpec, edit: impl FnOnce(&mut TaggedFile) -> Result<()>) -> Result<()> {
    let md = std::fs::metadata(path).with_context(|| format!("δεν βρέθηκε {}", path.display()))?;
    if md.permissions().readonly() {
        util::clear_readonly(path);
    }
    let original = read_tagged(path)?;
    let before = snapshot(&original, !spec.allow_pictures);
    let p_before = (
        original.properties().duration().as_millis() as i64,
        original.properties().sample_rate(),
        original.properties().channels(),
    );
    let use_v23 = id3v2_major(path) == Some(3);

    let tmp = tmp_path_for(path);
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(path, &tmp).with_context(|| "δημιουργία προσωρινού αντιγράφου")?;
    let result = (|| -> Result<()> {
        let mut tf = read_tagged(&tmp)?;
        edit(&mut tf)?;
        let mut opts = WriteOptions::default();
        opts.use_id3v23(use_v23);
        tf.save_to_path(&tmp, opts).context("εγγραφή tags")?;
        // ---- verification
        let check = read_tagged(&tmp).context("επανάγνωση μετά την εγγραφή")?;
        let after = snapshot(&check, !spec.allow_pictures);
        let ignore: Vec<String> = spec.allow.iter().map(|k| format!("{:?}", k)).collect();
        if let Some(d) = diff_snapshots(&before, &after, &ignore) {
            bail!("η επαλήθευση απέτυχε – {}", d);
        }
        let p_after = (
            check.properties().duration().as_millis() as i64,
            check.properties().sample_rate(),
            check.properties().channels(),
        );
        if (p_before.0 - p_after.0).abs() > 1500 || p_before.1 != p_after.1 || p_before.2 != p_after.2 {
            bail!("η επαλήθευση απέτυχε – άλλαξαν οι ιδιότητες του ήχου");
        }
        let (nlen, olen) = (std::fs::metadata(&tmp)?.len(), md.len());
        if nlen + 2_000_000 < olen / 2 {
            bail!("η επαλήθευση απέτυχε – το αρχείο έγινε ύποπτα μικρότερο");
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            if spec.keep_bak {
                let bak = path.with_file_name(format!("{}.bak", path.file_name().unwrap().to_string_lossy()));
                if !bak.exists() {
                    let _ = std::fs::copy(path, &bak);
                }
            }
            if let Err(e) = std::fs::rename(&tmp, path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(anyhow!("αντικατάσταση αρχείου: {e}"));
            }
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------------------
// Convenience editors (use inside `safe_edit`)
// ---------------------------------------------------------------------------
/// The tag we write to: the primary one, creating it when the file has none.
pub fn ensure_tag(tf: &mut TaggedFile) -> &mut Tag {
    if tf.primary_tag().is_none() && tf.first_tag().is_none() {
        let t = Tag::new(tf.primary_tag_type());
        tf.insert_tag(t);
    }
    let pt = tf.primary_tag_type();
    if tf.tag(pt).is_some() {
        tf.tag_mut(pt).unwrap()
    } else {
        tf.first_tag_mut().unwrap()
    }
}

pub fn set_text(tf: &mut TaggedFile, key: ItemKey, value: &str) {
    let tag = ensure_tag(tf);
    tag.remove_key(&key);
    let v = value.trim();
    if !v.is_empty() {
        tag.push(TagItem::new(key, ItemValue::Text(v.to_string())));
    }
}

/// Replace the genre field. ID3v2.3 / MP4 get a single "A; B" string, others one item per value.
pub fn set_genres(tf: &mut TaggedFile, genres: &[String]) {
    let single = matches!(tf.primary_tag_type(), TagType::Id3v2 | TagType::Mp4Ilst);
    let tag = ensure_tag(tf);
    tag.remove_key(&ItemKey::Genre);
    let g: Vec<&String> = genres.iter().filter(|s| !s.trim().is_empty()).collect();
    if g.is_empty() {
        return;
    }
    if single {
        let joined = g.iter().map(|s| s.trim()).collect::<Vec<_>>().join("; ");
        tag.push(TagItem::new(ItemKey::Genre, ItemValue::Text(joined)));
    } else {
        for s in g {
            tag.push(TagItem::new(ItemKey::Genre, ItemValue::Text(s.trim().to_string())));
        }
    }
}

pub fn mime_of(data: &[u8]) -> Option<MimeType> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(MimeType::Jpeg)
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(MimeType::Png)
    } else {
        None
    }
}

/// Replace the front cover with `data` (JPEG or PNG bytes).
pub fn set_cover(tf: &mut TaggedFile, data: Vec<u8>) -> Result<()> {
    let mime = mime_of(&data).ok_or_else(|| anyhow!("η εικόνα δεν είναι JPEG/PNG"))?;
    let tag = ensure_tag(tf);
    tag.remove_picture_type(PictureType::CoverFront);
    tag.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(mime), None, data));
    Ok(())
}

/// Returns the embedded front cover (or the first picture) of a file.
pub fn read_cover(path: &Path) -> Option<Vec<u8>> {
    let tf = read_tagged(path).ok()?;
    for tag in tf.tags() {
        if let Some(p) = tag.pictures().iter().find(|p| p.pic_type() == PictureType::CoverFront).or_else(|| tag.pictures().first()) {
            return Some(p.data().to_vec());
        }
    }
    None
}

/// Read the current text values of the given keys (used by the journal for undo).
pub fn read_values(path: &Path, keys: &[ItemKey]) -> Result<BTreeMap<String, Vec<String>>> {
    let tf = read_tagged(path)?;
    let mut out = BTreeMap::new();
    if let Some(tag) = tf.primary_tag().or_else(|| tf.first_tag()) {
        for k in keys {
            out.insert(format!("{:?}", k), tag.get_strings(k).map(|s| s.to_string()).collect());
        }
    }
    Ok(out)
}

pub fn key_from_name(name: &str) -> Option<ItemKey> {
    Some(match name {
        "Genre" => ItemKey::Genre,
        "TrackTitle" => ItemKey::TrackTitle,
        "TrackArtist" => ItemKey::TrackArtist,
        "AlbumTitle" => ItemKey::AlbumTitle,
        "AlbumArtist" => ItemKey::AlbumArtist,
        "IntegerBpm" => ItemKey::IntegerBpm,
        "Bpm" => ItemKey::Bpm,
        "InitialKey" => ItemKey::InitialKey,
        n if n.starts_with("Unknown(\"") && n.ends_with("\")") => ItemKey::Unknown(n[9..n.len() - 2].to_string()),
        _ => return None,
    })
}
