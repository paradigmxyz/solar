# What is proved

This page states what the certified-translation work proves about the bytecode the compiler
emits, and what it does not. Each claim names a Lean theorem at a pinned commit and the receipt of
a run that checked it. A claim without both is listed as open work, not as a result, and a result whose files are not
committed yet says so. The page is
kept current as work lands: when a result changes, this page changes in the same pull request.

Terms used below:

- **The pipeline.** The compiler lowers Solidity through its HIR (the checked syntax tree) to
  MIR (a typed SSA IR), then to EVM IR (basic blocks of opcodes), then assembles the bytes. With
  `-Zemit-lean-stages` it exports each MIR and EVM IR stage, and the bytes, as Lean definitions.
- **solidity-lean.** The repository with the Lean side: the source semantics, the proofs about
  each stage, and one directory per certified contract under `Certified/<name>`.
- **The driver.** [scripts/certify](../scripts/certify) and [tools/certify](../tools/certify), which
  compile a contract, write the Lean proofs for that run, build them and run every check.
- **The published statement.** One Lean proposition per contract, fixed by the driver from the
  contract's `shape.json` (which names the precondition, allowed statuses, postcondition and gas
  bound) and the run's bytes, in `Certified/<name>/Statement.lean`. The theorem
  `Certified.<name>.Final.final` proves it.
- **Status.** Whether a call succeeded, and with what output: a result's observable success flag
  and return data.
- **The kernel.** Lean's kernel, which re-checks every proof term. Checking a proof trusts
  neither Lean's elaborator, its tactics nor compiled code.
- **The receipt.** `Certified/<name>/record.json`, written by the run that checked the theorem.

## Pins

| What | Pin |
|---|---|
| Compiler (this repository) | `6cd28f94e76e25c7355f4f90e9db86f73c38bc4c` for the legacy runs below, `942b3668d90457c2c7796833169846b27180a2b9` for the whilesum run |
| solidity-lean, the Lean side | `863ac7ed38e495a6e86934b2a3e3ad2fcd7123d2`, from [solidity-lean.rev](../tools/certify/solidity-lean.rev); `0751c3cc4a99ca775628d758be813af85921ab66` for the runs below |
| solidity-lean for the generic driver | `46492dc3e4eb4f99f45b7f8e33af72d56d01bd49`, from [solidity-lean.shell.rev](../tools/certify/solidity-lean.shell.rev), read by [generic.py](../tools/certify/generic.py) and [scripts/certify](../scripts/certify) only |
| Translation checker for [scripts/translate](../scripts/translate) | [`507d4b58246089b810902851938227e7aaa6b946`](https://github.com/paradigmxyz/solidity-lean/tree/507d4b58246089b810902851938227e7aaa6b946/scripts/translation) from [solidity-lean.translation.rev](../tools/certify/solidity-lean.translation.rev). [Usage and limits](../crates/certify/README.md#source-to-bytecode-translation). This separate proof path does not change any result below. |
| Lean | `leanprover/lean4:v4.35.0` ([lean-toolchain](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/lean-toolchain)) |
| Mathlib | `v4.35.0`, `56a005855ea17e0b0958f73ec801ae140b0a1679` |
| EthLib | `2cd5d14a6a2f6fd22ef6b68423e45cfa3a21001a` |
| EVMYulLean | vendored from `b08573c65e33feb5331abe2b7c1d76be89bb8eff`, changed only where Lean 4.35 rejects it ([vendor/README.md](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/vendor/README.md)) |
| solc, for the source AST | 0.8.35, by sha256 in [pins.json](../tools/certify/pins.json) |
| Compiler options | `-Ogas --evm-version osaka` |

[pins.json](../tools/certify/pins.json) also holds the digests of the Lake packages and of the
solar-verify binary that exports specifications. z3 is not pinned. No result below depends on an
answer from z3 (see the trusted base).

## What is related

Three things, all fixed by the pins above.

**The source.** The meaning of a Solidity contract is SolidCore, a Lean semantics of a subset of
Solidity. Pinned solc parses the contract, and
[solc_ast_to_lean_source.py](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/scripts/solc_ast_to_lean_source.py) translates its AST into
SolidCore syntax. SolidCore's type checker must accept the result, and its interpreter defines a
run (`Source.run` at a fixed fuel, [Statement.lean:79-108](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/SolidCore/Refinement/Statement.lean#L79-L108)).
The compiler's own front end is never the source of truth: nothing below depends on its HIR
being right.

**The machine.** The EVM is EthLib's `processMessage` (EthLib is a Lean model of Ethereum's execution layer) at
the Fusaka fork, the fork of the `osaka` EVM version the compiler targets, with gas metered as a
natural number. `Final.Target.runWith gas code call`
([Final.lean:412-439](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Final.lean#L412-L439)) runs `code` on one message frame with
`gas` gas, in a fixed world: the contract at `0x1000` holding the call's storage, the caller at
`0x2000`, and a fixed block and transaction
([Statement.lean:125-159](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/SolidCore/Refinement/Statement.lean#L125-L159)). It observes
success, return data, logs (only on success) and the contract's storage.

**The bytes.** Each statement is about the exact runtime bytecode of one compiler run. Its first
conjunct is `code.data.toList.map (·.toNat) = runtimeBytes`, where `code` is the bytecode the
compiler exported with `-Zemit-lean-stages` and `runtimeBytes` is the literal
[final.py](../tools/certify/final.py) writes from the bytes the same run compiled. The kernel
checks the equality by evaluation.

## The statement

The four obligations every published statement is built from are defined in [Verify/Shapes.lean](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Shapes.lean#L40-L72), over
a source semantics `S` and program `p`, the bytecode `code`, a precondition `Valid` on calls,
the allowed statuses `Allowed`, a postcondition `Post` and a gas bound `G`:

```lean
def Inert (call : Call) (obs : Observable) : Prop :=
  obs.success = false ∧ obs.storage = slotValue call.storage ∧ obs.logs = []

def Equiv (S : Sem) (p : S.Prog) (code : ByteArray) (Valid : Call → Prop) : Prop :=
  ∀ gas, gas < 2 ^ 256 → ∀ call, Valid call → ∀ obs, Final.Target.runWith gas code call = some obs →
    S.run p call = some obs ∨ Inert call obs

def Terminates (S : Sem) (p : S.Prog) (Valid : Call → Prop)
    (Allowed : Call → Observable → Prop) : Prop :=
  ∀ call, Valid call → ∃ obs, S.run p call = some obs ∧ Allowed call obs

def Meets (S : Sem) (p : S.Prog) (Valid : Call → Prop) (Post : Call → Observable → Prop) : Prop :=
  ∀ call, Valid call → ∀ obs, S.run p call = some obs → Post call obs

def Resources (S : Sem) (p : S.Prog) (code : ByteArray) (Valid : Call → Prop)
    (G : Call → Nat) : Prop :=
  ∀ call, Valid call → G call < 2 ^ 64 ∧
    ∀ gas, G call ≤ gas → gas < 2 ^ 256 → Final.Target.runWith gas code call = S.run p call

structure Certified (S : Sem) (p : S.Prog) (code : ByteArray) (Valid : Call → Prop)
    (Allowed Post : Call → Observable → Prop) (G : Call → Nat) : Prop where
  inhabited : ∃ call, Valid call
  equiv : Equiv S p code Valid
  terminates : Terminates S p Valid Allowed
  meets : Meets S p Valid Post
  resources : Resources S p code Valid G
```

In words: at every gas below `2^256`, every result of the bytes on a valid call is the source's
result or a failure that changes nothing (`Equiv`). The source ends on every valid call with an allowed
status (`Terminates`). Every source result meets the postcondition (`Meets`). The gas bound `G call` is
below `2^64`, and at every gas from the bound up to `2^256` the bytes give exactly the source's result
(`Resources`). Running out of gas and an empty
revert look the same to the observer, which is why `Resources` asks for the source's exact result
rather than for "no out of gas".

`Certified.bytecode_total` ([Shapes.lean:92-101](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Shapes.lean#L92-L101)) restates
the bundle about the bytes alone: at every gas from the bound up to `2^256`, every valid call ends, with an allowed status,
meeting the postcondition. `Certified.agree` gives source and bytes the same observable there.

Weaker shapes exist, and a run reports which one it reached:

- `Functional` ([Shapes.lean:76-81](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Shapes.lean#L76-L81)) drops `Resources`. It is
  never reported as the strongest status.
- `Compiled` ([ShapeGeneric.lean:76-81](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/ShapeGeneric.lean#L76-L81)) has no
  specification: any status is allowed, and its equivalence admits an inert failure only below
  the gas bound (`EquivG`).
- `OpenFunctional` ([ShapeOpen.lean:121-132](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/ShapeOpen.lean#L121-L132)) quantifies
  over admitted outside worlds for contracts that read other accounts. Its equivalence also lets the bytes
  give a result from a world outside the admitted ones, and it has no `Resources`, so it is never
  the strongest status.

A statement from the generic driver's straight-line route whose specification solar-verify
exports also carries `NonVacuous`, generated per contract
(for example [events/Statement.lean:40-45](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Certified/events/Statement.lean#L40-L45)): some
valid call has an observable the postcondition rejects, and some valid call has a revert the
allowed statuses reject. It does not say the source produces either: it says neither predicate
is trivially true, so a postcondition of `True` and an allowed set of everything fail it. The
bounded loop route (whilesum, below) proves only the postcondition half: it takes no
`@custom:succeeds-if`, so every revert is allowed.

`Valid` for the generic driver ([generic.py](../tools/certify/generic.py), which takes any contract in the
supported subset without per-contract proofs) is `genericValid`
([ShapeGeneric.lean:168-169](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/ShapeGeneric.lean#L168-L169)): one of the listed
functions, ABI-encoded with argument words below `2^256`, any value, and any storage that holds
every slot the constructor writes. These rules are for the straight-line route. The bounded loop
route's valid calls are narrower: the loop function's selector, `uint256` argument words, no
value, any storage, and the loop's limit at most the iteration bound K.

## How a specification reaches the bytes

The bytes are related to the source in stages, each a kernel-checked theorem:

1. **Source to MIR.** `Generic.Stage.check`
   ([Stage.lean:187-189](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/SolidCore/Refinement/Generic/Stage.lean#L187-L189)) evaluates, in
   the kernel, that each function's erased SolidCore body and the compiler's first lowered MIR
   agree as symbolic trees. `stageAt` turns a passing check into a `Stage` from SolidCore to MIR
   on every covered call.
2. **MIR to the final EVM IR.** For each pair of consecutive exported stages,
   [certify.py](../tools/certify/certify.py) writes a symbolic-execution proof that both runs end
   in the same result, and composes them.
3. **EVM IR to the bytes.** An assembly checker (`AssembleLoop.checkL`) walks the bytes against
   the final EVM IR, from a certificate the driver infers and the kernel re-derives. It also gives
   the gas bound: 22100 gas per executed item plus memory, which is coarse.
4. **Composition.** `Shapes.compiled_of`
   ([ShapeGeneric.lean:136-164](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/ShapeGeneric.lean#L136-L164)) composes the three into
   `Compiled`.
5. **The specification.** solar-verify exports the contract's NatSpec specification to Lean
   (`--emit-lean-spec`). `Compiled.certified_of_holds`
   ([ShapeSpecExport.lean:69-74](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/ShapeSpecExport.lean#L69-L74)) turns a Lean proof
   that the source meets it into `Certified` with `bundlePost` as `Post` and `bundleAllowed` as
   `Allowed`. The proof is Lean, written by [spec_connect.py](../tools/certify/spec_connect.py);
   solar-verify's own SMT verdict is not used.

Loops need a cut point per back edge, with an invariant and a ranking function. They are found by
untrusted inference ([loop_infer.py](../tools/certify/loop_infer.py), Spacer and interval bounds),
and the kernel checks the resulting obligations. A discovery tool's answer is input to a proof,
never evidence. A `while` loop with no counted shape takes the abstract-exit route
([loop_cuts.py](../tools/certify/loop_cuts.py)): the invariant is the loop's
`@custom:invariant`, the ranking function is read from its condition, and
`final_of_absV_spec` ([FinalSpecA.lean:31](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Verify/LoopSource/Multi/FinalSpecA.lean#L31))
joins the kernel-checked obligations to the exported specification. Its statement covers only
calls whose loop runs at most an iteration bound K.

## How a run is checked

[scripts/certify](../scripts/certify) checks one contract. It is not a certifying path: it neither
requires nor verifies the compiler's recorded build provenance, so it cannot show that the binary
was built from a clean tree, and no record it writes counts as a result on this page. The Rust
driver (`crates/certify`) is to replace it as the record writer. Regeneration through it is pending: it
calls the checker's `modules` command, which the checker at solidity-lean `0751c3cc` did not
expose; the driver now pins `863ac7ed3`, which does. The Rust driver writes schema 2.6 and reads 2.0 to 2.6, refusing an earlier
document 2.6 cannot state; 2.2 added each lake package's content digest to the pins, 2.3 the
source closure's digest, each source loop's parent and exits, and the loop that a loop's leaves or
candidate invariant are about, and 2.4 solc's closure units, the spec export's closure, `mod` in
the tree words, the source differential and the non-vacuity companions, and 2.5 the
`asm_cert` routes `runContexts`, `knownContexts` and `boundedMemory` and its memory bound, and
2.6 each Lean module's own budget in the request. The checker at
`0751c3cc` reads exactly 2.1; the checkers at `46492dc3e`, the generic driver's pin, and
`863ac7ed3`, the Rust driver's, read 2.4 to 2.7. `scripts/certify` stops with an error when a
step below fails. It uses the pinned
solidity-lean checkout and a compiler built from this checkout's committed sources (outside CI a
`CERTIFY_ALLOW_*` override can relax either, and the record then lists it as a caveat), compiles the
contract, checks that exporting the stages leaves the bytes unchanged and that the bytes equal the
committed `bytecode.hex` when one exists, writes and builds the proofs, and audits every theorem's
axioms. When the contract's directory has a `shape.json`, it then writes the published statement
(`Statement.lean`) from `shape.json` and this run's bytes, and `Final.lean`, whose theorem
`Certified.<name>.Final.final` proves it, and builds both.

The published statement then passes `certify check-final`
([CheckFinal.lean:170-260](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Certify/Audit/CheckFinal.lean#L170-L260)), which reads the
compiled environments with nothing but Lean imported. It requires that the statement is a
definition in its own module that imports no proof, that `final` has exactly that type, that the
statement is not `True`, and that `final` and everything under the contract's namespace use only
`propext`, `Classical.choice` and `Quot.sound`. Its
[premise audit](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Certify/Audit/Premises.lean)
checks the premises it recognizes. None of the legacy receipts was checked with it; whilesum's
`check-final` ran it before reporting the bytes fresh, but its receipt does not keep the
audit's detailed output. It refuses a
statement that assumes a runner or model premise, and one that assumes a hash,
separation or environment premise unless something witnesses that all of the statement's
premises can hold together: a claim the statement makes outright, or a theorem from the run in
the final proof's replay closure. `certify replay`
([Replay.lean](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Certify/Audit/Replay.lean)) replays the whole closure down to `Init` from an
empty environment in memory-capped workers, refusing `sorryAx`, `Lean.ofReduceBool`,
`Lean.trustCompiler` and any other axiom. Given the run's bytes, `check-final` also checks that the statement's
`runtimeBytes` literal is exactly those bytes and that every shape it applies takes `code`. Both
the loop route and `scripts/certify` pass the bytes, and `scripts/certify` stops unless the checker
reports that the gate ran.

At the pinned checker `check-final` and `certify replay` also require the statement's non-vacuity
companion: `Certified.<name>.Final.Satisfiable`, the instance of every hypothesis of the statement
together (`certify_sat%`), defined in a module that imports neither the proof nor `Final.lean`, and
a theorem `satisfiable` proving it with only the three axioms
([NonVacuity.lean](https://github.com/paradigmxyz/solidity-lean/blob/46492dc3e4eb4f99f45b7f8e33af72d56d01bd49/Certify/Audit/NonVacuity.lean)).
For the generic driver's expected statement, [final.py](../tools/certify/final.py) writes both as
`Satisfiable.lean` and `Companion.lean`, and `Final.lean` imports the companion.

Without constructor arguments, final.py also writes `Headline.lean`, which states what
`Final.Statement` means end to end
([Headline.lean](https://github.com/paradigmxyz/solidity-lean/blob/46492dc3e4eb4f99f45b7f8e33af72d56d01bd49/Verify/Generic/Headline.lean)).
Its theorem `Certified.<name>.Final.headline : Headline src spec code` takes the source and the
spec to the exact code. Its theorem `nonVacuous : Headline.NonVacuous spec code` states that the
headline says something of the code. Both follow from `final` by `headline_of_expected` and
`nonVacuous_of_expected`, and `Spec.assumed_of_nil` discharges the spec's empty assumptions.
`endToEnd : HeadlineStatement` states both as one definition. After the replay,
`scripts/certify` builds the module in the sandbox, audits the three theorems and checks that
headline and nonVacuous bind the fresh export. The kernel then replays the closure of `endToEnd`
with its companion, as it replays final's, so every constant the end-to-end theorems reach is
replayed in the run; the receipt is the record's `headline_replay`, and generic.py rejects a
record that claims the generic headline without that receipt in full, its statement and closure
sha256 included. `--replay` compares both digests with the fresh run's receipt. Final's closure must be
unchanged after the build and the replay. The run records headline and nonVacuous as its
end-to-end theorems (`generic, from` the final theorem) in place of a contract-specific
`CERTIFIED/<name>/headline`. A contract that has its own headline keeps it.

The negative controls below are part of the [scripts/certify](../scripts/certify) gate, which the
legacy runs used. There, negative controls run unless a run passes `--no-negatives`, which records the caveat
`negative tests skipped`. Any caveat, that one included, keeps a run below `CERTIFIED`: it prints
`CHECKED` and records `strongest` as false.
[negative.sh](../tools/certify/negative.sh) edits the bytes and each stage artifact, and each must
fail by a mismatch, not a timeout.
When there is a published statement, [final_neg.sh](../tools/certify/final_neg.sh) checks that stale or substituted bytes, the strongest
status without resources or with a wrong gas bound, a wrong postcondition, no allowed status, a
`sorry` proof and a vacuous specification each fail the published statement.

The bounded loop route has its own verdict and does not run that gate. `tools/certify/certify`
prints the requested tier's status for the bounded loop tier only when
[`loop_promotion_problem`](../tools/certify/generic.py) finds nothing wrong with the run, and it
prints `CERTIFIED` only for the certified tier, which takes `SPEC natspec`. The conditions are:
the final theorem is the expected statement for this run's source, bytes and exported
specifications (its stage list is compared by shape only and its compiler by presence only); the
kernel replays its closure with nothing trusted and no axiom beyond the three; `check-final`
reports the bytes fresh; every loop of the source sits in a function the final covers; every
runtime entry point, matched by selector, is one of the final's parts, which can include
loop-free functions and public getters; no NatSpec tag applies beyond one function; every
exported specification is a part's, proved with a checked non-vacuity witness, and at the
certified tier at least one part proves one; and no other refusal reason is left. It records
`strongest` separately. whilesum's record lists no negative controls, so its `CERTIFIED` is not
the legacy gate's verdict.

The record (`Certified/<name>/record.json` in solidity-lean) is the run's receipt: the statement
and theorem name, each status, the assumptions, what is excluded, the caveats and the provenance.
The kernel checks the theorem, not the record's prose.

## Results

No contract has a result that meets this page's rule yet: a theorem at a pinned commit and a
receipt of a run that checked it. No qualifying receipt demonstrates the strongest status. The closest is whilesum
(below), whose theorem and record are not committed yet. The committed records of counter,
events, verify_counter and verify_token say `strongest` is true, and their theorem declarations exist,
but none has a qualifying receipt: each record lists caveats that should have kept it below the
strongest status. counter and verify_token record a solidity-lean checkout other than the pinned one
and a compiler not built from this repository's sources (verify_token also skipped its negative
controls); events records that it is not end to end (no source or specification theorem); and
verify_counter records one specification function refused, unproved. None of the four is a result.
All four are pending regeneration through the Rust driver. The rows below say how close each one is.
Each row is a run of [scripts/certify](../scripts/certify) at this repository's `6cd28f94e` and
solidity-lean's `58b02fcf`, an earlier pin. These runs have not been repeated at the
current pin. Every run built the compiler from this checkout and set neither `CERTIFY_ALLOW_*`
override. The counter run also rebuilt its Lean package from source (`CERTIFY_CLEAN_BUILD=1`):
without that, a run prints `CHECKED`, never `CERTIFIED`.

| Contract | Result at the earlier pin | Qualifying receipt |
|---|---|---|
| counter | not a result: a `scripts/certify` run at the earlier pin printed `CERTIFIED` for a regenerated statement, but that route is not a certifying path (below) and the tree is not committed | none |
| events | refused before any proof: the bytes the compiler emits are not the pinned `bytecode.hex` | none |
| verify_counter | refused before any proof, as events | none |
| verify_token | refused before any proof, as events | none |

**counter.** The run printed
`CERTIFIED counter (Counter): equivalence, termination, spec and resources by Certified.counter.Final.final`.
The bytes are the pinned [bytecode.hex](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/Certified/counter/bytecode.hex). The statement is

```lean
code.data.toList.map (·.toNat) = runtimeBytes ∧ NonVacuous ∧
  ∃ c, Counter.contract? = .ok c ∧
    Shapes.Certified (solidCore Counter.fuel) c code ShapeSpec.cspec.Calls ShapeSpec.allowed
      (Shapes.bundlePost Spec.Counter Headline.ctxOf Headline.step) ShapeSpec.gasBound
```

Here `Spec.Counter` is the specification solar-verify exported in the same run: `inc(d)` ensures
`x == old(x) + d`, and `get()` has none. The valid calls are `inc(uint256)` and `get()`, ABI-encoded
with clean arguments, any value and any storage. The allowed statuses are success, any call
that sends value, and `inc`'s overflow panic (`Panic(0x11)`). The gas bound is 1,281,806 for every valid call, and the statement
takes no assumptions. The kernel replayed all 31,612 constants of the theorem's closure (closure
sha256 `61243c87…`), with only the three axioms. All nine stage and assembly negatives and every
`final_neg.sh` variant were refused. The run took 22.5 minutes and peaked at 6.0 GB of RAM.

The statement above is the one the run regenerated: the run writes a new `Certified/counter`,
with a separate `Statement.lean` and the specification bound to the export. The tree committed
at the earlier pin and the current one holds an earlier statement under the same theorem name,
without `NonVacuous`, and this run did not check that one. This run is evidence about the proofs, not a
certification: `scripts/certify` does not check the compiler's build provenance (below). Counter
becomes a result when the Rust driver regenerates it and the tree and its `record.json` are
committed to solidity-lean; this row will then cite that commit.

**events, verify_counter, verify_token.** The compiler at the earlier pins emits shorter bytes for all
three: 77 bytes instead of 130, 248 instead of 496, and 409 instead of 685. The driver therefore
stops at the pinned `bytecode.hex`. A second run with that file removed, so that the driver
takes this run's bytes, did not certify either: it stopped before writing a statement, because the
committed proof modules fail to build: they import stage modules the export no longer writes
(`gen/Events/Evm5`, `gen/Counter/Evm11`, `gen/Token/Evm12`) and the earlier spec modules. Their
committed records describe bytes from an earlier compiler build, so they are not results at
any pin. They are pending regeneration.

The other committed directories reach less: `abi_hash`, `bank` and `mulx` record only `Compiled`
(no specification), and `c4`, `callsqrt`, `masks`, `reader` and `w4` record only stage results. None of
them was rerun at the earlier pin or the current one.

**whilesum, at the current pins.** A cold run of the generic driver
(`tools/certify/certify WhileSum.sol natspec`, every Lean package built from source) at this
repository's `942b3668d` and solidity-lean's `0751c3cc4` printed
`CERTIFIED: whilesum_cc045707: bounded loop tier: Certified.whilesum_cc045707.Final.final checked`.
The record holds the compiler's checkout (`942b3668d`, no uncommitted changes), its version
(`0.8.39+commit.942b3668.solar.0.3.1-dev`) and the options, and the pinned solc by sha256; it
holds no further build provenance for the compiler binary. The contract is committed to neither repository. It is

```solidity
contract WhileSum {
    /// @custom:ensures result + 1 >= n
    /// @custom:ensures result <= n
    function sum(uint256 n) external pure returns (uint256 s) {
        uint256 i = 0;
        /// @custom:invariant i <= n && (s + 1 == i || i == 0) && (s + 1 == i || s == 0)
        while (i < n) {
            s = i;
            i++;
        }
    }
}
```

The statement is `Shapes.Certified` for every iteration bound K up to 18,145,528,303,863. Its
valid calls are `sum(uint256)` with an argument of at most K, no value and any storage. On
them, at every gas g with K × 1,016,600 + 1,524,903 ≤ g < `2^256` (the lower end is the loop
checker's fixed fuel), the 59 runtime bytes give the source's result, and every successful result meets both
`ensures` clauses as solar-verify exported them, proved in Lean by `Certified.whilesum_cc045707.LoopSpec.sum_loop_spec`.
The loop route takes no `@custom:succeeds-if`, so every revert is an allowed status, and the
record says `strongest` is false. Of `NonVacuous`, the statement proves only the
postcondition half: the postcondition would reject a hypothetical return of 1 from `sum(0)`.
A separately replayed theorem shows that `sum(2)` succeeds in SolidCore on its
witness storage; it is a valid call only for K ≥ 2, so only for those bounds does it rule out bytes
that revert on every valid call. The kernel replayed all 36,732 constants of the final
theorem's closure (closure sha256 `650a225e3c42…`), none trusted, with only the three axioms, and
`check-final` confirmed that the statement's bytes are the run's. A call whose argument is past
every bound is not covered: a `while` loop has no counted shape, so the obligation for any
argument is unsupported.

This is evidence, not a result. The Lean theorem tree (`Certified/whilesum_cc045707`) was written
into the run's own solidity-lean checkout and is not committed to solidity-lean. The receipt is
a separate directory, holding the run's `record.json`, logs, replay receipts and checksums, and it
is not published. Committing those files is not enough by itself: whilesum becomes a result only
with its theorem at a pinned solidity-lean commit and a qualifying receipt of a run that checked
it.

## What the statements leave out

These hold for every result above, and each record lists its own:

- **One frame.** The caller is `0x2000` and the contract `0x1000`, with a fixed block and
  transaction. No statement quantifies over callers, other accounts or the environment.
- **Runtime code only.** Every result above is about the runtime bytecode. The init code is not
  covered: a statement holds from any storage that holds the slots the constructor writes. The
  creation bytecode is stated only by a separate lifecycle route, for given constructor words,
  and no result on this page comes from it.
- **Coarse gas.** Below the gas bound, equivalence admits a failure that changes nothing. The bound
  comes from the assembly checker, for a loop from the loop checker's fixed fuel per iteration,
  and is far above what a call costs.
- **One call.** Nothing composes calls into a transaction sequence, and no statement covers
  re-entry.
- **No specification from every caller.** On the generic driver's caller route `any` the
  statement claims the equivalence from every caller below `2 ^ 160` other than the contract, but
  the exported specification only in the fixed frame (caller `0x2000`). The conjunct that would
  state it from every caller cannot have a non-vacuity companion at the pinned checker: its
  allowed statuses (`bundleAllowed`) are a disjunction with a hypothesis inside, and
  `certify_sat%` refuses them with "a disjunction has a hypothesis inside: which branch must be
  satisfiable is unknown". The driver therefore never states it, the record's excluded entry for
  callers says so, and [final.py](../tools/certify/final.py) refuses a shape that asks for it. The
  record's `claim` reads "equivalence for every admitted caller (below 2^160, other than the
  contract); specification only in the fixed frame (caller 0x2000)". Stating the spec from every
  caller needs a solidity-lean change: a walk that takes `bundleAllowed` with its own
  non-vacuity, or a companion lemma for that conjunct.
- **The source subset.** A contract outside it is refused with `BLOCKED: <feature>` before any
  build ([the supported subset](../tools/certify/README.md#the-generic-drivers-supported-subset),
  [SUPPORTED_ENVELOPE.md](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/docs/SUPPORTED_ENVELOPE.md)). Refused today: imports, external
  calls, contract creation, inline assembly, dynamic ABI parameters, dynamic results other than
  `bytes` and `string`, `bytesN` below 32 bytes except as a whole parameter of a public or
  external function, value transfer, `fallback` and `receive`, immutables, account and
  environment reads, and recursion beyond the one supported pattern. A `bytes` or `string`
  result passes this check but is outside what is proved: the pinned generic source stage proves
  only word, `int256` and `bytes32` results. Constructor parameters are inside the subset only when every
  one is a static `uintN` or `address` word and the contract has no specification: the
  runtime statement is then `Compiled`, against the source deployed with each argument list on
  which the constructor returns: when the constructor can revert, the statement has the premise
  `Generic.CtorReturns` for those words and exhibits one list that meets it (see
  [Constructor parameters](../tools/certify/README.md#constructor-parameters)). It still says
  nothing about the creation bytecode. Any other constructor parameter is refused.
  Solidity before 0.8 is out of scope and will stay so: there are no 0.4, 0.6 or 0.7 semantics.
  The facts export reports `language version` when no release from 0.8.0 to the compiler's own
  meets every version pragma of the compilation, or when a source selects `abicoder v1`. On the
  generic driver, the pinned solc rejects a source whose version pragmas it does not meet before the
  envelope check runs, and the envelope check blocks `abicoder v1` as `language version`.
  Measured on 33 deployed contracts from 13 open-source projects (31 compile), one is inside the
  subset after flattening, and imports alone block 30. That figure comes from the
  `-Zemit-certify-facts` export, not from Lean runs.

## Trusted base

A result is only as good as these, link by link:

- **The front end.** Pinned solc, the AST translation and SolidCore's type checker and interpreter
  define what the source means. The translation is not proved to denote Solidity. The
  standalone harness in [tools/certify/diff](../tools/certify/diff/README.md) runs a generated
  sample of a contract's valid calls through SolidCore, solc's bytes and the compiler's bytes,
  and requires them to agree on every call it can compare; it skips calls on which the bytes
  stop on a resource limit. It also compares the compiler's front end with solc's. It is
  testing, not proof, and no record depends on it yet.
- **The EVM model.** EthLib at the pinned revision: every statement runs the runtime bytes with
  EthLib's `processMessage` at Osaka with a one-counter gas meter. The vendored EVMYulLean
  holds only the data types, `UInt256` and Keccak that the source semantics imports; no
  theorem runs bytecode on it. solidity-lean's [EVM conformance job](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/conformance/evm/README.md)
  runs Ethereum's execution-spec-tests (`tests@v21.0.2`) through EthLib. Every selected case passes:
  the 1718 Osaka and 1152 Cancun state tests whose code uses only opcodes of the certified runtimes,
  every state test at every fork, and every Osaka and Cancun blockchain test. With ADD made wrong on
  overflow, 12 of the certified-tier cases fail. The tests run EthLib's compiled code, so they also
  trust Lean's compiler and runtime. It is testing, not proof.
- **Lean.** The kernel and the three axioms `propext`, `Classical.choice` and `Quot.sound`. No
  `sorry`, `native_decide` or `Lean.ofReduceBool` is admitted.
- **Keccak.** EthLib's Keccak-256 is pure Lean, and the source side's storage hash is proved equal
  to it. Injectivity is never assumed globally. Where a proof needs it, it is a named premise of
  the statement (`HashInj`) and the record lists it.
- **The specification.** The exported NatSpec specification is trusted to say what its author
  meant. `NonVacuous` rules out a specification that rejects nothing.
- **The driver.** It chooses `Valid`, `Allowed`, `Post` and `G` (from `shape.json`), writes
  `runtimeBytes` from the run's compile and runs every gate. The kernel checks only what the
  statement says, so a weak choice of `Valid` or `Post` yields a true but weak statement; the
  record's prose is not checked.
- **Not trusted.** solar-verify's and z3's verdicts, invariant and ranking inference, and the
  compiler's own HIR. Each is input to a Lean proof, and the kernel re-checks every obligation.

## Open work

Each item has one owning workstream. It moves to the results only with a theorem and a receipt.
G1 to G7 are checks the listed receipts lack; C1 to C7 widen the subset.

Checks the listed receipts lack:

- **G1, premises.** The pinned `check-final` implements this check for the premises its audit
  (above) recognizes. The legacy receipts were written before the audit existed and do not
  use it; whilesum's run passed it, but its receipt does not keep the audit's output. Until the records are regenerated, review of each `shape.json` covers whether a statement's
  runner premises are discharged and whether its named assumptions (such as storage-hash
  premises) can hold together.
- **G2 and G3, provenance and toolchain.** The loop route checks the source and runtime digests;
  checking each stage's digest, the compiler, options, EVM version and optimization level is next.
  Every run that writes a record is to require the pinned solidity-lean commit and a compiler built
  from this checkout, as CI runs do now. The toolchain's digest is to be checked before any
  dependency builds.
- **G4, the front end.** The differential harness exists but is not wired into certification.
  Next is to run it on every certified contract and to require its `DIFF-AGREE` verdict before
  a record is written.
- **G5, the EVM model.** The conformance job tests EthLib, not SolidCore's own message and
  pre-state construction (`messageFromWith`, `preStateFrom`) or the observation each
  statement reads (`runWithFrom`). Testing those against the reference tests is open.
- **G6, termination and gas.** A statement that the bytes do not run out of gas at any gas from the bound up to `2^256`;
  today `Resources` says they give the source's result there.
  solidity-lean's [Verify/Gas/Loop](https://github.com/paradigmxyz/solidity-lean/tree/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Gas/Loop)
  proves a counted loop's gas bound per call, its own iteration count times the per-iteration gas
  plus the exit, in place of one bound for every call, and composes it over loops in sequence and
  nested. It is checked on the hand-maintained Counter export, not on a driver run: the loop route
  does not emit the per-call statement yet, so no record uses it.
  [Verify/Gas/Path](https://github.com/paradigmxyz/solidity-lean/tree/0751c3cc4a99ca775628d758be813af85921ab66/Verify/Gas/Path)
  separates the gas a step needs to proceed from the gas it charges, since SSTORE needs more than it
  charges, for one fixed 36-byte `set(uint256)` runtime at Fusaka. On a call with no value it proves
  both for the write: 2,378 needed and 2,277 charged to rewrite the same word, 5,077 for both to
  change a nonzero slot, and 22,177 for both to write a nonzero word to a zero slot. On a call with
  a value it proves only that 20 gas suffices for the empty revert. It checks the opcode prices it
  uses against EthLib and derives `Resources` at 22,177 on the calls with no value, comparing the
  bytes to their own run, not to a source. It is a frame lemma for those bytes, not a contract
  result, and no driver run emits it.
- **G7, the verifier.** CI's `verify-mutation` job runs solar-verify's
  [soundness mutation testing](https://github.com/paradigmxyz/solar/blob/f9b0e39280e480d3c6f9ce8166614759dede1e88/crates/verify/README.md#soundness-mutation-testing)
  on 6 sampled files for a pull request that changes the verifier's inputs, skips other pull
  requests, and samples 40 files on runs that are not pull requests. It fails
  when a sample shows a proved function violating its specs, on a crash, a run without an oracle
  result, a file it cannot read, resolve or parse, or a timeout, and skips a file the verifier
  refuses whole. Each spec-check target, of which a function can have several, shares solver time
  of four times the query timeout across its samples; once that is spent, a spec the sample's
  values do not settle is left undetermined, which is no evidence either way. It is sampled
  testing of a component the results do not trust, since the kernel re-checks every obligation.
  No record requires a mutation run of its own contract yet, and surviving spec mutants fail
  nothing; making that a gate before a record is written is open.

Coverage, in the order the corpus measurement ranks it:

- **C1** imports, through a frozen and hashed import closure.
- **C2** dynamic ABI types and `bytesN` below 32 bytes. The driver admits a `bytesN` below 32
  bytes as a whole parameter of a public or external function: the generic stage reverts with
  empty data, as the compiler's code does, when a byte past the first n is not zero, and holds
  the word as its top n bytes. Inside an array or a struct, as a result and as a constructor
  parameter it stays refused, and no record has such a parameter yet. The driver's preflight
  also admits `bytes` and `string` results, but the pinned generic source stage takes only
  word, `int256` and `bytes32` results
  ([SourceCall.lean:84-90](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/SolidCore/Refinement/Generic/SourceCall.lean#L84-L90)),
  so dynamic results stay outside what is proved.
- **C3** external calls in an open-world call-trace model, value transfer, `fallback` and
  `receive`.
  solidity-lean's [call-trace slice 1](https://github.com/paradigmxyz/solidity-lean/blob/0751c3cc4a99ca775628d758be813af85921ab66/docs/CALL_TRACE_SLICE1.md)
  covers two contracts of 330 and 478 bytes. For each, it proves that every admitted run of the
  exact bytes on a call in scope, at any gas below `2^256`, gives SolidCore's result of the checked
  source under some lawful choice of callee results, or fails and leaves the contract's storage and
  logs unchanged. The other accounts need distinct addresses below `2^160`, neither the contract's
  nor the caller's, and may hold any code, so a callee may reenter. A run is admitted only if it
  returns an observation and, whenever the contract's frame ends normally or reverts, that frame's
  log array is empty before any rollback; the premise puts no condition on an exceptional halt. A
  kernel check shows the bytes' calls send no value, and the source check refuses more than two
  calls on a path, calls in loops, static and delegate calls. The theorem does not relate the bytes'
  call requests to the source's, does not prove that a run ends, and relates a failure only on the
  contract's own storage and logs; both specifications are trivial. Each contract has a
  kernel-checked run on its exact bytes that meets every premise, one of them reentrant. These are
  per-run theorems outside the published statement, with no receipt, and the driver does not emit
  them, so external calls stay refused.
- **C4** contract creation, carried into later calls.
- **C5** general loops with real loop specifications. The abstract-exit route proves a
  top-level `while` loop against its exported specification for calls whose loop runs at most
  an iteration bound (whilesum above, not committed yet). Loops past every bound and
  `succeeds-if` conditions on the loop route stay open.
- **C6** inline assembly, by proving common libraries once.
- **C7** account and environment reads, constructor parameters and immutables, and recursion.

## Reproducing a legacy check

On a machine with a delegated cgroup (the replay's workers need memory caps):

```sh
CERTIFY_CLEAN_BUILD=1 CERTIFY_CGROUP_PARENT=<delegated cgroup> scripts/certify \
  <solidity-lean>/Certified/<name>/<name>.sol --require-final
```

with `--require-headline` for a contract whose directory has a `headline` file. The run prints one
result line and writes `Certified/<name>/record.json`. As above, such a record is a check, not a result.
