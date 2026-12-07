//! rxcel — a fast, lossless, cross-platform spreadsheet.

#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod dialogs;
mod filter_ui;
mod fonts;
mod grid;
mod pivot_ui;
mod ribbon;
mod theme;
mod widgets;

use std::path::PathBuf;

use eframe::egui;

struct RxcelApp(app::App);

impl eframe::App for RxcelApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.frame(ui);
    }
}

fn main() -> eframe::Result {
    let open = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rxcel")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([640.0, 400.0])
            .with_drag_and_drop(true)
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: include_bytes!("../../../assets/icon-256.rgba").to_vec(),
                width: 256,
                height: 256,
            })),
        ..Default::default()
    };
    eframe::run_native("rxcel", options, Box::new(move |cc| Ok(Box::new(RxcelApp(app::App::new(cc, open))))))
}
