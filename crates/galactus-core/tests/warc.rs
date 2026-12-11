//! Ingest Common Crawl WET and WARC files through the public entry point.
mod common;

use std::fs::{self, File};
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::Result;
use arrow_array::{Array, BinaryArray, RecordBatch, StringArray};
use flate2::Compression;
use flate2::write::GzEncoder;
use galactus_core::{IngestOptions, ingest, ingest_shards};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde_json::Value;

/// One record: WARC-Type, target URI, extra headers, block.
type Rec<'a> = (&'a str, Option<&'a str>, &'a str, &'a [u8]);

/// Write records as Common Crawl does: one gzip member per record.
fn write_warc(path: &Path, records: &[Rec]) -> Result<()> {
    common::disable_cache();
    let mut file = File::create(path)?;
    for (index, (kind, uri, extra, block)) in records.iter().enumerate() {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        write!(
            gz,
            "WARC/1.0\r\nWARC-Type: {kind}\r\nWARC-Record-ID: <urn:uuid:{index}>\r\n"
        )?;
        if let Some(uri) = uri {
            write!(
                gz,
                "WARC-Target-URI: {uri}\r\nWARC-Date: 2024-12-01T00:00:0{index}Z\r\n"
            )?;
        }
        write!(gz, "{extra}Content-Length: {}\r\n\r\n", block.len())?;
        gz.write_all(block)?;
        gz.write_all(b"\r\n\r\n")?;
        file.write_all(&gz.finish()?)?;
    }
    Ok(())
}

fn wet(dir: &Path) -> Result<PathBuf> {
    let path = dir.join("sample.warc.wet.gz");
    write_warc(
        &path,
        &[
            ("warcinfo", None, "", b"isPartOf: CC-MAIN-2024-51\r\n"),
            (
                "conversion",
                Some("http://a/"),
                "WARC-Identified-Content-Language: eng\r\n",
                b"first page\nline two",
            ),
            ("conversion", Some("http://b/"), "", "zażółć".as_bytes()),
            (
                "conversion",
                Some("http://c/"),
                "WARC-Identified-Content-Language: deu,eng\r\n",
                b"",
            ),
        ],
    )?;
    Ok(path)
}

fn read(run: &Path) -> Result<RecordBatch> {
    let file = File::open(run.join("documents.parquet"))?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(file)?;
    let schema = builder.schema().clone();
    let batches = builder.build()?.collect::<Result<Vec<_>, _>>()?;
    Ok(arrow_select::concat::concat_batches(&schema, &batches)?)
}

fn strings(batch: &RecordBatch, name: &str) -> Vec<Option<String>> {
    let array = batch.column_by_name(name).unwrap();
    let array = array.as_any().downcast_ref::<StringArray>().unwrap();
    array.iter().map(|v| v.map(str::to_owned)).collect()
}

fn options(batch_rows: usize, limit: Option<usize>) -> IngestOptions {
    IngestOptions {
        batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
        limit,
    }
}

#[test]
fn wet_rows_are_conversion_records_with_stable_ids() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = wet(temp.path())?;
    let whole = temp.path().join("whole");
    let stats = ingest(&input, &whole, options(256, None), |_| {})?;
    assert_eq!((stats.input_rows, stats.rows_written), (3, 3));

    let batch = read(&whole)?;
    let some = |v: &str| Some(v.to_owned());
    assert_eq!(
        strings(&batch, "text"),
        [some("first page\nline two"), some("zażółć"), some("")]
    );
    assert_eq!(
        strings(&batch, "url"),
        [some("http://a/"), some("http://b/"), some("http://c/")]
    );
    assert_eq!(
        strings(&batch, "language"),
        [some("eng"), None, some("deu,eng")]
    );
    assert_eq!(strings(&batch, "id")[0], some("<urn:uuid:1>"));
    assert_eq!(strings(&batch, "date")[1], some("2024-12-01T00:00:02Z"));
    let manifest: Value = serde_json::from_slice(&fs::read(whole.join("manifest.json"))?)?;
    assert_eq!(manifest["sources"][0]["format"], "wet");

    // One-row batches and a two-row prefix give the same IDs for the same rows.
    let small = temp.path().join("small");
    ingest(&input, &small, options(1, Some(2)), |_| {})?;
    let ids = strings(&batch, "doc_id");
    assert_eq!(strings(&read(&small)?, "doc_id"), ids[..2]);
    Ok(())
}

#[test]
fn warc_rows_are_http_response_payloads() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("sample.warc.gz");
    let http = "Content-Type: application/http; msgtype=response\r\n";
    write_warc(
        &input,
        &[
            (
                "request",
                Some("http://a/"),
                "Content-Type: application/http; msgtype=request\r\n",
                b"GET / HTTP/1.1\r\n\r\n",
            ),
            (
                "response",
                Some("http://a/"),
                http,
                b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>a</p>",
            ),
            ("metadata", Some("http://a/"), "", b"fetchTimeMs: 12\r\n"),
            (
                "response",
                Some("http://b/"),
                http,
                b"HTTP/1.1 404 Not Found\r\n\r\n",
            ),
            (
                "response",
                Some("dns:b"),
                "Content-Type: text/dns\r\n",
                b"b. 60 IN A 1.2.3.4",
            ),
        ],
    )?;
    let run = temp.path().join("run");
    let stats = ingest(&input, &run, options(256, None), |_| {})?;
    assert_eq!(stats.rows_written, 2);
    let batch = read(&run)?;
    let body = batch.column_by_name("body").unwrap();
    let body = body.as_any().downcast_ref::<BinaryArray>().unwrap();
    assert_eq!(
        (body.value(0), body.value(1)),
        (b"<p>a</p>".as_slice(), b"".as_slice())
    );
    assert_eq!(
        strings(&batch, "content_type"),
        [Some("text/html".to_owned()), None]
    );
    assert!(batch.column_by_name("text").is_none());
    Ok(())
}

#[test]
fn rejects_mixed_formats_and_unknown_extensions() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let wet = wet(temp.path())?;
    let warc = temp.path().join("other.warc.gz");
    write_warc(&warc, &[("warcinfo", None, "", b"")])?;
    let error = ingest_shards(
        &[wet, warc],
        &temp.path().join("runs"),
        options(256, None),
        |_| {},
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("ingest one format per run"),
        "{error:#}"
    );

    let text = temp.path().join("notes.txt");
    fs::write(&text, "x")?;
    let error = ingest(
        &text,
        &temp.path().join("never"),
        options(256, None),
        |_| {},
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("expected .parquet, .warc.wet.gz or .warc.gz"));
    Ok(())
}

#[test]
fn a_truncated_file_fails_without_publishing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = wet(temp.path())?;
    let bytes = fs::read(&input)?;
    fs::write(&input, &bytes[..bytes.len() - 40])?;
    let run = temp.path().join("run");
    assert!(ingest(&input, &run, options(256, None), |_| {}).is_err());
    assert!(!run.join("manifest.json").exists());
    Ok(())
}
