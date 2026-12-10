import socket

import pytest
from galactus.client import ServiceClient
from hypothesis import settings

settings.register_profile(
    "reproducible", max_examples=40, derandomize=True, deadline=None
)
settings.load_profile("reproducible")


@pytest.fixture(autouse=True)
def no_unit_network(request, monkeypatch):
    if request.node.get_closest_marker("integration") is None:

        def reject(*_args, **_kwargs):
            raise RuntimeError("network access is forbidden in unit tests")

        monkeypatch.setattr(socket, "create_connection", reject)


@pytest.fixture
def service(tmp_path):
    with ServiceClient(tmp_path / "store", backend="reference") as svc:
        yield svc


@pytest.fixture
def source(tmp_path):
    import json

    from galactus.types import Source

    path = tmp_path / "data.jsonl"
    records = [
        {"id": "a", "text": "one two three four five six seven eight nine ten"},
        {"id": "b", "text": "one two three four five six seven eight nine ten"},
        {"id": "c", "text": "Unicode ગુજરાતી café words are useful to test"},
        {"id": "d", "text": "benchmark secret answer forty two"},
        {"id": "e", "text": ""},
    ]
    path.write_text("".join(json.dumps(row) + "\n" for row in records))
    return Source(path=str(path))
