"""The language version a source is written for, in the generic driver's envelope.

The envelope reads the source's AST from solc (generic.SOLC_VERSION), which already rejects a
version pragma it does not match, so a source written for an older version never reaches it. solc
accepts `pragma abicoder v1`, which solar compiles with ABI coder v2: such a source does not have
the semantics it asks for, so it is outside the certified subset. solar's -Zemit-certify-facts
refuses both (crates/cli/src/certify_facts/language.rs)."""

ABICODER_V1 = (
    "`pragma abicoder v1`: the compiler decodes and encodes with ABI coder v2, not the ABI coder "
    "v1 the source asks for"
)


def blocks(ast):
    """(node, detail) for each pragma of the source unit AST outside the certified subset."""
    return [
        (n, ABICODER_V1)
        for n in ast.get("nodes", [])
        if n.get("nodeType") == "PragmaDirective"
        and n.get("literals") == ["abicoder", "v1"]
    ]
