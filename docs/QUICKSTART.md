# Quick start: solar-tv and certification

Two tools guard compiler correctness:

- **solar-tv** checks one rewrite at a time against Lean.
- **certification** proves that a contract's bytecode implements its source or specification.

Run commands from the repository root.

## Prerequisites

- A Rust toolchain (`cargo`).
- For certification: Lean via `elan`, Python 3.10+, and `z3` for specifications.

## solar-tv

Build the checker and replay helper:

```sh
cargo build -p solar-compiler -p solar-tv-replay
```

Compare before/after MIR or EVM IR:

```sh
solar-tv/solar-tv mir  solar-tv/examples/mir/dce/{before,after}.mir
solar-tv/solar-tv evmir solar-tv/examples/evmir/peephole/{before,after}.evmir
```

What the exit codes mean:

- `0`: **verified** — every modeled input behaves the same.
- `1`: **counterexample** — a concrete input disagrees; replay it, inspect the diff, or pass `--verbose`.
- `2`: **inconclusive** — unsupported IR, timeout, or tool failure.

Save auditable records:

```sh
solar-tv/solar-tv mir before.mir after.mir --report target/tv/audits/run.json
solar-tv/solar-tv summarize target/tv
```

Full reference: [solar-tv/README.md](../solar-tv/README.md).

## Certification

Certify a contract end to end:

```sh
scripts/certify tools/certify/examples/counter.sol
```

The driver builds the compiler, exports every stage to Lean, checks the stage and bytecode
proofs, audits axioms, and runs the specification checks. It fails closed:

- `CERTIFIED`: every end-to-end check passed.
- `CHECKED …`: only part of the claim was proved; read the statuses.
- Anything else: the run stopped on a failed or missing proof.

Useful options:

```sh
scripts/certify FILE.sol --contract Name --require-spec
```

For the generic subset driver and supported Solidity features, see
[Certifying a contract](../tools/certify/README.md). For the exact claim being proved, see
[What is proved](CERTIFIED.md).
