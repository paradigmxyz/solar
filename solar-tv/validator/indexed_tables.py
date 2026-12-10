"""Report that indexed-table certificates are not part of this branch.

The compiler's `solar-tv/indexed.rs` audit always invokes `solar-tv
indexed-tables MANIFEST --report FILE` when `-Zsolar-tv` emits a table. The
physical checker lands with the EVM IR work; here the command exists so the
compiler records the saved layout and warns that the check is inconclusive
instead of tripping over an unknown subcommand.
"""

import argparse
from pathlib import Path

from . import audit


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args(argv)
    audit.write(
        args.report,
        {
            "version": 1,
            "status": "unsupported",
            "diagnostic": (
                "indexed-table certificates are not implemented in this branch; "
                "the bytecode and layout are saved next to the manifest"
            ),
        },
    )
    return 2
