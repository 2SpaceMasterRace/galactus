"""Validated external recipes and a complete, reproducible pipeline driver."""

from pathlib import Path
from typing import Literal

from pydantic import BaseModel, ConfigDict, Field

from galactus._convert import canonical
from galactus.client import ServiceClient
from galactus.ops import AlphaRatio, Scorer, WordCount
from galactus.types import BPEParams, MinHashParams, PackParams, ShardsRef, Source

__all__ = ["Recipe", "execute_recipe"]


class Recipe(BaseModel):
    """JSON recipe; paths are local and resolved relative to the invoking directory."""

    model_config = ConfigDict(extra="forbid", frozen=True, strict=True)
    source: str
    format: Literal["jsonl", "text", "html"] = "jsonl"
    name: str = "pipeline"
    min_words: int = Field(default=2, ge=0)
    min_alpha_ratio: float = Field(default=0.2, ge=0, le=1)
    benchmark_paths: tuple[str, ...] = ()
    ngram: int = Field(default=13, ge=1)
    vocab_size: int = Field(default=300, ge=258)
    max_train_bytes: int = Field(default=1_000_000, ge=1)
    sequence_length: int = Field(default=128, ge=1)
    seed: int = Field(default=0, ge=0)
    threshold: float = Field(default=0.8, gt=0, le=1)


def execute_recipe(service: ServiceClient, recipe: Recipe) -> ShardsRef:
    """Execute extract → dedup → score → select → decontaminate → mix → BPE → pack.

    Examples:
        An empty input produces zero packed sequences and a valid base tokenizer.
    """
    scorers: frozendict[str, Scorer] = frozendict(words=WordCount(), alpha=AlphaRatio())
    with service.run(recipe.name, frozendict(recipe=canonical(recipe.model_dump()))) as data:
        raw = data.ingest(Source(path=str(Path(recipe.source).resolve()), format=recipe.format))
        exact = data.exact_dedup(raw)
        unique = data.dedup(exact, MinHashParams(threshold=recipe.threshold, seed=recipe.seed))
        scored = data.score(unique, scorers)
        selected = data.select(
            scored, f"words >= {recipe.min_words} and alpha >= {recipe.min_alpha_ratio}"
        )
        clean = data.decontaminate(selected, recipe.benchmark_paths, recipe.ngram)
        mixed = data.mix((clean,), (1.0,), seed=recipe.seed)
        tokenizer = data.train_tokenizer(
            mixed, BPEParams(vocab_size=recipe.vocab_size, max_train_bytes=recipe.max_train_bytes)
        )
        return data.pack(
            mixed, tokenizer, PackParams(sequence_length=recipe.sequence_length)
        ).result()
