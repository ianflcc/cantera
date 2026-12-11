//! Desktop front end for cantera: preview, edit and export a model's blocks.

use cantera_gui::app::CanteraApp;
use eframe::egui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        viewport: egui::ViewportBuilder::default()
            .with_title("cantera")
            .with_inner_size([1280.0, 800.0])
            .with_maximized(true)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "cantera",
        options,
        Box::new(|cc| Ok(Box::new(CanteraApp::new(cc)))),
    )
}
