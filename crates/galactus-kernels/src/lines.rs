//! Lines of document text, and cutting chosen lines out of it.
//!
//! A line is a nonblank run of text up to `\n` or `\r\n`, without the line
//! ending. Extractors such as trafilatura, which produced FineWeb, write one
//! paragraph per line, so line-level dedup (Llama 3) works on these units.

use std::ops::Range;

/// Byte ranges of the nonblank lines in `text`, in order, without line endings.
///
/// ```
/// use galactus_kernels::lines;
///
/// let text = "a\n \nb\r\n";
/// let found: Vec<&str> = lines(text).map(|range| &text[range]).collect();
/// assert_eq!(found, ["a", "b"]);
/// ```
pub fn lines(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let start = offset;
        offset += line.len();
        let body = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        (!body.trim().is_empty()).then(|| start..start + body.len())
    })
}

/// What [`cut_lines`] did to one document.
#[derive(Debug, PartialEq, Eq)]
pub enum Cut {
    /// No line was removed, including documents with no lines.
    Unchanged,
    /// Every line was removed.
    All {
        /// Lines removed.
        removed: u64,
    },
    /// Some lines were removed.
    Some {
        /// The remaining text.
        text: String,
        /// Lines removed.
        removed: u64,
    },
}

/// Remove the lines for which `remove` returns `true`.
///
/// `remove` is called once per line, in order. The result keeps the
/// document's leading and trailing whitespace, and each kept line after the
/// first keeps the separator that preceded it in the source. Every output byte
/// is a source byte, in source order, and no two kept lines run together.
/// `spans` is scratch space reused across calls.
///
/// # Errors
///
/// Returns the first error from `remove`.
///
/// ```
/// use galactus_kernels::{Cut, cut_lines};
///
/// let cut = cut_lines("Title\nShare this\nBody", &mut Vec::new(), |line| {
///     Ok::<_, ()>(line == "Share this")
/// });
/// assert_eq!(cut, Ok(Cut::Some { text: "Title\nBody".into(), removed: 1 }));
/// ```
pub fn cut_lines<E>(
    text: &str,
    spans: &mut Vec<(Range<usize>, bool)>,
    mut remove: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Cut, E> {
    spans.clear();
    let mut removed = 0;
    for span in lines(text) {
        let cut = remove(&text[span.clone()])?;
        removed += u64::from(cut);
        spans.push((span, cut));
    }
    let (Some(first), Some(last)) = (spans.first(), spans.last()) else {
        return Ok(Cut::Unchanged);
    };
    if removed == 0 {
        return Ok(Cut::Unchanged);
    }
    if removed == spans.len() as u64 {
        return Ok(Cut::All { removed });
    }
    let mut edited = String::with_capacity(text.len());
    edited.push_str(&text[..first.0.start]);
    let mut previous_end = 0;
    let mut kept_any = false;
    for (span, cut) in spans.iter() {
        if !cut {
            if kept_any {
                edited.push_str(&text[previous_end..span.start]);
            }
            edited.push_str(&text[span.clone()]);
            kept_any = true;
        }
        previous_end = span.end;
    }
    edited.push_str(&text[last.0.end..]);
    Ok(Cut::Some {
        text: edited,
        removed,
    })
}
