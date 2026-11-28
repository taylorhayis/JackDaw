mod app;
mod engine;
mod library;
mod midi_in;
mod song;
mod synth;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1220.0, 820.0])
            .with_min_inner_size([980.0, 680.0])
            .with_title("JackDaw"),
        ..Default::default()
    };
    eframe::run_native(
        "app.jackdaw.JackDaw",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(app::Studio::new()))
        }),
    )
}

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(16.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(22.0));

        let ink = app::INK;
        let paper = app::PAPER;
        let button = egui::Color32::from_rgb(255, 252, 246);
        let button_hover = egui::Color32::from_rgb(236, 228, 214);
        let line = egui::Color32::from_rgb(196, 186, 170);

        style.visuals.panel_fill = paper;
        style.visuals.window_fill = paper;
        style.visuals.extreme_bg_color = app::PAPER_DARK;
        style.visuals.faint_bg_color = app::PAPER_DARK;
        style.visuals.override_text_color = None;
        style.visuals.selection.bg_fill = app::ACCENT;
        style.visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::WHITE);

        // Buttons use weak_bg_fill. The dark theme left that near-black, and dark
        // text on top of it turned every ordinary button into a black rectangle.
        let widgets = &mut style.visuals.widgets;
        widgets.noninteractive.weak_bg_fill = paper;
        widgets.noninteractive.bg_fill = paper;
        widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, ink);
        widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, line);

        widgets.inactive.weak_bg_fill = button;
        widgets.inactive.bg_fill = button;
        widgets.inactive.fg_stroke = egui::Stroke::new(1.0, ink);
        widgets.inactive.bg_stroke = egui::Stroke::new(1.0, line);

        widgets.hovered.weak_bg_fill = button_hover;
        widgets.hovered.bg_fill = button_hover;
        widgets.hovered.fg_stroke = egui::Stroke::new(1.0, ink);
        widgets.hovered.bg_stroke = egui::Stroke::new(1.0, app::ACCENT);

        widgets.active.weak_bg_fill = app::ACCENT;
        widgets.active.bg_fill = app::ACCENT;
        widgets.active.fg_stroke = egui::Stroke::new(1.5, egui::Color32::WHITE);
        widgets.active.bg_stroke = egui::Stroke::new(1.0, app::ACCENT);

        widgets.open.weak_bg_fill = button;
        widgets.open.bg_fill = egui::Color32::WHITE;
        widgets.open.fg_stroke = egui::Stroke::new(1.0, ink);
        widgets.open.bg_stroke = egui::Stroke::new(1.0, line);
    });
}
