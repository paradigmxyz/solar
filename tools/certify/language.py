"""The language version a source is written for, in the generic driver's envelope.

The envelope reads the source's AST from solc (generic.SOLC_VERSION), which rejects a version
pragma it does not match, so a source written for an older version never reaches it, once the solc
it runs is the one pins.json pins (`admitted_solc`, before the envelope). solc accepts
`pragma abicoder v1`, which solar compiles with ABI coder v2: such a source does not have the
semantics it asks for, so it is outside the certified subset. solar's -Zemit-certify-facts refuses
both (crates/cli/src/certify_facts/language.rs).

The JSON read here is parsed into the dataclasses below once, at its boundary: `SourceUnit.parse`
for solc's AST (an open schema: what is not read is ignored) and `SolcPin.parse` for the solc of
pins.json (a closed schema: anything else is an error)."""

import atexit
import dataclasses
import hashlib
import json
import os
import pathlib
import shutil
import tempfile

HERE = pathlib.Path(__file__).resolve().parent

ABICODER_V1 = (
    "`pragma abicoder v1`: the compiler decodes and encodes with ABI coder v2, not the ABI coder "
    "v1 the source asks for"
)


def _field(obj, key, kind, default=dataclasses.MISSING):
    """The field `key` of the JSON object `obj`, of type `kind`."""
    if not isinstance(obj, dict):
        raise ValueError(f"expected an object, got {type(obj).__name__}")
    if key not in obj:
        if default is dataclasses.MISSING:
            raise ValueError(f"missing field {key!r}")
        return default
    value = obj[key]
    if not isinstance(value, kind):
        raise ValueError(
            f"field {key!r} is {type(value).__name__}, not {kind.__name__}"
        )
    return value


@dataclasses.dataclass(frozen=True)
class Item:
    """A top-level item of a source unit: its kind, the byte offset of its start (from its
    `start:length:file` place), and a pragma's tokens."""

    node_type: str
    start: int
    literals: tuple[str, ...]

    @classmethod
    def parse(cls, obj):
        node_type = _field(obj, "nodeType", str)
        # A pragma's tokens are what the check reads: a pragma without them is unreadable.
        if node_type == "PragmaDirective":
            literals = _field(obj, "literals", list)
            if not literals:
                raise ValueError("a pragma has no tokens")
        else:
            literals = _field(obj, "literals", list, [])
        if not all(isinstance(t, str) for t in literals):
            raise ValueError("a pragma token is not a string")
        src = _field(obj, "src", str)
        parts = src.split(":")
        if len(parts) != 3 or not all(p.isdigit() for p in parts):
            raise ValueError(f"a place {src!r} cannot be read")
        return cls(node_type, int(parts[0]), tuple(literals))


@dataclasses.dataclass(frozen=True)
class SourceUnit:
    """A source unit of solc's AST: its top-level items."""

    nodes: tuple[Item, ...]

    @classmethod
    def parse(cls, obj):
        return cls(tuple(Item.parse(n) for n in _field(obj, "nodes", list)))


@dataclasses.dataclass(frozen=True)
class SolcPin:
    """The solc pins.json pins: its version and the SHA-256 of its binary."""

    version: str
    sha256: str

    @classmethod
    def parse(cls, obj):
        if not isinstance(obj, dict) or set(obj) != {"version", "sha256"}:
            raise ValueError("the solc pin is not exactly {version, sha256}")
        return cls(_field(obj, "version", str), _field(obj, "sha256", str))

    @classmethod
    def load(cls, path=HERE / "pins.json"):
        doc = json.loads(pathlib.Path(path).read_text())
        return cls.parse(_field(_field(doc, "body", dict), "solc", dict))


def reads(units):
    """(node, why) for each pragma outside the certified subset in the source unit ASTs `units`
    (every source of the compile's closure, as generic.closure_units gives them), in their order.
    The node is solc's, which the envelope places in its own source; a unit that cannot be read is
    (None, why): named, never skipped."""
    out = []
    for ast in units:
        try:
            unit = SourceUnit.parse(ast)
        except ValueError as e:
            out.append((None, f"solc's AST of a source cannot be read: {e}"))
            continue
        for node, item in zip(_field(ast, "nodes", list), unit.nodes, strict=True):
            if item.node_type == "PragmaDirective" and item.literals == (
                "abicoder",
                "v1",
            ):
                out.append((node, ABICODER_V1))
    return out


def admitted_solc(solc, version, pin=None):
    """(path, None) for a private copy of the solc at `solc` once its bytes are the solc pins.json
    pins at `version`, or (None, why). The envelope's refusals rely on what that solc rejects, so it
    parses with the copy: the bytes hashed are the bytes run."""
    try:
        pin = pin or SolcPin.load()
    except (OSError, ValueError) as e:
        return None, f"cannot read the solc pins.json pins: {e}"
    if pin.version != version:
        return None, f"pins.json pins solc {pin.version}, not {version}"
    try:
        data = pathlib.Path(solc).read_bytes()
    except OSError as e:
        return None, f"cannot read solc {solc}: {e}"
    if hashlib.sha256(data).hexdigest() != pin.sha256:
        return None, f"{solc} is not the pinned solc {version} (sha256 {pin.sha256})"
    d = tempfile.mkdtemp(prefix="admitted-solc-")
    atexit.register(shutil.rmtree, d, True)
    copy = pathlib.Path(d) / "solc"
    copy.write_bytes(data)
    copy.chmod(0o500)
    return str(copy), None


def admit(a, version):
    """Check the solc `a.solc` names (`admitted_solc`) and make every later step run the checked
    copy: `a.solc` for the driver's own steps, and `SOLC`, which spec_connect.pinned_solc (the
    loop and spec routes) and the bind scripts read first. The refusal string, or None."""
    solc, why = admitted_solc(a.solc, version)
    if why:
        return why
    a.solc = solc
    os.environ["SOLC"] = solc
    return None


def read_source(src):
    """The source's text as solc reads it: its UTF-8 bytes with no newline translation, so solc's
    byte offsets count in it (`pathlib.Path.read_text` turns CRLF into LF)."""
    return pathlib.Path(src).read_bytes().decode()
