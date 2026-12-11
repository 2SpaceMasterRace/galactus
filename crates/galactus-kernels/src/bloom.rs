//! A split-block Bloom filter with a fixed byte budget.
//!
//! # Trade-offs
//!
//! - **One cache line per key.** The hash picks one 32-byte block and sets one
//!   bit in each of its eight words, so a lookup touches one memory location
//!   instead of k scattered ones. The price is a slightly higher false-positive
//!   rate than a classic Bloom filter with the same bits per key, because keys
//!   do not spread evenly across blocks. The layout is the one Parquet
//!   specifies for its split-block filters; the hash here is xxh3-64, so the
//!   bits are not interchangeable with Parquet files.
//! - **Memory is fixed; accuracy is not.** The bit array is allocated once and
//!   never grows. Inserting more keys raises the false-positive rate instead
//!   of the memory, and [`BloomFilter::estimated_false_positive_rate`] reports
//!   where the filter stands.
//! - **No false negatives.** A key that was inserted always reports present.
//!   A key that was never inserted may also report present.
//! - **Deterministic.** The hash has a fixed seed, so the same keys in the
//!   same order produce the same answers on every machine and every run.

use std::collections::TryReserveError;
use std::fmt;
use std::num::NonZeroUsize;

use xxhash_rust::xxh3::xxh3_64;

/// Bytes in one block: eight 32-bit words, half of a 64-byte cache line.
pub const BLOCK_BYTES: usize = size_of::<Block>();

type Block = [u32; 8];

/// Odd multipliers from the Parquet split-block specification. Each maps the
/// low 32 hash bits to one of the 32 bit positions in its own word.
const SALT: Block = [
    0x47b6_137b,
    0x4497_4d91,
    0x8824_ad5b,
    0xa2b7_289d,
    0x7054_95c7,
    0x2df1_424b,
    0x9efc_4947,
    0x5c6b_fb31,
];

/// Block indices come from the high 32 hash bits, which caps the filter at
/// `u32::MAX` blocks (just under 128 GiB).
const MAX_BLOCKS: usize = u32::MAX as usize;

/// A Bloom filter whose bit array never grows after construction.
///
/// ```
/// use galactus_kernels::BloomFilter;
///
/// let mut filter = BloomFilter::new(4096.try_into().unwrap())?;
/// assert!(!filter.check_and_insert(b"first"));
/// assert!(filter.check_and_insert(b"first"));
/// assert!(filter.contains(b"first"));
///
/// // One block saturates quickly: after enough keys, every key reports
/// // present, including ones that were never inserted.
/// let mut tiny = BloomFilter::new(32.try_into().unwrap())?;
/// for key in 0_u32..1_000 {
///     tiny.check_and_insert(&key.to_le_bytes());
/// }
/// assert!(tiny.contains(b"never inserted"));
/// assert_eq!(tiny.estimated_false_positive_rate(), 1.0);
/// # Ok::<(), galactus_kernels::BloomError>(())
/// ```
pub struct BloomFilter {
    blocks: Vec<Block>,
}

/// Why a filter could not be allocated.
#[derive(Debug)]
pub enum BloomError {
    /// The budget is smaller than one block or larger than the indexable maximum.
    Size {
        /// The requested budget, in bytes.
        bytes: usize,
    },
    /// The allocator could not reserve the bit array.
    Allocation(TryReserveError),
}

impl fmt::Display for BloomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Size { bytes } => write!(
                f,
                "Bloom filter size must be between {BLOCK_BYTES} bytes and 128 GiB, got {bytes} bytes"
            ),
            Self::Allocation(error) => write!(f, "allocate Bloom filter: {error}"),
        }
    }
}

impl std::error::Error for BloomError {}

impl BloomFilter {
    /// Allocate a zeroed filter of `bytes`, rounded down to whole 32-byte blocks.
    ///
    /// # Errors
    ///
    /// Fails if `bytes` is under one block or over the indexable maximum, or
    /// if the allocation fails.
    pub fn new(bytes: NonZeroUsize) -> Result<Self, BloomError> {
        let count = bytes.get() / BLOCK_BYTES;
        if count == 0 || count > MAX_BLOCKS {
            return Err(BloomError::Size { bytes: bytes.get() });
        }
        let mut blocks = Vec::new();
        blocks
            .try_reserve_exact(count)
            .map_err(BloomError::Allocation)?;
        blocks.resize(count, [0; 8]);
        Ok(Self { blocks })
    }

    /// Return whether the key was probably present, then insert it.
    ///
    /// `false` means the key was definitely absent before this call.
    pub fn check_and_insert(&mut self, key: &[u8]) -> bool {
        let (index, mask) = self.locate(key);
        let block = &mut self.blocks[index];
        let mut present = true;
        for (word, bit) in block.iter_mut().zip(mask) {
            present &= *word & bit != 0;
            *word |= bit;
        }
        present
    }

    /// Return whether the key was probably inserted, without inserting it.
    pub fn contains(&self, key: &[u8]) -> bool {
        let (index, mask) = self.locate(key);
        self.blocks[index]
            .iter()
            .zip(mask)
            .all(|(word, bit)| word & bit != 0)
    }

    /// Size of the bit array in bytes, excluding the struct itself.
    pub fn bytes(&self) -> usize {
        self.blocks.len() * BLOCK_BYTES
    }

    /// Fraction of bits set. Scans the whole array.
    pub fn occupancy(&self) -> f64 {
        let set: u64 = self
            .blocks
            .iter()
            .flatten()
            .map(|word| u64::from(word.count_ones()))
            .sum();
        set as f64 / (self.bytes() as f64 * 8.0)
    }

    /// Chance that a key never inserted reports present, given the bits set now.
    ///
    /// A new key lands in a uniformly random block and needs one specific bit
    /// in each of its eight words, so the rate is the mean over blocks of the
    /// product of each word's fill. Scans the whole array.
    pub fn estimated_false_positive_rate(&self) -> f64 {
        let sum: f64 = self
            .blocks
            .iter()
            .map(|block| {
                block
                    .iter()
                    .map(|word| f64::from(word.count_ones()) / 32.0)
                    .product::<f64>()
            })
            .sum();
        sum / self.blocks.len() as f64
    }

    fn locate(&self, key: &[u8]) -> (usize, Block) {
        let hash = xxh3_64(key);
        // Multiply-shift maps the high half uniformly onto 0..len without a
        // division. `len <= u32::MAX`, so the product fits in u64 and the
        // result is below `len`.
        let index = ((hash >> 32) * self.blocks.len() as u64) >> 32;
        // The low half chooses the bits, independently of the block.
        #[allow(clippy::cast_possible_truncation)]
        let low = hash as u32;
        #[allow(clippy::cast_possible_truncation)]
        let index = index as usize;
        (index, SALT.map(|salt| 1 << (low.wrapping_mul(salt) >> 27)))
    }
}
