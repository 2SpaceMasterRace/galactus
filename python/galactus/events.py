"""Typed FIFO streams and optional durable Redis Streams transport."""

from queue import Empty, Queue
from time import monotonic
from typing import Protocol, Self, cast

from galactus._convert import canonical, decode_event
from galactus._store import _Store
from galactus.errors import ConfigError
from galactus.types import Event

__all__ = ["EventBus", "EventStream", "InProcessBus", "RedisBus"]


class _RecordedBus:
    def __init__(self, store: _Store, after: int = 0) -> None:
        if after < 0:
            raise ConfigError("event cursor must be nonnegative")
        self._store = store
        self._after = after

    def send(self, event: Event) -> None:
        self._store.record_event(event.run_id, canonical(event))

    def recv(self) -> Event:
        while True:
            event = self.recv_timeout(60)
            if event is not None:
                return event

    def recv_timeout(self, timeout: float) -> Event | None:
        if timeout < 0:
            raise ConfigError("event timeout must be nonnegative")
        deadline = monotonic() + timeout
        with self._store.changed:
            while True:
                rows = self._store.query(
                    "SELECT seq,payload FROM events WHERE seq>? ORDER BY seq LIMIT 1",
                    [self._after],
                )
                if rows:
                    self._after = int(str(rows[0][0]))
                    return decode_event(str(rows[0][1]))
                remaining = deadline - monotonic()
                if remaining <= 0:
                    return None
                self._store.changed.wait(remaining)


class EventBus(Protocol):
    """Exactly three operations; each consumer owns its stream cursor."""

    def send(self, event: Event) -> None:
        """Send one event in producer order."""
        ...

    def recv(self) -> Event:
        """Block until one event arrives."""
        ...

    def recv_timeout(self, timeout: float) -> Event | None:
        """Return None if no event arrives within timeout seconds."""
        ...


class InProcessBus:
    """Thread-safe bounded FIFO with producer backpressure; one consuming cursor."""

    def __init__(self, capacity: int = 1024) -> None:
        if capacity < 1:
            raise ConfigError("event capacity must be positive")
        self._queue: Queue[Event] = Queue(maxsize=capacity)

    def send(self, event: Event) -> None:
        """Send an event; block when the consumer falls behind."""
        self._queue.put(event)

    def recv(self) -> Event:
        """Receive the oldest event, blocking on an empty stream."""
        return self._queue.get()

    def recv_timeout(self, timeout: float) -> Event | None:
        """Receive with a timeout, returning None on an empty stream."""
        if timeout < 0:
            raise ConfigError("event timeout must be nonnegative")
        try:
            return self._queue.get(timeout=timeout)
        except Empty:
            return None


class EventStream:
    """Transport-independent wrapper with the three prescribed methods."""

    def __init__(self, bus: EventBus) -> None:
        self._bus = bus

    def send(self, event: Event) -> None:
        """Forward an immutable event."""
        self._bus.send(event)

    def recv(self) -> Event:
        """Block until the transport returns an event."""
        return self._bus.recv()

    def recv_timeout(self, timeout: float) -> Event | None:
        """Return None when the timeout expires."""
        return self._bus.recv_timeout(timeout)


class RedisBus:
    """Redis stream with an independent cursor, explicit replay and no trimming."""

    def __init__(self, url: str, stream: str = "galactus", after: str = "0-0") -> None:
        from redis import Redis

        self._redis = Redis.from_url(url, decode_responses=True)
        self._stream = stream
        self._after = after

    def send(self, event: Event) -> None:
        """Persist an event with a Redis-generated ordered stream ID."""
        self._redis.xadd(self._stream, {"payload": canonical(event)})

    def _receive(self, block: int | None) -> Event | None:
        arguments: list[str | int] = ["XREAD", "COUNT", 1]
        if block is not None:
            arguments.extend(["BLOCK", block])
        arguments.extend(["STREAMS", self._stream, self._after])
        result = cast(
            "list[tuple[str, list[tuple[str, dict[str, str]]]]]",
            self._redis.execute_command(*arguments),
        )
        if not result:
            return None
        identifier, fields = result[0][1][0]
        self._after = identifier
        return decode_event(fields["payload"])

    def recv(self) -> Event:
        """Wait indefinitely for the next persisted event."""
        while True:
            event = self._receive(0)
            if event is not None:
                return event

    def recv_timeout(self, timeout: float) -> Event | None:
        """Read with a finite timeout; zero is a nonblocking poll."""
        if timeout < 0:
            raise ConfigError("event timeout must be nonnegative")
        return self._receive(None if timeout == 0 else max(1, int(timeout * 1000)))

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_: object) -> None:
        self._redis.close()
