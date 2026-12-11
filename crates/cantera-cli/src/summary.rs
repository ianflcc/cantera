use cantera_core::{format_count, ConvertSummary};
use std::path::Path;

const MAX_MATERIAL_LINES: usize = 10;

fn short_id(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

pub fn print(path: &Path, summary: &ConvertSummary) {
    let s = summary.size;
    let noun = if summary.total_blocks == 1 {
        "block"
    } else {
        "blocks"
    };
    println!(
        "✔ {} — {}x{}x{}, {} {noun}",
        path.display(),
        s.x,
        s.y,
        s.z,
        summary.total_blocks
    );
    let shown = &summary.counts[..summary.counts.len().min(MAX_MATERIAL_LINES)];
    let width = shown
        .iter()
        .map(|(id, _)| short_id(id).len())
        .max()
        .unwrap_or(0);
    for (i, (id, n)) in shown.iter().enumerate() {
        let label = if i == 0 { "Materials:" } else { "" };
        println!(
            "  {label:<10} {:<width$} {}",
            short_id(id),
            format_count(*n)
        );
    }
    let hidden = summary.counts.len() - shown.len();
    if hidden > 0 {
        println!("  {:<10} … and {hidden} more", "");
    }
}
