"""Optional command prefix that confines untrusted NanoCodex subprocesses.

NanoCodex builds and runs model-written code. Set `NANOCODEX_SANDBOX` to a
command prefix such as `bwrap --unshare-all --die-with-parent --` (or
`sandbox-exec -p <profile>`) and every candidate subprocess is started under
it. The drivers refuse to run without a configured sandbox.
"""

import os
import shlex


def prefix():
    value = os.environ.get("NANOCODEX_SANDBOX")
    return shlex.split(value) if value else []


def wrap(argv):
    confinement = prefix()
    return [*confinement, *argv] if confinement else list(argv)
