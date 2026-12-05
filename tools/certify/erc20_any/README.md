# UniswapV2ERC20.transfer on the any-caller route over fresh bytes

These scripts state and check one theorem about the pinned UniswapV2ERC20.transfer chain of
solidity-lean (`tools/certify/solidity-lean.rev`): the runtime bytes the pinned stage compiler
emits in this run meet `Generic.Expected` for every real caller. The proof is solidity-lean's
`CertifiedExpected.expected` and `expected_scoped` (Contracts/UniswapV2/ERC20/Certified/
TransferExpected.lean as the checkout commits it, pinned by EXPECT_PROOF_COMMIT and
EXPECT_PROOF_SHA256 and checked in place, never rewritten), transported to the restated
specification.

1. `prep.sh LEAN_DIR SOLAR_BIN TOOLS_DIR OUT` regenerates the candidate-dependent inputs (the stage
   export, the gas certificate, the backend stage proofs of transfer and the bytes certificates)
   from one pinned compiler, and records every input file's digest.
2. `run.sh LEAN_DIR SOLAR_STAGES_BIN OUT` builds solidity-lean's certify executable, emits the
   flattened port's runtime bytes with `Certified/uv2_erc20/options`, writes
   `Certified/erc20_any/{Statement,Proof,Final}.lean` with `gen.py`, builds them, runs
   `certify check-final` and writes the run manifest `OUT/run.json` with `plan.py write`: the
   checkout's HEAD, the fresh emit, the certify and solar executables, the toolchain, every input
   file's digest and every module of the final theorem's closure as check-final resolved it, with
   the digests of its `.olean`, `.olean.private` and `.olean.server` (or that they are absent).
   It prints the manifest's SHA-256 and never replaces an existing manifest.
3. `RUN_SHA256=... replay.sh OUT/run.json OUT [SHARDS] [MB]` replays the whole closure of the
   final theorem in the kernel with `certify replay`, the toolchain and upstream packages
   included, in capped cgroups (`tools/certify/admit.sh replay`, under `CERTIFY_CGROUP_PARENT`),
   and writes its receipt. It takes the checkout, certify executable, toolchain and theorem from
   the manifest, and refuses unless the manifest has `RUN_SHA256`, every recorded file still has
   its digest before and after the replay (`plan.py verify`), the modules it will import are the
   manifest's at the same oleans (`plan.py closure`) and the receipt is a replay of the manifest's
   theorem by its certify executable and toolchain (`plan.py receipt`).
4. `RUN_SHA256=... neg.sh OUT/run.json OUT` runs the mutation negatives against the manifest's
   checkout and fresh emit, refusing an OUT it cannot write or that already holds negatives, and
   unless `plan.py verify` passes before and after the cases. Each case runs under GNU time and
   `neg_check.py` judges them fail-closed: every case must appear once, a control must pass
   cleanly, and a mutation counts only when it exits 1 with exactly one error, its intended
   diagnostic and no sign of a resource limit, a signal or a setup error. The generation cases
   run `gen.py --check`, which writes nothing, on a mutated emit, a stage source, the flattened
   port and the imported AST; each mutated file is restored and checked against its digest.

`gen.py` reads every byte, digest and stage hash from the run's files; it names no selector,
slot or byte. The statement imports no proof. The kernel does not hash the sources: `src` is
solc's AST of the port (the declared frontend), and `gen.py` checks it outside the kernel. The
manifest's source digests must match the stage sources; the flattened port must be their
flattening and the bytes solar compiled (`FLAT_SHA256`, taken by `run.sh` before the emit); and
solidity-lean's importer, with the solc `scripts/verify/uniswap_v2_gen.sh` pins, run again on
those bytes must reproduce `Contracts/UniswapV2/ERC20/Source.lean` exactly. The statement binds
the stage export's bytecode to `runtimeBytes`, and `gen.py` refuses an export whose bytecode is not this run's emit. The
property, context, gas and footprint negatives are harness cases: they show the proof does not
establish the mutated specification, not that it is false.

`test_gen.py`, `test_plan.py` and `test_neg.py` check `gen.py`, `plan.py`, `neg_check.py` and
`neg.sh` on synthetic checkouts, `neg.sh` end to end with a stand-in for Lean:
`python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'`.
