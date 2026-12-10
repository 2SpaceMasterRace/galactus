"""Central serialization boundary for immutable domain values."""

import json
from hashlib import sha256
from typing import assert_never

import attrs
import cattrs
from cattrs.gen import make_dict_unstructure_fn

from galactus.errors import ConfigError
from galactus.types import (
    Document,
    Event,
    Progress,
    RunFailed,
    Sample,
    StageFinished,
    StageStarted,
)

__all__ = ["canonical", "decode_document", "decode_event", "encode", "identity"]


def _converter() -> cattrs.Converter:
    converter = cattrs.Converter(forbid_extra_keys=True)
    converter.register_unstructure_hook_factory(
        attrs.has,
        lambda cls: make_dict_unstructure_fn(
            cls, converter, _cattrs_include_init_false=True
        ),
    )
    converter.register_unstructure_hook_factory(
        lambda t: getattr(t, "__origin__", t) is frozendict,
        lambda _: lambda value: dict(value),
    )
    converter.register_structure_hook_factory(
        lambda t: getattr(t, "__origin__", t) is frozendict,
        lambda _: lambda value, _type: frozendict(value),
    )
    return converter


def encode(value: object) -> object:
    """Convert domain values to JSON-compatible data.

    Examples:
        >>> encode(())
        []
    """
    return _converter().unstructure(value)


def canonical(value: object) -> str:
    """Serialize in a stable order, rejecting nonfinite floats.

    Examples:
        >>> canonical(frozendict())
        '{}'
    """
    return _canonical(value, _converter())


def _canonical(value: object, converter: cattrs.Converter) -> str:
    try:
        return json.dumps(
            converter.unstructure(value),
            sort_keys=True,
            separators=(",", ":"),
            ensure_ascii=False,
            allow_nan=False,
        )
    except (TypeError, ValueError) as error:
        raise ConfigError(
            "parameters must have deterministic JSON representations"
        ) from error


def identity(
    operation: str, version: str, parameters: object, inputs: tuple[str, ...]
) -> str:
    """Hash the entire operation contract, never Python's randomized hash.

    Examples:
        >>> identity('empty', '1', (), ()) == identity('empty', '1', (), ())
        True
    """
    return sha256(
        canonical((operation, version, parameters, inputs)).encode()
    ).hexdigest()


def decode_document(value: object) -> Document:
    """Rebuild a document from an artifact record.

    Examples:
        >>> decode_document({'id': 'x', 'text': '', 'source': 'test'}).text
        ''
    """
    return _converter().structure(value, Document)


def decode_event(payload: str) -> Event:
    """Rebuild exactly one event variant from a durable event payload.

    Examples:
        >>> decode_event('{"tag":"RunFailed","run_id":"r","stage":"s","message":"x"}').message
        'x'
    """
    value = json.loads(payload)
    tag = value.pop("tag")
    match tag:
        case "StageStarted":
            return _converter().structure(value, StageStarted)
        case "Progress":
            return _converter().structure(value, Progress)
        case "Sample":
            decision = value["decision"]
            from galactus.types import Dropped, Kept

            decision_type = Kept if decision.pop("tag") == "kept" else Dropped
            value["decision"] = _converter().structure(decision, decision_type)
            return Sample(**value)
        case "StageFinished":
            return _converter().structure(value, StageFinished)
        case "RunFailed":
            return _converter().structure(value, RunFailed)
        case _:
            raise ConfigError(f"unknown event tag {tag!r}; update the consumer schema")


def _event_tag(event: Event) -> str:
    match event:
        case StageStarted() | Progress() | Sample() | StageFinished() | RunFailed():
            return event.tag
        case _:
            assert_never(event)
