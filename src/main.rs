#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod naming;
mod pipeline;

use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([580.0, 600.0])
            .with_min_inner_size([500.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rusty Image Resizer",
        options,
        Box::new(|_cc| Ok(Box::new(app::App::default()))),
    )
}
