//! What the user reads when the window cannot open.

use std::fmt::Display;

/// Text for the error dialog and `stderr` when the 3D preview cannot start
/// (most often: no graphics adapter that wgpu can use).
pub fn error_text(e: &dyn Display) -> String {
    format!(
        "cantera could not start its 3D preview:\n{e}\n\n\
         Check that your graphics driver is installed and up to date. \
         You can still use the cantera command-line tool."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_text_names_the_cause_and_the_fallback() {
        let text = error_text(&"no suitable graphics adapter");
        assert!(text.contains("no suitable graphics adapter"));
        assert!(text.contains("graphics driver"));
        assert!(text.contains("command-line tool"));
    }
}
