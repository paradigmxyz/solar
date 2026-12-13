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

The joint certificate for each fixture is generated as `ModelSteps.lean`,
`ModelPaths.lean`, and `ModelAdapters.lean`. `AdapterRoutes` adds
`ArtifactBinding.lean`. The certificate imports the pinned
`solidity-lean` lowered MIR interpreter, EthLib's Cancun frame interpreter,
and the existing `SymbolicAbi` certificate. It supplies a backend theorem
for Troy's source-to-bytecode composition in #2764.
[Solar #2764](https://github.com/paradigmxyz/solar/pull/2764)

- `stage_bound` checks the translation of the captured first-lowered MIR
  function table and entry ID to a `SolarTV.MIR.Lowered.Module` from
  `solidity-lean`. `mir_adapter` checks its fuel-free result via
  `moduleLayer.result`, including preservation of storage, transient storage
  and the event history.
- `runtime_bound` checks the precise byte image. `eth_adapter` proves the
  outcome of EthLib's `runFrame` by checking the native steps, their exact
  gas charges, and exhaustion at the first unpaid step. The proofs also
  preserve EthLib's transaction state and substate.
- `bytecode_to_mir` gives both observation equalities via `SymbolicAbi.backend`.
  `full_composition` gives the resulting equality between EthLib and the
  metered `solidity-lean` result. Their common observation includes exit
  status, return or revert bytes, and remaining frame gas.

The theorem takes the same message calldata and value on both sides and
requires its code to equal the captured runtime. It quantifies over all
starting gas, the incoming state and substate, and the two models'
arbitrary external-call handlers. These fixtures perform no external calls
or state writes. The common observation can therefore be used with
independently specified initial state mappings for these fixtures. MIR is
unpriced and `meterSource` uses the path's kernel-checked bytecode debit list.
`AbiBackendConsumer.lean` remains the abstract interface for other adapters.
[`AbiBackendConsumer.lean`](tools/proofs/AbiBackendConsumer.lean)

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

### Exact captures and physical layout

`AdapterRoutes` exercises four selectors with boolean and address checks,
payable and nonpayable entry, wrapping subtraction, and XOR. Use
`BackendAdapter.artifact_composition` to consume its certificate. It binds
the executed lowered MIR module to the independently decoded typed capture,
the finalized EVM IR graph to its independent export, and the assembled
runtime to the code used by the EthLib adapter. It checks selector agreement
and composes runtime and MIR outcomes for arbitrary calldata, value, and
frame gas within the supplied EthLib limit. The observation includes success,
revert, out-of-gas, return or revert bytes, and remaining gas.

The Amsterdam `AmsterdamStateful` import check uses actual MIR and finalized
EVM IR with storage, a loop, overlapping memory copy, logs, and child calls.
It checks the complete typed MIR table and entry ID, the reachable EVM IR
graph, and assembly to the exact runtime. Lean recomputes label offsets,
PUSH widths, and emitted jump destinations for both fixtures. The checks
reject a changed MIR operation or operand, a changed runtime opcode, and a
redirected physical label operand. Both runs compare ABI and both bytecode
images across ordinary compilation, capture, and the finalized EVM IR dump.

The boundary still includes compiler provenance, the canonical text decoders,
the opcode catalog and the Lean execution models. The assembly fragment covers
ordinary direct labels and PUSHes. Tables, embedded data, linker patches and
general computed transfers have separate proof obligations. The joint adapter
certificate covers a state-preserving runtime. Extending the common observation
and simulation to arbitrary storage changes, child calls and full transactions
remains open. The stateful import certificate establishes artifact bindings.

### Reproduce the joint certificate

Check out the pinned `solidity-lean` revision and provision its Lake
dependencies. Run from the compiler checkout with the recorded compiler and
replay binaries. The driver stages the local Lean sources under
`SolarTVBackend` and `BackendRules` so the two packages can share a kernel
without colliding. It checks the three fixtures serially under Lean 4.35.0.

```sh
base="$PWD/target/tv-model-adapters"
PYTHONPATH=solar-tv uv run --locked --all-packages python \
  solar-tv/tools/check_model_adapters.py \
  --solar target/debug/solar --replay target/debug/solar-tv-replay \
  --solidity-lean "$base/solidity-lean" --backend-cache "$base/backend" \
  --output "$base/joint-m5"

LEAN_NUM_THREADS=1 PYTHONPATH=solar-tv uv run --locked --all-packages python \
  solar-tv/tools/check_artifact_import.py \
  --solar target/debug/solar --replay target/debug/solar-tv-replay \
  --output "$base/stateful-m5"
```

Choose a fresh output directory. Import `ModelAdapters` from the selected
fixture's output directory. Each fixture's report records its compiler,
replay, first-lowered MIR and runtime fingerprints, path count, and kernel
axiom checks. Pass `--fixture AdapterRoutes` to check only the larger joint
example. The Amsterdam import run uses the Solar TV Lean 4.34.1 toolchain.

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
`target/tv-m5-lean435.log`.

### Joint certificate receipt

Lean 4.35.0 checked `BackendAdapter.full_composition` for all five `Entry`
paths and all six `Routes` paths. Both captures match the first-lowered
MIR and runtime hashes above. The kernel accepted `propext`,
`Classical.choice`, and `Quot.sound` for each composition. After the
`Routes` guard proof was generalized, the driver regenerated all three
checked `Entry` modules byte for byte.

| Fixture | Receipt | `report.json` SHA-256 |
| --- | --- | --- |
| `Entry` | `target/tv-model-adapters/twentieth/Entry/report.json` | `d98069ea053a8982a7319613177a18504f626cb217bac92d5bc6023ccebe56e9` |
| `Routes` | `target/tv-model-adapters/verified/Routes/report.json` | `e217d1fe14c55e77da4bfd072c2fd493531895e2d47004fc4cece45199a44fb7` |

### Exact-artifact verification receipt

The compiler was `0.8.36+commit.9bea5bd1.solar.0.3.1-dev`. The native tools
were built with Rust 1.100.0 and the replay pins `evm2` at
`7c9f3b6deb23005fc84596ba1b13a6492d942014`.

| Artifact | SHA-256 |
| --- | --- |
| Compiler | `ce872f0809c59fa08554e8b2b97c1f3897c1ba0b481a67c9df8c5f47edb06f48` |
| Rust replay | `e6c90a2f73d91585e9a384b96cbf618f4f875b34f408929bfb95ed792c143973` |
| `AdapterRoutes.sol` | `7ed7ed4a6c97d1c93b52228c7031005ea96ffbab0db4178f3edba6e32ea06b54` |
| `AdapterRoutes` first lowered MIR | `4bede29a734c915603fb2e6f5dbf61d64f50b682df7512a588b7dd02a0d4352f` |
| `AdapterRoutes` finalized EVM IR | `f583bcf3a4bab6d6a71488d55f2793a697ed78c71a1ce3ff5a4e3a7781e40df5` |
| `AdapterRoutes` creation | `c1c48c3dfd4111909e2379a9bdb79c12b83f9c8d5fcb919e10662a8dda58bd54` |
| `AdapterRoutes` runtime | `aaf59b5f94436e13500de74f2c2c7f133bfd6955ff709e21a2628c2ce5f14c23` |
| `AmsterdamStateful.sol` | `095343eb1b97e8ba939ca90ac656b84137b3df9be0a45abc2724cf2f23ef3afb` |
| `AmsterdamStateful` first lowered MIR | `ed1a17c034a1bca3cb7e6b70151a86ff6c561b0451e589ba742e3294783517ad` |
| `AmsterdamStateful` finalized EVM IR | `6c3d4068af1e45b2d0344e60fa4bc2414e6d4d3c31612c8a037eccd403717e66` |
| `AmsterdamStateful` creation | `8fc2b3a3d61427b73555cd3f64196cd44c27fa88b1cbfea46ecea0dfb4962e55` |
| `AmsterdamStateful` runtime | `8620d758f8f646bb17e240b8bf9ebf9f9975560392ae1cdaf3fd10a2e1128e56` |

Lean 4.35.0 checked all ten `AdapterRoutes` paths and the exact-artifact
composition with `propext`, `Classical.choice` and `Quot.sound`. The Rust
MIR interpreter checked 11 concrete inputs. Rust also ran the runtime below,
at, and above the Lean-derived threshold for each input, for 33 runs. Two
value-bearing calls checked the payable and nonpayable routes and their balance
effects. At 149 gas the XOR route returned `0xe2`. Replacing its `RETURN` with
`REVERT` changed the exit and preserved the payload.

Lean 4.34.1 checked the Amsterdam import equalities, exact layout, and
three negative controls. The imports use no axioms and the layout and
negative checks use `propext`. Pinned Rust replay confirmed that the original
runtime increments persistent slot zero from 10 to 11. Replacing the `SSTORE`
at PC 134 with `TSTORE` leaves persistent slot zero at 10 and changes the
returned counter to 10.

The generated Lean modules, compiler captures, exact runtime and replay
observations are retained under `target/tv-m5-boundary.2ldky1/`.

| Fixture | Report within that directory | Report SHA-256 |
| --- | --- | --- |
| `Entry` | `verified-joint/Entry/report.json` | `6a57572895e80b435fcd019eae91b357ddba60605a1b4d666cb779cea15b8e60` |
| `Routes` | `verified-joint/Routes/report.json` | `71b95254a8e41ed7ec116a9d9c9f43754b5fe22075f1881f7fa9bb85165ed0d2` |
| `AdapterRoutes` | `verified-joint/AdapterRoutes/report.json` | `17e250f070184f98bac56604faf0ea991f66c4a00801263fec17e3403f2b6a21` |
| `AmsterdamStateful` | `verified-stateful/report.json` | `1fc9965f20cb812bc54ad1d292ac187726c17ed846d5390f670deb0ded2a6139` |

Troy's independent reproduction and review remain open.
