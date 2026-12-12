//! Application shell: header, folder list, library scan, tab switching, bottom bar, settings.
use crate::config::Settings;
use crate::journal;
use crate::model::{Library, Track};
use crate::tags;
use crate::theme;
use crate::ui::analysis_tab::AnalysisTab;
use crate::ui::convert_tab::ConvertTab;
use crate::ui::covers_tab::CoversTab;
use crate::ui::dupes_tab::DupesTab;
use crate::ui::genres_tab::GenresTab;
use crate::ui::rename_tab::RenameTab;
use crate::ui::widgets;
use crate::ui::{AppAction, TabCtx};
use crate::util;
use eframe::egui::{self, RichText};
use rayon::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use walkdir::WalkDir;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Rename,
    Dupes,
    Covers,
    Analysis,
    Convert,
    Genres,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Rename, Tab::Dupes, Tab::Covers, Tab::Analysis, Tab::Convert, Tab::Genres];
    fn title(self) -> &'static str {
        match self {
            Tab::Rename => "✏ Διόρθωση ονομάτων",
            Tab::Dupes => "♻ Διπλότυπα",
            Tab::Covers => "🖼 Εξώφυλλα",
            Tab::Analysis => "🎚 Ανάλυση (Genre · Key · BPM)",
            Tab::Convert => "⇄ Μετατροπή σε MP3 320",
            Tab::Genres => "🏷 Genres",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Tab::Rename => "✏",
            Tab::Dupes => "♻",
            Tab::Covers => "🖼",
            Tab::Analysis => "🎚",
            Tab::Convert => "⇄",
            Tab::Genres => "🏷",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Tab::Rename => "Διόρθωση ονομάτων",
            Tab::Dupes => "Διπλότυπα",
            Tab::Covers => "Εξώφυλλα",
            Tab::Analysis => "Ανάλυση",
            Tab::Convert => "MP3 320",
            Tab::Genres => "Genres",
        }
    }
    fn color(self) -> egui::Color32 {
        match self {
            Tab::Rename => theme::ACCENT,
            Tab::Dupes => theme::CYAN,
            Tab::Covers => theme::ORANGE,
            Tab::Analysis => theme::BLUE,
            Tab::Convert => theme::GREEN,
            Tab::Genres => theme::PINK,
        }
    }
    fn blurb(self) -> &'static str {
        match self {
            Tab::Rename => "Σωστά ονόματα αρχείων: κεφαλαία, κενά, αφαίρεση αρίθμησης, καθαρισμός σκουπιδιών. Τίποτα δεν αλλάζει πριν εγκρίνεις.",
            Tab::Dupes => "Αρχεία με ακριβώς το ίδιο περιεχόμενο ή τον ίδιο ήχο. Κράτα ένα από κάθε ομάδα· τα υπόλοιπα πηγαίνουν σε καραντίνα/κάδο.",
            Tab::Covers => "Προσθήκη εξωφύλλου από φάκελο ή internet (Deezer, iTunes, MusicBrainz, Discogs, Last.fm). Ό,τι δεν βρεθεί το επιλέγεις εσύ.",
            Tab::Analysis => "Genre (MAEST), τονικότητα (OpenKeyScan), BPM (DeepRhythm) και μετρήσεις ήχου → γράφονται στα tags.",
            Tab::Convert => "Μετατροπή FLAC / WAV / M4A / OGG… σε MP3 CBR 320 kbps (LAME), με μεταφορά tags και εξωφύλλου.",
            Tab::Genres => "Ένωση, μετονομασία και διαγραφή genres· αυτόματη εύρεση παρόμοιων και διόρθωση ονομάτων.",
        }
    }
}

enum ScanMsg {
    Done(Vec<Track>),
}

struct ScanJob {
    rx: Receiver<ScanMsg>,
    done: Arc<AtomicUsize>,
    total: Arc<AtomicUsize>,
    stage: Arc<std::sync::Mutex<String>>,
}

pub struct App {
    settings: Settings,
    lib: Library,
    tab: Tab,
    rename: RenameTab,
    dupes: DupesTab,
    covers: CoversTab,
    analysis: AnalysisTab,
    convert: ConvertTab,
    genres: GenresTab,
    scan: Option<ScanJob>,
    toasts: Vec<(String, Instant)>,
    show_settings: bool,
    show_journal: bool,
    last_save: Instant,
    first_frame: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = Settings::load();
        let _ = &cc.egui_ctx;
        let mut app = App {
            settings,
            lib: Library::default(),
            tab: Tab::Rename,
            rename: Default::default(),
            dupes: Default::default(),
            covers: Default::default(),
            analysis: Default::default(),
            convert: Default::default(),
            genres: Default::default(),
            scan: None,
            toasts: vec![],
            show_settings: false,
            show_journal: false,
            last_save: Instant::now(),
            first_frame: true,
        };
        if !app.settings.folders.is_empty() {
            app.start_scan(&cc.egui_ctx);
        }
        app
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toasts.push((s.into(), Instant::now()));
    }

    fn start_scan(&mut self, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
        }
        let roots: Vec<PathBuf> = self.settings.folders.iter().filter(|p| p.is_dir()).cloned().collect();
        let recursive = self.settings.recursive;
        let threads = self.settings.threads.max(1);
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let total = Arc::new(AtomicUsize::new(0));
        let stage = Arc::new(std::sync::Mutex::new("Αναζήτηση αρχείων…".to_string()));
        let (d2, t2, s2, ctx2) = (done.clone(), total.clone(), stage.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut paths: Vec<PathBuf> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for r in &roots {
                let mut w = WalkDir::new(r).follow_links(false);
                if !recursive {
                    w = w.max_depth(1);
                }
                for e in w.into_iter().filter_map(|e| e.ok()) {
                    if !e.file_type().is_file() {
                        continue;
                    }
                    let p = e.path();
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    if name.starts_with('.') && name.ends_with(".tideup-tmp") || name.ends_with(".~part.mp3") || name.ends_with(".tideup-part") {
                        continue;
                    }
                    if util::is_audio(p) && seen.insert(p.to_path_buf()) {
                        paths.push(p.to_path_buf());
                        if paths.len() % 200 == 0 {
                            t2.store(paths.len(), Ordering::Relaxed);
                            ctx2.request_repaint();
                        }
                    }
                }
            }
            t2.store(paths.len(), Ordering::Relaxed);
            *s2.lock().unwrap() = "Ανάγνωση tags…".into();
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let tracks: Vec<Track> = pool.install(|| {
                paths
                    .par_iter()
                    .map(|p| {
                        let t = tags::read_track(p);
                        let n = d2.fetch_add(1, Ordering::Relaxed) + 1;
                        if n % 50 == 0 {
                            ctx2.request_repaint();
                        }
                        t
                    })
                    .collect()
            });
            let _ = tx.send(ScanMsg::Done(tracks));
            ctx2.request_repaint();
        });
        self.scan = Some(ScanJob { rx, done, total, stage });
    }

    fn handle_actions(&mut self, actions: Vec<AppAction>, ctx: &egui::Context) {
        for a in actions {
            match a {
                AppAction::Toast(s) => self.toast(s),
                AppAction::RescanAll => self.start_scan(ctx),
                AppAction::Refresh { removed, changed } => {
                    let new: Vec<Track> = changed
                        .par_iter()
                        .filter(|p| p.is_file())
                        .map(|p| tags::read_track(p))
                        .collect();
                    // paths that no longer exist disappear as well
                    let mut rm = removed.clone();
                    rm.extend(changed.iter().filter(|p| !p.is_file()).cloned());
                    self.lib.apply_refresh(&rm, new);
                    self.rename.on_refresh(&removed, &changed);
                    self.dupes.on_refresh(&removed, &changed);
                    self.covers.on_refresh(&removed, &changed);
                    self.analysis.on_refresh(&removed, &changed);
                    self.convert.on_refresh(&removed, &changed);
                    self.genres.on_refresh(&removed, &changed);
                }
            }
        }
    }

    fn header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header").frame(egui::Frame::none().fill(theme::HEADER).inner_margin(egui::Margin::symmetric(16.0, 10.0))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("♪ Music Library Tide Up").size(30.0).strong().color(theme::ACCENT));
                ui.label(RichText::new("Καθαρισμός και οργάνωση μουσικής βιβλιοθήκης για Auto DJ").size(15.0).color(theme::TEXT_SOFT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("⚙ Ρυθμίσεις").clicked() {
                        self.show_settings = true;
                    }
                    ui.checkbox(&mut self.settings.recursive, "Και υποφάκελοι");
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add(theme::primary_btn("➕ Προσθήκη φακέλων")).clicked() {
                    if let Some(dirs) = rfd::FileDialog::new().set_title("Διάλεξε φακέλους με μουσική").pick_folders() {
                        for d in dirs {
                            if !self.settings.folders.contains(&d) {
                                self.settings.folders.push(d);
                            }
                        }
                        self.settings.save();
                        self.start_scan(ctx);
                    }
                }
                let busy = self.scan.is_some();
                if ui.add_enabled(!busy && !self.settings.folders.is_empty(), theme::go_btn("🔍 Σάρωση")).clicked() {
                    self.start_scan(ctx);
                }
                let mut rm = None;
                for (i, f) in self.settings.folders.iter().enumerate() {
                    ui.add(egui::Label::new(RichText::new(format!("📁 {}", f.display())).color(theme::TEXT_SOFT).background_color(theme::CARD)));
                    if ui.small_button("✕").on_hover_text("Αφαίρεση φακέλου από τη λίστα").clicked() {
                        rm = Some(i);
                    }
                }
                if let Some(i) = rm {
                    self.settings.folders.remove(i);
                    self.settings.save();
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for t in Tab::ALL {
                    if widgets::tab_button(ui, self.tab == t, t.icon(), t.name(), t.color()) {
                        self.tab = t;
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{}  {}", self.tab.icon(), self.tab.blurb())).size(15.0).color(self.tab.color()));
        });
    }

    fn bottom(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("bottom").frame(egui::Frame::none().fill(theme::HEADER).inner_margin(egui::Margin::symmetric(16.0, 8.0))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(job) = &self.scan {
                    let st = job.stage.lock().unwrap().clone();
                    ui.spinner();
                    ui.label(format!("{} {} / {}", st, job.done.load(Ordering::Relaxed), job.total.load(Ordering::Relaxed)));
                } else {
                    let total: u64 = self.lib.tracks.iter().map(|t| t.size).sum();
                    ui.label(format!("🎵 {} αρχεία · {}", self.lib.len(), util::human_size(total)));
                    let bad = self.lib.tracks.iter().filter(|t| t.error.is_some()).count();
                    if bad > 0 {
                        ui.label(RichText::new(format!("⚠ {} με προβλήματα ανάγνωσης", bad)).color(theme::WARN));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let undo = journal::last_undoable();
                    let label = match &undo {
                        Some((n, c)) => format!("↶ Αναίρεση: {} ({})", n, c),
                        None => "↶ Αναίρεση".into(),
                    };
                    if ui.add_enabled(undo.is_some(), egui::Button::new(label)).clicked() {
                        if let Some(rep) = journal::undo_last() {
                            let mut msg = format!("Αναίρεση «{}»: {} ενέργειες", rep.name, rep.done);
                            if !rep.errors.is_empty() {
                                msg += &format!(" · {} σφάλματα ({})", rep.errors.len(), rep.errors[0]);
                            }
                            self.toast(msg);
                            self.handle_actions(vec![AppAction::Refresh { removed: rep.gone, changed: rep.touched }], ctx);
                        }
                    }
                    if ui.button("📜 Καταγραφή").clicked() {
                        self.show_journal = !self.show_journal;
                    }
                });
            });
            if let Some((msg, _)) = self.toasts.last() {
                ui.label(RichText::new(msg).color(theme::OK));
            }
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("Ρυθμίσεις").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            egui::Grid::new("settings_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Νήματα επεξεργασίας");
                ui.add(egui::Slider::new(&mut self.settings.threads, 1..=16));
                ui.end_row();
                ui.label("Discogs token");
                ui.add(egui::TextEdit::singleline(&mut self.settings.discogs_token).password(true).desired_width(360.0));
                ui.end_row();
                ui.label("Last.fm API key (προαιρετικό)");
                ui.add(egui::TextEdit::singleline(&mut self.settings.lastfm_key).desired_width(360.0));
                ui.end_row();
                ui.label("Φάκελος καραντίνας");
                ui.horizontal(|ui| {
                    ui.label(self.settings.quarantine_root().display().to_string());
                    if ui.button("Αλλαγή…").clicked() {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.settings.quarantine_dir = Some(d);
                        }
                    }
                });
                ui.end_row();
                ui.label("Αντίγραφο .bak πριν από κάθε εγγραφή tags");
                ui.checkbox(&mut self.settings.keep_bak, "");
                ui.end_row();
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Τα αρχεία tags γράφονται πάντα πρώτα σε προσωρινό αντίγραφο, επαληθεύονται και μετά αντικαθιστούν το πρωτότυπο.").color(theme::MUTED));
            ui.label(RichText::new(format!("Ρυθμίσεις: {}", util::app_dir().display())).color(theme::DIM));
        });
        if !open && self.show_settings {
            self.settings.save();
        }
        self.show_settings = open;
    }

    fn journal_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_journal;
        egui::Window::new("Καταγραφή ενεργειών").open(&mut open).default_size([640.0, 420.0]).show(ctx, |ui| {
            let all = journal::load();
            if all.is_empty() {
                ui.label("Δεν έχει γίνει καμία ενέργεια ακόμα.");
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                for b in all.iter().rev() {
                    ui.label(RichText::new(format!("{} · {} · {} ενέργειες", b.time, b.name, b.ops.len())).strong());
                }
            });
        });
        self.show_journal = open;
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_frame {
            self.first_frame = false;
            self.analysis.startup(ctx, &self.settings);
        }
        // finished scan?
        let mut finished = None;
        if let Some(job) = &self.scan {
            if let Ok(ScanMsg::Done(tracks)) = job.rx.try_recv() {
                finished = Some(tracks);
            }
        }
        if let Some(tracks) = finished {
            self.scan = None;
            let roots = self.settings.folders.clone();
            self.lib = Library::new(roots, tracks);
            let n = self.lib.len();
            self.toast(format!("Βρέθηκαν {} αρχεία μουσικής", n));
            self.rename.on_refresh(&[], &[]);
            self.dupes.on_refresh(&[], &[]);
            self.covers.on_refresh(&[], &[]);
            self.analysis.on_refresh(&[], &[]);
            self.convert.on_refresh(&[], &[]);
            self.genres.on_refresh(&[], &[]);
        }
        self.toasts.retain(|(_, t)| t.elapsed() < Duration::from_secs(12));

        self.header(ctx);
        self.bottom(ctx);

        let mut actions: Vec<AppAction> = Vec::new();
        egui::CentralPanel::default().frame(egui::Frame::none().fill(theme::BG).inner_margin(egui::Margin::same(14.0))).show(ctx, |ui| {
            if self.lib.is_empty() && self.scan.is_none() {
                self.welcome(ui);
                return;
            }
            let mut cx = TabCtx { lib: &self.lib, settings: &mut self.settings, egui: ctx, actions: &mut actions };
            match self.tab {
                Tab::Rename => self.rename.ui(ui, &mut cx),
                Tab::Dupes => self.dupes.ui(ui, &mut cx),
                Tab::Covers => self.covers.ui(ui, &mut cx),
                Tab::Analysis => self.analysis.ui(ui, &mut cx),
                Tab::Convert => self.convert.ui(ui, &mut cx),
                Tab::Genres => self.genres.ui(ui, &mut cx),
            }
        });
        self.analysis.overlay(ctx);
        self.settings_window(ctx);
        self.journal_window(ctx);
        self.handle_actions(actions, ctx);

        if self.last_save.elapsed() > Duration::from_secs(20) {
            self.settings.save();
            self.last_save = Instant::now();
        }
        if self.scan.is_some() || !self.toasts.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.save();
    }
}

impl App {
    fn welcome(&mut self, ui: &mut egui::Ui) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("♪ Καλώς ήρθατε").size(36.0).strong().color(theme::ACCENT));
            ui.label(RichText::new("Καθαρίστε και ομογενοποιήστε τη μουσική σας σε 3 βήματα:").size(17.0).color(theme::TEXT_SOFT));
            ui.add_space(12.0);
            for (t, d) in [
                ("+  1. Προσθέστε φακέλους", "Επιλέξτε έναν ή περισσότερους φακέλους με μουσική (σαρώνονται και οι υποφάκελοι)."),
                ("🔍  2. Σάρωση", "Διαβάζονται τα tags όλων των αρχείων (MP3, FLAC, M4A, OGG, OPUS, WAV…)."),
                ("▶  3. Διάλεξε εργασία", "Μετονομασία, διπλότυπα, εξώφυλλα, ανάλυση, μετατροπή, genres. Τίποτα δεν αλλάζει πριν εγκρίνεις· όλα αναιρούνται."),
            ] {
                ui.allocate_ui(egui::vec2(640.0, 90.0), |ui| {
                    widgets::card(ui, |ui| {
                        ui.set_width(608.0);
                        ui.label(RichText::new(t).size(19.0).strong().color(theme::TEXT));
                        ui.label(RichText::new(d).size(15.0).color(theme::TEXT_SOFT));
                    });
                });
            }
        });
    }
}
