"""Measured process metrics with explicit sampler lifecycle and bounded writes."""

import resource
import sys
import threading
import time
from typing import Self

from galactus._store import _Store
from galactus.errors import StageError

__all__: list[str] = []


class _Monitor:
    # Invariant: one owner joins the sampler before the stage/store is closed.
    def __init__(self, store: _Store, run_id: str, stage: str) -> None:
        self._store = store
        self._run_id = run_id
        self._stage = stage
        self._stop = threading.Event()
        self._thread = threading.Thread(
            target=self._loop, name="galactus-metrics", daemon=True
        )
        self._previous: tuple[float, float] | None = None
        self._error: Exception | None = None

    def _sample(self) -> None:
        usage = resource.getrusage(resource.RUSAGE_SELF)
        now = time.monotonic()
        cpu = usage.ru_utime + usage.ru_stime
        previous = self._previous
        percent = (
            None
            if previous is None
            else max(0.0, (cpu - previous[1]) / max(now - previous[0], 1e-9) * 100)
        )
        self._store.execute(
            "INSERT INTO metrics VALUES (?,?,?,?,?,?)",
            [
                self._run_id,
                self._stage,
                time.time(),
                cpu,
                usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
                percent,
            ],
        )
        self._previous = (now, cpu)

    def _loop(self) -> None:
        # Four samples/second balances live charts against catalog write overhead.
        while not self._stop.wait(0.25):
            try:
                self._sample()
            except Exception as error:  # noqa: BLE001 — transfer sampler failure to its owning thread.
                self._error = error
                return

    def __enter__(self) -> Self:
        self._sample()
        self._thread.start()
        return self

    def __exit__(self, *_: object) -> None:
        self._stop.set()
        self._thread.join()
        if self._error is not None:
            raise StageError(
                "system metrics could not be persisted; check the store"
            ) from self._error
        self._sample()
