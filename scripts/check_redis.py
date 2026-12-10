"""Run the integration test against a temporary real Redis process, then clean up."""

import argparse
import os
import socket
import subprocess
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from redis import Redis
from redis.exceptions import ConnectionError


def main() -> None:
    """Run integration tests against an isolated local Redis process."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--redis-server", default="redis-server")
    args = parser.parse_args()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    with (
        TemporaryDirectory(prefix="galactus-redis-") as temp,
        (Path(temp) / "server.log").open("w") as log,
    ):
        process = subprocess.Popen(
            [
                args.redis_server,
                "--bind",
                "127.0.0.1",
                "--port",
                str(port),
                "--save",
                "",
                "--appendonly",
                "no",
                "--dir",
                temp,
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            url = f"redis://127.0.0.1:{port}/0"
            with Redis.from_url(url) as client:
                for _ in range(100):
                    try:
                        if client.ping():
                            break
                    except ConnectionError:
                        time.sleep(0.05)
                else:
                    raise RuntimeError("temporary Redis did not start")
            result = subprocess.run(
                [
                    sys.executable,
                    "-m",
                    "pytest",
                    "tests/integration/test_redis.py",
                    "-q",
                ],
                env=dict(os.environ, GALACTUS_REDIS_URL=url),
                check=False,
            )
            if result.returncode:
                raise SystemExit(result.returncode)
        finally:
            process.terminate()
            process.wait(timeout=10)


if __name__ == "__main__":
    main()
