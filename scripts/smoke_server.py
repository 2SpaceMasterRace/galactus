"""Start the actual CLI server, query loopback, then release its process and store."""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

from perspective import Client
from websockets.sync.client import connect
from websockets.typing import Origin


def main() -> None:
    """Check the live HTTP server in addition to in-process contract tests."""
    with Path("evidence/server-smoke.txt").open("w") as log:
        process = subprocess.Popen(
            [
                sys.executable,
                "-m",
                "galactus.cli",
                "serve",
                "--root",
                ".demo",
                "--port",
                "8765",
            ],
            env=dict(os.environ, PYTHONPATH="python"),
            stdout=log,
            stderr=log,
        )
        try:
            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            for _ in range(100):
                try:
                    with opener.open(
                        "http://127.0.0.1:8765/v0/runs", timeout=1
                    ) as response:
                        runs = json.load(response)
                        if not runs:
                            raise RuntimeError("server returned no demo runs")
                        break
                except urllib.error.URLError:
                    if process.poll() is not None:
                        raise RuntimeError(
                            "server exited before becoming ready"
                        ) from None
                    time.sleep(0.1)
            else:
                raise RuntimeError("server readiness timeout")
            with opener.open(
                "http://127.0.0.1:8765/v0/events?follow=false", timeout=5
            ) as response:
                if b"StageFinished" not in response.read():
                    raise RuntimeError("server did not replay completed-stage events")
            run_id = runs[0]["id"]
            with opener.open(
                f"http://127.0.0.1:8765/v0/runs/{run_id}/stages"
            ) as response:
                artifact_id = json.load(response)[0]["artifact_id"]
            with connect(
                f"ws://127.0.0.1:8765/v0/artifacts/{artifact_id}/perspective",
                origin=Origin("http://127.0.0.1:8765"),
                proxy=None,
            ) as socket:

                def send(message: bytes) -> None:
                    socket.send(message)
                    client.handle_response(socket.recv(timeout=10))

                client = Client(send)
                table = client.open_table("memory.documents")
                view = table.view(
                    columns=["id", "characters"], sort=[["characters", "desc"]]
                )
                if len(view.to_records(start_row=0, end_row=2)) != 2:
                    raise RuntimeError(
                        "Perspective live viewport returned incorrect rows"
                    )
                view.delete()
            log.write(
                "\nPASS: real uvicorn HTTP, SSE replay and Perspective WebSocket viewport on port 8765.\n"
            )
        finally:
            process.terminate()
            process.wait(timeout=10)


if __name__ == "__main__":
    main()
