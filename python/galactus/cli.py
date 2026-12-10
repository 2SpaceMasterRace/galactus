"""Local commands; expensive dependencies load only when their command executes."""

import json
import logging
from pathlib import Path

import typer

from galactus.errors import GalactusError

__all__ = ["app", "benchmark", "inspect_artifact", "lineage", "run", "serve"]

app = typer.Typer(
    help="Galactus pretraining data preparation. Native integration is pending.",
    no_args_is_help=True,
)


@app.command()
def run(config: Path, root: Path = Path(".galactus"), reference: bool = False) -> None:
    """Run a JSON recipe; --reference explicitly selects the Python correctness backend."""
    from galactus.client import ServiceClient
    from galactus.recipe import Recipe, execute_recipe

    try:
        recipe = Recipe.model_validate_json(config.read_text())
        with ServiceClient(
            root, backend="reference" if reference else "rust"
        ) as service:
            result = execute_recipe(service, recipe)
            typer.echo(
                json.dumps(
                    {
                        "artifact_id": result.id,
                        "sequences": result.count,
                        "sequence_length": result.sequence_length,
                    }
                )
            )
    except (GalactusError, OSError, ValueError) as error:
        typer.echo(f"Error: {error}", err=True)
        raise typer.Exit(code=1) from error


@app.command("inspect")
def inspect_artifact(artifact_id: str, root: Path = Path(".galactus")) -> None:
    """Inspect and checksum-verify a committed artifact."""
    from galactus.client import ServiceClient

    try:
        with ServiceClient(root, backend="reference") as service:
            typer.echo(json.dumps(service._store.manifest(artifact_id), indent=2))
    except GalactusError as error:
        typer.echo(f"Error: {error}", err=True)
        raise typer.Exit(code=1) from error


@app.command()
def lineage(artifact_id: str, doc_id: str, root: Path = Path(".galactus")) -> None:
    """Trace a document's decisions through the selected artifact's ancestors."""
    from galactus._convert import canonical
    from galactus.client import ServiceClient
    from galactus.lineage import LineageClient
    from galactus.types import DocId

    try:
        with ServiceClient(root, backend="reference") as service:
            typer.echo(
                canonical(LineageClient(service).document(DocId(doc_id), artifact_id))
            )
    except GalactusError as error:
        typer.echo(f"Error: {error}", err=True)
        raise typer.Exit(code=1) from error


@app.command()
def serve(
    root: Path = Path(".galactus"),
    port: int = 8000,
    open_browser: bool = False,
    web_dir: Path | None = None,
    dev_origin: str | None = None,
) -> None:
    """Serve the local draft API; /docs opens interactive documentation."""
    import webbrowser

    import uvicorn

    from galactus.client import ServiceClient
    from galactus.server import create_app

    if not 1 <= port <= 65535:
        raise typer.BadParameter("port must be 1..65535")
    try:
        with ServiceClient(root, backend="reference") as service:
            if open_browser:
                webbrowser.open(f"http://127.0.0.1:{port}/")
            uvicorn.run(
                create_app(
                    service,
                    web_dir=web_dir,
                    dev_origins=(dev_origin,) if dev_origin is not None else (),
                ),
                host="127.0.0.1",
                port=port,
            )
    except GalactusError as error:
        typer.echo(f"Error: {error}", err=True)
        raise typer.Exit(code=1) from error


@app.command()
def benchmark(source: Path, root: Path = Path(".galactus"), repeats: int = 3) -> None:
    """Measure reference exact deduplication and verify every output before reporting."""
    from galactus.benchmark import measure_exact
    from galactus.client import ServiceClient

    try:
        result = measure_exact(source, repeats=repeats)
        with ServiceClient(root, backend="reference") as service:
            service._store.execute(
                "INSERT OR REPLACE INTO benchmarks VALUES (?,?)",
                [result["id"], json.dumps(result)],
            )
        typer.echo(json.dumps(result, indent=2))
    except (GalactusError, OSError) as error:
        typer.echo(f"Error: {error}", err=True)
        raise typer.Exit(code=1) from error


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(name)s %(message)s")
    app()
