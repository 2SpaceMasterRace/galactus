"""Validated external recipes and a complete, reproducible pipeline driver."""

from pathlib import Path

from galactus._convert import canonical
from galactus.client import ServiceClient
from galactus.ops import AlphaRatio, Scorer, WordCount
from galactus.recipes import Recipe
from galactus.types import BPEParams, MinHashParams, PackParams, ShardsRef, Source

__all__ = ["Recipe", "execute_recipe"]


def execute_recipe(service: ServiceClient, recipe: Recipe) -> ShardsRef:
    """Execute extract → dedup → score → select → decontaminate → mix → BPE → pack.

    Examples:
        An empty input produces zero packed sequences and a valid base tokenizer.
    """
    scorers: frozendict[str, Scorer] = frozendict(words=WordCount(), alpha=AlphaRatio())
    with service.run(
        recipe.name, frozendict(recipe=canonical(recipe.model_dump()))
    ) as data:
        raw = data.ingest(
            Source(path=str(Path(recipe.source).resolve()), format=recipe.format)
        )
        exact = data.exact_dedup(raw)
        unique = data.dedup(
            exact, MinHashParams(threshold=recipe.threshold, seed=recipe.seed)
        )
        scored = data.score(unique, scorers)
        selected = data.select(
            scored, f"words >= {recipe.min_words} and alpha >= {recipe.min_alpha_ratio}"
        )
        clean = data.decontaminate(selected, recipe.benchmark_paths, recipe.ngram)
        mixed = data.mix((clean,), (1.0,), seed=recipe.seed)
        tokenizer = data.train_tokenizer(
            mixed,
            BPEParams(
                vocab_size=recipe.vocab_size, max_train_bytes=recipe.max_train_bytes
            ),
        )
        return data.pack(
            mixed, tokenizer, PackParams(sequence_length=recipe.sequence_length)
        ).result()
