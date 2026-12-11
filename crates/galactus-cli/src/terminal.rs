use std::borrow::Cow;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use console::{Color, Style, Term, measure_text_width};
use galactus_core::{
    BloomStats, DecontaminateStats, ExactStats, IngestStats, LineageStats, LinesStats,
    MinhashStats, PackStats, QualityStats, TokenizeStats, Trace, UrlStats,
};
use indicatif::{ProgressBar, ProgressStyle};

struct Metric {
    label: &'static str,
    value: String,
    color: Color,
}

/// Accent color shared by Clap headings, borders, labels, and progress.
pub(crate) const ACCENT: Color = Color::Green;

/// [`ACCENT`] for Clap's own styling API.
pub(crate) const ACCENT_ANSI: clap::builder::styling::AnsiColor =
    clap::builder::styling::AnsiColor::Green;

impl Metric {
    fn new(label: &'static str, value: String) -> Self {
        Self {
            label,
            value,
            color: ACCENT,
        }
    }

    fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
}

pub(crate) fn progress(label: &'static str) -> ProgressBar {
    let template = if stderr_color() {
        "{msg:.green.bold}  {wide_bar:.green/blue}  {pos}/{len}"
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
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.ingest_seconds)),
            Metric::new("Throughput", rate(stats.rows_written, stats.ingest_seconds)),
        ],
        path,
        "documents.parquet",
        stats.cached.then_some(stats.ingest_seconds),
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
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
    )
}

pub(crate) fn quality(path: &Path, stats: &QualityStats) -> io::Result<()> {
    let rows = stats.rows;
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    render_summary(
        &mut out,
        "Quality filter",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet  stats.json",
        layout,
        stats.cached.then_some(stats.elapsed_seconds),
    )?;
    writeln!(out)?;
    render_funnel(&mut out, layout, &stats.funnel)
}

pub(crate) fn decontaminate(path: &Path, stats: &DecontaminateStats) -> io::Result<()> {
    let rows = stats.rows;
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    render_summary(
        &mut out,
        "Decontaminate",
        &[
            Metric::new("Read", count(rows.rows_read)),
            Metric::new("Kept", count(rows.rows_kept)).color(Color::Green),
            Metric::new("Dropped", count(rows.rows_dropped)).color(Color::Yellow),
            Metric::new("Contaminated", count(rows.rows_contaminated)).color(Color::Yellow),
            Metric::new("Matches", count(rows.matches)),
            Metric::new("N-gram", format!("{} words", stats.ngram)),
            Metric::new("Index", format!("{} n-grams", count(stats.index_ngrams))),
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet  matches.parquet",
        layout,
        stats.cached.then_some(stats.elapsed_seconds),
    )?;
    writeln!(out)?;
    let splits: Vec<_> = stats
        .splits
        .iter()
        .map(|split| {
            [
                Cell::label(split.benchmark.as_str()),
                Cell::plain(split.split.as_str()),
                Cell::number(count(split.records), Color::Cyan),
                Cell::number(count(split.empty_records), Color::Cyan),
                Cell::number(count(split.records_matched), Color::Yellow),
                Cell::number(count(split.documents), Color::Yellow),
            ]
        })
        .collect();
    layout.headed_table(
        &mut out,
        [
            "Benchmark",
            "Split",
            "Records",
            "Too short",
            "Matched",
            "Documents",
        ],
        &splits,
    )?;
    if stats.examples.is_empty() {
        return Ok(());
    }
    writeln!(out)?;
    let examples: Vec<_> = stats
        .examples
        .iter()
        .map(|example| {
            [
                Cell::label(format!(
                    "{}:{}:{}",
                    example.benchmark, example.split, example.record
                )),
                Cell::plain(example.doc_id.as_str()),
                Cell::plain(format!("{}..{}", example.start, example.end)),
                Cell::plain(escape_controls(&example.text)),
            ]
        })
        .collect();
    layout.headed_table(&mut out, ["Record", "Document", "Bytes", "Text"], &examples)
}

pub(crate) fn tokenize(path: &Path, stats: &TokenizeStats) -> io::Result<()> {
    let mut metrics = vec![
        Metric::new("Documents", count(stats.documents)),
        Metric::new("Text", size(stats.text_bytes)),
        Metric::new("Tokens", count(stats.tokens)),
        Metric::new(
            "Longest",
            format!("{} tokens", count(stats.max_document_tokens)),
        ),
        Metric::new("Vocabulary", count(stats.vocab_size)),
        Metric::new("Never emitted", count(stats.unused_tokens)).color(Color::Yellow),
    ];
    if stats.trained {
        metrics.push(Metric::new(
            "Sample",
            format!(
                "{} documents, {}",
                count(stats.sample_documents),
                size(stats.sample_bytes)
            ),
        ));
    }
    metrics.extend([
        Metric::new(
            "Held out",
            format!(
                "{} documents, {}",
                count(stats.held_out_documents),
                size(stats.held_out_bytes)
            ),
        ),
        Metric::new(
            "Tokens/byte",
            format!("{:.4} held out", stats.held_out_tokens_per_byte),
        )
        .color(Color::Cyan),
        Metric::new("Round trip", count(stats.round_trip_failures) + " failed").color(
            if stats.round_trip_failures == 0 {
                Color::Green
            } else {
                Color::Red
            },
        ),
        Metric::new("Tokens file", size(stats.tokens_bytes)),
        Metric::new(
            "Cache",
            if stats.cached { "hit" } else { "miss" }.to_owned(),
        ),
        Metric::new(
            "Elapsed",
            format!(
                "{:.2} s (sample {:.2}, train {:.2}, encode {:.2})",
                stats.elapsed_seconds,
                stats.sample_seconds,
                stats.train_seconds,
                stats.encode_seconds
            ),
        ),
        Metric::new("Throughput", rate(stats.documents, stats.elapsed_seconds)),
    ]);
    summary(
        "Tokenize",
        &metrics,
        path,
        "tokenizer.json  tokens.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
    )
}

pub(crate) fn pack(path: &Path, stats: &PackStats) -> io::Result<()> {
    let metrics = [
        Metric::new("Documents", count(stats.documents)),
        Metric::new("Tokens", count(stats.document_tokens)),
        Metric::new(
            "Sequences",
            format!(
                "{} × {}",
                count(stats.sequences),
                count(u64::from(stats.seq_len))
            ),
        ),
        Metric::new(
            "Padding",
            format!(
                "{} tokens, {}",
                count(stats.padding_tokens),
                percent(stats.padding_fraction)
            ),
        )
        .color(Color::Yellow),
        Metric::new(
            "Over minimum",
            format!(
                "{} sequences above ⌈valid / L⌉ = {}",
                count(stats.extra_sequences),
                count(stats.min_sequences)
            ),
        ),
        Metric::new(
            "Split",
            format!("{} documents", count(stats.split_documents)),
        ),
        Metric::new(
            "Lost context",
            format!(
                "{} tokens, {}",
                count(stats.lost_context_tokens),
                percent(stats.lost_context_tokens as f64 / stats.valid_tokens.max(1) as f64)
            ),
        ),
        Metric::new(
            "Length ρ",
            format!(
                "{:+.4} packed, {:+.4} shuffled",
                stats.length_position_rho_packed, stats.length_position_rho_shuffled
            ),
        )
        .color(Color::Cyan),
        Metric::new(
            "Shuffle",
            format!(
                "{} buckets, {} spilled",
                stats.buckets,
                size(stats.spill_bytes)
            ),
        ),
        Metric::new(
            "Files",
            format!(
                "{} sequences, {} spans",
                size(stats.sequences_bytes),
                size(stats.spans_bytes)
            ),
        ),
        Metric::new(
            "Cache",
            if stats.cached { "hit" } else { "miss" }.to_owned(),
        ),
        Metric::new(
            "Elapsed",
            format!(
                "{:.2} s (pack {:.2}, write {:.2})",
                stats.elapsed_seconds, stats.pack_seconds, stats.write_seconds
            ),
        ),
        Metric::new(
            "Throughput",
            rate(stats.valid_tokens, stats.elapsed_seconds) + " tokens",
        ),
    ];
    summary(
        "Pack",
        &metrics,
        path,
        "tokenizer.json  sequences.parquet  spans.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
    )
}

pub(crate) fn lineage(path: &Path, stats: &LineageStats) -> io::Result<()> {
    let dropped = if stats.dropped.is_empty() {
        "0".to_owned()
    } else {
        stats
            .dropped
            .iter()
            .map(|(stage, n)| format!("{} {stage}", count(*n)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let metrics = [
        Metric::new("Chain", stats.chain.join(" → ")),
        Metric::new("Documents", count(stats.documents)),
        Metric::new("Packed", count(stats.packed)),
        Metric::new("Dropped", dropped).color(Color::Yellow),
        Metric::new(
            "Not exact",
            format!("{} ({} edited)", count(stats.inexact), count(stats.edited)),
        ),
        Metric::new("Sequences", count(stats.sequences)),
        Metric::new("Spans", count(stats.spans)),
        Metric::new("Tokens", count(stats.tokens)),
        Metric::new("Conserved", "every document and token".to_owned()).color(Color::Cyan),
        Metric::new(
            "Verified",
            format!(
                "{} in {:.2} s",
                size(stats.verified_bytes),
                stats.verify_seconds
            ),
        ),
        Metric::new(
            "Files",
            format!(
                "{} lineage, {} spans",
                size(stats.lineage_bytes),
                size(stats.spans_bytes)
            ),
        ),
        Metric::new(
            "Elapsed",
            format!(
                "{:.2} s (verify {:.2}, build {:.2}, write {:.2})",
                stats.elapsed_seconds,
                stats.verify_seconds,
                stats.build_seconds,
                stats.write_seconds
            ),
        ),
    ];
    summary(
        "Lineage",
        &metrics,
        path,
        "lineage.parquet  spans.parquet",
        None,
    )
}

pub(crate) fn trace(trace: &Trace) -> io::Result<()> {
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    if let Some(id) = trace.sequence_id {
        writeln!(out, "{}", layout.label(&format!("Sequence {id}")))?;
    }
    if !trace.spans.is_empty() {
        let rows: Vec<_> = trace
            .spans
            .iter()
            .map(|span| {
                [
                    Cell::number(count(u64::from(span.seq_offset)), Color::Cyan),
                    Cell::number(count(u64::from(span.length)), ACCENT),
                    Cell::plain(escape_controls(&span.doc_id)),
                    Cell::plain(format!(
                        "{}..{}{}",
                        span.byte_start,
                        span.byte_end,
                        if span.eos { " +EOS" } else { "" }
                    )),
                    Cell::plain(escape_controls(&span.preview.replace('\n', " "))),
                ]
            })
            .collect();
        layout.headed_table(
            &mut out,
            ["Offset", "Tokens", "Document", "Bytes", "Text"],
            &rows,
        )?;
    }
    for doc in &trace.documents {
        writeln!(
            out,
            "{}",
            layout.label(&format!("Document {}", escape_controls(&doc.doc_id)))
        )?;
        let decisions = doc
            .decisions
            .iter()
            .map(|d| {
                let mut text = format!("{} {}", d.stage, if d.kept { "kept" } else { "dropped" });
                if let Some(reason) = &d.reason {
                    text.push_str(&format!(" ({reason})"));
                }
                if let Some(rep) = &d.representative_doc_id {
                    text.push_str(&format!(" → {rep}"));
                }
                text
            })
            .collect::<Vec<_>>()
            .join("; ");
        let state = match &doc.end_stage {
            Some(stage) => format!("{} by {stage}", doc.end_state),
            None => doc.end_state.clone(),
        };
        let opt = |v: Option<u64>| v.map_or_else(|| "—".to_owned(), count);
        let mut rows = vec![
            [Cell::label("State"), Cell::plain(state)],
            [
                Cell::label("Decisions"),
                Cell::plain(if decisions.is_empty() {
                    "—".to_owned()
                } else {
                    decisions
                }),
            ],
            [
                Cell::label("URL"),
                Cell::plain(escape_controls(doc.url.as_deref().unwrap_or("—"))),
            ],
            [
                Cell::label("Record"),
                Cell::plain(escape_controls(doc.record_id.as_deref().unwrap_or("—"))),
            ],
            [
                Cell::label("Source"),
                Cell::plain(format!(
                    "{} row {} @ {} + {}",
                    escape_controls(doc.source_path.as_deref().unwrap_or("—")),
                    count(doc.source_row),
                    opt(doc.record_offset),
                    opt(doc.record_length)
                )),
            ],
            [
                Cell::label("Text"),
                Cell::plain(format!(
                    "{} bytes, {}",
                    opt(doc.text_bytes),
                    match doc.text_exact {
                        Some(true) => "the source block byte for byte",
                        Some(false) => "not the source block (edited or lossy UTF-8)",
                        None => "no source block",
                    }
                )),
            ],
            [
                Cell::label("Tokens"),
                Cell::plain(opt(doc.tokens.map(u64::from))),
            ],
            [
                Cell::label("Sequences"),
                Cell::plain(if doc.sequences.is_empty() {
                    "—".to_owned()
                } else {
                    doc.sequences
                        .iter()
                        .map(u64::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                }),
            ],
        ];
        if let Some(source) = &doc.source {
            rows.push([
                Cell::label("Read back"),
                Cell::plain(format!(
                    "{}, {} bytes{}",
                    escape_controls(&source.record_id),
                    count(source.block_bytes),
                    match source.matches_text {
                        Some(true) => ", matches the text",
                        Some(false) => ", DIFFERS from the text",
                        None => "",
                    }
                )),
            ]);
        }
        layout.record(&mut out, &rows)?;
    }
    writeln!(
        out,
        "{} {} Parquet + {} source in {} reads, {:.2} ms",
        layout.label("Read:"),
        size(trace.io.parquet_bytes),
        size(trace.io.source_bytes),
        trace.io.reads,
        trace.io.seconds * 1e3
    )
}

fn render_funnel(
    out: &mut impl Write,
    layout: Layout,
    funnel: &[galactus_core::RuleCounts],
) -> io::Result<()> {
    let rows: Vec<_> = funnel
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            [
                Cell::label(count(index as u64)),
                Cell::plain(rule.rule_id.as_ref()),
                Cell::number(count(rule.input), Color::Cyan),
                Cell::number(count(rule.dropped), Color::Yellow),
                Cell::number(count(rule.remaining), ACCENT),
            ]
        })
        .collect();
    layout.headed_table(out, ["#", "Rule", "Input", "Dropped", "Remaining"], &rows)
}

pub(crate) fn cache_list(entries: &[galactus_core::CacheInfo]) -> io::Result<()> {
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    writeln!(out, "{}", layout.label("Result cache"))?;
    if entries.is_empty() {
        return writeln!(out, "No cached runs.");
    }
    let rows: Vec<_> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            [
                Cell::label(count(index as u64)),
                Cell::plain(&entry.key[..12]),
                Cell::plain(entry.stage.as_str()),
                Cell::number(count(entry.hits), Color::Cyan),
                Cell::plain(entry.last_used_unix.to_string()),
                Cell::number(size(entry.size_bytes), ACCENT),
            ]
        })
        .collect();
    layout.headed_table(
        &mut out,
        ["#", "Key", "Stage", "Hits", "Last used (unix)", "Size"],
        &rows,
    )
}

pub(crate) fn cache_pruned(removed: usize, max_mib: usize) -> io::Result<()> {
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    writeln!(out, "{}", layout.label("Cache prune"))?;
    let rows = [
        [
            Cell::label("Removed"),
            Cell::number(count(removed as u64), Color::Yellow),
        ],
        [
            Cell::label("Budget"),
            Cell::number(format!("{max_mib} MiB"), ACCENT),
        ],
    ];
    layout.record(&mut out, &rows)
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
        Metric::new(
            "Cache",
            if stats.cached { "hit" } else { "miss" }.to_owned(),
        ),
        Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
        Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
    ]);
    summary(
        "Bloom dedup",
        &metrics,
        path,
        "documents.parquet  decisions.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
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
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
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
            Metric::new(
                "Cache",
                if stats.cached { "hit" } else { "miss" }.to_owned(),
            ),
            Metric::new("Elapsed", format!("{:.2} s", stats.elapsed_seconds)),
            Metric::new("Throughput", rate(rows.rows_read, stats.elapsed_seconds)),
        ],
        path,
        "documents.parquet  decisions.parquet",
        stats.cached.then_some(stats.elapsed_seconds),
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
            "Cache",
            if stats.cached { "hit" } else { "miss" }.to_owned(),
        ),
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
        stats.cached.then_some(stats.elapsed_seconds),
    )
}

/// Move a progress bar to `done` of `total`.
pub(crate) fn advance(bar: &ProgressBar, total: u64, done: u64) {
    if bar.length() != Some(total) {
        bar.set_length(total);
    }
    bar.set_position(done);
}

/// Disable the result cache for this process (see `--no-cache` flags).
pub(crate) fn apply_no_cache(no_cache: bool) {
    if no_cache {
        galactus_core::cache::disable();
    }
}

pub(crate) fn update(current: &str, latest: &str, status: &str) -> io::Result<()> {
    let layout = Layout::stdout();
    let mut out = io::stdout().lock();
    writeln!(out, "{}", layout.label("Update"))?;
    let rows = [
        [Cell::label("Current"), Cell::number(current, Color::Cyan)],
        [Cell::label("Latest"), Cell::number(latest, ACCENT)],
        [Cell::label("Status"), Cell::plain(status)],
    ];
    layout.record(&mut out, &rows)
}

pub(crate) fn error(error: &anyhow::Error) {
    let label = Style::new()
        .red()
        .bold()
        .apply_to("error:")
        .force_styling(stderr_color());
    eprintln!("{label} {}", escape_controls(&format!("{error:#}")));
}

fn summary(
    title: &str,
    metrics: &[Metric],
    path: &Path,
    files: &str,
    cached_elapsed: Option<f64>,
) -> io::Result<()> {
    render_summary(
        &mut io::stdout().lock(),
        title,
        metrics,
        path,
        files,
        Layout::stdout(),
        cached_elapsed,
    )
}

fn stderr_color() -> bool {
    io::stderr().is_terminal() && !no_color() && console::colors_enabled_stderr()
}

fn no_color() -> bool {
    std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

fn render_summary(
    out: &mut impl Write,
    title: &str,
    metrics: &[Metric],
    path: &Path,
    files: &str,
    layout: Layout,
    cached_elapsed: Option<f64>,
) -> io::Result<()> {
    writeln!(out, "{}", layout.label(title))?;
    if let Some(elapsed) = cached_elapsed {
        writeln!(
            out,
            "{}",
            layout.label(&format!("Cached ({})", format_elapsed(elapsed)))
        )?;
    }
    let rows: Vec<_> = metrics
        .iter()
        .map(|metric| {
            [
                Cell::label(metric.label),
                Cell::number(metric.value.as_str(), metric.color),
            ]
        })
        .collect();
    layout.record(out, &rows)?;
    writeln!(
        out,
        "{} {}",
        layout.label("Run:"),
        escape_controls(&path.to_string_lossy())
    )?;
    writeln!(out, "{} {files}", layout.label("Files:"))
}

#[derive(Clone, Copy)]
struct Layout {
    width: Option<usize>,
    use_color: bool,
}

impl Layout {
    fn stdout() -> Self {
        let terminal = io::stdout().is_terminal();
        Self {
            width: terminal.then(|| usize::from(Term::stdout().size().1)),
            use_color: terminal && !no_color() && console::colors_enabled(),
        }
    }

    fn label(self, text: &str) -> console::StyledObject<&str> {
        label_style().apply_to(text).force_styling(self.use_color)
    }

    /// Nushell-style `label | value` record: rounded borders, no header.
    fn record(self, out: &mut impl Write, rows: &[[Cell<'_>; 2]]) -> io::Result<()> {
        let mut widths = [0; 2];
        for row in rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(measure_text_width(&cell.text));
            }
        }
        if self.fits(&widths) {
            self.frame(out, &widths, None, rows)
        } else {
            for [label, value] in rows {
                writeln!(
                    out,
                    "{}: {}",
                    label.styled(self.use_color),
                    value.styled(self.use_color)
                )?;
            }
            Ok(())
        }
    }

    /// Nushell-style headed table: header separator, no row separators.
    fn headed_table<const N: usize>(
        self,
        out: &mut impl Write,
        headings: [&str; N],
        rows: &[[Cell<'_>; N]],
    ) -> io::Result<()> {
        let mut widths = headings.map(measure_text_width);
        for row in rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = (*width).max(measure_text_width(&cell.text));
            }
        }
        if self.fits(&widths) {
            let header = headings.map(Cell::label);
            self.frame(out, &widths, Some(&header), rows)
        } else {
            for (index, row) in rows.iter().enumerate() {
                if index > 0 {
                    writeln!(out)?;
                }
                for (heading, cell) in headings.iter().zip(row) {
                    writeln!(
                        out,
                        "{}: {}",
                        self.label(heading),
                        cell.styled(self.use_color)
                    )?;
                }
            }
            Ok(())
        }
    }

    fn fits(self, widths: &[usize]) -> bool {
        self.width
            .is_none_or(|width| width > widths.iter().map(|width| width + 3).sum::<usize>())
    }

    fn frame<const N: usize>(
        self,
        out: &mut impl Write,
        widths: &[usize; N],
        header: Option<&[Cell<'_>; N]>,
        rows: &[[Cell<'_>; N]],
    ) -> io::Result<()> {
        let border = Style::new().fg(ACCENT);
        let segments: Vec<_> = widths.iter().map(|width| "─".repeat(width + 2)).collect();
        let line = |left, junction, right| {
            border
                .apply_to(format!("{left}{}{right}", segments.join(junction)))
                .force_styling(self.use_color)
        };
        writeln!(out, "{}", line("╭", "┬", "╮"))?;
        if let Some(header) = header {
            self.row(out, header, widths, &border)?;
            writeln!(out, "{}", line("├", "┼", "┤"))?;
        }
        for row in rows {
            self.row(out, row, widths, &border)?;
        }
        writeln!(out, "{}", line("╰", "┴", "╯"))
    }

    fn row<const N: usize>(
        self,
        out: &mut impl Write,
        cells: &[Cell<'_>; N],
        widths: &[usize; N],
        border: &Style,
    ) -> io::Result<()> {
        let separator = border.apply_to("│").force_styling(self.use_color);
        write!(out, "{separator}")?;
        for (cell, &width) in cells.iter().zip(widths) {
            let padding = width - measure_text_width(&cell.text);
            let (left, right) = if cell.right_align {
                (padding, 0)
            } else {
                (0, padding)
            };
            write!(
                out,
                " {:left$}{}{:right$} {separator}",
                "",
                cell.styled(self.use_color),
                ""
            )?;
        }
        writeln!(out)
    }
}

fn label_style() -> Style {
    Style::new().fg(ACCENT).bold()
}

struct Cell<'a> {
    text: Cow<'a, str>,
    style: Style,
    right_align: bool,
}

impl<'a> Cell<'a> {
    fn plain(text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            text: text.into(),
            style: Style::new(),
            right_align: false,
        }
    }

    fn label(text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            style: label_style(),
            ..Self::plain(text)
        }
    }

    fn number(text: impl Into<Cow<'a, str>>, color: Color) -> Self {
        Self {
            style: Style::new().fg(color),
            right_align: true,
            ..Self::plain(text)
        }
    }

    fn styled(&self, use_color: bool) -> console::StyledObject<&str> {
        self.style
            .apply_to(self.text.as_ref())
            .force_styling(use_color)
    }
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

fn format_elapsed(seconds: f64) -> String {
    if seconds < 1.0 {
        format!("{:.2}ms", seconds * 1000.0)
    } else {
        format!("{seconds:.2}s")
    }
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
        let draw = |width, use_color| -> io::Result<String> {
            let mut bytes = Vec::new();
            render_summary(
                &mut bytes,
                "Exact dedup",
                &metrics,
                Path::new("runs/example"),
                "documents.parquet",
                Layout { width, use_color },
                None,
            )?;
            Ok(String::from_utf8(bytes).unwrap())
        };
        let table = draw(Some(80), false)?;
        assert_eq!(
            table,
            "Exact dedup\n╭──────┬─────────╮\n│ Read │ 281,664 │\n│ Kept │ 281,657 │\n╰──────┴─────────╯\nRun: runs/example\nFiles: documents.parquet\n"
        );
        let colored = draw(Some(80), true)?;
        assert!(colored.contains('\u{1b}'));
        assert_eq!(console::strip_ansi_codes(&colored), table);
        assert_eq!(draw(None, false)?, table);
        // This record needs exactly 18 columns: 17 stacks, 18 boxes.
        let plain = draw(Some(17), false)?;
        assert_eq!(
            plain,
            "Exact dedup\nRead: 281,664\nKept: 281,657\nRun: runs/example\nFiles: documents.parquet\n"
        );
        assert_eq!(draw(Some(18), false)?, table);
        let mut bytes = Vec::new();
        render_summary(
            &mut bytes,
            "Exact dedup",
            &metrics,
            Path::new("runs/example"),
            "documents.parquet",
            Layout {
                width: Some(80),
                use_color: false,
            },
            Some(0.0342),
        )?;
        let cached = String::from_utf8(bytes).unwrap();
        assert!(
            cached.starts_with("Exact dedup\nCached (34.20ms)\n"),
            "{cached}"
        );
        Ok(())
    }

    #[test]
    fn narrow_and_wide_headed_tables_keep_their_columns_aligned() -> io::Result<()> {
        use galactus_core::RuleCounts;

        let funnel = [RuleCounts {
            rule_id: std::borrow::Cow::Borrowed("dup-line-frac-v1"),
            input: 3,
            dropped: 1,
            remaining: 2,
        }];
        let draw = |width| -> io::Result<String> {
            let mut bytes = Vec::new();
            render_funnel(
                &mut bytes,
                Layout {
                    width: Some(width),
                    use_color: false,
                },
                &funnel,
            )?;
            Ok(String::from_utf8(bytes).unwrap())
        };
        // This table needs exactly 54 columns: 53 stacks, 54 boxes.
        assert_eq!(
            draw(54)?,
            "╭───┬──────────────────┬───────┬─────────┬───────────╮\n\
             │ # │ Rule             │ Input │ Dropped │ Remaining │\n\
             ├───┼──────────────────┼───────┼─────────┼───────────┤\n\
             │ 0 │ dup-line-frac-v1 │     3 │       1 │         2 │\n\
             ╰───┴──────────────────┴───────┴─────────┴───────────╯\n"
        );
        assert_eq!(
            draw(53)?,
            "#: 0\nRule: dup-line-frac-v1\nInput: 3\nDropped: 1\nRemaining: 2\n"
        );

        // CJK labels occupy two columns each; padding must use display width.
        let mut bytes = Vec::new();
        let metrics = [
            Metric::new("読み込み", "1".to_owned()),
            Metric::new("Read", "22".to_owned()),
        ];
        Layout {
            width: Some(80),
            use_color: false,
        }
        .record(
            &mut bytes,
            &[
                [Cell::label(metrics[0].label), Cell::number("1", ACCENT)],
                [Cell::label(metrics[1].label), Cell::number("22", ACCENT)],
            ],
        )?;
        let drawn = String::from_utf8(bytes).unwrap();
        assert!(
            drawn.starts_with("╭──────────┬────╮\n│ 読み込み │  1 │\n"),
            "{drawn}"
        );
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
