"""Strict external recipe models, separate from pipeline execution."""

from typing import Literal

from pydantic import BaseModel, ConfigDict, Field

__all__ = ["Recipe"]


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
