use std::fs::{self, File};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use arrow_array::{RecordBatch, StringArray};
use arrow_schema::{DataType, Field, SchemaRef};
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::{ParquetRecordBatchReader, ParquetRecordBatchReaderBuilder};
use serde::Deserialize;

use crate::ingest::MAX_BATCH_ROWS;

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

impl DocumentRun {
    /// A reader over every row and column, after checking the row count and
    /// that each of `required` is a UTF-8 column.
    pub(crate) fn reader(
        &self,
        batch_rows: NonZeroUsize,
        required: &[&str],
    ) -> Result<(ParquetRecordBatchReader, SchemaRef)> {
        ensure!(
            batch_rows.get() <= MAX_BATCH_ROWS,
            "batch rows must be at most {MAX_BATCH_ROWS}"
        );
        let builder = self.builder()?;
        let schema = builder.schema().clone();
        for name in required {
            let index = schema
                .index_of(name)
                .with_context(|| format!("{}: missing column {name:?}", self.path.display()))?;
            ensure!(
                schema.field(index).data_type() == &DataType::Utf8,
                "{}: expected UTF-8 column {name:?}",
                self.path.display()
            );
        }
        let reader = builder
            .with_batch_size(batch_rows.get())
            .build()
            .with_context(|| format!("build reader for {}", self.path.display()))?;
        Ok((reader, schema))
    }

    /// A reader over rows `offset..offset + limit` of only the named columns.
    pub(crate) fn columns(
        &self,
        names: &[&str],
        batch_rows: NonZeroUsize,
        offset: u64,
        limit: u64,
    ) -> Result<ParquetRecordBatchReader> {
        let builder = self.builder()?;
        let indices = names
            .iter()
            .map(|name| {
                builder
                    .schema()
                    .index_of(name)
                    .with_context(|| format!("missing column {name:?}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let projection = ProjectionMask::roots(builder.parquet_schema(), indices);
        builder
            .with_projection(projection)
            .with_batch_size(batch_rows.get())
            .with_offset(usize::try_from(offset)?)
            .with_limit(usize::try_from(limit)?)
            .build()
            .with_context(|| format!("build column reader for {}", self.path.display()))
    }

    fn builder(&self) -> Result<ParquetRecordBatchReaderBuilder<File>> {
        let builder = ParquetRecordBatchReaderBuilder::try_new(self.documents()?)
            .with_context(|| format!("read Parquet metadata from {}", self.path.display()))?;
        let rows = u64::try_from(builder.metadata().file_metadata().num_rows())
            .context("negative Parquet row count")?;
        self.check_rows(rows)?;
        Ok(builder)
    }
}

/// The columns every decision file starts with, followed by `extra`.
pub(crate) fn decision_fields(extra: impl IntoIterator<Item = Field>) -> Vec<Field> {
    let mut fields = vec![
        Field::new("doc_id", DataType::Utf8, false),
        Field::new("kept", DataType::Boolean, false),
        Field::new("reason", DataType::Utf8, true),
        Field::new("representative_doc_id", DataType::Utf8, true),
    ];
    fields.extend(extra);
    fields
}

pub(crate) fn strings<'a>(batch: &'a RecordBatch, column: &str) -> Result<&'a StringArray> {
    batch
        .column_by_name(column)
        .and_then(|array| array.as_any().downcast_ref())
        .with_context(|| format!("expected UTF-8 column {column:?}"))
}
