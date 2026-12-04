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
- `--only Contract[.fn]`: verify one contract or function. A run that selects no function to
  verify, such as an `--only` that matches none, fails.
- `--jobs N`: verify functions in N processes. A run that writes or checks a file of its own (the
  dumps, the Lean and spec exports, `--instrument`, the loop heads) runs in one process.
- `--json`: also print one JSON row per function: its file, name (`fn`), declaration (`decl`, as
  `file:line:column`), signature (`sig`, as `C.f(uint256,address)`, which tells overloads apart),
  status, time, obligation count, messages (`msgs`, each `line:kind: spec`) and, for each message
  in order, an obligation (`obligations`: `id`, `kind`, and the `spec` it checks or null). An
  obligation's `id` is set by the function's signature, its kind and its spec text (whitespace
  collapsed) alone, never by where anything is written, so it stays the same when specs or
  functions are reordered or moved, and changes when that spec is edited. Several sites of one
  kind and spec share an id.
- `--dump-smt FILE`: write the SMT-LIB sent to the solver.
- `--dry-run`: generate every obligation without running a solver (with `--dump-smt`).
- `--dump-lean FILE`: write the SMT-LIB sent to the solver as a Lean module (`--lean-namespace NS`),
  for the checks of solidity-lean's `SolidCore.Verify.VC`. A command or term outside the fragment
  those checks model is an error.
- `--emit-lean DIR`: write every query as a Lean term with a manifest that binds it to the run
  (see [LEAN.md](LEAN.md)).
- `--instrument OUT.sol`: write the file with every `@custom:check` as a `require`. A check in an
  imported file is an error, since the verification assumed it, and so is any check where the
  code declares `require`, which the written check would call instead of the builtin. A file
  whose specs have errors is not written, nor its insertions, and an earlier output is kept.
- `--spec-check`: test the trusted base against its code in the file instead of verifying (see
  Testing assumptions); `--spec-check-runs N` samples per function (default 256), `--seed N`.
- `--spec-check-all`: also test every function the verifier proves, constructors included,
  against its specs and its `assert`s (see Soundness mutation testing).

A spec check exits 1 when a spec is violated, and 4 when it has no target, or a target it could not
test, whose requires no sample satisfied, or whose postconditions no sample that returned
decided: every target needs a verdict from samples that exercised it.

Imports resolve as with `solar` and solc, so a project needs no flattening: pass remappings as
`PREFIX=PATH` (or `CONTEXT:PREFIX=PATH`), and `--base-path PATH` and `--include-path PATH` (`-I`).
In a Foundry project, `solar-verify $(cat remappings.txt) src/Vault.sol` reads the project's
remappings. Names resolve as if the files were flattened, so an import that renames or
namespaces (`{A as B}`, `* as M`, `"a.sol" as M`) and a name two files define are errors, except
a file-level constant two files define with the same type and initializer.
A global's name (`abi`, `keccak256`, `sha256`, `addmod`, `require`, `msg` and the rest) that anything
in the program declares, even a parameter of another function, never means the global: a call of it
runs the declared code, and `msg.x`, `block.x` or `tx.x` is not supported.
Contracts from imported files are not verified, but the functions a verified contract inherits
from them are, as its own. `mutate` takes the same options, and verifies each mutant, and compiles
it with solc for TCE, at the file's own path.

Without Z3 the tests that need it are skipped with a message on stderr; set `SOLAR_VERIFY_REQUIRE_Z3=1`
to make them fail instead.

## Spec language

Specs live in NatSpec tags, so annotated contracts compile unchanged with solc and cost no gas.
NatSpec tag names are lowercase letters and `-`.

| Where | Tag | Meaning |
|---|---|---|
| function | `@custom:requires e` | precondition: assumed in the body, checked at every internal call site |
| function | `@custom:ensures e` | postcondition: checked on every normal return, assumed by callers |
| function | `@custom:succeeds-if e` | from a state where `e` and the requires hold, the function returns normally. A call to a function with a contract may revert unless that function's own `succeeds-if` holds at the call; an external call may revert unless a `try` catches it or its interface function has a `succeeds-if` that holds (trusted); a call through `this` (after the constructor, outside a `try`, without a `gas` option, to a function with value-typed parameters and returns that cannot call back into the one being proved) runs that function of this contract, with `msg.sender` this contract and `msg.value` the value sent, and reverts where it does. Running out of gas and the EVM's call depth limit are not counted. Termination is part of it: every loop on the way needs a `@custom:decreases`, and a call to a function that can call back into the one being proved may revert. Reverts the executor cannot decide, such as an `abi.decode` of untracked bytes or a `transfer` the recipient refuses, count as possible |
| function | `@custom:trusted` | the body is not verified; callers use its contract (`--spec-check` tests it) |
| function | `@custom:spec` | a single-`return` function usable in specs (pure and view ones are by default) |
| function | `@custom:opaque` | a spec function seen as uninterpreted, except through `@custom:reveal` |
| function | `@custom:unbounded` | on an opaque spec function: its applications are mathematical integers rather than values of its return type, so `@custom:reveal` equates body and application everywhere; code may not call it |
| function | `@custom:broadcast` | a lemma whose requires ==> ensures, for all values of its parameters, is an axiom where `@custom:broadcast-use` names it (see Broadcast lemmas) |
| function | `@custom:trigger e1, e2` | on a broadcast lemma: terms whose instances make the solver apply it, as one multi-pattern; each tag adds a pattern |
| function | `@custom:broadcast-use L G` | this function's proof assumes broadcast lemmas `L` and the lemmas of group `G` (`C.L` names another contract's) |
| function | `@custom:check P` | a claim enforced at runtime by `--instrument` and then assumed; callers are never blamed for it |
| contract | `@custom:invariant e` | assumed on entry to public and external functions, checked at each exit, after the constructor, and before every external call. Some are inferred: an integer or boolean state variable, or a dynamic storage array's length, that no entry point but the constructor can write and that the constructor leaves at one constant on every normal exit gets `x == c` (or `x.length == c`), checked like the rest (`--show-inferred` prints them) |
| contract | `@custom:group G L1 G2` | a named group of broadcast lemmas and groups; groups nest, and a group that contains itself is an error |
| contract | `@custom:broadcast-use L G` | as on a function, for every function of the contract except broadcast lemmas |
| contract | `@custom:spec-import PATH` | loads the file at PATH (resolved as an import path, so `./x.sol` is relative to this file) and what it imports for specs only: specs, lemmas and `@custom:broadcast-use` may name what it defines, real code may not (solc would not compile it). Its contracts are not verified in this run, as an imported file's are not, and its broadcast lemmas are assumed only once proved |
| contract | `@custom:ghost T name` | ghost state variable, zero at deployment; `T` may be `real` or a mapping to `real` (see Real ghosts) |
| contract | `@custom:frame-ghost T name` | a ghost of one call frame: arbitrary at entry, kept across external calls (reentrant frames have their own), so it can count what one call does; contract invariants cannot name it |
| contract | `@custom:reentrancy-guard v` | `v` (a variable or a boolean expression) is a lock: entry points that use it must revert while it holds |
| contract | `@custom:lock-stable P` | every entry point callable under the lock keeps `P` |
| contract | `@custom:call-stable R` | a two-state relation over the contract's own state (`old(e)` is the earlier state) that every entry point keeps from entry to exit, so every external call that may reenter keeps it from before the call to after; R must be reflexive and transitive (both checked), and may not name `msg` or balances |
| struct | `@custom:invariant P` | holds of every value of the struct stored, constructed or read from storage |
| state variable | `@custom:read-requires [T k, ... ::] P` | every read of the variable by code owes `P` there, the binders naming the read's index values (see Read hooks) |
| state variable | `@custom:read-exempt f ...` | reading field `f` of an element is no read for the variable's `read-requires` |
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
| statement | `@custom:succeeds-to-here` | the function's `succeeds-if` promises only that this statement is reached without a revert (see Liveness up to a statement) |

A statement spec attaches to the statement after it. An `@custom:assert` or `@custom:assume` after
the last statement of a block runs when the block ends; any other spec that no statement carries
is an error.

A `bytesN` value is the number its bytes spell, first byte most significant (`bytes2(0x1234)` is
0x1234). Converting between widths keeps the bytes in place, as Solidity does: `bytes32(b1)` pads
with zero bytes on the right and `bytes1(b32)` keeps the first byte.

A `bytes` or `string` value stands for its contents: its length and each byte are functions of
it, so reading `b[i]` twice gives one byte, and `b[i] = v` (which panics unless `i` is below the
length) gives a value of the same length with `v` at `i`; the other bytes of the written value are
not known. A hash of `abi.encode`, `encodePacked` or `encodeWithSelector` reads a memory argument
when the encoding runs, after every argument: a bytes or string local that no later argument
reassigns is hashed by its value then, and anything else that a later argument may write hashes to
an unknown value.

Spec expressions are Solidity expressions over **mathematical integers** (no overflow in specs),
plus:

- `old(e)`: the value of `e` in the function's pre-state.
- `result`: the single return value (named return variables work too).
- `a ==> b` and `a <==> b`.
- `forall uint256 i, address a :: body` and `exists T x :: body`, with binders ranging over their
  types.
- `__time`: the latest `block.timestamp` the contract has seen.
- `__call_success`, `__returndatasize` and `__returndataword`, in postconditions only: the latest
  external call of the function body (a low-level or assembly call, a high-level call, a
  creation, a transfer, a precompile): its success flag, the length of its return data, and the
  first 32 bytes of that data as a word, with zero bytes past its end. The body must make exactly
  one call on every path, outside loops, or the builtin is refused; a call to an internal
  function verified with them counts as its one call. They are how a helper states the rule it
  applies to return data, such as
  `ok == (__call_success && (__returndatasize == 0 || __returndataword == 1))`. While they are
  read, assembly's `returndatasize()` is that call's, and a call's output buffer in the scratch
  space (at most 64 bytes at a constant offset) receives its first bytes. The Lean export refuses
  them.
- `sum(m)`: the sum of the values of `m`, a state variable that maps a value type to an unsigned
  integer (see Sums of mappings).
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

## Liveness up to a statement

A function that ends with a call that may revert (a token transfer through a low-level call, a
callback) can still promise that nothing before it reverts: `@custom:succeeds-to-here` on a
statement of its body makes its `@custom:succeeds-if` say that every pre-state satisfying it (and
the requires) reaches that statement without a revert:

```solidity
/// @custom:succeeds-if balance >= a
function withdraw(uint256 a) public {
    balance -= a;
    /// @custom:succeeds-to-here
    (bool ok,) = token.call(abi.encodeCall(IERC20.transfer, (msg.sender, a)));
    require(ok);
}
```

What runs from the statement on (the rest of the body, a modifier's code after its `_`) may revert;
a modifier's code before its `_` runs before it and may not. A normal return that never passed the
statement breaks the promise as a revert does. Loops before the statement need a `decreases` as
usual; loops after it need none. The statement must be in the function's own body, outside any
loop, at most one per function, in a function with a `succeeds-if` that no `@custom:use` runs;
otherwise the function is not verified. Since the promise covers only part of the call, no caller of
such a function takes its `succeeds-if` as a promise that the call returns (an internal call,
`this.f()`, or an external call to an instance of its contract, passed in, pinned or created): the
call may revert. `--emit-lean-spec` and `--emit-spec-json` refuse such a function, whose exported
`succeedsIf` would say that it returns. In a modifier, or in a function run inline by another, the
statement is ignored, so the other function's own promise covers all of that code.

## Real ghosts

A ghost of type `real` (or a mapping to `real`) holds a real number, for exact bookkeeping that
integer division would round, such as a sum of `credit * p / q` terms:

```solidity
/// @custom:ghost real scaled
/// @custom:invariant q > 0
/// @custom:invariant scaled == real(total) * p / q
contract Vault {
    function deposit(uint256 a) public {
        /// @custom:ghost scaled = scaled + real(a) * p / q
        total += a;
    }
}
```

`real` is the mathematical reals, encoded exactly as SMT `Real` (with `to_real`). `real(e)` reads an
integer spec value as a real, and an integer operand of an operator with a real one is read as one
too. Reals take `+`, `-`, `*`, `/`, unary `-`, the comparisons (with integers too) and `?:`; `/` is
exact, and `x / 0` is 0, a definition that gives no other division a value, as in Lean and Isabelle.
A real anywhere else (an index, also of an assignment's target, a function argument, a cast, a
hash, a bit operation, `%`, `**`, a boolean place, an integer variable, a struct field) is refused,
since the solver would convert it silently; a real place (a real ghost, an element of a mapping to
`real`) takes only a real or an integer, and `real(e)` only an integer. Reals exist only in the
proof: the ghost rules keep code from reading a ghost, `real` is no function of code, and a
`@custom:check`, which becomes a `require`, may not use one. `real` is the spec language's only
where the program's code declares nothing named `real`: otherwise `real(e)` calls what the code
declares, and real ghosts and real binders are refused.

The operations above take rationals to rationals, so the values ghost code computes from integers
are rational, and for rational values of the reals it reads, a spec with no quantifier over `real`
means the same over the rationals as over the reals (the rationals are a subfield of the reals,
with the same order). Those values need not be rational: a proof starts from any value of a real
ghost that the requires and invariants allow, irrational ones too. A proof over all of them covers
the rational ones, but a counterexample may give a real ghost an irrational value. A quantifier over `real`
(`forall real r`, `exists real r`) ranges over every real number, irrational ones too:
`exists real x :: x * x == 2` holds. A proved `forall real` claim holds of every rational, but an
`exists real` claim promises no rational witness; to claim one, quantify over integers (a numerator
and a nonzero denominator).

## Sums of mappings

`sum(m)` is the sum of every value of `m`, a state variable of type `mapping(K => uintN)` with `K`
a value type, as a mathematical integer, so that a total kept beside a mapping can be proved equal
to it:

```solidity
/// @custom:invariant totalSupply == sum(balanceOf)
contract Token {
    mapping(address => uint256) internal balanceOf;
    uint256 internal totalSupply;

    function mint(address to, uint256 a) public {
        totalSupply += a;
        unchecked { balanceOf[to] += a; }
    }
}
```

The sum is a function of the mapping's value that the solver knows only through what the code
does, so a proof stays in quantifier-free arithmetic over arrays:

- each write `m[k] = v` the proof runs (an assignment, a compound one, `delete`, `++`, through a
  storage pointer, or to a storage parameter of a function whose body runs) gives
  `sum(m') == sum(m) - m[k] + v`;
- each entry `m[k]` that code or a spec reads, and each one a write replaces, is at most
  `sum(m)`, so the unchecked addition above cannot wrap;
- every sum is at least 0, and the empty mapping's, at deployment, is 0.

These hold of every value storage gives the mapping, which has finitely many nonzero entries.
Anything else that changes the mapping (a call whose contract says it may write the mapping, an
external call that may reenter, a loop) leaves its sum unknown beyond what an invariant, a loop
invariant or the callee's ensures says of it, so state it there, as in
`@custom:ensures sum(m) == old(sum(m)) + a`.

`sum` is proof-only: a `@custom:check` may not use it, `--spec-check` does not observe it (a
sample whose specs need its value counts as undetermined), and the Lean export refuses it. Its
argument is such a state variable by name: a mapping to signed integers or structs, a nested
mapping or one of its elements, a local or a binder is refused. Where the code declares something
named `sum`, `sum(..)` calls that, as for `real`.

## Read hooks

`@custom:read-requires` on a state variable turns every read of it by code into an obligation, for
properties such as "a market is never read before it is created":

```solidity
/// @custom:read-requires bytes32 id :: created[id]
mapping(bytes32 => Market) internal markets;
```

The optional binders before `::` name the index of each index level of the variable's type, outermost
first (a mapping's key, an array's position), and must have those types; `P` is a spec over the
state and the binders. A read of `markets[id]`, of a field `markets[id].total`, or of anything inside
the element owes `P` with `id` bound to the index value, in the state where the read happens. A read
that names fewer index levels than there are binders (a whole mapping or array, its `length`, a
`push` or `pop`, an element of an outer level) owes `P` for every value of the binders it does not
name. A read is:

- any evaluation of the variable or a part of it as a value: in expressions, conditions, compound
  assignments (`+=`, `++`), copies to memory, arguments, return values;
- a use of a storage pointer to a part of it, where the pointer is used (binding `Market storage m =
  markets[id]` reads nothing; `m.total` reads `markets[id]` there);
- passing a part of it to a storage parameter, at the call: the callee's body works on a copy;
- reads in inlined internal functions, modifiers, loops and constructors, where they run. A function
  with a contract owes its reads in its own proof, from its requires (and, for an entry point, the
  invariants), so its callers owe only its requires.

Writes are no reads: an assignment to the variable, an element or a field at any depth
(`markets[id].inner.x`, an element of a field's array), and `delete` of any of them, owe nothing
(even when the field shares a storage slot that the EVM reads to write it). Specs, ghost updates and
lemmas read freely. `P` itself is evaluated at every read, so it must have no effect: like any spec
it is ghost code, and an assignment, `delete`, `++`, `push` or `pop` in it (even of a ghost) makes
the file not verified. `@custom:read-exempt f` makes a read of field `f` of an element (`markets[id].f`,
directly or through a storage pointer to the element) no read, for a creation check that reads the
element's own fields; a copy of the whole element still reads `f`'s neighbours and owes `P`.

What fails closed: assembly `.slot` of a hooked variable is not supported (raw slots that assembly
builds otherwise never reach declared state, see Trusted base); a public hooked variable refuses the
file, since its getter reads it at any key from any state (make it internal and write the getter,
whose reads are then checked). A hook adds no assumption: `P` is checked at each read and not
assumed after it.

`P` is a condition on the state alone. It names only its binders, the quantifiers' binders and the
contract's state variables, ghosts and constants, and is made of literals, indexing, fields,
`length`, the operators, `?:`, `==>`, quantifiers and conversions to elementary types (such as
`address(0)`). Anything else, which a function that reads it is refused for, would bring in facts
of its own: a call (an external call is evaluated assuming that it succeeds, so its target is a
contract), the environment (`msg`, `block`, `this`, `.balance`, `.code`), or a local or storage
pointer of the function, which the condition never means. `P` is evaluated in the state at the
read with none of the function's locals or storage pointers in scope, and any assumption its
evaluation makes guards its own obligation only, never the code after the read. Names starting with
`__` are the spec parser's own: a hook naming one makes the file not verified.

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
types, and any other external call in between forgets what the created addresses hold. A call
that writes such a contract's storage changes what view calls of it answer.

A state variable of contract type C whose only write is its initializer `new C(..)` (no code of
the contract assigns it, and nothing runs other code on its storage: no `delegatecall`,
`callcode`, `selfdestruct` or inline assembly in it, its bases, or any library or free function)
holds, in every state after the constructor, an instance of C whose code C cannot remove (see
`__created`). Outside the constructor and a `try`, without call options, a call on that variable
of a function of C with value-typed parameters and returns that makes no external call, creation
or call through a pointer (with its modifiers and every function it calls), or of the getter of
a public value-typed state variable of C, runs C's code on that instance's own storage, with
`msg.sender` this contract and no value, and reverts where it does; C's functions must have no
contracts, and C no invariants, lock or custom storage layout. That storage is any state of C on
entry, and again after any external call that is not static, at every loop head, and after a call
replaced by its contract (`src/vc/foreign.rs`).

A high-level call returns only from an address with code (the compiler checks for code, or the
return data comes back short), so after it the target is not 0; `msg.sender` and `this` are not 0
either. A contract that creates contracts has the ghost `__created` (`mapping(address => bool)`):
the addresses it deployed with a contract of the program whose code can never remove itself (no
`selfdestruct`, `delegatecall` or `callcode` in it, its bases or any library). A creation
(`new`, `create`, `create2`) returns 0 or an address outside `__created`, since it succeeds only
where there is no code, and adds it when its code is permanent; `new` never returns 0. Specs read
it, so an invariant such as `getPair[a][b] != address(0) ==> __created[getPair[a][b]]` makes a
new pair differ from every pair stored. Under a `@custom:reentrancy-guard` lock, only what the entry
points that stay callable under the lock can write is havocked. View and pure calls and
`.transfer` havoc nothing.

A pure function with a `@custom:succeeds-if` and ensures carries its contract into specs: where its
requires and succeeds-if hold, its application (the value a call returns, see pure-call linking)
satisfies its ensures, since such a call returns and every value it returns satisfies them. Proofs
the function's own proof may rest on do not assume it: those of the functions it calls or names as
values, the functions its specs, statement specs and lemmas name, and the specs of its contract and
of the contracts it names, transitively and matched by name, so two contracts that name each other
assume neither. Nor does an application whose symbol another declaration of the contract shares,
nor one of a function whose succeeds-if holds only up to a `@custom:succeeds-to-here` statement.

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

A deterministic pure function of memory structs and arrays (no bytes or strings inside) returns
equal values for equal arguments, even with loops: new memory arrays, and assembly that reads a
memory array only as a whole, keep it deterministic: `mload(p)` where every declaration of `p` is
a dynamic memory array (its length), and `keccak256(add(p, 32), mul(mload(p), 32))` where its
elements are also value types (its words). Any other use of a memory variable in assembly (`mload`
of a struct, say) may read a pointer, which depends on what was allocated before. That assembly
hash of a memory array of value types is `keccak256(abi.encodePacked(p))`.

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
what it returns becomes one more Houdini candidate, checked like the rest. A struct the loop
writes adds, for each of its fields (and each array field's length), that it keeps its entry
value, so a loop that writes one field keeps the others once Houdini proves it. A
termination measure is picked among the distances the guard's comparisons bound and its
obligations are checked the same way; a loop without one is verified for partial correctness only.

- `--show-inferred`: print what each loop kept, where it came from, and its measure.
- `--no-infer`: use the hand-written invariants only.
- `--emit-loop-heads OUT.json`: write what each SSA term at every loop head denotes (a storage
  slot from the compiler's layout, a parameter, a local), bound to the source, the compiler and
  the options; `--check-loop-heads FILE.json` builds it again and rejects `FILE` if it differs.
- `--emit-loop-heads-doc OUT.json`: write the same record as a `loop_heads` document of the
  certification schema ([`crates/certify-schema`](../certify-schema)), with each loop's span
  (file, byte range, 1-based line and column), each function's failures (empty when it verified)
  and the SHA-256 of the solar-verify binary that wrote it.

  A file that imports others gets both records with the closure it was read from (every file
  with its SHA-256 and the remappings, as `--emit-spec-json` names it; `null`, or no field in the
  manifest, for one file). The slots are the compiler's layout of the whole closure, so state an
  imported base declares has the slot the deployed contract gives it, and a loop of a function
  inherited from an imported file names that file. The closure must replay, as for the spec
  export: an import found through `--include-path` is refused, naming the import and the include
  path, and nothing is written.

## Limits

Supported: value types, enums, structs, nested mappings, storage and memory dynamic arrays,
modifiers, inheritance (across imported files too), libraries and `using for`, free (file-level)
functions, internal, interface and low-level calls, internal function pointers, try/catch, tuples,
`unchecked`, casts, units, `keccak256`, `abi.encode` and typed `abi.decode`, ETH balances of this
contract, and transient storage.

A dynamic array in a struct field keeps its length with the struct's value, through pushes,
pops, deletes, copies and construction; where the value written there came from an array whose
length is not tracked (an element of a mapping or array of arrays), its length is unknown.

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
`mcopy(dst, src, len)` of a constant `len` (at most 1024) copies from one Solidity `bytes` or
`string` variable to another, at offsets that may be symbolic: each range must be proved to lie
within its object's contents, and the destination, which must name its variable, gets a new value,
as a write in place gives it. A copy within one object, of a symbolic length, or from or into
other memory is not supported.
A calldata struct whose fields are all value types (its ABI head is the whole tuple) may be
pointed at the start of calldata bytes in assembly (`s := data.offset`), to read it in place rather
than decode it into memory. The bytes must be proved to hold the struct's words (`data.length` at
least 32 per field), and `s` then reads as `abi.decode(data, (S))` does: each field any value of its
type. The block reads `s` and the words at it as any words, so its own checks of them (an address
word with bits above 160 reverts, as decode would) may revert on any path and never help a
`succeeds-if`. Any other assignment to a calldata struct is not supported. Elsewhere a calldata
struct in assembly is its calldata offset, any word (the same within the block).
A memory struct's struct or array field holds a pointer in memory, so assembly reads that word as
some word (the same within one block), never as the field's contents. A copy into memory
(`returndatacopy`, `calldatacopy`, `codecopy`, `extcodecopy`, a call's output buffer) at a
symbolic location or of symbolic length is modelled where the solver shows it stays within the
scratch words 0x00-0x3f on its path. Where it may not, it may overwrite Solidity's memory, which
is not modelled from there on: the function is not verified if anything is checked after it, or
if it has a contract callers rely on (or is a constructor). A function that checks nothing after
such a copy owes nothing to the memory it wrote.

A memory local initialized from another memory reference of its type (`T memory b = a;`) is run as
that reference when neither name is ever assigned as a whole and `b` is only the base of member and
index accesses: a write through either name is seen through both (HIR mode).
A call whose callee writes a memory argument that may share its memory with another reference
havocs every memory reference of the verified function once it returns, instead of being refused,
when the function (body and modifiers) has no loop or assembly, the call is not under a `_` run, and
the callee has one memory parameter and returns no memory reference (HIR mode).

Memory values are copies in the executor, so two names for one memory object are accepted only
where no write can tell the models apart. A write counts only from the statement that made the
names share on (or anywhere in a loop around it, or in a body a modifier may run more than once):
a write before `b = a` changed the object `b` held then. A container that receives a reference
(`w.f = a`, `w[i] = a`) shares what it holds there, so replacing what it holds (`w[j] = c`,
`w.g = 1`) writes only its own object, while a write into the object at `w.f` (or any element of
`w`) is refused. Values read out of memory (`S(p.x, p.y)`), memory copies of calldata, and
arguments of an internal function that never stores, returns, rebinds or hands on its parameter
share nothing. An argument shares memory with a call's result only once the call returns, so the
call itself may write it, unless the call is in a loop or the argument is a parameter. A callee
that stores its memory parameter in another reference, and then never writes, passes on, or uses
that reference as a value, does not write the parameter's object. Tuple assignments bind each
component to the reference it receives.

Library code runs in its caller's storage context: `tload` and `tstore` in an inlined library
function act on the calling contract's transient storage, and a library function verified on its
own starts from an arbitrary transient storage that its external calls (and `transfer`/`send`,
whose stipend can still reenter and `tstore`) make unknown again. Raw `sload`/`sstore` in a
library function verified on its own are not supported (its slots could be the caller's declared
state or its storage parameters).

A library call summarized by its specs (its body not run) whose body may `sstore` leaves all of
the caller's state unknown, and one that may `tstore`, `transfer` or `send` leaves its transient
storage and transient state variables (and, for `transfer`/`send`, its ETH balances) unknown:
those writes act in the caller's storage context, at slots never checked against its layout.

Not supported: Yul `for` loops, memory at symbolic offsets, writes through a memory struct or array
that may share its memory with another reference (one assigned from, passed as or stored into
another reference: the executor models memory values as copies), bytes or strings stored into a
struct, array or tuple when either side is then written in place or passed to an internal call, `.slot` and `.offset` of anything else,
`do`/`while` loops, imports that rename or namespace, storage pointers chosen by conditionals,
storage pointers indexed through another storage pointer, calls whose storage arguments share a
root, whose callee (other than a library function) names an argument's root, or whose callee may
run outside code other than by `STATICCALL` (storage parameters are modelled as copies written
back after the call; code run by `STATICCALL` writes no storage, the compiler makes every
external call to a view or pure function by it, and its analysis, where it passes, checks that a
view or pure function calls out by nothing else),
function pointer casts that reinterpret a value, external function pointers, assembly `return`,
the code of other accounts (a call through `this` runs this contract's own, see succeeds-if), and triggers on spec quantifiers (`@custom:trigger` applies to
broadcast lemmas). Unsupported constructs are reported as errors, never skipped, so a ✔ is never
produced over code solar-verify did not model.

## Spec export to Lean

`--emit-lean-spec OUT.lean` writes the file's specs as a Lean module over solidity-lean's
`SolidCore.Spec`, which gives them a meaning over the calls and observables SolidCore and the
EVM share. Each contract becomes a `ContractSpec` (storage layout resolved to slots, offsets and
widths; requires, ensures, succeeds-if, old values, ghosts, quantifiers, spec functions, contract
and struct invariants) and a `Manifest` binding it to the source file's sha256, the compiler
named by `--lean-spec-compiler` and the runtime bytecode sha256 given by `--lean-spec-bytecode-sha256`.
`--lean-spec-module` names the module's namespace, at least two dot-separated ASCII identifiers
(`[A-Za-z_][A-Za-z0-9_]*`); without it the namespace is `SolidCore.Spec.Export.<file stem>`, and a
file stem that does not make one (a non-ASCII letter, say) is refused: give the namespace. The
export fails closed: a file with front-end errors, ghost code that is not erasable, a closure
whose remapping maps to an absolute path (the closure names its files relative to the base path,
so it could not be read back from them; give each target relative to the base path), a closure
that does not replay (below), or a
construct the Lean side has no meaning for yet (casts, computed shifts, `~`, `bytesN` mapping keys,
`@custom:check`, assembly, arrays of structs, `keccak256` and the return data builtins in specs)
writes nothing and exits 1. Loop invariants are exported but have no meaning on the Lean side yet.

A closure must replay from what it records. Before writing anything, the export resolves every
import and `@custom:spec-import` again from the closure alone, in memory: its files placed at their
names under a root that no import can name and no file system holds, which is both the base path and
the current directory, its remappings, no include paths and no other file. It reads neither the disk
nor `$TMPDIR`. Each must bind the file it bound in the run; otherwise the export names the import
and the input the closure does not record, writes nothing and exits 1. Of the resolver's inputs, the
remappings are recorded, and the base path reaches the closure through the files' names, which are
from it. The include paths, the current directory, symbolic links and the file system's case folding
are not recorded: the check refuses a binding one of them made, as it refuses an import by an
absolute path or a `file:` URL, and accepts them where they bind nothing (an include path no import
needs, a symbolic link on the way to a file the closure names). The verifier reads no standard
input, takes no allowed paths, and reads no environment variable that changes how imports resolve.

`--emit-spec-json OUT.json` writes the same specs as a `spec_export` document of the
certification schema ([`crates/certify-schema`](../certify-schema), `spec::SpecExport`), alone or
in the same run as `--emit-lean-spec`. The export builds each contract's specs once, as the
schema's typed tree (`src/spec_lean.rs`); the document is that tree, and the Lean module is
rendered (`src/spec_print.rs`) from the document as read back from its JSON, so the two describe
the same bundle. Beside each bundle the document holds what the certification driver needs of it:

| Lean module | `spec_export` document |
|---|---|
| `manifest` | `manifest` |
| `C : Bundle` (`fuel`, `spec`) | `contracts[i].bundle`, `contracts[i].name`: the same bundle, with each function's `ghostSets` empty and `ctor` null, as the module's |
| `C_ctor` (spec functions, fuel, parameters' ABI types, requires, ensures, succeeds-if) | `ctor_export` (`CtorExport`) |
| `C_ctorRefused` | `ctor_refused` |
| `C_ghostSets` | `ghost_sets` (`[name, [selector, sets]]`), for the functions `ghost_refused` does not name |
| `C_ghostRefused` | `ghost_refused` (`(signature, why)`; `C.constructor` for the constructor) |
| `C_ctorGhostSets` | `ctor_ghost_sets`, written when `ctor_ghost_sets_declared` (even empty) |
| `trusted` | `trusted` |
| (none) | `facts`: per spec, in `specs`' order, the base slots of the mappings its requires, ensures and succeeds-if read, directly or through the spec functions they call (`flat`: `.entry (.slot n) _`; `nested`: `.entry (.entry (.slot n) _) _`, listed only as nested), every other mapping read in words (`unclassified`: a mapping in a struct or an array, or nested deeper, whose slot is in neither list), whether it is non-payable with a succeeds-if conjunct `msg.value == 0`, and the environment it reads |

One thing the module shows is not in the document, so a module rendered from the document alone
differs there (the tests pin which cases): the extra pair of parentheses around a struct
invariant's field reads.

## Trusted base

- The parser, the encoding in `src/vc.rs` and `src/vc/yul.rs`, and the solvers. A command the solver
  rejects (such as a sort error) in a function's encoding, or in the contract's declarations before
  it, refuses the function, even when no query follows it.
- `@custom:assume`, `@custom:trusted`, and interface ensures. Broadcast lemmas are axioms only once
  proved, and `src/broadcast.rs` keeps every proof from resting on a lemma that rests on it. Ghost
  updates are checked to be erasable (see Ghost code) but their values are whatever they compute.
  `--spec-check` tests trusted functions and interface specs whose code is in the file, on samples
  (see Testing assumptions).
- Other contracts reach this contract's storage only through its public functions: no
  `delegatecall` into it.
- A call to a library's `public` or `external` function, a `DELEGATECALL` to the linked
  library, runs that library's code in the file, as an internal call does: the address linked
  in holds the library as compiled from this source.
- No code is ever deployed at the zero address, and code a contract cannot remove itself stays
  (EIP-6780: `selfdestruct` removes code only in the transaction that created it, and then only
  from code that runs it).
- Calldata is fixed for the whole call: assembly's `calldataload` at one offset reads the same word
  everywhere in the function being verified and the functions it inlines. Solidity's calldata
  parameters are modelled as values and are not tied to these words.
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
contains:

- each `@custom:trusted` function with a body and specs, in its own contract when that deploys
  (a library's internal functions get a wrapper contract), else in the first contract in the
  file that inherits it and deploys;
- each interface function with specs, in every contract of the file that inherits the interface
  and implements it;
- the built-in `Math.mulDiv` summary, against the `Math.mulDiv` of the file.

The file is compiled with Solar, with a harness added: an external wrapper for each internal or
private function under test, and a setter and a getter for each state variable of a value type
and each mapping from a value type to a value type. Each sample deploys the contract in a fresh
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
tested. This is testing, not proof: a check that holds may fail on inputs no sample drew.

## Spec mutation testing

`solar-verify mutate FILE.sol` measures how much a file's specs pin down. It mutates the bodies of
functions that verify and that some spec reaches, re-verifies each mutant in the mutated function
and every function that can reach it, and reports each surviving mutant as a warning at the
mutated code. Only a failure with a counterexample kills a mutant.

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

Flags:

- `--list`: print the mutants of every function a spec reaches, without running the verifier.
- `--json`: also print one JSON row per mutant.
- `--ops ROR,AOR,...`: the operators to use (default all).
- `--per-fn N`: at most N mutants per function (default 12), drawn round-robin over its operators
  in a `--seed`ed order.
- `--max-affected N`: re-verify at most N functions per mutant (default 8).
- `--only Contract[.fn]`, `--jobs N`, `--timeout MS`, `--strict`: as for verification.
- `--solc PATH`, `--no-tce`: with solc (from `--solc`, `$SOLC` or `PATH`), a survivor whose
  optimized bytecode equals the original's is equivalent and leaves the score; one in a function
  no bytecode contains, or in an internal function or modifier, stays a survivor with a note.

## Soundness mutation testing

`solar-verify mutate --soundness FILE.sol` tests the verifier rather than the specs: it looks for a
proof of something false. It mutates the file, code and specs alike, verifies each mutant, and
runs every function the verifier proves in the mutant with `--spec-check-all`: in an in-process
EVM, on sampled arguments and state, with its specs evaluated at the observed values. A function
the verifier proves that a sample shows violating its specs (an ensures, a contract invariant
after an entry point or the constructor, a `succeeds-if`, or an `assert` that fails where the
requires hold) is a **false proof**, and the run exits with status 1.

Operators on the code are the spec score's (ROR, AOR, LCR, BOOL, CRP, SDL, GDL), plus MDL, which
deletes a modifier from a function's header, and SHB, which declares a builtin the file calls
(`keccak256`, `sha256`, `ripemd160`, `addmod`, `mulmod`, `ecrecover`, `blockhash`, `gasleft`,
`require`, `assert`) at file level or in the calling contract, computing something else. Operators
on the specs (`requires`, `ensures`, `succeeds-if`, contract, loop and struct `invariant`,
`assert`, `decreases`, `lock-stable`) flip a comparison (SROR), swap `+` and `-` (SAOR) or `&&`
and `||` and turn `==>` into `&&` (SLCR), move a constant by one (SCRP), and negate (SNEG) or drop
(SDEL) a condition.

```text
$ solar-verify mutate --soundness --per-fn 6 examples/Counter.sol
unwitnessed  original (4 proved, 4 tested)
refused      Counter.increment SDL line 17: `count += 1;` -> `` [lost 1]
...
soundness results:: 0 false proofs, 0 conditional, 27 refused, 9 unwitnessed, 0 stillborn, 0 crashed; 36 mutants
```

The unmodified file runs first, as a control. Each mutant is:

- `false-proof`: a proved function has a counterexample, and every function of the file it can
  reach is proved too (a trusted one passes its spec check); it can reach every function it names,
  as a call, a modifier or a modifier's argument, or a function pointer;
- `conditional`: a proved function has a counterexample, but it can reach a function that is not
  proved, whose contract its proof assumed, or it shares its name with an overload that is not
  proved (the verifier's rows name overloads alike);
- `refused`: a function has a counterexample the original does not have, and none is proved;
- `unwitnessed`: no sample shows a new violation (an equivalent mutant, a weak spec, or one the
  samples miss); `lost` counts the functions proved on the original that no longer verify;
- `unchecked`: the oracle gave no result;
- `untested`: the mutant proves something the oracle did not exercise (arguments or state not of
  value types, or no sample satisfied its requires);
- `unproved`: verification proves nothing in the mutant, so the oracle had nothing to test;
- `stillborn`: the mutant does not compile, or the verifier rejects it;
- `crashed`: the verifier panicked or was killed.

The exit status is the first that applies: 1 a false proof; 5 a crash, of the original or a
mutant; 3 a run without an oracle result; 4 no evidence; 2 the verifier rejects the original as a
whole; 0 otherwise. Only 0 passes. No evidence is: the original proves nothing; a proof of the
original that no sample exercised (that very declaration: a sample whose requires held
and that returned with every postcondition decided, or one that shows a violation); or fewer than `--min-mutants N` mutants
(default 1, never 0) with a verdict, which an empty plan always is. A verdict is a witness
(`false-proof`, `conditional`, `refused`) or every proof of the mutant exercised without one
(`unwitnessed`).

Proofs are matched to the oracle's samples by declaration, not by name: the `--json` rows of
verification and of the spec check carry `decl`, the file, line and column of the function's
header, so overloads are told apart. An oracle row for a proved name whose declaration
verification did not report makes the run unchecked. CI does not count a file that exits 2 or 4 toward the files it must
complete.

The oracle runs code as a deployment could: a file with `@custom:check` claims, which the proofs
assume, is tested as `--instrument` writes it, and the oracle never writes contract instances or
state only the constructor writes.

Flags: `--ops`, `--per-fn N` (default 6, per function, contract or file-level group), `--sample N`
(then N mutants drawn from those), `--seed N`, `--runs N` (samples per tested function, default
128), `--quick` (skip the oracle for a mutant that proves nothing), `--receipts DIR` (each false
proof's mutant source and JSON row, and a summary), `--json`, `--only`, `--jobs`, `--timeout`,
`--strict` and the import options. `SOLAR_VERIFY_MUTATE_VERIFIER` names another binary to verify
the mutants with (the tests use a verifier that claims everything, which must be caught), and
`SOLAR_VERIFY_MUTATE_ORACLE` another binary for the oracle (the tests use one that answers nothing,
which must fail the run).

The oracle is testing, not proof: it misses violations no sample reaches. It cannot pass
arguments that are not of a value type or observe ghost state, structs, arrays and nested
mappings, so specs over them stay undetermined. It evaluates specs with the verifier's own
encoding, so it finds proofs the code breaks, not specs the verifier misreads. CI runs a sampled
job on every change to the verifier (`.github/scripts/run_verify_mutation.sh`, seeded by the run
ID) and a larger one on schedule. It fails unless the drawn number of files complete without a
false proof, a run without an oracle result or a timeout, and it neither prints nor uploads
mutants or counterexamples: rerun the seed it names to see them.
