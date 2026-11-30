"""The block and transaction a contract's code reads, in the generic driver's envelope.

The published statement fixes one block and one transaction (solidity-lean
SolidCore/Refinement/Statement.lean), and the source proofs have no case for these reads, so code that
reads a member of the `block` or `tx` global is outside the certified subset, named
`environment`. solar's -Zemit-certify-facts names the same reads
(crates/cli/src/certify_facts/environment.rs).

solc's AST is parsed into the dataclasses below once, at its boundary (an open schema: what is not
read is ignored)."""

import dataclasses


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
        raise ValueError(f"field {key!r} is {type(value).__name__}, not {kind}")
    return value


@dataclasses.dataclass(frozen=True)
class Base:
    """The expression a member is read from: its kind, the declaration it names (negative for a
    global) and its type."""

    node_type: str
    declaration: int | None
    type_string: str | None

    @classmethod
    def parse(cls, obj):
        types = _field(obj, "typeDescriptions", dict, {})
        decl = _field(obj, "referencedDeclaration", (int, type(None)), None)
        return cls(
            _field(obj, "nodeType", str),
            decl,
            _field(types, "typeString", (str, type(None)), None),
        )

    def global_name(self):
        """`block` or `tx` when this is that global, not a variable of the same name."""
        if (
            self.node_type != "Identifier"
            or self.declaration is None
            or self.declaration >= 0
        ):
            return None
        return self.type_string if self.type_string in ("block", "tx") else None


@dataclasses.dataclass(frozen=True)
class MemberAccess:
    """A member access: its member, what it is a member of, and the byte offset of its start."""

    member: str
    base: Base
    start: int

    @classmethod
    def parse(cls, obj):
        src = _field(obj, "src", str)
        parts = src.split(":")
        if len(parts) != 3 or not all(p.isdigit() for p in parts):
            raise ValueError(f"a place {src!r} cannot be read")
        return cls(
            _field(obj, "memberName", str),
            Base.parse(_field(obj, "expression", dict)),
            int(parts[0]),
        )

    def line(self, text):
        """The 1-based line of its start in the source `text` (its UTF-8 bytes, as solc's places)."""
        return f"line {text.encode().count(b'\n', 0, self.start) + 1}"


def reasons(nodes, text):
    """The envelope's reasons for each read of the block or the transaction among the AST nodes
    `nodes` (the contract's code and the code it runs inline), whose source is `text`."""
    out = []
    for n in nodes:
        try:
            if _field(n, "nodeType", str, None) != "MemberAccess":
                continue
            m = MemberAccess.parse(n)
        except ValueError as e:
            # Fail closed: what cannot be read is named, never skipped.
            detail = f"a member access of solc's AST cannot be read: {e}"
            out.append({"feature": "environment", "where": "", "detail": detail})
            continue
        g = m.base.global_name()
        if g:
            detail = (
                f"`{g}.{m.member}` is read: the published statement fixes one block and one "
                "transaction, and the source proofs have no case for it"
            )
            out.append(
                {"feature": "environment", "where": m.line(text), "detail": detail}
            )
    return out
