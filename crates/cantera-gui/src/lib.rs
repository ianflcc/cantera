//! Everything behind the cantera desktop app; `main.rs` only starts it.
//! Modules other than `app` and `view::render` hold no egui/wgpu code.

pub mod app;
pub mod i18n;
pub mod jobs;
pub mod project_file;
pub mod script;
pub mod settings;
pub mod startup;
pub mod state;
#[cfg(test)]
mod test_support;
pub mod tools;
pub mod view;
