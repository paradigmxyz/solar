"""Strict JSON documents as dataclasses: parse once, then read attributes.

A schema document (shape.json, a loop obligation, a fixed-fuel record, a final record) is parsed
once into a dataclass by parse(): every key is a field (its JSON name, metadata "json", may differ
from the attribute's), a field without a default is required, a field whose default is ABSENT may
be left out (ABSENT, not None, so an absent key and a JSON null stay apart), a value of a wrong type
is refused, and so is a key the dataclass does not declare when the schema is closed (the class
attribute OPEN, a projection of a document another tool owns, keeps the rest in .extra instead).
Every refusal is a SchemaError whose message names the document, the key's path and the problem.
dump() serializes a dataclass back in its field order, leaving out ABSENT fields, so a record built
from dataclasses is written once, byte for byte as the dict it replaces.

Types: int (not bool), float, str, bool, None, typing.Any (any JSON value), list[T], dict[str, T],
tuple[T, ...] (a JSON array), Literal[...], unions (T | None, T | Absent) and nested dataclasses.
"""

import dataclasses
import types
import typing


class Absent:
    """The value of a field whose key the document leaves out."""

    _one = None

    def __new__(cls):
        if cls._one is None:
            cls._one = super().__new__(cls)
        return cls._one

    def __bool__(self):
        return False

    def __repr__(self):
        return "ABSENT"


ABSENT = Absent()


class SchemaError(ValueError):
    """A document that does not have its schema; the message names the key."""


def present(v):
    """Whether a field's key was in the document (null counts as present)."""
    return v is not ABSENT


def opt(v, default=None):
    """The field's value, DEFAULT when its key was absent (as dict.get would read it)."""
    return default if v is ABSENT else v


def _tname(tp):
    if tp is type(None):
        return "null"
    origin = typing.get_origin(tp)
    if origin in (list, tuple):
        return "an array"
    if origin is dict or dataclasses.is_dataclass(tp):
        return "an object"
    if origin is typing.Literal:
        return f"one of {list(typing.get_args(tp))!r}"
    if tp is Absent:
        return "absent"
    return {
        int: "an integer",
        str: "a string",
        bool: "a boolean",
        float: "a number",
    }.get(tp, getattr(tp, "__name__", str(tp)))


def _jname(v):
    return {
        type(None): "null",
        bool: "a boolean",
        int: "an integer",
        float: "a number",
        str: "a string",
        list: "an array",
        dict: "an object",
    }.get(type(v), type(v).__name__)


def _conv(tp, v, path):
    if tp is typing.Any or tp is object:
        return v
    origin = typing.get_origin(tp)
    if origin in (typing.Union, types.UnionType):
        alts = [a for a in typing.get_args(tp) if a is not Absent]
        errs = []
        for a in alts:
            try:
                return _conv(a, v, path)
            except SchemaError as e:
                errs.append(e)
        if len(alts) == 1:
            raise errs[0]
        raise SchemaError(
            f"{path}: expected {' or '.join(_tname(a) for a in alts)}, not {_jname(v)}"
        )
    if origin is typing.Literal:
        if v not in typing.get_args(tp) or isinstance(v, bool) != any(
            isinstance(x, bool) for x in typing.get_args(tp) if x == v
        ):
            raise SchemaError(
                f"{path}: expected one of {list(typing.get_args(tp))!r}, not {v!r}"
            )
        return v
    if origin is list:
        (et,) = typing.get_args(tp) or (typing.Any,)
        if not isinstance(v, list):
            raise SchemaError(f"{path}: expected an array, not {_jname(v)}")
        return [_conv(et, x, f"{path}[{i}]") for i, x in enumerate(v)]
    if origin is tuple:
        args = typing.get_args(tp)
        if not isinstance(v, list):
            raise SchemaError(f"{path}: expected an array, not {_jname(v)}")
        if len(args) == 2 and args[1] is Ellipsis:
            return tuple(_conv(args[0], x, f"{path}[{i}]") for i, x in enumerate(v))
        if len(v) != len(args):
            raise SchemaError(
                f"{path}: expected an array of {len(args)}, not of {len(v)}"
            )
        return tuple(
            _conv(a, x, f"{path}[{i}]") for i, (a, x) in enumerate(zip(args, v))
        )
    if origin is dict:
        _kt, vt = typing.get_args(tp) or (str, typing.Any)
        if not isinstance(v, dict):
            raise SchemaError(f"{path}: expected an object, not {_jname(v)}")
        return {k: _conv(vt, x, f"{path}.{k}") for k, x in v.items()}
    if dataclasses.is_dataclass(tp):
        return parse(tp, v, path)
    if tp is type(None):
        if v is not None:
            raise SchemaError(f"{path}: expected null, not {_jname(v)}")
        return None
    if tp is int:
        if not isinstance(v, int) or isinstance(v, bool):
            raise SchemaError(f"{path}: expected an integer, not {_jname(v)}")
        return v
    if tp is float:
        if not isinstance(v, (int, float)) or isinstance(v, bool):
            raise SchemaError(f"{path}: expected a number, not {_jname(v)}")
        return v
    if tp in (str, bool):
        if type(v) is not tp:
            raise SchemaError(f"{path}: expected {_tname(tp)}, not {_jname(v)}")
        return v
    raise TypeError(f"schema: unsupported field type {tp!r} at {path}")


def json_key(f):
    return f.metadata.get("json", f.name)


def parse(cls, data, where):
    """DATA (a JSON value) as the dataclass CLS, refused with a SchemaError naming the key."""
    if not isinstance(data, dict):
        raise SchemaError(f"{where}: expected an object, not {_jname(data)}")
    hints = typing.get_type_hints(cls)
    fs = [f for f in dataclasses.fields(cls) if f.name != "extra"]
    keys = {json_key(f): f for f in fs}
    unknown = [k for k in data if k not in keys]
    if unknown and not getattr(cls, "OPEN", False):
        raise SchemaError(f"{where}: unknown key {unknown[0]!r}")
    kw = {}
    for key, f in keys.items():
        if key in data:
            kw[f.name] = _conv(hints[f.name], data[key], f"{where}.{key}")
        elif (
            f.default is dataclasses.MISSING
            and f.default_factory is dataclasses.MISSING
        ):
            raise SchemaError(f"{where}: missing key {key!r}")
    if getattr(cls, "OPEN", False):
        kw["extra"] = {k: data[k] for k in unknown}
    obj = cls(**kw)
    obj.__dict__["_json"] = data
    return obj


def raw(obj):
    """The JSON a parsed dataclass was read from, as given (for a record that carries an input
    object through verbatim, in its own key order)."""
    return obj.__dict__["_json"]


def present_keys(obj):
    """The JSON keys of a parsed dataclass's document, in the document's order."""
    return list(raw(obj))


def parse_as(tp, data, where):
    """DATA as the type TP (any type parse's fields take, such as dict[str, SomeDataclass])."""
    return _conv(tp, data, where)


def parse_map(cls, data, where):
    """DATA, an object of any keys, as a dict from each key to the dataclass CLS."""
    return _conv(dict[str, cls], data, where)


def dump(v):
    """V (a dataclass, list, dict or JSON value) as JSON data, fields in order, ABSENT left out."""
    if dataclasses.is_dataclass(v) and not isinstance(v, type):
        out = {}
        for f in dataclasses.fields(v):
            if f.name == "extra":
                continue
            x = getattr(v, f.name)
            if x is not ABSENT:
                out[json_key(f)] = dump(x)
        for k, x in (getattr(v, "extra", None) or {}).items():
            out[k] = x
        return out
    if isinstance(v, (list, tuple)):
        return [dump(x) for x in v]
    if isinstance(v, dict):
        return {k: dump(x) for k, x in v.items()}
    return v


def field(json=None, **kw):
    """A dataclass field whose JSON key is JSON (default: the attribute's name)."""
    md = dict(kw.pop("metadata", {}))
    if json is not None:
        md["json"] = json
    return dataclasses.field(metadata=md, **kw)
