//! Local, synchronous stages for the Galactus data pipeline.

#![forbid(unsafe_code)]

mod bloom;
pub mod cache;
mod decontaminate;
mod document_run;
mod exact;
mod filter_stage;
mod ingest;
mod line_dedup;
mod lineage;
mod minhash;
mod output;
mod pack;
mod quality;
mod tokenize;
mod trace;
mod url_dedup;
mod warc;

pub use bloom::{BloomAudit, BloomOptions, BloomProgress, BloomStats, bloom_dedup};
pub use cache::{CacheInfo, cache_list, cache_prune};
pub use decontaminate::{
    Benchmark, DecontaminateError, DecontaminateOptions, DecontaminateProgress, DecontaminateStats,
    MatchExample, SplitCounts, decontaminate,
};
pub use exact::{ExactOptions, ExactProgress, ExactStats, exact_dedup};
pub use galactus_kernels::quality::Rule;
pub use ingest::{IngestOptions, IngestProgress, IngestStats, ingest, ingest_shards};
pub use line_dedup::{LinesOptions, LinesProgress, LinesStats, line_dedup};
pub use lineage::{
    ChainError, ConservationError, DocumentProblem, LineageError, LineageOptions, LineagePhase,
    LineageProgress, LineageStats, TokenProblem, lineage,
};
pub use minhash::{
    MinhashCluster, MinhashOptions, MinhashPair, MinhashPhase, MinhashProgress, MinhashStats,
    minhash_dedup,
};
pub use pack::{PackError, PackOptions, PackPhase, PackProgress, PackStats, PackStrategy, pack};
pub use quality::{
    QualityError, QualityOptions, QualityProgress, QualitySelection, QualityStats, RuleCounts,
    RuleSelectionError, quality_filter,
};
pub use tokenize::{
    END_OF_TEXT, SPLIT_PATTERN, TokenizeError, TokenizeOptions, TokenizePhase, TokenizeProgress,
    TokenizeStats, tokenize,
};
pub use trace::{
    DecisionTrace, DocumentTrace, SourceTrace, SpanTrace, Trace, TraceError, TraceIo, TraceOptions,
    TraceTarget, trace,
};
pub use url_dedup::{UrlOptions, UrlProgress, UrlStats, url_dedup};
