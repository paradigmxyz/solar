#!/usr/bin/env python3
"""Two blocks of a run's shape.json, decoded once into typed values: generic.spec_connect (what
scripts/certify passes to tools/certify/spec_connect.py) and any_caller (the caller route "any"'s
proofs, read by tools/certify/final.py and shape_gen.py). A block that does not decode fails the
run; nothing reads either block through dictionary lookups after this.

    shape_blocks.py spec-connect-args SHAPE_JSON

prints spec_connect.py's arguments for the run, one per line: the core module, its namespace, then
--ghost-fixed, --any-caller, --using U and --import M as the block asks.

  generic.spec_connect  {"witness"?, "ghost_fixed"?, "using"?, "imports"?, "ctor_args"?, "core"?,
                         "ns"?, "any_caller"?}: core defaults to generic.lowering and ns to
                         generic.source_ns, else generic.ns; any_caller true asks each function's
                         spec from every caller (_holds_from).
  any_caller            {"module", "proof", "gas"} and, when the statement also states the spec
                        from every caller, "spec" (NAME.AnyCaller.published_any_spec).
"""

import dataclasses
import json
import sys


class Invalid(ValueError):
    """A block that is not the schema above."""


def _str(d, k):
    v = d.get(k)
    if not isinstance(v, str) or not v:
        raise Invalid(f"{k} must be a non-empty string")
    return v


def _opt_str(d, k):
    return _str(d, k) if k in d else None


def _bool(d, k):
    v = d.get(k, False)
    if not isinstance(v, bool):
        raise Invalid(f"{k} must be true or false")
    return v


def _strs(d, k):
    v = d.get(k, [])
    if not (isinstance(v, list) and all(isinstance(x, str) and x for x in v)):
        raise Invalid(f"{k} must be a list of names")
    return tuple(v)


SPEC_CONNECT_KEYS = frozenset(
    {
        "witness",
        "ghost_fixed",
        "using",
        "imports",
        "ctor_args",
        "core",
        "ns",
        "any_caller",
    }
)


@dataclasses.dataclass(frozen=True)
class SpecConnect:
    """generic.spec_connect, with the generic block's defaults for its core module and namespace."""

    core: str
    ns: str
    witness: str | None
    ghost_fixed: bool
    any_caller: bool
    ctor_args: bool
    using: tuple
    imports: tuple

    @classmethod
    def decode(cls, generic):
        if not isinstance(generic, dict):
            raise Invalid("generic must be an object")
        c = generic.get("spec_connect")
        if not isinstance(c, dict):
            raise Invalid("generic.spec_connect must be an object")
        extra = set(c) - SPEC_CONNECT_KEYS
        if extra:
            raise Invalid(f"generic.spec_connect has unknown keys {sorted(extra)}")
        return cls(
            core=_opt_str(c, "core") or _str(generic, "lowering"),
            ns=_opt_str(c, "ns")
            or _opt_str(generic, "source_ns")
            or _str(generic, "ns"),
            witness=_opt_str(c, "witness"),
            ghost_fixed=_bool(c, "ghost_fixed"),
            any_caller=_bool(c, "any_caller"),
            ctor_args=_bool(c, "ctor_args"),
            using=_strs(c, "using"),
            imports=_strs(c, "imports"),
        )

    def args(self):
        """spec_connect.py's arguments, in scripts/certify's order."""
        out = [self.core, self.ns]
        if self.ghost_fixed:
            out.append("--ghost-fixed")
        if self.any_caller:
            out.append("--any-caller")
        for u in self.using:
            out += ["--using", u]
        for m in self.imports:
            out += ["--import", m]
        return out


ANY_KEYS = frozenset({"module", "proof", "gas"})


@dataclasses.dataclass(frozen=True)
class AnyCaller:
    """any_caller: the module and theorem of the equivalence from every caller, its gas bound, and
    the theorem of the spec from every caller when the statement states it (else None)."""

    module: str
    proof: str
    gas: str
    spec: str | None

    @classmethod
    def decode(cls, d):
        if not isinstance(d, dict) or set(d) not in (ANY_KEYS, ANY_KEYS | {"spec"}):
            raise Invalid(
                "any_caller must be {module, proof, gas} or {module, proof, gas, spec}"
            )
        return cls(
            module=_str(d, "module"),
            proof=_str(d, "proof"),
            gas=_str(d, "gas"),
            spec=_opt_str(d, "spec"),
        )


SPEC_EXPORT_KEYS = frozenset({"ctx", "step"})


@dataclasses.dataclass(frozen=True)
class SpecExport:
    """spec_export: the call context and the ghost step the statement reads the export in."""

    ctx: str
    step: str

    @classmethod
    def decode(cls, d):
        if not isinstance(d, dict) or set(d) != SPEC_EXPORT_KEYS:
            raise Invalid("spec_export must be {ctx, step}")
        return cls(ctx=_str(d, "ctx"), step=_str(d, "step"))


def main():
    if len(sys.argv) != 3 or sys.argv[1] != "spec-connect-args":
        sys.exit("usage: shape_blocks.py spec-connect-args SHAPE_JSON")
    try:
        with open(sys.argv[2]) as f:
            shape = json.load(f)
        if not isinstance(shape, dict):
            raise Invalid("shape.json must be an object")
        block = SpecConnect.decode(shape.get("generic"))
    except (OSError, ValueError) as e:
        sys.exit(f"shape_blocks.py: {sys.argv[2]}: {e}")
    print("\n".join(block.args()))


if __name__ == "__main__":
    main()
