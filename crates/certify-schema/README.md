# solar-certify-schema

The versioned JSON interchange of solar's certification: everything solar's exporters hand to
Lean, and everything the certification driver reads back, crosses as a document of this schema,
never as text another program scrapes.

- [`schema/solar-certify.schema.json`](schema/solar-certify.schema.json): the JSON Schema
  (draft 2020-12), generated from this crate's types. Regenerate it with
  `SNAPSHOTS=overwrite cargo nextest run -p solar-certify-schema`.
- [`schema/versions.json`](schema/versions.json): the SHA-256 of the schema file of every released
  version.
- [`tests/fixtures/`](tests/fixtures): one example document of every kind, from Entry's
  certification.

## Documents

Every file is an envelope:

```json
{ "schema": "solar-certify", "version": "1.0", "kind": "stage", "body": { ... } }
```

| kind | written by | read by | what it holds |
|---|---|---|---|
| `stage` | `solar -Zemit-lean-stages` | Lean | one backend stage: lowered MIR, scheduled EVM IR or EVM IR after a pass |
| `stage_manifest` | `solar -Zemit-lean-stages` | driver, Lean | what binds the stages to the source, the compiler build, the options and the bytecode; each stage's digest, pass invocation and predecessor |
| `schedule` | `solar -Zemit-lean-stages` | driver | where stack scheduling put each MIR block and value |
| `interface` | `solar -Zemit-certify-facts` | driver, Lean | selectors, signatures, ABI words, events, constructor, immutables, storage layout, linearization, NatSpec |
| `source_facts` | `solar -Zemit-certify-facts` | driver | loops (counters, bounds, trip counts), recursion, features outside the subset |
| `spec_export` | `solar-verify --emit-spec-json` | Lean, driver | the specification bundle (`SolidCore.Spec`) and each function's mapping slots and environment reads |
| `loop_heads` | `solar-verify --emit-loop-heads` | driver | what each SSA term at every loop head denotes |
| `pins` | committed (`tools/certify/pins.json`) | driver | solidity-lean, the spec exporter, solc, the Lean toolchain, the lake packages |
| `backend_output` (1.8) | driver | Lean | the backend proof modules a run composes with its stages, with their digests and fork |
| `loop_leaves` (1.10) | Lean | driver | a loop function's cut-point leaves, the input of the driver's invariant inference |
| `loop_candidate` (1.7) | driver | Lean | a loop function's invariant candidates (untrusted; the kernel re-checks them) |
| `asm_cert`, `loop_fuel` (1.6) | driver | Lean | untrusted certificates the kernel re-checks (`fixed_fuel` is deprecated since 1.6 and never written) |
| `lean_report`, `replay_receipt` | Lean | driver | what Lean checked of a module; the kernel replay of a closure |
| `admission`, `verdict`, `record`, `run_manifest` | driver | people, CI | a run's cgroup admission, verdict, record and receipt manifest |
| `certify_request` (1.1) | driver | Lean | what a run asks Lean to prove, and the digests of the documents it names; from 1.2 also the succeeds-if witness, each loop function's route, any-caller, constructor widths and the negative control it is |
| `solc_ast` (1.2) | driver (pinned solc) | Lean | solc's compact AST of the source, for Lean's source front end |
| `binding_inventory`, `binding_report` (1.4) | the stage-pair binding's owner; driver | driver; reviewers | the exact jobs and stage pairs a binding run must check, and the fail-closed report of checking them |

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
  a two-element array; `Option` is `null` or the value. Every field is always written, defaults
  included. Fields marked "not part of the Lean term" (a MIR function's `name`, an EVM IR block's
  `label`) are for people, and Lean ignores them.
- A 256-bit word is a string, `0x` and lowercase hex without leading zeros (`"0x0"`). An integer
  that can exceed 2^53 (spec literals, slots, gas bounds) is a decimal string. Digests are 64
  lowercase hex digits; bytes are lowercase hex without `0x`.
- Writers sort every object's keys and end the file with a newline, so a document's bytes, and its
  digest, depend on its content only.

## Versioning

`VERSION` is `major.minor`. A change that only adds, a new document kind or a new optional field,
raises the minor version; any other change (a removed or renamed field, a changed type or
meaning) raises the major version. Readers accept the same major version at a minor version at
most their own, and reject unknown fields, so a document is never half read.

The crate's tests fail when the generated schema differs from the committed file, and when the
committed file's digest is not the one `versions.json` records for `VERSION`. A schema change
therefore needs a new `VERSION` and a new entry in `versions.json`; released entries are never
edited.
