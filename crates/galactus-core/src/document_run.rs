use std::fs::{self, File};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use arrow_array::{RecordBatch, StringArray};
use serde::Deserialize;

use crate::output::DOCUMENTS;

#[derive(Deserialize)]
struct Manifest {
    schema_version: u32,
    documents: String,
    rows: u64,
}

pub(crate) struct DocumentRun {
    pub(crate) path: PathBuf,
    pub(crate) rows: u64,
}

impl DocumentRun {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let path = path
            .canonicalize()
            .with_context(|| format!("resolve {}", path.display()))?;
        let manifest_path = path.join("manifest.json");
        let contents = fs::read(&manifest_path)
            .with_context(|| format!("read {}", manifest_path.display()))?;
        let manifest: Manifest = serde_json::from_slice(&contents)
            .with_context(|| format!("parse {}", manifest_path.display()))?;
        ensure!(
            manifest.schema_version == 1 && manifest.documents == DOCUMENTS,
            "unsupported document artifact: {}",
            manifest_path.display()
        );
        Ok(Self {
            path,
            rows: manifest.rows,
        })
    }

    pub(crate) fn documents(&self) -> Result<File> {
        let path = self.path.join(DOCUMENTS);
        File::open(&path).with_context(|| format!("open {}", path.display()))
    }

    pub(crate) fn check_rows(&self, rows: u64) -> Result<()> {
        ensure!(
            self.rows == rows,
            "Parquet row count disagrees with {}",
            self.path.join("manifest.json").display()
        );
        Ok(())
    }
}

pub(crate) fn strings<'a>(batch: &'a RecordBatch, column: &str) -> Result<&'a StringArray> {
    batch
        .column_by_name(column)
        .and_then(|array| array.as_any().downcast_ref())
        .with_context(|| format!("expected UTF-8 column {column:?}"))
}
