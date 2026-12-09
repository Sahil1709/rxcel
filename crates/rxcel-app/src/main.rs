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

struct RxcelApp {
    app: app::App,
    /// (pixels per point, GPU texture limit) the window's maximum size was last set for.
    size_cap: Option<(f32, u32)>,
}

impl eframe::App for RxcelApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.cap_window_size(ui.ctx(), frame);
        self.app.frame(ui);
    }
}

impl RxcelApp {
    /// The GPU can't draw a window larger than its maximum texture size, and egui panics if asked to.
    /// Tell the OS the window may not grow past that when the user resizes or maximises it. The cap is
    /// in points, so it's recomputed when the window moves to a monitor with a different scale.
    fn cap_window_size(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else { return };
        let limit = rs.device.limits().max_texture_dimension_2d;
        let ppp = ctx.pixels_per_point();
        if self.size_cap == Some((ppp, limit)) {
            return;
        }
        self.size_cap = Some((ppp, limit));
        let max_points = (limit as f32 / ppp).floor();
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::vec2(max_points, max_points)));
    }
}

/// egui asks the GPU for 8192×8192 surfaces at most; ask for everything the adapter supports
/// (usually 16384 or more) so a maximised window on a very large display still fits.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu;
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.device_descriptor = std::sync::Arc::new(|adapter: &wgpu::Adapter| {
        let base = if adapter.get_info().backend == wgpu::Backend::Gl {
            wgpu::Limits::downlevel_webgl2_defaults()
        } else {
            wgpu::Limits::default()
        };
        let max_side = adapter.limits().max_texture_dimension_2d;
        wgpu::DeviceDescriptor {
            label: Some("rxcel wgpu device"),
            required_limits: wgpu::Limits { max_texture_dimension_2d: max_side, ..base },
            ..Default::default()
        }
    });
    WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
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
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    eframe::run_native("rxcel", options, Box::new(move |cc| Ok(Box::new(RxcelApp { app: app::App::new(cc, open), size_cap: None }))))
}
