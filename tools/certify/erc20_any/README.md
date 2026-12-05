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
2. `run.sh LEAN_DIR SOLAR_STAGES_BIN OUT` builds solidity-lean's certify executable, freezes the
   flattened port once into a private read-only copy whose digest is the run's, emits that copy's
   runtime bytes with `gen.py --options` (`-Ogas --evm-version osaka`, which
   `Certified/uv2_erc20/options` must equal) on solar's standard input with an empty environment,
   writes `Certified/erc20_any/{Statement,Proof,Final}.lean` with `gen.py --flat` on the same copy
   and builds them. It then seals
   the build (`plan.py seal`): the import closure of `erc20_any.Final`, as the build resolved it,
   is copied with each module's `.olean`, `.olean.private`, `.olean.server`, `.ilean`, `.ir` and
   `.ir.sig` into `OUT/snapshot` (the toolchain's modules under `sys/lib/lean`, the rest under
   `lib`). Each file is a new inode created exclusively and read-only, hashed as it is written,
   and after a settle its stamp (inode, mode, links, size, mtime and ctime) goes into
   `OUT/seal.json` with its digest: a later write through any descriptor, a chmod, a rename or a
   new link changes a ctime, which no unprivileged process can set back.

   Everything that reads the snapshot then runs in `confine.py`'s private session: a new user and
   mount namespace with its own tmpfs under `/var/tmp/erc20_any`. The session copies every file it
   uses (the snapshot, the toolchain's `bin` and `lib/lean` without static libraries, the certify
   executable and this runner, `tools/certify`) into new files on tmpfs mounts only it sees,
   hashing the bytes as it writes them, and checks those digests against the seal, the SHA-256
   `tools/certify/toolchain.sha256` records for the toolchain's file list and certify's digest.
   No process outside has a descriptor or a mapping of a copy, so no rename, write, shared mapping
   or link to an original, during the session or before, changes what it reads: an original
   changed while it was copied gives a copy whose digest is refused. The copies are then remounted
   read-only and the command runs without capabilities, so it cannot make them writable again.
   After the command the mounts must still be read-only and the snapshot's copy is checked again;
   the session publishes its files (to `OUT/session`) only if the command exited 0 and all of that
   held. The copies are memory: the snapshot, the toolchain's `bin` and `lib/lean` and the runner.

   With `--gen` the session also copies the pinned solar executable and the frozen port onto its own
   read-only tmpfs (checked against `--solar-sha` and `--flat-sha`, and again once read-only, with
   both digests in `confine.json`), and first runs the generation itself, from Python and never
   through a shell: each of its two processes in a new PID namespace, without capabilities, with
   the session's root read-only and a fresh tmpfs its only writable place. The session reads its
   copy of the port once, checks those bytes against `--flat-sha` and gives exactly them to its
   solar on its standard input (`solar ... -`, from an empty directory, with `PATH` and `LANG`
   alone), so the recorded digest is of the bytes solar read; then GNU time runs `gen.py --check
   --flat` (`python3 -I`) on that same copy, which accepts the checkout's generated modules as
   this run's and writes the statement it generated, so the bytes, the imported AST and the statement all come from one frozen source
   whatever the checkout's file holds meanwhile (`plan.py write` also requires the checkout's file
   and the solar it records to have the session's digests); every process it started dies with its
   namespace, and exactly its outputs (the emit, the statement, its log, time and step line) are
   copied into the work directory, with their digests in `confine.json`, which must still hold after
   the run (the steps file need only still begin with its line). It runs the importer, the frontend
   it runs (`scripts/solc_ast_to_lean_source.py` and the `scripts/harness_cache.py` it loads) and
   the solc recipe only with the SHA-256 `gen.pins` records for each, from a private copy in
   `TMPDIR` of the bytes it checked (the stage sources, the flattened port and solc among them),
   with no `PYTHON` or `CONTEST_` variable of the caller and the frontend's solc AST cache off, so
   solc parses the copied port every time.
   No process of the session gets the caller's environment: besides the session's own variables,
   `PATH=/usr/bin:/bin` and `LANG`, the command keeps only the `ERC20_ANY_` variables,
   `RUN_SHA256` and `LEAN_NUM_THREADS`, so no `BASH_ENV`, `ENV`, exported function, `CDPATH`,
   `SHELLOPTS`, `LD_` or `PYTHON` variable reaches a bash or python process there. The programs the
   session starts (`unshare`, `setpriv`, `mount`, `umount`, GNU `time`, `bash`, `python3`) are run
   by absolute path, must be root's, and their digests go into `confine.json` and are checked again
   after the command; a command of `bash` runs as `bash --noprofile --norc`. `confine.py` itself
   runs in the namespace as that `/usr/bin/python3`, whichever interpreter started it, refuses to
   run as any other and records the one it runs as (`python` in `confine.json`). Every python the
   session's helpers start, inline code included, is `/usr/bin/python3 -I`, so no module of the
   checkout, their working directory, is imported in place of the standard library's.
   Then (`session.sh run`) `plan.py preflight` refuses, before any `lean` process, a snapshot whose
   `sys` tree, on Lean's search path, is not the recorded toolchain's (every file under
   `sys/lib/lean` with the toolchain's digest at the same path, and each module with exactly the
   toolchain's files beside its `.olean`), and a snapshot module that has a toolchain module's
   name. Then, in this order:
   - `certify check-final` reads the snapshot's modules as data (no code of theirs runs);
   - the binding (`plan.py bind`) is a `lean` process that imports Lean alone and reads the
     checked environment from the snapshot as data (`loadExts := false`), so no initializer, macro,
     elaborator or attribute of the snapshot's modules runs or is in scope. It refuses unless the
     statement module's sealed `.olean` was built with exactly the imports of the statement
     `gen.py --check` generated (the module header's list, compared with that text's imports as
     Lean parses them, flags included). It checks that
     `Final.final` is a theorem of `Final.Statement` and that the claim, the statement's last
     conjunct, is exactly `SolidCore.Verify.Generic.Expected` applied to `src`, `specAny` or
     `specScoped` and `runtimeBytes`. Then, for the whole of `Final.Statement`, every conjunct,
     it prints the module of every constant it reaches, a canonical text of each constant of
     `Final` it reaches (a reached constant of the statement module must be one of them) and the
     name and type of each stage export constant it names (the bytecode and manifest fields),
     which must be a definition of its generated module (`uv2_erc20.gen.UniswapV2ERC20.Bytecode`
     or `.Manifest`, which the statement module must import; one defined anywhere else, the
     statement module among them, is refused) and whose value and module it does not follow;
   - the listing of the claim's environment (`plan.py claim-env`), read as data the same way;
   - `plan.py pinned`: every module of that environment is the base pins' (EXPECT_BASE_PINS:
     `plan.py pins` of the independently built and admitted solidity-lean base, the same package
     and toolchain, whose module files are reproducible) or the recorded toolchain's, each file Lean
     opens for it: `.olean`, `.olean.private`, `.olean.server`, `.ir` and `.ir.sig` (the `.ir`
     files hold the code the interpreter runs for the module);
   - only then the claim (`plan.py claim`), the one `lean` process that imports modules and so runs
     their code: it elaborates the statement module's whole text again, `Statement` included, in
     `Certified.erc20_any.Claim` with only the pinned modules among its imports and each stage
     export constant the statement may name declared as an axiom of its type (the generated
     modules that define them are not pinned), and prints the same texts for `Statement` and
     every module of its environment. A statement naming any other stage export constant is
     refused before it runs.

   `plan.py write` refuses unless the two texts agree (so no notation, instance or macro of an
   unpinned module, such as the stage export, changed how the claim elaborated in the build; the
   texts hold `runtimeBytes`, which the claim elaborates from the generated statement, this run's
   emit byte for byte), the claim's environment is the one listed and pinned before it ran, and
   every module the checked claim reaches is the base pins' or the recorded toolchain's, apart from
   the statement module, whose constants the texts compare, and the stage constants' names and
   types agree. So the checked `Statement` is, conjunct for conjunct, the one elaborated from
   pinned modules, with only the stage constants' values left to the build; the bytes conjunct
   binds the bytecode's to `runtimeBytes`. It writes the run manifest `OUT/session/run.json`: the checkout's HEAD, the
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
(the copies are read-only even there, the work directory is not). Run the checks where no other
process of the user runs. The scripts and `confine.py` the caller starts are trusted as the caller
starts them; inside the session the runner is read from its read-only copy. The negatives' Lean
cases import the snapshot's modules and so run their code; they are not part of the claim.

`gen.py` reads every byte, digest and stage hash from the run's files; it names no selector,
slot or byte. The statement imports no proof. The kernel does not hash the sources: `src` is
solc's AST of the port (the declared frontend), and `gen.py` checks it outside the kernel. The
manifest's source digests must match the stage sources; the flattened port must be their
flattening and the bytes solar compiled (`FLAT_SHA256`, taken by `run.sh` before the emit); and
solidity-lean's importer, with the solc `scripts/verify/uniswap_v2_gen.sh` pins, run again on
those bytes must reproduce `Contracts/UniswapV2/ERC20/Source.lean` exactly. The statement binds
the stage export's bytecode to `runtimeBytes`, `gen.py` refuses an export whose bytecode is not
this run's emit, and the compared claim texts hold the built module's `runtimeBytes`. The
property, context, gas and footprint negatives are harness cases: they show the proof does not
establish the mutated specification, not that it is false.

`test_gen.py`, `test_plan.py`, `test_confine.py` and `test_neg.py` check `gen.py`, `plan.py`,
`confine.py` (in real namespaces, skipped where unprivileged ones are unavailable),
`neg_check.py` and `neg.sh` on synthetic checkouts, `neg.sh` end to end in a session over a sealed
snapshot with a stand-in for the toolchain's `lean`:
`python3 -m unittest discover -s tools/certify/erc20_any -p 'test_*.py'`.
