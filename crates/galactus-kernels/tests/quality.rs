//! Compare the quality evaluator to independent small-document models.

use galactus_kernels::quality::{Document, Measure, Rule};
use proptest::prelude::*;

fn repetition_model(lines: &[&str]) -> (u64, u64) {
    // The model compares each line with the entire prefix; no hash tables or
    // line splitting are needed to derive the expected counts.
    let mut repeated = 0;
    let mut characters = 0;
    for (index, line) in lines.iter().enumerate() {
        if lines[..index].contains(line) {
            repeated += 1;
            characters += line.chars().count() as u64;
        }
    }
    (repeated, characters)
}

fn check_lines(lines: &[&str]) {
    let text = lines.join("\n");
    let (repeated, characters) = repetition_model(lines);
    let document = Document::new(&text);
    let cases = [
        (Rule::DuplicateLines, repeated, lines.len() as u64),
        (
            Rule::DuplicateLineCharacters,
            characters,
            text.chars().count() as u64,
        ),
    ];
    for (rule, numerator, denominator) in cases {
        let expected = Some(Measure {
            numerator,
            denominator,
        });
        let actual = document.measure(rule);
        assert_eq!(
            actual, expected,
            "{rule:?} on {text:?}: expected {expected:?}, got {actual:?}"
        );
    }
}

#[test]
fn repetition_matches_all_short_two_line_alphabet_documents() {
    for size in 1..=6 {
        for mask in 0..(1 << size) {
            let lines: Vec<_> = (0..size)
                .map(|bit| if mask & (1 << bit) == 0 { "a" } else { "éβ" })
                .collect();
            check_lines(&lines);
        }
    }
    assert_eq!(
        Document::new("").measure(Rule::DuplicateLineCharacters),
        None
    );
}

proptest! {
    #[test]
    fn duplicate_line_scores_match_prefix_search(input in prop::collection::vec("[a-zéβ]{1,8}", 1..80)) {
        check_lines(&input.iter().map(String::as_str).collect::<Vec<_>>());
    }

    #[test]
    fn cutoffs_distinguish_equality_from_both_sides(scale in 1..1000_u64) {
        let denominator = 100 * scale;
        for (rule, percent, expected) in [
            (Rule::LinePunctuation, 12, [true, false, false]),
            (Rule::DuplicateLines, 30, [false, false, true]),
            (Rule::ShortLines, 67, [false, true, true]),
        ] {
            let at = percent * scale;
            let actual = [at - 1, at, at + 1].map(|numerator| rule.cutoff().rejects(Measure { numerator, denominator }));
            prop_assert_eq!(actual, expected, "{:?} at {}/{}", rule, at, denominator);
        }
    }
}
