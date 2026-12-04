# Close the Solar TV gaps

## M1. Refresh the corpus baseline

- [x] Pin the current compiler, Rust replay, Lean toolchain, and inputs. Recapture WETH, ERC20Mock, Morpho Blue, and StatefulRoutes. Check ABI and bytecode equality with capture on and off.
- [x] Rerun the audit and compare capture IDs with the saved baseline. Report verified, scoped, unsupported, timed-out, and failed checks per pass. Record the assumptions on scoped proofs.

All 2,295 captures have a recorded result. Lean checked 1,854 certificates,
including 11 scoped proofs. The largest open group is EVM IR `block-layout`
with 79 checks. [Pinned corpus baseline](solar-tv/docs/pinned-corpus-baseline.md)

## M2. Generalize call, creation, and gas proofs

- [x] Derive symbolic caller correspondence for `GAS`, calls with calldata or value, `CREATE`, and `CREATE2` across branches and repeated sites. Connect nested reentry to the child's captured MIR.
- [x] Prove the funded, revert, and out-of-gas paths across symbolic inputs and budgets. Replay the gas boundaries and rollback cases with pinned Rust.

**Done when** a new caller capture can be checked across its admitted input and budget domain without supplying each reached path by hand. [Caller gas proofs](solar-tv/CORRECTNESS.md#composed-caller-gas-traces)

`CallerWholeRun.fromABI` composes entry, CALL, both creation branches,
storage, and repeated calls through root settlement. The checker
discovers the reached cuts from the runtime and checks their MIR
correspondence. It covers symbolic inputs and execution meters for
completed runs in the admitted mixed-caller layout. The nonpayable
guard, funded return and revert, and exhaustion rollbacks are covered.

The fresh capture changed the CALL value from 3 to 7 and the loop bound
from two to five. Lean checked both artifacts and pinned Rust agreed on
nine cases and 18 gas boundaries in each run. The separate nested
reentry run checked the reached child MIR, callback commit, parent
rollback, and root exhaustion. `fromMIRReceipt` connects accepted child
receipts to the symbolic proof for the same ABI entry and outcome.
[ABI proof and verification record](solar-tv/CORRECTNESS.md#abi-entry-through-amsterdam-caller-settlement)

## M3. Compose internal calls and emitted bytecode

- [x] Derive stack placement, spill addresses and lifetimes, and computed return targets from emitted code. Check aliases that can overwrite saved values.
- [x] Infer caller–callee correspondence and decreasing measures for recursive paths whose state changes at every depth. Compose the resulting proofs from ABI entry through the final runtime outcome.

**Done when** the checker composes a new recursive backend capture from entry to return and rejects a changed continuation. Pin both outcomes with Rust replay. [Recursive composition](solar-tv/CORRECTNESS.md#cross-frame-proofs-for-changing-internal-calls)

The fresh Cancun capture proves the depth-two Solidity ABI path for every
starting gas budget, including ordered arguments, spill lifetimes and both
computed returns. The changed continuation reverts in pinned Rust and fails
the ABI checker. The separate rank-based proof checks a guarded direct call
for all admitted depths and budgets. Symbolic ABI composition for the
Solidity spill layout and rank inference for other recursion shapes remain
open. [Fresh capture results](solar-tv/CORRECTNESS.md#fresh-recursive-captures)

## M4. Broaden stateful and fork coverage

- [x] Generalize proofs for symbolic accounts, overlapping memory ranges, loop-carried storage, and nested commit and rollback.
- [x] Expand Amsterdam transaction and block coverage with real contract traces. Include cases that spill state gas into execution gas, refund it across frames, and carry the result through settlement.

**Done when** Lean checks the new symbolic cases and pinned Rust agrees on boundary inputs and final state. [Stateful and fork coverage](solar-tv/OPERATIONS.md#remaining-work)

Lean checked symbolic account and slot identities, copy windows, storage
counters and child settlement. The compiled sibling-call block checks
spill repayment, rollback and fee settlement. A second block uses pinned
Solady WETH for deposit, withdrawal and a failed second withdrawal. Both
agree with pinned Rust on final state and block commitments. Whole-program
symbolic correspondence remains open.
[M4 verification](solar-tv/CORRECTNESS.md#symbolic-stateful-cuts-and-compiled-amsterdam-block)

## M5. Check more of the import and backend mapping

- [x] Extend independent import correspondence checks to stateful MIR and EVM IR, ABI entry, and physical layout.
- [x] Bind the backend theorem to the exact MIR capture and runtime, then check a larger example through the `solidity-lean` and EthLib adapters. Require changed MIR, bytecode, or placement to fail the corresponding check.

**Done when** the handoff records the artifact fingerprints, kernel-checked claims, and remaining assumptions. [Backend handoff](solar-tv/BACKEND_HANDOFF.md)

The Amsterdam fixture checks stateful import and layout bindings. The
four-route Cancun fixture checks ten symbolic paths through both adapters
with the exact captured MIR and emitted bytes. Rust replay checks concrete
gas boundaries and demonstrates the effect of the changed runtime opcodes.

## M6. Test fresh programs for compiler bugs

- [x] Generate fresh programs with SolSmith and mutate real contract seeds with Fandango. Compare solc and Solar on the same fork and starting state. Also compare Solar's `-Onone`, `-Ogas`, and `-Osize` builds.
- [x] Save the replay inputs and observations for every run. Sample agreeing programs with Solar TV. The bounded run found zero new mismatches to reduce or attribute to a pass.
- [x] Keep seeds, compiler fingerprints, and replay commands in the campaign report. The existing loop wrong-code regression provides a historical control. This run found zero new cases to promote.

**Done when** a bounded campaign is reproducible and every reported compiler bug has a minimized input and independent replay. [Differential testing and reduction](fuzz/fandango/README.md#tool-entrypoints)

The Cancun run covered 28 programs, 176 sequences, and 672 calls across
solc and all three Solar modes. Lean verified 32 sampled pass captures.
[Campaign receipt and reproduction commands](solar-tv/docs/fresh-program-campaign.md)
