# solar-certify-schema

The versioned JSON interchange of solar's certification: everything solar's exporters hand to
Lean, and everything the certification driver reads back, crosses as a document of this schema,
never as text another program scrapes.

- [`schema/solar-certify.schema.json`](schema/solar-certify.schema.json): the JSON Schema
  (draft 2020-12) of the current version, generated from this crate's types. Regenerate it with
  `CERTIFY_SCHEMA_BLESS=1 cargo nextest run -p solar-certify-schema`.
- [`schema/history/`](schema/history): `<version>.schema.json`, a byte copy of the schema of every
  released version.
- [`schema/versions.json`](schema/versions.json): the SHA-256 of each history file.
- [`tests/fixtures/`](tests/fixtures): one example document of every kind, around Entry's
  certification; [`tests/it/examples.rs`](tests/it/examples.rs) marks which values are Entry's
  and which are illustrative. Regenerate them with
  `SNAPSHOTS=overwrite cargo nextest run -p solar-certify-schema`.

## Documents

Every file is an envelope:

```json
{ "schema": "solar-certify", "version": "2.6", "kind": "stage", "body": { ... } }
```

| kind | written by | read by | what it holds |
|---|---|---|---|
| `stage` | `solar -Zemit-lean-stages` | Lean | one backend stage: lowered MIR, scheduled EVM IR or EVM IR after a pass |
| `stage_manifest` | `solar -Zemit-lean-stages` | driver, Lean | what binds the stages to the source, the compiler build, the options and the bytecode; each stage's digest, pass invocation and predecessor |
| `schedule` | `solar -Zemit-lean-stages` | driver | where stack scheduling put each MIR block and value |
| `interface` | `solar -Zemit-certify-facts` | driver, Lean | selectors, signatures, ABI words, events, constructor, immutables, storage layout, linearization, NatSpec |
| `source_facts` | `solar -Zemit-certify-facts` | driver | loops (nesting, exits, counters, bounds, trip counts), recursion, features outside the subset |
| `spec_export` | `solar-verify --emit-spec-json` | Lean, driver | the specification bundle (`SolidCore.Spec`) as the Lean module's `def C : Bundle` states it; beside it each function's ghost transition, mapping slots, unclassified mapping reads and environment reads, the constructor's spec, and the import closure the export read |
| `loop_heads` | `solar-verify --emit-loop-heads-doc` | driver | what each SSA term at every loop head denotes, and the import closure it was read from |
| `pins` | committed (`tools/certify/pins.json`) | driver | solidity-lean, the spec exporter, solc, the Lean toolchain, the lake packages |
| `backend_output` | driver | Lean | the backend proof modules a run composes with its stages, with their digests and fork |
| `spec_application` | driver | driver, reviewers | specifications applied to a pinned source tree: inputs and outputs with digests, every section's single match and the lines added |
| `loop_leaves` | Lean | driver | a loop function's cut-point leaves, the input of the driver's invariant inference |
| `loop_candidate` | driver | Lean | a loop function's invariant candidates (untrusted; the kernel re-checks them) |
| `asm_cert`, `loop_fuel` | driver | Lean | untrusted certificates the kernel re-checks |
| `lean_report`, `replay_receipt` | Lean | driver | what Lean checked of a module, with each headline theorem's non-vacuity companion and the tool's capabilities; the kernel replay of a closure, with the digest of the statement it replayed and the companion it covered |
| `admission`, `verdict`, `record`, `run_manifest` | driver | people, CI | a run's cgroup admission, verdict, record and receipt manifest |
| `certify_request` | driver | Lean | what a run asks Lean to prove, and the digests of the documents it names, the succeeds-if witness, each loop function's route, any-caller, constructor widths, the negative control it is, and the Lean budget of its parts and of each module that needs its own |
| `solc_ast` | driver (pinned solc) | Lean | solc's compact AST of the source, for Lean's source front end; in a closure run, the closure's listing and every unit's AST |
| `source_differential` | driver (the differential harness) | driver, reviewers | the differential harness's report of one contract: solc's bytecode, solar's runtime bytecode and SolidCore's semantics of the source compared call by call |
| `creation_code` | driver (`CERTIFY_EMIT_CREATION_CODE=1`) | Lean | a request's creation code without constructor arguments, its SHA-256, and the request's `constructor_args` as 32-byte words; only at 2.7, named at most once by a 2.7 request |
| `binding_inventory`, `binding_report` | the stage-pair binding's owner; driver | driver; reviewers | the exact jobs and stage pairs a binding run must check, and the fail-closed report of checking them |

## The driver and Lean

A run crosses from the driver to Lean and back through files only:

1. The driver compiles the source, exports its documents and writes a `certify_request` that names
   each of them with its SHA-256. Lean checks every digest before it reads a document.
2. Lean's `#certify` reads the request, builds the statement and its proof as terms from those
   documents, and writes a `lean_report` where the request says: each theorem with its status,
   axioms and statement, and the probes it documents.
3. The kernel replay of the published theorem's closure writes a `replay_receipt`.
4. The driver checks the report and the receipt, runs the negative controls on edited documents,
   and writes the `record`, the `verdict` and the `run_manifest`.

Lean never reads what the driver prints, and the driver never reads what Lean prints: a value
either side needs from the other is a field of a document.

## Encoding

- Types that mirror a Lean inductive or structure (`stage`'s programs, `spec_export`'s bundle,
  `asm_cert`'s `cert`) use the JSON Lean's `deriving ToJson, FromJson` uses: a constructor
  without fields is its name as a string; one with fields is `{"name": {"field": value, ...}}`
  with the constructor's and fields' Lean names; a structure is an object of its fields; a pair is
  a two-element array, and a product of three or more components is right-nested pairs, as Lean's
  `α × β × γ` is `α × (β × γ)`: `[a, [b, c]]` (a ghost assignment is `[ghost, [keys, value]]`, a
  function's ghost transition `[name, [selector, sets]]`, a frame's call
  `[block, [kept, position]]`); `Option` is `null` or the value. Every field is always written,
  defaults included. Fields marked "not part of the Lean term" (a MIR function's `name`, an EVM
  IR block's `label`) are for people, and Lean ignores them.
- A 256-bit word is a string, `0x` and lowercase hex without leading zeros (`"0x0"`). An integer
  that can exceed 2^53 (spec literals, slots, gas bounds) is a decimal string. Digests are 64
  lowercase hex digits; bytes are lowercase hex without `0x`.
- Writers put the envelope's keys in the fixed order `schema`, `version`, `kind`, `body`, sort the
  keys of every object inside `body` bytewise, indent with two spaces and end the file with a
  newline, so a document's bytes, and its digest, depend on its content only.
- Writers write every document at `VERSION`, but for a `replay_receipt` without a statement
  digest, which the current version cannot state: one read at a version before 2.4 is written
  back at that version, in its shape, and anything else is refused (`Envelope::try_to_json`).

## Reading

Readers are strict. A document is refused when an object has a key twice (in the envelope, a
body, a map such as a record's statuses, or a free-form value such as solc's AST), when a struct
or a constructor's fields are written as an array, when a constructor without fields is written
as anything but its name, or one with fields as anything but an object whose only key is its
name, and when a field is missing or unknown. The envelope's body is decoded straight from its
text, never through an intermediate JSON value that would merge duplicate keys. A `source_facts`
is also refused when its loops do not hold together (`SourceFacts::validate`): a loop's or an
exit's span is empty, a parent is not an earlier loop of the same function one level shallower
that holds it, a loop at depth 0 has a parent or a deeper one none, or exits are out of source
order or outside their loop. A `loop_leaves` or `loop_candidate` names its loop by its index in
the contract's `source_facts.loops`; readers that hold both check it with `check_loop`.
A `solc_ast` is refused when its closure does not hold (`SolcAst::validate`): its listing names
a path twice, a path that is not plain and relative, an entry it does not list or a digest other
than `closure_sha256` of its sources and remappings; its root is not a plain relative path; its
source is not the root's entry with the entry's listed digest; its units are not the listed paths,
are out of source id order or repeat an id; or its `ast` is not the entry's unit. The driver also
checks it against its request (`SolcAst::check_request`): a closure exactly when the request's
`source_closure_sha256` is not null, with that digest. A `spec_export` or `loop_heads` is
refused when its closure lists a path twice or its digest is not `closure_sha256` of its sources
and remappings. solc's AST is opaque (`source::Ast`): read refusing a key twice, and never
indexed. A `source_differential` is a check that ran or one that stopped, each read strictly.
A check that ran is refused when the harness cannot write it (`Report::validate`). What the
harness generates is regenerated with the harness's own generator, which `tools/certify/diff`
includes from this crate (`src/differential/generator.rs`): the deployments are the constructor
trials it makes from the report's seed for some constructor of their words, each function has
the calls it makes from that seed (one more per deployment when payable), and each diverging
call is the call it makes at that index (function, call data, value, and starting storage but
within a sequence after its first call). Lean's `DEPLOY` and `DEPLOYW` records are read by the
harness's own reader, and no call on a deployment whose construction gave SolidCore no result
shows a SolidCore result. solc's deployment returned on at least one run (the harness stops with
an error otherwise); each storage is rendered as the harness renders a map; each diverging
call's legs are rendered as the harness renders them and are legs it compares (a failed one kept
the call's storage and logged nothing). Every summary field must be what the rows show: `calls`
and `compared` the sums of the functions' rows, with every call compared or skipped exactly once
and no function compared on more calls than generated; `incomplete_functions` the functions with
no call compared; each diverging call's kinds what its
legs show; `solc_resource_limited` within what the skipped and diverging calls allow; each
deployment run's divergences what its legs show (never solc-vs-solar between two reverted
deployments), and the deployment's divergences its runs'. Only then is its verdict held to the
one its rows show (diverge when a call or a deployment run differs, else incomplete when a
function or every call went uncompared, else agree; never error). One that stopped concludes
only `incomplete` or `error`, and is refused unless it is one of the harness's two stops
(`Stopped::validate`): an error without functions, or the front end's refusal with the
functions it would have covered.
A `lean_report` is refused when a theorem's `companion_of` names no theorem of the report or one
that is itself a companion, when a headline theorem has two companions, or when a capability is
listed twice (`LeanReport::validate`); capabilities are an open list, carried as written.
A `replay_receipt` is refused when its `statement_sha256`, the digest of the replayed statement's
printed value, is null; only one of a version before it reads without one.
An `asm_cert` is refused when the fields its route reads do not hold (`AsmCert::validate`): `mem`
is set on a route other than `boundedMemory` or missing on it; a `knownContexts` or
`boundedMemory` one has no `ctxs` or no `knowns`; a `boundedMemory` one has a gas bound, or a
memory bound that names no slot, no block or a block past the program's (one per row of `ctxs`),
a negative slot or one at 2^256 or above (which would alias a lower slot), or a negative `base`,
`per_word` or fuel number; or a `runContexts`, `knownContexts` or `boundedMemory` one has `maxs`
that is not, block by block, the largest `max` of the block's `ctxs` (0 for a block without one).

## Versioning

`VERSION` is `major.minor`. A document is decoded by the decoder the crate lists for its kind at
exactly its version (`DECODERS`): a kind at a version without its own decoder is refused, never
read as another version. A release that changes a kind's wire shape adds that kind's decoder at
the new version and keeps the earlier ones, each reading its own version's shape. A change that
only adds, a new document kind or a new field, raises the minor version; any other change (a
removed or renamed field, a changed type or meaning) raises the major version.

Versions before 2.0 were unreleased drafts on development branches and are not readable.

### Version history

- **2.0**: the first released version.
- **2.1**: `spec_export` adds `ContractExport.ghost_sets`, each function's ghost transition
  (`[name, [selector, sets]]`, the Lean module's `C_ghostSets`), and `FnFacts.unclassified`, the
  mapping reads whose base is neither a literal slot nor a mapping of one, in words. The bundle is
  the Lean module's `def C : Bundle` exactly: solar-verify leaves `FnSpec.ghostSets` empty and
  `ContractSpec.ctor` null, and states them in `ghost_sets` and `ctor_export`. A 2.0
  `spec_export` reads as 2.1 states it (`spec::v2_0`): each function's ghost assignments move to
  `ghost_sets`, a constructor spec `ctor_export` holds leaves the bundle, and `unclassified` is
  empty; one that 2.1 cannot state faithfully is refused with why (ghost assignments the Lean
  module does not state, a bundle constructor spec that differs from `ctor_export`, or a mapping
  read 2.0's facts do not report). Every other kind's 2.0 shape is its 2.1 shape, and reads with
  the same types.
- **2.2**: `pins` adds `PackagePin.sha256`, the digest of the tree of each lake package's
  revision as its git objects store it, every object checked to hash to its ID, so a pin names
  the package's content as well as its revision. A 2.0 or 2.1 `pins` that pins no package reads as 2.2
  states it; one that pins a package is refused, with why, since 2.2 cannot state a package
  without its digest (regenerate it with `solar-certify pins --write`). Every other kind's 2.1
  shape is its 2.2 shape, and reads with the same types.
- **2.3**: `certify_request` and `record` add `source_closure_sha256`, the digest of the frozen
  import closure a run compiled (`manifest::closure_sha256`, the stage manifest's), or null for a
  run of one source; a 2.0, 2.1 or 2.2 one reads with null (`request::v2_1`, `run::v2_1`). Each
  `source_facts` loop adds `parent`, the index of the innermost loop around it (null at depth 0),
  and `exits` (`break`, `continue`, `return`, `revert`, `require`,
  `assert` with their spans, in source order), which the reader validates; `loop_leaves` and `loop_candidate` add `loop`, the
  index in the contract's `source_facts.loops` of the loop they are about, which must be in their
  label and in their selector's external function, which the contract's `interface` gives
  (`source::check_loop_ref`, `loop_owner`; the facts carry no selector). A 2.0, 2.1 or 2.2
  `source_facts` without loops reads as 2.3 states it; one with loops, and any 2.0, 2.1 or 2.2
  `loop_leaves` or `loop_candidate`, is refused with why (`source::v2_1`, `invariant::v2_1`).
  Every other kind's 2.2 shape is its 2.3 shape, and reads with the same types.
- **2.4**: `solc_ast` adds `closure`, null for a run of one source, else the root of the run's
  frozen copies (`closure`), `closure.json`'s listing verbatim and every unit of solc's output
  (`path`, `source_id`, `ast`) sorted by source id, which the reader validates; `spec_export`
  and `loop_heads` add `closure`, null for one file, else the files read with their digests, the
  remappings and `source_closure_sha256` (`spec::SpecClosure`), which the reader validates. A
  2.0 to 2.3 one of these kinds reads with null (`source::v2_3`, `spec::v2_3`, `loops::v2_3`;
  2.0's `spec_export` through `spec::v2_0`). The tree words' `BinOp` adds `mod`, appended
  last: a 2.3 `loop_leaves` or `loop_candidate` that uses it is refused, and one that does not
  reads as at 2.4. The new kind `source_differential` holds the differential harness's report
  and reads only at 2.4. `lean_report` adds `capabilities` (an open list, `nonvacuity` when the
  tool checks each headline theorem's companion) and each theorem's `companion_of`, the full
  name of the headline theorem it is the non-vacuity companion of, or null, which the reader
  validates; `replay_receipt`, and the replay a `record` or `run_manifest` holds, add
  `companion`, the companion the replay covered with the theorem, or null, and
  `statement_sha256`, the digest of the replayed statement's printed value, which a 2.4
  `replay_receipt` must not leave null. A 2.0 to 2.3 one of these kinds reads with no
  capability, null companions and no statement digest (`lean::v2_3`, `run::v2_3`,
  `run::v2_1`), and a 2.0 to 2.3 `lean_report` whose theorem has a class 2.4 adds
  (`nonvacuity_missing`, `nonvacuity_failed`) is refused. Every other kind's 2.3 shape is its
  2.4 shape, and reads with the same types.
- **2.5**: `asm_cert` adds three routes and `mem`. `runContexts` is the execution route's
  checker with contexts (`AssembleCtx.checkX`) on the contexts certificate's fields, without a
  gas bound. `knownContexts` is the checker with contexts and constants known across blocks
  (`AssembleCtxKnown.checkXK`), on `ctxs` and `knowns`, with the memory bound those constants
  give. `boundedMemory` is the checker with bounded memory
  (`SolidCore.Refinement.Solar.AssembleCtxMem.checkXM`): the fields of `knownContexts`, without
  a gas bound, and `mem`, the memory bound of the blocks the known constants leave unbounded
  (`cert::MemBound`, Lean's `Verify.Gas.Mem.MemBound`: the storage slots, each below 2^256,
  whose decoded `bytes` or `string` lengths bound it, how a slot's word decodes
  (`Verify.Gas.Mem.bytesLen`), `base` and `per_word`, those blocks and the block fuel of one
  call, `entry`, `body` and `exit`). `mem` is always written, null on every other route, and the
  reader validates the fields each route reads. A 2.0 to 2.4 `asm_cert` reads with `mem` null
  (`cert::v2_4`); one of the three routes, or with a `mem`, is refused. Every other kind's 2.4
  shape is its 2.5 shape, and reads with the same types.
- **2.6**: `certify_request`'s `lean` adds `budgets`, each module's own Lean budget
  (`request::Budget`: `heartbeats` in thousands, as `maxHeartbeats` counts them, and
  `max_rec_depth`) by its full module name, always written (`{}` when no module has its own).
  A 2.6 request requires it, and its reader refuses a request whose `heartbeats`,
  `max_rec_depth` or any budget's value is 0 (no limit, to Lean) or above its cap
  (`request::MAX_HEARTBEATS`, 50,000,000; `request::MAX_REC_DEPTH`, 100,000), and a budget of a
  name that is not a module's. A 2.0 to 2.5 request reads with none (`request::v2_5`,
  `request::v2_1`), and one that names `budgets` is refused; it is held to the same caps as it
  upgrades, and the writers refuse what the reader refuses. Lean's reader at `46492dc3e`
  (`checkBudgets`) checks only the budgets, so a request whose own `heartbeats` or
  `max_rec_depth` is 0 or above its cap reads there and is refused here. Every other kind's 2.5
  shape is its 2.6 shape, and reads with the same types.
- **2.7**: the new kind `creation_code` (`creation::CreationCode`) holds a request's creation
  code without constructor arguments (`init_hex`, lowercase hex without `0x`, never empty), its
  SHA-256 (`init_sha256`) and the constructor arguments appended at deployment (`args_hex`:
  exactly the request's `constructor_args` as 32-byte big-endian words, `""` when none). It reads
  only at 2.7, and `CreationCode::read_for` reads one only for the request that names it: it
  refuses one unless the request lists exactly one `creation_code` reference and the document's
  raw bytes are the SHA-256 that reference lists, and then one whose digest is not its bytes',
  about another contract or with other arguments. A 2.7 request names at most one; a 2.0 to 2.6
  request that names one is refused, by the reader and by the JSON Schema. Every other kind's 2.6
  shape is its 2.7 shape, so writers write a
  document at 2.7 only when it is a `creation_code` or a request that names one, and every other
  document at 2.6 (`BASE_VERSION`, `Document::version`), which a reader of 2.6 still reads.

The crate's tests fail when the generated schema differs from the committed
`schema/solar-certify.schema.json` by a byte, when that file differs from
`schema/history/<VERSION>.schema.json`, when an entry of `versions.json` is not its history file's
SHA-256, when a released version's entry differs from the baseline the tests are compiled with, and
when `versions.json` records a version above `VERSION`. A schema change therefore needs a new
`VERSION`, a new history file and its entry; released history files and entries are never
edited.
