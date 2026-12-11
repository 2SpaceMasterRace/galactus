//! A streaming reader for WARC 1.0/1.1 records, as Common Crawl writes them in
//! WARC (`.warc.gz`) and WET (`.warc.wet.gz`) files.
//!
//! Each record is a version line, `Name: value` headers, a blank line, then
//! exactly `Content-Length` bytes of block, followed by two CRLFs. The reader
//! keeps one line buffer and one block buffer and reuses both, so a record
//! costs no allocation after the largest block has been seen.

use std::io::{BufRead, BufReader, Read};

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

/// Where one WARC record sits in a gzip file: the compressed byte range of
/// the gzip member that holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) offset: u64,
    pub(crate) length: u64,
}

/// Reads a `.warc.gz` file one gzip member at a time, as Common Crawl writes
/// it: one record per member, so a record can be read back by seeking to its
/// member's offset (what warcio and the CC index do). A member holding more
/// than one record is refused, because its records would share one locator.
pub(crate) struct MemberReader<R> {
    input: Counting<R>,
}

/// A gzip member shared by several records cannot locate one of them.
#[derive(Debug)]
pub(crate) struct MultipleRecords(u64);

impl std::fmt::Display for MultipleRecords {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "gzip member at byte {} holds more than one WARC record",
            self.0
        )
    }
}

impl std::error::Error for MultipleRecords {}

impl<R: BufRead> MemberReader<R> {
    pub(crate) fn new(input: R) -> Self {
        Self {
            input: Counting {
                inner: input,
                position: 0,
            },
        }
    }

    /// Read the next record and its member. Returns `None` at a clean end.
    pub(crate) fn next_into(&mut self, record: &mut Record) -> Result<Option<Member>> {
        let offset = self.input.position;
        if self.input.fill_buf().context("read gzip input")?.is_empty() {
            return Ok(None);
        }
        {
            let decoder = flate2::bufread::GzDecoder::new(&mut self.input);
            let mut records = WarcReader::new(BufReader::new(decoder));
            let context = || format!("read gzip member at byte {offset}");
            ensure!(
                records.next_into(record).with_context(context)?,
                "gzip member at byte {offset} holds no WARC record"
            );
            // Consume the separators and check the gzip trailer. A second
            // header invalidates the locator without inflating its block.
            while records.read_line().with_context(context)? {
                if !records.line.trim_ascii().is_empty() {
                    return Err(MultipleRecords(offset).into());
                }
            }
        }
        Ok(Some(Member {
            offset,
            length: self.input.position - offset,
        }))
    }
}

/// Counts the bytes a `BufRead` consumer takes.
struct Counting<R> {
    inner: R,
    position: u64,
}

impl<R: BufRead> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.position += read as u64;
        Ok(read)
    }
}

impl<R: BufRead> BufRead for Counting<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.position += amount as u64;
        self.inner.consume(amount);
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use std::io::{BufReader, Write};

    use flate2::{Compression, write::GzEncoder};
    use proptest::prelude::*;

    use super::{Member, MemberReader, Record, WarcReader};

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

    #[test]
    fn gzip_locations_delimit_independently_readable_records() -> anyhow::Result<()> {
        let first = record("warcinfo", None, b"isPartOf: CC\r\n");
        let second = record(
            "conversion",
            Some("https://example.org/"),
            "zażółć".as_bytes(),
        );
        let compress = |bytes: &[u8]| -> std::io::Result<Vec<u8>> {
            let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
            gzip.write_all(bytes)?;
            gzip.finish()
        };
        let first_gzip = compress(&first)?;
        let second_gzip = compress(&second)?;
        let input = [first_gzip.as_slice(), second_gzip.as_slice()].concat();
        // The underlying buffer can read past the member, but its locator cannot.
        let mut reader = MemberReader::new(BufReader::new(input.as_slice()));
        let mut parsed = Record::default();
        let mut offset = 0;
        for (gzip, block) in [
            (&first_gzip, b"isPartOf: CC\r\n".as_slice()),
            (&second_gzip, "zażółć".as_bytes()),
        ] {
            let location = reader.next_into(&mut parsed)?;
            assert_eq!(
                location,
                Some(Member {
                    offset: offset as u64,
                    length: gzip.len() as u64
                }),
                "gzip member at byte {offset}"
            );
            assert_eq!(&parsed.block, block, "record at byte {offset}");
            let end = offset + gzip.len();
            let mut seeked = MemberReader::new(&input[offset..end]);
            assert!(seeked.next_into(&mut parsed)?.is_some());
            assert_eq!(&parsed.block, block, "record read from its gzip range");
            assert_eq!(seeked.next_into(&mut parsed)?, None);
            offset = end;
        }
        assert_eq!(reader.next_into(&mut parsed)?, None);

        let together = compress(&[first, second].concat())?;
        let error = MemberReader::new(together.as_slice())
            .next_into(&mut parsed)
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("holds more than one WARC record"),
            "{error:#}"
        );
        Ok(())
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
