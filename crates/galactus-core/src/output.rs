use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use arrow_schema::SchemaRef;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{WriterProperties, WriterPropertiesBuilder};
use serde::Serialize;

use crate::cache::sha256_file;
use crate::ingest::Source;
use crate::{IngestOptions, IngestStats};

const SCHEMA_VERSION: u32 = 1;
pub(crate) const DOCUMENTS: &str = "documents.parquet";
pub(crate) const DECISIONS: &str = "decisions.parquet";
const ROW_GROUP_BYTES: usize = 16 * 1024 * 1024;

#[derive(Serialize)]
#[serde(tag = "type")]
pub(crate) enum Event<T> {
    #[serde(rename = "stage_started")]
    Started(T),
    #[serde(rename = "stage_progress")]
    Progress(T),
    #[serde(rename = "stage_finished")]
    Finished(T),
    #[serde(rename = "stage_failed")]
    Failed { message: String },
}

#[derive(Serialize)]
struct EventLine<T> {
    schema_version: u32,
    seq: u64,
    stage: &'static str,
    elapsed_ms: u64,
    #[serde(flatten)]
    event: Event<T>,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    documents: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a Path>,
    sources: &'a [Source],
    input_sha256: &'a str,
    rows: u64,
    batch_rows: usize,
    limit: Option<usize>,
}

pub(crate) struct RunOutput {
    dir: PathBuf,
    events: BufWriter<File>,
    seq: u64,
}

impl RunOutput {
    pub(crate) fn create(dir: &Path) -> Result<Self> {
        if let Some(parent) = dir.parent().filter(|path| !path.as_os_str().is_empty()) {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }
        // Reserving the directory also prevents two invocations from targeting
        // the same files. An existing directory is never reused.
        fs::create_dir(dir)
            .with_context(|| format!("create new run directory {}", dir.display()))?;
        Self::open(dir.to_owned())
    }

    pub(crate) fn create_in(parent: &Path) -> Result<Self> {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        let dir = tempfile::Builder::new()
            .prefix("run-")
            .tempdir_in(parent)
            .with_context(|| format!("create new run directory under {}", parent.display()))?
            .keep();
        Self::open(dir)
    }

    fn open(dir: PathBuf) -> Result<Self> {
        let events = BufWriter::new(create(&dir, "events.jsonl")?);
        Ok(Self {
            dir,
            events,
            seq: 0,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn writer(&self, name: &str, schema: SchemaRef) -> Result<ArrowWriter<File>> {
        self.writer_with(name, schema, |properties| properties)
    }

    /// A writer with the run's defaults, adjusted by `configure` (for
    /// example a per-column encoding).
    pub(crate) fn writer_with(
        &self,
        name: &str,
        schema: SchemaRef,
        configure: impl FnOnce(WriterPropertiesBuilder) -> WriterPropertiesBuilder,
    ) -> Result<ArrowWriter<File>> {
        let properties = configure(
            WriterProperties::builder()
                .set_compression(Compression::ZSTD(ZstdLevel::default()))
                .set_max_row_group_bytes(Some(ROW_GROUP_BYTES)),
        )
        .build();
        ArrowWriter::try_new(create(&self.dir, name)?, schema, Some(properties))
            .with_context(|| format!("open Parquet writer for {name}"))
    }

    pub(crate) fn event<T: Serialize>(
        &mut self,
        stage: &'static str,
        start: Instant,
        event: Event<T>,
    ) -> Result<()> {
        self.seq += 1;
        let line = EventLine {
            schema_version: SCHEMA_VERSION,
            seq: self.seq,
            stage,
            elapsed_ms: start
                .elapsed()
                .as_millis()
                .try_into()
                .context("elapsed milliseconds overflow")?,
            event,
        };
        serde_json::to_writer(&mut self.events, &line).context("encode ingest event")?;
        self.events.write_all(b"\n").context("write ingest event")?;
        self.events.flush().context("flush ingest event")
    }

    pub(crate) fn commit(
        self,
        sources: &[Source],
        options: IngestOptions,
        stats: &IngestStats,
    ) -> Result<()> {
        let manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            documents: DOCUMENTS,
            source: match sources {
                [source] => Some(source.path.as_path()),
                _ => None,
            },
            sources,
            input_sha256: &stats.input_sha256,
            rows: stats.rows_written,
            batch_rows: options.batch_rows.get(),
            limit: options.limit,
        };
        self.publish(stats, &manifest)
    }

    pub(crate) fn publish(
        mut self,
        stats: &impl Serialize,
        manifest: &impl Serialize,
    ) -> Result<()> {
        self.events.flush().context("flush events.jsonl")?;
        self.events
            .get_ref()
            .sync_all()
            .context("sync events.jsonl")?;
        write_json(&self.dir, "stats.json", stats)?;
        let manifest = with_digests(&self.dir, manifest)?;
        write_json(&self.dir, ".manifest.tmp", &manifest)?;
        // Readers use the manifest as the commit point, never the presence of
        // documents.parquet. Publish it only after the other files are synced.
        sync_directory(&self.dir)?;
        fs::rename(
            self.dir.join(".manifest.tmp"),
            self.dir.join("manifest.json"),
        )
        .with_context(|| format!("publish {}", self.dir.display()))
    }
}

/// The manifest plus the digests that chain runs together:
///
/// - `files`: SHA-256 of every file the run publishes except `events.jsonl`
///   (events are expected to differ on a rerun);
/// - for a stage that read another run (`input`), `input_file` (the first of
///   `tokens`, `documents`, or `sequences` in that manifest) and that file's
///   `input_sha256`. `galactus lineage` checks both before trusting a chain.
///
/// Hashing reads every output once more: about 1.5 s per GB on an M5.
fn with_digests(dir: &Path, manifest: &impl Serialize) -> Result<serde_json::Value> {
    use rayon::prelude::*;
    use serde_json::Value;

    let mut value = serde_json::to_value(manifest).context("encode manifest")?;
    let Value::Object(map) = &mut value else {
        return Ok(value);
    };
    let mut names = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_file()
            && !matches!(name.as_str(), "events.jsonl" | ".manifest.tmp")
        {
            names.push(name);
        }
    }
    names.sort();
    let digests = names
        .par_iter()
        .map(|name| Ok((name.clone(), Value::String(sha256_file(&dir.join(name))?))))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .collect();
    map.insert("files".to_owned(), Value::Object(digests));
    if let Some(Value::String(input)) = map.get("input") {
        let input = PathBuf::from(input);
        let path = input.join("manifest.json");
        let upstream: Value = serde_json::from_slice(
            &fs::read(&path).with_context(|| format!("read {}", path.display()))?,
        )
        .with_context(|| format!("parse {}", path.display()))?;
        let file = ["tokens", "documents", "sequences"]
            .into_iter()
            .find_map(|key| upstream.get(key).and_then(Value::as_str))
            .with_context(|| format!("{} names no tokens, documents or sequences", path.display()))?
            .to_owned();
        let sha256 = sha256_file(&input.join(&file))?;
        map.insert("input_file".to_owned(), Value::String(file));
        map.insert("input_sha256".to_owned(), Value::String(sha256));
    }
    Ok(value)
}

pub(crate) fn finish_parquet(writer: ArrowWriter<File>, name: &str) -> Result<u64> {
    let file = writer
        .into_inner()
        .with_context(|| format!("finish {name}"))?;
    file.sync_all().with_context(|| format!("sync {name}"))?;
    Ok(file
        .metadata()
        .with_context(|| format!("stat {name}"))?
        .len())
}

fn create(dir: &Path, name: &str) -> Result<File> {
    let path = dir.join(name);
    File::create_new(&path).with_context(|| format!("create {}", path.display()))
}

fn write_json(dir: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let mut file = create(dir, name)?;
    serde_json::to_writer_pretty(&mut file, value).with_context(|| format!("write {name}"))?;
    file.write_all(b"\n")
        .with_context(|| format!("finish {name}"))?;
    file.sync_all().with_context(|| format!("sync {name}"))
}

fn sync_directory(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)
            .and_then(|file| file.sync_all())
            .with_context(|| format!("sync directory {}", dir.display()))?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}
