//! The ledger against an in-memory model of a chain: random documents,
//! stages that drop some of them, chunk packing, and one planted break. An
//! intact chain must conserve; a broken one must fail on exactly the planted
//! document or token.

use proptest::prelude::*;

use super::{ConservationError, DocumentProblem, End, Ledger, TokenProblem};

const EOS: u32 = 0;

/// Token `t` decodes to `t % 3 + 1` bytes; EOS to none.
fn token_bytes() -> Vec<u32> {
    (0..64)
        .map(|t| if t == EOS { 0 } else { t % 3 + 1 })
        .collect()
}

#[derive(Clone, Debug)]
struct Corpus {
    /// Each document's tokens (never EOS).
    docs: Vec<Vec<u32>>,
    /// The stage that drops each document, if any.
    drops: Vec<Option<u16>>,
    stages: u16,
    seq_len: usize,
}

/// One span: sequence, document, doc offset, seq offset, length.
type Span = (u64, usize, u32, u32, u32);

impl Corpus {
    fn survivors(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.docs.len()).filter(|&d| self.drops[d].is_none())
    }

    /// Concatenate survivors (each + EOS) and cut every `seq_len` tokens.
    fn pack(&self) -> (Vec<Vec<u32>>, Vec<Span>) {
        let mut sequences = vec![Vec::new()];
        let mut spans = Vec::new();
        for d in self.survivors() {
            let mut tokens = self.docs[d].clone();
            tokens.push(EOS);
            let mut offset = 0;
            while offset < tokens.len() {
                if sequences.last().unwrap().len() == self.seq_len {
                    sequences.push(Vec::new());
                }
                let index = (sequences.len() - 1) as u64;
                let sequence = sequences.last_mut().unwrap();
                let take = (self.seq_len - sequence.len()).min(tokens.len() - offset);
                spans.push((index, d, offset as u32, sequence.len() as u32, take as u32));
                sequence.extend_from_slice(&tokens[offset..offset + take]);
                offset += take;
            }
        }
        if sequences.last().unwrap().is_empty() {
            sequences.pop();
        }
        (sequences, spans)
    }
}

#[derive(Clone, Debug)]
enum Break {
    None,
    /// Leave out this document's decision in the stage it reached last.
    SkipDecision(usize),
    /// Leave out this survivor's tokens.
    DropTokens(usize),
    /// Leave out this span.
    RemoveSpan(usize),
    /// Change this token of this sequence.
    FlipToken(usize, usize),
}

fn name(stage: u16) -> String {
    format!("s{stage}")
}

fn doc_id(d: usize) -> String {
    format!("d{d}")
}

/// Drive a ledger through the corpus with one break applied.
fn drive(corpus: &Corpus, plant: &Break) -> Result<Vec<End>, ConservationError> {
    let mut ledger = Ledger::new((0..corpus.docs.len()).map(doc_id))?;
    for stage in 0..corpus.stages {
        let id = ledger.stage(&name(stage), false);
        for d in 0..corpus.docs.len() {
            if corpus.drops[d].is_some_and(|at| at < stage) {
                continue;
            }
            let last = corpus.drops[d].unwrap_or(corpus.stages - 1);
            if matches!(plant, Break::SkipDecision(skip) if *skip == d) && stage == last {
                continue;
            }
            let kept = corpus.drops[d] != Some(stage);
            ledger.decide(id, &doc_id(d), kept, (!kept).then_some("dup"), None)?;
        }
        ledger.close_stage(id)?;
    }
    let bytes = token_bytes();
    for (row, d) in corpus.survivors().enumerate() {
        let text: u64 = corpus.docs[d]
            .iter()
            .map(|&t| u64::from(bytes[t as usize]))
            .sum();
        ledger.tokenize_input(row as u64, &doc_id(d), text)?;
    }
    ledger.close_tokenize_input()?;
    let (mut sequences, spans) = corpus.pack();
    for (k, &(sequence, d, doc_offset, seq_offset, length)) in spans.iter().enumerate() {
        if matches!(plant, Break::RemoveSpan(remove) if *remove == k) {
            continue;
        }
        ledger.span(sequence, &doc_id(d), doc_offset, seq_offset, length)?;
    }
    if let Break::FlipToken(s, t) = *plant {
        sequences[s][t] += 1;
    }
    for (s, tokens) in sequences.iter().enumerate() {
        ledger.sequence(s as u64, tokens)?;
    }
    for d in corpus.survivors() {
        if matches!(plant, Break::DropTokens(drop) if *drop == d) {
            continue;
        }
        ledger.document(&doc_id(d), &corpus.docs[d], EOS, &bytes)?;
    }
    ledger.finish()?;
    // Byte ranges tile each document's text in token order.
    for d in corpus.survivors() {
        let mut spans: Vec<_> = ledger
            .spans
            .iter()
            .filter(|s| s.doc as usize == d)
            .collect();
        spans.sort_by_key(|s| s.doc_offset);
        let mut at = 0;
        for span in &spans {
            assert_eq!(span.byte_start, at, "byte ranges of d{d} have a gap");
            at = span.byte_end;
        }
        assert!(spans.last().unwrap().eos, "d{d}'s last span lacks EOS");
    }
    Ok(ledger.docs.iter().map(|doc| doc.end).collect())
}

/// What the model says `plant` must produce.
fn expected(corpus: &Corpus, plant: &Break) -> Result<Vec<End>, ConservationError> {
    let document = |d: usize, problem| ConservationError::Document {
        doc_id: doc_id(d),
        problem,
    };
    let (sequences, spans) = corpus.pack();
    match *plant {
        Break::None => Ok(corpus
            .drops
            .iter()
            .map(|drop| drop.map_or(End::Alive, End::Dropped))
            .collect()),
        Break::SkipDecision(d) => Err(document(
            d,
            DocumentProblem::Undecided {
                stage: name(corpus.drops[d].unwrap_or(corpus.stages - 1)),
            },
        )),
        Break::DropTokens(d) => Err(document(d, DocumentProblem::NotTokenized)),
        Break::RemoveSpan(k) => Err(ConservationError::Token {
            sequence_id: spans[k].0,
            offset: spans[k].3,
            problem: TokenProblem::Uncovered,
        }),
        Break::FlipToken(s, t) => {
            let span = spans
                .iter()
                .find(|span| span.0 == s as u64 && (span.3..span.3 + span.4).contains(&(t as u32)))
                .unwrap();
            let _ = sequences;
            Err(ConservationError::Token {
                sequence_id: span.0,
                offset: span.3,
                problem: TokenProblem::Mismatch {
                    doc_id: doc_id(span.1),
                },
            })
        }
    }
}

fn corpus() -> impl Strategy<Value = Corpus> {
    (1u16..4, 1usize..9, 1usize..12).prop_flat_map(|(stages, seq_len, n)| {
        (
            prop::collection::vec(prop::collection::vec(1u32..64, 0..20), n),
            prop::collection::vec(prop::option::weighted(0.3, 0..stages), n),
        )
            .prop_map(move |(docs, drops)| Corpus {
                docs,
                drops,
                stages,
                seq_len,
            })
    })
}

fn with_break() -> impl Strategy<Value = (Corpus, Break)> {
    corpus().prop_flat_map(|corpus| {
        let n = corpus.docs.len();
        let survivors: Vec<usize> = corpus.survivors().collect();
        let (sequences, spans) = corpus.pack();
        let mut options: Vec<BoxedStrategy<Break>> = vec![
            Just(Break::None).boxed(),
            (0..n).prop_map(Break::SkipDecision).boxed(),
        ];
        if !survivors.is_empty() {
            options.push(
                prop::sample::select(survivors)
                    .prop_map(Break::DropTokens)
                    .boxed(),
            );
            options.push((0..spans.len()).prop_map(Break::RemoveSpan).boxed());
            let shape: Vec<usize> = sequences.iter().map(Vec::len).collect();
            options.push(
                (0..shape.len())
                    .prop_flat_map(move |s| (Just(s), 0..shape[s]))
                    .prop_map(|(s, t)| Break::FlipToken(s, t))
                    .boxed(),
            );
        }
        (Just(corpus), prop::strategy::Union::new(options))
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn conserves_or_names_the_break((corpus, plant) in with_break()) {
        let actual = drive(&corpus, &plant);
        let expected = expected(&corpus, &plant);
        prop_assert_eq!(
            &actual, &expected,
            "corpus {:?}\nbreak {:?}\npack {:?}", corpus, plant, corpus.pack()
        );
    }
}

#[test]
fn a_document_ingested_twice_is_named() {
    let error = Ledger::new(["a".to_owned(), "b".to_owned(), "a".to_owned()]).err();
    assert_eq!(
        error,
        Some(ConservationError::Document {
            doc_id: "a".to_owned(),
            problem: DocumentProblem::Repeated {
                stage: "ingest".to_owned()
            },
        })
    );
}

#[test]
fn a_decision_after_a_drop_is_named() -> Result<(), ConservationError> {
    let mut ledger = Ledger::new(["a".to_owned()])?;
    let s0 = ledger.stage("exact", false);
    ledger.decide(s0, "a", false, Some("exact_duplicate"), Some("b"))?;
    let s1 = ledger.stage("quality", false);
    assert_eq!(
        ledger.decide(s1, "a", true, None, None),
        Err(ConservationError::Document {
            doc_id: "a".to_owned(),
            problem: DocumentProblem::Repeated {
                stage: "quality".to_owned()
            },
        })
    );
    Ok(())
}

#[test]
fn token_bytes_need_a_byte_level_tokenizer() {
    use serde_json::json;
    let check = |tokenizer: serde_json::Value, expected: Result<Vec<usize>, &str>| {
        let actual = super::token_bytes(&tokenizer);
        match (&actual, &expected) {
            (Ok(a), Ok(e)) => assert_eq!(
                a.iter().map(Vec::len).collect::<Vec<_>>(),
                *e,
                "{tokenizer}"
            ),
            (Err(a), Err(e)) => assert!(a.contains(e), "{a:?} lacks {e:?}"),
            _ => panic!("{tokenizer}: got {actual:?}, expected {expected:?}"),
        }
    };
    let bpe = |normalizer: serde_json::Value, decoder: &str, vocab: serde_json::Value| {
        json!({"normalizer": normalizer, "decoder": {"type": decoder},
               "model": {"type": "BPE", "vocab": vocab},
               "added_tokens": [{"id": 3, "content": "<|endoftext|>"}]})
    };
    // "Ġ" is the byte-level character for a space: one byte. "Ã©" is é: two.
    check(
        bpe(
            json!(null),
            "ByteLevel",
            json!({"a": 0, "Ġthe": 1, "Ã©": 2}),
        ),
        Ok(vec![1, 4, 2]),
    );
    check(
        bpe(json!({"type": "NFC"}), "ByteLevel", json!({"a": 0})),
        Err("normalizer"),
    );
    check(
        bpe(json!(null), "Metaspace", json!({"a": 0})),
        Err("not ByteLevel"),
    );
    check(
        bpe(json!(null), "ByteLevel", json!({"€": 0})),
        Err("not byte-level"),
    );
}
