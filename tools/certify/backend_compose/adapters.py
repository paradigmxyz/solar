"""Run solar-tv's model-adapter check against an explicit solidity-lean revision.

`solar-tv/tools/check_model_adapters.py` refuses any solidity-lean checkout but its
recorded `SOURCE_PIN`. The certification driver builds against its own pin
(`tools/certify/solidity-lean.rev`), so this harness passes that revision as
`--source-pin` and runs the unchanged script with it; the script still requires a
clean checkout at exactly that revision and records it in its report. Every other
argument goes to the script as is.

    PYTHONPATH=solar-tv uv run --locked --all-packages python \\
      tools/certify/backend_compose/adapters.py \\
      --source-pin "$(cat tools/certify/solidity-lean.rev)" \\
      --solar ... --replay ... --solidity-lean ... --backend-cache ... --output ...
"""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--source-pin",
        required=True,
        help="the full solidity-lean commit the checkout must be at",
    )
    args, rest = parser.parse_known_args()
    if not re.fullmatch(r"[0-9a-f]{40}", args.source_pin):
        parser.error("--source-pin must be a full 40-character commit sha")
    for path in (ROOT / "solar-tv", ROOT / "solar-tv" / "tools"):
        sys.path.insert(0, str(path))
    import check_model_adapters

    check_model_adapters.SOURCE_PIN = args.source_pin
    sys.argv = [check_model_adapters.__file__, *rest]
    check_model_adapters.main()


if __name__ == "__main__":
    main()
