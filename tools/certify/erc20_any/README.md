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
   `Certified/erc20_any/{Statement,Proof,Final}.lean` with `gen.py` and builds them. It then seals
   the build (`plan.py seal`): the import closure of `erc20_any.Final`, as the build resolved it,
   is copied with each module's `.olean`, `.olean.private`, `.olean.server`, `.ilean`, `.ir` and
   `.ir.sig` into `OUT/snapshot` (the toolchain's modules under `sys/lib/lean`, the rest under
   `lib`). Each file is a new inode created exclusively and read-only, hashed as it is written,
   and after a settle its stamp (inode, mode, links, size, mtime and ctime) goes into
   `OUT/seal.json` with its digest: a later write through any descriptor, a chmod, a rename or a
   new link changes a ctime, which no unprivileged process can set back.

   Everything that reads the snapshot then runs in `confine.py`'s private session: a new user and
   mount namespace in which the snapshot, the toolchain, the certify executable and this runner
   (`tools/certify`) are read-only bind mounts under `/var/tmp/erc20_any`, on a tmpfs only the
   session sees. A bind mount holds the directory it was made from, not its path, so renaming or
   replacing a parent outside changes nothing the session reads, and nothing outside can reach the
   mounts by a path. The session checks, through the mounts and before its command runs, that the
   snapshot is exactly the sealed files with their bytes and stamps, that the toolchain's file
   list has the SHA-256 `tools/certify/toolchain.sha256` records and that certify has its digest; it
   checks the snapshot again after the command and every stamp of the toolchain, certify and the
   runner, and publishes its files (to `OUT/session`) only if the command exited 0 and all of
   that held. In it (`session.sh run`), `certify check-final` runs on the snapshot; `gen.py --check`
   accepts the checkout's generated modules as this run's and writes the statement it generated;
   the binding (`plan.py bind`) elaborates that text again in `Certified.erc20_any.Bind` in the
   checked environment and checks that every constant `Bind.Statement` reaches is the checked
   `Final` constant of the same name, kind, type and value, that `Final.final` is a theorem of
   `Final.Statement`, that `runtimeBytes` is this run's emit byte for byte (`decide +kernel`), and
   that the claim, the statement's last conjunct, is exactly `SolidCore.Verify.Generic.Expected`
   applied to `src`, `specAny` or `specScoped` and `runtimeBytes`; it prints the module of every
   constant the claim reaches and a canonical text of each constant of `Final` it reaches. The
   claim (`plan.py claim`) elaborates the statement's definitions again, without `Statement`, in
   `Certified.erc20_any.Claim` with only the pinned modules among its imports, and prints the same
   texts and every module of its environment. `plan.py write` refuses unless the two texts agree
   (so no notation, instance or macro of an unpinned module, such as the stage export, changed
   how the claim elaborates) and every module the checked claim reaches, and every module of the
   claim's environment, is the base pins' (EXPECT_BASE_PINS: `plan.py pins` of the independently
   built and admitted solidity-lean base, the same package and toolchain, whose oleans are
   reproducible) or the recorded toolchain's, apart from the statement module, whose constants the
   texts compare. It writes the run manifest `OUT/session/run.json`: the checkout's HEAD, the
   fresh emit, the certify and solar executables, the toolchain, the seal, the pins, the session's
   outputs by name and digest, every input file's digest and every module of the final theorem's
   closure at its path in the session. It prints the manifest's SHA-256 and never replaces an
   existing session or snapshot; the snapshot is read-only, so remove it with
   `chmod -R u+w OUT/snapshot` first.
3. `RUN_SHA256=... replay.sh OUT/session/run.json OUT [SHARDS] [MB]` replays the whole closure of
   the final theorem in the kernel with `certify replay`, the toolchain and upstream packages
   included, in a session over the manifest's snapshot, toolchain and certify that runs in capped
   cgroups (`tools/certify/admit.sh replay`, under `CERTIFY_CGROUP_PARENT`), and writes its receipt.
   It refuses unless the manifest has `RUN_SHA256`, every recorded file and the snapshot still
   have their digests before and after the replay (`plan.py verify`), the modules it will import
   are the manifest's at the same paths (`plan.py closure`) and the receipt is a replay of the
   manifest's theorem by its certify executable and the session's toolchain (`plan.py receipt`).
4. `RUN_SHA256=... neg.sh OUT/session/run.json OUT` runs the mutation negatives in a session over
   the manifest's snapshot, refusing an OUT it cannot write or that already holds negatives, and
   unless `plan.py verify` passes before and after the cases. The Lean cases are `neg_check.py`'s
   table, written read-only by `neg_check.py write`, and run the session's `lean` on the snapshot
   alone; each source's digest and stamp are recorded just before it runs. Each case runs under
   GNU time and `neg_check.py` judges them fail-closed: every case must appear once, a control
   must pass cleanly, and a mutation counts only when it exits 1 with exactly one error, its
   intended diagnostic, and no sign of a resource limit, a signal or a setup error. A Lean case
   counts only when its source is still the generated case byte for byte with the stamp recorded
   before its run, and a failing one's error must be at the intended position of that source: on
   its one example's line, at the column of the proof term for a type mismatch (whose next line
   must name that term) and of the proof's `decide` for a decide failure. The generation cases
   run `gen.py --check`, which writes nothing, on a mutated emit, a stage source, the flattened
   port and the imported AST; each mutated file is restored and checked against its digest.

The session does not stop a process of the same user that can ptrace its processes: the kernel
lets such a process read and write their memory and reach their files through `/proc/PID/root`
(the snapshot, toolchain, certify and runner mounts are read-only even there, the work directory
is not). Run the checks where no other process of the user runs. The scripts and `confine.py`
the caller starts are trusted as the caller starts them; inside the session the runner is read
from its read-only mount.

`gen.py` reads every byte, digest and stage hash from the run's files; it names no selector,
slot or byte. The statement imports no proof. The kernel does not hash the sources: `src` is
solc's AST of the port (the declared frontend), and `gen.py` checks it outside the kernel. The
manifest's source digests must match the stage sources; the flattened port must be their
flattening and the bytes solar compiled (`FLAT_SHA256`, taken by `run.sh` before the emit); and
solidity-lean's importer, with the solc `scripts/verify/uniswap_v2_gen.sh` pins, run again on
those bytes must reproduce `Contracts/UniswapV2/ERC20/Source.lean` exactly. The statement binds
the stage export's bytecode to `runtimeBytes`, `gen.py` refuses an export whose bytecode is not
this run's emit, and the binding checks the built module's `runtimeBytes` against it. The
property, context, gas and footprint negatives are harness cases: they show the proof does not
establish the mutated specification, not that it is false.

`test_gen.py`, `test_plan.py`, `test_confine.py` and `test_neg.py` check `gen.py`, `plan.py`,
`confine.py` (in real namespaces, skipped where unprivileged ones are unavailable),
`neg_check.py` and `neg.sh` on synthetic checkouts, `neg.sh` end to end in a session over a sealed
snapshot with a stand-in for the toolchain's `lean`:
`python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'`.
