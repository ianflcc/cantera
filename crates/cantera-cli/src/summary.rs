use cantera_core::ConvertSummary;
use std::path::Path;

const STACK: u64 = 64;
const MAX_MATERIAL_LINES: usize = 10;

/// `12840` -> `"12840 (200 stacks + 40)"`; counts under one stack stay plain.
pub fn format_count(n: u64) -> String {
    if n < STACK {
        return n.to_string();
    }
    let (stacks, rest) = (n / STACK, n % STACK);
    let unit = if stacks == 1 { "stack" } else { "stacks" };
    if rest == 0 {
        format!("{n} ({stacks} {unit})")
    } else {
        format!("{n} ({stacks} {unit} + {rest})")
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_count_unit() {
        assert_eq!(format_count(12840), "12840 (200 stacks + 40)");
        assert_eq!(format_count(10), "10");
    }

    #[test]
    fn format_count_edges() {
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(63), "63");
        assert_eq!(format_count(64), "64 (1 stack)");
        assert_eq!(format_count(65), "65 (1 stack + 1)");
        assert_eq!(format_count(128), "128 (2 stacks)");
    }
}
