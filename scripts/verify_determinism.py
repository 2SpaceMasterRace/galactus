"""Recompute a recipe in fresh stores and check the outputs are byte-identical.

Each run uses its own empty store and its own process with a different
PYTHONHASHSEED, so nothing is reused from a cache and hash-order effects would
show up as differences.
"""

import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

_CHILD = """
import hashlib, json, sys
from pathlib import Path
from galactus import ServiceClient
from galactus.recipe import Recipe, execute_recipe
recipe = Recipe.model_validate_json(Path(sys.argv[1]).read_text())
root = Path(sys.argv[2])
with ServiceClient(root, backend="reference") as service:
    shards = execute_recipe(service, recipe)
files = sorted(root.rglob("*.parquet"))
digest = hashlib.sha256()
for path in files:
    digest.update(path.read_bytes())
print(json.dumps({"shards_id": shards.id, "sequences": shards.count,
                  "parquet_files": len(files), "parquet_sha256": digest.hexdigest()}))
"""


def main() -> None:
    """Run the recipe several times from scratch and compare the results."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--recipe", type=Path, default=Path("examples/recipe.json"))
    parser.add_argument("--runs", type=int, default=3)
    args = parser.parse_args()
    if args.runs < 2:
        raise SystemExit("--runs must be at least 2")
    results = []
    with TemporaryDirectory(prefix="galactus-determinism-") as temp:
        for run in range(1, args.runs + 1):
            env = {**os.environ, "PYTHONHASHSEED": str(run)}
            store = Path(temp) / f"store{run}"
            completed = subprocess.run(
                [sys.executable, "-c", _CHILD, str(args.recipe), str(store)],
                env=env,
                check=True,
                capture_output=True,
                text=True,
            )
            result = json.loads(completed.stdout.strip().splitlines()[-1])
            results.append({"pythonhashseed": run, **result})
    identical = all(
        {k: v for k, v in r.items() if k != "pythonhashseed"}
        == {k: v for k, v in results[0].items() if k != "pythonhashseed"}
        for r in results
    )
    report = {
        "recipe": str(args.recipe),
        "recipe_sha256": hashlib.sha256(args.recipe.read_bytes()).hexdigest(),
        "runs": results,
        "identical": identical,
    }
    sys.stdout.write(json.dumps(report, indent=2) + "\n")
    if not identical:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
