"""Local future-based execution with dependency resolution in submission order."""

from collections.abc import Callable
from concurrent.futures import Future, ThreadPoolExecutor
from typing import Protocol

__all__ = ["Executor", "Future", "LocalExecutor", "gather"]


class Executor(Protocol):
    """Execution interface; future distributed drivers can implement it."""

    def submit[T](self, function: Callable[[], T]) -> Future[T]:
        """Submit a zero-argument operation."""
        ...


class LocalExecutor:
    """One orchestrator thread; native stages may parallelize internally."""

    def __init__(self) -> None:
        self._pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="galactus")

    def submit[T](self, function: Callable[[], T]) -> Future[T]:
        """Return a standard concurrent future, including exceptions on failure."""
        return self._pool.submit(function)

    def close(self) -> None:
        """Wait for submitted work, then release threads."""
        self._pool.shutdown(wait=True)

    def __enter__(self) -> LocalExecutor:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


def gather[T](*futures: Future[T]) -> tuple[T, ...]:
    """Resolve futures in caller order; an empty collection returns an empty tuple.

    Examples:
        >>> gather()
        ()
    """
    return tuple(future.result() for future in futures)
