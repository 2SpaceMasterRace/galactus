"""Run twice, verify caching, and trace the first packed sequence."""

import json
from pathlib import Path

from galactus import ServiceClient
from galactus._convert import canonical
from galactus.lineage import LineageClient
from galactus.recipe import Recipe, execute_recipe


def main() -> None:
    """Run the deterministic reference pipeline twice and verify its outputs."""
    recipe = Recipe.model_validate_json(Path("examples/recipe.json").read_text())
    with ServiceClient(".demo", backend="reference") as service:
        first = execute_recipe(service, recipe)
        second = execute_recipe(service, recipe)
        if first != second:
            raise RuntimeError("repeat run changed the artifact identity")
        trace = LineageClient(service)
        sequence = trace.sequence(first, 0)
        decisions = trace.document(sequence.segments[0].doc_id, first.id)
        output = {
            "shards": first,
            "sequence": sequence,
            "lineage": decisions,
            "runs": trace.runs(first.id),
        }
        Path("evidence").mkdir(exist_ok=True)
        Path("evidence/demo.json").write_text(
            json.dumps(json.loads(canonical(output)), indent=2)
        )
        import logging

        logging.basicConfig(level=logging.INFO)
        logging.getLogger(__name__).info(
            "Verified repeat identity, %s sequences and %s lineage decisions",
            first.count,
            len(decisions),
        )


if __name__ == "__main__":
    main()
