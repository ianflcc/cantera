//! Everything behind the cantera desktop app; `main.rs` only starts it.
//! Modules other than `app` and `view::render` hold no egui/wgpu code.

pub mod jobs;
#[cfg(test)]
mod test_support;
pub mod view;
