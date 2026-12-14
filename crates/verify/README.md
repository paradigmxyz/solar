# solar-verify

`solar-verify`, a deductive verifier for Solidity, with mutation testing of its specs and sampled
tests of the specs it trusts.

Specs are written next to the code in NatSpec `@custom:` tags. Every function is proved
**modularly** with Z3: a ✔ means the property holds for all inputs and storage states, under the
trusted base listed below. Nothing in a proof is bounded, sampled or fuzzed; `--spec-check` (see
Testing assumptions) samples the trusted base itself.

```text
$ solar-verify examples/Bugs.sol
✘ Bugs.payout (1 of 2 obligations failed)
error: contract invariant must hold before an external call (reentrancy)
   ╭▸ examples/Bugs.sol:36:9
   │
36 │         r.onPayout(amount);
   │         ━━━━━━━━━━━━━━━━━━
   │
   ├ note: in Bugs.payout
   ├ note: failing spec: reserved <= deposits
   ├ note: spec declared at line 9; checked at line 36
   ╰ note: counterexample (pre-state): msg.sender = 1, deposits = 1, reserved = 1, r = 0, amount = 1
```

## Running

Install Z3 (any version from 4.8) on `PATH`, or point `SOLAR_VERIFY_Z3` at it. When cvc5 and Bitwuzla
are on `PATH` (or named by `SOLAR_VERIFY_CVC5` and `SOLAR_VERIFY_BITWUZLA`; `off` disables either), they
race Z3 on the queries it gives up on.

```sh
cargo build -p solar-verify --release
target/release/solar-verify crates/verify/examples/Token.sol
cargo nextest run -p solar-verify
```

Flags:

- `--strict`: overflow, division by zero, out-of-bounds access and `pop` on an empty array are
  errors instead of reverting paths.
- `--timeout MS`: per obligation, default 10000.
- `--only Contract[.fn]`: verify one contract or function.
- `--jobs N`: verify functions in N processes.
- `--json`: also print one JSON row per function.
- `--dump-smt FILE`: write the SMT-LIB sent to the solver.
- `--dry-run`: generate every obligation without running a solver (with `--dump-smt`).
- `--dump-lean FILE`: write the SMT-LIB sent to the solver as a Lean module (`--lean-namespace NS`),
  for the checks of solidity-lean's `SolidCore.Verify.VC`. A command or term outside the fragment
  those checks model is an error.
- `--emit-lean DIR`: write every query as a Lean term with a manifest that binds it to the run
  (see [LEAN.md](LEAN.md)).
- `--instrument OUT.sol`: write the file with every `@custom:check` as a `require`. A check in an
  imported file is an error, since the verification assumed it.
- `--spec-check`: test the trusted base against its code in the file and the files it imports
  instead of verifying (see Testing assumptions); `--spec-check-runs N` samples per function
  (default 256), `--seed N`.

Imports resolve as with `solar` and solc, so a project needs no flattening: pass remappings as
`PREFIX=PATH` (or `CONTEXT:PREFIX=PATH`), and `--base-path PATH` and `--include-path PATH` (`-I`).
In a Foundry project, `solar-verify $(cat remappings.txt) src/Vault.sol` reads the project's
remappings. Names resolve as if the files were flattened, so an import that renames or
namespaces (`{A as B}`, `* as M`, `"a.sol" as M`) and a name two files define are errors, except
a file-level constant two files define with the same type and initializer.
Contracts from imported files are not verified, but the functions a verified contract inherits
from them are, as its own. `mutate` takes the same options, and verifies each mutant, and compiles
it with solc for TCE, at the file's own path. `--spec-check` takes them too, and compiles the
file where it is, so a relative import resolves there as well.

Without Z3 the tests that need it are skipped with a message on stderr; set `SOLAR_VERIFY_REQUIRE_Z3=1`
to make them fail instead.

## Spec language

Specs live in NatSpec tags, so annotated contracts compile unchanged with solc and cost no gas.
NatSpec tag names are lowercase letters and `-`.

| Where | Tag | Meaning |
|---|---|---|
| function | `@custom:requires e` | precondition: assumed in the body, checked at every internal call site |
| function | `@custom:ensures e` | postcondition: checked on every normal return, assumed by callers |
| function | `@custom:modifies p1, p2` | frame clause: storage paths (state variables, ERC-7201 roots, storage parameters, and their field/index projections, with index expressions evaluated in the pre-state) the function may write; every other storage location is proved unchanged on normal return and framed quantifier-free at summarized call sites |
| function | `@custom:succeeds-if e` | from a state where `e` and the requires hold, the function returns normally. A call to a function with a contract may revert unless that function's own `succeeds-if` holds at the call; an external call may revert unless a `try` with a catch-all clause catches it (for a high-level call, its target must still have code, `t.code.length > 0`, and return-data decoding can still revert uncaught) or its interface function has a `succeeds-if` that holds (trusted). Termination is part of it: every loop on the way needs a `@custom:decreases`, and a call to a function that can call back into the one being proved may revert. Reverts the executor cannot decide, such as an `abi.decode` of untracked bytes or a `transfer` the recipient refuses, count as possible. A non-payable entry point (constructor included) reverts when called with value, so its `succeeds-if` has to rule value out, typically `msg.value == 0 && ...`; a payable one, an internal function and a library's entry point don't revert on value. A contract creation (`new`) may fail outside a `try`, and a high-level call with value reverts where the balance can't cover it |
| function | `@custom:trusted` | the body is not verified; callers use its contract (`--spec-check` tests it) |
| function | `@custom:spec` | a single-`return` function usable in specs (pure and view ones are by default) |
| function | `@custom:opaque` | a spec function seen as uninterpreted, except through `@custom:reveal` |
| function | `@custom:unbounded` | on an opaque spec function: its applications are mathematical integers rather than values of its return type, so `@custom:reveal` equates body and application everywhere; code may not call it |
| function | `@custom:broadcast` | a lemma whose requires ==> ensures, for all values of its parameters, is an axiom where `@custom:broadcast-use` names it (see Broadcast lemmas) |
| function | `@custom:trigger e1, e2` | on a broadcast lemma: terms whose instances make the solver apply it, as one multi-pattern; each tag adds a pattern |
| function | `@custom:broadcast-use L G` | this function's proof assumes broadcast lemmas `L` and the lemmas of group `G` (`C.L` names another contract's) |
| function | `@custom:check P` | a claim enforced at runtime by `--instrument` and then assumed; callers are never blamed for it |
| contract | `@custom:invariant e` | assumed on entry to public and external functions, checked at each exit, after the constructor, and before every external call |
| contract | `@custom:group G L1 G2` | a named group of broadcast lemmas and groups; groups nest, and a group that contains itself is an error |
| contract | `@custom:broadcast-use L G` | as on a function, for every function of the contract except broadcast lemmas |
| contract | `@custom:spec-import PATH` | loads the file at PATH (resolved as an import path, so `./x.sol` is relative to this file) and what it imports for specs only: specs, lemmas and `@custom:broadcast-use` may name what it defines, real code may not (solc would not compile it). Its contracts are not verified in this run, as an imported file's are not, and its broadcast lemmas are assumed only once proved |
| contract | `@custom:ghost T name` | ghost state variable, zero at deployment |
| contract | `@custom:frame-ghost T name` | a ghost of one call frame: arbitrary at entry, kept across external calls (reentrant frames have their own), so it can count what one call does; contract invariants cannot name it |
| contract | `@custom:reentrancy-guard v` | `v` (a variable or a boolean expression) is a lock: entry points that use it must revert while it holds |
| contract | `@custom:lock-stable P` | every entry point callable under the lock keeps `P` |
| contract | `@custom:call-stable R` | a two-state relation over the contract's own state (`old(e)` is the earlier state) that every entry point keeps from entry to exit, so every external call that may reenter keeps it from before the call to after; R must be reflexive and transitive (both checked), and may not name `msg` or balances |
| struct | `@custom:invariant P` | holds of every value of the struct stored, constructed or read from storage |
| interface | `@custom:requires` / `ensures` | the contract of an external call: callers prove the requires, the callee's ensures are trusted |
| statement | `@custom:invariant e` | loop invariant (optional: invariants are inferred, see Loops) |
| statement | `@custom:decreases e` | termination measure: stays `>= 0` and strictly decreases each iteration (optional: one is inferred from the guard) |
| statement | `@custom:assert e` | proved here, then assumed |
| statement | `@custom:assume e` | assumed without proof |
| statement | `@custom:ghost x = e` | ghost update, run before the statement |
| statement | `@custom:check P` | as on a function, before the statement |
| statement | `@custom:use L(args)` | proves lemma `L`'s requires here and assumes its ensures; `L` is a pure function verified on its own |
| statement | `@custom:reveal f(args)` | unfolds opaque `f` once at that application |
| statement | `@custom:broadcast-use L G` | as on a function, from this statement on along its path |

A statement spec attaches to the statement after it. An `@custom:assert` or `@custom:assume` after
the last statement of a block runs when the block ends; any other spec that no statement carries
is an error.

A `bytesN` value is the number its bytes spell, first byte most significant (`bytes2(0x1234)` is
0x1234). Converting between widths keeps the bytes in place, as Solidity does: `bytes32(b1)` pads
with zero bytes on the right and `bytes1(b32)` keeps the first byte. `bytesN(b)` of `bytes` keeps
the first N bytes of `b`, padded with zero bytes on the right when `b` is shorter.

A slice `b[i:j]` of `bytes` is a function of `b` and its bounds, so the same slice is the same
value in code and in specs. It has `j - i` bytes, `b[0:b.length]` is `b`, and of its contents only
its first 32 bytes are known, those of `b` from `i` on (for a slice shorter than 32 bytes, when
`i` and `j` are constants). `msg.sig` is `bytes4(msg.data)`: the selector an access manager reads
as `bytes4(data[0:4])` of `_msgData()` is `msg.sig` in a spec, as in
`@custom:ensures old(authority.canCall(msg.sender, address(this), msg.sig))`. In code a slice out
of bounds reverts; a spec that names one assumes nothing about its bounds, and nothing is known
of such a slice.

Spec expressions are Solidity expressions over **mathematical integers** (no overflow in specs),
plus:

- `old(e)`: the value of `e` in the function's pre-state.
- `result`: the single return value (named return variables work too).
- `a ==> b` and `a <==> b`.
- `forall uint256 i, address a :: body` and `exists T x :: body`, with binders ranging over their
  types.
- `__time`: the latest `block.timestamp` the contract has seen.
- Calls to spec functions.

## Ghost code

Ghost updates, spec expressions, the lemmas `@custom:use` applies and `@custom:broadcast` lemmas run
only in the proof, so a proof holds of the deployed contract only if erasing them changes no real
execution. Before any solver runs, solar-verify checks that ghost and real code do not interfere,
after Filliâtre, Gondelman and Paskevich,
[The Spirit of Ghost Code](https://inria.hal.science/hal-00873187v3) (CAV 2014), and
verifies nothing in a file that breaks a rule:

- ghost code writes only `@custom:ghost` variables; it may read real state;
- ghost code never reverts (`require`, `assert`, `revert`), makes no external call, and no ghost
  condition guards a real write;
- ghost code terminates: it calls only pure and view functions, every loop in a lemma or a function
  a ghost update calls has a `@custom:decreases` variant, and those functions are not recursive;
- real code, including `@custom:check` claims, never reads a ghost variable, and no real declaration
  takes a ghost's name.

A lemma must also return normally wherever its requires hold, since its ensures are assumed at each
use: that is one more obligation of the lemma and of the functions it runs. `@custom:broadcast-use`,
`@custom:group` and `@custom:trigger` are spec-only: they name lemmas or are spec expressions.

## Broadcast lemmas

`@custom:use` applies a lemma at one statement. A `@custom:broadcast` lemma instead applies wherever
its trigger matches, after Verus's [broadcast proofs](https://verus-lang.github.io/verus/guide/broadcast_proof.html)
and [Tunable Automation in Automated Program Verification](https://arxiv.org/abs/2512.03926):

```solidity
library L {
    /// @custom:opaque
    function f(uint256 x) internal pure returns (uint256) { return x + 1; }

    /// @custom:broadcast
    /// @custom:requires x < 2 ** 255
    /// @custom:ensures f(x) == x + 1
    function f_grows(uint256 x) internal pure {
        /// @custom:reveal f(x)
        return;
    }
}

/// @custom:broadcast-use L.f_grows
contract C {
    /// @custom:requires a < 2 ** 254
    /// @custom:ensures L.f(L.f(a)) > a + 1
    function twice(uint256 a) public pure {}
}
```

- A broadcast lemma is pure, returns nothing and takes value-type parameters. It is verified on its
  own like any function; its axiom, `forall` parameters in their ranges, requires `==>` ensures, is
  assumed only where `@custom:broadcast-use` names it or a group containing it, and only once its
  proof succeeded. A lemma that fails, is `@custom:trusted` or has no body is never assumed, and its
  users are told so. A revealed body equals the opaque application only where the body lies in
  the return type's range (`f(2^256 - 1)` above is a uint256, never 2^256), so a lemma about an
  opaque function needs the requires that keep its body in range.
- The solver instantiates the axiom at the terms its triggers match: the `@custom:trigger` terms,
  else the innermost applications of uninterpreted functions (opaque spec functions, and pure
  functions with more than a `return`) in its ensures that mention every parameter. A trigger must
  apply such a function; one made of arithmetic or comparisons only is rejected, as is a lemma with
  no trigger. Spec functions with a single `return` are inlined, so make them `@custom:opaque` to
  trigger on them.
- No proof assumes a lemma that rests on it: a function's proof leaves out every broadcast lemma
  whose proof reaches the function through calls, `@custom:use` or broadcasts, the lemma itself
  included. A broadcast lemma's own proof takes only the broadcasts on the lemma and its statements,
  never the contract's.

## Semantics

`require`, `revert` and Solidity's checked-arithmetic panics end their path: a reverted
transaction has no effect, so postconditions and invariants are owed only on normal returns.
`--strict` makes panics proof obligations. Solidity `assert` is always one.

A call to a function with a contract is replaced by that contract: check its requires, havoc what
it may write, assume its ensures. Functions without a contract are inlined, so recursion needs a
contract. Loops are cut at their invariants.

An external call may reenter any public function, so the contract invariants must hold before it,
and storage is havocked across it. A call to an address the function itself created (`new C`, or
`create`/`create2` of `type(C).creationCode` read as `add(p, 32)` and `mload(p)`) runs C's code,
or none where the creation failed: when that code (the constructors and state initializers, or the
called function with its modifiers and every function it calls) makes no external call, creation
or call through a pointer, neither the creation nor the call can reenter, so neither havocs. The
target must be proved to be that address, the called function must match by name and parameter
types, and any other external call in between forgets what the created addresses hold.

A high-level call returns only from an address with code (the compiler checks for code, or the
return data comes back short), so after it the target is not 0; `msg.sender` and `this` are not 0
either. A contract that creates contracts has the ghost `__created` (`mapping(address => bool)`):
the addresses it deployed with a contract of the program whose code can never remove itself (no
`selfdestruct`, `delegatecall` or `callcode` in it, its bases or any library). A creation
(`new`, `create`, `create2`) returns 0 or an address outside `__created`, since it succeeds only
where there is no code, and adds it when its code is permanent; `new` never returns 0. Specs read
it, so an invariant such as `getPair[a][b] != address(0) ==> __created[getPair[a][b]]` makes a
new pair differ from every pair stored. Under a `@custom:reentrancy-guard` lock, only what the entry
points that stay callable under the lock can write is havocked. View and pure calls havoc nothing,
but still require the contract invariants to hold before the call (a callee can reenter view entry
points, which assume them). `.transfer` neither reenters nor havocs.

A pure function with a `@custom:succeeds-if` and ensures carries its contract into specs: where its
requires and succeeds-if hold, its application (the value a call returns, see pure-call linking)
satisfies its ensures, since such a call returns and every value it returns satisfies them. Proofs
the function's own proof rests on do not assume it.

Quantified facts (contract invariants and other assumed `forall`s) are tried grounded first: each
query is first asked with every quantified fact on its path replaced by its instances at the mapping
keys the goal reaches (and at fresh constants for the goal's own `forall`s), a quantifier-free
weakening whose unsat proves the goal; otherwise the query runs with the quantifiers. A satisfiable
grounded query is refined rather than given up (model-based instantiation): its model is checked
against every quantified fact switched on, a universal statement it violates is instantiated where
it fails (at an index term of the query, else at the violating values) and the query asked again,
and a statement that keeps failing at fresh values joins the query whole, for the solver's own
instantiation. A model that satisfies every fact is a counterexample to the query with the
quantifiers, so wrong claims under quantified invariants get counterexamples rather than unknowns
(`SOLAR_VERIFY_REFUTE=off` restores the plain grounded query).

Built-in call ghosts: a contract that names `__calls`, `__staticcalls`, `__delegatecalls`,
`__valuecalls`, `__callcodes`, `__value_sent` (`mapping(address => uint256)`) or
`__selector_calls` (`mapping(address => mapping(bytes4 => uint256))`) gets each named ghost as a
frame ghost (arbitrary at entry, kept across external calls). Every CALL, STATICCALL and
DELEGATECALL the frame executes (high-level calls, `.call`/`.staticcall`/`.delegatecall`,
`transfer` and `send`, assembly `call`, `staticcall` and `delegatecall`) adds 1 at its callee, and
a CALL whose value may be nonzero adds 1 to `__valuecalls` (Certora's opcode hooks, per frame):
`forall address a :: __valuecalls[a] == old(__valuecalls[a])` states that a function sends no value.
`__value_sent[to]` accumulates the wei transferred out of this frame to `to` on succeeding
value-bearing calls and creations (so a failed `.send`/`.call` or a reverted `try` arm adds 0).
`__selector_calls[to][sel]` counts calls to `to` carrying 4-byte ABI selector `sel` (exact for
high-level calls, `abi.encodeWithSelector`/`encodeWithSignature`/`encodeCall`, constant bytes, and
tracked assembly calldata; unknown-selector calls may bump an arbitrary selector by 1; calls with
fewer than 4 bytes of calldata such as `transfer`/`send`/`.call("")` bump none).
A call is counted on the paths that execute it and on no other: the right operand of `&&` and
`||` and the branches of `?:` run only where the left operand or the condition sends control, as
do their other effects (the havoc of a call that may reenter, writes, wei sent), so
`!c ==> __staticcalls[t] == old(__staticcalls[t])` holds of `c && I(t).paused()`.

A deterministic pure function of memory structs and arrays (no bytes or strings inside) returns
equal values for equal arguments, even with loops: new memory arrays, and assembly that reads a
memory array only as a whole (`mload(p)`, `keccak256(add(p, 32), mul(mload(p), 32))`), keep it
deterministic. That assembly hash of a memory array of value types is
`keccak256(abi.encodePacked(p))`.

If no execution of a function can return normally, solar-verify warns, so contradictory specs cannot
verify everything silently.

## Loops

A loop is cut at its head with its invariants: they must hold on entry and after every
iteration, and are all the loop's exit knows. Writing them is optional. Inference (`src/vc/infer.rs`)
mines candidates at the head: relations between what the loop writes and what it reads (variables,
array lengths, values at loop entry, constants in the loop), the function's specs and contract
invariants, also with a bound replaced by a counter the loop advances (`count == old(count) + n`
becomes `count == old(count) + i`), and facts from the abstract interpreter. Houdini keeps the
largest subset that holds on entry and is preserved by the body, running the body in a solver
scope it then pops. The survivors are then checked like hand-written invariants, so no solver
answer given during inference is trusted, and a query that times out only drops a candidate. A
function that still fails is then tried once more with a Horn-clause fallback
(`src/vc/horn.rs`): each loop is encoded as constrained Horn clauses over Int and Bool (entry,
one iteration, and the failed obligation), Z3's Spacer engine is asked for the loop's invariant, and
what it returns becomes one more Houdini candidate, checked like the rest. A
termination measure is picked among the distances the guard's comparisons bound and its
obligations are checked the same way; a loop without one is verified for partial correctness only.

- `--show-inferred`: print what each loop kept, where it came from, and its measure.
- `--no-infer`: use the hand-written invariants only.

## Limits

Supported: value types, enums, structs, nested mappings, storage and memory dynamic arrays,
modifiers, inheritance (across imported files too), libraries and `using for`, free (file-level)
functions, internal, interface and low-level calls, internal function pointers, try/catch, tuples,
`unchecked`, casts, units, `keccak256`, `abi.encode` and typed `abi.decode`, ETH balances of this
contract, and transient storage.

Free functions are called as internal library functions. An internal function pointer holds 0 or
the tag of a function the code names as a value (`f = inc`, `L.f`, a free function); tags are
symbolic, distinct and nonzero, so nothing depends on how the compiler numbers functions. A call
through a pointer must be shown to hold 0 (Solidity panics) or the tag of a function of its arity,
else the function is not modelled: a pointer from storage, or one assembly computed, fails closed.
Each target the path allows runs as an internal call, so a call writes what its targets may write.
Copying a pointer in assembly (`outFn := inFn`, the cast Seaport reuses code with) is modelled
exactly, and a call through the copy is accepted only when the target's parameter and return
types are the pointer's: a cast that reinterprets a value (a `MemoryPointer` as a struct) is not
modelled.

Inline assembly runs in the same executor with EVM word semantics, `sload`/`sstore` over raw
storage, and memory at constant offsets. `sload(p.slot)` and `sstore(p.slot, v)` work on a local
storage pointer `p` to a struct whose fields pack into one slot (`examples/struct_slot.sol`).
`x.slot` of a state variable that fills whole slots (a mapping, a dynamic array, a 32-byte value)
is a symbolic slot below 2^128, distinct from the others, so a proof holds for any layout; its
`x.offset` is 0. `sload` and `sstore` at that slot reach `x` itself, and at `keccak256(key . slot)`
(nested for nested mappings) the mapping's entry, when the key is a `uint256`, `bytes32` or
address and the value one whole word; a key outside the key type's range names a raw slot.
Any other address built from a `.slot` is not modelled. A raw `sstore` may write every variable
whose `.slot` assembly reads anywhere, so a call summarized by its contract havocs them. An enum
assigned in assembly must be shown to get one of its variants, and `byte` takes a symbolic index.

Not supported: Yul `for` loops, memory at symbolic offsets, writes through a memory struct or array
that may share its memory with another reference (one assigned from, passed as or stored into
another reference: the executor models memory values as copies), `.slot` and `.offset` of anything else,
`do`/`while` loops, imports that rename or namespace, storage pointers chosen by conditionals,
storage pointers indexed through another storage pointer, calls whose storage arguments share a
root or whose callee (other than a library function) names an argument's root (storage
parameters are modelled as copies written back after the call),
function pointer casts that reinterpret a value, external function pointers, assembly `return`,
the code of other accounts, and triggers on spec quantifiers (`@custom:trigger` applies to
broadcast lemmas). Unsupported constructs are reported as errors, never skipped, so a ✔ is never
produced over code solar-verify did not model.

## Spec export to Lean

`--emit-lean-spec OUT.lean` writes the file's specs as a Lean module over solidity-lean's
`SolidCore.Spec`, which gives them a meaning over the calls and observables SolidCore and the
EVM share. Each contract becomes a `ContractSpec` (storage layout resolved to slots, offsets and
widths; requires, ensures, succeeds-if, old values, ghosts, quantifiers, spec functions, contract
and struct invariants) and a `Manifest` binding it to the source file's sha256, the compiler
named by `--lean-spec-compiler` and the runtime bytecode sha256 given by `--lean-spec-bytecode-sha256`.
`--lean-spec-module` names the module. The export fails closed: a file with front-end errors, ghost
code that is not erasable, imports, or a construct the Lean side has no meaning for yet (casts,
computed shifts, `~`, `bytesN` mapping keys, `@custom:check`, assembly, arrays of structs,
`keccak256` in specs) writes nothing and exits 1. Loop invariants are exported but have no meaning
on the Lean side yet.

## Trusted base

- The parser, the encoding in `src/vc.rs` and `src/vc/yul.rs`, and the solvers.
- `@custom:assume`, `@custom:trusted`, and interface ensures. Broadcast lemmas are axioms only once
  proved, and `src/broadcast.rs` keeps every proof from resting on a lemma that rests on it. Ghost
  updates are checked to be erasable (see Ghost code) but their values are whatever they compute.
  `--spec-check` tests trusted functions and interface specs whose code is in the file or the
  files it imports, on samples (see Testing assumptions).
- Other contracts reach this contract's storage only through its public functions: no
  `delegatecall` into it.
- No code is ever deployed at the zero address, and code a contract cannot remove itself stays
  (EIP-6780: `selfdestruct` removes code only in the transaction that created it, and then only
  from code that runs it).
- Calldata is fixed for the whole call: assembly's `calldataload` at one offset reads the same word
  everywhere in the function being verified and the functions it inlines. Solidity's calldata
  parameters and `msg.data` are modelled as values and are not tied to these words; `msg.sig` is
  tied to `msg.data`, as its first four bytes.
- `keccak256` is injective and its results lie in `[2^128, 2^256)`, so they never collide with
  small constant slots.
- Raw storage slots that assembly reaches never equal the hashed slots of a declared mapping or
  dynamic array, and assembly is memory-safe. That they lie past the slots the declared state
  variables take is proved at each `sload`, `sstore`, `tload` and `tstore` (counting slots without
  packing), and a contract with a custom storage layout cannot use raw storage.
- A library named `Math` with a `mulDiv(x, y, denominator)` and no specs of its own is summarized
  as OpenZeppelin's `Math.mulDiv`; `--spec-check` tests the summary against the library's code.
- A high-level call to a `view` or `pure` function answers as a function of its target, its
  arguments and the state it can read (this contract's storage, ETH balances and the code at every
  address), so two such calls with nothing in between answer alike. A callee whose answer depends
  on the gas it is given breaks this.

## Testing assumptions

`solar-verify --spec-check FILE.sol` tests the contracts the proofs trust but do not prove, after
Verus's [SpecCheck](https://github.com/verus-lang/verus-spec-check), against the code the file
and the files it imports contain:

- each `@custom:trusted` function with a body and specs, in its own contract when that deploys
  (a library's internal functions get a wrapper contract), else in the first contract that
  inherits it and deploys;
- each interface function with specs, in every contract that inherits the interface and
  implements it;
- the built-in `Math.mulDiv` summary, against the `Math.mulDiv` among them.

The file is compiled with Solar, with a harness added: an external wrapper for each internal or
private function under test, and a setter and a getter for each state variable of a value type
and each mapping from a value type to a value type. The harness of a contract goes in the file
that declares it, and the compiler reads that file with it from memory, in the file's place:
imports, relative ones too, resolve as they do when the file is verified, with the same
remappings, `--base-path` and `--include-path`, and nothing is written next to the sources or
anywhere else. Each sample deploys the contract in a fresh
in-process EVM (Osaka, zero constructor arguments), writes random values to that state (mapping
entries at the sample's arguments, the caller, the contract and zero), and calls the function
with arguments drawn from boundary values (0, 1, the type's extremes, powers of two and their
neighbours) and random ones. The specs are evaluated at the observed values with the verifier's
own encoding and Z3, so they mean what the proofs assume:

- where the requires hold (and, for a public or external function, the contract invariants) and
  the call returns, the ensures (and the invariants) must hold;
- where the requires and the succeeds-if hold, the call must not revert.

```text
$ solar-verify --spec-check tests/cases/speccheck.sol
✘ Vault.bad_inc (@custom:trusted): 1 of its specs violated; 256 samples, requires held in 123, returned in 123
error: ensures does not hold
   ╰ note: counterexample: x = 7; returned result = 7
...
✔ Vault.ok_vacuous (@custom:trusted): 256 samples, requires held in 0, returned in 0
warning: Vault.ok_vacuous (@custom:trusted): no sample satisfied the requires: the check is vacuous
```

Each violated spec is reported once, with the first counterexample: the arguments, the state the
specs read, and what the call returned or that it reverted; the exit status is then 1. The counts
show how often the requires held and the call returned, and a warning marks a check no sample
reached. A sample whose specs read what the harness does not observe (ghost state, mapping
entries at other keys, structs, arrays and nested mappings, which keep their constructor values)
counts as undetermined. A function whose parameters or returns are not value types, a public
library function, or a contract whose constructor reverts on zero arguments is listed as not
tested. So is an internal function tested in a contract of another file, when its signature
names a type that the contract does not inherit and its file neither declares nor imports by
name (`import {T} from`), as the wrapper could not name it; an inherited state variable of such
a type gets no setter and keeps its constructor value. This is testing, not proof: a check that
holds may fail on inputs no sample drew.

## Spec mutation testing

`solar-verify mutate FILE.sol` measures how much a file's specs pin down. It mutates the bodies of
functions that some spec reaches, re-verifies each mutant in the mutated function and every
function that can reach it, and reports each surviving mutant as a warning at the mutated code.
Only a failure with a counterexample kills a mutant.

The operators replace relational (ROR), arithmetic (AOR) and logical (LCR) operators, booleans
(BOOL) and decimal constants (CRP), and delete expression statements (SDL) and `if` guards that
only revert (GDL). Inline assembly and the bodies of `@custom:trusted` functions, which are not
verified, are not mutated.

```text
$ solar-verify mutate --per-fn 3 examples/Counter.sol
killed     Counter.constructor SDL line 11: `limit = _limit;` -> `` (by Counter.constructor)
...
survived   Counter.max ROR line 34: `>=` -> `>`
mutation results:: 7 killed, 1 survived, 0 equivalent, 0 undecided, 0 stillborn; score 7/8 = 88%
```

A mutant counts only against a baseline that verifies: the unmodified file is verified first, and
a mutant is re-verified in the functions that verify there. A function whose own baseline does not
verify (a counterexample, an unsupported construct, a solver unknown), or which has no spec of its
own and no function reaching it that verifies, has its mutants skipped: one `skipped` line and one
error at the function give the verifier's reason, the summary counts them apart from the score,
and the exit status is 1. The other functions of the file are mutated as usual.

```text
$ solar-verify mutate --no-tce tests/cases/mutate_baseline.sol
killed     MutateBaseline.ok_verifies AOR line 10: `+` -> `-` (by MutateBaseline.ok_verifies)
...
skipped    MutateBaseline.bad_unsupported: 3 mutants, baseline does not verify: unsupported: unknown function `_derivedStorage`
...
mutation results:: 6 killed, 4 survived, 0 equivalent, 0 undecided, 0 stillborn; score 6/10 = 60%; 13 mutants in 5 functions skipped: baseline does not verify
```

A spec that names what only a derived contract declares does not verify on its abstract base, so
the base's functions are skipped when its file is mutated on its own. Overloads are verified under
one name, so one that does not verify leaves the others without a baseline too.

Flags:

- `--list`: print the mutants of every function a spec reaches, without running the verifier.
  A run draws the same mutants, and runs or skips each.
- `--json`: also print one JSON row per mutant; a skipped one has a `reason`.
- `--ops ROR,AOR,...`: the operators to use (default all).
- `--per-fn N`: at most N mutants per function (default 12), drawn round-robin over its operators
  in a `--seed`ed order.
- `--max-affected N`: re-verify at most N functions per mutant (default 8).
- `--only Contract[.fn]`, `--jobs N`, `--timeout MS`, `--strict`: as for verification.
- `--solc PATH`, `--no-tce`: with solc (from `--solc`, `$SOLC` or `PATH`), a survivor whose
  optimized bytecode equals the original's is equivalent and leaves the score; one in a function
  no bytecode contains, or in an internal function or modifier, stays a survivor with a note.
