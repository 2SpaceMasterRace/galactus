"""Streaming input boundary, content fingerprints and plain HTML extraction."""

import json
import sqlite3
from collections.abc import Iterator
from contextlib import closing
from hashlib import sha256
from html.parser import HTMLParser
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import override

from pydantic import BaseModel, ConfigDict, ValidationError

from galactus._store import _digest
from galactus.errors import ConfigError, StageError
from galactus.types import DocId, Document, Source

__all__: list[str] = []


class _Record(BaseModel):
    model_config = ConfigDict(strict=True, extra="forbid")
    text: str
    id: str | None = None
    url: str | None = None
    metadata: dict[str, str] = {}


class _HTML(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.parts: list[str] = []
        self.hidden = 0

    @override
    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag in ("script", "style"):
            self.hidden += 1
        elif tag in ("p", "br", "div", "li", "h1", "h2", "h3") and not self.hidden:
            self.parts.append("\n")

    @override
    def handle_endtag(self, tag: str) -> None:
        if tag in ("script", "style"):
            self.hidden = max(0, self.hidden - 1)
        elif tag in ("p", "div", "li") and not self.hidden:
            self.parts.append("\n")

    @override
    def handle_data(self, data: str) -> None:
        if not self.hidden:
            self.parts.append(data)


def _fingerprint(source: Source) -> str:
    path = Path(source.path).resolve()
    if not path.is_file():
        raise ConfigError(f"input {path} is not a regular file; provide a local dataset")
    return _digest(path)


def _extract(source: Source, fingerprint: str) -> Iterator[Document]:
    path = Path(source.path).resolve()
    with (
        TemporaryDirectory(prefix="galactus-ids-") as directory,
        closing(sqlite3.connect(Path(directory) / "ids.sqlite")) as seen,
        seen,
        path.open("rb") as stream,
    ):
        seen.execute("CREATE TABLE seen (id TEXT PRIMARY KEY)")
        line = 0
        while True:
            offset = stream.tell()
            raw = (
                stream.read(source.max_document_bytes + 1)
                if source.format == "html"
                else stream.readline(source.max_document_bytes + 1)
            )
            if not raw:
                break
            line += 1
            if len(raw) > source.max_document_bytes:
                raise StageError(
                    f"input record {line} exceeds max_document_bytes; raise the limit explicitly"
                )
            try:
                text = raw.decode("utf-8")
                if source.format == "jsonl":
                    record = _Record.model_validate_json(text)
                elif source.format == "html":
                    parser = _HTML()
                    parser.feed(text)
                    parser.close()
                    record = _Record(text="".join(parser.parts).strip())
                else:
                    record = _Record(text=text.rstrip("\r\n"))
                original_id = record.id if record.id is not None else f"line:{line}"
                # Explicit and generated IDs have separate namespaces.
                key = json.dumps((record.id is not None, original_id))
                seen.execute("INSERT INTO seen VALUES (?)", (key,))
            except (UnicodeDecodeError, ValidationError, sqlite3.IntegrityError) as error:
                raise StageError(
                    f"invalid record or duplicate ID at {path}:{line}; fix the input"
                ) from error
            identifier = sha256(f"{path}\0{fingerprint}\0{key}".encode()).hexdigest()
            yield Document(
                id=DocId(identifier),
                text=record.text,
                source=str(path),
                source_offset=offset,
                original_id=record.id,
                url=record.url,
                metadata=frozendict(record.metadata),
            )
    if _fingerprint(source) != fingerprint:
        raise StageError("input changed during ingestion; retry with an immutable input file")
