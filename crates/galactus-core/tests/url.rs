//! Keep the newest copy of each URL, through a real run directory.

mod common;

use std::num::NonZeroUsize;

use anyhow::Result;
use common::{Row, kept, read, strings, write_run};
use galactus_core::{UrlOptions, url_dedup};

fn row<'a>(url: Option<&'a str>, date: Option<&'a str>) -> Row<'a> {
    Row {
        text: "t",
        url,
        date,
    }
}

/// Compare each row's representative: `None` keeps it, `Some(i)` drops it in
/// favour of row `i`. Batch sizes 1, 2 and 256 must agree.
fn check(rows: &[Row], expected: &[Option<usize>]) -> Result<()> {
    for batch_rows in [1, 2, 256] {
        let temp = tempfile::tempdir()?;
        let input = temp.path().join("input");
        write_run(&input, rows)?;
        let options = UrlOptions {
            batch_rows: NonZeroUsize::new(batch_rows).unwrap(),
        };
        let (run, stats) = url_dedup(&input, &temp.path().join("out"), options, |_| {})?;
        let decisions = read(&run.join("decisions.parquet"))?;
        let actual: Vec<Option<String>> = strings(&decisions, "representative_doc_id");
        let expected_ids: Vec<Option<String>> = expected
            .iter()
            .map(|r| r.map(|i| format!("d{i}")))
            .collect();
        let input: Vec<_> = rows.iter().map(|r| (r.url, r.date)).collect();
        assert_eq!(
            actual, expected_ids,
            "input {input:?}, batch rows {batch_rows}"
        );
        let keep: Vec<bool> = expected.iter().map(Option::is_none).collect();
        assert_eq!(kept(&decisions), keep);
        let documents = read(&run.join("documents.parquet"))?;
        let kept_ids: Vec<Option<String>> = (0..rows.len())
            .filter(|&i| expected[i].is_none())
            .map(|i| Some(format!("d{i}")))
            .collect();
        assert_eq!(strings(&documents, "doc_id"), kept_ids);
        assert_eq!(
            stats.rows.rows_dropped,
            expected.iter().flatten().count() as u64
        );
    }
    Ok(())
}

const DAY1: Option<&str> = Some("2024-11-01T00:00:00Z");
const DAY2: Option<&str> = Some("2024-12-01T00:00:00Z");
const DAY2_LATER: Option<&str> = Some("2024-12-01T00:00:00.5Z");

#[test]
fn keeps_the_newest_copy() -> Result<()> {
    let a = Some("http://a/");
    let b = Some("http://b/");
    check(&[], &[])?;
    check(&[row(a, DAY1)], &[None])?;
    // Newer later row wins; newer earlier row wins.
    check(&[row(a, DAY1), row(a, DAY2)], &[Some(1), None])?;
    check(&[row(a, DAY2), row(a, DAY1)], &[None, Some(0)])?;
    // Ties keep the first, including fractional seconds, which are ignored.
    check(&[row(a, DAY2), row(a, DAY2_LATER)], &[None, Some(0)])?;
    // A dated copy beats an undated one; undated copies keep the first.
    check(&[row(a, None), row(a, DAY1)], &[Some(1), None])?;
    check(&[row(a, None), row(a, None)], &[None, Some(0)])?;
    // URLs are independent; missing and empty URLs are always kept.
    check(
        &[
            row(a, DAY1),
            row(b, DAY1),
            row(None, DAY1),
            row(Some(""), DAY1),
            row(None, DAY1),
            row(b, DAY2),
            row(a, DAY1),
        ],
        &[None, Some(5), None, None, None, None, Some(0)],
    )
}

#[test]
fn rejects_a_bad_date_without_publishing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    write_run(&input, &[row(Some("u"), Some("01/12/2024"))])?;
    let out = temp.path().join("out");
    let error = url_dedup(&input, &out, UrlOptions::default(), |_| {}).unwrap_err();
    assert!(
        format!("{error:#}").contains("date \"01/12/2024\" at document row 0"),
        "{error:#}"
    );
    assert!(
        !out.exists()
            || std::fs::read_dir(&out)?.all(|run| !run
                .unwrap()
                .path()
                .join("manifest.json")
                .exists())
    );
    Ok(())
}
