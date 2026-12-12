//! Small shared widgets.
use crate::theme;
use eframe::egui::{self, RichText};

/// A pill-shaped toggle used for tabs / mode choices. Returns true when clicked.
pub fn pill(ui: &mut egui::Ui, selected: bool, text: &str) -> bool {
    let (fill, col) = if selected { (theme::GREEN, egui::Color32::WHITE) } else { (egui::Color32::from_rgb(0x2b, 0x30, 0x48), theme::TEXT) };
    ui.add(egui::Button::new(RichText::new(text).color(col).strong()).fill(fill).rounding(16.0).stroke(egui::Stroke::new(1.0, if selected { theme::GREEN } else { theme::BORDER }))).clicked()
}

/// Progress bar with a text label.
pub fn progress(ui: &mut egui::Ui, done: usize, total: usize, label: &str) {
    let f = if total == 0 { 0.0 } else { done as f32 / total as f32 };
    ui.add(egui::ProgressBar::new(f).text(format!("{label}  {done}/{total}")).desired_width(ui.available_width().min(520.0)));
}

/// Card container.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::none()
        .fill(theme::CARD)
        .rounding(12.0)
        .stroke(egui::Stroke::new(1.0, theme::BORDER))
        .inner_margin(egui::Margin::same(16.0))
        .show(ui, add)
        .inner
}

/// Big coloured tab button: coloured icon + title. Returns true when clicked.
pub fn tab_button(ui: &mut egui::Ui, selected: bool, icon: &str, title: &str, color: egui::Color32) -> bool {
    use egui::text::{LayoutJob, TextFormat};
    use egui::{FontFamily, FontId};
    let mut job = LayoutJob::default();
    let (icon_col, text_col) = if selected { (egui::Color32::WHITE, egui::Color32::WHITE) } else { (color, theme::TEXT) };
    job.append(&format!("{icon}  "), 0.0, TextFormat { font_id: FontId::new(19.0, FontFamily::Proportional), color: icon_col, ..Default::default() });
    job.append(title, 0.0, TextFormat { font_id: FontId::new(16.0, FontFamily::Proportional), color: text_col, ..Default::default() });
    let fill = if selected { color } else { egui::Color32::from_rgb(0x24, 0x29, 0x3e) };
    let stroke = if selected { egui::Stroke::new(1.5, egui::Color32::WHITE.gamma_multiply(0.6)) } else { egui::Stroke::new(1.0, color.gamma_multiply(0.55)) };
    ui.add(egui::Button::new(job).fill(fill).stroke(stroke).rounding(10.0).min_size(egui::vec2(0.0, 36.0))).clicked()
}

/// Section title inside a card: coloured icon + bold text.
pub fn section(ui: &mut egui::Ui, icon: &str, text: &str, color: egui::Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).size(20.0).color(color));
        ui.label(RichText::new(text).size(17.0).strong().color(theme::TEXT));
    });
}
