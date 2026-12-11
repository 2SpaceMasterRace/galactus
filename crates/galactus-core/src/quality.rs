use std::collections::HashSet;
use std::fmt;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use arrow_array::builder::{
    BooleanBuilder, ListBuilder, StringBuilder, StructBuilder, UInt64Builder,
};
use arrow_array::{RecordBatch, new_null_array};
use arrow_schema::{DataType, Field, Fields, Schema, SchemaRef};
use galactus_kernels::quality::{
    Document, FINEWEB_QUALITY, GOPHER_QUALITY, GOPHER_REPETITION, Measure, Rule,
};
use serde::{Deserialize, Serialize};

use crate::document_run::{DocumentRun, decision_fields, strings};
use crate::filter_stage::{Classified, FilterStage, Rows, document_text};
use crate::output::{DECISIONS, DOCUMENTS};

/// Validated, ordered rules for a quality run.
#[derive(Clone, Debug)]
pub struct QualitySelection {
    recipe: Option<&'static str>,
    rules: Vec<Rule>,
}

/// An explicit rule selection cannot be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuleSelectionError {
    /// At least one rule is needed.
    Empty,
    /// Running the same rule twice makes its funnel ambiguous.
    Repeated(Rule),
}

impl fmt::Display for RuleSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("select at least one quality rule"),
            Self::Repeated(rule) => write!(f, "quality rule {} was selected twice", rule.id()),
        }
    }
}

impl std::error::Error for RuleSelectionError {}

impl QualitySelection {
    /// Gopher's English web quality and repetition rules.
    pub fn gopher() -> Self {
        Self {
            recipe: Some("gopher-v1"),
            rules: [GOPHER_QUALITY, GOPHER_REPETITION].concat(),
        }
    }

    /// FineWeb's English web document rules, including the Gopher base rules.
    pub fn fineweb() -> Self {
        Self {
            recipe: Some("fineweb-quality-v1"),
            rules: [GOPHER_REPETITION, GOPHER_QUALITY, FINEWEB_QUALITY].concat(),
        }
    }

    /// Run exactly the given rules in order.
    ///
    /// # Errors
    ///
    /// Rejects empty lists and repeated rule IDs.
    pub fn explicit(rules: Vec<Rule>) -> Result<Self, RuleSelectionError> {
        if rules.is_empty() {
            return Err(RuleSelectionError::Empty);
        }
        let mut seen = HashSet::new();
        for &rule in &rules {
            if !seen.insert(rule) {
                return Err(RuleSelectionError::Repeated(rule));
            }
        }
        Ok(Self {
            recipe: None,
            rules,
        })
    }
}

/// Configuration for a quality run.
#[derive(Clone, Debug)]
pub struct QualityOptions {
    /// Maximum requested rows per read batch.
    pub batch_rows: NonZeroUsize,
    /// The explicit recipe or list of rules.
    pub selection: QualitySelection,
    /// Record all scores, including rules after a document's first rejection.
    pub audit: bool,
}

impl QualityOptions {
    /// Default batch size, as used by the other streaming stages.
    pub const DEFAULT_BATCH_ROWS: NonZeroUsize = NonZeroUsize::new(256).unwrap();
}

/// Progress through the input document run.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct QualityProgress {
    /// Total documents in the source run.
    pub rows_total: u64,
    /// Number of input rows evaluated so far.
    pub rows_read: u64,
    /// Documents written unchanged.
    pub rows_kept: u64,
    /// Documents rejected by a selected rule.
    pub rows_dropped: u64,
}

impl Rows for QualityProgress {
    fn read(&self) -> u64 {
        self.rows_read
    }

    fn total(&self) -> u64 {
        self.rows_total
    }
}

/// One step in the first-rejection funnel.
#[derive(Debug, Deserialize, Serialize)]
pub struct RuleCounts {
    /// Stable versioned rule ID.
    pub rule_id: std::borrow::Cow<'static, str>,
    /// Documents reaching the rule.
    pub input: u64,
    /// Documents whose first rejection was this rule.
    pub dropped: u64,
    /// Documents left after the rule.
    pub remaining: u64,
}

/// Outcome of a completed quality run.
#[derive(Debug, Deserialize, Serialize)]
pub struct QualityStats {
    /// Final document counts.
    #[serde(flatten)]
    pub rows: QualityProgress,
    /// First-rejection counts, in rule order.
    pub funnel: Vec<RuleCounts>,
    /// Size of the retained document file.
    pub documents_bytes: u64,
    /// Size of the decision file.
    pub decisions_bytes: u64,
    /// Wall seconds through syncing both Parquet files.
    pub elapsed_seconds: f64,
    /// True when this result was served from the cache without recomputing.
    #[serde(default)]
    pub cached: bool,
}

/// Why a quality filter run could not complete.
#[derive(Debug)]
pub enum QualityError {
    /// The input run, a document, or the requested batch size needs correction.
    Input(anyhow::Error),
    /// The stage could not read, write, or publish a fresh run.
    Run(anyhow::Error),
}

impl fmt::Display for QualityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(_) => f.write_str("invalid or unreadable quality input"),
            Self::Run(_) => f.write_str("quality filter run failed"),
        }
    }
}

impl std::error::Error for QualityError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Input(error) | Self::Run(error) => Some(error.as_ref()),
        }
    }
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    operation: &'static str,
    input: &'a Path,
    documents: &'static str,
    decisions: &'static str,
    rows: u64,
    recipe: Option<&'static str>,
    rules: Vec<RuleSpec>,
    batch_rows: NonZeroUsize,
    audit: bool,
}

#[derive(Serialize)]
struct RuleSpec {
    id: &'static str,
    comparison: &'static str,
    numerator: u64,
    denominator: u64,
}

impl From<Rule> for RuleSpec {
    fn from(rule: Rule) -> Self {
        let cutoff = rule.cutoff();
        Self {
            id: rule.id(),
            comparison: cutoff.comparison.symbol(),
            numerator: cutoff.value.numerator,
            denominator: cutoff.value.denominator,
        }
    }
}

/// Filter a completed Galactus run without changing retained document rows.
///
/// # Errors
///
/// Returns [`QualityError::Input`] for input setup or invalid rows, and
/// [`QualityError::Run`] for execution or publication failures. Retrying after
/// correcting the cause creates a fresh run; the input and prior runs are
/// immutable, and an incomplete directory has no manifest.
pub fn quality_filter(
    input: &Path,
    destination: &Path,
    options: QualityOptions,
    mut on_progress: impl FnMut(QualityProgress),
) -> Result<(PathBuf, QualityStats), QualityError> {
    let start = Instant::now();
    let input = DocumentRun::open(input).map_err(QualityError::Input)?;
    // Served from the result cache when this input and rule selection ran before.
    let cache_root = crate::cache::root();
    let cache_key = cache_root
        .as_ref()
        .map(|_| -> Result<String, QualityError> {
            let rules = options
                .selection
                .recipe
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    options
                        .selection
                        .rules
                        .iter()
                        .map(|rule| rule.id())
                        .collect::<Vec<_>>()
                        .join(",")
                });
            let documents =
                crate::cache::documents_fingerprint(&input.path).map_err(QualityError::Input)?;
            Ok(crate::cache::fingerprint(&[
                "quality-filter",
                "1",
                &documents,
                &rules,
                &options.audit.to_string(),
            ]))
        })
        .transpose()?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key)
        && let Some((path, mut stats)) = crate::cache::hit_as::<QualityStats>(root, key)
    {
        stats.cached = true;
        stats.elapsed_seconds = start.elapsed().as_secs_f64();
        crate::cache::record(
            root,
            "filter",
            key,
            true,
            &input.path.display().to_string(),
            &path,
            stats.elapsed_seconds,
        );
        on_progress(stats.rows);
        return Ok((path, stats));
    }
    let (reader, documents) = input
        .reader(options.batch_rows, &["text", "doc_id"])
        .map_err(QualityError::Input)?;
    let score_fields = Fields::from(vec![
        Field::new("rule_id", DataType::Utf8, false),
        Field::new("numerator", DataType::UInt64, true),
        Field::new("denominator", DataType::UInt64, true),
        Field::new("rejected", DataType::Boolean, true),
    ]);
    let score_item = Arc::new(Field::new(
        "item",
        DataType::Struct(score_fields.clone()),
        true,
    ));
    let decisions = Arc::new(Schema::new(decision_fields([
        Field::new("numerator", DataType::UInt64, true),
        Field::new("denominator", DataType::UInt64, true),
        Field::new("rule_scores", DataType::List(score_item), true),
    ])));
    let mut rows = QualityProgress {
        rows_total: input.rows,
        ..QualityProgress::default()
    };
    let rules = &options.selection.rules;
    let mut dropped = vec![0; rules.len()];
    let written = FilterStage {
        name: "filter",
        destination,
        start,
        documents,
        decisions: decisions.clone(),
    }
    .run(
        reader,
        &mut rows,
        |batch, rows| {
            classify(
                batch,
                rows,
                rules,
                &mut dropped,
                options.audit.then_some(&score_fields),
                &decisions,
            )
        },
        on_progress,
    )
    .map_err(|error| {
        error
            .downcast::<QualityError>()
            .unwrap_or_else(QualityError::Run)
    })?;

    let stats = QualityStats {
        funnel: rules
            .iter()
            .zip(dropped)
            .scan(rows.rows_read, |input, (rule, dropped)| {
                let counts = RuleCounts {
                    rule_id: rule.id().into(),
                    input: *input,
                    dropped,
                    remaining: *input - dropped,
                };
                *input = counts.remaining;
                Some(counts)
            })
            .collect(),
        rows,
        documents_bytes: written.documents_bytes,
        decisions_bytes: written.decisions_bytes,
        elapsed_seconds: start.elapsed().as_secs_f64(),
        cached: false,
    };
    let output = written.output.path().to_owned();
    written
        .output
        .publish(
            &stats,
            &Manifest {
                schema_version: 1,
                operation: "quality",
                input: &input.path,
                documents: DOCUMENTS,
                decisions: DECISIONS,
                rows: rows.rows_kept,
                recipe: options.selection.recipe,
                rules: rules.iter().copied().map(RuleSpec::from).collect(),
                batch_rows: options.batch_rows,
                audit: options.audit,
            },
        )
        .map_err(QualityError::Run)?;
    if let (Some(root), Some(key)) = (&cache_root, &cache_key) {
        let _ = crate::cache::store(root, key, "filter", &output);
        crate::cache::record(
            root,
            "filter",
            key,
            false,
            &input.path.display().to_string(),
            &output,
            stats.elapsed_seconds,
        );
    }
    Ok((output, stats))
}

fn classify(
    batch: RecordBatch,
    rows: &mut QualityProgress,
    rules: &[Rule],
    dropped: &mut [u64],
    score_fields: Option<&Fields>,
    schema: &SchemaRef,
) -> Result<Classified> {
    let ids = strings(&batch, "doc_id")?;
    let texts = strings(&batch, "text")?;
    let size = batch.num_rows();
    let mut keep = BooleanBuilder::with_capacity(size);
    let mut reasons = StringBuilder::new();
    let mut numerators = UInt64Builder::with_capacity(size);
    let mut denominators = UInt64Builder::with_capacity(size);
    let mut audit = score_fields.map(|fields| AuditScores::new(fields, size));
    for row in 0..size {
        let doc = Document::new(
            document_text(texts, ids, row, rows.rows_read).map_err(QualityError::Input)?,
        );
        let mut first = None;
        for (index, &rule) in rules.iter().enumerate() {
            let measure = doc.measure(rule);
            let rejected = measure.map(|value| rule.cutoff().rejects(value));
            if let Some(audit) = &mut audit {
                audit.score(rule, measure, rejected);
            }
            if let Some(value) = measure.filter(|_| rejected == Some(true) && first.is_none()) {
                first = Some((rule, value));
                dropped[index] += 1;
                if audit.is_none() {
                    break;
                }
            }
        }
        if let Some(audit) = &mut audit {
            audit.builder.append(true);
        }
        keep.append_value(first.is_none());
        reasons.append_option(first.map(|(rule, _)| rule.id()));
        numerators.append_option(first.map(|(_, value)| value.numerator));
        denominators.append_option(first.map(|(_, value)| value.denominator));
        rows.rows_read += 1;
        rows.rows_dropped += u64::from(first.is_some());
        rows.rows_kept += u64::from(first.is_none());
    }
    let keep = keep.finish();
    let audit = audit.map_or_else(
        || {
            let field = schema
                .field_with_name("rule_scores")
                .expect("quality decision schema defines rule_scores");
            new_null_array(field.data_type(), size)
        },
        |mut audit| Arc::new(audit.builder.finish()),
    );
    let decisions = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(ids.clone()),
            Arc::new(keep.clone()),
            Arc::new(reasons.finish()),
            new_null_array(&DataType::Utf8, size),
            Arc::new(numerators.finish()),
            Arc::new(denominators.finish()),
            audit,
        ],
    )?;
    Ok(Classified {
        documents: batch,
        keep,
        decisions,
    })
}

struct AuditScores {
    builder: ListBuilder<StructBuilder>,
    columns: [usize; 4],
}

impl AuditScores {
    fn new(fields: &Fields, capacity: usize) -> Self {
        let columns = ["rule_id", "numerator", "denominator", "rejected"]
            .map(|name| fields.find(name).expect("audit field exists").0);
        let builder = ListBuilder::new(StructBuilder::from_fields(fields.clone(), capacity));
        Self { builder, columns }
    }

    fn score(&mut self, rule: Rule, measure: Option<Measure>, rejected: Option<bool>) {
        let [rule_id, numerator, denominator, verdict] = self.columns;
        let builder = self.builder.values();
        builder
            .field_builder::<StringBuilder>(rule_id)
            .unwrap()
            .append_value(rule.id());
        builder
            .field_builder::<UInt64Builder>(numerator)
            .unwrap()
            .append_option(measure.map(|v| v.numerator));
        builder
            .field_builder::<UInt64Builder>(denominator)
            .unwrap()
            .append_option(measure.map(|v| v.denominator));
        builder
            .field_builder::<BooleanBuilder>(verdict)
            .unwrap()
            .append_option(rejected);
        builder.append(true);
    }
}
