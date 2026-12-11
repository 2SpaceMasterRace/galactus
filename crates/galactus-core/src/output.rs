use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::ingest::Source;
use crate::{IngestOptions, IngestProgress, IngestStats};

const SCHEMA_VERSION: u32 = 1;
const DOCUMENTS: &str = "documents.parquet";

#[derive(Serialize)]
#[serde(tag = "type")]
pub(crate) enum Event {
    #[serde(rename = "stage_started")]
    Started(IngestProgress),
    #[serde(rename = "stage_progress")]
    Progress(IngestProgress),
    #[serde(rename = "stage_finished")]
    Finished(IngestProgress),
    #[serde(rename = "stage_failed")]
    Failed { message: String },
}

#[derive(Serialize)]
struct EventLine {
    schema_version: u32,
    seq: u64,
    stage: &'static str,
    elapsed_ms: u64,
    #[serde(flatten)]
    event: Event,
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema_version: u32,
    documents: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'a Path>,
    sources: &'a [Source<'a>],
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

    pub(crate) fn documents(&self) -> Result<File> {
        create(&self.dir, DOCUMENTS)
    }

    pub(crate) fn event(&mut self, start: Instant, event: Event) -> Result<()> {
        self.seq += 1;
        let line = EventLine {
            schema_version: SCHEMA_VERSION,
            seq: self.seq,
            stage: "ingest",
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
        mut self,
        sources: &[Source<'_>],
        options: IngestOptions,
        stats: &IngestStats,
    ) -> Result<()> {
        self.events.flush().context("flush events.jsonl")?;
        self.events
            .get_ref()
            .sync_all()
            .context("sync events.jsonl")?;
        write_json(&self.dir, "stats.json", stats)?;
        let manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            documents: DOCUMENTS,
            source: match sources {
                [source] => Some(source.path),
                _ => None,
            },
            sources,
            input_sha256: &stats.input_sha256,
            rows: stats.rows_written,
            batch_rows: options.batch_rows.get(),
            limit: options.limit,
        };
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
