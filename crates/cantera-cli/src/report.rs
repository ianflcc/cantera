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

fn describe(w: &Warning) -> String {
    match w {
        Warning::MissingTexture { path } => {
            format!(
                "texture {} not found; using the material color",
                path.display()
            )
        }
        Warning::NoUvs => {
            "the model has a texture but no UV coordinates; ignoring the texture".into()
        }
        Warning::MeshLeaks => {
            "the mesh has holes, so the interior could not be filled; exporting it hollow".into()
        }
        Warning::UnknownPaletteBlock { id } => {
            format!("palette block {id} is not in the color table; ignoring it")
        }
        Warning::ExceedsWorldHeight { height } => {
            format!("the model is {height} blocks tall, above Minecraft's build height of 384")
        }
        Warning::BlockFilteredByVersion { id } => {
            format!("{id} does not exist in the target version; skipping it")
        }
        Warning::InteriorIgnored => "--interior has no effect without --fill solid".into(),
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
        self.bar.suspend(|| eprintln!("warning: {}", describe(&w)));
    }
}
