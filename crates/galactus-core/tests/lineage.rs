//! Exercise lineage and both directions of trace on a committed run chain.

mod common;

use std::fs::{self, File};
use std::io::Write;
use std::num::{NonZeroU32, NonZeroUsize};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use arrow_array::{BooleanArray, RecordBatch, StringArray};
use flate2::{Compression, write::GzEncoder};
use galactus_core::{
    ChainError, IngestOptions, LineageError, LineageOptions, MinhashOptions, PackOptions,
    TokenizeOptions, TraceOptions, TraceTarget, ingest, lineage, minhash_dedup, pack, tokenize,
    trace,
};
use parquet::arrow::ArrowWriter;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn wet(path: &Path) -> Result<()> {
    let first = "Galactus assembles each training document from byte-level tokens. ".repeat(40);
    let duplicate = first.to_uppercase();
    let contaminated = "A planted evaluation question belongs only in the benchmark.";
    let mut file = File::create(path)?;
    for (i, text) in [&first, &duplicate, contaminated].into_iter().enumerate() {
        let mut gzip = GzEncoder::new(&mut file, Compression::fast());
        write!(
            gzip,
            "WARC/1.0\r\nWARC-Type: conversion\r\nWARC-Record-ID: <urn:uuid:{i}>\r\n\
                     Content-Length: {}\r\n\r\n{text}\r\n\r\n",
            text.len()
        )?;
        gzip.finish()?;
    }
    Ok(())
}

fn write(path: &Path, batch: &RecordBatch) -> Result<String> {
    let mut writer = ArrowWriter::try_new(File::create(path)?, batch.schema(), None)?;
    writer.write(batch)?;
    writer.close()?;
    Ok(Sha256::digest(fs::read(path)?)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Small committed stage fixture. The decontamination algorithm has its own
/// benchmark tests; lineage consumes its documented Parquet decision contract.
fn decontamination_fixture(input: &Path, output: &Path, keep: &str, drop: &str) -> Result<()> {
    fs::create_dir(output)?;
    let documents = common::read(&input.join("documents.parquet"))?;
    assert_eq!(
        common::strings(&documents, "doc_id"),
        [Some(keep.into()), Some(drop.into())]
    );
    let documents = write(&output.join("documents.parquet"), &documents.slice(0, 1))?;
    let decisions = RecordBatch::try_from_iter([
        (
            "doc_id",
            Arc::new(StringArray::from(vec![keep, drop])) as arrow_array::ArrayRef,
        ),
        ("kept", Arc::new(BooleanArray::from(vec![true, false]))),
        (
            "reason",
            Arc::new(StringArray::from(vec![None, Some("contaminated")])),
        ),
        (
            "representative_doc_id",
            Arc::new(StringArray::from(vec![None::<&str>; 2])),
        ),
    ])?;
    let decisions = write(&output.join("decisions.parquet"), &decisions)?;
    let producer: Value = serde_json::from_slice(&fs::read(input.join("manifest.json"))?)?;
    fs::write(
        output.join("manifest.json"),
        serde_json::to_vec(&json!({
            "schema_version": 1, "operation": "decontaminate", "input": input,
            "rows": 1, "documents": "documents.parquet", "decisions": "decisions.parquet",
            "input_file": "documents.parquet", "input_sha256": producer["files"]["documents.parquet"],
            "files": {"documents.parquet": documents, "decisions.parquet": decisions}
        }))?,
    )?;
    Ok(())
}

#[test]
fn traces_split_documents_drops_and_deletion_rebuilds() -> Result<()> {
    galactus_core::cache::disable();
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let source = root.join("fixture.warc.wet.gz");
    wet(&source)?;
    let ingested = root.join("ingest");
    ingest(&source, &ingested, IngestOptions::default(), |_| {})?;
    let ids = common::strings(
        &common::read(&ingested.join("documents.parquet"))?,
        "doc_id",
    );
    let ids: &[Option<String>; 3] = ids.as_slice().try_into().unwrap();
    let [kept, duplicate, contaminated] = ids.each_ref().map(|id| id.as_deref().unwrap());
    let (dedup, _) = minhash_dedup(&ingested, root, MinhashOptions::default(), |_| {})?;
    let clean = root.join("clean");
    decontamination_fixture(&dedup, &clean, kept, contaminated)?;
    let (encoded, _) = tokenize(
        &clean,
        root,
        TokenizeOptions {
            vocab_size: NonZeroUsize::new(300).unwrap(),
            ..TokenizeOptions::default()
        },
        |_| {},
    )?;
    let (packed, _) = pack(
        &encoded,
        root,
        PackOptions {
            seq_len: NonZeroU32::new(16).unwrap(),
            ..PackOptions::default()
        },
        |_| {},
    )?;
    let build = |dest: &Path| lineage(&packed, dest, LineageOptions::default(), |_| {});
    let (indexed, stats) = build(root)?;
    assert_eq!(
        (
            stats.documents,
            stats.packed,
            stats.dropped["minhash"],
            stats.dropped["decontaminate"]
        ),
        (3, 1, 1, 1)
    );

    let document = |id: &str| {
        trace(
            &indexed,
            &TraceTarget::Document(id.to_owned()),
            TraceOptions::default(),
        )
    };
    let drop = document(duplicate)?;
    assert!(drop.spans.is_empty(), "duplicate was packed: {drop:#?}");
    let decision = &drop.documents[0].decisions[0];
    assert_eq!(decision.reason.as_deref(), Some("near_duplicate"));
    assert_eq!(decision.representative_doc_id.as_deref(), Some(kept));
    let representative = document(
        decision
            .representative_doc_id
            .as_deref()
            .context("representative")?,
    )?;
    let rebuild = &representative.documents[0].sequences;
    assert!(
        rebuild.len() > 1,
        "expected the representative to split: {representative:#?}"
    );
    assert_eq!(
        rebuild.len() as u64,
        stats.sequences,
        "only the representative was packed"
    );
    for &id in rebuild {
        let forward = trace(
            &indexed,
            &TraceTarget::Sequence(id),
            TraceOptions {
                source: true,
                preview_bytes: usize::MAX,
            },
        )?;
        assert_eq!(forward.documents[0].doc_id, kept);
        assert_eq!(
            forward.documents[0].source.as_ref().unwrap().matches_text,
            Some(true)
        );
        let reverse = representative
            .spans
            .iter()
            .find(|s| s.sequence_id == id)
            .unwrap();
        assert_eq!(
            (forward.spans[0].doc_offset, forward.spans[0].length),
            (reverse.doc_offset, reverse.length)
        );
    }
    let drop = document(contaminated)?;
    assert!(drop.spans.is_empty());
    assert_eq!(
        drop.documents[0].end_stage.as_deref(),
        Some("decontaminate")
    );
    assert_eq!(
        drop.documents[0].decisions[1].reason.as_deref(),
        Some("contaminated")
    );

    let broken = root.join("broken");
    let span_path = packed.join("spans.parquet");
    File::options()
        .append(true)
        .open(span_path)?
        .write_all(b"changed")?;
    assert!(
        matches!(build(&broken), Err(LineageError::Chain(ChainError::DigestMismatch { file, .. })) if file == "spans.parquet")
    );
    assert!(!broken.exists(), "failed verification published a run");
    let manifest_path = packed.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path)?)?;
    manifest.as_object_mut().unwrap().remove("input_file");
    fs::write(manifest_path, serde_json::to_vec(&manifest)?)?;
    assert!(matches!(
        build(&broken),
        Err(LineageError::Chain(ChainError::Unpinned { .. }))
    ));
    assert!(!broken.exists(), "an unpinned chain published a run");
    Ok(())
}
