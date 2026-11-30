"""The language version a source is written for, in the generic driver's envelope.

The envelope reads the source's AST from solc (generic.SOLC_VERSION), which rejects a version
pragma it does not match, so a source written for an older version never reaches it, once the solc
it runs is the one pins.json pins (`admitted_solc`, before the envelope). solc
accepts `pragma abicoder v1`, which solar compiles with ABI coder v2: such a source does not have
the semantics it asks for, so it is outside the certified subset. solar's -Zemit-certify-facts
refuses both (crates/cli/src/certify_facts/language.rs)."""

import atexit
import hashlib
import json
import pathlib
import shutil
import tempfile

HERE = pathlib.Path(__file__).resolve().parent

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


def admitted_solc(solc, version):
    """(path, None) for a private copy of the solc at `solc` once its bytes are the solc pins.json
    pins at `version`, or (None, why). The envelope's refusals rely on what that solc rejects, so it
    parses with the copy: the bytes hashed are the bytes run."""
    pin = json.loads((HERE / "pins.json").read_text())["body"]["solc"]
    if pin["version"] != version:
        return None, f"pins.json pins solc {pin['version']}, not {version}"
    try:
        data = pathlib.Path(solc).read_bytes()
    except OSError as e:
        return None, f"cannot read solc {solc}: {e}"
    if hashlib.sha256(data).hexdigest() != pin["sha256"]:
        return None, f"{solc} is not the pinned solc {version} (sha256 {pin['sha256']})"
    d = tempfile.mkdtemp(prefix="admitted-solc-")
    atexit.register(shutil.rmtree, d, True)
    copy = pathlib.Path(d) / "solc"
    copy.write_bytes(data)
    copy.chmod(0o500)
    return str(copy), None
