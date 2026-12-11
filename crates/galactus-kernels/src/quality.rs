//! Versioned, within-document quality rules. Scoring never changes the text.

use std::cell::OnceCell;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::str::FromStr;

use unicode_properties::{GeneralCategoryGroup, UNICODE_VERSION, UnicodeGeneralCategory};

// Changing Unicode categories can change v1 decisions on the same input.
const _: () = assert!(matches!(UNICODE_VERSION, (18, 0, 0)));

/// An exact observed count or ratio. A count has denominator one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Measure {
    /// Count of matching items or characters.
    pub numerator: u64,
    /// Number of eligible items or characters.
    pub denominator: u64,
}

impl Measure {
    const fn new(numerator: usize, denominator: usize) -> Self {
        Self {
            numerator: numerator as u64,
            denominator: denominator as u64,
        }
    }

    fn defined(self) -> Option<Self> {
        (self.denominator != 0).then_some(self)
    }
}

/// The comparison that rejects a document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Comparison {
    /// Strict lower bound.
    Below,
    /// Strict upper bound.
    Above,
    /// Inclusive upper bound.
    AtLeast,
}

impl Comparison {
    /// Comparison as printed in a rule manifest.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Below => "<",
            Self::Above => ">",
            Self::AtLeast => ">=",
        }
    }
}

/// Exact cutoff and comparison for a versioned rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cutoff {
    /// Comparison that causes rejection.
    pub comparison: Comparison,
    /// Cutoff expressed as a count or ratio.
    pub value: Measure,
}

impl Cutoff {
    /// Whether an observed value crosses this cutoff, without rounding.
    pub fn rejects(self, measure: Measure) -> bool {
        let observed = u128::from(measure.numerator) * u128::from(self.value.denominator);
        let cutoff = u128::from(self.value.numerator) * u128::from(measure.denominator);
        measure.denominator != 0
            && match self.comparison {
                Comparison::Below => observed < cutoff,
                Comparison::Above => observed > cutoff,
                Comparison::AtLeast => observed >= cutoff,
            }
    }
}

macro_rules! rules {
    ($( $variant:ident => ($id:literal, $op:ident, $num:literal, $den:literal) ),+ $(,)?) => {
        /// A built-in rule, identified by a versioned, machine-readable name.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Rule {
            $(#[doc = $id] $variant),+
        }

        impl Rule {
            /// All available rules.
            pub const ALL: &[Self] = &[$(Self::$variant),+];

            /// Stable rule ID and rejection reason.
            pub const fn id(self) -> &'static str {
                match self { $( Self::$variant => $id ),+ }
            }

            /// The condition that causes this rule to reject.
            pub const fn cutoff(self) -> Cutoff {
                match self {
                    $( Self::$variant => Cutoff {
                        comparison: Comparison::$op,
                        value: Measure::new($num, $den),
                    } ),+
                }
            }
        }
    };
}

rules! {
    MinWords => ("min-words-v1", Below, 50, 1),
    MaxWords => ("max-words-v1", Above, 100_000, 1),
    MinWordLength => ("min-word-length-v1", Below, 3, 1),
    MaxWordLength => ("max-word-length-v1", Above, 10, 1),
    Hashes => ("hash-frac-v1", Above, 10, 100),
    Ellipses => ("ellipsis-frac-v1", Above, 10, 100),
    Bullets => ("bullet-line-frac-v1", Above, 90, 100),
    EndEllipses => ("ellipsis-line-frac-v1", Above, 30, 100),
    AlphaWords => ("alpha-word-frac-v1", Below, 80, 100),
    StopWords => ("min-stop-words-v1", Below, 2, 1),
    Empty => ("empty-text-v1", Below, 1, 1),
    DuplicateParagraphs => ("dup-para-frac-v1", Above, 30, 100),
    DuplicateParagraphCharacters => ("dup-para-char-frac-v1", Above, 20, 100),
    DuplicateLines => ("dup-line-frac-v1", Above, 30, 100),
    DuplicateLineCharacters => ("dup-line-char-frac-v1", Above, 20, 100),
    Top2 => ("top-2-gram-v1", Above, 20, 100),
    Top3 => ("top-3-gram-v1", Above, 18, 100),
    Top4 => ("top-4-gram-v1", Above, 16, 100),
    Duplicate5 => ("dup-5-gram-v1", Above, 15, 100),
    Duplicate6 => ("dup-6-gram-v1", Above, 14, 100),
    Duplicate7 => ("dup-7-gram-v1", Above, 13, 100),
    Duplicate8 => ("dup-8-gram-v1", Above, 12, 100),
    Duplicate9 => ("dup-9-gram-v1", Above, 11, 100),
    Duplicate10 => ("dup-10-gram-v1", Above, 10, 100),
    NonblankLines => ("fineweb-nonblank-lines-v1", Below, 1, 1),
    LinePunctuation => ("fineweb-line-punct-frac-v1", Below, 12, 100),
    ShortLines => ("fineweb-short-line-frac-v1", AtLeast, 67, 100),
    DuplicateNonblankLineCharacters => ("fineweb-dup-line-char-frac-v1", AtLeast, 10, 100),
}

/// The given string does not name a supported quality rule.
#[derive(Debug, Eq, PartialEq)]
pub struct UnknownRule(String);

impl fmt::Display for UnknownRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown quality rule {:?}", self.0)
    }
}

impl std::error::Error for UnknownRule {}

impl FromStr for Rule {
    type Err = UnknownRule;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|rule| rule.id() == id)
            .ok_or_else(|| UnknownRule(id.to_owned()))
    }
}

/// Gopher Appendix A's quality rules, in execution order.
pub const GOPHER_QUALITY: &[Rule] = &[
    Rule::MinWords,
    Rule::MaxWords,
    Rule::MinWordLength,
    Rule::MaxWordLength,
    Rule::Hashes,
    Rule::Ellipses,
    Rule::Bullets,
    Rule::EndEllipses,
    Rule::AlphaWords,
    Rule::StopWords,
];

/// Gopher Appendix A's repetition rules, in DataTrove order.
pub const GOPHER_REPETITION: &[Rule] = &[
    Rule::Empty,
    Rule::DuplicateParagraphs,
    Rule::DuplicateParagraphCharacters,
    Rule::DuplicateLines,
    Rule::DuplicateLineCharacters,
    Rule::Top2,
    Rule::Top3,
    Rule::Top4,
    Rule::Duplicate5,
    Rule::Duplicate6,
    Rule::Duplicate7,
    Rule::Duplicate8,
    Rule::Duplicate9,
    Rule::Duplicate10,
];

/// The FineWeb-specific rules in execution order.
pub const FINEWEB_QUALITY: &[Rule] = &[
    Rule::NonblankLines,
    Rule::LinePunctuation,
    Rule::ShortLines,
    Rule::DuplicateNonblankLineCharacters,
];

/// One document and its lazily computed, shared measurements.
pub struct Document<'a> {
    text: &'a str,
    chars: OnceCell<usize>,
    tokens: OnceCell<Vec<&'a str>>,
    words: OnceCell<WordCounts>,
    paragraphs: OnceCell<Repetition>,
    lines: OnceCell<Repetition>,
    formatted_lines: OnceCell<LineCounts>,
    fineweb: OnceCell<FineWebLines>,
    joined_tokens: OnceCell<JoinedTokens>,
}

impl<'a> Document<'a> {
    /// Prepare to score a document. Views and statistics are computed on demand.
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            chars: OnceCell::new(),
            tokens: OnceCell::new(),
            words: OnceCell::new(),
            paragraphs: OnceCell::new(),
            lines: OnceCell::new(),
            formatted_lines: OnceCell::new(),
            fineweb: OnceCell::new(),
            joined_tokens: OnceCell::new(),
        }
    }

    /// Observe a rule's count or fraction. An empty denominator is inapplicable.
    pub fn measure(&self, rule: Rule) -> Option<Measure> {
        let text = self.text;
        let value = match rule {
            Rule::MinWords | Rule::MaxWords => Measure::new(self.words().words, 1),
            Rule::MinWordLength | Rule::MaxWordLength => {
                let words = self.words();
                Measure::new(words.characters, words.words)
            }
            Rule::Hashes => Measure::new(
                text.bytes().filter(|&b| b == b'#').count(),
                self.tokens().len(),
            ),
            Rule::Ellipses => Measure::new(
                text.matches("...").count() + text.matches('…').count(),
                self.tokens().len(),
            ),
            Rule::Bullets => {
                Measure::new(self.formatted_lines().bullets, self.formatted_lines().total)
            }
            Rule::EndEllipses => Measure::new(
                self.formatted_lines().ellipses,
                self.formatted_lines().total,
            ),
            Rule::AlphaWords => Measure::new(self.words().alphabetic, self.tokens().len()),
            Rule::StopWords => Measure::new(self.words().stop_words.count_ones() as usize, 1),
            Rule::Empty => Measure::new(usize::from(!text.is_empty()), 1),
            Rule::DuplicateParagraphs => self.paragraphs().fraction(),
            Rule::DuplicateParagraphCharacters => {
                Measure::new(self.paragraphs().characters, self.chars())
            }
            Rule::DuplicateLines => self.lines().fraction(),
            Rule::DuplicateLineCharacters => Measure::new(self.lines().characters, self.chars()),
            Rule::Top2 => self.top(2),
            Rule::Top3 => self.top(3),
            Rule::Top4 => self.top(4),
            Rule::Duplicate5 => self.duplicate(5),
            Rule::Duplicate6 => self.duplicate(6),
            Rule::Duplicate7 => self.duplicate(7),
            Rule::Duplicate8 => self.duplicate(8),
            Rule::Duplicate9 => self.duplicate(9),
            Rule::Duplicate10 => self.duplicate(10),
            Rule::NonblankLines => Measure::new(self.fineweb().total, 1),
            Rule::LinePunctuation => Measure::new(self.fineweb().punctuated, self.fineweb().total),
            Rule::ShortLines => Measure::new(self.fineweb().short, self.fineweb().total),
            Rule::DuplicateNonblankLineCharacters => {
                let lines = self.fineweb();
                Measure::new(lines.duplicate_characters, lines.non_lf_characters)
            }
        };
        value.defined()
    }

    fn chars(&self) -> usize {
        *self.chars.get_or_init(|| self.text.chars().count())
    }

    fn tokens(&self) -> &[&'a str] {
        self.tokens.get_or_init(|| tokens(self.text))
    }

    fn words(&self) -> &WordCounts {
        self.words.get_or_init(|| WordCounts::count(self.tokens()))
    }

    fn lines(&self) -> &Repetition {
        self.lines
            .get_or_init(|| Repetition::count(split_repetition(self.text, 1)))
    }

    fn paragraphs(&self) -> &Repetition {
        self.paragraphs.get_or_init(|| {
            Repetition::count(split_repetition(self.text.trim_matches(is_space), 2))
        })
    }

    fn formatted_lines(&self) -> &LineCounts {
        self.formatted_lines
            .get_or_init(|| LineCounts::count(self.text))
    }

    fn fineweb(&self) -> &FineWebLines {
        self.fineweb.get_or_init(|| FineWebLines::count(self.text))
    }

    fn top(&self, n: usize) -> Measure {
        let mut occurrences: HashMap<&[&str], (usize, usize)> = HashMap::new();
        for (index, window) in self.tokens().windows(n).enumerate() {
            occurrences.entry(window).or_insert((0, index)).0 += 1;
        }
        let characters = occurrences
            .into_iter()
            .max_by_key(|(_, (count, index))| (*count, Reverse(*index)))
            .map_or(0, |(window, (count, _))| {
                let length = window
                    .iter()
                    .map(|token| token.chars().count())
                    .sum::<usize>()
                    + n
                    - 1;
                length * count
            });
        Measure::new(characters, self.chars())
    }

    fn duplicate(&self, n: usize) -> Measure {
        let joined = self
            .joined_tokens
            .get_or_init(|| JoinedTokens::new(self.tokens()));
        Measure::new(joined.repeated_characters(n), self.chars())
    }
}

fn is_space(c: char) -> bool {
    // Python's str.strip also treats these four information separators as whitespace.
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

fn tokens(text: &str) -> Vec<&str> {
    let mut output = Vec::new();
    let mut word_start = None;
    for (index, c) in text.char_indices() {
        if matches!(
            c.general_category_group(),
            GeneralCategoryGroup::Letter
                | GeneralCategoryGroup::Mark
                | GeneralCategoryGroup::Number
        ) {
            word_start.get_or_insert(index);
            continue;
        }
        if let Some(start) = word_start.take() {
            output.push(&text[start..index]);
        }
        if !is_space(c) {
            output.push(&text[index..index + c.len_utf8()]);
        }
    }
    if let Some(start) = word_start {
        output.push(&text[start..]);
    }
    output
}

// DataTrove's English quality filter uses PUNCTUATION_SET for word count
// and mean word length only; it counts all tokens for the other ratios.
fn is_symbol(c: char) -> bool {
    const PUNCTUATION: &str = concat!(
        "«´»–—’“”„…∶━►、〈〉《》「」【】％（），１：；～",
        "!.?։؝؞؟۔܀܁܂߹࠷࠹࠽࠾।॥၊။።፧፨᙮᜵᜶។៕៖៙៚᠃᠉᥄᥅᪨᪩᪪᪫᭚᭛᭞᭟᭽᭾᰻᰼᱾᱿",
        "‼‽⁇⁈⁉⸮⸼⹓⹔。꓿꘎꘏꛳꛷꡶꡷꣎꣏꤯꧈꧉꩝꩞꩟꫰꫱꯫﹒﹖﹗！．？｡𐩖𐩗𐽕𐽖𐽗𐽘𐽙𐾆𐾇𐾈𐾉",
        "𑁇𑁈𑂾𑂿𑃀𑃁𑅁𑅂𑅃𑇅𑇆𑇍𑇞𑇟𑈸𑈹𑈻𑈼𑊩𑑋𑑌𑗂𑗃𑗉𑗊𑗋𑗌𑗍𑗎𑗏𑗐𑗑𑗒𑗓𑗔",
        "𑗕𑗖𑗗𑙁𑙂𑜼𑜽𑜾𑥄𑥆𑩂𑩃𑪛𑪜𑱁𑱂𑻷𑻸𑽃𑽄𖩮𖩯𖫵𖬷𖬸𖭄𖺘𛲟𝪈",
    );
    if c.is_ascii() {
        c.is_ascii_punctuation() || matches!(c, '\0'..='\u{08}' | '\u{0b}'..='\u{1f}' | '\u{7f}')
    } else {
        matches!(c, '\u{80}'..='\u{9f}') || PUNCTUATION.contains(c)
    }
}

#[derive(Default)]
struct WordCounts {
    words: usize,
    characters: usize,
    alphabetic: usize,
    stop_words: u8,
}

impl WordCounts {
    fn count(tokens: &[&str]) -> Self {
        let mut counts = Self::default();
        let stop_words = ["the", "be", "to", "of", "and", "that", "have", "with"];
        for &token in tokens {
            let mut characters = 0;
            let mut word = false;
            let mut alphabetic = false;
            for c in token.chars() {
                characters += 1;
                alphabetic |= c.general_category_group() == GeneralCategoryGroup::Letter;
                word |= !is_symbol(c);
            }
            if word {
                counts.words += 1;
                counts.characters += characters;
            }
            counts.alphabetic += usize::from(alphabetic);
            if let Some(index) = stop_words.iter().position(|&word| word == token) {
                counts.stop_words |= 1 << index;
            }
        }
        counts
    }
}

fn split_repetition(text: &str, minimum: usize) -> impl Iterator<Item = &str> {
    let mut runs = text.match_indices('\n').map(|(index, _)| index).peekable();
    let mut start = Some(0);
    std::iter::from_fn(move || {
        while let Some(first) = runs.next() {
            let mut end = first + 1;
            while runs.next_if_eq(&end).is_some() {
                end += 1;
            }
            if end - first >= minimum {
                return Some(&text[start.replace(end)?..first]);
            }
        }
        Some(&text[start.take()?..])
    })
}

#[derive(Default)]
struct Repetition {
    total: usize,
    repeated: usize,
    characters: usize,
}

impl Repetition {
    fn count<'a>(pieces: impl Iterator<Item = &'a str>) -> Self {
        let mut counts = Self::default();
        let mut seen = HashSet::new();
        for piece in pieces {
            counts.total += 1;
            if !seen.insert(piece) {
                counts.repeated += 1;
                counts.characters += piece.chars().count();
            }
        }
        counts
    }

    fn fraction(&self) -> Measure {
        Measure::new(self.repeated, self.total)
    }
}

#[derive(Default)]
struct LineCounts {
    total: usize,
    bullets: usize,
    ellipses: usize,
}

impl LineCounts {
    fn count(text: &str) -> Self {
        let mut counts = Self::default();
        let mut chars = text.char_indices().peekable();
        let mut start = 0;
        while let Some((index, c)) = chars.next() {
            if matches!(
                c,
                '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}'
                    ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
            ) {
                counts.add(&text[start..index]);
                start = index + c.len_utf8();
                if c == '\r' && chars.next_if_eq(&(start, '\n')).is_some() {
                    start += 1;
                }
            }
        }
        if start < text.len() {
            counts.add(&text[start..]);
        }
        counts
    }

    fn add(&mut self, line: &str) {
        self.total += 1;
        self.bullets += usize::from(line.trim_start_matches(is_space).starts_with(['•', '-']));
        let end = line.trim_end_matches(is_space);
        self.ellipses += usize::from(end.ends_with("...") || end.ends_with('…'));
    }
}

#[derive(Default)]
struct FineWebLines {
    total: usize,
    punctuated: usize,
    short: usize,
    duplicate_characters: usize,
    non_lf_characters: usize,
}

impl FineWebLines {
    fn count(text: &str) -> Self {
        let mut counts = Self::default();
        let mut seen = HashSet::new();
        for line in text.split('\n') {
            let length = line.chars().count();
            counts.non_lf_characters += length;
            if line.chars().all(is_space) {
                continue;
            }
            counts.total += 1;
            counts.punctuated += usize::from(line.ends_with(['.', '?', '!']));
            counts.short += usize::from(length < 30);
            if !seen.insert(line) {
                counts.duplicate_characters += length;
            }
        }
        counts
    }
}

struct JoinedTokens {
    text: String,
    boundaries: Vec<(usize, usize)>,
}

impl JoinedTokens {
    fn new(tokens: &[&str]) -> Self {
        let mut text = String::new();
        let mut boundaries = Vec::with_capacity(tokens.len() + 1);
        boundaries.push((0, 0));
        let mut characters = 0;
        for token in tokens {
            text.push_str(token);
            characters += token.chars().count();
            boundaries.push((text.len(), characters));
        }
        Self { text, boundaries }
    }

    fn repeated_characters(&self, n: usize) -> usize {
        // The reference keys are concatenated without separators. Borrowing
        // from one compact buffer preserves that equality without allocating
        // a fresh string per window. A duplicate consumes n token positions.
        let mut seen = HashSet::new();
        let mut start = 0;
        let mut repeated = 0;
        while start + n < self.boundaries.len() {
            let (first, first_char) = self.boundaries[start];
            let (last, last_char) = self.boundaries[start + n];
            if seen.insert(&self.text[first..last]) {
                start += 1;
            } else {
                repeated += last_char - first_char;
                start += n;
            }
        }
        repeated
    }
}
