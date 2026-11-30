"""The block and transaction a contract's code reads, in the generic driver's envelope.

The published statement fixes one block and one transaction (solidity-lean
SolidCore/Refinement/Statement.lean), and the source proofs have no case for these reads, so code that
reads a member of the `block` or `tx` global is outside the certified subset, named
`environment`. solar's -Zemit-certify-facts names the same reads
(crates/cli/src/certify_facts/environment.rs).

A read is a member access whose base has solc's magic type `block` or `tx`: only those globals
have them, so the type decides, whatever the base's spelling (`block`, `(block)`). solc's AST is
parsed into the dataclasses below once, at its boundary (an open schema: what is not read is
ignored)."""

import dataclasses

GLOBALS = ("block", "tx")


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
class MemberAccess:
    """A member access: its member and the type of what it is a member of."""

    member: str
    base_type: str | None

    @classmethod
    def parse(cls, obj):
        base = _field(obj, "expression", dict)
        types = _field(base, "typeDescriptions", dict, {})
        return cls(
            _field(obj, "memberName", str),
            _field(types, "typeString", (str, type(None)), None),
        )


def reads(nodes):
    """(node, why) for each read of the block or the transaction among the AST nodes `nodes` (the
    contract's code and the code it runs inline), in their order. The node is solc's, which the
    envelope places in its own source; a member access that cannot be read is named, never
    skipped."""
    out = []
    for n in nodes:
        try:
            if _field(n, "nodeType", str, None) != "MemberAccess":
                continue
            m = MemberAccess.parse(n)
        except ValueError as e:
            out.append((n, f"a member access of solc's AST cannot be read: {e}"))
            continue
        if m.base_type in GLOBALS:
            why = (
                f"`{m.base_type}.{m.member}` is read: the published statement fixes one block and "
                "one transaction, and the source proofs have no case for it"
            )
            out.append((n, why))
    return out
