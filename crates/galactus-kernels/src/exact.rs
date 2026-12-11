use std::collections::HashMap;

use xxhash_rust::xxh3::xxh3_128;

/// The result of observing a document in source order.
#[derive(Debug, PartialEq, Eq)]
pub enum Observation<T> {
    /// This is the first occurrence of the text, and its position was recorded.
    First,
    /// The caller's lookup returned a byte-identical representative.
    Duplicate(T),
    /// The text is new, but the index has reached its configured entry limit.
    Full,
}

/// An exact deduplication index that stores positions rather than document bodies.
///
/// Supply documents in source order. A fingerprint points to candidates; only
/// the caller's byte comparison establishes equality. The limit is on distinct
/// texts, including distinct texts with colliding fingerprints.
///
/// ```
/// use galactus_kernels::{ExactIndex, Observation};
///
/// let rows = [b"first".as_slice(), b"first".as_slice(), b"other".as_slice()];
/// let mut index = ExactIndex::new(1);
/// let mut observe = |row: usize| index.observe(rows[row], row as u64, |previous| {
///     Ok::<_, std::convert::Infallible>(
///         (rows[previous as usize] == rows[row]).then_some(previous),
///     )
/// });
/// assert_eq!(observe(0), Ok(Observation::First));
/// assert_eq!(observe(1), Ok(Observation::Duplicate(0)));
/// assert_eq!(observe(2), Ok(Observation::Full));
/// ```
pub struct ExactIndex {
    first: HashMap<u128, u64>,
    collisions: HashMap<u128, Vec<u64>>,
    retained: usize,
    limit: usize,
}

impl ExactIndex {
    /// Create an empty index that will retain at most `limit` positions.
    pub fn new(limit: usize) -> Self {
        Self {
            first: HashMap::new(),
            collisions: HashMap::new(),
            retained: 0,
            limit,
        }
    }

    /// Observe a row. Call `lookup` only for an earlier position with the same fingerprint.
    ///
    /// The caller returns `Some` only for equal bytes and may include details
    /// about the representative in that value. A lookup error leaves the index
    /// unchanged.
    pub fn observe<T, E>(
        &mut self,
        text: &[u8],
        position: u64,
        lookup: impl FnMut(u64) -> Result<Option<T>, E>,
    ) -> Result<Observation<T>, E> {
        self.observe_hash(xxh3_128(text), position, lookup)
    }

    fn observe_hash<T, E>(
        &mut self,
        hash: u128,
        position: u64,
        mut lookup: impl FnMut(u64) -> Result<Option<T>, E>,
    ) -> Result<Observation<T>, E> {
        let first = self.first.get(&hash).copied();
        if let Some(first) = first {
            if let Some(value) = lookup(first)? {
                return Ok(Observation::Duplicate(value));
            }
            if let Some(collisions) = self.collisions.get(&hash) {
                for &candidate in collisions {
                    if let Some(value) = lookup(candidate)? {
                        return Ok(Observation::Duplicate(value));
                    }
                }
            }
        }
        if self.retained == self.limit {
            return Ok(Observation::Full);
        }
        if first.is_some() {
            self.collisions.entry(hash).or_default().push(position);
        } else {
            self.first.insert(hash, position);
        }
        self.retained += 1;
        Ok(Observation::First)
    }
}

#[cfg(test)]
mod tests {
    use super::{ExactIndex, Observation};
    use std::convert::Infallible;

    #[test]
    fn colliding_texts_keep_separate_representatives() {
        let texts = ["a", "b", "b", "a", "c"];
        let mut index = ExactIndex::new(2);
        let outcomes: Vec<_> = (0..texts.len())
            .map(|row| {
                index.observe_hash(0, row as u64, |previous| {
                    let candidate = usize::try_from(previous).unwrap();
                    Ok::<_, Infallible>((texts[row] == texts[candidate]).then_some(previous))
                })
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                Ok(Observation::First),
                Ok(Observation::First),
                Ok(Observation::Duplicate(1)),
                Ok(Observation::Duplicate(0)),
                Ok(Observation::Full),
            ]
        );
    }
}
