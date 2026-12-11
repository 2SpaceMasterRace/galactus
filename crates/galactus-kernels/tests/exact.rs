//! Compare exact dedup decisions with a linear scan of previously retained text.

use std::convert::Infallible;

use galactus_kernels::{ExactIndex, Observation};
use proptest::prelude::*;

proptest! {
    #[test]
    fn matches_first_occurrence_at_and_beyond_capacity(
        random_texts in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..=320), 6),
        keys in prop::collection::vec(0_usize..12, 0..128),
        limit in 0_usize..=12,
    ) {
        let alphabet: Vec<_> = ["", "a", "A", "a ", "é", "e\u{301}"]
            .into_iter()
            .map(str::as_bytes)
            .chain(random_texts.iter().map(Vec::as_slice))
            .collect();
        let texts: Vec<_> = keys.into_iter().map(|key| alphabet[key]).collect();
        let mut index = ExactIndex::new(limit);
        let mut kept: Vec<usize> = Vec::new();

        for (row, &text) in texts.iter().enumerate() {
            let expected = if let Some(&first) = kept.iter().find(|&&position| texts[position] == text) {
                Observation::Duplicate(first)
            } else if kept.len() == limit {
                Observation::Full
            } else {
                kept.push(row);
                Observation::First
            };
            let actual = index.observe(text, row as u64, |position| {
                let candidate = usize::try_from(position).unwrap();
                Ok::<_, Infallible>((texts[candidate] == text).then_some(candidate))
            }).unwrap();
            prop_assert_eq!(actual, expected, "row {} with entry limit {}", row, limit);
        }
    }
}
