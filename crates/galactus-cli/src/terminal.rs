use std::io::{self, IsTerminal, Write};
use std::path::Path;

use console::{Color, Style, Term};
use galactus_core::{
    BloomStats, ExactStats, IngestStats, LinesStats, MinhashStats, QualityStats, UrlStats,
};
use indicatif::{ProgressBar, ProgressStyle};

struct Metric {
    label: &'static str,
    value: String,
    color: Color,
}

impl Metric {
    fn new(label: &'static str, value: String) -> Self {
        Self {
            label,
            value,
            color: Color::Cyan,
        }
    }

    fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
}

pub(crate) fn progress(label: &'static str) -> ProgressBar {
    let template = if stderr_color() {
        "{msg:.cyan.bold}  {wide_bar:.cyan/blue}  {pos}/{len}"
    } else {
        "{msg}  {wide_bar}  {pos}/{len}"
    };
    let style = ProgressStyle::with_template(template)
        .expect("valid progress template")
        .progress_chars("━╸─");
    ProgressBar::new(0).with_style(style).with_message(label)
}

pub(crate) fn ingest(path: &Path, stats: &IngestStats) -> io::Result<()> {
    summary(
        "Ingest",
        &[
            Metric::new("Read", count(stats.rows_written)),
            Metric::new("Content", size(stats.text_bytes)),
            Metric::new("Parquet", size(stats.output_bytes)),
            Metric::new("Setup", format!("{:.2} s", stats.checksum_seconds)),
            Metric::new("Elapsed", format!("{:.2} s", stats.ingest_seconds)),
            Metric::new("Throughput", rate(stats.rows_written, stats.ingest_seconds)),
        ],
        path,
        "documents.parquet",
    )
}

pub(crate) fn exact(path: &Path, stats: &ExactStats) -> io::Result<()> {
    let rows = stats.rows;
    let drop_rate = 100.0 * rows.rows_dropped as f64 / rows.rows_read.max(1) as f64;
    summary(
        "Exact dedup",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new(
                "Dropped",
                format!("{} ({drop_rate:.4}%)", count(rows.rows_dropped)),
            )
            .color(Color::Yellow),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
    )
}

pub(crate) fn quality(path: &Path, stats: &QualityStats) -> io::Result<()> {
    let rows = stats.rows;
    summary(
        "Quality filter",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet  stats.json",
    )?;
    let mut out = io::stdout().lock();
    writeln!(
        out,
        "\n{:<31} {:>12} {:>12} {:>12}",
        "Rule", "Input", "Dropped", "Remaining"
    )?;
    for rule in &stats.funnel {
        writeln!(
            out,
            "{:<31} {:>12} {:>12} {:>12}",
            rule.rule_id,
            count(rule.input),
            count(rule.dropped),
            count(rule.remaining)
        )?;
    }
    Ok(())
}

pub(crate) fn bloom(path: &Path, stats: &BloomStats) -> io::Result<()> {
    let rows = stats.rows;
    let mut metrics = vec![
        Metric::new("Read", count(rows.rows_read)),
        Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
        Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
    ];
    metrics.extend([
        Metric::new("Filter", size(stats.filter_bytes as u64)),
        Metric::new("Bits/key", format!("{:.1}", stats.bits_per_key)),
        Metric::new("Est. FP", percent(stats.estimated_false_positive_rate)),
    ]);
    if let Some(audit) = stats.audit {
        metrics.push(Metric::new(
            "Measured FP",
            format!(
                "{} ({})",
                percent(audit.measured_false_positive_rate),
                count(audit.false_positives)
            ),
        ));
    }
    metrics.extend([
        Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
        Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
    ]);
    summary(
        "Bloom dedup",
        &metrics,
        path,
        "documents.parquet  decisions.parquet",
    )
}

pub(crate) fn url(path: &Path, stats: &UrlStats) -> io::Result<()> {
    let rows = stats.rows;
    summary(
        "URL dedup",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
            Metric::new("URLs", count(stats.distinct_urls)),
            Metric::new("No URL", count(stats.rows_without_url)),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
    )
}

pub(crate) fn lines(path: &Path, stats: &LinesStats) -> io::Result<()> {
    let rows = stats.rows;
    summary(
        "Line dedup",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
            Metric::new("Edited", count(rows.rows_edited)).color(Color::Yellow),
            Metric::new("Lines", count(rows.lines_read)),
            Metric::new("Lines removed", count(rows.lines_removed)).color(Color::Yellow),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
    )
}

pub(crate) fn minhash(path: &Path, stats: &MinhashStats) -> io::Result<()> {
    let rows = stats.rows;
    let mut metrics = vec![
        Metric::new("Read", count(rows.rows_total)),
        Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
        Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
        Metric::new("Clusters", count(stats.clusters)),
        Metric::new("Candidates", count(stats.candidate_documents)),
        Metric::new("Pairs compared", count(stats.pairs_compared)),
        Metric::new("No shingles", count(stats.documents_without_shingles)),
        Metric::new("Largest bucket", count(stats.largest_bucket)),
    ];
    if stats.spill_runs > 0 {
        metrics.push(Metric::new(
            "Spilled",
            format!(
                "{} in {} runs",
                size(stats.spill_bytes),
                count(stats.spill_runs)
            ),
        ));
    }
    metrics.extend([
        Metric::new(
            "Elapsed",
            format!(
                "{:.2} s (signatures {:.2}, verify {:.2})",
                stats.elapsed_seconds, stats.signature_seconds, stats.verify_seconds
            ),
        ),
        Metric::new("Throughput", rate(rows.rows_total, stats.elapsed_seconds)),
    ]);
    summary(
        "MinHash dedup",
        &metrics,
        path,
        "documents.parquet  decisions.parquet",
    )
}

/// Move a progress bar to `done` of `total`.
pub(crate) fn advance(bar: &ProgressBar, total: u64, done: u64) {
    if bar.length() != Some(total) {
        bar.set_length(total);
    }
    bar.set_position(done);
}

pub(crate) fn error(error: &anyhow::Error) {
    let label = Style::new()
        .red()
        .bold()
        .apply_to("error:")
        .force_styling(stderr_color());
    eprintln!("{label} {}", escape_controls(&format!("{error:#}")));
}

fn summary(title: &str, metrics: &[Metric], path: &Path, files: &str) -> io::Result<()> {
    let terminal = io::stdout().is_terminal();
    let width = terminal.then(|| usize::from(Term::stdout().size().1));
    render(
        &mut io::stdout().lock(),
        title,
        metrics,
        path,
        files,
        width,
        terminal && !no_color() && console::colors_enabled(),
    )
}

fn stderr_color() -> bool {
    io::stderr().is_terminal() && !no_color() && console::colors_enabled_stderr()
}

fn no_color() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

fn render(
    out: &mut impl Write,
    title: &str,
    metrics: &[Metric],
    path: &Path,
    files: &str,
    terminal_width: Option<usize>,
    color: bool,
) -> io::Result<()> {
    let heading = Style::new().cyan().bold();
    let border = Style::new().blue().dim();
    writeln!(out, "{}", heading.apply_to(title).force_styling(color))?;

    // Metric labels and formatted numbers are ASCII. Paths stay outside the
    // grid, so their display width cannot change the alignment of the columns.
    let widths: Vec<_> = metrics
        .iter()
        .map(|m| m.label.len().max(m.value.len()))
        .collect();
    let needed_width = 1 + widths.iter().map(|width| width + 3).sum::<usize>();
    if terminal_width.is_some_and(|width| width >= needed_width) {
        let segments: Vec<_> = widths.iter().map(|width| "─".repeat(width + 2)).collect();
        let separator = border.apply_to("│").force_styling(color);
        let top = format!("╭{}╮", segments.join("┬"));
        let middle = format!("├{}┤", segments.join("┼"));
        let bottom = format!("╰{}╯", segments.join("┴"));
        writeln!(out, "{}", border.apply_to(top).force_styling(color))?;
        write!(out, "{separator}")?;
        for (metric, &width) in metrics.iter().zip(&widths) {
            let label = format!("{:<width$}", metric.label);
            write!(
                out,
                " {} {separator}",
                heading.apply_to(label).force_styling(color)
            )?;
        }
        writeln!(out)?;
        writeln!(out, "{}", border.apply_to(middle).force_styling(color))?;
        write!(out, "{separator}")?;
        for (metric, &width) in metrics.iter().zip(&widths) {
            let value = format!("{:>width$}", metric.value);
            let value = Style::new()
                .fg(metric.color)
                .apply_to(value)
                .force_styling(color);
            write!(out, " {value} {separator}")?;
        }
        writeln!(out)?;
        writeln!(out, "{}", border.apply_to(bottom).force_styling(color))?;
    } else {
        for metric in metrics {
            writeln!(out, "{}: {}", metric.label, metric.value)?;
        }
    }
    let run = heading.apply_to("Run:").force_styling(color);
    let files_label = heading.apply_to("Files:").force_styling(color);
    writeln!(out, "{run} {}", escape_controls(&path.to_string_lossy()))?;
    writeln!(out, "{files_label} {files}")
}

fn count(value: u64) -> String {
    group_digits(&value.to_string())
}

fn group_digits(digits: &str) -> String {
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(char::from(digit));
    }
    grouped
}

fn rate(rows: u64, seconds: f64) -> String {
    let per_second = if seconds > 0.0 {
        rows as f64 / seconds
    } else {
        0.0
    };
    format!("{}/s", group_digits(&format!("{per_second:.0}")))
}

fn size(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn percent(fraction: f64) -> String {
    format!("{:.4}%", 100.0 * fraction)
}

fn escape_controls(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn color_does_not_change_the_table_and_narrow_terminals_get_the_plain_layout() -> io::Result<()>
    {
        let metrics = [
            Metric::new("Read", count(281_664)),
            Metric::new("Kept", count(281_657)),
        ];
        let draw = |width, color| -> io::Result<String> {
            let mut bytes = Vec::new();
            render(
                &mut bytes,
                "Exact dedup",
                &metrics,
                Path::new("runs/example"),
                "documents.parquet",
                width,
                color,
            )?;
            Ok(String::from_utf8(bytes).unwrap())
        };
        let table = draw(Some(80), false)?;
        assert_eq!(
            table,
            "Exact dedup\n╭─────────┬─────────╮\n│ Read    │ Kept    │\n├─────────┼─────────┤\n│ 281,664 │ 281,657 │\n╰─────────┴─────────╯\nRun: runs/example\nFiles: documents.parquet\n"
        );
        let colored = draw(Some(80), true)?;
        assert!(colored.contains('\u{1b}'));
        assert_eq!(console::strip_ansi_codes(&colored), table);
        let plain = draw(None, false)?;
        assert_eq!(draw(Some(20), false)?, plain);
        assert!(plain.contains("Read: 281,664"));
        assert!(!plain.contains('\u{1b}'));
        Ok(())
    }

    proptest! {
        #[test]
        fn grouped_counts_round_trip(value in any::<u64>()) {
            let formatted = count(value);
            let (leading, groups) = formatted.split_once(',').unwrap_or((&formatted, ""));
            prop_assert!((1..=3).contains(&leading.len()));
            prop_assert!(groups.is_empty() || groups.split(',').all(|group| group.len() == 3));
            prop_assert_eq!(formatted.replace(',', "").parse::<u64>(), Ok(value));
        }
    }
}
