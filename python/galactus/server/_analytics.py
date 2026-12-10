"""Artifact-scoped DuckDB sessions for Perspective and Mosaic."""

import json
from collections.abc import Generator
from contextlib import contextmanager
from tempfile import TemporaryDirectory
from threading import Timer
from typing import Literal, cast, override

import duckdb
import pyarrow as pa
import sqlglot
from sqlglot import exp
from sqlglot.errors import ParseError

from galactus._store import _Store
from galactus.errors import ConfigError
from galactus.server.models import JsonValue

__all__: list[str] = []

_FILES = {
    "documents": "rows.parquet",
    "decisions": "decisions.parquet",
    "segments": "segments.parquet",
}
# Chart statistics need a small deterministic SQL vocabulary, not file/extension functions.
_FUNCTIONS = frozenset(
    {
        "COUNT",
        "SUM",
        "AVG",
        "MIN",
        "MAX",
        "ABS",
        "ROUND",
        "FLOOR",
        "CEIL",
        "CEILING",
        "COALESCE",
        "NULLIF",
        "CAST",
        "TRY_CAST",
        "LENGTH",
        "LOWER",
        "UPPER",
        "SUBSTRING",
        "STDDEV",
        "STDDEV_SAMP",
        "STDDEV_POP",
        "VARIANCE",
        "VAR_POP",
        "MEDIAN",
        "QUANTILE_CONT",
        "ROW_NUMBER",
        "RANK",
        "DENSE_RANK",
        "LAG",
        "LEAD",
        "IF",
        "CASE",
    }
)


def _tables(store: _Store, identifier: str) -> tuple[str, ...]:
    metadata = store.manifest(identifier, verify=False)
    checksums = metadata["checksums"]
    if not isinstance(checksums, dict):
        raise ConfigError("artifact does not contain a table manifest")
    return tuple(name for name, filename in _FILES.items() if filename in checksums)


@contextmanager
def _connection(store: _Store, identifier: str) -> Generator[duckdb.DuckDBPyConnection]:
    names = _tables(store, identifier)
    paths = [str(store.path(identifier) / _FILES[name]) for name in names]
    with (
        TemporaryDirectory(prefix="galactus-query-") as temp,
        duckdb.connect(
            config={"threads": "1", "memory_limit": "128MB", "temp_directory": temp}
        ) as db,
    ):
        for name, path in zip(names, paths, strict=True):
            # Names are from the fixed mapping; paths are validated artifact children.
            db.read_parquet(path).create_view("_raw_" + name)
            db.execute(f"""CREATE VIEW {name} AS SELECT id,
                substr(coalesce(json_extract_string(payload,'$.text'),json_extract_string(payload,'$.document.text'),''),1,240) AS text_preview,
                length(coalesce(json_extract_string(payload,'$.text'),json_extract_string(payload,'$.document.text'),'')) AS characters,
                substr(coalesce(json_extract_string(payload,'$.source'),json_extract_string(payload,'$.document.source'),''),1,512) AS source,
                json_extract_string(payload,'$.decision.tag') AS decision,
                json_extract_string(payload,'$.decision.cluster') AS cluster,
                json_extract_string(payload,'$.decision.reason') AS reason,
                coalesce(json_array_length(json_extract(payload,'$.tokens')),json_array_length(json_extract(payload,'$.document.tokens')))::BIGINT AS token_count,
                json_extract_string(payload,'$.sequence_id') AS sequence_id,
                json_extract_string(payload,'$.doc_id') AS doc_id,
                try_cast(coalesce(json_extract_string(payload,'$.scores.words'),json_extract_string(payload,'$.document.scores.words')) AS DOUBLE) AS words,
                try_cast(coalesce(json_extract_string(payload,'$.scores.alpha'),json_extract_string(payload,'$.document.scores.alpha')) AS DOUBLE) AS alpha
                FROM _raw_{name}""")
        db.execute("SET allowed_paths = ?", [paths])
        db.execute("SET enable_external_access=false")
        db.execute("SET autoinstall_known_extensions=false")
        db.execute("SET autoload_known_extensions=false")
        db.execute("SET lock_configuration=true")
        yield db


def _select(sql: str, names: tuple[str, ...]) -> str:
    try:
        statements = sqlglot.parse(sql, read="duckdb")
    except ParseError as error:
        raise ConfigError(
            "invalid chart SQL; submit a SELECT over an advertised table"
        ) from error
    if len(statements) != 1 or not isinstance(statements[0], exp.Select | exp.Union):
        raise ConfigError("chart queries must contain exactly one SELECT")
    statement = statements[0]
    aliases = {cte.alias for cte in statement.find_all(exp.CTE)}
    for node in statement.walk():
        if isinstance(node, exp.Table) and (
            not isinstance(node.this, exp.Identifier)
            or node.name not in (*names, *aliases)
            or node.db
            or node.catalog
        ):
            raise ConfigError(
                "chart query may read only the advertised artifact tables"
            )
        if isinstance(node, exp.Func):
            function = (
                node.name.upper()
                if isinstance(node, exp.Anonymous)
                else node.sql_name()
            )
            if function not in _FUNCTIONS:
                raise ConfigError(f"chart SQL function {function} is not supported")
        if isinstance(node, exp.Command | exp.Into | exp.Lock):
            raise ConfigError("chart queries are read-only")
    return statement.sql(dialect="duckdb")


@contextmanager
def _deadline(db: duckdb.DuckDBPyConnection) -> Generator[None]:
    timer = Timer(10, db.interrupt)
    timer.start()
    try:
        yield
    finally:
        timer.cancel()
        timer.join()


def _query(
    store: _Store, identifier: str, sql: str, kind: Literal["json", "arrow"]
) -> bytes:
    query = _select(sql, _tables(store, identifier))
    try:
        with _connection(store, identifier) as db, _deadline(db):
            table = db.sql(
                f"SELECT * FROM ({query}) AS chart_result LIMIT 5001"
            ).to_arrow_table()
            if table.num_rows > 5000:
                raise ConfigError(
                    "chart result exceeds 5000 rows; aggregate or add a LIMIT"
                )
            if kind == "arrow":
                sink = pa.BufferOutputStream()
                with pa.ipc.new_stream(sink, table.schema) as writer:
                    writer.write_table(table)
                result = bytes(sink.getvalue())
            else:
                result = json.dumps(table.to_pylist(), allow_nan=False).encode()
            if len(result) > 8 * 1024 * 1024:
                raise ConfigError(
                    "chart result exceeds 8 MiB; request fewer columns or rows"
                )
            return result
    except (duckdb.Error, ValueError, TypeError) as error:
        raise ConfigError(
            "chart query failed; check columns, types and query resource limits"
        ) from error


def _handler(db: duckdb.DuckDBPyConnection, names: tuple[str, ...]) -> object:
    from perspective.virtual_servers.duckdb import DuckDBVirtualServerHandler

    class RestrictedHandler(DuckDBVirtualServerHandler):
        # Invariant: only artifact projections are advertised, expressions are disabled.
        @override
        def get_hosted_tables(self) -> list[str]:
            return ["memory." + name for name in names]

        @override
        def get_features(self) -> dict[str, JsonValue]:
            features = cast("dict[str, JsonValue]", super().get_features())
            features["expressions"] = False
            features["view_derivations"] = False
            return features

        @override
        def table_make_view(
            self, table_name: str, view_name: str, config: dict[str, JsonValue]
        ) -> None:
            if table_name not in self.get_hosted_tables() or bool(
                config.get("expressions")
            ):
                raise ConfigError(
                    "Perspective views must use an advertised table without expressions"
                )
            super().table_make_view(table_name, view_name, config)

        @override
        def view_make_table(
            self,
            view_name: str,
            table_name: str,
            config: dict[str, JsonValue],
            schema: object = None,
        ) -> None:
            raise ConfigError(
                "derived Perspective tables are disabled; open an artifact table"
            )

    return RestrictedHandler(db)
