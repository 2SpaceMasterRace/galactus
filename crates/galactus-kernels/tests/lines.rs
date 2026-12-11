//! Line splitting and cutting against hand cases and a construction model.

use std::collections::HashSet;
use std::convert::Infallible;

use galactus_kernels::{Cut, cut_lines};
use proptest::prelude::*;

/// Cut every line that is in `remove` and compare the remaining text, or
/// `None` when every line went.
fn check(remove: &[&str], text: &str, expected: Option<&str>) {
    let remove: HashSet<&str> = remove.iter().copied().collect();
    let cut = cut_lines(text, &mut Vec::new(), |line| {
        Ok::<_, Infallible>(remove.contains(line))
    })
    .unwrap();
    let actual = match cut {
        Cut::Unchanged => Some(text.to_owned()),
        Cut::All { .. } => None,
        Cut::Some { text, .. } => Some(text),
    };
    assert_eq!(actual.as_deref(), expected, "input {text:?}");
}

#[test]
fn cuts_keep_source_separators() {
    check(&[], "", Some(""));
    check(&["x"], "  \n\n ", Some("  \n\n "));
    check(&["a"], "a", None);
    check(&["a"], "a\n\na", None);
    check(&["b"], "a\n\nb\n\n\nc", Some("a\n\n\nc"));
    check(&["a"], "\na\n\nb\n", Some("\nb\n"));
    check(&["c"], "a\r\n\r\nb\r\n\r\nc\r\n", Some("a\r\n\r\nb\r\n"));
    check(&["x"], "a\n \t\nx\nb", Some("a\nb"));
    check(&["x", "y"], "w\n\nx\ny\n\nz", Some("w\n\nz"));
    check(
        &["Share this"],
        "Title\nBody\nShare this\nMore",
        Some("Title\nBody\nMore"),
    );
    check(&["a", "c"], "a\n\nb\n\nc\n\nd", Some("b\n\nd"));
    check(&["a "], "a \na", Some("a"));
}

fn line() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["a", "b", "a b", " c", "a\t"]).prop_map(str::to_owned)
}

proptest! {
    /// Model: build each document from known lines and separators, remove a
    /// known set, and rebuild the expected text from the kept lines.
    #[test]
    fn matches_construction_model(
        leading in prop::sample::select(vec!["", "\n", " \n"]),
        parts in prop::collection::vec(
            (line(), prop::sample::select(vec!["\n", "\n\n", "\n \n", "\r\n"])),
            0..6,
        ),
        trailing in prop::sample::select(vec!["", "\n", "\n\n"]),
        remove in prop::collection::hash_set(line(), 0..4),
    ) {
        let mut text = leading.to_owned();
        for (index, (line, _)) in parts.iter().enumerate() {
            if index > 0 {
                text.push_str(parts[index - 1].1);
            }
            text.push_str(line);
        }
        text.push_str(trailing);

        let kept: Vec<usize> = (0..parts.len()).filter(|&i| !remove.contains(&parts[i].0)).collect();
        let expected = if kept.len() == parts.len() {
            Some(text.clone())
        } else if kept.is_empty() {
            None
        } else {
            let mut out = leading.to_owned();
            for (position, &index) in kept.iter().enumerate() {
                if position > 0 {
                    out.push_str(parts[index - 1].1);
                }
                out.push_str(&parts[index].0);
            }
            out.push_str(trailing);
            Some(out)
        };
        let cut = cut_lines(&text, &mut Vec::new(), |line| {
            Ok::<_, Infallible>(remove.contains(line))
        })
        .unwrap();
        let actual = match cut {
            Cut::Unchanged => Some(text.clone()),
            Cut::All { .. } => None,
            Cut::Some { text, .. } => Some(text),
        };
        prop_assert_eq!(actual, expected, "input {:?}", text);
    }
}
