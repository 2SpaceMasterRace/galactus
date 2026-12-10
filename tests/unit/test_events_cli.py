import json
from threading import Thread

import pytest
from galactus.benchmark import measure_exact
from galactus.cli import app
from galactus.errors import ConfigError
from galactus.events import EventStream, InProcessBus
from galactus.types import RunFailed, RunId
from typer.testing import CliRunner


def test_fifo_timeout_and_threads():
    bus = InProcessBus(capacity=2)
    stream = EventStream(bus)
    assert stream.recv_timeout(0) is None
    events = tuple(
        RunFailed(run_id=RunId("r"), stage="s", message=str(i)) for i in range(20)
    )
    worker = Thread(target=lambda: [stream.send(event) for event in events])
    worker.start()
    assert tuple(stream.recv() for _ in events) == events
    worker.join()
    with pytest.raises(ConfigError):
        bus.recv_timeout(-1)
    with pytest.raises(ConfigError):
        InProcessBus(0)


def test_durable_cursors_and_concurrent_producers(service):
    first = service.events()
    second = service.events()
    assert first.recv_timeout(0) is None

    def send_group(group):
        for i in range(10):
            first.send(RunFailed(run_id=RunId("r"), stage="s", message=f"{group}:{i}"))

    threads = [Thread(target=send_group, args=(i,)) for i in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    events = tuple(first.recv() for _ in range(40))
    assert len({event.message for event in events}) == 40
    assert tuple(second.recv() for _ in range(40)) == events
    assert first.recv_timeout(0.001) is None
    with pytest.raises(ConfigError):
        service.events(-1)
    with pytest.raises(ConfigError):
        first.recv_timeout(-1)


def test_cli_commands(tmp_path, source):
    runner = CliRunner()
    assert runner.invoke(app, ["--help"]).exit_code == 0
    recipe = tmp_path / "recipe.json"
    recipe.write_text(json.dumps({"source": source.path, "vocab_size": 258}))
    root = str(tmp_path / "cli-store")
    result = runner.invoke(app, ["run", str(recipe), "--root", root, "--reference"])
    assert result.exit_code == 0, result.output
    identifier = json.loads(result.output)["artifact_id"]
    assert runner.invoke(app, ["inspect", identifier, "--root", root]).exit_code == 0
    assert runner.invoke(app, ["inspect", "bad", "--root", root]).exit_code == 1
    assert (
        runner.invoke(app, ["lineage", identifier, "missing", "--root", root]).exit_code
        == 0
    )
    assert runner.invoke(app, ["run", str(recipe), "--root", root]).exit_code == 1
    assert (
        runner.invoke(
            app, ["benchmark", source.path, "--root", root, "--repeats", "2"]
        ).exit_code
        == 0
    )
    assert runner.invoke(app, ["serve", "--port", "-1", "--root", root]).exit_code != 0


def test_benchmark(source):
    from pathlib import Path

    result = measure_exact(Path(source.path), repeats=2)
    assert result["input_documents"] == 5
    assert result["output_documents"] == 4
    durations = result["runtime_seconds"]
    assert isinstance(durations, list)
    assert len(durations) == 2
    with pytest.raises(ConfigError):
        measure_exact(Path(source.path), repeats=0)
