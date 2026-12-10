"""Positive public API inference checks."""

from typing import assert_type

from galactus import Future
from galactus.client import DataClient
from galactus.types import DatasetRef, MinHashParams, Source


def check_client(client: DataClient, dataset: DatasetRef) -> None:
    """Verify composable operations keep their precise future type."""
    assert_type(client.ingest(Source(path="example.jsonl")), Future[DatasetRef])
    assert_type(client.dedup(dataset, MinHashParams()), Future[DatasetRef])
