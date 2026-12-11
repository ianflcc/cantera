use cantera_core::{Report, Stage, Warning};
use indicatif::{ProgressBar, ProgressStyle};
use std::sync::Mutex;
use std::time::Duration;

fn label(stage: Stage) -> &'static str {
    match stage {
        Stage::Load => "Loading model",
        Stage::Sample => "Sampling surface",
        Stage::Fill => "Filling interior",
        Stage::Match => "Matching colors",
        Stage::Export => "Writing file",
    }
}

/// Spinner per stage on stderr; warnings are printed above it.
pub struct CliReport {
    bar: ProgressBar,
    stage: Mutex<Option<Stage>>,
    filtered: Mutex<Vec<String>>,
}

impl CliReport {
    pub fn new() -> Self {
        let bar = ProgressBar::new_spinner();
        bar.set_style(ProgressStyle::with_template("{spinner} {msg}").expect("valid template"));
        bar.enable_steady_tick(Duration::from_millis(100));
        CliReport {
            bar,
            stage: Mutex::new(None),
            filtered: Mutex::new(Vec::new()),
        }
    }

    /// Clears the spinner and prints the warnings that were batched.
    pub fn finish(&self) {
        self.bar.finish_and_clear();
        let filtered = self.filtered.lock().unwrap();
        if !filtered.is_empty() {
            eprintln!(
                "warning: skipped {} blocks that do not exist in the target Minecraft version",
                filtered.len()
            );
        }
    }
}

impl Report for CliReport {
    fn progress(&self, stage: Stage, done: u64, total: u64) {
        let mut current = self.stage.lock().unwrap();
        if let Some(prev) = *current {
            if prev != stage {
                self.bar.println(format!("✔ {}", label(prev)));
            }
        }
        *current = Some(stage);
        if total > 1 {
            self.bar
                .set_message(format!("{} ({done}/{total})", label(stage)));
        } else {
            self.bar.set_message(label(stage));
        }
    }

    fn warn(&self, w: Warning) {
        // Version filtering can hit hundreds of blocks; summarize at the end.
        if let Warning::BlockFilteredByVersion { id } = w {
            self.filtered.lock().unwrap().push(id);
            return;
        }
        self.bar.suspend(|| eprintln!("warning: {w}"));
    }
}
