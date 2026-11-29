# Lean backend theorem handoff

The `Entry.echo` and `Routes` certificates connect the first lowered MIR
dispatcher to the exact Cancun runtime emitted by the pinned compiler.
`Entry` is the smaller integration target. The generated `SymbolicAbi.lean`
contains the theorem below. The `LoweredPass*.lean` modules extend the same
conclusion through the corresponding lowered MIR snapshots.

```lean
theorem backend (env : World.Environment) (journal : Journal) (fuel gas : Nat) :
    (EVM.State.execute (fuel + work) cfg journal
      {(physical env 0 [] []) with gas}).map
      (fun result => {result with work := 0}) =
    BackendEntry.metered journal (fees env) (runMir env journal) gas
```

`runMir` starts the independently decoded function table at its recorded
dispatcher ID, with an empty argument list and private memory and 128 units
of MIR interpreter work. The EVM starts at PC zero with an empty stack,
memory, and returndata. `work` is the checked physical instruction bound
of 34 for each fixture and `fuel` is extra interpreter work.
Frame `gas` is an independent natural number. The theorem quantifies over
the full environment, including arbitrary calldata and value, and the
starting journal at runtime frame entry. Equality includes status, returned
or reverted bytes, journal, and exact remaining frame gas. The result
projection erases the interpreter's work counter.

`BackendEntry.metered` combines the unpriced MIR observation with the
checked bytecode debit list. If the budget is below the path's threshold,
the result is out-of-gas with empty bytes, the starting journal, and zero
remaining gas. Funded revert retains remaining gas and rolls back the
journal. Funded success publishes the MIR result and journal. For `Entry`,
the gas thresholds in dispatch order are 20 for nonzero value, 53 for a
selector mismatch, 89 for a short or noncanonical ABI head, 111 for false,
and 125 for true.

## Composition with solidity-lean and EthLib

The Lean consumer imports the generated theorem and composes it with two explicit observation
equalities. It can be checked using either fixture's generated module, in
isolation. This supplies a backend input for Troy's source-to-bytecode
composition, which continued from #2666 to #2764.
[`AbiBackendConsumer.lean`](tools/proofs/AbiBackendConsumer.lean)
[Solar #2764](https://github.com/paradigmxyz/solar/pull/2764)

1. Map the external call and starting state to `World.Environment` and
   `Journal`. Bind the actual first-lowered function table and dispatcher
   to `functions` and `entry` and relate the resulting execution to
   `BackendEntry.metered`. The source equality uses the checked debit list
   when the observation retains gas. The source proof in `solidity-lean`
   can then feed the MIR side in the selected call domain.
2. Bind EthLib's input byte array to `code.bytes` and prove the runtime
   observation equality for its Cancun frame. Match the initial call
   context, PC, stack, memory, returndata, journal and frame gas. The
   byte conversion sends each `BitVec 8` to the `UInt8` with the same
   value in the same position. Relate journal accounts and storage by
   lookup and preserve log order.
   The result adapter must agree on return and revert data, rollback, and
   exhaustion wherever the composed statement observes them. Relate
   interpreter work bounds separately from EVM gas.
3. Instantiate `compose` with the common observation. Its proof preserves
   whatever the observation retains. A final source-specification theorem
   supplies its own admitted callers, source correspondence, and spec
   proof. Both external semantic equalities are premises of this package.

The certification driver defines its published statement separately from
its proof module. Keep the
external mappings and claimed observation in that statement when using
the consumer. Creation bytecode participates in the capture-neutrality
check. This theorem covers runtime frame execution. Deployment, transaction
admission and fee settlement, source-to-MIR lowering, general stackification,
and NatSpec verification require their own theorems.
[Certification driver](https://github.com/paradigmxyz/solar/blob/7622792/tools/certify/README.md)

The driver at `7622792` pins `solidity-lean` at
`16728c1ade1dd0733a358dcf874dd12ef193b11f` and EthLib at
`2cd5d14a6a2f6fd22ef6b68423e45cfa3a21001a`. That composition uses
Lean 4.35.0. Rebuild the certificate and its dependencies from Lean
sources with a common toolchain for a joint import.
[Driver pin](https://github.com/paradigmxyz/solar/blob/7622792/tools/certify/solidity-lean.rev)
[solidity-lean package](https://github.com/paradigmxyz/solidity-lean/blob/16728c1ade1dd0733a358dcf874dd12ef193b11f/lakefile.lean)
[Toolchain](https://github.com/paradigmxyz/solidity-lean/blob/16728c1ade1dd0733a358dcf874dd12ef193b11f/lean-toolchain)

## Reproduce the certificate

Use the existing pinned executables or supply their paths from an
equivalent build. The native binary fingerprints identify this audit on
this platform. For a rebuild, compare the generated MIR and bytecode
fingerprints and the theorem statement as well as the replay evidence.

```sh
export LEAN_NUM_THREADS=1
pin=target/tv-pinned-corpus.wa91PI
out="$PWD/target/tv-m5-backend"
PYTHONPATH=solar-tv uv run --locked --all-packages python \
  solar-tv/tools/check_symbolic_abi.py \
  --solar "$pin/solar" --replay "$pin/solar-tv-replay" --output "$out"
(
  cd solar-tv
  for fixture in Entry Routes; do
    LEAN_PATH="$out/$fixture" lake env lean -j1 tools/proofs/AbiBackendConsumer.lean
  done
)
```

The output directory must be new. The driver compiles with and without
capture and compares the ABI, creation bytecode and runtime bytecode. Each
fixture directory contains `SymbolicAbi.lean`, the ordered pass modules,
the compiler captures and `report.json`. The report includes both raw
MIR hashes for each pass, the import bindings and the axiom checks.

### Pins

| Artifact | SHA-256 |
| --- | --- |
| Compiler `0.8.36+commit.f1707e10.solar.0.3.0-dev` | `f996616dcf2ebacf05fc5cc439f4814dc38fe953fad90b698754281c59ef139c` |
| Rust replay | `1c08fa6d66c19b52b661c4db7c93fc1d257948cb592d9856d09a237c174bca0c` |
| `Entry.sol` | `6f767ae478689b4f917a98bc9b838bca413b3abb5084f4fef802e5254512f4c9` |
| `Entry` first lowered MIR | `21188e3dccf3145f1d80251fad8da1ea0fa5dea2874907df0a22373dd35afb65` |
| `Entry` creation | `8c1c24b4492ffb79d9f5d2be7c1394d92b5c5f3ed4175ea6e686db53dee02176` |
| `Entry` runtime | `b9aaaf38441c3c4a82a8c9e32a0b0fdac4ba95c9808e9d052470afacf2ef7aa9` |
| `Routes.sol` | `e216c86c34fae85398f1ffc544b0ec653fc5ca9f3860082a8011d74c102d1d2b` |
| `Routes` first lowered MIR | `7488a1c1956ecef04e1f15d5a1f88e31694f712e38646b737821c78bfe0b168e` |
| `Routes` creation | `8f0743f81aa5ef578395418f6ea07103cff2310fd0a8a230806f6a8f84e9566b` |
| `Routes` runtime | `7e402b364cbb7c0abe0e0c5262d974ed3df9c6aca4fd89a25d37608dd4c66f60` |

Lean is `leanprover/lean4:v4.34.1`. The Rust EVM is pinned at `evm2`
`9b037449c846515624ff6afde739f2b764851446`.

### Proof and replay boundaries

- Lean derives executed instruction steps from the actual byte image and
  checks terminal paths across the full calldata and budget domains.
  `sourceFunctions_bound` and `sourceEntry_bound` check the typed export
  against the independently decoded canonical MIR. The axiom allowlist
  is `propext`, `Classical.choice`, and `Quot.sound`.
- The trusted inputs are the compiler capture and artifact provenance,
  canonical-text decoder and its typing rules, the Cancun opcode catalog,
  and the Lean operational models. The path generator proposes proof terms
  whose conclusions the kernel checks.
- Rust independently executes 15 inputs at each end of the MIR chains
  and checks 47 emitted-runtime observations. The modified `Routes` image
  replaces a `RETURN` with `REVERT`. Its MIR observation proof fails and
  Rust observes the changed exit. These runs exercise the model bindings
  and gas boundaries on concrete inputs.

### Local reproduction receipt

The fresh run regenerated every certificate source byte for byte from the
earlier M3 evidence. Lean checked the generated backend theorem, the pass
chain, and the consumer separately for each fixture.

| Fixture | Symbolic paths | Composed MIR passes | Rust runtime replays | `report.json` SHA-256 |
| --- | ---: | ---: | ---: | --- |
| `Entry` | 5 | 2 | 18 | `98aaf138ba95001818881d54d3fa74d47fe59a3d14777e0f2def8b7adede9a28` |
| `Routes` | 6 | 4 | 29 | `380217a8ea3502472d68dac8a615264448f6f974793470b3d261468cdea2aa33` |

The reports and proof sources are under `target/tv-m5-backend/`. A clean
copy of the model and `EvmRules` also built the 98-job `SymbolicEntry`
closure on Lean 4.35.0. That kernel rechecked both `SymbolicAbi.lean`
modules, all six pass modules, and the two consumer instantiations from
their sources with the same axiom allowlist. The receipt is
`target/tv-m5-lean435.log`. The external model adapters and Troy's
independent review remain open.
