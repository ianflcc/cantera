//! Desktop front end for cantera: preview, edit and export a model's blocks.

use cantera_gui::app::CanteraApp;
use eframe::egui;
use std::process::ExitCode;

fn main() -> ExitCode {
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
    let result = eframe::run_native(
        "cantera",
        options,
        Box::new(|cc| Ok(Box::new(CanteraApp::new(cc)))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Most often: no graphics adapter that wgpu can use.
            let text = format!(
                "cantera could not start its 3D preview:\n{e}\n\n\
                 You can still use the cantera command-line tool."
            );
            eprintln!("{text}");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("cantera")
                .set_description(text)
                .show();
            ExitCode::FAILURE
        }
    }
}
