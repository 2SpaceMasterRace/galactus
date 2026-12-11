//! A streaming reader for WARC 1.0/1.1 records, as Common Crawl writes them in
//! WARC (`.warc.gz`) and WET (`.warc.wet.gz`) files.
//!
//! Each record is a version line, `Name: value` headers, a blank line, then
//! exactly `Content-Length` bytes of block, followed by two CRLFs. The reader
//! keeps one line buffer and one block buffer and reuses both, so a record
//! costs no allocation after the largest block has been seen.

use std::io::{BufRead, Read};

use anyhow::{Context, Result, bail, ensure};

/// Common Crawl truncates captured payloads at 1 MiB; WET text is smaller.
/// Larger blocks indicate a corrupt length, not a real record.
const MAX_BLOCK_BYTES: u64 = 64 * 1024 * 1024;
/// A header line longer than this indicates a missing line break.
const MAX_HEADER_LINE_BYTES: usize = 64 * 1024;

/// The headers Galactus keeps from one record, plus its block.
#[derive(Default)]
pub(crate) struct Record {
    pub(crate) warc_type: String,
    pub(crate) record_id: String,
    pub(crate) target_uri: Option<String>,
    pub(crate) date: Option<String>,
    pub(crate) content_type: Option<String>,
    /// `WARC-Identified-Content-Language`, written by Common Crawl in WET files.
    pub(crate) language: Option<String>,
    pub(crate) block: Vec<u8>,
}

impl Record {
    fn clear(&mut self) {
        self.warc_type.clear();
        self.record_id.clear();
        self.target_uri = None;
        self.date = None;
        self.content_type = None;
        self.language = None;
        self.block.clear();
    }

    /// The payload of an HTTP response block and its `Content-Type`, split at
    /// the first blank line. Content and transfer encodings are left as
    /// captured; decoding them is part of extraction.
    pub(crate) fn http_payload(&self) -> Option<(Option<&str>, &[u8])> {
        let end = find(&self.block, b"\r\n\r\n")?;
        let head = std::str::from_utf8(&self.block[..end]).ok()?;
        let content_type = head.lines().skip(1).find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-type")
                .then(|| value.trim())
        });
        Some((content_type, &self.block[end + 4..]))
    }
}

pub(crate) struct WarcReader<R> {
    input: R,
    line: Vec<u8>,
    records: u64,
}

impl<R: BufRead> WarcReader<R> {
    pub(crate) fn new(input: R) -> Self {
        Self {
            input,
            line: Vec::new(),
            records: 0,
        }
    }

    /// Read the next record into `record`. Returns `false` at a clean end of input.
    ///
    /// # Errors
    ///
    /// Fails on I/O errors, a missing version line or `Content-Length`, an
    /// implausible length, or input that ends inside a record.
    pub(crate) fn next_into(&mut self, record: &mut Record) -> Result<bool> {
        let index = self.records;
        let context = || format!("WARC record {index}");
        record.clear();
        // Records are separated by CRLF CRLF; skip blank lines before the version.
        loop {
            if !self.read_line().with_context(context)? {
                return Ok(false);
            }
            if !self.line.trim_ascii().is_empty() {
                break;
            }
        }
        ensure!(
            self.line.starts_with(b"WARC/"),
            "WARC record {index}: expected a WARC version line, got {:?}",
            String::from_utf8_lossy(&self.line[..self.line.len().min(40)])
        );
        let mut length = None;
        loop {
            ensure!(
                self.read_line().with_context(context)?,
                "WARC record {index}: input ends inside the headers"
            );
            let line = self.line.trim_ascii_end();
            if line.is_empty() {
                break;
            }
            let line = std::str::from_utf8(line)
                .with_context(|| format!("WARC record {index}: header is not UTF-8"))?;
            let Some((name, value)) = line.split_once(':') else {
                bail!("WARC record {index}: header without a colon: {line:?}");
            };
            let value = value.trim();
            match name.trim() {
                "WARC-Type" => value.clone_into(&mut record.warc_type),
                "WARC-Record-ID" => value.clone_into(&mut record.record_id),
                "WARC-Target-URI" => record.target_uri = Some(value.to_owned()),
                "WARC-Date" => record.date = Some(value.to_owned()),
                "Content-Type" => record.content_type = Some(value.to_owned()),
                "WARC-Identified-Content-Language" => record.language = Some(value.to_owned()),
                "Content-Length" => {
                    length = Some(value.parse::<u64>().with_context(|| {
                        format!("WARC record {index}: invalid Content-Length {value:?}")
                    })?);
                }
                _ => {}
            }
        }
        let length =
            length.with_context(|| format!("WARC record {index}: missing Content-Length"))?;
        ensure!(
            length <= MAX_BLOCK_BYTES,
            "WARC record {index}: Content-Length {length} exceeds {MAX_BLOCK_BYTES} bytes"
        );
        // `length` is at most 64 MiB, so it fits in usize.
        record.block.resize(usize::try_from(length)?, 0);
        self.input
            .read_exact(&mut record.block)
            .with_context(|| format!("WARC record {index}: input ends inside the block"))?;
        self.records += 1;
        Ok(true)
    }

    fn read_line(&mut self) -> Result<bool> {
        self.line.clear();
        let read = Read::take(&mut self.input, MAX_HEADER_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut self.line)?;
        ensure!(
            self.line.len() <= MAX_HEADER_LINE_BYTES,
            "header line exceeds {MAX_HEADER_LINE_BYTES} bytes"
        );
        Ok(read > 0)
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{Record, WarcReader};

    fn record(kind: &str, uri: Option<&str>, block: &[u8]) -> Vec<u8> {
        let mut out = format!("WARC/1.0\r\nWARC-Type: {kind}\r\nWARC-Record-ID: <urn:uuid:x>\r\n");
        if let Some(uri) = uri {
            out.push_str(&format!("WARC-Target-URI: {uri}\r\n"));
        }
        out.push_str(&format!("Content-Length: {}\r\n\r\n", block.len()));
        let mut out = out.into_bytes();
        out.extend_from_slice(block);
        out.extend_from_slice(b"\r\n\r\n");
        out
    }

    /// A record's type, URI and block.
    type Parsed<'a> = (&'a str, Option<&'a str>, &'a [u8]);

    /// Parse `input` and compare each record's type, URI and block, or the error.
    fn check(input: &[u8], expected: Result<Vec<Parsed>, &str>) {
        let mut reader = WarcReader::new(input);
        let mut record = Record::default();
        let mut actual = Vec::new();
        let result = loop {
            match reader.next_into(&mut record) {
                Ok(true) => actual.push((
                    record.warc_type.clone(),
                    record.target_uri.clone(),
                    record.block.clone(),
                )),
                Ok(false) => break Ok(actual),
                Err(error) => break Err(format!("{error:#}")),
            }
        };
        match (result, expected) {
            (Ok(actual), Ok(expected)) => {
                let expected: Vec<_> = expected
                    .into_iter()
                    .map(|(k, u, b)| (k.to_owned(), u.map(str::to_owned), b.to_vec()))
                    .collect();
                assert_eq!(
                    actual,
                    expected,
                    "input {:?}",
                    String::from_utf8_lossy(input)
                );
            }
            (Err(actual), Err(expected)) => {
                assert!(actual.contains(expected), "{actual:?} lacks {expected:?}");
            }
            (actual, expected) => panic!("got {actual:?}, expected {expected:?}"),
        }
    }

    #[test]
    fn parses_records_and_reports_corruption() {
        let info = record("warcinfo", None, b"isPartOf: CC\r\n");
        let text = record("conversion", Some("http://a/"), "zażółć\nline".as_bytes());
        check(b"", Ok(vec![]));
        check(b"\r\n\r\n", Ok(vec![]));
        check(
            &[info.clone(), text.clone()].concat(),
            Ok(vec![
                ("warcinfo", None, b"isPartOf: CC\r\n"),
                ("conversion", Some("http://a/"), "zażółć\nline".as_bytes()),
            ]),
        );
        check(&text[..text.len() - 8], Err("input ends inside the block"));
        check(b"HTTP/1.1 200 OK\r\n", Err("expected a WARC version line"));
        check(
            b"WARC/1.0\r\nWARC-Type: x\r\n\r\n",
            Err("missing Content-Length"),
        );
        check(
            b"WARC/1.0\r\nContent-Length: -1\r\n\r\n",
            Err("invalid Content-Length"),
        );
        check(
            b"WARC/1.0\r\nWARC-Type: x\r\n",
            Err("ends inside the headers"),
        );
        check(
            &[info, b"WARC/1.0\r\nbroken\r\n".to_vec()].concat(),
            Err("WARC record 1: header without a colon"),
        );
    }

    #[test]
    fn splits_http_payload() {
        let mut record = Record {
            block: b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nX: y\r\n\r\n<p>hi</p>"
                .to_vec(),
            ..Record::default()
        };
        assert_eq!(
            record.http_payload(),
            Some((Some("text/html; charset=utf-8"), b"<p>hi</p>".as_slice()))
        );
        record.block = b"no blank line".to_vec();
        assert_eq!(record.http_payload(), None);
    }

    proptest! {
        /// Any sequence of records written in the documented layout reads back unchanged.
        #[test]
        fn round_trips(records in prop::collection::vec(
            (prop::sample::select(vec!["conversion", "response", "request"]),
             prop::option::of("[a-z:/.]{1,12}"),
             prop::collection::vec(any::<u8>(), 0..64)),
            0..8,
        )) {
            let input: Vec<u8> = records.iter()
                .flat_map(|(k, u, b)| record(k, u.as_deref(), b))
                .collect();
            let mut reader = WarcReader::new(input.as_slice());
            let mut record = Record::default();
            for (kind, uri, block) in &records {
                prop_assert!(reader.next_into(&mut record).unwrap());
                prop_assert_eq!(&record.warc_type, kind);
                prop_assert_eq!(&record.target_uri, uri);
                prop_assert_eq!(&record.block, block);
            }
            prop_assert!(!reader.next_into(&mut record).unwrap());
        }
    }
}
