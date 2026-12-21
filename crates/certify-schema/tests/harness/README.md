# Differential harness reports

These are reports the differential harness (`tools/certify/diff`, `solar-certify-diff check`) wrote,
byte for byte. The reader tests take them as their positive controls: every report reads, and the
sweep in `tests/it/differential_sweep.rs` edits them one field or row at a time.

## How they were made

One Linux machine ran `runreports.sh` below from `tools/certify` of a source tree at 7c18d6614b,
with:

- `solar` and `solar-certify-diff` built from that commit (the compiler and harness sources are
  the same at the commit that adds these files);
- solc 0.8.x, sha256 fa8ac9a32d301ad023a36ee5a29f8e291fe3200c60244e43c142539e82a617f4 (the pinned
  solc);
- solidity-lean at 0751c3cc, built with `lake build` on Lean 4.35.0 (2566 jobs).

```bash
run() {
  name=$1; shift
  solar-certify-diff check --lean-dir ~/sl --solc solc --solar solar --lake lake \
    --work ~/work/$name --out ~/reports/$name.json "$@"
}
sed 's/x = 7;/x = 8;/' examples/lifecycle/NoArgCtor.sol > ~/srcs/NoArgCtor_lean8.sol
sed 's/b = a0 + b0;/b = a0 + b0 + 1;/' examples/lifecycle/PairCtor.sol > ~/srcs/PairCtor_plus1.sol
run agree --source examples/counter.sol --contract Counter
# The solar runtime of Counter with one SUB (0x03) where the increment has ADD (0x01).
run call_diverge --source examples/counter.sol --contract Counter --solar-runtime "$MUT"
run solidcore_diverge --source examples/counter.sol --contract Counter \
  --lean-source diff/controls/counter_unchecked.sol
run ctor_agree --source examples/lifecycle/PairCtor.sol --contract PairCtor
run argctor_agree --source examples/lifecycle/ArgCtor.sol --contract ArgCtor
run ctor_deploy_diverge --source examples/lifecycle/PairCtor.sol --contract PairCtor \
  --lean-source ~/srcs/PairCtor_plus1.sol
run ctor_second_diverge --source examples/lifecycle/PairCtor.sol --contract PairCtor \
  --lean-source ~/srcs/PairCtor_second.sol
run noarg_deploy_diverge --source examples/lifecycle/NoArgCtor.sol --contract NoArgCtor \
  --lean-source ~/srcs/NoArgCtor_lean8.sol
run stopped_incomplete --source ~/srcs/Asm.sol --contract Asm
run stopped_error --source examples/counter.sol --contract Counter \
  --solc-sha256 0000000000000000000000000000000000000000000000000000000000000000
```

`PairCtor_second.sol` is `PairCtor.sol` with `if (a0 == 1) { b = b + 1; }` after `b = a0 + b0;`,
so only the second constructor deployment differs. `Asm.sol` is a contract whose one function reads
storage in inline assembly, which the front end refuses.

## What each shows

| Report | Exit | Verdict | What it shows | sha256 |
|---|---|---|---|---|
| agree.json | 0 | agree | Counter: 70 calls compared, no divergence | 75f2672062269c2c0392b382b6a200bbdcba0ba2630c92449142579182b969ba |
| argctor_agree.json | 0 | agree | ArgCtor: three constructor deployments, 69 calls, no divergence | 06a9de0dd8a58370f0062fc8b85669d7bdd6f1962a3e8a012265844b71ade182 |
| call_diverge.json | 1 | diverge | 39 of 70 calls return differently from the edited solar runtime | bdcc35d92936801b1128203d3f99d5bfae7c1d6c981d8be27376c639eea48ff0 |
| ctor_agree.json | 0 | agree | PairCtor: three constructor deployments, 69 calls, no divergence | 2347e8d92797badae074c213822d90e57119733a8e274f62a793403c96ac10e0 |
| ctor_deploy_diverge.json | 1 | diverge | Lean's storage differs after every deployment; 15 call divergences | b342b020798673646947712f4aacdc88ca907a75c5807c432367354619c766e6 |
| ctor_second_diverge.json | 1 | diverge | only the second deployment's storage differs; no call divergence | 77f6195caa29bc10e3f326689ffdc3bcadd875bad61f23766c1c71ab57118595 |
| noarg_deploy_diverge.json | 1 | diverge | no-argument constructor whose Lean storage differs; no call divergence | 221f9606655a18243bd89ff692d73c768769acb319fc12269b2cc7a6aee23ecf |
| solidcore_diverge.json | 1 | diverge | Lean runs an unchecked increment: 14 of 70 calls differ | 1b29c3ee678c16591b0ce502cc30759e9d47325326768182ffda4421e2772ac3 |
| stopped_error.json | 2 | error | the solc given is not the pinned one, so nothing runs | c448dd789922e4e6cf8eb9a130ff053d91f9521a9ce2b54c69dc4bcd529a63f5 |
| stopped_incomplete.json | 3 | incomplete | the front end refuses inline assembly, so nothing runs | af20c9b6a010a79059ae4cdd04b6a7f14f67f2972cb4e799a432190ef052ca92 |

The paths in the reports are those of the machine that ran the harness.

## Rerun with the shared generator

The harness that includes its generator from this crate
(`src/differential/generator.rs`, with 6 random argument lists and 4 sequences fixed) ran the
same script on another machine, with the same solc, solar and solidity-lean 0751c3cc. Every
report it wrote is the one here, field for field, except what each run measures: the Lean leg's
wall time and peak memory, and its log's standard-error lines after `END`.
