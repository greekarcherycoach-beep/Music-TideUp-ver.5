#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod analysis;
mod app;
mod audio;
mod config;
mod convert;
mod covers;
mod dupes;
mod genres;
mod journal;
mod model;
mod rename;
mod tags;
mod textfix;
mod theme;
mod ui;
mod util;

use eframe::egui;

fn setup_fonts(ctx: &egui::Context) {
    // egui's built-in font already covers Latin + Greek + Cyrillic. Add Windows system fonts as
    // fall-backs so that CJK / symbols in track names are displayed too.
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        ("segoeui", r"C:\Windows\Fonts\segoeui.ttf"),
        ("seguisym", r"C:\Windows\Fonts\seguisym.ttf"),
        ("msyh", r"C:\Windows\Fonts\msyh.ttc"),
        ("yugoth", r"C:\Windows\Fonts\YuGothM.ttc"),
        ("malgun", r"C:\Windows\Fonts\malgun.ttf"),
        ("dejavu", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.to_string(), egui::FontData::from_owned(bytes));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push(name.to_string());
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn main() -> eframe::Result<()> {
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Music Library Tide Up")
            .with_inner_size([1360.0, 840.0])
            .with_min_inner_size([1000.0, 620.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Music Library Tide Up",
        opts,
        Box::new(|cc| {
            setup_fonts(&cc.egui_ctx);
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc)))
        }),
    )
}
