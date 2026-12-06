# Certification facts

`solar -Zemit-certify-facts=DIR` writes, for every contract of the compilation, the facts the
certification driver needs about its source, as documents of the `solar-certify` schema
([`crates/certify-schema`](../crates/certify-schema)):

- `DIR/<Contract>/interface.json` (kind `interface`): its external entry points by selector (a
  library's by the signature solc selects them by, a struct named as `L.S`), with
  each parameter's and result's ABI words; events and their topics; the constructor, `fallback` and
  `receive`; immutables, numbered as `-Zemit-lean-stages` numbers their placeholders (base contracts
  first, in declaration order); the storage layout; the C3 linearization, most derived first; and
  the NatSpec of the contract and of each entry point. An entry point's tags are resolved as solc
  resolves them for userdoc and devdoc: those it lacks come from the base function its
  `@inheritdoc` names, through the functions it overrides, or, when it has none, from the one
  function it overrides, never `@inheritdoc` or a `@custom:` tag, with `@return` renamed after
  its results. Its `@custom:requires`, `@custom:ensures` and `@custom:succeeds-if` tags are those
  the driver reads: the own tags of the most derived function definition with its selector, so a
  getter has only those of a function it overrides.
- `DIR/<Contract>/source_facts.json` (kind `source_facts`): every loop of the code the contract runs
  (its linearization and the library and free functions it runs inline), every cycle of internal
  calls, and every construct outside the certified subset.

The facts are read from solar's own front end: the solc-compatible AST JSON of the sources, the
ABI and the storage layout. The option keeps the ASTs until the documents are written and changes
no compilation output (`crates/solar/tests/it/certify_facts.rs` checks the bytecode).

## ABI words

A static parameter is a list of words in calldata order: `bool`; `uint` of 160 bits for `address`;
`uintN` and `intN`; `enum` with the enum's member count; `uint` of 256 bits for `bytes32`;
`fixedBytes` for `bytesN` below 32 bytes; a static array's element words repeated; a struct's
members' words in order. A dynamic parameter (`bytes`, `string`, `T[]` or an aggregate holding
one) has `null` words.

## Loops

Each loop has its holder (`Contract.function`, or `Library.function` for inlined library code),
its kind, its nesting depth in the holder, whether only creation runs it, its counter (a `for`
loop's unsigned counter, stepped by one, compared with a limit; each bound a literal, a parameter,
a storage slot or other source text), its trip count when it is closed on every call (literal
bounds, modifier arguments included, at most 256 iterations), its `@custom:invariant` lines and
the words for what its body and update contain:

| word | what |
|---|---|
| `loop` | a nested loop |
| `break`, `continue`, `return` | the statement |
| `assembly` | an inline assembly block |
| `log` | an `emit` |
| `revert`, `require`, `assert` | the statement or call |
| `delete` | a `delete` |
| `decrement` | `--` of a `uint256` local |
| `decrement of other than a uint256 local` | any other `--` |
| `increment of an element or member` | `++` of an index or member expression |
| `increment of other than a uint256` | `++` of a narrower or signed word |
| `mapping write` | an assignment to a mapping or array element |

## Features

`features` lists every construct outside the certified subset, in the order the driver reports
them (the linearization's code, most derived first, then the inlined code; then recursion; then
the ABI), each with the feature and detail the driver's `BLOCKED` line prints and whether only
creation reaches it: `imports`, `inheritance: base constructor arguments`,
`inheritance: modifier on a base constructor`, `external call`, `contract creation` (CREATE, or
CREATE2 for `new C{salt: ...}`), `memory allocation` (`new T[](n)`, `new bytes(n)` and
`new string(n)`, which create no contract),
`inline assembly` (with the Yul builtins, statements and Solidity names it uses), `loop`,
`value transfer`, `constructor parameters`, `fallback`, `account read`, `environment` (also
for a `@custom:` line that reads the block, the transaction or gas, which the driver reports when
the NatSpec is the specification), `recursion`, `ABI types` and its `dynamic parameter`, `dynamic return`, `nested dynamic type` and
`bytesN below 32 bytes` kinds, and `no functions`. A `loop` is not listed when only creation runs
it or when every runtime loop has a closed trip count; the driver routes those loops itself.
Features of the ABI carry the span of the entry point's declaration.
