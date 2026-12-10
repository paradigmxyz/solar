#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
node --version
lean --version
uv sync --locked --all-packages
uv run --locked --all-packages ruff format --check .
uv run --locked --all-packages ruff check .
uv run --locked --all-packages ty check tools/compiler-diff fuzz/fandango benches/analyze
uv run --locked --all-packages ty check --extra-search-path benches/runtime benches/runtime
uv run --locked --all-packages ty check --extra-search-path scripts/pgo --extra-search-path benches/runtime --extra-search-path scripts/evm-rules scripts
uv run --locked --all-packages compiler-diff self-test
uv run --locked --all-packages python -m unittest discover -s fuzz/fandango -p 'test_*.py'
uv run --locked --all-packages python -m unittest discover -s benches/runtime -p 'test_*.py'
uv run --locked --all-packages python -m unittest discover -s scripts -p 'test_debugify.py'
uv run --locked --all-packages python -m unittest discover -s crates/certify-schema/tests -p 'test_*.py'
uv run --locked --all-packages pytest -n auto scripts/evm-rules/test.py
