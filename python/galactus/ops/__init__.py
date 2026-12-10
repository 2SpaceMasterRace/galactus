"""Composable operator/scorer protocols and deterministic built-in scorers."""

import ast
import operator
import re
from collections.abc import Callable, Iterable, Iterator
from importlib.metadata import entry_points
from typing import Protocol, cast

import attrs

from galactus.errors import ConfigError
from galactus.types import Document

__all__ = [
    "AlphaRatio",
    "Operator",
    "Scorer",
    "WordCount",
    "compile_predicate",
    "load_scorer",
]


class Scorer(Protocol):
    """Pure scoring callable; cacheable instances must be frozen attrs values."""

    def __call__(self, doc: Document) -> float:
        """Score one document, including empty text."""
        ...


class Operator(Protocol):
    """Stateless extension transforming a document iterator."""

    def __call__(self, documents: Iterable[Document]) -> Iterator[Document]:
        """Transform a stream without assuming it is nonempty."""
        ...


def load_scorer(name: str, config: frozendict[str, object] = frozendict()) -> Scorer:
    """Load one installed galactus.scorers entry-point factory.

    Missing or ambiguous names raise ConfigError. Only load trusted packages;
    a plugin executes Python code. Frozen-state/version checks occur in score().

    Examples:
        A missing plugin raises ConfigError rather than substituting a scorer.
    """
    matches = tuple(entry_points(group="galactus.scorers", name=name))
    if len(matches) != 1:
        raise ConfigError(
            f"scorer plugin {name!r} must identify exactly one installed entry point"
        )
    factory = matches[0].load()
    if not callable(factory):
        raise ConfigError(f"scorer plugin {name!r} does not expose a callable factory")
    scorer = factory(**dict(config))
    if not callable(scorer):
        raise ConfigError(f"scorer plugin {name!r} did not construct a callable scorer")
    return cast("Scorer", scorer)


@attrs.frozen(slots=True, kw_only=True)
class WordCount:
    """Count Unicode word runs."""

    # Invariant: version is part of the scorer identity.
    version: str = "1"

    def __call__(self, doc: Document) -> float:
        """Return zero for empty text."""
        return float(len(re.findall(r"\w+", doc.text)))


@attrs.frozen(slots=True, kw_only=True)
class AlphaRatio:
    """Fraction of non-space characters that are Unicode letters."""

    # Invariant: score lies in [0, 1].
    version: str = "1"

    def __call__(self, doc: Document) -> float:
        """Return zero when the document contains no non-space characters."""
        total = sum(not char.isspace() for char in doc.text)
        return sum(char.isalpha() for char in doc.text) / total if total else 0.0


class _Predicate:
    def __init__(self, node: ast.expr) -> None:
        self._node = node

    def __call__(self, doc: Document) -> bool:
        def visit(node: ast.expr) -> float | bool:
            match node:
                case ast.Constant(value=value) if isinstance(value, (int, float, bool)):
                    return value
                case ast.Name(id=name):
                    if name not in doc.scores:
                        raise ConfigError(f"unknown score {name!r}; run score() first")
                    return doc.scores[name]
                case ast.UnaryOp(op=ast.Not(), operand=operand):
                    return not visit(operand)
                case ast.BoolOp(op=ast.And(), values=values):
                    return all(visit(value) for value in values)
                case ast.BoolOp(op=ast.Or(), values=values):
                    return any(visit(value) for value in values)
                case ast.Compare(left=left, ops=ops, comparators=right):
                    lhs = visit(left)
                    comparisons: dict[
                        type[ast.cmpop], Callable[[float, float], bool]
                    ] = {
                        ast.Gt: operator.gt,
                        ast.GtE: operator.ge,
                        ast.Lt: operator.lt,
                        ast.LtE: operator.le,
                        ast.Eq: operator.eq,
                        ast.NotEq: operator.ne,
                    }
                    for op, rhs_node in zip(ops, right, strict=True):
                        rhs = visit(rhs_node)
                        if not comparisons[type(op)](lhs, rhs):
                            return False
                        lhs = rhs
                    return True
                case _:
                    raise ConfigError(
                        "unsupported predicate; use score comparisons and and/or/not"
                    )

        return bool(visit(self._node))


def compile_predicate(where: str) -> _Predicate:
    """Parse a safe comparison DSL; never evaluate Python or arbitrary SQL.

    Examples:
        >>> compile_predicate('True')(Document(id='x', text='', source='demo'))
        True
    """
    if len(where) > 4096:
        raise ConfigError("filter expression exceeds 4096 characters")
    try:
        tree = ast.parse(where, mode="eval")
    except (SyntaxError, RecursionError) as error:
        raise ConfigError("invalid filter expression; use e.g. words >= 10") from error
    allowed = (
        ast.Expression,
        ast.Name,
        ast.Load,
        ast.Constant,
        ast.Compare,
        ast.Gt,
        ast.GtE,
        ast.Lt,
        ast.LtE,
        ast.Eq,
        ast.NotEq,
        ast.BoolOp,
        ast.And,
        ast.Or,
        ast.UnaryOp,
        ast.Not,
    )
    for node in ast.walk(tree):
        if not isinstance(node, allowed):
            raise ConfigError(
                "filter supports only numeric score comparisons and and/or/not"
            )
        if isinstance(node, ast.Constant) and not isinstance(
            node.value, (int, float, bool)
        ):
            raise ConfigError("filter constants must be numeric or boolean")
    return _Predicate(tree.body)
